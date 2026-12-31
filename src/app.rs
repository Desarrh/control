//! Le Centre : grand panneau à onglets qui réunit les modules, et ce qui les lie entre eux
//! (raccourcis, menu de l'icône, scènes, fiches par jeu, urgence globale).
//! Le dessin collecte des actions, appliquées ensuite (convention des apps).

use crate::raccourcis::{self, Act};
use crate::{affichage, avis, batteries, dessin, ecran, energie, hud, jeux, led, micro, nu, presence, rappel, scenes, son, tray};
use egui::{Align2, Color32, Id, Rect, Sense, Stroke, Ui, pos2, vec2};
use serde::{Deserialize, Serialize};
use socle::icons::{self, Icon, Look};
use socle::theme::{self, Habillage, ModeTheme, Palette as Colors, anim, identite};
use socle::tr;
use socle::ui::maj::MiseAJour;
use socle::update::Etat;
use socle::ui::Command;
use std::time::Duration;

pub static UPDATER: socle::update::Updater = socle::update::Updater { repo: "Desarrh/control", current: env!("CARGO_PKG_VERSION"), asset_suffix: "windows-x64.zip", exe_name: Some("Control.exe") };

pub const LARGEUR: f32 = 1600.0;
pub const HAUTEUR: f32 = 1000.0;
/// Mini-panneau près de l'horloge, en points ; sa hauteur suit le nombre de sorties.
pub const MINI: f32 = 340.0;
/// Sorties montrées au plus (au-delà, le grand panneau).
const MINI_SORTIES: usize = 6;
/// Scènes montrées dans le mini-panneau, à côté du micro.
const MINI_SCENES: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Onglet {
    #[default]
    Accueil,
    Ecran,
    Son,
    Micro,
    Jeu,
    Affichage,
    Energie,
    Led,
    Reglages,
}

impl Onglet {
    pub const TOUS: [Onglet; 9] = [Onglet::Accueil, Onglet::Ecran, Onglet::Son, Onglet::Micro, Onglet::Jeu, Onglet::Affichage, Onglet::Energie, Onglet::Led, Onglet::Reglages];
    pub fn nom(self) -> &'static str {
        match self {
            Onglet::Accueil => tr!("Accueil"),
            Onglet::Ecran => tr!("Écran"),
            Onglet::Son => tr!("Son"),
            Onglet::Micro => tr!("Micro"),
            Onglet::Jeu => tr!("Jeu"),
            Onglet::Affichage => tr!("Affichage"),
            Onglet::Energie => tr!("Énergie"),
            Onglet::Led => tr!("LED"),
            Onglet::Reglages => tr!("Réglages"),
        }
    }
    fn icone(self) -> Option<Icon> {
        Some(match self {
            Onglet::Accueil => Icon::Home,
            Onglet::Ecran => Icon::Sun,
            Onglet::Son => Icon::Volume,
            Onglet::Micro | Onglet::Led => return None,
            Onglet::Jeu => Icon::Gamepad,
            Onglet::Affichage => Icon::Fullscreen,
            Onglet::Energie => Icon::Bolt,
            Onglet::Reglages => Icon::Settings,
        })
    }
    fn id(self) -> &'static str {
        match self {
            Onglet::Accueil => "accueil",
            Onglet::Ecran => "ecran",
            Onglet::Son => "son",
            Onglet::Micro => "micro",
            Onglet::Jeu => "jeu",
            Onglet::Affichage => "affichage",
            Onglet::Energie => "energie",
            Onglet::Led => "led",
            Onglet::Reglages => "reglages",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reglages {
    /// ancien réglage de thème (≤ 0.5.0), converti une fois en `apparence.theme`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sombre: Option<bool>,
    /// "" = langue de Windows
    pub langue: String,
    pub onglet: Onglet,
    pub raccourcis: Vec<(Act, String)>,
    pub demarrage_windows: bool,
    /// recherche quotidienne des mises à jour
    pub maj: socle::ui::maj::Reglages,
    /// fond d'image, verre, accent, animations (socle v0.2.0)
    pub apparence: socle::theme::Apparence,
}

impl Default for Reglages {
    fn default() -> Self {
        Reglages { sombre: None, langue: String::new(), onglet: Onglet::Accueil, raccourcis: raccourcis::defauts(), demarrage_windows: false, maj: Default::default(), apparence: Default::default() }
    }
}

impl Reglages {
    /// Ancien thème (bouton soleil / lune, ≤ 0.5.0) converti une fois en `apparence.theme` ;
    /// ensuite l'habillage décide. Vrai s'il faut enregistrer.
    fn convertir_theme(&mut self) -> bool {
        let Some(s) = self.sombre.take() else { return false };
        self.apparence.theme.get_or_insert(if s { ModeTheme::Sombre } else { ModeTheme::Clair });
        true
    }
}

/// Ce que l'app demande à la boucle de fenêtre.
#[derive(Default)]
pub struct Out {
    /// la petite fenêtre suit la souris
    pub deplacer: bool,
    pub hide: bool,
    pub quit: bool,
    /// mini-panneau : ouvrir le grand
    pub grand: bool,
}

/// Identifiants du menu de l'icône.
pub mod menu {
    pub const OUVRIR: u32 = 1;
    pub const URGENCE: u32 = 2;
    pub const QUITTER: u32 = 3;
    pub const SORTIE: u32 = 4;
    pub const MICRO: u32 = 5;
    pub const HUD: u32 = 6;
    pub const MINUTERIE: u32 = 7;
    pub const LED: u32 = 8;
    /// traité par la boucle de fenêtre : ouvre aussi le panneau
    pub const MAJ: u32 = 9;
    pub const NIVEAU: u32 = 100;
    pub const SCENE: u32 = 200;
}

pub struct App {
    pub ecran: ecran::Module,
    pub son: son::Module,
    pub micro: micro::Module,
    pub hud: hud::Module,
    pub affichage: affichage::Module,
    pub energie: energie::Module,
    pub scenes: scenes::Module,
    pub jeux: jeux::Module,
    pub led: led::Module,
    batteries: batteries::Module,
    pub r: Reglages,
    /// fond, verre et accent ; `composer` remplit le tampon avant le rendu d'egui
    pub hab: Habillage,
    sale: bool,
    pub pal: Colors,
    pub toasts: socle::ui::Toasts,
    pub out: Out,
    palette: socle::ui::Palette,
    aide: bool,
    /// recherche, installation et affichage des mises à jour (le même dans toutes les applis)
    maj: MiseAJour,
    /// tenu tant que Control a changé le mode d'affichage ou fermé le bureau : Copper reporte sa mise à jour, la
    /// résolution ne change pas en pleine partie
    occupe: Option<socle::copper::Occupe>,
    /// échec de mise à jour déjà vu, ou annoncé près de l'horloge
    echec_dit: bool,
    /// raccourcis globaux suspendus pendant la saisie d'un raccourci
    suspendus: bool,
    /// saisie d'un raccourci à abandonner (panneau caché pendant la saisie)
    fin_saisie: bool,
    /// captures de test : défilement imposé de l'onglet
    pub defiler: Option<f32>,
    pub visible: bool,
    /// c'est le mini-panneau qui est ouvert
    pub en_mini: bool,
    tip: String,
    /// dernier `centre-etat.json`
    etat_ecrit: String,
    /// dernière vérification du menu, de l'infobulle et de ce qu'il faudrait remettre
    verifie: Option<std::time::Instant>,
    a_retablir: Option<serde_json::Value>,
    pub presence: presence::Module,
    pub nu: nu::Module,
    /// prochaine vérification de la présence (au plus toutes les 15 s)
    presence_suivante: std::time::Instant,
    /// raccourci « Rétablir » pris en ce moment
    touche_nu: Option<String>,
    /// micro coupé par l'absence (à rallumer au retour)
    micro_absent: bool,
    /// fin d'un calcul d'IA, redite au retour de l'utilisateur
    calcul_fini: Option<String>,
    /// rappel du soir dans le HUD jusqu'à cet instant
    rappel_hud: Option<std::time::Instant>,
    /// scène Dodo en cours : minute du début (horloge), et si la nuit a commencé depuis
    dodo: Option<(i64, bool)>,
    /// jeu (numéro de processus) qui a lancé la scène Jeu
    jeu_scene: Option<u32>,
    /// le son de Windows n'a pas répondu : redemandé à l'ouverture du panneau
    sans_audio: bool,
    /// LED renvoyées une fois, deux minutes après le démarrage (un logiciel lancé à
    /// l'ouverture de session, GIGABYTE Control Center par exemple, a pu les changer)
    renvoi_led: Option<std::time::Instant>,
}

impl App {
    /// Palette Ctrl+K ouverte sur une recherche (captures de test).
    pub fn ouvrir_palette(&mut self, q: &str) {
        self.palette.open_with(q);
    }

    pub fn new(ctx: &egui::Context, test: bool) -> Self {
        crate::journal::cause(tr!("démarrage de Control"));
        // règle n° 0 : en mode test, jamais le vrai écran ni le vrai son
        // (le son se lit pendant que le reste se prépare)
        let lire_son = if test { Err(String::new()) } else { Ok(ouvrir_son()) };
        let mut r: Reglages = crate::stockage::charger("centre");
        raccourcis::completer(&mut r.raccourcis);
        // anciens raccourcis tapés à la main (≤ 0.7.0) : écrits comme l'éditeur du socle
        let ecrits = raccourcis::convertir(&mut r.raccourcis);
        // tests : toujours en français (les textes attendus sont les clés)
        socle::i18n::init(&crate::LANGUES, if cfg!(test) { "fr" } else { &r.langue });
        theme::install_fonts_with(ctx, theme::FontOptions { bold: true, ..Default::default() });
        theme::install_display(ctx);
        ctx.set_zoom_factor(dessin::ZOOM);
        // la mise en page de la maquette fait foi : pas de zoom Ctrl+Plus / Ctrl+Moins / Ctrl+0
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let converti = r.convertir_theme();
        // avant l'habillage : la densité choisie part de ces espacements
        dessin::espacements(ctx);
        // polices installées avant l'habillage, jamais après (taille et police choisies)
        let mut hab = Habillage::new(ctx, identite::CENTRE, r.apparence.clone(), theme::system_dark(ctx));
        if test {
            // règle n° 0 : jamais le cache des fonds, les thèmes ni le niveau d'écran de la vraie appli
            hab.set_dossier_cache("ControlTest");
            hab.set_dossier_socle(crate::stockage::dossier().join("Socle"));
            hab.set_fichier_centre(ecran::model::fichier_niveau());
        } else if crate::stockage::app() != crate::stockage::NOUVEAU {
            // ancien nom gardé pour cette session (Centre tourne encore ou copie échouée)
            hab.set_dossier_cache(crate::stockage::app());
        }
        let pal = *hab.palette();
        let ecran_hw: Box<dyn ecran::ecran::Ecran> = if test { Box::new(ecran::ecran::Faux::demo()) } else { Box::new(ecran::ecran::Win::new()) };
        let mut re: ecran::model::Reglages = crate::stockage::lire(&ecran::model::chemin());
        re.migrer();
        let mut sans_audio = false;
        let audio: Box<dyn son::audio::Audio> = if test {
            Box::new(son::audio::Faux::demo())
        } else {
            match lire_son.and_then(|f| f.pret(Duration::from_secs(2))) {
                Ok(w) => Box::new(w),
                Err(e) => {
                    avis::erreur(tr!("Audio indisponible : {e}", e = e));
                    sans_audio = true;
                    Box::new(son::audio::Faux::vide())
                }
            }
        };
        let maj = r.maj.clone();
        let rs: son::model::Reglages = crate::stockage::lire(&son::model::chemin());
        let mut a = App {
            ecran: ecran::Module::new(ecran_hw, re),
            son: son::Module::new(audio, rs),
            micro: micro::Module::new(test),
            hud: hud::Module::new(test),
            affichage: affichage::Module::new(test),
            energie: energie::Module::new(test),
            scenes: scenes::Module::new(),
            jeux: jeux::Module::new(),
            led: led::Module::new(test),
            batteries: batteries::Module::new(test),
            suspendus: false,
            fin_saisie: false,
            defiler: None,
            r,
            hab,
            sale: converti || ecrits,
            pal,
            toasts: Default::default(),
            out: Out::default(),
            palette: Default::default(),
            aide: false,
            maj: MiseAJour::new(UPDATER.clone(), maj),
            occupe: None,
            echec_dit: false,
            visible: false,
            en_mini: false,
            tip: String::new(),
            etat_ecrit: String::new(),
            verifie: None,
            a_retablir: None,
            presence: presence::Module::new(test),
            nu: nu::Module::new(test),
            presence_suivante: std::time::Instant::now(),
            touche_nu: None,
            micro_absent: false,
            calcul_fini: None,
            rappel_hud: None,
            dodo: None,
            jeu_scene: None,
            sans_audio,
            renvoi_led: (!test).then(|| std::time::Instant::now() + Duration::from_secs(120)),
        };
        a.jeux.importer(&a.ecran.r.profils.clone(), &a.son.moteur.reglages.profils.clone(), &a.hud.r.jeux.clone(), &a.hud.r.exclus.clone());
        a.distribuer();
        if !test {
            photo_bilan();
            a.reprendre();
            a.enregistrer_raccourcis();
            tray::set_parler(a.micro.touche_parler());
        }
        a.maj_tray();
        a
    }

    // --- liens entre modules -----------------------------------------------------------------

    /// Fiches par jeu → profils de l'écran et du son, listes du HUD.
    fn distribuer(&mut self) {
        let d = self.jeux.deriver();
        if self.ecran.r.profils != d.ecran {
            self.ecran.r.profils = d.ecran;
            self.ecran.appliquer();
        }
        // profils de Mixeur sans déclencheur (`--profil <nom>`) gardés ; noms d'origine conservés
        let avant = std::mem::take(&mut self.son.moteur.reglages.profils);
        let mut profils: Vec<son::model::Profil> = avant.iter().filter(|p| p.declencheur.is_empty()).cloned().collect();
        for mut p in d.son {
            if let Some(a) = avant.iter().find(|a| a.declencheur == p.declencheur) {
                p.nom = a.nom.clone();
            }
            profils.push(p);
        }
        if profils != avant {
            self.son.moteur.sale = true;
        }
        self.son.moteur.reglages.profils = profils;
        self.hud.set_fiches(d.hud_jeux, d.hud_exclus);
    }

    /// Copper doit attendre pour mettre Control à jour.
    #[cfg(test)]
    pub fn occupe(&self) -> bool {
        self.occupe.is_some()
    }

    pub fn enregistrer_raccourcis(&mut self) {
        // (les scènes à la suite, dans leur ordre)
        let scenes = self.scenes.r.scenes.iter().map(|s| (&s.raccourci, false));
        let mut liste: Vec<tray::Touche> = self.r.raccourcis.iter().map(|(a, t)| (t, a.repete())).chain(scenes).map(|(t, rep)| raccourcis::parse(t).map_or((0, 0, false), |(m, vk)| (m, vk, rep))).collect();
        let urgence = self.r.raccourcis.iter().position(|(a, _)| *a == Act::Urgence);
        // « Rétablir », en dernier, seulement tant que le bureau est fermé
        let retablir = self.nu.raccourci().and_then(raccourcis::parse).map(|(m, vk)| {
            liste.push((m, vk, false));
            liste.len() - 1
        });
        self.nu.refuse = false;
        self.nu.secours = self.touche(Act::Urgence);
        tray::set_raccourcis(liste, urgence, retablir);
    }

    /// Action d'un raccourci global. Renvoie le texte du toast.
    pub fn raccourci(&mut self, i: usize) -> Option<String> {
        if let Some(s) = i.checked_sub(self.r.raccourcis.len()) {
            crate::journal::cause(socle::i18n::keys(&self.scenes.r.scenes.get(s)?.raccourci));
            return Some(self.basculer_scene(s));
        }
        let (act, touche) = self.r.raccourcis.get(i)?.clone();
        crate::journal::cause(socle::i18n::keys(&touche));
        Some(match act {
            Act::Panneau => return None, // géré par la boucle de fenêtre
            Act::EcranSuivant => self.ecran.suivant(),
            Act::EcranPlus => self.ecran.pas(5),
            Act::EcranMoins => self.ecran.pas(-5),
            Act::Urgence => self.urgence(),
            Act::SortieSuivante => self.son.sortie_suivante(),
            Act::Hud => self.hud.basculer(),
            Act::Micro => self.micro.basculer(),
            Act::ModeJeu => self.basculer_scene(self.scenes.trouver("jeu")?),
            Act::Led => self.led.basculer(),
            Act::ModeIa => self.basculer_scene(self.scenes.trouver("ia")?),
            Act::AppPlus => self.son.premier_plan_volume(&tray::exe_premier_plan()?, son::model::Geste::Pas(0.05)),
            Act::AppMoins => self.son.premier_plan_volume(&tray::exe_premier_plan()?, son::model::Geste::Pas(-0.05)),
            Act::AppMuet => self.son.premier_plan_volume(&tray::exe_premier_plan()?, son::model::Geste::Muet),
            Act::Hdr => self.ecran.mettre_hdr(None),
            Act::Entree => self.ecran.entree_raccourci(),
        })
    }

    pub fn raccourci_refuse(&mut self, i: usize) -> String {
        // « Rétablir » pris ailleurs : la fenêtre montre « Urgence », qui rétablit aussi
        self.nu.refuse |= i >= self.r.raccourcis.len() + self.scenes.r.scenes.len();
        if self.r.raccourcis.get(i).is_some_and(|(a, _)| *a == Act::Urgence) {
            self.nu.secours.clear();
        }
        self.nu.redessiner = true;
        let (t, a) = match self.r.raccourcis.get(i) {
            Some((a, t)) => (t.clone(), a.nom().to_string()),
            None => {
                let s = i - self.r.raccourcis.len();
                match self.scenes.r.scenes.get(s) {
                    Some(x) => (x.raccourci.clone(), self.scenes.nom(s).to_string()),
                    None => (self.nu.r.raccourci.clone(), tr!("Rétablir").to_string()),
                }
            }
        };
        tr!("{k} déjà pris ({a})", k = socle::i18n::keys(&t), a = a)
    }

    /// Ce que l'éditeur de scènes demande.
    fn demande_scene(&mut self, d: scenes::Demande) {
        match d {
            scenes::Demande::EtatActuel(i) => self.prendre_etat(i),
            scenes::Demande::Supprimer(i) => {
                if self.scenes.active == Some(i) {
                    self.basculer_scene(i);
                }
                // (« Windows nu » revient à part : ses réglages, eux, partent tout de suite)
                if self.scenes.active == Some(i) {
                    self.poser_scene(i);
                }
                self.scenes.supprimer(i);
                self.enregistrer_raccourcis();
                self.maj_tray();
            }
            scenes::Demande::Raccourci(i) => {
                let t = self.scenes.r.scenes[i].raccourci.clone();
                let k = raccourcis::parse(&t);
                let pris = self.r.raccourcis.iter().find(|(_, x)| k.is_some() && raccourcis::parse(x) == k).map(|(a, _)| a.nom().to_string());
                let pris = pris.or_else(|| (0..self.scenes.r.scenes.len()).find(|j| *j != i && k.is_some() && raccourcis::parse(&self.scenes.r.scenes[*j].raccourci) == k).map(|j| self.scenes.nom(j).to_string()));
                if let Some(a) = pris {
                    avis::erreur(tr!("{k} déjà pris ({a})", k = socle::i18n::keys(&t), a = a));
                    self.scenes.r.scenes[i].raccourci.clear();
                }
                // (saisie finie : les raccourcis sont de toute façon réenregistrés, voir `frame`)
            }
        }
    }

    /// La scène reprend l'état du PC : écran, HDR, sortie, micro, alimentation, LED.
    fn prendre_etat(&mut self, i: usize) {
        let niveau = self.ecran.niveau_actuel().and_then(|n| self.ecran.r.niveaux.get(n)).map(|n| n.nom.clone());
        let hdr = self.ecran.hdr_possible().then(|| self.ecran.hdr_etats().iter().any(|h| h.1));
        let (sortie, micro, plan) = (self.son.sortie_actuelle().unwrap_or_default(), self.micro.est_coupe(), self.energie.plan_actif().unwrap_or_default());
        let led = if self.led.presente() { self.led.effectif().0.map(|e| e.texte()).unwrap_or_default() } else { String::new() };
        let Some(s) = self.scenes.r.scenes.get_mut(i) else { return };
        // (luminosité entre deux niveaux : celle de la scène ne bouge pas)
        if let Some(n) = niveau {
            s.ecran = ecran::model::Action::Niveau(n);
        }
        (s.hdr, s.sortie, s.micro, s.energie, s.led) = (hdr, sortie, micro, plan, led);
        self.scenes.marquer();
        avis::ok(tr!("Scène {s} : état actuel pris", s = self.scenes.nom(i)));
    }

    /// Tout à la normale : bureau, écran, résolution, alimentation, micro, scène, LED.
    pub fn urgence(&mut self) -> String {
        crate::journal::cause(tr!("urgence"));
        self.nu.moteur.retablir_a_part();
        if let Some(i) = self.scenes.active {
            self.poser_scene(i);
        }
        self.ecran.urgence();
        self.affichage.retablir();
        self.energie.urgence();
        self.micro.urgence();
        self.led.urgence();
        tr!("Tout est normal").into()
    }

    /// Active la scène `i`, ou la désactive si c'est déjà elle. Texte du toast.
    pub fn basculer_scene(&mut self, i: usize) -> String {
        let nu = self.scenes.trouver("nu");
        if nu != Some(i) {
            let t = self.poser_scene(i);
            // une autre scène finit pendant « Windows nu » : ses réglages à elle reviennent
            if let Some(n) = nu.filter(|_| self.scenes.active.is_none() && self.nu.posee) {
                self.poser_scene(n);
            }
            return t;
        }
        // « Windows nu » ne ferme jamais rien sans son aperçu
        if self.nu.actif() {
            self.nu.moteur.retablir_a_part();
        } else if self.nu.apercu.is_some() {
            self.nu.fermer_apercu();
        } else {
            self.nu.ouvrir_apercu();
        }
        String::new()
    }

    /// Ce que la petite fenêtre de « Windows nu » demande.
    fn geste_nu(&mut self, g: nu::Geste) {
        crate::journal::cause(tr!("Windows nu"));
        match g {
            nu::Geste::Lancer => {
                self.flush();
                self.nu.lancer();
            }
            nu::Geste::Annuler => self.nu.fermer_apercu(),
            nu::Geste::Retablir => self.nu.moteur.retablir_a_part(),
            nu::Geste::Rester => self.nu.moteur.rester(),
            nu::Geste::Control => self.out.grand = true,
            nu::Geste::Deplacer => self.out.deplacer = true,
        }
        self.tick_nu();
    }

    /// Suit « Windows nu » : ses réglages (énergie, anti-veille, HUD) et son raccourci sont là tant
    /// que le bureau est fermé, quoi que fassent les autres scènes.
    fn tick_nu(&mut self) -> Option<Duration> {
        let t = self.nu.tick(self.visible);
        let actif = self.nu.regle();
        if actif != self.nu.posee {
            self.nu.posee = actif;
            let i = self.scenes.trouver("nu");
            // (une autre scène a pu prendre la place : elle reste)
            if let Some(i) = i.filter(|i| if actif { self.scenes.active != Some(*i) } else { self.scenes.active == Some(*i) }) {
                self.poser_scene(i);
            }
        }
        if self.nu.raccourci().map(String::from) != self.touche_nu {
            self.touche_nu = self.nu.raccourci().map(String::from);
            if !crate::stockage::essai() && !self.suspendus {
                self.enregistrer_raccourcis();
            }
            self.maj_tray();
        }
        t
    }

    fn poser_scene(&mut self, i: usize) -> String {
        let fin = self.scenes.active.take();
        let suite = self.scenes.r.scenes.get(i).filter(|_| fin != Some(i)).cloned();
        // ce que les deux scènes demandent ne repasse pas par l'état normal : l'état d'avant la
        // première est gardé pour la fin de la dernière
        // (et un jeu en cours a pu changer le HDR ou la sortie avant elle)
        let mut avant = if fin.is_some() { self.fin_scene(suite.as_ref()) } else { std::mem::take(&mut self.scenes.avant) };
        let Some(s) = suite else {
            self.scenes.avant = avant;
            return if fin.is_some() { tr!("Scène {s} terminée", s = self.scenes.nom(i)) } else { String::new() };
        };
        let test = crate::stockage::essai();
        if s.ecran != ecran::model::Action::Garder {
            self.ecran.set_scene(Some(s.ecran.clone()));
        }
        self.poser_sortie(&s.sortie, &mut avant);
        if !s.sorties_apps.is_empty() {
            self.son.sorties_scene(s.sorties_apps.clone());
            avant.sorties_apps = true;
        }
        self.poser_hdr(s.hdr, &mut avant);
        if let Some(e) = &s.entree {
            self.ecran.choisir_entree(e);
            avant.entree = Some(e.ecran.clone());
        }
        if s.micro {
            let coupe = self.micro.est_coupe();
            avant.micro.get_or_insert(coupe);
            if !coupe {
                self.micro.couper(true);
                self.micro.temporaire();
            }
        }
        if s.notifications && !test {
            avant.notifications = avant.notifications.or_else(scenes::notifications::lire);
            scenes::notifications::ecrire(2);
        }
        self.hud.scene(if s.hud_masque { Some(false) } else { s.hud.then_some(true) });
        // « max » : le plan le plus performant (Performances optimales gardé s'il est actif)
        let plan = if s.energie == "max" { self.energie.plus_performant() } else { Some(s.energie.clone()).filter(|p| !p.is_empty()) };
        if let Some(p) = plan {
            match self.energie.activer_pour(&p) {
                Ok(()) => avant.energie = true,
                Err(e) => avis::erreur(e),
            }
        }
        let video = s.fin_video && self.presence.lecture();
        self.energie.debut_scene(video || s.minuterie > 0, s.anti_veille);
        if video {
            self.energie.minuterie_video_scene();
            avant.minuterie = true;
        } else if s.minuterie > 0 {
            self.energie.minuterie_scene(s.minuterie);
            avant.minuterie = true;
        }
        if s.anti_veille {
            self.energie.anti_veille_scene(None);
            avant.anti_veille = true;
        }
        if s.medias {
            avant.medias.extend(self.presence.pause_medias());
        }
        if s.priorites && avant.priorites.is_empty() {
            avant.priorites = self.presence.priorites();
        }
        if s.fermer {
            self.flush();
            self.presence.fermer_applis();
        }
        if s.ecran_eteint && !test {
            tray::eteindre_ecran();
        }
        if s.vigie && !avant.vigie {
            scenes::vigie(true);
            avant.vigie = true;
        }
        if let Some(e) = led::Effet::lire(&s.led).ok().flatten() {
            self.led.effet_scene(Some(e));
            avant.led = true;
        }
        self.scenes.avant = avant;
        self.scenes.active = Some(i);
        self.dodo = (s.id == "dodo").then(|| (ecran::panneau::horloge().epoch_min, self.presence.nuit()));
        self.maj_tray();
        tr!("Scène {s}", s = self.scenes.nom(i))
    }

    /// Sortie audio d'une scène ou d'un jeu ; celle d'avant est notée une fois.
    fn poser_sortie(&mut self, sortie: &str, avant: &mut scenes::Avant) {
        if sortie.is_empty() {
            return;
        }
        let actuelle = self.son.sortie_actuelle();
        if self.son.sortie_nommee(sortie).is_none() {
            return avis::erreur(tr!("Sortie introuvable : {s}", s = sortie));
        }
        avant.sortie = avant.sortie.take().or(actuelle);
        avant.sortie_posee = self.son.sortie_actuelle();
    }

    fn poser_hdr(&mut self, hdr: Option<bool>, avant: &mut scenes::Avant) {
        if hdr.is_some() {
            if avant.hdr.is_empty() {
                avant.hdr = self.ecran.hdr_etats();
            }
            self.ecran.mettre_hdr(hdr);
        }
    }

    /// Fin d'une scène ou d'un jeu : la sortie d'avant, sauf si l'utilisateur en a changé depuis.
    fn rendre_sortie(&mut self, a: &mut scenes::Avant) {
        let posee = a.sortie_posee.take();
        if let Some(s) = a.sortie.take().filter(|_| posee.is_none() || posee == self.son.sortie_actuelle()) {
            self.son.sortie_nommee(&s);
        }
    }

    /// Rend l'état d'avant la scène, sauf ce que `suite` (la scène qui la remplace) demande aussi :
    /// renvoyé, pour être rendu à la fin de celle-là.
    fn fin_scene(&mut self, suite: Option<&scenes::Scene>) -> scenes::Avant {
        let mut a = std::mem::take(&mut self.scenes.avant);
        let mut reste = scenes::Avant::default();
        self.dodo = None;
        let garde = |f: fn(&scenes::Scene) -> bool| suite.is_some_and(f);
        if !garde(|s| s.ecran != ecran::model::Action::Garder) {
            self.ecran.set_scene(None);
        }
        // un jeu en cours dont la fiche choisit la sortie, le HDR ou l'alimentation reprend la main
        let jeu = |f: fn(&jeux::Fiche) -> &String| self.jeux.demande(|x| Some(f(x).clone()).filter(|s| !s.is_empty()));
        let (sortie, hdr, plan) = (jeu(|f| &f.sortie), self.jeux.demande(|f| f.hdr), jeu(|f| &f.energie));
        if garde(|s| !s.sortie.is_empty()) || sortie.is_some() {
            (reste.sortie, reste.sortie_posee) = (a.sortie.take(), a.sortie_posee.take());
            if suite.is_none_or(|s| s.sortie.is_empty()) {
                self.poser_sortie(&sortie.unwrap_or_default(), &mut reste);
            }
        } else {
            self.rendre_sortie(&mut a);
        }
        if a.sorties_apps && !garde(|s| !s.sorties_apps.is_empty()) {
            self.son.sorties_scene(vec![]);
        }
        if garde(|s| s.hdr.is_some()) || hdr.is_some() {
            reste.hdr = a.hdr;
            if suite.is_none_or(|s| s.hdr.is_none()) {
                self.poser_hdr(hdr, &mut reste);
            }
        } else {
            self.ecran.rendre_hdr(&a.hdr);
        }
        if let Some(e) = a.entree.filter(|e| suite.and_then(|s| s.entree.as_ref()).is_none_or(|s| s.ecran != *e)) {
            self.ecran.rendre_entree(&e);
        }
        match a.micro {
            Some(_) if garde(|s| s.micro) => reste.micro = a.micro,
            // (remis en route par l'utilisateur entre-temps, ou coupé avant la scène : rien à faire)
            Some(false) if self.micro.est_coupe() => drop(self.micro.couper(false)),
            _ => {}
        }
        if garde(|s| s.notifications) {
            reste.notifications = a.notifications;
        } else if let Some(n) = a.notifications {
            scenes::notifications::ecrire(n);
        }
        if !garde(|s| s.hud || s.hud_masque) {
            self.hud.scene(None);
        }
        if a.energie && !garde(|s| !s.energie.is_empty()) {
            self.energie.rendre();
            if let Some(p) = plan {
                let _ = self.energie.activer_pour(&p);
            }
        }
        self.energie.fin_scene(a.minuterie && !garde(|s| s.minuterie > 0 || s.fin_video), a.anti_veille && !garde(|s| s.anti_veille));
        if garde(|s| s.medias) {
            reste.medias = a.medias;
        } else {
            self.presence.reprendre_medias(&a.medias);
        }
        if garde(|s| s.priorites) {
            reste.priorites = a.priorites;
        } else {
            self.presence.retablir_priorites(&a.priorites);
        }
        if garde(|s| s.vigie) {
            reste.vigie = a.vigie;
        } else if a.vigie {
            scenes::vigie(false);
        }
        if a.led && !garde(|s| !s.led.is_empty()) {
            self.led.effet_scene(None);
        }
        self.maj_tray();
        reste
    }

    /// La scène Dodo s'arrête d'elle-même une fois la nuit passée et l'utilisateur revenu (sinon
    /// l'écran resterait en Grotte et les LED éteintes toute la journée).
    fn tick_dodo(&mut self, minute: i64) {
        let nuit = self.presence.nuit();
        let Some((debut, vue)) = self.dodo.as_mut() else { return };
        *vue |= nuit;
        if !nuit && (*vue || minute - *debut >= 240) && !self.presence.absent() {
            self.reveiller_dodo();
        }
    }

    fn reveiller_dodo(&mut self) {
        if let (Some(_), Some(i)) = (self.dodo, self.scenes.active) {
            crate::journal::cause(tr!("réveil"));
            self.basculer_scene(i);
        }
    }

    pub fn menu(&mut self, id: u32) -> Option<String> {
        crate::journal::cause(tr!("menu de l'icône"));
        Some(match id {
            menu::URGENCE => self.urgence(),
            menu::SORTIE => self.son.sortie_suivante(),
            menu::MICRO => self.micro.basculer(),
            menu::HUD => self.hud.basculer(),
            menu::LED => self.led.basculer(),
            menu::MINUTERIE => self.energie.annuler_minuterie()?,
            menu::QUITTER => {
                self.out.quit = true;
                return None;
            }
            i if (menu::SCENE..menu::SCENE + 50).contains(&i) => self.basculer_scene((i - menu::SCENE) as usize),
            i if (menu::NIVEAU..menu::NIVEAU + 50).contains(&i) => self.ecran.niveau((i - menu::NIVEAU) as usize),
            _ => return None,
        })
    }

    /// Menu de l'icône et infobulle, refaits quand l'état change.
    pub fn maj_tray(&mut self) {
        let mut m = vec![tray::Item::new(menu::OUVRIR, tr!("Ouvrir Control")), tray::Item::sep()];
        let actuel = self.ecran.niveau_actuel();
        for (i, n) in self.ecran.r.niveaux.iter().enumerate() {
            m.push(tray::Item::new(menu::NIVEAU + i as u32, ecran::panneau::nom_niveau(&n.nom)).coche(actuel == Some(i)));
        }
        m.push(tray::Item::sep());
        for (i, s) in self.scenes.r.scenes.iter().enumerate() {
            m.push(tray::Item::new(menu::SCENE + i as u32, tr!("Scène {s}", s = tr!(&s.nom))).coche(self.scenes.active == Some(i)));
        }
        m.push(tray::Item::sep());
        m.push(tray::Item::new(menu::SORTIE, tr!("Sortie audio suivante")));
        m.push(tray::Item::new(menu::MICRO, tr!("Micro coupé")).coche(self.micro.est_coupe()));
        m.push(tray::Item::new(menu::HUD, tr!("HUD : afficher")));
        m.push(tray::Item::new(menu::LED, tr!("LED allumées")).coche(self.led.allumees()));
        m.push(tray::Item::sep());
        m.push(tray::Item::new(menu::URGENCE, tr!("Urgence")));
        if let Some(r) = self.maj.disponible() {
            m.push(tray::Item::new(menu::MAJ, tr!("Mettre à jour ({v})", v = r.tag)));
        }
        m.push(tray::Item::new(menu::QUITTER, tr!("Quitter Control")));
        tray::set_menu(m);
        let mut tip = format!("Control — {} · {}", self.ecran.resume(), self.son.resume());
        if let Some(i) = self.scenes.active {
            tip.push_str(&format!(" · {}", tr!("scène {s}", s = self.scenes.nom(i))));
        }
        if self.micro.est_coupe() {
            tip.push_str(&format!(" · {}", tr!("micro coupé")));
        }
        if self.energie.anti_veille_active() {
            tip.push_str(&format!(" · {}", tr!("Anti-veille").to_lowercase()));
        }
        // l'icône montre le plus important des trois
        tray::set_pastille(match (self.micro.est_coupe(), self.scenes.active.is_some(), self.energie.anti_veille_active()) {
            (true, ..) => tray::Pastille::Micro,
            (_, true, _) => tray::Pastille::Scene,
            (.., true) => tray::Pastille::Veille,
            _ => tray::Pastille::Aucune,
        });
        let p = self.presence.resume();
        if !p.is_empty() {
            tip.push_str(&format!(" · {p}"));
        }
        if tip != self.tip {
            tray::set_tip(&tip);
            self.tip = tip;
            // état pour `--etat --json`
            let j = serde_json::json!({
                "lance": true,
                "scene": self.scenes.active.and_then(|i| self.scenes.r.scenes.get(i)).map(|s| s.id.clone()),
                "micro_coupe": self.micro.est_coupe(),
            })
            .to_string();
            if j != self.etat_ecrit {
                let _ = std::fs::create_dir_all(crate::stockage::dossier());
                let _ = socle::paths::write_jetable(&crate::stockage::dossier().join("centre-etat.json"), j.as_bytes());
                self.etat_ecrit = j;
            }
        }
    }

    /// Ce que Control a changé et qu'il faudrait remettre s'il ne se fermait pas proprement (le micro
    /// et le rétroéclairage ont leur propre fichier). None : rien.
    fn a_retablir(&self) -> Option<serde_json::Value> {
        let (s, plan, affichage) = (&self.scenes.avant, &self.energie.avant, self.affichage.change());
        let rien = s.hdr.is_empty() && s.sortie.is_none() && s.entree.is_none() && s.notifications.is_none() && plan.is_none() && !affichage;
        (!rien).then(|| serde_json::json!({
            "plan": plan,
            "notifications": s.notifications,
            "affichage": affichage,
            "hdr": s.hdr,
            "sortie": s.sortie,
            "entree": s.entree,
        }))
    }

    /// `a-retablir.json`, écrit quand ça change, relu au lancement suivant.
    fn noter_a_retablir(&mut self) {
        let j = self.a_retablir();
        if self.a_retablir == j {
            return;
        }
        let f = crate::stockage::dossier().join("a-retablir.json");
        match &j {
            None => drop(std::fs::remove_file(f)),
            Some(j) => {
                let _ = std::fs::create_dir_all(crate::stockage::dossier());
                let _ = socle::paths::write_atomic(&f, j.to_string().as_bytes());
            }
        }
        self.a_retablir = j;
    }

    /// Lancement après un plantage ou un arrêt de Windows : remet ce que Control avait changé.
    fn reprendre(&mut self) {
        let f = crate::stockage::dossier().join("a-retablir.json");
        let Some(j) = std::fs::read(&f).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { return };
        self.remettre(&j);
        let _ = std::fs::remove_file(f);
        avis::info(tr!("Réglages remis"));
    }

    fn remettre(&mut self, j: &serde_json::Value) {
        if let Some(p) = j["plan"].as_str() {
            self.energie.avant = Some(p.to_string());
            self.energie.rendre();
        }
        if let Some(n) = j["notifications"].as_u64().filter(|_| !crate::stockage::essai()) {
            scenes::notifications::ecrire(n as u32);
        }
        if let Ok(h) = serde_json::from_value::<Vec<(String, bool)>>(j["hdr"].clone()) {
            self.ecran.rendre_hdr(&h);
        }
        if let Some(s) = j["sortie"].as_str() {
            self.son.sortie_nommee(s);
        }
        if let Some(e) = j["entree"].as_str() {
            self.ecran.rendre_entree(e);
        }
        if j["affichage"].as_bool() == Some(true) {
            self.affichage.revenir_defaut();
        }
    }

    pub fn premier_plan(&mut self, pid: u32, exe: String, hwnd: isize) -> Option<String> {
        crate::journal::cause(tr!("premier plan : {exe}", exe = tray::cle(&exe)));
        if let Some(f) = self.jeux.premier_plan(pid, &exe) {
            if !f.affichage.is_empty()
                && let Err(e) = self.affichage.appliquer(&f.affichage) {
                    avis::erreur(e);
                }
            if !f.energie.is_empty()
                && let Err(e) = self.energie.activer_pour(&f.energie) {
                    avis::erreur(e);
                }
            let mut avant = std::mem::take(&mut self.scenes.avant);
            self.poser_hdr(f.hdr, &mut avant);
            self.poser_sortie(&f.sortie, &mut avant);
            self.scenes.avant = avant;
            tray::attendre_fin(pid);
        }
        if self.scenes.r.jeu_auto && self.jeu_scene.is_none() && self.scenes.active.is_none()
            && self.jeux.fiche(&exe).is_some_and(jeux::Fiche::jeu)
            && let Some(i) = self.scenes.trouver("jeu") {
                self.basculer_scene(i);
                self.jeu_scene = Some(pid);
                tray::attendre_fin(pid);
            }
        let t = self.son.premier_plan(pid, &exe);
        self.led.effet_jeu(self.jeux.led(&exe));
        self.ecran.premier_plan(exe, hwnd);
        t
    }

    pub fn fin(&mut self, pid: u32) {
        self.son.fin(pid);
        if self.jeu_scene == Some(pid) {
            self.jeu_scene = None;
            // (une autre scène lancée depuis reste)
            if let Some(i) = self.scenes.active.filter(|i| self.scenes.trouver("jeu") == Some(*i)) {
                self.basculer_scene(i);
            }
        }
        let Some(e) = self.jeux.fin(pid).map(|e| e.fiche) else { return };
        // un autre jeu à fiche encore lancé, ou la scène active, garde la main
        let scene = self.scenes.active.and_then(|i| self.scenes.r.scenes.get(i)).cloned().unwrap_or_default();
        let choisi = |s: &String| Some(s.clone()).filter(|s| !s.is_empty());
        if !e.affichage.is_empty() {
            match self.jeux.demande(|f| choisi(&f.affichage)) {
                Some(m) => drop(self.affichage.appliquer(&m)),
                None => self.affichage.rendre(),
            }
        }
        if !e.energie.is_empty() {
            let plan = if scene.energie == "max" { self.energie.plus_performant() } else { choisi(&scene.energie) };
            match self.jeux.demande(|f| choisi(&f.energie)).or(plan) {
                Some(p) => drop(self.energie.activer_pour(&p)),
                None => self.energie.rendre(),
            }
        }
        let mut avant = std::mem::take(&mut self.scenes.avant);
        if e.hdr.is_some() {
            match self.jeux.demande(|f| f.hdr).or(scene.hdr) {
                Some(h) => self.poser_hdr(Some(h), &mut avant),
                None => self.ecran.rendre_hdr(&std::mem::take(&mut avant.hdr)),
            }
        }
        if !e.sortie.is_empty() {
            match self.jeux.demande(|f| choisi(&f.sortie)).or(choisi(&scene.sortie)) {
                Some(s) => self.poser_sortie(&s, &mut avant),
                None => self.rendre_sortie(&mut avant),
            }
        }
        self.scenes.avant = avant;
    }

    /// Commande de la ligne de commande (instance unique ou relais). (code, texte).
    pub fn args(&mut self, args: &[String]) -> (i32, String) {
        crate::journal::cause(tr!("commande {a}", a = args.iter().filter(|a| a.starts_with("--")).take(2).cloned().collect::<Vec<_>>().join(" ")));
        let r = crate::cli::executer(self, args);
        self.maj_tray();
        // celui qui a lancé la commande peut relire l'état tout de suite
        self.ecran.poser_etat(true);
        r
    }

    pub fn tick(&mut self, ctx: &egui::Context) -> Option<Duration> {
        let p = [self.tick_presence(), self.tick_nu()].into_iter().flatten().min();
        self.tick_dodo(ecran::panneau::horloge().epoch_min);
        if !self.presence.en_soiree() {
            self.ecran.oublier_rappels();
        }
        let mut t = [self.ecran.tick(), self.son.tick(), self.micro.tick(), self.affichage.tick(), self.energie.tick(), p].into_iter().flatten().min();
        if self.sale {
            self.sale = false;
            if let Err(e) = crate::stockage::sauver("centre", &self.r) {
                avis::erreur(e);
            }
        }
        self.scenes.flush();
        self.jeux.flush();
        self.hud.flush();
        // infobulle : la transition de l'écran avance toute seule
        if t.is_some_and(|d| d > Duration::from_secs(30)) || t.is_none() {
            t = Some(Duration::from_secs(30));
        }
        // LED : suivent le niveau de l'écran, automatique ou choisi (sans profil de jeu ni
        // scène, qui ont leur propre réglage de LED)
        // (au démarrage, luminosité réglée à la main entre deux niveaux : celui de l'heure, sinon
        // les LED s'allumeraient en pleine nuit)
        let n = self.ecran.niveau_de_fond().or_else(|| if self.led.sans_niveau() { self.ecran.niveau_auto() } else { None });
        self.led.fondu = Duration::from_millis(self.ecran.r.fondu_ms as u64);
        if self.renvoi_led.is_some_and(|r| std::time::Instant::now() >= r) {
            self.renvoi_led = None;
            self.led.renvoyer();
        }
        if let Some(d) = self.led.tick(n.as_deref()) {
            t = t.map(|t| t.min(d));
        }
        self.son.vumetre(self.vumetre());
        self.tick_batteries();
        self.tick_maj(ctx);
        // un tour de boucle par mouvement de souris sur le panneau : dix fois par seconde suffisent
        let reste = VERIFIER.saturating_sub(self.verifie.map_or(VERIFIER, |v| v.elapsed()));
        if reste.is_zero() {
            self.verifie = Some(std::time::Instant::now());
            self.maj_tray();
            self.noter_a_retablir();
        } else {
            t = t.map(|t| t.min(reste));
        }
        crate::journal::oublier();
        t
    }

    /// Le système a peut-être remis l'écran ou les LED à zéro : sortie de veille, écran
    /// rallumé, affichage changé. On vérifie et on remet l'état voulu, rien d'autre.
    pub fn systeme(&mut self, quoi: tray::Systeme) {
        crate::journal::cause(match quoi {
            tray::Systeme::Veille => tr!("sortie de veille"),
            tray::Systeme::EcranAllume => tr!("écran rallumé"),
            tray::Systeme::Affichage => tr!("affichage changé"),
        });
        if quoi == tray::Systeme::Affichage {
            self.ecran.recharger();
        }
        self.ecran.verifier_bientot();
        if quoi == tray::Systeme::Veille {
            self.led.renvoyer();
            self.energie.reveil();
            // endormi avec le PC, réveillé après l'heure du réveil : la scène est finie
            if !self.presence.nuit() {
                self.reveiller_dodo();
            }
        }
    }

    pub fn flush(&mut self) {
        self.ecran.flush();
        self.son.flush();
        self.micro.flush();
        self.affichage.flush();
        self.energie.flush();
        self.scenes.flush();
        self.jeux.flush();
        self.hud.flush();
        self.led.flush();
        self.batteries.flush();
        self.presence.flush();
        self.nu.flush();
        if std::mem::take(&mut self.sale) {
            let _ = crate::stockage::sauver("centre", &self.r);
        }
    }

    pub fn on_show(&mut self) {
        if self.sans_audio && let Ok(w) = ouvrir_son().pret(Duration::from_millis(300)) {
            self.sans_audio = false;
            self.son.brancher(Box::new(w));
        }
        self.son.on_show();
        self.ecran.on_show();
    }

    /// L'onglet Son est à l'écran (en grand : le mini-panneau n'a pas de vumètre).
    pub fn vumetre(&self) -> bool {
        self.visible && !self.en_mini && self.r.onglet == Onglet::Son
    }

    pub fn on_hide(&mut self) {
        if self.suspendus {
            self.suspendus = false;
            self.fin_saisie = true;
            self.enregistrer_raccourcis();
        }
        self.flush();
    }

    /// Fin propre : tout à la normale. Windows qui s'arrête ne laisse que 4,5 s : les réglages
    /// d'abord, pas de fondu, et la résolution (changée pour la session seulement) part avec elle.
    pub fn quitter(&mut self) {
        self.fermer(socle::arret::en_cours());
    }

    fn fermer(&mut self, windows_s_arrete: bool) {
        self.flush();
        // le bureau revient avec Control ; si Windows s'arrête, il reviendra tout seul (l'état reste
        // noté, au cas où l'arrêt serait annulé)
        if self.nu.moteur.actif() && !windows_s_arrete {
            self.nu.moteur.retablir();
        }
        // un jeu encore lancé ne garde ni le HDR ni la sortie de sa fiche
        let jeu = !std::mem::take(&mut self.jeux.en_cours).is_empty();
        if self.scenes.active.take().is_some() || jeu {
            self.fin_scene(None);
        }
        self.son.quitter();
        if !windows_s_arrete {
            self.affichage.retablir();
        }
        self.energie.urgence();
        self.micro.urgence();
        self.presence.ecrire(true);
        self.flush();
        // en fondu (5 s au plus : la version suivante et Copper en attendent 15), puis
        // rétroéclairage d'origine remis tout de suite (le thread DDC ne survit pas à la sortie)
        self.ecran.quitter(!windows_s_arrete);
        if !crate::stockage::essai() {
            ecran::ecran::urgence();
        }
        self.hud.arreter();
        self.led.quitter();
        let _ = std::fs::remove_file(crate::stockage::dossier().join("a-retablir.json"));
    }

    // --- présence : absent, calcul d'IA, soir -------------------------------------------------

    /// Toutes les 15 s au plus (et à chaque verrouillage) : ce que la présence demande.
    fn tick_presence(&mut self) -> Option<Duration> {
        let now = std::time::Instant::now();
        if self.rappel_hud.is_some_and(|t| now >= t) {
            self.rappel_hud = None;
            hud::overlay::message(None);
            self.hud.rappel(false);
        }
        if now >= self.presence_suivante || self.presence.revenu() {
            let a = self.presence.tick();
            self.appliquer_presence(a);
            // rien d'activé : seulement le temps de présence du jour, toutes les 5 min
            self.presence_suivante = now + self.presence.reveil()?.max(presence::SONDAGE);
        }
        // absent : un coup d'œil par seconde, pour que le micro revienne avec l'utilisateur
        Some(self.presence_suivante.saturating_duration_since(now).min(self.presence.reveil()?))
    }

    /// Batterie faible : un petit message, retenu tant que l'utilisateur joue, regarde en plein
    /// écran ou n'est pas là (il part ensuite, au plus 30 s après).
    fn tick_batteries(&mut self) {
        self.batteries.recevoir();
        let jeu = self.scenes.trouver("jeu");
        let mode_jeu = jeu.is_some() && self.scenes.active == jeu;
        let (hud, absent) = (&self.hud, self.presence.absent());
        if let Some(t) = self.batteries.alerte(|| mode_jeu || absent || (!crate::stockage::essai() && (tray::occupe() || hud.en_jeu()))) {
            avis::alerte(t);
        }
        self.batteries.flush();
    }

    pub fn session(&mut self, verrou: bool) -> Option<String> {
        crate::journal::cause(if verrou { tr!("session verrouillée") } else { tr!("session déverrouillée") });
        if !verrou {
            self.ecran.verifier_bientot();
        }
        let a = self.presence.session(verrou);
        self.appliquer_presence(a);
        None
    }

    fn appliquer_presence(&mut self, actions: Vec<presence::Action>) {
        let test = crate::stockage::essai();
        for a in actions {
            match a {
                presence::Action::Partir => {
                    crate::journal::cause(tr!("absence"));
                    self.led.absent = self.presence.r.absent_led;
                    if self.presence.r.absent_micro && !self.micro.est_coupe() {
                        self.micro.couper_sans_son(true);
                        self.micro.temporaire();
                        self.micro_absent = true;
                    }
                }
                presence::Action::Revenir => {
                    crate::journal::cause(tr!("retour d'absence"));
                    self.led.absent = false;
                    if std::mem::take(&mut self.micro_absent) {
                        self.micro.couper_sans_son(false);
                    }
                    // le calcul d'IA tournait pour l'absence : tout revient
                    let ia = self.scenes.trouver("ia");
                    if let Some(i) = ia.filter(|i| self.scenes.active == Some(*i)) {
                        self.basculer_scene(i);
                    }
                    self.presence.ia_auto = false;
                    if let Some(m) = self.calcul_fini.take() {
                        avis::ok(m);
                    }
                }
                presence::Action::EteindreEcran => {
                    if !test {
                        tray::eteindre_ecran();
                    }
                }
                presence::Action::IaDebut => {
                    crate::journal::cause(tr!("calcul d'IA"));
                    if let Some(i) = self.scenes.trouver("ia").filter(|_| self.scenes.active.is_none()) {
                        self.basculer_scene(i);
                    } else {
                        self.presence.ia_auto = false;
                    }
                }
                presence::Action::IaFin(d) => {
                    crate::journal::cause(tr!("calcul d'IA fini"));
                    let m = tr!("IA terminée · {d}", d = duree(d));
                    if self.presence.ia_auto {
                        if let Some(i) = self.scenes.trouver("ia").filter(|i| self.scenes.active == Some(*i)) {
                            self.basculer_scene(i);
                        }
                        self.presence.ia_auto = false;
                    }
                    avis::ok(m.clone());
                    self.calcul_fini = Some(m);
                }
                presence::Action::Rappel(t, sursis) => {
                    crate::journal::cause(tr!("rappel du soir"));
                    rappel::montrer(&t, sursis);
                    if self.presence.r.baisse > 0 {
                        self.ecran.assombrir(self.presence.r.baisse);
                    }
                }
                presence::Action::RappelHud(t) => {
                    hud::overlay::message(Some(t));
                    self.hud.rappel(true);
                    self.rappel_hud = Some(std::time::Instant::now() + Duration::from_secs(60));
                }
            }
        }
        self.maj_tray();
    }

    /// Clic sur le rappel du soir.
    pub fn rappel(&mut self, n: u8) -> Option<String> {
        Some(match n {
            0 if self.presence.sursis() => tr!("Encore 10 min").into(),
            0 => tr!("Plus de sursis").into(),
            _ => self.rituel(),
        })
    }

    /// Rituel du soir : scène Dodo (état enregistré, applis du soir fermées, écran Grotte, LED
    /// éteintes, veille à la fin de la vidéo), plus de rappel ce soir.
    pub fn rituel(&mut self) -> String {
        crate::journal::cause(tr!("rituel du soir"));
        self.presence.rituel_fait();
        self.ecran.oublier_rappels();
        rappel::cacher();
        let Some(i) = self.scenes.trouver("dodo") else { return String::new() };
        if self.scenes.active == Some(i) {
            return tr!("Déjà lancé").into();
        }
        self.basculer_scene(i);
        tr!("Bonne nuit").into()
    }

    pub fn ouvrir_onglet(&mut self, o: Onglet) {
        if self.r.onglet != o {
            self.r.onglet = o;
            self.sale = true;
        }
    }

    // --- palette ----------------------------------------------------------------------------

    fn commandes(&self) -> Vec<Command> {
        let mut v: Vec<Command> = Onglet::TOUS.iter().map(|o| Command::new(format!("onglet.{}", o.id()), tr!("Aller à : {o}", o = o.nom())).group(tr!("Onglets"))).collect();
        for (i, s) in self.scenes.r.scenes.iter().enumerate() {
            v.push(Command::new(format!("scene.{i}"), tr!("Scène {s}", s = tr!(&s.nom))).keys(socle::i18n::keys(&s.raccourci)).group(tr!("Scènes")));
        }
        for (id, nom) in self.ecran.commandes() {
            v.push(Command::new(id, nom).group(tr!("Écran")));
        }
        for (id, nom) in self.led.commandes() {
            v.push(Command::new(id, nom).group(tr!("LED")));
        }
        for (a, t) in &self.r.raccourcis {
            if *a != Act::Panneau {
                v.push(Command::new(format!("act.{a:?}"), a.nom()).keys(socle::i18n::keys(t)).group(tr!("Actions")));
            }
        }
        v.extend(self.hab.commandes());
        v.extend(socle::i18n::commands());
        v.push(Command::new("aide", tr!("Aide")).keys("F1").group(tr!("Fenêtre")));
        v.push(Command::new("fermer", tr!("Fermer")).keys(socle::i18n::keys("Échap")).group(tr!("Fenêtre")));
        v.push(Command::new("molette", tr!("Molette sur l'icône")).group(tr!("Fenêtre")).enabled(false));
        v.push(Command::new("rituel", tr!("Rituel du soir")).group(tr!("Scènes")));
        v.push(Command::new("quitter", tr!("Quitter Control")).group(tr!("Fenêtre")));
        v
    }

    fn commande(&mut self, id: &str, ctx: &egui::Context) {
        crate::journal::cause("Ctrl+K");
        match self.hab.executer(ctx, id) {
            Some(socle::theme::Retour::OuvrirApparence) => return self.ouvrir_onglet(Onglet::Reglages),
            Some(socle::theme::Retour::Fait) => return,
            None => {}
        }
        if let Some(o) = id.strip_prefix("onglet.").and_then(|o| Onglet::TOUS.into_iter().find(|x| x.id() == o)) {
            return self.ouvrir_onglet(o);
        }
        if let Some(i) = id.strip_prefix("scene.").and_then(|i| i.parse().ok()) {
            let t = self.basculer_scene(i);
            return avis::info(t);
        }
        if let Some(t) = self.ecran.commande_id(id).or_else(|| self.led.commande_id(id)) {
            return avis::info(t);
        }
        if let Some(a) = id.strip_prefix("act.").and_then(|a| Act::TOUS.into_iter().find(|x| format!("{x:?}") == a)) {
            if let Some(i) = self.r.raccourcis.iter().position(|(b, _)| *b == a)
                && let Some(t) = self.raccourci(i) {
                    avis::info(t);
                }
            return;
        }
        if let Some(code) = socle::i18n::run_command(id) {
            self.r.langue = code.into();
            self.sale = true;
            self.maj_tray();
            return;
        }
        match id {
            "aide" => self.aide = true,
            "fermer" => self.out.hide = true,
            "quitter" => self.out.quit = true,
            "rituel" => avis::info(self.rituel()),
            _ => {}
        }
    }

    /// Bouton soleil / lune : raccourci vers le thème clair ou sombre (enregistré via `modifie`).
    fn theme(&mut self, ctx: &egui::Context) {
        let m = if self.hab.sombre() { ModeTheme::Clair } else { ModeTheme::Sombre };
        self.hab.set_mode_theme(ctx, m);
        self.pal = *self.hab.palette();
    }

    // --- dessin -----------------------------------------------------------------------------

    pub fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.hab.debut(&ctx);
        self.pal = *self.hab.palette();
        let e = dessin::Etat { image: self.hab.avec_image(), sombre: self.hab.sombre(), pal: Some(self.pal), arrondi: self.hab.arrondi() as f32, arrondi_choisi: self.hab.apparence.arrondi.is_some(), densite: self.hab.densite(), texte: self.hab.apparence.taille_texte };
        dessin::style(&ctx, e);
        self.debut_maj(&ctx);
        for (g, t) in avis::prendre() {
            match g {
                avis::Genre::Info | avis::Genre::Alerte => self.toasts.info(t),
                avis::Genre::Ok => self.toasts.ok(t),
                avis::Genre::Erreur => self.toasts.error(t),
            }
        }
        if std::mem::take(&mut self.fin_saisie) {
            let n = self.scenes.r.scenes.len();
            ctx.data_mut(|d| [raccourcis::id_editeur(), raccourcis::id_nu()].into_iter().chain((0..n).map(raccourcis::id_scene)).for_each(|i| d.remove::<usize>(i)));
        }
        let saisie = self.saisie(&ctx);
        // pendant la saisie d'un raccourci, ses touches vont à l'éditeur seulement
        if !saisie {
            self.palette.handle_shortcut(&ctx);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F1)) {
            self.aide = !self.aide;
        }
        // Échap pendant la saisie d'un raccourci l'annule seulement
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !self.palette.is_open() && !self.aide && !saisie {
            self.out.hide = true;
        }
        // Ctrl+1…9 : onglets (touche physique, marche en AZERTY)
        if let Some(o) = (!saisie).then(|| socle::keys::consume_ctrl_digit(&ctx)).flatten().and_then(|d| Onglet::TOUS.get((d as usize).wrapping_sub(1))) {
            self.ouvrir_onglet(*o);
        }
        // une image déposée sur la fenêtre devient le fond (l'onglet Réglages le gère lui-même)
        if self.r.onglet != Onglet::Reglages {
            self.hab.gerer_depot(&ctx);
        }
        let pal = self.pal;
        let s = ui.max_rect();
        // colonne (maquette A : marge 16, largeur 210)
        let col = Rect::from_min_size(s.min + vec2(16.0, 16.0), vec2(210.0, s.height() - 32.0));
        self.colonne(ui, col, &pal);
        if self.r.onglet == Onglet::Accueil {
            // accueil (maquette B) : l'heure en haut, puis des tuiles séparées, le fond visible
            // entre elles ; grille de 96 points du haut à 30 du bas, 36 à droite
            let z = Rect::from_min_max(pos2(col.right() + 20.0, s.top() + 96.0), pos2(s.right() - 36.0, s.bottom() - 30.0));
            self.horloge(ui, pos2(z.left(), s.top() + 42.0));
            // batteries : à droite de l'heure, rien si aucun appareil n'est connecté
            if self.batteries.accueil(ui, &pal, Rect::from_min_max(pos2(z.left() + 130.0, s.top() + 16.0), pos2(z.right(), s.top() + 68.0))) {
                self.ouvrir_onglet(Onglet::Energie);
            }
            self.accueil(ui, &pal, z);
        } else {
            let panneau = Rect::from_min_max(pos2(col.right() + 20.0, s.top() + 16.0), pos2(s.right() - 16.0, s.bottom() - 16.0));
            // autres onglets : un panneau de verre
            dessin::verre(ui, &pal, panneau, self.hab.arrondi() as f32);
            let dedans = panneau.shrink2(vec2(28.0, 20.0) * self.hab.densite());
            ui.scope_builder(egui::UiBuilder::new().max_rect(dedans), |ui| {
                let (titre, resume) = self.entete();
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(titre).font(dessin::fd(26.0)).color(pal.text));
                    ui.add_space(10.0);
                    ui.add(egui::Label::new(egui::RichText::new(resume).size(13.5).color(pal.muted)).truncate());
                });
                let e = (12.0 * self.hab.densite()).round();
                ui.add_space(e);
                dessin::filet(ui);
                ui.add_space(e);
                let mut zone = egui::ScrollArea::vertical().auto_shrink([false, false]);
                // (gardé : le contenu n'a sa hauteur qu'après quelques images)
                if let Some(y) = self.defiler {
                    zone = zone.vertical_scroll_offset(y);
                }
                zone.show(ui, |ui| self.contenu(ui, &pal));
            });
        }
        let cmds = if self.palette.is_open() || self.aide { self.commandes() } else { vec![] };
        if let Some(id) = self.palette.show(&ctx, &pal, &cmds) {
            self.commande(&id, &ctx);
        }
        socle::ui::help_window(&ctx, &pal, &mut self.aide, &cmds);
        self.toasts.ui(ui, &pal);
        // mise à jour : en bas, quel que soit l'onglet
        egui::Area::new(Id::unique("maj")).order(egui::Order::Foreground).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -24.0)).show(&ctx, |ui| {
            ui.set_width(560.0);
            self.maj.bandeau(ui, &pal);
        });
        if self.hab.modifie() {
            self.r.apparence = self.hab.apparence.clone();
            self.sale = true;
        }
        // saisie d'un raccourci : les raccourcis globaux du Centre sont libérés (sinon Windows
        // les garde pour lui et l'éditeur ne les voit pas), puis réenregistrés
        let saisie = self.r.onglet == Onglet::Reglages && self.saisie(&ctx);
        if saisie != self.suspendus {
            self.suspendus = saisie;
            if !crate::stockage::essai() {
                if saisie {
                    tray::set_raccourcis(Vec::new(), None, None);
                } else {
                    self.enregistrer_raccourcis();
                }
            }
        }
    }

    /// Un raccourci est en train d'être tapé (liste des réglages, ou celui d'une scène).
    fn saisie(&self, ctx: &egui::Context) -> bool {
        let n = self.scenes.r.scenes.len();
        ctx.data(|d| [raccourcis::id_editeur(), raccourcis::id_nu()].into_iter().chain((0..n).map(raccourcis::id_scene)).any(|i| d.get_temp::<usize>(i).is_some()))
    }

    /// Taille du mini-panneau, ou de la fenêtre de « Windows nu » qui prend sa place.
    pub fn mini_taille(&self) -> egui::Vec2 {
        if self.nu.montree() { self.nu.taille() } else { vec2(MINI, self.mini_hauteur()) }
    }

    fn mini_hauteur(&self) -> f32 {
        let n = self.son.sorties.len().min(MINI_SORTIES) as f32;
        16.0 + 2.0 * 44.0 + 10.0 + n * 42.0 + if n > 0.0 { 10.0 } else { 0.0 } + 46.0 + 10.0 + 36.0 + 12.0
    }

    /// Mini-panneau : luminosité, volume, sortie. La molette règle la ligne survolée.
    pub fn mini(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.hab.debut(&ctx);
        self.pal = *self.hab.palette();
        let p = self.pal;
        dessin::style(&ctx, dessin::Etat { image: false, sombre: self.hab.sombre(), pal: Some(p), arrondi: self.hab.arrondi() as f32, arrondi_choisi: self.hab.apparence.arrondi.is_some(), densite: 1.0, texte: self.hab.apparence.taille_texte });
        for (g, t) in avis::prendre() {
            if g == avis::Genre::Erreur { self.toasts.error(t) } else { self.toasts.info(t) }
        }
        let echap = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        if self.nu.montree() {
            if echap && self.nu.apercu.is_some() {
                self.nu.fermer_apercu();
            }
            if let Some(g) = self.nu.ui(ui, &p) {
                self.geste_nu(g);
            }
            self.toasts.ui(ui, &p);
            return;
        }
        self.out.hide = echap;
        crate::journal::cause(tr!("mini-panneau"));
        let z = ui.max_rect().shrink2(vec2(16.0, 12.0));
        let mut y = z.top() + 4.0;
        // une ligne : icône (clic), curseur, valeur
        let mut ligne = |ui: &mut Ui, id: &str, ic: Icon, bulle: &str, v: &mut f32, plage: std::ops::RangeInclusive<f32>, pas: f32, texte: String| -> (bool, bool) {
            let r = Rect::from_min_size(pos2(z.left(), y), vec2(z.width(), 40.0));
            y += 44.0;
            let b = ui.put(Rect::from_center_size(pos2(r.left() + 14.0, r.center().y), vec2(28.0, 28.0)), |ui: &mut Ui| icons::button(ui, ic, 28.0, Look::tool(&p), bulle));
            let mut change = false;
            ui.scope_builder(egui::UiBuilder::new().id_salt(id).max_rect(Rect::from_min_max(pos2(r.left() + 36.0, r.center().y - 12.0), pos2(r.right() - 50.0, r.center().y + 12.0))), |ui| {
                change = dessin::curseur(ui, v, plage.clone(), r.width() - 86.0).changed();
            });
            let n = dessin::crans(ui, r, Id::unique(("mini.molette", id.to_string())));
            if n != 0.0 {
                *v = (*v + n * pas).clamp(*plage.start(), *plage.end());
                change = true;
            }
            ui.painter().text(pos2(r.right() - 2.0, r.center().y), Align2::RIGHT_CENTER, texte, dessin::fb(13.0), p.text);
            (change, b.clicked())
        };
        let pos = self.ecran.position();
        let mut v = pos as f32;
        let (change, clic) = ligne(ui, "ecran", Icon::Sun, tr!("Niveau suivant"), &mut v, 3.0..=200.0, 5.0, format!("{} %", if pos > 100 { pos - 100 } else { pos }));
        if change && v.round() as u8 != pos {
            self.ecran.regler_position(v.round() as u8);
        }
        if clic {
            self.ecran.suivant();
        }
        let (g, muet) = self.son.general();
        let mut v = g * 100.0;
        let texte = if muet { tr!("muet").to_string() } else { format!("{} %", v.round()) };
        let (change, clic) = ligne(ui, "volume", if muet { Icon::Mute } else { Icon::Volume }, if muet { tr!("Rétablir le son") } else { tr!("Couper le son") }, &mut v, 0.0..=100.0, 2.0, texte);
        if change {
            self.son.regler_general(v / 100.0);
        }
        if clic {
            self.son.general_muet(!muet);
        }
        let filet = |ui: &Ui, y: f32| ui.painter().hline(z.x_range(), y + 4.0, Stroke::new(1.0, p.border));
        filet(ui, y);
        y += 10.0;
        let mut choisie = None;
        for (i, s) in self.son.sorties.iter().take(MINI_SORTIES).enumerate() {
            let r = Rect::from_min_size(pos2(z.left(), y), vec2(z.width(), 38.0));
            y += 42.0;
            if ligne_sortie(ui, &p, r, Id::unique(("mini.sortie", i)), s, self.son.nom(s)).on_hover_text(&s.nom).clicked() && !s.defaut {
                choisie = Some(s.clone());
            }
        }
        if let Some(s) = choisie {
            self.son.choisir_sortie(&s);
        }
        if !self.son.sorties.is_empty() {
            filet(ui, y);
            y += 10.0;
        }
        // micro et scènes : une rangée de ronds
        let (inv, sur_inv) = dessin::inverse(ui);
        let neutre = |h: f32| p.text.gamma_multiply(0.09 + 0.07 * h);
        let n = self.scenes.r.scenes.len().min(MINI_SCENES) + 1;
        let pas = (z.width() / n as f32).min(48.0);
        let mut clic = None;
        for i in 0..n {
            let c = pos2(z.left() + pas * (i as f32 + 0.5), y + 21.0);
            let resp = ui.interact(Rect::from_center_size(c, vec2(pas, 40.0)), Id::unique(("mini.rond", i)), Sense::click());
            let h = anim::t(&ctx, resp.id.with("h"), resp.hovered());
            let bulle = if i == 0 {
                let coupe = self.micro.est_coupe();
                let (fond, trait_) = if coupe { (theme::hex(0xE53B3B), Color32::WHITE) } else { (neutre(h), p.text) };
                ui.painter().circle_filled(c, 18.0, fond);
                crate::micro_icone(ui.painter(), Rect::from_center_size(c, vec2(18.0, 18.0)), trait_, coupe);
                if coupe { tr!("Micro coupé") } else { tr!("Micro actif") }
            } else {
                let (fond, trait_) = if self.scenes.active == Some(i - 1) { (inv, sur_inv) } else { (neutre(h), p.text) };
                dessin::rond(ui, c, 18.0, fond, icone_scene(&self.scenes.r.scenes[i - 1].id), 18.0, trait_);
                self.scenes.nom(i - 1)
            };
            if resp.on_hover_text(bulle).clicked() {
                clic = Some(i);
            }
        }
        y += 46.0;
        match clic {
            Some(0) => drop(self.micro.basculer()),
            Some(i) => avis::info(self.basculer_scene(i - 1)),
            None => {}
        }
        filet(ui, y);
        y += 10.0;
        let r = Rect::from_min_size(pos2(z.left(), y), vec2(z.width(), 36.0));
        let resp = ui.interact(r, Id::unique("mini.grand"), Sense::click());
        let h = anim::t(&ctx, resp.id.with("h"), resp.hovered());
        ui.painter().rect_filled(r, dessin::coin_u8(ui, 12.0), p.text.gamma_multiply(0.07 * h));
        ui.painter().text(pos2(r.left() + 12.0, r.center().y), Align2::LEFT_CENTER, tr!("Ouvrir Control"), dessin::f(13.5), p.text);
        ui.painter().text(pos2(r.right() - 12.0, r.center().y), Align2::RIGHT_CENTER, self.touche(Act::Panneau), dessin::f(12.0), p.muted);
        if resp.clicked() {
            self.out.grand = true;
        }
        self.toasts.ui(ui, &p);
        if self.hab.modifie() {
            self.r.apparence = self.hab.apparence.clone();
            self.sale = true;
        }
    }

    /// Titre de l'onglet et son état en une ligne (des informations réelles, pas de formule).
    fn entete(&mut self) -> (String, String) {
        let o = self.r.onglet;
        let resume = match o {
            // l'accueil n'a pas d'en-tête : ses tuiles disent tout
            Onglet::Accueil => String::new(),
            Onglet::Ecran => self.ecran.resume(),
            Onglet::Son => self.son.resume(),
            Onglet::Micro => self.micro.resume(),
            Onglet::Jeu => self.hud.resume(),
            Onglet::Affichage => self.affichage.resume(),
            Onglet::Energie => self.energie.resume(),
            Onglet::Led => self.led.resume(),
            Onglet::Reglages => String::new(),
        };
        (o.nom().to_string(), resume)
    }

    /// Colonne d'onglets en verre (maquette A) : logo, 9 onglets (Ctrl+1…9), outils en bas.
    fn colonne(&mut self, ui: &mut Ui, col: Rect, pal: &Colors) {
        dessin::verre(ui, pal, col, self.hab.arrondi() as f32);
        let logo = Rect::from_min_size(pos2(col.left() + 18.0, col.top() + 18.0), vec2(34.0, 34.0));
        let tex = logo_texture(ui.ctx(), (logo.width() * ui.ctx().pixels_per_point()).round() as u32);
        ui.painter().image(tex.id(), logo, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        let nom = ui.painter().text(pos2(logo.right() + 12.0, logo.center().y), Align2::LEFT_CENTER, "Control", dessin::fd(19.0), pal.text);
        ui.interact(logo.union(nom), Id::unique("logo"), Sense::hover()).on_hover_text(tr!(socle::i18n::txt::VERSIONS, app = "Control", v = env!("CARGO_PKG_VERSION"), s = socle::VERSION));
        // onglets de hab.ligne() (40 en densité normale), au pas de ligne + 4
        let (ligne, pas) = (self.hab.ligne(), self.hab.ligne() + (4.0 * self.hab.densite()).round());
        let mut y = col.top() + 76.0;
        let coin = dessin::coin_u8(ui, 12.0);
        for (i, o) in Onglet::TOUS.into_iter().enumerate() {
            let r = Rect::from_min_size(pos2(col.left() + 10.0, y), vec2(col.width() - 20.0, ligne));
            y += pas;
            let actif = self.r.onglet == o;
            let resp = ui.interact(r, Id::unique(("onglet", i)), Sense::click());
            if actif {
                ui.painter().rect_filled(r, coin, pal.accent.gamma_multiply(0.9));
            } else {
                anim::fond(ui, r, &resp, false, pal.hover_bg, pal.sel_bg, coin);
            }
            let c = if actif { pal.on_accent } else { pal.text };
            let ic = Rect::from_center_size(pos2(r.left() + 22.0, r.center().y), vec2(17.0, 17.0));
            match o.icone() {
                Some(i) => icons::paint(ui.painter(), ic, i, c),
                None if o == Onglet::Led => led_icone(ui.painter(), ic),
                None => crate::micro_icone(ui.painter(), ic, c, false),
            }
            ui.painter().text(pos2(r.left() + 42.0, r.center().y), Align2::LEFT_CENTER, o.nom(), if actif { dessin::fb(14.0) } else { dessin::f(14.0) }, c);
            ui.painter().text(pos2(r.right() - 12.0, r.center().y), Align2::RIGHT_CENTER, format!("{}", i + 1), dessin::f(11.0), if actif { c.gamma_multiply(0.7) } else { pal.muted.gamma_multiply(0.7) });
            if resp.on_hover_text(format!("Ctrl+{}", i + 1)).clicked() {
                self.ouvrir_onglet(o);
            }
        }
        let bas = Rect::from_min_max(pos2(col.left() + 12.0, col.bottom() - 120.0), pos2(col.right() - 12.0, col.bottom() - 8.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(bas).layout(egui::Layout::bottom_up(egui::Align::Min)), |ui| {
            ui.horizontal(|ui| {
                if icons::button(ui, if self.hab.sombre() { Icon::Sun } else { Icon::Moon }, 28.0, Look::tool(pal), tr!("Thème")).clicked() {
                    let ctx = ui.ctx().clone();
                    self.theme(&ctx);
                }
                if icons::button(ui, Icon::Command, 28.0, Look::tool(pal), tr!("Commandes (Ctrl+K)")).clicked() {
                    self.palette.open();
                }
                if icons::button(ui, Icon::Help, 28.0, Look::tool(pal), tr!("Aide (F1)")).clicked() {
                    self.aide = true;
                }
                if icons::button(ui, Icon::Power, 28.0, Look::tool(pal), tr!("Quitter")).clicked() {
                    self.out.quit = true;
                }
            });
            self.maj.pastille(ui, pal);
        });
    }

    /// Captures de test : mise à jour dans un état donné (`dispo`, `copper`, `encours`, `echec`).
    pub fn montrer_maj(&mut self, etat: &str) {
        use socle::update::{Erreur, Etape, Release};
        let r = Release { version: "9.9.9".into(), tag: "v9.9.9".into(), url: String::new(), page: "https://github.com/Desarrh/control/releases".into(), notes: String::new(), sha256: String::new() };
        let e = match etat {
            "echec" => Etat::Echec(Erreur::Connexion),
            "encours" => Etat::EnCours { etape: Etape::Telechargement, part: 0.42 },
            "terminee" => Etat::Terminee,
            _ => Etat::Repos,
        };
        self.maj.montrer(Some(r), e, etat == "copper");
    }

    /// Installe la version trouvée (menu de l'icône).
    pub fn installer_maj(&mut self, ctx: &egui::Context) {
        self.flush();
        self.maj.installer(ctx);
    }

    /// Recherche quotidienne, réponse reçue, réglages à enregistrer.
    fn debut_maj(&mut self, ctx: &egui::Context) {
        if self.maj.debut(ctx) {
            self.r.maj = self.maj.reglages.clone();
            self.sale = true;
        }
    }

    /// Le fond d'image est encore en préparation.
    pub fn fond_attendu(&self) -> bool {
        !self.hab.fond_actif().source.est_uni() && self.hab.calques().is_none() && self.hab.erreur().is_none()
    }

    /// Ce qui réveille la boucle de fenêtre à chaque changement d'une mise à jour, panneau fermé.
    pub fn reveiller_par(&mut self, f: impl Fn() + Send + Sync + 'static) {
        self.maj.reveiller_par(f);
    }

    /// Panneau ouvert ou fermé : se fermer dès que la nouvelle version tourne, dire une fois près
    /// de l'horloge un échec que personne n'a vu.
    /// Fermé, c'est aussi ici que part la recherche quotidienne (Control reste lancé des jours).
    fn tick_maj(&mut self, ctx: &egui::Context) {
        if !self.visible {
            self.debut_maj(ctx);
        }
        match self.maj.etat() {
            Etat::Terminee => self.out.quit = true,
            Etat::Echec(e) => {
                if !self.visible && !self.echec_dit {
                    avis::erreur(tr!(socle::i18n::txt::MAJ_IMPOSSIBLE, e = e));
                }
                self.echec_dit = true;
            }
            _ => self.echec_dit = false,
        }
        let occupe = self.affichage.change() || self.nu.actif();
        if occupe != self.occupe.is_some() {
            self.occupe = occupe.then(socle::copper::Occupe::nouveau);
        }
    }

    /// L'heure en haut de l'accueil (maquette B). Une seule image par minute, et seulement
    /// panneau ouvert (les demandes d'image panneau fermé sont ignorées).
    fn horloge(&self, ui: &Ui, pos: egui::Pos2) {
        let (h, m, s, ms) = heure_locale();
        // directement sur Spotlight (image voilée, fond de départ) ; une zone de verre sur les autres
        if self.hab.fond_actif().source != theme::fond::Source::Spotlight && self.hab.avec_image() {
            let t = ui.painter().layout_no_wrap("00:00".into(), dessin::fd(26.0), self.pal.text).size();
            let r = Rect::from_min_size(pos2(pos.x, pos.y - t.y / 2.0 - 4.0), t + vec2(28.0, 8.0));
            dessin::verre(ui, &self.pal, r, dessin::coin(ui, 18.0).min(r.height() / 2.0));
            ui.painter().text(r.center(), Align2::CENTER_CENTER, format!("{h:02}:{m:02}"), dessin::fd(26.0), self.pal.text);
            ui.ctx().request_repaint_after(Duration::from_millis((60 - s as u64) * 1000 - ms as u64 + 20));
            return;
        }
        ui.painter().text(pos, Align2::LEFT_CENTER, format!("{h:02}:{m:02}"), dessin::fd(26.0), self.pal.text);
        ui.ctx().request_repaint_after(Duration::from_millis((60 - s as u64) * 1000 - ms as u64 + 20));
    }

    fn contenu(&mut self, ui: &mut Ui, pal: &Colors) {
        let niveaux: Vec<String> = self.ecran.r.niveaux.iter().map(|n| n.nom.clone()).collect();
        let plans: Vec<String> = self.energie.plans().into_iter().map(|(_, n)| n).collect();
        let sorties = self.son.sorties.clone();
        match self.r.onglet {
            Onglet::Accueil => {}
            Onglet::Ecran => self.ecran.ui(ui, pal),
            Onglet::Son => self.son.ui(ui, pal),
            Onglet::Micro => {
                self.micro.ui(ui, pal);
                if self.presence.ui_micro(ui) {
                    self.presence.flush();
                }
            }
            Onglet::Jeu => {
                dessin::section(ui, |ui| self.boutons_scenes(ui, pal, true));
                dessin::section(ui, |ui| {
                    socle::ui::section_header(ui, pal, tr!("HUD"));
                    self.hud.ui(ui, pal);
                });
                let modes = self.affichage.modes();
                let c = scenes::Choix { entrees: vec![], apps: vec![], hdr: self.ecran.hdr_possible(), niveaux: niveaux.clone(), sorties: sorties.clone(), plans: plans.clone() };
                let change = dessin::section(ui, |ui| {
                    socle::ui::section_header(ui, pal, tr!("FICHES PAR JEU"));
                    self.jeux.ui(ui, pal, &c, &modes)
                });
                if change {
                    self.distribuer();
                }
            }
            Onglet::Affichage => self.affichage.ui(ui, pal),
            Onglet::Energie => {
                self.energie.ui(ui, pal);
                self.batteries.ui(ui, pal);
                if self.presence.en_soiree() {
                    dessin::section(ui, |ui| {
                        if ui.button(tr!("Rituel du soir")).clicked() {
                            avis::info(self.rituel());
                        }
                    });
                }
                self.presence.ui(ui, pal);
            }
            Onglet::Led => self.led.ui(ui, pal, &niveaux, &self.touche(Act::Led)),
            Onglet::Reglages => {
                self.reglages(ui, pal);
                dessin::section(ui, |ui| {
                    socle::ui::section_header(ui, pal, tr!("SCÈNES"));
                    self.ecran.demander_entrees();
                    let c = scenes::Choix { entrees: self.ecran.entrees(), apps: self.son.apps(), hdr: self.ecran.hdr_possible(), niveaux: niveaux.clone(), sorties: sorties.clone(), plans: plans.clone() };
                    let nu = &mut self.nu;
                    if let Some(d) = self.scenes.ui(ui, pal, &c, |ui| nu.ui_reglages(ui, pal)) {
                        self.demande_scene(d);
                    }
                });
            }
        }
    }

    fn boutons_scenes(&mut self, ui: &mut Ui, pal: &Colors, jeu_seul: bool) {
        let mut clic = None;
        ui.horizontal_wrapped(|ui| {
            for (i, s) in self.scenes.r.scenes.iter().enumerate() {
                if jeu_seul && s.id != "jeu" {
                    continue;
                }
                let actif = self.scenes.active == Some(i);
                let texte = if jeu_seul { tr!("Mode jeu").to_string() } else { tr!(&s.nom).to_string() };
                let b = egui::Button::new(egui::RichText::new(texte).size(15.0).color(if actif { pal.on_accent } else { pal.text })).fill(if actif { pal.accent } else { pal.soft });
                let mut r = ui.add_sized([150.0, 40.0], b);
                if actif {
                    r = r.on_hover_text(tr!("Terminer"));
                } else if s.id == "jeu" {
                    r = r.on_hover_text(self.touche(Act::ModeJeu));
                }
                if r.clicked() {
                    clic = Some(i);
                }
            }
        });
        if let Some(i) = clic {
            let t = self.basculer_scene(i);
            avis::info(t);
        }
    }

    /// Raccourci réglé pour une action, à afficher (« Ctrl+Alt+M »).
    fn touche(&self, a: Act) -> String {
        self.r.raccourcis.iter().find(|(b, _)| *b == a).map(|(_, t)| socle::i18n::keys(t)).unwrap_or_default()
    }

    /// Accueil en tuiles séparées qui flottent sur le fond (maquette B, mêmes nombres) : grands
    /// curseurs verticaux pour l'écran et le son, scènes et bascules en boutons ronds, puis
    /// sortie, affichage, énergie, LED et jeu. Le titre d'une tuile ouvre son onglet.
    fn accueil(&mut self, ui: &mut Ui, p: &Colors, z: Rect) {
        let mut t: Option<String> = None;
        let mut aller = None;
        let gap = (14.0 * self.hab.densite()).round();
        let (uw, uh) = ((z.width() - 5.0 * gap) / 6.0, (z.height() - 3.0 * gap) / 4.0);
        let cell = |c: f32, r: f32, wc: f32, hr: f32| Rect::from_min_size(pos2(z.left() + c * (uw + gap), z.top() + r * (uh + gap)), vec2(wc * uw + (wc - 1.0) * gap, hr * uh + (hr - 1.0) * gap));
        let (inv, sur_inv) = dessin::inverse(ui);
        let rad = dessin::coin_tuile(ui);
        // fond d'un rond ou d'une ligne au repos, puis survolé : neutre, lisible dans les deux thèmes
        let neutre = |h: f32| p.text.gamma_multiply(0.09 + 0.07 * h);

        // écran : luminosité, puis rétroéclairage au-delà de 100 ; un clic sur la valeur passe
        // au niveau suivant
        let lum = cell(0.0, 0.0, 1.0, 2.0);
        dessin::verre(ui, p, lum, rad);
        let pos = self.ecran.position();
        let v = ui.painter().text(pos2(lum.center().x, lum.top() + 26.0), Align2::CENTER_CENTER, format!("{} %", if pos > 100 { pos - 100 } else { pos }), dessin::fb(15.0), p.text);
        let niveau = self.ecran.niveau_actuel().and_then(|i| self.ecran.r.niveaux.get(i)).map(|n| ecran::panneau::nom_niveau(&n.nom).to_string());
        let mut bulle: Vec<String> = niveau.into_iter().collect();
        if pos > 100 {
            bulle.push(tr!("Rétroéclairage").into());
        }
        bulle.push(tr!("Niveau suivant ({k})", k = self.touche(Act::EcranSuivant)));
        if ui.interact(v.expand2(vec2(24.0, 8.0)), Id::unique("acc.niveau"), Sense::click()).on_hover_text(bulle.join(" · ")).clicked() {
            t = Some(self.ecran.suivant());
        }
        let rail = lum.shrink2(vec2(26.0, 46.0)).translate(vec2(0.0, 16.0));
        let mut v = pos as f32;
        if dessin::curseur_vertical(ui, Id::unique("acc.lum"), rail, &mut v, 3.0..=200.0, inv, Icon::Sun, sur_inv).on_hover_text(tr!("Luminosité ({k})", k = self.touche(Act::EcranPlus))).changed() && v.round() as u8 != pos {
            self.ecran.regler_position(v.round() as u8);
        }

        let n = dessin::crans(ui, lum, Id::unique("acc.lum.molette"));
        if n != 0.0 {
            self.ecran.pas((n * 5.0) as i32);
        }

        // son : volume général
        let vol = cell(1.0, 0.0, 1.0, 2.0);
        dessin::verre(ui, p, vol, rad);
        let (g, muet) = self.son.general();
        let txt = if muet { tr!("muet").to_string() } else { format!("{} %", (g * 100.0).round()) };
        ui.painter().text(pos2(vol.center().x, vol.top() + 26.0), Align2::CENTER_CENTER, txt, dessin::fb(15.0), p.text);
        let rail = vol.shrink2(vec2(26.0, 46.0)).translate(vec2(0.0, 16.0));
        let mut v = g * 100.0;
        if dessin::curseur_vertical(ui, Id::unique("acc.vol"), rail, &mut v, 0.0..=100.0, p.accent, if muet { Icon::Mute } else { Icon::Volume }, p.on_accent).changed() {
            self.son.regler_general(v / 100.0);
        }
        let n = dessin::crans(ui, vol, Id::unique("acc.vol.molette"));
        if n != 0.0 {
            self.son.molette_icone(n as i32);
        }

        // scènes : boutons ronds (un deuxième clic termine la scène)
        let sc = cell(2.0, 0.0, 4.0, 1.0);
        dessin::verre(ui, p, sc, rad);
        titre_tuile(ui, p, sc, None, tr!("Scènes"), Onglet::Reglages, &mut aller);
        let n = self.scenes.r.scenes.len().max(1) as f32;
        let pas = (sc.width() - 48.0) / n;
        let mut clic = None;
        for (i, s) in self.scenes.r.scenes.iter().enumerate() {
            let c = pos2(sc.left() + 24.0 + pas * (i as f32 + 0.5), sc.center().y + 6.0);
            let zone = Rect::from_center_size(pos2(c.x, c.y + 12.0), vec2(pas.min(100.0), 96.0));
            let resp = ui.interact(zone, Id::unique(("acc.scene", i)), Sense::click());
            let on = self.scenes.active == Some(i);
            let h = anim::t(ui.ctx(), resp.id.with("h"), resp.hovered());
            let ic = icone_scene(&s.id);
            let rr = 30.0 + 2.0 * h;
            if on {
                dessin::rond(ui, c, rr, p.accent, ic, 24.0, p.on_accent);
            } else {
                dessin::rond(ui, c, rr, neutre(h), ic, 24.0, p.text);
            }
            ui.painter().text(pos2(c.x, c.y + 46.0), Align2::CENTER_CENTER, tr!(&s.nom), if on { dessin::fb(13.0) } else { dessin::f(13.0) }, p.text);
            let k = match s.id.as_str() {
                "jeu" => self.touche(Act::ModeJeu),
                "ia" => self.touche(Act::ModeIa),
                _ => String::new(),
            };
            let bulle = match (on, k.is_empty()) {
                (true, _) => tr!("Terminer").to_string(),
                (false, false) => k,
                (false, true) => String::new(),
            };
            let resp = if bulle.is_empty() { resp } else { resp.on_hover_text(bulle) };
            if resp.clicked() {
                clic = Some(i);
            }
        }
        if let Some(i) = clic {
            t = Some(self.basculer_scene(i));
        }

        // bascules : une tuile chacune, bouton rond, état en clair
        let jeu = self.scenes.trouver("jeu");
        let jeu_on = jeu.is_some() && self.scenes.active == jeu;
        let coupe = self.micro.est_coupe();
        let cafe = self.energie.anti_veille_active();
        let hud = self.hud.affiche();
        let bascules = [
            ("micro", tr!("Micro"), if coupe { tr!("coupé") } else { tr!("actif") }, self.touche(Act::Micro), coupe, theme::hex(0xE53B3B), None),
            ("jeu", tr!("Mode jeu"), if jeu_on { tr!("actif") } else { tr!("inactif") }, self.touche(Act::ModeJeu), jeu_on, p.accent, Some(Icon::Gamepad)),
            ("hud", tr!("HUD"), if hud { tr!("affiché") } else { tr!("masqué") }, self.touche(Act::Hud), hud, p.accent, Some(Icon::Eye)),
            ("cafe", tr!("Anti-veille"), if cafe { tr!("activée") } else { tr!("désactivée") }, String::new(), cafe, p.accent, Some(Icon::Sleep)),
        ];
        for (i, (cle, nom, etat, k, on, couleur, ic)) in bascules.into_iter().enumerate() {
            let r = cell(2.0 + i as f32, 1.0, 1.0, 1.0);
            dessin::verre(ui, p, r, rad);
            let resp = ui.interact(r, Id::unique(("acc.bascule", i)), Sense::click());
            let h = anim::t(ui.ctx(), resp.id.with("h"), resp.hovered());
            let c = pos2(r.left() + 42.0, r.top() + 44.0);
            let (fond, trait_) = if on { (couleur, if couleur == p.accent { p.on_accent } else { Color32::WHITE }) } else { (neutre(h), p.text) };
            match ic {
                Some(ic) => dessin::rond(ui, c, 22.0, fond, ic, 20.0, trait_),
                None => {
                    ui.painter().circle_filled(c, 22.0, fond);
                    crate::micro_icone(ui.painter(), Rect::from_center_size(c, vec2(20.0, 20.0)), trait_, on);
                }
            }
            // état à 24 du bas, nom au-dessus (46 du bas en texte normal, plus haut s'il grandit)
            let (he, hn) = (ui.fonts_mut(|f| f.row_height(&dessin::f(12.5))), ui.fonts_mut(|f| f.row_height(&dessin::fb(15.0))));
            let ye = r.bottom() - 24.0;
            dessin::ligne(ui, pos2(r.left() + 20.0, (r.bottom() - 46.0).min(ye - (he + hn) / 2.0 - 1.0)), nom, dessin::fb(15.0), p.text, r.width() - 32.0);
            dessin::ligne(ui, pos2(r.left() + 20.0, ye), etat, dessin::f(12.5), p.muted, r.width() - 32.0);
            let resp = if k.is_empty() { resp } else { resp.on_hover_text(k) };
            if resp.clicked() {
                t = Some(match cle {
                    "micro" => self.micro.basculer(),
                    "jeu" => jeu.map(|j| self.basculer_scene(j)).unwrap_or_default(),
                    "hud" => self.hud.basculer(),
                    _ if cafe => self.energie.arreter_anti_veille().unwrap_or_default(),
                    _ => self.energie.anti_veille(None),
                });
            }
        }

        // sortie audio : lignes, la sortie active en couleurs inversées
        let so = cell(0.0, 2.0, 2.0, 1.0);
        dessin::verre(ui, p, so, rad);
        let ts = titre_tuile(ui, p, so, None, tr!("Sortie"), Onglet::Son, &mut aller);
        if self.son.sorties.is_empty() {
            dessin::ligne(ui, pos2(so.left() + 24.0, (so.top() + 68.0).max(ts.bottom() + 16.0)), tr!("Aucune"), dessin::f(13.0), p.muted, so.width() - 48.0);
        }
        let k = self.touche(Act::SortieSuivante);
        // lignes de hab.ligne() (40 en densité normale) au pas de ligne + 6, sous le titre
        let (hl, pas) = (self.hab.ligne(), self.hab.ligne() + (6.0 * self.hab.densite()).round());
        let y0 = (so.top() + 48.0).max(ts.bottom() + 6.0);
        for (i, s) in self.son.sorties.clone().into_iter().enumerate() {
            let r = Rect::from_min_size(pos2(so.left() + 16.0, y0 + i as f32 * pas), vec2(so.width() - 32.0, hl));
            if r.bottom() > so.bottom() - 8.0 {
                break;
            }
            let resp = ligne_sortie(ui, p, r, Id::unique(("acc.sortie", i)), &s, self.son.nom(&s));
            let bulle = if k.is_empty() { s.nom.clone() } else { format!("{} · {k}", s.nom) };
            if resp.on_hover_text(bulle).clicked() && !s.defaut {
                t = Some(self.son.choisir_sortie(&s));
            }
        }

        // affichage : la définition en grand
        let af = cell(2.0, 2.0, 2.0, 1.0);
        dessin::verre(ui, p, af, rad);
        let ta = titre_tuile(ui, p, af, Some(Icon::Fullscreen), tr!("Affichage"), Onglet::Affichage, &mut aller);
        let resume = self.affichage.resume();
        let (grand, detail) = resume.split_once(" · ").unwrap_or((if resume.is_empty() { "—" } else { &resume }, ""));
        let change = self.affichage.change();
        let bas = if change { af.bottom() - 44.0 } else { af.bottom() - 8.0 };
        valeur_tuile(ui, p, af, ta, (76.0, 32.0, 28.0, 13.0), grand, detail, bas);
        if change {
            let b = Rect::from_min_size(pos2(af.left() + 20.0, af.bottom() - 42.0), vec2(af.width() - 40.0, 28.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(b).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
                if ui.button(tr!("Rétablir")).clicked() {
                    t = self.affichage.retablir();
                }
            });
        }

        // énergie : le plan en grand, la mise en veille prévue, puis 30 / 60 / 90 min
        let en = cell(4.0, 2.0, 2.0, 1.0);
        dessin::verre(ui, p, en, rad);
        let te = titre_tuile(ui, p, en, Some(Icon::Bolt), tr!("Énergie"), Onglet::Energie, &mut aller);
        let plan = self.energie.plan_actif().unwrap_or_else(|| "—".into());
        // au-dessus des boutons de minuterie (28 de haut, centrés à 26 du bas)
        valeur_tuile(ui, p, en, te, (76.0, 32.0, 28.0, 13.0), &plan, &self.energie.veille().join(" · "), en.bottom() - 42.0);
        let mut x = en.left() + 24.0;
        let y = en.bottom() - 26.0;
        icons::paint(ui.painter(), Rect::from_center_size(pos2(x + 8.0, y), vec2(16.0, 16.0)), Icon::Sleep, p.muted);
        x += 26.0;
        for m in [30u32, 60, 90] {
            let g = ui.painter().layout_no_wrap(tr!("{n} min", n = m), dessin::f(12.5), p.text);
            let r = Rect::from_min_size(pos2(x, y - 14.0), vec2(g.size().x + 20.0, 28.0));
            x = r.right() + 6.0;
            let resp = ui.interact(r, Id::unique(("acc.veille", m)), Sense::click());
            let h = anim::t(ui.ctx(), resp.id.with("h"), resp.hovered());
            ui.painter().rect_filled(r, dessin::coin_u8(ui, 10.0), neutre(h));
            ui.painter().galley(pos2(r.left() + 10.0, r.center().y - g.size().y / 2.0), g, p.text);
            if resp.on_hover_text(tr!("Veille dans {n} min", n = m)).clicked() {
                t = Some(self.energie.minuterie(m));
            }
        }

        // LED : barre de teinte (une couleur partout), blanc, éteindre / rallumer
        let led = cell(0.0, 3.0, 4.0, 1.0);
        dessin::verre(ui, p, led, rad);
        titre_tuile(ui, p, led, None, tr!("LED"), Onglet::Led, &mut aller);
        let actuelle = match &self.led.r.normal {
            Some(led::Effet::Couleur(c)) if self.led.allumees() => Some(*c),
            _ => None,
        };
        let bar = Rect::from_min_size(pos2(led.left() + 24.0, led.top() + 52.0), vec2((led.width() - 296.0).max(80.0), 22.0));
        barre_teintes(ui.painter(), bar);
        let resp = ui.interact(bar.expand2(vec2(8.0, 8.0)), Id::unique("acc.teinte"), Sense::click_and_drag()).on_hover_text(tr!("Partout"));
        // pendant le clic ou le glissé : le bouton suit la souris ; la couleur part au relâché
        let main = resp.is_pointer_button_down_on() || resp.clicked() || resp.drag_stopped();
        let souris = main.then(|| resp.interact_pointer_pos().or_else(|| ui.ctx().pointer_interact_pos())).flatten().map(|pt| ((pt.x - bar.left()) / bar.width()).clamp(0.0, 1.0));
        if let Some(k) = souris.or_else(|| actuelle.filter(|c| *c != [255, 255, 255]).map(position_teinte)) {
            let c = pos2(bar.left() + k * bar.width(), bar.center().y);
            ui.painter().circle(c, 14.0, teinte(k), Stroke::new(3.0, Color32::WHITE));
        }
        if let Some(k) = souris.filter(|_| resp.clicked() || resp.drag_stopped()) {
            t = Some(self.led.couleur_partout(vive(teinte(k))));
        }
        let cb = pos2(bar.right() + 22.0, bar.center().y);
        let rb = ui.interact(Rect::from_center_size(cb, vec2(30.0, 30.0)), Id::unique("acc.blanc"), Sense::click());
        ui.painter().circle(cb, 11.0, Color32::WHITE, Stroke::new(1.0, p.border));
        if actuelle == Some([255, 255, 255]) {
            ui.painter().circle_stroke(cb, 15.0, Stroke::new(2.0, p.text));
        }
        if rb.on_hover_text(tr!("Blanc partout")).clicked() {
            t = Some(self.led.couleur_partout([255, 255, 255]));
        }
        let allume = self.led.allumees();
        let ex = Rect::from_min_size(pos2(led.right() - 214.0, led.top() + 44.0), vec2(190.0, 38.0));
        let re = ui.interact(ex, Id::unique("acc.eteindre"), Sense::click());
        let h = anim::t(ui.ctx(), re.id.with("h"), re.hovered());
        ui.painter().rect_filled(ex, dessin::coin_u8(ui, 14.0), neutre(h));
        let pc = pos2(ex.left() + 22.0, ex.center().y);
        match actuelle {
            Some([r, g, b]) => {
                ui.painter().circle_filled(pc, 8.0, Color32::from_rgb(r, g, b));
            }
            None => {
                ui.painter().circle_stroke(pc, 7.0, Stroke::new(1.5, p.muted));
            }
        }
        ui.painter().text(pos2(ex.left() + 38.0, ex.center().y), Align2::LEFT_CENTER, if allume { tr!("Tout éteindre") } else { tr!("Rallumer") }, dessin::f(13.0), p.text);
        let k = self.touche(Act::Led);
        if (if k.is_empty() { re } else { re.on_hover_text(k) }).clicked() {
            t = Some(self.led.basculer());
        }
        dessin::ligne(ui, pos2(led.left() + 24.0, led.bottom() - 26.0), self.led.noms_appareils(), dessin::f(12.5), p.muted, led.width() - 48.0);

        // jeu en cours et sa fiche
        let je = cell(4.0, 3.0, 2.0, 1.0);
        dessin::verre(ui, p, je, rad);
        let tj = titre_tuile(ui, p, je, Some(Icon::Gamepad), tr!("Jeu en cours"), Onglet::Jeu, &mut aller);
        let dernier = self.jeux.dernier.clone();
        let (nom, detail) = match self.jeux.fiche(&dernier) {
            Some(f) => (dernier.clone(), resume_fiche(f)),
            None if dernier.is_empty() => (tr!("Aucun").to_string(), tr!("{n} fiche|{n} fiches", n = self.jeux.r.fiches.len())),
            None => (dernier.clone(), tr!("sans fiche").to_string()),
        };
        valeur_tuile(ui, p, je, tj, (70.0, 28.0, 24.0, 12.5), &nom, &detail, je.bottom() - 8.0);

        if let Some(t) = t.filter(|t| !t.is_empty()) {
            avis::info(t);
        }
        if let Some(o) = aller {
            self.ouvrir_onglet(o);
        }
    }

    fn reglages(&mut self, ui: &mut Ui, pal: &Colors) {
        // en haut des réglages ; l'Apparence est sur la même page
        dessin::section(ui, |ui| self.maj.bloc(ui, pal));
        dessin::section(ui, |ui| {
            socle::ui::section_header(ui, pal, tr!("GÉNÉRAL"));
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(tr!(socle::i18n::txt::LANGUE)).color(pal.muted));
                if socle::i18n::setting(ui, &mut self.r.langue) {
                    self.sale = true;
                    self.maj_tray();
                }
            });
            let mut d = self.r.demarrage_windows;
            if ui.checkbox(&mut d, tr!("Démarrer avec Windows")).changed() {
                self.r.demarrage_windows = d;
                self.sale = true;
                if !crate::stockage::essai() {
                    tray::autostart(d);
                }
            }
        });
        dessin::section(ui, |ui| {
            socle::ui::section_header(ui, pal, tr!("APPARENCE"));
            // fond, verre, puis personnalisation (police, taille, densité, coins, Nuit, thèmes)
            if self.hab.reglages(ui) {
                self.r.apparence = self.hab.apparence.clone();
                self.sale = true;
            }
        });
        dessin::section(ui, |ui| {
            socle::ui::section_header(ui, pal, tr!("RACCOURCIS"));
            // éditeur commun (socle) : clic puis touches, conflits avec les autres applis signalés ;
            // pendant la saisie, les raccourcis globaux du Centre sont suspendus (voir `frame`)
            let mut liste = raccourcis::entrees(&self.r.raccourcis);
            if let Some(i) = socle::ui::raccourcis::editeur(ui, pal, raccourcis::id_editeur(), "Control", &mut liste) {
                let t = liste[i].raccourci.map(|r| r.texte()).unwrap_or_default();
                match raccourcis::parse(&t) {
                    Some(_) => {
                        self.r.raccourcis[i].1 = t;
                        self.sale = true;
                    }
                    None => avis::erreur(tr!("Raccourci invalide : {k}", k = socle::i18n::keys(&t))),
                }
            }
        });
    }
}

fn icone_scene(id: &str) -> Icon {
    match id {
        "jeu" => Icon::Gamepad,
        "film" => Icon::Video,
        "dodo" => Icon::Moon,
        "travail" => Icon::Code,
        "ia" => Icon::Bolt,
        "nu" => Icon::Memory,
        _ => Icon::Star,
    }
}

/// Une sortie audio : icône, nom, coche et couleurs inversées pour celle qui joue.
fn ligne_sortie(ui: &Ui, p: &Colors, r: Rect, id: Id, s: &son::audio::Sortie, nom: &str) -> egui::Response {
    let resp = ui.interact(r, id, Sense::click());
    let h = anim::t(ui.ctx(), resp.id.with("h"), resp.hovered());
    let (fond, c) = if s.defaut { dessin::inverse(ui) } else { (p.text.gamma_multiply(0.09 + 0.07 * h), p.text) };
    ui.painter().rect_filled(r, dessin::coin_u8(ui, 14.0), fond);
    let bas = nom.to_lowercase();
    let ic = if ["casque", "head", "écouteur", "ecouteur", "buds", "pods"].iter().any(|m| bas.contains(m)) { Icon::Audio } else { Icon::Volume };
    icons::paint(ui.painter(), Rect::from_center_size(pos2(r.left() + 22.0, r.center().y), vec2(17.0, 17.0)), ic, c);
    dessin::ligne(ui, pos2(r.left() + 42.0, r.center().y), nom, if s.defaut { dessin::fb(14.0) } else { dessin::f(14.0) }, c, r.width() - 84.0);
    if s.defaut {
        icons::paint(ui.painter(), Rect::from_center_size(pos2(r.right() - 22.0, r.center().y), vec2(16.0, 16.0)), Icon::Check, c);
    }
    resp
}

/// Titre d'une tuile de l'accueil (un clic ouvre l'onglet), icône d'accent devant (maquette B :
/// texte seul à 24 / 26, icône à 30 / 28 puis texte à 48 / 28).
fn titre_tuile(ui: &mut Ui, p: &Colors, r: Rect, icone: Option<Icon>, titre: &str, o: Onglet, aller: &mut Option<Onglet>) -> Rect {
    let (x, y) = match icone {
        Some(i) => {
            icons::paint(ui.painter(), Rect::from_center_size(pos2(r.left() + 30.0, r.top() + 28.0), vec2(18.0, 18.0)), i, p.accent);
            (r.left() + 48.0, r.top() + 28.0)
        }
        None => (r.left() + 24.0, r.top() + 26.0),
    };
    let t = dessin::ligne(ui, pos2(x, y), titre, dessin::fb(15.0), p.text, r.right() - x - 24.0);
    if ui.interact(t, Id::unique(("tuile", titre)), Sense::click()).on_hover_text(tr!("Ouvrir")).clicked() {
        *aller = Some(o);
    }
    t
}

/// Grande valeur et détail d'une tuile, sous son titre `titre` : centres à `v` et `v + ecart`
/// du haut comme la maquette (`(v, ecart, taille de la valeur, taille du détail)`), descendus
/// si le texte agrandi touche le titre, remontés pour finir au-dessus de `bas`. Les grandes
/// valeurs grandissent moins que le texte (racine du facteur). Un détail qui ne tient plus
/// passe dans l'infobulle de la valeur : rien n'est coupé ni superposé.
#[allow(clippy::too_many_arguments)]
fn valeur_tuile(ui: &mut Ui, p: &Colors, r: Rect, titre: Rect, (v, ecart, tv, td): (f32, f32, f32, f32), grand: &str, detail: &str, bas: f32) {
    let fv = dessin::fd(tv / dessin::texte(ui).sqrt());
    let (hv, hd) = (ui.fonts_mut(|f| f.row_height(&fv)), ui.fonts_mut(|f| f.row_height(&dessin::f(td))));
    let yv = (r.top() + v).max(titre.bottom() + hv / 2.0 + 2.0);
    let mut yd = (yv + ecart).max(yv + (hv + hd) / 2.0 - 2.0);
    if yd + hd / 2.0 > bas {
        yd = bas - hd / 2.0;
    }
    let tient = detail.is_empty() || yd - hd / 2.0 >= yv + hv / 2.0 - 6.0;
    let rv = dessin::ligne(ui, pos2(r.left() + 24.0, yv), grand, fv, p.text, r.width() - 48.0);
    if tient {
        dessin::ligne(ui, pos2(r.left() + 24.0, yd), detail, dessin::f(td), p.muted, r.width() - 48.0);
    } else {
        ui.interact(rv, Id::unique(("tuile.detail", r.left() as i32, r.top() as i32)), Sense::hover()).on_hover_text(detail);
    }
}

/// Teintes de la barre des LED (maquette B), de gauche à droite.
const TEINTES: [u32; 7] = [0xFF5A5A, 0xF5C84C, 0x3EE6A8, 0x4FD1E8, 0x8C9BFF, 0xC97CF0, 0xFF6B9A];

/// Couleur de la barre à la position `k` (0 à 1).
fn teinte(k: f32) -> Color32 {
    let x = k.clamp(0.0, 1.0) * (TEINTES.len() - 1) as f32;
    let i = (x as usize).min(TEINTES.len() - 2);
    theme::blend(theme::hex(TEINTES[i]), theme::hex(TEINTES[i + 1]), x - i as f32)
}

/// Teinte de 0 à 360 d'une couleur (None si elle est grise).
fn hue(r: f32, g: f32, b: f32) -> Option<f32> {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    if d < 1e-3 {
        return None;
    }
    let h = if max == r { ((g - b) / d).rem_euclid(6.0) } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
    Some(h * 60.0)
}

/// La couleur envoyée aux LED : la teinte de la barre, saturée et à pleine intensité.
fn vive(c: Color32) -> [u8; 3] {
    let Some(h) = hue(c.r() as f32, c.g() as f32, c.b() as f32) else { return [255, 255, 255] };
    let x = 1.0 - ((h / 60.0) % 2.0 - 1.0).abs();
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    };
    [(r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8]
}

/// Position sur la barre de la teinte la plus proche d'une couleur des LED.
fn position_teinte(c: [u8; 3]) -> f32 {
    let Some(h) = hue(c[0] as f32, c[1] as f32, c[2] as f32) else { return 0.0 };
    let ecart = |k: f32| {
        let t = teinte(k);
        let d = (hue(t.r() as f32, t.g() as f32, t.b() as f32).unwrap_or(0.0) - h).abs();
        d.min(360.0 - d)
    };
    (0..=120).map(|i| i as f32 / 120.0).min_by(|a, b| ecart(*a).total_cmp(&ecart(*b))).unwrap_or(0.0)
}

/// Barre de teinte arrondie, peinte en maillage (couleurs aux sommets) : ni texture, ni cache.
fn barre_teintes(p: &egui::Painter, r: Rect) {
    let mut m = egui::Mesh::default();
    let rayon = r.height() / 2.0;
    let n = 96;
    for i in 0..=n {
        let x = r.left() + r.width() * i as f32 / n as f32;
        // demi-hauteur du rectangle arrondi à cette abscisse
        let d = (r.left() + rayon - x).max(x - (r.right() - rayon)).max(0.0);
        let dy = (rayon * rayon - d * d).max(0.0).sqrt();
        let c = teinte((x - r.left()) / r.width());
        m.colored_vertex(pos2(x, r.center().y - dy), c);
        m.colored_vertex(pos2(x, r.center().y + dy), c);
        if i > 0 {
            let k = 2 * i as u32;
            m.add_triangle(k - 2, k - 1, k);
            m.add_triangle(k - 1, k + 1, k);
        }
    }
    p.add(m);
}

/// Entre deux vérifications du menu de l'icône, panneau ouvert.
const VERIFIER: Duration = Duration::from_millis(100);

/// Le son de Windows, sur son fil.
fn ouvrir_son() -> son::fil::Fil {
    son::fil::Fil::new(son::audio::wasapi::Wasapi::new, |n| tray::send(tray::Event::Son(n == son::fil::Nouveau::Cretes)))
}

/// Contrat Centre → Bilan : au démarrage, une fois par jour au plus, `Bilan.exe --photo`
/// (trouvé par `socle::voisines`), en priorité basse, sans fenêtre, sans
/// attendre ; seulement si l'exe connaît `--photo` (un ancien Bilan ouvrirait sa fenêtre).
/// Jamais en mode test (règle n° 0).
fn photo_bilan() {
    if crate::stockage::essai() {
        return;
    }
    let _ = std::thread::Builder::new().name("bilan-photo".into()).spawn(|| {
        use std::os::windows::process::CommandExt;
        let marque = crate::stockage::dossier().join("bilan-photo.txt");
        let jour = date_locale();
        if std::fs::read_to_string(&marque).is_ok_and(|t| t.trim() == jour) {
            return;
        }
        let Some(exe) = socle::voisines::trouver(&["bilan"], &["Recap.exe", "Bilan.exe"]) else { return };
        if !std::fs::read(&exe).is_ok_and(|b| b.windows(7).any(|w| w == b"--photo")) {
            return;
        }
        // CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS
        let lance = std::process::Command::new(&exe).arg("--photo").creation_flags(0x0800_0000 | 0x0000_4000).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
        if lance.is_ok() {
            let _ = std::fs::create_dir_all(crate::stockage::dossier());
            let _ = std::fs::write(&marque, jour);
        }
    });
}

/// Date locale, « AAAA-MM-JJ ».
fn date_locale() -> String {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY : structure locale
    unsafe { GetLocalTime(&mut t) };
    format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
}

/// Heure locale : heures, minutes, secondes, millisecondes.
pub fn heure_locale() -> (u16, u16, u16, u16) {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    let t: windows_sys::Win32::Foundation::SYSTEMTIME = t;
    (t.wHour, t.wMinute, t.wSecond.min(59), t.wMilliseconds.min(999))
}

/// « écran Soir · 1920 × 1080 · HUD toujours » : ce que change une fiche par jeu.
fn resume_fiche(f: &jeux::Fiche) -> String {
    let mut v = vec![];
    if f.ecran != ecran::model::Action::Garder {
        v.push(tr!("écran {n}", n = crate::scenes::action_nom(&f.ecran)));
    }
    for s in [&f.affichage, &f.energie] {
        if !s.is_empty() {
            v.push(s.clone());
        }
    }
    match f.hud {
        jeux::Hud::Toujours => v.push(tr!("HUD toujours").into()),
        jeux::Hud::Jamais => v.push(tr!("HUD jamais").into()),
        jeux::Hud::Auto => {}
    }
    if !f.led.is_empty() {
        v.push(tr!("LED {e}", e = f.led));
    }
    if v.is_empty() { tr!("fiche vide").into() } else { tr!("fiche : {r}", r = v.join(" · ")) }
}

/// « 1 h 23 » ou « 45 min ».
fn duree(d: Duration) -> String {
    let m = d.as_secs() / 60;
    if m >= 60 { format!("{} h {:02}", m / 60, m % 60) } else { tr!("{n} min", n = m) }
}

/// Icône de l'onglet LED (absente du socle) : trois points rouge, vert, bleu.
fn led_icone(p: &egui::Painter, r: egui::Rect) {
    for (i, c) in [egui::Color32::from_rgb(229, 59, 59), egui::Color32::from_rgb(60, 190, 90), egui::Color32::from_rgb(60, 120, 240)].into_iter().enumerate() {
        let a = std::f32::consts::TAU * i as f32 / 3.0 - std::f32::consts::FRAC_PI_2;
        p.circle_filled(r.center() + vec2(a.cos(), a.sin()) * r.width() * 0.26, r.width() * 0.2, c);
    }
}

/// Logo de la colonne : l'icône de l'appli (carte en verre), réduite une fois à la taille exacte en pixels.
fn logo_texture(ctx: &egui::Context, px: u32) -> egui::TextureHandle {
    let id = Id::unique("centre-logo");
    let px = px.clamp(16, 256);
    if let Some((n, t)) = ctx.data(|d| d.get_temp::<(u32, egui::TextureHandle)>(id))
        && n == px
    {
        return t;
    }
    let img = image::load_from_memory(include_bytes!("../assets/icon.png")).map(|i| i.to_rgba8()).unwrap_or_else(|_| image::RgbaImage::new(1, 1));
    let img = image::imageops::resize(&img, px, px, image::imageops::FilterType::Lanczos3);
    let tex = ctx.load_texture("centre-logo", egui::ColorImage::from_rgba_unmultiplied([px as usize, px as usize], img.as_raw()), egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, (px, tex.clone())));
    tex
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        crate::essai::dossier("app");
        App::new(&egui::Context::default(), true)
    }

    #[test]
    fn zoom_fixe_malgre_ctrl_plus_et_ctrl_0() {
        crate::essai::dossier("app");
        let ctx = egui::Context::default();
        let _a = App::new(&ctx, true);
        let mods = egui::Modifiers::COMMAND;
        for key in [egui::Key::Plus, egui::Key::Equals, egui::Key::Minus, egui::Key::Num0] {
            let mut raw = egui::RawInput::default();
            raw.events.push(egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: mods });
            ctx.run_ui(raw, |_| {}).textures_delta.clear();
            assert_eq!(ctx.zoom_factor(), dessin::ZOOM, "{key:?}");
        }
    }

    #[test]
    fn barre_des_led() {
        // la teinte de la barre part saturée vers les LED, et la couleur revient au même endroit
        assert_eq!(vive(teinte(0.0)), [255, 0, 0]);
        assert_eq!(vive(Color32::WHITE), [255, 255, 255]);
        assert!(position_teinte([255, 0, 0]) < 0.02);
        let k = position_teinte(vive(teinte(0.5)));
        assert!((k - 0.5).abs() < 0.05, "{k}");
    }

    #[test]
    fn ancien_theme_converti_une_fois() {
        let mut r: Reglages = serde_json::from_str(r#"{"sombre": true}"#).unwrap();
        assert!(r.convertir_theme());
        assert_eq!(r.apparence.theme, Some(ModeTheme::Sombre));
        assert!(!serde_json::to_string(&r).unwrap().contains("\"sombre\":"));
        assert!(!r.convertir_theme());
        let mut r = Reglages::default();
        assert!(!r.convertir_theme());
        assert_eq!(r.apparence.theme, None);
    }

    /// Nouvelle version lancée : Control se ferme même panneau fermé. Avancement et échec
    /// restent là, à retrouver à la réouverture.
    #[test]
    fn mise_a_jour_suivie_panneau_ferme() {
        let mut a = app();
        let ctx = egui::Context::default();
        a.visible = false;
        for e in ["encours", "echec"] {
            a.montrer_maj(e);
            a.tick_maj(&ctx);
            assert!(!a.out.quit && a.maj.disponible().is_some(), "{e}");
            assert_eq!(a.echec_dit, e == "echec", "annoncé près de l'horloge");
        }
        a.montrer_maj("terminee");
        a.tick_maj(&ctx);
        assert!(a.out.quit);
    }

    /// Thème partagé par une autre appli : tout l'aspect est repris et enregistré, l'écran, le son
    /// et les LED ne bougent pas (le profil Nuit voyage avec le thème).
    #[test]
    fn theme_recu_change_l_apparence_et_rien_d_autre() {
        let mut a = app();
        let d = crate::essai::dossier("app").join("SocleTheme");
        let ctx = egui::Context::default();
        a.hab.set_dossier_socle(d.clone());
        a.hab.apparence.arrondi = Some(3);
        a.hab.apparence.accent = theme::ModeAccent::Perso(0x00FF00);
        // une autre appli (Files) envoie le sien, profil Nuit forcé compris
        let mut envoi = theme::Apparence { theme: Some(ModeTheme::Sombre), arrondi: Some(12), police: Some("Arial".into()), accent: theme::ModeAccent::Perso(0x72C2CA), fond: Some(Default::default()), ..Default::default() };
        envoi.nuit.mode = theme::ModeNuit::Nuit;
        let mut files = Habillage::new(&egui::Context::default(), identite::EXPLORATEUR, envoi, true);
        files.set_dossier_socle(d.clone());
        files.partager_theme().unwrap();
        let reste = |a: &mut App| (format!("{:?}", (a.ecran.resume(), a.ecran.position(), a.ecran.niveau_actuel(), a.ecran.niveau_de_fond(), a.ecran.scene.clone())), format!("{:?}{}", a.son.general(), a.son.resume()), (a.led.resume(), a.led.allumees(), a.led.scene.clone()), serde_json::to_string(&(&a.ecran.r, &a.son.moteur.reglages, &a.led.r)).unwrap(), a.micro.est_coupe(), a.affichage.actuel());
        a.tick(&ctx);
        let avant = reste(&mut a);
        ctx.run_ui(Default::default(), |ui| a.frame(ui)).textures_delta.clear();
        a.tick(&ctx);
        assert_eq!(a.pal.accent, files.palette().accent, "dès la première image");
        assert_eq!((a.hab.arrondi(), a.hab.nuit(), a.r.apparence.police.as_deref()), (12, true, Some("Arial")));
        assert_eq!(a.r.apparence, a.hab.apparence, "enregistré en entier");
        assert_eq!(reste(&mut a), avant);
    }

    /// Copper attend tant que Control a changé le mode d'affichage.
    #[test]
    fn copper_attend_le_mode_d_affichage() {
        let mut a = app();
        let ctx = egui::Context::default();
        a.tick_maj(&ctx);
        assert!(a.occupe.is_none());
        a.affichage.appliquer("1920x1080@60").unwrap();
        a.tick_maj(&ctx);
        assert!(a.occupe.is_some());
        a.affichage.retablir();
        a.tick_maj(&ctx);
        assert!(a.occupe.is_none());
    }

    #[test]
    fn scene_puis_retour() {
        let mut a = app();
        let jeu = a.scenes.trouver("jeu").unwrap();
        let film = a.scenes.trouver("film").unwrap();
        a.micro.couper(false);
        a.basculer_scene(jeu);
        assert_eq!(a.scenes.active, Some(jeu));
        assert_eq!(a.ecran.scene, Some(ecran::model::Action::Eclairer));
        // une autre scène remplace la première
        a.basculer_scene(film);
        assert_eq!(a.scenes.active, Some(film));
        assert_eq!(a.ecran.scene, Some(ecran::model::Action::Niveau("Soir".into())));
        // deuxième appui : fin, tout revient
        a.basculer_scene(film);
        assert_eq!((a.scenes.active, a.ecran.scene.clone()), (None, None));
    }

    /// Ce que deux scènes de suite demandent ne repasse pas par l'état normal, et la fin de la
    /// deuxième rend l'état d'avant la première.
    #[test]
    fn d_une_scene_a_l_autre() {
        let mut a = app();
        let (jeu, film) = (a.scenes.trouver("jeu").unwrap(), a.scenes.trouver("film").unwrap());
        for i in [jeu, film] {
            let s = &mut a.scenes.r.scenes[i];
            (s.hdr, s.sortie, s.micro) = (Some(true), "Speakers".into(), true);
            s.entree = Some(ecran::entree::Entree { ecran: "faux-1".into(), code: 0x11 });
        }
        a.scenes.r.scenes[film].energie = "Power saver".into();
        let etat = |a: &App| (a.ecran.hdr(), a.ecran.ecran.ecrans()[0].entree, a.son.sortie_actuelle(), a.micro.est_coupe());
        let avant = etat(&a);
        a.micro.couper(false);
        a.basculer_scene(jeu);
        let pendant = etat(&a);
        assert_ne!(pendant, avant);
        let reste = a.fin_scene(Some(&a.scenes.r.scenes[film].clone()));
        assert_eq!(etat(&a), pendant, "rien n'a bougé entre les deux");
        a.scenes.avant = reste;
        a.basculer_scene(film);
        assert_eq!(etat(&a), pendant);
        assert_eq!(a.energie.plan_actif().as_deref(), Some("Power saver"));
        a.basculer_scene(film);
        assert_eq!(etat(&a), avant);
        assert_ne!(a.energie.plan_actif().as_deref(), Some("Power saver"));
    }

    /// La scène Dodo s'arrête quand la nuit est passée et que l'utilisateur est là.
    #[test]
    fn dodo_finit_avec_la_nuit() {
        let mut a = app();
        let f = presence::Faux::default();
        let t = f.t.clone();
        let mut r = presence::Reglages { soir: false, ..Default::default() };
        (r.coucher, r.reveil) = (["23:00".into(), "23:00".into()], ["7:00".into(), "7:00".into()]);
        a.presence = presence::Module::avec(Box::new(f), r);
        let dodo = a.scenes.trouver("dodo").unwrap();
        let heure = |h, m| t.lock().unwrap().local = (1, h, m);
        // lancée avant le coucher : elle attend la nuit, puis le matin
        heure(22, 30);
        a.basculer_scene(dodo);
        let debut = a.dodo.unwrap().0;
        a.tick_dodo(debut + 5);
        heure(23, 30);
        a.tick_dodo(debut + 60);
        assert_eq!(a.scenes.active, Some(dodo));
        heure(7, 5);
        a.tick_dodo(debut + 515);
        assert_eq!((a.scenes.active, a.ecran.scene.clone(), a.led.allumees()), (None, None, true));
        // PC endormi avec la scène, réveillé le matin
        heure(1, 0);
        a.basculer_scene(dodo);
        a.systeme(tray::Systeme::Veille);
        assert_eq!(a.scenes.active, Some(dodo), "réveillé en pleine nuit : elle reste");
        heure(9, 0);
        a.systeme(tray::Systeme::Veille);
        assert_eq!(a.scenes.active, None);
        // sieste : elle tient l'après-midi, pas la soirée entière
        heure(14, 0);
        a.basculer_scene(dodo);
        let debut = a.dodo.unwrap().0;
        a.tick_dodo(debut + 60);
        assert_eq!(a.scenes.active, Some(dodo));
        a.tick_dodo(debut + 241);
        assert_eq!(a.scenes.active, None);
    }

    /// Arrêt de Windows en pleine scène : au lancement suivant, tout revient, sortie et entrée
    /// comprises.
    #[test]
    fn scene_oubliee_par_un_arret_brutal() {
        let mut a = app();
        let film = a.scenes.trouver("film").unwrap();
        let s = &mut a.scenes.r.scenes[film];
        (s.hdr, s.sortie, s.energie) = (Some(true), "Speakers".into(), "Power saver".into());
        s.entree = Some(ecran::entree::Entree { ecran: "faux-1".into(), code: 0x11 });
        let etat = |a: &App| (a.ecran.hdr(), a.ecran.ecran.ecrans()[0].entree, a.son.sortie_actuelle(), a.energie.plan_actif());
        let avant = etat(&a);
        assert_eq!(a.a_retablir(), None);
        a.basculer_scene(film);
        let j = a.a_retablir().unwrap();
        assert_ne!(etat(&a), avant);
        a.remettre(&j);
        assert_eq!(etat(&a), avant);
    }

    /// Windows s'arrête en pleine scène : tout est remis avant qu'il ne tue l'appli (4,5 s), sans
    /// le fondu de sortie.
    #[test]
    fn arret_de_windows_pendant_une_scene() {
        let mut a = app();
        a.ecran.r.auto.actif = false;
        a.ecran.r.fondu_ms = 0;
        a.ecran.choisir(ecran::model::Etat::JOUR);
        let film = a.scenes.trouver("film").unwrap();
        let s = &mut a.scenes.r.scenes[film];
        (s.ecran, s.hdr, s.sortie, s.micro, s.energie) = (ecran::model::Action::Niveau("Nuit".into()), Some(true), "Speakers".into(), true, "Power saver".into());
        let etat = |a: &App| (a.ecran.hdr(), a.son.sortie_actuelle(), a.energie.plan_actif(), a.micro.est_coupe());
        let avant = etat(&a);
        a.basculer_scene(film);
        assert_ne!(etat(&a), avant);
        a.ecran.r.fondu_ms = 5000;
        let t = std::time::Instant::now();
        a.fermer(true);
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        assert_eq!((etat(&a), a.a_retablir()), (avant, None));
    }

    /// Fiche d'un jeu : HDR et sortie pendant le jeu, rendus après, avec ou sans scène par-dessus.
    #[test]
    fn hdr_et_sortie_d_un_jeu() {
        let mut a = app();
        a.jeux.r.fiches = vec![jeux::Fiche { exe: "star".into(), hdr: Some(true), sortie: "Speakers (Realtek)".into(), ..Default::default() }];
        let etat = |a: &App| (a.ecran.hdr(), a.son.sortie_actuelle());
        let avant = etat(&a);
        const JEU: u32 = 0xFFFF_FFF0;
        let lancer = |a: &mut App| a.premier_plan(JEU, r"C:\x\Star.exe".into(), 0);
        let film = a.scenes.trouver("film").unwrap();
        (a.scenes.r.scenes[film].hdr, a.scenes.r.scenes[film].sortie) = (Some(false), "Headset (USB Audio)".into());
        lancer(&mut a);
        let en_jeu = etat(&a);
        assert_eq!(en_jeu, (Some(true), Some("Speakers (Realtek)".into())));
        assert!(a.a_retablir().is_some(), "remis au lancement suivant après un plantage");
        // une scène pendant le jeu, finie avant lui : le jeu reprend la main
        a.basculer_scene(film);
        assert_eq!(etat(&a), (Some(false), Some("Headset (USB Audio)".into())));
        a.basculer_scene(film);
        assert_eq!(etat(&a), en_jeu);
        a.fin(JEU);
        assert_eq!((etat(&a), a.a_retablir()), (avant.clone(), None));
        // finie après lui : tout revient à la fin de la scène
        a.scenes.r.scenes[film].hdr = Some(true);
        a.scenes.r.scenes[film].sortie = "Speakers (Realtek)".into();
        lancer(&mut a);
        a.basculer_scene(film);
        a.fin(JEU);
        assert_eq!(etat(&a), en_jeu);
        a.basculer_scene(film);
        assert_eq!(etat(&a), avant);
        // sortie changée à la main pendant le jeu : elle reste
        lancer(&mut a);
        a.son.sortie_nommee("Headset");
        a.son.sortie_nommee("Speakers");
        a.fin(JEU);
        assert_eq!(etat(&a), avant);
        lancer(&mut a);
        a.son.sorties_scene(vec![]);
        a.son.sortie_nommee("Headset");
        a.fin(JEU);
        assert_eq!(etat(&a).1, Some("Headset (USB Audio)".into()));
        // Control quitté pendant le jeu, avec ou sans scène : rien ne reste changé
        for scene in [false, true] {
            let avant = etat(&a);
            lancer(&mut a);
            if scene {
                a.basculer_scene(film);
            }
            assert_ne!(etat(&a), avant);
            a.fermer(scene);
            assert_eq!((etat(&a), a.a_retablir()), (avant, None), "scène : {scene}");
        }
    }

    /// Option : la scène Jeu suit un jeu à fiche, une fois par partie.
    #[test]
    fn scene_jeu_automatique() {
        let mut a = app();
        let jeu = a.scenes.trouver("jeu").unwrap();
        a.jeux.r.fiches = vec![jeux::Fiche { exe: "star".into(), ..Default::default() }, jeux::Fiche { exe: "notes".into(), hud: jeux::Hud::Jamais, ..Default::default() }];
        const JEU: u32 = 0xFFFF_FFF0;
        let devant = |a: &mut App, pid, exe: &str| a.premier_plan(pid, format!(r"C:\x\{exe}.exe"), 0);
        devant(&mut a, JEU, "Star");
        assert_eq!(a.scenes.active, None, "option coupée");
        a.scenes.r.jeu_auto = true;
        devant(&mut a, JEU - 1, "Notes");
        assert_eq!(a.scenes.active, None, "pas un jeu");
        devant(&mut a, JEU, "Star");
        assert_eq!(a.scenes.active, Some(jeu));
        a.fin(JEU);
        assert_eq!(a.scenes.active, None);
        // arrêtée à la main : elle ne revient pas avant la partie suivante
        devant(&mut a, JEU, "Star");
        a.basculer_scene(jeu);
        devant(&mut a, JEU - 1, "Notes");
        devant(&mut a, JEU, "Star");
        assert_eq!(a.scenes.active, None);
        // remplacée par une autre : la fin du jeu n'y touche pas
        a.fin(JEU);
        devant(&mut a, JEU, "Star");
        let film = a.scenes.trouver("film").unwrap();
        a.basculer_scene(film);
        a.fin(JEU);
        assert_eq!(a.scenes.active, Some(film));
    }

    /// Scènes de l'utilisateur : créées, remplies avec l'état du PC, lancées au clavier, supprimées.
    #[test]
    fn scenes_a_soi() {
        let mut a = app();
        let n = a.scenes.r.scenes.len();
        let i = a.scenes.ajouter();
        assert_eq!((i, a.scenes.nom(i)), (n, "Ma scène 1"));
        a.ecran.niveau(1);
        a.son.sortie_nommee("Speakers");
        a.micro.couper(true);
        a.demande_scene(scenes::Demande::EtatActuel(i));
        let s = &a.scenes.r.scenes[i];
        assert_eq!((s.ecran.clone(), s.sortie.as_str(), s.micro, s.hdr, s.led.as_str()), (ecran::model::Action::Niveau("Soir".into()), "Speakers (Realtek)", true, Some(false), ""));
        // raccourci : pris par une action, puis libre
        a.scenes.r.scenes[i].raccourci = "Ctrl+Alt+M".into();
        a.demande_scene(scenes::Demande::Raccourci(i));
        assert_eq!(a.scenes.r.scenes[i].raccourci, "");
        a.scenes.r.scenes[i].raccourci = "Ctrl+Alt+F9".into();
        a.demande_scene(scenes::Demande::Raccourci(i));
        assert_eq!(a.raccourci(a.r.raccourcis.len() + i).as_deref(), Some("Scène Ma scène 1"));
        assert_eq!(a.scenes.active, Some(i));
        // supprimer une autre scène ne change pas celle qui tourne ; la supprimer la termine
        let travail = a.scenes.trouver("travail").unwrap();
        a.demande_scene(scenes::Demande::Supprimer(travail));
        assert_eq!((a.scenes.active, a.scenes.nom(i - 1)), (Some(i - 1), "Ma scène 1"));
        a.demande_scene(scenes::Demande::Supprimer(i - 1));
        assert_eq!((a.scenes.active, a.scenes.r.scenes.len(), a.scenes.r.supprimees.as_slice()), (None, n - 1, &["travail".to_string()][..]));
    }

    /// Mini-panneau : la molette règle la ligne survolée, un clic change la sortie.
    #[test]
    fn mini_panneau_a_la_molette() {
        let mut a = app();
        a.ecran.r.auto.actif = false;
        a.ecran.r.fondu_ms = 0;
        a.ecran.choisir(ecran::model::Etat::JOUR);
        let ctx = egui::Context::default();
        let h = a.mini_taille().y;
        let image = |a: &mut App, ev: Vec<egui::Event>| {
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(MINI, h))), events: ev, focused: true, ..Default::default() };
            ctx.run_ui(raw, |ui| a.mini(ui)).textures_delta.clear();
        };
        // (zoom 1,25 : les positions d'entrée sont en points d'egui)
        let molette = |y: f32, n: f32| vec![egui::Event::PointerMoved(pos2(150.0, y)), egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, n), modifiers: Default::default(), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown }];
        image(&mut a, vec![]);
        let (p, (v, _)) = (a.ecran.position(), a.son.general());
        image(&mut a, molette(36.0, 0.0));
        image(&mut a, molette(36.0, -2.0));
        assert_eq!((a.ecran.position(), a.son.general().0), (p - 10, v));
        image(&mut a, molette(80.0, 0.0));
        image(&mut a, molette(80.0, 1.0));
        assert_eq!((a.ecran.position(), (a.son.general().0 * 100.0).round()), (p - 10, 44.0));
        let clic = |y: f32, bas: bool| vec![egui::Event::PointerMoved(pos2(150.0, y)), egui::Event::PointerButton { pos: pos2(150.0, y), button: egui::PointerButton::Primary, pressed: bas, modifiers: Default::default() }];
        // deuxième sortie
        for b in [true, false] {
            image(&mut a, clic(12.0 + 4.0 + 88.0 + 10.0 + 42.0 + 19.0, b));
        }
        assert!(a.son.sorties[1].defaut);
        for b in [true, false] {
            image(&mut a, clic(h - 30.0, b));
        }
        assert!(a.out.grand);
    }

    /// HDR, entrée vidéo et sorties par appli : appliqués par la scène, rendus à la fin.
    #[test]
    fn scene_hdr_entree_et_sorties_par_appli() {
        let mut a = app();
        let film = a.scenes.trouver("film").unwrap();
        let s = &mut a.scenes.r.scenes[film];
        (s.hdr, s.entree, s.sorties_apps) = (Some(true), Some(ecran::entree::Entree { ecran: "faux-1".into(), code: 0x11 }), vec![("opera".into(), "Speakers".into())]);
        let etat = |a: &App| (a.ecran.hdr(), a.ecran.ecran.ecrans()[0].entree, a.son.sortie_de("opera"));
        let avant = etat(&a);
        assert_eq!(avant, (Some(false), Some(0x0F), None));
        a.basculer_scene(film);
        assert_eq!(etat(&a), (Some(true), Some(0x11), Some("enceintes".into())));
        a.basculer_scene(film);
        assert_eq!(etat(&a), avant);
        assert!(a.son.moteur.reglages.sorties_apps.is_empty(), "une scène ne change pas ce qui est mémorisé");
    }

    #[test]
    fn urgence_termine_la_scene_sans_rallumer_un_micro_coupe_par_l_utilisateur() {
        let mut a = app();
        let jeu = a.scenes.trouver("jeu").unwrap();
        a.basculer_scene(jeu);
        a.urgence();
        assert_eq!((a.scenes.active, a.ecran.scene.clone()), (None, None));
        // micro coupé par le Centre : l'urgence le rétablit
        a.micro.couper(true);
        a.urgence();
        assert!(!a.micro.est_coupe());
    }

    #[test]
    fn led_scene_fiche_urgence_et_cli() {
        let mut a = app();
        let film = a.scenes.trouver("film").unwrap();
        a.scenes.r.scenes[film].led = "#102030".into();
        a.basculer_scene(film);
        assert_eq!(a.led.scene, Some(led::Effet::Couleur([16, 32, 48])));
        a.basculer_scene(film);
        assert_eq!(a.led.scene, None);
        // fiche par jeu : au premier plan seulement
        a.jeux.r.fiches = vec![jeux::Fiche { exe: "valorant".into(), led: "mode:Rainbow".into(), ..Default::default() }];
        a.premier_plan(1, r"C:\Riot\VALORANT.exe".into(), 0);
        assert_eq!(a.led.jeu, Some(led::Effet::Mode("Rainbow".into())));
        a.premier_plan(2, r"C:\x\notepad.exe".into(), 0);
        assert_eq!(a.led.jeu, None);
        // CLI puis urgence : l'état normal revient
        let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(a.args(&s(&["--led", "off"])).0, 0);
        assert!(!a.led.allumees());
        a.urgence();
        assert!(a.led.allumees());
        assert_eq!(a.args(&s(&["--led", "vert"])).0, 1);
        // une scène à LED passe devant un raccourci ; l'urgence tient après le tick suivant
        a.args(&s(&["--led", "off"]));
        a.basculer_scene(film);
        assert!(a.led.allumees(), "la scène prend la main");
        a.urgence();
        a.tick(&egui::Context::default());
        assert_eq!(a.led.effectif().0, a.led.r.normal);
    }

    /// Relancé la nuit avec une luminosité réglée à la main : les LED restent éteintes.
    #[test]
    fn led_eteintes_au_demarrage_de_nuit() {
        let mut a = app();
        // quelle que soit l'heure du test, c'est « la nuit » pour les LED
        a.led.r.ecran = a.ecran.r.niveaux.iter().map(|n| (n.nom.clone(), led::AvecEcran::Eteint)).collect();
        a.ecran.r.auto.actif = true;
        // (aucun niveau n'est à 52 %)
        a.ecran.regler_position(52);
        assert_eq!(a.ecran.niveau_de_fond(), None);
        a.tick(&egui::Context::default());
        assert!(!a.led.allumees());
    }

    #[test]
    fn absent_ia_retour_et_rituel() {
        use presence::Action as P;
        let mut a = app();
        let ia = a.scenes.trouver("ia").unwrap();
        (a.presence.r.absent_led, a.presence.r.absent_micro) = (true, true);
        a.micro.couper(false);
        a.appliquer_presence(vec![P::Partir, P::IaDebut]);
        assert!(a.led.absent && a.micro.est_coupe());
        assert_eq!(a.scenes.active, Some(ia));
        assert_eq!(a.led.effectif().0, Some(led::Effet::Eteint), "scène IA : LED éteintes");
        assert!(a.energie.resume().contains("anti-veille"));
        // fin du calcul pendant l'absence : la scène s'arrête, le message attend le retour
        a.presence.ia_auto = true;
        a.appliquer_presence(vec![P::IaFin(Duration::from_secs(5000))]);
        assert_eq!(a.scenes.active, None);
        assert!(!a.energie.resume().contains("anti-veille"));
        a.appliquer_presence(vec![P::Revenir]);
        assert!(!a.led.absent && !a.micro.est_coupe() && a.calcul_fini.is_none());
        // rituel : scène Dodo (Grotte, LED éteintes), une seule fois
        let dodo = a.scenes.trouver("dodo").unwrap();
        a.rituel();
        assert_eq!(a.scenes.active, Some(dodo));
        assert_eq!(a.ecran.scene, Some(ecran::model::Action::Niveau("Grotte".into())));
        assert_eq!(a.led.effectif().0, Some(led::Effet::Eteint));
        a.rituel();
        assert_eq!(a.scenes.active, Some(dodo), "deuxième appel : la scène reste");
        assert_eq!(duree(Duration::from_secs(5000)), "1 h 23");
    }

    #[test]
    fn profils_de_mixeur_gardes() {
        let mut a = app();
        a.son.moteur.reglages.profils = vec![son::model::Profil { nom: "Soirée".into(), declencheur: String::new(), regles: vec![] }, son::model::Profil { nom: "Valo".into(), declencheur: "valorant".into(), regles: vec![] }];
        a.jeux.r.fiches = vec![jeux::Fiche { exe: "valorant".into(), son: "discord 80".into(), ..Default::default() }];
        a.distribuer();
        let noms: Vec<_> = a.son.moteur.reglages.profils.iter().map(|p| p.nom.as_str()).collect();
        assert_eq!(noms, ["Soirée", "Valo"]);
    }
}
