//! Ping ICMP vers un hôte réglable (sans admin), sur son propre thread, toutes les 2 s.
//!
//! Ce qui est mesuré : l'aller-retour ICMP vers cet hôte, pas la latence du serveur de jeu.
//! La latence réelle d'une connexion TCP (estats) demande d'être admin, et les jeux en ligne
//! passent surtout par UDP, dont Windows ne mesure pas la latence.

use std::net::{Ipv4Addr, ToSocketAddrs};
use std::sync::{Condvar, Mutex};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use windows_sys::Win32::NetworkManagement::IpHelper::*;

/// Dernier aller-retour en ms ; `u32::MAX` = pas de réponse.
static RTT: AtomicU32 = AtomicU32::new(u32::MAX);
static HOTE: Mutex<String> = Mutex::new(String::new());
/// le HUD est visible et montre le ping ; sinon le fil dort
static ACTIF: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

pub fn activer(oui: bool) {
    if let Ok(mut a) = ACTIF.0.lock()
        && *a != oui {
            *a = oui;
            ACTIF.1.notify_all();
        }
}

pub fn dernier() -> Option<u32> {
    let v = RTT.load(Ordering::Relaxed);
    (v != u32::MAX).then_some(v)
}

pub fn regler_hote(h: &str) {
    if let Ok(mut g) = HOTE.lock() {
        *g = h.to_string();
    }
}

fn resoudre(h: &str) -> Option<Ipv4Addr> {
    if let Ok(ip) = h.parse() {
        return Some(ip);
    }
    (h, 0).to_socket_addrs().ok()?.find_map(|a| match a.ip() {
        std::net::IpAddr::V4(v) => Some(v),
        _ => None,
    })
}

/// Un aller-retour ICMP (délai 1 s).
pub fn une_fois(ip: Ipv4Addr) -> Option<u32> {
    unsafe {
        let h = IcmpCreateFile();
        if h.is_null() || h as isize == -1 {
            return None;
        }
        let data = *b"hud-ping";
        let mut rep = [0u8; size_of::<ICMP_ECHO_REPLY>() + 8 + 64];
        let n = IcmpSendEcho(h, u32::from_ne_bytes(ip.octets()), data.as_ptr() as _, data.len() as u16, std::ptr::null(), rep.as_mut_ptr() as _, rep.len() as u32, 1000);
        IcmpCloseHandle(h);
        let r = &*(rep.as_ptr() as *const ICMP_ECHO_REPLY);
        (n > 0 && r.Status == 0).then_some(r.RoundTripTime)
    }
}

/// Un ping toutes les 2 s tant que `activer(true)`, aucun réveil sinon.
pub fn demarrer() {
    std::thread::Builder::new()
        .name("ping".into())
        .spawn(move || {
            let mut cache: (String, Option<Ipv4Addr>) = (String::new(), None);
            loop {
                let Ok(a) = ACTIF.0.lock() else { return };
                let Ok(a) = ACTIF.1.wait_while(a, |a| !*a) else { return };
                drop(a);
                let h = HOTE.lock().map(|g| g.clone()).unwrap_or_default();
                if h != cache.0 || cache.1.is_none() {
                    cache = (h.clone(), resoudre(&h));
                }
                let v = cache.1.and_then(une_fois);
                RTT.store(v.unwrap_or(u32::MAX), Ordering::Relaxed);
                std::thread::sleep(Duration::from_secs(2));
            }
        })
        .ok();
}
