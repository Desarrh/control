//! Messages pour l'utilisateur, déposés par n'importe quel module (même hors de l'interface) et
//! affichés par le panneau en toasts, ou près de l'horloge si le panneau est fermé.

use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Genre {
    Info,
    Ok,
    Erreur,
    /// que l'utilisateur n'a pas demandé (batterie faible) : reste affiché plus longtemps
    Alerte,
}

static FILE: Mutex<Vec<(Genre, String)>> = Mutex::new(Vec::new());

fn pousser(g: Genre, s: String) {
    if let Ok(mut f) = FILE.lock() {
        f.push((g, s));
    }
}

pub fn info(s: impl Into<String>) {
    pousser(Genre::Info, s.into());
}
pub fn ok(s: impl Into<String>) {
    pousser(Genre::Ok, s.into());
}
pub fn erreur(s: impl Into<String>) {
    pousser(Genre::Erreur, s.into());
}
pub fn alerte(s: impl Into<String>) {
    pousser(Genre::Alerte, s.into());
}

pub fn prendre() -> Vec<(Genre, String)> {
    FILE.lock().map(|mut f| std::mem::take(&mut *f)).unwrap_or_default()
}
