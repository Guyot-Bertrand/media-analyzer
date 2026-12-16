# Mesures de M6b : l'interface réelle, dans la fenêtre et dans le navigateur

> Plan : `docs/superpowers/plans/2026-12-16-m6b-application-tauri.md` (Tâche 13). Branche `feat/m6b-tauri`, code à d1deb06 plus le banc de mesure.
> Date : 2026-12-16, de 14 h 36 à 15 h 14 (fenêtre) et de 15 h 25 à 15 h 32 (navigateur), heure de Paris. Suite de `11-mesures-m5.md` (moteur) et `12-revue-m6a.md` (interface sur le vrai moteur, sans mesure).
> Machine de référence : Intel NUC, i7-10710U (12 fils), 31 Gio de RAM, GPU Intel Comet Lake UHD, pilote iHD, Ubuntu 24.04.5, noyau 6.8.0-155, FFmpeg 6.1 (libavcodec 60, feature `ffmpeg6`), WebKitGTK 4.1 2.52.6, Node 24.13.0, Playwright 1.66.0 (Chromium 160).
> Fichiers (corpus généré) : `uhd_big` (TS HEVC Main 10, 3840×2160, 50 i/s, 62 000 images, 4 056 183 096 octets, numéro incrusté modulo 1000), `ts_cbr25` (TS H.264 1280×720, 25 i/s, 250 images, numéro modulo 65 536), `tr_flood` (220 194 messages au rapport), `mpts_long` (TS de 1 h, 6 programmes, 1 598 916 312 octets).
> Mesures sur **disque local, cache de pages chaud** (les quatre fichiers lus avant chaque exécution). Binaires release construits pour la mesure, avec les crochets de test (`--features test-hooks,ma-ffmpeg/ffmpeg6`, dossier `target/measure`), page servie depuis `app/dist`. **Machine de bureau partagée** : le propriétaire s'en sert pendant les séries. Garde : charge sur 1 min < 1,5 avant chaque série (attente par paliers de 10 s, jamais de reprise pour cause de charge). Charge au lancement et à la fin de chaque série : §7. JSON bruts : `target/bench/m6b/ui/` (non versionné, §7).

## Verdict

**L'interface réelle tient la mémoire, le rapport, la cadence du TR 101 290, l'annulation et l'image exacte. Elle ne tient pas les seuils de navigation sur le fichier de mesure.** Le moteur seul les tient (07, 08, 11) : le temps se perd entre le moteur et l'affichage (§2).

- **Pas et sauts sur `uhd_big`** (fichier de mesure, décodage matériel, zoom Ajusté) :
  - fenêtre : pas avant p95 **968 ms**, pas arrière p95 **985 ms** (max 1 413 ms), saut p95 **1 369 ms** ;
  - navigateur : pas avant p95 **532 ms**, pas arrière p95 **502 ms**, saut p95 **709 ms** ;
  - seuils : 100 ms (PERF.STEP.01/02), 250 ms au plus (PERF.STEP.02), 500 ms (PERF.SEEK.01). **Non tenus.**
  - À 100 % (région visible), même ordre : pas avant p95 946 ms.
- **Pas et sauts sur `ts_cbr25`** (H.264 720p) :
  - fenêtre : pas avant p95 **108 ms**, pas arrière p95 89 ms (max 116 ms), saut p95 141 ms ;
  - navigateur : pas avant p95 **60 ms**, pas arrière p95 67 ms, saut p95 110 ms.
- **Image exacte** (NAV.ORACLE.01) : le numéro incrusté, lu dans les pixels du canevas après chaque pas et chaque saut, est le bon **à chaque fois** : 0 erreur sur plus de 2 000 contrôles en H.264 et en HEVC, dans la fenêtre et dans le navigateur.
- **Mémoire** (PERF.MEM.01) : somme des RSS de `media-analyzer`, `WebKitWebProcess` et `WebKitNetworkProcess` de l'exécution :
  - pic pendant le parcours de mesure (ouverture, analyses, 200 pas avant, 200 arrière, 100 sauts) : **1 171 Mio** (1 188 Mio à la 3e exécution) ;
  - pic de toute l'exécution (avec zoom 100 % et lots de vignettes) : **1 449 Mio** ;
  - au repos, 10 min après la dernière action : **1 155 Mio**, **0,08 %** d'un cœur sur la dernière minute.
  - Seuil 2 Go : **tenu**.
- **Rapport de `tr_flood`** (RPT.SCALE.01, 20 ouvertures) : affichage du rapport p95 **106 ms** (max 129 ms), fin du rapport (touche Fin, dernière des 220 194 lignes) p95 **76 ms**. Navigateur : 113 ms et 43 ms. Seuil 1 s : tenu à 220 194 messages ; non mesuré à 5 millions dans l'interface (§3).
- **TR 101 290 partiel** (TS.TR.PARTIAL.01, `uhd_big`, 4 Go) : progression affichée 28 à 31 fois en 8 s d'analyse, intervalle p95 **422 à 470 ms**, max **627 à 927 ms**. Seuil 1 s : **tenu**.
- **Annulation** (`mpts_long`) : du clic sur « Arrêter » au bouton disparu **97 à 299 ms** (5 essais) ; `cancel_job` p50 9 ms, max 62 ms (le chemin `index_complete` sur le fil appelant n'est pas isolé par le banc). Seuils : 100 ms par appel (règle des appels), 500 ms pour l'arrêt (PERF.JOB.01) : tenus.
- **Agrégat de l'arbre sur `mpts_long`** : `report_counts` p95 **35 ms** (max 55 ms), `structure` p95 36 ms.
- **Page du rapport** (`report_page`, `tr_flood`) : p95 **67 ms** (max 188 ms) sur 1 932 appels ; sur `mpts_long`, p95 50 ms.
- **Vignettes au repos** (Tâche 7) : après un lot de vignettes lointaines (10 lots), le premier pas prend p50 **463 ms**, comme un pas ordinaire sur ce fichier (p50 501 ms). Le surcoût du lot (≈ 210 ms en M5, 11 §9) n'apparaît plus au-dessus du pas.

## 1. Banc et protocole

- **Fenêtre** : `app/tests/tauri/measure.e2e.ts`, lancé par `npm run e2e:tauri` avec `MA_MEASURE=1` (WebdriverIO 9, tauri-driver, WebKitWebDriver, Xvfb 21.1.12, écran 1920×1200, fenêtre 1920×1080, dpr 1). Sans la variable, la spec est exclue (`wdio.conf.ts`) ; la CI ne la lance jamais et le scan de traçabilité ne la compte pas (aucun `covers`, fichiers `measure.*` ignorés par `xtask/src/scan_ts.rs`).
- **Navigateur** : `app/tests/bridge/measure.spec.ts`, lancé par `npx playwright test --project=bridge tests/bridge/measure.spec.ts` avec `MA_MEASURE=1` (sinon ignorée par `playwright.config.ts`). Pont `ma-bridge` release, Chromium sans tête de Playwright, 1920×1080.
- **Mesure d'un pas** (`app/tests/bridge/measure.ts`, commun aux deux modes) : la touche est envoyée à la fenêtre par le banc, qui pose ses propres marques `performance` (`ma-bench:<série>:<i>:start/end`) ; l'interface livrée n'en pose aucune. La fin est la première image peinte (`requestAnimationFrame`) après que l'attribut `data-pres` du panneau vidéo a pris la valeur attendue. Le contrôle des pixels (numéro incrusté) est fait **après** la mesure.
- **Séries** :
  - 200 pas avant d'affilée (sans attente entre deux pas) ;
  - 200 pas arrière, un toutes les 200 ms au plus vite, le premier pas après le saut de départ exclu (PERF.STEP.02) ;
  - 100 sauts au hasard (graine fixe `0x6d36`), les 50 premiers publiés à part (`first50`) ;
  - `uhd_big` : départ au quart (pas avant) et à la moitié (pas arrière) du fichier.
- **Durées des appels** (fenêtre) : `window.fetch` enveloppé par le banc. Dans la fenêtre, `invoke` passe par `ipc://localhost/<commande>` et les octets d'image par `frame://localhost/<méthode>`. Le banc note le début et la fin de chaque requête.
- **Mémoire** : `/proc/<pid>/status` (`VmRSS`, `VmHWM`) du processus `media-analyzer` lancé par le pilote et de ses descendants WebKit (arbre des processus de l'exécution, pas les autres instances), échantillonnés toutes les 200 ms ; repos de 10 min, CPU par `/proc/<pid>/stat` sur la dernière minute.

## 2. Pas et sauts

Durées en ms, mesurées dans l'interface (touche → image peinte). « Octets » : arrivée des octets de l'image affichée, depuis la touche. « Valeur » : nouvelle valeur de `data-pres`.

### 2.1 `uhd_big` (HEVC Main 10 2160p50, 4 Go), décodage matériel, zoom Ajusté

| Mode | Série | n | p50 | p95 | p99 | max | valeur p95 | octets p95 |
|---|---|---|---|---|---|---|---|---|
| Fenêtre | pas avant | 200 | 501 | 968 | 1 115 | 1 311 | 943 | 845 |
| Fenêtre | pas arrière (200 ms) | 200 | 527 | 985 | 1 331 | 1 413 | 966 | 930 |
| Fenêtre | sauts | 100 | 907 | 1 369 | 1 751 | 1 808 | 1 261 | 1 255 |
| Fenêtre | pas avant à 100 % | 200 | 541 | 946 | 1 041 | 1 096 | 931 | 842 |
| Fenêtre | pas après un lot de vignettes | 100 | 510 | 968 | 1 076 | 1 103 | — | — |
| Navigateur | pas avant | 200 | 330 | 532 | 558 | 565 | 489 | — |
| Navigateur | pas arrière (200 ms) | 200 | 310 | 502 | 548 | 571 | 475 | — |
| Navigateur | sauts | 100 | 583 | 709 | 759 | 804 | 691 | — |

- 3e exécution dans la fenêtre (§7, diagnostic) : pas avant p95 951 ms, pas arrière p95 956 ms, sauts p95 1 350 ms. Même ordre.
- Sauts, 50 premiers : p95 1 344 ms (fenêtre), 683 ms (navigateur).
- À 100 %, le numéro incrusté n'est pas dans la région visible : pas de contrôle des pixels pour cette série.

### 2.2 `ts_cbr25` (H.264 720p25)

| Mode | Série | n | p50 | p95 | p99 | max | valeur p95 | octets p95 |
|---|---|---|---|---|---|---|---|---|
| Fenêtre | pas avant | 200 | 61 | 108 | 119 | 125 | 99 | 95 |
| Fenêtre | pas arrière (200 ms) | 200 | 28 | 89 | 104 | 116 | 81 | 78 |
| Fenêtre | sauts | 100 | 95 | 141 | 149 | 161 | 130 | 124 |
| Navigateur | pas avant | 200 | 58 | 60 | 61 | 61 | 54 | — |
| Navigateur | pas arrière (200 ms) | 200 | 58 | 67 | 70 | 79 | 55 | — |
| Navigateur | sauts | 100 | 108 | 110 | 112 | 113 | 103 | — |

### 2.3 Où passe le temps (fenêtre, `uhd_big`, pas avant)

Durées des requêtes vues par la page pendant les 200 pas (3e exécution) :

| Requête | Appels (par pas) | p50 | p95 | max |
|---|---|---|---|---|
| `frame://…/frame_pixels` (octets) | 583 (≈ 3) | 166 | 249 | 373 |
| `report_of_frame` | 200 (1) | 181 | 268 | 421 |
| `request_frame` | 599 (3) | 44 | 204 | 422 |
| `frame_data` | 400 (2) | 49 | 235 | 422 |
| `frames_window` | 603 (3) | 42 | 51 | 62 |
| `nav_targets` | 201 (1) | 42 | 51 | 62 |
| `request_thumbnails` | 199 (1) | 42 | 54 | 307 |

- Le moteur seul sert un pas avant en environ 10 ms (p50) et un saut en 260 à 280 ms (p95) sur ce fichier (07 §2, 08 §2, 11 §1).
- Dans l'interface, un pas déclenche environ **14 requêtes** ((583 + 200 + 599 + 400 + 603 + 201 + 199) / 200 ≈ 13,9). Même les plus simples (`nav_targets`, `frames_window`) prennent **≈ 42 ms** chacune pendant une rafale de pas, contre quelques microsecondes dans le moteur (11 §4). C'est l'attente dans la file des appels ou de l'IPC de la fenêtre, pas le calcul.
- `report_of_frame` prend **181 ms** au p50 sur ce fichier (rapport de 4 Go, analyses finies).
- La dernière réponse `frame://…/frame_pixels` avant le changement de valeur arrive p50 331 ms après la touche (en-têtes de la réponse, pas la fin du corps ; ce peut être un préchargement plutôt que l'image affichée). La valeur change ≈ 160 ms plus tard (p50 493 ms). **Estimation, non démontrée** : cet écart comprend la lecture du corps (plusieurs Mio) et, probablement, le traitement des octets dans WebKit (conversion et envoi au canevas WebGL). Le banc ne sépare pas ces deux parts.
- Dans le navigateur (pont WebSocket, Chromium), le même chemin prend 330 ms au p50. L'écart entre les deux modes tient probablement à l'IPC de la fenêtre (`ipc://`, `frame://`) et à WebKit sous Xvfb (WebGL par llvmpipe, §6) ; le banc ne mesure pas chaque part.
- Sur `ts_cbr25` (720p, rapport vide), la même chaîne coûte 60 ms au p50.
- **Pistes pour M7** : le nombre de requêtes par pas (3 `request_frame`, 3 lectures d'octets) ; `report_of_frame` sur le chemin du pas (le différer après l'image) ; la file des appels de la fenêtre (les appels sont-ils servis l'un après l'autre ?) ; un profil du processus WebKit. Le pas se juge à l'image peinte, pas au moteur : tant que ces points ne sont pas repris, PERF.STEP et PERF.SEEK restent hors d'atteinte sur le fichier de mesure.

## 3. Rapport

### 3.1 `tr_flood` (220 194 messages), 20 ouvertures

| Mode | Mesure | n | p50 | p95 | max |
|---|---|---|---|---|---|
| Fenêtre | affichage du rapport (Ctrl+2 masque, Ctrl+2 montre, lignes et total affichés) | 20 | 75 | 106 | 129 |
| Fenêtre | fin du rapport (touche Fin, dernière ligne affichée) | 20 | 55 | 76 | 77 |
| Fenêtre | de l'ouverture au rapport complet (indexation et analyses comprises) | 20 | 2 376 | 2 455 | 2 517 |
| Navigateur | affichage du rapport | 20 | 65 | 113 | 131 |
| Navigateur | fin du rapport | 20 | 30 | 43 | 46 |
| Navigateur | de l'ouverture au rapport complet | 20 | 2 377 | 2 878 | 2 890 |

- Appels pendant ces 20 ouvertures (fenêtre) : `report_page` 1 932 appels, p50 26 ms, p95 **67 ms**, max 188 ms ; `report_counts` 260 appels, p50 13 ms, p95 86 ms, max 120 ms.
- L'affichage par groupes est le défaut ; le banc le retire avant la touche Fin (le panneau remonté reprend l'affichage par groupes).
- **5 millions de messages** : mesuré côté moteur en M2b et M5 (pages en 0,22 à 0,31 ms, +101 Mio de VmHWM, 08 §5, 11 §6) ; la liste de l'interface lit le rapport par pages et ne dépend pas du total. Pas de corpus à 5 M de messages pour l'interface : non mesuré dans la fenêtre (§5).

### 3.2 `mpts_long` : agrégat de l'arbre, annulation

- Ouverture : 396 ms jusqu'au titre.
- Analyse du transport lancée puis arrêtée 5 fois (« Arrêter » 1 s après le lancement) : du clic au bouton disparu **299, 97, 190, 194, 213 ms**.
- `cancel_job` : 5 appels, p50 9 ms, max 62 ms. Le banc attend la fin de l'indexation avant les arrêts ; rien dans les relevés ne montre lequel de ces appels, s'il y en a un, a lâché la dernière garde d'un index complet et exécuté `index_complete` sur le fil appelant (05 « Reports de M6a ») : chemin non isolé par le banc, le maximum de 62 ms reste une borne de l'appel.
- `report_counts` (agrégat de l'arbre et compteurs) : 89 appels, p50 10 ms, p95 **35 ms**, max 55 ms ; `structure` : 56 appels, p50 29 ms, max 37 ms ; `report_page` : 212 appels, p95 50 ms, max 81 ms.

## 4. TR 101 290 partiel, mémoire, repos

### 4.1 Cadence du tableau de bord (`uhd_big`, analyse du transport)

| Exécution | Changements | Intervalle p50 | p95 | max |
|---|---|---|---|---|
| 1 | 28 | 256 | 470 | 627 |
| 2 | 31 | 254 | 422 | 846 |
| 3 | 31 | 254 | 425 | 927 |

Le texte suivi est celui de la progression (« Fichier analysé 9 % 372 Mo sur 3,78 Go ») ; ouverture → index complet 5,6 s, analyses finies 18,4 à 18,5 s.

### 4.2 Mémoire résidente (Mio, `uhd_big`, fenêtre)

| Moment | `media-analyzer` | `WebKitWebProcess` | `WebKitNetworkProcess` | Total |
|---|---|---|---|---|
| Pic du parcours de mesure (exécution 2) | 538 | 585 | 48 | **1 171** |
| Pic du parcours de mesure (exécution 3) | 537 | 603 | 48 | **1 188** |
| Pic de l'exécution (zoom 100 %, vignettes ; exécution 2) | 647 | 755 | 48 | **1 449** |
| VmHWM par processus (exécution 2) | 651 | 757 | 48 | — |
| Repos, 10 min après la dernière action (exécution 2) | 645 | 461 | 48 | **1 155** |

- Au repos (dernière minute) : **0,08 %** d'un cœur pour les trois processus (0,07 % `media-analyzer`, 0,02 % `WebKitWebProcess`).
- Le moteur garde sa mémoire au repos (645 Mio) : caches d'images et base de travail du fichier ouvert. WebKit rend environ 300 Mio.

## 5. Statuts des exigences

| Exigence | Critère | Mesure ou test | Statut |
|---|---|---|---|
| NAV.ORACLE.01 | code attendu à chaque saut et pas, en H.264 et en HEVC, lu aussi dans les pixels de l'application | unité (`ma-ffmpeg`, `ma-decode`, 50 sauts, 20 pas avant et arrière, H.264 et HEVC) ; **e2e en CI**, pixels du canevas de la fenêtre : `video.e2e.ts` (H.264 `ts_cbr25` : 6 sauts, 20 pas avant, 20 pas arrière) et `video-hevc.e2e.ts` (HEVC `hevc_720p_main10` : 5 sauts, 20 pas avant, 20 pas arrière) ; **banc seul (hors CI)** : 50 sauts et plus, `uhd_big` (HEVC 2160p), mode navigateur, plus de 2 000 contrôles sans erreur | `implemented` |
| TS.TR.PARTIAL.01 | mise à jour au moins une fois par seconde sur un TS de 4 Go | niveau ui en CI ; banc : max 627 à 927 ms | `implemented` |
| UI.WELCOME.01 | dépôt sur l'accueil (Tauri) ; récent disparu signalé | ui en CI ; e2e `drop.e2e.ts` (CI, Tâche 5) | `implemented` |
| RPT.SCALE.01 | 5 M de messages : rapport et fin < 1 s, moteur + < 200 Mo | moteur à 5 M (08, 11) ; fenêtre à 220 194 : 106 et 76 ms au p95 | `validated` (pas de mesure à 5 M dans l'interface) |
| PERF.MEM.01 | RSS de l'application < 2 Go pendant le parcours | 1 171 à 1 188 Mio (pic de l'exécution 1 449 Mio) | `validated` : **critère tenu par la mesure**, aucun test e2e en CI (le banc en est exclu) |
| PERF.STEP.01 | pas avant p95 < 100 ms, Ajusté et 100 % | 968 et 946 ms | `validated` : non tenu |
| PERF.STEP.02 | pas arrière p95 < 100 ms, max < 250 ms | p95 985 ms, max 1 413 ms | `validated` : non tenu |
| PERF.SEEK.01 | saut p95 < 500 ms (matériel) | 1 369 ms | `validated` : non tenu |
| PERF.OPEN.01 | 1re image < 2 s à cache froid | non mesuré à froid (cache chaud ici) | `validated` |

- Le schéma des exigences n'a pas de statut `verified` (`draft`, `validated`, `implemented`). Une exigence dont le critère est tenu par une mesure ou un test, et dont chaque niveau listé a un test en CI, passe à `implemented` avec une note datée. Les exigences de niveau e2e mesurées seulement par le banc (hors CI) gardent `validated`, avec la mesure en note (PERF.MEM.01).
- Les seuils non tenus sont inscrits dans 05 (« Reports de M6b »).

## 6. Écarts et limites

- **Xvfb, sans GPU** : la fenêtre tourne sous Xvfb (WebGL de WebKit par llvmpipe, « DRI3 error » au lancement). Le décodage reste matériel (VA-API, « Décodage : matériel »). L'écran du porteur n'a pas servi. Le dessin WebGL d'une image Ajustée par llvmpipe compterait dans l'écart estimé de ≈ 160 ms entre les octets et la valeur (§2.3), pas dans l'arrivée des octets. Sur un vrai écran, cette part devrait baisser ; le gros du temps (requêtes, octets) resterait.
- **Crochets de test** : les binaires mesurés ont la feature `test-hooks` (dépôt simulé `test_drop`, ouverture sans dialogue). Le chemin des pas, des sauts et du rapport est celui du paquet.
- **Cache chaud** : les fichiers sont lus avant chaque exécution. PERF.OPEN.01 (cache froid) n'est pas jugé ici.
- **Chromium contre WebKit** : le navigateur est le Chromium sans tête de Playwright, pas Firefox ; il compare le pont WebSocket à l'IPC de la fenêtre, pas deux usages réels.
- **Navigateur, première série** : deux essais sont restés bloqués dès le premier pas de `ts_cbr25` (charge 0,04, aucun calcul en cours). Une capture d'écran avant la série suffit à les faire passer ; cause non établie. Essais écartés, l'exécution complète est celle publiée.
- **Fenêtre, essais 1 à 4 écartés** : instrumentation (l'`invoke` de Tauri n'est pas remplaçable, le banc enveloppe `fetch`), panneau du rapport remonté par groupes, délai de mocha, deux exécutions simultanées par erreur. Aucun écart pour cause de charge.
- **Fenêtre, exécution 1 coupée** : le délai des requêtes de WebdriverIO (120 s) a coupé la série des 200 pas de `uhd_big` (une série tient dans un seul `execute`). Les séries de `ts_cbr25`, `tr_flood`, `mpts_long` et la cadence du TR partiel de cette exécution sont publiées ; `uhd_big` a été mesuré à nouveau seul (exécution 2, délai relevé), puis une 3e fois pour les durées par requête (§2.3, repos de 1 min seulement).
- **Mode de décodage de l'exécution 2** : `window-part2.json` ne l'enregistre pas (`uhdMode: null`, sans `uhdStatusDecode`) ; le relevé du mode (`measure.e2e.ts`, attente « image affichée ») a été ajouté au banc après cette exécution, et la version commitée du banc n'est donc pas exactement celle qui a produit les chiffres principaux de §2.1 et §4.2. Le décodage matériel est relevé dans l'exécution 1 (`cbrMode`) et dans l'exécution 3 (`window-part3-diag.json`), sur les mêmes binaires et la même machine.
- **Charge** : la garde a attendu 10 à 30 s avant cinq séries publiées (fenêtre 2 : 100 % et vignettes ; navigateur : sauts de `ts_cbr25`, pas arrière et sauts de `uhd_big`, §7). Plusieurs séries ont fini au-dessus de 1,5 (jusqu'à 2,11 dans le navigateur) : charge du banc lui-même (décodage, WebKit, Chromium) et du poste, consignée, sans reprise.
- **Clone de `TsStructure`** (Tâche 11, mesure moteur, `target/bench/m6b/`) : p95 de 1,27 à 3,33 µs pendant l'indexation de `mpts_long`, 0,33 à 0,38 µs après ; pas de passage à `Arc`.

## 7. Machine, séries et fichiers bruts

Fichiers dans `target/bench/m6b/ui/` (non versionné) : `run.sh` (lancement, cache chaud, variables), `machine.log` (charge et `top` avant chaque exécution, notes), `window-part1.json`, `window-part2.json`, `window-part3-diag.json` (et leurs `.log`), `browser.json` et `browser.log`, essais écartés `window-try1` à `window-try4`.

| Série | Lancement (charge 1 min) | Attente | Fin |
|---|---|---|---|
| Fenêtre 1 : `ts_cbr25` pas avant / arrière / sauts | 0,70 / 0,90 / 0,80 | 0 | 0,90 / 0,80 / 1,00 |
| Fenêtre 1 : `tr_flood` rapport | 1,00 | 0 | 1,40 |
| Fenêtre 1 : `mpts_long` arbre et annulation | 1,40 | 0 | 1,60 |
| Fenêtre 2 : `uhd_big` pas avant / arrière / sauts | 1,16 / 1,49 / 1,39 | 0 | 1,49 / 1,39 / 1,52 |
| Fenêtre 2 : `uhd_big` 100 % / vignettes | 1,32 / 1,49 | 10 s / 10 s | 1,76 / 1,49 |
| Fenêtre 3 : `uhd_big` pas avant / arrière / sauts | 1,10 / 1,40 / 1,40 | 0 | 1,40 / 1,40 / 1,30 |
| Navigateur : `ts_cbr25` pas avant / arrière / sauts | 0,67 / 0,72 / 1,31 | 0 / 0 / 10 s | 0,72 / 1,55 / 1,18 |
| Navigateur : `tr_flood` rapport | 1,18 | 0 | 1,45 |
| Navigateur : `uhd_big` pas avant / arrière / sauts | 1,48 / 1,28 / 1,43 | 0 / 30 s / 10 s | 2,11 / 1,51 / 1,21 |

Précision des charges : au centième pour les lignes « Fenêtre 2 » et « Navigateur », au dixième pour les lignes « Fenêtre 1 » et « Fenêtre 3 » (le zéro final n'y est pas une précision : « 0,70 » vaut 0,7).

Relancer : construire les deux binaires (`cargo build --release -p ma-app --features test-hooks,ma-ffmpeg/ffmpeg6 --target-dir target/measure`, idem `-p ma-bridge`), `npm run build` dans `app/`, puis `MA_MEASURE=1 MA_E2E_BIN=… MA_E2E_STATIC=app/dist npm run e2e:tauri` (fenêtre ; `MA_MEASURE_GREP=uhd_big` pour une partie, `MA_MEASURE_REST_S` pour un repos plus court) et `MA_MEASURE=1 MA_BRIDGE_BIN=… npx playwright test --project=bridge tests/bridge/measure.spec.ts` (navigateur).
