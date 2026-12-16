# M6b — Application Tauri — plan d'implémentation

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal :** `media-analyzer` ouvre une fenêtre de bureau (Tauri 2) sur le vrai moteur, avec
dialogue natif, dépôt de fichier et fichier passé à la commande ; l'interface réelle est
mesurée ; les reports M6b de M6a et de la 0.6 sont soldés.

**Architecture :** nouvelle crate `ma-desktop` (lib) : adaptateur Tauri mince sur
`ma_engine::api::dispatch` (commandes, protocole `frame://`, événements), interface servie
depuis le disque (même dossier que le mode navigateur) par un `tauri::Assets` maison. Le
binaire `media-analyzer` (`ma-app`) choisit fenêtre (défaut), `--browser` (0.6) ou `serve`.
Côté interface, un 3e transport `TauriTransport` à côté du pont et du mock ; le contrat v1 ne
change pas. Bout en bout : WebdriverIO + `tauri-driver` + Xvfb, dans `cargo xtask ci`.

**Tech Stack :** Rust 2024, Tauri 2 (`tauri`, `tauri-build`, `tauri-plugin-dialog`,
`tauri-plugin-single-instance`), WebKitGTK 4.1, React 19 / TS / Vite, `@tauri-apps/api` 2,
WebdriverIO, `tauri-driver` (déjà dans `~/.cargo/bin`), `WebKitWebDriver`, Xvfb.

**Spec :** `docs/superpowers/specs/2026-12-16-m6b-application-tauri-design.md`.

Branche : `feat/m6b-tauri` depuis `main` (a254184).

## Global Constraints

- Contrat moteur (`contract/`, `engine-api.ts`, `v1-names.txt`) **inchangé** ; ne jamais
  régénérer `contract/v1-names.txt`.
- `ma-desktop` est un **adaptateur mince** : aucune logique métier, tout appel au moteur passe
  par `call_json` / `call_bytes` / `event_json` (`ma_engine::api::dispatch`).
- `frame://` répond **toujours 200** ; état dans l'en-tête `x-ma-status: ok | not-ready | error` ;
  corps d'erreur = mêmes formes JSON que le pont (`ApiError`, `{ kind, detail }`).
- Mode fenêtre : **aucun port ouvert**, aucun jeton, aucune URL distante ; CSP sans
  `unsafe-eval`, `frame-ancestors 'none'`.
- Crochets de test (dépôt et dialogue injectés) seulement sous la feature `test-hooks`, jamais
  dans le binaire livré.
- Lancement : `media-analyzer [FICHIER]` → fenêtre ; `media-analyzer --browser [--port N]
  [--no-browser] [--static DIR]` → comportement 0.6 inchangé ; `serve` inchangé ; port par défaut
  27820.
- Interface servie depuis le dossier de l'interface (`--static`, sinon `MA_APP_DIR` =
  `/usr/share/media-analyzer/app`) dans les deux modes : la compilation de Rust ne dépend jamais
  de `app/dist`.
- Version **0.7.0** (`[workspace.package]`, `app/package.json`, `fuzz/Cargo.lock` par
  `cargo update --offline --workspace` dans `fuzz/`) ; **aucun tag ni push** sans l'accord du
  porteur.
- Couverture ≥ 90 % par crate `ma-*` (`ma-desktop` comprise) : la colle Tauri se teste avec
  `tauri::test` (runtime simulé), pas en l'excluant.
- Aucune couleur en dur dans `app/src` ; catalogues FR/EN à parité, espaces insécables en
  français ; tout test qui écrit sur `console.error` échoue.
- Pas de `unsafe` ; pas de sudo ; tests sur `corpus/generated` et `corpus/public` seulement,
  jamais le corpus privé.
- Identité publiée factice (`Media Analyzer <media-analyzer@example.invalid>`) ; le PDF
  `CMA-1820-User-Guide.pdf` n'est jamais commité ni empaqueté.
- Mesures : garde de charge de la machine partagée des plans précédents uniquement ; ne pas
  demander de fermer des applications ; ne pas relancer à cause de la charge.
- Commits terminés par `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. Chemin avec espaces, accents ou apostrophe passé à la commande ou déposé : le fichier
   s'ouvre. → Tâche 2 (`window_opens_path_with_spaces_and_accents`), Tâche 5 (e2e).
2. Dossier déposé, ou plusieurs fichiers : dossier refusé avec un message, sinon le premier
   fichier ouvert et les autres signalés. → Tâche 4 (`drop_of_directory_is_refused`,
   `drop_of_several_files_opens_the_first`).
3. 2e `media-analyzer fichier.ts` pendant qu'une fenêtre est ouverte : le fichier passe à la
   fenêtre existante, aucun 2e moteur. → Tâche 2 (`second_instance_forwards_the_path`).
4. Octets pas prêts ou en erreur sur `frame://` : jamais un `Load failed` ; `null` ou erreur
   typée côté interface. → Tâche 1 (`frame_protocol_is_always_200`), Tâche 3.
5. Fermer la fenêtre pendant une indexation : arrêt propre, job annulé, dossier de travail
   retiré. → Tâche 2 (`closing_during_indexing_cleans_up`).
6. Pas d'affichage (`DISPLAY` et `WAYLAND_DISPLAY` vides) : code de sortie non nul et message qui
   propose `--browser`. → Tâche 2 (`no_display_suggests_browser_mode`).

---

### Task 1: Crate `ma-desktop` (adaptateur Tauri)

**Files:**
- Create: `crates/ma-desktop/{Cargo.toml,build.rs,tauri.conf.json,capabilities/default.json}`,
  `crates/ma-desktop/icons/` (PNG 32, 128, 256 tirés de `packaging/media-analyzer.svg` par
  `cargo tauri icon`), `crates/ma-desktop/src/{lib.rs,commands.rs,frame.rs,assets.rs,events.rs}`.
- Modify: `Cargo.toml` (membre), `deny.toml` (licences nouvelles justifiées une à une), `BUILD.md`
  (paquets `libwebkit2gtk-4.1-dev`, `libsoup-3.0-dev`, `libjavascriptcoregtk-4.1-dev` ;
  Fedora `webkit2gtk4.1-devel`), `.github/workflows/ci.yml` job `guards` si ses dépendances
  système y sont installées.

**Interfaces:**
- Produces (Rust) :
  - `pub struct DesktopConfig { pub static_dir: PathBuf, pub initial_path: Option<PathBuf>, pub version: String }`
  - `pub fn build(engine: Arc<Engine>, events: EventReceiver, cfg: DesktopConfig) -> tauri::Builder<tauri::Wry>`
    (prêt pour `.run(context)`), et `pub fn context() -> tauri::Context<tauri::Wry>`
    (`generate_context!` puis `set_assets(DiskAssets)`).
  - `pub fn run(engine, events, cfg) -> Result<(), DesktopError>` (bloque jusqu'à la fermeture).
  - `frame::respond(engine: &Engine, uri: &str) -> http::Response<Vec<u8>>`.
  - `assets::DiskAssets::new(dir: PathBuf)` (implémente `tauri::Assets`, refuse `..` et les liens
    qui sortent du dossier).
- Produces (commandes Tauri, noms exacts, appelées par la Tâche 3) :
  `engine_call(method: String, request: Value) -> Result<Value, CallError>` (async,
  `spawn_blocking`) ; `host_stat(path)`, `host_complete(prefix)`, `host_list(dir)`, `host_home()`,
  `host_info() -> {version, mode: "window", token: false}`, `host_quit()` (ferme la fenêtre),
  `open_dialog() -> Option<String>`, `take_initial_path() -> Option<String>`.
  `CallError` = `{ error: ApiError } | { bridge_error: { kind, detail } }`, mêmes formes que le
  pont.
- Produces (événements Tauri émis vers la fenêtre) : `ma-engine` (charge : `event_json`),
  `ma-open-path` (`{ path }`, 2e instance — Tâche 2), `ma-drop` (`{ paths: string[] }`, depuis
  `WindowEvent::DragDrop`, état « dropped » seulement).
- Feature `test-hooks` : commande `test_drop(paths: Vec<String>)` qui émet `ma-drop`, et
  `open_dialog` qui rend `MA_TEST_DIALOG` s'il est posé.

- [ ] **Step 1 :** tests `frame.rs` (moteur de `ma-testkit` sur `corpus/generated`) :
  `frame_protocol_is_always_200` (méthode inconnue, requête illisible, octets pas prêts,
  `frame_pixels` réussi → toujours 200, `x-ma-status` = `error`, `error`, `not-ready`, `ok`) ;
  `frame_uri_matches_bridge_bytes` (`frame://localhost/frame_pixels?q=…` rend les mêmes octets que
  `call_bytes`). Tests `assets.rs` : `disk_assets_refuse_escape` (`../`, lien vers l'extérieur →
  absent), `disk_assets_serve_index`.
- [ ] **Step 2 :** tests de la colle avec `tauri::test::mock_builder()` et
  `mock_context(noop_assets())` : `engine_call_returns_contract_json`,
  `engine_call_error_has_bridge_shape`, `events_are_relayed_as_ma_engine`,
  `host_info_is_window_mode`, `test_drop_emits_ma_drop` (feature `test-hooks`).
- [ ] **Step 3 :** faire échouer, implémenter, faire passer :
  `cargo nextest run -p ma-desktop --features test-hooks,ma-ffmpeg/<ffmpegN>`.
- [ ] **Step 4 :** `cargo deny check` vert (nouvelles licences ajoutées à `deny.toml` avec une
  ligne de justification chacune ; aucune licence copyleft incompatible GPL-3) ; clippy du
  workspace vert ; couverture de `ma-desktop` ≥ 90 % (`cargo llvm-cov nextest -p ma-desktop`).
- [ ] **Step 5 :** commit `feat(desktop): adaptateur Tauri du répartiteur, protocole frame://`.

### Task 2: Lancement en fenêtre (`ma-app`)

**Files:**
- Modify: `crates/ma-app/{Cargo.toml,src/lib.rs,src/main.rs}`, `crates/ma-app/tests/launcher.rs`,
  `packaging/media-analyzer.desktop` (`Exec=media-analyzer %f`, `MimeType=video/mp2t;video/MP2T;`,
  `Comment` sans « dans le navigateur »).

**Interfaces:**
- Consumes : `ma_desktop::{run, DesktopConfig}` (Tâche 1).
- Produces : CLI `media-analyzer [FICHIER]` (fenêtre, défaut) ; `--browser` porte les options de la
  0.6 (`--port`, `--no-browser`, `--static`) ; `serve` et `url` inchangés. `Cli::window_path()`.
- `main.rs` : la fenêtre tourne sur le fil principal **hors** runtime tokio (exigence GTK) ; le
  runtime tokio n'est créé que pour `--browser`, `serve`, `url`.
- 2e instance : `tauri-plugin-single-instance` ; l'instance en cours reçoit les arguments, émet
  `ma-open-path` si un fichier est donné, et passe la fenêtre au premier plan.

- [ ] **Step 1 :** tests de la CLI : `bare_command_selects_window`, `file_argument_selects_window`,
  `browser_flag_keeps_0_6_options` (`--browser --port 1 --no-browser --static d`),
  `port_without_browser_is_rejected` (message qui cite `--browser`).
- [ ] **Step 2 :** tests du lanceur (binaire construit avec `test-hooks`, sous `xvfb-run -a`
  s'il n'y a pas d'affichage ; test sauté **avec message** si Xvfb manque, échec si
  `MA_REQUIRE_XVFB=1`, posé par `cargo xtask ci`) :
  `no_display_suggests_browser_mode` (env sans `DISPLAY` ni `WAYLAND_DISPLAY` → code ≠ 0, stderr
  contient `--browser`) ; `window_opens_path_with_spaces_and_accents` (fichier copié sous
  `tmp/« dossier é »/l'essai 1.ts`, la fenêtre l'ouvre : vérifié par un événement du moteur
  journalisé sous `test-hooks`) ; `second_instance_forwards_the_path` (2e lancement → code 0,
  un seul processus moteur, la 1re instance reçoit le chemin) ;
  `closing_during_indexing_cleans_up` (fermeture pendant l'indexation de `uhd_big` → dossier de
  travail de l'instance retiré, code 0).
- [ ] **Step 3 :** implémenter ; erreur d'ouverture de la fenêtre dite par `Report` (terminal ou
  `notify-send`, comme en 0.6) avec la phrase « relancer avec media-analyzer --browser ».
- [ ] **Step 4 :** `cargo nextest run -p ma-app --features …` vert, couverture ≥ 90 %.
- [ ] **Step 5 :** commit `feat(app): media-analyzer ouvre une fenêtre, --browser garde le mode 0.6`.

### Task 3: Transport Tauri de l'interface

**Files:**
- Create: `app/src/api/tauri.ts`, `app/src/api/tauri.test.ts`.
- Modify: `app/src/api/select.ts` (+ test), `app/src/api/types.ts` (`HostInfo.mode` gagne
  `"window"`), `app/package.json` (`@tauri-apps/api` ^2, `@tauri-apps/plugin-dialog` ^2),
  `app/vite.config.ts` si besoin (base inchangée `/media-analyzer/`).

**Interfaces:**
- Consumes : commandes et événements de la Tâche 1 (noms exacts).
- Produces : `class TauriTransport implements Transport` ; `tauriHost(): Host` avec
  `kind: "tauri"`, `canDropFiles: true` ; `isTauri(win: Window): boolean`
  (`"__TAURI_INTERNALS__" in win`). `select.ts` : mock > Tauri > pont.
- `bytes()` : `fetch("frame://localhost/<méthode>?q=<encodeURIComponent(JSON)>")` ;
  `x-ma-status: not-ready` → `null` ; `error` → `EngineFailure` ou `TransportFailure` selon le
  corps (mêmes règles que `BridgeTransport`).
- `onConnection` : `true` une fois à l'abonnement, jamais `false` (pas de connexion à perdre) ;
  `reconnect()` rend `true`.

- [ ] **Step 1 :** tests Vitest avec `@tauri-apps/api/mocks` (`mockIPC`) et un `fetch` simulé :
  `call_maps_engine_error_to_EngineFailure`, `call_maps_bridge_error_to_TransportFailure`,
  `bytes_not_ready_is_null`, `bytes_error_is_typed_never_load_failed`,
  `events_reach_listeners`, `select_prefers_tauri_inside_the_window`,
  `host_info_mode_window_hides_takeover_and_token_ui`.
- [ ] **Step 2 :** implémenter ; `npm run typecheck && npm run lint && npm run test:unit` verts ;
  `npm run licenses` vert.
- [ ] **Step 3 :** commit `feat(ui): transport Tauri (commandes, frame://, événements)`.

### Task 4: Ouverture native, dépôt et fichier de la commande (interface)

**Files:**
- Modify: composant et action « Ouvrir un fichier » (là où la fenêtre `FileBrowser` est ouverte
  aujourd'hui), écran d'accueil (`Welcome`), coque (`AppShell`) pour le dépôt sur l'écran
  principal, `app/src/i18n/locales/{fr,en}/*.ftl`, tests Vitest correspondants.

**Interfaces:**
- Consumes : `Host.kind`, `Host.canDropFiles` (Tâche 3) ; commandes `open_dialog`,
  `take_initial_path` ; événements `ma-drop`, `ma-open-path` (Tâche 1).
- Produces : `host.kind === "tauri"` → « Ouvrir un fichier » appelle `open_dialog` (annulé :
  rien) ; sinon la fenêtre intégrée de M6a. Au démarrage, `take_initial_path` ouvre le fichier
  passé à la commande. `ma-open-path` ouvre (fichier courant remplacé comme par l'ouverture
  ordinaire). Dépôt : surlignage de la zone pendant le survol (`--accent`), puis ouverture.

- [ ] **Step 1 :** tests : `drop_of_several_files_opens_the_first` (message « 2 autres fichiers
  ignorés »), `drop_of_directory_is_refused` (message, rien n'est ouvert ; dossier détecté par
  `host.stat`), `drop_on_main_screen_replaces_current_file`, `open_uses_native_dialog_in_tauri`,
  `open_uses_file_browser_in_browser_mode`, `initial_path_is_opened_once`.
- [ ] **Step 2 :** implémenter ; textes FR/EN à parité ; `npm run test:unit` vert.
- [ ] **Step 3 :** commit `feat(ui): dialogue natif, dépôt de fichier et fichier de la commande`.

### Task 5: Tests bout en bout de la fenêtre (WebdriverIO)

**Files:**
- Create: `app/tests/tauri/{wdio.conf.ts,tsconfig.json,open.e2e.ts,video.e2e.ts,drop.e2e.ts,report.e2e.ts,quit.e2e.ts,csp.e2e.ts}`.
- Modify: `app/package.json` (`e2e:tauri`, devDeps WebdriverIO 9), `xtask/src/ui.rs` et
  `xtask/src/ci.rs` (étape « bout en bout Tauri » après Playwright bridge : construit
  `media-analyzer` en debug avec `ma-desktop/test-hooks`, lance sous `xvfb-run -a` avec
  `tauri-driver`, résultats JSON en `target/ui/tauri-e2e.json` passés à la traçabilité au niveau
  `e2e`), `requirements/mvp/*.yaml` (annotations `covers` des parcours).

**Interfaces:**
- Consumes : binaire de la Tâche 2, crochets `test_drop` et `MA_TEST_DIALOG` (Tâche 1).
- Chaque spec lance l'application par `tauri:options.application` avec le fichier en argument
  (corpus généré : `ts_cbr25`, `tr_flood`) et un `MA_WORK_DIR` propre.

- [ ] **Step 1 :** specs : `open.e2e` (fichier de la commande, première image, chemin avec espaces
  et accents) ; `video.e2e` (lecture des pixels du canvas : numéro d'image correct après un saut
  et 20 pas, comme le spike) ; `drop.e2e` (`test_drop` d'un fichier → ouvert ; d'un dossier →
  message) ; `report.e2e` (rapport de `tr_flood` affiché, filtrage) ; `quit.e2e` (« Quitter
  l'application » → processus terminé, code 0) ; `csp.e2e` (`eval` refusé dans la page).
- [ ] **Step 2 :** stabilité : 10 exécutions consécutives vertes de `npm run e2e:tauri` (sortie
  jointe au rapport de tâche).
- [ ] **Step 3 :** `cargo xtask ci` vert jusqu'à la traçabilité comprise.
- [ ] **Step 4 :** commit `test(e2e): parcours critiques de la fenêtre Tauri (WebdriverIO)`.

### Task 6: Paquets 0.7.0 et CI

**Files:**
- Modify: `Cargo.toml` (`version = "0.7.0"`), `app/package.json`, `fuzz/Cargo.lock`,
  `crates/ma-app/Cargo.toml` (`[package.metadata.deb]`, `[package.metadata.generate-rpm]` :
  dossiers déclarés, dépendances auto), `xtask/src/package.rs` (`--remap-path-prefix` de
  `$HOME` et de la racine du dépôt ; test d'identité récursif sur `packaging/`),
  `.github/workflows/ci.yml` (paquets `-dev` WebKitGTK dans `deb` et `rpm` ; `verify-*` :
  `ldd /usr/bin/media-analyzer` sans « not found », `media-analyzer --version`, fumée `serve`
  inchangée avec `kill -TERM` gardé par `kill -0` et message ; `verify-rpm` 20 min),
  `docs/INSTALL.md` (fenêtre par défaut, `--browser`, « Ouvrir avec », contournement
  `WEBKIT_DISABLE_DMABUF_RENDERER=1`), `README.md`, `docs/versions/0.7.0.md`.

- [ ] **Step 1 :** tests xtask : `package_build_remaps_home_and_repo_paths`,
  `packaging_identity_check_is_recursive`, `rpm_declares_its_directories`.
- [ ] **Step 2 :** `cargo xtask package` local (deb) : `strings` du binaire sans `/home/` ;
  installation dans un conteneur `ubuntu:24.04` (docker, sans sudo) : `ldd` résolu,
  `--version`, fumée `serve` (`HOME=/root`), et `xvfb-run -a media-analyzer --version`.
- [ ] **Step 3 :** même chose pour le rpm dans `fedora:44` (clang21, `LIBCLANG_PATH`, BUILD.md).
- [ ] **Step 4 :** commit `build: paquets 0.7.0 avec la fenêtre Tauri, CI adaptée`.

### Task 7: Vignettes au repos et découpage de la barre des vignettes

**Files:**
- Modify/Create: `app/src/components/ThumbnailBar/` (`ThumbnailBar.tsx` découpé en
  `ThumbnailBar.tsx`, `useThumbnailRequests.ts`, `useThumbFocus.ts`, aucun fichier > 400 lignes),
  tests.

**Interfaces:**
- Produces : `useThumbnailRequests(...)` n'émet `request_thumbnails` qu'après **150 ms** sans pas,
  saut ni cran de molette (même constante que NAV.THUMB.04, partagée) ; une navigation pendant
  l'attente la relance.

- [ ] **Step 1 :** tests (horloge simulée) : `thumbnails_wait_for_navigation_idle`,
  `stepping_postpones_thumbnail_request`, `focus_flag_resets_when_nothing_is_focusable`
  (report : indicateur `focusInList` remis à faux sans vignette focalisable).
- [ ] **Step 2 :** implémenter, Vitest et Playwright bridge verts.
- [ ] **Step 3 :** commit `perf(ui): vignettes demandées au repos de la navigation`.

### Task 8: Repère de l'image courante sur le graphe des débits (TS.BR.02)

**Files:** `app/src/components/BitrateView/` (+ tests), `app/tests/bridge/bitrate.spec.ts`,
`requirements/mvp/transport.yaml` (annotation `covers`).

- [ ] **Step 1 :** tests : `current_frame_marker_at_arrival_time` (ligne verticale à l'arrivée de
  l'image courante, couleur `--accent`), `marker_follows_navigation` (e2e bridge : pas suivant →
  repère déplacé), `marker_hidden_when_frame_outside_range`.
- [ ] **Step 2 :** implémenter (plugin uPlot de dessin, pas de série), tests verts.
- [ ] **Step 3 :** commit `feat(ui): repère de l'image courante sur le graphe des débits`.

### Task 9: Reports du pont et du transport navigateur

**Files:** `crates/ma-bridge/src/{ws.rs,security.rs,bytes.rs,protocol.rs,server.rs}`,
`xtask/src/ui.rs`, `app/src/api/bridge.ts` (+ tests).

- [ ] **Step 1 :** tests : `ws_ping_is_answered_and_idle_client_closed` (Ping du pont toutes les
  20 s, client muet 60 s → Close 1001) ; `token_query_parameter_is_refused` (`/ws?token=` → 401 ;
  le sous-protocole reste) ; `double_slash_path_serves_nothing_outside_dist` ;
  `host_info_is_reread_after_reconnect` (Vitest : pont relancé en autre version → bannière de
  mise à jour).
- [ ] **Step 2 :** implémenter ; commentaires de doc avec le préfixe `/media-analyzer/`
  (`security.rs`, `ws.rs:1`, `bytes.rs:1`, `protocol.rs:49`, aide `--dev` de `xtask/src/ui.rs`).
- [ ] **Step 3 :** tests Rust, Vitest, Playwright bridge verts ; commit
  `fix(bridge): maintien du WebSocket, jeton hors URL, host/info relu`.

### Task 10: Reports de l'interface

**Files:** `app/src/store/app.ts`, `app/src/components/Menu*` (focus sans `relatedTarget`),
`app/src/components/Dialog/modal.ts`, `useFrameItem`, `app/src/api/boot.test.ts`,
`app/src/components/FileBrowser/` (découpé, aucun fichier > 400 lignes), vue Transport
(bannière d'analyse), `app/tests/bridge/*.spec.ts` (`analysisProposed` partout où un « à la
demande » clique).

- [ ] **Step 1 :** tests : `early_events_replay_before_first_session_event`,
  `menu_closes_when_focus_leaves_without_related_target`,
  `restore_focus_observer_disconnects_on_unmount`, `frame_item_does_not_reread_window`,
  `console_error_spies_assert_their_calls`, `analysis_banner_does_not_shift_launch_button`
  (Playwright bridge : position du bouton « Lancer » identique avant et après la bannière — place
  réservée).
- [ ] **Step 2 :** implémenter ; Vitest, Playwright mock et bridge verts.
- [ ] **Step 3 :** commit `fix(ui): reports de M6a et de la 0.6`.

### Task 11: Reports du binaire, du moteur et de l'outillage

**Files:** `crates/ma-app/src/lib.rs` (erreurs clap en français : `Cli` avec messages et aide
traduits, ou `clap::error::ErrorFormatter` maison), attente du nettoyage d'un dossier de travail
personnalisé, `crates/ma-store/src/runs.rs` (`held_writer_*` déterministe par un point de
synchronisation du writer, feature de test), `deny.toml` / `Cargo.toml` (doublons de versions
réduits par mise à jour, ou justifiés un à un), `crates/ma-engine` (mesure du clone de
`TsStructure` toutes les 50 ms : banc ; corrigé par partage `Arc` s'il dépasse 1 ms p95).

- [ ] **Step 1 :** tests : `usage_errors_are_french`, `custom_work_dir_is_cleaned_before_exit`,
  `held_writer_race_is_exercised` (échoue si la course n'a pas eu lieu).
- [ ] **Step 2 :** implémenter ; mesure du clone consignée pour la Tâche 13.
- [ ] **Step 3 :** commit `fix: reports du binaire, du moteur et de l'outillage`.

### Task 12: Balayages étendus (fenêtre Tauri, largeurs)

**Files:** `app/tests/bridge/sweeps.spec.ts`, `app/tests/bridge/sweep.ts`,
`app/tests/tauri/sweeps.e2e.ts`.

- [ ] **Step 1 :** balayages d'infobulles, de tabulation et de pseudo-langue à 1280, 1600 et
  1920 px (Playwright bridge) et dans la fenêtre Tauri à 1600 px (WebdriverIO : accueil, écran
  principal, réglages, zone de dépôt) ; le dialogue natif est exclu (hors de l'interface).
- [ ] **Step 2 :** corriger ce qu'ils trouvent (débordements, textes coupés) ; tests verts.
- [ ] **Step 3 :** commit `test(ui): balayages à 1280/1600/1920 px et dans la fenêtre Tauri`.

### Task 13: Mesures de l'interface réelle et documents

**Files:** `app/tests/tauri/measure.e2e.ts` (lancé seulement avec `MA_MEASURE=1`, hors CI),
`docs/13-mesures-m6b.md`, `requirements/mvp/*.yaml` (statuts), `docs/05-feuille-de-route-mvp.md`
(état M6b, reports soldés barrés avec renvoi, restes justifiés), `docs/versions/0.7.0.md`.

- [ ] **Step 1 :** banc de mesure dans la fenêtre (marques `performance` posées par le banc, pas
  par l'interface livrée) sur `uhd_big` et `ts_cbr25` (corpus généré) : 200 pas suivants,
  200 précédents, 50 sauts aléatoires (graine fixe) — p50/p95/max ; pas qui suit un lot de
  vignettes lointaines (10 lots) ; rapport de `tr_flood` affiché (< 1 s, 20 ouvertures) ; cadence
  du TR 101 290 partiel ; `index_complete` à l'annulation ; agrégat de l'arbre sur `mpts_long` ;
  page du rapport ; mémoire résidente totale (processus `media-analyzer` + `WebKitWebProcess` +
  `WebKitNetworkProcess`) au pic, et au repos (10 min). Mêmes mesures en mode navigateur
  (Playwright) pour les pas et le rapport.
- [ ] **Step 2 :** `docs/13-mesures-m6b.md` (machine, garde de charge, tableaux, écarts) ;
  exigences au critère tenu → `verified` avec note datée ; sinon `validated` + report dans
  `docs/05`.
- [ ] **Step 3 :** `docs/05` à jour ; `cargo xtask ci` complet vert ; commit
  `docs(m6b): mesures de l'interface réelle, état de la feuille de route`.
