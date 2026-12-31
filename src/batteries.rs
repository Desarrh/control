//! Batteries des appareils Bluetooth et des manettes : lecture seule, rare, sur un fil à part
//! (`win.rs`). Aucun appareil n'est appairé, connecté, déconnecté ni interrogé directement : on
//! lit ce que Windows sait déjà, donc rien ne se réveille.
//!
//! Windows garde la dernière valeur reçue, même des mois après, et n'en donne pas la date. Control
//! date donc lui-même chaque valeur au moment où il la voit changer (`batteries.json`) ; sans
//! changement observé, la date est inconnue et l'affichage le dit. L'alerte (moins de 15 %) ne part
//! que sur une valeur datée et récente, une fois par décharge.

mod win;
pub use win::reveiller;

use egui::{Align2, Color32, Pos2, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use serde::{Deserialize, Serialize};
use socle::icons::{self, Icon};
use socle::theme::Palette as Colors;
use socle::tr;
use std::collections::{BTreeMap, HashMap};
use std::sync::mpsc::Receiver;

/// Alerte sous ce pourcentage.
const BAS: u8 = 15;
/// Une nouvelle alerte n'est possible qu'après être remonté jusque-là (recharge).
const RECHARGE: u8 = 25;
/// Au-delà (secondes), une valeur est présentée comme ancienne.
const ANCIEN: u64 = 6 * 3600;
/// Deux lectures plus espacées que ça : on ne sait pas quand la valeur a changé entre les deux.
const TROU: u64 = 15 * 60;
/// Juste après la connexion, Windows peut encore donner la valeur d'avant.
const STABLE: u64 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Genre {
    Casque,
    Enceinte,
    Souris,
    Clavier,
    Manette,
    Telephone,
    Autre,
}

impl Genre {
    fn id(self) -> &'static str {
        match self {
            Genre::Casque => "casque",
            Genre::Enceinte => "enceinte",
            Genre::Souris => "souris",
            Genre::Clavier => "clavier",
            Genre::Manette => "manette",
            Genre::Telephone => "telephone",
            Genre::Autre => "autre",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Charge {
    Pct(u8),
    /// manette XInput : 0 vide, 1 faible, 2 moyenne, 3 pleine (Windows ne donne pas mieux)
    Niveau(u8),
}

impl Charge {
    fn basse(self) -> bool {
        matches!(self, Charge::Pct(p) if p < BAS) || self == Charge::Niveau(0)
    }
    fn rechargee(self) -> bool {
        matches!(self, Charge::Pct(p) if p >= RECHARGE) || matches!(self, Charge::Niveau(n) if n >= 2)
    }
    fn texte(self) -> String {
        match self {
            Charge::Pct(p) => format!("{p} %"),
            Charge::Niveau(0) => tr!("presque vide").into(),
            Charge::Niveau(1) => tr!("faible").into(),
            Charge::Niveau(2) => tr!("moyenne").into(),
            Charge::Niveau(_) => tr!("pleine").into(),
        }
    }
}

/// Un appareil appairé (ou une manette branchée), tel que Windows le décrit.
#[derive(Clone, Debug, PartialEq)]
pub struct Appareil {
    pub id: String,
    pub nom: String,
    pub genre: Genre,
    pub connecte: bool,
    /// `None` : l'appareil ne communique rien
    pub charge: Option<Charge>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Memoire {
    charge: Charge,
    /// quand Control a vu arriver cette valeur (secondes Unix) ; `None` : on ne sait pas
    date: Option<u64>,
    /// alerte déjà donnée pour cette décharge
    alerte: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Reglages {
    /// décochée à l'installation ; un fichier d'avant sans ce champ garde l'alerte
    #[serde(default = "oui")]
    alerte: bool,
    /// dernière lecture (secondes Unix)
    lu: u64,
    valeurs: BTreeMap<String, Memoire>,
}

fn oui() -> bool {
    true
}

impl Default for Reglages {
    fn default() -> Self {
        Reglages { alerte: false, lu: 0, valeurs: BTreeMap::new() }
    }
}

impl Reglages {
    /// Nouvelle lecture : date ce qui a changé, oublie les appareils retirés. Vrai s'il faut
    /// enregistrer. Les appareils déconnectés comptent aussi : c'est ce qui permet de
    /// reconnaître, à la reconnexion, une valeur neuve d'une valeur restée là.
    fn suivre(&mut self, lus: &[Appareil], now: u64) -> bool {
        let avant = self.valeurs.clone();
        let continu = now.saturating_sub(self.lu) <= TROU;
        self.lu = now;
        self.valeurs.retain(|id, _| lus.iter().any(|a| a.id == *id));
        for a in lus {
            let Some(c) = a.charge else {
                self.valeurs.remove(&a.id);
                continue;
            };
            match self.valeurs.get_mut(&a.id) {
                None => {
                    self.valeurs.insert(a.id.clone(), Memoire { charge: c, date: None, alerte: false });
                }
                Some(m) if m.charge != c => {
                    m.charge = c;
                    m.date = continu.then_some(now);
                    m.alerte &= !c.rechargee();
                }
                Some(_) => {}
            }
            // XInput répond pour la manette branchée maintenant : toujours actuel
            if let Some(m) = self.valeurs.get_mut(&a.id)
                && a.connecte && matches!(c, Charge::Niveau(_)) && m.date.is_none_or(|d| now.saturating_sub(d) > ANCIEN / 2) {
                    m.date = Some(now);
                }
        }
        self.valeurs != avant
    }

    fn date(&self, id: &str) -> Option<u64> {
        self.valeurs.get(id).and_then(|m| m.date)
    }
}

fn ancienne(date: Option<u64>, now: u64) -> bool {
    date.is_none_or(|d| now.saturating_sub(d) > ANCIEN)
}

/// « relevé il y a 7 h », seulement si la valeur est ancienne ou de date inconnue.
fn age(date: Option<u64>, now: u64) -> Option<String> {
    let Some(d) = date else { return Some(tr!("date inconnue").into()) };
    let h = now.saturating_sub(d) / 3600;
    ancienne(date, now).then(|| if h < 48 { tr!("il y a {n} h", n = h) } else { tr!("il y a {n} j", n = h / 24) })
}

fn maintenant() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Appareils inventés (mode test et captures).
fn demo(now: u64) -> (Vec<Appareil>, Reglages) {
    let a = |id: &str, nom: &str, genre, connecte, charge| Appareil { id: id.into(), nom: nom.into(), genre, connecte, charge };
    let v = vec![
        a("1", "Studio Headphones", Genre::Casque, true, Some(Charge::Pct(80))),
        a("2", "Travel Mouse", Genre::Souris, true, Some(Charge::Pct(12))),
        a("3", "Game Controller", Genre::Manette, true, Some(Charge::Pct(55))),
        a("4", "Desk Speaker", Genre::Enceinte, true, None),
        a("5", "Old Earbuds", Genre::Casque, false, Some(Charge::Pct(40))),
    ];
    let mut r = Reglages { lu: now, ..Default::default() };
    for (id, p, il_y_a) in [("1", 80, 600), ("2", 12, 1200), ("3", 55, 9 * 3600)] {
        r.valeurs.insert(id.into(), Memoire { charge: Charge::Pct(p), date: Some(now - il_y_a), alerte: true });
    }
    (v, r)
}

pub struct Module {
    r: Reglages,
    appareils: Vec<Appareil>,
    /// depuis quand chaque appareil est connecté (vu par Control)
    connectes: HashMap<String, u64>,
    rx: Option<Receiver<Vec<Appareil>>>,
    sale: bool,
}

impl Module {
    pub fn new(test: bool) -> Self {
        let m = Module { r: Reglages::default(), appareils: vec![], connectes: HashMap::new(), rx: None, sale: false };
        if test {
            // règle n° 0 : ni lecture de la vraie machine, ni fil
            let (appareils, r) = demo(maintenant());
            return Module { appareils, r, ..m };
        }
        Module { r: crate::stockage::charger("batteries"), rx: Some(win::demarrer()), ..m }
    }

    /// Reprend la dernière lecture arrivée.
    pub fn recevoir(&mut self) {
        if let Some(l) = self.rx.as_ref().and_then(|rx| rx.try_iter().last()) {
            self.appliquer(l, maintenant());
        }
    }

    fn appliquer(&mut self, l: Vec<Appareil>, now: u64) {
        self.sale |= self.r.suivre(&l, now);
        self.connectes.retain(|id, _| l.iter().any(|a| a.connecte && a.id == *id));
        for a in l.iter().filter(|a| a.connecte) {
            self.connectes.entry(a.id.clone()).or_insert(now);
        }
        self.appareils = l;
    }

    /// Batterie basse à signaler maintenant. `occupe` (jeu, plein écran, absent) n'est demandé que
    /// s'il y a quelque chose à dire ; l'alerte attend alors, elle n'est pas perdue.
    pub fn alerte(&mut self, occupe: impl FnOnce() -> bool) -> Option<String> {
        self.alerte_a(maintenant(), occupe)
    }

    fn alerte_a(&mut self, now: u64, occupe: impl FnOnce() -> bool) -> Option<String> {
        if !self.r.alerte {
            return None;
        }
        let a = self.appareils.iter().find(|a| {
            self.connectes.get(&a.id).is_some_and(|d| now.saturating_sub(*d) >= STABLE)
                && a.charge.is_some_and(Charge::basse)
                && self.r.valeurs.get(&a.id).is_some_and(|m| !m.alerte && !ancienne(m.date, now))
        })?;
        if occupe() {
            return None;
        }
        self.r.valeurs.get_mut(&a.id)?.alerte = true;
        self.sale = true;
        Some(tr!("Batterie faible : {nom}, {p}", nom = a.nom, p = a.charge?.texte()))
    }

    pub fn flush(&mut self) {
        if std::mem::take(&mut self.sale)
            && let Err(e) = crate::stockage::sauver("batteries", &self.r) {
                crate::avis::erreur(e);
            }
    }

    /// Accueil, à droite de l'heure : une pastille par appareil connecté. Vrai si on a cliqué.
    /// Rien n'est dessiné sans appareil ; ce qui ne tient pas est compté (« +2 »).
    pub fn accueil(&self, ui: &mut Ui, p: &Colors, zone: Rect) -> bool {
        let now = maintenant();
        let (h, e) = (crate::dessin::haut(ui, 36.0), 10.0);
        let galley = |t: String, f, c: Color32, max: f32| {
            let mut j = egui::text::LayoutJob::simple_singleline(t, f, c);
            j.wrap = egui::text::TextWrapping::truncate_at_width(max);
            ui.painter().layout_job(j)
        };
        let liste: Vec<_> = self
            .appareils
            .iter()
            .filter(|a| a.connecte)
            .map(|a| {
                let vieux = a.charge.and_then(|_| age(self.r.date(&a.id), now));
                let (t, c) = match a.charge {
                    Some(c) if c.basse() => (c.texte(), p.del),
                    Some(c) => (c.texte(), if vieux.is_some() { p.muted } else { p.text }),
                    None => ("—".into(), p.muted),
                };
                let nom = galley(a.nom.clone(), crate::dessin::f(13.0), p.text, 130.0);
                let val = galley(t, crate::dessin::fb(13.0), c, 100.0);
                let l = 14.0 + 18.0 + 8.0 + nom.size().x + 8.0 + val.size().x + if vieux.is_some() { 20.0 } else { 0.0 } + 14.0;
                let bulle = match (a.charge, &vieux) {
                    (None, _) => tr!("{nom} : inconnue", nom = a.nom),
                    (Some(c), None) => format!("{} · {}", a.nom, c.texte()),
                    (Some(c), Some(v)) => format!("{} · {} · {v}", a.nom, c.texte()),
                };
                (a, nom, val, vieux.is_some(), l, bulle)
            })
            .collect();
        // combien tiennent, en gardant la place du « +N » si besoin
        let tient = |n: usize| liste[..n].iter().map(|x| x.4 + e).sum::<f32>() + if n < liste.len() { 44.0 + e } else { 0.0 } <= zone.width() + e;
        let n = (0..=liste.len()).rev().find(|n| tient(*n)).unwrap_or(0);
        let rayon = crate::dessin::coin(ui, 18.0).min(h / 2.0);
        let mut x = zone.right();
        let mut clic = false;
        if n < liste.len() {
            let r = Rect::from_min_size(pos2(x - 44.0, zone.center().y - h / 2.0), vec2(44.0, h));
            crate::dessin::verre(ui, p, r, rayon);
            ui.painter().text(r.center(), Align2::CENTER_CENTER, format!("+{}", liste.len() - n), crate::dessin::fb(13.0), p.text);
            let bulle: Vec<&str> = liste[n..].iter().map(|x| x.5.as_str()).collect();
            clic |= ui.interact(r, egui::Id::unique("acc.bat.plus"), Sense::click()).on_hover_text(bulle.join("\n")).clicked();
            x = r.left() - e;
        }
        for (i, (a, nom, val, vieux, l, bulle)) in liste[..n].iter().enumerate().rev() {
            let r = Rect::from_min_size(pos2(x - l, zone.center().y - h / 2.0), vec2(*l, h));
            x = r.left() - e;
            crate::dessin::verre(ui, p, r, rayon);
            let y = r.center().y;
            icone(ui.painter(), Rect::from_center_size(pos2(r.left() + 23.0, y), vec2(18.0, 18.0)), a.genre, p.text);
            let xn = r.left() + 40.0;
            ui.painter().galley(pos2(xn, y - nom.size().y / 2.0), nom.clone(), p.text);
            ui.painter().galley(pos2(xn + nom.size().x + 8.0, y - val.size().y / 2.0), val.clone(), p.text);
            if *vieux {
                icons::paint(ui.painter(), Rect::from_center_size(pos2(r.right() - 21.0, y), vec2(13.0, 13.0)), Icon::Clock, p.muted);
            }
            clic |= ui.interact(r, egui::Id::unique(("acc.bat", i)), Sense::click()).on_hover_text(bulle).clicked();
        }
        clic
    }

    /// Section de l'onglet Énergie.
    pub fn ui(&mut self, ui: &mut Ui, p: &Colors) {
        let l = ui.available_width().min(720.0);
        let now = maintenant();
        crate::dessin::section(ui, |_| ());
        socle::ui::section_header(ui, p, tr!("BATTERIES"));
        let mut vide = true;
        for a in self.appareils.iter().filter(|a| a.connecte) {
            vide = false;
            let (r, _) = ui.allocate_exact_size(vec2(l, crate::dessin::haut(ui, 32.0)), Sense::hover());
            let y = r.center().y;
            icone(ui.painter(), Rect::from_center_size(pos2(r.left() + 10.0, y), vec2(18.0, 18.0)), a.genre, p.text);
            crate::dessin::ligne(ui, pos2(r.left() + 30.0, y), a.nom.clone(), crate::dessin::f(14.0), p.text, l * 0.45 - 30.0);
            let x = r.left() + l * 0.45 + 10.0;
            match a.charge {
                None => {
                    crate::dessin::ligne(ui, pos2(x, y), tr!("non communiqué"), crate::dessin::f(13.0), p.muted, r.right() - x);
                }
                Some(c) => {
                    let v = crate::dessin::ligne(ui, pos2(x, y), c.texte(), crate::dessin::fb(14.0), if c.basse() { p.del } else { p.text }, r.right() - x);
                    if let Some(t) = age(self.r.date(&a.id), now) {
                        let x = v.right().max(x + 50.0) + 10.0;
                        crate::dessin::ligne(ui, pos2(x, y), t, crate::dessin::f(12.5), p.muted, r.right() - x);
                    }
                }
            }
        }
        if vide {
            ui.label(RichText::new(tr!("Aucun appareil")).color(p.muted));
        }
        if ui.checkbox(&mut self.r.alerte, tr!("Prévenir sous {n} %", n = BAS)).on_hover_text(tr!("Jamais en jeu")).changed() {
            self.sale = true;
        }
    }
}

/// `--etat --json` : lecture directe dans le processus appelant, sans rien enregistrer.
pub fn etat_json(test: bool) -> serde_json::Value {
    let now = maintenant();
    let (l, r) = if test {
        demo(now)
    } else {
        let l = win::lire();
        let mut r: Reglages = crate::stockage::charger("batteries");
        r.suivre(&l, now);
        (l, r)
    };
    json(&l, &r, now)
}

fn json(l: &[Appareil], r: &Reglages, now: u64) -> serde_json::Value {
    l.iter()
        .filter(|a| a.connecte)
        .map(|a| {
            let date = r.date(&a.id);
            let pct = match a.charge {
                Some(Charge::Pct(p)) => Some(p),
                _ => None,
            };
            let niveau = match a.charge {
                Some(Charge::Niveau(n)) => Some(["vide", "faible", "moyen", "plein"][n.min(3) as usize]),
                _ => None,
            };
            serde_json::json!({
                "nom": a.nom,
                "type": a.genre.id(),
                "pourcentage": pct,
                "niveau": niveau,
                "releve": a.charge.and(date),
                "ancienne": a.charge.map(|_| ancienne(date, now)),
            })
        })
        .collect()
}

/// Icône de l'appareil ; casque, souris et enceinte sont absents du socle (grille de 24).
fn icone(p: &egui::Painter, r: Rect, g: Genre, c: Color32) {
    let s = r.width() / 24.0;
    let pt = |x: f32, y: f32| -> Pos2 { pos2(r.left() + x * s, r.top() + y * s) };
    let t = Stroke::new(1.8 * s, c);
    let cadre = |a: Pos2, b: Pos2, k: f32| {
        p.rect_stroke(Rect::from_min_max(a, b), k * s, t, egui::StrokeKind::Middle);
    };
    match g {
        Genre::Casque => {
            let arc = (0..=16).map(|i| {
                let a = std::f32::consts::PI * i as f32 / 16.0;
                pt(12.0 - 8.5 * a.cos(), 13.0 - 9.0 * a.sin())
            });
            p.add(egui::Shape::line(arc.collect(), t));
            cadre(pt(3.0, 13.0), pt(7.0, 20.0), 1.8);
            cadre(pt(17.0, 13.0), pt(21.0, 20.0), 1.8);
        }
        Genre::Souris => {
            cadre(pt(6.5, 3.0), pt(17.5, 21.0), 5.5);
            p.line_segment([pt(12.0, 7.0), pt(12.0, 10.5)], t);
        }
        Genre::Enceinte => {
            cadre(pt(6.0, 3.0), pt(18.0, 21.0), 2.5);
            p.circle_stroke(pt(12.0, 14.5), 3.2 * s, t);
            p.circle_filled(pt(12.0, 7.5), 1.3 * s, c);
        }
        Genre::Telephone => {
            cadre(pt(7.0, 3.0), pt(17.0, 21.0), 2.5);
            p.line_segment([pt(11.0, 18.0), pt(13.0, 18.0)], t);
        }
        Genre::Clavier => icons::paint(p, r, Icon::Keyboard, c),
        Genre::Manette => icons::paint(p, r, Icon::Gamepad, c),
        Genre::Autre => {
            cadre(pt(3.0, 8.0), pt(19.0, 16.0), 2.0);
            p.line_segment([pt(21.5, 10.5), pt(21.5, 13.5)], t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ap(id: &str, connecte: bool, charge: Option<Charge>) -> Appareil {
        Appareil { id: id.into(), nom: format!("Appareil {id}"), genre: Genre::Casque, connecte, charge }
    }
    fn pct(p: u8) -> Option<Charge> {
        Some(Charge::Pct(p))
    }
    fn module() -> Module {
        assert!(!Reglages::default().alerte, "rien de coché à l'installation");
        Module { r: Reglages { alerte: true, ..Default::default() }, appareils: vec![], connectes: HashMap::new(), rx: None, sale: false }
    }
    const T: u64 = 1_800_000_000;

    /// La valeur que Windows a gardée d'une ancienne connexion n'est jamais présentée comme neuve.
    #[test]
    fn valeur_datee_au_changement_seulement() {
        let mut r = Reglages::default();
        assert!(r.suivre(&[ap("a", false, pct(40))], T));
        assert!(ancienne(r.date("a"), T), "première lecture : date inconnue");
        // reconnexion : même valeur, toujours inconnue ; puis la vraie arrive
        assert!(!r.suivre(&[ap("a", true, pct(40))], T + 300));
        assert_eq!(r.date("a"), None);
        assert!(r.suivre(&[ap("a", true, pct(90))], T + 375));
        assert_eq!(r.date("a"), Some(T + 375));
        assert_eq!(age(r.date("a"), T + 400), None);
        // sept heures sans changement
        assert_eq!(age(r.date("a"), T + 375 + 7 * 3600).as_deref(), Some("il y a 7 h"));
        assert_eq!(age(r.date("a"), T + 375 + 72 * 3600).as_deref(), Some("il y a 3 j"));
        assert_eq!(age(None, T).as_deref(), Some("date inconnue"));
        // changé pendant que Control était fermé : quand ? on ne sait pas
        r.suivre(&[ap("a", true, pct(60))], T + 100_000);
        assert_eq!(r.date("a"), None);
        // retiré de Windows : oublié
        assert!(r.suivre(&[], T + 100_300) && r.valeurs.is_empty());
    }

    #[test]
    fn alerte_une_fois_par_decharge() {
        let mut m = module();
        let mut t = T;
        let mut lire = |p: u8| {
            t += 300;
            m.appliquer(vec![ap("a", true, pct(p))], t);
            m.alerte_a(t, || false)
        };
        assert_eq!(lire(30), None);
        assert_eq!(lire(15), None);
        assert_eq!(lire(14).as_deref(), Some("Batterie faible : Appareil a, 14 %"));
        assert_eq!(lire(14), None);
        assert_eq!(lire(9), None);
        // petite remontée (mesure instable) : pas une recharge
        assert_eq!(lire(18), None);
        assert_eq!(lire(12), None);
        // vraie recharge, puis nouvelle décharge
        assert_eq!(lire(80), None);
        assert!(lire(10).is_some());
    }

    #[test]
    fn alerte_retenue_puis_donnee() {
        let mut m = module();
        m.appliquer(vec![ap("a", true, pct(20))], T);
        m.appliquer(vec![ap("a", true, pct(10))], T + 300);
        // en jeu : muette, pas perdue
        assert_eq!(m.alerte_a(T + 301, || true), None);
        assert!(m.alerte_a(T + 900, || false).is_some());
        // désactivée
        m.r.valeurs.get_mut("a").unwrap().alerte = false;
        m.r.alerte = false;
        assert_eq!(m.alerte_a(T + 901, || panic!("rien à demander")), None);
    }

    /// Jamais d'alerte sur une valeur non datée, périmée, juste après la connexion ou déconnectée.
    #[test]
    fn alerte_jamais_sur_une_valeur_douteuse() {
        let mut m = module();
        m.appliquer(vec![ap("a", true, pct(5))], T);
        assert_eq!(m.alerte_a(T + 120, || false), None, "date inconnue");
        let mut m = module();
        m.appliquer(vec![ap("a", false, pct(20))], T);
        m.appliquer(vec![ap("a", false, pct(8))], T + 300);
        assert_eq!(m.alerte_a(T + 600, || false), None, "déconnecté");
        m.appliquer(vec![ap("a", true, pct(8))], T + 600);
        assert_eq!(m.alerte_a(T + 608, || false), None, "vient de se connecter");
        assert!(m.alerte_a(T + 675, || false).is_some());
        let mut m = module();
        m.appliquer(vec![ap("a", true, pct(20))], T);
        m.appliquer(vec![ap("a", true, pct(8))], T + 300);
        assert_eq!(m.alerte_a(T + 301 + ANCIEN, || false), None, "périmée");
    }

    #[test]
    fn manette_par_niveaux_et_appareil_muet() {
        let mut m = module();
        m.appliquer(vec![ap("x", true, Some(Charge::Niveau(1))), ap("m", true, None)], T);
        assert_eq!(m.alerte_a(T + 100, || false), None);
        m.appliquer(vec![ap("x", true, Some(Charge::Niveau(0))), ap("m", true, None)], T + 300);
        assert_eq!(m.alerte_a(T + 301, || false).as_deref(), Some("Batterie faible : Appareil x, presque vide"));
        assert!(!m.r.valeurs.contains_key("m"));
        // encore vide des heures après : XInput répond en direct, la valeur reste actuelle
        m.appliquer(vec![ap("x", true, Some(Charge::Niveau(0)))], T + 300 + ANCIEN);
        assert!(!ancienne(m.r.date("x"), T + 301 + ANCIEN));
    }

    #[test]
    fn etat_json_sans_rien_inventer() {
        let (l, r) = demo(T);
        let j = json(&l, &r, T);
        let v = j.as_array().unwrap();
        assert_eq!(v.len(), 4, "l'appareil déconnecté n'y est pas");
        assert!(v[0]["pourcentage"] == 80 && v[0]["type"] == "casque" && v[0]["ancienne"] == false);
        assert_eq!(v[2]["ancienne"], true);
        assert!(v[3]["pourcentage"].is_null() && v[3]["releve"].is_null() && v[3]["ancienne"].is_null());
    }

    #[test]
    fn reglages_gardes() {
        crate::essai::dossier("batteries");
        let mut m = module();
        m.appliquer(vec![ap("a", true, pct(50))], T);
        m.flush();
        let r: Reglages = crate::stockage::charger("batteries");
        assert_eq!(r, m.r);
        assert!(serde_json::from_str::<Reglages>("{}").unwrap().alerte);
    }
}
