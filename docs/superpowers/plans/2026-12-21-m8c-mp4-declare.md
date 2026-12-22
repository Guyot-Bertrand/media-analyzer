# M8c — MP4, déclaré contre mesuré : plan de mise en œuvre

> **Pour les agents d'exécution :** SOUS-COMPÉTENCE REQUISE : superpowers:subagent-driven-development (recommandé) ou superpowers:executing-plans, tâche par tâche. Les étapes se cochent (`- [ ]`).

**Objectif :** comparer ce qu'un MP4, MOV ou fMP4 déclare (drapeaux de synchronisation, `avcC`/`hvcC`, `tkhd`, entrée d'échantillon, `pasp`, `colr`, durées, `elst`, `btrt`, `esds`) à ce que son flux contient (vrais points d'accès, SPS/PPS/VPS et VUI, échantillons mesurés), dans une sous-famille « déclaré/mesuré » de la famille `MP4`, et construire avec `cargo xtask corpus gen` un fichier fautif par contrôle MP4 (M8b et M8c).

**Architecture :** `ma-bmff` reste sans codec : il lit en plus les champs déclarés (`pasp`, `colr`, `btrt`, débits d'`esds`, compatibilité d'`hvcC`, source des drapeaux de synchronisation). `ma-es` rend, sans conteneur, ce qu'un jeu de paramètres déclare (`StreamDecl`). La comparaison vit dans le lecteur BMFF de `ma-open` (`bmff/declared.rs`, `DeclaredChecker`), nourri pendant l'indexation de M8b par ce qui y est déjà lu (tables, têtes d'échantillons, jeux de paramètres du découpeur) : aucune passe de plus sur le `mdat`. Les constats passent par `to_message` de M8b ; un message par (période, piste, sorte de divergence), avec un compte et la 1re occurrence. L'injecteur est un réécrivain de boîtes dans `ma-testkit` (corrections des tailles et des offsets), piloté par des recettes nommées du manifeste du corpus.

**Pile :** Rust 2024 (workspace existant), aucune dépendance nouvelle ; FFmpeg (corpus et oracles de test seulement), React + TS (app/), Fluent, Vitest.

**Spec :** `docs/superpowers/specs/2026-12-19-m8-ott-mp4-design.md` (§4 ligne « M8c », §3.4, §3.5, §6 à §10). Exigences : `requirements/m8/mp4.yaml`, section « M8c » (`MP4.DECL.01` à `MP4.DECL.06`, validées par le porteur le 2026-12-21). Plan amont dont M8c consomme les noms : `docs/superpowers/plans/2026-12-21-m8b-mp4.md`.

**Point de départ :** plan écrit le 2026-12-21, pendant l'exécution de M8a, avant M8b. Il consomme les interfaces de M8b **par les noms du plan M8b** ; la Tâche 0 les vérifie sur le code fusionné et recale ce plan. Les numéros de ligne ne sont que des repères : on cherche par nom.

## Contraintes globales

- Rust, sans `unsafe` hors de `ma-ffmpeg` (`unsafe_code = "forbid"`) ; GPL-3.0-or-later. Aucune dépendance externe nouvelle sans `cargo deny`, et aucune qui tire une exécution async dans le moteur (M8c n'en prévoit aucune). `ma-bmff` reste sans dépendance externe et sans dépendance à `ma-h264`/`ma-h265`/`ma-es`.
- **Tests et mesures en local** (GitHub Actions ne sert qu'aux paquets). Aucun test ne dépend d'Internet.
- **Toutes les opérations ont un délai borné** : tests (`timeout` du profil nextest), bancs, génération du corpus (`timeout`). Annulation d'une tâche en **moins de 500 ms** (PERF.JOB.01).
- Contrat de l'API : il ne fait que grandir (`contract_only_grows`). Un champ ajouté à un type existant est optionnel (`#[serde(default)]`, `#[ts(optional = nullable)]`). Toute tâche qui change `contract/engine-api.ts` le régénère dans la même tâche (`MA_BLESS=1 cargo nextest run -p ma-engine contract`, `contract/v1-names.txt` seulement complété).
- Interface : FR et EN (clés Fluent), thèmes sombre et clair, règle de focus unique de M7. Pas de maquette pour M8c : un champ dans le dialogue de réglages existant, aucun écran nouveau.
- Messages : identifiés par `MsgDef`, textes dans `locales/{fr,en}/engine.ftl` ; **le moteur n'émet aucun texte** (paramètres : valeurs et noms normatifs de champs seulement).
- Exigences : chaque test d'une exigence porte `#[covers("ID")]` (Rust) ou `covers("ID", …)` (TS) ; chaque tâche liste les ID qu'elle couvre ; la Tâche 10 ne passe à `implemented` que ce que `cargo xtask trace` voit couvert.
- Les quatre paquets de v0.7.0 (Ubuntu 22.04, 24.04, 26.04, Fedora 44) restent constructibles.
- Comportement TS inchangé : `index_guard` (`index_is_identical_to_c988648`) et `corpus_align` restent verts sans nouvelle exception ; les entrées de feature `bmff` restent hors de la garde d'index.
- Tests d'interface (Vitest jsdom ici ; Playwright et Tauri s'il y en avait) **uniquement sous `xvfb-run -a`** pour ce qui ouvre un affichage, jamais sur l'écran du porteur (machine partagée).
- Commits terminés par `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Ni poussée ni fusion sans l'accord du porteur.
- Espace disque : aucun fichier temporaire accumulé (dossiers temporaires des tests et des bancs supprimés), corpus généré hors git (`$MA_CORPUS_DIR`), veille sous 50 Go ; purger les caches `target` régénérables si besoin.

## Points d'attention pour la revue

Cinq cas que la spec implique sans les nommer et qu'un utilisateur rencontrera. Chacun a un test dans la tâche qui en est responsable :

1. **Variante HLS fMP4 dont le segment d'initialisation change** (`EXT-X-MAP` qui change, nouvel `avcC` aux SPS différents) : la comparaison `avcC`/flux repart à chaque init, aucune divergence entre l'`avcC` d'un init et les SPS des fragments de l'autre (Tâche 5, `init_change_rekeys_config_comparison`).
2. **Indexation arrêtée ou annulée** : seuls les constats de ce qui a été indexé sortent ; aucune durée ni aucun débit d'un fMP4 n'est jugé sur une partie (Tâche 4, `cancelled_index_rap_counts_only_indexed` ; Tâche 7, `cancelled_fmp4_no_bitrate_findings`).
3. **Liste d'édition audio de pré-roulement AAC** (`media_time` 2 112, qui ne tombe pas sur une trame de 1 024) : jamais signalée ; seule une liste d'édition **vidéo** doit tomber sur un échantillon (Tâche 6, `aac_priming_edit_not_flagged`).
4. **Piste chiffrée** (`mp4_cenc`) : aucun contrôle qui demande le flux (points d'accès, jeux de paramètres, VUI) puisque M8b ne lit aucun octet d'échantillon chiffré ; les contrôles de tables restent (Tâche 4, `encrypted_track_no_stream_checks`).
5. **fMP4 de 40 000 fragments dont tous les échantillons sont marqués synchrones** : un seul message par piste et par sorte, avec le compte, jamais un par échantillon (Tâche 4, `many_fragments_one_message_with_count`).

## Décisions du contrôleur (2026-12-21), encodées dans ce plan

- **C1. Base** : branche `feat/m8c` depuis `main` après la fusion locale de `feat/m8b` (accord du porteur) ; Tâche 0 = recalage sur les noms de M8b.
- **C2. Lieu** : `ma-bmff` reste agnostique ; les comparaisons sont dans `crates/ma-open/src/bmff/declared.rs`, nourries par ce que `ma-bmff` déclare et par ce que le flux mesure (`ma_es::StreamDecl`, `AuMeta.rap`, tailles et durées d'échantillons).
- **C3. Moment** : pendant l'indexation, là où les données sont déjà là (tête d'échantillon de la décision D1 de M8b pour le point d'accès ; jeux de paramètres du découpeur ; tables). Les contrôles d'agrégat (durées, débits, fréquence) d'un MP4 non fragmenté se font dès la lecture du `moov` (tables complètes) ; ceux d'un fMP4 à la fin d'une indexation **complète** seulement. Jamais de passe complète en plus sur le `mdat`. Un index arrêté ou annulé ne rend que les constats de ce qui a été indexé (aucun faux « manquant »).
- **C4. Rapport** : famille `Mp4`, nouvelle sous-famille **« déclaré/mesuré »** : `ma_bmff::SubFamily::Declared`, nom d'API `"Declared"` (chaîne `ReportRow.sub_family`), clé Fluent `report-sub-mp4-declared` (« Déclaré/mesuré » / « Declared vs measured »). Position = boîte qui déclare + offset (contexte `box` de M8b). Paramètres : `field`, `declared`, `measured` (plus `track`, et ceux du tableau des messages de la Tâche 4). Un message par (période, piste, message, `field`), avec `count` et la 1re occurrence (`sample`, `decode_idx`).
- **C5. Tolérances** : durée : écart **strictement supérieur** à une image (vidéo) ou une trame audio (durée d'échantillon la plus fréquente de la piste) ; débit : réglage utilisateur `mp4.bitrate_tolerance_pct` (défaut 10, de 1 à 100), débit max mesuré sur fenêtres glissantes d'une seconde (définition de `maxBitrate`, ISO/IEC 14496-1) ; fréquence d'images : **exacte**, par comparaison de rapports (produits croisés en entiers, jamais d'égalité de flottants), seulement pour un `stts` constant.
- **C6. Injecteur** (`MP4.DECL.06`) : `cargo xtask corpus gen` construit, de façon déterministe, à partir d'entrées propres du corpus, un fichier fautif par contrôle M8c **et** par contrôle `MP4.CHECK.*` de M8b, par le réécrivain de boîtes de `ma-testkit` ; chaque défaut est une recette nommée de `corpus/manifest.toml` avec la liste exhaustive de ses messages `Mp4` ; un seul test les ouvre tous et vérifie qu'ils lèvent exactement leurs messages, et que les sources propres n'en lèvent aucun ; régénération à l'identique (empreinte).
- **C7. Mesures** : surcoût des contrôles M8c sur le temps d'indexation, méthode de `docs/17-mesures-m8-0.md` §1, dans un **nouveau** document `docs/19-mesures-m8c.md` (un document par sous-jalon, comme 15, 17 et 18).
- **C8. M8d hors champ** : les contrôles se font par piste et par période (clé `(period, track_id)`), quel que soit le manifeste qui a produit le média ; `DeclaredChecker::set_movie` est le point d'attache d'un nouvel init DASH.

## Choix de ce plan (acceptés par le contrôleur à la relecture, 2026-12-21 ; un fichier propre du corpus qui lève un message de débit se diagnostique avant tout changement de seuil)

- **Gravités** (les exigences ne fixent que les deux premières) : marqué synchrone sans point d'accès = erreur ; vrai point d'accès non marqué = avertissement ; jeu de paramètres du flux différent de celui de la configuration, même identifiant = erreur ; tout le reste (en-tête d'`avcC`/`hvcC`, dimensions, `pasp`, `colr`, durées, `elst`, débits, fréquence) = avertissement.
- **Point d'accès** : IDR, CRA, BLA, point de reprise (`RapClass::Recovery`, y compris sur P/B depuis M8-0) et I MPEG-2 avec en-tête (`Intra`) justifient un drapeau synchrone ; l'avertissement « non marqué » ne vise que IDR, CRA, BLA et `Intra` (un point de reprise H.264 se signale par le groupe `roll`, pas par `stss` : ISO/IEC 14496-15).
- **Durées d'un fMP4** : seul `mehd` est comparé (fMP4 local, pas une variante) ; `mvhd`/`mdhd`/`tkhd` d'un `moov` fragmenté ne décrivent que les échantillons du `moov` et varient trop d'un empaqueteur à l'autre pour être jugés.
- **Comparés seulement si les deux côtés existent** : `pasp` contre SAR du VUI, `colr` contre description de couleur du VUI, fréquence contre `timing_info` ; un `avgBitrate` ou `maxBitrate` nul vaut « non déclaré ». MPEG-2 : dimensions et fréquence seulement (pas de SAR : MPEG-2 déclare un DAR ; pas de `colr`).
- **Réglage** : dans la section OTT du dialogue (créée par M8a, Tâche 19), sous un intertitre « MP4 ».

---

### Task 0: recalage après M8b

**Fichiers :** aucun en propre (branche, journal `.superpowers/sdd/2026-12-21-m8c-mp4-declare/progress.md`, ce plan).

- [ ] **Étape 1 :** créer la branche `feat/m8c` depuis `main` après la fusion locale de `feat/m8b` (accord du porteur). Vérifier la place sur le disque.
- [ ] **Étape 2 :** vérifier contre le code fusionné chaque nom que ce plan consomme de M8b, et corriger ce plan là où il diffère (noter chaque écart dans le journal) :
  - `ma-bmff` (Tâches 4 à 6, 11, 12 de M8b) : `Movie { timescale, duration, tracks, extends, moov }`, `Track { track_id, handler, timescale, media_duration, tkhd_duration, width, height, entries, edits, node, path }` (dire si `width`/`height` sont ceux de `tkhd` en 16.16 ou de l'entrée), `SampleEntry { format, original, config, protection, offset, config_offset }`, `CodecConfig::{Avc, Hevc, Mpeg2Video, Aac}`, `AvcConfig`, `HevcConfig`, `Edit`, `Sample { offset, size, dts, cts_offset, duration, sync, entry }`, `samples`, `MovieExtends { fragment_duration, trex }`, `Trex.flags`, `Fragment { trafs, moof_offset }`, `Traf { track_id, tfdt, entry, samples }`, `BoxTree::{find, path_of}`, `BoxPath` (forme affichée « moov/trak[1]/… »), `Finding`, `SubFamily`, `MESSAGES`, `container(b"udta", Some(*b"udta"))` (une `udta` dans une `udta` est-elle descendue ? sert à la recette `mp4x_box_limit` de la Tâche 9).
  - `ma-open` (Tâches 8 à 16) : `bmff/{index.rs, head.rs, report.rs, media.rs}`, `to_message(f, segment, decode_idx)`, bits de `BmffSample.flags` (0 synchrone d'après les tables, 1 chiffré, 2 jeux insérés), rattachement `AuBoundary` → échantillon (« table des débuts convertis ») et **distinction d'un jeu de paramètres inséré (offset de la boîte `avcC`/`hvcC`) d'un jeu du flux**, appel de `check_movie`, écriture des messages par lots, `FragmentReader::set_movie` au changement de `moov` et numéro de période, crochet de test qui arrête l'index après un lot, catalogue `crates/ma-open/src/messages.rs` (où sont les `MsgDef` des messages `mp4-*` du lecteur).
  - Moteur : `ReportRow.box_pos`, `FamilyName::Mp4`, chaînes de sous-famille (`"Structure"`, `"Samples"`, `"Fragments"`, `"Cmaf"`), `CONTEXT_PARAMS` (`"box"`), clés `report-sub-mp4-*` de `ui.ftl` et le composant qui les lit (`ReportTable`).
  - `ma-testkit` (Tâches 2 et 3 de M8b) : `bmff::{BoxBuf, build, es_samples, top_level, find_boxes, insert_top, patch_u32, set_track_id, shift_tfdt, append_to_moov, set_compatible_brand, SampleEntrySpec, SampleSpec, TrackSpec, Layout, Mp4Spec}`, `HlsFixture`/`HlsSpec { fmp4, map_change_at }`, lecture du manifeste du corpus (`crates/ma-testkit/src/corpus.rs`) et **champ qui porte l'empreinte d'un fichier construit** (vérifiée par `corpus check`).
  - Corpus : nombre d'entrées (attendu **74**), entrées `mp4_h264_aac`, `mp4_hevc`, `mp4_aac_ac3`, `mov_h264`, `fmp4_ref`, `fmp4_emsg`, `mp4_cenc`, `hls_cmaf`, `mp4_long` ; forme des entrées multi-fichiers et leurs **trois** lecteurs (`xtask/src/corpus.rs`, `crates/ma-testkit/src/corpus.rs`, `app/tests/bridge/manifest.ts` : champs inconnus refusés ou ignorés ?).
  - M8-0 : `framer_with(codec, IndexOnly)` rend bien `RapClass::Recovery` pour les points de reprise sur P/B (entrées `h264_360p_intra_refresh`, `h264_720p_recovery`).
  - M8a : `OttSettings`, `Settings.ott`, `app/src/components/SettingsDialog/OttSection.tsx`, `SettingsSection` `"ott"`, `ott::open_variant` (ouverture d'une playlist locale puis d'une variante).
  - Documents : `docs/18-mesures-m8b.md` existe ; `docs/19-*` est libre ; options de `session_bench` (`--file`, `--index-only`, feature `bench`).
- [ ] **Étape 3 :** lancer `cargo xtask ci`. Attendu : vert. C'est la base de référence.

### Task 1: champs déclarés lus par `ma-bmff`

**Fichiers :**
- Modifier : `crates/ma-bmff/src/sample_entry.rs` (`VisualInfo`, `Colr`, `Btrt`, débits d'`esds`), `src/config.rs` (`HevcConfig.compat`, `HevcConfig.constraint`), `src/movie.rs` (`Track.tkhd_width_fx`, `tkhd_height_fx` si la Tâche 0 dit qu'ils manquent), `src/fragment.rs` (`FlagSource`, `Traf::flag_source`), `src/tree.rs` (`BoxTree::node_at`), `src/finding.rs` (`SubFamily::Declared`)
- Modifier : `crates/ma-testkit/src/bmff.rs` (`SampleEntrySpec::With`, constructeurs de boîtes `pasp`, `colr`, `btrt`)
- Test : `crates/ma-bmff/tests/declared_fields.rs`
- Exigences couvertes : aucune en propre (données des Tâches 4 à 7).

**Interfaces :**
- Consomme : M8b Tâches 4 à 6 (`parse_movie`, `FragmentReader`, `BoxTree`, `Finding`).
- Produit :
```rust
// ma-bmff
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Colr { Nclx { primaries: u16, transfer: u16, matrix: u16, full_range: bool }, Nclc { primaries: u16, transfer: u16, matrix: u16 }, Icc }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Btrt { pub buffer_size: u32, pub max_bitrate: u32, pub avg_bitrate: u32 }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisualInfo { pub width: u16, pub height: u16, pub pasp: Option<(u32, u32)>, pub colr: Option<Colr> }
/// Offsets des boîtes qui déclarent (position des messages de M8c).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DeclOffsets { pub pasp: Option<u64>, pub colr: Option<u64>, pub btrt: Option<u64>, pub esds: Option<u64> }
// SampleEntry reçoit : pub visual: Option<VisualInfo>, pub btrt: Option<Btrt>,
//                      pub esds_rates: Option<(u32 /* maxBitrate */, u32 /* avgBitrate */)>, pub decl: DeclOffsets
// HevcConfig reçoit : pub compat: u32 /* general_profile_compatibility_flags, bit 31 − j = drapeau j */, pub constraint: u64 /* 48 bits */
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlagSource { Stss, NoStss /* stss absente : tout synchrone */, TrunSample, TrunFirst, Tfhd, Trex }
impl FlagSource { pub fn name(self) -> &'static str; }   // "stss", "stss-absent", "trun", "trun-first", "tfhd", "trex"
impl Traf { /// Qui déclare les drapeaux de l'échantillon `i` du traf, et l'offset de cette boîte.
            pub fn flag_source(&self, i: u32) -> (FlagSource, u64); }
impl BoxTree { pub fn node_at(&self, offset: u64) -> Option<u32>; }   // boîte qui commence à `offset`
// SubFamily::Declared, name() == "Declared"
// ma-testkit
// SampleEntrySpec::With { inner: Box<SampleEntrySpec>, extra: Vec<Vec<u8>> }   // boîtes filles ajoutées à la fin de l'entrée
pub fn pasp_box(h: u32, v: u32) -> Vec<u8>;
pub fn colr_nclx_box(primaries: u16, transfer: u16, matrix: u16, full_range: bool) -> Vec<u8>;
pub fn btrt_box(buffer_size: u32, max_bitrate: u32, avg_bitrate: u32) -> Vec<u8>;
```
- Décidé : `esds_rates` lus dans le `DecoderConfigDescriptor` (tag 4) ; `colr` `nclx` (ISO), `nclc` (QuickTime), `rICC`/`prof` ⇒ `Icc` ; une boîte trop courte laisse le champ à `None` sans faire échouer `parse_movie`. Aucune dépendance nouvelle.

- [ ] **Étape 1 :** écrire les tests de `declared_fields.rs` :
  - `visual_entry_dims_pasp_colr_btrt` : MP4 construit (`SampleEntrySpec::With` sur `Avc` 640×360, `pasp_box(4, 3)`, `colr_nclx_box(1, 1, 1, false)`, `btrt_box(0, 2_000_000, 1_000_000)`) ⇒ `visual == Some(VisualInfo { width: 640, height: 360, pasp: Some((4, 3)), colr: Some(Colr::Nclx { primaries: 1, transfer: 1, matrix: 1, full_range: false }) })`, `btrt` égal, `decl` = offsets de `find_boxes`.
  - `colr_nclc_and_icc` : `nclc` ⇒ `Colr::Nclc` ; `prof` ⇒ `Colr::Icc`.
  - `esds_bitrates_read` : `esds` construit à `maxBitrate` 192 000 et `avgBitrate` 128 000 ⇒ `esds_rates == Some((192_000, 128_000))`.
  - `hvcc_compat_and_constraint` : `mp4_hevc` ⇒ `compat` a le bit du profil Main (`compat >> (31 − 1) & 1 == 1`), `constraint` sur 48 bits.
  - `flag_source_per_sample` : fMP4 construits ; défaut seulement dans `trex` ⇒ `Trex` ; dans `tfhd` ⇒ `Tfhd` ; `first_sample_flags` ⇒ `TrunFirst` pour 0, `Tfhd` ensuite ; drapeaux par échantillon ⇒ `TrunSample` ; offsets égaux à ceux de `find_boxes`.
  - `node_at_finds_box` : offset de `stss` ⇒ son nœud ; offset au milieu d'une boîte ⇒ `None`.
  - `truncated_declared_box_is_none` : `colr` de 10 octets ⇒ `colr: None`, `parse_movie` réussit.
- [ ] **Étape 2 :** `cargo nextest run -p ma-bmff declared_fields`. Attendu : ÉCHEC (compilation).
- [ ] **Étape 3 :** implémenter.
- [ ] **Étape 4 :** `cargo nextest run -p ma-bmff -p ma-testkit`, puis la porte de fuzz courte (`cargo xtask fuzz`, cible `bmff_parse`). Attendu : vert.
- [ ] **Étape 5 :** commit `feat(ma-bmff): champs déclarés (pasp, colr, btrt, esds, hvcC, source des drapeaux)`.

### Task 2: réécrivain de boîtes de test et sources propres de M8c

**Fichiers :**
- Créer : `crates/ma-testkit/src/bmff_edit.rs` ; Modifier : `crates/ma-testkit/src/lib.rs` (`pub mod bmff_edit`)
- Modifier : `xtask/src/corpus.rs` (4 recettes), `corpus/manifest.toml`, `crates/ma-testkit/src/corpus.rs` et `app/tests/bridge/manifest.ts` (nombre d'entrées 74 → **78**, à recaler à la Tâche 0)
- Test : tests du module `bmff_edit.rs`, tests du module `corpus` de `xtask`
- Exigences couvertes : aucune en propre (outil des Tâches 4 à 9 ; l'injecteur de la Tâche 9 l'utilise tel quel).

**Interfaces :**
- Consomme : M8b Tâche 2 (`FourCc`, `BoxBuf`, `top_level`, `find_boxes`), `ma_testkit::ffprobe_packets`.
- Produit :
```rust
/// Boîte désignée par son chemin : « moov/trak[1]/mdia/mdhd », « moof[2]/traf/tfhd », « emsg[0] » (rang parmi les sœurs de même type, 0 par défaut ; forme de `ma_bmff::BoxPath`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxSel(pub Vec<(FourCc, u32)>);
impl BoxSel { pub fn parse(s: &str) -> Result<BoxSel, EditError>; }
impl std::fmt::Display for BoxSel { … }
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// Champ nommé d'une boîte connue (table `FIELDS`), corps réécrit en place (même taille).
    Set { at: BoxSel, field: String, value: i64 },
    /// Une cellule d'une table (`stts`, `ctts`, `stss`, `stsc`, `stsz`, `stco`, `co64`, `elst`, `trun`, `sidx`), entrée à partir de 0.
    Entry { at: BoxSel, entry: u32, column: String, value: i64 },
    /// Table réécrite entière (compte compris), taille de la boîte corrigée.
    Table { at: BoxSel, rows: Vec<Vec<i64>> },
    Remove { at: BoxSel },
    Duplicate { at: BoxSel },                                   // copie juste après l'original
    Insert { parent: Option<BoxSel> /* None : haut niveau */, after: Option<BoxSel>, bytes: Vec<u8> },
    /// Octets bruts du corps à l'offset `offset` (même taille).
    Bytes { at: BoxSel, offset: u32, bytes: Vec<u8> },
    /// Fautes de structure : aucune correction.
    SetSize { at: BoxSel, size: u64 },
    Truncate { len: u64 },
    /// Concatène les boîtes de haut niveau d'un autre fichier (ex. fragment suivant d'une variante).
    Append { bytes: Vec<u8> },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError { BadSelector(String), NoSuchBox(String), UnknownField { kind: FourCc, field: String }, EntryOutOfRange { at: String, entry: u32 }, ValueOutOfRange { field: String, value: i64 }, Unsupported(String) }
/// Applique les modifications dans l'ordre ; chacune relit l'arbre. Déterministe.
pub fn apply(bytes: &[u8], edits: &[Edit]) -> Result<Vec<u8>, EditError>;
/// Champs nommés d'un type de boîte (doc de la table `FIELDS`).
pub fn field_names(kind: FourCc) -> &'static [&'static str];
```
- Décidé :
  - **Champs nommés (`FIELDS`)**, version de la boîte prise en compte : toute full box `version`, `flags` ; `mvhd` `timescale`, `duration` ; `tkhd` `duration`, `width`, `height` (pixels entiers, écrits en 16.16), `track_id` ; `mdhd` `timescale`, `duration` ; `mehd` `fragment_duration` ; entrée visuelle (`avc1`, `avc3`, `hvc1`, `hev1`, `mp4v`) `width`, `height` ; `avcC` `profile`, `compat`, `level` ; `hvcC` `profile_space`, `tier`, `profile`, `compat`, `level` ; `pasp` `h_spacing`, `v_spacing` ; `colr` (`nclx`) `primaries`, `transfer`, `matrix`, `full_range` ; `btrt` `buffer_size`, `max_bitrate`, `avg_bitrate` ; `esds` `max_bitrate`, `avg_bitrate` (descripteur 4 trouvé par parcours) ; `stsz` `sample_size`, `sample_count` ; `mfhd` `sequence` ; `tfhd` `track_id`, `default_sample_duration`, `default_sample_size`, `default_sample_flags` (présents d'après les drapeaux, sinon `Unsupported`) ; `tfdt` `decode_time` ; `trex` `default_sample_flags` ; `trun` `data_offset`, `first_sample_flags` ; `emsg` `timescale`, `id`, `duration`. Colonnes des tables : `stts` [`count`, `delta`] ; `ctts` [`count`, `offset`] ; `stss` [`sample`] ; `stsc` [`first_chunk`, `per_chunk`, `entry`] ; `stsz` [`size`] ; `stco`/`co64` [`offset`] ; `elst` [`duration`, `media_time`, `rate`] ; `trun` [`duration`, `size`, `flags`, `cts`] (présentes d'après les drapeaux) ; `sidx` [`size`, `duration`, `sap`].
  - **Corrections après un changement de taille** (`Table`, `Remove`, `Duplicate`, `Insert`, `Append` exclu) : tailles de tous les ancêtres ; toute entrée de `stco`/`co64` et tout `tfhd.base_data_offset` ≥ la position du changement décalés du delta ; `trun.data_offset` des `traf` du `moof` touché quand le changement est dans ce `moof` (`default-base-is-moof`) ; `sidx` : `referenced_size` de la référence qui couvre le changement, `first_offset` si le changement est entre le `sidx` et sa 1re référence. `SetSize`, `Truncate`, `Bytes` et `Set` ne corrigent rien (les fautes de structure sont voulues).
  - **Sources propres de M8c** (feature `bmff`, déterministes : `-fflags +bitexact -map_metadata -1`), ajoutées au manifeste avec leurs pistes attendues :

| Nom | Recette | Pour |
|---|---|---|
| `mp4_decl` | `testsrc2` numérotée 640×360, 25 i/s, 4 s ; libx264 High, `-bf 2 -g 25 -sc_threshold 0`, `-x264-params repeat-headers=1` (SPS/PPS aussi dans le flux), `setsar=1`, `-color_primaries bt709 -color_trc bt709 -colorspace bt709 -color_range tv` ; AAC 48 kHz `sine` 128 kb/s ; `-f mp4` (`colr` écrit, `btrt` écrit ; si FFmpeg n'écrit pas `pasp` ou `btrt`, la recette les ajoute par `bmff_edit` : `pasp` 1:1, `btrt` aux débits mesurés de la Tâche 7, calculés ici à l'identique) | sources des Tâches 5 à 9 |
| `fmp4_decl` | `mp4_decl` en `-c copy`, `-movflags frag_keyframe+empty_moov+default_base_moof+global_sidx` | Tâches 4, 6, 7, 9 |
| `mp4_intra_refresh` | `h264_360p_intra_refresh.ts` en `-c copy -f mp4` | points de reprise sur P (M8-0) |
| `mp4_open_gop` | `h264_720p_recovery.ts` en `-c copy -f mp4` | I non IDR à point de reprise |

- [ ] **Étape 1 :** écrire les tests :
  - (`bmff_edit`) `sel_parse_and_display` : « moov/trak[1]/mdia/mdhd » aller-retour ; « moov//x » ⇒ `BadSelector`.
  - `set_named_fields_roundtrip` : pour chaque champ de `FIELDS` sur un fichier construit qui a la boîte, `Set` puis relecture des octets à la position de la norme.
  - `insert_in_moov_first_shifts_stco` : `mp4_decl` + `Insert` d'une `free` de 1 000 octets dans `moov/udta` (ou à la fin de `moov`) ⇒ `ffprobe_packets` : mêmes `pts`, `size` et octets d'échantillon ; positions + 1 000.
  - `insert_in_moof_fixes_trun_and_sidx` : `fmp4_decl` + `Insert` d'une `free` dans `moof[2]/traf` ⇒ mêmes paquets (`pts`, `size`) ; `sidx` : chaque `referenced_size` égal à la plage du fragment d'après `top_level`.
  - `table_rewrite_resizes` : `Table` sur `stss` (une entrée de moins) ⇒ boîte plus courte de 4 octets, ancêtres corrigés.
  - `set_size_and_truncate_do_not_fix_up` ; `apply_is_deterministic` (deux applications ⇒ octets égaux) ; `unknown_field_is_typed_error` (`UnknownField`).
  - (`xtask`) les 4 entrées sont lues avec leurs pistes ; `mp4_decl` : `ffprobe` dit bt709 ×3, SAR 1:1, et `find_boxes` trouve `colr`, `pasp`, `btrt` et des SPS dans les échantillons (NAL de type 7 lus par les longueurs de l'`avcC`).
- [ ] **Étape 2 :** `cargo nextest run -p ma-testkit bmff_edit` et `cargo nextest run -p xtask corpus`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter le module, puis les recettes.
- [ ] **Étape 4 :** `timeout 1800 cargo xtask corpus gen` puis `cargo xtask corpus check`, deux fois (mêmes empreintes), puis `cargo nextest run -p ma-testkit -p xtask` et `cargo nextest run -p ma-open index_guard`. Attendu : vert. Vérifier la place sur le disque.
- [ ] **Étape 5 :** commit `test(ma-testkit): réécrivain de boîtes BMFF, sources propres de M8c`.

### Task 3: ce que déclare un jeu de paramètres (`ma-es`)

**Fichiers :**
- Modifier : `crates/ma-h264/src/lib.rs` et `vui.rs` (`Vui.colour_primaries`, `Vui.transfer_characteristics`), `crates/ma-h265/src/lib.rs` et `vui.rs` (idem)
- Créer : `crates/ma-es/src/decl.rs` ; Modifier : `crates/ma-es/src/lib.rs` (`pub use decl::…`)
- Test : `crates/ma-h264/src/tests.rs`, `crates/ma-h265/src/tests.rs`, `crates/ma-es/tests/decl.rs`
- Exigences couvertes : aucune en propre (mesures des Tâches 5 et 7).

**Interfaces :**
- Consomme : `ma_h264::{Context, Sps, seq_info}`, `ma_h265::{Context, Sps, Vps, seq_info}`, `ma_mpeg2v::seq_info`, `ma_core::{SeqInfo, Ratio}`, `ma_es::units`.
- Produit :
```rust
// ma-h264 et ma-h265 : Vui reçoit
pub colour_primaries: Option<u8>,          // si colour_description_present_flag
pub transfer_characteristics: Option<u8>,
// ma-es
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColourDesc { pub primaries: u8, pub transfer: u8, pub matrix: u8 }
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamDecl {
    pub codec: Codec,
    /// H.264 : profile_idc, constraint_flags (octet), level_idc ; HEVC : general_profile_idc, compatibilité (32 bits), general_level_idc ; MPEG-2 : 0.
    pub profile: u8, pub compat: u32, pub level: u8,
    pub profile_space: Option<u8>, pub tier: Option<bool>,   // HEVC
    pub seq: SeqInfo,                                        // taille rognée, SAR, fréquence (VUI, sinon VPS)
    pub colour: Option<ColourDesc>, pub full_range: Option<bool>,
    /// La fréquence de `seq` se compare à une durée d'échantillon : H.264 fixed_frame_rate_flag et frame_mbs_only ; HEVC !field_seq ; MPEG-2 progressive_sequence.
    pub frame_timing: bool,
}
/// Déclarations du 1er SPS de `units` (NAL sans code de début ; HEVC : le VPS cité est pris s'il y est) ; MPEG-2 : sequence_header puis ses extensions.
pub fn stream_decl(codec: Codec, units: &[&[u8]]) -> Option<StreamDecl>;
/// Champs qui diffèrent entre deux SPS (ou VPS, PPS) de même genre et identifiant, dans l'ordre de `DECL_FIELDS` ;
/// `["bytes"]` si seuls les octets diffèrent ; vide s'ils sont égaux.
pub fn param_diff(codec: Codec, declared: &[u8], measured: &[u8]) -> Vec<&'static str>;
pub const DECL_FIELDS: &[&str] = &["profile_idc", "constraint_flags", "level_idc", "width", "height", "chroma_format_idc",
    "bit_depth_luma", "bit_depth_chroma", "sar", "frame_rate", "colour_primaries", "transfer_characteristics", "matrix_coefficients", "full_range"];
```
- Décidé : lecture par `Context::parse(…, &mut Fast)` comme `ColorTracker` ; les champs ajoutés au `Vui` sont remplis là où `matrix_coefficients` l'est déjà ; aucune règle, aucun message ni aucun index ne change (la garde d'index le prouve).

- [ ] **Étape 1 :** écrire les tests :
  - (ma-h264, ma-h265) `vui_keeps_colour_description` : SPS construit par les assistants de test du crate, `colour_description_present_flag` à 1, primaires 9, transfert 16, matrice 9 ⇒ `Some(9)`, `Some(16)`, `Some(9)` ; sans description ⇒ `None` partout.
  - (ma-es) `h264_decl_from_mp4_decl_sps` : SPS de l'`avcC` de `mp4_decl` (`ma_testkit::bmff::find_boxes`) ⇒ `seq.width == 640`, `seq.height == 360`, `seq.sar` 1:1, `seq.frame_rate` 25/1, `colour == Some(ColourDesc { primaries: 1, transfer: 1, matrix: 1 })`, `full_range == Some(false)`, `frame_timing`, `profile == 100`.
  - `hevc_decl_with_vps` : jeux de l'`hvcC` de `mp4_hevc` ⇒ `tier`, `profile_space`, `level` égaux aux octets de l'`hvcC`, taille du corpus.
  - `mpeg2_decl_from_sequence_header` : 1re séquence de `es_mpeg2` ⇒ taille et fréquence du corpus, `profile == 0`.
  - `param_diff_names_level` : SPS de `mp4_decl` et la même au `level_idc` changé (octet 3 du NAL, sans octet d'émulation) ⇒ `["level_idc"]`.
  - `param_diff_identical_empty`, `param_diff_bytes_only` (un `rbsp_trailing` différent, mêmes champs ⇒ `["bytes"]`).
- [ ] **Étape 2 :** `cargo nextest run -p ma-h264 -p ma-h265 -p ma-es decl vui_keeps`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter.
- [ ] **Étape 4 :** `cargo nextest run -p ma-h264 -p ma-h265 -p ma-es -p ma-open` (dont `index_guard`). Attendu : vert.
- [ ] **Étape 5 :** commit `feat(ma-es): déclarations d'un jeu de paramètres (profil, taille, SAR, couleurs, fréquence)`.

### Task 4: contrôleur déclaré/mesuré, images-clés contre vrais points d'accès

**Fichiers :**
- Créer : `crates/ma-open/src/bmff/declared.rs`
- Modifier : `crates/ma-open/src/bmff/mod.rs`, `bmff/index.rs` (appels au contrôleur : tables, têtes d'échantillons vidéo, fragments, fin), `bmff/media.rs`, `crates/ma-open/src/registry.rs` (`OpenOptions.declared`), `crates/ma-open/src/messages.rs` (les onze `MsgDef` ci-dessous et leur catalogue), `locales/{fr,en}/engine.ftl` (les onze messages), `locales/{fr,en}/ui.ftl` (`report-sub-mp4-declared`)
- Test : `crates/ma-open/tests/bmff_declared_sync.rs`, `crates/ma-engine/tests/bmff_report.rs` (cas ajouté)
- Exigences couvertes : `MP4.DECL.01`.

**Interfaces :**
- Consomme : Tâche 1 (`FlagSource`, `Traf::flag_source`, `SubFamily::Declared`, `BoxTree::node_at`), M8b (`BmffSample`, `Finding`, `to_message`, `ma_es::{AuMeta, RapClass}`, rattachement AU → échantillon de `head.rs`).
- Produit :
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeclaredOptions { pub enabled: bool /* true ; faux : banc seulement (Tâche 10) */, pub bitrate_tolerance_pct: u8 /* 10 */ }
impl Default for DeclaredOptions { … }
// OpenOptions reçoit : pub declared: DeclaredOptions
pub(crate) struct SyncDecl { pub source: ma_bmff::FlagSource, pub offset: u64 }
pub(crate) struct ParamSeen<'a> { pub kind: ma_core::ParamKind, pub id: u8, pub bytes: &'a [u8], pub inserted: bool, pub offset: u64 }
pub(crate) struct DeclaredChecker;
impl DeclaredChecker {
    pub(crate) fn new(tree: &ma_bmff::BoxTree, movie: &ma_bmff::Movie, opts: DeclaredOptions) -> DeclaredChecker;
    /// Nouveau `moov` (init d'une variante, période suivante) : les comparaisons suivantes sont rangées sous `period`.
    pub(crate) fn set_movie(&mut self, tree: &ma_bmff::BoxTree, movie: &ma_bmff::Movie, period: u32);
    /// Échantillon vidéo indexé : `rap` = classe lue dans sa tête ; `None` si la tête n'est pas lue (piste chiffrée).
    pub(crate) fn video_sample(&mut self, track: u32, s: &BmffSample, decl: SyncDecl, rap: Option<ma_es::RapClass>, decode_idx: u32);
    pub(crate) fn param_set(&mut self, track: u32, entry: u32, p: &ParamSeen<'_>);                       // Tâche 5
    /// MP4 non fragmenté : contrôles des tables complètes (Tâches 5 à 7), juste après `check_movie`.
    pub(crate) fn tables(&mut self, samples: &[(u32, &[ma_bmff::Sample])]) -> Vec<(ma_bmff::Finding, Option<u32>)>;
    pub(crate) fn fragment(&mut self, f: &ma_bmff::Fragment);                                            // Tâches 6 et 7
    /// Fin de l'indexation : constats agrégés (un par période, piste, message, field) ; `complete` faux : aucun contrôle d'agrégat d'un fMP4.
    pub(crate) fn finish(&mut self, complete: bool) -> Vec<(ma_bmff::Finding, Option<u32> /* decode_idx */)>;
}
```
- Décidé (messages de M8c, tous famille `Mp4`, sous-famille `Declared` ; paramètres communs `track`, `field`, `declared`, `measured` ; contexte `box` = chemin de la boîte qui déclare, offset = son offset) :

| Message | Gravité | Tâche | `field` | Paramètres en plus |
|---|---|---|---|---|
| `mp4-decl-sync-not-rap` | erreur | 4 | `FlagSource::name` | `sample` (1re), `count`, `nal_type` ; `declared` = « sync », `measured` = type d'image (`I`, `P`, `B`) |
| `mp4-decl-rap-not-sync` | avertissement | 4 | `FlagSource::name` | `sample`, `count` ; `measured` = `IDR`, `CRA`, `BLA` ou `I` |
| `mp4-decl-config-field` | avertissement | 5 | `profile`, `compatibility`, `level`, `tier`, `profile_space` | — |
| `mp4-decl-param-set` | erreur | 5 | un nom de `DECL_FIELDS` ou `bytes` | `kind` (`SPS`, `PPS`, `VPS`), `id`, `count` |
| `mp4-decl-dims` | avertissement | 5 | `width`, `height` (entrée), `display_width`, `display_height` (`tkhd`) | — |
| `mp4-decl-pasp` | avertissement | 5 | `sar` | valeurs « h:v » |
| `mp4-decl-colr` | avertissement | 5 | `colour_primaries`, `transfer_characteristics`, `matrix_coefficients`, `full_range` | — |
| `mp4-decl-duration` | avertissement | 6 | `mvhd`, `mdhd`, `tkhd`, `mehd` | `declared_ticks`, `measured_ticks`, `timescale` ; `declared`/`measured` en ms |
| `mp4-decl-elst-not-on-sample` | avertissement | 6 | `media_time` | `entry` |
| `mp4-decl-bitrate` | avertissement | 7 | `avgBitrate`, `maxBitrate` | `source` (`btrt`, `esds`), `tolerance_pct` ; valeurs en bit/s |
| `mp4-decl-frame-rate` | avertissement | 7 | `frame_rate` | valeurs « num/den » réduites |

  - **Point d'accès** : drapeau synchrone (bit 0 de `BmffSample.flags`) et `rap` ∈ {`None`} ⇒ `sync-not-rap` ; non synchrone et `rap` ∈ {`Idr`, `Cra`, `Bla`, `Intra`} ⇒ `rap-not-sync` ; `Recovery` ne lève rien dans les deux sens. Position : `stss` (non fragmenté ; `stbl` si `stss` est absente), sinon la boîte de `Traf::flag_source`. Compte par (période, piste, message) ; la 1re occurrence garde `sample` et `decode_idx`.
  - Une piste dont `rap` est toujours `None` (chiffrée, codec non lu) n'est jamais jugée sur le flux.
  - `index.rs` appelle `video_sample` là où M8b rattache chaque `AuBoundary` à son échantillon, `tables` après `check_movie`, `fragment` après chaque `FragmentReader::next`, `finish` à la fin de la passe ou à l'arrêt (crochet d'arrêt de M8b), avec `complete` = index complet. Les constats passent par `to_message` et l'écriture par lots de M8b.

- [ ] **Étape 1 :** écrire les tests de `bmff_declared_sync.rs` (chaque cas compte les messages de sous-famille `Declared` de la base après l'indexation) :
  - `stss_cites_p_frame_error` (`covers("MP4.DECL.01")`) : MP4 construit par `es_samples(es_h264)` dont l'échantillon de la 1re image P (type lu par l'index de l'ES) passe à `sync: true` ⇒ un seul `mp4-decl-sync-not-rap`, erreur, `track` 1, `sample` = rang + 1, `count` 1, `field` « stss », `measured` « P », contexte `box` « moov/trak/mdia/minf/stbl/stss », offset de la `stss`, `decode_idx` = rang.
  - `trun_marks_non_idr_sync_error` (`covers("MP4.DECL.01")`) : `fmp4_decl` + `Edit::Set { moof[2]/traf/tfhd, default_sample_flags, 0x0200_0000 }` (si la Tâche 0 dit que la vidéo du fragment 2 a ses drapeaux par défaut dans `tfhd` ; sinon `trex`) ⇒ un `mp4-decl-sync-not-rap`, `field` « tfhd », `count` = échantillons vidéo du fragment 2 − 1, `sample` = 2e échantillon du fragment.
  - `idr_not_marked_warning` (`covers("MP4.DECL.01")`) : `es_samples(es_h264)`, 2e IDR à `sync: false` ⇒ un `mp4-decl-rap-not-sync`, avertissement, `measured` « IDR ».
  - `clean_corpus_no_declared_message` (`covers("MP4.DECL.01")`) : `mp4_h264_aac`, `mp4_hevc`, `mp4_aac_ac3`, `mov_h264`, `fmp4_ref`, `mp4_decl`, `fmp4_decl`, `mp4_intra_refresh`, `mp4_open_gop` ⇒ aucun message `Declared` (liste reprise par les Tâches 5 à 7).
  - `recovery_point_sync_either_way_fine` : `es_samples` de l'ES de `h264_360p_intra_refresh` (extrait par l'index TS), points de reprise sur P marqués puis non marqués ⇒ aucun message.
  - `many_fragments_one_message_with_count` (point d'attention 5) : fMP4 construit de 40 000 fragments d'un échantillon, AU de `es_h264` en boucle, tous synchrones ⇒ exactement un `mp4-decl-sync-not-rap` de `count` = nombre d'AU non point d'accès, et au plus deux lignes `Declared` au rapport.
  - `cancelled_index_rap_counts_only_indexed` (point d'attention 2) : `fmp4_decl` modifié comme ci-dessus, index arrêté après le 1er lot (crochet de M8b) ⇒ `count` ≤ échantillons indexés, aucun message des Tâches 6 et 7.
  - `encrypted_track_no_stream_checks` (point d'attention 4) : `mp4_cenc` ⇒ aucun message `Declared`.
  - (ma-engine) `declared_row_in_report` (`covers("MP4.DECL.01")`) : le fichier de `stss_cites_p_frame_error` ouvert par le moteur ; ligne `family: Mp4`, `sub_family: "Declared"`, `box_pos.path == "moov/trak/mdia/minf/stbl/stss"`, `decode_idx` présent.
  - `catalog_complete` de `ma-open` reste vert (onze messages, FR et EN).
- [ ] **Étape 2 :** `cargo nextest run -p ma-open bmff_declared_sync`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter (squelette entier du contrôleur, contrôle des points d'accès, branchements dans `index.rs`, messages et textes FR/EN des onze messages).
- [ ] **Étape 4 :** `cargo nextest run -p ma-open -p ma-engine` (dont `index_guard`). Attendu : vert.
- [ ] **Étape 5 :** commit `feat(ma-open): contrôles MP4 déclaré/mesuré, images-clés contre vrais points d'accès`.

### Task 5: configuration, dimensions, aspect et couleurs contre le flux

**Fichiers :**
- Modifier : `crates/ma-open/src/bmff/declared.rs` (`param_set`, contrôles de configuration et d'image), `bmff/index.rs` (événements de jeux du découpeur ⇒ `param_set` avec `inserted`)
- Test : `crates/ma-open/tests/bmff_declared_params.rs`
- Exigences couvertes : `MP4.DECL.02`, `MP4.DECL.03`.

**Interfaces :**
- Consomme : Tâche 1 (`VisualInfo`, `Colr`, `HevcConfig.compat`, `DeclOffsets`), Tâche 3 (`stream_decl`, `param_diff`, `StreamDecl`), Tâche 4 (`ParamSeen`, `DeclaredChecker`).
- Décidé :
  - **SPS de référence d'une entrée d'échantillon** : le 1er SPS de sa configuration (`avcC`/`hvcC`, VPS cité compris) ; s'il n'y en a pas (`avc3`/`hev1` vides), le 1er SPS du flux vu pour un échantillon de cette entrée ; MPEG-2 : le 1er `sequence_header` du flux. `stream_decl` de ce SPS sert aux contrôles d'en-tête, d'image (ici) et de fréquence (Tâche 7) ; ils tournent dès qu'il est connu (au `moov` dans le cas courant).
  - **En-tête de configuration** (`mp4-decl-config-field`, boîte `avcC`/`hvcC`) : `avcC` `AVCProfileIndication`, `profile_compatibility`, `AVCLevelIndication` contre `profile`, `compat`, `level` du SPS de référence ; `hvcC` `general_profile_space`, `general_tier_flag`, `general_profile_idc`, compatibilité, `general_level_idc`.
  - **Jeux du flux** (`mp4-decl-param-set`) : un jeu **du flux** (`inserted == false`) de même genre et identifiant qu'un jeu de la configuration et d'octets différents ⇒ un message par champ de `param_diff` ; la mémoire garde l'empreinte des derniers octets jugés par (entrée, genre, identifiant) : un jeu répété identique ne se relit pas. Position : la boîte de configuration ; `sample` et `decode_idx` de la 1re occurrence.
  - **Image** : entrée visuelle `width`/`height` contre `seq.width`/`seq.height` (`mp4-decl-dims`, boîte de l'entrée) ; `tkhd` (16.16) contre taille d'affichage `seq.width × sar_n / sar_d` (SAR de `pasp` si présent, sinon du VUI, sinon 1:1) et `seq.height`, écart > 1 pixel (`display_width`, `display_height`, boîte `tkhd`) ; `pasp` contre `seq.sar` par produits croisés (`mp4-decl-pasp`) ; `colr` `nclx`/`nclc` contre `colour` et `full_range` (`mp4-decl-colr`). Comparés seulement si les deux côtés existent.
  - Clé de période : après `set_movie`, les configurations et SPS de référence sont ceux du nouvel init.

- [ ] **Étape 1 :** écrire les tests (un fichier fautif par cas, qui lève exactement son message `Declared`, avec les deux valeurs) :
  - `avcc_level_31_vs_sps_40` (`covers("MP4.DECL.02")`) : `es_samples(es_h264)` sans jeux dans le flux, `avcC` dont l'en-tête dit 31 et dont le SPS a `level_idc` 40 (octet 3 du NAL) ⇒ `mp4-decl-config-field`, `field` « level », `declared` 31, `measured` 40, boîte `…/stsd/avc1/avcC`.
  - `identical_sps_no_message` (`covers("MP4.DECL.02")`) : `mp4_decl` (SPS répétés dans le flux, identiques) ⇒ aucun message.
  - `inband_sps_differs_lists_fields` (`covers("MP4.DECL.02")`) : `mp4_decl` + `Edit::Bytes` sur le `level_idc` du SPS de l'`avcC` et `Edit::Set { avcC, level }` à la même valeur ⇒ `mp4-decl-param-set`, `field` « level_idc », `kind` « SPS », `count` = nombre de SPS du flux (un par IDR), aucun `config-field`.
  - `hvcc_tier_level_mismatch` (`covers("MP4.DECL.02")`) : `mp4_hevc` + `Edit::Set { hvcC, level, level + 3 }` ⇒ `field` « level ».
  - `init_change_rekeys_config_comparison` (point d'attention 1) : `HlsFixture` fMP4 à `map_change_at: Some(3)` dont le 2e init a un SPS différent (autre taille) ⇒ aucun message `Declared`.
  - (`covers("MP4.DECL.03")`) sur `mp4_decl` modifié par `Edit::Set` : `entry_width_mismatch` (`width` + 16 ⇒ `declared` 656, `measured` 640), `entry_height_mismatch`, `tkhd_display_size_mismatch` (`tkhd` `width` + 100 ⇒ `display_width`), `pasp_vs_vui_sar` (`pasp` 4:3 ⇒ `declared` « 4:3 », `measured` « 1:1 »), `colr_primaries_mismatch` (9), `colr_transfer_mismatch` (16), `colr_matrix_mismatch` (9), `colr_full_range_mismatch`.
  - `colr_or_vui_absent_no_message` (`covers("MP4.DECL.03")`) : `colr` retiré (`Edit::Remove`) ⇒ rien ; `mp4_h264_aac` (selon que son VUI a une description de couleur) ⇒ rien.
  - `mpeg2_entry_dims_vs_sequence_header` (`covers("MP4.DECL.03")`) : `es_mpeg2` en `mp4v` construit, `width` faux ⇒ `mp4-decl-dims`.
  - `clean_corpus_no_declared_message` reste vert.
- [ ] **Étape 2 :** `cargo nextest run -p ma-open bmff_declared_params`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter.
- [ ] **Étape 4 :** `cargo nextest run -p ma-open`. Attendu : vert.
- [ ] **Étape 5 :** commit `feat(ma-open): avcC/hvcC, dimensions, pasp et colr contre le flux`.

### Task 6: durées et liste d'édition contre les échantillons

**Fichiers :**
- Modifier : `crates/ma-open/src/bmff/declared.rs` (durées, `elst`)
- Test : `crates/ma-open/tests/bmff_declared_durations.rs`
- Exigences couvertes : `MP4.DECL.04`.

**Interfaces :**
- Consomme : Tâche 4 (`tables`, `fragment`, `finish`), M8b (`Track.{media_duration, tkhd_duration, edits, timescale}`, `Movie.{timescale, duration}`, `MovieExtends.fragment_duration`).
- Décidé :
  - **Image de la piste** `f` (timescale `t_f` de la piste) : durée d'échantillon la plus fréquente (vidéo : une image ; audio : une trame).
  - **Mesures** (non fragmenté, à `tables`) : `mdhd` ⇐ Σ durées des échantillons ; `tkhd` ⇐ Σ durées des entrées d'`elst` (timescale du film) s'il y a une liste, sinon `mdhd` mesuré ramené au timescale du film ; `mvhd` ⇐ max des `tkhd` mesurés, avec l'image de la piste qui le donne. fMP4 **local** (à `finish`, index complet seulement) : `mehd` ⇐ max sur les pistes de Σ durées (`moov` + fragments), ramené au timescale du film ; `mvhd`, `mdhd`, `tkhd` d'un `moov` fragmenté ne sont pas jugés ; rien pour une variante.
  - **Seuil**, exact en `i128` : divergence si `|d·t_m − m·t_d| · t_f > f · t_d · t_m` (`d`, `t_d` déclaré ; `m`, `t_m` mesuré). Une durée déclarée de tous les bits à 1 (inconnue) n'est pas jugée. `declared`/`measured` en ms arrondies, ticks et `timescale` du déclaré en paramètres.
  - **`elst`** : pistes **vidéo** seulement, chaque entrée non vide doit avoir `media_time` égal à l'instant de composition (`dts + cts_offset`) d'un échantillon ; fMP4 : suivi au fil des fragments (ensemble des `media_time` encore cherchés), jugé à `finish` si l'index est complet. Position : la boîte `elst`, paramètre `entry`.

- [ ] **Étape 1 :** écrire les tests (`covers("MP4.DECL.04")` sauf mention ; fichiers `mp4_h264_aac` ou `mp4_decl` modifiés par `Edit`, `f` lu dans le `stts` du fichier) :
  - `mdhd_beyond_one_frame` (vidéo, `mdhd.duration + 2f` ⇒ `field` « mdhd », `declared_ticks`, `measured_ticks` exacts) ; `mdhd_exactly_one_frame_ok` (`+ f` ⇒ rien) ; `mdhd_below_one_frame_ok` (`+ f − 1` ⇒ rien).
  - `audio_mdhd_beyond_one_aac_frame` : piste AAC à 48 kHz, `+ 1 025` ⇒ message ; `+ 1 024` ⇒ rien.
  - `tkhd_duration_mismatch` (+ 1 s), `mvhd_duration_mismatch` (+ 1 s).
  - `mehd_vs_fragments` : `fmp4_decl` + `mehd` (`Edit::Insert` dans `moov/mvex` s'il manque, sinon `Set`) à la durée + 5 s ⇒ `field` « mehd » ; à la durée exacte ⇒ rien.
  - `fragmented_moov_durations_not_checked` : `fmp4_decl` avec `mvhd.duration` changé ⇒ rien.
  - `elst_not_on_sample` : `Edit::Entry { elst, 0, media_time, +1 }` sur la vidéo ⇒ `mp4-decl-elst-not-on-sample`, `entry` 0.
  - `aac_priming_edit_not_flagged` (point d'attention 3) : `elst` audio à `media_time` 2 112 ⇒ rien.
  - `cancelled_fmp4_index_no_duration_findings` (point d'attention 2) : `mehd` faux, index arrêté après le 1er lot ⇒ rien.
  - `clean_corpus_no_declared_message` reste vert.
- [ ] **Étape 2 :** `cargo nextest run -p ma-open bmff_declared_durations`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter.
- [ ] **Étape 4 :** `cargo nextest run -p ma-open`. Attendu : vert.
- [ ] **Étape 5 :** commit `feat(ma-open): durées déclarées et liste d'édition contre les échantillons`.

### Task 7: débits et fréquence d'images, réglage de tolérance

**Fichiers :**
- Modifier : `crates/ma-open/src/bmff/declared.rs` (débits, fenêtre glissante, fréquence)
- Modifier : `crates/ma-engine/src/api/settings.rs` (`Mp4Settings`, `Settings.mp4`), `crates/ma-engine/src/settings.rs` (lecture, écriture, bornes : clé `mp4.bitrate_tolerance_pct`), `crates/ma-engine/src/engine.rs` (`OpenOptions.declared` d'après les réglages, à chaque ouverture), `contract/` (régénéré)
- Test : `crates/ma-open/tests/bmff_declared_rates.rs`, tests du module `declared.rs`, `crates/ma-engine/tests/settings.rs` (ou le fichier de tests de réglages existant)
- Exigences couvertes : `MP4.DECL.05`.

**Interfaces :**
- Consomme : Tâche 1 (`Btrt`, `esds_rates`), Tâche 3 (`StreamDecl.seq.frame_rate`, `frame_timing`), Tâche 4 (`DeclaredOptions`).
- Produit :
```rust
// ma-open, declared.rs
/// Débit max sur fenêtres glissantes d'une seconde : max sur k de Σ 8·taille_j pour dts_k − T < dts_j ≤ dts_k (T = timescale) ; mémoire bornée aux échantillons d'une fenêtre.
pub(crate) struct SlidingMax;
impl SlidingMax { pub(crate) fn new(timescale: u32) -> SlidingMax; pub(crate) fn push(&mut self, dts: u64, size: u32); pub(crate) fn max_bps(&self) -> u64; }
// ma-engine, API (ajout optionnel)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct Mp4Settings { /// Tolérance des débits déclarés (btrt, esds), en % ; 1 à 100 ; lue à l'ouverture.
                         pub bitrate_tolerance_pct: u8 /* 10 */ }
// Settings reçoit : #[serde(default)] #[ts(optional = nullable)] pub mp4: Option<Mp4Settings>   (None : valeurs par défaut)
```
- Décidé :
  - **Débit moyen** mesuré = Σ 8·taille × timescale / Σ durées (`u128`) ; divergence si `|déclaré − mesuré| × 100 > tolérance × mesuré`. **Débit max** : divergence si `mesuré_max × 100 > déclaré_max × (100 + tolérance)` (un max déclaré trop haut n'est pas une faute). Déclaré nul ⇒ non jugé. Sources : `btrt` puis `esds` (deux messages possibles, `source` les distingue). Non fragmenté : à `tables` ; fMP4 : alimenté par `fragment`, jugé à `finish` si l'index est complet. Paramètre `tolerance_pct` = tolérance **en vigueur à l'ouverture** (la doc du réglage le dit, comme `ott.align_tolerance_ms` de M8a).
  - **Fréquence** : seulement si `frame_timing` et `seq.frame_rate` existent, et si les durées vidéo sont constantes (toutes égales sauf la dernière). Divergence si `timescale × den ≠ delta × num` (`u128`). Position : boîte de configuration (ou entrée MPEG-2) ; valeurs « num/den » réduites.
  - SETTINGS_VERSION inchangé (section optionnelle).

- [ ] **Étape 1 :** écrire les tests :
  - (module) `sliding_max_one_second_exact` : 300 tailles pseudo-aléatoires (graine fixe), durées variables ⇒ `max_bps` égal à la force brute sur la même définition ; `sliding_window_bounded` (capacité ≤ échantillons d'une seconde + 1).
  - `btrt_half_measured_bitrate` (`covers("MP4.DECL.05")`) : `mp4_decl` + `Edit::Set { btrt, avg_bitrate, mesuré / 2 }` (mesuré calculé dans le test d'après `ma_bmff::samples`) ⇒ `mp4-decl-bitrate`, `field` « avgBitrate », `source` « btrt », `declared` et `measured` exacts, `tolerance_pct` 10.
  - `within_tolerance_no_message` (`covers("MP4.DECL.05")`) : `avg_bitrate` = mesuré × 1,09 ⇒ rien.
  - `tolerance_option_applied` (`covers("MP4.DECL.05")`) : mesuré × 1,07 avec `bitrate_tolerance_pct` 5 ⇒ message, `tolerance_pct` 5.
  - `esds_max_below_sliding_max` : `esds` `max_bitrate` = max mesuré / 4 ⇒ `field` « maxBitrate », `source` « esds ».
  - `zero_declared_means_unknown` : `avg_bitrate` 0 ⇒ rien.
  - `frame_rate_vui_vs_stts` (`covers("MP4.DECL.05")`) : `mp4_decl`, `stts` vidéo réécrit à une durée de 30 i/s (`Edit::Table`) ⇒ `mp4-decl-frame-rate`, `declared` « 25/1 », `measured` « 30/1 » (les messages de durée éventuels ne sont pas vérifiés ici).
  - `variable_stts_no_frame_rate_check` : deux durées alternées ⇒ pas de `frame-rate`.
  - `cancelled_fmp4_no_bitrate_findings` (point d'attention 2) : `fmp4_decl` à `btrt` faux, index arrêté après le 1er lot ⇒ rien.
  - (ma-engine) `mp4_settings_default_and_bounds` (`covers("MP4.DECL.05")`) : `Settings.mp4 == None` ⇒ tolérance 10 dans `OpenOptions.declared` ; 0 ramené à 1, 200 à 100 ; une valeur réglée vaut pour l'ouverture suivante ; aller-retour TOML.
  - `clean_corpus_no_declared_message` reste vert (un écart sur un fichier propre se diagnostique avant tout réglage de seuil : noter le cas dans le journal et le dire au contrôleur).
- [ ] **Étape 2 :** `cargo nextest run -p ma-open bmff_declared_rates declared` et `cargo nextest run -p ma-engine mp4_settings`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter.
- [ ] **Étape 4 :** `MA_BLESS=1 cargo nextest run -p ma-engine contract`, `git diff contract/v1-names.txt` (ajouts seulement), puis `cargo nextest run -p ma-open -p ma-engine`. Attendu : vert.
- [ ] **Étape 5 :** commit `feat: débits et fréquence déclarés contre mesurés, tolérance réglable`.

### Task 8: interface, réglage de tolérance et sous-famille du rapport

**Fichiers :** `app/src/components/SettingsDialog/{OttSection.tsx, model.ts, SettingsDialog.test.tsx, model.test.ts}`, `app/src/components/ReportTable/` (test de la sous-famille, seulement si le filtre ne lit pas déjà les clés `report-sub-mp4-*` de façon générique), `locales/{fr,en}/ui.ftl`
- Exigences couvertes : `MP4.DECL.05` (réglage). Tests Vitest (jsdom).

**Interfaces :**
- Consomme : `Settings.mp4`, `Mp4Settings` (Tâche 7, contrat régénéré), `report-sub-mp4-declared` (Tâche 4).
- Décidé : dans la section OTT de M8a, un intertitre « MP4 » et un champ numérique « Tolérance des débits déclarés » / « Declared bitrate tolerance » (%, 1 à 100, défaut 10), infobulle « S'applique à la prochaine ouverture d'un MP4 » / « Applies when an MP4 is next opened » ; `NumField` reçoit `"bitrate_tolerance_pct"`. Clés `settings-mp4-heading`, `settings-mp4-bitrate-tolerance`, `settings-mp4-bitrate-tolerance-tip`, FR et EN. Thèmes sombre et clair par les classes existantes de la section ; focus unique inchangé.

- [ ] **Étape 1 :** écrire les tests Vitest :
  - Le champ montre 10 quand `settings.mp4` est absent ; une saisie de 5 enregistre `{ mp4: { bitrate_tolerance_pct: 5 } }` ; 0 et 101 sont refusés comme les autres champs bornés (`covers("MP4.DECL.05")`).
  - Le champ marqué « modifié » suit `overridden.ts` comme les autres.
  - Le rapport propose et applique le filtre de sous-famille « Déclaré/mesuré » de la famille MP4 (`Declared`), en FR et en EN (garde de libellé, sans ID d'exigence).
- [ ] **Étape 2 :** `npm run test:unit -- SettingsDialog ReportTable`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter.
- [ ] **Étape 4 :** `npm run test:unit`, le type, le lint et `i18n.test.tsx`. Attendu : vert.
- [ ] **Étape 5 :** commit `feat(app): réglage de tolérance des débits MP4, sous-famille déclaré/mesuré`.

### Task 9: injecteur de défauts MP4 (`cargo xtask corpus gen`)

**Fichiers :**
- Modifier : `xtask/src/corpus.rs` (entrées `mp4_injected` : lecture de `[[file.mp4_edit]]`, application par `ma_testkit::bmff_edit::apply` à la source, copie des entrées multi-fichiers), `corpus/manifest.toml` (recettes et attentes), `crates/ma-testkit/src/corpus.rs` (`Mp4Expect`, lecture), `app/tests/bridge/manifest.ts` (champs tolérés), nombre d'entrées (78 → 78 + le nombre de recettes)
- Créer : `crates/ma-open/tests/mp4_injected.rs`
- Exigences couvertes : `MP4.DECL.06` ; au niveau du corpus, `MP4.CHECK.02` à `MP4.CHECK.07`.

**Interfaces :**
- Consomme : Tâche 2 (`Edit`, `BoxSel`, `apply`), Tâches 4 à 7 (messages), M8b (messages `MP4.CHECK.*`, `ma_bmff::MESSAGES`, `ott::open_variant`).
- Produit (manifeste) :
```toml
[[file]]                                # copie des champs codec/size/fps/… de la source
name = "mp4x_stss_p"
file = "mp4x_stss_p.mp4"
derived_from = "mp4_decl"               # nom d'entrée ; multi-fichiers : `mp4_target = "v0/seg_3.m4s"` désigne le fichier modifié
features = ["bmff", "mp4_injected"]
[[file.mp4_edit]]                       # op = set | entry | table | remove | duplicate | insert | bytes | set_size | truncate | append
op = "entry"
box = "moov/trak/mdia/minf/stbl/stss"
entry = 1
column = "sample"
value = 13
[[file.mp4_expect]]                     # liste EXHAUSTIVE des messages de famille Mp4 attendus
id = "mp4-decl-sync-not-rap"
track = 1
count = 1
```
```rust
// ma-testkit
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)] #[serde(deny_unknown_fields)]
pub struct Mp4Expect { pub id: String, pub track: Option<u32>, pub field: Option<String>, pub count: Option<u64>, pub sample: Option<u64>, pub fragment: Option<u32> }
// Entry reçoit : mp4_target: Option<String>, mp4_edit: Vec<Mp4EditSpec>, mp4_expect: Vec<Mp4Expect>
```
- Décidé :
  - L'empreinte de chaque fichier construit est portée par le champ de M8b (Tâche 0) et vérifiée par `corpus check` ; une source dont l'empreinte change fait échouer la génération (« source modifiée : mettre à jour le manifeste »), comme l'injecteur TS de M3.
  - `mp4_expect` est relevé à l'écriture de la recette (conséquences comprises) et justifié par un commentaire TOML d'une ligne quand il compte plus d'un message.
  - Contrôles sans cas de corpus (`NOT_INJECTED`, liste du test) : aucun, sauf `mp4-box-limit` si la Tâche 0 a montré qu'une `udta` dans une `udta` n'est pas descendue (raison écrite dans la liste). Les messages qui ne sont pas des contrôles (`mp4-codec-unsupported`, `mp4-no-video`, `mp4-too-many-fragments`, `mp4-encrypted`, `mp4-fragment-no-init`, `mp4-init-incompatible`) sont hors du compte.
  - **Recettes** (sources : D = `mp4_decl`, F = `fmp4_decl`, A = `mp4_h264_aac`, H = `mp4_hevc`, E = `fmp4_emsg`, C = variante 0 de `hls_cmaf`, playlist, init et segments copiés, `mp4_target` = segment 3) ; « n » = valeur relevée sur la source à l'écriture :

| Recette | Src | Modification | Message principal attendu |
|---|---|---|---|
| `mp4x_stss_p` | D | `entry` `stss`[1] := n° d'un échantillon P | `mp4-decl-sync-not-rap` |
| `mp4x_stss_drop_idr` | D | `table` `stss` sans sa 2e entrée | `mp4-decl-rap-not-sync` |
| `mp4x_tfhd_all_sync` | F | `set` `moof[2]/traf/tfhd` `default_sample_flags` := 0x02000000 | `mp4-decl-sync-not-rap` |
| `mp4x_avcc_level` | D | `set` `avcC` `level` := 31 (ou 40 si D est en 3.1) | `mp4-decl-config-field` |
| `mp4x_inband_sps` | D | `bytes` `level_idc` du SPS de l'`avcC` et `set` `avcC` `level`, même valeur | `mp4-decl-param-set` |
| `mp4x_hvcc_level` | H | `set` `hvcC` `level` := n + 3 | `mp4-decl-config-field` |
| `mp4x_entry_width`, `mp4x_entry_height` | D | `set` `avc1` `width`/`height` + 16 | `mp4-decl-dims` |
| `mp4x_tkhd_size` | D | `set` `tkhd` `width` + 100 | `mp4-decl-dims` |
| `mp4x_pasp` | D | `set` `pasp` 4:3 | `mp4-decl-pasp` |
| `mp4x_colr_primaries`, `_transfer`, `_matrix`, `_range` | D | `set` `colr` 9, 16, 9, plage pleine | `mp4-decl-colr` (×4 recettes) |
| `mp4x_mdhd_duration` | D | `set` `mdhd` vidéo `duration` + 3 images | `mp4-decl-duration` |
| `mp4x_audio_mdhd` | D | `set` `mdhd` audio `duration` + 3 trames | `mp4-decl-duration` |
| `mp4x_tkhd_duration`, `mp4x_mvhd_duration` | D | `set` `duration` + 1 s | `mp4-decl-duration` |
| `mp4x_mehd` | F | `set` (ou `insert` dans `mvex`) `mehd` := durée + 5 s | `mp4-decl-duration` |
| `mp4x_elst_off` | D | `entry` `elst`[0] vidéo `media_time` + 1 | `mp4-decl-elst-not-on-sample` |
| `mp4x_btrt_half` | D | `set` `btrt` `avg_bitrate` := n / 2 | `mp4-decl-bitrate` |
| `mp4x_esds_max` | D | `set` `esds` `max_bitrate` := n / 4 | `mp4-decl-bitrate` |
| `mp4x_frame_rate` | D | `table` `stts` vidéo à 30 i/s, `mdhd`, `tkhd`, `elst`, `mvhd` recalés | `mp4-decl-frame-rate` |
| `mp4x_box_truncated` | D | `truncate` 4 096 octets avant la fin | `mp4-box-truncated` |
| `mp4x_box_overflow` | D | `set_size` dernière fille de `moov/trak[0]` + 64 | `mp4-box-overflow` |
| `mp4x_box_size_invalid` | D | `set_size` `moov/udta` (ou une `free` insérée) := 4 | `mp4-box-size-invalid` |
| `mp4x_box_limit` | D | `insert` dans `moov` de 17 `udta` imbriquées | `mp4-box-limit` |
| `mp4x_box_missing` | D | `remove` `moov/trak[1]/mdia/minf/stbl/stco` | `mp4-box-missing` |
| `mp4x_box_duplicate` | D | `duplicate` `moov/mvhd` | `mp4-box-duplicate` |
| `mp4x_box_version` | D | `set` `mvhd` `version` := 3 | `mp4-box-version-unknown` |
| `mp4x_box_flags` | D | `set` `flags` de la boîte du test `unknown_flags` de M8b | `mp4-box-flags-unknown` |
| `mp4x_count_mismatch` | D | `set` `stsz` `sample_count` − 1 | `mp4-sample-count-mismatch` |
| `mp4x_sample_out_of_file` | D | `entry` dernier `stco` := taille du fichier + 1 000 | `mp4-sample-out-of-file` |
| `mp4x_sample_outside_mdat` | D | `entry` `stco`[0] audio := offset du `moov` | `mp4-sample-outside-mdat` |
| `mp4x_sample_overlap` | D | `entry` `stco`[1] audio := `stco`[1] vidéo | `mp4-sample-overlap` |
| `mp4x_stss_out_of_range` | D | `entry` dernière `stss` := échantillons + 5 | `mp4-stss-out-of-range` |
| `mp4x_dts_not_increasing` | D | `table` `stts` vidéo [[10, d], [1, 0], [reste, d]] | `mp4-dts-not-increasing` |
| `mp4x_negative_pts` | D | `remove` `edts` vidéo, `table` `ctts` (version 1) au 1er décalage négatif | `mp4-negative-pts` |
| `mp4x_elst_beyond`, `mp4x_elst_rate`, `mp4x_elst_partial` | D | `entry` `elst` durée × 2 ; `rate` := 2·65 536 ; `table` à deux entrées normales | `mp4-elst-beyond-track`, `-rate-unsupported`, `-partial` |
| `mp4x_mfhd` | F | `set` `moof[3]/mfhd` `sequence` := 1 | `mp4-mfhd-not-increasing` |
| `mp4x_tfdt_gap` | F | `set` `moof[3]/traf/tfdt` + 5 images | `mp4-tfdt-gap` |
| `mp4x_trun_outside` | F | `set` `moof[2]/traf/trun` `data_offset` + 1 000 000 | `mp4-trun-outside-mdat` |
| `mp4x_tfhd_unknown` | F | `set` `moof[2]/traf[1]/tfhd` `track_id` := 9 | `mp4-tfhd-unknown-track` |
| `mp4x_sidx_size`, `_duration`, `_sap` | F | `entry` `sidx`[2] `size` + 8, `duration` + 1 000, `sap` := 0 | `mp4-sidx-mismatch` (`field`) |
| `mp4x_cmaf_tracks` | F | `insert` `cmfc` dans les marques (`set_compatible_brand`) | `mp4-cmaf-multiple-tracks` |
| `mp4x_cmaf_fragments` | C | `append` du `moof`+`mdat` du segment 4 au segment 3 | `mp4-cmaf-multiple-fragments` |
| `mp4x_cmaf_not_sap` | C | `set` `trun` `first_sample_flags` non synchrone | `mp4-cmaf-not-sap` |
| `mp4x_cmaf_tfdt` | C | `remove` `moof/traf/tfdt` | `mp4-cmaf-tfdt-missing` |
| `mp4x_cmaf_init_samples` | C (init) | `table` `stts`/`stsz`/`stsc`/`stco` d'un échantillon dans l'init | `mp4-cmaf-init-has-samples` |
| `mp4x_cmaf_emsg_after_moof` | C | `insert` après `moof` d'une copie de l'`emsg` du segment | `mp4-cmaf-emsg-after-moof` |
| `mp4x_emsg_version` | E | `set` `emsg[0]` `version` := 2 | `mp4-emsg-version-unknown` |
| `mp4x_emsg_scheme` | E | `bytes` 1er octet du schéma de `emsg[0]` := 0 | `mp4-emsg-scheme-empty` |
| `mp4x_emsg_timescale` | E | `set` `emsg[0]` `timescale` := 0 | `mp4-emsg-timescale-zero` |
| `mp4x_emsg_misplaced` | C | `insert` après `moof` d'un `emsg` v1 (`BoxBuf`) | `mp4-emsg-misplaced` |
| `mp4x_emsg_conflict` | E | `duplicate` `emsg[0]` puis `bytes` sur les données de la copie | `mp4-emsg-conflict` |

- [ ] **Étape 1 :** écrire les tests :
  - (xtask) `mp4_recipes_parse` : toutes les recettes se lisent et désignent des boîtes de leur source (`BoxSel::parse`, `field_names`).
  - (xtask) `mp4_injection_byte_identical` (`covers("MP4.DECL.06")`) : chaque recette appliquée deux fois à la source générée donne les mêmes octets, d'empreinte égale à celle du manifeste.
  - (ma-open) `every_mp4_check_has_injected_case` (`covers("MP4.DECL.06")`) : chaque `MsgDef` `mp4-*` de `ma_bmff::MESSAGES` et des messages `mp4-*` de `ma-open` (moins les non-contrôles et `NOT_INJECTED`) apparaît dans au moins un `mp4_expect`.
  - (ma-open) `injected_files_raise_exactly_expected` (`covers("MP4.DECL.06", "MP4.CHECK.02", "MP4.CHECK.03", "MP4.CHECK.04", "MP4.CHECK.05", "MP4.CHECK.06", "MP4.CHECK.07")`) : chaque entrée `mp4_injected` ouverte (fichier par `Registry::open` ; variante par `ott::open_variant`), index complet, délai borné par fichier ; l'ensemble des messages de famille `Mp4` égale `mp4_expect` (id, et `track`, `field`, `count`, `sample`, `fragment` quand ils sont donnés) ; les sources D, F, A, H, E, C n'en lèvent aucun.
- [ ] **Étape 2 :** `cargo nextest run -p xtask mp4_` et `cargo nextest run -p ma-open mp4_injected`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter la lecture et l'application, écrire les recettes et leurs attentes.
- [ ] **Étape 4 :** `timeout 1800 cargo xtask corpus gen`, `cargo xtask corpus check` deux fois (mêmes empreintes), puis `cargo nextest run -p xtask -p ma-testkit -p ma-open`. Attendu : vert. Relever la place prise par les fichiers `mp4x_*` (attendu : quelques dizaines de Mo) ; vérifier la place sur le disque.
- [ ] **Étape 5 :** commit `test(corpus): injecteur de défauts MP4, un cas par contrôle MP4.CHECK et MP4.DECL`.

### Task 10: mesures, documentation, paquets, exigences

**Fichiers :**
- Créer : `docs/19-mesures-m8c.md`
- Modifier : `crates/ma-engine/examples/session_bench.rs` (`--no-declared`, feature `bench` : `DeclaredOptions.enabled = false`), `crates/ma-engine/src/engine.rs` (crochet de la feature `bench`, comme `--nav-cache-frames`), `docs/05-feuille-de-route-mvp.md` (M8c fait), `requirements/m8/mp4.yaml` (statuts `MP4.DECL.*`)
- Exigences couvertes : aucune nouvelle (mesures et clôture).

- [ ] **Étape 1 : mesures** (méthode de `docs/17-mesures-m8-0.md` §1 : 3 exécutions entrelacées avec et sans contrôles, médiane, charge à 1 min relevée avant chaque paire, jamais de reprise pour cause de charge ; `timeout` sur chaque exécution) :
  - `session_bench --index-only --file mp4_long.mp4` avec et sans `--no-declared` : `index_ms`, `VmHWM`.
  - Idem sur un fMP4 long fait dans le dossier du banc (`mp4_long` en `-c copy -movflags frag_keyframe+empty_moov+default_base_moof`, supprimé à la fin).
  - Cible proposée : surcoût médian ≤ 5 % de `index_ms`, et `PERF.MP4.OPEN.01` toujours tenu (`index_ms` du MP4 < 10 % de celui de `ts_cbr25_loop`). Au-delà : le consigner et le dire au porteur, sans relâcher de contrôle.
  - Résultats, conditions et charge dans `docs/19-mesures-m8c.md`.
- [ ] **Étape 2 : paquets.** `packaging/ci/docker-trial.sh` pour 22.04, 24.04, 26.04 et Fedora 44, sous la garde de charge de la machine partagée. Attendu : les quatre paquets se construisent, `media-analyzer --version` tourne dans chaque conteneur.
- [ ] **Étape 3 :**
  - Passer à `implemented` les `MP4.DECL.*` que `cargo xtask trace` voit couvertes, et seulement elles.
  - `cargo xtask ci`, puis `cargo xtask trace`. Attendu : vert.
  - Mettre à jour 05 ; vérifier la place sur le disque, purger les dossiers de bancs.
- [ ] **Étape 4 :** commit `docs(m8c): mesures du surcoût des contrôles déclaré/mesuré, exigences`.
- [ ] **Étape 5 :**
  - Revue finale de la branche (superpowers:requesting-code-review).
  - Compte rendu au porteur.
  - **Pas de fusion ni de poussée** sans son accord.

---

## Auto-revue

- **Couverture des exigences M8c** : `MP4.DECL.01` (T4 ; corpus T9), `DECL.02` (T5), `DECL.03` (T5), `DECL.04` (T6), `DECL.05` (T7, T8), `DECL.06` (T2 outil, T9). Spec §4 « M8c » : images-clés (T4), `avcC`/`hvcC` (T5), `tkhd`/`pasp`/`colr` (T5), durées et `elst` (T6), débit et fréquence (T7), injecteur dans `xtask` (T9). §3.5 « Rapport : famille MP4 » : sous-famille `Declared` (T4, T8). §8 « corpus » et « délai borné » : T2, T9, T10. M8d : clé `(période, piste)` et `set_movie` (C8).
- **Cohérence des types** : `FlagSource` (T1) ⇒ `SyncDecl` (T4) ; `StreamDecl`/`param_diff`/`DECL_FIELDS` (T3) ⇒ `mp4-decl-param-set.field` (T5) ; `DeclaredOptions` (T4) rempli par `Mp4Settings` (T7) et `--no-declared` (T10) ; `Edit`/`BoxSel` (T2) ⇒ tests T4 à T7 et `mp4_edit` (T9) ; `Mp4Expect` (T9) lu par `ma-testkit` et le test de `ma-open`.
- **Points d'attention** : chacun a son test (T4 ×3, T5, T6, T7).
- **Proportion** : 11 tâches ; signatures, valeurs et tests, aucun corps de fonction ; les deux formules non déterminées par les signatures (seuil de durée, fenêtre glissante) sont écrites en une ligne.
