//! Aides des tests : un dossier de réglages temporaire, jamais celui de l'utilisateur.

/// Fixe `CENTRE_DIR` sur un dossier temporaire propre à ce processus de test.
pub fn dossier(_module: &str) -> std::path::PathBuf {
    static D: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    D.get_or_init(|| {
        let d = std::env::temp_dir().join(format!("centre-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        // SAFETY : fixé une seule fois, avant toute lecture par les tests de ce processus
        unsafe { std::env::set_var("CENTRE_DIR", &d) };
        d
    })
    .clone()
}

/// Tables anglaises : bien formées, et chaque texte `tr!` du code a sa traduction.
#[test]
fn traductions() {
    let mut tout = String::new();
    for (_, t) in crate::LANGUES {
        // seule la table principale porte « @nom »
        if let Err(e) = socle::i18n::check(&format!("@nom = English
{}", t.replace("@nom = English", ""))) {
            panic!("{e:#?}");
        }
        tout.push_str(t);
        tout.push('\n');
    }
    let manque = socle::i18n::missing(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")), &tout);
    assert!(manque.is_empty(), "sans traduction : {manque:#?}");
}

/// Vraie mise à jour, après publication : une copie de cet exe de test, nommée `Control.exe` dans
/// le dossier `CENTRE_ESSAI_MAJ`, se remplace elle-même par la dernière version publiée.
/// `cargo test vraie_mise_a_jour -- --ignored`
#[test]
#[ignore = "télécharge la version publiée"]
fn vraie_mise_a_jour() {
    let d = std::path::PathBuf::from(std::env::var_os("CENTRE_ESSAI_MAJ").expect("CENTRE_ESSAI_MAJ : dossier vide"));
    std::fs::create_dir_all(&d).unwrap();
    let exe = d.join("Control.exe");
    assert!(!exe.exists(), "{} existe déjà", exe.display());
    std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    let s = std::process::Command::new(&exe).args(["essai::remplacer_cet_exe", "--exact", "--ignored", "--nocapture"]).env("CENTRE_REMPLACER", "1").status().unwrap();
    assert!(s.success());
    assert!(d.join("Control.exe.essai").exists(), "la nouvelle version est à l'essai");
}

/// Lancé par `vraie_mise_a_jour` seulement.
#[test]
#[ignore = "remplace l'exe qui l'exécute"]
fn remplacer_cet_exe() {
    if std::env::var_os("CENTRE_REMPLACER").is_none() {
        return;
    }
    let u = socle::update::Updater { current: "0.0.1", ..crate::app::UPDATER.clone() };
    let r = u.check().unwrap().expect("une version publiée");
    println!("{} {}", r.tag, u.install(&r, &|_| {}).unwrap().display());
}

/// Panneau fermé : sans passe egui, seule la première demande d'image arrive à la boucle (la fin
/// d'une mise à jour serait vue jusqu'à 30 s plus tard) ; `Runner::passe_cachee` les fait toutes
/// arriver, puis s'arrête d'elle-même.
#[test]
fn passe_cachee_rearme_les_demandes_d_image() {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static N: AtomicU32 = AtomicU32::new(0);
    let ctx = egui::Context::default();
    ctx.set_request_repaint_callback(|_| {
        N.fetch_add(1, Relaxed);
    });
    let vider = || {
        for i in 0.. {
            assert!(i < 10, "les passes vides ne s'arrêtent pas");
            if N.swap(0, Relaxed) == 0 {
                return;
            }
            ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        }
    };
    ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
    vider();
    ctx.request_repaint();
    ctx.request_repaint();
    assert_eq!(N.load(Relaxed), 1, "la deuxième est avalée");
    vider();
    ctx.request_repaint();
    assert_eq!(N.load(Relaxed), 1, "réarmé");
}
