# Feuille de route du MVP

> Entrées : `01-analyse-fonctionnelle.md` (lot MVP, §6), `02-stack-technique.md`, `03-brief-design.md` + `design/`, `04-resultats-spike.md`.
> Le MVP est découpé en sous-plans. Chacun produit un logiciel testable et fait l'objet de son propre plan détaillé (`docs/superpowers/plans/`), rédigé quand vient son tour, à partir de ce que les précédents ont réellement produit.

## Rappel du périmètre MVP (« cœur TS »)

- Ouverture de TS (SPTS/MPTS) et d'ES bruts H.264/HEVC/MPEG-2.
- Arbre PAT/PMT/SDT, débits par PID, **TR 101 290 P1/P2**.
- Vignettes et navigation, image décodée (zoom, Y/U/V), grilles de slices et tiles.
- Data view Séquence/Image et Transport, arbre syntaxique, rapport, export texte/CSV.
- Fichiers de plusieurs Go (indexation progressive, à mémoire bornée), interface FR/EN.

## Sous-plans, dans l'ordre

| # | Sous-plan | Produit | Dépend de |
|---|---|---|---|
| **M0** | **Fondations** | Workspace Cargo, règles de qualité (lints, `cargo deny`, licence GPL-3), `BUILD.md` Ubuntu/Fedora, crate `ma-trace`, outil `cargo xtask trace` (matrice + garde), **référentiel d'exigences MVP** validé, CI locale + workflow | — |
| **M1** | **Transport d'image** (conditions du spike) | `ma-decode` : trait `Decoder`, FFmpeg/rsmpeg, VA-API avec détection réelle du mode et repli, **réduction sur GPU (VPP)**, région visible, **préchargement**, modèle de blocs générique (vide). Mesure : image suivante côté interface ≤ 100 ms p95, sans arrêt en arrière | M0 |
| **M2a** | **Socle moteur et démultiplexage TS** | `ma-core` (types partagés, horodatages, messages identifiés), `ma-bits` (lecteur de bits instrumenté), `ma-io` (lectures positionnelles, cache de blocs, lecture anticipée locale ou distante, troncature), `ma-es` (découpage des AU H.264/HEVC/MPEG-2), `ma-ts` (PSI/SI, PES, PCR, GOP ouverts / points de reprise, indexation progressive **en mémoire**, `TsAuSource`), corrections de `ma-ffmpeg` reportées de M1, fuzzing, mesures | M0 |
| **M2b** | **Espace de travail, alignement multi-pistes, registre de formats** | ma-store (base SQLite temporaire du fichier courant : détail de l'index, PCR, unités horodatées de chaque piste, messages du rapport ; verrou d'instance et nettoyage), trames audio (AAC ADTS/LATM, AC-3, E-AC-3, MPEG-1 Layer II), PES et sections de chaque PID de chaque programme alignés sur l'image, ma-open (ES bruts, registre de formats, ouverture hors du fil appelant), mesures dans 08 | M2a |
| **M3** | **TR 101 290 et débits** | ma-tr101290 (13 indicateurs P1/P2 aux seuils de la norme, réglables, sur la passe d'indexation ou en réanalyse annulable ; occurrences positionnées : paquet, octet, PID, programme, arrivée, image ; résumé hors sourdine), débits par PID (tranches de 100 ms en base), corpus à défauts injectés, oracle TSDuck, mesures dans 09 | M2b |
| **M4** | **Syntaxe vidéo** | `ma-h264`, `ma-h265`, `ma-mpeg2v` : arbres syntaxiques (mode rapide / détaillé), paramètres actifs, données Séquence/Image, grilles de slices/tiles | M2a |
| **M5** | **Moteur applicatif** | `ma-engine` : session, jobs annulables avec progression, API de requêtes (structure, images, syntaxe, rapport paginé, débits, TR 101 290), exports, intégration de M1 à M4 | M1, M3, M4 |
| **M6** | **Interface** | Application Tauri : couche `api` (Tauri + mock), i18n Fluent FR/EN, composants des maquettes (AppShell, TitleBar, StructureTree, ThumbnailBar, VideoView, SyntaxView, TransportView, BitrateView, DataPanel, ReportTable, StatusBar, Welcome, Settings), tests Vitest + Playwright (mock) | M0 (contrat `api`), M5 pour le branchement réel |
| **M7** | **Intégration et livraison** | Tests bout en bout WebdriverIO sur corpus, comparaison visuelle aux maquettes, paquets AppImage / .deb, garde de livraison (toutes les exigences MVP implémentées et couvertes) | tout |

**Parallélisation possible** : après M0, M1 et M2a sont indépendants. Après M2a, M2b, M3 et M4 aussi. M6 peut démarrer sur le mock dès que le contrat `api` est fixé, au début de M5.

## État

| # | État |
|---|---|
| **M0** | Terminé, fusionné ; référentiel d'exigences MVP validé (point de passage n° 1). |
| **M1** | Implémenté (branche `mvp/m1-transport-image`) ; mesures dans `06-mesures-m1.md`. Point de passage n° 2 franchi le 2026-10-31 : *go*, avec PERF.STEP.02 précisée (options 1 et 2 de `06` §5). |
| **M2a** | Implémenté (branche `mvp/m2-socle-ts`) ; mesures dans `07-mesures-m2a.md`. Mesures locales et NFS faites (07 §2) ; corpus privé restant à faire (07 §7). |
| **M2b** | Implémenté (branche `mvp/m2b-espace-de-travail`) ; mesures dans `08-mesures-m2b.md`. **D4 levée** : remesure du 2026-11-12, pas de régression en VA-API (le 1,25 du pas arrière p95 était un artefact du p95) ; logiciel non concluant, Tâche 13 maintenue (`08` §2.6). |
| **M3** | Implémenté (branche mvp/m3-tr101290-debits) ; mesures dans 09-mesures-m3.md ; lancement des contrôles et des débits : à la demande (09 §1). |
| **M4** | Implémenté (branche mvp/m4-syntaxe-video) ; mesures dans 10-mesures-m4.md ; contrôle de syntaxe : à la demande (10 §1). |
| M5 à M7 | À faire. |

## Reports de M2a vers les sous-plans suivants

Décidés à la revue finale de M2a (détail dans `07-mesures-m2a.md` §5, §6.5 et §6.6) :

- ~~**M2b** : base de travail SQLite temporaire (spec M2b) pour borner la mémoire de l'index, qui croît avec la durée et le nombre de programmes (entrées d'images et PCR de tous les programmes, environ 320 Mo par 24 h pour un SPTS à 25 i/s ; 07 §6.5).~~ Traité : table d'images de 13 à 14 octets par image en mémoire, détail et PCR en base (`08-mesures-m2b.md` §4).
- ~~**M2b** : ouvrir les fichiers hors du fil d'interface, avec un indicateur d'attente : un `open()` sur NFS peut bloquer environ 100 s (période de grâce d'un serveur qui redémarre) et ne s'interrompt pas (07 §6.5, §7).~~ Traité : ouverture asynchrone et abandonnable de `ma-open` (`OpenTask`), l'indicateur d'attente restant à l'interface (`08-mesures-m2b.md` §7).
- **M3 et M6** : afficher le PTS du flux (`AuInfo::pts_raw`), jamais `FrameEntry::pts`, qui est le PTS de l'index, unique et décalé après une discontinuité (R20). M3 traité (2.5, `last_pts` brut) ; reste M6.
- **M5** (API du Navigator et du `FrameService`) :
  - `FrameError::Io` typé (`Truncated`, `Modified`) au lieu d'un texte, pour que l'interface distingue un fichier tronqué d'un fichier remplacé ;
  - `TsAuSource` d'une autre vidéo du même fichier (`other_video`) qui partage le cache de blocs et l'identité du fichier contrôlée, au lieu de `for_video` avec un cache fourni par l'appelant ;
  - (M1 T4) taille d'image du `Navigator` figée à la 1re image décodée (`ma-decode/src/navigator.rs`, `self.size.get_or_insert` dans `run`) : après un changement de résolution en cours de flux, les viewports sont bornés contre l'ancienne taille. Piste : taille par séquence (index ou SPS, M4) ;
  - (M1 T6) le `FrameService` déduit le sens du préchargement de tout recul entre deux demandes (`ma-decode/src/service.rs`, `self.last`) : un saut arrière lointain fait précharger vers l'arrière. À revoir avec la politique de préchargement et R8.
- **M5** : la SDT ne fait qu'ajouter ou remplacer des services ; un service retiré de la SDT reste dans `TsStructure` (`ma-ts/src/structure.rs`, `apply`, branche `PID_SDT`).
- ~~**Outillage** : les cibles de fuzzing (`fuzz/`, hors workspace) ne sont compilées que si nightly est installé ; une casse d'API ne se voit pas en CI stable.~~ Traité (branche `fix/dette-mineure`) : sans nightly ou sans `cargo-fuzz`, l'étape de fuzzing de `cargo xtask ci` compile les cibles sur la stable (`cargo check --manifest-path fuzz/Cargo.toml --bins --locked`) et échoue si elles ne compilent pas (`BUILD.md`).

## Reports de M2a vers M4

Relevés à la passe sur les journaux de M1, M2a et M2b (2026-12-03) :

- ~~**M4** : `Rbsp::nal_bit` parcourt la liste des octets d'échappement retirés à chaque appel (`ma-bits/src/rbsp.rs`) ; l'arbre syntaxique détaillé l'appellera pour chaque champ. Piste : recherche dichotomique.~~ Traité (M4, Tâche 1) : recherche dichotomique, comparée à la version linéaire par un proptest (`nal_bit_matches_linear_scan`).
- ~~**M4** : une erreur de lecture dans un `group` imbriqué de `Syntax` n'est pas testée (arbre partiel, étiquette de l'erreur sur deux niveaux, `ma-bits/src/syntax.rs`) ; à couvrir avec les premiers arbres de M4.~~ Traité (M4, Tâche 1) : `nested_group_error_labels_both_levels`, `stop_labels_groups_unreadable_and_pushes_one_fault`.
- ~~**M4** : un SPS H.264 dont `pic_order_cnt_type` vaut plus de 2 (interdit) est lu comme le type 2, sans champ propre, et la suite du SPS est lue comme si de rien n'était (`ma-es/src/h264.rs`, `parse_sps`, branche `_ => {}`) ; le rejeter ou le signaler dans l'arbre.~~ Traité (M4, Tâche 3) : faute `syn-h264-sps-poc-type` (H.264 §7.4.2.1.1), lecture du SPS arrêtée là (`ma-h264/src/sps.rs`).
- ~~**M4** : la 1re tranche H.264 est désemballée (`rbsp`, sur les 64 premiers octets gardés du NAL) deux fois, pour le classement (`kind`) puis pour l'en-tête (`first_slice`) (`ma-es/src/h264.rs`) ; à fusionner quand M4 reprendra la lecture des en-têtes de tranche. HEVC n'est pas concerné (`kind` lit l'octet sans désemballer).~~ Traité (M4, Tâche 9) : une seule lecture par unité, sur `ma-h264`, `ma-h265` et `ma-mpeg2v` ; les mini-lecteurs de `ma-es` sont supprimés.

## Reports de M4

Décidés pendant l'exécution de M4 (`10-mesures-m4.md` §1, §3, §7 et §8) :

- **M5/M6** : contrôle de syntaxe lancé **à la demande** (règle des 10 % : +12,0 % sur l'indexation de `uhd_big`, 10 §1). L'interface doit proposer ou lancer `SyntaxAnalysis::check` après l'indexation (une seconde lecture des entrées, environ la durée de l'indexation). Les arbres, les données d'image et le POC n'en dépendent pas.
- **M6** (D12) : fichier décodable « 4 slices, 8 tiles » pour le niveau `ui` d'IMG.GRID.01 (x265 ne fait pas de tiles) ; le niveau `unit` est couvert par des en-têtes synthétiques et les flux de conformité `TILES_A` et `TILES_B`.
- **M11** (D11) : carte des groupes de tranches H.264 avec FMO (§8.2.2) et abscisse de début des tranches MPEG-2 (dans les données de macroblocs).
- **M10** : position des octets d'une unité dans les paquets TS (vue hexadécimale d'un TS) ; `FrameSyntax::au` donne les octets d'ES.
- **M5** (report de M1 T4) : la taille d'image du `Navigator` par séquence est désormais possible avec `SeqInfo` (`SyntaxAccess::data`).
- **M6** : afficher `AuSyntax::omitted` (unités au-delà de `MAX_DETAILED_UNITS`, non détaillées) et un arbre borné (`UnitTree::capped` : au-delà de 65 536 nœuds par unité ou de 524 288 par image, la suite de l'unité est faite de feuilles opaques `not_detailed_data`, une par groupe noté qu'elle traverse) ; un nœud de l'arbre ne porte qu'une règle (deux fautes au même bit, MPEG-2 `aspect_ratio_information`) : lire les fautes par bit, ou plusieurs règles par nœud.
- **Outillage** : tests sensibles à la charge, à surveiller : `ma-store` `report_scale` (`five_million_messages_page_fast`), `ma-h264` conformance (`FM1_FT_E`, « slice_type en trop » vu une fois sous charge, non reproduit en 30 exécutions chargées ; `trace_headers` vérifie désormais le code de sortie de `ffmpeg` et cite la fin de sa sortie d'erreur, la prochaine occurrence dira sa cause), `ma-open` `check_reports_progress_to_the_end` (valeur intermédiaire d'avancement).
- Accès à la demande (10 §3) : `frame` et `data`, aucun p95 au-delà de 100 ms (le plus haut : 8,8 ms pour `data` au hasard sur `uhd_big`). `stats` n'y était pas mesuré : voir ci-dessous.

Relevés par la revue finale de M4 (2026-12-06), non corrigés avant la fusion :

- **M5** : `SyntaxAccess::stats` est linéaire en nombre d'images au premier appel (390 à 460 ms sur les 90 000 images du programme 1 de `mpts_long`, 155 à 160 ms sur `uhd_big` ; environ 10 s pour un fichier de 24 h). Les appels suivants ne lisent que les entrées publiées depuis (somme et fréquence d'images gardées). Piste : un total d'octets tenu par l'index.
- ~~**Feuille opaque `not_detailed_data` qui déborde de son groupe** : la borne atteinte dans un groupe intérieur, la feuille s'étendait aux champs lus ensuite dans les groupes extérieurs, au-delà de la fin du groupe intérieur.~~ Traité (branche `fix/m4-mineurs`) : la feuille appartient au groupe noté le plus intérieur ouvert à sa création et se ferme avec lui ; le champ lu ensuite ouvre une nouvelle feuille dans le groupe englobant (`ma-bits/src/syntax.rs`, `TreeRecorder`). Fautes, fin et couverture des feuilles inchangées ; au plus une feuille de plus par groupe ouvert à la borne. Le fuzzing (`check_tree`) vérifie la contenance de chaque nœud dans ses groupes.
- ~~**`SyntaxAccess::stats` : `frames` lu hors du verrou du cache** : deux appels pendant l'indexation pouvaient rendre les octets de plus d'entrées que leur `frames` (débit moyen trop haut).~~ Traité (branche `fix/m4-mineurs`) : le nombre d'entrées est lu sous le verrou et `frames` est celui des entrées sommées ; test de 8 appelants pendant l'indexation de 200 000 images (écart vu à chaque exécution avant le correctif).
- **M5** : `data()` et `stats()` sont des appels bloquants de durée non bornée sur un flux inhabituel ; `poc()` garde le verrou du parcours pendant la lecture de 4 096 entrées au plus, sans annulation (GOP longs, flux sans point de reprise). À ordonnancer ou rendre annulables avec l'API de requêtes. Avec : balayage des points de reprise de 4 095 appels à `entry()` au plus ; parcours déclaré perdu après une image H.264 non de référence inutilisable (prudent, trop large) ; fréquence d'images sondée sur les 16 premières entrées.
- **M5** : lignes `param_sets` visibles seulement après la validation du lot par l'écrivain, alors qu'une entrée l'est dès sa publication. Pendant l'indexation, sur l'entrée la plus récente et à un point de redéfinition, `frame` peut montrer le jeu précédent, et un parcours de POC être construit sans ses jeux puis gardé. Jamais observé (environ 4 400 lectures pendant l'indexation de `mpts_long` et `uhd_big`) ; contrat écrit dans `ma-open/src/syntax.rs`, à reprendre dans l'API de requêtes.
- **M5** : deux défauts du niveau de syntaxe. `SyntaxLevel::default()`, `IndexOptions::default()`, `TsFile::start` et `EsFile::start` lisent en `Full` (+12 % d'indexation sur `uhd_big`) ; le registre indexe en `IndexOnly` et contrôle à la demande. Documenté sur chaque constructeur ; aligner le défaut des bibliothèques si un appelant les utilise hors du registre.
- **M5** : le contrôle lit le fichier une fois par piste vidéo (relecture des entrées de chaque piste). Toutes les mesures sont à cache de pages chaud ; le coût à froid, ou sur NFS avec plusieurs programmes, n'est pas mesuré.
- **M5** : `close` annule le fichier avant le contrôle de syntaxe (fenêtre de quelques nanosecondes où le contrôle voit une indexation annulée).
- **M5** (catalogue) : `syn-events-lost` est déclaré dans le catalogue de `ma-ts` mais émis aussi pour un ES brut.
- **Jeu redéfini entre les deux champs d'une entrée** (paire de champs, PAFF ou MPEG-2 en images de champ) : `au_syntax` et `au_data` chargent la dernière ligne `param_sets` dont l'image est ≤ N. Si un SPS ou un PPS de même identifiant arrive entre les deux champs de l'entrée N, sa ligne porte l'image N : le 1er champ est alors lu avec le jeu du 2d, alors qu'il dépendait du jeu d'une entrée précédente. Raisonnement seul, jamais vu ; la correction (charger les jeux de l'entrée dans l'ordre du flux, champ par champ) touche la règle d'interprétabilité et n'a pas été faite à la fusion. Non traité par la branche `fix/m4-mineurs` (évalué) : il faudrait bâtir le contexte des seuls jeux des entrées précédentes (lignes en vigueur à N − 1) et laisser les unités de paramètres de l'AU s'appliquer dans l'ordre du flux, tout en montrant à l'arbre de gauche les lignes de l'entrée N (test `redefined_sps_shows_the_set_in_force_at_each_image`) : deux jeux de lignes par appel (requête du magasin et API de `au_syntax`/`au_data` à changer), et l'interprétabilité jugée sur les unités de l'AU qui précèdent la 1re tranche, et non plus sur les lignes (différent quand une ligne de l'entrée N n'est pas dans les octets de son AU). Décision de conception à prendre avec l'API de requêtes (M5), où le contrat des lignes `param_sets` visibles est déjà à reprendre.
- **Jeux de paramètres** : un PPS reçu avant son SPS garde un arbre partiel (relu avec le SPS en vigueur à sa réception, D3) et n'est jamais recontrôlé pour les points qui dépendent du SPS (QP bas, tiles, niveau de fusion) ; visible sur un flux conforme (`VPSSPSPPS_A_MainConcept_1`). Non traité par la branche `fix/m4-mineurs` (évalué) : recontrôler à l'activation demande de garder les octets de chaque PPS dans le découpeur, de relire le PPS sous le SPS de la tranche (ce qui change le contexte, donc la lecture des en-têtes de tranche suivants et l'index au niveau `Full`), de n'émettre que les fautes situées après le point d'arrêt de la 1re lecture (anti-flood D4), et surtout de changer la règle D3 (PPS relu sous le SPS de sa réception) pour l'arbre à la demande, sans quoi une faute émise tomberait dans la feuille opaque de l'arbre affiché. Changement de règle visible : à décider par le porteur. Un jeu stocké d'exactement 64 Kio est lu comme coupé. Un type de NAL VCL HEVC réservé pris comme 1re tranche rend l'image non interprétable.
- ~~**MPEG-2** : des `user_data` qui changent après chaque `sequence_header` rendent le bloc de séquence « changé » à chaque séquence : ses fautes sont ré-émises et une ligne `param_sets` est ajoutée par séquence. Touche le rapport et la taille de la base sur du MPEG-2 de diffusion réel.~~ Traité (branche `fix/m4-mineurs`) : l'empreinte du bloc (`ma-es/src/mpeg2.rs`) porte sur le `sequence_header` et ses extensions, sans les `user_data`. Les fautes d'un `user_data` du bloc sont émises à sa lecture, comme celles d'un `user_data` d'image (D4 b), même dans un bloc tenu pour identique. Contrepartie, écrite dans l'en-tête du module : le bloc stocké garde les `user_data` de sa 1re réception (l'arbre de droite de l'image montre ceux de son AU).
- **M9** : `ue` hors plage sans faute : `vps_num_layer_sets_minus1` (> 1023), `vps_num_hrd_parameters`, `chroma_qp_offset_list_len_minus1` (> 5). Le premier donnait l'arbre non borné corrigé à la fusion (borne de nœuds) ; la faute reste à poser.
- **Clauses citées non vérifiées sur les textes** : H.264 (édition 2021), H.265 (V8, annexe A.2), ASO (10 §8), et `syn-unit-too-long`, qui cite §7.3.2 pour une borne de l'analyseur. Relire chaque clause citée contre les normes : elles sont montrées à l'utilisateur.
- **M6** : `syn-trailing-bits` a un `value` à double sens (bit lu, ou nombre d'octets restants) ; le code d'aspect 1 s'affiche « 1:1 », ambigu entre SAR et DAR ; les noms de `nal_unit_type` H.264 sont de la prose anglaise (« non-IDR slice », « filler data ») en `Interp::Name`, hors de la définition de D7 (nom normatif) : en faire des identifiants de message, ou l'accepter.
- ~~**Un seul code de lecture par élément** : `first_mb_is_zero` et `slice_type_of_cut` (`ma-es/src/h264.rs`) relisent `first_mb_in_slice` et `slice_type` avec un `BitReader` nu, hors de `ma-h264` ; exception nommée dans l'en-tête du module. À rendre à `ma-h264` (lecture d'une tranche coupée avant `pic_parameter_set_id`).~~ Traité (branche `fix/m4-mineurs`) : `ma_h264::slice_start` lit ces deux éléments avec le code de l'en-tête de tranche (`start`, `ma-h264/src/slice.rs`) ; le découpeur l'appelle, l'exception est retirée de l'en-tête du module.
- ~~**Tests manquants** : tête de segment de PTS à plusieurs points de reprise, et à point de reprise non IDR, non testées (le recalage d'une tête au début du flux sur le 1er PTS réel est un changement de comportement, 10 §4.2).~~ Traité (branche `fix/m4-mineurs`) : `segment_head_with_two_raps_is_reanchored_as_a_whole` et `segment_head_with_a_non_idr_rap_is_reanchored` (`ma-ts/src/index.rs`, tests seuls, calcul de l'index inchangé) ; aucun défaut révélé.
- **Tests manquants** (restent) : aucun PAFF dans le corpus généré (couvert par les flux de conformité seulement) : `cargo xtask corpus gen` encode avec `libx264`, qui ne code l'entrelacé qu'en MBAFF (`+ildct+ilme`), pas en champs séparés ; un PAFF généré demanderait un autre encodeur ou un flux fabriqué. Chemin d'empoisonnement du parcours de POC et règle « perdu » en HEVC non testés.
- ~~**Outillage** : aucune cible de fuzzing n'atteint les chemins à la demande (`au_syntax`, `au_data`, `PocWalker`, grilles, construction de `SeqInfo`), qui lisent pourtant les octets du fichier (une passe de 204 000 mutations sans panique à la revue finale) : ajouter une cible `es_syntax`.~~ Traité (branche `fix/m4-mineurs`) : 13e cible `es_syntax` (`ma_fuzz::run_syntax`, dans `TARGETS` et le fuzzing court de la CI) ; 1er octet : norme, jeux d'amorce du corpus, jeux tirés de l'entrée ; amorces : début des ES vidéo du corpus (10 §6).
- **Outillage** (restent) : l'invariant de rattachement des fautes du fuzzing est faible quand une faute se déplace sur un champ qui en porte déjà une autre au même bit. Les zéros de fin d'un flux MPEG-2 ne sont pas validés contre `trace_headers`.

## Reports de M3

Décidés pendant l'exécution de M3 (`09-mesures-m3.md` §6 à §8) :

- **M5/M6** : contrôles et débits lancés **à la demande** (règle des 10 % : +98 % et +43 % sur l'indexation de `uhd_big`, 09 §1). L'interface doit proposer ou lancer l'analyse après l'indexation. Revenir au lancement avec l'indexation demande de profiler et réduire le coût par paquet (09 §7).
- **M5** : pendant une réanalyse, des requêtes d'index enchaînées sans pause ralentissent la réanalyse de `mpts_long` d'un facteur 6,6 (connexion « requêtes » partagée, hypothèse, 09 §3.2). Piste : une connexion propre aux analyses.
- **M5/M6** : navigation dégradée en logiciel pendant une analyse (D8 non atteint, 09 §2), à reprendre : priorité ou nombre de fils de la réanalyse en décodage logiciel ; à remesurer en e2e (PERF.JOB.01, M6).
- **M5/M6** : clés d'état périmées (PID passé dans un autre programme) gardées en base, à filtrer par l'interface ; 1.1 et 1.2 sans PID (09 §8.5).
- **Après le MVP** : limites en débit variable acceptées. Un `discontinuity_indicator` pendant une rafale, ou une fin de flux dense, peut donner un faux 2.3a. Piste : prendre la preuve d'un autre PID de PCR (09 §6).
- **M5** : `messages_at` sans filtre (OFFSET) à 65–86 ms pour la page du milieu à 5 M de messages (remesuré à 78–90 ms à la revue finale), sous 100 ms mais sans marge, contre 0,11 ms en M2b (09 §3.4). Piste : pagination par rang (`seq`) au lieu de l'OFFSET.
- **M5/M6** (T2) : les groupes et compteurs du rapport sont sommés sur toutes les analyses présentes en base ; à restreindre aux analyses courantes.
- **M5** (T6) : l'indexeur saute les créneaux à octet de synchro faux ; une image peut être perdue (une sur `tr_sync`).
- ~~**M5** (T9) : une même (PID, tranche) peut arriver deux fois ; `INSERT OR REPLACE` garde la seconde et perd une demi-tranche d'information PCR.~~ Traité (branche `fix/dette-mineure`) : la tranche reçue deux fois se fusionne (écarts extrêmes des deux, PCR additionnés, débit moyen le plus récent).
- ~~**M5** (T9) : `mean_rate_window` est plafonné à 10 min sans le dire ; à refuser ou signaler au réglage.~~ Traité (branche `fix/dette-mineure`) : plafond documenté sur le réglage (`MAX_MEAN_RATE_WINDOW`, une valeur plus grande vaut 10 min) ; `TrConfig` n'a pas de validation où le refuser. L'interface (M6) pourra borner la saisie à cette valeur.
- **M6** (T10, C25) : un PID hors programme est rangé sous le premier programme de la PAT ; à confirmer à l'interface.
- **M5** (T10) : sur un MPTS, le sous-ensemble de messages gardé par la sourdine peut varier d'une exécution à l'autre (totaux exacts). Ce n'est plus l'ordre d'un `HashMap` : les occurrences résolues d'un lot sont écrites dans leur ordre d'arrivée (tri par `seq`), les programmes à revoir sont dans un `BTreeSet` et la file des échéances est triée. Reste une dépendance au minutage : pendant une analyse greffée sur l'indexation, une occurrence est résolue (et écrite) au lot où l'image de sa position est publiée, ce qui dépend de l'avancement de l'index. Une réanalyse, faite sur un index complet, n'est pas concernée.
- **M5** (T12) : `run()` rend l'analyse précédente juste après `analyze` (la nouvelle n'est pas encore en base) ; à documenter dans l'API.
- **M5** (T12, ordonnanceur) : sur E/S lente, des fils de réanalyse remplacés peuvent s'accumuler ; l'attente de l'index sonde toutes les 2 ms.
- ~~**M5** (T12) : une indexation annulée sans `discard` laisse la réanalyse en `Failed` et non en `Cancelled`.~~ Traité (branche `fix/dette-mineure`) : la réanalyse qui attend l'index finit `Cancelled` (barrières des greffons d'ouverture, ou `TsIndex::pass_cancelled` sans greffon).
- **Après le MVP** (T13, Minor B) : un saut de PCR non signalé pendant une image I peut donner un faux 2.3a à côté du 2.3b vrai (09 §6, limites en débit variable).
- **Après le MVP** (T13) : un trou de 41 à 140 ms sur un PID de PCR hors référence n'est confirmé qu'au PCR suivant (pas de confirmation anticipée) ; en fin de flux VBR avec PCR aberrants, 21 cas sur 495 donnent un faux 2.3a (règle de `finish`, 09 §8.2).
- ~~**M5** : la série `bitrate_series` (`points`) n'est pas bornée ; la plafonner.~~ Traité (branche `fix/dette-mineure`) : `points` plafonné à `MAX_SERIES_POINTS` (4 096, la largeur d'un écran 4K).
- **M5** : API publiques sans appelant à revoir : `TsIndex::first_program`, `generations`, `RunReporter::is_detached`, `ArrivalClock::reference_pid` ; `TrConfig::to_text` rend un `Debug` non relisible ; `TrConfig::enabled` (`[bool; 13]`) est public et indexé par rang. Même chose pour `TsIndex::pcrs` (passe du 2026-12-03), qui charge en mémoire tous les PCR d'un PID, sans borne ; hors tests, seuls l'exemple `index_bench` et la cible de fuzzing `ts_index` l'appellent. À borner par plage ou à retirer.

## Dette restante (hors jalons)

Points connus rattachés à aucun jalon, non traités par le lot de la branche `fix/dette-mineure` (2026-12-03) :

- **PAT en plusieurs sections** : une PAT dont une section manque n'est jamais complète, et rien ne le signale (`ma-ts/src/structure.rs`, `PatParts::add` et son appel dans `apply`).
- **`ma_ts::probe` et `NotFound`** : `HeadError::NotFound` ne porte pas l'`io::Error`, le message du système est perdu à la conversion (`ma-ts/src/scan.rs`, `From<HeadError> for OpenError`).
- **Événements du `Navigator` et du `FrameService` non bornés** : `DecodeEvent::CorruptAu` est empilé sans limite si personne ne lit les événements (`ma-decode/src/navigator.rs`, champ `events` et `record_corrupt`) ; de même, `Published.events` du `FrameService` n'est vidé que par `take_events` (`ma-decode/src/service.rs`).
- **Sections courtes sur PAT, PMT et SDT** : une section de table_id 0x00, 0x02 ou 0x42 avec `section_syntax_indicator = 0` (sans CRC) est appliquée si elle est lisible (`ma-ts/src/psi.rs`, `finish` ; `ma-ts/src/structure.rs`, `apply`). Piste : `ts-psi-invalid` pour ces tables en section courte.
- **Discontinuité de PCR décalée d'une AU** : le `discontinuity_indicator` arme le prochain RAP poussé (`ma-ts/src/index.rs`, champ `discontinuity` du constructeur de piste) ; si l'AU que termine ce paquet est un RAP de l'ancienne base de temps, le segment s'ouvre une AU trop tôt.
- **Amorces des cibles de fuzzing `es_h264`, `es_hevc`, `es_mpeg2`** : l'ES extrait commence par `00`, que la cible prend pour la taille des blocs (un octet) : environ 200 exécutions par seconde. Piste : un octet de sélection en tête de l'amorce (`xtask/src/fuzz.rs`, `write_seed`).
- **Artefacts de fuzzing anciens** : ceux qui restent dans `fuzz/artifacts/<cible>/` font échouer chaque fuzzing court (`xtask/src/fuzz.rs`, `crash_artifacts`). Piste : ne compter que les fichiers `crash-`, `leak-`, `oom-` et `timeout-` créés pendant l'exécution.
- **Constats mineurs des revues de M3** : ceux qui n'ont été repris ni dans les commits de la branche `mvp/m3-tr101290-debits` ni dans ces listes n'étaient consignés que dans le registre de suivi (*ledger*) de l'exécution de M3, non versionné, qui n'existe plus. Ils sont perdus ; une relecture de M3 pourrait en retrouver une partie.

## Reports de M2b vers M5

Décidés à la revue finale de M2b :

- **Erreurs du cycle de vie non remontées de bout en bout** : `shared_workspace` jette le `CleanupReport` ; `Workspace::startup_messages` n'est lu par personne, donc `store-workdir-remote` n'atteint pas l'interface ; `MediaFile::close` ignore `Store::remove_failures`. L'API devra rendre ces messages et ces échecs à l'appelant.
- **Erreurs de lecture typées** : `TsAuSource::read` et `EsAuSource::read` emballent une `StoreError` en `IoError::Os(io::Error::other)`, au lieu d'un `FrameError::Io` typé avec une variante `Discarded` (base supprimée).
- **`Store::discard` bloquant** : il peut bloquer l'appelant jusqu'à environ 1 s derrière une requête longue sur la connexion `query`. Piste : interrompre la requête (`get_interrupt_handle` de `rusqlite`).
- **Repli `/var/tmp`** : il n'est pas vérifié comme local (un `/var/tmp` sur le réseau n'est pas détecté), et le nettoyage au démarrage ne porte que sur le dossier effectif (les bases laissées dans l'autre dossier, principal ou de repli, ne sont pas nettoyées).
- **Filtre « sans PID »** : `MessageFilter.pids` (`Vec<u16>`) ne peut pas désigner les messages sans PID ; un groupe `(id, pid = None)` ne se déplie donc pas exactement (`ma-store/src/report.rs`). Piste : `Option<u16>`.
- **`OpenStatus::Abandoned` sert aussi d'état « rien d'ouvert »** (`Current::new`, `ma-open/src/task.rs`) ; prévoir un état `Idle`.
- **`OpenTask::take` attend sans borne la fin de l'ouverture** (`ma-open/src/task.rs`) : documenter qu'il ne faut pas l'appeler depuis le fil d'interface avant `Ready` ou `Failed`, ou le borner.
- **Dossier de travail : ancêtres et moment de la vérification** : seul le dossier lui-même est vérifié (lien, propriétaire, droits), pas ses ancêtres, et seulement à l'ouverture de l'espace. Un `MA_WORK_DIR` placé sous un parent où un tiers peut écrire, sans bit sticky, n'est pas protégé : le tiers peut renommer ou remplacer le dossier après la vérification.

## Reports de M2b vers M8

Décidés à la relecture de la Tâche 11 de M2b (registre de formats de `ma-open`) :

- **Sources autres qu'un fichier local** : le registre ne suppose plus un fichier local. `Resolver::open` rend une `ma_io::Source` (`#[non_exhaustive]`, MVP : `Source::File`) et `Input` la porte. En revanche, `ma_ts::TsFile` et `ma_open::EsFile` ne lisent encore qu'un `FileSource`, et les lecteurs du MVP refusent toute autre variante (`Unrecognized`). Leur généralisation (ressource HTTP, segment de playlist) reste à faire en M8, sous cette API.
- **Changements cassants évités dès M2b** : `MediaFile::alignment` rend une `ma_open::AlignError` propre au registre (`#[non_exhaustive]`, convertie depuis `ma_ts::AlignError`), et non plus l'erreur de `ma-ts`. `VideoTrack.id` et les identifiants de piste de `MediaFile` sont des `u32`, ce qui laisse la place au `track_ID` MP4 (32 bits) ; un PID TS y tient sans perte.
- **Reste à prévoir en M8** : `ma_core::Alignment::video_pid` est un `u16` (PID). Une piste MP4 demandera de l'élargir, ou un `Alignment` propre au registre.
- **Fichier qui grossit** (enregistrement en cours, D5 de M2b) : il est vu comme `Modified`, l'ouverture échoue ou la source se bloque ; à traiter avec HLS en direct (`08-mesures-m2b.md` §7).

Décidé à la revue finale de M2b : la duplication entre `TsFile` (ma-ts) et `EsFile` (ma-open) est à factoriser avec la généralisation de `Source` :

- boucles d'attente en `sleep(1 ms)` dans `TsFile` et dans `EsFile` ;
- `revalidate` et `gate` dupliqués entre `TsAuSource` (état dans `Health`) et `EsAuSource` ;
- traductions divergentes de `IndexError::Cancelled` (`ma_ts::file::index_error` et `ma_open::readers::index_error`) ;
- `wait_first_frame` qui rend un PID (`u16`) côté TS et un nombre d'images (`u32`) côté ES ;
- `AuInfo` (ma-ts) et `EsAuInfo` (ma-open), deux descriptions d'une unité d'accès ;
- base gardée par la source TS (`TsAuSource`), pas par la source ES.

## Reports de M1 à M2b vers M6, M7, M9 et M10

Relevés à la passe sur les journaux de M1, M2a et M2b (2026-12-03) :

- **M6** (M1 T2) : `Viewport::normalized` borne la région, puis la sortie, axe par axe ; l'échelle change alors (différemment selon l'axe), mais `DecodedFrame.viewport` reste le viewport demandé (`ma-decode/src/types.rs`, `ma-decode/src/navigator.rs`). À trancher avant `VideoView`.
- **M6** : `AlignStatus::NearDiscontinuity { unaligned }` est un majorant (unités non alignées des segments s−1 à s+1, `ma-ts/src/align.rs`) ; l'afficher comme « jusqu'à N unités ».
- **M7** : `xtask` dépend de `ma-ts` avec la feature `testutil` en dépendance normale (`xtask/Cargo.toml`) ; vérifier que le paquet livré est construit sans.
- **M9** (audio) : `seen_dependent` (E-AC-3) ne redescend jamais (`ma-es/src/audio/mod.rs`) ; dans un flux qui cesse de porter des trames dépendantes, toute trame suivie d'un trou reste marquée `damaged`.
- **M10** (sections, SCTE-35) : le `seg_hint` d'une section sur plusieurs paquets est celui du paquet qui la termine, pas celui du paquet où elle commence (`ma-ts/src/tracks.rs`, `SectionUnits::push`, alors que `SectionStart` garde le bon) ; une section à cheval sur une épissure peut être rattachée au segment suivant.

## Points de passage avec le porteur du projet

1. **Fin de M0** : validation du **référentiel d'exigences MVP** (liste, critères d'acceptation, niveaux de test).
2. **Fin de M1** : mesures de transport d'image. Les conditions du *go* sont tenues, ou bien il faut décider de la suite.
3. **Fin de M6** : revue de l'interface sur données simulées.
4. **Fin de M7** : recette du MVP.

## Après le MVP : étapes M8 et suivantes

Les lots de `01-analyse-fonctionnelle.md` §6 sont rattachés ici à des étapes numérotées, pour qu'ils aient une place dans le plan. **Ce découpage est indicatif** : chaque étape sera revue (contenu, ordre, découpage en sous-plans comme M2a/M2b) quand on y arrivera, à partir de ce que le MVP aura réellement produit. L'ordre de M9 à M12 reste ajustable (01 §6 : la V3 peut passer avant la V2).

| # | Lot (01 §6) | Contenu principal | S'appuie sur |
|---|---|---|---|
| **M8** | V4 avancé (porteur, 2026-11-09) | **HLS (dont HLS sur TS) et MPEG-DASH ; fMP4, MP4/MOV** | M2b (registre de formats), M5 |
| **M9** | V1 : timing et audio | PTS/DTS, buffers T-STD et HRD, conformité (profils, niveaux, DVB, ordre de sortie), audio (forme d'onde, lecture, export), loudness EBU R128 / ATSC A/85, synchronisation A/V, métadonnées HDR, découpe TS et extraction ES | M2b (alignement multi-pistes), M5 |
| **M10** | V2 : données broadcast et qualité | **sous-titres et données** : CEA-608/708, SCTE-20, DVB Subtitles, Teletext, VPS/WSS, DVB-TTML, affichés sur l'image et alignés image par image ; SCTE-35 ; lecteur TS ; **fenêtre de paquets autour d'un défaut** (en-têtes de quelques centaines de paquets, tous PID, avant et après une position : PID, CC, indicateurs, PCR ; relus à la demande, sans stockage supplémentaire ; spec M3 §8) ; qualité d'image PSNR, SSIM, VMAF | M2b (unités horodatées de chaque piste), M5, M6 |
| **M11** | V3 : décodeurs instrumentés | overlays de blocs H.264/HEVC/MPEG-2 (type, QP, vecteurs, partitions), Data view Slice/MB, coefficients et étapes du décodage, modèle de blocs générique | M1 (modèle de blocs), M4 |
| **M12** | V4 restant | MKV/WebM, Opus ; **WebVTT, SMPTE-TT/IMSC** ; AV1, VP9, VVC | M8, M11 |
| **M13** | V5 : audio nouvelle génération | MPEG-H 3D Audio, AC-4 : parsing, métadonnées, conformité, puis décodage et loudness selon faisabilité (01 §7) | M9 |
| **M14+** | Plus tard | AV2, mode ligne de commande / batch, VC-1, ASF, FLV, MXF | selon le besoin |

**Fil rouge « une image et tout ce qui l'accompagne »** (besoin du porteur, 2026-11-09) : pointer une image précise et lire ses données propres (type, PTS, DTS…) et ce que les autres pistes portent au même instant. L'alignement (quelles unités de quelle piste sont actives à l'image N) est posé en **M2b** (index), exposé en **M5** (API), affiché en **M6** (liste des unités alignées, sans leur contenu) ; le contenu décodé des sous-titres arrive en **M10** (broadcast) et **M12** (OTT).
