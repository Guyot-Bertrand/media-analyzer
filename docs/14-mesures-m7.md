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
  - amorçage avant chaque série du navigateur (voir §2.4) : 30 s ;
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

- **Séries navigateur bloquées (5 essais écartés)** : jusqu'ici attribué sans preuve à une capture d'écran manquante (`13-mesures-m6b.md` §6). Cause trouvée : la première touche envoyée sans attente après le saut de départ est **perdue** (reproduit 3 fois sur 3 : `data-pres` reste à 0, une vraie touche envoyée ensuite passe) ; la série attendait alors 30 s par pas, sans message, soit près de 100 min, et le banc avait l'air figé (page répondante, processeur au repos). Ni `requestAnimationFrame` ni les minuteurs n'étaient en cause (sonde : réponses immédiates). Un essai s'est figé à l'image 3 : une touche peut donc aussi se perdre plus tard dans la série (alors désormais signalée par un échec, pas par une attente). Pourquoi la touche est perdue (la page vient de finir ses analyses) n'est pas établi ; le banc l'amorce désormais (touche renvoyée chaque seconde jusqu'au changement d'image : une tentative suffit dans les deux séries publiées) et échoue sur toute image manquée. Les essais écartés sont dans `target/bench/m7/ui/depart/essai-bloque/`.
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
- **Conséquence** : quand les pas s'enchaînent plus vite que les lectures, le panneau saute des images (38 et 34 images montrées sur 50 dans les deux profils), sans jamais en mêler deux.
- **Profil refait après b6d0bcf** (même séance, deux exécutions chacun) : fil occupé 1 845 et 1 835 ms, contre 1 942 et 2 076 ms pour 706f75c. L'écart (2 à 12 %) est de l'ordre du bruit : pas de régression, pas de gain établi. Les campagnes du §3.1 datent d'avant b6d0bcf ; la Tâche 4 remesurera.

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
