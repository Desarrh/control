//! Le vrai Windows pour la présence (jamais en essai) : inactivité, plein écran, charge du GPU
//! par processus (compteurs PDH « GPU Engine »), panneau média (SMTC), priorités, fermeture
//! polie des fenêtres (WM_CLOSE). Rien n'est jamais tué.

use super::Systeme;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::Performance::*;
use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetTickCount};
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Default)]
pub struct Win {
    /// requête PDH ouverte au premier usage (la 1re mesure sert de référence)
    pdh: Option<(PDH_HQUERY, PDH_HCOUNTER)>,
}

// SAFETY : la requête PDH n'est utilisée que par le thread de l'interface
unsafe impl Send for Win {}

/// pid → clé d'exe (`python`, `lm studio`…)
fn processus() -> HashMap<u32, String> {
    let mut v = HashMap::new();
    // SAFETY : instantané fermé ici, structure locale de taille indiquée
    unsafe {
        let s = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if s == INVALID_HANDLE_VALUE {
            return v;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(s, &mut e) != 0;
        while ok {
            let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            v.insert(e.th32ProcessID, crate::tray::cle(&String::from_utf16_lossy(&e.szExeFile[..n])));
            ok = Process32NextW(s, &mut e) != 0;
        }
        CloseHandle(s);
    }
    v
}

/// Sessions du panneau média, sur un thread MTA à part (comme Énergie).
fn medias<T: Send + 'static>(f: impl FnOnce(Vec<windows::Media::Control::GlobalSystemMediaTransportControlsSession>) -> T + Send + 'static) -> Option<T> {
    std::thread::spawn(move || {
        // SAFETY : initialisation COM du thread créé ici
        unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).ok().ok() };
        let s = windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager::RequestAsync().ok()?.join().ok()?.GetSessions().ok()?;
        Some(f(s.into_iter().collect()))
    })
    .join()
    .ok()
    .flatten()
}

fn joue(s: &windows::Media::Control::GlobalSystemMediaTransportControlsSession) -> bool {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus as Etat;
    s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|e| e == Etat::Playing)
}

/// Un programme se sert d'un micro en ce moment (appel, enregistrement). Lecture seule.
fn micro_utilise() -> bool {
    use crate::son::audio::wasapi;
    use windows::Win32::Media::Audio::{AudioSessionStateActive, DEVICE_STATE_ACTIVE, IAudioSessionManager2, eCapture};
    use windows::Win32::System::Com::CLSCTX_ALL;
    if wasapi::com().is_err() {
        return false;
    }
    // SAFETY : interfaces COM tenues par leurs types, sur ce thread
    let voir = || -> windows::core::Result<bool> {
        unsafe {
            let c = wasapi::enumerator()?.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
            for i in 0..c.GetCount()? {
                let Ok(s) = c.Item(i).and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)).and_then(|m| m.GetSessionEnumerator()) else { continue };
                if (0..s.GetCount()?).any(|k| s.GetSession(k).and_then(|x| x.GetState()).is_ok_and(|e| e == AudioSessionStateActive)) {
                    return Ok(true);
                }
            }
            Ok(false)
        }
    };
    voir().unwrap_or(false)
}

/// Un programme (lecteur, navigateur) demande à Windows de garder l'écran allumé. Ne compte pas
/// quand c'est notre propre anti-veille.
fn ecran_tenu() -> bool {
    use windows_sys::Win32::System::Power::{CallNtPowerInformation, ES_DISPLAY_REQUIRED, SystemExecutionState};
    if crate::energie::ecran_garde() {
        return false;
    }
    let mut e = 0u32;
    // SAFETY : lecture d'un entier local de la taille indiquée
    let r = unsafe { CallNtPowerInformation(SystemExecutionState, std::ptr::null(), 0, &mut e as *mut u32 as *mut _, 4) };
    r == 0 && e & ES_DISPLAY_REQUIRED != 0
}

impl Systeme for Win {
    fn maintenant(&self) -> Instant {
        Instant::now()
    }
    fn local(&self) -> (u32, u32, u32) {
        let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
        // SAFETY : structure locale
        unsafe { GetLocalTime(&mut t) };
        (t.wDayOfWeek as u32, t.wHour as u32, t.wMinute as u32)
    }
    fn jour(&self) -> String {
        let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
        // SAFETY : structure locale
        unsafe { GetLocalTime(&mut t) };
        format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
    }
    fn inactif(&self) -> Duration {
        let mut l = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        // SAFETY : structure locale de taille indiquée
        if unsafe { GetLastInputInfo(&mut l) } == 0 {
            return Duration::ZERO;
        }
        Duration::from_millis(unsafe { GetTickCount() }.wrapping_sub(l.dwTime) as u64)
    }
    fn plein_ecran(&self) -> bool {
        // le bureau couvre aussi tout l'écran : il ne compte pas
        crate::tray::premier_plan_actuel().is_some_and(|(_, exe, h)| crate::tray::cle(&exe) != "explorer" && crate::tray::plein_ecran(h))
    }
    fn occupe(&mut self) -> bool {
        ecran_tenu() || micro_utilise() || self.lecture()
    }
    fn gpu(&mut self, exes: &[String]) -> f32 {
        // SAFETY : requête PDH gardée ouverte, tampons locaux de tailles indiquées
        unsafe {
            if self.pdh.is_none() {
                let mut q = std::ptr::null_mut();
                if PdhOpenQueryW(std::ptr::null(), 0, &mut q) != 0 {
                    return 0.0;
                }
                let w: Vec<u16> = "\\GPU Engine(*)\\Utilization Percentage".encode_utf16().chain(Some(0)).collect();
                let mut c = std::ptr::null_mut();
                if PdhAddEnglishCounterW(q, w.as_ptr(), 0, &mut c) != 0 {
                    PdhCloseQuery(q);
                    return 0.0;
                }
                PdhCollectQueryData(q);
                self.pdh = Some((q, c));
                return 0.0;
            }
            let (q, c) = self.pdh.unwrap();
            PdhCollectQueryData(q);
            let (mut taille, mut n) = (0u32, 0u32);
            PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut taille, &mut n, std::ptr::null_mut());
            if taille == 0 {
                return 0.0;
            }
            let mut buf = vec![0u64; (taille as usize).div_ceil(8)];
            let p = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut taille, &mut n, p) != 0 {
                return 0.0;
            }
            let pids = processus();
            let mut total = 0.0;
            for i in std::slice::from_raw_parts(p, n as usize) {
                // instance « pid_1234_luid_…_engtype_3D »
                let nom = (0..).map(|k| *i.szName.add(k)).take_while(|&c| c != 0).collect::<Vec<u16>>();
                let nom = String::from_utf16_lossy(&nom);
                let pid = nom.strip_prefix("pid_").and_then(|r| r.split('_').next()).and_then(|x| x.parse::<u32>().ok());
                if pid.and_then(|p| pids.get(&p)).is_some_and(|k| exes.contains(k)) {
                    total += i.FmtValue.Anonymous.doubleValue;
                }
            }
            total.min(100.0) as f32
        }
    }
    fn pause_medias(&mut self) -> Vec<String> {
        medias(|v| v.into_iter().filter(joue).filter(|s| s.TryPauseAsync().and_then(|a| a.join()).unwrap_or(false)).filter_map(|s| s.SourceAppUserModelId().ok().map(|i| i.to_string())).collect()).unwrap_or_default()
    }
    fn reprendre_medias(&mut self, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        let ids = ids.to_vec();
        medias(move |v| {
            for s in v.into_iter().filter(|s| s.SourceAppUserModelId().is_ok_and(|i| ids.contains(&i.to_string()))) {
                let _ = s.TryPlayAsync().and_then(|a| a.join());
            }
        });
    }
    fn priorites(&mut self, hautes: &[String], basses: &[String]) -> Vec<(u32, u32)> {
        let mut v = vec![];
        let moi = std::process::id();
        for (pid, k) in processus() {
            let classe = if hautes.contains(&k) { ABOVE_NORMAL_PRIORITY_CLASS } else if basses.contains(&k) { IDLE_PRIORITY_CLASS } else { continue };
            if pid == moi {
                continue;
            }
            // SAFETY : poignée ouverte et fermée ici
            unsafe {
                let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_INFORMATION, 0, pid);
                if h.is_null() {
                    continue;
                }
                let avant = GetPriorityClass(h);
                if avant != 0 && avant != classe && SetPriorityClass(h, classe) != 0 {
                    v.push((pid, avant));
                }
                CloseHandle(h);
            }
        }
        v
    }
    fn retablir_priorites(&mut self, v: &[(u32, u32)]) {
        for &(pid, classe) in v {
            // SAFETY : poignée ouverte et fermée ici (le processus a pu finir : alors rien)
            unsafe {
                let h = OpenProcess(PROCESS_SET_INFORMATION, 0, pid);
                if !h.is_null() {
                    SetPriorityClass(h, classe);
                    CloseHandle(h);
                }
            }
        }
    }
    fn fermer(&mut self, exes: &[String]) {
        struct Ctx(HashMap<u32, String>, Vec<String>);
        unsafe extern "system" fn chaque(h: HWND, lp: LPARAM) -> windows_sys::core::BOOL {
            // SAFETY : `lp` pointe le contexte vivant pendant EnumWindows
            unsafe {
                let c = &*(lp as *const Ctx);
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, &mut pid);
                if IsWindowVisible(h) != 0 && GetWindow(h, GW_OWNER).is_null() && c.0.get(&pid).is_some_and(|k| c.1.contains(k)) {
                    PostMessageW(h, WM_CLOSE, 0, 0);
                }
            }
            1
        }
        let c = Ctx(processus(), exes.to_vec());
        // SAFETY : rappel synchrone, contexte vivant pendant l'appel
        unsafe { EnumWindows(Some(chaque), &c as *const Ctx as LPARAM) };
    }
    fn lecture(&mut self) -> bool {
        medias(|v| v.iter().any(joue)).unwrap_or(false)
    }
}
