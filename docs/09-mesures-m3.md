# Mesures de M3 : contrôles TR 101 290 et débits par PID

> Plan : `docs/superpowers/plans/2026-11-13-mvp-m3-tr101290-debits.md` (Tâche 14). Spec : `docs/superpowers/specs/2026-11-13-m3-tr101290-debits-design.md`. Branche `mvp/m3-tr101290-debits`.
> Date : 2026-12-02, de 22 h 32 à 23 h 24. Suite de `08-mesures-m2b.md`.
> Machine de référence : Intel NUC, i7-10710U (12 fils), 31 Gio de RAM (22 Gio disponibles, les deux fichiers tiennent dans le cache de pages), GPU Intel Comet Lake UHD, pilote iHD **non libre** (VPP présente), Ubuntu 24.04, FFmpeg 6.1, TSDuck 3.45.
> Fichiers : `uhd_big` (TS HEVC Main 10, 3840×2160, 50 i/s, 62 000 images, 4 056 183 096 octets, SPTS, PCR sur 0x100 environ toutes les 100 ms) et `mpts_long` (TS de **1 h**, 6 programmes H.264 + MPEG-1 Layer II + AC-3, 1 598 916 312 octets), comme en 08.
> Mesures sur **disque local, cache de pages chaud** (chaque fichier lu une fois avant sa série), base de travail dans `target/work` (même disque). **Machine calme** : charge sur 1 min de 0,39 à 0,99 au lancement de chacune des 78 exécutions mesurées (attente d'une charge < 1,5 avant chacune, `top` relevé avant et après). JSON bruts : `target/bench/m3/` (non versionné, §9).

## Verdict

**M3 est implémenté. Les contrôles TR 101 290 et les débits sont lancés à la demande** (`DEFAULT_TR_LAUNCH = DEFAULT_BITRATE_LAUNCH = Launch::OnDemand`) : greffés sur la passe d'indexation, ils la ralentissent bien au-delà de la règle des 10 % (§1).

- **Règle des 10 %** (spec §6) : contrôles **+98,0 %** sur `uhd_big` et **+21,7 %** sur `mpts_long` ; débits **+43,1 %** et **+21,5 %** ; les deux ensemble (pour information) +105,0 % et +32,4 %. Sur `uhd_big`, le coût est du calcul par paquet dans le fil d'indexation (21,6 M de paquets), pas l'écrivain ; sur `mpts_long`, l'écrivain déjà saturé y ajoute sa contre-pression (§1).
- **Navigation pendant l'analyse** (D8, `uhd_big`, analyse active pendant tous les scénarios) : en VA-API, **aucune dégradation détectée à 3 exécutions** (tous les rapports entre 0,62 et 1,09 ; 28 pas arrière lents contre 26 ; le rapport de 0,62 sur le pas arrière p90 montre la variance d'une exécution à l'autre). **En logiciel, critère D8 non atteint** : le pas avant se dégrade, p90 ×1,24, p99 ×1,26, 151 pas avant lents contre 15 ; le saut et le pas arrière restent sous 1,10 (§2). Les valeurs restent loin des seuils de PERF.STEP (pas avant p99 21 ms pour 100 ms). Reporté en M5/M6 (05, « Reports de M3 »).
- **PERF.JOB.01 côté moteur** : réanalyse de `uhd_big` en 6,2 à 6,3 s, de `mpts_long` en 8,4 à 9,4 s. Annulation **en 0,1 à 18 ms** (retour de `cancel`, état `Cancelled` lisible), fils arrêtés en 193 ms au plus, pendant une réanalyse comme pendant l'analyse d'ouverture à écrivain saturé (report de T12, m8). Requêtes d'index pendant la réanalyse : **p99 de 0,13 à 0,22 ms, max 5,1 ms, aucune au-delà de 100 ms** sur 2,75 millions de requêtes. Mais la sonde, qui enchaîne les requêtes sans pause, ralentit la réanalyse de `mpts_long` d'un facteur 6,6 (57 à 59 s) (§3).
- **Mémoire** (PERF.INDEX.02, C30) : `uhd_big` avec les deux analyses, **25,3 à 25,7 Mio** de VmHWM, pour une limite de 200 Mo ; 34,3 Mio au plus avec une réanalyse et la sonde. L'état des analyses ne croît pas avec la durée. Base : +16,8 Mo par heure sur `mpts_long` avec les deux analyses, soit **≈ 5,0 Go par 24 h** contre 4,7 Go sans (§4).
- **Exactitude** : défauts injectés trouvés à leur position exacte, corpus propre sans occurrence hors écarts consignés, TSDuck en accord ou écart justifié par la norme (§5, Tâche 13).
- **Report de T2** : la page du milieu à 5 M de messages (`messages_at`, OFFSET) prend **65 à 79 ms** au calme en release, **86 ms** dans le test `five_million_messages_page_fast` (profil dev). C'est sous le seuil de 100 ms de l'arbitrage, sans correctif, mais c'est 600 fois plus lent qu'en M2b (0,11 ms, 08 §5) (§3.4).

## 1. Règle de lancement

### 1.1 Protocole

```
cargo build --release -p ma-tr101290 --example tr_bench
MA_WORK_DIR=target/work target/release/examples/tr_bench --file <ts> --tr on|off --bitrate on|off --json <out>
```

`tr_bench` (nouveau, Tâche 14) : sonde du fichier, base de travail, observateurs greffés sur la passe d'indexation (`TsFile::start_observed`), `join`. `index_ms` va de la sonde au retour de `join` : index complet, et `finish` des observateurs fait. Les observateurs sont ceux de `TransportAnalysis::prepare` pour un greffon `WithIndex` (`begin_run`, `TrObserver`, `BitrateObserver`), faits par le banc pour relever les compteurs de l'observateur TR. Seule la barrière d'annulation de la session manque, soit une lecture atomique par événement.

Quatre configurations : sans greffon (`oo`), contrôles seuls (`to`), débits seuls (`ob`), les deux (`tb`). Les séries sont alternées : `oo to ob tb` aux exécutions impaires, `tb ob to oo` aux paires, 5 exécutions chacune, `uhd_big` puis `mpts_long`, avec une chauffe hors mesure. **Surcoût** d'un greffon = médiane de `index_ms` avec ce seul greffon / médiane sans greffon − 1.

### 1.2 Résultats

Durées en ms ; médiane en gras.

| Fichier | Config. | `index_ms` (exécutions 1 à 5) | Médiane | max/min | Surcoût |
|---|---|---|---|---|---|
| `uhd_big` | sans | 3 953 ; 3 958 ; 3 943 ; 4 041 ; 4 869 | **3 958** | 1,235 | — |
| `uhd_big` | contrôles | 8 118 ; 7 847 ; 7 768 ; 7 674 ; 7 839 | **7 839** | 1,058 | **+98,0 %** |
| `uhd_big` | débits | 5 825 ; 5 666 ; 5 611 ; 5 630 ; 5 775 | **5 666** | 1,038 | **+43,1 %** |
| `uhd_big` | les deux | 7 966 ; 8 303 ; 8 115 ; 8 039 ; 8 165 | **8 115** | 1,042 | +105,0 % (pour information) |
| `mpts_long` | sans | 4 113 ; 3 940 ; 3 908 ; 3 875 ; 3 957 | **3 940** | 1,062 | — |
| `mpts_long` | contrôles | 5 085 ; 4 895 ; 4 796 ; 4 754 ; 4 690 | **4 796** | 1,084 | **+21,7 %** |
| `mpts_long` | débits | 4 832 ; 4 724 ; 4 913 ; 4 786 ; 4 765 | **4 786** | 1,040 | **+21,5 %** |
| `mpts_long` | les deux | 5 193 ; 5 380 ; 5 260 ; 5 083 ; 5 214 | **5 214** | 1,058 | +32,4 % (pour information) |

- La 5e exécution sans greffon de `uhd_big` (4 869 ms) est plus lente ; la charge a dépassé 1,5 juste après, et l'exécution suivante a attendu 50 s. Elle ne change pas la médiane (3 956 ms sans elle) ni la décision : il faudrait une indexation de 7,1 s sans greffon pour que les contrôles passent sous 10 %.
- **Où va le coût.** Sur `uhd_big`, l'écrivain travaille 62 ms sans greffon et 125 ms avec les deux (74 400 lignes, puis 136 673). Le surcoût est donc du calcul dans le fil d'indexation : environ 180 ns par paquet pour les contrôles et 80 ns pour les débits, sur 21,6 millions de paquets. Sur `mpts_long`, l'écrivain est déjà saturé sans greffon (3,8 s de travail sur 3,9 s, file 16/16, comme en 08 §3) ; les analyses y ajoutent 229 476 lignes (contrôles) et 795 961 lignes (débits : une ligne par PID et par tranche de 100 ms), et la contre-pression freine l'indexeur. Le coût n'est pas profilé plus finement (§7).
- Occurrences : 12 399 2.3a sur `uhd_big` et 259 194 sur `mpts_long` (§5), sans aucune autre occurrence.

### 1.3 Décision appliquée

Chaque greffon dépasse 10 % sur les deux fichiers : **les deux passent à la demande**. Dans `crates/ma-tr101290/src/session.rs`, `DEFAULT_TR_LAUNCH` et `DEFAULT_BITRATE_LAUNCH` valent `Launch::OnDemand`, avec un renvoi vers ce paragraphe. `Registry::mvp()` et `TsReader::default()` ouvrent donc un TS sans analyse : `TransportAnalysis::analyze` la lance (une seconde lecture du fichier, après l'indexation). `Launch::WithIndex` reste disponible par `Registry::mvp_with`.

Tests adaptés, sans affaiblissement : ceux qui supposaient `WithIndex` par défaut le demandent désormais explicitement.

- `ma-tr101290` : `tests/session.rs` (assistant `with_index()`, et `default_options_launch_with_index` devient `default_options_launch_on_demand`, qui vérifie aussi qu'aucune analyse n'est en base), `tests/corpus_oracle.rs` (`analyze`).
- `ma-open` : `tests/registry.rs` (`ts_media_file_exposes_transport`, `close_cancels_transport_analysis`), `tests/task.rs` (`abandoned_open_with_index_analyses_returns_no_media`, en échec avec le nouveau défaut avant l'adaptation).

## 2. Navigation pendant l'analyse (D8)

### 2.1 Protocole

```
cargo build --release -p ma-ffmpeg --features ma-ffmpeg/ffmpeg6 --example engine_bench
MA_WORK_DIR=target/work target/release/examples/engine_bench --file ~/media-analyzer-corpus/generated/uhd_big.ts \
    --mode auto|sw --view fit:1920x1080 --dwell-ms 0 --progressive --analysis on|off --json <out>
```

`engine_bench --analysis on|off` (Tâche 14) ouvre le fichier par `Registry::mvp_with`, comme le fera le moteur, et non plus par `TsAuSource::open_progressive`. Le scénario est celui de 08 §2.1 (1re image, fin de l'indexation, 100 sauts, 200 pas avant puis 200 pas arrière ; le 1er pas de chaque sens est publié à part, et les statistiques portent sur les 199 pas suivants, n = 199 dans les JSON pour les deux sens), et le JSON donne les latences brutes de chaque scénario (`"ms"`).

- `on` : les deux greffons sont lancés avec l'indexation. Puis, dès la fin de l'indexation et **pendant tous les scénarios**, une réanalyse des deux genres est relancée dès qu'elle finit (2 réanalyses finies par exécution, en VA-API comme en logiciel). Sans cela, l'analyse d'ouverture serait finie avant le 1er pas, et la navigation ne serait jamais mesurée pendant l'analyse.
- `off` : greffons à la demande, jamais lancés.

Séries appariées : on, off, off, on, on, off, en VA-API (`auto`) puis en logiciel (`sw`). Selon D8, la navigation est « non dégradée » si chaque mesure (saut p95, p90 et p99 des pas avant et arrière, nombre de pas de plus de 15 ms) vaut au plus 1,10 fois sa valeur sans analyse, ou au plus un pas lent de plus. Le p95 de 200 pas n'est pas employé (08 §2.6).

### 2.2 Résultats

Médianes des 3 exécutions ; pas lents : sommes sur les 3 exécutions. Durées en ms.

| Mesure | VA-API on | VA-API off | Rapport | Logiciel on | Logiciel off | Rapport |
|---|---|---|---|---|---|---|
| Saut p95 | 262,4 | 255,7 | **1,03** | 572,9 | 544,6 | **1,05** |
| Pas avant p90 | 11,12 | 10,64 | **1,05** | 16,57 | 13,39 | **1,24** |
| Pas avant p99 | 13,50 | 13,15 | **1,03** | 21,00 | 16,73 | **1,26** |
| Pas arrière p90 | 5,24 | 8,42 | **0,62** | 1,56 | 1,44 | **1,08** |
| Pas arrière p99 | 379,4 | 348,9 | **1,09** | 635,3 | 603,2 | **1,05** |
| Pas avant > 15 ms | 0 (0, 0, 0) | 1 (0, 1, 0) | ≤ +1 | **151** (100, 16, 35) | 15 (4, 7, 4) | **×10** |
| Pas arrière > 15 ms | 28 (9, 10, 9) | 26 (9, 8, 9) | 1,08 | 51 (17, 17, 17) | 48 (16, 15, 17) | 1,06 |
| 1re image (pour mémoire) | 200,5 | 196,8 | 1,02 | 490,2 | 511,7 | 0,96 |
| Indexation (pour mémoire) | 8 188 | 4 290 | 1,91 | 9 531 | 4 524 | 2,11 |
| RSS max (pour mémoire) | 405 Mo | 396 Mo | — | 977 Mo | 966 Mo | — |

- **VA-API : aucune dégradation détectée à 3 exécutions.** Tous les rapports sont ≤ 1,09. Le rapport de 0,62 sur le pas arrière p90 montre que la variance entre exécutions dépasse l'écart cherché : 3 exécutions ne prouvent pas l'absence de dégradation. Le pas arrière p90 varie de 1,3 à 9,5 ms d'une exécution à l'autre, dans les deux configurations (la frontière des pas servis par le cache, comme en 08 §2.6).
- **Logiciel : dégradée, critère D8 non atteint en logiciel** (pas avant p90 ×1,24, p99 ×1,26, pas lents ×10). Reporté en M5/M6 (05, « Reports de M3 ») : priorité ou nombre de fils de la réanalyse en décodage logiciel, à remesurer en e2e (PERF.JOB.01, M6). Le décodeur logiciel occupe tous les fils, et la réanalyse (lecture de 4 Go, analyse, écrivain) lui en prend. Le saut et le pas arrière restent sous 1,10. Le pas avant p99 passe de 16,7 à 21,0 ms, encore à 5 fois sous le seuil de 100 ms de PERF.STEP.02. La 1re exécution `on` compte 100 pas lents à elle seule ; les deux autres en comptent 16 et 35, contre 4 à 7 sans analyse.
- **Indexation ×1,9 à ×2,1** quand les greffons sont lancés avec l'indexation : c'est la mesure du §1 vue par le moteur. La 1re image ne bouge pas (rapports 0,96 et 1,02).
- Charge au lancement : 0,39 à 0,97. Les exécutions logicielles chargent elles-mêmes la machine (charge de 9,1 à la fin de la série) : le script a attendu 130 à 200 s avant chacune d'elles. Aucun repli logiciel imprévu ; mode réel VA-API ou logiciel comme demandé.

**Conséquence.** Le lancement à la demande (§1.3) évite cette dégradation à l'ouverture. Une réanalyse lancée par l'utilisateur pendant qu'il navigue en logiciel reste la situation mesurée ici.

## 3. PERF.JOB.01 côté moteur

### 3.1 Protocole

```
tr_bench --file <ts> --tr on --bitrate on --reanalyze --nav-probe --json <out>        # réanalyse et sonde
tr_bench --file <ts> --tr on --bitrate on --reanalyze --json <out>                    # réanalyse seule
tr_bench --file <ts> --tr on --bitrate on --reanalyze --cancel-after-ms 1000 --json <out>
tr_bench --file <ts> --tr on --bitrate on --cancel-after-ms 1000 --json <out>         # annulation de l'analyse d'ouverture
```

- **Réanalyse** : `TransportAnalysis::analyze(&[Tr, Bitrate])` après l'indexation (lecture directe du fichier, passe `observe`). `reanalyze_ms` va du lancement à la fin des fils, plus le `flush` qui suit.
- **Sonde** (`--nav-probe`) : pendant la réanalyse, requêtes d'index **enchaînées sans pause**, à tour de rôle `au`, `frame_at`, `aligned` et une page de 100 messages, comme le test `index_queries_stay_under_100ms_during_reanalysis`.
- **Annulation** : `cancel_ms` va jusqu'au retour de `TransportAnalysis::cancel`, l'état `Cancelled` étant alors validé et lisible ; `cancel_idle_ms` va jusqu'à la fin des fils (`wait_idle`). Deux cas : 1 s après le lancement d'une réanalyse, et 1 s après l'ouverture, pendant l'analyse d'ouverture. Ce second cas est le report de T12 (m8) : `cancel` attend `flush` de l'écrivain, qui est chargé à ce moment, saturé sur `mpts_long`.

3 exécutions par cas et par fichier.

### 3.2 Résultats

| Fichier | Réanalyse seule | Réanalyse avec sonde | Requêtes de la sonde | p50 / p90 / p99 / max | > 100 ms |
|---|---|---|---|---|---|
| `uhd_big` | 6 252 ; 6 201 ; 6 300 | 7 762 ; 7 033 ; 8 359 | 293 704 ; 279 920 ; 297 636 | 0,003–0,004 / 0,109–0,115 / **0,127–0,150** / **0,38–4,68** | **0** |
| `mpts_long` | 9 380 ; 8 567 ; 8 424 | **59 362 ; 56 591 ; 59 038** | 633 316 ; 620 872 ; 626 010 | 0,116–0,120 / 0,171–0,174 / **0,215–0,224** / **3,18–5,05** | **0** |

| Fichier | Annulation pendant | `cancel_ms` | `cancel_idle_ms` | État des analyses |
|---|---|---|---|---|
| `uhd_big` | réanalyse | 0,4 ; 0,4 ; 0,1 | 1,4 ; 1,3 ; 1,5 | `Cancelled` (les deux) |
| `uhd_big` | analyse d'ouverture | 0,2 ; 0,2 ; 0,2 | 1,1 ; 1,2 ; 1,2 | `Cancelled` (les deux) |
| `mpts_long` | réanalyse | 0,2 ; 0,1 ; 0,2 | 192,7 ; 159,0 ; 187,3 | `Cancelled` (les deux) |
| `mpts_long` | analyse d'ouverture (écrivain saturé, file 16/16) | **14,7 ; 18,2 ; 7,2** | 23,1 ; 26,7 ; 16,1 | `Cancelled` (les deux) |

- **Annulation < 500 ms** : vérifié avec une marge d'au moins 27 fois (18,2 ms au plus pour l'état lisible, 193 ms pour l'arrêt des fils). L'attente de `flush` (m8) coûte jusqu'à 18 ms quand l'écrivain est saturé, contre moins de 0,5 ms sinon. Les résultats partiels restent en base (`summary_total`, toutes occurrences) : 1 375 à 2 187 sur `uhd_big`, 30 018 à 31 746 sur `mpts_long` pendant une réanalyse, et 43 617 à 44 400 sur `mpts_long` pendant l'analyse d'ouverture (6 PID de PCR, soit environ 7 400 occurrences 2.3a par PID).
- **Requêtes < 100 ms** : vérifié, `over_100 == 0` sur 2,75 millions de requêtes, max 5,05 ms.
- **La sonde ralentit la réanalyse de `mpts_long` d'un facteur 6,6** (57 à 59 s contre 8,4 à 9,4 s). Sur `uhd_big`, l'effet est faible : +0,8 à +2,1 s. Hypothèse, non vérifiée : l'observateur TR cherche l'image courante de chaque occurrence par `TsIndex::frame_at`, qui lit le détail en base par la connexion « requêtes » (C12), et la sonde occupe cette connexion sans pause, en particulier avec la page de messages. `mpts_long` a 20 fois plus d'occurrences à placer que `uhd_big` (259 194 contre 12 399). Une interface ne pose pas 10 000 requêtes par seconde : ce cas est le pire, pas l'usage. Il est à reprendre en M5, par exemple avec une connexion propre aux analyses (§7).

### 3.3 Mémoire pendant la réanalyse

VmHWM : `uhd_big` 26,0 à 26,2 Mio (réanalyse seule), 32,5 à 34,3 Mio (avec sonde) ; `mpts_long` 57,9 à 60,9 Mio (seule), 77,9 à 80,8 Mio (avec sonde). La réanalyse remplace l'analyse d'ouverture en base (D4) : la base ne grossit pas d'une analyse par réanalyse.

### 3.4 Report de T2 : page du milieu à 5 M de messages

`Store::messages_at` sans filtre passe par un `OFFSET` depuis la Tâche 2. La mesure de T2 donnait environ 156 ms à 5 M de messages, sous une charge de 7,7. Remesure au calme :

| Mesure | Exéc. 1 | Exéc. 2 | 08 §5 (M2b) | Seuil |
|---|---|---|---|---|
| `report_bench --messages 5000000` (release) : page du milieu | **65,0** | **79,4** | 0,11–0,12 | 100 ms (arbitrage de T3) |
| page du début / de la fin | 0,169 / 0,121 | 0,207 / 0,147 | 0,155–0,181 / 0,114–0,118 | 1 s |
| compteurs / groupes | 0,120 / 0,184 | 0,130 / 0,221 | 0,108–0,113 / 0,199 | 1 s |
| VmHWM ajouté | 85,0 Mio | 85,1 Mio | 101 Mio | 200 Mo |

Test `five_million_messages_page_fast` (profil dev, `cargo nextest run -p ma-store --test report_scale`, seul, charge de 1,15 à 1,81) : **vert**, page du milieu en **85,8 ms**, insertion 78,4 s, +37 Mio. La page du milieu reste sous 100 ms au calme : **aucun correctif** (arbitrage de T3). La marge est faible, et la page est environ 600 fois plus lente qu'en M2b. Sous forte charge (13 à 16), le test a échoué en Tâche 3, avec une page du milieu à 1,25–1,5 s, au-delà de sa borne d'une seconde : il reste sensible à la charge.

## 4. Mémoire et disque

### 4.1 Mesures (`tr_bench`, §1)

| Fichier | Config. | VmHWM (5 exécutions) | Base (`.sqlite` + `-wal`) | Lignes écrites | `pending_peak` | `unresolved` |
|---|---|---|---|---|---|---|
| `uhd_big` | sans | 18,1–18,7 Mio | 9,6–10,0 Mo | 74 400 | — | — |
| `uhd_big` | contrôles | 24,1–24,6 Mio | 10,8–10,9 Mo | 89 168 | 184–189 | 0 |
| `uhd_big` | débits | 19,5–20,0 Mio | 10,3–10,4 Mo | 121 801 | — | — |
| `uhd_big` | **les deux** | **25,3–25,7 Mio** | 12,6 Mo | 136 673 | 178–182 | 0 |
| `mpts_long` | sans | 64,7–70,7 Mio | 190,6–194,4 Mo | 2 395 812 | — | — |
| `mpts_long` | contrôles | 59,3–62,1 Mio | 195,8–200,2 Mo | 2 625 288 | 5 827–6 132 | 0 |
| `mpts_long` | débits | 59,6–62,2 Mio | 203,3–206,6 Mo | 3 191 773 | — | — |
| `mpts_long` | **les deux** | **58,9–60,5 Mio** | 207,5–213,0 Mo | 3 421 357 | 5 616–5 916 | 0 |

- **PERF.INDEX.02 (C30)** : sur `uhd_big`, avec les deux analyses greffées sur l'indexation, VmHWM vaut **25,3 à 25,7 Mio, pour une limite de 200 Mo** (environ 7,8 fois moins). Avec une réanalyse en plus, il atteint 26,2 Mio, et 34,3 Mio avec la sonde de navigation (§3.3). Les analyses coûtent +7 Mio sur ce fichier.
- **`mpts_long` : moins de mémoire avec les analyses que sans** (59 à 62 Mio contre 65 à 71 Mio). C'est cohérent avec 08 §4.1, où la mémoire de M2b dépendait du remplissage de la file d'écriture : un indexeur ralenti remplit moins la file. C'est une hypothèse, non départagée ici (`max_queue` vaut 16 dans les deux cas). Les deux configurations ne se comparent donc pas octet pour octet ; ce qui compte, c'est la borne.
- **File d'attente d'image** : 6 132 occurrences en attente au plus, pour une borne de 65 536 ; aucune occurrence écrite sans image (`unresolved` = 0).
- **Base** : les contrôles ajoutent 4 à 5 Mo par heure sur `mpts_long`, malgré 259 194 occurrences. La sourdine (1 000 messages par analyse, identifiant et PID, D2) garde 6 000 messages ; le résumé et l'histogramme sont de taille fixe. Les débits ajoutent environ 11 Mo par heure (795 961 tranches : une par PID et par 100 ms). Les deux ensemble : **+16,8 Mo par heure** (médianes : 209,7 contre 192,9 Mo).

### 4.2 Bornes au pire (entrée hostile, Tâches 7 et 9)

L'état des analyses ne dépend pas de la durée : il est fixe par PID (tableaux de 8 192), et les files sont bornées.

- **Carte des programmes** (`programs.rs`) : 32 programmes déclarants par PID au plus (`MAX_DECLARERS`) et un budget de 65 536 déclarations (`MAX_DECLARATIONS`). Au pire, sur une entrée hostile (PAT et PMT forgées pour remplir le budget), cela fait **quelques dizaines de Mo**. Une PMT qui ferait dépasser le budget est refusée et signalée (`tr-pmt-budget`).
- **États PCR** : environ **6,6 Kio par PID de PCR** (fenêtre 2.4 de 17 PCR, paniers de la droite d'une minute réservés d'avance, horloge). Au pire, 8 191 PID de PCR font environ 54 Mio. Un flux réel en a de 1 à quelques dizaines.
- **Occurrences en attente d'image** : 65 536 au plus. **Débits** : une tranche ouverte par PID.

Ajoutées au socle mesuré, ces bornes laissent PERF.INDEX.02 vrai même au pire (25,7 + environ 54 + quelques dizaines de Mo, sous 200 Mo). Ce total est un calcul, pas une mesure.

### 4.3 Projection sur 2 h (domaine du porteur) et 24 h, face à 08 §4

La mémoire des analyses ne croît pas avec la durée (§4.2). Seule la table d'images de l'index croît (08 §4.2), et les projections de mémoire de 08 restent donc valables : environ 81 Mio pour un MPTS de 6 programmes de 2 h, environ 190 à 250 Mo sur 24 h. La base croît linéairement :

| Cas (MPTS de 6 programmes comme `mpts_long`) | Sans analyse (08 §4.3) | Avec contrôles et débits |
|---|---|---|
| 1 h (mesuré) | 192,9 Mo | 209,7 Mo |
| 2 h (extrapolé) | ≈ 390 Mo | **≈ 420 Mo** |
| 24 h (extrapolé) | ≈ 4,7 Go | **≈ 5,0 Go** |

Avec le lancement à la demande (§1.3), la part des analyses n'existe qu'une fois l'analyse lancée. Une réanalyse remplace la précédente (D4). Ce sont des projections : le fichier le plus long mesuré dure 1 h.

## 5. Exactitude

Elle est prouvée par les tests de la Tâche 13 (`crates/ma-tr101290/tests/corpus_oracle.rs`, `cargo xtask ci`), au niveau `unit`. Le manifeste du corpus (`corpus/manifest.toml`) donne les attendus (`[[file.expect]]`) et consigne chaque écart, avec sa justification normative (`[[file.tr_gap]]` pour l'analyseur, `[[file.tsduck_gap]]` pour TSDuck).

- **Corpus injecté** (`injected_defects_are_found_at_their_positions`, TS.ORACLE.01) : 9 fichiers `tr_*` (synchro, continuité, PSI, PID manquant, TEI, CRC, PCR, PTS, embrouillage). Chaque défaut est trouvé à sa position exacte : même indicateur, même PID, même paquet (±2 paquets pour un indicateur à intervalle), même `since_packet`, même cause. Aucune occurrence n'est absente du manifeste. Le test est passé du premier coup en Tâche 13, sans retouche d'aucun attendu, et les attendus n'ont pas bougé depuis, malgré les quatre tours de correction de l'horloge.
- **Corpus propre** (`clean_corpus_has_no_occurrence`) : 26 TS, sans occurrence hors écarts consignés. 2.4 est `Correct` sur `ts_ref` et `ts_tr` (CBR) et `NotEvaluable` sur `h264_720p_closed` (VBR). Un écart consigné qui ne couvre plus aucune occurrence fait échouer le test : le manifeste reste exact.
- **TSDuck** (contre-vérification) : 1.4 et 2.1 en accord exact, sans écart. 2.3a, 2.3b (`pcrextract`), 2.4 (`pcrverify`, 11 fichiers CBR), 2.5 et débits sur tout le corpus non `big`. Les écarts consignés (`tr_gap` ou `tsduck_gap`) sont :
  - `tsp` s'arrête au 1er octet de synchro faux (`tr_sync`, fichier entier) ;
  - 1.4 sur PAT, PMT et SDT après une coupe (rupture vraie, ISO/IEC 13818-1 §2.4.3.3) ;
  - 2.3a toutes les 80 ms environ sur 18 TS FFmpeg sans `-muxrate` (PCR espacés de 40 à 80 ms : occurrences vraies, TR 101 290 §5.2.2) ;
  - 2.5 sur des PID déclarés sans paquet, et sur les sous-titres et le Teletext (§2.7.4 ne vise que la vidéo et l'audio) ;
  - 2.5 sur des PES embrouillés (PTS illisible) ;
  - 2.3b sur un saut annoncé par `discontinuity_indicator`, que `pcrextract` ne donne pas.
- **Débits** : à 1 % de l'oracle pondéré sur tout le corpus, sans écart consigné ; CBR exact (`ts_cbr25`, TS.BR.01). L'oracle n'est pas `tsanalyze` seul (§8.3).
- **Corpus de mesure** : `uhd_big` donne **12 399 occurrences 2.3a** sur 0x100 (PCR espacés d'environ 100 ms par FFmpeg sur ses 12 400 PCR : occurrences vraies), `mpts_long` en donne **259 194** (§4.1). Aucune autre occurrence.

## 6. Limites

Celles qui touchent l'utilisateur :

- **2.5 hors sous-titres et données** (D7) : seuls la vidéo et l'audio sont contrôlés (ISO/IEC 13818-1 §2.7.4). Un PID de sous-titres DVB ou de Teletext sans PTS pendant plus de 700 ms n'est pas signalé.
- **1.6 sur les PID vidéo, audio et de PCR** (D7 (a), décision du porteur du 2026-12-04) : par défaut, 1.6 ne surveille que les ES vidéo et audio déclarés par une PMT et le PID de PCR de chaque programme (ES ou non). Les PID de sous-titres, de Teletext, de données et de SCTE-35 ne sont plus surveillés : un PID clairsemé ne donne plus d'occurrence à chaque silence de plus de 5 s, conformément à la note de TR 101 290 §5.2.1 qui exclut les services de données de cette limite. Un PID dont le type change à une nouvelle PMT cesse d'être surveillé (devenu données) ou le devient (devenu audio ou vidéo). Le réglage `pid_missing_all_streams` de `TrConfig` (faux par défaut) rétablit l'ancien comportement : tous les PID d'ES déclarés, plus les PID de PCR.
- **Une occurrence par trou** (D6) : un intervalle trop long (1.3, 1.5, 1.6, 2.3a, 2.5) ne donne qu'une occurrence, quelle que soit sa durée, avec `since_packet` pour son début. Un PCR absent pendant 10 s ne donne pas 250 occurrences 2.3a.
- **Image courante différée** : une occurrence attend que l'index publie une image qui commence après elle (au plus 65 536 en attente). Au-delà, elle est écrite sans image et comptée dans `unresolved`. Le pic mesuré est de 6 132 (§4.1), sans aucune occurrence sans image. File pleine, c'est l'occurrence **entrante** qui part sans image : les premières d'un déluge, dont la première du résumé, gardent la leur. En réanalyse, l'index est complet, mais l'image n'est cherchée qu'à la publication (toutes les 100 ms) : un déluge de plus de 65 536 occurrences entre deux publications laisse les suivantes sans image (revue finale, I4 ; test `flood_in_observe_pass_keeps_frames_of_first_occurrences`).
- **TTS (paquets de 192 octets)** : hors périmètre de TR 101 290 (`01` l.77). Tous les indicateurs sont « non évaluables », avec `tr-format-unsupported` ; les débits sont calculés.
- **2.4 non évaluable sur un multiplex à débit variable** : c'est le cas de la plupart des TS FFmpeg sans `-muxrate`, dont `uhd_big` et `mpts_long`. La mesure informative (débit moyen sur une minute et écart de chaque PCR) est publiée à côté, mais n'est jamais comptée en 2.4.
- **Limites en débit variable acceptées** (arbitrage du tour 3 de la Tâche 13). Deux cas peuvent donner un **faux 2.3a** :
  - un intervalle de référence à `discontinuity_indicator` qui porte une rafale (image I) : il est indiscernable d'un vrai trou par le seul PID ;
  - une fin de flux dense, moins de 40 ms après le dernier PCR, qui coïncide avec une rafale : `finish` ne confirme une candidate que si les octets qui suivent le dernier PCR durent plus de 40 ms au débit médian du PID.

  Les deux exigent un défaut ou une fin de flux qui coïncide avec une rafale. On préfère signaler (priorité du porteur : « ne rien rater »). Amélioration possible après le MVP : prendre la preuve d'un autre PID de PCR.
- **Saut de PCR non signalé pendant une image I** (report T13, Minor B) : un saut de PCR sans `discontinuity_indicator` sur un intervalle qui porte une rafale peut donner, en plus du 2.3b vrai, un faux 2.3a : la durée de ses octets au débit médian dépasse 40 ms. Même cause que les deux cas ci-dessus.
- **Flux à PCR tous espacés de plus de 100 ms** : aucun intervalle n'est valide (§8.1), l'horloge d'arrivée n'a donc pas de base de temps. 1.3, 1.5, 1.6, 2.3a et 2.5 sont « non évaluables » (`tr-no-timebase`) ; seul 2.3b, qui compare des valeurs, signale le défaut (un 2.3b par intervalle de plus de 100 ms). Un tel flux est hors norme (2.3a) mais n'est pas signalé en 2.3a.
- **Débit maximal pendant un gel de l'horloge** : quand l'arrivée est figée au plafond (`ArrivalClock::ceiling`, 100 ms au-delà du dernier PCR de référence), les paquets de cette période tombent dans la même tranche de 100 ms. Le maximum sur fenêtre glissante de cette tranche peut être gonflé, jusqu'à 10 fois le débit réel. Le débit moyen n'est pas touché (même nombre de paquets sur la même durée totale).
- **Horloge et option TEI** : l'horloge d'arrivée, commune aux contrôles et aux débits (`ma-ts`), prend le PCR d'un paquet TEI = 1 quelle que soit l'option TEI (D3), même « ignorer ». À l'inverse, l'analyseur lit le PCR d'un créneau à octet de synchro faux (`ScanEvent::BadSync`) analysé par l'hystérésis, que l'horloge ne prend pas. Aligner demanderait de porter l'option TEI dans `ma-ts` (horloge partagée avec les débits) : ce n'est ni simple ni sans risque pour les débits, l'écart est donc documenté. Effet : au pire, un PCR corrompu d'un paquet TEI fausse l'horloge (il est alors en général hors de l'intervalle valide et n'est pas pris pour ré-ancrer, §8.1).
- **Paquet à champ d'adaptation seul au compteur faux** : un tel paquet (sans charge utile) n'est pas contrôlé en 1.4 ; `tsp -P continuity` le signale quand son compteur n'est pas celui du paquet précédent (ISO/IEC 13818-1 §2.4.3.3 : le compteur ne s'incrémente pas sans charge utile). Avec `discontinuity_indicator`, en revanche, il ré-ancre le compteur sans erreur, comme TSDuck (revue finale, I1).
- **Temps à travers un intervalle de PCR invalide** : il est approché au débit médian du PID de référence (§8.1). En débit variable, l'erreur suit l'écart entre le débit réel de cet intervalle et le médian ; la norme ne la borne pas.
- **Hypothèse de l'horloge** : aucune rafale ne dure plus d'1 s au débit médian (image I de plus de 25 fois une P, PCR à 40 ms). Au-delà, l'avance de l'arrivée sur le temps réel peut dépasser 100 ms de l'excès de la rafale (doc de `ArrivalClock::ceiling`). *M8a, Tâche 9 (2026-12-21)* : le seuil est désormais 1 s au débit médian **et** 10 fois la plus grosse rafale déjà vue (RPT.ARRIVAL.02, `bars_vbr`) ; une image I comme les précédentes ne lève plus le plafond.
- **Clés d'état périmées** : un PID passé dans un autre programme garde sa ligne d'état sous l'ancien programme (§8.5). Deux lignes d'un même (indicateur, PID) sont possibles ; le filtrage revient à l'interface (M5/M6).
- **Lancement à la demande** (§1) : à l'ouverture, ni contrôle ni débit ne tourne. L'interface (M6) devra proposer de lancer l'analyse, ou la lancer elle-même après l'indexation (une seconde lecture du fichier, coûteuse sur NFS).

## 7. Mesures restant à faire

- **Côté interface (e2e)** : PERF.JOB.01 (navigation pendant l'analyse, annulation, résultats partiels consultables), TS.TR.PARTIAL.01 (publication au moins une fois par seconde), TS.TR.VIEW.01, TS.BR.02, NAV.ERR.01, RPT.NAV.01. En M6/M7.
- **NFS** : la réanalyse relit tout le fichier (lecture directe comptée, hors cache de navigation). Non mesurée sur NFS ; `tools/nfs-bench/run.sh`, lancé par le porteur (07 §7).
- **Corpus privé** (07 §7) : toujours vide. Il manque de vrais flux broadcast CBR (2.4 évaluable sur un vrai multiplex), des flux à défauts réels et des MPTS à plusieurs PID de PCR qui se taisent.
- **Coût des greffons** : la cause des surcoûts du §1 (98 % pour les contrôles sur `uhd_big`) n'est pas profilée. Un profil pourrait les ramener sous 10 % et permettre de revenir au lancement avec l'indexation (§1.3).
- **2 h réelles** : les projections du §4.3 sont extrapolées depuis 1 h.

## 8. Décisions de conception prises pendant l'exécution

Ce sont des arbitrages du contrôleur pendant l'exécution du plan (`.superpowers/sdd/…/progress.md`). Ils complètent ou remplacent des choix du plan.

### 8.1 Horloge d'arrivée (remplace le choix « Horloge d'arrivée » du plan)

Le plan intégrait le temps au débit médian des 15 derniers intervalles du PID de référence, sans lire la valeur des PCR. Sur un TS à débit variable (la plupart des TS FFmpeg), cela donnait des débits faux de −17 % à +11 %, de faux 2.3a sur des intervalles de 40,000 ms et des 2.3a manqués (Tâche 13). La règle en vigueur est documentée dans `crates/ma-ts/src/clock.rs` (`ArrivalClock`) :

- **Temps des PCR de référence**, ré-ancré à chaque intervalle valide (sans `discontinuity_indicator`, 0 < ΔPCR ≤ 100 ms, Δoctets > 0) : `T_k = T_{k−1} + ΔPCR` (ISO/IEC 13818-1 §2.4.2.2 : l'instant d'un octet est donné par les PCR, interpolé entre deux PCR).
- **Entre deux PCR**, extrapolation au **débit médian** des 15 derniers intervalles valides (leur moyenne tant qu'il y en a moins de 3), jamais au débit d'un seul intervalle. L'extrapolation est **plafonnée à `T_k + 100 ms`** : au-delà, le PCR suivant est forcément invalide ou absent. Le plafond ne se lève que par le temps des PCR d'un autre PID de PCR, ou après 1 s d'octets au débit médian (PCR perdu). L'arrivée ne décroît jamais (plancher).
- **Intervalle invalide** (saut, recul, plus de 100 ms, indicateur) : il est compté au débit médian, `T_k = T_{k−1} + Δo × débit médian`. Un PCR faux ne déplace donc pas l'horloge ; un PCR aberrant isolé est rattrapé par l'intervalle k−2 → k.
- **Bascule de référence sans saut** : si la référence se tait pendant 1 s d'arrivée alors qu'un autre PID porte des PCR, la référence passe à celui-ci, au temps de l'arrivée rendue en ce point (plafonnée).
- **Temps de référence** exposé aux observateurs (`ArrivalClock::reference_time`, `PacketObserver::reference_time`) : borne basse honnête du temps réel, pour juger un autre PID sans dépendre de l'extrapolation.

Hypothèse et limites : §6.

### 8.2 Confirmation du 2.3a

- L'échéance (dernier PCR + 40 ms d'arrivée) franchie donne une **candidate**, pas une occurrence. Une arrivée extrapolée peut franchir l'échéance sur un intervalle de 40,000 ms exactement.
- La candidate est **confirmée au PCR suivant du PID** si l'intervalle mesuré dépasse le seuil : le ΔPCR du PID quand l'intervalle est valide (temps du programme) ; sinon la durée de ses octets au débit médian du PID, ou l'écart d'arrivée. Sinon, elle est oubliée.
- **Confirmation anticipée**, sans attendre le PCR suivant (PCR arrêté : l'état se voit pendant la passe) :
  - pour le PID de référence, quand l'arrivée dépasse le PCR précédent de 40 ms + 100 ms et que le plafond de l'horloge a été levé ;
  - pour un autre PID, quand **le temps de référence et l'arrivée** la donnent tous les deux (chaque preuve couvre le défaut de l'autre).

  Un PCR arrêté est ainsi signalé en environ 1 s d'arrivée.
- **Une seule occurrence par trou** : le PCR de reprise ne redonne pas un trou déjà confirmé. À la fin du flux, une candidate n'est confirmée que si les octets qui suivent le dernier PCR durent plus de 40 ms au débit médian du PID.

### 8.3 Oracle de débits pondéré

`tsanalyze` donne la **moyenne non pondérée** des débits des intervalles de PCR. Elle a été vérifiée à l'unité près sur 4 fichiers. Elle est biaisée sur un débit variable : +14,6 % face au débit vrai sur `hevc_720p_open_gop`. L'oracle des débits est donc `ma_testkit::tsduck_pid_mean_rates` : les parts en paquets de `tsanalyze` × les paquets des intervalles valides / leur durée en PCR (`pcrextract`), soit ISO/IEC 13818-1 §2.4.2.2, éq. 2-4, sommée. Il est ramené à l'étendue que mesure l'analyseur ; les octets après le dernier PCR sont extrapolés au débit médian, comme par l'horloge. Tout le corpus est à 1 % près, sans écart consigné.

### 8.4 Messages ajoutés hors fiche (acceptés par arbitrage)

| Identifiant | Paramètres | Indicateur | Raison |
|---|---|---|---|
| `tr-sync-offgrid` | `skipped` | 1.2 | Reprise hors grille (`ScanEvent::Resync`) : aucun octet de synchro n'a été lu à citer, seulement le nombre d'octets parasites (Tâche 7). |
| `tr-pmt-budget` | `program` (Info) | — | PMT refusée ou évincée : budget de déclarations plein, ou plafond de 32 programmes déclarants par PID atteint (§4.2, Tâche 7). |
| `tr-pts-absent` | `limit_ms`, `since_packet` | 2.5 | Aucun PTS depuis la PMT qui déclare le flux : il n'y a pas de `last_pts` à citer (Tâche 9). |
| `tr-pcr-absent` | `limit_ms`, `since_packet` | 2.3a | Aucun PCR sur un PID de PCR depuis la PMT qui le déclare : il n'y a pas d'intervalle à mesurer (revue finale, I3). |

Le catalogue du plan (Tâches 7 et 9) les mentionne désormais. La spec n'a pas de catalogue de messages.

### 8.5 Autres arbitrages consignés

- **1.1 et 1.2 sans PID** : ce sont des états du multiplex, et l'en-tête d'un créneau faux n'est pas fiable. C'est un écart à la lettre « chaque message porte `.pid` » du plan (Tâche 7), signalé dans son catalogue.
- **Clés d'état périmées gardées** : quand un PID passe dans un autre programme, sa ligne d'état sous l'ancien programme reste en base, car elle était vraie pour sa période. Le filtrage revient à l'interface (Tâche 12, `TransportAnalysis::states`).
- **2.6 différé d'une seconde** (revue finale, I2) : le premier paquet embrouillé d'un PID sans CAT valide vue n'est qu'une candidate. Elle est donnée, à sa position d'origine, si aucune CAT valide n'arrive dans la seconde d'arrivée qui suit (ou à la fin du flux) : une capture qui commence juste avant sa première CAT ne donne plus de faux 2.6.
- **2.3b dès deux PCR** sur le PID, sans horloge d'arrivée (C14) ; **compteur 1.3 dès la 1re arrivée** et non dès la 1re PAT (Tâche 8).
- **Lancement** (§1.3) : à la demande pour les deux greffons.

## 9. Machine, séries et fichiers bruts

**Charge.** Machine calme pendant toute la session. `uptime` avant et après chaque série :

| Série | Avant | Après |
|---|---|---|
| §1 lancement (40 exécutions + 2 chauffes) | 22 h 32 : 0,72 / 0,95 / 0,86 | 22 h 40 : 0,91 / 0,98 / 0,92 |
| §2 navigation (12 + 1 chauffe) | 22 h 40 : 0,42 / 0,83 / 0,87 | 23 h 03 : 9,14 / 4,76 / 3,18 (exécutions logicielles) |
| §3 PERF.JOB.01 (18) | 23 h 03 : 8,04 / 4,67 / 3,17 (attente < 1,5 avant chaque exécution) | 23 h 16 : 1,01 / 1,35 / 1,94 |
| §3 réanalyse seule (6) | 23 h 16 : 1,01 / 1,35 / 1,94 | 23 h 20 : 1,03 / 1,23 / 1,76 |
| §3.4 5 M de messages (2) | 23 h 20 : 0,87 / 1,19 / 1,74 | 23 h 22 : 1,15 / 1,19 / 1,67 |
| §3.4 test `five_million_messages_page_fast` | 23 h 23 : 1,15 / 1,19 / 1,67 | 23 h 24 : 1,81 / 1,38 / 1,70 |

`/proc/loadavg` et les 5 processus les plus gourmands (`top`, 2e relevé à 1 s) sont relevés avant et après chaque exécution (`machine.log`). Aucun processus tiers au-delà de 50 % hors PyCharm, 4 relevés sur 156. Compilations pendant la campagne : aucune pendant une série, mais `tr_bench` a été recompilé à 22:40:53, entre la série du §1 et celle du §2 (avec un clippy ciblé juste avant). Le seul changement est l'ajout du champ JSON `summary` (occurrences par indicateur, 20 premières), lu par une requête `summary` après la fin de l'analyse mesurée : le chemin mesuré n'a pas changé, mais les JSON de `launch/` (§1) n'ont pas ce champ. Le 1er binaire avait déjà reçu, avant la série du §1, le correctif d'affichage des états (`Complete` au lieu de `Some(Complete)`). Le test du §3.4 (23:23) était déjà compilé et n'a fait que tourner.

**Fichiers bruts** (non versionnés, `target/bench/m3/`) :

| Mesure | Fichiers |
|---|---|
| Règle de lancement (§1) | `launch/{uhd_big,mpts_long}-{oo,to,ob,tb}-{1..5}.json`, `launch/warm-*.json`, `step1.sh`, `analyze1.py` |
| Navigation (§2) | `nav/{auto,sw}-{on,off}-{1,2,3}.json` (latences brutes `"ms"`), `step2.sh`, `analyze2.py` |
| PERF.JOB.01 (§3) | `job/{uhd_big,mpts_long}-{reanalyze,reanalyzeonly,cancel,cancelopen}-{1,2,3}.json`, `step3.sh`, `step3b.sh`, `analyze3.py` |
| 5 M de messages (§3.4) | `report/report-5M-{1,2}.json`, `step5.sh` |
| Charge | `machine.log`, `launch.csv`, `step*.uptime`, `lib.sh` |
| CI | `ci.log` (1er passage, rouge), `ci2.log` (2e passage, vert) |

**CI** (`cargo xtask ci`) :

- **1er passage**, de 23 h 28 à 23 h 33, lancé au calme (charge de 0,92, puis la CI charge elle-même la machine jusqu'à 6,9) : **rouge** à l'étape des tests. 1 077 tests sur 1 078 passent, mais `message_flood_keeps_memory_bounded` (`ma-ts`) échoue : +8 Mio de VmHWM entre 200 000 et 400 000 messages (49 → 57 Mio), en parallèle des autres tests. Lancé seul 3 fois juste après, il passe à +4 à +5 Mio (43–44 → 48 Mio). C'est le test de minutage connu (registre, Tâches 5 à 13) ; il n'est pas corrigé ici.
- **2e passage**, de 23 h 35 à 23 h 43, lancé à une charge de 0,92 : **vert** en 8 min 13 s. 1 078 tests passent, 3 sont ignorés, en 254 s. Les tests de minutage passent tous : `five_million_messages_page_fast` en 156 s, `message_flood_keeps_memory_bounded`, `abandon_during_first_frame_wait_closes_the_file`, `flood_keeps_exact_summary_under_default_mute`, `sparse_tracks_are_never_complete_too_early`. Fuzzing court : 9 cibles × 20 s, dont `tr_analyzer` et `ts_scan_events`, sans plantage. Traçabilité : 115 exigences, 124 liens.

| Crate | Lignes couvertes |
|---|---|
| `ma-bits` / `ma-core` / `ma-decode` / `ma-es` | 99,1 % / 100 % / 98,4 % / 98,6 % |
| `ma-ffmpeg` / `ma-io` / `ma-open` / `ma-store` | 94,5 % / 98,8 % / 94,1 % / 97,0 % |
| `ma-testkit` / **`ma-tr101290`** / `ma-ts` | 96,3 % / **98,1 %** / 98,8 % |
| `ma-trace` | 89,4 % (inchangé depuis M2a) |

Matrice (`target/trace/matrix.md`) : les 13 indicateurs, TS.TR.TEI.01 et TS.ORACLE.01 sont `implemented` et couverts (✓). TS.TR.CFG.01 et TS.BR.01 sont couverts au niveau `unit` et restent `validated` (`ui` à faire), comme PERF.JOB.01 (`e2e` à faire).


