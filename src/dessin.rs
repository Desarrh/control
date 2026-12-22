//! Habillage du Centre (socle v0.3.0), d'après la maquette B (tuiles) avec la colonne de la
//! maquette A : colonne d'onglets en verre, et sur l'Accueil des tuiles de verre séparées qui
//! flottent sur le fond d'image ; les autres onglets dans un panneau de verre, sections en aplat
//! séparées par des filets fins. Les nombres (points) sont ceux du code des maquettes, rendues
//! au zoom [`ZOOM`].
//! L'app pose l'état de l'habillage dans la mémoire d'egui à chaque image ([`style`]).

use egui::{Color32, CornerRadius, FontId, Id, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use socle::icons::{self, Icon};
use socle::theme::{self, Palette};
use std::ops::RangeInclusive;

/// Zoom de l'interface : celui des maquettes (1,25), d'où une fenêtre de 1600 × 1000 pixels
/// qui contient 1280 × 800 points.
pub const ZOOM: f32 = 1.25;
/// Arrondi de la colonne et du panneau (maquette A).
pub const ARRONDI: f32 = 20.0;
/// Arrondi des tuiles de l'accueil (maquette B).
pub const TUILE: f32 = 26.0;

/// Ce que le dessin a besoin de savoir de l'habillage, pour l'image en cours.
#[derive(Clone, Copy, Default)]
pub struct Etat {
    pub image: bool,
    pub sombre: bool,
    pub pal: Option<Palette>,
    /// rayon des panneaux choisi (`hab.arrondi()`, 20 par défaut)
    pub arrondi: f32,
    /// rayon choisi ou reçu avec un thème (et pas celui de départ de Control)
    pub arrondi_choisi: bool,
    /// densité choisie (`hab.densite()` : 0,8 / 1 / 1,25)
    pub densite: f32,
    /// taille du texte choisie (`apparence.taille_texte` : 0,85 à 1,3)
    pub texte: f32,
}

fn id() -> Id {
    Id::unique("centre.habillage")
}

fn etat(ctx: &egui::Context) -> Etat {
    ctx.data(|d| d.get_temp::<Etat>(id())).unwrap_or_default()
}

/// Rayon d'un élément peint à la main dont le rayon par défaut (pour des panneaux de
/// [`ARRONDI`]) est `base` : suit les coins choisis dans Apparence.
pub fn coin(ui: &Ui, base: f32) -> f32 {
    let e = etat(ui.ctx());
    if e.pal.is_none() { base } else { base * e.arrondi / ARRONDI }
}

/// Rayon des tuiles de l'accueil : [`TUILE`] au départ, celui des panneaux dès qu'il est choisi ou
/// reçu avec un thème (mêmes coins dans toutes les applis).
pub fn coin_tuile(ui: &Ui) -> f32 {
    let e = etat(ui.ctx());
    if e.arrondi_choisi { e.arrondi } else { coin(ui, TUILE) }
}

/// Rayon d'un élément peint à la main, pour `CornerRadius`.
pub fn coin_u8(ui: &Ui, base: f32) -> CornerRadius {
    CornerRadius::same(coin(ui, base).round().clamp(0.0, 255.0) as u8)
}

/// Facteur de densité choisi (0,8 / 1 / 1,25).
pub fn densite(ui: &Ui) -> f32 {
    let d = etat(ui.ctx()).densite;
    if d > 0.0 { d } else { 1.0 }
}

/// Taille du texte choisie (1 = normale).
pub fn texte(ui: &Ui) -> f32 {
    let t = etat(ui.ctx()).texte;
    if t > 0.0 { t } else { 1.0 }
}

/// Hauteur d'une ligne de liste faite main : `base` (densité normale, texte normal) × densité,
/// jamais moins que le texte courant (taille du texte jusqu'à 130 %) : rien n'est coupé.
pub fn haut(ui: &Ui, base: f32) -> f32 {
    (base * densite(ui)).max(ui.text_style_height(&egui::TextStyle::Body) + 6.0).round()
}

fn pal(ui: &Ui) -> Palette {
    etat(ui.ctx()).pal.unwrap_or_else(|| theme::palette(ui.visuals().dark_mode))
}

pub fn f(t: f32) -> FontId {
    FontId::proportional(t)
}
/// Titres et éléments choisis : Segoe UI Bold, comme les maquettes.
pub fn fb(t: f32) -> FontId {
    FontId::new(t, theme::bold())
}
/// Valeurs clés : Segoe UI Black.
pub fn fd(t: f32) -> FontId {
    FontId::new(t, theme::display())
}

/// Surface de verre (zone déclarée, rognée au défilement, liseré fin) ; sans image : aplat.
pub fn verre(ui: &Ui, p: &Palette, r: Rect, rayon: f32) {
    let e = etat(ui.ctx());
    if e.image {
        let z = r.intersect(ui.clip_rect());
        if z.is_positive() {
            socle::theme::verre(ui.ctx(), z, rayon);
        }
        let reflet = if e.sombre { Color32::WHITE.gamma_multiply(0.12) } else { Color32::WHITE.gamma_multiply(0.6) };
        ui.painter().rect_stroke(r, CornerRadius::same(rayon as u8), Stroke::new(1.0, reflet), StrokeKind::Inside);
    } else {
        ui.painter().rect(r, CornerRadius::same(rayon as u8), p.surface, Stroke::new(1.0, p.border), StrokeKind::Inside);
    }
}

/// Élément choisi, en couleurs inversées : (fond, texte), tirées du thème.
pub fn inverse(ui: &Ui) -> (Color32, Color32) {
    let p = pal(ui);
    (p.text, p.popup)
}

/// Texte sur une ligne, coupé par « … » au-delà de `largeur` ; `pos` = bord gauche, milieu.
pub fn ligne(ui: &Ui, pos: egui::Pos2, texte: impl Into<String>, font: FontId, c: Color32, largeur: f32) -> Rect {
    let mut job = egui::text::LayoutJob::simple_singleline(texte.into(), font, c);
    job.wrap = egui::text::TextWrapping::truncate_at_width(largeur.max(10.0));
    let g = ui.painter().layout_job(job);
    let r = Rect::from_min_size(pos2(pos.x, pos.y - g.size().y / 2.0), g.size());
    ui.painter().galley(r.min, g, c);
    r
}

/// Grand curseur vertical (luminosité, volume) : rail arrondi, rempli par le bas, icône dans le
/// remplissage. Clic ou glissé ; flèches haut / bas quand il a le focus.
#[allow(clippy::too_many_arguments)]
pub fn curseur_vertical(ui: &mut Ui, id: Id, r: Rect, v: &mut f32, plage: RangeInclusive<f32>, plein: Color32, icone: Icon, c_icone: Color32) -> egui::Response {
    let p = pal(ui);
    let mut resp = ui.interact(r, id, Sense::click_and_drag());
    let (a, b) = (*plage.start(), *plage.end());
    let avant = *v;
    if let Some(pos) = resp.interact_pointer_pos() {
        *v = a + ((r.bottom() - pos.y) / r.height()).clamp(0.0, 1.0) * (b - a);
    }
    if resp.has_focus() {
        let d = ui.input(|i| i.num_presses(egui::Key::ArrowUp) as f32 - i.num_presses(egui::Key::ArrowDown) as f32);
        if d != 0.0 {
            *v = (*v + d * (b - a) / 100.0).clamp(a, b);
        }
    }
    if *v != avant {
        resp.mark_changed();
    }
    let t = ((*v - a) / (b - a)).clamp(0.0, 1.0);
    let k = coin(ui, (r.width() / 4.0).min(22.0));
    let rayon = CornerRadius::same(k as u8);
    ui.painter().rect_filled(r, rayon, p.soft);
    let h = r.height() * t;
    if h >= 1.0 {
        ui.painter().rect_filled(Rect::from_min_max(pos2(r.left(), r.bottom() - h), r.max), CornerRadius::same(k.min(h / 2.0) as u8), plein);
    }
    let c = if h >= 44.0 { c_icone } else { p.text };
    icons::paint(ui.painter(), Rect::from_center_size(pos2(r.center().x, r.bottom() - 28.0), vec2(24.0, 24.0)), icone, c);
    if resp.has_focus() {
        ui.painter().rect_stroke(r.expand(3.0), rayon, Stroke::new(1.5, p.accent), StrokeKind::Outside);
    }
    resp
}

/// Bouton rond (scènes, bascules) : plein d'accent quand il est actif, sans halo.
pub fn rond(ui: &Ui, c: egui::Pos2, rayon: f32, fond: Color32, icone: Icon, taille: f32, c_icone: Color32) {
    ui.painter().circle_filled(c, rayon, fond);
    icons::paint(ui.painter(), Rect::from_center_size(c, vec2(taille, taille)), icone, c_icone);
}

/// Bouton de l'action attendue, aux couleurs de l'accent.
pub fn primaire(p: &Palette, texte: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(texte).color(p.on_accent)).fill(p.accent)
}

/// Champ de texte pris à la sortie seulement (Entrée, Tab, clic ailleurs) : rien ne change pendant la
/// frappe. `lire` donne la valeur à garder, ou le message d'erreur ; alors l'ancienne revient. Échap
/// abandonne. Vrai si la valeur a changé.
pub fn champ(ui: &mut Ui, id: impl egui::AsIdSalt, v: &mut String, largeur: f32, lire: impl Fn(&str) -> Result<String, String>) -> bool {
    let id = ui.make_persistent_id(id);
    let mut t = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| v.clone());
    let r = ui.add_sized([largeur, ui.spacing().interact_size.y], egui::TextEdit::singleline(&mut t).id(id));
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, t));
        return false;
    }
    ui.data_mut(|d| d.remove::<String>(id));
    if !r.lost_focus() || t == *v || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        return false;
    }
    match lire(&t) {
        Ok(n) => {
            let change = n != *v;
            *v = n;
            change
        }
        Err(e) => {
            crate::avis::erreur(e);
            false
        }
    }
}

/// « 21:00 », « 7h30 » ou « 23 », écrit « HH:MM » à la sortie du champ.
pub fn champ_heure(ui: &mut Ui, id: impl egui::AsIdSalt, v: &mut String, largeur: f32) -> bool {
    champ(ui, id, v, largeur, |t| crate::ecran::model::parse_heure(t).map(crate::ecran::model::heure).ok_or_else(|| socle::tr!("Heure invalide : {h}", h = t)))
}

/// Filet horizontal fin sur toute la largeur.
pub fn filet(ui: &mut Ui) {
    let y = ui.cursor().min.y;
    ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, pal(ui).border));
    ui.add_space(1.0);
}

/// Une section d'onglet : un filet fin la sépare de la précédente, pas de carte.
pub fn section<R>(ui: &mut Ui, contenu: impl FnOnce(&mut Ui) -> R) -> R {
    if ui.min_rect().height() > 2.0 {
        let e = (14.0 * densite(ui)).round();
        ui.add_space(e);
        filet(ui);
        ui.add_space(e);
    }
    contenu(ui)
}

/// Curseur horizontal : rail fin, remplissage d'accent, bouton blanc net (sans halo).
/// Clic ou glissé ; flèches au clavier quand il a le focus. `changed()` si la valeur a bougé.
pub fn curseur(ui: &mut Ui, v: &mut f32, plage: RangeInclusive<f32>, largeur: f32) -> egui::Response {
    let p = pal(ui);
    let (r, mut resp) = ui.allocate_exact_size(vec2(largeur, 24.0), Sense::click_and_drag());
    let (a, b) = (*plage.start(), *plage.end());
    let rail = Rect::from_center_size(r.center(), vec2(r.width() - 16.0, 6.0));
    let avant = *v;
    if let Some(pos) = resp.interact_pointer_pos() {
        *v = a + ((pos.x - rail.left()) / rail.width()).clamp(0.0, 1.0) * (b - a);
    }
    if resp.has_focus() {
        let d = ui.input(|i| i.num_presses(egui::Key::ArrowRight) as f32 - i.num_presses(egui::Key::ArrowLeft) as f32);
        if d != 0.0 {
            *v = (*v + d * (b - a) / 100.0).clamp(a, b);
        }
    }
    if *v != avant {
        resp.mark_changed();
    }
    let t = ((*v - a) / (b - a)).clamp(0.0, 1.0);
    ui.painter().rect_filled(rail, CornerRadius::same(3), p.soft);
    let plein = Rect::from_min_max(rail.min, pos2(rail.left() + rail.width() * t, rail.bottom()));
    ui.painter().rect_filled(plein, CornerRadius::same(3), p.accent);
    let c = pos2(plein.right(), rail.center().y);
    let actif = resp.hovered() || resp.dragged() || resp.has_focus();
    ui.painter().circle(c, if actif { 9.0 } else { 8.0 }, Color32::WHITE, Stroke::new(1.0, Color32::BLACK.gamma_multiply(0.25)));
    if resp.has_focus() {
        ui.painter().circle_stroke(c, 11.0, Stroke::new(1.5, p.accent));
    }
    resp
}

/// Crans de molette tournés sur `r` (+ vers le haut) ; les fractions d'un pavé tactile s'ajoutent.
pub fn crans(ui: &Ui, r: Rect, id: Id) -> f32 {
    if !ui.rect_contains_pointer(r) {
        return 0.0;
    }
    let d: f32 = ui.input(|i| i.events.iter().map(|e| match e {
        egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta, .. } => delta.y,
        egui::Event::MouseWheel { delta, .. } => delta.y / 50.0,
        _ => 0.0,
    }).sum());
    if d == 0.0 {
        return 0.0;
    }
    let total = ui.data(|m| m.get_temp::<f32>(id)).unwrap_or(0.0) + d;
    ui.data_mut(|m| m.insert_temp(id, total.fract()));
    total.trunc()
}

/// Pose l'état de l'image en cours pour les fonctions de dessin.
pub fn style(ctx: &egui::Context, e: Etat) {
    ctx.data_mut(|d| d.insert_temp(id(), e));
}

/// Contrôles un peu plus grands que ceux d'egui. Une seule fois, **avant** `Habillage::new` :
/// la densité choisie dans Apparence part de ces espacements (le thème réappliqué par
/// l'habillage ne touche pas aux espacements).
pub fn espacements(ctx: &egui::Context) {
    ctx.all_styles_mut(|s| {
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size.y = 28.0;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rien ne change pendant la frappe ; Entrée prend l'heure, une heure invalide rend l'ancienne.
    #[test]
    fn heure_prise_a_la_sortie_du_champ() {
        let ctx = egui::Context::default();
        let mut v = "21:00".to_string();
        let mut image = |v: &mut String, events: Vec<egui::Event>| {
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 100.0))), focused: true, events, ..Default::default() };
            let mut change = false;
            ctx.run_ui(raw, |ui| change |= champ_heure(ui, "h", v, 120.0)).textures_delta.clear();
            change
        };
        let touche = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        let clic = |bas| egui::Event::PointerButton { pos: pos2(40.0, 14.0), button: egui::PointerButton::Primary, pressed: bas, modifiers: Default::default() };
        // clic, tout effacer, taper le texte, puis sortir
        let mut saisir = |v: &mut String, t: &str, sortie| {
            image(v, vec![egui::Event::PointerMoved(pos2(40.0, 14.0))]);
            image(v, vec![clic(true)]);
            image(v, vec![clic(false), touche(egui::Key::End)]);
            for _ in 0..8 {
                image(v, vec![touche(egui::Key::Backspace), touche(egui::Key::Delete)]);
            }
            for c in t.chars() {
                assert!(!image(v, vec![egui::Event::Text(c.into())]), "pendant la frappe");
            }
            image(v, vec![touche(sortie)])
        };
        assert!(saisir(&mut v, "7h30", egui::Key::Enter));
        assert_eq!(v, "07:30");
        assert!(!saisir(&mut v, "25:00", egui::Key::Enter));
        assert_eq!(v, "07:30", "heure invalide");
        assert!(!saisir(&mut v, "9:15", egui::Key::Escape));
        assert_eq!(v, "07:30", "abandon");
        assert!(saisir(&mut v, "2", egui::Key::Tab));
        assert_eq!(v, "02:00");
    }
}
