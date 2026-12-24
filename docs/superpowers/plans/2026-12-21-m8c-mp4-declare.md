# M8c — MP4, déclaré contre mesuré : plan de mise en œuvre

> **Pour les agents d'exécution :** SOUS-COMPÉTENCE REQUISE : superpowers:subagent-driven-development (recommandé) ou superpowers:executing-plans, tâche par tâche. Les étapes se cochent (`- [ ]`).

**Objectif :** comparer ce qu'un MP4, MOV ou fMP4 déclare (drapeaux de synchronisation, `avcC`/`hvcC`, `tkhd`, entrée d'échantillon, `pasp`, `colr`, durées, `elst`, `btrt`, `esds`) à ce que son flux contient (vrais points d'accès, SPS/PPS/VPS et VUI, échantillons mesurés), dans une sous-famille « déclaré/mesuré » de la famille `MP4`, et construire avec `cargo xtask corpus gen` un fichier fautif par contrôle MP4 (M8b et M8c). En plus (demande du porteur du 2026-12-23) : « Télécharger puis ouvrir » une URL, ressource seule ou copie locale d'un contenu HLS (`NET.DL.01`, `NET.DL.02`), et l'enquête sur le saut « Aller à » perdu de la campagne de M8b.

**Architecture :** `ma-bmff` reste sans codec : il lit en plus les champs déclarés (`pasp`, `colr`, `btrt`, débits d'`esds`, compatibilité d'`hvcC`, source des drapeaux de synchronisation) et porte le calcul des débits mesurés (`rates.rs`, partagé par le corpus et le contrôleur). `ma-es` rend, sans conteneur, ce qu'un jeu de paramètres déclare (`StreamDecl`). La comparaison vit dans le lecteur BMFF de `ma-open` (`bmff/declared.rs`, `DeclaredChecker`), nourri pendant l'indexation de M8b (`bmff/media.rs`) par ce qui y est déjà lu (tables, têtes d'échantillons, jeux de paramètres du découpeur) : aucune passe de plus sur le `mdat`. Les constats passent par `to_message` de M8b ; un message par (période, piste, sorte de divergence), avec un compte et la 1re occurrence. L'injecteur est un réécrivain de boîtes dans `ma-testkit` (corrections des tailles et des offsets), piloté par des recettes nommées du manifeste du corpus. Le téléchargement est un fil dédié du moteur (`ma-net` écrit le corps sur disque par blocs ; `ma_open::ott::copy` copie un contenu HLS), hors de toute session ; l'interface ouvre ensuite le fichier ou le manifeste local par le chemin d'ouverture existant.

**Pile :** Rust 2024 (workspace existant), aucune dépendance nouvelle ; FFmpeg (corpus et oracles de test seulement), React + TS (app/), Fluent, Vitest.

**Spec :** `docs/superpowers/specs/2026-12-19-m8-ott-mp4-design.md` (§4 ligne « M8c », §3.4, §3.5, §6 à §10). Exigences : `requirements/m8/mp4.yaml`, section « M8c » (`MP4.DECL.01` à `MP4.DECL.06`, validées par le porteur le 2026-12-21) ; `requirements/m8/telechargement.yaml` (`NET.DL.01`, `NET.DL.02` en M8c, validées par le porteur le 2026-12-23 ; `NET.DL.03` sert à M8d). Plan amont dont M8c consomme les noms : `docs/superpowers/plans/2026-12-21-m8b-mp4.md`.

**Point de départ :** plan écrit le 2026-12-21, avant M8b, puis **recalé le 2026-12-24 par la Tâche 0** sur le code fusionné de M8b (`main` `a47b127`) : les noms ci-dessous sont ceux du code. Les numéros de ligne ne sont que des repères : on cherche par nom.

## Recalage après M8b (Tâche 0)

Source : pré-vol `.superpowers/sdd/2026-12-21-m8c-mp4-declare/preflight.md` (31 constats, F1 à F29, F35, F36 ; F30 à F34 non attribués), adopté par le Ruling 1 du journal. Constats appliqués à ce texte :

- **F1** `BoxTree::node_at(&BoxPath)` existe : la nouvelle méthode s'appelle `node_starting_at(offset)` (T1, T4).
- **F2** `Track.width`/`height` = partie entière du 16.16 de `tkhd` : aucun champ ajouté à `movie.rs` (T1, T5).
- **F3** `tables(&[(u32, &SampleTables)])`, appelée dans `check_film` après `check_movie` avec les mêmes `pairs` (T4).
- **F4** points d'appel dans `bmff/media.rs` (`resolve_next`, `table_sample`, `take_events`, `check_film`, `new_init`, `read_fragments`, `index_all`, `run`), pas `index.rs` (T4, T5).
- **F5** `to_message(f, segment, decode_idx, &pass.declared)` ; le contrôleur est le champ `Pass.decl_check` (T4).
- **F6** aucun crochet « arrêt après un lot » : source à barrière `Gated` déplacée dans `crates/ma-open/tests/common/gated.rs`, annulation par `cancel_index` (T4, T6, T7, point d'attention 2).
- **F7** `OpenOptions.declared` → `BmffReader.declared` → `PassSettings.declared` ; réglage posé par `Engine::registry()` (T4, T7).
- **F8** test `catalog_is_complete` ; onze `pub(crate) const MP4_DECL_*` dans `MESSAGES` (T4).
- **F9** chaque id `mp4-*` des deux catalogues classé : `NOT_CONTROLS`, recettes, ou `NOT_INJECTED` ; huit recettes ajoutées (T9).
- **F10** corpus à 75 entrées (75 → 79 en T2) ; trois listes BMFF figées (13 → 17) ; `manifest.ts` sans compte ni changement (T2, T9).
- **F11** recettes BMFF dans `xtask/src/corpus/mp4.rs` ; empreinte = champ `fingerprint` vérifié par `check_fingerprint` (T2, T9).
- **F12** au manifeste, `rows` = une chaîne par ligne, `bytes` = chaîne hexadécimale (lisibles par `manifest.ts`) (T2, T9).
- **F13** ouverture d'une variante par `Registry::open_variant` (T5, T9).
- **F14** tests de réglages dans `crates/ma-engine/src/settings.rs` (`mod tests`), bornes dans `bounds()` (parcourue par `clamp_table`) et `clamp`, constantes exportées par `api/ts.rs` (T7).
- **F15** clés `set-mp4-*`, `NumField` à `max: U8_MAX`, bornes ramenées par le moteur, tests dans `SettingsDialog.m8.test.tsx` et `model.test.ts` (T8).
- **F16** aucune clé `report-sub-mp4-*` lue par l'interface : test du `datalist` du filtre, sans test de libellé (T4, T8).
- **F17** `row.frame.map(|f| f.decode_idx)` (T4).
- **F18** le découpeur ne rend pas un jeu identique ; `count` de `inband_sps_differs_lists_fields` = échantillons synchrones de la vidéo (T5).
- **F19** `Context::parse(u, true, &mut Fast)` ; champs du `Vui` remplis à côté de `matrix_coefficients` (T3).
- **F20** vidéo chiffrée typée I/P par `table_sample` depuis ses tables (voir ajout e).
- **F21** sens de `rap: Option<RapClass>` écrit (`Some(RapClass::None)` contre `None`) (T4).
- **F22** `video_sample` sans `SyncDecl` : le contrôleur range les plages de `FlagSource` à `fragment`/`set_movie` (T1, T4).
- **F23** `mp4x_box_flags` = `stts` `flags` := 1 ; `mp4x_box_limit` faisable (17 `udta` imbriquées), aucun `NOT_INJECTED` prévu (T9).
- **F24** document de mesures `docs/20-mesures-m8c.md` (19 pris) (C7, T10).
- **F25** `PERF.MP4.OPEN.01` déjà hors seuil depuis M8b (11,1 %) : cible de T10 réécrite (voir Ruling 6).
- **F26** forme réelle : `framer_with(codec, FramerOptions { syntax: SyntaxLevel::IndexOnly, .. })` (T0).
- **F27** test « trun synchrone » sur un fMP4 construit (`Layout::Fragmented`, `DefaultsIn::Trun` depuis la revue, I2) ; T2 relève où FFmpeg pose les drapeaux de `fmp4_decl` (T2, T4, T9).
- **F28** `BoxEdit`/`BoxEditError` au lieu de `Edit`/`EditError` (collision avec `ma_bmff::Edit`) (T2, T4 à T7, T9).
- **F29** `SlidingMax` et `avg_bitrate` dans `crates/ma-bmff/src/rates.rs` (T1), appelés par la recette `mp4_decl` (T2) et le contrôleur (T7).
- **F35** `HlsSpec::fmp4("hls_cmaf", 1, 5)` à `map_change_at: Some(3)` : 2e init = variante 1 (320×180) (T5).
- **F36** segments de `hls_cmaf` : `v0/seg3.m4s`, init `v0/init_0.mp4` (T9).

Corrections de la revue de la Tâche 0 (`task-0-review.md`, Ruling 9), appliquées à ce texte :

- **I1** annulation derrière `Gated` : `cancel_index()`, **puis** levée de la barrière (`Gated::release`), puis `wait_pass_end(10 s)` (T4, T6, T7) ; sinon la passe reste bloquée dans `read_at`.
- **I2** `trun_marks_non_idr_sync_error` : `DefaultsIn::Trun` (`DefaultsIn::Tfhd` exige des échantillons de même taille, `bmff.rs:808-817`), drapeaux posés par `SampleSpec.sync`, `field` « trun » (T4, remplace la forme `Tfhd` de F27).
- **I3** `HlsCopyChoice` défini en T9c, qui ajoute le champ optionnel `DownloadRequest.hls` ; T9b ne le cite plus.
- **I4** reprises de `get_to` : avant le 1er octet du corps comme `get` ; après, reprise par `Range` depuis la longueur du `.part`, sans doublon (réponse `200` : `.part` vidé et réécrit) ; `CutAfter` ⇒ `Protocol` ⇒ `download-length-mismatch` (T9b).
- **I5** dossier Téléchargements reçu par `EngineOptions.downloads_dir` (le test le pose ; aucun `set_var`) (T9b).
- **I6** origine d'une copie dans `<maître local>.media-analyzer-origin` (une par copie), lue par `ott::hls::read_manifest` (`copy::read_origin`), messages `ott-local-copy` et `ott-local-copy-live` sortis par `OttManifest::finding_messages` dans le rapport (T9c).
- **m1** bornes dans `bounds()`, constante `pub(crate)` (T7) ; **m2** mock `app/src/api/mock.ts` (T9d) ; **m3** `DeclaredChecker::new(opts)` puis `set_movie` à chaque `moov` (T4) ; **m4** constructions littérales d'`OpenOptions` listées (T4) ; **m5** listes `NOT_CONTROLS`/`NOT_INJECTED` disjointes des ids principaux, conséquences permises (T9) ; **m6** `estimate_and_refusal` côté moteur (T9c) ; **m7** dérivations des types de T9c, `progress` `Sync` ; **m8** tests ajoutés : sans `Content-Length`, redirection et identifiants, `audio`/`iframe` (T9b, T9c) ; **m9** `TrNumber` et `SECTION_DEFAULTS` de `model.ts` (T8) ; **m10** six champs de `Layout::Fragmented` écrits (T4) ; **m11** recette `mp4x_frag_all_sync` (ex-`mp4x_tfhd_all_sync`) avec cible `trun` (T9) ; **m12** repère `media.rs:2095` (T5).

Ajouts : (0) Tâche 0, copie de `requirements/m8/telechargement.yaml` ; (a) Tâches 9b, 9c, 9d (`NET.DL.01`, `NET.DL.02`) ; (b) Tâche 0b (« Aller à » perdu, `PERF.OPEN.01`) ; (c) Tâche 10 sans version ni paquets, re-mesure de `PERF.OPEN.01` ; (d) `docs/20-mesures-m8c.md` ; (e) vidéo chiffrée typée depuis ses tables et non lue (T4). Rulings du journal appliqués : 3 (CI de référence sautée), 4 (pas de maquette pour 9d), 5 (`NET_CONNECTIONS`, pas de réglage), 6 (`PERF.MP4.OPEN.01`), 7 (fusion locale en fin de plan). Carries de nommage de M8b (`inspect.rs`, `BoxError`, `Mp4Summary.{untracked, layout}`, …) : présents dans le code, non consommés par ce plan (ils servent à M8d).

Ordre d'exécution : **0, 0b, 1, 2, 3, 4, 5, 6, 7, 8, 9, 9b, 9c, 9d, 10** (15 tâches).

## Contraintes globales

- Rust, sans `unsafe` hors de `ma-ffmpeg` (`unsafe_code = "forbid"`) ; GPL-3.0-or-later. Aucune dépendance externe nouvelle sans `cargo deny`, et aucune qui tire une exécution async dans le moteur (M8c n'en prévoit aucune : `statvfs` vient de `rustix`, déjà employé par `ma-store` ; `user-dirs.dirs` est lu à la main). `ma-bmff` reste sans dépendance externe et sans dépendance à `ma-h264`/`ma-h265`/`ma-es` ; `xtask` reçoit `ma-bmff` en dépendance de chemin (interne).
- **Tests et mesures en local** (GitHub Actions ne sert qu'aux paquets). Aucun test ne dépend d'Internet : les téléchargements se testent contre `ma_testkit::http::TestServer`.
- **Toutes les opérations ont un délai borné** : tests (`timeout` du profil nextest), bancs, génération du corpus (`timeout`), chaque requête d'un téléchargement (délais des réglages réseau). Annulation d'une tâche ou d'un téléchargement en **moins de 500 ms** (PERF.JOB.01).
- Contrat de l'API : il ne fait que grandir (`contract_only_grows`). Un champ ajouté à un type existant est optionnel (`#[serde(default)]`, `#[ts(optional = nullable)]`). Toute tâche qui change `contract/engine-api.ts` le régénère dans la même tâche (`MA_BLESS=1 cargo nextest run -p ma-engine contract`, `contract/v1-names.txt` seulement complété).
- Interface : FR et EN (clés Fluent), thèmes sombre et clair, règle de focus unique de M7. Pas de maquette pour les contrôles MP4 (un champ dans le dialogue de réglages existant). Les Tâches 0b et 9d n'ajoutent pas de maquette non plus (Ruling 4) : 9d ajoute à « Ouvrir une URL » une case, un choix de destination, un panneau de progression et une fenêtre de choix des variantes HLS, faits avec les composants existants (`Dialog`, `Group`, styles de `FragmentInitPrompt`) ; si le porteur demande une maquette, la Tâche 9d attend.
- Messages : identifiés par `MsgDef`, textes dans `locales/{fr,en}/engine.ftl` ; **le moteur n'émet aucun texte** (paramètres : valeurs, chemins et noms normatifs de champs seulement).
- Exigences : chaque test d'une exigence porte `#[covers("ID")]` (Rust) ou `covers("ID", …)` (TS) ; chaque tâche liste les ID qu'elle couvre ; la Tâche 10 ne passe à `implemented` que ce que `cargo xtask trace` voit couvert.
- Paquets : les quatre paquets (Ubuntu 22.04, 24.04, 26.04, Fedora 44) restent constructibles ; ils sont construits et vérifiés à la version unique de M8d (Tâche 20 du plan M8d), **pas en M8c** (décision du porteur du 2026-12-23). M8c ne change ni la version (`0.9.0`) ni les notes de version.
- Comportement TS inchangé : `index_guard` (`index_is_identical_to_c988648`) et `corpus_align` restent verts sans nouvelle exception ; les entrées de feature `bmff` restent hors de la garde d'index.
- Tests d'interface (Vitest jsdom ; pont Playwright `app/tests/bridge/` ; Tauri `app/tests/tauri/`) **uniquement sous `xvfb-run -a`** pour ce qui ouvre un affichage, jamais sur l'écran du porteur (machine partagée).
- Commits terminés par `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Aucune poussée ; fusion locale de `feat/m8c` dans `main` en fin de plan, sans publication (décision du porteur du 2026-12-23, Ruling 7).
- Espace disque : aucun fichier temporaire accumulé (dossiers temporaires des tests, des bancs et des téléchargements de test supprimés), corpus généré hors git (`$MA_CORPUS_DIR`), veille sous 50 Go ; purger les caches `target` régénérables si besoin.

## Points d'attention pour la revue

Sept cas que la spec et les exigences impliquent sans les nommer et qu'un utilisateur rencontrera. Chacun a un test dans la tâche qui en est responsable :

1. **Variante HLS fMP4 dont le segment d'initialisation change** (`EXT-X-MAP` qui change, nouvel `avcC` aux SPS différents) : la comparaison `avcC`/flux repart à chaque init, aucune divergence entre l'`avcC` d'un init et les SPS des fragments de l'autre (Tâche 5, `init_change_rekeys_config_comparison`).
2. **Indexation annulée** (source à barrière `Gated`, `cancel_index` puis levée de la barrière) : seuls les constats de ce qui a été indexé sortent ; aucune durée ni aucun débit d'un fMP4 n'est jugé sur une partie (Tâche 4, `cancelled_index_rap_counts_only_indexed` ; Tâche 6, `cancelled_fmp4_index_no_duration_findings` ; Tâche 7, `cancelled_fmp4_no_bitrate_findings`).
3. **Liste d'édition audio de pré-roulement AAC** (`media_time` 2 112, qui ne tombe pas sur une trame de 1 024) : jamais signalée ; seule une liste d'édition **vidéo** doit tomber sur un échantillon (Tâche 6, `aac_priming_edit_not_flagged`).
4. **Piste chiffrée** (`mp4_cenc`) : M8b ne lit aucun octet d'échantillon chiffré et type ses images I/P depuis `stss` ou les drapeaux des fragments ; ce typage n'est pas une mesure, donc aucun contrôle qui demande le flux (points d'accès, jeux de paramètres, VUI, fréquence) ; les contrôles de tables restent (Tâche 4, `encrypted_track_no_stream_checks`).
5. **fMP4 de 40 000 fragments dont tous les échantillons sont marqués synchrones** : un seul message par piste et par sorte, avec le compte, jamais un par échantillon (Tâche 4, `many_fragments_one_message_with_count`).
6. **Téléchargement interrompu** (annulation, flux coupé, délai, place qui manque) : aucun fichier partiel ne reste, et rien n'est ouvert (Tâche 9b, `download_failures_remove_partial`, `download_cancel_removes_partial`) ; une copie HLS annulée garde ses fichiers complets et la relance les saute (Tâche 9c, `cancel_keeps_complete_files_resume_skips_them`).
7. **Playlist hostile** (`../../x.ts`, `file:///etc/passwd`, URI d'un autre hôte) : aucun fichier écrit hors de la destination, aucun fichier local désigné par une ressource distante (Tâche 9c, `no_path_escapes_destination`).

## Décisions du contrôleur (2026-12-21, complétées le 2026-12-24), encodées dans ce plan

- **C1. Base** : branche `feat/m8c` tirée de `main` `a47b127` (fusion locale de `feat/m8b`) ; Tâche 0 = recalage sur les noms de M8b (fait, voir « Recalage »).
- **C2. Lieu** : `ma-bmff` reste agnostique ; les comparaisons sont dans `crates/ma-open/src/bmff/declared.rs`, nourries par ce que `ma-bmff` déclare et par ce que le flux mesure (`ma_es::StreamDecl`, `AuMeta.rap`, tailles et durées d'échantillons).
- **C3. Moment** : pendant l'indexation, là où les données sont déjà là (tête d'échantillon de la décision D1 de M8b pour le point d'accès ; jeux de paramètres du découpeur ; tables). Les contrôles d'agrégat (durées, débits, fréquence) d'un MP4 non fragmenté se font dès la lecture du `moov` (tables complètes, dans `check_film`) ; ceux d'un fMP4 à la fin d'une indexation **complète** seulement. Jamais de passe complète en plus sur le `mdat`. Un index arrêté ou annulé ne rend que les constats de ce qui a été indexé (aucun faux « manquant »).
- **C4. Rapport** : famille `Mp4`, nouvelle sous-famille **« déclaré/mesuré »** : `ma_bmff::SubFamily::Declared`, nom d'API `"Declared"` (chaîne `ReportRow.sub_family`), clé Fluent `report-sub-mp4-declared` (« Déclaré/mesuré » / « Declared vs measured », ajoutée par cohérence avec les autres `report-sub-mp4-*`, qu'aucun composant ne lit). Position = boîte qui déclare + offset (contexte `box` de M8b). Paramètres : `field`, `declared`, `measured` (plus `track`, et ceux du tableau des messages de la Tâche 4). Un message par (période, piste, message, `field`), avec `count` et la 1re occurrence (`sample`, `decode_idx`).
- **C5. Tolérances** : durée : écart **strictement supérieur** à une image (vidéo) ou une trame audio (durée d'échantillon la plus fréquente de la piste) ; débit : réglage utilisateur `mp4.bitrate_tolerance_pct` (défaut 10, de 1 à 100), débit max mesuré sur fenêtres glissantes d'une seconde (définition de `maxBitrate`, ISO/IEC 14496-1) ; fréquence d'images : **exacte**, par comparaison de rapports (produits croisés en entiers, jamais d'égalité de flottants), seulement pour un `stts` constant.
- **C6. Injecteur** (`MP4.DECL.06`) : `cargo xtask corpus gen` construit, de façon déterministe, à partir d'entrées propres du corpus, un fichier fautif par contrôle M8c **et** par contrôle `MP4.CHECK.*` de M8b, par le réécrivain de boîtes de `ma-testkit` ; chaque défaut est une recette nommée de `corpus/manifest.toml` avec la liste exhaustive de ses messages `Mp4` ; un seul test les ouvre tous et vérifie qu'ils lèvent exactement leurs messages, et que les sources propres n'en lèvent aucun ; régénération à l'identique (empreinte `fingerprint`).
- **C7. Mesures** : surcoût des contrôles M8c sur le temps d'indexation, méthode de `docs/17-mesures-m8-0.md` §1, et re-mesure de `PERF.OPEN.01` après la Tâche 0b, dans un **nouveau** document `docs/20-mesures-m8c.md` (un document par sous-jalon, comme 15, 17 et 18 ; M8d prendra 21).
- **C8. M8d hors champ** : les contrôles se font par piste et par période (clé `(period, track_id)`), quel que soit le manifeste qui a produit le média ; `DeclaredChecker::set_movie` est le point d'attache d'un nouvel init DASH. Le module de copie `ma_open::ott::copy` (Tâche 9c) est réutilisé par M8d (Tâche 17, `NET.DL.03`).
- **C9. Téléchargement** (`NET.DL.01`, `NET.DL.02`, Rulings 4 et 5) : fil dédié du moteur, hors session ; interface faite des composants existants, sans maquette ; parallélisme d'une copie HLS = la constante `ma_open::ott::NET_CONNECTIONS` (4), celle des lectures OTT — aucun réglage de connexions nouveau (la « limite de connexions des réglages OTT » de `NET.DL.02` est cette constante ; signalé au porteur).
- **C10. `PERF.MP4.OPEN.01`** (Ruling 6) : déjà hors seuil depuis M8b (11,1 % contre < 10 %, `docs/18-mesures-m8b.md` §3) ; M8c ne doit pas aggraver l'indexation au-delà de son budget (surcoût médian ≤ 5 %) ; le seuil reste une décision du porteur, à trancher au plus tard à la relecture globale de M8d ; l'exigence reste `validated`.

## Choix de ce plan (acceptés par le contrôleur à la relecture, 2026-12-21 ; un fichier propre du corpus qui lève un message de débit se diagnostique avant tout changement de seuil)

- **Gravités** (les exigences ne fixent que les deux premières) : marqué synchrone sans point d'accès = erreur ; vrai point d'accès non marqué = avertissement ; jeu de paramètres du flux différent de celui de la configuration, même identifiant = erreur ; tout le reste (en-tête d'`avcC`/`hvcC`, dimensions, `pasp`, `colr`, durées, `elst`, débits, fréquence) = avertissement.
- **Point d'accès** : IDR, CRA, BLA, point de reprise (`RapClass::Recovery`, y compris sur P/B depuis M8-0) et I MPEG-2 avec en-tête (`Intra`) justifient un drapeau synchrone ; l'avertissement « non marqué » ne vise que IDR, CRA, BLA et `Intra` (un point de reprise H.264 se signale par le groupe `roll`, pas par `stss` : ISO/IEC 14496-15).
- **Durées d'un fMP4** : seul `mehd` est comparé (fMP4 local, pas une variante) ; `mvhd`/`mdhd`/`tkhd` d'un `moov` fragmenté ne décrivent que les échantillons du `moov` et varient trop d'un empaqueteur à l'autre pour être jugés.
- **Comparés seulement si les deux côtés existent** : `pasp` contre SAR du VUI, `colr` contre description de couleur du VUI, fréquence contre `timing_info` ; un `avgBitrate` ou `maxBitrate` nul vaut « non déclaré ». MPEG-2 : dimensions et fréquence seulement (pas de SAR : MPEG-2 déclare un DAR ; pas de `colr`).
- **Réglage** : dans la section OTT du dialogue (créée par M8a, Tâche 19), sous un intertitre « MP4 ».

---

### Task 0: recalage après M8b

**Fichiers :** `requirements/m8/telechargement.yaml` (copié), ce plan, journal `.superpowers/sdd/2026-12-21-m8c-mp4-declare/progress.md`.

- [x] **Étape 1 :** branche `feat/m8c` tirée de `main` `a47b127` après la fusion locale de `feat/m8b` (accord du porteur), worktree `../media_analyzer-m8` (à côté du dépôt principal). Place sur le disque relevée (104 Go libres).
- [x] **Étape 1 bis :** copier `requirements/m8/telechargement.yaml` du dépôt principal (non suivi sur `main`) dans `requirements/m8/telechargement.yaml` de la branche (`NET.DL.01` à `NET.DL.03`, `validated` ; `NET.DL.03` sert à M8d) ; `cargo xtask trace` lit `requirements/**/*.yaml` sans enregistrement : 217 → 220 exigences, aucune erreur nouvelle. La copie de la copie de travail principale n'est pas retirée (le plan M8d la cite).
- [x] **Étape 2 :** noms consommés de M8b vérifiés par le pré-vol sur le code fusionné ; écarts F1 à F36 reportés dans ce plan (section « Recalage »). Formes retenues, en bref :
  - `ma-bmff` : `Movie { timescale, duration, tracks, extends, moov }` ; `Track.width`/`height` = partie entière du 16.16 de `tkhd` (F2) ; `Sample` a aussi `chunk` ; tables compactes `SampleTables` (`iter()`) ; `check_movie(src, tree, movie, tables: &[(u32, &SampleTables)], cancel)` ; `BoxTree::node_at(&BoxPath)` déjà pris (F1) ; `container(b"udta", Some(*b"udta"))` descendue, `Limits::default().max_depth == 16` (F23).
  - `ma-open` : passe dans `bmff/media.rs` (F4) ; `to_message(f, segment, decode_idx, declared: &HashSet<u32>)` (F5) ; `OpenOptions { analysis, syntax, background_reader }`, `Registry::bmff_reader`, `PassSettings` (F7) ; catalogue `crates/ma-open/src/messages.rs`, test `catalog_is_complete` (F8) ; pas de crochet d'arrêt, source `Gated` de `tests/bmff_fragmented.rs` (F6) ; `Registry::open_variant` public (F13).
  - Moteur : `ReportRow.box_pos`, `ReportRow.frame: Option<FrameRef { video, decode_idx, pres_idx }>` (F17) ; `report-sub-mp4-*` non lues (F16) ; réglages et bornes dans `crates/ma-engine/src/settings.rs` (F14).
  - `ma-testkit` : `bmff::{…, Layout::Fragmented { samples_per_fragment, sidx, styp, tfdt, one_track_per_fragment, defaults_in }}`, `DefaultsIn::{Trun, Tfhd, Trex}` (`Tfhd` exige des échantillons de même durée et de même taille par `traf`) (F27, I2) ; `HlsSpec::fmp4(source, variants, segments)`, `map_change_at` (F35) ; `http::{TestServer, Fault::{Hold, StallAfter, CutAfter, …}}`, `start_tls`, `requests`, `max_in_flight`.
  - Corpus : 75 entrées (F10) ; recettes BMFF dans `xtask/src/corpus/mp4.rs`, empreinte `fingerprint` (F11) ; `manifest.ts` : chaînes, nombres, booléens, tableaux simples (F12).
  - M8-0 : `framer_with(codec, FramerOptions { syntax: SyntaxLevel::IndexOnly, .. })` (F26) rend `RapClass::Recovery` pour les points de reprise sur P/B.
  - Documents : `docs/18-mesures-m8b.md` existe ; `docs/19-brief-design-m8b-boites.md` existe, **20 libre** (F24).
- [x] **Étape 3 :** `cargo xtask ci` de référence **sautée** (Ruling 3 : l'arbre de `feat/m8c` est celui de `1b281d8`, dont la CI avant fusion vient de passer) ; seul `cargo xtask trace` est lancé.
- [x] **Étape 4 :** commits `docs(m8c): recalage du plan après M8b (Tâche 0)` (ce plan) et `chore(requirements): exigences NET.DL (téléchargement) suivies dans la branche` (fichier d'exigences).

### Task 0b: enquête sur le saut « Aller à » perdu (PERF.OPEN.01)

**Fichiers :**
- Modifier : `app/src/components/GotoField/GotoField.tsx`, `app/src/store/gotoWait.ts`, `app/src/store/goto.ts` ; au besoin `app/tests/tauri/measure-page.ts` (sonde `pageJumpBeyond`) ; `locales/{fr,en}/ui.ftl` (`goto-not-ready` si ce choix est retenu)
- Créer : `app/src/components/GotoField/GotoField.test.tsx`, `app/src/store/gotoWait.test.ts`
- Journal : cause vue ou « non reproduit », chemin retenu.
- Exigences couvertes : `PERF.OPEN.01` (critère « saut au-delà de l'index signalé puis servi » ; tests d'interface sans ID nouveau ; re-mesure en Tâche 10).

**Interfaces :**
- Consomme : `beginNavigation`, `markAutomaticCurrent` (`store/goto.ts`), `waitForIndexedFrame` (`store/gotoWait.ts`), `goto_frame` du moteur (`target.type` = `frame` | `none` | non indexée), état de session (`SessionState`).
- Produit : aucune interface nouvelle ; au plus une clé Fluent `goto-not-ready` (FR et EN).
- Décidé :
  - Constat d'origine : `docs/18-mesures-m8b.md:117` (campagne PERF.OPEN.01, `uhd_big` à cache froid, saut vers 61 000 : ni refus, ni `goto-pending`, ni image en 180 s ; non reproduit par `--only PERF.OPEN.01` : attente signalée, image à 6,3 s). Ruling 53 de M8b.
  - Chemins silencieux à examiner, dans cet ordre : (1) `submit` rend sans rien si `session === null || video === null` (`GotoField.tsx:60`) — Entrée sur un champ en lecture seule pendant l'ouverture ; (2) `dropped()` vrai à la réponse de `goto_frame` (`GotoField.tsx:79-83`) : `holds()` faux car `current` a changé (image courante automatique au-delà de la 1re, `markAutomaticCurrent` ne couvre qu'un pas) ou autre navigation ; (3) `alive()` de `gotoWait.ts:80-91` : en phase `waiting`, `holds() && s.session?.state === "ready"` faux ⇒ fin `cancelled`, que `GotoField` traite sans message (`yieldDraft`) ; (4) côté sonde, Entrée envoyée avant que le champ ne soit actif (`measure-page.ts`, saisie par le descripteur natif).
  - Règle visée : un saut demandé n'est jamais perdu sans trace. Entrée pendant `session`/`video` nulle ⇒ message « pas encore prêt » (`goto-not-ready`) ou saut mis en attente puis servi (un seul choix, écrit au journal) ; une attente remplacée par une **autre** action de l'utilisateur reste silencieuse (règle de M7, « dernier geste gagne ») ; une cause qui n'est pas un geste de l'utilisateur (image courante automatique, changement d'état de session autre que `closed`) ne retire pas l'attente.

- [ ] **Étape 1 : diagnostic.** Relire les quatre chemins avec l'état du store à l'instant de l'Entrée ; journaliser, en build de mesure seulement, la cause de chaque fin silencieuse (`console.debug` derrière un drapeau de la sonde) ; relancer `--only PERF.OPEN.01` 5 fois sous `xvfb-run -a` et la garde de charge (sans reprise pour cause de charge), chaque exécution sous `timeout` ; noter au journal la cause vue ou « non reproduit », et le chemin retenu par l'analyse.
- [ ] **Étape 2 : tests qui reproduisent** (Vitest, client simulé, horloge simulée) :
  - `enter_before_video_selected_is_not_silent` : Entrée avec `video === null` ⇒ message `goto-not-ready` affiché, ou saut mis en attente puis servi à la sélection de la vidéo (selon le choix du journal).
  - `automatic_current_change_does_not_drop_jump` : réponse `goto_frame` « non indexée » arrivée après deux changements automatiques de l'image courante ⇒ `goto-pending` affiché avec `data-target` = 61 000, puis image servie à la publication de l'index.
  - `session_state_flicker_does_not_cancel_wait` : état de session `ready` → autre état transitoire → `ready` pendant l'attente ⇒ attente gardée, image servie ; `closed` ⇒ attente retirée, message `goto-index-stopped`.
  - `user_navigation_replaces_wait_silently` (non-régression de M7) : touche flèche pendant l'attente ⇒ attente retirée sans message.
  - Attendu : les trois premiers en ÉCHEC avant correctif (sinon, le test qui passe documente un chemin écarté, noté au journal).
- [ ] **Étape 3 : correctif** minimal des chemins qui échouent ; aucun changement de la règle « dernier geste gagne ».
- [ ] **Étape 4 :** `npm run test:unit`, type, lint, `i18n.test.tsx` ; `xvfb-run -a npm run e2e:bridge -- tests/bridge/goto-wait.spec.ts`. Attendu : vert.
- [ ] **Étape 5 :** commit `fix(app): un saut « Aller à » n'est jamais perdu sans message (PERF.OPEN.01)`. La re-mesure de PERF.OPEN.01 (série complète de la campagne) va en Tâche 10.

### Task 1: champs déclarés lus par `ma-bmff`

**Fichiers :**
- Modifier : `crates/ma-bmff/src/sample_entry.rs` (`VisualInfo`, `Colr`, `Btrt`, débits d'`esds`), `src/config.rs` (`HevcConfig.compat`, `HevcConfig.constraint`), `src/fragment.rs` (`FlagSource`, `Traf::flag_source`), `src/tree.rs` (`BoxTree::node_starting_at`), `src/finding.rs` (`SubFamily::Declared`), `src/lib.rs` (`pub mod rates`)
- Créer : `crates/ma-bmff/src/rates.rs` (`SlidingMax`, `avg_bitrate` : débits mesurés, partagés par la Tâche 2 et la Tâche 7)
- Modifier : `crates/ma-testkit/src/bmff.rs` (`SampleEntrySpec::With`, constructeurs de boîtes `pasp`, `colr`, `btrt`)
- Test : `crates/ma-bmff/tests/declared_fields.rs`
- Exigences couvertes : aucune en propre (données des Tâches 4 à 7).

**Interfaces :**
- Consomme : M8b (`parse_movie`, `FragmentReader`, `BoxTree`, `Finding`, `Track.width`/`height` tels quels : partie entière du 16.16 de `tkhd`, aucun champ ajouté à `movie.rs`).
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
impl BoxTree { /// Boîte qui commence à `offset` (`node_at(&BoxPath)` de M8b reste tel quel).
               pub fn node_starting_at(&self, offset: u64) -> Option<u32>; }
// SubFamily::Declared, name() == "Declared"
// ma-bmff::rates (sans codec)
/// Débit max sur fenêtres glissantes d'une seconde : max sur k de Σ 8·taille_j pour dts_k − T < dts_j ≤ dts_k (T = timescale) ; mémoire bornée aux échantillons d'une fenêtre.
pub struct SlidingMax;
impl SlidingMax { pub fn new(timescale: u32) -> SlidingMax; pub fn push(&mut self, dts: u64, size: u32); pub fn max_bps(&self) -> u64; }
/// Débit moyen = Σ 8·taille × timescale / Σ durées, en `u128` ; 0 si `ticks` est nul.
pub fn avg_bitrate(bytes: u128, ticks: u128, timescale: u32) -> u64;
// ma-testkit
// SampleEntrySpec::With { inner: Box<SampleEntrySpec>, extra: Vec<Vec<u8>> }   // boîtes filles ajoutées à la fin de l'entrée
pub fn pasp_box(h: u32, v: u32) -> Vec<u8>;
pub fn colr_nclx_box(primaries: u16, transfer: u16, matrix: u16, full_range: bool) -> Vec<u8>;
pub fn btrt_box(buffer_size: u32, max_bitrate: u32, avg_bitrate: u32) -> Vec<u8>;
```
- Décidé : `esds_rates` lus dans le `DecoderConfigDescriptor` (tag 4) ; `colr` `nclx` (ISO), `nclc` (QuickTime), `rICC`/`prof` ⇒ `Icc` ; une boîte trop courte laisse le champ à `None` sans faire échouer `parse_movie`. `rates.rs` ne connaît aucun codec (sa place est dans `ma-bmff`). Aucune dépendance nouvelle.

- [ ] **Étape 1 :** écrire les tests de `declared_fields.rs` :
  - `visual_entry_dims_pasp_colr_btrt` : MP4 construit (`SampleEntrySpec::With` sur `Avc` 640×360, `pasp_box(4, 3)`, `colr_nclx_box(1, 1, 1, false)`, `btrt_box(0, 2_000_000, 1_000_000)`) ⇒ `visual == Some(VisualInfo { width: 640, height: 360, pasp: Some((4, 3)), colr: Some(Colr::Nclx { primaries: 1, transfer: 1, matrix: 1, full_range: false }) })`, `btrt` égal, `decl` = offsets de `find_boxes`.
  - `colr_nclc_and_icc` : `nclc` ⇒ `Colr::Nclc` ; `prof` ⇒ `Colr::Icc`.
  - `esds_bitrates_read` : `esds` construit à `maxBitrate` 192 000 et `avgBitrate` 128 000 ⇒ `esds_rates == Some((192_000, 128_000))`.
  - `hvcc_compat_and_constraint` : `mp4_hevc` ⇒ `compat` a le bit du profil Main (`compat >> (31 − 1) & 1 == 1`), `constraint` sur 48 bits.
  - `flag_source_per_sample` : fMP4 construits ; défaut seulement dans `trex` ⇒ `Trex` ; dans `tfhd` ⇒ `Tfhd` ; `first_sample_flags` ⇒ `TrunFirst` pour 0, `Tfhd` ensuite ; drapeaux par échantillon ⇒ `TrunSample` ; offsets égaux à ceux de `find_boxes`.
  - `node_starting_at_finds_box` : offset de `stss` ⇒ son nœud ; offset au milieu d'une boîte ⇒ `None` ; `node_at(&BoxPath)` inchangé.
  - `truncated_declared_box_is_none` : `colr` de 10 octets ⇒ `colr: None`, `parse_movie` réussit.
  - `sliding_max_one_second_exact` : 300 tailles pseudo-aléatoires (graine fixe), durées variables ⇒ `max_bps` égal à la force brute sur la même définition ; `avg_bitrate` égal au calcul `u128` à la main.
  - `sliding_window_bounded` : capacité ≤ échantillons d'une seconde + 1.
- [ ] **Étape 2 :** `cargo nextest run -p ma-bmff declared_fields`. Attendu : ÉCHEC (compilation).
- [ ] **Étape 3 :** implémenter.
- [ ] **Étape 4 :** `cargo nextest run -p ma-bmff -p ma-testkit`, puis la porte de fuzz courte (`cargo xtask fuzz`, cible `bmff_parse`). Attendu : vert.
- [ ] **Étape 5 :** commit `feat(ma-bmff): champs déclarés (pasp, colr, btrt, esds, hvcC, source des drapeaux), débits mesurés`.

### Task 2: réécrivain de boîtes de test et sources propres de M8c

**Fichiers :**
- Créer : `crates/ma-testkit/src/bmff_edit.rs` ; Modifier : `crates/ma-testkit/src/lib.rs` (`pub mod bmff_edit`)
- Modifier : `xtask/src/corpus/mp4.rs` (`Kind::Decl` pour les 4 sources, construction, contrôles), `xtask/Cargo.toml` (`ma-bmff` en dépendance de chemin, pour `ma_bmff::rates`), `corpus/manifest.toml`
- Modifier (comptes et listes figées, F10) : `xtask/src/corpus.rs` (compte 75 → **79** ; `bmff_entries_are_read_with_their_tracks` : 13 → 17 entrées BMFF), `crates/ma-testkit/src/corpus.rs` (compte 75 → 79, liste BMFF 13 → 17), `crates/ma-open/tests/index_guard.rs` (`bmff_entries_are_not_guarded` : 13 → 17). `app/tests/bridge/manifest.ts` n'est pas modifié (lecteur générique, sans compte).
- Test : tests du module `bmff_edit.rs`, tests du module `corpus` de `xtask`
- Exigences couvertes : aucune en propre (outil des Tâches 4 à 9 ; l'injecteur de la Tâche 9 l'utilise tel quel).

**Interfaces :**
- Consomme : M8b (`FourCc`, `BoxBuf`, `top_level`, `find_boxes`), `ma_testkit::ffprobe_packets`, Tâche 1 (`ma_bmff::rates::{SlidingMax, avg_bitrate}`).
- Produit :
```rust
/// Boîte désignée par son chemin : « moov/trak[1]/mdia/mdhd », « moof[2]/traf/tfhd », « emsg[0] » (rang parmi les sœurs de même type, 0 par défaut ; forme de `ma_bmff::BoxPath`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxSel(pub Vec<(FourCc, u32)>);
impl BoxSel { pub fn parse(s: &str) -> Result<BoxSel, BoxEditError>; }
impl std::fmt::Display for BoxSel { … }
/// `BoxEdit`, pas `Edit` : `ma_bmff::Edit` (entrée d'`elst`) est déjà importé par les tests de `ma-open`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoxEdit {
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
pub enum BoxEditError { BadSelector(String), NoSuchBox(String), UnknownField { kind: FourCc, field: String }, EntryOutOfRange { at: String, entry: u32 }, ValueOutOfRange { field: String, value: i64 }, Unsupported(String) }
/// Applique les modifications dans l'ordre ; chacune relit l'arbre. Déterministe.
pub fn apply(bytes: &[u8], edits: &[BoxEdit]) -> Result<Vec<u8>, BoxEditError>;
/// Champs nommés d'un type de boîte (doc de la table `FIELDS`).
pub fn field_names(kind: FourCc) -> &'static [&'static str];
```
- Décidé :
  - **Champs nommés (`FIELDS`)**, version de la boîte prise en compte : toute full box `version`, `flags` ; `mvhd` `timescale`, `duration` ; `tkhd` `duration`, `width`, `height` (pixels entiers, écrits en 16.16), `track_id` ; `mdhd` `timescale`, `duration` ; `mehd` `fragment_duration` ; entrée visuelle (`avc1`, `avc3`, `hvc1`, `hev1`, `mp4v`) `width`, `height` ; `avcC` `profile`, `compat`, `level` ; `hvcC` `profile_space`, `tier`, `profile`, `compat`, `level` ; `pasp` `h_spacing`, `v_spacing` ; `colr` (`nclx`) `primaries`, `transfer`, `matrix`, `full_range` ; `btrt` `buffer_size`, `max_bitrate`, `avg_bitrate` ; `esds` `max_bitrate`, `avg_bitrate` (descripteur 4 trouvé par parcours) ; `stsz` `sample_size`, `sample_count` ; `mfhd` `sequence` ; `tfhd` `track_id`, `default_sample_duration`, `default_sample_size`, `default_sample_flags` (présents d'après les drapeaux, sinon `Unsupported`) ; `tfdt` `decode_time` ; `trex` `default_sample_flags` ; `trun` `data_offset`, `first_sample_flags` ; `emsg` `timescale`, `id`, `duration` ; `dref` et `url ` : `flags` (full box, pour la recette `mp4x_data_external` de la Tâche 9). Colonnes des tables : `stts` [`count`, `delta`] ; `ctts` [`count`, `offset`] ; `stss` [`sample`] ; `stsc` [`first_chunk`, `per_chunk`, `entry`] ; `stsz` [`size`] ; `stco`/`co64` [`offset`] ; `elst` [`duration`, `media_time`, `rate`] ; `trun` [`duration`, `size`, `flags`, `cts`] (présentes d'après les drapeaux) ; `sidx` [`size`, `duration`, `sap`].
  - **Corrections après un changement de taille** (`Table`, `Remove`, `Duplicate`, `Insert`, `Append` exclu) : tailles de tous les ancêtres ; toute entrée de `stco`/`co64` et tout `tfhd.base_data_offset` ≥ la position du changement décalés du delta ; `trun.data_offset` des `traf` du `moof` touché quand le changement est dans ce `moof` (`default-base-is-moof`) ; `sidx` : `referenced_size` de la référence qui couvre le changement, `first_offset` si le changement est entre le `sidx` et sa 1re référence. `SetSize`, `Truncate`, `Bytes` et `Set` ne corrigent rien (les fautes de structure sont voulues).
  - **Sources propres de M8c** (feature `bmff`, déterministes : `-fflags +bitexact -map_metadata -1`), ajoutées au manifeste avec leurs pistes attendues et leur `fingerprint` :

| Nom | Recette | Pour |
|---|---|---|
| `mp4_decl` | `testsrc2` numérotée 640×360, 25 i/s, 4 s ; libx264 High, `-bf 2 -g 25 -sc_threshold 0`, `-x264-params repeat-headers=1` (SPS/PPS aussi dans le flux ; ajouter `force-cfr=1` si `frame_timing` sort faux au test de la Tâche 3), `setsar=1`, `-color_primaries bt709 -color_trc bt709 -colorspace bt709 -color_range tv` ; AAC 48 kHz `sine` 128 kb/s ; `-f mp4` (`colr` écrit, `btrt` écrit ; si FFmpeg n'écrit pas `pasp` ou `btrt`, la recette les ajoute par `bmff_edit` : `pasp` 1:1, `btrt` aux débits mesurés par `ma_bmff::rates`, le même code que la Tâche 7) | sources des Tâches 5 à 9 |
| `fmp4_decl` | `mp4_decl` en `-c copy`, `-movflags frag_keyframe+empty_moov+default_base_moof+global_sidx` | Tâches 4, 6, 7, 9 |
| `mp4_intra_refresh` | `h264_360p_intra_refresh.ts` en `-c copy -f mp4` | points de reprise sur P (M8-0) |
| `mp4_open_gop` | `h264_720p_recovery.ts` en `-c copy -f mp4` | I non IDR à point de reprise |

  - **Manifeste** (forme lue par la Tâche 9, et par `manifest.ts` qui ne lit que chaînes, nombres, booléens et tableaux simples) : une ligne de `Table` s'écrit `rows = ["10 1000", "1 0", "239 1000"]` (une chaîne par ligne, nombres séparés par des espaces) ; `Bytes`/`Insert`/`Append` s'écrivent `bytes = "<hexadécimal>"` (comme `data` des `emsg`) ; `Mp4EditSpec` (Tâche 9) les convertit en `BoxEdit::Table`/`BoxEdit::Bytes`.

- [ ] **Étape 1 :** écrire les tests :
  - (`bmff_edit`) `sel_parse_and_display` : « moov/trak[1]/mdia/mdhd » aller-retour ; « moov//x » ⇒ `BadSelector`.
  - `set_named_fields_roundtrip` : pour chaque champ de `FIELDS` sur un fichier construit qui a la boîte, `Set` puis relecture des octets à la position de la norme.
  - `insert_in_moov_first_shifts_stco` : `mp4_decl` + `BoxEdit::Insert` d'une `free` de 1 000 octets dans `moov/udta` (ou à la fin de `moov`) ⇒ `ffprobe_packets` : mêmes `pts`, `size` et octets d'échantillon ; positions + 1 000.
  - `insert_in_moof_fixes_trun_and_sidx` : `fmp4_decl` + `BoxEdit::Insert` d'une `free` dans `moof[2]/traf` ⇒ mêmes paquets (`pts`, `size`) ; `sidx` : chaque `referenced_size` égal à la plage du fragment d'après `top_level`.
  - `table_rewrite_resizes` : `BoxEdit::Table` sur `stss` (une entrée de moins) ⇒ boîte plus courte de 4 octets, ancêtres corrigés.
  - `set_size_and_truncate_do_not_fix_up` ; `apply_is_deterministic` (deux applications ⇒ octets égaux) ; `unknown_field_is_typed_error` (`BoxEditError::UnknownField`).
  - (`xtask`) les 4 entrées sont lues avec leurs pistes ; `mp4_decl` : `ffprobe` dit bt709 ×3, SAR 1:1, et `find_boxes` trouve `colr`, `pasp`, `btrt` et des SPS dans les échantillons (NAL de type 7 lus par les longueurs de l'`avcC`) ; `fmp4_decl` : le test relève par `Traf::flag_source` la boîte qui porte les drapeaux de la vidéo du fragment 2 (`tfhd`, `trex` ou `trun`) et la journalise (cible de la recette `mp4x_frag_all_sync` de la Tâche 9).
  - (`xtask`, `ma-testkit`) comptes : 79 entrées ; `bmff_entries_are_read_with_their_tracks` à 17 entrées ; (`ma-open`) `bmff_entries_are_not_guarded` à 17.
- [ ] **Étape 2 :** `cargo nextest run -p ma-testkit bmff_edit` et `cargo nextest run -p xtask corpus`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter le module, puis les recettes.
- [ ] **Étape 4 :** `timeout 1800 cargo xtask corpus gen` puis `cargo xtask corpus check`, deux fois (mêmes empreintes), puis `cargo nextest run -p ma-testkit -p xtask` et `cargo nextest run -p ma-open index_guard`. Attendu : vert. Vérifier la place sur le disque.
- [ ] **Étape 5 :** commit `test(ma-testkit): réécrivain de boîtes BMFF, sources propres de M8c`.

### Task 3: ce que déclare un jeu de paramètres (`ma-es`)

**Fichiers :**
- Modifier : `crates/ma-h264/src/lib.rs` (struct `Vui` : `colour_primaries`, `transfer_characteristics`) et `vui.rs` (lecture, `vui.rs:44-45` où ils sont lus puis jetés), `crates/ma-h265/src/lib.rs` et `vui.rs` (idem, `vui.rs:73-74`)
- Créer : `crates/ma-es/src/decl.rs` ; Modifier : `crates/ma-es/src/lib.rs` (`pub use decl::…`)
- Test : `crates/ma-h264/src/tests.rs`, `crates/ma-h265/src/tests.rs`, `crates/ma-es/tests/decl.rs`
- Exigences couvertes : aucune en propre (mesures des Tâches 5 et 7).

**Interfaces :**
- Consomme : `ma_h264::{Context, Sps, Vui, seq_info}`, `ma_h265::{Context, Sps, Vps, Vui, seq_info}`, `ma_mpeg2v::seq_info`, `ma_core::{SeqInfo, Ratio}`, `ma_es::units`.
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
- Décidé : lecture par `Context::parse(u, true, &mut Fast)` comme `ColorTracker` ; les champs ajoutés au `Vui` sont remplis là où `matrix_coefficients` l'est déjà ; aucune règle, aucun message ni aucun index ne change (la garde d'index le prouve). Risque : `frame_timing` vrai exige `fixed_frame_rate_flag` (x264 le pose selon `b_vfr_input`) ; si `h264_decl_from_mp4_decl_sps` le voit faux, la Tâche 2 ajoute `-x264-params force-cfr=1` à `mp4_decl` (jamais un assouplissement de la Tâche 7).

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
- Modifier : `crates/ma-open/src/bmff/mod.rs`, `crates/ma-open/src/bmff/media.rs` (champ `Pass.decl_check`, `TrackPass.decl_seen`, appels au contrôleur : voir « Décidé »), `crates/ma-open/src/registry.rs` (`OpenOptions.declared`, `BmffReader.declared` posé par `Registry::bmff_reader` ; toutes les constructions littérales d'`OpenOptions` complétées, `..OpenOptions::default()` là où c'est possible), constructions littérales hors de `registry.rs` qui cassent la compilation : `crates/ma-engine/src/engine.rs` (`Engine::registry()`, `:356`), `crates/ma-engine/tests/transport.rs` (`:76`), `crates/ma-open/examples/syntax_bench.rs` (`:180`), tests de `ma-open` `bmff_encrypted.rs`, `syntax.rs`, `bmff_tracks.rs`, `bmff_fragmented.rs`, `task.rs`, `hls_reconstruct.rs`, `hls_open.rs`, `bmff_open.rs`, `bmff_events.rs` (liste de `grep -rl "OpenOptions {"` à la Tâche 0 ; la refaire avant de compiler), `crates/ma-open/src/messages.rs` (onze `pub(crate) const MP4_DECL_*: MsgDef` ajoutées à `MESSAGES`), `locales/{fr,en}/engine.ftl` (les onze messages), `locales/{fr,en}/ui.ftl` (`report-sub-mp4-declared`)
- Créer : `crates/ma-open/tests/common/gated.rs` (`Gated`, `open_gated`, `open_gated_head` déplacés de `crates/ma-open/tests/bmff_fragmented.rs`, qui les importe désormais ; plus `Gated::release(&self)` = `gate.store(u64::MAX, SeqCst)`)
- Test : `crates/ma-open/tests/bmff_declared_sync.rs`, `crates/ma-engine/tests/bmff_report.rs` (cas ajouté)
- Exigences couvertes : `MP4.DECL.01`.

**Interfaces :**
- Consomme : Tâche 1 (`FlagSource`, `Traf::flag_source`, `SubFamily::Declared`, `BoxTree::node_starting_at`), Tâche 2 (`BoxEdit`, `apply`), M8b (`BmffSample`, `Finding`, `SampleTables`, `to_message(f, segment, decode_idx, declared)`, `ma_es::{AuMeta, RapClass}`, `ma_core::PictureType`, rattachement AU → échantillon de `TrackPass::resolve_next`, `ma_testkit::bmff::{es_samples, Layout::Fragmented, DefaultsIn}`).
- Produit :
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeclaredOptions { pub enabled: bool /* true ; faux : banc seulement (Tâche 10) */, pub bitrate_tolerance_pct: u8 /* 10 */ }
impl Default for DeclaredOptions { … }
// OpenOptions reçoit : pub declared: DeclaredOptions ; BmffReader et PassSettings aussi (même nom)
pub(crate) struct ParamSeen<'a> { pub kind: ma_core::ParamKind, pub id: u8, pub bytes: &'a [u8], pub inserted: bool, pub offset: u64 }
/// Ce que la passe garde d'un échantillon vidéo résolu, vidé vers le contrôleur par `Pass::drain`.
pub(crate) struct DeclSeen { pub sample: BmffSample, pub rap: Option<ma_es::RapClass>, pub picture: ma_core::PictureType, pub decode_idx: u32 }
pub(crate) struct DeclaredChecker;   // champ `Pass.decl_check` (jamais `declared` : `Pass.declared` = `track_ID` déclarés)
impl DeclaredChecker {
    /// Contrôleur vide, construit dans `run` avec les autres champs de `Pass` (aucun `moov` n'y est encore lu) ;
    /// sans `set_movie`, tout appel est ignoré.
    pub(crate) fn new(opts: DeclaredOptions) -> DeclaredChecker;
    /// Chaque `moov` lu, le 1er compris (période 0, dans `read_film` après `parse_movie`, `media.rs:2611`), puis chaque
    /// nouvel init (`new_init`) : retient l'offset de `stss` (ou de `stbl` si `stss` est absente) de chaque piste vidéo ;
    /// les comparaisons suivantes sont rangées sous `period`.
    pub(crate) fn set_movie(&mut self, tree: &ma_bmff::BoxTree, movie: &ma_bmff::Movie, period: u32);
    /// Échantillon vidéo indexé (voir « Décidé » pour le sens de `rap`). La source des drapeaux est retrouvée par
    /// `s.sample` et `s.period` dans les plages rangées à `fragment` (ou `stss` à `set_movie`).
    pub(crate) fn video_sample(&mut self, track: u32, s: &BmffSample, rap: Option<ma_es::RapClass>, picture: ma_core::PictureType, decode_idx: u32);
    pub(crate) fn param_set(&mut self, track: u32, entry: u32, p: &ParamSeen<'_>);                       // Tâche 5
    /// MP4 non fragmenté : contrôles des tables complètes (Tâches 5 à 7), dans `check_film` juste après `check_movie`, mêmes `pairs`.
    pub(crate) fn tables(&mut self, pairs: &[(u32, &ma_bmff::SampleTables)]) -> Vec<(ma_bmff::Finding, Option<u32>)>;
    /// Range, avant la résolution de ses échantillons, les plages (1er numéro d'échantillon, `FlagSource`, offset) de chaque `traf` par piste ; Tâches 6 et 7.
    pub(crate) fn fragment(&mut self, f: &ma_bmff::Fragment);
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

  - **Point d'accès**, `rap: Option<RapClass>` : `Some(RapClass::None)` et drapeau synchrone (bit 0 de `BmffSample.flags`) ⇒ `sync-not-rap` ; `Some(Idr | Cra | Bla | Intra { .. })` et non synchrone ⇒ `rap-not-sync` ; `Some(Recovery)` ne lève rien dans les deux sens ; `None` (tête non lue, AU non trouvée — `resolve_next(None)`, 2e AU d'un échantillon, plafond `MAX_PENDING` —, piste chiffrée) : non jugé. Position : `stss` (non fragmenté ; `stbl` si `stss` est absente), sinon la boîte de `Traf::flag_source`. Compte par (période, piste, message) ; la 1re occurrence garde `sample` et `decode_idx`.
  - **Vidéo chiffrée** : ses images sont typées par `Pass::table_sample` (`media.rs:2002`) depuis `stss` ou les drapeaux du fragment (I si synchrone, P sinon, point d'accès `Intra { closed_gop: false }`), sans lecture du flux. Ce point d'accès n'est pas une mesure : `table_sample` pousse `rap: None` au contrôleur (jamais `meta.rap`), et aucune vidéo chiffrée n'est jugée par `sync-not-rap` ni `rap-not-sync` (ni par les contrôles de la Tâche 5 ni par la fréquence de la Tâche 7). Le texte de `mp4-encrypted` (« points d'accès d'après stss ; types d'image et GOP non lus ») reste la seule indication ; aucun message nouveau.
  - **Branchements dans `bmff/media.rs`** : `TrackPass` reçoit `decl_seen: Vec<DeclSeen>`, rempli par `resolve_next` (`media.rs:774-801`) et `table_sample` (`:2002`), vidé par `Pass::drain` vers `DeclaredChecker::video_sample` ; `param_set` est appelé depuis `take_events` (`:434`, le `Span` trouvé par `file_offset` `:460` dit `inserted`) ; `tables` dans `check_film` (`:2654`) après `check_movie` ; `Pass.decl_check = DeclaredChecker::new(settings.declared)` dans `run` ; `set_movie(…, 0)` dans `read_film` après `parse_movie` (`:2611`), puis dans `Pass::new_init` (`:1824`) à côté de `reader.set_movie` (`:1871`) ; `fragment` dans `Pass::read_fragments` (`:1476`) juste après `see_fragment` (`:1553`) ; `finish(true)` à la fin de `index_all` (`:2958`), `finish(false)` dans `run` (`:2406-2437`) sur `Err` (annulation comprise) avant `sinks.flush`. Les constats passent par `pass.warn(to_message(&f, segment, idx, &pass.declared))` et l'écriture par lots de M8b.

- [ ] **Étape 1 :** écrire les tests de `bmff_declared_sync.rs` (chaque cas compte les messages de sous-famille `Declared` de la base après l'indexation) :
  - `stss_cites_p_frame_error` (`covers("MP4.DECL.01")`) : MP4 construit par `es_samples(es_h264)` dont l'échantillon de la 1re image P (type lu par l'index de l'ES) passe à `sync: true` ⇒ un seul `mp4-decl-sync-not-rap`, erreur, `track` 1, `sample` = rang + 1, `count` 1, `field` « stss », `measured` « P », contexte `box` « moov/trak/mdia/minf/stbl/stss », offset de la `stss`, `decode_idx` = rang.
  - `trun_marks_non_idr_sync_error` (`covers("MP4.DECL.01")`) : fMP4 construit par `es_samples(es_h264)` en `Layout::Fragmented { samples_per_fragment: 25, sidx: false, styp: None, tfdt: true, one_track_per_fragment: false, defaults_in: DefaultsIn::Trun }` (drapeaux par échantillon dans le `trun`), avec `sync: true` posé avant `build` sur tous les `SampleSpec` du fragment de rang 2 (`moof[2]`, échantillons 50 à 74) ⇒ un `mp4-decl-sync-not-rap`, `field` « trun », contexte `box` « moof[2]/traf/trun », `count` = échantillons du fragment 2 qui ne sont pas des points d'accès (relevés par l'index de l'ES), `sample` = le 1er d'entre eux. Indépendant de FFmpeg. (`DefaultsIn::Tfhd` est écarté : il exige des échantillons de même durée et de même taille par `traf`, `ma-testkit/src/bmff.rs:808-817`, et `build` panique sur les AU réelles.)
  - `idr_not_marked_warning` (`covers("MP4.DECL.01")`) : `es_samples(es_h264)`, 2e IDR à `sync: false` ⇒ un `mp4-decl-rap-not-sync`, avertissement, `measured` « IDR ».
  - `clean_corpus_no_declared_message` (`covers("MP4.DECL.01")`) : `mp4_h264_aac`, `mp4_hevc`, `mp4_aac_ac3`, `mov_h264`, `fmp4_ref`, `mp4_decl`, `fmp4_decl`, `mp4_intra_refresh`, `mp4_open_gop` ⇒ aucun message `Declared` (liste reprise par les Tâches 5 à 7).
  - `recovery_point_sync_either_way_fine` : `es_samples` de l'ES de `h264_360p_intra_refresh` (extrait par l'index TS), points de reprise sur P marqués puis non marqués ⇒ aucun message.
  - `many_fragments_one_message_with_count` (point d'attention 5) : fMP4 construit de 40 000 fragments d'un échantillon (`Layout::Fragmented { samples_per_fragment: 1, sidx: false, styp: None, tfdt: true, one_track_per_fragment: false, defaults_in: DefaultsIn::Trun }`), AU de `es_h264` en boucle, tous `sync: true` ⇒ exactement un `mp4-decl-sync-not-rap` de `count` = nombre d'AU non point d'accès, et au plus deux lignes `Declared` au rapport.
  - `cancelled_index_rap_counts_only_indexed` (point d'attention 2) : le fichier de `trun_marks_non_idr_sync_error`, ouvert par `open_gated` (`tests/common/gated.rs`) à barrière à la fin du 2e `moof`+`mdat` ; attente de `published(track) > 0`, `cancel_index()`, **puis** `Gated::release()` (la passe, bloquée dans `read_at` à la barrière, ne voit pas l'annulation tant que la barrière tient ; le drapeau étant posé avant la levée, elle s'arrête à son prochain contrôle, `media.rs:905`), puis `wait_pass_end(10 s)` (vrai exigé), puis lecture des messages ⇒ `count` ≤ échantillons indexés, aucun message des Tâches 6 et 7.
  - `encrypted_track_no_stream_checks` (point d'attention 4) : `mp4_cenc` ⇒ aucun message `Declared` ; index de la vidéo : I exactement aux échantillons de `stss`, P ailleurs ; le même fichier dont `stss` cite une image P (`BoxEdit::Entry`) ⇒ toujours aucun message `Declared` (les contrôles de tables de M8b restent).
  - (ma-engine) `declared_row_in_report` (`covers("MP4.DECL.01")`) : le fichier de `stss_cites_p_frame_error` ouvert par le moteur ; ligne `family: Mp4`, `sub_family: "Declared"`, `box_pos.path == "moov/trak/mdia/minf/stbl/stss"`, `row.frame.map(|f| f.decode_idx) == Some(rang)`.
  - `catalog_is_complete` (`crates/ma-open/src/messages.rs`) reste vert (onze messages, FR et EN) ; `bmff_fragmented` reste vert avec `Gated` importé de `common/gated.rs`.
- [ ] **Étape 2 :** `cargo nextest run -p ma-open bmff_declared_sync`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter (squelette entier du contrôleur, contrôle des points d'accès, branchements dans `media.rs`, options d'ouverture, messages et textes FR/EN des onze messages, déplacement de `Gated`).
- [ ] **Étape 4 :** `cargo nextest run -p ma-open -p ma-engine` (dont `index_guard`). Attendu : vert.
- [ ] **Étape 5 :** commit `feat(ma-open): contrôles MP4 déclaré/mesuré, images-clés contre vrais points d'accès`.

### Task 5: configuration, dimensions, aspect et couleurs contre le flux

**Fichiers :**
- Modifier : `crates/ma-open/src/bmff/declared.rs` (`param_set`, contrôles de configuration et d'image), `crates/ma-open/src/bmff/media.rs` (`take_events` : jeux du découpeur ⇒ `param_set` avec `inserted`)
- Test : `crates/ma-open/tests/bmff_declared_params.rs`
- Exigences couvertes : `MP4.DECL.02`, `MP4.DECL.03`.

**Interfaces :**
- Consomme : Tâche 1 (`VisualInfo`, `Colr`, `HevcConfig.compat`, `DeclOffsets`), Tâche 3 (`stream_decl`, `param_diff`, `StreamDecl`), Tâche 4 (`ParamSeen`, `DeclaredChecker`), Tâche 2 (`BoxEdit`), M8b (`Track.width`/`height`, `Registry::open_variant`, `ma_testkit::hls::{HlsSpec, HlsFixture}`).
- Décidé :
  - **SPS de référence d'une entrée d'échantillon** : le 1er SPS de sa configuration (`avcC`/`hvcC`, VPS cité compris) ; s'il n'y en a pas (`avc3`/`hev1` vides), le 1er SPS du flux vu pour un échantillon de cette entrée ; MPEG-2 : le 1er `sequence_header` du flux. `stream_decl` de ce SPS sert aux contrôles d'en-tête, d'image (ici) et de fréquence (Tâche 7) ; ils tournent dès qu'il est connu (au `moov` dans le cas courant).
  - **En-tête de configuration** (`mp4-decl-config-field`, boîte `avcC`/`hvcC`) : `avcC` `AVCProfileIndication`, `profile_compatibility`, `AVCLevelIndication` contre `profile`, `compat`, `level` du SPS de référence ; `hvcC` `general_profile_space`, `general_tier_flag`, `general_profile_idc`, compatibilité, `general_level_idc`.
  - **Jeux du flux** (`mp4-decl-param-set`) : un jeu **du flux** (`inserted == false`) de même genre et identifiant qu'un jeu de la configuration et d'octets différents ⇒ un message par champ de `param_diff`. Le découpeur ne rend pas un jeu identique à celui en vigueur (`ma-es/src/events.rs:174`, `Sets::identical`), et la passe réinsère les jeux de l'entrée devant le point d'accès suivant après un jeu du flux (`media.rs:2095`, `tp.inband`) : un SPS du flux répété revient donc à chaque point d'accès. Le contrôleur garde en plus l'empreinte des derniers octets jugés par (période, entrée, genre, identifiant) (défense, coût nul). Position : la boîte de configuration ; `sample` et `decode_idx` de la 1re occurrence.
  - **Image** : entrée visuelle `width`/`height` contre `seq.width`/`seq.height` (`mp4-decl-dims`, boîte de l'entrée) ; `tkhd` (`Track.width`/`Track.height`, partie entière du 16.16) contre la taille d'affichage `seq.width × sar_n / sar_d` (SAR du VUI si le flux en déclare une, sinon de `pasp`, sinon 1:1 — corrigé à la revue finale : la mesure vient du flux, MP4.DECL.03) et `seq.height`, écart > 1 pixel (`display_width`, `display_height`, boîte `tkhd`) ; `pasp` contre `seq.sar` par produits croisés (`mp4-decl-pasp`) ; `colr` `nclx`/`nclc` contre `colour` et `full_range` (`mp4-decl-colr`). Comparés seulement si les deux côtés existent.
  - Clé de période : après `set_movie`, les configurations et SPS de référence sont ceux du nouvel init.
  - MPEG-2 (relecture de la Tâche 5) : pas de SAR (le flux déclare un DAR) ; ni `pasp`, ni largeur d'affichage du `tkhd` (une SAR de 1:1 ferait signaler un `tkhd` anamorphosé correct) ; dimensions de l'entrée et hauteur d'affichage seulement.
  - Publication (relecture de la Tâche 5, C3) : ce qui vient d'un jeu du flux attend la publication de l'image qui le porte ; constats de valeurs gardés au plus `MAX_VALS` (4 096), au-delà `mp4-decl-limit` (`kind` `findings`).

- [ ] **Étape 1 :** écrire les tests (un fichier fautif par cas, qui lève exactement son message `Declared`, avec les deux valeurs) :
  - `avcc_level_31_vs_sps_40` (`covers("MP4.DECL.02")`) : `es_samples(es_h264)` sans jeux dans le flux, `avcC` dont l'en-tête dit 31 et dont le SPS a `level_idc` 40 (octet 3 du NAL) ⇒ `mp4-decl-config-field`, `field` « level », `declared` 31, `measured` 40, boîte `…/stsd/avc1/avcC`.
  - `identical_sps_no_message` (`covers("MP4.DECL.02")`) : `mp4_decl` (SPS répétés dans le flux, identiques) ⇒ aucun message.
  - `inband_sps_differs_lists_fields` (`covers("MP4.DECL.02")`) : `mp4_decl` + `BoxEdit::Bytes` sur le `level_idc` du SPS de l'`avcC` et `BoxEdit::Set { avcC, level }` à la même valeur ⇒ `mp4-decl-param-set`, `field` « level_idc », `kind` « SPS », `count` = nombre d'échantillons synchrones de la piste vidéo de `mp4_decl` (alternance configuration réinsérée / flux), aucun `config-field`. Si la mesure diffère : la noter au journal et le dire au contrôleur avant de toucher la passe.
  - `hvcc_tier_level_mismatch` (`covers("MP4.DECL.02")`) : `mp4_hevc` + `BoxEdit::Set { hvcC, level, level + 3 }` ⇒ `field` « level ».
  - `init_change_rekeys_config_comparison` (point d'attention 1) : `HlsSpec::fmp4("hls_cmaf", 1, 5)` avec `map_change_at: Some(3)` (2e init = celle de la variante 1 de `hls_cmaf`, 320×180 au lieu de 640×360), ouverte par `Registry::open_variant` (comme `crates/ma-open/tests/hls_fmp4.rs`) ⇒ aucun message `Declared`.
  - (`covers("MP4.DECL.03")`) sur `mp4_decl` modifié par `BoxEdit::Set` : `entry_width_mismatch` (`width` + 16 ⇒ `declared` 656, `measured` 640), `entry_height_mismatch`, `tkhd_display_size_mismatch` (`tkhd` `width` + 100 ⇒ `display_width`), `pasp_vs_vui_sar` (`pasp` 4:3 ⇒ `declared` « 4:3 », `measured` « 1:1 »), `colr_primaries_mismatch` (9), `colr_transfer_mismatch` (16), `colr_matrix_mismatch` (9), `colr_full_range_mismatch`.
  - `colr_or_vui_absent_no_message` (`covers("MP4.DECL.03")`) : `colr` retiré (`BoxEdit::Remove`) ⇒ rien ; `mp4_h264_aac` (selon que son VUI a une description de couleur) ⇒ rien.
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
- Consomme : Tâche 4 (`tables`, `fragment`, `finish`, `tests/common/gated.rs`), Tâche 2 (`BoxEdit`), M8b (`Track.{media_duration, tkhd_duration, edits, timescale}`, `Movie.{timescale, duration}`, `MovieExtends.fragment_duration`, `SampleTables`).
- Décidé :
  - **Image de la piste** `f` (timescale `t_f` de la piste) : durée d'échantillon la plus fréquente (vidéo : une image ; audio : une trame).
  - **Mesures** (non fragmenté, à `tables`) : `mdhd` ⇐ Σ durées des échantillons ; `tkhd` ⇐ Σ durées des entrées d'`elst` (timescale du film) s'il y a une liste, sinon `mdhd` mesuré ramené au timescale du film ; `mvhd` ⇐ max des `tkhd` mesurés, avec l'image de la piste qui le donne. fMP4 **local** (à `finish`, index complet seulement) : `mehd` ⇐ max sur les pistes de Σ durées (`moov` + fragments), ramené au timescale du film ; `mvhd`, `mdhd`, `tkhd` d'un `moov` fragmenté ne sont pas jugés ; rien pour une variante.
  - **Seuil**, exact en `i128` : divergence si `|d·t_m − m·t_d| · t_f > f · t_d · t_m` (`d`, `t_d` déclaré ; `m`, `t_m` mesuré). Une durée déclarée de tous les bits à 1 (inconnue) n'est pas jugée. `declared`/`measured` en ms arrondies, ticks et `timescale` du déclaré en paramètres.
  - **`elst`** : pistes **vidéo** seulement, chaque entrée non vide doit avoir `media_time` égal à l'instant de composition (`dts + cts_offset`) d'un échantillon ; fMP4 : suivi au fil des fragments (ensemble des `media_time` encore cherchés), jugé à `finish` si l'index est complet. Position : la boîte `elst`, paramètre `entry`.

- [ ] **Étape 1 :** écrire les tests (`covers("MP4.DECL.04")` sauf mention ; fichiers `mp4_h264_aac` ou `mp4_decl` modifiés par `BoxEdit`, `f` lu dans le `stts` du fichier) :
  - `mdhd_beyond_one_frame` (vidéo, `mdhd.duration + 2f` ⇒ `field` « mdhd », `declared_ticks`, `measured_ticks` exacts) ; `mdhd_exactly_one_frame_ok` (`+ f` ⇒ rien) ; `mdhd_below_one_frame_ok` (`+ f − 1` ⇒ rien).
  - `audio_mdhd_beyond_one_aac_frame` : piste AAC à 48 kHz, `+ 1 025` ⇒ message ; `+ 1 024` ⇒ rien.
  - `tkhd_duration_mismatch` (+ 1 s), `mvhd_duration_mismatch` (+ 1 s).
  - `mehd_vs_fragments` : `fmp4_decl` + `mehd` (`BoxEdit::Insert` dans `moov/mvex` s'il manque, sinon `BoxEdit::Set`) à la durée + 5 s ⇒ `field` « mehd » ; à la durée exacte ⇒ rien.
  - `fragmented_moov_durations_not_checked` : `fmp4_decl` avec `mvhd.duration` changé ⇒ rien.
  - `elst_not_on_sample` : `BoxEdit::Entry { elst, 0, media_time, +1 }` sur la vidéo ⇒ `mp4-decl-elst-not-on-sample`, `entry` 0.
  - `aac_priming_edit_not_flagged` (point d'attention 3) : `elst` audio à `media_time` 2 112 ⇒ rien.
  - `cancelled_fmp4_index_no_duration_findings` (point d'attention 2) : `mehd` faux, ouvert par `open_gated` (barrière à la fin du 2e `moof`+`mdat`), `cancel_index()` après `published(track) > 0`, **puis** `Gated::release()`, puis `wait_pass_end(10 s)` (vrai exigé ; même ordre qu'en Tâche 4) ⇒ rien.
  - `clean_corpus_no_declared_message` reste vert.
- [ ] **Étape 2 :** `cargo nextest run -p ma-open bmff_declared_durations`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter.
- [ ] **Étape 4 :** `cargo nextest run -p ma-open`. Attendu : vert.
- [ ] **Étape 5 :** commit `feat(ma-open): durées déclarées et liste d'édition contre les échantillons`.

### Task 7: débits et fréquence d'images, réglage de tolérance

**Fichiers :**
- Modifier : `crates/ma-open/src/bmff/declared.rs` (débits par `ma_bmff::rates`, fréquence)
- Modifier : `crates/ma-engine/src/api/settings.rs` (`Mp4Settings`, `Settings.mp4`, `pub(crate) const BITRATE_TOLERANCE_PCT: std::ops::RangeInclusive<u32> = 1..=100`, comme les autres bornes), `crates/ma-engine/src/settings.rs` (ligne `("mp4", "bitrate_tolerance_pct", …)` dans `bounds()`, que `clamp_table` parcourt, et branche de `clamp`, `bound("mp4.bitrate_tolerance_pct", …)`), `crates/ma-engine/src/api/ts.rs` (`BITRATE_TOLERANCE_PCT_MIN`, `BITRATE_TOLERANCE_PCT_MAX`, comme `ALIGN_TOLERANCE_MS_MAX`), `crates/ma-engine/src/engine.rs` (`Engine::registry()` pose `OpenOptions.declared` d'après `settings.mp4`, à chaque ouverture), `contract/` (régénéré)
- Test : `crates/ma-open/tests/bmff_declared_rates.rs`, `crates/ma-engine/src/settings.rs` (`mod tests`)
- Exigences couvertes : `MP4.DECL.05`.

**Interfaces :**
- Consomme : Tâche 1 (`Btrt`, `esds_rates`, `ma_bmff::rates::{SlidingMax, avg_bitrate}`), Tâche 3 (`StreamDecl.seq.frame_rate`, `frame_timing`), Tâche 4 (`DeclaredOptions`, `tests/common/gated.rs`), Tâche 2 (`BoxEdit`).
- Produit :
```rust
// ma-engine, API (ajout optionnel)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct Mp4Settings { /// Tolérance des débits déclarés (btrt, esds), en % ; 1 à 100 ; lue à l'ouverture.
                         pub bitrate_tolerance_pct: u8 /* 10 */ }
// Settings reçoit : #[serde(default)] #[ts(optional = nullable)] pub mp4: Option<Mp4Settings>   (None : valeurs par défaut)
pub(crate) const BITRATE_TOLERANCE_PCT: std::ops::RangeInclusive<u32> = 1..=100;   // exportée au TS par api/ts.rs (MIN, MAX)
```
- Décidé :
  - **Débit moyen** mesuré = `ma_bmff::rates::avg_bitrate` ; divergence si `|déclaré − mesuré| × 100 > tolérance × mesuré`. **Débit max** = `SlidingMax::max_bps` ; divergence si `mesuré_max × 100 > déclaré_max × (100 + tolérance)` (un max déclaré trop haut n'est pas une faute). Déclaré nul ⇒ non jugé. Sources : `btrt` puis `esds` (deux messages possibles, `source` les distingue). Non fragmenté : à `tables` ; fMP4 : alimenté par `fragment`, jugé à `finish` si l'index est complet. Paramètre `tolerance_pct` = tolérance **en vigueur à l'ouverture** (la doc du réglage le dit, comme `ott.align_tolerance_ms` de M8a). Aucun calcul de débit propre à `declared.rs` (la recette `mp4_decl` de la Tâche 2 appelle le même code).
  - **Fréquence** : seulement si `frame_timing` et `seq.frame_rate` existent, et si les durées vidéo sont constantes (toutes égales sauf la dernière). Divergence si `timescale × den ≠ delta × num` (`u128`). Position : boîte de configuration (ou entrée MPEG-2) ; valeurs « num/den » réduites.
  - **Bornes** : hors de 1 à 100, le moteur ramène la valeur (0 ⇒ 1, 200 ⇒ 100) et émet `settings-clamped`, comme les autres champs bornés.
  - SETTINGS_VERSION inchangé (section optionnelle).

- [ ] **Étape 1 :** écrire les tests :
  - `btrt_half_measured_bitrate` (`covers("MP4.DECL.05")`) : `mp4_decl` + `BoxEdit::Set { btrt, avg_bitrate, mesuré / 2 }` (mesuré calculé dans le test par `ma_bmff::rates::avg_bitrate` sur `ma_bmff::samples`) ⇒ `mp4-decl-bitrate`, `field` « avgBitrate », `source` « btrt », `declared` et `measured` exacts, `tolerance_pct` 10.
  - `within_tolerance_no_message` (`covers("MP4.DECL.05")`) : `avg_bitrate` = mesuré × 1,09 ⇒ rien.
  - `tolerance_option_applied` (`covers("MP4.DECL.05")`) : mesuré × 1,07 avec `bitrate_tolerance_pct` 5 ⇒ message, `tolerance_pct` 5.
  - `esds_max_below_sliding_max` : `esds` `max_bitrate` = max mesuré / 4 ⇒ `field` « maxBitrate », `source` « esds ».
  - `zero_declared_means_unknown` : `avg_bitrate` 0 ⇒ rien.
  - `frame_rate_vui_vs_stts` (`covers("MP4.DECL.05")`) : `mp4_decl`, `stts` vidéo réécrit à une durée de 30 i/s (`BoxEdit::Table`) ⇒ `mp4-decl-frame-rate`, `declared` « 25/1 », `measured` « 30/1 » (les messages de durée éventuels ne sont pas vérifiés ici).
  - `variable_stts_no_frame_rate_check` : deux durées alternées ⇒ pas de `frame-rate`.
  - `cancelled_fmp4_no_bitrate_findings` (point d'attention 2) : `fmp4_decl` à `btrt` faux, ouvert par `open_gated` (barrière à la fin du 2e `moof`+`mdat`), `cancel_index()` après `published(track) > 0`, **puis** `Gated::release()`, puis `wait_pass_end(10 s)` (vrai exigé ; même ordre qu'en Tâche 4) ⇒ rien.
  - (ma-engine, `src/settings.rs` `mod tests`) `mp4_settings_default_and_bounds` (`covers("MP4.DECL.05")`) : `Settings.mp4 == None` ⇒ tolérance 10 dans `OpenOptions.declared` posé par `Engine::registry()` ; 0 ramené à 1 et 200 à 100, chacun avec `settings-clamped` ; une valeur réglée vaut pour l'ouverture suivante ; aller-retour TOML.
  - `clean_corpus_no_declared_message` reste vert (un écart sur un fichier propre se diagnostique avant tout réglage de seuil : noter le cas dans le journal et le dire au contrôleur).
- [ ] **Étape 2 :** `cargo nextest run -p ma-open bmff_declared_rates` et `cargo nextest run -p ma-engine mp4_settings`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter.
- [ ] **Étape 4 :** `MA_BLESS=1 cargo nextest run -p ma-engine contract`, `git diff contract/v1-names.txt` (ajouts seulement), puis `cargo nextest run -p ma-open -p ma-engine`. Attendu : vert.
- [ ] **Étape 5 :** commit `feat: débits et fréquence déclarés contre mesurés, tolérance réglable`.

### Task 8: interface, réglage de tolérance et sous-famille du rapport

**Fichiers :** `app/src/components/SettingsDialog/{OttSection.tsx, model.ts, SettingsDialog.m8.test.tsx, model.test.ts}`, `app/src/components/ReportTable/ReportTable.test.tsx` (filtre de sous-famille), `locales/{fr,en}/ui.ftl`
- Exigences couvertes : `MP4.DECL.05` (réglage). Tests Vitest (jsdom).

**Interfaces :**
- Consomme : `Settings.mp4`, `Mp4Settings`, `BITRATE_TOLERANCE_PCT_MIN`/`MAX` (Tâche 7, contrat régénéré), sous-famille `Declared` (Tâche 4).
- Décidé : dans la section OTT de M8a (`OttSection.tsx`), un intertitre « MP4 » (composant `Group`, comme les autres intertitres) et un champ numérique « Tolérance des débits déclarés » / « Declared bitrate tolerance » (%, 1 à 100, défaut 10), infobulle « S'applique à la prochaine ouverture d'un MP4 ; de MIN à MAX % » / « Applies when an MP4 is next opened; MIN to MAX % » (bornes lues dans le contrat). `NumField` reçoit `"bitrate_tolerance_pct"` (`max: U8_MAX`, `get`/`set` sur `mp4Of(s)`, `MP4_DEFAULTS = { bitrate_tolerance_pct: 10 }`) ; dans `model.ts`, `"bitrate_tolerance_pct"` ajouté à l'`Exclude` de `TrNumber` (`:120`, ce n'est pas un seuil TR 101 290) et `mp4: MP4_DEFAULTS` à `SECTION_DEFAULTS` (`:236`, nécessaire au marquage « modifié »). Le dialogue ne refuse que ce qui sort du type (`parseNumber`) ; les bornes métier sont ramenées par le moteur (Tâche 7). Clés `set-mp4-grp`, `set-mp4-bitrate-tol`, `set-mp4-bitrate-tol-tip`, FR et EN. Le filtre de sous-famille de `ReportTable` est un champ texte avec un `datalist` des valeurs brutes de `sub_family` : aucune clé `report-sub-mp4-*` à lire. Thèmes sombre et clair par les classes existantes de la section ; focus unique inchangé.

- [ ] **Étape 1 :** écrire les tests Vitest :
  - (`SettingsDialog.m8.test.tsx`, `model.test.ts`) Le champ montre 10 quand `settings.mp4` est absent ; une saisie de 5 enregistre `{ mp4: { bitrate_tolerance_pct: 5 } }` ; 256 et « abc » refusés à la saisie ; 0 et 101 acceptés par le dialogue (ramenés par le moteur, test de la Tâche 7) ; l'infobulle cite `BITRATE_TOLERANCE_PCT_MIN` et `BITRATE_TOLERANCE_PCT_MAX` (`covers("MP4.DECL.05")`).
  - Le champ marqué « modifié » suit `overridden.ts` comme les autres.
  - (`ReportTable.test.tsx`) Le `datalist` du filtre de sous-famille propose `Declared` quand une ligne de cette sous-famille est chargée, et le filtre `Declared` ne garde qu'elle (sans ID d'exigence, sans test de libellé FR/EN).
- [ ] **Étape 2 :** `npm run test:unit -- SettingsDialog model ReportTable`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter.
- [ ] **Étape 4 :** `npm run test:unit`, le type, le lint et `i18n.test.tsx`. Attendu : vert.
- [ ] **Étape 5 :** commit `feat(app): réglage de tolérance des débits MP4, sous-famille déclaré/mesuré`.

### Task 9: injecteur de défauts MP4 (`cargo xtask corpus gen`)

**Fichiers :**
- Modifier : `xtask/src/corpus/mp4.rs` (`Kind::Injected` pour les `mp4x_*` : application par `ma_testkit::bmff_edit::apply` à la source, copie des entrées multi-fichiers, `check_fingerprint`), `xtask/src/corpus.rs` (champs d'`Entry` `mp4_target`, `mp4_edit`, `mp4_expect` ; tests de compte : 79 → 79 + R, R = nombre de recettes ; `bmff_entries_are_read_with_their_tracks` exclut les entrées `mp4_injected` par leur feature), `corpus/manifest.toml` (recettes et attentes), `crates/ma-testkit/src/corpus.rs` (`Mp4Expect`, `Mp4EditSpec`, lecture ; compte 79 + R ; liste BMFF qui exclut `mp4_injected`), `crates/ma-open/tests/index_guard.rs` (`bmff_entries_are_not_guarded` : `bmff.len() == 17` en filtrant `!e.has("mp4_injected")`). `app/tests/bridge/manifest.ts` n'est pas modifié (forme du §Task 2 « Manifeste »).
- Créer : `crates/ma-open/tests/mp4_injected.rs`
- Exigences couvertes : `MP4.DECL.06` ; au niveau du corpus, `MP4.CHECK.02` à `MP4.CHECK.07`.

**Interfaces :**
- Consomme : Tâche 2 (`BoxEdit`, `BoxSel`, `apply`, `field_names`), Tâches 4 à 7 (messages), M8b (messages `MP4.CHECK.*`, `ma_bmff::MESSAGES` (40 ids), `ma_open::MESSAGES` (21 ids `mp4-*`), `Registry::open_variant`).
- Produit (manifeste) :
```toml
[[file]]                                # copie des champs codec/size/fps/… de la source
name = "mp4x_stss_p"
file = "mp4x_stss_p.mp4"
derived_from = "mp4_decl"               # nom d'entrée ; multi-fichiers : `mp4_target = "v0/seg3.m4s"` désigne le fichier modifié (init : "v0/init_0.mp4")
features = ["bmff", "mp4_injected"]
fingerprint = "fnv1a64:<16 hex>"        # vérifiée par `check_fingerprint`
[[file.mp4_edit]]                       # op = set | entry | table | remove | duplicate | insert | bytes | set_size | truncate | append
op = "entry"
box = "moov/trak/mdia/minf/stbl/stss"
entry = 1
column = "sample"
value = 13
# op = "table" : rows = ["10 1000", "1 0", "239 1000"] ; op = "bytes" | "insert" | "append" : bytes = "<hexadécimal>"
[[file.mp4_expect]]                     # liste EXHAUSTIVE des messages de famille Mp4 attendus
id = "mp4-decl-sync-not-rap"
track = 1
count = 1
```
```rust
// ma-testkit
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)] #[serde(deny_unknown_fields)]
pub struct Mp4Expect { pub id: String, pub track: Option<u32>, pub field: Option<String>, pub count: Option<u64>, pub sample: Option<u64>, pub fragment: Option<u32> }
/// Forme du manifeste (`rows` en chaînes, `bytes` en hexadécimal), convertie en `BoxEdit`.
pub struct Mp4EditSpec { … }
impl Mp4EditSpec { pub fn to_edit(&self) -> Result<BoxEdit, BoxEditError>; }
// Entry reçoit : mp4_target: Option<String>, mp4_edit: Vec<Mp4EditSpec>, mp4_expect: Vec<Mp4Expect>
```
- Décidé :
  - L'empreinte de chaque fichier construit est portée par le champ `fingerprint` (`fnv1a64:<16 hex>`) et vérifiée par `check_fingerprint` (`corpus check`) ; une source dont l'empreinte change fait échouer la génération (« source modifiée : mettre à jour le manifeste »), comme l'injecteur TS de M3.
  - `mp4_expect` est relevé à l'écriture de la recette (conséquences comprises) et justifié par un commentaire TOML d'une ligne quand il compte plus d'un message.
  - **Classement des messages** : chaque id `mp4-*` de `ma_bmff::MESSAGES` et de `ma_open::MESSAGES` est classé dans au moins une des trois listes du test, et l'union égale le catalogue ; `NOT_CONTROLS` et `NOT_INJECTED` sont disjoints entre eux et des **messages principaux** des recettes (colonne « Message principal attendu »). Un `mp4_expect` peut en plus contenir, en conséquence d'une recette, un id de `NOT_CONTROLS` (par exemple `mp4-sample-limit`) : c'est permis, le test ne l'interdit pas :
    - `NOT_CONTROLS` (limites de l'analyseur ou informations) : `mp4-codec-unsupported`, `mp4-no-video`, `mp4-too-many-fragments`, `mp4-encrypted`, `mp4-fragment-no-init`, `mp4-init-incompatible`, `mp4-sample-limit`, `mp4-box-read-limit`, `mp4-count-limit`, `mp4-head-units-limit`, `mp4-param-sets-limit`, `mp4-video-tracks-limit`, `mp4-events-capped`, `mp4-events-unsettled`, `mp4-event-bytes-capped`, `mp4-event-sample-too-large`, `mp4-presentation-order`, `mp4-track-order`, `mp4-init-change-track` ;
    - un `mp4_expect` d'au moins une recette (table ci-dessous) ;
    - `NOT_INJECTED` (raison écrite) : aucun prévu (`mp4-box-limit` a sa recette : `udta` est descendue, `max_depth` 16) ; une recette qui ne lève pas son message va ici avec la raison, et le contrôleur en est informé.
  - **Recettes** (sources : D = `mp4_decl`, F = `fmp4_decl`, A = `mp4_h264_aac`, H = `mp4_hevc`, E = `fmp4_emsg`, V = `fmp4_evte`, C = variante 0 de `hls_cmaf`, playlist, init `v0/init_0.mp4` et segments `v0/seg0.m4s` … `seg4.m4s` copiés, `mp4_target` = `v0/seg3.m4s`) ; « n » = valeur relevée sur la source à l'écriture :

| Recette | Src | Modification | Message principal attendu |
|---|---|---|---|
| `mp4x_stss_p` | D | `entry` `stss`[1] := n° d'un échantillon P | `mp4-decl-sync-not-rap` |
| `mp4x_stss_drop_idr` | D | `table` `stss` sans sa 2e entrée | `mp4-decl-rap-not-sync` |
| `mp4x_frag_all_sync` | F | tout le fragment 2 marqué synchrone, selon la boîte relevée en Tâche 2 : défaut dans `tfhd` ou `trex` ⇒ `set` `default_sample_flags` := 0 (`moof[2]/traf/tfhd` ou `moov/mvex/trex`) ; drapeaux par échantillon dans `trun` ⇒ une op `entry` `moof[2]/traf/trun` colonne `flags` := 0 par échantillon non synchrone (liste relevée à l'écriture) ; `first_sample_flags` seul plus un défaut ⇒ la cible est ce défaut | `mp4-decl-sync-not-rap` |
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
| `mp4x_box_header_truncated` | D | `append` de 4 octets `00 00 01 00` | `mp4-box-header-truncated` |
| `mp4x_box_remnant` | D | `insert` dans `moov/udta` (ou à la fin de `moov`) de 5 octets bruts | `mp4-box-remnant` |
| `mp4x_box_overflow` | D | `set_size` dernière fille de `moov/trak[0]` + 64 | `mp4-box-overflow` |
| `mp4x_box_size_invalid` | D | `set_size` `moov/udta` (ou une `free` insérée) := 4 | `mp4-box-size-invalid` |
| `mp4x_box_limit` | D | `insert` dans `moov` de 17 `udta` imbriquées (profondeur 18 > `max_depth` 16) | `mp4-box-limit` (avertissement, Ruling 13 de M8b) |
| `mp4x_box_missing` | D | `remove` `moov/trak[1]/mdia/minf/stbl/stco` | `mp4-box-missing` |
| `mp4x_box_duplicate` | D | `duplicate` `moov/mvhd` | `mp4-box-duplicate` |
| `mp4x_box_version` | D | `set` `mvhd` `version` := 3 | `mp4-box-version-unknown` |
| `mp4x_box_flags` | D | `set` `moov/trak/mdia/minf/stbl/stts` `flags` := 1 (comme le test `unknown_flags` de M8b, `crates/ma-bmff/tests/check_movie.rs`) | `mp4-box-flags-unknown` |
| `mp4x_data_external` | D | `set` `moov/trak/mdia/minf/dinf/dref/url ` `flags` := 0 | `mp4-data-external` |
| `mp4x_sample_entry_invalid` | D | `entry` `stsc`[0] `entry` := 9 | `mp4-sample-entry-invalid` |
| `mp4x_track_id_duplicate` | D | `set` `moov/trak[1]/tkhd` `track_id` := 1 | `mp4-track-id-duplicate` |
| `mp4x_count_mismatch` | D | `set` `stsz` `sample_count` − 1 | `mp4-sample-count-mismatch` |
| `mp4x_sample_out_of_file` | D | `entry` dernier `stco` := taille du fichier + 1 000 | `mp4-sample-out-of-file` |
| `mp4x_sample_outside_mdat` | D | `entry` `stco`[0] audio := offset du `moov` | `mp4-sample-outside-mdat` |
| `mp4x_sample_overlap` | D | `entry` `stco`[1] audio := `stco`[1] vidéo | `mp4-sample-overlap` |
| `mp4x_stss_out_of_range` | D | `entry` dernière `stss` := échantillons + 5 | `mp4-stss-out-of-range` |
| `mp4x_dts_not_increasing` | D | `table` `stts` vidéo `["10 d", "1 0", "reste d"]` | `mp4-dts-not-increasing` |
| `mp4x_negative_pts` | D | `remove` `edts` vidéo, `table` `ctts` (version 1) au 1er décalage négatif | `mp4-negative-pts` |
| `mp4x_elst_beyond`, `mp4x_elst_rate`, `mp4x_elst_partial` | D | `entry` `elst` durée × 2 ; `rate` := 2·65 536 ; `table` à deux entrées normales | `mp4-elst-beyond-track`, `-rate-unsupported`, `-partial` |
| `mp4x_mfhd` | F | `set` `moof[3]/mfhd` `sequence` := 1 | `mp4-mfhd-not-increasing` |
| `mp4x_tfdt_gap` | F | `set` `moof[3]/traf/tfdt` + 5 images | `mp4-tfdt-gap` |
| `mp4x_trun_outside` | F | `set` `moof[2]/traf/trun` `data_offset` + 1 000 000 | `mp4-trun-outside-mdat` |
| `mp4x_tfhd_unknown` | F | `set` `moof[2]/traf[1]/tfhd` `track_id` := 9 | `mp4-tfhd-unknown-track` |
| `mp4x_samples_beyond_file` | F | `truncate` au milieu du dernier `mdat` | `mp4-samples-beyond-file` |
| `mp4x_fragments_without_mvex` | F | `remove` `moov/mvex` | `mp4-fragments-without-mvex` |
| `mp4x_sidx_size`, `_duration`, `_sap` | F | `entry` `sidx`[2] `size` + 8, `duration` + 1 000, `sap` := 0 | `mp4-sidx-mismatch` (`field`) |
| `mp4x_cmaf_tracks` | F | `insert` `cmfc` dans les marques (`set_compatible_brand`) | `mp4-cmaf-multiple-tracks` |
| `mp4x_cmaf_fragments` | C | `append` du `moof`+`mdat` de `v0/seg4.m4s` à `v0/seg3.m4s` | `mp4-cmaf-multiple-fragments` |
| `mp4x_cmaf_not_sap` | C | `set` `trun` `first_sample_flags` non synchrone | `mp4-cmaf-not-sap` |
| `mp4x_cmaf_tfdt` | C | `remove` `moof/traf/tfdt` | `mp4-cmaf-tfdt-missing` |
| `mp4x_cmaf_init_samples` | C (init `v0/init_0.mp4`) | `table` `stts`/`stsz`/`stsc`/`stco` d'un échantillon dans l'init | `mp4-cmaf-init-has-samples` |
| `mp4x_cmaf_emsg_after_moof` | C | `insert` après `moof` d'une copie de l'`emsg` du segment | `mp4-cmaf-emsg-after-moof` |
| `mp4x_emsg_version` | E | `set` `emsg[0]` `version` := 2 | `mp4-emsg-version-unknown` |
| `mp4x_emsg_scheme` | E | `bytes` 1er octet du schéma de `emsg[0]` := 0 | `mp4-emsg-scheme-empty` |
| `mp4x_emsg_timescale` | E | `set` `emsg[0]` `timescale` := 0 | `mp4-emsg-timescale-zero` |
| `mp4x_emsg_misplaced` | C | `insert` après `moof` d'un `emsg` v1 (`BoxBuf`) | `mp4-emsg-misplaced` |
| `mp4x_emsg_conflict` | E | `duplicate` `emsg[0]` puis `bytes` sur les données de la copie | `mp4-emsg-conflict` |
| `mp4x_event_sample_invalid` | V | `bytes` 1er type de boîte du 1er échantillon `evte` := `xxxx` | `mp4-event-sample-invalid` |

- [ ] **Étape 1 :** écrire les tests :
  - (xtask) `mp4_recipes_parse` : toutes les recettes se lisent (`Mp4EditSpec::to_edit`, `rows` et `bytes` compris) et désignent des boîtes de leur source (`BoxSel::parse`, `field_names`).
  - (xtask) `mp4_injection_byte_identical` (`covers("MP4.DECL.06")`) : chaque recette appliquée deux fois à la source générée donne les mêmes octets, d'empreinte égale au `fingerprint` du manifeste.
  - (ma-open) `every_mp4_check_has_injected_case` (`covers("MP4.DECL.06")`) : chaque id `mp4-*` de `ma_bmff::MESSAGES` et de `ma_open::MESSAGES` est dans `NOT_CONTROLS`, `NOT_INJECTED` ou au moins un `mp4_expect` ; l'union égale le catalogue (un id nouveau sans classement fait échouer le test) ; `NOT_CONTROLS` ∩ `NOT_INJECTED` = ∅ et aucun des deux ne contient le message principal d'une recette (conséquences permises dans `mp4_expect`).
  - (ma-open) `injected_files_raise_exactly_expected` (`covers("MP4.DECL.06", "MP4.CHECK.02", "MP4.CHECK.03", "MP4.CHECK.04", "MP4.CHECK.05", "MP4.CHECK.06", "MP4.CHECK.07")`) : chaque entrée `mp4_injected` ouverte (fichier par `Registry::open` ; variante par `Registry::open_variant`, comme `crates/ma-open/tests/hls_fmp4.rs`), index complet, délai borné par fichier ; l'ensemble des messages de famille `Mp4` égale `mp4_expect` (id, et `track`, `field`, `count`, `sample`, `fragment` quand ils sont donnés) ; les sources D, F, A, H, E, V, C n'en lèvent aucun.
  - (xtask, ma-testkit, ma-open) comptes : 79 + R entrées ; listes BMFF figées toujours à 17 (entrées `mp4_injected` exclues par leur feature).
- [ ] **Étape 2 :** `cargo nextest run -p xtask mp4_` et `cargo nextest run -p ma-open mp4_injected`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter la lecture et l'application, écrire les recettes et leurs attentes.
- [ ] **Étape 4 :** `timeout 1800 cargo xtask corpus gen`, `cargo xtask corpus check` deux fois (mêmes empreintes), puis `cargo nextest run -p xtask -p ma-testkit -p ma-open`. Attendu : vert. Relever la place prise par les fichiers `mp4x_*` (attendu : quelques dizaines de Mo) ; vérifier la place sur le disque.
- [ ] **Étape 5 :** commit `test(corpus): injecteur de défauts MP4, un cas par contrôle MP4.CHECK et MP4.DECL`.

### Task 9b: télécharger une ressource puis l'ouvrir (moteur)

**Fichiers :**
- Créer : `crates/ma-net/src/download.rs` ; Modifier : `crates/ma-net/src/lib.rs` (`pub mod download`), `crates/ma-net/src/client.rs` (`HttpClient::get_to`, `HttpMeta.content_disposition`)
- Modifier : `crates/ma-store/src/workspace.rs` (`Workspace::downloads_dir`, compté par `usage`, vidé par `empty`)
- Créer : `crates/ma-engine/src/download.rs`, `crates/ma-engine/src/api/download.rs` ; Modifier : `crates/ma-engine/src/api/{mod.rs, methods.rs, event.rs}`, `crates/ma-engine/src/engine.rs` (`EngineOptions.downloads_dir`), `contract/` (régénéré), `locales/{fr,en}/engine.ftl`
- Test : `crates/ma-net/tests/download.rs`, `crates/ma-store/tests/workspace.rs` (cas ajoutés), `crates/ma-engine/tests/download.rs`
- Exigences couvertes : `NET.DL.01` (moteur).

**Interfaces :**
- Consomme : `ma_net::{HttpClient, HttpConfig, HttpMeta { len, accept_ranges, etag, last_modified, final_url, total }, NetError, NetErrorKind}`, `ma_store::Workspace` (`usage`, `empty`, `set_max_bytes`, `instance_bytes`, place libre `statvfs`), `ma_testkit::http::{TestServer, Fault::{CutAfter, CutOnce, NoRange, NoLength, StallAfter, Hold, Status, Redirect}}`, réglages `network.*` (délai de lecture, reprises `retries`, CA, « ignorer les erreurs de certificat ») appliqués comme pour une lecture à distance.
- Produit :
```rust
// ma-net (client.rs)
// HttpMeta reçoit : pub content_disposition: Option<String>
impl HttpClient {
    /// Corps de `url` écrit dans `out` par blocs de 64 Kio, sans le garder en mémoire ; `on_block(reçus, total)`
    /// après chaque bloc ; `max_bytes` : plafond (place libre), `TooLarge` au-delà ; délai de lecture entre deux blocs ;
    /// redirections, CA, `insecure` et identifiants d'URL comme `get`. Reprises : voir « Décidé ».
    pub fn get_to(&self, url: &Url, out: &mut std::fs::File, max_bytes: u64, cancel: &AtomicBool,
                  on_block: &mut dyn FnMut(u64, Option<u64>)) -> Result<HttpMeta, NetError>;
}
// ma-net (download.rs)
pub const MAX_NAME_BYTES: usize = 200;
/// Nom local : `filename` de Content-Disposition, sinon dernier segment du chemin de l'URL **demandée** (ni requête,
/// ni identifiants) ; sans séparateur, sans « .. », sans caractère de contrôle, borné à MAX_NAME_BYTES ;
/// à défaut « telechargement.<ext> » (`ext` du type détecté, sinon « bin »).
pub fn local_name(url: &Url, content_disposition: Option<&str>, detected_ext: Option<&str>) -> String;
/// `dir/name`, ou `dir/nom (1).ext`, `(2)`… : jamais un fichier existant.
pub fn unique_path(dir: &Path, name: &str) -> PathBuf;
/// XDG_DOWNLOAD_DIR (`$XDG_CONFIG_HOME/user-dirs.dirs`, `$HOME` développé), sinon `~/Téléchargements`, sinon `~/Downloads`.
/// Fonction pure : `home` et `xdg_config_home` sont des paramètres, jamais lus dans l'environnement ici.
pub fn user_downloads_dir(home: &Path, xdg_config_home: Option<&Path>) -> Option<PathBuf>;
// ma-store
impl Workspace { /// `<espace>/downloads` (créé à la demande) ; compté dans `usage().used_bytes` et `instance_bytes`, vidé par `empty`.
                 pub fn downloads_dir(&self) -> Result<PathBuf, StoreError>; }
// ma-engine
// EngineOptions reçoit : pub downloads_dir: Option<PathBuf>
//   `None` : `user_downloads_dir` de `HOME` et `XDG_CONFIG_HOME`, lus (lecture seule, `std::env::var_os`) au démarrage,
//   comme `config_dir` ; `Some(d)` : `d` tel quel (tests, sans `set_var`, interdit par `unsafe_code = "forbid"` en édition 2024).
// ma-engine, API (ajouts)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)] #[serde(rename_all = "snake_case")]
pub enum DownloadDest { Workspace, Downloads }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
pub struct DownloadId(pub u32);
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct DownloadRequest { pub url: String, pub dest: DownloadDest }   // la Tâche 9c ajoute le champ optionnel `hls`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)] #[serde(rename_all = "snake_case")]
pub enum DownloadState { Running, Done, Cancelled, Failed }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct DownloadInfo { pub id: DownloadId, pub url: String, pub state: DownloadState, pub received: u64,
    pub total: Option<u64>, pub files_done: u32, pub files_total: Option<u32>, pub rate_bps: u64,
    /// Fichier (ou manifeste local) à ouvrir, fini.
    pub path: Option<String>, pub missing: Vec<String>, pub error: Option<ApiError> }
// Engine : download_start(DownloadRequest) -> Result<DownloadId, ApiError> ; download_cancel(DownloadId) -> Result<(), ApiError> ;
//          download_info(DownloadId) -> Result<DownloadInfo, ApiError>
// Event reçoit : Download { info: DownloadInfo }   (au plus 4 par seconde, et à chaque changement d'état)
// ApiError : refus faute de place = Workspace { message } (clé `download-no-space`, paramètres `needed`, `free`) ;
//            destination « Téléchargements » introuvable = Workspace { message } (clé `download-no-dir`)
```
- Décidé :
  - Fil dédié par téléchargement (`ma-download-<id>`), hors du planificateur de session (aucune session n'existe encore) ; annulation par jeton, vue entre deux blocs : retour en moins de 500 ms (PERF.JOB.01), fichier partiel supprimé.
  - Écriture dans `<nom>.part` (le `File` passé à `get_to`) puis renommage à la fin ; un échec (HTTP, délai, longueur, place, annulation) supprime le `.part`.
  - **Reprises de `get_to`** (au plus `network.retries`, pauses de `get`) : une erreur reprenable **avant le 1er octet du corps** rejoue la requête comme `get`. **Après** : reprise par `Range: bytes=<longueur du .part>-` ; une réponse `206` dont `Content-Range` commence à cette longueur, et dont `ETag`/`Last-Modified` égalent ceux de la 1re réponse, est ajoutée à la suite ; toute autre réponse (`200` d'un serveur qui ignore `Range`, ressource changée) fait **vider le `.part` (`set_len(0)`, retour à 0) et tout réécrire** depuis le début de cette réponse. Jamais d'octets ajoutés en double. Reprises épuisées sur un corps court ⇒ `Protocol` (`download-length-mismatch`) ; arrêt plus long que le délai de lecture ⇒ `Timeout` (`download-stalled`).
  - Place : `HEAD` (ou en-têtes du `GET`) ; `Content-Length` > place libre du disque de destination (ou, destination espace de travail, > borne restante `max_bytes − instance_bytes`) ⇒ refus avant le 1er octet ; sans `Content-Length`, `max_bytes` = min(place libre − 64 Mio de marge, borne restante de l'espace), arrêt propre au-delà (`TooLarge` ⇒ `download-no-space`, `.part` supprimé).
  - Nom local : depuis l'URL demandée (identifiants et requête exclus), pas depuis `final_url` ; une redirection ne change pas le nom.
  - Messages `engine.ftl` : `download-no-space`, `download-no-dir`, `download-length-mismatch`, `download-stalled`, `download-done` (paramètres : valeurs et chemins seulement) ; erreurs HTTP par les clés `net-*` existantes.
  - « Ouvert comme un fichier local » : l'interface appelle `open` sur `DownloadInfo.path` ; aucune autre voie.
  - Aucune dépendance nouvelle (`rustix::fs::statvfs` est déjà employé par `ma-store`).

- [ ] **Étape 1 :** écrire les tests :
  - (ma-net) `local_name_from_path_and_disposition` (`covers("NET.DL.01")`) : `…/a/b/seg%201.ts?x=1` ⇒ « seg 1.ts » ; `Content-Disposition: attachment; filename="x.mp4"` ⇒ « x.mp4 » ; `filename="../../etc/passwd"` ⇒ « passwd » ; chemin vide ⇒ « telechargement.ts » (type détecté `ts`) ; nom de 400 octets ⇒ ≤ 200, extension gardée ; `http://alice:secret@h/a.ts?token=t` ⇒ « a.ts ».
  - `unique_path_never_overwrites` (`covers("NET.DL.01")`) : `a.ts` et `a (1).ts` présents ⇒ `a (2).ts`.
  - `user_downloads_dir_from_xdg` : `user-dirs.dirs` avec `XDG_DOWNLOAD_DIR="$HOME/Tél"` ⇒ `<home>/Tél` ; absent ⇒ `~/Téléchargements` s'il existe, sinon `~/Downloads` (dossiers temporaires passés en paramètres).
  - `get_to_streams_with_progress` (`covers("NET.DL.01")`) : `TestServer`, fichier de 5 Mio ⇒ octets égaux, `on_block` croissant jusqu'à (5 Mio, Some(5 Mio)), mémoire du test bornée (aucun `Vec` du corps).
  - `get_to_resumes_with_range_after_cut` (`covers("NET.DL.01")`) : `Fault::CutOnce(1000)` ⇒ succès, fichier égal à la source (5 Mio, aucun octet en double) ; `TestServer::requests` : 2e `GET` avec `Range` = `bytes=1000-`.
  - `get_to_restarts_when_range_ignored` : `Fault::CutOnce(1000)` et `Fault::NoRange` ⇒ succès, fichier de 5 Mio égal à la source (`.part` vidé puis réécrit, pas d'ajout).
  - `get_to_short_body_is_an_error` : `Fault::CutAfter(1000)` (chaque réponse coupée), `retries` 2 ⇒ `NetErrorKind::Protocol`, exactement 3 `GET` (1 + 2 reprises par `Range`), aucun succès.
  - `get_to_stall_times_out` : `Fault::StallAfter(1000)`, `read_timeout` 300 ms, `retries` 0 ⇒ `Timeout` en moins de 2 s.
  - `get_to_cancel_under_500ms` : `Fault::Hold`, annulation ⇒ `Cancelled` en < 500 ms.
  - (ma-store) `downloads_counted_and_emptied` (`covers("NET.DL.01")`) : 1 Mio écrit dans `downloads_dir()` ⇒ `usage()` +1 Mio ; `empty()` ⇒ dossier vide.
  - (ma-engine) `download_then_open_local` (`covers("NET.DL.01")`) : `download_start` (destination espace de travail) d'un `.ts` du corpus servi par `TestServer` ⇒ événements `Download` `Running` puis `Done`, `path` sous `downloads/`, `open(path)` ⇒ même `root` qu'une ouverture locale du fichier.
  - `download_refused_when_no_space` (`covers("NET.DL.01")`) : `Workspace::set_max_bytes` à 1 Mio, ressource de 5 Mio ⇒ `Failed` avec `download-no-space` avant tout octet écrit (aucun `.part`, un seul `HEAD` ou `GET` sans corps lu).
  - `download_without_length_stops_when_space_runs_out` (`covers("NET.DL.01")`) : `Fault::NoLength`, `set_max_bytes` à 1 Mio, ressource de 5 Mio ⇒ `Failed`, `download-no-space`, dossier sans `.part`.
  - `download_failures_remove_partial` (`covers("NET.DL.01")`, point d'attention 6) : `CutAfter(1000)` ⇒ `download-length-mismatch` ; `StallAfter(1000)` ⇒ `download-stalled` ; `Status(404)` ⇒ `net-status` ; chaque cas `Failed`, dossier sans `.part`.
  - `download_cancel_removes_partial` (point d'attention 6) : annulation pendant `Fault::Hold` ⇒ `Cancelled` en < 500 ms, aucun fichier.
  - `download_https_settings_apply` (`covers("NET.DL.01")`) : `TestServer::start_tls`, sans CA ⇒ `net-certificate` ; avec `ca_file` ⇒ `Done`.
  - `download_redirect_and_url_credentials` (`covers("NET.DL.01")`) : `Fault::Redirect("/b.ts")` sur `/a.ts`, URL `http://alice:secret@127.0.0.1:<port>/a.ts?token=t0k` ⇒ `Done`, fichier « a.ts » aux octets de `b.ts` ; aucun journal (`Debug`/`Display` de l'erreur d'un cas 404 de même URL) ne contient « alice » ni « secret », comme `credentials_are_shown_in_errors_and_masked_in_logs` de `ma-net`.
  - `download_dest_downloads_dir` (`covers("NET.DL.01")`) : moteur démarré avec `EngineOptions.downloads_dir = Some(<dossier temporaire>)` ; destination `Downloads` ⇒ fichier dans ce dossier, gardé après `empty()` ; `Some` d'un dossier absent ⇒ `Failed`, `download-no-dir`.
- [ ] **Étape 2 :** `cargo nextest run -p ma-net download get_to`, `-p ma-store downloads_`, `-p ma-engine download`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter.
- [ ] **Étape 4 :** `MA_BLESS=1 cargo nextest run -p ma-engine contract`, `git diff contract/v1-names.txt` (ajouts seulement), puis `cargo nextest run -p ma-net -p ma-store -p ma-engine`. Attendu : vert. Vérifier la place sur le disque.
- [ ] **Étape 5 :** commit `feat(net): télécharger une ressource puis l'ouvrir (NET.DL.01, moteur)`.

### Task 9c: copie locale d'un contenu HLS (moteur)

**Fichiers :**
- Créer : `crates/ma-open/src/ott/copy.rs` ; Modifier : `crates/ma-open/src/ott/mod.rs` (`pub mod copy`), `crates/ma-open/src/ott/hls.rs` (`read_manifest` lit l'origine d'une copie, voir « Décidé »), `crates/ma-open/src/ott/manifest.rs` (`OttManifest.local_copy`, `finding_messages`), `crates/ma-open/src/messages.rs` (`OTT_LOCAL_COPY`, `OTT_LOCAL_COPY_LIVE`), `crates/ma-engine/src/download.rs`, `crates/ma-engine/src/api/download.rs` (`HlsCopyChoice`, `HlsCopyPlanView`, `HlsVariantChoice`, champ `DownloadRequest.hls`), `crates/ma-engine/src/api/methods.rs` (`download_plan`), `contract/` (régénéré), `locales/{fr,en}/engine.ftl`
- Test : `crates/ma-open/tests/ott_copy.rs`, `crates/ma-engine/tests/download.rs` (cas ajoutés)
- Exigences couvertes : `NET.DL.02`.

**Interfaces :**
- Consomme : Tâche 9b (`HttpClient::get_to`, `unique_path`, `DownloadRequest`, `DownloadInfo`, fil de téléchargement, `EngineOptions.downloads_dir`), `ma_hls::{parse, Playlist, MasterPlaylist, MediaPlaylist, MediaSegment, MapRef, ByteRange, Key}`, `ma_open::ott::{cited, NET_CONNECTIONS}` (4 connexions, `crates/ma-open/src/ott/mod.rs:91`), `ma_open::ott::hls::{open_manifest, read_manifest}`, `OttManifest::finding_messages`, `ma_testkit::hls::{HlsSpec, HlsFixture}` (`audio_rendition`, `live`, `removed`, `key`), `ma_testkit::http::TestServer` (`requests`, `max_in_flight`).
- Produit (module réutilisé par M8d Tâche 17, `NET.DL.03`) :
```rust
// ma-open::ott::copy
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyItem { pub url: Url, /// Chemin relatif sous la destination : « <hôte>/<chemin du serveur> ».
                      pub rel: PathBuf, pub expected_len: Option<u64>, pub kind: CopyKind }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyKind { Manifest, Init, Segment }
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyPlan { pub items: Vec<CopyItem>, /// Playlists à réécrire : (rel, texte réécrit, texte d'origine).
                      pub rewrites: Vec<(PathBuf, String, String)>, pub estimate_bytes: u64, pub live: bool,
                      /// `rel` du manifeste local à ouvrir (copie du maître, ou de la playlist média demandée).
                      pub manifest: PathBuf, /// URL demandée (origine).
                      pub origin: Url }
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CopyChoice { pub variants: Option<Vec<u32>> /* None : toutes */, pub audio: bool, pub iframe: bool }
/// Origine d'une copie, lue à côté de son manifeste local.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyOrigin { pub url: Url, pub live: bool }
/// Suffixe du fichier d'origine : `<manifeste local>.media-analyzer-origin`.
pub const ORIGIN_SUFFIX: &str = ".media-analyzer-origin";
/// Lit le maître et les playlists choisies (lecture réseau annulable), forme le plan : chaque ressource une fois
/// (EXT-X-BYTERANGE : la ressource entière, playlist inchangée), URI de clé jamais incluses.
pub fn plan_hls(client: &HttpClient, master: &Url, choice: &CopyChoice, cancel: &AtomicBool) -> Result<CopyPlan, NetError>;
/// Playlist réécrite : seules les URI absolues ou d'un autre hôte deviennent relatives vers « <hôte>/… » ; même nombre de lignes.
pub fn rewrite_playlist(text: &str, base: &Url) -> Option<String>;   // None : rien à réécrire (copie octet pour octet)
/// Rejet de tout chemin qui sortirait de la destination (« .. », absolu) ou qui désignerait un fichier local (`file:`).
pub fn safe_rel(url: &Url) -> Option<PathBuf>;
/// Exécute le plan sous `dest` : parallèle (au plus `connections`), reprise (fichier présent de taille attendue sauté),
/// annulation qui garde les fichiers complets ; écrit en dernier `<dest>/<manifest>.media-analyzer-origin` ; rend les absents.
pub fn run_copy(client: &HttpClient, plan: &CopyPlan, dest: &Path, connections: usize, cancel: &AtomicBool,
                progress: &(dyn Fn(CopyProgress) + Sync)) -> Result<CopyOutcome, NetError>;
/// Écrit l'origine (UTF-8, deux lignes : URL, puis `live` ou `vod`) ; lecture bornée à 4 Kio, `None` si absent ou illisible.
pub fn write_origin(manifest: &Path, origin: &CopyOrigin) -> std::io::Result<()>;
pub fn read_origin(manifest: &Path) -> Option<CopyOrigin>;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyProgress { pub files_done: u32, pub files_total: u32, pub bytes: u64, pub bytes_estimate: u64 }
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyOutcome { pub manifest: PathBuf, pub missing: Vec<Url>, pub live: bool }
// OttManifest reçoit : pub local_copy: Option<CopyOrigin>   (rempli par `read_manifest` pour un `Location::File`)
// ma-engine, API (ajouts)
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct HlsCopyChoice { pub variants: Option<Vec<u32>>, pub audio: bool, pub iframe: bool }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct HlsVariantChoice { pub rank: u32, pub bandwidth: u64, pub resolution: Option<(u32, u32)>, pub duration_s: f64 }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct HlsCopyPlanView { pub variants: Vec<HlsVariantChoice>, pub estimate_bytes: u64, pub free_bytes: u64, pub live: bool }
// DownloadRequest reçoit : #[serde(default)] #[ts(optional = nullable)] pub hls: Option<HlsCopyChoice>   (`None` : ressource seule ; le contrat ne fait que grandir)
// Engine : download_plan(url: String, choice: HlsCopyChoice) -> Result<HlsCopyPlanView, ApiError>   (délai borné)
```
- Décidé :
  - Estimation : Σ `BANDWIDTH` × durée de chaque variante choisie (+ rendus si cochés) ; estimation > place libre (ou borne restante de l'espace) ⇒ `download_start` refusé par le moteur avant toute requête de segment (`download-no-space`, mêmes paramètres qu'en 9b).
  - Arborescence `<destination>/<hôte>/<chemin du serveur>` ; original d'une playlist réécrite gardé en `<nom>.orig` ; le manifeste local ouvert est `<destination>/<plan.manifest>` (copie du maître, ou de la playlist média si l'URL en était une).
  - **Origine, une par copie** : `run_copy` écrit en dernier `<manifeste local>.media-analyzer-origin` (`write_origin` : URL d'origine, `live`/`vod`) à côté du manifeste local, jamais à la racine d'un hôte ; deux copies de deux URL différentes du même hôte ont chacune la leur ; une seconde copie de la même URL la récrit (même manifeste local). Une copie annulée n'en a pas encore.
  - **Lecture à l'ouverture** : `ott::hls::read_manifest` (appelé par `open_manifest`), pour un `Location::File`, appelle `copy::read_origin(<chemin du manifeste>)` et range le résultat dans `OttManifest.local_copy`. `OttManifest::finding_messages` (`ott/manifest.rs`) en tire, dans le rapport (famille `Hls`, comme `ott-manifest-budget`) : `ott-local-copy` (information, paramètre `url`) et, si `live`, `ott-local-copy-live` (avertissement, paramètre `url`). C'est le seul canal de l'avertissement de direct ; `CopyOutcome.live` sert aux tests et au moteur, `DownloadInfo` ne change pas. La vue Manifeste peut afficher `<nom>.orig` (bouton de la Tâche 9d).
  - Direct (sans `EXT-X-ENDLIST`, ou `PLAYLIST-TYPE:EVENT`) : instantané des segments listés ; chiffré : segments copiés tels quels, `EXT-X-KEY`/`EXT-X-SESSION-KEY` laissées distantes.
  - Segment absent (4xx, ou échec après reprises) : noté, la copie continue ; liste rendue dans `DownloadInfo.missing`.
  - Parallélisme (Ruling 5, C9) : `NET_CONNECTIONS` (4), la limite effective des lectures OTT ; aucun réglage de connexions nouveau. Chaque requête a les délais des réglages réseau ; chaque fichier passe par `get_to` (reprises de 9b).
  - Une URL `file:` ou un chemin relatif qui sortirait de la destination ⇒ refus (Ruling 11 de M8a) : élément compté absent avec la raison.
- [ ] **Étape 1 :** écrire les tests (fixtures `HlsFixture` servies par `TestServer`) :
  - `plan_lists_master_variants_inits_segments` (`covers("NET.DL.02")`) : `HlsSpec::fmp4("hls_cmaf", 2, 5)` ⇒ maître, 2 playlists, 2 inits, 10 segments ; `variants: Some(vec![1])` ⇒ 1 + 1 + 1 + 5 ; `audio`/`iframe` faux ⇒ aucun rendu.
  - `plan_includes_audio_and_iframe_when_chosen` (`covers("NET.DL.02")`) : fixture à `audio_rendition` et maître complété à la main d'une ligne `EXT-X-I-FRAME-STREAM-INF` (playlist I-frame servie à côté) ; `audio: true` ⇒ la playlist du rendu et ses segments sont au plan ; `iframe: true` ⇒ la playlist I-frame y est ; les deux faux ⇒ ni l'un ni l'autre.
  - `relative_playlist_copied_byte_for_byte` (`covers("NET.DL.02")`) : URI relatives ⇒ `rewrite_playlist` rend `None`, fichier local identique.
  - `absolute_and_other_host_uris_rewritten` (`covers("NET.DL.02")`) : URI absolues du même hôte et d'un autre hôte ⇒ relatives vers `<hôte>/…`, même nombre de lignes, `<nom>.orig` égal à l'original.
  - `byterange_resource_downloaded_once` (`covers("NET.DL.02")`) : playlist à `EXT-X-BYTERANGE` sur une ressource ⇒ une seule requête de la ressource, entière, playlist inchangée.
  - `encrypted_segments_copied_keys_left_remote` (`covers("NET.DL.02")`) : `HlsVariantSpec.key` ⇒ segments identiques aux octets servis, aucune requête de l'URI de clé.
  - `live_snapshot_warns` (`covers("NET.DL.02")`) : `spec.live = true` ⇒ copie des segments listés, `CopyOutcome.live`, `read_origin` ⇒ `live: true` ; `open_manifest(Location::File(<maître local>))` ⇒ `finding_messages` contient `ott-local-copy` et `ott-local-copy-live` (avertissement) avec l'URL d'origine.
  - `origin_is_per_copy` (`covers("NET.DL.02")`) : deux copies de deux playlists différentes du même `TestServer` dans la même destination ⇒ deux fichiers `.media-analyzer-origin`, chacun à côté de son manifeste, chacun avec sa propre URL ; une copie VoD ⇒ pas de `ott-local-copy-live`.
  - `missing_segment_listed_copy_continues` (`covers("NET.DL.02")`) : `spec.removed = [(0, 2)]` ⇒ 4 segments copiés, `missing` = l'URL du segment 2.
  - `cancel_keeps_complete_files_resume_skips_them` (`covers("NET.DL.02")`, point d'attention 6) : annulation après 3 fichiers ⇒ fichiers complets gardés, aucun `.part`, pas encore de fichier d'origine ; relance ⇒ ces fichiers non redemandés (`TestServer::requests`).
  - `parallel_within_connection_limit` (`covers("NET.DL.02")`) : `TestServer::max_in_flight() ≤ NET_CONNECTIONS` (4).
  - `no_path_escapes_destination` (`covers("NET.DL.02")`, point d'attention 7) : URI `../../x.ts`, `file:///etc/passwd` ⇒ refusées, rien hors de la destination.
  - (ma-engine) `estimate_and_refusal` (`covers("NET.DL.02")`) : `download_plan` ⇒ `estimate_bytes` = Σ BANDWIDTH × durée ; `Workspace::set_max_bytes` sous l'estimation, `download_start` avec `hls: Some(..)` ⇒ `Failed`, `download-no-space`, aucune requête de segment (`TestServer::requests`).
  - (ma-engine) `hls_copy_opens_as_local_manifest` (`covers("NET.DL.02")`) : `download_start` avec `hls: Some(..)` ⇒ `Done`, `path` = maître local ; `open(path)` ⇒ manifeste local, message `ott-local-copy` au rapport avec l'URL d'origine.
- [ ] **Étape 2 :** `cargo nextest run -p ma-open ott_copy` et `-p ma-engine download`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter.
- [ ] **Étape 4 :** contrat régénéré (`MA_BLESS=1 cargo nextest run -p ma-engine contract`, ajouts seulement), `cargo nextest run -p ma-open -p ma-engine`, dont `catalog_is_complete`. Attendu : vert. Vérifier la place sur le disque (dossiers des tests supprimés).
- [ ] **Étape 5 :** commit `feat(ott): copie locale d'un contenu HLS (NET.DL.02, moteur)`.

### Task 9d: interface « Télécharger puis ouvrir »

**Fichiers :**
- Modifier : `app/src/components/OpenUrlDialog/{OpenUrlDialog.tsx, OpenUrlDialog.test.tsx, OpenUrlDialog.css}`, `app/src/components/OpenDialog/openFlow.tsx`, `app/src/store/prefs.ts` (`RecentFile.origin`, `downloadDest`), `app/src/components/WelcomeScreen/RecentList.tsx` (infobulle), `app/src/components/ManifestView/{ManifestView.tsx, ManifestView.test.tsx}` (« Voir l'original »), `locales/{fr,en}/ui.ftl`, `app/src/api/mock.ts` (réponses `download_start`, `download_cancel`, `download_info`, `download_plan` du mock)
- Créer : `app/src/components/DownloadPanel/{DownloadPanel.tsx, DownloadPanel.test.tsx, DownloadPanel.css}`, `app/src/components/HlsCopyDialog/{HlsCopyDialog.tsx, HlsCopyDialog.test.tsx}`, `app/tests/bridge/download.spec.ts`
- Exigences couvertes : `NET.DL.01`, `NET.DL.02` (interface). Tests Vitest (jsdom), et pont sous `xvfb-run -a`.

**Interfaces :**
- Consomme : Tâches 9b et 9c (`download_start`, `download_cancel`, `download_plan`, `Event::Download`, `DownloadInfo`, `HlsCopyPlanView`), `openFlow` (ouverture d'un chemin local), `prefs` (récents).
- Produit : composants `DownloadPanel`, `HlsCopyDialog` ; `RecentFile.origin?: string`, `prefs.downloadDest: "workspace" | "downloads"`.
- Décidé :
  - Sans maquette (Ruling 4, C9) : composants existants (`Dialog`/modal, `Group`, styles de `FragmentInitPrompt`). Si le porteur demande une maquette avant cette tâche, elle attend (elle est en fin de plan, rien d'autre n'en dépend).
  - Dans « Ouvrir une URL » : case « Télécharger puis ouvrir » / « Download, then open » **décochée à chaque ouverture du dialogue** ; sous elle, destination « Espace de travail » / « Dossier Téléchargements » (défaut espace de travail ; dernier choix retenu dans `prefs.downloadDest`).
  - URL `.m3u8` (ou réponse HLS) et case cochée : fenêtre `HlsCopyDialog` (toutes les variantes ou cochées, rendus audio, playlists I-frame, estimation contre place libre, « Télécharger » inactif et raison si l'estimation dépasse).
  - `DownloadPanel` : barre de progression (octets reçus, total s'il est connu, débit ; fichiers faits/total en HLS), « Annuler » ; fin : ouverture du fichier ou du manifeste local, puis liste des segments absents s'il y en a ; échec : message clair (clé du moteur) et retour au dialogue avec l'URL.
  - Récents : le fichier local, `origin` = URL d'origine, montrée dans l'infobulle de la ligne.
  - Vue Manifeste d'une copie : bouton « Voir l'original » qui affiche `<nom>.orig` quand il existe.
  - Clés `open-url-download`, `open-url-dest-workspace`, `open-url-dest-downloads`, `download-progress`, `download-rate`, `download-cancel`, `download-missing`, `hls-copy-*`, `recent-origin`, `manifest-show-original`, FR et EN ; thèmes sombre et clair par les classes existantes ; focus unique (le panneau prend le focus sur « Annuler », le rend à l'élément d'origine).
- Écarts (revue finale, décisions du porteur) : `app/src/api/mock.ts` n'est pas modifié (Ruling 30, le mock n'ouvre pas d'URL) ; une ressource seule qui s'avère playlist (`download-is-playlist`, `kind`) n'est pas un échec (Ruling 34) ; case gardée cochée au retour d'un vrai échec (Ruling 31), jamais après `download-is-playlist` ; « Ouvrir une URL » = la case et un seul bouton « Ouvrir » (Ruling 35) : décochée, ouverture directe, avertissement ambre discret pour une URL `.m3u8`/`.mpd` ; cochée, HLS va directement à `HlsCopyDialog`, DASH reçoit un simple message (copie en M8d) ; « Ouvrir sans télécharger », « Copie locale HLS… » et le bouton « Télécharger » sont retirés.
- [ ] **Étape 1 :** écrire les tests :
  - (Vitest, `OpenUrlDialog.test.tsx`) `download checkbox unchecked by default, workspace default, last dest remembered` (`covers("NET.DL.01", …)`) : 1re ouverture ⇒ case décochée, « Espace de travail » choisi ; choix « Téléchargements », fermeture, réouverture ⇒ case décochée, « Téléchargements » choisi.
  - (Vitest) `download flow calls download_start then opens path` (mock) : case cochée, « Ouvrir » ⇒ `download_start({ url, dest: "workspace" })`, puis à l'événement `Done` ⇒ `open(path)` une fois.
  - (Vitest, `DownloadPanel.test.tsx`) `progress shows bytes, total, rate; cancel calls download_cancel` (`covers("NET.DL.01", …)`) : événements `Running` ⇒ octets, total et débit affichés ; « Annuler » ⇒ `download_cancel(id)`, focus rendu.
  - (Vitest) `failure shows engine message and reopens dialog with url` : `Failed` avec `download-no-space` ⇒ texte de la clé, dialogue rouvert avec l'URL.
  - (Vitest) `recent keeps local file with origin tooltip` (`covers("NET.DL.01", …)`) : après `Done`, le récent est le chemin local, infobulle = URL d'origine.
  - (Vitest, `HlsCopyDialog.test.tsx`) `hls copy dialog lists variants, estimate vs free space, refuses over space` (`covers("NET.DL.02", …)`) : `download_plan` simulé à 2 variantes ⇒ 2 cases, estimation affichée ; estimation > `free_bytes` ⇒ « Télécharger » inactif et raison.
  - (Vitest) `missing segments listed at the end` (`covers("NET.DL.02", …)`) : `Done` avec `missing` de 2 URL ⇒ liste de 2 lignes.
  - (Vitest, `ManifestView.test.tsx`) `manifest view shows original` (`covers("NET.DL.02", …)`) : copie avec `<nom>.orig` ⇒ bouton présent, texte d'origine affiché ; sans `.orig` ⇒ pas de bouton.
  - (pont, `xvfb-run -a`) `download.spec.ts` : téléchargement d'un `.ts` du corpus servi par `test-http-server`, ouverture, image 0 peinte ; copie HLS de `hls_cmaf` (1 variante), ouverture du manifeste local, message `ott-local-copy`.
  - `i18n.test.tsx` vert (clés FR et EN).
- [ ] **Étape 2 :** `npm run test:unit -- OpenUrlDialog DownloadPanel HlsCopyDialog ManifestView`. Attendu : ÉCHEC.
- [ ] **Étape 3 :** implémenter.
- [ ] **Étape 4 :** `npm run test:unit`, type, lint, `i18n.test.tsx`, puis `xvfb-run -a npm run e2e:bridge -- tests/bridge/download.spec.ts` (sous `timeout`). Attendu : vert.
- [ ] **Étape 5 :** commit `feat(app): télécharger puis ouvrir une URL, copie locale HLS (NET.DL.01, NET.DL.02)`.

### Task 10: mesures, documentation, exigences

**Fichiers :**
- Créer : `docs/20-mesures-m8c.md`
- Modifier : `crates/ma-engine/examples/session_bench.rs` (`--no-declared`, feature `bench` : `DeclaredOptions.enabled = false`), `crates/ma-engine/src/engine.rs` (crochet de la feature `bench`, comme `--nav-cache-frames`), `docs/05-feuille-de-route-mvp.md` (M8c fait), `requirements/m8/mp4.yaml` (statuts `MP4.DECL.*`), `requirements/m8/telechargement.yaml` (statuts `NET.DL.01`, `NET.DL.02`)
- Ne pas modifier : version (`0.9.0`, `Cargo.toml`), notes de version, `fuzz/Cargo.lock` ; aucune étiquette, aucune publication, aucun paquet (une seule version après M8d, Tâche 20 du plan M8d, qui construit les quatre paquets).
- Exigences couvertes : aucune nouvelle (mesures et clôture).

- [ ] **Étape 1 : mesures** (méthode de `docs/17-mesures-m8-0.md` §1 : 3 exécutions entrelacées avec et sans contrôles, médiane, charge à 1 min relevée avant chaque paire, jamais de reprise pour cause de charge ; `timeout` sur chaque exécution) :
  - `session_bench --index-only --file mp4_long.mp4` avec et sans `--no-declared` : `index_ms`, `VmHWM`.
  - Idem sur un fMP4 long fait dans le dossier du banc (`mp4_long` en `-c copy -movflags frag_keyframe+empty_moov+default_base_moof`, supprimé à la fin).
  - Cible (C10, Ruling 6) : surcoût médian ≤ 5 % de `index_ms` ; rapport `index_ms` MP4 / `ts_cbr25_loop` relevé et comparé aux 11,1 % de `docs/18-mesures-m8b.md` §3 ; `PERF.MP4.OPEN.01` reste `validated` (seuil < 10 % à trancher par le porteur, au plus tard à la relecture globale de M8d). Au-delà de 5 % : le consigner et le dire au porteur, sans relâcher de contrôle.
  - Re-mesure de `PERF.OPEN.01` après la Tâche 0b : série complète de `measure.e2e.ts` sur `uhd_big` à cache froid, sous `xvfb-run -a` et la garde de charge (sans reprise pour cause de charge) ; le saut au-delà de l'index est signalé (`goto-pending` ou `goto-not-ready`) puis servi.
  - Résultats, conditions et charge dans `docs/20-mesures-m8c.md`.
- [ ] **Étape 2 :**
  - Passer à `implemented` les `MP4.DECL.*`, `NET.DL.01` et `NET.DL.02` que `cargo xtask trace` voit couverts, et seulement eux ; `NET.DL.03` reste `validated` (M8d) ; `PERF.MP4.OPEN.01` reste `validated`.
  - `cargo xtask ci`, puis `cargo xtask trace`. Attendu : vert.
  - Mettre à jour 05 ; vérifier la place sur le disque, purger les dossiers de bancs.
- [ ] **Étape 3 :** commit `docs(m8c): mesures du surcoût des contrôles déclaré/mesuré, re-mesure de PERF.OPEN.01, exigences`.
- [ ] **Étape 4 :**
  - Revue finale de la branche (superpowers:requesting-code-review).
  - Compte rendu au porteur (dont les points ouverts : maquette de 9d, `NET_CONNECTIONS`, `PERF.MP4.OPEN.01`).
  - Pas de poussée. Fusion locale de `feat/m8c` dans `main`, sans publication (décision du porteur du 2026-12-23, Ruling 7).

---

## Auto-revue

- **Couverture des exigences M8c** : `MP4.DECL.01` (T4 ; corpus T9), `DECL.02` (T5), `DECL.03` (T5), `DECL.04` (T6), `DECL.05` (T7, T8), `DECL.06` (T2 outil, T9) ; `NET.DL.01` (T9b moteur, T9d interface), `NET.DL.02` (T9c moteur, T9d interface) ; `PERF.OPEN.01` (T0b correctif, T10 re-mesure). Spec §4 « M8c » : images-clés (T4), `avcC`/`hvcC` (T5), `tkhd`/`pasp`/`colr` (T5), durées et `elst` (T6), débit et fréquence (T7), injecteur dans `xtask` (T9). §3.5 « Rapport : famille MP4 » : sous-famille `Declared` (T4, T8). §8 « corpus » et « délai borné » : T2, T9, T9b, T9c, T10. M8d : clé `(période, piste)` et `set_movie` (C8), module `ott::copy` (T9c).
- **Cohérence des types** : `FlagSource` (T1) ⇒ plages rangées par `DeclaredChecker::fragment` (T4, sans `SyncDecl` public) ; `SlidingMax`/`avg_bitrate` (T1) ⇒ recette `mp4_decl` (T2) et débits (T7) ; `StreamDecl`/`param_diff`/`DECL_FIELDS` (T3) ⇒ `mp4-decl-param-set.field` (T5) ; `DeclaredOptions` (T4) rempli par `Mp4Settings` via `Engine::registry()` (T7) et `--no-declared` (T10) ; `BoxEdit`/`BoxSel` (T2) ⇒ tests T4 à T7 et `mp4_edit` (T9, par `Mp4EditSpec`) ; `Mp4Expect` (T9) lu par `ma-testkit` et le test de `ma-open` ; `get_to`/`unique_path`/`DownloadInfo` (T9b) ⇒ `ott::copy` (T9c) ⇒ interface (T9d).
- **Points d'attention** : chacun a son test (T4 ×3, T5, T6 ×2, T7, T9b ×2, T9c ×2).
- **Proportion** : 15 tâches ; signatures, valeurs et tests, aucun corps de fonction ; les deux formules non déterminées par les signatures (seuil de durée, fenêtre glissante) sont écrites en une ligne.
