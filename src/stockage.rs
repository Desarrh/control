//! Fichiers de Control : `%APPDATA%\Control\<module>.json` (`CENTRE_DIR` pour les essais).
//! Ancien nom : Centre (`%APPDATA%\Centre` déplacé au premier démarrage, gardé en `Centre.migre`).
//! Au premier lancement, les réglages de Pénombre, Mixeur et HUD sont repris tels quels.

use serde::Serialize;
use serde::de::DeserializeOwned;
use std::path::PathBuf;

pub const ANCIEN: &str = "Centre";
pub const NOUVEAU: &str = "Control";
static NOM: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// Tout au début de `main` : déplace les données de l'ancien nom (hors mode test, sauf
/// `SOCLE_RENOMMAGE=1`). Le nom renvoyé sert à tout pendant la session.
pub fn init() -> &'static str {
    NOM.get_or_init(|| if !socle::testmode::enabled() || renommage_force() { socle::instance::renommage(ANCIEN, NOUVEAU) } else { NOUVEAU })
}

fn renommage_force() -> bool {
    std::env::var_os("SOCLE_RENOMMAGE").is_some_and(|v| v == "1")
}

/// Nom des dossiers et de l'instance pour cette session : Control (Centre si l'ancien tourne
/// encore ou si la copie a échoué).
pub fn app() -> &'static str {
    NOM.get().copied().unwrap_or(NOUVEAU)
}

/// Mode test (`SOCLE_TEST=1`) ou tests unitaires : règle n° 0, rien de réel n'est touché, aucune autre
/// appli n'est lancée.
pub fn essai() -> bool {
    cfg!(test) || socle::testmode::enabled()
}

pub fn dossier() -> PathBuf {
    #[cfg(test)]
    return crate::essai::dossier("");
    #[cfg(not(test))]
    match std::env::var_os("CENTRE_DIR") {
        Some(d) => PathBuf::from(d),
        // règle n° 0 : en mode test, jamais les vrais réglages (ni `centre-etat.json`)
        None if socle::testmode::enabled() && !renommage_force() => std::env::temp_dir().join("ControlTest"),
        None => socle::paths::config_dir(app()),
    }
}

pub fn chemin(module: &str) -> PathBuf {
    dossier().join(format!("{module}.json"))
}

pub fn charger<T: DeserializeOwned + Serialize + Default>(module: &str) -> T {
    lire(&chemin(module))
}

/// Un fichier abîmé ou illisible est dit une fois ; le socle en garde une copie, ou ne l'écrase pas.
pub fn lire<T: DeserializeOwned + Serialize + Default>(f: &std::path::Path) -> T {
    let (r, l) = socle::settings::lire_de(f);
    if let Some(m) = l.message() {
        crate::avis::erreur(m);
    }
    r
}

pub fn sauver<T: Serialize>(module: &str, r: &T) -> Result<(), String> {
    socle::settings::save_to(&chemin(module), r).map_err(|e| socle::tr!("Réglages non enregistrés : {e}", e = e))
}

/// Reprise des anciennes applis (une seule fois : seulement si le fichier du Centre manque).
/// Jamais en mode test ni avec `CENTRE_DIR`.
pub fn importer() -> Vec<&'static str> {
    if socle::testmode::enabled() || std::env::var_os("CENTRE_DIR").is_some() {
        return vec![];
    }
    let mut faits = vec![];
    // rétroéclairage d'origine noté par Pénombre pendant qu'il assombrissait : sans lui, le
    // Centre prendrait le rétroéclairage baissé pour celui de l'utilisateur
    let garde = socle::paths::config_dir("Penombre").join("garde.json");
    if garde.is_file() && !dossier().join("garde.json").exists() {
        let _ = std::fs::create_dir_all(dossier());
        let _ = std::fs::copy(&garde, dossier().join("garde.json"));
    }
    for (ancien, module) in [("Penombre", "ecran"), ("Mixeur", "son"), ("HUD", "hud")] {
        let de = socle::paths::config_dir(ancien).join("settings.json");
        let vers = chemin(module);
        if !vers.exists() && de.is_file() {
            let _ = std::fs::create_dir_all(dossier());
            if std::fs::copy(&de, &vers).is_ok() {
                faits.push(ancien);
            }
        }
    }
    faits
}

#[cfg(test)]
mod tests {
    /// Faux profil : `%APPDATA%\Centre` et `%LOCALAPPDATA%\Centre` → Control, ancien en `.migre`.
    #[test]
    fn migration_centre_vers_control() {
        let t = std::env::temp_dir().join(format!("control-migration-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let (roam, local) = (t.join("Roaming"), t.join("Local"));
        std::fs::create_dir_all(roam.join(super::ANCIEN)).unwrap();
        std::fs::create_dir_all(local.join(super::ANCIEN)).unwrap();
        std::fs::write(roam.join(super::ANCIEN).join("ecran.json"), b"{\"a\":1}").unwrap();
        std::fs::write(roam.join(super::ANCIEN).join("presence.tsv"), b"2026-12-12\t3600\n").unwrap();
        std::fs::write(local.join(super::ANCIEN).join("niveau-ecran.txt"), b"soir").unwrap();
        let m = socle::paths::migrer_dans(&[roam.clone(), local.clone()], super::ANCIEN, super::NOUVEAU);
        assert!(!matches!(m, socle::paths::Migration::Echec(_)));
        assert_eq!(std::fs::read(roam.join("Control").join("ecran.json")).unwrap(), b"{\"a\":1}");
        assert_eq!(std::fs::read(roam.join("Control").join("presence.tsv")).unwrap(), b"2026-12-12\t3600\n");
        assert_eq!(std::fs::read(local.join("Control").join("niveau-ecran.txt")).unwrap(), b"soir");
        assert!(roam.join("Centre.migre").is_dir() && local.join("Centre.migre").is_dir());
        assert!(!roam.join("Centre").exists());
        let _ = std::fs::remove_dir_all(&t);
    }
}
