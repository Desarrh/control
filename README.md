# Control

**[⬇ Télécharger Control.exe / Download Control.exe](https://github.com/Desarrh/control/releases/latest/download/Control.exe)** (Windows 10/11, x64, portable)

Part of [Copper](https://github.com/Desarrh/copper), a set of small Windows apps · [Control page with screenshots](https://github.com/Desarrh/copper/blob/main/docs/centre.md)

<p align="center"><img src="docs/capture.png" width="800" alt="Control"><br><sub>Wallpaper: David Revoy, CC BY 4.0, peppercarrot.com</sub></p>

Formerly Centre. All the PC's hardware settings in one Windows app: one exe in the background, one tray icon, one large panel with tabs. Written in Rust (egui, CPU rendering), French and English (hand-written), portable, no admin rights, ~0 % CPU at rest. The LED tab talks to [OpenRGB](https://openrgb.org)'s SDK server, installed separately.

**Nothing runs by itself after install** (v0.20.1): away mode, bedtime reminders, automatic evening/night screen, AI scene, in-game overlay, LEDs following the screen, battery notice and start with Windows are all off until you turn them on.

Control replaces three earlier apps and keeps their commands working:

| Tab | What it does | Was |
|---|---|---|
| **Screen** | Dims far below what Windows allows, warm/red tint, "no blue", automatic evening/night levels | Pénombre |
| **Sound** | Per-app volume, output switching, auto switch to the headset when it is plugged in | Mixeur |
| **Mic** | Mute every mic with one shortcut, on-screen indicator, push-to-talk | new |
| **Gaming** | In-game overlay (FPS via ETW, no injection), game mode, per-game profiles | HUD |
| **Display** | Resolution and refresh rate in one click, or per game | new |
| **Power** | Power plan per game or scene, sleep timer (in N min, at a time, at the end of the video), keep-awake | new |
| **Away / AI / bedtime** | Pause media, dim LEDs and mute the mic when you leave; full-performance AI scene while you are away (no sleep, priorities, end-of-job notice); bedtime reminders that get more insistent | new |
| **LEDs** | Every RGB device OpenRGB sees (motherboard, RAM, GPU, ARGB strips, keyboards, mice) plus Windows Dynamic Lighting and its own driver for the GIGABYTE AORUS WATERFORCE X liquid cooler: one color, hardware modes, all off, per device; dim red in the evening and off at night with the screen levels | new |

**Batteries** (v0.12.0): the charge of connected Bluetooth devices (headset, mouse, keyboard, controller) on the Home tab, next to the clock, with details in the Power tab. Control only reads what Windows already knows: it never pairs, connects or wakes a device. Windows keeps the last value for months without dating it, so Control says when a value is old or of unknown age, and shows "not reported" for devices that say nothing. Xbox controllers may only give a rough level (low, medium, full). One quiet notice below 15 %, once per discharge, never while gaming or in full screen; it can be turned off.

**Screens, sound, tray** (v0.17.0): per-screen brightness with a range per screen (one shared slider), HDMI / DisplayPort input switching over DDC/CI with automatic return if the screen doesn't confirm (`Ctrl+Alt+V`, scenes, `--entree`), HDR toggle (`Ctrl+Alt+D`, scenes), audio output per app, remembered and usable in scenes (`--sortie-app`), a mini panel next to the clock (click the tray icon; mouse wheel on each slider), a dot on the tray icon (mic muted, scene, keep-awake), a short sound when the mic mutes or unmutes (can be turned off), shorter labels, and a layout that scales down on small screens.

**Your own scenes** (v0.19.0): create, rename and delete scenes, fill one with the PC's current state in one click, and give each its own global shortcut. A game profile can also switch HDR and the audio output while the game runs. Optionally, the Gaming scene starts with a game that has a profile and ends with it. The mini panel now has the mic and the scenes in one row of icons, the mouse wheel works on the two large Home sliders, and each microphone has its own level. Audio runs on its own thread: a slow sound device never freezes the panel, and nothing is redrawn while no app plays sound.

**Always back to normal** (v0.18.0): the screen's original backlight, the microphones and the audio output are remembered on disk, so nothing stays dark, muted or on the wrong output after a crash, an update or a Windows shutdown in the middle of a scene. A video, music or a call counts as presence: Control no longer pauses media or mutes the mic while you are watching or talking (media pause now only happens when you lock the session). A new resolution asks for confirmation and goes back by itself after 15 seconds. The bedtime scene ends at your wake-up time, bedtime reminders dim down to 30 % at most, and only the change made by a scene or a game is undone when it ends: what you set by hand stays.

**The app in front** (v0.16.0): `Ctrl+Alt+PgUp` / `Ctrl+Alt+PgDn` change the volume of the app you are using, `Ctrl+Alt+Home` mutes it, with nothing to set up per app. From a script: `--volume premier-plan +5`, `--muet premier-plan`.

**HDR from the command line** (v0.16.0): `--hdr basculer|activer|couper`, and `--hdr etat` answers with its exit code: 0 on, 1 off, 2 no HDR display.

**Same theme everywhere** (v0.15.0): a theme applied to all apps or imported from a file now gives Control the same look as the app it came from: background, panels, corners, accent and font. It never changes the screen, the sound or the LEDs.

**Updates in one place** (v0.14.0): the top of Settings shows the installed version, checks once a day (you can turn it off) and updates in one click; a small badge in the sidebar and an entry in the tray menu appear when a new version is out. The glass tint and blur sliders now go all the way to zero, and the Windows background can follow the desktop or stay fixed in the window.

**Windows background, colors, updates** (v0.13.0): with the Windows background, the panel shows your real wallpaper exactly where it sits on the desktop, with readable frosted glass on top. LED colors use a new picker with a screen eyedropper. Updates download in the background with a progress banner; if one fails, the banner says why and offers to try again or download manually.

**Smooth and stable** (v0.7.0): screen levels, scenes and LED colours fade (2 s by default, adjustable, emergency stays instant); nothing changes on hover, only on click; when Windows or the driver resets the screen's gamma (unlock, screen back on, wake, full-screen games), Control puts the wanted state back. Every screen and LED change is written with its cause to `%APPDATA%\Control\journal.log`.

**Your look** (v0.8.0): font, text size up to 130 %, compact or airy density, corners, a Night profile that can follow Control's screen level, and themes shared across your apps (Settings → Appearance, Ctrl+K). Control publishes its screen level (`jour` / `soir` / `nuit`) in `%LOCALAPPDATA%\Control\niveau-ecran.txt` for the other apps.

**Scenes** apply several settings at once (Gaming, Movie, Bedtime ritual, Work, AI, Bare Windows); pressing again ends the scene and puts everything back. **Per-game profiles** gather everything that changes while a game is in front: screen, volumes, resolution, power plan, HUD, LEDs.

**Bare Windows** (v0.20.0) frees memory: you see the list first, then it closes the apps you ticked, the desktop and the taskbar. **Restore** (`Ctrl+Alt+B`) brings back the desktop and the apps you marked; if Control stops in the meantime, it comes back and offers it. An app that still shows a window is never forced, and terminals and long-running work (AI agents, compilers, Blender, Godot) are left alone.

## Shortcuts (all configurable)

`Ctrl+Alt+C` open/close · `Ctrl+Alt+End` next screen level · `Ctrl+Alt+↑/↓` brighter/dimmer · `Ctrl+Alt+S` next audio output · `Ctrl+Alt+H` HUD · `Ctrl+Alt+M` mic · `Ctrl+Alt+G` game mode · `Ctrl+Alt+L` LEDs on/off · `Ctrl+Alt+I` AI mode · `Ctrl+Alt+B` restore the desktop (during Bare Windows) · `Ctrl+Alt+PgUp/PgDn` louder/quieter for the app in front, `Ctrl+Alt+Home` mutes it · `Ctrl+Alt+Pause` **panic: everything back to normal** · scroll on the tray icon: master volume · `Ctrl+K` command palette · `F1` help.

## Command line

```
Control.exe --scene <jeu|film|dodo|travail|ia|nu>
Control.exe --urgence
Control.exe --quitter
Control.exe --rituel
Control.exe --led <off|on|#RRGGBB|mode:<name>>
Control.exe --micro <basculer|couper|activer>
Control.exe --hud <basculer|afficher|masquer>
Control.exe --volume <app|general|premier-plan> <0-100|+5|-5>   --muet <app|general|premier-plan>
Control.exe --hdr <etat|basculer|activer|couper>
Control.exe --entree <hdmi1|dp1|usbc|retour> [screen]   --sortie-app <app> <output|defaut>
Control.exe --mode <2560x1440@144|retablir>
Control.exe --alimentation <name|retablir>   --veille-dans <min>   --veille-fin-video   --annuler-veille
Control.exe --anti-veille <min|non>
Control.exe --etat --json
```

`--etat --json` includes the connected devices' batteries, for example:

```json
"batteries": [
  {"nom": "Studio Headphones", "type": "casque", "pourcentage": 80, "niveau": null, "releve": 1800000000, "ancienne": false},
  {"nom": "Desk Speaker", "type": "enceinte", "pourcentage": null, "niveau": null, "releve": null, "ancienne": null}
]
```

`releve` is when Control saw that value arrive (Unix seconds, `null` if unknown); `ancienne` is true when it is unknown or more than 6 hours old.

The old executables `Penombre.exe`, `Mixeur.exe` and `Hud.exe` are kept as tiny relays at their old paths: Stream Deck buttons, the launcher and other apps keep calling them with the same arguments, and the relay passes them to Control.

License: GPL-3.0-or-later.
