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

use reglages::Coin;

const TAILLES: [i32; 3] = [13, 16, 22];

pub struct Module {
    pub r: reglages::Reglages,
    sale: bool,
    /// Texte des listes éditables (une entrée par ligne), gardé tel que tapé.
    txt_exclus: String,
    txt_jeux: String,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// Une entrée par ligne, en minuscules, sans vides.
fn lignes(t: &str) -> Vec<String> {
    t.lines().map(|l| l.trim().to_lowercase()).filter(|l| !l.is_empty()).collect()
}

impl Module {
    /// Hors mode test, lance l'overlay (jamais en test : aucune fenêtre, aucun ETW).
    pub fn new(test: bool) -> Self {
        let r: reglages::Reglages = crate::stockage::charger("hud");
        Module { txt_exclus: r.exclus.join("\n"), txt_jeux: r.jeux.join("\n"), r, sale: false, thread: if test { None } else { overlay::demarrer() } }
    }

    /// Comme l'ancien Ctrl+Maj+H. Renvoie le texte du toast.
    pub fn basculer(&mut self) -> String {
        let etait = overlay::visible();
        overlay::basculer();
        if etait { tr!("HUD masqué") } else { tr!("HUD affiché") }.to_string()
    }

    /// Force l'affichage (scène Jeu) ou rend la main à l'automatique (`None`).
    pub fn forcer(&mut self, v: Option<bool>) {
        overlay::forcer(v);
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
        let base = match overlay::mode() {
            2 => return tr!("HUD masqué").to_string(),
            1 => tr!("HUD affiché"),
            _ => tr!("HUD automatique"),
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
        let mut mode = overlay::mode() as usize;
        let avant = mode;
        socle::ui::segmented(ui, pal, &mut mode, &[(None, tr!("Automatique")), (None, tr!("Affiché")), (None, tr!("Masqué"))]);
        if mode != avant {
            self.forcer(match mode { 1 => Some(true), 2 => Some(false), _ => None });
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
            (&mut e.images, tr!("Images par seconde")),
            (&mut e.temps_image, tr!("Temps d'image et 1 % bas")),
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
        s |= ui.checkbox(&mut r.plein_ecran, tr!("Plein écran fenêtré")).on_hover_text(tr!("Aussi sur tout exe en plein écran fenêtré")).changed();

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
            etw::Etat::Refuse => Some(tr!("Images par seconde : droits insuffisants").to_string()),
            etw::Etat::Erreur(c) => Some(tr!("Images par seconde indisponibles (ETW, erreur {c}).", c = c)),
            _ => None,
        };
        if let Some(i) = info {
            ui.label(RichText::new(i).color(pal.muted).size(12.5));
        }
        let gpu = overlay::source_gpu();
        if !gpu.is_empty() {
            ui.label(RichText::new(tr!("Source GPU : {s}", s = gpu)).color(pal.muted).size(12.5));
        }
    }

    /// Enregistre les réglages modifiés ; l'overlay les recharge à chaud.
    pub fn flush(&mut self) {
        if std::mem::take(&mut self.sale)
            && let Err(e) = crate::stockage::sauver("hud", &self.r)
        {
            avis::erreur(e);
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
