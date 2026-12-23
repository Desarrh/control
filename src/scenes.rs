//! Scènes : un bouton = plusieurs réglages d'un coup (Jeu, Film, Dodo, Travail).
//! Une scène active se désactive au deuxième appui : chaque module revient à son état d'avant.
//! Ici : les données, leur édition, la coupure des notifications et l'appel à Vigie.
//! L'application aux modules est dans `app.rs` (elle touche à tous).

use crate::ecran::entree::Entree;
use crate::ecran::model::Action;
use serde::{Deserialize, Serialize};
use socle::theme::Palette as Colors;
use socle::tr;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene {
    /// identifiant stable (`jeu`, `film`…), aussi pour `--scene <id>`
    pub id: String,
    pub nom: String,
    /// écran : comme un profil (Garder = ne rien changer)
    pub ecran: Action,
    /// sortie audio (nom), vide = ne rien changer
    pub sortie: String,
    /// notifications Windows coupées (« Ne pas déranger »)
    pub notifications: bool,
    /// HUD affiché pendant la scène
    pub hud: bool,
    /// plan d'alimentation (nom), vide = ne rien changer
    pub energie: String,
    /// micro coupé pendant la scène
    pub micro: bool,
    /// mise en veille dans N minutes (0 : désactivée)
    pub minuterie: u32,
    /// Vigie `--avant-jeu` / `--apres-jeu`
    pub vigie: bool,
    /// LED : `off`, `#RRGGBB`, `mode:<nom>` ; vide = ne rien changer
    pub led: String,
    /// écran éteint par Windows au début de la scène (il se rallume au moindre mouvement)
    pub ecran_eteint: bool,
    /// aucune mise en veille pendant la scène
    pub anti_veille: bool,
    /// médias mis en pause (repris à la fin s'ils l'ont été par le Centre)
    pub medias: bool,
    /// HUD masqué pendant la scène
    pub hud_masque: bool,
    /// programmes d'IA au-dessus de la normale, applis maison en priorité basse (Présence)
    pub priorites: bool,
    /// veille à la fin de la vidéo en cours, sinon après `minuterie`
    pub fin_video: bool,
    /// applis maison fermées poliment (liste du rituel du soir)
    pub fermer: bool,
    /// HDR pendant la scène (None = ne rien changer)
    pub hdr: Option<bool>,
    /// entrée vidéo d'un écran
    pub entree: Option<Entree>,
    /// sortie audio de quelques applis : (appli, nom de la sortie)
    pub sorties_apps: Vec<(String, String)>,
    /// raccourci global, écrit comme dans la liste des raccourcis ; vide = aucun
    pub raccourci: String,
}

impl Default for Scene {
    fn default() -> Self {
        Scene { id: String::new(), nom: String::new(), ecran: Action::Garder, sortie: String::new(), notifications: false, hud: false, energie: String::new(), micro: false, minuterie: 0, vigie: false, led: String::new(), ecran_eteint: false, anti_veille: false, medias: false, hud_masque: false, priorites: false, fin_video: false, fermer: false, hdr: None, entree: None, sorties_apps: vec![], raccourci: String::new() }
    }
}

pub fn defaut() -> Vec<Scene> {
    vec![
        Scene { id: "jeu".into(), nom: "Jeu".into(), ecran: Action::Eclairer, notifications: true, hud: true, vigie: true, ..Default::default() },
        Scene { id: "film".into(), nom: "Film".into(), ecran: Action::Niveau("Soir".into()), notifications: true, ..Default::default() },
        dodo(),
        Scene { id: "travail".into(), nom: "Travail".into(), ecran: Action::Couper, ..Default::default() },
        Scene { id: "ia".into(), nom: "IA".into(), ecran_eteint: true, led: "off".into(), energie: "max".into(), anti_veille: true, medias: true, hud_masque: true, priorites: true, ..Default::default() },
        // applis et bureau fermés : voir `nu.rs`
        Scene { id: "nu".into(), nom: "Windows nu".into(), energie: "max".into(), anti_veille: true, hud_masque: true, ..Default::default() },
    ]
}

/// Dodo = le rituel du soir : écran en Grotte, LED éteintes, applis maison fermées, veille à la
/// fin de la vidéo (ou dans 30 min).
fn dodo() -> Scene {
    Scene { id: "dodo".into(), nom: "Dodo".into(), ecran: Action::Niveau("Grotte".into()), led: "off".into(), minuterie: 30, fin_video: true, fermer: true, medias: false, ..Default::default() }
}

/// Réglages d'une version d'avant : scènes ajoutées depuis (IA), Dodo d'origine → rituel.
fn completer(r: &mut Reglages) {
    let ancienne = Scene { id: "dodo".into(), nom: "Dodo".into(), ecran: Action::Niveau("Nuit".into()), minuterie: 60, ..Default::default() };
    for s in r.scenes.iter_mut().filter(|s| **s == ancienne) {
        *s = dodo();
    }
    for d in defaut() {
        if !r.scenes.iter().any(|s| s.id == d.id) && !r.supprimees.contains(&d.id) {
            r.scenes.push(d);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reglages {
    pub scenes: Vec<Scene>,
    /// scènes livrées que l'utilisateur a supprimées : elles ne reviennent pas au lancement
    pub supprimees: Vec<String>,
    /// la scène Jeu se lance avec un jeu qui a une fiche, et finit avec lui
    pub jeu_auto: bool,
}

impl Default for Reglages {
    fn default() -> Self {
        Reglages { scenes: defaut(), supprimees: vec![], jeu_auto: false }
    }
}

/// Ce qu'il faut rétablir à la fin d'une scène (HDR et sortie : à la fin du jeu aussi).
#[derive(Default, Debug)]
pub struct Avant {
    pub sortie: Option<String>,
    /// sortie mise à la place : si ce n'est plus elle, l'utilisateur a choisi depuis
    pub sortie_posee: Option<String>,
    pub micro: Option<bool>,
    pub notifications: Option<u32>,
    pub energie: bool,
    pub vigie: bool,
    pub minuterie: bool,
    pub led: bool,
    pub anti_veille: bool,
    pub medias: Vec<String>,
    pub priorites: Vec<(u32, u32)>,
    /// HDR de chaque écran
    pub hdr: Vec<(String, bool)>,
    /// écran dont l'entrée a changé
    pub entree: Option<String>,
    pub sorties_apps: bool,
}

/// Ce que l'éditeur propose.
pub struct Choix {
    pub niveaux: Vec<String>,
    pub sorties: Vec<crate::son::audio::Sortie>,
    pub plans: Vec<String>,
    pub entrees: Vec<(Entree, String)>,
    /// (clé, nom affiché)
    pub apps: Vec<(String, String)>,
    /// un écran fait du HDR
    pub hdr: bool,
}

/// Ce que l'éditeur demande à l'appli.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Demande {
    /// remplir la scène avec l'état du PC
    EtatActuel(usize),
    Supprimer(usize),
    /// raccourci tapé (l'enregistrer auprès de Windows)
    Raccourci(usize),
}

pub struct Module {
    pub r: Reglages,
    pub active: Option<usize>,
    pub avant: Avant,
    sale: bool,
}

impl Module {
    pub fn new() -> Self {
        let mut r = crate::stockage::charger("scenes");
        completer(&mut r);
        Module { r, active: None, avant: Avant::default(), sale: false }
    }

    /// Scène par identifiant ou par nom (`jeu`, `Jeu`, `game`…).
    pub fn trouver(&self, q: &str) -> Option<usize> {
        let q = crate::son::model::plier(q);
        let alias = match q.as_str() {
            "game" | "gaming" => "jeu",
            "movie" => "film",
            "sleep" | "bedtime" => "dodo",
            "work" => "travail",
            "ai" => "ia",
            "bare" => "nu",
            "bedtime-ritual" | "rituel" => "dodo",
            q => q,
        };
        self.r.scenes.iter().position(|s| s.id == alias || crate::son::model::plier(&s.nom) == q || crate::son::model::plier(tr!(&s.nom)) == q)
    }

    /// Nouvelle scène, vide.
    pub fn ajouter(&mut self) -> usize {
        let n = (1..).find(|n| !self.r.scenes.iter().any(|s| s.id == format!("scene-{n}"))).unwrap_or(1);
        self.r.scenes.push(Scene { id: format!("scene-{n}"), nom: tr!("Ma scène {n}", n = n), ..Default::default() });
        self.sale = true;
        self.r.scenes.len() - 1
    }

    /// Retire une scène (finie avant, si c'est celle en cours).
    pub fn supprimer(&mut self, i: usize) {
        if i >= self.r.scenes.len() {
            return;
        }
        let s = self.r.scenes.remove(i);
        if defaut().iter().any(|d| d.id == s.id) {
            self.r.supprimees.push(s.id);
        }
        self.active = self.active.filter(|a| *a != i).map(|a| a - (a > i) as usize);
        self.sale = true;
    }

    pub fn marquer(&mut self) {
        self.sale = true;
    }

    pub fn nom(&self, i: usize) -> &str {
        self.r.scenes.get(i).map_or("", |s| tr!(&s.nom))
    }

    pub fn flush(&mut self) {
        if std::mem::take(&mut self.sale)
            && let Err(e) = crate::stockage::sauver("scenes", &self.r) {
                crate::avis::erreur(e);
            }
    }

    /// Édition des scènes.
    pub fn ui(&mut self, ui: &mut egui::Ui, pal: &Colors, c: &Choix, mut nu: impl FnMut(&mut egui::Ui)) -> Option<Demande> {
        let mut sale = false;
        let mut demande = None;
        // capture de test : une scène dépliée (`CENTRE_SCENE=<id>`)
        let ouverte = crate::stockage::essai().then(|| std::env::var("CENTRE_SCENE").ok()).flatten();
        for (i, s) in self.r.scenes.iter_mut().enumerate() {
            egui::CollapsingHeader::new(egui::RichText::new(tr!(&s.nom)).size(13.5)).id_salt(("scene", i)).default_open(ouverte.as_ref() == Some(&s.id)).show(ui, |ui| {
                egui::Grid::new(("grille-scene", i)).num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    ui.label(egui::RichText::new(tr!("Nom")).color(pal.muted));
                    ui.horizontal(|ui| {
                        let mut n = tr!(&s.nom).to_string();
                        if crate::dessin::champ(ui, ("sc-nom", i), &mut n, 220.0, |t| if t.trim().is_empty() { Err(tr!("Nom vide").into()) } else { Ok(t.trim().into()) }) {
                            s.nom = n;
                            sale = true;
                        }
                        if socle::icons::button(ui, socle::icons::Icon::Trash, 22.0, socle::icons::Look::tool(pal), tr!("Supprimer")).clicked() {
                            demande = Some(Demande::Supprimer(i));
                        }
                    });
                    ui.end_row();
                    ui.label(egui::RichText::new(tr!("Écran")).color(pal.muted));
                    egui::ComboBox::from_id_salt(("sc-ecran", i)).width(220.0).selected_text(action_nom(&s.ecran)).show_ui(ui, |ui| {
                        let mut choix = vec![Action::Garder, Action::Couper, Action::Eclairer];
                        choix.extend(c.niveaux.iter().map(|n| Action::Niveau(n.clone())));
                        for x in choix {
                            let n = action_nom(&x);
                            sale |= ui.selectable_value(&mut s.ecran, x, n).changed();
                        }
                    });
                    ui.end_row();
                    sale |= champ_hdr(ui, pal, egui::IdSalt::new(("sc-hdr", i)), &mut s.hdr, c);
                    if c.entrees.len() > 1 || s.entree.is_some() {
                        sale |= choix_option(ui, pal, tr!("Entrée vidéo"), egui::IdSalt::new(("sc-entree", i)), &mut s.entree, &c.entrees);
                    }
                    sale |= champ_sortie(ui, pal, egui::IdSalt::new(("sc-sortie", i)), &mut s.sortie, c);
                    sale |= sorties_apps(ui, pal, i, &mut s.sorties_apps, c);
                    sale |= choix_texte(ui, pal, tr!("Alimentation"), egui::IdSalt::new(("sc-plan", i)), &mut s.energie, &c.plans);
                    ui.label(egui::RichText::new(tr!("Mise en veille")).color(pal.muted));
                    ui.horizontal(|ui| {
                        sale |= ui.add(egui::DragValue::new(&mut s.minuterie).range(0..=600).suffix(" min")).changed();
                    });
                    ui.end_row();
                    sale |= champ_led(ui, pal, &mut s.led);
                    ui.end_row();
                });
                let mut touche = [crate::raccourcis::entree(&s.id, tr!("Raccourci"), &s.raccourci)];
                if socle::ui::raccourcis::editeur(ui, pal, crate::raccourcis::id_scene(i), "Control", &mut touche).is_some() {
                    s.raccourci = touche[0].raccourci.map(|r| r.texte()).unwrap_or_default();
                    demande = Some(Demande::Raccourci(i));
                    sale = true;
                }
                if s.id == "nu" {
                    nu(ui);
                }
                ui.horizontal_wrapped(|ui| {
                    sale |= ui.checkbox(&mut s.notifications, tr!("Notifications coupées")).changed();
                    sale |= ui.checkbox(&mut s.hud, tr!("HUD affiché")).changed();
                    sale |= ui.checkbox(&mut s.micro, tr!("Micro coupé")).changed();
                    sale |= ui.checkbox(&mut s.vigie, tr!("Libérer la mémoire")).changed();
                    sale |= ui.checkbox(&mut s.ecran_eteint, tr!("Écran éteint")).changed();
                    sale |= ui.checkbox(&mut s.anti_veille, tr!("Jamais de veille")).changed();
                    sale |= ui.checkbox(&mut s.medias, tr!("Pause des médias")).changed();
                    sale |= ui.checkbox(&mut s.hud_masque, tr!("HUD masqué")).changed();
                    sale |= ui.checkbox(&mut s.priorites, tr!("Priorité IA")).changed();
                    sale |= ui.checkbox(&mut s.fin_video, tr!("Veille en fin de vidéo")).changed();
                    sale |= ui.checkbox(&mut s.fermer, tr!("Fermer les applis")).changed();
                    if s.id == "jeu" {
                        sale |= ui.checkbox(&mut self.r.jeu_auto, tr!("Se lance avec un jeu à fiche")).changed();
                    }
                });
                if ui.button(tr!("Prendre l'état actuel")).on_hover_text(tr!("Écran, son, micro, alimentation et LED tels qu'ils sont")).clicked() {
                    demande = Some(Demande::EtatActuel(i));
                }
            });
        }
        if ui.button(tr!("+ Scène")).clicked() {
            self.ajouter();
        }
        if sale {
            self.sale = true;
        }
        demande
    }
}

pub fn action_nom(a: &Action) -> String {
    match a {
        Action::Garder => tr!("Ne rien changer").into(),
        Action::Couper => tr!("Normal").into(),
        Action::Eclairer => tr!("Éclairer").into(),
        Action::Niveau(n) => crate::ecran::panneau::nom_niveau(n).into(),
    }
}

/// Choix du HDR (scènes, fiches), si un écran en fait.
pub fn champ_hdr(ui: &mut egui::Ui, pal: &Colors, id: egui::IdSalt, v: &mut Option<bool>, c: &Choix) -> bool {
    (c.hdr || v.is_some()) && choix_option(ui, pal, "HDR", id, v, &[(true, tr!("HDR actif").into()), (false, tr!("HDR coupé").into())])
}

/// Choix de la sortie audio (scènes, fiches).
pub fn champ_sortie(ui: &mut egui::Ui, pal: &Colors, id: egui::IdSalt, v: &mut String, c: &Choix) -> bool {
    let mut change = false;
    ui.label(egui::RichText::new(tr!("Sortie audio")).color(pal.muted));
    let montre = crate::son::model::nom_montre(&c.sorties, v).to_string();
    egui::ComboBox::from_id_salt(id).width(220.0).selected_text(if montre.is_empty() { tr!("Ne rien changer") } else { &montre }).show_ui(ui, |ui| {
        change |= ui.selectable_value(v, String::new(), tr!("Ne rien changer")).changed();
        change |= crate::son::panneau::choix_sorties(ui, &c.sorties, v);
    });
    ui.end_row();
    change
}

/// Champ « LED » (scènes, fiches) : vérifié à la sortie du champ. Renvoie vrai si changé.
pub fn champ_led(ui: &mut egui::Ui, pal: &Colors, v: &mut String) -> bool {
    ui.label(egui::RichText::new(tr!("LED")).color(pal.muted));
    let r = ui.add(egui::TextEdit::singleline(v).desired_width(220.0).hint_text("off, #FF0000, mode:Rainbow"));
    if !r.lost_focus() {
        return false;
    }
    match crate::led::Effet::lire(v) {
        Ok(e) => *v = e.map(|e| e.texte()).unwrap_or_default(),
        Err(e) => crate::avis::erreur(e),
    }
    true
}

/// Sorties par appli d'une scène : une ligne par appli, « + » en ajoute une.
fn sorties_apps(ui: &mut egui::Ui, pal: &Colors, i: usize, v: &mut Vec<(String, String)>, c: &Choix) -> bool {
    let mut change = false;
    ui.label(egui::RichText::new(tr!("Sortie par appli")).color(pal.muted));
    ui.vertical(|ui| {
        let mut retirer = None;
        for (k, (app, sortie)) in v.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let nom = c.apps.iter().find(|(a, _)| a == app).map_or(app.as_str(), |(_, n)| n).to_string();
                egui::ComboBox::from_id_salt(("sc-app", i, k)).width(150.0).selected_text(nom).show_ui(ui, |ui| {
                    for (a, n) in &c.apps {
                        change |= ui.selectable_value(app, a.clone(), n).changed();
                    }
                });
                let montre = crate::son::model::nom_montre(&c.sorties, sortie).to_string();
                egui::ComboBox::from_id_salt(("sc-app-sortie", i, k)).width(150.0).selected_text(montre).show_ui(ui, |ui| {
                    change |= crate::son::panneau::choix_sorties(ui, &c.sorties, sortie);
                });
                if ui.button("×").on_hover_text(tr!("Retirer")).clicked() {
                    retirer = Some(k);
                }
            });
        }
        if let Some(k) = retirer {
            v.remove(k);
            change = true;
        }
        // une appli pas encore choisie, et la première sortie
        let libre = c.apps.iter().find(|(a, _)| !v.iter().any(|(b, _)| a == b));
        if let (Some((a, _)), Some(s)) = (libre, c.sorties.first())
            && ui.button(tr!("+ Appli")).clicked() {
                v.push((a.clone(), s.nom.clone()));
                change = true;
            }
    });
    ui.end_row();
    change
}

/// Liste déroulante « ne rien changer » (None) + valeurs nommées. Renvoie vrai si changé.
fn choix_option<T: Clone + PartialEq>(ui: &mut egui::Ui, pal: &Colors, label: &str, id: egui::IdSalt, v: &mut Option<T>, choix: &[(T, String)]) -> bool {
    let mut change = false;
    ui.label(egui::RichText::new(label).color(pal.muted));
    let actuel = match v {
        None => tr!("Ne rien changer").to_string(),
        // écran débranché : le réglage est gardé
        Some(x) => choix.iter().find(|(y, _)| y == x).map_or_else(|| tr!("Écran débranché").to_string(), |(_, n)| n.clone()),
    };
    egui::ComboBox::from_id_salt(id).width(220.0).selected_text(actuel).show_ui(ui, |ui| {
        change |= ui.selectable_value(v, None, tr!("Ne rien changer")).changed();
        for (x, n) in choix {
            change |= ui.selectable_value(v, Some(x.clone()), n).changed();
        }
    });
    ui.end_row();
    change
}

/// Liste déroulante « ne rien changer » + choix. Renvoie vrai si changé.
pub fn choix_texte(ui: &mut egui::Ui, pal: &Colors, label: &str, id: egui::IdSalt, v: &mut String, choix: &[String]) -> bool {
    let mut change = false;
    ui.label(egui::RichText::new(label).color(pal.muted));
    egui::ComboBox::from_id_salt(id).width(220.0).selected_text(if v.is_empty() { tr!("Ne rien changer") } else { v.as_str() }).show_ui(ui, |ui| {
        change |= ui.selectable_value(v, String::new(), tr!("Ne rien changer")).changed();
        for c in choix {
            change |= ui.selectable_value(v, c.clone(), c).changed();
        }
    });
    ui.end_row();
    change
}

// --- notifications -----------------------------------------------------------------------------

/// « Ne pas déranger » de Windows : pas d'API publique. On passe par l'état WNF de l'assistant
/// de concentration (0 = désactivé, 1 = prioritaires seulement, 2 = alarmes seulement).
/// Méthode non documentée : un refus de Windows est ignoré en silence.
pub mod notifications {
    #[repr(C)]
    struct WnfStateName(u64);
    const QUIETHOURS: WnfStateName = WnfStateName(0x0D83_063E_A3BF_1C75);

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtUpdateWnfStateData(name: *const WnfStateName, buf: *const u8, len: u32, type_id: *const u8, scope: *const u8, stamp: u32, check: u32) -> i32;
        fn NtQueryWnfStateData(name: *const WnfStateName, type_id: *const u8, scope: *const u8, stamp: *mut u32, buf: *mut u8, len: *mut u32) -> i32;
    }

    /// Valeur actuelle, si Windows la donne.
    pub fn lire() -> Option<u32> {
        let mut v = 0u32;
        let mut len = 4u32;
        let mut stamp = 0u32;
        // SAFETY : tampon de 4 octets, taille passée ; aucune autre mémoire touchée.
        let r = unsafe { NtQueryWnfStateData(&QUIETHOURS, std::ptr::null(), std::ptr::null(), &mut stamp, &mut v as *mut u32 as *mut u8, &mut len) };
        (r >= 0 && len == 4).then_some(v)
    }

    pub fn ecrire(v: u32) -> bool {
        // SAFETY : tampon de 4 octets lu par Windows.
        unsafe { NtUpdateWnfStateData(&QUIETHOURS, &v as *const u32 as *const u8, 4, std::ptr::null(), std::ptr::null(), 0, 0) >= 0 }
    }
}

// --- Vigie -------------------------------------------------------------------------------------

/// Lookout, cherchée à côté de Control ou dans l'installation de Copper (`socle::voisines`). Absente : rien.
pub fn vigie(avant: bool) {
    if crate::stockage::essai() {
        return; // règle n° 0
    }
    use std::os::windows::process::CommandExt;
    let Some(exe) = socle::voisines::trouver(&["vigie"], &["Lookout.exe", "Vigie.exe"]) else { return };
    let _ = std::process::Command::new(exe).arg(if avant { "--avant-jeu" } else { "--apres-jeu" }).creation_flags(0x0800_0000).spawn(); // CREATE_NO_WINDOW
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trouver_scenes() {
        let m = Module { r: Reglages::default(), active: None, avant: Avant::default(), sale: false };
        assert_eq!(m.trouver("jeu"), Some(0));
        assert_eq!(m.trouver("Game"), Some(0));
        assert_eq!(m.trouver("film"), Some(1));
        assert_eq!(m.trouver("dodo"), Some(2));
        assert_eq!(m.trouver("inconnue"), None);
        assert_eq!(m.trouver("ia"), Some(4));
    }

    #[test]
    fn ancienne_version_completee() {
        let mut r = Reglages { scenes: defaut()[..4].to_vec(), ..Default::default() };
        r.scenes[2] = Scene { id: "dodo".into(), nom: "Dodo".into(), ecran: Action::Niveau("Nuit".into()), minuterie: 60, ..Default::default() };
        r.scenes[0].hud = false; // réglage de l'utilisateur : gardé
        completer(&mut r);
        assert_eq!(r.scenes.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["jeu", "film", "dodo", "travail", "ia", "nu"]);
        assert_eq!(r.scenes[2], dodo());
        assert!(!r.scenes[0].hud);
    }

    /// Une scène livrée supprimée ne revient pas au lancement ; les réglages d'avant sont repris tels quels.
    #[test]
    fn supprimee_reste_supprimee() {
        let mut r = Reglages { supprimees: vec!["film".into()], ..Default::default() };
        r.scenes.retain(|s| s.id != "film");
        completer(&mut r);
        assert!(!r.scenes.iter().any(|s| s.id == "film"));
        // fichier de la 0.17
        let j = r#"{"scenes":[{"id":"jeu","nom":"Jeu","ecran":"Eclairer","sortie":"Casque","minuterie":12},{"id":"film","nom":"Ciné","led":"off"}]}"#;
        let mut r: Reglages = serde_json::from_str(j).unwrap();
        completer(&mut r);
        assert_eq!((r.scenes[0].sortie.as_str(), r.scenes[0].minuterie, r.scenes[1].nom.as_str(), r.scenes[1].raccourci.as_str(), r.jeu_auto), ("Casque", 12, "Ciné", "", false));
        assert_eq!(r.scenes.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["jeu", "film", "dodo", "travail", "ia", "nu"]);
    }
}
