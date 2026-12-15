//! Fil de travail des LED : connexion au serveur OpenRGB, reconnexion lente, application de
//! l'état voulu, éclairage dynamique de Windows. Au repos il dort sur son canal (CPU 0) ;
//! sans serveur, il réessaie toutes les 60 s (3 s juste après avoir lancé la tâche).

use super::lampes::Lampes;
use super::sdk::{self, Appareil, Demande};
use std::collections::HashMap;
use std::net::TcpStream;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Ce que le Centre veut : pour tout, et par appareil (clé). `None` : ne rien changer
/// (et rendre leur état d'avant aux appareils que le Centre a changés).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Voulu {
    pub tout: Option<Demande>,
    pub appareils: Vec<(String, Demande)>,
    /// pour un appareil dont l'état d'origine est inconnu
    pub secours: [u8; 3],
    /// nombre de LED voulu par zone redimensionnable : (appareil, zone, taille)
    pub tailles: Vec<(String, String, u32)>,
    /// pendant un fondu : 0 (normal) à 100 (noir)
    pub sombre: u8,
}

impl Voulu {
    /// Intensité de 0 à 1.
    pub fn k(&self) -> f32 {
        1.0 - self.sombre.min(100) as f32 / 100.0
    }
}

impl Voulu {
    fn pour(&self, cle: &str) -> Option<&Demande> {
        self.appareils.iter().find(|(c, _)| c == cle).map(|(_, d)| d).or(self.tout.as_ref())
    }
}

/// Un appareil vu par l'interface.
#[derive(Clone, Debug, PartialEq)]
pub struct Vue {
    pub cle: String,
    pub nom: String,
    pub genre: i32,
    pub zones: Vec<sdk::Zone>,
    pub modes: Vec<String>,
    pub actif: String,
}

#[derive(Clone, Debug, Default)]
pub struct Etat {
    pub connecte: bool,
    pub message: String,
    pub appareils: Vec<Vue>,
}

enum Msg {
    Voulu(Voulu),
    /// bouton « Relire » : OpenRGB et les lampes de Windows
    Relire,
    /// nouvel essai de connexion (sans relire les lampes)
    Essai,
    Fin,
    /// le serveur signale une nouvelle liste (génération de la connexion)
    Liste(u32),
    Perdu(u32),
}

pub struct Lien {
    tx: Sender<Msg>,
    pub etat: Arc<Mutex<Etat>>,
    fil: Option<std::thread::JoinHandle<()>>,
}

pub struct Options {
    pub port: u16,
    /// tâche planifiée à lancer si le serveur manque (`None` : jamais, essais)
    pub tache: Option<String>,
    pub lampes: bool,
    /// pompe AORUS WATERFORCE X (pilote maison, HID)
    pub pompe: bool,
    /// appelé quand l'état change (réveille l'interface)
    pub signal: fn(),
}

impl Lien {
    pub fn demarrer(o: Options) -> Lien {
        let (tx, rx) = mpsc::channel();
        let etat = Arc::new(Mutex::new(Etat { message: socle::tr!("Recherche d'OpenRGB…").into(), ..Default::default() }));
        let (t2, e2) = (tx.clone(), etat.clone());
        let fil = std::thread::Builder::new().name("led".into()).spawn(move || Fil::new(o, t2, e2).boucle(rx)).ok();
        let _ = tx.send(Msg::Essai);
        Lien { tx, etat, fil }
    }
    pub fn envoyer(&self, v: Voulu) {
        let _ = self.tx.send(Msg::Voulu(v));
    }
    pub fn relire(&self) {
        let _ = self.tx.send(Msg::Relire);
    }
    /// Finit d'appliquer ce qui a été envoyé, puis s'arrête.
    pub fn arreter(&mut self) {
        let _ = self.tx.send(Msg::Fin);
        if let Some(f) = self.fil.take() {
            let _ = f.join();
        }
    }
}

struct Cnx {
    s: TcpStream,
    rep: Receiver<(u32, Vec<u8>)>,
    appareils: Vec<Appareil>,
}

impl Drop for Cnx {
    fn drop(&mut self) {
        // le fil de lecture sort de son `read`
        let _ = self.s.shutdown(std::net::Shutdown::Both);
    }
}

impl Cnx {
    fn demander(&mut self, dev: u32, id: u32, data: &[u8]) -> Result<Vec<u8>, String> {
        self.demander_en(dev, id, data, Duration::from_secs(5))
    }

    fn demander_en(&mut self, dev: u32, id: u32, data: &[u8], delai: Duration) -> Result<Vec<u8>, String> {
        sdk::ecrire(&mut self.s, dev, id, data).map_err(|e| e.to_string())?;
        loop {
            match self.rep.recv_timeout(delai) {
                Ok((i, d)) if i == id => return Ok(d),
                Ok(_) => {}
                Err(_) => return Err(socle::tr!("OpenRGB ne répond pas").into()),
            }
        }
    }

    fn appareil(&mut self, i: usize) -> Result<Appareil, String> {
        self.demander(i as u32, sdk::DONNEES, &sdk::PROTO.to_le_bytes()).and_then(|d| sdk::lire_appareil(&d))
    }

    fn relire(&mut self) -> Result<(), String> {
        let d = self.demander(0, sdk::COMPTE, &[])?;
        let n = u32::from_le_bytes(d.get(..4).ok_or("réponse vide")?.try_into().unwrap());
        self.appareils = (0..n.min(256) as usize).map(|i| self.appareil(i)).collect::<Result<_, _>>()?;
        Ok(())
    }
}

struct Fil {
    o: Options,
    tx: Sender<Msg>,
    etat: Arc<Mutex<Etat>>,
    cnx: Option<Cnx>,
    generation: u32,
    voulu: Voulu,
    /// état de chaque appareil avant le premier changement du Centre
    origine: HashMap<String, Appareil>,
    /// dernière demande écrite par appareil, avec son assombrissement (on n'écrit que ce qui change)
    envoye: HashMap<String, (Demande, u8)>,
    tache_lancee: Option<Instant>,
    /// essais toutes les 3 s jusqu'à cet instant (tâche lancée, service qui démarre)
    court: Option<Instant>,
    lampes: Lampes,
    pompe: Option<super::waterforce::Pompe>,
    message: String,
}

impl Fil {
    fn new(o: Options, tx: Sender<Msg>, etat: Arc<Mutex<Etat>>) -> Fil {
        Fil { lampes: Lampes::default(), pompe: None, o, tx, etat, cnx: None, generation: 0, voulu: Voulu::default(), origine: HashMap::new(), envoye: HashMap::new(), tache_lancee: None, court: None, message: String::new() }
    }

    fn boucle(mut self, rx: Receiver<Msg>) {
        if self.o.lampes {
            self.lampes = Lampes::ouvrir();
        }
        if self.o.pompe {
            self.pompe = super::waterforce::Pompe::ouvrir();
        }
        loop {
            let m = if self.cnx.is_some() {
                rx.recv().ok()
            } else {
                let d = if self.court.is_some_and(|t| t > Instant::now()) { 3 } else { 60 };
                match rx.recv_timeout(Duration::from_secs(d)) {
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => Some(Msg::Essai),
                    Err(RecvTimeoutError::Disconnected) => None,
                }
            };
            match m {
                None => break,
                Some(Msg::Voulu(v)) => {
                    if v == self.voulu {
                        continue;
                    }
                    self.voulu = v;
                }
                // l'état final a été envoyé juste avant (`Module::quitter`) : attendre qu'OpenRGB
                // l'ait traité (une réponse par appareil passe par la même file), au plus ~1 s chacun
                Some(Msg::Fin) => {
                    if let Some(c) = self.cnx.as_mut() {
                        for i in 0..c.appareils.len() {
                            if c.demander_en(i as u32, sdk::DONNEES, &sdk::PROTO.to_le_bytes(), Duration::from_secs(1)).is_err() {
                                break;
                            }
                        }
                    }
                    break;
                }
                Some(Msg::Perdu(g)) if g == self.generation => {
                    self.cnx = None;
                    self.message = socle::tr!("Connexion à OpenRGB perdue, nouvel essai dans 60 s").into();
                }
                Some(Msg::Liste(g)) if g == self.generation => {
                    self.envoye.clear();
                    if let Some(c) = self.cnx.as_mut()
                        && let Err(e) = c.relire() {
                            self.cnx = None;
                            self.message = e;
                        }
                }
                Some(Msg::Liste(_) | Msg::Perdu(_)) => continue,
                Some(m @ (Msg::Relire | Msg::Essai)) => {
                    if self.o.lampes && matches!(m, Msg::Relire) {
                        self.lampes = Lampes::ouvrir();
                    }
                    if self.o.pompe && matches!(m, Msg::Relire) {
                        self.pompe = super::waterforce::Pompe::ouvrir();
                    }
                    self.envoye.clear();
                    match self.cnx.as_mut() {
                        Some(c) => {
                            if let Err(e) = c.relire() {
                                self.cnx = None;
                                self.message = e;
                            }
                        }
                        None => self.connecter(),
                    }
                }
            }
            self.appliquer();
            self.publier();
        }
    }

    fn connecter(&mut self) {
        match self.ouvrir() {
            Ok(c) => {
                self.cnx = Some(c);
                self.message.clear();
            }
            Err((personne, e)) => {
                let (service, lance) = if personne && self.o.tache.is_some() { (service_openrgb(), openrgb_lance()) } else { (None, false) };
                let recent = self.tache_lancee.is_some_and(|t| t.elapsed() < Duration::from_secs(600));
                match (suite(personne, service, lance, recent), self.o.tache.clone()) {
                    (Suite::Attendre, _) => {
                        self.court = Some(Instant::now() + Duration::from_secs(10));
                        self.message = socle::tr!("OpenRGB démarre…").into();
                    }
                    (Suite::Lancer, Some(t)) => {
                        self.tache_lancee = Some(Instant::now());
                        self.court = Some(Instant::now() + Duration::from_secs(90));
                        self.message = if lancer_tache(&t) { socle::tr!("OpenRGB lancé, connexion…").into() } else { socle::tr!("Tâche « {t} » introuvable : OpenRGB n'est pas lancé", t = t) };
                    }
                    _ => self.message = socle::tr!("OpenRGB indisponible ({e}) : nouvel essai dans 60 s", e = e),
                }
            }
        }
    }

    /// Erreur : (personne n'écoute sur le port, texte).
    fn ouvrir(&mut self) -> Result<Cnx, (bool, String)> {
        let s = TcpStream::connect_timeout(&([127, 0, 0, 1], self.o.port).into(), Duration::from_secs(1)).map_err(|e| (true, e.to_string()))?;
        self.poignee(s).map_err(|e| (false, e))
    }

    fn poignee(&mut self, s: TcpStream) -> Result<Cnx, String> {
        let _ = s.set_nodelay(true);
        let _ = s.set_write_timeout(Some(Duration::from_secs(3)));
        self.generation += 1;
        let g = self.generation;
        let (rtx, rep) = mpsc::channel();
        let mut r = s.try_clone().map_err(|e| e.to_string())?;
        let tx = self.tx.clone();
        std::thread::Builder::new()
            .name("led-lecture".into())
            .spawn(move || {
                loop {
                    match sdk::lire_paquet(&mut r) {
                        Ok((_, sdk::LISTE_CHANGEE, _)) => drop(tx.send(Msg::Liste(g))),
                        Ok((_, id, d)) => {
                            if rtx.send((id, d)).is_err() {
                                break;
                            }
                        }
                        Err(_) => {
                            let _ = tx.send(Msg::Perdu(g));
                            break;
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let mut c = Cnx { s, rep, appareils: vec![] };
        let v = c.demander(0, sdk::VERSION, &sdk::PROTO.to_le_bytes())?;
        if v.get(..4).is_none_or(|v| u32::from_le_bytes(v.try_into().unwrap()) < sdk::PROTO) {
            return Err(socle::tr!("OpenRGB trop ancien (il faut la 0.7 ou plus)").into());
        }
        sdk::ecrire(&mut c.s, 0, sdk::NOM_CLIENT, b"Control\0").map_err(|e| e.to_string())?;
        c.relire()?;
        Ok(c)
    }

    fn appliquer(&mut self) {
        self.lampes.appliquer(&self.voulu, &self.couverts());
        // pompe débranchée ou refus : lâchée jusqu'au prochain « Relire »
        if self.pompe.as_mut().is_some_and(|p| !p.appliquer(&self.voulu)) {
            self.pompe = None;
        }
        let Some(c) = self.cnx.as_mut() else { return };
        let mut erreur = None;
        for i in 0..c.appareils.len() {
            let cle = c.appareils[i].cle();
            // tailles des zones d'abord (en-têtes ARGB) : l'appareil est relu ensuite
            let tailles: Vec<(usize, u32)> = c.appareils[i].zones.iter().enumerate().filter_map(|(z, zone)| self.voulu.tailles.iter().find(|(a, n, _)| *a == cle && *n == zone.nom).map(|t| (z, t.2.clamp(zone.min, zone.max))).filter(|&(_, n)| n != zone.leds && zone.min < zone.max)).collect();
            if !tailles.is_empty() {
                let r = tailles.iter().try_for_each(|&(z, n)| sdk::ecrire(&mut c.s, i as u32, sdk::TAILLE_ZONE, &sdk::taille_data(z, n)).map_err(|e| e.to_string())).and_then(|_| c.appareil(i));
                match r {
                    Ok(a) => c.appareils[i] = a,
                    Err(e) => {
                        erreur = Some(e);
                        break;
                    }
                }
                self.envoye.remove(&cle);
            }
            let d = match self.voulu.pour(&cle) {
                Some(d) => d.clone(),
                None if self.origine.contains_key(&cle) => Demande::Origine(self.voulu.secours),
                None => continue,
            };
            let sombre = if matches!(d, Demande::Origine(_)) { 0 } else { self.voulu.sombre };
            if self.envoye.get(&cle).is_some_and(|e| e.0 == d && e.1 == sombre) {
                continue;
            }
            let origine = matches!(d, Demande::Origine(_));
            if !origine && !self.origine.contains_key(&cle) {
                // état d'origine relu juste avant le premier changement (l'utilisateur a pu
                // toucher à OpenRGB depuis la connexion)
                match c.appareil(i) {
                    Ok(a) => c.appareils[i] = a,
                    Err(e) => {
                        erreur = Some(e);
                        break;
                    }
                }
                self.origine.insert(cle.clone(), c.appareils[i].clone());
            }
            let p = sdk::plan(&mut c.appareils[i], &d, self.origine.get(&cle), self.voulu.k());
            if origine {
                self.origine.remove(&cle);
                self.envoye.remove(&cle);
            } else {
                self.envoye.insert(cle, (d, sombre));
            }
            if let Some(e) = p.iter().find_map(|(id, data)| sdk::ecrire(&mut c.s, i as u32, *id, data).err()) {
                erreur = Some(e.to_string());
                break;
            }
        }
        if let Some(e) = erreur {
            self.cnx = None;
            self.message = e;
        }
    }

    /// Emplacements des appareils d'OpenRGB (pour ne pas doubler une lampe de Windows).
    fn couverts(&self) -> Vec<String> {
        self.cnx.as_ref().map(|c| c.appareils.iter().map(|a| a.location.to_uppercase()).collect()).unwrap_or_default()
    }

    fn publier(&self) {
        let mut e = Etat { connecte: self.cnx.is_some(), message: self.message.clone(), appareils: vec![] };
        if let Some(c) = &self.cnx {
            e.appareils = c.appareils.iter().map(|a| Vue { cle: a.cle(), nom: a.nom.clone(), genre: a.genre, zones: a.zones.clone(), modes: a.modes.iter().map(|m| m.nom.clone()).collect(), actif: a.modes.get(a.actif.max(0) as usize).map(|m| m.nom.clone()).unwrap_or_default() }).collect();
        }
        e.appareils.extend(self.lampes.vues(&self.couverts()));
        if self.pompe.is_some() {
            e.appareils.push(super::waterforce::Pompe::vue());
        }
        if let Ok(mut m) = self.etat.lock() {
            *m = e;
        }
        (self.o.signal)();
    }
}

#[derive(Debug, PartialEq)]
enum Suite {
    /// réessayer dans 3 s
    Attendre,
    Lancer,
    /// réessayer dans 60 s
    Rien,
}

/// Que faire quand la connexion échoue. `personne` : rien n'écoute sur le port (sinon c'est un
/// serveur qui répond mal : le relancer n'aiderait pas). Jamais un deuxième OpenRGB : pas si
/// le service démarre ou tourne, ni si un `OpenRGB.exe` est déjà lancé, ni deux fois en 10 min.
fn suite(personne: bool, service: Option<u32>, openrgb_lance: bool, lance_recemment: bool) -> Suite {
    match (personne, service) {
        (false, _) => Suite::Rien,
        (true, Some(SERVICE_START_PENDING)) => Suite::Attendre,
        (true, Some(SERVICE_RUNNING)) => Suite::Rien,
        _ if openrgb_lance || lance_recemment => Suite::Rien,
        _ => Suite::Lancer,
    }
}

/// Un `OpenRGB.exe` tourne-t-il (service, tâche, interface) ?
fn openrgb_lance() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    // SAFETY : instantané fermé ici, structure locale de taille indiquée
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if h == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut trouve = false;
        let mut ok = Process32FirstW(h, &mut e) != 0;
        while ok && !trouve {
            let n = String::from_utf16_lossy(&e.szExeFile[..e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0)]);
            trouve = n.eq_ignore_ascii_case("OpenRGB.exe");
            ok = Process32NextW(h, &mut e) != 0;
        }
        CloseHandle(h);
        trouve
    }
}

const SERVICE_START_PENDING: u32 = 2;
const SERVICE_RUNNING: u32 = 4;

/// État du service « OpenRGB » (posé par l'installeur, option « service »), s'il existe.
fn service_openrgb() -> Option<u32> {
    use windows_sys::Win32::System::Services::*;
    let nom: Vec<u16> = "OpenRGB\0".encode_utf16().collect();
    // SAFETY : poignées ouvertes et fermées ici, structure de sortie locale
    unsafe {
        let m = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT);
        if m.is_null() {
            return None;
        }
        let s = OpenServiceW(m, nom.as_ptr(), SERVICE_QUERY_STATUS);
        let mut st: SERVICE_STATUS = std::mem::zeroed();
        let r = (!s.is_null() && QueryServiceStatus(s, &mut st) != 0).then_some(st.dwCurrentState);
        if !s.is_null() {
            CloseServiceHandle(s);
        }
        CloseServiceHandle(m);
        r
    }
}

/// `schtasks /run` : la tâche a été créée une fois en administrateur, la lancer n'en demande pas.
fn lancer_tache(nom: &str) -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("schtasks.exe").args(["/run", "/tn", nom]).creation_flags(0x0800_0000).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::super::sdk::faux::*;
    use super::*;

    fn rien() {}

    fn attendre(l: &Lien, f: impl Fn(&Etat) -> bool) -> Etat {
        for _ in 0..200 {
            let e = l.etat.lock().unwrap().clone();
            if f(&e) {
                return e;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("délai dépassé : {:?}", l.etat.lock().unwrap());
    }

    fn ids(r: &Recus) -> Vec<(u32, u32)> {
        r.lock().unwrap().iter().map(|(d, i, _)| (*d, *i)).collect()
    }

    #[test]
    fn connexion_couleur_retour_et_reconnexion() {
        let (port, recus, servis, courant) = serveur(vec![ram(), clavier()]);
        let mut l = Lien::demarrer(Options { port, tache: None, lampes: false, pompe: false, signal: rien });
        let e = attendre(&l, |e| e.connecte && e.appareils.len() == 2);
        assert_eq!(e.appareils[0].modes, ["Direct", "Static", "Rainbow Wave", "Off"]);
        assert_eq!(e.appareils[0].actif, "Static");
        assert_eq!((e.appareils[1].zones[0].nom.as_str(), e.appareils[1].zones[0].leds, e.appareils[1].zones[1].max), ("Touches", 3, 100));
        assert_eq!(ids(&recus)[..4], [(0, sdk::VERSION), (0, sdk::NOM_CLIENT), (0, sdk::COMPTE), (0, sdk::DONNEES)]);
        // rien de voulu : aucune écriture
        let avant = recus.lock().unwrap().len();
        l.envoyer(Voulu::default());
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(recus.lock().unwrap().len(), avant);
        // tout éteint, clavier en rouge
        recus.lock().unwrap().clear();
        l.envoyer(Voulu { tout: Some(Demande::Eteint), appareils: vec![(clavier().cle(), Demande::Couleur([255, 0, 0]))], secours: [0; 3], ..Default::default() });
        attendre(&l, |e| e.appareils[0].actif == "Off");
        // chaque appareil est relu juste avant son premier changement (état d'origine frais)
        assert_eq!(ids(&recus), [(0, sdk::DONNEES), (0, sdk::MAJ_MODE), (1, sdk::DONNEES), (1, sdk::MAJ_MODE), (1, sdk::MAJ_LEDS)]);
        assert_eq!(recus.lock().unwrap()[4].2, sdk::leds_data(&[0xFF; 3]));
        // la même demande n'est pas réécrite
        recus.lock().unwrap().clear();
        l.envoyer(Voulu { tout: Some(Demande::Eteint), appareils: vec![(clavier().cle(), Demande::Couleur([255, 0, 0]))], secours: [1; 3], ..Default::default() });
        std::thread::sleep(Duration::from_millis(100));
        assert!(recus.lock().unwrap().is_empty());
        // fin de l'effet : chaque appareil revient à son état d'avant
        recus.lock().unwrap().clear();
        l.envoyer(Voulu::default());
        attendre(&l, |e| e.appareils[0].actif == "Static");
        assert_eq!(ids(&recus), [(0, sdk::MAJ_MODE), (1, sdk::MAJ_MODE), (1, sdk::MAJ_LEDS)]);
        assert_eq!(recus.lock().unwrap()[2].2, sdk::leds_data(&clavier().couleurs));
        // nouvelle liste annoncée par le serveur : relue, l'état voulu y est appliqué
        // zone D_LED1 du clavier réglée à 30 : redimensionnée, relue, puis coloriée en entier
        recus.lock().unwrap().clear();
        l.envoyer(Voulu { tout: Some(Demande::Couleur([0, 0, 255])), appareils: vec![], secours: [0; 3], tailles: vec![(clavier().cle(), "D_LED1".into(), 30)], sombre: 0 });
        attendre(&l, |e| e.appareils[1].zones[1].leds == 30);
        let r = recus.lock().unwrap().clone();
        let i = r.iter().position(|x| x.0 == 1 && x.1 == sdk::TAILLE_ZONE).unwrap();
        assert_eq!(r[i].2, sdk::taille_data(1, 30));
        assert_eq!(r[i + 1].1, sdk::DONNEES);
        assert_eq!(r.iter().rev().find(|x| x.0 == 1 && x.1 == sdk::MAJ_LEDS).unwrap().2, sdk::leds_data(&[0xFF0000; 33]));
        servis.lock().unwrap().push(ram());
        let mut s = courant.lock().unwrap().as_ref().unwrap().try_clone().unwrap();
        std::io::Write::write_all(&mut s, &sdk::paquet(0, sdk::LISTE_CHANGEE, &[])).unwrap();
        attendre(&l, |e| e.appareils.len() == 3);
        // serveur coupé : déconnecté, puis reconnexion à la demande
        s.shutdown(std::net::Shutdown::Both).unwrap();
        attendre(&l, |e| !e.connecte);
        l.relire();
        attendre(&l, |e| e.connecte);
        l.arreter();
    }

    /// Le seul essai sur le vrai PC : lire la liste (OpenRGB et Windows), sans rien écrire.
    /// `cargo test lecture_reelle -- --ignored --nocapture`
    #[test]
    #[ignore = "lit le vrai serveur OpenRGB (lecture seule)"]
    fn lecture_reelle() {
        let (tx, _rx) = mpsc::channel();
        let mut f = Fil::new(Options { port: 6742, tache: None, lampes: false, pompe: false, signal: rien }, tx, Default::default());
        let c = f.ouvrir().expect("serveur OpenRGB");
        for a in &c.appareils {
            let modes: Vec<&str> = a.modes.iter().map(|m| m.nom.as_str()).collect();
            let zones: Vec<String> = a.zones.iter().map(|z| format!("{} ({}, {}..{})", z.nom, z.leds, z.min, z.max)).collect();
            println!("[{}] {} | {} | {} | mode {} | zones {} | modes {}", a.genre, a.nom, a.vendeur, a.location, modes.get(a.actif.max(0) as usize).unwrap_or(&"?"), zones.join(", "), modes.join(", "));
            let m = a.modes.get(a.actif.max(0) as usize);
            println!("    couleurs des LED {:06X?} | mode : couleurs {:06X?}, mode_couleur {:?}", &a.couleurs[..a.couleurs.len().min(4)], m.map(|m| &m.couleurs), m.map(|m| m.mode_couleur));
        }
        let sel = windows::Devices::Lights::LampArray::GetDeviceSelector().unwrap();
        println!("éclairage dynamique : {:?}", windows::Devices::Enumeration::DeviceInformation::FindAllAsyncAqsFilter(&sel).and_then(|a| a.join()).map(|c| c.Size()));
        for v in Lampes::ouvrir().vues(&[]) {
            println!("[Windows] {}", v.nom);
        }
    }

    /// Essai réel autorisé (10/12/2026) : D_LED1 et D_LED2 de la carte mère à 30 LED, couleur
    /// douce sur la carte mère seule pendant 10 s. Le Centre relancé remet ensuite son état.
    /// `cargo test essai_dled -- --ignored --nocapture`
    #[test]
    #[ignore = "écrit sur la carte mère (essai autorisé une fois)"]
    fn essai_dled() {
        let (tx, _rx) = mpsc::channel();
        let mut f = Fil::new(Options { port: 6742, tache: None, lampes: false, pompe: false, signal: rien }, tx, Default::default());
        let cle = f.ouvrir().expect("serveur").appareils.iter().find(|a| a.zones.iter().any(|z| z.nom == "D_LED1")).expect("carte mère").cle();
        let mut l = Lien::demarrer(Options { port: 6742, tache: None, lampes: false, pompe: false, signal: rien });
        attendre(&l, |e| e.connecte);
        let tailles = ["D_LED1", "D_LED2"].map(|z| (cle.clone(), z.to_string(), 30)).to_vec();
        l.envoyer(Voulu { appareils: vec![(cle.clone(), Demande::Couleur([60, 40, 20]))], tailles, ..Default::default() });
        let e = attendre(&l, |e| e.appareils.iter().any(|a| a.cle == cle && a.zones.iter().filter(|z| z.nom.starts_with("D_LED")).all(|z| z.leds == 30)));
        let a = e.appareils.iter().find(|a| a.cle == cle).unwrap();
        println!("{} : mode {} ; zones {:?}", a.nom, a.actif, a.zones.iter().map(|z| (z.nom.as_str(), z.leds)).collect::<Vec<_>>());
        std::thread::sleep(Duration::from_secs(10));
        l.arreter();
    }

    /// Essai réel, sur demande, l'utilisateur regardant : couleur douce sur une cible seule
    /// (`CENTRE_ESSAI=ram` ou `cm`) pendant 15 s, puis l'état relu juste avant est rendu.
    /// `cargo test essai_cible -- --ignored --nocapture`
    #[test]
    #[ignore = "écrit sur la RAM ou la carte mère (essai demandé)"]
    fn essai_cible() {
        let genre = match std::env::var("CENTRE_ESSAI").as_deref() {
            Ok("ram") => 1,
            Ok("cm") => 0,
            _ => panic!("CENTRE_ESSAI=ram|cm"),
        };
        let (tx, _rx) = mpsc::channel();
        let mut f = Fil::new(Options { port: 6742, tache: None, lampes: false, pompe: false, signal: rien }, tx, Default::default());
        let mut c = f.ouvrir().expect("serveur");
        let cibles: Vec<usize> = (0..c.appareils.len()).filter(|&i| c.appareils[i].genre == genre).collect();
        let avant: Vec<Appareil> = cibles.iter().map(|&i| c.appareils[i].clone()).collect();
        for (&i, o) in cibles.iter().zip(&avant) {
            let p = sdk::plan(&mut c.appareils[i], &Demande::Couleur([90, 45, 0]), None, 1.0);
            println!("{} : {:?}", o.nom, p.iter().map(|x| x.0).collect::<Vec<_>>());
            p.iter().for_each(|(id, d)| sdk::ecrire(&mut c.s, i as u32, *id, d).unwrap());
        }
        std::thread::sleep(Duration::from_secs(15));
        for (&i, o) in cibles.iter().zip(&avant) {
            sdk::plan(&mut c.appareils[i], &Demande::Origine([0, 0, 0]), Some(o), 1.0).iter().for_each(|(id, d)| sdk::ecrire(&mut c.s, i as u32, *id, d).unwrap());
            c.appareil(i).unwrap();
        }
    }

    #[test]
    fn jamais_deux_openrgb() {
        // service qui démarre : attendre ; service lancé ou OpenRGB.exe déjà là : ne rien lancer
        assert_eq!(suite(true, Some(SERVICE_START_PENDING), true, false), Suite::Attendre);
        assert_eq!(suite(true, Some(SERVICE_RUNNING), false, false), Suite::Rien);
        assert_eq!(suite(true, None, true, false), Suite::Rien);
        assert_eq!(suite(true, Some(1), false, true), Suite::Rien, "déjà lancée il y a moins de 10 min");
        // un serveur qui répond mal : la tâche n'y changerait rien
        assert_eq!(suite(false, None, false, false), Suite::Rien);
        // personne : service absent ou arrêté (1), rien de lancé
        assert_eq!(suite(true, None, false, false), Suite::Lancer);
        assert_eq!(suite(true, Some(1), false, false), Suite::Lancer);
    }

    #[test]
    fn serveur_absent_sans_tache() {
        let p = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut l = Lien::demarrer(Options { port: p, tache: None, lampes: false, pompe: false, signal: rien });
        let e = attendre(&l, |e| e.message.contains("indisponible"));
        assert!(!e.connecte);
        l.arreter();
    }
}
