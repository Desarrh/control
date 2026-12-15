//! Le vrai Windows : plans (powrprof), veille, anti-veille, processus, panneau média (SMTC) et
//! petite fenêtre d'alerte GDI. Jamais utilisé en mode test (voir `Faux` dans le module parent).

use super::Systeme;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering};
use std::time::Instant;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Power::*;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::GUID;

pub struct Win;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn guid_texte(g: &GUID) -> String {
    let d = g.data4;
    format!("{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}", g.data1, g.data2, g.data3, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7])
}

fn guid_depuis(s: &str) -> Option<GUID> {
    let h: String = s.chars().filter(|c| !matches!(c, '{' | '}' | '-')).collect();
    let v = u128::from_str_radix(&h, 16).ok().filter(|_| h.len() == 32)?;
    Some(GUID { data1: (v >> 96) as u32, data2: (v >> 80) as u16, data3: (v >> 64) as u16, data4: (v as u64).to_be_bytes() })
}

fn nom_plan(g: &GUID) -> String {
    let mut n = 0u32;
    unsafe {
        PowerReadFriendlyName(std::ptr::null_mut(), g, std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), &mut n);
        if n < 2 {
            return guid_texte(g);
        }
        let mut b = vec![0u8; n as usize];
        if PowerReadFriendlyName(std::ptr::null_mut(), g, std::ptr::null(), std::ptr::null(), b.as_mut_ptr(), &mut n) != 0 {
            return guid_texte(g);
        }
        let u: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
        String::from_utf16_lossy(&u)
    }
}

// --- panneau média : requête sur un thread à part (jamais d'attente sur l'interface) -----------

static MEDIA: AtomicU8 = AtomicU8::new(0); // 0 inconnu, 1 rien ne joue, 2 lecture en cours
static MEDIA_EN_COURS: AtomicBool = AtomicBool::new(false);

fn lire_media() -> Option<bool> {
    use windows::Media::Control::{GlobalSystemMediaTransportControlsSessionManager as Gestionnaire, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Etat};
    let sessions = Gestionnaire::RequestAsync().ok()?.join().ok()?.GetSessions().ok()?;
    Some(sessions.into_iter().any(|s| s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|e| e == Etat::Playing)))
}

// --- fenêtre d'alerte --------------------------------------------------------------------------

const WM_MONTRER: u32 = WM_APP + 1;
const WM_CACHER: u32 = WM_APP + 2;
static ALERTE: AtomicIsize = AtomicIsize::new(0);
static TEXTE: Mutex<String> = Mutex::new(String::new());
static CLIC: AtomicBool = AtomicBool::new(false);

fn police() -> HFONT {
    let nom = wide("Segoe UI");
    unsafe { CreateFontW(-(15 * GetDpiForSystem() as i32 / 72), 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, nom.as_ptr()) }
}

fn texte() -> String {
    TEXTE.lock().map(|t| t.clone()).unwrap_or_default()
}

fn montrer(h: HWND) {
    unsafe {
        let (dc, f) = (GetDC(h), police());
        let old = SelectObject(dc, f as _);
        let w = wide(&texte());
        let mut sz = SIZE { cx: 0, cy: 0 };
        GetTextExtentPoint32W(dc, w.as_ptr(), w.len() as i32 - 1, &mut sz);
        SelectObject(dc, old);
        DeleteObject(f as _);
        ReleaseDC(h, dc);
        let k = GetDpiForSystem() as i32;
        let (pw, ph) = (sz.cx + 40 * k / 96, sz.cy + 24 * k / 96);
        let (_, _, r, b) = crate::tray::zone_travail();
        let m = 12 * k / 96;
        // sans focus : ni SetForegroundWindow ni activation
        SetWindowPos(h, HWND_TOPMOST, r - pw - m, b - ph - m, pw, ph, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        InvalidateRect(h, std::ptr::null(), 1);
    }
}

unsafe extern "system" fn alerte_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut r: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut r);
                let fond = CreateSolidBrush(0x003A2213);
                FillRect(dc, &r, fond);
                DeleteObject(fond as _);
                let f = police();
                let old = SelectObject(dc, f as _);
                SetBkMode(dc, TRANSPARENT as _);
                SetTextColor(dc, 0x00F4ECE7);
                let mut w = wide(&texte());
                DrawTextW(dc, w.as_mut_ptr(), -1, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                SelectObject(dc, old);
                DeleteObject(f as _);
                EndPaint(hwnd, &ps);
                0
            }
            WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
            WM_LBUTTONDOWN => {
                CLIC.store(true, Ordering::Relaxed);
                ShowWindow(hwnd, SW_HIDE);
                0
            }
            WM_MONTRER => {
                montrer(hwnd);
                0
            }
            WM_CACHER => {
                ShowWindow(hwnd, SW_HIDE);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Crée la fenêtre (cachée) sur son propre thread, la première fois seulement.
fn fenetre() -> HWND {
    let h = ALERTE.load(Ordering::Relaxed);
    if h != 0 {
        return h as HWND;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let t = std::thread::Builder::new().name("alerte-veille".into()).spawn(move || unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let classe = wide("CentreAlerteVeille");
        let wc = WNDCLASSW { lpfnWndProc: Some(alerte_proc), hInstance: inst, lpszClassName: classe.as_ptr(), hCursor: LoadCursorW(std::ptr::null_mut(), IDC_HAND), ..std::mem::zeroed() };
        RegisterClassW(&wc);
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let h = CreateWindowExW(ex, classe.as_ptr(), wide("").as_ptr(), WS_POPUP, 0, 0, 10, 10, std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null());
        let _ = tx.send(h as isize);
        if h.is_null() {
            return;
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
    if t.is_err() {
        return std::ptr::null_mut();
    }
    let h = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap_or(0);
    ALERTE.store(h, Ordering::Relaxed);
    h as HWND
}

impl Systeme for Win {
    fn plans(&self) -> Vec<(String, String)> {
        let mut v = vec![];
        for i in 0.. {
            let mut g: GUID = unsafe { std::mem::zeroed() };
            let mut n = std::mem::size_of::<GUID>() as u32;
            let r = unsafe { PowerEnumerate(std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), ACCESS_SCHEME, i, &mut g as *mut _ as *mut u8, &mut n) };
            if r != 0 {
                break;
            }
            v.push((guid_texte(&g), nom_plan(&g)));
        }
        v
    }
    fn actif(&self) -> Option<String> {
        let mut p: *mut GUID = std::ptr::null_mut();
        unsafe {
            if PowerGetActiveScheme(std::ptr::null_mut(), &mut p) != 0 || p.is_null() {
                return None;
            }
            let s = guid_texte(&*p);
            LocalFree(p as _);
            Some(s)
        }
    }
    fn activer(&mut self, guid: &str) -> Result<(), String> {
        let g = guid_depuis(guid).ok_or_else(|| guid.to_string())?;
        match unsafe { PowerSetActiveScheme(std::ptr::null_mut(), &g) } {
            0 => Ok(()),
            e => Err(format!("PowerSetActiveScheme : {e}")),
        }
    }
    fn maintenant(&self) -> Instant {
        Instant::now()
    }
    fn heure(&self) -> (u32, u32, u32) {
        let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut t) };
        (t.wHour as u32, t.wMinute as u32, t.wSecond as u32)
    }
    fn media(&mut self) -> Option<bool> {
        if !MEDIA_EN_COURS.swap(true, Ordering::Relaxed) {
            let ok = std::thread::Builder::new().name("smtc".into()).spawn(|| {
                unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).ok().ok() };
                MEDIA.store(lire_media().map_or(0, |b| 1 + b as u8), Ordering::Relaxed);
                MEDIA_EN_COURS.store(false, Ordering::Relaxed);
            });
            if ok.is_err() {
                MEDIA_EN_COURS.store(false, Ordering::Relaxed);
            }
        }
        match MEDIA.load(Ordering::Relaxed) {
            0 => None,
            m => Some(m == 2),
        }
    }
    fn processus(&self, exe: &str) -> bool {
        unsafe {
            let s = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if s == INVALID_HANDLE_VALUE {
                return false;
            }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut trouve = false;
            let mut ok = Process32FirstW(s, &mut e) != 0;
            while ok && !trouve {
                let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                trouve = String::from_utf16_lossy(&e.szExeFile[..n]).eq_ignore_ascii_case(exe);
                ok = Process32NextW(s, &mut e) != 0;
            }
            CloseHandle(s);
            trouve
        }
    }
    fn eveil(&mut self, etat: Option<bool>) {
        let f = match etat {
            None => ES_CONTINUOUS,
            Some(ecran) => ES_CONTINUOUS | ES_SYSTEM_REQUIRED | if ecran { ES_DISPLAY_REQUIRED } else { 0 },
        };
        unsafe { SetThreadExecutionState(f) };
    }
    fn alerte(&mut self, texte: Option<String>) {
        match texte {
            Some(t) => {
                if let Ok(mut x) = TEXTE.lock() {
                    *x = t;
                }
                let h = fenetre();
                if !h.is_null() {
                    unsafe { PostMessageW(h, WM_MONTRER, 0, 0) };
                }
            }
            None => {
                CLIC.store(false, Ordering::Relaxed);
                let h = ALERTE.load(Ordering::Relaxed);
                if h != 0 {
                    unsafe { PostMessageW(h as HWND, WM_CACHER, 0, 0) };
                }
            }
        }
    }
    fn clic(&mut self) -> bool {
        CLIC.swap(false, Ordering::Relaxed)
    }
    fn veille(&mut self) {
        unsafe { SetSuspendState(false, false, false) };
    }
}
