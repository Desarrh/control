//! Présence : « Je reviens » (absent), calcul d'IA sans l'utilisateur, rituel du soir.
//! Ici : les réglages et les décisions, testées sur un faux système. Ce qui touche aux autres
//! modules (LED, micro, écran, scènes, HUD) est appliqué par `app.rs`.
//! Sondage lent (15 s) seulement si l'absence ou le soir est activé, et chaque seconde le temps d'une
//! absence (deux lectures en mémoire, pour que le micro revienne tout de suite) ;
//! sinon toutes les 5 min, pour le temps de présence du jour (`presence.tsv`, contrat Centre →
//! Bilan : une ligne `AAAA-MM-JJ<TAB>minutes` par jour, 400 jours, écrit au plus toutes les 5 min).

mod win;

use serde::{Deserialize, Serialize};
use socle::theme::Palette as Colors;
use socle::tr;
use std::time::{Duration, Instant};

pub const SONDAGE: Duration = Duration::from_secs(15);
/// Temps de présence : pas de réveil plus fréquent que celui-ci pour lui seul, et pas
/// d'écriture plus fréquente ; un écart plus long entre deux mesures (veille) ne compte pas plus.
pub const COMPTE: Duration = Duration::from_secs(300);
/// Jours gardés dans `presence.tsv`.
const JOURS: usize = 400;
/// Pendant l'absence : attente avant de regarder si quelqu'un est revenu.
const RETOUR: Duration = Duration::from_secs(1);

/// Ce que le module demande à Windows (faux en essai : jamais de vraie pause, priorité ni
/// fermeture).
pub trait Systeme: Send {
    fn maintenant(&self) -> Instant;
    /// (jour de la semaine, 0 = dimanche ; heure ; minute)
    fn local(&self) -> (u32, u32, u32);
    /// date locale, « AAAA-MM-JJ »
    fn jour(&self) -> String;
    /// depuis la dernière entrée clavier ou souris
    fn inactif(&self) -> Duration;
    /// une fenêtre en plein écran (vidéo, jeu) est au premier plan
    fn plein_ecran(&self) -> bool;
    /// quelqu'un regarde ou parle sans toucher au PC : lecture en cours (même en fenêtre), écran
    /// tenu allumé par une vidéo, ou micro utilisé (appel)
    fn occupe(&mut self) -> bool;
    /// charge du GPU (en %) des processus listés (clés d'exe), toutes cartes confondues
    fn gpu(&mut self, exes: &[String]) -> f32;
    /// met en pause ce qui joue ; renvoie les sessions mises en pause (pour reprendre)
    fn pause_medias(&mut self) -> Vec<String>;
    fn reprendre_medias(&mut self, sessions: &[String]);
    /// priorités : renvoie (pid, ancienne classe) pour les rétablir
    fn priorites(&mut self, hautes: &[String], basses: &[String]) -> Vec<(u32, u32)>;
    fn retablir_priorites(&mut self, v: &[(u32, u32)]);
    /// demande poliment (WM_CLOSE) aux fenêtres de ces applis de se fermer
    fn fermer(&mut self, exes: &[String]);
    /// une lecture est en cours dans le panneau média
    fn lecture(&mut self) -> bool;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reglages {
    // --- « Je reviens »
    pub absent: bool,
    /// minutes sans clavier ni souris
    pub inactivite_min: u32,
    /// écran éteint après N minutes d'absence (0 : jamais)
    pub ecran_min: u32,
    pub absent_medias: bool,
    pub absent_led: bool,
    pub absent_micro: bool,
    // --- calcul d'IA
    /// la scène IA démarre seule quand l'utilisateur est absent et qu'une IA charge le GPU
    pub ia_auto: bool,
    pub ia_exes: Vec<String>,
    /// charge du GPU (%) qui compte comme un calcul
    pub ia_seuil: u32,
    /// applis maison passées en priorité basse pendant le calcul
    pub ia_basses: Vec<String>,
    // --- soir ([semaine, week-end] ; le week-end = soirées du vendredi et du samedi)
    pub soir: bool,
    pub coucher: [String; 2],
    pub reveil: [String; 2],
    pub jours: [bool; 2],
    /// minutes entre deux rappels : d'abord, puis après `insister_apres` minutes
    pub rappel: [u32; 2],
    pub insister_apres: u32,
    /// « Encore 10 min » possibles
    pub sursis: u32,
    /// baisse de l'écran à chaque rappel (points)
    pub baisse: i32,
    /// applis maison fermées par le rituel
    pub fermer: Vec<String>,
}

/// Rien d'automatique tant que l'utilisateur ne l'a pas coché : un PC qui met en pause, coupe le micro
/// ou éteint l'écran tout seul passe pour une panne.
impl Default for Reglages {
    fn default() -> Self {
        let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect();
        Reglages {
            absent: false,
            inactivite_min: 2,
            ecran_min: 0,
            absent_medias: false,
            absent_led: false,
            absent_micro: false,
            ia_auto: false,
            ia_exes: v(&["python", "pythonw", "ollama", "ollama_llama_server", "llama-server", "koboldcpp", "lm studio", "lms", "comfyui"]),
            ia_seuil: 40,
            ia_basses: v(&["lecteur", "memoire"]),
            soir: false,
            coucher: ["23:30".into(), "00:30".into()],
            reveil: ["07:30".into(), "09:30".into()],
            jours: [true, true],
            rappel: [10, 5],
            insister_apres: 30,
            sursis: 2,
            baisse: 5,
            fermer: v(&["lecteur"]),
        }
    }
}

/// « 23:30 » → minutes depuis minuit.
pub fn minutes(s: &str) -> Option<u32> {
    let (h, m) = s.trim().split_once([':', 'h', 'H'])?;
    let (h, m): (u32, u32) = (h.trim().parse().ok()?, if m.trim().is_empty() { 0 } else { m.trim().parse().ok()? });
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// Ce que `app.rs` doit faire.
#[derive(Debug, PartialEq)]
pub enum Action {
    /// l'utilisateur vient de partir
    Partir,
    /// il revient : tout reprend comme avant
    Revenir,
    EteindreEcran,
    /// une IA charge le GPU pendant l'absence : scène IA
    IaDebut,
    /// le GPU est retombé : fin du calcul, après cette durée
    IaFin(Duration),
    /// rappel du soir : texte, « Encore 10 min » encore possible
    Rappel(String, bool),
    /// même rappel, mais un jeu ou une vidéo est en plein écran : dans le HUD
    RappelHud(String),
}

#[derive(Default)]
struct Absence {
    depuis: Option<Instant>,
    ecran: bool,
}

#[derive(Default)]
struct Soir {
    /// soirée en cours : jour de départ ; (prochain rappel en minutes depuis le coucher)
    jour: Option<u32>,
    prochain: u32,
    sursis_pris: u32,
    fini: bool,
}

/// Temps de présence active du jour (même détection que « Je reviens »).
#[derive(Default)]
struct Compteur {
    jour: String,
    secondes: u64,
    dernier: Option<Instant>,
    ecrit: Option<Instant>,
    sale: bool,
}

pub struct Module {
    pub r: Reglages,
    compteur: Compteur,
    /// `presence.tsv` ; None : rien d'écrit (essais du module)
    fichier: Option<std::path::PathBuf>,
    sale: bool,
    sys: Box<dyn Systeme>,
    verrou: bool,
    absence: Absence,
    /// calcul d'IA vu : depuis quand, échantillons bas de suite
    calcul: Option<(Instant, u32)>,
    /// scène IA démarrée par le Centre (pas à la main)
    pub ia_auto: bool,
    soir: Soir,
    /// sessions média mises en pause par le Centre
    pub medias: Vec<String>,
}

impl Module {
    pub fn new(test: bool) -> Self {
        let sys: Box<dyn Systeme> = if test { Box::new(Faux::default()) } else { Box::new(win::Win::default()) };
        let mut m = Self::avec(sys, crate::stockage::charger("presence"));
        // règle n° 0 : en mode test, `dossier()` n'est jamais le vrai %APPDATA%\Centre
        m.fichier = Some(crate::stockage::dossier().join("presence.tsv"));
        m
    }

    pub fn avec(sys: Box<dyn Systeme>, r: Reglages) -> Self {
        Module { r, compteur: Compteur::default(), fichier: None, sale: false, sys, verrou: false, absence: Absence::default(), calcul: None, ia_auto: false, soir: Soir::default(), medias: vec![] }
    }

    pub fn absent(&self) -> bool {
        self.absence.depuis.is_some()
    }

    /// Verrouillage / déverrouillage de la session (événement de Windows).
    pub fn session(&mut self, verrou: bool) -> Vec<Action> {
        self.verrou = verrou;
        self.tick()
    }

    /// Clavier ou souris touchés récemment.
    fn actif(&self) -> bool {
        self.sys.inactif() < Duration::from_secs(self.r.inactivite_min.max(1) as u64 * 60)
    }

    /// Absent, mais quelqu'un vient de toucher au PC : `tick` tout de suite.
    pub fn revenu(&self) -> bool {
        self.absent() && !self.verrou && self.sys.inactif() < SONDAGE * 2
    }

    /// Prochaine vérification, et ce qu'il faut faire maintenant.
    pub fn tick(&mut self) -> Vec<Action> {
        let mut a = vec![];
        let now = self.sys.maintenant();
        // (`occupe` en dernier : il interroge le panneau média et les micros, seulement au moment de
        // décider si l'utilisateur part)
        let present = !self.verrou && (self.actif() || self.sys.plein_ecran() || (!self.absent() && self.sys.occupe()));
        self.compter(now, present);
        // --- absence
        if self.r.absent {
            let inactif = self.sys.inactif();
            let parti = !present;
            match (self.absence.depuis, parti) {
                (None, true) => {
                    self.absence = Absence { depuis: Some(now), ecran: false };
                    if self.r.absent_medias {
                        self.medias = self.sys.pause_medias();
                    }
                    a.push(Action::Partir);
                }
                // retour : session déverrouillée et activité récente
                (Some(_), false) if !self.verrou && inactif < SONDAGE * 2 => {
                    self.absence = Absence::default();
                    let m = std::mem::take(&mut self.medias);
                    self.sys.reprendre_medias(&m);
                    if self.calcul.is_some() {
                        self.calcul = None;
                    }
                    a.push(Action::Revenir);
                }
                _ => {}
            }
            if let Some(d) = self.absence.depuis
                && self.r.ecran_min > 0 && !self.absence.ecran && now.saturating_duration_since(d) >= Duration::from_secs(self.r.ecran_min as u64 * 60) {
                    self.absence.ecran = true;
                    a.push(Action::EteindreEcran);
                }
        }
        // --- calcul d'IA : seulement pendant l'absence (ou la scène IA déjà lancée)
        if self.absent() || self.ia_auto {
            let charge = self.sys.gpu(&self.r.ia_exes);
            let haut = charge >= self.r.ia_seuil as f32;
            match (&mut self.calcul, haut) {
                (None, true) => {
                    self.calcul = Some((now, 0));
                    if self.r.ia_auto && self.absent() {
                        self.ia_auto = true;
                        a.push(Action::IaDebut);
                    }
                }
                (Some((_, bas)), true) => *bas = 0,
                // trois mesures basses de suite (~45 s) : calcul fini
                (Some((d, bas)), false) => {
                    *bas += 1;
                    if *bas >= 3 {
                        let duree = now.saturating_duration_since(*d);
                        self.calcul = None;
                        a.push(Action::IaFin(duree));
                    }
                }
                (None, false) => {}
            }
        }
        // --- soir
        if let Some(x) = self.tick_soir() {
            a.push(x);
        }
        a
    }

    /// Faut-il un réveil régulier ?
    pub fn reveil(&self) -> Option<Duration> {
        if self.absent() && !self.verrou {
            return Some(RETOUR);
        }
        Some(if self.r.absent || self.r.soir || self.ia_auto { SONDAGE } else { COMPTE })
    }

    /// Ajoute le temps écoulé depuis la mesure d'avant s'il y a quelqu'un (session ouverte, et
    /// clavier ou souris récents, plein écran, vidéo ou appel), puis écrit au plus toutes les 5 min.
    fn compter(&mut self, now: Instant, present: bool) {
        let jour = self.sys.jour();
        if jour != self.compteur.jour {
            // nouveau jour (ou démarrage) : finir l'ancien, reprendre le nouveau où il en était
            self.ecrire(true);
            let deja = self.fichier.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| minutes_du_jour(&t, &jour)).unwrap_or(0);
            self.compteur = Compteur { jour, secondes: deja as u64 * 60, dernier: self.compteur.dernier, ecrit: self.compteur.ecrit, sale: false };
        }
        if let (Some(d), true) = (self.compteur.dernier, present) {
            let dt = now.saturating_duration_since(d).min(COMPTE);
            let avant = self.compteur.secondes / 60;
            self.compteur.secondes += dt.as_secs();
            self.compteur.sale |= self.compteur.secondes / 60 != avant;
        }
        self.compteur.dernier = Some(now);
        self.ecrire(false);
    }

    /// Écrit le temps du jour dans `presence.tsv` (au plus toutes les 5 min, sauf `force`).
    pub fn ecrire(&mut self, force: bool) {
        let c = &mut self.compteur;
        let now = self.sys.maintenant();
        if !c.sale || c.jour.is_empty() || (!force && c.ecrit.is_some_and(|e| now.saturating_duration_since(e) < COMPTE)) {
            return;
        }
        let Some(f) = &self.fichier else { return };
        let ancien = std::fs::read_to_string(f).unwrap_or_default();
        let texte = maj_tsv(&ancien, &c.jour, (c.secondes / 60) as u32);
        let tmp = f.with_extension("tsv.tmp");
        let _ = std::fs::create_dir_all(f.parent().unwrap_or(f));
        if std::fs::write(&tmp, texte).and_then(|_| std::fs::rename(&tmp, f)).is_ok() {
            c.sale = false;
            c.ecrit = Some(now);
        }
    }

    /// Soirée en cours : (jour de la soirée, week-end, minutes depuis le coucher, minutes de
    /// sommeil d'ici le réveil). Un coucher après minuit (avant midi) appartient à la veille ;
    /// le réveil est le lendemain de la soirée.
    fn soiree(&self) -> Option<(u32, bool, u32, u32)> {
        self.soiree_si(|we| self.r.jours[we])
    }

    /// Entre l'heure du coucher et celle du réveil, rappels activés ou non.
    pub fn nuit(&self) -> bool {
        self.soiree_si(|_| true).is_some()
    }

    fn soiree_si(&self, active: impl Fn(usize) -> bool) -> Option<(u32, bool, u32, u32)> {
        let (jour, h, m) = self.sys.local();
        let t = h * 60 + m;
        for (decalage, j) in [(0, jour), (1440, (jour + 6) % 7)] {
            let we = matches!(j, 5 | 6) as usize;
            let (Some(c), Some(rv)) = (minutes(&self.r.coucher[we]), minutes(&self.r.reveil[we])) else { continue };
            // minutes depuis le minuit du jour de la soirée
            let (c, rv, t) = (c + if c < 720 { 1440 } else { 0 }, rv + 1440, t + decalage);
            if active(we) && c <= t && t < rv {
                return Some((j, we == 1, t - c, rv - t));
            }
        }
        None
    }

    fn tick_soir(&mut self) -> Option<Action> {
        if !self.r.soir {
            return None;
        }
        let Some((jour, _, depuis, sommeil)) = self.soiree() else {
            self.soir = Soir::default();
            return None;
        };
        if self.soir.jour != Some(jour) {
            self.soir = Soir { jour: Some(jour), ..Default::default() };
        }
        if self.soir.fini || self.absent() || depuis < self.soir.prochain {
            return None;
        }
        let pas = if depuis >= self.r.insister_apres { self.r.rappel[1] } else { self.r.rappel[0] };
        self.soir.prochain = depuis + pas.max(1);
        let (_, h, m) = self.sys.local();
        let texte = tr!("{h}:{m} · {s} de sommeil", h = h, m = format!("{m:02}"), s = format!("{} h {:02}", sommeil / 60, sommeil % 60));
        Some(if self.sys.plein_ecran() { Action::RappelHud(texte) } else { Action::Rappel(texte, self.soir.sursis_pris < self.r.sursis) })
    }

    /// « Encore 10 min ». Faux s'il n'en reste plus.
    pub fn sursis(&mut self) -> bool {
        if self.soir.sursis_pris >= self.r.sursis || self.soir.jour.is_none() {
            return false;
        }
        self.soir.sursis_pris += 1;
        if let Some((_, _, depuis, _)) = self.soiree() {
            self.soir.prochain = depuis + 10;
        }
        true
    }

    /// Le rituel a été lancé : plus de rappel ce soir.
    pub fn rituel_fait(&mut self) {
        self.soir.fini = true;
    }

    pub fn en_soiree(&self) -> bool {
        self.r.soir && self.soiree().is_some()
    }

    // --- pour la scène IA et le rituel ---------------------------------------------------------

    pub fn pause_medias(&mut self) -> Vec<String> {
        self.sys.pause_medias()
    }
    pub fn reprendre_medias(&mut self, s: &[String]) {
        self.sys.reprendre_medias(s);
    }
    pub fn priorites(&mut self) -> Vec<(u32, u32)> {
        let (h, b) = (self.r.ia_exes.clone(), self.r.ia_basses.clone());
        self.sys.priorites(&h, &b)
    }
    pub fn retablir_priorites(&mut self, v: &[(u32, u32)]) {
        self.sys.retablir_priorites(v);
    }
    pub fn fermer_applis(&mut self) {
        let f = self.r.fermer.clone();
        self.sys.fermer(&f);
    }
    pub fn lecture(&mut self) -> bool {
        self.sys.lecture()
    }

    pub fn flush(&mut self) {
        self.ecrire(false);
        if std::mem::take(&mut self.sale)
            && let Err(e) = crate::stockage::sauver("presence", &self.r) {
                crate::avis::erreur(e);
            }
    }

    pub fn resume(&self) -> String {
        let mut v = vec![];
        if self.absent() {
            v.push(tr!("absent").to_string());
        }
        if self.ia_auto {
            v.push(tr!("calcul d'IA").to_string());
        }
        if self.en_soiree() {
            v.push(tr!("soirée").to_string());
        }
        v.join(" · ")
    }

    /// Onglet Micro : couper le micro quand on ne touche plus au PC (le même réglage que dans
    /// « Je reviens »). Vrai si changé.
    pub fn ui_micro(&mut self, ui: &mut egui::Ui) -> bool {
        let mut c = false;
        crate::dessin::section(ui, |ui| {
            c = ui.checkbox(&mut self.r.absent_micro, tr!("Couper en mon absence")).on_hover_text(tr!("Rétabli au retour")).changed();
        });
        // cochée ici, elle doit marcher sans aller activer « Je reviens »
        self.r.absent |= c && self.r.absent_micro;
        self.sale |= c;
        c
    }

    // --- onglet (dans Énergie) ----------------------------------------------------------------

    pub fn ui(&mut self, ui: &mut egui::Ui, pal: &Colors) {
        let r = &mut self.r;
        let mut sale = false;
        let muet = |t: &str| egui::RichText::new(t).size(12.0).color(pal.muted);
        // texte en cours gardé à part : la liste n'est relue qu'à la sortie du champ
        let liste = |ui: &mut egui::Ui, v: &mut Vec<String>, id: &str| -> bool {
            let cle = egui::Id::unique(("presence-liste", id));
            let mut t = ui.data_mut(|d| d.get_temp::<String>(cle)).unwrap_or_else(|| v.join(", "));
            let rep = ui.add(egui::TextEdit::singleline(&mut t).desired_width(420.0).id_salt(id));
            if rep.lost_focus() {
                *v = t.split(',').map(|s| crate::tray::cle(s.trim())).filter(|s| !s.is_empty()).collect();
                ui.data_mut(|d| d.remove::<String>(cle));
                return true;
            }
            if rep.has_focus() {
                ui.data_mut(|d| d.insert_temp(cle, t));
            }
            false
        };
        crate::dessin::section(ui, |_| ());
        socle::ui::section_header(ui, pal, tr!("JE REVIENS"));
        sale |= ui.checkbox(&mut r.absent, tr!("Actif")).on_hover_text(tr!("Pause en mon absence")).changed();
        ui.horizontal(|ui| {
            ui.label(tr!("Absent après"));
            sale |= ui.add(egui::DragValue::new(&mut r.inactivite_min).range(1..=120).suffix(" min")).changed();
            let jamais = r.ecran_min == 0;
            ui.label(if jamais { tr!("Écran éteint") } else { tr!("Écran éteint après") });
            let n = egui::DragValue::new(&mut r.ecran_min).range(0..=120).suffix(if jamais { "" } else { " min" });
            sale |= ui.add(n.custom_formatter(|n, _| if n < 1.0 { tr!("jamais").to_string() } else { n.to_string() })).changed();
        });
        ui.horizontal_wrapped(|ui| {
            sale |= ui.checkbox(&mut r.absent_medias, tr!("Pause des médias")).changed();
            sale |= ui.checkbox(&mut r.absent_led, tr!("LED tamisées")).changed();
            sale |= ui.checkbox(&mut r.absent_micro, tr!("Micro coupé")).on_hover_text(tr!("Onglet Micro")).changed();
        });
        crate::dessin::section(ui, |_| ());
        socle::ui::section_header(ui, pal, tr!("CALCUL D'IA"));
        sale |= ui.checkbox(&mut r.ia_auto, tr!("Automatique")).on_hover_text(tr!("Scène IA automatique")).changed();
        ui.horizontal(|ui| {
            ui.label(tr!("Seuil"));
            sale |= ui.add(egui::DragValue::new(&mut r.ia_seuil).range(5..=100).suffix(" %")).changed();
        });
        ui.label(muet(tr!("Programmes d'IA"))).on_hover_text(tr!("Priorité haute"));
        sale |= liste(ui, &mut r.ia_exes, "ia-exes");
        ui.label(muet(tr!("Priorité basse"))).on_hover_text(tr!("Pendant le calcul"));
        sale |= liste(ui, &mut r.ia_basses, "ia-basses");
        crate::dessin::section(ui, |_| ());
        socle::ui::section_header(ui, pal, tr!("RITUEL DU SOIR"));
        sale |= ui.checkbox(&mut r.soir, tr!("Rappels")).on_hover_text(tr!("Rappel du coucher")).changed();
        egui::Grid::new("soir").num_columns(3).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label("");
            ui.label(egui::RichText::new(tr!("Semaine")).color(pal.muted));
            ui.label(egui::RichText::new(tr!("Ven. et sam.")).color(pal.muted));
            ui.end_row();
            for (nom, v) in [(tr!("Actif"), None), (tr!("Coucher"), Some(0)), (tr!("Réveil"), Some(1))] {
                ui.label(nom);
                for we in 0..2 {
                    match v {
                        None => sale |= ui.checkbox(&mut r.jours[we], "").changed(),
                        Some(k) => {
                            let champ = if k == 0 { &mut r.coucher[we] } else { &mut r.reveil[we] };
                            // taille imposée : la colonne de la grille (« Semaine ») ne doit pas la réduire
                            let w = 60.0 * crate::dessin::texte(ui);
                            sale |= crate::dessin::champ_heure(ui, (k, we), champ, w);
                        }
                    }
                }
                ui.end_row();
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(tr!("Rappel toutes les"));
            sale |= ui.add(egui::DragValue::new(&mut r.rappel[0]).range(1..=60).suffix(" min")).changed();
            ui.label(tr!("puis toutes les"));
            sale |= ui.add(egui::DragValue::new(&mut r.rappel[1]).range(1..=60).suffix(" min")).changed();
            ui.label(tr!("après"));
            sale |= ui.add(egui::DragValue::new(&mut r.insister_apres).range(0..=240).suffix(" min")).changed();
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(tr!("Sursis de 10 min"));
            sale |= ui.add(egui::DragValue::new(&mut r.sursis).range(0..=5)).changed();
            ui.label(tr!("Écran plus sombre de"));
            sale |= ui.add(egui::DragValue::new(&mut r.baisse).range(0..=20)).changed();
        });
        ui.label(muet(tr!("Applis à fermer")));
        sale |= liste(ui, &mut r.fermer, "soir-fermer");
        if sale {
            self.sale = true;
        }
    }
}

/// Minutes notées pour ce jour dans `presence.tsv`.
fn minutes_du_jour(texte: &str, jour: &str) -> Option<u32> {
    texte.lines().find_map(|l| l.strip_prefix(jour)?.strip_prefix('\t')?.trim().parse().ok())
}

/// `presence.tsv` avec la ligne de ce jour mise à jour, trié par date, 400 jours au plus.
fn maj_tsv(texte: &str, jour: &str, minutes: u32) -> String {
    let mut v: Vec<(String, u32)> = texte.lines().filter_map(|l| {
        let (d, m) = l.split_once('\t')?;
        (d.len() == 10 && d != jour).then(|| Some((d.to_string(), m.trim().parse().ok()?))).flatten()
    }).collect();
    v.push((jour.to_string(), minutes));
    v.sort();
    let debut = v.len().saturating_sub(JOURS);
    v[debut..].iter().map(|(d, m)| format!("{d}\t{m}\n")).collect()
}

// --- faux système des essais ---------------------------------------------------------------------

#[derive(Default)]
pub struct Faux {
    pub t: std::sync::Arc<std::sync::Mutex<FauxEtat>>,
}

#[derive(Default)]
pub struct FauxEtat {
    pub secondes: u64,
    pub local: (u32, u32, u32),
    pub jour: String,
    pub inactif: u64,
    pub plein_ecran: bool,
    pub gpu: f32,
    pub joue: bool,
    /// un appel est en cours (micro utilisé)
    pub appel: bool,
    pub pauses: u32,
    pub reprises: Vec<String>,
    pub fermes: Vec<String>,
}

impl Systeme for Faux {
    fn maintenant(&self) -> Instant {
        static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        *T0.get_or_init(Instant::now) + Duration::from_secs(self.t.lock().unwrap().secondes)
    }
    fn local(&self) -> (u32, u32, u32) {
        self.t.lock().unwrap().local
    }
    fn jour(&self) -> String {
        self.t.lock().unwrap().jour.clone()
    }
    fn inactif(&self) -> Duration {
        Duration::from_secs(self.t.lock().unwrap().inactif)
    }
    fn plein_ecran(&self) -> bool {
        self.t.lock().unwrap().plein_ecran
    }
    fn occupe(&mut self) -> bool {
        let t = self.t.lock().unwrap();
        t.joue || t.appel
    }
    fn gpu(&mut self, _: &[String]) -> f32 {
        self.t.lock().unwrap().gpu
    }
    fn pause_medias(&mut self) -> Vec<String> {
        let mut t = self.t.lock().unwrap();
        if !std::mem::take(&mut t.joue) {
            return vec![];
        }
        t.pauses += 1;
        vec!["lecteur".into()]
    }
    fn reprendre_medias(&mut self, s: &[String]) {
        self.t.lock().unwrap().reprises.extend_from_slice(s);
    }
    fn priorites(&mut self, _: &[String], _: &[String]) -> Vec<(u32, u32)> {
        vec![(42, 0x20)]
    }
    fn retablir_priorites(&mut self, _: &[(u32, u32)]) {}
    fn fermer(&mut self, exes: &[String]) {
        self.t.lock().unwrap().fermes.extend_from_slice(exes);
    }
    fn lecture(&mut self) -> bool {
        self.t.lock().unwrap().joue
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m() -> (Module, std::sync::Arc<std::sync::Mutex<FauxEtat>>) {
        let f = Faux::default();
        let t = f.t.clone();
        (Module::avec(Box::new(f), Reglages { absent: true, ecran_min: 5, absent_medias: true, absent_led: true, absent_micro: true, ia_auto: true, ..Default::default() }), t)
    }

    /// Première installation : parti une heure, en pleine nuit, une IA qui calcule. Rien ne bouge.
    #[test]
    fn rien_d_automatique_a_l_installation() {
        let f = Faux::default();
        let t = f.t.clone();
        let mut p = Module::avec(Box::new(f), Reglages::default());
        (t.lock().unwrap().inactif, t.lock().unwrap().gpu, t.lock().unwrap().local) = (3600, 90.0, (4, 23, 45));
        for s in (0..7200).step_by(60) {
            t.lock().unwrap().secondes = s;
            assert_eq!(p.tick(), []);
        }
        assert!(!p.absent() && !p.en_soiree() && t.lock().unwrap().pauses == 0);
    }

    #[test]
    fn absent_puis_retour() {
        let (mut p, t) = m();
        t.lock().unwrap().inactif = 60;
        assert!(p.tick().is_empty());
        // plein écran (vidéo, jeu) : jamais absent
        t.lock().unwrap().inactif = 300;
        t.lock().unwrap().plein_ecran = true;
        assert!(p.tick().is_empty());
        t.lock().unwrap().plein_ecran = false;
        assert_eq!(p.reveil(), Some(SONDAGE));
        assert_eq!(p.tick(), [Action::Partir]);
        // absent : on regarde chaque seconde si quelqu'un revient (le micro est coupé)
        assert_eq!(p.reveil(), Some(RETOUR));
        assert!(!p.revenu());
        // écran éteint après 5 min d'absence, une fois
        t.lock().unwrap().secondes = 301;
        assert_eq!(p.tick(), [Action::EteindreEcran]);
        assert!(p.tick().is_empty());
        t.lock().unwrap().inactif = 1;
        assert!(p.revenu());
        assert_eq!(p.tick(), [Action::Revenir]);
        // verrouillage : absent tout de suite, même actif et même pendant une lecture, mise en pause ;
        // retour au déverrouillage : elle reprend
        t.lock().unwrap().joue = true;
        assert_eq!(p.session(true), [Action::Partir]);
        assert_eq!(t.lock().unwrap().pauses, 1);
        assert!(!p.revenu(), "session verrouillée : l'événement de Windows suffit");
        assert_eq!(p.reveil(), Some(SONDAGE));
        assert_eq!(p.session(false), [Action::Revenir]);
        assert_eq!(t.lock().unwrap().reprises, ["lecteur"]);
        assert_eq!(p.session(true), [Action::Partir]);
        assert_eq!(p.session(false), [Action::Revenir]);
        assert_eq!(t.lock().unwrap().reprises.len(), 1, "rien mis en pause la 2e fois : rien à reprendre");
    }

    /// Ni une vidéo en fenêtre ni un appel ne passent pour une absence.
    #[test]
    fn video_en_fenetre_et_appel() {
        let (mut p, t) = m();
        t.lock().unwrap().inactif = 3600;
        t.lock().unwrap().joue = true;
        assert!(p.tick().is_empty(), "vidéo en fenêtre");
        assert_eq!(t.lock().unwrap().pauses, 0);
        t.lock().unwrap().joue = false;
        t.lock().unwrap().appel = true;
        assert!(p.tick().is_empty(), "appel : le micro reste ouvert");
        t.lock().unwrap().appel = false;
        assert_eq!(p.tick(), [Action::Partir]);
        // une vidéo ou un appel qui commence seul pendant l'absence ne fait revenir personne
        t.lock().unwrap().appel = true;
        assert!(p.tick().is_empty() && p.absent());
    }

    #[test]
    fn temps_de_presence() {
        let (mut p, t) = m();
        let dir = crate::essai::dossier("presence-tsv");
        let f = dir.join("presence.tsv");
        std::fs::write(&f, "2026-12-09\t300\n2026-12-10\t45\n").unwrap();
        p.fichier = Some(f.clone());
        t.lock().unwrap().jour = "2026-12-10".into();
        p.tick(); // reprend les 45 min déjà notées
        // 10 min présent (mesures toutes les 15 s), puis 10 min absent
        for _ in 0..40 {
            t.lock().unwrap().secondes += 15;
            p.tick();
        }
        t.lock().unwrap().inactif = 600;
        for _ in 0..40 {
            t.lock().unwrap().secondes += 15;
            p.tick();
        }
        p.ecrire(true);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "2026-12-09\t300\n2026-12-10\t55\n");
        // une veille de 3 h ne compte que 5 min ; le jour change : nouvelle ligne
        t.lock().unwrap().inactif = 0;
        t.lock().unwrap().secondes += 3 * 3600;
        t.lock().unwrap().jour = "2026-12-11".into();
        p.tick();
        p.ecrire(true);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "2026-12-09\t300\n2026-12-10\t55\n2026-12-11\t5\n");
        // 400 jours au plus
        let long: String = (0..450).map(|i| format!("2025-{:02}-{:02}\t1\n", 1 + i / 28 % 12, 1 + i % 28)).collect();
        assert_eq!(maj_tsv(&long, "2026-12-11", 3).lines().count(), 400);
    }

    #[test]
    fn calcul_d_ia() {
        let (mut p, t) = m();
        p.r.ecran_min = 0;
        t.lock().unwrap().gpu = 90.0;
        assert!(p.tick().is_empty(), "présent : jamais de scène IA automatique");
        t.lock().unwrap().inactif = 600;
        assert_eq!(p.tick(), [Action::Partir, Action::IaDebut]);
        assert!(p.ia_auto);
        t.lock().unwrap().gpu = 5.0;
        t.lock().unwrap().secondes = 3600;
        assert!(p.tick().is_empty() && p.tick().is_empty());
        assert!(matches!(p.tick()[..], [Action::IaFin(d)] if d >= Duration::from_secs(3600)));
        assert!(p.tick().is_empty(), "une seule fin");
    }

    #[test]
    fn rappels_du_soir() {
        let (mut p, t) = m();
        p.r.soir = true;
        p.r.absent = false;
        // jeudi 23:00 : rien ; 23:30 (coucher en semaine) : rappel avec sursis possible
        t.lock().unwrap().local = (4, 23, 0);
        assert!(p.tick().is_empty());
        t.lock().unwrap().local = (4, 23, 30);
        assert!(matches!(&p.tick()[..], [Action::Rappel(s, true)] if s.contains("8 h 00")));
        assert!(p.tick().is_empty(), "pas avant 10 min");
        // deux sursis, puis plus de « Encore 10 min »
        t.lock().unwrap().local = (4, 23, 40);
        assert!(matches!(&p.tick()[..], [Action::Rappel(_, true)]));
        assert!(p.sursis() && p.sursis() && !p.sursis());
        t.lock().unwrap().local = (4, 23, 50);
        assert!(matches!(&p.tick()[..], [Action::Rappel(_, false)]));
        // après minuit (vendredi 00:10) : même soirée, rappels toutes les 5 min, dans le HUD si jeu
        t.lock().unwrap().local = (5, 0, 10);
        t.lock().unwrap().plein_ecran = true;
        assert!(matches!(&p.tick()[..], [Action::RappelHud(s)] if s.contains("7 h 20")));
        t.lock().unwrap().local = (5, 0, 14);
        assert!(p.tick().is_empty());
        t.lock().unwrap().local = (5, 0, 15);
        assert_eq!(p.tick().len(), 1);
        // rituel fait : plus rien ce soir
        p.rituel_fait();
        t.lock().unwrap().local = (5, 0, 40);
        assert!(p.tick().is_empty());
        // vendredi soir : horaire du week-end (00:30)
        t.lock().unwrap().local = (5, 23, 50);
        assert!(p.tick().is_empty());
        t.lock().unwrap().local = (6, 0, 30);
        assert!(matches!(&p.tick()[..], [Action::RappelHud(s)] if s.contains("9 h 00")));
        // jours désactivés
        p.r.jours = [false, false];
        t.lock().unwrap().local = (6, 0, 45);
        assert!(p.tick().is_empty());
    }

    #[test]
    fn heures() {
        assert_eq!(minutes("23:30"), Some(1410));
        assert_eq!(minutes("7h"), Some(420));
        assert_eq!(minutes("24:00"), None);
    }
}
