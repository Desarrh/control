//! Onglet Son (ex-Mixeur) : sortie, volume général, une ligne par app, bascule automatique.
//! Le dessin collecte des actions, appliquées ensuite (convention des apps).

use crate::avis;
use crate::son::audio::{Audio, Session, Sortie};
use crate::son::model::*;
use crate::tray;
use egui::{CornerRadius, Rect, Sense, TextureHandle, Ui, vec2};
use socle::icons::{self, Icon, Look};
use socle::theme::Palette as Colors;
use socle::tr;
use std::collections::HashMap;
use std::time::{Duration, Instant};

const PAS: f32 = 0.02;

enum Action {
    Sortie(String),
    General(f32),
    GeneralMuet(bool),
    Volume(String, f32),
    Muet(String, bool),
    /// sortie d'une app, par son nom (None : celle par défaut)
    SortieApp(String, Option<String>),
    Bascule,
}

pub struct Module {
    pub audio: Box<dyn Audio>,
    pub moteur: Moteur,
    sessions: Vec<Session>,
    pub sorties: Vec<Sortie>,
    general: (f32, bool),
    cretes: (f32, Vec<(String, f32)>),
    vues: Vec<String>,
    icones: HashMap<String, Option<TextureHandle>>,
    dernier_lu: Instant,
    molette: f32,
    sale_depuis: Option<Instant>,
    /// la sortie prioritaire était-elle branchée au dernier changement de périphérique ?
    prioritaire_la: bool,
    dernier_pid: u32,
    /// sorties par app de la scène active : devant celles qui sont mémorisées
    scene: Vec<(String, String)>,
    /// périphérique changé : numéro de la lecture attendue avant la bascule automatique
    periph: Option<u64>,
    vumetre: bool,
}

fn arrondi_pct(v: f32) -> String {
    format!("{} %", pct(v))
}

/// Bascule automatique : la sortie prioritaire (ex. casque) vient d'apparaître → elle ;
/// elle vient de disparaître → la sortie de repli. Renvoie (sortie à choisir, présente).
pub fn bascule_auto<'a>(sorties: &'a [Sortie], prioritaire: &str, repli: &str, avant: bool) -> (Option<&'a Sortie>, bool) {
    if prioritaire.trim().is_empty() {
        return (None, false);
    }
    let p = choisir_sortie(sorties, prioritaire);
    let la = p.is_some();
    let cible = match (avant, la) {
        (false, true) => p,
        (true, false) if !repli.trim().is_empty() => choisir_sortie(sorties, repli),
        _ => None,
    };
    (cible.filter(|s| !s.defaut), la)
}

impl Module {
    pub fn new(audio: Box<dyn Audio>, reglages: Reglages) -> Self {
        let mut a = Module {
            audio,
            moteur: Moteur::new(reglages),
            sessions: vec![],
            sorties: vec![],
            general: (0.0, false),
            cretes: (0.0, vec![]),
            vues: vec![],
            icones: HashMap::new(),
            dernier_lu: Instant::now(),
            molette: 0.0,
            sale_depuis: None,
            prioritaire_la: false,
            dernier_pid: 0,
            scene: vec![],
            periph: None,
            vumetre: false,
        };
        a.rafraichir();
        a.prioritaire_la = bascule_auto(&a.sorties, &a.moteur.reglages.prioritaire, "", false).1;
        a
    }

    /// Signal de Windows (appli qui joue, périphérique) : lecture demandée, `lecture` suit.
    pub fn signal(&mut self, peripherique: bool) -> Option<String> {
        if peripherique {
            self.audio.oublier();
        }
        match self.audio.relire() {
            Some(n) => {
                if peripherique {
                    self.periph = Some(n);
                }
                None
            }
            None if peripherique => self.peripheriques(),
            None => {
                self.rafraichir();
                None
            }
        }
    }

    /// Une lecture demandée est arrivée.
    pub fn lecture(&mut self) -> Option<String> {
        if self.periph.is_some_and(|n| n <= self.audio.lu()) {
            self.periph = None;
            return self.peripheriques();
        }
        self.rafraichir();
        None
    }

    /// Avant de se fier au volume d'une appli (raccourci, début d'un jeu) : il a pu changer dans le
    /// mélangeur de Windows, qui ne prévient pas. Attend la lecture, sauf si elle est récente.
    fn frais(&mut self) {
        if self.dernier_lu.elapsed() > Duration::from_secs(1)
            && let Some(n) = self.audio.relire() {
                self.audio.attendre(n, Duration::from_millis(100));
            }
        self.rafraichir();
    }

    /// Onglet Son à l'écran ou non.
    pub fn vumetre(&mut self, oui: bool) {
        if self.vumetre != oui {
            self.vumetre = self.audio.vumetre(oui) && oui;
        }
    }

    /// Prend le dernier état lu et applique mémoire et profils aux nouvelles sessions.
    pub fn rafraichir(&mut self) {
        self.sorties = self.audio.sorties().unwrap_or_default();
        match self.audio.sessions() {
            Ok(s) => {
                for x in s.iter().filter(|x| !self.vues.contains(&x.app)) {
                    let voulue = self.sortie_voulue(&x.app);
                    // partie pendant une scène, finie depuis : Windows l'envoie encore là-bas
                    let rendre = self.moteur.reglages.a_rendre.contains(&x.app) && !self.moteur.routees.contains(&x.app);
                    if voulue.is_none() && !rendre {
                        continue;
                    }
                    match envoyer(&*self.audio, &self.sorties, x, voulue.as_deref()) {
                        Ok(()) if rendre => {
                            self.moteur.reglages.a_rendre.remove(&x.app);
                            self.moteur.sale = true;
                        }
                        Ok(()) => {}
                        Err(e) => avis::erreur(e),
                    }
                }
                self.moteur.synchroniser(&*self.audio, &s, &mut self.vues);
                // relire si on vient d'appliquer un volume mémorisé
                self.sessions = self.audio.sessions().unwrap_or(s);
            }
            Err(e) => avis::erreur(tr!("Sessions audio : {e}", e = e)),
        }
        self.general = self.audio.general().unwrap_or((0.0, false));
        self.dernier_lu = Instant::now();
    }

    /// Sortie voulue pour une app : celle de la scène, sinon celle qui est mémorisée.
    fn sortie_voulue(&self, app: &str) -> Option<String> {
        self.scene.iter().find(|(a, _)| a == app).map(|(_, s)| s.clone()).or_else(|| self.moteur.reglages.sorties_apps.get(app).cloned())
    }

    /// Sorties par app d'une scène (vide : fin de la scène). Rien n'est mémorisé.
    pub fn sorties_scene(&mut self, v: Vec<(String, String)>) {
        let avant = std::mem::replace(&mut self.scene, v);
        self.moteur.routees = self.scene.iter().map(|(a, _)| a.clone()).collect();
        let n = self.moteur.reglages.a_rendre.len();
        self.moteur.reglages.a_rendre.extend(self.moteur.routees.iter().cloned());
        self.moteur.sale |= self.moteur.reglages.a_rendre.len() != n;
        self.rafraichir();
        let touchees: Vec<String> = avant.iter().chain(&self.scene).map(|(a, _)| a.clone()).collect();
        for s in self.sessions.iter().filter(|s| touchees.contains(&s.app)) {
            match envoyer(&*self.audio, &self.sorties, s, self.sortie_voulue(&s.app).as_deref()) {
                Ok(()) if !self.moteur.routees.contains(&s.app) => {
                    self.moteur.reglages.a_rendre.remove(&s.app);
                    self.moteur.sale = true;
                }
                Ok(()) => {}
                Err(e) => avis::erreur(e),
            }
        }
        self.rafraichir();
    }

    /// Apps connues, pour l'éditeur des scènes : celles qui ont du son, puis les mémorisées.
    pub fn apps(&self) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = self.sessions.iter().filter(|s| s.app != "systeme").map(|s| (s.app.clone(), s.nom.clone())).collect();
        for a in self.moteur.reglages.volumes.keys().filter(|a| *a != "systeme") {
            if !v.iter().any(|(b, _)| a == b) {
                v.push((a.clone(), a.clone()));
            }
        }
        v
    }

    #[cfg(test)]
    pub fn sortie_de(&self, app: &str) -> Option<String> {
        self.sessions.iter().find(|s| s.app == app)?.sortie.clone()
    }

    /// Changement de périphérique lu : bascule automatique éventuelle.
    fn peripheriques(&mut self) -> Option<String> {
        self.rafraichir();
        let r = &self.moteur.reglages;
        let (cible, la) = bascule_auto(&self.sorties, &r.prioritaire, &r.repli, self.prioritaire_la);
        self.prioritaire_la = la;
        let s = cible?.clone();
        match self.audio.set_sortie(&s.id) {
            Ok(()) => {
                self.rafraichir();
                Some(self.dire_sortie(&s))
            }
            Err(e) => Some(e),
        }
    }

    /// Nom montré d'une sortie.
    pub fn nom<'a>(&self, s: &'a Sortie) -> &'a str {
        nom_montre(&self.sorties, &s.nom)
    }

    fn dire_sortie(&self, s: &Sortie) -> String {
        tr!("Sortie : {s}", s = self.nom(s))
    }

    /// Volume général changé ailleurs (touches du clavier, Windows). Vrai si l'infobulle change.
    pub fn general_change(&mut self, v: f32, muet: bool) -> bool {
        self.audio.general_vu(v, muet);
        let avant = std::mem::replace(&mut self.general, (v, muet));
        (pct(avant.0), avant.1) != (pct(v), muet)
    }

    /// Son de Windows revenu depuis le lancement.
    pub fn brancher(&mut self, audio: Box<dyn Audio>) {
        self.audio = audio;
        self.vues.clear();
        self.rafraichir();
    }

    /// Fin propre : les volumes du jeu en cours ne lui survivent pas.
    pub fn quitter(&mut self) {
        if let Some(pid) = self.moteur.actif.as_ref().map(|a| a.pid) {
            self.fin(pid);
        }
        self.audio.finir();
    }

    /// Une ligne pour l'infobulle et l'accueil : sortie et volume.
    pub fn resume(&self) -> String {
        let s = self.sorties.iter().find(|s| s.defaut).map(|s| self.nom(s)).unwrap_or(tr!("aucune sortie"));
        let v = arrondi_pct(self.general.0);
        if self.general.1 { format!("{s} · {v} ({})", tr!("muet")) } else { format!("{s} · {v}") }
    }

    /// Volume général (0 → 1) et sourdine, tels que lus à la dernière relecture.
    pub fn general(&self) -> (f32, bool) {
        self.general
    }

    /// Volume général réglé ailleurs que dans l'onglet (grand curseur de l'accueil).
    pub fn regler_general(&mut self, v: f32) {
        self.appliquer(Action::General(v));
    }

    pub fn general_muet(&mut self, muet: bool) {
        self.appliquer(Action::GeneralMuet(muet));
    }

    pub fn on_show(&mut self) {
        if self.audio.relire().is_none() {
            self.rafraichir();
        }
    }

    /// Molette sur l'icône : volume général.
    pub fn molette_icone(&mut self, crans: i32) -> String {
        let (g, _) = self.audio.general().unwrap_or(self.general);
        let v = (g + crans as f32 * PAS).clamp(0.0, 1.0);
        match regler_general(&*self.audio, v) {
            Ok(g) => self.general = g,
            Err(e) => return tr!("Volume : {e}", e = e),
        }
        let t = tr!("Volume {v}", v = arrondi_pct(v));
        if self.general.1 { format!("{t} ({})", tr!("muet")) } else { t }
    }

    /// Raccourcis de l'appli au premier plan : volume ou sourdine. Monter le son le rétablit.
    pub fn premier_plan_volume(&mut self, exe: &str, g: Geste) -> String {
        self.frais();
        let Some(s) = trouver_exe(&self.sessions, exe).cloned() else {
            return tr!("{app} : aucun son", app = crate::son::audio::cle(exe));
        };
        let muet = if g == Geste::Muet { !s.muet } else { s.muet && !matches!(g, Geste::Pas(d) if d > 0.0) };
        if muet != s.muet {
            self.appliquer(Action::Muet(s.app.clone(), muet));
        }
        let mut v = s.volume;
        if let Geste::Pas(d) = g {
            v = (v + d).clamp(0.0, 1.0);
            self.appliquer(Action::Volume(s.app.clone(), v));
        }
        if muet { format!("{} · {}", s.nom, tr!("muet")) } else { format!("{} · {}", s.nom, arrondi_pct(v)) }
    }

    /// Raccourci ou menu : sortie suivante. Renvoie le texte du toast.
    pub fn sortie_suivante(&mut self) -> String {
        let sorties = self.audio.sorties().unwrap_or_default();
        let Some(s) = choisir_sortie(&sorties, "suivante").cloned() else {
            return tr!("Une seule sortie").into();
        };
        self.choisir_sortie(&s)
    }

    pub fn choisir_sortie(&mut self, s: &Sortie) -> String {
        match self.audio.set_sortie(&s.id) {
            Ok(()) => {
                self.rafraichir();
                self.dire_sortie(s)
            }
            Err(e) => e,
        }
    }

    /// Sortie par son nom (scènes) : `None` si introuvable.
    pub fn sortie_nommee(&mut self, q: &str) -> Option<String> {
        let sorties = self.audio.sorties().unwrap_or_default();
        let s = choisir_sortie(&sorties, q)?.clone();
        Some(if s.defaut { self.dire_sortie(&s) } else { self.choisir_sortie(&s) })
    }

    pub fn sortie_actuelle(&self) -> Option<String> {
        self.sorties.iter().find(|s| s.defaut).map(|s| s.nom.clone())
    }

    pub fn premier_plan(&mut self, pid: u32, exe: &str) -> Option<String> {
        if pid == self.dernier_pid {
            return None;
        }
        self.dernier_pid = pid;
        let app = crate::son::audio::cle(exe);
        if self.moteur.profil_de(&app).is_some() {
            self.frais(); // les volumes d'avant le jeu
        }
        let nom = self.moteur.premier_plan(&*self.audio, &app, pid)?;
        tray::attendre_fin(pid);
        self.rafraichir();
        Some(tr!("Profil {nom}", nom = nom))
    }

    pub fn fin(&mut self, pid: u32) {
        if self.moteur.fin(&*self.audio, pid).is_some() {
            self.rafraichir();
        }
    }

    /// Enregistre les réglages une seconde après le dernier changement. Renvoie le prochain réveil.
    pub fn tick(&mut self) -> Option<Duration> {
        if !self.moteur.sale {
            return None;
        }
        let t = *self.sale_depuis.get_or_insert_with(Instant::now);
        let reste = Duration::from_secs(1).saturating_sub(t.elapsed());
        if reste.is_zero() {
            self.flush();
            None
        } else {
            Some(reste)
        }
    }

    pub fn flush(&mut self) {
        if !self.moteur.sale {
            return;
        }
        self.moteur.sale = false;
        self.sale_depuis = None;
        if let Err(e) = socle::settings::save_to(&chemin(), &self.moteur.reglages) {
            avis::erreur(tr!(socle::i18n::txt::REGLAGES_ERREUR, e = e));
        }
    }

    fn icone(&mut self, ctx: &egui::Context, s: &Session) -> Option<TextureHandle> {
        let exe = s.exe.as_ref()?;
        self.icones
            .entry(s.app.clone())
            .or_insert_with(|| {
                let (w, h, px) = crate::son::icones::exe(exe)?;
                Some(ctx.load_texture(&s.app, egui::ColorImage::from_rgba_unmultiplied([w, h], &px), egui::TextureOptions::LINEAR))
            })
            .clone()
    }

    // --- dessin ------------------------------------------------------------------------------

    pub fn ui(&mut self, ui: &mut Ui, pal: &Colors) {
        // son sur son propre fil : il prévient quand quelque chose bouge
        let annonce = self.vumetre;
        if !annonce && self.dernier_lu.elapsed() > Duration::from_secs(1) {
            self.rafraichir();
        }
        self.cretes = self.audio.cretes();
        let ctx = ui.ctx().clone();
        let mut actions = vec![];
        self.dessiner(ui, pal, &ctx, &mut actions);
        for a in actions {
            self.appliquer(a);
        }
        if !annonce {
            // vumètre : ~20 images/s, seulement onglet ouvert
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    fn dessiner(&mut self, ui: &mut Ui, pal: &Colors, ctx: &egui::Context, act: &mut Vec<Action>) {
        let largeur = ui.available_width().min(720.0);
        ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
        let lg = largeur;
        crate::dessin::section(ui, |ui| {
        socle::ui::section_header(ui, pal, tr!("SORTIE"));
        for s in &self.sorties {
            let r = ui.add_sized([largeur, crate::dessin::haut(ui, 30.0)], egui::Button::selectable(s.defaut, self.nom(s)).right_text(""));
            if r.on_hover_text(&s.nom).clicked() && !s.defaut {
                act.push(Action::Sortie(s.id.clone()));
            }
        }
        if self.sorties.is_empty() {
            ui.label(egui::RichText::new(tr!("Aucune")).color(pal.muted));
        }
        ui.add_space(8.0);
        let (g, gm) = self.general;
        let r = ligne(ui, pal, lg, None, Icon::Volume, tr!("Général"), g, gm, self.cretes.0, &mut self.molette, None);
        if let Some(v) = r.0 {
            act.push(Action::General(v));
        }
        if r.1 {
            act.push(Action::GeneralMuet(!gm));
        }
        });
        crate::dessin::section(ui, |ui| {
        socle::ui::section_header(ui, pal, tr!("APPLICATIONS"));
        if self.sessions.is_empty() {
            ui.label(egui::RichText::new(tr!("Aucune")).color(pal.muted));
        }
        let sessions = self.sessions.clone();
        for s in &sessions {
            let tex = self.icone(ctx, s);
            let crete = self.cretes.1.iter().find(|(a, _)| *a == s.app).map_or(0.0, |x| x.1);
            let ic = if s.app == "systeme" { Icon::Settings } else { Icon::Audio };
            let nom = if s.app == "systeme" { tr!("Sons système") } else { s.nom.as_str() };
            let mut sortie = s.sortie.as_ref().map(|id| self.sorties.iter().find(|o| o.id == *id).map_or(tr!("Débranchée"), |o| o.nom.as_str()).to_string());
            let avant = sortie.clone();
            let choix = (s.app != "systeme" && self.sorties.len() > 1).then_some((&mut sortie, &self.sorties[..]));
            let r = ligne(ui, pal, lg, tex.as_ref(), ic, nom, s.volume, s.muet, crete, &mut self.molette, choix);
            if sortie != avant {
                act.push(Action::SortieApp(s.app.clone(), sortie));
            }
            if let Some(v) = r.0 {
                act.push(Action::Volume(s.app.clone(), v));
            }
            if r.1 {
                act.push(Action::Muet(s.app.clone(), !s.muet));
            }
        }
        if let Some(a) = &self.moteur.actif {
            ui.label(egui::RichText::new(tr!("Profil : {nom}", nom = a.nom)).color(pal.live).size(12.5));
        }
        });
        crate::dessin::section(ui, |ui| {
        socle::ui::section_header(ui, pal, tr!("BASCULE AUTOMATIQUE"));
        let sorties = &self.sorties;
        let r = &mut self.moteur.reglages;
        let mut change = false;
        ui.horizontal(|ui| {
            for (lbl, champ, id) in [(tr!("Prioritaire"), &mut r.prioritaire, "prio"), (tr!("Repli"), &mut r.repli, "repli")] {
                ui.label(egui::RichText::new(lbl).color(pal.muted)).on_hover_text(tr!("Dès qu'elle est branchée"));
                egui::ComboBox::from_id_salt(id).width(200.0).selected_text(if champ.is_empty() { tr!("Aucune") } else { nom_montre(sorties, champ) }).show_ui(ui, |ui| {
                    change |= ui.selectable_value(champ, String::new(), tr!("Aucune")).changed();
                    change |= choix_sorties(ui, sorties, champ);
                });
            }
        });
        if change {
            act.push(Action::Bascule);
        }
        });
    }

    fn appliquer(&mut self, a: Action) {
        let r = match a {
            Action::Sortie(id) => self.audio.set_sortie(&id).map(|_| self.rafraichir()),
            Action::General(v) => regler_general(&*self.audio, v).map(|g| self.general = g),
            Action::GeneralMuet(m) => self.audio.set_general_muet(m).map(|_| {
                self.general.1 = m;
            }),
            Action::Volume(app, v) => self.moteur.regler(&*self.audio, &app, v).map(|_| {
                if let Some(s) = self.sessions.iter_mut().find(|s| s.app == app) {
                    s.volume = v;
                }
            }),
            Action::Muet(app, m) => self.audio.set_muet(&app, m).map(|_| {
                if let Some(s) = self.sessions.iter_mut().find(|s| s.app == app) {
                    s.muet = m;
                }
            }),
            Action::SortieApp(app, nom) => {
                let r = match self.sessions.iter().find(|s| s.app == app) {
                    Some(s) => envoyer(&*self.audio, &self.sorties, s, nom.as_deref()),
                    None => Ok(()),
                };
                if r.is_ok() {
                    match nom {
                        Some(n) => drop(self.moteur.reglages.sorties_apps.insert(app, n)),
                        None => drop(self.moteur.reglages.sorties_apps.remove(&app)),
                    }
                    self.moteur.sale = true;
                    self.rafraichir();
                }
                r
            }
            Action::Bascule => {
                self.moteur.sale = true;
                self.prioritaire_la = bascule_auto(&self.sorties, &self.moteur.reglages.prioritaire, "", false).1;
                Ok(())
            }
        };
        if let Err(e) = r {
            avis::erreur(e);
        }
    }
}

/// Les sorties dans une liste déroulante : nom court montré, nom entier retenu.
pub fn choix_sorties(ui: &mut Ui, sorties: &[Sortie], v: &mut String) -> bool {
    let actuelle = choisir_sortie(sorties, v).filter(|_| !v.is_empty()).map(|s| s.id.clone());
    let mut change = false;
    for s in sorties {
        if ui.selectable_label(actuelle.as_ref() == Some(&s.id), nom_montre(sorties, &s.nom)).on_hover_text(&s.nom).clicked() && actuelle.as_ref() != Some(&s.id) {
            *v = s.nom.clone();
            change = true;
        }
    }
    change
}

/// Largeur de la liste des sorties au bout d'une ligne.
const L_SORTIE: f32 = 130.0;

/// Une ligne : icône, nom, curseur avec vumètre, pourcentage, sourdine, sortie (à plusieurs).
/// Renvoie (nouveau volume, clic sur sourdine). Molette sur la ligne = ±2 %.
#[allow(clippy::too_many_arguments)]
fn ligne(ui: &mut Ui, pal: &Colors, largeur: f32, tex: Option<&TextureHandle>, ic: Icon, nom: &str, vol: f32, muet: bool, crete: f32, accu: &mut f32, sortie: Option<(&mut Option<String>, &[Sortie])>) -> (Option<f32>, bool) {
    let mut out = (None, false);
    let curseur = (largeur - 24.0 - 180.0 - 38.0 - 24.0 - 4.0 * 8.0 - if sortie.is_some() { L_SORTIE + 8.0 } else { 0.0 }).max(120.0);
    let r = ui.horizontal(|ui| {
        ui.set_height(crate::dessin::haut(ui, 34.0));
        let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
        match tex {
            Some(t) => {
                egui::Image::new(t).paint_at(ui, rect);
            }
            None => icons::paint(ui.painter(), rect, ic, pal.muted),
        }
        let couleur = if muet { pal.muted } else { pal.text };
        ui.allocate_ui_with_layout(vec2(180.0, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_width(180.0);
            ui.add(egui::Label::new(egui::RichText::new(nom).color(couleur)).truncate()).on_hover_text(nom);
        });
        let mut p = vol * 100.0;
        let s = crate::dessin::curseur(ui, &mut p, 0.0..=100.0, curseur);
        if s.changed() {
            out.0 = Some(p / 100.0);
        }
        // vumètre fin sous le curseur
        let b = s.rect;
        let barre = Rect::from_min_size(egui::pos2(b.left() + 10.0, b.center().y + 7.0), vec2(b.width() - 20.0, 3.0));
        ui.painter().rect_filled(barre, CornerRadius::same(1), pal.soft);
        let c = if muet { 0.0 } else { crete.clamp(0.0, 1.0) };
        if c > 0.005 {
            let plein = Rect::from_min_size(barre.min, vec2(barre.width() * c, 3.0));
            ui.painter().rect_filled(plein, CornerRadius::same(1), if c > 0.95 { pal.live } else { pal.accent });
        }
        ui.add_sized([38.0, 24.0], egui::Label::new(egui::RichText::new(arrondi_pct(vol)).color(pal.muted).size(12.5)));
        let ic = if muet { Icon::Mute } else { Icon::Volume };
        let look = if muet { Look::active(pal) } else { Look::tool(pal) };
        if icons::button(ui, ic, 24.0, look, if muet { tr!("Rétablir le son") } else { tr!("Couper le son") }).clicked() {
            out.1 = true;
        }
        if let Some((v, sorties)) = sortie {
            let texte = v.as_ref().map_or(tr!("Par défaut"), |n| nom_montre(sorties, n)).to_string();
            egui::ComboBox::from_id_salt(("sortie-app", nom)).width(L_SORTIE).truncate().selected_text(egui::RichText::new(texte).size(12.5)).show_ui(ui, |ui| {
                ui.selectable_value(v, None, tr!("Par défaut"));
                let mut n = v.clone().unwrap_or_default();
                if choix_sorties(ui, sorties, &mut n) {
                    *v = Some(n);
                }
            });
        }
    });
    // molette sur la ligne
    if r.response.contains_pointer() {
        let d: f32 = ui.input(|i| {
            i.events
                .iter()
                .map(|e| match e {
                    egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta, .. } => delta.y,
                    egui::Event::MouseWheel { delta, .. } => delta.y / 50.0,
                    _ => 0.0,
                })
                .sum()
        });
        *accu += d;
        let crans = accu.trunc();
        if crans != 0.0 {
            *accu -= crans;
            out.0 = Some((out.0.unwrap_or(vol) + crans * PAS).clamp(0.0, 1.0));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(nom: &str, defaut: bool) -> Sortie {
        Sortie { id: nom.into(), nom: nom.into(), defaut }
    }

    #[test]
    fn volume_de_l_appli_au_premier_plan() {
        crate::essai::dossier("son");
        let mut m = Module::new(Box::new(crate::son::audio::Faux::demo()), Reglages::default());
        let exe = r"C:\Riot\VALORANT.exe";
        assert_eq!(m.premier_plan_volume(exe, Geste::Pas(-0.05)), "Star Racer · 85 %");
        assert_eq!(m.premier_plan_volume(exe, Geste::Muet), "Star Racer · muet");
        assert_eq!(m.premier_plan_volume(exe, Geste::Pas(-0.05)), "Star Racer · muet", "baisser ne rétablit pas le son");
        assert_eq!(m.premier_plan_volume(exe, Geste::Pas(0.05)), "Star Racer · 85 %", "monter, si");
        assert_eq!(m.moteur.reglages.volumes.get("valorant"), Some(&85), "mémorisé");
        assert_eq!(m.premier_plan_volume(r"C:\x\notepad.exe", Geste::Muet), "notepad : aucun son");
    }

    #[test]
    fn sortie_par_app_memorisee() {
        crate::essai::dossier("son");
        let mut m = Module::new(Box::new(crate::son::audio::Faux::demo()), Reglages::default());
        m.appliquer(Action::SortieApp("opera".into(), Some("Speakers".into())));
        assert_eq!(m.sortie_de("opera").as_deref(), Some("enceintes"));
        // relancé : la sortie choisie est remise dès que l'app joue
        let r = m.moteur.reglages.clone();
        let mut m = Module::new(Box::new(crate::son::audio::Faux::demo()), r);
        assert_eq!(m.sortie_de("opera").as_deref(), Some("enceintes"));
        m.appliquer(Action::SortieApp("opera".into(), None));
        assert_eq!((m.sortie_de("opera"), m.moteur.reglages.sorties_apps.len()), (None, 0));
        // sortie débranchée : rien ne bouge, le choix reste
        m.moteur.reglages.sorties_apps.insert("discord".into(), "Bluetooth".into());
        m.vues.clear();
        m.rafraichir();
        assert_eq!(m.sortie_de("discord"), None);
        assert_eq!(m.moteur.reglages.sorties_apps.len(), 1);
    }

    /// Quitter Control en plein jeu rend les volumes.
    #[test]
    fn quitter_pendant_un_jeu() {
        crate::essai::dossier("son");
        let mut r = Reglages::default();
        r.profils.push(Profil { nom: "Star".into(), declencheur: "valorant".into(), regles: parse_regles("discord 20").unwrap() });
        let mut m = Module::new(Box::new(crate::son::audio::Faux::demo()), r);
        let vol = |m: &Module| pct(m.sessions.iter().find(|s| s.app == "discord").unwrap().volume);
        m.moteur.premier_plan(&*m.audio, "valorant", 42);
        m.rafraichir();
        assert_eq!(vol(&m), 20);
        m.quitter();
        assert_eq!((vol(&m), m.moteur.actif.is_none()), (100, true));
    }

    /// Appli fermée avant la fin de la scène : rendue quand elle rejoue, même après un
    /// redémarrage.
    #[test]
    fn appli_fermee_pendant_une_scene() {
        crate::essai::dossier("son");
        #[derive(Clone)]
        struct Win(std::rc::Rc<crate::son::audio::Faux>);
        impl Audio for Win {
            fn sessions(&self) -> Result<Vec<Session>, String> { self.0.sessions() }
            fn set_volume(&self, a: &str, v: f32) -> Result<(), String> { self.0.set_volume(a, v) }
            fn set_muet(&self, a: &str, m: bool) -> Result<(), String> { self.0.set_muet(a, m) }
            fn general(&self) -> Result<(f32, bool), String> { self.0.general() }
            fn set_general(&self, v: f32) -> Result<(), String> { self.0.set_general(v) }
            fn set_general_muet(&self, m: bool) -> Result<(), String> { self.0.set_general_muet(m) }
            fn sorties(&self) -> Result<Vec<Sortie>, String> { self.0.sorties() }
            fn set_sortie(&self, id: &str) -> Result<(), String> { self.0.set_sortie(id) }
            fn set_sortie_app(&self, a: &str, id: Option<&str>) -> Result<(), String> { self.0.set_sortie_app(a, id) }
            fn cretes(&self) -> (f32, Vec<(String, f32)>) { self.0.cretes() }
        }
        let w = Win(std::rc::Rc::new(crate::son::audio::Faux::demo()));
        let mut m = Module::new(Box::new(w.clone()), Reglages::default());
        m.sorties_scene(vec![("opera".into(), "Speakers".into()), ("discord".into(), "Speakers".into())]);
        let i = w.0.0.lock().unwrap().sessions.iter().position(|s| s.app == "opera").unwrap();
        let ferme = w.0.0.lock().unwrap().sessions.remove(i);
        assert_eq!(ferme.sortie.as_deref(), Some("enceintes"));
        m.rafraichir();
        m.sorties_scene(vec![]);
        assert_eq!(m.sortie_de("discord"), None);
        assert_eq!(m.moteur.reglages.a_rendre.iter().collect::<Vec<_>>(), ["opera"]);
        // le lendemain
        let mut m = Module::new(Box::new(w.clone()), m.moteur.reglages.clone());
        w.0.0.lock().unwrap().sessions.push(ferme);
        m.rafraichir();
        assert_eq!((m.sortie_de("opera"), m.moteur.reglages.a_rendre.len()), (None, 0));
    }

    #[test]
    fn bascule_casque() {
        let avec = [s("Enceintes (Realtek)", true), s("Casque (Studio Headphones)", false)];
        let sans = [s("Enceintes (Realtek)", false)];
        // casque branché → casque
        let (c, la) = bascule_auto(&avec, "Casque", "Enceintes", false);
        assert_eq!((c.map(|s| s.nom.as_str()), la), (Some("Casque (Studio Headphones)"), true));
        // toujours branché : on ne touche plus (choix manuel respecté)
        assert_eq!(bascule_auto(&avec, "Casque", "Enceintes", true).0, None);
        // débranché → repli
        assert_eq!(bascule_auto(&sans, "Casque", "Enceintes", true).0.map(|s| s.nom.as_str()), Some("Enceintes (Realtek)"));
        // rien de réglé → rien
        assert_eq!(bascule_auto(&avec, "", "", false), (None, false));
    }
}
