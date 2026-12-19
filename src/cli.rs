//! Ligne de commande : celle du Centre et celles des anciennes applis, transmises par les
//! relais (`Penombre.exe`, `Mixeur.exe`, `Hud.exe` → `Centre.exe --de <appli> …`).
//!
//! - Les commandes du son tournent dans le processus appelant, comme avant dans Mixeur
//!   (sortie et code de retour exacts), puis le Centre ouvert relit ses réglages.
//! - Les états (`--etat --json`) sont lus dans les fichiers écrits par le Centre.
//! - Tout le reste passe par l'instance unique : si le Centre ne tourne pas, il démarre caché.

use crate::app::{App, Onglet};
use crate::{batteries, ecran, son};
use socle::tr;

pub const AIDE: &str = "Control.exe --scene <jeu|film|dodo|travail|ia>   (deuxième appel : fin de la scène)
Control.exe --urgence                     (tout remettre à la normale)
Control.exe --quitter                     (fermer Control, tout revient à la normale)
Control.exe --rituel                      (rituel du soir : scène Dodo)
Control.exe --micro <basculer|couper|activer>
Control.exe --hud <basculer|afficher|masquer>
Control.exe --led <off|on|#RRGGBB|mode:<nom>>
Control.exe --onglet <accueil|ecran|son|micro|jeu|affichage|energie|led|reglages>
Control.exe --niveau <jour|soir|nuit|grotte|suivant|+5|-5|20>
Control.exe --sortie suivante|<nom>   --volume <app|general> <0-100|+5|-5>   --muet <app|general>
Control.exe --sortie-app <app> <sortie|defaut>
Control.exe --volume premier-plan <0-100|+5|-5>   --muet premier-plan   (l'appli au premier plan)
Control.exe --hdr <etat|basculer|activer|couper>   (etat : code 0 actif, 1 coupé, 2 aucun écran HDR)
Control.exe --entree <hdmi1|dp1|usbc|retour> [écran]
Control.exe --mode <2560x1440@144|retablir>
Control.exe --alimentation <nom|retablir>   --veille-dans <minutes>   --veille-fin-video   --annuler-veille
Control.exe --anti-veille <minutes|non>
Control.exe --etat --json
Anciens noms (relais) : Penombre.exe, Mixeur.exe et Hud.exe gardent leurs commandes.";

/// Sépare `--de <appli>` (relais) du reste des arguments.
pub fn origine(args: &[String]) -> (Option<String>, Vec<String>) {
    match args.iter().position(|a| a == "--de") {
        Some(i) if i + 1 < args.len() => {
            let mut v = args.to_vec();
            let de = v.remove(i + 1);
            v.remove(i);
            (Some(de), v)
        }
        _ => (None, args.to_vec()),
    }
}

fn premier(args: &[String]) -> &str {
    args.first().map(String::as_str).unwrap_or("")
}

/// Commande du son, exécutée dans le processus appelant.
pub fn est_son(de: Option<&str>, args: &[String]) -> bool {
    son::cli::est_commande(args) && (de == Some("mixeur") || premier(args) != "--etat")
}

/// Une commande (sans fenêtre) plutôt qu'une simple ouverture du panneau ?
pub fn est_commande(args: &[String]) -> bool {
    premier(args).starts_with("--") && !matches!(premier(args), "--demarrage" | "--onglet")
}

/// `--volume premier-plan …` : le nom devient celui de l'appli au premier plan.
fn premier_plan(args: &[String]) -> Vec<String> {
    let mut v = args.to_vec();
    if let Some(a) = v.get_mut(1).filter(|a| matches!(a.as_str(), "premier-plan" | "foreground"))
        && let Some(exe) = crate::tray::exe_premier_plan() {
            *a = exe;
        }
    v
}

/// Ce que le processus appelant traite seul. `Some((code, texte))` : c'est fait.
pub fn local(de: Option<&str>, args: &[String], test: bool) -> Option<(i32, String)> {
    let p = premier(args);
    if p == "--aide-cli" || p == "--aide" {
        return Some((0, match de {
            Some("penombre") => ecran::cli::AIDE.into(),
            Some("mixeur") => son::cli::AIDE.into(),
            _ => AIDE.into(),
        }));
    }
    if p == "--etat" {
        return Some((0, etat(de, test)));
    }
    if p == "--hdr" {
        return Some(ecran::hdr::cli(args, &mut *ecran::hdr::ouvrir(test)));
    }
    if est_son(de, args) {
        return Some(if test {
            son::cli::run(args, &son::audio::Faux::demo(), &son::model::chemin())
        } else {
            match son::audio::wasapi::Wasapi::new() {
                Ok(w) => son::cli::run(&premier_plan(args), &w, &son::model::chemin()),
                Err(e) => (1, format!("audio indisponible : {e}")),
            }
        });
    }
    // anciennes commandes de Pénombre : vérifiées ici (le Centre ne peut pas répondre)
    if de == Some("penombre") && ecran::cli::est_commande(args)
        && let Err(e) = ecran::cli::parse(args) {
            return Some((1, e));
        }
    None
}

/// `--etat --json` : Pénombre, Mixeur ou tout le Centre.
fn etat(de: Option<&str>, test: bool) -> String {
    let ecran = ecran::cli::etat();
    let son = || -> serde_json::Value {
        let r = if test { son::cli::etat_json(&son::audio::Faux::demo()) } else { son::audio::wasapi::Wasapi::new().and_then(|w| son::cli::etat_json(&w)) };
        r.unwrap_or(serde_json::Value::Null)
    };
    match de {
        Some("penombre") => ecran,
        Some("mixeur") => son().to_string(),
        _ => {
            let centre = std::fs::read_to_string(crate::stockage::dossier().join("centre-etat.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(serde_json::json!({"lance": false}));
            serde_json::json!({
                "centre": centre,
                "ecran": serde_json::from_str::<serde_json::Value>(&ecran).unwrap_or_default(),
                "son": son(),
                "hdr": ecran::hdr::etat(&*ecran::hdr::ouvrir(test)),
                "batteries": batteries::etat_json(test),
            })
            .to_string()
        }
    }
}

/// Exécute une commande dans le Centre ouvert. (code, texte du toast ; vide = rien à dire).
pub fn executer(app: &mut App, args: &[String]) -> (i32, String) {
    let (de, args) = origine(args);
    let p = premier(&args);
    let ok = |s: String| (0, s);
    // ouverture sans commande : l'onglet de l'ancienne appli
    if !est_commande(&args) || p == "--onglet" {
        let o = match (de.as_deref(), args.get(1).map(String::as_str)) {
            (_, Some(q)) if p == "--onglet" => Onglet::TOUS.into_iter().find(|o| crate::son::model::plier(o.nom()) == crate::son::model::plier(q) || format!("{o:?}").to_lowercase() == q.to_lowercase()),
            (Some("penombre"), _) => Some(Onglet::Ecran),
            (Some("mixeur"), _) => Some(Onglet::Son),
            (Some("hud"), _) => Some(Onglet::Jeu),
            _ => None,
        };
        if let Some(o) = o {
            app.ouvrir_onglet(o);
        }
        return (0, String::new());
    }
    match (de.as_deref(), p) {
        (_, "--recharger-son") => {
            app.son.moteur.reglages = socle::settings::load_from(&son::model::chemin());
            app.son.rafraichir();
            (0, String::new())
        }
        (Some("hud"), "--basculer") => ok(app.hud.basculer()),
        (Some("hud"), "--afficher") => {
            app.hud.forcer(Some(true));
            ok(String::new())
        }
        (Some("hud"), "--masquer" | "--quitter") => {
            app.hud.forcer(Some(false));
            ok(String::new())
        }
        (None, "--urgence") => ok(app.urgence()),
        (None, "--rituel") => ok(app.rituel()),
        (None, "--quitter") => {
            app.out.quit = true;
            ok(String::new())
        }
        (None, "--scene") => match app.scenes.trouver(&args[1..].join(" ")) {
            Some(i) => ok(app.basculer_scene(i)),
            None => (1, tr!("Scène inconnue : {s}", s = args[1..].join(" "))),
        },
        (None, "--micro") => ok(match args.get(1).map(String::as_str) {
            Some("couper" | "mute" | "off") => app.micro.couper(true),
            Some("activer" | "unmute" | "on") => app.micro.couper(false),
            _ => app.micro.basculer(),
        }),
        (None, "--hud") => match args.get(1).map(String::as_str) {
            Some("afficher" | "show") => {
                app.hud.forcer(Some(true));
                ok(String::new())
            }
            Some("masquer" | "hide") => {
                app.hud.forcer(Some(false));
                ok(String::new())
            }
            _ => ok(app.hud.basculer()),
        },
        _ if ecran::cli::est_commande(&args) => match app.ecran.args(&args) {
            Some(t) => ok(t),
            None => (1, tr!("Commande d'écran invalide").into()),
        },
        _ => {
            if let Some(r) = [app.ecran.cli(&args), app.affichage.cli(&args), app.energie.cli(&args), app.micro.cli(&args), app.hud.cli(&args), app.led.cli(&args)].into_iter().flatten().next() {
                return match r {
                    Ok(t) => (0, t),
                    Err(e) => (1, e),
                };
            }
            (1, format!("{}\n{AIDE}", tr!("Commande inconnue : {c}", c = p)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }
    #[test]
    fn relais_et_origine() {
        assert_eq!(origine(&s(&["--de", "penombre", "--niveau", "nuit"])), (Some("penombre".into()), s(&["--niveau", "nuit"])));
        assert_eq!(origine(&s(&["--scene", "jeu"])), (None, s(&["--scene", "jeu"])));
        assert!(est_son(Some("mixeur"), &s(&["--etat", "--json"])));
        assert!(!est_son(None, &s(&["--etat", "--json"])));
        assert!(est_son(None, &s(&["--volume", "discord", "+5"])));
        assert!(!est_commande(&s(&["--demarrage"])) && !est_commande(&[]) && est_commande(&s(&["--scene", "jeu"])));
        assert_eq!(local(Some("penombre"), &s(&["--niveau"]), true).map(|r| r.0), Some(1));
        assert!(local(Some("penombre"), &s(&["--niveau", "nuit"]), true).is_none());
        let (code, txt) = local(Some("mixeur"), &s(&["--volume", "discord", "50"]), true).unwrap();
        assert_eq!(code, 0, "{txt}");
    }
}
