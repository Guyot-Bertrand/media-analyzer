# Mesures de M4 : syntaxe vidéo H.264, HEVC et MPEG-2

> Plan : `docs/superpowers/plans/2026-12-04-mvp-m4-syntaxe-video.md` (Tâche 17). Spec : `docs/superpowers/specs/2026-12-04-m4-syntaxe-video-design.md`. Branche `mvp/m4-syntaxe-video`.
> Date : 2026-12-06, de 10 h 00 à 10 h 12 pour les séries mesurées (§1 à §3, §5), puis fuzzing long (10 h 12 à 10 h 22) et CI (10 h 25 à 10 h 36). Suite de `09-mesures-m3.md`.
> Machine de référence : Intel NUC, i7-10710U (12 fils), 31 Gio de RAM (19 Gio disponibles, les fichiers tiennent dans le cache de pages), Ubuntu 24.04, FFmpeg 6.1.
> Fichiers : `uhd_big` (TS HEVC Main 10, 3840×2160, 50 i/s, 62 000 images, 4 056 183 096 octets, SPTS) et `mpts_long` (TS de 1 h, 6 programmes H.264 + MPEG-1 Layer II + AC-3, 1 598 916 312 octets, 540 000 images), comme en 08 et 09. ES bruts tirés de ces deux fichiers pour la règle sur un ES (§1.4).
> Mesures sur **disque local, cache de pages chaud** (chaque fichier lu une fois avant sa série), base de travail dans `target/work` (même disque). **Machine calme** : charge sur 1 min de 0,43 à 0,99 au lancement de chacune des 69 exécutions mesurées (attente d'une charge < 1,5 avant chacune, `top` relevé avant et après). JSON bruts : `target/bench/m4/` (non versionné, §9).

## Verdict

**M4 est implémenté. Le contrôle de syntaxe est lancé à la demande** (`DEFAULT_SYNTAX_LAUNCH = Launch::OnDemand`) : greffé sur l'indexation, il la ralentit de **+12,0 %** sur `uhd_big`, au-delà de la règle des 10 % (D14, §1).

- **Règle des 10 %** (D14, spec §2.2 et §3.1), face à `main` à c988648 : lecture d'index seule (`IndexOnly`, toujours faite) **+7,8 %** sur `uhd_big` et **+1,2 %** sur `mpts_long` ; contrôle complet (`Full`) **+12,0 %** et **+4,7 %**. La lecture d'index seule reste sous 10 % : la bascule suffit, sans arrêt pour consulter le porteur. Sur un ES brut (pour information) : +6,4 % et +12,2 % sur l'ES HEVC de `uhd_big`, +15,0 % et +105 % sur un ES H.264 court (§1.4).
- **Contrôle à la demande** (§2) : `uhd_big` en **4,0 à 4,1 s**, `mpts_long` en **3,1 à 3,4 s**, soit à peu près la durée d'une indexation (3,9 et 4,3 s en `Full`). Annulation en **0,07 à 0,13 ms** (état `Cancelled` lisible au retour), fil arrêté en 0,35 ms au plus.
- **Accès à la demande** (§3, `uhd_big`) : arbre d'une image (`frame`) p95 **0,7 à 1,5 ms** ; données avec POC (`data`) p95 **7,7 à 8,8 ms** en accès au hasard (parcours depuis le point de reprise, 25 AU lues en plus par image en moyenne), **0,75 à 0,79 ms** en pas consécutifs ; max 10,2 ms. Aucun p95 au-delà de 100 ms pour ces deux accès ; `stats` (hors protocole) prend 390 à 460 ms au premier appel sur `mpts_long` (§3.2).
- **Mémoire** (PERF.INDEX.02) : `uhd_big` en contrôle complet, **18,3 à 18,8 Mio** de VmHWM pour une limite de 200 Mo, comme sans syntaxe ; 19,1 à 19,5 Mio avec un contrôle à la demande. La table `param_sets` a 3 lignes sur `uhd_big` et 12 sur `mpts_long` ; la base ne grossit pas (§5).
- **Exactitude** (§4) : 65 flux de conformité ITU-T (31 H.264, 34 HEVC) lus sans faute ; 62 égaux à `trace_headers` aux écarts consignés près, chacun justifié par la norme ; index identique à celui de c988648 sur tout le corpus, sauf 4 tranches de `tr_pcr` (PTS d'index corrigé, égal au PTS du flux) ; les 3 flux corrompus du corpus donnent exactement les messages attendus.
- **Fuzzing long** (§6, SYN.ROBUST.01) : 6 cibles × 600 s, sans plantage ni écart rapide/détaillé.

## 1. Règle des 10 %

### 1.1 Protocole

```
cargo build --release -p ma-ts --example index_bench                       # binaire m4 (branche)
(cd target/bench/m4/base && cargo build --release -p ma-ts --example index_bench)  # binaire base (c988648)
MA_WORK_DIR=target/work <base>/index_bench --file <ts> --json <out>
MA_WORK_DIR=target/work target/release/examples/index_bench --file <ts> --syntax index|full --json <out>
```

- **Référence** (`base`) : `main` à c988648, dans un worktree (`git worktree add target/bench/m4/base c988648`). Son `index_bench` n'a pas `--syntax` : il se lance sans (décision F28).
- **`index_bench --syntax full|index`** (Tâche 17) : `TsFile::start_with_syntax`, au niveau `SyntaxLevel::Full` (contrôle complet : en-tête de chaque tranche, fautes en messages, analyse `Syntax`) ou `IndexOnly` (jeux de paramètres et 1re tranche, aucune faute : c'est ce que fait l'indexation en lancement `OnDemand`). Champs ajoutés au JSON : `syntax`, `syntax_messages` (messages de famille `Syntax`), `param_sets` (lignes de la table). `index_ms` va de la sonde au retour de `join` (tout validé en base), comme en 08.
- Les trois binaires sont construits avant les séries ; aucune compilation pendant une série.
- Trois configurations, `base`, `index`, `full` ; `uhd_big` puis `mpts_long` ; une chauffe hors mesure (`base`) ; séries alternées (`base index full` aux exécutions impaires, `full index base` aux paires), 5 exécutions chacune. **Surcoût** d'une configuration = médiane de son `index_ms` / médiane de `base` − 1.

### 1.2 Résultats

Durées en ms ; médiane en gras.

| Fichier | Config. | `index_ms` (exécutions 1 à 5) | Médiane | max/min | Surcoût |
|---|---|---|---|---|---|
| `uhd_big` | base | 3 646 ; 3 472 ; 3 475 ; 3 459 ; 3 494 | **3 475** | 1,054 | — |
| `uhd_big` | index | 3 770 ; 3 764 ; 3 738 ; 3 740 ; 3 747 | **3 747** | 1,009 | **+7,8 %** |
| `uhd_big` | full | 3 885 ; 3 954 ; 3 882 ; 3 902 ; 3 891 | **3 891** | 1,019 | **+12,0 %** |
| `mpts_long` | base | 3 784 ; 3 959 ; 4 063 ; 4 063 ; 4 077 | **4 063** | 1,078 | — |
| `mpts_long` | index | 3 897 ; 4 125 ; 4 112 ; 4 075 ; 4 469 | **4 112** | 1,147 | **+1,2 %** |
| `mpts_long` | full | 3 991 ; 3 906 ; 4 330 ; 4 252 ; 4 279 | **4 252** | 1,108 | **+4,7 %** |

- **Le contrôle complet dépasse 10 % sur `uhd_big`** (+12,0 %). Il faudrait une référence de 3 537 ms (au lieu de 3 475) pour passer sous la barre ; la 1re exécution `base` (3 646 ms, après 110 s d'attente de la charge) est la plus lente et ne change pas la médiane.
- **Aucune faute** sur ces deux fichiers (`syntax_messages` = 0) : le surcoût est de la lecture, pas de l'écriture de messages. Les index sont identiques (62 000 et 540 000 images ; lignes écrites 74 400 → 74 403 et 2 395 812 → 2 395 824 : les lignes `param_sets`).
- **Où va le coût** (non profilé : la lecture d'index seule reste sous 10 %, D14 ne le demande pas). Sur `uhd_big`, `IndexOnly` coûte environ 270 ms, soit 4,4 µs par image (découpeur sur `ma-h265`, jeux de paramètres lus et écrits, empreintes, copie de la 1re tranche jusqu'à 1 024 octets, D2) ; `Full` ajoute 140 ms, soit 2,3 µs par image (en-tête de chaque tranche, faute rattachée à l'entrée). L'écrivain n'y est pour rien : 55 à 63 ms de travail dans toutes les configurations. Sur `mpts_long`, l'écrivain est saturé dès la référence (3,7 s de travail sur 4,1 s, file 16/16, comme en 08 §3 et 09 §1.2) : l'indexeur l'attend, et une partie de son calcul supplémentaire est masquée. Le +4,7 % de `mpts_long` sous-estime donc le coût de calcul de la syntaxe H.264 (voir l'ES du §1.4).

### 1.3 Décision appliquée

Le contrôle complet dépasse 10 % sur `uhd_big` : **il passe à la demande**. Dans `crates/ma-open/src/registry.rs` (où vit la constante, et non `syntax.rs` comme l'écrivait le plan), `DEFAULT_SYNTAX_LAUNCH` vaut `Launch::OnDemand`, avec un renvoi vers ce paragraphe. `Registry::mvp()`, `OpenOptions::default()`, `TsReader::default()` et `EsReader::default()` indexent donc en `SyntaxLevel::IndexOnly` : jeux de paramètres en base (arbres, données d'image et POC disponibles), aucun message de syntaxe tant que `SyntaxAnalysis::check` n'est pas lancé (une seconde lecture des entrées, §2). `Launch::WithIndex` reste disponible par `Registry::mvp_opts`. `TsFile::start` et `EsFile::start` (sans registre) gardent `Full`.

Tests : aucun test ne supposait `WithIndex` par défaut sans le demander. Ceux qui comparent l'indexation en `Full` au contrôle (`on_demand_messages_equal_index_time_messages`, `corrupted_corpus_messages_equal_the_manifest`, `check_reports_progress_to_the_end`…) demandaient déjà leur lancement explicitement (`open_launch`) ; `ma-open` passe entier avec le nouveau défaut (106 tests). Les tests d'arbres et de données ouvrent par `Registry::mvp()` : ils tournent désormais sur une indexation `IndexOnly`, le cas réel. `default_options_follow_the_default_launch` est renforcé : défaut `OnDemand`, aucune analyse ni aucun message de syntaxe après l'indexation, jeux de paramètres en base, puis messages après `check`.

### 1.4 Sur un ES brut (pour information)

Le ledger de la Tâche 11 demandait le coût du découpage d'un ES brut en morceaux de 512 octets (`PUSH_BLOCK`). `index_bench` ne lit que des TS : la mesure passe par `syntax_bench --mode es-index --syntax index|full` (nouvel exemple de `ma-open`, `EsFile::start_with_syntax`) et, pour la référence, par un exemple jumeau compilé dans le worktree de c988648 (`EsFile::start` ; source gardée dans `target/bench/m4/es_index_base.rs`, non versionnée). Même protocole qu'au §1.1. ES extraits par `ffmpeg -c copy` : `uhd_big.hevc` (3 957 942 298 octets, 62 000 images) et `mpts_long_p1.h264` (vidéo du programme 1 de `mpts_long`, 90 672 562 octets, 90 000 images).

Durées en ms ; médiane en gras. L'ES H.264 est donné au dixième : ses surcoûts sont calculés sur ces médianes.

| ES | Config. | `index_ms` (exécutions 1 à 5) | Médiane | max/min | Surcoût |
|---|---|---|---|---|---|
| `uhd_big.hevc` | base | 2 476 ; 2 216 ; 2 385 ; 2 350 ; 2 398 | **2 385** | 1,117 | — |
| `uhd_big.hevc` | index | 2 517 ; 2 554 ; 2 538 ; 2 579 ; 2 435 | **2 538** | 1,059 | +6,4 % |
| `uhd_big.hevc` | full | 2 735 ; 2 648 ; 2 677 ; 2 680 ; 2 535 | **2 677** | 1,079 | +12,2 % |
| `mpts_long_p1.h264` | base | 102,7 ; 101,6 ; 106,9 ; 100,5 ; 107,0 | **102,7** | 1,065 | — |
| `mpts_long_p1.h264` | index | 118,7 ; 115,3 ; 118,1 ; 114,8 ; 125,6 | **118,1** | 1,094 | +15,0 % |
| `mpts_long_p1.h264` | full | 196,0 ; 218,9 ; 220,1 ; 210,5 ; 196,4 | **210,5** | 1,123 | +105,0 % |

- L'ES HEVC suit le TS (+6,4 % et +12,2 %, contre +7,8 % et +12,0 %) : les `push` de 512 octets ne coûtent pas plus que les 184 octets d'un paquet TS.
- L'ES H.264 est court (100 ms) : 15 ms et 108 ms de plus pour 90 000 images, soit 0,17 et 1,2 µs par image. En relatif, le contrôle complet double l'indexation, car l'indexation de référence d'un ES H.264 à faible débit (2,5 Mo/s) ne fait presque rien d'autre que chercher les codes de début. C'est le même coût par image que celui que le TS `mpts_long` masque derrière l'écrivain (§1.2). La décision du §1.3 vaut aussi pour les ES bruts (`EsReader::default()`).

## 2. Contrôle à la demande

### 2.1 Protocole

```
cargo build --release -p ma-open --example syntax_bench
MA_WORK_DIR=target/work target/release/examples/syntax_bench --mode check --file <ts> --cancel-after-ms 1000 --json <out>
```

`syntax_bench --mode check` (Tâche 17) ouvre le fichier par le registre en `Launch::OnDemand`, attend la fin de l'indexation (`index_ms`), puis lance `SyntaxAnalysis::check` et attend sa fin (`check_ms`, du lancement au retour de `wait`). Puis il relance un contrôle, l'annule 1 s après (`cancel`), et mesure le retour de `cancel` (`cancel_ms` : l'état `Cancelled` est alors validé en base et lisible) et l'arrêt du fil (`cancel_idle_ms`, retour de `wait`). 3 exécutions par fichier.

### 2.2 Résultats

| Fichier | Indexation (`OnDemand`) | Contrôle | Messages | `cancel_ms` | `cancel_idle_ms` | Avancement à l'annulation |
|---|---|---|---|---|---|---|
| `uhd_big` | 4 293 ; 4 319 ; 4 100 | **4 141 ; 4 045 ; 4 112** | 0 | 0,13 ; 0,07 ; 0,11 | 0,35 ; 0,12 ; 0,22 | 24 à 26 % |
| `mpts_long` | 4 795 ; 4 486 ; 4 480 | **3 372 ; 3 233 ; 3 104** | 0 | 0,09 ; 0,13 ; 0,11 | 0,14 ; 0,19 ; 0,22 | 30 à 33 % |

- **Durée** : le contrôle relit les entrées de l'index et les repasse dans un découpeur en `Full`. Sur `uhd_big`, il dure à peu près autant qu'une indexation complète en `Full` (3,9 s, §1.2) ; sur `mpts_long`, moins (3,1 à 3,4 s contre 4,3 s), car il n'écrit que ses messages et n'attend pas l'écrivain. L'indexation passe par le registre, qui attend la fin par sondage (`progress`) ; elle n'est pas comparable à la milliseconde près avec le §1.
- **Annulation < 500 ms** : vérifié avec une marge de plus de 1 000 fois (0,13 ms au plus pour l'état lisible, 0,35 ms pour l'arrêt du fil). Le fil consulte l'annulation à chaque entrée.
- **Mémoire** : 19,1 à 19,5 Mio (`uhd_big`), 65,6 à 67,6 Mio (`mpts_long`) de VmHWM sur toute l'exécution (indexation et deux contrôles).

### 2.3 Écarts admis avec l'indexation (F7, Tâche 15)

Les messages du contrôle égalent ceux de l'indexation en `Full` (même découpeur, même `SyntaxEvents`, mêmes positions : tests `on_demand_messages_equal_index_time_messages` et `corrupted_corpus_messages_equal_the_manifest`), sauf :

- les octets hors de toute entrée de l'index (AU écartées, unités après la dernière image) ne sont pas relus ;
- un PID qui réapparaît garde un seul découpeur pendant `check`, quand l'indexation en crée un nouveau ;
- la file d'attente de `check` compte les jeux de paramètres comme l'indexation (même borne de 4 096 événements et 4 Mio, donc mêmes fautes libérées d'avance), puis les jette (ils sont déjà en base).

## 3. Accès à la demande (arbres, données, POC)

### 3.1 Protocole

```
MA_WORK_DIR=target/work target/release/examples/syntax_bench --mode access --file uhd_big.ts --steps 200 --seed 17 --json <out>
```

Index complet, puis sur la piste vidéo : 200 images tirées au hasard (générateur congruentiel, graine 17, même tirage aux 3 exécutions), puis 200 pas consécutifs depuis l'image 31 000. Pour chaque image : durée de `SyntaxAccess::frame` (octets de l'entrée, jeux en vigueur lus en base, arbres des unités) puis de `SyntaxAccess::data` (données de séquence et d'image, grilles, POC calculé depuis le point de reprise, D8). Le parcours de POC est gardé entre deux appels : en pas consécutifs il se prolonge (une AU de plus), au hasard il repart en général du point de reprise (parcours froid). 3 exécutions.

### 3.2 Résultats

Durées en ms : p50 / p95 / max des 3 exécutions.

| Accès | `frame` | `data` (POC compris) | AU lues (200 images) |
|---|---|---|---|
| Au hasard (parcours froid) | 0,74–0,80 / **1,30–1,47** / 2,47–2,95 | 4,68–4,91 / **7,72–8,76** / 8,78–10,23 | 5 449 |
| Pas consécutifs (parcours prolongé) | 0,36–0,37 / **0,67–0,83** / 1,27–1,28 | 0,43–0,44 / **0,75–0,79** / 1,24–1,40 | 400 |

- Un POC est rendu pour toutes les images (`no_poc` = 0). Au hasard, `data` lit en moyenne 25 AU de plus que l'image (5 449 lectures pour 200 arbres et 200 données) (le GOP de `uhd_big` fait 50 images) ; c'est l'essentiel de son coût. En pas consécutifs, elle n'en lit aucune de plus.
- **Aucun p95 au-delà de 100 ms pour `frame` et `data`** (le plus haut : 8,8 ms). Ces valeurs sont données pour M5 ; aucune exigence ne les borne.
- **`SyntaxAccess::stats` n'est pas dans ce protocole** et dépasse 100 ms : linéaire en nombre d'images, 390 à 460 ms sur les 90 000 images du programme 1 de `mpts_long`, 155 à 160 ms sur `uhd_big` (revue finale). Depuis la revue finale, seul le premier appel lit toutes les entrées ; les suivants ne lisent que celles publiées depuis. Inscrit dans les reports de 05 (M5).
- VmHWM : 86,8 Mio, dont, pour l'essentiel, le cache de blocs de la source de navigation (64 blocs de 1 Mio), sous la limite de PERF.INDEX.02, qui vise l'indexation.

## 4. Exactitude

Elle est prouvée par les tests des Tâches 3 à 16, au niveau `unit` (`cargo xtask ci`).

### 4.1 Flux de conformité (D9) et `trace_headers`

Corpus `corpus/public.toml` : archives officielles ITU-T (JVT pour H.264, JCT-VC pour HEVC), empreintes figées, aucun repli FATE. **31 flux H.264 (12,7 Mo gardés) et 34 flux HEVC (12,4 Mo)**, 25 Mo en tout dans le cache (D9 visait 30 et 32, moins de 100 Mo).

- **Couverture** (catégories `covers` du manifeste) : H.264 Baseline, Main, High, High 10 et 4:2:2 ; CAVLC et CABAC ; tranches multiples, FMO (3 flux), ASO (1), PAFF (4), MBAFF (5), champs (3), B, références multiples, réordonnancement de listes, MMCO et références à long terme, prédiction pondérée, AUD, SEI, VUI et HRD, transformée 8×8 et listes de quantification. HEVC tranches multiples et dépendantes, points d'entrée et WPP, tiles uniformes (2) et explicites (3), jeux multiples et identifiants de VPS, sous-couches, listes de quantification, RPS inter et long terme, CRA, BLA et fin de séquence, types de NAL, POC, VUI, HRD et SEI, remplissage, `output_flag`, fenêtre de conformité, données d'extension, Main 10, extensions de plage (4:2:2, 4:4:4).
- **`conformance_streams_have_no_fault`** (`ma-h264`, `ma-h265`) : les 65 flux sont lus sans aucune faute, sans `expected_fault`.
- **`conformance_streams_match_trace_headers`** : 62 flux (30 H.264, 32 HEVC) ont des arbres égaux à ceux de `trace_headers` (FFmpeg 6.1), nom, valeur, offset et longueur de chaque champ, aux écarts consignés près. Trois flux sont lus par le test des fautes seulement (`trace = false`), car FFmpeg 6.1 n'en tire rien : `FM2_SVA_C` (FMO à trois groupes, « FMO is not implemented »), `VPSSPSPPS_A_MainConcept_1` (PPS avant leur SPS, refusés par la CBS de FFmpeg, ordre permis par H.265 §7.4.2.4.2), `Bitdepth_A_RExt_Sony_1` (profondeurs de luminance et de chrominance différentes). Chacun est remplacé pour l'égalité par un flux de même catégorie (`BA3_SVA_C`, `SLIST_D_Sony_9`, `GENERAL_8b_444_RExt_Sony_2`).
- **`tiles_conformance_streams_have_consistent_grids`** (`ma-h265`) : grilles de tranches et de tiles cohérentes sur les flux à tiles (IMG.GRID.01, D12).
- **Corpus généré** (`trace_oracle` de chaque crate) : les ES et TS H.264, HEVC et MPEG-2 du corpus, `uhd_big` compris, égaux à `trace_headers`. MPEG-2 n'a pas de suite de conformité ITU-T dans le corpus : il est vérifié sur le corpus généré et sur des flux synthétiques (extensions de quantification, données utilisateur).

**Écarts consignés.** Un écart qui ne sert plus fait échouer le test. Aucun ne masque une valeur : ce sont des noms ou des découpages de champs différents.

| Où | Unité | Champ | Justification |
|---|---|---|---|
| `GAPS` H.264 | SPS | `gaps_in_frame_num_*` | FFmpeg dit `gaps_in_frame_num_allowed_flag`, la norme (§7.3.2.1.1) `gaps_in_frame_num_value_allowed_flag`, nom gardé. |
| `GAPS` H.264 et HEVC | User Data Unregistered | `user_data_payload_byte*` | FFmpeg détaille chaque octet ; chez nous, une feuille opaque (charge libre de l'encodeur). |
| `GAPS` HEVC | toutes | `general_reserved_zero_35bits` | FFmpeg lit les champs réservés de plus de 32 bits en deux morceaux ; la norme (§7.3.3) en fait un seul élément u(35). |
| `GAPS` MPEG-2 | GOP | `time_code*`, `drop_frame_flag`, `marker_bit` | FFmpeg lit `time_code` d'un bloc de 25 bits ; nous le détaillons (table 6-11) pour l'affichage. |
| `SYNTHETIC_GAPS` MPEG-2 | Quant Matrix Extension, User Data | `intra_quantiser_matrix*`, `chroma_intra_quantiser_matrix*`, `user_data*`, `user_identifier`… | FFmpeg 6.1 nomme la matrice chroma comme la matrice intra (§6.2.3.2) ; FFmpeg détaille chaque octet de `user_data`, nous les structures reconnues (« DTG1 », « GA94 ») puis une feuille opaque. |
| `trace_gap` (7 flux HEVC) | toutes | `general_reserved_zero_43bits`, `_34bits` | Même découpage en deux morceaux (u(43) ou u(34), §7.3.3, profils sans drapeau Main 10 ou extensions de plage). |
| `trace_gap` (`SLPPLP_A`) | toutes | `sub_layer_reserved_zero_*` | u(43) par sous-couche (§7.3.3), lu en deux morceaux sans indice par FFmpeg. |
| `trace_gap` (3 flux) | Slice Segment Header | `chroma_offset_l*`, `delta_chroma_offset_l*` | FFmpeg nomme `chroma_offset_lX` l'élément codé que la norme (§7.3.6.3) nomme `delta_chroma_offset_lX`. |
| `trace_gap` (`PS_B_VIDYO_3`) | SPS | `extension_data` | FFmpeg imprime bit à bit `sps_extension_data_flag` ; la norme laisse ces bits sans syntaxe (§7.4.3.2.1) : feuille opaque. |
| `trace_gap` (3 flux) | toutes | `scaling_list_delta_coe*` | FFmpeg dit `scaling_list_delta_coeff`, la norme (§7.3.4) `scaling_list_delta_coef`. |
| `trace_gap` (3 flux) | SEI | `bit_equal_to_*`, `payload_bit_equal_to_*` | FFmpeg dit `bit_equal_to_one/zero`, la norme (§7.3.5) `payload_bit_equal_to_one/zero`. |

### 4.2 Garde d'index (Tâche 9)

`index_is_identical_to_c988648` (`crates/ma-open/tests/index_guard.rs`) : l'index de chaque piste vidéo de chaque fichier du corpus (entrées et détail), aux deux niveaux de syntaxe (`IndexOnly`, défaut livré, et `Full`), est celui de c988648, par empreinte de chaque tranche de 64 entrées. **Exceptions : 4**, toutes sur `tr_pcr`, tranches d'entrées 256, 320, 384 et 448 : le PTS d'index des entrées 300 à 499 baisse de 3 600 et égale désormais le PTS du flux (comme `ffprobe`). C'est l'effet du correctif du PTS d'index, hors plan, demandé par le porteur (2026-12-05) : durée d'image figée à l'ouverture d'un segment ouvert par discontinuité (R20), PTS d'une AU sans PTS estimé à sa place de présentation, voie forcée indépendante de la cadence de publication, tête de segment sans PTS recalée sur le 1er PTS réel. **Ces défauts de PTS d'index sont corrigés** ; ils ne sont pas de la dette. Changement de comportement à connaître : une tête sans PTS au début du flux est recalée elle aussi.

### 4.3 Flux corrompus (SYN.ERR.01, SYN.ROBUST.01)

`corrupted_corpus_messages_equal_the_manifest` (`crates/ma-open/tests/syntax.rs`) : chaque fichier `syntax_error` du manifeste donne exactement les messages `[[file.syntax]]` attendus (identifiant, valeur, image, offset), à l'indexation et au contrôle à la demande.

| Fichier | Défaut | Messages attendus |
|---|---|---|
| `syn_sps_reserved.h264` | bits réservés du 1er SPS mis à 3 | `syn-h264-sps-reserved-zero` (valeur 3, image 0, octet 12) |
| `syn_nal_truncated.hevc` | PPS de la 1re image réduit à 3 octets | `syn-unit-truncated` (image 0, octet 88) ; `syn-not-interpretable` une seule fois (PPS 0, octet 2 392, D4 c) |
| `syn_ts_sps_reserved.ts` | même défaut que le 1er, dans les paquets TS | `syn-h264-sps-reserved-zero` (valeur 3, image 0, paquet à l'offset 564) |

### 4.4 Limite du test d'ordre des POC

`poc_order_equals_presentation_order_on_corpus` (`crates/ma-open/tests/syntax.rs`, Tâche 13) trie les entrées de chaque séquence de chaque TS H.264 et HEVC du corpus par POC calculé et retrouve l'ordre de `pres_idx`. Il passe encore quand le calcul HEVC ignore le bouclage de `slice_pic_order_cnt_lsb` (mutation `msb = prevMsb` dans `ma-h265/src/poc.rs`, 2026-12-05) : aucune séquence du corpus ne fait boucler les lsb entre deux points de reprise. Seuls les tests synthétiques prouvent le bouclage : `hevc_poc_wraps_and_ignores_non_tid0` (HEVC), `poc_type0_follows_lsb_and_wraps` et `poc_type2_is_twice_frame_num` (H.264).

### 4.5 CTB de `uhd_big`

Le critère d'acceptation de DATA.SEQ.01 cite des CTB de 64 × 64 pour le TS de référence. Le `uhd_big` du corpus est codé en CTB de 32 × 32 (`log2_min_luma_coding_block_size_minus3` = 1, `log2_diff_max_min_luma_coding_block_size` = 1 chez `trace_headers`) et compte 62 000 images (1 240 s) : `sequence_data_of_the_reference_ts` vérifie la valeur du flux (32), les autres valeurs du critère, et le nombre d'images et la durée contre `ffprobe`. Le critère porte sur l'affichage de la taille de CTB, pas sur la valeur 64 ; régénérer `uhd_big` en CTB 64 toucherait des empreintes figées du corpus.

## 5. Mémoire et disque

Mesures de `index_bench` (§1), 5 exécutions par configuration.

| Fichier | Config. | VmHWM | Base (`.sqlite` + `-wal`) | Lignes écrites | `param_sets` |
|---|---|---|---|---|---|
| `uhd_big` | base | 18,3–18,6 Mio | 10,0–10,2 Mo | 74 400 | — |
| `uhd_big` | index | 18,3–18,8 Mio | 9,9–10,0 Mo | 74 403 | 3 |
| `uhd_big` | **full** | **18,3–18,8 Mio** | 9,7–9,9 Mo | 74 403 | 3 |
| `mpts_long` | base | 63,9–73,2 Mio | 191,2–192,9 Mo | 2 395 812 | — |
| `mpts_long` | index | 64,4–71,0 Mio | 188,8–194,5 Mo | 2 395 824 | 12 |
| `mpts_long` | **full** | **61,3–65,0 Mio** | 190,7–195,5 Mo | 2 395 824 | 12 |

- **PERF.INDEX.02** (< 200 Mo sur `uhd_big`) : **vérifié**, 18,8 Mio au plus en contrôle complet, comme sans syntaxe. L'état de la syntaxe est fixe (tableaux de jeux par identifiant, tampon d'unité ≤ 64 Kio, empreintes, file ≤ 4 096 événements par piste) et rien n'est gardé par image ; les arbres sont reconstruits à la demande (§3). Avec un contrôle à la demande : 19,5 Mio au plus (§2.2).
- **Base** : une ligne `param_sets` par changement de contenu d'un jeu (D3) ; 3 lignes sur `uhd_big` (VPS, SPS, PPS), 12 sur `mpts_long` (SPS et PPS des 6 programmes). La taille de la base ne change pas au-delà de la variance du WAL. Un flux qui redéfinit ses jeux souvent ajouterait une ligne (au plus 64 Kio) par redéfinition.
- `mpts_long` : la mémoire suit le remplissage de la file d'écriture (08 §4.1, 09 §4.1) ; les configurations ne se comparent pas octet pour octet.

## 6. Fuzzing long (SYN.ROBUST.01)

```
cargo xtask fuzz --target <cible> --time 600        # une commande par cible (F17)
```

Le critère de SYN.ROBUST.01 cite aussi le TS : la campagne de 10 min des parseurs TS (`ts_scan`, `ts_index`, 601 s chacune, sans panique) est consignée en M2a (`07-mesures-m2a.md` §5) ; M4 n'a pas touché ces parseurs, dont le fuzzing court (20 s) passe à chaque `cargo xtask ci` (§9). Les six commandes ont tourné en parallèle (une cible par fil ; libFuzzer n'en prend qu'un), après les séries mesurées, corpus de travail persistant (`fuzz/corpus/<cible>`, amorces tirées du corpus, Tâche 16). Les cibles `syn_*` comparent les modes rapide et détaillé (mêmes valeurs, mêmes fautes, invariants de l'arbre) ; les cibles `es_*` poussent l'entrée dans le découpeur d'AU en blocs dont la taille (1 à 251 octets) est choisie par le 1er octet, pour que les frontières de bloc tombent partout.

| Cible | Durée | Amorces | Exécutions | exec/s | `cov` | Résultat |
|---|---|---|---|---|---|---|
| `syn_h264` | 601 s | 542 | 191 161 | 318 | 3 160 | sans plantage |
| `syn_hevc` | 601 s | 584 | 166 837 | 278 | 4 742 | sans plantage |
| `syn_mpeg2` | 601 s | 64 | 1 531 323 | 2 548 | 1 423 | sans plantage |
| `es_h264` | 601 s | 9 | 170 328 | 283 | 1 752 | sans plantage |
| `es_hevc` | 601 s | 4 | 157 918 | 263 | 2 506 | sans plantage |
| `es_mpeg2` | 601 s | 1 | 264 394 | 440 | 974 | sans plantage |

**Aucune panique, aucun écart rapide/détaillé, aucun artefact** (`fuzz/artifacts/<cible>/` vides) ; les six commandes ont rendu 0. `cov` : blocs de base couverts à la fin (libFuzzer). La couverture a progressé face aux 20 s de la Tâche 16 (`syn_h264` 2 967 → 3 160, `syn_hevc` 4 263 → 4 742, `es_h264` 1 604 → 1 752, `es_hevc` 2 143 → 2 506), et à peine pour `syn_mpeg2` (1 397 → 1 423), dont la syntaxe d'en-têtes est petite. Les exécutions par seconde sont celles de six cibles en parallèle sur une machine chargée par elles (charge de 6,6 à la fin).

Le fuzzing de la Tâche 16 avait trouvé deux écarts rapide/détaillé, corrigés : octets restants après `rbsp_trailing_bits` (feuille opaque `rbsp_data`) et NAL de fin de séquence ou de flux non vides (H.264 §7.3.2.5/6, H.265 §7.3.2.6/7 : faute `TRAILING`).

Branche `fix/m4-mineurs` (2026-12-06) : `check_tree` vérifie aussi que chaque nœud tient dans les bits des groupes qui le contiennent (`syn_h264`, `syn_hevc`, `syn_mpeg2`, 61 s chacune, sans plantage) ; 13e cible `es_syntax` (`au_syntax`, `au_data` et ses grilles, `SeqInfo`, `PocWalker` sur les 8 premières AU d'une entrée, sous les jeux d'amorce et ceux de l'entrée), amorcée par le début des trois ES vidéo du corpus : 121 s puis 61 s sans plantage, de 40 à 90 exécutions par seconde selon la session (des arbres détaillés de toutes les unités de chaque AU).

## 7. Limites

Celles qui touchent l'utilisateur :

- **Lancement à la demande** (§1.3) : à l'ouverture, aucun message de syntaxe. Les arbres, les données d'image et le POC sont disponibles dès l'indexation ; les fautes demandent `SyntaxAnalysis::check` (une seconde lecture, environ la durée de l'indexation). L'interface (M5/M6) devra le proposer ou le lancer après l'indexation, comme les contrôles TR 101 290 (09 §1.3).
- **D7, interprétations** : un nom normatif (« High », « IDR_W_RADL », « 4:2:0 ») est un `Interp::Name`, non traduit, comme les noms d'éléments ; ce qui se traduit ou se calcule est un identifiant Fluent (`Interp::Msg`). Écart à la lettre de la spec §3.2, accepté.
- **D8, POC après un point de reprise qui n'est pas un IDR** : calculé avec l'état d'un décodeur qui démarre au point de reprise (`PicOrderCntMsb = 0`, `FrameNumOffset = 0`) ; la valeur peut différer d'un multiple de `MaxPicOrderCntLsb` de celle d'un décodeur parti du début, l'ordre est juste. Au-delà de 4 096 images du point de reprise, POC absent. Le POC devient « inconnu » après une image de référence lue sans son marquage (MMCO 5 possible), jusqu'à la remise à zéro suivante ; le POC de l'image MMCO 5 est sa valeur codée.
- **D10, SEI qui dépendent du SPS** (`pic_timing`, `buffering_period`, `decoding_unit_info`) : détaillées dans l'arbre seulement ; une faute à l'intérieur n'a pas de message au rapport.
- **D11, grilles hors du cas courant** : H.264 avec FMO, la carte des groupes n'est pas calculée (adresse et groupe de chaque tranche, grille marquée `Fmo`) ; MPEG-2, l'abscisse de début d'une tranche n'est pas lue (une tranche = une ligne de macroblocs). M11.
- **D12, IMG.GRID.01** : couvert au niveau `unit` sur des en-têtes synthétiques et les flux de conformité à tiles ; le fichier décodable « 4 slices, 8 tiles » du niveau `ui` est à produire en M6.
- **Extensions non lues** : SVC, MVC, 3D, SCC et multicouche HEVC ; leurs unités sont listées (`Unit::Other`), et `sps_extension_4bits` non nul est suivi d'une feuille opaque.
- **MPEG-1** : sans `sequence_extension`, les en-têtes communs sont lus et le profil vaut « MPEG-1 » ; rien de plus.
- **Vue hexadécimale d'un TS** : `FrameSyntax::au` donne les octets d'ES de l'entrée (désencapsulés des paquets et des PES), pas les paquets TS ; la position de chaque octet dans les paquets est reportée en M10.
- **Unités non détaillées** : au-delà de 8 192 unités dans une entrée (`MAX_DETAILED_UNITS`), les suivantes ne sont pas détaillées (`AuSyntax::omitted`) ; l'interface devra le montrer.
- **Arbres bornés** : au plus 65 536 nœuds par unité (`MAX_UNIT_NODES`) et 524 288 pour les unités d'une image (`MAX_DETAILED_NODES`) ; au-delà, la suite de l'unité est faite de feuilles opaques `not_detailed_data` (`UnitTree::capped`), une par groupe noté qu'elle traverse et contenue dans ce groupe (branche `fix/m4-mineurs` : une feuille unique pouvait déborder de son groupe), la lecture (valeurs, fautes, fin) étant inchangée. Un VPS hostile de 1 Mio donnait 8,4 millions de nœuds (environ 1 Go) avant cette borne (revue finale).
- **Un nœud ne porte qu'une règle** : deux fautes au même bit (MPEG-2 `aspect_ratio_information`) n'en montrent qu'une dans l'arbre ; le rapport a les deux.

## 8. Décisions prises pendant l'exécution

Arbitrages du contrôleur pendant l'exécution du plan (ledger `.superpowers/sdd/…/progress.md`) ; ils complètent ou remplacent des choix du plan.

- **Dépendances des jeux vérifiées à l'activation**, pas à la réception (H.264 §7.4.1.2.1, H.265 §7.4.2.4.2) : un PPS avant son SPS est conforme. `VPSSPSPPS_A_MainConcept_1` a été réintégré au corpus (test des fautes). Les clauses des règles `*-missing` sont ces deux paragraphes ; les tables de règles du plan sont périmées sur ce point, la documentation suit le code.
- **Redéfinition** (`*-sps-redefined`, `*-vps-redefined`) jugée pour le jeu **activé** seulement.
- **ASO** : la catégorie est gardée sur `FM1_BT_B` (ordre décroissant de `first_mb_in_slice` dans l'image, croissant dans chaque groupe de tranches). Raisonnement : l'ASO s'entend d'un ordre de décodage où le 1er macrobloc d'une tranche a une adresse inférieure à celui d'une tranche précédente de la même image, ce que fait ce flux. **Clause non vérifiée** sur le texte de la norme (définition en H.264 §3, ou contrainte sur `first_mb_in_slice` en §7.4.3 et en annexe A pour les profils sans ASO) : à vérifier, et la catégorie à requalifier si le texte dit autrement. Aucun flux de la suite n'a d'ASO sans FMO.
- **`uhd_big` en CTB de 32** (§4.5) : DATA.SEQ.01 est testé sur la valeur réelle ; 62 000 images, comparé à `ffprobe`.
- **Correctif du PTS d'index** (hors plan, demandé par le porteur) et ses 4 exceptions de garde sur `tr_pcr` (§4.2).
- **Écarts du contrôle à la demande** face à l'indexation (F7, §2.3).
- **Deux écarts rapide/détaillé trouvés par le fuzzing**, corrigés (§6).
- **Bornes sur entrée hostile** : `MAX_DETAILED_UNITS` = 8 192 unités détaillées par entrée (`AuSyntax::omitted`) ; `MAX_GRIDS` = 2 grilles par entrée ; `MAX_GRID_BLOCKS` = 2^21 blocs par grille ; tiles en surnombre (plus de colonnes ou de lignes que de CTB) ⇒ pas de grille détaillée ; nœuds d'un arbre bornés (§7, revue finale). Une entrée d'ES brut est relue par le contrôle par blocs de 1 Mio, sans borne de taille comme à l'indexation (revue finale : la borne `MAX_AU_BYTES` d'abord posée faisait échouer tout le contrôle sur un ES suivi de zéros).
- **POC** : « inconnu » après une image de référence lue sans son marquage, jusqu'à la remise à zéro suivante ; POC de l'image MMCO 5 = valeur codée (§7).
- **Fuzzing** : `cargo xtask fuzz` prend `--time` (et non `--secs` comme l'écrivait le plan), une cible par commande (F17).
- **Mesure** (Tâche 17) : le binaire de référence (c988648) se lance sans `--syntax` (F28) ; la règle des 10 % est aussi mesurée sur deux ES bruts, par un exemple jumeau compilé dans le worktree de référence (§1.4) ; `DEFAULT_SYNTAX_LAUNCH` est dans `registry.rs` et non `syntax.rs`. D1 n'appelle de changement de statut que dans `requirements/mvp/syntaxe.yaml` (SYN.TREE.03, SYN.TREE.04, SYN.ROBUST.01 `implemented`) : les exigences de `donnees.yaml` et `image.yaml` restent `validated`, couvertes au niveau `unit`.
- **Lancement** (§1.3) : à la demande.

## 9. Machine, séries et fichiers bruts

**Charge.** Machine calme pendant les séries : charge sur 1 min de 0,43 à 0,99 au lancement des 69 exécutions mesurées (le script attend < 1,5 : 110 et 115 s d'attente avant la 1re exécution de deux séries, après l'extraction des ES). `/proc/loadavg` et les 5 processus les plus gourmands (`top`, 2e relevé à 1 s) avant et après chaque exécution (`machine.log`, 138 relevés) : aucun processus tiers au-delà de 27 % (PyCharm, Firefox, l'agent). Aucune compilation pendant une série : les binaires `base` (`index_bench`, `es_index_base`) et `m4` (`index_bench`, `syntax_bench`) ont été construits avant la 1re.

| Série | Avant | Après |
|---|---|---|
| §1.2 règle des 10 %, TS (30 + 2 chauffes) | 10 h 00 : 5,28 / 4,26 / 3,85 (attente < 1,5 avant chaque exécution) | 10 h 06 : 1,00 / 1,94 / 2,91 |
| §1.4 règle des 10 %, ES (30 + 2 chauffes) | 10 h 06 : 1,32 / 1,99 / 2,92 | 10 h 10 : 0,47 / 1,27 / 2,43 |
| §2 contrôle (6) et §3 accès (3) | 10 h 10 : 0,47 / 1,27 / 2,43 | 10 h 12 : 0,92 / 1,21 / 2,27 |
| §6 fuzzing (6 × 600 s en parallèle) | 10 h 12 : 0,80 / 1,16 / 2,24 | 10 h 22 : 6,61 / 5,63 / 4,19 (fuzzing) |

**Fichiers bruts** (non versionnés, `target/bench/m4/`) :

| Mesure | Fichiers |
|---|---|
| Règle des 10 %, TS (§1.2, §5) | `rule/{uhd_big,mpts_long}-{base,index,full}-{1..5}.json`, `rule/warm-*.json`, `step2.sh`, `analyze2.py` |
| Règle des 10 %, ES (§1.4) | `rule_es/{uhd_big.hevc,mpts_long_p1.h264}-{base,index,full}-{1..5}.json`, `step2es.sh`, `es_index_base.rs` ; ES extraits `uhd_big.hevc`, `mpts_long_p1.h264` |
| Contrôle (§2) et accès (§3) | `check/{uhd_big,mpts_long}-{1,2,3}.json`, `access/uhd_big-{1,2,3}.json`, `step3.sh` |
| Fuzzing (§6) | `fuzz/<cible>.{out,err}`, `fuzz/rc.txt`, `fuzz/uptime` |
| Charge | `machine.log`, `launch.csv`, `step*.uptime`, `lib.sh` |
| CI | `ci.log` |
| Référence | worktree `base/` (c988648), retiré à la fin de la Tâche 17 |

**CI** (`cargo xtask ci`), de 10 h 25 à 10 h 36, lancée à une charge de 1,98 (fin du fuzzing) : **verte** en 11 min 9 s, au 1er passage. 1 559 tests passent, 4 sont ignorés, en 369 s ; les trois tests connus pour leur sensibilité à la charge (`ma-store` `report_scale`, `ma-h264` conformance `FM1_FT_E`, `ma-open` `check_reports_progress_to_the_end`) passent. Fuzzing court : 12 cibles × 20 s sans plantage. Traçabilité : 115 exigences, 147 liens de test.

| Crate | Lignes couvertes |
|---|---|
| **`ma-h264`** / **`ma-h265`** / **`ma-mpeg2v`** | **99,5 %** / **99,2 %** / **99,3 %** |
| `ma-bits` / `ma-core` / `ma-es` / `ma-open` / `ma-ts` | 100 % / 100 % / 98,4 % / 94,9 % / 98,9 % |
| `ma-decode` / `ma-ffmpeg` / `ma-io` / `ma-store` / `ma-testkit` / `ma-tr101290` | 98,4 % / 94,5 % / 98,8 % / 97,3 % / 97,3 % / 98,3 % |
| `ma-trace` | 89,4 % (inchangé depuis M2a) |

Matrice (`target/trace/matrix.md`) : SYN.TREE.03, SYN.TREE.04 et SYN.ROBUST.01 sont `implemented` et couvertes (✓). SYN.TREE.01, SYN.TREE.02, SYN.ERR.01, IMG.GRID.01, DATA.SEQ.01 et DATA.PIC.01 sont couvertes au niveau `unit` et restent `validated` (`ui` en M6) ; SYN.VIEW.01 à 03 (`ui` seul) aussi.
