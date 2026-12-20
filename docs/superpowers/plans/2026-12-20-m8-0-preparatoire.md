# M8-0 — Étape préparatoire : plan de mise en œuvre

> **Pour les agents d'exécution :** SOUS-COMPÉTENCE REQUISE : superpowers:subagent-driven-development (recommandé) ou superpowers:executing-plans, tâche par tâche. Les étapes se cochent (`- [ ]`).

**Objectif :** aligner les autres pistes sur **n'importe quelle** vidéo d'un programme, sans vidéo de référence. Cela remplace le compromis de M7 et corrige la réserve de la Tâche 9b. Les points de reprise H.264 sur images P et B deviennent des points d'accès.

**Architecture :** approche A de la spec.
- Chaque piste a ses propres segments, bornés en temps et en position dans le fichier, sans franchir une époque PCR du programme.
- Chaque unité est stockée une fois, dans le repère de sa piste.
- Une table de correspondance calculée en mémoire relie les segments de chaque vidéo à ceux de chaque piste.
- L'alignement traduit la fenêtre de l'image dans le repère de la piste, puis applique les requêtes actuelles.
- L'horizon est tenu par piste.

Les points de reprise passent par `ma-es` (`take`), puis par l'index TS ou ES. Le départ du décodage (`start_for`) reste inchangé, sauf pour la liaison rompue.

**Pile :** Rust 2024 (workspace existant), SQLite (`ma-store`), React + TS (app/), Vitest, Playwright (pont).

**Spec :** `docs/superpowers/specs/2026-12-20-m8-0-preparatoire-design.md`, approuvée le 2026-12-20. Le plan s'y réfère par paragraphe (§).

**Point de départ :** branche `feat/m8-0`, tirée de `feat/m8-preparation` (rebasée sur `main` après la fusion de M7, c413651). Les numéros de ligne cités ne sont que des repères : on cherche par nom.

## Contraintes globales

- **Rust :** pas de `unsafe` hors de `ma-ffmpeg` ; GPL-3.0-or-later ; aucune nouvelle dépendance.
- **Tests et mesures en local.** Aucun test ne dépend d'Internet. **Toute commande a un délai** (`timeout`), et `ulimit -u 10000` précède les séries nextest larges.
- **Contrat de l'API :** il ne fait que grandir (`contract_only_grows`) ; aucun type ni variante retiré. Régénération : `MA_BLESS=1 cargo nextest run -p ma-engine contract`. Enregistrements du faux moteur : `cargo xtask mock record` si une réponse change.
- **Messages :** textes dans `locales/{fr,en}/*.ftl`, FR et EN, espaces insécables en français.
- **Exigences :** les critères modifiés gardent leur identifiant, avec un commentaire daté `# 2026-12-xx (M8-0, Tâche N) : …`. Chaque test d'une exigence porte `#[covers("ID")]`, ou `covers("ID", …)` en TS.
- **Base temporaire :** propre à une session, sans migration à prévoir. La taille par unité ne croît pas (spec §6.4).
- **Indexation :** durée sur `mpts_long` et `uhd_big` au plus 10 % au-dessus de celle de `main`, médiane de 3 exécutions (`index_bench`, Tâches 0 et 10).
- **Machine partagée :** pas de série sur l'écran réel sans accord du porteur. Les mesures de ce plan se font hors interface (`index_bench`).
- **Journal d'exécution :** `.superpowers/sdd/2026-12-20-m8-0/progress.md`.

## Points d'attention pour la revue

Cinq cas que la spec implique sans les nommer. Chacun a son test dans la tâche indiquée :

1. **Capture qui commence au milieu d'un flux à rafraîchissement progressif**, sans aucune image I. La première image décodable est la fin de la fenêtre du premier point de reprise, et tout ce qui précède est dit « non décodable » (Tâche 3, `capture_without_i_is_decodable_after_first_recovery`).
2. **Piste qui n'apparaît qu'au milieu du fichier** (audio ajouté par une mise à jour de PMT). Les images d'avant sont alignées sans unité de cette piste, et finissent `Complete` une fois l'index complet, jamais `Partial` pour toujours (Tâche 8, `track_appearing_mid_file_is_complete_before`).
3. **Bouclage du PTS sur 33 bits dans une piste, à une autre position que dans la vidéo.** La traduction de repère reste juste des deux côtés du bouclage (Tâche 8, `mapping_survives_wrap_at_different_offsets`).
4. **Vidéo ajoutée au programme en cours de fichier** (PMT mise à jour). Elle est alignée dès sa première image, sans bascule des unités déjà écrites (Tâche 8, `video_added_by_pmt_update_is_aligned`).
5. **Indexation arrêtée au milieu** (annulation, fichier tronqué). Le dernier segment de piste reste ouvert, l'horizon reste figé, et tout ce qui le dépasse reste `Partial` (Tâche 7, `stopped_index_freezes_track_horizons`).

---

### Tâche 0 : branche, base de référence, mesures de `main`

**Fichiers :** `.superpowers/sdd/2026-12-20-m8-0/progress.md` (créé, hors git).

- [ ] **Étape 1 :** `git switch -c feat/m8-0 feat/m8-preparation`, puis vérifier que `main` est bien un ancêtre (`git merge-base --is-ancestor main HEAD`).
- [ ] **Étape 2 :** `timeout 3600 cargo xtask ci`. Attendu : vert. C'est la base de référence.
- [ ] **Étape 3 :** mesurer `main` avec 3 exécutions par fichier :
  ```
  timeout 1800 cargo run --release -p ma-ts --example index_bench -- --file corpus/out/<f>.ts --align-steps 200 --json <scratch>/main-<f>-<i>.json
  ```
  pour `<f>` ∈ {`mpts_long`, `uhd_big`}. Relever dans le journal les médianes de `index_ms`, `db_bytes`, `units` et `align.{far,near}.p95_us`. Ces valeurs servent de référence à la Tâche 10.

### Tâche 1 : points de reprise H.264 sur images P et B (`ma-es`)

**Fichiers :**
- Modifier : `crates/ma-es/src/h264.rs` (`take`, doc l.13), `crates/ma-es/src/lib.rs` (`RapClass::Recovery`), `crates/ma-es/src/detect.rs` (`rap_kind`)
- Modifier : `crates/ma-core/src/media.rs` (`RapKind::Recovery`)
- Test : `crates/ma-es/tests/synthetic.rs`

**Interfaces :**
- Produit :
  ```rust
  RapClass::Recovery { frame_cnt: u32, broken_link: bool }
  RapKind::Recovery { pres_span: u32, broken_link: bool }
  ```
  Tous les `match` du workspace sont adaptés, et `broken_link` y est propagé tel quel. `RapName::Recovery` de l'API ne change pas (spec §7.6).

- [ ] **Étape 1 : tests en échec** (`synthetic.rs`) :
  - `h264_recovery_point_on_i_only` est renommé `h264_recovery_point_on_any_coded_picture`. Le cas P donne `RapClass::Recovery { frame_cnt, broken_link: false }`, et un cas B est ajouté qui donne aussi `Recovery`.
  - `h264_recovery_point_without_slice_is_not_a_rap` : un SEI sans tranche dans l'AU donne `RapClass::None`.
  - `h264_recovery_point_keeps_broken_link` : un SEI avec `broken_link_flag` à 1 sur une P donne `Recovery { broken_link: true, .. }`.
  - `h264_idr_with_recovery_sei_stays_idr` : une IDR qui porte le SEI reste `Idr`.
- [ ] **Étape 2 :** `timeout 900 cargo nextest run -p ma-es synthetic`. Attendu : ÉCHEC.
- [ ] **Étape 3 : implémenter.**
  - Dans `take`, retirer la condition `meta.picture == PictureType::I`.
  - Garder le `broken_link_flag` du premier SEI de l'AU, comme `recovery_frame_cnt` (`add`). `ma-h264` le lit déjà (`sei.rs`).
  - Adapter `rap_kind` et tous les `match` sur `RapKind::Recovery` (`cargo build --workspace` les liste).
- [ ] **Étape 4 :** `timeout 1800 cargo nextest run -p ma-es -p ma-core`, puis `cargo build --workspace --all-targets`. Attendu : vert.
- [ ] **Étape 5 : commit** `feat(ma-es): point de reprise H.264 sur toute image codée`.

### Tâche 2 : liaison rompue, fenêtre plafonnée, coût de `Raps::new`

**Fichiers :**
- Modifier :
  - `crates/ma-ts/src/index.rs` : `RapTag`, nouvelle valeur `RecoveryBroken` ; `MAX_RECOVERY_FRAMES` et sa résolution ;
  - `crates/ma-open/src/es_file.rs` : même résolution en ES ;
  - `crates/ma-decode/src/plan.rs` : `start_for`, `decodable` ;
  - `crates/ma-engine/src/frames.rs` : `Raps::new`, `Raps::decodable`.
- Test :
  - `crates/ma-decode/src/plan.rs`, tests du module ;
  - `crates/ma-engine/src/frames.rs`, tests du module ;
  - `crates/ma-ts/src/index.rs`, tests du module.

**Interfaces :**
- Consomme : `RapKind::Recovery { pres_span, broken_link }` (Tâche 1).
- Produit :
  - Pour une fenêtre non résolue (plafond de 256 atteint, ou fin du flux), `pres_span` vaut **`u32::MAX`** : le point de reprise n'est jamais un départ suffisant, et `start_for` recule (spec §7.4).
  - `start_for` rend `Err(NotDecodable::BrokenLink)` pour une cible `pres_idx < rap.pres_idx + pres_span` dont le point d'accès **le plus proche** est une reprise à `broken_link`.

- [ ] **Étape 1 : tests en échec.**
  - `plan.rs` (`FakeSource`) :
    - `p_recovery_target_after_span_starts_at_recovery` : points d'accès I en 0, reprise P en 25 avec `pres_span` 24 ; la cible 60 part de 25.
    - `p_recovery_target_in_span_starts_from_previous` : même source ; la cible 30 part de 0.
    - `broken_link_recovery_refuses_its_span` : reprise en 25 avec `broken_link` ; la cible 30 donne `Err(BrokenLink)`, la cible 60 part de 25.
    - `unresolved_recovery_is_never_a_start` : reprise en 25 avec `pres_span = u32::MAX` ; la cible 60 part de 0.
  - `index.rs` : `recovery_beyond_cap_is_unresolved`. Une reprise dont `recovery_frame_cnt` vaut 300 a `pres_span == u32::MAX` à l'index.
  - `frames.rs` :
    - `raps_walk_stops_after_resolved_recovery` : sur une source de 2^18 entrées faite de reprises toutes les 25 images, `Raps::new` au milieu lit moins de 100 entrées (compteur de la `FakeSource`).
    - `raps_decodable_matches_start_for_on_p_recovery` : même réponse que `start_for(..).is_ok()` sur les 100 entrées d'une source à rafraîchissement progressif, liaison rompue comprise.
- [ ] **Étape 2 :** `timeout 1800 cargo nextest run -p ma-decode -p ma-engine -p ma-ts plan:: frames:: recovery`. Attendu : ÉCHEC.
- [ ] **Étape 3 : implémenter.**
  - Index TS et ES :
    - `RapTag::RecoveryBroken` est stocké sur le même octet ;
    - un plafond atteint, ou une fin de flux sans résolution, donne `u32::MAX` (sans message nouveau ; `es-recovery-unresolved` reste tel quel en ES).
  - `start_for` et `Raps::decodable` : la branche `broken_link` reprend celle de `Bla`.
  - `Raps::new` : arrêter la marche arrière dès que le plus ancien point d'accès relevé est soit autre chose qu'une reprise, soit une reprise résolue dont la fenêtre se termine avant le point d'accès suivant déjà relevé.
- [ ] **Étape 4 :** `ulimit -u 10000; timeout 1800 cargo nextest run -p ma-decode -p ma-engine -p ma-ts -p ma-open`. Attendu : vert.
- [ ] **Étape 5 : commit** `feat(navigation): liaison rompue, fenêtre de reprise plafonnée, marche arrière bornée`.

### Tâche 3 : rafraîchissement progressif de bout en bout, docs, exigences

**Fichiers :**
- Modifier :
  - `requirements/mvp/navigation.yaml` (NAV.MODE.01, NAV.ORACLE.03) ;
  - `docs/04-resultats-spike.md` (§5, choix des RAP) ;
  - `crates/ma-engine/src/api/frames.rs` (doc de `NavMode::Rap`) ;
  - `app/tests/bridge/navigation.spec.ts` (retirer `test.fail`, l.~207).
- Test :
  - `crates/ma-ts/tests/corpus_index.rs` ;
  - `crates/ma-ts/tests/source.rs` ;
  - `crates/ma-open/tests/es_file.rs` ;
  - `crates/ma-engine/tests/navigation_recovery.rs` (créé).

**Interfaces :** Tâches 1 et 2.

- [ ] **Étape 1 : tests en échec.**
  - `corpus_index.rs` : `intra_refresh_recovery_spans`. Sur `h264_360p_intra_refresh`, les entrées 25, 50 et 75 sont `Recovery { pres_span: 24, broken_link: false }` et l'entrée 0 est `Idr`.
  - `navigation_recovery.rs` (moteur, vrai décodeur) :
    - `intra_refresh_rap_mode_lists_four_frames` : le mode RAP donne les images 0, 25, 50 et 75.
    - `intra_refresh_seek_matches_full_decode` : les pixels de l'image 60 obtenue par « Aller à » sont identiques à ceux de l'image 60 d'un décodage depuis 0.
    - `intra_refresh_seek_starts_at_recovery` : le décodage pour 60 démarre en 25, et pour 30 en 0 (crochet de test du navigateur, ou `start_for` sur l'index réel).
    - `capture_without_i_is_decodable_after_first_recovery` : on coupe `h264_360p_intra_refresh` au paquet de l'image 25, en mémoire ou dans un fichier de l'espace de travail du test. Le premier point d'accès est la reprise, les images de sa fenêtre sont `LeadingOfFirstRap` (non décodables), et l'image 49 se décode.
  - **Ne pas** ajouter ce fichier à `picture_types_and_indices_match_ffprobe` (`source.rs`, spec §7.7). Ajouter un commentaire qui le dit, à côté de la liste des fichiers.
- [ ] **Étape 2 :** `timeout 1800 cargo nextest run -p ma-ts -p ma-engine intra_refresh capture_without_i`. Attendu : ÉCHEC si un manque subsiste ; sinon noter dans le journal que les Tâches 1 et 2 suffisaient.
- [ ] **Étape 3 : implémenter ce qui manque, puis documenter.**
  - Retirer `test.fail` de `navigation.spec.ts`.
  - `docs/04` §5 : « toute image portant un SEI recovery point ; les images de sa fenêtre se décodent depuis le point d'accès précédent ; liaison rompue : fenêtre non décodable ».
  - Doc de `NavMode::Rap` (`api/frames.rs`) et de `RapClass::Recovery` (`ma-es`).
  - NAV.MODE.01 : le défaut ouvert est fermé (commentaire daté).
  - NAV.ORACLE.03 : la description devient « … dont les points d'accès sont des images portant un SEI recovery point (I, P ou B) … », et le critère ajoute `h264_360p_intra_refresh` (commentaire daté).
- [ ] **Étape 4 :**
  - `ulimit -u 10000; timeout 1800 cargo nextest run --workspace`. Attendu : vert.
  - `timeout 1800 npx playwright test --project=bridge tests/bridge/navigation.spec.ts`, avec le pont construit par `cargo xtask ui`. Attendu : vert, sans `test.fail`.
  - `cargo xtask trace`. Attendu : NAV.MODE.01 et NAV.ORACLE.03 couvertes.
- [ ] **Étape 5 : commit** `feat(navigation): rafraîchissement progressif navigable en mode RAP`.

### Tâche 4 : fichier de corpus `ts_two_videos` et test du défaut 9b

**Fichiers :**
- Modifier : `xtask/src/corpus.rs` (recette et `verify_two_videos`), `corpus/manifest.toml`
- Test : `crates/ma-ts/tests/corpus_align.rs` (tests ajoutés, `#[ignore = "M8-0 Tâche 8"]` tant que l'alignement n'est pas refait)

**Interfaces :** Produit l'entrée de corpus `ts_two_videos` (spec §8), un programme qui contient :
- la vidéo H.264 0x100, à 25 i/s, avec un premier PTS P0 ;
- la vidéo H.264 0x110, à 50 i/s, avec un premier PTS P0 + 1,5 s ;
- l'audio MPEG-1 Layer II 0x101 ;
- une rupture de PTS **propre à 0x110** au milieu du fichier : son PTS recule de 10 s, sans `discontinuity_indicator`, et ni 0x100 ni l'audio ne rompent.

Durée : 20 s. Les valeurs attendues (PTS de chaque image, nombre d'images, position de la rupture) sont relevées avec ffprobe et écrites dans le manifeste.

- [ ] **Étape 1 :** écrire la recette.
  - Vidéos et audio : sources de mire (`make_bars`, comme les autres entrées), multiplexage `-streamid`, décalage de 0x110 par `-itsoffset`.
  - Rupture : réécriture des PTS et DTS de 0x110 après 10 s, faite par la recette en Rust, sur les PES, comme les entrées retouchées existantes (`corpus.rs`).
  - Le choix exact des outils revient au constructeur (spec §12).
- [ ] **Étape 2 :** écrire `verify_two_videos`. Elle vérifie avec ffprobe :
  - deux vidéos dans un même programme ;
  - les cadences 25 et 50 ;
  - le décalage de 1,5 s au départ ;
  - un recul de PTS sur 0x110 seulement.

  `timeout 1800 cargo xtask corpus gen --only ts_two_videos`. Attendu : vert, entrée vérifiée.
- [ ] **Étape 3 : écrire les tests** (ignorés jusqu'à la Tâche 8) dans `corpus_align.rs`, sous `#[covers("DATA.ALIGN.01")]` :
  - `two_videos_each_aligned_in_its_own_frame` : pour chaque image publiée des deux vidéos, les trames audio rendues ont le PTS donné par ffprobe et couvrent toute la durée de l'image. Le statut est `Complete`, sauf dans les 2 s autour de la rupture de 0x110, où il est `Complete` ou `NearDiscontinuity`.
  - `two_videos_unit_time_is_in_the_chosen_video_frame` : pour 0x110 après sa rupture, `u.time` de chaque trame est dans `[T − durée de trame, T + D)` de l'image de 0x110.
  - `copied_portion_without_reference_lends_nothing` (défaut 9b) : on met bout à bout en mémoire `ts_tracks`, puis `ts_tracks` privé des paquets du PID 0x100. Aucune image de 0x100 n'est rendue avec une unité dont l'offset dépasse la longueur de la première copie, et aucune image de 0x100 n'est `Complete` si une unité de la seconde copie a son instant dans sa fenêtre.
- [ ] **Étape 4 :** vérifier que les trois tests **échouent** sans `#[ignore]` (`timeout 900 cargo nextest run -p ma-ts corpus_align --run-ignored only`). Consigner l'échec dans le journal, puis remettre l'`#[ignore]`.
- [ ] **Étape 5 : commit** `test(alignement): corpus à deux vidéos, défaut 9b fixé par un test`.

### Tâche 5 : bornes en position des segments vidéo, époques PCR

**Fichiers :**
- Modifier : `crates/ma-ts/src/index.rs` (`Segment`, `segments_of`, `extend_segments`), `crates/ma-ts/src/tracks.rs` (`PcrClock`)
- Créer : `crates/ma-ts/src/epochs.rs`
- Test : tests du module `epochs.rs`, `crates/ma-ts/tests/corpus_index.rs`

**Interfaces :**
- Produit :
  ```rust
  // index.rs : champ ajouté
  pub struct Segment { …, /// Offset du dernier paquet des images publiées du segment.
                       pub last_offset: u64 }
  // epochs.rs
  pub struct Epoch { pub program: u16, pub n: u32, pub first_offset: u64,
                     /// `None` : époque ouverte (la dernière, pendant l'indexation).
                     pub end_offset: Option<u64> }
  pub struct Epochs { … }
  impl Epochs {
      pub fn see_pcr(&mut self, program: u16, offset: u64, pcr: i64, discontinuity: bool);
      pub fn at(&self, program: u16, offset: u64) -> Option<&Epoch>;
      pub fn of_program(&self, program: u16) -> &[Epoch];
  }
  impl TsIndex { pub fn epochs(&self, program: u16) -> Vec<Epoch>; }
  ```
- Règle (spec §6.1) : une nouvelle époque commence au PCR qui porte `discontinuity_indicator`, ou au PCR qui recule, ou qui avance de plus de **100 ms** (tolérance de 2.3 de TR 101 290) au-delà de l'avance attendue au débit médian. `end_offset` d'une époque = `first_offset` de la suivante.

- [ ] **Étape 1 : tests en échec.**
  - `epochs.rs` :
    - `pcr_discontinuity_opens_epoch` ;
    - `pcr_backstep_opens_epoch` ;
    - `pcr_small_jitter_keeps_epoch` (+40 ms) ;
    - `pcr_jump_forward_opens_epoch` (+2 s) ;
    - `last_epoch_stays_open`.
  - `corpus_index.rs` :
    - `segments_have_byte_bounds` : sur `ts_tracks`, tout segment vérifie `start_offset ≤ last_offset`. Sur le fichier d'épissure du corpus (celui de `splice_never_aligns_a_unit_to_the_wrong_segment`), `last_offset` du segment 0 précède `start_offset` du segment 1, à l'écart de multiplexage près.
    - `concatenated_copies_make_two_epochs` : deux copies de `ts_tracks` mises bout à bout donnent 2 époques, et la seconde commence au premier PCR de la seconde copie.
- [ ] **Étape 2 :** `timeout 900 cargo nextest run -p ma-ts epochs segments_have_byte_bounds concatenated_copies`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter.
  - `last_offset` est tenu à la publication, comme `lo` et `hi`.
  - Les époques sont tenues dans le parcours des paquets, au même endroit que `Units::see_pcr`, en O(1) par PCR.
- [ ] **Étape 4 :** `ulimit -u 10000; timeout 1800 cargo nextest run -p ma-ts`. Attendu : vert.
- [ ] **Étape 5 : commit** `feat(ma-ts): segments vidéo bornés en position, époques PCR des programmes`.

### Tâche 6 : segments de piste et unités dans le repère de leur piste

**Fichiers :**
- Modifier :
  - `crates/ma-ts/src/tracks.rs` : extraction, segments de piste, retrait de `ProgramUnits.pending`, `RefView`, `resolve`, `follow` ;
  - `crates/ma-ts/src/index.rs` : `seg_hint` à l'extraction, l.~2988 ; `publish_units` et `drain_units` ;
  - `crates/ma-core/src/track.rs` : doc de `Unit` ;
  - `crates/ma-store/src/schema.rs`, `crates/ma-store/src/units.rs`, `crates/ma-store/src/writer.rs`, `crates/ma-store/src/store.rs`.
- Test :
  - tests du module `tracks.rs` (l.~1585-1860, réécrits) ;
  - `crates/ma-ts/tests/corpus_tracks.rs` ;
  - `crates/ma-store/src/units.rs` : test de plans `unit_queries_use_their_indexes`.

**Interfaces :**
- Consomme : `Epochs` (Tâche 5).
- Produit :
  ```rust
  // ma-core/src/track.rs
  pub struct TrackSegment {
      pub pid: u16, pub seg: u32,
      pub anchor_raw33: u64, pub anchor: i64,   // repère de la piste : anchor + wrap_diff(pts33, anchor_raw33)
      pub lo: i64, pub hi: i64,                 // instants min et max des unités du segment
      pub first_offset: u64,
      pub end_offset: Option<u64>,              // min(1er paquet du segment suivant, fin d'époque) ; None : ouvert
  }
  // Unit : mêmes champs ; sens nouveaux (doc)
  //   time : instant dans le repère de SA piste ; seg : segment de SA piste ;
  //   seg_hint : segment de piste qui contient le paquet de début (= seg quand seg est Some).
  // ma-store
  impl Store { pub fn track_segments(&self, pid: u16) -> Result<Vec<TrackSegment>, StoreError>; }
  ```
- Schéma (spec §6.4) :
  - table `track_segments(pid, seg, anchor_raw33, anchor, lo, hi, first_offset, end_offset, PRIMARY KEY(pid, seg)) WITHOUT ROWID` ;
  - `units` garde ses colonnes. L'index partiel `units_unaligned` est retiré : plus aucune requête ne lit `seg_hint` par plage.
- Règle d'ouverture d'un segment de piste (spec §6.1) :
  - piste en PES horodatés : PCR `discontinuity_indicator` du programme, ou PTS de l'unité qui recule de plus de `SEGMENT_BACKSTEP` (1 s) sous `hi`, ou nouvelle époque. Le segment s'ouvre **à l'unité même** ;
  - piste de sections : nouvelle époque seulement ;
  - une section prend le segment de son **premier** paquet (`SectionStart`).

- [ ] **Étape 1 : tests en échec.**
  - `tracks.rs` :
    - `track_backstep_opens_segment_at_the_unit` ;
    - `track_segment_never_crosses_epoch` ;
    - `section_takes_segment_of_first_packet` : une section à cheval sur une nouvelle époque prend l'époque de son premier paquet ;
    - `unit_time_is_in_track_frame` : `time = anchor + wrap_diff(pts33, anchor_raw33)` pour toute unité horodatée ;
    - `units_need_no_video_to_be_timed` : un programme sans vidéo a des unités horodatées.
  - `corpus_tracks.rs` :
    - `track_segments_of_ts_tracks` : chaque piste de `ts_tracks` a 1 segment ;
    - `track_segments_of_concatenated_copies` : sur deux copies bout à bout, chaque piste a 2 segments, et `end_offset` du premier = premier paquet de la seconde copie.
  - Test de plans : les nouvelles requêtes de la Tâche 7 sont ajoutées à `unit_queries_use_their_indexes` dès cette tâche (requêtes sur `(pid, seg, time)`).
- [ ] **Étape 2 :** `timeout 900 cargo nextest run -p ma-ts -p ma-store tracks track_segments units_need`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter.
  - Chaque unité horodatée reçoit `time` et `seg` à l'extraction, sans file d'attente : sa piste connaît son segment courant. Les unités sans `pts33` gardent `time = None` (non placées), avec `seg_hint` = segment courant de la piste.
  - Les segments de piste sont écrits par l'écrivain, avec les unités, dans la même transaction.
  - Supprimer `RefView`, `resolve`, `Outcome`, `ProgramUnits.pending`, `follow` et `overflow`/`overflowing` s'ils ne servent plus qu'à la file. `MAX_UNIT_TICKS` reste.
  - Réécrire la doc de module de `tracks.rs` (l.38-76) selon la nouvelle règle (spec §10).
- [ ] **Étape 4 :** `ulimit -u 10000; timeout 1800 cargo nextest run -p ma-ts -p ma-store`.
  - Attendu : vert, sauf les tests d'alignement de `corpus_align.rs` qui comparent `time` au repère de la référence.
  - Ces tests sont marqués `#[ignore = "M8-0 Tâche 8"]` et **listés dans le journal**. La Tâche 8 les rétablit tous.
- [ ] **Étape 5 : commit** `feat(ma-ts, ma-store): segments de piste, unités dans le repère de leur piste`.

### Tâche 7 : horizon par piste

**Fichiers :**
- Modifier : `crates/ma-ts/src/tracks.rs` (calcul de l'horizon, `floor_of` / `read_floor` actuels), `crates/ma-store/src/writer.rs`, `crates/ma-store/src/store.rs`
- Test : tests des modules `tracks.rs` et `store.rs`, `crates/ma-ts/tests/corpus_align.rs` (cas arrêtés)

**Interfaces :**
- Produit :
  ```rust
  pub struct TrackHorizon { pub seg: u32, pub time: i64 }      // ma-core/src/track.rs
  impl Store { pub fn unit_horizon(&self, pid: u16) -> Option<TrackHorizon>; }  // remplace la version par programme
  ```
- Règle (spec §6.3) : l'horizon d'une piste est le couple (segment, instant) jusqu'où ses unités sont définitives. Il garde les composantes actuelles : audio en retard, dernier PCR du programme, PES ouvert, section en cours. Une piste sans unité depuis le début de son époque a pour horizon le dernier PCR traduit dans son segment courant. Il ne recule jamais. Il n'est publié qu'une fois le lot validé en base, comme aujourd'hui.

- [ ] **Étape 1 : tests en échec.**
  - `tracks.rs` :
    - `late_audio_holds_its_horizon` : un audio multiplexé 3 s après la vidéo garde son horizon 3 s en retard.
    - `silent_track_horizon_follows_pcr` : une piste sans unité depuis 5 s a un horizon au dernier PCR.
  - `store.rs` : `horizon_published_after_commit_only`.
  - `corpus_align.rs` : `stopped_index_freezes_track_horizons`. On annule l'indexation de `ts_tracks` à mi-fichier : les horizons ne bougent plus, et les dernières images publiées sont `Partial`.
- [ ] **Étape 2 :** `timeout 900 cargo nextest run -p ma-ts -p ma-store horizon`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter. `unit_horizon(program)` disparaît de `Store` (API interne), et ses appelants passent à la version par piste à la Tâche 8.
- [ ] **Étape 4 :** `ulimit -u 10000; timeout 1800 cargo nextest run -p ma-ts -p ma-store`. Attendu : vert, avec les mêmes `#[ignore]` qu'en Tâche 6.
- [ ] **Étape 5 : commit** `feat(ma-ts, ma-store): horizon des unités par piste`.

### Tâche 8 : table de correspondance et nouvel alignement

**Fichiers :**
- Créer : `crates/ma-ts/src/segmap.rs`
- Modifier : `crates/ma-ts/src/align.rs` (règle de module, `aligned`, `aligned_in` ; le chemin du compromis est retiré), `crates/ma-ts/src/index.rs` (`pres_idx_of_pts` retiré s'il ne sert plus), `crates/ma-store/src/units.rs` (requêtes par `(pid, seg, time)`)
- Test : `crates/ma-ts/tests/corpus_align.rs`, tests du module `segmap.rs`, tests du module `align.rs`

**Interfaces :**
- Consomme : `Segment.last_offset`, `Epochs` (Tâche 5) ; `TrackSegment`, `Store::track_segments` (Tâche 6) ; `TrackHorizon` (Tâche 7) ; `ArrivalClock` (débit médian).
- Produit :
  ```rust
  // segmap.rs
  pub struct Candidate { pub track_seg: TrackSegment, /// t_piste = t_vidéo + delta
                         pub delta: i64 }
  pub fn candidates(video: &Segment, frame_offset: u64, track: &[TrackSegment],
                    skew_bytes: u64) -> Vec<Candidate>;
  pub fn skew_bytes(median_rate_bps: u64) -> u64;   // 2 s au débit TS médian
  ```
- Calcul de `delta` (même horloge de 33 bits pour toutes les pistes du programme) :
  ```
  delta = (k.anchor − v.anchor) + wrap_diff(v.anchor_raw33, k.anchor_raw33)
  ```
  On le vérifie sur une unité : `t_piste(u) − t_vidéo(u) = delta`.
- Règle de requête (spec §6.2 et §6.3), pour l'image (T, D, s, o) de V et chaque piste P du programme :
  1. Candidats : segments k de P dont `[first_offset − skew, end_offset + skew]` contient o (un `end_offset` à `None` vaut la position indexée courante, puis la fin du fichier), et dont `[T + delta, T + D + delta)` tombe dans `[lo − 2 s, hi + 2 s]`.
  2. Aucun candidat : la piste n'a rien. Le statut est `Partial` si l'horizon de P ne couvre pas o, `Complete` sinon.
  3. Un candidat : requêtes actuelles (`Overlap`, `LastAtOrBefore`, `StartsIn`) sur `(pid, seg = k, time)` avec la fenêtre traduite.
  4. Plusieurs candidats : les unités des candidats qui tombent dans la fenêtre sont comptées dans `NearDiscontinuity { unaligned }`, et seules celles du candidat dont la position contient o **sans** écart sont rendues.
  5. Statut : `Partial` si l'horizon de P ne couvre pas la fenêtre traduite plus `MAX_UNIT_TICKS`, ou si `untimed_between` en trouve ; puis `NearDiscontinuity` ; puis `Complete`. Avant le deuxième PCR (débit médian inconnu) : `Partial`.
  6. Les unités rendues ont `time − delta` (repère de V) et `seg = s` ; `seg_hint` reste le segment k de la piste (spec §6.3, « Repère des valeurs rendues »).
- Le chemin du compromis est **retiré** : jumelles, `mux_skew_bytes` de la référence, `NoReferenceFrame`, `NotReferenceVideo` pour une vidéo de programme. `AlignError::NoReferenceFrame` et `NotReferenceVideo` restent dans `ma_ts` et `ma_open`, mais ne sont plus rendus par `aligned` ; leur doc le dit.

- [ ] **Étape 1 : tests en échec.**
  - `segmap.rs` :
    - `delta_maps_unit_times` ;
    - `candidates_respect_byte_span` ;
    - `candidates_respect_epoch_end` ;
    - `two_candidates_near_join`.
  - `corpus_align.rs`, nouveaux tests (points d'attention 2 à 4) :
    - `track_appearing_mid_file_is_complete_before` : l'audio n'apparaît qu'à 5 s, par une mise à jour de PMT. Les images d'avant 5 s n'ont aucune unité audio et sont `Complete` une fois l'index complet.
    - `mapping_survives_wrap_at_different_offsets` : bouclage du PTS de l'audio 1 s avant celui de la vidéo, en position. Les trames rendues autour du bouclage ont le PTS attendu et couvrent l'image.
    - `video_added_by_pmt_update_is_aligned` : 0x110 apparaît à 5 s par une mise à jour de PMT. Sa première image a ses trames audio, avec le même contrôle que `audio_overlap_matches_ffprobe`.
  - Retirer l'`#[ignore]` des tests de la Tâche 4 et de ceux listés au journal en Tâches 6 et 7.
  - Réécrire les tests du compromis (`secondary_video_*`, `two_twins_*`, `estimated_pts_never_matches`, `reference_not_yet_published_*`, `secondary_frame_*`) :
    - un test dont l'intention vaut toujours (vidéo secondaire alignée, `captions` de sa propre image, jamais de partage entre programmes, alignement dans le bon segment) est réécrit sur la nouvelle règle, sous le même nom ;
    - un test qui ne porte que sur les jumelles est supprimé, et sa suppression est notée au journal.
- [ ] **Étape 2 :** `timeout 900 cargo nextest run -p ma-ts segmap corpus_align`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter `segmap.rs` et la nouvelle règle dans `align.rs`, et réécrire la doc de module d'`align.rs`, qui énonce la règle. La table n'est pas stockée : `candidates` lit les segments de la vidéo (index en mémoire) et ceux de la piste (`Store::track_segments`, mis en cache par publication).
- [ ] **Étape 4 :**
  - `ulimit -u 10000; timeout 1800 cargo nextest run -p ma-ts -p ma-store -p ma-open`. Attendu : vert, **aucun `#[ignore]` lié à M8-0** (`grep -rn 'M8-0 Tâche' crates` ne trouve rien).
  - Tests de la spec §8 gardés sans modification : `audio_overlap_matches_ffprobe`, `subtitles_last_at_or_before_and_scte35_starts_in`, `splice_never_aligns_a_unit_to_the_wrong_segment`, `mpts_all_programs_aligned`, `alignment_across_pts_wrap`. Vérifier avec `git diff --stat` qu'ils n'ont pas changé.
- [ ] **Étape 5 : commit** `feat(alignement): chaque vidéo d'un programme alignée dans son propre repère`.

### Tâche 9 : moteur, contrat, interface, exigence

**Fichiers :**
- Modifier :
  - `crates/ma-open/src/registry.rs` et `crates/ma-open/src/readers.rs` (erreurs, doc, test l.~638-654) ;
  - `crates/ma-engine/src/convert.rs` (l.~212-240 et ses tests l.~1263-1379), `crates/ma-engine/src/api/syntax.rs` (doc de `UnitView.time`, `seg`, `seg_hint`), `crates/ma-engine/src/api/error.rs` (doc de `NotReferenceVideo` et `NoReferenceFrame`), `crates/ma-engine/src/engine.rs` (doc de `alignment`), `crates/ma-engine/src/report.rs` (doc : « vidéo par défaut du programme ») ;
  - `contract/*` (régénéré) ;
  - `requirements/mvp/donnees.yaml` (DATA.ALIGN.01).
- Test :
  - `crates/ma-engine/tests/contract.rs` (l.~339) ;
  - `app/src/components/DataPanel/DataPanel.coherence.test.tsx` ;
  - `app/tests/bridge/data.spec.ts`.

**Interfaces :** aucune nouvelle. Le contrat ne change que par la doc des champs. Si `contract_only_grows` refuse un changement de doc, garder le texte d'origine et ajouter la précision dans la doc du module.

- [ ] **Étape 1 : tests.**
  - `contract.rs` : `alignment_of_secondary_video_is_never_refused`. Sur `ts_two_videos`, `alignment` de 0x110 ne rend jamais `Unsupported { NoReferenceFrame | NotReferenceVideo }`.
  - `data.spec.ts` (pont, `ts_two_videos`) : on choisit 0x110, puis l'onglet Transport. Les paquets audio de l'image sont listés, avec leur PTS, et aucune note de refus n'apparaît, y compris après la rupture propre à 0x110.
  - `DataPanel.coherence.test.tsx` : même contrôle sur le faux moteur.
- [ ] **Étape 2 :** lancer les tests. Attendu : ÉCHEC pour le pont si le corpus du pont ne contient pas encore `ts_two_videos` ; dans ce cas, l'ajouter à la liste des fichiers du pont.
- [ ] **Étape 3 :** implémenter les docs.
  - Régénérer le contrat : `MA_BLESS=1 timeout 900 cargo nextest run -p ma-engine contract`.
  - Si une réponse enregistrée change, relancer les enregistrements du faux moteur : `timeout 1800 cargo xtask mock record`.
  - DATA.ALIGN.01 : remplacer le critère du compromis par les deux critères de la spec §9, mot pour mot, avec un commentaire daté. `source` ajoute « spec M8-0 §6 ».
- [ ] **Étape 4 :**
  - `ulimit -u 10000; timeout 1800 cargo nextest run --workspace`.
  - `cd app && timeout 900 npx vitest run`.
  - `timeout 1800 npx playwright test --project=bridge tests/bridge/data.spec.ts`.
  - `cargo xtask trace`.

  Attendu : vert, et DATA.ALIGN.01 couverte.
- [ ] **Étape 5 : commit** `feat(moteur): alignement de toute vidéo d'un programme exposé, exigence DATA.ALIGN.01`.

### Tâche 10 : mesures, `docs/05`, reports, vérification finale

**Fichiers :**
- Créer : `docs/17-mesures-m8-0.md`. Les numéros 15 et 16 sont réservés à M8a et au brief de design.
- Modifier : `docs/05-feuille-de-route-mvp.md`, `docs/superpowers/plans/2026-12-19-m8a-sources-hls.md` (Tâche 0 : état constaté), mémoire de suivi hors dépôt (non concernée par ce plan).

- [ ] **Étape 1 : mesures.** Relancer la mesure de la Tâche 0, étape 3, sur la tête de branche, avec 3 exécutions par fichier. Puis vérifier :
  - `index_ms` : médiane ≤ 1,10 × celle de `main` ;
  - `db_bytes` : ≤ celle de `main` ;
  - `align.{far,near}.p95_us` : comparés à ceux de `main`. Une hausse se justifie dans le document. Le seuil de réponse d'un pas (PERF.STEP) reste tenu si `align.near.p95_us` < 5 000.

  Si l'indexation dépasse 1,10, diagnostiquer avec superpowers:systematic-debugging avant toute autre étape. Consigner les résultats dans `docs/17-mesures-m8-0.md` : méthode, machine, charge, tableau `main` / branche.
- [ ] **Étape 2 : `docs/05`.**
  - Barrer, avec la mention « Traité (M8-0, branche `feat/m8-0`) » et le commit :
    - « Alignement propre des vidéos d'un programme » ;
    - « Points de reprise H.264 sur des images P » ;
    - l'entrée M10 sur `SectionUnits::push` ;
    - la réserve 9b.
  - Mettre à jour l'entrée « Sous-titres codés dans la vidéo (CEA-608/708) » : le compromis n'existe plus et M10 n'a plus à revenir sur l'alignement.
  - Ajouter les reports de la spec §3.1, chacun avec son jalon :
    - point de reprise HEVC → M9 ;
    - images avant la reprise et marque « en reprise » → M11 ;
    - messages et occurrences situés sur l'image de la vidéo choisie → M9.
  - Garder l'entrée « Point de reprise HEVC » existante (l.~237) et y renvoyer.
- [ ] **Étape 3 : plan M8a.** À la Tâche 0, étape 2, ajouter l'état constaté : noms réels des types (`TrackSegment`, `Epochs`, `TrackHorizon`, `segmap::candidates`), et rappel que la Tâche 8 de M8a ouvre un segment **pour chaque vidéo et chaque piste** à une discontinuité déclarée (nouvelle époque).
- [ ] **Étape 4 :** `timeout 3600 cargo xtask ci`. Attendu : vert.
- [ ] **Étape 5 : commit** `docs(m8-0): mesures, reports et leurs jalons, plan M8a recalé`.
- [ ] **Étape 6 : revue finale de la branche**, avec superpowers:requesting-code-review, puis compte rendu au porteur. **Pas de fusion sans son accord.**
