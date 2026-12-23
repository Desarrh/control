//! Images par seconde par ETW, comme PresentMon : on écoute les événements « Present » que
//! Windows publie déjà (DXGI, D3D9, et DxgKrnl pour Vulkan / OpenGL). Aucune injection, aucun
//! hook : le jeu n'est pas touché, c'est le système qui émet ces événements.
//!
//! Ouvrir une session ETW temps réel demande d'être administrateur (élevé) ou membre du groupe
//! « Utilisateurs du journal de performances » (S-1-5-32-559). Sinon : `Etat::Refuse`, et le
//! HUD s'affiche sans images par seconde.

use super::images::{self, Images};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Diagnostics::Etw::*;
use windows_sys::core::GUID;

const DXGI: GUID = GUID::from_u128(0xCA11C036_0102_4A2D_A6AD_F03CFED5D3C9);
const D3D9: GUID = GUID::from_u128(0x783ACA0A_790E_4D7F_8451_AA850511C6B9);
const DXGKRNL: GUID = GUID::from_u128(0x802EC45A_1E99_4B83_9920_87C98277BA9D);
const DXGI_PRESENT_START: u16 = 42;
const D3D9_PRESENT_START: u16 = 1;
const DXGK_PRESENT_HISTORY_START: u16 = 171;
const SESSION: &str = "HUD-presentations";
/// Au-delà, on jette les plus anciens (10 s à 400 i/s).
const MAX: usize = 4096;

#[derive(Default)]
struct Proc {
    /// Present_Start de DXGI ou D3D9 (prioritaires : un par appel Present du jeu).
    runtime: VecDeque<i64>,
    /// PresentHistory_Start de DxgKrnl : seule trace des jeux Vulkan / OpenGL.
    noyau: VecDeque<i64>,
}

static PRESENTS: Mutex<Option<HashMap<u32, Proc>>> = Mutex::new(None);
/// 0 démarrage, 1 actif, 2 refusé (droits), 3 autre erreur.
static ETAT: AtomicU32 = AtomicU32::new(0);
static CODE: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Etat {
    Demarrage,
    Actif,
    Refuse,
    Erreur(u32),
}

pub fn etat() -> Etat {
    match ETAT.load(Ordering::Relaxed) {
        0 => Etat::Demarrage,
        1 => Etat::Actif,
        2 => Etat::Refuse,
        _ => Etat::Erreur(CODE.load(Ordering::Relaxed)),
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Propriétés de session suivies du nom (exigé par l'API).
#[repr(C)]
struct Props {
    p: EVENT_TRACE_PROPERTIES,
    nom: [u16; 64],
}

fn props() -> Box<Props> {
    let mut b: Box<Props> = Box::new(unsafe { std::mem::zeroed() });
    b.p.Wnode.BufferSize = size_of::<Props>() as u32;
    b.p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    b.p.Wnode.ClientContext = 1; // horodatage QPC
    b.p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
    b.p.BufferSize = 16; // Ko : quelques centaines d'événements par seconde seulement
    b.p.MinimumBuffers = 4;
    b.p.MaximumBuffers = 16;
    b.p.FlushTimer = 1; // livraison au plus 1 s après l'événement
    b.p.LoggerNameOffset = std::mem::offset_of!(Props, nom) as u32;
    b
}

/// Arrête la session (fin du HUD, ou session laissée par un HUD planté).
pub fn arreter() {
    let n = wide(SESSION);
    let mut p = props();
    unsafe { ControlTraceW(CONTROLTRACE_HANDLE { Value: 0 }, n.as_ptr(), &mut p.p, EVENT_TRACE_CONTROL_STOP) };
}

/// Écoute ouverte seulement quand le HUD montre les images par seconde : fermée, plus aucune image
/// du bureau, du navigateur ou d'une vidéo ne passe par Control. Un refus de Windows (droits) est
/// retenu jusqu'à la fermeture.
pub fn ecouter(oui: bool) {
    static OUVERTE: AtomicBool = AtomicBool::new(false);
    if oui == OUVERTE.load(Ordering::Relaxed) || (oui && ETAT.load(Ordering::Relaxed) >= 2) {
        return;
    }
    OUVERTE.store(oui, Ordering::Relaxed);
    if oui {
        demarrer();
    } else {
        arreter();
        if ETAT.load(Ordering::Relaxed) == 1 {
            ETAT.store(0, Ordering::Relaxed);
        }
        if let Ok(mut g) = PRESENTS.lock() {
            *g = None;
        }
    }
}

/// Lance la session et son thread de lecture. Ne bloque pas.
fn demarrer() {
    std::thread::Builder::new()
        .name("etw".into())
        .spawn(|| {
            let code = match std::panic::catch_unwind(session) {
                Ok(Ok(())) => return,
                Ok(Err(c)) => c,
                Err(_) => 0,
            };
            CODE.store(code, Ordering::Relaxed);
            ETAT.store(if code == ERROR_ACCESS_DENIED { 2 } else { 3 }, Ordering::Relaxed);
        })
        .ok();
}

fn session() -> Result<(), u32> {
    let n = wide(SESSION);
    let mut h = CONTROLTRACE_HANDLE::default();
    let mut p = props();
    let mut r = unsafe { StartTraceW(&mut h, n.as_ptr(), &mut p.p) };
    if r == ERROR_ALREADY_EXISTS {
        arreter();
        p = props();
        r = unsafe { StartTraceW(&mut h, n.as_ptr(), &mut p.p) };
    }
    if r != ERROR_SUCCESS {
        return Err(r);
    }
    // Filtre par ID d'événement : le système ne nous envoie que les Present.
    for (guid, id, kw) in [
        (DXGI, DXGI_PRESENT_START, 0x8000_0000_0000_0002u64),
        (D3D9, D3D9_PRESENT_START, 0x8000_0000_0000_0002),
        (DXGKRNL, DXGK_PRESENT_HISTORY_START, 0x1),
    ] {
        let filtre = EVENT_FILTER_EVENT_ID { FilterIn: true, Reserved: 0, Count: 1, Events: [id] };
        let mut desc = EVENT_FILTER_DESCRIPTOR {
            Ptr: &filtre as *const _ as u64,
            Size: size_of::<EVENT_FILTER_EVENT_ID>() as u32,
            Type: EVENT_FILTER_TYPE_EVENT_ID,
        };
        let params = ENABLE_TRACE_PARAMETERS {
            Version: ENABLE_TRACE_PARAMETERS_VERSION_2,
            EnableProperty: EVENT_ENABLE_PROPERTY_IGNORE_KEYWORD_0,
            EnableFilterDesc: &mut desc,
            FilterDescCount: 1,
            ..Default::default()
        };
        let e = unsafe { EnableTraceEx2(h, &guid, EVENT_CONTROL_CODE_ENABLE_PROVIDER, 0, kw, kw, 0, &params) };
        if e != ERROR_SUCCESS {
            arreter();
            return Err(e);
        }
    }
    let mut nom = wide(SESSION);
    let mut lf = EVENT_TRACE_LOGFILEW { LoggerName: nom.as_mut_ptr(), ..Default::default() };
    lf.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
    lf.Anonymous2.EventRecordCallback = Some(rappel);
    let t = unsafe { OpenTraceW(&mut lf) };
    if t.Value == u64::MAX {
        let e = unsafe { GetLastError() };
        arreter();
        return Err(e);
    }
    ETAT.store(1, Ordering::Relaxed);
    // Bloque jusqu'à l'arrêt de la session.
    let e = unsafe { ProcessTrace(&t, 1, std::ptr::null(), std::ptr::null()) };
    unsafe { CloseTrace(t) };
    if e == ERROR_SUCCESS || e == ERROR_CANCELLED { Ok(()) } else { Err(e) }
}

unsafe extern "system" fn rappel(ev: *mut EVENT_RECORD) {
    let h = unsafe { &(*ev).EventHeader };
    let id = h.EventDescriptor.Id;
    let g = guid(&h.ProviderId);
    let runtime = match id {
        DXGI_PRESENT_START if g == guid(&DXGI) => true,
        D3D9_PRESENT_START if g == guid(&D3D9) => true,
        DXGK_PRESENT_HISTORY_START if g == guid(&DXGKRNL) => false,
        _ => return,
    };
    noter(h.ProcessId, h.TimeStamp, runtime);
}

pub fn noter(pid: u32, ts: i64, runtime: bool) {
    let Ok(mut g) = PRESENTS.lock() else { return };
    let m = g.get_or_insert_with(HashMap::new);
    // HUD caché : `images()` n'est plus appelé ; on oublie ici les processus muets depuis 10 s
    if m.len() > 32 && !m.contains_key(&pid) {
        let f = qpc().1;
        m.retain(|_, p| ts - p.runtime.back().max(p.noyau.back()).copied().unwrap_or(0) < 10 * f);
    }
    let p = m.entry(pid).or_default();
    let q = if runtime { &mut p.runtime } else { &mut p.noyau };
    if q.len() >= MAX {
        q.pop_front();
    }
    q.push_back(ts);
}

pub fn qpc() -> (i64, i64) {
    use windows_sys::Win32::System::Performance::*;
    let (mut t, mut f) = (0i64, 0i64);
    unsafe {
        QueryPerformanceCounter(&mut t);
        QueryPerformanceFrequency(&mut f);
    }
    (t, f)
}

/// Images par seconde du processus `pid`, ou `None` s'il ne présente rien.
/// Oublie au passage les processus muets depuis 10 s.
pub fn images(pid: u32) -> Option<Images> {
    let (now, f) = qpc();
    let mut g = PRESENTS.lock().ok()?;
    let m = g.as_mut()?;
    m.retain(|_, p| {
        let last = p.runtime.back().max(p.noyau.back()).copied().unwrap_or(0);
        now - last < 10 * f
    });
    let p = m.get_mut(&pid)?;
    images::calcul(p.runtime.make_contiguous(), now, f).or_else(|| images::calcul(p.noyau.make_contiguous(), now, f))
}

fn guid(g: &GUID) -> u128 {
    (g.data1 as u128) << 96 | (g.data2 as u128) << 80 | (g.data3 as u128) << 64 | u64::from_be_bytes(g.data4) as u128
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Chemin rappel → file → calcul, avec des instants simulés (la vraie session ETW demande
    /// des droits que les tests n'ont pas).
    #[test]
    fn presents_simules() {
        let (now, f) = qpc();
        for i in 0..600 {
            noter(4242, now - f * 5 + i * f / 120, true);
        }
        for i in 0..300 {
            noter(4242, now - f * 5 + i * f / 60, false); // DxgKrnl : ignoré, DXGI prioritaire
            noter(4343, now - f * 5 + i * f / 60, false); // Vulkan : DxgKrnl seul
        }
        let a = images(4242).unwrap();
        assert!((a.fps - 120.0).abs() < 1.0, "{a:?}");
        let b = images(4343).unwrap();
        assert!((b.fps - 60.0).abs() < 1.0, "{b:?}");
        assert!(images(1).is_none());
    }

    #[test]
    fn guid_compare() {
        assert_eq!(guid(&DXGI), 0xCA11C036_0102_4A2D_A6AD_F03CFED5D3C9);
        assert_ne!(guid(&DXGI), guid(&D3D9));
    }
}
