//! Son (ex-Mixeur) : volume par app, sortie audio, profils par jeu, bascule automatique.

pub mod audio;
pub mod cli;
pub mod fil;
pub mod icones;
pub mod model;
pub mod panneau;
pub mod veille;

pub use panneau::Module;
