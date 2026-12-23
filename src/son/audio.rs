//! Couche audio derrière un trait : `Wasapi` (réel) et `Faux` (tests, mode test).
//! Règle n° 0 : les tests n'utilisent que `Faux`. Sur le vrai système, seules les lectures
//! (énumérer sessions et périphériques) sont permises en test.

use std::sync::Mutex;

/// Une app qui a au moins une session audio (sessions regroupées par exe).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Session {
    /// clé stable : nom de l'exe sans `.exe`, en minuscules ; `systeme` pour les sons système
    pub app: String,
    /// nom affiché (description de l'exe, sinon nom de l'exe)
    pub nom: String,
    pub exe: Option<String>,
    pub volume: f32,
    pub muet: bool,
    /// au moins une session en lecture
    pub active: bool,
    /// sortie choisie pour cette app (identifiant) ; None : celle par défaut
    pub sortie: Option<String>,
    /// sorties où elle a une session : son volume est réglé sur chacune
    pub sur: Vec<String>,
    /// aucune session sur la sortie par défaut
    pub ailleurs: bool,
}

/// Sessions d'une app à garder, d'après la sortie de chacune : celles de la sortie choisie pour
/// l'app, sinon de la sortie par défaut, sinon toutes. Les autres dorment : on n'y touche pas.
fn retenir(sur: &[&str], choisie: Option<&str>, defaut: &str) -> Vec<bool> {
    let voulue = [choisie, Some(defaut)].into_iter().flatten().find(|v| sur.contains(v));
    sur.iter().map(|s| voulue.is_none_or(|v| *s == v)).collect()
}

/// La sortie des appels change avec la sortie normale tant qu'elles sont la même.
fn appels_suivent(normale: Option<&str>, appels: Option<&str>) -> bool {
    appels.is_none() || normale == appels
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sortie {
    pub id: String,
    pub nom: String,
    pub defaut: bool,
}

pub trait Audio {
    fn sessions(&self) -> Result<Vec<Session>, String>;
    fn set_volume(&self, app: &str, v: f32) -> Result<(), String>;
    fn set_muet(&self, app: &str, m: bool) -> Result<(), String>;
    /// volume et sourdine de la sortie par défaut
    fn general(&self) -> Result<(f32, bool), String>;
    /// volume seul : la sourdine ne bouge pas
    fn set_general(&self, v: f32) -> Result<(), String>;
    fn set_general_muet(&self, m: bool) -> Result<(), String>;
    fn sorties(&self) -> Result<Vec<Sortie>, String>;
    fn set_sortie(&self, id: &str) -> Result<(), String>;
    /// Envoie une app vers une sortie (None : celle par défaut). Windows le garde en mémoire.
    fn set_sortie_app(&self, app: &str, id: Option<&str>) -> Result<(), String>;
    /// crêtes (0..1) : général puis par app, d'après le dernier `sessions()`
    fn cretes(&self) -> (f32, Vec<(String, f32)>);
    /// la sortie par défaut a changé : oublier les objets en cache
    fn oublier(&self) {}
    // --- son lu sur un autre fil (`fil::Fil`) ; sans effet quand la lecture est directe
    /// Demande une lecture fraîche : son numéro, atteint par `lu` quand elle est là.
    fn relire(&self) -> Option<u64> {
        None
    }
    fn lu(&self) -> u64 {
        0
    }
    fn attendre(&self, _n: u64, _d: std::time::Duration) {}
    /// volume général changé ailleurs
    fn general_vu(&self, _v: f32, _muet: bool) {}
    /// Vumètre à l'écran ? Vrai si ses mouvements sont annoncés (sinon : à redessiner régulièrement).
    fn vumetre(&self, _oui: bool) -> bool {
        false
    }
    /// attend que tout ce qui est demandé soit fait
    fn finir(&self) {}
}

/// Clé d'app à partir du chemin de l'exe.
pub fn cle(exe: &str) -> String {
    let f = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    let f = f.strip_suffix(".exe").or_else(|| f.strip_suffix(".EXE")).unwrap_or(f);
    f.to_lowercase()
}

// ---------------------------------------------------------------------------------------------
// Faux : état en mémoire, aucun appel système.

/// Ce qu'on sait du son : l'état du faux, et la copie que lit l'interface.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Etat {
    pub sessions: Vec<Session>,
    pub general: f32,
    pub muet: bool,
    pub sorties: Vec<Sortie>,
}

pub struct Faux(pub Mutex<Etat>);

impl Faux {
    /// Jeu d'essai : deux sorties, quatre apps.
    pub fn demo() -> Self {
        let s = |app: &str, nom: &str, v: f32, active: bool| Session { app: app.into(), nom: nom.into(), volume: v, active, ..Default::default() };
        Faux(Mutex::new(Etat {
            sessions: vec![
                s("discord", "Chat", 1.0, true),
                s("valorant", "Star Racer", 0.9, true),
                s("opera", "Web Browser", 0.7, false),
                s("systeme", "System sounds", 0.5, false),
            ],
            general: 0.42,
            muet: false,
            sorties: vec![
                Sortie { id: "casque".into(), nom: "Headset (USB Audio)".into(), defaut: true },
                Sortie { id: "enceintes".into(), nom: "Speakers (Realtek)".into(), defaut: false },
            ],
        }))
    }

    /// Son de Windows indisponible : rien à montrer, plutôt qu'un jeu d'essai.
    pub fn vide() -> Self {
        Faux(Mutex::new(Etat::default()))
    }

    fn with<T>(&self, f: impl FnOnce(&mut Etat) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Etat {
    fn session(&mut self, app: &str) -> Result<&mut Session, String> {
        self.sessions.iter_mut().find(|s| s.app == app).ok_or_else(|| format!("app introuvable : {app}"))
    }
    pub fn set_volume(&mut self, app: &str, v: f32) -> Result<(), String> {
        self.session(app).map(|s| s.volume = v.clamp(0.0, 1.0))
    }
    pub fn set_muet(&mut self, app: &str, m: bool) -> Result<(), String> {
        self.session(app).map(|s| s.muet = m)
    }
    pub fn set_sortie(&mut self, id: &str) -> Result<(), String> {
        if !self.sorties.iter().any(|s| s.id == id) {
            return Err(format!("sortie introuvable : {id}"));
        }
        self.sorties.iter_mut().for_each(|s| s.defaut = s.id == id);
        Ok(())
    }
    pub fn set_sortie_app(&mut self, app: &str, id: Option<&str>) -> Result<(), String> {
        self.session(app).map(|s| s.sortie = id.map(String::from))
    }
}

impl Audio for Faux {
    fn sessions(&self) -> Result<Vec<Session>, String> {
        Ok(self.with(|e| e.sessions.clone()))
    }
    fn set_volume(&self, app: &str, v: f32) -> Result<(), String> {
        self.with(|e| e.set_volume(app, v))
    }
    fn set_muet(&self, app: &str, m: bool) -> Result<(), String> {
        self.with(|e| e.set_muet(app, m))
    }
    fn general(&self) -> Result<(f32, bool), String> {
        Ok(self.with(|e| (e.general, e.muet)))
    }
    fn set_general(&self, v: f32) -> Result<(), String> {
        self.with(|e| e.general = v.clamp(0.0, 1.0));
        Ok(())
    }
    fn set_general_muet(&self, m: bool) -> Result<(), String> {
        self.with(|e| e.muet = m);
        Ok(())
    }
    fn sorties(&self) -> Result<Vec<Sortie>, String> {
        Ok(self.with(|e| e.sorties.clone()))
    }
    fn set_sortie(&self, id: &str) -> Result<(), String> {
        self.with(|e| e.set_sortie(id))
    }
    fn set_sortie_app(&self, app: &str, id: Option<&str>) -> Result<(), String> {
        self.with(|e| e.set_sortie_app(app, id))
    }
    fn cretes(&self) -> (f32, Vec<(String, f32)>) {
        self.with(|e| (0.6, e.sessions.iter().map(|s| (s.app.clone(), if s.active { 0.5 } else { 0.0 })).collect()))
    }
}

// ---------------------------------------------------------------------------------------------
// WASAPI (Core Audio). Les objets COM restent sur le fil qui les crée (`fil::Fil`, ou la commande).

pub mod wasapi {
    use super::{Audio, Session, Sortie, cle};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::ffi::c_void;
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Foundation::{CloseHandle, RPC_E_CHANGED_MODE, S_OK};
    use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
    use windows::Win32::Media::Audio::*;
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
    use windows::Win32::System::Com::*;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    use windows::core::{GUID, HRESULT, HSTRING, IUnknown, IUnknown_Vtbl, Interface, PCWSTR, PWSTR};

    pub fn com() -> Result<(), String> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_err() && hr != RPC_E_CHANGED_MODE {
            return Err(format!("CoInitializeEx : {hr}"));
        }
        Ok(())
    }

    /// Signe nos changements du volume général : la veille ne nous les renvoie pas.
    pub fn contexte() -> GUID {
        GUID::from_u128(0x5e1b_7c1e_9a40_4d0e_8f25_0000_0000_0000 | std::process::id() as u128)
    }

    pub fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
    }

    fn take(p: PWSTR) -> String {
        unsafe {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const c_void));
            s
        }
    }

    fn name_of(d: &IMMDevice) -> windows::core::Result<String> {
        unsafe {
            let mut v = d.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?;
            let s = PropVariantToStringAlloc(&v).map(take);
            let _ = PropVariantClear(&mut v);
            s
        }
    }

    /// Chemin de l'exe d'un processus (None si inaccessible).
    pub fn exe_of(pid: u32) -> Option<String> {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 1024];
            let mut n = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
            let _ = CloseHandle(h);
            ok.then(|| String::from_utf16_lossy(&buf[..n as usize]))
        }
    }

    /// « FileDescription » de la ressource de version de l'exe.
    fn description(exe: &str) -> Option<String> {
        unsafe {
            let p = HSTRING::from(exe);
            let n = GetFileVersionInfoSizeW(&p, None);
            if n == 0 {
                return None;
            }
            let mut buf = vec![0u8; n as usize];
            GetFileVersionInfoW(&p, None, n, buf.as_mut_ptr() as *mut c_void).ok()?;
            let mut ptr = std::ptr::null_mut();
            let mut len = 0u32;
            let mut langs = vec![];
            if VerQueryValueW(buf.as_ptr() as *const c_void, &HSTRING::from("\\VarFileInfo\\Translation"), &mut ptr, &mut len).as_bool() && len >= 4 {
                let t = std::slice::from_raw_parts(ptr as *const u16, len as usize / 2);
                langs.extend(t.as_chunks::<2>().0.iter().map(|c| format!("{:04x}{:04x}", c[0], c[1])));
            }
            langs.extend(["040904b0".to_string(), "040904e4".to_string(), "040c04b0".to_string()]);
            for l in langs {
                let q = HSTRING::from(format!("\\StringFileInfo\\{l}\\FileDescription"));
                if VerQueryValueW(buf.as_ptr() as *const c_void, &q, &mut ptr, &mut len).as_bool() && len > 1 {
                    let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr as *const u16, len as usize - 1));
                    let s = s.trim().to_string();
                    if !s.is_empty() {
                        return Some(s);
                    }
                }
            }
            None
        }
    }

    struct Ctl {
        app: String,
        pid: u32,
        vol: ISimpleAudioVolume,
        meter: Option<IAudioMeterInformation>,
    }

    pub struct Wasapi {
        en: IMMDeviceEnumerator,
        /// sessions du dernier `sessions()` (sert aux réglages et au vumètre)
        ctls: RefCell<Vec<Ctl>>,
        maitre: RefCell<Option<(IAudioEndpointVolume, Option<IAudioMeterInformation>)>>,
        noms: RefCell<HashMap<String, String>>,
        /// sortie par app (None : cette version de Windows ne l'a pas)
        par_app: std::cell::OnceCell<Option<IUnknown>>,
    }

    impl Wasapi {
        pub fn new() -> Result<Self, String> {
            com()?;
            let en = enumerator().map_err(|e| e.to_string())?;
            Ok(Wasapi { en, ctls: RefCell::new(vec![]), maitre: RefCell::new(None), noms: RefCell::new(HashMap::new()), par_app: Default::default() })
        }

        fn par_app(&self) -> Option<&IUnknown> {
            self.par_app.get_or_init(par_app::ouvrir).as_ref()
        }

        fn device(&self) -> windows::core::Result<IMMDevice> {
            unsafe { self.en.GetDefaultAudioEndpoint(eRender, eConsole) }
        }

        fn endpoint(&self) -> windows::core::Result<IAudioEndpointVolume> {
            if let Some((e, _)) = self.maitre.borrow().as_ref() {
                return Ok(e.clone());
            }
            let d = self.device()?;
            let e: IAudioEndpointVolume = unsafe { d.Activate(CLSCTX_ALL, None)? };
            let m: Option<IAudioMeterInformation> = unsafe { d.Activate(CLSCTX_ALL, None).ok() };
            *self.maitre.borrow_mut() = Some((e.clone(), m));
            Ok(e)
        }

        /// À appeler quand la sortie par défaut change : les objets en cache sont périmés.
        pub fn vider(&self) {
            *self.maitre.borrow_mut() = None;
            self.ctls.borrow_mut().clear();
        }

        fn nom(&self, app: &str, exe: Option<&str>, affiche: &str) -> String {
            if let Some(n) = self.noms.borrow().get(app) {
                return n.clone();
            }
            let n = exe
                .and_then(description)
                .or_else(|| (!affiche.is_empty() && !affiche.starts_with('@')).then(|| affiche.to_string()))
                .unwrap_or_else(|| {
                    let mut c = app.chars();
                    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
                });
            self.noms.borrow_mut().insert(app.to_string(), n.clone());
            n
        }

        fn each(&self, app: &str, f: impl Fn(&ISimpleAudioVolume) -> windows::core::Result<()>) -> Result<(), String> {
            if self.ctls.borrow().is_empty() {
                self.sessions()?;
            }
            let ctls = self.ctls.borrow();
            let mut n = 0;
            for c in ctls.iter().filter(|c| c.app == app) {
                f(&c.vol).map_err(|e| e.to_string())?;
                n += 1;
            }
            if n == 0 { Err(format!("app introuvable : {app}")) } else { Ok(()) }
        }
    }

    #[cfg(test)]
    impl Wasapi {
        /// Réponse de Windows pour chaque app qui a du son (None : pas d'interface).
        pub fn reponses(&self) -> Option<Vec<(String, windows::core::Result<String>)>> {
            let p = self.par_app()?;
            Some(self.ctls.borrow().iter().filter(|c| c.app != "systeme").map(|c| (c.app.clone(), par_app::demander(p, c.pid))).collect())
        }
    }

    impl Audio for Wasapi {
        fn sessions(&self) -> Result<Vec<Session>, String> {
            let run = || -> windows::core::Result<Vec<Session>> {
                let defaut = self.device().and_then(|d| unsafe { d.GetId() }.map(take)).unwrap_or_default();
                // toutes les sorties : une app peut être envoyée ailleurs que sur celle par défaut
                let col = unsafe { self.en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)? };
                let mut toutes: Vec<(String, IAudioSessionControl)> = vec![];
                for i in 0..unsafe { col.GetCount()? } {
                    let Ok(d) = (unsafe { col.Item(i) }) else { continue };
                    let id = unsafe { d.GetId() }.map(take).unwrap_or_default();
                    let Ok(mgr) = (unsafe { d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) }) else { continue };
                    let Ok(list) = (unsafe { mgr.GetSessionEnumerator() }) else { continue };
                    toutes.extend((0..unsafe { list.GetCount() }.unwrap_or(0)).filter_map(|i| Some((id.clone(), unsafe { list.GetSession(i) }.ok()?))));
                }
                // une entrée par session, regroupées ensuite par app
                let mut brut: Vec<(Session, Ctl)> = vec![];
                for (sur, c) in toutes {
                    let Ok(c2) = c.cast::<IAudioSessionControl2>() else { continue };
                    let etat = unsafe { c2.GetState() }.unwrap_or(AudioSessionStateExpired);
                    if etat == AudioSessionStateExpired {
                        continue;
                    }
                    let systeme = unsafe { c2.IsSystemSoundsSession() } == S_OK;
                    let pid = unsafe { c2.GetProcessId() }.unwrap_or(0);
                    let exe = if systeme { None } else { exe_of(pid) };
                    let app = match (&exe, systeme) {
                        (_, true) => "systeme".to_string(),
                        (Some(e), _) => cle(e),
                        (None, _) => continue, // processus disparu ou protégé
                    };
                    let Ok(vol) = c.cast::<ISimpleAudioVolume>() else { continue };
                    let volume = unsafe { vol.GetMasterVolume() }.unwrap_or(1.0);
                    let muet = unsafe { vol.GetMute() }.map(|b| b.as_bool()).unwrap_or(false);
                    let affiche = unsafe { c2.GetDisplayName() }.map(take).unwrap_or_default();
                    let nom = if systeme { "System sounds".to_string() } else { self.nom(&app, exe.as_deref(), &affiche) };
                    let sortie = match brut.iter().find(|(s, _)| s.app == app) {
                        Some((s, _)) => s.sortie.clone(),
                        None if systeme => None,
                        None => self.par_app().and_then(|p| par_app::lire(p, pid)),
                    };
                    let s = Session { app: app.clone(), nom, exe, volume, muet, active: etat == AudioSessionStateActive, sortie, ailleurs: sur != defaut, sur: vec![sur] };
                    brut.push((s, Ctl { app, pid, vol, meter: c.cast().ok() }));
                }
                let garder: Vec<bool> = brut.iter().map(|(s, _)| {
                    let sur: Vec<&str> = brut.iter().filter(|(x, _)| x.app == s.app).map(|(x, _)| x.sur[0].as_str()).collect();
                    let i = sur.iter().position(|x| *x == s.sur[0]).unwrap_or(0);
                    super::retenir(&sur, s.sortie.as_deref(), &defaut)[i]
                }).collect();
                let mut out: Vec<Session> = vec![];
                let mut ctls = vec![];
                for ((s, c), _) in brut.into_iter().zip(garder).filter(|(_, g)| *g) {
                    ctls.push(c);
                    match out.iter_mut().find(|x| x.app == s.app) {
                        Some(x) => {
                            // le volume montré est celui de la session qui joue
                            if s.active && !x.active {
                                (x.volume, x.muet, x.active) = (s.volume, s.muet, true);
                            }
                            if !x.sur.contains(&s.sur[0]) {
                                x.sur.extend(s.sur);
                            }
                        }
                        None => out.push(s),
                    }
                }
                *self.ctls.borrow_mut() = ctls;
                out.sort_by_key(|s| (s.app == "systeme", s.nom.to_lowercase()));
                Ok(out)
            };
            run().map_err(|e| e.to_string())
        }

        fn set_volume(&self, app: &str, v: f32) -> Result<(), String> {
            let v = v.clamp(0.0, 1.0);
            self.each(app, |c| unsafe { c.SetMasterVolume(v, std::ptr::null()) })
        }

        fn set_muet(&self, app: &str, m: bool) -> Result<(), String> {
            self.each(app, |c| unsafe { c.SetMute(m, std::ptr::null()) })
        }

        fn general(&self) -> Result<(f32, bool), String> {
            let e = self.endpoint().map_err(|e| e.to_string())?;
            unsafe { Ok((e.GetMasterVolumeLevelScalar().map_err(|e| e.to_string())?, e.GetMute().map_err(|e| e.to_string())?.as_bool())) }
        }

        fn set_general(&self, v: f32) -> Result<(), String> {
            let v = v.clamp(0.0, 1.0);
            let e = self.endpoint().map_err(|e| e.to_string())?;
            unsafe { e.SetMasterVolumeLevelScalar(v, &contexte()).map_err(|e| e.to_string()) }
        }

        fn set_general_muet(&self, m: bool) -> Result<(), String> {
            let e = self.endpoint().map_err(|e| e.to_string())?;
            unsafe { e.SetMute(m, &contexte()).map_err(|e| e.to_string()) }
        }

        fn sorties(&self) -> Result<Vec<Sortie>, String> {
            let run = || -> windows::core::Result<Vec<Sortie>> {
                let def = self.device().and_then(|d| unsafe { d.GetId() }.map(take)).ok();
                let col = unsafe { self.en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)? };
                (0..unsafe { col.GetCount()? })
                    .map(|i| {
                        let d = unsafe { col.Item(i)? };
                        let id = take(unsafe { d.GetId()? });
                        Ok(Sortie { nom: name_of(&d)?, defaut: def.as_deref() == Some(id.as_str()), id })
                    })
                    .collect()
            };
            run().map_err(|e| e.to_string())
        }

        fn set_sortie(&self, id: &str) -> Result<(), String> {
            // sortie des appels : elle suit, sauf si l'utilisateur l'a mise ailleurs dans Windows
            let id_de = |role| unsafe { self.en.GetDefaultAudioEndpoint(eRender, role).and_then(|d| d.GetId()) }.map(take).ok();
            let appels = super::appels_suivent(id_de(eConsole).as_deref(), id_de(eCommunications).as_deref());
            policy::set_default(id, appels)?;
            self.vider();
            Ok(())
        }

        fn set_sortie_app(&self, app: &str, id: Option<&str>) -> Result<(), String> {
            let Some(p) = self.par_app() else { return Err(socle::tr!("Non géré par ce Windows").into()) };
            if self.ctls.borrow().is_empty() {
                self.sessions()?;
            }
            let mut pids: Vec<u32> = self.ctls.borrow().iter().filter(|c| c.app == app && c.pid != 0).map(|c| c.pid).collect();
            pids.dedup();
            if pids.is_empty() {
                return Err(format!("app introuvable : {app}"));
            }
            for pid in pids {
                par_app::ecrire(p, pid, id)?;
            }
            Ok(())
        }

        fn cretes(&self) -> (f32, Vec<(String, f32)>) {
            let g = self.maitre.borrow().as_ref().and_then(|(_, m)| m.as_ref().and_then(|m| unsafe { m.GetPeakValue() }.ok())).unwrap_or(0.0);
            let mut out: Vec<(String, f32)> = vec![];
            for c in self.ctls.borrow().iter() {
                let p = c.meter.as_ref().and_then(|m| unsafe { m.GetPeakValue() }.ok()).unwrap_or(0.0);
                match out.iter_mut().find(|(a, _)| *a == c.app) {
                    Some((_, q)) => *q = q.max(p),
                    None => out.push((c.app.clone(), p)),
                }
            }
            (g, out)
        }

        fn oublier(&self) {
            self.vider();
        }
    }

    /// Sortie d'une app, comme « Mélangeur de volume » des Paramètres : interface non documentée
    /// `IAudioPolicyConfigFactory` (la même qu'EarTrumpet et SoundSwitch), isolée ici. Windows
    /// garde le choix par exe. Absente ou changée : `None`, et l'appli le dit.
    mod par_app {
        use super::*;

        /// Windows 10 21H2 et après, puis avant.
        const IIDS: [GUID; 2] = [GUID::from_u128(0xab3d4648_e242_459f_b02f_541c70306324), GUID::from_u128(0x2a59116d_6c4f_45e0_a74f_707e3fef9258)];
        /// Forme attendue des identifiants : `\\?\SWD#MMDEVAPI#<id>#<interface de rendu>`.
        const AVANT: &str = r"\\?\SWD#MMDEVAPI#";
        const APRES: &str = "#{e6327cad-dcec-4949-ae8a-991e976a79d2}";

        #[link(name = "combase", kind = "raw-dylib")]
        unsafe extern "system" {
            fn RoGetActivationFactory(classe: *mut c_void, iid: *const GUID, f: *mut *mut c_void) -> HRESULT;
        }

        #[repr(C)]
        struct Vtbl {
            base: IUnknown_Vtbl,
            // IInspectable, puis 19 méthodes sans rapport (volumes de groupe, sonnerie, conversation)
            _avant: [usize; 22],
            ecrire: unsafe extern "system" fn(*mut c_void, u32, EDataFlow, ERole, *mut c_void) -> HRESULT,
            lire: unsafe extern "system" fn(*mut c_void, u32, EDataFlow, ERole, *mut *mut c_void) -> HRESULT,
        }

        /// La chaîne WinRT telle que l'attend l'interface (un pointeur), sans la donner.
        fn brut(h: &HSTRING) -> *mut c_void {
            // SAFETY : `HSTRING` est `repr(transparent)` sur ce pointeur
            unsafe { std::mem::transmute_copy(h) }
        }

        pub fn ouvrir() -> Option<IUnknown> {
            let classe = HSTRING::from("Windows.Media.Internal.AudioPolicyConfig");
            IIDS.iter().find_map(|iid| {
                let mut f = std::ptr::null_mut();
                // SAFETY : Windows rend un objet de cette interface, compté pour nous, ou une erreur
                unsafe { (RoGetActivationFactory(brut(&classe), iid, &mut f).is_ok() && !f.is_null()).then(|| IUnknown::from_raw(f)) }
            })
        }

        fn vtbl(f: &IUnknown) -> &Vtbl {
            // SAFETY : objet obtenu par l'un des deux IID, dont c'est la disposition
            unsafe { &**(f.as_raw() as *const *const Vtbl) }
        }

        /// Réponse brute de Windows : vide si l'app suit la sortie par défaut.
        pub fn demander(f: &IUnknown, pid: u32) -> windows::core::Result<String> {
            let mut s = std::ptr::null_mut();
            // SAFETY : `s` reçoit une chaîne WinRT qui nous appartient (nulle : vide)
            let s: HSTRING = unsafe {
                (vtbl(f).lire)(f.as_raw(), pid, eRender, eMultimedia, &mut s).ok()?;
                std::mem::transmute(s)
            };
            Ok(s.to_string())
        }

        pub fn lire(f: &IUnknown, pid: u32) -> Option<String> {
            Some(demander(f, pid).ok()?.strip_prefix(AVANT)?.strip_suffix(APRES)?.to_string())
        }

        pub fn ecrire(f: &IUnknown, pid: u32, id: Option<&str>) -> Result<(), String> {
            let s = id.map_or_else(HSTRING::new, |id| HSTRING::from(format!("{AVANT}{id}{APRES}")));
            for role in [eMultimedia, eConsole] {
                // SAFETY : chaîne empruntée le temps de l'appel
                unsafe { (vtbl(f).ecrire)(f.as_raw(), pid, eRender, role, brut(&s)) }.ok().map_err(|e| format!("sortie de l'appli refusée par Windows ({e})"))?;
            }
            Ok(())
        }
    }

    /// `IPolicyConfig`, interface non documentée (comme EarTrumpet et SoundSwitch), isolée ici.
    /// Un échec (Windows qui change la vtable, interface absente) remonte en erreur lisible.
    mod policy {
        use super::*;
        // Vtable après IUnknown : GetMixFormat, GetDeviceFormat, ResetDeviceFormat, SetDeviceFormat,
        // GetProcessingPeriod, SetProcessingPeriod, GetShareMode, SetShareMode, GetPropertyValue,
        // SetPropertyValue, SetDefaultEndpoint, SetEndpointVisibility.
        const CLSID: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
        const IID: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

        #[repr(C)]
        struct Vtbl {
            base: IUnknown_Vtbl,
            _avant: [usize; 10],
            set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT,
        }

        pub fn set_default(id: &str, appels: bool) -> Result<(), String> {
            let id = HSTRING::from(id);
            let r = || -> windows::core::Result<()> {
                unsafe {
                    let unk: IUnknown = CoCreateInstance(&CLSID, None, CLSCTX_ALL)?;
                    let mut raw = std::ptr::null_mut();
                    unk.query(&IID, &mut raw).ok()?;
                    let pc = IUnknown::from_raw(raw);
                    let vtbl = &**(pc.as_raw() as *const *const Vtbl);
                    for role in [eConsole, eMultimedia].into_iter().chain(appels.then_some(eCommunications)) {
                        (vtbl.set_default_endpoint)(pc.as_raw(), PCWSTR(id.as_ptr()), role).ok()?;
                    }
                    Ok(())
                }
            };
            r().map_err(|e| format!("changement de sortie refusé par Windows ({e})"))
        }
    }
}

#[cfg(test)]
mod tests {
    // Système réel : lecture seule (énumérer). Aucun réglage n'est modifié.
    use super::Audio;

    #[test]
    fn wasapi_lecture_seule() {
        let w = super::wasapi::Wasapi::new().expect("COM");
        let o = w.sorties().expect("sorties");
        assert!(o.iter().filter(|s| s.defaut).count() <= 1);
        if o.is_empty() {
            return;
        }
        let s = w.sessions().expect("sessions");
        assert!(s.iter().all(|s| !s.app.is_empty() && (0.0..=1.0).contains(&s.volume)));
        let mut apps: Vec<_> = s.iter().map(|s| &s.app).collect();
        apps.dedup();
        assert_eq!(apps.len(), s.len(), "une ligne par app");
        let (g, _) = w.general().expect("général");
        assert!((0.0..=1.0).contains(&g));
    }

    /// Sortie par app sur le vrai Windows, lecture seule : l'interface existe et répond.
    #[test]
    fn sortie_par_app_lecture() {
        let w = super::wasapi::Wasapi::new().expect("COM");
        w.sessions().expect("sessions");
        // (absente d'une autre version de Windows : l'appli le dit, ce n'est pas un échec)
        for (app, r) in w.reponses().unwrap_or_default() {
            println!("{app} · {r:?}");
            assert!(r.is_ok(), "{app}");
        }
    }

    #[test]
    fn sessions_retenues() {
        let sur = ["casque", "tv"];
        assert_eq!(super::retenir(&sur, None, "casque"), [true, false]);
        assert_eq!(super::retenir(&sur, Some("tv"), "casque"), [false, true]);
        assert_eq!(super::retenir(&sur, Some("partie"), "casque"), [true, false]);
        assert_eq!(super::retenir(&sur, None, "autre"), [true, true]);
    }

    /// Une sortie d'appels réglée à part dans Windows n'est pas écrasée.
    #[test]
    fn sortie_des_appels() {
        assert!(super::appels_suivent(Some("casque"), Some("casque")));
        assert!(super::appels_suivent(Some("casque"), None));
        assert!(!super::appels_suivent(Some("enceintes"), Some("casque")));
    }

    #[test]
    fn cle_exe() {
        assert_eq!(super::cle(r"C:\Riot Games\VALORANT.exe"), "valorant");
        assert_eq!(super::cle("Discord"), "discord");
    }
}
