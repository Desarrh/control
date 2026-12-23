//! Le son de Windows sur son propre fil. L'interface lit et change une copie, sans jamais l'attendre :
//! une lecture prend 25 ms (8 applis, 3 sorties), 70 au pire. Une seule lecture par signal, et le
//! vumètre n'est annoncé que quand il bouge.

use crate::son::audio::{Audio, Etat, Session, Sortie};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Ce que le fil annonce à l'interface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Nouveau {
    /// une lecture est arrivée (applis, sorties, volumes)
    Lecture,
    /// le vumètre a bougé
    Cretes,
}

/// Entre deux lectures du vumètre.
const IMAGE: Duration = Duration::from_millis(50);
/// Onglet Son ouvert : relecture (volumes changés dans le mélangeur de Windows, appli fermée).
const RELIRE: Duration = Duration::from_secs(1);

enum Ordre {
    Volume(String, f32),
    Muet(String, bool),
    General(f32),
    GeneralMuet(bool),
    Sortie(String),
    SortieApp(String, Option<String>),
    Oublier,
    Relire(u64),
    Vumetre(bool),
    Fini(mpsc::Sender<()>),
}

#[derive(Default)]
struct Commun {
    etat: Etat,
    /// lecture des applis refusée par Windows
    erreur: Option<String>,
    cretes: (f32, Vec<(String, f32)>),
    /// changements demandés par l'interface, déjà dans la copie
    changements: u64,
    demandes: u64,
    /// dernière demande de lecture servie
    lu: u64,
    pret: bool,
}

pub struct Fil {
    c: Arc<(Mutex<Commun>, Condvar)>,
    tx: mpsc::Sender<Ordre>,
}

fn verrou(c: &(Mutex<Commun>, Condvar)) -> MutexGuard<'_, Commun> {
    c.0.lock().unwrap_or_else(|e| e.into_inner())
}

impl Fil {
    /// `ouvrir` est appelé sur le nouveau fil (les objets COM y restent), `dire` aussi.
    pub fn new<A: Audio>(ouvrir: impl FnOnce() -> Result<A, String> + Send + 'static, dire: impl Fn(Nouveau) + Send + 'static) -> Self {
        let c = Arc::new((Mutex::new(Commun::default()), Condvar::new()));
        let (tx, rx) = mpsc::channel();
        let f = c.clone();
        let _ = std::thread::Builder::new().name("son".into()).spawn(move || match ouvrir() {
            Ok(a) => tourner(&a, &f, &rx, dire),
            Err(e) => {
                let mut g = verrou(&f);
                (g.erreur, g.pret) = (Some(e), true);
                f.1.notify_all();
            }
        });
        Fil { c, tx }
    }

    /// Attend la première lecture. Erreur : pas de son dans ce Windows, ou pas encore.
    pub fn pret(self, d: Duration) -> Result<Self, String> {
        let g = verrou(&self.c);
        let (g, _) = self.c.1.wait_timeout_while(g, d, |c| !c.pret).unwrap_or_else(|e| e.into_inner());
        match &g.erreur {
            Some(e) if g.lu == 0 && g.etat == Etat::default() => Err(e.clone()),
            _ if !g.pret => Err(socle::tr!("Aucune réponse").into()),
            _ => {
                drop(g);
                Ok(self)
            }
        }
    }

    /// Change la copie tout de suite, puis Windows.
    fn changer(&self, f: impl FnOnce(&mut Etat) -> Result<(), String>, o: Ordre) -> Result<(), String> {
        let mut g = verrou(&self.c);
        f(&mut g.etat)?;
        g.changements += 1;
        // (sous le verrou : l'ordre est dans la file avant que le fil voie le compte changer)
        let _ = self.tx.send(o);
        Ok(())
    }
}

impl Audio for Fil {
    fn sessions(&self) -> Result<Vec<Session>, String> {
        let g = verrou(&self.c);
        g.erreur.clone().map_or_else(|| Ok(g.etat.sessions.clone()), Err)
    }
    fn set_volume(&self, app: &str, v: f32) -> Result<(), String> {
        self.changer(|e| e.set_volume(app, v), Ordre::Volume(app.into(), v))
    }
    fn set_muet(&self, app: &str, m: bool) -> Result<(), String> {
        self.changer(|e| e.set_muet(app, m), Ordre::Muet(app.into(), m))
    }
    fn general(&self) -> Result<(f32, bool), String> {
        let g = verrou(&self.c);
        Ok((g.etat.general, g.etat.muet))
    }
    fn set_general(&self, v: f32) -> Result<(), String> {
        self.changer(|e| { e.general = v.clamp(0.0, 1.0); Ok(()) }, Ordre::General(v))
    }
    fn set_general_muet(&self, m: bool) -> Result<(), String> {
        self.changer(|e| { e.muet = m; Ok(()) }, Ordre::GeneralMuet(m))
    }
    fn sorties(&self) -> Result<Vec<Sortie>, String> {
        Ok(verrou(&self.c).etat.sorties.clone())
    }
    fn set_sortie(&self, id: &str) -> Result<(), String> {
        self.changer(|e| e.set_sortie(id), Ordre::Sortie(id.into()))
    }
    fn set_sortie_app(&self, app: &str, id: Option<&str>) -> Result<(), String> {
        self.changer(|e| e.set_sortie_app(app, id), Ordre::SortieApp(app.into(), id.map(String::from)))
    }
    fn cretes(&self) -> (f32, Vec<(String, f32)>) {
        verrou(&self.c).cretes.clone()
    }
    fn oublier(&self) {
        let _ = self.tx.send(Ordre::Oublier);
    }
    fn relire(&self) -> Option<u64> {
        let mut g = verrou(&self.c);
        g.demandes += 1;
        let _ = self.tx.send(Ordre::Relire(g.demandes));
        Some(g.demandes)
    }
    fn lu(&self) -> u64 {
        verrou(&self.c).lu
    }
    fn attendre(&self, n: u64, d: Duration) {
        let g = verrou(&self.c);
        drop(self.c.1.wait_timeout_while(g, d, |c| c.lu < n));
    }
    fn general_vu(&self, v: f32, m: bool) {
        let mut g = verrou(&self.c);
        (g.etat.general, g.etat.muet) = (v, m);
    }
    fn vumetre(&self, oui: bool) -> bool {
        let _ = self.tx.send(Ordre::Vumetre(oui));
        true
    }
    fn finir(&self) {
        let (tx, rx) = mpsc::channel();
        if self.tx.send(Ordre::Fini(tx)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(1));
        }
    }
}

fn tourner(a: &dyn Audio, c: &(Mutex<Commun>, Condvar), rx: &mpsc::Receiver<Ordre>, dire: impl Fn(Nouveau)) {
    // une lecture à faire, et le numéro de la demande qu'elle sert
    let (mut a_lire, mut derniere) = (Some(0), 0);
    let (mut faits, mut vu, mut lecture) = (0u64, false, Instant::now());
    loop {
        let mut o = if a_lire.is_some() {
            rx.try_recv().ok()
        } else if vu {
            match rx.recv_timeout(IMAGE) {
                Ok(o) => Some(o),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(o) => Some(o),
                Err(_) => return,
            }
        };
        // tout ce qui est demandé, dans l'ordre, puis une seule lecture
        while let Some(x) = o {
            let change = !matches!(x, Ordre::Oublier | Ordre::Relire(_) | Ordre::Vumetre(_) | Ordre::Fini(_));
            let deplace = matches!(x, Ordre::Sortie(_) | Ordre::SortieApp(..));
            let r = match x {
                Ordre::Volume(app, v) => a.set_volume(&app, v),
                Ordre::Muet(app, m) => a.set_muet(&app, m),
                Ordre::General(v) => a.set_general(v),
                Ordre::GeneralMuet(m) => a.set_general_muet(m),
                Ordre::Sortie(id) => a.set_sortie(&id),
                Ordre::SortieApp(app, id) => a.set_sortie_app(&app, id.as_deref()),
                Ordre::Oublier => {
                    a.oublier();
                    Ok(())
                }
                Ordre::Relire(n) => {
                    derniere = n;
                    a_lire = Some(n);
                    Ok(())
                }
                Ordre::Vumetre(oui) => {
                    vu = oui;
                    Ok(())
                }
                Ordre::Fini(tx) => {
                    let _ = tx.send(());
                    Ok(())
                }
            };
            faits += change as u64;
            if deplace || r.is_err() {
                // la copie est peut-être fausse : la vérité de Windows
                a_lire = Some(derniere);
            }
            if let Err(e) = r {
                crate::avis::erreur(e);
            }
            o = rx.try_recv().ok();
        }
        if vu && a_lire.is_none() && lecture.elapsed() >= RELIRE {
            a_lire = Some(derniere);
        }
        if let Some(n) = a_lire {
            let (sorties, sessions, general) = (a.sorties(), a.sessions(), a.general());
            lecture = Instant::now();
            let mut g = verrou(c);
            // un changement est parti pendant la lecture : elle est déjà fausse, on recommence après lui
            if g.changements == faits {
                a_lire = None;
                let (general, muet) = general.unwrap_or_default();
                let (sessions, erreur) = match sessions {
                    Ok(s) => (s, None),
                    Err(e) => (std::mem::take(&mut g.etat.sessions), Some(e)),
                };
                let e = Etat { sessions, general, muet, sorties: sorties.unwrap_or_default() };
                let nouveau = g.etat != e || g.lu != n || g.erreur != erreur;
                (g.etat, g.erreur, g.lu, g.pret) = (e, erreur, n, true);
                drop(g);
                c.1.notify_all();
                if nouveau {
                    dire(Nouveau::Lecture);
                }
            }
        }
        if vu {
            let m = a.cretes();
            let mut g = verrou(c);
            if pas(&g.cretes) != pas(&m) {
                g.cretes = m;
                drop(g);
                dire(Nouveau::Cretes);
            }
        }
    }
}

/// Vumètre au centième : en dessous, rien ne bouge à l'écran.
fn pas((g, v): &(f32, Vec<(String, f32)>)) -> (u8, Vec<(&str, u8)>) {
    let c = |x: f32| (x * 100.0).round() as u8;
    (c(*g), v.iter().map(|(a, x)| (a.as_str(), c(*x))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::son::audio::Faux;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// Un Windows lent : 30 ms par lecture.
    struct Lent(Arc<Faux>, Arc<AtomicU32>);
    impl Audio for Lent {
        fn sessions(&self) -> Result<Vec<Session>, String> {
            let s = self.0.sessions();
            self.1.fetch_add(1, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(30));
            s
        }
        fn set_volume(&self, a: &str, v: f32) -> Result<(), String> { self.0.set_volume(a, v) }
        fn set_muet(&self, a: &str, m: bool) -> Result<(), String> { self.0.set_muet(a, m) }
        fn general(&self) -> Result<(f32, bool), String> { self.0.general() }
        fn set_general(&self, v: f32) -> Result<(), String> { self.0.set_general(v) }
        fn set_general_muet(&self, m: bool) -> Result<(), String> { self.0.set_general_muet(m) }
        fn sorties(&self) -> Result<Vec<Sortie>, String> { self.0.sorties() }
        fn set_sortie(&self, id: &str) -> Result<(), String> { self.0.set_sortie(id) }
        fn set_sortie_app(&self, a: &str, id: Option<&str>) -> Result<(), String> { self.0.set_sortie_app(a, id) }
        fn cretes(&self) -> (f32, Vec<(String, f32)>) { self.0.cretes() }
    }

    fn fil() -> (Fil, Arc<Faux>, Arc<AtomicU32>, mpsc::Receiver<Nouveau>) {
        let (f, n) = (Arc::new(Faux::demo()), Arc::new(AtomicU32::new(0)));
        let (tx, rx) = mpsc::channel();
        let l = Lent(f.clone(), n.clone());
        let fil = Fil::new(move || Ok(l), move |x| { let _ = tx.send(x); }).pret(Duration::from_secs(5)).unwrap();
        (fil, f, n, rx)
    }

    #[test]
    fn l_interface_n_attend_pas() {
        let (f, vrai, lectures, _rx) = fil();
        // pendant une lecture : tout répond tout de suite, avec les nouvelles valeurs
        let n = f.relire().unwrap();
        std::thread::sleep(Duration::from_millis(10));
        let t = Instant::now();
        for i in 1..=20 {
            f.set_volume("discord", i as f32 / 100.0).unwrap();
            f.set_general(i as f32 / 100.0).unwrap();
        }
        f.set_sortie("enceintes").unwrap();
        let vu = |f: &Fil| (f.sessions().unwrap()[0].volume, f.general().unwrap().0, f.sorties().unwrap()[1].defaut);
        assert_eq!(vu(&f), (0.2, 0.2, true));
        assert!(t.elapsed() < Duration::from_millis(15), "{:?}", t.elapsed());
        // la lecture commencée avant ne remet jamais les anciennes valeurs
        let fin = Instant::now() + Duration::from_millis(200);
        while Instant::now() < fin {
            assert_eq!(vu(&f), (0.2, 0.2, true));
            std::thread::sleep(Duration::from_millis(1));
        }
        f.finir();
        assert_eq!((vrai.sessions().unwrap()[0].volume, vrai.general().unwrap().0, f.lu() >= n), (0.2, 0.2, true));
        assert!(lectures.load(Ordering::Relaxed) <= 4, "une lecture au départ, une demandée, une ou deux après les changements");
        assert!(f.set_volume("inconnue", 0.5).is_err());
    }

    #[test]
    fn muet_en_silence_et_relu_au_signal() {
        let (f, vrai, lectures, rx) = fil();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(Nouveau::Lecture));
        assert!(f.vumetre(true));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(Nouveau::Cretes));
        // vumètre immobile, rien de nouveau : l'interface n'est pas réveillée, même après une relecture
        assert_eq!(rx.recv_timeout(Duration::from_millis(1300)), Err(RecvTimeoutError::Timeout));
        assert_eq!(lectures.load(Ordering::Relaxed), 2);
        // une appli change de volume dans le mélangeur de Windows : vu à la relecture suivante
        vrai.set_volume("discord", 0.3).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(Nouveau::Lecture));
        assert_eq!(f.sessions().unwrap()[0].volume, 0.3);
        // onglet fermé : plus aucune lecture
        f.vumetre(false);
        f.finir();
        let n = lectures.load(Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(1200));
        assert_eq!(lectures.load(Ordering::Relaxed), n);
    }

    #[test]
    fn son_absent() {
        assert!(Fil::new(|| Err::<Faux, _>("absent".into()), |_| {}).pret(Duration::from_secs(5)).is_err());
    }
}
