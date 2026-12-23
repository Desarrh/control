//! Essais de « Windows nu » : un par façon de rester sans bureau. Le faux système suffit pour la
//! logique ; `programmes_factices` refait tout avec de vraies fenêtres et de vrais processus,
//! copies de cet exe d'essai, dans la station invisible de `fond` seulement.

use super::*;
use crate::app::App;
use egui::{Id, Rect, pos2};

fn dossier(nom: &str) -> PathBuf {
    let d = crate::essai::dossier("nu").join(format!("nu-{nom}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn p(nom: &str, fenetre: bool) -> Programme {
    Programme { cle: nom.into(), nom: nom.into(), exe: format!(r"C:\Apps\{nom}.exe"), pids: vec![1], memoire: GO, fenetre, travail: false }
}

/// Trois applis : `navigateur` et `notes` ont une fenêtre, `chat` tourne près de l'horloge.
fn moteur(nom: &str) -> (Arc<Moteur>, PathBuf) {
    let f = dossier(nom).join("nu-etat.json");
    let faux = Faux::new(f.clone(), vec![p("navigateur", true), p("notes", true), p("chat", false)]);
    (Moteur::new(Box::new(faux), f.clone()), f)
}

fn faux(m: &Moteur) -> std::sync::MutexGuard<'_, FauxEtat> {
    // SAFETY : tous les moteurs de ces essais sont faits avec un `Faux`
    unsafe { &*(&*m.sys as *const dyn Systeme as *const Faux) }.e()
}

fn plan(m: &Moteur) -> Plan {
    Plan { programmes: m.sys.programmes().into_iter().map(|p| (p.clone(), false, p.cle == "chat")).collect(), bureau: true, ..Default::default() }
}

fn attendre(m: &Moteur, phase: Phase) {
    for _ in 0..500 {
        if m.vue().phase == phase {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("{:?} au lieu de {phase:?}", m.vue().phase);
}

/// 1. L'état est sur le disque avant la première fermeture ; s'il ne peut pas l'être, rien ne ferme.
#[test]
fn etat_ecrit_avant_toute_fermeture() {
    let (m, f) = moteur("etat");
    faux(&m).reponses = vec![("chat".into(), Reste::Cache)];
    m.fermer(&plan(&m));
    assert_eq!(faux(&m).journal, ["veilleur", "demande navigateur", "demande notes", "demande chat", "arrêt chat", "ferme le bureau"], "« SANS ÉTAT » : fermé trop tôt");
    assert_eq!(m.vue().phase, Phase::Active);
    let e = lire_etat(&f).unwrap();
    assert_eq!(e.ancien, Some(Ancien { pid: 7, cree: 70 }), "l'Explorateur à arrêter au retour est noté avant de fermer");
    assert_eq!((e.libre, e.relancer.as_slice()), (21 * GO, &[Relance { cle: "chat".into(), commande: r#""C:\Apps\chat.exe""#.into() }][..]));

    // un dossier à la place du fichier : l'écriture échoue
    let (m, f) = moteur("etat-refuse");
    std::fs::create_dir_all(f.join("occupe")).unwrap();
    m.fermer(&plan(&m));
    assert!(faux(&m).journal.is_empty() && m.sys.bureau(), "{:?}", faux(&m).journal);
    assert_eq!((m.vue().phase, m.vue().erreur.is_empty()), (Phase::Repos, false));
}

fn image(ctx: &egui::Context, s: &mut Module, clic: Option<egui::Pos2>) -> Option<Geste> {
    let mut g = None;
    let zone = Rect::from_min_size(pos2(0.0, 0.0), s.taille());
    let bouton = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    let suite = clic.map_or(vec![vec![]], |c| vec![vec![egui::Event::PointerMoved(c)], vec![bouton(c, true)], vec![bouton(c, false)]]);
    for events in suite {
        let raw = egui::RawInput { screen_rect: Some(zone), events, focused: true, ..Default::default() };
        let pal = socle::theme::palette(true);
        ctx.run_ui(raw, |ui| g = s.ui(ui, &pal).or(g)).textures_delta.clear();
    }
    g
}

fn contexte() -> egui::Context {
    let ctx = egui::Context::default();
    socle::theme::install_fonts_with(&ctx, socle::theme::FontOptions { bold: true, ..Default::default() });
    socle::theme::install_display(&ctx);
    ctx
}

/// 2. « Rétablir » dans la fenêtre et au clavier, dans chaque état où le bureau peut manquer.
#[test]
fn retablir_toujours_accessible() {
    let ctx = contexte();
    let (m, _) = moteur("accessible");
    let mut s = Module::avec(m.clone(), Reglages::default());
    assert_eq!(s.raccourci(), None, "raccourci libre quand il n'y a rien à rétablir");
    for (phase, replie) in [(Phase::Fermeture, false), (Phase::Active, false), (Phase::Active, true), (Phase::Echec, false), (Phase::Reprise, false)] {
        m.poser(|v| v.phase = phase);
        s.replie = replie;
        s.tick(true);
        assert!(s.montree(), "{phase:?}");
        assert_eq!(s.raccourci().and_then(crate::raccourcis::parse), crate::raccourcis::parse(RACCOURCI), "{phase:?}");
        assert!(crate::raccourcis::parse(RACCOURCI).is_some());
        // (deux images : egui rend la place du bouton à l'image d'avant)
        image(&ctx, &mut s, None);
        image(&ctx, &mut s, None);
        let r = ctx.read_response(Id::unique("nu.retablir")).unwrap_or_else(|| panic!("{phase:?} : pas de bouton")).rect;
        assert!(Rect::from_min_size(pos2(0.0, 0.0), s.taille()).contains_rect(r) && r.width() >= 30.0, "{phase:?} : {r:?} dans {:?}", s.taille());
        assert_eq!(image(&ctx, &mut s, Some(r.center())), Some(Geste::Retablir), "{phase:?}, replié : {replie}");
    }
    // ni une action de Control, ni une autre appli de la suite (elles restent ouvertes) ne l'a déjà
    assert!(!crate::raccourcis::defauts().iter().any(|(_, t)| crate::raccourcis::parse(t) == crate::raccourcis::parse(RACCOURCI)));
    let r = socle::ui::raccourcis::Raccourci::lire(RACCOURCI).unwrap();
    assert_eq!(socle::ui::raccourcis::conflit_global("Control", &r), None);
    // pris quand même : on le sait dès l'aperçu, et la fenêtre montre celui qui marche
    let mut a = App::new(&contexte(), true);
    a.nu = Module::avec(moteur("refus").0, Reglages::default());
    a.enregistrer_raccourcis();
    a.nu.ouvrir_apercu();
    assert_eq!((a.nu.raccourci(), a.nu.touche().as_str()), (Some(RACCOURCI), RACCOURCI));
    a.raccourci_refuse(a.r.raccourcis.len() + a.scenes.r.scenes.len());
    assert_eq!(a.nu.touche(), "Ctrl+Alt+Pause");
}

/// 2 bis. Le raccourci agit depuis le fil de l'icône : interface bloquée, le bureau revient.
#[test]
fn raccourci_sans_l_interface() {
    let (m, f) = moteur("raccourci");
    assert!(MOTEUR.set(m.clone()).is_ok());
    for urgence in [false, true] {
        m.fermer(&plan(&m));
        assert!(!m.sys.bureau() && f.is_file());
        crate::tray::essai_touche(urgence);
        attendre(&m, Phase::Repos);
        assert!(m.sys.bureau() && !f.exists(), "urgence : {urgence}");
        m.annuler.store(false, Ordering::SeqCst);
    }
}

/// 2 ter. Demandé en pleine fermeture : elle s'arrête là, le bureau n'est même pas fermé.
#[test]
fn retour_pendant_la_fermeture() {
    let (m, f) = moteur("pendant");
    faux(&m).reponses = vec![("notes".into(), Reste::Fenetre)];
    let n = m.clone();
    m.poser(|v| v.phase = Phase::Fermeture);
    faux(&m).pendant = Some(Box::new(move |t| if t == Duration::from_secs(1) { n.retablir_a_part() }));
    m.fermer(&plan(&m));
    attendre(&m, Phase::Repos);
    let j = faux(&m).journal.clone();
    assert!(!j.iter().any(|x| x.contains("bureau")), "{j:?}");
    assert!(j.contains(&r#"lance "C:\Apps\chat.exe""#.to_string()), "déjà fermée : relancée : {j:?}");
    assert!(!f.exists());
}

/// 3. Control planté, bureau fermé : le suivant propose de rétablir, et y arrive.
#[test]
fn reprise_apres_un_plantage() {
    let (m, f) = moteur("plantage");
    m.fermer(&plan(&m));
    assert!(!m.sys.bureau());
    // un autre Control démarre et ne sait que ce qui est sur le disque
    let suivant = |bureau: bool, demarrage: i64| {
        let faux_ = Faux::new(f.clone(), vec![]);
        (faux_.e().bureau, faux_.e().ancien, faux_.e().demarrage) = (bureau, !bureau, demarrage);
        let m = Moteur::new(Box::new(faux_), f.clone());
        m.reprendre();
        m
    };
    let m = suivant(false, 0);
    let mut s = Module::avec(m.clone(), Reglages::default());
    s.tick(false);
    assert_eq!((s.vue.phase, s.montree(), s.raccourci()), (Phase::Reprise, true, Some(RACCOURCI)));
    assert_eq!(faux(&m).journal, ["veilleur"], "surveillé lui aussi, et rien d'autre sans réponse");
    assert!(m.retablir() && m.sys.bureau() && !f.exists());
    assert_eq!(faux(&m).journal[1..], ["arrête l'ancien", r#"lance "C:\Apps\chat.exe""#]);

    // « Rester » : la scène reprend, « Rétablir » marche toujours
    ecrire_etat(&f, &Etat { depuis: 5, relances: 2, ..Default::default() }).unwrap();
    let m = suivant(false, 0);
    m.rester();
    assert_eq!((m.vue().phase, lire_etat(&f).unwrap().relances), (Phase::Active, 0));
    assert!(m.retablir() && !f.exists());

    // la barre est là : il ne reste que les applis, sans rien demander
    ecrire_etat(&f, &Etat { depuis: 5, relancer: vec![Relance { cle: "chat".into(), commande: "chat".into() }], ..Default::default() }).unwrap();
    let m = suivant(true, 0);
    assert!(!m.actif() || m.vue().discret);
    attendre(&m, Phase::Repos);
    assert_eq!(faux(&m).journal, ["lance chat"]);

    // Windows a redémarré depuis : tout est déjà revenu
    ecrire_etat(&f, &Etat { depuis: 5, relancer: vec![Relance::default()], ..Default::default() }).unwrap();
    let m = suivant(false, 100);
    assert!(!m.actif() && faux(&m).journal.is_empty() && !f.exists());

    // fichier abîmé : on propose quand même
    std::fs::write(&f, b"{\"depuis\": 5, ").unwrap();
    let m = suivant(false, 100);
    assert_eq!(m.vue().phase, Phase::Reprise);
    assert!(m.retablir() && !f.exists());
}

/// 3 bis. Le veilleur : relance Control deux fois, puis rouvre le bureau lui-même.
#[test]
fn veilleur_apres_un_arret() {
    let (m, f) = moteur("veilleur");
    let relances = std::cell::Cell::new(0);
    let relancer = || {
        relances.set(relances.get() + 1);
        true
    };
    apres_l_arret(&m, relancer);
    assert_eq!(relances.get(), 0, "fermeture normale : rien à faire");
    m.fermer(&plan(&m));
    for n in 1..=2 {
        apres_l_arret(&m, relancer);
        assert_eq!((relances.get(), lire_etat(&f).unwrap().relances, m.sys.bureau()), (n, n, false));
    }
    apres_l_arret(&m, relancer);
    assert_eq!((relances.get(), m.sys.bureau(), f.exists()), (2, true, false));

    // Control introuvable (mis à jour, déplacé) : le bureau revient tout de suite
    let (m, _) = moteur("veilleur-seul");
    m.fermer(&plan(&m));
    apres_l_arret(&m, || false);
    assert!(m.sys.bureau());
}

/// 4. La barre ne revient pas : nouvel essai après quelques secondes, trois fois, puis « Réessayer ».
#[test]
fn nouvel_essai_si_la_barre_ne_revient_pas() {
    let (m, f) = moteur("essais");
    m.fermer(&plan(&m));
    faux(&m).journal.clear();
    (faux(&m).echecs, faux(&m).ecoule) = (1, Duration::ZERO);
    assert!(m.retablir());
    assert_eq!(faux(&m).journal[..2], ["arrête l'ancien", "ouvre le bureau 0"], "Windows ne l'a pas relancé : on le lance");
    assert!(faux(&m).ecoule >= ATTENTE_RETOUR, "{:?}", faux(&m).ecoule);
    assert!(!f.exists());

    m.annuler.store(false, Ordering::SeqCst);
    m.fermer(&plan(&m));
    faux(&m).journal.clear();
    (faux(&m).echecs, faux(&m).windows_relance) = (3, false);
    assert!(!m.retablir());
    assert_eq!(faux(&m).journal, ["arrête l'ancien", "ouvre le bureau 0", "ouvre le bureau 1", "ouvre le bureau 2"]);
    assert_eq!((m.vue().phase, f.is_file()), (Phase::Echec, true), "l'état reste pour réessayer");
    let mut s = Module::avec(m.clone(), Reglages::default());
    s.tick(false);
    assert!(s.montree() && s.raccourci().is_some());
    assert!(m.retablir() && m.sys.bureau() && !f.exists());
}

/// 4 bis. Le défaut du 23/12/2026 : l'ancien Explorateur reste ouvert sans barre. L'arrêter d'abord ;
/// jamais pendant une copie de fichiers, ni quand la barre est là.
#[test]
fn ancien_explorateur_arrete_d_abord() {
    let (m, f) = moteur("ancien");
    m.fermer(&plan(&m));
    faux(&m).journal.clear();
    faux(&m).copie = true;
    assert!(!m.retablir());
    assert_eq!((m.vue().phase, m.vue().copie, f.is_file()), (Phase::Echec, true, true));
    assert!(faux(&m).journal.is_empty(), "{:?}", faux(&m).journal);
    faux(&m).copie = false;
    assert!(m.retablir());
    assert_eq!(faux(&m).journal[0], "arrête l'ancien");
    assert!(!faux(&m).journal.iter().any(|x| x.starts_with("ouvre")), "Windows l'a relancé : pas de deuxième, qui ouvrirait un dossier");
    // un Explorateur figé, qui garde le verrou sans barre : attendu deux fois, arrêté à la troisième
    m.annuler.store(false, Ordering::SeqCst);
    m.fermer(&plan(&m));
    let mut e = lire_etat(&f).unwrap();
    e.ancien = None;
    ecrire_etat(&f, &e).unwrap();
    faux(&m).en_route = true;
    faux(&m).journal.clear();
    faux(&m).ecoule = Duration::ZERO;
    assert!(m.retablir());
    assert_eq!(faux(&m).journal[0], "arrête l'ancien");
    assert!(faux(&m).ecoule >= 2 * (ATTENTE_RETOUR + ATTENTE_LENTE), "{:?}", faux(&m).ecoule);
    // barre déjà là : rien n'est arrêté
    m.annuler.store(false, Ordering::SeqCst);
    m.fermer(&plan(&m));
    (faux(&m).bureau, faux(&m).ancien) = (true, true);
    faux(&m).journal.clear();
    assert!(m.retablir() && !faux(&m).journal.contains(&"arrête l'ancien".into()));
}

/// Un travail non enregistré n'est jamais perdu : une fenêtre encore ouverte n'est pas forcée.
#[test]
fn jamais_de_force_sur_une_fenetre() {
    let (m, f) = moteur("fenetre");
    faux(&m).programmes.push(p("nuage", false));
    faux(&m).reponses = vec![("notes".into(), Reste::Fenetre), ("chat".into(), Reste::Cache), ("nuage".into(), Reste::Cache), ("navigateur".into(), Reste::Cache)];
    let mut plan = plan(&m);
    for x in &mut plan.programmes {
        x.1 = x.0.cle == "nuage";
        x.2 = true;
    }
    m.fermer(&plan);
    let j = faux(&m).journal.clone();
    assert!(!j.contains(&"arrêt notes".into()) && !j.contains(&"arrêt nuage".into()), "{j:?}");
    assert!(j.contains(&"arrêt chat".into()) && j.contains(&"arrêt navigateur".into()));
    assert_eq!(m.vue().restes, ["notes", "nuage"]);
    let e: Vec<String> = lire_etat(&f).unwrap().relancer.into_iter().map(|r| r.cle).collect();
    assert_eq!(e, ["navigateur", "chat"], "ce qui est resté ouvert n'est pas relancé");
    assert!(faux(&m).ecoule >= ATTENTE_FIN, "fenêtre fermée, programme encore là : il a eu le temps d'enregistrer");

    // une copie de fichiers est en cours : le bureau reste
    let (m, _) = moteur("copie");
    faux(&m).copie = true;
    m.fermer(&self::plan(&m));
    assert!(m.sys.bureau() && m.vue().copie && m.vue().phase == Phase::Active);
    assert!(m.retablir());
}

/// Les programmes protégés ne sont ni proposés ni fermés, même écrits dans les réglages.
#[test]
fn programmes_proteges() {
    for c in ["claude", "codex", "codex-tui", "agy", "cargo", "rustc", "godot", "godot_v4.5-stable_win64", "blender", "blender-launcher", "syncthing", "chatgpt", "steam", "steamwebhelper", "twinkle tray", "monitorian", "monitorianplus", "explorer", "tube", "files", "launcher", "control", "windowsterminal", "python3.13"] {
        assert!(protege(c), "{c}");
    }
    for c in ["chat", "navigateur", "steamworks-tool", "profiles", "unclaude"] {
        assert!(!protege(c), "{c}");
    }
    let (m, _) = moteur("proteges");
    faux(&m).programmes.extend([p("claude", true), p("steam", true), Programme { travail: true, ..p("editeur", true) }]);
    let tout = Reglages { fermer: vec!["claude".into(), "steam*".into(), "editeur".into(), "chat".into()], ..Default::default() };
    let mut s = Module::avec(m, tout);
    s.ouvrir_apercu();
    assert_eq!(panneau::choisies(s.apercu.as_ref().unwrap()), ["chat"]);
    assert_eq!(s.plan().programmes.iter().map(|x| x.0.cle.as_str()).collect::<Vec<_>>(), ["chat"]);
}

/// La première fois, sans réponse, tout revient seul ; « Rester » l'arrête ; réussi, il n'y en a plus.
#[test]
fn premiere_fois() {
    let (m, f) = moteur("premiere");
    let mut plan = plan(&m);
    plan.premiere_fois = true;
    m.fermer(&plan);
    assert!(m.sys.bureau() && !f.exists());
    assert!(faux(&m).ecoule >= Duration::from_secs(30), "{:?}", faux(&m).ecoule);
    let mut s = Module::avec(m.clone(), Reglages::default());
    assert!(!s.r.confirme && s.plan().premiere_fois);
    s.tick(false);
    assert!(s.r.confirme && !s.plan().premiere_fois);

    let (m, f) = moteur("rester");
    let mut plan = self::plan(&m);
    plan.premiere_fois = true;
    let n = m.clone();
    faux(&m).pendant = Some(Box::new(move |_| if n.vue().limite == Some(20) { n.rester() }));
    m.fermer(&plan);
    assert!(!m.sys.bureau() && f.is_file() && m.vue().phase == Phase::Active && m.vue().limite.is_none());
}

#[test]
fn reglages_de_la_liste() {
    let mut r = Reglages { fermer: vec!["Suite*".into(), "Nuage?".into()], ..Default::default() };
    assert!(r.choisi("suite.outil") && r.choisi("nuage") && r.doux("nuage") && !r.doux("suite.outil"));
    // décochée d'une famille : elle seule est gardée ; recochée, elle revient dans la famille
    r.choisir("suite.outil", false);
    assert!(!r.choisi("suite.outil") && r.choisi("suite.autre"));
    r.choisir("suite.outil", true);
    assert_eq!((r.choisi("suite.outil"), r.garder.len(), r.fermer.len()), (true, 0, 2));
    r.choisir("nuage", false);
    r.choisir("chat", true);
    assert_eq!(r.fermer, ["Suite*", "chat"]);
    r.revenir("chat", true);
    assert!(r.revient("chat"));
    r.revenir("chat", false);
    assert!(!r.revient("chat"));
    assert!(!colle("*", "tout") && !colle("", ""), "un motif vide ne désigne rien");
    // un fichier partiel (posé à la main) garde les valeurs par défaut
    let r: Reglages = serde_json::from_str(r#"{"fermer": ["x"]}"#).unwrap();
    assert_eq!((r.raccourci.as_str(), r.confirme), (RACCOURCI, false));
    assert_eq!(panneau::octets(318 << 20), "318 Mo");
    assert_eq!(panneau::octets(GO * 5 + GO / 5), "5,2 Go");
}

/// Dans l'appli : `--scene nu` montre l'aperçu sans rien fermer, la scène pose ses réglages, aucune
/// autre ne l'arrête, et tout revient.
#[test]
fn scene_dans_l_appli() {
    let mut a = App::new(&contexte(), true);
    let (m, f) = moteur("appli");
    a.nu = Module::avec(m.clone(), Reglages { confirme: true, fermer: vec!["chat".into()], ..Default::default() });
    let nu = a.scenes.trouver("nu").unwrap();
    let avant = a.energie.plan_actif();
    let args = |s: &str| ["--scene", s].map(String::from);
    let ctx = egui::Context::default();
    assert_eq!(a.args(&args("nu")).0, 0);
    a.tick(&ctx);
    assert!(a.nu.montree() && !f.exists() && faux(&m).journal.is_empty(), "l'aperçu ne ferme rien");
    assert_eq!(a.scenes.active, None);
    // deuxième appel : l'aperçu se referme
    a.args(&args("nu"));
    assert!(a.nu.apercu.is_none() && !f.exists());

    a.args(&args("nu"));
    a.nu.lancer();
    attendre(&m, Phase::Active);
    a.tick(&ctx);
    assert!(!m.sys.bureau() && a.occupe(), "Copper attend");
    assert_eq!((a.scenes.active, a.energie.anti_veille_active()), (Some(nu), true));
    // une autre scène, puis sa fin : « Windows nu » continue avec ses réglages
    a.args(&args("film"));
    assert_eq!(a.scenes.active, a.scenes.trouver("film"));
    a.args(&args("film"));
    a.tick(&ctx);
    assert_eq!((a.scenes.active, a.nu.actif(), m.sys.bureau()), (Some(nu), true, false));
    // le retour d'absence n'arrête que la scène IA
    a.session(true);
    a.session(false);
    assert_eq!((a.scenes.active, a.nu.actif()), (Some(nu), true));

    a.args(&args("nu"));
    attendre(&m, Phase::Repos);
    a.tick(&ctx);
    assert_eq!((m.sys.bureau(), f.exists(), a.scenes.active, a.energie.anti_veille_active(), a.nu.montree()), (true, false, None, false, false));
    assert_eq!(a.energie.plan_actif(), avant);

    // Control quitté pendant la scène : le bureau revient d'abord
    a.nu.ouvrir_apercu();
    a.nu.lancer();
    attendre(&m, Phase::Active);
    a.tick(&ctx);
    a.quitter();
    assert!(m.sys.bureau() && !f.exists());
}

/// Images de la petite fenêtre dans chaque état, et de l'accueil : aucune fenêtre, données inventées.
/// `CENTRE_CAPTURES=<dossier>`.
#[test]
#[ignore = "écrit des images"]
fn images_sans_fenetre() {
    use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
    let sortie = PathBuf::from(std::env::var_os("CENTRE_CAPTURES").expect("CENTRE_CAPTURES : dossier"));
    let d = crate::essai::dossier("nu-images");
    for (theme, langue) in [("sombre", "fr"), ("clair", "fr"), ("sombre", "en")] {
        std::fs::write(d.join("centre.json"), format!(r#"{{"maj":{{"auto":false}},"apparence":{{"theme":"{theme}","fond":{{"source":{{"type":"uni"}}}}}}}}"#)).unwrap();
        std::fs::write(d.join("ecran.json"), r#"{"auto":{"actif":false},"manuel":{"retro":60,"lum":1.0,"teinte":"Neutre","zero_bleu":false}}"#).unwrap();
        for nom in ["apercu", "apercu-vide", "premiere", "active", "repliee", "fermeture", "retour", "echec", "reprise", "mini", "accueil", "reglages"] {
            let ctx = egui::Context::default();
            let mut a = App::new(&ctx, true);
            socle::i18n::init(&crate::LANGUES, langue);
            let r = Reglages {
                fermer: ["browser?", "chat", "game store", "overlay", "cloud drive"].map(String::from).to_vec(),
                relancer: vec!["cloud drive".into()],
                absent: "a".into(),
                present: "p".into(),
                ..Default::default()
            };
            let m = Moteur::new(Box::new(Faux::demo()), dossier("images").join("nu-etat.json"));
            a.nu = Module::avec(m.clone(), if nom == "apercu-vide" { Reglages::default() } else { r });
            if nom.starts_with("apercu") {
                a.nu.ouvrir_apercu();
            }
            faux(&m).libre = if nom.starts_with("apercu") { 21 * GO } else { 26 * GO + GO * 4 / 5 };
            let phase = match nom {
                "premiere" | "active" | "repliee" => Phase::Active,
                "fermeture" => Phase::Fermeture,
                "retour" => Phase::Retour,
                "echec" => Phase::Echec,
                "reprise" => Phase::Reprise,
                _ => Phase::Repos,
            };
            m.poser(|v| {
                *v = Vue { phase, etat: Etat { libre: 21 * GO, ..Default::default() }, avance: (3, 5), essai: 2, ..Default::default() };
                v.limite = (nom == "premiere").then_some(27);
                v.restes = if nom == "premiere" { vec!["Browser".into()] } else { vec![] };
            });
            a.nu.replie = nom == "repliee";
            a.visible = true;
            let grand = ["accueil", "reglages"].contains(&nom);
            if nom == "reglages" {
                a.r.onglet = crate::app::Onglet::Reglages;
                a.defiler = Some(1900.0);
                // SAFETY : ce test est lancé seul
                unsafe { std::env::set_var("CENTRE_SCENE", "nu") };
            }
            a.nu.tick(true);
            let z = crate::dessin::ZOOM;
            let pts = if grand { egui::vec2(crate::app::LARGEUR, crate::app::HAUTEUR) / z } else { a.mini_taille() };
            let (w, h) = ((pts.x * z) as usize, (pts.y * z) as usize);
            ctx.set_zoom_factor(z);
            let mut r = EguiSoftwareRender::new(ColorFieldOrder::Bgra);
            let mut buf = vec![0u32; w * h];
            for i in 0..12 {
                let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), pts)), time: Some(i as f64 * 0.1), focused: true, ..Default::default() };
                let out = ctx.run_ui(raw, |ui| if grand { a.frame(ui) } else { a.mini(ui) });
                let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
                if grand {
                    a.hab.composer(&ctx, &mut buf, w, h);
                } else {
                    let c = a.pal.popup;
                    buf.fill(u32::from_be_bytes([0, c.r(), c.g(), c.b()]));
                }
                r.render(&mut BufferMutRef::new(bytemuck::cast_slice_mut(&mut buf), w, h), &prims, &out.textures_delta, out.pixels_per_point);
                let mut t = out.textures_delta;
                t.clear();
            }
            let rgb: Vec<u8> = buf.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
            image::save_buffer(sortie.join(format!("nu-{nom}-{theme}-{langue}.png")), &rgb, w as u32, h as u32, image::ColorType::Rgb8).unwrap();
        }
    }
}

// --- vraies fenêtres, vrais processus ----------------------------------------------------------

mod factices {
    use super::*;
    use std::sync::atomic::AtomicIsize;
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const BARRE: &str = "ControlEssaiBarre";
    const BARRE_VERROU: &str = "ControlEssaiVerrou";
    const ROLE: &str = "nu::essais::factices::role";

    fn large(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    fn nom() -> String {
        crate::tray::cle(&std::env::current_exe().unwrap().display().to_string())
    }

    fn a_cote(f: &str) -> PathBuf {
        std::env::current_exe().unwrap().with_file_name(f)
    }

    static VERROU: AtomicIsize = AtomicIsize::new(0);

    unsafe extern "system" fn proc_(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        static ENREGISTRE: AtomicIsize = AtomicIsize::new(0);
        // SAFETY : messages de la fenêtre créée par `role`
        unsafe {
            match (msg, nom().as_str()) {
                (WM_CLOSE, "faux-nu-poli") => PostQuitMessage(0),
                // comme le vrai (vu le 23/12/2026) : plus de barre ni de verrou, mais il reste ouvert
                (0x5B4, "faux-nu-bureau") => {
                    DestroyWindow(h);
                    CloseHandle(VERROU.swap(0, Ordering::SeqCst) as HANDLE);
                    std::thread::sleep(Duration::from_secs(150));
                    std::process::exit(3);
                }
                // se range près de l'horloge
                (WM_CLOSE, "faux-nu-icone") => drop(ShowWindow(h, SW_HIDE)),
                // ferme sa fenêtre, puis met 8 s à enregistrer
                (WM_CLOSE, "faux-nu-lent") if ENREGISTRE.swap(1, Ordering::SeqCst) == 0 => {
                    ShowWindow(h, SW_HIDE);
                    SetTimer(h, 2, 8000, None);
                }
                (WM_TIMER, _) if wp == 2 => {
                    std::fs::write(a_cote("lent.txt"), b"ok").unwrap();
                    PostQuitMessage(0);
                }
                // « Enregistrer ? » : ne se ferme pas
                (WM_CLOSE, _) => drop(SetWindowTextW(h, large("Enregistrer ?").as_ptr())),
                // jamais oublié derrière un essai
                (WM_TIMER, _) => std::process::exit(3),
                _ => return DefWindowProcW(h, msg, wp, lp),
            }
            0
        }
    }

    /// Le programme factice lui-même : son nom dit ce qu'il fait.
    #[test]
    #[ignore = "lancé par programmes_factices"]
    fn role() {
        let nom = nom();
        if !nom.starts_with("faux-nu-") {
            return;
        }
        if nom == "faux-nu-bureau" {
            // les N premières ouvertures ne donnent rien
            let f = a_cote("echecs.txt");
            let n: u32 = std::fs::read_to_string(&f).ok().and_then(|t| t.parse().ok()).unwrap_or(0);
            if n > 0 {
                return std::fs::write(f, (n - 1).to_string()).unwrap();
            }
            // un autre tourne déjà : comme l'Explorateur, il n'ouvre qu'un dossier
            if win::factices(&nom).len() > 1 {
                return fenetre("ControlEssaiFenetre", "Home");
            }
            // SAFETY : verrou gardé jusqu'à la fermeture du bureau
            VERROU.store(unsafe { windows_sys::Win32::System::Threading::CreateMutexW(std::ptr::null(), 0, large(BARRE_VERROU).as_ptr()) } as isize, Ordering::SeqCst);
            // PC chargé : la barre met du temps à venir
            let s = std::fs::read_to_string(a_cote("lenteur.txt")).ok().and_then(|t| t.parse().ok()).unwrap_or(0);
            std::thread::sleep(Duration::from_secs(s));
            return fenetre(BARRE, &nom);
        }
        // Windows : relance le bureau s'il est arrêté, pas s'il est sorti proprement
        if nom == "faux-nu-garde" {
            let fin = Instant::now() + Duration::from_secs(120);
            while Instant::now() < fin {
                let Some(pid) = win::factices("faux-nu-bureau").first().copied() else {
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                };
                if win::fin_de(pid).is_some_and(|c| c > 1) {
                    std::thread::sleep(Duration::from_secs(2));
                    win::demarrer(&format!("\"{}\" {ROLE} --exact --ignored", a_cote("faux-nu-bureau.exe").display()), None).unwrap();
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
            return;
        }
        if nom == "faux-nu-fond" {
            return std::thread::sleep(Duration::from_secs(150));
        }
        fenetre("ControlEssaiFenetre", &nom);
    }

    fn fenetre(classe: &str, titre: &str) {
        // SAFETY : classe et fenêtre de ce processus, boucle de messages sur ce fil
        unsafe {
            let classe = large(classe);
            let wc = WNDCLASSW { lpfnWndProc: Some(proc_), lpszClassName: classe.as_ptr(), ..std::mem::zeroed() };
            RegisterClassW(&wc);
            let h = CreateWindowExW(0, classe.as_ptr(), large(titre).as_ptr(), WS_OVERLAPPEDWINDOW, 0, 0, 300, 200, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
            assert!(!h.is_null());
            ShowWindow(h, SW_SHOWNOACTIVATE);
            SetTimer(h, 1, 150_000, None);
            let mut m: MSG = std::mem::zeroed();
            while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
                DispatchMessageW(&m);
            }
        }
    }

    /// Dossier neuf avec ces programmes factices, et un moteur qui ne voit qu'eux.
    fn scene(nom: &str, noms: &[&str]) -> (PathBuf, Arc<Moteur>, impl Fn(&str) -> String) {
        assert!(!win::sur_l_ecran(), "à lancer sous fond.exe : jamais sur le vrai bureau");
        let d = dossier(nom);
        let e = d.clone();
        let commande = move |n: &str| format!("\"{}\" {ROLE} --exact --ignored", e.join(format!("faux-nu-{n}.exe")).display());
        for n in noms {
            std::fs::copy(std::env::current_exe().unwrap(), d.join(format!("faux-nu-{n}.exe"))).unwrap();
        }
        let m = Moteur::new(Box::new(win::Win::pour(BARRE, &commande("bureau"), "faux-nu-").unwrap()), d.join("nu-etat.json"));
        for n in noms {
            m.sys.lancer(&commande(n)).unwrap();
        }
        (d, m, commande)
    }

    fn menage(d: PathBuf, m: &Moteur) {
        for _ in 0..3 {
            for p in m.sys.programmes() {
                m.sys.arreter(&p);
            }
        }
        assert!(m.jusqua(Duration::from_secs(5), |_| m.sys.programmes().is_empty()), "{:?}", m.sys.programmes());
        std::thread::sleep(Duration::from_millis(300));
        let _ = std::fs::remove_dir_all(d);
    }

    /// Le défaut du 23/12/2026 : l'ancien Explorateur reste ouvert sans barre, et en lancer un autre
    /// n'ouvre qu'un dossier. Il faut arrêter l'ancien ; Windows relance alors le bureau.
    #[test]
    #[ignore = "ouvre des fenêtres factices : sous fond.exe seulement"]
    fn ancien_bureau_reste_ouvert() {
        let (d, m, _) = scene("fantome", &["bureau", "garde"]);
        assert!(m.jusqua(Duration::from_secs(20), |_| m.sys.bureau()));
        m.fermer(&Plan { bureau: true, ..Default::default() });
        assert!(!m.sys.bureau() && win::factices("faux-nu-bureau").len() == 1, "fermé, mais toujours là");
        let t = Instant::now();
        let la = m.retablir();
        println!("retour : {la} en {:?}, phase {:?}, bureaux {:?}, fenêtres {:?}", t.elapsed(), m.vue().phase, win::factices("faux-nu-bureau"), m.sys.fenetres());
        let (seul, dossiers) = (win::factices("faux-nu-bureau").len(), m.sys.fenetres().iter().filter(|f| f.titre == "Home").count());
        menage(d, &m);
        assert!(la && seul == 1 && dossiers == 0);
    }

    /// PC chargé : le bureau relancé met 20 s à montrer sa barre. Il n'est ni arrêté ni doublé.
    #[test]
    #[ignore = "ouvre des fenêtres factices : sous fond.exe seulement"]
    fn bureau_lent() {
        let (d, m, _) = scene("lent", &["bureau", "garde"]);
        assert!(m.jusqua(Duration::from_secs(20), |_| m.sys.bureau()));
        m.fermer(&Plan { bureau: true, ..Default::default() });
        std::fs::write(d.join("lenteur.txt"), "20").unwrap();
        let t = Instant::now();
        let la = m.retablir();
        println!("retour lent : {la} en {:?}, essai {}, bureaux {:?}", t.elapsed(), m.vue().essai, win::factices("faux-nu-bureau"));
        let (seul, dossiers) = (win::factices("faux-nu-bureau").len(), m.sys.fenetres().iter().filter(|f| f.titre == "Home").count());
        menage(d, &m);
        assert!(la && seul == 1 && dossiers == 0 && t.elapsed() > Duration::from_secs(20));
    }

    /// Ancien Explorateur inconnu (fermé par un autre outil), et des dossiers ouverts depuis : au
    /// deuxième essai, tout est arrêté, et le bureau revient.
    #[test]
    #[ignore = "ouvre des fenêtres factices : sous fond.exe seulement"]
    fn ancien_inconnu_et_dossiers() {
        let (d, m, commande) = scene("inconnu", &["bureau"]);
        assert!(m.jusqua(Duration::from_secs(20), |_| m.sys.bureau()));
        m.sys.fermer_bureau();
        assert!(m.jusqua(Duration::from_secs(5), |_| !m.sys.bureau()));
        m.sys.lancer(&commande("bureau")).unwrap();
        assert!(m.jusqua(Duration::from_secs(20), |_| m.sys.fenetres().iter().any(|f| f.titre == "Home")), "un dossier, pas le bureau");
        ecrire_etat(&m.fichier, &Etat { depuis: m.sys.heure(), ..Default::default() }).unwrap();
        let t = Instant::now();
        let la = m.retablir();
        println!("ancien inconnu : {la} en {:?}, bureaux {:?}", t.elapsed(), win::factices("faux-nu-bureau"));
        let seul = win::factices("faux-nu-bureau").len();
        menage(d, &m);
        assert!(la && seul == 1);
    }

    /// Control lancé en administrateur : ce qu'il relance ne l'est pas. Un programme ordinaire de la
    /// session compte alors comme le lanceur ; ici, pour un programme factice sans fenêtre.
    #[test]
    #[ignore = "lance un programme factice : sous fond.exe seulement"]
    fn relance_sans_droits_administrateur() {
        assert!(!win::sur_l_ecran(), "à lancer sous fond.exe");
        let d = dossier("droits");
        let exe = d.join("faux-nu-fond.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        let (pid, parent, eleve) = win::essai_mandataire(&format!("\"{}\" {ROLE} --exact --ignored", exe.display()));
        println!("lancé {pid} par {parent}, administrateur : {eleve:?}");
        assert_eq!(eleve, Some(false));
        let m = Moteur::new(Box::new(win::Win::pour(BARRE, "faux-nu-bureau", "faux-nu-fond").unwrap()), d.join("x.json"));
        let v = m.sys.programmes();
        assert_eq!(v.iter().map(|p| p.pids.clone()).collect::<Vec<_>>(), [[pid]], "dans notre session, à notre nom");
        assert!(m.sys.arreter(&v[0]));
        std::thread::sleep(Duration::from_millis(300));
        let _ = std::fs::remove_dir_all(d);
    }

    /// De bout en bout avec de vrais processus : fermeture polie, fenêtre qui refuse, icône arrêtée,
    /// enregistrement attendu, bureau fermé, puis rouvert au deuxième essai.
    /// `fond.exe <essais>.exe programmes_factices --ignored`
    #[test]
    #[ignore = "ouvre des fenêtres factices : sous fond.exe seulement"]
    fn programmes_factices() {
        assert!(!win::sur_l_ecran(), "à lancer sous fond.exe : jamais sur le vrai bureau");
        let d = dossier("factices");
        let exe = std::env::current_exe().unwrap();
        let commande = |n: &str| format!("\"{}\" {ROLE} --exact --ignored", d.join(format!("faux-nu-{n}.exe")).display());
        let noms = ["poli", "tetu", "icone", "fond", "lent", "bureau"];
        for n in noms {
            std::fs::copy(&exe, d.join(format!("faux-nu-{n}.exe"))).unwrap();
        }
        let f = d.join("nu-etat.json");
        let m = Moteur::new(Box::new(win::Win::pour(BARRE, &commande("bureau"), "faux-nu-").unwrap()), f.clone());
        for n in noms {
            m.sys.lancer(&commande(n)).unwrap();
        }
        let la = |m: &Moteur| {
            let mut v: Vec<String> = m.sys.programmes().iter().map(|p| p.cle.trim_start_matches("faux-nu-").to_string()).collect();
            v.sort();
            v
        };
        assert!(m.jusqua(Duration::from_secs(20), |_| m.sys.bureau() && m.sys.fenetres().len() == 5), "{:?} {:?} barre {}\n{}", la(&m), m.sys.fenetres(), m.sys.bureau(), win::inventaire());
        assert_eq!(la(&m), ["bureau", "fond", "icone", "lent", "poli", "tetu"]);
        let v = m.sys.programmes();
        assert!(v.iter().all(|p| p.memoire > 100 << 10 && p.fenetre == !p.cle.ends_with("fond") && p.exe.contains("faux-nu-")), "{v:#?}");
        assert!(m.sys.memoire_bureau() > 0 || m.sys.bureau());

        // `role` en argument : la relance de l'essai passe par la même commande
        let plan = Plan { programmes: v.into_iter().filter(|p| !p.cle.ends_with("bureau")).map(|p| (p.clone(), false, p.cle.ends_with("fond"))).collect(), bureau: true, ..Default::default() };
        let t = Instant::now();
        m.fermer(&plan);
        println!("fermeture : {:?}", t.elapsed());
        assert_eq!((m.vue().phase, m.vue().restes.as_slice()), (Phase::Active, &["faux-nu-tetu".to_string()][..]));
        assert_eq!(la(&m), ["bureau", "tetu"], "le bureau fermé reste ouvert sans barre");
        let ancien = lire_etat(&f).unwrap().ancien.expect("noté");
        assert_eq!(win::factices("faux-nu-bureau"), [ancien.pid]);
        assert!(d.join("lent.txt").is_file(), "arrêté pendant qu'il enregistrait");
        assert!(!m.sys.bureau() && f.is_file());
        assert_eq!(m.sys.fenetres().iter().map(|f| f.titre.as_str()).collect::<Vec<_>>(), ["Enregistrer ?"]);

        // la première ouverture ne donne rien
        std::fs::write(d.join("echecs.txt"), "1").unwrap();
        let t = Instant::now();
        assert!(m.retablir());
        println!("retour au deuxième essai : {:?}", t.elapsed());
        assert!(t.elapsed() >= ATTENTE_RETOUR && m.sys.bureau() && !f.exists());
        // l'ancien est arrêté, un seul bureau tourne, aucun dossier ouvert à la place
        let v = win::factices("faux-nu-bureau");
        assert!(v.len() == 1 && v[0] != ancien.pid && !m.sys.fenetres().iter().any(|f| f.titre == "Home"), "{v:?}");

        // ménage : seulement nos copies
        m.sys.fermer_bureau();
        for p in m.sys.programmes() {
            m.sys.arreter(&p);
        }
        assert!(m.jusqua(Duration::from_secs(5), |_| la(&m).is_empty()), "{:?}", la(&m));
        std::thread::sleep(Duration::from_millis(300));
        let _ = std::fs::remove_dir_all(d);
    }
}
