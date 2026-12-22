//! Affichage : résolution et fréquence en un clic ou par jeu, retour automatique.
//! Le changement vaut pour la session (jamais écrit dans le registre) : `retablir` revient au mode de
//! Windows, `rendre` (fin d'un jeu) à celui d'avant le jeu. Un mode choisi à la main se confirme : sans
//! réponse en 15 s, retour au précédent (écran resté noir).

use crate::{avis, stockage};
use egui::RichText;
use serde::{Deserialize, Serialize};
use socle::theme::Palette as Colors;
use socle::tr;
use std::time::{Duration, Instant};

/// Un mode : largeur, hauteur, fréquence.
type Mode = (u32, u32, u32);

/// Temps pour garder un mode choisi à la main.
const CONFIRMER: Duration = Duration::from_secs(15);

/// Les écrans vus par le module : vrais (Windows) ou faux (tests). `e` : nom de l'écran
/// (`\\.\DISPLAY1`).
pub trait Ecrans {
    /// L'écran principal du moment (il change quand on en branche un autre).
    fn principal(&self) -> Option<String>;
    /// Modes 32 bits, doublons possibles.
    fn modes(&self, e: &str) -> Vec<Mode>;
    fn actuel(&self, e: &str) -> Option<Mode>;
    /// Vérifie qu'un mode est possible, sans rien changer.
    fn tester(&mut self, e: &str, m: Mode) -> Result<(), String>;
    fn changer(&mut self, e: &str, m: Mode) -> Result<(), String>;
    /// Retour au mode enregistré dans Windows.
    fn defaut(&mut self, e: &str) -> Result<(), String>;
}

#[cfg(windows)]
struct Win;

#[cfg(windows)]
fn nom_w(e: &str) -> Vec<u16> {
    e.encode_utf16().chain([0]).collect()
}

#[cfg(windows)]
impl Win {
    fn lire(e: &[u16], i: u32) -> Option<windows_sys::Win32::Graphics::Gdi::DEVMODEW> {
        use windows_sys::Win32::Graphics::Gdi::{DEVMODEW, EnumDisplaySettingsW};
        // SAFETY : structure locale, `dmSize` renseigné, nom terminé par 0
        let mut dm: DEVMODEW = unsafe { std::mem::zeroed() };
        dm.dmSize = size_of::<DEVMODEW>() as u16;
        (unsafe { EnumDisplaySettingsW(e.as_ptr(), i, &mut dm) } != 0).then_some(dm)
    }
    fn essayer(e: &str, m: Mode, flags: u32) -> Result<(), String> {
        use windows_sys::Win32::Graphics::Gdi::*;
        // SAFETY : voir `lire` ; `flags` vaut CDS_TEST ou 0 (session seulement, pas de registre)
        let mut dm: DEVMODEW = unsafe { std::mem::zeroed() };
        dm.dmSize = size_of::<DEVMODEW>() as u16;
        dm.dmPelsWidth = m.0;
        dm.dmPelsHeight = m.1;
        dm.dmDisplayFrequency = m.2;
        dm.dmBitsPerPel = 32;
        dm.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY | DM_BITSPERPEL;
        match unsafe { ChangeDisplaySettingsExW(nom_w(e).as_ptr(), &dm, std::ptr::null_mut(), flags, std::ptr::null()) } {
            DISP_CHANGE_SUCCESSFUL => Ok(()),
            DISP_CHANGE_BADMODE => Err(tr!("Mode refusé par l'écran").into()),
            c => Err(tr!("Refusé par Windows ({c})", c = c)),
        }
    }
}

#[cfg(windows)]
impl Ecrans for Win {
    fn principal(&self) -> Option<String> {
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
                return Some(String::from_utf16_lossy(&d.DeviceName[..n]));
            }
        }
        None
    }
    fn modes(&self, e: &str) -> Vec<Mode> {
        let e = nom_w(e);
        (0..).map_while(|i| Win::lire(&e, i)).filter(|d| d.dmBitsPerPel == 32).map(|d| (d.dmPelsWidth, d.dmPelsHeight, d.dmDisplayFrequency)).collect()
    }
    fn actuel(&self, e: &str) -> Option<Mode> {
        let d = Win::lire(&nom_w(e), windows_sys::Win32::Graphics::Gdi::ENUM_CURRENT_SETTINGS)?;
        Some((d.dmPelsWidth, d.dmPelsHeight, d.dmDisplayFrequency))
    }
    fn tester(&mut self, e: &str, m: Mode) -> Result<(), String> {
        Win::essayer(e, m, windows_sys::Win32::Graphics::Gdi::CDS_TEST)
    }
    fn changer(&mut self, e: &str, m: Mode) -> Result<(), String> {
        Win::essayer(e, m, 0)
    }
    fn defaut(&mut self, e: &str) -> Result<(), String> {
        use windows_sys::Win32::Graphics::Gdi::*;
        // SAFETY : devmode nul = retour au mode enregistré
        match unsafe { ChangeDisplaySettingsExW(nom_w(e).as_ptr(), std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null()) } {
            DISP_CHANGE_SUCCESSFUL => Ok(()),
            c => Err(tr!("Retour impossible ({c})", c = c)),
        }
    }
}

/// Écrans factices des tests : rien n'est touché, tout est noté.
pub struct Faux {
    pub principal: String,
    pub modes: Vec<Mode>,
    pub defaut: Mode,
    /// mode de chaque écran, s'il a changé
    pub courant: std::collections::BTreeMap<String, Mode>,
    pub journal: Vec<String>,
}

impl Faux {
    pub fn new() -> Self {
        Faux { principal: "ECRAN1".into(), modes: vec![(1920, 1080, 60), (2560, 1440, 144), (2560, 1440, 60), (1920, 1080, 144), (2560, 1440, 144)], defaut: (2560, 1440, 144), courant: Default::default(), journal: vec![] }
    }
}

impl Ecrans for Faux {
    fn principal(&self) -> Option<String> {
        Some(self.principal.clone())
    }
    fn modes(&self, _: &str) -> Vec<Mode> {
        self.modes.clone()
    }
    fn actuel(&self, e: &str) -> Option<Mode> {
        Some(self.courant.get(e).copied().unwrap_or(self.defaut))
    }
    fn tester(&mut self, _: &str, m: Mode) -> Result<(), String> {
        self.journal.push(format!("test {}", code(m)));
        if self.modes.contains(&m) { Ok(()) } else { Err(tr!("Mode refusé par l'écran").into()) }
    }
    fn changer(&mut self, e: &str, m: Mode) -> Result<(), String> {
        self.journal.push(format!("change {}", code(m)));
        self.courant.insert(e.into(), m);
        Ok(())
    }
    fn defaut(&mut self, e: &str) -> Result<(), String> {
        self.journal.push("defaut".into());
        self.courant.remove(e);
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
    Garder,
    Refuser,
    Retablir,
    Ajouter,
    Retirer(usize),
}

pub struct Module {
    ecran: Box<dyn Ecrans>,
    r: Reglages,
    sale: bool,
    /// écran dont le mode n'est plus celui de Windows
    change: Option<String>,
    /// écran et mode d'avant le jeu en cours (None : aucun jeu n'a rien changé)
    avant: Option<(String, Mode)>,
    /// mode choisi à la main, pas encore gardé : écran, mode d'avant, fin du délai
    essai: Option<(String, Mode, Instant)>,
    modes: Vec<Mode>,
    lu: Instant,
}

impl Module {
    pub fn new(test: bool) -> Self {
        #[cfg(windows)]
        let ecran: Box<dyn Ecrans> = if test { Box::new(Faux::new()) } else { Box::new(Win) };
        #[cfg(not(windows))]
        let ecran: Box<dyn Ecrans> = Box::new(Faux::new());
        #[cfg(not(windows))]
        let _ = test;
        Self::avec(ecran)
    }

    pub fn avec(ecran: Box<dyn Ecrans>) -> Self {
        let mut m = Module { ecran, r: stockage::charger("affichage"), sale: false, change: None, avant: None, essai: None, modes: vec![], lu: Instant::now() };
        m.modes = m.lister();
        m
    }

    /// Modes distincts, du plus grand au plus petit, fréquence décroissante.
    fn lister(&self) -> Vec<Mode> {
        let mut v = self.ecran.principal().map(|e| self.ecran.modes(&e)).unwrap_or_default();
        v.sort_by_key(|&(w, h, hz)| std::cmp::Reverse((w as u64 * h as u64, w, hz)));
        v.dedup();
        v
    }

    /// Modes proposés, au format `2560x1440@144`.
    pub fn modes(&self) -> Vec<String> {
        self.modes.iter().map(|&m| code(m)).collect()
    }

    fn mode(&self) -> Option<Mode> {
        self.ecran.actuel(&self.ecran.principal()?)
    }

    pub fn actuel(&self) -> Option<String> {
        self.mode().map(code)
    }

    /// Change le mode de l'écran principal pour la session. Renvoie l'écran et le mode d'avant, ou
    /// None s'il y était déjà.
    fn poser(&mut self, m: Mode) -> Result<Option<(String, Mode)>, String> {
        let e = self.ecran.principal().ok_or(tr!("Aucun écran"))?;
        let avant = self.ecran.actuel(&e);
        if avant == Some(m) {
            return Ok(None);
        }
        self.ecran.tester(&e, m)?;
        self.ecran.changer(&e, m)?;
        self.change = Some(e.clone());
        Ok(avant.map(|a| (e, a)))
    }

    fn lire(mode: &str) -> Result<Mode, String> {
        analyser(mode).ok_or_else(|| tr!("Mode invalide : {m}", m = mode))
    }

    /// Mode choisi par l'utilisateur (ligne de commande). Texte du toast.
    pub fn choisir(&mut self, mode: &str) -> Result<String, String> {
        let m = Self::lire(mode)?;
        self.essai = None;
        Ok(match self.poser(m)? {
            None => tr!("Déjà en {m}", m = joli(m)),
            Some(_) => tr!("Affichage : {m}", m = joli(m)),
        })
    }

    /// Mode choisi d'un clic : à garder dans les 15 s, sinon le précédent revient.
    fn essayer(&mut self, mode: &str) -> Result<(), String> {
        let m = Self::lire(mode)?;
        // deux essais de suite : c'est au dernier mode gardé qu'on revient
        let garde = self.essai.take();
        let avant = self.poser(m)?;
        self.essai = garde.map(|(e, a, _)| (e, a)).or(avant).filter(|(_, a)| *a != m).map(|(e, a)| (e, a, Instant::now() + CONFIRMER));
        Ok(())
    }

    fn refuser(&mut self) {
        if let Some((e, m, _)) = self.essai.take() {
            avis::info(match self.ecran.changer(&e, m).or_else(|_| self.ecran.defaut(&e)) {
                Ok(()) => tr!("Affichage : {m}", m = joli(m)),
                Err(x) => x,
            });
        }
    }

    /// Mode d'un jeu : celui d'avant est noté pour `rendre`.
    pub fn appliquer(&mut self, mode: &str) -> Result<String, String> {
        let m = Self::lire(mode)?;
        self.refuser();
        Ok(match self.poser(m)? {
            None => tr!("Déjà en {m}", m = joli(m)),
            Some(a) => {
                self.avant.get_or_insert(a);
                tr!("Affichage : {m}", m = joli(m))
            }
        })
    }

    /// Fin du jeu : le mode d'avant, choisi par l'utilisateur ou celui de Windows.
    pub fn rendre(&mut self) {
        let Some((e, m)) = self.avant.take() else { return };
        if self.ecran.changer(&e, m).is_err() {
            let _ = self.ecran.defaut(&e);
        }
    }

    /// Revient au mode enregistré dans Windows, si on l'a changé.
    pub fn retablir(&mut self) -> Option<String> {
        self.change.is_some().then(|| self.revenir())
    }

    /// Le Centre a-t-il changé le mode (à rétablir après un plantage) ?
    pub fn change(&self) -> bool {
        self.change.is_some()
    }

    /// Retour au mode enregistré dans Windows, sans condition (reprise après un plantage).
    pub fn revenir_defaut(&mut self) {
        let _ = self.revenir();
    }

    fn revenir(&mut self) -> String {
        (self.avant, self.essai) = (None, None);
        let Some(e) = self.change.take().or_else(|| self.ecran.principal()) else { return tr!("Aucun écran").into() };
        match self.ecran.defaut(&e) {
            Ok(()) => tr!("Affichage rétabli").into(),
            Err(e) => e,
        }
    }

    pub fn resume(&self) -> String {
        self.mode().map(joli).unwrap_or_default()
    }

    /// `--mode <WxH@Hz|retablir>`
    pub fn cli(&mut self, args: &[String]) -> Option<Result<String, String>> {
        let i = args.iter().position(|a| a == "--mode")?;
        Some(match args.get(i + 1).map(String::as_str) {
            // autre processus que celui qui a changé : on rétablit sans condition
            Some("retablir") => Ok(self.revenir()),
            Some(m) => self.choisir(m),
            None => Err(tr!("Mode manquant : --mode <1920x1080@144|retablir>").into()),
        })
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, pal: &Colors) {
        if self.lu.elapsed() > Duration::from_secs(2) {
            self.modes = self.lister();
            self.lu = Instant::now();
        }
        let actuel = self.mode();
        let mut act = vec![];
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
        crate::dessin::section(ui, |_| ());
        socle::ui::section_header(ui, pal, tr!("MODE ACTUEL"));
        match actuel {
            Some(m) => ui.label(RichText::new(joli(m)).size(28.0).color(pal.text)),
            None => ui.label(RichText::new(tr!("Indisponible")).color(pal.muted)),
        };
        if let Some((_, _, fin)) = &self.essai {
            // l'écran a suivi : l'utilisateur voit ces boutons ; sinon il n'a rien à faire
            let reste = fin.saturating_duration_since(Instant::now()).as_secs_f32().ceil() as u32;
            ui.horizontal(|ui| {
                if ui.add(crate::dessin::primaire(pal, tr!("Garder ({n} s)", n = reste))).clicked() {
                    act.push(Action::Garder);
                }
                if ui.button(tr!("Revenir")).clicked() {
                    act.push(Action::Refuser);
                }
            });
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        } else if self.change() && ui.button(tr!("Rétablir")).clicked() {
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
            Action::Mode(m) => {
                if let Err(e) = self.essayer(&m) {
                    avis::erreur(e);
                }
            }
            Action::Garder => self.essai = None,
            Action::Refuser => self.refuser(),
            Action::Retablir => avis::ok(self.revenir()),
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

    /// Personne n'a gardé le mode choisi : retour au précédent.
    pub fn tick(&mut self) -> Option<Duration> {
        let fin = self.essai.as_ref()?.2;
        let now = Instant::now();
        if now >= fin {
            self.refuser();
            return None;
        }
        Some(fin - now)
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
        assert_eq!(m.avant, Some(("ECRAN1".into(), (2560, 1440, 144))));
        assert!(m.retablir().is_some());
        assert_eq!(m.actuel().as_deref(), Some("2560x1440@144"));
        assert_eq!(m.retablir(), None);
    }

    /// Le jeu fini, c'est le mode choisi par l'utilisateur qui revient, pas celui de Windows.
    #[test]
    fn jeu_fini_mode_choisi_rendu() {
        let mut m = faux();
        m.choisir("1920x1080@60").unwrap();
        m.appliquer("2560x1440@60").unwrap();
        m.rendre();
        assert_eq!(m.actuel().as_deref(), Some("1920x1080@60"));
        assert!(m.change(), "toujours pas le mode de Windows");
        m.rendre();
        assert_eq!(m.actuel().as_deref(), Some("1920x1080@60"));
        m.retablir();
        assert_eq!(m.actuel().as_deref(), Some("2560x1440@144"));
    }

    /// Sans réponse en 15 s, le mode d'avant revient ; gardé, il reste.
    #[test]
    fn mode_a_confirmer() {
        let mut m = faux();
        m.agir(Action::Mode("1920x1080@60".into()));
        assert_eq!(m.actuel().as_deref(), Some("1920x1080@60"));
        assert!(m.tick().is_some_and(|d| d <= CONFIRMER && d > Duration::from_secs(10)), "réveil prévu");
        m.essai.as_mut().unwrap().2 = Instant::now();
        assert_eq!(m.tick(), None);
        assert_eq!(m.actuel().as_deref(), Some("2560x1440@144"));
        // deux essais de suite, le deuxième refusé : retour au dernier mode gardé
        m.agir(Action::Mode("1920x1080@60".into()));
        m.agir(Action::Garder);
        assert_eq!(m.tick(), None);
        m.agir(Action::Mode("1920x1080@144".into()));
        m.agir(Action::Mode("2560x1440@60".into()));
        m.agir(Action::Refuser);
        assert_eq!(m.actuel().as_deref(), Some("1920x1080@60"));
        // revenu soi-même au mode de départ : plus rien à confirmer
        m.agir(Action::Mode("1920x1080@144".into()));
        m.agir(Action::Mode("1920x1080@60".into()));
        assert_eq!(m.tick(), None);
    }

    /// Un autre écran devient principal ; c'est lui que l'on change, et l'ancien est rendu.
    #[test]
    fn ecran_principal_change() {
        struct P(std::rc::Rc<std::cell::RefCell<Faux>>);
        impl Ecrans for P {
            fn principal(&self) -> Option<String> { self.0.borrow().principal() }
            fn modes(&self, e: &str) -> Vec<Mode> { self.0.borrow().modes(e) }
            fn actuel(&self, e: &str) -> Option<Mode> { self.0.borrow().actuel(e) }
            fn tester(&mut self, e: &str, m: Mode) -> Result<(), String> { self.0.borrow_mut().tester(e, m) }
            fn changer(&mut self, e: &str, m: Mode) -> Result<(), String> { self.0.borrow_mut().changer(e, m) }
            fn defaut(&mut self, e: &str) -> Result<(), String> { self.0.borrow_mut().defaut(e) }
        }
        let f = std::rc::Rc::new(std::cell::RefCell::new(Faux::new()));
        let mut m = Module::avec(Box::new(P(f.clone())));
        m.appliquer("1920x1080@60").unwrap();
        f.borrow_mut().principal = "ECRAN2".into();
        assert_eq!(m.actuel().as_deref(), Some("2560x1440@144"), "le nouvel écran principal");
        m.rendre();
        assert_eq!(f.borrow().actuel("ECRAN1"), Some((2560, 1440, 144)), "l'écran du jeu est rendu");
        m.choisir("1920x1080@144").unwrap();
        assert_eq!((f.borrow().actuel("ECRAN1"), f.borrow().actuel("ECRAN2")), (Some((2560, 1440, 144)), Some((1920, 1080, 144))));
    }

    #[test]
    fn mode_refuse_ou_invalide() {
        let mut m = faux();
        assert!(m.appliquer("800x600@60").is_err());
        assert!(m.appliquer("n'importe quoi").is_err());
        assert!(m.appliquer("2560x1440@144").is_ok());
        assert!(m.avant.is_none() && !m.change(), "déjà dans ce mode : rien changé");
    }

    #[test]
    fn favoris() {
        let mut m = faux();
        m.r.favoris.clear();
        m.agir(Action::Ajouter);
        m.agir(Action::Mode("1920x1080@60".into()));
        m.agir(Action::Ajouter);
        m.agir(Action::Garder);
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
        let m = Module::avec(Box::new(Win));
        println!("{:?} / {} modes", m.actuel(), m.modes().len());
        if let Some(a) = m.actuel() {
            assert!(m.modes().contains(&a));
        }
    }
}
