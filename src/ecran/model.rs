//! Règles pures, sans Win32 (testées) : niveaux, rampe de couleur, horaires, profils.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Teinte {
    #[default]
    Neutre,
    Chaud,
    Rouge,
    /// Ni vert ni bleu : le moins d'effet possible sur l'horloge du sommeil.
    RougePur,
}

impl Teinte {
    pub const TOUTES: [Teinte; 4] = [Teinte::Neutre, Teinte::Chaud, Teinte::Rouge, Teinte::RougePur];
    /// Gains R, V, B. Chaud = 2700 K (approximation de Tanner Helland).
    pub fn gains(self) -> [f32; 3] {
        match self {
            Teinte::Neutre => [1.0, 1.0, 1.0],
            Teinte::Chaud => [1.0, 0.655, 0.341],
            Teinte::Rouge => [1.0, 0.16, 0.0],
            Teinte::RougePur => [1.0, 0.0, 0.0],
        }
    }
    pub fn nom(self) -> &'static str {
        match self {
            Teinte::Neutre => "Neutre",
            Teinte::Chaud => "Chaud",
            Teinte::Rouge => "Rouge",
            Teinte::RougePur => "Rouge pur",
        }
    }
}

/// Réglage voulu pour l'écran.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Etat {
    /// rétroéclairage (DDC/CI) en % de la plage de l'écran ; None = celui de l'utilisateur
    pub retro: Option<u8>,
    /// luminosité logicielle, 0,03 à 1
    pub lum: f32,
    pub teinte: Teinte,
    pub zero_bleu: bool,
}

pub const LUM_MIN: f32 = 0.03;

impl Etat {
    pub const JOUR: Etat = Etat { retro: None, lum: 1.0, teinte: Teinte::Neutre, zero_bleu: false };

    pub fn rendu(&self) -> Rendu {
        let mut g = self.teinte.gains();
        if self.zero_bleu {
            g[2] = 0.0;
        }
        let l = self.lum.clamp(LUM_MIN, 1.0);
        Rendu { retro: self.retro, gain: g.map(|c| c * l) }
    }

    /// Curseur unique 0..=200 : 0..100 = luminosité logicielle (rétroéclairage au minimum),
    /// 100..200 = rétroéclairage. `orig` : rétroéclairage de l'utilisateur, en %.
    pub fn position(&self, orig: u8) -> u8 {
        if self.lum < 0.995 {
            (self.lum * 100.0).round() as u8
        } else {
            100 + self.retro.unwrap_or(orig).min(100)
        }
    }

    pub fn avec_position(mut self, p: u8, orig: u8) -> Etat {
        let p = p.min(200);
        if p > 100 {
            self.lum = 1.0;
            self.retro = if p - 100 == orig { None } else { Some(p - 100) };
        } else {
            self.lum = (p as f32 / 100.0).max(LUM_MIN);
            self.retro = Some(0);
        }
        self
    }

    /// ±delta sur le curseur unique.
    pub fn pas(self, delta: i32, orig: u8) -> Etat {
        let p = (self.position(orig) as i32 + delta).clamp((LUM_MIN * 100.0) as i32, 200) as u8;
        self.avec_position(p, orig)
    }

}

/// Ce qui part vraiment vers l'écran.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rendu {
    pub retro: Option<u8>,
    pub gain: [f32; 3],
}

impl Rendu {
    pub fn neutre(&self) -> bool {
        self.retro.is_none() && self.gain.iter().all(|g| (g - 1.0).abs() < 1e-4)
    }

    /// La même luminosité, avec les couleurs d'un autre rendu.
    pub fn teinte(&self, de: &Rendu) -> Rendu {
        let l = de.gain[0].max(LUM_MIN);
        Rendu { retro: self.retro, gain: de.gain.map(|g| g / l * self.gain[0]) }
    }

    /// Position du curseur unique (voir `Etat::position`). `orig` : rétroéclairage de l'utilisateur.
    pub fn position(&self, orig: u8) -> u8 {
        // (le gain du rouge est la luminosité : aucune teinte ne le baisse)
        Etat { retro: self.retro, lum: self.gain[0], ..Etat::JOUR }.position(orig)
    }

    /// Le même rendu pour un écran donné : son écart déplace le curseur unique, sa plage borne le
    /// rétroéclairage. `orig` : rétroéclairage de l'utilisateur sur cet écran, en % de la plage
    /// DDC ; None : l'écran ne le règle pas, seule la luminosité logicielle joue.
    pub fn pour(&self, e: &EcranReg, orig: Option<u8>) -> Rendu {
        let (mut retro, mut gain) = (self.retro, self.gain);
        if e.ecart != 0 {
            let p = e.position(self.position(e.pct(orig.unwrap_or(100))), orig.is_some());
            let lum = if p > 100 { 1.0 } else { p as f32 / 100.0 };
            gain = gain.map(|g| g * lum / self.gain[0].max(LUM_MIN));
            retro = Some(p.saturating_sub(100));
        }
        Rendu { retro: orig.and(retro).map(|r| e.brut(r)), gain }
    }

    /// Mélange a → b (t de 0 à 1). `orig` remplace un rétroéclairage « non touché ».
    pub fn melange(a: &Rendu, b: &Rendu, t: f32, orig: u8) -> Rendu {
        let t = t.clamp(0.0, 1.0);
        if t >= 1.0 {
            return *b;
        }
        if t <= 0.0 {
            return *a;
        }
        let ra = a.retro.unwrap_or(orig) as f32;
        let rb = b.retro.unwrap_or(orig) as f32;
        let r = (ra + (rb - ra) * t).round() as u8;
        let retro = if a.retro.is_none() && b.retro.is_none() { None } else { Some(r) };
        let gain = std::array::from_fn(|i| a.gain[i] + (b.gain[i] - a.gain[i]) * t);
        Rendu { retro, gain }
    }

    /// Rampe gamma Windows : 3 × 256 valeurs (R, V, B).
    pub fn rampe(&self) -> [u16; 768] {
        let mut r = [0u16; 768];
        for c in 0..3 {
            for i in 0..256 {
                r[c * 256 + i] = ((i as f32 * 257.0) * self.gain[c].clamp(0.0, 1.0)).round() as u16;
            }
        }
        r
    }
}

/// Réglages d'un écran : écart avec le curseur commun, et plage de rétroéclairage (en % de celle de
/// l'écran) pour que des modèles différents donnent la même lumière.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EcranReg {
    pub ecart: i16,
    pub min: u8,
    pub max: u8,
}

impl Default for EcranReg {
    fn default() -> Self {
        EcranReg { ecart: 0, min: 0, max: 100 }
    }
}

impl EcranReg {
    /// Curseur commun (0 à 100) → % de la plage DDC.
    pub fn brut(&self, p: u8) -> u8 {
        let (a, b) = (self.min.min(90) as u32, (self.max.min(100) as u32).max(self.min.min(90) as u32 + 10));
        (a + (b - a) * p.min(100) as u32 / 100) as u8
    }
    /// L'inverse.
    pub fn pct(&self, brut: u8) -> u8 {
        (0..=100).min_by_key(|p| self.brut(*p).abs_diff(brut)).unwrap_or(100)
    }
    /// Position de cet écran quand le curseur commun est à `commun`.
    pub fn position(&self, commun: u8, retro: bool) -> u8 {
        let haut = if retro { 200 } else { 100 };
        (commun.min(haut) as i16 + self.ecart).clamp((LUM_MIN * 100.0) as i16, haut as i16) as u8
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Niveau {
    pub nom: String,
    pub etat: Etat,
}

pub fn niveaux_defaut() -> Vec<Niveau> {
    let n = |nom: &str, retro, lum, teinte, zero_bleu| Niveau { nom: nom.into(), etat: Etat { retro, lum, teinte, zero_bleu } };
    vec![
        n("Jour", None, 1.0, Teinte::Neutre, false),
        n("Soir", Some(0), 0.8, Teinte::Chaud, false),
        n("Nuit", Some(0), 0.45, Teinte::Rouge, false),
        n("Grotte", Some(0), 0.6, Teinte::RougePur, true),
    ]
}

// --- automatique ------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Mode {
    #[default]
    HeurePerso,
    Soleil,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Auto {
    pub actif: bool,
    pub mode: Mode,
    pub soir: String,
    pub nuit: String,
    pub matin: String,
    /// Paris par défaut ; calcul local, aucun réseau
    pub lat: f32,
    pub lon: f32,
    /// minutes ajoutées au coucher du soleil
    pub decalage: i32,
    pub transition_min: u32,
    /// après minuit : encore -1 % toutes les 10 min
    pub tardif: bool,
}

impl Default for Auto {
    fn default() -> Self {
        Auto { actif: false, mode: Mode::HeurePerso, soir: "21:00".into(), nuit: "23:00".into(), matin: "07:00".into(), lat: 48.85, lon: 2.35, decalage: 0, transition_min: 30, tardif: false }
    }
}

pub fn parse_heure(s: &str) -> Option<i32> {
    let (h, m) = s.trim().split_once([':', 'h', 'H']).unwrap_or((s.trim(), "0"));
    let (h, m): (i32, i32) = (h.trim().parse().ok()?, if m.trim().is_empty() { 0 } else { m.trim().parse().ok()? });
    ((0..24).contains(&h) && (0..60).contains(&m)).then_some(h * 60 + m)
}

pub fn heure(min: i32) -> String {
    let m = min.rem_euclid(1440);
    format!("{:02}:{:02}", m / 60, m % 60)
}

/// Lever et coucher du soleil en minutes locales (formules NOAA simplifiées).
/// `utc` : décalage local − UTC en minutes. None : nuit ou jour polaire.
pub fn soleil(jour_an: u32, lat: f32, lon: f32, utc: i32) -> Option<(i32, i32)> {
    use std::f64::consts::PI;
    let g = 2.0 * PI / 365.0 * (jour_an as f64 - 1.0);
    let eq = 229.18 * (0.000075 + 0.001868 * g.cos() - 0.032077 * g.sin() - 0.014615 * (2.0 * g).cos() - 0.040849 * (2.0 * g).sin());
    let decl = 0.006918 - 0.399912 * g.cos() + 0.070257 * g.sin() - 0.006758 * (2.0 * g).cos() + 0.000907 * (2.0 * g).sin() - 0.002697 * (3.0 * g).cos() + 0.00148 * (3.0 * g).sin();
    let lat = (lat as f64).to_radians();
    let c = (90.833f64.to_radians().cos()) / (lat.cos() * decl.cos()) - lat.tan() * decl.tan();
    if !(-1.0..=1.0).contains(&c) {
        return None;
    }
    let ha = c.acos().to_degrees();
    let lever = 720.0 - 4.0 * (lon as f64 + ha) - eq + utc as f64;
    let coucher = 720.0 - 4.0 * (lon as f64 - ha) - eq + utc as f64;
    Some((lever.round() as i32, coucher.round() as i32))
}

/// Les trois bascules du jour : (minute locale, indice du niveau).
pub fn bascules(a: &Auto, jour_an: u32, utc: i32) -> Vec<(i32, usize)> {
    let matin = parse_heure(&a.matin).unwrap_or(420);
    let nuit = parse_heure(&a.nuit).unwrap_or(1380);
    let (matin, soir) = match a.mode {
        Mode::HeurePerso => (matin, parse_heure(&a.soir).unwrap_or(1260)),
        Mode::Soleil => match soleil(jour_an, a.lat, a.lon, utc) {
            Some((l, c)) => (l, c + a.decalage),
            None => (matin, parse_heure(&a.soir).unwrap_or(1260)),
        },
    };
    let mut v = vec![(matin.rem_euclid(1440), 0), (soir.rem_euclid(1440), 1), (nuit.rem_euclid(1440), 2)];
    v.sort();
    v
}

/// Où en est l'automatique.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cible {
    pub de: usize,
    pub vers: usize,
    /// avancement de la transition, 0 à 1
    pub t: f32,
    /// minutes depuis la dernière bascule (sert de clé pour oublier un choix manuel)
    pub depuis: i32,
    /// prochaine bascule : (minute locale, niveau)
    pub prochaine: (i32, usize),
}

pub fn cible(b: &[(i32, usize)], maintenant: i32, transition: u32) -> Cible {
    let n = b.len();
    let now = maintenant.rem_euclid(1440);
    // dernière bascule passée (avec retour à la veille)
    let i = b.iter().rposition(|&(m, _)| m <= now).unwrap_or(n - 1);
    let (m, vers) = b[i];
    let de = b[(i + n - 1) % n].1;
    let depuis = (now - m).rem_euclid(1440);
    let t = if transition == 0 { 1.0 } else { (depuis as f32 / transition as f32).min(1.0) };
    Cible { de, vers, t, depuis, prochaine: b[(i + 1) % n] }
}

/// Assombrissement tardif : facteur de luminosité selon l'heure (1 hors de minuit → matin).
pub fn facteur_tardif(maintenant: i32, matin: i32) -> f32 {
    let now = maintenant.rem_euclid(1440);
    if now >= matin {
        return 1.0;
    }
    (1.0 - 0.01 * (now / 10) as f32).max(0.6)
}

// --- profils -------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Action {
    /// on ne change rien
    Garder,
    /// retour à la normale tant que l'app est au premier plan
    Couper,
    /// luminosité normale, teinte gardée (vidéo)
    Eclairer,
    /// un niveau précis
    Niveau(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profil {
    /// nom de l'exe, sans « .exe », en minuscules
    pub exe: String,
    pub action: Action,
    /// seulement quand la fenêtre est en plein écran
    pub plein_ecran: bool,
}

pub fn cle_exe(s: &str) -> String {
    let s = s.rsplit(['\\', '/']).next().unwrap_or(s).to_lowercase();
    s.strip_suffix(".exe").unwrap_or(&s).to_string()
}

pub fn profil_de<'a>(p: &'a [Profil], exe: &str, plein_ecran: bool) -> Option<&'a Profil> {
    let k = cle_exe(exe);
    p.iter().find(|p| cle_exe(&p.exe) == k && (!p.plein_ecran || plein_ecran))
}

/// Applique l'action d'un profil à l'état calculé.
pub fn avec_profil(e: Etat, a: &Action, niveaux: &[Niveau]) -> Etat {
    match a {
        Action::Garder => e,
        Action::Couper => Etat::JOUR,
        Action::Eclairer => Etat { retro: None, lum: 1.0, ..e },
        Action::Niveau(n) => trouver_niveau(niveaux, n).map(|i| niveaux[i].etat).unwrap_or(e),
    }
}

pub fn trouver_niveau(n: &[Niveau], q: &str) -> Option<usize> {
    let q = q.trim().to_lowercase();
    n.iter().position(|n| n.nom.to_lowercase() == q)
}

// --- réglages ------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reglages {
    pub niveaux: Vec<Niveau>,
    pub auto: Auto,
    pub profils: Vec<Profil>,
    /// dernier choix manuel, oublié à la bascule automatique suivante
    pub manuel: Option<Etat>,
    /// minute (epoch) de la bascule pendant laquelle le choix manuel a été fait
    pub manuel_cle: i64,
    /// « Encore 15 min » : minutes de retard et fin de validité (epoch, minutes)
    pub report: i32,
    pub report_fin: i64,
    pub demarrage_windows: bool,
    pub sombre: Option<bool>,
    /// durée des fondus (écran et LED), en ms ; 0 : immédiat
    pub fondu_ms: u32,
    /// par identifiant d'écran
    pub ecrans: std::collections::BTreeMap<String, EcranReg>,
    /// entrée vidéo du raccourci (None : pas encore choisie)
    pub entree_raccourci: Option<crate::ecran::entree::Entree>,
}

impl Default for Reglages {
    fn default() -> Self {
        Reglages {
            niveaux: niveaux_defaut(),
            auto: Auto::default(),
            profils: vec![],
            manuel: None,
            manuel_cle: 0,
            report: 0,
            report_fin: 0,
            demarrage_windows: true,
            sombre: None,
            fondu_ms: 2000,
            ecrans: Default::default(),
            entree_raccourci: None,
        }
    }
}

impl Reglages {
    /// v0.1.2 : Grotte passe en rouge pur plus lumineux, si l'utilisateur ne l'avait pas modifié.
    pub fn migrer(&mut self) {
        let ancien = Etat { retro: Some(0), lum: 0.18, teinte: Teinte::Rouge, zero_bleu: true };
        if let Some(g) = self.niveaux.iter_mut().find(|n| n.nom == "Grotte" && n.etat == ancien) {
            g.etat = niveaux_defaut()[3].etat;
        }
    }
}

pub fn dossier() -> PathBuf {
    crate::stockage::dossier()
}

/// Contrat « niveau d'écran » (socle ≥ 0.3.0) : `%LOCALAPPDATA%\Centre\niveau-ecran.txt`, lu
/// par l'habillage de toutes les applis. En test et en essai (`CENTRE_DIR`) : dans le dossier
/// des réglages de test, jamais le vrai.
pub fn fichier_niveau() -> PathBuf {
    if cfg!(test) || socle::testmode::enabled() || std::env::var_os("CENTRE_DIR").is_some() {
        dossier().join("niveau-ecran.txt")
    } else {
        socle::theme::perso::fichier_centre()
    }
}

/// `jour`, `soir` ou `nuit` pour un niveau : d'après son nom s'il est l'un des niveaux livrés,
/// sinon d'après sa teinte (neutre = jour, chaude = soir, rouge ou sans bleu = nuit).
pub fn niveau_ecran(nom: Option<&str>, e: &Etat) -> &'static str {
    match nom.map(str::to_lowercase).as_deref() {
        Some("jour") => "jour",
        Some("soir") => "soir",
        Some("nuit" | "grotte") => "nuit",
        _ if e.zero_bleu => "nuit",
        _ => match e.teinte {
            Teinte::Neutre => "jour",
            Teinte::Chaud => "soir",
            Teinte::Rouge | Teinte::RougePur => "nuit",
        },
    }
}

pub fn chemin() -> PathBuf {
    crate::stockage::chemin("ecran")
}

/// Heure locale, utile au calcul : (epoch en minutes, minute du jour, jour de l'an, décalage UTC).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Horloge {
    pub epoch_min: i64,
    pub minute: i32,
    pub jour_an: u32,
    pub utc: i32,
}

/// Tout ce qui décide de l'état voulu, hors profils et aperçus.
pub fn etat_auto(r: &Reglages, h: Horloge, orig: u8) -> Option<(Etat, Rendu, Cible)> {
    if !r.auto.actif || r.niveaux.len() < 3 {
        return None;
    }
    let report = if h.epoch_min < r.report_fin { r.report } else { 0 };
    let b = bascules(&r.auto, h.jour_an, h.utc);
    let c = cible(&b, h.minute - report, r.auto.transition_min);
    let mut fin = r.niveaux[c.vers].etat;
    let matin = b.iter().find(|x| x.1 == 0).map_or(420, |x| x.0);
    if r.auto.tardif && c.vers != 0 {
        fin.lum = (fin.lum * facteur_tardif(h.minute, matin)).max(LUM_MIN);
    }
    let rendu = Rendu::melange(&r.niveaux[c.de].etat.rendu(), &fin.rendu(), c.t, orig);
    Some((fin, rendu, c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn niveau_d_ecran_pour_les_applis() {
        let n = niveaux_defaut();
        let v: Vec<&str> = n.iter().map(|n| niveau_ecran(Some(&n.nom), &n.etat)).collect();
        assert_eq!(v, ["jour", "soir", "nuit", "nuit"]);
        // niveau renommé ou position libre : d'après la teinte
        assert_eq!(niveau_ecran(Some("Lecture"), &n[1].etat), "soir");
        assert_eq!(niveau_ecran(None, &Etat::JOUR.avec_position(60, 100)), "jour");
        assert_eq!(niveau_ecran(None, &n[3].etat), "nuit");
        assert_eq!(socle::theme::perso::lire_niveau(&format!("{}\n", niveau_ecran(None, &n[2].etat))), Some(socle::theme::perso::Niveau::Nuit));
    }

    #[test]
    fn rampe_identite_et_zero_bleu() {
        let r = Etat::JOUR.rendu().rampe();
        assert_eq!((r[0], r[255], r[256 + 128], r[767]), (0, 65535, 128 * 257, 65535));
        let e = Etat { retro: Some(0), lum: 0.5, teinte: Teinte::Neutre, zero_bleu: true };
        let r = e.rendu().rampe();
        assert_eq!(r[512 + 255], 0);
        assert!((r[255] as i32 - 32768).abs() < 2);
        assert!(Etat::JOUR.rendu().neutre() && !e.rendu().neutre());
    }

    #[test]
    fn lum_jamais_sous_le_minimum() {
        let e = Etat { lum: 0.0, ..Etat::JOUR };
        assert!(e.rendu().gain[0] >= LUM_MIN);
    }

    #[test]
    fn curseur_unique() {
        // rétroéclairage de l'utilisateur à 10 %
        let j = Etat::JOUR;
        assert_eq!(j.position(10), 110);
        let e = j.pas(-5, 10);
        assert_eq!((e.retro, e.lum), (Some(5), 1.0));
        let e = e.pas(-10, 10);
        assert_eq!(e.retro, Some(0));
        assert!((e.lum - 0.95).abs() < 1e-3);
        // on remonte jusqu'au réglage de l'utilisateur : rétroéclairage rendu
        let e = e.pas(15, 10);
        assert_eq!((e.retro, e.lum), (None, 1.0));
        // butée basse
        let e = j.avec_position(4, 10).pas(-50, 10);
        assert!((e.lum - LUM_MIN).abs() < 1e-3);
    }

    #[test]
    fn ecart_et_plage_par_ecran() {
        let jour = Etat::JOUR.rendu();
        let egal = EcranReg::default();
        assert_eq!(jour.pour(&egal, Some(40)), jour, "rien de réglé : rien ne change");
        assert_eq!(jour.pour(&egal, None), jour);
        // plage 20 à 60 : le curseur commun entier tient dedans
        let plage = EcranReg { ecart: 0, min: 20, max: 60 };
        let r = |p: u8| Etat::JOUR.avec_position(p, 250).rendu();
        assert_eq!((r(100).pour(&plage, Some(40)).retro, r(150).pour(&plage, Some(40)).retro, r(200).pour(&plage, Some(40)).retro), (Some(20), Some(40), Some(60)));
        assert_eq!(jour.pour(&plage, Some(40)).retro, None, "Jour : celui de l'utilisateur");
        assert_eq!((plage.pct(40), plage.pct(0), plage.pct(100)), (50, 0, 100));
        // écart : l'écran suit le curseur commun, 30 points plus bas, jusque dans la partie logicielle
        let bas = EcranReg { ecart: -30, ..egal };
        assert_eq!(r(150).pour(&bas, Some(40)).retro, Some(20));
        let x = r(110).pour(&bas, Some(40));
        assert_eq!((x.retro, (x.gain[0] * 100.0).round()), (Some(0), 80.0));
        assert_eq!(jour.pour(&bas, Some(40)).retro, Some(10));
        // sans DDC/CI : la luminosité logicielle seulement
        let x = jour.pour(&bas, None);
        assert_eq!((x.retro, (x.gain[0] * 100.0).round()), (None, 70.0));
        // jamais noir, et la teinte est gardée
        let nuit = niveaux_defaut()[2].etat.rendu();
        let x = nuit.pour(&EcranReg { ecart: -190, ..egal }, Some(40));
        assert!((x.gain[0] - LUM_MIN).abs() < 1e-3 && x.gain[1] > 0.0 && x.gain[2] == 0.0);
    }

    #[test]
    fn melange() {
        let a = Etat::JOUR.rendu();
        let b = Etat { retro: Some(0), lum: 0.5, teinte: Teinte::Rouge, zero_bleu: false }.rendu();
        let m = Rendu::melange(&a, &b, 0.5, 10);
        assert_eq!(m.retro, Some(5));
        assert!((m.gain[0] - 0.75).abs() < 1e-4);
        assert_eq!(Rendu::melange(&a, &b, 1.0, 10), b);
        assert_eq!(Rendu::melange(&a, &a, 0.3, 10).retro, None);
    }

    #[test]
    fn heures() {
        assert_eq!(parse_heure("21:00"), Some(1260));
        assert_eq!(parse_heure("7h30"), Some(450));
        assert_eq!(parse_heure("23"), Some(1380));
        assert_eq!(parse_heure("25:00"), None);
        assert_eq!(heure(-30), "23:30");
    }

    #[test]
    fn soleil_paris_decembre() {
        // 9 décembre, Paris, UTC+1 : lever ~08:32, coucher ~16:53
        let (l, c) = soleil(343, 48.85, 2.35, 60).unwrap();
        assert!((l - 512).abs() < 10, "lever {}", heure(l));
        assert!((c - 1013).abs() < 10, "coucher {}", heure(c));
        assert!(soleil(172, 80.0, 0.0, 0).is_none());
    }

    #[test]
    fn cible_et_transition() {
        let a = Auto::default();
        let b = bascules(&a, 343, 60);
        assert_eq!(b, vec![(420, 0), (1260, 1), (1380, 2)]);
        let c = cible(&b, 1260 + 15, 30);
        assert_eq!((c.de, c.vers, c.t), (0, 1, 0.5));
        let c = cible(&b, 120, 30);
        assert_eq!((c.de, c.vers, c.t, c.prochaine), (1, 2, 1.0, (420, 0)));
        let c = cible(&b, 600, 30);
        assert_eq!((c.vers, c.depuis), (0, 180));
    }

    #[test]
    fn tardif() {
        assert_eq!(facteur_tardif(1300, 420), 1.0);
        assert!((facteur_tardif(60, 420) - 0.94).abs() < 1e-4);
        assert_eq!(facteur_tardif(400, 420), 0.6);
    }

    #[test]
    fn auto_complet_et_report() {
        let mut r = Reglages::default();
        assert!(!r.auto.actif && !r.auto.tardif, "à l'installation, l'écran ne change pas tout seul");
        r.auto.actif = true;
        let h = Horloge { epoch_min: 1000, minute: 1262, jour_an: 343, utc: 60 };
        let (_, rendu, c) = etat_auto(&r, h, 10).unwrap();
        assert_eq!(c.vers, 1);
        assert!(rendu.gain[2] > 0.9); // début de transition : encore presque neutre
        r.report = 15;
        r.report_fin = 2000;
        let (_, rendu, c) = etat_auto(&r, h, 10).unwrap();
        assert_eq!(c.vers, 0);
        assert!(rendu.neutre());
        r.auto.actif = false;
        assert!(etat_auto(&r, h, 10).is_none());
    }

    #[test]
    fn profils() {
        let r = Reglages { profils: vec![Profil { exe: "video".into(), action: Action::Eclairer, plein_ecran: true }], ..Default::default() };
        assert!(Reglages::default().profils.is_empty());
        assert!(profil_de(&r.profils, r"C:\Apps\Video.exe", false).is_none());
        let p = profil_de(&r.profils, r"C:\Apps\Video.exe", true).unwrap();
        let nuit = r.niveaux[2].etat;
        let e = avec_profil(nuit, &p.action, &r.niveaux);
        assert_eq!((e.lum, e.teinte, e.retro), (1.0, Teinte::Rouge, None));
        assert_eq!(avec_profil(nuit, &Action::Couper, &r.niveaux), Etat::JOUR);
        assert_eq!(avec_profil(Etat::JOUR, &Action::Niveau("grotte".into()), &r.niveaux), r.niveaux[3].etat);
        assert_eq!(trouver_niveau(&r.niveaux, "NUIT"), Some(2));
        assert_eq!(trouver_niveau(&r.niveaux, "1"), None);
    }

    #[test]
    fn reglages_tolerants() {
        let r: Reglages = serde_json::from_str(r#"{"auto":{"soir":"20:30"}}"#).unwrap();
        assert_eq!(r.auto.soir, "20:30");
        assert_eq!(r.auto.nuit, "23:00");
        assert_eq!(r.niveaux.len(), 4);
    }
}
