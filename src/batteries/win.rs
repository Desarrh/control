//! Lecture de ce que Windows sait déjà : propriétés des nœuds Bluetooth (gestionnaire de
//! configuration, `cfgmgr32`) et niveau des manettes (XInput). Aucun accès radio.

use super::{Appareil, Charge, Genre};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
use windows_sys::Win32::Foundation::{DEVPROPKEY, ERROR_SUCCESS};
use windows_sys::Win32::UI::Input::XboxController::*;
use windows_sys::core::GUID;

/// Entre deux lectures, sans événement.
const PERIODE: Duration = Duration::from_secs(300);
/// Après une connexion : une première lecture, puis une autre quand la vraie valeur est arrivée.
const APRES: [Duration; 2] = [Duration::from_secs(8), Duration::from_secs(75)];

const fn cle(g: u128, pid: u32) -> DEVPROPKEY {
    DEVPROPKEY { fmtid: GUID::from_u128(g), pid }
}
/// Pourcentage (octet) posé par les pilotes mains libres (HFP) et BLE de Windows.
const BATTERIE: DEVPROPKEY = cle(0x104EA319_6EE2_4701_BD47_8DDBF425BBE5, 2);
const CONNECTE: DEVPROPKEY = cle(0x83DA6326_97A6_4088_9453_A1923F573B29, 15);
const CLASSE_BT: DEVPROPKEY = cle(0x2BD67D8B_8BEB_48D5_87E0_6CDA3428040A, 10);
const CONTENEUR: DEVPROPKEY = cle(0x8C7ED206_3F8A_4827_B3AB_AE9E1FAEFC6C, 2);
const NOM: DEVPROPKEY = cle(0xA45C254E_DF1C_4EFD_8020_67D146A850E0, 14);
const MATERIEL: DEVPROPKEY = cle(0xA45C254E_DF1C_4EFD_8020_67D146A850E0, 3);

static REVEIL: Mutex<Option<Sender<()>>> = Mutex::new(None);

/// Un appareil vient peut-être de se connecter ou de partir : relire bientôt.
pub fn reveiller() {
    if let Ok(g) = REVEIL.lock()
        && let Some(tx) = g.as_ref() {
            let _ = tx.send(());
        }
}

unsafe extern "system" fn notif(_h: HCMNOTIFICATION, _c: *const core::ffi::c_void, _a: CM_NOTIFY_ACTION, _d: *const CM_NOTIFY_EVENT_DATA, _n: u32) -> u32 {
    reveiller();
    ERROR_SUCCESS
}

pub fn demarrer() -> Receiver<Vec<Appareil>> {
    let (tx, rx) = channel();
    let (rtx, rrx) = channel();
    if let Ok(mut g) = REVEIL.lock() {
        *g = Some(rtx);
    }
    let _ = std::thread::Builder::new().name("batteries".into()).spawn(move || {
        abonner();
        boucle(&rrx, || {
            let envoye = tx.send(lire()).is_ok();
            crate::tray::send(crate::tray::Event::Batteries);
            envoye
        });
    });
    rx
}

/// Souris, claviers et manettes : leur interface HID apparaît à la connexion (les casques passent
/// par la veille audio, voir `main.rs`). Abonnement gardé jusqu'à la fin du processus.
fn abonner() {
    // GUID_DEVINTERFACE_HID
    const HID: GUID = GUID::from_u128(0x4D1E55B2_F16F_11CF_88CB_001111000030);
    let mut f = CM_NOTIFY_FILTER { cbSize: size_of::<CM_NOTIFY_FILTER>() as u32, FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, ..Default::default() };
    f.u.DeviceInterface.ClassGuid = HID;
    let mut h: HCMNOTIFICATION = Default::default();
    // SAFETY : filtre complet, rappel sans contexte qui ne fait qu'envoyer dans un canal
    unsafe { CM_Register_Notification(&f, std::ptr::null(), Some(notif), &mut h) };
}

/// Dort entre deux lectures ; une rafale d'événements ne donne que les deux lectures de `APRES`.
fn boucle(rx: &Receiver<()>, mut lecture: impl FnMut() -> bool) {
    let mut prevues: Vec<Instant> = vec![];
    while lecture() {
        let fin = Instant::now() + PERIODE;
        loop {
            let now = Instant::now();
            let cible = prevues.iter().copied().min().unwrap_or(fin).min(fin);
            if now >= cible {
                prevues.retain(|p| *p > now);
                break;
            }
            match rx.recv_timeout(cible - now) {
                Ok(()) => prevues = APRES.iter().map(|d| Instant::now() + *d).collect(),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

// --- gestionnaire de configuration -----------------------------------------------------------

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn textes(b: &[u16]) -> Vec<String> {
    b.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}

/// Nœuds présents d'un énumérateur (`BTHENUM`, `BTHLE`…).
fn noeuds(enumerateur: &str) -> Vec<String> {
    let f = wide(enumerateur);
    let drapeaux = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    let mut n = 0;
    // SAFETY : la taille passée est celle du tampon
    unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut n, f.as_ptr(), drapeaux) != CR_SUCCESS || n == 0 {
            return vec![];
        }
        let mut b = vec![0u16; n as usize + 64];
        if CM_Get_Device_ID_ListW(f.as_ptr(), b.as_mut_ptr(), b.len() as u32, drapeaux) != CR_SUCCESS {
            return vec![];
        }
        textes(&b)
    }
}

fn localiser(id: &str) -> Option<u32> {
    let (w, mut d) = (wide(id), 0);
    // SAFETY : chaîne terminée par zéro
    (unsafe { CM_Locate_DevNodeW(&mut d, w.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) } == CR_SUCCESS).then_some(d)
}

fn prop(d: u32, k: &DEVPROPKEY) -> Option<Vec<u8>> {
    let mut b = vec![0u8; 4096];
    let (mut t, mut n) = (0, b.len() as u32);
    // SAFETY : `n` est la taille du tampon
    let r = unsafe { CM_Get_DevNode_PropertyW(d, k, &mut t, b.as_mut_ptr(), &mut n, 0) };
    if r != CR_SUCCESS || t == 0 || n == 0 {
        return None;
    }
    b.truncate(n as usize);
    Some(b)
}

fn prop_textes(d: u32, k: &DEVPROPKEY) -> Vec<String> {
    let b = prop(d, k).unwrap_or_default();
    textes(&b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
}

/// Un nœud Windows, réduit à ce qui sert ici.
#[derive(Clone, Debug, Default)]
struct Noeud {
    id: String,
    conteneur: Vec<u8>,
    nom: String,
    /// identifiants de matériel (services Bluetooth, usages HID)
    materiel: String,
    pct: Option<u8>,
    connecte: bool,
    classe_bt: u32,
}

fn lire_noeud(id: String) -> Option<Noeud> {
    let d = localiser(&id)?;
    let mut n = Noeud {
        conteneur: prop(d, &CONTENEUR).unwrap_or_default(),
        materiel: prop_textes(d, &MATERIEL).join(" ").to_uppercase(),
        pct: prop(d, &BATTERIE).filter(|b| b.len() == 1).map(|b| b[0]).filter(|p| *p <= 100),
        ..Default::default()
    };
    if est_racine(&id) {
        n.nom = prop_textes(d, &NOM).pop().unwrap_or_default();
        n.connecte = prop(d, &CONNECTE).is_some_and(|b| b[0] != 0);
        n.classe_bt = prop(d, &CLASSE_BT).and_then(|b| Some(u32::from_le_bytes(b.get(..4)?.try_into().ok()?))).unwrap_or(0);
    }
    Some(Noeud { id, ..n })
}

/// Le nœud de l'appareil lui-même (pas un de ses services).
fn est_racine(id: &str) -> bool {
    let i = id.to_uppercase();
    i.starts_with("BTHENUM\\DEV_") || i.starts_with("BTHLE\\DEV_")
}

pub fn lire() -> Vec<Appareil> {
    let mut n: Vec<Noeud> = ["BTHENUM", "BTHLE", "BTHLEDevice", "BTHHFENUM"].iter().flat_map(|e| noeuds(e)).filter_map(lire_noeud).collect();
    if n.iter().any(|n| n.connecte) {
        n.extend(noeuds("HID").into_iter().filter_map(lire_noeud));
    }
    reunir(assembler(&n), &xinput())
}

/// Un appareil par conteneur (un casque a une dizaine de nœuds, la batterie est sur l'un d'eux).
fn assembler(n: &[Noeud]) -> Vec<Appareil> {
    let mut v: Vec<Appareil> = vec![];
    for r in n.iter().filter(|n| est_racine(&n.id)) {
        let conteneur = r.conteneur.len() == 16 && r.conteneur.iter().any(|b| *b != 0);
        let a_lui: Vec<&Noeud> = n.iter().filter(|x| x.id == r.id || (conteneur && x.conteneur == r.conteneur)).collect();
        let id = if conteneur { r.conteneur.iter().map(|b| format!("{b:02x}")).collect() } else { r.id.clone() };
        if let Some(d) = v.iter_mut().find(|a| a.id == id) {
            // même appareil vu en classique et en BLE
            d.connecte |= r.connecte;
            continue;
        }
        let nom = if r.nom.trim().is_empty() { socle::tr!("Appareil Bluetooth").to_string() } else { r.nom.trim().to_string() };
        let materiel = a_lui.iter().map(|x| x.materiel.as_str()).collect::<Vec<_>>().join(" ");
        v.push(Appareil { id, genre: genre(&materiel, r.classe_bt, &nom), nom, connecte: r.connecte, charge: a_lui.iter().find_map(|x| x.pct).map(Charge::Pct) });
    }
    v
}

/// Type d'après la classe Bluetooth, les usages HID et les services, puis le nom.
fn genre(materiel: &str, classe: u32, nom: &str) -> Genre {
    let nom = nom.to_lowercase();
    let a = |l: &[&str]| l.iter().any(|m| nom.contains(m));
    let hid = |u: &str| materiel.contains(&format!("HID_DEVICE_UP:0001_U:{u}"));
    let (majeure, mineure) = ((classe >> 8) & 0x1F, (classe >> 2) & 0x3F);
    if majeure == 2 {
        return Genre::Telephone;
    }
    if hid("0005") || hid("0004") || (majeure == 5 && matches!(mineure & 0xF, 1 | 2)) || a(&["controller", "gamepad", "manette", "xbox", "dualsense", "dualshock", "joy-con", "stadia"]) {
        return Genre::Manette;
    }
    if majeure == 4 || materiel.contains("0000110B-") || materiel.contains("0000111E-") {
        let enceinte = (majeure == 4 && matches!(mineure, 5 | 7 | 10)) || a(&["speaker", "enceinte", "soundbar", "boombox"]);
        return if enceinte { Genre::Enceinte } else { Genre::Casque };
    }
    let souris = hid("0002") || (majeure == 5 && mineure & 0x20 != 0);
    let clavier = hid("0006") || (majeure == 5 && mineure & 0x10 != 0);
    match (souris, clavier) {
        // une souris à boutons se déclare souvent aussi comme clavier
        (true, true) if a(&["key", "clavier"]) => Genre::Clavier,
        (true, _) => Genre::Souris,
        (_, true) => Genre::Clavier,
        _ if a(&["mouse", "souris"]) => Genre::Souris,
        _ => Genre::Autre,
    }
}

// --- manettes --------------------------------------------------------------------------------

/// Niveau (0 à 3) de chaque manette XInput sans fil ; les filaires n'ont rien à dire.
fn xinput() -> Vec<u8> {
    (0..4)
        .filter_map(|i| {
            let mut b = XINPUT_BATTERY_INFORMATION::default();
            // SAFETY : structure de sortie locale
            let r = unsafe { XInputGetBatteryInformation(i, BATTERY_DEVTYPE_GAMEPAD, &mut b) };
            (r == ERROR_SUCCESS && matches!(b.BatteryType, BATTERY_TYPE_ALKALINE | BATTERY_TYPE_NIMH)).then_some(b.BatteryLevel)
        })
        .collect()
}

/// Ajoute les manettes XInput. XInput ne dit pas laquelle est laquelle : avec autant de manettes
/// Bluetooth que de niveaux, ce sont les mêmes ; on ne complète que s'il n'y a pas de doute (une
/// seule de chaque côté) et on n'ajoute que celles en trop (adaptateur sans fil Xbox).
fn reunir(mut v: Vec<Appareil>, niveaux: &[u8]) -> Vec<Appareil> {
    let mut bt: Vec<&mut Appareil> = v.iter_mut().filter(|a| a.connecte && a.genre == Genre::Manette).collect();
    if let ([a], [n]) = (&mut bt[..], niveaux) {
        a.charge.get_or_insert(Charge::Niveau(*n));
    }
    let deja = bt.len();
    for (i, n) in niveaux.iter().enumerate().skip(deja) {
        v.push(Appareil { id: format!("xinput{i}"), nom: socle::tr!("Manette Xbox").into(), genre: Genre::Manette, connecte: true, charge: Some(Charge::Niveau(*n)) });
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(id: &str, c: u8, materiel: &str, pct: Option<u8>) -> Noeud {
        Noeud { id: id.into(), conteneur: vec![c; 16], materiel: materiel.into(), pct, ..Default::default() }
    }

    #[test]
    fn un_appareil_par_conteneur() {
        let casque = Noeud { nom: "Studio Headphones".into(), connecte: true, classe_bt: 0x240404, ..n(r"BTHENUM\Dev_001122334455\7&1", 1, "", None) };
        let souris = Noeud { nom: "Travel Mouse".into(), connecte: true, ..n(r"BTHLE\Dev_aabbccddeeff\8&1", 2, "", Some(12)) };
        let muet = Noeud { nom: "Desk Speaker".into(), connecte: true, classe_bt: 0x240414, ..n(r"BTHENUM\Dev_665544332211\7&1", 3, "", None) };
        let l = assembler(&[
            casque,
            n(r"BTHENUM\{0000110b-0000-1000-8000-00805f9b34fb}_x", 1, r"BTHENUM\{0000110B-0000", None),
            n(r"BTHENUM\{0000111e-0000-1000-8000-00805f9b34fb}_x", 1, r"BTHENUM\{0000111E-0000", Some(80)),
            souris,
            n(r"HID\{00001812-0000-1000-8000-00805f9b34fb}_x", 2, "HID_DEVICE_UP:0001_U:0002", None),
            muet,
        ]);
        let r: Vec<_> = l.iter().map(|a| (a.nom.as_str(), a.genre, a.connecte, a.charge)).collect();
        assert_eq!(r, [
            ("Studio Headphones", Genre::Casque, true, Some(Charge::Pct(80))),
            ("Travel Mouse", Genre::Souris, true, Some(Charge::Pct(12))),
            ("Desk Speaker", Genre::Enceinte, true, None),
        ]);
    }

    /// Sans conteneur (nul), deux appareils ne se mélangent pas.
    #[test]
    fn conteneur_nul() {
        let l = assembler(&[n(r"BTHLE\DEV_1\a", 0, "", Some(50)), n(r"BTHLE\DEV_2\a", 0, "", None)]);
        assert_eq!(l.iter().map(|a| a.charge).collect::<Vec<_>>(), [Some(Charge::Pct(50)), None]);
    }

    #[test]
    fn genres() {
        assert_eq!(genre("", 0x5A020C, "X"), Genre::Telephone);
        assert_eq!(genre("HID_DEVICE_UP:0001_U:0005", 0, "X"), Genre::Manette);
        assert_eq!(genre("", 0x002580, "X"), Genre::Souris);
        assert_eq!(genre("", 0x002540, "X"), Genre::Clavier);
        assert_eq!(genre("HID_DEVICE_UP:0001_U:0002 HID_DEVICE_UP:0001_U:0006", 0, "Slim Keyboard"), Genre::Clavier);
        assert_eq!(genre("HID_DEVICE_UP:0001_U:0002 HID_DEVICE_UP:0001_U:0006", 0, "M1"), Genre::Souris);
        assert_eq!(genre("", 0, "Truc"), Genre::Autre);
    }

    #[test]
    fn manettes_sans_doublon() {
        let m = |charge| Appareil { id: "a".into(), nom: "Game Controller".into(), genre: Genre::Manette, connecte: true, charge };
        // la manette Bluetooth et celle de XInput sont la même
        assert_eq!(reunir(vec![m(Some(Charge::Pct(55)))], &[2]), [m(Some(Charge::Pct(55)))]);
        assert_eq!(reunir(vec![m(None)], &[2]), [m(Some(Charge::Niveau(2)))]);
        // deux en XInput, une en Bluetooth : une de plus, sans deviner le niveau de la première
        let l = reunir(vec![m(None)], &[2, 0]);
        assert_eq!((l.len(), l[0].charge, l[1].charge), (2, None, Some(Charge::Niveau(0))));
        assert_eq!(reunir(vec![], &[3]).len(), 1);
    }

    /// Une rafale d'événements ne déclenche pas de lecture immédiate ; canal fermé : le fil s'arrête.
    #[test]
    fn boucle_sans_rafale() {
        let (tx, rx) = channel();
        for _ in 0..50 {
            tx.send(()).unwrap();
        }
        drop(tx);
        let mut lectures = 0;
        boucle(&rx, || {
            lectures += 1;
            true
        });
        assert_eq!(lectures, 1);
    }

    /// Lecture seule de la vraie machine, à la demande :
    /// `cargo test batteries_reelles -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn batteries_reelles() {
        let t = Instant::now();
        let l = lire();
        println!("{} appareils en {:?}", l.len(), t.elapsed());
        for a in l {
            println!("{} | {:?} | connecté : {} | {:?}", a.nom, a.genre, a.connecte, a.charge);
        }
        println!("XInput : {:?}", xinput());
    }
}
