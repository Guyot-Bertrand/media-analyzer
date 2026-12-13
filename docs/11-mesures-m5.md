# Mesures de M5 : moteur applicatif (`ma-engine`)

> Plan : `docs/superpowers/plans/2026-12-06-mvp-m5-moteur-applicatif.md` (Tâche 21). Branche `mvp/m5-moteur-applicatif`.
> Date : du 2026-12-12 à 10 h 16 au 2026-12-13 à 2 h 01 (séries, réglage et remesures, §11). Suite de `10-mesures-m4.md`.
> Machine de référence : Intel NUC, i7-10710U (12 fils), 31 Gio de RAM (18 à 24 Gio disponibles, les deux fichiers tiennent dans le cache de pages), GPU Intel Comet Lake UHD, pilote iHD, Ubuntu 24.04, FFmpeg 6.1 (libavcodec 60, feature `ffmpeg6`).
> Fichiers : `uhd_big` (TS HEVC Main 10, 3840×2160, 50 i/s, 62 000 images, 4 056 183 096 octets, SPTS) et `mpts_long` (TS de 1 h, 6 programmes H.264 + MPEG-1 Layer II + AC-3, 1 598 916 312 octets), comme en 08 à 10.
> Mesures sur **disque local, cache de pages chaud** (chaque fichier lu une fois avant sa série, sauf §8), base de travail dans `target/work` (même disque), par l'**API publique d'`Engine`** (`session_bench`, nouveau). **Machine de bureau partagée** : le propriétaire s'en sert pendant les séries (Firefox, Thunderbird, IDE, processus Java). Garde : charge sur 1 min < 1,5 avant chaque exécution. Les valeurs absolues sont donc plus bruitées qu'en 09 et 10. Les rapports `loop`/`never`, mesurés en paires alternées, restent comparables. Charge de lancement de chaque série et incidents de la garde : §11. JSON bruts : `target/bench/m5/` (non versionné, §11).

## Verdict

**M5 est implémenté. Le critère de fin, D8 en VA-API, est atteint** après deux corrections du moteur décidées par le contrôleur (§1) : la barrière de navigation vaut aussi en décodage matériel (9d1e48b), et chaque passe de fond garde un plancher de progression (b8ea889, réglé en b00ec4e).

- **D8 en VA-API** (§1, `uhd_big`, 6 + 6 exécutions appariées) :
  - **avant** : pas avant p90 **×1,18** (critère non atteint) ;
  - **après**, face à la passe de transport : tous les rapports entre **0,942 et 1,017**, pas avant lents 10 contre 11 ;
  - **après**, face à la passe de syntaxe seule (§1.9, demandé à la revue) : rapports entre **1,007 et 1,064**, pas avant lents 3 contre 0 (tous dans une exécution).
  - **Cause** (profil borné) : les passes de fond relisaient le fichier à ≈ 600 Mio/s sur la mémoire que partagent le processeur et le GPU intégré.
- **Plancher des passes de fond** (§1.6, §1.7) : avec la seule barrière en matériel, la passe de syntaxe **gelait** sous navigation continue (0,6 Mio/s). Le même défaut existait en logiciel depuis la barrière de M5 (Tâche 10). Avec le plancher (32 Mio ou 100 ms de lecture libre après chaque attente), sous navigation continue :
  - VA-API : transport 106 Mio/s, syntaxe 173 à 179 Mio/s ;
  - logiciel : transport 146 à 147 Mio/s, syntaxe 194 à 198 Mio/s ;
  - soit environ le quart du débit au repos.
  - Annulation en pleine navigation : **26 à 100 ms**.
- **Logiciel** (§2, publié, non bloquant) : pas avant p90 **×1,139**, p99 ×1,124, pas arrière p90 ×1,143, 48 pas avant lents contre 25. C'est mieux que 09 sans barrière (×1,24, ×1,26, pas lents ×10), mais moins bien que la barrière sans plancher (≤ 1,022, au prix du gel des passes). **Compromis voulu** (contrôleur), inscrit dans 05 pour M6 (e2e).
- **Régression des bancs passés par le moteur** (§3) :
  - face à `engine_bench`, navigation et 1re image ≤ ×1,10 sur `uhd_big` ; sur `mpts_long`, deux rapports au-dessus (pas arrière p90 ×3,95, 0,36 contre 0,09 ms ; pas avant p99 ×1,101), de moins d'une demi-milliseconde : **négligeables** (décision du contrôleur, §10), inscrits dans 05 pour information ;
  - **indexation ×1,108 face à `index_bench`** sur `uhd_big` (fin vue par l'événement), au-dessus de 1,10 : **écart accepté** (contrôleur), +11 % de CPU dans le fil d'indexation sans cause localisée, inscrit dans 05 (M6) ;
  - `session()` coûte environ 3 ms de CPU par appel pendant l'indexation ;
  - VmHWM 64 Mio sans décodeur, 130 Mio avec : sous 200 Mo.
- **Ordonnanceur et événements** (§4) : `nav_targets` p99 **2 à 5 µs**, `report_counts` p99 **22 à 44 µs** ; **8** événements en attente au plus, aucun `Resync`.
- **Annulation** (§5) : **9 à 49 ms** sur 24 exécutions (index, transport, syntaxe, export), **26 à 100 ms** en pleine navigation ; seuil 500 ms.
- **Rapport à 5 M de messages** (§6) :
  - page du milieu **par rang** : **0,22 à 0,31 ms** (65 à 79 ms en 09, par `OFFSET`) ;
  - sous un filtre de gravité (2,5 M de lignes, `OFFSET`) : 33 à 34 ms ;
  - export CSV 7,8 à 8,0 s (+19,3 Mio de VmHWM), texte 9,0 à 9,1 s (+0,4 Mio).
- **Connexion des analyses** (§7) : la sonde, désormais sur la voie `Query`, ne ralentit plus la réanalyse que de **×1,02** (`mpts_long`) et **×1,05** (`uhd_big`), contre ×6,6 en 09. L'hypothèse de 09 (voies séparées) est confirmée.
- **Contrôle de syntaxe à froid** (§8) : `uhd_big` 5,2 s (4,2 s à chaud), `mpts_long` 10,0 s (2,9 s à chaud). NFS non monté : réinscrit (Tâche 22).
- **Ajouts du contrôleur** (§9) :
  - pire cas de `nav_targets` : 151 ms à `MAX_NAV_SCAN = 2^20`, **37,8 ms à 2^18** (0c08ad5) ;
  - D14 : le candidat n'apporte rien, le défaut est gardé ;
  - **vignettes** : chaque lot de vignettes lointaines coûte un pas avant d'environ **210 ms** (au-delà des 100 ms de PERF.STEP). Il faudrait un 2e décodeur : reporté en M6.

## 1. D8 en VA-API

### 1.1 Protocole

```
cargo build --release -p ma-engine --example session_bench --features ma-ffmpeg/ffmpeg6
MA_WORK_DIR=target/work session_bench --file uhd_big.ts --mode auto --view fit:1920x1080 \
    --analysis loop|never --json <out>
```

- **`session_bench`** (Tâche 21) : c'est le scénario d'`engine_bench --progressive`, passé par l'API publique d'`Engine`.
  - Scénario : 1re image, fin de l'indexation, 100 sauts de même graine, 200 pas avant depuis `total / 4`, 200 pas arrière depuis `total / 2`. Le 1er pas de chaque sens est compté à part.
  - Appels : `open`, `request_frame`, puis `wait_frame` rappelé tant qu'il rend `None` (chaque appel attend au plus `QUERY_BUDGET`). Un pas dure de `request_frame` à la réception du descripteur.
  - Contrôle : le numéro incrusté de chaque image est lu dans ses pixels (`frame_pixels`), hors de la durée mesurée. Le banc s'arrête au premier écart ; il n'y en a eu aucun.
- **`loop`** : lancement automatique (`analysis.launch = auto` ; en VA-API, la 1re passe part à la fin de l'indexation). Ensuite `start_analysis` est relancé dès qu'une passe finit, pendant tous les scénarios. Chaque pas note la passe en cours (`phase`).
- **`never`** : `OnDemand`, aucune passe n'est lancée.
- **Séries** : paires dans l'ordre du plan (`loop, never, never, loop, loop, never`), deux fois, soit 6 + 6.
- **Critère** : pour le saut p95, le pas avant p90 et p99, le pas arrière p90 et p99, médiane `loop` / médiane `never` ≤ 1,10, ou au plus un pas lent (> 15 ms) de plus.

### 1.2 Avant correction (c6c1e87)

`d8/auto-*` puis `d8b/auto-*` : 3 + 3 chacune, même code (seul le relevé de `phase` a été ajouté entre les deux), charge au lancement 0,74 à 0,99. Médianes des 6 exécutions de chaque côté (`d8c/summary-auto.txt`, partie « avant ») :

| Mesure | `loop` | `never` | Rapport |
|---|---|---|---|
| Saut p95 | 286,9 | 275,6 | 1,041 |
| Pas avant p90 | 13,54 | 11,43 | **1,185** |
| Pas avant p99 | 17,03 | 15,55 | 1,095 |
| Pas arrière p90 | 10,72 | 10,35 | 1,036 |
| Pas arrière p99 | 351,2 | 354,9 | 0,990 |
| Pas avant > 15 ms (somme) | 65 (2, 1, 15, 23, 1, 23) | 39 (0, 8, 0, 0, 2, 29) | +26 |
| Pas arrière > 15 ms (somme) | 67 | 76 | −9 |

- **Critère non atteint** : pas avant p90 ×1,18 (×1,14 dans `d8`, ×1,28 dans `d8b`).
- Le pas avant p50 passe d'environ 10,0 à 10,3–11,1 ms. Le nombre de pas lents varie fortement d'une exécution à l'autre, des deux côtés (bimodal).
- Tous les pas `loop` tombent dans la passe de transport. Dans chaque exécution, une passe de transport et une passe de syntaxe finissent.

### 1.3 Profil borné (cause)

`perf` est inutilisable sans droits (`perf_event_paranoid = 4`). J'ai donc profilé une exécution `loop` et une `never` avec `top -H` (toutes les 0,5 s), `vmstat 1` et `/proc/pressure/{cpu,memory,io}` (`prof/`) :

| | `loop` | `never` |
|---|---|---|
| CPU total du processus (moyenne / max, sur 1 200 %) | 113 % / 174 % | 34 % / 154 % |
| `ma-tr` / `ma-synt…` (passes de fond) | 56,8 % / 20,2 % | — |
| `ma-deco…` (décodeur VA-API) / `ma-fram…` | 13,8 % / 0,8 % | 12,5 % / 0,9 % |
| `vmstat` : us / sy / id / wa | 9,2 / 2,4 / 76,3 / 5,0 | 3,5 / 1,2 / 82,9 / 5,1 |
| Pression d'E/S (avg10 max) | 9,54 | 8,27 |

- Ni le processeur (113 % sur 1 200 %) ni les E/S (pression semblable) ne saturent.
- Les passes de fond lisent le fichier dans le cache de pages (≈ 600 Mio/s) pendant que le GPU intégré décode, et tous deux partagent la même mémoire.
- Une barrière qui retient ces lectures pendant la navigation peut donc agir. C'est la correction décidée par le contrôleur (option C, puis A).

### 1.4 Corrections du moteur

1. **9d1e48b** : la barrière de D5 retient les lectures de fond pendant une navigation **en décodage matériel comme logiciel**. `NavGate` ne connaît plus le mode de décodage. Test du moteur : en matériel, une lecture de fond attend pendant une demande d'image.
2. **b8ea889** : **plancher de progression** par lecteur partagé du média (raison : §1.6). Un même lecteur enveloppé sert les passes transport, syntaxe et syntaxe de fond du média : le plancher vaut par média, pas par passe, et ces passes se partagent sa fenêtre libre.
   - Règle : après chaque attente à la barrière, une fenêtre libre jusqu'à `FREE_BYTES` lus ou `FREE_TIME` écoulé (le premier des deux atteint).
   - Le compte se fait au volume lu, pas au nombre d'appels : des lectures de 64 Kio et de 1 Mio sont traitées de même.
   - Tests :
     - plancher par période sous navigation continue, identique pour les deux tailles de lecture ;
     - fin de la fenêtre à sa durée ;
     - aucune attente hors navigation.
3. **b00ec4e** : `FREE_BYTES` = **32 Mio**, `FREE_TIME` = **100 ms** (réglage : §1.7).

### 1.5 Barrière en matériel sans plancher (9d1e48b, historique)

`d8c/auto-*`, 6 + 6, charge au lancement 0,48 à 0,98 (`d8c/summary-auto.txt`) :

| Mesure | `loop` | `never` | Rapport |
|---|---|---|---|
| Saut p95 | 271,6 | 275,0 | 0,987 |
| Pas avant p90 | 12,13 | 12,51 | 0,969 |
| Pas avant p99 | 14,54 | 16,05 | 0,906 |
| Pas arrière p90 | 10,34 | 11,12 | 0,930 |
| Pas arrière p99 | 338,4 | 347,2 | 0,975 |
| Pas avant > 15 ms | 88 (5, 0, 0, 2, **80**, 1) ; médiane 1,5 | 36 (12, 0, 3, 2, 16, 3) ; médiane 3 | — |
| Pas arrière > 15 ms | 79 (12, 11, 11, 11, 23, 11) | 82 (12, 12, 11, 11, 25, 11) | — |

- **Paire 5 dégradée, gardée.** 80 des 88 pas avant lents de `loop` sont dans `auto-loop-5`, et `auto-never-5` est dégradée elle aussi (16 pas lents, pas arrière p99 470 ms).
  - Dans `machine.log` : Thunderbird à 85 % de CPU après `never-5` (11 h 38 min 12 s), un processus `Isolate` de Firefox à 111 % après `loop-5` (11 h 39 min 10 s), charge sur 1 min de 1,59 en fin d'exécution.
  - La somme brute des pas lents (88 contre 36) vient de cette paire.
- Sans plancher, la passe lancée automatiquement ne finit jamais pendant la navigation (`launched_by_loop` 0) : la passe de syntaxe gèle (§1.6).

### 1.6 Coût de la barrière pour les passes de fond

```
session_bench --file uhd_big.ts --mode auto|sw --passes nav|idle [--pass-window <s>] --json <out>
```

- **Déroulé** : index complet, puis passe de transport (TR 101 290 et débits), puis passe de syntaxe. Elles sont lancées par `start_analysis` l'une après l'autre. Chacune court au plus 90 s, puis est annulée.
- **`nav`** : un fil enchaîne les pas avant depuis `total / 4` pendant toute la mesure, si bien que la barrière est tenue en permanence. Chaque pas compte au moins 10 ms, ce qui dépasse le pas à pas réel, et `NAV_HOLD` (150 ms) garde la barrière tenue entre deux pas dès 7 pas par seconde.
- **`idle`** : aucune image demandée.
- **`session_bench_pre`** : c6c1e87 avec les ajouts de banc (worktree). En VA-API, il n'a pas de barrière ; en logiciel, il a la barrière sans plancher.

| Code | Mode | Situation | Transport | Syntaxe | Pas pendant les passes (p90) |
|---|---|---|---|---|---|
| c6c1e87 | VA-API | repos | 6,3–10,3 s (377–619 Mio/s) | 5,0–5,4 s (723–782 Mio/s) | — |
| c6c1e87 | VA-API | navigation | 12,4–19,6 s (197–311 Mio/s) | 6,7–9,1 s (425–576 Mio/s) | 12,4–30,4 ms |
| 9d1e48b | VA-API | navigation | **non finie** en 90 s : 3,1 Gio (34,5–34,7 Mio/s) | **non finie** : 55 Mio (**0,6 Mio/s**) | 13,8–14,0 ms |
| b00ec4e | VA-API | repos | 5,6–8,6 s (448–692 Mio/s) | 4,6–6,0 s (642–848 Mio/s) | — |
| b00ec4e | VA-API | navigation | **36,3–36,6 s (106 Mio/s)** | **21,6–22,4 s (173–179 Mio/s)** | 30,6–30,8 ms |
| c6c1e87 | logiciel | repos | 5,7–6,4 s (604–675 Mio/s) | 4,8–4,9 s (787–800 Mio/s) | — |
| c6c1e87 | logiciel | navigation | **non finie** : 3,1 Gio (34,2–34,3 Mio/s) | **non finie** : 55 Mio (**0,6 Mio/s**) | 13,3–13,4 ms |
| b00ec4e | logiciel | repos | 6,0 s (641 Mio/s) | 4,7–4,9 s (790–818 Mio/s) | — |
| b00ec4e | logiciel | navigation | **26,3–26,4 s (146–147 Mio/s)** | **19,6–19,9 s (194–198 Mio/s)** | 12,9–13,0 ms |

Sources : `passes/summary.txt` (9d1e48b, charge 0,92 à 0,99) et `passesf/summary.txt` (c6c1e87 et b00ec4e, 2 + 2 par mode, charge 0,27 à 0,99).

- **Défaut corrigé.** Sans plancher, la passe de syntaxe, qui lit par petits blocs (≈ 64 Kio, chacun retenu jusqu'à `MAX_YIELD`), **ne progresse presque plus** tant que l'utilisateur enchaîne les pas. Avec la barrière en matériel, cela vaut dans les deux modes ; en logiciel, c'était déjà le cas depuis la barrière de la Tâche 10.
- **Avec le plancher**, sous navigation continue, la passe de transport garde 17 à 24 % de son débit au repos en VA-API et 23 % en logiciel, la syntaxe 21 à 28 % et 24 %. Les deux passes de `uhd_big` finissent en moins d'une minute.
- **Bruit des mesures VA-API.** Les exécutions VA-API de `passesf` (21 h 17 à 0 h 12) tombent pendant une période où, même sans analyse, le pas avant p90 valait 23 à 25 ms au lieu de 11 (`floor/never-a`, `floor/never-b`). La cause probable est un processus `Isolate` de Firefox à environ 33 % en continu, qui utilisait aussi le GPU. Les pas des colonnes VA-API « navigation » (27,8 à 30,8 ms, avant comme après) en portent la trace. Les débits restent comparables entre eux.
- **Annulation en pleine navigation** (`cancelnav/summary.txt`, b00ec4e, `--pass-window 5`, 2 exécutions par mode, charge 0,38 à 1,34) : passes annulées en **26 à 100 ms** (VA-API 26 à 100, logiciel 44 à 97). `cancel_job` rend la main en moins de 0,01 ms. Avec 9d1e48b : 36 à 66 ms. Toutes sous 500 ms.

### 1.7 Réglage du plancher

`floor/`, b8ea889 avec le crochet de banc `TestHooks::gate_free` (`session_bench --gate-free <Mio>:<ms>`, feature `bench`). Une passe sous navigation continue et une exécution D8 `loop` par candidat, plus une exécution `never` au début et une à la fin. Charge au lancement 0,76 à 0,99, après 8 510 s d'attente (processus Java du propriétaire). Le pas avant p90 valait 23 à 25 ms même en `never` : voir la remarque de bruit au §1.6.

| Candidat | Transport sous navigation | Syntaxe sous navigation | Part du repos (≈ 610 / 780 Mio/s) | D8 `loop` : pas avant p90 / p99 | Pas avant lents |
|---|---|---|---|---|---|
| 8 Mio / 50 ms | 69,8 s (55 Mio/s) | 59,4 s (65 Mio/s) | 9 % / 8 % | 25,40 / 29,10 | 44 |
| 16 Mio / 50 ms | 50,1 s (77 Mio/s) | 34,3 s (113 Mio/s) | 13 % / 14 % | 25,50 / 29,08 | 47 |
| 32 Mio / 50 ms | 48,1 s (80 Mio/s) | 23,5 s (165 Mio/s) | 13 % / 21 % | 25,49 / 30,67 | 51 |
| **32 Mio / 100 ms** | 30,1 s (128 Mio/s) | 19,4 s (199 Mio/s) | **21 % / 25 %** | 26,23 / 33,83 | 49 |
| `never` (début / fin) | — | — | — | 22,85 / 28,97 et 24,90 / 27,98 | 46 et 42 |

- À une exécution, l'effet sur les pas de navigation ne se distingue pas d'un candidat à l'autre.
- Seul 32 Mio / 100 ms approche la cible du contrôleur (25 à 30 % du débit au repos). Je l'ai retenu (b00ec4e) et la D8 a été remesurée avec cette valeur (§1.8).

### 1.8 Résultat final (b00ec4e)

`d8f/auto-*`, 6 + 6 dans l'ordre du plan, de 0 h 38 à 0 h 46, charge au lancement 0,89 à 0,99 (`d8f/summary-auto.txt`) :

| Mesure | `loop` | `never` | Rapport |
|---|---|---|---|
| Saut p95 | 273,6 | 274,6 | **0,996** |
| Pas avant p90 | 11,45 | 11,25 | **1,017** |
| Pas avant p99 | 14,30 | 15,18 | **0,942** |
| Pas arrière p90 | 10,17 | 10,56 | **0,964** |
| Pas arrière p99 | 342,4 | 346,1 | **0,989** |
| Pas avant > 15 ms | 10 (0, 4, 3, 1, 0, 2) | 11 (3, 1, 2, 2, 1, 2) | −1 |
| Pas arrière > 15 ms | 68 | 71 | −3 |
| 1re image (pour mémoire) | 177,1 | 180,1 | 0,983 |
| Indexation (pour mémoire) | 5 003 | 5 022 | 0,996 |
| RSS max (pour mémoire) | 403 Mio | 398 Mio | — |

- **D8 en VA-API atteint** (critère de fin de M5) : les cinq rapports sont entre 0,942 et 1,017, et il y a moins de pas lents avec analyses que sans.
- Tous les pas `loop` tombent dans la passe de transport. Lancée à la fin de l'indexation, celle-ci progresse à environ 106 Mio/s sous navigation et ne finit pas pendant les 30 s de scénarios (`launched_by_loop` 0). Aucun pas n'est donc apparié face à la passe de syntaxe : c'est l'objet de §1.9.
- Aucun repli logiciel ; mode réel VA-API dans les 12 exécutions.

### 1.9 D8 en VA-API face à la passe de syntaxe seule

Demandé par le contrôleur à la revue de la Tâche 21 : en §1.8, la boucle ne passe jamais la passe de transport. Ici, `--analysis loop-syntax` (ajout de banc) : politique `OnDemand`, `start_analysis([Syntax])` dès l'ouverture, relancé dès qu'il finit ; aucune passe de transport. Code du moteur : celui de b00ec4e et 0c08ad5 (barrière et plancher inchangés ; binaire `bin/session_bench_ls`). `d8s/auto-*`, `uhd_big`, 6 + 6 dans l'ordre du plan, garde < 1,5, le 13/12 de 2 h 30 à 2 h 35, charge au lancement **0,31 à 1,15**, aucune attente (`d8s/summary-auto.txt`) :

| Mesure | `loop-syntax` | `never` | Rapport |
|---|---|---|---|
| Saut p95 | 251,9 | 250,1 | **1,007** |
| Pas avant p90 | 10,10 | 9,97 | **1,013** |
| Pas avant p99 | 11,29 | 10,60 | **1,064** |
| Pas arrière p90 | 9,49 | 9,34 | **1,016** |
| Pas arrière p99 | 314,4 | 309,9 | **1,015** |
| Pas avant > 15 ms | 3 (3, 0, 0, 0, 0, 0) | 0 | +3 |
| Pas arrière > 15 ms | 61 | 63 | −2 |
| 1re image (pour mémoire) | 174,0 | 172,4 | 1,009 |
| Indexation (pour mémoire) | 4 318 | 4 199 | 1,028 |

- **D8 en VA-API atteint aussi face à la syntaxe** : les cinq rapports sont entre 1,007 et 1,064, sous 1,10.
- **Phase des pas** : 2 998 des 3 000 demandes mesurées (sauts et pas) des exécutions `loop-syntax` tombent pendant la passe de syntaxe (les deux autres entre deux relances). Le contrôle finit une fois par exécution et il est relancé (`launched_by_loop` 2, `SyntaxCheck:Done` 1 dans chacune).
- Les trois pas avant lents sont tous dans l'exécution 1, lancée à la charge la plus haute (1,15) ; leur pire valeur est 15,1 ms (p99 de l'exécution), loin des 100 ms de PERF.STEP.
- Aucun repli logiciel ; mode réel VA-API dans les 12 exécutions.

## 2. Logiciel et barrière

`d8f/sw-*` (b00ec4e), 6 + 6 dans l'ordre du plan, de 0 h 51 à 1 h 38, charge au lancement **0,16 à 0,62** (série calme ; `d8f/summary-sw.txt`) :

| Mesure | `loop` | `never` | Rapport | 09 §2.2 (sans barrière) | c6c1e87 (barrière sans plancher, `d8/sw`, 3 + 3) |
|---|---|---|---|---|---|
| Saut p95 | 562,5 | 526,0 | 1,069 | 1,05 | 1,002 |
| Pas avant p90 | 13,39 | 11,75 | **1,139** | 1,24 | 1,022 |
| Pas avant p99 | 16,17 | 14,39 | **1,124** | 1,26 | 0,934 |
| Pas arrière p90 | 20,72 | 18,13 | **1,143** | 1,08 | 1,016 |
| Pas arrière p99 | 491,2 | 480,3 | 1,023 | 1,05 | 1,012 |
| Pas avant > 15 ms | 48 (18, 10, 1, 16, 2, 1) | 25 (13, 10, 1, 0, 1, 0) | +23 | ×10 | 3 contre 4 |
| Pas arrière > 15 ms | 131 | 135 | −4 | 1,06 | 61 contre 59 |

- **Critère de 1,10 dépassé en logiciel** (publié, non bloquant, plan étape 3) : pas avant p90 et p99, pas arrière p90.
- **Compromis voulu** (contrôleur) :
  - sans plancher, la barrière supprimait la dégradation (≤ 1,022), mais au prix du gel des passes (§1.6) ;
  - le plancher rend au fond environ le quart de son débit pendant la navigation, et le décodeur logiciel le paie ;
  - le résultat reste en deçà de 09 sans barrière (×1,24 et ×1,26, pas lents ×10).
- Les valeurs absolues restent loin de PERF.STEP : pas avant p99 de 16,2 ms pour un seuil de 100 ms.
- Une passe de transport finit dans chaque exécution `loop`.
- **Report** : inscrit dans 05 pour M6 (e2e) (Tâche 22). Piste, sans engagement : un plancher plus petit en logiciel seulement (la barrière connaîtrait de nouveau le mode).
- `d8c/sw-*` (9d1e48b) n'est pas interprété ici : c'est un code intermédiaire, et ses exécutions 2 à 6 ont tourné sur une machine chargée (§11).

## 3. Régression des bancs passés par le moteur

`reg/` : code c6c1e87, aucune navigation pendant une passe de fond (la barrière n'intervient pas). De 11 h 00 à 11 h 07, charge au lancement 0,47 à 0,99. 5 exécutions alternées par fichier (`reg/summary.txt`) :
- `session_bench --analysis never` contre `engine_bench --progressive --analysis off --dwell-ms 0` (même mode VA-API, même vue) ;
- `index_ms` de `session_bench` contre `index_bench --syntax index`.

| Mesure (médianes, ms) | `uhd_big` session | engine | Rapport | `mpts_long` session | engine | Rapport |
|---|---|---|---|---|---|---|
| 1re image | 175,7 | 196,4 | 0,895 | 129,3 | 134,2 | 0,964 |
| Saut p95 | 260,7 | 259,8 | 1,004 | 4,83 | 4,65 | 1,038 |
| Pas avant p90 | 10,51 | 10,61 | 0,991 | 0,28 | 0,26 | 1,057 |
| Pas avant p99 | 11,02 | 11,09 | 0,994 | 0,37 | 0,34 | 1,101 |
| Pas arrière p90 | 9,78 | 9,30 | 1,053 | 0,36 | 0,09 | 3,950 |
| Pas arrière p99 | 325,0 | 364,7 | 0,891 | 4,45 | 6,48 | 0,687 |
| Pas avant / arrière > 15 ms (sommes) | 0 / 55 | 0 / 51 | — | 0 / 0 | 0 / 0 | — |
| Indexation, face à `engine_bench` | 4 625 | 4 407 | 1,049 | 4 383 | 4 313 | 1,016 |
| Indexation, face à `index_bench` (relecture de `session()` toutes les 1 ms) | 4 625 | 3 823 | 1,210 | 4 383 | 4 160 | 1,054 |

- **Navigation et 1re image** : tous les rapports sont ≤ 1,10 sur `uhd_big`. Sur `mpts_long`, deux rapports dépassent : pas arrière p90 ×3,95 (0,36 contre 0,09 ms) et pas avant p99 ×1,101 (0,37 contre 0,34 ms). C'est **négligeable en absolu** (moins d'une demi-milliseconde) : aucune action, **décision du contrôleur** (§10), écart inscrit dans 05 pour information (Tâche 22).
- **Indexation face à `index_bench`.** Diagnostic `idx/` (b00ec4e, `uhd_big`, 5 exécutions alternées par configuration, de 1 h 39 à 1 h 41, charge 0,77 à 1,38 ; `idx/summary.txt`) :

| Configuration | `index_ms` (médiane, exécutions) | Rapport à `index_bench` |
|---|---|---|
| `index_bench --syntax index` | **3 899** (3 890 ; 3 889 ; 3 920 ; 3 899 ; 3 940) | — |
| `session_bench --index-only`, fin vue par l'`Event::Job` final (relecture toutes les 50 ms) | **4 321** (4 319 ; 4 321 ; 4 371 ; 4 370 ; 4 320) | **1,108** |
| idem, fin vue par `session()` relu toutes les 50 ms | 4 357 | 1,118 |
| idem, `session()` relu toutes les 1 ms (artefact de mesure) | 4 651 (fin par l'événement : 4 670) | 1,193 (1,198) |

  - **Chiffre principal : ×1,108**, fin de l'indexation vue par l'événement. Il est au-dessus de 1,10 : **écart accepté** par le contrôleur et inscrit dans 05 pour M6 (Tâche 22).
  - **Profil de fils** (`prof-idx/`, `top -H` toutes les 0,2 s, une exécution de chaque) : le fil `ma-index` consomme 3,96 s de CPU par le moteur contre 3,57 s dans `index_bench`, soit **+11 % dans le fil d'indexation lui-même** (chemin `ma-open` et moteur). Sans `perf`, la cause n'est pas localisée. Un profil `perf` est à faire quand les droits seront disponibles (M6).
  - **Coût de `session()` pendant l'indexation** : le fil du banc consomme 0,24 s de CPU pour environ 84 appels, soit **environ 3 ms de CPU par appel**. Relu toutes les 1 ms, il ralentit l'indexation de 7 points. L'interface doit suivre les événements, pas relire `session()` en boucle (05, M6).
- **PERF.INDEX.02** : VmHWM à la fin de l'indexation de **129,3 à 130,2 Mio** avec la 1re image (décodeur VA-API ouvert), de **63,5 à 64,1 Mio** sans image demandée (`--index-only`, `reg/` et `idx/`), sous 200 Mo. `index_bench` seul : 18,8 à 19,2 Mio. La 3e connexion de lecture et le moteur ajoutent environ 45 Mio, le décodeur environ 65 Mio.

## 4. Ordonnanceur, événements et D14

`sched/` : code c6c1e87, de 11 h 07 à 11 h 13, 2 exécutions par fichier, charge au lancement 0,92 à 0,99 (`sched/summary.txt`) :

| Appel (µs) | Session au repos : p50 / p99 / max | Pendant une passe de transport : p50 / p99 / max |
|---|---|---|
| `nav_targets` × 100 000, `uhd_big` | 2,0 / 3,7 / 39 | 2,3–2,4 / 4,3–4,5 / 60–65 |
| `nav_targets`, `mpts_long` | 1,4 / 2,4–2,7 / 45–142 | 1,5 / 3,3–3,4 / 71–140 |
| `report_counts` × 10 000, `uhd_big` | 18,7–19,0 / 21,9–23,3 / 329–331 | 20,3–21,1 / 33,6–33,8 / 135–171 |
| `report_counts`, `mpts_long` | 18,9–19,7 / 26,8–27,9 / 260–342 | 23,6–23,7 / 42,1–44,0 / 104–190 |

- Aucun `report_counts` différé (`Reply::Deferred`).
- **Canal d'événements** pendant une indexation et des analyses complètes (`analysis.launch = always`, aucune image demandée) :
  - avec un lecteur à 10 Hz : au plus **5** événements en attente (193 à 226 lus) ;
  - sans lecteur : au plus **8**, et 8 restés dans la file à la fin ;
  - aucun `Resync` (borne : 1 024).

**D14 au pas à pas** (`extra/d14-*`, b00ec4e, `uhd_big` VA-API, 2 exécutions alternées par configuration, de 1 h 52 à 1 h 54, charge 0,33 à 1,09 ; `extra/summary.txt`). La capacité du cache du navigateur est imposée par le crochet de banc `TestHooks::nav_cache_frames` (feature `bench`). Le candidat vaut `behind + ahead + keep_ahead + keep_behind + 8`.

| `jump_gops` | Cache | Pas avant : décodés / p90 / p99 / lents | Pas arrière : décodés / p90 / p99 / lents |
|---|---|---|---|
| 1 | défaut (48) | 0 / 9,9–10,0 / 10,4–10,6 / 0 | 7 / 9,2–9,4 / 309–310 / 10–11 |
| 1 | candidat (64) | 0 / 10,0 / 10,7–10,8 / 0 | 7 / 9,2–9,5 / 313–314 / 11 |
| 3 | défaut (64) | 0 / 10,0 / 10,9 / 0 | 7 / 9,5 / 312–313 / 10–11 |
| 3 | candidat (80) | 0 / 10,0 / 10,8–11,0 / 0 | 7 / 9,5–9,6 / 314–315 / 11 |

- Proportion de pas qui décodent :
  - en avant, **0 sur 200** (le préchargement couvre tout) ;
  - en arrière, **7 sur 200** (environ 1 pas sur 28, un par GOP franchi), avec le défaut comme avec le candidat.
- Le candidat n'apporte rien : **le défaut de D14 est gardé** (contrôleur).

## 5. Annulation

`cancel/` : code c6c1e87, de 11 h 13 à 11 h 18, `--cancel <genre>:1000`, 3 exécutions par genre et par fichier, charge au lancement 0,80 à 0,98 (`sched/summary.txt`, partie « Annulation ») :

| Genre | `uhd_big` : `cancel_ms` | `mpts_long` : `cancel_ms` | Résultats partiels relus |
|---|---|---|---|
| Indexation | 12,2 / 13,4 / 13,1 | 16,0 / 18,9 / 17,2 | `uhd_big` : index arrêté à 17 % (11 650 à 11 850 images publiées, `goto_frame` sur la dernière). `mpts_long` : 22 à 23 %. |
| Transport (TR et débits) | 16,7 / 22,0 / 17,0 | 49,0 / 48,7 / 43,0 | passes `Cancelled` à 11–12 % (`uhd_big`) et 7 % (`mpts_long`), compteurs relus |
| Syntaxe | 14,1 / 35,6 / 26,0 | 30,4 / 17,5 / 19,9 | passe `Cancelled` à 16–17 % et 22–24 % |
| Export (1 M de messages) | 10,4 / 10,9 / 11,2 | 12,9 / 9,2 / 9,1 | aucun fichier laissé |

- `cancel_ms` va de `cancel_job` à la réception de l'`Event::Job` final, `Cancelled` dans les 24 cas. `cancel_job` rend la main en moins de 0,1 ms.
- **Toutes les annulations sont sous 500 ms.**
- En pleine navigation, avec le code final : 26 à 100 ms (§1.6).

## 6. Rapport à 5 M de messages

`report/` (b00ec4e, de 1 h 42 à 1 h 45, charge 0,76 à 1,15 ; `report/summary.txt`). Le rapport a été remesuré : face à 09 §3.4, les pages du début et de la fin variaient de plus de 20 % en relatif, même si l'écart absolu était inférieur à 0,1 ms.

| `report_bench --messages 5000000` (ms) | Exéc. 1 | Exéc. 2 | 09 §3.4 |
|---|---|---|---|
| Page du début / de la fin | 0,22 / 0,14 | 0,20 / 0,12 | 0,17–0,21 / 0,12–0,15 |
| **Page du milieu, par rang** (`message_marks`) | **0,31** | **0,26** | 65,0–79,4 (`OFFSET`) |
| Page du milieu par rang, avec compteurs (`page_with_counts`) | 0,22 | 0,28 | — |
| **Page du milieu sous un filtre de gravité** (Info, 2 500 000 lignes, `OFFSET`) | **34,4** | **32,9** | — |
| Compteurs / groupes | 0,04 / 0,49 | 0,03 / 0,48 | 0,12–0,13 / 0,18–0,22 |
| Recherche (texte) / fréquente / PID rare | 156 / 154 / 598 | 141 / 135 / 602 | — |
| Insertion de 5 M / reconstruction de la recherche | 34 585 / 13 685 | 35 299 / 13 906 | — |
| VmHWM ajouté | 85,3 Mio | 85,5 Mio | 85,0–85,1 Mio |
| Base (`messages_frame`, marques) | 877 114 824 octets | idem | — |

Les gravités tournent sur quatre valeurs (E, W, I, I) : le filtre Info garde la moitié des lignes.

**2026-12-13 (lot `fix/dette-post-m5`, recherche de marque par l'index `(run, seq)`)** : la recherche de marque ne sert qu'à plusieurs analyses (dichotomie sur le rang) ; `report_bench`, à une analyse, ne l'exerce pas. Test d'échelle `five_million_messages_middle_page_over_three_runs` (5 M de messages sur 3 analyses, profil release, 5 appels, charge 0,56 puis 0,89) : page du milieu en médiane 4,90 ms avec l'index, contre 5,36 ms à aff31c3 (`ORDER BY k DESC`). Le reste du coût est celui de la dichotomie (comptes entre marques).

Les groupes passent de 0,18–0,22 ms (09) à 0,48–0,49 ms, environ ×2,4 : les données ont changé (gravité `i % 4` ici, `i % 3` en 09), la comparaison n'est donc pas à données égales.

**Export par le moteur** (`session_bench --export 5000000`, `uhd_big`, 2 exécutions, sourdine coupée) :

| | Exéc. 1 | Exéc. 2 |
|---|---|---|
| Écriture des 5 M de messages (crochet `test_media`) | 36,9 s | 36,9 s |
| Export CSV : durée / VmHWM ajouté / taille | 7,98 s / +19,3 Mio / 432 008 206 octets | 7,77 s / +19,3 Mio / idem |
| Export texte : durée / VmHWM ajouté / taille | 9,10 s / +0,4 Mio / 501 452 928 octets | 8,96 s / +0,4 Mio / idem |

- Face à la Tâche 19 (export CSV de 5 M en 36,7 s, +19 Mio, en profil dev dans un test) : même mémoire, 4,6 fois plus rapide en release. Le VmHWM est remis au niveau courant avant chaque export.

## 7. Connexion des analyses

`probe/` (b00ec4e, de 1 h 45 à 1 h 49, charge 1,15 à 1,45 ; `probe/summary.txt`) : `tr_bench --tr on --bitrate on --reanalyze`, avec et sans `--nav-probe`, 3 exécutions alternées par fichier. La sonde lit désormais ses pages de messages sur la voie `Query` (Tâche 21). `lane_reads` compte les lectures de chaque voie pendant la réanalyse.

| Fichier | Réanalyse avec sonde (ms) | Sans sonde (ms) | Facteur | 09 §3.2 | Sonde : p99 / max (ms), > 100 ms | Lectures nav / query / analysis |
|---|---|---|---|---|---|---|
| `mpts_long` | 8 342 ; 8 215 ; 8 113 | 8 242 ; 8 070 ; 7 906 | **1,02** | 6,6 | 0,19–0,20 / 0,8–4,5, 0 | 48 828–50 812 / 426 165–444 070 / 3 170 688–3 170 759 |
| `uhd_big` | 5 842 ; 5 861 ; 5 877 | 5 496 ; 5 564 ; 5 564 | **1,05** | 1,1–1,3 | 0,12 / 0,5–5,2, 0 | 112 120–114 334 / 175 099–175 922 / 195 135–195 199 |

- **L'hypothèse de 09 est confirmée.** La sonde ralentissait la réanalyse de `mpts_long` d'un facteur 6,6 parce qu'elle partageait la voie de l'analyse. Sur la voie `Query`, le facteur tombe à **1,02**.
- Sans sonde, les voies nav et query restent à 0 lecture.
- VmHWM : 61,6 à 63,0 Mio avec la sonde (60,4 à 61,0 sans) sur `mpts_long` ; 31,1 à 31,8 Mio (26,6 à 26,9) sur `uhd_big`.

## 8. Contrôle de syntaxe à froid

`cold/` (b00ec4e, de 1 h 49 à 1 h 51, charge 0,90 à 1,08 ; `cold/summary.txt`) : `syntax_bench --mode check --cold`, 3 exécutions par fichier.
- Le cache de pages du fichier est vidé (`dd if=<f> iflag=nocache count=0`) avant l'ouverture, puis avant le contrôle. Vérifié : lecture complète à chaud en 0,18 s, 0,94 s après vidage.
- `warm_check_ms` est un second contrôle, fichier en cache.

| Fichier | Indexation à froid (ms) | Contrôle à froid (ms) | Contrôle à chaud (ms) | Contrôle à froid / indexation à froid | VmHWM |
|---|---|---|---|---|---|
| `uhd_big` (1 piste) | 6 570 ; 6 613 ; 6 665 | **5 206 ; 5 199 ; 5 179** | 4 212 ; 4 220 ; 4 197 | 0,79 | 20,1–20,3 Mio |
| `mpts_long` (6 pistes vidéo) | 4 369 ; 4 453 ; 4 343 | **10 012 ; 10 240 ; 10 005** | 2 834 ; 2 936 ; 2 908 | 2,29 | 59,4–60,9 Mio |

- Sur `mpts_long`, le contrôle à froid prend 3,5 fois le contrôle à chaud et 2,3 fois l'indexation à froid : il relit le fichier par piste.
- L'annulation à 1 s du contrôle prend moins de 0,1 ms (`cancel_ms`).
- **NFS** : le montage de 07 §2 n'est pas disponible (`/mnt/ma-nfs` non monté ; le montage demande des droits d'administrateur). La mesure NFS est réinscrite (Tâche 22).

## 9. Limites

- **D9 sous filtre** : le rang par marques (`message_marks`) ne vaut que sans filtre. Sous un filtre de gravité qui garde 2,5 M de lignes, la page du milieu passe par `OFFSET` sur l'ensemble filtré : **33 à 34 ms**, contre 0,22 à 0,31 ms sans filtre (§6). C'est sous 100 ms, et c'est reporté après le MVP (Tâche 22).
- **D13** : rien de nouveau n'est mesuré ici.
- **D14** : le défaut est gardé (§4). Mode rap : toute image où le décodeur peut démarrer, y compris l'image I d'un GOP ouvert MPEG-2 ; rien n'est mesuré ici qui le contredise.
- **Pire cas de `nav_targets`** (`extra/*navworst*`, `navscan/`) : majorant mesuré par 4 × `MAX_NAV_SCAN` lectures d'entrée sur la source de la piste, à 36 ns par lecture.
  - `MAX_NAV_SCAN` = 2^20 : **151 ms** sur les deux fichiers, au-delà des 50 ms visés.
  - Après **0c08ad5** (`MAX_NAV_SCAN` = 2^18) : **37,8 à 37,9 ms**.
  - Le coût de 36 ns par entrée est mesuré sur une table de 62 000 entrées tenue en cache : sur une table plus grande que le cache, ce majorant peut être **optimiste**.
  - La borne est gardée à la compilation (`tests/frames.rs`, assertion constante sur `MAX_NAV_SCAN`, source : ce paragraphe).
  - Sur les fichiers du corpus, `nav_targets` sur toutes les images dans les trois modes : 52 entrées lues au plus, 40 µs au plus.
- **Vignettes** (`extra/thumbs-*`, b00ec4e, `uhd_big` VA-API, 2 exécutions, charge 0,35 à 0,48). Scénario : tous les 10 pas, 8 vignettes de 160 × 90 à 2 000 images de la vue, attendues avant le pas suivant.

  | Pas | Sans vignettes : p50 / p90 / p99 / lents / décodés | Avec vignettes : p50 / p90 / p99 / lents / décodés |
  |---|---|---|
  | Avant | 9,3–9,4 / 10,1 / 11,3–11,4 / 0 / 0 | 9,3 / 10,6–10,8 / **213–214** / **19** / **19** |
  | Arrière | 0,3 / 9,5 / 315 / 10 / 7 | 0,3 / 9,5 / 355–360 / 9–10 / 7 |

  - Chacun des 19 lots coûte exactement un décodage et un pas avant de **210 à 214 ms**, au-delà du seuil de 100 ms de PERF.STEP.
  - Le pas qui suit le lot reste sous 4 ms (servi par le cache). Le coût tombe sur le pas qui sort du cache : la demande proche a déplacé l'unique session de décodage du navigateur.
  - Le plan de préchargement est déjà réarmé dès que la file des proches se vide (`ma-decode`, `Worker::run`). Mais la reprise doit chercher de nouveau le RAP et décoder jusqu'à la première image hors cache, environ 200 ms en UHD, pendant que les pas consomment les images en cache.
  - Seul un décodeur réservé aux vignettes (2e décodeur, ou session sauvée et rendue) l'éviterait : changement lourd dans `ma-decode`, **reporté en M6** (05, Tâche 22).
  - En arrière : rien ne change (le pas lent est la frontière de GOP).
- **Fenêtre du dossier de travail** : la fenêtre entre la vérification du dossier et l'ouverture de la base par SQLite (Tâche 3) n'est pas mesurable par un banc ; reportée après le MVP.
- **Réglages appliqués à l'ouverture suivante** (`report.mute_after`) : les bancs fixent leurs réglages avant `open`. Reporté en M8.
- **Profil** : `perf` est inutilisable sur cette machine sans droits (`perf_event_paranoid = 4`). Les profils de ce document sont des relevés par fil (`top -H`), qui ne localisent pas le coût dans le code.

## 10. Décisions prises pendant l'exécution

1. **D8 en VA-API non atteint, puis profil, puis barrière en matériel** (contrôleur : « (C) brièvement, puis (A) ») : **9d1e48b**. La barrière de D5 retient les lectures de fond pendant une navigation dans les deux modes, avec des attentes bornées par `MAX_YIELD`. D5 est à amender dans `decisions.md` (contrôleur).
2. **Plancher de progression de la barrière** (contrôleur : « maintenir la flèche ne doit pas geler les analyses ») : **b8ea889**, réglé en **b00ec4e** à 32 Mio lus ou 100 ms par fenêtre libre après chaque attente, comptés au volume (§1.4, §1.7). D5 est à amender (contrôleur).
3. **D8 en logiciel ×1,14** : consigné tel quel (contrôleur, option a), inscrit dans 05 pour M6 en e2e. Piste pour M6 : un plancher qui dépende du mode.
4. **Indexation ×1,108 face à `index_bench`** : écart accepté (contrôleur), inscrit dans 05 pour M6, avec le profil `perf` à faire et le coût de `session()` pendant l'indexation (l'interface suit les événements).
5. **`MAX_NAV_SCAN` = 2^18** : **0c08ad5**. Constante hors du contrat figé (ni `v1-names.txt` ni `engine-api.ts`).
6. **Vignettes** : un pas avant d'environ 210 ms après chaque lot de vignettes lointaines. La correction locale (réarmer le plan) existe déjà et ne suffit pas ; la vraie correction (2e décodeur) est reportée en M6 (05).
7. **D14 inchangé** : le candidat n'apporte rien (§4). Le contrôleur clôt la note de D14.
8. **`mpts_long`, rapports de navigation sous la milliseconde** (§3) : pas arrière p90 ×3,95 (0,36 contre 0,09 ms) et pas avant p99 ×1,101. Négligeables en absolu (contrôleur, revue de la Tâche 21) : écart inscrit dans 05 pour information.
9. **Garde de charge** : correction de `wait_calm` (§11). Une garde plus stricte a été essayée, puis le contrôleur a rétabli celle du plan : la robustesse vient de l'appariement, pas d'une machine calme.
10. **Bancs** : sans changer le contrat, j'ai ajouté au plan :
    - `session_bench` : `--passes nav|idle`, `--pass-window`, `--poll-ms`, `index_job_ms`, `--gate-free`, `--analysis loop-syntax` ;
    - les crochets de banc `TestHooks::nav_cache_frames` et `TestHooks::gate_free` (feature `bench` de `ma-engine`, jamais activée par défaut) ;
    - `tr_bench` : sonde sur la voie `Query` et `lane_reads` ;
    - `report_bench` : pages par rang et sous filtre ;
    - `syntax_bench` : `--cold`.
11. **Écarts pour la Tâche 22 (05)** :
    - logiciel ×1,14 (M6, e2e) ;
    - indexation ×1,108 et coût de `session()` (M6) ;
    - `mpts_long`, rapports de navigation sous la milliseconde (pour information) ;
    - pas après les vignettes (M6) ;
    - NFS (M7) ;
    - D9 sous filtre (après le MVP).

## 11. Machine, séries et fichiers bruts

**Garde de charge, incident et règle finale.**
- **Incident.** `wait_calm` (`lib.sh`) comparait `$1 >= 1.5` dans `awk`. En locale `fr_FR`, mawk lit les nombres avec une virgule décimale, si bien que « 1.13 » et la constante « 1.5 » valaient 1. Le seuil effectif était donc une charge < 1,0, et non < 1,5 (signalé par le contrôleur ; `echo "1.14 x" | awk '{print ($1 >= 1.5), $1+0}'` rend `1 1`).
  - Les exécutions faites jusque-là restent valides : elles ont été lancées sous une condition plus stricte.
  - La chaîne a été arrêtée à `d8c/sw-never-3`, la fonction corrigée (`LC_ALL=C` pour `awk` et `bc`), puis la chaîne reprise.
- **Garde plus stricte, puis retour à celle du plan.** De 18 h 40 à 1 h 18, la garde a été 1 min < 1,0 et 5 min < 1,5, avec des attentes jusqu'à 8 510 s. Elle est ensuite revenue à celle du plan, 1 min < 1,5 (contrôleur).
  - Les séries faites pendant que le propriétaire chargeait la machine (`d8c/sw` 2 à 6, `idx`, rapport, sonde, froid, `extra` du 12 au soir) ont été écartées avant ce retour. Elles sont gardées dans `*-busy/` et ne sont pas interprétées ; elles ont été refaites une fois.
  - Chaque attente est consignée dans `waits.log` (48 lignes). La charge de lancement de chaque exécution est dans `launch.csv` (204 lignes), le contexte (`uptime` et les 5 processus les plus gourmands avant et après) dans `machine.log`.
- Aucune compilation pendant une série : les binaires de chaque série ont été construits avant elle.

| Série | Code | Exécutions | Heures | Charge au lancement |
|---|---|---|---|---|
| D8 VA-API avant (§1.2) | c6c1e87 | `d8/auto` 6, `d8b/auto` 6 | 12/12, 10 h 22–10 h 39 | 0,74–0,99 |
| D8 logiciel, historique (§2) | c6c1e87 | `d8/sw` 6 | 10 h 44–10 h 58 | 0,94–0,98 |
| Régression (§3) | c6c1e87 | `reg` 33 | 11 h 00–11 h 07 | 0,47–0,99 |
| Ordonnanceur (§4) | c6c1e87 | `sched` 12 | 11 h 07–11 h 13 | 0,92–0,99 |
| Annulation (§5) | c6c1e87 | `cancel` 24 | 11 h 13–11 h 18 | 0,80–0,98 |
| Profil borné (§1.3) | c6c1e87 | `prof` 2 | 11 h 17–11 h 19 | < 1,5 (garde d’origine, seuil effectif < 1,0) |
| Barrière en matériel (§1.5) | 9d1e48b | `d8c/auto` 12 | 11 h 34–12 h 54 | 0,48–0,98 |
| Passes, 9d1e48b (§1.6) | 9d1e48b | `passes` 8 | 12 h 55–13 h 07 | 0,92–0,99 |
| Réglage du plancher (§1.7) | b8ea889 | `floor` 10 | 20 h 57–21 h 12 | 0,76–0,99 |
| Passes finales (§1.6) | c6c1e87 / b00ec4e | `passesf` 16 | 21 h 18–0 h 38 | 0,27–0,99 |
| D8 VA-API finale (§1.8) | b00ec4e | `d8f/auto` 12 | 13/12, 0 h 38–0 h 46 | 0,89–0,99 |
| D8 logiciel finale (§2) | b00ec4e | `d8f/sw` 12 | 0 h 52–1 h 38 | 0,16–0,62 |
| Indexation (§3) | b00ec4e | `idx` 15 | 1 h 39–1 h 41 | 0,77–1,38 |
| Rapport (§6) | b00ec4e | `report` 4 | 1 h 42–1 h 45 | 0,76–1,15 |
| Sonde (§7) | b00ec4e | `probe` 12 | 1 h 45–1 h 49 | 1,15–1,45 |
| Froid (§8) | b00ec4e | `cold` 6 | 1 h 49–1 h 51 | 0,90–1,08 |
| Ajouts (§4, §9) | b00ec4e | `extra` 14 | 1 h 51–1 h 56 | 0,33–1,11 |
| Annulation en navigation (§1.6) | b00ec4e | `cancelnav` 4 | 1 h 58 | 0,38–1,34 |
| Pire cas de `nav_targets` à 2^18 (§9) | 0c08ad5 | `navscan` 2 | 2 h 01 | 1,38–1,41 |
| D8 VA-API face à la syntaxe seule (§1.9) | 2082554 + bancs de la revue | `d8s/auto` 12 | 2 h 30–2 h 35 | 0,31–1,15 |

Les mesures `reg`, `sched` et `cancel` (c6c1e87) ne font intervenir aucune navigation pendant une passe de fond. Les corrections de la barrière ne les touchent pas, et elles n'ont pas été refaites.

**Fichiers bruts** (non versionnés, `target/bench/m5/`) :

| Mesure | Fichiers |
|---|---|
| D8 VA-API (§1) | `d8/`, `d8b/`, `d8c/`, `d8f/`, `d8s/` (`auto-loop-syntax-*`, `stepd8s.sh`) (`{auto,sw}-{loop,never}-{1..6}.json`, `warm-*.json`, `summary-{auto,sw}.txt`) ; `step2.sh`, `step2b.sh`, `step2c.sh`, `step2c-resume.sh`, `stepfinal_d8.sh`, `analyze_nav.py` |
| Profil (§1.3, §3) | `prof/` (`{loop,never}.{toph,vmstat,pressure}`), `prof-idx/`, `prof.sh` |
| Passes, plancher, annulation en navigation (§1.6, §1.7) | `passes/`, `passesf/`, `floor/`, `cancelnav/` (avec `summary.txt`) ; `steppass.sh`, `stepfinal_passes.sh`, `stepfloor.sh`, `stepcancelnav.sh` |
| Régression et indexation (§3) | `reg/` (`summary.txt`, `analyze_reg.py`, `step4.sh`), `idx/` (`stepidx.sh`) |
| Ordonnanceur, annulation (§4, §5) | `sched/`, `cancel/` (`sched/summary.txt`, `analyze_sched.py`), `step5.sh`, `step6.sh` |
| Rapport, sonde, froid, ajouts (§6 à §9) | `report/`, `probe/`, `cold/`, `extra/`, `navscan/` (avec `summary.txt`) ; `step7.sh` à `step9.sh`, `stepx.sh` |
| Écartées (machine chargée, non interprétées) | `idx-busy/`, `report-busy/`, `probe-busy/`, `cold-busy/`, `extra-busy/`, `d8c/sw-*` |
| Charge | `launch.csv`, `machine.log`, `waits.log`, `series.uptime`, `lib.sh`, `chain*.sh`, `chain*.log` |
| Binaires | `bin/` (b00ec4e ; `session_bench_pre` : c6c1e87 avec les ajouts de banc ; `session_bench_pw` : `--pass-window` ; `session_bench_ls` : `--analysis loop-syntax`), `bin-pre-9d1e48b/`, `bin-9d1e48b/`, `bin-b8ea889/` |

**CI** (`cargo xtask ci`, code 0c08ad5 plus les bancs non encore commités, de 2 h 02 à 2 h 20 ; `ci.log`) : **verte** au 1er passage.
- Formatage, clippy (`-D warnings`), cibles de fuzzing, `cargo deny`, génération du corpus.
- **1 991 tests passent**, 5 sont ignorés, en 642 s.
- Fuzzing court : 13 cibles × 20 s sans plantage.
- Traçabilité : 115 exigences, 167 liens de test.
- Couverture : `ma-engine` **96,6 %**, `ma-decode` 98,2 %, `ma-open` 94,4 %, `ma-store` 97,5 %, `ma-tr101290` 98,0 %, toutes les crates au-dessus de 90 % sauf `ma-trace` (89,4 %, inchangé depuis M2a).
- Rustdoc (`-D warnings`) propre pour `ma-engine` (avec ou sans la feature `bench`), `ma-store` et `ma-tr101290`.
- **Après la revue (1er tour)** (`cargo xtask ci` de 2 h 36 à 2 h 53 le 13/12, `ci-r1.log`) : **verte**. Nouvelle étape « clippy des bancs » (`-p ma-engine --all-targets --features <ffmpeg>,ma-engine/bench -D warnings`). **1 990 tests passent** (l'ancien test du plafond de parcours est devenu une assertion constante), 5 ignorés ; `ma-engine` 96,5 %, `ma-trace` 89,4 % ; traçabilité 115 exigences, 167 liens.
- Deux liens vers des éléments privés, antérieurs à la Tâche 21, restent dans `ma-open` (`check.rs`, `STATUS_SLICE` et `SyntaxAnalysis::stop`). Ils sont hors du périmètre de la CI, et non corrigés ici. (`STATUS_SLICE` supprimé depuis, branche `fix/dette-post-m5` : `SyntaxAnalysis::wait` suit les validations de l'écrivain.)
