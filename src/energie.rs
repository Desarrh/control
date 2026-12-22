//! Énergie : plan d'alimentation (par jeu, par scène), minuterie de mise en veille, anti-veille.
//! Rien ne tourne au repos : `tick` ne renvoie un réveil que si une minuterie ou l'anti-veille
//! est armée. Le vrai Windows est derrière le trait `Systeme` (`win.rs`), remplacé par `Faux`
//! en mode test : jamais de vrai changement de plan, de veille ni de fenêtre dans les essais.

mod win;

use crate::{avis, stockage};
use egui::{Button, RichText, vec2};
use serde::{Deserialize, Serialize};
use socle::theme::Palette as Colors;
use socle::tr;
use std::cell::RefCell;
use std::time::{Duration, Instant};

const ALERTE: Duration = Duration::from_secs(60);
const SONDAGE_MEDIA: Duration = Duration::from_secs(5);
const SILENCE: Duration = Duration::from_secs(20);
const SONDAGE_EXE: Duration = Duration::from_secs(30);
const CACHE: Duration = Duration::from_secs(5);
/// Minuterie dépassée de plus que ça : le PC dormait à l'heure dite.
const RETARD: Duration = Duration::from_secs(10);

/// Alias valables dans toutes les langues de Windows : (noms normalisés, GUID).
const ALIAS: [(&[&str], &str); 4] = [
    (&["performances elevees", "high performance"], "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c"),
    (&["equilibre", "balanced"], "381b4222-f694-41f0-9685-ff5bb260df2e"),
    (&["economie d'energie", "power saver"], "a1841308-3541-4fab-bc81-f71556f20b4a"),
    (&["performances optimales", "ultimate performance"], "e9a42b02-d5df-448d-aa00-03f14749eb61"),
];

static ECRAN_GARDE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Notre anti-veille garde l'écran allumé (à ne pas prendre pour une vidéo, voir `presence`).
pub fn ecran_garde() -> bool {
    ECRAN_GARDE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Ce que le module demande à Windows.
trait Systeme: Send {
    /// (GUID en minuscules, nom)
    fn plans(&self) -> Vec<(String, String)>;
    fn actif(&self) -> Option<String>;
    fn activer(&mut self, guid: &str) -> Result<(), String>;
    fn maintenant(&self) -> Instant;
    /// heure locale (h, m, s)
    fn heure(&self) -> (u32, u32, u32);
    /// Some(true) : une lecture est en cours dans le panneau média ; None : inconnu.
    fn media(&mut self) -> Option<bool>;
    fn processus(&self, exe: &str) -> bool;
    /// Some(écran) : empêche la veille ; None : relâche.
    fn eveil(&mut self, etat: Option<bool>);
    fn alerte(&mut self, texte: Option<String>);
    /// L'utilisateur a cliqué sur l'alerte (lu une seule fois).
    fn clic(&mut self) -> bool;
    fn veille(&mut self);
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Reglages {
    ecran: bool,
    cafe_min: u32,
    heure: String,
    exe: String,
}

impl Default for Reglages {
    fn default() -> Self {
        Reglages { ecran: false, cafe_min: 60, heure: String::new(), exe: String::new() }
    }
}

#[derive(Clone)]
enum Minuterie {
    Aucune,
    /// veille à `fin` ; `quand` = heure affichée
    Heure { fin: Instant, quand: String },
    /// attend la fin de la lecture : `vu` = lecture déjà vue, `silence` = depuis quand plus rien
    Video { vu: bool, silence: Option<Instant>, sondage: Instant },
}

#[derive(Clone)]
enum Cafe {
    Non,
    Jusque(Instant),
    Exe(String, Instant),
    Toujours,
}

enum Action {
    Plan(String),
    Retablir,
    Dans(u32),
    A,
    Video,
    Annuler,
    Cafe(Option<u32>),
    CafeExe,
    CafeStop,
}

/// Plans lus (GUID, nom) et GUID du plan actif, avec l'heure de lecture.
type Lecture = (Instant, Vec<(String, String)>, Option<String>);

pub struct Module {
    sys: Box<dyn Systeme>,
    /// plan d'avant le jeu ou la scène en cours (GUID), pour `rendre`
    pub avant: Option<String>,
    /// plan d'avant le premier choix fait à la main, pour `retablir`
    origine: Option<String>,
    /// minuterie et anti-veille mises par l'utilisateur avant la scène en cours
    scene_min: Option<Minuterie>,
    scene_cafe: Option<Cafe>,
    cache: RefCell<Option<Lecture>>,
    min: Minuterie,
    alerte: bool,
    cafe: Cafe,
    eveil: Option<bool>,
    r: Reglages,
    sale: bool,
}

/// Minuscules, sans accents, espaces simples.
fn norm(s: &str) -> String {
    let m: String = s
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'à' | 'â' | 'ä' => 'a',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            '’' => '\'',
            c => c,
        })
        .collect();
    m.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// GUID d'un plan désigné par son GUID, un alias ou son nom.
fn trouver(plans: &[(String, String)], q: &str) -> Option<String> {
    let n = norm(q);
    let g = n.trim_matches(|c| c == '{' || c == '}');
    let par = |guid: &str| plans.iter().find(|p| p.0 == guid).map(|p| p.0.clone());
    par(g)
        .or_else(|| ALIAS.iter().find(|a| a.0.contains(&n.as_str())).and_then(|a| par(a.1)))
        .or_else(|| plans.iter().find(|p| norm(&p.1) == n).map(|p| p.0.clone()))
        .or_else(|| plans.iter().find(|p| !n.is_empty() && norm(&p.1).contains(&n)).map(|p| p.0.clone()))
}

/// « 7:30 », « 07:30 » ou « 7h30 ».
fn parse_heure(s: &str) -> Option<(u64, u64)> {
    let (h, m) = s.trim().split_once([':', 'h', 'H'])?;
    let m = if m.trim().is_empty() { 0 } else { m.trim().parse().ok()? };
    let h = h.trim().parse().ok()?;
    (h < 24 && m < 60).then_some((h, m))
}

fn minutes(s: &str) -> Result<u32, String> {
    s.trim().parse().ok().filter(|&m| m > 0).ok_or_else(|| tr!("Durée invalide : {n}", n = s))
}

fn usage(u: &str) -> Result<String, String> {
    Err(tr!("Usage : {u}", u = u))
}

fn duree(d: Duration) -> String {
    let s = d.as_secs_f32().ceil() as u64;
    if s < 60 { tr!("{n} s", n = s) } else { tr!("{n} min", n = s.div_ceil(60)) }
}

impl Module {
    pub fn new(test: bool) -> Self {
        let sys: Box<dyn Systeme> = if test { Box::new(Faux::demo()) } else { Box::new(win::Win) };
        Self::avec(sys, stockage::charger("energie"))
    }

    fn avec(sys: Box<dyn Systeme>, r: Reglages) -> Self {
        Module { sys, avant: None, origine: None, scene_min: None, scene_cafe: None, cache: RefCell::new(None), min: Minuterie::Aucune, alerte: false, cafe: Cafe::Non, eveil: None, r, sale: false }
    }

    // --- plans d'alimentation -----------------------------------------------------------------

    /// Plans et plan actif, relus au plus toutes les 5 s (l'interface les demande à chaque image).
    fn lire(&self) -> (Vec<(String, String)>, Option<String>) {
        let now = self.sys.maintenant();
        let mut c = self.cache.borrow_mut();
        if c.as_ref().is_none_or(|x| now.saturating_duration_since(x.0) > CACHE) {
            *c = Some((now, self.sys.plans(), self.sys.actif()));
        }
        c.as_ref().map(|x| (x.1.clone(), x.2.clone())).unwrap_or_default()
    }

    /// Plans d'alimentation : (GUID, nom).
    pub fn plans(&self) -> Vec<(String, String)> {
        self.lire().0
    }

    pub fn plan_actif(&self) -> Option<String> {
        let (plans, actif) = self.lire();
        let a = actif?;
        Some(plans.into_iter().find(|p| p.0 == a).map_or(a, |p| p.1))
    }

    /// Active un plan (GUID, alias ou nom). Renvoie le texte et le plan d'avant, s'il a changé.
    fn poser(&mut self, plan: &str) -> Result<(String, Option<String>), String> {
        let (plans, actif) = self.lire();
        let guid = trouver(&plans, plan).ok_or_else(|| tr!("Plan introuvable : {p}", p = plan))?;
        let nom = plans.iter().find(|p| p.0 == guid).map(|p| p.1.clone()).unwrap_or_default();
        if actif.as_deref() == Some(&guid) {
            return Ok((tr!("Déjà actif : {n}", n = nom), None));
        }
        self.sys.activer(&guid).map_err(|e| tr!("Plan refusé : {e}", e = e))?;
        *self.cache.borrow_mut() = None;
        Ok((tr!("Alimentation : {n}", n = nom), Some(actif.unwrap_or_default())))
    }

    /// Plan choisi par l'utilisateur : il reste, même s'il est choisi pendant un jeu ou une scène.
    pub fn activer(&mut self, plan: &str) -> Result<String, String> {
        let (t, avant) = self.poser(plan)?;
        // (choisi pendant un jeu : l'origine est le plan d'avant le jeu, pas celui du jeu)
        if let Some(a) = self.avant.take().or(avant) {
            self.origine.get_or_insert(a);
        }
        Ok(t)
    }

    /// Plan d'un jeu ou d'une scène : celui d'avant est noté pour `rendre`.
    pub fn activer_pour(&mut self, plan: &str) -> Result<(), String> {
        if let (_, Some(a)) = self.poser(plan)? {
            self.avant.get_or_insert(a);
        }
        Ok(())
    }

    /// Fin du jeu ou de la scène : le plan d'avant.
    pub fn rendre(&mut self) {
        if let Some(g) = self.avant.take().filter(|g| !g.is_empty()) {
            let _ = self.poser(&g);
        }
    }

    /// Le plan le plus performant (« max » des scènes) : Performances optimales s'il existe,
    /// sinon Performances élevées. GUID, ou `None` s'il n'y en a pas.
    pub fn plus_performant(&self) -> Option<String> {
        let plans = self.lire().0;
        ALIAS[3].0.iter().chain(ALIAS[0].0).find_map(|n| trouver(&plans, n))
    }

    /// Remet le tout premier plan, d'avant les choix faits ici. `None` : rien à faire.
    pub fn retablir(&mut self) -> Option<String> {
        let avant = self.avant.take();
        let guid = self.origine.take().or(avant).filter(|g| !g.is_empty())?;
        let actif = self.lire().1;
        if actif.as_deref() == Some(&guid) {
            return None;
        }
        *self.cache.borrow_mut() = None;
        let nom = self.lire().0.into_iter().find(|p| p.0 == guid).map_or(guid.clone(), |p| p.1);
        Some(match self.sys.activer(&guid) {
            Ok(()) => {
                *self.cache.borrow_mut() = None;
                tr!("Rétabli : {n}", n = nom)
            }
            Err(e) => tr!("Plan refusé : {e}", e = e),
        })
    }

    // --- minuterie de veille ------------------------------------------------------------------

    /// Heure locale dans `s` secondes, « HH:MM ».
    fn heure_dans(&self, s: u64) -> String {
        let (h, m, sec) = self.sys.heure();
        let t = (h as u64 * 3600 + m as u64 * 60 + sec as u64 + s) % 86400;
        format!("{:02}:{:02}", t / 3600, t % 3600 / 60)
    }

    /// Minuterie mise par la scène `Dodo` ou `IA` : celle de l'utilisateur est gardée de côté. Pareil
    /// pour l'anti-veille.
    pub fn debut_scene(&mut self, minuterie: bool, anti_veille: bool) {
        if minuterie && self.scene_min.is_none() {
            self.scene_min = Some(self.min.clone());
        }
        if anti_veille && self.scene_cafe.is_none() {
            self.scene_cafe = Some(self.cafe.clone());
        }
    }

    /// Fin de la scène : ce que l'utilisateur avait mis revient, sauf s'il y a touché depuis ou si
    /// l'heure est passée.
    pub fn fin_scene(&mut self, minuterie: bool, anti_veille: bool) {
        let now = self.sys.maintenant();
        if let Some(m) = self.scene_min.take_if(|_| minuterie) {
            self.cacher_alerte();
            self.min = match m {
                Minuterie::Heure { fin, .. } if fin <= now + ALERTE => Minuterie::Aucune,
                m => m,
            };
        }
        if let Some(c) = self.scene_cafe.take_if(|_| anti_veille) {
            self.cafe = match c {
                Cafe::Jusque(fin) if fin <= now => Cafe::Non,
                c => c,
            };
            self.appliquer_eveil();
        }
    }

    /// Le PC sort de veille : une minuterie dépassée, ou qui attendait la fin d'une vidéo, ne le
    /// rendort pas.
    pub fn reveil(&mut self) {
        let now = self.sys.maintenant();
        if match self.min {
            Minuterie::Heure { fin, .. } => fin <= now + ALERTE,
            Minuterie::Video { .. } => true,
            Minuterie::Aucune => false,
        } {
            self.annuler_minuterie();
        }
    }

    fn armer(&mut self, delai: Duration, quand: String) {
        self.cacher_alerte();
        self.min = Minuterie::Heure { fin: self.sys.maintenant() + delai, quand };
    }

    fn cacher_alerte(&mut self) {
        if std::mem::take(&mut self.alerte) {
            self.sys.alerte(None);
        }
    }

    /// Minuterie de mise en veille dans `min` minutes (alerte annulable 60 s avant).
    pub fn minuterie(&mut self, min: u32) -> String {
        self.scene_min = None;
        self.minuterie_scene(min)
    }

    pub fn minuterie_scene(&mut self, min: u32) -> String {
        let min = min.max(1);
        let quand = self.heure_dans(min as u64 * 60);
        self.armer(Duration::from_secs(min as u64 * 60), quand);
        tr!("Veille dans {n} min", n = min)
    }

    /// Mise en veille à une heure (HH:MM), aujourd'hui ou demain.
    pub fn minuterie_a(&mut self, heure: &str) -> Result<String, String> {
        let (h, m) = parse_heure(heure).ok_or_else(|| tr!("Heure invalide : {h}", h = heure))?;
        let (ch, cm, cs) = self.sys.heure();
        let delta = (h as i64 * 3600 + m as i64 * 60 - (ch as i64 * 3600 + cm as i64 * 60 + cs as i64)).rem_euclid(86400);
        let quand = format!("{h:02}:{m:02}");
        self.scene_min = None;
        self.armer(Duration::from_secs(if delta == 0 { 86400 } else { delta as u64 }), quand.clone());
        Ok(tr!("Veille à {t}", t = quand))
    }

    /// Mise en veille quand la lecture du panneau média s'arrête.
    pub fn minuterie_video(&mut self) -> String {
        self.scene_min = None;
        self.minuterie_video_scene()
    }

    pub fn minuterie_video_scene(&mut self) -> String {
        self.cacher_alerte();
        self.min = Minuterie::Video { vu: false, silence: None, sondage: self.sys.maintenant() };
        tr!("Veille en fin de vidéo").to_string()
    }

    pub fn annuler_minuterie(&mut self) -> Option<String> {
        self.scene_min = None;
        self.cacher_alerte();
        (!matches!(std::mem::replace(&mut self.min, Minuterie::Aucune), Minuterie::Aucune)).then(|| tr!("Veille annulée").to_string())
    }

    fn tick_minuterie(&mut self, now: Instant) -> Option<Duration> {
        if let Minuterie::Video { vu, silence, sondage } = &mut self.min {
            if now >= *sondage {
                *sondage = now + SONDAGE_MEDIA;
                match self.sys.media() {
                    Some(true) => {
                        *vu = true;
                        *silence = None;
                    }
                    Some(false) if *vu => {
                        silence.get_or_insert(now);
                    }
                    _ => {}
                }
            }
            match *silence {
                // fin de la vidéo : même alerte de 60 s que la minuterie normale
                Some(s) if now.saturating_duration_since(s) >= SILENCE => {
                    let quand = self.heure_dans(ALERTE.as_secs());
                    self.armer(ALERTE, quand);
                }
                _ => return Some(sondage.saturating_duration_since(now)),
            }
        }
        let Minuterie::Heure { fin, .. } = self.min else { return None };
        if self.alerte && self.sys.clic() {
            self.annuler_minuterie();
            avis::info(tr!("Veille annulée"));
            return None;
        }
        let reste = fin.saturating_duration_since(now);
        if reste.is_zero() {
            // heure passée sans que l'alerte ait été vue jusqu'au bout : le PC dormait déjà
            let dormait = !self.alerte || now.saturating_duration_since(fin) > RETARD;
            self.min = Minuterie::Aucune;
            self.cacher_alerte();
            if !dormait {
                self.sys.veille();
            }
            return None;
        }
        if reste > ALERTE {
            return Some(reste - ALERTE);
        }
        self.alerte = true;
        self.sys.alerte(Some(tr!("Veille dans {n} s · clic : annuler", n = reste.as_secs_f32().ceil() as u64)));
        Some(reste.min(Duration::from_secs(1)))
    }

    // --- anti-veille --------------------------------------------------------------------------

    /// Applique l'état voulu, seulement s'il change (thread principal : `SetThreadExecutionState`).
    fn appliquer_eveil(&mut self) {
        let voulu = (!matches!(self.cafe, Cafe::Non)).then_some(self.r.ecran);
        if voulu != self.eveil {
            ECRAN_GARDE.store(voulu == Some(true), std::sync::atomic::Ordering::Relaxed);
            self.sys.eveil(voulu);
            self.eveil = voulu;
        }
    }

    /// Anti-veille pendant `min` minutes, ou jusqu'à l'arrêt.
    pub fn anti_veille(&mut self, min: Option<u32>) -> String {
        self.scene_cafe = None;
        self.anti_veille_scene(min)
    }

    pub fn anti_veille_scene(&mut self, min: Option<u32>) -> String {
        let (c, t) = match min {
            Some(m) => (Cafe::Jusque(self.sys.maintenant() + Duration::from_secs(m as u64 * 60)), tr!("Anti-veille : {n} min", n = m)),
            None => (Cafe::Toujours, tr!("Anti-veille activée").to_string()),
        };
        self.cafe = c;
        self.appliquer_eveil();
        t
    }

    /// Anti-veille tant que le programme `exe` tourne.
    pub fn anti_veille_exe(&mut self, exe: &str) -> Result<String, String> {
        let exe = exe.trim().rsplit(['\\', '/']).next().unwrap_or_default().to_string();
        if exe.is_empty() || !self.sys.processus(&exe) {
            return Err(tr!("{e} ne tourne pas", e = exe));
        }
        let t = tr!("Anti-veille avec {e}", e = exe);
        self.scene_cafe = None;
        self.cafe = Cafe::Exe(exe, self.sys.maintenant() + SONDAGE_EXE);
        self.appliquer_eveil();
        Ok(t)
    }

    pub fn arreter_anti_veille(&mut self) -> Option<String> {
        self.scene_cafe = None;
        let actif = !matches!(std::mem::replace(&mut self.cafe, Cafe::Non), Cafe::Non);
        self.appliquer_eveil();
        actif.then(|| tr!("Anti-veille coupée").to_string())
    }

    fn tick_cafe(&mut self, now: Instant) -> Option<Duration> {
        let fini = match &mut self.cafe {
            Cafe::Non | Cafe::Toujours => return None,
            Cafe::Jusque(fin) => {
                if now < *fin {
                    return Some(*fin - now);
                }
                true
            }
            Cafe::Exe(exe, prochain) => {
                if now >= *prochain {
                    *prochain = now + SONDAGE_EXE;
                    !self.sys.processus(exe)
                } else {
                    false
                }
            }
        };
        if fini {
            self.cafe = Cafe::Non;
            self.appliquer_eveil();
            return None;
        }
        match &self.cafe {
            Cafe::Exe(_, p) => Some(p.saturating_duration_since(now)),
            _ => None,
        }
    }

    // --- ensemble -----------------------------------------------------------------------------

    pub fn anti_veille_active(&self) -> bool {
        !matches!(self.cafe, Cafe::Non)
    }

    pub fn resume(&self) -> String {
        let mut v: Vec<String> = self.plan_actif().into_iter().collect();
        v.extend(self.veille());
        v.join(" · ")
    }

    /// Minuterie et anti-veille en cours (sans le plan).
    pub fn veille(&self) -> Vec<String> {
        let mut v = vec![];
        match &self.min {
            Minuterie::Aucune => {}
            Minuterie::Heure { quand, .. } => v.push(tr!("veille à {t}", t = quand)),
            Minuterie::Video { .. } => v.push(tr!("veille à la fin de la vidéo").to_string()),
        }
        if !matches!(self.cafe, Cafe::Non) {
            v.push(tr!("anti-veille").to_string());
        }
        v
    }

    /// Tout à la normale : plan d'avant, minuterie annulée, anti-veille arrêtée.
    pub fn urgence(&mut self) {
        self.retablir();
        self.annuler_minuterie();
        self.arreter_anti_veille();
    }

    pub fn cli(&mut self, args: &[String]) -> Option<Result<String, String>> {
        let a = args.get(1).map(String::as_str);
        Some(match args.first()?.as_str() {
            "--alimentation" => match a {
                Some(p) if norm(p) == "retablir" => Ok(self.retablir().unwrap_or_else(|| tr!("Rien à rétablir").to_string())),
                Some(p) => self.activer(p),
                None => usage("--alimentation <nom|retablir>"),
            },
            "--veille-dans" => match a {
                Some(m) => minutes(m).map(|m| self.minuterie(m)),
                None => usage("--veille-dans <min>"),
            },
            "--veille-a" => match a {
                Some(h) => self.minuterie_a(h),
                None => usage("--veille-a <HH:MM>"),
            },
            "--veille-fin-video" => Ok(self.minuterie_video()),
            "--annuler-veille" => Ok(self.annuler_minuterie().unwrap_or_else(|| tr!("Aucune").to_string())),
            "--anti-veille" => match a {
                Some("oui" | "yes") => Ok(self.anti_veille(None)),
                Some("non" | "no") => Ok(self.arreter_anti_veille().unwrap_or_else(|| tr!("Déjà coupée").to_string())),
                Some(m) => minutes(m).map(|m| self.anti_veille(Some(m))),
                None => usage("--anti-veille <min|oui|non>"),
            },
            _ => return None,
        })
    }

    /// Prochain réveil utile ; `None` quand rien n'est armé (aucun sondage au repos).
    pub fn tick(&mut self) -> Option<Duration> {
        let now = self.sys.maintenant();
        let a = self.tick_minuterie(now);
        let b = self.tick_cafe(now);
        self.appliquer_eveil();
        [a, b].into_iter().flatten().min()
    }

    pub fn flush(&mut self) {
        if std::mem::take(&mut self.sale)
            && let Err(e) = stockage::sauver("energie", &self.r) {
                avis::erreur(e);
            }
    }

    // --- onglet -------------------------------------------------------------------------------

    pub fn ui(&mut self, ui: &mut egui::Ui, pal: &Colors) {
        let l = ui.available_width().min(720.0);
        ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
        let avant = self.r.clone();
        let now = self.sys.maintenant();
        let mut act = vec![];
        let (plans, actif) = self.lire();

        crate::dessin::section(ui, |_| ());
        socle::ui::section_header(ui, pal, tr!("ALIMENTATION"));
        for (g, n) in &plans {
            if ui.add_sized([l, crate::dessin::haut(ui, 30.0)], Button::selectable(actif.as_deref() == Some(g), n)).clicked() && actif.as_deref() != Some(g) {
                act.push(Action::Plan(g.clone()));
            }
        }
        if plans.is_empty() {
            ui.label(RichText::new(tr!("Aucun")).color(pal.muted));
        }
        if (self.avant.is_some() || self.origine.is_some()) && ui.button(tr!("Rétablir")).on_hover_text(tr!("Rétablir")).clicked() {
            act.push(Action::Retablir);
        }

        crate::dessin::section(ui, |_| ());
        socle::ui::section_header(ui, pal, tr!("MISE EN VEILLE"));
        ui.horizontal(|ui| {
            for m in [30, 60, 90] {
                if ui.button(tr!("{n} min", n = m)).on_hover_text(tr!("Veille dans {n} min", n = m)).clicked() {
                    act.push(Action::Dans(m));
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr!("Veille à")).color(pal.muted));
            ui.add(egui::TextEdit::singleline(&mut self.r.heure).desired_width(76.0 * crate::dessin::texte(ui)).hint_text("HH:MM"));
            if ui.button(tr!("Programmer")).clicked() {
                act.push(Action::A);
            }
            if ui.button(tr!("Fin de la vidéo")).clicked() {
                act.push(Action::Video);
            }
        });
        let etat = match &self.min {
            Minuterie::Aucune => None,
            Minuterie::Heure { fin, quand } => Some(tr!("Veille à {t} ({r})", t = quand, r = duree(fin.saturating_duration_since(now)))),
            Minuterie::Video { vu: false, .. } => Some(tr!("En attente d'une vidéo").to_string()),
            Minuterie::Video { .. } => Some(tr!("Veille en fin de vidéo").to_string()),
        };
        if let Some(t) = etat {
            ui.horizontal(|ui| {
                ui.label(RichText::new(t).color(pal.live));
                if ui.button(tr!("Annuler")).clicked() {
                    act.push(Action::Annuler);
                }
            });
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }

        crate::dessin::section(ui, |_| ());
        socle::ui::section_header(ui, pal, tr!("ANTI-VEILLE"));
        ui.horizontal(|ui| {
            ui.add(egui::DragValue::new(&mut self.r.cafe_min).range(1..=1440).suffix(" min"));
            if ui.button(tr!("Démarrer")).on_hover_text(tr!("Empêche la mise en veille")).clicked() {
                act.push(Action::Cafe(Some(self.r.cafe_min)));
            }
            if ui.button(tr!("Toujours")).clicked() {
                act.push(Action::Cafe(None));
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr!("Tant que")).color(pal.muted)).on_hover_text(tr!("Tant que ce programme tourne"));
            ui.add(egui::TextEdit::singleline(&mut self.r.exe).desired_width(160.0).hint_text("game.exe"));
            if ui.button(tr!("Surveiller")).clicked() {
                act.push(Action::CafeExe);
            }
        });
        ui.checkbox(&mut self.r.ecran, tr!("Garder l'écran allumé"));
        let etat = match &self.cafe {
            Cafe::Non => None,
            Cafe::Jusque(fin) => Some(tr!("Encore {r}", r = duree(fin.saturating_duration_since(now)))),
            Cafe::Exe(e, _) => Some(tr!("Active avec {e}", e = e)),
            Cafe::Toujours => Some(tr!("Active").to_string()),
        };
        if let Some(t) = etat {
            ui.horizontal(|ui| {
                ui.label(RichText::new(t).color(pal.live));
                if ui.button(tr!("Arrêter")).clicked() {
                    act.push(Action::CafeStop);
                }
            });
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }

        for a in act {
            let r = match a {
                Action::Plan(g) => self.activer(&g),
                Action::Retablir => Ok(self.retablir().unwrap_or_else(|| tr!("Rien à rétablir").to_string())),
                Action::Dans(m) => Ok(self.minuterie(m)),
                Action::A => self.minuterie_a(&self.r.heure.clone()),
                Action::Video => Ok(self.minuterie_video()),
                Action::Annuler => Ok(self.annuler_minuterie().unwrap_or_default()),
                Action::Cafe(m) => Ok(self.anti_veille(m)),
                Action::CafeExe => self.anti_veille_exe(&self.r.exe.clone()),
                Action::CafeStop => Ok(self.arreter_anti_veille().unwrap_or_default()),
            };
            match r {
                Ok(t) => avis::info(t),
                Err(e) => avis::erreur(e),
            }
        }
        self.appliquer_eveil();
        self.sale |= self.r != avant;
    }
}

// --- faux système (mode test et essais) --------------------------------------------------------

/// État du faux Windows ; les champs lus seulement par les tests ne comptent pas comme morts.
#[allow(dead_code)]
struct Etat {
    plans: Vec<(String, String)>,
    actif: String,
    base: Instant,
    /// secondes écoulées depuis `base`
    ecoule: Duration,
    /// heure locale à `base`, en secondes depuis minuit
    h0: u64,
    media: Option<bool>,
    procs: Vec<String>,
    eveils: Vec<Option<bool>>,
    alerte: Option<String>,
    clic: bool,
    veilles: u32,
}

struct Faux {
    e: std::sync::Arc<std::sync::Mutex<Etat>>,
}

impl Faux {
    fn demo() -> Self {
        let p = |g: &str, n: &str| (g.to_string(), n.to_string());
        let plans = vec![p(ALIAS[1].1, "Balanced"), p(ALIAS[0].1, "High performance"), p(ALIAS[2].1, "Power saver")];
        let e = Etat { actif: plans[0].0.clone(), plans, base: Instant::now(), ecoule: Duration::ZERO, h0: 23 * 3600 + 30 * 60, media: None, procs: vec![], eveils: vec![], alerte: None, clic: false, veilles: 0 };
        Faux { e: std::sync::Arc::new(std::sync::Mutex::new(e)) }
    }
    fn etat(&self) -> std::sync::MutexGuard<'_, Etat> {
        self.e.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Systeme for Faux {
    fn plans(&self) -> Vec<(String, String)> {
        self.etat().plans.clone()
    }
    fn actif(&self) -> Option<String> {
        Some(self.etat().actif.clone())
    }
    fn activer(&mut self, guid: &str) -> Result<(), String> {
        let mut e = self.etat();
        if !e.plans.iter().any(|p| p.0 == guid) {
            return Err(guid.to_string());
        }
        e.actif = guid.to_string();
        Ok(())
    }
    fn maintenant(&self) -> Instant {
        let e = self.etat();
        e.base + e.ecoule
    }
    fn heure(&self) -> (u32, u32, u32) {
        let e = self.etat();
        let t = (e.h0 + e.ecoule.as_secs()) % 86400;
        ((t / 3600) as u32, (t % 3600 / 60) as u32, (t % 60) as u32)
    }
    fn media(&mut self) -> Option<bool> {
        self.etat().media
    }
    fn processus(&self, exe: &str) -> bool {
        self.etat().procs.iter().any(|p| p.eq_ignore_ascii_case(exe))
    }
    fn eveil(&mut self, etat: Option<bool>) {
        self.etat().eveils.push(etat);
    }
    fn alerte(&mut self, texte: Option<String>) {
        self.etat().alerte = texte;
    }
    fn clic(&mut self) -> bool {
        std::mem::take(&mut self.etat().clic)
    }
    fn veille(&mut self) {
        self.etat().veilles += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    type E = Arc<Mutex<Etat>>;

    fn module() -> (Module, E) {
        let f = Faux::demo();
        let e = f.e.clone();
        (Module::avec(Box::new(f), Reglages::default()), e)
    }

    /// Fait avancer l'horloge puis le module, comme le ferait la boucle de l'appli.
    fn avancer(m: &mut Module, e: &E, s: u64) -> Option<Duration> {
        e.lock().unwrap().ecoule += Duration::from_secs(s);
        m.tick()
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn alias_et_noms() {
        let (mut m, _) = module();
        assert!(m.activer("PERFORMANCES ÉLEVÉES").is_ok());
        assert_eq!(m.plan_actif().as_deref(), Some("High performance"));
        assert!(m.activer("high performance").is_ok());
        assert!(m.activer("equilibre").is_ok());
        assert_eq!(m.plan_actif().as_deref(), Some("Balanced"));
        assert!(m.activer("{A1841308-3541-4FAB-BC81-F71556F20B4A}").is_ok());
        assert_eq!(m.plan_actif().as_deref(), Some("Power saver"));
        assert!(m.activer("saver").is_ok());
        // alias connu mais plan absent de la machine, ou nom inconnu
        assert!(m.activer("Ultimate Performance").is_err());
        assert!(m.activer("n'importe quoi").is_err());
    }

    #[test]
    fn activer_et_retablir() {
        let (mut m, _) = module();
        assert!(m.retablir().is_none());
        m.activer("performances élevées").unwrap();
        // un second changement garde le tout premier plan
        m.activer("économie d'énergie").unwrap();
        assert!(m.retablir().is_some());
        assert_eq!(m.plan_actif().as_deref(), Some("Balanced"));
        assert!(m.retablir().is_none());
        // déjà actif : rien à rétablir
        m.activer("balanced").unwrap();
        assert!(m.retablir().is_none());
    }

    /// La fin d'un jeu ou d'une scène rend le plan choisi, pas le tout premier.
    #[test]
    fn plan_choisi_rendu_apres_un_jeu() {
        let (mut m, _) = module();
        m.activer("économie d'énergie").unwrap();
        m.activer_pour("performances élevées").unwrap();
        m.activer_pour("performances élevées").unwrap();
        m.rendre();
        assert_eq!(m.plan_actif().as_deref(), Some("Power saver"));
        // choisi pendant le jeu : il reste après
        m.activer_pour("performances élevées").unwrap();
        m.activer("balanced").unwrap();
        m.rendre();
        assert_eq!(m.plan_actif().as_deref(), Some("Balanced"));
        m.activer_pour("performances élevées").unwrap();
        m.urgence();
        assert_eq!(m.plan_actif().as_deref(), Some("Balanced"));
    }

    /// Mis en veille à la main avant l'heure ; au réveil, le PC ne se rendort pas.
    #[test]
    fn minuterie_passee_pendant_la_veille() {
        let (mut m, e) = module();
        for prevenu in [false, true] {
            m.minuterie(30);
            m.tick();
            e.lock().unwrap().ecoule += Duration::from_secs(8 * 3600);
            if prevenu {
                m.reveil();
            }
            assert!(m.tick().is_none());
            assert!(m.veille().is_empty(), "minuterie oubliée");
        }
        // endormi pendant l'alerte des 60 s
        m.minuterie(1);
        m.tick();
        avancer(&mut m, &e, 3600);
        // la fin d'une vidéo d'hier ne compte plus
        m.minuterie_video();
        m.tick();
        m.reveil();
        assert!(m.tick().is_none());
        assert_eq!(e.lock().unwrap().veilles, 0);
        // encore loin : la minuterie tient
        m.minuterie(90);
        m.reveil();
        assert!(m.tick().is_some());
    }

    /// Une scène ne perd ni l'anti-veille ni la minuterie de l'utilisateur.
    #[test]
    fn scene_rend_minuterie_et_anti_veille() {
        let (mut m, e) = module();
        m.anti_veille(None);
        m.minuterie(90);
        m.debut_scene(true, true);
        m.minuterie_scene(30);
        m.anti_veille_scene(None);
        m.fin_scene(true, true);
        assert!(m.anti_veille_active());
        assert_eq!(m.tick(), Some(Duration::from_secs(89 * 60)));
        // changée pendant la scène : c'est ce dernier choix qui reste
        m.debut_scene(true, true);
        m.minuterie_scene(30);
        m.arreter_anti_veille();
        m.minuterie(45);
        m.fin_scene(true, true);
        assert!(!m.anti_veille_active());
        assert_eq!(m.tick(), Some(Duration::from_secs(44 * 60)));
        // heure passée pendant la scène : pas de veille surprise
        m.debut_scene(true, false);
        m.minuterie_scene(120);
        e.lock().unwrap().ecoule += Duration::from_secs(60 * 60);
        m.fin_scene(true, false);
        assert!(m.tick().is_none());
        assert_eq!(e.lock().unwrap().veilles, 0);
    }

    #[test]
    fn minuterie_alerte_puis_veille() {
        let (mut m, e) = module();
        m.minuterie(30);
        assert!(m.resume().contains("00:00"));
        // avant l'alerte : réveil à 29 min, rien d'affiché
        let t = m.tick().unwrap();
        assert_eq!(t, Duration::from_secs(29 * 60));
        assert!(e.lock().unwrap().alerte.is_none());
        avancer(&mut m, &e, 29 * 60 + 1);
        assert!(e.lock().unwrap().alerte.as_deref().unwrap().contains("59"));
        avancer(&mut m, &e, 30);
        assert!(e.lock().unwrap().alerte.as_deref().unwrap().contains("29"));
        assert_eq!(e.lock().unwrap().veilles, 0);
        assert!(avancer(&mut m, &e, 30).is_none());
        assert_eq!(e.lock().unwrap().veilles, 1);
        assert!(e.lock().unwrap().alerte.is_none());
        assert!(m.tick().is_none());
    }

    #[test]
    fn clic_annule() {
        let (mut m, e) = module();
        m.minuterie(1);
        m.tick();
        assert!(e.lock().unwrap().alerte.is_some());
        e.lock().unwrap().clic = true;
        assert!(m.tick().is_none());
        assert!(e.lock().unwrap().alerte.is_none());
        avancer(&mut m, &e, 120);
        assert_eq!(e.lock().unwrap().veilles, 0);
        assert!(m.annuler_minuterie().is_none());
    }

    #[test]
    fn heure_demain_et_annuler() {
        let (mut m, e) = module();
        // il est 23:30 : 00:15 tombe demain, dans 45 min
        m.minuterie_a("0:15").unwrap();
        assert_eq!(m.tick().unwrap(), Duration::from_secs(44 * 60));
        assert!(m.resume().ends_with("veille à 00:15"));
        assert!(m.minuterie_a("25:00").is_err());
        assert!(m.minuterie_a("abc").is_err());
        assert!(m.annuler_minuterie().is_some());
        assert!(m.tick().is_none());
        assert_eq!(e.lock().unwrap().veilles, 0);
    }

    #[test]
    fn fin_de_video() {
        let (mut m, e) = module();
        m.minuterie_video();
        // pas de lecture vue : on attend, sondage toutes les 5 s
        assert_eq!(m.tick(), Some(SONDAGE_MEDIA));
        e.lock().unwrap().media = Some(false);
        for _ in 0..10 {
            avancer(&mut m, &e, 5);
        }
        assert!(e.lock().unwrap().alerte.is_none());
        e.lock().unwrap().media = Some(true);
        avancer(&mut m, &e, 5);
        e.lock().unwrap().media = Some(false);
        avancer(&mut m, &e, 5);
        avancer(&mut m, &e, 15);
        assert!(e.lock().unwrap().alerte.is_none());
        avancer(&mut m, &e, 5);
        assert!(e.lock().unwrap().alerte.is_some());
        avancer(&mut m, &e, 61);
        assert_eq!(e.lock().unwrap().veilles, 1);
    }

    #[test]
    fn anti_veille() {
        let (mut m, e) = module();
        assert!(m.tick().is_none());
        m.anti_veille(Some(2));
        assert_eq!(e.lock().unwrap().eveils, [Some(false)]);
        assert_eq!(m.tick(), Some(Duration::from_secs(120)));
        m.r.ecran = true;
        m.tick();
        assert_eq!(e.lock().unwrap().eveils.last(), Some(&Some(true)));
        avancer(&mut m, &e, 121);
        assert_eq!(e.lock().unwrap().eveils.last(), Some(&None));
        assert!(m.tick().is_none());

        // tant qu'un exe tourne
        assert!(m.anti_veille_exe("jeu.exe").is_err());
        e.lock().unwrap().procs.push("Jeu.exe".into());
        assert!(m.anti_veille_exe("C:\\jeux\\jeu.exe").is_ok());
        assert_eq!(m.tick(), Some(SONDAGE_EXE));
        avancer(&mut m, &e, 31);
        assert!(m.resume().contains("anti-veille"));
        e.lock().unwrap().procs.clear();
        avancer(&mut m, &e, 31);
        assert_eq!(e.lock().unwrap().eveils.last(), Some(&None));
        assert!(!m.resume().contains("anti-veille"));
    }

    #[test]
    fn urgence_remet_tout() {
        let (mut m, e) = module();
        m.activer("performances élevées").unwrap();
        m.minuterie(10);
        m.anti_veille(None);
        m.urgence();
        assert_eq!(m.plan_actif().as_deref(), Some("Balanced"));
        assert!(m.tick().is_none());
        assert_eq!(e.lock().unwrap().eveils.last(), Some(&None));
        assert_eq!(m.resume(), "Balanced");
    }

    #[test]
    fn ligne_de_commande() {
        let (mut m, e) = module();
        assert!(m.cli(&s(&["--autre"])).is_none());
        assert!(m.cli(&s(&["--alimentation", "balanced"])).unwrap().is_ok());
        assert!(m.cli(&s(&["--alimentation", "économie d'énergie"])).unwrap().is_ok());
        assert!(m.cli(&s(&["--alimentation", "retablir"])).unwrap().is_ok());
        assert_eq!(m.plan_actif().as_deref(), Some("Balanced"));
        assert!(m.cli(&s(&["--alimentation", "zzz"])).unwrap().is_err());
        assert!(m.cli(&s(&["--alimentation"])).unwrap().is_err());
        assert!(m.cli(&s(&["--veille-dans", "0"])).unwrap().is_err());
        assert!(m.cli(&s(&["--veille-dans", "20"])).unwrap().is_ok());
        assert!(m.cli(&s(&["--veille-a", "07:30"])).unwrap().is_ok());
        assert!(m.cli(&s(&["--veille-a", "x"])).unwrap().is_err());
        assert!(m.cli(&s(&["--veille-fin-video"])).unwrap().is_ok());
        assert!(m.cli(&s(&["--annuler-veille"])).unwrap().is_ok());
        assert!(m.cli(&s(&["--anti-veille", "oui"])).unwrap().is_ok());
        assert!(m.cli(&s(&["--anti-veille", "non"])).unwrap().is_ok());
        assert!(m.cli(&s(&["--anti-veille", "15"])).unwrap().is_ok());
        assert!(m.cli(&s(&["--anti-veille", "x"])).unwrap().is_err());
        assert_eq!(e.lock().unwrap().veilles, 0);
    }

    #[test]
    fn reglages_enregistres() {
        let (mut m, _) = module();
        m.r.ecran = true;
        m.r.cafe_min = 45;
        m.sale = true;
        m.flush();
        let r: Reglages = stockage::charger("energie");
        assert!(r.ecran && r.cafe_min == 45);
        m.r = Reglages::default();
        m.sale = true;
        m.flush();
    }

    /// Lecture seule du vrai système : lister les plans (aucun changement).
    #[test]
    fn vrais_plans_en_lecture_seule() {
        use super::win::Win;
        let w = Win;
        let plans = w.plans();
        if let Some(a) = w.actif() {
            assert!(plans.iter().any(|p| p.0 == a) || plans.is_empty());
        }
        assert!(plans.iter().all(|p| p.0.len() == 36 && !p.1.is_empty()));
    }
}
