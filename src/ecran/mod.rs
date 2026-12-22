//! Écran (ex-Pénombre) : luminosité bien plus basse que Windows, teinte chaude ou rouge.

pub mod cli;
#[allow(clippy::module_inception)]
pub mod ecran;
pub mod entree;
pub mod hdr;
pub mod model;
pub mod panneau;
pub mod retro;

pub use panneau::Module;
