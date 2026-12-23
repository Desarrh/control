//! Raccourcis globaux du Centre : tous en Ctrl+Alt par défaut, tous réglables.

use serde::{Deserialize, Serialize};
use socle::tr;
use socle::ui::raccourcis::{Entree, Raccourci};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Act {
    Panneau,
    EcranSuivant,
    EcranPlus,
    EcranMoins,
    Urgence,
    SortieSuivante,
    Hud,
    Micro,
    ModeJeu,
    Led,
    ModeIa,
    /// volume de l'appli au premier plan
    AppPlus,
    AppMoins,
    AppMuet,
    Hdr,
    Entree,
}

impl Act {
    pub const TOUS: [Act; 16] = [Act::Panneau, Act::EcranSuivant, Act::EcranPlus, Act::EcranMoins, Act::Urgence, Act::SortieSuivante, Act::Hud, Act::Micro, Act::ModeJeu, Act::Led, Act::ModeIa, Act::AppPlus, Act::AppMoins, Act::AppMuet, Act::Hdr, Act::Entree];

    pub fn defaut(self) -> &'static str {
        match self {
            Act::Panneau => "Ctrl+Alt+C",
            Act::EcranSuivant => "Ctrl+Alt+Fin",
            Act::EcranPlus => "Ctrl+Alt+↑",
            Act::EcranMoins => "Ctrl+Alt+↓",
            Act::Urgence => "Ctrl+Alt+Pause",
            Act::SortieSuivante => "Ctrl+Alt+S",
            Act::Hud => "Ctrl+Alt+H",
            Act::Micro => "Ctrl+Alt+M",
            Act::ModeJeu => "Ctrl+Alt+G",
            Act::Led => "Ctrl+Alt+L",
            Act::ModeIa => "Ctrl+Alt+I",
            Act::AppPlus => "Ctrl+Alt+PgPréc",
            Act::AppMoins => "Ctrl+Alt+PgSuiv",
            Act::AppMuet => "Ctrl+Alt+Début",
            Act::Hdr => "Ctrl+Alt+D",
            Act::Entree => "Ctrl+Alt+V",
        }
    }

    pub fn nom(self) -> &'static str {
        match self {
            Act::Panneau => tr!("Ouvrir Control"),
            Act::EcranSuivant => tr!("Écran : niveau"),
            Act::EcranPlus => tr!("Écran : lumière +"),
            Act::EcranMoins => tr!("Écran : lumière −"),
            Act::Urgence => tr!("Urgence"),
            Act::SortieSuivante => tr!("Son : sortie"),
            Act::Hud => tr!("HUD : afficher"),
            Act::Micro => tr!("Micro : couper"),
            Act::ModeJeu => tr!("Mode jeu"),
            Act::Led => tr!("LED : allumer"),
            Act::ModeIa => tr!("Mode IA"),
            Act::AppPlus => tr!("Appli active : volume +"),
            Act::AppMoins => tr!("Appli active : volume −"),
            Act::AppMuet => tr!("Appli active : son"),
            Act::Hdr => tr!("Écran : HDR"),
            Act::Entree => tr!("Écran : entrée"),
        }
    }

    /// Répétition permise quand la touche reste enfoncée.
    pub fn repete(self) -> bool {
        matches!(self, Act::EcranPlus | Act::EcranMoins | Act::AppPlus | Act::AppMoins)
    }
}

pub fn defauts() -> Vec<(Act, String)> {
    Act::TOUS.iter().map(|a| (*a, a.defaut().to_string())).collect()
}

/// Complète une liste enregistrée avec les actions ajoutées depuis (et retire les inconnues).
pub fn completer(liste: &mut Vec<(Act, String)>) {
    for a in Act::TOUS {
        if !liste.iter().any(|(b, _)| *b == a) {
            liste.push((a, a.defaut().to_string()));
        }
    }
}

/// Identifiant de l'éditeur des raccourcis (saisie en cours dans la mémoire d'egui).
pub fn id_editeur() -> egui::Id {
    egui::Id::unique("centre.raccourcis")
}

/// Le même, pour le raccourci de la scène `i`.
pub fn id_scene(i: usize) -> egui::Id {
    egui::Id::unique(("centre.raccourci-scene", i))
}

/// Le même, pour « Rétablir » (scène Windows nu).
pub fn id_nu() -> egui::Id {
    egui::Id::unique("centre.raccourci-nu")
}

/// Une ligne de l'éditeur sans valeur par défaut (raccourci d'une scène).
pub fn entree(id: &str, nom: &str, t: &str) -> Entree {
    Entree::depuis_texte(id, nom, None, t)
}

/// Lignes de l'éditeur du socle. Un raccourci que l'éditeur ne sait pas écrire (Win, boutons
/// de souris, tapés à la main avant 0.8.0) reste actif : il est montré dans le nom, « — » à
/// droite, et n'est remplacé que si l'utilisateur en saisit un autre.
pub fn entrees(liste: &[(Act, String)]) -> Vec<Entree> {
    liste
        .iter()
        .map(|(a, t)| {
            let mut e = Entree::new(format!("{a:?}"), a.nom(), Raccourci::lire(a.defaut()));
            e.raccourci = if t.trim().is_empty() { None } else { ecrit(t) };
            if !t.trim().is_empty() && e.raccourci.is_none() {
                e.nom = format!("{} ({})", a.nom(), socle::i18n::keys(t));
            }
            e
        })
        .collect()
}

/// Le raccourci tel que l'éditeur l'écrit, s'il désigne exactement les mêmes touches.
fn ecrit(t: &str) -> Option<Raccourci> {
    let r = Raccourci::lire(t)?;
    (parse(t).is_some() && parse(&r.texte()) == parse(t)).then_some(r)
}

/// Réécrit les anciens raccourcis (« ctrl+alt+s », « Ctrl+Shift+F5 ») comme l'éditeur
/// (« Ctrl+Alt+S », « Ctrl+Maj+F5 ») ; les autres restent tels quels. Vrai si l'un a changé.
pub fn convertir(liste: &mut [(Act, String)]) -> bool {
    let mut change = false;
    for (_, t) in liste.iter_mut() {
        let n = if t.trim().is_empty() { String::new() } else { ecrit(t).map_or_else(|| t.trim().to_string(), |r| r.texte()) };
        if n != *t {
            *t = n;
            change = true;
        }
    }
    change
}

const ALT: u32 = 1;
const CTRL: u32 = 2;
const SHIFT: u32 = 4;
const WIN: u32 = 8;

/// Touche seule (sans modificateur) → code de touche virtuelle. Noms français et anglais.
pub fn touche(k: &str) -> Option<u32> {
    let k = k.trim().to_uppercase();
    Some(match k.as_str() {
        "↑" | "HAUT" | "UP" => 0x26,
        "↓" | "BAS" | "DOWN" => 0x28,
        "←" | "GAUCHE" | "LEFT" => 0x25,
        "→" | "DROITE" | "RIGHT" => 0x27,
        "FIN" | "END" => 0x23,
        "DÉBUT" | "DEBUT" | "HOME" => 0x24,
        "PAUSE" => 0x13,
        "INSER" | "INSERT" | "INS" => 0x2D,
        "SUPPR" | "DELETE" | "DEL" => 0x2E,
        "PGPRÉC" | "PGPREC" | "PAGEUP" => 0x21,
        "PGSUIV" | "PAGEDOWN" => 0x22,
        "ESPACE" | "SPACE" => 0x20,
        "VERRMAJ" | "CAPSLOCK" => 0x14,
        // noms écrits par l'éditeur du socle (français, ou nom anglais d'egui)
        "TAB" => 0x09,
        "ENTRÉE" | "ENTREE" | "ENTER" => 0x0D,
        "ÉCHAP" | "ECHAP" | "ESCAPE" => 0x1B,
        "RETOUR ARRIÈRE" | "BACKSPACE" => 0x08,
        "MINUS" => 0xBD,
        "PLUS" | "EQUALS" => 0xBB,
        "COMMA" => 0xBC,
        "PERIOD" => 0xBE,
        "SEMICOLON" => 0xBA,
        "ARRÊTDÉFIL" | "SCROLLLOCK" => 0x91,
        "SOURIS3" | "MOUSE3" | "MOUSE 3" | "CLIC MOLETTE" | "MIDDLE" => 0x04,
        "SOURIS4" | "MOUSE4" | "MOUSE 4" | "XBUTTON1" => 0x05,
        "SOURIS5" | "MOUSE5" | "MOUSE 5" | "XBUTTON2" => 0x06,
        k if k.chars().count() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) => k.as_bytes()[0] as u32,
        k if k.starts_with('F') && k[1..].parse::<u32>().is_ok_and(|n| (1..=24).contains(&n)) => 0x6F + k[1..].parse::<u32>().ok()?,
        _ => return None,
    })
}

/// `Ctrl+Alt+S` → (modificateurs MOD_*, touche virtuelle). Il faut au moins un modificateur.
/// Chaîne vide → (0, 0) : raccourci désactivé.
pub fn parse(s: &str) -> Option<(u32, u32)> {
    if s.trim().is_empty() {
        return Some((0, 0));
    }
    let mut m = 0;
    let mut vk = None;
    for p in s.split('+') {
        match p.trim().to_uppercase().as_str() {
            "CTRL" | "CTL" | "CONTROL" => m |= CTRL,
            "ALT" => m |= ALT,
            "SHIFT" | "MAJ" => m |= SHIFT,
            "WIN" => m |= WIN,
            k => vk = Some(touche(k)?),
        }
    }
    (m != 0).then_some(())?;
    // avec Ctrl, la touche Pause envoie « Break » (VK_CANCEL), pas VK_PAUSE
    vk.map(|v| (m, if v == 0x13 && m & CTRL != 0 { 0x03 } else { v }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn analyse() {
        assert_eq!(parse("Ctrl+Alt+S"), Some((3, b'S' as u32)));
        assert_eq!(parse("ctrl+alt+↑"), Some((3, 0x26)));
        assert_eq!(parse("Ctrl+Alt+Pause"), Some((3, 0x03)));
        assert_eq!(parse("Alt+Pause"), Some((1, 0x13)));
        assert_eq!(parse("Ctrl+Maj+F5"), Some((6, 0x74)));
        assert_eq!(parse("S"), None);
        assert_eq!(parse("Ctrl+Truc"), None);
        assert_eq!(parse(""), Some((0, 0)));
        for a in Act::TOUS {
            assert!(parse(a.defaut()).is_some_and(|(m, v)| m != 0 && v != 0), "{a:?}");
        }
        assert_eq!(touche("Souris4"), Some(5));
        assert_eq!(touche("Mouse 5"), Some(6));
    }

    #[test]
    fn anciens_raccourcis_convertis() {
        let mut l = vec![(Act::Panneau, "ctrl+alt+c".to_string()), (Act::Hud, "Ctrl+Shift+F5".into()), (Act::Micro, "Win+Alt+M".into()), (Act::Led, "Ctrl+Souris4".into()), (Act::ModeIa, "".into()), (Act::EcranPlus, "Ctrl+Alt+↑".into()), (Act::Urgence, "Ctrl+Alt+Pause".into())];
        assert!(convertir(&mut l));
        let t: Vec<&str> = l.iter().map(|(_, t)| t.as_str()).collect();
        assert_eq!(t, ["Ctrl+Alt+C", "Ctrl+Maj+F5", "Win+Alt+M", "Ctrl+Souris4", "", "Ctrl+Alt+↑", "Ctrl+Alt+Pause"]);
        assert!(!convertir(&mut l), "une seule fois");
        // tous les défauts sont déjà écrits comme l'éditeur
        let mut d = defauts();
        assert!(!convertir(&mut d));
        let e = entrees(&l);
        assert_eq!(e[0].raccourci.map(|r| r.texte()).as_deref(), Some("Ctrl+Alt+C"));
        // Win et souris : gardés, montrés dans le nom
        assert!(e[2].raccourci.is_none() && e[2].nom.contains("Win"));
        assert!(e[3].raccourci.is_none() && e[3].nom.contains("Souris4"));
        assert!(e[4].raccourci.is_none() && !e[4].nom.contains('('));
        // ce que l'éditeur écrit, le Centre sait l'enregistrer
        for k in ["Ctrl+Alt+Entrée", "Ctrl+Alt+Retour arrière", "Ctrl+Maj+Tab", "Ctrl+Alt+Début", "Ctrl+Alt+PgPréc", "Alt+Maj+Espace"] {
            let r = Raccourci::lire(k).unwrap_or_else(|| panic!("{k}"));
            assert!(parse(&r.texte()).is_some_and(|(m, v)| m != 0 && v != 0), "{k}");
        }
    }
}
