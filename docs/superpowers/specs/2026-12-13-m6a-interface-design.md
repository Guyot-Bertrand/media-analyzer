# M6a — Interface sur le vrai moteur, hors Tauri

> Document de conception issu de l'échange avec le porteur du projet du 2026-12-13. Il détaille la première moitié de la ligne M6 de `05-feuille-de-route-mvp.md`.
> Entrées : `02-stack-technique.md` (§2, §4, §5), `03-brief-design.md`, `docs/design/HANDOFF.md`, les maquettes `docs/design/maquettes/*.dc.html` et `tokens.css`, `contract/engine-api.ts` et `contract/README.md` (contrat gelé en v1), `requirements/mvp/*.yaml` (exigences de niveau `ui`), les lignes « M6 » de 05, `tools/transport-bench` (banc Tauri et WebGL2 de M1), la spec de M5.

## 1. Intention

Le moteur (M1 à M5) est terminé et répond par une API unique, `ma-engine`, dont le contrat TypeScript est gelé en v1. Il n'y a encore aucun écran.

M6a construit **toute l'interface du MVP**, d'après les maquettes. Le point de passage n° 3 (fin de M6, 05) est une revue de l'interface par le porteur. **Ce qu'il veut juger : le comportement de l'outil sur des données vraies** (2026-12-13), pas seulement son aspect. L'interface tourne donc, pour le développement et pour la revue, **sur le vrai moteur**, à travers un **pont local** : un petit serveur sur la machine, appelé par l'interface ouverte dans un navigateur. Tout ce que la revue montre, le moteur l'a produit, sur n'importe quel fichier (gros fichiers, VA-API, vraies progressions, vrais exports).

M6b ajoutera la coque Tauri, qui remplace le navigateur et le serveur sans toucher aux composants.

## 2. Décisions du porteur (2026-12-13)

1. **M6 en deux sous-plans** (option A) : M6a, tout l'écran et sa revue ; M6b, la coque Tauri et le branchement de livraison.
2. **Critère de la revue** : le comportement de l'outil sur des données vraies.
3. **Pont local vers le vrai moteur** plutôt qu'un mock enregistré pour le développement et la revue (le relecteur de la première version a montré qu'un mock enregistré ne pouvait servir ni les paramètres libres — zoom, région, recherche, filtres, fenêtres de débit — ni les états de progression, sans inventer des données). Le point de passage n° 3 devient « revue de l'interface sur le vrai moteur ».
4. Le porteur laisse le reste du « comment » au constructeur (« enchaîne ») : les choix marqués **[choix du rédacteur]** sont à corriger par le porteur à la lecture.

## 3. Objectifs

### 3.1 L'application

- Une application web **React + TypeScript strict + Vite** dans `app/` à la racine du dépôt, hors du workspace Cargo (comme `tools/transport-bench`). Pile de 02 §4 : Zustand (état), `react-resizable-panels` (panneaux), WebGL2 (image), Fluent (`@fluent/bundle`, `@fluent/react`), IBM Plex Sans et Mono embarquées localement.
- Les composants des maquettes (HANDOFF §2), réécrits en React : `AppShell`, `TitleBar`, `StructureTree`, `ThumbnailBar`, `VideoView`, `SyntaxView`, `TransportView`, `BitrateView`, `DataPanel`, `ReportTable`, `StatusBar`, `WelcomeScreen`, `SettingsDialog`, plus `Led`, `Tooltip` et les états transverses (`Etats.dc.html`). Fidélité aux maquettes : mise en page, cotes, couleurs (`tokens.css`, aucun hex en dur), libellés, infobulles, comportements de HANDOFF §4 (image courante globale, raccourcis clavier, panneaux redimensionnables et masquables, listes virtualisées, i18n à chaud). Les données d'exemple des maquettes ne servent pas de fixtures de l'application ; elles restent la référence visuelle.
- Les écrans s'alimentent **uniquement par le contrat** (`contract/engine-api.ts`, importé tel quel, jamais recopié) : méthodes de `EngineMethods`, octets de `EngineByteMethods`, événements, `Reply` prêtes ou différées (`job_result`), erreurs `ApiError`, bornes. Les textes des messages du moteur (`MsgRef`) se traduisent par les catalogues `.ftl` de `locales/`, partagés avec le moteur (02 §4.3).
- Aucune logique d'analyse dans l'interface (02 §2) : elle présente ce que le moteur répond.

### 3.2 La couche `api`

- Une interface TypeScript unique vers le moteur (02 §4.1) : appel d'une méthode (requête → `Reply` ou `ApiError`), abonnement aux événements, lecture des octets (pixels, octets d'une AU). Toute l'application passe par elle, et elle gère pour toutes les implémentations ce qui est propre au contrat : réponses différées résolues par `job_result`, `resync` (relire l'état), sessions fermées, annulation (`cancel_job`).
- Implémentations :
  - **pont local** (M6a) : développement, revue, tests Playwright sur le corpus ;
  - **mock d'enregistrements** (M6a) : rejoue `contract/recordings/*.json` pour les tests rapides de la couche et des écrans, sans moteur ; une requête absente de l'enregistrement rend une erreur explicite du mock, jamais une valeur inventée ;
  - **Tauri** (M6b).

### 3.3 Le pont local

- Côté Rust, un **répartiteur unique** : nom de méthode et requête JSON → appel de `Engine` → réponse JSON ; flux des événements ; méthodes d'octets. Il est écrit une fois et **sera réutilisé par l'adaptateur Tauri de M6b** (une commande générique `engine(method, request)`, un événement par message, `frame://` pour les octets). Il ne contient aucune logique métier ; s'il peut être tiré de la table `EngineMethods` (génération ou macro), c'est préférable à une liste écrite à la main **[choix du rédacteur]**.
- Un **binaire de développement** (par exemple `cargo xtask ui serve`, ou un binaire d'une crate dédiée) qui tient un `Engine`, sert l'application construite (ou fait proxy du serveur Vite), et expose le répartiteur : une connexion WebSocket pour les appels et les événements, des URL HTTP binaires pour les octets, de même forme que les futures URL `frame://` (02 §4.1) pour que M6b ne change que le schéma.
- **Sécurité** : le pont peut ouvrir n'importe quel fichier et écrire les exports ; il n'écoute que sur `127.0.0.1`, avec un jeton aléatoire tiré au lancement et donné à l'URL ouverte, et refuse toute autre origine. Un seul client à la fois.
- Ce que le navigateur ne sait pas faire sans Tauri **[choix du rédacteur]** : le dialogue d'ouverture et le choix du fichier d'export se font par **saisie d'un chemin** (avec les fichiers récents et l'autocomplétion du dossier si le pont la fournit simplement) ; le glisser-déposer d'un fichier et les dialogues natifs arrivent en M6b.
- Les performances (règle des 100 ms, 02 §3.5) ne se mesurent pas à travers le pont : elles se mesurent en M6b, dans Tauri.

### 3.4 L'image

- Rendu **WebGL2** des planes YUV (8 et 10 bits), repris et généralisé du banc de M1 (`tools/transport-bench/src/gl.ts`) : bascule Y/U/V, zoom au plus proche voisin et ajustement, valeurs sous le curseur, grilles de slices et de tiles, overlays futurs visibles mais désactivés, états (chargement, non décodable). Le même code sert en M6b ; seul l'acheminement des octets change.
- Le repli « rendu côté Rust » (02 §4) n'est pas à faire en M6a.

### 3.5 Préférences propres à l'interface

Certaines exigences demandent des données que le contrat v1 ne porte pas **[choix du rédacteur]** :

- **Tenues par l'interface** (stockage local du navigateur en M6a, stockage de la coque Tauri en M6b) : fichiers récents (UI.WELCOME.01), densité des tableaux et thème « système » (SET.DISPLAY.01), disposition des panneaux.
- **Ajoutées au contrat** si elles relèvent du moteur (règle d'après gel : ajouts seulement, enregistrements régénérés) : par exemple dossier des journaux, dossier de travail en lecture seule, format d'export par défaut (SET.LOG.01), cause de `lifecycle-search-rebuild-failed`, distinction des échecs de `CleanupReport`.
- L'« indicateur d'index en cache » de UI.WELCOME.01 n'a plus d'objet depuis M2b (l'index est une base temporaire, supprimée à la fermeture) : proposition de reformulation au porteur (§3.7).

### 3.6 Exigences visées et tests

- Les **70 exigences de niveau `ui`** de `requirements/mvp/` sont implémentées et couvertes au niveau `ui`, reliées à la matrice de traçabilité par le helper `covers("…")` (02 §5) :
  - **Vitest** + Testing Library : composants isolés. Des **données synthétiques** y sont permises (fixtures nommées comme telles, dans `app/src/test/fixtures/`), y compris pour les cas que le corpus ne produit pas facilement ;
  - **Playwright** sur le **mock d'enregistrements** (rapide, sans moteur) et sur le **pont** avec le corpus généré (le comportement réel : progression, filtres, recherche, navigation, exports). Attente d'états, jamais de délais fixes.
- Cas que le corpus généré ne produit pas et que le pont doit pourtant montrer : rapport de plusieurs millions de messages (RPT.SCALE.01 : un fichier du corpus `--big` ou un fichier fabriqué par `xtask`, comme les bancs de M5), bascule GPU → logiciel (PERF.HW.01 : réglage `hw_decode`, et machine sans VA-API), fichier illisible ou au format non reconnu (fichiers fabriqués par le test). Ce que ni le pont ni un fichier fabriqué ne peut produire (par exemple `resync`, fichier distant inaccessible) est couvert par Vitest avec des fixtures synthétiques.
- Le niveau `e2e` de ces exigences reste à M7 ; le niveau `unit` est déjà couvert par le moteur.

### 3.7 Critères d'acceptation à rapporter au corpus

Plusieurs critères citent les données des maquettes ou un fichier de mesure (RPT.GROUP.01 « 3 erreurs CC sur 0x0101 », RPT.FILTER.01, NAV.BAR.02 « 64 % », NAV.THUMB.03 et DATA.TS.01 « TS de référence », RPT.TABLE.01 « 12 messages »). **[Choix du rédacteur]** Le constructeur les réécrit en termes de fichiers du corpus (`tr_cc`, `ts_ref`…), avec une note datée dans le YAML de l'exigence ; la liste de ces réécritures est montrée au porteur à la revue, qui les valide ou les corrige. Même chose pour la reformulation de UI.WELCOME.01 (§3.5).

### 3.8 Reports de 05 rattachés à M6, traités en M6a

- PTS du flux (`pts_raw`) affiché, jamais le PTS de l'index (R20).
- `AuSyntax::omitted` et arbre borné (`UnitTree::capped`, feuilles `not_detailed_data`) affichés ; deux fautes au même bit sur un nœud.
- `syn-trailing-bits` à double sens, code d'aspect « 1:1 » ambigu (SAR/DAR), noms de `nal_unit_type` H.264 en prose : trancher à l'affichage.
- PID hors programme rangé sous le premier programme de la PAT : montré au porteur à la revue.
- Proposer le lancement des analyses à l'arrivée de `AnalysisAvailable` (décodage logiciel, option C).
- L'état agrégé des nœuds ne suit pas la recherche plein texte : le dire à l'écran.
- `Structure.generation` comparée en égalité seulement.
- `AlignStatus::NearDiscontinuity { unaligned }` affiché « jusqu'à N unités ».
- `Viewport::normalized` : décider comment l'interface traite l'échelle bornée axe par axe.
- `CleanupReport::failed`, `lifecycle-search-rebuild-failed` sans cause, tâche `Failed` au lieu de `Cancelled` après une annulation : décider l'affichage ; ajout au contrat si le moteur doit changer.
- Réglages : collision d'extensions normalisées et extension vide (saisie des formats).
- `syntax_frame` qui échoue entièrement sur un offset de jeu illisible : dégrader en « offset inconnu » (ajout au contrat).
- `frame_at` relu pour chaque ligne du rapport : à traiter si la page du rapport, à travers le pont, le montre lent.
- Fichier « 4 slices, 8 tiles » décodable (IMG.GRID.01) et MPEG-2 à GOP ouvert (NAV.MODE.01) : à ajouter au corpus généré si un encodeur le permet, sinon à réinscrire avec la raison.
- RPT.TABLE.01 : voir §3.7.

## 4. Non-objectifs (M6b et M7)

- **M6b** : coque Tauri, implémentation Tauri de la couche `api` sur le répartiteur de M6a, protocole `frame://`, dialogues natifs et glisser-déposer, préférences dans la coque ; reports qui demandent des mesures dans l'application réelle : PERF.JOB.01 (navigation logicielle pendant une analyse), vignettes lointaines (~210 ms), coût de `session()` pendant l'indexation, `index_complete` sur le fil appelant, clone de `TsStructure`, agrégat de l'arbre sur `mpts_long`.
- **M7** : tests bout en bout WebdriverIO, comparaison visuelle automatisée aux maquettes, paquets.
- Onglets et overlays futurs : emplacements désactivés seulement (IMG.OVL.01, UI.TABS.01).

## 5. Anti-objectifs

- **Des données inventées montrées comme vraies** à la revue. Les fixtures synthétiques restent dans les tests de composants.
- **Une interface qui ne tient qu'au pont** : appels hors contrat, ou hypothèses que Tauri ne tiendra pas (le pont ne fait que transporter).
- **Une logique métier** dans l'interface ou dans le répartiteur.
- **Un pont ouvert au réseau** ou à une autre page du navigateur.
- Un écart visible aux maquettes non décidé : tout écart est noté et montré à la revue.

## 6. Approches

Comment l'interface obtient ses données pendant M6a :

1. **Rejouer les enregistrements du contrat et inventer le reste** : faux hors du scénario ; écartée.
2. **Jeux de données denses enregistrés par le vrai moteur** : ne sert ni les paramètres libres (zoom, région, recherche, filtres, fenêtres) ni les progressions sans inventer ; écartée après relecture.
3. **Pont local vers le vrai moteur** (retenue par le porteur) : tout est réel, sur n'importe quel fichier ; le répartiteur est celui de l'adaptateur Tauri de M6b ; coût propre : le petit serveur de développement et sa sécurité.

## 7. Contraintes

- Contrat gelé en v1 : il ne fait que grandir (`contract_only_grows`) ; `v1-names.txt` jamais régénéré ; un ajout régénère les enregistrements (`cargo xtask mock record`).
- `cargo xtask ci` reste la CI locale unique : M6a y ajoute les étapes de l'interface (installation, types, Vitest, Playwright sur le mock et sur le pont avec le corpus), après les tests Rust et avant la traçabilité. Node 24 (BUILD.md). Dépendances npm et nouvelles crates vérifiées (licences compatibles GPL-3 ; `cargo deny` côté Rust).
- Le moteur garde sa couverture (90 % par crate) ; le répartiteur et le serveur ont leurs tests Rust.
- Machine partagée : pas de mesure de performance en M6a ; aucun test dépendant du minutage.
- 1366 × 768 (UI.LAYOUT.03), thème sombre par défaut et clair, français par défaut et anglais complet, pseudo-localisation, termes normatifs non traduits.
- Le PDF du CMA 1820 n'est jamais commité.

## 8. Laissé au constructeur

- Découpage en tâches et ordre (HANDOFF §7 en propose un pour les composants).
- Emplacement du répartiteur et du serveur (crate dédiée, `ma-engine` derrière une feature, ou `xtask`), bibliothèque HTTP/WebSocket, forme exacte des messages du pont.
- Bibliothèques de virtualisation, de graphes et de tests, dans l'esprit de 02 §4.
- Commande documentée dans BUILD.md pour lancer l'application sur le pont (revue du porteur).
- Mise à jour de 05 (ligne M6 scindée en M6a/M6b, point de passage n° 3 renommé).
