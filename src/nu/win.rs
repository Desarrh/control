//! Le vrai Windows pour « Windows nu ». Fermeture polie (WM_CLOSE), sortie propre du bureau (celle
//! de « Quitter l'Explorateur »), relance sans droits administrateur même si Control en a.
//! En essai, seulement des programmes factices (`Win::factice`), jamais l'Explorateur.

use super::{Ancien, Fenetre, Programme, Reste, Systeme};
use socle::tr;
use std::collections::HashMap;
use std::time::Duration;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// « Quitter l'Explorateur » (Ctrl+Maj+clic droit sur la barre des tâches) : sortie propre, que
/// Windows ne prend pas pour un plantage.
const QUITTER_LE_BUREAU: u32 = 0x5B4;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetApplicationUserModelId(h: HANDLE, n: *mut u32, id: *mut u16) -> i32;
    fn GetCurrentPackageFullName(n: *mut u32, nom: *mut u16) -> i32;
}

fn large(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub struct Win {
    /// classe de la fenêtre de la barre des tâches
    barre: String,
    /// commande qui ouvre le bureau
    bureau: String,
    /// verrou tenu par l'Explorateur tant qu'il est le bureau ; en essai, celui du faux bureau
    verrou: String,
    /// essais : seuls les programmes dont le nom commence ainsi existent
    seulement: Option<String>,
}

impl Win {
    pub fn reel() -> Self {
        assert!(!crate::stockage::essai(), "jamais le vrai bureau en essai");
        let windir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        Win { barre: "Shell_TrayWnd".into(), bureau: format!("\"{windir}\\explorer.exe\""), verrou: "ExplorerIsShellMutex".into(), seulement: None }
    }

    /// Essais de bout en bout : fausse barre (`CENTRE_NU_BARRE`), faux bureau (`CENTRE_NU_BUREAU`),
    /// programmes factices (`CENTRE_NU_SEULEMENT`). Les trois, ou rien.
    pub fn factice() -> Option<Self> {
        let v = |n: &str| std::env::var(n).ok().filter(|v| !v.is_empty());
        Win::pour(&v("CENTRE_NU_BARRE")?, &v("CENTRE_NU_BUREAU")?, &v("CENTRE_NU_SEULEMENT")?)
    }

    pub fn pour(barre: &str, bureau: &str, seulement: &str) -> Option<Self> {
        if barre.contains("Shell_") || bureau.to_lowercase().contains("explorer") || seulement.len() < 4 {
            return None;
        }
        Some(Win { barre: barre.into(), bureau: bureau.into(), verrou: "ControlEssaiVerrou".into(), seulement: Some(seulement.to_lowercase()) })
    }

    /// Chemin de l'exe du bureau, sans ses arguments.
    fn exe_bureau(&self) -> &str {
        self.bureau.trim_start_matches('"').split('"').next().unwrap_or_default()
    }

    /// Les processus de cet exe dans la session, avec leur date de création.
    fn explorateurs(&self, droits: u32) -> Vec<(Ancien, Poignee)> {
        let exe = self.exe_bureau();
        let cle = crate::tray::cle(exe);
        processus(self.seulement.as_deref())
            .into_iter()
            .filter(|p| p.cle == cle && crate::tray::exe_of(p.pid).is_some_and(|e| e.eq_ignore_ascii_case(exe)))
            .filter_map(|p| {
                let h = Poignee::ouvrir(p.pid, PROCESS_QUERY_LIMITED_INFORMATION | droits)?;
                Some((Ancien { pid: p.pid, cree: cree(&h)? }, h))
            })
            .collect()
    }

    fn verrou_pris(&self) -> bool {
        // SAFETY : poignée fermée aussitôt
        unsafe {
            let m = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, large(&self.verrou).as_ptr());
            if !m.is_null() {
                CloseHandle(m);
            }
            !m.is_null()
        }
    }

    fn fenetre_barre(&self) -> HWND {
        // SAFETY : chaîne terminée par zéro, vivante pendant l'appel
        unsafe { FindWindowW(large(&self.barre).as_ptr(), std::ptr::null()) }
    }

    /// Lancer sans passer nos droits ni notre paquet : en enfant d'un programme ordinaire de la
    /// session (celui qui porte le bureau de Windows).
    fn parent_ordinaire(&self) -> Option<u32> {
        if self.seulement.is_some() {
            return None;
        }
        let v = processus(None);
        ["sihost", "taskhostw", "ctfmon"].iter().find_map(|n| v.iter().find(|p| p.cle == *n && eleve(p.pid) == Some(false)).map(|p| p.pid))
    }
}

struct Proc {
    pid: u32,
    parent: u32,
    cle: String,
    nom: String,
}

/// Processus de cette session (`seulement` : début de nom, en essai).
fn processus(seulement: Option<&str>) -> Vec<Proc> {
    let mut v = vec![];
    // SAFETY : instantané fermé ici, structures locales de taille indiquée
    unsafe {
        let mut nous = 0u32;
        ProcessIdToSessionId(GetCurrentProcessId(), &mut nous);
        let s = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if s == INVALID_HANDLE_VALUE {
            return v;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(s, &mut e) != 0;
        while ok {
            let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            let nom = String::from_utf16_lossy(&e.szExeFile[..n]);
            let cle = crate::tray::cle(&nom);
            let mut session = u32::MAX;
            if seulement.is_none_or(|d| cle.starts_with(d)) && ProcessIdToSessionId(e.th32ProcessID, &mut session) != 0 && session == nous {
                let nom = if nom.to_lowercase().ends_with(".exe") { nom[..nom.len() - 4].to_string() } else { nom };
                v.push(Proc { pid: e.th32ProcessID, parent: e.th32ParentProcessID, cle, nom });
            }
            ok = Process32NextW(s, &mut e) != 0;
        }
        CloseHandle(s);
    }
    v
}

/// Regroupe par programme. Celui qui a lancé un travail (terminal d'un éditeur, par exemple) est
/// marqué, de proche en proche. (exe, mémoire, fenêtre) viennent de `lire` ; None : laissé de côté.
fn grouper(v: &[Proc], lire: impl Fn(&Proc) -> Option<(String, u64, bool)>) -> Vec<Programme> {
    let parents: HashMap<u32, usize> = v.iter().enumerate().map(|(i, p)| (p.pid, i)).collect();
    let mut porte = vec![false; v.len()];
    for p in v.iter().filter(|p| super::TRAVAIL.iter().any(|m| super::colle(m, &p.cle))) {
        let mut parent = p.parent;
        // (marqué avant de monter : une boucle de numéros réutilisés s'arrête)
        while let Some(&i) = parents.get(&parent).filter(|i| !porte[**i]) {
            porte[i] = true;
            parent = v[i].parent;
        }
    }
    let mut r: Vec<Programme> = vec![];
    for (i, p) in v.iter().enumerate() {
        let Some((exe, memoire, fenetre)) = lire(p) else { continue };
        let g = match r.iter_mut().position(|g| g.cle == p.cle) {
            Some(k) => &mut r[k],
            None => {
                r.push(Programme { cle: p.cle.clone(), nom: p.nom.clone(), exe, ..Default::default() });
                r.last_mut().unwrap()
            }
        };
        g.pids.push(p.pid);
        g.memoire += memoire;
        g.fenetre |= fenetre;
        g.travail |= porte[i];
    }
    r
}

/// Poignée de processus fermée toute seule.
struct Poignee(HANDLE);

impl Poignee {
    fn ouvrir(pid: u32, droits: u32) -> Option<Self> {
        // SAFETY : poignée fermée par `Drop`
        let h = unsafe { OpenProcess(droits, 0, pid) };
        (!h.is_null()).then_some(Poignee(h))
    }
}

impl Drop for Poignee {
    fn drop(&mut self) {
        // SAFETY : poignée ouverte par nous, fermée une fois
        unsafe { CloseHandle(self.0) };
    }
}

/// Mémoire qu'un processus rend en se fermant : ce qui est à lui seul et vraiment en mémoire.
fn memoire_de(h: &Poignee) -> u64 {
    // SAFETY : structure locale de la taille indiquée
    unsafe {
        let mut m: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        m.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        if GetProcessMemoryInfo(h.0, &mut m as *mut _ as *mut _, m.cb) == 0 {
            return 0;
        }
        m.PrivateUsage.min(m.WorkingSetSize) as u64
    }
}

/// Date de création d'un processus (FILETIME : centaines de nanosecondes).
fn cree(h: &Poignee) -> Option<u64> {
    let f = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
    // SAFETY : structures locales
    unsafe {
        let mut t: [FILETIME; 4] = std::mem::zeroed();
        let [a, b, c, d] = &mut t;
        (GetProcessTimes(h.0, a, b, c, d) != 0).then(|| f(t[0]))
    }
}

fn maintenant() -> u64 {
    // SAFETY : structure locale
    unsafe {
        let mut t: FILETIME = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime(&mut t);
        (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
    }
}

/// Un Explorateur aussi jeune finit peut-être de s'ouvrir.
const JEUNE: u64 = 20 * 10_000_000;

/// Droits administrateur ? None si Windows ne répond pas.
fn eleve(pid: u32) -> Option<bool> {
    let h = Poignee::ouvrir(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    // SAFETY : jeton fermé ici, structure locale de la taille indiquée
    unsafe {
        let mut jeton = std::ptr::null_mut();
        if OpenProcessToken(h.0, TOKEN_QUERY, &mut jeton) == 0 {
            return None;
        }
        let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut n = 0u32;
        let ok = GetTokenInformation(jeton, TokenElevation, &mut e as *mut _ as *mut _, size_of::<TOKEN_ELEVATION>() as u32, &mut n) != 0;
        CloseHandle(jeton);
        ok.then_some(e.TokenIsElevated != 0)
    }
}

/// Control tourne dans le paquet d'une autre appli : ce qu'il lance y resterait enfermé.
fn en_paquet() -> bool {
    let mut n = 0u32;
    // SAFETY : on ne demande que la longueur
    unsafe { GetCurrentPackageFullName(&mut n, std::ptr::null_mut()) == ERROR_INSUFFICIENT_BUFFER as i32 }
}

/// Appli du Store : son identifiant, seul moyen de la relancer.
fn identifiant_store(h: &Poignee) -> Option<String> {
    let mut b = [0u16; 512];
    let mut n = b.len() as u32;
    // SAFETY : tampon local de la taille indiquée
    let ok = unsafe { GetApplicationUserModelId(h.0, &mut n, b.as_mut_ptr()) } == 0;
    ok.then(|| String::from_utf16_lossy(&b[..(n as usize).saturating_sub(1)]))
}

/// Fenêtres de premier niveau : (poignée, processus).
fn toutes() -> Vec<(HWND, u32)> {
    unsafe extern "system" fn chaque(h: HWND, lp: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY : `lp` pointe la liste vivante pendant EnumWindows
        unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, &mut pid);
            (*(lp as *mut Vec<(HWND, u32)>)).push((h, pid));
        }
        1
    }
    let mut v: Vec<(HWND, u32)> = vec![];
    // SAFETY : rappel synchrone
    unsafe { EnumWindows(Some(chaque), &mut v as *mut _ as LPARAM) };
    v
}

/// Lu dans le style : pour une fenêtre de premier niveau, c'est ce que dit `IsWindowVisible`, qui
/// répond toujours non dans une station invisible (essais).
fn visible(h: HWND) -> bool {
    // SAFETY : une poignée périmée renvoie 0
    unsafe { GetWindowLongW(h, GWL_STYLE) as u32 & WS_VISIBLE != 0 }
}

/// Ce que l'utilisateur appelle une fenêtre : visible, et d'une taille réelle.
fn vraie_fenetre(h: HWND) -> bool {
    // SAFETY : structure locale
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        visible(h) && GetWindowRect(h, &mut r) != 0 && r.right - r.left > 1 && r.bottom - r.top > 1
    }
}

/// Une appli en plein écran est devant. Sans barre des tâches, une fenêtre agrandie couvre aussi
/// tout l'écran : elle ne compte pas.
pub fn plein_ecran_devant() -> bool {
    // SAFETY : lectures sur une poignée, nulle ou périmée comprises
    unsafe {
        let h = GetForegroundWindow();
        !h.is_null() && IsZoomed(h) == 0 && !["Progman", "WorkerW"].contains(&classe(h).as_str()) && crate::tray::plein_ecran(h as isize)
    }
}

fn texte(f: impl Fn(*mut u16, i32) -> i32) -> String {
    let mut b = [0u16; 512];
    let n = f(b.as_mut_ptr(), b.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&b[..n])
}

fn titre(h: HWND) -> String {
    // SAFETY : tampon local de la taille indiquée
    texte(|b, n| unsafe { GetWindowTextW(h, b, n) })
}

fn classe(h: HWND) -> String {
    // SAFETY : tampon local de la taille indiquée
    texte(|b, n| unsafe { GetClassNameW(h, b, n) })
}

fn sous_windows(exe: &str) -> bool {
    std::env::var("SystemRoot").is_ok_and(|w| exe.to_lowercase().starts_with(&format!("{}\\", w.to_lowercase())))
}

/// Commandes du démarrage de Windows : une appli y a souvent ses options (« /background »).
fn commandes_de_demarrage() -> Vec<String> {
    let mut v = vec![];
    for racine in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        // SAFETY : clé ouverte en lecture et fermée ici, tampons locaux des tailles indiquées
        unsafe {
            let mut k = std::ptr::null_mut();
            if RegOpenKeyExW(racine, large(r"Software\Microsoft\Windows\CurrentVersion\Run").as_ptr(), 0, KEY_READ, &mut k) != 0 {
                continue;
            }
            for i in 0.. {
                let (mut nom, mut val) = ([0u16; 512], [0u16; 2048]);
                let (mut n, mut o, mut genre) = (nom.len() as u32, (val.len() * 2) as u32, 0u32);
                match RegEnumValueW(k, i, nom.as_mut_ptr(), &mut n, std::ptr::null(), &mut genre, val.as_mut_ptr().cast(), &mut o) {
                    0 if genre == REG_SZ => v.push(String::from_utf16_lossy(&val[..o as usize / 2]).trim_end_matches('\0').to_string()),
                    0 | ERROR_MORE_DATA => {}
                    _ => break,
                }
            }
            RegCloseKey(k);
        }
    }
    v
}

/// La commande de démarrage qui lance cet exe, sinon l'exe seul.
fn commande_pour(exe: &str, demarrage: &[String]) -> String {
    let e = exe.to_lowercase();
    let vise = |c: &&String| {
        let c = c.to_lowercase();
        c.trim_start_matches('"').strip_prefix(&e).is_some_and(|r| r.is_empty() || r.starts_with(['"', ' ']))
    };
    demarrage.iter().find(vise).cloned().unwrap_or_else(|| format!("\"{exe}\""))
}

/// Bureau (au sens de Windows) où nous tournons, pour que ce qu'on lance y reste.
fn notre_bureau() -> Vec<u16> {
    use windows_sys::Win32::System::StationsAndDesktops::*;
    // SAFETY : objets de ce processus et de ce fil, qu'il ne faut pas fermer ; tampon local
    let nom = |h: HANDLE| texte(|b, n| unsafe {
        let mut lu = 0u32;
        if GetUserObjectInformationW(h, UOI_NAME, b.cast(), n as u32 * 2, &mut lu) == 0 { 0 } else { (lu as i32 / 2 - 1).max(0) }
    });
    // SAFETY : lecture seule
    unsafe { large(&format!("{}\\{}", nom(GetProcessWindowStation() as HANDLE), nom(GetThreadDesktop(GetCurrentThreadId()) as HANDLE))) }
}

/// Lance une ligne de commande, sans console ni nos poignées. `parent` : ce processus-là compte
/// comme le lanceur, et donne ses droits.
pub fn demarrer(ligne: &str, parent: Option<u32>) -> Result<u32, String> {
    let erreur = || std::io::Error::last_os_error().to_string();
    let mut cmd = large(ligne);
    let mut bureau = notre_bureau();
    let dossier = std::env::var("USERPROFILE").ok().map(|d| large(&d));
    let p = match parent {
        Some(pid) => Some(Poignee::ouvrir(pid, PROCESS_CREATE_PROCESS).ok_or_else(erreur)?),
        None => None,
    };
    // SAFETY : tampons et poignées vivants pendant les appels ; la liste d'attributs est libérée
    unsafe {
        let mut si: STARTUPINFOEXW = std::mem::zeroed();
        si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        si.StartupInfo.lpDesktop = bureau.as_mut_ptr();
        let mut n = 0usize;
        InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut n);
        let mut liste = vec![0usize; n.div_ceil(size_of::<usize>()).max(1)];
        let attributs = liste.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        if let Some(p) = &p {
            if InitializeProcThreadAttributeList(attributs, 1, 0, &mut n) == 0 {
                return Err(erreur());
            }
            if UpdateProcThreadAttribute(attributs, 0, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize, &p.0 as *const HANDLE as *const _, size_of::<HANDLE>(), std::ptr::null_mut(), std::ptr::null()) == 0 {
                let e = erreur();
                DeleteProcThreadAttributeList(attributs);
                return Err(e);
            }
            si.lpAttributeList = attributs;
        }
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let options = CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | NORMAL_PRIORITY_CLASS | EXTENDED_STARTUPINFO_PRESENT;
        let ok = CreateProcessW(std::ptr::null(), cmd.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, options, std::ptr::null(), dossier.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()), &si.StartupInfo, &mut pi) != 0;
        let e = erreur();
        if p.is_some() {
            DeleteProcThreadAttributeList(attributs);
        }
        if !ok {
            return Err(e);
        }
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        Ok(pi.dwProcessId)
    }
}

/// Ouvre une appli du Store par son identifiant.
fn activer_store(id: &str) -> Result<(), String> {
    let id = id.to_string();
    std::thread::spawn(move || {
        use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
        use windows::Win32::UI::Shell::{AO_NONE, ApplicationActivationManager, IApplicationActivationManager};
        // SAFETY : COM initialisé sur ce fil, créé pour cela
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let m: IApplicationActivationManager = CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)?;
            m.ActivateApplication(&windows::core::HSTRING::from(id), None, AO_NONE).map(|_| ())
        }
    })
    .join()
    .map_err(|_| String::new())?
    .map_err(|e| e.message())
}

const STORE: &str = "store:";

impl Systeme for Win {
    fn programmes(&self) -> Vec<Programme> {
        let v = processus(self.seulement.as_deref());
        let fenetres: std::collections::HashSet<u32> = toutes().into_iter().filter(|(h, _)| vraie_fenetre(*h)).map(|(_, p)| p).collect();
        let nous = std::process::id();
        grouper(&v, |p| {
            let exe = crate::tray::exe_of(p.pid).filter(|e| p.pid != nous && !sous_windows(e))?;
            let h = Poignee::ouvrir(p.pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
            Some((exe, memoire_de(&h), fenetres.contains(&p.pid)))
        })
    }

    fn demander_fermeture(&self, p: &Programme) {
        // OneDrive n'a pas de fenêtre : il a sa propre commande d'arrêt
        if p.cle == "onedrive" {
            let _ = demarrer(&format!("\"{}\" /shutdown", p.exe), None);
        }
        for (h, pid) in toutes() {
            if !p.pids.contains(&pid) {
                continue;
            }
            // SAFETY : message sans pointeur ; une poignée périmée est refusée
            unsafe {
                let premiere = GetWindow(h, GW_OWNER).is_null();
                // sans fenêtre visible (icône près de l'horloge) : la fenêtre cachée qui porte son nom
                if premiere && (visible(h) || (!p.fenetre && !titre(h).is_empty() && !["IME", "MSCTFIME UI"].contains(&classe(h).as_str()))) {
                    PostMessageW(h, WM_CLOSE, 0, 0);
                }
            }
        }
    }

    fn restes(&self, v: &[&Programme]) -> Vec<Reste> {
        // relu en entier : un programme peut avoir relancé un de ses processus
        let la = processus(self.seulement.as_deref());
        let fenetres: Vec<u32> = toutes().into_iter().filter(|(h, _)| vraie_fenetre(*h)).map(|(_, p)| p).collect();
        v.iter()
            .map(|p| match la.iter().filter(|x| x.cle == p.cle).map(|x| fenetres.contains(&x.pid)).max() {
                None => Reste::Rien,
                Some(true) => Reste::Fenetre,
                Some(false) => Reste::Cache,
            })
            .collect()
    }

    fn arreter(&self, p: &Programme) -> bool {
        for x in processus(self.seulement.as_deref()).iter().filter(|x| x.cle == p.cle && !super::protege(&x.cle)) {
            if let Some(h) = Poignee::ouvrir(x.pid, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION) {
                // SAFETY : poignée ouverte à l'instant, nom vérifié sur la même liste
                unsafe {
                    TerminateProcess(h.0, 0);
                    WaitForSingleObject(h.0, 1000);
                }
            }
        }
        self.restes(&[p]) == [Reste::Rien]
    }

    fn commande(&self, p: &Programme) -> String {
        if self.seulement.is_none()
            && let Some(id) = p.pids.iter().find_map(|pid| identifiant_store(&Poignee::ouvrir(*pid, PROCESS_QUERY_LIMITED_INFORMATION)?)) {
                return format!("{STORE}{id}");
            }
        let demarrage = if self.seulement.is_none() { commandes_de_demarrage() } else { vec![] };
        commande_pour(&p.exe, &demarrage)
    }

    fn lancer(&self, commande: &str) -> Result<(), String> {
        if let Some(id) = commande.strip_prefix(STORE) {
            return activer_store(id);
        }
        // (`eleve` : nos droits ne passent pas à ce qu'on lance)
        let parent = (eleve(std::process::id()) == Some(true) || en_paquet()).then(|| self.parent_ordinaire()).flatten();
        demarrer(commande, parent).map(|_| ())
    }

    fn bureau(&self) -> bool {
        !self.fenetre_barre().is_null()
    }

    fn memoire_bureau(&self) -> u64 {
        self.explorateurs(0).iter().map(|(_, h)| memoire_de(h)).sum()
    }

    fn copie(&self) -> bool {
        toutes().into_iter().any(|(h, _)| visible(h) && classe(h) == "OperationStatusWindow")
    }

    fn fermer_bureau(&self) {
        let h = self.fenetre_barre();
        if !h.is_null() {
            // SAFETY : message sans pointeur
            unsafe { PostMessageW(h, QUITTER_LE_BUREAU, 0, 0) };
        }
    }

    fn processus_bureau(&self) -> Option<Ancien> {
        let mut pid = 0u32;
        // SAFETY : entier local ; une poignée nulle laisse 0
        unsafe { GetWindowThreadProcessId(self.fenetre_barre(), &mut pid) };
        self.explorateurs(0).into_iter().map(|(a, _)| a).find(|a| a.pid == pid)
    }

    fn finir_ancien(&self, ancien: Option<Ancien>, tous: bool) -> bool {
        let fenetres: Vec<u32> = toutes().into_iter().filter(|(h, _)| vraie_fenetre(*h)).map(|(_, p)| p).collect();
        let mut fini = false;
        for (a, h) in self.explorateurs(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE) {
            let lui = match ancien {
                Some(x) => a == x,
                None => !fenetres.contains(&a.pid),
            };
            // la barre est revenue entre-temps : plus rien à arrêter
            if (tous || lui) && !self.bureau() {
                // SAFETY : poignée ouverte sur ce processus, reconnu à son exe et à sa date. Même
                // code de sortie (-1) que l'arrêt après lequel Windows a relancé le bureau le 23/12/2026
                unsafe {
                    if TerminateProcess(h.0, u32::MAX) != 0 {
                        WaitForSingleObject(h.0, 2000);
                        fini = true;
                    }
                }
            }
        }
        fini
    }

    fn bureau_en_route(&self, ancien: Option<Ancien>) -> bool {
        let pris = self.verrou_pris();
        let t = maintenant();
        self.explorateurs(0).iter().any(|(a, _)| Some(*a) != ancien && (pris || t.saturating_sub(a.cree) < JEUNE))
    }

    fn ouvrir_bureau(&self, essai: u32) -> Result<(), String> {
        // directement si l'on a des droits ordinaires ; l'autre chemin à l'essai suivant
        let direct = eleve(std::process::id()) != Some(true) && !en_paquet();
        let parent = if direct == (essai.is_multiple_of(2)) { None } else { self.parent_ordinaire() };
        demarrer(&self.bureau, parent).map(|_| ()).map_err(|e| tr!("bureau : {e}", e = e))
    }

    fn veiller(&self) {
        if let Ok(exe) = std::env::current_exe() {
            let _ = demarrer(&format!("\"{}\" --veilleur {}", exe.display(), std::process::id()), None);
        }
    }

    fn fenetres(&self) -> Vec<Fenetre> {
        let nous = std::process::id();
        let la: Option<Vec<u32>> = self.seulement.as_deref().map(|s| processus(Some(s)).iter().map(|p| p.pid).collect());
        toutes()
            .into_iter()
            .filter(|(h, pid)| {
                // SAFETY : lectures sur une poignée, périmée ou non ; entier local de 4 octets
                unsafe {
                    let ex = GetWindowLongW(*h, GWL_EXSTYLE) as u32;
                    let mut voilee = 0u32;
                    DwmGetWindowAttribute(*h, DWMWA_CLOAKED as u32, &mut voilee as *mut _ as *mut _, 4);
                    *pid != nous && la.as_ref().is_none_or(|l| l.contains(pid)) && vraie_fenetre(*h) && voilee == 0 && ex & WS_EX_TOOLWINDOW == 0 && (GetWindow(*h, GW_OWNER).is_null() || ex & WS_EX_APPWINDOW != 0)
                }
            })
            .map(|(h, _)| Fenetre { id: h as isize, titre: titre(h) })
            .filter(|f| !f.titre.is_empty())
            .collect()
    }

    fn activer(&self, f: isize) {
        let h = f as HWND;
        // SAFETY : une poignée périmée est refusée
        unsafe {
            if IsIconic(h) != 0 {
                ShowWindow(h, SW_RESTORE);
            }
            SetForegroundWindow(h);
        }
    }

    fn appli(&self, nom: &str) -> Option<String> {
        let installee = std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join(r"Programs\Copper").join(nom).join(format!("{nom}.exe"))).filter(|p| p.is_file());
        if let Some(p) = installee {
            return Some(p.display().to_string());
        }
        let cle = nom.to_lowercase();
        processus(self.seulement.as_deref()).iter().filter(|p| p.cle == cle).find_map(|p| crate::tray::exe_of(p.pid))
    }

    fn memoire(&self) -> (u64, u64) {
        // SAFETY : structure locale de la taille indiquée
        unsafe {
            let mut m: MEMORYSTATUSEX = std::mem::zeroed();
            m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            GlobalMemoryStatusEx(&mut m);
            (m.ullAvailPhys, m.ullTotalPhys)
        }
    }

    fn attendre(&self, d: Duration) {
        std::thread::sleep(d);
    }

    fn heure(&self) -> i64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
    }

    fn demarrage(&self) -> i64 {
        // SAFETY : sans argument
        self.heure() - (unsafe { GetTickCount64() } / 1000) as i64
    }
}

// --- veilleur -----------------------------------------------------------------------------------

/// Attend la fin de ce processus, ou qu'il n'y ait plus rien à surveiller.
pub fn attendre_la_fin(pid: u32, utile: impl Fn() -> bool) {
    if let Some(h) = Poignee::ouvrir(pid, PROCESS_SYNCHRONIZE) {
        // SAFETY : poignée vivante pendant l'attente
        while utile() && unsafe { WaitForSingleObject(h.0, 5000) } == WAIT_TIMEOUT {}
    }
    // la fermeture normale a effacé l'état ; Windows libère le nom de l'instance
    std::thread::sleep(Duration::from_millis(500));
}

pub fn arret_en_cours() -> bool {
    // SAFETY : sans argument
    unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
}

/// Un nouveau Control, qui proposera de rétablir.
pub fn relancer_control() -> bool {
    std::env::current_exe().is_ok_and(|exe| demarrer(&format!("\"{}\" --demarrage", exe.display()), None).is_ok())
}

/// Lance par le programme ordinaire que `Win` choisirait. (processus, son lanceur, administrateur)
#[cfg(test)]
pub fn essai_mandataire(ligne: &str) -> (u32, u32, Option<bool>) {
    let choix = Win { barre: String::new(), bureau: String::new(), verrou: String::new(), seulement: None };
    let parent = choix.parent_ordinaire().expect("aucun programme ordinaire");
    let pid = demarrer(ligne, Some(parent)).expect("lancement");
    let vu = processus(Some("faux-nu-")).into_iter().find(|p| p.pid == pid).expect("absent de la session");
    assert_eq!(vu.parent, parent);
    (pid, parent, eleve(pid))
}

/// Processus factices de ce nom : numéros.
#[cfg(test)]
pub fn factices(cle: &str) -> Vec<u32> {
    processus(Some("faux-nu-")).into_iter().filter(|p| p.cle == cle).map(|p| p.pid).collect()
}

/// Attend la fin d'un processus factice et rend son code de sortie.
#[cfg(test)]
pub fn fin_de(pid: u32) -> Option<u32> {
    let h = Poignee::ouvrir(pid, PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut code = 0u32;
    // SAFETY : poignée vivante, entier local
    unsafe {
        WaitForSingleObject(h.0, INFINITE);
        (GetExitCodeProcess(h.0, &mut code) != 0).then_some(code)
    }
}

/// Toutes les fenêtres de cette station, pour comprendre un essai raté.
#[cfg(test)]
pub fn inventaire() -> String {
    let v: Vec<String> = toutes().into_iter().map(|(h, p)| format!("{p} {} « {} » visible {} vraie {}", classe(h), titre(h), visible(h), vraie_fenetre(h))).collect();
    format!("{}\n{}", String::from_utf16_lossy(&notre_bureau()), v.join("\n"))
}

/// Ce programme peut-il montrer quelque chose à l'écran ? (`fond` a sa propre station, invisible)
#[cfg(test)]
pub fn sur_l_ecran() -> bool {
    String::from_utf16_lossy(&notre_bureau()).to_lowercase().starts_with("winsta0")
}

#[cfg(test)]
mod essais {
    use super::*;

    fn p(pid: u32, parent: u32, nom: &str) -> Proc {
        Proc { pid, parent, cle: nom.to_lowercase(), nom: nom.into() }
    }

    /// Le terminal d'un éditeur fait tourner un agent : l'éditeur n'est pas proposé à la fermeture.
    #[test]
    fn un_travail_protege_ses_parents() {
        let v = [p(10, 1, "Editor"), p(11, 10, "Editor"), p(12, 11, "pwsh"), p(13, 12, "claude"), p(20, 1, "Chat"), p(21, 20, "Chat"),
            // numéros réutilisés : pas de boucle sans fin
            p(30, 31, "a"), p(31, 30, "cargo")];
        let r = grouper(&v, |x| Some((format!(r"C:\{}.exe", x.nom), 100, x.pid == 20)));
        let g = |c: &str| r.iter().find(|x| x.cle == c).unwrap();
        assert!(g("editor").travail && g("pwsh").travail && g("a").travail);
        assert_eq!((g("chat").travail, g("chat").memoire, g("chat").fenetre, g("chat").pids.len()), (false, 200, true, 2));
    }

    #[test]
    fn commande_du_demarrage() {
        let d = [r#""C:\Apps\Cloud.exe" /background"#.to_string(), r"C:\Apps\Tool.exe -tray".to_string()];
        assert_eq!(commande_pour(r"C:\apps\cloud.exe", &d), d[0]);
        assert_eq!(commande_pour(r"C:\Apps\Tool.exe", &d), d[1]);
        assert_eq!(commande_pour(r"C:\Apps\Too.exe", &d), r#""C:\Apps\Too.exe""#);
    }

    /// Un essai ne peut pas viser le vrai bureau.
    #[test]
    fn jamais_le_vrai_bureau() {
        assert!(Win::pour("Shell_TrayWnd", "faux.exe", "faux-").is_none());
        assert!(Win::pour("ControlEssai", r"C:\Windows\explorer.exe", "faux-").is_none());
        assert!(Win::pour("ControlEssai", "faux.exe", "").is_none());
        assert!(std::panic::catch_unwind(Win::reel).is_err());
    }
}
