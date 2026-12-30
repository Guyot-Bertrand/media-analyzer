# Contrat de l'interface (moteur ↔ interface)

Ce dossier porte le contrat entre le moteur (`crates/ma-engine`) et l'interface (M6). Il est
**généré** : ne pas modifier ces fichiers à la main.

| Fichier | Rôle | Produit par |
|---|---|---|
| `engine-api.ts` | En-tête (nombres : tout `number` est un double, entier de 64 bits exact sous 2^53 ; suffixes `…View` et `…Name`), `API_VERSION`, bornes (`MAX_PAGE`, `QUERY_BUDGET_MS`…), types TypeScript du contrat (`ts-rs`), requêtes des méthodes (champ facultatif : `champ?:`), table `EngineMethods` (méthode → requête, réponse) et `EngineByteMethods` (octets hors JSON). | `MA_BLESS=1 cargo nextest run -p ma-engine contract` |
| `v1-names.txt` | Instantané **typé** du contrat à la version 1, une ligne par élément : types (`Type`, ou `Type = corps` pour un alias simple), champs avec leur type (`Type.champ: T`, `Type.champ?: T` s'il est facultatif), variantes (`Type::variante`) et leurs champs typés (`Type::variante.champ: T`), méthodes avec leur requête et leur réponse (`EngineMethods.m(Requête): Réponse`), bornes avec leur valeur (`const NOM = valeur`). | créé au gel (`MA_BLESS=1`, seulement s'il n'existe pas) |
| `recordings/*.json` | Enregistrements du mock de l'interface : un scénario fixe rejoué par le moteur sur un fichier du **corpus généré** (`ts_ref`, `tr_cc`, `mpts_3prog`, `es_h264` ; scénario MP4 : `mp4_h264_aac`, `fmp4_ref`) ; `ts_lost` : fichier du corpus généré, amputé en mémoire ; `hls_ts` : scénario OTT sur une fixture HLS tirée de `ts_ref`, servie par un serveur HTTP local ; `dash_multiperiod` : même scénario sur un MPD du corpus généré, servi de même. | `cargo xtask mock record` |

## Enregistrements

Forme : `{ api_version, calls: [{ method, request, response | error }], events: [...], file }`.

- `method` est une clé de `EngineMethods` ; `request` et `response` sont dans les types de cette
  entrée ; `error` (à la place de `response`) est une `ApiError`.
- Le scénario (identique pour chaque fichier) est décrit en tête de
  `crates/ma-engine/examples/record_mock.rs` : réglages (décodage logiciel, analyses lancées
  toujours, langue `fr`), ouverture, fin de l'indexation et des analyses, puis les requêtes de
  lecture de chaque vue, un export CSV du rapport (`export_report` et la fin de sa tâche ; le
  fichier produit n'est pas enregistré, son chemin est réduit à `rapport.csv`), un export CSV
  de la structure (`export_view` et la fin de sa tâche ; chemin réduit à `structure.csv`) et
  une requête en erreur ; puis `pcr_info` (TS), `report_target` et `report_of_frame` (sur la
  1re ligne du rapport, quand elle a une image : `tr_cc`, `mpts_3prog`), `goto_frame`,
  `select_video`, `request_thumbnails` et `wait_frame`, `decode_mode`, un exemple de réponse
  différée et son `job_result`, un export annulé par `cancel_job` (fin `cancelled`), une valeur
  de réglage ramenée aux bornes (`settings-clamped`) et `lifecycle`. `es_h264` y ajoute le
  lancement à la demande :
  `close`, réglages `on_demand`, réouverture (session 2), `analysis_available`, `analyses`,
  `start_analysis`, fin de l'analyse, `analyses`, `jobs`.
- `hls_ts` (M8a) a son propre scénario, décrit au même endroit : `open_url` du maître d'une
  fixture HLS d'une variante (`ts_ref` en 3 segments) servie par un serveur HTTP local lancé par
  l'enregistreur, fin du contrôle du manifeste, puis `variants`, `segments`, `segment_detail`,
  `events`, `ott_marks`, `manifest_text`, `segment_alignment`, une image et ses données (segment
  et événements), l'exemple différé (rapport TR 101 290, ordre indépendant du contrôle qui tourne
  en même temps que l'indexation) et le cycle de vie. L'origine du serveur (port variable) est
  enregistrée `http://server`.
- `dash_multiperiod` (M8d) suit le scénario de `hls_ts` sur un MPD de deux Period (vidéo et audio,
  `SegmentTemplate`) : arbre `period`, `adaptation_set`, `variant`, texte du MPD avec ses chemins
  et ses blocs repliables, segments avec leur Period, leur numéro et leur instant, et
  `computed_segments` des variantes 0 et 1.
- `ts_lost` (M8f-bis) : `h264_720p_nob` amputé en mémoire par l'enregistreur. L'image 0 est la fin d'une image
  coupée par le début de la capture (PTS inconnu), l'image 45 une I dont le début est perdu, les images 80 et 81
  sont perdues entières (PTS estimé). Fenêtre de toutes les images, refus de syntaxe, de données et de décodage
  des images perdues ou privées de leur référence, messages du rapport et leur image.
- `mp4_h264_aac` et `fmp4_ref` (M8b) ont le scénario MP4, court, décrit au même endroit :
  ouverture, structure (`bmff`, `moov`, pistes), 10 images, `frame_data` (échantillon MP4),
  `mp4_summary`, `boxes`, `box_detail`, `box_bytes`, `box_map`, `box_goto`, `box_search`,
  `box_groups` ; pour le MP4, `interleave` ; pour le fMP4, `fragment_timeline`, `segments` (ses
  fragments), `segment_detail` et le `trun` d'un fragment ; puis l'exemple différé et le cycle de
  vie.
- Déterministe : une réponse différée (`Reply::Deferred`) est résolue par `job_result` et
  enregistrée `ready`, sauf **un exemple** par fichier : une `report_page` différée à coup sûr
  (voie « requêtes » tenue par le scénario), enregistrée `deferred`, suivie du `job_result` de
  sa tâche. Seuls les états finaux des événements sont gardés, regroupés dans cet ordre :
  changements de session (dans l'ordre), indexation complète, dernier `structure_changed`,
  `report_counts` et `decode_mode` de chaque session (attendus jusqu'à égaler `structure`,
  `report_counts` et `decode_mode`), fins des tâches (hors requêtes, par tâche), analyses
  disponibles, messages du cycle de vie (dans l'ordre), issues des images (par ticket). Aucune
  progression, aucun compteur intermédiaire, aucune durée, aucun pixel (le descripteur d'image
  seul). `resync` n'a pas d'exemple : le provoquer demande de laisser déborder la file
  (1 024 événements non lus), ce qui vide aussi les derniers états enregistrés.
- Normalisé : clés de chaque objet triées par ordre alphabétique (ordre canonique, indépendant de
  l'ordre des champs Rust et des fonctions de `serde_json` : un enregistrement ne suit donc pas
  l'ordre des champs de `engine-api.ts`, ce qui ne change rien au JSON) ; sessions et tâches
  renumérotées 1, 2, 3… dans l'ordre de première apparition dans le document trié ; chemins du
  fichier et des exports réduits à leur nom ; JSON indenté de 2 espaces, un tableau ou un objet
  de scalaires sur une seule ligne (écart assumé à une indentation complète : 2,19 Mo sinon,
  au-delà du budget de 2 Mo), fin de ligne finale.
- Ordre du rapport : **au sein d'une analyse**, `seq` suit l'ordre de génération de ses messages
  (file d'écriture de l'observateur TR 101 290, résolue à chaque point de contrôle de la
  réanalyse), jamais la cadence des lots ni la charge. Entre deux analyses qui tournent en même
  temps (par exemple l'indexation et une analyse), les lots s'entrelacent selon le minutage :
  aucun ordre n'est garanti entre leurs messages. Le scénario n'en a pas (les passes de fichier
  se suivent).
- Sources : le corpus **généré** seulement (`corpus/manifest.toml`, et la fixture HLS qui en est
  tirée ; `dash_multiperiod` en fait partie), jamais le corpus privé.
  Moins de 3 Mo au total (budget relevé de 2 à 3 Mo par la Tâche 17 de M8b : scénario MP4).

Vérifié par `crates/ma-engine/tests/recordings.rs`, donc par `cargo xtask ci` (types du contrat,
réponses prêtes et l'exemple différé, sessions et tâches renumérotées, corpus généré, taille,
exemples `analysis_available`, des clés fusionnées et du cycle de vie ; `recordings_are_fresh` rejoue les huit fichiers au calme, et `ts_ref` et
`es_h264` sous charge avec des réponses différées, et compare aux fichiers commités) ; à la main par
`cargo xtask mock record --check`.

## Répartiteur et pont (M6a)

- **Répartiteur** (`ma_engine::api::dispatch`, feature `dispatch` de `ma-engine`) : traduit « nom
  de méthode + requête JSON » en appel d'`Engine` (`call_json`), « nom de méthode d'octets +
  requête » en octets (`call_bytes`, `EngineByteMethods` : `frame_pixels`, `syntax_bytes`), et un
  `Event` en JSON (`event_json`). Aucune logique métier : la requête est relue dans son type, la
  réponse réécrite telle quelle. Les noms servis viennent des listes uniques des méthodes
  (`api/methods.rs`), les mêmes que les tables `EngineMethods` et `EngineByteMethods` de
  `engine-api.ts` : un nom du contrat est toujours servi, un nom inconnu est refusé
  (`DispatchError::UnknownMethod`), une requête illisible aussi (`BadRequest`, avec le chemin du
  champ). Il sert le pont de M6a et servira l'adaptateur Tauri de M6b.
- **Pont local** (`crates/ma-bridge`, binaire `ma-bridge`, M6a seulement, jamais livré) : expose le
  vrai moteur au navigateur sur 127.0.0.1, avec jeton, contrôle d'origine et d'hôte, un seul
  client. WebSocket `/ws` : appels `{ id, method, request }`, réponses `{ id, ok }`,
  `{ id, error: ApiError }` ou `{ id, bridge_error }` (appel non transmis : méthode inconnue,
  requête illisible, méthode d'octets appelée par le WebSocket), dans l'ordre où les appels
  finissent, et événements `{ event }`. HTTP : `/bytes/<méthode>` pour les octets (forme des
  futures URL `frame://` de M6b), `/host/…` pour les services d'hôte hors contrat (état d'un
  fichier, autocomplétion d'un chemin), les autres chemins servent l'application construite
  (`--static`). Lancé par `cargo xtask ui serve` (voir `BUILD.md`) ; le banc Playwright en lance un
  par fichier de test, construit dans `target/e2e` avec la feature `test-hooks` (retenue d'une
  indexation, `MA_TEST_HOLD_INDEX`), que le pont de `serve` n'a jamais.

## Ajouts de M6a au contrat

Le contrat a grandi pendant M6a, sans rupture (`contract_only_grows` vert, `v1-names.txt` jamais
régénéré, `API_VERSION = 1`) : champs de réponse nouveaux, champs de requête **facultatifs**
(`champ?:`, `#[serde(default)]`), variantes et types nouveaux. Liste tirée de
`git diff 63e8643 -- contract/engine-api.ts` :

| Ajout | Où | Pour |
|---|---|---|
| `Settings.logs?` (`LogSettings` : `work_dir`, `export_format`) | réglages | SET.LOG.01 (Tâche 8) |
| `ApiError::settings_changed` ; `SetSettingsRequest.expected?` | réglages | écriture conditionnelle des réglages (Tâche 22) |
| `StructureNodeKind::stream.analysis` (`StreamAnalysisName` : `indexed`, `frames`, `transport`) | structure | STRUCT.TREE.04 (Tâche 16) |
| `SyntaxNodeView.more_faults`, `SyntaxNodeView.severity` | syntaxe | plusieurs règles sur un nœud, SYN.ERR.01 (Tâche 17) |
| `ActiveParamView.offset_known` | syntaxe | jeu dont l'offset n'a pas pu être lu (Tâche 8) |
| `TrDashboard.indicators` (`IndicatorView`) | transport | tableau de bord par indicateur, PID réunis (Tâche 18) |
| `TrHistogramRequest.pids?`, `TrHistogram.pids` | transport | filtre par programme (Tâche 18) |
| `BitrateSeriesRequest.video?`, `SeriesPointView.frame`, `SeriesPointView.frame_pending` | débits | navigation par le temps, TS.BR.02 (Tâche 19) |
| `OpenRequest.remember?` | ouverture | case « toujours pour cette extension » (Tâche 21) |

Les requêtes d'avant ces champs sont servies comme avant (champ absent : comportement du gel).

Un sens précisé, sans changement de type : `report_of_frame` rend exactement les messages dont
`ReportRow::frame` est l'image demandée, y compris ceux situés par leur seule position et ceux
d'un autre PID du programme (Tâche 23 ; avant, seuls ceux rattachés à l'image sur le PID de la
vidéo). L'enregistrement `tr_cc` en montre deux à l'image 50.

## Commandes

```bash
MA_BLESS=1 cargo nextest run -p ma-engine contract   # régénère engine-api.ts
cargo xtask mock record                              # réenregistre recordings/
cargo xtask mock record --check                      # compare sans écrire (échec sur un écart)
cargo xtask mock record --only ts_ref                # un seul fichier
```

Le corpus généré doit être présent (`cargo xtask corpus gen`).

## Règle d'après gel (version 1)

Le contrat est **figé** à `API_VERSION = 1` : il ne reçoit plus que des **ajouts** (nouveau type,
nouveau champ de réponse, nouveau champ **facultatif** de requête, nouvelle variante, nouvelle
méthode, nouvelle borne). Le test `contract_only_grows` (`crates/ma-engine/tests/contract.rs`)
compare le contrat courant à `v1-names.txt` (`ma_engine::api::ts::breaks`) et échoue, avec
`rupture du contrat v1 (voir contract/README.md …)` et la liste des lignes en cause, sur :

- une ligne retirée ou renommée (type, champ, variante, méthode, borne) ;
- une ligne changée : type d'un champ (y compris un champ rendu facultatif ou obligatoire),
  requête ou réponse d'une méthode, valeur d'une borne, corps d'un alias ;
- un champ **obligatoire** ajouté à une requête qui existait au gel (`XRequest.champ: T` sans
  `?`) : un client du contrat gelé ne l'envoie pas. Un champ ajouté à une requête porte
  `#[serde(default)]` et `#[ts(optional = nullable)]` (`champ?: T`). Une requête nouvelle (méthode
  ajoutée) peut avoir des champs obligatoires.

Un changement **compatible** que la garde refuse quand même (champ de requête rendu facultatif,
borne relevée, par exemple `MAX_PAGE`) ne change pas `API_VERSION` : il demande une régénération
explicite et motivée de `v1-names.txt` (le supprimer puis
`MA_BLESS=1 cargo nextest run -p ma-engine contract_only_grows`, dans un commit qui le dit), et une
note dans `docs/05-feuille-de-route-mvp.md` qui en donne la raison.

Une rupture nécessaire (retrait, renommage, changement de type, de valeur ou de sens) :

1. incrémenter `API_VERSION` (`crates/ma-engine/src/api/mod.rs`) ;
2. créer l'instantané de la nouvelle version : `MA_BLESS=1 cargo nextest run -p ma-engine contract`
   (écrit `v<N>-names.txt` s'il n'existe pas, et `engine-api.ts`) ;
3. réenregistrer : `cargo xtask mock record` ;
4. noter la rupture dans le registre d'exécution et dans `docs/05-feuille-de-route-mvp.md`.

Un ajout régénère `engine-api.ts` (et les enregistrements s'il touche une réponse du scénario),
sans toucher à `v1-names.txt`.
