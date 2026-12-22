//! Rétroéclairage des écrans (DDC/CI) : ce qui a été changé, ce qui est rendu, et quand réessayer.
//! Règle : une valeur d'origine notée dans `garde.json` n'en sort que lorsque l'écran l'a vraiment
//! reprise. Un écran endormi, sourd ou débranché garde sa ligne, même après un redémarrage.
//! Aucun appel système ici : le vrai DDC/CI est dans `ecran.rs`, les essais ont un faux bus.

use crate::ecran::entree::Voulu;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::Duration;

/// Premier essai après un écran sourd, puis deux fois plus long à chaque fois.
const ESSAI: Duration = Duration::from_secs(2);
const ESSAI_MAX: Duration = Duration::from_secs(300);
/// Écran qui répond mais arrondit à sa façon : au bout de tant d'essais, sa valeur est la bonne.
const ESSAIS: u32 = 4;

/// Rétroéclairage d'un écran joignable en DDC/CI, en valeurs de l'écran.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Retro {
    pub min: u32,
    pub max: u32,
    pub orig: u32,
}

impl Retro {
    pub fn pct(&self) -> u8 {
        (((self.orig.clamp(self.min, self.max) - self.min) * 100 + (self.max - self.min) / 2) / (self.max - self.min)) as u8
    }
    pub fn brut(&self, pct: u8) -> u32 {
        self.min + (self.max - self.min) * pct.min(100) as u32 / 100
    }
}

#[derive(Clone, Debug)]
pub struct Phys {
    pub id: String,
    pub nom: String,
    /// poignée du moniteur physique (0 : aucune)
    pub h: usize,
    pub retro: Option<Retro>,
    /// en HDR, l'écran donne souvent une autre luminosité que celle de l'utilisateur
    pub hdr: bool,
    pub entrees: Vec<u8>,
    pub entree: Option<u8>,
}

/// Les écrans au bout du fil, ou de faux. Tout est lent (50 ms par ordre).
pub trait Bus: Send {
    /// ouvre les écrans branchés et lit leur rétroéclairage
    fn enumerer(&mut self) -> Vec<Phys>;
    fn fermer(&mut self, v: &[Phys]);
    fn lire(&mut self, h: usize) -> Option<u32>;
    fn ecrire(&mut self, h: usize, v: u32) -> bool;
    /// laisse à l'écran le temps de suivre avant de le relire
    fn attendre(&mut self) {}
    fn annoncees(&mut self, h: usize) -> Vec<u8>;
    fn entree(&mut self, h: usize) -> Option<u8>;
    fn changer(&mut self, p: &Phys, v: Voulu) -> Result<String, String>;
}

// --- garde.json ----------------------------------------------------------------------------------

/// `garde.json` : par identifiant d'écran, ou dans l'ordre des écrans réglables (versions ≤ 0.16).
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Garde {
    ParEcran(BTreeMap<String, u32>),
    Ordre(Vec<u32>),
}

/// Rétroéclairages d'origine pas encore remis, en mémoire et sur le disque.
#[derive(Clone, Debug, Default)]
pub struct Carnet {
    fichier: PathBuf,
    ecrans: BTreeMap<String, u32>,
    ordre: Vec<u32>,
}

impl Carnet {
    pub fn lire(fichier: PathBuf) -> Carnet {
        let (ecrans, ordre) = match std::fs::read(&fichier).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
            Some(Garde::ParEcran(m)) => (m, vec![]),
            Some(Garde::Ordre(v)) => (Default::default(), v),
            None => Default::default(),
        };
        Carnet { fichier, ecrans, ordre }
    }

    pub fn vide(&self) -> bool {
        self.ecrans.is_empty() && self.ordre.is_empty()
    }

    fn ecrire(&self) {
        if self.vide() {
            let _ = std::fs::remove_file(&self.fichier);
        } else if self.ordre.is_empty()
            && let Ok(j) = serde_json::to_vec(&self.ecrans) {
                let _ = self.fichier.parent().map(std::fs::create_dir_all);
                let _ = socle::paths::write_atomic(&self.fichier, &j);
            }
    }

    /// Ancien format : les valeurs trouvent leur écran dès qu'ils répondent tous.
    fn nommer(&mut self, v: &[Phys]) {
        let ids: Vec<&String> = v.iter().filter(|p| p.retro.is_some()).map(|p| &p.id).collect();
        if !self.ordre.is_empty() && ids.len() >= self.ordre.len() {
            for (id, o) in ids.into_iter().zip(std::mem::take(&mut self.ordre)) {
                self.ecrans.entry(id.clone()).or_insert(o);
            }
            self.ecrire();
        }
    }
}

// --- le fil ----------------------------------------------------------------------------------------

pub enum Ordre {
    /// rétroéclairage de chaque écran, en % de sa plage (None : celui de l'utilisateur)
    Retro(BTreeMap<String, Option<u8>>),
    Relire,
    Entrees,
    Entree(String, Voulu),
    /// répond quand tout ce qui précède est fait
    Fini(mpsc::Sender<()>),
}

pub type Ecrans = Arc<Mutex<Vec<Phys>>>;

pub fn verrou(p: &Mutex<Vec<Phys>>) -> MutexGuard<'_, Vec<Phys>> {
    p.lock().unwrap_or_else(|e| e.into_inner())
}

/// Le fil du DDC/CI : seul à se servir des poignées.
pub struct Fil<B> {
    pub bus: B,
    phys: Ecrans,
    /// dernière valeur acceptée par chaque écran
    ecrit: BTreeMap<String, u32>,
    dernier: BTreeMap<String, Option<u8>>,
    carnet: Carnet,
    /// remises relues sans retrouver la valeur, par écran
    essais: BTreeMap<String, u32>,
}

impl<B: Bus> Fil<B> {
    pub fn new(bus: B, phys: Ecrans, garde: PathBuf) -> Self {
        Fil { bus, phys, ecrit: Default::default(), dernier: Default::default(), carnet: Carnet::lire(garde), essais: Default::default() }
    }

    pub fn tourner(mut self, rx: mpsc::Receiver<Ordre>) {
        let mut attente = ESSAI;
        loop {
            let o = if self.reste() {
                match rx.recv_timeout(attente) {
                    Ok(o) => Some(o),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(_) => return,
                }
            } else {
                attente = ESSAI;
                match rx.recv() {
                    Ok(o) => Some(o),
                    Err(_) => return,
                }
            };
            let Some(o) = o else {
                attente = (attente * 2).min(ESSAI_MAX);
                self.reprendre();
                continue;
            };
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
                    Ordre::Fini(s) => drop(s.send(())),
                }
            }
        }
    }

    fn liste(&self) -> Vec<Phys> {
        verrou(&self.phys).clone()
    }

    /// Valeur demandée pour cet écran, si elle diffère de celle de l'utilisateur.
    fn change(&self, p: &Phys) -> Option<u32> {
        let r = p.retro?;
        self.dernier.get(&p.id).copied().flatten().map(|x| r.brut(x)).filter(|x| *x != r.orig)
    }

    /// Un écran branché attend encore sa valeur d'origine.
    fn reste(&self) -> bool {
        !self.carnet.vide() && verrou(&self.phys).iter().any(|p| (!self.carnet.ordre.is_empty() && p.retro.is_none()) || (self.carnet.ecrans.contains_key(&p.id) && self.change(p).is_none()))
    }

    fn reprendre(&mut self) {
        if self.liste().iter().any(|p| p.retro.is_none()) { self.relire() } else { self.retro() }
    }

    /// Pose ce qui est demandé. La valeur d'origine est notée sur le disque avant le changement, et
    /// effacée après la remise, une fois relue sur l'écran.
    fn retro(&mut self) {
        let mut v = self.liste();
        let mut note = false;
        for p in &mut v {
            if self.change(p).is_none() || self.carnet.ecrans.contains_key(&p.id) {
                continue;
            }
            // l'utilisateur a pu toucher aux boutons de l'écran depuis la dernière lecture
            self.reprendre_orig(p);
            if let (Some(r), true) = (p.retro, self.change(p).is_some()) {
                self.carnet.ecrans.insert(p.id.clone(), r.orig);
                note = true;
            }
        }
        if note {
            self.carnet.ecrire();
        }
        let mut rendu = false;
        for p in &v {
            let Some(r) = p.retro else { continue };
            let change = self.change(p);
            if change.is_none() && !self.carnet.ecrans.contains_key(&p.id) {
                continue; // rien changé par Control : on n'écrit rien
            }
            let x = change.unwrap_or(r.orig);
            if self.ecrit.get(&p.id) != Some(&x) || change.is_none() {
                if self.bus.ecrire(p.h, x) {
                    self.ecrit.insert(p.id.clone(), x);
                } else {
                    self.ecrit.remove(&p.id);
                }
            }
            if change.is_none() && self.ecrit.contains_key(&p.id) && self.remis(p, r.orig) {
                self.carnet.ecrans.remove(&p.id);
                self.essais.remove(&p.id);
                rendu = true;
            }
        }
        if rendu {
            self.carnet.ecrire();
        }
    }

    /// L'écran a-t-il vraiment repris sa valeur ?
    fn remis(&mut self, p: &Phys, orig: u32) -> bool {
        self.bus.attendre();
        match self.bus.lire(p.h) {
            None => false,
            Some(v) if v.abs_diff(orig) <= 1 => true,
            Some(_) => {
                let n = self.essais.entry(p.id.clone()).or_default();
                *n += 1;
                *n >= ESSAIS
            }
        }
    }

    /// Relit la luminosité d'un écran que Control n'a pas changé. Un zéro ne compte pas : écran qui
    /// se réveille, ou valeur laissée par une ancienne version.
    fn reprendre_orig(&mut self, p: &mut Phys) -> bool {
        let Some(r) = p.retro.as_mut().filter(|_| !p.hdr) else { return false };
        let Some(lu) = self.bus.lire(p.h).filter(|v| *v > r.min && *v <= r.max && *v != r.orig) else { return false };
        r.orig = lu;
        if let Some(q) = verrou(&self.phys).iter_mut().find(|q| q.id == p.id) {
            q.retro = p.retro;
        }
        crate::tray::send(crate::tray::Event::Ecrans);
        true
    }

    /// Écrans branchés, débranchés ou revenus : nouvelles poignées, valeurs d'origine gardées, et
    /// remise de ce qui attendait.
    pub fn relire(&mut self) {
        let avant = self.liste();
        let mut v = self.bus.enumerer();
        self.carnet.nommer(&v);
        for p in &mut v {
            let a = avant.iter().find(|a| a.id == p.id);
            if let Some(a) = a {
                (p.entrees, p.entree) = (a.entrees.clone(), a.entree);
                // écran pas encore réveillé : il répondra au prochain ordre
                p.retro = p.retro.or(a.retro);
            }
            let hdr = p.hdr;
            let Some(r) = p.retro.as_mut() else { continue };
            if let Some(o) = self.carnet.ecrans.get(&p.id) {
                r.orig = (*o).clamp(r.min, r.max);
            } else if let Some(o) = a.and_then(|a| a.retro).filter(|_| hdr || r.orig == r.min) {
                r.orig = o.orig; // lecture douteuse : la valeur connue reste
            }
        }
        *verrou(&self.phys) = v;
        self.bus.fermer(&avant);
        self.ecrit.clear();
        self.retro();
        crate::tray::send(crate::tray::Event::Ecrans);
    }

    pub fn fermer(&mut self) {
        let v = std::mem::take(&mut *verrou(&self.phys));
        self.bus.fermer(&v);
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

    /// Entrées et luminosité, que l'utilisateur a pu changer avec les boutons de l'écran.
    fn entrees(&mut self) {
        for mut p in self.liste().into_iter().filter(|p| p.h != 0) {
            let liste = p.entrees.is_empty().then(|| self.bus.annoncees(p.h));
            let e = self.bus.entree(p.h);
            self.noter(&p.id, liste, e);
            if !self.carnet.ecrans.contains_key(&p.id) {
                self.reprendre_orig(&mut p);
            }
        }
        crate::tray::send(crate::tray::Event::Ecrans);
    }

    fn entree(&mut self, id: &str, v: Voulu) -> Result<String, String> {
        let mut p = self.liste().into_iter().find(|p| p.id == id && p.h != 0).ok_or_else(|| socle::tr!("Écran injoignable").to_string())?;
        if p.entrees.is_empty() {
            p.entrees = self.bus.annoncees(p.h);
        }
        let r = self.bus.changer(&p, v);
        let e = self.bus.entree(p.h);
        self.noter(id, Some(p.entrees), e);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un écran au bout du faux bus.
    #[derive(Clone)]
    struct Faux {
        id: &'static str,
        v: u32,
        branche: bool,
        /// répond au DDC/CI
        repond: bool,
    }

    #[derive(Clone, Default)]
    struct FauxBus(Arc<Mutex<Vec<Faux>>>);

    impl Bus for FauxBus {
        fn enumerer(&mut self) -> Vec<Phys> {
            let v = self.0.lock().unwrap();
            v.iter()
                .enumerate()
                .filter(|(_, e)| e.branche)
                .map(|(i, e)| Phys { id: e.id.into(), nom: e.id.into(), h: i + 1, retro: e.repond.then_some(Retro { min: 0, max: 100, orig: e.v }), hdr: false, entrees: vec![], entree: None })
                .collect()
        }
        fn fermer(&mut self, _: &[Phys]) {}
        fn lire(&mut self, h: usize) -> Option<u32> {
            self.0.lock().unwrap().get(h - 1).filter(|e| e.branche && e.repond).map(|e| e.v)
        }
        fn ecrire(&mut self, h: usize, v: u32) -> bool {
            let mut l = self.0.lock().unwrap();
            let Some(e) = l.get_mut(h - 1).filter(|e| e.branche && e.repond) else { return false };
            e.v = v;
            true
        }
        fn annoncees(&mut self, _: usize) -> Vec<u8> {
            vec![]
        }
        fn entree(&mut self, _: usize) -> Option<u8> {
            None
        }
        fn changer(&mut self, _: &Phys, _: Voulu) -> Result<String, String> {
            Err(String::new())
        }
    }

    struct Banc {
        bus: FauxBus,
        garde: PathBuf,
    }

    impl Banc {
        fn new(nom: &str, ecrans: &[(&'static str, u32)]) -> Banc {
            let garde = crate::essai::dossier("retro").join(format!("garde-{nom}.json"));
            let _ = std::fs::remove_file(&garde);
            let v = ecrans.iter().map(|(id, v)| Faux { id, v: *v, branche: true, repond: true }).collect();
            Banc { bus: FauxBus(Arc::new(Mutex::new(v))), garde }
        }
        /// Control démarre.
        fn lancer(&self) -> Fil<FauxBus> {
            let mut f = Fil::new(self.bus.clone(), Default::default(), self.garde.clone());
            f.relire();
            f
        }
        fn e(&self, i: usize, f: impl FnOnce(&mut Faux)) {
            f(&mut self.bus.0.lock().unwrap()[i]);
        }
        fn v(&self) -> Vec<u32> {
            self.bus.0.lock().unwrap().iter().map(|e| e.v).collect()
        }
        fn note(&self) -> String {
            std::fs::read_to_string(&self.garde).unwrap_or_default()
        }
    }

    fn poser(f: &mut Fil<FauxBus>, v: Option<u8>) {
        f.dernier = verrou(&f.phys).iter().map(|p| (p.id.clone(), v)).collect();
        f.retro();
    }

    #[test]
    fn note_avant_et_efface_apres() {
        let b = Banc::new("simple", &[("a", 40)]);
        let mut f = b.lancer();
        assert_eq!((b.v(), b.note()), (vec![40], String::new()), "rien changé : rien écrit");
        poser(&mut f, Some(0));
        assert_eq!((b.v(), b.note()), (vec![0], r#"{"a":40}"#.into()));
        // plantage : le lancement suivant remet, puis oublie
        drop(f);
        let f = b.lancer();
        assert_eq!((b.v(), b.note()), (vec![40], String::new()));
        assert_eq!(verrou(&f.phys)[0].retro.unwrap().orig, 40);
    }

    /// L'écran dort au lancement, après un plantage en pleine nuit.
    #[test]
    fn ecran_sourd_au_lancement() {
        let b = Banc::new("sourd", &[("a", 0)]);
        std::fs::write(&b.garde, r#"{"a":40}"#).unwrap();
        b.e(0, |e| e.repond = false);
        let mut f = b.lancer();
        assert_eq!(b.note(), r#"{"a":40}"#, "la valeur d'origine n'est pas oubliée");
        assert!(f.reste(), "un nouvel essai est prévu");
        // un réglage pendant ce temps ne la perd pas non plus
        poser(&mut f, Some(20));
        assert_eq!(b.note(), r#"{"a":40}"#);
        poser(&mut f, None);
        b.e(0, |e| e.repond = true);
        f.reprendre();
        assert_eq!((b.v(), b.note()), (vec![40], String::new()));
        assert!(!f.reste());
        assert_eq!(verrou(&f.phys)[0].retro.unwrap().orig, 40, "0 n'est jamais devenu la valeur normale");
    }

    /// L'écran s'endort juste avant la remise : la note reste, et la remise est retentée.
    #[test]
    fn ecran_sourd_a_la_remise() {
        let b = Banc::new("remise", &[("a", 40)]);
        let mut f = b.lancer();
        poser(&mut f, Some(0));
        b.e(0, |e| e.repond = false);
        poser(&mut f, None);
        assert_eq!((b.v(), b.note()), (vec![0], r#"{"a":40}"#.into()));
        assert!(f.reste());
        b.e(0, |e| e.repond = true);
        f.reprendre();
        assert_eq!((b.v(), b.note()), (vec![40], String::new()));
    }

    /// Un écran débranché la nuit garde sa ligne, retrouvée au rebranchement ou après un
    /// redémarrage.
    #[test]
    fn debranche_la_nuit() {
        let b = Banc::new("debranche", &[("a", 40), ("b", 60)]);
        let mut f = b.lancer();
        poser(&mut f, Some(0));
        b.e(1, |e| e.branche = false);
        f.relire();
        poser(&mut f, None);
        assert_eq!((b.v(), b.note()), (vec![40, 0], r#"{"b":60}"#.into()));
        assert!(!f.reste(), "débranché : rien à attendre");
        // Control quitté puis relancé, l'écran revient
        drop(f);
        let mut f = b.lancer();
        assert_eq!(b.note(), r#"{"b":60}"#);
        b.e(1, |e| e.branche = true);
        f.relire();
        assert_eq!((b.v(), b.note()), (vec![40, 60], String::new()));
    }

    /// Luminosité changée avec les boutons de l'écran pendant que Control n'y touchait pas.
    #[test]
    fn boutons_de_l_ecran() {
        let b = Banc::new("boutons", &[("a", 40)]);
        let mut f = b.lancer();
        b.e(0, |e| e.v = 70);
        poser(&mut f, Some(0));
        assert_eq!(b.note(), r#"{"a":70}"#);
        poser(&mut f, None);
        assert_eq!(b.v(), [70]);
        // un zéro lu pendant un réveil n'est pas un choix
        b.e(0, |e| e.v = 0);
        poser(&mut f, Some(10));
        poser(&mut f, None);
        assert_eq!(b.v(), [70]);
        // touché pendant la nuit : c'est quand même la valeur de jour qui revient
        poser(&mut f, Some(10));
        b.e(0, |e| e.v = 25);
        poser(&mut f, None);
        assert_eq!(b.v(), [70]);
    }

    #[test]
    fn ancien_format() {
        // un seul des deux écrans répond : on ne sait pas à qui sont les valeurs, on attend
        let b = Banc::new("ancien", &[("a", 0), ("b", 0)]);
        std::fs::write(&b.garde, "[4,50]").unwrap();
        b.e(0, |e| e.repond = false);
        let mut f = b.lancer();
        assert_eq!((b.v(), b.note()), (vec![0, 0], "[4,50]".into()));
        assert!(f.reste());
        b.e(0, |e| e.repond = true);
        f.reprendre();
        assert_eq!((b.v(), b.note()), (vec![4, 50], String::new()));
        // aller et retour exact (plage 0 à 50 d'un écran réel)
        let r = Retro { min: 0, max: 50, orig: 4 };
        assert_eq!((r.pct(), r.brut(r.pct())), (8, 4));
    }

    /// Le vrai fil, avec ses messages : l'écran se réveille seul, sans aucun événement.
    #[test]
    fn le_fil_reessaie_seul() {
        let b = Banc::new("fil", &[("a", 0)]);
        std::fs::write(&b.garde, r#"{"a":40}"#).unwrap();
        b.e(0, |e| e.repond = false);
        let (tx, rx) = mpsc::channel();
        let f = b.lancer();
        let fil = std::thread::spawn(move || f.tourner(rx));
        b.e(0, |e| e.repond = true);
        for _ in 0..100 {
            if b.v() == [40] && b.note().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!((b.v(), b.note()), (vec![40], String::new()));
        let (s, fini) = mpsc::channel();
        tx.send(Ordre::Fini(s)).unwrap();
        fini.recv_timeout(Duration::from_secs(5)).unwrap();
        drop(tx);
        fil.join().unwrap();
    }
}
