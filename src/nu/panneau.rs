//! La petite fenêtre de « Windows nu » : aperçu avant fermeture, puis, bureau fermé, l'heure, la
//! mémoire, les applis Copper, les fenêtres ouvertes et « Rétablir ». Même largeur que le
//! mini-panneau ; repliée, il ne reste que l'heure et « Rétablir ».

use super::{Module, Phase};
use crate::dessin;
use egui::{Align2, Color32, Id, Rect, Sense, Ui, pos2, vec2};
use socle::icons::{self, Icon, Look};
use socle::theme::identite::{self, Identite};
use socle::theme::{Palette, anim};
use socle::tr;
use std::time::Duration;

/// Applis Copper montrées, dans cet ordre, et leur icône.
pub const COPPER: [(&Identite, Icon); 8] = [
    (&identite::TUBE, Icon::Video),
    (&identite::EXPLORATEUR, Icon::Folder),
    (&identite::LANCEUR, Icon::Search),
    (&identite::LECTEUR, Icon::Play),
    (&identite::TACHES, Icon::Check),
    (&identite::MEMOIRE, Icon::History),
    (&identite::BILAN, Icon::Chart),
    (&identite::VIGIE, Icon::Eye),
];

const RANG: f32 = 36.0;
const TETE: f32 = 52.0;
const BOUTON: f32 = 44.0;
const BAS: f32 = 14.0;
const COTE: f32 = 14.0;
/// lignes de l'aperçu, et fenêtres, visibles sans défiler
const LIGNES: usize = 9;
const FENETRES: usize = 7;
const PAR_RANGEE: usize = 8;
/// hauteur d'une rangée d'applis Copper
const APPLIS: f32 = 44.0;
/// fenêtre repliée
pub const REPLIEE: egui::Vec2 = vec2(176.0, 52.0);

/// Ce que la fenêtre demande à l'appli.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Geste {
    Lancer,
    Annuler,
    Retablir,
    Rester,
    /// ouvrir le grand panneau
    Control,
    Deplacer,
}

/// « 1,4 Go », « 318 Mo ».
pub fn octets(n: u64) -> String {
    let mo = n >> 20;
    if mo < 1000 {
        return tr!("{n} Mo", n = mo);
    }
    let v = format!("{:.1}", n as f64 / (1u64 << 30) as f64);
    tr!("{n} Go", n = if socle::i18n::current() == "fr" { v.replace('.', ",") } else { v })
}

impl Module {
    fn lignes(&self) -> (Vec<usize>, Vec<usize>) {
        let v = self.apercu.as_deref().unwrap_or_default();
        (0..v.len()).partition(|i| self.premiers.contains(&v[*i].p.cle))
    }

    fn rangs_apercu(&self) -> usize {
        let (choisies, autres) = self.lignes();
        1 + choisies.len() + !autres.is_empty() as usize + if self.autres { autres.len() } else { 0 }
    }

    fn case_absent(&self) -> bool {
        !self.r.absent.is_empty()
    }

    /// Taille voulue, en points.
    pub fn taille(&self) -> egui::Vec2 {
        let bouton = BOUTON + BAS;
        let absent = if self.case_absent() { RANG } else { 0.0 };
        let h = if self.apercu.is_some() {
            TETE + self.rangs_apercu().min(LIGNES) as f32 * RANG + absent + 44.0 + bouton
        } else {
            match self.vue.phase {
                Phase::Active if self.replie => return REPLIEE,
                Phase::Active => {
                    let applis = self.applis.len().div_ceil(PAR_RANGEE) as f32 * APPLIS;
                    let limite = if self.vue.limite.is_some() { 50.0 } else { 0.0 };
                    let note = if self.note().is_empty() { 0.0 } else { 28.0 };
                    let f = self.fenetres.len().min(FENETRES) as f32 * RANG;
                    TETE + 6.0 + limite + applis + f + if f > 0.0 { 10.0 } else { 0.0 } + note + absent + bouton
                }
                Phase::Echec | Phase::Reprise => 98.0 + bouton,
                Phase::Retour => 90.0,
                _ => 96.0 + bouton,
            }
        };
        vec2(crate::app::MINI, h)
    }

    /// Ce qui n'a pas pu se fermer.
    fn note(&self) -> String {
        if self.vue.copie {
            return tr!("Copie en cours : bureau gardé").into();
        }
        if self.vue.restes.is_empty() { String::new() } else { tr!("Restés ouverts : {a}", a = self.vue.restes.join(", ")) }
    }

    pub fn ui(&mut self, ui: &mut Ui, p: &Palette) -> Option<Geste> {
        let z = ui.max_rect().shrink2(vec2(COTE, 0.0));
        let replie = self.apercu.is_none() && self.vue.phase == Phase::Active && self.replie;
        // glisser la fenêtre par le haut, à gauche de ses boutons (repliée : par l'heure)
        let haut = Rect::from_min_size(ui.max_rect().min, vec2(ui.max_rect().width() - 44.0, TETE));
        let glisse = !replie && ui.interact(haut, Id::unique("nu.haut"), Sense::drag()).drag_started();
        let g = if self.apercu.is_some() {
            self.ui_apercu(ui, p, z)
        } else {
            match self.vue.phase {
                Phase::Active if self.replie => self.ui_repliee(ui, p, z),
                Phase::Active => self.ui_active(ui, p, z),
                Phase::Echec | Phase::Reprise => self.ui_question(ui, p, z),
                _ => self.ui_attente(ui, p, z),
            }
        };
        g.or(glisse.then_some(Geste::Deplacer))
    }

    fn ui_apercu(&mut self, ui: &mut Ui, p: &Palette, z: Rect) -> Option<Geste> {
        let mut g = None;
        let tete = Rect::from_min_size(z.min, vec2(z.width(), TETE));
        icons::paint(ui.painter(), Rect::from_center_size(pos2(z.left() + 12.0, tete.center().y), vec2(20.0, 20.0)), Icon::Memory, p.accent);
        dessin::ligne(ui, pos2(z.left() + 32.0, tete.center().y), tr!("Windows nu"), dessin::fd(18.0), p.text, z.width() - 90.0);

        let (choisies, autres) = self.lignes();
        let rangs = self.rangs_apercu();
        let liste = Rect::from_min_size(pos2(z.left(), tete.bottom()), vec2(z.width(), rangs.min(LIGNES) as f32 * RANG));
        let mut bascule: Option<(usize, bool)> = None;
        let mut enfant = ui.new_child(egui::UiBuilder::new().max_rect(liste).id_salt("nu.liste"));
        enfant.spacing_mut().item_spacing = vec2(0.0, 0.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut enfant, |ui| {
            let large = z.width();
            let rang = |ui: &mut Ui| ui.allocate_exact_size(vec2(large, RANG), Sense::hover()).0;
            // le bureau d'abord : c'est lui que la scène ferme
            let r = rang(ui);
            if case(ui, p, r, Id::unique("nu.bureau"), self.bureau, tr!("Bureau et barre des tâches"), &octets(self.bureau_mo), true).clicked() {
                self.bureau = !self.bureau;
            }
            let v = self.apercu.as_deref().unwrap_or_default();
            let mut ligne = |ui: &mut Ui, i: usize| {
                let (l, r) = (&v[i], rang(ui));
                if l.p.travail {
                    // un travail tourne dedans : montrée, jamais fermée
                    icons::paint(ui.painter(), Rect::from_center_size(pos2(r.left() + 11.0, r.center().y), vec2(16.0, 16.0)), Icon::Shield, p.muted);
                    dessin::ligne(ui, pos2(r.left() + 32.0, r.center().y), &l.p.nom, dessin::f(13.5), p.muted, large - 40.0);
                    ui.interact(r, Id::unique(("nu.garde", &l.p.cle)), Sense::hover()).on_hover_text(tr!("Un travail y tourne : gardée"));
                    return;
                }
                let retour = Rect::from_center_size(pos2(r.right() - 11.0, r.center().y), vec2(24.0, 28.0));
                let corps = r.with_max_x(if l.choisi { retour.left() - 4.0 } else { r.right() });
                if case(ui, p, corps, Id::unique(("nu.appli", &l.p.cle)), l.choisi, &l.p.nom, &octets(l.p.memoire), true).clicked() {
                    bascule = Some((i, false));
                }
                if l.choisi {
                    let s = ui.interact(retour, Id::unique(("nu.revient", &l.p.cle)), Sense::click()).on_hover_text(if l.revient { tr!("Relancée au retour") } else { tr!("Pas relancée au retour") });
                    let c = if l.revient { p.accent } else { p.muted.gamma_multiply(if s.hovered() { 1.0 } else { 0.45 }) };
                    icons::paint(ui.painter(), Rect::from_center_size(retour.center(), vec2(15.0, 15.0)), Icon::Refresh, c);
                    if s.clicked() {
                        bascule = Some((i, true));
                    }
                }
            };
            choisies.iter().for_each(|i| ligne(ui, *i));
            if !autres.is_empty() {
                let r = ui.allocate_exact_size(vec2(large, RANG), Sense::hover()).0;
                let s = survol(ui, p, r, Id::unique("nu.autres"));
                icons::paint(ui.painter(), Rect::from_center_size(pos2(r.left() + 11.0, r.center().y), vec2(14.0, 14.0)), if self.autres { Icon::ChevronUp } else { Icon::ChevronDown }, p.muted);
                dessin::ligne(ui, pos2(r.left() + 32.0, r.center().y), tr!("Autres applis"), dessin::f(13.5), p.muted, large - 40.0);
                if s.clicked() {
                    self.autres = !self.autres;
                }
                if self.autres {
                    autres.iter().for_each(|i| ligne(ui, *i));
                }
            }
        });
        if let Some((i, revient)) = bascule
            && let Some(l) = self.apercu.as_mut().and_then(|v| v.get_mut(i)) {
                if revient {
                    l.revient = !l.revient;
                    self.r.revenir(&l.p.cle, l.revient);
                } else {
                    l.choisi = !l.choisi;
                    self.r.choisir(&l.p.cle, l.choisi);
                }
                self.sale = true;
            }
        let mut y = liste.bottom();
        if self.case_absent() {
            let r = Rect::from_min_size(pos2(z.left(), y), vec2(z.width(), RANG));
            if case(ui, p, r, Id::unique("nu.absent"), self.absent, tr!("Je m'en vais"), "", true).clicked() {
                self.absent = !self.absent;
            }
            y += RANG;
        }
        // total, à droite sous les tailles
        let total: u64 = self.apercu.iter().flatten().filter(|l| l.choisi && !l.p.travail).map(|l| l.p.memoire).sum::<u64>() + if self.bureau { self.bureau_mo } else { 0 };
        ui.painter().hline(z.x_range(), y + 4.0, egui::Stroke::new(1.0, p.border));
        dessin::ligne(ui, pos2(z.left(), y + 24.0), tr!("À récupérer"), dessin::f(13.5), p.muted, z.width() * 0.5);
        ui.painter().text(pos2(z.right(), y + 24.0), Align2::RIGHT_CENTER, format!("≈ {}", octets(total)), dessin::fb(16.0), p.text);
        y += 44.0;
        let r = Rect::from_min_size(pos2(z.left(), y), vec2(z.width(), BOUTON));
        let (a, b) = moities(r);
        if bouton(ui, p, a, Id::unique("nu.annuler"), tr!("Annuler"), "", false).clicked() {
            g = Some(Geste::Annuler);
        }
        if bouton(ui, p, b, Id::unique("nu.lancer"), tr!("Fermer"), "", true).clicked() && total > 0 {
            g = Some(Geste::Lancer);
        }
        g
    }

    fn ui_active(&mut self, ui: &mut Ui, p: &Palette, z: Rect) -> Option<Geste> {
        let mut g = None;
        let cy = z.top() + TETE / 2.0 + 2.0;
        heure(ui, p, pos2(z.left(), cy), 24.0);
        // mémoire libre, et ce que la scène a rendu
        let rendu = self.memoire.0.saturating_sub(self.vue.etat.libre);
        let bas = z.right() - 32.0;
        let t = ui.painter().text(pos2(bas, cy), Align2::RIGHT_CENTER, tr!("{m} libres", m = octets(self.memoire.0)), dessin::fb(14.0), p.text);
        if rendu >> 20 >= 100 && self.vue.etat.libre > 0 && t.left() - z.left() > 160.0 {
            ui.painter().text(pos2(t.left() - 8.0, cy), Align2::RIGHT_CENTER, format!("+{}", octets(rendu)), dessin::f(12.5), p.add);
        }
        if ui.put(Rect::from_center_size(pos2(z.right() - 10.0, cy), vec2(26.0, 26.0)), |ui: &mut Ui| icons::button(ui, Icon::ChevronDown, 26.0, Look::tool(p), tr!("Réduire"))).clicked() {
            self.replie = true;
        }
        let mut y = z.top() + TETE + 6.0;
        // première fois : sans réponse, tout revient
        if let Some(s) = self.vue.limite {
            let r = Rect::from_min_size(pos2(z.left(), y), vec2(z.width(), 42.0));
            ui.painter().rect_filled(r, dessin::coin_u8(ui, 12.0), p.accent.gamma_multiply(0.18));
            dessin::ligne(ui, pos2(r.left() + 14.0, r.center().y), tr!("Retour dans {s} s", s = s), dessin::fb(14.0), p.text, r.width() - 110.0);
            let b = Rect::from_min_max(pos2(r.right() - 92.0, r.top() + 6.0), pos2(r.right() - 6.0, r.bottom() - 6.0));
            if bouton(ui, p, b, Id::unique("nu.rester"), tr!("Rester"), "", false).clicked() {
                g = Some(Geste::Rester);
            }
            y += 50.0;
        }
        let pas = z.width() / PAR_RANGEE as f32;
        let mut ouvrir = None;
        for (i, (nom, chemin)) in self.applis.iter().enumerate() {
            let c = pos2(z.left() + pas * ((i % PAR_RANGEE) as f32 + 0.5), y + (i / PAR_RANGEE) as f32 * APPLIS + 20.0);
            let r = ui.interact(Rect::from_center_size(c, vec2(pas, APPLIS)), Id::unique(("nu.copper", i)), Sense::click());
            let h = anim::t(ui.ctx(), r.id.with("h"), r.hovered());
            let (couleur, icone) = COPPER.iter().find(|(x, _)| x.nom.eq_ignore_ascii_case(nom)).map_or((p.text, Icon::Star), |(x, i)| (if p.dark { x.accent_sombre } else { x.accent_clair }, *i));
            dessin::rond(ui, c, 17.0, couleur.gamma_multiply(0.16 + 0.12 * h), icone, 17.0, couleur);
            if r.on_hover_text(nom).clicked() {
                ouvrir = Some(chemin.clone());
            }
        }
        if let Some(c) = ouvrir
            && let Err(e) = self.moteur.sys.lancer(&format!("\"{c}\"")) {
                crate::avis::erreur(e);
            }
        y += self.applis.len().div_ceil(PAR_RANGEE) as f32 * APPLIS;
        let n = self.fenetres.len();
        if n > 0 {
            y += 5.0;
            let liste = Rect::from_min_size(pos2(z.left(), y), vec2(z.width(), n.min(FENETRES) as f32 * RANG));
            let mut enfant = ui.new_child(egui::UiBuilder::new().max_rect(liste).id_salt("nu.fenetres"));
            enfant.spacing_mut().item_spacing = vec2(0.0, 0.0);
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut enfant, |ui| {
                for f in &self.fenetres {
                    let r = ui.allocate_exact_size(vec2(z.width(), RANG), Sense::hover()).0;
                    if survol(ui, p, r, Id::unique(("nu.fenetre", f.id))).clicked() {
                        self.moteur.sys.activer(f.id);
                    }
                    dessin::ligne(ui, pos2(r.left() + 8.0, r.center().y), &f.titre, dessin::f(13.5), p.text, r.width() - 16.0);
                }
            });
            y = liste.bottom() + 5.0;
        }
        let note = self.note();
        if !note.is_empty() {
            let r = Rect::from_min_size(pos2(z.left(), y), vec2(z.width(), 28.0));
            dessin::ligne(ui, pos2(r.left() + 8.0, r.center().y), &note, dessin::f(12.5), p.muted, r.width() - 16.0);
            ui.interact(r, Id::unique("nu.note"), Sense::hover()).on_hover_text(&note);
            y += 28.0;
        }
        if self.case_absent() {
            let r = Rect::from_min_size(pos2(z.left(), y), vec2(z.width(), RANG));
            let la = !self.vue.etat.present.is_empty();
            if case(ui, p, r, Id::unique("nu.absent"), la, tr!("Je m'en vais"), "", true).clicked() {
                self.moteur.partir((!la).then(|| self.commandes()).flatten());
            }
            y += RANG;
        }
        let r = Rect::from_min_size(pos2(z.left(), y), vec2(z.width() - BOUTON - 8.0, BOUTON));
        if bouton(ui, p, r, Id::unique("nu.retablir"), tr!("Rétablir"), &self.touche(), true).clicked() {
            g = Some(Geste::Retablir);
        }
        let c = Rect::from_min_size(pos2(r.right() + 8.0, y), vec2(BOUTON, BOUTON));
        let s = ui.interact(c, Id::unique("nu.control"), Sense::click()).on_hover_text(tr!("Ouvrir Control"));
        let h = anim::t(ui.ctx(), s.id.with("h"), s.hovered());
        ui.painter().rect_filled(c, dessin::coin_u8(ui, 14.0), p.text.gamma_multiply(0.09 + 0.07 * h));
        icons::paint(ui.painter(), Rect::from_center_size(c.center(), vec2(18.0, 18.0)), Icon::Settings, p.text);
        if s.clicked() {
            g = Some(Geste::Control);
        }
        g
    }

    /// L'heure et « Rétablir » ; un clic sur l'heure rouvre la fenêtre.
    fn ui_repliee(&mut self, ui: &mut Ui, p: &Palette, z: Rect) -> Option<Geste> {
        let cy = z.center().y;
        let r = Rect::from_min_max(pos2(z.left() - 6.0, z.top() + 8.0), pos2(z.right() - 38.0, z.bottom() - 8.0));
        let s = survol(ui, p, r, Id::unique("nu.deplier")).interact(Sense::drag());
        heure(ui, p, pos2(z.left() + 2.0, cy), 20.0);
        icons::paint(ui.painter(), Rect::from_center_size(pos2(r.right() - 16.0, cy), vec2(14.0, 14.0)), Icon::ChevronUp, p.muted);
        let glisse = s.drag_started();
        if s.clicked() {
            self.replie = false;
        }
        let b = Rect::from_center_size(pos2(z.right() - 16.0, cy), vec2(34.0, 34.0));
        let s = ui.interact(b, Id::unique("nu.retablir"), Sense::click()).on_hover_text(tr!("Rétablir"));
        let h = anim::t(ui.ctx(), s.id.with("h"), s.hovered());
        dessin::rond(ui, b.center(), 17.0, p.accent.gamma_multiply(1.0 - 0.1 * h), Icon::Undo, 17.0, p.on_accent);
        if glisse {
            return Some(Geste::Deplacer);
        }
        s.clicked().then_some(Geste::Retablir)
    }

    /// Fermeture ou retour en cours. « Rétablir » reste là pendant la fermeture.
    fn ui_attente(&mut self, ui: &mut Ui, p: &Palette, z: Rect) -> Option<Geste> {
        let ferme = self.vue.phase == Phase::Fermeture;
        let (titre, part) = if ferme {
            let (n, t) = self.vue.avance;
            (tr!("Fermeture").to_string(), n as f32 / t.max(1) as f32)
        } else {
            let e = self.vue.essai;
            (if e > 1 { tr!("Retour, essai {n}", n = e) } else { tr!("Retour").to_string() }, e as f32 / super::ESSAIS as f32)
        };
        dessin::ligne(ui, pos2(z.left(), z.top() + 32.0), titre, dessin::fd(18.0), p.text, z.width() - 70.0);
        if ferme && self.vue.avance.1 > 0 {
            ui.painter().text(pos2(z.right(), z.top() + 32.0), Align2::RIGHT_CENTER, format!("{} / {}", self.vue.avance.0, self.vue.avance.1), dessin::f(13.5), p.muted);
        }
        let rail = Rect::from_min_size(pos2(z.left(), z.top() + 62.0), vec2(z.width(), 6.0));
        ui.painter().rect_filled(rail, 3, p.text.gamma_multiply(0.12));
        let part = ui.ctx().animate_value_with_time(Id::unique("nu.part"), part.clamp(0.06, 1.0), 0.2);
        ui.painter().rect_filled(rail.with_max_x(rail.left() + rail.width() * part), 3, p.accent);
        let r = Rect::from_min_size(pos2(z.left(), z.top() + 96.0), vec2(z.width(), BOUTON));
        (ferme && bouton(ui, p, r, Id::unique("nu.retablir"), tr!("Rétablir"), &self.touche(), false).clicked()).then_some(Geste::Retablir)
    }

    /// Bureau fermé trouvé au démarrage, ou barre qui n'est pas revenue.
    fn ui_question(&mut self, ui: &mut Ui, p: &Palette, z: Rect) -> Option<Geste> {
        let echec = self.vue.phase == Phase::Echec;
        let (icone, couleur) = if echec { (Icon::Warning, p.del) } else { (Icon::Info, p.accent) };
        icons::paint(ui.painter(), Rect::from_center_size(pos2(z.left() + 12.0, z.top() + 36.0), vec2(22.0, 22.0)), icone, couleur);
        dessin::ligne(ui, pos2(z.left() + 34.0, z.top() + 36.0), if echec { tr!("Le bureau n'est pas revenu") } else { tr!("Le bureau est fermé") }, dessin::fb(16.0), p.text, z.width() - 34.0);
        let sous = match (echec, self.vue.copie) {
            (true, true) => tr!("Copie de fichiers en cours"),
            (true, false) => tr!("Redémarrer le PC remet tout"),
            _ => tr!("Control s'était arrêté"),
        };
        dessin::ligne(ui, pos2(z.left() + 34.0, z.top() + 66.0), sous, dessin::f(13.5), p.muted, z.width() - 34.0);
        if !self.vue.erreur.is_empty() {
            ui.interact(Rect::from_min_size(z.min, vec2(z.width(), 90.0)), Id::unique("nu.erreur"), Sense::hover()).on_hover_text(&self.vue.erreur);
        }
        let r = Rect::from_min_size(pos2(z.left(), z.top() + 98.0), vec2(z.width(), BOUTON));
        if echec {
            return bouton(ui, p, r, Id::unique("nu.retablir"), tr!("Réessayer"), &self.touche(), true).clicked().then_some(Geste::Retablir);
        }
        let (a, b) = moities(r);
        if bouton(ui, p, a, Id::unique("nu.rester"), tr!("Rester"), "", false).clicked() {
            return Some(Geste::Rester);
        }
        bouton(ui, p, b, Id::unique("nu.retablir"), tr!("Rétablir"), "", true).clicked().then_some(Geste::Retablir)
    }

    /// Réglages de la scène : le raccourci de « Rétablir ». Vrai si la saisie a changé.
    pub fn ui_reglages(&mut self, ui: &mut Ui, p: &Palette) {
        let mut touche = [crate::raccourcis::entree("nu", tr!("Rétablir"), &self.r.raccourci)];
        if socle::ui::raccourcis::editeur(ui, p, crate::raccourcis::id_nu(), "Control", &mut touche).is_some() {
            // jamais vide : ce raccourci est la sortie de secours
            if let Some(t) = touche[0].raccourci.map(|r| r.texte()).filter(|t| crate::raccourcis::parse(t).is_some()) {
                self.r.raccourci = t;
                self.sale = true;
            }
        }
    }
}

/// L'heure ; une image au changement de minute.
fn heure(ui: &Ui, p: &Palette, pos: egui::Pos2, taille: f32) {
    let (h, m, s, ms) = crate::app::heure_locale();
    ui.painter().text(pos, Align2::LEFT_CENTER, format!("{h:02}:{m:02}"), dessin::fd(taille), p.text);
    ui.ctx().request_repaint_after(Duration::from_millis((60 - s as u64) * 1000 - ms as u64 + 20));
}

fn moities(r: Rect) -> (Rect, Rect) {
    let l = (r.width() - 8.0) / 2.0;
    (r.with_max_x(r.left() + l), r.with_min_x(r.right() - l))
}

fn survol(ui: &Ui, p: &Palette, r: Rect, id: Id) -> egui::Response {
    let s = ui.interact(r, id, Sense::click());
    let h = anim::t(ui.ctx(), s.id.with("h"), s.hovered());
    if h > 0.0 {
        ui.painter().rect_filled(r.shrink2(vec2(0.0, 1.0)), dessin::coin_u8(ui, 10.0), p.text.gamma_multiply(0.08 * h));
    }
    s
}

/// Case, nom, valeur à droite. Toute la ligne se clique.
#[allow(clippy::too_many_arguments)]
fn case(ui: &Ui, p: &Palette, r: Rect, id: Id, on: bool, nom: &str, valeur: &str, actif: bool) -> egui::Response {
    let s = survol(ui, p, r, id);
    let c = Rect::from_center_size(pos2(r.left() + 11.0, r.center().y), vec2(18.0, 18.0));
    ui.painter().rect_filled(c, dessin::coin_u8(ui, 5.0), if on { p.accent } else { p.text.gamma_multiply(0.14) });
    if on {
        icons::paint(ui.painter(), c.shrink(3.0), Icon::Check, p.on_accent);
    }
    let v = ui.painter().text(pos2(r.right() - 4.0, r.center().y), Align2::RIGHT_CENTER, valeur, dessin::f(12.5), p.muted);
    dessin::ligne(ui, pos2(r.left() + 32.0, r.center().y), nom, dessin::f(13.5), if on && actif { p.text } else { p.muted }, v.left() - r.left() - 42.0);
    s
}

fn bouton(ui: &Ui, p: &Palette, r: Rect, id: Id, texte: &str, touche: &str, principal: bool) -> egui::Response {
    let s = ui.interact(r, id, Sense::click());
    let h = anim::t(ui.ctx(), s.id.with("h"), s.hovered());
    let (fond, c) = if principal { (p.accent.gamma_multiply(1.0 - 0.1 * h), p.on_accent) } else { (p.text.gamma_multiply(0.09 + 0.07 * h), p.text) };
    ui.painter().rect_filled(r, dessin::coin_u8(ui, 14.0), fond);
    if touche.is_empty() {
        ui.painter().text(r.center(), Align2::CENTER_CENTER, texte, dessin::fb(14.0), c);
    } else {
        ui.painter().text(pos2(r.left() + 16.0, r.center().y), Align2::LEFT_CENTER, texte, dessin::fb(14.0), c);
        ui.painter().text(pos2(r.right() - 14.0, r.center().y), Align2::RIGHT_CENTER, touche, dessin::f(12.0), Color32::from_rgba_premultiplied(c.r(), c.g(), c.b(), 255).gamma_multiply(0.75));
    }
    s
}

/// Garde l'ordre à l'écran d'une lecture à l'autre : une ligne ne saute pas sous la souris.
pub fn garder_ordre<T, K: PartialEq>(avant: &[T], apres: &mut [T], cle: impl Fn(&T) -> K) {
    apres.sort_by_key(|x| avant.iter().position(|a| cle(a) == cle(x)).unwrap_or(usize::MAX));
}

/// Aide des essais : les lignes choisies.
#[cfg(test)]
pub fn choisies(v: &[super::Ligne]) -> Vec<&str> {
    v.iter().filter(|l| l.choisi && !l.p.travail).map(|l| l.p.cle.as_str()).collect()
}
