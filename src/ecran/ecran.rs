//! Ce qui touche vraiment les écrans : rétroéclairage et entrée vidéo (DDC/CI), rampe gamma, loupe
//! Windows en repli. Chaque écran a son écart et sa plage (`EcranReg`).
//! Garde-fous : le rétroéclairage d'origine est noté sur le disque avant de changer, et remis au
//! démarrage suivant ou par `--urgence` ; l'entrée d'avant aussi, et un écran qui ne confirme pas la
//! nouvelle y revient tout seul.

use crate::ecran::entree::{self, Voulu};
use crate::ecran::model::{EcranReg, Rendu};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub type Reglages = BTreeMap<String, EcranReg>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Voie {
    /// rampe gamma par écran (marche aussi en jeu)
    Gamma,
    /// loupe Windows : tout le bureau, pas en plein écran exclusif
    Loupe,
    Echec,
}

/// Un écran branché, pour l'interface.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Vu {
    pub id: String,
    pub nom: String,
    /// rétroéclairage de l'utilisateur, en % de la plage DDC (None : l'écran ne le règle pas)
    pub orig: Option<u8>,
    /// entrées annoncées (vide : pas encore demandées, ou aucune)
    pub entrees: Vec<u8>,
    pub entree: Option<u8>,
}

pub trait Ecran {
    fn ecrans(&self) -> Vec<Vu>;
    fn appliquer(&mut self, r: &Rendu) -> Voie;
    /// Écart et plage de chaque écran, pris en compte au prochain `appliquer`.
    fn regler(&mut self, r: &Reglages);
    /// Demande aux écrans leurs entrées (lent : réponse plus tard, `tray::Event::Ecrans`).
    fn lire_entrees(&mut self);
    /// Change l'entrée d'un écran ; le résultat arrive par `avis`.
    fn entree(&mut self, id: &str, v: Voulu);
    /// La rampe posée est-elle encore là ? (Windows ou le pilote la remettent parfois à zéro :
    /// déverrouillage, écran rallumé, jeu en plein écran, sortie de veille.)
    fn intact(&self) -> bool {
        true
    }
    /// Écrans branchés ou débranchés : relire leur liste.
    fn recharger(&mut self) {}
}

/// Écrans factices : tests et mode test (règle n° 0, jamais le vrai écran).
pub struct Faux {
    pub ecrans: Vec<Vu>,
    pub reglages: Reglages,
    /// entrée d'avant, par écran
    pub avant: BTreeMap<String, u8>,
    pub dernier: Option<Rendu>,
    pub appels: usize,
    pub voie: Option<Voie>,
    /// essais : la rampe a été remise à zéro par « le système »
    pub efface: bool,
}

impl Default for Faux {
    /// Les deux écrans de `hdr::Faux::demo`.
    fn default() -> Self {
        let v = |id: &str, nom: &str, orig, entrees: &[u8], e| Vu { id: id.into(), nom: nom.into(), orig, entrees: entrees.to_vec(), entree: Some(e) };
        Faux {
            ecrans: vec![v("faux-1", "Desk 34", Some(10), &[0x0F, 0x11, 0x12], 0x0F), v("faux-2", "Side 24", Some(60), &[0x0F, 0x11], 0x11)],
            reglages: Default::default(),
            avant: Default::default(),
            dernier: None,
            appels: 0,
            voie: None,
            efface: false,
        }
    }
}

impl Faux {
    /// Mode test ; un seul écran avec `CENTRE_ECRANS=1` (captures).
    pub fn demo() -> Self {
        let mut f = Faux::default();
        if std::env::var("CENTRE_ECRANS").is_ok_and(|n| n == "1") {
            f.ecrans.truncate(1);
        }
        f
    }
}

impl Ecran for Faux {
    fn ecrans(&self) -> Vec<Vu> {
        self.ecrans.clone()
    }
    fn appliquer(&mut self, r: &Rendu) -> Voie {
        self.dernier = Some(*r);
        self.appels += 1;
        self.efface = false;
        self.voie.unwrap_or(Voie::Gamma)
    }
    fn regler(&mut self, r: &Reglages) {
        self.reglages = r.clone();
    }
    fn lire_entrees(&mut self) {}
    fn entree(&mut self, id: &str, v: Voulu) {
        let Some(e) = self.ecrans.iter_mut().find(|e| e.id == id) else { return };
        let Some(code) = entree::cible(v, e.entree, self.avant.get(id).copied()) else { return };
        match e.entree {
            Some(a) if v != Voulu::Retour => drop(self.avant.entry(id.into()).or_insert(a)),
            _ => drop(self.avant.remove(id)),
        }
        e.entree = Some(code);
    }
    fn intact(&self) -> bool {
        !self.efface
    }
}

fn garde() -> PathBuf {
    crate::ecran::model::dossier().join("garde.json")
}

/// Rétroéclairage d'origine noté sur le disque : par identifiant d'écran, ou dans l'ordre des écrans
/// (versions ≤ 0.16).
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Garde {
    ParEcran(BTreeMap<String, u32>),
    Ordre(Vec<u32>),
}

impl Garde {
    fn valeur(&self, i: usize, id: &str) -> Option<u32> {
        match self {
            Garde::ParEcran(m) => m.get(id).copied(),
            Garde::Ordre(v) => v.get(i).copied(),
        }
    }
}

pub use win::{Win, cle_gamma, urgence};

mod win {
    use super::*;
    use crate::ecran::hdr::{self, Hdr};
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;
    use windows_sys::Win32::Devices::Display::*;
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::ColorSystem::{GetDeviceGammaRamp, SetDeviceGammaRamp};
    use windows_sys::Win32::UI::Magnification::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    /// Rétroéclairage d'un écran joignable en DDC/CI, en valeurs de l'écran.
    #[derive(Clone, Copy)]
    struct Retro {
        min: u32,
        max: u32,
        orig: u32,
    }

    impl Retro {
        fn pct(&self) -> u8 {
            (((self.orig.clamp(self.min, self.max) - self.min) * 100 + (self.max - self.min) / 2) / (self.max - self.min)) as u8
        }
        fn brut(&self, pct: u8) -> u32 {
            self.min + (self.max - self.min) * pct.min(100) as u32 / 100
        }
    }

    #[derive(Clone)]
    struct Phys {
        id: String,
        nom: String,
        /// poignée du moniteur physique (0 : aucune)
        h: usize,
        retro: Option<Retro>,
        entrees: Vec<u8>,
        entree: Option<u8>,
    }

    /// `\\.\DISPLAY1` terminé par 0, et la poignée du moniteur.
    type Moniteur = (Vec<u16>, HMONITOR);

    unsafe extern "system" fn rappel(h: HMONITOR, _dc: HDC, _r: *mut RECT, d: LPARAM) -> windows_sys::core::BOOL {
        let v = unsafe { &mut *(d as *mut Vec<Moniteur>) };
        let mut mi: MONITORINFOEXW = unsafe { std::mem::zeroed() };
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(h, &mut mi as *mut _ as *mut MONITORINFO) } != 0 {
            let n = mi.szDevice.iter().position(|&c| c == 0).unwrap_or(31).min(31);
            v.push((mi.szDevice[..=n].to_vec(), h));
        }
        1
    }

    fn moniteurs() -> Vec<Moniteur> {
        let mut v: Vec<Moniteur> = vec![];
        unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(rappel), &mut v as *mut _ as LPARAM) };
        v
    }

    fn gdi(nom: &[u16]) -> String {
        String::from_utf16_lossy(&nom[..nom.len().saturating_sub(1)])
    }

    /// Noms des écrans et identifiants stables (sans ouvrir le DDC/CI).
    fn noms() -> Vec<(Vec<u16>, String)> {
        let infos = hdr::Win.lire();
        moniteurs()
            .into_iter()
            .map(|(n, _)| {
                let g = gdi(&n);
                let id = infos.iter().find(|i| i.gdi == g).map_or(g, |i| i.id.clone());
                (n, id)
            })
            .collect()
    }

    /// Ouvre les moniteurs physiques et lit leur rétroéclairage (~50 ms par écran).
    fn enumerer() -> Vec<Phys> {
        let infos = hdr::Win.lire();
        let mut out = vec![];
        for (nom, h) in moniteurs() {
            let g = gdi(&nom);
            // écrans en miroir : plusieurs moniteurs physiques sous le même nom GDI
            let ici: Vec<_> = infos.iter().filter(|i| i.gdi == g).collect();
            let mut n = 0u32;
            let mut a: Vec<PHYSICAL_MONITOR> = vec![];
            unsafe {
                if GetNumberOfPhysicalMonitorsFromHMONITOR(h, &mut n) != 0 && n > 0 {
                    a = vec![std::mem::zeroed(); n as usize];
                    if GetPhysicalMonitorsFromHMONITOR(h, n, a.as_mut_ptr()) == 0 {
                        a.clear();
                    }
                }
            }
            for k in 0..a.len().max(1) {
                let (id, nom) = match ici.get(k) {
                    Some(i) => (i.id.clone(), i.nom.clone()),
                    None if k == 0 => (g.clone(), g.clone()),
                    None => (format!("{g}#{k}"), g.clone()),
                };
                let hp = a.get(k).map_or(0, |p| p.hPhysicalMonitor as usize);
                let (mut min, mut cur, mut max) = (0, 0, 0);
                let retro = (hp != 0 && unsafe { GetMonitorBrightness(hp as HANDLE, &mut min, &mut cur, &mut max) } != 0 && max > min).then_some(Retro { min, max, orig: cur });
                out.push(Phys { id, nom, h: hp, retro, entrees: vec![], entree: None });
            }
        }
        out
    }

    fn fermer(v: &[Phys]) {
        for p in v.iter().filter(|p| p.h != 0) {
            unsafe { DestroyPhysicalMonitor(p.h as HANDLE) };
        }
    }

    fn ecrire_retro(h: usize, v: u32) {
        unsafe { SetMonitorBrightness(h as HANDLE, v) };
    }

    fn lire_entree(h: usize) -> Option<u8> {
        let (mut v, mut max) = (0u32, 0u32);
        // certains écrans remplissent l'octet de poids fort : il ne compte pas
        (unsafe { GetVCPFeatureAndVCPFeatureReply(h as HANDLE, entree::VCP, std::ptr::null_mut(), &mut v, &mut max) } != 0).then_some(v as u8).filter(|v| *v != 0)
    }

    /// Entrées annoncées par l'écran (environ 1 s).
    fn annoncees(h: usize) -> Vec<u8> {
        unsafe {
            let mut n = 0u32;
            if GetCapabilitiesStringLength(h as HANDLE, &mut n) == 0 || n == 0 || n > 65536 {
                return vec![];
            }
            let mut b = vec![0u8; n as usize + 1];
            if CapabilitiesRequestAndCapabilitiesReply(h as HANDLE, b.as_mut_ptr(), n) == 0 {
                return vec![];
            }
            entree::annoncees(&String::from_utf8_lossy(&b))
        }
    }

    fn poser_rampe(nom: &[u16], rampe: &[u16; 768]) -> bool {
        unsafe {
            let dc = CreateDCW(nom.as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null());
            if dc.is_null() {
                return false;
            }
            let ok = SetDeviceGammaRamp(dc, rampe.as_ptr() as *const _) != 0;
            DeleteDC(dc);
            ok
        }
    }

    const NEUTRE: Rendu = Rendu { retro: None, gain: [1.0; 3] };

    fn rampes_neutres(noms: &[(Vec<u16>, String)]) {
        for (n, _) in noms {
            poser_rampe(n, &NEUTRE.rampe());
        }
    }

    fn lire_garde() -> Option<Garde> {
        serde_json::from_slice(&std::fs::read(garde()).ok()?).ok()
    }

    /// Rétroéclairages notés avant un plantage : remis, et redevenus « d'origine ».
    fn rendre_garde(v: &mut [Phys]) {
        let Some(g) = lire_garde() else { return };
        // l'ancien format ne comptait que les écrans réglables
        for (i, p) in v.iter_mut().filter(|p| p.retro.is_some()).enumerate() {
            if let (Some(o), Some(r)) = (g.valeur(i, &p.id), p.retro.as_mut()) {
                r.orig = o.clamp(r.min, r.max);
                ecrire_retro(p.h, r.orig);
            }
        }
        let _ = std::fs::remove_file(garde());
    }

    /// Remet tout à la normale sans dépendre de l'app (raccourci d'urgence, `--urgence`, plantage).
    pub fn urgence() {
        rampes_neutres(&noms());
        let mut v = enumerer();
        rendre_garde(&mut v);
        fermer(&v);
    }

    enum Ordre {
        /// rétroéclairage de chaque écran, en % de sa plage (None : celui de l'utilisateur)
        Retro(BTreeMap<String, Option<u8>>),
        Relire,
        Entrees,
        Entree(String, Voulu),
    }

    pub struct Win {
        noms: Vec<(Vec<u16>, String)>,
        phys: Arc<Mutex<Vec<Phys>>>,
        fil: mpsc::Sender<Ordre>,
        reglages: Reglages,
        loupe: bool,
        /// dernières rampes posées par la voie gamma
        rampes: Vec<(Vec<u16>, [u16; 768])>,
    }

    impl Win {
        /// Restaure d'abord un éventuel état laissé par un plantage, puis lit les écrans.
        pub fn new() -> Win {
            let noms = noms();
            rampes_neutres(&noms);
            let mut v = enumerer();
            rendre_garde(&mut v);
            let phys = Arc::new(Mutex::new(v));
            let (fil, rx) = mpsc::channel();
            let p = phys.clone();
            // le DDC/CI est lent (50 ms par ordre, 1 s pour les entrées) : un fil à part
            let _ = std::thread::Builder::new().name("ddc".into()).spawn(move || Fil { phys: p, ecrit: BTreeMap::new(), origines: BTreeMap::new(), dernier: BTreeMap::new(), garde: false }.tourner(rx));
            Win { noms, phys, fil, reglages: Reglages::new(), loupe: false, rampes: vec![] }
        }

        fn loupe(&mut self, gain: Option<[f32; 3]>) -> bool {
            unsafe {
                if !self.loupe {
                    if gain.is_none() {
                        return true;
                    }
                    if MagInitialize() == 0 {
                        return false;
                    }
                    self.loupe = true;
                }
                let g = gain.unwrap_or([1.0; 3]);
                let mut t = [0f32; 25];
                t[0] = g[0];
                t[6] = g[1];
                t[12] = g[2];
                t[18] = 1.0;
                t[24] = 1.0;
                let e = MAGCOLOREFFECT { transform: t };
                MagSetFullscreenColorEffect(&e) != 0
            }
        }

        fn pour(&self, id: &str, r: &Rendu) -> Rendu {
            let orig = verrou(&self.phys).iter().find(|p| p.id == id).and_then(|p| p.retro).map(|r| r.pct());
            r.pour(&self.reglages.get(id).copied().unwrap_or_default(), orig)
        }
    }

    impl Drop for Win {
        fn drop(&mut self) {
            self.reglages.clear();
            self.appliquer(&NEUTRE);
        }
    }

    impl super::Ecran for Win {
        fn ecrans(&self) -> Vec<Vu> {
            verrou(&self.phys).iter().map(|p| Vu { id: p.id.clone(), nom: p.nom.clone(), orig: p.retro.map(|r| r.pct()), entrees: p.entrees.clone(), entree: p.entree }).collect()
        }

        fn regler(&mut self, r: &Reglages) {
            self.reglages = r.clone();
        }

        fn lire_entrees(&mut self) {
            let _ = self.fil.send(Ordre::Entrees);
        }

        fn entree(&mut self, id: &str, v: Voulu) {
            let _ = self.fil.send(Ordre::Entree(id.into(), v));
        }

        fn appliquer(&mut self, r: &Rendu) -> Voie {
            let ids: Vec<String> = verrou(&self.phys).iter().filter(|p| p.retro.is_some()).map(|p| p.id.clone()).collect();
            let retro = ids.into_iter().map(|id| (id.clone(), self.pour(&id, r).retro)).collect();
            let _ = self.fil.send(Ordre::Retro(retro));
            let rampes: Vec<_> = self.noms.iter().map(|(n, id)| (n.clone(), self.pour(id, r).rampe())).collect();
            self.rampes.clear();
            // (toutes essayées, même après un refus : aucun écran ne garde l'ancienne)
            let refus = rampes.iter().filter(|(n, r)| !poser_rampe(n, r)).count();
            if refus == 0 && !rampes.is_empty() {
                self.loupe(None);
                self.rampes = rampes;
                return Voie::Gamma;
            }
            rampes_neutres(&self.noms);
            if self.loupe(Some(r.gain)) { Voie::Loupe } else { Voie::Echec }
        }

        fn intact(&self) -> bool {
            self.rampes.iter().all(|(n, r)| unsafe {
                let dc = CreateDCW(n.as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null());
                if dc.is_null() {
                    return true;
                }
                let mut lue = [0u16; 768];
                let ok = GetDeviceGammaRamp(dc, lue.as_mut_ptr() as *mut _) != 0;
                DeleteDC(dc);
                // les pilotes arrondissent un peu : seul un vrai écart compte
                !ok || lue.iter().zip(r.iter()).all(|(a, b)| a.abs_diff(*b) <= 1024)
            })
        }

        fn recharger(&mut self) {
            let n = noms();
            if !n.is_empty() {
                self.noms = n;
            }
            let _ = self.fil.send(Ordre::Relire);
        }
    }

    fn verrou(p: &Mutex<Vec<Phys>>) -> std::sync::MutexGuard<'_, Vec<Phys>> {
        p.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Le fil du DDC/CI : seul à se servir des poignées après le démarrage.
    struct Fil {
        phys: Arc<Mutex<Vec<Phys>>>,
        ecrit: BTreeMap<String, u32>,
        /// rétroéclairage d'origine des écrans vus, même débranchés depuis
        origines: BTreeMap<String, u32>,
        dernier: BTreeMap<String, Option<u8>>,
        garde: bool,
    }

    impl Fil {
        fn tourner(mut self, rx: mpsc::Receiver<Ordre>) {
            while let Ok(o) = rx.recv() {
                let lot: Vec<Ordre> = std::iter::once(o).chain(rx.try_iter()).collect();
                // un fondu envoie plus vite que l'écran ne suit : seul le dernier compte
                let utile = lot.iter().rposition(|o| matches!(o, Ordre::Retro(_)));
                let mut relu = false;
                for (i, o) in lot.into_iter().enumerate() {
                    match o {
                        Ordre::Retro(_) if Some(i) != utile => {}
                        Ordre::Retro(v) => {
                            self.dernier = v;
                            self.retro();
                        }
                        Ordre::Relire if relu => {}
                        Ordre::Relire => {
                            relu = true;
                            self.relire();
                        }
                        Ordre::Entrees => self.entrees(),
                        Ordre::Entree(id, v) => {
                            match self.entree(&id, v) {
                                Ok(t) => crate::avis::info(t),
                                Err(e) => crate::avis::erreur(e),
                            }
                            crate::tray::send(crate::tray::Event::Ecrans);
                        }
                    }
                }
            }
        }

        fn liste(&self) -> Vec<Phys> {
            verrou(&self.phys).clone()
        }

        fn retro(&mut self) {
            let v = self.liste();
            let voulu: Vec<(usize, &str, u32, u32)> = v
                .iter()
                .filter_map(|p| {
                    let r = p.retro?;
                    Some((p.h, p.id.as_str(), r.orig, self.dernier.get(&p.id).copied().flatten().map_or(r.orig, |x| r.brut(x))))
                })
                .collect();
            let change = voulu.iter().any(|(_, _, orig, x)| x != orig);
            if change && !self.garde {
                let m: BTreeMap<&str, u32> = voulu.iter().map(|(_, id, orig, _)| (*id, *orig)).collect();
                if let Ok(j) = serde_json::to_vec(&m) {
                    let _ = std::fs::create_dir_all(crate::ecran::model::dossier());
                    let _ = socle::paths::write_atomic(&garde(), &j);
                }
                self.garde = true;
            }
            for (h, id, _, x) in &voulu {
                if self.ecrit.get(*id) != Some(x) {
                    ecrire_retro(*h, *x);
                    self.ecrit.insert(id.to_string(), *x);
                }
            }
            if !change && self.garde {
                let _ = std::fs::remove_file(garde());
                self.garde = false;
            }
        }

        /// Écrans branchés, débranchés ou revenus : nouvelles poignées, valeurs d'origine gardées.
        fn relire(&mut self) {
            let avant = self.liste();
            for p in &avant {
                if let Some(r) = p.retro {
                    self.origines.insert(p.id.clone(), r.orig);
                }
            }
            let mut v = enumerer();
            for p in &mut v {
                if let Some(a) = avant.iter().find(|a| a.id == p.id) {
                    (p.entrees, p.entree) = (a.entrees.clone(), a.entree);
                    // écran pas encore réveillé : il répondra au prochain ordre
                    p.retro = p.retro.or(a.retro);
                }
                if let (Some(r), Some(o)) = (p.retro.as_mut(), self.origines.get(&p.id)) {
                    r.orig = *o;
                }
            }
            *verrou(&self.phys) = v;
            fermer(&avant);
            self.ecrit.clear();
            if self.dernier.values().any(Option::is_some) {
                self.garde = false; // un nouvel écran a peut-être rejoint la liste à noter
                self.retro();
            }
            crate::tray::send(crate::tray::Event::Ecrans);
        }

        fn noter(&self, id: &str, entrees: Option<Vec<u8>>, entree: Option<u8>) {
            if let Some(p) = verrou(&self.phys).iter_mut().find(|p| p.id == id) {
                if let Some(e) = entrees {
                    p.entrees = e;
                }
                if entree.is_some() {
                    p.entree = entree;
                }
            }
        }

        fn entrees(&self) {
            for p in self.liste().iter().filter(|p| p.h != 0) {
                let liste = p.entrees.is_empty().then(|| annoncees(p.h));
                self.noter(&p.id, liste, lire_entree(p.h));
            }
            crate::tray::send(crate::tray::Event::Ecrans);
        }

        fn entree(&self, id: &str, v: Voulu) -> Result<String, String> {
            let p = self.liste().into_iter().find(|p| p.id == id && p.h != 0).ok_or_else(|| socle::tr!("Écran injoignable : changez d'entrée avec son bouton").to_string())?;
            let liste = if p.entrees.is_empty() { annoncees(p.h) } else { p.entrees };
            let r = entree::changer(id, v, &liste, &mut Ddc { h: p.h, id });
            self.noter(id, Some(liste), lire_entree(p.h));
            r
        }
    }

    struct Ddc<'a> {
        h: usize,
        id: &'a str,
    }

    impl entree::Prise for Ddc<'_> {
        fn lire(&mut self) -> Option<u8> {
            lire_entree(self.h)
        }
        fn ecrire(&mut self, code: u8) -> bool {
            unsafe { SetVCPFeature(self.h as HANDLE, entree::VCP, code as u32) != 0 }
        }
        fn branche(&mut self) -> bool {
            hdr::Win.lire().iter().any(|i| i.id == self.id)
        }
        fn attendre(&mut self) {
            std::thread::sleep(Duration::from_millis(1500));
        }
    }

    /// Valeur de `GdiIcmGammaRange` (256 : rampe libre), lue seulement.
    pub fn cle_gamma() -> Option<u32> {
        use windows_sys::Win32::System::Registry::*;
        let (k, v) = (wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ICM"), wide("GdiIcmGammaRange"));
        let mut d = 0u32;
        let mut n = 4u32;
        let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, k.as_ptr(), v.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut d as *mut _ as *mut _, &mut n) };
        (r == 0).then_some(d)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Vrais écrans, lecture seule (rétroéclairage, entrées). Lent : 1 s par écran.
        #[test]
        #[ignore = "lit les vrais écrans par DDC/CI"]
        fn vrais_ecrans() {
            let v = enumerer();
            for p in &v {
                println!("{} · {:?} · {:?} · actuelle {:?}", p.nom, p.retro.map(|r| (r.min, r.orig, r.max)), annoncees(p.h).iter().map(|c| entree::nom(*c)).collect::<Vec<_>>(), lire_entree(p.h).map(entree::nom));
            }
            fermer(&v);
        }

        #[test]
        fn garde_ancienne_et_nouvelle() {
            let g: Garde = serde_json::from_str("[4,50]").unwrap();
            assert_eq!((g.valeur(1, "x"), g.valeur(2, "x")), (Some(50), None));
            let g: Garde = serde_json::from_str(r#"{"x":7}"#).unwrap();
            assert_eq!((g.valeur(9, "x"), g.valeur(0, "y")), (Some(7), None));
            // aller et retour exact du rétroéclairage (plage 0 à 50 d'un écran réel)
            let r = Retro { min: 0, max: 50, orig: 4 };
            assert_eq!((r.pct(), r.brut(r.pct())), (8, 4));
        }
    }
}
