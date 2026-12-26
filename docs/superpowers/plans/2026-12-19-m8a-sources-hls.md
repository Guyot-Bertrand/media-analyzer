# M8a — Sources réseau et HLS sur TS : plan de mise en œuvre

> **Pour les agents d'exécution :** SOUS-COMPÉTENCE REQUISE : superpowers:subagent-driven-development (recommandé) ou superpowers:executing-plans, tâche par tâche. Les étapes se cochent (`- [ ]`).

**Objectif :** ouvrir une playlist HLS sur TS par URL HTTP(S), sur un partage monté ou en local ; contrôler ses manifestes ; reconstituer les segments non listés d'une fenêtre de direct ; analyser une variante choisie avec les vues du TS, plus sa table des segments, ses événements, l'onglet Segments et la vue Manifeste.

**Architecture :** approche A enrichie de la spec. Une variante est une `ma_io::Source` segmentée : ses segments sont mis bout à bout et passent par un cache disque de l'espace de travail. Les lecteurs TS existants la lisent comme un fichier. Ils reçoivent la liste des octets où commence une discontinuité déclarée, et la continuité reste chaînée ailleurs. Le manifeste est analysé par une nouvelle crate `ma-hls`, pure et sans réseau. Le client HTTP est une nouvelle crate `ma-net`, synchrone. L'ouverture et le contrôle se font dans `ma-open` (module `ott`). Le moteur expose la table des segments, les événements et l'espace de travail ; l'interface ajoute « Ouvrir une URL », l'arbre OTT, l'onglet Segments et les réglages.

**Pile :** Rust 2024 (workspace existant), `ureq` 3 (HTTP synchrone, rustls), `url`, React + TS (app/), Fluent, Vitest, Playwright, wdio (Tauri).

**Spec :** `docs/superpowers/specs/2026-12-19-m8-ott-mp4-design.md` (décisions 1 à 12, dont §3.3 bis : reconstitution des segments non listés). Le plan couvre le sous-plan **M8a** (§4 de la spec). M8b (MP4/fMP4) et M8c (DASH) auront leurs propres plans.

**Point de départ :** ce plan a été écrit sur `main` à v0.7.0 (da11c05), pendant M7, puis rebasé le 2026-12-20 sur `main` après la fusion de M7 (c413651). **Préalable : l'étape préparatoire de M8** (alignement de chaque vidéo d'un programme, points de reprise H.264 sur images P ; décision du porteur du 2026-12-20, spec et plan propres) est fusionnée avant la Tâche 0. Les numéros de ligne cités ne sont que des repères : on cherche par nom.

> **Mis à jour le 2026-12-21 après M8-0** (fusionnée dans `main`, a35587a ; audit du plan contre le code : 8 changements nécessaires, 11 souhaitables, tous appliqués) :
> - Tâche 0 : branche `feat/m8a` créée depuis `main` après la fusion de `feat/m8-0`, rien à reprendre à part.
> - Tâche 1 : exigences `SEG.DISC.01` (discontinuité déclarée : une époque, un segment par vidéo et par piste) et `SEG.DISC.02` (vidéo alignée selon le programme qui la déclare à sa position) ; vocabulaire « alignement entre variantes » distinct de DATA.ALIGN.01.
> - Tâche 3 : appelants de `FileSource::open` corrigés (`navigation_recovery.rs` en plus, tests ma-ts retirés) ; tests de reprise de M8-0 gardés verts.
> - Tâche 5 : le WAL compte dans la place occupée ; troncature du WAL en fin d'indexation.
> - Tâche 8 : la discontinuité déclarée ouvre une **époque** à l'offset déclaré dans chaque programme (`Epochs::declare`), pas au PCR suivant ; une rupture, une époque ; changement de PID/PMT à la discontinuité réglé « selon la position » (historique des déclarations par offset) ; `discontinuities` passe dans `AnalysisOptions` ; tests recalés sur `ts_two_videos` et les assistants de `corpus_align.rs` ; plafond `MAX_EPOCHS_PER_PROGRAM` documenté et testé ; méthode du banc précisée.
> - Tâche 9 : garde-fous de l'horloge (`median_rate_bps`, `corpus_align`, une époque sur `bars_vbr`) ; corpus 58 → 59.
> - Tâches 10 et 13 : écrivain en lots pleins ; `SCHEMA_VERSION` 14 → 15 ; événements ID3 et SCTE-35 tirés des pistes de M8-0 (`TrackKind::Data`, `TrackKind::Scte35`) et placés sur les images par l'alignement (`TsIndex::aligned`), jamais par PTS bruts.
> - Tâche 11 : assertions sur les époques, les segments de piste et l'arrêt sur borne ; Tâche 11b : `soft_boundaries` ne change que la gravité.
> - Tâches 12, 14, 17, 19 : « tolérance d'alignement entre variantes » distinguée de l'écart de multiplexage de M8-0 ; « variante de référence » renommée « variante de base » (`AlignmentPage.base`).
> - Tâche 20 : corpus 59 → 62 (`hls_ts_window` ajoutée à la liste) ; les trois lecteurs du manifeste du corpus.
>
> **Pré-vol du 2026-12-21 : décisions H1-H5, M1-M13, L1-L14 appliquées** (`.superpowers/sdd/2026-12-19-m8a-sources-hls/preflight.md` §4 ; M3 amendée : copie en mémoire plafonnée à `MAX_UNRANGED_BYTES`, 64 Mio, puis erreur typée). En bref : jeton d'annulation gardé par les sources (H2) ; variante ouverte depuis le manifeste déjà lu, `VariantRef` (H3) ; état de manifeste partagé côté moteur, qui survit au changement de variante (H4) ; reconstitution en 1re phase du contrôle de fond (H5) ; régénération du contrat aux Tâches 6, 10 et 12 (M1) ; segment perdu pendant l'indexation (M2) ; corps HTTP plafonnés (M3) ; événements filtrés par plage d'octets (M4) ; `soft_boundaries` dans `AnalysisOptions`, par PID (M5) ; contrôle à résultats partiels, `AlignmentTable` (M6) ; zones reconstituées dans `OttMarks` (M7) ; ligne de manifeste dans `ReportRow` (M8 ; il n'y a pas de `MessageView` dans l'API) ; générateur de fixture HLS commun (M9) ; ID d'exigences par tâche (M10) ; section OTT des réglages (M11) ; serveur de test lançable depuis Node, `Fault::Rate` (M12) ; une seule constante `NET_CONNECTIONS` (M13) ; précisions L1 à L14.

## Contraintes globales

- Rust sans `unsafe` hors de `ma-ffmpeg` (`unsafe_code = "forbid"`) ; GPL-3.0-or-later ; toute nouvelle dépendance passe `cargo deny check` (deny.toml, doublons justifiés un par un) et ne tire **aucune exécution async** dans le moteur.
- **Tests et mesures en local** ; GitHub Actions ne sert qu'aux paquets. **Aucun test ne dépend d'Internet** : HTTP passe par le serveur de test local (Tâche 4).
- **Toute opération a un délai borné** : requêtes réseau, tests (`timeout` du profil nextest), bancs. Annulation d'une tâche en **moins de 500 ms** (PERF.JOB.01), y compris pendant un téléchargement.
- Contrat de l'API : il ne fait que grandir (`contract_only_grows`). Un champ ajouté à un type existant est optionnel (`#[serde(default)]`, `#[ts(optional = nullable)]`). On régénère avec `MA_BLESS=1 cargo nextest run -p ma-engine contract`.
- Messages : identifiés par `MsgDef`, textes dans `locales/{fr,en}/engine.ftl` ; libellés d'interface dans `locales/{fr,en}/ui.ftl`, FR et EN, espaces insécables en français ; le moteur n'émet aucun texte.
- Interface : thèmes sombre et clair, règle de focus unique de M7, raccourcis par `useShortcuts`.
- Métadonnées publiées (User-Agent, paquets) : noms génériques, jamais d'identité réelle. User-Agent : `media-analyzer/<version>`.
- Exigences : chaque test d'une exigence porte `#[covers("ID")]` (Rust) ou `covers("ID", …)` (TS). Chaque tâche liste les ID du lot M8 (`requirements/m8/*.yaml`) que ses tests couvrent ; la Tâche 20 ne passe à `implemented` que ce que `cargo xtask trace` voit couvert.
- Contrat : toute tâche qui change `contract/engine-api.ts` (type, variante, commentaire de doc exporté) le régénère dans la même tâche (`MA_BLESS=1 cargo nextest run -p ma-engine contract`, `contract/v1-names.txt` seulement complété).
- Les quatre paquets de v0.7.0 (Ubuntu 22.04, 24.04, 26.04, Fedora 44) restent constructibles.

## Points d'attention pour la revue

Cinq cas que la spec implique sans les nommer et qu'un utilisateur rencontrera. Chacun a un test dans la tâche qui en est responsable :

1. **Serveur simple sans `Range` ni `HEAD`** (serveur de fichiers basique, `python -m http.server` ancien) : l'ouverture et la navigation marchent quand même. Un segment est lu entier une fois puis gardé dans le cache disque (Tâche 7) ; une ressource ouverte seule par URL est gardée en mémoire jusqu'à 64 Mio (`MAX_UNRANGED_BYTES`), au-delà une erreur typée le dit (Tâche 4).
2. **URI de segments variées** : relatives avec `../`, absolues vers un autre hôte, avec une chaîne de requête (`?token=…`), encodées en `%20`. Elles sont résolues selon RFC 3986, la chaîne de requête est gardée (Tâche 6).
3. **Serveur qui se fige au milieu d'une réponse** : fermer ou changer de variante rend la main en moins de 500 ms, et le délai de lecture finit par lever « délai dépassé » (Tâches 4 et 14).
4. **VOD longue (3 h, 1 800 segments par variante, 5 variantes)** : l'arbre des variantes s'affiche en moins de 2 s, l'arbre ne contient aucun segment, l'onglet Segments pagine (Tâches 11, 14 et 17).
5. **Manifeste écrit à la main ou par un outil peu soigneux** : CRLF, BOM UTF-8, espaces en fin de ligne, lignes vides, balise inconnue. Il est lu sans échec, et seules les fautes réelles sont signalées (Tâche 6).

---

### Task 0: recalage après M7 et l'étape préparatoire

**Fichiers :** aucun en propre (branche).

- [ ] **Étape 1 :** créer la branche `feat/m8a` depuis `main` après la fusion locale de `feat/m8-0` (qui porte la spec M8, ce plan et l'étape préparatoire) ; rien à reprendre à part.
- [ ] **Étape 2 :** relever ce que l'étape préparatoire a changé dans les endroits que touche ce plan : `crates/ma-ts/src/index.rs` (segments de PTS, `IndexOptions`), `crates/ma-ts/src/tracks.rs` et `align.rs` (rattachement des unités, désormais par vidéo), la base temporaire (`ma-store`), le contrat (`contract/*`). La Tâche 8 s'appuie sur ce nouveau modèle : une discontinuité déclarée ouvre un segment **pour chaque vidéo** du programme et pour le rattachement des unités, sans passer par une vidéo de référence. Noter les écarts dans le journal d'exécution, au début de `.superpowers/sdd/2026-12-19-m8a/progress.md`. **État constaté après l'étape préparatoire (M8-0, `feat/m8-0`)** : les types réels sont `TrackSegment` et `TrackHorizon` (`crates/ma-core/src/track.rs`), `Epochs` (`crates/ma-ts/src/epochs.rs`, époques PCR par programme, plafonnées) et `segmap::candidates` (`crates/ma-ts/src/segmap.rs`, correspondance entre les segments d'une vidéo et ceux d'une piste) ; les unités sont stockées une seule fois, dans le repère de leur piste, et la table `track_segments` remplace `units_unaligned`. Rappel pour la Tâche 8 : une discontinuité déclarée ouvre un segment **pour chaque vidéo et chaque piste** du programme (nouvelle époque, ouverte à l'offset déclaré), pas seulement pour la vidéo par défaut du programme. Relevé fait le 2026-12-21 (voir la note en tête) : `SCHEMA_VERSION` = `"14"`, corpus de 58 entrées (`ts_two_videos`), `TsIndex::program_of_video` lit la dernière structure. (Le relevé des changements de M7 a été fait au rebasage du 2026-12-20 : `BARS_MUXRATE` et `make_bars` sont dans `xtask/src/corpus.rs`, la mesure locale dans `xtask/src/measure.rs`, `RecentFile` dans `app/src/store/prefs.ts`, la vérification i18n par `cargo xtask i18n` ; `ArrivalSource` existe, la Tâche 9 n'ajoute qu'une valeur si besoin ; `report.mute_after` est toujours figé à la création de la base, la Tâche 10 reste due.)
- [ ] **Étape 3 :** lancer `cargo xtask ci`. Attendu : vert. C'est la base de référence.

### Task 1: exigences du lot M8 (à valider par le porteur)

**Fichiers :**
- Créer : `requirements/m8/sources.yaml`, `requirements/m8/hls.yaml`, `requirements/m8/segments.yaml`, `requirements/m8/espace.yaml`, `requirements/m8/interface.yaml`, `requirements/m8/performance.yaml`
- Modifier : `xtask/src/requirements.rs` (valeur de lot `M8` acceptée), `requirements/config.yaml` (`current_lot: M8`)
- Test : `xtask/src/requirements.rs` (tests existants du module)

- [ ] **Étape 1 :** écrire un test du module `requirements` : un fichier avec `lot: M8` est accepté, et `current_lot: M8` est lu.
- [ ] **Étape 2 :** `cargo nextest run -p xtask requirements`. Attendu : ÉCHEC (lot inconnu).
- [ ] **Étape 3 :** ajouter `M8` aux valeurs de lot acceptées (à côté de `MVP`, `V1`…`V5`, `LATER`). Lire les fichiers de `requirements/m8/` comme ceux de `requirements/mvp/`.
- [ ] **Étape 4 :** écrire les exigences de M8a, chacune au statut `draft`, avec les champs de `requirements/mvp/*.yaml`. Une exigence par comportement vérifiable de la spec, en reprenant ses valeurs :
  - `NET.HTTP.*` : `Range`, repli sans `Range` ni `HEAD`, redirections, délais, reprises, erreurs typées ;
  - `NET.TLS.*` : CA ou certificat configurable, option « ignorer les erreurs de certificat » avec trace dans le rapport et la barre d'état ;
  - `NET.CANCEL.01` : moins de 500 ms ;
  - `HLS.PARSE.*` ;
  - `HLS.CHECK.*` : un par contrôle de la Tâche 12 (le contrôle d'« alignement entre variantes » compare les débuts de segment de variantes différentes ; il n'a rien à voir avec l'alignement des pistes d'un programme de DATA.ALIGN.01, et son libellé le dit) ;
  - `HLS.LIVE.01` ;
  - `HLS.ENC.01` : chiffrement signalé, AES-128 non indexé ;
  - `HLS.RECON.*` : motif de nommage, listage, sondage, bornes, défauts rétrogradés, distinction à l'affichage (décision 12) ;
  - `SEG.TABLE.*`, `SEG.MISSING.01`, `SEG.CONT.01` (continuité chaînée, décision 8), `SEG.EVENT.*` (ID3, SCTE-35 repérés, `EXT-X-DATERANGE`, `CUE`, cohérence ; événements des segments placés sur les images par l'alignement de M8-0) ;
  - `SEG.DISC.01` : une discontinuité déclarée (`EXT-X-DISCONTINUITY`, segment absent) ouvre une nouvelle époque dans chaque programme, à l'offset déclaré, et un nouveau segment pour chaque vidéo et chaque piste ; ni CC, ni PCR, ni PTS en défaut à la jonction ; aucune unité rendue de l'autre côté (complète DATA.ALIGN.01 sans le réécrire) ;
  - `SEG.DISC.02` : quand les PID ou la PMT changent à une discontinuité déclarée (publicité insérée, RFC 8216), chaque vidéo est alignée d'après le programme qui la déclarait **à sa position** dans le fichier ; les images d'avant la jonction gardent leur alignement (`Complete`, pistes de l'ancien programme) même si la nouvelle PMT ne déclare plus leur vidéo, et celles d'après suivent le nouveau programme ;
  - `WORK.MAX.01`, `WORK.EMPTY.01` (décision 11, complètent SET.WORK.01 sans la réécrire) ;
  - `UI.URL.01`, `UI.MANIFEST.01` (vue Manifeste, lignes reconstituées), `UI.OTT.TREE.01`, `UI.SEG.TAB.01`, `UI.SEG.MARKS.01`, `UI.SEG.TRANSPORT.01` (champs « segment » de la vue Transport), `UI.SET.01` (réglages Réseau et Espace de travail), `DATA.SEG.01` ;
  - `RPT.POS.01` (position d'un message : segment + octet, ou ligne de manifeste), `RPT.MUTE.02` (Tâche 10), `RPT.ARRIVAL.02` (Tâche 9), `NET.HTTP.07`, `NET.HTTP.08`, `HLS.CHECK.15`, `SEG.EVENT.02`, `SEG.EVENT.03` (voir `requirements/m8/*.yaml`, 65 exigences) ;
  - `PERF.OTT.SEEK.01` (moins de 1 s au p95 vers un segment pas en cache), `PERF.OTT.OPEN.01` (arbre des variantes en moins de 2 s).
  Aucun ID de cette liste n'entre en collision avec `requirements/mvp` (seuls DATA.ALIGN.01, SET.WORK.01 et NAV.MODE.01 sont voisins, et ne sont pas réécrits).
- [ ] **Étape 5 :** `cargo nextest run -p xtask` puis `cargo xtask trace`. Attendu : vert (des exigences `draft` n'exigent aucun test).
- [ ] **Étape 6 :** commit `feat(exigences): lot M8 (M8a)`.
- [ ] **Étape 7 : ARRÊT, point de passage avec le porteur.** Il valide la liste. Les exigences passent à `validated` avec ses corrections, puis nouveau commit. La Tâche 2 peut commencer en parallèle de cette relecture ; la Tâche 6 et les suivantes l'attendent.

### Task 2: `Source` générale, santé et signal communs

**Fichiers :**
- Modifier : `crates/ma-io/src/head.rs` (`Source`), `crates/ma-io/src/lib.rs` (`IoError`, réexports)
- Créer : `crates/ma-io/src/health.rs`, `crates/ma-core/src/signal.rs`
- Test : `crates/ma-io/src/health.rs` (tests du module), `crates/ma-io/tests/source.rs`, `crates/ma-core/src/signal.rs`

**Interfaces :**
- Produit :
```rust
// ma-io
pub trait SourceImpl: ReadAt + std::fmt::Debug {
    fn check_unchanged(&self) -> Result<(), IoError>;
    fn locality(&self) -> Locality;
    /// Après une lecture en échec (`IoError::Net`) à `failed_offset` : octet où reprendre, ou `None` (arrêt).
    /// Défaut `None`. La source segmentée (Tâche 7) y marque le segment perdu et déclare une discontinuité.
    fn resume_after(&self, failed_offset: u64) -> Option<u64> { let _ = failed_offset; None }
}
#[non_exhaustive]
pub enum Source { File(FileSource), Http(Arc<dyn SourceImpl>), Segmented(Arc<dyn SourceImpl>) }
impl Source {
    pub fn check_unchanged(&self) -> Result<(), IoError>;
    pub fn locality(&self) -> Locality;
    pub fn resume_after(&self, failed_offset: u64) -> Option<u64>;   // File ⇒ None
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetErrorKind { Unreachable, Timeout, Status(u16), Certificate, Protocol, TooLarge, Cancelled }   // TooLarge : corps au-delà du plafond de l'appel (Tâche 4)
// nouvelle variante de IoError
IoError::Net { kind: NetErrorKind, url: String }
pub struct SourceHealth { /* reads, modified, limit : repris de ma_ts::source::Health */ }
impl SourceHealth {
    pub fn new() -> Self;
    pub fn tick(&self) -> bool;                                   // vrai toutes les REVALIDATE_EVERY (32) lectures
    pub fn revalidate(&self, src: &Source) -> Result<(), IoError>; // Modified ⇒ drapeau ; Truncated ⇒ limite
    pub fn gate(&self, end: u64) -> Result<(), IoError>;           // Modified, ou Truncated si end > limite
}
pub const REVALIDATE_EVERY: u32 = 32;
// ma-core
pub struct Signal;
impl Signal {
    pub fn new() -> Self;
    pub fn notify(&self);
    /// Attend tant que `pending()` est vrai, au plus `timeout` ; rend `pending()` final inversé (vrai = prêt).
    pub fn wait_while(&self, timeout: Duration, pending: impl FnMut() -> bool) -> bool;
}
```
- Le nom `Arc<dyn SourceImpl>` évite le cycle de dépendances : `ma-net` et `ma-open` implémentent `SourceImpl` sans que `ma-io` dépende d'eux.

- [ ] **Étape 1 :** écrire les tests :
  - `source_dyn_reads_and_checks` : une `MemSource` enveloppée dans un `SourceImpl` de test, puis `Source::Http(Arc::new(..))`. `read_at` et `len` passent par l'enveloppe, `check_unchanged` rend l'erreur de l'enveloppe, `locality()` rend `Remote`, `resume_after` rend la valeur de l'enveloppe (et `None` pour `Source::File`).
  - `health_truncated_sets_limit` : `revalidate` sur une `TruncatingSource` rend `Ok`, puis `gate(end > actual_len)` rend `Truncated`.
  - `health_modified_sticks` : après un `Modified`, `gate(0)` rend `Modified`.
  - `health_tick_every_32` : `tick()` vrai à la 32e lecture.
  - `signal_wakes_waiter` : un fil attend avec `wait_while(1 s, …)`, un autre change l'état et appelle `notify()`. L'attente finit en moins de 50 ms et rend `true`.
  - `signal_times_out` : rend `false` après le délai.
- [ ] **Étape 2 :** `cargo nextest run -p ma-io -p ma-core`. Attendu : ÉCHEC (types absents).
- [ ] **Étape 3 :** implémenter.
  - `SourceHealth` reprend tel quel le comportement de `ma_ts::source::Health` (`source.rs:53`, `revalidate` et `gate` l.276-306), sans la queue de paquet : l'appelant passe l'octet de fin déjà calculé.
  - `IoError::Net` : message `thiserror` « réseau : {kind:?} ({url}) ». Sa conversion vers `HeadError` donne `Io`. Ajouter le bras `Net` aux `match` exhaustifs de `IoError` dans le workspace (`cargo build` les liste).
- [ ] **Étape 4 :** `cargo nextest run -p ma-io -p ma-core`, puis `cargo build --workspace`. Attendu : vert.
- [ ] **Étape 5 :** commit `feat(ma-io): Source générale, santé et signal communs`.

### Task 3: lecteurs TS et ES sur toute `Source`, doublons regroupés

**Fichiers :**
- Modifier : `crates/ma-ts/src/file.rs`, `crates/ma-ts/src/source.rs`, `crates/ma-ts/src/scan.rs` (`probe`), `crates/ma-open/src/es_file.rs`, `crates/ma-open/src/readers.rs`
- Modifier (appelants) : tests, exemples et bancs qui appellent `FileSource::open` (ma-open tests `es_file.rs`, `index_guard.rs`, `syntax.rs`, tests des modules `src/check.rs` et `src/syntax.rs`, `examples/syntax_bench.rs` ; ma-ts tests du module `src/index.rs` (pas les tests d'intégration de `crates/ma-ts/tests/`, qui ne l'appellent pas) ; ma-engine `tests/navigation_recovery.rs` (nouveau en M8-0) ; ma-ffmpeg `tests/oracle.rs`). Liste à refaire par `grep -rln "FileSource::open" crates` avant de commencer.
- Modifier : `docs/05-feuille-de-route-mvp.md` (reports de M2b vers M8 : barrer ce qui est traité)
- Test : `crates/ma-open/tests/readers_source.rs` (nouveau)

**Interfaces :**
- Consomme : Tâche 2 (`Source`, `SourceHealth`, `Signal`).
- Produit :
```rust
// ma-ts
impl TsFile {
    pub fn start(file: Source, format: PacketFormat, start: u64, store: Arc<Store>) -> TsFile;
    pub fn start_with_syntax(file: Source, format, start, store, observers: Vec<Box<dyn PacketObserver>>, syntax: SyntaxLevel) -> TsFile;
    pub fn io(&self) -> &Arc<BlockCache<Source>>;
    pub fn wait_first_frame(&self, timeout: Duration) -> Result<Option<u32>, IndexError>; // Some(piste vidéo = PID), None = délai
}
pub fn probe_source(file: Source) -> Result<(Source, PacketFormat, u64), OpenError>;  // probe(path) l'appelle
// ma-open
impl EsFile {
    pub fn start(file: Source, codec: Codec, store: Arc<Store>) -> EsFile;
    pub fn start_with_syntax(file: Source, codec, store, syntax: SyntaxLevel) -> EsFile;
    pub fn wait_first_frame(&self, timeout: Duration) -> Result<Option<u32>, IndexError>; // Some(0) : la piste unique
}
pub(crate) fn index_error(e: IndexError) -> OpenError; // seule traduction ; Cancelled ⇒ OpenError::Abandoned
```
- Décidé :
  - `AuInfo` (positions dans les paquets TS) et `EsAuInfo` (octets d'ES) **restent deux types** : leur contenu diffère. Ce qu'ils ont en commun passe par `SourceHealth::gate(end)`. Noter ce choix dans 05.
  - `EsAuSource` garde la base vivante, comme `TsAuSource` (`Arc<BaseGuard>` ou `Arc<Store>`).
  - `EsFile::source()` partage le `Arc<SourceHealth>` de l'`EsFile`.
  - Les boucles `sleep(POLL)` sont remplacées par un `Signal` notifié à chaque publication de l'index.
  - La traduction de `Cancelled` propre à ma-ts (`InvalidData("index-cancelled")`) disparaît au profit de celle de ma-open.

- [ ] **Étape 1 :** écrire les tests de `readers_source.rs` :
  - `ts_reader_reads_dyn_source` : le fichier `ts_ref` du corpus est lu en mémoire et servi par un `Source::Http` de test (enveloppe d'une `MemSource`). `Registry::mvp()` l'ouvre et rend le même nombre d'images et le même PTS de la 1re image qu'à l'ouverture du fichier.
  - `es_reader_reads_dyn_source` : idem avec `es_h264`.
  - `es_source_shares_health` : après un `Modified` vu par `EsFile`, une `EsAuSource` déjà obtenue rend `Modified`.
  - `wait_first_frame_no_poll` : `wait_first_frame(5 s)` rend en moins de 20 ms après la publication de la 1re image (`LatencySource`).
  - `cancelled_is_abandoned_for_both` : TS et ES annulés pendant l'indexation donnent tous deux `OpenError::Abandoned`.
- [ ] **Étape 2 :** `cargo nextest run -p ma-open readers_source`. Attendu : ÉCHEC (`local_file` refuse `Http`).
- [ ] **Étape 3 :** remplacer `FileSource` par `Source` dans les sites relevés : `Direct`, `TsFile.io`, constructeurs, `AfterIndex` (`check.source().check_unchanged()` passe par `Source`), `TsAuSource`, `EsFile`, `EsAuSource`, `run`/`pass`. `CacheConfig::for_locality(file.locality())` est gardé. `local_file` est supprimé, et les lecteurs prennent la `Source` de l'`Input` telle quelle. Mettre à jour les appelants (`Source::File(FileSource::open(p)?)`).
- [ ] **Étape 4 :** `cargo nextest run --workspace`, puis `cargo clippy --workspace --all-targets -- -D warnings`. Attendu : vert, sans test retiré. `crates/ma-open/src/es_file.rs` a changé en M8-0 (reprise plafonnée, liaison rompue, `RapTag::RecoveryBroken`) : la fusion `TsFile`/`EsFile` garde verts les tests de reprise (`crates/ma-open/tests/es_file.rs`, `crates/ma-engine/tests/navigation_recovery.rs`).
- [ ] **Étape 5 :** barrer dans 05 (« Reports de M2b vers M8 ») les points traités, avec la référence du commit. Noter le choix `AuInfo`/`EsAuInfo`.
- [ ] **Étape 6 :** commit `refactor(ma-ts, ma-open): lecteurs sur toute Source, doublons TsFile/EsFile regroupés`.

### Task 4: client HTTP `ma-net` et serveur de test

**Fichiers :**
- Créer : `crates/ma-net/Cargo.toml`, `crates/ma-net/src/lib.rs`, `crates/ma-net/src/client.rs`, `crates/ma-net/src/source.rs`, `crates/ma-net/src/messages.rs`
- Créer : `crates/ma-testkit/src/http.rs` (serveur de test, feature `http`), `crates/ma-testkit/src/bin/test-http-server.rs` (même serveur lançable depuis Node pour les e2e de la Tâche 20, `required-features = ["http"]`)
- Modifier : `crates/ma-testkit/Cargo.toml` (feature `http` : `rustls` et `rcgen` en dépendances **optionnelles** de la bibliothèque, pas de développement, puisque `TestServer` est dans `src/`), `deny.toml` (si une licence ou un doublon l'exige, avec justification), `locales/{fr,en}/engine.ftl`
- Test : `crates/ma-net/tests/client.rs`, `crates/ma-net/tests/tls.rs`
- Exigences couvertes : `NET.HTTP.01` à `NET.HTTP.06`, `NET.HTTP.08`, `NET.TLS.01`, `NET.TLS.02`, `NET.CANCEL.01`.

**Interfaces :**
- Consomme : Tâche 2 (`SourceImpl`, `IoError::Net`, `NetErrorKind`).
- Produit :
```rust
pub struct HttpConfig {
    pub connect_timeout: Duration,   // défaut 3 s
    pub read_timeout: Duration,      // défaut 10 s (par lecture de corps, pas pour la réponse entière)
    pub retries: u8,                 // défaut 2 (erreurs réseau et 5xx seulement, jamais 4xx)
    pub ca_file: Option<PathBuf>,    // PEM : autorités ou certificat de serveur, ajoutés à ceux du système
    pub insecure: bool,              // ignorer les erreurs de certificat
}
pub struct HttpClient;
impl HttpClient {
    pub fn new(cfg: HttpConfig) -> Result<HttpClient, NetError>;     // CA illisible ⇒ NetError
    pub fn head(&self, url: &Url, cancel: &AtomicBool) -> Result<HttpMeta, NetError>;
    /// `max_bytes` : plafond du corps ; au-delà, `NetErrorKind::TooLarge` sans lire la suite.
    pub fn get(&self, url: &Url, range: Option<Range<u64>>, max_bytes: u64, cancel: &AtomicBool) -> Result<Vec<u8>, NetError>;
    pub fn insecure_hosts(&self) -> Vec<String>;                     // hôtes ouverts malgré une erreur de certificat
}
pub const MAX_UNRANGED_BYTES: u64 = 64 << 20;   // copie en mémoire d'une ressource servie sans Range
pub const MAX_TEXT_BYTES: u64 = 16 << 20;       // playlist ou page d'index HTML
pub struct HttpMeta { pub len: Option<u64>, pub accept_ranges: bool, pub etag: Option<String>, pub last_modified: Option<String>, pub final_url: Url }
#[derive(Debug, thiserror::Error)] pub struct NetError { pub kind: NetErrorKind, pub url: String, pub detail: String }
impl From<NetError> for IoError;                                     // ⇒ IoError::Net
pub struct HttpSource;                                               // impl SourceImpl ; locality() = Remote
impl HttpSource {
    /// `cancel` est gardé par la source : chaque lecture différée l'observe (attente par tranches de 50 ms).
    /// C'est le jeton de la session, levé par la fermeture et par le changement de variante.
    pub fn open(client: Arc<HttpClient>, url: Url, cancel: Arc<AtomicBool>) -> Result<HttpSource, IoError>;
}
// ma-testkit (feature "http")
pub struct TestServer;
impl TestServer {
    pub fn start(root: PathBuf) -> TestServer;                       // HTTP/1.1, Range, HEAD, port éphémère sur 127.0.0.1
    pub fn start_tls(root: PathBuf) -> (TestServer, PathBuf /* CA PEM */);  // certificat auto-signé généré
    pub fn url(&self, path: &str) -> Url;
    pub fn fault(&self, path: &str, f: Fault);
    pub fn requests(&self) -> Vec<(String /*méthode*/, String /*chemin*/, Option<String> /*Range*/)>;
}
/// CutAfter : coupe chaque réponse ; CutOnce : coupe seulement la 1re ; Rate : débit bridé (octets/s, mesure PERF.OTT.SEEK.01).
pub enum Fault { NotFound, Status(u16), Stall, CutAfter(usize), CutOnce(usize), NoRange, NoHead, Latency(Duration), Rate(u64), Redirect(String) }
// binaire test-http-server (feature "http") : `test-http-server --root <dossier> [--tls] [--fault <chemin>=<faute>]…`,
// écrit `PORT <n>` (et `CA <chemin>` en TLS) sur stdout, s'arrête à la fermeture de stdin.
```
- Décidé :
  - Crates `ureq` 3 (rustls, sans async) et `url`. `rcgen` et `rustls` sont des dépendances **optionnelles** de `ma-testkit` (feature `http`), vérifiées par `cargo deny` ; les crates qui s'en servent activent la feature en dépendance de développement. Le fournisseur rustls est `ring` ; `aws-lc-rs` seulement si `ring` échoue à `deny`.
  - **Annulation** : la requête bloquante s'exécute sur un fil auxiliaire. L'appelant attend son résultat par tranches de 50 ms et vérifie `cancel` entre deux tranches. S'il y a annulation, il rend `NetErrorKind::Cancelled` sans attendre ; le fil auxiliaire se termine seul, dans la limite des délais. C'est le modèle de `OpenTask`. `HttpSource` garde son `Arc<AtomicBool>` et le passe à chaque `get` différé : une lecture bloquée rend la main en moins de 500 ms quand la session se ferme. Les fils auxiliaires d'appels annulés vivent au plus le temps de leurs délais ; ils comptent dans la surveillance du nombre de processus.
  - **Sans `Accept-Ranges`** (ou si `HEAD` est refusé ou rend 405) : `HttpSource` lit la ressource entière une fois, **en mémoire**, puis sert ses lectures depuis cette copie. La copie est plafonnée à `MAX_UNRANGED_BYTES` (64 Mio) : au-delà, `open` rend `IoError::Net { kind: TooLarge, .. }` (message `net-too-large` : « serveur sans lecture partielle, ressource de plus de 64 Mio »), sans lire la suite. Une longueur annoncée au-delà du plafond est refusée avant le `GET`.
  - **Plafond des corps** : `get` reçoit toujours un plafond. Playlists et pages d'index HTML : `MAX_TEXT_BYTES` (16 Mio) ; segments : leur taille connue, ou `MAX_UNRANGED_BYTES` si elle ne l'est pas.
  - User-Agent : `media-analyzer/<CARGO_PKG_VERSION>`. Redirections suivies jusqu'à 5.
  - L'`insecure` vaut pour tout le client, pas pour un hôte en particulier (choix §12 de la spec).

- [ ] **Étape 1 :** écrire les tests de `client.rs`, qui démarrent tous un `TestServer` sur un dossier temporaire :
  - `range_reads_exact_bytes` : `HttpSource::read_at(1000, 188 octets)` rend les octets du fichier, et le serveur a reçu `Range: bytes=…`.
  - `no_range_falls_back_to_full_read` (point d'attention 1) : avec `Fault::NoRange` et `Fault::NoHead`, la source donne la bonne longueur et les bons octets, en **une seule** requête `GET`.
  - `redirect_followed` : `Fault::Redirect` vers un autre chemin, `final_url` est la cible.
  - `status_404_typed` : `NetErrorKind::Status(404)`, sans nouvel essai (une seule requête au journal).
  - `retry_on_503` : un premier 503 suivi d'un 200 donne un succès.
  - `stall_cancel_under_500ms` (point d'attention 3) : avec `Fault::Stall`, `cancel` est levé après 100 ms ; `get` rend `Cancelled` en moins de 500 ms après la levée.
  - `stall_times_out` : `read_timeout` à 300 ms et `Fault::Stall` donnent `Timeout` en moins de 1 s.
  - `cut_body_is_protocol_error` : `Fault::CutAfter(1000)` (chaque réponse coupée) donne `Protocol` après `retries` reprises (1 + 2 requêtes au journal).
  - `cut_once_retried` : `Fault::CutOnce(1000)` donne les bons octets au 2e essai (2 requêtes au journal).
  - `unranged_over_cap_refused` : `Fault::NoRange` et `Fault::NoHead` sur une ressource de `MAX_UNRANGED_BYTES + 1` octets (fichier creux) ; `HttpSource::open` rend `Net { kind: TooLarge }`, et la mémoire du processus ne dépasse pas le plafond (la lecture s'arrête au plafond).
  - `text_body_capped` : `get(…, max_bytes = 1 Kio)` sur 2 Kio rend `TooLarge`.
  - `source_cancel_token_stops_read` : `HttpSource` ouverte, puis `Fault::Stall` ; un `read_at` en cours rend `Cancelled` moins de 500 ms après la levée du jeton gardé par la source.
  - `rate_fault_throttles` : `Fault::Rate(1 Mio/s)` sur 2 Mio prend entre 1,8 et 3 s.
  - Chaque test porte l'ID qu'il vérifie : `NET.HTTP.01` (Range), `NET.HTTP.02` (repli, plafond), `NET.HTTP.03` (redirection), `NET.HTTP.04` (délais), `NET.HTTP.05` (reprises), `NET.HTTP.06` (erreurs typées), `NET.CANCEL.01` (annulation) ; ceux de `tls.rs` portent `NET.TLS.01` ou `NET.TLS.02`.
- [ ] **Étape 2 :** écrire les tests de `tls.rs` :
  - `self_signed_refused_by_default` : `Certificate` ;
  - `ca_file_accepts` : `ca_file` = la CA du serveur, la lecture réussit ;
  - `insecure_accepts_and_records_host` : `insecure: true`, la lecture réussit et `insecure_hosts()` contient `127.0.0.1` ;
  - `unreadable_ca_is_error` : `HttpClient::new` échoue.
- [ ] **Étape 3 :** `cargo nextest run -p ma-net`. Attendu : ÉCHEC (crate vide).
- [ ] **Étape 4 :** implémenter `ma-testkit::http`. Serveur `std::net::TcpListener`, un fil par connexion, HTTP/1.1 minimal (`GET`, `HEAD`, `Range: bytes=a-b`, `Content-Length`, `Accept-Ranges`) et fautes. TLS par `rustls::ServerConnection` avec le certificat de `rcgen`. Arrêt dans `Drop`. Puis le binaire `test-http-server` (enveloppe mince de `TestServer`) et un test qui le lance, lit `PORT`, fait un `GET` et ferme stdin (arrêt en moins de 1 s).
- [ ] **Étape 5 :** implémenter `ma-net` selon les interfaces. Catalogue `MESSAGES` (`net-unreachable`, `net-timeout`, `net-status`, `net-certificate`, `net-protocol`, `net-too-large`, `net-tls-insecure`) et textes FR et EN. `check_catalog` dans un test du module.
- [ ] **Étape 6 :** `cargo nextest run -p ma-net -p ma-testkit`, puis `cargo deny check`. Attendu : vert.
- [ ] **Étape 7 :** commit `feat(ma-net): client HTTP synchrone annulable, source HTTP, serveur de test`.

### Task 5: espace de travail borné, cache de segments, « vider »

**Fichiers :**
- Modifier : `crates/ma-store/src/workspace.rs` (noms, nettoyage, taille, vidage), `crates/ma-store/src/writer.rs` (troncature du WAL en fin d'indexation), `crates/ma-store/src/messages.rs`
- Créer : `crates/ma-store/src/seg_cache.rs`
- Test : `crates/ma-store/tests/workspace_budget.rs`
- Exigences couvertes : `WORK.MAX.01`, `WORK.EMPTY.01`, `SEG.TABLE.04`.

**Interfaces :**
- Produit :
```rust
impl Workspace {
    pub fn set_max_bytes(&self, max: Option<u64>);               // None = sans borne
    pub fn usage(&self) -> Result<WorkspaceUsage, StoreError>;
    pub fn empty(&self) -> Result<CleanupReport, StoreError>;    // StoreError::Busy si une base de l'instance est ouverte
    pub fn create_seg_cache(self: &Arc<Self>) -> Result<Arc<SegCache>, StoreError>;
    pub fn over_budget(&self) -> bool;                           // base(s) + cache > borne, une fois le cache vidé
}
pub struct WorkspaceUsage { pub used_bytes: u64, pub max_bytes: Option<u64>, pub free_disk_bytes: Option<u64> }
pub struct SegCache;
impl SegCache {
    pub fn read_at(&self, key: u32, offset: u64, buf: &mut [u8]) -> Result<Option<usize>, IoError>; // None = pas en cache
    /// Libère d'abord les moins récents si besoin. Un segment plus gros que la place libérable n'est pas mis en cache :
    /// `Err(StoreError::WorkspaceFull)`, et l'appelant sert la lecture depuis ses octets sans les garder.
    pub fn put(&self, key: u32, bytes: &[u8]) -> Result<(), StoreError>;
    pub fn contains(&self, key: u32) -> bool;
    pub fn bytes(&self) -> u64;
}
// supprimé avec Drop, comme une base
```
- Décidé :
  - Dossier du cache : `ma-<pid>-<nonce>-<n>.segs/`, un fichier `<key>.seg` par segment. `parse_name` reconnaît le suffixe `.segs`. Le nettoyage au démarrage supprime ces dossiers selon les mêmes règles que les bases (instance morte), sans jamais suivre un lien symbolique.
  - La borne (réglage `workspace.max_size_mib`, Tâche 14, défaut 20 Gio) couvre les bases et les caches de l'instance. Le cache libère ses segments les moins récemment lus en premier. Si la base seule dépasse, `over_budget()` est vrai : l'indexeur s'arrête comme annulé (Tâche 11) avec le message `store-workspace-full`.
  - Un dossier de travail avec moins de place libre que la borne : message `store-workspace-low-disk` à l'ouverture, sans échec.
  - **Le WAL compte** : `usage()` et `over_budget()` additionnent `.sqlite`, `-wal` et `-shm`. Sur `mpts_long`, le `-wal` dépasse le contenu de 10 à 11 Mo (`docs/17-mesures-m8-0.md` §4). L'idée laissée par M8-0 est reprise ici : l'écrivain fait un `wal_checkpoint(TRUNCATE)` à la fin de l'indexation (base ouverte, sans lecteur tenant un instantané ; s'il est occupé, on n'attend pas et on le note au journal), pour que la place occupée retombe à la taille du contenu. `journal_size_limit` n'est pas retenu (il ne tronque qu'après un point de contrôle complet, sans le provoquer).
  - Nouvelles variantes de `StoreError` (absentes aujourd'hui) : `Busy` (vidage refusé) et `WorkspaceFull` (borne atteinte), ajoutées aux `match` exhaustifs.
  - `empty()` : refusé si une base de cette instance est ouverte. Sinon il supprime les fichiers `ma-*` de bases et de caches d'instances arrêtées et de l'instance elle-même, jamais le verrou d'une instance vivante (mêmes règles que `cleanup`).

- [ ] **Étape 1 :** écrire les tests :
  - `seg_cache_roundtrip` : `put(3, …)` puis `read_at(3, 10, …)` donne les bons octets ; `read_at(4, …)` donne `None`.
  - `seg_cache_evicts_lru_under_budget` : borne 3 Mio, trois segments de 1,5 Mio ; le premier est libéré, le dernier lu est gardé.
  - `seg_cache_removed_on_drop` : le dossier `.segs` n'existe plus.
  - `startup_cleanup_removes_dead_seg_dirs` : un dossier `.segs` d'un PID mort est supprimé, celui d'une instance vivante gardé.
  - `empty_refused_while_store_open`, puis `empty_removes_all_dead_files` : bases et caches d'une instance morte supprimés, `usage().used_bytes` à 0 à part le verrou.
  - `over_budget_when_base_alone_exceeds`.
  - `usage_counts_wal` : une base avec un `-wal` non vide ; `usage().used_bytes` inclut sa taille.
  - `wal_truncated_after_index` (dans `crates/ma-store/tests/workspace_budget.rs`, sur une base remplie par l'écrivain puis marquée terminée) : la taille du `-wal` est nulle ou d'au plus une page après la fin.
  - `cleanup_never_follows_symlink` : un lien `ma-…-1.segs` vers un dossier extérieur est retiré sans toucher à la cible.
  - `seg_cache_put_larger_than_budget` : borne 1 Mio, `put` de 2 Mio rend `WorkspaceFull`, rien n'est écrit, et les segments déjà en cache restent (pas de boucle d'éviction).
  - Les tests de borne et de cache portent `WORK.MAX.01` ou `SEG.TABLE.04` ; ceux du vidage, `WORK.EMPTY.01`.
- [ ] **Étape 2 :** `cargo nextest run -p ma-store workspace_budget`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter. La taille d'une base se lit sur les fichiers `.sqlite`, `-wal` et `-shm` (`metadata().len()`), celle de la place libre par `statvfs` via `std` si possible, sinon `free_disk_bytes: None`. Ajouter les messages `store-workspace-full`, `store-workspace-low-disk` et `store-workspace-busy`, avec les textes FR et EN.
- [ ] **Étape 4 :** `cargo nextest run -p ma-store`. Attendu : vert, y compris les tests de SET.WORK.01.
- [ ] **Étape 5 :** commit `feat(ma-store): cache de segments, espace de travail borné et vidable`.

### Task 6: crate `ma-hls`, lecture des playlists

**Fichiers :**
- Créer : `crates/ma-hls/Cargo.toml`, `src/lib.rs`, `src/model.rs`, `src/parse.rs`, `src/attr.rs`, `src/messages.rs`
- Créer : `crates/ma-hls/tests/parse.rs`, `crates/ma-hls/tests/fixtures/*.m3u8`
- Créer : `fuzz/fuzz_targets/hls_parse.rs` (et son entrée dans la porte de fuzz de `xtask/src/fuzz.rs`)
- Modifier : `crates/ma-core/src/message.rs` (`Family::Hls`), `crates/ma-store/src/report.rs` (`family_code`/`family_of` : 6), `crates/ma-engine/src/api/report.rs` (`FamilyName::Hls`), `crates/ma-engine/src/convert.rs`, `locales/{fr,en}/ui.ftl` (`report-family-hls`), `locales/{fr,en}/engine.ftl`, `contract/` (régénéré : `FamilyName` est dans `contract/engine-api.ts`)
- Exigences couvertes : `HLS.PARSE.01` à `HLS.PARSE.04`, `HLS.CHECK.01`, `HLS.CHECK.02`, `HLS.CHECK.03`, `HLS.CHECK.12`, `HLS.CHECK.13`, `HLS.CHECK.14`, `HLS.LIVE.01`, `HLS.ENC.01`, `NET.HTTP.07`.

**Interfaces :**
- Produit (tous les types `Debug, Clone, PartialEq`) :
```rust
pub enum Playlist { Master(MasterPlaylist), Media(MediaPlaylist) }
pub fn parse(text: &str, base: &Url) -> Result<(Playlist, Vec<Finding>), HlsError>; // HlsError seulement si ce n'est pas du HLS (#EXTM3U absent)
pub struct Finding { pub line: u32, pub def: &'static MsgDef, pub severity: Severity, pub params: Vec<(&'static str, ma_core::Param)> }
pub struct MasterPlaylist { pub version: Option<u8>, pub variants: Vec<Variant>, pub iframe_variants: Vec<Variant>, pub renditions: Vec<Rendition>, pub session_keys: Vec<Key>, pub independent_segments: bool }
pub struct Variant { pub line: u32, pub uri: Url, pub bandwidth: Option<u64>, pub average_bandwidth: Option<u64>, pub codecs: Option<String>, pub resolution: Option<(u32, u32)>, pub frame_rate: Option<f64>, pub audio: Option<String>, pub video: Option<String>, pub subtitles: Option<String>, pub closed_captions: Option<String> }
pub enum RenditionKind { Audio, Video, Subtitles, ClosedCaptions }
pub struct Rendition { pub line: u32, pub kind: RenditionKind, pub group_id: String, pub name: String, pub language: Option<String>, pub default: bool, pub autoselect: bool, pub uri: Option<Url> }
pub enum PlaylistType { Vod, Event }
pub struct MediaPlaylist { pub version: Option<u8>, pub target_duration: Option<u32>, pub media_sequence: u64, pub discontinuity_sequence: u64, pub playlist_type: Option<PlaylistType>, pub endlist: bool, pub independent_segments: bool, pub segments: Vec<MediaSegment>, pub dateranges: Vec<DateRange>, pub cues: Vec<Cue> }
impl MediaPlaylist { pub fn is_live(&self) -> bool; }  // !endlist || playlist_type == Some(Event)
pub struct MediaSegment { pub line: u32, pub seq: u64, pub uri: Url, pub duration: f64, pub byterange: Option<ByteRange>, pub discontinuity: bool, pub map: Option<MapRef>, pub key: Option<Key>, pub program_date_time: Option<String> }
pub struct ByteRange { pub len: u64, pub offset: u64 }   // offset implicite résolu à la lecture
pub struct MapRef { pub uri: Url, pub byterange: Option<ByteRange> }
pub enum KeyMethod { None, Aes128, SampleAes, Other(String) }
pub struct Key { pub line: u32, pub method: KeyMethod, pub uri: Option<Url>, pub iv: Option<[u8; 16]>, pub keyformat: Option<String> }
pub struct DateRange { pub line: u32, pub id: String, pub class: Option<String>, pub start_date: String, pub end_date: Option<String>, pub duration: Option<f64>, pub planned_duration: Option<f64>, pub scte35_out: Option<Vec<u8>>, pub scte35_in: Option<Vec<u8>>, pub scte35_cmd: Option<Vec<u8>>, pub end_on_next: bool, pub segment: u32 }
pub enum CueKind { Out { duration: Option<f64> }, OutCont, In }
pub struct Cue { pub line: u32, pub kind: CueKind, pub segment: u32 }  // segment = index du segment qui suit la balise
```
- Décidé :
  - L'analyse est tolérante : CRLF, BOM, espaces de fin, lignes vides, balises inconnues (signalées en `info`, `hls-unknown-tag`). Les règles de syntaxe qui ne demandent que le texte produisent ici des `Finding` :
    - `hls-malformed-attribute` (erreur) ;
    - `hls-missing-attribute` (erreur : `BANDWIDTH`, `URI` de `EXT-X-MAP` ou d'une clé autre que `NONE`, `EXT-X-TARGETDURATION`) ;
    - `hls-version-too-low` (erreur, d'après la table de compatibilité de la RFC 8216 §7 : `EXT-X-BYTERANGE` ≥ 4, `EXT-X-MAP` ≥ 6 (≥ 5 dans une playlist `EXT-X-I-FRAMES-ONLY`), IV ≥ 2, `EXTINF` décimal ≥ 3) ;
    - `hls-extinf-over-target` (erreur : `round(EXTINF) > EXT-X-TARGETDURATION`) ;
    - `hls-live-playlist` (avertissement, décision 3) ;
    - `hls-encrypted` (avertissement : méthode, URI, `KEYFORMAT`, plus le nom du DRM quand `KEYFORMAT` est connu : `com.apple.streamingkeydelivery` FairPlay, `urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed` Widevine, `com.microsoft.playready` PlayReady) ;
    - `hls-daterange-invalid` (erreur : `ID` ou `START-DATE` absent, `END-DATE` avant `START-DATE`, `DURATION` négative) ;
    - `hls-cue-unmatched` (avertissement : `CUE-OUT` sans `CUE-IN`, `SCTE35-OUT` sans `SCTE35-IN` de même `ID`) ;
    - `hls-group-missing` (erreur : groupe `AUDIO`/`SUBTITLES` d'un `STREAM-INF` non défini par `EXT-X-MEDIA`).
  - `Family::Hls`, code 6 en base. La sous-famille est `"Parsing"` pour ces règles.
  - **Ligne de manifeste** : un `Finding` devenu `Message` (Tâches 11 et 12) porte les paramètres `playlist` (`"master"`, `"variant:<n>"` ou `"rendition:<n>"`) et `line` ; le moteur les rend dans `ReportRow.manifest` (Tâche 14) pour le renvoi vers la vue Manifeste.

- [ ] **Étape 1 :** écrire les fixtures et les tests de `parse.rs` :
  - `master_two_variants_one_audio` : 2 `Variant` (BANDWIDTH, RESOLUTION, CODECS), 1 `Rendition` audio `fr`.
  - `media_vod_with_byterange_and_discontinuity` : 4 segments, `seq` de 10 à 13, offset implicite du 2e `BYTERANGE` résolu, `discontinuity` sur le 3e.
  - `uri_resolution` (point d'attention 2) : `../a/seg%201.ts?tok=x` contre la base `http://h/p/q/master.m3u8` donne `http://h/p/a/seg%201.ts?tok=x` ; une URI absolue vers `http://autre/` est gardée ; une base `file:///` donne `file:///…`.
  - `sloppy_text_is_read` (point d'attention 5) : CRLF, BOM, espaces de fin, lignes vides et une balise `#EXT-X-FOO` donnent la même `Playlist` que la version propre, plus un seul `Finding` `hls-unknown-tag` (info).
  - `live_detected` : sans `EXT-X-ENDLIST`, `is_live()` est vrai et il y a un `Finding` `hls-live-playlist` ; avec `PLAYLIST-TYPE:EVENT`, idem.
  - `extinf_over_target` : `EXTINF:6.6` avec `TARGETDURATION:6` donne un `Finding` à la bonne ligne ; avec `6.4`, aucun.
  - `version_too_low_for_byterange` : `EXT-X-VERSION:3` et un `BYTERANGE` donnent un `Finding`.
  - `daterange_and_cues` : `SCTE35-OUT=0xFC30…` décodé en octets, `segment` exact ; `CUE-OUT` sans `CUE-IN` donne `hls-cue-unmatched`.
  - `key_drm_named` : une clé `SAMPLE-AES` avec un `KEYFORMAT` FairPlay donne `hls-encrypted` avec le paramètre `drm = "FairPlay"`.
  - `not_hls_is_error` : un texte sans `#EXTM3U` donne `HlsError`.
  - `catalog_complete` : `check_catalog(MESSAGES, …)`.
  - Chaque test porte l'ID qu'il vérifie (`HLS.PARSE.01` maître, `HLS.PARSE.02` média, `HLS.PARSE.03` texte peu soigné, `HLS.PARSE.04` pas du HLS, `NET.HTTP.07` résolution des URI, `HLS.LIVE.01`, `HLS.CHECK.03` EXTINF, `HLS.CHECK.02` version, `HLS.CHECK.13`/`HLS.CHECK.14` DATERANGE et CUE, `HLS.ENC.01` DRM nommé, `HLS.CHECK.01`/`HLS.CHECK.12` attributs et groupes, avec un test chacun pour `hls-malformed-attribute`, `hls-missing-attribute` et `hls-group-missing`).
- [ ] **Étape 2 :** `cargo nextest run -p ma-hls`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter `ma-hls`. Ajouter `Family::Hls` et ses correspondances (store, API, convert, libellé d'interface), puis la cible de fuzz `hls_parse`, qui ne doit jamais paniquer.
- [ ] **Étape 4 :** `MA_BLESS=1 cargo nextest run -p ma-engine contract` (`FamilyName::Hls` ; `contract/v1-names.txt` seulement complété), puis `cargo nextest run -p ma-hls -p ma-store -p ma-engine`, puis la porte de fuzz courte (`cargo xtask fuzz` selon `xtask/src/fuzz.rs`). Attendu : vert.
- [ ] **Étape 5 :** commit `feat(ma-hls): lecture tolérante des playlists HLS et règles de syntaxe`.

### Task 7: ressource segmentée et table des segments

**Fichiers :**
- Créer : `crates/ma-open/src/ott/mod.rs`, `crates/ma-open/src/ott/segmented.rs`, `crates/ma-open/src/ott/table.rs`, `crates/ma-core/src/discontinuities.rs` (liste partagée de discontinuités, lue par la Tâche 8)
- Modifier : `crates/ma-open/src/registry.rs` (`Location`, `FsResolver` ⇒ résolveur général), `crates/ma-open/Cargo.toml` (`ma-net`, `ma-hls`, `url`), `crates/ma-core/src/lib.rs` (réexport)
- Test : `crates/ma-open/tests/segmented.rs`, `crates/ma-core/src/discontinuities.rs` (tests du module)
- Exigences couvertes : `SEG.TABLE.01`, `SEG.TABLE.02`, `SEG.TABLE.04`, `SEG.MISSING.01`, `NET.HTTP.02`, `NET.HTTP.07`, `NET.CANCEL.01`.

**Interfaces :**
- Consomme : Tâche 2 (`SourceImpl`), Tâche 4 (`HttpClient`, `HttpSource`, `TestServer`), Tâche 5 (`SegCache`).
- Produit :
```rust
#[non_exhaustive]
pub enum Location { File(PathBuf), Url(Url), Variant { manifest: Box<Location>, variant: VariantRef } }
/// Variante ou rendu d'un manifeste (Tâche 11 l'emploie). `Location::Variant` n'est qu'un identifiant (titre, journal) :
/// on n'ouvre jamais une variante en relisant sa playlist, mais par `Registry::open_variant` sur le manifeste déjà lu (Tâche 11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VariantRef { Variant(u32), Rendition(u32) }
/// File ⇒ FileSource ; Url http(s) ⇒ HttpSource (avec `cancel`) ; Url file:// ⇒ FileSource ; Variant ⇒ refus typé.
/// Un `NetResolver` par session : `cancel` est le jeton de la session (levé par la fermeture et le changement de variante).
pub struct NetResolver { pub client: Arc<HttpClient>, pub cancel: Arc<AtomicBool>, pub files: Arc<dyn Resolver> /* Location::File et file:// ; FsResolver, ou celui des tests */ }
impl Resolver for NetResolver { … }
pub enum SegmentOrigin { Listed { line: u32 }, Reconstructed }
pub struct SegmentPlan { pub seq: u64, pub uri: Url, pub origin: SegmentOrigin, pub declared_start: Option<f64>, pub declared_duration: Option<f64>, pub byterange: Option<ByteRange>, pub discontinuity: bool, pub key: Option<KeyInfo> }  // None : segment reconstitué
pub struct KeyInfo { pub method: String, pub uri: Option<String>, pub iv: Option<[u8; 16]>, pub keyformat: Option<String> }
pub enum SegmentState { Unread, Cached, Read, Missing { kind: NetErrorKind } }
pub struct SegmentMarks { pub discontinuity: bool, pub init_change: bool, pub period_change: bool, pub after_missing: bool }
pub struct SegmentRow { pub index: u32, pub seq: u64, pub uri: String, pub origin: SegmentOrigin, pub declared_start: Option<f64>, pub declared_duration: Option<f64>, pub virt: Range<u64>, pub source_range: Option<Range<u64>> /* plage dans la ressource d'origine */, pub init: Option<u32>, pub marks: SegmentMarks, pub key: Option<KeyInfo>, pub state: SegmentState }
pub struct SegmentTable;
impl SegmentTable {
    pub fn len(&self) -> u32;
    pub fn rows(&self, from: u32, count: u32) -> Vec<SegmentRow>;
    pub fn locate(&self, offset: u64) -> Option<u32>;        // segment qui contient l'octet virtuel
    pub fn discontinuities(&self) -> Arc<Discontinuities>;   // octets virtuels où commence un segment marqué ; grandit si un segment est perdu à la lecture
    pub fn total_len(&self) -> u64;
}
pub trait SegmentTransform: Send + Sync { fn apply(&self, row: &SegmentRow, bytes: Vec<u8>) -> Result<Vec<u8>, IoError>; }
pub struct Identity;                                       // M8 : aucune transformation (décision 10)
pub struct SegmentedSource;                                // impl SourceImpl ; locality() = celle du manifeste
impl SegmentedSource {
    /// `cancel` est gardé : dimensionnement, lectures différées et anticipation l'observent (H2 du pré-vol).
    pub fn build(plan: Vec<SegmentPlan>, resolver: Arc<dyn Resolver>, cache: Arc<SegCache>, transform: Arc<dyn SegmentTransform>, cancel: Arc<AtomicBool>)
        -> Result<(SegmentedSource, Arc<SegmentTable>), IoError>;
}
// SourceImpl::resume_after : marque `Missing` le segment qui contient `failed_offset`, pose `after_missing` sur le suivant,
// ajoute son début à `discontinuities()` et le rend (None s'il n'y a plus de segment).
pub const MAX_SEGMENTS: u32 = 200_000;
/// Requêtes simultanées pour le dimensionnement, la lecture des playlists, la reconstitution et le contrôle (une seule constante).
pub const NET_CONNECTIONS: usize = 4;
// ma-core
/// Offsets triés où une discontinuité est déclarée. Fixés à la construction, puis seulement complétés vers l'avant
/// (`push` d'un offset ≥ au dernier ; `Mutex` court). Partagés par l'index (Tâche 8) et l'analyse TR 101 290.
pub struct Discontinuities;
impl Discontinuities {
    pub fn new(sorted: Vec<u64>) -> Arc<Self>;
    pub fn empty() -> Arc<Self>;
    pub fn push(&self, offset: u64);                          // ignore un offset < au dernier
    pub fn cursor(self: &Arc<Self>) -> DiscCursor;
}
pub struct DiscCursor;
impl DiscCursor { pub fn hit(&mut self, packet_offset: u64) -> bool; }   // vrai au 1er paquet ≥ une valeur pas encore vue ; O(1) amorti
```
- Décidé :
  - **Taille des segments** : `build` fait d'abord une passe de dimensionnement, avec `NET_CONNECTIONS` requêtes en parallèle. Une `byterange` donne la taille directement ; sinon `HEAD` ; sinon, en repli, la lecture entière, qui passe aussitôt en cache.
  - Un segment injoignable devient `Missing`, avec 0 octet virtuel, et le segment suivant porte `after_missing`. Plus de `MAX_SEGMENTS` segments : refus typé (`ott-too-many-segments`).
  - **Lecture** : un `read_at` trouve le segment par `locate`, puis lit dans le cache (`SegCache::read_at`). S'il n'y est pas, il lit le segment entier par le résolveur (ou sa plage d'origine), le passe par `transform` et le met en cache. Une lecture qui couvre deux segments se fait en deux morceaux. Quand deux lectures successives touchent des segments qui se suivent, le segment suivant est lu par anticipation sur un fil (au plus 2 d'avance).
  - **Erreur à la lecture** d'un segment déjà dimensionné : `IoError::Net`, et la table n'est pas redimensionnée (les octets virtuels restent stables). Le lecteur appelle alors `resume_after` (Tâche 2) : le segment passe à `Missing`, le suivant porte `after_missing`, son début entre dans `discontinuities()`, et l'indexation reprend là (Tâches 8 et 11). Les plafonds de corps de la Tâche 4 s'appliquent (taille dimensionnée, sinon `MAX_UNRANGED_BYTES`).
  - `check_unchanged()` est toujours `Ok` (manifeste figé, décision 3).
  - La table vit en mémoire (borne `MAX_SEGMENTS`, environ 300 octets par ligne URI comprises, soit environ 60 Mo à 200 000 segments : c'est la borne mémoire demandée par la spec §10, à noter dans 05). Les états se mettent à jour par atomiques ou par un `Mutex` court.

- [ ] **Étape 1 :** écrire les tests de `segmented.rs`, avec 3 petits fichiers servis par `TestServer` :
  - `concat_reads_across_boundary` : une lecture à cheval entre les segments 0 et 1 rend les octets attendus.
  - `byterange_segments_from_one_file` : deux plages d'un même fichier ; le serveur reçoit les bons `Range`.
  - `missing_segment_zero_bytes` : `Fault::NotFound` sur le segment 1 donne l'état `Missing{Status(404)}`, `virt` vide, `after_missing` sur le segment 2, et `discontinuities()` contient le début du segment 2.
  - `cached_segment_not_refetched` : relire 10 fois dans le segment 0 donne un seul `GET` de ce segment au journal du serveur.
  - `no_head_no_range_sizes_by_full_read` (point d'attention 1) : `Fault::NoHead` et `Fault::NoRange` ; tailles justes, un seul `GET` par segment au total, lectures comprises.
  - `discontinuity_marked` : `SegmentPlan.discontinuity` sur le segment 2 ; son octet de début est dans `discontinuities()`.
  - `locate_matches_virt` : test de propriété sur 200 octets tirés au hasard.
  - `cancel_during_sizing` : `Fault::Stall` partout ; `build` rend `Cancelled` en moins de 500 ms après `cancel`.
  - `file_url_and_path_resolve` : le résolveur ouvre `Location::Url(file:///…)` et `Location::File` ; `Location::Variant` est refusé.
  - `cancel_token_stops_deferred_read` : table construite, puis `Fault::Stall` sur le segment 2 ; un `read_at` dans ce segment rend `Cancelled` moins de 500 ms après la levée du jeton gardé.
  - `read_failure_resumes_after` : segment 1 dimensionné par `HEAD`, puis `Fault::NotFound` à la lecture ; `read_at` rend `IoError::Net`, `resume_after` rend le début du segment 2, la ligne 1 est `Missing` et `discontinuities()` contient ce début.
  - (tests du module `discontinuities.rs`) `cursor_hits_each_once`, `push_seen_by_existing_cursor`, `push_backwards_ignored`.
  - Les tests portent `SEG.TABLE.01`/`SEG.TABLE.02` (table, ressource virtuelle), `SEG.TABLE.04` (cache), `SEG.MISSING.01` (absent), `NET.HTTP.02` (repli), `NET.HTTP.07` (résolution), `NET.CANCEL.01` (annulation).
- [ ] **Étape 2 :** `cargo nextest run -p ma-open segmented`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter selon les interfaces. `Engine` construit `NetResolver` à la place de `FsResolver` (`EngineOptions.resolver`) à la Tâche 14 ; ici, seul `ma-open` est touché.
- [ ] **Étape 4 :** `cargo nextest run -p ma-open`. Attendu : vert.
- [ ] **Étape 5 :** commit `feat(ma-open): ressource segmentée, table des segments, résolveur réseau`.

### Task 8: discontinuités déclarées, continuité chaînée ailleurs

**Fichiers :**
- Modifier : `crates/ma-ts/src/index.rs` (`IndexOptions`, curseur et application à l'offset, historique des déclarations de PMT, `TsIndex::program_of_video_at`), `crates/ma-ts/src/epochs.rs` (rupture déclarée, `Epochs::declare`), `crates/ma-ts/src/tracks.rs` (`ProgramUnits::see_pcr` : paire de PCR des unités remise à zéro ; doc de la limite « saut de PTS en avant » en tête du module), `crates/ma-ts/src/align.rs` (`TsIndex::aligned` : programme et pistes selon la position de l'image), `crates/ma-ts/src/file.rs`, `crates/ma-ts/src/clock.rs`
- Modifier : `crates/ma-tr101290/src/session.rs` (`AnalysisOptions`, `TransportAnalysis::prepare`), `crates/ma-tr101290/src/analyzer.rs`, `crates/ma-tr101290/src/continuity.rs`
- Test : `crates/ma-ts/tests/declared_discontinuity.rs`, `crates/ma-tr101290/tests/declared_discontinuity.rs` ; les assistants `pusi_offset`, `shift_pes_pts`, `with_pmt_update` et `two_videos_streams` de `crates/ma-ts/tests/corpus_align.rs` passent dans un module commun (`crates/ma-ts/tests/common/mod.rs`), avec un `index_bytes(data, &IndexOptions)` comme celui de `corpus_tracks.rs`
- Exigences couvertes : `SEG.DISC.01`, `SEG.DISC.02`, `SEG.CONT.01`, `SEG.MISSING.01` (et `DATA.ALIGN.01` du MVP, sans la réécrire).

**Interfaces :**
- Consomme : `Discontinuities` (ma-core) et `SegmentTable::discontinuities()` (Tâche 7), passés par le lecteur (Tâche 11) ; `Source::resume_after` (Tâche 2) ; modèle de M8-0 : `Epochs`, `TrackSegment`, `segmap::candidates` et `Candidate::across_epoch`, `TsIndex::aligned`.
- Produit :
```rust
// ma-ts
pub struct IndexOptions { …, pub discontinuities: Arc<Discontinuities> }   // défaut : Discontinuities::empty()
impl TsFile {
    /// Comme `start_with_syntax`, avec les options d'index complètes (discontinuités, syntaxe). Les autres constructeurs l'appellent.
    pub fn start_with_options(file: Source, format: PacketFormat, start: u64, store: Arc<Store>, observers: Vec<Box<dyn PacketObserver>>, opts: IndexOptions) -> TsFile;
}
impl Epochs { pub(crate) fn declare(&mut self, program: u16, offset: u64); }   // époque ouverte à `offset`, sous MAX_EPOCHS_PER_PROGRAM
impl TsIndex {
    /// Programme qui déclare (et analyse) `video` d'après la PMT en vigueur à `offset` ;
    /// à défaut (image antérieure à la 1re PMT qui la déclare), la 1re déclaration qui la déclare.
    pub fn program_of_video_at(&self, video: u16, offset: u64) -> Option<u16>;
}
// ma-tr101290
pub struct AnalysisOptions { …, pub discontinuities: Arc<Discontinuities> }   // défaut : vide ; `prepare` le lit dans `opts` ; le même `Arc` que l'index
```
- Décidé : le premier paquet dont l'offset est **≥** une valeur de la liste est traité comme si **chaque PID** portait un `discontinuity_indicator` à cet endroit :
  - dans l'index : `TsUnwrapper` remis à zéro (PCR et vidéo), `builder.discontinuity` posé pour toutes les vidéos (nouveau segment de PTS à la RAP suivante, règle R14), `last_cc` oublié ;
  - **époques** : pour **chaque programme**, une époque s'ouvre **à cet offset** (`Epochs::declare(program, offset)` : nouvelle entrée d'`Epochs` dont `first_offset` est l'offset du paquet, sous `MAX_EPOCHS_PER_PROGRAM` ; `last_pcr_offset` de l'époque close = son dernier PCR), et non au PCR suivant : l'audio et les sections multiplexés avant ce PCR (cas courant en tête de segment HLS) tombent ainsi dans la nouvelle époque, y compris quand la nouvelle base de PTS saute **en avant** (limite documentée en tête de `tracks.rs`, qu'un saut en avant seul ne lève pas). La paire de PCR des unités (`ProgramUnits::see_pcr`) repart comme sur un `discontinuity_indicator`, et chaque piste ouvre son segment (`TrackSegment`) à sa 1re unité de la nouvelle époque ;
  - **une rupture, une époque** : le PCR suivant de l'époque déclarée l'amorce sans en ouvrir une 2e, même s'il porte aussi `discontinuity_indicator` ou s'il saute (même règle que b52d0be, « une rupture, un segment ») ;
  - dans TR 101 290 : `ContinuityState::reanchor(pid)` pour tous les PID ;
  - pour l'horloge : `ArrivalClock::see(…, discontinuity = true)` au PCR suivant de chaque PID de PCR ; les contrôles PCR reçoivent l'indicateur.

  Ailleurs, rien ne change : un saut de CC ou de PCR entre deux segments est un vrai défaut (décision 8).

  **Lecture en échec** (segment perdu pendant l'indexation, M2 du pré-vol) : sur `IoError::Net`, la boucle de l'indexeur appelle `Source::resume_after(offset)`. `Some(r)` : la source a déjà ajouté `r` aux `Discontinuities` partagées ; l'indexeur reprend à `r` (resynchronisation comme au départ), et le curseur y applique la règle ci-dessus, pour l'index comme pour TR 101 290 qui lit le même `Arc`. `None` : arrêt comme aujourd'hui, résultats partiels gardés.

  **Changement de PID ou de PMT à une discontinuité déclarée** (publicité insérée avec d'autres PID, motif d'`EXT-X-DISCONTINUITY` selon RFC 8216 ; décision du porteur du 2026-12-21, « selon sa position ») : chaque vidéo est alignée d'après le programme qui la déclarait **à sa position** dans le fichier. L'index garde l'historique des déclarations : à chaque nouvelle version de PMT (ou de PAT) appliquée par `StructureBuilder`, une entrée (offset du paquet qui la complète, programme, PID déclarés et analysés), au plus `MAX_EPOCHS_PER_PROGRAM` par programme (au-delà, la dernière s'étend, comme les époques). `TsIndex::aligned` prend le programme par `program_of_video_at(video, offset de l'image)` au lieu de `program_of_video` (qui garde son sens : dernière structure), et ne retient que les pistes que ce programme déclarait à cette position. Les images d'avant la jonction gardent donc leur alignement (`Complete`, pistes de l'ancien programme) même quand la nouvelle PMT ne déclare plus leur vidéo ; celles d'après suivent le nouveau programme. `AlignError::NotReferenceVideo` ne reste que pour une vidéo qu'aucune déclaration n'a jamais portée. M8-0 ne couvrait que l'ajout d'une vidéo (`video_added_by_pmt_update_is_aligned`), pas le retrait. Ce test reste vert.

  Modèle M8-0 : la discontinuité déclarée ouvre une époque dans chaque programme ; chaque vidéo ouvre un segment de PTS à sa RAP suivante (R14), chaque piste à sa 1re unité de l'époque ; la table de correspondance (`segmap::candidates`, `Candidate::across_epoch`) ne rend alors jamais une unité de l'autre côté.

  **Plafond** : `MAX_EPOCHS_PER_PROGRAM` et `MAX_SEGMENTS_PER_TRACK` valent 4 096, contre `MAX_SEGMENTS = 200_000` segments HLS (Tâche 7). Au-delà de 4 096 discontinuités déclarées dans un programme, la dernière époque s'étend jusqu'à la fin : le documenter sur `Epochs::declare` et dans 05. Garantie testée : au-delà du plafond, aucune image n'est `Complete` avec des unités des deux côtés d'une jonction (les segments de PTS des vidéos et le recul de plus d'1 s des pistes séparent encore les bases ; une unité dont le segment est ambigu rend `NearDiscontinuity`).

- [ ] **Étape 1 :** écrire les tests. Les cas ma-ts partent du corpus `ts_two_videos` (programme 1 : vidéos 0x100 à 25 i/s et 0x110 à 50 i/s, audio 0x101), coupé en deux à une `pusi_offset` de 0x100 et recollé, la 2e moitié avec une base de PTS décalée **en avant** (`shift_pes_pts`), des PCR décalés d'autant et des CC qui ne suivent pas. Les cas TR 101 290 utilisent deux TS courts construits avec `ma_ts::testutil`. Chaque test porte `covers("SEG.DISC.01")` et `covers("DATA.ALIGN.01")`, sauf mention.
  - `declared_offset_starts_new_pts_segment` : avec l'offset de jonction déclaré, `TsIndex::segments(pid)` a 2 segments et aucun message `ts-pts-discontinuity` n'est levé.
  - `declared_offset_splits_every_video` : offset déclaré ⇒ `TsIndex::epochs(1).len() == 2` et `epochs[1].first_offset` = l'offset du 1er paquet ≥ l'offset déclaré ; `TsIndex::segments(v)` = 2 pour 0x100 et 0x110 ; `Store::track_segments(0x101).len() == 2` ; pour chaque image des deux vidéos, `aligned` ne rend aucune unité de l'autre côté de la jonction (statut `Complete` ou `NearDiscontinuity`, jamais d'unité croisée).
  - `declared_offset_forward_jump_places_early_audio` : des PES audio de la 2e moitié sont placés avant son 1er PCR (paquets déplacés avant le 1er PCR, saut de PTS en avant) ; avec l'offset déclaré, ces unités sont dans le 2e segment de la piste audio (`Store::track_segments`) et rendues avec les images d'après la jonction. Échoue si l'époque ne s'ouvre qu'au PCR suivant.
  - `declared_and_inband_discontinuity_one_epoch` : offset déclaré **et** `discontinuity_indicator` sur le PCR suivant ⇒ une seule époque nouvelle (`epochs(1).len() == 2`) et un seul segment nouveau par piste.
  - `declared_offset_with_pid_change_keeps_alignment` (`covers("SEG.DISC.02")`) : la 2e moitié reçoit une nouvelle version de PMT (`with_pmt_update`, `two_videos_streams`) qui ne déclare plus 0x110 et déclare l'audio sous un autre PID (0x121, paquets de 0x101 réécrits ; ceux de 0x110 remplacés par des paquets nuls), à l'offset déclaré. Attendu : les images de 0x110 d'avant la jonction gardent `aligned` en `Ok` avec l'audio 0x101 au statut `Complete` (l'index terminé) ; aucune n'a d'unité de 0x121 ; les images de 0x100 d'après la jonction sont alignées avec 0x121 seulement ; `program_of_video_at(0x110, avant)` = `Some(1)`, `program_of_video(0x110)` = `None` (dernière structure).
  - `declared_offset_mid_packet_applies_next_packet` : un offset qui ne tombe pas sur un début de paquet s'applique au paquet suivant.
  - `read_failure_resumes_as_declared` (`covers("SEG.MISSING.01")`) : `Source::Http` de test dont `read_at` échoue dans une plage et dont `resume_after` rend la fin de la plage (et la pousse dans les `Discontinuities`) ; l'index reprend, compte les images des deux côtés, ouvre une époque à la reprise et ne lève aucun `ts-pts-discontinuity`.
  - `declared_beyond_epoch_cap_never_mixes` : TS construit avec plus de `MAX_EPOCHS_PER_PROGRAM` offsets déclarés (petits morceaux répétés à bases de PTS différentes) ; `epochs(1).len() == MAX_EPOCHS_PER_PROGRAM` et, au-delà, aucune image `Complete` n'a d'unités de deux morceaux.
  - (ma-tr101290) `undeclared_join_reports_cc_errors` (`covers("SEG.CONT.01")`) : sans déclaration, des erreurs CC (1.4) sont levées au paquet de jonction ; l'alignement reste sûr sans déclaration (une époque s'ouvre sur le recul de PCR ou un saut de plus d'1 s, déjà couvert par M8-0 : `copied_portion_without_reference_lends_nothing` et `splice_never_aligns_a_unit_to_the_wrong_segment` dans `corpus_align.rs`, à ne pas recopier).
  - (ma-tr101290) `declared_join_no_cc_no_pcr_errors` : avec déclaration (`AnalysisOptions.discontinuities`), aucun 1.4, 2.3 ni 2.3b au paquet de jonction.
- [ ] **Étape 2 :** `cargo nextest run -p ma-ts -p ma-tr101290 declared_discontinuity`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter. Ajouter un curseur (`DiscCursor`) sur la liste partagée dans la boucle de paquets de l'indexeur (à l'appel de `Epochs::see_pcr`, dans `index.rs`) et dans celle de l'analyse, pour un coût de O(1) par paquet. L'historique des déclarations ne grandit qu'aux changements de PMT ou de PAT. La règle des 10 % de la passe d'indexation tient toujours, mesurée par le banc existant : `cargo run --release -p ma-ts --example index_bench -- --file <f> --align-steps 200 --json <out>` sur `mpts_long` et `uhd_big`, 3 exécutions entrelacées contre `main`, médiane, charge de la machine relevée (`docs/17-mesures-m8-0.md` §1) ; la taille de base se juge sur le contenu après `wal_checkpoint(TRUNCATE)` (Ruling 13, `docs/17` §4).
- [ ] **Étape 4 :** `cargo nextest run -p ma-ts -p ma-tr101290`. Attendu : vert, tests existants compris (`corpus_align` entier).
- [ ] **Étape 5 :** commit `feat(ma-ts, ma-tr101290): discontinuités déclarées hors bande`.

### Task 9: arrivée extrapolée sur un TS à débit variable (report §3.6)

**Fichiers :**
- Modifier : `crates/ma-ts/src/clock.rs`, `xtask/src/corpus.rs` et `corpus/manifest.toml` (entrée `bars_vbr`)
- Modifier (nombre d'entrées du corpus, 58 → **59**) : `crates/ma-testkit/src/corpus.rs` (`assert_eq!(entries().len(), 58)` et `assert_eq!(all().len(), 58)`, tests du module) et `xtask/src/corpus.rs` (`assert_eq!(entries.len(), 58)`, tests du module)
- Test : `crates/ma-ts/src/clock.rs` (tests du module), `crates/ma-tr101290/tests/corpus_vbr.rs`

- [ ] **Étape 1 :** ajouter au corpus `bars_vbr`. C'est la recette de la mire `bars` de M7 (`make_bars`), **sans** `-muxrate` ; vérifier avec `verify_bars`.
- [ ] **Étape 2 :** écrire `bars_vbr_no_false_arrival_errors` (`covers("RPT.ARRIVAL.02")`, ainsi que le test unitaire de l'horloge) : sur `bars_vbr`, aucun message 1.3, 1.5 ni 2.5. On garde l'éventuelle 2.3a vraie (PCR à 80 ms), constatée dans 05. Écrire aussi un test unitaire de l'horloge : une image I de 60 fois une P à débit médian ne lève pas le plafond au-delà de ce que les PCR encadrants justifient.
- [ ] **Étape 3 :** lancer les tests. Attendu : ÉCHEC (1.3, 1.5 et 2.5 au paquet 422, d'après 05).
- [ ] **Étape 4 :** corriger `ArrivalClock::ceiling` en suivant superpowers:systematic-debugging. La cause relevée est l'hypothèse « image I de moins de 25 fois une P ». La correction doit garder `dense_burst_advance_is_capped_at_100ms` (tests du module, vers la l. 798) et ses voisins, ou bien les ajuster en le justifiant dans le journal. Garde-fous de M8-0 : `ArrivalClock::median_rate_bps` donne l'écart de multiplexage de l'alignement (`MUX_SKEW_LIMIT_S`, 2 s au débit médian, `segmap::skew_bytes`) ; la correction de `ceiling` ne le change pas (`median_rate_needs_two_intervals` reste vert), `corpus_align` reste vert, et sur `bars_vbr` `TsIndex::epochs(program)` n'a qu'une époque (un flux VBR avance moins que prévu sans rupture ; test `bars_vbr_single_epoch` dans `corpus_vbr.rs`).
- [ ] **Étape 5 :** `cargo nextest run -p ma-ts -p ma-tr101290`, puis `cargo xtask corpus gen`. Attendu : vert.
- [ ] **Étape 6 :** barrer l'entrée de 05 et commit `fix(ma-ts): arrivée extrapolée sur un TS à débit variable`.

### Task 10: `report.mute_after` appliqué tout de suite (report §3.6)

**Fichiers :** `crates/ma-store/src/writer.rs` (lecture du seuil partagé), `crates/ma-store/src/store.rs` (`Store::set_mute_after`), `crates/ma-store/src/report.rs`, `crates/ma-engine/src/engine.rs` (`set_settings_if`), `crates/ma-engine/src/api/settings.rs` (doc du champ), `contract/` (régénéré : la doc du champ est exportée dans `engine-api.ts`)
Exigence couverte : `RPT.MUTE.02` (`covers("RPT.MUTE.02")` sur `mute_after_change_applies_to_next_message`).
Test : `crates/ma-store/tests/mute_after.rs`, `crates/ma-engine/tests/settings_apply.rs`

**Interfaces :** `pub fn set_mute_after(&self, mute_after: Option<u32>)` sur `Store`. Le seuil est un `AtomicU32` partagé entre le `Store` et l'écrivain (`u32::MAX` = `None`), lu à chaque message : aucune commande dans la file de l'écrivain (`WRITE_QUEUE` inchangé, Ruling 12 de M8-0), donc jamais d'attente, même quand la file est pleine pendant l'indexation.

- [ ] **Étape 1 :** tests.
  - `mute_after_change_applies_to_next_message` : avec `mute_after` à 1000, 5 messages identiques passent ; on règle `Some(2)` ; parmi les 5 suivants, 0 passe, et le compteur de sourdine augmente.
  - Côté moteur : `set_settings` avec `report.mute_after` changé, session ouverte ; le store reçoit la nouvelle valeur (crochet de test).
- [ ] **Étape 2 :** lancer. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter. Appel depuis `set_settings_if`, comme `language_changed`, par `media.store()`. Doc du champ : « appliqué aussitôt ».
- [ ] **Étape 4 :** `MA_BLESS=1 cargo nextest run -p ma-engine contract` (doc du champ ; `contract/v1-names.txt` inchangé), puis lancer les tests. Attendu : vert. Barrer l'entrée de 05 (D15).
- [ ] **Étape 5 :** commit `feat(ma-store): sourdine du rapport changée en cours de session`.

### Task 11: lecteur HLS, ouverture d'un manifeste et d'une variante

**Fichiers :**
- Créer : `crates/ma-open/src/ott/hls.rs` (lecteur), `crates/ma-open/src/ott/manifest.rs` (modèle commun pour M8d)
- Créer : `crates/ma-testkit/src/hls.rs` (feature `http` : générateur de fixtures HLS partagé par les Tâches 11, 11b, 12, 13 et 14, M9 du pré-vol)
- Modifier : `crates/ma-open/src/registry.rs` (détection, `MediaFile::ott`, `Registry::open_variant`, `Input.workspace`), `crates/ma-open/src/readers.rs` (`TsReader` : discontinuités, reprise après un segment perdu, arrêt sur `over_budget`), `crates/ma-open/src/messages.rs`
- Test : `crates/ma-open/tests/hls_open.rs`
- Exigences couvertes : `HLS.PARSE.01`, `HLS.PARSE.02`, `HLS.ENC.01`, `SEG.TABLE.02`, `SEG.TABLE.03`, `SEG.MISSING.01`, `SEG.DISC.01`, `WORK.MAX.01`, `PERF.OTT.OPEN.01`, `NET.CANCEL.01`.

**Interfaces :**
- Consomme : Tâches 2 (`Source::resume_after`), 3, 4 (`MAX_TEXT_BYTES`), 5 (`over_budget`), 6, 7 (`VariantRef`, `NetResolver`, `Discontinuities`, `NET_CONNECTIONS`) et 8.
- Produit :
```rust
pub struct OttManifest { pub location: Location, pub format: OttFormat, pub live: bool, pub encrypted: bool, pub variants: Vec<OttVariant>, pub renditions: Vec<OttRendition>, pub findings: Vec<Finding> }
pub enum OttFormat { Hls }                                  // Dash en M8d
pub struct OttVariant { pub id: u32, pub uri: String, pub bandwidth: Option<u64>, pub average_bandwidth: Option<u64>, pub codecs: Option<String>, pub resolution: Option<(u32, u32)>, pub frame_rate: Option<f64>, pub segments: u32, pub duration: f64, pub min_duration: f64, pub max_duration: f64, pub encryption: Option<KeyInfo>, pub live: bool, pub error: Option<NetErrorKind> }
pub struct OttRendition { pub id: u32, pub kind: RenditionKind, pub group_id: String, pub name: String, pub language: Option<String>, pub default: bool, pub autoselect: bool, pub uri: Option<String> }
pub struct OttMedia { pub manifest: Arc<OttManifest>, pub variant: Option<VariantRef>, pub table: Option<Arc<SegmentTable>> }
// MediaFile (registry.rs) : nouveau crochet, défaut None
fn ott(&self) -> Option<&OttMedia> { None }
/// Lit le maître et les playlists médias (corps plafonnés à `MAX_TEXT_BYTES`), sans aucun sondage de segment (< 2 s).
pub fn open_manifest(loc: &Location, resolver: &Arc<dyn Resolver>, cancel: &AtomicBool) -> Result<Arc<OttManifest>, OpenError>;
// Input (registry.rs) reçoit : pub workspace: Option<Arc<Workspace>>   // posé par Registry::open ; lu par TsReader (over_budget)
pub struct VariantInput { pub resolver: Arc<dyn Resolver>, pub cache: Arc<SegCache>, pub cancel: Arc<AtomicBool>, pub workspace: Arc<Workspace> }
impl Registry {
    /// Ouvre une variante ou un rendu **depuis le manifeste déjà lu** (jamais de relecture de playlist, décision 3).
    pub fn open_variant(&self, manifest: &Arc<OttManifest>, which: VariantRef, input: VariantInput, store: Arc<Store>) -> Result<Box<dyn MediaFile>, OpenError>;
}
// ma-testkit (feature "http")
pub struct HlsFixture;   // dossier temporaire : maître + playlists médias + segments découpés d'un TS du corpus
impl HlsFixture {
    pub fn build(spec: &HlsSpec) -> HlsFixture;   // HlsSpec : variantes (source, résolution, BANDWIDTH, CODECS), segments par variante,
                                                  // décalage de PTS par (variante, segment), segments supprimés, DISCONTINUITY, live, clé, DATERANGE/CUE
    pub fn dir(&self) -> &Path;
    pub fn master(&self) -> &str;                 // chemin relatif du maître
}
```
- Décidé :
  - Le registre détecte un HLS quand la tête commence par `#EXTM3U` (après un éventuel BOM), avant la détection TS et ES.
  - Ouvrir une `Location::File` ou `Url` HLS lit la playlist maître puis **chaque playlist média** (en parallèle, `NET_CONNECTIONS`), et rend un `MediaFile` de manifeste : sans piste vidéo, `ott()` rempli, `variant: None`. Une playlist média injoignable donne `OttVariant.error` sans faire échouer l'ouverture.
  - **Analyse d'office** (choix §12) : une playlist média ouverte directement, ou un maître à une seule variante vidéo, ouvre aussitôt sa variante.
  - `Registry::open_variant(manifest, VariantRef::Variant(n), …)` : le registre construit le `SegmentPlan` depuis le manifeste déjà lu, puis la `SegmentedSource` avec `Identity`, le cache de la session et le jeton `cancel` de la session. Il sonde la tête et passe au `TsReader` avec `IndexOptions.discontinuities = table.discontinuities()` et le **même `Arc`** dans `AnalysisOptions.discontinuities` (TR 101 290). Le `MediaFile` rendu a `ott()` rempli, avec `variant: Some(VariantRef::Variant(n))` et `table`. `Location::Variant` n'en est que l'identifiant (titre de session, journal).
  - **Segment perdu pendant l'indexation** : l'indexeur reprend après lui (`resume_after`, Tâches 7 et 8). À la fin de l'indexation (ou à l'arrêt), le `TsReader` lève `ott-segment-lost` (erreur, paramètres `segment`, `uri`, erreur) pour chaque ligne passée à `Missing` pendant la lecture.
  - **AES-128** (décision 10) : pas d'indexation. On rend un `MediaFile` de variante sans piste vidéo, avec la table et le message `ott-encrypted-not-indexed`. En SAMPLE-AES, le conteneur TS est indexé mais le décodage **et la syntaxe vidéo** sont refusés (spec §3.3 : les tranches sont chiffrées), comme pour un codec non pris en charge, avec le message `ott-encrypted-no-decode` ; l'index se fait en `SyntaxLevel::IndexOnly` sans faute rendue.
  - **Rendu audio séparé** (décision 6) : `open_variant(…, VariantRef::Rendition(n), …)` donne la table et les événements, sans indexation de trames, avec le message `ott-audio-rendition-m9` (info).
  - Pendant l'indexation, `TsReader` vérifie `Workspace::over_budget()` (par `Input.workspace` ou `VariantInput.workspace`) toutes les 4 096 entrées ; si c'est vrai, il annule avec le message `store-workspace-full` et garde les résultats partiels.

- [ ] **Étape 1 :** écrire les tests de `hls_open.rs`. Ils utilisent `TestServer` sur une fixture de `HlsFixture` : `ts_ref` découpé en 3 segments par variante, **un maître et deux playlists médias** (2 variantes). Les tests gardent `HlsFixture` après la Tâche 20 (le corpus `hls_ts_ref` sert aux e2e et aux mesures) : rien à réécrire.
  - `master_opens_without_indexing` : `ott().variant` vaut `None`, 2 variantes avec leurs segments, aucune vidéo indexée.
  - `variant_opens_like_ts` : `open_variant(…, VariantRef::Variant(0), …)` donne le même nombre d'images que le TS d'origine, des segments de PTS en nombre égal à 1 + discontinuités déclarées, autant d'époques (`TsIndex::epochs(program)`) et de segments de la piste audio (`Store::track_segments(audio)`), et aucune erreur CC aux jonctions.
  - `media_playlist_auto_analyzed` : ouvrir une playlist média directement donne `variant: Some(VariantRef::Variant(0))`.
  - `variant_never_rereads_playlist` : après `open_manifest`, `open_variant` ne fait aucune requête sur les playlists (journal du serveur).
  - `segment_lost_during_index_continues` (`covers("SEG.MISSING.01")`) : segment 1 dimensionné par `HEAD` puis en 404 au `GET` ; l'indexation va au bout, les images des segments 0 et 2 sont là, une époque s'ouvre au segment 2, le message `ott-segment-lost` cite le segment 1, et aucune erreur CC n'est levée à la reprise.
  - `sample_aes_no_syntax` : variante SAMPLE-AES ; images indexées, aucun message de famille `Syntax`, `ott-encrypted-no-decode` présent.
  - `cancel_token_closes_variant_under_500ms` (`covers("NET.CANCEL.01")`) : `Fault::Stall` sur le segment 2 pendant l'indexation ; lever le jeton de la session arrête l'indexation en moins de 500 ms.
  - Chaque test porte l'ID qu'il vérifie (liste en tête de la tâche).
  - `missing_segment_does_not_fail_variant` (anti-objectif) : avec le segment 1 en 404, l'ouverture réussit, les images des segments 0 et 2 sont là, et il y a un message de segment absent.
  - `unreachable_media_playlist_in_master` : une variante en 404 donne `error: Some(Status(404))`, l'autre reste ouvrable.
  - `aes128_variant_not_indexed` : le message `ott-encrypted-not-indexed` et la table sont présents.
  - `long_vod_opens_fast` (point d'attention 4) : maître de 5 variantes de 1 800 segments chacune (playlists générées par le test ; segments servis par `TestServer` comme un même petit fichier), avec un `Fault::Latency(1 ms)` ; `open_manifest` finit en moins de 2 s et ne télécharge aucun segment.
  - `workspace_full_stops_index` : avec une borne minuscule, l'indexation s'arrête, le message `store-workspace-full` est levé et les images partielles restent consultables ; les dernières restent `Partial` à l'alignement (horizons figés à l'arrêt, comme `stopped_index_freezes_track_horizons` de M8-0), jamais `Complete`.
- [ ] **Étape 2 :** `cargo nextest run -p ma-open hls_open`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter.
- [ ] **Étape 4 :** `cargo nextest run -p ma-open`. Attendu : vert.
- [ ] **Étape 5 :** commit `feat(ma-open): lecteur HLS, ouverture d'un manifeste et d'une variante`.

### Task 11b: reconstitution des segments non listés (décision 12, spec §3.3 bis)

**Fichiers :**
- Créer : `crates/ma-open/src/ott/reconstruct.rs`, `crates/ma-open/src/ott/listing.rs` (dossier et index HTML)
- Modifier : `crates/ma-open/src/ott/hls.rs` (plan de segments), `crates/ma-open/src/registry.rs` (`VariantInput.reconstructed`), `crates/ma-ts/src/index.rs` (`IndexOptions.soft_boundaries`), `crates/ma-tr101290/src/session.rs` (`AnalysisOptions.soft_boundaries`), contrôles CC/PCR de `ma-tr101290` (gravité aux limites reconstituées), `crates/ma-open/src/messages.rs`, `locales/{fr,en}/engine.ftl`
- Test : `crates/ma-open/tests/hls_reconstruct.rs`, `crates/ma-tr101290/tests/soft_boundaries.rs`
- Exigences couvertes : `HLS.RECON.01` à `HLS.RECON.06`.

**Interfaces :**
- Consomme : Tâches 4 (`MAX_TEXT_BYTES`), 6, 7 (`NET_CONNECTIONS`), 8 et 11 (`open_variant`, `VariantInput`, `HlsFixture`).
- Produit :
```rust
pub struct UriPattern { pub prefix: String, pub width: usize, pub suffix: String, pub offset: i64 }   // numéro = seq + offset ; width 0 = sans zéros
pub fn infer_pattern(segments: &[MediaSegment]) -> Option<UriPattern>;   // vérifié sur tous les segments listés
pub enum Discovery { Listing, Probe }
pub struct Reconstructed { pub before: Vec<SegmentPlan>, pub after: Vec<SegmentPlan>, pub via: Discovery }
pub fn reconstruct(listed: &[SegmentPlan], pattern: &UriPattern, resolver: &Arc<dyn Resolver>, cancel: &AtomicBool) -> Result<Reconstructed, IoError>;
pub const RECONSTRUCT_STOP_AFTER: u32 = 3;      // absences de suite qui arrêtent le sondage
pub const RECONSTRUCT_MAX: u32 = 10_000;        // par sens
// VariantInput (Tâche 11) reçoit : pub reconstructed: Option<Arc<Reconstructed>>   // fourni par l'état de manifeste (Tâche 14)
// OttVariant reçoit : pub listed: u32, pub listed_duration: f64   (données de la playlist seulement ; les nombres reconstitués
//                     vivent dans `Reconstructed`, tenu par l'état de manifeste du moteur, Tâche 14)
// IndexOptions et AnalysisOptions reçoivent : pub soft_boundaries: Arc<[u64]>   // limites qui touchent un segment reconstitué ; défaut vide
```
- Décidé :
  - **Quand** (H5 du pré-vol) : la découverte est la **1re phase du contrôle de fond** (Tâche 12), pour chaque playlist média en direct quand le réglage `ott.reconstruct` (Tâche 14, vrai par défaut) est actif ; sur une VOD, à la demande (`ReconstructRequest`, Tâche 14, qui relance seulement cette phase pour la variante). `open_manifest` ne sonde jamais (PERF.OTT.OPEN.01). Le résultat va dans l'état de manifeste du moteur ; `open_variant` le reçoit par `VariantInput.reconstructed` et, si la phase tourne encore pour cette variante, attend sa fin (attente annulable par le jeton de la session). Une variante en `BYTERANGE` donne le message `hls-reconstruct-byterange` (info).
  - **Listage** : `file://` ou chemin, par `read_dir` du dossier du 1er segment ; `http(s)`, par `GET` du dossier (URL du segment sans son dernier élément), corps plafonné à `MAX_TEXT_BYTES` (au-delà : sondage). Si la réponse est du HTML, on garde les `href` qui suivent le motif. Sinon, ou en cas d'échec : sondage par `HEAD` (repli `GET` d'1 octet), `NET_CONNECTIONS` en parallèle.
  - **Durée** : un segment reconstitué n'a pas de durée déclarée. Avant l'indexation de sa variante, l'arbre affiche « n segments reconstitués » (`reconstructed_s: None`, Tâche 14) ; après, la durée mesurée.
  - **Plage** : on part du premier segment listé en descendant, du dernier en montant. Un numéro absent n'arrête pas tout de suite ; `RECONSTRUCT_STOP_AFTER` absences de suite arrêtent. Les absences isolées entre deux présents deviennent des lignes `Missing` reconstituées.
  - **Clé** : celle du 1er segment listé si tous les segments listés ont la même, sinon `key: None` et le message `hls-reconstruct-key-unknown` (avertissement).
  - **Messages** : `hls-reconstructed` (info : variante, nombre avant et après, mode), `hls-reconstruct-no-pattern` (info). Pour un défaut CC, PCR ou PTS levé au 1er paquet **de chaque PID** après une `soft_boundaries` (1er paquet du PID pour la CC, 1er PCR du PID de PCR, 1re unité datée de la piste pour le PTS), la gravité passe d'erreur à avertissement et le paramètre `reconstructed = true` est ajouté (texte « discontinuité éventuellement non déclarée : segment reconstitué »).
  - **`soft_boundaries` ne change que la gravité** : une limite reconstituée n'ouvre ni époque ni segment (contrairement à `discontinuities`, Tâche 8) ; les époques de M8-0 suivent déjà les ruptures réelles de PCR (recul, saut de plus d'1 s), et l'alignement reste sûr sans déclaration.

- [ ] **Étape 1 :** écrire les tests de `hls_reconstruct.rs` sur `TestServer` :
  - `pattern_zero_padded` : `seg_0412.ts`…`seg_0414.ts` avec les séquences 412 à 414 donnent `prefix "seg_"`, `width 4`, `offset 0`.
  - `pattern_offset_and_query` : `chunk-12.ts?x=1` avec la séquence 2 donne `offset 10`, suffixe `.ts?x=1`.
  - `pattern_absent_for_hashed_names` : noms en empreinte, `None` et message.
  - `probe_finds_older_and_newer` : 10 segments sur le serveur, fenêtre 4 à 6 listée ; `before` contient 1 à 3 (et 0 s'il existe), `after` contient 7 à 9, `via == Probe`.
  - `listing_used_when_index_html` : le serveur rend une page d'index ; `via == Listing`, et aucune requête `HEAD` pour les numéros listés.
  - `stops_after_three_absences` : 5 est présent, 4 à 2 absents, 1 présent ; la plage s'arrête à 5.
  - `isolated_gap_is_missing_row` : 3 absent entre 2 et 4 présents ; une ligne `Missing` reconstituée.
  - `byterange_variant_not_reconstructed`.
  - `boundary_defect_downgraded` : saut de CC à la limite entre un segment reconstitué et un segment listé ; message en avertissement avec `reconstructed = true`. Le même saut entre deux segments listés reste une erreur (décision 8).
  - (`soft_boundaries.rs`, ma-tr101290) `soft_boundary_downgrades_first_packet_of_each_pid` : `AnalysisOptions.soft_boundaries` = [b] ; l'audio reprend 40 paquets après b avec un saut de CC : avertissement `reconstructed = true` ; un 2e saut plus loin sur le même PID reste une erreur ; aucune époque nouvelle n'est ouverte en b.
  - `listing_over_cap_falls_back_to_probe` : page d'index de plus de `MAX_TEXT_BYTES` ; `via == Probe`.
  - `cancel_during_probe_under_500ms`.
  - Les tests portent `HLS.RECON.01` (motif), `HLS.RECON.02` (listage), `HLS.RECON.03` (sondage, arrêt, absences), `HLS.RECON.04` (déclenchement, BYTERANGE), `HLS.RECON.05` (clé, durée), `HLS.RECON.06` (rétrogradation).
- [ ] **Étape 2 :** `cargo nextest run -p ma-open hls_reconstruct`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter. `open_variant` (Tâche 11) construit son `SegmentPlan` avec `VariantInput.reconstructed` : `before`, puis les listés, puis `after`. `soft_boundaries` reçoit l'octet virtuel de début de chaque segment reconstitué et du segment qui suit le dernier reconstitué avant la fenêtre ; elle n'est lue que par les messages, jamais par `Epochs` ni par les segments de piste. Ajouter les tests unitaires du gestionnaire d'`href` (guillemets simples ou doubles, liens relatifs, `../` ignoré).
- [ ] **Étape 4 :** `cargo nextest run -p ma-open -p ma-ts -p ma-tr101290`. Attendu : vert.
- [ ] **Étape 5 :** commit `feat(ma-open): reconstitution des segments non listés d'une variante`.

### Task 12: contrôle des manifestes (analyse de fond)

> **Révisé en M8d (Tâche 19, lot 2)** ; les exigences `HLS.CHECK.04` à `.11` et `.14` font foi. Débit crête sur des groupes de segments contigus de 0,5 à 1,5 durée cible (RFC 8216 §4.1), et non segment par segment ; segments appariés par rang en VOD, par numéro en direct, avec le décalage constant que montrent les instants (RFC 8216 §6.3.2, `ControlEvent::AlignmentShift`) ; base de l'alignement remplacée si aucune de ses têtes n'est lisible (`ControlEvent::AlignmentBase`) ; durées et nombres comparés même si tout est chiffré ; inits et playlists médias injoignables signalés ; messages bornés par variante.

**Fichiers :**
- Créer : `crates/ma-open/src/ott/control.rs`, `crates/ma-open/src/ott/head_probe.rs`
- Modifier : `crates/ma-store/src/runs.rs` (`RunKind::Manifest`, 4e emplacement), `crates/ma-engine/src/api/job.rs` (`AnalysisKind::Manifest`), `crates/ma-engine/src/convert.rs`, `crates/ma-engine/src/transport.rs` (`KINDS`), `crates/ma-engine/src/launch.rs`, `crates/ma-open/src/messages.rs`, `locales/{fr,en}/engine.ftl`, `contract/` (régénéré : `AnalysisKind::Manifest`)
- Test : `crates/ma-open/tests/hls_control.rs`
- Exigences couvertes : `HLS.CHECK.04` à `HLS.CHECK.11`, `HLS.CHECK.15`, `HLS.RECON.04`, `HLS.RECON.07` (marqueur `reconstructed` des messages), `NET.CANCEL.01`.

**Interfaces :**
- Consomme : Tâches 4 (`MAX_TEXT_BYTES`, plafonds), 6, 7 (`NET_CONNECTIONS`), 11 (`OttManifest`, `HlsFixture`) et 11b (`infer_pattern`, `reconstruct`).
- Produit :
```rust
/// Ce que le contrôle produit au fil de l'eau (résultats partiels consultables, spec §3.3).
pub enum ControlEvent {
    Reconstructed { variant: u32, result: Arc<Reconstructed> },   // phase 1 (H5), avant tout sondage de la variante
    Message(Message),
    Alignment { seq: u64, variant: u32, first_pts: Option<i64>, frame_duration: Option<i64> },
    Progress(f32),                                                // croissante, de 0 à 1
}
pub struct ControlOptions { pub reconstruct_live: bool, pub only: Option<u32> /* une variante : reconstitution à la demande */ }
pub struct ManifestControl;
impl ManifestControl {
    /// Phase 1 : reconstitution (playlists en direct si `reconstruct_live`, ou la variante `only`) ; phase 2 : sondages.
    /// Rend chaque résultat par `sink` dès qu'il est connu ; s'arrête sur `cancel` en < 500 ms.
    pub fn run(manifest: &OttManifest, opts: &ControlOptions, resolver: &Arc<dyn Resolver>, cancel: &AtomicBool, sink: &mut dyn FnMut(ControlEvent));
}
/// Table d'alignement entre variantes, tenue par l'état de manifeste du moteur (Tâche 14) à partir des `ControlEvent::Alignment`.
pub struct AlignmentTable { pub variants: Vec<u32> /* variantes vidéo, ordre du maître */, pub base: u32 /* variante de base */ }
impl AlignmentTable {
    pub fn record(&mut self, seq: u64, variant: u32, first_pts: Option<i64>, frame_duration: Option<i64>);
    pub fn len(&self) -> u32;                                                     // numéros de séquence connus
    /// Écarts à la variante de base (ms) et hors tolérance, pour `tolerance_ms` (0 = demi-durée d'image mesurée, à défaut 20 ms).
    pub fn rows(&self, from: u32, count: u32, tolerance_ms: f64) -> Vec<AlignmentRowData>;
}
pub struct AlignmentRowData { pub seq: u64, pub reconstructed: bool, pub starts_s: Vec<Option<f64>>, pub offsets_ms: Vec<Option<f64>>, pub out_of_tolerance: Vec<bool> }
pub struct HeadProbe { pub first_pts: Option<i64>, pub first_is_rap: Option<bool>, pub codec: Option<Codec>, pub profile_level: Option<(u8, u8)>, pub resolution: Option<(u32, u32)>, pub frame_duration: Option<i64> }
pub struct NeedMore;
/// TS. `Err(NeedMore)` : le 1er PES vidéo daté n'est pas dans `bytes` ; l'appelant élargit (64 Kio, puis par doublement)
/// jusqu'à `HEAD_PROBE_BYTES`, puis rend ce qu'il a.
pub fn probe_head(bytes: &[u8]) -> Result<HeadProbe, NeedMore>;
pub const HEAD_PROBE_BYTES: u64 = 512 * 1024;
```
- Décidé : les messages portent `Family::Hls` ; sous-famille `"Manifest"` pour les contrôles entre variantes, `"Segments"` pour les sondages. Ils sont rattachés à la variante par un paramètre `variant`, et au segment par `segment` (index) et `uri`. En plus des `findings` de la Tâche 6, le contrôle produit :
  - `hls-duration-mismatch` (avertissement) : la durée totale de deux variantes vidéo diffère de plus d'un `TARGETDURATION` ;
  - `hls-segment-count-mismatch` (avertissement) : le nombre de segments diffère entre variantes vidéo alors que les durées concordent ;
  - `hls-segment-unreachable` (erreur) : `HEAD`, ou `GET` de la plage du début si `HEAD` est refusé ; paramètres `uri` et erreur ;
  - `hls-segment-misaligned` (erreur si `EXT-X-INDEPENDENT-SEGMENTS`, sinon avertissement) : premier PTS du segment k d'une variante vidéo séparé de celui de la variante de base de plus que la tolérance **en vigueur au moment du contrôle** (`ott.align_tolerance_ms` ; 0 = demi-durée d'image mesurée par `HeadProbe.frame_duration`, 20 ms si elle est inconnue), notée en paramètre `tolerance_ms`. Le message reste tel quel si le réglage change ensuite ; la page d'alignement (Tâche 14) suit, elle, le réglage courant, et la doc du réglage le dit ;
  - `hls-segment-not-rap` (erreur si `EXT-X-INDEPENDENT-SEGMENTS`, sinon rien) : la 1re unité vidéo du segment n'est pas une RAP ;
  - `hls-codecs-mismatch` (avertissement) : la famille de codec ou le profil et niveau déclarés dans `CODECS` (`avc1.PPCCLL`, `hvc1.…`) diffèrent de ceux de la tête du 1er segment ;
  - `hls-resolution-mismatch` (avertissement) ;
  - `hls-bandwidth-exceeded` (avertissement) : débit crête mesuré (taille d'un segment × 8 / durée déclarée) supérieur à `BANDWIDTH` × 1,10 ; `hls-average-bandwidth-off` (avertissement) : écart de plus de 10 % avec `AVERAGE-BANDWIDTH`.

  Les segments reconstitués (Tâche 11b) entrent dans le sondage, l'alignement et le débit ; leurs messages portent `reconstructed = true`.

  **Table d'alignement entre variantes** : le contrôle garde en mémoire, pour chaque numéro de séquence et chaque variante vidéo, le premier PTS mesuré (`AlignmentTable`, tenue par l'état de manifeste du moteur, Tâche 14). La tolérance vient du réglage `ott.align_tolerance_ms` (0 = demi-durée d'image mesurée, 20 ms si elle est inconnue). Elle porte sur l'écart entre débuts de segment de **variantes différentes** et n'a rien à voir avec l'écart de multiplexage de M8-0 (`MUX_SKEW_LIMIT_S`, 2 s, pistes d'un même programme) : la doc du réglage, les exigences `HLS.CHECK.*` et les libellés le disent (« Alignement des segments »). Les écarts sont comptés par rapport à la **variante de base** (la 1re variante vidéo analysable dans l'ordre du maître), pour ne pas confondre avec la « vidéo par défaut du programme » de M8-0. La table sert l'onglet Variantes et le sous-onglet Alignement (Tâche 14).

  **Durée de vie** (H4 du pré-vol) : le contrôle tourne une fois par ouverture de manifeste, en priorité de fond, sans passe de fichier (`file_pass: false`), sur un fil rattaché à l'**état de manifeste** du moteur (Tâche 14), pas à une base. Son drapeau d'annulation est levé à l'ouverture d'un **autre** contenu ou à la fermeture, jamais par `analyze_variant`. `RunKind::Manifest` est le run de **chaque base de session** où l'état de manifeste recopie les messages au fil de l'eau (ceux déjà produits à la création de la session, puis les suivants) ; le run d'une base est « en cours » tant que le contrôle tourne. Le contrôle fait au plus `NET_CONNECTIONS` requêtes simultanées (vérifié sur le journal du `TestServer`).

- [ ] **Étape 1 :** écrire les tests de `hls_control.rs`. Chaque faute est construite par `HlsFixture` (Tâche 11) : variante décalée par un segment de PTS différent, `CODECS` faux, `BANDWIDTH` trop bas, un segment en 404, `INDEPENDENT-SEGMENTS` avec un segment qui commence par une P.
  - `clean_manifest_no_message`.
  - Un test par message ci-dessus, sur le bon segment et la bonne variante.
  - `probe_head_reads_first_pts_and_rap` : sur `ts_ref` ; sur les 1 000 premiers octets, `Err(NeedMore)`.
  - `control_cancel_under_500ms` : `Fault::Stall` sur tous les segments.
  - `control_reports_progress_monotonic`.
  - `control_partial_results_streamed` : avec `Fault::Latency(200 ms)` sur la 2e variante, le `sink` reçoit les messages de la 1re avant la fin du contrôle.
  - `live_reconstruction_first` : playlist en direct sur `HlsFixture` (fenêtre 4 à 6, segments 1 à 9) ; le 1er événement de la variante est `Reconstructed` ; ses segments reconstitués sont sondés et leurs messages portent `reconstructed = true`.
  - `alignment_table_rows` : `AlignmentTable::rows` avec la tolérance 0 (auto) et 50 ms sur un décalage de 40 ms.
  - `concurrency_capped` : jamais plus de `NET_CONNECTIONS` requêtes en vol au journal du serveur.
  - Chaque test porte l'ID du contrôle qu'il vérifie (`HLS.CHECK.04` durée, `05` nombre, `06` injoignable, `07` alignement, `08` RAP, `09` CODECS, `10` RESOLUTION, `11` débit, `15` tâche de fond, annulation et progression ; `HLS.RECON.04`/`HLS.RECON.07` pour la reconstitution).
- [ ] **Étape 2 :** `cargo nextest run -p ma-open hls_control`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter, y compris `RunKind::Manifest` et ses correspondances (slot 3, code, tableau `LiveRuns.current` à 4, `AnalysisKind`, convert, transport, launch). Si `RunKind::Manifest` touche le schéma des runs, le passage de `SCHEMA_VERSION` se fait une seule fois pour la branche (14 → 15, Tâche 13) ; noter dans le journal la tâche qui l'a fait.
- [ ] **Étape 4 :** `MA_BLESS=1 cargo nextest run -p ma-engine contract` (`AnalysisKind::Manifest` ; `contract/v1-names.txt` seulement complété), puis `cargo nextest run -p ma-open -p ma-store -p ma-engine`. Attendu : vert.
- [ ] **Étape 5 :** commit `feat(ma-open): contrôle des manifestes HLS`.

### Task 13: événements (ID3, SCTE-35, `EXT-X-DATERANGE`, `CUE`) et cohérence

**Fichiers :**
- Créer : `crates/ma-store/src/events.rs` (table et requêtes), `crates/ma-ts/src/events.rs` (relevé des événements sur les unités de piste)
- Modifier : `crates/ma-store/src/schema.rs` (table d'événements ; `SCHEMA_VERSION` 14 → 15, sauf si la Tâche 12 l'a déjà fait : un seul passage pour la branche), `crates/ma-store/src/store.rs` (test de version, vers la l. 1579), `crates/ma-store/src/writer.rs`, `crates/ma-ts/src/tracks.rs` (appel du relevé à la fin d'une unité ID3 ou SCTE-35), `crates/ma-ts/src/structure.rs` (`EsInfo` : marque ID3), `crates/ma-ts/src/index.rs` (`publish_units` : événements joints à l'envoi), `crates/ma-open/src/ott/hls.rs` (événements de manifeste), `crates/ma-open/src/ott/control.rs` (cohérence après indexation), `crates/ma-open/src/messages.rs`, `locales/{fr,en}/engine.ftl`
- Test : `crates/ma-store/tests/events.rs`, `crates/ma-ts/tests/events.rs`, `crates/ma-open/tests/hls_events.rs`
- Exigences couvertes : `SEG.EVENT.01`, `SEG.EVENT.02`, `SEG.EVENT.03`.

**Interfaces :**
- Consomme : pistes et unités de M8-0 (`TrackKind::Data` pour les PES ID3, `TrackKind::Scte35` à unités `UnitKind::Section`, chacune avec ses `TrackSegment`), `TsIndex::aligned` et ses règles `StartsIn` / `LastAtOrBefore`.
- Produit :
```rust
// ma-store
pub enum EventKind { Id3, Scte35Section, HlsDateRange, HlsCue }   // M8b ajoute Emsg, Emib
pub enum EventSource { Bytes { offset: u64, pid: u16, seg: u32 /* segment de piste (TrackSegment) */ }, ManifestLine { line: u32 } }
pub struct EventRow { pub seq: u64, pub kind: EventKind, pub source: EventSource, pub segment: Option<u32> /* segment HLS : stocké pour un événement de manifeste seulement ; pour un événement d'octets, rempli à la lecture par le moteur (SegmentTable::locate) */, pub pts: Option<i64> /* repère de sa piste, affichage seulement */, pub time_s: Option<f64>, pub duration_s: Option<f64>, pub scheme: Option<String>, pub value: Option<String>, pub id: Option<String>, pub payload: Vec<u8>, pub placed: bool }
impl Store {
    pub fn put_events(&self, rows: Vec<EventRow>);                                   // par l'écrivain
    /// `filter` : événements d'un segment HLS = ceux de manifeste de ce segment + ceux d'octets dans sa plage virtuelle.
    pub fn events(&self, lane: ReadLane, from: u64, count: u32, filter: Option<EventFilter>) -> Result<Vec<EventRow>, StoreError>;
    pub fn event_count(&self, lane: ReadLane, filter: Option<EventFilter>) -> Result<u64, StoreError>;
    pub fn events_at(&self, lane: ReadLane, units: &[(u16, u64)] /* (pid, offset) des unités alignées */) -> Result<Vec<EventRow>, StoreError>;
}
pub struct EventFilter { pub segment: u32, pub bytes: Range<u64> /* SegmentTable : virt du segment */ }
// ma-ts
pub(crate) struct EventTap;   // appelé par les unités de piste déjà découpées : piste Data de stream_type 0x15 avec metadata_descriptor 'ID3 ' ⇒ Id3 ; piste Scte35 ⇒ Scte35Section
```
- Décidé :
  - **Pas de second assemblage** : ID3 (stream_type 0x15) est déjà une piste `TrackKind::Data` à unités PES horodatées et SCTE-35 une piste `TrackKind::Scte35` à unités `Section` (`tracks.rs`), chacune avec ses segments de piste. Le relevé ne relit pas la PMT et ne réassemble rien : il garde, pour chaque unité de ces pistes, l'`offset`, la piste, le `seg` de l'unité (repère de piste) et sa charge utile (≤ 4 096 octets) déjà découpée. Une charge plus longue est tronquée, et la taille d'origine notée. L'identification ID3 (`metadata_descriptor` de format `ID3 `) s'ajoute aux informations de flux que `StructureBuilder` tire déjà de la PMT (champ optionnel ajouté à `EsInfo`), sans second analyseur de PMT.
  - **Aucun décodage SCTE-35** (M10).
  - **Placement sur les images** : les événements actifs d'une image se trouvent par l'alignement de M8-0 (`TsIndex::aligned` : `StartsIn` pour SCTE-35 et les sections, `LastAtOrBefore` ou `StartsIn` pour les PES de données selon la règle de la piste), puis `Store::events_at` sur les (pid, offset) des unités rendues. **Jamais par comparaison de PTS bruts** : de part et d'autre d'une discontinuité, les repères diffèrent.
  - Placement d'un événement dans les segments HLS : par l'octet, à travers `SegmentTable::locate`, **à la lecture** (le relevé de `ma-ts` ne connaît pas la table ; M4 du pré-vol). Le filtre par segment passe par `EventFilter` (plage `offset` indexée, plus `segment` des événements de manifeste). Placement d'un événement de manifeste : `segment` de la balise ; `time_s` = début déclaré de ce segment, ou `START-DATE` moins `PROGRAM-DATE-TIME` du segment quand les deux existent ; `placed = false` si aucun des deux n'est possible. Un événement de manifeste est rendu pour les images de son segment (`FrameData.segment`).
  - **Écrivain** : les événements sont envoyés en lots pleins (`MAX_BATCH_ROWS`), joints à l'envoi de publication des unités (`publish_units`, un seul envoi par publication, comme le correctif du Ruling 12 de M8-0), jamais un petit lot par publication. `WRITE_QUEUE` inchangé.
  - **Schéma** : `SCHEMA_VERSION` passe de `"14"` (M8-0 : `track_segments`, index partiel des unités sans instant) à `"15"` ; un seul passage de version pour la branche (si la Tâche 12 a touché le schéma des runs, elle a déjà fait ce passage : le noter). Les requêtes d'événements sont contrôlées par un test de plans de requête comme `unit_queries_use_their_indexes` (`crates/ma-store/src/units.rs`).
  - **Cohérence** (décision 7), faite à la fin de l'indexation de la variante et écrite comme un lot de la `RunKind::Manifest` de cette base. Déclenchement : le `TsReader` d'une variante (Tâche 11) appelle `control::coherence(&OttMedia, &Store)` quand son index est terminé (ou arrêté), sur le fil de l'index ; pas de crochet du moteur :
    - `hls-cue-without-scte35` (avertissement) : une `CUE-OUT` ou un `SCTE35-OUT` sur le segment k sans section SCTE-35 dans les segments k-1 à k, alors que la variante a un PID SCTE-35 ;
    - `hls-scte35-not-declared` (info) : une section SCTE-35 sans balise de manifeste dans le même segment ni le précédent.

- [ ] **Étape 1 :** écrire les tests.
  - `events_roundtrip_and_page` : 10 000 événements, page de 200 à partir de `seq` 5 000, filtre `EventFilter` (événements d'octets dans la plage et de manifeste du segment).
  - `event_queries_use_their_indexes` (tests du module `crates/ma-store/src/events.rs`) : `EXPLAIN QUERY PLAN` des requêtes de page, de compte et de `events_at` sans parcours de table.
  - Le test existant de version de `store.rs` (assertion sur `schema::SCHEMA_VERSION`, vers la l. 1579) lit `"15"`.
  - `tap_finds_id3_and_scte35` : un TS construit avec un PID ID3 (PMT avec `metadata_descriptor`) et un PID SCTE-35 ; offsets, pistes et `seg` justes ; charge tronquée à 4 096 octets.
  - `events_follow_alignment_across_discontinuity` : un SCTE-35 et un ID3 de part et d'autre d'une discontinuité déclarée (Tâche 8) ; chaque image ne rend que les événements de son côté, même quand les PTS bruts des deux côtés se recouvrent (`covers("SEG.EVENT.01")`, `covers("DATA.ALIGN.01")`).
  - `manifest_events_placed` : `DATERANGE` avec et sans `PROGRAM-DATE-TIME` ; `placed` comme attendu.
  - `cue_without_scte35_warns`, `scte35_not_declared_info` (`covers("SEG.EVENT.03")`) ; `manifest_events_placed` porte `SEG.EVENT.02` ; `tap_finds_id3_and_scte35` porte `SEG.EVENT.01`.
- [ ] **Étape 2 :** lancer. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter. Le relevé tourne pour toute ouverture TS, pas seulement les variantes : un TS local porte aussi des ID3 et du SCTE-35.
- [ ] **Étape 4 :** `cargo nextest run -p ma-store -p ma-ts -p ma-open`, puis le banc de la passe d'indexation : `cargo run --release -p ma-ts --example index_bench -- --file <f> --align-steps 200 --json <out>` sur `mpts_long` et `uhd_big`, 3 exécutions entrelacées contre `main`, médiane, charge relevée (`docs/17-mesures-m8-0.md` §1) ; taille de base jugée sur le contenu après `wal_checkpoint(TRUNCATE)` (Ruling 13). Attendu : vert, surcoût ≤ 10 %.
- [ ] **Étape 5 :** commit `feat: événements des segments et du manifeste, cohérence`.

### Task 14: API du moteur (URL, variante, segments, événements, espace de travail, réglages)

**Fichiers :**
- Modifier : `crates/ma-engine/src/api/methods.rs`, `api/mod.rs`, `api/ts.rs`, `api/settings.rs`, `api/structure.rs`, `api/frames.rs`, `api/report.rs`, `api/event.rs`, `api/job.rs`, `crates/ma-engine/src/engine.rs`, `session.rs`, `settings.rs` (`bounds`), `structure.rs`, `convert.rs`, `events.rs`
- Créer : `crates/ma-engine/src/api/ott.rs`, `crates/ma-engine/src/ott.rs`
- Créer : `crates/ma-engine/src/manifest_state.rs` (état de manifeste partagé, H4 du pré-vol)
- Modifier : `crates/ma-engine/examples/record_mock.rs` (scénario `hls_ts`), `contract/` (régénéré), `contract/recordings/` (`cargo xtask mock record`)
- Test : `crates/ma-engine/tests/ott_api.rs`
- Exigences couvertes : `RPT.POS.01`, `SEG.TABLE.01`, `SEG.TABLE.03`, `SEG.EVENT.01`, `SEG.EVENT.02`, `HLS.CHECK.07`, `HLS.CHECK.15`, `HLS.RECON.04`, `HLS.RECON.07`, `NET.HTTP.04`, `NET.TLS.02`, `NET.CANCEL.01`, `WORK.MAX.01`, `WORK.EMPTY.01`, `PERF.OTT.OPEN.01`.

**Interfaces :**
- Consomme : Tâches 4, 5, 7 (`NetResolver`, `VariantRef`), 11 (`open_variant`, `HlsFixture`), 11b (`Reconstructed`), 12 (`ManifestControl`, `ControlEvent`, `AlignmentTable`) et 13 (`EventFilter`).
- Produit, côté moteur (non exposé) :
```rust
/// Tenu par `Arc`, partagé par toutes les sessions ouvertes sur ce manifeste (manifeste, puis variantes successives).
pub(crate) struct ManifestState {
    pub manifest: Arc<OttManifest>,
    pub messages: Mutex<Vec<Message>>,                       // contrôle + findings, au fil de l'eau
    pub alignment: Mutex<AlignmentTable>,
    pub reconstructed: Mutex<HashMap<u32, Arc<Reconstructed>>>,
    pub control_cancel: Arc<AtomicBool>,                      // levé à l'ouverture d'un autre contenu ou à la fermeture, pas par analyze_variant
    pub control_done: Signal,                                 // ma-core, Tâche 2
    pub sinks: Mutex<Vec<Weak<Store>>>,                      // bases des sessions vivantes : recopie des messages (run RunKind::Manifest)
}
```
- Produit (requêtes JSON, ajoutées à `with_json_methods!`) :
```rust
pub struct OpenUrlRequest { pub url: String }                                            // open_url -> SessionId
pub struct AnalyzeVariantRequest { pub session: SessionId, pub variant: Option<u32> }     // analyze_variant -> SessionId (nouvelle session, manifeste gardé) ; None = retour au manifeste seul, accepté aussi sur une session dérivée en ouverture dont il annule l'attente (Ruling 27)
pub struct AnalyzeRenditionRequest { pub session: SessionId, pub rendition: u32 }         // analyze_rendition -> SessionId
pub struct SegmentsRequest { pub session: SessionId, pub from: u32, pub count: u32 }      // segments -> Reply<SegmentPage>
pub struct SegmentDetailRequest { pub session: SessionId, pub segment: u32 }              // segment_detail -> Reply<SegmentDetail>
pub struct EventsRequest { pub session: SessionId, pub from: u64, pub count: u32, pub segment: Option<u32> } // events -> Reply<EventPage>
pub struct OttMarksRequest { pub session: SessionId, pub buckets: u32 }                   // ott_marks -> Reply<OttMarks>
pub struct ReconstructRequest { pub session: SessionId, pub variant: u32 }               // reconstruct -> SessionId (variante rouverte avec ses segments reconstitués)
pub struct ManifestTextRequest { pub session: SessionId, pub playlist: ManifestRef }      // manifest_text -> Reply<ManifestText>
pub struct VariantsRequest { pub session: SessionId }                                    // variants -> Reply<VariantsSummary>
pub struct AlignmentRequest { pub session: SessionId, pub from: u32, pub count: u32 }     // alignment -> Reply<AlignmentPage>
pub struct WorkspaceUsageRequest {}                                                       // workspace_usage -> WorkspaceUsageView
pub struct EmptyWorkspaceRequest {}                                                       // empty_workspace -> CleanupSummary (refus typé si un contenu est ouvert)
// vues (api/ott.rs)
pub enum SegmentStateName { Unread, Cached, Read, Missing }                       // serde snake_case
pub enum SegmentMarkName { Discontinuity, InitChange, PeriodChange, AfterMissing }
pub struct SegmentView { pub index: u32, pub seq: u64, pub uri: String, pub reconstructed: bool, pub start_s: Option<f64> /* None : reconstitué pas encore indexé */, pub duration_s: Option<f64>, pub measured: bool /* durée mesurée (segment reconstitué) */, pub size: Option<u64>, pub state: SegmentStateName, pub error: Option<String> /* NetErrorKind, ex. « 404 » */, pub led: NodeState, pub errors: u64, pub warnings: u64, pub events: u32, pub first_frame: Option<u32>, pub marks: Vec<SegmentMarkName> }
pub struct SegmentPage { pub total: u32, pub rows: Vec<SegmentView> }
/// Paquet marquant d'un segment TS (PAT/PMT en tête, paquets d'événements) ; aucune vue de paquet n'existe encore dans l'API.
pub struct PsiPacketView { pub offset: u64, pub packet: u64, pub pid: u16, pub table: String /* « PAT », « PMT », « SCTE-35 », « ID3 » : noms normatifs */, pub version: Option<u8> }
pub struct SegmentDetail { pub index: u32, pub psi: Vec<PsiPacketView>, pub events: Vec<EventView> }   // M8b : boîtes ; psi borné aux 64 premiers paquets marquants
pub enum EventKindName { Id3, Scte35Section, HlsDateRange, HlsCue }
pub enum EventSourceView { Bytes { offset: u64, track: u32 }, Manifest { line: u32 } }   // Ruling 15 : piste sur 32 bits
pub struct EventView { pub seq: u64, pub kind: EventKindName, pub source: EventSourceView, pub segment: Option<u32>, pub frame: Option<u32>, pub time_s: Option<f64>, pub duration_s: Option<f64>, pub scheme: Option<String>, pub value: Option<String>, pub id: Option<String>, pub payload_hex: String, pub placed: bool }
pub struct EventPage { pub total: u64, pub rows: Vec<EventView> }
pub struct OttEventBucket { pub fraction: f64, pub count: u32, pub seq: u64 /* 1er événement de la case : cible du clic */, pub manifest: bool /* au moins un événement de manifeste */ }
/// Fractions de la ressource virtuelle (par octet), mêmes 2 000 cases que `markerBuckets` (`app/src/components/PositionBar/position.ts`).
pub struct OttMarks { pub boundaries: Vec<f64>, pub events: Vec<OttEventBucket>, pub reconstructed: Vec<(f64, f64)> /* zones de segments reconstitués, à teinter */ }
pub enum ManifestRef { Master, Variant(u32), Rendition(u32) }
pub enum ManifestLineKind { Original { line: u32 }, Reconstructed { segment: u32 } }
pub struct ManifestLine { pub kind: ManifestLineKind, pub text: String, pub errors: u32, pub warnings: u32, pub infos: u32 }   // compteurs : messages dont `manifest.line` est cette ligne
pub struct ManifestText { pub uri: String, pub lines: Vec<ManifestLine> }   // texte d'origine intact ; lignes reconstituées (#EXTINF mesuré + URI) insérées à leur place
pub struct VariantSummaryRow { pub variant: u32, pub label: String, pub bandwidth: Option<u64>, pub resolution: Option<(u32, u32)>, pub codecs: Option<String>, pub segments: u32, pub listed_s: f64, pub reconstructed_s: f64, pub led: NodeState, pub errors: u64, pub warnings: u64, pub encrypted: bool, pub error: Option<String>, pub analyzed: bool, pub misaligned: u32 /* segments hors tolérance */ }
pub struct VariantsSummary { pub variants: Vec<VariantSummaryRow>, pub renditions: Vec<RenditionSummaryRow>, pub tolerance_ms: f64 }
pub enum RenditionKindName { Audio, Video, Subtitles, ClosedCaptions }
pub enum OttFormatName { Hls }                                                    // Dash en M8d
pub struct RenditionSummaryRow { pub rendition: u32, pub kind: RenditionKindName, pub name: String, pub language: Option<String>, pub group_id: String, pub led: NodeState, pub analyzed: bool }
pub struct AlignmentRow { pub seq: u64, pub reconstructed: bool, pub starts_s: Vec<Option<f64>> /* par variante, ordre de `variants` */, pub offsets_ms: Vec<Option<f64>> /* écart à la variante de base (Tâche 12) */, pub out_of_tolerance: Vec<bool> }
pub struct AlignmentPage { pub variants: Vec<u32>, pub base: u32, pub total: u32, pub rows: Vec<AlignmentRow>, pub tolerance_ms: f64 }
pub struct WorkspaceUsageView { pub used_bytes: u64, pub max_bytes: Option<u64>, pub free_disk_bytes: Option<u64>, pub can_empty: bool }
pub struct CleanupSummary { pub removed_files: u32, pub freed_bytes: u64 }          // n'existe pas encore : d'après `ma_store::CleanupReport`
// ajouts optionnels à des types existants
NodeKind::Manifest { format: OttFormatName, live: bool, encrypted: bool }
NodeKind::Variant { variant: u32, bandwidth: Option<u64>, resolution: Option<(u32, u32)>, codecs: Option<String>, analyzed: bool, encrypted: bool, error: Option<String>, listed_s: Option<f64>, reconstructed: Option<u32> /* segments reconstitués connus */, reconstructed_s: Option<f64> /* None tant que leur durée n'est pas mesurée */ }
NodeKind::Rendition { rendition: u32, kind: RenditionKindName, language: Option<String>, name: String, analyzed: bool }
FrameData.segment: Option<SegmentBrief>        // { index, seq, uri }
FrameData.events: Option<Vec<EventView>>       // actifs pour l'image : unités ID3/SCTE-35 rendues par l'alignement de M8-0, événements de manifeste de son segment (Tâche 13)
ReportRow.segment: Option<u32>                 // la ligne du rapport s'appelle `ReportRow` (api/report.rs) ; il n'y a pas de `MessageView`
ReportRow.manifest: Option<ManifestPos>        // pub struct ManifestPos { pub playlist: ManifestRef, pub line: u32 } : d'après les paramètres `playlist` et `line` (Tâche 6)
Event::TlsInsecure { session: SessionId, host: String }
// réglages
pub struct NetworkSettings { pub connect_timeout_ms: u32 /*3000, 100..=60000*/, pub read_timeout_ms: u32 /*10000, 500..=120000*/, pub retries: u8 /*2, 0..=5*/, pub ca_file: Option<String>, pub insecure_tls: bool /*false*/ }
pub struct WorkspaceSettings { pub max_size_mib: u32 /*20480, 1024..=1048576*/ }
pub struct OttSettings { pub reconstruct: bool /*true*/, pub align_tolerance_ms: u32 /*0 = auto, 0..=1000 ; alignement des segments entre variantes, sans rapport avec MUX_SKEW_LIMIT_S*/ }
Settings.network: Option<NetworkSettings>, Settings.workspace: Option<WorkspaceSettings>, Settings.ott: Option<OttSettings>   // #[ts(optional = nullable)]
```
- Décidé :
  - **État de manifeste** (H4) : `open_url` ou `open` d'un manifeste crée un `ManifestState` et lance le contrôle (Tâche 12) sur un fil qui lui est rattaché. `analyze_variant`, `analyze_rendition` et `reconstruct` ferment la session courante comme `open` le fait, **sans lever `control_cancel`**, puis ouvrent la nouvelle session par `Registry::open_variant` sur le même `Arc<OttManifest>` (aucune relecture de playlist, H3). La nouvelle base reçoit les messages déjà produits, puis les suivants (`sinks`), dans son run `RunKind::Manifest`. L'ouverture d'un autre contenu, ou la fermeture sans changement de variante, lève `control_cancel`.
  - **Jeton de session** (H2) : chaque session a un `Arc<AtomicBool>` levé à sa fermeture (y compris par un changement de variante). À chaque ouverture, le moteur construit un `NetResolver` de session (`HttpClient` depuis `NetworkSettings`, ce jeton, `files` = `EngineOptions.resolver`, gardé pour les fichiers et les tests) ; `SegmentedSource` et `HttpSource` le gardent. `close` rend donc la main en moins de 500 ms même pendant un téléchargement.
  - **Reconstitution** (H5) : `reconstruct` relance la phase 1 du contrôle pour la variante (`ControlOptions.only`), attend son résultat (annulable), puis rouvre la variante avec `VariantInput.reconstructed`. `NodeKind::Variant.reconstructed` vient de `ManifestState.reconstructed` ; `reconstructed_s` reste `None` tant que la variante n'a pas été indexée.
  - `alignment` lit `ManifestState.alignment` avec la tolérance **courante** ; les messages `hls-segment-misaligned` gardent celle du contrôle (paramètre `tolerance_ms`, Tâche 12).
  - `events` avec `segment` : le moteur prend la plage `virt` du segment dans la table et passe un `EventFilter` (Tâche 13) ; `EventView.segment` des événements d'octets vient de `SegmentTable::locate`.
  - Identifiants de nœud : `manifest`, `variant:<n>`, `rendition:<n>`. La variante analysée garde son sous-arbre TS sous son nœud (`ts`, programmes, PID), et les nœuds de segments n'existent pas. Les compteurs d'un nœud `variant:<n>` comptent les messages dont le paramètre `variant` vaut n.
  - Le contrôle n'est jamais relancé par un changement de variante ; s'il tournait encore, il continue et alimente la nouvelle session (rattaché au `ManifestState`, pas à la base).
  - `HttpClient` est reconstruit depuis `NetworkSettings` à chaque ouverture. Changer un réglage réseau vaut pour l'ouverture suivante.
  - `Workspace::set_max_bytes` est appliqué aussitôt quand le réglage change.
  - `Event::TlsInsecure` est émis une fois par hôte et par session, avec le message `net-tls-insecure` (avertissement, `Family::File`) au rapport.
  - Les messages `HLS` d'une variante ont `ReportRow.segment` d'après leur octet ou leur paramètre `segment`, et `ReportRow.manifest` d'après `playlist` et `line` (`covers("RPT.POS.01")`).
  - Doc de `OttSettings.align_tolerance_ms` et de `AlignmentPage` : « alignement des segments entre variantes » ; ni l'un ni l'autre ne touche l'alignement des pistes d'un programme (`frame_data`, DATA.ALIGN.01, écart de multiplexage de 2 s de M8-0). `AlignmentPage.base` est la variante de base (Tâche 12) ; le mot « référence » n'est pas employé, pour ne pas le confondre avec la « vidéo par défaut du programme » de M8-0.

- [ ] **Étape 1 :** écrire les tests de `ott_api.rs`, sur `TestServer` et des fixtures `HlsFixture` (Tâche 11) décrites par chaque test. Fixture principale : **4 variantes vidéo** (1080p, 720p, 360p, 180p, découpées de `ts_ref` en 3 segments), la 360p avec sa playlist en 404, la 180p décalée de 40 ms au segment 1, une `EXT-X-DISCONTINUITY` au segment 2 de la 1080p, un `DATERANGE` au segment 1 ; plus 2 rendus audio déclarés.
  - `open_url_then_structure_has_variants` : nœuds `manifest`, `variant:0`, `variant:1`, aucun nœud de segment.
  - `analyze_variant_new_session_keeps_control` : nouvelle `SessionId` ; les messages `HLS` du contrôle sont présents dans le rapport de la nouvelle session sans nouvelle requête au serveur pour le contrôle (journal du serveur).
  - `segments_paged` : `from` 1 et `count` 1 donnent la bonne ligne, `total` juste, `first_frame` cohérent avec `frame_data`.
  - `frame_data_has_segment` : la 1re image du segment 2 donne `segment.index == 2`.
  - `events_and_marks` : `ott_marks` a autant de limites que de segments moins 1 ; `events` filtré sur le segment 1 rend le `DATERANGE` ; sur une variante en direct reconstituée, `ott_marks.reconstructed` couvre les segments reconstitués.
  - `report_row_has_manifest_line` : un message `hls-extinf-over-target` a `manifest == Some({ playlist: Variant(0), line })` à la bonne ligne.
  - `analyze_variant_keeps_running_control` : contrôle ralenti (`Fault::Latency(100 ms)`), `analyze_variant` pendant qu'il tourne ; il n'est pas annulé et ses messages suivants arrivent dans la nouvelle session.
  - `analyze_variant_never_rereads_playlists` : aucune requête sur les playlists après l'ouverture du maître.
  - `variants_summary_and_alignment` : `variants` rend 4 lignes dont la 360p en erreur ; `alignment` page 0 donne `offsets_ms` à 40 sur le segment décalé de la fixture et `out_of_tolerance` vrai seulement là ; avec `align_tolerance_ms: 50`, plus aucun hors tolérance.
  - `manifest_text_marks_reconstructed` : variante en direct avec fenêtre 4 à 6 et segments 1 à 9 sur le serveur ; `manifest_text` rend les lignes d'origine intactes et dans l'ordre, plus 6 paires de lignes `Reconstructed` à leur place ; `segments` rend `reconstructed: true` sur les lignes 1 à 3 et 7 à 9.
  - `reconstruct_on_demand_for_vod` : `reconstruct` sur une variante VOD rouvre la variante avec les segments en plus.
  - `open_url_plain_ts_segment` : l'URL d'un segment `.ts` seul, sans playlist, s'ouvre comme un TS local (images, TR 101 290, syntaxe). Il n'y a ni nœud `manifest` ni onglet Segments. Un 2e test fait de même avec un segment sur un partage, ouvert par son chemin.
  - `close_during_stall_under_500ms` (point d'attention 3) : `Fault::Stall` sur les segments, analyse en cours ; `close` rend en moins de 500 ms.
  - `workspace_usage_and_empty` : `can_empty` faux avec une session ouverte, et `empty_workspace` rend un refus typé ; après fermeture, succès et `used_bytes` faible.
  - `settings_bounds_network` : `connect_timeout_ms: 5` est ramené à 100 avec `settings-clamped`.
  - `insecure_event_once` : serveur TLS, `insecure_tls: true`, un seul `TlsInsecure` et un message au rapport.
  - Garde de contrat : `contract_only_grows` reste vert.
  - Chaque test porte l'ID qu'il vérifie (liste en tête de la tâche) ; `close_during_stall_under_500ms` porte `NET.CANCEL.01`, `insecure_event_once` `NET.TLS.02`, `workspace_usage_and_empty` `WORK.EMPTY.01`, `variants_summary_and_alignment` `HLS.CHECK.07`, `frame_data_has_segment` `SEG.TABLE.03`.
- [ ] **Étape 2 :** `cargo nextest run -p ma-engine ott_api`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter selon la liste de contrôle d'ajout d'une requête : `methods.rs`, `mod.rs`, `ts.rs`, `engine.rs`, `JobResult` et ses `match`, `convert.rs`. Construire le `NetResolver` de session à chaque ouverture (`EngineOptions.resolver` devient son `files`). Ajouter le scénario `hls_ts` à `record_mock.rs`, avec un `TestServer` démarré par l'exemple.
- [ ] **Étape 4 :** `MA_BLESS=1 cargo nextest run -p ma-engine contract`, `cargo xtask mock record`, puis `cargo nextest run -p ma-engine`. Attendu : vert, et `contract/v1-names.txt` seulement complété.
- [ ] **Étape 5 :** commit `feat(ma-engine): API OTT (URL, variantes, segments, événements, espace de travail)`.

### Task 15: interface, « Ouvrir une URL » et récents

> **Préalable aux Tâches 15 à 19 et 17b, rempli :** les maquettes de M8 issues de Claude Design (`docs/16-brief-design-m8.md`) ont été **validées par le porteur le 2026-12-19** et versées dans `docs/design/` (fichiers `.dc.html` mis à jour et nouveaux, `tokens.css`, section M8 de `HANDOFF.md`). Les maquettes font foi pour la mise en page, les libellés et les jetons. Là où elles tranchent autrement que ce plan (questions Q1 à Q5 du brief), on suit les maquettes et on ajuste les tests de la tâche, en le notant dans le journal. Les noms d'API restent ceux de la Tâche 14.

**Fichiers :**
- Créer : `app/src/components/OpenUrlDialog/OpenUrlDialog.tsx`, `OpenUrlDialog.css`, `OpenUrlDialog.test.tsx`, `url.ts`
- Modifier : `app/src/components/TitleBar/TitleBar.tsx` (entrée `open-url`, constante `OPEN_URL_SHORTCUT = "Ctrl+U"`), `app/src/components/OpenDialog/openFlow.tsx` (`openUrl`), `app/src/store/prefs.ts` (`RecentFile.kind?: "file" | "url"`), `app/src/components/WelcomeScreen/RecentList.tsx` et `WelcomeScreen.tsx` (bouton), `locales/{fr,en}/ui.ftl`
- Exigences couvertes : `UI.URL.01`. Tests Vitest (jsdom) : aucun écran nécessaire.

**Interfaces :**
- Consomme : `open_url` (Tâche 14).
- Produit : `validateUrl(raw: string): { ok: true; url: string } | { ok: false; reason: "empty" | "scheme" | "syntax" }` dans `url.ts` (http et https seulement, espaces retirés) ; `openUrl(url: string): Promise<void>` dans `openFlow`.
- Décidé : un récent d'URL a `size` et `modifiedMs` à `null`, et `recentState` rend `"unknown"` sans appeler `Host.stat`. Les doublons se repèrent par `path`, qui contient l'URL.

- [ ] **Étape 1 :** écrire les tests Vitest.
  - `validateUrl` : `" http://h/x.m3u8 "` est `ok` ; `ftp://…` donne `scheme` ; `http//` donne `syntax` ; une chaîne vide donne `empty`.
  - La boîte de dialogue désactive « Ouvrir » tant que l'URL n'est pas valide et affiche la raison (clés `open-url-err-*`).
  - `Ctrl+U` ouvre la boîte.
  - Un récent d'URL s'affiche avec l'URL, ne déclenche pas `stat` et rouvre par `open_url`.
  - Chacun porte `covers("UI.URL.01", …)`.
- [ ] **Étape 2 :** `npm run test:unit -- OpenUrlDialog RecentList TitleBar`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter, avec les clés `menu-file-open-url`, `menu-file-open-url-tip`, `open-url-title`, `open-url-field`, `open-url-err-empty`, `open-url-err-scheme`, `open-url-err-syntax`, en FR et en EN.
- [ ] **Étape 4 :** `npm run test:unit`, puis le type, le lint et `i18n.test.tsx`. Attendu : vert.
- [ ] **Étape 5 :** commit `feat(app): ouvrir une URL, URL dans les récents`.

### Task 16: interface, arbre OTT

**Fichiers :** `app/src/components/StructureTree/StructureTree.tsx`, `tree.ts`, `StructureTree.test.tsx`, `StructureTree.css`, `app/src/components/TitleBar/` (marque de chiffrement dans l'en-tête si M7 l'y a mise ; sinon dans `StatusBar`), `locales/{fr,en}/ui.ftl`
Exigences couvertes : `UI.OTT.TREE.01`, `HLS.ENC.01` (cadenas). Tests Vitest (jsdom).

- [ ] **Étape 1 :** écrire les tests Vitest.
  - Libellé d'un nœud `variant` : « 1080p · 6 Mb/s · avc1.640028 ».
  - Un bouton « Analyser cette variante » (`tree-analyze-variant`, et `Entrée` sur le nœud focalisé) appelle `analyze_variant`.
  - La variante analysée est marquée (`aria-current`).
  - Un cadenas avec infobulle apparaît quand `encrypted` (`covers("UI.OTT.TREE.01", "HLS.ENC.01")`).
  - Un nœud `rendition` audio affiche la mention « analyse audio avec M9 » une fois analysé.
  - Une variante en erreur affiche sa LED en rouge, avec l'erreur en infobulle.
  - Un arbre de 5 variantes de 1 800 segments n'a que les nœuds `manifest`, `variant` et `rendition` (point d'attention 4).
  - Chacun porte `covers("UI.OTT.TREE.01", …)`.
- [ ] **Étape 2 :** `npm run test:unit -- StructureTree`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter.
- [ ] **Étape 4 :** `npm run test:unit`. Attendu : vert.
- [ ] **Étape 5 :** commit `feat(app): arbre des manifestes et variantes`.

### Task 17: interface, onglets Variantes et Segments (sous-onglets Segments, Événements, Alignement)

**Fichiers :**
- Créer : `app/src/components/SegmentsView/SegmentsView.tsx`, `SegmentTable.tsx`, `SegmentDetail.tsx`, `EventsList.tsx`, `AlignmentView.tsx`, `SegmentsView.css`, `SegmentsView.test.tsx`, `app/src/components/VariantsSummary/VariantsSummary.tsx`, `VariantsSummary.css`, `VariantsSummary.test.tsx`
- Maquettes : `SegmentsView`, `EventsList`, `AlignmentView`, `VariantsSummary`, `M8Segments`, `M8Evenements`, `M8Alignement`, `M8Variantes`, `M8Portable`
- Modifier : `app/src/components/Tabs/tabs.ts` (onglets `variants` et `segments`), `app/src/components/AppShell/AppShell.tsx` (rendu), `locales/{fr,en}/ui.ftl`
- Exigences couvertes : `UI.SEG.TAB.01`, `HLS.CHECK.07` (sous-onglet Alignement, mini-frise), `SEG.TABLE.01`. Tests Vitest (jsdom).

**Interfaces :**
- Consomme : `segments`, `segment_detail`, `events`, `variants` et `alignment` (Tâche 14).
- Décidé (maquettes) :
  - onglet **Variantes** : disponible dès qu'un manifeste est ouvert, actif par défaut tant qu'aucune variante n'est analysée ; une ligne par variante et par rendu, avec mini-frise d'alignement et bouton « Analyser » ;
  - onglet **Segments** : disponible quand une variante ou un rendu est analysé, quel que soit le nœud choisi ; trois sous-onglets, **Segments**, **Événements** (liste complète, virtualisée) et **Alignement** (frises par variante, décalages hors tolérance en rouge) ;
  - le détail d'un segment s'affiche **sous** le tableau ;
  - raccourcis : `Alt+n` reste **positionnel** (rang de l'onglet affiché, `ALT_TABS = 9` dans `Tabs.tsx`) ; aucun numéro n'est fixé ici. L'ordre des onglets suit `HANDOFF.md` (Variantes et Segments après les onglets existants ; Manifeste ajouté en 17b), et le test vérifie l'infobulle `Alt+n` d'après le rang. Pages de 200 lignes, avec défilement qui charge la page suivante. Colonnes : n°, URI (raccourcie au dernier élément de chemin, entière en infobulle), début, durée, taille, LED, événements. Cliquer sur une ligne affiche le détail (PSI et événements) ; double-cliquer ou `Entrée` va à `first_frame`. Les événements de manifeste ont le marqueur « manifeste ».

- [ ] **Étape 1 :** écrire les tests Vitest, avec `FakeTransport`.
  - Deux pages chargées au défilement.
  - Une ligne `missing` a sa LED rouge et la mention « absent (404) » (d'après `SegmentView.error`).
  - L'onglet Variantes porte l'infobulle `Alt+n` de son rang, l'onglet Segments celle du sien.
  - Cliquer sur une ligne demande `segment_detail`.
  - Double-cliquer demande l'image `first_frame`.
  - Un événement de manifeste a son marqueur.
  - L'onglet est absent pour un TS local.
  - `VariantsSummary` : 4 lignes et 2 rendus ; « Analyser » appelle `analyze_variant` ; la ligne en 404 a sa LED rouge et pas de bouton ; la mini-frise marque le segment hors tolérance.
  - Sous-onglet Événements : pagination, colonne origine (manifeste ou segment), double-clic qui mène à l'image.
  - Sous-onglet Alignement (libellé « Alignement des segments ») : une frise par variante, la variante de base marquée, la cellule hors tolérance en rouge avec l'écart à la variante de base en infobulle.
  - Chacun porte `covers("UI.SEG.TAB.01", …)`.
- [ ] **Étape 2 :** lancer. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter. Libellés `tab-segments`, `tab-segments-tip`, `seg-col-*`, `seg-state-*`, `seg-detail-*`, `seg-event-source-manifest`.
- [ ] **Étape 4 :** `npm run test:unit`. Attendu : vert.
- [ ] **Étape 5 :** commit `feat(app): onglet Segments`.

### Task 17b: interface, vue Manifeste et distinction des éléments reconstitués

**Fichiers :**
- Créer : `app/src/components/ManifestView/ManifestView.tsx`, `ManifestView.css`, `ManifestView.test.tsx`
- Maquettes : `ManifestView`, `M8Manifeste` (onglet ; l'écran partagé `ManifesteSplit` est écarté)
- Modifier : `app/src/components/Tabs/tabs.ts` (onglet `manifest`), `AppShell.tsx`, `SegmentsView` (colonne « origine », style, légende), `StructureTree` (« 1 min listée + 4 min 30 reconstituées », action « Reconstituer les segments non listés » sur une variante VOD), `ReportTable` (marqueur « reconstitué » ; message qui porte `manifest` : aller à la ligne), `locales/{fr,en}/ui.ftl`
- Exigences couvertes : `RPT.POS.01` (clic sur un message à ligne), `UI.MANIFEST.01`, `HLS.RECON.07`. Tests Vitest (jsdom).

**Interfaces :**
- Consomme : `manifest_text`, `reconstruct`, `SegmentView.reconstructed` et `measured`, `NodeKind::Variant.listed_s`, `reconstructed` et `reconstructed_s`, `ReportRow.manifest` (Tâche 14).
- Nœud de variante : « 1 min listée + 4 min 30 reconstituées » quand `reconstructed_s` est connu ; sinon « 1 min listée + 45 segments reconstitués » (durée pas encore mesurée).
- Décidé :
  - Vue Manifeste en texte à chasse fixe. Numéros de ligne du fichier en gouttière ; pas de numéro pour une ligne reconstituée, mais un marqueur « R » et un style distinct (fond hachuré et italique, couleur de jeton « reconstitué » ajoutée aux thèmes sombre et clair, contraste AA).
  - Case « Afficher les lignes reconstituées », cochée par défaut. Compteurs de messages en marge ; cliquer dessus filtre le rapport sur la ligne.
  - Playlist affichée : celle du nœud choisi dans l'arbre (maître, variante, rendu).
  - Le texte n'est jamais modifiable.

- [ ] **Étape 1 :** écrire les tests Vitest :
  - lignes d'origine numérotées et lignes reconstituées sans numéro avec le marqueur « R » ;
  - masquer les lignes reconstituées laisse exactement le texte d'origine (comparaison de chaînes) ;
  - un message du rapport avec une ligne ouvre la vue Manifeste sur cette ligne ;
  - l'onglet Segments affiche la colonne « origine » et une durée mesurée précédée de « ≈ » ;
  - le nœud de variante affiche les durées listée et reconstituée, ou le nombre de segments reconstitués quand `reconstructed_s` est `None` ;
  - l'action « Reconstituer » appelle `reconstruct` ;
  - le contraste du style reconstitué est vérifié dans les deux thèmes (test des jetons existant) ;
  - chacun porte `covers("UI.MANIFEST.01", …)` ou `covers("HLS.RECON.07", …)`.
- [ ] **Étape 2 :** lancer. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter. Libellés `tab-manifest`, `tab-manifest-tip`, `manifest-show-reconstructed`, `manifest-reconstructed-mark`, `seg-col-origin`, `seg-origin-listed`, `seg-origin-reconstructed`, `tree-variant-listed-reconstructed`, `tree-variant-listed-reconstructed-count`, `tree-reconstruct`.
- [ ] **Étape 4 :** `npm run test:unit`. Attendu : vert.
- [ ] **Étape 5 :** commit `feat(app): vue Manifeste et éléments reconstitués distingués`.

### Task 17c: filtre du rapport par ligne de manifeste (Ruling 30)

**Fichiers :** `crates/ma-engine/src/api/report.rs` (`ReportFilter`), `crates/ma-store/src/report.rs` et `schema.rs` (schéma 16), `crates/ma-engine` (compteurs, groupes, export), `contract/engine-api.ts` (régénéré), `app/src/components/ManifestView/ManifestView.tsx`, `ReportTable` (pastille de filtre), `locales/{fr,en}/ui.ftl`
Exigences couvertes : `UI.MANIFEST.01` (compteurs de marge qui filtrent), `RPT.POS.01`.

**Interfaces :**
- Produit : `ReportFilter.manifest?: ManifestPos | null` (même type que `ReportRow.manifest` ; la marge vaut enregistrés + `muted` du rapport filtré, la sourdine est comptée par ligne) — ne garde que les messages dont `ReportRow.manifest` désigne cette playlist et cette ligne ; combinable avec les autres critères ; appliqué à `report_page`, `report_counts`, `report_groups` et à l'export (le rappel du filtre à l'export le cite).
- Stockage : colonnes `manifest_playlist` et `manifest_line` indexées dans la table des messages (schéma `15` → `16`, migration des bases existantes ou refus propre selon la règle des versions de `ma-store`).
- Remplace la sélection plafonnée de la Tâche 17b (40 pages × 500) : cliquer sur un compteur de marge pose ce filtre et ouvre le rapport filtré ; une pastille « ligne N de <playlist> » le montre et l'enlève ; les compteurs de marge viennent de `report_counts` par ligne (ou d'un regroupement moteur), sans plafond silencieux.

- [x] **Étape 1 :** tests Rust : filtre seul, combiné à la gravité et à la famille, compteurs et groupes filtrés, export qui rappelle le filtre, playlist inconnue → vide ; migration 15 → 16. Tests Vitest : clic sur un compteur → `report_page` avec `filter.manifest`, pastille affichée et retirable au clavier, direct long (plus de 20 000 messages) sans « aucun message » à tort. Chacun porte `covers(...)`.
- [x] **Étape 2 :** lancer. Attendu : ÉCHEC.
- [x] **Étape 3 :** implémenter ; régénérer types et enregistrements via `cargo xtask` (budget des enregistrements mock : 2 000 000 octets — n'ajouter que le nécessaire, signaler la taille).
- [x] **Étape 4 :** `timeout 2400 cargo xtask ci`. Attendu : vert.
- [x] **Étape 5 :** commit `feat(report): filtre par ligne de manifeste`.

### Task 18: interface, marques, Données, Transport, barre d'état

**Fichiers :** `app/src/components/PositionBar/PositionBar.tsx`, `position.ts`, `app/src/components/ThumbnailBar/ThumbnailBar.tsx`, `app/src/components/DataPanel/DataPanel.tsx`, `app/src/components/TransportView/TransportView.tsx`, `app/src/components/StatusBar/StatusBar.tsx`, leurs tests, `locales/{fr,en}/ui.ftl`
Exigences couvertes : `UI.SEG.MARKS.01`, `DATA.SEG.01`, `UI.SEG.TRANSPORT.01`, `NET.TLS.02`, `HLS.RECON.07`. Tests Vitest (jsdom).

**Interfaces :**
- Consomme : `ott_marks` et `frame_data.segment`/`events` (Tâche 14), `Event::TlsInsecure`.
- Produit : `PositionBar` reçoit une prop optionnelle `ottMarks?: { boundaries: readonly number[]; events: readonly OttEventBucket[]; reconstructed: readonly (readonly [number, number])[] }` et `onEvent?(seq: number)`. Les zones `reconstructed` sont teintées (jeton « reconstitué » de 17b). Les limites sont des traits fins, les événements des losanges, sous les marqueurs du rapport.

- [ ] **Étape 1 :** écrire les tests Vitest.
  - `PositionBar` teinte chaque zone de `ottMarks.reconstructed` (`covers("HLS.RECON.07", "UI.SEG.MARKS.01")`) ;
  - `PositionBar` dessine N-1 limites et un losange par case d'événements ; cliquer sur un losange appelle `onEvent` (`covers("UI.SEG.MARKS.01", …)`).
  - `DataPanel` affiche le groupe « Segment » (n°, URI, copiable) et les événements actifs (`covers("DATA.SEG.01", …)`).
  - `TransportView` affiche pour une variante le bandeau segment (index, 1re image, début, durée, URI, origine, préc./suiv.) ; Page préc./suiv. change de segment (`covers("UI.SEG.TRANSPORT.01", …)`).
  - `DataPanel` affiche l'onglet **Manifeste** quand aucune variante n'est analysée (maquette `DataPanel`).
  - `StatusBar` affiche la marque « certificat ignoré » après un `TlsInsecure`, avec l'hôte en infobulle (`covers("NET.TLS.02", …)`).
- [ ] **Étape 2 :** lancer. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter.
- [ ] **Étape 4 :** `npm run test:unit`. Attendu : vert.
- [ ] **Étape 5 :** commit `feat(app): segments et événements dans la barre, les données, le transport ; certificat ignoré`.

### Task 19: interface, réglages Réseau, Espace de travail et OTT

**Fichiers :**
- Créer : `app/src/components/SettingsDialog/NetworkSection.tsx`, `WorkspaceSection.tsx`, `OttSection.tsx`
- Modifier : `app/src/components/SettingsDialog/model.ts` (`SettingsSection` : `"network"`, `"workspace"`, `"ott"`), `SettingsDialog.tsx`, `LogsSection.tsx` (le champ `WorkDirField` passe dans `WorkspaceSection`), leurs tests, `locales/{fr,en}/ui.ftl`

- [ ] **Étape 1 :** écrire les tests Vitest.
  - Les délais et les reprises sont édités et bornés comme les autres nombres (`setNumber`).
  - Section OTT : « Reconstituer les segments non listés » (cochée par défaut) et la tolérance d'alignement des segments entre variantes (0 = auto ; libellé et description distincts de l'alignement des pistes d'une image).
  - Le fichier de CA se choisit par `WorkDirField` en mode fichier (ou un champ de chemin avec `Host.complete`).
  - Cocher « Ignorer les erreurs de certificat » affiche un avertissement en ligne.
  - « Vider l'espace de travail » est grisé quand `can_empty` est faux et demande une confirmation sinon ; après le vidage, la place occupée est relue (`workspace_usage`).
  - La place occupée s'affiche en Mio ou Gio.
  - La marque « Certificat ignoré » de la barre d'état (Tâche 18, aujourd'hui un `span`) devient un bouton qui ouvre Réglages › Réseau (HANDOFF l. 114), focus rendu à la marque à la fermeture.
  - Chacun porte `covers("UI.SET.01", …)` et l'ID du réglage : `WORK.EMPTY.01`, `WORK.MAX.01`, `NET.TLS.01`, `NET.TLS.02` (option « ignorer »), `NET.HTTP.04` (délais), `HLS.RECON.04` (reconstitution), `HLS.CHECK.07` (tolérance). Tests Vitest (jsdom).
- [ ] **Étape 2 :** lancer. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter. Libellés `set-sec-network`, `set-sec-workspace`, `set-sec-ott` et leurs descriptions, `set-net-*`, `set-ws-*`, `set-ott-*`.
- [ ] **Étape 4 :** `npm run test:unit`. Attendu : vert.
- [ ] **Étape 5 :** commit `feat(app): réglages réseau, espace de travail et OTT`.

### Task 20: corpus HLS, e2e, mesures, documentation, paquets

**Fichiers :**
- Modifier : `xtask/src/corpus.rs`, `corpus/manifest.toml` (entrées `hls_ts_ref`, `hls_ts_faults`, `hls_ts_window` : 59 → **62** entrées ; mettre à jour `assert_eq!(entries.len(), …)` de `xtask/src/corpus.rs` et `assert_eq!(entries().len(), …)` / `assert_eq!(all().len(), …)` de `crates/ma-testkit/src/corpus.rs`)
- Modifier (lecteurs du manifeste du corpus) : toute nouvelle forme de table (ex. `[file.hls]`, `[[file.variant]]`) est lue par les **trois** lecteurs, `xtask/src/corpus.rs`, `crates/ma-testkit/src/corpus.rs` et `app/tests/bridge/manifest.ts` (lecteur strict : il échoue sur toute ligne hors du sous-ensemble `[[file]]`, `[[file.<liste>]]`, `[file.<nom>]`)
- Créer : `app/tests/bridge/hls.spec.ts`, `app/tests/tauri/hls.e2e.ts`, `docs/15-mesures-m8a.md`
- Modifier : `docs/INSTALL.md` (ouvrir une URL, HTTPS, CA), `docs/05-feuille-de-route-mvp.md` (M8a fait ; M9 reçoit l'analyse des trames des rendus audio séparés, décision 6), `requirements/m8/*.yaml` (statuts)

- [ ] **Étape 1 : corpus.**
  - `hls_ts_ref` : 2 variantes (640×360 à 1 Mb/s, 320×180 à 400 kb/s), 6 segments de 2 s, `testsrc2` numéroté, `-f hls -hls_time 2 -hls_playlist_type vod -var_stream_map`, avec une piste audio AAC multiplexée.
  - `hls_ts_faults` : dérivé de `hls_ts_ref` par réécriture des playlists et des fichiers (segment supprimé, `EXTINF` trop long, sans `ENDLIST`, `DATERANGE` et `CUE`, variante décalée).
  - `hls_ts_window` : 30 segments de 2 s sur le disque, playlist en direct qui n'en liste que 6 (au milieu). C'est le cas de reconstitution du porteur.
  - Recette et vérification par `check`.
- [ ] **Étape 2 : e2e**, **uniquement sous écran virtuel (Xvfb)**, jamais sur l'écran du porteur (machine partagée), avec un délai borné par test.
  - `hls.spec.ts` (pont, moteur réel) : le banc lance `test-http-server` (Tâche 4 ; `cargo build -p ma-testkit --features http --bin test-http-server` avant les tests), lit `PORT` sur sa sortie et l'arrête en fermant son stdin ; ouvrir l'URL, voir les variantes, analyser la 1re, ouvrir l'onglet Segments, aller à la 1re image du segment 3, voir le segment dans Données. Un 2e parcours sur `hls_ts_window` : segments reconstitués visibles et distingués dans l'onglet Segments et dans la vue Manifeste.
  - `hls.e2e.ts` (Tauri, wdio sous Xvfb) : même parcours abrégé.
  - Couvrir `UI.URL.01`, `UI.OTT.TREE.01`, `UI.SEG.TAB.01`, `UI.MANIFEST.01`, `UI.SEG.MARKS.01`, `DATA.SEG.01`, `HLS.RECON.07` au niveau e2e.
- [ ] **Étape 3 : mesures** (commande locale de M7, sous Xvfb pour les comparaisons ; l'écran réel seulement avec l'accord du porteur).
  - `PERF.OTT.OPEN.01` : manifeste de 5 × 1 800 segments servi en local avec `Fault::Latency(1 ms)`.
  - `PERF.OTT.SEEK.01` : saut vers un segment pas en cache, segments de 6 s à 6 Mb/s, débit du serveur de test bridé à 1 Gb/s (`Fault::Rate(125_000_000)`, Tâche 4), p95 sur 50 sauts.
  - PERF.STEP et PERF.SEEK dans un segment en cache.
  - Résultats et conditions dans `docs/15-mesures-m8a.md`. Le réseau réel du porteur reste à mesurer par lui (commande donnée dans le document).
- [ ] **Étape 4 : paquets.** Lancer `packaging/ci/docker-trial.sh` pour 22.04, 24.04, 26.04 et Fedora 44, sous la garde de charge de la machine partagée. Attendu : les quatre paquets se construisent et `media-analyzer --version` tourne dans chaque conteneur. Une erreur de certificat système dans le paquet 22.04 doit être corrigée (rustls lit les autorités du système).
- [ ] **Étape 5 :**
  - Passer à `implemented` les exigences que `cargo xtask trace` voit couvertes, et seulement elles ; lister les autres dans le compte rendu.
  - Lancer `cargo xtask ci`, puis `cargo xtask trace`. Attendu : vert.
  - Mettre à jour 05 et INSTALL.
- [ ] **Étape 6 :** commit `test(m8a): corpus HLS, e2e, mesures, documentation`.
- [ ] **Étape 7 :**
  - Revue finale de la branche (superpowers:requesting-code-review).
  - Compte rendu au porteur.
  - **Pas de fusion ni de poussée** sans son accord.
