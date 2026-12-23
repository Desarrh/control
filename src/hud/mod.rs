//! Jeu : HUD en jeu (ex-HUD), overlay GDI sans injection. L'overlay vit sur son propre thread
//! (`overlay.rs`) ; ce module garde les réglages, l'onglet et les commandes.

use crate::avis;
use egui::RichText;
use socle::theme::Palette as Colors;
use socle::tr;

mod capteurs;
mod etw;
mod images;
mod jeux;
pub mod overlay;
mod ping;
pub mod reglages;

use reglages::{Coin, Mode};

const TAILLES: [i32; 3] = [13, 16, 22];

pub struct Module {
    pub r: reglages::Reglages,
    sale: bool,
    /// Texte des listes éditables (une entrée par ligne), gardé tel que tapé.
    txt_exclus: String,
    txt_jeux: String,
    thread: Option<std::thread::JoinHandle<()>>,
    /// ce qui passe devant le mode choisi, du plus fort au plus faible : rappel du soir, scène,
    /// ligne de commande
    rappel: bool,
    scene: Option<bool>,
    commande: Option<bool>,
}

/// Une entrée par ligne, en minuscules, sans vides.
fn lignes(t: &str) -> Vec<String> {
    t.lines().map(|l| l.trim().to_lowercase()).filter(|l| !l.is_empty()).collect()
}

impl Module {
    /// Hors mode test, lance l'overlay (jamais en test : aucune fenêtre, aucun ETW).
    pub fn new(test: bool) -> Self {
        let r: reglages::Reglages = crate::stockage::charger("hud");
        Module { txt_exclus: r.exclus.join("\n"), txt_jeux: r.jeux.join("\n"), r, sale: false, thread: if test { None } else { overlay::demarrer() }, rappel: false, scene: None, commande: None }
    }

    /// Comme l'ancien Ctrl+Maj+H. Renvoie le texte du toast.
    pub fn basculer(&mut self) -> String {
        let etait = overlay::visible();
        overlay::basculer();
        if etait { tr!("HUD masqué") } else { tr!("HUD affiché") }.to_string()
    }

    /// Affichage imposé en ce moment (None : automatique).
    fn voulu(&self) -> Option<bool> {
        self.rappel.then_some(true).or(self.scene).or(self.commande).or(self.r.mode.impose())
    }

    fn poser(&mut self) {
        overlay::forcer(self.voulu());
    }

    /// Scène qui affiche ou masque le HUD ; `None` : finie, le choix de l'utilisateur revient.
    pub fn scene(&mut self, v: Option<bool>) {
        if self.scene != v {
            self.scene = v;
            self.poser();
        }
    }

    /// Rappel du soir pendant un jeu : visible même si le HUD est masqué.
    pub fn rappel(&mut self, oui: bool) {
        self.rappel = oui;
        self.poser();
    }

    /// `--hud afficher|masquer` : jusqu'à la fermeture de Control.
    pub fn commande(&mut self, affiche: bool) {
        self.commande = Some(affiche);
        self.scene = None;
        self.poser();
    }

    /// Mode choisi dans l'onglet : enregistré.
    fn choisir(&mut self, m: Mode) {
        self.r.mode = m;
        (self.scene, self.commande) = (None, None);
        self.sale = true;
        self.poser();
    }

    pub fn affiche(&self) -> bool {
        overlay::visible()
    }

    /// Un jeu est-il au premier plan (mêmes règles que l'affichage automatique) ? Relit la
    /// bibliothèque : à n'appeler que rarement.
    pub fn en_jeu(&self) -> bool {
        overlay::en_jeu(&self.r)
    }

    pub fn resume(&self) -> String {
        let base = match self.voulu() {
            Some(false) => return tr!("HUD masqué").to_string(),
            Some(true) => tr!("HUD affiché"),
            None => tr!("HUD automatique"),
        };
        match overlay::images_par_seconde() {
            0 => base.to_string(),
            n => format!("{base} · {}", tr!("{n} i/s", n = n)),
        }
    }

    /// Jeux et exclusions venus des fiches par jeu (ajoutés à ceux des réglages, non enregistrés).
    pub fn set_fiches(&mut self, jeux: Vec<String>, exclus: Vec<String>) {
        let min = |v: Vec<String>| v.into_iter().map(|s| s.to_lowercase()).collect();
        overlay::fiches(min(jeux), min(exclus));
    }

    pub fn cli(&mut self, _args: &[String]) -> Option<Result<String, String>> {
        None
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, pal: &Colors) {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
        let mut mode = Mode::TOUS.iter().position(|m| *m == self.r.mode).unwrap_or(0);
        if socle::ui::segmented(ui, pal, &mut mode, &[(None, tr!("Automatique")), (None, tr!("Affiché")), (None, tr!("Masqué"))]) {
            self.choisir(Mode::TOUS[mode]);
        }
        ui.add_space(4.0);

        let r = &mut self.r;
        let mut s = false;
        let mut coin = [Coin::HautGauche, Coin::HautDroite, Coin::BasGauche, Coin::BasDroite].iter().position(|c| *c == r.coin).unwrap_or(0);
        let c0 = coin;
        socle::ui::segmented(ui, pal, &mut coin, &[(None, tr!("Haut gauche")), (None, tr!("Haut droite")), (None, tr!("Bas gauche")), (None, tr!("Bas droite"))]);
        if coin != c0 {
            r.coin = [Coin::HautGauche, Coin::HautDroite, Coin::BasGauche, Coin::BasDroite][coin];
            s = true;
        }
        let mut t = TAILLES.iter().position(|x| *x == r.taille).unwrap_or(usize::MAX);
        let t0 = t;
        socle::ui::segmented(ui, pal, &mut t, &[(None, tr!("Petite")), (None, tr!("Moyenne")), (None, tr!("Grande"))]);
        if t != t0 {
            r.taille = TAILLES[t];
            s = true;
        }
        ui.horizontal(|ui| {
            ui.label(tr!("Opacité"));
            s |= crate::dessin::curseur(ui, &mut r.opacite, 0.2..=1.0, 240.0).changed();
            ui.label(RichText::new(format!("{:.0} %", r.opacite * 100.0)).color(pal.muted));
        });

        ui.add_space(4.0);
        let e = &mut r.elements;
        for (b, nom) in [
            (&mut e.images, tr!("FPS")),
            (&mut e.temps_image, tr!("Temps d'image, 1 % bas")),
            (&mut e.gpu, tr!("GPU")),
            (&mut e.cpu, tr!("CPU")),
            (&mut e.ram, tr!("RAM")),
            (&mut e.heure, tr!("Heure")),
            (&mut e.ping, tr!("Ping")),
        ] {
            s |= ui.checkbox(b, nom).changed();
        }
        ui.horizontal(|ui| {
            ui.label(tr!("Hôte du ping"));
            s |= ui.add(egui::TextEdit::singleline(&mut r.hote_ping).desired_width(180.0)).changed();
        });
        s |= ui.checkbox(&mut r.plein_ecran, tr!("Plein écran")).on_hover_text(tr!("Toutes les applis plein écran")).changed();

        ui.add_space(4.0);
        ui.label(RichText::new(tr!("Jamais sur")).color(pal.muted).size(12.5)).on_hover_text(tr!("Un exe par ligne"));
        if ui.add(egui::TextEdit::multiline(&mut self.txt_exclus).desired_rows(4).desired_width(260.0)).changed() {
            r.exclus = lignes(&self.txt_exclus);
            s = true;
        }
        ui.label(RichText::new(tr!("Toujours sur")).color(pal.muted).size(12.5)).on_hover_text(tr!("Un exe par ligne"));
        if ui.add(egui::TextEdit::multiline(&mut self.txt_jeux).desired_rows(2).desired_width(260.0)).changed() {
            r.jeux = lignes(&self.txt_jeux);
            s = true;
        }
        self.sale |= s;

        // Indication discrète : sans droits, pas d'images par seconde.
        let info = match etw::etat() {
            etw::Etat::Refuse => Some(tr!("FPS : droits manquants").to_string()),
            etw::Etat::Erreur(c) => Some(tr!("FPS indisponibles ({c})", c = c)),
            _ => None,
        };
        if let Some(i) = info {
            ui.label(RichText::new(i).color(pal.muted).size(12.5));
        }
        let gpu = overlay::source_gpu();
        if !gpu.is_empty() {
            ui.label(RichText::new(tr!("GPU : {s}", s = gpu)).color(pal.muted).size(12.5));
        }
    }

    /// Enregistre les réglages modifiés ; l'overlay les recharge à chaud.
    pub fn flush(&mut self) {
        if std::mem::take(&mut self.sale) {
            if let Err(e) = crate::stockage::sauver("hud", &self.r) {
                avis::erreur(e);
            }
            overlay::commander(overlay::RELIRE);
        }
    }
}

impl Module {
    /// Arrête l'overlay et ferme la session ETW (appelé aussi à la sortie, qui ne passe pas
    /// par `Drop` : `process::exit`).
    pub fn arreter(&mut self) {
        if let Some(t) = self.thread.take() {
            overlay::arreter();
            let _ = t.join();
        }
    }
}

impl Drop for Module {
    fn drop(&mut self) {
        self.arreter();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listes_normalisees() {
        assert_eq!(lignes(" Opera.exe \n\n CODE.EXE\n"), ["opera.exe", "code.exe"]);
    }

    /// « Masqué » tient après une scène, un rappel du soir et un redémarrage.
    #[test]
    fn mode_choisi_garde() {
        let mut m = Module::new(true);
        m.choisir(Mode::Masque);
        assert_eq!(m.voulu(), Some(false));
        m.scene(Some(true));
        m.rappel(true);
        assert_eq!(m.voulu(), Some(true));
        m.rappel(false);
        m.scene(None);
        assert_eq!((m.voulu(), m.resume().as_str()), (Some(false), tr!("HUD masqué")));
        let j = serde_json::to_string(&m.r).unwrap();
        assert_eq!(serde_json::from_str::<reglages::Reglages>(&j).unwrap().mode, Mode::Masque);
        // réglages d'avant : automatique
        assert_eq!(serde_json::from_str::<reglages::Reglages>("{}").unwrap().mode, Mode::Auto);
        // ligne de commande : pour la session, jamais enregistrée
        m.choisir(Mode::Auto);
        m.commande(false);
        assert_eq!((m.voulu(), m.r.mode), (Some(false), Mode::Auto));
        m.choisir(Mode::Auto);
        assert_eq!(m.voulu(), None);
    }

    #[test]
    fn module_de_test_sans_thread() {
        let mut m = Module::new(true);
        assert!(m.thread.is_none());
        assert_eq!(m.basculer(), tr!("HUD affiché"));
        assert_eq!(m.resume(), tr!("HUD automatique"));
        m.r.taille = 22;
        m.sale = true;
        m.flush();
        assert_eq!(crate::stockage::charger::<reglages::Reglages>("hud").taille, 22);
    }
}
