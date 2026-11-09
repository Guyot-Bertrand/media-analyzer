# MVP — M2b Espace de travail, alignement multi-pistes, registre de formats : plan d'implémentation

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Le fichier ouvert vit dans une base SQLite temporaire (index détaillé, PCR, unités horodatées de chaque piste, messages du rapport) qui borne la mémoire du moteur. Chaque image peut être rapprochée des unités des autres pistes de son programme. Un registre détecte le format par le contenu (TS, ES bruts) et l'ouverture se fait hors du fil appelant, abandonnable.

**Architecture:** Deux crates moteur nouvelles, sans `unsafe` :
- `ma-store` : espace de travail (dossier, verrou d'instance, nettoyage), base SQLite d'un fichier (`rusqlite` embarqué), fil d'écriture unique à file bornée, table d'images compacte en mémoire (`FrameIndex`) avec détail en base, pistes et unités, PCR, messages du rapport (sourdine, groupes, pagination, recherche FTS5).
- `ma-open` : lecteur d'ES bruts, registre de formats (trait `FormatReader`, adaptateurs TS et ES), ouverture asynchrone abandonnable et changement de fichier.

`ma-ts` dépend désormais de `ma-store` : l'indexeur garde en mémoire une table compacte par image (16 octets au plus) et écrit le détail, les PCR, les unités des autres pistes et ses messages dans la base. Les trames audio sont découpées par `ma-es` (nouveau module `audio`). Le registre est dans `ma-open` et non dans `ma-core` (02 §2.1) : ses traits manipulent `ReadAt` et `Store`, que `ma-core` ne connaît pas. En M8, un lecteur HLS ou MP4 sera une crate indépendante plus un adaptateur et une ligne dans `Registry::mvp()`.

**Tech Stack:** Rust stable (édition 2024), `rusqlite` (feature `bundled`, FTS5), `thiserror`, `proptest` et `tempfile` (dev). Oracles : `ffprobe`, `ffmpeg`, TSDuck. Mesures : `engine_bench`, deux exemples nouveaux (`index_bench`, `report_bench`), worktree de M2a pour la comparaison.

**Spec:** `docs/superpowers/specs/2026-11-09-m2b-espace-de-travail-design.md` (décisions du porteur §2, choix du concepteur §10). Entrées : `docs/05-feuille-de-route-mvp.md` (« Reports de M2a »), `docs/07-mesures-m2a.md` §2 et §6.5, `docs/02-stack-technique.md` §2.1, §3.1, §3.6, `BUILD.md`, `.superpowers/sdd/2026-11-03-mvp-m2-socle-ts/progress.md` (R14 à R24), exigences `requirements/mvp/{performance,rapport,reglages,structure,donnees}.yaml`.

## Décisions à valider par le porteur

Le plan est écrit en supposant chaque recommandation acceptée. Les points tranchés par la spec (§2, §10) ne sont pas repris.

**Validé par le porteur le 2026-11-09** : D1 à D6 acceptées selon les recommandations ; **D2 à réévaluer après le MVP** (recherche par fragment de mot, `trigram`). Exécution par sous-agents. **Durées cibles** des fichiers analysés : captures et extraits de **quelques minutes à 2 h** (au-delà : marginal) ; les mesures (Tâche 13) visent ce domaine, le long fichier `mpts_long` sert de borne haute.

| # | Décision | Recommandation et coût |
|---|---|---|
| D1 | **Référentiel d'exigences.** (a) Le schéma YAML n'a que `draft`, `validated` et `implemented` (`xtask/src/requirements.rs`, `deny_unknown_fields`) : comment écrire « reportée post-MVP » ? (b) Statut des deux nouvelles exigences (textes en Tâche 1). (c) Statuts en fin de M2b. | (a) `lot: LATER` pour PERF.INDEX.01 et RPT.LOG.01, statut inchangé, raison dans `source` : aucune modification de l'outillage. Un statut `deferred` coûterait un changement de `xtask` (énumération, matrice, tests). (b) DATA.ALIGN.01 et SET.WORK.01 écrites en `validated` si le porteur accepte leurs textes avec ce plan, sinon en `draft`. (c) Passent en `implemented` : **STRUCT.OPEN.03** (niveau `unit` seul) et **RPT.MUTE.01** (niveau `unit` seul ; prouvée sur `ts-cc-gap`, l'équivalent moteur de l'erreur 1.4, la règle TR 101 290 elle-même arrivant en M3). Si le porteur préfère attendre M3 pour RPT.MUTE.01, elle reste `validated`. |
| D2 | **Recherche dans le texte traduit** (§10.4, FTS5) : quel découpage du texte ? | Tokeniseur `unicode61 remove_diacritics 2`, requête en préfixe par mot : « PCR », « discontin » et « reference » (sans accent) trouvent ; un fragment au milieu d'un mot (« CR » dans « PCR ») ne trouve pas. L'alternative `trigram` trouve toute sous-chaîne de 3 caractères ou plus, mais la base est environ 3 fois plus grosse (de l'ordre de 1 Go à 5 millions de messages) et l'écriture plus lente. |
| D3 | **Clé de la mise en sourdine** (RPT.MUTE.01, « même type de message ») : identifiant seul, ou identifiant et PID ? | (identifiant, PID), la clé du regroupement (RPT.GROUP.01) : une erreur répétée sur un PID ne masque pas la même erreur sur un autre. Coût : jusqu'à N messages par PID au lieu de N au total. |
| D4 | **Critère de « navigation non dégradée »** (anti-objectif de la spec, Tâche 13) : 07 §2 a été mesuré sur une machine chargée. | Remesurer M2a dans la même session (worktree à `177fedd`), en séries alternées avec M2b et le critère d'écartement de 07 §2.1. M2b est dégradé si son saut p95 ou son pas p95 dépasse 1,10 fois celui de M2a. En cas de dégradation : résultat publié, cause cherchée, décision du porteur avant fusion. Coût : environ 1 h de mesures. |
| D5 | **Fichier qui grossit** (enregistrement en cours, vu comme `Modified`), noté « à décider en M2b » dans 07 §6.5 ; la spec n'en parle pas. | Hors M2b : le comportement de M2a reste, la limite est reprise dans 08. À revoir en M8, avec HLS en direct. Coût s'il est inclus : une tâche de plus (taille relue, index qui s'étend, contrôle d'identité assoupli). |
| D6 | **RPT.SCALE.01 dans `cargo xtask ci`** : le test à 5 millions de messages ajoute environ 20 à 40 s. | Dans la CI : c'est la seule preuve automatique du critère moteur. `libsqlite3-sys` est compilé en `opt-level = 3` même en dev (Tâche 3). Sinon, mesure seulement dans 08. |

## Global Constraints

- Les règles de M0 à M2a s'appliquent : GPL-3.0-or-later, édition 2024, `clippy -D warnings` (pedantic), `cargo deny`, **90 % des lignes** par crate `crates/ma-*`, `cargo xtask ci` vert, textes et documents en français, identifiants en anglais. Chaque nouvelle crate a `[lints] workspace = true`.
- `unsafe` **uniquement dans `ma-ffmpeg`** ; `ma-store` n'utilise que l'API sûre de `rusqlite`.
- **SQLite embarqué** : `rusqlite` avec la feature `bundled` (jamais la SQLite du système). Si FTS5 manque dans la build embarquée, activer la feature `rusqlite` qui l'apporte (`bundled-full`), jamais une bibliothèque système.
- **Le moteur ne démultiplexe pas avec FFmpeg** ; `ffprobe`, `ffmpeg` et TSDuck restent des oracles et des outils de génération du corpus.
- **Pas de `mmap`** du fichier analysé (lectures positionnelles). **Aucun parseur ne panique** ; une donnée invalide produit un message et l'analyse continue.
- **Le moteur n'émet aucun texte en langue naturelle** : messages = identifiant Fluent (`[a-z][a-z0-9-]*`) et paramètres typés, présents dans `locales/{fr,en}/engine.ftl` avec les mêmes variables (`catalog_is_complete` par crate qui déclare des messages). Le texte de la recherche plein texte est rendu par l'appelant (`TextRenderer`), jamais par le moteur.
- **Espace de travail** : toujours dans le dossier de travail local, jamais à côté du fichier analysé. Dossier : `$MA_WORK_DIR`, sinon `$XDG_CACHE_HOME/media-analyzer/work`, sinon `$HOME/.cache/media-analyzer/work`. `cargo xtask ci` fixe `MA_WORK_DIR=<racine>/target/work`. Noms : `ma-<pid>-<nonce hex>.lock` (verrou de l'instance, `File::try_lock`), `ma-<pid>-<nonce hex>-<n>.sqlite` et ses `-wal`, `-shm`. Aucun autre fichier du dossier n'est jamais supprimé.
- **Base SQLite** : `journal_mode=WAL`, `synchronous=OFF` (base jetable), `cache_size` de 16 Mio pour l'écrivain et pour la connexion de requêtes, 4 Mio pour la connexion de navigation ; une seule connexion d'écriture, sur un fil `ma-store` ; file d'écriture de **16 lots** au plus (`WRITE_QUEUE`), lots de 8 192 lignes au plus.
- **La navigation n'attend jamais l'écrivain** : une image publiée est lisible tout de suite (détail gardé en mémoire jusqu'à sa validation en base). L'envoi à l'écrivain (qui peut bloquer) se fait toujours hors du verrou de `TsIndex`.
- **Mémoire bornée** : table d'images en mémoire ≤ **16 octets par image** (`FrameIndex::heap_bytes`) ; hors cette table, la mémoire du moteur ne dépend pas de la durée du fichier : unités en attente ≤ **65 536 par programme** (`MAX_PENDING_UNITS`), PCR en attente ≤ 4 096, messages par lots de 1 024. PERF.INDEX.02 (< 200 Mo sur `uhd_big`) reste vrai.
- **Repère temporel des pistes** (spec §10.5) : `MARGIN_TICKS = 180_000` (2 s), `MAX_UNIT_TICKS = 45_000` (durée maximale d'une trame audio prise en compte). Une unité dont le segment est ambigu est déclarée non alignée, jamais rattachée au hasard.
- **Les messages d'indexation ne sont plus jetés** : en production, l'indexeur écrit dans `Store::message_sink()` (fin du puits `Discard` de M2a).
- Tests dépendant d'une ressource absente, jamais d'abandon silencieux : règles de M2a, plus `mpts_long absent : test non exécuté (cargo xtask corpus gen --big)` ; cas « accès refusé » en root : `exécuté en root : cas accès refusé non vérifiable`.
- Machine de référence : NUC i7-10710U, Comet Lake UHD, pilote iHD non libre (VPP), Ubuntu 24.04, FFmpeg 6.1 (encodeurs `mp2`, `ac3`, `eac3`, `aac`), TSDuck, Docker.
- Statuts en fin de M2b (D1) :
  - `implemented` : STRUCT.OPEN.03, RPT.MUTE.01 ;
  - `lot: LATER` : PERF.INDEX.01, RPT.LOG.01 ;
  - restent `validated` (niveaux `ui`/`e2e` manquants) : SET.LOG.01, STRUCT.OPEN.04, RPT.SCALE.01, RPT.GROUP.01, PERF.JOB.01, PERF.MEM.01, DATA.ALIGN.01, SET.WORK.01.
- `#[covers("ID")]` ne marque que les tests qui vérifient un critère d'acceptation de l'exigence citée ; un identifiant inconnu fait échouer `cargo xtask trace` : les exigences nouvelles sont écrites en Tâche 1.

## Review Focus

1. **Dossier de travail non inscriptible ou plein** (home en lecture seule, quota) : l'ouverture échoue avec une erreur claire (`open-workspace`), sans panique, et l'application ouvre ensuite un autre fichier. Tests : Tâche 3, `unwritable_workspace_is_an_error` ; Tâche 12, `unwritable_workspace_fails_open_cleanly`.
2. **Paquet audio perdu au milieu d'une trame** (cas courant en broadcast) : seule la trame touchée est marquée `damaged` ; les trames suivantes sans PTS de PES sont sans horodatage, puis la chaîne repart exactement au PTS du PES suivant, sans dérive. Test : Tâche 8, `lost_audio_packet_damages_one_frame_and_reanchors`.
3. **Changement de fichier pendant que l'écrivain est en retard** (MPTS dense, disque lent) : le changement rend la main tout de suite, l'ancienne base est supprimée, aucun `Drop` ne bloque. Test : Tâche 12, `switch_while_writer_is_backlogged_does_not_block`.
4. **Déluge de messages** (une erreur de continuité par paquet, sans sourdine) : la mémoire reste bornée (la file d'écriture freine l'indexeur), tous les messages sont en base. Test : Tâche 7, `message_flood_keeps_memory_bounded`.
5. **Bouclage du PTS sur 33 bits dans les pistes audio** : PTS des trames égaux à ffprobe modulo 2^33, instants alignés croissants à travers le bouclage. Tests : Tâche 8, `audio_pts_wrap_matches_ffprobe` ; Tâche 9, `alignment_across_pts_wrap`.

---

## Structure des fichiers

```
crates/ma-core/src/{track.rs (nouveau), media.rs (PtsOrder), lib.rs}
crates/ma-store/src/{lib.rs, error.rs, workspace.rs, store.rs, schema.rs, writer.rs,
                     frames.rs, units.rs, report.rs, search.rs}
crates/ma-store/examples/report_bench.rs
crates/ma-es/src/{audio/{mod.rs, adts.rs, latm.rs, ac3.rs, mpeg.rs}, detect.rs, h264.rs, hevc.rs, mpeg2.rs, lib.rs}
crates/ma-ts/src/{index.rs, file.rs (nouveau), tracks.rs (nouveau), align.rs (nouveau), source.rs, scan.rs, messages.rs}
crates/ma-ts/tests/{corpus_audio.rs, corpus_tracks.rs, corpus_align.rs}   (nouveaux)
crates/ma-ts/examples/index_bench.rs
crates/ma-open/src/{lib.rs, es_file.rs, registry.rs, readers.rs, task.rs, messages.rs}
crates/ma-open/tests/{es_file.rs, registry.rs, task.rs}
crates/ma-decode/src/{navigator.rs, fake.rs}
crates/ma-testkit/src/oracle.rs
locales/{fr,en}/engine.ftl
fuzz/fuzz_targets/{es_audio.rs, es_detect.rs, ts_index.rs}
xtask/src/{corpus.rs, ci.rs, fuzz.rs}
requirements/mvp/{performance,rapport,reglages,donnees}.yaml
docs/{02-stack-technique.md, 05-feuille-de-route-mvp.md, 07-mesures-m2a.md, 08-mesures-m2b.md}, BUILD.md
```

---

### Task 1 : Référentiel d'exigences et feuille de route

**Files:**
- Modify: `requirements/mvp/performance.yaml` (PERF.INDEX.01), `requirements/mvp/rapport.yaml` (RPT.LOG.01), `requirements/mvp/reglages.yaml` (SET.LOG.01, ajout SET.WORK.01), `requirements/mvp/donnees.yaml` (ajout DATA.ALIGN.01)
- Modify: `docs/05-feuille-de-route-mvp.md` (périmètre, ligne M2b, « Reports de M2a »), `docs/02-stack-technique.md` (§3.1 3e puce, §3.6 1re puce)

**Interfaces:**
- Produces : identifiants `DATA.ALIGN.01` et `SET.WORK.01`, utilisés par les `#[covers]` des Tâches 3, 9 et 12.

- [ ] **Step 1 : Exigences existantes** (D1 a) :
  - PERF.INDEX.01 et RPT.LOG.01 : `lot: LATER` ; `source` complétée par `; reportée après le MVP (spec M2b §2, décision 1)` ; le reste est inchangé.
  - SET.LOG.01 : `description: Dossier des journaux et du dossier de travail temporaire, seuil de mise en sourdine, format d'export par défaut.` ; critère unique : `Changer le dossier de travail fait créer la base de travail du prochain fichier ouvert dans ce dossier ; l'ancien dossier ne reçoit plus rien.` ; `levels` et `status` inchangés.
- [ ] **Step 2 : Nouvelles exigences** (D1 b ; `status: validated`, ou `draft` si le porteur ne les a pas acceptées), au format des fichiers existants :

```yaml
- id: DATA.ALIGN.01
  title: Unités des autres pistes alignées sur l'image
  description: Pour une image, le moteur donne, pour chaque autre piste de son programme (audio, sous-titres, Teletext, SCTE-35, données), les unités actives ou qui commencent pendant cette image, selon une règle d'alignement documentée par type de piste. Une unité dont l'alignement est incertain est déclarée non alignée, jamais rattachée au hasard.
  domain: F4
  lot: MVP
  acceptance:
    - Sur le fichier de corpus ts_tracks, pour chaque image, les trames MPEG-1 Layer II, AC-3 et AAC (LATM) rendues ont le PTS donné par ffprobe, chacune couvre une partie de la durée de l'image, et aucune trame qui en couvre une partie ne manque.
    - Le sous-titre DVB rendu pour une image est le dernier PES de sous-titres de son segment dont le PTS est inférieur ou égal à celui de l'image ; une section SCTE-35 est rendue pour l'image pendant laquelle elle arrive, marquée « arrivée ».
    - Sur un flux dont le PTS recule (épissure), chaque unité rendue a l'instant de son propre segment, et les unités dont le segment est ambigu sont comptées comme non alignées autour de la discontinuité.
    - Dans un MPTS, les unités de tous les programmes sont alignées dès la fin de l'indexation, sans nouvelle analyse au changement de programme.
  levels: [unit, ui]
  source: spec M2b §3.2, §10.3, §10.5 ; 05 (fil rouge « une image et tout ce qui l'accompagne »)
  status: validated
```

```yaml
- id: SET.WORK.01
  title: Nettoyage de l'espace de travail
  description: La base de travail d'un fichier (index, unités des pistes, messages du rapport) n'existe que pendant que ce fichier est ouvert ; aucune base ne s'accumule dans le dossier de travail.
  domain: F18
  lot: MVP
  acceptance:
    - Ouvrir un autre fichier, ou quitter proprement, supprime la base du fichier précédent ; il ne reste aucun fichier de cette base dans le dossier de travail.
    - Abandonner une ouverture ou une indexation en cours supprime sa base sans attendre la fin de la tâche, même si la lecture du fichier est bloquée.
    - Au démarrage, les bases laissées par une instance arrêtée (plantage, kill -9) sont supprimées ; celles d'une autre instance en cours sont conservées.
  levels: [unit, e2e]
  source: spec M2b §2 (décision 2), §3.1, §3.4
  status: validated
```

- [ ] **Step 3 : Documents.**
  - 05, « Rappel du périmètre » : « indexation progressive et persistante » devient « indexation progressive, à mémoire bornée ».
  - 05, ligne M2b : `| **M2b** | **Espace de travail, alignement multi-pistes, registre de formats** | ma-store (base SQLite temporaire du fichier courant : détail de l'index, PCR, unités horodatées de chaque piste, messages du rapport ; verrou d'instance et nettoyage), trames audio (AAC ADTS/LATM, AC-3, E-AC-3, MPEG-1 Layer II), PES et sections de chaque PID de chaque programme alignés sur l'image, ma-open (ES bruts, registre de formats, ouverture hors du fil appelant), mesures dans 08 | M2a |`.
  - 05, « Reports de M2a », 1re puce M2b : « index persistant (SQLite) » devient « base de travail SQLite temporaire (spec M2b) ».
  - 02 §3.1, puce « Index persistant » : remplacée par « **Base de travail temporaire** : le détail de l'index, les unités des pistes et les messages du fichier ouvert vivent dans une base SQLite du dossier de travail (`~/.cache/media-analyzer/work/`), supprimée à la fermeture, au changement de fichier et au démarrage suivant un plantage. Pas de persistance d'une session à l'autre dans le MVP (spec M2b §2). » ; 02 §3.6 : ajouter « (base de travail du fichier courant, voir §3.1) » après « stockés en SQLite ».
- [ ] **Step 4 : Vérifier** — Run: `cargo xtask trace` ; Expected : PASS (DATA.ALIGN.01 et SET.WORK.01 listées, non couvertes, sans erreur de garde).
- [ ] **Step 5 : Commit** : `docs(exigences): M2b — PERF.INDEX.01 et RPT.LOG.01 après le MVP, SET.LOG.01 réécrite, DATA.ALIGN.01 et SET.WORK.01 ; 05 et 02`.

---

### Task 2 : Corpus M2b et oracles des pistes

**Files:**
- Modify: `corpus/manifest.toml`, `xtask/src/corpus.rs`, `crates/ma-ts/src/testutil.rs` (PES à `stream_id` choisi), `crates/ma-testkit/src/oracle.rs`, `BUILD.md` §4 (`mpts_long` avec `--big`, environ 1,3 Go et plusieurs minutes)
- Test: modules `tests` de `xtask/src/corpus.rs` et `oracle.rs`, `crates/ma-ts/tests/corpus_structure.rs`

**Interfaces:**
- Produces (corpus ; les recettes `ffmpeg` utilisent `testsrc2` et `sine`, le numéro incrusté comme en M2a) :

| name | contenu |
|---|---|
| `ts_tracks` | H.264 High 640×360, 25 i/s, 100 images, GOP 25, 2 B (0x100) ; MPEG-1 Layer II 128k (0x101, type 0x03), AC-3 192k (0x102, type 0x81), AAC LATM 96k (0x103, type 0x11, `-mpegts_flags latm`), 48 kHz ; `-muxrate 4M`, service « MA Pistes ». Puis réécriture `xtask` : la PMT ajoute 0x104 (0x06 + `subtitling_descriptor` « fra »), 0x105 (0x06 + `teletext_descriptor` « fra », type 2), 0x1F4 (0x86 + CUEI), 0x106 (0x05). Dans des paquets nuls : un PES de sous-titres DVB (`stream_id` 0xBD, un segment `end_of_display_set`) avec le PTS de chacune des images de présentation 10, 35, 60, 85 ; un PES Teletext (en-tête de 45 octets, `data_identifier` 0x10) avec le PTS de l'image 50, et un sans PTS placé vers l'image 70 ; une section SCTE-35 `splice_null` par seconde sur 0x1F4 ; une section privée (`table_id` 0x80, `section_syntax_indicator` 0, corps « MA\0\1 ») vers 2 s sur 0x106. `features = ["closed_gop", "tracks"]` |
| `ts_tracks_wrap` | recette de `ts_tracks` avec `-output_ts_offset 95440` : les PTS de toutes les pistes franchissent 2^33 vers 3,7 s. `features = ["closed_gop", "tracks", "pts_wrap"]` |
| `mpts_tracks` | 3 programmes (« P1 » à « P3 »), chacun H.264 320×180 25 i/s 50 images + MPEG-1 Layer II 128k. `features = ["closed_gop", "mpts", "tracks"]` |
| `es_h264`, `es_hevc`, `es_mpeg2`, `es_h264_bin` | ES bruts `es_h264.h264`, `es_hevc.hevc`, `es_mpeg2.m2v`, `es_h264_bin.bin`, dérivés de `h264_720p_closed`, `hevc_720p_main10`, `mpeg2_576i_closed`, `h264_720p_closed` par `ffmpeg -map 0:v:0 -c copy -f h264|hevc|mpeg2video`. `features = [<features de la source>, "raw_es"]` |
| `mpts_long` (`big = true`) | 6 programmes « L1 » à « L6 », chacun H.264 320×180 25 i/s **90 000 images (1 h)**, GOP 25, 2 B + MPEG-1 Layer II 128k + AC-3 192k. `features = ["closed_gop", "mpts", "tracks", "long"]`. Vérification : 6 programmes, 18 flux, durée ≥ 3 599 s (pas le seuil de 4 Go de `uhd_big`) |

- `ma-ts/testutil` : `pub fn pes_bytes_with_id(stream_id: u8, pts: Option<u64>, payload: &[u8], header_stuffing: usize) -> Vec<u8>` (`pes_bytes` existant inchangé, il appelle la nouvelle fonction avec 0xE0).
- `ma-testkit/oracle.rs` :

```rust
pub struct ProbeStreamPacket { pub pts: Option<i64>, pub duration: Option<i64>, pub size: u32, pub pos: Option<u64> }
pub fn ffprobe_stream_packets(path: &Path, pid: u16) -> Vec<ProbeStreamPacket>;   // `-select_streams i:<pid>`, ordre du fichier
```

- [ ] **Step 1 : Tests qui échouent** :
  - `manifest_in_repo_is_complete` (étendu aux 8 entrées) ;
  - `ffprobe_stream_packets_of_tracks` : `ts_tracks`, PID 0x101 ⇒ chaque `duration` vaut 2160 et deux PTS consécutifs diffèrent de 2160 ; 0x102 ⇒ 2880 ; 0x103 ⇒ 1920 ; au moins 150 paquets par PID ;
  - `tracks_file_declares_its_streams` (`ma-ts`) : `ts_tracks`, un programme, flux `[(0x100, Video(Some(H264))), (0x101, Audio(Some(Mpeg))), (0x102, Audio(Some(Ac3))), (0x103, Audio(Some(AacLatm))), (0x104, Subtitles), (0x105, Teletext), (0x1F4, Scte35), (0x106, Data)]` ;
  - `raw_es_files_equal_ffmpeg_es` : octets de `es_h264` = `ffmpeg_es(h264_720p_closed)` ; idem HEVC et MPEG-2 ; `es_h264_bin` = `es_h264` ;
  - (`xtask`) `tracks_pmt_declares_eight_streams`, `subtitle_pes_carries_pts_and_end_of_display_set`, `teletext_pes_header_is_45_bytes`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p xtask -p ma-testkit -p ma-ts --all-features` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter** les recettes (le placement des PES et sections ajoutés suit `fill_nulls` comme `finish_ref`), l'oracle et `pes_bytes_with_id`.
- [ ] **Step 4 : Vérifier** — Run: `cargo xtask corpus gen && cargo xtask corpus gen --big && cargo nextest run -p xtask -p ma-testkit -p ma-ts --all-features` ; Expected : PASS ; `tsanalyze ts_tracks.ts` liste les 8 PID, MPEG-1 Layer II, AC-3, AAC LATM, DVB subtitles, Teletext.
- [ ] **Step 5 : Commit** : `test(corpus): pistes audio MPEG-1 L2, AC-3, AAC LATM, sous-titres, Teletext, SCTE-35, ES bruts, MPTS long ; oracle ffprobe par PID`.

---

### Task 3 : `ma-store` — espace de travail et cycle de vie des bases

**Files:**
- Create: `crates/ma-store/{Cargo.toml,src/lib.rs,src/error.rs,src/workspace.rs,src/store.rs,src/schema.rs}`
- Modify: `Cargo.toml` racine (`[profile.dev.package.libsqlite3-sys] opt-level = 3`, D6), `xtask/src/ci.rs` (`MA_WORK_DIR` pour les tests), `BUILD.md` (§3 : SQLite embarqué compilé par `cc`, `MA_WORK_DIR`)

**Interfaces:**
- Produces :

```rust
#[derive(Debug, thiserror::Error)]
pub enum StoreError { Sqlite(#[from] rusqlite::Error), Io(#[from] std::io::Error), WriterStopped, Discarded, SearchUnavailable }
pub const WORK_DIR_ENV: &str = "MA_WORK_DIR";
pub fn work_dir_from(ma_work: Option<OsString>, xdg_cache: Option<OsString>, home: Option<OsString>) -> Option<PathBuf>;
pub fn default_work_dir() -> Option<PathBuf>;                     // work_dir_from(env…)
pub struct CleanupReport { pub removed: Vec<PathBuf>, pub kept_live: usize }
pub struct Workspace { /* dir, instance « ma-<pid>-<nonce> », File verrouillé, compteur de bases */ }
impl Workspace {
    pub fn open(dir: &Path) -> Result<(Workspace, CleanupReport), StoreError>;   // crée le dossier, verrouille, nettoie
    pub fn temporary() -> Result<Workspace, StoreError>;                       // dossier neuf sous temp_dir(), supprimé au Drop (tests, fuzz)
    pub fn dir(&self) -> &Path; pub fn instance(&self) -> &str;
    pub fn create_store(self: &Arc<Self>, opts: StoreOptions) -> Result<Arc<Store>, StoreError>;
}
pub fn shared_workspace() -> Result<Arc<Workspace>, StoreError>;           // OnceLock, default_work_dir()
#[derive(Clone, Default)]
pub struct StoreOptions { pub mute_after: Option<u32>, /* Tâche 5 : */ pub renderer: Option<Arc<dyn TextRenderer>>, pub commit_delay: Duration /* tests : retard de chaque validation */ }
pub struct Store { /* Arc<Workspace>, chemin, connexions, état */ }
impl Store {
    pub fn path(&self) -> &Path;
    pub fn discard(&self);   // supprime tout de suite base, -wal, -shm ; toute opération suivante rend Err(Discarded)
}
impl Drop for Store       // ferme les connexions puis supprime les fichiers (si pas déjà fait)
```

- **Nettoyage à l'ouverture** : verrou propre pris d'abord. Pour chaque `ma-<pid>-<nonce>.lock` d'une autre instance : `try_lock` réussi ⇒ instance morte, ses fichiers `ma-<pid>-<nonce>-*` et son verrou sont supprimés ; `WouldBlock` ⇒ instance vivante, conservée (`kept_live`). Un `*.sqlite*` dont le verrou n'existe plus est supprimé. Tout nom hors de ce motif est ignoré.
- `schema.rs` crée le schéma complet à la création (version dans `meta`), y compris les tables des Tâches 4 et 5 ; aucune migration (base jetable).
- `TextRenderer` (`pub trait TextRenderer: Send + Sync { fn render(&self, m: &StoredMessage) -> String; }`) et la structure `StoredMessage` (champs donnés en Tâche 5) sont déclarés dès cette tâche, pour que `StoreOptions` ne change plus.

- [ ] **Step 1 : Tests qui échouent** :
  - `work_dir_precedence` : `MA_WORK_DIR` ⇒ ce chemin ; sinon `XDG_CACHE_HOME=/x` ⇒ `/x/media-analyzer/work` ; sinon `HOME=/h` ⇒ `/h/.cache/media-analyzer/work` ; rien ⇒ `None` ;
  - `#[covers("SET.LOG.01")] store_is_created_in_the_chosen_dir` : deux dossiers A et B ; une base créée par l'espace de A est dans A, celle de B dans B, et A ne contient aucun fichier de B ;
  - `#[covers("SET.WORK.01")] dropping_the_store_removes_its_files` : après création et une écriture, `drop` ⇒ seul le verrou de l'instance reste ; `drop` de l'espace ⇒ dossier vide ;
  - `#[covers("SET.WORK.01")] discard_removes_files_while_still_referenced` : un clone `Arc` gardé ; `discard()` ⇒ fichiers absents ; requête sur le clone ⇒ `Err(Discarded)` ;
  - `#[covers("SET.WORK.01")] stale_base_of_killed_instance_is_removed_at_startup` : le test relance son propre exécutable (`current_exe`, test ignoré `child_holds_a_base`, dossier passé par `MA_TEST_WORKDIR`), attend « prêt » sur sa sortie, le tue (`Child::kill`), puis `Workspace::open` ⇒ fichiers de l'enfant dans `removed`, dossier sans fichier de l'enfant ;
  - `#[covers("SET.WORK.01")] live_instance_base_is_kept` : même montage, enfant vivant ⇒ `kept_live == 1`, ses fichiers présents ;
  - `foreign_files_are_never_deleted` : `README.txt` et `ma-foo.sqlite` restent ;
  - `two_workspaces_in_one_process_are_two_instances` ;
  - `unwritable_workspace_is_an_error` (Review Focus 1) : dossier en mode 0555 ⇒ `Workspace::open` ou `create_store` rend `Err(Io)`, sans panique (en root : message de non-vérification).
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-store` ; Expected : FAIL (compilation).
- [ ] **Step 3 : Implémenter** (`rusqlite` ajouté par `cargo add rusqlite --features bundled -p ma-store`, version consignée dans `Cargo.lock`), puis `MA_WORK_DIR` dans l'environnement de l'étape « tests + couverture » de `ci.rs`.
- [ ] **Step 4 : PASS** — même commande, puis `cargo deny check` (licences de `rusqlite` et `libsqlite3-sys` acceptées).
- [ ] **Step 5 : Commit** : `feat(ma-store): espace de travail, verrou d'instance, nettoyage au démarrage, bases supprimées à la fermeture`.

---

### Task 4 : `ma-store` — écrivain, table d'images compacte, PCR, pistes et unités

**Files:**
- Create: `crates/ma-core/src/track.rs`, `crates/ma-store/src/{writer.rs,frames.rs,units.rs}`
- Modify: `crates/ma-core/src/lib.rs` (`Progress` déplacé de `ma-ts`, réexporté par `ma-ts`), `crates/ma-ts/src/{index.rs,lib.rs}` (déplacement de `Progress` seulement), `crates/ma-store/src/{store.rs,schema.rs,lib.rs}`

**Interfaces:**
- Consumes : `Workspace`, `Store`, `StoreOptions` (Tâche 3).
- Produces (`ma-core`) :

```rust
pub struct Progress { pub bytes_done: u64, pub bytes_total: u64, pub complete: bool }    // déplacé tel quel
pub enum AudioCodec { AacAdts, AacLatm, Ac3, Eac3, MpegAudio }
pub enum TrackKind { Audio(Option<AudioCodec>) /* None : codec non reconnu (AC-4…) */, Subtitles, Teletext, Scte35, VideoOther, Data }
pub enum UnitKind { AudioFrame, Pes, Section }
pub enum TimeKind { Pts, Derived /* PTS du PES + durées des trames précédentes */, Arrival /* PCR interpolé */, None }
pub enum AlignRule { Overlap, LastAtOrBefore, StartsIn }
impl TrackKind { pub fn rule(self, unit: UnitKind) -> AlignRule; }
    // AudioFrame ⇒ Overlap ; Pes d'une piste Audio, Subtitles, Teletext ⇒ LastAtOrBefore ; Scte35, Data, VideoOther ⇒ StartsIn
pub struct Unit { pub pid: u16, pub seq: u64, pub offset: u64, pub size: u32, pub kind: UnitKind, pub time_kind: TimeKind,
                  pub pts33: Option<u64>, pub duration: Option<u32>, pub time: Option<i64> /* repère de l'index */,
                  pub seg: Option<u32> /* segment retenu */, pub seg_hint: u32, pub damaged: bool }
pub enum AlignStatus { Complete, Partial, NearDiscontinuity { unaligned: u32 } }
pub struct TrackUnits { pub pid: u16, pub kind: TrackKind, pub rule: AlignRule, pub status: AlignStatus, pub units: Vec<Unit> }
pub struct Alignment { pub video_pid: u16, pub pres_idx: u32, pub time: i64, pub duration: i64, pub captions: bool, pub tracks: Vec<TrackUnits> }
```

- Produces (`ma-store`) :

```rust
pub const WRITE_QUEUE: usize = 16;
pub const MAX_UNIT_TICKS: i64 = 45_000;
pub struct TrackRow { pub pid: u16, pub program: u16, pub stream_type: u8, pub kind: TrackKind, pub unit: UnitKind }
pub struct PcrRow { pub pid: u16, pub packet_index: u64, pub offset: u64, pub pcr: i64, pub discontinuity: bool }
pub struct WriterStats { pub rows: u64, pub commits: u64, pub max_queue: usize, pub busy: Duration }
impl Store {
    // écriture (fil « ma-store » ; bloque quand WRITE_QUEUE lots attendent)
    pub fn put_frames(&self, track: u16, first: u32, row_len: usize, rows: Vec<u8>) -> Result<(), StoreError>;
    pub fn put_pcrs(&self, rows: Vec<PcrRow>) -> Result<(), StoreError>;
    pub fn put_tracks(&self, rows: Vec<TrackRow>) -> Result<(), StoreError>;
    pub fn put_units(&self, rows: Vec<Unit>, horizon: Option<(u16 /* programme */, i64)>) -> Result<(), StoreError>;
    pub fn flush(&self) -> Result<(), StoreError>;                  // rend la main quand tout l'envoyé est validé
    pub fn committed_frames(&self, track: u16) -> u32;              // lignes validées [0, n)
    pub fn unit_horizon(&self, program: u16) -> Option<i64>;        // horizon validé (Tâche 8)
    pub fn writer_stats(&self) -> WriterStats;
    // lecture : connexion « navigation »
    pub fn frame_row(&self, track: u16, idx: u32) -> Result<Option<Vec<u8>>, StoreError>;
    // lecture : connexion « requêtes »
    pub fn pcrs(&self, pid: u16, from_offset: u64, to_offset: u64) -> Result<Vec<PcrRow>, StoreError>;
    pub fn tracks(&self) -> Result<Vec<TrackRow>, StoreError>;
    pub fn units_overlapping(&self, pid: u16, from: i64, to: i64) -> Result<Vec<Unit>, StoreError>;   // time < to && time + duration > from
    pub fn last_unit_at_or_before(&self, pid: u16, seg: u32, t: i64) -> Result<Option<Unit>, StoreError>;
    pub fn units_starting_in(&self, pid: u16, from: i64, to: i64) -> Result<Vec<Unit>, StoreError>;   // from <= time < to
    pub fn unaligned_count(&self, pid: u16, hints: RangeInclusive<u32>) -> Result<u32, StoreError>;
}
pub enum Detail { Tail(Vec<u8>), Stored, Absent }
pub struct FrameIndex { /* table compacte + détail non encore validé */ }
impl FrameIndex {
    pub fn new(track: u16, row_len: usize) -> FrameIndex;
    /// Entrées suivantes en ordre de décodage (decode_idx = published() + i), `by_pres` : decode_idx des
    /// rangs de présentation suivants, `rows` : leurs détails (row_len octets chacun), `committed` :
    /// `Store::committed_frames(track)` au moment de l'appel (le détail validé quitte la mémoire).
    pub fn push(&mut self, entries: &[FrameEntry], by_pres: &[u32], rows: &[u8], committed: u32);
    pub fn published(&self) -> u32; pub fn entry(&self, decode_idx: u32) -> Option<FrameEntry>;
    pub fn decode_idx_of(&self, pres_idx: u32) -> Option<u32>; pub fn last_pts(&self) -> Option<i64>;
    pub fn detail(&self, decode_idx: u32) -> Detail;     // Stored : lire Store::frame_row hors du verrou de l'appelant
    pub fn heap_bytes(&self) -> usize;                   // capacité réellement allouée
}
```

- **Table compacte** : stockage en colonnes par blocs de 65 536 entrées (aucune réallocation d'un grand `Vec`) : `pts: i64`, `pres_delta: i16` (pres_idx − decode_idx), `tag: u8` (type d'image 2 bits, RAP 3 bits, image de tête 2 bits), `dec_delta: i16` (par rang de présentation : decode_idx − pres_idx). Écart hors de `i16`, et `pres_span` des `Recovery`, dans des `BTreeMap<u32, u32>` creuses.
- **Écrivain** : une connexion, un fil `ma-store`, file `sync_channel(WRITE_QUEUE)`. Il vide la file dans une transaction, valide, applique `commit_delay` (tests), puis met à jour `committed_frames` et `unit_horizon` (atomiques). `frames` : `(track, idx) → data` en `WITHOUT ROWID` ; `units` : clé `(pid, seq)`, index `(pid, time)` et `(pid, seg_hint)` ; `pcrs` : clé `(pid, offset)`.

- [ ] **Step 1 : Tests qui échouent** :
  - `frame_index_roundtrip` (proptest, 1 à 10 000 entrées, permutation de présentation aléatoire dans des fenêtres de 16, plus un écart de 40 000 et un `Recovery { pres_span: 70_000 }`) : `entry` et `decode_idx_of` rendent exactement l'entrée ;
  - `frame_index_is_compact` : 1 000 000 d'entrées ⇒ `heap_bytes() / 1_000_000 <= 16` ;
  - `detail_comes_from_tail_until_committed` : `push` de 100 lignes avec `committed = 0` ⇒ `detail(5) == Tail(ligne 5)` ; `put_frames` + `flush` puis `push` suivant avec `committed = committed_frames()` ⇒ `detail(5) == Stored` et `frame_row(t, 5) == ligne 5` ;
  - `queue_is_bounded` : `commit_delay` 200 ms, 40 `put_frames` depuis un autre fil ⇒ après 100 ms, au plus `WRITE_QUEUE + 1` acceptés ; tous validés après `flush` ;
  - `put_after_discard_is_an_error` ;
  - `unit_queries_follow_the_rules` : trames toutes les 2160 de 0 à 21 600, durée 2160 ⇒ `units_overlapping(3000, 6600)` = temps {2160, 4320, 6480} ; `last_unit_at_or_before(seg 0, 5000)` = 4320 ; `units_starting_in(4320, 6480)` = {4320} ; 3 unités non alignées d'indice 2 ⇒ `unaligned_count(1..=3) == 3`, `unaligned_count(4..=5) == 0` ;
  - `pcrs_between_offsets` ; `tracks_roundtrip` ; `track_kind_rules` (table de `TrackKind::rule`).
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-store -p ma-core -p ma-ts --all-features` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter.**
- [ ] **Step 4 : PASS** — même commande, puis `cargo nextest run --workspace`.
- [ ] **Step 5 : Commit** : `feat(ma-store): écrivain à file bornée, table d'images compacte, détail en base, PCR, pistes et unités`.

---

### Task 5 : `ma-store` — rapport : sourdine, groupes, pagination, recherche

**Files:**
- Create: `crates/ma-store/src/{report.rs,search.rs}`, `crates/ma-store/examples/report_bench.rs`
- Modify: `crates/ma-store/{Cargo.toml (dev : ma-ts avec la feature testutil, ma-trace, proptest),src/lib.rs,src/writer.rs,src/schema.rs}`

**Interfaces:**
- Consumes : écrivain (Tâche 4), `TextRenderer` et `StoredMessage` (déclarés en Tâche 3), `ma_core::{Message, MessageSink, Param, Severity, Family}`.
- Produces :

```rust
pub struct StoredMessage {   // champs (déclaration de la Tâche 3) pub seq: u64, pub id: String, pub severity: Severity, pub family: Family, pub sub_family: String,
                           pub offset: Option<u64>, pub pid: Option<u16>, pub decode_idx: Option<u32>, pub params: Vec<(String, Param)> }
#[derive(Default, Clone)]
pub struct MessageFilter { pub severities: Vec<Severity>, pub families: Vec<Family>, pub sub_families: Vec<String>,
                           pub pids: Vec<u16>, pub ids: Vec<String>, pub text: Option<String> }   // liste vide = pas de filtre
pub enum PageFrom { Start, End, After(u64), Before(u64) }
pub struct MessageCounts { pub errors: u64, pub warnings: u64, pub infos: u64, pub muted: u64 }
pub struct MessageGroup { pub id: String, pub pid: Option<u16>, pub severity: Severity, pub family: Family,
                          pub stored: u64, pub total: u64, pub first_seq: u64 }
pub struct StoreSink { /* Arc<Store>, lot de 1024 */ }            // impl MessageSink ; Drop envoie le reste
impl Store {
    pub fn message_sink(self: &Arc<Self>) -> StoreSink;
    pub fn messages(&self, f: &MessageFilter, from: PageFrom, limit: u32) -> Result<Vec<StoredMessage>, StoreError>;  // seq croissant
    pub fn messages_at(&self, f: &MessageFilter, row: u64, limit: u32) -> Result<Vec<StoredMessage>, StoreError>;
    pub fn message_counts(&self, f: &MessageFilter) -> Result<MessageCounts, StoreError>;
    pub fn message_groups(&self, f: &MessageFilter) -> Result<Vec<MessageGroup>, StoreError>;
    pub fn rebuild_search(&self, renderer: Arc<dyn TextRenderer>) -> Result<(), StoreError>;   // changement de langue
}
```

- **Sourdine** (D3) : clé (identifiant, PID ; « aucun » compte comme une valeur). Au-delà de `mute_after`, le message n'est plus enregistré, seul le compteur `total` de sa clé augmente. Tous les compteurs vivent dans `message_counts` (clé, gravité, famille, `stored`, `total`).
- **Pagination** par curseur sur `seq` (`After`/`Before`), sans `OFFSET` ; `messages_at` (position dans une barre de défilement) peut utiliser `OFFSET`.
- **Recherche** (D2) : table FTS5 `messages_fts(text, tokenize = 'unicode61 remove_diacritics 2')`, `rowid = seq`, remplie par l'écrivain avec `renderer.render(m)`. La requête est découpée en mots, chacun devient `"mot"*`, et les mots sont combinés par ET. Sans renderer, un filtre `text` rend `Err(SearchUnavailable)`.
- Les paramètres sont sérialisés dans une colonne texte ; le format est libre, l'aller-retour est testé.
- `report_bench` : `cargo run --release -p ma-store --example report_bench -- --messages <n> --json <out>` ⇒ JSON `{messages, insert_ms, first_page_ms, last_page_ms, middle_page_ms, count_ms, groups_ms, search_ms, vm_hwm_delta_kb, db_bytes}` (pages de 100, renderer factice).

- [ ] **Step 1 : Tests qui échouent** :
  - `#[covers("RPT.MUTE.01")] mute_after_100_keeps_100_and_counts_10000` : 10 001 paquets TS sur 0x101 dont le CC saute à chaque paquet, poussés dans `ma_ts::PesAssembler` avec `store.message_sink()`, `mute_after = Some(100)` ⇒ après `flush`, `messages(id ts-cc-gap)` rend 100 lignes, `message_groups` rend `stored == 100`, `total == 10_000` ;
  - `#[covers("RPT.GROUP.01")] cc_errors_are_grouped_per_pid` : 3 `ts-cc-gap` sur 0x0101 et 2 sur 0x0102 ⇒ groupes `[(ts-cc-gap, 0x101, 3), (ts-cc-gap, 0x102, 2)]` ; filtre `ids = [ts-cc-gap]`, `pids = [0x101]` ⇒ exactement 3 messages ;
  - `filters_combine` : gravité, famille, sous-famille, PID ;
  - `pages_cover_everything_once` : 10 000 messages, pages de 100 depuis `Start` par `After` ⇒ tous les `seq` dans l'ordre ; depuis `End` par `Before` ⇒ les mêmes, à l'envers ;
  - `messages_at_matches_the_filtered_order` : ligne 5 000 sous un filtre de gravité ⇒ le 5 001e message de ce filtre ;
  - `search_finds_rendered_words_by_prefix` : renderer factice ⇒ « pcr » trouve les messages au texte « PCR … », « discontin » trouve « discontinuité », « reference » trouve « référence » ; « CR » ne trouve pas « PCR » (D2) ;
  - `rebuild_search_switches_language` ; `search_without_renderer_is_unavailable` ;
  - `params_roundtrip` (proptest sur `Param`) ; `fts5_is_available` ;
  - `#[covers("RPT.SCALE.01")] five_million_messages_page_fast` (D6) : 5 000 000 de messages de 50 identifiants et 20 PID insérés, puis `messages(Start, 100)`, `messages(End, 100)` et `messages_at(2_500_000, 100)` chacun en moins de 1 s, et `VmHWM` du processus augmenté de moins de 200 Mio par rapport à avant l'insertion.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-store` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter**, puis l'exemple `report_bench`.
- [ ] **Step 4 : PASS** — même commande ; `cargo run --release -p ma-store --example report_bench -- --messages 100000 --json /dev/stdout` produit le JSON.
- [ ] **Step 5 : Commit** : `feat(ma-store): rapport en base — sourdine, groupes, pagination par curseur, recherche FTS5`.

---

### Task 6 : `ma-es` — trames audio et présence de sous-titres CEA-608/708

**Files:**
- Create: `crates/ma-es/src/audio/{mod.rs,adts.rs,latm.rs,ac3.rs,mpeg.rs}`, `crates/ma-ts/tests/corpus_audio.rs`, `fuzz/fuzz_targets/es_audio.rs`
- Modify: `crates/ma-es/src/{lib.rs,h264.rs,hevc.rs,mpeg2.rs}` (`AuMeta::captions`), `fuzz/Cargo.toml`, `xtask/src/fuzz.rs` (`TARGETS` + `es_audio`)

**Interfaces:**
- Consumes : `ma_core::AudioCodec` (Tâche 4) ; `ma_ts::PesAssembler` et `ma_testkit::ffprobe_stream_packets` dans les tests de corpus (Tâche 2).
- Produces :

```rust
pub struct AudioFrame { pub start: u64, pub end: u64, pub samples: u32, pub sample_rate: u32 /* 0 : inconnue (LATM sans configuration) */ }
pub trait AudioFramer: Send {
    fn push(&mut self, data: &[u8], out: &mut Vec<AudioFrame>);
    fn gap(&mut self);                 // octets perdus : état partiel oublié, resynchronisation
    fn finish(&mut self, out: &mut Vec<AudioFrame>);
    fn take_skipped(&mut self) -> u64; // octets ignorés depuis le dernier appel (resynchronisation)
}
pub fn audio_framer(codec: AudioCodec) -> Box<dyn AudioFramer>;
pub fn ticks_for_samples(samples: u64, sample_rate: u32) -> Option<u64>;   // floor(samples × 90 000 / rate) ; rate 0 ⇒ None
pub struct AuMeta { /* … */ pub captions: bool }   // champ ajouté
```

- **Règles** (en-têtes seulement, aucun décodage du son ; trame bornée à 64 Kio) :
  - **verrouillage** : un en-tête n'est accepté que si l'en-tête suivant, à `start + longueur`, est valide et du même type (sauf à `finish`) ; les octets sautés sont comptés ;
  - **ADTS** : synchro 0xFFF, `layer` 0, fréquence par `sampling_frequency_index` (< 13), `frame_length` (13 bits, en-tête compris, ≥ 7), échantillons = 1024 × (`number_of_raw_data_blocks_in_frame` + 1) ;
  - **LOAS/LATM** : synchro 0x2B7 (11 bits), longueur = 3 + `audioMuxLengthBytes` ; `useSameStreamMux == 0` ⇒ lire `StreamMuxConfig` (seulement `audioMuxVersion == 0`) : `numSubFrames`, puis `AudioSpecificConfig` (`audioObjectType`, échappement 31 ; `samplingFrequencyIndex`, 0xF ⇒ 24 bits explicites ; `frameLengthFlag` du `GASpecificConfig` ⇒ 960 au lieu de 1024). Échantillons = (960 ou 1024) × (`numSubFrames` + 1), à la fréquence du cœur (HE-AAC : la durée ne change pas). Configuration inconnue ou version 1 ⇒ `sample_rate = 0` ;
  - **AC-3** : synchro 0x0B77, `bsid` ≤ 10, taille par la table `frmsizecod` × `fscod` (A/52 tableau 5.18), 1536 échantillons ;
  - **E-AC-3** : synchro 0x0B77, `bsid` 11 à 16, taille = (`frmsiz` + 1) × 2, `fscod` = 3 ⇒ `fscod2` et 6 blocs, sinon `numblkscod` ⇒ 1, 2, 3 ou 6 blocs ; échantillons = 256 × blocs. Une sous-trame dépendante (`strmtyp` 1) ou de `substreamid` ≠ 0 est fusionnée dans la trame courante (même instant) ;
  - **MPEG audio** : synchro 11 bits, version (MPEG-1, 2, 2.5), couche I, II ou III, débit (index 0 « libre » et 15 refusés), fréquence, `padding` ; taille ISO/IEC 11172-3 / 13818-3 (couche I : (12 × débit / fréquence + bourrage) × 4 ; II : 144 × débit / fréquence + bourrage ; III : 144 en MPEG-1, 72 en MPEG-2/2.5) ; échantillons : 384, 1152, 1152 ou 576.
  - **CEA-608/708** : `captions = true` si l'AU contient un SEI `user_data_registered_itu_t_t35` (H.264 type 4 ; HEVC NAL 39, type 4) avec `itu_t_t35_country_code` 0xB5, `provider_code` 0x0031, `user_identifier` « GA94 » et `user_data_type_code` 0x03, ou (MPEG-2) un `user_data` (0xB2) qui commence par « GA94 » 0x03. Seuls les octets déjà gardés (`MAX_HEADER_BYTES`) sont lus.

- [ ] **Step 1 : Tests qui échouent** :
  - (`ma-ts/tests/corpus_audio.rs`, ES tiré du TS par `PesAssembler`) `mp2_frames_match_ffprobe` (`ts_tracks` 0x101 : nombre et tailles des trames = `ffprobe_stream_packets`, 1152 échantillons, 48 000 Hz), `ac3_frames_match_ffprobe` (0x102, 1536), `latm_frames_match_ffprobe` (0x103, 1024, tailles égales), `adts_frames_match_ffprobe` (`ts_ref` 0x101), `eac3_frames_match_ffprobe` (`ts_ref` 0x102) ;
  - `framing_is_independent_of_chunking` (proptest, découpages aléatoires, 5 codecs) ;
  - `gap_resyncs_on_next_frame` ; `garbage_between_frames_is_skipped_and_counted` (37 octets parasites ⇒ `take_skipped() == 37`, trames suivantes intactes) ;
  - `latm_rate_is_unknown_until_config` ; `eac3_dependent_substream_is_merged` ;
  - `ticks_for_samples_values` : (1152, 48 000) ⇒ 2160 ; (1536, 48 000) ⇒ 2880 ; (1024, 48 000) ⇒ 1920 ; (3456, 44 100) ⇒ 7053 ; rate 0 ⇒ `None` ;
  - `#[covers("SYN.ROBUST.01")] audio_framers_never_panic` (proptest) ;
  - `h264_cea708_sei_sets_captions`, `hevc_cea708_sei_sets_captions`, `mpeg2_ga94_user_data_sets_captions` (synthétiques), `other_t35_payload_is_not_captions` ; corpus : aucune AU de `h264_720p_closed` n'a `captions`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-es -p ma-ts --all-features` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter**, avec la cible `es_audio` (octets → les 5 découpeurs).
- [ ] **Step 4 : PASS** — même commande, puis `cargo nextest run -p xtask` (`fuzz_targets_match_directory`).
- [ ] **Step 5 : Commit** : `feat(ma-es): trames audio ADTS, LATM, AC-3, E-AC-3, MPEG audio ; présence de sous-titres CEA-608/708`.

---

### Task 7 : `ma-ts` — index sur l'espace de travail

**Files:**
- Create: `crates/ma-ts/src/file.rs`, `crates/ma-ts/examples/index_bench.rs`
- Modify: `crates/ma-ts/{Cargo.toml,src/index.rs,src/source.rs,src/scan.rs,src/lib.rs}`, `crates/ma-ts/tests/{corpus_index.rs,source.rs}`, `crates/ma-ts/examples/read_amp.rs`, `fuzz/fuzz_targets/ts_index.rs`, `crates/ma-ffmpeg/{tests/common/mod.rs,examples/engine_bench.rs}`, `tools/transport-bench/src-tauri/src/lib.rs` (compilation seulement)

**Interfaces:**
- Consumes : `Store`, `FrameIndex`, `StoreSink`, `shared_workspace`, `Workspace::temporary` (Tâches 3 à 5) ; `AuMeta::captions` (Tâche 6).
- Produces :

```rust
pub struct AuInfo { /* champs de M2a */ pub captions: bool }
pub struct Segment { pub seg: u32, pub first_decode_idx: u32, pub start_offset: u64, pub anchor_raw33: u64,
                     pub anchor: i64, pub lo: i64, pub hi: i64 }     // repère de l'index ; tenu à jour à chaque publication
pub enum IndexError { Io(IoError), Cancelled, Store(StoreError) }
pub enum OpenError { /* M2a */ Store(StoreError) }
impl TsIndex {
    pub fn new(format: PacketFormat, bytes_total: u64, store: Arc<Store>) -> TsIndex;
    pub fn store(&self) -> &Arc<Store>;
    pub fn au(&self, pid: u16, decode_idx: u32) -> Result<Option<AuInfo>, StoreError>;   // traîne en mémoire, sinon base, hors du verrou
    pub fn pcrs(&self, pcr_pid: u16) -> Result<Vec<PcrSample>, StoreError>;
    pub fn segments(&self, pid: u16) -> Vec<Segment>;
}
impl VideoIndex { /* pid, codec, published, entry, decode_idx_of, last_pts ; `au` retiré */ pub fn heap_bytes(&self) -> usize; }
pub struct TsFile { /* Arc<TsIndex>, Arc<BlockCache<FileSource>>, IndexHandle */ }
impl TsFile {
    pub fn start(file: FileSource, format: PacketFormat, start: u64, store: Arc<Store>) -> TsFile;   // indexation en fond, messages vers store.message_sink()
    pub fn index(&self) -> &Arc<TsIndex>; pub fn io(&self) -> &Arc<BlockCache<FileSource>>;
    pub fn source(&self, pid: u16) -> Option<TsAuSource>;
    pub fn wait_first_frame(&self) -> Result<u16, OpenError>;   // règle de choix et d'attente de open_progressive (M2a)
    pub fn cancel(&self); pub fn is_finished(&self) -> bool; pub fn join(&mut self) -> Result<(), IndexError>;
}
impl TsAuSource {
    pub fn open(path: &Path) -> Result<TsAuSource, OpenError>;                               // inchangée : base dans shared_workspace()
    pub fn open_progressive(path: &Path) -> Result<(TsAuSource, IndexHandle), OpenError>;    // inchangée
    pub fn open_in(path: &Path, store: Arc<Store>) -> Result<TsAuSource, OpenError>;
    pub fn open_progressive_in(path: &Path, store: Arc<Store>) -> Result<(TsAuSource, IndexHandle), OpenError>;
}
#[cfg(any(test, feature = "testutil"))] impl TsIndex { pub fn for_test(format: PacketFormat, bytes_total: u64) -> TsIndex; }  // base dans Workspace::temporary()
```

- **Publication** : un lot (Batch) devient (1) `store.put_frames(pid, first, RECORD_BYTES, lignes)`, **hors** du verrou de `TsIndex` ; (2) sous le verrou d'écriture, `FrameIndex::push(…, committed = store.committed_frames(pid))` et la mise à jour de `segments`. Les PCR passent par `put_pcrs` (tampon de `MAX_PCR_PENDING`). En fin d'indexation, `store.flush()` avant la publication de `complete`.
- `Record` garde sa disposition, sérialisée en `RECORD_BYTES` octets petit-boutistes (`to_bytes` / `from_bytes`), avec le drapeau `FLAG_CAPTIONS = 8`.
- `index_bench` : `cargo run --release -p ma-ts --example index_bench -- --file <ts> [--work-dir <d>] --json <out>` ⇒ `{bytes, open_ms, first_publish_ms, index_ms, frames, units, pcrs, messages, writer: {rows, commits, max_queue, busy_ms, rows_per_s}, vm_hwm_kb, frame_index_heap_bytes, db_bytes}` (`units` vaut 0 avant la Tâche 8).

- [ ] **Step 1 : Tests qui échouent** (les tests de M2a de `ma-ts` et `ma-ffmpeg` passent sans changer leurs assertions, à l'API près) :
  - `published_detail_is_readable_before_commit` : `commit_delay` 500 ms, `open_progressive_in(hevc_720p_main10)` rend la main en moins de 300 ms ; `au_info(0)` et `read_au(0)` réussissent avant toute validation ;
  - `pcrs_are_read_back_from_the_store` (reprise de `pcr_samples_are_unwrapped`) ;
  - `messages_reach_the_store` : `h264_720p_closed` en mémoire, un paquet vidéo retiré ⇒ après `join`, exactement un `ts-cc-gap` en base, avec PID 0x100 et position ;
  - `video_index_heap_is_compact` : `uhd_big` si présent ⇒ `heap_bytes() / published() <= 16` ;
  - `#[covers("PERF.INDEX.02")] indexing_uhd_big_memory_under_200_mib` (repris, base comprise) ;
  - `store_is_deleted_when_ts_file_is_dropped` ;
  - `discarded_store_stops_indexing` : `commit_delay` 200 ms (l'indexeur attend la file d'écriture), `discard()` pendant l'indexation de `hevc_720p_main10` ⇒ `join` rend `Err(Store(Discarded))` en moins de 500 ms ;
  - `message_flood_keeps_memory_bounded` (Review Focus 4) : TS synthétique de 200 000 paquets vidéo à CC cassé, sourdine coupée ⇒ 200 000 `ts-cc-gap` en base, `VmHWM` augmenté de moins de 64 Mio.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-ts --all-features` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter**, migrer les appelants (fuzz : `TsIndex::new` sur une base de `Workspace::temporary()` partagée, une base par entrée), puis `index_bench`.
- [ ] **Step 4 : PASS** — Run: `cargo nextest run --workspace` puis `cd tools/transport-bench/src-tauri && cargo build` ; Expected : PASS et le banc compile.
- [ ] **Step 5 : Commit** : `feat(ma-ts): index à table compacte, détail, PCR et messages dans la base de travail ; TsFile`.

---

### Task 8 : `ma-ts` — unités horodatées de chaque piste

**Files:**
- Create: `crates/ma-ts/src/tracks.rs`, `crates/ma-ts/tests/corpus_tracks.rs`
- Modify: `crates/ma-ts/src/{index.rs,messages.rs,lib.rs}`, `locales/{fr,en}/engine.ftl`

**Interfaces:**
- Consumes : `audio_framer`, `ticks_for_samples` (Tâche 6) ; `put_units`, `put_tracks`, `TrackRow`, `Unit` (Tâche 4) ; `SectionAssembler`, `PesAssembler`, segments et `seg` de `EntryBuilder` (Tâche 7).
- Produces :

```rust
pub const MARGIN_TICKS: i64 = 180_000;
pub const MAX_PENDING_UNITS: usize = 65_536;
impl TsIndex { pub fn tracks(&self) -> Result<Vec<TrackRow>, StoreError>; pub fn reference_video(&self, program: u16) -> Option<u16>; }
// messages : `ts-audio-resync` (pid, skipped) — Transport, sous-famille « tracks »
```

- **Pistes** : tout PID d'ES de chaque programme (PMT) autre qu'une vidéo analysée devient une piste (`put_tracks`), une seule fois par PID (1er programme qui le déclare). `TrackKind` vient de `StreamKind` (`Video(None)` ⇒ `VideoOther`, `Audio(Some(Ac4))` et `Audio(None)` ⇒ `Audio(None)`). Unité : `AudioFrame` pour les 5 codecs reconnus ; `Section` pour `Scte35`, pour le type 0x05, et pour un `Data` dont la 1re charge PUSI ne commence pas par `00 00 01` ; sinon `Pes`. **Vidéo de référence** d'un programme : sa 1re vidéo analysée dans l'ordre de la PMT.
- **Horodatage des trames audio** :

```text
Par PID : découpeur ma-es, PES récents (début dans l'ES, PTS, pris), ancre (pts33, échantillons depuis l'ancre, fréquence).
Trame f [start, end) émise ; p = PES qui contient l'octet `start` :
  si p a un PTS non pris et qu'aucun trou ne sépare le début de p de `start` :
      ancre = (PTS de p, 0, f.sample_rate) ; pts33 = PTS ; time_kind = Pts ; p pris
  sinon si ancre présente et f.sample_rate == ancre.fréquence > 0 :
      pts33 = (ancre.pts + ticks_for_samples(ancre.échantillons, fréquence)) mod 2^33 ; time_kind = Derived
  sinon : pts33 = None ; time_kind = None
  duration = ticks_for_samples(n + f.samples) − ticks_for_samples(n), n = ancre.échantillons ; puis ancre.échantillons += f.samples
Trame qui chevauche un trou : damaged ; après un trou, l'ancre est oubliée (gap() du découpeur).
```

- **Unités PES** : du PUSI au PUSI suivant (ou à la fin) ; `offset` = paquet du PUSI ; `size` = octets de charge reçus ; PTS du PES (`Pts`), sinon instant d'arrivée (`Arrival`). **Sections** : une unité par section complète (`offset` = `Section::offset`), instant d'arrivée.
- **Instant d'arrivée** (spec §10.3), à partir des deux derniers PCR (o0, c0), (o1, c1) du PID de PCR du programme : `c = c1 + (offset − o1) × (c1 − c0) / (o1 − o0)` si o1 > o0 et c1 > c0, sinon c1 ; `pts33 = (c / 300) mod 2^33`. Aucun PCR vu ⇒ `TimeKind::None`.
- **Repère de l'index** (spec §10.5) : à son extraction, chaque unité reçoit `seg_hint` = segment courant de la vidéo de référence de son programme. Elle attend dans une file par programme, puis est résolue à chaque publication :

```text
Pour un segment publié s de la vidéo de référence : t_s(u) = anchor(s) + wrap_diff(u.pts33, anchor_raw33(s)) ;
  fits(s, u) = lo(s) − MARGIN_TICKS ≤ t_s(u) ≤ (s dernier segment et indexation non finie ? +∞ : hi(s) + MARGIN_TICKS).
u (h = seg_hint) est résoluble si h est publié et si : h+1 est publié, ou hi(h) ≥ t_h(u) + MARGIN_TICKS,
  ou l'indexation est finie, ou la file dépasse MAX_PENDING_UNITS (les plus anciennes d'abord).
Résolution : C = {s ∈ {h−1, h, h+1} publié | fits(s, u)} ; |C| = 1 ⇒ time = t_s(u), seg = s ; sinon time = None (non alignée).
Programme sans vidéo de référence, ou pts33 = None : time = None sans attente (PTS brut seul).
horizon(programme) = min(hi(dernier segment publié), min des t_h(u) − MARGIN_TICKS des unités en attente dont h est publié),
  envoyé avec les unités résolues (put_units) ; il ne recule jamais.
```

- [ ] **Step 1 : Tests qui échouent** (`corpus_tracks.rs`, sauf mention) :
  - `audio_frames_match_ffprobe` : `ts_tracks`, PID 0x101, 0x102, 0x103 ⇒ suite des `pts33` = PTS ffprobe modulo 2^33, tailles égales, `duration` 2160, 2880 et 1920 ; `time_kind == Pts` pour la 1re trame de chaque PES, `Derived` sinon ; `ts_ref` 0x101 (ADTS) et 0x102 (E-AC-3) de même ;
  - `subtitle_and_teletext_units_are_pes` : 0x104 ⇒ 4 unités `Pes`, `pts33` = PTS vidéo des images de présentation 10, 35, 60, 85 ; 0x105 ⇒ 2 unités, l'une `Pts` (image 50), l'autre `Arrival` ;
  - `scte35_sections_have_arrival_time` : 0x1F4 ⇒ autant d'unités `Section` que de paquets PUSI sur 0x1F4 dans le fichier, `time_kind == Arrival`, `pts33` égal (±1) à l'interpolation recalculée par le test depuis `pcrs()` ; 0x106 ⇒ 1 unité `Section` ;
  - `unrecognized_audio_falls_back_to_pes` : PID AC-4 synthétique avec 3 PES ⇒ 3 unités `Pes`, `TrackKind::Audio(None)` ;
  - `units_of_a_program_without_video_have_raw_pts_only` (programme radio synthétique) ;
  - `all_programs_have_units` : `mpts_tracks` ⇒ chaque PID MPEG audio a des trames égales à ffprobe ;
  - `lost_audio_packet_damages_one_frame_and_reanchors` (Review Focus 2) : `ts_tracks` en mémoire, un paquet de 0x101 retiré au milieu d'un PES ⇒ exactement une trame `damaged` ou des trames manquantes dans ce seul PES ; les trames de ce PES après le trou ont `pts33 == None` ; à partir du PES suivant, `pts33` égaux à ffprobe ;
  - `audio_pts_wrap_matches_ffprobe` (Review Focus 5) : `ts_tracks_wrap`, suites `pts33` égales à ffprobe modulo 2^33, `time` strictement croissants à travers 2^33 ;
  - `pending_units_are_bounded` (synthétique : vidéo sans RAP, 100 000 trames MPEG audio) ⇒ file ≤ `MAX_PENDING_UNITS`, toutes les unités écrites, avec `time == None` ;
  - `#[covers("SYN.ROBUST.01")] index_with_tracks_never_panics` (proptest de M2a étendu à un TS synthétique avec pistes) ;
  - `catalog_is_complete` (`ts-audio-resync`).
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-ts --all-features` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter.**
- [ ] **Step 4 : PASS** — même commande.
- [ ] **Step 5 : Commit** : `feat(ma-ts): unités horodatées de chaque PID de chaque programme (trames audio, PES, sections), repère de l'index`.

---

### Task 9 : `ma-ts` — requête d'alignement sur l'image

**Files:**
- Create: `crates/ma-ts/src/align.rs`, `crates/ma-ts/tests/corpus_align.rs`
- Modify: `crates/ma-ts/src/lib.rs`

**Interfaces:**
- Consumes : requêtes d'unités (Tâche 4), `segments`, `tracks`, `reference_video`, `unit_horizon` (Tâches 7 et 8), `AuInfo::captions`.
- Produces :

```rust
#[derive(Debug, thiserror::Error)]
pub enum AlignError { UnknownVideo, NotPublished, NotReferenceVideo, Store(#[from] StoreError) }
impl TsIndex { pub fn aligned(&self, video_pid: u16, pres_idx: u32) -> Result<Alignment, AlignError>; }
```

- **Règle** (documentée dans `align.rs`) :
  - T = PTS de l'index de l'image ; D = PTS de l'image de présentation suivante − T, sinon T − PTS de la précédente, sinon 3600 ; s = segment de l'image ;
  - pour chaque piste du programme de la vidéo (pistes de `tracks()` dont le PID est dans ce programme), règle `kind.rule(unit)` :
    - `Overlap` : `units_overlapping(pid, T, T + D)` ;
    - `LastAtOrBefore` : `last_unit_at_or_before(pid, s, T)` ;
    - `StartsIn` : `units_starting_in(pid, T, T + D)` ;
  - statut : `Partial` si l'indexation n'est pas finie et `unit_horizon(programme) < T + D + MAX_UNIT_TICKS` ; sinon `NearDiscontinuity { unaligned }` si s a un voisin, si T − lo(s) < `MARGIN_TICKS` ou hi(s) − T < `MARGIN_TICKS`, et si `unaligned = unaligned_count(pid, s−1..=s+1) > 0` ; sinon `Complete` ;
  - `captions` = `AuInfo::captions` de l'image ; une vidéo qui n'est pas la vidéo de référence de son programme ⇒ `NotReferenceVideo` (limite documentée : programme à plusieurs vidéos).

- [ ] **Step 1 : Tests qui échouent** :
  - `#[covers("DATA.ALIGN.01")] audio_overlap_matches_ffprobe` : `ts_tracks`, chaque `pres_idx` ; pour 0x101, 0x102 et 0x103, l'ensemble des `pts33` rendus égale l'ensemble des trames ffprobe telles que [pts, pts + durée) ∩ [T, T + D) ≠ ∅ (un seul segment, décalage nul) ; ensemble jamais vide ; statut `Complete` ;
  - `#[covers("DATA.ALIGN.01")] subtitles_last_at_or_before_and_scte35_starts_in` : pour chaque image, l'unité 0x104 rendue est la dernière des 4 dont le PTS ≤ T (aucune avant l'image 10) ; les sections 0x1F4 rendues sont exactement celles dont l'instant d'arrivée est dans [T, T + D), `time_kind == Arrival` ;
  - `#[covers("DATA.ALIGN.01")] splice_never_aligns_a_unit_to_the_wrong_segment` : `ts_tracks` mis bout à bout deux fois en mémoire (le PTS recule de 4 s : 2 segments) ⇒ pour toute image et toute trame audio rendue, `u.time − (anchor(u.seg) − anchor_raw33(u.seg))` ≡ `u.pts33` (mod 2^33), `u.seg` = segment de l'image ; les trames non alignées sont au plus le nombre de trames de 2 s de chaque piste (84, 63, 94) ; les images à plus de 2 s de la coupure ont le statut `Complete` ;
  - `#[covers("DATA.ALIGN.01")] mpts_all_programs_aligned` : `mpts_tracks`, image 10 de chacune des 3 vidéos ⇒ trames MPEG audio de son propre programme seulement, égales à ffprobe ;
  - `alignment_is_partial_until_horizon` : `ts_tracks` par `TsFile::start` avec `commit_delay` 300 ms ⇒ dès la 1re image publiée, une requête sur la dernière image publiée rend `Partial` pour au moins une piste (horizon pas encore validé) ; après `join`, la même requête rend `Complete` ;
  - `alignment_across_pts_wrap` (Review Focus 5) : `ts_tracks_wrap`, images autour du bouclage ⇒ trames 0x101 rendues non vides et égales à ffprobe ;
  - `captions_flag_is_reported` (TS synthétique, H.264 avec SEI GA94 sur l'image 3) ⇒ `captions` vrai pour cette image seulement ;
  - `unknown_video_and_unpublished_frame_are_errors`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-ts --all-features` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter.**
- [ ] **Step 4 : PASS** — même commande.
- [ ] **Step 5 : Commit** : `feat(ma-ts): alignement des unités des autres pistes sur l'image (recouvrement, dernière unité, début), statut partiel et discontinuité`.

---

### Task 10 : ES bruts — détection, lecteur, navigation en ordre de décodage

**Files:**
- Create: `crates/ma-es/src/detect.rs`, `crates/ma-open/{Cargo.toml,src/lib.rs,src/es_file.rs,src/messages.rs}`, `crates/ma-open/tests/es_file.rs`, `fuzz/fuzz_targets/es_detect.rs`
- Modify: `crates/ma-es/src/lib.rs`, `crates/ma-core/src/{media.rs,lib.rs}`, `crates/ma-decode/src/{navigator.rs,fake.rs}`, `crates/ma-ffmpeg/{Cargo.toml (dev : ma-open),tests/oracle.rs}`, `locales/{fr,en}/engine.ftl`, `fuzz/Cargo.toml`, `xtask/src/fuzz.rs`

**Interfaces:**
- Consumes : `framer`, `AuBoundary` (`ma-es`) ; `FrameIndex`, `Store` (Tâches 3 et 4) ; `BlockCache`, `FileSource` (`ma-io`).
- Produces :

```rust
// ma-es
pub fn detect_es(head: &[u8]) -> Option<Codec>;
// ma-core
pub enum PtsOrder { Presentation /* PTS de l'index croissants en sortie du décodeur (R20) */, Decode /* PTS synthétiques en ordre de décodage */ }
pub trait AuSource { /* … */ fn pts_order(&self) -> PtsOrder { PtsOrder::Presentation } }
// ma-decode (feature fake)
impl FakeSource { pub fn decode_order(gops: u32, gop_len: u32, bframes: u32) -> FakeSource; }   // pres_idx = decode_idx, pts = decode_idx × 3600, PtsOrder::Decode
// ma-open
pub const ES_TRACK: u16 = 0;
pub struct EsFile { /* Arc<EsIndex>, cache, fil « ma-index » */ }
impl EsFile {
    pub fn start(file: FileSource, codec: Codec, store: Arc<Store>) -> EsFile;
    pub fn source(&self) -> EsAuSource; pub fn progress(&self) -> Progress;
    pub fn cancel(&self); pub fn is_finished(&self) -> bool; pub fn join(&mut self) -> Result<(), IndexError>;
}
pub struct EsAuSource;   // impl AuSource : pts_order() == Decode ; read_au lit [start, end) de l'ES par le cache de blocs
```

- **Détection** (`detect_es`, après l'échec de la détection TS) : un `00 00 01 BA` (pack PS) ou `00 00 01 BB` dans la tête ⇒ `None`. Sinon, codecs essayés dans l'ordre :
  - **HEVC** : un VPS (32), un SPS (33) et un PPS (34) dont l'en-tête de NAL est valide (`forbidden_zero_bit` 0, `nuh_layer_id` 0, `nuh_temporal_id_plus1` 1) ;
  - **H.264** : un SPS (7) lisible avec `profile_idc` ∈ {66, 77, 88, 100, 110, 122, 244, 44, 118, 128, 138, 139, 134, 135}, `level_idc` ≤ 62, `seq_parameter_set_id` ≤ 31, puis un PPS (8) ;
  - **MPEG-2** : un `sequence_header` (`B3`) avec largeur et hauteur non nulles, `aspect_ratio_information` 1 à 4 et `frame_rate_code` 1 à 8.

  Le premier codec qui satisfait sa condition est rendu.
- **Index d'ES brut** : un passage du découpeur de `ma-es` sur tout le fichier, publication à chaque bloc. `pres_idx = decode_idx`, `pts = decode_idx × 3600`, `Leading` et `RapKind` comme en M2a ; détail (début, fin, taille, paramètres, `captions`) dans la base par `FrameIndex`. Spec §10.2 : ni POC ni PTS calculés, et `pts_order() == Decode` dit « ordre de décodage, pas d'horodatage ».
- **Navigator en ordre de décodage** : avec `PtsOrder::Decode`, une image sortie est attribuée si son PTS est en attente (`in_flight`) et non ambigu, quel que soit l'ordre de sortie ; `last_out` ne sert plus de borne. La règle de `PtsOrder::Presentation` (R20) est inchangée.

- [ ] **Step 1 : Tests qui échouent** :
  - `#[covers("STRUCT.OPEN.03")] raw_es_codecs_are_detected` : têtes de 1 Mio de `es_h264` ⇒ `H264`, `es_hevc` ⇒ `Hevc`, `es_mpeg2` ⇒ `Mpeg2`, `es_h264_bin` ⇒ `H264` ; tête de `ts_ref`, texte, 1 Mio aléatoire (graine fixe), pack PS synthétique ⇒ `None` ;
  - `#[covers("SYN.ROBUST.01")] detect_es_never_panics` (proptest) ;
  - `es_index_matches_ffprobe_packets` : les 3 ES ⇒ nombre d'AU = paquets ffprobe, tailles égales (octets nuls de fin ignorés comme en M2a), RAP ⇔ `key` ;
  - `es_entries_are_in_decode_order` : `pres_idx == decode_idx`, `pts` strictement croissants, `pts_order() == Decode` ;
  - `es_file_store_is_deleted_on_drop` ;
  - (`ma-decode`) `decode_order_source_serves_every_frame` : `FakeSource::decode_order(3, 12, 2)` et `FakeFactory { output_key: ordre de présentation (POC) }` ⇒ chaque `decode_idx` demandé est servi avec la bonne image, sans `DuplicatePts` ; (`ma-decode`) les tests R20 de M2a (`duplicate_pts_never_serves_a_wrong_frame`…) restent verts ;
  - (`ma-ffmpeg`) `#[covers("STRUCT.OPEN.03")] raw_h264_navigation_shows_the_right_frames` : `es_h264` en `SoftwareOnly`, 20 `decode_idx` au hasard (graine fixe) ⇒ numéro incrusté = rang de présentation du paquet `decode_idx` de `h264_720p_closed` (rang de son PTS dans `ffprobe_packets`) ; idem 10 images de `es_hevc` ;
  - `catalog_is_complete` (`ma-open`).
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-es -p ma-open -p ma-decode -p ma-ffmpeg --features ma-decode/fake` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter**, avec la cible `es_detect`.
- [ ] **Step 4 : PASS** — même commande, puis `cargo nextest run --workspace`.
- [ ] **Step 5 : Commit** : `feat(ma-open): ES bruts H.264/HEVC/MPEG-2 détectés par le contenu, navigation en ordre de décodage`.

---

### Task 11 : `ma-open` — registre de formats

**Files:**
- Create: `crates/ma-open/src/{registry.rs,readers.rs}`, `crates/ma-open/tests/registry.rs`
- Modify: `crates/ma-open/src/{lib.rs,messages.rs}`, `locales/{fr,en}/engine.ftl`

**Interfaces:**
- Consumes : `TsFile`, `detect_format`, `TsIndex::aligned` (Tâches 7 et 9) ; `EsFile`, `detect_es` (Tâche 10) ; `Workspace`, `StoreOptions` (Tâche 3).
- Produces :

```rust
pub const PROBE_BYTES: usize = 1 << 20;
pub enum Location { File(PathBuf) }                         // M8 : URL, segments de playlist
pub trait Resolver: Send + Sync { fn open(&self, loc: &Location) -> Result<FileSource, IoError>; }
pub struct FsResolver;                                       // FileSource::open
pub struct Input { pub location: Location, pub file: FileSource, pub head: Vec<u8>, pub resolver: Arc<dyn Resolver> }
pub enum FormatKind { Ts { format: PacketFormat, start: u64 }, RawEs(Codec) }
pub struct VideoTrack { pub id: u16 /* PID, ou ES_TRACK */, pub codec: Codec, pub program: Option<u16> }
#[derive(Debug, thiserror::Error)]
pub enum OpenError { Empty, AccessDenied, Unrecognized, NoVideo, Io(IoError), Workspace(StoreError), Abandoned }
impl OpenError { pub fn message_id(&self) -> &'static str; }
    // open-empty, open-access-denied, open-unrecognized, open-no-video, open-io, open-workspace, open-abandoned
pub trait MediaFile: Send + Sync {
    fn format(&self) -> FormatKind;
    fn videos(&self) -> Vec<VideoTrack>;
    fn source(&self, video: u16) -> Option<Arc<dyn AuSource>>;
    fn progress(&self) -> Progress;
    fn wait_first_frame(&self) -> Result<u16, OpenError>;
    fn alignment(&self, video: u16, pres_idx: u32) -> Result<Alignment, AlignError>;   // ES brut : aucune piste
    fn store(&self) -> &Arc<Store>;
    fn close(&self);                                         // annule l'indexation, Store::discard
}
pub trait FormatReader: Send + Sync {
    fn name(&self) -> &'static str;
    fn detect(&self, head: &[u8]) -> Option<FormatKind>;
    fn open(&self, input: Input, kind: FormatKind, store: Arc<Store>) -> Result<Box<dyn MediaFile>, OpenError>;
}
pub struct Registry { /* Vec<Box<dyn FormatReader>> */ }
impl Registry {
    pub fn mvp() -> Registry;                                // TS, puis ES bruts
    pub fn with(readers: Vec<Box<dyn FormatReader>>) -> Registry;
    pub fn detect(&self, head: &[u8]) -> Option<(usize, FormatKind)>;
    /// `resolver.open` (permission refusée ⇒ AccessDenied), taille nulle ⇒ Empty, lecture de PROBE_BYTES au plus,
    /// `detect` (aucun ⇒ Unrecognized). Ne crée aucune base.
    pub fn probe(&self, loc: Location, resolver: Arc<dyn Resolver>) -> Result<(Input, usize, FormatKind), OpenError>;
    pub fn open_probed(&self, input: Input, reader: usize, kind: FormatKind, store: Arc<Store>) -> Result<Box<dyn MediaFile>, OpenError>;
    /// probe, puis ws.create_store(opts) (erreur ⇒ Workspace), puis open_probed.
    pub fn open(&self, loc: Location, resolver: Arc<dyn Resolver>, ws: &Arc<Workspace>, opts: StoreOptions) -> Result<Box<dyn MediaFile>, OpenError>;
}
```

- La base n'est créée qu'après une détection réussie. Rien ne suppose un fichier unique ni du TS : le lecteur reçoit le `Resolver` pour ouvrir d'autres ressources.

- [ ] **Step 1 : Tests qui échouent** :
  - `#[covers("STRUCT.OPEN.04")] empty_text_and_unreadable_files_are_reported` : vide ⇒ `Empty` (`open-empty`), texte ⇒ `Unrecognized` (`open-unrecognized`), mode 000 ⇒ `AccessDenied` (`open-access-denied`) ; ensuite, avec le même registre et le même espace de travail, `h264_720p_closed` s'ouvre ; aucune base ne reste après les échecs ;
  - `ts_files_open_as_ts` : `ts_ref` ⇒ `Ts { Ts188, 0 }`, `ts204_h264` ⇒ `Rs204`, `tts_h264` ⇒ `Tts192` ;
  - `#[covers("STRUCT.OPEN.03")] raw_es_open_as_raw_es` : les 4 ES ⇒ `RawEs(codec)`, `videos() == [VideoTrack { id: ES_TRACK, codec, program: None }]`, `source(ES_TRACK).len() > 0` après `wait_first_frame` ;
  - `detection_ignores_extension` : `ts_ref` copié en `x.h264` ⇒ `Ts` ; `es_h264` copié en `x.ts` ⇒ `RawEs(H264)` ;
  - `reader_can_open_other_locations_through_the_resolver` : un lecteur de test, placé en tête, reconnaît une tête « #EXTM3U », ouvre par le `Resolver` le fichier nommé à la 2e ligne et rend un `MediaFile` TS ⇒ l'API ne suppose ni fichier unique ni TS (anti-objectif de la spec, M8) ;
  - `ts_media_file_exposes_alignment` : `ts_tracks` ⇒ `alignment(0x100, 10)` a 7 pistes ;
  - `open_error_ids_are_in_catalog` ; `catalog_is_complete`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-open` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter.**
- [ ] **Step 4 : PASS** — même commande.
- [ ] **Step 5 : Commit** : `feat(ma-open): registre de formats (TS, ES bruts) par le contenu, erreurs d'ouverture identifiées`.

---

### Task 12 : `ma-open` — ouverture hors du fil appelant, abandon, changement de fichier

**Files:**
- Create: `crates/ma-open/src/task.rs`, `crates/ma-open/tests/task.rs`
- Modify: `crates/ma-open/src/lib.rs`

**Interfaces:**
- Consumes : `Registry::probe`, `Registry::open_probed`, `Resolver`, `MediaFile` (Tâche 11) ; `Workspace::create_store`, `Store::discard`, `StoreOptions` (Tâche 3).
- Produces :

```rust
pub enum OpenStatus { Opening, Ready, Failed, Abandoned }
pub struct Opener { /* Arc<Registry>, Arc<Workspace>, Arc<dyn Resolver>, StoreOptions */ }
impl Opener {
    pub fn new(registry: Arc<Registry>, workspace: Arc<Workspace>, resolver: Arc<dyn Resolver>, opts: StoreOptions) -> Opener;
    pub fn start(&self, loc: Location) -> OpenTask;         // fil « ma-open »
}
pub struct OpenTask { /* état partagé (Mutex + Condvar), drapeau d'abandon */ }
impl OpenTask {
    pub fn status(&self) -> OpenStatus;
    pub fn wait(&self, timeout: Duration) -> OpenStatus;
    pub fn take(self) -> Result<Box<dyn MediaFile>, OpenError>;   // attend Ready ou Failed
    pub fn abandon(self);                                        // rend la main aussitôt
}
pub struct Current { /* Opener, tâche en cours ou fichier ouvert */ }
impl Current {
    pub fn new(opener: Opener) -> Current;
    pub fn switch(&mut self, loc: Location);                // abandonne la tâche ou ferme le fichier courant (base supprimée), puis start
    pub fn status(&self) -> OpenStatus;
    pub fn file(&mut self) -> Option<&dyn MediaFile>;       // Ready ⇒ le fichier
    pub fn error(&self) -> Option<&OpenError>;
    pub fn close(&mut self);
}
```

- Fil `ma-open` : `Registry::probe`, puis `create_store`, dont l'`Arc<Store>` est rangé dans l'état partagé de la tâche **avant** `open_probed`, puis `wait_first_frame`. `Ready` quand une image est publiée ou l'indexation finie. `abandon` (et `switch`) lève le drapeau et appelle `Store::discard` sur la base rangée, s'il y en a une : la base disparaît sans attendre le fil. Le fil consulte le drapeau après chaque étape bloquante ; abandon constaté ⇒ `close()` du fichier s'il existe, fin du fil, rien de publié. `abandon` et `switch` ne joignent jamais le fil : un fil bloqué dans `open(2)` peut rester bloqué en arrière-plan, l'appelant ne l'attend pas.

- [ ] **Step 1 : Tests qui échouent** :
  - `#[covers("PERF.JOB.01")] blocked_open_can_be_abandoned` : `Resolver` de test bloqué sur un canal pendant 10 s ⇒ `status() == Opening` à 50 ms ; `abandon()` rend la main en moins de 50 ms ; aucune base dans le dossier ; le `Resolver` débloqué, aucune base n'apparaît dans les 200 ms ;
  - `#[covers("SET.WORK.01")] switching_file_deletes_previous_base` : `switch(ts_ref)`, `Ready`, base P présente ; `switch(h264_720p_closed)` ⇒ P absente dès le retour de `switch`, nouvelle base présente une fois `Ready` ;
  - `#[covers("SET.WORK.01")] abandoning_while_blocked_deletes_the_base` : `Resolver` qui répond, lecteur de test qui crée la base puis bloque dans `open` ⇒ `switch` vers un autre fichier : la base de la tâche bloquée est supprimée en moins de 100 ms ;
  - `switch_while_writer_is_backlogged_does_not_block` (Review Focus 3) : `commit_delay` 1 s, `ts_tracks` `Ready` ⇒ `switch` rend la main en moins de 100 ms, ancienne base absente ;
  - `close_leaves_the_workspace_empty` : `close()` puis `drop` de l'espace ⇒ dossier vide ;
  - `#[covers("STRUCT.OPEN.04")] application_usable_after_failed_open` : `switch(texte)` ⇒ `Failed`, `error().message_id() == "open-unrecognized"`, aucune base ; `switch(ts_ref)` ⇒ `Ready` ;
  - `unwritable_workspace_fails_open_cleanly` (Review Focus 1) : dossier passé en 0555 après `Workspace::open` ⇒ `Failed`, `open-workspace`, sans panique (en root : message de non-vérification).
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-open` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter.**
- [ ] **Step 4 : PASS** — même commande, puis `cargo xtask ci`.
- [ ] **Step 5 : Commit** : `feat(ma-open): ouverture asynchrone abandonnable, changement de fichier qui supprime la base précédente`.

---

### Task 13 : Mesures, statuts et feuille de route

**Files:**
- Create: `docs/08-mesures-m2b.md`
- Modify: `requirements/mvp/structure.yaml` (STRUCT.OPEN.03), `requirements/mvp/rapport.yaml` (RPT.MUTE.01) : `status: implemented` (D1 c) ; `docs/05-feuille-de-route-mvp.md` (état M2b) ; `docs/07-mesures-m2a.md` §6.5 (renvoi vers 08 pour chaque dette traitée)

**Interfaces:**
- Consumes : `engine_bench --progressive` (M2a), `index_bench` (Tâche 7), `report_bench` (Tâche 5), worktree de M2a : `git worktree add ../ma-m2a 177fedd` (D4), `uhd_big`, `mpts_long`.

- [ ] **Step 1 : Navigation face à 07 §2** (D4) : `engine_bench --progressive --view fit:1920x1080 --dwell-ms 0` sur `uhd_big`, 3 exécutions `auto` et 3 `sw`, pour M2b et pour M2a (worktree), en séries alternées, avec la charge relevée au lancement et le critère d'écartement de 07 §2.1. Publier : 1re image, indexation, saut et pas p50/p95/max, RSS max, et le rapport M2b / M2a du saut p95 et du pas p95. Verdict « non dégradée » si les deux rapports sont ≤ 1,10.
- [ ] **Step 2 : 1re image sous charge d'écriture** (PERF.OPEN.01) : `index_bench` et `engine_bench --progressive` sur `uhd_big` et `mpts_long` (3 exécutions chacun) ⇒ `first_publish_ms`, 1re image, `rows_per_s`, `max_queue`, `busy_ms` de l'écrivain, indexation ; `engine_bench` de M2a sur `mpts_long` pour comparaison. La 1re image doit rester sous 2 s et à au plus 1,10 fois celle de M2a ; sinon, résultat publié comme régression (D4).
- [ ] **Step 3 : Mémoire bornée** : `mpts_long` ⇒ `vm_hwm_kb` de M2b (`index_bench`) face à la RSS max de M2a (`engine_bench`, même fichier) ; `frame_index_heap_bytes` par image ; taille de la base ; projection sur 24 h d'un SPTS et d'un MPTS de 6 programmes, comparée au tableau de 07 §6.5 (320 Mo et 1,9 Go).
- [ ] **Step 4 : RPT.SCALE.01 côté moteur** : `report_bench --messages 5000000`, 3 exécutions ⇒ insertion, 1re page, dernière page, page du milieu, comptes, groupes, recherche, `VmHWM` ajouté, taille de la base ; comparaison aux seuils (1 s, 200 Mo), sans jugement e2e (défilement côté interface en M6/M7).
- [ ] **Step 5 : Rédiger `08-mesures-m2b.md`** sur le modèle de 07 :
  - verdict ;
  - §1 à §4 : les mesures des étapes 1 à 4, avec les commandes ;
  - alignement : exactitude sur le corpus (tests des Tâches 8 et 9) et nombre d'unités par seconde sur `mpts_long` ;
  - limites : programme à plusieurs vidéos (`NotReferenceVideo`), PID partagé entre programmes (aligné sur le 1er), recherche par préfixe (D2), ES bruts en ordre de décodage, fichier qui grossit (D5), un segment gardé en mémoire par discontinuité ;
  - mesures restant à faire : e2e (M6/M7), NFS de M2b (facultatif, `tools/nfs-bench/run.sh`), corpus privé.
- [ ] **Step 6 : Statuts et feuille de route** : D1 c appliquée ; dans 05, État : `| **M2b** | Implémenté (branche mvp/m2b-espace-de-travail) ; mesures dans 08-mesures-m2b.md. |`, et les reports de M2a traités sont barrés de la liste avec un renvoi vers 08.
- [ ] **Step 7 : Vérifier la garde** — Run: `cargo xtask ci` ; Expected : vert ; STRUCT.OPEN.03 et RPT.MUTE.01 ✓ dans `target/trace/matrix.md` ; DATA.ALIGN.01 et SET.WORK.01 couvertes au niveau `unit`.
- [ ] **Step 8 : Commit** : `docs: mesures de M2b (navigation face à M2a, 1re image sous écriture, mémoire bornée, 5 millions de messages), statuts, feuille de route`.
