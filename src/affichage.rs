//! Affichage : résolution et fréquence en un clic ou par jeu, retour automatique.
//! Le changement vaut pour la session (jamais écrit dans le registre) : `retablir` revient au mode de Windows.

use crate::{avis, stockage};
use egui::RichText;
use serde::{Deserialize, Serialize};
use socle::theme::Palette as Colors;
use socle::tr;
use std::time::{Duration, Instant};

/// Un mode : largeur, hauteur, fréquence.
type Mode = (u32, u32, u32);

/// L'écran vu par le module : vrai (Windows) ou faux (tests).
pub trait Ecrans {
    /// Modes 32 bits de l'écran principal, doublons possibles.
    fn modes(&self) -> Vec<Mode>;
    fn actuel(&self) -> Option<Mode>;
    /// Vérifie qu'un mode est possible, sans rien changer.
    fn tester(&mut self, m: Mode) -> Result<(), String>;
    fn changer(&mut self, m: Mode) -> Result<(), String>;
    /// Retour au mode enregistré dans Windows.
    fn defaut(&mut self) -> Result<(), String>;
}

#[cfg(windows)]
struct Win {
    /// nom de l'écran principal, terminé par 0 (`\\.\DISPLAY1`)
    nom: Vec<u16>,
}

#[cfg(windows)]
impl Win {
    fn new() -> Option<Self> {
        use windows_sys::Win32::Graphics::Gdi::{DISPLAY_DEVICE_PRIMARY_DEVICE, DISPLAY_DEVICEW, EnumDisplayDevicesW};
        for i in 0.. {
            // SAFETY : structure locale initialisée, `cb` renseigné
            let mut d: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
            d.cb = size_of::<DISPLAY_DEVICEW>() as u32;
            if unsafe { EnumDisplayDevicesW(std::ptr::null(), i, &mut d, 0) } == 0 {
                return None;
            }
            if d.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE != 0 {
                let n = d.DeviceName.iter().position(|&c| c == 0).unwrap_or(d.DeviceName.len());
                let mut nom = d.DeviceName[..n].to_vec();
                nom.push(0);
                return Some(Win { nom });
            }
        }
        None
    }
    fn lire(&self, i: u32) -> Option<windows_sys::Win32::Graphics::Gdi::DEVMODEW> {
        use windows_sys::Win32::Graphics::Gdi::{DEVMODEW, EnumDisplaySettingsW};
        // SAFETY : structure locale, `dmSize` renseigné, nom terminé par 0
        let mut dm: DEVMODEW = unsafe { std::mem::zeroed() };
        dm.dmSize = size_of::<DEVMODEW>() as u16;
        (unsafe { EnumDisplaySettingsW(self.nom.as_ptr(), i, &mut dm) } != 0).then_some(dm)
    }
    fn essayer(&self, m: Mode, flags: u32) -> Result<(), String> {
        use windows_sys::Win32::Graphics::Gdi::*;
        // SAFETY : voir `lire` ; `flags` vaut CDS_TEST ou 0 (session seulement, pas de registre)
        let mut dm: DEVMODEW = unsafe { std::mem::zeroed() };
        dm.dmSize = size_of::<DEVMODEW>() as u16;
        dm.dmPelsWidth = m.0;
        dm.dmPelsHeight = m.1;
        dm.dmDisplayFrequency = m.2;
        dm.dmBitsPerPel = 32;
        dm.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY | DM_BITSPERPEL;
        match unsafe { ChangeDisplaySettingsExW(self.nom.as_ptr(), &dm, std::ptr::null_mut(), flags, std::ptr::null()) } {
            DISP_CHANGE_SUCCESSFUL => Ok(()),
            DISP_CHANGE_BADMODE => Err(tr!("Mode refusé par l'écran").into()),
            c => Err(tr!("Refusé par Windows ({c})", c = c)),
        }
    }
}

#[cfg(windows)]
impl Ecrans for Win {
    fn modes(&self) -> Vec<Mode> {
        (0..).map_while(|i| self.lire(i)).filter(|d| d.dmBitsPerPel == 32).map(|d| (d.dmPelsWidth, d.dmPelsHeight, d.dmDisplayFrequency)).collect()
    }
    fn actuel(&self) -> Option<Mode> {
        let d = self.lire(windows_sys::Win32::Graphics::Gdi::ENUM_CURRENT_SETTINGS)?;
        Some((d.dmPelsWidth, d.dmPelsHeight, d.dmDisplayFrequency))
    }
    fn tester(&mut self, m: Mode) -> Result<(), String> {
        self.essayer(m, windows_sys::Win32::Graphics::Gdi::CDS_TEST)
    }
    fn changer(&mut self, m: Mode) -> Result<(), String> {
        self.essayer(m, 0)
    }
    fn defaut(&mut self) -> Result<(), String> {
        use windows_sys::Win32::Graphics::Gdi::*;
        // SAFETY : devmode nul = retour au mode enregistré
        match unsafe { ChangeDisplaySettingsExW(self.nom.as_ptr(), std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null()) } {
            DISP_CHANGE_SUCCESSFUL => Ok(()),
            c => Err(tr!("Retour impossible ({c})", c = c)),
        }
    }
}

/// Écran sans écran (pas de Windows, ou aucun écran principal trouvé).
struct Aucun;

impl Ecrans for Aucun {
    fn modes(&self) -> Vec<Mode> {
        vec![]
    }
    fn actuel(&self) -> Option<Mode> {
        None
    }
    fn tester(&mut self, _: Mode) -> Result<(), String> {
        Err(tr!("Aucun écran").into())
    }
    fn changer(&mut self, m: Mode) -> Result<(), String> {
        self.tester(m)
    }
    fn defaut(&mut self) -> Result<(), String> {
        self.tester((0, 0, 0))
    }
}

/// Écran factice des tests : rien n'est touché, tout est noté.
pub struct Faux {
    pub modes: Vec<Mode>,
    pub courant: Mode,
    pub defaut: Mode,
    pub journal: Vec<String>,
}

impl Faux {
    pub fn new() -> Self {
        let m = (2560, 1440, 144);
        Faux { modes: vec![(1920, 1080, 60), (2560, 1440, 144), (2560, 1440, 60), (1920, 1080, 144), (2560, 1440, 144)], courant: m, defaut: m, journal: vec![] }
    }
}

impl Ecrans for Faux {
    fn modes(&self) -> Vec<Mode> {
        self.modes.clone()
    }
    fn actuel(&self) -> Option<Mode> {
        Some(self.courant)
    }
    fn tester(&mut self, m: Mode) -> Result<(), String> {
        self.journal.push(format!("test {}", code(m)));
        if self.modes.contains(&m) { Ok(()) } else { Err(tr!("Mode refusé par l'écran").into()) }
    }
    fn changer(&mut self, m: Mode) -> Result<(), String> {
        self.journal.push(format!("change {}", code(m)));
        self.courant = m;
        Ok(())
    }
    fn defaut(&mut self) -> Result<(), String> {
        self.journal.push("defaut".into());
        self.courant = self.defaut;
        Ok(())
    }
}

/// `(2560, 1440, 144)` → `"2560x1440@144"`.
fn code((w, h, hz): Mode) -> String {
    format!("{w}x{h}@{hz}")
}

/// `"2560x1440@144"` → mode ; refuse tout le reste.
fn analyser(s: &str) -> Option<Mode> {
    let (r, hz) = s.trim().split_once('@')?;
    let (w, h) = r.split_once('x')?;
    let m = (w.parse().ok()?, h.parse().ok()?, hz.parse().ok()?);
    (m.0 > 0 && m.1 > 0 && m.2 > 0).then_some(m)
}

/// `"5120 × 1440 · 240 Hz"`
fn joli((w, h, hz): Mode) -> String {
    format!("{w} × {h} · {hz} Hz")
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Reglages {
    favoris: Vec<String>,
}

enum Action {
    Mode(String),
    Retablir,
    Ajouter,
    Retirer(usize),
}

pub struct Module {
    ecran: Box<dyn Ecrans>,
    r: Reglages,
    sale: bool,
    /// mode d'avant notre premier changement (None = on n'a rien changé)
    avant: Option<Mode>,
    modes: Vec<Mode>,
    lu: Instant,
}

impl Module {
    pub fn new(test: bool) -> Self {
        #[cfg(windows)]
        let ecran: Box<dyn Ecrans> = if test { Box::new(Faux::new()) } else { Win::new().map_or(Box::new(Aucun) as Box<dyn Ecrans>, |w| Box::new(w)) };
        #[cfg(not(windows))]
        let ecran: Box<dyn Ecrans> = if test { Box::new(Faux::new()) } else { Box::new(Aucun) };
        Self::avec(ecran)
    }

    pub fn avec(ecran: Box<dyn Ecrans>) -> Self {
        let mut m = Module { ecran, r: stockage::charger("affichage"), sale: false, avant: None, modes: vec![], lu: Instant::now() };
        m.modes = m.lister();
        m
    }

    /// Modes distincts, du plus grand au plus petit, fréquence décroissante.
    fn lister(&self) -> Vec<Mode> {
        let mut v = self.ecran.modes();
        v.sort_by_key(|&(w, h, hz)| std::cmp::Reverse((w as u64 * h as u64, w, hz)));
        v.dedup();
        v
    }

    /// Modes proposés, au format `2560x1440@144`.
    pub fn modes(&self) -> Vec<String> {
        self.modes.iter().map(|&m| code(m)).collect()
    }

    pub fn actuel(&self) -> Option<String> {
        self.ecran.actuel().map(code)
    }

    /// Change le mode pour la session (pas enregistré dans Windows). Texte du toast.
    pub fn appliquer(&mut self, mode: &str) -> Result<String, String> {
        let m = analyser(mode).ok_or_else(|| tr!("Mode invalide : {m}", m = mode))?;
        let avant = self.ecran.actuel();
        if avant == Some(m) {
            return Ok(tr!("Déjà en {m}", m = joli(m)));
        }
        self.ecran.tester(m)?;
        self.ecran.changer(m)?;
        if self.avant.is_none() {
            self.avant = avant;
        }
        Ok(tr!("Affichage : {m}", m = joli(m)))
    }

    /// Revient au mode enregistré dans Windows, si on l'a changé.
    pub fn retablir(&mut self) -> Option<String> {
        self.avant.take()?;
        Some(self.revenir())
    }

    /// Le Centre a-t-il changé le mode (à rétablir après un plantage) ?
    pub fn change(&self) -> bool {
        self.avant.is_some()
    }

    /// Retour au mode enregistré dans Windows, sans condition (reprise après un plantage).
    pub fn revenir_defaut(&mut self) {
        self.avant = None;
        let _ = self.revenir();
    }

    fn revenir(&mut self) -> String {
        match self.ecran.defaut() {
            Ok(()) => tr!("Affichage rétabli").into(),
            Err(e) => e,
        }
    }

    pub fn resume(&self) -> String {
        self.ecran.actuel().map(joli).unwrap_or_default()
    }

    /// `--mode <WxH@Hz|retablir>`
    pub fn cli(&mut self, args: &[String]) -> Option<Result<String, String>> {
        let i = args.iter().position(|a| a == "--mode")?;
        Some(match args.get(i + 1).map(String::as_str) {
            // autre processus que celui qui a changé : on rétablit sans condition
            Some("retablir") => {
                self.avant = None;
                self.ecran.defaut().map(|_| tr!("Affichage rétabli").into())
            }
            Some(m) => self.appliquer(m),
            None => Err(tr!("Mode manquant : --mode <1920x1080@144|retablir>").into()),
        })
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, pal: &Colors) {
        if self.lu.elapsed() > Duration::from_secs(2) {
            self.modes = self.lister();
            self.lu = Instant::now();
        }
        let actuel = self.ecran.actuel();
        let mut act = vec![];
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
        crate::dessin::section(ui, |_| ());
        socle::ui::section_header(ui, pal, tr!("MODE ACTUEL"));
        match actuel {
            Some(m) => ui.label(RichText::new(joli(m)).size(28.0).color(pal.text)),
            None => ui.label(RichText::new(tr!("Indisponible")).color(pal.muted)),
        };
        if self.avant.is_some() && ui.button(tr!("Rétablir")).clicked() {
            act.push(Action::Retablir);
        }
        ui.add_space(12.0);

        crate::dessin::section(ui, |_| ());
        socle::ui::section_header(ui, pal, tr!("FAVORIS"));
        if self.r.favoris.is_empty() {
            ui.label(RichText::new(tr!("Aucun")).color(pal.muted));
        }
        for (i, f) in self.r.favoris.iter().enumerate() {
            let Some(m) = analyser(f) else { continue };
            ui.horizontal(|ui| {
                if ui.add_sized([220.0, crate::dessin::haut(ui, 30.0)], egui::Button::selectable(actuel == Some(m), joli(m))).clicked() {
                    act.push(Action::Mode(f.clone()));
                }
                if ui.button("×").on_hover_text(tr!("Retirer")).clicked() {
                    act.push(Action::Retirer(i));
                }
            });
        }
        if actuel.is_some_and(|m| !self.r.favoris.contains(&code(m))) && ui.button(tr!("+ Favori")).on_hover_text(tr!("Ajouter ce mode")).clicked() {
            act.push(Action::Ajouter);
        }
        ui.add_space(12.0);

        crate::dessin::section(ui, |_| ());
        socle::ui::section_header(ui, pal, tr!("TOUS LES MODES"));
        let mut i = 0;
        while i < self.modes.len() {
            let (w, h, _) = self.modes[i];
            let fin = self.modes[i..].iter().position(|m| (m.0, m.1) != (w, h)).map_or(self.modes.len(), |n| i + n);
            ui.horizontal_wrapped(|ui| {
                ui.add_sized([110.0, crate::dessin::haut(ui, 28.0)], egui::Label::new(RichText::new(format!("{w} × {h}")).color(pal.text)));
                for &m in &self.modes[i..fin] {
                    if ui.add(egui::Button::selectable(actuel == Some(m), format!("{} Hz", m.2))).clicked() {
                        act.push(Action::Mode(code(m)));
                    }
                }
            });
            i = fin;
        }
        for a in act {
            self.agir(a);
        }
    }

    fn agir(&mut self, a: Action) {
        match a {
            Action::Mode(m) => match self.appliquer(&m) {
                Ok(t) => avis::ok(t),
                Err(e) => avis::erreur(e),
            },
            Action::Retablir => {
                self.avant = None;
                avis::ok(self.revenir());
            }
            Action::Ajouter => {
                if let Some(m) = self.actuel() {
                    self.r.favoris.push(m);
                    self.sale = true;
                }
            }
            Action::Retirer(i) if i < self.r.favoris.len() => {
                self.r.favoris.remove(i);
                self.sale = true;
            }
            Action::Retirer(_) => {}
        }
    }

    pub fn tick(&mut self) -> Option<Duration> {
        None
    }

    pub fn flush(&mut self) {
        if self.sale {
            match stockage::sauver("affichage", &self.r) {
                Ok(()) => self.sale = false,
                Err(e) => avis::erreur(e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn faux() -> Module {
        Module::avec(Box::new(Faux::new()))
    }

    #[test]
    fn format_et_analyse() {
        assert_eq!(code((2560, 1440, 144)), "2560x1440@144");
        assert_eq!(analyser("2560x1440@144"), Some((2560, 1440, 144)));
        for mauvais in ["", "2560x1440", "axb@c", "0x0@0", "1920x1080@", "retablir"] {
            assert_eq!(analyser(mauvais), None, "{mauvais}");
        }
        assert_eq!(joli((5120, 1440, 240)), "5120 × 1440 · 240 Hz");
    }

    #[test]
    fn tri_et_doublons() {
        assert_eq!(faux().modes(), ["2560x1440@144", "2560x1440@60", "1920x1080@144", "1920x1080@60"]);
        assert_eq!(faux().resume(), "2560 × 1440 · 144 Hz");
    }

    #[test]
    fn appliquer_puis_retablir() {
        let mut m = faux();
        assert_eq!(m.retablir(), None);
        assert!(m.appliquer("1920x1080@60").is_ok());
        assert!(m.appliquer("1920x1080@144").is_ok());
        assert_eq!(m.actuel().as_deref(), Some("1920x1080@144"));
        assert_eq!(m.avant, Some((2560, 1440, 144)));
        assert!(m.retablir().is_some());
        assert_eq!(m.actuel().as_deref(), Some("2560x1440@144"));
        assert_eq!(m.retablir(), None);
    }

    #[test]
    fn mode_refuse_ou_invalide() {
        let mut m = faux();
        assert!(m.appliquer("800x600@60").is_err());
        assert!(m.appliquer("n'importe quoi").is_err());
        assert_eq!(m.avant, None);
        assert!(m.appliquer("2560x1440@144").is_ok());
        assert_eq!(m.avant, None, "déjà dans ce mode : rien changé");
    }

    #[test]
    fn favoris() {
        let mut m = faux();
        m.r.favoris.clear();
        m.agir(Action::Ajouter);
        m.agir(Action::Mode("1920x1080@60".into()));
        m.agir(Action::Ajouter);
        assert_eq!(m.r.favoris, ["2560x1440@144", "1920x1080@60"]);
        m.agir(Action::Retirer(0));
        m.agir(Action::Retirer(9));
        assert_eq!(m.r.favoris, ["1920x1080@60"]);
        m.flush();
        assert!(!m.sale);
        let r: Reglages = stockage::charger("affichage");
        assert_eq!(r.favoris, ["1920x1080@60"]);
    }

    #[test]
    fn ligne_de_commande() {
        let a = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        let mut m = faux();
        assert!(m.cli(&a("--autre")).is_none());
        assert!(matches!(m.cli(&a("--mode 1920x1080@60")), Some(Ok(_))));
        assert!(matches!(m.cli(&a("--mode retablir")), Some(Ok(_))));
        assert_eq!(m.actuel().as_deref(), Some("2560x1440@144"));
        assert!(matches!(m.cli(&a("--mode")), Some(Err(_))));
    }

    /// Lecture seule sur le vrai écran : aucun changement.
    #[cfg(windows)]
    #[test]
    fn vrai_ecran_lecture() {
        if let Some(w) = Win::new() {
            let m = Module::avec(Box::new(w));
            println!("{:?} / {} modes", m.actuel(), m.modes().len());
            if let Some(a) = m.actuel() {
                assert!(m.modes().contains(&a));
            }
        }
    }
}
