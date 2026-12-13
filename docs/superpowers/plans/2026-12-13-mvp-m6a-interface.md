# MVP — M6a Interface sur le vrai moteur (hors Tauri) : plan d'implémentation

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Toute l'interface du MVP, d'après les maquettes, dans une application web `app/` qui ne parle qu'au contrat gelé, servie et alimentée par un pont local vers le vrai moteur, testée par Vitest et Playwright et reliée à la matrice de traçabilité, prête pour la revue du porteur (point de passage n° 3).

**Architecture:**
- Côté Rust, un **répartiteur** dans `ma-engine` (feature `dispatch`) : nom de méthode + requête JSON → appel d'`Engine` → réponse JSON, tiré de la même liste de requêtes que la table `EngineMethods` (une macro, pas de liste écrite deux fois) ; il servira tel quel à l'adaptateur Tauri de M6b. Une crate de développement `ma-bridge` (axum) tient un `Engine`, sert `app/dist`, expose le répartiteur par WebSocket (appels, événements) et les octets par HTTP (`/bytes/frame_pixels/…`, forme des futures URL `frame://`), sur `127.0.0.1` seulement, avec jeton, contrôle d'origine et d'hôte, un seul client.
- Côté TypeScript, une couche `api` unique (`Transport` + `EngineClient`) qui traite pour toutes les implémentations les réponses différées, `resync`, les sessions fermées et l'annulation ; implémentations pont et mock d'enregistrements. Un store Zustand tient l'image courante globale, la session et la sélection ; les composants des maquettes ne lisent que le store et l'`EngineClient`.
- Le contrat reçoit des **ajouts** seulement (réglages des journaux, offset inconnu d'un jeu) ; les enregistrements sont régénérés.

**Tech Stack:** Rust stable (édition 2024), `axum` 0.8 (MIT, feature `ws`), `tokio` (MIT), `tower-http` (MIT, `fs`), `serde_json`, `tokio-tungstenite` et `reqwest` sans TLS (dev, MIT/Apache-2.0). Node 24, React 19, TypeScript strict (version du banc, `~7.0`), Vite 8, Zustand 5, `react-resizable-panels`, `@tanstack/react-virtual`, `uplot`, `@fluent/bundle` + `@fluent/react`, `@fontsource/ibm-plex-sans` et `@fontsource/ibm-plex-mono` (OFL-1.1), Vitest + Testing Library + jsdom, Playwright (Chromium), ESLint 9 + `typescript-eslint`, `license-checker-rseidelsohn` (BSD-3-Clause). Versions fixées par `app/package-lock.json`.

**Spec:** `docs/superpowers/specs/2026-12-13-m6a-interface-design.md` (décisions du porteur §2 ; choix du rédacteur marqués, à corriger par le porteur). Entrées : `docs/design/HANDOFF.md`, `docs/design/tokens.css`, `docs/design/maquettes/*.dc.html`, `contract/engine-api.ts` et `contract/README.md`, `docs/02-stack-technique.md` §4 et §5, `requirements/mvp/*.yaml` (70 exigences de niveau `ui`), `docs/05-feuille-de-route-mvp.md` (lignes « M6 »), `tools/transport-bench/src/gl.ts`.

## Décisions du rédacteur du plan (à valider par le porteur)

| # | Décision | Raison |
|---|---|---|
| P1 | Répartiteur dans `ma-engine` derrière la feature `dispatch` (`serde_json` facultatif) ; serveur dans une crate `crates/ma-bridge` (binaire de développement, jamais livré). | Le répartiteur suit la liste `JSON_METHODS` de `api::ts` à la compilation (macro commune) ; M6b le réutilise sans dépendre du serveur. `ma-bridge` reste sous le seuil de 90 % comme toute crate `ma-*`. |
| P2 | Protocole WebSocket : client → `{ id, method, request }` ; serveur → `{ id, ok }`, `{ id, error: ApiError }`, `{ id, bridge_error: { kind, detail } }` (`kind` : `unknown_method`, `bad_request`, `bytes_method`) ; événements `{ event: Event }`. Octets : `GET /bytes/frame_pixels/{session}/{ticket}` et `GET /bytes/syntax_bytes/{session}/{video}/{decode_idx}` (200 octets bruts, plans mis bout à bout dans l'ordre de `FrameDescriptor.planes` ; 204 ticket plus gardé ; 409 + `ApiError` JSON). En M6b : `frame://localhost/frame_pixels/{session}/{ticket}`. | Les réponses arrivent dans le désordre (appels sur `spawn_blocking`) : l'`id` les relie. Les octets ne passent jamais en JSON (02 §4.2). |
| P3 | Sécurité : écoute `127.0.0.1` seulement ; jeton de 32 octets aléatoires (hex) tiré au lancement, donné dans l'URL imprimée (`?token=`), retiré de la barre d'adresse par l'application (`history.replaceState`) et gardé en `sessionStorage` ; WebSocket : jeton en paramètre `token` ; HTTP : en-tête `x-ma-token` ; `Origin` et `Host` doivent valoir `http://127.0.0.1:<port>` (ou l'origine Vite donnée par `--dev-origin`) ; second client refusé (409) tant que le premier est ouvert. Les fichiers statiques de `app/dist` sont servis sans jeton. | Contre une autre page du navigateur (origine) et le rebinding DNS (hôte). |
| P4 | Services d'hôte hors contrat, derrière une interface `Host` séparée de `Transport` : `stat(path)` (fichier récent disparu) et `complete(prefix)` (autocomplétion du dossier), servis par `/host/stat` et `/host/complete` en M6a, par la coque en M6b. Ouverture et export par **saisie d'un chemin** (spec §3.3). | Le contrat reste le seul accès au moteur ; ce qui relève du système de fichiers de l'hôte n'y entre pas. |
| P5 | Préférences propres à l'interface (`UiPrefs`) en `localStorage` : fichiers récents, densité, thème « système », disposition et masquage des panneaux. Thème clair/sombre et langue restent dans `Settings.ui` (moteur). | Spec §3.5. |
| P6 | Mock d'enregistrements : correspondance **exacte** méthode + requête (JSON canonique : clés triées, champs `null`/absents retirés) ; une requête absente rend `TransportFailure { kind: "mock_miss" }`, affichée telle quelle ; `bytes` rend toujours `mock_miss` (aucun pixel enregistré). Le mock n'est construit que dans le mode Vite `mock` (`VITE_MOCK=1`, `?mock=<nom>`), jamais dans la construction servie par le pont. Les tests Playwright sur le mock ne visent que des écrans dont les requêtes figurent dans l'enregistrement ; le reste se teste sur le pont. | Spec §3.2 et anti-objectif « données inventées ». |
| P7 | Playwright sur le pont : un processus `ma-bridge` **par fichier de test** (fixture de worker), `workers: 1`, dossier de configuration et dossier de travail temporaires ; corpus pris dans `$MA_CORPUS_DIR` (défaut `~/media-analyzer-corpus/generated`) ; corpus absent ⇒ échec avec `corpus absent : lancer cargo xtask corpus gen`. | Un seul client par pont ; aucun réglage ne fuit d'un fichier de test à l'autre. |
| P8 | Traçabilité : `scan_ts` lit `app/src/**/*.test.ts(x)` et `app/tests/**/*.spec.ts` (au lieu de `ui/…`) ; `scan_rust` lit aussi `xtask/` (test de niveau `unit` d'UI.THEME.01 : aucun hex dans `app/src`). Les résultats Vitest et Playwright (JSON) sont passés à `cargo xtask trace` en `ui=…`. | `cargo xtask trace` sait déjà lire `covers("…")` TS et ces JSON ; seul le dossier change. |
| P9 | Une exigence passe `implemented` en fin de M6a si tous ses niveaux sont couverts **et** si chaque critère est vérifié sans mesure de durée. Restent `validated` : celles qui ont un niveau `e2e` (M7), UI.WELCOME.01 (dépôt d'un fichier : M6b), RPT.SCALE.01 (durées < 1 s : M6b), TS.TR.PARTIAL.01 (cadence d'une seconde : M6b). | Règle de M5 (D11) ; spec §3.3 (pas de mesure à travers le pont). |
| P10 | Reports de 05 tranchés à l'affichage : PTS du flux (`FrameItem.pts`, `FrameData`) seul affiché ; « SAR 1:1 » et « DAR 16:9 » préfixés ; noms `nal_unit_type` H.264 acceptés comme noms normatifs (texte de la Table 7-1) ; `syn-trailing-bits` reformulé dans `engine.ftl` (« valeur lue ou octets restants ») ; `near_discontinuity` affiché « jusqu'à N unités » ; `generation` comparée en égalité ; échelle de `Viewport::normalized` : l'interface lit toujours `region`, `out_width`, `out_height` du descripteur rendu, jamais ceux demandés ; tâche annulée puis touchée par une erreur de lecture : le moteur la finit `Cancelled` (Tâche 9). | Spec §3.8. |

## Global Constraints

- Contrat gelé en v1 : il ne fait que grandir (`contract_only_grows` vert) ; `contract/v1-names.txt` n'est **jamais** régénéré ; un champ ajouté à un type de requête (ou à `Settings`, qui figure dans `SetSettingsRequest`) porte `#[serde(default)]` et `#[ts(optional = nullable)]` ; tout ajout régénère `contract/engine-api.ts` (`MA_BLESS=1 cargo nextest run -p ma-engine contract`) et les enregistrements (`cargo xtask mock record`, puis `--check` vert).
- `app/` importe `contract/engine-api.ts` tel quel (alias `@contract`), ne le recopie jamais ; aucun appel au moteur hors de `EngineMethods` et `EngineByteMethods` ; aucune logique d'analyse dans l'interface ni dans le répartiteur.
- `cargo xtask ci` reste la CI locale unique ; M6a y ajoute les étapes de l'interface après les tests Rust (et le fuzzing court) et avant la traçabilité. Node 24 (`"engines": { "node": ">=24" }`).
- Licences : crates vérifiées par `cargo deny check` (liste de `deny.toml`) ; paquets npm vérifiés par `npm run licenses` (MIT, ISC, Apache-2.0, BSD-2-Clause, BSD-3-Clause, 0BSD, CC0-1.0, BlueOak-1.0.0, MPL-2.0, Python-2.0, Unlicense ; OFL-1.1 pour les seules polices).
- Couverture : 90 % des lignes par crate `crates/ma-*` (dont `ma-bridge`) ; `ma-engine` garde son seuil avec la feature `dispatch`.
- Machine partagée : **aucune mesure de performance** en M6a, **aucun test dépendant du minutage** (attente d'états et d'événements, jamais de délai fixe : pas de `waitForTimeout`, pas de `setTimeout` dans un test ; horloges simulées de Vitest si un délai est en jeu).
- 1366 × 768 tenu (UI.LAYOUT.03) ; thème **sombre par défaut**, clair disponible ; **français par défaut**, anglais complet, pseudo-localisation ; termes normatifs (éléments de syntaxe, indicateurs TR 101 290, noms de normes) jamais traduits, infobulle traduite.
- Aucune couleur hexadécimale (ni `rgb(`) en dur dans `app/src` : tout passe par les variables de `docs/design/tokens.css` (importé tel quel, seule source des tokens ; un token manquant s'y ajoute, extrait de la maquette).
- Polices IBM Plex Sans et Mono embarquées (aucune ressource réseau à l'exécution).
- Fluent : textes de l'interface dans `locales/{fr,en}/ui.ftl`, messages du moteur dans `locales/{fr,en}/engine.ftl` (partagés) ; aucun texte visible en dur dans un composant.
- Titres de tests TS en anglais, uniques dans tout `app/` (la matrice refuse deux liens de même niveau et de même titre) ; `covers("ID")` (helper `app/src/test/covers.ts`) seulement dans un test qui vérifie un critère d'acceptation de l'exigence citée, avec des arguments littéraux, jamais dans un `test.each`.
- Fixtures synthétiques seulement dans `app/src/test/fixtures/` (noms préfixés `synthetic`) ; jamais importées hors des tests ; les données d'exemple des maquettes ne sont pas des fixtures de l'application.
- Tout écart visible à une maquette est noté dans `docs/12-revue-m6a.md` (Tâche 23), jamais laissé implicite.
- Branche de travail `mvp/m6a-interface` ; commits en français sous l'identité du dépôt, message terminé par `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Le PDF du CMA 1820 (`CMA-1820-User-Guide.pdf`) n'est **jamais** commité.
- Enregistrements et tests sur le **corpus généré** seulement (et le corpus public pour IMG.GRID.01), jamais le corpus privé.

## Review Focus

1. **Session changée pendant une requête en vol** (ouvrir B pendant qu'un `report_page` différé tourne sur A) : la promesse est rejetée `session_closed`, aucune donnée de A n'apparaît dans les vues de B. Tests : Tâche 4 `query in flight rejects session_closed when the session changes` ; Tâche 15 `report page from a closed session is never shown`.
2. **Fin de tâche reçue avant la réponse différée, ou perdue dans un `resync`** : la requête se résout quand même (tampon des fins de tâche, relecture de `jobs()` au `resync`). Tests : Tâche 4 `final job event before the deferred reply still resolves` et `resync resolves pending deferred queries from jobs`.
3. **Réponse différée devenue inutile** (défilement rapide du rapport, zoom répété) : la précédente est annulée par `cancel_job`, son résultat tardif n'est jamais appliqué. Tests : Tâche 4 `aborted query sends cancel_job and never resolves` ; Tâche 15 `fast scroll applies only the last page`.
4. **Fichier tronqué ou remplacé pendant la navigation** : message sans jargon (`io` `truncated` / `modified`), image précédente gardée, session utilisable (rapport, arbre). Tests : Tâche 14 `truncated file keeps the previous image and shows a plain message` (Vitest) et `file truncated during navigation keeps the session usable` (pont, copie tronquée de `ts_ref`).
5. **Pont visé par une autre page ou un autre hôte** (origine étrangère, en-tête `Host` d'un rebinding DNS, jeton absent ou faux, second onglet) : refus sans exécuter d'appel. Tests : Tâche 3 `refuses_foreign_origin`, `refuses_foreign_host_header`, `refuses_missing_or_wrong_token`, `second_client_is_refused_while_the_first_is_open`.

---

## Structure des fichiers

```
crates/ma-engine/src/api/methods.rs     + macros with_json_methods! / with_byte_methods! (liste unique)
crates/ma-engine/src/api/ts.rs          JSON_METHODS / BYTE_METHODS tirés de ces macros
crates/ma-engine/src/api/dispatch.rs    répartiteur (feature dispatch)
crates/ma-bridge/                       serveur de développement : lib (server, security, ws, bytes, host), main
xtask/src/ui.rs                         étapes UI de la CI, `cargo xtask ui serve|check`, contrôle des hex
locales/{fr,en}/ui.ftl                  textes de l'interface
app/                                    application (hors workspace Cargo)
  src/api/        types.ts errors.ts client.ts mock.ts bridge.ts select.ts
  src/i18n/       locale.ts bundles.ts pseudo.ts format.ts errors.ts I18nProvider.tsx Term.tsx
  src/store/      app.ts prefs.ts context.tsx
  src/hooks/      useEngineQuery.ts useShortcuts.ts
  src/components/ <Composant>/<Composant>.tsx + .module.css + .test.tsx
  src/video/      gl.ts (rendu WebGL2), pixels.ts
  src/test/       covers.ts setup.ts render.tsx fakeTransport.ts fixtures/
  tests/mock/     *.spec.ts (Playwright sur les enregistrements) ; harness/gl.html
  tests/bridge/   *.spec.ts (Playwright sur le pont) ; fixtures.ts
docs/12-revue-m6a.md                    écarts aux maquettes, réécritures de critères, reports tranchés
```

Conventions des tâches de composants (Tâches 11 à 22) : composant dans `app/src/components/<Nom>/<Nom>.tsx` avec son `<Nom>.module.css` (variables de `tokens.css` seulement) et son `<Nom>.test.tsx` (Vitest, `renderWithApp` + `FakeTransport` + fixtures synthétiques) ; tests Playwright dans `app/tests/bridge/<nom>.spec.ts` (et `app/tests/mock/<nom>.spec.ts` si les requêtes figurent dans l'enregistrement) ; textes dans `ui.ftl` (FR et EN dans le même commit) ; chaque élément interactif ou clé de données a une infobulle (`<Tooltip>`) ; cotes, libellés et infobulles relevés dans la maquette citée. Notation des listes de tests Playwright : `test("titre", …); covers("ID")` signifie que l'appel `covers("ID")` est la première instruction du corps du test (le scanner ne lit que les `covers` à l'intérieur d'un `test`). Vérification de chaque tâche TS : `cargo xtask ui check` (installation, types, lint, licences, Vitest, Playwright mock) puis `cd app && npx playwright test --project=bridge tests/bridge/<nom>.spec.ts`.

---

### Task 1: Socle `app/` et branchement à la CI et à la traçabilité

**Files:**
- Create: `app/package.json`, `app/package-lock.json`, `app/tsconfig.json`, `app/vite.config.ts`, `app/playwright.config.ts`, `app/eslint.config.js`, `app/index.html`, `app/.gitignore`, `app/scripts/check-licenses.mjs`, `app/src/main.tsx`, `app/src/App.tsx`, `app/src/styles/global.css`, `app/src/test/covers.ts`, `app/src/test/setup.ts`, `app/src/App.test.tsx`, `app/tests/mock/smoke.spec.ts`, `xtask/src/ui.rs`
- Modify: `xtask/src/scan_ts.rs` (racine `app/`), `xtask/tests/fixtures/scan/ts/ui/` → `xtask/tests/fixtures/scan/ts/app/` (`git mv`), `xtask/src/scan_rust.rs` (+ `xtask/`), `xtask/Cargo.toml` (dev : `ma-trace`), `xtask/src/ci.rs` (étapes UI, résultats `ui=`), `xtask/src/main.rs` (sous-commande `ui`), `.gitignore` (`target/ui/`)

**Exigences :** UI.THEME.01 (niveau `unit` : aucun hex dans `app/src`).

**Interfaces:**
- Produces : scripts npm `typecheck` (`tsc --noEmit`), `lint`, `licenses`, `test:unit` (`vitest run`, JSON dans `../target/ui/vitest.json`), `build` (`dist/`), `build:mock` (`vite build --mode mock`, `dist-mock/`), `e2e:mock`, `e2e:bridge` (Playwright, JSON dans `../target/ui/playwright-<projet>.json`) ; alias `@contract` → `../contract/engine-api.ts`, `@design` → `../docs/design`, `@locales` → `../locales` (tsconfig `paths` et Vite) ; `covers(...ids: string[]): void` (sans effet) ; Playwright projets `mock` (`testDir: tests/mock`, `webServer`: `vite preview` de `dist-mock`) et `bridge` (`testDir: tests/bridge`, `workers: 1`, ajouté en Tâche 5), viewport par défaut 1366 × 768, `locale: "fr-FR"`.
- Produces (Rust) : `xtask::ui::ci_steps(root: &Path) -> Vec<UiStep>` (`UiStep { name: &'static str, program: &'static str, args: Vec<String>, cwd: PathBuf, env: Vec<(String, String)> }`), `xtask::ui::run_ci(root: &Path, features: &str) -> anyhow::Result<Option<Vec<(Level, PathBuf)>>>` (`None` : échec), `xtask::ui::hex_colors(dir: &Path) -> Vec<HexHit>` (`HexHit { file: PathBuf, line: usize, text: String }`) ; `cargo xtask ui check` (étapes UI sans le pont) ; `cargo xtask ui serve` (Tâche 3).

- [ ] **Step 1: Write the failing tests**

```rust
// xtask/src/scan_ts.rs — chemins de fixtures sous app/
#[test] fn ts_links_covers_calls_by_level() { /* app/src/Led.test.tsx ⇒ Ui ; app/tests/nav.spec.ts ⇒ Ui ; ui/… ⇒ ignoré */ }
// xtask/src/scan_rust.rs
#[test] fn scan_rust_links_xtask_tests() { /* un #[ma_trace::covers] dans xtask/src est relié, binaire « xtask » */ }
// xtask/src/ui.rs
#[test] fn hex_scan_flags_literals_outside_tokens() {
    // fixture : `color: #fff;` et `"#C8323A"` relevés ; `var(--err)` et `#[derive]`/ancre `#top` ignorés
}
#[test] #[ma_trace::covers("UI.THEME.01")] fn app_sources_have_no_hex_colors() {
    assert!(hex_colors(&repo_root().join("app/src")).is_empty());
}
#[test] fn ui_steps_run_in_order() {
    assert_eq!(names(ci_steps(root)), ["npm ci", "types", "lint", "licences npm", "vitest",
        "build mock", "playwright mock", "build ma-bridge", "build app", "playwright bridge"]);
}
// xtask/src/ci.rs
#[test] fn trace_receives_ui_results() { /* arguments de trace : unit=…junit.xml, ui=target/ui/vitest.json, ui=…playwright-mock.json, ui=…playwright-bridge.json */ }
```

```tsx
// app/src/App.test.tsx
test("app renders its root", () => { render(<App />); expect(screen.getByTestId("app-root")).toBeInTheDocument(); });
// app/tests/mock/smoke.spec.ts
test("app loads in a browser", async ({ page }) => { await page.goto("/"); await expect(page.getByTestId("app-root")).toBeVisible(); });
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo nextest run -p xtask` — Expected: FAIL (`ui` absent, fixtures sous `ui/`). `app/` n'existe pas encore.

- [ ] **Step 3: Implement**

`app/` (Vite + React + TS strict : `strict`, `noUncheckedIndexedAccess`, `exactOptionalPropertyTypes`) ; `global.css` importe `@design/tokens.css` et les polices `@fontsource` (400, 500, 600) ; `<html data-theme="dark">` ; Vitest en jsdom avec `setup.ts` (`@testing-library/jest-dom`). `check-licenses.mjs` appelle `license-checker-rseidelsohn --onlyAllow` avec la liste des Global Constraints (OFL-1.1 permis pour les seuls paquets `@fontsource/*`). `hex_colors` : regex `#[0-9a-fA-F]{3,8}\b` et `rgba?\(` dans `.ts`, `.tsx`, `.css` de `app/src`, hors commentaires et hors `app/src/test/fixtures/`. `run_ci` : chaque étape échoue avec son nom ; Playwright absent ⇒ `navigateurs Playwright absents : npx playwright install chromium (BUILD.md)`. Dans `ci::run`, `ui::run_ci` après `fuzz::short_run`, ses fichiers JSON ajoutés à la commande `trace`. Les étapes du pont (`build ma-bridge`, `build app`, `playwright bridge`) sont listées mais rendent « sans objet » tant que `app/tests/bridge/` est vide (Tâche 5 les active).

- [ ] **Step 4: Run to verify they pass**

Run: `cargo nextest run -p xtask && cargo xtask ui check` — Expected: PASS ; `target/ui/vitest.json` et `target/ui/playwright-mock.json` présents ; `cargo xtask trace --results ui=target/ui/vitest.json` relie `app renders its root` (aucun `covers`) sans avertissement.

- [ ] **Step 5: Commit**

```bash
git add app xtask .gitignore
git commit -m "feat(app): socle de l'interface (Vite, React, TS strict, Vitest, Playwright) branché à cargo xtask ci et à la traçabilité

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 2: Répartiteur du contrat (`ma-engine`, feature `dispatch`)

**Files:**
- Modify: `crates/ma-engine/Cargo.toml` (`serde_json` facultatif, feature `dispatch = ["dep:serde_json"]`), `crates/ma-engine/src/api/methods.rs` (macros), `crates/ma-engine/src/api/ts.rs` (listes tirées des macros), `crates/ma-engine/src/api/mod.rs`
- Create: `crates/ma-engine/src/api/dispatch.rs`, `crates/ma-engine/tests/dispatch.rs`

**Exigences :** aucune directement (socle de toutes).

**Interfaces:**
- Produces :
```rust
// api/methods.rs : liste unique, appelée avec le nom d'une macro « callback »
macro_rules! with_json_methods { ($cb:ident) => { $cb![OpenRequest, CloseRequest, /* … ordre de EngineMethods … */ ExportViewRequest] } }
macro_rules! with_byte_methods { ($cb:ident) => { $cb![FramePixelsRequest, SyntaxBytesRequest] } }
// api/dispatch.rs (cfg(feature = "dispatch"))
pub enum DispatchError { UnknownMethod(String), BytesMethod(&'static str), BadRequest { method: &'static str, detail: String }, Api(ApiError) }
pub enum ByteBody { Pixels(Arc<FramePixels>), Au(Arc<[u8]>) }
impl ByteBody { pub fn len(&self) -> usize; pub fn write_to(&self, out: &mut Vec<u8>); }
pub fn call_json(engine: &Engine, method: &str, request: serde_json::Value) -> Result<serde_json::Value, DispatchError>;
pub fn call_bytes(engine: &Engine, method: &str, request: serde_json::Value) -> Result<Option<ByteBody>, DispatchError>;
pub fn event_json(event: &Event) -> serde_json::Value;
pub fn json_methods() -> impl Iterator<Item = &'static str>;
pub fn byte_methods() -> impl Iterator<Item = &'static str>;
```

- [ ] **Step 1: Write the failing tests** (`tests/dispatch.rs`, `required-features = ["dispatch"]` ou auto-dépendance avec la feature)

```rust
#[test] fn dispatch_names_match_the_contract_tables() {
    assert_eq!(json_methods().collect::<Vec<_>>(), ts::JSON_METHODS.iter().map(|m| m.method).collect::<Vec<_>>());
    assert_eq!(byte_methods().collect::<Vec<_>>(), ["frame_pixels", "syntax_bytes"]);
}
#[test] fn recorded_requests_are_accepted() {
    // chaque appel de contract/recordings/*.json, sur un moteur sans session :
    // Ok(_) ou Err(Api(_)), jamais BadRequest ni UnknownMethod
}
#[test] fn unknown_method_is_reported() { assert!(matches!(call_json(&e, "nope", json!({})), Err(DispatchError::UnknownMethod(m)) if m == "nope")); }
#[test] fn malformed_request_names_the_method() { /* report_page avec limit: "x" ⇒ BadRequest { method: "report_page", detail contient "limit" } */ }
#[test] fn byte_methods_are_refused_on_the_json_path() { /* call_json("frame_pixels") ⇒ BytesMethod */ }
#[test] fn open_session_and_frame_bytes_round_trip() {
    // fichier factice (TestHooks/FakeSource de tests/common) : open ⇒ number ; session ⇒ state "ready" ;
    // request_frame + Event::Frame ⇒ call_bytes("frame_pixels") ⇒ Some(Pixels), len() == descriptor.byte_len
}
#[test] fn events_serialize_with_their_type_tag() { assert_eq!(event_json(&Event::Resync), json!({ "type": "resync" })); }
```

- [ ] **Step 2: Run to verify they fail** — `cargo nextest run -p ma-engine --features dispatch dispatch` — Expected: FAIL (module absent).

- [ ] **Step 3: Implement** — les macros remplacent les deux listes de `ts.rs` (même ordre ; `contract` reste vert, `engine-api.ts` inchangé octet pour octet) ; `call_json` : `match method { $( <$r as EngineRequest>::METHOD => serde_json::from_value::<$r>(request)…call(engine)… ),* }` engendré par `with_json_methods!` ; `call_bytes` : `FramePixelsRequest` ⇒ `Option<Arc<FramePixels>>` ⇒ `ByteBody::Pixels`, `SyntaxBytesRequest` ⇒ `Some(ByteBody::Au)`. `write_to` met les plans bout à bout (ordre de `planes()`).

- [ ] **Step 4: Run to verify they pass** — `cargo nextest run -p ma-engine --features dispatch && cargo nextest run -p ma-engine contract && cargo clippy -p ma-engine --all-targets --features dispatch -- -D warnings` — Expected: PASS ; `git diff contract/` vide.

- [ ] **Step 5: Commit** — `feat(ma-engine): répartiteur du contrat (feature dispatch) tiré de la liste unique des méthodes`

---

### Task 3: Pont local `ma-bridge` et `cargo xtask ui serve`

**Files:**
- Create: `crates/ma-bridge/Cargo.toml`, `src/lib.rs`, `src/main.rs`, `src/server.rs`, `src/security.rs`, `src/ws.rs`, `src/bytes.rs`, `src/host.rs`, `src/protocol.rs`, `tests/bridge.rs`, `tests/security.rs`
- Modify: `xtask/src/ui.rs` (`serve`), `xtask/src/main.rs`, `deny.toml` (si une licence nouvelle apparaît : refuser la crate plutôt qu'élargir la liste sans le dire)

**Exigences :** aucune directement.

**Interfaces:**
- Consumes : `ma_engine::api::dispatch::{call_json, call_bytes, event_json, DispatchError, ByteBody}` (Tâche 2) ; `Engine::start(EngineOptions) -> Result<(Engine, EventReceiver), StartError>` ; `EventReceiver::recv_timeout`.
- Produces :
```rust
pub struct BridgeConfig { pub port: u16 /* 0 : libre */, pub static_dir: Option<PathBuf>, pub dev_origin: Option<String>, pub token: Option<String> /* tests seulement */ }
pub struct Bridge { /* … */ }
impl Bridge {
    pub async fn start(engine: Arc<Engine>, events: EventReceiver, cfg: BridgeConfig) -> std::io::Result<Bridge>;
    pub fn addr(&self) -> SocketAddr;   // toujours 127.0.0.1
    pub fn token(&self) -> &str;
    pub fn url(&self) -> String;        // http://127.0.0.1:<port>/?token=<hex>
    pub async fn shutdown(self);
}
// protocol.rs
#[derive(Deserialize)] pub struct ClientMsg { pub id: u64, pub method: String, pub request: serde_json::Value }
#[derive(Serialize)] #[serde(untagged)] pub enum ServerMsg { Ok { id: u64, ok: Value }, Err { id: u64, error: Value }, Bridge { id: u64, bridge_error: BridgeError }, Event { event: Value } }
#[derive(Serialize)] pub struct BridgeError { pub kind: BridgeErrorKind /* unknown_method | bad_request | bytes_method */, pub detail: String }
```
- Routes : `GET /ws?token=` ; `GET /bytes/frame_pixels/{session}/{ticket}` ; `GET /bytes/syntax_bytes/{session}/{video}/{decode_idx}` ; `GET /host/stat?path=` ⇒ `{ "is_file": bool, "size": number, "modified_ms": number }` ou 404 ; `GET /host/complete?prefix=` ⇒ `{ "entries": [{ "name": string, "is_dir": bool }] }` (200 au plus, triées) ; `/*` ⇒ `static_dir`.
- Binaire : `ma-bridge [--port N] [--static DIR] [--dev-origin URL]`, imprime `URL: <url>` sur la sortie standard ; `XDG_CONFIG_HOME` et `MA_WORK_DIR` hérités. `cargo xtask ui serve [--release] [--dev] [--port N]` : construit `ma-bridge` (feature `ma-ffmpeg/<libavcodec>` de `ci::libavcodec_feature`), `npm run build` (ou `npm run dev` avec proxy `/ws`, `/bytes`, `/host` vers le pont et `--dev-origin http://127.0.0.1:5173`), lance le pont, imprime l'URL.

- [ ] **Step 1: Write the failing tests** (clients `tokio-tungstenite` et `reqwest` ; `token: Some("t".repeat(64))`)

```rust
// tests/security.rs
#[tokio::test] async fn listens_on_loopback_only() { assert_eq!(b.addr().ip(), Ipv4Addr::LOCALHOST); }
#[tokio::test] async fn refuses_missing_or_wrong_token() { /* ws sans token, token faux ⇒ 401 ; /bytes sans x-ma-token ⇒ 401 ; /host/stat ⇒ 401 */ }
#[tokio::test] async fn refuses_foreign_origin() { /* Origin: http://evil.example ⇒ 403, aucun appel exécuté (moteur : session() inchangée) */ }
#[tokio::test] async fn refuses_foreign_host_header() { /* Host: evil.example:PORT ⇒ 403 */ }
#[tokio::test] async fn dev_origin_is_accepted_only_when_configured() { /* http://127.0.0.1:5173 refusé sans --dev-origin, accepté avec */ }
#[tokio::test] async fn second_client_is_refused_while_the_first_is_open() { /* 2e ws ⇒ 409 ; après fermeture du 1er ⇒ accepté */ }
#[tokio::test] async fn oversized_message_closes_the_connection() { /* > 1 Mio ⇒ fermeture, pont toujours joignable */ }
// tests/bridge.rs
#[tokio::test] async fn call_round_trip_reports_ok_and_api_errors() { /* settings ⇒ {id, ok}; jobs {session: 99} ⇒ {id, error: {type: "no_session"|"session_closed"}} */ }
#[tokio::test] async fn unknown_method_gets_a_bridge_error() { /* {id:7, bridge_error:{kind:"unknown_method"}} */ }
#[tokio::test] async fn replies_carry_their_request_id_out_of_order() { /* 2 appels, ids 1 et 2, chaque réponse porte son id */ }
#[tokio::test] async fn events_are_pushed_to_the_client() { /* open (corpus ts_ref ou fichier factice) ⇒ {event:{type:"session",…}} reçu */ }
#[tokio::test] async fn frame_pixels_over_http_match_the_descriptor() { /* 200, longueur == descriptor.byte_len ; ticket inconnu ⇒ 204 ; session fermée ⇒ 409 + {type:"session_closed"} */ }
#[tokio::test] async fn host_stat_and_complete_list_the_directory() { /* tempdir : a.ts, b/ ⇒ entries [{a.ts,false},{b,true}] ; stat absent ⇒ 404 */ }
#[tokio::test] async fn static_files_are_served_without_token() { /* GET / ⇒ index.html de static_dir */ }
```
Test xtask : `serve_command_is_parsed` (`ui serve --dev --port 0`).

- [ ] **Step 2: Run to verify they fail** — `cargo nextest run -p ma-bridge -p xtask` — Expected: FAIL (crate absente).

- [ ] **Step 3: Implement** — axum : un `Router` avec couche de contrôle (`security.rs` : jeton comparé en temps constant, `Origin`, `Host`) ; état partagé `Arc<Engine>`, `Mutex<Option<ClientSlot>>` ; chaque appel sur `tokio::task::spawn_blocking` (un appel rend la main en moins de 100 ms côté moteur) ; un fil `ma-bridge-events` lit `recv_timeout(100 ms)` et pousse vers le client courant (aucun client : événement abandonné, le client relit l'état à la connexion) ; `main.rs` mince (lecture des options, `Engine::start` avec la fabrique de `ma-ffmpeg` comme `examples/record_mock.rs`, impression de l'URL).

- [ ] **Step 4: Run to verify they pass** — `cargo nextest run -p ma-bridge -p xtask && cargo clippy --workspace --all-targets --features ma-ffmpeg/<feat> -- -D warnings && cargo deny check && cargo llvm-cov nextest -p ma-bridge --features ma-ffmpeg/<feat> --summary-only` — Expected: PASS, `ma-bridge` ≥ 90 % des lignes.

- [ ] **Step 5: Commit** — `feat(ma-bridge): pont local de développement (127.0.0.1, jeton, origine, un client) ; cargo xtask ui serve`

---

### Task 4: Couche `api` : `EngineClient` et mock d'enregistrements

**Files:**
- Create: `app/src/api/types.ts`, `app/src/api/errors.ts`, `app/src/api/client.ts`, `app/src/api/mock.ts`, `app/src/api/client.test.ts`, `app/src/api/mock.test.ts`, `app/src/test/fakeTransport.ts`

**Exigences :** aucune directement (socle de toutes).

**Interfaces:**
- Produces :
```ts
// types.ts
export type Method = keyof EngineMethods;
export type Req<M extends Method> = EngineMethods[M]["request"];
export type Res<M extends Method> = EngineMethods[M]["response"];
export type ByteMethod = keyof EngineByteMethods;
export type ByteReq<B extends ByteMethod> = EngineByteMethods[B]["request"];
export type ReplyMethod = { [M in Method]: Res<M> extends Reply<unknown> ? M : never }[Method];
export type ReplyValue<M extends ReplyMethod> = Res<M> extends Reply<infer T> ? T : never;
export type AnswerMethod = { [M in Method]: Res<M> extends Answer<unknown> ? M : never }[Method];
export type AnswerValue<M extends AnswerMethod> = Res<M> extends Answer<infer T> ? T : never;
export interface Transport {
  call<M extends Method>(method: M, request: Req<M>): Promise<Res<M>>;        // rejette EngineFailure | TransportFailure
  bytes<B extends ByteMethod>(method: B, request: ByteReq<B>): Promise<ArrayBuffer | null>;
  onEvent(listener: (e: Event) => void): () => void;
  onConnection(listener: (up: boolean) => void): () => void;
  dispose(): void;
}
export interface FileStat { isFile: boolean; size: number; modifiedMs: number }
export interface PathEntry { name: string; isDir: boolean }
export interface Host { readonly kind: "bridge" | "mock" | "tauri"; stat(path: string): Promise<FileStat | null>; complete(prefix: string): Promise<PathEntry[]>; readonly canDropFiles: boolean }
// errors.ts
export class EngineFailure extends Error { constructor(readonly error: ApiError) }
export class TransportFailure extends Error { constructor(readonly kind: "disconnected" | "unknown_method" | "bad_request" | "bytes_method" | "mock_miss" | "http", readonly detail: string) }
export function isAbort(e: unknown): boolean;   // DOMException "AbortError"
// client.ts
export interface Snapshot { session: Session; jobs: Jobs | null; lifecycle: Lifecycle }
export interface QueryOptions { signal?: AbortSignal }
export class EngineClient {
  constructor(transport: Transport);
  call<M extends Method>(method: M, request: Req<M>): Promise<Res<M>>;
  answer<M extends AnswerMethod>(method: M, request: Req<M>): Promise<AnswerValue<M>>;       // vérifie Answer.session
  query<M extends ReplyMethod>(method: M, request: Req<M>, opts?: QueryOptions): Promise<ReplyValue<M>>;
  bytes<B extends ByteMethod>(method: B, request: ByteReq<B>): Promise<ArrayBuffer | null>;
  snapshot(): Promise<Snapshot>;                                  // session, jobs (si session), lifecycle
  onEvent(listener: (e: Event) => void): () => void;              // après le traitement interne
  onSnapshot(listener: (s: Snapshot) => void): () => void;        // à chaque resync et reconnexion
  dispose(): void;
}
// mock.ts
export interface RecordedCall { method: Method; request: unknown; response?: unknown; error?: ApiError }
export interface Recording { api_version: number; file: string; calls: RecordedCall[]; events: Event[] }
export function canonicalJson(v: unknown): string;               // clés triées, null/undefined retirés
export class MockTransport implements Transport { constructor(rec: Recording) }
export const mockHost: Host;                                       // stat ⇒ null, complete ⇒ [], canDropFiles false
// test/fakeTransport.ts (tests seulement)
export class FakeTransport implements Transport { on<M extends Method>(m: M, h: (r: Req<M>) => Res<M> | Promise<Res<M>> | ApiError): this; emit(e: Event): void; readonly calls: { method: Method; request: unknown }[] }
```
- Règles de `query` : `ready` ⇒ `value` si `reply.session === request.session`, sinon `EngineFailure({ type: "session_closed", session: request.session })` ; `deferred` ⇒ attend la fin de la tâche (`Event` `job` à l'état `done` / `failed` / `cancelled`, ou tampon des 256 dernières fins déjà reçues), puis `job_result` ; la variante de `JobResult` doit avoir pour `type` le nom de la méthode ; `cancelled` ⇒ `EngineFailure({ type: "cancelled" })`. Abandon (`signal`) ⇒ `cancel_job` (si différée) puis rejet `AbortError`, résultat tardif ignoré. Événement `session` d'une autre session ou état `closed` ⇒ toutes les requêtes en vol de l'ancienne session rejetées `session_closed`. `resync` ⇒ `snapshot()` ; chaque requête différée en vol dont la tâche est finie dans `jobs` se résout ; absente de `jobs` ⇒ `EngineFailure({ type: "unknown_job", job })`.

- [ ] **Step 1: Write the failing tests** (`client.test.ts` sur `FakeTransport`, `mock.test.ts` sur `contract/recordings/*.json`)

```ts
test("ready reply resolves its value", …);
test("ready reply from another session rejects session_closed", …);
test("deferred reply resolves through job_result", async () => { /* deferred job 4 ; emit job done ; job_result ⇒ {type:"report_page", value} ⇒ value */ });
test("final job event before the deferred reply still resolves", …);
test("resync resolves pending deferred queries from jobs", …);
test("resync with the job missing rejects unknown_job", …);
test("query in flight rejects session_closed when the session changes", async () => {
  /* query report_page session 1 (deferred) ; emit {type:"session", session:2, state:"opening"} ⇒ rejet session_closed ; job_result jamais appelé */ });
test("aborted query sends cancel_job and never resolves", async () => {
  /* deferred job 9 ; abort ⇒ calls contient cancel_job {session:1, job:9} ; promesse rejetée AbortError ; emit job done ⇒ aucune résolution */ });
test("job_result variant must match the method", …);   // type "structure" pour report_page ⇒ TransportFailure bad_request
test("events reach listeners after internal handling", …);
// mock.test.ts
test("recordings match the contract version", () => { for (const r of recordings) expect(r.api_version).toBe(API_VERSION); });
test("mock replays recorded calls by canonical request", …);   // ordre des clés indifférent, champ null retiré
test("mock rejects an unrecorded request with mock_miss", …);  // message contient la méthode et la requête
test("mock replays recorded errors as EngineFailure", …);
test("mock emits recorded events after open", …);
test("mock never invents bytes", async () => { await expect(t.bytes("frame_pixels", { session: 1, ticket: 1 })).rejects.toMatchObject({ kind: "mock_miss" }); });
```

- [ ] **Step 2: Run to verify they fail** — `cd app && npx vitest run src/api` — Expected: FAIL (modules absents).
- [ ] **Step 3: Implement** les signatures ci-dessus ; enregistrements chargés par `import.meta.glob("../../../contract/recordings/*.json")` (alias `@contract`).
- [ ] **Step 4: Run to verify they pass** — `cargo xtask ui check` — Expected: PASS.
- [ ] **Step 5: Commit** — `feat(app): couche api (réponses différées, resync, sessions fermées, annulation) et mock d'enregistrements`

---

### Task 5: Transport du pont et banc Playwright sur le pont

**Files:**
- Create: `app/src/api/bridge.ts`, `app/src/api/select.ts`, `app/src/api/bridge.test.ts`, `app/tests/bridge/fixtures.ts`, `app/tests/bridge/smoke.spec.ts`
- Modify: `app/playwright.config.ts` (projet `bridge`), `app/src/main.tsx`, `xtask/src/ui.rs` (étapes du pont actives : `cargo build -p ma-bridge --features ma-ffmpeg/<feat>`, `MA_BRIDGE_BIN`, `MA_CORPUS_DIR`)

**Exigences :** aucune directement.

**Interfaces:**
- Consumes : `Transport`, `Host`, `TransportFailure` (Tâche 4) ; protocole et routes du pont (Tâche 3).
- Produces :
```ts
export function readToken(loc: Location, hist: History, store: Storage): string | null; // ?token= ⇒ sessionStorage, retiré de l'URL
export class BridgeTransport implements Transport {
  static connect(opts: { base: URL; token: string; WebSocketImpl?: typeof WebSocket; fetchImpl?: typeof fetch }): Promise<BridgeTransport>;
}
export function bridgeHost(base: URL, token: string, fetchImpl?: typeof fetch): Host;
export function selectBackend(loc: Location, env: ImportMetaEnv): Promise<{ transport: Transport; host: Host }>; // VITE_MOCK=1 et ?mock=<nom> ⇒ mock ; sinon pont
// tests/bridge/fixtures.ts
export const test: TestType<{ app: AppPage }, { bridge: { url: string; configDir: string; workDir: string } }>;
export function corpusFile(name: string): string;   // absent ⇒ throw "corpus absent : lancer cargo xtask corpus gen"
export interface AppPage { page: Page; openFile(name: string): Promise<void> /* saisie du chemin, attente de l'état prêt */ }
```
- Reconnexion : fermeture du WebSocket ⇒ appels en cours rejetés `TransportFailure("disconnected")`, `onConnection(false)`, nouvelle tentative à chaque appel de `reconnect()` déclenché par l'interface (bouton) ou par `online`/`visibilitychange` ; reconnecté ⇒ `onConnection(true)` et l'`EngineClient` émet un `Snapshot`.

- [ ] **Step 1: Write the failing tests**

```ts
// bridge.test.ts (WebSocket et fetch simulés)
test("bridge call matches replies by id", …);
test("bridge maps error and bridge_error replies", …);   // error ⇒ EngineFailure ; bridge_error unknown_method ⇒ TransportFailure
test("bridge disconnect rejects pending calls", …);
test("bridge bytes sends the token header and maps 204 to null", …);
test("token is moved from the url to session storage", …);
// tests/bridge/smoke.spec.ts
test("bridge serves the app and answers settings", async ({ app }) => {
  await expect(app.page.getByTestId("app-root")).toBeVisible();
  await expect(app.page.getByTestId("connection")).toHaveAttribute("data-state", "up");
});
```

- [ ] **Step 2: Run to verify they fail** — `cd app && npx vitest run src/api/bridge.test.ts` — Expected: FAIL.
- [ ] **Step 3: Implement** ; la fixture de worker lance `$MA_BRIDGE_BIN --port 0 --static dist` avec `XDG_CONFIG_HOME` et `MA_WORK_DIR` dans un dossier temporaire du worker, lit la ligne `URL:`, tue le processus en fin de fichier.
- [ ] **Step 4: Run to verify they pass** — `cargo xtask ui check && cd app && npm run build && MA_BRIDGE_BIN=../target/debug/ma-bridge npx playwright test --project=bridge` — Expected: PASS.
- [ ] **Step 5: Commit** — `feat(app): transport du pont, sélection pont/mock et banc Playwright sur le pont`

---

### Task 6: Internationalisation (Fluent, formats, pseudo-localisation, erreurs)

**Files:**
- Create: `locales/fr/ui.ftl`, `locales/en/ui.ftl`, `app/src/i18n/locale.ts`, `bundles.ts`, `pseudo.ts`, `format.ts`, `errors.ts`, `I18nProvider.tsx`, `Term.tsx`, `app/src/i18n/i18n.test.tsx`

**Exigences :** I18N.LANG.01, I18N.SWITCH.01, I18N.PSEUDO.01, I18N.TERMS.01, I18N.FORMAT.01 (mécanismes ; balayages de l'écran principal en Tâche 23).

**Interfaces:**
- Consumes : `Language`, `MsgRef`, `ParamValue`, `ApiError` (contrat) ; `TransportFailure` (Tâche 4).
- Produces :
```ts
export type UiLocale = "fr" | "en";
export type RenderLocale = UiLocale | "pseudo";              // pseudo : ?pseudo=1 (mode développement et tests)
export function resolveLocale(setting: Language, navigatorLanguages: readonly string[]): UiLocale; // en* ⇒ en, sinon fr
export function makeBundles(locale: RenderLocale): FluentBundle[];   // ui.ftl puis engine.ftl ; pseudo = fr transformé
export function pseudoize(text: string): string;            // ⟦…⟧, voyelles accentuées, +30 % de longueur ; placeables intacts
export function formatInt(n: number, l: UiLocale): string;
export function formatDecimal(n: number, digits: number, l: UiLocale): string;
export function formatRate(bitsPerSecond: number, l: UiLocale): string;   // « 22,4 Mbit/s »
export function formatBytes(n: number, l: UiLocale): string;
export function formatDate(ms: number, l: UiLocale): string;
export function errorMessage(e: ApiError | TransportFailure): { id: string; args: Record<string, string | number> }; // ids err-* de ui.ftl, jamais de texte système
export function I18nProvider(p: { locale: RenderLocale; children: ReactNode }): JSX.Element;
export function useT(): (id: string, args?: Record<string, FluentVariable>) => string;
export function useMsg(): (m: MsgRef) => string;
export function Term(p: { name: string; tipId: string }): JSX.Element;   // nom normatif tel quel + infobulle traduite
```

- [ ] **Step 1: Write the failing tests**

```ts
test("ui catalogs have the same keys and variables", …);           // fr/ui.ftl vs en/ui.ftl
test("pseudo locale transforms every ui message", …);              // chaque id de ui.ftl rendu en pseudo ≠ fr et contient ⟦
test("language follows the system then falls back to french", () => { covers("I18N.LANG.01");
  expect(resolveLocale("system", ["en-US"])).toBe("en"); expect(resolveLocale("system", ["de-DE"])).toBe("fr"); });
test("numbers and rates follow the language", () => { covers("I18N.FORMAT.01");
  expect(formatInt(4016901624, "fr").replace(/ /g, " ")).toBe("4 016 901 624");
  expect(formatInt(4016901624, "en")).toBe("4,016,901,624");
  expect(formatRate(22.4e6, "fr")).toBe("22,4 Mbit/s"); expect(formatRate(22.4e6, "en")).toBe("22.4 Mbit/s"); });
test("engine messages switch language without a new request", () => { covers("I18N.SWITCH.01"); /* même MsgRef rendu fr puis en */ });
test("normative terms are shown untranslated with a translated tooltip", () => { covers("I18N.TERMS.01");
  /* <Term name="pic_order_cnt_lsb"> en fr : texte exact, infobulle en français non vide */ });
test("api errors never show system codes", …);                      // chaque variante d'ApiError ⇒ id err-* existant ; aucun « errno », « os error »
```

- [ ] **Step 2: Run** — `cd app && npx vitest run src/i18n` — Expected: FAIL.
- [ ] **Step 3: Implement** ; libellés FR/EN extraits des dictionnaires `L.fr` / `L.en` des maquettes au fil des tâches de composants (ici : clés communes, erreurs `err-*`, formats).
- [ ] **Step 4: Run** — `cargo xtask ui check` — Expected: PASS.
- [ ] **Step 5: Commit** — `feat(app): i18n Fluent partagée avec le moteur, formats par langue, pseudo-localisation, messages d'erreur`

---

### Task 7: Store de l'application (Zustand) et accès aux données

**Files:**
- Create: `app/src/store/app.ts`, `app/src/store/prefs.ts`, `app/src/store/context.tsx`, `app/src/hooks/useEngineQuery.ts`, `app/src/test/render.tsx`, `app/src/store/app.test.ts`, `app/src/hooks/useEngineQuery.test.tsx`

**Exigences :** UI.SYNC.01 (image courante globale), STRUCT.TREE.06 (première vidéo choisie à l'ouverture).

**Interfaces:**
- Consumes : `EngineClient`, `Snapshot` (Tâche 4).
- Produces :
```ts
export interface RecentFile { path: string; size: number | null; openedAt: number }
export interface PanelLayout { structure: number; data: number; report: number }        // tailles en %
export interface UiPrefs { recent: RecentFile[]; density: "compact" | "comfortable"; themeFollowsSystem: boolean; layout: PanelLayout; hidden: { structure: boolean; data: boolean; report: boolean } }
export interface PrefsStorage { load(): UiPrefs; save(p: UiPrefs): void }
export const DEFAULT_PREFS: UiPrefs;
export function localPrefs(storage: Storage): PrefsStorage;   // clé « ma.prefs.v1 », valeur illisible ⇒ DEFAULT_PREFS ; 10 récents au plus
export interface Current { video: number; presIdx: number }
export interface AppState {
  connection: "connecting" | "up" | "down";
  session: Session | null; sessionId: SessionId | null;
  index: IndexInfo | null; published: VideoFrames[];
  generation: number | null;                         // comparée en égalité seulement
  selection: { video: number | null; pid: number | null };
  current: Current | null;                           // image courante globale (présentation)
  jobs: Record<JobId, JobInfo>; decodeMode: Record<number, DecodeModeName>;
  reportCounts: ReportCounts | null; analysisAvailable: AnalysisKind[] | null;
  lifecycle: LifecycleMessage[]; settings: Settings | null; prefs: UiPrefs;
  setCurrent(presIdx: number, video?: number): void;
  selectStream(pid: number | null, video: number | null): void;
  applyEvent(e: Event): void; applySnapshot(s: Snapshot): void;
  saveSettings(s: Settings): Promise<void>; updatePrefs(p: Partial<UiPrefs>): void;
}
export function createAppStore(client: EngineClient, prefs: PrefsStorage): StoreApi<AppState>;
export function AppProvider(p: { client: EngineClient; host: Host; store: StoreApi<AppState>; children: ReactNode }): JSX.Element;
export function useApp<T>(sel: (s: AppState) => T): T; export function useClient(): EngineClient; export function useHost(): Host;
export type QueryState<T> = { status: "idle" } | { status: "loading"; previous: T | null } | { status: "ready"; value: T } | { status: "error"; error: EngineFailure | TransportFailure; previous: T | null };
export function useEngineQuery<M extends ReplyMethod>(method: M, request: Req<M> | null, opts?: { refreshOn?: (e: Event) => boolean }): QueryState<ReplyValue<M>>;
// test/render.tsx
export function renderWithApp(ui: ReactElement, o?: { transport?: FakeTransport; prefs?: Partial<UiPrefs>; locale?: RenderLocale; state?: Partial<AppState> }): RenderResult & { store: StoreApi<AppState>; transport: FakeTransport };
```
- `useEngineQuery` : requête changée ⇒ la précédente est abandonnée (`AbortController`), la valeur précédente reste en `previous` ; `refreshOn(e)` vrai ⇒ relance.

- [ ] **Step 1: Write the failing tests**

```ts
test("events from another session are ignored", …);
test("generation is compared for equality only", …);        // 4294967295 puis 0 ⇒ changement vu ; même valeur ⇒ rien
test("resync snapshot replaces session jobs and lifecycle", …);
test("current frame is shared and reset by a new session", () => { covers("UI.SYNC.01"); /* deux abonnés lisent la même image ; open ⇒ null */ });
test("first video stream is selected when the session is ready", () => { covers("STRUCT.TREE.06"); /* structure : vidéo 0x0100 ⇒ selection.pid 0x0100, current.presIdx 0 */ });
test("prefs survive a reload and bad storage falls back to defaults", …);
test("query keeps the previous value while the next one loads", …);
test("changing the request aborts the previous query", …);
```

- [ ] **Step 2: Run** — `cd app && npx vitest run src/store src/hooks` — Expected: FAIL.
- [ ] **Step 3: Implement** ; `main.tsx` monte `AppProvider` avec `selectBackend`.
- [ ] **Step 4: Run** — `cargo xtask ui check` — Expected: PASS.
- [ ] **Step 5: Commit** — `feat(app): store Zustand (session, image courante, sélection, préférences) et useEngineQuery`

---

### Task 8: Ajouts au contrat : réglages des journaux et offset inconnu d'un jeu

**Files:**
- Modify: `crates/ma-engine/src/api/settings.rs`, `crates/ma-engine/src/settings.rs` (section TOML `[logs]`), `crates/ma-engine/src/engine.rs` (espace de travail à l'ouverture), `crates/ma-engine/src/api/syntax.rs`, `crates/ma-engine/src/syntax.rs`, `crates/ma-engine/tests/session.rs`, `crates/ma-engine/tests/syntax.rs`, `contract/engine-api.ts` (régénéré), `contract/recordings/*.json` (régénérés)

**Exigences :** SET.LOG.01 (côté moteur).

**Interfaces:**
- Produces (contrat, ajouts) :
```rust
pub struct LogSettings { pub work_dir: Option<String> /* None : dossier par défaut */, pub export_format: ExportFormat /* défaut Csv */ }
// Settings : #[serde(default)] #[ts(optional = nullable)] pub logs: Option<LogSettings>   ⇒ TS « logs?: LogSettings | null »
// ActiveParamView : pub offset_known: bool   (faux : offset illisible, `offset` vaut 0)
```
- Règle : `logs.work_dir` s'applique à la **prochaine** ouverture (`Workspace::open` de ce dossier, messages de nettoyage au journal du cycle de vie) ; l'ancien dossier ne reçoit plus rien ; dossier inutilisable ⇒ session `failed` avec `ApiError::Workspace`. `set_settings` ne touche pas au système de fichiers (règle des 100 ms).

- [ ] **Step 1: Write the failing tests**

```rust
#[test] #[covers("SET.LOG.01")] fn work_dir_setting_applies_to_the_next_open_only() {
    // dossiers A (défaut) et B ; set_settings(logs.work_dir = B) pendant une session ouverte dans A :
    // A garde la base courante ; fermeture puis open ⇒ base créée sous B, A ne reçoit aucun nouveau fichier
}
#[test] fn unusable_work_dir_fails_the_open_with_a_workspace_error() { /* B = fichier ordinaire ⇒ Event session failed, error.type == "workspace" */ }
#[test] fn logs_section_round_trips_and_is_optional() { /* settings.toml sans [logs] ⇒ logs None ; Some ⇒ relu égal */ }
#[test] fn unreadable_param_set_offset_degrades_to_unknown() { /* crochet de lecture en échec ⇒ syntax_frame Ready, offset_known false, offset 0, arbres présents */ }
```

- [ ] **Step 2: Run** — `cargo nextest run -p ma-engine` — Expected: FAIL.
- [ ] **Step 3: Implement** ; puis `MA_BLESS=1 cargo nextest run -p ma-engine contract` (ne touche pas `v1-names.txt`), `cargo xtask mock record`.
- [ ] **Step 4: Run** — `cargo nextest run -p ma-engine && cargo xtask mock record --check && git diff --exit-code contract/v1-names.txt` — Expected: PASS, `contract_only_grows` vert, `v1-names.txt` inchangé.
- [ ] **Step 5: Commit** — `feat(ma-engine): contrat v1 étendu (réglages des journaux, offset inconnu d'un jeu) ; enregistrements régénérés`

---

### Task 9: Moteur : causes des échecs et annulation

**Files:**
- Modify: `crates/ma-store/src/workspace.rs` (`CleanupReport`), `crates/ma-engine/src/lifecycle.rs`, `crates/ma-engine/src/search.rs`, `crates/ma-engine/src/messages.rs`, `crates/ma-engine/src/sched.rs` (fin `Cancelled`), `locales/{fr,en}/engine.ftl`, tests des crates touchées

**Exigences :** aucune directement (reports de 05 : spec §3.8).

**Interfaces:**
- Produces : `CleanupReport { removed, kept_live, refused: Vec<PathBuf>, unreadable: Vec<PathBuf>, failed: Vec<PathBuf>, messages }` (`refused` : accès refusé ; `unreadable` : dossier ou entrée illisible ; `failed` : suppression en échec) ; messages `lifecycle-cleanup-refused { $count }`, `lifecycle-cleanup-unreadable { $count }`, `lifecycle-cleanup-failed { $count }` (existant) ; `lifecycle-search-rebuild-failed { $cause }` (`cause` : texte `ParamValue::Text`, l'un de `io`, `store`, `cancelled`, `internal`, rendu par un sélecteur Fluent) ; `syn-trailing-bits` reformulé (« valeur lue ou octets restants : { $value } ») ; règle : une tâche dont l'annulation a été demandée finit `Cancelled`, même si une erreur de lecture (`truncated`, `modified`) suit.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn cleanup_report_distinguishes_refused_unreadable_and_failed() { /* ma-store : dossier 000, entrée illisible, fichier non supprimable */ }
#[test] fn cleanup_messages_name_their_cause() { /* ma-engine : trois messages distincts au journal */ }
#[test] fn search_rebuild_failure_carries_its_cause() { /* RebuildHook en échec io ⇒ params contient ("cause", Text("io")) */ }
#[test] fn read_error_after_cancel_ends_cancelled() { /* cancel_job puis fichier tronqué (crochet) ⇒ JobState::Cancelled */ }
// catalog_is_complete (existant) vérifie les nouvelles clés et variables FR/EN
```

- [ ] **Step 2: Run** — `cargo nextest run -p ma-store -p ma-engine` — Expected: FAIL.
- [ ] **Step 3: Implement** ; régénérer les enregistrements si un message du scénario change (`cargo xtask mock record`).
- [ ] **Step 4: Run** — `cargo nextest run -p ma-store -p ma-engine && cargo xtask mock record --check` — Expected: PASS.
- [ ] **Step 5: Commit** — `fix(ma-engine, ma-store): causes des échecs de nettoyage et de reconstruction de la recherche ; annulation qui finit Cancelled`

---

### Task 10: Corpus pour l'interface et critères rapportés au corpus

**Files:**
- Modify: `corpus/manifest.toml` (`tr_flood`, `mpeg2_576i_open`), `xtask/src/corpus.rs`, `xtask/src/inject.rs` (si une opération manque), `requirements/mvp/{rapport,navigation,donnees,structure,interface,transport}.yaml` (notes datées), `docs/05-feuille-de-route-mvp.md` (réinscriptions)

**Exigences :** RPT.TABLE.01, RPT.FILTER.01, RPT.GROUP.01, NAV.BAR.01, NAV.BAR.02, NAV.THUMB.03, DATA.TS.01, DATA.SEQ.01, DATA.PIC.01, NAV.BTN.01, STRUCT.TREE.01, STRUCT.TREE.07, UI.WELCOME.01, NAV.MODE.01, IMG.GRID.01 (critères réécrits ; tests dans les tâches des composants).

**Interfaces:**
- Produces (corpus) : `tr_flood` (dérivé d'un TS du corpus, défaut de continuité injecté tous les *k* paquets sur chaque PID ES ; au moins 100 000 messages avec `report.mute_after = 0` ; moins de 200 Mo ; attendus inscrits au manifeste) ; `mpeg2_576i_open` (`mpeg2video` sans `+cgop`, B = 2 : GOP ouverts ; attendu : des images I non RAP « fermées »).
- Réécritures (note `# 2026-12-13 (M6a) : critère rapporté au corpus, à valider à la revue` au-dessus de l'`acceptance`, texte ancien gardé en commentaire) :
  - RPT.TABLE.01 : messages de `tr_cc` (nombre du manifeste), six colonnes, « — » pour les messages globaux ; RPT.FILTER.01 : compteur des erreurs de `tr_cc` ⇒ seules ces erreurs ; recherche « PCR » sur `tr_pcr` ; RPT.GROUP.01, NAV.BAR.01, STRUCT.TREE.07 : erreurs 1.4 de `tr_cc` (PID et nombre du manifeste) ;
  - NAV.BAR.02 : « pendant l'indexation, la part non indexée (1 − `bytes_done`/`bytes_total`) est hachurée et non cliquable » ;
  - NAV.THUMB.03, DATA.TS.01, DATA.SEQ.01 (HEVC Main 10, 1280×720, 50 i/s, 100 images), DATA.PIC.01, NAV.BTN.01 (image de départ prise dans le GOP de 50 de `ts_ref`), STRUCT.TREE.01 (PID réels de `ts_ref` relevés par `structure`) : valeurs de `ts_ref` ;
  - UI.WELCOME.01 : « indicateur d'index en cache » remplacé par « un fichier récent disparu ou modifié (taille, date) est signalé » ; le dépôt d'un fichier reste au critère et passe en M6b ;
  - NAV.MODE.01 : cas MPEG-2 à GOP ouvert sur `mpeg2_576i_open` ;
  - IMG.GRID.01 : niveau `ui` sur un flux de conformité à tiles et tranches (`TILES_B`, corpus public) ; un fichier généré « 4 slices × 2 tiles » n'est pas possible avec les encodeurs du dépôt (x265 sans tiles) : réinscrit dans 05 avec la raison.

- [ ] **Step 1: Write the failing tests** — `xtask` : `tr_flood_is_in_the_manifest_with_expected_counts`, `mpeg2_open_gop_file_has_open_gops` (relit les en-têtes de GOP : `closed_gop = 0` sur au moins un GOP) ; `requirements::load` (existant) valide les YAML.
- [ ] **Step 2: Run** — `cargo nextest run -p xtask corpus` — Expected: FAIL.
- [ ] **Step 3: Implement** ; `cargo xtask corpus gen`.
- [ ] **Step 4: Run** — `cargo nextest run -p xtask && cargo xtask trace` — Expected: PASS ; les deux fichiers présents dans `$MA_CORPUS_DIR`.
- [ ] **Step 5: Commit** — `feat(corpus): tr_flood et MPEG-2 à GOP ouvert ; critères d'acceptation de l'interface rapportés au corpus (à valider à la revue)`

---

### Task 11: Coque : `AppShell`, `TitleBar`, `Led`, `Tooltip`, panneaux, onglets, thème, états

**Files:**
- Create: `app/src/components/{AppShell,TitleBar,Led,Tooltip,Tabs,ErrorDialog,EmptyState}/…`, `app/src/hooks/useShortcuts.ts`, `app/src/theme.ts`, `app/src/theme.test.ts`, `app/tests/mock/shell.spec.ts`, `app/tests/bridge/shell.spec.ts`
- Maquettes : `Main.dc.html`, `TitleBar.dc.html`, `Led.dc.html`, `Systeme.dc.html`, `Etats.dc.html`, `Portable.dc.html`

**Exigences :** UI.LAYOUT.01, UI.LAYOUT.02, UI.LAYOUT.03, UI.TABS.01, UI.STATE.01, UI.TOOLTIP.01, UI.THEME.01, UI.ERR.01, UI.A11Y.01.

**Interfaces:**
- Consumes : `useApp`, `useT`, `errorMessage`, `UiPrefs.layout/hidden`.
- Produces :
```ts
export type LedState = "ok" | "warn" | "err" | "info" | "run" | "off";
export function Led(p: { state: LedState; size?: number; label: string }): JSX.Element;      // forme + couleur (var(--ok)…), role="img", aria-label
export function Tooltip(p: { content: string; shortcut?: string; children: ReactElement }): JSX.Element;  // texte + raccourci rappelé
export interface TabSpec { id: "video" | "syntax" | "transport" | "bitrate" | (string & {}); labelId: string; available: boolean }
export function tabsFor(selection: { kind: "video" | "audio" | "data" | "program" | "ts" | null }): TabSpec[];   // extensible
export interface Shortcut { keys: string; run(): void; enabled?: () => boolean }
export function useShortcuts(list: Shortcut[]): void;          // inactifs si le focus est dans un champ de saisie
export function AppShell(): JSX.Element;    // emplacements : structure, onglets + vue, données, vignettes, rapport, barre d'état
export function ErrorDialog(p: { error: EngineFailure | TransportFailure; onClose(): void }): JSX.Element;
export function applyTheme(theme: Theme, followsSystem: boolean, media: MediaQueryList): void;   // data-theme sur <html>
export function contrast(fg: string, bg: string): number;      // tests
```
- Raccourcis : Ctrl+1/2/3 masquent ou réaffichent structure / données / rapport ; Alt+1…4 activent les onglets ; séparateurs de 1 px (`react-resizable-panels`, disposition dans `UiPrefs.layout`). En 1366 × 768 : panneaux latéraux repliés par défaut (maquette Portable).

- [ ] **Step 1: Write the failing tests**

```ts
test("led renders six distinct shapes", () => { covers("UI.STATE.01"); /* six SVG de chemins différents ; aucun ne dépend de la seule couleur (fill retiré ⇒ formes toujours distinctes) */ });
test("hiding and showing a panel restores its size", () => { covers("UI.LAYOUT.02"); /* Ctrl+2 deux fois ⇒ même taille ; prefs relues après remontage */ });
test("tabs follow the selected stream and alt+2 opens syntax", () => { covers("UI.TABS.01"); /* audio ⇒ transport et débits seuls ; vidéo + Alt+2 ⇒ onglet syntax actif ; un onglet ajouté par TabSpec s'affiche */ });
test("theme text and background pairs reach 4.5 to 1", () => { covers("UI.THEME.01");
  /* tokens.css lu : text, text-2, text-3 sur bg-0…bg-3 et bg-field, text et text-2 sur bg-selected, deux thèmes ; text-disabled exclu (WCAG 1.4.3) */ });
test("error states show no stack trace or system code", () => { covers("UI.ERR.01"); /* chaque état d'Etats.dc.html sur fixture synthétique ; texte sans « Error: », « at  », « errno », « os error » */ });
// tests/mock/shell.spec.ts
test("main layout places the panels like the mockup", async ({ page }) => { covers("UI.LAYOUT.01"); /* boîtes : structure à gauche, vue au centre, données à droite, vignettes au-dessus du rapport, barre d'état en bas */ });
test("shell fits 1366 by 768 without horizontal scroll", async ({ page }) => { covers("UI.LAYOUT.03"); /* scrollWidth <= clientWidth (7 vignettes : Tâche 12) */ });
test("tab order reaches menus toolbar panels and thumbnails with a visible focus ring", async ({ page }) => { covers("UI.A11Y.01"); /* Tab successifs ; outline-style solid, 2px, couleur de --focus */ });
test("every interactive element of the shell has a tooltip", async ({ page }) => { covers("UI.TOOLTIP.01"); });
```
Test `theme.test.ts` si une paire échoue : ne pas modifier `tokens.css` ; noter l'écart (ex. `text-3` sur `bg-selected` en sombre : 4,49) dans `docs/12-revue-m6a.md` et n'employer que `text`/`text-2` sur une ligne sélectionnée.

- [ ] **Step 2: Run** — `cd app && npx vitest run src/components src/theme.test.ts` — Expected: FAIL.
- [ ] **Step 3: Implement** d'après les maquettes.
- [ ] **Step 4: Run** — `cargo xtask ui check && cd app && npx playwright test --project=bridge tests/bridge/shell.spec.ts` — Expected: PASS.
- [ ] **Step 5: Commit** — `feat(app): coque (panneaux, onglets, LED, infobulles, thème, états d'erreur)`

---

### Task 12: `ThumbnailBar`, barre de position et navigation clavier

**Files:**
- Create: `app/src/components/ThumbnailBar/…`, `app/src/components/PositionBar/…`, `app/src/components/GotoField/…`, `app/tests/bridge/navigation.spec.ts`
- Maquettes : `Thumbnails.dc.html`, `Indexation.dc.html`, `Etats.dc.html` (zone corrompue)

**Exigences :** NAV.THUMB.01, NAV.THUMB.02, NAV.THUMB.03, NAV.BTN.01, NAV.GOTO.01, NAV.MODE.01, NAV.BAR.01, NAV.BAR.02, NAV.KEY.01, NAV.ERR.01, NAV.ORACLE.04, UI.SYNC.01.

**Interfaces:**
- Consumes : `frames_window`, `nav_targets`, `goto_frame`, `request_thumbnails`, `frame_pixels` (vignettes), `report_target`, `report_counts`, `IndexInfo` ; `useApp(s => s.current)`, `setCurrent`.
- Produces : `export function thumbnailCount(widthPx: number): number` (largeur de vignette + écart de la maquette ; 1920 ⇒ 11, 1366 ⇒ ≥ 7) ; `export function positionToFrame(x: number, width: number, indexedFraction: number, total: number): number | null` (`null` dans la partie hachurée) ; `NavMode` du contrat (`all` / `rap` / `i`) en état local de la barre.
- Raccourcis : ←/→, Ctrl+←/→ (I préc./suiv.), Début/Fin, Ctrl+G, F8 / Maj+F8 (erreur suiv./préc. : `report_target`) ; infobulle de chaque bouton avec son raccourci. Badges I/IDR `--type-i`, P `--type-p`, B `--type-b`. Infobulle de vignette : offset du paquet, numéro de paquet, PTS du flux (`FrameItem.pts`, jamais l'instant de l'index).

- [ ] **Step 1: Write the failing tests**

```ts
test("thumbnail count fits the window width", () => { covers("NAV.THUMB.01"); expect(thumbnailCount(1920)).toBe(11); expect(thumbnailCount(1366)).toBeGreaterThanOrEqual(7); });
test("thumbnail badge colors follow the picture type", () => { covers("NAV.THUMB.01"); });
test("idr thumbnail lists its parameter sets", () => { covers("NAV.THUMB.02"); /* param_sets VPS SPS PPS SEI ⇒ 4 étiquettes */ });
test("thumbnail tooltip shows stream pts never the index instant", …);   // fixture : index ≠ pts du flux ⇒ seul pts du flux affiché
test("unindexed part of the position bar is hatched and not clickable", () => { covers("NAV.BAR.02"); /* bytes_done/bytes_total = 0,64 ⇒ 36 % hachurés ; clic dedans ⇒ aucun goto */ });
test("shortcuts do the same as buttons and are inactive in inputs", () => { covers("NAV.KEY.01"); });
test("goto refuses out of range and non numeric input", () => { covers("NAV.GOTO.01"); /* message, image inchangée */ });
test("undecodable frames are marked in the thumbnails", () => { covers("NAV.ORACLE.04"); });
// tests/bridge/navigation.spec.ts
test("thumbnail indexes and tooltip match ts_ref", …);                       covers("NAV.THUMB.01", "NAV.THUMB.03")
test("next and previous i frame and first last buttons on ts_ref", …);       covers("NAV.BTN.01")
test("rap and i modes filter thumbnails and stepping", …);                   covers("NAV.MODE.01")   // ts_ref et mpeg2_576i_open
test("goto 50 shows presentation frame 50 in every view", …);                covers("NAV.GOTO.01", "UI.SYNC.01")
test("error markers of tr_cc lead to their frames", …);                      covers("NAV.BAR.01")
test("f8 from frame 0 of tr_cc reaches the first 1.4 error", …);             covers("NAV.ERR.01")
test("cut file marks frames before the first rap as undecodable", …);        covers("NAV.ORACLE.04")  // hevc_720p_cut
```

- [ ] **Step 2–4:** Run `cd app && npx vitest run src/components/ThumbnailBar src/components/PositionBar` (FAIL), implement, run la vérification des conventions (PASS).
- [ ] **Step 5: Commit** — `feat(app): vignettes, barre de position, Aller à, modes RAP/I et raccourcis de navigation`

---

### Task 13: `DataPanel`

**Files:**
- Create: `app/src/components/DataPanel/…`, `app/tests/bridge/data.spec.ts`
- Maquette : `DataPanel.dc.html`

**Exigences :** DATA.SEQ.01, DATA.PIC.01, DATA.TS.01, DATA.UI.01, DATA.UI.02, DATA.ALIGN.01.

**Interfaces:**
- Consumes : `frame_data`, `seq_stats`, `alignment` (`useEngineQuery`, `refreshOn` : changement d'image) ; `navigator.clipboard`.
- Produces : `export function KeyValue(p: { keyId: string; tipId: string; value: string; mono?: boolean; copyable?: boolean }): JSX.Element` (repris par Syntaxe et Transport) ; `export function aspectLabel(kind: "sar" | "dar", r: RatioView): string` (« SAR 1:1 », « DAR 16:9 ») ; `export function alignLabel(s: AlignStatusName, t): string` (`near_discontinuity` ⇒ « jusqu'à N unités »).

- [ ] **Step 1: Write the failing tests**

```ts
test("copy icon puts the value in the clipboard and every key has a tooltip in both languages", () => { covers("DATA.UI.01"); });
test("prediction statistics are announced as coming soon without numbers", () => { covers("DATA.UI.02"); });
test("aspect ratios are labelled sar and dar", …);
test("near discontinuity alignment reads up to n units", …);
test("frame data shows stream pts never the index instant", …);
// tests/bridge/data.spec.ts
test("sequence data of ts_ref", …);            covers("DATA.SEQ.01")   // HEVC Main 10, 1280×720, 50 i/s… (critère réécrit, Tâche 10)
test("picture data changes with the current frame", …); covers("DATA.PIC.01")
test("transport data of ten ts_ref frames", …); covers("DATA.TS.01")  // valeurs relues par frames_window (pas d'oracle externe dans le navigateur)
test("other tracks aligned on the frame in ts_tracks", …); covers("DATA.ALIGN.01")
```

- [ ] **Step 2–4:** FAIL, implement, PASS (vérification des conventions).
- [ ] **Step 5: Commit** — `feat(app): panneau Données (séquence, image, transport, alignement, copie)`

---

### Task 14: `VideoView` et rendu WebGL2

**Files:**
- Create: `app/src/video/gl.ts`, `app/src/video/pixels.ts`, `app/src/video/pixels.test.ts`, `app/src/components/VideoView/…`, `app/tests/mock/harness/gl.html`, `app/tests/mock/harness/gl.ts`, `app/tests/mock/video-gl.spec.ts`, `app/tests/bridge/video.spec.ts`
- Reprend : `tools/transport-bench/src/gl.ts` (shaders, 4 layouts) ; maquettes `VideoView.dc.html`, `Etats.dc.html`

**Exigences :** IMG.ZOOM.01, IMG.YUV.01, IMG.GRID.01, IMG.OVL.01, IMG.PIX.01, IMG.STATE.01, NAV.ORACLE.04.

**Interfaces:**
- Consumes : `request_frame` (région, `out_width`/`out_height`), événement `frame` (`FrameOutcome`), `wait_frame`, `frame_pixels` (`EngineClient.bytes`), `frame_data` (grilles), `nav_targets` (prochaine I décodable).
- Produces :
```ts
export interface Planes { descriptor: FrameDescriptor; bytes: ArrayBuffer }
export interface ViewOptions { zoom: "fit" | 50 | 100 | 200 | 400; show: { y: boolean; u: boolean; v: boolean } }
export interface FrameRenderer { draw(p: Planes, o: ViewOptions, target: { width: number; height: number }): void; dispose(): void }
export function createGlRenderer(canvas: HTMLCanvasElement): FrameRenderer;   // nearest, BT.709 plage limitée, Y masqué ⇒ médiane, U/V masqués ⇒ gris
export function sampleAt(p: Planes, x: number, y: number): { y: number; u: number; v: number }; // coordonnées de l'image source
export function screenToSource(px: number, py: number, d: FrameDescriptor, drawn: { x: number; y: number; scale: number }): { x: number; y: number } | null;
```
- Règle (report `Viewport::normalized`) : le tracé et la conversion d'écran à source utilisent `descriptor.region`, `out_width`, `out_height` rendus, jamais la région demandée. Image suivante en chargement : l'image précédente reste affichée. Mode de décodage (`decodeMode`) affiché en badge.

- [ ] **Step 1: Write the failing tests**

```ts
// pixels.test.ts
test("sample reads planar 10 bit and nv12 values", …);
test("cursor mapping uses the rendered region not the requested one", …);
// VideoView.test.tsx (FrameRenderer simulé)
test("zoom offers fit 50 100 200 400", () => { covers("IMG.ZOOM.01"); });
test("future overlays are visible disabled with their tooltip", () => { covers("IMG.OVL.01"); });
test("loading keeps the previous image and undecodable offers the next i frame", () => { covers("IMG.STATE.01"); });
test("truncated file keeps the previous image and shows a plain message", …);   // ApiError io truncated / modified
test("grid shows four slices and eight tiles with adjustable opacity", () => { covers("IMG.GRID.01"); /* fixture synthétique de grille */ });
// tests/mock/video-gl.spec.ts (page harness, mire synthétique, Chromium WebGL2)
test("at 400 percent one source pixel covers 4 by 4 screen pixels", …); covers("IMG.ZOOM.01")
test("hiding u and v shows the luma in grey and hiding y shows the median", …); covers("IMG.YUV.01")
test("hover on pixel 0 0 shows its yuv values", …); covers("IMG.PIX.01")
// tests/bridge/video.spec.ts
test("first frame of ts_ref is drawn and the decode mode is shown", …);
test("undecodable frame of hevc_720p_cut leads to the next decodable i frame", …); covers("NAV.ORACLE.04", "IMG.STATE.01")
test("grid of a tiles conformance stream", …); covers("IMG.GRID.01")   // TILES_B si $MA_CORPUS_PUBLIC le contient ; sinon échec « corpus public absent : cargo xtask corpus fetch --only TILES_B »
test("file truncated during navigation keeps the session usable", …);   // copie de ts_ref dans le dossier du worker, tronquée pendant le test
```

- [ ] **Step 2–4:** FAIL, implement, PASS (vérification des conventions).
- [ ] **Step 5: Commit** — `feat(app): vue Vidéo en WebGL2 (zoom au plus proche, Y/U/V, valeurs, grilles, états)`

---

### Task 15: `ReportTable`

**Files:**
- Create: `app/src/components/ReportTable/…`, `app/src/components/ExportDialog/…`, `app/tests/bridge/report.spec.ts`
- Maquette : `Report.dc.html`

**Exigences :** RPT.TABLE.01, RPT.FILTER.01, RPT.GROUP.01, RPT.NAV.01, RPT.SCALE.01, RPT.EXPORT.01.

**Interfaces:**
- Consumes : `report_page` (par rang, `limit ≤ MAX_PAGE`), `report_counts` (et l'événement), `report_groups` (`MAX_GROUPS`, `truncated`), `report_of_frame`, `report_target`, `export_report` + tâche `export`, `settings.logs.export_format` (Tâche 8), `Host.complete`.
- Produces : `export function pagesFor(firstRow: number, lastRow: number): { from: number; limit: number }[]` (pages de `MAX_PAGE` alignées) ; `ExportDialog` : saisie du chemin (autocomplétion `Host.complete`), format CSV / texte, progression et annulation (`cancel_job`).
- Liste virtualisée (`@tanstack/react-virtual`, hauteur de ligne `--row-h`) ; la description d'un message se rend à l'affichage par `useMsg` (change avec la langue sans nouvelle requête). Les pages demandées pendant un défilement rapide sont abandonnées (`useEngineQuery`) : seule la dernière s'applique.

- [ ] **Step 1: Write the failing tests**

```ts
test("five million rows keep the dom bounded and the last row reachable", () => { covers("RPT.SCALE.01");
  /* FakeTransport synthétique : counts.total = 5_000_000 ; lignes du DOM < 100 ; défilement à la fin ⇒ report_page {from: rang 4_999_500…} ; dernière ligne rendue */ });
test("fast scroll applies only the last page", …);
test("report page from a closed session is never shown", …);
test("descriptions switch language without a new request", …);
test("grouping can be turned off", () => { covers("RPT.GROUP.01"); });
// tests/bridge/report.spec.ts
test("tr_cc messages fill the six columns", …);                         covers("RPT.TABLE.01")
test("error counter and pcr search filter the report", …);              covers("RPT.FILTER.01")   // tr_cc, tr_pcr
test("repeated continuity errors form an expandable group", …);         covers("RPT.GROUP.01")
test("double click on the first 1.4 error of tr_cc syncs every view", …); covers("RPT.NAV.01")
test("csv export keeps decimal points and text export follows the language", …); covers("RPT.EXPORT.01")
test("tr_flood report scrolls to its last message", …);                 covers("RPT.SCALE.01")   // mute_after = 0
```

- [ ] **Step 2–4:** FAIL, implement, PASS. Si la page du rapport paraît lente sur `tr_flood` à travers le pont (report `frame_at`), le noter dans `docs/12-revue-m6a.md` sans mesurer.
- [ ] **Step 5: Commit** — `feat(app): rapport virtualisé (filtres, recherche, groupes, navigation, export)`

---

### Task 16: `StructureTree`

**Files:**
- Create: `app/src/components/StructureTree/…`, `app/src/format/pid.ts`, `app/tests/bridge/structure.spec.ts`, `app/tests/mock/structure.spec.ts`
- Maquette : `StructureTree.dc.html`

**Exigences :** STRUCT.TREE.01, STRUCT.TREE.02, STRUCT.TREE.04, STRUCT.TREE.06, STRUCT.TREE.07, STRUCT.TREE.08, SET.DISPLAY.01 (PID en hexadécimal).

**Interfaces:**
- Consumes : `structure` (rechargée quand `generation` change, égalité seulement), `select_video`, `report_counts`, `selectStream`, `settings.ui.hex_uppercase`.
- Produces : `export function formatPid(pid: number, upper: boolean): string` (« 0x01F4 ») ; rail d'icônes replié (sélection d'un flux au clic).
- Une recherche plein texte active dans le rapport affiche sous l'arbre une mention « l'état des nœuds ignore la recherche » (report 05). Un PID hors programme reste rangé où le moteur le met ; capture notée pour la revue.

- [ ] **Step 1: Write the failing tests**

```ts
test("collapsed tree becomes a rail and an icon selects its stream", () => { covers("STRUCT.TREE.08"); });
test("aggregated state note appears while a text search is active", …);
test("structure is reloaded only when the generation differs", …);
test("hex option applies to tree pids", () => { covers("SET.DISPLAY.01"); });
// tests/mock/structure.spec.ts (enregistrement ts_ref)
test("recorded ts_ref structure shows its programme and streams", …);
// tests/bridge/structure.spec.ts
test("ts_ref tree has exactly its nodes and pids", …);          covers("STRUCT.TREE.01")
test("pcr carrier is badged on video and on a dedicated pid", …); covers("STRUCT.TREE.02")   // ts_ref, ts_pcr_pid
test("unsupported streams are greyed as not analysed", …);      covers("STRUCT.TREE.04")   // ts_unsupported
test("first video is selected and frame 0 shown on open", …);   covers("STRUCT.TREE.06")
test("continuity errors light the stream programme and ts leds", …); covers("STRUCT.TREE.07")  // tr_cc ; flux sans message ⇒ LED OK
```

- [ ] **Step 2–4:** FAIL, implement, PASS.
- [ ] **Step 5: Commit** — `feat(app): arbre de structure (PID, PCR, états agrégés, rail replié)`

---

### Task 17: `SyntaxView`

**Files:**
- Create: `app/src/components/SyntaxView/…`, `app/src/components/HexView/…`, `app/src/syntax/bits.ts`, `app/src/syntax/bits.test.ts`, `app/tests/bridge/syntax.spec.ts`
- Maquettes : `SyntaxView.dc.html`, `Syntaxe.dc.html`

**Exigences :** SYN.TREE.01, SYN.TREE.02, SYN.VIEW.01, SYN.VIEW.02, SYN.VIEW.03, SYN.ERR.01, I18N.TERMS.01.

**Interfaces:**
- Consumes : `syntax_frame` (puis `syntax_bytes`, qui exige un `syntax_frame` préalable de la même image), `ActiveParamView.offset_known` (Tâche 8), `UnitTreeView.capped`, `emulation`, `SyntaxFrame.omitted`, `start_analysis` (contrôle de syntaxe à la demande).
- Produces :
```ts
export function streamByteOf(bitOffset: number, emulation: number[]): number;          // octet du flux qui porte le bit (octets d'émulation comptés)
export function bitsInByte(bitOffset: number, bitLen: number, byte: number, emulation: number[]): number[]; // bits marqués dans l'octet
export function firstNodeStartingIn(byte: number, nodes: SyntaxNodeView[], emulation: number[]): number | null;
```
- Affichage : unités omises (« N unités non détaillées »), arbre borné (feuilles `not_detailed_data` en italique avec infobulle), deux fautes sur le même bit listées toutes deux dans l'infobulle, offset inconnu « — » avec infobulle, `syn-trailing-bits` par son message reformulé (Tâche 9), noms `nal_unit_type` H.264 tels quels. Arbres virtualisés ; bascule déc/hex.

- [ ] **Step 1: Write the failing tests**

```ts
test("a 3 bit element marks exactly its byte and bits", () => { covers("SYN.VIEW.03"); /* avec et sans octet d'émulation */ });
test("clicking a byte selects the first element starting in it", () => { covers("SYN.VIEW.03"); });
test("decimal hex switch converts values and keeps interpretations", () => { covers("SYN.VIEW.01"); });
test("search highlights pic_order_cnt_lsb and expands its parents", () => { covers("SYN.VIEW.02"); });
test("omitted units capped trees and unknown offsets are shown", …);
test("two faults on the same bit are both listed", …);
test("syntax element names stay untranslated in french", () => { covers("I18N.TERMS.01"); });
// tests/bridge/syntax.spec.ts
test("hevc frame shows vps sps pps of its first slice and every nal in order", …); covers("SYN.TREE.01")  // ts_ref
test("h264 sps columns and rbsp length sum", …);                 covers("SYN.TREE.02")   // es_h264 : profile_idc 100 « High », longueur 8, offset 8
test("reserved sps value is red with its rule and a syntax message", …); covers("SYN.ERR.01")   // syn_sps_reserved
```

- [ ] **Step 2–4:** FAIL, implement, PASS.
- [ ] **Step 5: Commit** — `feat(app): vue Syntaxe (deux arbres, déc/hex, recherche, vue hexadécimale synchronisée)`

---

### Task 18: `TransportView` et proposition des analyses

**Files:**
- Create: `app/src/components/TransportView/…`, `app/src/components/AnalysisBanner/…`, `app/tests/bridge/transport.spec.ts`
- Maquettes : `TransportView.dc.html`, `Transport.dc.html`

**Exigences :** TS.TR.VIEW.01, TS.TR.PARTIAL.01.

**Interfaces:**
- Consumes : `tr_dashboard`, `tr_histogram` (`HIST_BUCKETS`), `pcr_info`, `analyses`, `start_analysis`, événements `job` (progression) et `analysis_available`.
- Produces : `AnalysisBanner` : à l'arrivée de `analysis_available` (décodage logiciel, option C), propose « Lancer » (`start_analysis` avec les genres reçus) ou « Plus tard » ; jamais de lancement implicite. Le tableau de bord se recharge à chaque événement de progression de la tâche `transport` (pas de minuterie) et montre la progression et l'état partiel.

- [ ] **Step 1: Write the failing tests**

```ts
test("dashboard reloads on each transport progress event and shows partial state", () => { covers("TS.TR.PARTIAL.01"); /* 3 événements job running ⇒ 3 tr_dashboard ; état partiel affiché */ });
test("analysis banner proposes the received kinds and launches only on demand", …);
test("indicator names stay untranslated", …);   // Continuity_count_error
// tests/bridge/transport.spec.ts
test("tr_cc shows 1.4 in error with its count and first occurrence frame", …); covers("TS.TR.VIEW.01")
test("tr_pcr shows 2.4 as a warning with its count", …);                       covers("TS.TR.VIEW.01")
test("software decoding proposes the analyses after indexing", …);             // hw_decode off, launch on_demand
```

- [ ] **Step 2–4:** FAIL, implement, PASS.
- [ ] **Step 5: Commit** — `feat(app): onglet Transport (TR 101 290, histogrammes, partiel) et proposition des analyses`

---

### Task 19: `BitrateView`

**Files:**
- Create: `app/src/components/BitrateView/…`, `app/tests/bridge/bitrate.spec.ts`
- Modify: `docs/design/tokens.css` (séries du thème clair, relevées dans `BitrateView.dc.html`)
- Maquette : `BitrateView.dc.html`

**Exigences :** TS.BR.01, TS.BR.02, UI.SYNC.01.

**Interfaces:**
- Consumes : `bitrate_stats`, `bitrate_series` (`MAX_SERIES_POINTS`), `setCurrent`.
- Produces : `export function timeToFrame(t: number, series: BitrateSeries, frames: FramesWindow | number): number` (instant du graphe ⇒ image la plus proche, par les instants rendus par le moteur, sans calcul d'analyse) ; graphe empilé `uplot`, couleurs `--series-1…6`.

- [ ] **Step 1: Write the failing tests**

```ts
test("pid shares are shown as the engine gives them", …);   // aucune somme recalculée par l'interface
// tests/bridge/bitrate.spec.ts
test("ts_cbr25 mean video rate and shares", …);         covers("TS.BR.01")   // valeur affichée à ±1 % de 25 Mb/s ; parts = 100 %
test("ts_ref graph has one series per pid and a total, click at half goes to the median frame", …); covers("TS.BR.02", "UI.SYNC.01")
```

- [ ] **Step 2–4:** FAIL, implement, PASS.
- [ ] **Step 5: Commit** — `feat(app): onglet Débits (graphe empilé par PID, tableau, navigation par le temps)`

---

### Task 20: `StatusBar`

**Files:**
- Create: `app/src/components/StatusBar/…`, `app/src/components/LifecyclePanel/…`, `app/tests/bridge/status.spec.ts`
- Maquette : `StatusBar.dc.html`

**Exigences :** UI.STATUS.01, PERF.HW.01.

**Interfaces:**
- Consumes : `session`, `index`, `jobs`, `cancel_job`, `decodeMode`, événements `decode` (`DecodeNotice`, repli), `lifecycle`, `settings.ui.language`.
- Produces : fichier, taille (`formatBytes`), pourcentage d'indexation + « Annuler », mode de décodage (« matériel » / « logiciel » / « indisponible »), indicateur de connexion au pont (bouton « Reconnecter »), langue ; `LifecyclePanel` liste les messages du cycle de vie (nettoyage : refusé / illisible / en échec ; reconstruction de la recherche avec sa cause, Tâche 9) ; une tâche `cancelled` s'affiche « annulée », `failed` « en échec » avec `errorMessage`.

- [ ] **Step 1: Write the failing tests**

```ts
test("indexing shows percent and cancel then disappears", () => { covers("UI.STATUS.01"); });
test("gpu fallback switches to software keeps the frame and adds a message", () => { covers("PERF.HW.01"); /* fixture : DecodeNotice repli + decode_mode software ⇒ « logiciel », image demandée affichée */ });
test("lifecycle messages name cleanup and search rebuild causes", …);
test("bridge disconnection is shown with a reconnect button", …);
// tests/bridge/status.spec.ts
test("software decode is shown when hardware decoding is off", …); covers("PERF.HW.01")
test("indexing progress and cancel on ts_ref", …);                 covers("UI.STATUS.01")
```

- [ ] **Step 2–4:** FAIL, implement, PASS.
- [ ] **Step 5: Commit** — `feat(app): barre d'état (indexation, annulation, mode de décodage, journal, connexion)`

---

### Task 21: `WelcomeScreen` et ouverture d'un fichier

**Files:**
- Create: `app/src/components/WelcomeScreen/…`, `app/src/components/OpenDialog/…`, `app/src/components/FormatChoiceDialog/…`, `app/tests/bridge/open.spec.ts`, `app/tests/mock/welcome.spec.ts`
- Maquettes : `Accueil.dc.html`, `Etats.dc.html` (dialogues d'erreur)

**Exigences :** UI.WELCOME.01, STRUCT.OPEN.04, STRUCT.OPEN.05.

**Interfaces:**
- Consumes : `open`, `close`, événements `session` (`needs_format`, `failed` + `ApiError`), `set_settings` (`formats.extensions`), `Host.stat`, `Host.complete`, `UiPrefs.recent`.
- Produces : `OpenDialog` (saisie du chemin, autocomplétion, Entrée pour ouvrir) ; `FormatChoiceDialog` (état `needs_format` : choix TS / H.264 / HEVC / MPEG-2, case « toujours pour cette extension » ⇒ `formats.extensions`) ; liste des récents (taille, chemin, date ; « introuvable » ou « modifié » d'après `Host.stat`). Glisser-déposer : `Host.canDropFiles` faux en M6a ⇒ zone de dépôt absente (M6b).

- [ ] **Step 1: Write the failing tests**

```ts
test("recent files show size path date and flag missing or changed files", () => { covers("UI.WELCOME.01"); });
test("needs format dialog offers the four formats and can remember the extension", …);
test("open errors leave the application usable", …);
// tests/mock/welcome.spec.ts
test("welcome screen opens a recorded file by path", …);     // ?mock=ts_ref, chemin « ts_ref.ts »
// tests/bridge/open.spec.ts
test("text empty and unreadable files give explicit errors", …); covers("STRUCT.OPEN.04")   // fichiers fabriqués dans le dossier du worker (chmod 000)
test("an unknown extension asks for the format then opens directly", …); covers("STRUCT.OPEN.05")   // copie de ts_ref en .xyz, deux fois
```

- [ ] **Step 2–4:** FAIL, implement, PASS.
- [ ] **Step 5: Commit** — `feat(app): écran d'accueil, ouverture par chemin, choix du format, fichiers récents`

---

### Task 22: `SettingsDialog`

**Files:**
- Create: `app/src/components/SettingsDialog/…`, `app/src/settings/extensions.ts`, `app/src/settings/extensions.test.ts`, `app/tests/bridge/settings.spec.ts`, `app/tests/mock/settings.spec.ts`
- Maquette : `Reglages.dc.html`

**Exigences :** SET.PANEL.01, SET.DISPLAY.01, SET.VIDEO.01, SET.LOG.01, TS.TR.CFG.01, I18N.SWITCH.01.

**Interfaces:**
- Consumes : `settings`, `set_settings` (valeurs ramenées : messages `settings-clamped` affichés), `Settings.logs` (Tâche 8), bornes `JUMP_GOPS_MIN/MAX`, `MEAN_RATE_WINDOW_S_MIN/MAX`, `UiPrefs` (densité, thème « système »).
- Produces : sections Affichage, Journaux, TS / TR 101 290, Vidéo ; ouverture sur la section de l'onglet courant (`openSettings(section?: "display" | "logs" | "tr101290" | "video")`) ; « Tout cocher » par section ; `export function normalizeExtensions(input: { ext: string; format: FormatChoice }[]): { value: Record<string, FormatChoice>; errors: { ext: string; kind: "empty" | "collision" }[] }` (minuscules, sans point ; vide et collision refusés à la saisie, report 05). Section Journaux : dossier de travail (chemin, autocomplétion), sourdine, format d'export par défaut.

- [ ] **Step 1: Write the failing tests**

```ts
test("empty and colliding extensions are refused", …);           // « .TS » et « ts » ⇒ collision
test("check all toggles every indicator of the section", () => { covers("SET.PANEL.01"); });
test("theme change applies to the whole interface at once", () => { covers("SET.DISPLAY.01"); });
test("language switch re-renders labels and report descriptions", () => { covers("I18N.SWITCH.01"); });
// tests/mock/settings.spec.ts
test("settings open on the tr 101 290 section from the transport tab", …); covers("SET.PANEL.01")
// tests/bridge/settings.spec.ts
test("hardware decoding off shows software mode with correct frames", …); covers("SET.VIDEO.01")
test("new work dir receives the next file base and the old one nothing", …); covers("SET.LOG.01")   // dossiers du worker relus par Node
test("disabling 1.4 removes 1.4 errors at reanalysis only", …);  covers("TS.TR.CFG.01")   // tr_cc
test("hex option applies to the syntax view", …);                covers("SET.DISPLAY.01")
```

- [ ] **Step 2–4:** FAIL, implement, PASS.
- [ ] **Step 5: Commit** — `feat(app): fenêtre de réglages (affichage, journaux, TR 101 290, vidéo)`

---

### Task 23: Balayages de l'écran principal, statuts, documents et vérification finale

**Files:**
- Create: `app/tests/bridge/sweeps.spec.ts`, `docs/12-revue-m6a.md`
- Modify: `requirements/mvp/*.yaml` (statuts), `docs/05-feuille-de-route-mvp.md` (ligne M6 scindée en M6a / M6b ; point de passage n° 3 « revue de l'interface sur le vrai moteur » ; reports M6 traités barrés avec renvoi, reports M6b nommés), `BUILD.md` (Node 24, `cd app && npm ci`, `npx playwright install chromium`, `cargo xtask ui serve --release`, `cargo xtask ui check`, étapes UI de `cargo xtask ci`), `contract/README.md` (répartiteur, pont)

**Exigences :** I18N.LANG.01, I18N.PSEUDO.01, UI.TOOLTIP.01, UI.A11Y.01, UI.SYNC.01 (balayages) ; toutes (vérification).

**Interfaces:**
- Consumes : tout ce qui précède.

- [ ] **Step 1: Write the sweep tests** (`tests/bridge/sweeps.spec.ts`, fichier `tr_cc`)

```ts
test("english main screen shows no french text", …);            covers("I18N.LANG.01")   // locale en-US ; aucun mot d'une liste de contrôle FR
test("pseudo locale transforms every visible text without overflow", …); covers("I18N.PSEUDO.01")  // ?pseudo=1 ; chaque nœud texte contient ⟦ ; scrollWidth <= clientWidth par conteneur
test("every interactive element and data key of the main screen has a tooltip", …); covers("UI.TOOLTIP.01")
test("tab order covers the whole main screen with a visible focus", …); covers("UI.A11Y.01")
test("thumbnails report bitrate and goto move every view to the same frame", …); covers("UI.SYNC.01")
```

- [ ] **Step 2: Run** — `cd app && npx playwright test --project=bridge tests/bridge/sweeps.spec.ts` — Expected : FAIL d'abord sur chaque texte en dur, infobulle ou débordement restant ; corriger dans le composant concerné jusqu'à PASS.

- [ ] **Step 3: Statuts et documents** — règle P9 : `implemented` pour les exigences `[ui]` et `[unit, ui]` couvertes, sauf UI.WELCOME.01, RPT.SCALE.01, TS.TR.PARTIAL.01 (raison en note datée) ; `[ui, e2e]` restent `validated`. `docs/12-revue-m6a.md` : écarts aux maquettes (capture et raison), réécritures de critères (Tâche 10), reports de 05 tranchés (P10), PID hors programme, paires de contraste, questions ouvertes ci-dessous, commande de revue.

- [ ] **Step 4: Run the full CI** — `cargo xtask ci` — Expected : toutes les étapes vertes, dont `vitest`, `playwright mock`, `playwright bridge`, seuil de couverture (`ma-bridge` et `ma-engine` ≥ 90 %) et `traçabilité` (les 70 exigences `ui` ont un test qui passe au niveau `ui`, matrice `target/trace/matrix.md`) ; `cargo xtask mock record --check` vert ; `git diff main -- contract/v1-names.txt` vide ; `git ls-files | grep -i cma-1820` vide. Puis `cargo xtask ui serve --release`, ouvrir l'URL imprimée, ouvrir `ts_ref.ts` : l'écran principal s'affiche (vérification à la main, notée dans le registre).

- [ ] **Step 5: Commit** — `docs(m6a): balayages de l'écran principal, statuts des exigences, 05 et BUILD.md ; revue de l'interface sur le vrai moteur`

---

## Annexe A : couverture des exigences de niveau `ui`

| Exigence | Tâche(s) | | Exigence | Tâche(s) |
|---|---|---|---|---|
| DATA.SEQ.01 | 10, 13 | | NAV.MODE.01 | 10, 12 |
| DATA.PIC.01 | 10, 13 | | NAV.BAR.01 | 10, 12 |
| DATA.TS.01 | 10, 13 | | NAV.BAR.02 | 10, 12 |
| DATA.UI.01 | 13 | | NAV.KEY.01 | 12 |
| DATA.UI.02 | 13 | | NAV.ERR.01 | 12 |
| DATA.ALIGN.01 | 13 | | NAV.ORACLE.04 | 12, 14 |
| I18N.LANG.01 | 6, 23 | | PERF.HW.01 | 20 |
| I18N.SWITCH.01 | 6, 22 | | RPT.TABLE.01 | 10, 15 |
| I18N.PSEUDO.01 | 6, 23 | | RPT.FILTER.01 | 10, 15 |
| I18N.TERMS.01 | 6, 17 | | RPT.GROUP.01 | 10, 15 |
| I18N.FORMAT.01 | 6 | | RPT.NAV.01 | 15 |
| IMG.ZOOM.01 | 14 | | RPT.SCALE.01 | 10 (`tr_flood`), 15 |
| IMG.YUV.01 | 14 | | RPT.EXPORT.01 | 15 |
| IMG.GRID.01 | 10, 14 | | SET.PANEL.01 | 22 |
| IMG.OVL.01 | 14 | | SET.DISPLAY.01 | 16, 22 |
| IMG.PIX.01 | 14 | | SET.VIDEO.01 | 22 |
| IMG.STATE.01 | 14 | | SET.LOG.01 | 8, 22 |
| UI.LAYOUT.01 | 11 | | STRUCT.OPEN.04 | 21 |
| UI.LAYOUT.02 | 11 | | STRUCT.OPEN.05 | 21 |
| UI.LAYOUT.03 | 11, 12 | | STRUCT.TREE.01 | 10, 16 |
| UI.TABS.01 | 11 | | STRUCT.TREE.02 | 16 |
| UI.STATE.01 | 11 | | STRUCT.TREE.04 | 16 |
| UI.TOOLTIP.01 | 11, 23 | | STRUCT.TREE.06 | 7, 16 |
| UI.SYNC.01 | 7, 12, 19, 23 | | STRUCT.TREE.07 | 10, 16 |
| UI.WELCOME.01 | 10, 21 | | STRUCT.TREE.08 | 16 |
| UI.STATUS.01 | 20 | | SYN.TREE.01 | 17 |
| UI.THEME.01 | 1 (`unit`), 11 | | SYN.TREE.02 | 17 |
| UI.ERR.01 | 11 | | SYN.VIEW.01 | 17 |
| UI.A11Y.01 | 11, 23 | | SYN.VIEW.02 | 17 |
| NAV.THUMB.01 | 12 | | SYN.VIEW.03 | 17 |
| NAV.THUMB.02 | 12 | | SYN.ERR.01 | 17 |
| NAV.THUMB.03 | 10, 12 | | TS.TR.CFG.01 | 22 |
| NAV.BTN.01 | 10, 12 | | TS.TR.VIEW.01 | 18 |
| NAV.GOTO.01 | 12 | | TS.TR.PARTIAL.01 | 18 |
| | | | TS.BR.01 | 19 |
| | | | TS.BR.02 | 19 |

70 exigences, toutes rattachées. Reports de 05 (spec §3.8) : PTS du flux (12, 13), `omitted` / `capped` / deux fautes (17), `syn-trailing-bits` (9, 17), SAR/DAR (13), `nal_unit_type` (17), PID hors programme (16, 23), `AnalysisAvailable` (18), état agrégé et recherche (16), `generation` (7, 16), `near_discontinuity` (13), `Viewport::normalized` (14), `CleanupReport` / reconstruction / `Cancelled` (9, 20), extensions (22), offset inconnu (8, 17), `frame_at` (15), 4 slices × 8 tiles et MPEG-2 à GOP ouvert (10), RPT.TABLE.01 (10).

## Points tranchés par le contrôleur, à montrer à la revue (`docs/12-revue-m6a.md`)

1. **SET.LOG.01, « dossier des journaux »** : depuis M2b, il n'y a plus de journal persistant (base temporaire supprimée à la fermeture). Le plan ne porte que le dossier de travail, la sourdine et le format d'export par défaut ; les autres réglages de la section « Journaux » de la maquette sont montrés **désactivés** avec la mention « bientôt », et la reformulation de l'exigence est proposée au porteur à la revue (comme les réécritures de la Tâche 10).
2. **IMG.GRID.01, niveau `ui`** : le corpus public sert déjà au niveau `unit` (`TILES_A`, `TILES_B`, `corpus/public.toml`) ; le test du pont s'appuie donc sur `TILES_B` comme prévu. Corpus public absent ⇒ échec explicite qui cite la commande de téléchargement, comme pour le corpus généré.
3. **Contraste de `text-3` sur `bg-selected`** (thème sombre, 4,49:1) : la paire est évitée, `tokens.css` n'est pas modifié (décision de design laissée au porteur, notée dans `docs/12-revue-m6a.md`).
