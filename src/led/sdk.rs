//! Client du serveur SDK d'OpenRGB (TCP, 127.0.0.1:6742), écrit à la main d'après
//! `Documentation/OpenRGBSDK.md` (release 1.1). On parle le protocole 3 (modes avec luminosité,
//! sans segments ni accusés) : le serveur 1.1 (protocole 6) le sert tel quel.
//! Rien n'est écrit sur le matériel ici : seulement des paquets vers OpenRGB.

use std::io::{Read, Write};
use std::net::TcpStream;

pub const PROTO: u32 = 3;

pub const COMPTE: u32 = 0;
pub const DONNEES: u32 = 1;
pub const VERSION: u32 = 40;
pub const NOM_CLIENT: u32 = 50;
pub const LISTE_CHANGEE: u32 = 100;
pub const TAILLE_ZONE: u32 = 1000;
pub const MAJ_LEDS: u32 = 1050;
pub const MAJ_MODE: u32 = 1101;

pub const PAR_LED: u32 = 1 << 5;
pub const COULEUR_MODE: u32 = 1 << 6;
pub const LUMINOSITE: u32 = 1 << 4;
const COULEURS_PAR_LED: u32 = 1;
const COULEURS_DU_MODE: u32 = 2;

/// Couleur OpenRGB : rouge dans l'octet bas.
pub fn rgb(c: [u8; 3]) -> u32 {
    c[0] as u32 | (c[1] as u32) << 8 | (c[2] as u32) << 16
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mode {
    pub nom: String,
    pub valeur: i32,
    pub flags: u32,
    pub vitesse_min: u32,
    pub vitesse_max: u32,
    pub lum_min: u32,
    pub lum_max: u32,
    pub couleurs_min: u32,
    pub couleurs_max: u32,
    pub vitesse: u32,
    pub lum: u32,
    pub direction: u32,
    pub mode_couleur: u32,
    pub couleurs: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Zone {
    pub nom: String,
    pub leds: u32,
    /// zone redimensionnable si `min < max` (en-têtes ARGB : rien ne dit ce qui y est branché)
    pub min: u32,
    pub max: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Appareil {
    pub genre: i32,
    pub nom: String,
    pub vendeur: String,
    pub location: String,
    pub actif: i32,
    pub modes: Vec<Mode>,
    pub zones: Vec<Zone>,
    pub couleurs: Vec<u32>,
}

impl Appareil {
    /// Clé stable (réglages par appareil) : nom et emplacement.
    pub fn cle(&self) -> String {
        format!("{}|{}", self.nom, self.location)
    }
    pub fn mode(&self, nom: &str) -> Option<usize> {
        self.modes.iter().position(|m| m.nom.eq_ignore_ascii_case(nom))
    }
}

// --- lecture -----------------------------------------------------------------------------------

struct Lecteur<'a>(&'a [u8]);

impl Lecteur<'_> {
    fn octets(&mut self, n: usize) -> Result<&[u8], String> {
        if self.0.len() < n {
            return Err("données d'appareil tronquées".into());
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.octets(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.octets(4)?.try_into().unwrap()))
    }
    fn texte(&mut self) -> Result<String, String> {
        let n = self.u16()? as usize;
        Ok(String::from_utf8_lossy(self.octets(n)?).trim_end_matches('\0').to_string())
    }
    fn couleurs(&mut self) -> Result<Vec<u32>, String> {
        (0..self.u16()?).map(|_| self.u32()).collect()
    }
}

/// Réponse à `DONNEES` (protocole 3).
pub fn lire_appareil(d: &[u8]) -> Result<Appareil, String> {
    let mut l = Lecteur(d);
    l.u32()?; // taille
    let genre = l.u32()? as i32;
    let nom = l.texte()?;
    let vendeur = l.texte()?;
    l.texte()?; // description
    l.texte()?; // version
    l.texte()?; // numéro de série
    let location = l.texte()?;
    let nb = l.u16()?;
    let actif = l.u32()? as i32;
    let mut modes = vec![];
    for _ in 0..nb {
        modes.push(Mode {
            nom: l.texte()?,
            valeur: l.u32()? as i32,
            flags: l.u32()?,
            vitesse_min: l.u32()?,
            vitesse_max: l.u32()?,
            lum_min: l.u32()?,
            lum_max: l.u32()?,
            couleurs_min: l.u32()?,
            couleurs_max: l.u32()?,
            vitesse: l.u32()?,
            lum: l.u32()?,
            direction: l.u32()?,
            mode_couleur: l.u32()?,
            couleurs: l.couleurs()?,
        });
    }
    let mut zones = vec![];
    for _ in 0..l.u16()? {
        let nom = l.texte()?;
        l.u32()?; // type
        let min = l.u32()?;
        let max = l.u32()?;
        let leds = l.u32()?;
        let n = l.u16()? as usize; // carte matricielle
        l.octets(n)?;
        zones.push(Zone { nom, leds, min, max });
    }
    for _ in 0..l.u16()? {
        l.texte()?;
        l.u32()?;
    }
    let couleurs = l.couleurs()?;
    Ok(Appareil { genre, nom, vendeur, location, actif, modes, zones, couleurs })
}

// --- écriture ----------------------------------------------------------------------------------

pub fn paquet(dev: u32, id: u32, data: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(16 + data.len());
    v.extend_from_slice(b"ORGB");
    for x in [dev, id, data.len() as u32] {
        v.extend_from_slice(&x.to_le_bytes());
    }
    v.extend_from_slice(data);
    v
}

fn pousser_couleurs(v: &mut Vec<u8>, c: &[u32]) {
    v.extend_from_slice(&(c.len() as u16).to_le_bytes());
    for x in c {
        v.extend_from_slice(&x.to_le_bytes());
    }
}

pub fn mode_data(i: usize, m: &Mode) -> Vec<u8> {
    let mut v = vec![0u8; 4];
    v.extend_from_slice(&(i as i32).to_le_bytes());
    let nom = format!("{}\0", m.nom);
    v.extend_from_slice(&(nom.len() as u16).to_le_bytes());
    v.extend_from_slice(nom.as_bytes());
    for x in [m.valeur as u32, m.flags, m.vitesse_min, m.vitesse_max, m.lum_min, m.lum_max, m.couleurs_min, m.couleurs_max, m.vitesse, m.lum, m.direction, m.mode_couleur] {
        v.extend_from_slice(&x.to_le_bytes());
    }
    pousser_couleurs(&mut v, &m.couleurs);
    let n = v.len() as u32;
    v[..4].copy_from_slice(&n.to_le_bytes());
    v
}

/// `ResizeZone` : indice de la zone, nouvelle taille.
pub fn taille_data(zone: usize, n: u32) -> Vec<u8> {
    [(zone as i32).to_le_bytes(), (n as i32).to_le_bytes()].concat()
}

pub fn leds_data(c: &[u32]) -> Vec<u8> {
    let mut v = vec![0u8; 4];
    pousser_couleurs(&mut v, c);
    let n = v.len() as u32;
    v[..4].copy_from_slice(&n.to_le_bytes());
    v
}

/// Ce qu'on demande à un appareil.
#[derive(Clone, Debug, PartialEq)]
pub enum Demande {
    Eteint,
    Couleur([u8; 3]),
    /// mode par nom ; la couleur sert si le mode en prend une
    Mode(String, [u8; 3]),
    /// état noté avant notre premier changement ; s'il est inconnu (OpenRGB ne relit pas les
    /// couleurs de la RAM ni de la carte mère : « Direct, tout noir »), cette couleur
    Origine([u8; 3]),
}

/// Paquets (id, données) pour amener `a` à `d`. Met aussi `a` à jour (mode actif, couleurs).
/// Un appareil sans le mode demandé prend la couleur (sinon il resterait tel quel, éteint
/// par exemple, quand un mode propre à la carte graphique est choisi pour tout).
/// `k` (0 à 1) : intensité pendant un fondu ; couleurs multipliées, ou luminosité du mode
/// quand il ne prend pas de couleur.
pub fn plan(a: &mut Appareil, d: &Demande, origine: Option<&Appareil>, k: f32) -> Vec<(u32, Vec<u8>)> {
    let k = k.clamp(0.0, 1.0);
    let fois = |c: &[u8; 3]| c.map(|x| (x as f32 * k).round() as u8);
    let d = &match d {
        Demande::Couleur(c) => Demande::Couleur(fois(c)),
        Demande::Mode(n, c) => Demande::Mode(n.clone(), fois(c)),
        d => d.clone(),
    };
    let couleur_seule = |a: &mut Appareil, c: [u8; 3]| -> Vec<(u32, Vec<u8>)> {
        // mode fixe d'abord (tenu par le matériel), sinon Direct, sinon le premier à couleurs
        let i = ["static", "direct", "custom"].iter().find_map(|n| a.mode(n).filter(|&i| a.modes[i].flags & (PAR_LED | COULEUR_MODE) != 0)).or_else(|| a.modes.iter().position(|m| m.flags & (PAR_LED | COULEUR_MODE) != 0));
        match i {
            Some(i) => avec_couleur(a, i, c),
            None => vec![],
        }
    };
    match d {
        Demande::Eteint => match a.mode("off") {
            Some(i) => {
                a.actif = i as i32;
                vec![(MAJ_MODE, mode_data(i, &a.modes[i]))]
            }
            None => couleur_seule(a, [0, 0, 0]),
        },
        Demande::Couleur(c) => couleur_seule(a, *c),
        Demande::Mode(nom, c) => match a.mode(nom) {
            Some(i) if a.modes[i].flags & (PAR_LED | COULEUR_MODE) != 0 => avec_couleur(a, i, *c),
            Some(i) => {
                a.actif = i as i32;
                // luminosité de l'utilisateur (notée avant notre premier changement), × k
                let haut = origine.and_then(|o| o.modes.get(i)).map_or(a.modes[i].lum_max, |o| o.lum);
                let m = &mut a.modes[i];
                if m.flags & LUMINOSITE != 0 {
                    m.lum = (m.lum_min as f32 + (haut as f32 - m.lum_min as f32) * k).round().max(0.0) as u32;
                }
                vec![(MAJ_MODE, mode_data(i, m))]
            }
            None => couleur_seule(a, *c),
        },
        Demande::Origine(secours) => {
            let Some(o) = origine else { return vec![] };
            let i = o.actif.max(0) as usize;
            let Some(m) = o.modes.get(i) else { return vec![] };
            if m.mode_couleur == COULEURS_PAR_LED && o.couleurs.iter().all(|&c| c == 0) {
                return couleur_seule(a, *secours);
            }
            let mut v = vec![(MAJ_MODE, mode_data(i, m))];
            if m.mode_couleur == COULEURS_PAR_LED && !o.couleurs.is_empty() {
                v.push((MAJ_LEDS, leds_data(&o.couleurs)));
            }
            *a = Appareil { nom: a.nom.clone(), location: a.location.clone(), ..o.clone() };
            v
        }
    }
}

fn avec_couleur(a: &mut Appareil, i: usize, c: [u8; 3]) -> Vec<(u32, Vec<u8>)> {
    let m = &mut a.modes[i];
    if m.flags & LUMINOSITE != 0 {
        m.lum = m.lum_max;
    }
    a.actif = i as i32;
    if m.flags & PAR_LED != 0 {
        m.mode_couleur = COULEURS_PAR_LED;
        a.couleurs = vec![rgb(c); a.couleurs.len()];
        vec![(MAJ_MODE, mode_data(i, m)), (MAJ_LEDS, leds_data(&a.couleurs))]
    } else {
        m.mode_couleur = COULEURS_DU_MODE;
        let n = m.couleurs.len().max(m.couleurs_min as usize).max(1).min(m.couleurs_max.max(1) as usize);
        m.couleurs = vec![rgb(c); n];
        vec![(MAJ_MODE, mode_data(i, m))]
    }
}

// --- connexion ---------------------------------------------------------------------------------

pub fn lire_paquet(s: &mut impl Read) -> std::io::Result<(u32, u32, Vec<u8>)> {
    let mut h = [0u8; 16];
    s.read_exact(&mut h)?;
    if &h[..4] != b"ORGB" {
        return Err(std::io::Error::other("en-tête OpenRGB invalide"));
    }
    let u = |i: usize| u32::from_le_bytes(h[i..i + 4].try_into().unwrap());
    let n = u(12) as usize;
    if n > 8 << 20 {
        return Err(std::io::Error::other("paquet trop gros"));
    }
    let mut d = vec![0u8; n];
    s.read_exact(&mut d)?;
    Ok((u(4), u(8), d))
}

pub fn ecrire(s: &mut TcpStream, dev: u32, id: u32, data: &[u8]) -> std::io::Result<()> {
    s.write_all(&paquet(dev, id, data))
}

#[cfg(test)]
pub mod faux {
    //! Faux serveur OpenRGB pour les tests (jamais les vraies LED).
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    pub fn texte(v: &mut Vec<u8>, s: &str) {
        let s = format!("{s}\0");
        v.extend_from_slice(&(s.len() as u16).to_le_bytes());
        v.extend_from_slice(s.as_bytes());
    }

    /// Données d'appareil au protocole 3 (l'inverse de `lire_appareil`).
    pub fn encoder(a: &Appareil) -> Vec<u8> {
        let mut v = vec![0u8; 4];
        v.extend_from_slice(&(a.genre as u32).to_le_bytes());
        for s in [a.nom.as_str(), &a.vendeur, "desc", "1.0", "", &a.location] {
            texte(&mut v, s);
        }
        v.extend_from_slice(&(a.modes.len() as u16).to_le_bytes());
        v.extend_from_slice(&a.actif.to_le_bytes());
        for (i, m) in a.modes.iter().enumerate() {
            v.extend_from_slice(&mode_data(i, m)[8..]);
        }
        v.extend_from_slice(&(a.zones.len() as u16).to_le_bytes());
        for z in &a.zones {
            texte(&mut v, &z.nom);
            for x in [1, z.min, z.max, z.leds] {
                v.extend_from_slice(&x.to_le_bytes());
            }
            // une carte matricielle 1 × 2 pour exercer la lecture
            v.extend_from_slice(&16u16.to_le_bytes());
            for x in [1u32, 2, 0, 1] {
                v.extend_from_slice(&x.to_le_bytes());
            }
        }
        v.extend_from_slice(&(a.couleurs.len() as u16).to_le_bytes());
        for i in 0..a.couleurs.len() {
            texte(&mut v, &format!("LED {i}"));
            v.extend_from_slice(&0u32.to_le_bytes());
        }
        pousser_couleurs(&mut v, &a.couleurs);
        let n = v.len() as u32;
        v[..4].copy_from_slice(&n.to_le_bytes());
        v
    }

    pub fn mode(nom: &str, flags: u32) -> Mode {
        Mode { nom: nom.into(), valeur: 7, flags, vitesse_min: 0, vitesse_max: 4, lum_min: 0, lum_max: 100, couleurs_min: 1, couleurs_max: 2, vitesse: 2, lum: 30, direction: 0, mode_couleur: if flags & PAR_LED != 0 { 1 } else if flags & COULEUR_MODE != 0 { 2 } else { 0 }, couleurs: vec![] }
    }

    pub fn ram() -> Appareil {
        Appareil { genre: 1, nom: "Corsair Vengeance Pro RGB".into(), vendeur: "Corsair".into(), location: "I2C: PIIX4, address 0x58".into(), actif: 1, modes: vec![mode("Direct", PAR_LED), mode("Static", COULEUR_MODE | LUMINOSITE), mode("Rainbow Wave", 1), mode("Off", 0)], zones: vec![Zone { nom: "DRAM".into(), leds: 10, min: 10, max: 10 }], couleurs: vec![0; 10] }
    }

    pub fn clavier() -> Appareil {
        Appareil { genre: 5, nom: "Clavier".into(), vendeur: "X".into(), location: r"HID: \\?\HID#VID_320F&PID_5088".into(), actif: 0, modes: vec![mode("Direct", PAR_LED), mode("Breathing", COULEUR_MODE)], zones: vec![Zone { nom: "Touches".into(), leds: 3, min: 3, max: 3 }, Zone { nom: "D_LED1".into(), leds: 0, min: 0, max: 100 }], couleurs: vec![0; 3] }
    }

    /// Serveur sur un port libre. Renvoie (port, paquets reçus, appareils servis).
    pub type Recus = Arc<Mutex<Vec<(u32, u32, Vec<u8>)>>>;
    #[allow(clippy::type_complexity)]
    pub fn serveur(appareils: Vec<Appareil>) -> (u16, Recus, Arc<Mutex<Vec<Appareil>>>, Arc<Mutex<Option<TcpStream>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let recus: Recus = Default::default();
        let app = Arc::new(Mutex::new(appareils));
        let courant: Arc<Mutex<Option<TcpStream>>> = Default::default();
        let (r, a, c) = (recus.clone(), app.clone(), courant.clone());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { break };
                *c.lock().unwrap() = s.try_clone().ok();
                while let Ok((dev, id, d)) = lire_paquet(&mut s) {
                    r.lock().unwrap().push((dev, id, d.clone()));
                    let rep = match id {
                        VERSION => Some(6u32.to_le_bytes().to_vec()),
                        COMPTE => Some((a.lock().unwrap().len() as u32).to_le_bytes().to_vec()),
                        TAILLE_ZONE => {
                            // le vrai serveur refait la liste des LED de l'appareil
                            let (z, n) = (u32::from_le_bytes(d[..4].try_into().unwrap()) as usize, u32::from_le_bytes(d[4..8].try_into().unwrap()));
                            let mut v = a.lock().unwrap();
                            let ap = &mut v[dev as usize];
                            ap.zones[z].leds = n;
                            let total = ap.zones.iter().map(|z| z.leds).sum::<u32>() as usize;
                            ap.couleurs.resize(total, 0);
                            None
                        }
                        DONNEES => {
                            assert_eq!(d, PROTO.to_le_bytes(), "protocole demandé");
                            a.lock().unwrap().get(dev as usize).map(encoder)
                        }
                        _ => None,
                    };
                    if let Some(rep) = rep {
                        let _ = s.write_all(&paquet(dev, id, &rep));
                    }
                }
            }
        });
        (port, recus, app, courant)
    }
}

#[cfg(test)]
mod tests {
    use super::faux::*;
    use super::*;

    #[test]
    fn aller_retour_des_donnees() {
        for a in [ram(), clavier()] {
            assert_eq!(lire_appareil(&encoder(&a)).unwrap(), a);
        }
        assert!(lire_appareil(&encoder(&ram())[..40]).is_err(), "tronqué : erreur, pas de panique");
        assert_eq!(rgb([0x12, 0x34, 0x56]), 0x563412);
    }

    #[test]
    fn plans() {
        // couleur : mode fixe (couleur du mode) plutôt que Direct
        let mut a = ram();
        let p = plan(&mut a, &Demande::Couleur([255, 0, 0]), None, 1.0);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].0, MAJ_MODE);
        assert_eq!(a.actif, 1);
        assert_eq!((a.modes[1].couleurs.clone(), a.modes[1].mode_couleur, a.modes[1].lum), (vec![0xFF], 2, 100));
        // l'en-tête de taille compte le paquet entier, l'indice suit
        assert_eq!(u32::from_le_bytes(p[0].1[..4].try_into().unwrap()) as usize, p[0].1.len());
        assert_eq!(i32::from_le_bytes(p[0].1[4..8].try_into().unwrap()), 1);
        // éteint : le mode Off
        let mut a = ram();
        assert_eq!(plan(&mut a, &Demande::Eteint, None, 1.0)[0].1[4..8], 3i32.to_le_bytes());
        // sans Off ni Static : Direct en noir, couleurs de chaque LED
        let mut k = clavier();
        let p = plan(&mut k, &Demande::Eteint, None, 1.0);
        assert_eq!(p.iter().map(|x| x.0).collect::<Vec<_>>(), [MAJ_MODE, MAJ_LEDS]);
        assert_eq!(p[1].1, leds_data(&[0, 0, 0]));
        // mode absent : la couleur ; mode sans couleur : juste le mode
        let p = plan(&mut k, &Demande::Mode("Rainbow Wave".into(), [1, 2, 3]), None, 1.0);
        assert_eq!(p[1].1, leds_data(&[rgb([1, 2, 3]); 3]));
        let mut a = ram();
        assert_eq!(plan(&mut a, &Demande::Mode("rainbow wave".into(), [1, 2, 3]), None, 1.0).len(), 1);
        // origine : mode et couleurs d'avant
        let o = clavier();
        let mut k = clavier();
        plan(&mut k, &Demande::Couleur([9, 9, 9]), None, 1.0);
        let p = plan(&mut k, &Demande::Origine([0, 0, 0]), Some(&o), 1.0);
        assert_eq!(p[1].1, leds_data(&o.couleurs));
        assert_eq!(k, o);
        // origine inconnue (Direct tout noir) : la couleur de secours, pas le noir
        let mut o = ram();
        o.actif = 0;
        let mut a = o.clone();
        plan(&mut a, &Demande::Eteint, None, 1.0);
        plan(&mut a, &Demande::Origine([5, 6, 7]), Some(&o), 1.0);
        assert_eq!(a.modes[1].couleurs, vec![rgb([5, 6, 7])]);
    }
}
