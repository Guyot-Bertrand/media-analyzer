# Contrat de l'interface (moteur ↔ interface)

Ce dossier porte le contrat entre le moteur (`crates/ma-engine`) et l'interface (M6). Il est
**généré** : ne pas modifier ces fichiers à la main.

| Fichier | Rôle | Produit par |
|---|---|---|
| `engine-api.ts` | En-tête (nombres : tout `number` est un double, entier de 64 bits exact sous 2^53 ; suffixes `…View` et `…Name`), `API_VERSION`, bornes (`MAX_PAGE`, `QUERY_BUDGET_MS`…), types TypeScript du contrat (`ts-rs`), requêtes des méthodes (champ facultatif : `champ?:`), table `EngineMethods` (méthode → requête, réponse) et `EngineByteMethods` (octets hors JSON). | `MA_BLESS=1 cargo nextest run -p ma-engine contract` |
| `v1-names.txt` | Instantané **typé** du contrat à la version 1, une ligne par élément : types (`Type`, ou `Type = corps` pour un alias simple), champs avec leur type (`Type.champ: T`, `Type.champ?: T` s'il est facultatif), variantes (`Type::variante`) et leurs champs typés (`Type::variante.champ: T`), méthodes avec leur requête et leur réponse (`EngineMethods.m(Requête): Réponse`), bornes avec leur valeur (`const NOM = valeur`). | créé au gel (`MA_BLESS=1`, seulement s'il n'existe pas) |
| `recordings/*.json` | Enregistrements du mock de l'interface : un scénario fixe rejoué par le moteur sur un fichier du **corpus généré** (`ts_ref`, `tr_cc`, `mpts_3prog`, `es_h264`). | `cargo xtask mock record` |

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
- Sources : le corpus **généré** seulement (`corpus/manifest.toml`), jamais le corpus privé.
  Moins de 2 Mo au total.

Vérifié par `crates/ma-engine/tests/recordings.rs`, donc par `cargo xtask ci` (types du contrat,
réponses prêtes et l'exemple différé, sessions et tâches renumérotées, corpus généré, taille,
exemples `analysis_available`, des clés fusionnées et du cycle de vie ; `recordings_are_fresh` rejoue les quatre fichiers au calme, et `ts_ref` et
`es_h264` sous charge avec des réponses différées, et compare aux fichiers commités) ; à la main par
`cargo xtask mock record --check`.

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
