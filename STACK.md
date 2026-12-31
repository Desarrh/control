# Centre — stack technique

Les réglages du PC en une seule appli : écran, son, micro, jeu (HUD), affichage, énergie, LED. Un seul exe en fond, une seule icône dans la zone de notification, un grand panneau à onglets. Version 0.6.1. Dépôt public : https://github.com/Desarrh/centre. Licence GPL-3.0-or-later. Présentation publique (anglais) : [README.md](README.md).

## 1. But et direction

- Remplacer **Pénombre** (luminosité, teinte), **Mixeur** (volume par appli, sortie audio) et **HUD** (overlay en jeu) par une seule appli, et y ajouter ce qui touche au matériel du PC : micro, résolution, alimentation, **éclairage RGB** (v0.2.0, par OpenRGB ; RGB Fusion de Gigabyte n'est plus lancé, voir §7).
- Demande de l'utilisateur : « regrouper en un seul bloc, une app lançable, en gros sur mon écran, et que ce soit des paramètres différents ».
- On **réutilise** le code des trois applis (copié avec leur historique de tests), on ne le réécrit pas : `src/ecran/` = Pénombre, `src/son/` = Mixeur, `src/hud/` = HUD.
- Les anciennes commandes marchent toujours : de petits **relais** `Penombre.exe`, `Mixeur.exe`, `Hud.exe` restent aux anciens chemins (Stream Deck, préfixe `n` du Lanceur, mode Dodo de Tâches).
- Principes : exe portable sans admin (DIRECTION.md §2), CPU ~0 % au repos, règle §0 pour les tests ; tout ce que le Centre change revient à la fermeture et à l'urgence, et, après un plantage, au lancement suivant (voir §5 et §8).
- Hors périmètre v1 (validé) : connexion du casque Bluetooth (les batteries, en lecture seule, sont là depuis la v0.12.0) et module Réseau (DNS, consommation par appli ; le ping ICMP du HUD existe déjà) → v2. Le **mode jeu** (scène Jeu) ne se déclenche qu'à la main (refus du déclenchement auto) ; les **fiches par jeu**, elles, s'appliquent au premier plan, comme les profils de Pénombre et Mixeur avant.

## 2. Stack

| Domaine | Choix |
|---|---|
| Langage | Rust 2024 |
| UI | egui 0.37 + winit 0.30, rendu CPU (`softbuffer` + `hdrshot-egui-backend`), comme les autres apps |
| Socle | `socle` v0.2.2, features `ui`, `settings`, `crash`, `instance`, `update`, `testmode`, `habillage` (fond d'image, verre, accent tiré de l'image) ; `i18n` (`tr!`) toujours compilé |
| Win32 | `windows-sys` 0.61 (GDI, DDC/CI `dxva2`, rampe gamma, loupe, `ChangeDisplaySettingsExW`, `powrprof`, ETW, ICMP, PDH, registre, entrée brute) |
| COM / WinRT | `windows` 0.62 : WASAPI (sessions, `IAudioEndpointVolume` sortie et micros, `IMMNotificationClient`), `IPolicyConfig` (sortie par défaut, non documentée), SMTC (`GlobalSystemMediaTransportControlsSessionManager`), éclairage dynamique (`Windows.Devices.Lights.LampArray`) |
| LED | client maison du **serveur SDK d'OpenRGB** (TCP 127.0.0.1:6742, protocole 3, ~300 lignes, sans dépendance) ; OpenRGB 1.1 + PawnIO 2.2.0 installés à part (admin), voir §7 |
| GPU (HUD) | NVML chargé dynamiquement, repli PDH |
| Langues | Français (source) et anglais écrit à la main : `lang/en.txt` + une table par module (`en-micro`, `en-affichage`, `en-energie`, `en-hud`, `en-led`) |
| Relais | `relais/{penombre,mixeur,hud}` : trois mini-crates (~290 Ko en debug) qui partagent `relais/commun.rs` et gardent le marqueur CLI de l'ancienne appli (`PenombreCli`, `MixeurCli`, `HudCli`) |

Commandes : `cargo build --release` et `cargo test` couvrent Centre et les trois relais (`default-members`) ; tests 3 fois de suite avant une release. Le dépôt utilise le tag `socle` v0.2.2 ; `.cargo/config.toml` (non versionné) le remplace par `../socle` en développement : vérifier que `../socle` est au tag avant une release.

Release : `Centre.exe` en asset direct et `centre-<version>-windows-x64.zip` (Centre + relais), chacun avec son digest SHA-256 (GitHub). Installation : `dist\Centre.exe`, relais copiés à la place de `<Dev>\penombre\dist\Penombre.exe`, `<Dev>\mixeur\dist\Mixeur.exe`, `<Dev>\hud\dist\Hud.exe` (anciens exe gardés à côté, `*.ancien-<heure>.exe`).

## 3. Architecture

| Fichier | Rôle |
|---|---|
| `src/main.rs` | Boucle winit, rendu CPU, fenêtre centrée 1600 × 1000 (réduite à l'écran s'il le faut), interface au zoom 1,25 (1280 × 800 points, comme les maquettes) cachée à la perte du focus, ligne de commande avant toute fenêtre, instance unique, relance détachée |
| `src/dessin.rs` | Habillage : verre, sections à filets, curseur plat, grand curseur vertical, bouton rond |
| `src/app.rs` | Le panneau (colonne d'onglets + contenu), palette Ctrl+K, aide F1, thème, langue, mise à jour ; liens entre modules : raccourcis, menu de l'icône, **scènes**, **fiches par jeu**, **urgence globale** |
| `src/tray.rs` | Thread de la zone de notification : icône, menu (fourni par `app`), molette sur l'icône, raccourcis globaux (liste réglable), touche « parler » (entrée brute), premier plan (`SetWinEventHook`), `WM_DISPLAYCHANGE`, fin de processus, toast GDI, clé `Run` |
| `src/cli.rs` | Commandes du Centre et des anciennes applis (`--de penombre`, `--de mixeur`, `--de hud`) |
| `src/raccourcis.rs` | Actions globales et analyse « Ctrl+Alt+S » (noms français et anglais, flèches, Fin, Pause, boutons de souris) |
| `src/scenes.rs` | Scènes (données, édition), coupure des notifications (WNF), appel à Vigie |
| `src/nu.rs`, `src/nu/` | Scène **Windows nu** : moteur (fermeture, retour, état sur disque, veilleur), `win.rs` (vrai Windows), `panneau.rs` (petite fenêtre), `essais.rs` |
| `src/jeux.rs` | Fiches par jeu : source unique, dont on déduit les profils de l'écran et du son et les listes du HUD ; résolution et alimentation par jeu |
| `src/stockage.rs` | `%APPDATA%\Centre\<module>.json` (`CENTRE_DIR` pour les essais), reprise des réglages des anciennes applis |
| `src/journal.rs` | `journal.log` : chaque changement de l'écran ou des LED avec sa cause (v0.7.0) |
| `src/avis.rs` | File de messages déposés par les modules (toast dans le panneau ou près de l'horloge) |
| `src/essai.rs` | Tests : dossier de réglages temporaire, vérification des tables de langue |
| `src/ecran/` | Pénombre : `model.rs` (règles pures), `ecran.rs` (DDC/CI, rampe, loupe, garde-fou), `panneau.rs` (onglet et décision), `cli.rs` |
| `src/son/` | Mixeur : `audio.rs` (WASAPI), `veille.rs` (notifications COM), `model.rs` (mémoire des volumes, profils), `panneau.rs` (onglet, **bascule automatique**), `cli.rs`, `icones.rs` |
| `src/micro.rs` | Micros (WASAPI, tous coupés ensemble), voyant GDI, maintenir pour parler |
| `src/affichage.rs` | Modes d'affichage (`EnumDisplaySettingsW`, `ChangeDisplaySettingsExW` sans écriture au registre), favoris |
| `src/energie.rs`, `src/energie/win.rs` | Plans d'alimentation, minuterie de mise en veille (durée, heure, fin de la vidéo par SMTC) avec alerte annulable, anti-veille |
| `src/hud/` | HUD : `overlay.rs` (fenêtre GDI sur son thread), `etw.rs`, `images.rs`, `capteurs.rs`, `ping.rs`, `jeux.rs`, `reglages.rs` ; `mod.rs` = onglet et commandes |
| `src/presence.rs`, `src/presence/win.rs` | Présence (v0.4.0) : « Je reviens » (absent : verrouillage ou inactivité), calcul d'IA sans l'utilisateur (charge GPU par processus, PDH « GPU Engine »), rituel du soir (rappels) ; décisions testées sur un faux système, Windows réel à part (SMTC, priorités, WM_CLOSE) |
| `src/batteries.rs`, `src/batteries/win.rs` | Batteries des appareils Bluetooth et des manettes (v0.12.0), lecture seule : `win.rs` lit sur le fil `batteries` (propriétés des nœuds Bluetooth par `cfgmgr32`, niveau XInput) et réunit les nœuds par conteneur ; `batteries.rs` date les valeurs, décide de l'alerte, dessine l'accueil et la section de l'onglet Énergie |
| `src/rappel.rs` | Incrustation GDI du rappel du soir (sans focus, boutons « Encore 10 min » et « Rituel du soir ») |
| `src/led/` | LED : `waterforce.rs` (pompe AORUS WATERFORCE X, HID), `mod.rs` (réglages, **état voulu** = normal, niveau de l'écran, scène, jeu, raccourci ; onglet, CLI, Ctrl+K), `sdk.rs` (protocole OpenRGB : lecture des appareils, paquets de mode et de couleurs, faux serveur des tests), `fil.rs` (thread : connexion, reconnexion lente, tâche planifiée, état d'origine de chaque appareil), `lampes.rs` (éclairage dynamique de Windows) |

Écran, son, micros, affichage et énergie sont derrière un trait avec une implémentation réelle (`Win`) et une factice (`Faux`) ; en mode test, ce sont les factices, et le HUD ne démarre pas (pas d'overlay ni d'ETW). Les LED n'ont pas de factice : en mode test, pas de connexion du tout, sauf à un faux serveur désigné par `CENTRE_OPENRGB=<port>` (les tests unitaires lancent le leur, `sdk::faux`).

**LED** : le Centre calcule un état voulu et le fil `led` l'envoie à OpenRGB, puis le renvoie après chaque reconnexion ou nouvelle liste d'appareils. Priorité (v0.7.0) : éteintes à la main (Ctrl+Alt+L, `--led off` : rien d'automatique ne les rallume, seul l'utilisateur) > jeu au premier plan (fiche) > scène > rallumées à la main (oublié au prochain niveau de l'écran) > absent > niveau de l'écran, automatique ou choisi, **sans** profil de jeu ni scène (un jeu dont la fiche remet l'écran au Jour ne rallume plus les LED) (Normal, Rouge tamisé, Éteint ; défaut : Soir tamisé, Nuit et Grotte éteints) > état normal (couleur, mode ou « laisser OpenRGB »). Avant de changer un appareil, le fil note son état (mode, couleurs) ; quand plus rien n'est voulu pour lui, il le lui rend. OpenRGB ne relit pas les couleurs de certains appareils (ici la RAM Corsair et la carte mère : « Direct, tout noir ») : pour eux, l'état d'origine est inconnu et c'est la dernière couleur choisie dans l'onglet qui revient. Couleur unique : mode Static si l'appareil l'a, sinon Direct ; éteint : mode Off, sinon noir ; un mode que l'appareil n'a pas : la couleur choisie (v0.2.2 ; avant, l'appareil restait tel quel, éteint par exemple quand le mode venait de la carte graphique). À la fermeture du Centre, les LED restent comme elles sont (v0.7.0 ; avant, l'état normal revenait : un redémarrage du Centre ou une mise à jour les rallumait la nuit). Fondus (v0.7.0) : entre deux couleurs (ou éteint), mélange direct en 16 étapes au plus ; avec un mode matériel, l'ancien baisse jusqu'au noir puis le nouveau monte (`Voulu::sombre`, couleurs multipliées, ou luminosité du mode s'il a le drapeau et ne prend pas de couleur) ; pompe et lampes de Windows suivent ; l'urgence est immédiate. Tout est renvoyé (« Relire ») à la sortie de veille et 2 min après le démarrage. Quelques tests lisent le vrai système (WASAPI, plans, modes d'affichage), sans rien changer. Hors test, si WASAPI ou COM échoue au démarrage, le module concerné passe sur un factice vide et un toast rouge le dit.

**À l'installation, rien d'automatique** : « Je reviens », rappels du soir, écran automatique, scène IA automatique, HUD, LED selon le niveau de l'écran, alerte de batterie et démarrage avec Windows sont décochés (`Default` de chaque `Reglages`, essai `rien_d_automatique_a_l_installation`). Un fichier de réglages déjà écrit garde ses choix ; une valeur `Run` déjà présente (installeur Copper) recoche « Démarrer avec Windows ».

**Scènes** : activer une scène note l'état d'avant de chaque module touché, puis applique (écran comme un profil global, sortie, micro, notifications, HUD forcé, plan d'alimentation, minuterie, Vigie `--avant-jeu`). Deuxième appui : tout revient. Une seule scène à la fois. Le profil du jeu au premier plan reste prioritaire sur la scène pour l'écran.

**Fiches par jeu** : une fiche (exe) regroupe écran, volumes, résolution, alimentation et HUD. Les profils de l'écran et du son et les listes du HUD en sont déduits à chaque changement. Résolution et alimentation : appliquées au premier passage du jeu au premier plan, rétablies à la fin de son processus (`WaitForSingleObject` sur un thread). Au premier lancement, les profils de Pénombre, Mixeur et HUD sont convertis en fiches.

## 4. Direction artistique

Habillage du socle v0.3.0 (v0.8.0 du Centre ; v0.2.2 depuis la v0.6.0), identité `identite::CENTRE` : fond Windows Spotlight par défaut (réglable : image, dossier, fond d'écran Windows, uni ; glisser une image sur la fenêtre), accent tiré de l'image (un seul accent + neutres), valeurs clés et titres d'onglet en Segoe UI Black (`display`), titres de tuile et éléments choisis en Segoe UI Bold (`bold`, chargé depuis la v0.6.0 comme dans les maquettes).

- **Maquette B (tuiles) avec la colonne de la maquette A**, choix de l'utilisateur (11/12/2026), référence stricte : des éléments séparés qui **flottent sur le fond d'image**, visible entre eux. Pas de halos ni d'ombres colorées, pas de « Bonsoir ».
- **Mêmes nombres que le code des maquettes** (`socle/examples/maquettes.rs`, `centre_bento` et `centre_cockpit`), v0.6.0 : les PNG des maquettes sont rendus au zoom 1,25 (mesuré : marge 45 px = 36 points), le Centre aussi (`dessin::ZOOM`). Colonne : marge 16, largeur 210, arrondi 20, onglets de 40 (pas de 44, arrondi 12), logo 34. Accueil : heure en Black 26 à 42 du haut, grille de 6 × 4 de 96 du haut à 30 du bas et 36 à droite, écart 14, **arrondi des tuiles 26** (`dessin::TUILE`), titres Bold 15 à (24, 26) ou icône à (30, 28) et titre à 48, valeurs Black 28, détails 13 / 12,5. Ronds des scènes 30 (icône 24, nom à +46), ronds des bascules 22 à (42, 44), lignes de sortie 40 (pas de 46, arrondi 14), rail vertical = tuile rétrécie de 26 × 46 puis descendue de 16, arrondi 22.
- **Textes courts** (v0.6.0, « pas IA, pas de sous-texte ») : pas de lignes d'aide ni de sous-titres explicatifs ; les explications sont dans les infobulles (raccourcis des bascules et des tuiles, niveau de l'écran, fin d'une scène, champs des réglages). Restent les valeurs, les états réels et les messages d'erreur.
- **Colonne d'onglets** en verre (gauche, 206 px, logo, 9 onglets avec Ctrl+1…9, onglet actif en aplat d'accent), arrondi 20 (celui de l'identité).
- **Accueil** en grille de 6 × 4 tuiles de verre séparées, de tailles selon l'usage : deux **grands curseurs verticaux** (luminosité puis rétroéclairage au-delà de 100, un clic sur la valeur passe au niveau suivant, le niveau en infobulle ; volume général), **Scènes** en boutons ronds (un deuxième clic termine), une tuile par **bascule** (micro, mode jeu, HUD, anti-veille : bouton rond, état en clair, raccourci en infobulle), **Sortie** (lignes, la sortie active en couleurs inversées), **Affichage** et **Énergie** (la valeur en grand ; minuterie de veille 30 / 60 / 90 min), **LED** (barre de teinte de la maquette, peinte en maillage sans texture : un clic ou un glissé met la teinte, saturée, partout au relâché ; blanc ; tout éteindre / rallumer ; appareils trouvés par genre), **Jeu en cours**. Le titre d'une tuile ouvre son onglet.
- **Autres onglets** : un panneau de verre ; en-tête (titre Black 26 et l'état réel en une ligne), sections en aplat séparées par des filets fins (`dessin::section`).
- **Thème** : Sombre / Clair / Comme Windows (par défaut, suivi en direct) dans Réglages → Apparence et Ctrl+K (fournis par le socle) ; le bouton soleil / lune de la colonne choisit clair ou sombre. L'ancien réglage `sombre` (≤ 0.5.0) est converti une fois.
- Contrôles : curseur plat (rail 6 px, bouton blanc), grand curseur vertical (rempli par le bas, icône dedans), bouton rond (accent quand il est actif, gris neutre sinon) ; élément choisi en couleurs inversées (blanc sur sombre, encre sur clair) ; micro coupé en rouge `#E53B3B` (sens d'état, comme le voyant GDI). Animations : survols de 150 ms seulement.
- **Heure** en haut de l'accueil : une image par minute, et seulement panneau ouvert (les demandes d'image panneau fermé sont ignorées).
- **Transparence** : le curseur « Opacité » du socle (Réglages → Apparence, Ctrl+K `apparence.verre.*`) va jusqu'à 0 % ; les tuiles, la colonne et le panneau sont du verre du socle et la suivent ; le thème clair laisse lui aussi voir l'image.
- Maquettes de départ (bento et cockpit) : `C:\Dev\maquettes\centre\` ; rendu final : `final-sombre.png`, `final-clair.png`, `final-transparent.png` (opacité 0 %), `comparaison.png` (maquette B à gauche, Centre à droite), v0.6.0, 1600 × 1000 pixels comme les maquettes. Toast GDI bleu nuit près de l'horloge ; logo : symbole en relief sur un paysage bleu (icônes D2, `C:\Dev\maquettes\icones\final-D2\centre\`) ; relais : `assets/relais-{hud,mixeur,penombre}.ico` (`final-D2\{hud,mixeur,penombre}\icon.ico`).

## 5. Conventions

- Réglages : `%APPDATA%\Centre\{centre,ecran,son,micro,hud,affichage,energie,scenes,jeux,led,presence}.json`, plus `etat.json` (écran, pour `Penombre.exe --etat`), `centre-etat.json` et `garde.json` (rétroéclairage d'origine pendant l'assombrissement).
- Reprise au premier lancement : `%APPDATA%\Penombre\settings.json` → `ecran.json`, `Mixeur` → `son.json`, `HUD` → `hud.json`, et `garde.json` de Pénombre.
- `a-retablir.json` : plan d'alimentation d'avant, notifications d'avant, résolution changée. Écrit dès que le Centre change l'un d'eux, effacé quand tout est revenu ; au lancement suivant un plantage ou un arrêt brutal, le Centre remet tout et le dit.
- Instance unique `Centre`, `crash.log`, mise à jour `Desarrh/centre` (asset `windows-x64.zip`), recherchée au plus une fois par 24 h à l'ouverture du panneau.
- Relais : cherchent `<Dev>\centre\dist\Centre.exe` à côté des anciennes applis, ou `CENTRE_EXE` (essais). Vigie : `<Dev>\vigie\dist\Vigie.exe`, appelée seulement si le fichier existe.
- Démarrage avec Windows : `HKCU\…\Run\Centre = "<exe>" --demarrage` ; les valeurs `Penombre`, `Mixeur` et `HUD` sont retirées.
- Mode test (`SOCLE_TEST=1`) : écran, audio, micros, affichage et énergie factices ; ni icône, ni raccourci, ni overlay, ni voyant ; fenêtre invisible ; réglages dans `%TEMP%\CentreTest` sans `CENTRE_DIR` (v0.5.0 : jamais `%APPDATA%\Centre`), fonds dans `%LOCALAPPDATA%\CentreTest\fonds`. `CENTRE_CAPTURE=x.png` capture puis quitte (`CENTRE_CAPTURE_FOND=1` : attend le fond d'image), `CENTRE_ONGLET=<onglet>` choisit l'onglet. Réglages d'apparence : champ `apparence` de `centre.json`. Les tests unitaires écrivent dans un dossier temporaire (jamais `%APPDATA%`).
- Langue : celle de Windows par défaut (réglage dans l'onglet Réglages ou Ctrl+K).
- OpenRGB : le Centre ne lance jamais OpenRGB s'il trouve le serveur. Si rien n'écoute sur le port : service « OpenRGB » qui démarre → essais toutes les 3 s ; service qui tourne, ou `OpenRGB.exe` déjà lancé → rien (essai dans 60 s) ; sinon il lance la tâche `Centre OpenRGB` (`schtasks /run`, au plus une fois par 10 min) puis réessaie toutes les 3 s pendant 90 s. Un serveur qui répond mal ne déclenche pas la tâche. Sans serveur, le fil dort entre deux essais (60 s) ; la liste des lampes de Windows n'est relue qu'au bouton « Relire ». Seules les demandes qui changent sont écrites ; à la fermeture, le Centre attend qu'OpenRGB les ait traitées (au plus ~1 s par appareil).

## 6. Fonctionnalités

- **Panneau** : 9 onglets (Ctrl+1…9), palette Ctrl+K, aide F1, Échap ou clic ailleurs pour fermer, thème, langue (français, anglais).
- **Icône** : clic = panneau, molette = volume général, clic droit = niveaux d'écran, scènes, sortie suivante, micro, HUD, LED allumées, urgence, quitter. Infobulle : écran, son, scène, micro.
- **Raccourcis globaux** (réglables, onglet Réglages) : Ctrl+Alt+C panneau, Ctrl+Alt+Fin / ↑ / ↓ écran, Ctrl+Alt+S sortie, Ctrl+Alt+H HUD, Ctrl+Alt+M micro, Ctrl+Alt+G mode jeu, Ctrl+Alt+L LED allumées / éteintes, Ctrl+Alt+I mode IA, Ctrl+Alt+Pause **urgence globale** (écran remis aussitôt sur le thread de l'icône, puis résolution, alimentation, micro, scène, LED dans leur état normal).
- **Écran** (Pénombre) : niveaux (seul le clic change l'écran : plus d'aperçu au survol depuis v0.7.0), curseur unique, teintes, zéro bleu, automatique (heures ou coucher du soleil), encore 15 min, pause, noir pur ; **fondu** réglable (2 s par défaut, 0 à 5 s, ~30 étapes puis plus rien ; urgence immédiate ; à la fermeture aussi) ; **vérification** de la rampe (relue par `GetDeviceGammaRamp`) toutes les 30 s, 1 et 4 s après chaque changement de premier plan, et 0, 2 et 6 s après un déverrouillage, un écran rallumé, une sortie de veille ou un changement d'affichage : remise à zéro par Windows ou le pilote = l'état voulu est renvoyé, rien d'autre (un rendu que le pilote ne garde pas tel quel n'est pas renvoyé en boucle).
- **Son** (Mixeur) : sorties, volume général, une ligne par app avec vumètre, mémoire des volumes, **bascule automatique** casque/repli au branchement.
- **Micro** : tous les micros coupés ensemble, voyant rouge dans un coin, **maintenir pour parler** (touche ou bouton de souris, entrée brute).
- **Jeu** : mode jeu (scène Jeu), HUD (réglages de l'ancien menu), fiches par jeu.
- **Affichage** : mode actuel, favoris en un clic, tous les modes ; changement pour la session (pas au registre), rétabli par « Rétablir », l'urgence, la fin du jeu ou la sortie du Centre.
- **Énergie** : plans (alias français/anglais), minuterie de veille (durée, heure, fin de la vidéo par SMTC) avec alerte annulable 60 s avant, anti-veille (durée, jusqu'à l'arrêt, tant qu'un exe tourne, écran allumé en option).
- **LED** : liste des appareils (OpenRGB et éclairage dynamique de Windows) avec leurs zones et leur mode actuel ; une couleur partout ; modes matériels proposés par au moins un appareil ; tout éteindre ; couleur, mode ou « éteint » par appareil ; **nombre de LED** des zones redimensionnables (en-têtes ARGB D_LED1 et D_LED2 de la carte mère : 0 par défaut, `ResizeZone` du SDK, renvoyé à chaque connexion) ; lien avec chaque niveau de l'écran ; « laisser OpenRGB ». CLI `--led off|on|#RRGGBB|mode:<nom>`, commandes Ctrl+K, champ « LED » des scènes et des fiches par jeu (même syntaxe).
- **Scènes** : Jeu (écran éclairé, notifications coupées, HUD, Vigie), Film (Soir, notifications coupées), **Dodo = rituel du soir** (écran Grotte, LED éteintes, applis du soir fermées par WM_CLOSE, veille à la fin de la vidéo ou dans 30 min), Travail (écran normal), **IA** (écran éteint, LED éteintes, plan le plus performant — « max » : Performances optimales s'il existe, sinon élevées —, jamais de veille, médias en pause, HUD masqué, priorités) ; modifiables. Une Dodo d'origine (v0.3 et avant) est remplacée par la nouvelle ; la scène IA est ajoutée aux réglages existants.
- **Je reviens** (onglet Énergie) : absent au verrouillage, ou après 2 min sans clavier ni souris (jamais avec une fenêtre plein écran au premier plan) : médias en pause, LED tamisées (jamais rallumées si l'écran les veut éteintes), micro coupé, écran éteint après 5 min. Retour (déverrouillage ou activité) : tout reprend ; la lecture ne repart que si le Centre l'avait mise en pause.
- **Calcul d'IA** : scène IA à la main (Ctrl+Alt+I, Ctrl+K, `--scene ia`) ou automatique quand l'utilisateur est absent et que les programmes listés (python, ollama, LM Studio, koboldcpp…) chargent le GPU au-delà du seuil (40 %). Programmes d'IA en priorité « au-dessus de la normale », applis maison listées en « basse », rétablies à la fin ; rien n'est jamais tué. Fin du calcul (trois mesures basses de suite, ~45 s) : message avec la durée, redit au retour. Au retour de l'utilisateur, la scène IA s'arrête.
- **Rituel du soir** : à l'heure du coucher (semaine : 23:30, vendredi et samedi : 00:30 ; réveils 7:30 et 9:30), rappel près de l'horloge « Il est 23:40 — 7 h 50 de sommeil avant le réveil », toutes les 10 min puis toutes les 5 min après 30 min ; l'écran baisse de 5 points à chaque rappel ; « Encore 10 min » deux fois, puis le rappel ne se ferme plus que par le rituel. Jeu ou vidéo en plein écran : le rappel passe dans le HUD (60 s). Bouton (onglet Énergie, Ctrl+K), `--rituel` (Stream Deck) : scène Dodo. Pas de rappel pendant une absence. Tâches (mode Dodo) peut appeler `Centre.exe --rituel` au lieu de `Penombre.exe --niveau nuit` : à faire côté Tâches.

v0.8.0 (personnalisation, socle v0.3.0, 12/12/2026) : Réglages → Apparence et Ctrl+K apportent police, taille du texte (85 – 130 %), densité, coins, profil Nuit, thèmes partagés (rien à coder, `hab.reglages`). Branché (MIGRATION §18) : colonne (onglets de `hab.ligne()`), lignes de sortie de l'accueil, écart de la grille, marges du panneau et des sections × `hab.densite()` ; panneaux et tuiles au rayon `hab.arrondi()` (tuiles = arrondi × 26/20, petits éléments `dessin::coin`) ; lignes de liste faites main (`dessin::haut`) jamais plus basses que le texte ; grandes valeurs des tuiles placées sous leur titre selon la taille réelle du texte (elles grandissent de √facteur), un détail qui ne tient plus passe dans l'infobulle ; champs d'heure élargis avec le texte. Espacements du Centre posés une fois **avant** `Habillage::new` (plus de réglage à chaque image, qui annulait la densité) ; polices installées avant, jamais après. Raccourcis globaux : éditeur du socle (`ui::raccourcis::editeur`, conflits contre `GLOBAUX`), anciens textes réécrits une fois (« ctrl+shift+f5 » → « Ctrl+Maj+F5 ») ; un raccourci que l'éditeur ne sait pas écrire (Win, boutons de souris) reste actif et s'affiche dans le nom ; pendant la saisie, les raccourcis globaux du Centre sont libérés (sinon Windows les garde) puis réenregistrés, Échap / Ctrl+K / Ctrl+1…9 vont à l'éditeur. **Contrat niveau d'écran** : `%LOCALAPPDATA%\Centre\niveau-ecran.txt`, `jour` / `soir` / `nuit` du niveau de fond (sans profil de jeu ni scène, comme les LED ; d'après le nom du niveau livré, sinon la teinte), écrit au démarrage puis seulement s'il change (comparé en mémoire), atomique ; en test ou avec `CENTRE_DIR` : dans le dossier des réglages de test. L'habillage du Centre lui-même le lit (et en test : thèmes et fichier dans le dossier de test). Capture de test : `CENTRE_DEFILER=<points>` fait défiler l'onglet. Captures `C:\Dev\maquettes\centre\perso-{compacte,aeree,nuit}.png`.

Mesures v0.8.0, même méthode (Énergie, 0.7.0 et 0.8.0 en alternance, machine chargée, démarrage très bruité : 250 ms à 4 s) : démarrage, médianes par série **521 / 999 / 508 / 416 / 747 → 600 / 466 / 398 ms** (deux séries de 0.8.0 à 3,1 et 2,4 s au tout premier lancement du nouvel exe, analyse antivirus probable) : pas d'écart mesurable ; CPU au repos sur 30 s **0 → 0 ms** ; RAM privée **36,0 → 36,2 Mo** ; exe **10,32 → 10,55 Mo**.

v0.7.0 (stabilité, 12/12/2026) : **journal** `journal.log` (dossier des réglages, 256 Kio puis `journal.1.log`) : une ligne par changement de l'écran ou des LED, avec l'état, la raison interne (niveau auto 21:00, choix manuel, profil <exe>, scène, pause, éteintes à la main, absent, écran : Nuit…) et la cause (raccourci, panneau, Ctrl+K, commande, menu de l'icône, premier plan : <exe>, absence, retour d'absence, session (dé)verrouillée, rappel du soir, rituel, sortie de veille, écran rallumé, affichage changé, urgence, démarrage du Centre). Causes d'instabilité trouvées et corrigées : rampe gamma remise à zéro par Windows ou le pilote sans que le Centre le voie (seul WM_DISPLAYCHANGE et les jeux à fiche étaient suivis) ; LED qui suivaient le niveau de l'écran **après** profil de jeu et scène (un jeu à fiche « Couper » ramenait le niveau au Jour et rallumait les LED, et effaçait leur extinction à la main) ; extinction à la main oubliée à chaque bascule automatique (21:00, 07:00) ; LED remises à l'état normal à chaque fermeture du Centre (mises à jour, `--quitter`) ; choix manuel de l'écran perdu si une minute tombait entre la lecture de l'heure locale et de l'heure UTC. Micro : la coupure pendant l'absence se règle aussi dans l'onglet Micro (activée par défaut). Fondus, relecture de la rampe et événements d'alimentation testés sur les factices seulement (règle §0).

v0.6.1 : zoom au clavier d'egui (Ctrl+Plus / Ctrl+Moins / Ctrl+0) désactivé, la mise en page des maquettes fait foi (test `zoom_fixe_malgre_ctrl_plus_et_ctrl_0`). Contrat Centre → Bilan → Lanceur v2 : `presence.tsv` dans le dossier des réglages (`AAAA-MM-JJ<TAB>minutes` de présence active par jour, même détection que « Je reviens » : session ouverte et clavier / souris récents ou plein écran ; mesure à chaque sondage de la présence, toutes les 5 min si rien d'autre ne le demande ; un écart plus long, veille, ne compte que 5 min ; écrit au plus toutes les 5 min et à la sortie, atomique, 400 jours) ; au démarrage, une fois par jour au plus (`bilan-photo.txt`), `<Dev>\bilan\dist\Bilan.exe --photo` en priorité basse sans fenêtre et sans attendre, seulement si l'exe contient `--photo` ; jamais en mode test. CPU au repos sur 30 s : 0 ms (onglet sans heure).

Mesures v0.6.0 (zoom 1,25, Segoe UI Bold, heure), même méthode, 0.5.1 et 0.6.0 en alternance (machine chargée) : démarrage **290 / 368 → 289 / 351 ms** (pas d'écart mesurable) ; CPU au repos sur 30 s **0 ms sur un onglet sans heure (0.5.1 : 0)**, ~16 à 31 ms sur l'Accueil = l'image de l'heure, une par minute, panneau ouvert seulement ; RAM privée **29,3 → 31,4 Mo** (Segoe UI Bold, atlas des glyphes au zoom 1,25) ; exe **10,19 → 10,21 Mo**.

Mesures v0.5.1 (tuiles, fenêtre 1600 × 1000, thème), même méthode, 0.5.0 puis 0.5.1 à la suite : démarrage **170 → 163 ms** ; CPU au repos sur 20 s **0 → 0 ms** ; RAM privée **22,8 → 29,3 Mo** (fenêtre 1,75 fois plus grande : tampons d'image et de verre) ; exe **10,13 → 10,19 Mo**.

Mesures v0.5.0 (habillage), même méthode avant / après (release, mode test invisible, réglages de test, 3 essais, médiane, machine chargée par d'autres builds) : démarrage + 8 images + capture **~140-170 ms → ~160-200 ms** ; CPU au repos sur 20 s **0 ms → 0 ms** (un essai à 16 ms des deux côtés, grain de l'horloge) ; RAM privée **20,7 → 22,9 Mo** (fond et verre en cache mémoire) ; exe **7,75 → 10,1 Mo** (décodage d'images de la feature `habillage`). Fond prêt ~250-350 ms après le lancement quand il est en cache.

Mesures (release, mode test invisible, 10/12/2026) :

| Mesure | Valeur |
|---|---|
| Exe | 8,0 Mo (v0.2.0) ; relais 245 Ko chacun |
| Démarrage + 8 images + capture PNG (la fenêtre est utilisable avant) | 464 ms |
| RAM privée / ensemble de travail (panneau ouvert) | 20,1 Mo / 35,6 Mo (v0.2.0, connecté au faux OpenRGB : 21,3 Mo privés, 11 threads) |
| Temps CPU consommé en 20 s, panneau ouvert sur l'Accueil, mode test (sans HUD) | 0 ms (v0.2.0 : aussi avec le fil des LED connecté au faux serveur OpenRGB) |
| Tests | 86, sur matériel factice et faux serveur OpenRGB (+ lectures seules : WASAPI, plans, modes d'affichage) ; `lecture_reelle` (ignoré par défaut) lit la liste du vrai OpenRGB sans rien écrire |

### Exe à livrer (v0.18.1)

Sans le nom d'utilisateur Windows, que Rust laisse sinon dans l'exe : `RUSTFLAGS="--remap-path-prefix=%USERPROFILE%\.cargo=cargo --remap-path-prefix=%USERPROFILE%=~ --remap-path-prefix=<dossier des applis>=copper"`, puis `cargo build --release --locked` sans `.cargo\config.toml`. À vérifier avant de publier : le nom ne doit plus apparaître dans l'exe.

### Windows nu (v0.20.0)

Scène `nu` : ferme une liste d'applis, puis le bureau (`PostMessage` 0x5B4 à `Shell_TrayWnd`, « Quitter l'Explorateur » ; Windows ne le relance pas, mais **le processus reste ouvert sans barre ni bureau**, parfois des heures). Un deuxième appel rétablit. Jamais de fermeture sans l'aperçu, même par `--scene nu`.

- **Retour** (`Moteur::retablir`) : tant que l'ancien Explorateur est là, en lancer un autre n'ouvre qu'un dossier. On l'arrête donc d'abord (`finir_ancien` ; numéro et date de création notés dans l'état avant la fermeture), Windows relance le bureau lui-même (8 s laissées), sinon on le lance. Un bureau lent à s'ouvrir (Explorateur de moins de 20 s, ou qui tient `ExplorerIsShellMutex`) est attendu 30 s de plus, ni arrêté ni doublé. Trois essais ; à partir du deuxième, tous les Explorateurs sans bureau sont arrêtés, dossiers compris. Puis « Réessayer », l'état restant sur le disque. Copie de fichiers en cours : rien n'est arrêté, la fenêtre le dit. Control administrateur ou enfermé dans un paquet : lancé en enfant de `sihost` (`PROC_THREAD_ATTRIBUTE_PARENT_PROCESS`), donc avec des droits ordinaires.
- **État** `nu-etat.json` : écrit et relu avant la première fermeture ; s'il ne peut pas l'être, rien n'est fermé. Effacé au retour. D'avant le démarrage de Windows : ignoré.
- **Accès** : Ctrl+Alt+B, enregistré dès l'aperçu et rendu au retour, et Ctrl+Alt+Pause : tous deux agissent sur le fil de l'icône, sans l'interface. Petite fenêtre au-dessus des autres (à la place du mini-panneau), effacée devant un plein écran seulement.
- **Arrêt imprévu** : `Control.exe --veilleur <pid>` dort jusqu'à la fin de Control, le relance (`--demarrage`), qui propose « Rétablir » ou « Rester » ; au troisième arrêt sans réponse, il rouvre le bureau lui-même. Quitter Control rétablit d'abord. Copper attend (`Occupe`).
- **Première fois** : sans réponse en 30 s, tout revient (`Reglages::confirme` dès qu'un retour a réussi).
- **Fermeture** : `WM_CLOSE`, 6 s (15 s si la fenêtre s'est fermée mais que le programme tourne : il enregistre peut-être), puis arrêt de ceux qui n'ont **plus aucune fenêtre**. Une fenêtre encore ouverte n'est jamais forcée. Copie de fichiers en cours : bureau gardé.
- **Jamais fermés** : `TRAVAIL` (et tout programme qui en a lancé un, terminal d'éditeur compris) et `GARDES`, dans `nu.rs` ; tout ce qui est sous le dossier de Windows.
- **Réglages** `nu.json` : `fermer` (`début*`, `?` = jamais de force), `garder`, `relancer`, `applis` (boutons), `raccourci`, `absent` / `present` (commandes de « Je m'en vais », sans elles pas de case). Un `nu.json` à côté de l'exe sert de départ s'il n'y en a pas encore.
- **Essais** : `Faux` pour la logique. Vrais processus factices, dans une station Windows invisible seulement (refusent de démarrer sur `WinSta0`) : `<essais>.exe programmes_factices --ignored`, et de même `ancien_bureau_reste_ouvert`, `bureau_lent`, `ancien_inconnu_et_dossiers`. Le faux bureau perd sa barre mais **reste ouvert**, comme le vrai : un faux qui se termine cachait le défaut. Un essai ne peut pas viser l'Explorateur (`Win::pour`, `Win::reel`). Vrai `Control.exe` en mode test avec un faux bureau : `CENTRE_NU_BARRE`, `CENTRE_NU_BUREAU`, `CENTRE_NU_SEULEMENT`. Images : `CENTRE_CAPTURES=<dossier>`, `images_sans_fenetre`.
- **Vrai bureau** : jamais fermé ni relancé par un essai automatique. Fermé puis rétabli une fois pour de vrai, à la main (23/12/2026).
- **Réglages d'origine** (v0.20.0) : plus aucun profil d'écran, et seulement des noms d'applis publiques dans les listes (IA, soir, HUD). Les réglages déjà enregistrés gardent les leurs.

### Scènes à soi, son sur son fil (v0.19.0)

- **Scènes** : créer, renommer, supprimer (`scenes.json` : `supprimees` garde les identifiants des scènes livrées retirées, sinon `completer` les remettrait), « Prendre l'état actuel » (`App::prendre_etat`), un raccourci global par scène (`Scene::raccourci`, enregistré à la suite des 16 actions).
- **Scène Jeu automatique** (`jeu_auto`, éteinte par défaut) : lancée par un jeu à fiche, finie avec lui ; terminée à la main, elle ne revient pas avant la partie suivante.
- **Fiches** : `hdr` et `sortie`. L'état d'avant est partagé avec la scène (`scenes::Avant`) : le dernier des deux à finir le rend.
- **Micro** : niveau par micro (`Micros::regler`). **Mini-panneau** : micro et scènes en une rangée. **Accueil** : molette sur les deux grands curseurs.
- **Son** (`src/son/fil.rs`) : un fil possède Wasapi et garde une copie de l'état ; l'interface lit la copie et n'attend jamais. Relecture au signal de Windows, vumètre seulement s'il bouge.
- **Au repos** : HUD sans minuterie quand il est masqué, ETW et ping seulement quand ils sont montrés ; `etat.json` écrit 1 s après le dernier geste (tout de suite après une commande) ; icône et infobulle refaites au plus dix fois par seconde.
- **Exe** : `lto = "fat"`, `codegen-units = 1` (10 % de moins, aussi rapide). Socle 0.8.2 : polices de Windows partagées au lieu d'être copiées. `Habillage::liberer` n'est pas appelé : le fond clignoterait à l'ouverture du panneau.

### Rien ne reste sombre, coupé ou trop fort (v0.18.0)

- **Rétroéclairage d'origine** (`src/ecran/retro.rs`) : noté dans `garde.json` avant la première baisse, par écran, gardé tant qu'il n'est pas remis ; un écran endormi ou débranché est repris quand il répond. Le bouton de luminosité de l'écran, tourné pendant que Control ne baisse rien, devient la nouvelle origine.
- **Présence** : clavier, souris, plein écran, mais aussi un média qui joue ou un micro pris par une appli (appel). « Pause des médias » n'agit donc plus qu'au verrouillage.
- **Micro** : ce que Control coupe est noté dans `micro-coupe.json` (`coupes`, `a_rouvrir`, `temporaire`) ; un micro coupé dans Windows avant lui reste coupé, un micro branché pendant une coupure est coupé, puis rouvert avec les autres. L'urgence rouvre tout.
- **Choix de l'utilisateur ou d'une scène** : résolution, alimentation, minuterie, anti-veille, HUD et volumes savent qui les a changés ; la fin d'une scène ou d'un jeu ne rend que ce qu'elle avait changé.
- **Résolution** : « Garder (15 s) » / « Revenir », sauf pour une scène ou une fiche de jeu.
- **Rappels du soir** : assombrissement à part (plancher 30 %), oublié à la fin de la soirée. Scène Dodo : finie à l'heure de réveil.
- **Arrêt de Windows** (socle 0.8.0, `socle::arret`) : même fermeture que `--quitter`, sans fondu ; ce qui n'aurait pas eu le temps revient au lancement suivant (`a-retablir.json`, maintenant avec la sortie audio et l'entrée vidéo).
- **Réglages** : fichier abîmé ou illisible dit à l'ouverture, copie gardée (`.bad`).
- **HUD** : le mode choisi est enregistré ; une scène ne le change que pour sa durée.

### Écrans, entrée vidéo, sortie par appli, mini-panneau (0.17, branche `vague3`, accord visuel attendu)

- **Écran par écran** (`EcranReg` : écart, plage min–max), par identifiant Windows de l'écran (`hdr::Info::id`). L'écart déplace l'écran sur le curseur unique, la plage borne son rétroéclairage ; `Rendu::pour` fait le calcul. L'urgence remet les écarts à zéro, pas les plages. `garde.json` est maintenant écrit et effacé par le fil `ddc`, par identifiant (l'ancien format est lu).
- **Entrée vidéo** (`src/ecran/entree.rs`) : code DDC/CI 0x60. Entrées tirées de la réponse de l'écran (1 s, demandée à la première ouverture de l'onglet Écran ou des Réglages) ; VGA et DVI cachés s'il a du HDMI, du DisplayPort ou de l'USB-C. Avant d'écrire : lire l'entrée actuelle (sinon refus) et la noter dans `entrees-avant.json`. Après : confirmation en 9 s au plus, sinon retour ; un écran qui quitte la liste de Windows a bien changé. Retour aussi par le raccourci (Ctrl+Alt+V), la fin de la scène, l'urgence et `--entree retour`. Pas à la fermeture de Control. Un écran parti du PC n'est plus joignable : son bouton seulement.
- **HDR** : case par écran, Ctrl+Alt+D, scènes ; remis après un plantage (`a-retablir.json`).
- **Sortie par appli** (`audio::wasapi::par_app`) : `IAudioPolicyConfigFactory`, non documentée (EarTrumpet, SoundSwitch). Lecture vérifiée sur Windows 11 26100 ; écriture jamais essayée pour de vrai. Choix gardé dans `son.json` (`sorties_apps`) et par Windows ; celui d'une scène passe devant et n'est pas gardé. Les sessions sont lues sur toutes les sorties. `--sortie-app <app> <sortie|defaut>`.
- **Mini-panneau** : la même fenêtre, petite et en couleur unie (`Runner::mini`), remise au grand format dès qu'elle se ferme. Clic sur l'icône ; le grand panneau par Ctrl+Alt+C, le menu ou « Ouvrir Control ».
- **Icône** : point rouge (micro coupé), bleu (scène), ambre (anti-veille), dans cet ordre (`tray::Pastille`).
- **Essais** : `CENTRE_MINI=1`, `CENTRE_SCENE=<id>`, `CENTRE_ECRANS=1`, `CENTRE_PLANCHE=<png>` (icônes), `bash test-data/cap17.sh <exe>`.

- **Son du micro** : deux notes fabriquées en mémoire (`micro::son`), au volume des sons système ; seulement quand l'état change par un geste, une commande ou une scène (pas pour l'absence, la fermeture ni « maintenir pour parler »). Réglage « Son » de l'onglet Micro. Jamais joué en test.
- **Volumes au lancement** : une appli qui joue d'elle-même sur une autre sortie que celle par défaut n'est pas touchée (`Session::ailleurs`), sauf si Control l'y a envoyée.
- **Petit écran** : le zoom baisse avec la fenêtre (`Runner::placer`) ; la mise en page reste celle de 1280 × 800 points.
- **Textes** : libellés au plus court, pas de phrase affichée en permanence ; `python test-data/textes.py` liste les plus longs.

### LED au démarrage (v0.16.1)

Luminosité réglée à la main entre deux niveaux : au démarrage, les LED suivent le niveau de l'heure (avant, elles prenaient leur couleur normale, même la nuit).

### Appli au premier plan, HDR en ligne de commande (v0.16.0)

- **Volume de l'appli au premier plan** : Ctrl+Alt+PgPréc / PgSuiv / Début, `--volume premier-plan +5`, `--muet premier-plan`. Même exe que la fenêtre, sinon une appli du même dossier (Steam) ; l'exe d'une appli du Store est celui de sa fenêtre enfant. Les trois lignes ne sont pas encore dans l'éditeur des réglages ni dans Ctrl+K (`Act::montre`, accord visuel attendu) ; d'ici là elles se changent dans `centre.json`.
- **HDR** : `src/ecran/hdr.rs`, trait `Hdr` (vrai et factice). `--hdr etat` : code 0 actif, 1 coupé, 2 aucun écran HDR ; `--etat --json` : clé `hdr`. Forme 24H2 de l'API (types 15 et 16) puis l'ancienne.
- **Essais** : `stockage::essai()` (mode test ou `cargo test`) garde tout ce qui sort de Control. `socle::voisines` trouve les vraies applis depuis `target\debug\deps` : sans cette garde, un test lançait le vrai Lookout.

### Socle v0.7.4 (v0.15.1)

- **Recherche de mise à jour** sans l'API GitHub (60 requêtes par heure et par adresse) : redirection de `releases/latest`, puis fichier `SHA256SUMS` de la version. **À chaque publication**, joindre `SHA256SUMS` (`C:\Dev\outils\sommes.ps1 Control.exe Centre.exe <zip>`) dans la même commande `gh release create`, et garder les noms de fichiers : les versions ≤ 0.15.0 passent encore par l'API et `digest`.
- **Essais** (socle v0.7.3) : rien n'est écrit dans les vrais dossiers de l'utilisateur. Vraie mise à jour : attendre une minute après la publication.

### Socle v0.7.2 (v0.15.0) : même thème partout

- **Thème reçu** (partagé ou importé) : il remplace toute l'apparence. Ce qui y échappait dans Control : arrondi des tuiles de l'accueil (26 au départ, `hab.arrondi()` dès qu'il est choisi ou reçu : `dessin::coin_tuile`), couleurs inversées (`dessin::inverse`, maintenant texte et `popup` du thème), heure de l'accueil et icône d'une bascule active (blanc fixe). L'heure a une zone de verre sur tous les fonds d'image sauf Spotlight. Restent fixes : arc-en-ciel des LED, rouge du micro coupé, et les petites fenêtres natives (HUD, voyant du micro, rappel du soir, messages près de l'horloge).
- **Panneau fermé** : `Runner::passe_cachee` (passe egui sans dessin) reprend le thème partagé dès que le socle le signale, puis prépare le fond par quelques images jamais montrées (5 s au plus). À l'ouverture, la première image se fait sous un voile de DWM (`DWMWA_CLOAK`), et attend le fond d'image 0,4 s au plus.
- **Écran, son, LED** : un thème reçu n'y touche pas, profil Nuit compris (test `theme_recu_change_l_apparence_et_rien_d_autre`).
- **Mise à jour** : `maj.reveiller_par` réveille la boucle panneau fermé ; un échec que personne n'a vu est dit une fois près de l'horloge (`maj.etat()`).
- **Essais** : `CENTRE_IMPORTER=<fichier>`, `CENTRE_FERMEE=<ms>` (panneau fermé puis rouvert, capture de la première image).

### Socle v0.7.0 (v0.14.0)

- **Mise à jour** : `ui::maj::MiseAJour` (champ `App::maj`, réglage `maj`) : bloc en haut de l'onglet Réglages (l'Apparence y est aussi), pastille en bas de la colonne, bandeau en bas de tous les onglets, « Mettre à jour (vX.Y.Z) » dans le menu de l'icône (ouvre aussi le panneau). Panneau fermé, `tick_maj` appelle `debut` : la recherche quotidienne part quand même. `confirm_started` après la première image, ou au premier tour de boucle si le démarrage est caché ; `Centre.exe` à côté est alors remis au même contenu.
- **Panneau fermé et egui** : egui n'appelle `request_repaint_callback` que pour la première demande d'image tant qu'aucune passe n'a lieu, d'où `Runner::passe_cachee`.
- **Copper** : `copper::ecouter` → même sortie que `--quitter` (écran en fondu, 5 s au plus ; les LED restent comme elles sont, voir « LED »). `Occupe` tenu tant que Control a changé le mode d'affichage (`affichage.change()`) : la résolution ne change pas en pleine partie. Les commandes courtes et les relais n'écoutent pas.
- **Déplacement** : `hab.suivre`, moteur de rendu partagé (`Rc<RefCell<…>>`). L'heure de l'accueil garde sa zone de verre avec le fond « Windows », fixe ou non ; elle suit le curseur de teinte.
- **Mesures** (mode test, fond « Windows » chargé) : 35,7 Mo de RAM privée, 0 ms de processeur en 15 s.
- **Essais** : `CENTRE_BUREAU=<image>` (faux fond d'écran), `CENTRE_MAJ=dispo|copper|encours|echec`. Vraie mise à jour : `CENTRE_ESSAI_MAJ=<dossier vide>`, `cargo test vraie_mise_a_jour -- --ignored`.

### Socle v0.6.1 (v0.13.0)

- **Fond « Windows »** : `hab.set_fenetre`, redessiné sur `Moved`. L'heure de l'accueil, seul texte posé sur le fond, a une zone de verre avec ce fond seulement ; les fonds Uni et Spotlight sont identiques au pixel près à la v0.12.0.
- **Pipette** : elle prend le focus. Le panneau, qui se ferme à la perte du focus, attend 60 ms puis demande `theme::pipette::ouverte()` : la pipette ne le ferme pas.
- **Mise à jour** : remplacée en v0.14.0. Après une mise à jour, le panneau ne s'ouvre pas par-dessus un jeu ou un plein écran.
- **Mesures** (mode test, avant → après) : fond Uni 31,7 → 31,8 Mo de RAM privée ; fond Windows 34,8 → 39,9 Mo. Au repos 0 à 16 ms de processeur en 15 s, inchangé.
- **Essais** : `CENTRE_ORIGINE=x,y` (place sur le bureau), `CENTRE_MAJ=encours|echec` (bandeau).

### Batteries (v0.12.0)

- **Source** : `DEVPKEY {104EA319-6EE2-4701-BD47-8DDBF425BBE5}, 2` (un octet, en %), posée par les pilotes de Windows sur le nœud mains libres d'un casque classique ou sur le nœud BLE. Aucun accès radio ni GATT direct : rien n'est connecté ni réveillé. `Windows.Gaming.Input` n'est pas utilisé (il ne répond qu'à la fenêtre active) ; XInput donne 4 niveaux, jamais convertis en pourcentage.
- **Valeur ancienne** : Windows garde la dernière valeur après la déconnexion, sans date. Control suit donc tous les appareils appairés, même déconnectés, et date une valeur quand il la voit changer entre deux lectures de moins de 15 min. Sinon « date inconnue ». Au-delà de 6 h : « relevé il y a… ». Une souris dont la charge ne bouge pas pendant des jours est donc dite ancienne : c'est exact, Windows n'a rien donné de plus neuf.
- **Rythme** : toutes les 5 min, puis 8 s et 75 s après une arrivée HID (`CM_Register_Notification`) ou un changement de périphérique audio. Environ 60 ms par lecture (build de développement), hors de l'interface.
- **Alerte** : sous 15 % (ou « presque vide » en XInput), une fois par décharge (réarmée à 25 %), seulement sur une valeur datée de moins de 6 h et un appareil connecté depuis 1 min. Retenue, sans être perdue, en mode jeu, jeu au premier plan, plein écran, heures calmes, session verrouillée ou absence. Toast de 6 s, sans son ni focus.
- **CLI** : `--etat --json`, clé `batteries` ; lecture directe dans le processus appelant, dates prises dans `batteries.json`.
- **Essais** : appareils inventés en mode test ; `cargo test batteries_reelles -- --ignored --nocapture` lit la vraie machine, sans rien changer.

## 7. Intégrations

| Appelant | Comment |
|---|---|
| Stream Deck | anciens boutons inchangés (relais) ; nouveaux : `Centre.exe --scene jeu`, `--micro basculer`, `--urgence`… |
| Lanceur (préfixe `n`) | `C:\Dev\penombre\dist\Penombre.exe` = relais, marqueur `PenombreCli` gardé |
| Tâches (mode Dodo) | `Penombre.exe --niveau nuit` via le relais |
| Vigie | scène Jeu : `Vigie.exe --avant-jeu` / `--apres-jeu` si Vigie est là |
| Ultimate | le HUD lit sa bibliothèque pour reconnaître les jeux |
| OpenRGB 1.1 | serveur SDK sur 127.0.0.1:6742 ; installé le 10/12/2026 depuis codeberg.org/OpenRGB (MSI `OpenRGB_1.1_Windows_64_8e16de2.msi`, aucun SHA-256 publié, calculé : `a4ce48a5…549caa`), à la place de la 0.9 (MSI). L'installeur pose aussi le **service** « OpenRGB » (LocalSystem, automatique), qui sert déjà le SDK. Tâche planifiée `\Centre OpenRGB` : à l'ouverture de session, privilèges les plus élevés, `OpenRGB.exe --server --server-host 127.0.0.1 --noautoconnect`, sans déclencheur depuis le 10/12/2026 23:02 (à la demande seulement), lançable sans élévation par l'utilisateur |
| PawnIO 2.2.0 | pilote exigé par OpenRGB 1.1 pour le SMBus (RAM, carte mère) ; installé depuis github.com/namazso/PawnIO.Setup (SHA-256 vérifié contre celui de GitHub) |
| RGB Fusion (Gigabyte) | fermé le 10/12/2026 (laissé installé, `C:\Program Files (x86)\GIGABYTE\RGBFusion\`). Aucune entrée de démarrage n'a été trouvée à retirer (ni clé Run, ni tâche, ni service, ni raccourci de démarrage ; la tâche `\GCC` de GIGABYTE Control Center était alors désactivée ; constatée **réactivée** le 12/12/2026, déclencheur « ouverture de session », sans doute par GCC lui-même quand il a été lancé pour la capture USB du 11/12 : non modifiée, voir §8). **Pour le réactiver** : quitter le Centre ou choisir « Laisser OpenRGB » dans l'onglet LED, arrêter le service OpenRGB (`services.msc`), puis lancer `RGBFusion.exe` en administrateur ; pour qu'il démarre avec Windows, activer l'option de démarrage dans RGB Fusion (ou la tâche `\GCC` dans le Planificateur de tâches). Deux logiciels RGB ensemble se disputent le SMBus |

## 8. Limites connues

- Mise à jour réelle de bout en bout, pipette réelle et suivi d'une vraie fenêtre déplacée : non vérifiés (règle §0).

- Batteries : non vérifiées avec un appareil connecté (aucun ne l'était pendant l'essai réel) ; ni l'alerte réelle ni le rafraîchissement à la connexion n'ont été vus. Les souris et casques à récepteur USB propre n'exposent rien à Windows : absents de la liste.

- **Non vérifié sur le vrai matériel** (règle §0) : rampe et DDC, sortie et volumes réels, micros coupés, voyant, touche « parler », changement de résolution, plans, mise en veille, anti-veille, coupure des notifications, overlay et ETW du HUD, raccourcis globaux.
- Coupure des notifications : état WNF non documenté de l'assistant de concentration ; sans effet garanti sur « Ne pas déranger » de Windows 11 récent (ignoré en silence).
- Après un plantage, plan, notifications et résolution sont remis **au lancement suivant** (`a-retablir.json`), pas avant. Un micro coupé par le Centre reste coupé (choix : vie privée) ; le voyant le montre au lancement suivant.
- Fin d'un jeu non détectée si `OpenProcess(SYNCHRONIZE)` est refusé (anti-triche) : sa résolution et son plan restent jusqu'à l'urgence ou la fermeture du Centre (limite reprise de Mixeur).
- Images par seconde du HUD : demandent l'admin ou le groupe « Utilisateurs du journal de performances » (le compte de l'utilisateur y est) ; sinon « — (droits ETW) ».
- Le HUD garde une minuterie de 500 ms et un ping toutes les 2 s même caché (comportement repris de HUD) ; la table ETW est bornée (processus muets oubliés).
- L'urgence remet écran, scène, résolution, alimentation et micros (s'ils ont été coupés par le Centre), pas les volumes.
- Langue par défaut = celle de Windows (ici l'anglais) ; le français se choisit dans Réglages.
- Commandes transmises à l'instance ouverte : le relais répond « ok » sans connaître le résultat (comme Pénombre avant). Les commandes du son tournent dans le processus appelant (résultat exact).
- **Présence non vérifiée sur le vrai matériel** (règle §0) : inactivité, verrouillage (WTS), pause et reprise SMTC, écran éteint, charge GPU par processus, priorités, fermeture polie des applis, incrustation du soir. Sans compteurs « GPU Engine » (pilote ancien), la scène IA automatique ne part jamais.
- Mode test : le HUD n'a pas de fenêtre, `basculer` y répond toujours « affiché ».
- **LED non vérifiées sur le vrai matériel** en écriture (règle §0) : tout a été essayé sur un faux serveur. Seul essai réel (10/12/2026, lecture seule) : OpenRGB voit 4 barrettes Corsair Vengeance RGB Pro (SMBus i801 0x58 à 0x5B), la RTX 3070 Ti Zotac (NvAPI I2C 0x49) et la carte mère Z390 AORUS MASTER (USB IT8297 : en-têtes D_LED1 et D_LED2 à 0 LED tant que leur taille n'est pas réglée dans OpenRGB, « Resize »). Aucun clavier ni souris (VID 320F, 3554, 25A7) : ni OpenRGB 1.1, ni l'éclairage dynamique de Windows (0 appareil).
- Service OpenRGB et tâche planifiée : le 10/12/2026 à 23:02 (2e invite UAC), le déclencheur « ouverture de session » de la tâche a été retiré : elle ne part plus qu'à la demande (le Centre, si le service est arrêté). Un seul OpenRGB tourne : le service.
- **Watercooling : GIGABYTE AORUS WATERFORCE X** (1re génération), sur un en-tête USB interne (HID 1044:7A4D). OpenRGB 1.1 ne le gère pas ; le Centre a son propre pilote (v0.3.0, `src/led/waterforce.rs`), **validé sur le vrai matériel le 11/12/2026** : la pompe et les ventilateurs du radiateur prennent la couleur choisie, s'éteignent et se rallument avec Ctrl+Alt+L. Protocole relevé le 11/12/2026 par capture USB (USBPcap) de GIGABYTE Control Center : rapport 0x99 de 256 octets ; un changement de couleur = le seul paquet `99 CD rr gg bb`. Le Centre n'envoie que celui-là (jamais l'écran LCD `E0`/`E1`, le mode `C9` ni l'enregistrement `B6`). Les **ventilateurs du radiateur sont branchés sur la pompe** et suivent sa couleur ; la carte mère n'a reçu aucune commande pendant la capture (D_LED1 et D_LED2 remis à 0). Pas de modes matériels : un mode choisi devient la couleur. GIGABYTE Control Center ouvert en même temps se disputerait la pompe. Wireshark et USBPcap restent installés (choix de l'utilisateur).
- **Tâche `\GCC` réactivée** (constat du 12/12/2026, non modifiée : il faut l'administrateur) : à la prochaine ouverture de session, GIGABYTE Control Center démarrera et pourra changer la carte mère et la pompe. Le Centre renvoie ses LED 2 min après son démarrage, mais GCC ouvert en même temps se disputerait la pompe. Pour la désactiver : `Disable-ScheduledTask -TaskName GCC` dans un PowerShell administrateur.
- iCUE (Corsair), SignalRGB et FireStorm (Zotac) restent installés et peuvent aussi écrire sur la RAM ou la carte graphique : s'ils tournent, les couleurs peuvent se battre.
- Éclairage dynamique de Windows : Windows ne donne la main qu'à l'appli au premier plan, ou à celle choisie dans Paramètres > Personnalisation > Éclairage dynamique.
- Après un plantage du Centre ou un arrêt de Windows, les LED restent dans leur dernier état ; elles suivent de nouveau le Centre au lancement suivant (l'état d'origine noté avant est perdu, il n'est qu'en mémoire).

## 9. Pistes (à valider)

- Calcul d'IA : limites de puissance et fréquences du GPU (NVML) volontairement pas touchées (risque) ; piste à valider.
- v2 : Bluetooth (casque en un clic), Réseau (DNS, appli qui consomme). Le « ping du serveur du jeu » demanderait l'admin (statistiques TCP) et ne voit pas l'UDP : à reformuler.
- Commandes encore à documenter côté README : `--veille-a`, `--profil`, `--pause`, `--noir`, `--report` (anciennes commandes de Pénombre et Mixeur, inchangées).
