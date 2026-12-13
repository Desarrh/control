//! Capture de séquences (feature `capture`, jamais dans l'exe publié) : `CENTRE_SEQUENCE=script.json`
//! en mode test rejoue un petit script d'entrées **egui** (aucune entrée réelle, fenêtre
//! invisible), sur l'horloge d'egui à pas fixe, et écrit chaque image qui change
//! (`NNNN.png`) puis `meta.json` dans le dossier `out` du script.
//!
//! Script : `{"shot": "...", "out": "dossier", "fin": 6000, "pas": 33, "notes": "...", "etapes": [
//!   {"type": "text", "t": 400, "text": "abc", "every": 99},
//!   {"type": "key", "t": 4000, "key": "Enter"},
//!   {"type": "move", "t": 4500, "to": [x, y]},
//!   {"type": "click", "t": 4650, "at": [x, y], "what": "..."},
//!   {"type": "drag", "t": 500, "t2": 1000, "from": [x, y], "to": [x, y], "what": "..."}]}`
//! Temps en ms depuis le début de la séquence, positions en pixels de l'image.

use serde::Deserialize;
use std::path::PathBuf;
use std::time::{Duration, Instant};

static ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Une séquence est en cours de capture (données inventées à la place des messages du mode test).
pub fn active() -> bool {
    ACTIVE.load(std::sync::atomic::Ordering::Relaxed)
}

#[derive(Deserialize)]
struct Script {
    shot: String,
    out: PathBuf,
    fin: u64,
    #[serde(default = "pas_defaut")]
    pas: u64,
    #[serde(default)]
    notes: String,
    etapes: Vec<Etape>,
}

fn pas_defaut() -> u64 {
    33
}
fn every_defaut() -> u64 {
    99
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Etape {
    Text {
        t: u64,
        text: String,
        #[serde(default = "every_defaut")]
        every: u64,
    },
    Key {
        t: u64,
        key: String,
    },
    Move {
        t: u64,
        to: [f32; 2],
    },
    Click {
        t: u64,
        at: [f32; 2],
        #[serde(default)]
        what: String,
    },
    Drag {
        t: u64,
        t2: u64,
        from: [f32; 2],
        to: [f32; 2],
        #[serde(default)]
        what: String,
    },
}

/// Entrée egui élémentaire.
enum Bas {
    Texte(String),
    Touche(egui::Key, bool),
    Bouge([f32; 2]),
    Bouton([f32; 2], bool),
}

pub struct Seq {
    s: Script,
    bas: Vec<(u64, Bas)>,
    i: usize,
    events: Vec<serde_json::Value>,
    horloge: u64,
    debut: Option<u64>,
    prets: u32,
    reel: Instant,
    dernier: Vec<u32>,
    images: Vec<(u64, String)>,
    taille: (u32, u32),
    ecritures: Vec<std::thread::JoinHandle<()>>,
}

impl Seq {
    /// Séquence demandée par `var` ? Seulement en mode test (fenêtre invisible, règle n° 0).
    pub fn charger(var: &str) -> Option<Seq> {
        let f = std::env::var_os(var)?;
        if !socle::testmode::enabled() {
            std::process::exit(2);
        }
        let s: Script = match std::fs::read(&f).map_err(|e| e.to_string()).and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string())) {
            Ok(s) => s,
            Err(e) => {
                let _ = std::fs::write(PathBuf::from(&f).with_extension("erreur.txt"), e);
                std::process::exit(2);
            }
        };
        let _ = std::fs::create_dir_all(&s.out);
        let pas = s.pas.max(1);
        // au pas de l'horloge
        let q = |t: u64| t.div_ceil(pas) * pas;
        let mut bas: Vec<(u64, Bas)> = Vec::new();
        let mut events = Vec::new();
        for e in &s.etapes {
            match e {
                Etape::Text { t, text, every } => {
                    for (k, c) in text.chars().enumerate() {
                        let tc = q(t + k as u64 * every);
                        bas.push((tc, Bas::Texte(c.to_string())));
                        events.push(serde_json::json!({"t": tc, "type": "text", "char": c.to_string()}));
                    }
                }
                Etape::Key { t, key } => {
                    let Some(k) = egui::Key::from_name(key) else { continue };
                    bas.push((q(*t), Bas::Touche(k, true)));
                    bas.push((q(*t) + 2 * pas, Bas::Touche(k, false)));
                    events.push(serde_json::json!({"t": q(*t), "type": "key", "label": key}));
                }
                Etape::Move { t, to } => {
                    bas.push((q(*t), Bas::Bouge(*to)));
                    events.push(serde_json::json!({"t": q(*t), "type": "move", "to": to}));
                }
                Etape::Click { t, at, what } => {
                    bas.push((q(*t), Bas::Bouton(*at, true)));
                    bas.push((q(*t) + 2 * pas, Bas::Bouton(*at, false)));
                    events.push(serde_json::json!({"t": q(*t), "type": "click", "at": at, "what": what}));
                }
                Etape::Drag { t, t2, from, to, what } => {
                    let (a, b) = (q(*t), q(*t2).max(q(*t) + pas));
                    bas.push((a, Bas::Bouton(*from, true)));
                    let mut x = a + pas;
                    while x < b {
                        let k = (x - a) as f32 / (b - a) as f32;
                        bas.push((x, Bas::Bouge([from[0] + (to[0] - from[0]) * k, from[1] + (to[1] - from[1]) * k])));
                        x += pas;
                    }
                    bas.push((b, Bas::Bouge(*to)));
                    bas.push((b, Bas::Bouton(*to, false)));
                    events.push(serde_json::json!({"t": a, "t2": b, "type": "drag", "from": from, "to": to, "what": what}));
                }
            }
        }
        bas.sort_by_key(|b| b.0);
        events.sort_by_key(|e| e["t"].as_u64());
        ACTIVE.store(true, std::sync::atomic::Ordering::Relaxed);
        Some(Seq { s, bas, i: 0, events, horloge: 0, debut: None, prets: 0, reel: Instant::now(), dernier: Vec::new(), images: Vec::new(), taille: (0, 0), ecritures: Vec::new() })
    }

    /// Avant chaque image : l'horloge avance d'un pas, les entrées du script dues sont posées.
    /// `pret` : l'interface est prête (fond chargé) ; la séquence commence 30 images après.
    pub fn entree(&mut self, raw: &mut egui::RawInput, ppp: f32, pret: bool) {
        self.horloge += self.s.pas.max(1);
        raw.time = Some(self.horloge as f64 / 1000.0);
        raw.predicted_dt = self.s.pas as f32 / 1000.0;
        raw.events.clear();
        if self.debut.is_none() {
            self.prets += u32::from(pret);
            if self.prets < 30 {
                return;
            }
            self.debut = Some(self.horloge);
            self.reel = Instant::now();
        }
        let t = self.horloge - self.debut.unwrap_or(0);
        // pas plus vite que le temps réel (les toasts du socle suivent l'horloge réelle)
        if let Some(d) = (self.reel + Duration::from_millis(t)).checked_duration_since(Instant::now()) {
            std::thread::sleep(d);
        }
        let pt = |p: &[f32; 2]| egui::pos2(p[0] / ppp, p[1] / ppp);
        while self.i < self.bas.len() && self.bas[self.i].0 <= t {
            match &self.bas[self.i].1 {
                Bas::Texte(c) => raw.events.push(egui::Event::Text(c.clone())),
                Bas::Touche(k, bas) => raw.events.push(egui::Event::Key { key: *k, physical_key: None, pressed: *bas, repeat: false, modifiers: egui::Modifiers::NONE }),
                Bas::Bouge(p) => raw.events.push(egui::Event::PointerMoved(pt(p))),
                Bas::Bouton(p, bas) => {
                    raw.events.push(egui::Event::PointerMoved(pt(p)));
                    raw.events.push(egui::Event::PointerButton { pos: pt(p), button: egui::PointerButton::Primary, pressed: *bas, modifiers: egui::Modifiers::NONE });
                }
            }
            self.i += 1;
        }
    }

    /// Après chaque rendu : l'image est écrite si elle diffère de la précédente. Vrai à la fin.
    pub fn image(&mut self, px: &[u32], w: u32, h: u32) -> bool {
        let Some(d) = self.debut else { return false };
        let t = self.horloge - d;
        if self.dernier != px && (self.images.is_empty() || (w, h) == self.taille) {
            self.dernier = px.to_vec();
            self.taille = (w, h);
            let nom = format!("{:04}.png", self.images.len());
            let f = self.s.out.join(&nom);
            let copie = self.dernier.clone();
            self.ecritures.push(std::thread::spawn(move || {
                let rgb: Vec<u8> = copie.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
                let _ = image::save_buffer(f, &rgb, w, h, image::ColorType::Rgb8);
            }));
            self.images.push((t, nom));
        }
        if t < self.s.fin {
            return false;
        }
        for e in self.ecritures.drain(..) {
            let _ = e.join();
        }
        let meta = serde_json::json!({
            "shot": self.s.shot,
            "size": [self.taille.0, self.taille.1],
            "frames": self.images.iter().map(|(t, f)| serde_json::json!({"t": t, "f": f})).collect::<Vec<_>>(),
            "events": self.events,
            "notes": self.s.notes,
        });
        let _ = std::fs::write(self.s.out.join("meta.json"), serde_json::to_vec_pretty(&meta).unwrap_or_default());
        true
    }
}
