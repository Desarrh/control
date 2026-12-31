//! Onglet Écran (ex-Pénombre) et la logique qui décide de l'état de l'écran.
//! Le dessin collecte des actions, appliquées ensuite (convention des apps).

use crate::avis;
use crate::ecran::ecran::{Ecran, Voie, Vu};
use crate::ecran::entree::{self, Entree, Voulu};
use crate::ecran::hdr::{self, Hdr};
use crate::ecran::model::*;
use crate::tray;
use egui::{Ui, vec2};
use socle::theme::Palette as Colors;
use socle::tr;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    Report,
    Pause,
    Noir,
}

enum Act {
    Choisir(Etat),
    Niveau(usize),
    Cmd(Cmd),
    Sale,
    Reg(String, EcranReg),
    Hdr(String, bool),
    Entree(Entree),
}

/// Pas d'un fondu : environ 30 envois, puis plus rien (CPU 0 au repos).
const PAS_FONDU: u32 = 30;

pub struct Module {
    pub ecran: Box<dyn Ecran>,
    pub r: Reglages,
    orig: u8,
    voie: Voie,
    /// ce qui est sur l'écran (pendant un fondu : l'étape en cours)
    affiche: Option<Rendu>,
    /// ce que l'écran doit atteindre
    voulu: Option<Rendu>,
    /// fondu en cours : (départ, début)
    fondu: Option<(Rendu, Instant)>,
    /// prochain envoi sans fondu (urgence)
    instant: bool,
    /// dernier état noté au journal
    note: String,
    pause_fin: Option<Instant>,
    premier: Option<(String, isize)>,
    plein: bool,
    /// action de la scène active (comme un profil valable partout)
    pub scene: Option<Action>,
    /// luminosité réglée pendant un profil de jeu ou une scène : (lequel, état, dernière fois au
    /// premier plan). Elle vaut tant qu'il dure et ne devient jamais un choix manuel.
    temps: Vec<(String, Etat, Instant)>,
    /// points retirés par les rappels du soir, jusqu'au matin ou au prochain réglage à la main
    baisse: i32,
    /// vérifications prévues de la rampe (un jeu qui démarre, un écran rallumé ou une session
    /// déverrouillée la remettent parfois à zéro)
    verifs: Vec<Instant>,
    verifie: Instant,
    /// rendu que le pilote ne garde pas tel quel (relu différent juste après l'envoi) : plus
    /// de vérification pour lui, sinon on le renverrait toutes les 30 s
    refuse: Option<Rendu>,
    sale_depuis: Option<Instant>,
    sale: bool,
    hdr: Box<dyn Hdr>,
    /// écrans vus par Windows, avec leur HDR
    infos: Vec<hdr::Info>,
    /// entrées demandées aux écrans (une fois, au premier besoin : ils mettent 1 s à répondre)
    entrees_lues: bool,
    cle: Option<u32>,
    etat_ecrit: String,
    /// premier changement pas encore sur le disque
    etat_du: Option<Instant>,
    /// dernier niveau écrit dans `niveau-ecran.txt` (contrat avec les autres applis)
    niveau_ecrit: &'static str,
}

/// Les rappels du soir n'assombrissent jamais plus bas (position du curseur unique).
const PLANCHER_RAPPEL: u8 = 30;
/// Un jeu quitté des yeux plus longtemps oublie la luminosité réglée pendant qu'on y jouait.
const OUBLI: Duration = Duration::from_secs(600);
const SCENE: &str = "scène";

/// Ce qu'il faut afficher et pourquoi.
struct Calcul {
    /// état voulu, profil, scène et rappels du soir compris
    base: Etat,
    rendu: Rendu,
    /// où en est l'automatique
    cible: Option<Cible>,
    /// manuel ou automatique, sans profil ni scène
    fond: Etat,
    /// niveau de `base` et de `fond` (même assombris après minuit ou par un rappel)
    niveau: Option<usize>,
    niveau_fond: Option<usize>,
    /// profil ou scène qui décide en ce moment
    pourquoi: String,
}

/// Heure locale (Win32, sans dépendance).
pub fn horloge() -> Horloge {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
    use windows_sys::Win32::System::Time::SystemTimeToFileTime;
    unsafe {
        let (mut l, mut u): (SYSTEMTIME, SYSTEMTIME) = (std::mem::zeroed(), std::mem::zeroed());
        GetLocalTime(&mut l);
        GetSystemTime(&mut u);
        let ft = |s: &SYSTEMTIME| {
            let mut f: FILETIME = std::mem::zeroed();
            SystemTimeToFileTime(s, &mut f);
            ((f.dwHighDateTime as i64) << 32 | f.dwLowDateTime as i64) / 600_000_000
        };
        let (ml, mu) = (ft(&l), ft(&u));
        let bis = l.wYear % 4 == 0 && (l.wYear % 100 != 0 || l.wYear % 400 == 0);
        const CUMUL: [u32; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
        let jour_an = CUMUL[(l.wMonth.clamp(1, 12) - 1) as usize] + l.wDay as u32 + u32::from(bis && l.wMonth > 2);
        Horloge { epoch_min: mu, minute: l.wHour as i32 * 60 + l.wMinute as i32, jour_an, utc: (ml - mu) as i32 }
    }
}

fn texte_position(p: u8) -> String {
    if p > 100 { tr!("Rétroéclairage {p} %", p = p - 100) } else { tr!("Luminosité {p} %", p = p) }
}

/// Nom d'un niveau dans la langue affichée (les noms enregistrés restent en français).
pub fn nom_niveau(n: &str) -> &str {
    tr!(n)
}

impl Module {
    pub fn new(mut ecran: Box<dyn Ecran>, r: Reglages) -> Self {
        let test = crate::stockage::essai();
        ecran.regler(&r.ecrans);
        let hdr = hdr::ouvrir(test);
        let infos = hdr.lire();
        let mut a = Module {
            ecran,
            r,
            orig: 100,
            voie: Voie::Gamma,
            affiche: None,
            voulu: None,
            fondu: None,
            instant: false,
            note: String::new(),
            pause_fin: None,
            premier: None,
            plein: false,
            scene: None,
            temps: vec![],
            baisse: 0,
            verifs: vec![],
            verifie: Instant::now(),
            refuse: None,
            sale_depuis: None,
            sale: false,
            hdr,
            infos,
            entrees_lues: false,
            cle: if test { Some(256) } else { crate::ecran::ecran::cle_gamma() },
            etat_ecrit: String::new(),
            etat_du: None,
            niveau_ecrit: "",
        };
        a.maj_orig();
        a.appliquer();
        a
    }

    // --- écrans un par un ------------------------------------------------------------------------

    /// Rétroéclairage de l'utilisateur sur le curseur commun : celui du premier écran réglable.
    fn maj_orig(&mut self) {
        self.orig = self.ecran.ecrans().iter().find_map(|v| Some(self.reg(&v.id).pct(v.orig?))).unwrap_or(100);
    }

    fn reg(&self, id: &str) -> EcranReg {
        self.r.ecrans.get(id).copied().unwrap_or_default()
    }

    /// Liste des écrans, entrée ou HDR changés.
    pub fn ecrans_changes(&mut self) {
        self.infos = self.hdr.lire();
        self.maj_orig();
        // un écran qui vient de répondre prend la luminosité du moment
        self.reappliquer();
    }

    /// Panneau ouvert : l'entrée a pu changer avec les boutons de l'écran.
    pub fn on_show(&mut self) {
        if self.entrees_lues {
            self.ecran.lire_entrees();
        }
    }

    /// Au premier besoin : les entrées, que les écrans donnent en une seconde.
    pub fn demander_entrees(&mut self) {
        if !std::mem::replace(&mut self.entrees_lues, true) {
            self.ecran.lire_entrees();
        }
    }

    fn regler_ecran(&mut self, id: String, e: EcranReg) {
        if e == EcranReg::default() {
            self.r.ecrans.remove(&id);
        } else {
            self.r.ecrans.insert(id, e);
        }
        self.marquer();
        self.ecran.regler(&self.r.ecrans);
        self.maj_orig();
        if let Some(r) = self.affiche {
            self.envoyer(r);
        }
    }

    #[cfg(test)]
    pub fn hdr(&self) -> Option<bool> {
        hdr::etat(&*self.hdr)
    }

    pub fn hdr_possible(&self) -> bool {
        self.infos.iter().any(|i| i.possible)
    }

    /// HDR partout où il existe (`None` : bascule). Texte du toast.
    pub fn mettre_hdr(&mut self, voulu: Option<bool>) -> String {
        let t = hdr::mettre(&mut *self.hdr, voulu).unwrap_or_else(|e| e);
        self.infos = self.hdr.lire();
        t
    }

    /// Écrans en HDR et leur état, pour les remettre à la fin d'une scène.
    pub fn hdr_etats(&self) -> Vec<(String, bool)> {
        self.hdr.lire().into_iter().filter(|i| i.possible).map(|i| (i.id, i.actif)).collect()
    }

    pub fn rendre_hdr(&mut self, v: &[(String, bool)]) {
        for (id, oui) in v {
            if self.hdr_etats().iter().any(|(i, o)| i == id && o != oui)
                && let Err(e) = self.hdr.regler(id, *oui) {
                    avis::erreur(e);
                }
        }
        self.infos = self.hdr.lire();
    }

    /// Entrées de tous les écrans, avec leur nom (« HDMI 1 », ou « Side 24 · HDMI 1 » à plusieurs).
    pub fn entrees(&self) -> Vec<(Entree, String)> {
        let v = self.ecran.ecrans();
        v.iter().flat_map(|e| e.entrees.iter().map(|c| (Entree { ecran: e.id.clone(), code: *c }, if v.len() > 1 { format!("{} · {}", e.nom, entree::nom(*c)) } else { entree::nom(*c) }))).collect()
    }

    pub fn choisir_entree(&mut self, e: &Entree) {
        self.ecran.entree(&e.ecran, Voulu::Code(e.code));
    }

    pub fn rendre_entree(&mut self, ecran: &str) {
        self.ecran.entree(ecran, Voulu::Retour);
    }

    /// Raccourci : l'entrée choisie, puis celle d'avant.
    pub fn entree_raccourci(&mut self) -> String {
        let Some(e) = self.r.entree_raccourci.clone() else { return tr!("Entrée du raccourci à choisir").into() };
        self.ecran.entree(&e.ecran, Voulu::Bascule(e.code));
        String::new()
    }

    /// `--entree <hdmi1|dp1|…|retour> [écran]`
    pub fn cli(&mut self, args: &[String]) -> Option<Result<String, String>> {
        if args.first()? != "--entree" {
            return None;
        }
        let q = args.get(1).map_or("", String::as_str);
        let nom = args.get(2).map(|n| n.to_lowercase());
        let Some(v) = self.ecran.ecrans().into_iter().find(|v| nom.as_ref().is_none_or(|n| v.nom.to_lowercase().contains(n))) else { return Some(Err(tr!("Écran introuvable").into())) };
        if matches!(q, "retour" | "back") {
            self.rendre_entree(&v.id);
            return Some(Ok(String::new()));
        }
        // entrées pas encore lues : l'écran vérifiera lui-même avant de changer
        let connues: &[u8] = if v.entrees.is_empty() { &[0x0F, 0x10, 0x11, 0x12, 0x1B] } else { &v.entrees };
        Some(match entree::lire(q, connues) {
            Some(c) => {
                self.ecran.entree(&v.id, Voulu::Code(c));
                Ok(String::new())
            }
            None => Err(tr!("Entrée inconnue : {e}", e = q)),
        })
    }

    // --- décision --------------------------------------------------------------------------------

    fn calcul(&mut self) -> Calcul {
        let h = horloge();
        let auto = etat_auto(&self.r, h, self.orig);
        if let (Some(_), Some((_, _, c))) = (self.r.manuel, auto) {
            // un choix manuel tient jusqu'à la bascule automatique suivante (à une minute près :
            // l'heure locale et l'heure UTC sont lues l'une après l'autre)
            if (self.r.manuel_cle - (h.epoch_min - c.depuis as i64)).abs() > 1 {
                self.r.manuel = None;
                self.marquer();
            }
        }
        let (mut base, mut rendu, mut pourquoi) = match (self.r.manuel, auto) {
            (Some(m), _) => (m, m.rendu(), tr!("choix manuel").to_string()),
            (None, Some((fin, rendu, c))) => (fin, rendu, tr!("niveau auto {h}", h = heure(h.minute - c.depuis))),
            (None, None) => (Etat::JOUR, Etat::JOUR.rendu(), tr!("automatique coupé").to_string()),
        };
        let fond = base;
        // (après minuit, Nuit est un peu assombrie : c'est toujours Nuit)
        let niveau_fond = match (self.r.manuel, auto) {
            (None, Some((_, _, c))) => Some(c.vers),
            _ => self.r.niveaux.iter().position(|n| n.etat == fond),
        };
        let mut niveau = niveau_fond;
        // profil du jeu au premier plan, sinon scène active
        let source = self.source();
        if let Some((cle, a)) = &source {
            pourquoi = if cle == SCENE { tr!("scène").to_string() } else { tr!("profil {exe}", exe = cle) };
            base = avec_profil(base, a, &self.r.niveaux);
            // réglée à la main depuis
            if let Some(t) = self.temps.iter_mut().find(|t| t.0 == *cle) {
                t.2 = Instant::now();
                base = t.1;
            }
            rendu = base.rendu();
            niveau = self.r.niveaux.iter().position(|n| n.etat == base);
        }
        let scene = self.scene.is_some();
        self.temps.retain(|t| if t.0 == SCENE { scene } else { t.2.elapsed() < OUBLI });
        if self.baisse > 0 {
            let p = rendu.position(self.orig);
            let bas = (p as i32 - self.baisse).max(PLANCHER_RAPPEL as i32) as u8;
            if bas < p {
                base = base.avec_position(bas, self.orig);
                rendu = Etat { teinte: Teinte::Neutre, zero_bleu: false, ..base }.rendu().teinte(&rendu);
            }
        }
        if self.pause_fin.is_some_and(|t| t > Instant::now()) {
            rendu = Etat::JOUR.rendu();
            pourquoi = tr!("pause 1 min").to_string();
        }
        Calcul { base, rendu, cible: auto.map(|a| a.2), fond, niveau, niveau_fond, pourquoi }
    }

    /// Profil du jeu au premier plan, sinon scène active : ce qui remplace le niveau du moment.
    fn source(&self) -> Option<(String, Action)> {
        let profil = self.premier.as_ref().and_then(|(exe, _)| profil_de(&self.r.profils, exe, self.plein).map(|p| (cle_exe(exe), p.action.clone())));
        profil.filter(|(_, a)| *a != Action::Garder).or_else(|| self.scene.clone().map(|a| (SCENE.to_string(), a)))
    }

    /// Scène commencée, remplacée ou finie : la luminosité réglée pendant l'ancienne est oubliée.
    pub fn set_scene(&mut self, a: Option<Action>) {
        if self.scene.is_some() || a.is_some() {
            self.scene = a;
            self.temps.retain(|t| t.0 != SCENE);
            self.appliquer();
        }
    }

    /// Rappel du soir : un peu plus sombre, jamais plus bas que `PLANCHER_RAPPEL`.
    pub fn assombrir(&mut self, points: i32) {
        self.baisse = (self.baisse + points).min(200);
        self.appliquer();
    }

    /// Fin de la soirée, ou rituel fait.
    pub fn oublier_rappels(&mut self) {
        if std::mem::take(&mut self.baisse) > 0 {
            self.appliquer();
        }
    }

    fn nom(&self, e: &Etat, niveau: Option<usize>) -> String {
        niveau.and_then(|i| self.r.niveaux.get(i)).map_or_else(|| texte_position(e.position(self.orig)), |n| nom_niveau(&n.nom).to_string())
    }

    /// Calcule l'état voulu ; s'il change, fondu vers lui (sauf urgence), puis une étape.
    pub fn appliquer(&mut self) {
        let c = self.calcul();
        let rendu = c.rendu;
        self.ecrire_niveau(&c);
        let note = format!("{} · {}", if self.pause_fin.is_some_and(|t| t > Instant::now()) { tr!("Jour").to_string() } else { self.nom(&c.base, c.niveau) }, c.pourquoi);
        if note != self.note {
            crate::journal::noter(tr!("écran"), &note);
            self.note = note;
        }
        if self.voulu != Some(rendu) {
            self.voulu = Some(rendu);
            let de = self.affiche.unwrap_or(Etat::JOUR.rendu());
            let loin = (0..3).any(|i| (de.gain[i] - rendu.gain[i]).abs() > 0.02) || de.retro.unwrap_or(self.orig).abs_diff(rendu.retro.unwrap_or(self.orig)) > 2;
            self.fondu = (loin && !std::mem::take(&mut self.instant) && self.r.fondu_ms > 0).then(|| (de, Instant::now()));
        }
        self.instant = false;
        self.avancer();
        self.ecrire_etat(&c);
    }

    /// Une étape du fondu (ou l'état voulu s'il n'y en a pas).
    fn avancer(&mut self) {
        let Some(v) = self.voulu else { return };
        let r = match self.fondu {
            Some((de, t0)) => {
                let t = t0.elapsed().as_secs_f32() / (self.r.fondu_ms as f32 / 1000.0);
                if t >= 1.0 {
                    self.fondu = None;
                    v
                } else {
                    // au plus PAS_FONDU étapes, quel que soit le rythme des réveils
                    let t = (t * PAS_FONDU as f32).floor() / PAS_FONDU as f32;
                    Rendu::melange(&de, &v, t * t * (3.0 - 2.0 * t), self.orig)
                }
            }
            None => v,
        };
        if self.affiche != Some(r) {
            self.envoyer(r);
        }
    }

    fn envoyer(&mut self, r: Rendu) {
        self.affiche = Some(r);
        let v = self.ecran.appliquer(&r);
        if v != self.voie {
            self.voie = v;
            if v == Voie::Echec {
                avis::erreur(tr!("Écran non réglable"));
            }
        }
    }

    /// Réapplique ce qui est sur l'écran même si rien n'a changé (un jeu ou un changement
    /// d'affichage l'a peut-être remis à zéro). Rien à faire si l'écran est normal.
    pub fn reappliquer(&mut self) {
        if let Some(r) = self.affiche.filter(|r| !self.neutre(r)) {
            self.envoyer(r);
        }
    }

    /// Écrans branchés, débranchés, HDR changé : tout relire, puis réappliquer.
    pub fn recharger(&mut self) {
        self.ecran.recharger();
        self.ecrans_changes();
    }

    fn neutre(&self, r: &Rendu) -> bool {
        r.neutre() && self.r.ecrans.values().all(|e| e.ecart == 0)
    }

    /// Vérifie la rampe tout de suite puis un peu plus tard (le système la remet parfois à zéro
    /// une ou deux secondes après l'événement).
    pub fn verifier_bientot(&mut self) {
        let now = Instant::now();
        self.verifs.extend([now, now + Duration::from_secs(2), now + Duration::from_secs(6)]);
    }

    /// La rampe a été remise à zéro par le système : on remet l'état voulu, sans en inventer un.
    fn verifier(&mut self) {
        self.verifie = Instant::now();
        if self.fondu.is_none() && self.affiche.is_some_and(|r| !self.neutre(&r)) && self.refuse != self.affiche && !self.ecran.intact() {
            self.reappliquer();
            if self.ecran.intact() {
                crate::journal::noter(tr!("écran"), tr!("remis à zéro par Windows ou le pilote : réappliqué"));
            } else {
                self.refuse = self.affiche;
            }
        }
    }

    /// `niveau-ecran.txt` (une ligne `jour` / `soir` / `nuit`) pour l'habillage des autres
    /// applis : niveau de fond (sans profil de jeu ni scène, comme les LED), écrit au démarrage
    /// puis seulement quand il change (comparé en mémoire : rien au repos), de façon atomique.
    fn ecrire_niveau(&mut self, c: &Calcul) {
        let nom = c.niveau_fond.and_then(|i| self.r.niveaux.get(i)).map(|n| n.nom.as_str());
        let n = niveau_ecran(nom, &c.fond);
        if n == self.niveau_ecrit {
            return;
        }
        let f = fichier_niveau();
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if socle::paths::write_atomic(&f, format!("{n}\r\n").as_bytes()).is_ok() {
            self.niveau_ecrit = n;
        }
    }

    /// `etat.json` pour `--etat --json` (Stream Deck, Lanceur).
    fn ecrire_etat(&mut self, c: &Calcul) {
        let (base, rendu) = (&c.base, &c.rendu);
        let niveau = c.niveau.and_then(|i| self.r.niveaux.get(i)).map(|n| n.nom.clone());
        let j = serde_json::json!({
            "niveau": niveau,
            "luminosite": (rendu.gain[0] * 100.0).round(),
            "retroeclairage": rendu.retro,
            "teinte": base.teinte.nom(),
            "zero_bleu": base.zero_bleu,
            "auto": self.r.auto.actif,
            "manuel": self.r.manuel.is_some(),
            "prochaine": c.cible.map(|c| heure(c.prochaine.0)),
            "voie": format!("{:?}", self.voie),
        })
        .to_string();
        if j != self.etat_ecrit {
            self.etat_ecrit = j;
            self.etat_du.get_or_insert_with(Instant::now);
        }
    }

    /// `etat.json`, une fois le geste ou le fondu fini : 1 s après le premier changement.
    pub fn poser_etat(&mut self, tout_de_suite: bool) -> Option<Duration> {
        let reste = Duration::from_secs(1).saturating_sub(self.etat_du?.elapsed());
        if !tout_de_suite && !reste.is_zero() {
            return Some(reste);
        }
        self.etat_du = None;
        let _ = std::fs::create_dir_all(dossier());
        let _ = socle::paths::write_jetable(&dossier().join("etat.json"), self.etat_ecrit.as_bytes());
        None
    }

    /// Une ligne : niveau actuel et prochaine bascule.
    pub fn resume(&mut self) -> String {
        let c = self.calcul();
        let nom = self.nom(&c.base, c.niveau);
        match (c.cible, self.r.manuel.is_some()) {
            (Some(c), false) if c.t < 1.0 => tr!("{nom} (transition {t} %)", nom = nom, t = (c.t * 100.0) as u32),
            (Some(c), m) => {
                let suite = tr!("{niveau} à {h}", niveau = nom_niveau(&self.r.niveaux[c.prochaine.1].nom), h = heure(c.prochaine.0));
                if m { format!("{nom} ({}) · {suite}", tr!("manuel")) } else { format!("{nom} · {suite}") }
            }
            (None, _) => nom,
        }
    }

    fn marquer(&mut self) {
        self.sale = true;
    }

    /// Réglage à la main (raccourci, panneau, CLI). Pendant un profil de jeu ou une scène, il se
    /// voit tout de suite et s'oublie avec eux ; sinon il tient jusqu'à la bascule suivante.
    pub fn choisir(&mut self, e: Etat) {
        self.baisse = 0;
        self.pause_fin = None;
        if let Some((cle, _)) = self.source() {
            self.temps.retain(|t| t.0 != cle);
            self.temps.push((cle, e, Instant::now()));
            return self.appliquer();
        }
        self.choisir_fond(e);
    }

    /// Choix manuel, sans regarder le profil ni la scène.
    fn choisir_fond(&mut self, e: Etat) {
        let h = horloge();
        self.r.manuel_cle = etat_auto(&self.r, h, self.orig).map_or(0, |(_, _, c)| h.epoch_min - c.depuis as i64);
        self.r.manuel = Some(e);
        self.marquer();
        self.appliquer();
    }

    pub fn base(&mut self) -> Etat {
        self.calcul().base
    }

    /// Niveau automatique ou choisi, sans profil de jeu ni scène (les LED le suivent : un jeu
    /// au premier plan ne doit pas les rallumer).
    pub fn niveau_de_fond(&mut self) -> Option<String> {
        self.calcul().niveau_fond.and_then(|i| self.r.niveaux.get(i)).map(|n| n.nom.clone())
    }

    /// Niveau prévu à cette heure, même si l'utilisateur a choisi autre chose.
    pub fn niveau_auto(&self) -> Option<String> {
        let (_, _, c) = etat_auto(&self.r, horloge(), self.orig)?;
        self.r.niveaux.get(c.vers).map(|n| n.nom.clone())
    }

    /// Position du curseur unique (3 à 200 : luminosité puis rétroéclairage).
    pub fn position(&mut self) -> u8 {
        self.base().position(self.orig)
    }

    /// Curseur unique déplacé ailleurs que dans l'onglet (grand curseur de l'accueil).
    pub fn regler_position(&mut self, p: u8) {
        let b = self.base();
        self.choisir(b.avec_position(p.max(3), self.orig));
    }

    /// Indice du niveau actuel (None : luminosité réglée entre deux niveaux).
    pub fn niveau_actuel(&mut self) -> Option<usize> {
        self.calcul().niveau
    }

    pub fn niveau(&mut self, i: usize) -> String {
        let Some(n) = self.r.niveaux.get(i).cloned() else { return tr!("Niveau inconnu").into() };
        self.choisir(n.etat);
        nom_niveau(&n.nom).to_string()
    }

    pub fn suivant(&mut self) -> String {
        let i = self.niveau_actuel().map_or(0, |i| (i + 1) % self.r.niveaux.len());
        self.niveau(i)
    }

    pub fn pas(&mut self, delta: i32) -> String {
        let e = self.base().pas(delta, self.orig);
        self.choisir(e);
        texte_position(e.position(self.orig))
    }

    /// Tout de suite, sans fondu.
    pub fn urgence(&mut self) -> String {
        self.scene = None;
        self.instant = true;
        self.fondu = None;
        // aucun écran ne reste plus sombre que les autres (les plages restent)
        self.r.ecrans.values_mut().for_each(|e| e.ecart = 0);
        self.ecran.regler(&self.r.ecrans);
        for id in entree::avant().keys() {
            self.ecran.entree(id, Voulu::Retour);
        }
        self.pause_fin = None;
        self.baisse = 0;
        self.temps.clear();
        self.choisir_fond(Etat::JOUR);
        // un profil de jeu au premier plan ne garde pas l'écran sombre
        if self.source().is_some() {
            self.instant = true;
            self.choisir(Etat::JOUR);
        }
        // renvoyé même si rien n'a changé (l'urgence a pu passer à côté)
        if let Some(r) = self.voulu {
            self.envoyer(r);
        }
        tr!("Écran normal").into()
    }

    pub fn commande(&mut self, c: Cmd) -> String {
        match c {
            Cmd::Pause => {
                self.pause_fin = Some(Instant::now() + Duration::from_secs(60));
                self.appliquer();
                tr!("Pause 1 min").into()
            }
            Cmd::Report => {
                let h = horloge();
                self.r.report = if h.epoch_min < self.r.report_fin { self.r.report + 15 } else { 15 };
                self.r.report_fin = h.epoch_min + 12 * 60;
                self.r.manuel = None;
                self.marquer();
                self.appliquer();
                tr!("Retardé de {n} min", n = self.r.report)
            }
            Cmd::Noir => {
                if !crate::stockage::essai() {
                    tray::eteindre_ecran();
                }
                tr!("Écran éteint").into()
            }
        }
    }

    /// Arguments de l'ancienne CLI de Pénombre (`--niveau nuit`…).
    pub fn args(&mut self, args: &[String]) -> Option<String> {
        let c = crate::ecran::cli::parse(args).ok()?;
        Some(match c {
            crate::ecran::cli::Commande::Niveau(q) => match q.as_str() {
                "suivant" | "next" => self.suivant(),
                q if q.starts_with(['+', '-']) => self.pas(q.parse().ok()?),
                q => match (trouver_niveau(&self.r.niveaux, q).or_else(|| self.r.niveaux.iter().position(|n| nom_niveau(&n.nom).to_lowercase() == q)), q.trim_end_matches('%').trim().parse::<u8>()) {
                    (Some(i), _) => self.niveau(i),
                    // un nombre : position du curseur unique (20 = luminosité 20 %)
                    (None, Ok(p)) => {
                        let e = self.base().avec_position(p.clamp(3, 200), self.orig);
                        self.choisir(e);
                        texte_position(e.position(self.orig))
                    }
                    _ => return None,
                },
            },
            crate::ecran::cli::Commande::Urgence => self.urgence(),
            crate::ecran::cli::Commande::Pause => self.commande(Cmd::Pause),
            crate::ecran::cli::Commande::Noir => self.commande(Cmd::Noir),
            crate::ecran::cli::Commande::Report => self.commande(Cmd::Report),
        })
    }

    pub fn premier_plan(&mut self, exe: String, hwnd: isize) {
        if matches!(cle_exe(&exe).as_str(), "centre" | "control") {
            return; // notre panneau ne compte pas
        }
        self.plein = tray::plein_ecran(hwnd);
        self.premier = Some((exe, hwnd));
        self.appliquer();
        // les jeux remettent souvent la rampe à zéro en démarrant
        let now = Instant::now();
        self.verifs.extend([now + Duration::from_secs(1), now + Duration::from_secs(4)]);
    }

    /// Réveils : transition en cours, pause, plein écran surveillé, réapplication, enregistrement.
    pub fn tick(&mut self) -> Option<Duration> {
        // un profil « plein écran » au premier plan : on vérifie chaque seconde (rien sinon)
        let mut reveil = Duration::from_secs(30);
        if let Some((exe, h)) = self.premier.clone()
            && self.r.profils.iter().any(|p| p.plein_ecran && cle_exe(&p.exe) == cle_exe(&exe)) {
                self.plein = tray::plein_ecran(h);
                reveil = Duration::from_secs(1);
            }
        if let Some(t) = self.pause_fin {
            if t <= Instant::now() {
                self.pause_fin = None;
            } else {
                reveil = reveil.min(t - Instant::now());
            }
        }
        let now = Instant::now();
        let du = self.verifs.len();
        self.verifs.retain(|t| *t > now);
        if self.verifs.len() < du || self.verifie.elapsed() >= Duration::from_secs(30) {
            self.verifier();
        }
        if let Some(t) = self.verifs.iter().min() {
            reveil = reveil.min(*t - now);
        }
        self.appliquer();
        if self.fondu.is_some() {
            reveil = reveil.min(Duration::from_millis((self.r.fondu_ms / PAS_FONDU).max(15) as u64));
        }
        if let (Some(c), None) = (self.calcul().cible, self.r.manuel)
            && c.t < 1.0 {
                reveil = reveil.min(Duration::from_secs(5));
            }
        if let Some(d) = self.poser_etat(false) {
            reveil = reveil.min(d);
        }
        if self.sale {
            let t = *self.sale_depuis.get_or_insert_with(Instant::now);
            let reste = Duration::from_secs(1).saturating_sub(t.elapsed());
            if reste.is_zero() {
                self.flush();
            } else {
                reveil = reveil.min(reste);
            }
        }
        Some(reveil)
    }

    pub fn flush(&mut self) {
        self.poser_etat(true);
        if !self.sale {
            return;
        }
        self.sale = false;
        self.sale_depuis = None;
        if let Err(e) = socle::settings::save_to(&chemin(), &self.r) {
            avis::erreur(tr!(socle::i18n::txt::REGLAGES_ERREUR, e = e));
        }
    }

    /// Fin propre : écran remis à la normale, en fondu.
    pub fn quitter(&mut self, fondu: bool) {
        self.flush();
        let de = self.affiche.unwrap_or(Etat::JOUR.rendu());
        if fondu && !de.neutre() && self.r.fondu_ms > 0 {
            for i in 1..PAS_FONDU {
                let t = i as f32 / PAS_FONDU as f32;
                self.ecran.appliquer(&Rendu::melange(&de, &Etat::JOUR.rendu(), t * t * (3.0 - 2.0 * t), self.orig));
                std::thread::sleep(Duration::from_millis((self.r.fondu_ms / PAS_FONDU) as u64));
            }
        }
        self.ecran.regler(&Default::default());
        self.ecran.appliquer(&Etat::JOUR.rendu());
        self.ecran.finir(Duration::from_secs(2));
        let _ = std::fs::remove_file(dossier().join("etat.json"));
    }

    fn statut(&self) -> Option<(&'static str, bool)> {
        Some(match self.voie {
            Voie::Gamma => return None,
            Voie::Echec => (tr!("Écran non réglable"), true),
            Voie::Loupe if self.infos.iter().any(|i| i.actif) => (tr!("HDR : mode loupe"), false),
            Voie::Loupe if self.cle == Some(256) => (tr!("Session Windows à rouvrir"), false),
            Voie::Loupe => (tr!("Mode loupe"), false),
        })
    }

    /// Commandes pour la palette Ctrl+K : (identifiant, libellé).
    pub fn commandes(&self) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = self.r.niveaux.iter().enumerate().map(|(i, n)| (format!("ecran.n{i}"), tr!("Écran : {n}", n = nom_niveau(&n.nom)))).collect();
        v.extend([
            ("ecran.report".into(), tr!("Écran : encore 15 min").into()),
            ("ecran.pause".into(), tr!("Écran : pause 1 min").into()),
            ("ecran.noir".into(), tr!("Écran : éteindre").into()),
        ]);
        v.extend(self.entrees().into_iter().enumerate().map(|(i, (_, n))| (format!("ecran.e{i}"), tr!("Entrée : {e}", e = n))));
        v
    }

    pub fn commande_id(&mut self, id: &str) -> Option<String> {
        Some(match id.strip_prefix("ecran.")? {
            "report" => self.commande(Cmd::Report),
            "pause" => self.commande(Cmd::Pause),
            "noir" => self.commande(Cmd::Noir),
            e if e.starts_with('e') => {
                let (e, _) = self.entrees().into_iter().nth(e[1..].parse().ok()?)?;
                self.choisir_entree(&e);
                return None;
            }
            n => self.niveau(n.strip_prefix('n')?.parse().ok()?),
        })
    }

    // --- dessin ----------------------------------------------------------------------------------

    pub fn ui(&mut self, ui: &mut Ui, pal: &Colors) {
        let mut act = vec![];
        self.demander_entrees();
        crate::dessin::section(ui, |ui| self.dessiner(ui, pal, &mut act));
        crate::dessin::section(ui, |ui| self.dessiner_ecrans(ui, pal, &mut act));
        crate::dessin::section(ui, |ui| self.dessiner_reglages(ui, pal, &mut act));
        for a in act {
            self.agir(a);
        }
    }

    fn agir(&mut self, a: Act) {
        crate::journal::cause(tr!("onglet Écran"));
        match a {
            Act::Choisir(e) => self.choisir(e),
            Act::Niveau(i) => drop(self.niveau(i)),
            Act::Cmd(c) => avis::info(self.commande(c)),
            Act::Reg(id, e) => self.regler_ecran(id, e),
            Act::Hdr(id, oui) => {
                if let Err(e) = self.hdr.regler(&id, oui) {
                    avis::erreur(e);
                }
                self.infos = self.hdr.lire();
            }
            Act::Entree(e) => self.choisir_entree(&e),
            Act::Sale => {
                self.marquer();
                self.appliquer();
            }
        }
    }

    fn dessiner(&mut self, ui: &mut Ui, pal: &Colors, act: &mut Vec<Act>) {
        let largeur = ui.available_width().min(720.0);
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let (base, niveau) = { let c = self.calcul(); (c.base, c.niveau) };
        // niveaux : seul le clic change l'écran (pas d'aperçu au survol : trop brusque)
        ui.horizontal(|ui| {
            let n = self.r.niveaux.len().max(1) as f32;
            let w = (largeur - 8.0 * (n - 1.0)) / n;
            for (i, niv) in self.r.niveaux.iter().enumerate() {
                let r = ui.add_sized([w, crate::dessin::haut(ui, 40.0)], egui::Button::selectable(niveau == Some(i), nom_niveau(&niv.nom)));
                if r.clicked() {
                    act.push(Act::Niveau(i));
                }
            }
        });
        // curseur unique
        let mut p = base.position(self.orig) as f32;
        let r = crate::dessin::curseur(ui, &mut p, 3.0..=200.0, largeur);
        ui.label(egui::RichText::new(if p > 100.0 { tr!("Rétroéclairage {p} %", p = p as u8 - 100) } else { tr!("Luminosité {p} %", p = p as u8) }).size(12.5).color(pal.muted));
        if r.changed() {
            act.push(Act::Choisir(base.avec_position(p as u8, self.orig)));
        }
        // teinte
        ui.horizontal(|ui| {
            let mut t = Teinte::TOUTES.iter().position(|t| *t == base.teinte).unwrap_or(0);
            let items: Vec<(Option<socle::icons::Icon>, &str)> = Teinte::TOUTES.iter().map(|t| (None, tr!(t.nom()))).collect();
            if socle::ui::segmented(ui, pal, &mut t, &items) {
                act.push(Act::Choisir(Etat { teinte: Teinte::TOUTES[t], ..base }));
            }
            let mut zb = base.zero_bleu;
            if ui.checkbox(&mut zb, tr!("Zéro bleu")).changed() {
                act.push(Act::Choisir(Etat { zero_bleu: zb, ..base }));
            }
        });
        ui.horizontal(|ui| {
            if ui.button(tr!("+15 min")).on_hover_text(tr!("Retarder la bascule")).clicked() {
                act.push(Act::Cmd(Cmd::Report));
            }
            if ui.button(tr!("Pause 1 min")).on_hover_text(tr!("Couleurs normales")).clicked() {
                act.push(Act::Cmd(Cmd::Pause));
            }
            if ui.button(tr!("Noir pur")).on_hover_text(tr!("Éteindre l'écran")).clicked() {
                act.push(Act::Cmd(Cmd::Noir));
            }
        });
        if let Some((s, err)) = self.statut() {
            ui.label(egui::RichText::new(s).size(12.0).color(if err { pal.del } else { pal.muted }));
        }
    }

    /// Un bloc par écran : HDR, son curseur et sa plage (à plusieurs), ses entrées.
    fn dessiner_ecrans(&mut self, ui: &mut Ui, pal: &Colors, act: &mut Vec<Act>) {
        let vus = self.ecran.ecrans();
        let seul = vus.len() < 2;
        let commun = self.base().position(self.orig);
        socle::ui::section_header(ui, pal, if seul { tr!("ÉCRAN") } else { tr!("ÉCRANS") });
        for v in &vus {
            self.dessiner_ecran(ui, pal, v, (!seul).then_some(commun), act);
        }
        let entrees = self.entrees();
        if entrees.len() > 1 {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(tr!("Raccourci")).color(pal.muted)).on_hover_text(tr!("Aller, puis retour"));
                let choix = &mut self.r.entree_raccourci;
                let actuel = entrees.iter().find(|(e, _)| Some(e) == choix.as_ref()).map_or(tr!("Aucune"), |(_, n)| n.as_str());
                egui::ComboBox::from_id_salt("entree-raccourci").width(220.0).selected_text(actuel).show_ui(ui, |ui| {
                    let mut change = ui.selectable_value(choix, None, tr!("Aucune")).changed();
                    for (e, n) in &entrees {
                        change |= ui.selectable_value(choix, Some(e.clone()), n).changed();
                    }
                    if change {
                        act.push(Act::Sale);
                    }
                });
            });
        }
    }

    fn dessiner_ecran(&self, ui: &mut Ui, pal: &Colors, v: &Vu, commun: Option<u8>, act: &mut Vec<Act>) {
        ui.horizontal(|ui| {
            let h = crate::dessin::haut(ui, 24.0);
            ui.allocate_ui_with_layout(vec2(180.0, h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_width(180.0);
                ui.add(egui::Label::new(egui::RichText::new(&v.nom).font(crate::dessin::fb(14.0)).color(pal.text)).truncate());
            });
            if let Some(i) = self.infos.iter().find(|i| i.id == v.id && i.possible) {
                let mut oui = i.actif;
                if ui.checkbox(&mut oui, "HDR").changed() {
                    act.push(Act::Hdr(v.id.clone(), oui));
                }
            }
        });
        if let Some(commun) = commun {
            let reg = self.reg(&v.id);
            ui.horizontal(|ui| {
                let retro = v.orig.is_some();
                let mut p = reg.position(commun, retro) as f32;
                let haut = if retro { 200.0 } else { 100.0 };
                if crate::dessin::curseur(ui, &mut p, 3.0..=haut, 400.0).changed() {
                    act.push(Act::Reg(v.id.clone(), EcranReg { ecart: p.round() as i16 - commun.min(haut as u8) as i16, ..reg }));
                }
                ui.add_sized([44.0, 20.0], egui::Label::new(egui::RichText::new(format!("{} %", if p > 100.0 { p as u8 - 100 } else { p as u8 })).color(pal.muted)));
                if retro {
                    let mut n = reg;
                    ui.label(egui::RichText::new(tr!("Plage")).color(pal.muted)).on_hover_text(tr!("Rétroéclairage le plus bas et le plus haut"));
                    let a = ui.add(egui::DragValue::new(&mut n.min).range(0..=reg.max.saturating_sub(10)).suffix(" %")).changed();
                    ui.label(egui::RichText::new("–").color(pal.muted));
                    let b = ui.add(egui::DragValue::new(&mut n.max).range(reg.min + 10..=100).suffix(" %")).changed();
                    if a || b {
                        act.push(Act::Reg(v.id.clone(), n));
                    }
                }
            });
        }
        if v.entrees.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                for c in &v.entrees {
                    let ici = v.entree == Some(*c);
                    if ui.add(egui::Button::selectable(ici, entree::nom(*c)).min_size(vec2(110.0, crate::dessin::haut(ui, 30.0)))).clicked() && !ici {
                        act.push(Act::Entree(Entree { ecran: v.id.clone(), code: *c }));
                    }
                }
            });
        }
        ui.add_space(6.0);
    }

    fn dessiner_reglages(&mut self, ui: &mut Ui, pal: &Colors, act: &mut Vec<Act>) {
        let mut sale = false;
        socle::ui::section_header(ui, pal, tr!("AUTOMATIQUE"));
        let a = &mut self.r.auto;
        ui.horizontal(|ui| {
            sale |= ui.checkbox(&mut a.actif, tr!("Actif")).changed();
            let mut m = if a.mode == Mode::Soleil { 1 } else { 0 };
            if socle::ui::segmented(ui, pal, &mut m, &[(None, tr!("Heure perso")), (None, tr!("Coucher du soleil"))]) {
                a.mode = if m == 1 { Mode::Soleil } else { Mode::HeurePerso };
                sale = true;
            }
        });
        let champ = |ui: &mut Ui, s: &mut String, label: &str| -> bool {
            ui.label(egui::RichText::new(label).color(pal.muted));
            let l = 58.0 * crate::dessin::texte(ui);
            crate::dessin::champ_heure(ui, label, s, l)
        };
        ui.horizontal(|ui| {
            if a.mode == Mode::HeurePerso {
                sale |= champ(ui, &mut a.soir, tr!("Soir"));
            }
            sale |= champ(ui, &mut a.nuit, tr!("Nuit"));
            if a.mode == Mode::HeurePerso {
                sale |= champ(ui, &mut a.matin, tr!("Matin"));
            }
        });
        if a.mode == Mode::Soleil {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(tr!("Lat.")).color(pal.muted));
                sale |= ui.add(egui::DragValue::new(&mut a.lat).range(-66.0..=66.0).speed(0.05)).changed();
                ui.label(egui::RichText::new(tr!("Long.")).color(pal.muted));
                sale |= ui.add(egui::DragValue::new(&mut a.lon).range(-180.0..=180.0).speed(0.05)).changed();
                ui.label(egui::RichText::new(tr!("Décalage")).color(pal.muted));
                sale |= ui.add(egui::DragValue::new(&mut a.decalage).range(-180..=240).suffix(" min")).changed();
            });
        }
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(tr!("Transition")).color(pal.muted));
            sale |= ui.add(egui::DragValue::new(&mut a.transition_min).range(0..=120).suffix(" min")).changed();
            sale |= ui.checkbox(&mut a.tardif, tr!("Après minuit")).on_hover_text(tr!("Encore plus sombre")).changed();
        });
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(tr!("Fondu")).color(pal.muted));
            let mut s = self.r.fondu_ms as f32 / 1000.0;
            if ui.add(egui::DragValue::new(&mut s).range(0.0..=5.0).speed(0.05).fixed_decimals(1).suffix(" s")).on_hover_text(tr!("0 : immédiat")).changed() {
                self.r.fondu_ms = (s * 1000.0).round() as u32;
                sale = true;
            }
        });
        socle::ui::section_header(ui, pal, tr!("NIVEAUX"));
        for n in self.r.niveaux.iter_mut().skip(1) {
            ui.horizontal(|ui| {
                ui.add_sized([80.0, crate::dessin::haut(ui, 20.0)], egui::Label::new(nom_niveau(&n.nom)));
                let mut l = (n.etat.lum * 100.0).round();
                if crate::dessin::curseur(ui, &mut l, 3.0..=100.0, 300.0).changed() {
                    n.etat.lum = l.round() / 100.0;
                    sale = true;
                }
                ui.label(egui::RichText::new(format!("{:.0} %", l)).color(pal.muted));
            });
        }
        if sale {
            act.push(Act::Sale);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecran::ecran::Faux;

    struct Partage(std::rc::Rc<std::cell::RefCell<Faux>>);
    impl Ecran for Partage {
        fn ecrans(&self) -> Vec<Vu> {
            self.0.borrow().ecrans()
        }
        fn regler(&mut self, r: &crate::ecran::ecran::Reglages) {
            self.0.borrow_mut().regler(r)
        }
        fn lire_entrees(&mut self) {}
        fn entree(&mut self, id: &str, v: Voulu) {
            self.0.borrow_mut().entree(id, v)
        }
        fn appliquer(&mut self, r: &Rendu) -> Voie {
            self.0.borrow_mut().appliquer(r)
        }
        fn intact(&self) -> bool {
            self.0.borrow().intact()
        }
    }

    fn app() -> (Module, std::rc::Rc<std::cell::RefCell<Faux>>) {
        crate::essai::dossier("ecran");
        let f = std::rc::Rc::new(std::cell::RefCell::new(Faux::default()));
        let mut r = Reglages::default();
        r.auto.actif = false;
        r.fondu_ms = 0;
        let a = Module::new(Box::new(Partage(f.clone())), r);
        (a, f)
    }

    #[test]
    fn fondu_doux_urgence_immediate_et_remise_a_zero() {
        let (mut a, f) = app();
        a.r.fondu_ms = 300;
        let n = f.borrow().appels;
        a.niveau(2);
        // première étape seulement : encore presque neutre
        assert!(f.borrow().dernier.unwrap().gain[2] > 0.9);
        let mut reveil = None;
        for _ in 0..200 {
            reveil = a.tick();
            if a.fondu.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(reveil.is_some() && a.fondu.is_none());
        let r = f.borrow().dernier.unwrap();
        assert_eq!((r.retro, r.gain[2]), (Some(0), 0.0));
        let etapes = f.borrow().appels - n;
        assert!((5..=40).contains(&etapes), "{etapes} étapes");
        // le système remet la rampe à zéro : l'état voulu revient, rien d'autre
        f.borrow_mut().efface = true;
        a.verifier_bientot();
        a.tick();
        assert!(!f.borrow().efface);
        assert_eq!(f.borrow().dernier.unwrap(), r);
        // l'urgence : d'un coup
        a.urgence();
        assert!(f.borrow().dernier.unwrap().neutre() && a.fondu.is_none());
        assert!(crate::journal::lignes().iter().any(|l| l.contains("réappliqué")));
    }

    /// Arrêt de Windows : l'écran revient d'un coup, sans le fondu de sortie.
    #[test]
    fn arret_sans_fondu() {
        let (mut a, f) = app();
        a.niveau(2);
        assert!(!f.borrow().dernier.unwrap().neutre());
        a.r.fondu_ms = 5000;
        let t = Instant::now();
        a.quitter(false);
        assert!(f.borrow().dernier.unwrap().neutre() && t.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn niveaux_urgence_et_pas() {
        let (mut a, f) = app();
        assert!(f.borrow().dernier.unwrap().neutre());
        assert_eq!(a.niveau(2), "Nuit");
        let r = f.borrow().dernier.unwrap();
        assert_eq!((r.retro, r.gain[2]), (Some(0), 0.0));
        assert_eq!(a.suivant(), "Grotte");
        assert_eq!(a.suivant(), "Jour");
        a.pas(-15);
        assert_eq!(f.borrow().dernier.unwrap().retro, Some(0));
        a.niveau(3);
        a.urgence();
        assert!(f.borrow().dernier.unwrap().neutre());
    }

    #[test]
    fn profil_plein_ecran_et_pause() {
        let (mut a, f) = app();
        a.r.profils = vec![Profil { exe: "video".into(), action: Action::Eclairer, plein_ecran: true }];
        a.niveau(2);
        a.premier = Some((r"C:\x\Video.exe".into(), 0));
        a.plein = true;
        a.appliquer();
        let r = f.borrow().dernier.unwrap();
        assert_eq!((r.retro, r.gain[0], r.gain[2]), (None, 1.0, 0.0));
        a.plein = false;
        a.appliquer();
        assert!(f.borrow().dernier.unwrap().gain[0] < 0.5);
        a.commande(Cmd::Pause);
        assert!(f.borrow().dernier.unwrap().neutre());
    }

    #[test]
    fn ecrans_un_par_un() {
        let (mut a, f) = app();
        assert_eq!(a.orig, 10, "le premier écran donne le curseur commun");
        let n = f.borrow().appels;
        a.regler_ecran("faux-2".into(), EcranReg { ecart: -20, min: 10, max: 80 });
        assert_eq!(f.borrow().reglages["faux-2"].ecart, -20);
        assert_eq!(f.borrow().appels, n + 1, "réappliqué tout de suite");
        // remis à zéro par Windows alors que le curseur commun est au Jour : l'écart revient
        f.borrow_mut().efface = true;
        a.verifier_bientot();
        a.tick();
        assert!(!f.borrow().efface);
        a.urgence();
        assert_eq!(f.borrow().reglages["faux-2"], EcranReg { ecart: 0, min: 10, max: 80 });
        a.regler_ecran("faux-2".into(), EcranReg::default());
        assert!(a.r.ecrans.is_empty());
    }

    #[test]
    fn entree_video_et_hdr() {
        let (mut a, f) = app();
        let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let e = |i: usize| f.borrow().ecrans[i].entree;
        assert_eq!(a.entrees()[1].1, "Desk 34 · HDMI 1");
        assert!(!a.entree_raccourci().is_empty(), "rien de choisi : il le dit");
        a.r.entree_raccourci = Some(Entree { ecran: "faux-1".into(), code: 0x11 });
        a.entree_raccourci();
        assert_eq!(e(0), Some(0x11));
        a.entree_raccourci();
        assert_eq!(e(0), Some(0x0F), "deuxième appui : retour");
        assert!(a.cli(&s(&["--entree", "dp1", "side"])).unwrap().is_ok());
        assert_eq!((e(0), e(1)), (Some(0x0F), Some(0x0F)));
        assert!(a.cli(&s(&["--entree", "retour", "side"])).unwrap().is_ok());
        assert_eq!(e(1), Some(0x11));
        assert!(a.cli(&s(&["--entree", "hdmi2", "side"])).unwrap().is_err(), "entrée que cet écran n'a pas");
        assert!(a.cli(&s(&["--mode"])).is_none());
        let avant = a.hdr_etats();
        assert_eq!((a.mettre_hdr(None), a.hdr()), ("HDR actif".into(), Some(true)));
        a.rendre_hdr(&avant);
        assert_eq!(a.hdr(), Some(false));
    }

    #[test]
    fn scene_et_reapplication() {
        let (mut a, f) = app();
        a.niveau(2);
        a.scene = Some(Action::Couper);
        a.appliquer();
        assert!(f.borrow().dernier.unwrap().neutre());
        a.scene = None;
        a.appliquer();
        assert!(!f.borrow().dernier.unwrap().neutre());
        f.borrow_mut().dernier = None;
        a.reappliquer();
        assert!(f.borrow().dernier.is_some());
    }

    /// Après minuit, Nuit est un peu assombrie : c'est toujours Nuit, et le niveau suivant Grotte.
    #[test]
    fn niveau_suivant_apres_minuit() {
        if horloge().minute >= 1437 {
            return;
        }
        let (mut a, _f) = app();
        (a.r.auto.actif, a.r.auto.tardif, a.r.auto.transition_min) = (true, true, 0);
        (a.r.auto.nuit, a.r.auto.soir, a.r.auto.matin) = ("00:00".into(), "23:58".into(), "23:59".into());
        a.appliquer();
        assert!(horloge().minute < 10 || a.calcul().fond != a.r.niveaux[2].etat, "assombrie");
        assert_eq!(a.niveau_actuel(), Some(2));
        assert_eq!((a.suivant(), a.suivant()), ("Grotte".into(), "Jour".into()));
    }

    /// La luminosité réglée pendant un jeu ou une scène ne devient pas celle de la journée.
    #[test]
    fn luminosite_reglee_pendant_un_jeu() {
        let (mut a, f) = app();
        a.niveau(2);
        let nuit = f.borrow().dernier.unwrap();
        a.r.profils = vec![Profil { exe: "jeu.exe".into(), plein_ecran: false, action: Action::Couper }];
        a.premier_plan(r"C:\x\Jeu.exe".into(), 0);
        assert!(f.borrow().dernier.unwrap().neutre());
        a.regler_position(60);
        assert_eq!(a.position(), 60);
        // un tour ailleurs, puis retour au jeu : le réglage est encore là
        a.premier_plan(r"C:\x\autre.exe".into(), 0);
        assert_eq!(f.borrow().dernier.unwrap(), nuit);
        a.premier_plan(r"C:\x\Jeu.exe".into(), 0);
        assert_eq!(a.position(), 60);
        a.premier_plan(r"C:\x\autre.exe".into(), 0);
        assert_eq!((f.borrow().dernier.unwrap(), a.r.manuel.is_some()), (nuit, true));
        // scène : oubliée avec elle
        a.set_scene(Some(Action::Couper));
        a.regler_position(50);
        assert_eq!(a.position(), 50);
        a.set_scene(None);
        assert_eq!(f.borrow().dernier.unwrap(), nuit);
        a.set_scene(Some(Action::Couper));
        assert!(f.borrow().dernier.unwrap().neutre());
    }

    /// Des rappels à répétition ne rendent pas l'écran illisible, et le lendemain tout revient.
    #[test]
    fn rappels_du_soir() {
        let (mut a, f) = app();
        a.regler_position(80);
        let avant = f.borrow().dernier.unwrap();
        for _ in 0..12 {
            a.assombrir(15);
        }
        assert_eq!(a.position(), PLANCHER_RAPPEL);
        a.oublier_rappels();
        assert_eq!(f.borrow().dernier.unwrap(), avant);
        // déjà plus sombre que le plancher : on n'éclaircit pas
        a.regler_position(12);
        a.assombrir(15);
        assert_eq!(a.position(), 12);
    }

    /// « Urgence » avec un profil de jeu sombre au premier plan.
    #[test]
    fn urgence_pendant_un_jeu_sombre() {
        let (mut a, f) = app();
        a.r.profils = vec![Profil { exe: "jeu.exe".into(), plein_ecran: false, action: Action::Niveau("Grotte".into()) }];
        a.premier_plan(r"C:\x\Jeu.exe".into(), 0);
        assert!(!f.borrow().dernier.unwrap().neutre());
        a.urgence();
        assert!(f.borrow().dernier.unwrap().neutre());
        a.reappliquer();
        assert!(f.borrow().dernier.unwrap().neutre(), "et ça tient");
    }

    #[test]
    fn cli_vers_app() {
        let (mut a, f) = app();
        let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(a.args(&s(&["--niveau", "nuit"])).as_deref(), Some("Nuit"));
        assert_eq!(a.args(&s(&["--niveau", "suivant"])).as_deref(), Some("Grotte"));
        a.args(&s(&["--urgence"]));
        assert!(f.borrow().dernier.unwrap().neutre());
        assert!(a.args(&s(&["--niveau", "inconnu"])).is_none());
        a.args(&s(&["--niveau", "20"]));
        let r = f.borrow().dernier.unwrap();
        assert_eq!((r.retro, (r.gain[0] * 100.0).round()), (Some(0), 20.0));
    }
}
