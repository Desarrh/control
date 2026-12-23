//! Notifications Windows sans sondage : nouvelle session audio, changement de périphérique.
//! Un thread MTA garde les abonnements et dort sur un canal (CPU nul).

use crate::son::audio::wasapi::{com, contexte, enumerator};
use std::sync::mpsc;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::core::{PCWSTR, Ref, implement};

pub enum Signal {
    /// une app vient d'ouvrir une session audio
    NouvelleSession,
    /// sortie par défaut ou liste des périphériques (micros compris) changée
    Peripheriques,
    /// volume général (0 à 1) et sourdine, changés ailleurs que dans Control
    General(f32, bool),
}

type Puits = std::sync::Arc<dyn Fn(Signal) + Send + Sync>;

#[implement(IAudioSessionNotification)]
struct Sessions(Puits);

impl IAudioSessionNotification_Impl for Sessions_Impl {
    fn OnSessionCreated(&self, _s: Ref<IAudioSessionControl>) -> windows::core::Result<()> {
        (self.0)(Signal::NouvelleSession);
        Ok(())
    }
}

#[implement(IAudioEndpointVolumeCallback)]
struct General(Puits);

impl IAudioEndpointVolumeCallback_Impl for General_Impl {
    fn OnNotify(&self, d: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> windows::core::Result<()> {
        // SAFETY : Windows donne une structure valable le temps de l'appel
        if let Some(d) = unsafe { d.as_ref() }.filter(|d| d.guidEventContext != contexte()) {
            (self.0)(Signal::General(d.fMasterVolume, d.bMuted.as_bool()));
        }
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct Peripheriques(Puits, mpsc::Sender<()>);

impl IMMNotificationClient_Impl for Peripheriques_Impl {
    fn OnDeviceStateChanged(&self, _id: &PCWSTR, _etat: DEVICE_STATE) -> windows::core::Result<()> {
        let _ = self.1.send(());
        (self.0)(Signal::Peripheriques);
        Ok(())
    }
    fn OnDeviceAdded(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        (self.0)(Signal::Peripheriques); // jamais vu : pas toujours de changement d'état ensuite
        Ok(())
    }
    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flux: EDataFlow, role: ERole, _id: &PCWSTR) -> windows::core::Result<()> {
        if flux == eRender && role == eConsole {
            let _ = self.1.send(()); // réabonnement aux sessions
            (self.0)(Signal::Peripheriques);
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _id: &PCWSTR, _k: &PROPERTYKEY) -> windows::core::Result<()> {
        Ok(())
    }
}

pub fn start(puits: impl Fn(Signal) + Send + Sync + 'static) {
    let puits: Puits = std::sync::Arc::new(puits);
    let _ = std::thread::Builder::new().name("veille-audio".into()).spawn(move || {
        if com().is_err() {
            return;
        }
        let Ok(en) = enumerator() else { return };
        let (tx, rx) = mpsc::channel();
        let client: IMMNotificationClient = Peripheriques(puits.clone(), tx).into();
        if unsafe { en.RegisterEndpointNotificationCallback(&client) }.is_err() {
            return;
        }
        let notif: IAudioSessionNotification = Sessions(puits.clone()).into();
        let general: IAudioEndpointVolumeCallback = General(puits).into();
        loop {
            // abonnement aux sessions de toutes les sorties (une app peut jouer ailleurs que sur
            // celle par défaut)
            let mgrs: Vec<IAudioSessionManager2> = unsafe {
                en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE).map(|c| (0..c.GetCount().unwrap_or(0)).filter_map(|i| c.Item(i).ok()?.Activate(CLSCTX_ALL, None).ok()).collect()).unwrap_or_default()
            };
            for m in &mgrs {
                unsafe {
                    let _ = m.RegisterSessionNotification(&notif);
                    let _ = m.GetSessionEnumerator(); // nécessaire pour recevoir les notifications
                }
            }
            // volume général : touches du clavier, mixeur de Windows, autres applis
            let volume: Option<IAudioEndpointVolume> = unsafe { en.GetDefaultAudioEndpoint(eRender, eConsole).and_then(|d| d.Activate(CLSCTX_ALL, None)).ok() };
            if let Some(v) = &volume {
                let _ = unsafe { v.RegisterControlChangeNotify(&general) };
            }
            if rx.recv().is_err() {
                return;
            }
            // plusieurs signaux pour un même branchement : un seul réabonnement
            while rx.try_recv().is_ok() {}
            if let Some(v) = &volume {
                let _ = unsafe { v.UnregisterControlChangeNotify(&general) };
            }
            for m in &mgrs {
                unsafe {
                    let _ = m.UnregisterSessionNotification(&notif);
                }
            }
        }
    });
}
