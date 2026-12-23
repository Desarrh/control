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

/// Aucun programme lancé sans `creation_flags` : sans CREATE_NO_WINDOW, une console peut s'ouvrir et
/// faire sortir l'utilisateur d'un jeu en plein écran.
#[test]
fn aucun_lancement_avec_console() {
    fn voir(d: &std::path::Path, fautes: &mut Vec<String>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                voir(&p, fautes);
            } else if p.extension().is_some_and(|x| x == "rs") {
                let s = std::fs::read_to_string(&p).unwrap();
                let motif = concat!("process::Comm", "and::new");
                fautes.extend(s.match_indices(motif).filter(|(i, _)| !s[*i..].split(';').next().unwrap().contains("creation_flags")).map(|(i, _)| format!("{}:{}", p.display(), s[..i].lines().count())));
            }
        }
    }
    let racine = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut fautes = vec![];
    voir(&racine.join("src"), &mut fautes);
    voir(&racine.join("relais"), &mut fautes);
    assert!(fautes.is_empty(), "{fautes:#?}");
}

/// Vraie mise à jour, après publication : une copie de cet exe de test, nommée `Control.exe` dans
/// le dossier `CENTRE_ESSAI_MAJ`, se remplace elle-même par la dernière version publiée.
/// `cargo test vraie_mise_a_jour -- --ignored`
#[test]
#[ignore = "télécharge la version publiée"]
fn vraie_mise_a_jour() {
    use std::os::windows::process::CommandExt;
    let d = std::path::PathBuf::from(std::env::var_os("CENTRE_ESSAI_MAJ").expect("CENTRE_ESSAI_MAJ : dossier vide"));
    std::fs::create_dir_all(&d).unwrap();
    let exe = d.join("Control.exe");
    assert!(!exe.exists(), "{} existe déjà", exe.display());
    std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    let s = std::process::Command::new(&exe).args(["essai::remplacer_cet_exe", "--exact", "--ignored", "--nocapture"]).env("CENTRE_REMPLACER", "1").creation_flags(0x0800_0000).status().unwrap();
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

/// Captures sans aucune fenêtre (l'utilisateur peut jouer en plein écran) : l'interface est rendue
/// en mémoire, données inventées. `CENTRE_CAPTURES=<dossier>`.
#[test]
#[ignore = "écrit des images"]
fn captures_sans_fenetre() {
    use crate::app::{App, HAUTEUR, LARGEUR, MINI, Onglet};
    use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
    let sortie = std::path::PathBuf::from(std::env::var_os("CENTRE_CAPTURES").expect("CENTRE_CAPTURES : dossier"));
    let d = dossier("captures");
    let e = |n: &str, t: &str| std::fs::write(d.join(n), t).unwrap();
    for langue in ["fr", "en"] {
        for (nom, onglet, defiler, petite) in [("raccourcis", Onglet::Reglages, 1500.0, false), ("scene", Onglet::Reglages, 2200.0, false), ("presence", Onglet::Energie, 560.0, false), ("energie", Onglet::Energie, 0.0, false), ("micro", Onglet::Micro, 0.0, false), ("accueil-etroit", Onglet::Accueil, 0.0, true), ("mini", Onglet::Accueil, 0.0, false)] {
            e("centre.json", r#"{"maj":{"auto":false},"apparence":{"theme":"sombre","fond":{"source":{"type":"uni"}}}}"#);
            e("ecran.json", r#"{"entree_raccourci":{"ecran":"faux-1","code":17},"auto":{"actif":false},"manuel":{"retro":60,"lum":1.0,"teinte":"Neutre","zero_bleu":false}}"#);
            e("scenes.json", r#"{"scenes":[{"id":"film","nom":"Film","hdr":true,"entree":{"ecran":"faux-1","code":17},"sortie":"Speakers","sorties_apps":[["discord","Headset"],["opera","Speakers"]],"notifications":true}]}"#);
            // SAFETY : ce test est lancé seul
            unsafe { std::env::set_var("CENTRE_SCENE", if nom == "scene" { "film" } else { "" }) };
            let ctx = egui::Context::default();
            let mut a = App::new(&ctx, true);
            socle::i18n::init(&crate::LANGUES, langue);
            a.r.onglet = onglet;
            a.defiler = (defiler > 0.0).then_some(defiler);
            a.visible = true;
            let mini = nom == "mini";
            let z = crate::dessin::ZOOM * if petite { 0.66 } else { 1.0 };
            let pts = if mini { egui::vec2(MINI, a.mini_hauteur()) } else { egui::vec2(LARGEUR, HAUTEUR) / crate::dessin::ZOOM };
            let (w, h) = ((pts.x * z) as usize, (pts.y * z) as usize);
            ctx.set_zoom_factor(z);
            let mut r = EguiSoftwareRender::new(ColorFieldOrder::Bgra);
            let mut buf = vec![0u32; w * h];
            for i in 0..12 {
                let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, pts)), time: Some(i as f64 * 0.1), focused: true, ..Default::default() };
                let out = ctx.run_ui(raw, |ui| if mini { a.mini(ui) } else { a.frame(ui) });
                let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
                if mini {
                    let c = a.pal.popup;
                    buf.fill(u32::from_be_bytes([0, c.r(), c.g(), c.b()]));
                } else {
                    a.hab.composer(&ctx, &mut buf, w, h);
                }
                r.render(&mut BufferMutRef::new(bytemuck::cast_slice_mut(&mut buf), w, h), &prims, &out.textures_delta, out.pixels_per_point);
                let mut t = out.textures_delta;
                t.clear();
            }
            let rgb: Vec<u8> = buf.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
            image::save_buffer(sortie.join(format!("control-{nom}-{langue}.png")), &rgb, w as u32, h as u32, image::ColorType::Rgb8).unwrap();
        }
    }
}

/// Temps des gestes les plus fréquents, sur matériel factice : `cargo test --release mesures -- --ignored --nocapture`.
#[test]
#[ignore = "mesure des temps"]
fn mesures() {
    use crate::app::{App, Onglet};
    use std::time::{Duration, Instant};
    dossier("mesures");
    let ctx = egui::Context::default();
    let mut a = App::new(&ctx, true);
    a.ecran.r.auto.actif = false;
    a.ecran.r.fondu_ms = 0;
    a.ecran.choisir(crate::ecran::model::Etat::JOUR);
    a.visible = true;
    let image = |a: &mut App, x: f32| {
        let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1184.0, 800.0))), focused: true, events: vec![egui::Event::PointerMoved(egui::pos2(300.0 + x, 40.0))], ..Default::default() };
        let mut o = ctx.run_ui(raw, |ui| a.frame(ui));
        o.textures_delta.clear();
        ctx.tessellate(o.shapes, o.pixels_per_point).len()
    };
    for _ in 0..5 {
        image(&mut a, 0.0);
    }
    a.tick(&ctx);
    let dire = |nom: &str, n: usize, f: &mut dyn FnMut(usize)| {
        let mut v: Vec<Duration> = (0..n).map(|i| {
            let t = Instant::now();
            f(i);
            t.elapsed()
        }).collect();
        let moyenne = v.iter().sum::<Duration>().as_secs_f64() * 1e6 / n as f64;
        v.sort();
        println!("{nom} | {:.1} | {moyenne:.1} | {:.1}", v[n / 2].as_secs_f64() * 1e6, v[n * 95 / 100].as_secs_f64() * 1e6);
    };
    dire("tour de boucle au repos", 4000, &mut |_| {
        let _ = a.tick(&ctx);
    });
    dire("cran de volume", 200, &mut |i| {
        a.son.molette_icone(if i % 20 < 10 { 1 } else { -1 });
        let _ = a.tick(&ctx);
    });
    dire("cran de luminosité", 200, &mut |i| {
        a.ecran.pas(if i % 20 < 10 { -5 } else { 5 });
        let _ = a.tick(&ctx);
    });
    for o in [Onglet::Accueil, Onglet::Son, Onglet::Reglages] {
        a.ouvrir_onglet(o);
        a.tick(&ctx);
        for _ in 0..5 {
            image(&mut a, 0.0);
        }
        dire(&format!("image {o:?} (sans les pixels)"), 300, &mut |i| {
            image(&mut a, (i % 50) as f32);
        });
    }
    // image entière, pixels compris, redessinée de zéro
    use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
    a.ouvrir_onglet(Onglet::Accueil);
    let mut buf = vec![0u32; 1184 * 800];
    dire("ouverture : première image, pixels compris", 40, &mut |_| {
        let ctx = egui::Context::default();
        let mut r = EguiSoftwareRender::new(ColorFieldOrder::Bgra);
        for _ in 0..2 {
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1184.0, 800.0))), focused: true, ..Default::default() };
            let mut o = ctx.run_ui(raw, |ui| a.frame(ui));
            let prims = ctx.tessellate(o.shapes, o.pixels_per_point);
            a.hab.composer(&ctx, &mut buf, 1184, 800);
            r.render(&mut BufferMutRef::new(bytemuck::cast_slice_mut(&mut buf), 1184, 800), &prims, &o.textures_delta, o.pixels_per_point);
            o.textures_delta.clear();
        }
    });
}
