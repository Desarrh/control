//! Zone de notification et tout ce qui vit sur son thread : icône, menu, molette sur l'icône,
//! raccourcis globaux, touche « maintenir pour parler », app au premier plan, changement
//! d'affichage, fin d'un processus, petit toast près de l'horloge.
//! Le raccourci d'urgence remet l'écran à la normale ici même, sans attendre l'interface.
//! Jamais démarré en mode test (règle n° 0).

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicUsize, Ordering};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
use windows_sys::Win32::UI::Input::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub enum Event {
    Basculer,
    /// crans de molette sur l'icône (+ vers le haut)
    Molette(i32),
    /// raccourci global (indice dans la liste donnée à `set_raccourcis`)
    Raccourci(usize),
    RaccourciRefuse(usize),
    /// touche « maintenir pour parler » enfoncée / relâchée
    Parler(bool),
    Menu(u32),
    /// fenêtre au premier plan : (pid, chemin de l'exe, poignée)
    PremierPlan(u32, String, isize),
    /// un processus surveillé par `attendre_fin` s'est terminé
    Fin(u32),
    /// le système a pu remettre l'écran ou les LED à zéro
    Systeme(Systeme),
    /// LED : nouvel état du fil OpenRGB
    Led,
    /// une lecture des batteries est arrivée
    Batteries,
    /// le fil du son a une lecture (faux), ou le vumètre a bougé (vrai)
    Son(bool),
    /// écrans : liste, entrée ou réponse du DDC/CI
    Ecrans,
    /// session verrouillée (vrai) ou déverrouillée
    Session(bool),
    /// clic sur le rappel du soir : 0 = « Encore 10 min », 1 = rituel
    Rappel(u8),
    /// scène « Windows nu » : le moteur a avancé
    Nu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Systeme {
    /// sortie de veille (WM_POWERBROADCAST)
    Veille,
    /// écran rallumé (GUID_CONSOLE_DISPLAY_STATE)
    EcranAllume,
    /// résolution ou écran changé (WM_DISPLAYCHANGE)
    Affichage,
}

/// GUID_CONSOLE_DISPLAY_STATE : écran éteint (0), allumé (1), atténué (2).
const ETAT_ECRAN: windows_sys::core::GUID = windows_sys::core::GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);

fn meme_guid(a: &windows_sys::core::GUID, b: &windows_sys::core::GUID) -> bool {
    (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
}

/// Ce que montre l'icône : un point de couleur en bas à droite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Pastille {
    Aucune,
    Micro,
    Scene,
    Veille,
}

/// Une ligne du menu de l'icône. `id == 0` : séparateur.
#[derive(Clone)]
pub struct Item {
    pub id: u32,
    pub texte: String,
    pub coche: bool,
}

impl Item {
    pub fn new(id: u32, texte: impl Into<String>) -> Self {
        Item { id, texte: texte.into(), coche: false }
    }
    pub fn coche(mut self, c: bool) -> Self {
        self.coche = c;
        self
    }
    pub fn sep() -> Self {
        Item { id: 0, texte: String::new(), coche: false }
    }
}

/// Raccourci global : (modificateurs MOD_*, touche virtuelle, répétition permise).
pub type Touche = (u32, u32, bool);

/// Un message près de l'horloge.
#[derive(Clone, Debug, PartialEq)]
struct Message {
    texte: String,
    /// réponse à un geste (« Volume 42 % ») : le suivant prend sa place. Sinon il attend son tour.
    court: bool,
}

/// Ajoute un message ; vrai s'il faut le montrer tout de suite. Une réponse à un geste remplace la
/// précédente, jamais une erreur que l'utilisateur est en train de lire.
fn ajouter(file: &mut VecDeque<Message>, m: Message) -> bool {
    if !m.court && file.iter().any(|x| x.texte == m.texte) {
        return false;
    }
    match (file.front(), m.court) {
        (None, _) => file.push_back(m),
        (Some(p), _) if p.court => {
            file.pop_front();
            file.push_front(m);
        }
        (_, true) => {
            file.retain(|x| !x.court);
            file.push_back(m);
            return false;
        }
        (_, false) => {
            file.push_back(m);
            return false;
        }
    }
    true
}

type Sink = Box<dyn Fn(Event) + Send>;
static SINK: Mutex<Option<Sink>> = Mutex::new(None);
static HWND_TRAY: AtomicIsize = AtomicIsize::new(0);
static HWND_TOAST: AtomicIsize = AtomicIsize::new(0);
static TIP: Mutex<String> = Mutex::new(String::new());
static PASTILLE: AtomicU32 = AtomicU32::new(Pastille::Aucune as u32);
/// messages près de l'horloge : le premier est à l'écran
static TOASTS: Mutex<VecDeque<Message>> = Mutex::new(VecDeque::new());
static MENU: Mutex<Vec<Item>> = Mutex::new(Vec::new());
static RACCOURCIS: Mutex<Vec<Touche>> = Mutex::new(Vec::new());
/// indice du raccourci d'urgence (usize::MAX : aucun)
static URGENCE: AtomicUsize = AtomicUsize::new(usize::MAX);
/// indice de « Rétablir » (Windows nu ; usize::MAX : aucun)
static RETABLIR: AtomicUsize = AtomicUsize::new(usize::MAX);
static ECOUTE_MOLETTE: AtomicBool = AtomicBool::new(false);
/// touche « maintenir pour parler » (0 : aucune) et son état
static PARLER_VK: AtomicU32 = AtomicU32::new(0);
static PARLER_BAS: AtomicBool = AtomicBool::new(false);
static ENREGISTRES: AtomicUsize = AtomicUsize::new(0);

const WM_TRAY: u32 = WM_APP + 1;
const WM_SET_TIP: u32 = WM_APP + 2;
const WM_SET_HOTKEY: u32 = WM_APP + 3;
const WM_SHOW_TOAST: u32 = WM_APP + 4;
const WM_SET_PARLER: u32 = WM_APP + 5;

pub fn send(e: Event) {
    if let Ok(s) = SINK.lock()
        && let Some(f) = s.as_ref() {
            f(e);
        }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn copy_into(dst: &mut [u16], s: &str) {
    let w: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..w.len()].copy_from_slice(&w);
    dst[w.len()] = 0;
}

fn base(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid
}

fn tip() -> String {
    let t = TIP.lock().map(|t| t.clone()).unwrap_or_default();
    if t.is_empty() { "Control".into() } else { t }
}

/// L'icône de l'appli à `px` pixels, avec un point net (sans contour) : rouge micro coupé, bleu
/// scène active, ambre anti-veille.
fn dessiner_icone(px: u32, p: u32) -> Option<image::RgbaImage> {
    let img = image::load_from_memory(include_bytes!("../assets/icon64.png")).ok()?.to_rgba8();
    let mut img = image::imageops::resize(&img, px, px, image::imageops::FilterType::Lanczos3);
    let c = [[0, 0, 0], [0xE5, 0x3B, 0x3B], [0x4F, 0xB4, 0xFF], [0xFF, 0xB8, 0x2E]][p as usize % 4];
    let (t, rayon) = (px as f32, px as f32 * 0.25);
    for (x, y, v) in img.enumerate_pixels_mut() {
        let d = (x as f32 + 0.5 - (t - rayon)).hypot(y as f32 + 0.5 - (t - rayon));
        let k = (rayon - d + 0.5).clamp(0.0, 1.0);
        // l'icône s'efface d'un pixel autour du point, pour qu'il se lise sur ses couleurs
        let garde = (d - rayon - t / 16.0 + 0.5).clamp(0.0, 1.0);
        let a = v.0[3] as f32 / 255.0 * garde;
        let total = k + a * (1.0 - k);
        for (i, c) in c.iter().enumerate() {
            v.0[i] = if total > 0.0 { ((*c as f32 * k + v.0[i] as f32 * a * (1.0 - k)) / total).round() as u8 } else { 0 };
        }
        v.0[3] = (total * 255.0).round() as u8;
    }
    Some(img)
}

/// Icône à montrer maintenant : celle de l'exe, ou la même avec son point. Chacune est faite une
/// fois par taille, puis gardée.
fn icone_actuelle() -> HICON {
    static FAITES: Mutex<Vec<((u32, u32), isize)>> = Mutex::new(Vec::new());
    let p = PASTILLE.load(Ordering::Relaxed);
    unsafe {
        let mut h = std::ptr::null_mut();
        if p != Pastille::Aucune as u32 {
            let cle = (GetSystemMetrics(SM_CXSMICON).max(16) as u32, p);
            let mut faites = FAITES.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((_, i)) = faites.iter().find(|(c, _)| *c == cle) {
                return *i as HICON;
            }
            if let Some(img) = dessiner_icone(cle.0, p) {
                let (w, px) = (img.width() as i32, img.as_raw());
                let bgra: Vec<u8> = px.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
                let masque = vec![0u8; (w as usize).div_ceil(16) * 2 * w as usize];
                h = CreateIcon(std::ptr::null_mut(), w, w, 1, 32, masque.as_ptr(), bgra.as_ptr());
                if !h.is_null() {
                    faites.push((cle, h as isize));
                }
            }
        }
        if h.is_null() {
            h = LoadIconW(GetModuleHandleW(std::ptr::null()), 1 as _);
        }
        if h.is_null() { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) } else { h }
    }
}

fn icon(hwnd: HWND, add: bool) {
    unsafe {
        let mut nid = base(hwnd);
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = icone_actuelle();
        copy_into(&mut nid.szTip, &tip());
        Shell_NotifyIconW(if add { NIM_ADD } else { NIM_DELETE }, &nid);
    }
}

fn menu(hwnd: HWND) {
    unsafe {
        let m = CreatePopupMenu();
        for it in MENU.lock().map(|m| m.clone()).unwrap_or_default() {
            if it.id == 0 {
                AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
            } else {
                AppendMenuW(m, MF_STRING | if it.coche { MF_CHECKED } else { 0 }, it.id as usize, wide(&it.texte).as_ptr());
            }
        }
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd); // pour que le menu se ferme au clic à côté
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, std::ptr::null());
        DestroyMenu(m);
        if cmd != 0 {
            send(Event::Menu(cmd as u32));
        }
    }
}

/// Le curseur est-il sur l'icône ?
fn sur_icone(hwnd: HWND) -> bool {
    unsafe {
        let id = NOTIFYICONIDENTIFIER { cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32, hWnd: hwnd, uID: 1, guidItem: std::mem::zeroed() };
        let mut r: RECT = std::mem::zeroed();
        if Shell_NotifyIconGetRect(&id, &mut r) != 0 {
            return false;
        }
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom
    }
}

/// Boutons de souris acceptés pour « maintenir pour parler » (VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2).
fn vk_souris(vk: u32) -> bool {
    matches!(vk, 4..=6)
}

/// Entrée brute (sans crochet ni entrée simulée) : la souris seulement pendant le survol de
/// l'icône ou si la touche « parler » est un bouton de souris ; le clavier seulement si la
/// touche « parler » est une touche du clavier. CPU nul sinon.
fn ecouter(hwnd: HWND, molette: bool) {
    ECOUTE_MOLETTE.store(molette, Ordering::Relaxed);
    let vk = PARLER_VK.load(Ordering::Relaxed);
    let souris = molette || vk_souris(vk);
    let clavier = vk != 0 && !vk_souris(vk);
    let voulu = souris as usize | (clavier as usize) << 1;
    let avant = ENREGISTRES.swap(voulu, Ordering::Relaxed);
    let dev = |usage: u16, on: bool| RAWINPUTDEVICE { usUsagePage: 1, usUsage: usage, dwFlags: if on { RIDEV_INPUTSINK } else { RIDEV_REMOVE }, hwndTarget: if on { hwnd } else { std::ptr::null_mut() } };
    for (bit, usage) in [(1usize, 2u16), (2, 6)] {
        if avant & bit != voulu & bit {
            let rid = dev(usage, voulu & bit != 0);
            unsafe { RegisterRawInputDevices(&rid, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32) };
        }
    }
}

fn parler(bas: bool) {
    if PARLER_BAS.swap(bas, Ordering::Relaxed) != bas {
        send(Event::Parler(bas));
    }
}

/// Un mouvement de souris écouté seulement pour le bouton « parler » : la suite est lue par paquets,
/// toutes les 8 ms au plus tôt, au lieu d'un réveil par mouvement (1000 par seconde en jeu).
fn suite_souris(hwnd: HWND) {
    if ECOUTE_MOLETTE.load(Ordering::Relaxed) || !vk_souris(PARLER_VK.load(Ordering::Relaxed)) {
        return;
    }
    std::thread::sleep(std::time::Duration::from_millis(8));
    unsafe {
        let mut m: MSG = std::mem::zeroed();
        while PeekMessageW(&mut m, hwnd, WM_INPUT, WM_INPUT, PM_REMOVE) != 0 {
            entree_brute(hwnd, m.lParam);
            DefWindowProcW(hwnd, m.message, m.wParam, m.lParam);
        }
    }
}

fn entree_brute(hwnd: HWND, lp: LPARAM) {
    unsafe {
        let mut ri: RAWINPUT = std::mem::zeroed();
        let mut n = std::mem::size_of::<RAWINPUT>() as u32;
        if GetRawInputData(lp as HRAWINPUT, RID_INPUT, &mut ri as *mut _ as *mut _, &mut n, std::mem::size_of::<RAWINPUTHEADER>() as u32) == u32::MAX {
            return;
        }
        let vk = PARLER_VK.load(Ordering::Relaxed);
        if ri.header.dwType == RIM_TYPEKEYBOARD {
            let k = ri.data.keyboard;
            if vk != 0 && k.VKey as u32 == vk {
                parler(k.Flags as u32 & RI_KEY_BREAK == 0);
            }
            return;
        }
        if ri.header.dwType != RIM_TYPEMOUSE {
            return;
        }
        let b = ri.data.mouse.Anonymous.Anonymous;
        let f = b.usButtonFlags as u32;
        if vk_souris(vk) {
            let (bas, haut) = match vk {
                4 => (RI_MOUSE_MIDDLE_BUTTON_DOWN, RI_MOUSE_MIDDLE_BUTTON_UP),
                5 => (RI_MOUSE_BUTTON_4_DOWN, RI_MOUSE_BUTTON_4_UP),
                _ => (RI_MOUSE_BUTTON_5_DOWN, RI_MOUSE_BUTTON_5_UP),
            };
            if f & bas != 0 {
                parler(true);
            } else if f & haut != 0 {
                parler(false);
            }
        }
        if !ECOUTE_MOLETTE.load(Ordering::Relaxed) {
            return;
        }
        if !sur_icone(hwnd) {
            return ecouter(hwnd, false);
        }
        if f & RI_MOUSE_WHEEL != 0 {
            let d = b.usButtonData as i16 as i32;
            let crans = if d.abs() >= 120 { d / 120 } else { d.signum() };
            send(Event::Molette(crans));
        }
    }
}

unsafe extern "system" fn premier_plan(_h: HWINEVENTHOOK, _ev: u32, hwnd: HWND, _o: i32, _c: i32, _t: u32, _ms: u32) {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid == 0 {
        return;
    }
    crate::hud::overlay::commander(crate::hud::overlay::PREMIER);
    if let Some(exe) = exe_of(pid) {
        send(Event::PremierPlan(pid, exe, hwnd as isize));
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    static TASKBAR: AtomicIsize = AtomicIsize::new(0);
    match msg {
        WM_TRAY => {
            match (lp as u32) & 0xffff {
                WM_LBUTTONUP => send(Event::Basculer),
                WM_RBUTTONUP | WM_CONTEXTMENU => menu(hwnd),
                WM_MOUSEMOVE
                    if !ECOUTE_MOLETTE.load(Ordering::Relaxed) => {
                        ecouter(hwnd, true);
                    }
                _ => {}
            }
            0
        }
        WM_INPUT => {
            entree_brute(hwnd, lp);
            let r = unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
            suite_souris(hwnd);
            r
        }
        WM_HOTKEY => {
            let i = wp;
            // (en essai : jamais le vrai écran)
            if i == URGENCE.load(Ordering::Relaxed) && !crate::stockage::essai() {
                crate::ecran::ecran::urgence(); // même si l'interface est bloquée
            }
            if i == URGENCE.load(Ordering::Relaxed) || i == RETABLIR.load(Ordering::Relaxed) {
                crate::nu::urgence();
            }
            send(Event::Raccourci(i));
            0
        }
        WM_SET_HOTKEY => {
            let liste = RACCOURCIS.lock().map(|r| r.clone()).unwrap_or_default();
            for i in 0..64 {
                unsafe { UnregisterHotKey(hwnd, i) };
            }
            for (i, (m, vk, rep)) in liste.iter().enumerate() {
                if *vk == 0 {
                    continue;
                }
                let m = m | if *rep { 0 } else { 0x4000 /* MOD_NOREPEAT */ };
                if unsafe { RegisterHotKey(hwnd, i as i32, m, *vk) } == 0 {
                    send(Event::RaccourciRefuse(i));
                }
            }
            0
        }
        WM_SET_PARLER => {
            PARLER_BAS.store(false, Ordering::Relaxed);
            ecouter(hwnd, ECOUTE_MOLETTE.load(Ordering::Relaxed));
            0
        }
        WM_SET_TIP => {
            let mut nid = base(hwnd);
            nid.uFlags = NIF_TIP | NIF_ICON;
            nid.hIcon = icone_actuelle();
            copy_into(&mut nid.szTip, &tip());
            unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
            0
        }
        WM_SHOW_TOAST => {
            toast_montrer();
            0
        }
        // verrouillage de la session (WTSRegisterSessionNotification) : 7 = verrouillée, 8 = déverrouillée
        0x02B1 => {
            match wp {
                7 => send(Event::Session(true)),
                8 => send(Event::Session(false)),
                _ => {}
            }
            0
        }
        WM_DISPLAYCHANGE => {
            send(Event::Systeme(Systeme::Affichage));
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_POWERBROADCAST => {
            match wp as u32 {
                PBT_APMRESUMEAUTOMATIC => send(Event::Systeme(Systeme::Veille)),
                PBT_POWERSETTINGCHANGE => {
                    let p = lp as *const windows_sys::Win32::System::Power::POWERBROADCAST_SETTING;
                    // écran rallumé (l'état est envoyé une fois à l'inscription : sans effet)
                    if !p.is_null() && unsafe { meme_guid(&(*p).PowerSetting, &ETAT_ECRAN) && (*p).DataLength >= 4 && (*p).Data[0] == 1 } {
                        send(Event::Systeme(Systeme::EcranAllume));
                    }
                }
                _ => {}
            }
            1
        }
        _ => {
            // l'Explorateur a redémarré : remettre l'icône
            if msg != 0 && msg as isize == TASKBAR.load(Ordering::Relaxed) {
                icon(hwnd, true);
            }
            if msg == WM_CREATE {
                TASKBAR.store(unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) } as isize, Ordering::Relaxed);
            }
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
    }
}

// --- toast -----------------------------------------------------------------------------------

fn echelle() -> i32 {
    unsafe { GetDpiForSystem() as i32 }
}

fn police() -> HFONT {
    let nom = wide("Segoe UI");
    unsafe { CreateFontW(-(15 * echelle() / 72), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, nom.as_ptr()) }
}

/// Zone de travail du moniteur principal (sans la barre des tâches), en pixels physiques.
pub fn zone_travail() -> (i32, i32, i32, i32) {
    let mut r: RECT = unsafe { std::mem::zeroed() };
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut _ as *mut _, 0) };
    (r.left, r.top, r.right, r.bottom)
}

fn toast_montrer() {
    let h = HWND_TOAST.load(Ordering::Relaxed) as HWND;
    if h.is_null() {
        return;
    }
    let Some(m) = TOASTS.lock().ok().and_then(|t| t.front().cloned()) else {
        unsafe { ShowWindow(h, SW_HIDE) };
        return;
    };
    let (texte, delai) = (m.texte, if m.court { 1400 } else { 6000 });
    unsafe {
        let dc = GetDC(h);
        let f = police();
        let old = SelectObject(dc, f as _);
        let w = wide(&texte);
        let mut sz = SIZE { cx: 0, cy: 0 };
        GetTextExtentPoint32W(dc, w.as_ptr(), w.len() as i32 - 1, &mut sz);
        SelectObject(dc, old);
        DeleteObject(f as _);
        ReleaseDC(h, dc);
        let k = echelle();
        let (pw, ph) = (sz.cx + 36 * k / 96, sz.cy + 20 * k / 96);
        let (_, _, r, b) = zone_travail();
        let m = 12 * k / 96;
        SetWindowPos(h, HWND_TOPMOST, r - pw - m, b - ph - m, pw, ph, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        InvalidateRect(h, std::ptr::null(), 1);
        SetTimer(h, 1, delai, None);
    }
}

unsafe extern "system" fn toast_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut r: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut r);
                // bleu nuit / crème (socle::theme, palette sombre)
                let fond = CreateSolidBrush(0x003A2213);
                FillRect(dc, &r, fond);
                DeleteObject(fond as _);
                let f = police();
                let old = SelectObject(dc, f as _);
                SetBkMode(dc, TRANSPARENT as _);
                SetTextColor(dc, 0x00F4ECE7);
                let mut w = wide(&TOASTS.lock().ok().and_then(|t| t.front().map(|m| m.texte.clone())).unwrap_or_default());
                DrawTextW(dc, w.as_mut_ptr(), -1, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                SelectObject(dc, old);
                DeleteObject(f as _);
                EndPaint(hwnd, &ps);
                0
            }
            WM_TIMER => {
                KillTimer(hwnd, 1);
                if let Ok(mut t) = TOASTS.lock() {
                    t.pop_front();
                }
                toast_montrer(); // le suivant, ou plus rien
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

// --- démarrage -------------------------------------------------------------------------------

pub fn start(sink: Sink) {
    *SINK.lock().unwrap_or_else(|e| e.into_inner()) = Some(sink);
    std::thread::Builder::new()
        .name("zone-notif".into())
        .spawn(|| unsafe {
            let inst = GetModuleHandleW(std::ptr::null());
            let class = wide("CentreZoneNotif");
            let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: inst, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
            RegisterClassW(&wc);
            // fenêtre jamais affichée (une fenêtre « message-only » ne reçoit ni TaskbarCreated
            // ni WM_DISPLAYCHANGE)
            let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), wide("Control").as_ptr(), WS_POPUP, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null());
            if hwnd.is_null() {
                return;
            }
            let tclass = wide("CentreToast");
            let wc = WNDCLASSW { lpfnWndProc: Some(toast_proc), hInstance: inst, lpszClassName: tclass.as_ptr(), hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW), ..std::mem::zeroed() };
            RegisterClassW(&wc);
            let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
            let t = CreateWindowExW(ex, tclass.as_ptr(), wide("").as_ptr(), WS_POPUP, 0, 0, 10, 10, std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null());
            if !t.is_null() {
                SetLayeredWindowAttributes(t, 0, 235, LWA_ALPHA);
                HWND_TOAST.store(t as isize, Ordering::Relaxed);
            }
            HWND_TRAY.store(hwnd as isize, Ordering::Relaxed);
            windows_sys::Win32::System::RemoteDesktop::WTSRegisterSessionNotification(hwnd, windows_sys::Win32::System::RemoteDesktop::NOTIFY_FOR_THIS_SESSION);
            windows_sys::Win32::System::Power::RegisterPowerSettingNotification(hwnd, &ETAT_ECRAN, 0 /* DEVICE_NOTIFY_WINDOW_HANDLE */);
            icon(hwnd, true);
            PostMessageW(hwnd, WM_SET_HOTKEY, 0, 0);
            PostMessageW(hwnd, WM_SET_PARLER, 0, 0);
            // app au premier plan : événement système, pas de sondage
            SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, std::ptr::null_mut(), Some(premier_plan), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            icon(hwnd, false);
        })
        .ok();
}

fn post(msg: u32, wp: usize, lp: isize) {
    let h = HWND_TRAY.load(Ordering::Relaxed);
    if h != 0 {
        unsafe { PostMessageW(h as HWND, msg, wp, lp) };
    }
}

pub fn set_tip(text: &str) {
    if let Ok(mut t) = TIP.lock() {
        if *t == text {
            return;
        }
        *t = text.to_string();
    }
    post(WM_SET_TIP, 0, 0);
}

/// Point de l'icône. Rien n'est redessiné s'il n'a pas changé.
pub fn set_pastille(p: Pastille) {
    if PASTILLE.swap(p as u32, Ordering::Relaxed) != p as u32 {
        post(WM_SET_TIP, 0, 0);
    }
}

/// Petit toast discret près de l'horloge (sans son, sans focus), en réponse à un geste.
pub fn toast(text: &str) {
    message(text, true);
}

/// Erreur, ou message que personne n'attend : assez long pour être lu, à son tour.
pub fn toast_long(text: &str) {
    message(text, false);
}

fn message(text: &str, court: bool) {
    if TOASTS.lock().is_ok_and(|mut t| ajouter(&mut t, Message { texte: text.to_string(), court })) {
        post(WM_SHOW_TOAST, 0, 0);
    }
}

pub fn set_menu(items: Vec<Item>) {
    if let Ok(mut m) = MENU.lock() {
        *m = items;
    }
}

/// (Ré)enregistre les raccourcis globaux. `urgence` : indice remis à la normale sur ce thread ;
/// `retablir` : de même pour le bureau fermé par « Windows nu ».
pub fn set_raccourcis(liste: Vec<Touche>, urgence: Option<usize>, retablir: Option<usize>) {
    if let Ok(mut r) = RACCOURCIS.lock() {
        *r = liste;
    }
    URGENCE.store(urgence.unwrap_or(usize::MAX), Ordering::Relaxed);
    RETABLIR.store(retablir.unwrap_or(usize::MAX), Ordering::Relaxed);
    post(WM_SET_HOTKEY, 0, 0);
}

/// Touche « maintenir pour parler » (touche virtuelle, 0 : aucune).
pub fn set_parler(vk: u32) {
    PARLER_VK.store(vk, Ordering::Relaxed);
    post(WM_SET_PARLER, 0, 0);
}

/// Prévient (`Event::Fin`) quand le processus se termine. Thread endormi, pas de sondage ; un jeu
/// protégé refuse cette attente : son existence est alors vérifiée toutes les 15 s.
pub fn attendre_fin(pid: u32) {
    use windows_sys::Win32::System::Threading::{INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    let _ = std::thread::Builder::new().name("fin-jeu".into()).spawn(move || {
        // SAFETY : poignée ouverte et fermée ici
        unsafe {
            let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if h.is_null() {
                guetter(std::time::Duration::from_secs(15), || nom_du_processus(pid));
            } else {
                WaitForSingleObject(h, INFINITE);
                CloseHandle(h);
            }
        }
        send(Event::Fin(pid));
    });
}

/// Attend que le programme de ce numéro ne soit plus là (ou que le numéro serve à un autre).
fn guetter(pas: std::time::Duration, nom: impl Fn() -> Option<String>) {
    let debut = nom();
    while debut.is_some() && nom() == debut {
        std::thread::sleep(pas);
    }
}

/// Nom de l'exe d'un processus, même protégé (liste des processus de Windows).
fn nom_du_processus(pid: u32) -> Option<String> {
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    // SAFETY : instantané fermé ici, structure locale de taille indiquée
    unsafe {
        let s = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if s == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(s, &mut e) != 0;
        while ok && e.th32ProcessID != pid {
            ok = Process32NextW(s, &mut e) != 0;
        }
        CloseHandle(s);
        let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
        ok.then(|| String::from_utf16_lossy(&e.szExeFile[..n]))
    }
}

pub fn stop() {
    let h = HWND_TRAY.load(Ordering::Relaxed);
    if h != 0 {
        icon(h as HWND, false);
    }
}

fn cle_run() -> Option<windows_sys::Win32::System::Registry::HKEY> {
    use windows_sys::Win32::System::Registry::*;
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let mut h = std::ptr::null_mut();
    (unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, KEY_SET_VALUE, &mut h) } == 0).then_some(h)
}

/// Démarrage avec Windows : HKCU\…\Run, valeur « Centre ». Écrit par l'exe lui-même
/// (lancé via explorer.exe, pour échapper à la virtualisation MSIX). Les entrées des anciennes
/// applis (Pénombre, Mixeur, HUD) sont retirées : le Centre les remplace.
/// Control est déjà lancé au démarrage de Windows.
pub fn autostart_actif() -> bool {
    use windows_sys::Win32::System::Registry::*;
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), wide("Centre").as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) == 0 }
}

pub fn autostart(on: bool) {
    use windows_sys::Win32::System::Registry::*;
    let Some(h) = cle_run() else { return };
    let name = wide("Centre");
    unsafe {
        if on {
            if let Ok(exe) = std::env::current_exe() {
                let v = wide(&format!("\"{}\" --demarrage", exe.display()));
                RegSetValueExW(h, name.as_ptr(), 0, REG_SZ, v.as_ptr() as *const u8, (v.len() * 2) as u32);
            }
        } else {
            RegDeleteValueW(h, name.as_ptr());
        }
        for ancien in ["Penombre", "Mixeur", "HUD"] {
            RegDeleteValueW(h, wide(ancien).as_ptr());
        }
        RegCloseKey(h);
    }
}

/// Renommage Centre → Control : la valeur Run « Centre » (nom gardé) qui lance encore l'ancien
/// `Centre.exe` est réécrite vers l'exe courant. Rien si elle n'existe pas ou vise autre chose.
pub fn migrer_run() {
    use windows_sys::Win32::System::Registry::*;
    let Ok(exe) = std::env::current_exe() else { return };
    let name = wide("Centre");
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let mut buf = [0u16; 1024];
    let mut n = (buf.len() * 2) as u32;
    let lu = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut n) } == 0;
    if !lu {
        return;
    }
    let v = String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)]);
    if !run_a_migrer(&v, &exe) {
        return;
    }
    let Some(h) = cle_run() else { return };
    let nv = wide(&format!("\"{}\" --demarrage", exe.display()));
    unsafe {
        RegSetValueExW(h, name.as_ptr(), 0, REG_SZ, nv.as_ptr() as *const u8, (nv.len() * 2) as u32);
        RegCloseKey(h);
    }
}

/// La commande Run vise-t-elle l'ancien `Centre.exe`, alors que l'exe courant est un autre ?
fn run_a_migrer(commande: &str, exe: &std::path::Path) -> bool {
    let c = commande.to_lowercase();
    let cible = c.trim_start_matches('"').split(".exe").next().unwrap_or("").to_string() + ".exe";
    cible.ends_with("\\centre.exe") && !cible.eq_ignore_ascii_case(&exe.display().to_string())
}

/// Chemin de l'exe d'un processus.
pub fn exe_of(pid: u32) -> Option<String> {
    use windows_sys::Win32::System::Threading::*;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, b.as_mut_ptr(), &mut n) != 0;
        CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&b[..n as usize]))
    }
}

/// La fenêtre couvre-t-elle tout son écran ?
pub fn plein_ecran(hwnd: isize) -> bool {
    unsafe {
        let h = hwnd as HWND;
        let mut r: RECT = std::mem::zeroed();
        if h.is_null() || GetWindowRect(h, &mut r) == 0 {
            return false;
        }
        let m = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(m, &mut mi) != 0 && r.left <= mi.rcMonitor.left && r.top <= mi.rcMonitor.top && r.right >= mi.rcMonitor.right && r.bottom >= mi.rcMonitor.bottom
    }
}

/// Fenêtre au premier plan maintenant : (pid, exe, poignée).
pub fn premier_plan_actuel() -> Option<(u32, String, isize)> {
    unsafe {
        let h = GetForegroundWindow();
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        Some((pid, exe_of(pid)?, h as isize))
    }
}

/// Exe de l'appli au premier plan ; pour une appli du Store, le sien et pas celui de son cadre
/// (`ApplicationFrameHost.exe`).
pub fn exe_premier_plan() -> Option<String> {
    let (pid, exe, h) = premier_plan_actuel()?;
    if cle(&exe) != "applicationframehost" {
        return Some(exe);
    }
    let mut enfant = std::ptr::null_mut();
    loop {
        // SAFETY : parcours des fenêtres enfants, sans pointeur gardé
        enfant = unsafe { FindWindowExW(h as HWND, enfant, std::ptr::null(), std::ptr::null()) };
        if enfant.is_null() {
            return Some(exe);
        }
        let mut p = 0u32;
        unsafe { GetWindowThreadProcessId(enfant, &mut p) };
        if p != pid && let Some(e) = exe_of(p) {
            return Some(e);
        }
    }
}

/// Pas le moment d'afficher quoi que ce soit : plein écran, présentation, session verrouillée,
/// heures calmes (avis de Windows), ou fenêtre du premier plan qui couvre son écran.
pub fn occupe() -> bool {
    let mut s = 0;
    // SAFETY : valeur de sortie locale
    let libre = unsafe { SHQueryUserNotificationState(&mut s) } != 0 || s == QUNS_ACCEPTS_NOTIFICATIONS;
    // le Bureau couvre aussi l'écran : ce n'est pas du plein écran
    !libre || premier_plan_actuel().is_some_and(|(_, exe, h)| cle(&exe) != "explorer" && plein_ecran(h))
}

/// Noir pur : Windows éteint l'écran, qui se rallume au moindre mouvement de souris.
pub fn eteindre_ecran() {
    post(WM_SYSCOMMAND, SC_MONITORPOWER as usize, 2);
}

/// Clé d'un exe : nom de fichier sans `.exe`, en minuscules (`C:\x\Valorant.exe` → `valorant`).
pub fn cle(exe: &str) -> String {
    let nom = exe.rsplit(['\\', '/']).next().unwrap_or(exe).to_lowercase();
    nom.strip_suffix(".exe").unwrap_or(&nom).to_string()
}

/// Le raccourci « Rétablir » (ou « Urgence ») tel que Windows l'annonce à ce fil.
#[cfg(test)]
pub fn essai_touche(urgence: bool) {
    set_raccourcis(vec![(0, 0, false); 2], Some(0), Some(1));
    // SAFETY : ce message ne se sert pas de la fenêtre
    unsafe { wndproc(std::ptr::null_mut(), WM_HOTKEY, !urgence as usize, 0) };
}

#[cfg(test)]
mod tests_icone {
    /// `CENTRE_PLANCHE=<fichier.png>` : les quatre états à 16, 20, 24 et 32 px, agrandis sans lissage,
    /// sur une barre des tâches sombre puis claire.
    #[test]
    fn icone_d_etat() {
        let i = |px, p| super::dessiner_icone(px, p).unwrap();
        for (p, c) in [(1, [0xE5, 0x3B, 0x3B, 255]), (2, [0x4F, 0xB4, 0xFF, 255]), (3, [0xFF, 0xB8, 0x2E, 255])] {
            assert_eq!(i(16, p).get_pixel(12, 12).0, c, "point plein à 16 px");
            assert_eq!(i(32, p).get_pixel(4, 16), i(32, 1).get_pixel(4, 16), "le reste de l'icône ne change pas");
        }
        let Some(f) = std::env::var_os("CENTRE_PLANCHE") else { return };
        let (z, case) = (6, 32 * 6 + 24);
        let mut out = image::RgbaImage::new(case * 4, case * 8);
        for (b, fond) in [[32u8, 32, 32, 255], [238, 238, 238, 255]].into_iter().enumerate() {
            for (t, px) in [16u32, 20, 24, 32].into_iter().enumerate() {
                for p in 0..4u32 {
                    let base = image::load_from_memory(include_bytes!("../assets/icon64.png")).unwrap().to_rgba8();
                    let img = if p == 0 { image::imageops::resize(&base, px, px, image::imageops::FilterType::Lanczos3) } else { i(px, p) };
                    let mut c = image::RgbaImage::from_pixel(case, case, image::Rgba(fond));
                    let g = image::imageops::resize(&img, px * z, px * z, image::imageops::FilterType::Nearest);
                    image::imageops::overlay(&mut c, &g, 12, 12);
                    image::imageops::replace(&mut out, &c, (p * case) as i64, ((b * 4 + t) as u32 * case) as i64);
                }
            }
        }
        out.save(f).unwrap();
    }
}

#[cfg(test)]
mod tests_run {
    #[test]
    fn run_renomme() {
        let exe = std::path::Path::new(r"C:\Dev\centre\dist\Control.exe");
        assert!(super::run_a_migrer(r#""C:\Dev\centre\dist\Centre.exe" --demarrage"#, exe));
        assert!(!super::run_a_migrer(r#""C:\Dev\centre\dist\Control.exe" --demarrage"#, exe));
        assert!(!super::run_a_migrer(r#""C:\Autre\Truc.exe""#, exe));
        assert!(!super::run_a_migrer(r#""C:\Dev\centre\dist\Centre.exe" --demarrage"#, std::path::Path::new(r"C:\Dev\centre\dist\Centre.exe")));
    }
}

#[cfg(test)]
mod tests_messages {
    use super::*;

    /// Une erreur reste lisible, un geste ne l'efface pas, les réponses se remplacent.
    #[test]
    fn erreur_puis_volume() {
        let mut f = VecDeque::new();
        let m = |t: &str, court| Message { texte: t.into(), court };
        assert!(ajouter(&mut f, m("Volume 42 %", true)));
        assert!(ajouter(&mut f, m("Volume 46 %", true)), "la réponse suivante prend la place");
        assert!(ajouter(&mut f, m("Plan refusé", false)), "l'erreur aussi");
        assert!(!ajouter(&mut f, m("Volume 50 %", true)));
        assert!(!ajouter(&mut f, m("Volume 54 %", true)));
        assert!(!ajouter(&mut f, m("Sortie introuvable", false)));
        assert!(!ajouter(&mut f, m("Plan refusé", false)), "déjà à l'écran");
        let v: Vec<&str> = f.iter().map(|x| x.texte.as_str()).collect();
        assert_eq!(v, ["Plan refusé", "Volume 54 %", "Sortie introuvable"]);
    }

    /// Jeu protégé (poignée refusée) : sa fin est vue quand même, numéro réutilisé compris.
    #[test]
    fn fin_d_un_jeu_protege() {
        for fin in [None, Some("autre.exe".to_string())] {
            let n = std::cell::Cell::new(0);
            guetter(std::time::Duration::ZERO, || {
                n.set(n.get() + 1);
                if n.get() < 5 { Some("jeu.exe".into()) } else { fin.clone() }
            });
            assert_eq!(n.get(), 5);
        }
        assert!(nom_du_processus(std::process::id()).is_some_and(|n| n.to_lowercase().starts_with("control")));
        assert_eq!(nom_du_processus(u32::MAX), None);
    }
}
