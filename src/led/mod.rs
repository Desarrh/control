//! LED : tout l'éclairage RGB du PC, par OpenRGB (serveur SDK) et l'éclairage dynamique de
//! Windows. Le Centre calcule un état voulu (couleur, mode, éteint) à partir de l'état normal,
//! du niveau de l'écran, de la scène, du jeu au premier plan et du raccourci ; le fil `fil`
//! l'envoie à OpenRGB et le renvoie après chaque reconnexion.

pub mod fil;
pub mod lampes;
pub mod sdk;
pub mod waterforce;

use fil::{Etat, Voulu};
use sdk::Demande;
use serde::{Deserialize, Serialize};
use socle::theme::Palette as Colors;
use socle::tr;
use std::time::{Duration, Instant};

/// Étapes d'un fondu des LED (OpenRGB, pompe, lampes) : peu, le SMBus est lent.
const PAS_FONDU: u32 = 16;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Effet {
    Eteint,
    Couleur([u8; 3]),
    /// mode matériel, par nom (`Rainbow Wave`…)
    Mode(String),
}

impl Effet {
    /// « off », « #RRGGBB », « mode:<nom> » (CLI, scènes, fiches). Vide : `None`.
    pub fn lire(s: &str) -> Result<Option<Effet>, String> {
        let s = s.trim();
        Ok(Some(match s.to_lowercase().as_str() {
            "" => return Ok(None),
            "off" | "eteint" | "éteint" => Effet::Eteint,
            x if x.starts_with("mode:") && s.len() > 5 => Effet::Mode(s[5..].trim().to_string()),
            x if x.len() == 7 && x.starts_with('#') => match u32::from_str_radix(&x[1..], 16) {
                Ok(v) if x[1..].chars().all(|c| c.is_ascii_hexdigit()) => Effet::Couleur([(v >> 16) as u8, (v >> 8) as u8, v as u8]),
                _ => return Err(tr!("Couleur invalide : {s} (ex. #FF8000)", s = s)),
            },
            _ => return Err(tr!("Effet de LED invalide : « {s} » (off, #RRGGBB ou mode:<nom>)", s = s)),
        }))
    }

    pub fn texte(&self) -> String {
        match self {
            Effet::Eteint => "off".into(),
            Effet::Couleur([r, g, b]) => format!("#{r:02X}{g:02X}{b:02X}"),
            Effet::Mode(m) => format!("mode:{m}"),
        }
    }

    fn nom(&self) -> String {
        match self {
            Effet::Eteint => tr!("éteintes").into(),
            Effet::Couleur(_) => self.texte(),
            Effet::Mode(m) => tr!("mode {m}", m = m),
        }
    }

    fn demande(&self, couleur: [u8; 3]) -> Demande {
        match self {
            Effet::Eteint => Demande::Eteint,
            Effet::Couleur(c) => Demande::Couleur(*c),
            Effet::Mode(m) => Demande::Mode(m.clone(), couleur),
        }
    }
}

/// Ce que devient l'éclairage à un niveau de l'écran.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AvecEcran {
    Normal,
    Tamise,
    Eteint,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reglages {
    /// état normal ; `None` : laisser OpenRGB (le Centre ne touche à rien)
    pub normal: Option<Effet>,
    /// dernière couleur choisie (aussi pour les modes qui prennent une couleur)
    pub couleur: [u8; 3],
    /// par appareil (clé `nom|emplacement`)
    pub appareils: Vec<(String, Effet)>,
    /// par niveau de l'écran (nom) ; un niveau absent = normal
    pub ecran: Vec<(String, AvecEcran)>,
    pub tamise: [u8; 3],
    pub port: u16,
    /// tâche planifiée qui lance le serveur OpenRGB en administrateur
    pub tache: String,
    /// éclairage dynamique de Windows (LampArray)
    pub windows: bool,
    /// nombre de LED des zones redimensionnables (en-têtes ARGB) : (appareil, zone, taille)
    pub tailles: Vec<(String, String, u32)>,
    /// pompe AORUS WATERFORCE X (pilote maison) ; ses ventilateurs suivent sa couleur
    pub pompe: bool,
}

impl Default for Reglages {
    fn default() -> Self {
        let e = |n: &str, a| (n.to_string(), a);
        Reglages { normal: None, couleur: [0, 120, 255], appareils: vec![], ecran: vec![e("Jour", AvecEcran::Normal), e("Soir", AvecEcran::Tamise), e("Nuit", AvecEcran::Eteint), e("Grotte", AvecEcran::Eteint)], tamise: [60, 0, 0], port: 6742, tache: "Centre OpenRGB".into(), windows: true, tailles: vec![], pompe: true }
    }
}

pub struct Module {
    pub r: Reglages,
    sale: bool,
    /// raccourci, CLI, urgence : `Some(false)` éteint jusqu'à ce que l'utilisateur rallume
    /// (rien d'automatique ne les rallume) ; `Some(true)` état normal jusqu'au prochain niveau
    /// de l'écran.
    pub force: Option<bool>,
    pub scene: Option<Effet>,
    pub jeu: Option<Effet>,
    /// l'utilisateur est absent : LED tamisées (jamais rallumées si l'écran les veut éteintes)
    pub absent: bool,
    niveau: Option<String>,
    /// état à atteindre, et ce qui a été envoyé (pendant un fondu : l'étape en cours)
    cible: Option<Voulu>,
    envoye: Option<Voulu>,
    /// fondu en cours : (départ, début)
    anim: Option<(Voulu, Instant)>,
    /// durée des fondus (réglage de l'onglet Écran)
    pub fondu: Duration,
    /// prochain envoi sans fondu (urgence)
    instant: bool,
    /// dernier état noté au journal
    note: String,
    lien: Option<fil::Lien>,
}

fn reveil() {
    crate::tray::send(crate::tray::Event::Led);
}

impl Module {
    pub fn new(test: bool) -> Self {
        let r: Reglages = crate::stockage::charger("led");
        // règle n° 0 : en essai, jamais le vrai serveur (seulement un faux, par `CENTRE_OPENRGB`)
        let port = if test { std::env::var("CENTRE_OPENRGB").ok().and_then(|p| p.parse().ok()) } else { Some(r.port) };
        let lien = port.map(|port| fil::Lien::demarrer(fil::Options { port, tache: (!test).then(|| r.tache.clone()), lampes: r.windows && !test, pompe: r.pompe && !test, signal: reveil }));
        Module::avec(r, lien)
    }

    fn avec(r: Reglages, lien: Option<fil::Lien>) -> Self {
        Module { r, sale: false, force: None, scene: None, jeu: None, absent: false, niveau: None, cible: None, envoye: None, anim: None, fondu: Duration::from_secs(2), instant: false, note: String::new(), lien }
    }

    fn avec_ecran(&self) -> AvecEcran {
        self.niveau.as_ref().and_then(|n| self.r.ecran.iter().find(|(m, _)| m == n)).map_or(AvecEcran::Normal, |(_, a)| *a)
    }

    /// L'effet sur tout, et d'où il vient.
    pub fn effectif(&self) -> (Option<Effet>, String) {
        if self.force == Some(false) {
            return (Some(Effet::Eteint), tr!("éteintes à la main").into());
        }
        if let Some(e) = &self.jeu {
            return (Some(e.clone()), tr!("jeu au premier plan").into());
        }
        if let Some(e) = &self.scene {
            return (Some(e.clone()), tr!("scène").into());
        }
        if self.force == Some(true) {
            return (self.r.normal.clone(), tr!("rallumées à la main").into());
        }
        let n = self.niveau.as_deref().map(crate::ecran::panneau::nom_niveau).unwrap_or_default();
        if self.absent && self.avec_ecran() != AvecEcran::Eteint {
            return (Some(Effet::Couleur(self.r.tamise)), tr!("absent").into());
        }
        match self.avec_ecran() {
            AvecEcran::Normal => (self.r.normal.clone(), tr!("normal").into()),
            AvecEcran::Tamise => (Some(Effet::Couleur(self.r.tamise)), tr!("écran : {n}", n = n)),
            AvecEcran::Eteint => (Some(Effet::Eteint), tr!("écran : {n}", n = n)),
        }
    }

    pub fn voulu(&self) -> Voulu {
        let (e, _) = self.effectif();
        // réglages par appareil : seulement dans l'état normal
        let appareils = if e == self.r.normal { self.r.appareils.iter().map(|(k, e)| (k.clone(), e.demande(self.r.couleur))).collect() } else { vec![] };
        Voulu { tout: e.map(|e| e.demande(self.r.couleur)), appareils, secours: self.r.couleur, tailles: self.r.tailles.clone(), sombre: 0 }
    }

    pub fn allumees(&self) -> bool {
        self.effectif().0 != Some(Effet::Eteint)
    }

    /// Aucun niveau d'écran connu depuis le démarrage.
    pub fn sans_niveau(&self) -> bool {
        self.niveau.is_none()
    }

    /// Niveau de fond de l'écran (nom, s'il tombe juste sur un niveau), puis envoi si l'état
    /// change : en fondu, une étape à la fois. Renvoie le prochain réveil pendant un fondu.
    pub fn tick(&mut self, niveau: Option<&str>) -> Option<Duration> {
        if let Some(n) = niveau.filter(|n| self.niveau.as_deref() != Some(*n)) {
            // un nouveau niveau reprend la main sur « rallumées à la main » ; jamais sur
            // « éteintes à la main » (rien d'automatique ne rallume les LED)
            if self.niveau.is_some() && self.force == Some(true) {
                self.force = None;
            }
            self.niveau = Some(n.to_string());
        }
        let (e, pourquoi) = self.effectif();
        let note = format!("{} · {pourquoi}", e.map_or_else(|| tr!("laissées à OpenRGB").to_string(), |e| e.nom()));
        if note != self.note {
            crate::journal::noter("LED", &note);
            self.note = note;
        }
        let v = self.voulu();
        if self.cible.as_ref() != Some(&v) {
            let instant = std::mem::take(&mut self.instant) || self.fondu.is_zero();
            self.anim = self.envoye.clone().filter(|de| !instant && de.tout.is_some() && v.tout.is_some()).map(|de| (de, Instant::now()));
            self.cible = Some(v.clone());
        }
        self.instant = false;
        let (etape, reveil) = match &self.anim {
            Some((de, t0)) if t0.elapsed() < self.fondu => {
                // au plus PAS_FONDU étapes, quel que soit le rythme des réveils
                let t = (t0.elapsed().as_secs_f32() / self.fondu.as_secs_f32() * PAS_FONDU as f32).floor() / PAS_FONDU as f32;
                (entre(de, &v, t), Some((self.fondu / PAS_FONDU).max(Duration::from_millis(60))))
            }
            _ => {
                self.anim = None;
                (v, None)
            }
        };
        if self.envoye.as_ref() != Some(&etape) {
            if let Some(l) = &self.lien {
                l.envoyer(etape.clone());
            }
            self.envoye = Some(etape);
        }
        self.flush();
        reveil
    }

    /// Tout renvoyer (sortie de veille, démarrage) : le matériel ou un autre logiciel a pu
    /// changer les couleurs sans qu'OpenRGB le sache.
    pub fn renvoyer(&self) {
        if let Some(l) = &self.lien {
            l.relire();
        }
    }

    pub fn flush(&mut self) {
        if std::mem::take(&mut self.sale)
            && let Err(e) = crate::stockage::sauver("led", &self.r) {
                crate::avis::erreur(e);
            }
    }

    pub fn etat(&self) -> Etat {
        // capture de séquence (feature `capture`) : des appareils inventés, jamais de serveur
        #[cfg(feature = "capture")]
        if self.lien.is_none() && crate::capture::active() {
            let v = |nom: &str, genre| fil::Vue { cle: nom.into(), nom: nom.into(), genre, zones: vec![], modes: vec![], actif: String::new() };
            return Etat { connecte: true, message: String::new(), appareils: vec![v("Board", 0), v("Memory A", 1), v("Memory B", 1), v("Graphics", 2), v("Strip", 4)] };
        }
        self.lien.as_ref().and_then(|l| l.etat.lock().ok().map(|e| e.clone())).unwrap_or_else(|| Etat { message: tr!("OpenRGB non utilisé en mode test").into(), ..Default::default() })
    }

    pub fn basculer(&mut self) -> String {
        self.force = Some(!self.allumees());
        if self.allumees() { tr!("LED allumées").into() } else { tr!("LED éteintes").into() }
    }

    fn normal(&mut self, e: Option<Effet>) {
        if let Some(Effet::Couleur(c)) = e {
            self.r.couleur = c;
        }
        self.r.normal = e;
        self.force = Some(true);
        self.sale = true;
    }

    /// Une couleur sur tout (barre de teinte de l'accueil), comme « Cette couleur partout ».
    pub fn couleur_partout(&mut self, c: [u8; 3]) -> String {
        self.normal(Some(Effet::Couleur(c)));
        tr!("LED : {e}", e = Effet::Couleur(c).texte())
    }

    /// Ctrl+Alt+Pause : l'état normal, tout de suite, quoi qu'en disent l'écran, la scène ou le jeu.
    pub fn urgence(&mut self) {
        self.scene = None;
        self.jeu = None;
        self.instant = true;
        self.force = Some(true);
        // l'écran revient lui aussi : ce changement de niveau ne doit pas annuler l'urgence
        self.niveau = None;
    }

    /// Une scène ou un jeu à fiche LED commence : il prend la main sur le raccourci.
    pub fn effet_scene(&mut self, e: Option<Effet>) {
        if e.is_some() {
            self.force = None;
        }
        self.scene = e;
    }

    /// Le jeu au premier plan (sa fiche) : automatique, il ne rallume pas des LED éteintes à
    /// la main.
    pub fn effet_jeu(&mut self, e: Option<Effet>) {
        self.jeu = e;
    }

    /// Fin du Centre : les LED restent comme elles sont (un redémarrage du Centre, une mise à
    /// jour, ne doit pas les rallumer en pleine nuit) ; un fondu en cours finit d'un coup.
    pub fn quitter(&mut self) {
        self.flush();
        let v = self.cible.clone();
        if let Some(l) = self.lien.as_mut() {
            if let Some(v) = v {
                l.envoyer(v);
            }
            l.arreter();
        }
    }

    /// `--led off|on|#RRGGBB|mode:<nom>`
    pub fn cli(&mut self, args: &[String]) -> Option<Result<String, String>> {
        if args.first().map(String::as_str) != Some("--led") {
            return None;
        }
        let a = args.get(1).map(String::as_str).unwrap_or("");
        Some(match a {
            "on" | "allumer" => {
                self.force = Some(true);
                Ok(tr!("LED allumées").into())
            }
            _ => match Effet::lire(a) {
                Ok(Some(Effet::Eteint)) => {
                    self.force = Some(false);
                    Ok(tr!("LED éteintes").into())
                }
                Ok(Some(e)) => {
                    let t = tr!("LED : {e}", e = e.nom());
                    self.normal(Some(e));
                    Ok(t)
                }
                Ok(None) => Err(tr!("Il manque l'effet : --led off|on|#RRGGBB|mode:<nom>").into()),
                Err(e) => Err(e),
            },
        })
    }

    /// Modes proposés par au moins un appareil (sans Direct ni Off, qui ont leurs boutons).
    pub fn modes(&self) -> Vec<(String, usize)> {
        let mut v: Vec<(String, usize)> = vec![];
        for a in self.etat().appareils {
            for m in a.modes.iter().filter(|m| !["direct", "off"].contains(&m.to_lowercase().as_str())) {
                match v.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(m)) {
                    Some(x) => x.1 += 1,
                    None => v.push((m.clone(), 1)),
                }
            }
        }
        v
    }

    pub fn commandes(&self) -> Vec<(String, String)> {
        let mut v = vec![("led.basculer".to_string(), tr!("LED : allumer ou éteindre").to_string()), ("led.laisser".into(), tr!("LED : laisser OpenRGB").into()), ("led.couleur".into(), tr!("LED : dernière couleur ({c})", c = Effet::Couleur(self.r.couleur).texte()))];
        v.extend(self.modes().into_iter().map(|(m, _)| (format!("led.mode.{m}"), tr!("LED : mode {m}", m = m))));
        v
    }

    pub fn commande_id(&mut self, id: &str) -> Option<String> {
        let id = id.strip_prefix("led.")?;
        Some(match id {
            "basculer" => self.basculer(),
            "laisser" => {
                self.normal(None);
                tr!("LED : laissées à OpenRGB").into()
            }
            "couleur" => {
                self.normal(Some(Effet::Couleur(self.r.couleur)));
                tr!("LED : {e}", e = Effet::Couleur(self.r.couleur).texte())
            }
            m => {
                let e = Effet::Mode(m.strip_prefix("mode.")?.to_string());
                let t = tr!("LED : {e}", e = e.nom());
                self.normal(Some(e));
                t
            }
        })
    }

    pub fn resume(&self) -> String {
        let (e, pourquoi) = self.effectif();
        let n = self.etat().appareils.len();
        match e {
            None => tr!("{n} appareils, laissés à OpenRGB", n = n),
            Some(e) => tr!("{n} appareils, {e} ({p})", n = n, e = e.nom(), p = pourquoi),
        }
    }

    /// « Mémoire ×4 · Carte graphique · Carte mère » : les appareils trouvés, par genre.
    pub fn noms_appareils(&self) -> String {
        let etat = self.etat();
        let mut v: Vec<(&str, usize)> = vec![];
        for a in &etat.appareils {
            let g = genre(a.genre);
            match v.iter_mut().find(|(n, _)| *n == g) {
                Some(x) => x.1 += 1,
                None => v.push((g, 1)),
            }
        }
        if v.is_empty() {
            return etat.message;
        }
        v.iter().map(|(g, n)| if *n > 1 { format!("{g} ×{n}") } else { g.to_string() }).collect::<Vec<_>>().join(" · ")
    }

    // --- onglet -----------------------------------------------------------------------------

    pub fn ui(&mut self, ui: &mut egui::Ui, pal: &Colors, niveaux: &[String]) {
        let etat = self.etat();
        let mut sale = false;
        let mut normal = None;
        let muet = |t: String| egui::RichText::new(t).size(12.5).color(pal.muted);
        crate::dessin::section(ui, |_| ());
        socle::ui::section_header(ui, pal, tr!("TOUT"));
        ui.horizontal(|ui| {
            let n = etat.appareils.len();
            let t = if etat.connecte || n > 0 { tr!("{n} appareils trouvés", n = n) } else { etat.message.clone() };
            ui.label(egui::RichText::new(t).color(if etat.connecte { pal.live } else { pal.muted }));
            if socle::icons::button(ui, socle::icons::Icon::Refresh, 24.0, socle::icons::Look::tool(pal), tr!("Demander de nouveau la liste à OpenRGB et à Windows")).clicked()
                && let Some(l) = &self.lien {
                    l.relire();
                }
        });
        let (e, pourquoi) = self.effectif();
        ui.label(muet(match &e {
            None => tr!("Laissées à OpenRGB").into(),
            Some(e) => format!("{} ({pourquoi})", e.nom()),
        }));
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            sale |= choisir(ui, pal, "tout", &mut self.r.couleur);
            if ui.button(tr!("Cette couleur partout")).clicked() {
                normal = Some(Some(Effet::Couleur(self.r.couleur)));
            }
            let allume = self.allumees();
            if ui.add(egui::Button::selectable(!allume, if allume { tr!("Tout éteindre") } else { tr!("Rallumer") })).on_hover_text(tr!("Ctrl+Alt+L : éteintes jusqu'à ce que vous les rallumiez")).clicked() {
                self.force = Some(!allume);
            }
            if ui.add(egui::Button::selectable(self.r.normal.is_none(), tr!("Laisser OpenRGB"))).on_hover_text(tr!("Control ne touche plus aux LED (sauf écran, scènes et jeux) et rend leur état d'avant")).clicked() {
                normal = Some(None);
            }
        });
        let modes = self.modes();
        if !modes.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(muet(tr!("Modes :").into()));
                for (m, n) in &modes {
                    let actif = self.r.normal == Some(Effet::Mode(m.clone()));
                    if ui.add(egui::Button::selectable(actif, m.as_str())).on_hover_text(tr!("Proposé par {n} appareils ; les autres prennent la couleur choisie", n = *n)).clicked() {
                        normal = Some(Some(Effet::Mode(m.clone())));
                    }
                }
            });
        }
        crate::dessin::section(ui, |_| ());
        socle::ui::section_header(ui, pal, tr!("APPAREILS"));
        for a in &etat.appareils {
            let i = self.r.appareils.iter().position(|(k, _)| *k == a.cle);
            let titre = format!("{} — {}", a.nom, genre(a.genre));
            egui::CollapsingHeader::new(egui::RichText::new(titre).size(13.5)).id_salt(("led", &a.cle)).show(ui, |ui| {
                if !a.zones.is_empty() {
                    let z: Vec<String> = a.zones.iter().map(|z| tr!("{z} ({n} LED)", z = z.nom, n = z.leds)).collect();
                    ui.label(muet(tr!("Zones : {z}", z = z.join(", "))));
                }
                // en-têtes ARGB : OpenRGB ne sait pas ce qui est branché, il faut lui dire combien de LED
                for z in a.zones.iter().filter(|z| z.min < z.max) {
                    let i = self.r.tailles.iter().position(|(k, n, _)| *k == a.cle && *n == z.nom);
                    let mut n = i.map_or(z.leds, |i| self.r.tailles[i].2);
                    ui.horizontal(|ui| {
                        ui.label(tr!("{z} : nombre de LED", z = z.nom));
                        if ui.add(egui::DragValue::new(&mut n).range(z.min..=z.max)).changed() {
                            match i {
                                Some(i) => self.r.tailles[i].2 = n,
                                None => self.r.tailles.push((a.cle.clone(), z.nom.clone(), n)),
                            }
                            sale = true;
                        }
                        if n == 0 {
                            ui.label(muet(tr!("8, 16, 32…").into())).on_hover_text(tr!("Rien n'est branché ? Essayez 8, 16, 32…"));
                        }
                    });
                }
                if !a.actif.is_empty() {
                    ui.label(muet(tr!("Mode actuel : {m}", m = a.actif)));
                }
                ui.horizontal_wrapped(|ui| {
                    let actuel = i.map(|i| self.r.appareils[i].1.clone());
                    let mut choix: Option<Option<Effet>> = None;
                    egui::ComboBox::from_id_salt(("led-choix", &a.cle)).width(200.0).selected_text(actuel.as_ref().map_or_else(|| tr!("Comme tout").to_string(), |e| e.nom())).show_ui(ui, |ui| {
                        if ui.selectable_label(actuel.is_none(), tr!("Comme tout")).clicked() {
                            choix = Some(None);
                        }
                        if ui.selectable_label(matches!(actuel, Some(Effet::Couleur(_))), tr!("Couleur")).clicked() {
                            choix = Some(Some(Effet::Couleur(self.r.couleur)));
                        }
                        if ui.selectable_label(actuel == Some(Effet::Eteint), tr!("Éteint")).clicked() {
                            choix = Some(Some(Effet::Eteint));
                        }
                        for m in a.modes.iter().filter(|m| !["direct", "off"].contains(&m.to_lowercase().as_str())) {
                            if ui.selectable_label(actuel == Some(Effet::Mode(m.clone())), m).clicked() {
                                choix = Some(Some(Effet::Mode(m.clone())));
                            }
                        }
                    });
                    if let Some(Effet::Couleur(mut c)) = actuel
                        && choisir(ui, pal, &a.cle, &mut c) {
                            choix = Some(Some(Effet::Couleur(c)));
                        }
                    if let Some(c) = choix {
                        self.r.appareils.retain(|(k, _)| *k != a.cle);
                        if let Some(e) = c {
                            self.r.appareils.push((a.cle.clone(), e));
                        }
                        sale = true;
                    }
                });
            });
        }
        crate::dessin::section(ui, |_| ());
        socle::ui::section_header(ui, pal, tr!("AVEC L'ÉCRAN"));
        egui::Grid::new("led-ecran").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
            for n in niveaux {
                ui.label(crate::ecran::panneau::nom_niveau(n));
                let i = self.r.ecran.iter().position(|(m, _)| m == n);
                let mut k = i.map_or(0, |i| self.r.ecran[i].1 as usize);
                if socle::ui::segmented(ui, pal, &mut k, &[(None, tr!("Normal")), (None, tr!("Rouge tamisé")), (None, tr!("Éteint"))]) {
                    let a = [AvecEcran::Normal, AvecEcran::Tamise, AvecEcran::Eteint][k];
                    match i {
                        Some(i) => self.r.ecran[i].1 = a,
                        None => self.r.ecran.push((n.clone(), a)),
                    }
                    sale = true;
                }
                ui.end_row();
            }
            ui.label(tr!("Rouge tamisé"));
            ui.horizontal(|ui| sale |= choisir(ui, pal, "tamise", &mut self.r.tamise));
            ui.end_row();
        });
        crate::dessin::section(ui, |_| ());
        socle::ui::section_header(ui, pal, tr!("MOTEUR"));
        if ui.checkbox(&mut self.r.windows, tr!("Éclairage dynamique de Windows")).on_hover_text(tr!("Claviers et souris qu'OpenRGB ne voit pas. Windows ne donne la main qu'à l'appli au premier plan, ou à celle choisie dans Paramètres > Personnalisation > Éclairage dynamique. Pris en compte au prochain lancement.")).changed() {
            sale = true;
        }
        if ui.checkbox(&mut self.r.pompe, tr!("AORUS WATERFORCE X")).on_hover_text(tr!("Watercooling, pilote de Control ; ses ventilateurs suivent la pompe. Couleur seulement, comme GIGABYTE Control Center. Fermez GIGABYTE Control Center : les deux se disputeraient la pompe. Pris en compte au prochain lancement.")).changed() {
            sale = true;
        }
        ui.label(muet(tr!("OpenRGB 127.0.0.1:{p} · tâche « {t} »", p = self.r.port, t = self.r.tache)));
        if let Some(n) = normal {
            self.normal(n);
        }
        if sale {
            self.sale = true;
        }
    }
}

/// Sélecteur de couleur du socle (pastille et pipette) pour une couleur des LED.
fn choisir(ui: &mut egui::Ui, pal: &Colors, cle: &str, c: &mut [u8; 3]) -> bool {
    let mut x = u32::from_be_bytes([0, c[0], c[1], c[2]]);
    let change = socle::theme::selecteur::couleur(ui, pal, egui::Id::unique(("led.couleur", cle)), &mut x);
    let [_, r, g, b] = x.to_be_bytes();
    *c = [r, g, b];
    change
}

fn genre(g: i32) -> &'static str {
    match g {
        -1 => tr!("Éclairage dynamique de Windows"),
        0 => tr!("Carte mère"),
        1 => tr!("Mémoire"),
        2 => tr!("Carte graphique"),
        3 => tr!("Refroidissement"),
        4 => tr!("Bande LED"),
        5 => tr!("Clavier"),
        6 => tr!("Souris"),
        7 => tr!("Tapis de souris"),
        8 => tr!("Casque"),
        15 => tr!("Boîtier"),
        _ => tr!("Autre"),
    }
}

/// Une étape de fondu de `de` vers `vers` (t de 0 à 1). Couleurs (ou éteint) des deux côtés :
/// mélange direct. Sinon (un mode matériel) : `de` baisse jusqu'au noir, puis `vers` monte.
fn entre(de: &Voulu, vers: &Voulu, t: f32) -> Voulu {
    let couleur = |v: &Voulu| match (&v.tout, v.appareils.is_empty()) {
        (Some(Demande::Couleur(c)), true) => Some(*c),
        (Some(Demande::Eteint), true) => Some([0; 3]),
        _ => None,
    };
    let t = t.clamp(0.0, 1.0);
    if let (Some(a), Some(b)) = (couleur(de), couleur(vers)) {
        let c = [0, 1, 2].map(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8);
        return Voulu { tout: Some(Demande::Couleur(c)), appareils: vec![], ..vers.clone() };
    }
    let eteint = |v: &Voulu| v.tout == Some(Demande::Eteint);
    let (v, k) = if eteint(de) {
        (vers, t)
    } else if eteint(vers) {
        (de, 1.0 - t)
    } else if t < 0.5 {
        (de, 1.0 - 2.0 * t)
    } else {
        (vers, 2.0 * t - 1.0)
    };
    Voulu { sombre: ((1.0 - k) * 100.0).round() as u8, ..v.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m() -> Module {
        let mut m = Module::avec(Reglages::default(), None);
        m.fondu = Duration::ZERO;
        m
    }

    #[test]
    fn fondus() {
        let c = |c: [u8; 3]| Voulu { tout: Some(Demande::Couleur(c)), ..Default::default() };
        let eteint = Voulu { tout: Some(Demande::Eteint), ..Default::default() };
        let arc = Voulu { tout: Some(Demande::Mode("Rainbow".into(), [0; 3])), ..Default::default() };
        assert_eq!(entre(&c([200, 0, 100]), &c([0, 0, 0]), 0.5).tout, Some(Demande::Couleur([100, 0, 50])));
        assert_eq!(entre(&eteint, &c([60, 0, 0]), 0.5).tout, Some(Demande::Couleur([30, 0, 0])));
        // un mode : il baisse puis l'autre monte
        let x = entre(&arc, &c([0, 0, 255]), 0.25);
        assert_eq!((x.tout, x.sombre), (arc.tout.clone(), 50));
        let x = entre(&arc, &c([0, 0, 255]), 0.75);
        assert_eq!((x.tout, x.sombre), (Some(Demande::Couleur([0, 0, 255])), 50));
        assert_eq!(entre(&arc, &eteint, 0.9).sombre, 90);
        assert_eq!(entre(&eteint, &arc, 0.9).sombre, 10);
        // le module : réveils pendant le fondu, puis plus rien ; l'urgence est immédiate
        let mut l = m();
        l.fondu = Duration::from_millis(200);
        l.r.normal = Some(Effet::Couleur([0, 0, 255]));
        assert_eq!(l.tick(Some("Jour")), None, "premier envoi : direct");
        assert!(l.tick(Some("Nuit")).is_some());
        assert_ne!(l.envoye, l.cible);
        std::thread::sleep(Duration::from_millis(220));
        assert_eq!(l.tick(Some("Nuit")), None);
        assert_eq!(l.envoye.as_ref().unwrap().tout, Some(Demande::Eteint));
        l.urgence();
        assert_eq!(l.tick(Some("Nuit")), None);
        assert_eq!(l.envoye.as_ref().unwrap().tout, Some(Demande::Couleur([0, 0, 255])));
    }

    #[test]
    fn lire_les_effets() {
        assert_eq!(Effet::lire("#FF8000"), Ok(Some(Effet::Couleur([255, 128, 0]))));
        assert_eq!(Effet::lire(" off "), Ok(Some(Effet::Eteint)));
        assert_eq!(Effet::lire("mode:Rainbow Wave"), Ok(Some(Effet::Mode("Rainbow Wave".into()))));
        assert_eq!(Effet::lire(""), Ok(None));
        assert!(Effet::lire("#12").is_err() && Effet::lire("#GGGGGG").is_err() && Effet::lire("#+FFFFF").is_err() && Effet::lire("mode:").is_err());
        assert_eq!(Effet::lire(&Effet::Couleur([1, 2, 3]).texte()), Ok(Some(Effet::Couleur([1, 2, 3]))));
    }

    #[test]
    fn niveaux_scene_jeu_et_raccourci() {
        let mut l = m();
        l.r.normal = Some(Effet::Couleur([0, 0, 255]));
        l.r.appareils = vec![("ram".into(), Effet::Mode("Rainbow".into()))];
        l.tick(Some("Jour"));
        assert_eq!(l.voulu().tout, Some(Demande::Couleur([0, 0, 255])));
        assert_eq!(l.voulu().appareils, vec![("ram".to_string(), Demande::Mode("Rainbow".into(), [0, 120, 255]))]);
        // Soir : rouge tamisé partout (réglages par appareil mis de côté)
        l.tick(Some("Soir"));
        assert_eq!(l.voulu(), Voulu { tout: Some(Demande::Couleur([60, 0, 0])), appareils: vec![], secours: [0, 120, 255], tailles: vec![], sombre: 0 });
        // Nuit et Grotte : éteint ; le raccourci rallume jusqu'au niveau suivant
        l.tick(Some("Nuit"));
        assert!(!l.allumees());
        l.basculer();
        assert_eq!(l.voulu().tout, Some(Demande::Couleur([0, 0, 255])));
        l.tick(Some("Nuit"));
        assert!(l.allumees(), "même niveau : le raccourci tient");
        l.tick(Some("Grotte"));
        assert!(!l.allumees());
        // la scène, puis le jeu, passent avant le niveau ; l'urgence rallume
        l.scene = Some(Effet::Couleur([1, 1, 1]));
        assert_eq!(l.voulu().tout, Some(Demande::Couleur([1, 1, 1])));
        l.jeu = Some(Effet::Mode("Wave".into()));
        assert_eq!(l.voulu().tout, Some(Demande::Mode("Wave".into(), [0, 120, 255])));
        l.urgence();
        assert_eq!((l.voulu().tout, l.scene.clone()), (Some(Demande::Couleur([0, 0, 255])), None));
        // absent : tamisées, mais jamais rallumées si l'écran les veut éteintes
        let jeu = l.jeu.take();
        l.tick(Some("Grotte"));
        l.force = None;
        l.absent = true;
        assert!(!l.allumees());
        l.tick(Some("Jour"));
        assert_eq!(l.voulu().tout, Some(Demande::Couleur([60, 0, 0])));
        l.absent = false;
        l.jeu = jeu;
        l.urgence();
        // retour au Jour : comme avant
        l.tick(Some("Jour"));
        l.jeu = None;
        assert_eq!(l.voulu().tout, Some(Demande::Couleur([0, 0, 255])));
        // « laisser OpenRGB » : rien de voulu
        l.r.normal = None;
        l.r.appareils.clear();
        assert_eq!(l.voulu(), Voulu { secours: [0, 120, 255], ..Default::default() });
    }

    #[test]
    fn eteintes_a_la_main_jusqu_a_ce_qu_on_rallume() {
        let mut l = m();
        l.r.normal = Some(Effet::Mode("Rainbow".into()));
        l.tick(Some("Soir"));
        l.basculer();
        assert!(!l.allumees());
        // ni le matin, ni un jeu à fiche, ni le retour d'absence ne les rallument
        l.tick(Some("Jour"));
        l.effet_jeu(Some(Effet::Couleur([9, 9, 9])));
        l.absent = true;
        l.absent = false;
        assert!(!l.allumees());
        l.effet_jeu(None);
        l.basculer();
        assert!(l.allumees());
        // une scène lancée exprès, elle, passe devant
        l.basculer();
        l.effet_scene(Some(Effet::Couleur([1, 2, 3])));
        assert_eq!(l.voulu().tout, Some(Demande::Couleur([1, 2, 3])));
    }

    #[test]
    fn ligne_de_commande() {
        let mut l = m();
        let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(l.cli(&s(&["--scene", "jeu"])).is_none());
        assert!(l.cli(&s(&["--led", "off"])).unwrap().is_ok());
        assert!(!l.allumees());
        l.cli(&s(&["--led", "on"])).unwrap().unwrap();
        assert!(l.allumees());
        l.cli(&s(&["--led", "#00FF00"])).unwrap().unwrap();
        assert_eq!((l.r.normal.clone(), l.r.couleur), (Some(Effet::Couleur([0, 255, 0])), [0, 255, 0]));
        l.cli(&s(&["--led", "mode:Breathing"])).unwrap().unwrap();
        assert_eq!(l.r.normal, Some(Effet::Mode("Breathing".into())));
        assert!(l.cli(&s(&["--led", "bleu"])).unwrap().is_err());
        assert!(l.cli(&s(&["--led"])).unwrap().is_err());
    }
}
