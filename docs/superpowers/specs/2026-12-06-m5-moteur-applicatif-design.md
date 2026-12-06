# M5 — Moteur applicatif (`ma-engine`)

> Document de conception issu de l'échange avec le porteur du projet du 2026-12-06. Il détaille la ligne M5 de `05-feuille-de-route-mvp.md`.
> Entrées : `01-analyse-fonctionnelle.md`, `02-stack-technique.md` (§2, §3.1, §3.5, §3.6, §4, §5.3, §9), `03-brief-design.md`, `05-feuille-de-route-mvp.md` (toutes les lignes « M5 » et « M5/M6 » des sections de reports), `06` à `10` (mesures), `requirements/mvp/*.yaml`, code de M1 à M4 (`ma-decode`, `ma-open`, `ma-store`, `ma-tr101290`, `ma-ts`, `ma-es`, `ma-h264`, `ma-h265`, `ma-mpeg2v`).

## 1. Intention

Jusqu'à M4, chaque morceau du moteur marche seul. Les tests l'appellent directement : ouverture (`ma-open`), image (`ma-decode`), rapport (`ma-store`), TR 101 290 et débits (`ma-tr101290`), syntaxe (`SyntaxAccess`, `SyntaxAnalysis`). Il n'y a pas de façade commune, et rien n'ordonne les travaux de fond par rapport à la navigation. Plusieurs appels peuvent bloquer sans borne, et des erreurs restent en route sans atteindre l'appelant.

M5 donne à l'interface (M6) **un seul point d'entrée**, la crate `ma-engine`. Elle tient le fichier ouvert, ordonne les travaux, répond aux requêtes sans jamais figer l'appelant, remonte toutes les erreurs et produit les exports. M5 fixe aussi le **contrat** que l'interface appellera, pour que M6 puisse démarrer sur des données simulées. Le moteur reste indépendant de Tauri (02 §2) : la couche Tauri de M6 ne fera qu'envelopper l'API.

M5 solde enfin les reports rattachés à M5 dans 05. Beaucoup ont la même cause : l'absence d'ordonnanceur et d'API.

## 2. Décisions du porteur (2026-12-06)

1. **Vérification par les tests** : pas de binaire en ligne de commande en M5. Le résultat se juge sur les tests et les mesures.
2. **Approche 1** (§7) : une façade appelable de plusieurs fils en parallèle, un ordonnanceur de tâches à priorités et un canal d'événements unique.
3. **Lancement des analyses (option C)** : automatique à la fin de l'indexation **quand le décodage est matériel (VA-API)**, **à la demande en décodage logiciel**, où la navigation se dégrade pendant une analyse (D8 non atteint, 09 §2).

## 3. Objectifs

### 3.1 Session et cycle de vie

- `Engine` est l'objet unique du moteur, `Send + Sync`. Il tient l'espace de travail (`ma-store`), les réglages (§3.6) et **une session au plus**, celle du fichier courant. C'est le modèle de `Current` dans `ma-open` : ouvrir un fichier ferme le précédent.
- Chaque session porte un **identifiant** qui n'est jamais réutilisé. Toute requête et toute réponse le citent. Une requête faite sur une session fermée échoue de façon typée et ne rend jamais les données d'un autre fichier.
- L'ouverture est asynchrone et abandonnable : c'est `OpenTask`. Ses états sont `Idle` (rien d'ouvert, à créer : report M2b), `Opening`, `Ready` et `Failed`, puis `Closed`. Aucun appel de l'API n'attend sans borne la fin d'une ouverture (report M2b sur `OpenTask::take`).
- **Les erreurs du cycle de vie remontent toutes à l'appelant** (reports M2b), sous forme de messages identifiés :
  - le `CleanupReport` du nettoyage au démarrage ;
  - `Workspace::startup_messages` (`store-workdir-remote`…) ;
  - les échecs de suppression de `MediaFile::close` (`Store::remove_failures`) ;
  - le repli sur `/var/tmp`.
- La fermeture n'est jamais bloquante pour l'appelant : `Store::discard` interrompt la requête en cours (report M2b). Les tâches de la session sont annulées avant la suppression de la base, sans fenêtre où une tâche verrait une indexation annulée comme un échec (report M4 sur `close`).

### 3.2 Tâches et ordonnancement (PERF.JOB.01)

- Une **tâche** est un travail de fond du moteur : indexation, contrôles TR 101 290, débits, contrôle de syntaxe, génération de vignettes, export, et requêtes longues (§3.3). Chacune a un identifiant, un type, un état, une progression et un jeton d'annulation.
  - **États** : en attente, en cours, terminée, annulée, échouée.
  - **Progression** : une fraction, plus une étape quand elle a un sens.
- **Trois priorités**, de la plus haute à la plus basse :
  - **interactive** : image demandée, requêtes de l'écran ;
  - **proche** : préchargement, vignettes autour de l'image courante ;
  - **fond** : indexation, analyses, exports.

  **La navigation passe toujours avant les analyses** (02 §3.5). En décodage logiciel, l'ordonnanceur limite le nombre de fils de fond pendant qu'une navigation est en cours. C'est le report M3/M6 « navigation dégradée en logiciel pendant une analyse » (09 §2, D8).
- **Annulation** : toute tâche s'arrête en moins de **500 ms** après la demande. Ce qu'elle a déjà produit reste consultable : messages, tranches de débit, indicateurs évalués (PERF.JOB.01).
- **Lancement des analyses** (décision 3) : l'indexation démarre à l'ouverture. Les contrôles TR 101 290, les débits et le contrôle de syntaxe restent **hors de la passe d'indexation** (règle des 10 %, 09 §1 et 10 §1). Le moteur les **lance automatiquement à la fin de l'indexation quand le mode de décodage effectif est matériel**, en priorité de fond. **En décodage logiciel, ils restent à la demande** : le moteur signale qu'une analyse est disponible et ne la lance pas. Le mode qui compte est celui du `FrameService` de la piste ouverte (repli compris), pas le réglage. Un réglage permet de forcer « toujours à la demande » ou « toujours automatique ». Changer un réglage d'analyse relance l'analyse concernée (décision de M3).
- **D8** : en VA-API, D8 (×1,10, 09 §2) doit rester tenu pendant les analyses lancées automatiquement ; c'est un critère de fin de M5. En logiciel, l'ordonnanceur fait déjà céder les analyses à la navigation (fils limités), mais tenir D8 n'y bloque pas M5 : à remesurer en e2e en M6 (PERF.JOB.01).
- **Relance** : la nouvelle analyse devient courante dès son lancement (résultats progressifs, TS.TR.PARTIAL.01) ; l'ancienne est retirée. Une analyse annulée garde ses résultats partiels consultables.
- Les analyses ont leur **propre connexion** à la base, distincte de la connexion des requêtes. C'est le report M3 (facteur 6,6 sur `mpts_long`, 09 §3.2). Les fils de réanalyse remplacés ne s'accumulent pas, et l'attente de l'index ne sonde plus toutes les 2 ms (report M3, T12).

### 3.3 API de requêtes

Chaque requête rend une réponse ou une erreur typée. Elle est **bornée en durée**, ou bien **exécutée comme une tâche** annulable avec un résultat différé. Aucun appel ne bloque sans borne (reports M4 sur `data`, `stats` et `poc`). Les familles de requêtes :

- **Structure** : l'arbre fichier → programmes → pistes, avec, pour chaque nœud, un **état agrégé** (erreur, avertissement, OK, pas encore analysé) qui remonte les messages de ses descendants (STRUCT.TREE.07). La structure suit la SDT : un service retiré disparaît (report M2a). Les clés d'état périmées sont filtrées par le moteur, pas par l'interface (report M3/M6).
- **Images et navigation** :
  - liste des images d'une piste par fenêtre (vignettes : type, index de décodage et de présentation, unités de paramètres, position, paquet, PTS du flux ; NAV.THUMB) ;
  - **calcul de la cible** des boutons début, I précédente, précédente, suivante, I suivante et fin, avec l'indication que l'action est impossible (NAV.BTN.01) ;
  - modes **toutes / RAP / I** pour les vignettes et le pas (NAV.MODE.01) ;
  - « aller à l'image N » ;
  - progression de l'indexation (partie indexée, NAV.BAR.02).
- **Image décodée** : l'image N à une région visible et un facteur donnés, par le `FrameService` de M1, avec son mode de décodage (matériel ou logiciel) et ses événements. Les pixels ne passent pas en JSON : la réponse donne un **descripteur** (taille, format, plans) et l'accès aux octets. Le transport des octets vers l'interface relève de M6 (protocole `frame://` du banc de M1, 06 §2). Reports M2a à traiter :
  - `FrameError::Io` typé (`Truncated`, `Modified`, `Discarded`) ;
  - une autre vidéo du même fichier partage le cache de blocs (`other_video`) ;
  - la taille d'image suit la séquence (`SeqInfo`) et n'est plus figée à la 1re image ;
  - le sens du préchargement ne se déduit plus d'un saut arrière lointain ;
  - les événements du `Navigator` et du `FrameService` sont bornés (dette hors jalons).
- **Vignettes** : petites images décodées autour de l'image courante par **le même `FrameService`** (région réduite, réduction sur GPU quand elle existe ; pas de second décodeur), en priorité proche, annulées quand l'image courante s'éloigne.
- **Syntaxe** (sur `SyntaxAccess`) : arbre des paramètres actifs et des unités de l'image, données Séquence et Image, statistiques, grilles de slices et de tiles. Pas de résultat montrant un jeu de paramètres pas encore validé (report M4 sur les lignes `param_sets`).
- **Alignement** : les unités des autres pistes rattachées à l'image (fil rouge, 05).
- **Transport** : états et résumé TR 101 290 (indicateurs « en cours » tant qu'ils ne sont pas évalués, TS.TR.PARTIAL.01), histogramme, informations PCR, débits (statistiques et série bornée). La réponse dit quelle analyse elle reflète (report M3, T12 : `run()` rend l'analyse précédente juste après `analyze`).
- **Rapport** :
  - pages filtrées (type, famille, sous-famille, PID dont **« sans PID »**, recherche ; report M2b) ;
  - **pagination par rang** (`seq`) au lieu de l'OFFSET (report M3 : 65 à 90 ms au milieu de 5 M de messages) ;
  - groupes et compteurs **restreints aux analyses courantes** (report M3, T2) ;
  - messages à une position, pour aller du rapport à l'image (RPT.NAV.01, côté moteur) ;
  - les six colonnes de RPT.TABLE.01 : Type, Famille, Sous-famille, Image, Position, Description sous forme d'identifiant et de paramètres.
- **Erreurs de lecture typées** : `TsAuSource::read` et `EsAuSource::read` ne cachent plus une `StoreError` dans un `IoError::Os` (report M2b).

Les réponses ne contiennent **jamais de texte en dur** : identifiants de message et paramètres typés (02 §9). Seuls les exports produisent du texte, côté Rust (§3.5).

### 3.4 Événements

Un **canal unique**, de taille bornée, porte vers l'appelant :
- les changements d'état de la session et de l'ouverture ;
- la progression de l'indexation et des tâches (au moins une fois par seconde pendant une analyse, TS.TR.PARTIAL.01) ;
- les fins de tâche ;
- les changements des compteurs du rapport ;
- les messages du cycle de vie (§3.1) ;
- les événements de décodage.

Les progressions successives d'une même tâche se fusionnent quand l'appelant ne lit pas assez vite. Les événements qui ne se fusionnent pas (fins de tâche, erreurs) ne se perdent jamais. La mémoire du canal reste bornée même si personne ne lit.

### 3.5 Exports (RPT.EXPORT.01)

- **Rapport** : un export avec les filtres appliqués, en **CSV machine**, stable quelle que soit la langue (UTF-8, point décimal, ISO 8601, une ligne par message), et en **texte lisible** dans la langue choisie, rendu par Fluent côté Rust.
- **« Contenu de la vue courante »** : exports CSV et texte de la structure, de l'arbre syntaxique de l'image, des données Séquence/Image, du résumé TR 101 290 et des débits.
- Un export est une **tâche de fond** (progression, annulation). Il écrit dans un chemin donné par l'appelant, sans charger tout le rapport en mémoire : un fichier à 5 M de messages s'exporte à mémoire bornée. Un export annulé ou en échec ne laisse pas de fichier partiel à ce chemin.

### 3.6 Réglages (SET.PERSIST.01, SET.VIDEO.01, STRUCT.OPEN.05)

- Fichier TOML dans `~/.config/media-analyzer/` (respect de `XDG_CONFIG_HOME`), lu au démarrage et écrit à chaque modification, de façon atomique.
- Un fichier invalide produit un **avertissement** (message identifié) ; le moteur démarre avec les valeurs par défaut. Le fichier invalide est gardé à côté, sous un autre nom, au lieu d'être écrasé.
- Le moteur possède le **schéma complet** des réglages, typé et versionné, y compris ceux qui ne servent qu'à l'interface (langue, thème, affichage). Ceux du moteur s'appliquent sans redémarrage quand c'est possible :
  - décodage matériel (automatique ou désactivé) et nombre de GOP décodés lors d'un saut (SET.VIDEO.01) ;
  - réglages TR 101 290 (`TrConfig`, avec la validation qui lui manque, dont le plafond de `mean_rate_window`) ;
  - sourdine après N occurrences ;
  - lancement des analyses (§3.2) ;
  - **associations d'extension** (STRUCT.OPEN.05) : une extension inconnue rend « format à choisir » ; le choix est mémorisé, et le fichier suivant de même extension s'ouvre directement.

### 3.7 Contrat pour l'interface

- Les types de l'API (requêtes, réponses, événements, réglages, erreurs) sont définis dans `ma-engine`, sérialisables en JSON (`serde`). Ils sont distincts des types internes des crates, qui ne fuient pas dans le contrat.
- Les **types TypeScript sont générés** à partir de ces types Rust (`ts-rs` ou `specta`, au choix du concepteur) dans un fichier versionné. Un test échoue si ce fichier n'est pas à jour.
- Le contrat est **figé à mi-parcours** de M5, après les tâches qui définissent l'API. M6 peut alors démarrer sur le mock (05). Après le gel, seuls les **ajouts** sont permis (champs, variantes, requêtes) ; une rupture reste possible si elle est nécessaire, mais elle régénère le mock et se note dans le ledger et dans 05. Le rapport (pagination), le descripteur d'image, les résultats partiels et l'API de syntaxe (jeu redéfini entre deux champs, §3.8) sont posés **avant** le gel.
- **Jeux de données pour le mock** : le moteur enregistre ses vraies réponses (JSON) sur quelques fichiers du **corpus public généré** (dont `ts_ref`, `tr_cc` et un MPTS), jamais du corpus privé : les enregistrements sont commités. Ces enregistrements alimentent le mock de M6 (02 §4) et restent régénérables par une commande `xtask`.

### 3.8 Reports rattachés à M5

Chaque ligne « M5 » ou « M5/M6 » non barrée de 05 est **traitée en M5**, ou **réinscrite** dans 05 avec sa raison et son nouveau jalon (règle du porteur : rien ne doit être oublié). Celles qui ne sont pas citées plus haut :

- **M4** :
  - `stats` linéaire au premier appel (total tenu par l'index) ;
  - défaut `Full` des constructeurs, à aligner sur `IndexOnly` ;
  - contrôle de syntaxe qui relit le fichier une fois par piste vidéo, à mesurer à froid ;
  - `syn-events-lost` émis pour un ES brut ;
  - **jeu redéfini entre les deux champs d'une entrée** : corrigé en M5, avant le gel du contrat, puisqu'il change l'API de `au_syntax` et `au_data` (05, piste décrite).
- **M3** :
  - créneaux à octet de synchro faux sautés (une image perdue sur `tr_sync`) ;
  - sourdine d'un MPTS dépendante du minutage ;
  - API publiques sans appelant à revoir ou retirer (`first_program`, `generations`, `is_detached`, `reference_pid`, `TrConfig::to_text`, `TrConfig::enabled`, `TsIndex::pcrs`).
- **M2b** : repli `/var/tmp` non vérifié comme local, nettoyage des deux dossiers ; ancêtres du dossier de travail non vérifiés.

## 4. Non-objectifs

- La couche Tauri, les commandes, le mock TypeScript et tout l'écran (M6). Le transport des pixels vers l'interface (M6). Le rendu WebGL et la colorimétrie de l'affichage (IMG.VIEW.01, M6).
- Un binaire en ligne de commande (décision du porteur ; 02 le garde pour plus tard).
- Plusieurs fichiers ouverts en même temps.
- La persistance de l'index et du rapport entre sessions (PERF.INDEX.01, RPT.LOG.01 : LATER).
- De nouvelles analyses (PTS/DTS, buffers, loudness : M9), et la fenêtre de paquets autour d'un défaut (M10).
- Les mesures de bout en bout côté interface (M6, M7).

## 5. Anti-objectifs (échec même si « ça marche »)

- **Un appel qui fige l'appelant** : une requête ou une fermeture qui attend sans borne, ou une analyse qui fait attendre la navigation.
- **Une réponse d'un autre contexte affichée comme courante** : données d'un fichier fermé, ou image différente de celle demandée (anti-objectif « index ≠ image affichée » de 02).
- **Une erreur avalée** : un échec du cycle de vie, de lecture ou d'analyse qui n'atteint pas l'appelant.
- **Un contrat qui dérive** : types TypeScript qui ne correspondent plus aux types Rust, ou types internes exposés tels quels.
- **Du texte en dur** dans une réponse (hors exports).
- **Une régression mesurée** : temps d'indexation, image suivante ou précédente, saut (06 à 10), quand ils sont passés par le moteur. Seuil : la règle de D8 (chaque mesure au plus 1,10 fois sa valeur de référence, 09 §2), en plus des seuils des exigences PERF.
- **Une mémoire qui croît** avec la taille du rapport, le nombre d'événements non lus ou la durée du fichier.

## 6. Contraintes

- Rust stable, `#![forbid(unsafe_code)]` dans `ma-engine`, clippy `-D warnings`, couverture ≥ 90 % par crate, CI locale (`cargo xtask ci`).
- `ma-engine` ne dépend ni de Tauri ni d'une bibliothèque graphique (02 §2).
- Les calculs lourds tournent hors du fil appelant (`rayon` ou fils dédiés, 02 §3.5). Le dialogue passe par des canaux.
- Exigences en `implemented` seulement pour les niveaux couverts. La garde de traçabilité (`cargo xtask trace`) reste verte.
- Mesures consignées dans `docs/11-mesures-m5.md`, comme 06 à 10 : coût de l'ordonnanceur, navigation pendant indexation et analyses, annulation, pagination, export de 5 M de messages, et régression des bancs de M1 passés par le moteur.

## 7. Approches considérées

1. **Façade appelable de plusieurs fils, ordonnanceur à priorités, canal d'événements unique.** En M6, la couche Tauri ne fait qu'envelopper : une commande par méthode, un événement par message. Les reports sur l'annulation, l'ordonnancement et les erreurs remontées trouvent leur place naturelle. **Retenue par le porteur.**
2. **Moteur « acteur »** : un fil unique reçoit des commandes et renvoie des réponses. L'ordre est simple à raisonner, mais une requête lente bloque tout, navigation comprise, sauf à redistribuer le travail vers d'autres fils, ce qui revient à l'option 1 en plus compliqué.
3. **Contrat TypeScript d'abord**, moteur ensuite. M6 démarrerait plus tôt, mais avec un contrat deviné avant de connaître les contraintes réelles (annulation, résultats partiels, pagination).

## 8. Exigences touchées

- **Niveau unit couvert en M5** : RPT.EXPORT.01, RPT.TABLE.01, STRUCT.TREE.07, NAV.BTN.01, NAV.MODE.01, SET.PERSIST.01, SET.VIDEO.01, STRUCT.OPEN.05, PERF.JOB.01.
- **Données fournies pour le niveau ui de M6** : RPT.NAV.01, RPT.FILTER.01, NAV.BAR.02, TS.TR.PARTIAL.01, TS.TR.VIEW.01, NAV.THUMB.03, UI.STATUS.01.

## 9. Laissé au concepteur du plan

- La forme exacte de l'API : méthodes, types de requêtes et de réponses, regroupement par familles, nommage.
- L'ordonnanceur : implémentation (`rayon`, fils dédiés, files), nombre de fils par priorité, règle de limitation en logiciel. La règle doit tenir PERF.JOB.01 et le seuil D8 de 09.
- Ce qui reste dans `ma-open` et ce qui monte dans `ma-engine` ; le déplacement de `Current` et `OpenTask`.
- Le choix entre `ts-rs` et `specta`, l'emplacement du fichier TypeScript généré, et le format des enregistrements pour le mock.
- La politique de fusion des événements et la taille du canal.
- Le schéma des réglages et le nom du fichier.
- Le découpage en tâches. La pose du contrat se place tôt, pour que M6 puisse partir.

## 10. Choix du rédacteur (à vérifier par le porteur)

1. **Une session au plus**, comme `Current` aujourd'hui (§3.1).
2. **Tous les reports « M5 » traités en M5**, ou réinscrits nommément dans 05 avec leur raison (§3.8).
3. **Types TypeScript générés** depuis Rust, avec un test de fraîcheur. Contrat figé à mi-parcours (§3.7).
4. **Jeux de données du mock enregistrés depuis le vrai moteur** sur le corpus (§3.7).
5. **Le moteur possède le schéma complet des réglages**, y compris ceux de l'interface (§3.6).
6. **Pixels hors JSON** : un descripteur, plus un accès aux octets ; le transport relève de M6 (§3.3).
7. **Export** : tâche de fond, à mémoire bornée, sans fichier partiel laissé (§3.5).
8. **Gel du contrat** : ajouts seulement après le gel ; une rupture régénère le mock et se note (§3.7).
9. **Seuil de régression** des bancs passés par le moteur : règle ×1,10 de D8 (§5).
10. **Jeu redéfini entre deux champs** : corrigé en M5, avant le gel (§3.8).
11. **Vignettes** : même `FrameService`, petite région, priorité proche, annulables (§3.3).
12. **Relance d'une analyse** : la nouvelle est courante dès son lancement, l'ancienne retirée, une annulée garde ses résultats partiels (§3.2).
13. **Enregistrements du mock** : corpus public généré seulement, commités (§3.7).
