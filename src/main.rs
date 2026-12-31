#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Centre : les réglages du PC en une seule appli (écran, son, micro, jeu, affichage, énergie).
//! Un seul exe en fond, une icône dans la zone de notification, un grand panneau à onglets.

mod affichage;
mod app;
mod avis;
mod batteries;
#[cfg(feature = "capture")]
mod capture;
mod cli;
mod dessin;
mod ecran;
mod energie;
mod hud;
mod jeux;
mod journal;
mod led;
mod micro;
mod nu;
mod presence;
mod raccourcis;
mod rappel;
mod scenes;
mod son;
mod stockage;
mod tray;

use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use std::cell::RefCell;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::{Window, WindowId};

/// Tables de traduction (le français est la langue source). Une par module, réunies.
pub const LANGUES: [(&str, &str); 9] = [
    ("en", include_str!("../lang/en.txt")),
    ("en", include_str!("../lang/en-micro.txt")),
    ("en", include_str!("../lang/en-affichage.txt")),
    ("en", include_str!("../lang/en-energie.txt")),
    ("en", include_str!("../lang/en-hud.txt")),
    ("en", include_str!("../lang/en-led.txt")),
    ("en", include_str!("../lang/en-presence.txt")),
    ("en", include_str!("../lang/en-batteries.txt")),
    ("en", include_str!("../lang/en-nu.txt")),
];

/// Icône du micro (absente du socle) : capsule, arc et pied. `barre` : micro coupé.
pub fn micro_icone(p: &egui::Painter, r: egui::Rect, c: egui::Color32, barre: bool) {
    let s = r.width() / 24.0;
    let pt = |x: f32, y: f32| egui::pos2(r.left() + x * s, r.top() + y * s);
    let trait_ = egui::Stroke::new(1.8 * s, c);
    p.rect_stroke(egui::Rect::from_min_max(pt(9.0, 3.0), pt(15.0, 14.0)), egui::CornerRadius::same((3.0 * s) as u8), trait_, egui::StrokeKind::Middle);
    let arc: Vec<egui::Pos2> = (0..=12).map(|i| {
        let a = std::f32::consts::PI * i as f32 / 12.0;
        pt(12.0 - 6.0 * a.cos(), 11.0 + 6.0 * a.sin())
    }).collect();
    p.add(egui::Shape::line(arc, trait_));
    p.line_segment([pt(12.0, 17.0), pt(12.0, 21.0)], trait_);
    p.line_segment([pt(8.5, 21.0), pt(15.5, 21.0)], trait_);
    if barre {
        p.line_segment([pt(4.0, 4.0), pt(20.0, 20.0)], egui::Stroke::new(2.2 * s, c));
    }
}

/// Rendu CPU (comme les autres apps) : pas de contexte GPU, ~0 % au repos.
struct Gfx {
    window: Rc<Window>,
    egui: egui_winit::State,
    _context: softbuffer::Context<Rc<Window>>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    /// partagé avec le socle, qui redessine le fond pendant un déplacement de la fenêtre
    renderer: Rc<RefCell<EguiSoftwareRender>>,
}

enum UserEvent {
    RepaintAt(Instant),
    Tray(tray::Event),
    Args(Vec<String>),
    Veille(son::veille::Signal),
    /// Copper demande la fermeture pour mettre Control à jour
    Copper,
    /// la mise à jour avance (reprise dans `tick`, panneau ouvert ou fermé)
    Maj,
}

struct Runner {
    ctx: egui::Context,
    proxy: winit::event_loop::EventLoopProxy<UserEvent>,
    gfx: Option<Gfx>,
    app: Option<app::App>,
    next_repaint: Option<Instant>,
    start_hidden: bool,
    /// la fenêtre est le mini-panneau près de l'horloge (remise au grand format dès qu'elle se ferme)
    mini: bool,
    /// c'est la fenêtre de « Windows nu » : au-dessus des autres, et le focus peut partir
    nu: bool,
    /// sa taille, et son coin en bas à droite une fois déplacée à la souris
    nu_taille: egui::Vec2,
    nu_coin: Option<(i32, i32)>,
    nu_deplacee: bool,
    nu_dessus: bool,
    /// relancé par une mise à jour : le panneau ne s'ouvre pas par-dessus un jeu
    apres_maj: bool,
    /// fermée par perte du focus (le clic sur l'icône qui suit ne doit pas la rouvrir)
    cachee_a: Option<Instant>,
    /// focus perdu, pas encore décidé : la pipette du socle prend le focus sans qu'on ait quitté
    focus_perdu: Option<Instant>,
    frames: u32,
    /// la version en cours a été dite bonne (`confirm_started`)
    confirmee: bool,
    /// thème reçu panneau fermé : jusque-là, les images sont faites sans être montrées
    preparer: Option<Instant>,
    /// images passées à attendre le fond avant une capture d'essai
    attente: u32,
    textures: Option<egui::TexturesDelta>,
    /// arguments du lancement (commande à appliquer une fois prêt)
    args: Vec<String>,
    /// séquence à capturer (`CENTRE_SEQUENCE`, feature `capture`) et agrandissement (`CENTRE_ECHELLE`)
    #[cfg(feature = "capture")]
    seq: Option<capture::Seq>,
    #[cfg(feature = "capture")]
    echelle: f32,
}

/// Entre la perte du focus et la fermeture du panneau.
const DELAI_FOCUS: Duration = Duration::from_millis(60);

/// Cache la fenêtre à l'écran sans la fermer, le temps d'une image.
fn voiler(hwnd: isize, oui: bool) {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
    let v = oui as i32;
    // SAFETY : entier de 4 octets, comme annoncé ; une poignée nulle est refusée sans effet
    unsafe { DwmSetWindowAttribute(hwnd as _, DWMWA_CLOAK as u32, (&raw const v).cast(), 4) };
}

/// Coins arrondis de Windows 11 pour le mini-panneau (le grand garde ceux de Windows par défaut).
fn arrondir(hwnd: isize, oui: bool) {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT, DWMWCP_ROUND, DwmSetWindowAttribute};
    let v = if oui { DWMWCP_ROUND } else { DWMWCP_DEFAULT };
    // SAFETY : entier de 4 octets, comme annoncé ; refusé sans effet avant Windows 11
    unsafe { DwmSetWindowAttribute(hwnd as _, DWMWA_WINDOW_CORNER_PREFERENCE as u32, (&raw const v).cast(), 4) };
}

/// Montre la fenêtre sans lui donner le focus, au-dessus des autres.
fn poser_dessus(hwnd: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    // SAFETY : notre fenêtre ; une poignée nulle est refusée sans effet
    unsafe {
        ShowWindow(hwnd as _, SW_SHOWNOACTIVATE);
        SetWindowPos(hwnd as _, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// L'inverse (winit ne sait pas que `poser_dessus` l'a montrée).
fn retirer(hwnd: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    // SAFETY : notre fenêtre ; une poignée nulle est refusée sans effet
    unsafe {
        SetWindowPos(hwnd as _, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        ShowWindow(hwnd as _, SW_HIDE);
    }
}

fn hwnd_of(w: &Window) -> isize {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match w.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => 0,
    }
}

impl Runner {
    fn visible(&self) -> bool {
        self.app.as_ref().is_some_and(|a| a.visible)
    }

    fn paint(&mut self) {
        let (Some(gfx), Some(app)) = (self.gfx.as_mut(), self.app.as_mut()) else { return };
        let size = gfx.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
        let mut raw = gfx.egui.take_egui_input(&gfx.window);
        socle::testmode::prepare_input(&mut raw);
        #[cfg(feature = "capture")]
        if let Some(s) = self.seq.as_mut() {
            s.entree(&mut raw, self.ctx.pixels_per_point(), app.hab.fond_actif().source.est_uni() || app.hab.calques().is_some() || app.hab.erreur().is_some());
        }
        let mini = self.mini;
        let out = self.ctx.run_ui(raw, |ui| if mini { app.mini(ui) } else { app.frame(ui) });
        gfx.egui.handle_platform_output(&gfx.window, out.platform_output);
        let prims = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        // textures pas encore envoyées (surface indisponible à l'image d'avant) : on les garde
        let mut delta = self.textures.take().unwrap_or_default();
        delta.append(out.textures_delta);
        if gfx.surface.resize(w, h).is_err() {
            self.textures = Some(delta);
            return;
        }
        let Ok(mut buf) = gfx.surface.buffer_mut() else {
            self.textures = Some(delta);
            return;
        };
        // fond d'image et verre (ou couleur unie), puis egui dessine par-dessus
        if mini {
            // couleur unie : rien à préparer, le mini-panneau s'ouvre d'un coup
            let c = app.pal.popup;
            buf.fill(u32::from_be_bytes([0, c.r(), c.g(), c.b()]));
        } else {
            app.hab.composer(&self.ctx, &mut buf, w.get() as usize, h.get() as usize);
        }
        {
            let px: &mut [[u8; 4]] = bytemuck::cast_slice_mut(&mut buf[..]);
            let mut target = BufferMutRef::new(px, w.get() as usize, h.get() as usize);
            gfx.renderer.borrow_mut().render(&mut target, &prims, &delta, out.pixels_per_point);
        }
        delta.clear();
        #[cfg(feature = "capture")]
        if self.seq.as_mut().is_some_and(|s| s.image(&buf, w.get(), h.get())) {
            std::process::exit(0);
        }
        let _ = buf.present();
        self.frames += 1;
        // essais : `CENTRE_CAPTURE=fichier.png` avec le mode test → capture PrintWindow puis sortie
        // (`CENTRE_CAPTURE_FOND` : attendre d'abord le fond d'image, 5 s au plus)
        if socle::testmode::enabled()
            && self.visible()
            && let Some(f) = std::env::var_os("CENTRE_CAPTURE") {
                let attendre = std::env::var_os("CENTRE_CAPTURE_FOND").is_some() && self.app.as_ref().is_some_and(|a| a.fond_attendu()) && self.attente < 1000;
                if attendre {
                    self.attente += 1;
                    self.frames = 0;
                    std::thread::sleep(Duration::from_millis(5));
                } else if self.frames >= 8 {
                    if let Some(g) = &self.gfx
                        && let Some((w, h, px)) = socle::testmode::capture(hwnd_of(&g.window)) {
                            let _ = image::save_buffer(&f, &px, w, h, image::ColorType::Rgba8);
                        }
                    std::process::exit(0);
                }
                self.redraw();
            }
        #[cfg(feature = "capture")]
        if self.seq.is_some() {
            self.redraw();
        }
        self.after();
    }

    /// Panneau fermé, une image est demandée : passe egui sans dessin, qui reprend un thème partagé
    /// entre-temps. S'il y en a un, son image de fond est préparée (quelques images jamais
    /// montrées) pour être là dès l'ouverture. Sans aucune passe, egui n'annoncerait plus que la
    /// première demande.
    fn passe_cachee(&mut self) {
        let (Some(gfx), Some(app)) = (self.gfx.as_mut(), self.app.as_mut()) else { return };
        if self.preparer.is_none_or(|t| Instant::now() > t) {
            let vu = app.hab.apparence.partage_vu;
            let raw = gfx.egui.take_egui_input(&gfx.window);
            let out = self.ctx.run_ui(raw, |ui| app.hab.debut(ui.ctx()));
            self.textures.get_or_insert_default().append(out.textures_delta);
            if app.hab.apparence.partage_vu == vu {
                return;
            }
            self.preparer = Some(Instant::now() + Duration::from_secs(5));
        }
        self.paint();
    }

    fn after(&mut self) {
        let Some(app) = self.app.as_mut() else { return };
        let out = std::mem::take(&mut app.out);
        if out.quit {
            self.quit();
        }
        if out.hide {
            self.hide();
        }
        if out.grand {
            self.hide();
            self.show(false);
        }
        if out.deplacer
            && let Some(g) = &self.gfx {
                self.nu_deplacee = true;
                let _ = g.window.drag_window();
            }
    }

    /// Centré dans la zone de travail du moniteur principal, sans dépasser ; le mini-panneau, en
    /// bas à droite.
    fn placer(&self) {
        let Some(g) = &self.gfx else { return };
        let k = g.window.scale_factor();
        let (l, t_haut, r, b) = tray::zone_travail();
        if let (true, Some(a)) = (self.mini, &self.app) {
            // au-dessus de l'horloge
            self.ctx.set_zoom_factor(dessin::ZOOM);
            let t = a.mini_taille() * dessin::ZOOM;
            // (écran bas : la fenêtre s'arrête en haut, ses listes défilent)
            let (w, h) = (t.x as f64, t.y as f64);
            let _ = g.window.request_inner_size(LogicalSize::new(w, h));
            let m = (12.0 * k) as i32;
            let (cx, cy) = self.nu_coin.filter(|_| self.nu).unwrap_or((r - m, b - m));
            g.window.set_outer_position(PhysicalPosition::new((cx - (w * k) as i32).max(l), (cy - (h * k) as i32).max(t_haut)));
            return;
        }
        let w = (app::LARGEUR as f64).min((r - l) as f64 / k - 40.0);
        let t = t_haut;
        let h = (app::HAUTEUR as f64).min((b - t) as f64 / k - 40.0);
        // captures de test : petite fenêtre (`CENTRE_TAILLE=1024x640`)
        let taille = || std::env::var("CENTRE_TAILLE").ok().filter(|_| stockage::essai()).and_then(|v| v.split_once('x').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))));
        let (w, h): (f64, f64) = taille().unwrap_or((w, h));
        // petit écran : tout rapetisse ensemble, rien ne se tasse ni ne se chevauche
        let zoom = dessin::ZOOM * (w as f32 / app::LARGEUR).min(h as f32 / app::HAUTEUR).clamp(0.55, 1.0);
        #[cfg(feature = "capture")]
        let zoom = zoom * self.echelle;
        self.ctx.set_zoom_factor(zoom);
        #[cfg(feature = "capture")]
        let (w, h) = (w * self.echelle as f64, h * self.echelle as f64);
        let _ = g.window.request_inner_size(LogicalSize::new(w, h));
        let (pw, ph) = ((w * k) as i32, (h * k) as i32);
        g.window.set_outer_position(PhysicalPosition::new(l + (r - l - pw) / 2, t + (b - t - ph) / 2));
    }

    fn quit(&mut self) {
        if let Some(a) = self.app.as_mut() {
            a.quitter();
        }
        tray::stop();
        std::process::exit(0);
    }

    fn hide(&mut self) {
        self.focus_perdu = None;
        if let Some(g) = &self.gfx
            && !socle::testmode::enabled() {
                g.window.set_visible(false);
                if self.nu {
                    retirer(hwnd_of(&g.window));
                }
            }
        self.nu_dessus = false;
        if std::mem::take(&mut self.nu)
            && let Some(a) = self.app.as_mut() {
                a.nu.fermer_apercu();
            }
        if let Some(a) = self.app.as_mut() {
            a.visible = false;
            a.on_hide();
        }
        // grand format de nouveau : son fond se prépare panneau fermé (`passe_cachee`)
        if std::mem::take(&mut self.mini) {
            self.placer();
        }
    }

    fn show(&mut self, mini: bool) {
        if self.visible() && self.mini != mini {
            self.hide();
        }
        self.mini = mini;
        self.nu = mini && self.app.as_ref().is_some_and(|a| a.nu.montree());
        let Some(g) = &self.gfx else { return };
        // bureau fermé : la fenêtre s'affiche seule, sans prendre la main
        let discrete = self.nu && self.app.as_ref().is_some_and(|a| a.nu.actif());
        self.nu_dessus = discrete;
        if let Some(a) = self.app.as_mut() {
            self.nu_taille = a.mini_taille();
            a.visible = true;
            a.en_mini = mini;
            a.on_show();
        }
        let debut = Instant::now();
        self.placer();
        g.window.request_redraw();
        // la première image se fait sous un voile de Windows (DWM) : on ne voit jamais celle
        // d'avant la fermeture, qui peut avoir l'ancien thème
        let test = socle::testmode::enabled();
        let h = hwnd_of(&g.window);
        voiler(h, true);
        arrondir(h, mini);
        if !test {
            if discrete { poser_dessus(h) } else { g.window.set_visible(true) }
        }
        self.paint();
        // première ouverture : le fond d'image arrive en général en moins de 0,4 s
        let fin = Instant::now() + Duration::from_millis(400);
        while !mini && self.app.as_ref().is_some_and(|a| a.fond_attendu()) && Instant::now() < fin {
            std::thread::sleep(Duration::from_millis(10));
            self.paint();
        }
        voiler(h, false);
        if test {
            println!("ouverture {} ms", debut.elapsed().as_millis());
        }
        if let (false, false, Some(g)) = (test, discrete, &self.gfx) {
            g.window.focus_window();
        }
    }

    /// Fenêtre de « Windows nu » : là tant qu'il y a quelque chose à rétablir (sauf devant un plein
    /// écran), à la bonne taille. Le grand panneau peut passer devant ; fermé, elle revient.
    fn suivre_nu(&mut self) {
        let Some(a) = self.app.as_mut() else { return };
        let (montree, taille, redessiner) = (a.nu.montree(), a.mini_taille(), std::mem::take(&mut a.nu.redessiner));
        // l'aperçu demandé depuis le grand panneau prend sa place
        let demandee = a.nu.apercu.is_some();
        if montree && (!a.visible || (!self.nu && (self.mini || demandee))) {
            self.show(true);
        } else if self.nu && !montree {
            self.hide();
        } else if self.nu {
            if taille != self.nu_taille {
                self.nu_taille = taille;
                self.placer();
            }
            // aperçu confirmé : la fenêtre passe au-dessus et rend la main
            if let (true, false, false, Some(g)) = (self.app.as_ref().is_some_and(|a| a.nu.actif()), self.nu_dessus, socle::testmode::enabled(), &self.gfx) {
                poser_dessus(hwnd_of(&g.window));
                self.nu_dessus = true;
            }
            if redessiner {
                self.redraw();
            }
        }
    }

    /// Ouvre le panneau demandé, ou le ferme s'il est déjà là.
    fn basculer(&mut self, mini: bool) {
        // bureau fermé : la petite fenêtre reste, elle se déplie seulement
        if let (true, true, Some(a)) = (mini, self.nu, self.app.as_mut())
            && a.nu.actif() {
                a.nu.replie = false;
                return self.redraw();
            }
        if self.visible() && self.mini == mini {
            self.hide();
        } else if self.visible() || self.cachee_a.is_none_or(|t| t.elapsed() > Duration::from_millis(300)) {
            self.show(mini);
        }
    }

    fn redraw(&self) {
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
    }

    /// Texte pour l'utilisateur : toast dans le panneau s'il est ouvert, sinon près de l'horloge.
    fn dire(&mut self, t: String) {
        if t.is_empty() {
            return;
        }
        if self.visible() {
            avis::info(t);
        } else {
            tray::toast(&t);
        }
    }

    /// Commande transmise (instance unique) ou reçue au lancement.
    fn commande(&mut self, args: Vec<String>) {
        let Some(a) = self.app.as_mut() else { return };
        let (de, reste) = cli::origine(&args);
        if args.iter().any(|x| x == "--demarrage") {
            return;
        }
        let commande = cli::est_commande(&reste);
        let (code, t) = a.args(&args);
        if code != 0 {
            avis::erreur(t.clone());
        }
        if !commande || (de.is_none() && reste.is_empty()) {
            self.show(false);
        } else if code == 0 {
            self.dire(t);
        }
        self.redraw();
        // `--quitter` : tout de suite, même panneau caché
        self.after();
    }
}

impl ApplicationHandler<UserEvent> for Runner {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let test = socle::testmode::enabled();
        let attrs = Window::default_attributes()
            .with_title("Control")
            .with_inner_size(LogicalSize::new(app::LARGEUR as f64, app::HAUTEUR as f64))
            .with_decorations(false)
            .with_resizable(false)
            .with_skip_taskbar(true)
            .with_window_icon(window_icon())
            .with_visible(false)
            .with_active(false);
        let window = Rc::new(el.create_window(attrs).expect("création de la fenêtre"));
        if test {
            socle::testmode::hide(hwnd_of(&window));
        }
        let context = softbuffer::Context::new(window.clone()).expect("softbuffer");
        let surface = softbuffer::Surface::new(&context, window.clone()).expect("surface");
        let egui = egui_winit::State::new(self.ctx.clone(), egui::ViewportId::ROOT, &*window, Some(window.scale_factor() as f32), None, Some(4096));
        let renderer = Rc::new(RefCell::new(EguiSoftwareRender::new(ColorFieldOrder::Bgra)));
        // captures de test : faux fond d'écran Windows (`CENTRE_BUREAU=<image>`, écran 2560 × 1440)
        if let (true, Some(f)) = (test, std::env::var_os("CENTRE_BUREAU")) {
            use socle::theme::bureau::{Ajustement, Bureau, EcranBureau, RectI, imposer};
            imposer(Some(Bureau { ecrans: vec![EcranBureau { rect: RectI::new(0, 0, 2560, 1440), image: Some(f.into()) }], mode: Ajustement::Remplir, couleur: 0 }));
        }
        let importes = stockage::importer();
        let mut a = app::App::new(&self.ctx, test);
        let p = self.proxy.clone();
        a.reveiller_par(move || {
            let _ = p.send_event(UserEvent::Maj);
        });
        // captures de test : thème importé (`CENTRE_IMPORTER=<fichier>`)
        if let (true, Some(f)) = (test, std::env::var_os("CENTRE_IMPORTER")) {
            println!("{:?}", a.hab.importer_theme(&self.ctx, f.as_ref()));
        }
        a.hab.set_fenetre(hwnd_of(&window));
        let r = renderer.clone();
        a.hab.suivre(move |px, w, h| {
            if let Ok(mut r) = r.try_borrow_mut() {
                r.blit_canvas_to_buffer(&mut BufferMutRef::new(bytemuck::cast_slice_mut(px), w, h));
            }
        });
        #[cfg(feature = "capture")]
        if self.seq.is_some() {
            self.ctx.set_zoom_factor(dessin::ZOOM * self.echelle);
        }
        if !importes.is_empty() {
            avis::ok(socle::tr!("Réglages repris de : {a}", a = importes.join(", ")));
        }
        if let Some(msg) = socle::crash::pending_toast(stockage::app(), "Control") {
            avis::erreur(msg);
        }
        if let Ok(o) = std::env::var("CENTRE_ONGLET")
            && let Some(o) = app::Onglet::TOUS.into_iter().find(|x| format!("{x:?}").eq_ignore_ascii_case(&o)) {
                a.r.onglet = o;
            }
        // capture de test : palette Ctrl+K ouverte (`CENTRE_PALETTE=<recherche>`)
        if let (true, Ok(q)) = (test, std::env::var("CENTRE_PALETTE")) {
            a.ouvrir_palette(&q);
        }
        // capture de test : onglet défilé de N points (`CENTRE_DEFILER=<points>`)
        if let (true, Some(y)) = (test, std::env::var("CENTRE_DEFILER").ok().and_then(|y| y.parse().ok())) {
            a.defiler = Some(y);
        }
        // captures de test : place de la fenêtre sur le bureau (`CENTRE_ORIGINE=x,y`, fond
        // « Windows ») et mise à jour (`CENTRE_MAJ=dispo|copper|encours|echec`)
        if test {
            if let Some((x, y)) = std::env::var("CENTRE_ORIGINE").ok().and_then(|o| o.split_once(',').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)))) {
                a.hab.set_origine(Some((x, y)));
            }
            if let Ok(m) = std::env::var("CENTRE_MAJ") {
                a.montrer_maj(&m);
            }
        }
        if !test {
            // coché dans l'installeur Copper, ou par une version d'avant : on le garde
            a.r.demarrage_windows |= tray::autostart_actif();
            tray::autostart(a.r.demarrage_windows);
            if let Some((pid, exe, h)) = tray::premier_plan_actuel() {
                a.premier_plan(pid, exe, h);
            }
        }
        self.app = Some(a);
        self.gfx = Some(Gfx { window, egui, _context: context, surface, renderer });
        let args = std::mem::take(&mut self.args);
        let rien = args.is_empty();
        if !rien {
            self.commande(args);
        }
        // essai : panneau dessiné, fermé, puis rouvert après N ms ; la capture est la première image
        // de la réouverture (`CENTRE_FERMEE=<ms>`)
        if let (true, Some(ms)) = (test, std::env::var("CENTRE_FERMEE").ok().and_then(|m| m.parse().ok())) {
            self.paint();
            self.hide();
            self.frames = 8;
            let p = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(ms));
                let _ = p.send_event(UserEvent::Args(vec![]));
            });
            return;
        }
        if test || (rien && !self.start_hidden && !(self.apres_maj && tray::occupe())) {
            // capture de test : le mini-panneau (`CENTRE_MINI=1`)
            self.show(test && std::env::var_os("CENTRE_MINI").is_some());
        }
    }

    fn window_event(&mut self, _el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let vis = self.visible();
        let Some(gfx) = self.gfx.as_mut() else { return };
        let resp = gfx.egui.on_window_event(&gfx.window, &event);
        if matches!(event, WindowEvent::MouseInput { .. } | WindowEvent::KeyboardInput { .. }) {
            // ce qui change ensuite vient d'un clic ou d'une touche dans le panneau
            journal::cause(socle::tr!("panneau"));
        }
        match event {
            WindowEvent::CloseRequested => self.hide(),
            // (« Windows nu » : la fenêtre reste quand on va dans une autre)
            WindowEvent::Focused(false) if vis && !self.nu && !socle::testmode::enabled() => {
                self.focus_perdu = Some(Instant::now());
            }
            WindowEvent::Focused(true) => self.focus_perdu = None,
            WindowEvent::Moved(_) if self.nu && self.nu_deplacee => {
                if let Ok(p) = gfx.window.outer_position() {
                    let t = gfx.window.outer_size();
                    self.nu_coin = Some((p.x + t.width as i32, p.y + t.height as i32));
                }
            }
            // fond « Windows » : il reste à sa place sur le bureau
            WindowEvent::Moved(_) if self.app.as_ref().is_some_and(|a| a.hab.suit_le_bureau()) => gfx.window.request_redraw(),
            // (panneau fermé : voir `passe_cachee`)
            WindowEvent::RedrawRequested if !vis => {}
            WindowEvent::RedrawRequested => self.paint(),
            _ => {
                if resp.repaint {
                    gfx.window.request_redraw();
                }
            }
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, ev: UserEvent) {
        if matches!(ev, UserEvent::Copper) {
            // comme `--quitter`, même pendant le démarrage
            self.quit();
        }
        let Some(a) = self.app.as_mut() else { return };
        match ev {
            // `tick` suit, dans `about_to_wait`
            UserEvent::Copper | UserEvent::Maj => {}
            UserEvent::RepaintAt(t) => {
                if !a.visible {
                    if t <= Instant::now() {
                        self.passe_cachee();
                    }
                } else {
                    if t <= Instant::now() {
                        self.redraw();
                    } else {
                        self.next_repaint = Some(self.next_repaint.map_or(t, |n| n.min(t)));
                    }
                }
            }
            UserEvent::Tray(e) => {
                let t = match e {
                    tray::Event::Basculer => {
                        self.basculer(true);
                        None
                    }
                    tray::Event::Molette(n) => Some(a.son.molette_icone(n)),
                    tray::Event::Raccourci(i) => {
                        if a.r.raccourcis.get(i).is_some_and(|(x, _)| *x == raccourcis::Act::Panneau) {
                            self.basculer(false);
                            None
                        } else {
                            a.raccourci(i)
                        }
                    }
                    tray::Event::RaccourciRefuse(i) => Some(a.raccourci_refuse(i)),
                    tray::Event::Parler(bas) => {
                        a.micro.parler(bas);
                        None
                    }
                    tray::Event::Menu(1) => {
                        self.show(false);
                        None
                    }
                    // l'avancement, puis un échec, se lisent dans le panneau
                    tray::Event::Menu(app::menu::MAJ) => {
                        a.installer_maj(&self.ctx);
                        self.show(false);
                        None
                    }
                    tray::Event::Menu(c) => a.menu(c),
                    tray::Event::PremierPlan(pid, exe, h) => a.premier_plan(pid, exe, h),
                    tray::Event::Fin(pid) => {
                        a.fin(pid);
                        None
                    }
                    tray::Event::Systeme(q) => {
                        a.systeme(q);
                        None
                    }
                    // le fil des LED a du nouveau (liste, connexion) : juste redessiner
                    tray::Event::Led => None,
                    tray::Event::Son(true) => {
                        if a.vumetre() {
                            self.redraw();
                        }
                        return;
                    }
                    tray::Event::Son(false) => a.son.lecture(),
                    // lecture des batteries arrivée (reprise dans `tick`)
                    tray::Event::Batteries => None,
                    tray::Event::Ecrans => {
                        a.ecran.ecrans_changes();
                        None
                    }
                    tray::Event::Session(v) => a.session(v),
                    tray::Event::Rappel(n) => a.rappel(n),
                    // (`tick` suit)
                    tray::Event::Nu => return,
                };
                if let Some(a) = self.app.as_mut() {
                    a.maj_tray();
                }
                if let Some(t) = t {
                    self.dire(t);
                }
                self.redraw();
            }
            UserEvent::Veille(s) => {
                let t = match s {
                    son::veille::Signal::NouvelleSession => a.son.signal(false),
                    son::veille::Signal::Peripheriques => {
                        // un casque Bluetooth vient peut-être d'arriver ou de partir
                        batteries::reveiller();
                        a.micro.peripheriques();
                        a.son.signal(true)
                    }
                    son::veille::Signal::General(v, muet) => {
                        if a.son.general_change(v, muet) {
                            a.maj_tray();
                        }
                        None
                    }
                };
                if let Some(t) = t {
                    self.dire(t);
                }
                self.redraw();
            }
            UserEvent::Args(args) => self.commande(args),
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let mut next = self.next_repaint;
        if let Some(t) = self.focus_perdu {
            // la fenêtre qui prend la main est connue un instant plus tard
            let attendre = match t.elapsed() {
                d if d < DELAI_FOCUS => Some(DELAI_FOCUS - d),
                _ => socle::theme::pipette::ouverte().then_some(Duration::from_millis(200)),
            };
            match attendre {
                Some(d) => next = Some(next.map_or(Instant::now() + d, |n| n.min(Instant::now() + d))),
                None => {
                    self.focus_perdu = None;
                    if self.visible() {
                        self.cachee_a = Some(Instant::now());
                        self.hide();
                    }
                }
            }
        }
        if let Some(a) = self.app.as_mut() {
            if let Some(w) = a.tick(&self.ctx) {
                let t = Instant::now() + w;
                next = Some(next.map_or(t, |n| n.min(t)));
            }
            // messages déposés hors de l'interface : à montrer
            if !a.visible {
                for (g, t) in avis::prendre() {
                    if matches!(g, avis::Genre::Alerte | avis::Genre::Erreur) { tray::toast_long(&t) } else { tray::toast(&t) }
                }
            }
        }
        self.suivre_nu();
        // première image affichée, ou démarrage caché réussi : la nouvelle version est bonne
        if !self.confirmee && self.app.as_ref().is_some_and(|a| self.frames > 0 || !a.visible) {
            self.confirmee = true;
            if socle::update::confirm_started() {
                socle::update::accorder_copies(&["Control.exe", "Centre.exe"]);
            }
        }
        // nouvelle version lancée, panneau fermé ou non : se fermer tout de suite
        self.after();
        if let Some(t) = self.next_repaint
            && t <= Instant::now() {
                self.next_repaint = None;
                if self.visible() {
                    self.redraw();
                }
            }
        match next {
            Some(t) if t > Instant::now() => el.set_control_flow(ControlFlow::WaitUntil(t)),
            Some(_) => el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(16))),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        if let Some(a) = self.app.as_mut() {
            a.quitter();
        }
        tray::stop();
    }
}

fn window_icon() -> Option<winit::window::Icon> {
    let img = image::load_from_memory(include_bytes!("../assets/icon64.png")).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    winit::window::Icon::from_rgba(img.into_raw(), w, h).ok()
}

/// Sortie console pour la CLI (l'exe est en sous-système « windows »).
fn console() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

fn attendre_fin(pid: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !h.is_null() {
            WaitForSingleObject(h, 3000);
            CloseHandle(h);
        }
    }
}

fn relancer_detache(args: &[String]) {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
    // nos tubes de sortie ne doivent pas passer à l'appli (l'appelant attendrait leur fermeture)
    for s in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        unsafe { SetHandleInformation(GetStdHandle(s), HANDLE_FLAG_INHERIT, 0) };
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let _ = std::process::Command::new(exe)
        .args(args)
        .args(["--detache", &std::process::id().to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0000_0008 | 0x0000_0200) // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
        .spawn();
}

fn main() {
    let apres_maj = socle::update::is_after_update();
    let mut args = socle::update::arguments();
    if !cli::est_commande(&cli::origine(&args).1) {
        // avant toute attente : l'ancienne version ne se ferme que quand celle-ci dit qu'elle tourne
        socle::update::rollback_on_panic();
    }
    stockage::init();
    socle::crash::install(stockage::app(), env!("CARGO_PKG_VERSION"));
    let test = socle::testmode::enabled();
    // « Windows nu » : endormi jusqu'à la fin de Control, puis rouvre ce qu'il faut
    if let [a, pid, ..] = args.as_slice()
        && a == "--veilleur" {
            return pid.parse().map(nu::veilleur).unwrap_or_default();
        }
    // relancé par une commande : attendre que la commande ait quitté (elle tenait le mutex)
    let detache = args.iter().position(|a| a == "--detache");
    if let Some(i) = detache {
        if let Some(pid) = args.get(i + 1).and_then(|p| p.parse().ok()) {
            attendre_fin(pid);
        }
        args.truncate(i);
    }
    if !test {
        // plantage : écran remis à la normale avant tout
        let avant = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |i| {
            ecran::ecran::urgence();
            avant(i);
        }));
    }
    let (de, reste) = cli::origine(&args);
    let commande = cli::est_commande(&reste);
    let relais = de.is_some();
    if commande {
        console();
        if let Some((code, texte)) = cli::local(de.as_deref(), &reste, test) {
            if code == 0 { println!("{texte}") } else { eprintln!("{texte}") }
            if code == 0 && cli::est_son(de.as_deref(), &reste) && !test {
                // le Centre ouvert relit les volumes mémorisés
                let _ = socle::instance::start(stockage::app(), &["--recharger-son".into()]);
            }
            std::process::exit(code);
        }
        if (reste.first().is_some_and(|a| a == "--urgence")) && !test {
            ecran::ecran::urgence(); // même si l'instance principale est bloquée
        }
    }
    if socle::update::startup() == socle::update::Startup::RolledBack {
        return;
    }
    socle::update::cleanup_old();
    let start_hidden = args.iter().any(|a| a == "--demarrage");
    let mut instance = None;
    if test {
        socle::testmode::low_priority();
    } else {
        match socle::instance::start(stockage::app(), &args) {
            socle::instance::Start::Forwarded => {
                if commande {
                    println!("ok");
                }
                return;
            }
            // une commande ou un relais sans Centre lancé : le Centre démarre à part, l'appelant
            // rend la main tout de suite (le Lanceur et le Stream Deck attendent sa fin)
            socle::instance::Start::Primary(_) if (commande || relais) && detache.is_none() => {
                relancer_detache(&args);
                if commande {
                    println!("ok");
                }
                return;
            }
            socle::instance::Start::Primary(i) => instance = Some(i),
            socle::instance::Start::Alone => {}
        }
        tray::migrer_run();
    }
    let event_loop = EventLoop::<UserEvent>::with_user_event().build().expect("boucle d’événements");
    let proxy = event_loop.create_proxy();
    let p = proxy.clone();
    socle::copper::ecouter(move || {
        let _ = p.send_event(UserEvent::Copper);
    });
    if let Some(i) = instance {
        let p = proxy.clone();
        i.listen(move |a| {
            let _ = p.send_event(UserEvent::Args(a));
        });
    }
    if !test {
        let p = proxy.clone();
        tray::start(Box::new(move |e| {
            let _ = p.send_event(UserEvent::Tray(e));
        }));
        let p = std::sync::Mutex::new(proxy.clone());
        son::veille::start(move |s| {
            if let Ok(p) = p.lock() {
                let _ = p.send_event(UserEvent::Veille(s));
            }
        });
    }
    let ctx = egui::Context::default();
    let p2 = proxy.clone();
    ctx.set_request_repaint_callback(move |info| {
        let _ = p2.send_event(UserEvent::RepaintAt(Instant::now() + info.delay));
    });
    let mut runner = Runner { ctx, proxy, gfx: None, app: None, next_repaint: None, start_hidden, mini: false, nu: false, nu_taille: egui::Vec2::ZERO, nu_coin: None, nu_deplacee: false, nu_dessus: false, apres_maj, cachee_a: None, focus_perdu: None, frames: 0, confirmee: false, preparer: None, attente: 0, textures: None, args, #[cfg(feature = "capture")] seq: capture::Seq::charger("CENTRE_SEQUENCE"), #[cfg(feature = "capture")] echelle: std::env::var("CENTRE_ECHELLE").ok().and_then(|e| e.parse().ok()).unwrap_or(1.0) };
    let _ = event_loop.run_app(&mut runner);
}

#[cfg(test)]
mod essai;
