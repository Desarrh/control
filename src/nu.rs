//! Scène « Windows nu » : ferme une liste d'applis, puis le bureau (barre des tâches, fond), pour
//! rendre leur mémoire à ce qui reste. « Rétablir » relance tout.
//!
//! Le retour passe avant tout :
//! - `nu-etat.json` est écrit sur le disque avant la première fermeture ; sans lui, rien n'est fermé ;
//! - le raccourci global agit depuis le fil de l'icône, même si l'interface est bloquée ;
//! - un veilleur (`Control.exe --veilleur <pid>`) relance Control s'il s'arrête sans prévenir, et
//!   rouvre le bureau lui-même si Control ne tient pas ;
//! - l'ancien Explorateur, resté ouvert sans barre, est arrêté d'abord : tant qu'il est là, en lancer
//!   un autre n'ouvre qu'un dossier ;
//! - si la barre des tâches ne revient pas, on réessaie ; après trois échecs, l'état est gardé ;
//! - la première fois, tout revient seul au bout de 30 s sans réponse.
//!
//! Rien n'est changé dans Windows : un redémarrage remet tout.

pub mod panneau;
mod win;

pub use panneau::Geste;
use serde::{Deserialize, Serialize};
use socle::tr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const RACCOURCI: &str = "Ctrl+Alt+B";
const PAS: Duration = Duration::from_millis(200);
/// réponse d'une appli à qui l'on demande de se fermer
const ATTENTE_APPLI: Duration = Duration::from_secs(6);
/// fenêtre fermée, programme encore là : il finit peut-être d'enregistrer
const ATTENTE_FIN: Duration = Duration::from_secs(15);
const ATTENTE_BUREAU: Duration = Duration::from_secs(5);
/// Windows relance le bureau lui-même, en moins de 8 s (vu le 23/12/2026)
const ATTENTE_RETOUR: Duration = Duration::from_secs(8);
/// un bureau est en train de s'ouvrir sur un PC chargé : ni l'arrêter, ni en lancer un autre
const ATTENTE_LENTE: Duration = Duration::from_secs(30);
const ESSAIS: u32 = 3;
/// avant de relancer les applis, le bureau finit de s'installer
const PAUSE_APPLIS: Duration = Duration::from_millis(2500);
/// première fois : retour automatique sans réponse
const PREMIERE_FOIS: u32 = 30;
/// arrêts imprévus de Control au-delà desquels le veilleur rouvre le bureau lui-même
const RELANCES: u32 = 2;

/// Un travail peut y tourner : jamais fermés, ni eux ni le programme qui les a lancés.
const TRAVAIL: [&str; 8] = ["claude", "codex*", "agy", "cargo", "rustc", "godot*", "blender*", "syncthing"];

/// Jamais fermés non plus, quoi que disent les réglages.
const GARDES: [&str; 53] = [
    "chatgpt*", "steam", "steamwebhelper", "steamservice",
    // terminaux et langages
    "windowsterminal", "openconsole", "conhost", "cmd", "powershell", "pwsh", "bash", "sh", "mintty", "git", "ssh*", "wsl*", "node", "python*", "uv",
    // luminosité de l'écran
    "twinkle tray*", "twinkletray*", "monitorian*",
    // Copper
    "copper*", "control*", "centre", "tube", "files", "launcher", "viewer", "clip", "recap", "tasks", "lookout",
    // Windows
    "explorer", "sihost", "dwm", "csrss", "winlogon", "wininit", "services", "lsass", "svchost", "smss", "system", "fontdrvhost", "taskhostw", "taskmgr", "ctfmon", "msmpeng", "securityhealth*", "vmmem*", "vmwp", "audiodg",
];

/// Le motif (`nom` ou `début*`) désigne-t-il ce programme ?
fn colle(motif: &str, cle: &str) -> bool {
    let m = motif.trim_end_matches('?').trim().to_lowercase();
    match m.strip_suffix('*') {
        Some(debut) => !debut.is_empty() && cle.starts_with(debut),
        None => !m.is_empty() && m == cle,
    }
}

fn protege(cle: &str) -> bool {
    TRAVAIL.iter().chain(&GARDES).any(|m| colle(m, cle))
}

// --- réglages -----------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reglages {
    /// applis à fermer : nom de l'exe, `*` à la fin = « commence par », `?` à la fin = jamais de force
    pub fermer: Vec<String>,
    /// jamais fermées, même si `fermer` les désigne
    pub garder: Vec<String>,
    /// relancées par « Rétablir » si elles tournaient
    pub relancer: Vec<String>,
    /// boutons : (nom, chemin) ; les applis Copper installées sont trouvées toutes seules
    pub applis: Vec<(String, String)>,
    /// raccourci global de « Rétablir », pris seulement pendant la scène
    pub raccourci: String,
    /// commandes de « Je m'en vais » : au départ, au retour (vides : pas de case)
    pub absent: String,
    pub present: String,
    /// un retour complet a déjà réussi : plus de retour automatique
    pub confirme: bool,
}

impl Default for Reglages {
    fn default() -> Self {
        // lanceurs de jeux et de mises à jour : rien à y perdre
        let fermer = ["battle.net", "eadesktop", "galaxyclient", "upc", "ubisoftconnect"].map(String::from).to_vec();
        Reglages { fermer, garder: vec![], relancer: vec![], applis: vec![], raccourci: RACCOURCI.into(), absent: String::new(), present: String::new(), confirme: false }
    }
}

impl Reglages {
    fn choisi(&self, cle: &str) -> bool {
        self.fermer.iter().any(|m| colle(m, cle)) && !self.garder.iter().any(|m| colle(m, cle))
    }
    fn doux(&self, cle: &str) -> bool {
        self.fermer.iter().any(|m| m.trim_end().ends_with('?') && colle(m, cle))
    }
    fn revient(&self, cle: &str) -> bool {
        self.relancer.iter().any(|m| colle(m, cle))
    }
    fn choisir(&mut self, cle: &str, oui: bool) {
        if oui {
            self.garder.retain(|m| !colle(m, cle));
            if !self.fermer.iter().any(|m| colle(m, cle)) {
                self.fermer.push(cle.into());
            }
        } else {
            self.fermer.retain(|m| m.trim_end_matches('?').to_lowercase() != cle);
            // désignée par un « début* » : gardée à part, les autres restent choisies
            if self.fermer.iter().any(|m| colle(m, cle)) {
                self.garder.push(cle.into());
            }
        }
    }
    fn revenir(&mut self, cle: &str, oui: bool) {
        self.relancer.retain(|m| !colle(m, cle));
        if oui {
            self.relancer.push(cle.into());
        }
    }
}

// --- système ------------------------------------------------------------------------------------

/// Les processus d'un même programme.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Programme {
    pub cle: String,
    pub nom: String,
    pub exe: String,
    pub pids: Vec<u32>,
    /// octets rendus s'il se ferme
    pub memoire: u64,
    /// une de ses fenêtres est visible
    pub fenetre: bool,
    /// un travail (IA, compilation…) tourne dedans
    pub travail: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fenetre {
    pub id: isize,
    pub titre: String,
}

/// Où en est un programme à qui l'on a demandé de se fermer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reste {
    Rien,
    /// il tourne sans fenêtre
    Cache,
    /// une fenêtre est ouverte (« Enregistrer ? » par exemple)
    Fenetre,
}

pub trait Systeme: Send + Sync {
    /// Programmes de la session, sans ceux de Windows.
    fn programmes(&self) -> Vec<Programme>;
    fn demander_fermeture(&self, p: &Programme);
    /// Où en est chacun, lu en une fois.
    fn restes(&self, v: &[&Programme]) -> Vec<Reste>;
    /// Arrête un programme sans fenêtre visible. Faux si Windows refuse.
    fn arreter(&self, p: &Programme) -> bool;
    /// Commande qui le relancera comme au démarrage de Windows.
    fn commande(&self, p: &Programme) -> String;
    fn lancer(&self, commande: &str) -> Result<(), String>;
    /// La barre des tâches est là.
    fn bureau(&self) -> bool;
    fn memoire_bureau(&self) -> u64;
    /// L'Explorateur copie ou déplace des fichiers.
    fn copie(&self) -> bool;
    fn fermer_bureau(&self);
    /// Le processus de la barre des tâches, à reconnaître au retour.
    fn processus_bureau(&self) -> Option<Ancien>;
    /// Arrête l'Explorateur resté ouvert sans barre : `ancien`, ou, s'il n'a pas été noté, celui qui
    /// n'a pas de fenêtre ; `tous` : ses dossiers ouverts aussi. Windows relance alors le bureau.
    /// Vrai si un processus a été arrêté. Rien si la barre est là.
    fn finir_ancien(&self, ancien: Option<Ancien>, tous: bool) -> bool;
    /// Un autre Explorateur que `ancien` est en train de devenir le bureau.
    fn bureau_en_route(&self, ancien: Option<Ancien>) -> bool;
    /// `essai` : 0, puis 1, 2 si la barre n'est pas revenue.
    fn ouvrir_bureau(&self, essai: u32) -> Result<(), String>;
    /// Lance le veilleur de ce processus.
    fn veiller(&self);
    fn fenetres(&self) -> Vec<Fenetre>;
    fn activer(&self, f: isize);
    /// Chemin d'une appli Copper installée ou ouverte.
    fn appli(&self, nom: &str) -> Option<String>;
    /// (libre, totale) en octets
    fn memoire(&self) -> (u64, u64);
    fn attendre(&self, d: Duration);
    /// Secondes depuis 1970 : maintenant, et au démarrage de Windows.
    fn heure(&self) -> i64;
    fn demarrage(&self) -> i64;
}

// --- état sur disque ----------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Relance {
    pub cle: String,
    pub commande: String,
}

/// Un processus, reconnu même si Windows redonne son numéro à un autre.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ancien {
    pub pid: u32,
    /// date de création (FILETIME)
    pub cree: u64,
}

/// `nu-etat.json` : ce que « Rétablir » doit refaire, même lancé par un autre Control.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Etat {
    pub depuis: i64,
    /// l'Explorateur qui tenait le bureau : il reste ouvert sans barre, et empêche le suivant de la
    /// reprendre
    pub ancien: Option<Ancien>,
    pub relancer: Vec<Relance>,
    /// commande de retour de « Je m'en vais »
    pub present: String,
    /// mémoire libre avant la fermeture
    pub libre: u64,
    /// Control relancé par le veilleur, sans que l'utilisateur ait répondu depuis
    pub relances: u32,
}

/// L'état noté, s'il y en a un. Un fichier abîmé vaut un état vide : le bureau reste à rouvrir.
fn lire_etat(f: &std::path::Path) -> Option<Etat> {
    let b = std::fs::read(f).ok()?;
    Some(serde_json::from_slice(&b).unwrap_or_default())
}

fn ecrire_etat(f: &std::path::Path, e: &Etat) -> Result<(), String> {
    let j = serde_json::to_vec_pretty(e).map_err(|e| e.to_string())?;
    socle::paths::write_atomic(f, &j)?;
    // relu : ce qui compte est ce que le prochain Control y trouvera
    if lire_etat(f).as_ref() == Some(e) { Ok(()) } else { Err(tr!("état non relu").into()) }
}

// --- moteur -------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Repos,
    Fermeture,
    Active,
    Retour,
    /// la barre n'est pas revenue : « Réessayer »
    Echec,
    /// Control vient de démarrer et trouve le bureau fermé
    Reprise,
}

/// Ce que la fenêtre montre.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Vue {
    pub phase: Phase,
    pub etat: Etat,
    /// applis traitées, sur le total
    pub avance: (usize, usize),
    /// applis restées ouvertes
    pub restes: Vec<String>,
    /// le bureau n'a pas été fermé : une copie de fichiers est en cours
    pub copie: bool,
    /// secondes avant le retour automatique
    pub limite: Option<u32>,
    pub essai: u32,
    pub erreur: String,
    /// retours complets réussis depuis le démarrage
    pub retours: u32,
    /// retour sans fenêtre : le bureau est là, il reste des applis à relancer
    pub discret: bool,
}

/// Ce que l'aperçu a fait accepter.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    /// (programme, jamais de force, à relancer au retour)
    pub programmes: Vec<(Programme, bool, bool)>,
    pub bureau: bool,
    /// commandes de « Je m'en vais »
    pub absent: Option<(String, String)>,
    /// retour automatique sans réponse
    pub premiere_fois: bool,
}

pub struct Moteur {
    pub sys: Box<dyn Systeme>,
    fichier: PathBuf,
    vue: Mutex<Vue>,
    /// un retour est demandé : la fermeture en cours s'arrête là
    annuler: AtomicBool,
    /// une seule fermeture ou un seul retour à la fois
    travail: Mutex<()>,
}

static MOTEUR: OnceLock<Arc<Moteur>> = OnceLock::new();

/// Raccourci « Rétablir » ou « Urgence » : agit depuis le fil de l'icône, sans l'interface.
pub fn urgence() {
    if let Some(m) = MOTEUR.get() {
        m.retablir_a_part();
    }
}

impl Moteur {
    pub fn new(sys: Box<dyn Systeme>, fichier: PathBuf) -> Arc<Self> {
        Arc::new(Moteur { sys, fichier, vue: Mutex::default(), annuler: AtomicBool::new(false), travail: Mutex::new(()) })
    }

    pub fn vue(&self) -> Vue {
        self.vue.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn poser(&self, f: impl FnOnce(&mut Vue)) {
        f(&mut self.vue.lock().unwrap_or_else(|e| e.into_inner()));
        crate::tray::send(crate::tray::Event::Nu);
    }

    pub fn actif(&self) -> bool {
        self.vue().phase != Phase::Repos
    }

    /// Attend que `f` soit vrai, `max` au plus.
    fn jusqua(&self, max: Duration, mut f: impl FnMut(Duration) -> bool) -> bool {
        let mut t = Duration::ZERO;
        loop {
            if f(t) {
                return true;
            }
            if t >= max {
                return false;
            }
            self.sys.attendre(PAS);
            t += PAS;
        }
    }

    // --- fermeture

    pub fn lancer(self: &Arc<Self>, plan: Plan) {
        if self.actif() {
            return;
        }
        self.annuler.store(false, Ordering::SeqCst);
        self.poser(|v| *v = Vue { phase: Phase::Fermeture, avance: (0, plan.programmes.len()), retours: v.retours, ..Default::default() });
        let m = self.clone();
        let lance = std::thread::Builder::new().name("windows-nu".into()).spawn(move || {
            // un plantage ici ne doit pas laisser le bureau fermé
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| m.fermer(&plan))).is_err() {
                m.retablir();
            }
        });
        if lance.is_err() {
            self.poser(|v| v.phase = Phase::Repos);
        }
    }

    /// Ferme les applis puis le bureau. Rien n'est fermé tant que l'état n'est pas sur le disque.
    pub fn fermer(&self, plan: &Plan) {
        {
            let _un = self.travail.lock().unwrap_or_else(|e| e.into_inner());
            if self.annule() {
                return;
            }
            let mut etat = Etat {
                depuis: self.sys.heure(),
                ancien: self.sys.processus_bureau(),
                relancer: plan.programmes.iter().filter(|p| p.2).map(|(p, ..)| Relance { cle: p.cle.clone(), commande: self.sys.commande(p) }).collect(),
                present: plan.absent.as_ref().map(|a| a.1.clone()).unwrap_or_default(),
                libre: self.sys.memoire().0,
                relances: 0,
            };
            if let Err(e) = ecrire_etat(&self.fichier, &etat) {
                let _ = std::fs::remove_file(&self.fichier);
                return self.poser(|v| *v = Vue { erreur: tr!("Rien n'a été fermé : {e}", e = e), retours: v.retours, ..Default::default() });
            }
            self.poser(|v| v.etat = etat.clone());
            self.sys.veiller();
            if let Some((depart, _)) = &plan.absent {
                let _ = self.sys.lancer(depart);
            }
            let restes = self.fermer_applis(plan);
            if self.annule() {
                return;
            }
            // ce qui est resté ouvert n'est pas à relancer
            etat.relancer.retain(|r| !restes.iter().any(|(c, _)| *c == r.cle));
            let _ = ecrire_etat(&self.fichier, &etat);
            let copie = plan.bureau && self.sys.copie();
            if plan.bureau && !copie && self.sys.bureau() {
                self.sys.fermer_bureau();
                self.jusqua(ATTENTE_BUREAU, |_| !self.sys.bureau() || self.annule());
            }
            if self.annule() {
                return;
            }
            self.poser(|v| {
                v.phase = Phase::Active;
                v.etat = etat;
                v.copie = copie;
                v.restes = restes.into_iter().map(|(_, n)| n).collect();
                v.limite = plan.premiere_fois.then_some(PREMIERE_FOIS);
            });
        }
        if plan.premiere_fois && self.compter() {
            self.retablir();
        }
    }

    fn annule(&self) -> bool {
        self.annuler.load(Ordering::SeqCst)
    }

    /// Compte à rebours de la première fois. Vrai si personne n'a répondu.
    fn compter(&self) -> bool {
        for s in (0..PREMIERE_FOIS).rev() {
            if self.jusqua(Duration::from_millis(800), |_| self.annule() || self.vue().limite.is_none()) {
                return false;
            }
            self.sys.attendre(PAS);
            self.poser(|v| v.limite = v.limite.map(|_| s));
        }
        !self.annule() && self.vue().limite.is_some()
    }

    /// Demande à chaque appli de se fermer, attend, et n'arrête que celles qui tournent sans aucune
    /// fenêtre. Renvoie celles qui restent : (clé, nom).
    fn fermer_applis(&self, plan: &Plan) -> Vec<(String, String)> {
        for (p, ..) in &plan.programmes {
            if self.annule() {
                return vec![];
            }
            self.sys.demander_fermeture(p);
        }
        let tous: Vec<&Programme> = plan.programmes.iter().map(|p| &p.0).collect();
        let mut etats = vec![];
        self.jusqua(ATTENTE_FIN, |t| {
            etats = self.sys.restes(&tous);
            let finis = etats.iter().filter(|e| **e == Reste::Rien).count();
            if self.vue().avance.0 != finis {
                self.poser(|v| v.avance.0 = finis);
            }
            // une fenêtre fermée dont le programme tourne encore a plus de temps : il enregistre
            let encore = |(e, (p, ..)): (&Reste, &(Programme, bool, bool))| *e != Reste::Rien && (t < ATTENTE_APPLI || (*e == Reste::Cache && p.fenetre));
            self.annule() || !etats.iter().zip(&plan.programmes).any(encore)
        });
        if self.annule() {
            return vec![];
        }
        let mut restes = vec![];
        for (e, (p, doux, _)) in etats.into_iter().zip(&plan.programmes) {
            // relu juste avant : une fenêtre a pu s'ouvrir
            let ferme = e == Reste::Rien || match self.sys.restes(&[p]).first() {
                Some(Reste::Rien) => true,
                Some(Reste::Cache) if !doux => self.sys.arreter(p),
                _ => false,
            };
            if !ferme {
                restes.push((p.cle.clone(), p.nom.clone()));
            }
        }
        self.poser(|v| v.avance.0 = v.avance.1.saturating_sub(restes.len()));
        restes
    }

    // --- retour

    pub fn retablir_a_part(self: &Arc<Self>) {
        if !self.actif() {
            return;
        }
        // tout de suite : la fermeture en cours s'arrête sans attendre ce fil
        self.annuler.store(true, Ordering::SeqCst);
        let m = self.clone();
        let lance = std::thread::Builder::new().name("windows-nu-retour".into()).spawn(move || {
            let _ = m.retablir();
        });
        if lance.is_err() {
            self.retablir();
        }
    }

    /// Rouvre le bureau, puis les applis notées. Vrai si le bureau est là. L'état reste sur le
    /// disque tant que la barre des tâches n'est pas revenue.
    pub fn retablir(&self) -> bool {
        self.annuler.store(true, Ordering::SeqCst);
        let _un = self.travail.lock().unwrap_or_else(|e| e.into_inner());
        let Some(etat) = lire_etat(&self.fichier).or_else(|| self.actif().then(|| self.vue().etat)) else { return self.sys.bureau() };
        self.poser(|v| {
            v.phase = Phase::Retour;
            v.limite = None;
            v.essai = 0;
            v.copie = false;
            v.erreur.clear();
        });
        let mut la = self.sys.bureau();
        for essai in 0..ESSAIS {
            if la {
                break;
            }
            // arrêter l'Explorateur couperait la copie : « Réessayer » quand elle est finie
            if self.sys.copie() {
                self.poser(|v| v.copie = true);
                break;
            }
            self.poser(|v| v.essai = essai + 1);
            la = self.rouvrir(etat.ancien, essai);
        }
        if !etat.present.is_empty() {
            let _ = self.sys.lancer(&etat.present);
        }
        if !la {
            self.poser(|v| v.phase = Phase::Echec);
            return false;
        }
        if !etat.relancer.is_empty() {
            self.sys.attendre(PAUSE_APPLIS);
            let la: Vec<String> = self.sys.programmes().into_iter().map(|p| p.cle).collect();
            for r in etat.relancer.iter().filter(|r| !la.contains(&r.cle)) {
                if let Err(e) = self.sys.lancer(&r.commande) {
                    crate::avis::erreur(format!("{} : {e}", r.cle));
                }
            }
        }
        let _ = std::fs::remove_file(&self.fichier);
        self.poser(|v| *v = Vue { retours: v.retours + 1, ..Default::default() });
        true
    }

    /// Un essai : arrêter l'ancien Explorateur, laisser Windows relancer le bureau, sinon le lancer.
    fn rouvrir(&self, ancien: Option<Ancien>, essai: u32) -> bool {
        let en_route = || self.sys.bureau_en_route(ancien);
        // l'ancien, bien reconnu, est arrêté sans hésiter ; les autres, seulement si aucun ne s'ouvre,
        // ou au dernier essai : celui qui devait s'ouvrir est figé
        if (essai == 0 && ancien.is_some()) || essai + 1 == ESSAIS || !en_route() {
            if self.sys.finir_ancien(ancien, essai > 0) {
                self.jusqua(ATTENTE_RETOUR, |_| self.sys.bureau() || en_route());
            }
            if !self.sys.bureau() && !en_route()
                && let Err(e) = self.sys.ouvrir_bureau(essai) {
                    self.poser(|v| v.erreur = e);
                }
        }
        self.jusqua(ATTENTE_RETOUR, |_| self.sys.bureau()) || (en_route() && self.jusqua(ATTENTE_LENTE, |_| self.sys.bureau()))
    }

    /// « Rester » : plus de retour automatique, et Control a retrouvé son utilisateur.
    pub fn rester(&self) {
        if self.vue().phase == Phase::Reprise {
            self.annuler.store(false, Ordering::SeqCst);
        }
        self.poser(|v| {
            v.limite = None;
            v.phase = if v.phase == Phase::Reprise { Phase::Active } else { v.phase };
            v.etat.relances = 0;
        });
        let _ = ecrire_etat(&self.fichier, &self.vue().etat);
    }

    /// « Je m'en vais » coché ou décoché pendant la scène.
    fn partir(&self, commandes: Option<(String, String)>) {
        let present = commandes.as_ref().map(|c| c.1.clone()).unwrap_or_default();
        let avant = self.vue().etat.present;
        self.poser(|v| v.etat.present = present);
        if ecrire_etat(&self.fichier, &self.vue().etat).is_ok() {
            let _ = self.sys.lancer(commandes.as_ref().map_or(&avant, |c| &c.0));
        }
    }

    /// Démarrage de Control. État noté et barre absente : la fenêtre propose de rétablir. Barre là :
    /// il ne reste que les applis à relancer. État d'avant le démarrage de Windows : plus rien à faire.
    pub fn reprendre(self: &Arc<Self>) {
        let Some(etat) = lire_etat(&self.fichier) else { return };
        if etat.depuis != 0 && etat.depuis < self.sys.demarrage() {
            let _ = std::fs::remove_file(&self.fichier);
            return;
        }
        let la = self.sys.bureau();
        self.poser(|v| *v = Vue { phase: if la { Phase::Retour } else { Phase::Reprise }, discret: la, etat, ..Default::default() });
        if la {
            self.retablir_a_part();
        } else {
            self.sys.veiller();
        }
    }
}

// --- veilleur -----------------------------------------------------------------------------------

/// Control s'est arrêté : si le bureau est encore fermé, relancer Control, ou rouvrir le bureau
/// soi-même quand il s'est déjà arrêté plusieurs fois. `relancer` renvoie faux si c'est impossible.
fn apres_l_arret(m: &Moteur, relancer: impl FnOnce() -> bool) {
    let Some(mut e) = lire_etat(&m.fichier) else { return };
    if m.sys.bureau() {
        // le prochain Control finira ; rien d'urgent
        return;
    }
    e.relances += 1;
    if e.relances <= RELANCES && ecrire_etat(&m.fichier, &e).is_ok() && relancer() {
        return;
    }
    m.poser(|v| v.phase = Phase::Reprise);
    // plus personne d'autre pour le faire : on insiste, dix minutes environ
    for _ in 0..20 {
        if m.retablir() {
            return;
        }
        m.sys.attendre(Duration::from_secs(15));
    }
}

/// `Control.exe --veilleur <pid>` : endormi jusqu'à la fin de Control, ou au retour du bureau.
pub fn veilleur(pid: u32) {
    let f = fichier();
    let _ = std::panic::catch_unwind(|| win::attendre_la_fin(pid, || f.exists()));
    // Windows s'arrête : rien à rouvrir, sauf si l'arrêt est annulé
    while win::arret_en_cours() {
        std::thread::sleep(Duration::from_secs(1));
    }
    let m = Moteur::new(systeme(crate::stockage::essai()), fichier());
    apres_l_arret(&m, win::relancer_control);
}

fn fichier() -> PathBuf {
    crate::stockage::dossier().join("nu-etat.json")
}

/// Le vrai Windows ; en essai, un faux, ou le vrai limité à des programmes factices.
fn systeme(essai: bool) -> Box<dyn Systeme> {
    if !essai {
        return Box::new(win::Win::reel());
    }
    match win::Win::factice() {
        Some(w) => Box::new(w),
        None => Box::new(Faux::demo()),
    }
}

// --- module de l'appli --------------------------------------------------------------------------

/// Une ligne de l'aperçu.
#[derive(Clone, Debug)]
pub struct Ligne {
    pub p: Programme,
    pub choisi: bool,
    pub revient: bool,
}

pub struct Module {
    pub r: Reglages,
    sale: bool,
    pub moteur: Arc<Moteur>,
    pub vue: Vue,
    /// aperçu ouvert : rien n'est encore fermé
    pub apercu: Option<Vec<Ligne>>,
    /// applis choisies à l'ouverture de l'aperçu : elles restent en haut, cochées ou non
    premiers: Vec<String>,
    /// l'aperçu ferme aussi le bureau
    pub bureau: bool,
    pub absent: bool,
    autres: bool,
    pub replie: bool,
    fenetres: Vec<Fenetre>,
    applis: Vec<(String, String)>,
    /// (libre, totale)
    memoire: (u64, u64),
    bureau_mo: u64,
    lu: Option<Instant>,
    /// une appli en plein écran est devant : la fenêtre s'efface
    pub plein: bool,
    /// les réglages de la scène (énergie, anti-veille, HUD) sont en place
    pub posee: bool,
    /// quelque chose a changé depuis la dernière image
    pub redessiner: bool,
    /// le raccourci est pris par une autre appli : « Urgence » (son texte ici) rétablit aussi
    pub refuse: bool,
    pub secours: String,
}

impl Module {
    pub fn new(test: bool) -> Self {
        let m = Moteur::new(systeme(test), fichier());
        if !test {
            let _ = MOTEUR.set(m.clone());
        }
        let mut s = Module::avec(m, lire_reglages());
        s.moteur.reprendre();
        s.vue = s.moteur.vue();
        s
    }

    fn avec(moteur: Arc<Moteur>, r: Reglages) -> Self {
        Module { r, sale: false, moteur, vue: Vue::default(), apercu: None, premiers: vec![], bureau: true, absent: false, autres: false, replie: false, fenetres: vec![], applis: vec![], memoire: (0, 0), bureau_mo: 0, lu: None, plein: false, posee: false, redessiner: false, refuse: false, secours: String::new() }
    }

    /// Bureau fermé, ou en train de l'être.
    pub fn actif(&self) -> bool {
        self.vue.phase != Phase::Repos
    }

    /// Les réglages de la scène s'appliquent.
    pub fn regle(&self) -> bool {
        matches!(self.vue.phase, Phase::Fermeture | Phase::Active)
    }

    /// La petite fenêtre doit être à l'écran.
    pub fn montree(&self) -> bool {
        // un échec ou une reprise attendent une réponse, mais jamais par-dessus un plein écran
        self.apercu.is_some() || (self.actif() && !self.vue.discret && !self.plein)
    }

    pub fn ouvrir_apercu(&mut self) {
        if self.actif() {
            return;
        }
        self.bureau = true;
        self.absent = false;
        self.autres = false;
        self.apercu = Some(vec![]);
        self.relire();
        self.premiers = self.apercu.iter().flatten().filter(|l| l.choisi).map(|l| l.p.cle.clone()).collect();
        // rien de choisi : la liste s'ouvre toute seule
        self.autres = self.premiers.is_empty();
    }

    pub fn fermer_apercu(&mut self) {
        self.apercu = None;
        self.flush();
    }

    /// Programmes ouverts, choisis d'abord, les plus gros en tête.
    fn relire(&mut self) {
        self.lu = Some(Instant::now());
        self.redessiner = true;
        self.memoire = self.moteur.sys.memoire();
        if self.apercu.is_some() {
            self.bureau_mo = self.moteur.sys.memoire_bureau();
            let mut v: Vec<Ligne> = self.moteur.sys.programmes().into_iter().filter(|p| !protege(&p.cle)).map(|p| Ligne { choisi: self.r.choisi(&p.cle), revient: self.r.revient(&p.cle), p }).collect();
            v.sort_by_key(|l| std::cmp::Reverse(l.p.memoire));
            panneau::garder_ordre(self.apercu.as_deref().unwrap_or_default(), &mut v, |l| l.p.cle.clone());
            self.apercu = Some(v);
        } else if self.actif() {
            let mut f = self.moteur.sys.fenetres();
            panneau::garder_ordre(&self.fenetres, &mut f, |f| f.id);
            self.fenetres = f;
            if self.applis.is_empty() {
                self.applis = self.trouver_applis();
            }
        }
    }

    fn trouver_applis(&self) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = panneau::COPPER.iter().filter_map(|(i, _)| {
            let choisi = self.r.applis.iter().find(|a| a.0.eq_ignore_ascii_case(i.nom)).map(|a| a.1.clone());
            Some((i.nom.to_string(), choisi.or_else(|| self.moteur.sys.appli(i.nom))?))
        }).collect();
        v.extend(self.r.applis.iter().filter(|a| !panneau::COPPER.iter().any(|(i, _)| a.0.eq_ignore_ascii_case(i.nom)) && !a.0.eq_ignore_ascii_case("control")).cloned());
        v
    }

    fn plan(&self) -> Plan {
        let programmes = self.apercu.iter().flatten().filter(|l| l.choisi && !l.p.travail && !protege(&l.p.cle)).map(|l| (l.p.clone(), self.r.doux(&l.p.cle), l.revient)).collect();
        Plan { programmes, bureau: self.bureau, absent: self.absent.then(|| self.commandes()).flatten(), premiere_fois: !self.r.confirme }
    }

    fn commandes(&self) -> Option<(String, String)> {
        (!self.r.absent.is_empty()).then(|| (self.r.absent.clone(), self.r.present.clone()))
    }

    /// Confirmé dans l'aperçu.
    pub fn lancer(&mut self) {
        let plan = self.plan();
        self.fermer_apercu();
        self.replie = false;
        self.applis.clear();
        self.lu = None;
        self.moteur.lancer(plan);
        self.vue = self.moteur.vue();
    }

    /// Suit le moteur. Renvoie le délai avant le prochain tour utile.
    pub fn tick(&mut self, visible: bool) -> Option<Duration> {
        let vue = self.moteur.vue();
        self.redessiner |= vue != self.vue;
        self.vue = vue;
        if !self.vue.erreur.is_empty() && self.vue.phase == Phase::Repos {
            crate::avis::erreur(std::mem::take(&mut self.vue.erreur));
            self.moteur.poser(|v| v.erreur.clear());
        }
        if self.vue.retours > 0 && !self.r.confirme {
            self.r.confirme = true;
            self.sale = true;
        }
        if self.apercu.is_none() && !self.actif() {
            self.plein = false;
            return None;
        }
        self.plein = self.actif() && !crate::stockage::essai() && win::plein_ecran_devant();
        let periode = if visible && !self.replie { Duration::from_secs(2) } else { Duration::from_secs(5) };
        if self.lu.is_none_or(|t| t.elapsed() >= periode) {
            self.relire();
        }
        Some(periode)
    }

    pub fn flush(&mut self) {
        if std::mem::take(&mut self.sale)
            && let Err(e) = crate::stockage::sauver("nu", &self.r) {
                crate::avis::erreur(e);
            }
    }

    /// Raccourci global à prendre : dès l'aperçu (un refus se voit avant de fermer quoi que ce soit),
    /// et tant qu'il y a quelque chose à rétablir.
    pub fn raccourci(&self) -> Option<&str> {
        (self.actif() || self.apercu.is_some()).then_some(self.r.raccourci.as_str())
    }

    /// Celui qui marche, tel qu'il s'affiche.
    fn touche(&self) -> String {
        if self.refuse { self.secours.clone() } else { socle::i18n::keys(&self.r.raccourci) }
    }
}

/// `nu.json` ; au premier lancement, celui posé à côté de l'exe s'il y en a un.
fn lire_reglages() -> Reglages {
    let f = crate::stockage::chemin("nu");
    if !f.exists()
        && let Some(d) = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("nu.json"))).filter(|d| d.is_file()) {
            let _ = std::fs::create_dir_all(crate::stockage::dossier());
            let _ = std::fs::copy(d, &f);
        }
    crate::stockage::lire(&f)
}

// --- faux système -------------------------------------------------------------------------------

/// Essais et captures : rien de réel n'est lu, fermé ni lancé.
pub struct Faux {
    pub m: Mutex<FauxEtat>,
    /// état que la première fermeture doit trouver sur le disque
    fichier: PathBuf,
}

#[derive(Default)]
pub struct FauxEtat {
    pub programmes: Vec<Programme>,
    /// ce qu'il devient après la demande : par défaut, il se ferme
    pub reponses: Vec<(String, Reste)>,
    pub bureau: bool,
    pub copie: bool,
    /// ouvertures du bureau sans effet avant que la barre revienne
    pub echecs: u32,
    /// l'ancien Explorateur est resté ouvert sans barre
    pub ancien: bool,
    /// Windows relance le bureau quand on arrête l'ancien
    pub windows_relance: bool,
    /// un Explorateur semble s'ouvrir, sans montrer sa barre
    pub en_route: bool,
    pub libre: u64,
    pub demarrage: i64,
    pub journal: Vec<String>,
    pub ecoule: Duration,
    /// l'attente s'arrête là (essai d'un retour demandé en plein milieu)
    pub pendant: Option<Box<dyn FnMut(Duration) + Send>>,
}

impl FauxEtat {
    fn venir(&mut self) {
        match self.echecs.checked_sub(1) {
            Some(n) => self.echecs = n,
            None => self.bureau = true,
        }
    }
}

const GO: u64 = 1 << 30;

impl Faux {
    fn new(fichier: PathBuf, programmes: Vec<Programme>) -> Self {
        Faux { m: Mutex::new(FauxEtat { programmes, bureau: true, windows_relance: true, libre: 21 * GO, ..Default::default() }), fichier }
    }

    /// Un PC inventé, pour les captures.
    pub fn demo() -> Self {
        let p = |nom: &str, mo: u64, fenetre: bool| Programme { cle: nom.to_lowercase(), nom: nom.into(), exe: format!(r"C:\Apps\{nom}.exe"), pids: vec![1], memoire: mo << 20, fenetre, travail: false };
        let mut v = vec![p("Browser", 2458, true), p("Chat", 1126, false), p("Game Store", 742, false), p("Cloud Drive", 318, false), p("Overlay", 264, false), p("Notes", 96, true), p("RGB Suite", 208, false), p("Mail", 412, true)];
        v.push(Programme { travail: true, ..p("Editor", 1890, true) });
        Faux::new(PathBuf::new(), v)
    }

    fn e(&self) -> std::sync::MutexGuard<'_, FauxEtat> {
        self.m.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn noter(&self, quoi: String) {
        let etat = self.fichier.is_file();
        self.e().journal.push(if etat || self.fichier.as_os_str().is_empty() { quoi } else { format!("SANS ÉTAT {quoi}") });
    }
}

impl Systeme for Faux {
    fn programmes(&self) -> Vec<Programme> {
        self.e().programmes.clone()
    }
    fn demander_fermeture(&self, p: &Programme) {
        self.noter(format!("demande {}", p.cle));
        let mut e = self.e();
        let r = e.reponses.iter().find(|r| r.0 == p.cle).map_or(Reste::Rien, |r| r.1);
        if r == Reste::Rien {
            e.programmes.retain(|x| x.cle != p.cle);
            e.libre += p.memoire;
        }
    }
    fn restes(&self, v: &[&Programme]) -> Vec<Reste> {
        let e = self.e();
        let un = |p: &&Programme| match e.programmes.iter().any(|x| x.cle == p.cle) {
            false => Reste::Rien,
            true => e.reponses.iter().find(|r| r.0 == p.cle).map_or(Reste::Fenetre, |r| r.1),
        };
        v.iter().map(un).collect()
    }
    fn arreter(&self, p: &Programme) -> bool {
        self.noter(format!("arrêt {}", p.cle));
        self.e().programmes.retain(|x| x.cle != p.cle);
        true
    }
    fn commande(&self, p: &Programme) -> String {
        format!("\"{}\"", p.exe)
    }
    fn lancer(&self, commande: &str) -> Result<(), String> {
        self.e().journal.push(format!("lance {commande}"));
        Ok(())
    }
    fn bureau(&self) -> bool {
        self.e().bureau
    }
    fn memoire_bureau(&self) -> u64 {
        640 << 20
    }
    fn copie(&self) -> bool {
        self.e().copie
    }
    fn fermer_bureau(&self) {
        self.noter("ferme le bureau".into());
        let mut e = self.e();
        (e.bureau, e.ancien) = (false, true);
        e.libre += 640 << 20;
    }
    fn processus_bureau(&self) -> Option<Ancien> {
        self.e().bureau.then_some(Ancien { pid: 7, cree: 70 })
    }
    fn finir_ancien(&self, _: Option<Ancien>, _: bool) -> bool {
        let mut e = self.e();
        if e.bureau || !std::mem::take(&mut e.ancien) {
            return false;
        }
        e.en_route = false;
        e.journal.push("arrête l'ancien".into());
        if e.windows_relance {
            e.venir();
        }
        true
    }
    fn bureau_en_route(&self, _: Option<Ancien>) -> bool {
        self.e().en_route
    }
    fn ouvrir_bureau(&self, essai: u32) -> Result<(), String> {
        let mut e = self.e();
        // comme le vrai : tant que l'ancien est là, un nouvel Explorateur n'ouvre qu'un dossier
        if e.ancien {
            e.journal.push("ouvre un dossier".into());
            return Ok(());
        }
        e.journal.push(format!("ouvre le bureau {essai}"));
        e.venir();
        Ok(())
    }
    fn veiller(&self) {
        self.noter("veilleur".into());
    }
    fn fenetres(&self) -> Vec<Fenetre> {
        ["Tube", "Notes de réunion", "Rendu 3D", "Terminal"].iter().enumerate().map(|(i, t)| Fenetre { id: i as isize + 1, titre: t.to_string() }).collect()
    }
    fn activer(&self, f: isize) {
        self.e().journal.push(format!("devant {f}"));
    }
    fn appli(&self, nom: &str) -> Option<String> {
        Some(format!(r"C:\Copper\{nom}\{nom}.exe"))
    }
    fn memoire(&self) -> (u64, u64) {
        (self.e().libre, 64 * GO)
    }
    fn attendre(&self, d: Duration) {
        let f = {
            let mut e = self.e();
            e.ecoule += d;
            e.pendant.take().map(|f| (f, e.ecoule))
        };
        // (hors du verrou : le rappel peut lui-même interroger ce système)
        if let Some((mut f, t)) = f {
            f(t);
            self.e().pendant.get_or_insert(f);
        }
    }
    fn heure(&self) -> i64 {
        1_000_000
    }
    fn demarrage(&self) -> i64 {
        self.e().demarrage
    }
}

#[cfg(test)]
mod essais;
