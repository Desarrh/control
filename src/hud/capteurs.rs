//! CPU, RAM et GPU. Lus une fois par rafraîchissement, sur le thread principal (< 1 ms).
//!
//! GPU : NVML (`nvml.dll`, fourni avec le pilote NVIDIA), sinon compteurs PDH « GPU Engine »
//! (charge 3D) et « GPU Adapter Memory » (VRAM), sans température.
//! Température CPU : non affichée. Sans pilote noyau, Windows n'expose que la zone thermique
//! ACPI, qui n'est pas la température du processeur (27,8 °C fixes sur ce PC).

use std::ffi::c_void;
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows_sys::Win32::System::Performance::*;
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::GetSystemTimes;

#[derive(Clone, Copy, Debug, Default)]
pub struct Gpu {
    pub charge: Option<f32>,
    pub temp: Option<f32>,
    /// Utilisée, totale (octets).
    pub vram: Option<(u64, u64)>,
}

pub struct Capteurs {
    cpu_prec: (u64, u64),
    /// Chargés au premier affichage du GPU : HUD caché = pas de NVML en mémoire.
    gpu_src: Option<(Option<Nvml>, Option<Pdh>)>,
}

fn ft(f: FILETIME) -> u64 {
    (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
}

fn temps_cpu() -> (u64, u64) {
    let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut i, mut k, mut u) = (z, z, z);
    unsafe { GetSystemTimes(&mut i, &mut k, &mut u) };
    // noyau inclut l'inactivité
    (ft(i), ft(k) + ft(u))
}

impl Capteurs {
    pub fn new() -> Self {
        Capteurs { cpu_prec: temps_cpu(), gpu_src: None }
    }

    pub fn source_gpu(&self) -> &'static str {
        match &self.gpu_src {
            None => "pas encore lue",
            Some((Some(_), _)) => "NVML",
            Some((_, Some(_))) => "PDH",
            _ => "aucune",
        }
    }

    /// Charge CPU (%) depuis l'appel précédent.
    pub fn cpu(&mut self) -> f32 {
        let (i, t) = temps_cpu();
        let (di, dt) = (i - self.cpu_prec.0, t - self.cpu_prec.1);
        self.cpu_prec = (i, t);
        if dt == 0 { 0.0 } else { 100.0 * (dt - di.min(dt)) as f32 / dt as f32 }
    }

    pub fn gpu(&mut self) -> Gpu {
        let (nvml, pdh) = self.gpu_src.get_or_insert_with(|| {
            let n = Nvml::charger();
            let p = if n.is_none() { Pdh::new() } else { None };
            (n, p)
        });
        if let Some(n) = nvml {
            return n.lire();
        }
        pdh.as_mut().map(|p| p.lire()).unwrap_or_default()
    }
}

/// RAM utilisée et totale (octets).
pub fn ram() -> (u64, u64) {
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    unsafe { GlobalMemoryStatusEx(&mut m) };
    (m.ullTotalPhys - m.ullAvailPhys, m.ullTotalPhys)
}

// --- NVML -------------------------------------------------------------------------------------

#[repr(C)]
struct Util {
    gpu: u32,
    mem: u32,
}
#[repr(C)]
struct Mem {
    total: u64,
    free: u64,
    used: u64,
}
type Dev = *mut c_void;

struct Nvml {
    dev: Dev,
    util: unsafe extern "C" fn(Dev, *mut Util) -> i32,
    temp: unsafe extern "C" fn(Dev, u32, *mut u32) -> i32,
    mem: unsafe extern "C" fn(Dev, *mut Mem) -> i32,
}

impl Nvml {
    #[allow(clippy::missing_transmute_annotations)] // le type est celui du champ ou du `let`
    fn charger() -> Option<Nvml> {
        // System32 seulement : pas de DLL prise dans le dossier courant.
        let nom: Vec<u16> = "nvml.dll\0".encode_utf16().collect();
        let h = unsafe { LoadLibraryExW(nom.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if h.is_null() {
            return None;
        }
        macro_rules! f {
            ($n:literal) => {
                unsafe { std::mem::transmute(GetProcAddress(h, concat!($n, "\0").as_ptr())?) }
            };
        }
        let init: unsafe extern "C" fn() -> i32 = f!("nvmlInit_v2");
        let handle: unsafe extern "C" fn(u32, *mut Dev) -> i32 = f!("nvmlDeviceGetHandleByIndex_v2");
        let n = Nvml { dev: std::ptr::null_mut(), util: f!("nvmlDeviceGetUtilizationRates"), temp: f!("nvmlDeviceGetTemperature"), mem: f!("nvmlDeviceGetMemoryInfo") };
        let mut dev = std::ptr::null_mut();
        if unsafe { init() } != 0 || unsafe { handle(0, &mut dev) } != 0 {
            return None;
        }
        Some(Nvml { dev, ..n })
    }

    fn lire(&self) -> Gpu {
        let mut u = Util { gpu: 0, mem: 0 };
        let mut t = 0u32;
        let mut m = Mem { total: 0, free: 0, used: 0 };
        unsafe {
            Gpu {
                charge: ((self.util)(self.dev, &mut u) == 0).then_some(u.gpu as f32),
                temp: ((self.temp)(self.dev, 0, &mut t) == 0).then_some(t as f32),
                vram: ((self.mem)(self.dev, &mut m) == 0).then_some((m.used, m.total)),
            }
        }
    }
}

// --- PDH (repli : autres GPU) -----------------------------------------------------------------

struct Pdh {
    q: PDH_HQUERY,
    charge: PDH_HCOUNTER,
    vram: PDH_HCOUNTER,
}

impl Pdh {
    fn new() -> Option<Pdh> {
        let mut q = std::ptr::null_mut();
        if unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut q) } != 0 {
            return None;
        }
        let add = |chemin: &str| {
            let w: Vec<u16> = chemin.encode_utf16().chain(Some(0)).collect();
            let mut c = std::ptr::null_mut();
            (unsafe { PdhAddEnglishCounterW(q, w.as_ptr(), 0, &mut c) } == 0).then_some(c)
        };
        let charge = add("\\GPU Engine(*engtype_3D)\\Utilization Percentage")?;
        let vram = add("\\GPU Adapter Memory(*)\\Dedicated Usage")?;
        unsafe { PdhCollectQueryData(q) };
        Some(Pdh { q, charge, vram })
    }

    /// Somme des instances d'un compteur à joker.
    fn somme(c: PDH_HCOUNTER) -> Option<f64> {
        let (mut taille, mut n) = (0u32, 0u32);
        unsafe { PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut taille, &mut n, std::ptr::null_mut()) };
        if taille == 0 {
            return None;
        }
        let mut buf = vec![0u64; (taille as usize).div_ceil(8)];
        let p = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        if unsafe { PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut taille, &mut n, p) } != 0 {
            return None;
        }
        let items = unsafe { std::slice::from_raw_parts(p, n as usize) };
        Some(items.iter().map(|i| unsafe { i.FmtValue.Anonymous.doubleValue }).sum())
    }

    fn lire(&mut self) -> Gpu {
        unsafe { PdhCollectQueryData(self.q) };
        Gpu {
            charge: Self::somme(self.charge).map(|v| v.min(100.0) as f32),
            temp: None,
            vram: Self::somme(self.vram).map(|v| (v as u64, 0)),
        }
    }
}
