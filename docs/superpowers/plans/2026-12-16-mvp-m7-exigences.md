# M7, exigences, interface finale et publication — plan d'implémentation

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** prouver les 26 exigences MVP encore `validated`, donner à l'interface sa forme finale et rendre impossible la livraison d'une version non prouvée.

**Architecture:** l'interface reprend ce que le moteur rend déjà ; seul ajout au contrat v1, la matrice et la plage de couleur de l'image. Les preuves viennent de trois sources locales : `cargo xtask ci`, les tests de la fenêtre, et un nouveau `cargo xtask measure` lié au commit, que la garde de livraison exige.

**Tech Stack:** Rust (`ma-*`, `xtask`), React 19 / TypeScript, WebGL2, Vitest, Playwright, WebdriverIO (Tauri).

**Spec:** `docs/superpowers/specs/2026-12-16-m7-exigences-publication-design.md`

## Global Constraints

- Tests et mesures en local seulement ; `.github/workflows/ci.yml` ne reçoit ni test ni mesure.
- Contrat v1 : ajouts seulement.
- L'interface n'invente aucun état : elle montre ce que le moteur rend.
- Tout texte existe en français et en anglais ; noms normatifs marqués `translate="no"`.
- Aucun seuil abaissé, aucun critère retiré sans décision du porteur. Un critère réécrit garde l'ancien texte en commentaire daté.
- Séries de mesure : `waitCalm`, aucune reprise pour cause de charge ; accord du porteur avant toute série sur son écran.
- Métadonnées publiées sans identité réelle.
- Commentaires, documentation et commits en français, noms de tests en anglais. Ni fusion, ni push, ni tag sans accord.

## Review Focus

1. Export d'une vue alors que l'image courante a changé depuis l'ouverture du dialogue : l'image exportée est celle annoncée dans le dialogue (Tâche 4).
2. Récent supprimé du disque : la liste le dit introuvable et l'écran principal reste utilisable (Tâche 5).
3. Analyse annulée ou en échec : la LED d'onglet ne devient jamais verte (Tâche 6).
4. Changement de séquence en cours de fichier (`h264_size_change`) : les couleurs suivent chaque image (Tâche 8).
5. Copie de travail avec des changements non commités : la mesure ne vaut pas preuve (Tâche 13).

## Préalable

Première partie de M7 (`2026-12-16-mvp-m7-fluidite.md`) terminée sur la même branche. `cargo xtask ci` vert.

---

### Task 1: contrôle des traductions et rattrapage (I18N.KEYS.01)

**Files:**
- Create: `xtask/src/i18n.rs`, `locales/i18n.toml`
- Modify: `xtask/src/main.rs`, `xtask/src/ci.rs`, `crates/ma-testkit/src/catalog.rs`, `locales/{fr,en}/{ui,engine}.ftl`, `requirements/mvp/i18n.yaml`

**Interfaces:**
- Produces : commande `cargo xtask i18n check` ; `pub fn check(root: &Path) -> anyhow::Result<Vec<String>>` (un écart par ligne, vide si tout concorde) ; `locales/i18n.toml` : `dynamic_prefixes` et `dynamic_suffixes` (listes, chacune avec le fichier qui compose la clé) et `same_text` (clés au texte volontairement identique).

- [ ] **Step 1: tests en échec** (`xtask/src/i18n.rs`, catalogues fabriqués dans un dossier temporaire) : `missing_key_is_reported`, `different_params_are_reported`, `unused_key_is_reported`, `dynamic_key_is_not_reported_as_unused`, `declared_prefix_matching_no_key_is_reported`, `identical_text_outside_same_text_is_reported`. Chacun attend exactement un écart (zéro pour la clé composée), qui nomme la clé.
- [ ] **Step 2:** `cargo test -p xtask i18n` — attendu : échec.
- [ ] **Step 3:** écrire `check`. Clé utilisée : citée entière dans `app/src` ou `crates/*/src` hors tests, ou couverte par un préfixe ou un suffixe déclaré (`tb-open` ⇒ `tb-open-tip`). L'analyse Fluent de `catalog.rs` est réutilisée.
- [ ] **Step 4:** lancer sur le dépôt. Relire un à un les textes identiques dans les deux langues (144 au 2026-12-16) : nom normatif ⇒ `same_text`, oubli ⇒ traduire. Clé inutilisée ⇒ retirée des deux langues.
- [ ] **Step 5:** relire l'anglais de l'écran principal, des réglages et des dialogues dans `ui serve` ; corriger les traductions fautives ou maladroites.
- [ ] **Step 6:** étape « i18n » dans `cargo xtask ci` ; `#[covers("I18N.KEYS.01")]` sur les tests ; second critère (aucun texte en langue naturelle du moteur) : vérifier qu'un test du corpus le couvre, sinon l'ajouter dans `ma-engine/tests/report.rs` (`engine_messages_carry_only_ids_and_params`). Statut `implemented`.
- [ ] **Step 7:** `cargo xtask i18n check` et `cargo xtask ci` — attendu : verts. Commit `feat(i18n): contrôle des catalogues et rattrapage des traductions`.

### Task 2: erreur en rouge et avertissement en orange (SYN.ERR.01)

**Files:**
- Modify: `corpus/manifest.toml`, `xtask/src/corpus.rs`, `crates/ma-open/tests/syntax.rs`, `app/tests/bridge/syntax.spec.ts`, `requirements/mvp/syntaxe.yaml`

**Interfaces:**
- Produces : fichier de corpus `syn_sps_forbidden.h264`, dérivé de `es_h264` : le premier SPS porte une valeur interdite dont la règle est `Severity::Error` et n'empêche pas la lecture de l'arbre. Choix : `bit_depth_luma_minus8` = 7 (`syn-h264-sps-bit-depth`).

- [ ] **Step 1: tests en échec :**
  - `forbidden_sps_value_is_an_error` (Rust) : feuille `bit_depth_luma_minus8` de valeur 7, règle `syn-h264-sps-bit-depth`, message `Severity::Error`, famille `Syntax` ;
  - `forbidden sps value is shown in red with its rule` (pont) : `data-severity="error"`, couleur calculée égale au jeton `--err`, infobulle qui cite « H.264 §7.4.2.1.1 », message dans la famille Syntaxe du rapport.
- [ ] **Step 2:** les lancer — attendu : échec (fichier absent).
- [ ] **Step 3:** générer le fichier dans `xtask/src/corpus.rs` sur le modèle de `syn_sps_reserved`. La valeur est codée en Exp-Golomb : réécrire le SPS entier, bits suivants décalés et octets d'émulation refaits.
- [ ] **Step 4:** critère réécrit : « Une valeur interdite du corpus affiche l'élément en rouge, une valeur réservée que le décodeur ignore en orange ; l'infobulle cite la règle et le rapport contient un message de famille « Syntaxe ». » Note datée, décision du porteur. Statut `implemented`.
- [ ] **Step 5:** tests verts ; commit `test(syntaxe): valeur interdite en rouge, critère SYN.ERR.01 aligné`.

### Task 3: avertissement TTS et relecture de NAV.GOTO.01

**Files:**
- Modify: `app/src/components/StructureTree/`, `app/src/components/TransportView/TransportView.tsx`, `locales/{fr,en}/ui.ftl`, `requirements/mvp/{structure,navigation}.yaml`
- Test: `app/tests/bridge/structure.spec.ts`, `app/tests/bridge/transport.spec.ts`

- [ ] **Step 1: tests en échec** sur `tts_h264.ts` : `tts file says timing analyses are not guaranteed` dans l'arbre et dans la vue Transport (`data-testid="tts-notice"`) ; sur `ts_ref.ts`, aucun des deux.
- [ ] **Step 2:** afficher la mention quand `root` est un flux de transport avec `packet_size === 192`. Texte : « TTS : analyses de temps (PCR, tampons) non garanties » / « TTS: timing analyses (PCR, buffers) not guaranteed ».
- [ ] **Step 3:** STRUCT.OPEN.02 : niveau `ui` ajouté, `implemented`. NAV.GOTO.01 : vérifier que les tests couvrent les deux critères dans la fenêtre (le refus d'une valeur hors limites y manque s'il n'est testé que sur le pont : l'ajouter à `video.e2e.ts`), puis `implemented`.
- [ ] **Step 4:** tests verts ; commit `feat(ui): mention TTS sur les analyses de temps`.

### Task 4: exporter la vue

**Files:**
- Modify: `app/src/components/ExportDialog/ExportDialog.tsx`, `app/src/components/TitleBar/TitleBar.tsx`, `app/src/components/AppShell/AppShell.tsx`, `locales/{fr,en}/ui.ftl`
- Test: `ExportDialog.test.tsx`, `app/tests/bridge/report.spec.ts`

**Interfaces:**
- Produces : `type ExportSource = { kind: "report"; filter: ReportFilter; count: number } | { kind: "view"; view: ExportedView }` ; `ExportDialog` reçoit `source: ExportSource` à la place de `filter` et `count` ; `viewToExport(tab, ctx): ExportedView | null` dans `AppShell`.

- [ ] **Step 1: tests en échec :**
  - `viewToExport` : Syntaxe ⇒ `syntax_tree` de l'image courante ; Transport ⇒ `tr_summary` avec les PID du filtre ; Débits ⇒ `bitrates` avec la fenêtre choisie ; Vidéo ⇒ `null` ;
  - `exported frame is the one named in the dialog` (Review Focus 1) : l'image est figée à l'ouverture et nommée dans le dialogue ;
  - pont : l'export CSV de la vue Débits écrit un fichier dont la première ligne est `pid,packets,share,mean_bps,min_bps,max_bps` ;
  - le bouton est inactif sur Vidéo, avec une infobulle qui dit pourquoi.
- [ ] **Step 2:** implémenter. Le PID filtré et la fenêtre des débits, aujourd'hui locaux aux vues, remontent dans le store. Le menu du bouton propose aussi la structure et les données de l'image.
- [ ] **Step 3:** tests verts, dont ceux de l'export du rapport, inchangés ; commit `feat(ui): export du contenu des vues`.

### Task 5: récents et menus

**Files:**
- Create: `app/src/components/AboutDialog/`, `app/src/components/ShortcutsDialog/`
- Modify: `TitleBar.tsx`, `Menu.tsx`, `AppShell.tsx`, `locales/{fr,en}/ui.ftl`
- Test: `TitleBar.test.tsx`, `app/tests/bridge/shell.spec.ts`

- [ ] **Step 1: tests en échec :**
  - Récents : ouvre `RecentList` dans un panneau sous le bouton, Échap le ferme et rend le focus, Entrée ouvre le fichier ; sans récent, bouton inactif avec « Aucun fichier récent » ;
  - `missing recent file keeps the main screen` (Review Focus 2) ;
  - menu Analyse : « Lancer TR 101 290 et débits », « Contrôler la syntaxe », « Interrompre », chacun inactif quand il n'a pas d'effet, avec les mêmes règles que les boutons des vues ;
  - menu Aide : « Raccourcis clavier » et « À propos » (version de `host/info`) ; plus de menu Outils.
- [ ] **Step 2:** implémenter. La liste des raccourcis est tirée des constantes du code, pas recopiée.
- [ ] **Step 3:** balayages `sweeps` étendus aux nouveaux panneaux ; tests verts ; commit `feat(ui): fichiers récents, menus Analyse et Aide`.

### Task 6: LED des onglets, en-tête, barre d'état, lien vers le rapport

**Files:**
- Create: `app/src/components/Tabs/tabLed.ts`
- Modify: `Tabs.tsx`, `AppShell.tsx`, `StatusBar.tsx`, `VideoView.tsx`, `locales/{fr,en}/ui.ftl`
- Test: `tabLed.test.ts`, `StatusBar.test.tsx`, `VideoView.test.tsx`, `app/tests/bridge/shell.spec.ts`

**Interfaces:**
- Produces : `tabLed(tab: "syntax" | "transport", run: RunState | null, counts: { errors: number; warnings: number } | null): LedState`.

- [ ] **Step 1: tests en échec de `tabLed`**, dans cet ordre de priorité : erreurs ⇒ `err` ; avertissements ⇒ `warn` ; analyse en cours ⇒ `run` ; jamais lancée, annulée ou en échec ⇒ `off` (Review Focus 3) ; finie sans faute ⇒ `ok` pour Syntaxe, `info` pour Transport (des indicateurs peuvent être non évaluables).
- [ ] **Step 2:** compteurs lus par `report_counts` filtré sur la famille (`syntax` ; `tr101290` et `transport`), relus quand les compteurs du rapport changent, jamais à chaque image.
- [ ] **Step 3: tests en échec, puis code :**
  - en-tête : « HEVC · 1280 × 720 · 0x0100 » sur `ts_ref` ; codec et PID seuls tant que la définition n'est pas lue ;
  - barre d'état : « MPEG-2 TS · 188 o · 1 programme » sur `ts_ref`, « 3 programmes » sur `mpts_3prog`, « ES H.264 » sur `es_h264` ; nombre de programmes lu dans l'arbre du moteur ;
  - « Voir dans le rapport » sur une image non décodable : sélectionne le message rendu par `report_of_frame` et ouvre le rapport s'il est replié ; absent sans message.
- [ ] **Step 4:** un pas d'image n'envoie aucune requête de plus : le test de comptage de la première partie reste vert. Commit `feat(ui): états des onglets, format du fichier, lien vers le rapport`.

### Task 7: focus commun et réglages de journal retirés

**Files:**
- Modify: `app/src/styles/global.css` (ou le fichier global en place), les CSS qui redéfinissent `outline` pour le focus, `SettingsDialog/LogsSection.tsx`, `controls.tsx`, `locales/{fr,en}/ui.ftl`, `requirements/mvp/reglages.yaml`
- Test: `app/tests/bridge/sweeps.spec.ts`, `SettingsDialog.test.tsx`

- [ ] **Step 1:** le balayage de tabulation exige `2px solid` de `--focus` sur la recherche de la Syntaxe et la grille TR 101 290, dans les deux thèmes — attendu : échec, ou preuve que la règle est déjà tenue.
- [ ] **Step 2:** une règle `:focus-visible` globale ; les règles locales ne gardent que `outline-offset`. Le pointillé du glisser-déposer et les contours qui ne sont pas du focus restent.
- [ ] **Step 3:** retirer les quatre lignes `set-soon-*`, `SoonCheck`, `SoonText` et leurs clés ; le test devient `log settings show only what exists`. « Bientôt » reste ailleurs (grilles de blocs, statistiques : annoncées par la feuille de route).
- [ ] **Step 4:** SET.LOG.01, description : « Dossier de travail temporaire, seuil de mise en sourdine, format d'export par défaut. » Note datée.
- [ ] **Step 5:** tests et `i18n check` verts ; commit `fix(ui): focus commun, réglages de journal sans effet retirés`.

### Task 8: couleurs fidèles au flux

**Files:**
- Modify: `crates/ma-decode/src/types.rs`, `crates/ma-ffmpeg/src/` (construction de `DecodedFrame`), `crates/ma-engine/src/{image.rs,api/image.rs}`, `contract/`, `app/src/video/{gl.ts,pixels.ts}`, `corpus/manifest.toml`
- Test: `crates/ma-ffmpeg/tests/`, `crates/ma-engine/tests/image.rs`, `pixels.test.ts`, `app/tests/mock/video-gl.spec.ts`

**Interfaces:**
- Produces : `ma_decode::ColorSpec { matrix: ColorMatrix, full_range: bool }`, `enum ColorMatrix { Bt601, Bt709, Bt2020Ncl }` ; champs de `FrameDescriptor` : `matrix: ColorMatrixName` (`"bt601" | "bt709" | "bt2020_ncl"`) et `full_range: boolean` ; `ColorSpec::resolve(declared: Option<…>, full_range: Option<bool>, height: u32)` ; `rgbOfYuv(y, u, v, depth, matrix, fullRange)`.

- [ ] **Step 1: tests en échec de `resolve`** : déclaré BT.601, BT.709, BT.2020 NCL ⇒ tel quel ; non précisé ou autre ⇒ BT.601 à 576 lignes, BT.709 à 577 ; plage non précisée ⇒ limitée.
- [ ] **Step 2: tests en échec de `rgbOfYuv`** (coefficients Kr, Kb : 0,299 et 0,114 ; 0,2126 et 0,0722 ; 0,2627 et 0,0593) : blanc, noir et gris neutres dans les six combinaisons ; rouge 75 % à ±1 près sur 8 et 10 bits ; plage pleine : Y 255 ⇒ 255, Y 0 ⇒ 0.
- [ ] **Step 3:** lire `colorspace` et `color_range` sur l'image **décodée**, avant toute mise à l'échelle. En VAAPI, vérifier que la mise à l'échelle ne convertit ni matrice ni plage (même image au zoom Ajusté et à 100 %, écart ≤ 2 par canal) ; sinon, imposer les mêmes valeurs en sortie.
- [ ] **Step 4:** nuanceur : matrice et plage en uniformes, calculées par la même fonction que `pixels.ts`. Composante masquée : médiane inchangée.
- [ ] **Step 5:** corpus : `h264_576p_bt601`, `h264_720p_full_range` et `h264_720p_unspecified`. Test du moteur sur les trois et sur `h264_size_change` (Review Focus 4) ; test WebGL qui compare les pixels lus à `rgbOfYuv`.
- [ ] **Step 6:** valeurs sous le pointeur inchangées (test existant vert) ; enregistrements du mock refaits ; contrat régénéré. Commit `fix(video): matrice et plage de couleur du flux`.

### Task 9: page de comparaison et accord du porteur

**Files:**
- Create: `app/tests/mock/visual.ts`, `app/scripts/compare-mockups.mjs`
- Modify: `app/package.json`

- [ ] **Step 1:** `npm run visual:compare` construit `target/visual/index.html` : maquette et application côte à côte pour l'écran principal, fr et en, sombre et clair, à 1920 × 1080, données d'exemple du mock.
- [ ] **Step 2:** la relire soi-même et corriger les défauts évidents (débordement, alignement, libellé).
- [ ] **Step 3: arrêt.** Donner la page au porteur et attendre son accord. Corriger ce qu'il demande, puis reprendre ce pas.
- [ ] **Step 4:** commit `test(ui): page de comparaison aux maquettes`.

### Task 10: captures de référence (UI.LAYOUT.01, I18N.LANG.01)

**Files:**
- Create: `app/tests/mock/visual.spec.ts`, `app/tests/mock/visual.spec.ts-snapshots/`
- Modify: `app/playwright.config.ts`, `requirements/mvp/{interface,i18n}.yaml`

- [ ] **Step 1:** relever l'écart maximal entre dix captures successives du même état ; seuil `maxDiffPixelRatio` = le double, 0,001 au moins et 0,01 au plus. Au-delà : trouver la cause (animation, police non chargée) au lieu de monter le seuil.
- [ ] **Step 2:** quatre captures acceptées commitées ; `toHaveScreenshot`, animations coupées, polices attendues. Une référence absente fait échouer ; mise à jour par `npm run visual:accept` seulement.
- [ ] **Step 3:** prouver la détection : décaler une barre de 4 px fait échouer le test ; remettre en état.
- [ ] **Step 4:** critères réécrits : la référence est la capture acceptée par le porteur le jour de son accord. Commit `test(ui): captures de référence acceptées`.

### Task 11: tests de la fenêtre, navigation et vues

**Files:**
- Create: `app/tests/tauri/sync.e2e.ts`, `app/tests/tauri/layout.e2e.ts`
- Modify: `app/tests/tauri/{wdio.conf.ts,harness.ts}`, `requirements/mvp/*.yaml`

- [ ] **Step 1:** un test par critère, avec `covers` :

| Exigence | Fichier | Attendu |
|---|---|---|
| STRUCT.TREE.06 | `ts_ref` | 0x0100 sélectionné, image 0 affichée |
| STRUCT.TREE.05 | `mpts_3prog` | 3 PMT et leurs flux ; la vidéo du 2e programme affiche ses images (numéro incrusté) |
| NAV.ERR.01 | `tr_cc` | depuis l'image 0, « erreur suivante » ⇒ image de la 1re erreur 1.4 du manifeste |
| RPT.NAV.01 | `tr_cc` | double-clic sur cette erreur ⇒ même image dans toutes les vues |
| UI.SYNC.01 | `tr_cc` | vignette, rapport, graphe et « Aller à » : toutes les vues sur la même image |
| TS.TR.VIEW.01 | `tr_cc`, `tr_pcr` | LED, occurrences du manifeste, première occurrence, filtre par PID |
| UI.LAYOUT.01 | `ts_ref` | les huit zones sont visibles, à leur place et sans recouvrement |
| I18N.LANG.01 | `ts_ref` | `LANG=en_US.UTF-8` ⇒ anglais, `LANG=de_DE.UTF-8` ⇒ français |

- [ ] **Step 2:** les valeurs attendues sont lues dans `corpus/manifest.toml`, pas recopiées. Réutiliser l'aide de lecture des vues des tests du pont.
- [ ] **Step 3:** un défaut révélé : le corriger dans un commit à part, le test d'abord.
- [ ] **Step 4:** `npm run e2e:tauri` vert deux fois de suite ; statuts `implemented` ; commit `test(e2e): navigation et vues dans la fenêtre`.

### Task 12: tests de la fenêtre, image et espace de travail

**Files:**
- Create: `app/tests/tauri/image.e2e.ts`, `app/tests/tauri/workspace.e2e.ts`, `crates/ma-ffmpeg/tests/bars.rs`
- Modify: `corpus/manifest.toml`, `xtask/src/corpus.rs`, `requirements/mvp/{image,reglages}.yaml`

**Interfaces:**
- Produces : fichiers de corpus `bars_8bit` et `bars_10bit` (même mire de barres, HEVC sans perte, matrice BT.709 déclarée), valeurs Y/U/V des zones de référence au manifeste.

- [ ] **Step 1:** un test par critère :

| Exigence | Attendu |
|---|---|
| IMG.VIEW.01 | `unit` : zones décodées égales au manifeste ; fenêtre : écart ≤ 2 % par canal, 8 et 10 bits |
| IMG.ZOOM.01 | à 400 %, un pixel source = 4 × 4 pixels de même couleur ; paliers Ajusté, 50, 100, 200, 400 % |
| IMG.YUV.01 | U et V masqués ⇒ R = G = B ; Y masqué ⇒ luma 128 |
| IMG.PIX.01 | survol de (0,0) : x 0, y 0 et les valeurs du manifeste |
| SET.WORK.01 | ouvrir un autre fichier ou quitter supprime la base ; après `kill -9`, le démarrage suivant la supprime, celle d'une autre instance vivante reste |

- [ ] **Step 2:** le test de `kill -9` ne vise que les processus lancés par le banc, par leur PID (`instancePids`).
- [ ] **Step 3:** `npm run e2e:tauri` vert deux fois ; statuts `implemented` ; commit `test(e2e): image et espace de travail dans la fenêtre`.

### Task 13: `cargo xtask measure` et garde de livraison

**Files:**
- Create: `xtask/src/measure.rs`
- Modify: `xtask/src/{main.rs,matrix.rs,requirements.rs,ci.rs}`, `requirements/mvp/{performance,rapport}.yaml`, `BUILD.md`

**Interfaces:**
- Produces : niveau de preuve `measure` dans `levels` ; `target/measure/results.json` :
  `{ commit, dirty, date, host: { cpu, gpu, screen }, results: [{ req, name, value, unit, threshold, verdict }] }`, `verdict` ∈ `passed | failed | published | missing` ; options `--only <REQ>` (fusionne avec les résultats du même commit) et `--screen real|xvfb`.
- Produces : `fn measure_valid(result_commit: &str, head: &str, changed: &[String]) -> bool`.

- [ ] **Step 1: tests en échec de la garde** (`matrix.rs`) : en livraison, mesure absente, `failed` ou `missing` ⇒ refus qui nomme l'exigence ; `passed` ou `published` ⇒ accepté ; hors livraison, une mesure absente ne fait pas échouer ; `published` refusé si le critère a un seuil.
- [ ] **Step 2: tests en échec de `measure_valid`** : même commit ⇒ vrai ; ensuite seulement `docs/**`, `requirements/**` ou fichiers de version ⇒ vrai (un statut passe à `implemented` après sa mesure ; un critère ou un seuil changé dans `requirements/**` ⇒ faux) ; tout autre fichier ⇒ faux ; résultat `dirty` ⇒ toujours faux (Review Focus 5). Fichiers de version : liste fermée, lue dans le test de cohérence des versions. Une modification d'un de ces fichiers qui change autre chose que la version ⇒ faux.
- [ ] **Step 3:** implémenter. Les neuf exigences prennent `measure` à la place de `e2e` (note datée) et gardent `unit` ou `ui` là où il existe ; la couverture `e2e` de `report.e2e.ts` reste.
- [ ] **Step 4:** `cargo xtask ci` ne lance aucune mesure ; `cargo xtask ci --release` lit les résultats existants. `BUILD.md` : procédure de version (mesures, `ci --release`, tag).
- [ ] **Step 5:** tests verts ; commit `feat(xtask): mesures locales liées au commit, exigées à la livraison`.

### Task 14: mesures manquantes

**Files:**
- Create: `app/tests/measure/common.ts`, `packaging/ci/nfs-latency.sh`
- Modify: `app/tests/tauri/measure.e2e.ts`, `app/tests/bridge/{measure.ts,measure.spec.ts}`, `xtask/src/{measure.rs,corpus.rs}`, `corpus/manifest.toml`

- [ ] **Step 1:** `summary`, `record`, `save`, `nav` et `navSeries` passent dans `common.ts`. Vérifier par une série courte sur `ts_cbr25` dans chaque mode.
- [ ] **Step 2: mesures ajoutées :**

| Exigence | Mesure |
|---|---|
| PERF.OPEN.01 | première image < 2 s à froid : `posix_fadvise(DONTNEED)` sur `uhd_big`, qui n'a pas besoin de droits ; pages restantes comptées par `mincore`, `missing` s'il en reste plus de 1 % ; saut au-delà de l'index : attente affichée, puis image |
| PERF.XFER.01 | octets par image < 4 Mo au zoom Ajusté ; compteur de transferts pleine résolution nul en matériel |
| PERF.MEM.01 | somme des RSS < 2 Go sur le parcours |
| PERF.JOB.01 | réponse à une navigation < 100 ms pendant indexation et analyse ; annulation < 500 ms, résultats partiels lisibles |
| PERF.NET.01 | ouverture et sauts sur NFS à 5 ms, `published` ; fichier tronqué pendant la navigation : message, application utilisable |
| RPT.SCALE.01 | fichier `tr_flood_5m` (option `--big`) : affichage et fin du rapport < 1 s ; mémoire du moteur < +200 Mo |

- [ ] **Step 3:** NFS : serveur dans un conteneur Docker local, latence posée dans ce conteneur ; montage en lecture seule dans un dossier temporaire. Si le montage demande `sudo`, la commande l'imprime pour le porteur et note `missing` ; elle ne demande jamais de mot de passe. Démontage et arrêt du conteneur à la fin, même en échec.
- [ ] **Step 4:** tout lancer sous Xvfb pour vérifier la chaîne ; commit `test(mesures): ouverture à froid, NFS, tâches de fond et rapport à 5 M`.

### Task 15: campagne de livraison

- [ ] **Step 1:** `cargo xtask ci` vert, copie de travail propre.
- [ ] **Step 2: prévenir le porteur et attendre son accord**, en annonçant la durée relevée à la Tâche 14. S'il faut `sudo` pour NFS, lui donner la commande à lancer.
- [ ] **Step 3:** `cargo xtask measure --screen real`. Exigences tenues ⇒ `implemented` ; `docs/14-mesures-m7.md` complété.
- [ ] **Step 4:** seuil non tenu : mesure, cause et options au porteur. Aucun seuil changé sans lui.
- [ ] **Step 5:** commit `docs(mesures): M7, campagne de livraison`.

### Task 17: reports de la 1re partie, navigation et saut au-delà de l'index

Ajoutée le 2026-12-19, avant la Tâche 16 : un analyseur fiable et une CI sûre font partie de « finir le MVP ». Elle reprend les reports de la 1re partie et les tests instables relevés pendant les tâches précédentes : onglet Transport sur une piste vidéo secondaire, tests figés ou instables, et mineurs différés.

- **Contrat `goto-pending`** (PERF.OPEN.01, 2e critère) : un saut « Aller à » au-delà de la partie indexée n'est plus refusé ; `goto-not-indexed` disparaît pour ce cas. L'interface pose un élément `data-testid="goto-pending"` avec `data-target="<image>"` près du champ « Aller à ». Il est visible dès la saisie validée et jusqu'à ce que l'image cible soit peinte, puis il est retiré. Il doit rester au moins 5 ms, car le banc sonde toutes les 5 ms (`app/tests/tauri/measure-page.ts`, `pageJumpBeyond`). La partie non indexée de la barre de position reste non cliquable (NAV.BAR.02).
- **Bisection de la navigation** (PERF.STEP.02 et séries plus lentes qu'en `t4b`, `docs/14-mesures-m7.md` §8.2) :
  - série « précédent » seule sur `uhd_big`, avec le banc de `t4b`, 3 séries par point ;
  - aux commits b1a2821, e7528b1, `0d97489^`, `0d97489` et `d835363`, puis aux commits de `VideoView` ;
  - temps du moteur et temps de la page relevés à part, charge relevée à chaque pas ;
  - micro-mesure du moteur pour un pas arrière qui traverse une frontière de GOP (e7528b1 contre d835363), pour isoler `ColorTracker`.

  La machine partagée n'est mise en cause qu'après cette bisection.

### Task 16: clôture et publication

**Files:**
- Modify: `docs/{05-feuille-de-route-mvp,12-revue-m6a}.md`, `docs/INSTALL.md`, notes de version

- [ ] **Step 1:** chaque point ouvert de 12 et chaque report « M7 » de 05 reçoit une issue : traité (commit), reporté (raison et jalon), ou question au porteur. Regrouper les questions dans un seul message.
- [ ] **Step 2:** écarts acceptés et reports après MVP (colonne « Mesure max / seuil », « Valeurs par défaut ») inscrits en 05.
- [ ] **Step 3:** `cargo xtask ci --release` — attendu : vert, 0 exigence MVP non couverte.
- [ ] **Step 4:** relecture de branche, puis superpowers:finishing-a-development-branch. Fusion, push et tag **seulement après l'accord explicite du porteur**. Sa recette n'est pas attendue.
