//! Overlay en jeu sans injection : fenêtre GDI toujours au-dessus, transparente à la souris et sans
//! focus, dessinée deux fois par seconde. Elle tourne sur son propre thread (boucle de messages
//! à part) ; le reste du Centre lui parle par `commander`, `fiches` et les états publiés ici.

use super::reglages::{Coin, Reglages};
use super::{capteurs, etw, jeux, ping};
use std::cell::RefCell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_CLI: u32 = WM_APP + 1;
/// HUD visible : deux fois par seconde.
const TICK_MS: u32 = 500;
/// Fenêtre tout juste passée devant : elle peut devenir un jeu en plein écran.
const GUET: Duration = Duration::from_secs(10);
const MARGE: i32 = 12;

// Couleurs GDI (0x00BBGGRR), palette sombre « bleu nuit » du socle.
const FOND: u32 = 0x2D1B0F;
const TEXTE: u32 = 0xF4ECE7;
const ACCENT: u32 = 0xFFA86F;
const ATTENU: u32 = 0xA89A8A;
const ROUGE: u32 = 0x3B3BE5;

/// Fenêtre de contrôle (jamais affichée) : reçoit la minuterie et les commandes.
static CTRL: AtomicIsize = AtomicIsize::new(0);
/// États publiés pour l'onglet : visible, images/s, source GPU.
static VISIBLE: AtomicBool = AtomicBool::new(false);
static FPS: AtomicU32 = AtomicU32::new(0);
static SOURCE_GPU: Mutex<&'static str> = Mutex::new("");
/// Jeux et exclusions venus des fiches par jeu (ajoutés à ceux des réglages, jamais enregistrés).
static FICHES: Mutex<(Vec<String>, Vec<String>)> = Mutex::new((Vec::new(), Vec::new()));

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

struct App {
    overlay: HWND,
    r: Reglages,
    jeux: Vec<String>,
    exclus: Vec<String>,
    r_mtime: Option<SystemTime>,
    dossiers: Vec<String>,
    capteurs: capteurs::Capteurs,
    /// affichage imposé par les réglages, une scène ou la ligne de commande (None : automatique)
    base: Option<bool>,
    /// Raccourci : devant `base`, tant que le même processus est au premier plan.
    force: Option<bool>,
    force_pid: u32,
    visible: bool,
    /// période de la minuterie en cours (0 : aucune)
    periode: u32,
    /// le premier plan a changé
    depuis: Instant,
    cible: Option<jeux::Premier>,
    lignes: Vec<(String, String, u32)>,
    police: HFONT,
    taille: (i32, i32),
}

thread_local! {
    static APPLI: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn avec<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APPLI.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

/// Lance le thread de l'overlay (fenêtres, minuterie, boucle de messages).
pub fn demarrer() -> Option<std::thread::JoinHandle<()>> {
    std::thread::Builder::new().name("hud".into()).spawn(|| { let _ = std::panic::catch_unwind(boucle); }).ok()
}

/// Demande l'arrêt du thread (la boucle s'arrête, la session ETW est fermée).
pub fn arreter() {
    commander(QUITTER);
}

pub fn visible() -> bool {
    VISIBLE.load(Ordering::Relaxed)
}

pub fn images_par_seconde() -> u32 {
    FPS.load(Ordering::Relaxed)
}

pub fn source_gpu() -> &'static str {
    SOURCE_GPU.lock().map(|g| *g).unwrap_or("")
}

pub fn fiches(jeux: Vec<String>, exclus: Vec<String>) {
    if let Ok(mut g) = FICHES.lock() {
        *g = (jeux, exclus);
    }
    commander(RELIRE);
}

const BASCULER: usize = 1;
const AFFICHER: usize = 2;
const MASQUER: usize = 3;
const QUITTER: usize = 4;
pub const AUTO: usize = 5;
/// réglages ou fiches changés
pub const RELIRE: usize = 6;
/// une autre fenêtre est passée devant
pub const PREMIER: usize = 7;

/// Un jeu au premier plan, d'après les réglages `r`, les fiches et la bibliothèque d'Ultimate.
pub fn en_jeu(r: &Reglages) -> bool {
    let (fj, fe) = FICHES.lock().map(|g| g.clone()).unwrap_or_default();
    jeux::plein_ecran_exclusif() || jeux::premier_plan().is_some_and(|p| jeux::est_jeu(&p, &jeux::bibliotheque(), &fusion(&r.jeux, &fj), &fusion(&r.exclus, &fe), r.plein_ecran))
}

/// Commande postée à la fenêtre de contrôle (sans effet si le thread ne tourne pas).
pub fn commander(code: usize) {
    let c = CTRL.load(Ordering::Relaxed) as HWND;
    if !c.is_null() {
        unsafe { PostMessageW(c, WM_CLI, code, 0) };
    }
}

static MESSAGE: Mutex<Option<String>> = Mutex::new(None);

/// Message en tête du HUD (rappel du soir pendant un jeu) ; `None` l'enlève.
pub fn message(m: Option<String>) {
    if let Ok(mut x) = MESSAGE.lock() {
        *x = m;
    }
}

pub fn forcer(v: Option<bool>) {
    commander(match v { Some(true) => AFFICHER, Some(false) => MASQUER, None => AUTO });
}

pub fn basculer() {
    commander(BASCULER);
}

/// Réunit deux listes sans doublon.
fn fusion(a: &[String], b: &[String]) -> Vec<String> {
    let mut v = a.to_vec();
    v.extend(b.iter().filter(|x| !a.contains(x)).cloned());
    v
}

fn boucle() {
    let r: Reglages = crate::stockage::charger("hud");
    ping::regler_hote(&r.hote_ping);
    etw::arreter(); // écoute laissée ouverte par un plantage
    ping::demarrer();
    let (ctrl, overlay) = unsafe { creer_fenetres() };
    let mut app = App {
        overlay,
        r_mtime: mtime(),
        jeux: Vec::new(),
        exclus: Vec::new(),
        dossiers: jeux::bibliotheque(),
        capteurs: capteurs::Capteurs::new(),
        base: r.mode.impose(),
        force: None,
        force_pid: 0,
        visible: false,
        periode: 0,
        depuis: Instant::now(),
        cible: None,
        lignes: Vec::new(),
        police: std::ptr::null_mut(),
        taille: (0, 0),
        r,
    };
    app.police = police(app.r.taille);
    APPLI.with(|a| *a.borrow_mut() = Some(app));
    CTRL.store(ctrl as isize, Ordering::Relaxed);
    unsafe {
        tick();
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    CTRL.store(0, Ordering::Relaxed);
    VISIBLE.store(false, Ordering::Relaxed);
    etw::arreter();
}

fn mtime() -> Option<SystemTime> {
    std::fs::metadata(crate::stockage::chemin("hud")).and_then(|m| m.modified()).ok()
}

fn police(taille: i32) -> HFONT {
    let nom = w("Consolas");
    unsafe { CreateFontW(-taille, 0, 0, 0, FW_BOLD as i32, 0, 0, 0, DEFAULT_CHARSET as u32, OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32, (FF_MODERN as u32) | (FIXED_PITCH as u32), nom.as_ptr()) }
}

unsafe fn creer_fenetres() -> (HWND, HWND) {
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let c1 = w("Centre-HUD-ctrl");
        let c2 = w("Centre-HUD-overlay");
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.hInstance = inst;
        wc.lpfnWndProc = Some(proc_ctrl);
        wc.lpszClassName = c1.as_ptr();
        RegisterClassW(&wc);
        wc.lpfnWndProc = Some(proc_overlay);
        wc.lpszClassName = c2.as_ptr();
        RegisterClassW(&wc);
        let titre = w("HUD");
        // Fenêtre de contrôle jamais affichée : minuterie et commandes.
        let ctrl = CreateWindowExW(WS_EX_TOOLWINDOW, c1.as_ptr(), titre.as_ptr(), WS_POPUP, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null());
        let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        let ov = CreateWindowExW(ex, c2.as_ptr(), titre.as_ptr(), WS_POPUP, 0, 0, 10, 10, std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null());
        (ctrl, ov)
    }
}

// --- rafraîchissement -------------------------------------------------------------------------

/// Une décimale, avec la virgule du français ou le point.
fn fmt1(v: f64) -> String {
    decimale(v, socle::i18n::current() == "fr")
}

fn decimale(v: f64, virgule: bool) -> String {
    let s = format!("{v:.1}");
    if virgule { s.replace('.', ",") } else { s }
}

fn go(o: u64) -> String {
    fmt1(o as f64 / (1u64 << 30) as f64)
}

/// Période de la minuterie (0 : aucune, un événement suffit). Masqué, le HUD ne surveille que ce qui
/// ne s'annonce pas : une fenêtre qui passe en plein écran, un plein écran exclusif qui se finit.
fn periode(visible: bool, voulu: bool, impose: bool, plein_ecran: bool, depuis: Duration) -> u32 {
    if visible {
        TICK_MS
    } else if voulu {
        2000
    } else if impose || !plein_ecran {
        0
    } else if depuis < GUET {
        1000
    } else {
        5000
    }
}

fn tick() {
    avec(|a| {
        // Réglages modifiés (onglet du Centre ou à la main) : rechargés à chaud.
        let m = mtime();
        if m != a.r_mtime {
            a.r_mtime = m;
            a.r = crate::stockage::charger("hud");
            a.police = remplacer_police(a.police, a.r.taille);
            ping::regler_hote(&a.r.hote_ping);
        }
        let (fj, fe) = FICHES.lock().map(|g| g.clone()).unwrap_or_default();
        a.jeux = fusion(&a.r.jeux, &fj);
        a.exclus = fusion(&a.r.exclus, &fe);
        let premier = jeux::premier_plan();
        let pid = premier.as_ref().map(|p| p.pid).unwrap_or(0);
        if a.force.is_some() && pid != a.force_pid {
            a.force = None;
        }
        let auto = premier.as_ref().is_some_and(|p| jeux::est_jeu(p, &a.dossiers, &a.jeux, &a.exclus, a.r.plein_ecran));
        let voulu = a.force.or(a.base).unwrap_or(auto);
        a.visible = voulu && !jeux::plein_ecran_exclusif();
        if premier.as_ref().map(|p| p.hwnd) != a.cible.as_ref().map(|p| p.hwnd) {
            a.depuis = Instant::now();
        }
        a.cible = premier;
        let p = periode(a.visible, voulu, a.force.or(a.base).is_some(), a.r.plein_ecran, a.depuis.elapsed());
        if p != a.periode {
            a.periode = p;
            let h = CTRL.load(Ordering::Relaxed) as HWND;
            // (à un cinquième près quand rien ne presse : Windows groupe les réveils)
            unsafe { if p == 0 { KillTimer(h, 1) } else { SetCoalescableTimer(h, 1, p, None, if a.visible { 0 } else { p / 5 }) as i32 } };
        }
        ping::activer(a.visible && a.r.elements.ping);
        etw::ecouter(a.visible && (a.r.elements.images || a.r.elements.temps_image));
        if a.visible {
            mesurer(a);
            unsafe { placer(a) };
        } else {
            FPS.store(0, Ordering::Relaxed);
            unsafe { ShowWindow(a.overlay, SW_HIDE) };
        }
        VISIBLE.store(a.visible, Ordering::Relaxed);
    });
}

fn remplacer_police(ancienne: HFONT, taille: i32) -> HFONT {
    unsafe { DeleteObject(ancienne) };
    police(taille)
}

fn mesurer(a: &mut App) {
    let e = a.r.elements.clone();
    let mut l: Vec<(String, String, u32)> = Vec::new();
    // rappel du soir pendant un jeu : en tête, en rouge
    if let Some(m) = MESSAGE.lock().ok().and_then(|m| m.clone()) {
        l.push((String::new(), m, ROUGE));
    }
    let pid = a.cible.as_ref().map(|c| c.pid).unwrap_or(0);
    let im = (e.images || e.temps_image).then(|| etw::images(pid)).flatten();
    FPS.store(im.map_or(0, |i| i.fps as u32), Ordering::Relaxed);
    if e.images || e.temps_image {
        match (etw::etat(), im) {
            (_, Some(i)) => {
                if e.images {
                    let v = if e.temps_image { format!("{:.0}  {} ms", i.fps, fmt1(i.ms as f64)) } else { format!("{:.0}", i.fps) };
                    l.push((socle::tr!("IPS").into(), v, TEXTE));
                }
                if e.temps_image {
                    l.push(("1 %".into(), format!("{:.0}", i.bas1), TEXTE));
                }
            }
            (etw::Etat::Refuse, _) => l.push((socle::tr!("IPS").into(), socle::tr!("— (droits ETW)").into(), ATTENU)),
            (etw::Etat::Erreur(c), _) => l.push((socle::tr!("IPS").into(), socle::tr!("— (ETW {c})", c = c), ATTENU)),
            _ => l.push((socle::tr!("IPS").into(), "—".into(), ATTENU)),
        }
    }
    if e.gpu {
        let g = a.capteurs.gpu();
        if let Ok(mut s) = SOURCE_GPU.lock() {
            *s = a.capteurs.source_gpu();
        }
        let mut v = g.charge.map(|c| format!("{c:.0} %")).unwrap_or_else(|| "—".into());
        if let Some(t) = g.temp {
            v += &format!("  {t:.0} °C");
        }
        if let Some((u, t)) = g.vram {
            v += &if t > 0 { format!("  {}/{:.0} {}", go(u), t as f64 / (1u64 << 30) as f64, socle::tr!("Go")) } else { format!("  {} {}", go(u), socle::tr!("Go")) };
        }
        let chaud = g.temp.is_some_and(|t| t >= 83.0);
        l.push(("GPU".into(), v, if chaud { ROUGE } else { TEXTE }));
    }
    if e.cpu {
        l.push(("CPU".into(), format!("{:.0} %", a.capteurs.cpu()), TEXTE));
    }
    if e.ram {
        let (u, t) = capteurs::ram();
        l.push(("RAM".into(), format!("{}/{:.0} {}", go(u), t as f64 / (1u64 << 30) as f64, socle::tr!("Go")), TEXTE));
    }
    if e.ping {
        let v = match ping::dernier() {
            Some(ms) => format!("{ms} ms ({})", a.r.hote_ping),
            None => format!("— ({})", a.r.hote_ping),
        };
        l.push((socle::tr!("PING").into(), v, TEXTE));
    }
    if e.heure {
        let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
        l.push((String::new(), format!("{:02}:{:02}", t.wHour, t.wMinute), TEXTE));
    }
    a.lignes = l;
}

/// Taille, position (coin de l'écran du jeu), opacité, puis redessin.
unsafe fn placer(a: &mut App) {
    unsafe {
        let dc = GetDC(a.overlay);
        let vieille = SelectObject(dc, a.police);
        let mut tm: TEXTMETRICW = std::mem::zeroed();
        GetTextMetricsW(dc, &mut tm);
        let larg = |s: &str| {
            let v: Vec<u16> = s.encode_utf16().collect();
            let mut sz = SIZE { cx: 0, cy: 0 };
            GetTextExtentPoint32W(dc, v.as_ptr(), v.len() as i32, &mut sz);
            sz.cx
        };
        let c1 = a.lignes.iter().map(|(k, _, _)| larg(k)).max().unwrap_or(0);
        let c2 = a.lignes.iter().map(|(_, v, _)| larg(v)).max().unwrap_or(0);
        SelectObject(dc, vieille);
        ReleaseDC(a.overlay, dc);
        let pad = tm.tmHeight / 2;
        let gout = if c1 > 0 { tm.tmAveCharWidth * 2 } else { 0 };
        let (lw, lh) = (pad * 2 + c1 + gout + c2, pad * 2 + tm.tmHeight * a.lignes.len() as i32);
        let mon = {
            let h = a.cible.as_ref().map(|c| c.hwnd as HWND).filter(|h| !h.is_null()).unwrap_or(a.overlay);
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTOPRIMARY), &mut mi);
            mi.rcMonitor
        };
        let x = match a.r.coin {
            Coin::HautGauche | Coin::BasGauche => mon.left + MARGE,
            _ => mon.right - MARGE - lw,
        };
        let y = match a.r.coin {
            Coin::HautGauche | Coin::HautDroite => mon.top + MARGE,
            _ => mon.bottom - MARGE - lh,
        };
        if (lw, lh) != a.taille {
            a.taille = (lw, lh);
            SetWindowRgn(a.overlay, CreateRoundRectRgn(0, 0, lw + 1, lh + 1, 10, 10), 1);
        }
        SetLayeredWindowAttributes(a.overlay, 0, (a.r.opacite.clamp(0.2, 1.0) * 255.0) as u8, LWA_ALPHA);
        // Remis au-dessus à chaque fois : certains jeux se placent eux aussi « toujours au-dessus ».
        SetWindowPos(a.overlay, HWND_TOPMOST, x, y, lw, lh, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        InvalidateRect(a.overlay, std::ptr::null(), 0);
    }
}

unsafe fn dessiner(a: &App, hwnd: HWND) {
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let (lw, lh) = a.taille;
        // Double tampon : pas de scintillement.
        let mem = CreateCompatibleDC(dc);
        let bmp = CreateCompatibleBitmap(dc, lw.max(1), lh.max(1));
        let old_bmp = SelectObject(mem, bmp);
        let fond = CreateSolidBrush(FOND);
        let r = RECT { left: 0, top: 0, right: lw, bottom: lh };
        FillRect(mem, &r, fond);
        DeleteObject(fond);
        let old_f = SelectObject(mem, a.police);
        SetBkMode(mem, TRANSPARENT as i32);
        let mut tm: TEXTMETRICW = std::mem::zeroed();
        GetTextMetricsW(mem, &mut tm);
        let pad = tm.tmHeight / 2;
        let larg = |s: &str| {
            let v: Vec<u16> = s.encode_utf16().collect();
            let mut sz = SIZE { cx: 0, cy: 0 };
            GetTextExtentPoint32W(mem, v.as_ptr(), v.len() as i32, &mut sz);
            sz.cx
        };
        let c1 = a.lignes.iter().map(|(k, _, _)| larg(k)).max().unwrap_or(0);
        let gout = if c1 > 0 { tm.tmAveCharWidth * 2 } else { 0 };
        for (i, (k, v, coul)) in a.lignes.iter().enumerate() {
            let y = pad + i as i32 * tm.tmHeight;
            let kw: Vec<u16> = k.encode_utf16().collect();
            let vw: Vec<u16> = v.encode_utf16().collect();
            SetTextColor(mem, ACCENT);
            TextOutW(mem, pad, y, kw.as_ptr(), kw.len() as i32);
            SetTextColor(mem, *coul);
            TextOutW(mem, pad + c1 + gout, y, vw.as_ptr(), vw.len() as i32);
        }
        BitBlt(dc, 0, 0, lw, lh, mem, 0, 0, SRCCOPY);
        SelectObject(mem, old_f);
        SelectObject(mem, old_bmp);
        DeleteObject(bmp);
        DeleteDC(mem);
        EndPaint(hwnd, &ps);
    }
}

// --- commandes --------------------------------------------------------------------------------

fn commande(code: usize) {
    avec(|a| {
        match code {
            BASCULER => {
                a.force = Some(!a.visible);
                a.force_pid = jeux::premier_plan().map_or(0, |c| c.pid);
            }
            RELIRE | PREMIER => {}
            _ => {
                a.force = None;
                a.base = match code { AFFICHER => Some(true), MASQUER => Some(false), _ => None };
            }
        }
    });
    tick();
}

// --- procédures de fenêtre --------------------------------------------------------------------

unsafe extern "system" fn proc_ctrl(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TIMER => tick(),
            WM_CLI if wp == QUITTER => PostQuitMessage(0),
            WM_CLI => commande(wp),
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
    }
    0
}

unsafe extern "system" fn proc_overlay(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                if avec(|a| dessiner(a, h)).is_none() {
                    let mut ps: PAINTSTRUCT = std::mem::zeroed();
                    BeginPaint(h, &mut ps);
                    EndPaint(h, &ps);
                }
                0
            }
            WM_ERASEBKGND => 1,
            WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
            WM_NCHITTEST => HTTRANSPARENT as LRESULT,
            _ => DefWindowProcW(h, msg, wp, lp),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fusion_sans_doublon() {
        let a = vec!["a.exe".to_string(), "b.exe".to_string()];
        let b = vec!["b.exe".to_string(), "c.exe".to_string()];
        assert_eq!(fusion(&a, &b), ["a.exe", "b.exe", "c.exe"]);
        assert_eq!(fusion(&a, &[]), a);
    }

    #[test]
    fn nombres() {
        assert_eq!((decimale(2.25, true).as_str(), decimale(2.25, false).as_str()), ("2,2", "2.2"));
        assert_eq!(go(1 << 30), "1,0");
    }

    /// Masqué, plus de réveil deux fois par seconde : aucun, ou un toutes les 5 s si n'importe
    /// quelle fenêtre peut devenir un jeu en passant en plein écran.
    #[test]
    fn minuterie_seulement_si_utile() {
        let s = Duration::from_secs;
        assert_eq!(periode(true, true, false, true, s(100)), 500);
        assert_eq!(periode(false, true, false, true, s(100)), 2000, "plein écran exclusif");
        assert_eq!(periode(false, false, true, true, s(0)), 0, "masqué par l'utilisateur");
        assert_eq!(periode(false, false, false, false, s(0)), 0, "jeux connus seulement");
        assert_eq!((periode(false, false, false, true, s(3)), periode(false, false, false, true, s(30))), (1000, 5000));
    }

    #[test]
    fn sans_thread_les_commandes_ne_font_rien() {
        // Mode test : pas de fenêtre de contrôle, donc rien n'est posté nulle part.
        basculer();
        forcer(Some(true));
        forcer(None);
        assert!(!visible());
    }
}
