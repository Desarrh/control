//! Réglages, analyse des commandes et moteur de profils. Aucun appel système : tout passe
//! par le trait `Audio`, ce qui permet de tout tester avec `Faux`.

use crate::son::audio::{Audio, Session, Sortie};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Regle {
    pub app: String,
    pub volume: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profil {
    pub nom: String,
    /// exe qui déclenche le profil quand il passe au premier plan (ex. `valorant`)
    pub declencheur: String,
    pub regles: Vec<Regle>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reglages {
    /// volume mémorisé de chaque app (0..100)
    pub volumes: BTreeMap<String, u8>,
    pub profils: Vec<Profil>,
    pub raccourci: String,
    pub demarrage_windows: bool,
    /// None = suivre Windows
    pub sombre: Option<bool>,
    /// bascule automatique : sortie prioritaire (ex. casque) et sortie de repli (noms)
    pub prioritaire: String,
    pub repli: String,
    /// sortie choisie pour quelques apps : clé de l'app → nom de la sortie
    pub sorties_apps: BTreeMap<String, String>,
    /// apps envoyées ailleurs par une scène, à rendre dès qu'elles rejouent (Windows garde le choix
    /// par exe, même après la fermeture de l'app, de Control ou du PC)
    #[serde(skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub a_rendre: std::collections::BTreeSet<String>,
}

impl Default for Reglages {
    fn default() -> Self {
        Reglages {
            volumes: BTreeMap::new(),
            profils: vec![],
            raccourci: "Ctrl+Alt+S".into(),
            demarrage_windows: true,
            sombre: None,
            prioritaire: String::new(),
            repli: String::new(),
            sorties_apps: BTreeMap::new(),
            a_rendre: Default::default(),
        }
    }
}

/// `%APPDATA%\Centre\son.json` ; `CENTRE_DIR` pour les tests et essais.
pub fn chemin() -> PathBuf {
    crate::stockage::chemin("son")
}

pub fn pct(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 100.0).round() as u8
}

/// `50` → 0,5 ; `+5` / `-5` relatifs à `actuel`. Borné à 0..1.
pub fn parse_volume(s: &str, actuel: f32) -> Option<f32> {
    let s = s.trim().trim_end_matches('%');
    let rel = s.starts_with('+') || s.starts_with('-');
    let n: f32 = s.parse().ok()?;
    if !n.is_finite() {
        return None;
    }
    let v = if rel { actuel + n / 100.0 } else { n / 100.0 };
    Some(v.clamp(0.0, 1.0))
}

pub fn plier(s: &str) -> String {
    socle::fuzzy::fold(s)
}

/// App désignée par l'utilisateur : clé exacte, puis début, puis contenu (clé ou nom affiché).
/// Un chemin complet désigne l'app de cet exe (`--volume premier-plan`).
pub fn trouver_app<'a>(sessions: &'a [Session], q: &str) -> Option<&'a Session> {
    if q.contains('\\') {
        return trouver_exe(sessions, q);
    }
    let q = plier(q.trim().trim_end_matches(".exe"));
    if q.is_empty() {
        return None;
    }
    sessions
        .iter()
        .find(|s| plier(&s.app) == q)
        .or_else(|| sessions.iter().find(|s| plier(&s.app).starts_with(&q) || plier(&s.nom).starts_with(&q)))
        .or_else(|| sessions.iter().find(|s| plier(&s.app).contains(&q) || plier(&s.nom).contains(&q)))
}

/// App au premier plan, par le chemin de son exe : même exe, sinon une app lancée depuis le même
/// dossier (Steam : la fenêtre et le son n'ont pas le même exe), celle qui joue d'abord.
pub fn trouver_exe<'a>(sessions: &'a [Session], exe: &str) -> Option<&'a Session> {
    let app = crate::son::audio::cle(exe);
    if let Some(s) = sessions.iter().find(|s| s.app == app) {
        return Some(s);
    }
    let dossier = exe.to_lowercase().rsplit_once('\\')?.0.to_string() + "\\";
    // `C:\`, `C:\Windows\` : trop large pour dire quelque chose de l'appli
    if dossier.matches('\\').count() < 3 || dossier.contains(":\\windows\\") {
        return None;
    }
    sessions.iter().filter(|s| s.exe.as_ref().is_some_and(|e| e.to_lowercase().starts_with(&dossier))).max_by_key(|s| s.active)
}

/// Ce qu'un raccourci fait au volume d'une app.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Geste {
    Pas(f32),
    Muet,
}

/// `suivante` : la sortie après celle par défaut (en boucle) ; sinon recherche par nom.
pub fn choisir_sortie<'a>(sorties: &'a [Sortie], q: &str) -> Option<&'a Sortie> {
    let q = plier(q.trim());
    if q == "suivante" || q == "next" {
        if sorties.len() < 2 {
            return None;
        }
        let i = sorties.iter().position(|s| s.defaut).map_or(0, |i| (i + 1) % sorties.len());
        return sorties.get(i);
    }
    // le nom entier, puis un morceau, puis le même appareil sur une autre prise (« Casque (2- USB) »)
    let court = |s: &str| plier(nom_court(s));
    sorties.iter().find(|s| plier(&s.nom) == q).or_else(|| sorties.iter().find(|s| plier(&s.nom).contains(&q))).or_else(|| sorties.iter().find(|s| q.contains(" (") && court(&s.nom) == court(&q)))
}

/// Nom court d'une sortie : « Casque (USB Audio) » → « Casque ».
pub fn nom_court(nom: &str) -> &str {
    nom.split(" (").next().unwrap_or(nom).trim()
}

/// Nom à montrer : court s'il suffit à désigner la sortie, entier si une autre a le même.
pub fn nom_montre<'a>(sorties: &[Sortie], nom: &'a str) -> &'a str {
    let c = nom_court(nom);
    if sorties.iter().filter(|s| nom_court(&s.nom) == c).count() > 1 { nom } else { c }
}

/// Volume général choisi par l'utilisateur : le monter rétablit le son, le baisser non (comme pour une
/// app). Renvoie l'état obtenu.
pub fn regler_general(audio: &dyn Audio, v: f32) -> Result<(f32, bool), String> {
    let (avant, muet) = audio.general()?;
    let v = v.clamp(0.0, 1.0);
    audio.set_general(v)?;
    if muet && v > avant {
        audio.set_general_muet(false)?;
    }
    Ok((v, muet && v <= avant))
}

/// Règles d'un profil en texte : `discord 80, valorant 60`.
pub fn regles_texte(r: &[Regle]) -> String {
    r.iter().map(|r| format!("{} {}", r.app, r.volume)).collect::<Vec<_>>().join(", ")
}

pub fn parse_regles(s: &str) -> Result<Vec<Regle>, String> {
    s.split([',', ';'])
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(|x| {
            let (app, v) = x.rsplit_once([' ', '=', ':']).ok_or_else(|| format!("« {x} » : il faut « app volume »"))?;
            let v: u8 = v.trim().trim_end_matches('%').parse().map_err(|_| format!("« {x} » : volume invalide"))?;
            let app = crate::son::audio::cle(app.trim());
            if app.is_empty() || v > 100 {
                return Err(format!("« {x} » : volume de 0 à 100"));
            }
            Ok(Regle { app, volume: v })
        })
        .collect()
}


/// Ce qui rend une session « déjà vue » : l'app, et chaque sortie où elle joue (Windows donne à
/// chacune son propre volume).
fn cles(s: &Session) -> impl Iterator<Item = String> + '_ {
    std::iter::once(s.app.clone()).chain(s.sur.iter().map(|d| format!("{}|{d}", s.app)))
}

/// Envoie une app vers la sortie de ce nom (None : celle par défaut). Sortie débranchée : rien ne
/// change, elle sera reprise à son retour.
pub fn envoyer(audio: &dyn Audio, sorties: &[Sortie], s: &Session, nom: Option<&str>) -> Result<(), String> {
    let id = match nom {
        None => None,
        Some(n) => match choisir_sortie(sorties, n) {
            Some(o) => Some(o.id.as_str()),
            None => return Ok(()),
        },
    };
    if s.sortie.as_deref() == id { Ok(()) } else { audio.set_sortie_app(&s.app, id) }
}

// ---------------------------------------------------------------------------------------------

/// Profil appliqué automatiquement, avec les volumes à rétablir.
#[derive(Clone, Debug, PartialEq)]
pub struct Actif {
    pub nom: String,
    pub pid: u32,
    /// volume d'avant de chaque app touchée (None : pas de session à ce moment-là)
    pub avant: Vec<(String, Option<f32>)>,
}

#[derive(Default)]
pub struct Moteur {
    pub reglages: Reglages,
    pub actif: Option<Actif>,
    /// le réglage a changé et doit être enregistré
    pub sale: bool,
    /// apps envoyées par la scène active vers une autre sortie
    pub routees: Vec<String>,
}

impl Moteur {
    pub fn new(reglages: Reglages) -> Self {
        Moteur { reglages, ..Default::default() }
    }

    fn sous_profil(&self, app: &str) -> Option<u8> {
        let a = self.actif.as_ref()?;
        let p = self.reglages.profils.iter().find(|p| p.nom == a.nom)?;
        p.regles.iter().find(|r| r.app == app).map(|r| r.volume)
    }

    /// Volume choisi par l'utilisateur (curseur, molette, CLI) : appliqué et mémorisé.
    pub fn regler(&mut self, audio: &dyn Audio, app: &str, v: f32) -> Result<(), String> {
        audio.set_volume(app, v)?;
        if self.sous_profil(app).is_none() {
            self.memoriser(app, v);
        }
        Ok(())
    }

    fn memoriser(&mut self, app: &str, v: f32) {
        let p = pct(v);
        if self.reglages.volumes.get(app) != Some(&p) {
            self.reglages.volumes.insert(app.to_string(), p);
            self.sale = true;
        }
    }

    /// Nouvelles sessions : volume du profil actif, sinon volume mémorisé.
    /// Les apps déjà connues dont le volume a changé ailleurs (mixeur Windows) sont re-mémorisées.
    pub fn synchroniser(&mut self, audio: &dyn Audio, sessions: &[Session], vues: &mut Vec<String>) {
        for s in sessions {
            let nouvelle = cles(s).any(|c| !vues.contains(&c));
            if let Some(v) = self.sous_profil(&s.app) {
                // ouverte pendant le jeu : son volume à elle est noté avant que le profil n'y touche
                if nouvelle && !self.reglages.volumes.contains_key(&s.app) && self.actif.as_ref().is_some_and(|a| !a.avant.iter().any(|(x, v)| *x == s.app && v.is_some())) {
                    self.reglages.volumes.insert(s.app.clone(), pct(s.volume));
                    self.sale = true;
                }
                if let Some(a) = self.actif.as_mut()
                    && !a.avant.iter().any(|(x, _)| *x == s.app) {
                        a.avant.push((s.app.clone(), None));
                    }
                if nouvelle && pct(s.volume) != v {
                    let _ = audio.set_volume(&s.app, v as f32 / 100.0);
                }
            } else if s.ailleurs && !self.reglages.sorties_apps.contains_key(&s.app) && !self.routees.contains(&s.app) {
                // l'app a choisi sa sortie elle-même : son volume là-bas n'est pas le nôtre
            } else if nouvelle {
                match self.reglages.volumes.get(&s.app) {
                    Some(&m) if m != pct(s.volume) => {
                        let _ = audio.set_volume(&s.app, m as f32 / 100.0);
                    }
                    Some(_) => {}
                    None => self.memoriser(&s.app, s.volume),
                }
            } else {
                self.memoriser(&s.app, s.volume);
            }
        }
        *vues = sessions.iter().flat_map(cles).collect();
    }

    pub fn profil_de(&self, app: &str) -> Option<&Profil> {
        self.reglages.profils.iter().find(|p| !p.declencheur.is_empty() && crate::son::audio::cle(&p.declencheur) == app).filter(|_| self.actif.is_none())
    }

    /// App au premier plan : déclenche un profil si son exe correspond. Renvoie le nom du profil.
    pub fn premier_plan(&mut self, audio: &dyn Audio, app: &str, pid: u32) -> Option<String> {
        let p = self.profil_de(app)?.clone();
        self.appliquer(audio, &p, pid);
        Some(p.nom)
    }

    /// Applique un profil ; `pid` = processus dont la fin rétablit les volumes (0 : jamais).
    pub fn appliquer(&mut self, audio: &dyn Audio, p: &Profil, pid: u32) {
        let sessions = audio.sessions().unwrap_or_default();
        let mut avant = vec![];
        for r in &p.regles {
            let s = sessions.iter().find(|s| s.app == r.app);
            avant.push((r.app.clone(), s.map(|s| s.volume)));
            if s.is_some() {
                let _ = audio.set_volume(&r.app, r.volume as f32 / 100.0);
            }
        }
        if pid != 0 {
            self.actif = Some(Actif { nom: p.nom.clone(), pid, avant });
        }
    }

    /// Le déclencheur s'est fermé : volumes d'avant (ou mémorisés).
    pub fn fin(&mut self, audio: &dyn Audio, pid: u32) -> Option<String> {
        if self.actif.as_ref().map(|a| a.pid) != Some(pid) {
            return None;
        }
        let a = self.actif.take()?;
        let sessions = audio.sessions().unwrap_or_default();
        for (app, v) in &a.avant {
            if !sessions.iter().any(|s| s.app == *app) {
                continue;
            }
            // (volume d'avant inconnu : on n'en invente pas un)
            if let Some(v) = v.or_else(|| self.reglages.volumes.get(app).map(|&m| m as f32 / 100.0)) {
                let _ = audio.set_volume(app, v);
            }
        }
        Some(a.nom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::son::audio::Faux;

    fn vol(f: &Faux, app: &str) -> u8 {
        pct(f.sessions().unwrap().iter().find(|s| s.app == app).unwrap().volume)
    }

    #[test]
    fn volumes_relatifs_et_bornes() {
        assert_eq!(parse_volume("50", 0.2), Some(0.5));
        assert_eq!(parse_volume("+5", 0.5).map(pct), Some(55));
        assert_eq!(parse_volume("-5", 0.02), Some(0.0));
        assert_eq!(parse_volume("150", 0.0), Some(1.0));
        assert_eq!(parse_volume("80%", 0.0), Some(0.8));
        assert_eq!(parse_volume("abc", 0.0), None);
        assert_eq!(parse_volume("NaN", 0.0), None);
    }

    #[test]
    fn recherche_app_et_sortie() {
        let f = Faux::demo();
        let s = f.sessions().unwrap();
        assert_eq!(trouver_app(&s, "Discord.exe").unwrap().app, "discord");
        assert_eq!(trouver_app(&s, "star").unwrap().app, "valorant");
        assert_eq!(trouver_app(&s, "browser").unwrap().app, "opera");
        assert!(trouver_app(&s, "spotify").is_none());
        let o = f.sorties().unwrap();
        assert_eq!(choisir_sortie(&o, "suivante").unwrap().id, "enceintes");
        assert_eq!(choisir_sortie(&o, "headset").unwrap().id, "casque");
        assert_eq!(choisir_sortie(&o, "realtek").unwrap().id, "enceintes");
        assert_eq!(nom_court("Casque (USB Audio)"), "Casque");
    }

    #[test]
    fn app_de_la_fenetre_au_premier_plan() {
        let s = |app: &str, exe: &str, active| Session { app: app.into(), nom: app.into(), exe: Some(exe.into()), volume: 1.0, active, ..Default::default() };
        let v = [s("chrome", r"C:\Program Files\Google\Chrome\chrome.exe", true), s("steamwebhelper", r"C:\Program Files (x86)\Steam\bin\cef\steamwebhelper.exe", false), s("jeu", r"C:\Program Files (x86)\Steam\steamapps\jeu\jeu.exe", true)];
        let t = |exe: &str| trouver_exe(&v, exe).map(|s| s.app.as_str());
        assert_eq!(t(r"C:\Program Files\Google\Chrome\Chrome.exe"), Some("chrome"));
        assert_eq!(t(r"C:\Program Files (x86)\Steam\steam.exe"), Some("jeu"), "celle qui joue d'abord");
        assert_eq!(t(r"C:\Windows\explorer.exe"), None);
        assert_eq!(t(r"C:\truc.exe"), None);
        assert_eq!(trouver_app(&v, r"C:\x\y\CHROME.exe").map(|s| s.app.as_str()), Some("chrome"));
    }

    #[test]
    fn regles_et_raccourci() {
        let r = parse_regles("Discord 80, valorant.exe=60").unwrap();
        assert_eq!(r, vec![Regle { app: "discord".into(), volume: 80 }, Regle { app: "valorant".into(), volume: 60 }]);
        assert_eq!(regles_texte(&r), "discord 80, valorant 60");
        assert!(parse_regles("discord 180").is_err());
        assert!(parse_regles("discord").is_err());
    }

    #[test]
    fn profil_applique_puis_retabli() {
        let f = Faux::demo();
        let mut m = Moteur::new(Reglages::default());
        m.reglages.profils.push(Profil { nom: "Valorant".into(), declencheur: "valorant".into(), regles: parse_regles("discord 80, valorant 60, spotify 30").unwrap() });
        assert_eq!(m.premier_plan(&f, "opera", 1), None);
        assert_eq!(m.premier_plan(&f, "valorant", 42).as_deref(), Some("Valorant"));
        assert_eq!((vol(&f, "discord"), vol(&f, "valorant")), (80, 60));
        // réglé à la main pendant le profil : pas mémorisé
        m.regler(&f, "discord", 0.7).unwrap();
        assert!(!m.reglages.volumes.contains_key("discord"));
        assert_eq!(m.fin(&f, 7), None);
        assert_eq!(m.fin(&f, 42).as_deref(), Some("Valorant"));
        assert_eq!((vol(&f, "discord"), vol(&f, "valorant")), (100, 90));
        assert!(m.actif.is_none());
    }

    /// Appli ouverte pendant le jeu, à 35 % chez l'utilisateur : elle y revient, pas à 100 %.
    #[test]
    fn appli_ouverte_pendant_un_jeu() {
        let f = Faux::demo();
        let chat = f.0.lock().unwrap().sessions.remove(0);
        let mut m = Moteur::new(Reglages::default());
        m.reglages.profils.push(Profil { nom: "Valorant".into(), declencheur: "valorant".into(), regles: parse_regles("discord 20").unwrap() });
        let mut vues = vec![];
        m.synchroniser(&f, &f.sessions().unwrap(), &mut vues);
        m.premier_plan(&f, "valorant", 42);
        f.0.lock().unwrap().sessions.push(Session { volume: 0.35, ..chat });
        m.synchroniser(&f, &f.sessions().unwrap(), &mut vues);
        assert_eq!(vol(&f, "discord"), 20);
        m.fin(&f, 42);
        assert_eq!(vol(&f, "discord"), 35);
    }

    /// Deux sorties au même nom court.
    #[test]
    fn sorties_au_meme_nom_court() {
        let s = |id: &str, nom: &str| Sortie { id: id.into(), nom: nom.into(), defaut: false };
        let v = [s("1", "Haut-parleurs (Alpha)"), s("2", "Haut-parleurs (Beta)"), s("3", "Casque (USB Audio)")];
        let montres: Vec<&str> = v.iter().map(|x| nom_montre(&v, &x.nom)).collect();
        assert_eq!(montres, ["Haut-parleurs (Alpha)", "Haut-parleurs (Beta)", "Casque"]);
        assert_eq!(choisir_sortie(&v, "Haut-parleurs (Beta)").unwrap().id, "2");
        // le même casque sur une autre prise ; un nom court d'une ancienne version
        assert_eq!(choisir_sortie(&v, "Casque (2- USB Audio)").unwrap().id, "3");
        assert_eq!(choisir_sortie(&v, "Casque").unwrap().id, "3");
        assert!(choisir_sortie(&v, "Télé (HDMI)").is_none());
    }

    /// Volume général coupé : le baisser ne rend pas le son, le monter si.
    #[test]
    fn baisser_ne_retablit_pas_le_son() {
        let f = Faux::demo();
        f.set_general_muet(true).unwrap();
        assert_eq!(regler_general(&f, 0.40), Ok((0.40, true)));
        assert!(f.general().unwrap().1);
        assert_eq!(regler_general(&f, 0.44), Ok((0.44, false)));
        assert!(!f.general().unwrap().1);
    }

    #[test]
    fn memoire_appliquee_aux_nouvelles_sessions() {
        let f = Faux::demo();
        let mut m = Moteur::new(Reglages::default());
        m.reglages.volumes.insert("opera".into(), 25);
        let mut vues = vec![];
        m.synchroniser(&f, &f.sessions().unwrap(), &mut vues);
        assert_eq!(vol(&f, "opera"), 25);
        assert_eq!(m.reglages.volumes.get("discord"), Some(&100)); // inconnue : mémorisée telle quelle
        assert_eq!(vues.len(), 4);
        // changé ailleurs (mixeur Windows) : suivi
        f.set_volume("discord", 0.4).unwrap();
        m.synchroniser(&f, &f.sessions().unwrap(), &mut vues);
        assert_eq!(m.reglages.volumes.get("discord"), Some(&40));
        assert!(m.sale);
    }

    #[test]
    fn volume_garde_sur_une_autre_sortie() {
        let f = Faux::demo();
        let mut m = Moteur::new(Reglages::default());
        m.reglages.volumes.insert("opera".into(), 25);
        let mut vues = vec![];
        m.synchroniser(&f, &f.sessions().unwrap(), &mut vues);
        // envoyée sur une autre sortie, l'app y ouvre une session à 100 % : le volume choisi revient
        let i = f.0.lock().unwrap().sessions.iter().position(|s| s.app == "opera").unwrap();
        {
            let mut e = f.0.lock().unwrap();
            (e.sessions[i].volume, e.sessions[i].sur) = (1.0, vec!["enceintes".into()]);
        }
        m.synchroniser(&f, &f.sessions().unwrap(), &mut vues);
        assert_eq!((vol(&f, "opera"), m.reglages.volumes["opera"]), (25, 25));
    }

    /// Au lancement, une app qui joue d'elle-même ailleurs garde son volume et le nôtre reste noté.
    #[test]
    fn app_sur_une_autre_sortie_intouchee() {
        let f = Faux::demo();
        f.0.lock().unwrap().sessions[0].ailleurs = true; // discord, 100 %
        let mut m = Moteur::new(Reglages::default());
        m.reglages.volumes.insert("discord".into(), 30);
        let mut vues = vec![];
        for _ in 0..2 {
            m.synchroniser(&f, &f.sessions().unwrap(), &mut vues);
        }
        assert_eq!((vol(&f, "discord"), m.reglages.volumes["discord"]), (100, 30));
        m.reglages.sorties_apps.insert("discord".into(), "Speakers".into());
        vues.clear();
        m.synchroniser(&f, &f.sessions().unwrap(), &mut vues);
        assert_eq!(vol(&f, "discord"), 30, "envoyée par l'utilisateur : son volume la suit");
    }

    #[test]
    fn nouvelle_session_pendant_un_profil() {
        let f = Faux::demo();
        let mut m = Moteur::new(Reglages::default());
        m.reglages.profils.push(Profil { nom: "Jeu".into(), declencheur: "valorant".into(), regles: parse_regles("opera 10").unwrap() });
        let mut vues = vec!["discord".into(), "valorant".into(), "systeme".into()];
        f.0.lock().unwrap().sessions.retain(|s| s.app != "opera");
        m.premier_plan(&f, "valorant", 5);
        // Opera ouvre une session après le début du jeu : volume du profil
        f.0.lock().unwrap().sessions.push(Session { app: "opera".into(), nom: "Opera".into(), volume: 0.7, active: true, ..Default::default() });
        m.synchroniser(&f, &f.sessions().unwrap(), &mut vues);
        assert_eq!(vol(&f, "opera"), 10);
        m.reglages.volumes.insert("opera".into(), 55);
        m.fin(&f, 5);
        assert_eq!(vol(&f, "opera"), 55);
    }
}
