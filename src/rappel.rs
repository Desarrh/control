//! Incrustation du rappel du soir : petite fenêtre GDI au-dessus de tout, près de l'horloge, sans
//! focus. Deux boutons : « Encore 10 min » (tant qu'il en reste) et « Rituel du soir ». Sans
//! sursis, elle ne se ferme que par le rituel. Les clics arrivent en `tray::Event::Rappel`.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_MONTRER: u32 = WM_APP + 1;
const WM_CACHER: u32 = WM_APP + 2;
static FENETRE: AtomicIsize = AtomicIsize::new(0);
static TEXTE: Mutex<String> = Mutex::new(String::new());
static SURSIS: AtomicBool = AtomicBool::new(false);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn k(v: i32) -> i32 {
    v * unsafe { GetDpiForSystem() } as i32 / 96
}

fn police(taille: i32, gras: bool) -> HFONT {
    let nom = wide("Segoe UI");
    unsafe { CreateFontW(-k(taille), 0, 0, 0, if gras { 600 } else { 400 }, 0, 0, 0, 1, 0, 0, 5, 0, nom.as_ptr()) }
}

/// Boutons : (rectangle, texte, numéro rendu au clic).
fn boutons(r: &RECT) -> Vec<(RECT, String, u8)> {
    let (h, m) = (k(30), k(12));
    let b = r.bottom - m;
    let mut v = vec![];
    let w = k(150);
    v.push((RECT { left: r.right - m - w, top: b - h, right: r.right - m, bottom: b }, socle::tr!("Rituel du soir").to_string(), 1));
    if SURSIS.load(Ordering::Relaxed) {
        v.push((RECT { left: r.right - 2 * m - 2 * w, top: b - h, right: r.right - 2 * m - w, bottom: b }, socle::tr!("Encore 10 min").to_string(), 0));
    }
    v
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY : messages de la fenêtre créée ici, objets GDI créés et libérés dans le même appel
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut r: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut r);
                let fond = CreateSolidBrush(0x00221210);
                FillRect(dc, &r, fond);
                DeleteObject(fond as _);
                SetBkMode(dc, TRANSPARENT as _);
                let f = police(13, true);
                let old = SelectObject(dc, f as _);
                SetTextColor(dc, 0x00C8D8FF);
                let mut t = RECT { left: k(16), top: k(12), right: r.right - k(16), bottom: r.bottom - k(54) };
                let mut w = wide(&TEXTE.lock().map(|t| t.clone()).unwrap_or_default());
                DrawTextW(dc, w.as_mut_ptr(), -1, &mut t, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);
                SelectObject(dc, old);
                DeleteObject(f as _);
                let f = police(11, false);
                let old = SelectObject(dc, f as _);
                for (mut b, texte, n) in boutons(&r) {
                    let fond = CreateSolidBrush(if n == 1 { 0x002A6BD9 } else { 0x00403028 });
                    FillRect(dc, &b, fond);
                    DeleteObject(fond as _);
                    SetTextColor(dc, 0x00FFFFFF);
                    let mut w = wide(&texte);
                    DrawTextW(dc, w.as_mut_ptr(), -1, &mut b, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                }
                SelectObject(dc, old);
                DeleteObject(f as _);
                EndPaint(hwnd, &ps);
                0
            }
            WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
            WM_LBUTTONDOWN => {
                let (x, y) = ((lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32);
                let mut r: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut r);
                if let Some((_, _, n)) = boutons(&r).into_iter().find(|(b, _, _)| x >= b.left && x < b.right && y >= b.top && y < b.bottom) {
                    ShowWindow(hwnd, SW_HIDE);
                    crate::tray::send(crate::tray::Event::Rappel(n));
                }
                0
            }
            WM_MONTRER => {
                let (w, h) = (k(380), k(120));
                let (_, _, droite, bas) = crate::tray::zone_travail();
                SetWindowPos(hwnd, HWND_TOPMOST, droite - w - k(12), bas - h - k(12), w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                InvalidateRect(hwnd, std::ptr::null(), 1);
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

fn fenetre() -> HWND {
    let h = FENETRE.load(Ordering::Relaxed);
    if h != 0 {
        return h as HWND;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let t = std::thread::Builder::new().name("rappel-soir".into()).spawn(move || unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let classe = wide("CentreRappelSoir");
        let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: inst, lpszClassName: classe.as_ptr(), hCursor: LoadCursorW(std::ptr::null_mut(), IDC_HAND), ..std::mem::zeroed() };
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
    FENETRE.store(h, Ordering::Relaxed);
    h as HWND
}

/// Montre (ou remet à jour) le rappel. Jamais en mode test.
pub fn montrer(texte: &str, sursis: bool) {
    if crate::stockage::essai() {
        return;
    }
    if let Ok(mut t) = TEXTE.lock() {
        *t = texte.to_string();
    }
    SURSIS.store(sursis, Ordering::Relaxed);
    let h = fenetre();
    if !h.is_null() {
        unsafe { PostMessageW(h, WM_MONTRER, 0, 0) };
    }
}

pub fn cacher() {
    let h = FENETRE.load(Ordering::Relaxed);
    if h != 0 {
        unsafe { PostMessageW(h as HWND, WM_CACHER, 0, 0) };
    }
}
