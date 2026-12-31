//! Réglages du HUD : `stockage::chemin("hud")`.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub enum Coin {
    HautGauche,
    HautDroite,
    BasGauche,
    BasDroite,
}

/// Quand montrer le HUD.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
pub enum Mode {
    /// en jeu
    #[default]
    Auto,
    Affiche,
    Masque,
}

impl Mode {
    pub const TOUS: [Mode; 3] = [Mode::Auto, Mode::Affiche, Mode::Masque];
    /// affichage imposé (None : automatique)
    pub fn impose(self) -> Option<bool> {
        match self {
            Mode::Auto => None,
            Mode::Affiche => Some(true),
            Mode::Masque => Some(false),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Elements {
    pub images: bool,
    pub temps_image: bool,
    pub gpu: bool,
    pub cpu: bool,
    pub ram: bool,
    pub heure: bool,
    pub ping: bool,
}

impl Default for Elements {
    fn default() -> Self {
        Elements { images: true, temps_image: true, gpu: true, cpu: true, ram: true, heure: true, ping: true }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Reglages {
    /// masqué à l'installation ; un fichier d'avant sans ce champ reste automatique
    #[serde(default)]
    pub mode: Mode,
    pub coin: Coin,
    /// Hauteur de police en pixels.
    pub taille: i32,
    /// 0,2 à 1.
    pub opacite: f32,
    pub elements: Elements,
    /// Hôte du ping ICMP.
    pub hote_ping: String,
    /// Afficher aussi sur tout exe plein écran (borderless), pas seulement les jeux d'Ultimate.
    pub plein_ecran: bool,
    /// Noms d'exe (minuscules) sur lesquels ne jamais s'afficher automatiquement.
    pub exclus: Vec<String>,
    /// Noms d'exe ajoutés à la main comme jeux.
    pub jeux: Vec<String>,
}

impl Default for Reglages {
    fn default() -> Self {
        let exclus = [
            "explorer.exe", "opera.exe", "chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "vlc.exe", "mpv.exe",
            "lecteur-universel.exe", "explorateur.exe", "vigie.exe", "ultimate.exe", "lanceur.exe",
            "files.exe", "viewer.exe", "lookout.exe", "launcher.exe",
            "code.exe", "claude.exe", "devenv.exe", "obs64.exe", "applicationframehost.exe", "searchhost.exe",
            "startmenuexperiencehost.exe", "lockapp.exe", "shellexperiencehost.exe",
        ];
        Reglages {
            mode: Mode::Masque,
            coin: Coin::HautGauche,
            taille: 16,
            opacite: 0.85,
            elements: Elements::default(),
            hote_ping: "1.1.1.1".into(),
            plein_ecran: true,
            exclus: exclus.iter().map(|s| s.to_string()).collect(),
            jeux: Vec::new(),
        }
    }
}
