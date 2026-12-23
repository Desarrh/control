//! Micro : couper tous les micros d'un raccourci, voyant à l'écran, « maintenir pour parler ».
//! Règle n° 0 : en mode test et dans les tests, seul `Faux` est utilisé, aucune fenêtre n'est créée.

use crate::{avis, raccourcis, stockage, tray};
use egui::{Button, Color32, RichText, vec2};
use serde::{Deserialize, Serialize};
use socle::theme::Palette as Colors;
use socle::tr;
use std::time::{Duration, Instant};

/// Un micro actif.
#[derive(Clone, Debug, PartialEq)]
pub struct Micro {
    pub id: String,
    pub nom: String,
    pub coupe: bool,
    /// 0 à 1
    pub niveau: f32,
}

pub trait Micros {
    fn liste(&mut self) -> Result<Vec<Micro>, String>;
    /// coupe ou rétablit tous les micros actifs, sauf ceux de `sauf` (identifiants)
    fn couper(&mut self, c: bool, sauf: &[String]) -> Result<(), String>;
    /// niveau d'un micro, 0 à 1
    fn regler(&mut self, id: &str, v: f32) -> Result<(), String>;
}

// ---------------------------------------------------------------------------------------------
// Faux : état en mémoire.

pub struct Faux(Vec<Micro>);

impl Faux {
    pub fn new(noms: &[&str]) -> Self {
        Faux(noms.iter().map(|n| Micro { id: n.to_lowercase(), nom: n.to_string(), coupe: false, niveau: 0.8 }).collect())
    }
}

impl Micros for Faux {
    fn liste(&mut self) -> Result<Vec<Micro>, String> {
        Ok(self.0.clone())
    }
    fn couper(&mut self, c: bool, sauf: &[String]) -> Result<(), String> {
        self.0.iter_mut().filter(|m| !sauf.contains(&m.id)).for_each(|m| m.coupe = c);
        Ok(())
    }
    fn regler(&mut self, id: &str, v: f32) -> Result<(), String> {
        self.0.iter_mut().filter(|m| m.id == id).for_each(|m| m.niveau = v);
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// Win : WASAPI (points de capture actifs).

struct Win;

mod win {
    use super::{Micro, Micros, Win};
    use crate::son::audio::wasapi;
    use std::ffi::c_void;
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{DEVICE_STATE_ACTIVE, IMMDevice, eCapture};
    use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
    use windows::Win32::System::Com::{CLSCTX_ALL, CoTaskMemFree, STGM_READ};
    use windows::core::PWSTR;

    fn es(e: windows::core::Error) -> String {
        e.to_string()
    }

    fn texte(p: PWSTR) -> String {
        unsafe {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const c_void));
            s
        }
    }

    fn appareils() -> Result<Vec<IMMDevice>, String> {
        wasapi::com()?;
        unsafe {
            let col = wasapi::enumerator().map_err(es)?.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE).map_err(es)?;
            Ok((0..col.GetCount().map_err(es)?).filter_map(|i| col.Item(i).ok()).collect())
        }
    }

    fn nom(d: &IMMDevice) -> windows::core::Result<String> {
        unsafe {
            let mut v = d.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?;
            let s = PropVariantToStringAlloc(&v).map(texte);
            let _ = PropVariantClear(&mut v);
            s
        }
    }

    impl Micros for Win {
        fn liste(&mut self) -> Result<Vec<Micro>, String> {
            Ok(appareils()?
                .iter()
                .filter_map(|d| unsafe {
                    let v: IAudioEndpointVolume = d.Activate(CLSCTX_ALL, None).ok()?;
                    Some(Micro { id: d.GetId().map(texte).ok()?, nom: nom(d).unwrap_or_default(), coupe: v.GetMute().ok()?.as_bool(), niveau: v.GetMasterVolumeLevelScalar().unwrap_or(1.0) })
                })
                .collect())
        }
        fn couper(&mut self, c: bool, sauf: &[String]) -> Result<(), String> {
            let mut err = None;
            for d in appareils()? {
                if unsafe { d.GetId() }.map(texte).is_ok_and(|id| sauf.contains(&id)) {
                    continue;
                }
                let r = unsafe { d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }.and_then(|v| unsafe { v.SetMute(c, std::ptr::null()) });
                if let Err(e) = r {
                    err = Some(es(e));
                }
            }
            err.map_or(Ok(()), Err)
        }
        fn regler(&mut self, id: &str, v: f32) -> Result<(), String> {
            let d = appareils()?.into_iter().find(|d| unsafe { d.GetId() }.map(texte).is_ok_and(|x| x == id)).ok_or_else(|| socle::tr!("Micro introuvable").to_string())?;
            unsafe { d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).and_then(|x| x.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null())) }.map_err(es)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Voyant : petite fenêtre GDI à part (thread et boucle de messages propres), sans focus ni clic.

mod voyant {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    /// 0 caché, 1 rouge (coupé), 2 vert (parole)
    static ETAT: AtomicU32 = AtomicU32::new(0);
    /// 0 haut gauche, 1 haut droite, 2 bas gauche, 3 bas droite
    static COIN: AtomicU32 = AtomicU32::new(1);
    static HWND_V: AtomicIsize = AtomicIsize::new(0);
    static LANCE: AtomicBool = AtomicBool::new(false);
    static TEXTE: Mutex<String> = Mutex::new(String::new());
    const WM_MAJ: u32 = WM_APP + 1;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn texte() -> String {
        TEXTE.lock().map(|t| t.clone()).unwrap_or_default()
    }

    fn police() -> HFONT {
        let k = unsafe { GetDpiForSystem() } as i32;
        unsafe { CreateFontW(-(13 * k / 72), 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr()) }
    }

    /// Met à jour l'état voulu ; la fenêtre n'est créée qu'au premier besoin.
    pub fn maj(etat: u32, coin: u32, texte: &str) {
        if etat == 0 && !LANCE.load(Ordering::Relaxed) {
            return;
        }
        ETAT.store(etat, Ordering::Relaxed);
        COIN.store(coin, Ordering::Relaxed);
        if let Ok(mut t) = TEXTE.lock() {
            *t = texte.to_string();
        }
        if !LANCE.swap(true, Ordering::Relaxed) {
            let _ = std::thread::Builder::new().name("voyant-micro".into()).spawn(|| unsafe { boucle() });
            return;
        }
        let h = HWND_V.load(Ordering::Relaxed);
        if h != 0 {
            unsafe { PostMessageW(h as HWND, WM_MAJ, 0, 0) };
        }
    }

    /// Taille, position et visibilité d'après l'état courant.
    unsafe fn appliquer(hwnd: HWND) {
        unsafe {
            if ETAT.load(Ordering::Relaxed) == 0 {
                ShowWindow(hwnd, SW_HIDE);
                return;
            }
            let k = GetDpiForSystem() as i32;
            let u = |n: i32| n * k / 96;
            let dc = GetDC(hwnd);
            let f = police();
            let old = SelectObject(dc, f as _);
            let w = wide(&texte());
            let mut sz = SIZE { cx: 0, cy: 0 };
            GetTextExtentPoint32W(dc, w.as_ptr(), w.len() as i32 - 1, &mut sz);
            SelectObject(dc, old);
            DeleteObject(f as _);
            ReleaseDC(hwnd, dc);
            let h = sz.cy + u(14);
            let l = h + sz.cx + u(16);
            let (g, t, d, b) = crate::tray::zone_travail();
            let m = u(12);
            let c = COIN.load(Ordering::Relaxed);
            let x = if c.is_multiple_of(2) { g + m } else { d - l - m };
            let y = if c < 2 { t + m } else { b - h - m };
            SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, l + 1, h + 1, h, h), 1);
            SetWindowPos(hwnd, HWND_TOPMOST, x, y, l, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            InvalidateRect(hwnd, std::ptr::null(), 1);
        }
    }

    unsafe fn dessiner(hwnd: HWND) {
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut r);
            // COLORREF = 0x00BBGGRR : rouge #E53B3B, vert #00D400
            let fond = CreateSolidBrush(if ETAT.load(Ordering::Relaxed) == 2 { 0x0000_D400 } else { 0x003B_3BE5 });
            FillRect(dc, &r, fond);
            DeleteObject(fond as _);
            let blanc = 0x00FF_FFFF;
            let k = GetDpiForSystem() as i32;
            let u = |n: i32| n * k / 96;
            let h = r.bottom;
            // icône micro : corps, arc, pied ; barrée tant qu'il est coupé
            let s = h - u(14);
            let (cx, y0) = (h / 2, u(7));
            let stylo = CreatePen(PS_SOLID, u(2), blanc);
            let vieux_stylo = SelectObject(dc, stylo as _);
            let pinceau = CreateSolidBrush(blanc);
            let vieux = SelectObject(dc, pinceau as _);
            RoundRect(dc, cx - s / 6, y0, cx + s / 6, y0 + s * 11 / 20, s / 3, s / 3);
            SelectObject(dc, GetStockObject(NULL_BRUSH));
            Arc(dc, cx - s * 3 / 10, y0 + s * 3 / 20, cx + s * 3 / 10, y0 + s * 17 / 20, cx - s * 3 / 10, y0 + s / 2, cx + s * 3 / 10, y0 + s / 2);
            MoveToEx(dc, cx, y0 + s * 17 / 20, std::ptr::null_mut());
            LineTo(dc, cx, y0 + s);
            if ETAT.load(Ordering::Relaxed) == 1 {
                let large = CreatePen(PS_SOLID, u(3), blanc);
                SelectObject(dc, large as _);
                MoveToEx(dc, cx - s / 2, y0 + s / 12, std::ptr::null_mut());
                LineTo(dc, cx + s / 2, y0 + s);
                SelectObject(dc, stylo as _);
                DeleteObject(large as _);
            }
            SelectObject(dc, vieux);
            SelectObject(dc, vieux_stylo);
            DeleteObject(pinceau as _);
            DeleteObject(stylo as _);
            // texte
            let f = police();
            let old = SelectObject(dc, f as _);
            SetBkMode(dc, TRANSPARENT as _);
            SetTextColor(dc, blanc);
            let mut t = wide(&texte());
            let mut zone = RECT { left: h, top: 0, right: r.right - u(8), bottom: h };
            DrawTextW(dc, t.as_mut_ptr(), -1, &mut zone, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            SelectObject(dc, old);
            DeleteObject(f as _);
            EndPaint(hwnd, &ps);
        }
    }

    unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe {
            match msg {
                WM_PAINT => {
                    dessiner(hwnd);
                    0
                }
                WM_MAJ | WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
                    appliquer(hwnd);
                    0
                }
                WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
                _ => DefWindowProcW(hwnd, msg, wp, lp),
            }
        }
    }

    unsafe fn boucle() {
        unsafe {
            let inst = GetModuleHandleW(std::ptr::null());
            let classe = wide("CentreVoyantMicro");
            let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: inst, lpszClassName: classe.as_ptr(), ..std::mem::zeroed() };
            RegisterClassW(&wc);
            let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
            let h = CreateWindowExW(ex, classe.as_ptr(), wide("").as_ptr(), WS_POPUP, 0, 0, 10, 10, std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null());
            if h.is_null() {
                LANCE.store(false, Ordering::Relaxed);
                return;
            }
            SetLayeredWindowAttributes(h, 0, 235, LWA_ALPHA);
            HWND_V.store(h as isize, Ordering::Relaxed);
            appliquer(h);
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Module

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
struct Reglages {
    voyant: bool,
    /// 0 haut gauche, 1 haut droite, 2 bas gauche, 3 bas droite
    coin: u32,
    /// vide : désactivé
    touche_parler: String,
    /// son court quand le micro se coupe ou revient
    son: bool,
}

impl Default for Reglages {
    fn default() -> Self {
        Reglages { voyant: true, coin: 1, touche_parler: String::new(), son: true }
    }
}

/// Deux sons courts fabriqués ici : deux notes qui descendent (coupé) ou qui montent (rétabli).
/// Ils suivent le volume des sons système.
mod son {
    use std::sync::OnceLock;

    const HZ: u32 = 22050;

    /// Fichier WAV en mémoire (16 bits, mono), 130 ms, sans clic au début ni à la fin.
    pub fn wav(notes: [f32; 2]) -> Vec<u8> {
        let n = HZ as usize * 65 / 1000;
        let ech = notes.iter().flat_map(|f| {
            (0..n).flat_map(move |i| {
                let bord = i.min(n - i) as f32 / (n as f32 * 0.25);
                let v = (std::f32::consts::TAU * f * i as f32 / HZ as f32).sin() * bord.min(1.0) * 0.16;
                ((v * 32767.0) as i16).to_le_bytes()
            })
        });
        let taille = (2 * n * 2) as u32;
        let mut w = Vec::with_capacity(44 + taille as usize);
        w.extend(b"RIFF");
        w.extend((36 + taille).to_le_bytes());
        w.extend(b"WAVEfmt ");
        w.extend(16u32.to_le_bytes());
        w.extend([1u8, 0, 1, 0]); // PCM, un canal
        w.extend(HZ.to_le_bytes());
        w.extend((HZ * 2).to_le_bytes());
        w.extend([2u8, 0, 16, 0]);
        w.extend(b"data");
        w.extend(taille.to_le_bytes());
        w.extend(ech);
        w
    }

    #[link(name = "winmm")]
    unsafe extern "system" {
        fn PlaySoundW(son: *const u8, module: *const u8, drapeaux: u32) -> i32;
    }

    pub fn jouer(coupe: bool) {
        static SONS: OnceLock<[Vec<u8>; 2]> = OnceLock::new();
        let s = &SONS.get_or_init(|| [wav([440.0, 587.0]), wav([587.0, 392.0])])[coupe as usize];
        // SND_ASYNC | SND_NODEFAULT | SND_MEMORY | SND_SYSTEM
        // SAFETY : le son vit autant que le programme (lecture en arrière-plan)
        unsafe { PlaySoundW(s.as_ptr(), std::ptr::null(), 0x1 | 0x2 | 0x4 | 0x0020_0000) };
    }
}

/// Micros coupés par Control (identifiants), notés dans `micro-coupe.json` : après un plantage ou un
/// arrêt de Windows, l'urgence sait lesquels rouvrir.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Trace {
    coupes: Vec<String>,
    /// débranchés au moment de les rouvrir : ce sera à leur retour
    a_rouvrir: Vec<String>,
    /// coupés le temps d'une absence ou d'une scène, pas par un choix : rouverts au lancement
    temporaire: bool,
}

pub struct Module {
    micros: Box<dyn Micros>,
    liste: Vec<Micro>,
    r: Reglages,
    /// état voulu par le Centre
    coupe: bool,
    /// touche « parler » tenue : micros rétablis le temps de la parole
    parole: bool,
    test: bool,
    sale: bool,
    lu: Instant,
    /// ce que Control a coupé, aussi sur le disque
    trace: Trace,
    fichier: Option<std::path::PathBuf>,
    /// coupure demandée ici : un micro branché entre-temps est coupé aussi
    voulu: bool,
    /// sons demandés (vrai : coupé) ; en test ils ne sont que notés
    sons: Vec<bool>,
}

impl Module {
    pub fn new(test: bool) -> Self {
        let micros: Box<dyn Micros> = if test {
            Box::new(Faux::new(&["Headset mic", "Webcam mic"]))
        } else {
            match crate::son::audio::wasapi::com() {
                Ok(()) => Box::new(Win),
                Err(e) => {
                    avis::erreur(tr!("Micro : {e}", e = e));
                    Box::new(Faux::new(&[]))
                }
            }
        };
        // (tests : dossier partagé par tous, chacun ne lit que son propre fichier)
        let fichier = (!cfg!(test)).then(|| stockage::chemin("micro-coupe"));
        Self::avec(micros, fichier, test || stockage::essai())
    }

    fn avec(micros: Box<dyn Micros>, fichier: Option<std::path::PathBuf>, test: bool) -> Self {
        let trace: Trace = fichier.as_ref().map(|f| socle::settings::load_from(f)).unwrap_or_default();
        let mut m = Module { micros, liste: vec![], r: stockage::charger("micro"), coupe: false, parole: false, test, sale: false, lu: Instant::now(), trace, fichier, voulu: false, sons: vec![] };
        m.relire();
        m.voulu = m.coupe && !m.trace.coupes.is_empty();
        if m.trace.temporaire {
            m.couper_sans_son(false);
        }
        m.voyant();
        m
    }

    fn set_trace(&mut self, t: Trace) {
        if self.trace == t {
            return;
        }
        if let Some(f) = &self.fichier {
            if t == Trace::default() {
                let _ = std::fs::remove_file(f);
            } else {
                let _ = socle::settings::save_to(f, &t);
            }
        }
        self.trace = t;
    }

    /// Micros que l'utilisateur avait coupés lui-même : jamais rouverts à sa place. Sans trace d'une
    /// coupure d'ici, il demande à tout rouvrir : aucun.
    fn a_lui(&self) -> Vec<String> {
        if self.trace.coupes.is_empty() {
            return vec![];
        }
        self.liste.iter().filter(|m| m.coupe && !self.trace.coupes.contains(&m.id)).map(|m| m.id.clone()).collect()
    }

    /// Micro branché ou débranché : le nouveau suit l'état voulu.
    pub fn peripheriques(&mut self) {
        self.relire();
        self.voyant();
    }

    /// Relit les micros ; l'état voulu suit la réalité (« tous coupés »), sauf pendant la parole.
    fn relire(&mut self) {
        self.lu = Instant::now();
        let connus: Vec<String> = self.liste.iter().map(|m| m.id.clone()).collect();
        match self.micros.liste() {
            Ok(l) => self.liste = l,
            Err(e) => avis::erreur(tr!("Micro : {e}", e = e)),
        }
        let mut t = self.trace.clone();
        let nouveaux: Vec<String> = self.liste.iter().filter(|m| !m.coupe && !connus.contains(&m.id)).map(|m| m.id.clone()).collect();
        if self.voulu && !connus.is_empty() && !nouveaux.is_empty() {
            // branché pendant « tous coupés » (sauf tant que la touche « parler » est tenue)
            if self.parole || self.micros.couper(true, &self.sauf(&nouveaux)).is_ok() {
                t.coupes.extend(nouveaux);
                self.liste = self.micros.liste().unwrap_or_default();
            }
        }
        let revenus: Vec<String> = self.liste.iter().map(|m| m.id.clone()).filter(|id| t.a_rouvrir.contains(id)).collect();
        if !self.voulu && !revenus.is_empty() && self.micros.couper(false, &self.sauf(&revenus)).is_ok() {
            t.a_rouvrir.retain(|id| !revenus.contains(id));
            self.liste = self.micros.liste().unwrap_or_default();
        }
        self.set_trace(t);
        if !self.parole && !self.liste.is_empty() {
            self.coupe = self.liste.iter().all(|m| m.coupe);
            // rouvert dans Windows par l'utilisateur
            self.voulu &= self.coupe;
        }
    }

    /// Tous les micros sauf ceux-ci, tels que `couper` les attend.
    fn sauf(&self, seuls: &[String]) -> Vec<String> {
        self.liste.iter().map(|m| m.id.clone()).filter(|id| !seuls.contains(id)).collect()
    }

    fn voyant(&self) {
        if self.test {
            return;
        }
        let (etat, texte) = match (self.coupe && self.r.voyant, self.parole) {
            (false, _) => (0, ""),
            (true, false) => (1, tr!("Micro coupé")),
            (true, true) => (2, tr!("Micro ouvert")),
        };
        voyant::maj(etat, self.r.coin, texte);
    }

    pub fn est_coupe(&self) -> bool {
        self.coupe
    }

    /// Coupe ou rétablit, avec le son court si l'état change.
    pub fn couper(&mut self, c: bool) -> String {
        let avant = self.coupe;
        let t = self.couper_sans_son(c);
        if self.r.son && self.coupe != avant {
            if self.test {
                self.sons.push(self.coupe);
            } else {
                son::jouer(self.coupe);
            }
        }
        t
    }

    /// Absence, fermeture : personne n'attend de son.
    pub fn couper_sans_son(&mut self, c: bool) -> String {
        self.parole = false;
        let mut t = self.trace.clone();
        t.temporaire = false;
        let sauf = if c { vec![] } else { self.a_lui() };
        if c {
            // (déjà coupés par l'utilisateur avant nous : on n'y touchera pas en rétablissant)
            for m in self.liste.iter().filter(|m| !m.coupe && !self.trace.coupes.contains(&m.id)) {
                t.coupes.push(m.id.clone());
            }
            t.coupes.extend(std::mem::take(&mut t.a_rouvrir));
        } else {
            let la: Vec<&String> = self.liste.iter().map(|m| &m.id).collect();
            t.a_rouvrir.extend(std::mem::take(&mut t.coupes).into_iter().filter(|id| !la.contains(&id)));
        }
        // la trace d'abord : un plantage entre les deux ne laisse pas un micro coupé sans explication
        if c {
            self.set_trace(t.clone());
        }
        let err = self.micros.couper(c, &sauf).err();
        if !c {
            self.set_trace(t);
        }
        self.coupe = c;
        self.voulu = c;
        self.relire();
        self.voyant();
        match err {
            Some(e) => tr!("Micro : {e}", e = e),
            None => (if c { tr!("Micro coupé") } else { tr!("Micro actif") }).to_string(),
        }
    }

    pub fn basculer(&mut self) -> String {
        self.couper(!self.coupe)
    }

    /// La coupure en cours ne vaut que pour une absence ou une scène.
    pub fn temporaire(&mut self) {
        if self.voulu && !self.trace.coupes.is_empty() {
            self.set_trace(Trace { temporaire: true, ..self.trace.clone() });
        }
    }

    /// Maintenir pour parler : rétablit les micros tant que la touche est tenue, puis les recoupe.
    pub fn parler(&mut self, appuye: bool) {
        if !self.coupe || appuye == self.parole {
            return;
        }
        self.parole = appuye;
        if let Err(e) = self.micros.couper(!appuye, &self.a_lui()) {
            avis::erreur(tr!("Micro : {e}", e = e));
        }
        self.voyant();
    }

    /// Touche virtuelle de « parler » (0 : aucune ou inconnue).
    pub fn touche_parler(&self) -> u32 {
        raccourcis::touche(&self.r.touche_parler).unwrap_or(0)
    }

    pub fn resume(&self) -> String {
        let n = self.liste.len();
        let etat = if self.coupe { tr!("Micro coupé") } else { tr!("Micro actif") };
        if n == 0 { format!("{etat} · {}", tr!("Aucun micro")) } else { format!("{etat} · {}", tr!("{n} micro|{n} micros", n = n)) }
    }

    /// Rétablit seulement si c'est le Centre qui a coupé (jamais un micro coupé par l'utilisateur).
    pub fn urgence(&mut self) {
        if !self.trace.coupes.is_empty() {
            self.couper_sans_son(false);
        }
    }

    pub fn cli(&mut self, _args: &[String]) -> Option<Result<String, String>> {
        None
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, pal: &Colors) {
        if self.lu.elapsed() > Duration::from_secs(1) {
            self.relire();
            self.voyant();
        }
        ui.ctx().request_repaint_after(Duration::from_secs(1));
        ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
        let largeur = ui.available_width().min(720.0);

        crate::dessin::section(ui, |ui| {
        let (texte, fond) = if self.coupe { (tr!("Rétablir"), Color32::from_rgb(0xE5, 0x3B, 0x3B)) } else { (tr!("Couper"), pal.soft) };
        let couleur = if self.coupe { Color32::WHITE } else { pal.text };
        if ui.add_sized([largeur, 56.0], Button::new(RichText::new(texte).size(18.0).color(couleur)).fill(fond)).clicked() {
            let t = self.basculer();
            avis::info(t);
        }
        ui.add_space(4.0);
        socle::ui::section_header(ui, pal, tr!("MICROS"));
        let mut regle = None;
        for m in &mut self.liste {
            ui.horizontal(|ui| {
                ui.set_height(crate::dessin::haut(ui, 34.0));
                let nom = (largeur * 0.45).round();
                ui.allocate_ui_with_layout(vec2(nom, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_width(nom);
                    let c = if m.coupe { pal.muted } else { pal.text };
                    ui.add(egui::Label::new(RichText::new(&m.nom).color(c)).truncate()).on_hover_text(&m.nom);
                });
                // niveau du micro, comme le volume d'une appli dans l'onglet Son
                let mut v = m.niveau * 100.0;
                let mut bouge = crate::dessin::curseur(ui, &mut v, 0.0..=100.0, largeur - nom - 110.0).changed();
                let n = crate::dessin::crans(ui, ui.min_rect(), egui::Id::unique(("micro.molette", &m.id)));
                if n != 0.0 {
                    v = (v + 2.0 * n).clamp(0.0, 100.0);
                    bouge = true;
                }
                if bouge {
                    m.niveau = v / 100.0;
                    regle = Some((m.id.clone(), m.niveau));
                }
                let (t, c) = if m.coupe { (tr!("coupé").to_string(), Color32::from_rgb(0xE5, 0x3B, 0x3B)) } else { (format!("{} %", v.round()), pal.muted) };
                ui.label(RichText::new(t).color(c));
            });
        }
        if let Some((id, v)) = regle
            && let Err(e) = self.micros.regler(&id, v) {
                avis::erreur(tr!("Micro : {e}", e = e));
            }
        if self.liste.is_empty() {
            ui.label(RichText::new(tr!("Aucun")).color(pal.muted));
        }
        });
        let mut change = false;
        crate::dessin::section(ui, |ui| {
        socle::ui::section_header(ui, pal, tr!("VOYANT"));
        let mut v = usize::from(!self.r.voyant);
        if socle::ui::segmented(ui, pal, &mut v, &[(None, tr!("Affiché")), (None, tr!("Masqué"))]) {
            self.r.voyant = v == 0;
            change = true;
        }
        let mut c = self.r.coin as usize;
        if socle::ui::segmented(ui, pal, &mut c, &[(None, tr!("Haut gauche")), (None, tr!("Haut droite")), (None, tr!("Bas gauche")), (None, tr!("Bas droite"))]) {
            self.r.coin = c as u32;
            change = true;
        }
        change |= ui.checkbox(&mut self.r.son, tr!("Son")).changed();
        });
        crate::dessin::section(ui, |ui| {
        socle::ui::section_header(ui, pal, tr!("PUSH-TO-TALK"));
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr!("Touche")).color(pal.muted));
            let avant = self.touche_parler();
            if ui.add(egui::TextEdit::singleline(&mut self.r.touche_parler).desired_width(140.0).hint_text(socle::i18n::keys("Souris5"))).on_hover_text(tr!("Souris5, F13, VerrMaj… · vide : aucune")).changed() {
                change = true;
                if self.touche_parler() != avant && !self.test {
                    tray::set_parler(self.touche_parler());
                }
            }
            if !self.r.touche_parler.trim().is_empty() && self.touche_parler() == 0 {
                ui.label(RichText::new(tr!("Touche inconnue")).color(pal.del));
            }
        });
        });
        if change {
            self.sale = true;
            self.voyant();
        }
    }

    pub fn tick(&mut self) -> Option<Duration> {
        None
    }

    pub fn flush(&mut self) {
        if self.sale {
            self.sale = false;
            if let Err(e) = stockage::sauver("micro", &self.r) {
                avis::erreur(e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actifs(m: &mut Module) -> usize {
        m.micros.liste().unwrap().iter().filter(|x| !x.coupe).count()
    }

    #[test]
    fn couper_et_basculer() {
        let mut m = Module::new(true);
        assert!(!m.est_coupe());
        assert_eq!(m.basculer(), tr!("Micro coupé"));
        assert!(m.est_coupe());
        assert_eq!(actifs(&mut m), 0);
        assert_eq!(m.basculer(), tr!("Micro actif"));
        assert_eq!(actifs(&mut m), 2);
    }

    #[test]
    fn son_court_seulement_au_changement() {
        let mut m = Module::new(true);
        m.couper(false); // déjà actif
        m.basculer();
        m.couper(true); // déjà coupé
        m.parler(true);
        m.parler(false);
        m.basculer();
        assert_eq!(m.sons, [true, false]);
        m.couper_sans_son(true);
        m.r.son = false;
        m.basculer();
        assert_eq!(m.sons.len(), 2);
        let w = son::wav([440.0, 587.0]);
        assert_eq!(w.len(), 44 + u32::from_le_bytes(w[40..44].try_into().unwrap()) as usize);
        assert_eq!(&w[44..46], [0, 0], "pas de clic au début");
    }

    #[test]
    fn parler_retablit_puis_recoupe() {
        let mut m = Module::new(true);
        m.parler(true); // pas coupé : rien à faire
        assert!(!m.parole);
        m.couper(true);
        m.parler(true);
        assert!(m.est_coupe());
        assert_eq!(actifs(&mut m), 2);
        m.parler(false);
        assert_eq!(actifs(&mut m), 0);
        assert!(m.est_coupe());
    }

    #[test]
    fn niveau_d_un_micro() {
        let mut m = Module::new(true);
        let id = m.liste[1].id.clone();
        m.micros.regler(&id, 0.35).unwrap();
        m.couper(true);
        m.couper(false);
        assert_eq!(m.liste.iter().map(|x| x.niveau).collect::<Vec<_>>(), [0.8, 0.35], "couper ne touche pas au niveau");
    }

    #[test]
    fn urgence_retablit() {
        let mut m = Module::new(true);
        m.couper(true);
        m.urgence();
        assert!(!m.est_coupe());
        assert_eq!(actifs(&mut m), 2);
    }

    /// Le même Windows vu par deux lancements de Control : (identifiant, coupé, branché).
    #[derive(Clone)]
    struct Prises(std::rc::Rc<std::cell::RefCell<Vec<(&'static str, bool, bool)>>>);
    impl Prises {
        fn new(v: &[&'static str]) -> Self {
            Prises(std::rc::Rc::new(std::cell::RefCell::new(v.iter().map(|n| (*n, false, true)).collect())))
        }
        fn brancher(&self, i: usize, oui: bool) {
            self.0.borrow_mut()[i].2 = oui;
        }
        fn coupes(&self) -> Vec<bool> {
            self.0.borrow().iter().map(|x| x.1).collect()
        }
        fn lancer(&self, nom: &str) -> Module {
            let f = crate::essai::dossier("micro").join(format!("micro-coupe-{nom}.json"));
            Module::avec(Box::new(self.clone()), Some(f), true)
        }
    }
    impl Micros for Prises {
        fn liste(&mut self) -> Result<Vec<Micro>, String> {
            Ok(self.0.borrow().iter().filter(|x| x.2).map(|x| Micro { id: x.0.into(), nom: x.0.into(), coupe: x.1, niveau: 1.0 }).collect())
        }
        fn couper(&mut self, c: bool, sauf: &[String]) -> Result<(), String> {
            self.0.borrow_mut().iter_mut().filter(|x| x.2 && !sauf.iter().any(|s| s == x.0)).for_each(|x| x.1 = c);
            Ok(())
        }
        fn regler(&mut self, _: &str, _: f32) -> Result<(), String> {
            Ok(())
        }
    }

    /// Coupé, puis plantage ; relancé, il reste coupé (choix de l'utilisateur) mais l'urgence
    /// l'ouvre, sans toucher au micro que l'utilisateur avait coupé lui-même.
    #[test]
    fn urgence_apres_un_plantage() {
        let p = Prises::new(&["casque", "webcam"]);
        p.0.borrow_mut()[1].1 = true;
        p.lancer("plantage").couper(true);
        let mut m = p.lancer("plantage");
        assert!(m.est_coupe());
        m.urgence();
        assert_eq!(p.coupes(), [false, true]);
        let mut m = p.lancer("plantage");
        m.urgence();
        assert_eq!(p.coupes(), [false, true]);
        // coupés dans Windows, pas ici : l'urgence n'y touche pas
        p.0.borrow_mut()[0].1 = true;
        let mut m = p.lancer("plantage");
        assert!(m.est_coupe());
        m.urgence();
        assert_eq!(p.coupes(), [true, true]);
        // mais le bouton, si
        m.basculer();
        assert_eq!(p.coupes(), [false, false]);
    }

    /// Coupé par une absence, puis arrêt de Windows : rouvert au lancement suivant.
    #[test]
    fn coupure_d_absence_oubliee_au_lancement() {
        let p = Prises::new(&["casque"]);
        let mut m = p.lancer("absence");
        m.couper_sans_son(true);
        m.temporaire();
        drop(m);
        let m = p.lancer("absence");
        assert_eq!((m.est_coupe(), p.coupes()), (false, vec![false]));
    }

    /// Branché pendant « tous coupés », il est coupé aussi, et rouvert avec les autres.
    #[test]
    fn micro_branche_pendant_la_coupure() {
        let p = Prises::new(&["webcam", "casque"]);
        p.brancher(1, false);
        let mut m = p.lancer("branche");
        m.couper(true);
        p.brancher(1, true);
        m.peripheriques();
        assert_eq!((p.coupes(), m.est_coupe()), (vec![true, true], true));
        // débranché au moment de rouvrir : ce sera à son retour
        p.brancher(1, false);
        m.peripheriques();
        m.couper(false);
        assert_eq!(p.coupes(), [false, true]);
        p.brancher(1, true);
        m.peripheriques();
        assert_eq!(p.coupes(), [false, false]);
        // un micro rouvert dans Windows par l'utilisateur n'est pas recoupé
        m.couper(true);
        p.0.borrow_mut()[0].1 = false;
        m.peripheriques();
        assert_eq!((p.coupes(), m.est_coupe()), (vec![false, true], false));
        // parole en cours : le nouveau suivra au relâchement
        let p = Prises::new(&["webcam", "casque"]);
        p.brancher(1, false);
        let mut m = p.lancer("parole");
        m.couper(true);
        m.parler(true);
        p.brancher(1, true);
        m.peripheriques();
        m.parler(false);
        assert_eq!(p.coupes(), [true, true]);
    }

    #[test]
    fn touche_et_resume() {
        let mut m = Module::new(true);
        assert_eq!(m.touche_parler(), 0);
        m.r.touche_parler = "Souris5".into();
        assert_eq!(m.touche_parler(), 0x06);
        m.r.touche_parler = "n'importe quoi".into();
        assert_eq!(m.touche_parler(), 0);
        assert!(m.resume().contains('2'));
    }
}
