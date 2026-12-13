# MVP — M5 Moteur applicatif (`ma-engine`) : plan d'implémentation

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Une crate `ma-engine` donne à l'interface un seul point d'entrée : elle tient le fichier ouvert, ordonne les travaux de fond derrière la navigation, répond à toutes les requêtes sans jamais figer l'appelant, remonte toutes les erreurs, produit les exports, et fixe le contrat (types Rust sérialisables, TypeScript généré, enregistrements pour le mock) sur lequel M6 démarre.

**Architecture:**
- `ma-engine` : façade `Engine` (`Send + Sync`), une session au plus, identifiée. Les requêtes en mémoire s'exécutent sur le fil appelant ; celles qui lisent la base ou le fichier passent par des fils « interactifs » avec un budget de 80 ms (`QUERY_BUDGET`), au-delà duquel elles deviennent une tâche à résultat différé : le fil appelant rend toujours la main en moins de 100 ms. Toute réponse cite sa session (`Reply` ou `Answer`, spec §3.1). Un ordonnanceur à fils dédiés tient les tâches (identifiant, état, progression, annulation) et n'admet qu'une passe de fichier à la fois. Un canal d'événements unique, borné, fusionne les progressions.
- Les crates du dessous reçoivent ce qui leur manque pour être pilotées sans blocage : `ma-store` (rang par marques, connexion des analyses, `discard` qui interrompt), `ma-decode` (erreurs typées, demandes « proches », événements bornés), `ma-open` (ouverture sans attente, syntaxe annulable, jeux validés seulement), `ma-tr101290` (analyse lancée identifiée, attente sans sondage).
- Le contrat vit dans `ma-engine::api` (types `serde`, distincts des types internes) ; `ts-rs` en tire `contract/engine-api.ts`, vérifié par un test de fraîcheur. Le moteur ne dépend ni de Tauri ni de `ma-ffmpeg` : la fabrique de décodeurs lui est donnée.

**Tech Stack:** Rust stable (édition 2024), `serde`, `serde_json`, `toml` 1, `ts-rs` 12 (MIT), `fluent-bundle` 0.16 (Apache-2.0 OR MIT), `rusqlite` (déjà présent), `thiserror`, `tempfile` et `proptest` (dev). Bancs : `session_bench` (nouveau, `ma-engine`), `engine_bench` (`ma-ffmpeg`), `tr_bench`, `report_bench`, `index_bench`.

**Spec:** `docs/superpowers/specs/2026-12-06-m5-moteur-applicatif-design.md` (décisions du porteur §2 et choix du rédacteur §10, qui font foi). Entrées : `docs/05-feuille-de-route-mvp.md` (toutes les lignes « M5 » et « M5/M6 »), `docs/02-stack-technique.md` (§2, §3.5, §3.6, §4, §9), `docs/09-mesures-m3.md` (§1 à §3), `docs/10-mesures-m4.md` (§1), `docs/06-mesures-m1.md` (§2.1), `requirements/mvp/*.yaml`.

## Décisions à valider par le porteur

Le plan est écrit en supposant chaque recommandation acceptée. Ce que la spec a tranché (§2, §10) n'est pas repris.

| # | Décision | Recommandation et raison |
|---|---|---|
| D1 | **Ce qui reste dans `ma-open`, ce qui monte dans `ma-engine`.** | Restent dans `ma-open` : registre, lecteurs, `Opener`, `OpenTask`, `SyntaxAccess`, `SyntaxAnalysis`. `Current` est **supprimé** (seuls ses tests l'appellent) : la session de `ma-engine` le remplace, avec l'état `Idle`. `OpenTask::take` (attente sans borne) est remplacé par `OpenTask::take_ready`, qui n'attend pas ; l'enveloppe `Taken` disparaît (elle ne relayait ni `transport`, ni `syntax`, ni `syntax_analysis` : voir « Écarts relevés dans le code »). `ma-engine` dépend de `ma-core`, `ma-io`, `ma-es`, `ma-ts`, `ma-store`, `ma-tr101290`, `ma-open`, `ma-decode` ; **pas** de `ma-ffmpeg` (fabrique `DecoderFactory` injectée ; `ma-ffmpeg` en dépendance de développement pour les tests, le banc et l'enregistreur). |
| D2 | **`ts-rs` ou `specta` ; emplacement du TypeScript.** | **`ts-rs` 12.0** : version stable, licence MIT (dans `deny.toml`), dépendances `thiserror` et `syn`/`quote`/`proc-macro2` déjà présentes. `specta` n'existe qu'en 2.0.0-rc.28 (pré-version). Un seul fichier versionné, **`contract/engine-api.ts`** à la racine (M6 n'a pas encore de dossier), assemblé à partir de `TS::decl()` de chaque type, dans l'ordre d'une liste unique. Les entiers 64 bits sont déclarés `number` (`#[ts(type = "number")]`) : `serde_json` les écrit en nombres, et les valeurs du moteur (offsets, ticks de 27 MHz, PTS) restent sous 2^53. `cargo deny check` fait partie de la Tâche 1. |
| D3 | **Forme de l'API.** | Méthodes de `Engine`, une par requête, nommées `famille_objet` (`report_page`, `syntax_frame`). Chacune prend le `SessionId` et rend `Result<Answer<T>, ApiError>` (`Answer { session, value }`) ou `Result<Reply<T>, ApiError>` : **toute réponse porte son `SessionId`** (spec §3.1, pré-vol F10). `Reply::Ready { session, value }` si la réponse arrive dans le **budget de 80 ms** (`QUERY_BUDGET`, pour que l'appelant reprenne la main en moins de 100 ms), sinon `Reply::Deferred { session, job }` : la requête continue comme tâche annulable, son résultat se prend par `job_result`. Une requête différée plus récente de la même méthode annule la précédente. La couche Tauri de M6 enveloppe : une commande par méthode. |
| D4 | **Forme de l'ordonnanceur.** | **Fils dédiés nommés, pas `rayon`** : les travaux sont longs, bloquants (fichier, SQLite) et annulables ; le vol de tâches de `rayon` n'a pas de priorités et un travail bloquant y affame le groupe. Trois files, des fils propres à chaque priorité (un travail de fond n'occupe jamais un fil interactif) : `ma-int-{0,1}` (2), `ma-near` (1), `ma-bg-{0,1}` (2). Les passes existantes (indexation, fils `ma-tr`, contrôle de syntaxe) gardent leurs fils ; l'ordonnanceur les **admet** (les lance), les suit et les annule. **Une seule passe de fichier à la fois** (`MAX_FILE_PASSES = 1`) : TR 101 290 et débits demandés ensemble font une passe, le contrôle de syntaxe la suivante. C'est la configuration mesurée en 09 §2, où D8 tient en VA-API. *Note du 2026-12-13 (Tâche 22) :* amendée en Tâche 10 : un 6ᵉ fil, `ma-sched-tick`, émet la progression des tâches en cours au moins une fois par seconde ; `MAX_FILE_PASSES` est compté sur toute la machine, toutes sessions confondues. |
| D5 | **Céder à la navigation ; limite en décodage logiciel.** | Les demandes d'image vont au `FrameService` (son fil), jamais dans une file de l'ordonnanceur. En **décodage logiciel** (mode effectif du `FrameService`) et pendant qu'une navigation est active (demande d'image en attente, ou servie depuis moins de `NAV_HOLD = 150 ms`), les lectures de fichier des passes de fond attendent à une **barrière** (`NavGate`), au plus `MAX_YIELD = 100 ms` par lecture : la passe ralentit mais avance, et l'annulation reste sous 500 ms. En matériel, la barrière ne retient rien. La barrière enveloppe le lecteur (`ReadAt`) donné aux analyses ; aucun code d'analyse ne change. *Note du 2026-12-13 (Tâche 22) :* amendée en Tâche 21 (décision du contrôleur, sur mesure ; registre d'exécution non versionné) : la barrière vaut aussi en décodage matériel (9d1e48b), avec un plancher de progression par lecteur de fond partagé du média, 32 Mio ou 100 ms de lecture libre après chaque attente (b8ea889, b00ec4e) ; sans plancher, la passe de syntaxe s'arrêtait sous navigation continue. D8 en VA-API est atteint ; en logiciel ×1,14, écart inscrit dans 05 pour M6 (`11-mesures-m5.md` §1, §2). |
| D6 | **Fusion et taille du canal d'événements.** | Deux parties sous un verrou. (a) Table des **derniers états**, une entrée par clé : progression d'indexation, progression de chaque tâche, compteurs du rapport, mode de décodage. Une nouvelle valeur remplace l'ancienne. (b) **File** des événements qui ne se fusionnent pas (changement d'état de session, qui peut porter une erreur ; fin de tâche, message du cycle de vie, résultat d'image, événement de décodage), `EVENT_QUEUE_CAP = 1 024`. File pleine : elle est vidée et remplacée par un seul `Event::Resync` ; l'appelant relit alors `jobs()`, `session()` et `lifecycle()`, qui gardent tout (rien n'est perdu, la mémoire est bornée). Débit : au plus 10 par seconde et par clé (02 §3.5), au moins 1 par seconde pendant une analyse. *Note du 2026-12-13 (Tâche 22) :* amendée en Tâches 9 à 11 : un débordement vide aussi les derniers états fusionnés (rendus par `jobs()` et `session()`) ; les fins de tâche restent dans `jobs()` tant qu'elles ne sont pas lues (finale livrée, ou rendue par `jobs()`) ; `session()` garde la dernière session, échouée comprise, jusqu'à l'ouverture suivante ; `lifecycle()` garde 256 messages, limite assumée. |
| D7 | **Réglages : fichier et schéma.** | `$XDG_CONFIG_HOME/media-analyzer/settings.toml` (à défaut `~/.config/media-analyzer/settings.toml`), `version = 1`, écrit par fichier temporaire du même dossier, `fsync`, puis `rename`. Fichier illisible ou de type faux : renommé `settings.invalid.toml` (remplace le précédent), message `settings-invalid`, valeurs par défaut. Version supérieure à 1 : renommé `settings.v<N>.toml`, message `settings-newer-version`. Valeur hors bornes : ramenée à la borne, message `settings-clamped`. Clés inconnues ignorées. Sections : `[ui]`, `[video]`, `[analysis]`, `[report]`, `[tr101290]`, `[formats]` (détail en Tâche 8). |
| D8 | **Enregistrements du mock.** | Un fichier JSON par fichier du corpus généré, commité : `contract/recordings/{ts_ref,tr_cc,mpts_3prog,es_h264}.json`. Forme : `{ api_version, file, calls: [{ method, request, response }], events: [...] }`, identifiant de session ramené à 1, chemins relatifs au corpus, aucun pixel (le descripteur d'image seul), aucune durée. Produits par l'exemple `record_mock` de `ma-engine` (pas un binaire livré), lancé par **`cargo xtask mock record`** ; `cargo xtask mock record --check` compare sans écrire. Visé : moins de 2 Mo au total. |
| D9 | **Pagination par rang.** | Table `message_marks(run, k, seq)` tenue par l'écrivain : `seq` du message enregistré de rang `k × 4 096` de son analyse. Le rang d'une ligne sous un filtre fait des seules analyses courantes se résout par ces marques, sans `OFFSET` de plus de 4 095 lignes. Sous un autre filtre (gravité, famille, PID, texte), `OFFSET` reste, sur l'ensemble filtré ; son coût est mesuré en Tâche 21. L'alternative (curseur `seq` seul, sans accès par numéro de ligne) ne permet pas une barre de défilement exacte. |
| D10 | **Jeu redéfini entre les deux champs ; jeux non validés.** | `au_syntax` et `au_data` reçoivent **deux jeux de lignes** : `before` (en vigueur à N − 1) et `own` (portées par l'entrée N). Le contexte part de `before` ; les unités de paramètres de l'AU s'appliquent dans l'ordre du flux ; l'arbre de gauche montre les jeux en vigueur à la fin de l'entrée. L'interprétabilité se juge sur les unités qui précèdent la 1re tranche. Une requête de syntaxe sur une entrée dont les lignes ne sont pas validées (`decode_idx ≥ Store::committed_frames`, indexation en cours) rend `NotReady` au lieu d'un résultat possiblement faux. |
| D11 | **Statuts des exigences en fin de M5.** | Règle de M2b à M4 (`implemented` si tous les niveaux sont couverts). Passe en `implemented` : **SET.PERSIST.01** (niveau `unit` seul). Restent `validated`, couvertes au niveau `unit` : RPT.EXPORT.01, RPT.TABLE.01, STRUCT.TREE.07, NAV.BTN.01, NAV.MODE.01, SET.VIDEO.01, STRUCT.OPEN.05 (`ui` en M6), PERF.JOB.01 (`e2e` en M6). Aucun texte reformulé. RPT.TABLE.01 cite « les 12 messages du TS de référence » : le test `unit` vérifie les six colonnes sur **tous** les messages de `ts_ref` ; si leur nombre n'est pas 12, l'écart est inscrit dans 05 pour M6 (critère à reformuler par le porteur), sans changer le statut. |
| D12 | **Protocole de mesure de `11-mesures-m5.md`.** | Méthode de 09 §1.1 et §2.1 (séries appariées, machine calme). (a) **D8 en VA-API, critère de fin** : `session_bench` sur `uhd_big`, analyses lancées automatiquement et relancées pendant tous les scénarios, contre « jamais lancées » ; chaque mesure ≤ 1,10 fois sa valeur sans analyse, ou un pas lent de plus. (b) Logiciel : même série, publiée, non bloquante. (c) **Régression ×1,10** : `session_bench` (par le moteur) contre `engine_bench --analysis off` et `index_bench` du même commit. (d) Annulation < 500 ms de chaque genre de tâche. (e) Export de 5 M de messages : durée et `VmHWM`. (f) Page du milieu à 5 M de messages par rang. Détail en Tâche 21. |
| D13 | **Créneau à octet de synchro faux** (report M3, T6). | Un créneau `BadSync` **isolé** (le créneau suivant est un paquet valide à la période) est lu par l'indexeur comme un paquet si son en-tête est cohérent : PID déjà vu et compteur de continuité attendu. Sinon il reste sauté. L'image perdue de `tr_sync` est retrouvée ; l'indicateur 1.2 le signale toujours. La garde d'index change pour `tr_sync` seulement (exception nommée). *Note du 2026-12-13 (Tâche 22) :* règle amendée en Tâche 7 (décision du contrôleur) : `tr_sync` a deux créneaux faux consécutifs, qu'un créneau « isolé » ne retrouve pas. Est lue une **suite bornée** de créneaux `BadSync` (au plus `MAX_BAD_SYNC_RUN = 4`) terminée par un paquet valide à la période, chaque créneau lu si son en-tête est cohérent (PID connu, compteur de continuité enchaîné) ; une suite plus longue reste sautée. L'indicateur 1.2 signale toujours chaque créneau. Le sujet du commit 3623f1c dit encore « isolé ». |
| D14 | **« Nombre de GOP décodés lors d'un saut »** (SET.VIDEO.01). | `video.jump_gops`, de 1 à 4, défaut 1. Il étend le préchargement avant : `PrefetchConfig.ahead = 8 × jump_gops`, `NavConfig.cache_frames = 48 + 8 × (jump_gops − 1)`. La valeur 1 est le comportement mesuré en M1. Lecture retenue faute de définition plus précise dans 01 §F18 et 03 ; à confirmer. *Note du 2026-12-13 (Tâche 22) :* au pas à pas par demandes de vue, la formule paraissait trop juste face au remplissage `keep_ahead = 16` de `ma-decode` (note de la Tâche 14) ; mesuré en Tâche 21, le candidat `cache_frames ≥ behind + ahead + keep_ahead + marge` ne change ni la proportion de pas décodés ni les durées (`11-mesures-m5.md` §4) ; formule et défaut gardés, note close. |
| D15 | **Réglages qui s'appliquent sans redémarrage.** | Décodage matériel et `jump_gops` : le `FrameService` de la piste courante est reconstruit. `[tr101290]` : l'analyse TR est relancée si une analyse TR existe (finie, annulée ou en cours). `analysis.launch` : s'applique à la prochaine fin d'indexation. Langue : index de recherche reconstruit en tâche de fond. `report.mute_after` : à la prochaine ouverture (l'option est fixée à la création de la base). |

*Notes du 2026-12-13 (Tâche 22), décisions prises pendant l'exécution :*
- **Option C, amendée en Tâche 16** : la politique `Always` lance les analyses sans attendre le mode de décodage ; une session sans piste vidéo, ou avec `hw_decode = off`, est traitée en `Software` (lancement à la demande) sans attendre une image décodée. Sinon, la décision attend le mode publié par le `FrameService`.
- **Mode Rap** (décision du porteur, 2026-12-08) : toute image où le décodeur peut démarrer (`rap != None`), images I MPEG-2 à GOP ouvert comprises, et non la seule lecture littérale de NAV.MODE.01 (I à GOP fermé). NAV.MODE.01 est reformulée en conséquence (1331396).
- **Sous-famille TR 101 290** (Tâche 17) : la sous-famille d'un message TR est sa priorité (« p1 », « p2 »), comme TR 101 290 regroupe ses indicateurs ; le code de l'indicateur est porté à part (`ReportRow.indicator`) et par le filtre d'identifiants.
- **Enregistrements du mock** (porteur, 2026-12-11) : format compact accepté (tableaux et objets de valeurs simples sur une ligne, moins de 2 Mo au total), au lieu du « JSON indenté de 2 espaces » de la Tâche 18.

## Choix de conception (laissés au concepteur par la spec §9)

- **Session.** `SessionId` : compteur du processus à partir de 1, jamais réutilisé. Une méthode appelée avec un identifiant qui n'est pas celui de la session courante rend `ApiError::SessionClosed`. La session garde un `Arc` de ses objets : une requête en cours quand la session change finit sur ses propres données, et sa réponse est remplacée par `SessionClosed` avant d'être rendue. Toute réponse porte le `SessionId` de la session qui l'a produite (`Reply::{Ready, Deferred}.session`, `Answer.session`) ; seuls `close` et `cancel_job` (qui ne rendent rien) et les accès aux octets hors JSON (`frame_pixels`, `syntax_bytes`) n'en portent pas. *Note du 2026-12-13 (Tâche 22) :* `select_video` rend un `Answer<()>`. Les méthodes globales du moteur, qui ne prennent pas de session, n'en portent pas non plus : `open` (elle en crée une et rend son identifiant), `session` (la session est dans `SessionInfo`), `lifecycle`, `settings` et `set_settings`. Addendum du gel du contrat (Tâche 18) : `set_settings` tient la règle des 100 ms. La valeur est appliquée en mémoire avant le retour, messages `settings-clamped` compris ; l'écriture atomique du fichier (temporaire, `fsync`, `rename`, `fsync` du dossier) se fait sur le fil `ma-settings`, sérialisée, la dernière valeur demandée gagnant ; son échec arrive au journal (`settings-write-failed`). La fermeture du moteur attend la dernière écriture (au plus 2 s).
- **États** : `Idle`, `Opening`, `NeedsFormat` (extension inconnue), `Ready`, `Failed`, `Closed`. `Ready` dès la 1re image publiée, indexation en cours.
- **Fermeture.** `close` et `open` rendent la main sans attendre : tâches annulées, puis `MediaFile::close` (qui n'attend rien), puis les objets de la session sont donnés au fil `ma-reaper`, qui les lâche (le `Drop` du `FrameService` joint son fil).
- **Lancement des analyses.** Le moteur ouvre toujours en `Launch::OnDemand` (jamais greffé sur l'indexation : règle des 10 %). La décision se prend au premier instant où l'indexation est finie **et** le mode de décodage connu (`Hardware` ou `Software`).
- **État agrégé d'un nœud** (STRUCT.TREE.07) : `Error` si un message d'erreur ou un indicateur en erreur concerne le nœud ou un descendant ; sinon `Warning` de même ; sinon `Pending` tant que l'indexation n'est pas finie ; sinon `Ok`. Les analyses à la demande non lancées ne retiennent pas `Ok`. *Note du 2026-12-13 (Tâche 22) :* les indicateurs TR 101 290 en erreur ou en avertissement **allument l'état** du nœud, mais **ne s'ajoutent pas** à ses compteurs `errors` et `warnings`, qui ne comptent que les messages (les occurrences TR sont déjà des messages : les y ajouter compterait une fois de trop ; écart accepté à la revue de la Tâche 12).
- **Vignettes** : demandes « proches » du même `FrameService` (`request_near`), servies quand aucune demande explicite n'attend, annulées en bloc quand la fenêtre change.
- **Pixels** : gardés par ticket dans la session (2 images de la vue, 256 vignettes, LRU) ; `frame_pixels` rend un `Arc`. Le JSON ne porte que le descripteur.
- **Texte** : aucune réponse n'en contient. Un message est un `MsgRef { id, params }`. Les noms normatifs (`Interp::Name`) sont des chaînes non traduites, comme en M4.

## Global Constraints

- Règles de M0 à M4 : GPL-3.0-or-later, édition 2024, Rust stable, `clippy -D warnings` (pedantic), `cargo deny`, **90 % des lignes** par crate `crates/ma-*`, `cargo xtask ci` vert en local, aucune CI GitHub hors étiquette `v*`. Textes et documents en français, identifiants en anglais. `ma-engine` a `[lints] workspace = true`.
- `unsafe` **uniquement dans `ma-ffmpeg`** ; `ma-engine` hérite de `unsafe_code = "forbid"`.
- `ma-engine` ne dépend ni de Tauri, ni d'une bibliothèque graphique, ni de `ma-ffmpeg` (hors dépendances de développement).
- **Aucun appel de l'API n'attend sans borne** : fil appelant bloqué au plus 100 ms par requête (`QUERY_BUDGET = 80 ms` d'attente, puis réponse différée ; `wait_frame` ramène son délai à `QUERY_BUDGET`) ; `open`, `close`, `cancel_job`, `set_settings` rendent la main en moins de 100 ms.
- **Annulation** : toute tâche est arrêtée (état `Cancelled` lisible) en moins de **500 ms** ; ses résultats partiels restent consultables.
- **Le moteur n'émet aucun texte en langue naturelle** hors exports : identifiant Fluent (`[a-z][a-z0-9-]*`) et paramètres typés, présents dans `locales/{fr,en}/engine.ftl` avec les mêmes variables (`catalog_is_complete` dans chaque crate qui déclare des messages, dont `ma-engine`).
- **Types du contrat distincts des types internes** : aucun type de `ma-store`, `ma-open`, `ma-decode`, `ma-ts`, `ma-tr101290` ou `ma-core` n'apparaît dans une signature publique de `ma_engine::api`.
- **Mémoire bornée** : rien dans `ma-engine` ne croît avec le nombre de messages, d'événements non lus ou la durée du fichier. PERF.INDEX.02 (< 200 Mo sur `uhd_big`) reste vrai.
- **Régression** : chaque mesure d'un banc de 06 à 10 passée par le moteur vaut au plus 1,10 fois sa référence (règle de D8, 09 §2).
- Contraintes de base de M2b à M4 reconduites (SQLite `bundled`, WAL, un seul écrivain, lots de 8 192 lignes, la navigation n'attend jamais l'écrivain, sourdine `DEFAULT_MUTE_AFTER = 1_000`).
- Après la Tâche 18 (gel), le contrat ne reçoit que des **ajouts**. Une rupture nécessaire régénère les enregistrements, incrémente `API_VERSION`, et se note dans le registre d'exécution et dans 05.
- Tests : locaux seulement ; ressource absente ⇒ message explicite, jamais d'abandon silencieux (`corpus absent : lancer cargo xtask corpus gen`, `uhd_big absent : test non exécuté (cargo xtask corpus gen --big)`). Les tests de minutage rejoignent le groupe `serial-timing` de `.config/nextest.toml`.
- `#[covers("ID")]` ne marque que les tests qui vérifient un critère d'acceptation de l'exigence citée.
- Commits en français, sous l'identité du dépôt (Bertrand GUYOT), message terminé par `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Le PDF `CMA-1820-User-Guide.pdf` reste hors du dépôt : ne jamais l'ajouter à un commit.
- Les enregistrements du mock viennent du **corpus public généré seulement**, jamais du corpus privé.
- Machine de référence : NUC i7-10710U, Ubuntu 24.04, FFmpeg 6.1. Mesures au calme : charge sur 1 min < 1,5 au lancement, `uptime` et `top` relevés avant et après chaque série.

## Review Focus

1. **Requête en cours quand le fichier change** (ouvrir B pendant qu'une requête lente tourne sur A) : la réponse est `SessionClosed`, jamais une donnée de B ni de A présentée comme courante. Test : Tâche 11, `request_racing_a_switch_never_answers_for_another_file`.
2. **Personne ne lit les événements** pendant une indexation et une analyse complètes : la mémoire du canal reste bornée, un seul `Resync` est rendu à la reprise, et chaque fin de tâche se retrouve dans `jobs()`. Test : Tâche 9, `unread_channel_stays_bounded_and_resyncs`.
3. **Export vers un chemin impossible ou déjà occupé** (dossier absent, dossier en lecture seule, fichier existant, annulation à mi-course) : erreur typée, aucun fichier partiel, fichier existant intact. Test : Tâche 19, `failed_or_cancelled_export_leaves_the_path_untouched`.
4. **Fichier de réglages d'une autre provenance** (version plus récente, valeur hors bornes comme `mean_rate_window = 3600 s` ou `jump_gops = 0`, clé inconnue, fichier vide) : le moteur démarre toujours, signale, et n'écrase pas ce qu'il n'a pas compris. Test : Tâche 8, `foreign_settings_never_prevent_startup`.
5. **Fichier tronqué ou remplacé pendant la session** : l'image demandée échoue avec `ApiError::Io { kind: Truncated | Modified }`, la session reste `Ready`, le rapport et les exports déjà possibles le restent. Test : Tâche 14, `file_truncated_while_open_gives_a_typed_error_and_the_session_survives`.

## Écarts relevés dans le code (à corriger par les tâches nommées)

- **`ma-open::task::Taken`** n'implémente que huit méthodes de `MediaFile` : `transport()`, `syntax()` et `syntax_analysis()` d'un fichier rendu par `OpenTask::take` rendent `None` (défauts du trait). Tâche 6.
- **`OpenStatus::Failed` sans erreur après `Current::file`** : sans objet une fois `Current` supprimé. Tâche 6.
- **05 dit `other_video` à créer** : `TsFile::source(pid)` partage déjà le cache et l'identité ; reste `TsAuSource::for_video`, public, qui prend un cache de l'appelant. Tâche 4.
- **Spec §3.6 « validation qui manque à `TrConfig` »** : `mean_rate_window` est plafonné en silence et `enabled` est un tableau public indexé par rang. Tâche 6.
- **RPT.TABLE.01 « 12 messages »** : nombre de la maquette, non garanti par `ts_ref` (D11).

## Amendements du pré-vol (2026-12-07)

Constats de `.superpowers/sdd/2026-12-06-mvp-m5-moteur-applicatif/preflight.md`, tous acceptés ; chaque correction est portée dans la tâche qui la possède.

1. `ParamValue` en `#[serde(tag = "type", content = "value")]` ; aller-retour des quatre genres testé (Tâche 1).
2. `tag = "type"` pour les seules énumérations à données ; les énumérations unitaires en chaînes `snake_case` (Tâches 1, 8, 11).
3. Tests des types `pub(crate)` (réglages, canal, ordonnanceur, barrière) en tests unitaires dans `src/` (Tâches 8, 9, 10).
4. Crochets de test : `EngineOptions.test: TestHooks` (registre, options de base, rapport de nettoyage), `Engine::test_media`, lecteur factice sur `FakeSource`, `Store::sleep_on` (Tâches 3, 11 ; utilisés en 12 à 16, 19, 20).
5. `QUERY_BUDGET = 80 ms` : l'appelant reprend la main en moins de 100 ms (Global Constraints, D3, Tâches 10, 16).
6. Les événements `Session` ne se fusionnent pas (D6, Tâches 9, 11).
7. `TransportAnalysis::analyze -> Result<Vec<(RunKind, RunId)>, AnalyzeError>` (Tâches 6, 16).
8. Ordre : analyse TR de la Tâche 12 lancée par `test_media` ; chaque tâche 12 à 17 étend `request_racing_a_switch_never_answers_for_another_file` ; la Tâche 17 étend les tests des Tâches 14 et 16 qui appellent `report_page`.
9. `NotReadyReason::JobRunning` (Tâche 1) ; `JobResult` et `job_result` dès la Tâche 11, chaque tâche y ajoute sa variante ; `syntax_bytes` borné, sans `Reply` (Tâches 10, 11, 15).
10. Toute réponse porte son `SessionId` : `Reply::{Ready, Deferred}.session` et `Answer<T>` pour les méthodes qui rendent une donnée directement (Tâches 1, 11, 13 à 20).
11. Messages de démarrage pris d'une seule source (`CleanupReport::messages` s'il existe, sinon `Workspace::startup_messages`) (Tâche 11).
12. `Store::message_counts_by_node` (comptage par `(pid, program)` des analyses courantes) (Tâches 2, 12).
13. Listes de fichiers complétées (`AuSource` de `ma-testkit` et `ma-core/tests` ; appelants de `reference_pid`, `first_program`, `is_detached`) (Tâches 4, 7).
14. Bornes de minutage élargies ou remplacées par des compteurs, tests inscrits dans `serial-timing` (Tâches 2, 9, 10, 13).
15. Enregistreur : `Deferred` résolu par `job_result`, `JobId` renumérotés, états finaux seuls (Tâche 18).
16. `SettingsStore::set` : l'erreur porte ses messages (Tâches 8, 11).
17. `wait_frame` ramène `timeout` à `QUERY_BUDGET` (Tâches 14, 21).
18. `TrConfig::from_text` retiré (Tâche 6).
19. Fichiers `api/event.rs`, `events.rs`, `messages.rs` ajoutés là où un événement ou un message naît ; `FrameError::Viewport` ⇒ `InvalidRequest { field: "region" }` ; repli ⇒ `decode-fallback` (`detail`) (Tâches 12, 13, 14, 16).
20. `ma_open::ForcedFormat` (au lieu d'un second `FormatChoice`) ; `Locale { Fr, En }` défini en Tâche 17, repris en Tâches 19 et 20.

## Reports de 05 → tâches

| Report (section de 05) | Tâche |
|---|---|
| M2a : `FrameError::Io` typé (`Truncated`, `Modified`) ; M2b : erreurs de lecture typées, `Discarded` | 4 |
| M2a : `other_video` (cache et identité partagés) | 4 |
| M2a, M4 : taille d'image du `Navigator` par séquence (`SeqInfo`) | 4 (mécanisme), 14 (taille donnée par le moteur) |
| M2a : sens du préchargement après un saut arrière lointain | 4 |
| Dette hors jalons : événements du `Navigator` et du `FrameService` non bornés | 4 |
| M2a : service retiré de la SDT | 7 |
| M4, M3 (M5/M6) : contrôle de syntaxe, contrôles TR et débits à la demande ; lancement après l'indexation | 16 |
| M4 : `stats` linéaire au premier appel | 5 |
| M4 : `data()`, `stats()`, `poc()` non bornés, sans annulation | 5 (annulation), 15 (budget et tâche différée) |
| M4 : lignes `param_sets` visibles après validation seulement | 5, 15 |
| M4 : jeu redéfini entre les deux champs d'une entrée | 5 |
| M4 : défaut `Full` des constructeurs | 7 |
| M4 : contrôle qui relit le fichier une fois par piste, coût à froid | 21 (mesure à froid ; NFS réinscrit s'il n'y a pas de montage) |
| M4 : `close` annule le fichier avant le contrôle de syntaxe | 6 |
| M4 : `syn-events-lost` déclaré dans `ma-ts`, émis pour un ES brut | 7 |
| M3 : connexion propre aux analyses (facteur 6,6) | 3, mesuré en 21 |
| M3 (M5/M6) : navigation dégradée en logiciel pendant une analyse | 10 (barrière), 21 (mesure) ; e2e réinscrit en M6 |
| M3 (M5/M6) : clés d'état périmées | 12, 16 |
| M3 : `messages_at` par `OFFSET` | 2 |
| M3 (M5/M6) : groupes et compteurs restreints aux analyses courantes | 2 |
| M3 : créneaux à octet de synchro faux | 7 (D13) |
| M3 : sourdine d'un MPTS dépendante du minutage | 16 (analyses jamais greffées sur l'indexation) |
| M3 : `run()` rend l'analyse précédente juste après `analyze` | 6, 16 |
| M3 : fils de réanalyse qui s'accumulent ; attente de l'index toutes les 2 ms | 6 (attente), 10 (admission) |
| M3 : API publiques sans appelant | 6 (`TrConfig`), 7 (les autres) |
| M2b : erreurs du cycle de vie non remontées | 3 (`CleanupReport`), 11 |
| M2b : `Store::discard` bloquant | 3 |
| M2b : repli `/var/tmp` ; ancêtres du dossier de travail | 3 |
| M2b : filtre « sans PID » | 2 |
| M2b : état `Idle` ; `OpenTask::take` sans borne | 6, 11 |
| Fil rouge : alignement exposé par l'API | 15 |

Réinscrits par la Tâche 22 au lieu d'être traités : voir son étape 2.

---

## Structure des fichiers

```
crates/ma-engine/{Cargo.toml, src/{lib.rs,
    api/{mod.rs, ids.rs, error.rs, message.rs, event.rs, job.rs, session.rs, structure.rs, frames.rs, image.rs, syntax.rs,
         transport.rs, report.rs, settings.rs, export.rs, ts.rs (liste des types, assemblage du .ts)},
    engine.rs (façade), session.rs, lifecycle.rs, events.rs (canal), sched.rs (ordonnanceur), gate.rs (NavGate), query.rs (budget),
    settings.rs, convert.rs (types internes → contrat), structure.rs, frames.rs, image.rs, syntax.rs, transport.rs, launch.rs, report.rs,
    export/{mod.rs, csv.rs, text.rs, views.rs, atomic.rs}, fluent.rs (rendu), messages.rs (catalogue)},
    tests/{common/mod.rs (crochets, lecteur factice), contract.rs, session.rs, structure.rs, frames.rs, image.rs, syntax.rs,
           transport.rs, report.rs, export.rs, recordings.rs} (réglages, canal, ordonnanceur et barrière : tests unitaires dans `src/`),
    examples/{record_mock.rs, session_bench.rs}}
contract/{engine-api.ts (généré), recordings/{ts_ref,tr_cc,mpts_3prog,es_h264}.json (générés)}
crates/ma-core/src/media.rs (AuReadError)
crates/ma-store/src/{schema.rs, report.rs, writer.rs, store.rs (voies de lecture, interruption), workspace.rs, lib.rs}, tests/{report.rs, report_scale.rs, workspace.rs}
crates/ma-decode/src/{navigator.rs, service.rs, decoder.rs (DecodeEvent::Dropped), fake.rs, plan.rs, lib.rs}
crates/ma-es/src/syntax.rs ; crates/ma-ts/src/{source.rs, index.rs, structure.rs, file.rs, clock.rs, messages.rs}
crates/ma-open/src/{task.rs, registry.rs, readers.rs, syntax.rs, check.rs, es_file.rs, lib.rs}, tests/{task.rs, syntax.rs, index_guard.rs}
crates/ma-tr101290/src/{session.rs, config.rs}
xtask/src/{main.rs, mock.rs (nouveau)} ; .config/nextest.toml ; locales/{fr,en}/engine.ftl ; deny.toml (inchangé sauf besoin constaté)
requirements/mvp/{rapport,structure,navigation,reglages,performance}.yaml ; docs/{05-feuille-de-route-mvp.md, 11-mesures-m5.md (nouveau)}
```

---

### Task 1 : `ma-engine` — crate, socle du contrat, TypeScript généré et test de fraîcheur

**Files:**
- Create: `crates/ma-engine/{Cargo.toml,src/{lib.rs,messages.rs,api/{mod.rs,ids.rs,error.rs,message.rs,event.rs,job.rs,session.rs,ts.rs}},tests/contract.rs}`, `contract/engine-api.ts`
- Modify: `locales/{fr,en}/engine.ftl`

**Interfaces:**
- Produces (`ma_engine::api`, tous `#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]`, champs en `snake_case`). **Règle serde des énumérations** (pré-vol F1, F2), valable pour tout le contrat et pour les réglages : une énumération dont une variante au moins porte des données est en `#[serde(tag = "type", rename_all = "snake_case")]`, avec des variantes struct ou unitaires (jamais de variante tuple sous `tag` seul) ; une énumération **toute unitaire** (`Severity`, `IoKind`, `NotReadyReason`, `SessionState`, `Priority`, `JobKind`, `JobState`, `JobStep`, `AnalysisKind`, puis `FormatChoice`, `Language`, `Theme`, `HwDecode`, `LaunchPolicy`, `NavMode`, `NodeState`…) est en `#[serde(rename_all = "snake_case")]`, sérialisée comme une chaîne (`"error"`, `"ts"`) et générée en union de chaînes TypeScript.

```rust
pub const API_VERSION: u32 = 1;
pub struct SessionId(pub u64);
pub struct JobId(pub u64);
/// Étiquette et contenu séparés (`{"type":"int","value":3}`) : serde refuse une variante tuple d'entier
/// ou de chaîne sous une étiquette interne.
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum ParamValue { Int(i64), UInt(u64), Pid(u16), Text(String) }
/// Message à traduire par l'appelant : identifiant Fluent et paramètres nommés.
pub struct MsgRef { pub id: String, pub params: Vec<(String, ParamValue)> }
pub enum Severity { Error, Warning, Info }
pub enum IoKind { Truncated, Modified, Discarded, NotFound, AccessDenied, Other }
pub enum NotReadyReason { Opening, NotPublished, NotCommitted, IndexIncomplete, NoAnalysis, /** Tâche différée pas encore finie. */ JobRunning }
pub enum ApiError {
    NoSession, SessionClosed { session: SessionId }, NotReady { reason: NotReadyReason },
    UnknownVideo { video: u32 }, UnknownFrame { video: u32, index: u32 }, UnknownJob { job: JobId },
    InvalidRequest { field: String }, Cancelled, Io { kind: IoKind }, Decode { message: MsgRef },
    Unsupported, Workspace { message: MsgRef }, Internal { message: MsgRef },
}
impl ApiError { pub fn message(&self) -> MsgRef; }            // identifiant `api-…` de chaque variante
/// Réponse d'une requête bornée ou différée ; cite toujours la session qui l'a produite (spec §3.1).
pub enum Reply<T> { Ready { session: SessionId, value: T }, Deferred { session: SessionId, job: JobId } }
/// Réponse d'une méthode qui rend sa donnée directement (sans différé) ; cite la session (spec §3.1).
pub struct Answer<T> { pub session: SessionId, pub value: T }
pub enum SessionState { Idle, Opening, NeedsFormat, Ready, Failed, Closed }
pub enum Priority { Interactive, Near, Background }
pub enum JobKind { Index, Transport, SyntaxCheck, Export, SearchRebuild, Query }
pub enum JobState { Pending, Running, Done, Cancelled, Failed }
pub enum JobStep { WaitingForIndex, WaitingForSlot, Reading, Writing, Finishing }
pub struct RunRef { pub kind: AnalysisKind, pub run: u32 }
pub enum AnalysisKind { Tr, Bitrate, Syntax }
pub struct JobInfo { pub id: JobId, pub session: SessionId, pub kind: JobKind, pub priority: Priority, pub state: JobState,
                     /** De 0 à 1 ; `None` si la tâche n'a pas de mesure d'avancement. */ pub progress: Option<f32>,
                     pub step: Option<JobStep>, pub runs: Vec<RunRef>, pub error: Option<ApiError> }
pub struct LifecycleMessage { pub seq: u64, pub severity: Severity, pub message: MsgRef }
pub enum Event {                                              // variantes ajoutées par les Tâches 12, 13, 14 et 16
    Session { session: Option<SessionId>, state: SessionState, error: Option<ApiError> },
    IndexProgress { session: SessionId, bytes_done: u64, bytes_total: u64, complete: bool },
    Job { job: JobInfo },
    Lifecycle { message: LifecycleMessage },
    Resync,
}
pub mod ts { pub fn declarations() -> String; pub const TYPES: &[TypeEntry]; }
```

- **Assemblage du TypeScript** : `ts::TYPES` liste chaque type du contrat (nom, `decl`, dépendances) par la macro locale `contract_types![…]`. `declarations()` rend l'en-tête `// Généré par ma-engine (cargo nextest run -p ma-engine contract). Ne pas modifier.` puis `export const API_VERSION = 1;` puis chaque `export <decl>` dans l'ordre de la liste, séparés par une ligne vide. `u64`, `i64` et `usize` portent `#[ts(type = "number")]`.
- Identifiants Fluent (catalogue `ma_engine::messages::MESSAGES`) : `api-no-session`, `api-session-closed`, `api-not-ready`, `api-unknown-video` (`video`), `api-unknown-frame` (`video`, `index`), `api-unknown-job`, `api-invalid-request` (`field`), `api-cancelled`, `api-io-truncated`, `api-io-modified`, `api-io-discarded`, `api-io-not-found`, `api-io-access-denied`, `api-io-other`, `api-unsupported`, `api-internal`.

- [ ] **Step 1 : Tests qui échouent** (`tests/contract.rs`) :
  - `contract_ts_is_fresh` : `ts::declarations()` égale le contenu de `contract/engine-api.ts` ; avec `MA_BLESS=1` le test réécrit le fichier puis passe. Le message d'échec dit `contrat périmé : MA_BLESS=1 cargo nextest run -p ma-engine contract_ts_is_fresh`.
  - `every_dependency_is_listed` : pour chaque entrée de `TYPES`, chacune de ses dépendances `ts-rs` est dans `TYPES` (aucun type hors liste dans le fichier).
  - `no_bigint_in_the_contract` : `declarations()` ne contient pas `bigint`.
  - `json_round_trip_of_each_base_type` : `serde_json::to_string` puis `from_str` rend la même valeur pour `ApiError::UnknownFrame { video: 256, index: 7 }` (JSON `{"type":"unknown_frame","video":256,"index":7}`), `Reply::<u32>::Deferred { session: SessionId(1), job: JobId(3) }` (JSON `{"type":"deferred","session":1,"job":3}`), `Reply::<u32>::Ready { session: SessionId(1), value: 5 }` (JSON `{"type":"ready","session":1,"value":5}`), `Answer { session: SessionId(2), value: 7u32 }` (JSON `{"session":2,"value":7}`), `Event::Resync` (JSON `{"type":"resync"}`), `Severity::Warning` (JSON `"warning"`), et un `JobInfo`.
  - `msg_ref_params_round_trip` : un `MsgRef` portant un paramètre de chaque genre (`Int(-3)`, `UInt(5)`, `Pid(256)`, `Text("a b")`) se sérialise (JSON des paramètres `{"type":"int","value":-3}`…) et se relit à l'identique.
  - `unit_enums_are_strings` : `declarations()` déclare `Severity` comme `"error" | "warning" | "info"` (union de chaînes), et aucune énumération toute unitaire de `TYPES` ne produit d'objet `{ type: … }`.
  - `errors_have_a_catalogued_message` : pour une valeur de chaque variante d'`ApiError`, `message().id` est dans `MESSAGES` ; `catalog_is_complete`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-engine` ; Expected : FAIL (compilation).
- [ ] **Step 3 : Implémenter** ; générer le fichier (`MA_BLESS=1`).
- [ ] **Step 4 : PASS** — Run: `cargo nextest run -p ma-engine && cargo deny check` ; Expected : PASS, aucune licence refusée (sinon, noter la crate en cause et arrêter : D2 est à revoir).
- [ ] **Step 5 : Commit** : `feat(ma-engine): crate du moteur applicatif, socle du contrat (identifiants, erreurs, tâches, événements), TypeScript généré par ts-rs dans contract/engine-api.ts et test de fraîcheur`.

---

### Task 2 : `ma-store` — rapport : rang par marques, filtre « sans PID », analyses courantes, messages d'une image

**Files:**
- Modify: `crates/ma-store/src/{schema.rs,report.rs,writer.rs,store.rs,lib.rs}`, `crates/ma-store/tests/{report.rs,report_scale.rs}`, `crates/ma-store/examples/report_bench.rs`, appelants de `MessageFilter` (`ma-tr101290`, `ma-open`, `ma-ts`, tests)

**Interfaces:**
- Produces :

```rust
pub const MARK_STEP: u64 = 4_096;
pub enum PidSel { Pid(u16), /** Messages sans PID. */ None }
pub enum RunScope { /** Analyse 0 (indexation) et analyse courante de chaque genre. */ Current, All, Only(Vec<RunId>) }
pub struct MessageFilter { pub severities: Vec<Severity>, pub families: Vec<Family>, pub sub_families: Vec<String>,
                           pub pids: Vec<PidSel>, pub ids: Vec<String>, pub text: Option<String>,
                           /** Défaut : `Current`. */ pub runs: RunScope }
impl MessageFilter { /** Aucun critère autre que `runs` : le rang se résout par les marques. */ pub fn is_plain(&self) -> bool; }
impl Store {
    /// `seq` de la ligne `row` (0 = première) sous `f` ; `None` au-delà de la dernière.
    pub fn seq_at_row(&self, f: &MessageFilter, row: u64) -> Result<Option<u64>, StoreError>;
    /// Messages rattachés à l'image `decode_idx` du PID `pid` (`None` : ES brut), par `seq`, `limit` au plus.
    pub fn messages_of_frame(&self, f: &MessageFilter, pid: Option<u16>, decode_idx: u32, limit: u32) -> Result<Vec<StoredMessage>, StoreError>;
    pub fn message(&self, seq: u64) -> Result<Option<StoredMessage>, StoreError>;
    /// Erreurs et avertissements enregistrés sous `f` (analyses de `f.runs`), par couple `(pid, program)`
    /// (`None` : sans PID ou sans programme) ; lu dans `message_counts` tenue par l'écrivain, sans parcours des messages.
    pub fn message_counts_by_node(&self, f: &MessageFilter) -> Result<Vec<NodeCounts>, StoreError>;
}
pub struct NodeCounts { pub pid: Option<u16>, pub program: Option<u16>, pub errors: u64, pub warnings: u64 }
```

- `messages`, `messages_at`, `message_counts`, `message_groups` : signatures inchangées, restreintes par `f.runs`. `messages_at(f, row, limit)` = `seq_at_row` puis `messages(f, PageFrom::After(seq − 1), limit)`.
- Schéma : `CREATE TABLE message_marks(run INTEGER NOT NULL, k INTEGER NOT NULL, seq INTEGER NOT NULL, PRIMARY KEY(run, k)) WITHOUT ROWID` ; `CREATE INDEX messages_frame ON messages(decode_idx, pid) WHERE decode_idx IS NOT NULL` ; l'index `messages_run` devient `messages(run, seq)`. L'écrivain écrit la marque `(run, k)` dans la transaction du lot qui enregistre le message de rang `k × MARK_STEP` de l'analyse ; une analyse supprimée emporte ses marques.
- **`seq_at_row` sous un filtre `is_plain`**, analyses `R` (4 au plus) :

```
rang_r(s) = k_r × MARK_STEP + count(messages WHERE run = r AND seq > marque_r(k_r) AND seq <= s) + 1 si marque_r(k_r) <= s
            où (k_r, marque_r) est la plus grande marque de r dont seq <= s (0 si aucune)
rang(s)   = somme des rang_r(s)
réponse   = plus petit seq s tel que rang(s) >= row + 1, par dichotomie sur [1, max(seq)], puis
            ajusté au premier seq >= s présent dans une analyse de R
```

  Une seule analyse avec messages : pas de dichotomie (marque `row / MARK_STEP`, puis `OFFSET row % MARK_STEP`). Filtre non `is_plain` : requête `OFFSET` d'aujourd'hui.

- [ ] **Step 1 : Tests qui échouent** :
  - `row_lookup_matches_offset_on_random_runs` (proptest, 3 analyses de 0 à 20 000 messages entrelacés, une analyse remplacée en cours de route) : pour 50 lignes tirées, `seq_at_row` égale le `seq` rendu par la requête `OFFSET` gardée dans le test ; `row == total` ⇒ `None`.
  - `marks_are_written_every_4096_messages` : 10 000 messages d'une analyse ⇒ 3 marques (`k` = 0, 1, 2), dont `seq` est celui du 1er, du 4 097e et du 8 193e message enregistré.
  - `marks_follow_a_replaced_run` : après remplacement d'une analyse TR, aucune marque de l'ancienne ne reste.
  - `filter_without_pid_selects_only_unbound_messages` : 3 messages sans PID, 2 sur 0x100 ; `pids = [PidSel::None]` ⇒ 3 ; `[PidSel::None, PidSel::Pid(0x100)]` ⇒ 5 ; le groupe `(id, pid = None)` se déplie en exactement ses messages.
  - `groups_and_counts_follow_current_runs` : analyse TR 1 (10 erreurs) remplacée par TR 2 (4 erreurs) dont l'ancienne est encore en base pendant la relance ⇒ `message_counts(Current).errors == 4`, `message_groups(Current)` ne cite que TR 2, `RunScope::All` rend 14.
  - `messages_of_frame_uses_its_index` : `EXPLAIN QUERY PLAN` cite `messages_frame` ; 3 messages sur l'image 12 du PID 0x100, 1 sur l'image 12 d'un autre PID ⇒ 3.
  - `counts_by_node_split_pid_and_program` : messages d'erreur sur (0x100, programme 1) ×3, (0x100, sans programme) ×1, (sans PID, programme 2) ×2, avertissement (0x101, programme 1) ×1 ⇒ quatre lignes aux bons compteurs ; une analyse remplacée n'y compte plus (`RunScope::Current`). Si `message_counts` ne porte pas `program`, la colonne lui est ajoutée (clé de sourdine inchangée).
  - `five_million_messages_page_fast` (existant, `report_scale`, groupe `serial-timing`) : la **médiane de 5 appels** de la page du milieu passe de 1 s à **20 ms** (profil dev) ; elle n'est pas relâchée si le test échoue.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-store` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter** ; adapter les appelants de `MessageFilter.pids`.
- [ ] **Step 4 : PASS** — Run: `cargo nextest run --workspace` ; Expected : PASS.
- [ ] **Step 5 : Commit** : `feat(ma-store): rang d'une ligne du rapport par marques (plus d'OFFSET sans filtre), filtre « sans PID », groupes et compteurs des analyses courantes, messages d'une image (reports de M2b et M3)`.

---

### Task 3 : `ma-store` — voie de lecture des analyses, `discard` qui interrompt, espace de travail sûr

**Files:**
- Modify: `crates/ma-store/src/{store.rs,workspace.rs,messages.rs,lib.rs}`, `crates/ma-store/tests/workspace.rs`, `crates/ma-ts/src/index.rs` (`frame_at`), `crates/ma-tr101290/src/observer.rs`, `crates/ma-open/src/check.rs`, `locales/{fr,en}/engine.ftl`

**Interfaces:**
- Produces :

```rust
pub enum ReadLane { /** Navigation (jamais derrière l'écrivain). */ Nav, /** Requêtes de l'écran. */ Query, /** Passes de fond. */ Analysis }
impl Store {
    pub fn frame_row_on(&self, lane: ReadLane, track: u16, idx: u32) -> Result<Option<Vec<u8>>, StoreError>;
    pub fn param_sets_on(&self, lane: ReadLane, track: u16, decode_idx: u32) -> Result<Vec<ParamSetRow>, StoreError>;
    /// Crochet de test (pré-vol F4) : requête `SELECT ma_test_sleep(ms)` sur la voie `lane` ; la fonction SQL
    /// est enregistrée sur chaque connexion de lecture. Utilisé par les tests de `ma-store` et de `ma-engine`.
    #[doc(hidden)] pub fn sleep_on(&self, lane: ReadLane, ms: u32) -> Result<(), StoreError>;
}
impl TsIndex { pub fn frame_at(&self, lane: ReadLane, program: u16, offset: u64, all_published: bool) -> Result<FrameLookup, StoreError>; }
impl Workspace {
    /// Comme `open`, sur les deux dossiers : le nettoyage porte sur le principal **et** sur le repli.
    pub fn open(dir: &Path) -> Result<(Workspace, CleanupReport), StoreError>;
}
/// Ouvre l'espace partagé une fois ; le rapport de nettoyage n'est rendu qu'à la 1re ouverture.
pub fn shared_workspace() -> Result<(Arc<Workspace>, Option<CleanupReport>), StoreError>;
```

- La 3e connexion (`analysis`) s'ouvre comme `query`. Les observateurs TR (`frame_at`) et le contrôle de syntaxe (lecture des entrées et des jeux) lisent par `ReadLane::Analysis`.
- **`discard`** : garde un `InterruptHandle` par connexion (`query`, `analysis`) ; appelle `interrupt()` sur chacune **avant** de prendre un verrou ; une requête interrompue rend `StoreError::Discarded`.
- **Repli** : `/var/tmp/media-analyzer-<uid>/work` est vérifié par `path_is_on_remote_fs` ; distant ⇒ `StoreError::UnsafeWorkDir` avec le nouveau message `store-workdir-fallback-remote` (`dir`).
- **Ancêtres** : chaque ancêtre du dossier de travail jusqu'à `/` doit appartenir à root ou à l'utilisateur, et n'être inscriptible ni par le groupe ni par les autres, sauf bit sticky ; sinon `UnsafeWorkDir` (`store-workdir-unsafe`, motif `ancestor`). L'espace garde le dossier ouvert ; `create_store` compare `(dev, ino)` du descripteur à ceux du chemin et refuse (`store-workdir-unsafe`, motif `replaced`) s'ils diffèrent. La fenêtre entre cette vérification et l'ouverture de la base par SQLite reste : elle est écrite dans la documentation du module.

- [ ] **Step 1 : Tests qui échouent** :
  - `discard_interrupts_a_long_query` (`tests/workspace.rs`, par `Store::sleep_on`) : une requête de 5 s sur `ReadLane::Query` ; `discard()` appelé 50 ms après rend en moins de **100 ms** et la requête rend `Err(Discarded)`.
  - `analysis_lane_does_not_wait_for_the_query_lane` (interne) : verrou de `query` tenu 2 s par un autre fil ⇒ `frame_row_on(ReadLane::Analysis, …)` rend en moins de 100 ms.
  - `tr_observer_and_syntax_check_read_on_the_analysis_lane` : compteur de lectures par voie (`Store::lane_reads(lane)`, `#[doc(hidden)]`) ; après une réanalyse de `ts_tr` et un contrôle de syntaxe, les lectures faites par leurs fils sont toutes sur `Analysis`.
  - `remote_fallback_is_refused` : `open_with_fs` avec un prédicat qui dit « distant » pour les deux dossiers ⇒ `UnsafeWorkDir`, message `store-workdir-fallback-remote`.
  - `cleanup_covers_main_and_fallback` : une base orpheline dans chacun des deux dossiers ⇒ `CleanupReport::removed` les contient toutes les deux, que l'espace s'ouvre sur l'un ou sur l'autre.
  - `ancestor_writable_by_others_is_refused` : dossier sous un parent en mode 0o777 sans sticky ⇒ `UnsafeWorkDir` (motif `ancestor`) ; le même parent en 0o1777 ⇒ accepté.
  - `replaced_directory_is_detected` : dossier renommé puis recréé après l'ouverture ⇒ `create_store` rend `UnsafeWorkDir` (motif `replaced`).
  - `shared_workspace_returns_the_report_once` : 1er appel `Some(report)`, 2e appel `None`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-store -p ma-tr101290 -p ma-open` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter.**
- [ ] **Step 4 : PASS** — Run: `cargo nextest run --workspace` ; Expected : PASS.
- [ ] **Step 5 : Commit** : `feat(ma-store): voie de lecture des analyses, discard qui interrompt la requête en cours, repli vérifié local, nettoyage des deux dossiers, ancêtres et remplacement du dossier de travail (reports de M2b et M3)`.

---

### Task 4 : Décodage — erreurs de lecture typées, taille par séquence, sens du préchargement, événements bornés, demandes « proches »

**Files:**
- Modify: `crates/ma-core/src/{media.rs,lib.rs}`, `crates/ma-decode/src/{navigator.rs,service.rs,decoder.rs,fake.rs,plan.rs,lib.rs}`, `crates/ma-ts/src/source.rs`, `crates/ma-open/src/es_file.rs`, `crates/ma-ffmpeg` (tests et exemple), tests de `ma-ts` qui appellent `for_video`, et toutes les autres implémentations d'`AuSource` : `crates/ma-testkit/src/corrupt.rs`, `crates/ma-core/tests/media.rs`, la source de test de `crates/ma-decode/src/navigator.rs`

**Interfaces:**
- Produces :

```rust
// ma-core
#[derive(Debug, Clone, PartialEq, Eq)]                       // `Display` et `Error` écrits à la main : ma-core reste sans dépendance
pub enum AuReadError { Truncated { expected_len: u64, actual_len: u64 }, Modified, /** Base de travail supprimée. */ Discarded,
                       Other { kind: std::io::ErrorKind, detail: String } }
pub trait AuSource { fn read_au(&self, decode_idx: u32, buf: &mut Vec<u8>) -> Result<(), AuReadError>; /* reste inchangé */ }
// ma-decode
pub enum FrameError { /* … */ Io(AuReadError) /* remplace Io(String) */ }
pub const MAX_PENDING_EVENTS: usize = 256;
pub enum DecodeEvent { /* … */ /** Événements `CorruptAu` jetés faute de lecteur. */ Dropped { count: u32 } }
impl Navigator {
    /// `full` : taille d'affichage de la séquence de l'image, si l'appelant la connaît ; elle borne `vp` à la place
    /// de la taille de la dernière image décodée.
    pub fn frame(&mut self, pres_idx: u32, vp: Viewport, full: Option<Size>, cancel: &dyn Fn() -> bool) -> Result<Arc<DecodedFrame>, FrameError>;
}
impl FrameService {
    pub fn request(&self, pres_idx: u32, vp: Viewport, full: Option<Size>) -> Receiver<FrameResult>;
    pub fn get(&self, pres_idx: u32, vp: Viewport, full: Option<Size>) -> Result<Arc<DecodedFrame>, FrameError>;
    /// Demande « proche » : servie quand aucune demande explicite n'attend ; préemptée par une demande explicite
    /// (`FrameError::Preempted`) ; ne déplace ni le centre du préchargement ni son sens.
    pub fn request_near(&self, pres_idx: u32, vp: Viewport, full: Option<Size>) -> Receiver<FrameResult>;
    /// Abandonne les demandes « proches » en attente (leurs récepteurs reçoivent `Preempted`).
    pub fn cancel_near(&self);
    /// Demande explicite en attente ou en cours.
    pub fn busy(&self) -> bool;
}
pub fn first_decodable(src: &dyn AuSource) -> Option<u32>;     // pres_idx ; `plan.rs`
pub fn last_decodable(src: &dyn AuSource) -> Option<u32>;
impl FakeSource { pub fn with_size_change(self, at_pres: u32, size: Size) -> FakeSource; }
```

- `TsAuSource::read` et `EsAuSource::read` rendent `StoreError::Discarded` en `AuReadError::Discarded`, `IoError::Truncated` et `Modified` en leurs variantes ; plus aucun `io::Error::other(StoreError)`.
- `Navigator::size` devient la taille de la **dernière image décodée** (mise à jour à chaque sortie) ; `frame_size()` la rend.
- **Sens du préchargement** : arrière seulement si la demande recule de `1..=max(1, cfg.behind)` images par rapport à la précédente ; tout autre écart (saut avant, saut arrière lointain) précharge vers l'avant.
- **Événements bornés** : au-delà de `MAX_PENDING_EVENTS` en attente, le `CorruptAu` le plus ancien est retiré et compté ; `take_events` rend en tête un `Dropped { count }` si le compte n'est pas nul. `FellBackToSoftware` n'est jamais retiré. Même règle dans `Published.events` du `FrameService`.
- `TsAuSource::for_video` devient `pub(crate)` : les tests de `ma-ts` passent par `TsFile::source`.

- [ ] **Step 1 : Tests qui échouent** :
  - (`ma-ts`) `read_after_discard_is_typed` : base supprimée ⇒ `read_au` rend `Err(AuReadError::Discarded)` ; `read_of_a_truncated_file_is_typed` : fichier raccourci après l'ouverture ⇒ `Truncated { .. }` ; fichier remplacé ⇒ `Modified`. Les mêmes trois cas pour `EsAuSource` (`ma-open`).
  - (`ma-ts`) `second_video_shares_cache_and_identity` (`mpts_3prog`) : deux sources par `TsFile::source` ⇒ `io_stats()` de l'une voit les lectures de l'autre ; fichier remplacé ⇒ les deux rendent `Modified`.
  - (`ma-decode`) `viewport_is_bounded_by_the_sequence_size` : `FakeSource::closed_gops(4, 10, 0).with_size_change(20, Size { w: 1280, h: 720 })` (1920×1080 avant) ; `frame(25, Viewport::fit(1280×720, 1280×720), Some(1280×720), …)` rend une image dont `full == 1280×720` et `viewport.region == Rect { 0, 0, 1280, 720 }` ; puis `frame(5, fit(1920×1080, …), Some(1920×1080), …)` ⇒ `full == 1920×1080` ; `frame_size()` suit.
  - `far_backward_jump_prefetches_forward` : demandes 500 puis 100 ⇒ `readiness()` finit avec `ahead_ready == 8` et `behind_ready == 0` avant tout préchargement arrière ; demandes 100 puis 99 ⇒ sens arrière (comportement de M1 gardé).
  - `pending_events_are_bounded` : 1 000 AU corrompues, personne ne lit ⇒ `take_events().len() == 257`, le premier est `Dropped { count: 744 }`.
  - `near_requests_yield_to_explicit_ones` (fabrique factice à `au_delay` = 5 ms, pour que les proches ne finissent pas avant la demande explicite) : 20 `request_near` puis un `request` ⇒ le `request` est servi avant la fin des proches ; les proches préemptés rendent `Preempted` ; `cancel_near` vide les autres ; le centre de `readiness()` est celui du `request`.
  - `first_and_last_decodable` : `FakeSource::starting_mid_gop(3, 10, 2, 4)` ⇒ `first_decodable` = la 1re image que `start_for` accepte ; `open_gops` ⇒ les images de tête sautables du 1er GOP ne sont pas la première.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-core -p ma-decode -p ma-ts -p ma-open` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter** ; adapter `ma-ffmpeg` (tests, `engine_bench`) aux signatures.
- [ ] **Step 4 : PASS** — Run: `cargo nextest run --workspace --all-features` ; Expected : PASS.
- [ ] **Step 5 : Commit** : `feat(ma-decode): erreurs de lecture typées (tronqué, modifié, base supprimée), taille bornée par la séquence, préchargement avant après un saut arrière lointain, événements bornés, demandes proches pour les vignettes (reports de M1, M2a, M2b)`.

---

### Task 5 : Syntaxe — jeu redéfini entre deux champs, jeux validés seulement, appels annulables, total d'octets tenu par l'index

**Files:**
- Modify: `crates/ma-es/src/syntax.rs`, `crates/ma-store/src/{params.rs,store.rs}`, `crates/ma-open/src/{syntax.rs,es_file.rs,lib.rs}`, `crates/ma-ts/src/index.rs`, `crates/ma-open/tests/syntax.rs`, `fuzz/fuzz_targets/es_syntax.rs`, `crates/ma-open/examples/syntax_bench.rs`

**Interfaces:**
- Produces :

```rust
// ma-store
pub struct ParamSetsFor { /** En vigueur à l'entrée N − 1 (vide pour N = 0), avec leurs dépendances. */ pub before: Vec<ParamSetRow>,
                          /** Portées par l'entrée N, par `serial`. */ pub own: Vec<ParamSetRow> }
impl Store { pub fn param_sets_for(&self, lane: ReadLane, track: u16, decode_idx: u32) -> Result<ParamSetsFor, StoreError>; }
// ma-es
pub fn au_syntax(codec: Codec, au: &[u8], before: &[StoredParam<'_>], own: &[StoredParam<'_>]) -> AuSyntax;
pub fn au_data(codec: Codec, au: &[u8], before: &[StoredParam<'_>], own: &[StoredParam<'_>]) -> AuData;
// ma-ts, ma-open (EsIndex)
impl VideoIndex { /** Octets d'ES des entrées publiées. */ pub fn es_bytes(&self) -> u64; }
// ma-open
pub enum SyntaxError { UnknownFrame, /** Lignes de l'entrée pas encore validées par l'écrivain. */ NotCommitted, Cancelled,
                       Read(AuReadError), Store(StoreError) }
impl SyntaxAccess {
    pub fn frame(&self, decode_idx: u32, cancel: &dyn Fn() -> bool) -> Result<FrameSyntax, SyntaxError>;
    pub fn data(&self, decode_idx: u32, cancel: &dyn Fn() -> bool) -> Result<FrameData, SyntaxError>;
    pub fn stats(&self) -> Result<SeqStats, SyntaxError>;          // temps constant
    /// Taille d'affichage de la séquence de l'entrée (jeux en vigueur), gardée par `serial` du SPS ou de la séquence.
    pub fn seq_size(&self, decode_idx: u32) -> Result<Option<(u32, u32)>, SyntaxError>;
}
```

- **Lecture d'une entrée** (D10) : contexte construit avec `before` ; les unités de l'AU sont lues dans l'ordre du flux, une unité de paramètres remplaçant son jeu à ce moment ; `AuSyntax::active` = jeux en vigueur **à la fin de l'entrée** (`own` par-dessus `before`) ; `interpretable` est jugé sur le contexte tel qu'il est à la 1re tranche. Une ligne de `own` absente des octets de l'AU (jeu porté par un PES que l'entrée ne contient pas) est appliquée avant la 1re unité, comme aujourd'hui.
- **`NotCommitted`** : `frame`, `data`, `seq_size` et le parcours de POC rendent `NotCommitted` si `decode_idx ≥ Store::committed_frames(track)` ; un parcours de POC n'est jamais construit ni gardé sur une entrée non validée.
- **Annulation** : `cancel()` est consulté entre deux entrées du parcours de POC (4 096 au plus) et entre deux appels du balayage des points de reprise ; `true` ⇒ `Cancelled`, le parcours gardé reste celui d'avant l'appel.
- **`stats`** : `frames` et `es_bytes` lus sous le même verrou de l'index ; fréquence d'images gardée comme aujourd'hui. `sized_entries()` disparaît.

- [ ] **Step 1 : Tests qui échouent** :
  - (`ma-es`) `set_redefined_between_the_two_fields` : entrée H.264 PAFF faite de `[PPS A (id 0, deblocking_filter_control_present_flag = 0) dans before] ; champ 1 ; PPS B (id 0, flag = 1) ; champ 2` ⇒ l'arbre de la tranche du champ 1 n'a pas de nœud `disable_deblocking_filter_idc`, celui du champ 2 en a un ; `active` contient le PPS B ; `interpretable == true`. Même test avec `au_data` : deux grilles.
  - `first_slice_missing_its_set_is_not_interpretable_even_if_a_later_unit_brings_it` : `before` vide, `[champ 1 ; SPS ; PPS ; champ 2]` ⇒ `interpretable == false`.
  - `redefined_sps_shows_the_set_in_force_at_each_image` (existant) : inchangé et vert.
  - (`ma-store`) `param_sets_for_splits_before_and_own` : lignes aux images 0, 10 (SPS redéfini), 10 (PPS) ⇒ pour N = 10 : `before` = jeux de l'image 0, `own` = les deux lignes de l'image 10 ; N = 0 : `before` vide.
  - (`ma-open`) `uncommitted_entry_is_not_answered` : base à `commit_delay = 2 s` ; l'entrée la plus récente publiée ⇒ `frame` rend `Err(NotCommitted)` ; après `flush`, `Ok`.
  - `poc_walk_is_cancellable` : flux de 6 000 images sans point de reprise après la 1re ; `data(5_000, &|| true)` ⇒ `Err(Cancelled)` en moins de 100 ms ; `data(5_000, &|| false)` rend `poc == None` (au-delà de `MAX_POC_WALK`).
  - `stats_is_constant_time` : sur une piste de 200 000 images, `stats()` ne lit aucune entrée (`au_reads()` inchangé, aucune lecture de ligne : `Store::lane_reads` inchangé) ; `mean_bps` égal à celui du calcul par somme gardé dans le test.
  - `seq_size_follows_a_resolution_change` : flux fait de deux séquences (1920×1080 puis 1280×720) ⇒ `(1920, 1080)` avant le changement, `(1280, 720)` après.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-es -p ma-store -p ma-open -p ma-ts` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter** ; adapter la cible de fuzzing `es_syntax` (deux jeux de lignes tirés de l'entrée) et `syntax_bench`.
- [ ] **Step 4 : PASS** — Run: `cargo nextest run --workspace && cargo xtask fuzz --target es_syntax --time 60` ; Expected : PASS, aucun plantage.
- [ ] **Step 5 : Commit** : `fix(syntaxe): jeu redéfini entre les deux champs d'une entrée lu dans l'ordre du flux, entrée non validée refusée, données et POC annulables, statistiques en temps constant (reports de M4)`.

---

### Task 6 : Ouverture et analyses pilotables — `OpenTask` sans attente, `Current` retiré, ordre de `close`, format forcé, informations d'image, analyse lancée identifiée

**Files:**
- Modify: `crates/ma-open/src/{task.rs,registry.rs,readers.rs,check.rs,es_file.rs,lib.rs}`, `crates/ma-open/tests/task.rs`, `crates/ma-ts/src/{index.rs,file.rs}`, `crates/ma-tr101290/src/{session.rs,config.rs}`, `crates/ma-tr101290/{tests/session.rs,examples/tr_bench.rs}`, `crates/ma-ffmpeg/examples/engine_bench.rs`

**Interfaces:**
- Produces :

```rust
// ma-open
impl OpenTask {
    /// Sans attendre : `None` tant que l'ouverture est en cours ; ensuite le fichier ou l'erreur, une seule fois.
    pub fn take_ready(&self) -> Option<Result<Arc<dyn MediaFile>, OpenError>>;
}
/// Format imposé par l'appelant (nommé ainsi pour ne pas se confondre avec `ma_engine::api::FormatChoice`).
pub enum ForcedFormat { Ts, RawEs(Codec) }
pub struct OpenOptions { pub analysis: AnalysisOptions, pub syntax: Launch,
                         /** Enveloppe du lecteur donné aux passes de fond (barrière de `ma-engine`). */
                         pub background_reader: Option<Arc<dyn Fn(Arc<dyn ReadAt>) -> Arc<dyn ReadAt> + Send + Sync>> }
// `Debug` d'`OpenOptions` écrit à la main (la fermeture n'est pas `Debug`) : `background_reader` montré `Some(..)`/`None`.
impl Registry { pub fn probe_as(&self, loc: Location, resolver: Arc<dyn Resolver>, choice: ForcedFormat) -> Result<(Input, usize, FormatKind), OpenError>; }
impl Opener { pub fn start_as(&self, loc: Location, choice: Option<ForcedFormat>) -> OpenTask; }
pub struct FrameInfo { pub entry: FrameEntry, /** Octet du fichier (TS : paquet du début du PES). */ pub offset: u64,
                       pub packet: Option<u64>, /** PTS du flux (`pts_raw`), jamais celui de l'index. */ pub pts: Option<i64>,
                       pub dts: Option<i64>, pub pts_estimated: bool, pub size: u32, pub damaged: bool, pub params: ParamSet, pub fields: u8, pub captions: bool }
pub trait MediaFile {
    fn frame_info(&self, video: u32, decode_idx: u32) -> Result<Option<FrameInfo>, StoreError>;
    /// Arrête l'indexation sans fermer : l'index publié reste lisible.
    fn cancel_index(&self);
    /// Structure d'un TS ; `None` pour un autre format.
    fn ts_structure(&self) -> Option<(TsStructure, u32 /* génération */)> { None }
    /* … existant */
}
// ma-ts
impl TsIndex { /** Attend la fin de la passe d'indexation (finie, annulée ou en échec) au plus `timeout`. */
               pub fn wait_pass_end(&self, timeout: Duration) -> bool; }
// ma-tr101290
pub enum AnalyzeError { Config(TrConfigError), Store(StoreError) }
impl TransportAnalysis { pub fn analyze(&self, kinds: &[RunKind], cfg: TrConfig) -> Result<Vec<(RunKind, RunId)>, AnalyzeError>; }
pub enum TrConfigError { ZeroDuration { field: &'static str }, MeanRateWindowTooLong { max: Duration } }
impl TrConfig {
    pub fn validate(&self) -> Result<(), TrConfigError>;
    /// Texte stable (`clé=valeur` par ligne, clés triées), enregistré avec l'analyse (`begin_run`).
    /// Pas de `from_text` : aucune lecture de ce texte n'a d'appelant (pré-vol F18).
    pub fn to_text(&self) -> String;
}
```

- `Current`, `OpenStatus::Abandoned` comme « rien d'ouvert » et `Taken` sont **supprimés** ; `OpenTask::take` aussi. `take_ready` qui rend le fichier vide aussi la base gardée par l'état partagé (comme `take` aujourd'hui), pour que le `Drop` de l'`OpenTask` ne la supprime pas. `OpenStatus` garde `Opening`, `Ready`, `Failed`, `Abandoned` (abandon réel).
- `TrConfig::enabled` devient privé (`is_enabled`, `with`). `analyze` refuse une configuration invalide (`validate`) par `AnalyzeError::Config` ; les erreurs du magasin passent par `AnalyzeError::Store` (`From<StoreError>`).
- **Ordre de `close`** (`TsMedia`, `EsMedia`) : `closed = true`, `syntax.cancel()`, `transport.cancel()`, **puis** `file.cancel()`, puis `discard()`.
- **Attente de l'index** : `WAIT_POLL` (`session.rs`) et `POLL` (`check.rs`) disparaissent ; les réanalyses attendent par `wait_pass_end` (condvar notifiée par l'indexeur à la fin de la passe) en tranches de 100 ms pour consulter l'annulation. `EsIndex` reçoit la même méthode.
- `probe_as` : `ForcedFormat::Ts` exige `detect_format` sur la tête (sinon `Unrecognized`) ; `RawEs(codec)` rend `FormatKind::RawEs(codec)` sans détection.

- [ ] **Step 1 : Tests qui échouent** :
  - `take_ready_never_waits` : sur un `Resolver` bloqué 2 s, `take_ready()` rend `None` en moins de 10 ms ; une fois `Ready`, `Some(Ok(f))`, puis `None` au second appel.
  - `opened_ts_exposes_transport_and_syntax` (régression de `Taken`) : `take_ready` sur `ts_ref` ⇒ `f.transport().is_some()`, `f.syntax(video).is_some()`, `f.syntax_analysis().is_some()`.
  - `close_never_leaves_a_syntax_check_failed` : 200 fois, `close()` pendant un contrôle en cours ⇒ l'analyse `Syntax` finit `Cancelled`, jamais `Failed`.
  - `cancel_index_keeps_the_published_index` : `cancel_index()` à mi-parcours ⇒ `progress().complete == false`, les images publiées restent lisibles (`source(v).read_au(0, …)` réussit), `store().is_discarded() == false`.
  - `forced_format_opens_a_ts_and_refuses_a_non_ts` : `probe_as(Ts)` sur `ts_ref` ⇒ `FormatKind::Ts` ; sur `es_h264` ⇒ `Err(Unrecognized)` ; `probe_as(RawEs(Codec::H264))` sur `es_h264_bin` ⇒ `RawEs(H264)`.
  - `frame_info_gives_stream_pts_and_packet` (`ts_ref`) : `frame_info(v, 0)` ⇒ `packet == Some(n)` et `offset` du paquet qui porte le début du PES de l'image 0, `pts == Some(pts_raw)` égal au PTS de `ffprobe` ; pour `es_h264` : `packet == None`, `pts == None`, `offset` = début de l'entrée.
  - (`ma-tr101290`) `analyze_returns_the_runs_it_started` : `analyze(&[Tr, Bitrate], cfg)` ⇒ deux couples dont les `RunId` sont ceux que `Store::current_run` rend aussitôt ; `reanalysis_waits_without_polling` : pendant l'attente de l'index (indexation ralentie de 1 s), le fil de réanalyse fait moins de 20 réveils (compteur de test), contre environ 500 avant.
  - `tr_config_text_is_stable` (proptest) : deux configurations égales donnent le même texte, deux différentes des textes différents, clés triées ; `analyze` avec une configuration invalide ⇒ `Err(AnalyzeError::Config(..))` et aucune analyse commencée ; `tr_config_validation` : `pat_interval = 0` ⇒ `ZeroDuration { field: "pat_interval" }` ; `mean_rate_window = 601 s` ⇒ `MeanRateWindowTooLong { max: 600 s }`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-open -p ma-ts -p ma-tr101290` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter** ; retirer les tests de `Current` (leurs cas de session sont repris en Tâche 11) ; adapter `engine_bench` et `tr_bench`.
- [ ] **Step 4 : PASS** — Run: `cargo nextest run --workspace --all-features` ; Expected : PASS.
- [ ] **Step 5 : Commit** : `feat(ma-open): ouverture qui ne fait jamais attendre (take_ready), Current retiré, fichier ouvert qui expose transport et syntaxe, close qui annule les analyses avant l'index, format forcé, informations d'image ; analyse TR lancée identifiée, attente de l'index sans sondage, TrConfig validé à texte stable (reports de M2b, M3, M4)`.

---

### Task 7 : Dette rattachée à M5 dans `ma-ts` et `ma-es` — SDT, créneau à synchro faux, défaut `IndexOnly`, catalogue, API sans appelant

**Files:**
- Modify: `crates/ma-ts/src/{structure.rs,index.rs,file.rs,clock.rs,messages.rs,lib.rs}`, `crates/ma-es/src/{lib.rs,events.rs,framer.rs}`, `crates/ma-open/src/{es_file.rs,messages.rs}`, `crates/ma-store/src/reporter.rs`, `crates/ma-ts/{examples/index_bench.rs,tests/*.rs}`, `crates/ma-open/tests/{index_guard.rs,fixtures/index_c988648.tsv}`, `fuzz/fuzz_targets/ts_index.rs`, `fuzz/fuzz_targets/ts_scan_events.rs` (appelle `reference_pid`, qui devient `#[cfg(test)]` : l'appel est retiré, sinon la cible ne compile plus et le clippy du fuzz de `cargo xtask ci` échoue), `crates/ma-tr101290/{tests/session.rs,examples/tr_bench.rs}` (`first_program`), `crates/ma-store/tests/runs.rs` (`is_detached`), `corpus/manifest.toml` (attendus de `tr_sync`)

**Interfaces:**
- Produces :
  - **SDT** : à réception d'une sous-table SDT « actual » complète (toutes les sections d'une version), `services` est **remplacé** par son contenu ; `generation` avance si l'ensemble change.
  - **Créneau `BadSync` isolé** (D13) : l'indexeur garde le créneau (188 octets) ; si l'événement suivant est un `Packet` à `offset + taille de paquet`, il lit d'abord le créneau gardé comme un paquet quand son PID est connu de l'indexeur et que son compteur de continuité est celui attendu ; sinon il le saute.
  - **Défaut** : `SyntaxLevel::default()`, `IndexOptions::default().syntax`, `TsFile::start` et `EsFile::start` valent `SyntaxLevel::IndexOnly`.
  - **Catalogue** : la définition de `syn-events-lost` passe dans `ma_es::MESSAGES` (nouveau), d'où `ma-ts` et `ma-open` la prennent.
  - **API retirées** : `TsIndex::first_program` (les tests et `tr_bench` lisent `structure().programs`), `TsIndex::generations` (remplacée par `marks_since(None)`), `RunReporter::is_detached`, `ArrivalClock::reference_pid` (devient `#[cfg(test)]`), `TsIndex::pcrs` (appelants : `Store::pcrs(pid, from, to)` par fenêtres d'offsets).

- [ ] **Step 1 : Tests qui échouent** :
  - `service_removed_from_the_sdt_disappears` : SDT v0 (services 1 et 2) puis SDT v1 (service 1) ⇒ le programme 2 a `service == None`, `generation` a avancé ; `sdt_in_two_sections_replaces_only_when_complete`.
  - `isolated_bad_sync_slot_is_read_when_its_header_is_consistent` : flux synthétique, un octet de synchro faux sur un paquet vidéo ⇒ même nombre d'images que le flux sain, aucune `damaged` ; avec en plus un compteur de continuité faux ⇒ créneau sauté (comportement d'avant).
  - `tr_sync_loses_no_picture` : l'index de `tr_sync` a le nombre d'images du manifeste (`frames`) ; les attendus 1.2 du manifeste restent trouvés (`corpus_messages` de `ma-tr101290` vert).
  - `index_guard` : `tr_sync` ajouté aux exceptions nommées, avec la raison ; aucun autre fichier ne change.
  - `low_level_defaults_index_only` : `SyntaxLevel::default() == IndexOnly` ; `TsFile::start` sur `syn_ts_sps_reserved` ne produit aucun message de famille `Syntax`.
  - `events_lost_is_declared_once` : `syn-events-lost` est dans `ma_es::MESSAGES` et dans aucun autre catalogue ; `catalog_is_complete` de `ma-es`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-ts -p ma-es -p ma-open` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter** ; les tests qui supposaient `Full` le demandent explicitement, sans affaiblissement.
- [ ] **Step 4 : PASS** — Run: `cargo nextest run --workspace --all-features && cargo xtask ci` (clippy du fuzz compris) ; Expected : PASS.
- [ ] **Step 5 : Commit** : `fix(ma-ts): service retiré de la SDT, créneau isolé à octet de synchro faux lu quand son en-tête est cohérent, défaut IndexOnly des constructeurs, syn-events-lost déclaré dans ma-es, API sans appelant retirées (reports de M2a, M3, M4)`.

---

### Task 8 : `ma-engine` — réglages (SET.PERSIST.01, SET.VIDEO.01)

**Files:**
- Create: `crates/ma-engine/src/{settings.rs,api/settings.rs}` (tests unitaires dans `src/settings.rs`, `#[cfg(test)] mod tests` : `SettingsStore` et `to_config` sont `pub(crate)`, hors de portée d'un test d'intégration)
- Modify: `crates/ma-engine/src/{api/{mod.rs,ts.rs},messages.rs}`, `locales/{fr,en}/engine.ftl`, `contract/engine-api.ts`

**Interfaces:**
- Produces :

```rust
pub const SETTINGS_VERSION: u32 = 1;
pub const SETTINGS_FILE: &str = "settings.toml";
pub struct Settings { pub version: u32, pub ui: UiSettings, pub video: VideoSettings, pub analysis: AnalysisSettings,
                      pub report: ReportSettings, pub tr101290: TrSettings, pub formats: FormatSettings }
pub struct UiSettings { pub language: Language /* System | Fr | En ; défaut System */, pub theme: Theme /* Dark | Light ; défaut Dark */,
                        pub hex_uppercase: bool /* défaut true */ }
pub struct VideoSettings { pub hw_decode: HwDecode /* Auto | Off ; défaut Auto */, pub jump_gops: u8 /* 1..=4 ; défaut 1 */ }
pub struct AnalysisSettings { pub launch: LaunchPolicy /* Auto | OnDemand | Always ; défaut Auto */ }
pub struct ReportSettings { pub mute_after: u32 /* 0 : pas de sourdine ; défaut 1_000 */ }
pub struct TrSettings { pub enabled: Vec<String> /* codes « 1.1 »…, défaut : les 13 */, pub pat_interval_ms: u32, pub pmt_interval_ms: u32,
    pub pid_missing_ms: u32, pub pid_missing_all_streams: bool, pub pcr_interval_ms: u32, pub pcr_discontinuity_ms: u32,
    pub pcr_accuracy_ns: u32, pub pts_interval_ms: u32, pub ignore_tei: bool, pub mean_rate_window_s: u32 /* 1..=600 */ }
// Bornes basses : chaque `*_ms` et `pcr_accuracy_ns` au moins 1 (`TrConfig::validate` refuse une durée nulle) ;
// une valeur 0 est ramenée à 1 avec `settings-clamped`.
pub struct FormatSettings { /** Extension en minuscules, sans point → format. */ pub extensions: BTreeMap<String, FormatChoice> }
/// Toute unitaire : écrite `"ts"`, `"h264"`… dans le TOML et le JSON (règle serde de la Tâche 1).
pub enum FormatChoice { Ts, H264, Hevc, Mpeg2 }
pub fn config_dir_from(xdg_config: Option<OsString>, home: Option<OsString>) -> Option<PathBuf>;   // `<xdg>/media-analyzer`, sinon `<home>/.config/media-analyzer`
pub(crate) struct SettingsStore { /* dossier, valeur courante */ }
impl SettingsStore {
    /// Ne rend jamais d'erreur : un fichier absent, invalide ou étranger donne les valeurs par défaut et des messages.
    pub fn load(dir: &Path) -> (SettingsStore, Vec<LifecycleMessage>);
    pub fn get(&self) -> Settings;
    /// Valide, ramène aux bornes, écrit de façon atomique ; rend la valeur gardée et les messages.
    /// Échec d'écriture : la nouvelle valeur reste en mémoire, l'erreur porte ses messages (`settings-write-failed`…).
    pub fn set(&self, s: Settings) -> Result<(Settings, Vec<LifecycleMessage>), (ApiError, Vec<LifecycleMessage>)>;
}
impl TrSettings { pub(crate) fn to_config(&self) -> TrConfig; }
```

- Valeurs par défaut de `TrSettings` : celles de `TrConfig::default()`, relues dans le test.
- Messages : `settings-invalid` (`file`, `kept_as`), `settings-newer-version` (`version`, `kept_as`), `settings-clamped` (`key`, `value`), `settings-write-failed` (`file`). Un échec d'écriture rend `ApiError::Io` ; la valeur en mémoire est gardée.

- [ ] **Step 1 : Tests qui échouent** :
  - `#[covers("SET.PERSIST.01")] modified_setting_survives_a_restart` : `set` avec `video.jump_gops = 3` et `formats.extensions = { "xyz": Ts }` ; un nouveau `load` du même dossier rend ces valeurs ; le fichier contient `version = 1` et la ligne `xyz = "ts"` (énumération unitaire en chaîne).
  - `#[covers("SET.PERSIST.01")] corrupt_file_warns_and_starts_with_defaults` : fichier `ceci n'est pas du toml [` ⇒ `get() == Settings::default()`, un message `settings-invalid` de gravité `Warning`, `settings.invalid.toml` contient les octets d'origine, `settings.toml` n'existe plus tant que rien n'est modifié.
  - `foreign_settings_never_prevent_startup` (Review Focus 4), un cas par ligne : fichier vide ⇒ défauts, aucun message ; `version = 7` ⇒ défauts, `settings-newer-version`, fichier gardé sous `settings.v7.toml` ; `mean_rate_window_s = 3600` ⇒ 600 et `settings-clamped` (`key = "tr101290.mean_rate_window_s"`) ; `jump_gops = 0` ⇒ 1 et `settings-clamped` ; clé inconnue `[ui] zoom = 2` ⇒ ignorée, aucun message ; `language = 12` (type faux) ⇒ `settings-invalid` ; dossier de réglages illisible (mode 0o000) ⇒ défauts et `settings-invalid`.
  - `write_is_atomic` : après `set`, aucun fichier temporaire ne reste ; écriture dans un dossier en lecture seule ⇒ `Err((ApiError::Io { .. }, messages))` où `messages` contient `settings-write-failed`, et `get()` rend la nouvelle valeur.
  - `config_dir_respects_xdg` : `config_dir_from(Some("/x"), Some("/h")) == Some("/x/media-analyzer")` ; `(None, Some("/h"))` ⇒ `/h/.config/media-analyzer` ; `(Some(""), Some("/h"))` ⇒ comme `None` ; `(None, None)` ⇒ `None`.
  - `tr_settings_map_to_a_valid_config` : `TrSettings::default().to_config() == TrConfig::default()` et `validate()` réussit pour toute valeur ramenée aux bornes, 0 compris (proptest).
  - (Ces tests sont unitaires, dans `src/settings.rs` ; leurs noms gardent le filtre `settings`.)
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-engine settings` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter** ; régénérer le contrat.
- [ ] **Step 4 : PASS** — Run: `cargo nextest run -p ma-engine` ; Expected : PASS.
- [ ] **Step 5 : Commit** : `feat(ma-engine): réglages TOML versionnés (XDG_CONFIG_HOME, écriture atomique, fichier invalide ou plus récent mis de côté, valeurs ramenées aux bornes)`.

---

### Task 9 : `ma-engine` — canal d'événements borné, à fusion

**Files:**
- Create: `crates/ma-engine/src/events.rs` (tests unitaires dans le même fichier : `EventHub` est `pub(crate)`)
- Modify: `.config/nextest.toml` (`merged_keys_respect_the_rate_limit` et `unread_channel_stays_bounded_and_resyncs` dans `serial-timing`)

**Interfaces:**
- Consumes : `Event` (Tâche 1).
- Produces :

```rust
pub const EVENT_QUEUE_CAP: usize = 1_024;
pub const MIN_EVENT_INTERVAL: Duration = Duration::from_millis(100);
pub(crate) struct EventHub { /* verrou : derniers états par clé, file, drapeau de resynchronisation ; condvar */ }
impl EventHub {
    pub fn new() -> (EventHub, EventReceiver);
    /// Fusionnable (clé donnée par l'événement) ou mis en file ; ne bloque jamais.
    pub fn emit(&self, e: Event);
}
/// Récepteur unique ; le lâcher n'arrête pas le moteur.
pub struct EventReceiver { /* … */ }
impl EventReceiver {
    pub fn try_recv(&self) -> Option<Event>;
    pub fn recv_timeout(&self, timeout: Duration) -> Option<Event>;
    /// Événements gardés (file et derniers états) : pour les tests et les mesures.
    pub fn pending(&self) -> usize;
}
impl EventHub { /** Même compte vu de l'émetteur (récepteur lâché compris). */ pub fn pending(&self) -> usize; }
```

- **Clé de fusion** : `IndexProgress` ⇒ par session ; `Job` dont l'état est `Pending` ou `Running` ⇒ par `JobId` ; toute autre variante, dont **`Session`** (un changement d'état peut porter l'erreur d'une ouverture, spec §3.4), et un `Job` dans un état final, vont en file. Un `Job` final retire la progression en attente de la même tâche. Les variantes fusionnables ajoutées plus tard (`StructureChanged` en Tâche 12, `DecodeMode` en Tâche 14, `ReportCounts` en Tâche 16) ajoutent leur clé dans la fonction de clé de ce fichier.
- **Ordre de sortie** : la file d'abord (ordre d'émission), puis les derniers états par ordre de dernière mise à jour. `Resync` sort avant tout le reste.
- **Débit** : une clé fusionnable n'est rendue qu'une fois par `MIN_EVENT_INTERVAL` ; la dernière valeur attend, elle n'est pas jetée.

- [ ] **Step 1 : Tests qui échouent** :
  - `progress_of_one_job_is_merged` : 10 000 `Job { Running, progress }` de la même tâche sans lecture ⇒ `pending() == 1`, et l'événement lu porte la dernière progression.
  - `final_states_are_never_merged_nor_lost` : 500 tâches finies (`Done`) sans lecture ⇒ 500 événements lus, dans l'ordre.
  - `unread_channel_stays_bounded_and_resyncs` (Review Focus 2) : 100 000 événements non fusionnables sans lecture ⇒ `pending() <= EVENT_QUEUE_CAP + 1` à tout moment (relevé toutes les 1 000 émissions) ; la 1re lecture rend `Event::Resync` ; `emit` n'a jamais bloqué (durée totale < 1 s).
  - `merged_keys_respect_the_rate_limit` (`serial-timing`) : une progression émise toutes les 1 ms pendant environ 1 s, lue en continu ; `T` = durée réellement mesurée de l'émission ⇒ nombre d'événements reçus entre `floor(T / 100 ms) − 1` et `ceil(T / 100 ms) + 2`, le dernier portant la dernière valeur.
  - `final_job_event_supersedes_its_pending_progress` : `Running(0.4)` puis `Done` sans lecture ⇒ un seul événement, `Done`.
  - `session_events_are_never_merged` : `Session { Opening }`, `Session { Failed, error }`, `Session { Opening }` sans lecture ⇒ trois événements lus dans cet ordre, l'erreur intacte.
  - `dropping_the_receiver_keeps_emit_cheap` : récepteur lâché, 100 000 `emit` ⇒ mémoire du canal inchangée (`EventHub::pending()` ≤ `EVENT_QUEUE_CAP + 1`).
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-engine events` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter.**
- [ ] **Step 4 : PASS** — même commande.
- [ ] **Step 5 : Commit** : `feat(ma-engine): canal d'événements unique et borné, progressions fusionnées par clé, fins de tâche jamais perdues, resynchronisation quand personne ne lit`.

---

### Task 10 : `ma-engine` — ordonnanceur : tâches, priorités, annulation, passe de fichier unique, barrière de navigation

**Files:**
- Create: `crates/ma-engine/src/{sched.rs,gate.rs,query.rs}` (tests unitaires dans `src/sched.rs` et `src/gate.rs` : `Scheduler`, `NavGate`, `JobSpec`, `CancelToken` sont `pub(crate)` ; le module de test de `gate.rs` s'appelle `sched_gate` pour rester sous le filtre `sched`)
- Modify: `.config/nextest.toml`

**Interfaces:**
- Consumes : `EventHub` (Tâche 9), `JobInfo`, `Reply` (Tâche 1).
- Produces :

```rust
/// Attente sur le fil appelant avant de différer : 80 ms, pour que l'appelant reprenne la main en moins de 100 ms.
pub const QUERY_BUDGET: Duration = Duration::from_millis(80);
pub const NAV_HOLD: Duration = Duration::from_millis(150);
pub const MAX_YIELD: Duration = Duration::from_millis(100);
pub const MAX_FILE_PASSES: usize = 1;
pub const MAX_FINISHED_JOBS: usize = 1_024;
pub(crate) struct CancelToken(/* Arc<AtomicBool> */);
impl CancelToken { pub fn is_cancelled(&self) -> bool; pub fn cancel(&self); }
pub(crate) struct JobCtx { pub id: JobId, pub cancel: CancelToken /* + accès à la progression */ }
impl JobCtx { pub fn progress(&self, fraction: f32, step: Option<JobStep>); pub fn set_runs(&self, runs: Vec<RunRef>); }
pub(crate) struct JobSpec { pub session: SessionId, pub kind: JobKind, pub priority: Priority, /** Compte dans `MAX_FILE_PASSES`. */ pub file_pass: bool,
                            /** Annule toute tâche non finie de même clé avant d'admettre celle-ci. */ pub replaces: Option<String> }
pub(crate) struct Scheduler { /* … */ }
impl Scheduler {
    pub fn new(events: Arc<EventHub>, gate: Arc<NavGate>) -> Scheduler;
    /// `run` rend `Ok(résultat)` (gardé pour `take_result`), `Err(ApiError::Cancelled)` ou une autre erreur.
    pub fn submit<T: Send + 'static>(&self, spec: JobSpec, run: impl FnOnce(&JobCtx) -> Result<T, ApiError> + Send + 'static) -> JobId;
    /// Exécute sur un fil interactif ; attend au plus `QUERY_BUDGET`, puis rend `Deferred { session, job }` (la tâche
    /// continue). `Ready` et `Deferred` portent `session`.
    pub fn query<T: Send + 'static>(&self, session: SessionId, slot: &'static str, run: impl FnOnce(&JobCtx) -> Result<T, ApiError> + Send + 'static) -> Result<Reply<T>, ApiError>;
    /// `NotReady { reason: JobRunning }` tant que la tâche n'est pas finie, `UnknownJob`, ou l'erreur de la tâche.
    pub fn take_result<T: 'static>(&self, job: JobId) -> Result<T, ApiError>;
    pub fn cancel(&self, job: JobId) -> Result<(), ApiError>;
    pub fn cancel_session(&self, session: SessionId);
    pub fn jobs(&self, session: SessionId) -> Vec<JobInfo>;
}
pub(crate) struct NavGate { /* mode logiciel ?, dernière activité, demande en cours */ }
impl NavGate {
    pub fn set_software(&self, on: bool);
    pub fn nav_begin(&self); pub fn nav_end(&self);
    /// Appelé avant chaque lecture d'une passe de fond : en logiciel et navigation active, attend au plus `MAX_YIELD`.
    pub fn yield_point(&self);
    /// Enveloppe un lecteur : `yield_point` avant chaque `read_at`.
    pub fn wrap(self: &Arc<Self>, r: Arc<dyn ReadAt>) -> Arc<dyn ReadAt>;
}
```

- Fils : `ma-int-0`, `ma-int-1` (file `Interactive`), `ma-near` (file `Near`), `ma-bg-0`, `ma-bg-1` (file `Background`). Chaque file est premier arrivé, premier servi.
- **Admission d'une passe de fichier** : une tâche `file_pass` reste `Pending` (`JobStep::WaitingForSlot`) tant qu'une autre passe de la session n'est pas finie **et ses fils arrêtés**. C'est ce qui empêche l'accumulation de fils de réanalyse remplacés.
- `query` : `slot` identifie la méthode ; une requête différée encore en cours du même `(session, slot)` est annulée quand une nouvelle arrive. Les tâches `Query` finies sont retirées quand leur résultat est pris, ou à la requête suivante du même `slot`.
- Une tâche qui panique finit `Failed` (`ApiError::Internal`, message `api-internal`), sans emporter son fil.
- Les tâches finies sont gardées jusqu'à la fermeture de la session, `MAX_FINISHED_JOBS` au plus (les plus anciennes dont l'événement final a été lu sont retirées d'abord).

- [ ] **Step 1 : Tests qui échouent** :
  - `interactive_work_never_waits_behind_background_work` : 4 tâches de fond de 1 s soumises ; une `query` de 1 ms rend `Ready` en moins de 50 ms.
  - `slow_query_is_deferred_after_the_budget` : `query` d'un travail de 400 ms ⇒ `Deferred { session, job }` (la session de l'appel) rendu entre 80 et 250 ms ; `take_result(job)` rend `NotReady { reason: JobRunning }` puis, après l'événement `Job { Done }`, la valeur ; un second `take_result` rend `UnknownJob`.
  - `newer_query_of_the_same_slot_cancels_the_older` : deux `query` différées du même `slot` ⇒ la 1re finit `Cancelled` ; d'un autre `slot` ⇒ les deux finissent.
  - `#[covers("PERF.JOB.01")] cancelled_job_stops_under_500ms` : tâche qui consulte `cancel` toutes les 10 ms ⇒ `cancel(job)` rend en moins de 100 ms et l'événement `Job { Cancelled }` arrive en moins de **500 ms** ; `cancel` d'une tâche `Pending` la finit `Cancelled` sans l'exécuter.
  - `only_one_file_pass_runs_at_a_time` : 3 tâches `file_pass` ⇒ jamais 2 en `Running` ; les autres sont `Pending` avec `WaitingForSlot` ; une tâche non `file_pass` tourne en parallèle.
  - `replacing_job_cancels_and_waits_for_the_old_one` : 10 soumissions de même clé `replaces` en 100 ms ⇒ une seule exécution va au bout, les 9 autres finissent `Cancelled`, et le compteur de travaux simultanés du test n'a jamais dépassé 1.
  - `gate_holds_background_reads_only_in_software_during_navigation` : `set_software(true)`, `nav_begin()` ⇒ `yield_point()` dure entre 90 et 250 ms ; après `nav_end()` et `NAV_HOLD`, moins de 5 ms ; `set_software(false)` avec navigation active ⇒ moins de 5 ms.
  - `panicking_job_fails_and_the_pool_survives` ; `cancel_session_cancels_every_job_of_that_session_only`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-engine sched` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter** ; inscrire dans `serial-timing` tous les tests de minutage de cette tâche (`interactive_work_never_waits_behind_background_work`, `slow_query_is_deferred_after_the_budget`, `cancelled_job_stops_under_500ms`, `gate_holds_background_reads_only_in_software_during_navigation`, `replacing_job_cancels_and_waits_for_the_old_one`).
- [ ] **Step 4 : PASS** — même commande.
- [ ] **Step 5 : Commit** : `feat(ma-engine): ordonnanceur à fils dédiés (interactif, proche, fond), tâches annulables avec progression, requête différée au-delà de 80 ms, une passe de fichier à la fois, barrière de navigation en décodage logiciel`.

---

### Task 11 : `ma-engine` — `Engine`, session et cycle de vie

**Files:**
- Create: `crates/ma-engine/src/{engine.rs,session.rs,lifecycle.rs,convert.rs,hooks.rs}`, `crates/ma-engine/tests/{common/mod.rs,session.rs}`
- Modify: `crates/ma-engine/src/{lib.rs,api/session.rs,api/job.rs (JobResult),api/ts.rs,messages.rs}`, `locales/{fr,en}/engine.ftl`, `contract/engine-api.ts`

**Interfaces:**
- Consumes : Tâches 3, 6, 8, 9, 10.
- Produces :

```rust
pub struct EngineOptions { /** `None` : `config_dir_from` de l'environnement. */ pub config_dir: Option<PathBuf>,
                           /** `None` : espace partagé (`shared_workspace`). */ pub workspace: Option<Arc<Workspace>>,
                           pub decoders: Arc<dyn DecoderFactory>, pub resolver: Arc<dyn Resolver>,
                           /** Crochets de test (pré-vol F4) ; `TestHooks::default()` en production. */
                           #[doc(hidden)] pub test: TestHooks }
#[doc(hidden)]
#[derive(Default)]
pub struct TestHooks {
    /** Registre à la place de `Registry::mvp_opts` (lecteur factice sur `FakeSource`) ; ses `OpenOptions` reçoivent
        quand même `Launch::OnDemand` et `background_reader` du moteur. */ pub registry: Option<Arc<Registry>>,
    /** Retouche des `StoreOptions` de chaque session (`commit_delay`…), appliquée après les réglages. */
    pub store_options: Option<Arc<dyn Fn(&mut StoreOptions) + Send + Sync>>,
    /** Rapport de nettoyage d'un espace injecté par `workspace` (sinon perdu). */ pub cleanup: Option<CleanupReport>,
    // La Tâche 16 ajoute `decode_mode`.
}
pub enum StartError { Workspace(ApiError), ConfigDirMissing }
pub struct Engine { /* … */ }                                  // Send + Sync
impl Engine {
    pub fn start(opts: EngineOptions) -> Result<(Engine, EventReceiver), StartError>;
    /// Ferme le fichier courant, puis lance l'ouverture ; rend l'identifiant de la nouvelle session sans attendre.
    pub fn open(&self, path: &Path, format: Option<FormatChoice>) -> SessionId;   // `api::FormatChoice` → `ma_open::ForcedFormat` dans `convert.rs`
    pub fn close(&self, session: SessionId) -> Result<(), ApiError>;
    pub fn session(&self) -> SessionInfo;
    pub fn lifecycle(&self) -> Vec<LifecycleMessage>;           // 256 derniers
    pub fn jobs(&self, session: SessionId) -> Result<Answer<Vec<JobInfo>>, ApiError>;
    pub fn cancel_job(&self, session: SessionId, job: JobId) -> Result<(), ApiError>;
    /// Résultat d'une requête différée (`Reply::Deferred`) ; `NotReady { reason: JobRunning }` tant qu'elle tourne.
    pub fn job_result(&self, session: SessionId, job: JobId) -> Result<Answer<JobResult>, ApiError>;
    pub fn settings(&self) -> Settings;
    /// Échec d'écriture : `Err(Io)`, la valeur reste appliquée en mémoire et les messages de `SettingsStore::set`
    /// (`settings-write-failed`) passent par `lifecycle()` et `Event::Lifecycle`.
    pub fn set_settings(&self, s: Settings) -> Result<Settings, ApiError>;
    /// Crochet de test : média de la session (lancer une analyse, écrire des messages, ralentir une requête).
    #[doc(hidden)] pub fn test_media(&self, session: SessionId) -> Option<Arc<dyn MediaFile>>;
    /// Crochet de test : requête du chemin normal (`Scheduler::query`, créneau `"test"`) qui dort `ms` sur la voie `Query`.
    #[doc(hidden)] pub fn test_query(&self, session: SessionId, ms: u32) -> Result<Reply<u32>, ApiError>;
}
// api::job (créé ici ; chaque tâche qui pose une requête différable y ajoute sa variante : Tâches 12, 13, 15, 16, 17)
/// `Unit` : tâche finie sans valeur (indexation, analyse, export, reconstruction de la recherche). Étiquetée
/// (`tag = "type"`) dès maintenant : les variantes suivantes portent `value`.
pub enum JobResult { Unit }
// api::session
pub struct SessionInfo { pub session: Option<SessionId>, pub state: SessionState, pub file: Option<FileInfo>, pub error: Option<ApiError>,
                         /** `NeedsFormat` : format reconnu dans le contenu, s'il y en a un. */ pub suggested: Option<FormatChoice> }
pub struct FileInfo { pub path: String, pub name: String, pub size: u64, pub root: RootInfo, pub index: IndexInfo, pub videos: Vec<VideoInfo>,
                      /** Piste montrée. */ pub video: Option<u32> }
pub enum RootInfo { TransportStream { packet_size: u16 }, RawEs { codec: CodecName }, Other { name: String } }
pub struct IndexInfo { pub bytes_done: u64, pub bytes_total: u64, pub complete: bool, pub cancelled: bool }
pub struct VideoInfo { pub id: u32, pub codec: CodecName, pub program: Option<u16>, pub frames: u32 }
pub enum CodecName { H264, Hevc, Mpeg2 }
```

- **Ouverture.** Extension connue (`ts`, `m2ts`, `mts`, `tts`, `trp`, `h264`, `264`, `avc`, `h265`, `265`, `hevc`, `m2v`, `mpv`, `es`, `bin`) ou associée dans `formats.extensions`, ou `format` donné ⇒ `Opener::start_as`. Sinon l'état passe à `NeedsFormat`, avec `suggested` (détection sur la tête, faite sur le fil d'ouverture), et rien n'est ouvert. `open(path, Some(choice))` sur une extension inconnue mémorise l'association **une fois le fichier `Ready`**.
- **Base de la session** : `StoreOptions { mute_after: None si report.mute_after == 0, sinon Some(valeur), renderer: None jusqu'à la Tâche 17 }`, puis retouchées par `TestHooks::store_options` s'il est donné ; registre `Registry::mvp_opts` en `Launch::OnDemand` pour TR, débits et syntaxe (ou `TestHooks::registry`).
- **Suivi.** Un fil `ma-session` attend la tâche d'ouverture (`OpenTask::wait` en tranches de 100 ms), passe la session à `Ready` ou `Failed`, crée la tâche `Index` (progression = `bytes_done / bytes_total`, annulation = `MediaFile::cancel_index`) et émet `IndexProgress`. Aucune méthode de `Engine` n'attend ce fil.
- **Messages du cycle de vie** (tous émis en `Event::Lifecycle` et gardés par `lifecycle()`) : les messages de démarrage pris d'**une seule source** — `CleanupReport::messages` quand un rapport existe (`shared_workspace` à la 1re ouverture, ou `TestHooks::cleanup`), sinon `Workspace::startup_messages` (les deux sont le même vecteur, `workspace.rs` : `open_in`) ; `lifecycle-cleanup-failed` (`count`) si `CleanupReport::failed` n'est pas vide ; `lifecycle-cleanup-removed` (`count`, gravité `Info`) ; `lifecycle-remove-failed` (`count`) si `Store::remove_failures() > 0` après une fermeture ; les messages des réglages (Tâche 8). Le repli sur `/var/tmp` est le message `store-workdir-remote` existant.
- **Fermeture** : état `Closed` émis, `Scheduler::cancel_session`, `MediaFile::close`, objets confiés à `ma-reaper`.
- `tests/common/mod.rs` :
  - **lecteur factice** `FakeReader` (`FormatReader`) : reconnaît un petit fichier d'en-tête `MAFAKE1` suivi de la description d'une `FakeSource` (constructeur et paramètres, `au_delay`, nombre d'images publiées par pas d'indexation) et rend un `FakeMedia` (`MediaFile` : `source`, `frame_info`, `progress`, `cancel_index`, `store` réel de la session) ; `FakeFactory` est construite sur la **même** `FakeSource` (elle ne décode que ses AU, `decode_idx` en petit-boutiste) ;
  - `engine_with_fake(src: &FakeSource, hw: bool)` : registre `TestHooks::registry` = `FakeReader` puis les lecteurs du MVP, fabrique `FakeFactory`, dossiers temporaires ; `fake_file(dir, &src)` écrit le fichier d'en-tête ;
  - `engine_with_ffmpeg()` (logiciel), `engine_with_hooks(TestHooks)` ; `wait_state(rx, state, timeout)`, `wait_job(rx, job, timeout)`, `wait_index(engine, rx)`.

- [ ] **Step 1 : Tests qui échouent** :
  - `starts_idle` : `session()` ⇒ `state == Idle`, `session == None`.
  - `open_goes_opening_then_ready_and_reports_the_file` (`ts_ref`) : `open` rend en moins de 100 ms ; événements `Session { Opening }` puis `Session { Ready }` ; `FileInfo` : `name == "ts_ref.ts"`, `root == TransportStream { packet_size: 188 }`, une vidéo `Hevc` ; après l'indexation, `frames == 100` et `index.complete`.
  - `session_ids_are_never_reused` : trois `open` ⇒ identifiants 1, 2, 3 ; `close(SessionId(1))` après le 2e `open` ⇒ `Err(SessionClosed { session: 1 })`.
  - `request_racing_a_switch_never_answers_for_another_file` (Review Focus 1) : sur A (`mpts_3prog`), une requête ralentie de 300 ms (`Engine::test_query(A, 300)`, requête cachée qui passe par `Scheduler::query` et fait `sleep_on(ReadLane::Query, 300)` sur la base de la session) est lancée ; `open(B = ts_ref)` pendant qu'elle tourne ⇒ la requête rend `Err(SessionClosed { session: A })` ; 200 répétitions ; toute réponse `Ok` porte `session == A` et un contenu de A. Le test tient une **liste de requêtes tournantes** (ici `test_query`, `jobs`, `job_result`) que chaque tâche 12 à 17 complète par ses méthodes.
  - `answers_name_their_session` : après `open`, `jobs(s)` rend `Answer { session: s, .. }` ; après un second `open` (session `t`), `jobs(t).session == t` et `jobs(s)` ⇒ `Err(SessionClosed { session: s })`.
  - `open_and_close_never_block` : `Resolver` bloqué 5 s ⇒ `open` < 100 ms, `close` < 100 ms, puis `open` d'un autre fichier réussit ; `close` pendant une requête de 5 s sur la base (`test_media(s).store().sleep_on(ReadLane::Query, 5_000)` sur un autre fil) < 100 ms, et la requête rend `Discarded`.
  - `failed_open_carries_a_typed_error` : fichier absent ⇒ `Failed`, `error == Some(Io { kind: NotFound })` ; fichier de zéros ⇒ `Unsupported` ; les deux avec un `message().id` du catalogue.
  - `#[covers("STRUCT.OPEN.05")] unknown_extension_asks_then_remembers` : copie de `ts_ref` nommée `a.xyz` ⇒ `NeedsFormat`, `suggested == Some(Ts)` ; `open(a.xyz, Some(Ts))` ⇒ `Ready` ; copie `b.xyz` ⇒ `Ready` directement ; les réglages relus du disque contiennent `xyz = "ts"`.
  - `forced_wrong_format_fails_and_is_not_remembered` : `es_h264` nommé `c.qqq` ouvert avec `Some(Ts)` ⇒ `Failed` (`Unsupported`), aucune association `qqq`.
  - `lifecycle_messages_reach_the_caller` : espace ouvert par `Workspace::open_with_fs` avec un prédicat « distant », donné par `EngineOptions.workspace` avec son rapport dans `TestHooks::cleanup` ⇒ `lifecycle()` contient `store-workdir-remote` **une seule fois** ; une base orpheline déposée avant l'ouverture de l'espace ⇒ `lifecycle-cleanup-removed` avec `count = 1` ; réglages corrompus ⇒ `settings-invalid` ; chacun aussi reçu en `Event::Lifecycle` ; échec d'écriture des réglages (dossier en lecture seule) ⇒ `set_settings` rend `Err(Io)` et `lifecycle()` contient `settings-write-failed`.
  - `cancelling_the_index_job_keeps_the_session_usable` (`mpts_long` si présent, sinon source factice indexée lentement par le `FakeReader`) : `cancel_job(index)` ⇒ `Job { Cancelled }` en moins de 500 ms, `state == Ready`, `index.cancelled == true`, les images publiées restent décrites.
  - `mute_setting_is_applied_at_open` : `report.mute_after = 5`, 20 messages identiques sur un PID écrits par `test_media(s).store().message_sink()` ⇒ 5 enregistrés, `muted == 15` (lu par `Store::message_counts`) ; `mute_after = 0` ⇒ 20 enregistrés.
  - `test_hooks_reach_the_session` : `TestHooks::store_options` qui pose `commit_delay = 2 s` ⇒ la base de la session l'a (une ligne écrite n'est pas validée avant 2 s) ; `job_result` d'une tâche `Index` finie ⇒ `Answer { value: JobResult::Unit, .. }`.
  - `closing_cancels_jobs_before_discarding` : 100 fermetures pendant l'indexation ⇒ jamais d'événement `Job { Failed }`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-engine session` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter** ; régénérer le contrat.
- [ ] **Step 4 : PASS** — Run: `cargo nextest run -p ma-engine` ; Expected : PASS.
- [ ] **Step 5 : Commit** : `feat(ma-engine): façade Engine, session identifiée (Idle, Opening, NeedsFormat, Ready, Failed, Closed), ouverture et fermeture qui ne bloquent pas, erreurs du cycle de vie remontées, association d'extension mémorisée`.

---

### Task 12 : API de structure et état agrégé (STRUCT.TREE.07)

**Files:**
- Create: `crates/ma-engine/src/{structure.rs,api/structure.rs}`, `crates/ma-engine/tests/structure.rs`
- Modify: `crates/ma-engine/src/{engine.rs,events.rs (clé de StructureChanged),api/{event.rs,job.rs,ts.rs}}`, `crates/ma-engine/tests/session.rs` (requête tournante), `contract/engine-api.ts`

**Interfaces:**
- Consumes : `MediaFile::ts_structure` (Tâche 6), `Store::message_counts_by_node` (Tâche 2), `Store::tr_states` (existant), session, `TestHooks`, `test_media`, `JobResult` (Tâche 11).
- Produces :

```rust
impl Engine { pub fn structure(&self, session: SessionId) -> Result<Reply<StructureTree>, ApiError>; }
pub enum NodeState { Error, Warning, Ok, Pending }
pub struct StructureTree { pub generation: u32, pub root: StructureNode }
pub struct StructureNode { pub id: String /* stable : "ts", "pat", "cat", "sdt", "prog:1", "pid:256", "video:0" */, pub kind: NodeKind,
                           pub state: NodeState, pub errors: u64, pub warnings: u64, pub children: Vec<StructureNode> }
pub enum NodeKind { TransportStream { ts_id: Option<u16>, packet_size: u16 }, Pat, Cat, Sdt,
    Program { number: u16, pmt_pid: u16, pcr_pid: Option<u16>, service_name: Option<String>, provider: Option<String> },
    Stream { pid: u16, stream_type: u8, kind: StreamKindName, codec: Option<CodecName>, carries_pcr: bool, analysed: bool, video: Option<u32> },
    RawEs { codec: CodecName }, Other { name: String } }
```

- **Agrégat** (lu par `Store::message_counts_by_node` sous `RunScope::Current`, sans parcours des messages) : compteurs d'un nœud `Stream` = messages des analyses courantes dont le PID est le sien (erreurs, avertissements), plus les indicateurs TR en `Error` ou `Warning` de ce PID ; `Program` = somme de ses flux, des messages portés par son `pmt_pid` et de ceux dont `program` est le sien (un message compté une fois même s'il remplit deux critères) ; racine = tout le rapport. *Note du 2026-12-13 (Tâche 22) :* les indicateurs TR n'entrent pas dans les compteurs ; ils allument l'état seulement (voir « État agrégé d'un nœud »).
- `JobResult` gagne `Structure { value: StructureTree }`.
- La requête tournante `structure` rejoint `request_racing_a_switch_never_answers_for_another_file` (Tâche 11). État selon « Choix de conception ».
- **Clés périmées** : une ligne `tr_states` dont le PID n'appartient plus au programme qu'elle cite, dans la structure courante, est ignorée.
- `Event::StructureChanged { session, generation }` est ajouté (fusionnable par session), émis quand la génération de la structure avance.

- [ ] **Step 1 : Tests qui échouent** :
  - `#[covers("STRUCT.TREE.07")] continuity_errors_light_the_stream_its_program_and_the_root` (`tr_cc`, analyse TR lancée par `test_media(s).transport().analyze(&[Tr], TrConfig::default())` puis attendue par `wait_idle` — `start_analysis` n'existe qu'en Tâche 16) : le nœud `pid:257` (0x101) a `state == Error` et `errors` égal au nombre d'occurrences 1.4 sur 0x101 du manifeste ; son programme et la racine ont `state == Error` ; un flux du même programme sans message a `state == Ok`.
  - `#[covers("STRUCT.TREE.07")] clean_stream_is_ok` (`ts_ref`, indexation finie) : tous les nœuds `Ok`, `errors == 0`.
  - `nodes_are_pending_until_the_index_ends` : pendant l'indexation, un nœud sans message est `Pending`.
  - `tree_follows_the_mux` (`mpts_3prog`) : 3 nœuds `Program`, chacun avec ses flux et `video: Some(pid)` sur sa vidéo analysée ; `es_h264` ⇒ racine `RawEs { codec: H264 }` avec un nœud `video:0`.
  - `service_removed_from_the_sdt_leaves_the_tree` (flux synthétique de la Tâche 7) : le programme n'a plus de `service_name`, et `StructureChanged` est émis.
  - `stale_state_keys_are_filtered` : ligne `tr_states` écrite pour (PID 0x200, programme 1) alors que 0x200 est passé au programme 2 ⇒ le programme 1 n'en hérite pas.
  - `structure_reply_names_its_session` : `structure(s)` ⇒ `Reply::Ready { session: s, .. }` ; une réponse différée ⇒ `Deferred { session: s, job }` et `job_result` ⇒ `Answer { session: s, value: JobResult::Structure { .. } }`.
  - `structure_has_no_text` : le JSON de la réponse ne contient aucune chaîne autre que les `id`, les noms de service lus dans le flux et les noms de variantes.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-engine structure` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter** ; régénérer le contrat.
- [ ] **Step 4 : PASS** — même commande.
- [ ] **Step 5 : Commit** : `feat(ma-engine): arbre de structure avec état agrégé par nœud, service retiré de la SDT, clés d'état périmées filtrées`.

---

### Task 13 : API des images et de la navigation (NAV.BTN.01, NAV.MODE.01)

**Files:**
- Create: `crates/ma-engine/src/{frames.rs,api/frames.rs}`, `crates/ma-engine/tests/frames.rs`
- Modify: `crates/ma-engine/src/{engine.rs,session.rs (émission d'IndexProgress),api/{event.rs,job.rs,ts.rs}}`, `crates/ma-engine/tests/session.rs` (requêtes tournantes), `contract/engine-api.ts`

**Interfaces:**
- Consumes : `MediaFile::{source, frame_info}`, `first_decodable`, `last_decodable` (Tâches 4, 6), `engine_with_fake` et `FakeReader` (Tâche 11).
- Produces :

```rust
pub const MAX_WINDOW: u32 = 512;
pub const MAX_NAV_SCAN: u32 = 1 << 20;
pub enum NavMode { All, Rap, Intra }
pub enum NavAction { First, PrevIntra, Prev, Next, NextIntra, Last }
pub enum NavTarget { Frame { pres_idx: u32 }, /** Action impossible depuis cette image. */ None,
                     /** Recherche arrêtée à `MAX_NAV_SCAN` images, ou partie non indexée. */ Unknown }
pub struct NavTargets { pub from: u32, pub mode: NavMode, pub first: NavTarget, pub prev_intra: NavTarget, pub prev: NavTarget,
                        pub next: NavTarget, pub next_intra: NavTarget, pub last: NavTarget }
pub struct FrameItem { pub pres_idx: u32, pub decode_idx: u32, pub picture: PictureKind /* I | P | B */, pub rap: RapName, pub leading: LeadingName,
    pub param_sets: Vec<ParamSetName>, pub offset: u64, pub packet: Option<u64>, /** PTS du flux, 90 kHz. */ pub pts: Option<i64>,
    pub dts: Option<i64>, pub pts_estimated: bool, pub size: u32, pub damaged: bool, pub fields: u8, pub decodable: bool }
pub struct FrameWindow { pub video: u32, pub mode: NavMode, /** Images publiées de la piste. */ pub published: u32, pub items: Vec<FrameItem> }
impl Engine {
    pub fn select_video(&self, session: SessionId, video: u32) -> Result<(), ApiError>;
    /// `count` images du mode à partir de `from` (pres_idx), `count` ≤ `MAX_WINDOW`.
    pub fn frames_window(&self, session: SessionId, video: u32, mode: NavMode, from: u32, count: u32) -> Result<Reply<FrameWindow>, ApiError>;
    pub fn nav_targets(&self, session: SessionId, video: u32, mode: NavMode, from: u32) -> Result<Answer<NavTargets>, ApiError>;
    /// « Aller à l'image N » : `Frame` si publiée, `None` au-delà de la dernière d'un index fini, `Unknown` si pas encore indexée.
    pub fn goto_frame(&self, session: SessionId, video: u32, pres_idx: u32) -> Result<Answer<NavTarget>, ApiError>;
}
```

- `JobResult` gagne `FrameWindow { value: FrameWindow }`. Les requêtes tournantes `frames_window`, `nav_targets`, `goto_frame` rejoignent `request_racing_a_switch_never_answers_for_another_file`.

- **Modes** : `Rap` = images dont `rap != RapKind::None` (MPEG-2 : `Intra { closed_gop: true }` seulement) ; `Intra` = `picture == I`. En mode `Rap` ou `Intra`, `prev` et `next` sautent d'image du mode en image du mode ; `prev_intra` et `next_intra` cherchent toujours une image I, en ordre de présentation.
- `first` = `first_decodable`, `last` = `last_decodable` (de la partie publiée). `nav_targets` ne lit que la table en mémoire (pas de `Reply`).
- `Event::IndexProgress` gagne `frames: Vec<VideoFrames { video, published }>` (type dans `api/event.rs`, rempli par le suivi de session de `session.rs`).

- [ ] **Step 1 : Tests qui échouent** :
  - `#[covers("NAV.BTN.01")] intra_buttons_follow_presentation_order` (`FakeSource::closed_gops(600, 25, 2)` par `engine_with_fake`, puis `h264_720p_closed`) : depuis une image P au milieu d'un GOP, `next_intra` = l'image I suivante en présentation et `prev_intra` = la précédente (égales à celles d'un parcours naïf gardé dans le test) ; depuis 12 452 sur la source factice de 15 000 images : `next_intra == Frame { 12 475 }`, `prev_intra == Frame { 12 450 }`.
  - `#[covers("NAV.BTN.01")] first_and_last_are_decodable_ends` (`hevc_720p_open_gop_from_cra`) : `first` = la 1re image décodable (pas une image de tête sautable), `last` = la dernière image publiée décodable.
  - `#[covers("NAV.BTN.01")] impossible_actions_are_none` : depuis `first` ⇒ `prev == None` et `prev_intra == None` ; depuis `last` ⇒ `next == None`, `next_intra == None`.
  - `#[covers("NAV.MODE.01")] rap_mode_lists_only_raps_and_steps_between_them` (`hevc_720p_open_gop`) : toutes les `items` de `frames_window(Rap, 0, 512)` ont `rap != None` ; `nav_targets(Rap, r).next` est le RAP suivant de la liste ; `mpeg2_576i_closed` ⇒ uniquement des I de GOP fermé.
  - `#[covers("NAV.MODE.01")] intra_mode_lists_only_i_pictures`.
  - `window_is_bounded_and_ordered` : `count = 100_000` ⇒ `Err(InvalidRequest { field: "count" })` ; `items` strictement croissants en `pres_idx`.
  - `window_item_carries_stream_pts_packet_and_offset` (`ts_ref`, image 0) : `offset`, `packet` et `pts` égaux à ceux de `MediaFile::frame_info` ; `es_h264` ⇒ `pts == None`, `packet == None`.
  - `goto_frame_distinguishes_beyond_end_from_not_yet_indexed` : index fini, `pres_idx = frames` ⇒ `None` ; indexation en cours, au-delà du publié ⇒ `Unknown`.
  - `scan_is_bounded` (`engine_with_fake`) : source factice de 3 000 000 images sans I après la 1re ⇒ `next_intra == Unknown`, et le compteur d'entrées lues par la recherche (`#[doc(hidden)]`, propre à `frames.rs`) ne dépasse pas `MAX_NAV_SCAN` par sens ; aucune borne de durée (le profil dev la rendrait fragile ; la durée est mesurée en Tâche 21).
  - `nav_answers_name_their_session` : `nav_targets(s, …)` et `goto_frame(s, …)` ⇒ `Answer { session: s, .. }` ; `frames_window` ⇒ `Reply` de session `s`.
  - `unknown_video_is_typed` : `frames_window(video = 9999)` ⇒ `Err(UnknownVideo { video: 9999 })`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-engine frames` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter** ; régénérer le contrat.
- [ ] **Step 4 : PASS** — même commande.
- [ ] **Step 5 : Commit** : `feat(ma-engine): fenêtre d'images pour les vignettes, cibles des six boutons, modes toutes/RAP/I, aller à l'image, progression par piste`.

---

### Task 14 : API de l'image décodée et des vignettes (SET.VIDEO.01)

**Files:**
- Create: `crates/ma-engine/src/{image.rs,api/image.rs}`, `crates/ma-engine/tests/image.rs`
- Modify: `crates/ma-engine/src/{engine.rs,session.rs,gate.rs,events.rs (clé de DecodeMode),messages.rs (identifiants decode-*),api/{event.rs,ts.rs}}`, `crates/ma-engine/tests/session.rs` (requêtes tournantes), `locales/{fr,en}/engine.ftl`, `contract/engine-api.ts`

**Interfaces:**
- Consumes : `FrameService::{request, request_near, cancel_near, busy, mode, take_events}`, `SyntaxAccess::seq_size` (Tâches 4, 5), `NavGate` (Tâche 10), réglages `video` (Tâche 8), `engine_with_fake` (Tâche 11).
- Produces :

```rust
pub struct FrameTicket(pub u64);
pub struct ViewRect { pub x: u32, pub y: u32, pub w: u32, pub h: u32 }
pub struct FrameRequest { pub video: u32, pub pres_idx: u32, /** Partie de l'image à rendre. `None` : toute l'image. */ pub region: Option<ViewRect>,
                          /** Taille de sortie en pixels. */ pub out_w: u32, pub out_h: u32 }
pub enum PixelLayoutName { Planar8, Planar10, SemiPlanar8, SemiPlanar10 }
pub enum DecodeModeName { Unknown, Hardware, Software }
pub struct PlaneDesc { pub width: u32, pub height: u32, pub stride: u32, pub offset: u64, pub len: u64 }
pub struct FrameDescriptor { pub ticket: FrameTicket, pub video: u32, pub pres_idx: u32, pub decode_idx: u32,
    /** Taille d'affichage de l'image décodée. */ pub full_w: u32, pub full_h: u32, /** Région réellement rendue. */ pub region: ViewRect,
    pub out_w: u32, pub out_h: u32, pub layout: PixelLayoutName, pub planes: Vec<PlaneDesc>, pub byte_len: u64, pub corrupt: bool, pub mode: DecodeModeName }
pub struct FramePixels { /* Arc<DecodedFrame> */ }
impl FramePixels { pub fn planes(&self) -> &[Vec<u8>]; pub fn byte_len(&self) -> usize; }
pub enum DecodeNotice { FellBackToSoftware { at_pres: Option<u32>, reason: MsgRef }, CorruptFrames { count: u32, first_decode_idx: u32 } }
impl Engine {
    /// Rend aussitôt ; l'issue arrive par `Event::Frame`. Une demande plus récente de la vue rend les précédentes `Cancelled`.
    pub fn request_frame(&self, session: SessionId, req: FrameRequest) -> Result<Answer<FrameTicket>, ApiError>;
    /// Vignettes : remplace l'ensemble demandé (les demandes hors du nouvel ensemble sont abandonnées).
    pub fn request_thumbnails(&self, session: SessionId, video: u32, pres: Vec<u32>, out_w: u32, out_h: u32) -> Result<Answer<Vec<FrameTicket>>, ApiError>;
    /// Attend au plus `min(timeout, QUERY_BUDGET)` (jamais plus : Global Constraints) ; `value == None` si l'issue
    /// n'est pas encore là (l'appelant rappelle, ou suit `Event::Frame`).
    pub fn wait_frame(&self, session: SessionId, ticket: FrameTicket, timeout: Duration) -> Result<Answer<Option<FrameDescriptor>>, ApiError>;
    /// Octets de l'image d'un ticket encore gardé (2 images de la vue, 256 vignettes) ; `None` sinon. Hors JSON : sans `Answer`.
    pub fn frame_pixels(&self, session: SessionId, ticket: FrameTicket) -> Result<Option<Arc<FramePixels>>, ApiError>;
    pub fn decode_mode(&self, session: SessionId) -> Result<Answer<DecodeModeName>, ApiError>;
}
// Event (ajouts)
Frame { session: SessionId, ticket: FrameTicket, outcome: FrameOutcome /* Ready { descriptor } | Failed { error } */ },
DecodeMode { session: SessionId, video: u32, mode: DecodeModeName },          // fusionnable
Decode { session: SessionId, video: u32, notice: DecodeNotice },
```

- Un fil `ma-frames` par session reçoit les résultats du `FrameService`, range les pixels, émet les événements, vide `take_events` (`CorruptAu` regroupés en `CorruptFrames`, `Dropped` ajouté au compte) et tient la barrière : `nav_begin` à chaque `request_frame`, `nav_end` à son issue, `set_software(mode == Software)`.
- La taille donnée au `FrameService` (`full`) est `SyntaxAccess::seq_size(decode_idx)` ; `NotCommitted` ou `None` ⇒ `None`.
- `FrameService` construit avec `ModePref::SoftwareOnly` si `video.hw_decode == Off`, `PrefetchConfig` et `NavConfig` selon D14 ; reconstruit quand ces réglages changent ou que la piste change (l'ancien va à `ma-reaper`).
- Erreurs : `FrameError::Io(e)` ⇒ `ApiError::Io { kind }` ; `OutOfRange` ⇒ `UnknownFrame` ; `Preempted` ⇒ `Cancelled` ; `Viewport(_)` ⇒ `InvalidRequest { field: "region" }` ; `NotDecodable`, `Decoder`, `DuplicatePts`, `DuplicateKey` ⇒ `ApiError::Decode` avec `decode-not-decodable` (`reason`), `decode-failed`, `decode-ambiguous`.
- `DecodeEvent::FellBackToSoftware { reason: String }` ⇒ `DecodeNotice::FellBackToSoftware { reason: MsgRef { id: "decode-fallback", params: [("detail", Text(reason))] } }` : le texte du décodeur n'est qu'un paramètre. Les quatre identifiants `decode-*` sont déclarés dans `messages.rs` et dans `locales/{fr,en}/engine.ftl` (`catalog_is_complete`).
- Les requêtes tournantes `decode_mode`, `request_frame` rejoignent `request_racing_a_switch_never_answers_for_another_file`.

- [ ] **Step 1 : Tests qui échouent** :
  - `frame_arrives_as_an_event_with_a_descriptor_and_pixels` (`engine_with_fake`) : `request_frame` rend en moins de 10 ms un `Answer` de la session ; `Event::Frame { Ready }` porte `pres_idx` demandé ; `frame_pixels(ticket)` rend des plans dont `oracle()` (numéro incrusté de `ma-decode::fake`) égale `pres_idx` ; `byte_len` = somme des `PlaneDesc::len`.
  - `descriptor_never_names_another_picture` : 500 demandes au hasard, chacune remplacée avant sa fin une fois sur deux ⇒ tout `Ready` reçu a `descriptor.pres_idx` égal à celui de son ticket, et l'oracle de ses pixels aussi ; les remplacées rendent `Failed { Cancelled }`.
  - `#[covers("SET.VIDEO.01")] hardware_decoding_disabled_gives_software_and_correct_pictures` (`engine_with_ffmpeg`, `h264_720p_closed`) : `video.hw_decode = Off` ⇒ `decode_mode == Software` après la 1re image, et les numéros incrustés des images 0, 37 et 249 sont justes (`ma_testkit::frame_code`).
  - `changing_hw_decode_applies_without_reopening` : `set_settings` (`Auto` → `Off`) pendant la session ⇒ `Event::DecodeMode { Software }`, la session garde son identifiant, l'image suivante est juste.
  - `jump_gops_extends_the_prefetch` : `jump_gops = 3` ⇒ après une demande et 1 s, 24 images consécutives après le centre sont servies sans décodage (`NavStats::cache_hits` avance de 24 pour 24 demandes).
  - `thumbnails_do_not_delay_the_view` (`engine_with_fake`, `au_delay` = 5 ms) : 200 vignettes demandées, puis une image de la vue ⇒ l'image de la vue arrive avant la 20e vignette ; un nouvel ensemble de vignettes abandonne l'ancien (`Failed { Cancelled }` pour celles qui n'y sont plus).
  - `pixels_are_kept_for_the_last_tickets_only` : 3 images de la vue ⇒ `frame_pixels` du 1er ticket rend `None` ; 300 vignettes ⇒ 256 gardées.
  - `file_truncated_while_open_gives_a_typed_error_and_the_session_survives` (Review Focus 5 ; copie de `ts_ref` tronquée à la moitié après l'indexation, cache de blocs vidé par une demande lointaine) : `Event::Frame { Failed { Io { kind: Truncated } } }` ; `session().state == Ready` ; `structure` répond encore (la Tâche 17 ajoute `report_page` à ce test) ; fichier remplacé par un autre de même taille ⇒ `Modified`.
  - `software_fallback_is_notified_once` (`engine_with_fake`, `hw_fail_after_receives`) : un `Decode { FellBackToSoftware }` dont `reason.id == "decode-fallback"`, et `DecodeMode { Software }`.
  - `wait_frame_never_waits_beyond_the_budget` (`engine_with_fake`, `au_delay` = 50 ms) : `wait_frame(t, 5 s)` sur une image lente rend en moins de 100 ms `Answer { value: None, .. }` ; un `region` hors de l'image ⇒ `Err(InvalidRequest { field: "region" })`.
  - `size_change_in_the_stream_bounds_the_viewport` : flux à deux séquences (Tâche 5) ⇒ `full_w × full_h` et `region` suivent la séquence de l'image demandée, dans les deux sens.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-engine image --all-features` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter** ; régénérer le contrat.
- [ ] **Step 4 : PASS** — même commande.
- [ ] **Step 5 : Commit** : `feat(ma-engine): image décodée par ticket (descripteur en JSON, pixels hors JSON), vignettes en demandes proches, mode de décodage et replis notifiés, réglages vidéo appliqués à chaud`.

---

### Task 15 : API de syntaxe et d'alignement

**Files:**
- Create: `crates/ma-engine/src/{syntax.rs,api/syntax.rs}`, `crates/ma-engine/tests/syntax.rs`
- Modify: `crates/ma-engine/src/{engine.rs,convert.rs,api/{job.rs,ts.rs}}`, `crates/ma-engine/tests/session.rs` (requêtes tournantes), `contract/engine-api.ts`

**Interfaces:**
- Consumes : `SyntaxAccess::{frame, data, stats}` (Tâche 5), `MediaFile::alignment`, `Scheduler::query` (Tâche 10), `JobResult`, `job_result`, `TestHooks::store_options` (Tâche 11).
- Produces :

```rust
impl Engine {
    pub fn syntax_frame(&self, session: SessionId, video: u32, decode_idx: u32) -> Result<Reply<SyntaxFrame>, ApiError>;
    pub fn frame_data(&self, session: SessionId, video: u32, decode_idx: u32) -> Result<Reply<FrameDataView>, ApiError>;
    pub fn seq_stats(&self, session: SessionId, video: u32) -> Result<Answer<SeqStatsView>, ApiError>;
    pub fn alignment(&self, session: SessionId, video: u32, pres_idx: u32) -> Result<Reply<AlignmentView>, ApiError>;
}
// JobResult (Tâche 11) gagne : SyntaxFrame { value: SyntaxFrame }, FrameData { value: FrameDataView }, Alignment { value: AlignmentView }
pub enum InterpView { Name { name: String }, Msg { message: MsgRef } }
pub enum NodeValue { U { value: u64 }, S { value: i64 }, Flag { value: bool }, Opaque }
pub struct SyntaxNodeView { pub name: String, pub idx: Vec<u32>, pub bit_offset: u64, pub bit_len: u64, pub value: Option<NodeValue>,
    pub interp: Option<InterpView>, /** Règle violée : message à paramètres `clause`, `value`. */ pub fault: Option<MsgRef>,
    /** Rangs des enfants dans `nodes` : `[first, end)`. */ pub children: (u32, u32) }
pub enum TreeEnd { Complete, Cut, Truncated, Unreadable }
pub struct UnitTreeView { pub nodes: Vec<SyntaxNodeView>, pub end: TreeEnd, pub stream_len: u32, /** Arbre borné : suite en feuilles opaques. */ pub capped: bool }
pub struct ActiveParamView { pub kind: ParamSetName, pub id: u8, /** Image qui porte le jeu. */ pub decode_idx: u32, pub offset: u64, pub trees: Vec<UnitTreeView> }
pub struct AuUnitView { pub offset: u32, pub unit_type: u8, pub tree: UnitTreeView }
pub struct SyntaxFrame { pub video: u32, pub decode_idx: u32, pub pres_idx: u32, pub damaged: bool, pub interpretable: bool,
    /** Jeux en vigueur à la fin de l'entrée. */ pub active: Vec<ActiveParamView>, pub units: Vec<AuUnitView>, pub omitted: u32, pub au_len: u32 }
pub struct FrameDataView { /* miroir de `FrameData` : entry, size, poc, pic (PicInfo), seq (SeqInfo), grids, tiles — un type du contrat par type de ma-core::syntax */ }
pub struct SeqStatsView { pub frames: u32, pub duration: Option<i64>, pub mean_bps: Option<u64> }
pub struct AlignmentView { /* miroir de `Alignment` : video, pres_idx, order, time, duration, captions, tracks: Vec<TrackUnitsView> */ }
impl Engine { /** Octets de l'entrée (vue hexadécimale), hors JSON, sans `Reply` ni `Answer` : une seule AU lue (`read_au`),
                  sur le fil appelant, bornée par sa taille ; jamais différée (aucune variante `JobResult` ne porterait des octets). */
              pub fn syntax_bytes(&self, session: SessionId, video: u32, decode_idx: u32) -> Result<Arc<[u8]>, ApiError>; }
```

- Chaque type de `ma-core::syntax` (`SeqInfo`, `PicInfo`, `Timecode`, `Ratio`, `Scan`, `Chroma`, `PicStructure`, `SliceGrid`, `SliceArea`, `BlockRun`, `SliceShape`, `TileGrid`) et de `ma-core::track` (`TrackUnits`, `Unit`, `TrackKind`, `UnitKind`, `TimeKind`, `AlignRule`, `AlignStatus`) a son miroir dans le contrat, champ pour champ, noms des champs gardés ; la conversion est dans `convert.rs`. `nal_unit_name` reste une chaîne non traduite.
- `SyntaxError::NotCommitted` ⇒ `NotReady { reason: NotCommitted }` ; `UnknownFrame` ⇒ `UnknownFrame` ; `Cancelled` ⇒ `Cancelled` ; `Read(e)` ⇒ `Io`.
- Les trois requêtes lourdes passent par `Scheduler::query` (créneaux `"syntax_frame"`, `"frame_data"`, `"alignment"`), avec le jeton d'annulation de la tâche donné à `SyntaxAccess`.
- Les requêtes tournantes `syntax_frame`, `frame_data`, `seq_stats`, `alignment` rejoignent `request_racing_a_switch_never_answers_for_another_file`.

- [ ] **Step 1 : Tests qui échouent** :
  - `syntax_frame_mirrors_the_engine_tree` (`es_h264`, image 0) : mêmes nœuds (nom, indices, offset, longueur, valeur) que `SyntaxAccess::frame(0)`, dans le même ordre ; `active` a un SPS et un PPS.
  - `fault_is_a_message_reference` (`syn_sps_reserved`, image 0) : la feuille `reserved_zero_2bits` porte `fault.id == "syn-h264-sps-reserved-zero"` avec les paramètres `clause = "H.264 §7.4.2.1.1"` et `value = 3`.
  - `uncommitted_entry_is_not_ready` : base à `commit_delay = 2 s` (`TestHooks::store_options`), entrée la plus récente ⇒ `Err(NotReady { reason: NotCommitted })` ; après l'indexation, `Ready`.
  - `slow_data_is_deferred_and_cancellable` (flux de 6 000 images sans point de reprise, lecteur ralenti) : `frame_data(5_000)` ⇒ `Deferred { job }` ; une seconde `frame_data(10)` ⇒ la 1re tâche finit `Cancelled`, la seconde rend sa valeur ; `job_result` de la 1re ⇒ `Err(Cancelled)` ; `job_result` d'une tâche encore en cours ⇒ `Err(NotReady { reason: JobRunning })`.
  - `syntax_answers_name_their_session` : `seq_stats(s)` ⇒ `Answer { session: s, .. }`, `syntax_frame(s)` ⇒ `Reply` de session `s` ; `syntax_bytes` d'une AU de `es_h264` rend ses octets (égaux à `SyntaxAccess::frame(0).au`).
  - `frame_data_carries_sequence_picture_and_grids` (`h264_1080i_mbaff`) : `seq.width == 1920`, `seq.height == 1080`, `pic.structure == Mbaff`, une grille ; `field_pair` synthétique ⇒ deux grilles.
  - `seq_stats_never_blocks` : pendant l'indexation de `mpts_long` (si présent), `seq_stats` rend en moins de 10 ms.
  - `alignment_lists_the_units_of_other_tracks` (`ts_tracks`) : mêmes unités que `MediaFile::alignment` ; `es_h264` ⇒ `tracks` vide et `order == Decode`.
  - `syntax_replies_have_no_text` : le JSON d'un `SyntaxFrame` et d'un `FrameDataView` ne contient aucune chaîne hors noms d'éléments de norme, noms normatifs, identifiants de message et noms de variantes (liste fermée vérifiée par expression rationnelle : aucune espace dans une chaîne, hors valeurs `Text`).
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-engine syntax` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter** ; régénérer le contrat.
- [ ] **Step 4 : PASS** — même commande.
- [ ] **Step 5 : Commit** : `feat(ma-engine): API de syntaxe (arbres, données Séquence et Image, statistiques, grilles) et d'alignement, requêtes différées et annulables, entrée non validée refusée`.

---

### Task 16 : API de transport et lancement des analyses (option C)

**Files:**
- Create: `crates/ma-engine/src/{transport.rs,launch.rs,api/transport.rs}`, `crates/ma-engine/tests/transport.rs`
- Modify: `crates/ma-engine/src/{engine.rs,session.rs,hooks.rs,events.rs (clé de ReportCounts),api/{event.rs,job.rs,ts.rs}}`, `crates/ma-engine/tests/session.rs` (requêtes tournantes), `contract/engine-api.ts`, `.config/nextest.toml`

**Interfaces:**
- Consumes : `TransportAnalysis::analyze -> Result<Vec<(RunKind, RunId)>, AnalyzeError>` (Tâche 6 ; `AnalyzeError::Config` ⇒ `ApiError::InvalidRequest { field: "tr101290" }`, `Store` ⇒ conversion habituelle), `TestHooks` (Tâche 11), `SyntaxAnalysis::{check, cancel, wait, info}`, `Store::{tr_states, tr_summary, tr_histogram, pcr_info, bitrate_stats, bitrate_series, run_info}`, `Scheduler` (Tâche 10), `OpenOptions::background_reader` (Tâche 6), `DecodeMode` (Tâche 14).
- Produces :

```rust
pub enum RunState { Running, Complete, Cancelled, Failed }
/// Analyse que la réponse reflète.
pub struct AnalysisRef { pub kind: AnalysisKind, pub run: u32, pub state: RunState, pub bytes_done: u64, pub bytes_total: u64, pub job: Option<JobId> }
pub enum IndicatorStateName { Pending, Correct, NotEvaluable, Warning, Error, Disabled }
pub struct IndicatorRow { pub indicator: String /* « 1.4 » */, pub pid: Option<u16>, pub program: Option<u16>, pub state: IndicatorStateName,
                          pub checks: u64, pub mean_bps: Option<u64> }
pub struct OccurrenceRef { pub packet: u64, pub offset: u64, pub arrival: Option<i64>, pub decode_idx: Option<u32> }
pub struct SummaryRow { pub indicator: String, pub pid: Option<u16>, pub total: u64, pub first: OccurrenceRef, pub last: OccurrenceRef }
pub struct TrDashboard { /** `None` : aucune analyse TR pour ce fichier. */ pub analysis: Option<AnalysisRef>, pub states: Vec<IndicatorRow>, pub summary: Vec<SummaryRow> }
pub struct TrHistogram { pub analysis: AnalysisRef, pub buckets: Vec<u64> }
pub struct PcrInfoView { pub analysis: AnalysisRef, pub rows: Vec<PcrInfoRowView> }
pub struct BitrateView { pub analysis: Option<AnalysisRef>, pub total_packets: u64, pub mux_bps: Option<f64>, pub pids: Vec<PidRateView> }
pub struct BitrateSeries { pub analysis: AnalysisRef, pub points: Vec<SeriesPointView> }
impl Engine {
    /// Lance (ou relance) ; `Tr` et `Bitrate` demandés ensemble font une seule passe. Rend sans attendre.
    pub fn start_analysis(&self, session: SessionId, kinds: Vec<AnalysisKind>) -> Result<Answer<Vec<JobId>>, ApiError>;
    pub fn analyses(&self, session: SessionId) -> Result<Answer<Vec<AnalysisStatus>>, ApiError>;
    pub fn tr_dashboard(&self, session: SessionId, pids: Vec<u16>) -> Result<Reply<TrDashboard>, ApiError>;
    pub fn tr_histogram(&self, session: SessionId, indicator: String, pid: Option<u16>, points: u32) -> Result<Reply<TrHistogram>, ApiError>;
    pub fn pcr_info(&self, session: SessionId, pid: u16, points: u32) -> Result<Reply<PcrInfoView>, ApiError>;
    pub fn bitrate_stats(&self, session: SessionId, window_ms: u32) -> Result<Reply<BitrateView>, ApiError>;
    pub fn bitrate_series(&self, session: SessionId, pids: Vec<u16>, points: u32) -> Result<Reply<BitrateSeries>, ApiError>;
}
pub struct AnalysisStatus { pub kind: AnalysisKind, /** Disponible pour ce format. */ pub available: bool, pub current: Option<AnalysisRef>,
                            /** Lancement automatique retenu pour cette session ; `None` tant que la décision n'est pas prise. */ pub auto: Option<bool> }
// Event (ajouts)
AnalysisAvailable { session: SessionId, kinds: Vec<AnalysisKind> },
ReportCounts { session: SessionId, errors: u64, warnings: u64, infos: u64, muted: u64 },      // fusionnable
// TestHooks (Tâche 11) gagne :
/** Mode lu par la décision de lancement à la place de celui du `FrameService` (un vrai TS ne se décode pas par la
    fabrique factice). */ pub decode_mode: Option<Arc<dyn Fn() -> DecodeModeName + Send + Sync>>,
```

- **Décision de lancement** (`launch.rs`), prise une fois par session, à l'instant où l'indexation est finie (non annulée) et où le mode de décodage vaut `Hardware` ou `Software` :

| `analysis.launch` | Mode `Hardware` | Mode `Software` |
|---|---|---|
| `Auto` | lance | `AnalysisAvailable` |
| `OnDemand` | `AnalysisAvailable` | `AnalysisAvailable` |
| `Always` | lance | lance |

  « Lance » = `start_analysis([Tr, Bitrate])` puis `start_analysis([Syntax])` (ES brut : `Syntax` seul), en priorité de fond. Un repli logiciel **après** la décision ne l'annule pas : la barrière (D5) prend le relais.
- **Tâche d'analyse** : `file_pass = true`, `replaces = Some("transport")` ou `Some("syntax")`. Demandée avant la fin de l'indexation : `Pending`, `JobStep::WaitingForIndex`, admise à la fin. Elle appelle `analyze` (ou `check`), publie ses `runs`, puis suit l'analyse par `wait_idle` ou `wait` en tranches de 250 ms : progression (`bytes_done / bytes_total`) et `ReportCounts` à chaque tranche. Annulation : `TransportAnalysis::cancel` ou `SyntaxAnalysis::cancel`.
- **Analyse reflétée** : la session garde, par genre, le `RunId` rendu par `analyze` ; les requêtes lisent la base **par ce `RunId`** (jamais `TransportAnalysis::run()`). Tant que la ligne `runs` n'est pas en base, `AnalysisRef { state: Running, bytes_done: 0 }` et des listes vides : jamais l'analyse précédente.
- **Réglages** : un changement de `[tr101290]` relance `Tr` (et `Bitrate` s'il était lancé avec) si une analyse TR existe ; la configuration donnée à `analyze` est `TrSettings::to_config()`.
- Le registre de la session est construit avec `Launch::OnDemand` partout et `background_reader = NavGate::wrap`.
- Clés périmées de `tr_states` filtrées comme en Tâche 12 ; les lignes sans PID (1.1, 1.2) sont gardées.
- `JobResult` gagne une variante par réponse différable de cette tâche (`TrDashboard`, `TrHistogram`, `PcrInfo`, `BitrateStats`, `BitrateSeries`).
- Les requêtes tournantes `analyses`, `tr_dashboard`, `bitrate_stats` rejoignent `request_racing_a_switch_never_answers_for_another_file`.
- Lecture de l'analyse reflétée : `Store::run_info(kind)` rend la dernière ligne du genre ; elle n'est retenue que si son `run` est le `RunId` gardé par la session. `bitrate_stats(window_ms)` : tranches = `ceil(window_ms / 100)`, au moins 1 (même règle que `ma-tr101290`).

- [ ] **Step 1 : Tests qui échouent** :
  - `launch_policy_table` (`ts_ref` et `es_h264`, mode imposé par `TestHooks::decode_mode`) : les six cases du tableau, en mode matériel puis logiciel : « lance » ⇒ deux tâches `Transport` puis `SyntaxCheck` créées sans appel ; « disponible » ⇒ un `AnalysisAvailable { [Tr, Bitrate, Syntax] }`, aucune tâche.
  - `decision_waits_for_the_decode_mode` : indexation finie alors que `TestHooks::decode_mode` rend `Unknown` ⇒ aucune décision ; elle tombe dès qu'il rend `Hardware`. Même cas par `engine_with_fake` (matériel, sans crochet) : la décision tombe à la 1re image décodée.
  - `transport_answers_name_their_session` : `start_analysis(s, …)` et `analyses(s)` ⇒ `Answer { session: s, .. }` ; `tr_dashboard(s, …)` ⇒ `Reply` de session `s`.
  - `analysis_requested_during_indexing_waits_for_the_index` : `start_analysis([Tr])` pendant l'indexation ⇒ tâche `Pending` / `WaitingForIndex`, puis `Running` à la fin ; aucun message TR n'est écrit avant.
  - `dashboard_shows_pending_indicators_then_fills` (`tr_cc`, lecteur ralenti) : au début, `analysis.state == Running` et au moins un indicateur `Pending` ; à la fin, 1.4 en `Error` avec `total` = occurrences du manifeste, `first.packet` = paquet du manifeste.
  - `progress_is_reported_at_least_once_per_second` (analyse ralentie à 5 s) : l'écart entre deux `Event::Job` de la tâche lus en continu ne dépasse jamais 1 s.
  - `reply_names_the_new_run_right_after_a_relaunch` : analyse TR finie (run `a`), `start_analysis([Tr])` ⇒ la 1re réponse de `tr_dashboard` a `analysis.run != a`, `state == Running`, `summary` vide ; jamais les lignes de `a`.
  - `#[covers("PERF.JOB.01")] cancelled_analysis_stops_under_500ms_and_keeps_partial_results` (`ts_tr`, lecteur ralenti) : `cancel_job` ⇒ `Job { Cancelled }` en moins de **500 ms** ; `tr_dashboard` rend `state == Cancelled` et un `summary` non vide ; même test pour `SyntaxCheck` et pour `Transport` demandé avec `Bitrate` (`bitrate_stats` rend les tranches écrites).
  - `relaunch_storm_keeps_one_pass` : 10 changements de `[tr101290]` en 200 ms ⇒ une seule analyse finit `Complete`, les autres `Cancelled`, et `TransportAnalysis::wait_idle` n'a jamais plus d'un groupe de fils vivant (compteur de test).
  - `changing_a_tr_setting_relaunches_only_tr` : `pat_interval_ms` modifié ⇒ nouvelle tâche `Transport`, pas de `SyntaxCheck`.
  - `mute_subset_is_stable_across_runs` (`tr_cc`, qui est un MPTS à défauts injectés ; `report.mute_after = 10`) : deux sessions successives ⇒ mêmes messages enregistrés (identifiant, PID, paquet), dans le même ordre.
  - `raw_es_has_no_transport` : `tr_dashboard` sur `es_h264` ⇒ `Err(Unsupported)` ; `analyses()` ⇒ `Tr` et `Bitrate` avec `available == false`.
  - `#[covers("PERF.JOB.01")] queries_answer_within_100ms_during_indexing_and_analysis` (`uhd_big` ; absent ⇒ message et test non exécuté) : pendant l'indexation puis l'analyse TR, 2 000 requêtes tournantes (`structure`, `frames_window`, `nav_targets`, `tr_dashboard` ; la Tâche 17 ajoute `report_page`) ⇒ aucune au-delà de 100 ms sur le fil appelant (budget de 80 ms, puis `Deferred`).
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-engine transport` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter** ; régénérer le contrat ; inscrire les tests de minutage dans `serial-timing`.
- [ ] **Step 4 : PASS** — même commande.
- [ ] **Step 5 : Commit** : `feat(ma-engine): lancement des analyses après l'indexation (automatique en décodage matériel, à la demande en logiciel, réglable), API TR 101 290 et débits avec l'analyse reflétée, résultats partiels, relance sans accumulation de fils`.

---

### Task 17 : API du rapport (RPT.TABLE.01)

**Files:**
- Create: `crates/ma-engine/src/{report.rs,fluent.rs,api/report.rs}`, `crates/ma-engine/tests/report.rs`
- Modify: `crates/ma-engine/{Cargo.toml (fluent-bundle),src/{engine.rs,session.rs,api/{job.rs,ts.rs}}}`, `crates/ma-engine/tests/{session.rs,image.rs,transport.rs}` (extension des tests des Tâches 11, 14 et 16 à `report_page`), `contract/engine-api.ts`

**Interfaces:**
- Consumes : `Store::{messages, messages_at, seq_at_row, message_counts, message_groups, messages_of_frame, message, rebuild_search}` (Tâche 2), `TsIndex::frame_at` (Tâche 3).
- Produces :

```rust
pub const MAX_PAGE: u32 = 500;
pub enum FamilyName { File, Transport, Video, Decode, Tr101290, Syntax }
pub enum PidFilter { Pid { pid: u16 }, None }
pub struct ReportFilter { pub severities: Vec<Severity>, pub families: Vec<FamilyName>, pub sub_families: Vec<String>,
                          pub pids: Vec<PidFilter>, pub ids: Vec<String>, pub text: Option<String> }
pub enum ReportFrom { Start, End, After { seq: u64 }, Before { seq: u64 }, Row { row: u64 } }
pub struct FrameRef { pub video: u32, pub decode_idx: u32, pub pres_idx: Option<u32> }
pub enum CauseRef { Indicator { indicator: String, packet: u64 }, TransportLoss { packet: u64 } }
pub struct ReportRow { pub seq: u64, pub run: u32, pub severity: Severity, pub family: FamilyName, pub sub_family: String,
    /** Colonne « Image ». */ pub frame: Option<FrameRef>, /** Colonne « Position » (octet). */ pub position: Option<u64>,
    /** Colonne « Description ». */ pub description: MsgRef, pub pid: Option<u16>, pub packet: Option<u64>, pub program: Option<u16>,
    pub arrival: Option<i64>, pub cause: Option<CauseRef> }
pub struct ReportCountsView { pub errors: u64, pub warnings: u64, pub infos: u64, pub muted: u64 }
pub struct ReportPage { pub rows: Vec<ReportRow>, /** Lignes sous le filtre. */ pub total: u64, /** Rang de la 1re ligne, pour `Start` et `Row`. */ pub first_row: Option<u64>,
                        /** Analyses dont viennent les lignes. */ pub runs: Vec<u32> }
pub struct ReportGroup { pub id: String, pub pid: Option<u16>, pub severity: Severity, pub family: FamilyName, pub stored: u64, pub total: u64, pub first_seq: Option<u64> }
impl Engine {
    pub fn report_page(&self, session: SessionId, filter: ReportFilter, from: ReportFrom, limit: u32) -> Result<Reply<ReportPage>, ApiError>;
    pub fn report_counts(&self, session: SessionId, filter: ReportFilter) -> Result<Reply<ReportCountsView>, ApiError>;
    pub fn report_groups(&self, session: SessionId, filter: ReportFilter) -> Result<Reply<Vec<ReportGroup>>, ApiError>;
    pub fn report_of_frame(&self, session: SessionId, video: u32, decode_idx: u32, limit: u32) -> Result<Reply<Vec<ReportRow>>, ApiError>;
    /// Image à rendre courante pour le message `seq` (RPT.NAV.01, côté moteur).
    pub fn report_target(&self, session: SessionId, seq: u64) -> Result<Reply<Option<FrameRef>>, ApiError>;
}
/// Langue d'un rendu Fluent (recherche, exports texte) ; type du contrat, repris par les Tâches 19 et 20.
pub enum Locale { Fr, En }
impl Language { /** `System` ⇒ `LANG` (préfixe `en` ⇒ `En`), à défaut `Fr`. */ pub(crate) fn locale(&self) -> Locale; }
pub(crate) struct Renderer { /* FluentBundle fr ou en, catalogues inclus par include_str! */ }
impl Renderer { pub fn new(lang: Locale) -> Renderer; pub fn render(&self, m: &MsgRef) -> String; }     // implémente `ma_store::TextRenderer`
```

- Toutes les requêtes portent `RunScope::Current`. `JobResult` gagne `ReportPage`, `ReportCounts`, `ReportGroups`, `ReportRows`, `ReportTarget`.
- **Tests des tâches précédentes étendus ici** (ils attendaient le rapport) : `report_page` et `report_counts` rejoignent les requêtes tournantes de `request_racing_a_switch_never_answers_for_another_file` (Tâche 11) ; `file_truncated_while_open_gives_a_typed_error_and_the_session_survives` (Tâche 14) vérifie que `report_page` répond encore ; `queries_answer_within_100ms_during_indexing_and_analysis` (Tâche 16) ajoute `report_page` à ses requêtes.
- **Image d'un message** : `decode_idx` du message et vidéo de son PID (ou vidéo de référence de son `program`) ; à défaut de `decode_idx`, `TsIndex::frame_at(ReadLane::Query, program, offset, false)` ; ES brut : piste unique. `None` pour un message global.
- **Recherche** : la base de la session est créée avec `StoreOptions.renderer = Renderer::new(settings.ui.language.locale())` ; `Renderer` rend sans marques d'isolation (`set_use_isolating(false)`) ; un identifiant absent du catalogue rend l'identifiant lui-même. Changer de langue lance la tâche de fond `SearchRebuild` (`Store::rebuild_search`).

- [ ] **Step 1 : Tests qui échouent** :
  - `#[covers("RPT.TABLE.01")] every_message_of_the_reference_ts_has_its_six_columns` (`ts_ref`, toutes analyses finies) : chaque ligne de `report_page(Start, 500)` a `severity`, `family`, `sub_family` non vide et `description.id` présent dans un catalogue ; `frame` et `position` sont `None` ensemble seulement pour un message sans `offset` ni image ; `total` égale le nombre de lignes rendues. Le nombre est imprimé (`eprintln!`) pour la Tâche 22 (D11).
  - `row_access_matches_sequential_paging` (`tr_cc`) : pour 20 rangs, `Row { row }` rend la ligne que l'on atteint en paginant depuis `Start` ; `first_row == Some(row)`.
  - `filter_without_pid_and_by_pid` : `pids = [None]` ne rend que des lignes à `pid == None`.
  - `counts_and_groups_follow_the_current_analyses` : après une relance TR, `report_counts` ne compte que la nouvelle analyse (égal aux occurrences du manifeste, pas au double).
  - `search_follows_the_language` : langue `Fr`, texte `continuité` ⇒ les messages `ts-cc-gap` ; après `set_settings` (`En`) et la fin de `SearchRebuild`, `continuity` les trouve et `continuité` n'en trouve aucun.
  - `report_target_of_the_first_continuity_error` (`tr_cc`) : `report_target(seq de la 1re erreur 1.4)` rend l'image du paquet inscrit au manifeste (`decode_idx` de l'attendu).
  - `report_of_frame_lists_its_messages` (`syn_ts_sps_reserved`) : l'image 0 a le message `syn-h264-sps-reserved-zero`.
  - `page_limit_is_enforced` : `limit = 501` ⇒ `Err(InvalidRequest { field: "limit" })`.
  - `report_counts_event_follows_the_analysis` : pendant une analyse TR, au moins un `Event::ReportCounts` dont `errors` croît, et le dernier égale `report_counts`.
  - `rows_have_no_text` : aucune chaîne à espace hors valeurs `Text` des paramètres.
  - `report_replies_name_their_session` : `report_page(s, …)` ⇒ `Reply` de session `s` ; différée ⇒ `job_result` rend `Answer { session: s, value: JobResult::ReportPage { .. } }`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-engine report` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter** ; `cargo deny check` (licences de `fluent-bundle` et de ses dépendances) ; régénérer le contrat.
- [ ] **Step 4 : PASS** — Run: `cargo nextest run -p ma-engine && cargo deny check` ; Expected : PASS.
- [ ] **Step 5 : Commit** : `feat(ma-engine): API du rapport (pages par rang ou par curseur, filtres dont « sans PID », compteurs et groupes des analyses courantes, image d'un message, recherche dans la langue des réglages)`.

---

### Task 18 : Gel du contrat (point de passage) — relecture, version 1, enregistrements du mock

**Files:**
- Create: `crates/ma-engine/examples/record_mock.rs`, `crates/ma-engine/tests/recordings.rs`, `xtask/src/mock.rs`, `contract/recordings/{ts_ref,tr_cc,mpts_3prog,es_h264}.json`, `contract/README.md`
- Modify: `xtask/src/main.rs`, `crates/ma-engine/src/api/ts.rs`, `crates/ma-engine/tests/contract.rs`, `BUILD.md`

**Interfaces:**
- Consumes : toute l'API des Tâches 1 et 8 à 17.
- Produces :
  - `cargo xtask mock record [--check] [--only <nom>] [--out <dossier>]` : lance `cargo run --release -p ma-engine --example record_mock --features ma-ffmpeg/<ffmpegN>` ; `--check` compare aux fichiers commités et échoue sur un écart.
  - **Scénario enregistré** (identique pour chaque fichier, décodage logiciel, `analysis.launch = Always`, langue `Fr`) : ouverture jusqu'à `Ready` ; fin de l'indexation et des analyses ; puis `session`, `settings`, `jobs`, `analyses`, `structure`, pour chaque vidéo `frames_window(All, 0, 64)`, `frames_window(Rap, 0, 64)`, `nav_targets(All, 0)`, `nav_targets(All, 10)`, `request_frame(image 0, 640×360)` et son `Event::Frame`, `syntax_frame` et `frame_data` des images 0 et 1, `seq_stats`, `alignment(0)`, `tr_dashboard([])`, `tr_histogram("1.4", None, 64)`, `bitrate_stats(1000)`, `bitrate_series([], 64)`, `report_page(Start, 100)`, `report_counts`, `report_groups`, une requête en erreur (`frames_window` d'une vidéo inconnue). Les événements sont enregistrés fusionnés : états de session, une progression par tâche, fins de tâche.
  - **Déterminisme** (pré-vol F15) : chaque appel est rejoué jusqu'à sa valeur ; une réponse `Reply::Deferred` est résolue par `job_result` (attente par `Event::Job { Done }`) et **enregistrée comme `Reply::Ready`** avec sa valeur, quel qu'ait été le minutage ; les événements enregistrés sont les seuls états **finaux** (`Session` dans l'ordre, `Job` en état final, `Frame`, `AnalysisAvailable`), sans progression ni `ReportCounts` intermédiaire ; `IndexProgress` seulement à `complete == true`.
  - **Normalisation** : `SessionId` ⇒ 1 ; `JobId` renumérotés 1, 2, 3… dans l'ordre de première apparition dans le fichier ; `FileInfo.path` relatif (`ts_ref.ts`) ; clés d'objets dans l'ordre des champs Rust ; JSON indenté de 2 espaces, fin de ligne finale.
  - `contract/README.md` : rôle du dossier, commandes de régénération, règle d'après gel (ajouts seulement ; rupture ⇒ `API_VERSION + 1`, enregistrements régénérés, note dans 05).
  - `tests/contract.rs` : instantané des **noms** du contrat à la version 1 (`contract/v1-names.txt`, un nom de type, de champ ou de variante par ligne), créé à cette tâche.

- [ ] **Step 1 : Relecture du contrat** avant de le figer, écart par écart corrigé dans la tâche qui possède le type : aucun type interne dans une signature de `ma_engine::api` (`cargo doc -p ma-engine` ne cite aucune crate `ma_*` autre que `ma_engine` dans les signatures de `api`) ; chaque requête porte un `SessionId` et **chaque réponse aussi** (`Reply` ou `Answer` ; seules exceptions : `close`, `cancel_job`, `frame_pixels`, `syntax_bytes`) ; chaque méthode qui lit la base ou le fichier de façon non bornée rend un `Reply` ; chaque réponse de transport porte son `AnalysisRef` ; aucun champ `String` qui porterait un texte à traduire ; noms cohérents (`pres_idx`, `decode_idx`, `video`, `pid` partout).
- [ ] **Step 2 : Tests qui échouent** :
  - `recordings_deserialize_into_contract_types` (sans corpus) : chaque `calls[i]` de chaque fichier de `contract/recordings/` se désérialise dans les types Rust de sa méthode (table méthode → types de requête et de réponse) et se resérialise à l'identique ; `api_version == API_VERSION`.
  - `recording_of_the_reference_ts_is_fresh` (`ts_ref` ; corpus absent ⇒ message explicite, test non exécuté) : le scénario rejoué donne le fichier commité ; rejoué deux fois, dont une sous charge (fil de fond qui occupe un cœur), il donne deux fois le même fichier.
  - `recorded_replies_are_ready_and_name_session_1` : aucune réponse enregistrée n'est `Deferred` ; toute réponse porte `session == 1`.
  - `recordings_come_from_the_generated_corpus_only` : chaque `file` est un nom de `corpus/manifest.toml` sans `private`.
  - `recordings_are_small` : somme des tailles < 2 Mo.
  - `contract_only_grows` : chaque ligne de `contract/v1-names.txt` existe encore dans le contrat courant (un nom retiré ou renommé fait échouer, avec le message `rupture du contrat : voir contract/README.md`).
  - (`xtask`) `mock_record_command_is_parsed` ; `mock_check_fails_on_a_difference`.
- [ ] **Step 3 : Vérifier l'échec** — Run: `cargo nextest run -p ma-engine -p xtask` ; Expected : FAIL.
- [ ] **Step 4 : Implémenter** ; `cargo xtask mock record` ; relire à la main `ts_ref.json` (structure attendue, aucune valeur absurde).
- [ ] **Step 5 : PASS** — Run: `cargo nextest run -p ma-engine -p xtask --all-features && cargo xtask mock record --check` ; Expected : PASS, aucun écart.
- [ ] **Step 6 : Commit** : `feat(contrat): gel du contrat de l'interface à la version 1, enregistrements du mock tirés du corpus généré (cargo xtask mock record), garde « ajouts seulement »`.
- [ ] **Step 7 : Point de passage** — signaler au porteur que M6 peut démarrer sur `contract/engine-api.ts` et `contract/recordings/` ; noter dans le registre d'exécution le commit du gel.

---

### Task 19 : Export du rapport — CSV machine et texte lisible (RPT.EXPORT.01)

**Files:**
- Create: `crates/ma-engine/src/export/{mod.rs,csv.rs,text.rs,atomic.rs}`, `crates/ma-engine/src/api/export.rs`, `crates/ma-engine/tests/export.rs`
- Modify: `crates/ma-engine/src/{engine.rs,messages.rs,api/ts.rs}`, `locales/{fr,en}/engine.ftl`, `contract/{engine-api.ts,recordings/*.json}` (ajouts), `.config/nextest.toml`

**Interfaces:**
- Consumes : `Store::messages` (curseur `After`), `Renderer` et `Locale` (Tâche 17), `Scheduler::submit` (Tâche 10), `test_media` (Tâche 11, injection de messages).
- Produces :

```rust
pub enum ExportFormat { Csv, Text }
pub struct ReportExport { pub path: String, pub format: ExportFormat, pub filter: ReportFilter, /** Texte : langue ; `None` : celle des réglages. */ pub lang: Option<Locale> }
impl Engine { /** Tâche de fond `Export` ; rend sans attendre ; `job_result` de la tâche finie : `JobResult::Unit`. */
              pub fn export_report(&self, session: SessionId, req: ReportExport) -> Result<Answer<JobId>, ApiError>; }
pub const EXPORT_PAGE: u32 = 4_096;
pub(crate) struct AtomicFile { /* fichier temporaire `.<nom>.<pid>.<n>.part` du dossier cible */ }
impl AtomicFile { pub fn create(path: &Path) -> Result<AtomicFile, ApiError>; pub fn writer(&mut self) -> &mut impl Write;
                  /** `fsync` puis `rename` sur `path`. */ pub fn commit(self) -> Result<(), ApiError>; }       // `Drop` sans `commit` : temporaire supprimé
```

- **CSV** (identique en toute langue) : UTF-8 sans BOM, séparateur `,`, fin de ligne `\n`, champ entre guillemets s'il contient `,`, `"` ou un saut de ligne (guillemet doublé). Ligne d'en-tête fixe, puis une ligne par message :

  `seq,run,severity,family,sub_family,video,frame,position,pid,packet,program,arrival_s,id,params`

  `severity` ∈ `error`, `warning`, `info` ; `family` ∈ `file`, `transport`, `video`, `decode`, `tr101290`, `syntax` ; `frame` = `decode_idx` ; champs absents vides ; `arrival_s` = ticks / 27 000 000 avec 9 décimales et point décimal ; `params` = `nom=valeur` séparés par `;`, noms triés. Aucune date n'est écrite dans ce fichier.
- **Texte** : en-tête de 4 lignes rendues par Fluent (`export-report-title` (`file`), `export-report-date` (`date`, ISO 8601 UTC), `export-report-filter`, `export-report-counts` (`errors`, `warnings`, `infos`)), une ligne vide, puis par message : `<Type>\t<Famille>\t<Sous-famille>\t<Image ou —>\t<Position ou —>\t<Description rendue>`. Clés ajoutées : `export-col-*` (six colonnes), `export-severity-*` (trois), `export-family-*` (six).
- **Exécution** : pages de `EXPORT_PAGE` par curseur `seq` ; `cancel` consulté à chaque page ; progression = lignes écrites / `total` relevé au début. Erreurs : `ApiError::Io { kind }` (`NotFound` pour un dossier absent, `AccessDenied`, `Other`).

- [ ] **Step 1 : Tests qui échouent** :
  - `#[covers("RPT.EXPORT.01")] csv_has_one_line_per_filtered_message_in_any_language` (`tr_cc`, filtre `severities = [Error]`) : nombre de lignes de données = `report_counts(filter).errors` ; fichiers produits avec la langue `Fr` puis `En` **identiques octet pour octet** ; l'en-tête est la ligne fixe ; toute valeur de `arrival_s` contient un `.` et aucune `,`.
  - `#[covers("RPT.EXPORT.01")] text_export_follows_the_language` : le même export en `Fr` contient la description française de `ts-cc-gap` rendue avec ses paramètres (« Rupture du compteur de continuité sur le PID 257 : … »), en `En` la description anglaise ; la 2e ligne porte une date au format `AAAA-MM-JJTHH:MM:SSZ`.
  - `csv_escapes_special_characters` : paramètre `Text` contenant `a,"b"\nc` ⇒ champ `"a,""b""` + saut de ligne + `c"`, relu par un lecteur CSV de test en une seule valeur.
  - `failed_or_cancelled_export_leaves_the_path_untouched` (Review Focus 3) : dossier absent ⇒ tâche `Failed` (`Io { NotFound }`), rien de créé ; dossier en lecture seule ⇒ `Failed` (`Io { AccessDenied }`) ; chemin déjà occupé par un fichier « ancien » et export annulé à mi-course ⇒ `Cancelled`, le fichier contient toujours « ancien », aucun `.part` dans le dossier ; export réussi sur un chemin occupé ⇒ fichier remplacé en entier.
  - Messages synthétiques des deux tests suivants : écrits dans la base de la session par `test_media(s).store().message_sink()` (puis `flush`), sourdine désactivée (`report.mute_after = 0`).
  - `export_is_cancellable_under_500ms` (600 000 messages synthétiques) : `cancel_job` ⇒ `Cancelled` en moins de 500 ms.
  - `export_memory_is_bounded` (5 000 000 de messages synthétiques, groupe `serial-timing`, profil dev) : `VmHWM` du processus croît de moins de **64 Mio** pendant l'export CSV ; nombre de lignes du fichier = 5 000 001.
  - `export_progress_reaches_one` : dernier `Event::Job` avant `Done` avec `progress >= 0.99`.
  - `catalog_is_complete` (clés `export-*`).
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-engine export` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter** ; régénérer le contrat (ajouts) ; `contract_only_grows` reste vert.
- [ ] **Step 4 : PASS** — Run: `cargo nextest run -p ma-engine && cargo xtask mock record --check` ; Expected : PASS.
- [ ] **Step 5 : Commit** : `feat(ma-engine): export du rapport filtré en CSV machine et en texte lisible (Fluent), tâche de fond annulable à mémoire bornée, sans fichier partiel`.

---

### Task 20 : Export du contenu de la vue courante

**Files:**
- Create: `crates/ma-engine/src/export/views.rs`
- Modify: `crates/ma-engine/src/{engine.rs,api/export.rs,api/ts.rs,messages.rs}`, `crates/ma-engine/tests/export.rs`, `locales/{fr,en}/engine.ftl`, `contract/engine-api.ts`

**Interfaces:**
- Consumes : `AtomicFile`, `Renderer`, `Locale` (Tâches 17, 19) ; requêtes des Tâches 12, 15, 16 ; `TestHooks` (Tâche 11).
- Produces :

```rust
pub enum ViewExport { Structure, SyntaxTree { video: u32, decode_idx: u32 }, FrameData { video: u32, decode_idx: u32 },
                      TrSummary { pids: Vec<u16> }, Bitrates { window_ms: u32 } }
pub struct ViewExportRequest { pub path: String, pub format: ExportFormat, pub view: ViewExport, pub lang: Option<Locale> }
impl Engine { pub fn export_view(&self, session: SessionId, req: ViewExportRequest) -> Result<Answer<JobId>, ApiError>; }
```

- **Colonnes CSV** (en-tête fixe, mêmes règles d'écriture qu'en Tâche 19) :

| Vue | Colonnes |
|---|---|
| `Structure` | `depth,id,kind,pid,program,stream_type,codec,state,errors,warnings` |
| `SyntaxTree` | `tree,unit,depth,name,index,bit_offset,bit_len,value,interp,fault_id,fault_clause` (`tree` ∈ `active`, `picture`) |
| `FrameData` | `scope,key,value` (`scope` ∈ `sequence`, `picture` ; `key` = nom du champ du contrat) |
| `TrSummary` | `indicator,pid,program,state,checks,total,first_packet,first_offset,last_packet,last_offset` |
| `Bitrates` | `pid,packets,share,mean_bps,min_bps,max_bps` (première ligne `pid` vide : multiplex) |

- **Texte** : mêmes données, une ligne par ligne CSV, valeurs alignées par tabulations, en-têtes et valeurs d'énumération rendus par Fluent (`export-view-*`), arbre indenté de 2 espaces par niveau ; les noms d'éléments de norme ne sont pas traduits.
- Les nombres décimaux (`share`, `*_bps`) ont un point décimal dans les deux formats CSV ; le texte suit la langue (virgule en français).

- [ ] **Step 1 : Tests qui échouent** :
  - `#[covers("RPT.EXPORT.01")] view_exports_are_language_independent_in_csv` : pour chacune des cinq vues (`tr_cc` ; `SyntaxTree` et `FrameData` sur l'image 0), le CSV produit en `Fr` et en `En` est identique octet pour octet, et son en-tête est celui du tableau.
  - `structure_export_matches_the_tree` : autant de lignes que de nœuds de `structure()`, `depth` cohérent, `state` ∈ `error`, `warning`, `ok`, `pending`.
  - `syntax_export_lists_every_node_with_its_fault` (`syn_sps_reserved`) : la ligne de `reserved_zero_2bits` porte `fault_id = syn-h264-sps-reserved-zero` et `fault_clause = H.264 §7.4.2.1.1` ; le nombre de lignes égale le nombre de nœuds de `syntax_frame`.
  - `tr_summary_export_matches_the_dashboard` : `total` de la ligne 1.4 = celui de `tr_dashboard`.
  - `bitrate_export_uses_a_decimal_point` : `share` s'écrit `0.` suivi de chiffres dans le CSV, et avec une virgule dans le texte français.
  - `view_export_of_an_uncommitted_frame_fails_typed` (`commit_delay = 2 s` par `TestHooks::store_options`) : `SyntaxTree` sur une entrée non validée ⇒ tâche `Failed` (`NotReady { NotCommitted }`), aucun fichier.
  - `text_view_export_is_readable_in_both_languages` : en-têtes français puis anglais, différents ; `catalog_is_complete`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-engine export` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter** ; régénérer le contrat (ajouts).
- [ ] **Step 4 : PASS** — Run: `cargo nextest run -p ma-engine` ; Expected : PASS.
- [ ] **Step 5 : Commit** : `feat(ma-engine): export CSV et texte du contenu de la vue courante (structure, arbre syntaxique, données Séquence et Image, résumé TR 101 290, débits)`.

---

### Task 21 : Mesures — `docs/11-mesures-m5.md`

**Files:**
- Create: `crates/ma-engine/examples/session_bench.rs`, `docs/11-mesures-m5.md`
- Modify: `crates/ma-tr101290/examples/tr_bench.rs` (sonde sur la voie `Query`), `crates/ma-store/examples/report_bench.rs` (page par rang), `crates/ma-open/examples/syntax_bench.rs` (`--cold`)

**Interfaces:**
- Consumes : tout le moteur ; `uhd_big`, `mpts_long`.
- Produces : `session_bench --file <f> --mode auto|sw --view fit:1920x1080 --analysis auto|never|loop --cancel <kind>:<ms> --export <n> --json <out>` : même scénario que `engine_bench` (1re image, fin de l'indexation, 100 sauts, 200 pas avant, 200 pas arrière ; le 1er pas de chaque sens à part), **passé par `Engine`** (`open`, `request_frame`, puis `wait_frame` rappelé tant que sa valeur est `None` : chaque appel attend au plus `QUERY_BUDGET`, et la durée mesurée va de `request_frame` à la réception du descripteur). `loop` relance les analyses dès qu'elles finissent, pendant tous les scénarios. Champs JSON : ceux d'`engine_bench`, plus `api_overhead_us` (p50, p99 d'une requête en mémoire), `events_pending_max`, `cancel_ms` par genre, `export_ms`, `export_vm_hwm_kb`.

- [ ] **Step 1 : Binaires** — construire avant toute série, sans compilation pendant une série : `cargo build --release -p ma-engine --example session_bench --features ma-ffmpeg/ffmpeg6`, `-p ma-ffmpeg --example engine_bench`, `-p ma-ts --example index_bench`, `-p ma-tr101290 --example tr_bench`, `-p ma-store --example report_bench`, `-p ma-open --example syntax_bench`. `MA_WORK_DIR=target/work` ; charge sur 1 min < 1,5 avant chaque exécution ; `uptime` et `top` dans `target/bench/m5/machine.log`.
- [ ] **Step 2 : D8 en VA-API (critère de fin)** — `uhd_big`, `--mode auto`, séries appariées `loop, never, never, loop, loop, never` (3 exécutions de chaque). Pour chaque mesure de 09 §2 (saut p95, pas avant p90 et p99, pas arrière p90 et p99, pas de plus de 15 ms dans chaque sens) : médiane `loop` / médiane `never` ≤ **1,10**, ou au plus un pas lent de plus. **Si une mesure dépasse** : ne pas clore M5 ; profiler, ajuster la règle de D4 ou D5 (par exemple étendre la barrière au mode matériel pendant un saut), remesurer, consigner.
- [ ] **Step 3 : Logiciel (publié, non bloquant)** — même série en `--mode sw`. Rapports comparés à ceux de 09 §2.2 (pas avant p90 ×1,24, p99 ×1,26, pas lents ×10) : l'effet de la barrière est chiffré ; un rapport encore au-dessus de 1,10 est inscrit dans 05 pour M6 (e2e).
- [ ] **Step 4 : Régression ×1,10 des bancs passés par le moteur** — sur `uhd_big` et `mpts_long`, 5 exécutions alternées : `session_bench --analysis never` contre `engine_bench --progressive --analysis off` (mêmes mode et vue) pour la 1re image, le saut p95, les pas p90 et p99 et les pas lents ; `index_ms` de `session_bench` contre `index_bench --syntax index` (effet du défaut `IndexOnly` et de la 3e connexion). Chaque rapport ≤ 1,10 ; `vm_hwm_kb` < 200 Mo pendant l'indexation de `uhd_big` (PERF.INDEX.02).
- [ ] **Step 5 : Coût de l'ordonnanceur** — `api_overhead_us` sur 100 000 `nav_targets` et 10 000 `report_counts` (session au repos, puis pendant une analyse) ; `events_pending_max` pendant une indexation et une analyse complètes, avec un lecteur à 10 Hz, puis sans lecteur.
- [ ] **Step 6 : Annulation** — `--cancel index:1000`, `transport:1000`, `syntax:1000`, `export:1000` sur `uhd_big` et `mpts_long`, 3 exécutions : délai jusqu'à l'événement `Cancelled` < **500 ms** dans chaque cas ; résultats partiels comptés après l'annulation.
- [ ] **Step 7 : Rapport à 5 M de messages** — `report_bench --messages 5000000` : page du début, du milieu **par rang**, de la fin ; page du milieu sous un filtre de gravité qui garde 2,5 M de lignes (`OFFSET`, limite de D9) ; compteurs, groupes ; taille de la base avec l'index `messages_frame` et les marques, contre 09 §3.4. Puis `session_bench --export 5000000` : durée de l'export CSV et texte, `VmHWM` ajouté, taille des fichiers.
- [ ] **Step 8 : Connexion des analyses** — `tr_bench --reanalyze --nav-probe` et `--reanalyze` seul sur `mpts_long` et `uhd_big` (3 exécutions) : le facteur de ralentissement par la sonde, contre 6,6 en 09 §3.2 ; l'hypothèse de 09 est confirmée ou infirmée par le chiffre.
- [ ] **Step 9 : Contrôle de syntaxe à froid** — `syntax_bench --cold` (cache de pages du fichier vidé avant chaque exécution par `dd if=<f> iflag=nocache count=0`) sur `uhd_big` (1 piste) et `mpts_long` (plusieurs pistes) : durée du contrôle à froid et à chaud, rapportée à l'indexation à froid. Si le montage NFS de 07 §2 est disponible, même mesure dessus ; sinon la mesure NFS est réinscrite (Tâche 22).
- [ ] **Step 10 : Rédiger `11-mesures-m5.md`** sur le modèle de 09 et 10 : verdict ; §1 D8 en VA-API ; §2 logiciel et barrière ; §3 régression des bancs ; §4 ordonnanceur et événements ; §5 annulation ; §6 rapport (rang, export, mémoire, disque) ; §7 connexion des analyses ; §8 contrôle à froid ; §9 limites (D9 sous filtre, D13, D14, fenêtre du dossier de travail, réglages appliqués à l'ouverture suivante) ; §10 décisions prises pendant l'exécution ; §11 machine, séries et fichiers bruts (`target/bench/m5/`).
- [ ] **Step 11 : Commit** : `docs: mesures de M5 (D8 pendant les analyses automatiques, régression des bancs passés par le moteur, annulation, rapport et export à 5 M de messages, connexion des analyses, contrôle à froid)`.

---

### Task 22 : Statuts des exigences, feuille de route, gardes

**Files:**
- Modify: `requirements/mvp/{rapport,structure,navigation,reglages,performance}.yaml`, `docs/05-feuille-de-route-mvp.md`

- [ ] **Step 1 : Statuts** (D11) — `SET.PERSIST.01` : `implemented`. Les huit autres exigences de la spec §8 restent `validated`. Aucune description ni critère modifié.
- [ ] **Step 2 : `05-feuille-de-route-mvp.md`** :
  - État : `| **M5** | Implémenté (branche mvp/m5-moteur-applicatif) ; mesures dans 11-mesures-m5.md ; contrat de l'interface figé à la version 1 (contract/), commit <gel>. |` ; la ligne « M5 à M7 » devient « M6 et M7 ».
  - **Barrer**, avec le renvoi à la tâche (table « Reports de 05 → tâches » de ce plan), chaque ligne « M5 » et la partie M5 de chaque ligne « M5/M6 » des sections Reports de M2a, de M4, de M3, de M2b vers M5, et la ligne « Événements du `Navigator` et du `FrameService` non bornés » de la dette hors jalons.
  - **Réinscrire** dans une nouvelle section « Reports de M5 », chacun avec sa raison et son jalon :
    - **M6** : navigation en décodage logiciel pendant une analyse, à remesurer en e2e (PERF.JOB.01 ; chiffres de 11 §2) ;
    - **M6** : proposer le lancement des analyses quand `AnalysisAvailable` arrive (le moteur ne lance pas en logiciel) ;
    - **M6** : transport des pixels (`frame://`) à partir de `frame_pixels`, et `syntax_bytes` ;
    - **M6** : RPT.TABLE.01, nombre de messages de `ts_ref` relevé en Tâche 17, si ce n'est pas 12 ;
    - **M7** : contrôle de syntaxe à froid sur NFS avec plusieurs programmes, si l'étape 9 de la Tâche 21 n'a pas eu de montage NFS ;
    - **Après le MVP** : rang d'une ligne du rapport sous un filtre de gravité, de famille ou de PID (D9 : `OFFSET` sur l'ensemble filtré), avec le chiffre de 11 §6 ;
    - **Après le MVP** : fenêtre entre la vérification du dossier de travail et l'ouverture de la base par SQLite (Tâche 3) ;
    - **M8** : `report.mute_after` appliqué à l'ouverture suivante seulement ;
    - tout écart constaté pendant l'exécution et non corrigé, et toute mesure de la Tâche 21 hors seuil qui ne bloque pas M5.
  - Les lignes de 05 non rattachées à M5 restent telles quelles (M6, M7, M8 à M11, après le MVP, outillage).
- [ ] **Step 3 : Garde de traçabilité** — Run: `cargo xtask trace` ; Expected : verte ; dans `target/trace/matrix.md`, SET.PERSIST.01 ✓, et RPT.EXPORT.01, RPT.TABLE.01, STRUCT.TREE.07, NAV.BTN.01, NAV.MODE.01, SET.VIDEO.01, STRUCT.OPEN.05, PERF.JOB.01 couvertes au niveau `unit`.
- [ ] **Step 4 : CI locale** — Run: `cargo xtask ci` ; Expected : vert ; couverture ≥ 90 % pour `ma-engine` et chaque crate touchée ; `cargo xtask mock record --check` sans écart ; `contract_ts_is_fresh` et `contract_only_grows` verts.
- [ ] **Step 5 : Commit** : `docs: fin de M5 (statuts des exigences, feuille de route : reports traités barrés, reports de M5 inscrits, contrat figé)`.
