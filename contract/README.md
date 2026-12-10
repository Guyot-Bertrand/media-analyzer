# Contrat de l'interface (moteur ↔ interface)

Ce dossier porte le contrat entre le moteur (`crates/ma-engine`) et l'interface (M6). Il est
**généré** : ne pas modifier ces fichiers à la main.

| Fichier | Rôle | Produit par |
|---|---|---|
| `engine-api.ts` | Types TypeScript du contrat (`ts-rs`), requêtes des méthodes, table `EngineMethods` (méthode → requête, réponse) et `EngineByteMethods` (octets hors JSON), bornes (`MAX_PAGE`…), `API_VERSION`. | `MA_BLESS=1 cargo nextest run -p ma-engine contract` |
| `v1-names.txt` | Instantané des noms du contrat à la version 1 : types, champs (`Type.champ`), variantes (`Type::variante`, `Type::variante.champ`), méthodes avec leur requête et leur réponse, bornes (`const NOM`). Un nom par ligne. | créé au gel (`MA_BLESS=1`, seulement s'il n'existe pas) |
| `recordings/*.json` | Enregistrements du mock de l'interface : un scénario fixe rejoué par le moteur sur un fichier du **corpus généré** (`ts_ref`, `tr_cc`, `mpts_3prog`, `es_h264`). | `cargo xtask mock record` |

## Enregistrements

Forme : `{ api_version, file, calls: [{ method, request, response | error }], events: [...] }`.

- `method` est une clé de `EngineMethods` ; `request` et `response` sont dans les types de cette
  entrée ; `error` (à la place de `response`) est une `ApiError`.
- Le scénario (identique pour chaque fichier) est décrit en tête de
  `crates/ma-engine/examples/record_mock.rs` : réglages (décodage logiciel, analyses lancées
  toujours, langue `fr`), ouverture, fin de l'indexation et des analyses, puis les requêtes de
  lecture de chaque vue et une requête en erreur.
- Déterministe : une réponse différée (`Reply::Deferred`) est résolue par `job_result` et
  enregistrée `ready` ; seuls les états finaux des événements sont gardés, regroupés dans cet
  ordre : changements de session (dans l'ordre), indexation complète, fins des tâches (hors
  requêtes, par tâche), analyses disponibles, issues des images (par ticket). Aucune progression,
  aucun compteur intermédiaire, aucune durée, aucun pixel (le descripteur d'image seul).
- Normalisé : session ⇒ 1 ; tâches renumérotées 1, 2, 3… dans l'ordre de première apparition ;
  chemin du fichier réduit à son nom ; JSON indenté de 2 espaces, clés dans l'ordre des champs
  Rust, un tableau ou un objet de scalaires sur une seule ligne, fin de ligne finale.
- Sources : le corpus **généré** seulement (`corpus/manifest.toml`), jamais le corpus privé.
  Moins de 2 Mo au total.

Vérifié par `crates/ma-engine/tests/recordings.rs` (types du contrat, réponses prêtes et session 1,
corpus généré, taille ; `ts_ref` rejoué au calme et sous charge avec des réponses différées
redonne le fichier commité) et par `cargo xtask mock record --check` (les quatre fichiers).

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
nouveau champ facultatif, nouvelle variante, nouvelle méthode, nouvelle borne). Le test
`contract_only_grows` (`crates/ma-engine/tests/contract.rs`) vérifie que chaque ligne de
`v1-names.txt` existe encore ; un nom retiré ou renommé le fait échouer avec
`rupture du contrat : voir contract/README.md`.

Une rupture nécessaire (retrait, renommage, changement de type ou de sens) :

1. incrémenter `API_VERSION` (`crates/ma-engine/src/api/mod.rs`) ;
2. créer l'instantané de la nouvelle version : `MA_BLESS=1 cargo nextest run -p ma-engine contract`
   (écrit `v<N>-names.txt` s'il n'existe pas, et `engine-api.ts`) ;
3. réenregistrer : `cargo xtask mock record` ;
4. noter la rupture dans le registre d'exécution et dans `docs/05-feuille-de-route-mvp.md`.

Un ajout régénère `engine-api.ts` (et les enregistrements s'il touche une réponse du scénario),
sans toucher à `v1-names.txt`.
