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
| **M5** | Implémenté (branche mvp/m5-moteur-applicatif) ; mesures dans 11-mesures-m5.md ; contrat de l'interface figé à la version 1 (contract/), commit cd2cf1c. |
| M6 et M7 | À faire. |

## Reports de M2a vers les sous-plans suivants

Décidés à la revue finale de M2a (détail dans `07-mesures-m2a.md` §5, §6.5 et §6.6) :

- ~~**M2b** : base de travail SQLite temporaire (spec M2b) pour borner la mémoire de l'index, qui croît avec la durée et le nombre de programmes (entrées d'images et PCR de tous les programmes, environ 320 Mo par 24 h pour un SPTS à 25 i/s ; 07 §6.5).~~ Traité : table d'images de 13 à 14 octets par image en mémoire, détail et PCR en base (`08-mesures-m2b.md` §4).
- ~~**M2b** : ouvrir les fichiers hors du fil d'interface, avec un indicateur d'attente : un `open()` sur NFS peut bloquer environ 100 s (période de grâce d'un serveur qui redémarre) et ne s'interrompt pas (07 §6.5, §7).~~ Traité : ouverture asynchrone et abandonnable de `ma-open` (`OpenTask`), l'indicateur d'attente restant à l'interface (`08-mesures-m2b.md` §7).
- **M3 et M6** : afficher le PTS du flux (`AuInfo::pts_raw`), jamais `FrameEntry::pts`, qui est le PTS de l'index, unique et décalé après une discontinuité (R20). M3 traité (2.5, `last_pts` brut) ; reste M6.
- ~~**M5** (API du Navigator et du `FrameService`) :~~ Traité (M5, Tâche 4, sauf mention) :
  - ~~`FrameError::Io` typé (`Truncated`, `Modified`) au lieu d'un texte, pour que l'interface distingue un fichier tronqué d'un fichier remplacé ;~~ Traité (Tâche 4) : erreurs de lecture typées, `Discarded` compris.
  - ~~`TsAuSource` d'une autre vidéo du même fichier (`other_video`) qui partage le cache de blocs et l'identité du fichier contrôlée, au lieu de `for_video` avec un cache fourni par l'appelant ;~~ Traité (Tâche 4) : `TsFile::source(pid)` partageait déjà cache et identité ; `for_video`, sans appelant, est supprimé (écart au plan : voir « Reports de M5 »).
  - ~~(M1 T4) taille d'image du `Navigator` figée à la 1re image décodée (`ma-decode/src/navigator.rs`, `self.size.get_or_insert` dans `run`) : après un changement de résolution en cours de flux, les viewports sont bornés contre l'ancienne taille. Piste : taille par séquence (index ou SPS, M4) ;~~ Traité (Tâche 4 pour le mécanisme, Tâche 14 pour la taille donnée par le moteur, `SyntaxAccess::seq_size`).
  - ~~(M1 T6) le `FrameService` déduit le sens du préchargement de tout recul entre deux demandes (`ma-decode/src/service.rs`, `self.last`) : un saut arrière lointain fait précharger vers l'arrière. À revoir avec la politique de préchargement et R8.~~ Traité (Tâche 4).
- ~~**M5** : la SDT ne fait qu'ajouter ou remplacer des services ; un service retiré de la SDT reste dans `TsStructure` (`ma-ts/src/structure.rs`, `apply`, branche `PID_SDT`).~~ Traité (M5, Tâche 7) : une sous-table SDT « actual » complète remplace les services.
- ~~**Outillage** : les cibles de fuzzing (`fuzz/`, hors workspace) ne sont compilées que si nightly est installé ; une casse d'API ne se voit pas en CI stable.~~ Traité (branche `fix/dette-mineure`) : sans nightly ou sans `cargo-fuzz`, l'étape de fuzzing de `cargo xtask ci` compile les cibles sur la stable (`cargo check --manifest-path fuzz/Cargo.toml --bins --locked`) et échoue si elles ne compilent pas (`BUILD.md`).

## Reports de M2a vers M4

Relevés à la passe sur les journaux de M1, M2a et M2b (2026-12-03) :

- ~~**M4** : `Rbsp::nal_bit` parcourt la liste des octets d'échappement retirés à chaque appel (`ma-bits/src/rbsp.rs`) ; l'arbre syntaxique détaillé l'appellera pour chaque champ. Piste : recherche dichotomique.~~ Traité (M4, Tâche 1) : recherche dichotomique, comparée à la version linéaire par un proptest (`nal_bit_matches_linear_scan`).
- ~~**M4** : une erreur de lecture dans un `group` imbriqué de `Syntax` n'est pas testée (arbre partiel, étiquette de l'erreur sur deux niveaux, `ma-bits/src/syntax.rs`) ; à couvrir avec les premiers arbres de M4.~~ Traité (M4, Tâche 1) : `nested_group_error_labels_both_levels`, `stop_labels_groups_unreadable_and_pushes_one_fault`.
- ~~**M4** : un SPS H.264 dont `pic_order_cnt_type` vaut plus de 2 (interdit) est lu comme le type 2, sans champ propre, et la suite du SPS est lue comme si de rien n'était (`ma-es/src/h264.rs`, `parse_sps`, branche `_ => {}`) ; le rejeter ou le signaler dans l'arbre.~~ Traité (M4, Tâche 3) : faute `syn-h264-sps-poc-type` (H.264 §7.4.2.1.1), lecture du SPS arrêtée là (`ma-h264/src/sps.rs`).
- ~~**M4** : la 1re tranche H.264 est désemballée (`rbsp`, sur les 64 premiers octets gardés du NAL) deux fois, pour le classement (`kind`) puis pour l'en-tête (`first_slice`) (`ma-es/src/h264.rs`) ; à fusionner quand M4 reprendra la lecture des en-têtes de tranche. HEVC n'est pas concerné (`kind` lit l'octet sans désemballer).~~ Traité (M4, Tâche 9) : une seule lecture par unité, sur `ma-h264`, `ma-h265` et `ma-mpeg2v` ; les mini-lecteurs de `ma-es` sont supprimés.

## Reports de M4

Décidés pendant l'exécution de M4 (`10-mesures-m4.md` §1, §3, §7 et §8) :

- ~~**M5**~~/**M6** : contrôle de syntaxe lancé **à la demande** (règle des 10 % : +12,0 % sur l'indexation de `uhd_big`, 10 §1). L'interface doit proposer ou lancer `SyntaxAnalysis::check` après l'indexation (une seconde lecture des entrées, environ la durée de l'indexation). Les arbres, les données d'image et le POC n'en dépendent pas. Partie M5 traitée (Tâche 16, option C) : le moteur lance les analyses à la fin de l'indexation en VA-API, et les propose (`Event::AnalysisAvailable`) en décodage logiciel. Reste M6 : voir « Reports de M5 ».
- **M6** (D12) : fichier décodable « 4 slices, 8 tiles » pour le niveau `ui` d'IMG.GRID.01 (x265 ne fait pas de tiles) ; le niveau `unit` est couvert par des en-têtes synthétiques et les flux de conformité `TILES_A` et `TILES_B`.
- **M11** (D11) : carte des groupes de tranches H.264 avec FMO (§8.2.2) et abscisse de début des tranches MPEG-2 (dans les données de macroblocs).
- **M10** : position des octets d'une unité dans les paquets TS (vue hexadécimale d'un TS) ; `FrameSyntax::au` donne les octets d'ES.
- ~~**M5** (report de M1 T4) : la taille d'image du `Navigator` par séquence est désormais possible avec `SeqInfo` (`SyntaxAccess::data`).~~ Traité (M5, Tâches 4 et 14).
- **M6** : afficher `AuSyntax::omitted` (unités au-delà de `MAX_DETAILED_UNITS`, non détaillées) et un arbre borné (`UnitTree::capped` : au-delà de 65 536 nœuds par unité ou de 524 288 par image, la suite de l'unité est faite de feuilles opaques `not_detailed_data`, une par groupe noté qu'elle traverse) ; un nœud de l'arbre ne porte qu'une règle (deux fautes au même bit, MPEG-2 `aspect_ratio_information`) : lire les fautes par bit, ou plusieurs règles par nœud.
- ~~**Outillage** : tests sensibles à la charge, à surveiller : `ma-store` `report_scale` (`five_million_messages_page_fast`), `ma-open` `check_reports_progress_to_the_end` (valeur intermédiaire d'avancement).~~ Évalué (branche `fix/dette-post-m5`), plus sensibles : `report_scale` est dans le groupe `serial-timing`, la page du milieu est une médiane de 5 appels (D9 de M5), et les marges sont d'un facteur 38 au moins (mesure du 2026-12-13 : milieu 0,52 ms pour 20 ms, début, fin, compteurs et groupes de 0,13 à 0,93 ms pour 1 s) ; `check_reports_progress_to_the_end` voit environ 4 000 valeurs intermédiaires distinctes en 0,74 s de contrôle (il faudrait un arrêt du fil de sondage de toute la durée du contrôle pour n'en voir aucune).
- **Outillage** : `ma-h264` conformance (`FM1_FT_E`, « slice_type en trop » vu une fois sous charge, non reproduit en 30 exécutions chargées ; `trace_headers` vérifie désormais le code de sortie de `ffmpeg` et cite la fin de sa sortie d'erreur, la prochaine occurrence dira sa cause). Laissé (branche `fix/dette-post-m5`) : non reproduit, rien à corriger avant que le diagnostic en place dise la cause.
- Accès à la demande (10 §3) : `frame` et `data`, aucun p95 au-delà de 100 ms (le plus haut : 8,8 ms pour `data` au hasard sur `uhd_big`). `stats` n'y était pas mesuré : voir ci-dessous.

Relevés par la revue finale de M4 (2026-12-06), non corrigés avant la fusion :

- ~~**M5** : `SyntaxAccess::stats` est linéaire en nombre d'images au premier appel (390 à 460 ms sur les 90 000 images du programme 1 de `mpts_long`, 155 à 160 ms sur `uhd_big` ; environ 10 s pour un fichier de 24 h). Les appels suivants ne lisent que les entrées publiées depuis (somme et fréquence d'images gardées). Piste : un total d'octets tenu par l'index.~~ Traité (M5, Tâche 5) : total d'octets tenu par l'index, `stats` en temps constant.
- ~~**Feuille opaque `not_detailed_data` qui déborde de son groupe** : la borne atteinte dans un groupe intérieur, la feuille s'étendait aux champs lus ensuite dans les groupes extérieurs, au-delà de la fin du groupe intérieur.~~ Traité (branche `fix/m4-mineurs`) : la feuille appartient au groupe noté le plus intérieur ouvert à sa création et se ferme avec lui ; le champ lu ensuite ouvre une nouvelle feuille dans le groupe englobant (`ma-bits/src/syntax.rs`, `TreeRecorder`). Fautes, fin et couverture des feuilles inchangées ; au plus une feuille de plus par groupe ouvert à la borne. Le fuzzing (`check_tree`) vérifie la contenance de chaque nœud dans ses groupes.
- ~~**`SyntaxAccess::stats` : `frames` lu hors du verrou du cache** : deux appels pendant l'indexation pouvaient rendre les octets de plus d'entrées que leur `frames` (débit moyen trop haut).~~ Traité (branche `fix/m4-mineurs`) : le nombre d'entrées est lu sous le verrou et `frames` est celui des entrées sommées ; test de 8 appelants pendant l'indexation de 200 000 images (écart vu à chaque exécution avant le correctif).
- ~~**M5** : `data()` et `stats()` sont des appels bloquants de durée non bornée sur un flux inhabituel ; `poc()` garde le verrou du parcours pendant la lecture de 4 096 entrées au plus, sans annulation (GOP longs, flux sans point de reprise). À ordonnancer ou rendre annulables avec l'API de requêtes. Avec : balayage des points de reprise de 4 095 appels à `entry()` au plus ; parcours déclaré perdu après une image H.264 non de référence inutilisable (prudent, trop large) ; fréquence d'images sondée sur les 16 premières entrées.~~ Traité (M5, Tâche 5 pour l'annulation, Tâche 15 pour le budget de 80 ms et la tâche différée). Restes mineurs : voir « Reports de M5 », `ma-open`.
- ~~**M5** : lignes `param_sets` visibles seulement après la validation du lot par l'écrivain, alors qu'une entrée l'est dès sa publication. Pendant l'indexation, sur l'entrée la plus récente et à un point de redéfinition, `frame` peut montrer le jeu précédent, et un parcours de POC être construit sans ses jeux puis gardé. Jamais observé (environ 4 400 lectures pendant l'indexation de `mpts_long` et `uhd_big`) ; contrat écrit dans `ma-open/src/syntax.rs`, à reprendre dans l'API de requêtes.~~ Traité (M5, Tâches 5 et 15, D10) : une requête sur une entrée dont les lignes ne sont pas validées rend `NotReady` (`NotCommitted`).
- ~~**M5** : deux défauts du niveau de syntaxe. `SyntaxLevel::default()`, `IndexOptions::default()`, `TsFile::start` et `EsFile::start` lisent en `Full` (+12 % d'indexation sur `uhd_big`) ; le registre indexe en `IndexOnly` et contrôle à la demande. Documenté sur chaque constructeur ; aligner le défaut des bibliothèques si un appelant les utilise hors du registre.~~ Traité (M5, Tâche 7) : les constructeurs valent `IndexOnly`.
- ~~**M5** : le contrôle lit le fichier une fois par piste vidéo (relecture des entrées de chaque piste). Toutes les mesures sont à cache de pages chaud ; le coût à froid, ou sur NFS avec plusieurs programmes, n'est pas mesuré.~~ Mesuré à froid (M5, Tâche 21, `11-mesures-m5.md` §8) : contrôle de `uhd_big` 5,2 s (4,2 s à chaud), de `mpts_long` (6 pistes vidéo) 10,0 s (2,9 s à chaud). NFS non mesuré : réinscrit en M7 (« Reports de M5 »).
- ~~**M5** : `close` annule le fichier avant le contrôle de syntaxe (fenêtre de quelques nanosecondes où le contrôle voit une indexation annulée).~~ Traité (M5, Tâche 6).
- ~~**M5** (catalogue) : `syn-events-lost` est déclaré dans le catalogue de `ma-ts` mais émis aussi pour un ES brut.~~ Traité (M5, Tâche 7) : déclaré dans `ma_es::MESSAGES`.
- ~~**Jeu redéfini entre les deux champs d'une entrée** (paire de champs, PAFF ou MPEG-2 en images de champ) : `au_syntax` et `au_data` chargent la dernière ligne `param_sets` dont l'image est ≤ N. Si un SPS ou un PPS de même identifiant arrive entre les deux champs de l'entrée N, sa ligne porte l'image N : le 1er champ est alors lu avec le jeu du 2d, alors qu'il dépendait du jeu d'une entrée précédente. Raisonnement seul, jamais vu ; la correction (charger les jeux de l'entrée dans l'ordre du flux, champ par champ) touche la règle d'interprétabilité et n'a pas été faite à la fusion. Non traité par la branche `fix/m4-mineurs` (évalué) : il faudrait bâtir le contexte des seuls jeux des entrées précédentes (lignes en vigueur à N − 1) et laisser les unités de paramètres de l'AU s'appliquer dans l'ordre du flux, tout en montrant à l'arbre de gauche les lignes de l'entrée N (test `redefined_sps_shows_the_set_in_force_at_each_image`) : deux jeux de lignes par appel (requête du magasin et API de `au_syntax`/`au_data` à changer), et l'interprétabilité jugée sur les unités de l'AU qui précèdent la 1re tranche, et non plus sur les lignes (différent quand une ligne de l'entrée N n'est pas dans les octets de son AU). Décision de conception à prendre avec l'API de requêtes (M5), où le contrat des lignes `param_sets` visibles est déjà à reprendre.~~ Traité (M5, Tâche 5, D10) : `au_syntax` et `au_data` reçoivent deux jeux de lignes, `before` (en vigueur à N − 1) et `own` (portées par l'entrée N) ; l'interprétabilité se juge sur les unités qui précèdent la 1re tranche.
- **Jeux de paramètres** : un PPS reçu avant son SPS garde un arbre partiel (relu avec le SPS en vigueur à sa réception, D3) et n'est jamais recontrôlé pour les points qui dépendent du SPS (QP bas, tiles, niveau de fusion) ; visible sur un flux conforme (`VPSSPSPPS_A_MainConcept_1`). Non traité par la branche `fix/m4-mineurs` (évalué) : recontrôler à l'activation demande de garder les octets de chaque PPS dans le découpeur, de relire le PPS sous le SPS de la tranche (ce qui change le contexte, donc la lecture des en-têtes de tranche suivants et l'index au niveau `Full`), de n'émettre que les fautes situées après le point d'arrêt de la 1re lecture (anti-flood D4), et surtout de changer la règle D3 (PPS relu sous le SPS de sa réception) pour l'arbre à la demande, sans quoi une faute émise tomberait dans la feuille opaque de l'arbre affiché. Changement de règle visible : à décider par le porteur. Laissé par la branche `fix/dette-post-m5` (décision D3 du porteur). ~~Un jeu stocké d'exactement 64 Kio est lu comme coupé.~~ Traité (branche `fix/dette-post-m5`) : un jeu qui atteint sa borne de garde est lu coupé et signalé (`syn-unit-too-long`) dès l'indexation, comme sa copie stockée à la demande (`kept_whole`) ; à la demande, un GOP MPEG-2 est jugé coupé à sa propre borne (4 Kio) et non à 64 Kio. ~~Un type de NAL VCL HEVC réservé pris comme 1re tranche rend l'image non interprétable.~~ Traité (branche `fix/dette-post-m5`) : les types VCL réservés (10 à 15, 22 à 31), que le décodeur ignore (§7.4.2.2), ne sont plus des tranches (`is_slice`) : ni ouverture d'image, ni 1re tranche à la demande.
- ~~**MPEG-2** : des `user_data` qui changent après chaque `sequence_header` rendent le bloc de séquence « changé » à chaque séquence : ses fautes sont ré-émises et une ligne `param_sets` est ajoutée par séquence. Touche le rapport et la taille de la base sur du MPEG-2 de diffusion réel.~~ Traité (branche `fix/m4-mineurs`) : l'empreinte du bloc (`ma-es/src/mpeg2.rs`) porte sur le `sequence_header` et ses extensions, sans les `user_data`. Les fautes d'un `user_data` du bloc sont émises à sa lecture, comme celles d'un `user_data` d'image (D4 b), même dans un bloc tenu pour identique. Contrepartie, écrite dans l'en-tête du module : le bloc stocké garde les `user_data` de sa 1re réception (l'arbre de droite de l'image montre ceux de son AU).
- **M9** : `ue` hors plage sans faute : `vps_num_layer_sets_minus1` (> 1023), `vps_num_hrd_parameters`, `chroma_qp_offset_list_len_minus1` (> 5). Le premier donnait l'arbre non borné corrigé à la fusion (borne de nœuds) ; la faute reste à poser.
- **Clauses citées non vérifiées sur les textes** : H.264 (édition 2021), H.265 (V8, annexe A.2), ASO (10 §8), et `syn-unit-too-long`, qui cite §7.3.2 pour une borne de l'analyseur. Relire chaque clause citée contre les normes : elles sont montrées à l'utilisateur.
- **M6** : `syn-trailing-bits` a un `value` à double sens (bit lu, ou nombre d'octets restants) ; le code d'aspect 1 s'affiche « 1:1 », ambigu entre SAR et DAR ; les noms de `nal_unit_type` H.264 sont de la prose anglaise (« non-IDR slice », « filler data ») en `Interp::Name`, hors de la définition de D7 (nom normatif) : en faire des identifiants de message, ou l'accepter.
- ~~**Un seul code de lecture par élément** : `first_mb_is_zero` et `slice_type_of_cut` (`ma-es/src/h264.rs`) relisent `first_mb_in_slice` et `slice_type` avec un `BitReader` nu, hors de `ma-h264` ; exception nommée dans l'en-tête du module. À rendre à `ma-h264` (lecture d'une tranche coupée avant `pic_parameter_set_id`).~~ Traité (branche `fix/m4-mineurs`) : `ma_h264::slice_start` lit ces deux éléments avec le code de l'en-tête de tranche (`start`, `ma-h264/src/slice.rs`) ; le découpeur l'appelle, l'exception est retirée de l'en-tête du module.
- ~~**Tests manquants** : tête de segment de PTS à plusieurs points de reprise, et à point de reprise non IDR, non testées (le recalage d'une tête au début du flux sur le 1er PTS réel est un changement de comportement, 10 §4.2).~~ Traité (branche `fix/m4-mineurs`) : `segment_head_with_two_raps_is_reanchored_as_a_whole` et `segment_head_with_a_non_idr_rap_is_reanchored` (`ma-ts/src/index.rs`, tests seuls, calcul de l'index inchangé) ; aucun défaut révélé.
- **Tests manquants** (restent) : aucun PAFF dans le corpus généré (couvert par les flux de conformité seulement) : `cargo xtask corpus gen` encode avec `libx264`, qui ne code l'entrelacé qu'en MBAFF (`+ildct+ilme`), pas en champs séparés ; un PAFF généré demanderait un autre encodeur ou un flux fabriqué. Laissé (branche `fix/dette-post-m5`) : aucun encodeur H.264 de `ffmpeg` disponible ne code en champs séparés de façon reproductible (`libx264` : MBAFF seul ; `h264_nvenc`, `h264_vaapi`, `h264_qsv` : selon le matériel), et un flux PAFF décodable fabriqué demanderait d'écrire un encodeur ; les flux de conformité PAFF restent la couverture. ~~Chemin d'empoisonnement du parcours de POC et règle « perdu » en HEVC non testés.~~ Traité (branche `fix/dette-post-m5`) : `poisoned_poc_walk_is_forgotten` (`ma-open/src/syntax.rs`) et `hevc_poc_walk_is_lost_until_an_idr` (`ma-es/tests/synthetic.rs`), discriminants (mutations tuées : verrou empoisonné repris tel quel ; perte jamais posée, posée par toute image, BLA sans remise à zéro).
- ~~**Outillage** : aucune cible de fuzzing n'atteint les chemins à la demande (`au_syntax`, `au_data`, `PocWalker`, grilles, construction de `SeqInfo`), qui lisent pourtant les octets du fichier (une passe de 204 000 mutations sans panique à la revue finale) : ajouter une cible `es_syntax`.~~ Traité (branche `fix/m4-mineurs`) : 13e cible `es_syntax` (`ma_fuzz::run_syntax`, dans `TARGETS` et le fuzzing court de la CI) ; 1er octet : norme, jeux d'amorce du corpus, jeux tirés de l'entrée ; amorces : début des ES vidéo du corpus (10 §6).
- **Outillage** (restent) : ~~l'invariant de rattachement des fautes du fuzzing est faible quand une faute se déplace sur un champ qui en porte déjà une autre au même bit.~~ Traité (branche `fix/dette-post-m5`) : le nœud doit porter la règle de la faute ou d'une faute posée **après** elle au même bit (`designates`, `fuzz/src/lib.rs`) ; le corpus accumulé des cibles `syn_*` (17 300 entrées) est rejoué sans écart. Les zéros de fin d'un flux MPEG-2 ne sont pas validés contre `trace_headers`. Laissé (branche `fix/dette-post-m5`) : `trace_headers` ne trace ni l'alignement ni le bourrage (feuille opaque `next_start_code` chez nous, aucun champ chez FFmpeg) : il n'y a rien à comparer ; leur rattachement à la dernière unité est vérifié par `synthetic_headers_match_trace_headers` et `trailing_zeros_are_stuffing_not_faults`.

## Reports de M3

Décidés pendant l'exécution de M3 (`09-mesures-m3.md` §6 à §8) :

- ~~**M5**~~/**M6** : contrôles et débits lancés **à la demande** (règle des 10 % : +98 % et +43 % sur l'indexation de `uhd_big`, 09 §1). L'interface doit proposer ou lancer l'analyse après l'indexation. Revenir au lancement avec l'indexation demande de profiler et réduire le coût par paquet (09 §7). Partie M5 traitée (Tâche 16, option C) : lancement automatique à la fin de l'indexation en VA-API, jamais greffé sur l'indexation ; proposé en décodage logiciel. Reste M6 : voir « Reports de M5 ».
- ~~**M5** : pendant une réanalyse, des requêtes d'index enchaînées sans pause ralentissent la réanalyse de `mpts_long` d'un facteur 6,6 (connexion « requêtes » partagée, hypothèse, 09 §3.2). Piste : une connexion propre aux analyses.~~ Traité (M5, Tâche 3, voie de lecture des analyses ; mesuré en Tâche 21) : facteur 1,02 sur `mpts_long`, 1,05 sur `uhd_big` (`11-mesures-m5.md` §7).
- ~~**M5**~~/**M6** : navigation dégradée en logiciel pendant une analyse (D8 non atteint, 09 §2), à reprendre : priorité ou nombre de fils de la réanalyse en décodage logiciel ; à remesurer en e2e (PERF.JOB.01, M6). Partie M5 traitée (Tâche 10, barrière de navigation `NavGate` ; Tâche 21, mesure) : en logiciel, pas avant p90 ×1,139 (×1,24 en 09). Reste M6 (e2e) : voir « Reports de M5 ».
- ~~**M5**~~/**M6** : clés d'état périmées (PID passé dans un autre programme) gardées en base, à filtrer par l'interface ; 1.1 et 1.2 sans PID (09 §8.5). Partie M5 traitée (Tâches 12 et 16) : le moteur ignore les lignes `tr_states` périmées dans la structure courante. Reste M6 : afficher 1.1 et 1.2, lignes sans PID, gardées.
- **Après le MVP** : limites en débit variable acceptées. Un `discontinuity_indicator` pendant une rafale, ou une fin de flux dense, peut donner un faux 2.3a. Piste : prendre la preuve d'un autre PID de PCR (09 §6).
- ~~**M5** : `messages_at` sans filtre (OFFSET) à 65–86 ms pour la page du milieu à 5 M de messages (remesuré à 78–90 ms à la revue finale), sous 100 ms mais sans marge, contre 0,11 ms en M2b (09 §3.4). Piste : pagination par rang (`seq`) au lieu de l'OFFSET.~~ Traité (M5, Tâche 2, D9 : rang par marques `message_marks`) : page du milieu en 0,22 à 0,31 ms (`11-mesures-m5.md` §6). Sous un autre filtre : voir « Reports de M5 ».
- ~~**M5/M6** (T2) : les groupes et compteurs du rapport sont sommés sur toutes les analyses présentes en base ; à restreindre aux analyses courantes.~~ Traité (M5, Tâche 2) : `RunScope::Current`.
- ~~**M5** (T6) : l'indexeur saute les créneaux à octet de synchro faux ; une image peut être perdue (une sur `tr_sync`).~~ Traité (M5, Tâche 7, D13 amendée) : une suite d'au plus 4 créneaux faux à en-tête cohérent est lue ; l'image de `tr_sync` est retrouvée.
- ~~**M5** (T9) : une même (PID, tranche) peut arriver deux fois ; `INSERT OR REPLACE` garde la seconde et perd une demi-tranche d'information PCR.~~ Traité (branche `fix/dette-mineure`) : la tranche reçue deux fois se fusionne (écarts extrêmes des deux, PCR additionnés, débit moyen le plus récent).
- ~~**M5** (T9) : `mean_rate_window` est plafonné à 10 min sans le dire ; à refuser ou signaler au réglage.~~ Traité (branche `fix/dette-mineure`) : plafond documenté sur le réglage (`MAX_MEAN_RATE_WINDOW`, une valeur plus grande vaut 10 min) ; `TrConfig` n'a pas de validation où le refuser. L'interface (M6) pourra borner la saisie à cette valeur.
- **M6** (T10, C25) : un PID hors programme est rangé sous le premier programme de la PAT ; à confirmer à l'interface.
- ~~**M5** (T10) : sur un MPTS, le sous-ensemble de messages gardé par la sourdine peut varier d'une exécution à l'autre (totaux exacts). Ce n'est plus l'ordre d'un `HashMap` : les occurrences résolues d'un lot sont écrites dans leur ordre d'arrivée (tri par `seq`), les programmes à revoir sont dans un `BTreeSet` et la file des échéances est triée. Reste une dépendance au minutage : pendant une analyse greffée sur l'indexation, une occurrence est résolue (et écrite) au lot où l'image de sa position est publiée, ce qui dépend de l'avancement de l'index. Une réanalyse, faite sur un index complet, n'est pas concernée.~~ Traité (M5, Tâche 16) : le moteur ne greffe jamais une analyse sur l'indexation.
- ~~**M5** (T12) : `run()` rend l'analyse précédente juste après `analyze` (la nouvelle n'est pas encore en base) ; à documenter dans l'API.~~ Traité (M5, Tâches 6 et 16) : `analyze` rend les `(RunKind, RunId)` lancés.
- ~~**M5** (T12, ordonnanceur) : sur E/S lente, des fils de réanalyse remplacés peuvent s'accumuler ; l'attente de l'index sonde toutes les 2 ms.~~ Traité (M5, Tâche 6 pour l'attente, Tâche 10 pour l'admission : une seule passe de fichier à la fois, `MAX_FILE_PASSES = 1`).
- ~~**M5** (T12) : une indexation annulée sans `discard` laisse la réanalyse en `Failed` et non en `Cancelled`.~~ Traité (branche `fix/dette-mineure`) : la réanalyse qui attend l'index finit `Cancelled` (barrières des greffons d'ouverture, ou `TsIndex::pass_cancelled` sans greffon).
- **Après le MVP** (T13, Minor B) : un saut de PCR non signalé pendant une image I peut donner un faux 2.3a à côté du 2.3b vrai (09 §6, limites en débit variable).
- **Après le MVP** (T13) : un trou de 41 à 140 ms sur un PID de PCR hors référence n'est confirmé qu'au PCR suivant (pas de confirmation anticipée) ; en fin de flux VBR avec PCR aberrants, 21 cas sur 495 donnent un faux 2.3a (règle de `finish`, 09 §8.2).
- ~~**M5** : la série `bitrate_series` (`points`) n'est pas bornée ; la plafonner.~~ Traité (branche `fix/dette-mineure`) : `points` plafonné à `MAX_SERIES_POINTS` (4 096, la largeur d'un écran 4K).
- ~~**M5** : API publiques sans appelant à revoir : `TsIndex::first_program`, `generations`, `RunReporter::is_detached`, `ArrivalClock::reference_pid` ; `TrConfig::to_text` rend un `Debug` non relisible ; `TrConfig::enabled` (`[bool; 13]`) est public et indexé par rang. Même chose pour `TsIndex::pcrs` (passe du 2026-12-03), qui charge en mémoire tous les PCR d'un PID, sans borne ; hors tests, seuls l'exemple `index_bench` et la cible de fuzzing `ts_index` l'appellent. À borner par plage ou à retirer.~~ Traité (M5, Tâche 6 pour `TrConfig`, Tâche 7 pour les autres ; `TsIndex::pcrs` remplacé par `Store::pcrs(pid, from, to)`).

## Dette restante (hors jalons)

Points connus rattachés à aucun jalon, non traités par le lot de la branche `fix/dette-mineure` (2026-12-03) :

- ~~**PAT en plusieurs sections** : une PAT dont une section manque n'est jamais complète, et rien ne le signale (`ma-ts/src/structure.rs`, `PatParts::add` et son appel dans `apply`).~~ Traité (branche `fix/dette-post-m5`) : une section déjà reçue qui revient deux fois (deux cycles entiers) alors qu'une autre manque, sans perte sur le PID de la table depuis (paquet perdu, en erreur ou brouillé, CRC faux, section refusée : déjà signalés par leur message), donne `ts-psi-section-missing` (« table incomplète : section N non reçue » ; `table_id`, 1re section manquante, dernière), une fois par version ; la table complétée plus tard est prise en compte ; vaut aussi pour la SDT « actual ». Limites : sur un PID où pertes ou CRC faux (même d'une SDT « other » ou d'une BAT sur 0x11) reviennent plus souvent que tous les deux cycles environ, une vraie section manquante n'est jamais signalée (les pertes le sont par `ts-cc-gap`, `ts-psi-crc` ou le TEI, et la table reste non appliquée) ; une section répétée trois fois dans un cycle (0, 0, 0, 1, 2) donne un faux positif, très rare.
- ~~**`ma_ts::probe` et `NotFound`** : `HeadError::NotFound` ne porte pas l'`io::Error`, le message du système est perdu à la conversion (`ma-ts/src/scan.rs`, `From<HeadError> for OpenError`).~~ Traité (branche `fix/dette-post-m5`) : `probe` rend l'erreur d'ouverture d'un fichier absent telle quelle (`OpenError::Io`, code et message du système).
- ~~**Événements du `Navigator` et du `FrameService` non bornés** : `DecodeEvent::CorruptAu` est empilé sans limite si personne ne lit les événements (`ma-decode/src/navigator.rs`, champ `events` et `record_corrupt`) ; de même, `Published.events` du `FrameService` n'est vidé que par `take_events` (`ma-decode/src/service.rs`).~~ Traité (M5, Tâche 4) : file bornée à `MAX_PENDING_EVENTS` (256) événements non lus ; au-delà, le `CorruptAu` le plus ancien est retiré et compté (`DecodeEvent::Dropped`).
- ~~**Sections courtes sur PAT, PMT et SDT** : une section de table_id 0x00, 0x02 ou 0x42 avec `section_syntax_indicator = 0` (sans CRC) est appliquée si elle est lisible (`ma-ts/src/psi.rs`, `finish` ; `ma-ts/src/structure.rs`, `apply`). Piste : `ts-psi-invalid` pour ces tables en section courte.~~ Traité (branche `fix/dette-post-m5`) : ignorée avec `ts-psi-invalid` (`Section::long`).
- ~~**Discontinuité de PCR décalée d'une AU** : le `discontinuity_indicator` arme le prochain RAP poussé (`ma-ts/src/index.rs`, champ `discontinuity` du constructeur de piste) ; si l'AU que termine ce paquet est un RAP de l'ancienne base de temps, le segment s'ouvre une AU trop tôt.~~ Traité (branche `fix/dette-post-m5`) : l'indicateur garde l'offset de son paquet et attend le 1er RAP commencé à partir de lui (PCR sur le PID vidéo ou sur un PID propre).
- ~~**Amorces des cibles de fuzzing `es_h264`, `es_hevc`, `es_mpeg2`** : l'ES extrait commence par `00`, que la cible prend pour la taille des blocs (un octet) : environ 200 exécutions par seconde. Piste : un octet de sélection en tête de l'amorce (`xtask/src/fuzz.rs`, `write_seed`).~~ Traité (branche `fix/dette-post-m5`) : `ES_CHUNK_SELECTOR` (blocs de 187 octets) en tête des amorces, `es_audio` compris (suivi pour lui de `AUDIO_GAP_SELECTOR`, sans trous).
- ~~**Artefacts de fuzzing anciens** : ceux qui restent dans `fuzz/artifacts/<cible>/` font échouer chaque fuzzing court (`xtask/src/fuzz.rs`, `crash_artifacts`). Piste : ne compter que les fichiers `crash-`, `leak-`, `oom-` et `timeout-` créés pendant l'exécution.~~ Traité (branche `fix/dette-post-m5`) : seuls ces quatre préfixes, modifiés depuis le début de l'exécution (marge d'1 s pour l'horloge grossière du noyau), font échouer (`BUILD.md`).
- **Constats mineurs des revues de M3** : ceux qui n'ont été repris ni dans les commits de la branche `mvp/m3-tr101290-debits` ni dans ces listes n'étaient consignés que dans le registre de suivi (*ledger*) de l'exécution de M3, non versionné, qui n'existe plus. Ils sont perdus ; une relecture de M3 pourrait en retrouver une partie.

## Reports de M2b vers M5

Décidés à la revue finale de M2b :

- ~~**Erreurs du cycle de vie non remontées de bout en bout** : `shared_workspace` jette le `CleanupReport` ; `Workspace::startup_messages` n'est lu par personne, donc `store-workdir-remote` n'atteint pas l'interface ; `MediaFile::close` ignore `Store::remove_failures`. L'API devra rendre ces messages et ces échecs à l'appelant.~~ Traité (M5, Tâche 3 pour le `CleanupReport`, Tâche 11 pour le journal `lifecycle()` du moteur).
- ~~**Erreurs de lecture typées** : `TsAuSource::read` et `EsAuSource::read` emballent une `StoreError` en `IoError::Os(io::Error::other)`, au lieu d'un `FrameError::Io` typé avec une variante `Discarded` (base supprimée).~~ Traité (M5, Tâche 4).
- ~~**`Store::discard` bloquant** : il peut bloquer l'appelant jusqu'à environ 1 s derrière une requête longue sur la connexion `query`. Piste : interrompre la requête (`get_interrupt_handle` de `rusqlite`).~~ Traité (M5, Tâche 3) : `discard` interrompt la requête en cours.
- ~~**Repli `/var/tmp`** : il n'est pas vérifié comme local (un `/var/tmp` sur le réseau n'est pas détecté), et le nettoyage au démarrage ne porte que sur le dossier effectif (les bases laissées dans l'autre dossier, principal ou de repli, ne sont pas nettoyées).~~ Traité (M5, Tâche 3) : repli vérifié comme local, nettoyage sur le principal et sur le repli.
- ~~**Filtre « sans PID »** : `MessageFilter.pids` (`Vec<u16>`) ne peut pas désigner les messages sans PID ; un groupe `(id, pid = None)` ne se déplie donc pas exactement (`ma-store/src/report.rs`). Piste : `Option<u16>`.~~ Traité (M5, Tâche 2).
- ~~**`OpenStatus::Abandoned` sert aussi d'état « rien d'ouvert »** (`Current::new`, `ma-open/src/task.rs`) ; prévoir un état `Idle`.~~ Traité (M5, Tâches 6 et 11) : `Current` supprimé, état `Idle` de la session du moteur.
- ~~**`OpenTask::take` attend sans borne la fin de l'ouverture** (`ma-open/src/task.rs`) : documenter qu'il ne faut pas l'appeler depuis le fil d'interface avant `Ready` ou `Failed`, ou le borner.~~ Traité (M5, Tâche 6) : `OpenTask::take_ready`, qui n'attend pas.
- ~~**Dossier de travail : ancêtres et moment de la vérification** : seul le dossier lui-même est vérifié (lien, propriétaire, droits), pas ses ancêtres, et seulement à l'ouverture de l'espace. Un `MA_WORK_DIR` placé sous un parent où un tiers peut écrire, sans bit sticky, n'est pas protégé : le tiers peut renommer ou remplacer le dossier après la vérification.~~ Traité (M5, Tâche 3) : ancêtres vérifiés (règle assouplie : écart au plan, voir « Reports de M5 ») ; la fenêtre entre la vérification et l'ouverture de la base par SQLite est réinscrite après le MVP.

## Reports de M5

Décidés pendant l'exécution de M5 (`11-mesures-m5.md`, registre d'exécution de M5), non traités dans la branche `mvp/m5-moteur-applicatif` :

- **M6** (PERF.JOB.01, e2e) : navigation en décodage logiciel pendant une analyse. La barrière de navigation et son plancher de progression (D5 amendée) laissent en logiciel un pas avant p90 à ×1,139, p99 à ×1,124 et un pas arrière p90 à ×1,143, avec 48 pas avant lents contre 25 (`11-mesures-m5.md` §2 ; ×1,24 et ×1,26 sans barrière en 09). Compromis voulu : sans plancher, les passes de fond gelaient sous navigation continue. À remesurer en e2e ; piste : un plancher qui dépende du mode de décodage.
- **M6** : proposer le lancement des analyses quand `Event::AnalysisAvailable` arrive. En décodage logiciel, le moteur ne les lance pas (option C) ; en VA-API, il les lance à la fin de l'indexation.
- **M6** : transport des pixels (`frame://`) à partir de `Engine::frame_pixels`, et des octets d'une AU à partir de `Engine::syntax_bytes`. `syntax_bytes` ne répond qu'après un `syntax_frame` de la même image (cache de session rempli par sa tâche) ; sinon `NotReady { AuNotLoaded }`.
- **M6** (RPT.TABLE.01) : le critère cite « les 12 messages du TS de référence », mais `ts_ref` n'a **aucun** message (relevé en Tâche 17). Le test `unit` vérifie les six colonnes sur tous les messages de `ts_ref` (aucun), et aussi sur `tr_cc`, qui en a. Critère à reformuler par le porteur ; statut inchangé.
- **M6** : `Store::message_counts_by_node` ignore la recherche plein texte du filtre (`f.text`) : l'état agrégé des nœuds de l'arbre ne suit pas la recherche. À écrire dans le contrat de l'interface.
- **M6** (indexation par le moteur) : ×1,108 face à `index_bench` sur `uhd_big` (fin vue par l'événement ; +11 % de CPU dans le fil `ma-index`, cause non localisée sans `perf`), écart accepté (`11-mesures-m5.md` §3). `session()` coûte environ 3 ms de CPU par appel pendant l'indexation : l'interface suit les événements et ne relit pas `session()` en boucle. Profil `perf` à faire quand les droits seront disponibles.
- **M6** (vignettes) : un lot de vignettes lointaines déplace l'unique session de décodage du navigateur ; le pas avant qui sort ensuite du cache prend environ 210 ms (p99 213 à 214 ms, lots de 8 vignettes tous les 10 pas, `11-mesures-m5.md` §9), au-delà des 100 ms de PERF.STEP. Le réarmement du préchargement existe déjà et ne suffit pas. Pistes : vignettes demandées par l'interface au repos, ou session de décodage réservée aux vignettes (2e décodeur, exclu par la spec de M5 §3.3).
- **Pour information** (`mpts_long`) : deux rapports de navigation au-dessus de 1,10 face à `engine_bench`, sous la milliseconde en absolu : pas arrière p90 ×3,95 (0,36 contre 0,09 ms), pas avant p99 ×1,101 (0,37 contre 0,34 ms) (`11-mesures-m5.md` §3). Aucune action.
- **M7** : contrôle de syntaxe à froid sur NFS avec plusieurs programmes. Le montage de 07 §2 n'était pas disponible en Tâche 21 (`11-mesures-m5.md` §8) ; à froid sur disque local, le contrôle de `mpts_long` prend 10,0 s (2,9 s à chaud).
- **Après le MVP** (D9) : rang d'une ligne du rapport sous un filtre de gravité, de famille, de PID ou de texte : `OFFSET` sur l'ensemble filtré. Page du milieu à 33 à 34 ms sous un filtre de gravité qui garde 2,5 M de lignes, contre 0,22 à 0,31 ms sans filtre (`11-mesures-m5.md` §6).
- **Après le MVP** : fenêtre entre la vérification du dossier de travail et l'ouverture de la base par SQLite (Tâche 3), non mesurable par un banc ; avec elle, les dossiers créés avant le contrôle des ancêtres.
- **M8** : `report.mute_after` ne s'applique qu'à l'ouverture suivante (l'option est fixée à la création de la base, D15).
- **Après le MVP** (décision du porteur, 2026-12-08) : fichiers sans vidéo (radio). Aujourd'hui, un TS sans piste vidéo est refusé (`NoVideo` ⇒ `Unsupported`) ; la branche de lancement des analyses sans vidéo (traitée en `Software`) existe déjà dans `ma-engine/src/launch.rs`.
- **Après le MVP** (`ma-tr101290`, mode `WithIndex`) : une occurrence qui ne se résout pas garde la retenue des sorties jusqu'à la fin de la passe, et au plafond des sorties retenues les premières images peuvent être perdues. Mode non utilisé par le produit (le moteur lance les analyses en passe séparée).
- **Outillage et M6** (NAV.MODE.01) : le mode RAP retient toute image où le décodeur peut démarrer, I MPEG-2 à GOP ouvert comprises (décision du porteur, 2026-12-08 ; NAV.MODE.01 reformulée en conséquence). Le corpus généré n'a pas de MPEG-2 à GOP ouvert : ce cas n'est couvert que par des index synthétiques. Fichier à ajouter au corpus, et vérification au niveau `ui` en M6.
- **Écarts au plan de M5**, consignés :
  - Tâche 3 : règle des ancêtres du dossier de travail **assouplie** : un ancêtre de l'utilisateur inscriptible par le groupe est admis aux mêmes conditions que le dossier principal (groupe privé de l'utilisateur, sans ACL, comptes locaux : le `~/.cache` en 0775 d'un umask 002 sous Ubuntu) ; seuls l'utilisateur ou root peuvent alors renommer ou remplacer un composant.
  - Tâche 4 : `TsAuSource::for_video` **supprimé** (et non rendu `pub(crate)`) : sans appelant, il portait un défaut (santé de la source non partagée).
  - Tâche 7 : D13 lit une suite bornée de créneaux à synchro faux (`MAX_BAD_SYNC_RUN = 4`), et non un créneau isolé (note datée dans le plan).
  - Tâche 12 : les indicateurs TR allument l'état d'un nœud sans s'ajouter à ses compteurs (note datée dans le plan).
  - Tâche 21 : D5 amendée (barrière en décodage matériel, plancher de progression de 32 Mio ou 100 ms) ; note de D14 close, défaut gardé ; `MAX_NAV_SCAN` abaissé à 2^18 (0c08ad5).
  - Tâche 10 : D4 amendée : un 6ᵉ fil `ma-sched-tick` émet la progression des tâches au moins une fois par seconde ; `MAX_FILE_PASSES` est compté par moteur (toutes sessions confondues).
  - Tâches 9 à 11 : D6 amendée : un débordement vide aussi les derniers états fusionnés ; les fins de tâche restent dans `jobs()` tant qu'elles ne sont pas lues ; `session()` garde la dernière session, échouée comprise, jusqu'à l'ouverture suivante ; `lifecycle()` garde 256 messages.
  - Tâche 16 : option C amendée : `Always` lance sans attendre le mode de décodage ; une session sans piste vidéo, ou avec `hw_decode = off`, est traitée en `Software`.
  - Tâche 17 : la sous-famille d'un message TR 101 290 est sa priorité (« p1 », « p2 ») ; le code de l'indicateur est porté à part (`ReportRow.indicator`).
  - Tâche 18 : méthodes globales sans `SessionId` (`open`, `session`, `lifecycle`, `settings`, `set_settings`) ; `set_settings` applique la valeur en mémoire et écrit le fichier sur le fil `ma-settings` (règle des 100 ms).
  - Tâche 18 : enregistrements du mock au format compact, accepté par le porteur le 2026-12-11 (au lieu du JSON indenté de 2 espaces).
  - Toutes ces décisions ont une note datée dans le plan de M5.

### Mineurs de revue

Constats mineurs des revues des tâches de M5, ni corrigés pendant l'exécution ni par la Tâche 22 (tableau complet dans le registre d'exécution, non versionné). Un constat par ligne, avec sa raison et son jalon.

**`ma-store`**
- Recherche de marque en `ORDER BY k DESC LIMIT 1` sur la clé `(run, k)` : coût en nombre de marques au-delà de `seq`, mesuré à 0,22–0,31 ms la page à 5 M de messages. **Après le MVP** (index sur `(run, seq)` si un fichier plus grand le demande).
- `AccountSources::read` lit par chemin et non par descripteur (exposition limitée). **Après le MVP.**
- `CleanupReport::failed` confond dossier refusé, illisible et échec de nettoyage : l'interface ne peut pas les distinguer. **M6.**
- Voie `Lane::close` (fermeture d'une connexion de lecture) : boucle sans borne sur le fil `ma-reaper` tant qu'une lecture tient la connexion (la voie de navigation n'est pas interruptible ; ses lectures sont ponctuelles). **Après le MVP.**
- Test d'intégration d'un parent en 0775 (groupe privé) absent : couvert par les tests unitaires de `ma-store`, la CI met son dossier en 0700. **Outillage.**
- Proptest `row_lookup_matches_offset_on_random_runs` : lots tirés dès 1 message (la revue demandait au moins 64). **Outillage.**
- Test de minutage de 20 ms (groupe `serial-timing`) possiblement instable sous charge. **Outillage.**
- Filtres `serial-timing` de `.config/nextest.toml` en nom nu : un test interne (`module::tests::nom`) n'y correspondrait pas. Vérifié en Tâche 22 : les 83 filtres désignent un test existant. Garde automatique à ajouter. **Outillage.**

**`ma-decode`**
- Le réarmement du plan relance aussi des sens `OutOfRange` (inoffensif). **Après le MVP.**
- `far_backward_jump_prefetches_forward` dépend du minutage. **Outillage.**
- `near_requests_do_not_undo_the_prefetch` passerait sans réarmement (couvert au niveau `Plan` seulement). **Outillage.**
- Course improbable dans `near_requests_yield_to_explicit_ones`. **Outillage.**
- Test N1 du service (Tâche 14) dépendant du minutage. **Outillage.**
- « Erreur, jamais une autre image » sur un changement de taille hors RAP : affirmation non testée côté décodeur. **Outillage.**
- Test de changement de taille : fichier de corpus `h264_size_change` à ajouter au lieu d'un appel à `ffmpeg` dans le test. **Outillage.**

**`ma-open`**
- `EsFile::source()` : santé non partagée entre les sources d'un même fichier. **M8** (avec la factorisation de `TsFile` et `EsFile`).
- Attente du verrou du parcours de POC sans annulation (la requête est différée au-delà de `QUERY_BUDGET`). **Après le MVP.**
- Parcours de POC : jeux hors AU au milieu d'un parcours ignorés, lignes hors AU des entrées parcourues absentes (préexistant). **Après le MVP.**
- Position des octets d'une unité dans les paquets TS : repli « paquet inconnu », ligne placée avant le 1er octet dans le paquet de début, `span` absent. **Après le MVP** (M10, vue hexadécimale d'un TS).
- Entrée tronquée traitée trop prudemment (POC du GOP perdu, séquence et grilles masquées), flux hostiles seulement. **Après le MVP.**
- `SyntaxEvents` : éviction possible sur flux hostile. **Après le MVP.**
- `check.rs` : même motif `SyntaxEvents`, non relu. **Après le MVP.**
- Verrou `rate` tenu pendant la sonde de la fréquence d'images. **Après le MVP.**
- `au_info` lu deux fois par requête (coût seul). **Après le MVP.**
- `SyntaxAnalysis::wait(t)` interroge `info()` toutes les 5 ms jusqu'à l'échéance si l'écrivain est bloqué. **Après le MVP.**
- Génération saturée à `u32::MAX` (inatteignable). **Après le MVP.**
- `SyntaxAnalysis::cancel` valide en base avant `STOP_BUDGET` : la borne de 500 ms n'est pas garantie si l'écrivain est lent (mesuré : 14 à 36 ms, `11-mesures-m5.md` §5). **M7** (à remesurer en e2e sur E/S lente).
- `uncommitted_entry_is_not_answered` dure 10 s. **Outillage.**
- Le test « < 100 ms » des parcours ne parcourt plus. **Outillage.**
- `cancel_index_keeps_the_published_index` dépend de la taille de `ts_cbr25`. **Outillage.**
- `take_ready_never_waits` bornée à 10 ms. **Outillage.**
- Test de file d'attente d'environ 5 s. **Outillage.**

**`ma-ts` et `ma-es`**
- ~~Indexeurs : événements datés avant les frontières du même `push` (éviction, préexistant). **Après le MVP.**~~ Traité (branche `fix/dette-post-m5`) : la borne de la file s'applique après l'ajout des entrées du même `push` (`SyntaxEvents::bound`, index TS, ES brut et contrôle).
- Point de reprise HEVC (SEI « recovery point ») non relevé comme RAP : seul H.264 donne `RapKind::Recovery` (la doc de `NavMode::Rap`, qui dit « H.264 », est exacte). **Après le MVP.** Laissé (branche `fix/dette-post-m5`) : nouvelle conception, pas un défaut ; `recovery_poc_cnt` se compte en POC (signé), alors que l'index résout un point de reprise en images de référence (`frame_cnt`, R16), et la navigation devrait vérifier que le décodeur sort des images justes à partir d'une image I non IRAP HEVC.
- ~~Branche « lisible » de la relecture sans historique (TEI, `afc` 0) testée sans `read_es`. **Outillage.**~~ Traité (branche `fix/dette-post-m5`) : `read_es` d'une plage qui commence au créneau faux rend l'image s'il est lisible, la fin seule (depuis le 2e paquet) s'il est TEI ou `afc` 0 (`bad_sync_slot_without_history_is_read_only_if_readable`, vérifié par mutation dans les deux sens).
- ~~`self.last` de l'indexeur sans test. **Outillage.**~~ Traité (branche `fix/dette-post-m5`) : entrée close sur un créneau faux et suivie d'une perte, avec des octets parasites hors grille plus tôt : la perte garde le numéro de l'assemblage en direct (`loss_after_an_entry_closed_on_a_bad_sync_slot_keeps_its_number`). Le test a révélé un défaut, corrigé : un créneau faux dernier avant la borne du 1er balayage, dont la charge utile contient un 0x47, était perdu par la relecture (reprise jugée sur une fenêtre tronquée) alors que l'indexation le lit ; la relecture reprend alors au créneau avec la fenêtre entière (`SYNC_RUN - 1` paquets vus au-delà, sans être lus).
- ~~Bits 4 à 7 du sélecteur de la cible de fuzzing réutilisés. **Outillage.**~~ Traité (branche `fix/dette-post-m5`) : `es_audio` lit la taille des blocs dans son 1er octet (comme `es_h264`, `es_hevc`, `es_mpeg2`, qui n'en lisent pas d'autre) et les trous dans un 2e (bit 0, bits 1 à 3) ; ses amorces commencent par `ES_CHUNK_SELECTOR` (blocs de 187 octets) puis `AUDIO_GAP_SELECTOR` (sans trous).

**`ma-engine`**
- Réglages : collision d'extensions normalisées silencieuse, extension vide gardée. **M6** (saisie des formats dans `Settings`).
- Réglages : clés inconnues perdues à l'écriture (D7). **Après le MVP.**
- Réglages : fichiers temporaires orphelins après un arrêt brutal. **Après le MVP.**
- `lifecycle-search-rebuild-failed` ne porte pas la cause de l'échec. **M6.**
- Erreurs de lecture `Truncated` ou `Modified` après une annulation : la tâche finit `Failed`, non `Cancelled` (règle de la Tâche 11). **M6** (affichage à confirmer).
- `index_complete` exécuté sur le fil appelant quand `cancel_job` lâche une garde d'index déjà complet. **M6** (à mesurer face à la règle des 100 ms).
- Clone de `TsStructure` toutes les 50 ms dans `index_work`. **M6** (avec le profil `perf` de l'indexation).
- Coût de l'agrégat de l'arbre sur `mpts_long` non mesuré. **M6.**
- `syntax_frame` échoue entièrement si la lecture des offsets d'un jeu échoue (à dégrader en « offset inconnu »). **M6.**
- Page du rapport : `frame_at` relu pour chaque ligne sans position d'image (`report.rs`, `Locator::frame`), sans cache par page. **M6**, si la page du rapport le demande.
- Annulation d'une tâche bloquée sur la voie « requêtes » : elle n'est vue qu'après la lecture en cours. Pendant la lecture, le jeton n'est consulté que par `frames_window`, `syntax_frame` et `frame_data` (`alignment` le consulte après son calcul) ; toute autre requête différée annulée est relabellisée `Cancelled` après sa lecture (`Scheduler::query`), sans rendre sa valeur. Une requête SQL en cours n'est interrompue que par la fermeture de la base. **M7** (à mesurer en e2e).
- `alignment` sans jeton d'annulation : une tâche annulée pendant son calcul finit `Cancelled` après coup, sans rendre sa valeur (documenté dans `syntax.rs`). **Après le MVP.**
- `shutdown` appelé depuis un fil de l'ordonnanceur attend 500 ms et se déclare bloqué (exclure le fil courant). **Après le MVP.**
- Second `shutdown` muet. **Après le MVP.**
- `Raps.known` non borné sur un flux presque tout en points de reprise (environ 30 Mo, pathologique). **Après le MVP.**
- Cache des bouts de navigation à une place. **Après le MVP.**
- Copie `Vec` → `Arc` d'une AU (double allocation passagère). **Après le MVP.**
- AU seule de plus de 64 Mio gardée dans le cache d'octets (inatteignable). **Après le MVP.**
- Panique d'un indexeur vue comme `Io { Other }` (existant). **Après le MVP.**
- Progression `complete = true` de l'indexation retirée avec la session close. **Après le MVP.**
- Macro d'extraction des variantes de `JobResult` (`into_<variant>`). **Après le MVP.**
- Borne basse du test de cadence des événements dépendante du temps. **Outillage.**
- Deux tests d'environ 1,2 s hors `serial-timing`. **Outillage.**
- Test de mises à jour concurrentes probabiliste. **Outillage.**
- Propriété `clamped_tr_settings_always_validate` peu discriminante. **Outillage.**
- Tests de droits muets sous root. **Outillage.**
- Course des compteurs du rapport sans test. **Outillage.**
- Test de course de `syntax_frame` strict (suppose l'image 10 publiée). **Outillage.**
- `FakeMedia` (tests) ne décrit pas `au_delay` : la source est celle passée au moteur. **Outillage.**
- Test `exhausted_temp_names_fail` (`export/atomic.rs`) : partage le compteur global `COUNTER` avec les autres tests du même processus ; instable sous `cargo test`, stable sous nextest (un processus par test, ce que la CI utilise). Correction : verrou de test ou compteur injectable. **Outillage.**
- Décodeur réellement bloqué (pilote VA-API pendu) : l'arrêt du fil d'images (`ma-frames-stop`) ou l'abandon d'un service remplacé (`ma-svc-drop`) laisse un fil détaché par blocage, pour que la fermeture du média ne fasse pas la queue derrière lui ; chaque reconstruction du service (réglage, changement de piste) crée aussi un fil court au lieu de passer par `ma-reaper`. **Après le MVP.**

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
