//! Entrée vidéo d'un écran (DDC/CI, code 0x60) : lecture de ce que l'écran annonce, noms, et
//! changement avec retour automatique s'il ne confirme pas. Aucun appel système ici : le vrai
//! DDC/CI est dans `ecran.rs`, les essais ont une fausse prise.

use socle::tr;
use std::collections::BTreeMap;

/// Code VCP « Input Select ».
pub const VCP: u8 = 0x60;

/// Ce qu'on demande à un écran.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Voulu {
    Code(u8),
    /// cette entrée, ou celle d'avant si l'écran y est déjà (raccourci)
    Bascule(u8),
    /// l'entrée d'avant notre premier changement
    Retour,
}

/// Une entrée d'un écran donné (scènes, raccourci).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Entree {
    pub ecran: String,
    pub code: u8,
}

/// Entrées de `… 60(0F 11 12) …` dans la réponse de l'écran à « que sais-tu faire ? ». Les entrées
/// analogiques sont laissées de côté si l'écran en a des numériques : beaucoup les annoncent sans
/// avoir la prise.
pub fn annoncees(reponse: &str) -> Vec<u8> {
    let Some(vcp) = reponse.to_ascii_lowercase().find("vcp(").map(|i| &reponse[i + 4..]) else { return vec![] };
    // au premier niveau de `vcp(…)` seulement : un « 60 » peut être une valeur d'un autre code
    let (mut prof, mut mot, mut liste) = (0, String::new(), "");
    for (i, c) in vcp.char_indices() {
        match c {
            '(' if prof == 0 && mot == "60" => {
                liste = vcp[i + 1..].split(')').next().unwrap_or("");
                break;
            }
            '(' => prof += 1,
            ')' if prof == 0 => break,
            ')' => prof -= 1,
            _ => {}
        }
        if c.is_ascii_hexdigit() && prof == 0 {
            mot.push(c);
        } else {
            mot.clear();
        }
    }
    let mut v: Vec<u8> = liste.split_whitespace().filter_map(|x| u8::from_str_radix(x, 16).ok()).filter(|c| *c != 0).collect();
    if v.iter().any(|c| *c >= 0x0F) {
        v.retain(|c| *c >= 0x0F);
    }
    v.sort();
    v.dedup();
    v
}

pub fn nom(code: u8) -> String {
    match code {
        0x01 | 0x02 => format!("VGA {code}"),
        0x03 | 0x04 => format!("DVI {}", code - 2),
        0x0F | 0x10 => format!("DisplayPort {}", code - 0x0E),
        0x11 | 0x12 => format!("HDMI {}", code - 0x10),
        0x1B => "USB-C".into(),
        c => tr!("Entrée {n}", n = c),
    }
}

/// `hdmi1`, `HDMI 1`, `dp2`, `usb-c`, `17` → code, parmi les entrées données ; `hdmi` tout court :
/// la première.
pub fn lire(q: &str, parmi: &[u8]) -> Option<u8> {
    let plat = |s: &str| s.to_lowercase().replace("displayport", "dp").replace([' ', '-'], "");
    let q = plat(q);
    let exact = parmi.iter().copied().find(|c| plat(&nom(*c)) == q || c.to_string() == q);
    exact.or_else(|| parmi.iter().copied().find(|c| !q.is_empty() && plat(&nom(*c)).trim_end_matches(|c: char| c.is_ascii_digit()) == q))
}

/// Code à écrire ; `None` : rien à faire.
pub fn cible(v: Voulu, actuelle: Option<u8>, avant: Option<u8>) -> Option<u8> {
    let c = match v {
        Voulu::Code(c) => Some(c),
        Voulu::Bascule(c) if actuelle == Some(c) => avant,
        Voulu::Bascule(c) => Some(c),
        Voulu::Retour => avant,
    };
    c.filter(|c| Some(*c) != actuelle)
}

/// Un écran au bout du DDC/CI, ou un faux.
pub trait Prise {
    fn lire(&mut self) -> Option<u8>;
    fn ecrire(&mut self, code: u8) -> bool;
    /// l'écran est-il encore dans la liste de Windows ?
    fn branche(&mut self) -> bool;
    fn attendre(&mut self);
}

fn fichier() -> std::path::PathBuf {
    crate::ecran::model::dossier().join("entrees-avant.json")
}

/// Entrées d'avant nos changements, gardées sur le disque : le retour marche après un redémarrage.
pub fn avant() -> BTreeMap<String, u8> {
    std::fs::read(fichier()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn noter_avant(id: &str, code: Option<u8>) {
    let mut m = avant();
    match code {
        Some(c) => {
            m.entry(id.into()).or_insert(c);
        }
        None => {
            m.remove(id);
        }
    }
    if m.is_empty() {
        let _ = std::fs::remove_file(fichier());
    } else if let Ok(j) = serde_json::to_vec(&m) {
        let _ = std::fs::create_dir_all(crate::ecran::model::dossier());
        let _ = socle::paths::write_atomic(&fichier(), &j);
    }
}

/// Change l'entrée. L'écran doit d'abord dire où il en est (sans quoi aucun retour n'est possible)
/// et confirmer ensuite, en 9 s au plus ; sinon l'entrée d'avant est remise.
pub fn changer(id: &str, v: Voulu, annoncees: &[u8], p: &mut impl Prise) -> Result<String, String> {
    let Some(actuelle) = p.lire() else { return Err(tr!("L'écran ne dit pas son entrée actuelle : rien n'a changé").into()) };
    let Some(code) = cible(v, Some(actuelle), avant().get(id).copied()) else {
        if v == Voulu::Retour {
            noter_avant(id, None);
        }
        return Ok(tr!("Déjà sur {e}", e = nom(actuelle)));
    };
    if !annoncees.contains(&code) {
        return Err(tr!("L'écran n'annonce pas l'entrée {e} : rien n'a changé", e = nom(code)));
    }
    noter_avant(id, Some(actuelle));
    let mut vue = None;
    if p.ecrire(code) {
        for _ in 0..6 {
            p.attendre();
            vue = p.lire();
            // beaucoup d'écrans quittent le PC en changeant d'entrée : c'est réussi aussi
            if vue == Some(code) || (vue.is_none() && !p.branche()) {
                if avant().get(id) == Some(&code) {
                    noter_avant(id, None); // revenu au point de départ
                }
                return Ok(tr!("Entrée : {e}", e = nom(code)));
            }
        }
    }
    if vue != Some(actuelle) {
        p.ecrire(actuelle);
    }
    if avant().get(id) == Some(&actuelle) {
        noter_avant(id, None);
    }
    Err(tr!("L'écran n'a pas confirmé {e} : retour à {a}", e = nom(code), a = nom(actuelle)))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Faux {
        actuelle: u8,
        /// ne change pas d'entrée
        sourd: bool,
        /// ne répond plus après un changement
        muet: bool,
        /// disparaît de Windows après un changement
        part: bool,
        change: bool,
        ecrits: Vec<u8>,
    }

    impl Faux {
        fn new() -> Self {
            Faux { actuelle: 0x0F, sourd: false, muet: false, part: false, change: false, ecrits: vec![] }
        }
    }

    impl Prise for Faux {
        fn lire(&mut self) -> Option<u8> {
            (!(self.change && (self.muet || self.part))).then_some(self.actuelle)
        }
        fn ecrire(&mut self, code: u8) -> bool {
            self.ecrits.push(code);
            if !self.sourd {
                self.change = true;
                self.actuelle = code;
            }
            true
        }
        fn branche(&mut self) -> bool {
            !self.part
        }
        fn attendre(&mut self) {}
    }

    /// `entrees-avant.json` est commun à tous les tests du processus : un seul à la fois.
    static FICHIER: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn entrees_annoncees() {
        // réponse réelle d'un écran Samsung : il annonce aussi VGA et DVI, sans les prises
        let vrai = "(prot(monitor)type(lcd)model(FALCON)cmds(01 02 03 07 0C E3 F3)vcp(02 04 05 08 10 12 14(05 08 0B 0C) 16 18 1A 52 60(01 03 04 11 12 0F 10) 62 8D FF)mswhql(1)mccs_ver(2.0))";
        let v = annoncees(vrai);
        assert_eq!(v.iter().map(|c| nom(*c)).collect::<Vec<_>>(), ["DisplayPort 1", "DisplayPort 2", "HDMI 1", "HDMI 2"]);
        assert!(annoncees("vcp(14(60 0B) 60 62)").is_empty(), "60 sans liste");
        assert_eq!(annoncees("VCP(14(60 0B) 60(01 03) 62)"), [1, 3], "vieil écran : ses entrées analogiques");
        assert!(annoncees("").is_empty() && annoncees("vcp(60(").is_empty() && annoncees("é vcp(10 12)").is_empty());
        let l = |q: &str| lire(q, &v);
        assert_eq!((l("hdmi2"), l("DP 1"), l("displayport-2"), l("17"), l("hdmi")), (Some(0x12), Some(0x0F), Some(0x10), Some(0x11), Some(0x11)));
        assert_eq!((l("usb-c"), l("")), (None, None));
    }

    #[test]
    fn changement_confirme_puis_retour() {
        let _v = FICHIER.lock().unwrap_or_else(|e| e.into_inner());
        crate::essai::dossier("entree");
        let (id, a) = ("ecran-confirme", [0x0F, 0x11]);
        let mut p = Faux::new();
        assert!(changer(id, Voulu::Bascule(0x11), &a, &mut p).is_ok());
        assert_eq!((p.actuelle, avant().get(id).copied()), (0x11, Some(0x0F)));
        // deuxième appui : l'entrée d'avant, et plus rien à rendre
        assert!(changer(id, Voulu::Bascule(0x11), &a, &mut p).is_ok());
        assert_eq!((p.actuelle, avant().get(id)), (0x0F, None));
        assert!(changer(id, Voulu::Retour, &a, &mut p).is_ok());
        assert_eq!(p.ecrits, [0x11, 0x0F], "rien à rendre : aucune écriture");
        assert!(changer(id, Voulu::Code(0x12), &a, &mut p).is_err());
        assert_eq!(p.ecrits.len(), 2, "entrée non annoncée : aucune écriture");
    }

    #[test]
    fn ecran_qui_repond_mal() {
        let _v = FICHIER.lock().unwrap_or_else(|e| e.into_inner());
        crate::essai::dossier("entree");
        let a = [0x0F, 0x11];
        // il n'obéit pas : l'entrée n'a pas bougé
        let mut p = Faux { sourd: true, ..Faux::new() };
        assert!(changer("sourd", Voulu::Code(0x11), &a, &mut p).is_err());
        assert_eq!((p.actuelle, avant().get("sourd")), (0x0F, None));
        // il ne répond plus mais reste branché : on revient
        let mut p = Faux { muet: true, ..Faux::new() };
        assert!(changer("muet", Voulu::Code(0x11), &a, &mut p).is_err());
        assert_eq!((p.ecrits.clone(), avant().get("muet")), (vec![0x11, 0x0F], None));
        // il quitte le PC : réussi, le retour reste noté
        let mut p = Faux { part: true, ..Faux::new() };
        assert!(changer("part", Voulu::Code(0x11), &a, &mut p).is_ok());
        assert_eq!((p.actuelle, avant().get("part").copied()), (0x11, Some(0x0F)));
        noter_avant("part", None);
        // il ne dit pas où il en est : on n'essaie même pas
        let mut p = Faux { muet: true, change: true, ..Faux::new() };
        assert!(changer("inconnu", Voulu::Code(0x11), &a, &mut p).is_err());
        assert!(p.ecrits.is_empty());
    }
}
