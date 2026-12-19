//! Ce qui touche vraiment l'écran : rétroéclairage (DDC/CI), rampe gamma, loupe Windows en repli.
//! Garde-fou : avant d'assombrir, le rétroéclairage d'origine est noté sur le disque ; au
//! démarrage suivant (ou par `--urgence`), il est remis et la rampe revient à l'identité.

use crate::ecran::model::Rendu;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Voie {
    /// rampe gamma par écran (marche aussi en jeu)
    Gamma,
    /// loupe Windows : tout le bureau, pas en plein écran exclusif
    Loupe,
    Echec,
}

pub trait Ecran {
    /// rétroéclairage de l'utilisateur, en % de la plage (None : pas de DDC/CI)
    fn retro_orig(&self) -> Option<u8>;
    fn appliquer(&mut self, r: &Rendu) -> Voie;
    /// La rampe posée est-elle encore là ? (Windows ou le pilote la remettent parfois à zéro :
    /// déverrouillage, écran rallumé, jeu en plein écran, sortie de veille.)
    fn intact(&self) -> bool {
        true
    }
    /// Écrans branchés ou débranchés : relire leur liste.
    fn recharger(&mut self) {}
}

/// Écran factice : tests et mode test (règle n° 0, jamais le vrai écran).
#[derive(Default)]
pub struct Faux {
    pub dernier: Option<Rendu>,
    pub appels: usize,
    pub voie: Option<Voie>,
    /// essais : la rampe a été remise à zéro par « le système »
    pub efface: bool,
}

impl Ecran for Faux {
    fn retro_orig(&self) -> Option<u8> {
        Some(10)
    }
    fn appliquer(&mut self, r: &Rendu) -> Voie {
        self.dernier = Some(*r);
        self.appels += 1;
        self.efface = false;
        self.voie.unwrap_or(Voie::Gamma)
    }
    fn intact(&self) -> bool {
        !self.efface
    }
}

fn garde() -> PathBuf {
    crate::ecran::model::dossier().join("garde.json")
}

#[cfg(windows)]
pub use win::{Win, cle_gamma, urgence};

#[cfg(windows)]
mod win {
    use super::*;
    use std::sync::mpsc;
    use windows_sys::Win32::Devices::Display::*;
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::ColorSystem::{GetDeviceGammaRamp, SetDeviceGammaRamp};
    use windows_sys::Win32::UI::Magnification::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    /// Un écran physique joignable en DDC/CI : (poignée, min, max, valeur d'origine).
    #[derive(Clone, Copy)]
    struct Phys {
        h: usize,
        min: u32,
        max: u32,
        orig: u32,
    }

    struct Moniteurs {
        noms: Vec<Vec<u16>>,
        phys: Vec<Phys>,
    }

    unsafe extern "system" fn rappel(h: HMONITOR, _dc: HDC, _r: *mut RECT, d: LPARAM) -> windows_sys::core::BOOL {
        let m = unsafe { &mut *(d as *mut Moniteurs) };
        let mut mi: MONITORINFOEXW = unsafe { std::mem::zeroed() };
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(h, &mut mi as *mut _ as *mut MONITORINFO) } != 0 {
            let n = mi.szDevice.iter().position(|&c| c == 0).unwrap_or(32);
            m.noms.push(mi.szDevice[..=n.min(31)].to_vec());
        }
        let mut n = 0u32;
        if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(h, &mut n) } != 0 && n > 0 {
            let mut a: Vec<PHYSICAL_MONITOR> = vec![unsafe { std::mem::zeroed() }; n as usize];
            if unsafe { GetPhysicalMonitorsFromHMONITOR(h, n, a.as_mut_ptr()) } != 0 {
                for p in a {
                    let (mut mn, mut cur, mut mx) = (0, 0, 0);
                    if unsafe { GetMonitorBrightness(p.hPhysicalMonitor, &mut mn, &mut cur, &mut mx) } != 0 && mx > mn {
                        m.phys.push(Phys { h: p.hPhysicalMonitor as usize, min: mn, max: mx, orig: cur });
                    } else {
                        unsafe { DestroyPhysicalMonitor(p.hPhysicalMonitor) };
                    }
                }
            }
        }
        1
    }

    unsafe extern "system" fn rappel_nom(h: HMONITOR, _dc: HDC, _r: *mut RECT, d: LPARAM) -> windows_sys::core::BOOL {
        let noms = unsafe { &mut *(d as *mut Vec<Vec<u16>>) };
        let mut mi: MONITORINFOEXW = unsafe { std::mem::zeroed() };
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(h, &mut mi as *mut _ as *mut MONITORINFO) } != 0 {
            let n = mi.szDevice.iter().position(|&c| c == 0).unwrap_or(32);
            noms.push(mi.szDevice[..=n.min(31)].to_vec());
        }
        1
    }

    /// Noms des écrans seulement (sans ouvrir le DDC/CI).
    fn noms() -> Vec<Vec<u16>> {
        let mut v: Vec<Vec<u16>> = vec![];
        unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(rappel_nom), &mut v as *mut _ as LPARAM) };
        v
    }

    fn enumerer() -> Moniteurs {
        let mut m = Moniteurs { noms: vec![], phys: vec![] };
        unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(rappel), &mut m as *mut _ as LPARAM) };
        m
    }

    fn ecrire_ddc(p: &Phys, v: u32) {
        unsafe { SetMonitorBrightness(p.h as HANDLE, v.clamp(p.min, p.max)) };
    }

    fn rampe_partout(noms: &[Vec<u16>], rampe: &[u16; 768]) -> bool {
        let mut ok = !noms.is_empty();
        for n in noms {
            unsafe {
                let dc = CreateDCW(n.as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null());
                if dc.is_null() {
                    ok = false;
                    continue;
                }
                ok &= SetDeviceGammaRamp(dc, rampe.as_ptr() as *const _) != 0;
                DeleteDC(dc);
            }
        }
        ok
    }

    fn lire_garde() -> Option<Vec<u32>> {
        serde_json::from_slice(&std::fs::read(garde()).ok()?).ok()
    }

    /// Remet tout à la normale sans dépendre de l'app (raccourci d'urgence, `--urgence`, plantage).
    pub fn urgence() {
        let m = enumerer();
        rampe_partout(&m.noms, &Rendu { retro: None, gain: [1.0; 3] }.rampe());
        if let Some(g) = lire_garde() {
            for (p, v) in m.phys.iter().zip(g) {
                ecrire_ddc(p, v);
            }
        }
        let _ = std::fs::remove_file(garde());
        for p in &m.phys {
            unsafe { DestroyPhysicalMonitor(p.h as HANDLE) };
        }
    }

    pub struct Win {
        noms: Vec<Vec<u16>>,
        phys: Vec<Phys>,
        ddc: Option<mpsc::Sender<Option<u8>>>,
        loupe: bool,
        garde_posee: bool,
        /// dernière rampe posée par la voie gamma
        rampe: Option<[u16; 768]>,
    }

    impl Win {
        /// Restaure d'abord un éventuel état laissé par un plantage, puis lit les écrans.
        pub fn new() -> Win {
            let reste = lire_garde();
            let mut m = enumerer();
            rampe_partout(&m.noms, &Rendu { retro: None, gain: [1.0; 3] }.rampe());
            if let Some(g) = reste {
                for (p, v) in m.phys.iter_mut().zip(g) {
                    ecrire_ddc(p, v);
                    p.orig = v;
                }
                let _ = std::fs::remove_file(garde());
            }
            let ddc = (!m.phys.is_empty()).then(|| {
                let (tx, rx) = mpsc::channel::<Option<u8>>();
                let phys = m.phys.clone();
                // écritures DDC lentes (~50 ms) : thread à part, on ne garde que la dernière demande
                let _ = std::thread::Builder::new().name("ddc".into()).spawn(move || {
                    let mut ecrit: Vec<Option<u32>> = vec![None; phys.len()];
                    while let Ok(mut v) = rx.recv() {
                        while let Ok(w) = rx.try_recv() {
                            v = w;
                        }
                        for (i, p) in phys.iter().enumerate() {
                            let raw = match v {
                                None => p.orig,
                                Some(pct) => p.min + (p.max - p.min) * pct.min(100) as u32 / 100,
                            };
                            if ecrit[i] != Some(raw) {
                                ecrire_ddc(p, raw);
                                ecrit[i] = Some(raw);
                            }
                        }
                    }
                });
                tx
            });
            Win { noms: m.noms, phys: m.phys, ddc, loupe: false, garde_posee: false, rampe: None }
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
    }

    impl Drop for Win {
        fn drop(&mut self) {
            self.appliquer(&Rendu { retro: None, gain: [1.0; 3] });
        }
    }

    impl super::Ecran for Win {
        fn retro_orig(&self) -> Option<u8> {
            self.phys.first().map(|p| ((p.orig - p.min) * 100 / (p.max - p.min)) as u8)
        }

        fn appliquer(&mut self, r: &Rendu) -> Voie {
            let neutre = r.neutre();
            if !neutre && !self.garde_posee && !self.phys.is_empty() {
                let v: Vec<u32> = self.phys.iter().map(|p| p.orig).collect();
                if let Ok(j) = serde_json::to_vec(&v) {
                    let _ = std::fs::create_dir_all(crate::ecran::model::dossier());
                    let _ = socle::paths::write_atomic(&garde(), &j);
                }
                self.garde_posee = true;
            }
            if let Some(tx) = &self.ddc {
                let _ = tx.send(r.retro);
            }
            let rampe = Rendu { retro: None, ..*r }.rampe();
            self.rampe = None;
            let voie = if rampe_partout(&self.noms, &rampe) {
                self.loupe(None);
                self.rampe = Some(rampe);
                Voie::Gamma
            } else {
                rampe_partout(&self.noms, &Rendu { retro: None, gain: [1.0; 3] }.rampe());
                if self.loupe(Some(r.gain)) { Voie::Loupe } else { Voie::Echec }
            };
            if neutre && self.garde_posee {
                let _ = std::fs::remove_file(garde());
                self.garde_posee = false;
            }
            voie
        }

        fn intact(&self) -> bool {
            let Some(r) = &self.rampe else { return true };
            self.noms.iter().all(|n| unsafe {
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
}
