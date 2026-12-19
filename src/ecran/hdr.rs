//! HDR de Windows, écran par écran : lire, allumer, couper (API d'affichage documentée, la même que
//! Paramètres). Windows 11 24H2 sépare le HDR de la gestion des couleurs : on lui parle avec sa
//! forme récente, puis avec l'ancienne si elle n'existe pas.

use socle::tr;

/// Un écran actif, tel que Windows le décrit.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Info {
    /// chemin de l'écran (`\\?\DISPLAY#SAM7454#…`) : stable d'un démarrage à l'autre
    pub id: String,
    pub nom: String,
    /// nom GDI (`\\.\DISPLAY1`), le lien avec la rampe et le DDC/CI
    pub gdi: String,
    pub possible: bool,
    pub actif: bool,
}

pub trait Hdr {
    fn lire(&self) -> Vec<Info>;
    fn regler(&mut self, id: &str, oui: bool) -> Result<(), String>;
}

/// Essais : deux écrans inventés, dont un seul fait du HDR.
pub struct Faux(pub Vec<Info>);

impl Faux {
    pub fn demo() -> Self {
        let i = |n: u32, nom: &str, possible| Info { id: format!("faux-{n}"), nom: nom.into(), gdi: format!(r"\\.\DISPLAY{n}"), possible, actif: false };
        Faux(vec![i(1, "Desk 34", true), i(2, "Side 24", false)])
    }
}

impl Hdr for Faux {
    fn lire(&self) -> Vec<Info> {
        self.0.clone()
    }
    fn regler(&mut self, id: &str, oui: bool) -> Result<(), String> {
        let e = self.0.iter_mut().find(|e| e.id == id && e.possible).ok_or("?")?;
        e.actif = oui;
        Ok(())
    }
}

/// Vrai HDR, ou le factice en mode test (règle n° 0).
pub fn ouvrir(test: bool) -> Box<dyn Hdr> {
    if test || cfg!(test) { Box::new(Faux::demo()) } else { Box::new(Win) }
}

/// Le HDR est-il actif ? `None` : aucun écran branché n'en fait.
pub fn etat(h: &dyn Hdr) -> Option<bool> {
    let v = h.lire();
    v.iter().any(|e| e.possible).then(|| v.iter().any(|e| e.actif))
}

/// Allume ou coupe le HDR partout où il existe ; `None` : l'inverse de maintenant.
pub fn mettre(h: &mut dyn Hdr, voulu: Option<bool>) -> Result<String, String> {
    let Some(avant) = etat(h) else { return Err(tr!("Aucun écran HDR").into()) };
    let oui = voulu.unwrap_or(!avant);
    for e in h.lire().iter().filter(|e| e.possible && e.actif != oui) {
        h.regler(&e.id, oui)?;
    }
    Ok(dire(Some(oui)))
}

fn dire(etat: Option<bool>) -> String {
    match etat {
        Some(true) => tr!("HDR actif"),
        Some(false) => tr!("HDR coupé"),
        None => tr!("Aucun écran HDR"),
    }
    .into()
}

/// `--hdr etat|basculer|activer|couper`. `etat` répond par son code : 0 actif, 1 coupé, 2 aucun
/// écran HDR. Les autres : 0 fait, 2 impossible ou mal écrit.
pub fn cli(args: &[String], h: &mut dyn Hdr) -> (i32, String) {
    let voulu = match args.get(1).map(String::as_str) {
        Some("etat" | "état" | "status") => {
            let e = etat(h);
            return (e.map_or(2, |a| i32::from(!a)), dire(e));
        }
        Some("activer" | "on") => Some(true),
        Some("couper" | "off") => Some(false),
        Some("basculer" | "toggle") | None => None,
        Some(_) => return (2, "Control.exe --hdr <etat|basculer|activer|couper>".into()),
    };
    mettre(h, voulu).map_or_else(|e| (2, e), |t| (0, t))
}

pub struct Win;

impl Hdr for Win {
    fn lire(&self) -> Vec<Info> {
        win::chemins().iter().map(win::info).collect()
    }
    fn regler(&mut self, id: &str, oui: bool) -> Result<(), String> {
        let p = win::chemins();
        let c = p.iter().find(|c| win::info(c).id == id).ok_or_else(|| tr!("Écran débranché").to_string())?;
        match win::regler(c, oui) {
            0 => Ok(()),
            e => Err(tr!("HDR refusé par Windows (code {c})", c = e)),
        }
    }
}

mod win {
    use super::Info;
    use windows_sys::Win32::Devices::Display::*;

    /// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2` et `DISPLAYCONFIG_SET_HDR_STATE` (SDK 26100,
    /// absents de `windows-sys`).
    const LIRE_2: i32 = 15;
    const HDR: i32 = 16;
    const MODE_HDR: i32 = 2;

    #[repr(C)]
    struct Couleur2 {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
        drapeaux: u32,
        encodage: i32,
        bits: u32,
        mode: i32,
    }

    #[repr(C)]
    struct Bascule {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
        oui: u32,
    }

    /// Les écrans actifs.
    pub fn chemins() -> Vec<DISPLAYCONFIG_PATH_INFO> {
        // SAFETY : tailles demandées à Windows, tampons de ces tailles
        unsafe {
            let (mut np, mut nm) = (0u32, 0u32);
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != 0 {
                return vec![];
            }
            let mut p: Vec<DISPLAYCONFIG_PATH_INFO> = vec![std::mem::zeroed(); np as usize];
            let mut m: Vec<DISPLAYCONFIG_MODE_INFO> = vec![std::mem::zeroed(); nm as usize];
            if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, p.as_mut_ptr(), &mut nm, m.as_mut_ptr(), std::ptr::null_mut()) != 0 {
                return vec![];
            }
            p.truncate(np as usize);
            p
        }
    }

    fn cible<T>(c: &DISPLAYCONFIG_PATH_INFO, t: i32) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
        DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: t, size: size_of::<T>() as u32, adapterId: c.targetInfo.adapterId, id: c.targetInfo.id }
    }

    fn texte(t: &[u16]) -> String {
        String::from_utf16_lossy(&t[..t.iter().position(|&c| c == 0).unwrap_or(t.len())])
    }

    pub fn info(c: &DISPLAYCONFIG_PATH_INFO) -> Info {
        // SAFETY : chaque structure commence par l'en-tête qui donne son type et sa taille
        unsafe {
            let mut n: DISPLAYCONFIG_TARGET_DEVICE_NAME = std::mem::zeroed();
            n.header = cible::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(c, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME);
            DisplayConfigGetDeviceInfo(&mut n.header);
            let mut s: DISPLAYCONFIG_SOURCE_DEVICE_NAME = std::mem::zeroed();
            s.header = DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32, adapterId: c.sourceInfo.adapterId, id: c.sourceInfo.id };
            DisplayConfigGetDeviceInfo(&mut s.header);
            let (possible, actif) = hdr(c);
            let nom = texte(&n.monitorFriendlyDeviceName);
            Info { id: texte(&n.monitorDevicePath), nom: if nom.is_empty() { socle::tr!("Écran").into() } else { nom }, gdi: texte(&s.viewGdiDeviceName), possible, actif }
        }
    }

    unsafe fn hdr(c: &DISPLAYCONFIG_PATH_INFO) -> (bool, bool) {
        unsafe {
            let mut i = Couleur2 { header: cible::<Couleur2>(c, LIRE_2), drapeaux: 0, encodage: 0, bits: 0, mode: 0 };
            if DisplayConfigGetDeviceInfo(&mut i.header) == 0 {
                return (i.drapeaux & 16 != 0, i.mode == MODE_HDR);
            }
            // avant la 24H2 : bit 0 possible, bit 1 actif, bit 3 interdit
            let mut i: DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO = std::mem::zeroed();
            i.header = cible::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(c, DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO);
            if DisplayConfigGetDeviceInfo(&mut i.header) != 0 {
                return (false, false);
            }
            let v = i.Anonymous.value;
            (v & 1 != 0 && v & 8 == 0, v & 2 != 0)
        }
    }

    pub fn regler(c: &DISPLAYCONFIG_PATH_INFO, oui: bool) -> i32 {
        let mut b = Bascule { header: cible::<Bascule>(c, HDR), oui: oui as u32 };
        // SAFETY : la forme récente et l'ancienne ont la même disposition (en-tête, puis un bit)
        unsafe {
            if DisplayConfigSetDeviceInfo(&b.header) == 0 {
                return 0;
            }
            b.header.r#type = DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE;
            DisplayConfigSetDeviceInfo(&b.header)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Vec<String> {
        s.split(' ').map(String::from).collect()
    }

    #[test]
    fn commandes_et_codes() {
        let mut h = Faux::demo();
        assert_eq!(cli(&a("--hdr etat"), &mut h), (1, "HDR coupé".into()));
        assert_eq!(cli(&a("--hdr"), &mut h), (0, "HDR actif".into()));
        assert_eq!(cli(&a("--hdr etat"), &mut h).0, 0);
        // seul l'écran qui en fait a changé
        assert_eq!(h.0.iter().map(|e| e.actif).collect::<Vec<_>>(), [true, false]);
        assert_eq!(cli(&a("--hdr activer"), &mut h).0, 0);
        assert_eq!(cli(&a("--hdr couper"), &mut h).0, 0);
        assert_eq!(etat(&h), Some(false));
        assert_eq!(cli(&a("--hdr peut-etre"), &mut h).0, 2);
        h.0.remove(0);
        assert_eq!((cli(&a("--hdr etat"), &mut h).0, cli(&a("--hdr activer"), &mut h).0), (2, 2));
    }

    /// Vrais écrans, lecture seule.
    #[test]
    fn vrais_ecrans_lecture() {
        for e in Win.lire() {
            println!("{e:?}");
            assert!(!e.id.is_empty() && e.gdi.starts_with(r"\\.\"));
        }
    }
}
