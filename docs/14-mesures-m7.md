# Mesures de M7 : fluidité de navigation

> Plan : `docs/superpowers/plans/2026-12-16-mvp-m7-fluidite.md` (Tâche 1, banc prêt et mesure de départ). Branche `feat/m7-fluidite`, code mesuré : 5daffd3 (aucun composant de `app/src` modifié), banc de la Tâche 1 au commit 291dccb. Suite de `13-mesures-m6b.md`.
> Date : 2026-12-17 ; fenêtre de 19 h 14 à 19 h 26, navigateur de 20 h 22 à 20 h 29 (heure de Paris).
> Machine : celle de `13-mesures-m6b.md` (Intel NUC, i7-10710U, 31 Gio, Ubuntu 24.04, noyau 6.8.0-155, WebKitGTK 4.1, Chromium 160 de Playwright), **machine de bureau partagée**.

## 1. Banc et protocole

- **Fichiers du banc** : `app/tests/tauri/measure.e2e.ts` (fenêtre), `app/tests/bridge/measure.spec.ts` (navigateur), `app/tests/bridge/measure.ts` (pas, sauts, statistiques, garde de charge), `app/tests/tauri/calls.ts` (relevé des appels, nouveau). Protocole des séries (200 pas avant, 200 pas arrière à 200 ms, 100 sauts de graine `0x6d36`, contrôle des pixels après la mesure) : inchangé, voir `13-mesures-m6b.md` §1.
- **Binaires** : release avec crochets de test, comme en M6b §7 (`cargo build --release -p ma-app --features test-hooks,ma-ffmpeg/ffmpeg6 --target-dir target/measure`, idem `-p ma-bridge`), `npm run build` dans `app/`.
- **Dossiers de résultats** : `MA_MEASURE_OUT`, défaut `target/bench/m7/ui` ; chaque campagne a son sous-dossier (ici `target/bench/m7/ui/depart/`, non versionné) avec `window.json`, `browser.json`, journaux, `machine.log`, `run.sh` (lanceur, un cran au-dessus). En mode mesure seulement : les tests e2e ordinaires gardent `target/ui/tauri-e2e*`.
- **Relevé des appels** : `calls.ts` exporte `Call` (méthode, début, fin, tâche différée, **requête**), `pageInstrument` et `pageCalls`. Ces deux fonctions sont envoyées à la page par sérialisation : elles restent autonomes.
- **Écran réel** : `npm run measure:screen` (`MA_MEASURE=1 MA_MEASURE_SCREEN=real`, sans `xvfb-run`, `WAYLAND_DISPLAY` conservé). Le banc enregistre `screen` (`real` ou `xvfb`), la taille intérieure, `devicePixelRatio` et le rendu WebGL ; il échoue si `document.visibilityState` n'est pas `visible` avant une série. **Ce chemin n'a pas été exécuté** (relecture et typage seulement) ; cette campagne est sous Xvfb. Sous Xvfb, `UNMASKED_RENDERER_WEBGL` vaut « Apple GPU » : valeur masquée par WebKit, pas le rendu réel.
- **Campagne de départ** : `MA_MEASURE_GREP=uhd_big MA_MEASURE_REST_S=60 ./run.sh window` (fenêtre, repos de 60 s au lieu de 10 min), puis `./run.sh browser` (navigateur ; la spec ne se limite pas à `uhd_big` : `ts_cbr25`, `tr_flood` puis `uhd_big`). Cache de pages chaud, garde de charge (charge sur 1 min < 1,5 avant chaque série, attente par paliers de 10 s, jamais de reprise pour cause de charge). Charges au lancement et à la fin de chaque série : `launchLoad` et `endLoad` dans les JSON.
- **Limites ajoutées au banc** (aucune attente sans borne) :
  - image peinte (`requestAnimationFrame`) : 10 s, sinon la série échoue ;
  - image attendue après une action : 30 s, et un dépassement fait **échouer** la série (il était compté en silence et la série continuait, 30 s par pas) ;
  - garde de charge : 30 min, puis échec avec message (pas une reprise) ;
  - série dans la page (côté Node, `limited` de `measure.ts`, fenêtre et navigateur) : 15 min, avec sonde de la page après 2 min sans réponse (navigateur) ; fenêtre : 5 min pour l'affichage ou la fin du rapport, 2 min pour les autres `execute` ;
  - amorçage avant chaque série du navigateur (voir §2.4 ; retiré à la Tâche 4) : 30 s ;
  - lancement : `timeout` de 40 min dans `run.sh` (non versionné), surveillance d'avancement toutes les 3 min environ.

## 2. Départ (avant toute optimisation)

Durées en ms, `uhd_big` (HEVC Main 10 2160p50, décodage matériel, zoom Ajusté), touche ou saut jusqu'à l'image peinte. `badPixels` vaut 0 à chaque série, dans les deux modes (numéro incrusté lu dans les pixels après chaque pas et saut).

### 2.1 Fenêtre (Xvfb, 1920×1080, dpr 1)

| Série | n | p50 | p95 | p99 | max | octets p95 | valeur p95 | charge au lancement |
|---|---|---|---|---|---|---|---|---|
| pas avant | 200 | 532 | 979 | 1 093 | 1 277 | 867 | 933 | 1,44 (attente 40 s) |
| pas arrière (200 ms) | 200 | 535 | 960 | 1 306 | 1 461 | 906 | 948 | 1,34 |
| sauts | 100 | 923 | 1 494 | 1 743 | 1 925 | 1 266 | 1 379 | 1,41 (attente 10 s) |
| pas avant à 100 % | 200 | 577 | 829 | 956 | 1 117 | 595 | 823 | 1,28 |
| pas après un lot de vignettes | 100 | 531 | 931 | 1 086 | 1 121 | — | — | 1,33 |

- « Octets » et « valeur » : arrivée des octets de l'image affichée, et changement de `data-pres`, depuis la touche.
- Sauts, 50 premiers : p95 1 494 ms. Premier pas après un lot de vignettes : p50 526 ms (10 lots).
- À 100 %, le numéro incrusté n'est pas dans la région visible : 200 images non contrôlées (`unchecked`), comme en M6b.
- Pas avant à 100 % et pas après vignettes, `uhd_big`, ne sont mesurés que dans la fenêtre.
- Mémoire : pic du parcours 1 264 Mio, pic de l'exécution 1 456 Mio, repos après 60 s 1 162 Mio. TR 101 290 partiel : 28 changements, intervalle p50 255 ms, p95 435 ms, max 584 ms.

### 2.2 Navigateur (Chromium sans tête, pont WebSocket, 1920×1080)

| Fichier | Série | n | p50 | p95 | p99 | max | charge au lancement |
|---|---|---|---|---|---|---|---|
| `uhd_big` | pas avant | 200 | 354 | 519 | 554 | 615 | 1,27 (attente 10 s) |
| `uhd_big` | pas arrière (200 ms) | 200 | 337 | 525 | 541 | 547 | 1,31 |
| `uhd_big` | sauts | 100 | 586 | 716 | 758 | 887 | 1,23 |
| `ts_cbr25` | pas avant | 200 | 58 | 61 | 66 | 74 | 1,29 |
| `ts_cbr25` | pas arrière | 200 | 59 | 68 | 69 | 71 | 1,23 |
| `ts_cbr25` | sauts | 100 | 108 | 111 | 114 | 125 | 1,48 |

### 2.3 Appels par pas (fenêtre, `uhd_big`)

Requêtes vues par la page (`engine_call` par méthode, `bytes:frame_pixels` pour les octets `frame://`) pendant chaque série ; durées en ms.

| Méthode | pas avant : appels (par pas) | p50 | p95 | max | pas arrière : appels (par pas) | p50 | p95 | max | sauts : appels (par saut) | p50 | p95 | max |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| `bytes:frame_pixels` | 589 (2,9) | 169 | 256 | 433 | 617 (3,1) | 162 | 236 | 418 | 1 252 (12,5) | 37 | 295 | 422 |
| `request_frame` | 601 (3,0) | 43 | 207 | 434 | 600 (3,0) | 43 | 206 | 418 | 300 (3,0) | 43 | 136 | 402 |
| `frame_data` | 400 (2,0) | 49 | 238 | 435 | 402 (2,0) | 46 | 212 | 419 | 200 (2,0) | 30 | 194 | 347 |
| `frames_window` | 603 (3,0) | 42 | 48 | 57 | 606 (3,0) | 42 | 50 | 76 | 300 (3,0) | 42 | 55 | 207 |
| `nav_targets` | 201 (1,0) | 42 | 48 | 57 | 202 (1,0) | 42 | 49 | 75 | 100 (1,0) | 42 | 55 | 206 |
| `report_of_frame` | 200 (1,0) | 186 | 277 | 434 | 201 (1,0) | 186 | 241 | 419 | 100 (1,0) | 14 | 43 | 194 |
| `request_thumbnails` | 200 (1,0) | 42 | 48 | 166 | 199 (1,0) | 42 | 142 | 213 | 100 (1,0) | 39 | 175 | 402 |
| `goto_frame` | 1 | 2 | 2 | 2 | 1 | 24 | 24 | 24 | 100 (1,0) | 30 | 58 | 204 |

- Un pas avant ou arrière : **environ 14 requêtes** ((589 + 601 + 400 + 603 + 201 + 200 + 200) / 200 = 14,0 en avant ; 14,1 en arrière). Un saut : 23,5 (dont 12,5 lectures d'octets ; même règle de compte, sans `goto_frame`).
- Mêmes ordres de grandeur qu'en M6b §2.3 : 3 `request_frame`, 3 lectures d'octets, un `report_of_frame` à 186 ms au p50 sur le chemin du pas.

### 2.4 Réserves et incidents du banc

- **Séries navigateur bloquées (5 essais écartés)** : jusqu'ici attribué sans preuve à une capture d'écran manquante (`13-mesures-m6b.md` §6). Cause trouvée : la première touche envoyée sans attente après le saut de départ est **perdue** (reproduit 3 fois sur 3 : `data-pres` reste à 0, une vraie touche envoyée ensuite passe) ; la série attendait alors 30 s par pas, sans message, soit près de 100 min, et le banc avait l'air figé (page répondante, processeur au repos). Ni `requestAnimationFrame` ni les minuteurs n'étaient en cause (sonde : réponses immédiates). Un essai s'est figé à l'image 3 : une touche peut donc aussi se perdre plus tard dans la série (alors désormais signalée par un échec, pas par une attente). Pourquoi la touche est perdue (la page vient de finir ses analyses) n'est pas établi à ce moment-là (cause établie depuis : §4.2) ; le banc l'amorçait alors (touche renvoyée chaque seconde jusqu'au changement d'image : une tentative avait suffi dans les deux séries publiées), amorçage retiré à la Tâche 4. Il échoue sur toute image manquée. Les essais écartés sont dans `target/bench/m7/ui/depart/essai-bloque/`.
- **Écouteur de console** : le banc navigateur enregistre les messages de la console (`consoleMessages` : 4 avertissements « GPU stall due to ReadPixels », lecture des pixels du banc). Son ajout n'a pas changé le comportement du blocage ; il ne modifie pas les durées (messages hors des séries mesurées pour l'essentiel ; non vérifié séparément).
- **Fenêtre : une seule exécution**, sans reprise. Charge au lancement de la première série 3,99 (le garde a attendu 40 s) ; plusieurs séries ont fini au-dessus de 1,5 (jusqu'à 1,66), charge du banc lui-même et du poste, consignée.
- **Navigateur : exécution complète unique** après les essais écartés ; elle n'a pas de relevé des appels par méthode (le relevé n'existe que dans la fenêtre).
- **Écran réel** : `measure:screen` non exécuté (voir §1). `GDK_BACKEND=x11` reste forcé par `wdio.conf.ts` dans les deux modes ; la fenêtre est ramenée à 1920×1080 par le banc, même sur l'écran réel.
- **Décodage** : matériel (`uhdMode: hardware`, « Décodage : matériel ») dans les deux modes.
- **Ordre des corrections** : la campagne fenêtre (19 h 14) a précédé les limites de `pageNav` (image peinte 10 s, échec sur image manquée) ; aucune de ses séries n'a eu d'image manquée (le champ `timeouts`, toujours à 0, a été retiré ensuite), la logique de mesure est la même. La campagne navigateur les a toutes.

## 3. Effet des repères et profil du rendu (Tâche 3)

Mêmes binaires, même protocole et mêmes réglages qu'au départ (§1), le 2026-12-17. Une seule exécution par campagne, sans reprise. `badPixels` vaut 0 partout, avec les mêmes 200 images non contrôlées à 100 %.

| Campagne | Code de l'interface | Heures | Dossier (`target/bench/m7/ui/`) |
|---|---|---|---|
| Départ | 5daffd3 | 19 h 14 – 20 h 29 | `depart/` |
| Repères | 55d1ed3 (textes des repères calculés une fois, Tâche 2) | 20 h 45 – 20 h 58 | `t3-reperes/` |
| Rendu | 706f75c (corrections du §3.3) | 21 h 31 – 21 h 43 | `t3-rendu/` |

`version.txt`, dans chacun des deux nouveaux dossiers : commit et empreintes de l'interface et des binaires mesurés.

### 3.1 Pas et sauts, `uhd_big`

Durées en ms.

| Mode | Série | Départ p50 / p95 / max | Repères p50 / p95 / max | Rendu p50 / p95 / max | Cible |
|---|---|---|---|---|---|
| Fenêtre | pas avant | 532 / 979 / 1 277 | 169 / 368 / 451 | **49 / 78 / 142** | p95 < 100 : tenue |
| Fenêtre | pas arrière (200 ms) | 535 / 960 / 1 461 | 172 / 357 / 597 | **96 / 169 / 344** | p95 < 100, max < 250 : **non tenues** |
| Fenêtre | sauts | 923 / 1 494 / 1 925 | 326 / 403 / 421 | **271 / 387 / 417** | p95 < 500 : tenue |
| Fenêtre | pas avant à 100 % | 577 / 829 / 1 117 | 231 / 407 / 553 | 56 / 82 / 125 | — |
| Fenêtre | pas après un lot de vignettes | 531 / 931 / 1 121 | 163 / 383 / 478 | 53 / 107 / 146 | — |
| Navigateur | pas avant | 354 / 519 / 615 | 75 / 78 / 144 | 59 / 60 / 75 | — |
| Navigateur | pas arrière (200 ms) | 337 / 525 / 547 | 84 / 113 / 224 | 68 / 82 / 278 | — |
| Navigateur | sauts | 586 / 716 / 887 | 205 / 299 / 333 | 186 / 311 / 333 | — |

- **Diagnostic confirmé** : dans le navigateur, le pas avant passe de 519 à 78 ms au p95 avec la seule Tâche 2.
- `ts_cbr25` (navigateur) ne bouge pas : pas avant p95 60,9, 60,0 puis 59,8 ms.
- Les cibles se jugent sur l'écran réel (Tâche 7) ; ces chiffres sont sous Xvfb.

### 3.2 Profil du fil de la page

`app/tests/bridge/profile.spec.ts` (ignoré sans `MA_MEASURE=1`) : `uhd_big`, analyses finies, 50 pas avant depuis l'image 15 500, Chromium, trace `devtools.timeline` et `v8.cpu_profiler`. L'interface est construite à part : `npx vite build --minify false --sourcemap --outDir <dossier temporaire>`, dossier donné par `MA_PROFILE_STATIC`. Une seconde passe de 50 pas compte les rendus React par composant. Les parts sont rapportées au temps **occupé** du fil (hors attente).

| Poste (50 pas) | Après la Tâche 2 (`t3-profil/`) | Après corrections (`t3-rendu/`) |
|---|---|---|
| Fil occupé | 3 166 ms | 1 841 ms |
| Code natif du navigateur (mise en page, peinture…) | 2 304 ms (72,8 %) | 1 332 ms (72,4 %) |
| dont peinture (`Paint`) | 519 ms | 185 ms |
| dont mise en page (`Layout`) | 394 ms | 98 ms |
| dont recherche sous le pointeur (`HitTest`) | 207 ms | 12 ms |
| React (`react-dom`, temps propre) | 436 ms (13,8 %) | 203 ms (11,0 %) |
| Fonction de l'application la plus lourde (temps total) | `PositionBar`, 82 ms (2,6 %) | `onKey` (raccourcis), 35 ms (1,9 %) |

- **Aucune fonction de l'application ne dépasse 10 %**, ni en temps propre ni en temps total. Les 30 premières par temps propre sont dans `profile.json`.
- Le poids est dans le travail natif, que la trace n'attribue à aucun composant. Il a été attribué en masquant un composant (`display: none`) pendant le même profil :

| Composant masqué | Fil occupé, témoin | Composant masqué | Poids |
|---|---|---|---|
| Après la Tâche 2 : repères (2 001) | 2 939 ms | 2 177 ms | **26 %** |
| Après la Tâche 2 : panneau Données | 2 939 ms | 3 089 ms | aucun gain |
| Repères corrigés : repères | 2 086 et 2 235 ms | 2 155 ms | dans le bruit |
| Repères corrigés : panneau Données | 2 086 et 2 235 ms | 1 808 ms | 13 à 19 % |
| Repères corrigés : vignettes | 2 086 et 2 235 ms | 1 983 ms | 5 à 11 %, proche du bruit |
| Repères corrigés : lignes du rapport | 2 086 et 2 235 ms | 2 096 ms | dans le bruit |
| Panneau gardé monté, lignes toutes rendues : panneau Données (2 paires) | 2 224 et 2 033 ms | 1 934 et 1 907 ms | 13 et 6 % |
| Panneau gardé monté, lignes sous `memo` (706f75c) : panneau Données (2 paires) | 1 955 et 2 139 ms | 1 733 et 1 773 ms | 11 et 17 % |

Deux profils identiques diffèrent de 7 à 9 % : un écart de cet ordre n'est pas une preuve.

- **Repères** : poids établi (26 %, trois fois le bruit).
- **Panneau Données** : poids **non établi**. Selon la paire, le masquer ne gagne rien ou gagne jusqu'à 19 % ; le seuil de 10 % n'est donc pas démontré pour lui.

### 3.3 Corrections

- **Repères de la barre de position** (c227594) : leurs données ne changent pas d'un pas à l'autre, mais le déplacement du curseur les remettait tous en page et les repeignait. Ils sont maintenant dans un composant sous `memo` et une couche isolée (`contain: strict`), placés en grille : en position absolue, chacun formait une couche parcourue par `HitTest`, et il restait 13 % du fil. Barre identique au pixel près (Chromium).
- **Panneau Données** (706f75c, puis b6d0bcf) : il était démonté et remonté à chaque pas (en 50 pas : 1 200 montages de lignes, 50 passages par « Chargement »). Il reste monté et seules les lignes dont la valeur change sont rendues. **Gain de temps non établi** : la correction vaut pour la fin du clignotement, pas pour la vitesse.
- **Une seule image à la fois** (b6d0bcf) : 706f75c pouvait montrer les horodatages d'une image à côté des pistes audio d'une autre, et retirait `aria-busy` trop tôt. Les valeurs de l'image d'avant restent maintenant toutes en place, avec `aria-busy`, jusqu'à ce que celles de la nouvelle soient toutes lues ; elles changent alors ensemble. Un échec, une image absente de l'index, une autre piste ou un autre fichier les retirent.
- **Correction de la Tâche 17c** : la phrase ci-dessus était inexacte pour une vidéo qui n'est la vidéo de référence d'aucun programme (2e vidéo d'un programme). Le moteur y refuse l'alignement à chaque image (`unsupported`, `not_reference_video`). Ce refus était traité comme un échec : l'image gardée était retirée à chaque pas, et l'onglet Transport passait par « Chargement » jusqu'à la lecture de la nouvelle image. Depuis la Tâche 17c, ce refus est une réponse complète : les paquets de l'image sont montrés, le refus est dit en note sous « Autres pistes de l'image », et l'image d'avant reste en place pendant le pas comme ailleurs. Une réponse `not_ready` d'`alignment` pendant l'indexation est aussi relue quand l'index avance, sans attendre le pas suivant.
- **Conséquence** : quand les pas s'enchaînent plus vite que les lectures, le panneau saute des images (38 et 34 images montrées sur 50 dans les deux profils), sans jamais en mêler deux.
- **Profil refait après b6d0bcf** (même séance, deux exécutions chacun) : fil occupé 1 845 et 1 835 ms, contre 1 942 et 2 076 ms pour 706f75c. L'écart (5 à 12 %) est proche du bruit : pas de régression, pas de gain établi. Les campagnes du §3.1 datent d'avant b6d0bcf ; la Tâche 4 remesurera.

### 3.4 Pour les tâches suivantes

| Appels par pas avant (fenêtre) | Départ | Repères | Rendu |
|---|---|---|---|
| `request_frame` | 601 pour 200 pas | 581 | **201** |
| `bytes:frame_pixels` | 589 | 542 | 201 |
| `frame_data` | 400 | 402 | 402 |
| `frames_window` | 603 | 603 | 603 |
| `nav_targets`, p50 | 42 ms | 47 ms | 18 ms |

- **Tâche 4** : les 3 `request_frame` par pas ont disparu dans la fenêtre (1 par pas, en avant, en arrière : 202, et au saut : 100), sans que `VideoView` ait été touché. La cause n'a pas été cherchée ici. `nav_targets` reste au-dessus de 10 ms au p50.
- **Tâche 5** : `frame_data` est toujours lu deux fois par pas.
- **Pas arrière** : 2 lectures d'octets par pas (408 pour 200) et des pointes isolées (20 pas au-delà de 150 ms) : à examiner. C'est maintenant la seule série hors cible sous Xvfb.

### 3.5 Réserves

- Le profil vient de Chromium. WebKitGTK n'a pas été profilé ; l'effet dans la fenêtre est mesuré par la campagne seulement, pour les deux corrections ensemble.
- Les profils `t3-profil/` sont d'une seule exécution chacun, avec la garde de charge du banc.
- Fenêtre : des séries ont fini au-dessus de 1,5 de charge (jusqu'à 2,73 pour les repères et 2,21 pour le rendu), charge du banc comprise, consignée dans les JSON.

## 4. Demandes d'image, touche perdue et pas arrière (Tâche 4)

Le 2026-12-17, code de l'interface et du banc : 1d937ab. Campagne `t4/` (fenêtre 22 h 28 – 22 h 34, navigateur 22 h 34 – 22 h 39), mêmes binaires et même protocole qu'au §1, une seule exécution, sans reprise ; `window-calls.json` garde les appels bruts de chaque série. Essais de diagnostic dans `t4-diag/` (essais courts, une exécution chacun ; code non versionné).

### 4.1 Trois demandes d'image par pas : cause établie

- **Reproduit** avec l'interface d'après la Tâche 2 (55d1ed3) : 58 `request_frame` pour 20 pas. Elles diffèrent par la taille : 948 × 533, puis 891 × 501, puis de nouveau 948 × 533. Le relevé ne compte pas deux fois un même appel.
- **Élément qui bouge** : la rangée des panneaux (arbre, vue, Données). Sa hauteur de 100 % était calculée par WebKitGTK sur le contenu du panneau Données. Rempli, il faisait 692 px pour une rangée de 660,8 px ; réduit à « Chargement », la rangée reprenait 660,8 px. La vidéo changeait donc de taille deux fois par pas.
- **Pourquoi c'était passé à 1** : 706f75c (Tâche 3) garde le panneau rempli pendant un pas. Le défaut de mise en page restait : 31 px de la rangée passaient sous les vignettes, et un clic sur l'onglet « Transport » du panneau Données changeait encore la taille de la vidéo.
- **Quand** : vu quand ce contenu dépasse un peu la place (de 25 à 41 px dans les essais), pas quand il la dépasse de beaucoup ; avec le rapport affiché seulement (7 tailles de fenêtre, rapport affiché puis masqué). La règle exacte de WebKitGTK n'est pas établie.
- **Correction** (83a6c3d) : la rangée est étirée, sans hauteur tirée de son contenu. Appliquée seule à 55d1ed3, elle ramène les 58 demandes à 20.
- **Conséquence visible** : à 1920 × 1080, l'image « Ajustée » passe de 948 × 533 à 891 × 501 ; le bas de la rangée n'est plus caché. Les mesures d'avant portaient sur une image 13 % plus grande en surface.
- **Tests** : `the data panel content never resizes the video` (`video.e2e.ts`) échouait avant la correction à 1920 × 1080 (bas du panneau à 756 px, vignettes à 725,8 px) et dans une petite fenêtre avec le rapport (1280 × 640) ; petite fenêtre sans le rapport : garde. `twenty steps send twenty frame requests` (`ts_cbr25`) et `one step sends one frame request` (Vitest) passaient déjà : ce sont des gardes, pas la reproduction (jsdom ne met rien en page).

### 4.2 Touche perdue après « Aller à »

Trois mécanismes, observés dans Chromium sur `ts_cbr25` :

| Cas | Ce qui se passe | Nature |
|---|---|---|
| Réponse tardive de « Aller à » (banc, 3 fois sur 3) | Le saut de départ visait l'image 0, déjà affichée : le banc n'attendait rien et envoyait la flèche avant la réponse de `goto_frame`. Le pas avait lieu (image 1), puis la réponse ramenait l'image 0, 4 à 9 ms après. | **Défaut du produit, corrigé** ; le banc ne faisait que le provoquer à coup sûr |
| Clavier réel après « Aller à » | Après Entrée, le focus reste dans le champ : les flèches y déplacent le point d'insertion et ne changent pas d'image (2 flèches sur 2, 1 s et 1,5 s après, dans chacune des deux exécutions). | Produit, comportement voulu (raccourcis inactifs dans un champ) mais gênant |
| Touches rapprochées | Une flèche est ignorée tant que `nav_targets` n'a pas répondu pour l'image courante (voir ci-dessous). | Produit |

Images avancées pour 10 flèches réelles (navigateur, 6 essais par écart : 3 avant la correction, 3 après) :

| Écart entre les touches | 0 ms | 5 ms | 10 ms | 20 ms | 33 ms (répétition automatique) | 60 ms |
|---|---|---|---|---|---|---|
| Images avancées sur 10 | 1 à 2 | 3 à 4 | 3 à 4 | 6 à 7 | 6 | 10 |

Sorties et script : `t4-diag/touches/` (`avant-correction.log`, `apres-correction.log`). Ces nombres valent pour le navigateur, où `nav_targets` prend souvent 41 ms (§4.6) ; ils n'ont pas été relevés dans la fenêtre.

- **Réponse tardive corrigée : la dernière action gagne.** Une réponse de `goto_frame` ou de `report_target` est abandonnée si l'image courante a changé, ou si un autre saut a été demandé, depuis sa demande. Le même défaut existait dans les trois vues qui attendent leur cible du moteur : « Aller à », les messages de la barre des vignettes (F8, Maj+F8, repères) et les lignes du rapport. Les autres navigations sont sûres : pas, vignettes, débit, tableau TR 101 290 et « image I suivante » appliquent aussitôt une cible déjà connue.
- **Banc corrigé** : le saut vers l'image déjà affichée n'est plus joué, et chaque pas attend, hors de sa durée, que le bouton du pas soit actif (p95 de cette attente : 1 ms au plus). L'amorçage est retiré ; les séries passent sans lui.
- L'arrêt à l'image 3 du §2.4 s'expliquerait par le troisième cas ; il n'a pas été rejoué.
- **Produit corrigé le 2026-12-18 (Tâche 4b), sur décision du porteur : choix (a) du focus, choix (b) des flèches.** Aucune campagne refaite.
  - Focus après un saut réussi : il quitte le champ « Aller à » pour la vue vidéo (à défaut de vue, pour le document), les flèches font aussitôt un pas ; un second saut passe par Ctrl+G. Un refus (non numérique, au-delà de la fin, pas indexée, erreur) laisse le focus dans le champ, avec son message.
  - Frappes distinctes gardées : une flèche, Ctrl+flèche, Début ou Fin reçus avant la réponse de `nav_targets` sont retenus et joués à son arrivée, dans l'ordre, chacun depuis l'image atteinte par le précédent ; la répétition automatique reçue à ce moment-là est ignorée (une touche maintenue s'arrête au relâchement). Toute autre navigation, tout changement de session ou de mode vide les frappes retenues (dernière action gagne). Deux F8 (ou Maj+F8) distincts rapprochés avancent chacun d'un message (le second part du message visé par le premier) ; la répétition automatique de F8 pendant une navigation F8 en cours est ignorée. Les boutons cliqués restent inactifs sans cible.
  - Mineurs liés : la saisie de « Aller à » n'est effacée au rejet d'une réponse que si l'image courante ou la session a changé depuis la demande ; la sélection automatique de la première vidéo n'annule plus une navigation demandée avant la réponse `structure`.

### 4.3 Campagne `t4`, `uhd_big`

Durées en ms ; `badPixels` vaut 0 partout, 200 images non contrôlées à 100 %, comme avant.

| Mode | Série | Rendu (`t3-rendu`) p50 / p95 / max | Tâche 4 (`t4`) p50 / p95 / max | Cible |
|---|---|---|---|---|
| Fenêtre | pas avant | 49 / 78 / 142 | **48 / 66 / 143** | p95 < 100 : tenue |
| Fenêtre | pas arrière (200 ms) | 96 / 169 / 344 | **79 / 139 / 381** | p95 < 100, max < 250 : **non tenues** |
| Fenêtre | sauts | 271 / 387 / 417 | **254 / 355 / 370** | p95 < 500 : tenue |
| Fenêtre | pas avant à 100 % | 56 / 82 / 125 | 51 / 114 / 178 | — |
| Fenêtre | pas après un lot de vignettes | 53 / 107 / 146 | 50 / 87 / 121 | — |
| Navigateur | pas avant | 59 / 60 / 75 | 58 / 60 / 76 | — |
| Navigateur | pas arrière (200 ms) | 68 / 82 / 278 | 66 / 82 / 123 | — |
| Navigateur | sauts | 186 / 311 / 333 | 176 / 285 / 324 | — |

- `request_frame` : 201 pour 200 pas avant, 202 en arrière (pas et saut de départ compris), 100 pour 100 sauts, toutes à la même taille.
- Les écarts entre les deux campagnes ne sont pas attribués : une exécution chacune, image affichée plus petite, panneau Données changé entre les deux. La hausse à 100 % (82 à 114 ms au p95) n'est pas expliquée.

### 4.4 Attente des appels simples

- `nav_targets` au p50 : 42 ms au départ, 18 ms ici en pas avant (p95 24), 22 ms en pas arrière (p95 60).
- **Pas avant : le fil de la page est occupé, ce n'est pas l'IPC.** Un `setTimeout(0)` posé au même instant que l'appel attend autant : p50 18 ms, p95 24 ms. Au repos (un pas toutes les 1,5 s), l'appel entier prend 6 ms.
- **Pas arrière** : le minuteur n'attend que 8 ms au p50 et 24 au p95. Le fil de la page n'explique donc pas toute l'attente ; le partage du reste entre processus de l'application, moteur et réseau interne de WebKit n'est pas établi.
- Aucune correction dans `crates/ma-desktop` : rien ne désigne l'IPC.

### 4.5 Où passe le temps du pas arrière

**Cause principale : les vignettes.** Elles sont demandées 150 ms après le dernier pas ; avec un pas toutes les 200 ms, leur décodage et leur dessin tombent sur le pas suivant. Essais dans la fenêtre, 100 pas chacun, p50 / p95 / max :

| Pas | 100 ms | 140 ms | 200 ms | 300 ms | 200 ms, vignettes retenues |
|---|---|---|---|---|---|
| Arrière | 25 / 101 / 129 | 23 / 78 / 128 | **83 / 139 / 327** | 43 / 74 / 114 | **22 / 67 / 141** |
| Avant | 27 / 40 / 54 | 27 / 43 / 49 | **79 / 323 / 353** | 49 / 111 / 155 | **27 / 41 / 48** |

(« Vignettes retenues » : `request_thumbnails` bloqué par le banc. Témoin de la même séance, avec vignettes : 80 / 130 / 327 en arrière, 119 / 287 / 291 en avant.)

- **Le pas avant est touché aussi, et davantage** : au rythme de 200 ms, son p95 est de 287 à 323 ms. La série « pas avant » de la campagne ne le voit pas, car elle enchaîne les pas sans pause. Un utilisateur qui avance cinq fois par seconde est dans ce cas.
- **Pas entre 100 et 250 ms** (64 pas arrière sur 260, trois essais) : 124 ms en moyenne, dont 98 ms de fil de la page occupé et 26 ms d'attente (moteur ou IPC). Dans la campagne, 46 pas sur 200 dépassent 100 ms, dont 37 avec des vignettes en vol.
- **Pas au-delà de 250 ms** (4 sur 200 dans la campagne : 381, 371, 336 et 278 ms) : l'essentiel se passe entre la réponse à `request_frame` et la lecture des octets, 198 à 336 ms. C'est une **borne haute** de l'attente du moteur, pas sa mesure : la page ne traite l'arrivée de l'image que quand son fil est libre, et la campagne n'a pas de sonde du fil. Les trois pas de ce genre des essais avec sonde le montrent (ms) :

| Essai | Image | Pas entier | dont fil occupé | Ticket → octets | dont fil occupé |
|---|---|---|---|---|---|
| `tete` | 30 949 | 341 | 222 | 251 | 132 |
| `cadences` | 28 944 | 327 | 207 | 220 | 125 |
| `sans-vignettes` (témoin, avec vignettes) | 28 945 | 327 | 171 | 262 | 116 |

  En moyenne : 332 ms, dont 200 de fil occupé et 132 libres. Environ la moitié de l'intervalle ticket → octets recouvre du travail de la page ; les deux peuvent avancer en même temps, donc la part propre au moteur n'est pas établie.
- **Position de ces pas** : dans la campagne, deux tombent sur la dernière image d'un GOP (30 949 et 30 899, GOP de 50), où le GOP précédent est à décoder ; les deux autres (30 878, 30 844) sont au milieu d'un GOP, avec des vignettes en vol. Que les vignettes fassent alors perdre sa position au décodeur est probable, non vérifié dans le moteur.
- Sans vignettes, le pas arrière tient les deux cibles sous Xvfb (p95 67 ms, max 141 ms sur 100 pas, soit deux changements de GOP).
- **Non corrigé ici** : le moment et la priorité des vignettes ne relèvent pas de cette tâche. Pistes : ne pas les dessiner pendant un pas, ne pas laisser leur décodage déplacer celui de la vue.

### 4.6 Réserves

- Le dessin WebGL sous Xvfb n'est pas celui de l'écran réel : la part de la page peut y être plus faible. L'intervalle ticket → octets peut donc changer lui aussi, puisqu'il recouvre du travail de la page.
- « Fil occupé » : trous de plus de 8 ms dans une suite de `setTimeout(0)` ; cette sonde tourne pendant les essais de diagnostic, pas pendant la campagne.
- Navigateur : `nav_targets` y répond en 40,7 à 42,7 ms dans 186 cas sur 244, et en moins de 19 ms dans les 58 autres, rien entre les deux (`t4-diag/touches/`, les deux exécutions). Cela ressemble à l'attente d'acquittement de TCP (algorithme de Nagle, `TCP_NODELAY` absent de `ma-bridge`). Hypothèse non vérifiée, hors de cette tâche.

## 5. `frame_data` lu une fois par image (Tâche 5)

Le 2026-12-17, campagne `t5/` (fenêtre 23 h 14 – 23 h 20, navigateur 23 h 20 – 23 h 25), code de l'interface et du banc 45bae40 (`t5/version.txt`) ; mêmes binaires que `t4` (empreintes identiques), même protocole, `MA_MEASURE_GREP=uhd_big`, `MA_MEASURE_REST_S=60`, une seule exécution, sans reprise. `badPixels` vaut 0 partout, 200 images non contrôlées à 100 %, comme avant.

### 5.1 Correction

- `EngineClient.queryShared` : les lecteurs d'une même requête (méthode et requête JSON, session comprise) partagent un appel, en vol ou parmi les 2 dernières valeurs reçues. Option `shared: true` de `useEngineQuery`, posée pour `frame_data` dans la vue Vidéo et dans le panneau Données ; elle exclut `refreshOn` et `version` (vérifié à la compilation), une relecture rendant sinon la valeur gardée.
- Réservé aux réponses définitives : `frame_data` ne répond que pour une image publiée et validée (`NotCommitted` sinon, un échec, jamais gardé) ; une image publiée ne change plus (`crates/ma-open/src/syntax.rs`, en-tête du module).
- Rien de gardé ni de rejoint : d'une session close, en échec ou remplacée (événement `session` ou relecture `resync`), après une perte de connexion (un moteur relancé recommence ses numéros de session), après `dispose`. Un échec n'est pas gardé.
- Chaque lecteur a son signal : la lecture n'est annulée (`cancel_job`) que si tous l'abandonnent, et elle est alors oubliée aussitôt (un lecteur qui arrive ensuite en lance une). Un signal déjà levé est rejeté sans appel.
- Le moteur annule une lecture différée de `frame_data` quand une autre image est demandée (créneau par méthode, `sched.rs`), ou retire son résultat. Le lecteur qui l'a lancée reçoit l'échec, comme avant ; ceux qui l'ont rejointe relancent la leur (au plus une chacun : pas de boucle).

### 5.2 Appels (fenêtre, `uhd_big`)

| Série | `frame_data` `t4` | `frame_data` `t5` | durée de l'appel `t5`, p50 / p95 / max (ms) |
|---|---|---|---|
| pas avant (200) | 402 | **201** | 33 / 44 / 56 |
| pas arrière (200 ms) | 403 | **202** | 35 / 84 / 158 |
| sauts (100) | 199 | **100** | 41 / 58 / 66 |
| pas avant à 200 ms (nouvelle) | — | 202 | 45 / 80 / 96 |

Une lecture par image (le saut ou le pas de départ compris). Les autres méthodes ne changent pas (`window-calls.json`).

### 5.3 Pas et sauts, `uhd_big`

Durées en ms, p50 / p95 / max.

| Mode | Série | Tâche 4 (`t4`) | Tâche 5 (`t5`) | Cible |
|---|---|---|---|---|
| Fenêtre | pas avant | 48 / 66 / 143 | **48 / 67 / 139** | p95 < 100 : tenue |
| Fenêtre | pas avant à 200 ms (nouvelle) | — | **82 / 323 / 354** | p95 < 100 : **non tenue** |
| Fenêtre | pas arrière (200 ms) | 79 / 139 / 381 | **83 / 138 / 373** | p95 < 100, max < 250 : **non tenues** |
| Fenêtre | sauts | 254 / 355 / 370 | **257 / 372 / 447** | p95 < 500 : tenue |
| Fenêtre | pas avant à 100 % | 51 / 114 / 178 | 50 / 76 / 121 | — |
| Fenêtre | pas après un lot de vignettes | 50 / 87 / 121 | 48 / 95 / 143 | — |
| Navigateur | pas avant | 58 / 60 / 76 | 58 / 70 / 75 | — |
| Navigateur | pas avant à 200 ms (nouvelle) | — | 62 / 257 / 285 | — |
| Navigateur | pas arrière (200 ms) | 66 / 82 / 123 | 61 / 75 / 125 | — |
| Navigateur | sauts | 176 / 285 / 324 | 175 / 288 / 318 | — |

- **Aucun gain de durée établi** : une lecture de `frame_data` sur deux disparaît, mais elle n'était pas sur le chemin de l'image (la vue dessine sans attendre ses données). Les écarts entre `t4` et `t5` sont dans ce qu'une exécution unique permet de voir.
- **Pas avant cadencé** (série ajoutée au banc, `pacedNextPlan` de `measure.ts` : 200 pas, un toutes les 200 ms, depuis l'image 7 750, après les autres séries) : il retrouve dans la campagne ce que le §4.5 avait vu en essai (p95 287 à 323 ms). Fenêtre : 62 pas sur 200 au-delà de 100 ms, 30 au-delà de 250 ms ; 200 `request_thumbnails` pendant la série, contre aucun pour le pas avant sans pause ; 409 lectures d'octets pour 202 images. C'est le point de départ de la tâche des vignettes.
- Charges au lancement des séries : 1,08 à 1,45 ; à la fin, jusqu'à 1,92 (fenêtre) et 2,59 (navigateur, pas arrière), consignées dans les JSON.

## 6. Vignettes et pas (Tâche 5b)

Le 2026-12-18, campagne `t5b/` (fenêtre 00 h 26 – 00 h 32, navigateur 00 h 33 – 00 h 41), code cadaa6a (`t5b/version.txt`), binaires reconstruits (moteur changé), même protocole qu'au §5 (`MA_MEASURE_GREP=uhd_big`, `MA_MEASURE_REST_S=60`), une seule exécution, sans reprise. `badPixels` vaut 0 partout, 200 images non contrôlées à 100 %, comme avant. Étape intermédiaire `t5b-moteur/` (2026-12-17, 23 h 51 – 23 h 57, fenêtre seulement) : moteur corrigé, interface de `t5`. Essais du moteur seul et analyses : `t5b-diag/` (`moteur/`, `analyses/`).

### 6.1 Cause

**Dans le moteur, d'abord.** Une vignette est une demande « proche » du service d'images (`ma-decode`, `service.rs`). Elle passait avant le préchargement de la vue et l'interrompait. Or la vignette qui entre dans la fenêtre à chaque pas (l'image courante + 5 en avant, − 5 en arrière) est déjà passée par la session du décodeur, à la taille de la vue : elle est décodée de nouveau, depuis le RAP de son GOP, ce qui défait la session. Le préchargement repart alors de là où la vignette s'est arrêtée. En fin de GOP, cela coûte plus que les 200 ms entre deux pas : l'avance du préchargement fond, et le pas sort du cache.

Moteur seul (`t5b-diag/moteur/`, exemple temporaire non versionné, `diag_paced.rs` conservé là) : `uhd_big`, vue 891 × 501, 200 pas à 200 ms, vignettes 100 × 56 demandées 150 ms après le début de chaque pas, comme l'interface ; durée de `request_frame` à l'issue de l'image (ms) et pas non servis par le cache :

| Essai (moteur seul) | p50 / p95 / max | Pas décodés |
|---|---|---|
| Pas avant, sans vignettes | 0 / 0 / 1 | 0 |
| Pas avant, avec vignettes | 7 / **274** / 314 | **68** |
| Pas arrière, sans vignettes | 0 / 5 / 53 | 7 |
| Pas arrière, avec vignettes | 4 / 10 / 295 | 3 |
| Pas avant, avec vignettes, après correction | 4 / 9 / 17 | 0 |
| Pas arrière, avec vignettes, après correction | 3 / 9 / 34 | 2 |

Dans la fenêtre (`t5`, pas avant cadencé), le même motif : des images 7 786 à 7 799 (fin du GOP 7 750 – 7 799), l'attente entre la réponse de `request_frame` et la lecture des octets croît de 180 à 310 ms, puis retombe à 3 ms à l'image 7 800 (`t5b-diag/analyses/t5-next-200ms-par-pas.txt`) ; 35 pas sur 200 attendent ainsi plus de 100 ms.

**Dans la page, ensuite.**

- À chaque nouvel ensemble de vignettes (un par pas), les 10 vignettes restées dans la fenêtre repassaient par « en cours » (canevas masqué) pendant la demande, puis étaient redessinées à la réponse : 21 dessins au lieu de 11 dans le test de composant.
- L'issue d'une vignette arrivait souvent pendant le pas suivant : ses octets étaient lus et elle était dessinée pendant le pas. Avec le moteur corrigé (`t5b-moteur`, pas avant cadencé), les 34 pas où des octets de vignette sont lus de 60 ms avant le pas à sa fin font p50 / p95 / max 70 / 147 / 160 ms, les 166 autres 63 / 93 / 121.

**Partage** (fenêtre, ms, p50 / p95 / max ; pas au-delà de 100 et de 250 ms) :

| Série | `t5` | Moteur corrigé (`t5b-moteur`) | Moteur et page (`t5b`) |
|---|---|---|---|
| Pas avant à 200 ms | 82 / 323 / 354 ; 62 et 30 | 63 / 93 / 160 ; 8 et 0 | **58 / 68 / 112 ; 1 et 0** |
| Pas arrière (200 ms) | 83 / 138 / 373 ; 41 et 2 | 66 / 94 / 121 ; 7 et 0 | **60 / 75 / 105 ; 1 et 0** |

Le moteur porte l'essentiel du pas avant cadencé (p95 de 323 à 93 ms) et la plus grande part du pas arrière ; la page fait le reste (p95 de 93 à 68 ms et de 94 à 75 ms). Une exécution par campagne : l'écart entre `t5b-moteur` et `t5b` est du même ordre que le bruit d'une exécution unique.

### 6.2 Corrections

- **Moteur** (a2f4e28, `ma-decode`, `service.rs`) : le préchargement dans le sens de la navigation passe avant les demandes proches et n'est interrompu que par une demande explicite ; celui de l'autre sens leur cède toujours. Contrat du moteur inchangé (`contract/`, `crates/ma-engine/src/api` non touchés).
- **Interface** (6e610fc, `useThumbnailRequests`, `FrameFeed.fetch`) :
  - pendant la demande d'un nouvel ensemble, les tickets de l'ensemble précédent de la même piste restent affichés : une vignette gardée d'un ensemble à l'autre n'est ni effacée ni redessinée ;
  - les octets d'une vignette ne sont lus qu'au repos de la navigation (150 ms sans pas, saut ni cran, la règle de NAV.THUMB.04) : l'issue arrivée pendant un pas attend.
- **Banc** (cadaa6a) : `thumbsAfter` mesure, après la dernière action d'une série, le délai jusqu'à ce que les vignettes de la position finale soient toutes dessinées (`thumbsAfterMs`), borné par `timeoutMs` (30 s) ; un dépassement fait échouer la série.
- Ni temporisation ajoutée sur le chemin de l'image de la vue, ni demande de la vue retardée ; les 150 ms de NAV.THUMB.04 sont inchangées.

### 6.3 Pas et sauts, `uhd_big`

Durées en ms, p50 / p95 / max.

| Mode | Série | Tâche 5 (`t5`) | Tâche 5b (`t5b`) | Cible |
|---|---|---|---|---|
| Fenêtre | pas avant | 48 / 67 / 139 | **45 / 59 / 122** | p95 < 100 : tenue |
| Fenêtre | pas avant à 200 ms | 82 / 323 / 354 | **58 / 68 / 112** | p95 < 100 : **tenue** |
| Fenêtre | pas arrière (200 ms) | 83 / 138 / 373 | **60 / 75 / 105** | p95 < 100, max < 250 : **tenues** |
| Fenêtre | sauts | 257 / 372 / 447 | **241 / 348 / 356** | p95 < 500 : tenue |
| Fenêtre | pas avant à 100 % | 50 / 76 / 121 | 47 / 74 / 95 | — |
| Fenêtre | pas après un lot de vignettes | 48 / 95 / 143 | 45 / 102 / 116 | — |
| Navigateur | pas avant | 58 / 70 / 75 | 58 / 60 / 76 | — |
| Navigateur | pas avant à 200 ms | 62 / 257 / 285 | **29 / 68 / 81** | — |
| Navigateur | pas arrière (200 ms) | 61 / 75 / 125 | 59 / 71 / 74 | — |
| Navigateur | sauts | 175 / 288 / 318 | 172 / 280 / 310 | — |

- Appels (fenêtre) : `request_frame` inchangé (202 pour 200 pas cadencés, 100 pour 100 sauts) ; `request_thumbnails` 201 pour le pas avant cadencé, comme avant (200).
- Charges au lancement des séries : 0,89 à 1,46 ; à la fin, jusqu'à 2,02 (fenêtre, pas à 100 %) et 2,97 (navigateur, pas avant), consignées dans les JSON.

### 6.4 Délai des vignettes

**Position finale** (`thumbsAfterMs`, du début de la dernière action aux vignettes toutes dessinées, une mesure par série, aucune en échec) :

| Série | Fenêtre | Navigateur |
|---|---|---|
| pas avant | 483 | 463 |
| pas arrière (200 ms) | 348 | 209 |
| sauts (dernier saut) | 488 | 397 |
| pas avant à 200 ms | 432 | 384 |

Toutes sous 1 s, avec les réglages par défaut (`video.jump_gops` = 1). Le préchargement de la vue dans le sens de la navigation (8 × `jump_gops` images, `crates/ma-decode/src/service.rs`) passe avant les vignettes : un `jump_gops` élevé allonge donc ce délai, que la garde « vignettes ≤ 1 s après le dernier pas » ne couvre qu'au défaut. Lot de vignettes lointaines (molette, `thumbsReadyMs`, 10 lots) : p50 / p95 392 / 556 ms, contre 385 / 556 en `t5`. Moteur seul : vignettes de la position finale prêtes 341 ms (avant) et 370 ms (arrière) après le dernier pas, contre 372 et 241 ms avant correction.

**Pendant une navigation continue** (fenêtre, estimation depuis `window-calls.json` : chaque ensemble ajoute une image, dont le ticket suit celui de la vue ; `t5b-diag/analyses/vignettes-et-pas.txt`) : délai entre l'entrée d'une image dans la fenêtre et la lecture de ses octets, et images jamais lues tant qu'elles y restaient (11 pas, 2,2 s) :

| Série | `t5` : p50 / p95, jamais lues | Moteur corrigé (`t5b-moteur`) | `t5b` : p50 / p95, jamais lues |
|---|---|---|---|
| Pas avant à 200 ms | 339 / 895 ms, 6 | 781 / 2 123 ms, 86 sur 211 | **790 / 2 168 ms, 75 sur 211** |
| Pas arrière (200 ms) | 409 / 990 ms, 5 | 317 / 768 ms, 1 | 356 / 805 ms, 1 |

Le recul vient du moteur : il est déjà entier dans `t5b-moteur`, où l'interface est encore celle de `t5`.

**En avant à 5 pas par seconde, les vignettes de fin de GOP ne sont plus dessinées pendant la navigation** : le décodeur n'a pas le temps de faire et le préchargement de la vue et la vignette entrante (décodée depuis son RAP, jusqu'à 50 images de `uhd_big`). Elles le sont dès l'arrêt (ligne « pas avant à 200 ms » du tableau précédent). En arrière, rien de tel.

### 6.5 Choix d'ergonomie (tranché le 2026-12-18)

| Option | Pas avant à 200 ms (fenêtre) | Vignettes pendant le défilement | Coût |
|---|---|---|---|
| (a) Telle que livrée ici | p95 68 ms | en avant, fin de GOP non dessinée (75 sur 211) ; dès l'arrêt, toutes en moins de 0,5 s | — |
| (b) Vignettes avant le préchargement (comportement de `t5`), corrections de la page gardées | p95 de l'ordre de 300 ms attendu (moteur seul : 274) | toutes, p50 0,34 s | cible du pas non tenue |
| (c) Vignette tirée de l'image de la vue déjà en cache (réduction dans le moteur) | inchangé (a) | toutes, sans décodage | image réduite deux fois (pas au pixel près de l'actuelle) ; seulement au zoom Ajusté ; code nouveau |
| (d) Second décodeur réservé aux vignettes | inchangé (a) attendu | toutes | exclu par la spec de M5 §3.3 ; mémoire et GPU partagés |

**Choix du 2026-12-18** : l'option (a) est gardée, c'est-à-dire que les vignettes de fin de GOP ne sont pas dessinées pendant un défilement avant rapide (5 pas par seconde) et le sont dès l'arrêt. Décision du coordinateur, faute de réponse du porteur ; **réversible** (les options (b) à (d) restent ouvertes, au prix indiqué ci-dessus).

### 6.6 Tâche 6 (lectures annexes après l'image) : sans objet

Le plan ne la fait que si un seuil n'est pas tenu avec 20 % de marge sous Xvfb. En `t5b` (fenêtre), la marge est d'au moins 25 % partout : pas avant p95 59 ms (41 % sous 100), pas avant à 200 ms p95 68 ms (32 %), pas arrière p95 75 ms (25 %) et max 105 ms (58 % sous 250), sauts p95 348 ms (30 % sous 500). Navigateur : p95 60, 68, 71 et 280 ms (40, 32, 29 et 44 %), max du pas arrière 74 ms. La Tâche 6 n'est donc pas faite ; on passe à la Tâche 7.

### 6.7 Réserves

- Une seule exécution par mode ; la marge du pas avant cadencé (68 contre 100 ms au p95) est plus large que l'écart entre deux exécutions vu jusqu'ici.
- « Pas après un lot de vignettes » : p95 102 ms contre 95 en `t5` (10 lots, 100 pas) ; écart de l'ordre du bruit, sans cible.
- Sous Xvfb, le dessin WebGL n'est pas celui de l'écran réel ; la part de la page peut y différer (§4.6).
- Le délai pendant la navigation continue est une estimation (rapprochement des tickets) ; le navigateur n'a pas de relevé d'appels.

## 7. Tâche 4b et verdict

Campagne `t4b` : code mesuré b1a2821 (Tâche 4b : traitement des touches changé, focus rendu à la vue après « Aller à », frappes de navigation gardées, pas vers l'image courante sans effet). Le code Rust n'a pas changé depuis `t5b` (dernier commit sous `crates/` : 25caf4c, commentaires) ; l'interface (`app/dist`) change. Fenêtre sous Xvfb (1920×1080, dpr 1), `MA_MEASURE_GREP=uhd_big`, repos final de 10 min (valeur par défaut), le 2026-12-18 de 09 h 06 à 09 h 18 (heure de Paris). Résultats : `target/bench/m7/ui/t4b/` (non versionné) ; `version.txt` : commit, SHA-256 de `app/dist/assets/index-*.js`, de `ma-bridge` et de `media-analyzer`.

### 7.1 Pas et sauts, `uhd_big` (fenêtre)

Durées en ms, p50 / p95 / max. `badPixels` 0 partout (`unchecked` 200 au zoom 100 %, comme en `t5b`). `uhdMode` : `hardware`. Sauts : 100, graine `0x6d36`.

| Série | `t5b` | `t4b` | Écart du p95 | Cible |
|---|---|---|---|---|
| pas avant | 45 / 59 / 122 | 45 / 62 / 109 | +5 % | p95 < 100 : tenue |
| pas avant à 200 ms | 58 / 68 / 112 | 54 / 71 / 133 | +4 % | p95 < 100 : tenue |
| pas arrière (200 ms) | 60 / 75 / 105 | 61 / 80 / 216 | +7 % | p95 < 100, max < 250 : tenues |
| sauts | 241 / 348 / 356 | 240 / 340 / 416 | -2 % | p95 < 500 : tenue |
| pas avant à 100 % | 47 / 74 / 95 | 48 / 68 / 118 | -8 % | p95 < 100 : tenue |
| pas après un lot de vignettes | 45 / 102 / 116 | 47 / 82 / 111 | -20 % | — |

Aucun p95 ne dérive de plus de 20 % vers le haut. Les maxima sont plus larges sur trois séries (pas arrière 216 contre 105, sauts 416 contre 356, pas avant à 200 ms 133 contre 112) : le p99 du pas arrière reste à 109 ms, c'est donc une valeur isolée ; le maximum du pas arrière (216) reste sous le seuil de 250 ms, mais avec 14 % de marge seulement, et une seule exécution ne dit pas si ce pic revient (voir §7.4).

Délai des vignettes à la position finale (`thumbsAfterMs`, aucune en échec) : pas avant 497 ms (483), pas arrière 422 (348), sauts 466 (488), pas avant à 200 ms 410 (432) ; toutes sous 1 s. Charges au lancement des séries : 0,78 à 1,49 ; à la fin : 0,92 à 1,49 (garde de charge jamais déclenchée, `waitedS` 0). Ouverture jusqu'au titre 809 ms, indexation 5,8 s, analyses 17,3 s. Suivi TR 101 290 pendant l'analyse : 30 changements d'affichage (31 en `t5b`).

### 7.2 Mémoire (PERF.MEM.01)

Le banc relève la mémoire : somme des RSS des processus de l'application (`media-analyzer`, `WebKitNetworkProcess`, `WebKitWebProcess`) lue dans `/proc` pendant la série de mémoire (`uhd_big:memory-course`) et pendant le parcours de mesure (`memory-run`), plus les maxima par processus (`hwmMiB`) et un relevé au repos.

| Mesure | `t5b` | `t4b` |
|---|---|---|
| pic du parcours (ouverture, 100 sauts, 200 pas avant, 200 pas arrière) | 1 136 Mio | **1 169 Mio** (moteur 620, WebKitWebProcess 501, WebKitNetworkProcess 49) |
| pic de la série `memory-course` | 1 012 Mio | 1 028 Mio |
| pics par processus (`hwmMiB`) | 611 + 641 + 49 | 623 + 566 + 49 |
| repos après 10 min (0,07 % d'un cœur) | 1 072 Mio | 1 092 Mio |

Relevé indépendant, lancé en parallèle pour cette campagne : `ps -eo rss,comm` toutes les 5 s (`timeout` de 40 min), somme des processus `media-analyzer*` et `WebKit*`, 179 relevés (`target/bench/m7/ui/t4b/rss.csv`, lignes hors en-tête) : le premier à zéro (avant le lancement de l'application), les 26 derniers à zéro (application fermée), soit 152 relevés non nuls sur toute l'exécution (ouverture, analyses, séries et repos). Pic : **1 192 Mio** (moteur 622, WebKit 570), à 09 h 08, soit pendant le parcours. Le seuil est 2 Go (2 048 Mio) : **tenu avec 42 % de marge** par les deux relevés (1 169 et 1 192 Mio). Les valeurs de M6b (1 171 à 1 188 Mio pendant le parcours, 1 449 Mio au pic de l'exécution) sont retrouvées. Réserve : `ps` et `/proc` donnent le RSS (mémoire partagée comptée dans chaque processus), c'est la définition du critère.

### 7.3 Verdict

| Exigence | Seuil | Mesure sous Xvfb (`t4b`, fenêtre, `uhd_big`) | Résultat |
|---|---|---|---|
| PERF.STEP.01 | pas avant p95 < 100 ms, zoom Ajusté et 100 % | 62 ms (cadencé à 200 ms : 71) ; 100 % : 68 ms | tenu |
| PERF.STEP.02 | pas arrière p95 < 100 ms, max < 250 ms | p95 80 ms, max 216 ms | tenu (marge du maximum 14 %) |
| PERF.SEEK.01 | saut p95 < 500 ms | 340 ms | tenu |
| PERF.MEM.01 | somme des RSS < 2 Go | 1 169 Mio (banc), 1 192 Mio (`ps`) | tenu |

**Verdict sous Xvfb : les quatre seuils sont tenus** en décodage matériel (`uhdMode: hardware`), sans pixel faux. La marge sur les p95 est de 20 % pour le pas arrière (80 ms contre 100) et d'au moins 29 % ailleurs (pas avant à 200 ms : 71 ms contre 100). Navigateur : non remesuré à cette campagne (la Tâche 4b ne touche que le traitement des touches de la fenêtre ; dernière mesure : `t5b`, §6.3).

**Verdict sur l'écran réel : en attente de l'accord du porteur.** Aucune série n'a été lancée sur son écran. Commande prête : `MA_MEASURE_GREP=uhd_big MA_MEASURE_REST_S=60 npm run measure:screen` (dans `app/`, avec les variables de `13-mesures-m6b.md` §7 : `MA_E2E_BIN`, `MA_E2E_STATIC`, `MA_CORPUS_DIR`, binaires de mesure et `app/dist` à jour). Points à vérifier dans `window.json` : `screen: "real"` ; rendu matériel prouvé autrement que par le nom WebGL, que WebKitGTK masque (« Apple GPU » ; par exemple processeur et GPU relevés pendant la série, ou comparaison des durées au profil de rendu) ; `uhdMode: "hardware"` ; `badPixels: 0` sur toutes les séries ; garde de visibilité franchie (`document.visibilityState` visible).

> Mesuré sur l'écran réel le 2026-12-19, avec l'accord du porteur : §10.

### 7.4 Réserves

- Une seule exécution (fenêtre seulement). Le maximum du pas arrière (216 ms) n'a pas été revu : il peut être du bruit de la machine partagée (charge 0,9 pendant la série) comme un effet de la Tâche 4b ; à surveiller à la prochaine campagne.
- Sous Xvfb, le dessin WebGL n'est pas celui de l'écran réel (§4.6) ; le verdict de fin de M7 reste lié à la mesure sur l'écran réel.
- Pas de campagne navigateur pour `t4b`.

> Garde de charge changée le 2026-12-19 (décision du porteur, Tâche 17a) : la série attend que la charge sur 1 min passe sous **un tiers des processeurs logiques, 4 au moins** (`LOAD_LIMIT` de `app/tests/bridge/measure.ts` ; 4,0 sur ce poste de 12 processeurs logiques ; `cpus().length`, soit 12 ici), au lieu de 1,5 dans toutes les campagnes ci-dessus. L'attente reste plafonnée à 30 min (puis échec, jamais une reprise) ; charges au lancement et à la fin de chaque série toujours relevées (`launchLoad`, `endLoad`). Les campagnes antérieures restent décrites avec la garde à 1,5.

## 8. M7, 2e partie : exigences de mesure (Tâche 14, 2026-12-19)

Plan : `docs/superpowers/plans/2026-12-16-mvp-m7-exigences.md` (Tâche 14, mesures manquantes). Branche `feat/m7-exigences`, code mesuré : **dfb577b** (banc corrigé après relecture, copie propre, `dirty: false`). Campagne unique sur ce commit : `cargo xtask measure --screen xvfb`, fenêtre sous Xvfb (1920×1080, dpr 1), le 2026-12-19 de 13 h 13 à 13 h 29 (heure de Paris). Le banc a duré 16 min, avec un repos final de 60 s posé par la commande (`MA_MEASURE_REST_S`). `uptime` au début : charge 0,80 / 2,46 / 4,10 (fin de `cargo xtask ci`). À la fin : 1,41 / 1,64 / 2,54. Garde de charge (charge sur 1 min < 1,5 avant chaque série) : attentes de 20 à 90 s sur la plupart des séries, aucune reprise. Résultats : `target/measure/results.json` et `target/measure/raw/window.json` (non versionnés). Machine : celle des sections précédentes (i7-10710U, Intel UHD Comet Lake), **machine de bureau partagée**.

Une 1re campagne, sur f4707ac, plaçait les séries de la Tâche 14 avant le parcours de navigation et mesurait la mémoire du rapport sur un moteur déjà chargé. La relecture l'a écartée, et elle n'est pas reprise ici.

### 8.1 Bancs ajoutés

Le banc de la fenêtre (`app/tests/tauri/measure.e2e.ts`) a des tests étiquetés, choisis par `cargo xtask measure` selon les exigences demandées : `@uhd`, `@scale` et `@nfs`. Le pilotage est commun avec le banc du navigateur, dans `app/tests/measure/common.ts` (séries, garde de charge, résumé). Une série courte de `ts_cbr25` a été vérifiée dans les deux modes (fenêtre : pas avant p95 63 ms, sauts p95 111 ms ; navigateur : 59 et 109 ms ; aucun pixel faux).

- **Ordre** : le 1er test `@uhd` est le parcours de `uhd_big` de la 1re partie (`t4b`, §7), dans le même ordre et sur l'application tout juste lancée : ouverture, indexation, analyses, pas, sauts, mémoire, repos. Les séries de la Tâche 14 viennent ensuite, dans un 2e test. PERF.SEEK.01, PERF.STEP.01, PERF.STEP.02 et PERF.MEM.01 sont donc mesurés dans l'ordre de `t4b`, mais sur un code plus récent (§8.2).
- **PERF.OPEN.01** : trois ouvertures de `uhd_big` à **cache froid du fichier, application déjà lancée**. Avant chacune, `ts_cbr25` est ouvert, puis `tools/nfs-bench/cache.py drop` retire `uhd_big` du cache (`posix_fadvise(POSIX_FADV_DONTNEED)`, sans droits) et la part encore résidente est relevée par `mincore`. Au-delà de 1 % résident, le critère est `missing`. La durée est prise dans la page, du dépôt (`test_drop`) à l'image 0 peinte. Après la 1re ouverture, pendant l'indexation, le banc saute (« Aller à ») à l'image 61 000. Ce saut ne réussit que si trois conditions sont réunies : aucun refus, l'image finit par s'afficher, et un **indicateur propre au saut en attente** a été vu avant elle. Cet indicateur est `data-testid="goto-pending"`, avec `data-target` égal à l'image demandée ; l'interface devra le poser. La barre d'état de l'indexation ne compte pas, car elle est toujours affichée pendant l'essai.
- **PERF.XFER.01** : au zoom Ajusté, 50 pas. Le banc relève la taille du corps des réponses `frame://` des **images principales** seulement : celles des tickets rendus par `request_frame`, vignettes exclues. Il lit aussi le compteur `full_res_transfers` du moteur avant et après, par la commande `test_frame_stats` (ajoutée, crochets de test seulement).
- **PERF.JOB.01** : après la 3e ouverture, des pas cadencés à 100 ms tant que l'indexation ou les analyses tournent. La réponse est mesurée de la touche au champ « Aller à » mis à jour et peint. Puis cinq annulations de la passe de transport, chacune après 1 s : du clic sur « Interrompre » à l'état « interrompue » peint. Le banc lit ensuite les lignes d'indicateurs (résultats partiels) et vérifie l'absence d'erreur.
- **RPT.SCALE.01** : `tr_flood_5m` (nouveau, `corpus gen --big`) est `ts_cbr25` répété 23 fois (`ts_cbr25_loop`, recette `loop`, concaténation en copie), auquel sont ajoutées les erreurs de continuité de `tr_flood`, soit **5 094 924 messages**. Taille : 773 270 696 octets (0,77 Go) pour chacun des deux fichiers ; 138 Go étaient libres avant la génération. La série tourne dans une **application relancée**, donc sur un moteur neuf. Sans cette relance, un moteur qui a déjà ouvert `uhd_big` réutilise la mémoire libérée et sous-estime la hausse ; la hausse est alors `missing` (`freshInstance`). Le banc fait dix affichages du rapport et dix fins (touche Fin). La mémoire du moteur est relevée toutes les 200 ms, du dépôt du fichier à la dernière mesure, et comparée à celle avec `ts_cbr25` ouvert et analysé.
- **PERF.NET.01** : partage NFS monté par `packaging/ci/nfs-latency.sh`. Le serveur NFSv4 tourne dans un conteneur Docker local : image publique `itsthenetwork/nfs-server-alpine:12` épinglée par empreinte, conteneur et réseau étiquetés. La latence de 5 ms est posée dans le conteneur par `tc netem`. Le montage, en lecture seule et `soft`, se fait dans `target/measure/nfs-<pid>/mnt`. Un piège EXIT démonte et arrête tout, même en échec, et les états laissés par une mesure tuée sont balayés au lancement suivant. Côté xtask, un arrêt demandé pendant que le partage est en place attend le démontage. Le test ouvre `uhd_big` à cache froid (client et serveur), fait 100 sauts, puis tronque de moitié une copie de `ts_cbr25` côté serveur pendant la navigation. Il attend alors le message d'erreur, puis ouvre un autre fichier.
- **Passe en décodage logiciel** (Tâche 15a, ajoutée après cette campagne, qui ne l'a donc pas) : test `@software`, en dernier, sur une application relancée avec `video.hw_decode = off` ; réponse pendant l'indexation et les analyses de `uhd_big` ouvert à cache froid du fichier, puis 100 sauts de même graine (`window-software.json`). La garde exige `uhd_big:jump p95 (décodage logiciel)` (PERF.SEEK.01, publié sans seuil) et la réponse p95 pendant l'indexation et pendant l'analyse en logiciel (PERF.JOB.01, < 100 ms) ; passe absente : `missing`.

### 8.2 Résultats

| Exigence | Critère | Mesure | Seuil | Verdict |
|---|---|---|---|---|
| PERF.OPEN.01 | 1re image à cache froid du fichier, max de 3 | 397 ms (285, 397, 352 ; résident 0 %) | < 2 000 ms | tenu |
| PERF.OPEN.01 | saut au-delà de l'index : attente signalée puis image | refusé : « L'image 61 000 n'est pas encore indexée. » ; pas d'indicateur `goto-pending` | 0 échec | **échoué** |
| PERF.SEEK.01 | sauts p95 (100) | 440 ms | < 500 ms | tenu |
| PERF.STEP.01 | pas avant p95 ; à 100 % | 73 ms ; 80 ms | < 100 ms | tenus |
| PERF.STEP.02 | pas arrière p95 ; max | **125 ms** ; 184 ms | < 100 ms ; < 250 ms | **p95 échoué**, max tenu |
| PERF.XFER.01 | octets par image principale au zoom Ajusté, max | 0,67 Mo (670 283 octets, 51 images ; vignettes : 8 400 octets) | < 4 Mo | tenu |
| PERF.XFER.01 | transferts pleine résolution (matériel) | 0 | 0 | tenu |
| PERF.MEM.01 | pic de la somme des RSS (parcours) | 1 199,5 Mo (1 144 Mio : moteur 627, WebKit 469 + 49) | < 2 000 Mo | tenu |
| PERF.JOB.01 | réponse p95 pendant l'indexation (155 pas) | 33 ms | < 100 ms | tenu |
| PERF.JOB.01 | réponse p95 pendant l'analyse (319 pas) | 70 ms (max 249) | < 100 ms | tenu |
| PERF.JOB.01 | annulation, max de 5 | 99 ms (75 à 99) | < 500 ms | tenu |
| PERF.JOB.01 | résultats partiels lisibles | aux 5 essais | 0 échec | tenu |
| RPT.SCALE.01 | affichage du rapport, max de 10 | 80 ms | < 1 000 ms | tenu |
| RPT.SCALE.01 | fin du rapport, max de 10 | 51 ms | < 1 000 ms | tenu |
| RPT.SCALE.01 | hausse de la mémoire du moteur (instance neuve) | 102,4 Mo (297 → 395 Mio) | < 200 Mo | tenu |
| PERF.NET.01 | 1re image et sauts sur NFS à 5 ms ; troncature | — | publié ; 0 échec | **manquant** |

Décodage matériel (`uhdMode: hardware`), `badPixels` 0 sur toutes les séries contrôlées. Ouverture jusqu'au titre : 912 ms. Indexation de `uhd_big` : 6,9 s ; analyses finies à 20,9 s. Repos de 60 s : 1 102 Mio, 0,6 % d'un cœur. Sur instance neuve, la hausse de mémoire du rapport (102,4 Mo) est bien au-dessus de celle mesurée sur un moteur déjà chargé dans la campagne écartée (62,1 Mo) : la relance était nécessaire.

**PERF.STEP.02 dans les conditions de `t4b`** (pas arrière, 200 pas à 200 ms, juste après l'ouverture, l'indexation, les analyses et les 200 pas avant) : **p95 125 ms, max 184 ms**, p50 82 ms, p99 169 ms. Charge 1,37 au lancement, après 20 s d'attente de la garde ; 2,16 à la fin. `uptime` : 0,80 / 2,46 / 4,10 au début de la campagne, 1,41 / 1,64 / 2,54 à la fin. En `t4b` : p95 80 ms, max 216 ms. Le p95 dépasse le seuil de 100 ms ; le maximum le tient. Pas de reprise pour cause de charge. Toutes les séries de navigation sont plus lentes qu'en `t4b`, alors que les charges au lancement sont proches : pas avant p95 73 ms (62), sauts 440 ms (340), pas avant à 200 ms 150 ms (71). L'ordre des séries est celui de `t4b`, mais **le code mesuré n'est pas le même**. `t4b` mesurait b1a2821, cette campagne mesure dfb577b. Entre les deux, 87 fichiers d'application et de moteur ont changé, dont `VideoView`, `video/gl.ts`, `video/pixels.ts`, `store/app.ts`, `sched.rs`, `image.rs`, `convert.rs` et `ma-desktop`, avec la conversion couleur de la Tâche 8.

D'autres conditions diffèrent aussi :

| Condition | `t4b` | Cette campagne |
|---|---|---|
| Binaire | lancé à la main par `npm run e2e:tauri` | construit et lancé par `cargo xtask measure` |
| Repos final | 10 min | 60 s |
| Charge de fin de série | 1,5 au plus | jusqu'à 2,43 ; la garde a aussi attendu plus souvent |

L'écart peut donc venir du code comme de la machine partagée. La Tâche 17 bissecte d'abord par commits, en repartant de b1a2821, avant de mettre en cause la machine.

**PERF.OPEN.01, 2e critère** : l'interface refuse le saut (`goto-not-indexed`) pendant que l'indexation continue. Elle ne pose aucun indicateur propre au saut en attente, et l'image ne vient jamais. Le défaut de l'application sera traité en Tâche 17.

Corrigé en Tâche 17b, à mesurer à la campagne de livraison.

**PERF.NET.01** : manquante. Le module noyau `nfsd` n'est pas chargé sur ce poste, et le montage NFS demande les droits de root. Le script n'a lancé ni `sudo` ni de demande de mot de passe. Commandes pour le porteur, puis relancer `cargo xtask measure --only PERF.NET.01` :

```bash
sudo modprobe nfsd sch_netem
# puis, pendant que la mesure tourne (adresse et dossier imprimés par le script), soit :
sudo mount -t nfs4 -o vers=4.2,proto=tcp,port=2049,ro,soft,timeo=50,retrans=2 <adresse du conteneur>:/ <dépôt>/target/measure/nfs-<pid>/mnt
# soit, une fois pour toutes, une ligne `user,noauto` de /etc/fstab pour ce point de montage (imprimée par le script).
```

Le chemin du conteneur, du montage et de la troncature n'a donc pas été exécuté. Seuls deux chemins l'ont été : la sortie en code 3, qui imprime les commandes et ne laisse ni conteneur, ni montage, ni dossier ; et le balayage des états laissés par une mesure tuée.

### 8.3 Garde de livraison

`cargo xtask ci --release` refusera la version sur ces résultats : PERF.OPEN.01 (saut au-delà de l'index) et PERF.STEP.02 (p95) ont échoué, PERF.NET.01 est manquante, et la mesure sur l'écran réel (Tâche 15, accord du porteur attendu) n'est pas faite. Tenues sous Xvfb : PERF.SEEK.01, PERF.STEP.01, PERF.XFER.01, PERF.MEM.01, PERF.JOB.01 et RPT.SCALE.01.

### 8.4 Réserves

- Une seule exécution, sous Xvfb : le dessin WebGL y diffère de l'écran réel (§4.6).
- PERF.OPEN.01 : trois ouvertures seulement, à cache froid du fichier, application déjà lancée. Le démarrage de l'application n'est pas compté.
- Les 428 s d'`index_guard` (`ma-open`) dans `cargo xtask ci` viennent de `uhd_big`. Les deux nouveaux fichiers `big` sont filtrés par la fixture.

## 9. Bisection de la navigation (Tâche 17a, 2026-12-19)

Question : pourquoi les séries de navigation de la campagne sur dfb577b (§8.2 : pas avant p95 73 ms, pas arrière 125 ms) sont-elles plus lentes qu'en `t4b` sur b1a2821 (§7 : 62 et 80 ms) ? Réponse : **aucun commit fautif n'apparaît, et l'écart suit la charge de la machine partagée ; mais le banc, sous la charge de ce jour, ne sépare pas des écarts de l'ordre de 10 %, et les sauts et pas avant à 200 ms n'ont aucune série au calme.** Rien n'a été corrigé dans le code. Ce qui reste non prouvé est listé au §9.4.

### 9.1 Banc

- `cargo xtask nav-bisect <commit>…` (`xtask/src/bisect.rs`) : pour chaque commit, copie de travail temporaire (`git worktree add --detach` sous `target/bisect/wt`, retirée ensuite, même en échec ou sur arrêt), `npm run build` et binaire de mesure (release, crochets de test) de ce commit, gardés dans `target/bisect/<commit>/` ; un commit déjà construit est remesuré sans construction (mesures alternées A, B, A, B). Le banc de la fenêtre est celui de la copie courante, test `@bisect` de `app/tests/tauri/measure.e2e.ts` : ouverture de `uhd_big`, indexation et analyses sur l'application tout juste lancée, puis 3 tours de 200 pas suivants (enchaînés) et 200 précédents (un toutes les 200 ms), comme `t4b` ; tour 0 aux images de `t4b`, tours suivants 4 000 images plus loin. Depuis le tour de correction 1, chaque tour ajoute 100 sauts (cibles de `t4b` au tour 0, graine suivante ensuite) et 200 pas suivants à 200 ms (`pacedNextPlan`, comme `t4b`), environ 1 min chacun ; les points de la 1re passe et de la passe alternée dfb577b / d835363 ont été mesurés sans eux. Chaque pas est découpé : touche → `request_frame`, `request_frame` → octets de son ticket (moteur, IPC comprise), octets → image peinte (page). Chaque série relève la charge (`/proc/loadavg`), le temps processeur de l'application par processus et la part occupée de la machine **hors de l'application** (`/proc/stat`, « hors appli » ci-dessous). Sous Xvfb, garde de charge à chaque série.
- `crates/ma-ffmpeg/tests/nav_bench.rs` (`#[ignore]`) : 40 pas arrière qui traversent une frontière de GOP sur `uhd_big` (VA-API, zoom Ajusté), au niveau du navigateur ; écrit avec la seule API commune aux commits comparés. `crates/ma-ffmpeg/tests/color_bench.rs` (`#[ignore]`) : coût de `ColorTracker::au` par AU de `uhd_big`.

### 9.2 Points mesurés

p95 (ms) des 3 tours, médiane entre parenthèses. « Hors appli » : part de la machine (12 processeurs logiques, 6 cœurs) occupée par d'autres processus que l'application pendant les séries ; elle compte aussi Xvfb et le pilote wdio du banc, d'où un plancher vers 0,045 sur une machine sans autre travail. Le reste vient surtout d'un onglet Firefox, relevé par `top`. Garde de charge à 1,5 pour les points de la 1re passe, à 4,0 (§8, décision du porteur) pour la passe alternée.

| Commit | Pas précédent p95 | Pas suivant p95 | Hors appli |
|---|---|---|---|
| b1a2821 | 246 / 105 / 100 (105) | 115 / 129 / 78 (115) | 0,07 à 0,25 |
| e7528b1 | 95 / 112 / 98 (98) | 73 / 73 / 71 (73) | 0,05 à 0,09 |
| 58f5272 | 100 / 102 / 93 (100) | 67 / 81 / 72 (72) | 0,06 à 0,09 |
| f1c0378 | 89 / 97 / 98 (97) | 70 / 69 / 73 (70) | 0,06 à 0,09 |
| 92f3a16 | 124 / 102 / 120 (120) | 69 / 73 / 82 (73) | 0,06 à 0,10 |
| 946380a (= 0d97489^) | 94 / 126 / 314 (126) | 69 / 81 / 237 (81) | 0,07 à 0,25 |
| 0d97489 | 103 / 89 / 82 (89) | 279 / 71 / 70 (71) | 0,05 à 0,26 |
| d835363 | 89 / 83 / 87 (87) | 79 / 68 / 73 (73) | 0,04 à 0,05 |
| dfb577b | 266 / 261 / 280 (266) | 205 / 114 / 228 (205) | 0,25 à 0,39 |

Séries à moins de 0,10 hors appli, pas regroupés (p95 / max, ms) : précédent 104 / 215 (b1a2821), 103 / 143, 97 / 173, 96 / 210, 115 / 234, 115 / 248, 92 / 232, 88 / 247 (d835363) ; suivant 69 à 78 partout. Aucune marche entre deux commits ; le temps processeur de l'application par série reste du même ordre à charge égale (pas suivants : page 17,05 à 18,9 s, moteur 4,25 à 4,5 s). Ce temps est un débit (processeur consommé pendant la série) : il ne dit pas à lui seul combien de travail chaque pas demande, puisqu'il dépend aussi de la fréquence du processeur.

**Passe alternée dfb577b / d835363** (même heure, hors appli 0,18 à 0,29), 1 200 pas de chaque sorte par commit :

| Commit | Précédent p50 / p95 / max | Suivant p50 / p95 / max |
|---|---|---|
| dfb577b | 121 / 207 / 416 | 70 / 109 / 192 |
| d835363 | 117 / 195 / 323 | 101 / 182 / 308 |

Le pas précédent donne des durées voisines ; le pas suivant, non (p95 109 contre 182 ms, d835363 étant pourtant le plus rapide au calme) : sous cette charge, le banc a une résolution faible, et cette passe ne sépare pas les deux commits.

Sur les 39 séries de chaque sorte, le p95 suit la part hors appli (corrélation de rang : 0,94 pour le pas précédent, 0,81 pour le suivant) : p95 médian du pas précédent 98 ms à moins de 0,10 hors appli, 218 ms au-delà de 0,18 ; pas suivant 72 et 122 ms. Sous charge, toutes les parts grandissent ensemble (touche → requête, moteur, page), et le temps processeur de l'application par série aussi (pas suivants : page jusqu'à ×4,3, moteur jusqu'à ×5,4). Processeur partagé et fréquence plus basse sur ce NUC en sont une explication compatible ; le temps processeur étant un débit, ces relevés ne prouvent pas que chaque pas ne demande pas plus de travail.

**Passe alternée b1a2821 / dfb577b, quatre séries** (tour de correction 1, 2026-12-19 de 17 h 49 à 18 h 33, heure de Paris ; `nav-bisect b1a2821 dfb577b b1a2821 dfb577b`, garde à 4,0, une passe, aucune reprise). Aucune série au calme : hors appli 0,21 à 0,30 partout, charge au lancement des séries 3,6 à 3,99. Pas regroupés des deux passages de chaque commit, p50 / p95 / max (ms) :

| Série | `t4b` (b1a2821, calme) p95 | b1a2821 | dfb577b | Hors appli b1a2821 / dfb577b |
|---|---|---|---|---|
| Pas suivant (1 200) | 62 | 77 / 154 / 264 | 103 / 179 / 270 | 0,21–0,27 / 0,23–0,29 |
| Pas précédent (1 200) | 80 | 114 / 197 / 325 | 123 / 211 / 529 | 0,22–0,27 / 0,24–0,28 |
| Sauts (600) | 340 | 355 / 525 / 632 | 367 / 557 / 653 | 0,21–0,26 / 0,22–0,26 |
| Pas suivant à 200 ms (1 200) | 71 | 117 / 191 / 286 | 132 / 216 / 329 | 0,24–0,27 / 0,24–0,30 |

Ce que la passe montre : à charge égale (0,21 à 0,30), dfb577b est 6 à 16 % au-dessus de b1a2821 au p95 regroupé, sur les quatre séries ; ramenés à la même part hors appli (pente commune des p95 de chaque série, 85 à 190 ms par 0,1 de hors appli), les deux commits s'écartent de −11,5 à −12,8 ms (borne basse, selon la variante) à +11 ms (6 % au plus). Les p95 d'une même série et d'un même commit s'étalent de 101 à 202 ms (pas suivant) : sous cette charge, le banc ne sépare pas un écart de l'ordre de 10 %. Le découpage grandit partout de la même façon (moteur surtout : sauts 412 à 524 ms de p95 sur les deux commits). Ce que la passe ne montre pas : le comportement au calme. Les écarts de la campagne du §8.2 avec `t4b` (sauts 440 contre 340 ms, pas suivant à 200 ms 150 contre 71 ms) n'y sont ni reproduits ni expliqués.

La seule série au calme de dfb577b sur ce banc, `dfb577b/run-1` pas suivant tour 2 (hors appli 0,078) : p95 81 ms, moteur p95 61 ms, contre 68 à 79 ms de p95 (moteur 43 à 48) pour d835363 à 0,045 et 62 ms en `t4b`. Une série seule ne tranche pas.

### 9.3 Moteur : pas arrière à une frontière de GOP

`nav_bench`, 3 passes alternées, frontière de GOP (p50 / p95, ms ; GOP entier redécodé, sans préchargement) : e7528b1 550 / 625, 569 / 677, 548 / 607 ; d835363 534 / 605, 558 / 625, 529 / 645. Mêmes AU envoyées (2 203) et mêmes conversions. `color_bench` : `ColorTracker::au` coûte 49 µs par AU (63 Kio en moyenne), soit 2,5 ms sur les 50 AU d'un GOP redécodé (0,4 %). Le suivi des couleurs de la Tâche 8 n'explique pas l'écart.

### 9.4 Conclusion

- Commit fautif : aucun n'apparaît. Au calme (hors appli < 0,10), les points de b1a2821 à d835363 donnent les mêmes durées de pas suivant et précédent, sans marche. Sous la charge de ce jour (0,21 à 0,30), b1a2821 et dfb577b alternés restent à 6 % au plus l'un de l'autre sur les quatre séries, une fois ramenés à la même part hors appli ; la résolution du banc sous cette charge est de l'ordre de 10 %.
- Cause la plus probable : la charge de la machine partagée pendant la campagne du §8.2 (`endLoad` jusqu'à 2,43 ; ce jour, un onglet Firefox occupe 1 à 2 cœurs presque en continu). Sous Xvfb, le rendu WebGL est logiciel (llvmpipe) : la page est sensible à la charge processeur. La garde ne regarde que la charge au lancement d'une série ; la charge montée pendant la série n'est pas bornée.
- PERF.STEP.02 (< 100 ms) au calme : au point le plus calme de la bisection (d835363, hors appli 0,044 à 0,045), le pas précédent donne 83, 87 et 89 ms de p95, et son découpage (touche → requête / moteur / page, p95 12–13 / 56–58 / 37–39 ms) reste à 1 à 6 ms de celui de `t4b` (11 / 52 / 38 ; `t4b` : charge 0,44 au lancement, Firefox à 1,3 %). Le seuil est tenu au calme (la marge de 11 à 17 % ne vaut qu'à ce point le plus calme, hors appli 0,045, d835363), et tombe dès que la machine est partagée (98 ms de p95 médian à moins de 0,10 hors appli, 218 ms au-delà de 0,18).
- Avec la garde à 4,0, une campagne peut échouer à PERF.STEP.02 par la seule charge : la passe alternée dfb577b / d835363 l'a montré (charge 3,6 à 3,98 au lancement des séries, hors la série dfb577b/run-2 lancée à 2,23, p95 du pas précédent 158 à 230 ms sur les deux commits).
- Non prouvé : (1) que dfb577b retrouve au calme les sauts (340 ms) et le pas suivant à 200 ms (71 ms) de `t4b` : ces deux séries n'ont été mesurées que sous charge ; (2) qu'aucun commit n'ajoute un écart de l'ordre de 10 % ou moins, sous la résolution du banc ; (3) que la charge seule explique le pas suivant de dfb577b au calme (81 ms sur une série, contre 68 à 79 pour les autres commits) ; (4) que le temps processeur par pas est inchangé (seul un débit est relevé). Il faudrait pour cela une passe alternée b1a2821 / dfb577b sur une machine non partagée (hors appli vers 0,045).
- Résultats bruts : `target/bisect/` (non versionné : `summary.jsonl`, `<commit>/run-<n>/window.json`, journaux `run-*.log` dont `run-ab3.log` pour la passe b1a2821 / dfb577b, `top-ab1.log`, `nav-bench.log`).

## 10. Campagne de livraison sur l'écran réel (Tâche 15, 2026-12-19)

Avec l'accord du porteur : `cargo xtask measure --screen real --real-screen-consent`, code mesuré **137d8ad** (copie propre, `dirty: false`), fenêtre de l'application sur l'écran du porteur (`screen: "real"`, 1920×1080, dpr 1), le 2026-12-19 de 22 h 22 à 22 h 45 UTC (23 h 22 à 23 h 45, heure de Paris) ; séries de 22 h 22 à 22 h 36 UTC, le reste est la construction et le démontage. Une seule exécution, aucune reprise. Résultats : `target/measure/results.json`, `target/measure/raw/window.json` (passe matérielle), `window-software.json` (passe logicielle), `window-calls.json` (appels par pas), non versionnés. Machine : celle des sections précédentes (i7-10710U, Intel UHD Comet Lake, 12 processeurs logiques), **poste de bureau partagé et occupé** pendant toute la campagne. Garde de charge : charge sur 1 min sous max(4, processeurs logiques/3) = 4,0 avant chaque série (décision du porteur, §7, encadré).

Points de contrôle de l'écran réel (§7.3) : `screen: "real"` ; `uhdMode: "hardware"` sur la passe matérielle (« Décodage : matériel » affiché), `software` du début à la fin de la passe logicielle ; `badPixels` 0 sur toutes les séries contrôlées (`next-100pct` non contrôlée, 200 images au zoom 100 %, comme avant). Le nom WebGL reste masqué par WebKitGTK (« Apple GPU ») : le rendu matériel n'est pas prouvé par un autre relevé (réserve, §10.6).

### 10.1 Résultats

| Exigence | Critère | Mesure | Seuil | Verdict |
|---|---|---|---|---|
| PERF.OPEN.01 | 1re image à cache froid du fichier, max de 3 | 354 ms (p50 344 ; résident 0 %) | < 2 000 ms | tenu |
| PERF.OPEN.01 | saut au-delà de l'index : attente signalée puis image | indicateur `goto-pending` vu, image affichée à 10,6 s (indexation en cours) ; 0 échec | 0 échec | tenu |
| PERF.SEEK.01 | sauts p95 (100), matériel | 447 ms (p50 303, max 465) | < 500 ms | tenu |
| PERF.SEEK.01 | images fausses des sauts | 0 | 0 | tenu |
| PERF.SEEK.01 | sauts p95 (100), décodage logiciel | 746 ms (p50 539, max 798) | publié | publié |
| PERF.STEP.01 | pas avant p95, zoom Ajusté | **100 ms** (p50 71, p99 113, max 124) | < 100 ms | **échoué** |
| PERF.STEP.01 | images fausses des pas avant | 0 | 0 | tenu |
| PERF.STEP.01 | pas avant p95, zoom 100 % | **132 ms** (p50 82, max 177) | < 100 ms | **échoué** |
| PERF.STEP.02 | pas arrière p95 (200 ms) | **144 ms** (p50 107, p99 156) | < 100 ms | **échoué** |
| PERF.STEP.02 | pas arrière max | **318 ms** | < 250 ms | **échoué** |
| PERF.STEP.02 | images fausses des pas arrière | 0 | 0 | tenu |
| PERF.XFER.01 | octets par image principale au zoom Ajusté, max | 0,67 Mo (670 283 octets ; vignettes 8 400) | < 4 Mo | tenu |
| PERF.XFER.01 | transferts pleine résolution (matériel) | 0 | 0 | tenu |
| PERF.MEM.01 | pic de la somme des RSS (parcours) | 1 267,5 Mo (1 209 Mio : moteur 586, WebKitWebProcess 574, WebKitNetworkProcess 48) | < 2 000 Mo | tenu |
| PERF.JOB.01 | réponse p95 pendant l'indexation (135 pas), matériel | 80 ms (max 134) | < 100 ms | tenu |
| PERF.JOB.01 | réponse p95 pendant l'analyse (349 pas), matériel | **105 ms** (max 267 ; 18 pas ≥ 100 ms) | < 100 ms | **échoué** |
| PERF.JOB.01 | réponse p95 pendant l'indexation (99 pas), logiciel | **152 ms** (max 169 ; 24 pas ≥ 100 ms) | < 100 ms | **échoué** |
| PERF.JOB.01 | réponse p95 pendant l'analyse (334 pas), logiciel | **184 ms** (max 444 ; 65 pas ≥ 100 ms) | < 100 ms | **échoué** |
| PERF.JOB.01 | annulation, max de 5 | 139 ms (p50 100) | < 500 ms | tenu |
| PERF.JOB.01 | résultats partiels lisibles | aux 5 essais | 0 échec | tenu |
| RPT.SCALE.01 | affichage du rapport, max de 10 | 116 ms | < 1 000 ms | tenu |
| RPT.SCALE.01 | fin du rapport, max de 10 | 67 ms | < 1 000 ms | tenu |
| RPT.SCALE.01 | hausse de la mémoire du moteur (instance neuve) | 74,8 Mo (268,5 → 339,9 Mio) | < 200 Mo | tenu |
| PERF.NET.01 | 1re image et sauts sur NFS à 5 ms ; troncature | — (partage non monté : module `nfsd` non chargé, montage réservé à root) | publié ; 0 échec | **manquant** |

Autres relevés : ouverture jusqu'au titre 1 523 ms, indexation de `uhd_big` 9,1 s, analyses finies à 25,9 s (Xvfb §8 : 912 ms, 6,9 s, 20,9 s) ; pas avant à 200 ms p95 132 ms (sans seuil propre) ; pas après un lot de vignettes p95 122 ms ; vignettes à la position finale en 0,48 à 0,70 s (passe matérielle), 1,25 s après les sauts logiciels, aucune en échec. Repos final : 1 072 Mio, 0,6 % d'un cœur. Suivi TR 101 290 : 46 changements d'affichage.

**Exigences passées à `implemented`** (tous leurs critères `passed` ou `published`) : PERF.OPEN.01, PERF.SEEK.01, PERF.XFER.01, PERF.MEM.01, RPT.SCALE.01. Restent `validated` : PERF.STEP.01, PERF.STEP.02, PERF.JOB.01 (seuils non tenus, §10.4) et PERF.NET.01 (manquante, §10.5).

### 10.2 Charge par série

Charge sur 1 min (`/proc/loadavg`) au lancement (`launchLoad`), à la fin (`endLoad`), et attente de la garde (`waitedS`). La charge compte aussi les fils de l'application elle-même.

| Série | Lancement | Fin | Attente |
|---|---|---|---|
| `uhd_big:next` | 3,98 | 4,75 | 20 s |
| `uhd_big:prev` | 3,54 | 4,29 | 20 s |
| `uhd_big:jump` | 3,94 | 4,43 | 10 s |
| `uhd_big:next-200ms` | 3,98 | 4,36 | 10 s |
| `uhd_big:next-100pct` | 3,84 | 4,69 | 10 s |
| `uhd_big:after-thumbs` | 3,77 | 4,09 | 20 s |
| `uhd_big:open-cold` (dont la réponse pendant l'indexation et l'analyse, sans relevé propre) | 2,16 | 4,59 | 0 |
| `uhd_big:job-cancel` | 3,49 | 3,85 | 0 |
| `uhd_big:xfer-fit` | 3,85 | 3,63 | 0 |
| `tr_flood_5m:report` | 3,63 | 2,90 | 0 |
| logiciel `uhd_big:job-respond` | 2,90 | **11,35** | 0 |
| logiciel `uhd_big:jump` | 3,60 | **11,06** | 50 s |

`uptime` au début de la passe matérielle : 3,85 / 4,88 / 6,45 ; de la passe logicielle : 2,90 / 3,54 / 5,00 ; au repos final : 2,16 / 3,83 / 5,55. Les séries de navigation ont toutes démarré entre 3,5 et 4,0, juste sous la garde, après 10 à 20 s d'attente, et fini entre 4,1 et 4,75. En logiciel, la charge monte à 11 : c'est surtout l'application (décodage HEVC 2160p10 sur les processeurs, 12 fils logiques), la garde ne la voit qu'au lancement.

Comparaison au calme : en `t4b` (§7.1), charge 0,78 à 1,49 au lancement et 0,92 à 1,49 à la fin ; au point le plus calme de la bisection (§9.4, d835363), 0,044 de la machine occupée hors de l'application. Ce banc ne relève pas la part hors appli (seul le banc de bisection le fait) : la part de la charge due à d'autres programmes n'est pas séparée ici. Avec une charge 2,5 à 5 fois celle de `t4b` sur toutes les séries, la campagne est dans le cas que le §9.4 annonçait : sous charge partagée, le p95 du pas arrière était de 158 à 230 ms (garde à 4,0).

### 10.3 Comparaison avec Xvfb (§8, dfb577b) et la 1re partie (`t4b`, §7)

p95 en ms sauf mention. `t4b` : b1a2821, Xvfb, calme ; §8 : dfb577b, Xvfb, charge de fin jusqu'à 2,43 ; cette campagne : 137d8ad, écran réel, charge 3,5 à 4,75.

| Mesure | `t4b` | §8 (Xvfb) | Écran réel | Seuil |
|---|---|---|---|---|
| pas avant | 62 | 73 | 100 | < 100 |
| pas avant à 100 % | 68 | 80 | 132 | < 100 |
| pas avant à 200 ms | 71 | 150 | 132 | — |
| pas arrière p95 / max | 80 / 216 | 125 / 184 | 144 / 318 | < 100 / < 250 |
| sauts (matériel) | 340 | 440 | 447 | < 500 |
| sauts (logiciel) | — | — | 746 | publié |
| 1re image à cache froid, max | — | 397 | 354 | < 2 000 |
| saut au-delà de l'index | — | échoué | tenu | 0 échec |
| pic RSS du parcours | 1 169 Mio | 1 144 Mio | 1 209 Mio | < 2 000 Mo |
| octets par image (Ajusté) | — | 0,67 Mo | 0,67 Mo | < 4 Mo |
| réponse pendant l'indexation / l'analyse | — | 33 / 70 | 80 / 105 | < 100 |
| réponse en logiciel (indexation / analyse) | — | — | 152 / 184 | < 100 |
| annulation, max | — | 99 | 139 | < 500 |
| rapport : affichage / fin, max | — | 80 / 51 | 116 / 67 | < 1 000 |
| hausse mémoire du rapport | — | 102,4 Mo | 74,8 Mo | < 200 Mo |

Presque tout ce qui dépend du processeur est plus lent qu'au §8 (sauf le pas avant à 200 ms), sous une charge plus haute ; les durées sans rapport à la charge (octets par image, transferts, mémoire) sont retrouvées. Le saut au-delà de l'index, échoué au §8, est tenu (correctif de la Tâche 17b). L'écran réel ne rend pas la page plus lente : sa part (de l'arrivée des octets à l'image peinte) n'a pas grandi (§10.4).

### 10.4 Seuils non tenus

Aucun seuil n'est changé. Le banc découpe chaque pas : touche → octets de l'image principale reçus (`bytes` : traitement de la touche, demande, moteur, IPC), touche → image posée (`commit`), touche → image peinte (total). La part de la page est estimée par l'écart des p95 (total − `bytes`) : c'est un ordre de grandeur, les p95 de deux séries de durées ne se soustraient pas exactement.

**PERF.STEP.01** (pas avant, p95 < 100 ms, strict). Mesure : **100 ms** au zoom Ajusté (11 pas sur 200 à 100 ms ou plus, p50 71, max 124) ; **132 ms** au zoom 100 % (79 pas sur 200 ≥ 100 ms). Découpage Ajusté p95 : octets 78, posé 92, peint 100, soit environ 22 ms de page ; à 100 % : octets 110, posé 125, peint 132. Appels côté page (p95) : `request_frame` 36, `frame_data` 61, `report_of_frame` 56. Cause probable : la charge (lancement 3,98 et 3,84, fin 4,75 et 4,69, les plus hautes de la campagne) ; la hausse par rapport à `t4b` (62 et 68 ms) est dans la partie touche → octets, pas dans la page. Le pas avant Ajusté manque le seuil d'une milliseconde, et le seuil est strict.

**PERF.STEP.02** (pas arrière à 200 ms, p95 < 100 ms, max < 250 ms). Mesure : **p95 144 ms**, **max 318 ms** (p50 107, p99 156 ; un seul pas au-delà de 250 ms, le 69e, posé à 312 ms) ; 132 pas sur 200 à 100 ms ou plus. Découpage p95 : octets 112, posé 128, peint 144, soit environ 32 ms de page, comme au calme (page 37 à 39 ms au §9.4) ; au maximum, les octets arrivent à 301 ms sur 318 : le pic est avant la page (moteur, IPC ou traitement de la touche). Au calme (§9.4, d835363), touche → requête et moteur font 12–13 + 56–58 ms au p95, soit environ 70 ms ; ici 112 ms. Cause probable : la charge, qui grandit la partie moteur (comme au §9.2 : sous charge, toutes les parts grandissent, le moteur surtout) ; un pic isolé de 318 ms, comme les 216 ms de `t4b` (§7.4) et les 314 à 529 ms de la bisection sous charge. Le seuil a été tenu au calme sur d835363 (83 à 89 ms, §9.4), pas encore remesuré au calme sur 137d8ad ; rien dans ces données ne désigne un défaut du code.

**PERF.JOB.01** (réponse à une navigation pendant l'indexation et l'analyse, p95 < 100 ms). Mesure : en matériel, indexation **80 ms** (tenu), analyse **105 ms** (18 pas sur 349 à 100 ms ou plus, max 267) ; en décodage logiciel, indexation **152 ms**, analyse **184 ms** (max 169 et 444). Cause probable : en matériel, la charge du poste (série lancée à 2,16 dans le test d'ouverture, 4,59 à la fin ; §8 sous Xvfb à charge plus basse : 70 ms) ajoutée au travail de l'analyse elle-même ; en logiciel, l'application occupe elle-même le processeur (charge montée de 2,9 à 11,35 pendant la série, sur 12 processeurs logiques) : le décodage HEVC 2160p10 en logiciel et l'analyse se disputent les cœurs avec la page. La passe logicielle n'existait pas au §8 : pas de point de comparaison au calme. `uhdCalls` ne relève que `cancel_job` (aucun appel dans cette campagne) : le découpage moteur / page de la réponse n'est pas disponible pour PERF.JOB.01.

**Options à soumettre au porteur** (question 2 de `05-feuille-de-route-mvp.md`, « Questions au porteur ») :

- (a) refaire la campagne quand le poste est calme (charge de lancement sous 1,5 comme en `t4b`), sans changer de code ni de seuil ; les trois exigences de navigation ont été tenues au calme (§7, §9.4) ; la passe logicielle n'a jamais été mesurée au calme ;
- (b) remettre une garde de charge plus stricte (1,5) : attentes plus longues, campagne possiblement impossible quand le poste est occupé ;
- (c) changer un seuil (p95 ≤ 100 au lieu de < 100 pour le pas avant, maximum du pas arrière, ou réponse pendant les tâches en décodage logiciel) : décision du porteur seule ;
- (d) borner le décodage logiciel (moins de fils, priorité plus basse) pour laisser des cœurs à la page : changement du moteur, donc nouvelle campagne ; ou préciser si le 1er critère de PERF.JOB.01 vaut aussi en décodage logiciel (le critère ne nomme pas le mode ; la passe logicielle a été ajoutée par le coordinateur, §8.1) ;
- (e) accepter un échec dû à la charge comme écart publié.

### 10.5 PERF.NET.01

| Exigence | Critère | Mesure | Seuil | Verdict |
|---|---|---|---|---|
| PERF.NET.01 | 1re image (cache froid, 5 ms), sauts p95 (5 ms), troncature | — | publié ; 0 échec | **manquant** |

Toujours manquante : module noyau `nfsd` non chargé, montage NFS réservé à root ; le banc l'a dit (« partage NFS non monté ») et la commande n'a lancé ni `sudo` ni demande de mot de passe. Commandes pour le porteur : §8.2 ; question 4 de `05-feuille-de-route-mvp.md`.

### 10.6 Garde de livraison et réserves

`cargo xtask trace --release` sur ces résultats refuse la version : PERF.STEP.01, PERF.STEP.02 et PERF.JOB.01 en échec, PERF.NET.01 manquante, plus les exigences hors mesure encore non implémentées. Les résultats restent valables pour les commits qui ne changent que `docs/**` et les statuts ou commentaires de `requirements/**` (`measure_valid`).

- Une seule exécution, sur un poste chargé (3,5 à 4,75 ; jusqu'à 11 en logiciel) : les verdicts de navigation et de réponse ne disent pas ce que donne le poste au calme.
- La part de la charge due à d'autres programmes n'est pas relevée par ce banc (pas de « hors appli »).
- Le rendu matériel de la page n'est pas prouvé par un relevé indépendant (WebKitGTK masque le nom WebGL).
- PERF.MEM.01 et RPT.SCALE.01 sont tenus avec une large marge (37 % ; 63 % au plus juste, la mémoire du rapport) ; PERF.SEEK.01 avec 11 % (447 ms contre 500) sous cette charge.

## 11. M7, 3e partie : campagne sous écran virtuel, poste calme au lancement (Tâche 8, 2026-12-20)

`cargo xtask measure --screen xvfb` (aucune série sur l'écran réel : l'accord du porteur n'est pas donné pour ce plan), code mesuré **88c71c1** (copie propre, `dirty: false`), fenêtre de l'application sous Xvfb (1920×1080, dpr 1), le 2026-12-20 de 17 h 04 à 17 h 17 UTC (18 h 04 à 18 h 17, heure de Paris) ; passe matérielle (VA-API, « Décodage : matériel ») puis passe logicielle. Poste de bureau partagé, **calme au lancement** (`loadavg` 0,13 avant la commande ; aucun relancement pour cause de charge). Nouveautés depuis §10 : partage NFS monté par la ligne de `/etc/fstab` posée par le porteur (PERF.NET.01 mesurée), alignement des vidéos secondaires, heure d'arrivée estimée, en-tête du flux et clé en ellipse. Résultats bruts : `target/measure/results.json` et `target/measure/raw/` (non versionnés).

### 11.1 Résultats

| Exigence | Critère | Mesure | Seuil | Verdict |
|---|---|---|---|---|
| PERF.OPEN.01 | 1re image à cache froid, max de 3 | 425 ms (p50 322 ; résident 0 %) | < 2 000 ms | tenu |
| PERF.OPEN.01 | saut au-delà de l'index : attente signalée puis image | indicateur `goto-pending` vu, image à 8,4 s (indexation en cours) ; 0 échec | 0 échec | tenu |
| PERF.SEEK.01 | sauts p95 (100), matériel | 373 ms (p50 256, max 419) | < 500 ms | tenu |
| PERF.SEEK.01 | images fausses des sauts | 0 | 0 | tenu |
| PERF.SEEK.01 | sauts p95 (100), décodage logiciel | 663 ms (p50 476, max 849) | publié | publié |
| PERF.STEP.01 | pas avant p95, zoom Ajusté | 76 ms (p50 50, p99 109, max 125) | < 100 ms | tenu |
| PERF.STEP.01 | images fausses des pas avant | 0 | 0 | tenu |
| PERF.STEP.01 | pas avant p95, zoom 100 % | **150 ms** (p50 56, p99 162, max 202 ; 200 images non contrôlées) | < 100 ms | **échoué** |
| PERF.STEP.02 | pas arrière p95 (200 ms) | **135 ms** (p50 68, p99 173) | < 100 ms | **échoué** |
| PERF.STEP.02 | pas arrière max | 193 ms | < 250 ms | tenu |
| PERF.STEP.02 | images fausses des pas arrière | 0 | 0 | tenu |
| PERF.XFER.01 | octets par image principale au zoom Ajusté, max | 0,67 Mo (670 283 octets) | < 4 Mo | tenu |
| PERF.XFER.01 | transferts pleine résolution (matériel) | 0 | 0 | tenu |
| PERF.MEM.01 | pic de la somme des RSS (parcours) | 1 338,3 Mo (1 276 Mio : moteur 611, WebKitWebProcess 618, WebKitNetworkProcess 48) | < 2 000 Mo | tenu |
| PERF.NET.01 | 1re image sur NFS à 5 ms (cache froid) | 497 ms (titre à 286 ms ; fichier non résident) | publié | publié |
| PERF.NET.01 | sauts p95 (100) sur NFS à 5 ms | 593 ms (p50 297, p99 1 375, max 1 450) | publié | publié |
| PERF.NET.01 | troncature pendant la lecture : message, application utilisable | message « Le fichier a été tronqué pendant la lecture. » en 13,0 s ; utilisable ; 0 échec | 0 échec | tenu |
| PERF.JOB.01 | réponse p95 pendant l'indexation (75 pas), matériel | 48 ms (max 79) | < 100 ms | tenu |
| PERF.JOB.01 | réponse p95 pendant l'analyse (332 pas), matériel | 61 ms (max 169) | < 100 ms | tenu |
| PERF.JOB.01 | réponse p95 pendant l'indexation (71 pas), logiciel | 66 ms (max 104) | < 100 ms | tenu |
| PERF.JOB.01 | réponse p95 pendant l'analyse (275 pas), logiciel | **178 ms** (p99 358, max 598) | < 100 ms | **échoué** |
| PERF.JOB.01 | annulation, max de 5 | 125 ms (p50 95) | < 500 ms | tenu |
| PERF.JOB.01 | résultats partiels lisibles | aux 5 essais | 0 échec | tenu |
| RPT.SCALE.01 | affichage du rapport, max de 10 | 78 ms | < 1 000 ms | tenu |
| RPT.SCALE.01 | fin du rapport, max de 10 | 71 ms | < 1 000 ms | tenu |
| RPT.SCALE.01 | hausse de la mémoire du moteur (instance neuve) | 105,4 Mo | < 200 Mo | tenu |

Autres relevés : ouverture jusqu'au titre 951 ms, indexation de `uhd_big` 8,2 s, analyses finies à 22,6 s ; pas avant à 200 ms p95 87 ms (sans seuil propre) ; pas après un lot de vignettes p95 91 ms ; vignettes à la position finale en 0,34 à 0,57 s après les séries matérielles, 1,0 s après les sauts logiciels, aucune en échec ; repos de 10 min : 1 099 Mio, 0,8 % d'un processeur ; `badPixels` 0 sur toutes les séries contrôlées. Points de contrôle : `screen: "xvfb"` (1920×1080, dpr 1), `uhdMode: "hardware"` sur la passe matérielle puis `software` de bout en bout sur la passe logicielle.

**Statuts** : PERF.NET.01 passe à `implemented` (tous ses critères `passed` ou `published`) ; PERF.OPEN.01, PERF.SEEK.01, PERF.XFER.01, PERF.MEM.01 et RPT.SCALE.01 restent `implemented`. Restent `validated`, seuils inchangés : PERF.STEP.01 (100 %), PERF.STEP.02 (p95) et PERF.JOB.01 (analyse en décodage logiciel). Commentaires datés ajoutés dans `requirements/mvp/performance.yaml`.

### 11.2 Charge par série

Charge sur 1 min (`/proc/loadavg`) au lancement et à la fin de chaque série ; la charge compte aussi les fils de l'application elle-même (décodage 4K, indexation, analyses).

| Série | Lancement | Fin | Attente de la garde |
|---|---|---|---|
| `uhd_big:next` | 3,65 | 3,60 | 0 |
| `uhd_big:prev` | 3,60 | 3,25 | 0 |
| `uhd_big:jump` | 3,25 | 2,88 | 0 |
| `uhd_big:next-200ms` | 2,88 | 3,31 | 0 |
| `uhd_big:next-100pct` | 3,31 | 3,61 | 0 |
| `uhd_big:after-thumbs` | 3,61 | 3,53 | 0 |
| `uhd_big:open-cold` | 1,40 | 2,62 | 0 |
| `uhd_big:job-cancel` | 1,71 | 2,24 | 0 |
| `uhd_big:xfer-fit` | 2,24 | 2,30 | 0 |
| `tr_flood_5m:report` | 2,30 | 2,04 | 0 |
| `nfs:uhd_big` | 2,04 | 2,80 | 0 |
| `nfs:truncate` | 2,80 | 2,39 | 0 |
| logiciel `uhd_big:job-respond` | 2,39 | **10,21** | 0 |
| logiciel `uhd_big:jump` | 3,92 | 8,85 | 30 s |

Le poste était calme avant la commande (0,13), mais les séries de navigation démarrent à 2,9 à 3,65 : cette charge est en grande partie celle de l'application elle-même (ses processus et WebKit, juste après l'ouverture et les analyses du fichier de 4 Go), que le banc ne sépare pas de celle des autres programmes (§10.2). Aucune série n'a attendu la garde, sauf les sauts logiciels (30 s, la charge de la série précédente étant montée à 10).

### 11.3 Comparaison avec les campagnes précédentes

p95 en ms sauf mention. `t4b` : b1a2821, Xvfb, calme (§7) ; §8 : dfb577b, Xvfb, charge de fin jusqu'à 2,43 ; §10 : 137d8ad, écran réel, charge 3,5 à 4,75 ; §11 : 88c71c1, Xvfb, calme au lancement.

| Mesure | `t4b` | §8 | §10 (écran réel) | §11 | Seuil |
|---|---|---|---|---|---|
| pas avant (Ajusté) | 62 | 73 | 100 | **76** | < 100 |
| pas avant à 100 % | 68 | 80 | 132 | **150** | < 100 |
| pas avant à 200 ms | 71 | 150 | 132 | 87 | — |
| pas arrière p95 / max | 80 / 216 | 125 / 184 | 144 / 318 | **135** / 193 | < 100 / < 250 |
| sauts (matériel) | 340 | 440 | 447 | 373 | < 500 |
| sauts (logiciel) | — | — | 746 | 663 | publié |
| 1re image à cache froid, max | — | 397 | 354 | 425 | < 2 000 |
| pic RSS du parcours | 1 169 Mio | 1 144 Mio | 1 209 Mio | 1 276 Mio | < 2 000 Mo |
| octets par image (Ajusté) | — | 0,67 Mo | 0,67 Mo | 0,67 Mo | < 4 Mo |
| réponse pendant l'indexation / l'analyse | — | 33 / 70 | 80 / 105 | 48 / 61 | < 100 |
| réponse en logiciel (indexation / analyse) | — | — | 152 / 184 | 66 / **178** | < 100 |
| annulation, max | — | 99 | 139 | 125 | < 500 |
| rapport : affichage / fin, max | — | 80 / 51 | 116 / 67 | 78 / 71 | < 1 000 |
| hausse mémoire du rapport | — | 102,4 Mo | 74,8 Mo | 105,4 Mo | < 200 Mo |

### 11.4 Lecture, seuils non tenus

Aucun seuil n'est changé ; aucun défaut du code n'est désigné par cette seule exécution.

Le poste n'était calme qu'au lancement (0,13) : les séries ont tourné sous la charge de l'application et d'autres programmes (2,9 à 3,65, §11.2). Voir le §12 : aucun commit de la 3e partie n'est en cause dans le pas arrière, l'écart suit la charge ; PERF.STEP.02 au calme reste à mesurer.

- **PERF.STEP.01 à 100 %** (150 ms contre 80 ms au §8 et 68 ms à `t4b`) : seule la queue est atteinte (p50 56 ms, comme les autres séries ; p95 150, p99 162). Découpage p95 : octets 93, posé 112, peint 150, soit environ 57 ms de page, plus que les 22 ms de page du zoom Ajusté (§10.4). Le zoom 100 % affiche une région visible de l'image 2160p et la série n'est pas contrôlée (200 images non contrôlées). La série suit la série de pas à 200 ms ; elle est mesurée une seule fois : la dispersion d'une exécution à l'autre n'est pas connue. Le résultat du zoom Ajusté (76 ms) est tenu.
- **PERF.STEP.02** (pas arrière 135 ms ; max 193 ms tenu) : proche du §8 (125 ms, même mode Xvfb), loin de `t4b` (80 ms). Le temps supplémentaire est avant l'arrivée de l'image (octets p95 114 ms sur 135), c'est-à-dire dans le moteur et le décodage arrière, pas dans la page. Le `t4b` (b1a2821) précède l'alignement des vidéos secondaires et l'heure d'arrivée estimée ; cette exécution ne permettait pas de dire si l'écart vient d'eux, de l'état du poste ou de la dispersion ; la bisection du §12 répond : aucun commit de la 3e partie en cause, l'écart suit la charge des séries.
- **PERF.JOB.01 en décodage logiciel pendant l'analyse** (178 ms, max 598 ; la charge monte à 10,2) : le décodage 4K logiciel occupe les processeurs, comme au §10 (184 ms). En matériel, les deux réponses sont tenues avec de la marge (48 et 61 ms), ce que la campagne du §10 n'obtenait pas (80 et 105 ms) sous charge. La question reste celle de l'option (d) de la question 2 (préciser si ce critère vaut en décodage logiciel).

### 11.5 PERF.NET.01

Mesurée pour la première fois : partage NFS du conteneur local (10.250.250.2, `target/measure-nfs/mnt`, latence 5 ms par `tc netem`), monté sans sudo par la ligne `user,noauto` de `/etc/fstab`. 1re image à 497 ms, sauts p95 593 ms (p50 297 ; quelques sauts lents, max 1 450 ms), publiés sans seuil ; troncature en cours de lecture : message d'erreur et application utilisable, 0 échec. Le partage est démonté et son conteneur retiré par l'outil à la fin.

### 11.6 Garde de livraison et réserves

`cargo xtask trace --release` (avec les résultats de tests de `cargo xtask ci` : `--results unit=target/nextest/ci/junit.xml`, `ui=` vitest, Playwright mock et pont, `e2e=` Tauri) : **rouge**, 8 erreurs, et plus aucune sur PERF.NET.01 ni sur la validité des mesures (code mesuré = code courant, copie propre). Causes : PERF.STEP.01 (100 %, 150 ms), PERF.STEP.02 (p95 135 ms) et PERF.JOB.01 (analyse en décodage logiciel, 178 ms) en échec de mesure, et ces trois exigences, plus UI.LAYOUT.01 et I18N.LANG.01, non implémentées. Les deux dernières attendent l'accord du porteur (question 5 : comparaison aux maquettes et français par défaut / anglais complet). Contrairement à ce que le plan attendait, la garde ne signale pas de « mesure de l'écran réel manquante » : elle lit les résultats du commit sans distinguer l'écran ; l'exigence de l'écran réel est une règle de la commande de livraison (`--screen real --real-screen-consent`), pas une erreur de `trace`. Sans les résultats de tests passés en argument, `trace --release` ajoute une centaine d'erreurs « aucun test qui passe » : ce n'est pas un défaut des exigences.

- Une seule exécution : la dispersion d'une campagne à l'autre n'est pas connue.
- Le banc ne sépare pas la charge de l'application de celle des autres programmes.
- Le rendu matériel de la page sous Xvfb n'est pas prouvé par un relevé indépendant (WebKitGTK masque le nom WebGL).
- La campagne sur l'écran réel, au calme, reste à lancer avec l'accord du porteur, au moment qu'il choisit (`cargo xtask measure --screen real --real-screen-consent`).

## 12. Bisection du pas arrière, 3e partie (Tâche 8b, 2026-12-20)

Question : le pas arrière de la campagne du §11 (88c71c1, PERF.STEP.02 p95 135 ms) contre 83 à 89 ms au point le plus calme du §9 (d835363) vient-il d'un commit de la 3e partie (T1 à T7b, de 581ef3c, fin de la 2e partie, à ce21d1a) ? Réponse : **aucun commit en cause**. À charge comparable, 581ef3c et ce21d1a donnent le même pas arrière (écart de +3 à +4 % au p95, sous la résolution du banc), avec le même découpage moteur / page. L'écart avec le §9 suit la charge de la machine pendant les séries, pas le code. Rien n'a été corrigé ; aucun raffinement (2271c30, a8a793c, ae661a0) n'a été lancé, l'écart restant loin du seuil de 15 % fixé pour cela.

### 12.1 Banc

`ulimit -u 10000; timeout 5h cargo xtask nav-bisect 581ef3c ce21d1a 581ef3c ce21d1a` (banc du §9.1, tours de correction compris : 3 tours de 200 pas suivants, 200 précédents à 200 ms, 100 sauts et 200 pas suivants à 200 ms par passage), sous Xvfb, le 2026-12-20 de 17 h 24 à 17 h 56 UTC (séries ; construction des deux commits avant), une passe, aucune reprise. Le banc de la fenêtre (`measure.e2e.ts`) n'a pas changé dans la branche. Charge avant la commande 0,41 ; au lancement des séries 2,73 à 3,93 (comme au §11 : 2,9 à 3,65). Hors appli 0,085 à 0,29 : **pas de série au calme** (plancher 0,045 au §9). Un IDE (PyCharm) travaillait pendant la passe, en plus des processus de l'application, de Xvfb et du pilote du banc : relevé `top` chaque minute (`target/bisect/top-p3a.log`, instantané, donc bruité), il est parmi les 6 premiers processus dans 18 relevés sur 24, à 1 à 1,4 processeur le plus souvent, avec des pointes à 2,2–2,4 et 7,6–8,1 processeurs (17 h 32 et 17 h 45).

### 12.2 Points mesurés

Pas regroupés de chaque passage (600 pas de chaque sorte), p50 / p95 / max (ms) :

| Passage | Heure (UTC) | Pas précédent | Hors appli | Charge au lancement | Pas suivant | Hors appli |
|---|---|---|---|---|---|---|
| 581ef3c (1) | 17 h 24–17 h 32 | 84 / 167 / 346 | 0,11–0,29 | 2,93–3,38 | 53 / 80 / 134 | 0,08–0,15 |
| ce21d1a (1) | 17 h 33–17 h 41 | 78 / 119 / 223 | 0,11–0,14 | 3,32–3,81 | 54 / 85 / 160 | 0,10–0,20 |
| 581ef3c (2) | 17 h 41–17 h 49 | 86 / 141 / 230 | 0,13–0,23 | 3,32–3,70 | 48 / 80 / 144 | 0,09–0,12 |
| ce21d1a (2) | 17 h 49–17 h 56 | 92 / 170 / 380 | 0,18–0,23 | 3,23–3,88 | 56 / 93 / 156 | 0,15–0,22 |

Médiane des p95 des 3 tours, pas précédent : 118, 118, 141 et 170 ms ; pas suivant : 79, 76, 80 et 92 ms.

Pas regroupés des deux passages de chaque commit, p50 / p95 / max (ms), et découpage (médiane des p95 des 6 séries : touche → requête / moteur / page) :

| Série | 581ef3c | ce21d1a | Hors appli 581ef3c / ce21d1a | Découpage 581ef3c | Découpage ce21d1a |
|---|---|---|---|---|---|
| Pas précédent (1 200) | 85 / 152 / 346 | 83 / 150 / 380 | 0,11–0,29 / 0,11–0,23 | 19 / 96 / 45 | 20 / 93 / 45 |
| Pas précédent, séries à moins de 0,15 hors appli (600) | p95 115 | p95 119 | 0,11–0,13 / 0,11–0,14 | — | — |
| Pas suivant (1 200) | 51 / 80 / 144 | 55 / 92 / 160 | 0,09–0,15 / 0,10–0,22 | 9 / 52 / 28 | 10 / 58 / 30 |
| Sauts (600) | 302 / 433 / 540 | 290 / 415 / 484 | 0,12–0,23 / 0,11–0,22 | 59 / 372 / 34 | 61 / 344 / 28 |
| Pas suivant à 200 ms (1 200) | 89 / 158 / 347 | 92 / 159 / 264 | 0,16–0,25 / 0,16–0,26 | 22 / 112 / 48 | 21 / 112 / 50 |

Ramenés à la même part hors appli (0,15 ; pente commune des p95 de chaque série, 56 ms par 0,1 de hors appli pour le pas précédent) : pas précédent 129 ms (581ef3c) contre 134 ms (ce21d1a), +3,8 % ; pas suivant 89 contre 86 (−3,2 %) ; sauts 409 contre 407 (−0,5 %) ; pas suivant à 200 ms 129 contre 120 (−6,7 %). Temps processeur de l'application par série de pas précédents, du même ordre sur les deux commits (moteur 12,9 à 15,9 s contre 12,8 à 14,9 s ; page 41,4 à 50,9 s contre 41,8 à 53,2 s).

### 12.3 Ce que la 3e partie ajoute sur le chemin d'un pas

Lecture du code, sans mesure séparée : rien qui soit lu à chaque pas sur `uhd_big` (une seule vidéo).
- T6 (alignement des vidéos secondaires, `crates/ma-ts/src/align.rs`) : pour la vidéo de référence d'un programme, `TsIndex::aligned` suit le même chemin qu'avant (`frame_of`, `reference_program`, puis `aligned_in`) ; la recherche de jumelle (`pres_idx_of_pts`, borne de multiplexage) ne sert qu'aux vidéos secondaires.
- T7 (heure d'arrivée estimée, schéma 13) : une valeur de plus dans la racine de l'arbre (`RootInfo::TransportStream { arrival }`), lue à l'ouverture, et dans le rapport ; rien dans `request_frame` ni `frame_data`.
- T5 (interface) : l'en-tête du flux lit `frame_data` de l'image 0 une fois par piste, jamais à chaque image ; la clé en ellipse et l'infobulle de la barre d'état ne changent pas le rendu d'un pas.

### 12.4 Conclusion

- Commit fautif : aucun. À charge comparable, ce21d1a reste à +3 à +4 % de 581ef3c au p95 du pas arrière (séries à moins de 0,15 hors appli : 119 contre 115 ms ; ramenés à 0,15 : 134 contre 129 ms), avec le même découpage (moteur 93 contre 96 ms, page 45 contre 45 ms) ; les autres séries ne montrent pas d'écart dans un sens constant.
- Cause du 135 ms du §11 : la charge de la machine pendant les séries. Sous la même charge au lancement (2,7 à 3,9, contre 2,9 à 3,65 au §11), le commit de départ 581ef3c donne lui-même 118 à 141 ms de p95 médian, c'est-à-dire le chiffre du §11. Le temps supplémentaire par rapport au §9 (d835363, hors appli 0,045 : moteur 56 à 58 ms de p95, page 37 à 39) est surtout dans le moteur (93 à 96 ms), et grandit avec la part hors appli (pente de 56 ms par 0,1). La campagne du §11 ne relève pas la part hors appli (`othersBusy` absent de `target/measure/raw/window.json`) : la charge des autres programmes pendant ses séries n'est pas connue.
- Non prouvé : (1) un écart de moins de 10 % entre les deux commits, sous la résolution du banc sous cette charge (p95 des séries de pas précédents d'un même commit de 114 à 226 ms pour 581ef3c, de 116 à 178 ms pour ce21d1a) ; (2) que 581ef3c ou ce21d1a retrouvent au calme (hors appli 0,045) les 83 à 89 ms du §9 : aucune série de ce jour n'est sous 0,085 hors appli. Il faudrait une passe alternée sur un poste sans autre travail ; PERF.STEP.02 au calme reste donc à mesurer.
- Suggestion pour la campagne de livraison (non faite ici, hors du périmètre de la tâche) : relever la part hors appli dans `cargo xtask measure` comme le fait `nav-bisect`, pour qu'un échec de PERF.STEP.02 puisse être rapporté à la charge.
- Résultats bruts : `target/bisect/` (non versionné : `summary.jsonl` lignes 18 à 21, `581ef3c…/run-0`, `run-1`, `ce21d1a…/run-0`, `run-1`, journal `run-p3a.log`, relevé `top-p3a.log`).

## 13. Campagne de livraison de la 0.8.0 sous écran virtuel (2026-12-20)

`cargo xtask measure --screen xvfb` sur fe1a856 (version 0.8.0, copie propre), de 23 h 39 à 23 h 53
heure de Paris, 14 min de séries ; poste partagé chargé (un autre programme jusqu'à 1 à 8 cœurs,
charge 8,7 relevée à la fin). Publication décidée par le porteur le 2026-12-20 malgré les écarts
ci-dessous (option a), la campagne au calme sur l'écran réel étant reportée à un prochain jalon.

| Exigence | Mesure | Seuil | Verdict |
|---|---|---|---|
| PERF.OPEN.01 | 1re image max 389 ms ; 0 échec au-delà de l'index | 2 000 ms | tenue |
| PERF.SEEK.01 | sauts p95 418 ms (680 ms en décodage logiciel, publié) | 500 ms | tenue |
| PERF.STEP.01 | pas suivant p95 75 ms ; à 100 % 88 ms | 100 ms | tenue |
| PERF.STEP.02 | pas précédent p95 **157 ms** ; max 246 ms | 100 ms ; 250 ms | **non tenue** (p95) |
| PERF.XFER.01 | 0,7 Mo par image ; 0 transfert pleine résolution | 4 Mo | tenue |
| PERF.MEM.01 | pic 1 330 Mo | 2 000 Mo | tenue |
| PERF.NET.01 | 1re image 515 ms, sauts p95 627 ms (publiés) ; troncature 0 échec | — | tenue |
| PERF.JOB.01 | réponse p95 35 / 59 ms (matériel) ; **154 / 259 ms** (logiciel, indexation / analyse) ; annulation 140 ms | 100 ms ; 500 ms | **non tenue** (logiciel) |
| RPT.SCALE.01 | affichage 82 ms, fin 64 ms, +110 Mo | 1 000 ms ; 200 Mo | tenue |

Lecture : par rapport au §11, le pas à 100 % passe sous le seuil et la réponse en décodage logiciel
pendant l'analyse se dégrade (178 → 259 ms), sous une charge plus forte ; la bisection du §12
n'impute aucun écart au code de la 3e partie. Statuts inchangés (`validated` pour STEP.02 et JOB.01).
