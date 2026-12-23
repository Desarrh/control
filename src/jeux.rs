//! Fiche par jeu : un seul endroit pour tout ce qui change quand un jeu passe au premier plan
//! (écran, volumes, résolution, alimentation, HUD). Les fiches sont la source : on en déduit
//! les profils de l'écran et du son et les listes du HUD, que ces modules gardent tels quels.

use crate::ecran::model::{Action, Profil as ProfilEcran};
use crate::son::model::{Profil as ProfilSon, parse_regles};
use serde::{Deserialize, Serialize};
use socle::icons::{self, Icon, Look};
use socle::theme::Palette as Colors;
use socle::tr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Hud {
    /// règle du HUD (jeux d'Ultimate, plein écran)
    #[default]
    Auto,
    Toujours,
    Jamais,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fiche {
    /// nom de l'exe, sans « .exe », en minuscules
    pub exe: String,
    pub ecran: Action,
    /// l'écran ne change que si la fenêtre est en plein écran
    pub plein_ecran: bool,
    /// volumes, « discord 80, valorant 60 »
    pub son: String,
    /// mode d'affichage (`2560x1440@144`), vide = ne rien changer
    pub affichage: String,
    /// plan d'alimentation (nom), vide = ne rien changer
    pub energie: String,
    pub hud: Hud,
    /// LED au premier plan : `off`, `#RRGGBB`, `mode:<nom>` ; vide = ne rien changer
    pub led: String,
    /// HDR pendant le jeu (None : ne rien changer)
    pub hdr: Option<bool>,
    /// sortie audio pendant le jeu (nom), vide = ne rien changer
    pub sortie: String,
}

impl Fiche {
    /// Un jeu, pas une appli où le HUD ne doit jamais se montrer.
    pub fn jeu(&self) -> bool {
        self.hud != Hud::Jamais
    }

    fn change_le_pc(&self) -> bool {
        !self.affichage.is_empty() || !self.energie.is_empty() || self.hdr.is_some() || !self.sortie.is_empty()
    }
}

impl Default for Fiche {
    fn default() -> Self {
        Fiche { exe: String::new(), ecran: Action::Garder, plein_ecran: false, son: String::new(), affichage: String::new(), energie: String::new(), hud: Hud::Auto, led: String::new(), hdr: None, sortie: String::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Reglages {
    pub fiches: Vec<Fiche>,
    /// profils de Pénombre, Mixeur et HUD déjà repris
    pub importe: bool,
}

/// Ce que les autres modules reçoivent.
#[derive(Debug, Default, PartialEq)]
pub struct Derive {
    pub ecran: Vec<ProfilEcran>,
    pub son: Vec<ProfilSon>,
    pub hud_jeux: Vec<String>,
    pub hud_exclus: Vec<String>,
}

/// Un jeu dont la fiche change le PC jusqu'à sa fermeture.
#[derive(Debug, Clone, PartialEq)]
pub struct EnCours {
    pub pid: u32,
    /// sa fiche au moment du lancement
    pub fiche: Fiche,
}

pub struct Module {
    pub r: Reglages,
    pub en_cours: Vec<EnCours>,
    sale: bool,
    /// dernière app au premier plan (pour « ajouter ce jeu »)
    pub dernier: String,
}

pub fn cle(exe: &str) -> String {
    crate::tray::cle(exe)
}

impl Module {
    pub fn new() -> Self {
        Module { r: crate::stockage::charger("jeux"), en_cours: vec![], sale: false, dernier: String::new() }
    }

    /// Reprise unique des profils de Pénombre, Mixeur et HUD.
    pub fn importer(&mut self, ecran: &[ProfilEcran], son: &[ProfilSon], hud_jeux: &[String], hud_exclus: &[String]) {
        if self.r.importe {
            return;
        }
        self.r.importe = true;
        self.sale = true;
        fn fiche<'a>(v: &'a mut Vec<Fiche>, exe: &str) -> &'a mut Fiche {
            let k = cle(exe);
            let i = v.iter().position(|f| f.exe == k).unwrap_or_else(|| {
                v.push(Fiche { exe: k, ..Default::default() });
                v.len() - 1
            });
            &mut v[i]
        }
        let v = &mut self.r.fiches;
        for p in ecran {
            let f = fiche(v, &p.exe);
            f.ecran = p.action.clone();
            f.plein_ecran = p.plein_ecran;
        }
        for p in son.iter().filter(|p| !p.declencheur.is_empty()) {
            fiche(v, &p.declencheur).son = crate::son::model::regles_texte(&p.regles);
        }
        for j in hud_jeux {
            fiche(v, j).hud = Hud::Toujours;
        }
        // les exclusions par défaut du HUD (navigateurs, nos apps) restent dans le HUD : on ne
        // reprend que celles que l'utilisateur a ajoutées
        let defaut = crate::hud::reglages::Reglages::default().exclus;
        for j in hud_exclus.iter().filter(|j| !defaut.contains(j)) {
            fiche(v, j).hud = Hud::Jamais;
        }
    }

    pub fn deriver(&self) -> Derive {
        let mut d = Derive::default();
        for f in self.r.fiches.iter().filter(|f| !f.exe.is_empty()) {
            if f.ecran != Action::Garder {
                d.ecran.push(ProfilEcran { exe: f.exe.clone(), action: f.ecran.clone(), plein_ecran: f.plein_ecran });
            }
            if let Ok(regles) = parse_regles(&f.son)
                && !regles.is_empty() {
                    d.son.push(ProfilSon { nom: f.exe.clone(), declencheur: f.exe.clone(), regles });
                }
            match f.hud {
                Hud::Auto => {}
                Hud::Toujours => d.hud_jeux.push(format!("{}.exe", f.exe)),
                Hud::Jamais => d.hud_exclus.push(format!("{}.exe", f.exe)),
            }
        }
        d
    }

    /// Un exe passe au premier plan : la fiche à appliquer (affichage, alimentation, HDR, sortie), si
    /// elle en demande et si ce jeu n'est pas déjà en cours.
    pub fn premier_plan(&mut self, pid: u32, exe: &str) -> Option<Fiche> {
        let k = cle(exe);
        if !matches!(k.as_str(), "centre" | "control" | "explorer" | "shellexperiencehost" | "searchhost" | "startmenuexperiencehost") {
            self.dernier = k.clone();
        }
        if self.en_cours.iter().any(|e| e.pid == pid) {
            return None;
        }
        let f = self.r.fiches.iter().find(|f| f.exe == k && f.change_le_pc())?.clone();
        self.en_cours.push(EnCours { pid, fiche: f.clone() });
        Some(f)
    }

    /// Fiche d'un exe, s'il en a une.
    pub fn fiche(&self, exe: &str) -> Option<&Fiche> {
        let k = cle(exe);
        self.r.fiches.iter().find(|f| f.exe == k)
    }

    /// LED de la fiche d'un exe (au premier plan).
    pub fn led(&self, exe: &str) -> Option<crate::led::Effet> {
        let k = cle(exe);
        self.r.fiches.iter().find(|f| f.exe == k).and_then(|f| crate::led::Effet::lire(&f.led).ok().flatten())
    }

    /// Fin d'un processus : ce qu'il faut rétablir, si c'était le jeu en cours.
    pub fn fin(&mut self, pid: u32) -> Option<EnCours> {
        let i = self.en_cours.iter().position(|e| e.pid == pid)?;
        Some(self.en_cours.remove(i))
    }

    /// Ce qu'un jeu encore en cours demande (le dernier lancé d'abord).
    pub fn demande<T>(&self, quoi: impl Fn(&Fiche) -> Option<T>) -> Option<T> {
        self.en_cours.iter().rev().find_map(|e| quoi(&e.fiche))
    }

    pub fn flush(&mut self) {
        if std::mem::take(&mut self.sale)
            && let Err(e) = crate::stockage::sauver("jeux", &self.r) {
                crate::avis::erreur(e);
            }
    }

    /// Édition des fiches. Renvoie vrai si une fiche a changé (il faut redistribuer).
    pub fn ui(&mut self, ui: &mut egui::Ui, pal: &Colors, c: &crate::scenes::Choix, modes: &[String]) -> bool {
        let mut sale = false;
        let mut suppr = None;
        for (i, f) in self.r.fiches.iter_mut().enumerate() {
            let titre = if f.exe.is_empty() { tr!("Nouveau jeu").to_string() } else { f.exe.clone() };
            egui::CollapsingHeader::new(egui::RichText::new(titre).size(13.5)).id_salt(("fiche", i)).show(ui, |ui| {
                egui::Grid::new(("grille-fiche", i)).num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    ui.label(egui::RichText::new(tr!("Exe")).color(pal.muted));
                    ui.horizontal(|ui| {
                        let r = ui.add(egui::TextEdit::singleline(&mut f.exe).desired_width(220.0).hint_text("valorant"));
                        if r.lost_focus() {
                            f.exe = cle(f.exe.trim());
                            sale = true;
                        }
                        if icons::button(ui, Icon::Trash, 22.0, Look::tool(pal), tr!("Supprimer")).clicked() {
                            suppr = Some(i);
                        }
                    });
                    ui.end_row();
                    ui.label(egui::RichText::new(tr!("Écran")).color(pal.muted));
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt(("f-ecran", i)).width(220.0).selected_text(crate::scenes::action_nom(&f.ecran)).show_ui(ui, |ui| {
                            let mut choix = vec![Action::Garder, Action::Couper, Action::Eclairer];
                            choix.extend(c.niveaux.iter().map(|n| Action::Niveau(n.clone())));
                            for x in choix {
                                let n = crate::scenes::action_nom(&x);
                                sale |= ui.selectable_value(&mut f.ecran, x, n).changed();
                            }
                        });
                        sale |= ui.checkbox(&mut f.plein_ecran, tr!("plein écran seul")).changed();
                    });
                    ui.end_row();
                    ui.label(egui::RichText::new(tr!("Volumes")).color(pal.muted));
                    let r = ui.add(egui::TextEdit::singleline(&mut f.son).desired_width(320.0).hint_text("discord 80, valorant 60"));
                    if r.lost_focus() {
                        match parse_regles(&f.son) {
                            Ok(_) => sale = true,
                            Err(e) => crate::avis::erreur(e),
                        }
                    }
                    ui.end_row();
                    sale |= crate::scenes::choix_texte(ui, pal, tr!("Résolution"), egui::IdSalt::new(("f-mode", i)), &mut f.affichage, modes);
                    sale |= crate::scenes::champ_hdr(ui, pal, egui::IdSalt::new(("f-hdr", i)), &mut f.hdr, c);
                    sale |= crate::scenes::champ_sortie(ui, pal, egui::IdSalt::new(("f-sortie", i)), &mut f.sortie, c);
                    sale |= crate::scenes::choix_texte(ui, pal, tr!("Alimentation"), egui::IdSalt::new(("f-plan", i)), &mut f.energie, &c.plans);
                    sale |= crate::scenes::champ_led(ui, pal, &mut f.led);
                    ui.end_row();
                    ui.label(egui::RichText::new(tr!("HUD")).color(pal.muted));
                    let mut h = f.hud as usize;
                    if socle::ui::segmented(ui, pal, &mut h, &[(None, tr!("Automatique")), (None, tr!("Toujours")), (None, tr!("Jamais"))]) {
                        f.hud = [Hud::Auto, Hud::Toujours, Hud::Jamais][h];
                        sale = true;
                    }
                    ui.end_row();
                });
            });
        }
        if let Some(i) = suppr {
            self.r.fiches.remove(i);
            sale = true;
        }
        let dernier = if self.dernier.is_empty() { String::new() } else { format!(" ({})", self.dernier) };
        if ui.button(tr!("+ Dernier jeu{d}", d = dernier)).on_hover_text(tr!("Dernière appli au premier plan")).clicked() {
            let exe = self.dernier.clone();
            self.r.fiches.push(Fiche { exe, ..Default::default() });
            sale = true;
        }
        if sale {
            self.sale = true;
        }
        sale
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::son::model::Regle;

    fn m() -> Module {
        Module { r: Reglages::default(), en_cours: vec![], sale: false, dernier: String::new() }
    }

    #[test]
    fn import_et_derivation() {
        let mut j = m();
        let ecran = vec![ProfilEcran { exe: "video".into(), action: Action::Eclairer, plein_ecran: true }];
        let son = vec![ProfilSon { nom: "Valo".into(), declencheur: "valorant".into(), regles: vec![Regle { app: "discord".into(), volume: 80 }] }];
        j.importer(&ecran, &son, &["cs2.exe".into()], &["explorer.exe".into(), "obs64.exe".into(), "notepad.exe".into()]);
        assert_eq!(j.r.fiches.len(), 4); // video, valorant, cs2, notepad
        let d = j.deriver();
        assert_eq!(d.ecran, ecran);
        assert_eq!(d.son[0].declencheur, "valorant");
        assert_eq!(d.son[0].regles[0].volume, 80);
        assert_eq!(d.hud_jeux, vec!["cs2.exe".to_string()]);
        assert_eq!(d.hud_exclus, vec!["notepad.exe".to_string()]);
        // une seule fois
        j.importer(&ecran, &son, &[], &[]);
        assert_eq!(j.r.fiches.len(), 4);
    }

    #[test]
    fn affichage_et_energie_par_jeu() {
        let mut j = m();
        j.r.fiches.push(Fiche { exe: "valorant".into(), affichage: "1920x1080@240".into(), ..Default::default() });
        assert!(j.premier_plan(10, r"C:\Riot\VALORANT.exe").is_some());
        assert!(j.premier_plan(10, r"C:\Riot\VALORANT.exe").is_none(), "déjà en cours");
        assert!(j.premier_plan(11, r"C:\x\notepad.exe").is_none());
        assert!(j.fin(11).is_none());
        assert_eq!(j.fin(10).map(|e| e.fiche.affichage), Some("1920x1080@240".into()));
    }
}
