# Fenêtre « Ouvrir un fichier » et molette des vignettes — plan d'implémentation

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal :** remplacer le dialogue de saisie de chemin par une fenêtre de navigation dans le disque
local, et faire défiler la barre des vignettes à la molette sans changer l'image courante.

**Architecture :** le pont `ma-bridge` gagne deux services d'hôte hors contrat (`/host/list`,
`/host/home`) ; l'interface `Host` de l'application les expose ; une fenêtre `FileBrowser`
(modèle pur testé à part + composant) remplace `OpenDialog` dans `openFlow`. La barre des
vignettes gagne un décalage de fenêtre (modèle pur `scroll.ts` + hook) remis à zéro à tout
changement d'image courante.

**Tech Stack :** Rust 2024 (axum, tokio), React 19, TypeScript 6, Vitest, Playwright, Fluent.

**Spec :** `docs/superpowers/specs/2026-12-15-ouverture-et-molette-design.md`

Branche : `feat/m6a-ouverture-et-molette` (déjà créée ; 1er commit ae5c020 : corpus déplacé dans
`corpus/generated` et `corpus/public` du dépôt).

## Global Constraints

- Contrat moteur (`contract/`, `engine-api.ts`, `v1-names.txt`) **inchangé** : les services
  d'hôte sont hors contrat, comme `/host/stat` et `/host/complete`.
- `/host/list` et `/host/home` passent par les mêmes contrôles que `/host/stat` : `Host`,
  `Origin`, jeton `x-ma-token` comparé en temps constant ; chemin relatif → 400.
- Aucune couleur en dur dans `app/src` (variables de thème). Catalogues FR et EN à parité (test
  existant), espaces insécables (U+202F / U+00A0) en français comme le reste du catalogue.
- Tout test qui écrit sur `console.error` échoue (`test/setup.ts`).
- Modales : `useModal`, `trapTab`, `restoreFocus` (`components/Dialog/modal.ts`).
- Tests sur le corpus généré et public seulement (jamais le privé) ; corpus par défaut dans
  `corpus/generated` et `corpus/public` du dépôt.
- Exigences : `UI.OPEN.01` dans `requirements/mvp/interface.yaml`, `NAV.THUMB.04` dans
  `requirements/mvp/navigation.yaml`, statut `implemented`, reliées aux tests par `covers(...)`.
- Commits terminés par `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Valeurs de la spec : 10 000 entrées au plus par dossier ; tampon de saisie au clavier remis à
  zéro après 1 s ; vignettes demandées 150 ms après le dernier cran de molette.
- Extensions ouvrables fixes : `ts`, `m2ts`, `mts`, `tts`, `trp`, `h264`, `264`, `avc`, `h265`,
  `265`, `hevc`, `m2v`, `mpv`, `es`, plus les clés de `settings.formats.extensions`.

## Review Focus

1. Dossier personnel ou dossier du dernier récent disparu à l'ouverture de la fenêtre : la
   fenêtre doit s'ouvrir quand même (repli sur le dossier personnel, puis sur `/`), jamais vide
   ni bloquée. → Tâche 4, test `falls back to home then root when the start folder is missing`.
2. Réponse de liste périmée : un clic rapide sur deux dossiers ne doit afficher que le dernier.
   → Tâche 4, test `a stale listing never replaces the folder asked last`.
3. Molette pendant l'indexation (fenêtre plus courte que `count`, `published` qui grandit) : le
   décalage reste borné, jamais d'index négatif ni au-delà de la dernière image publiée. → Tâche 5,
   test `allStart clamps against published`.
4. Pavé tactile (petits deltas en pixels, horizontaux) : aucun saut de plusieurs vignettes par
   geste minuscule, aucun cran perdu. → Tâche 5, test `pixel deltas accumulate to one step per thumb width`.
5. Navigation normale (pas avant, clic) après un défilement : les vignettes doivent être demandées
   tout de suite (pas de délai de 150 ms hors molette, PERF.STEP). → Tâche 5, test
   `thumbnails are requested immediately after a navigation`.

---

### Task 1: Services d'hôte `/host/list` et `/host/home` (pont)

**Files:**
- Modify: `crates/ma-bridge/src/host.rs`, `crates/ma-bridge/src/server.rs:200-205`, `crates/ma-bridge/src/lib.rs:18`
- Test: `crates/ma-bridge/tests/bridge.rs`, `crates/ma-bridge/tests/security.rs:79-83`, tests unitaires dans `host.rs`

**Interfaces:**
- Produces (Rust, exportés par `lib.rs`) :
  - `pub const MAX_LIST: usize = 10_000;`
  - `pub struct DirEntry { pub name: String, pub is_dir: bool, pub size: Option<u64>, pub modified_ms: Option<u64> }` (Serialize)
  - `pub struct DirListing { pub entries: Vec<DirEntry>, pub truncated: bool }` (Serialize)
  - `pub enum ListError { Missing, Denied }`
  - `pub fn list_dir(dir: &Path) -> Result<DirListing, ListError>`
- Produces (HTTP) :
  - `GET /host/list?dir=<absolu>` → 200 `{ "entries": [{ "name", "is_dir", "size", "modified_ms" }], "truncated": bool }` ;
    404 `{ "kind": "missing" }` (absent, ou pas un dossier) ; 403 `{ "kind": "denied" }` ;
    400 relatif (même corps que `/host/stat`).
  - `GET /host/home` → 200 `{ "path": "<$HOME>" }` ; 404 si `HOME` n'est pas défini ou vide.

Règles de `list_dir` : toutes les entrées (cachées comprises, le filtrage est côté interface) ;
noms non UTF-8 omis ; liens suivis (`std::fs::metadata` sur le chemin) ; lien cassé : `is_dir:
false`, `size: None`, `modified_ms: None` ; dossier : `size: None` ; tri par nom (ordre des
octets) puis troncature à `MAX_LIST`, `truncated` vrai si des entrées ont été retirées ;
`io::ErrorKind::PermissionDenied` → `Denied`, autre échec de `read_dir` ou chemin qui n'est pas
un dossier → `Missing`. Lecture dans `spawn_blocking` comme `complete`.

- [ ] **Step 1: Tests unitaires (dans `host.rs`)**

```rust
#[test]
fn list_dir_gives_every_entry_sorted_with_sizes() {
    // a.ts (4 octets), b/ (dossier), .hidden (0 octet), lien `l` vers a.ts, lien cassé `x`
    // attendu : [".hidden", "a.ts", "b", "l", "x"] ; a.ts size Some(4), b size None is_dir,
    // l size Some(4) is_dir false, x size None modified_ms None ; truncated false
}
#[test]
fn list_dir_truncates_at_max_list() { /* MAX_LIST + 3 fichiers vides : 10_000 entrées, truncated, 1re = plus petit nom */ }
#[test]
fn list_dir_of_a_missing_path_or_a_file_is_missing() { /* Missing pour <tmp>/absent et pour <tmp>/a.ts */ }
#[test]
fn list_dir_of_an_unreadable_folder_is_denied() {
    // chmod 000 ; si `read_dir` réussit quand même (exécuté en root), le test se termine sans assertion
}
```

- [ ] **Step 2:** `cargo nextest run -p ma-bridge host::` → échec de compilation (`list_dir` absent).
- [ ] **Step 3:** implémenter `list_dir`, les types, les gestionnaires `list` et `home`, les routes
  `/host/list` et `/host/home` dans `server.rs` (à côté de `/host/stat`), les exports de `lib.rs`.
- [ ] **Step 4: Tests HTTP** — dans `tests/bridge.rs`, à la suite du test des services d'hôte
  existant : `/host/list?dir=<tmp>` rend les entrées attendues en JSON exact ; `dir=<tmp>/absent`
  → 404 `{"kind":"missing"}` ; `dir=relatif` → 400 ; `/host/home` → 200 et `path` absolu. Dans
  `tests/security.rs`, ajouter `"/host/list?dir=/"` et `"/host/home"` à la liste des chemins
  refusés sans jeton ou avec un faux jeton.
- [ ] **Step 5:** `cargo nextest run -p ma-bridge && cargo clippy -p ma-bridge --all-targets -- -D warnings` → PASS.
- [ ] **Step 6: Commit** `feat(ma-bridge): services d'hôte /host/list et /host/home`

### Task 2: Interface `Host` de l'application, mock et préférences

**Files:**
- Modify: `app/src/api/types.ts:59-65`, `app/src/api/bridge.ts:372-400`, `app/src/api/mock.ts:215-222`, `app/src/store/prefs.ts`
- Test: `app/src/api/bridge.test.ts`, `app/src/api/mock.test.ts`, `app/src/store/app.test.ts`

**Interfaces:**
- Consumes: HTTP de la Tâche 1.
- Produces (TS, `api/types.ts`) :
  ```ts
  export interface DirEntry { name: string; isDir: boolean; size: number | null; modifiedMs: number | null }
  export interface DirListing { entries: DirEntry[]; truncated: boolean }
  export type ListResult = { ok: true; listing: DirListing } | { ok: false; reason: "missing" | "denied" };
  export interface Host { /* existant */ list(dir: string): Promise<ListResult>; home(): Promise<string | null> }
  ```
  Une panne de transport (réseau, 5xx, 400) lève `TransportFailure`, comme `complete`.
- Produces (`store/prefs.ts`) : `UiPrefs.openShowAll: boolean`, `UiPrefs.openShowHidden: boolean`,
  défaut `false` tous deux ; des préférences enregistrées sans ces clés se chargent avec les défauts
  (le reste gardé).
- Produces (`api/mock.ts`) : `mockHost.list` / `mockHost.home` sur une arborescence fixe exportée
  `MOCK_TREE` : `home()` → `"/home/demo"` ; `/home/demo` contient `corpus/` (dossier),
  `notes.txt` (12 octets) et `.cache/` ; `/home/demo/corpus` contient les fichiers des
  enregistrements du mock (noms de `tests/mock/open.ts`) avec une taille et une date fixes ; tout
  autre chemin → `{ ok: false, reason: "missing" }`. `stat` reste `null` (documenté).

- [ ] **Step 1: Tests** — `bridge.test.ts` : `list` traduit `is_dir`/`modified_ms` en
  `isDir`/`modifiedMs` et envoie `x-ma-token` ; 404 `missing` → `{ok:false, reason:"missing"}` ;
  403 → `denied` ; 500 → rejet `TransportFailure` ; `home` 404 → `null`. `mock.test.ts` :
  `mockHost.list("/home/demo")` rend 3 entrées dont `.cache` ; chemin inconnu → `missing`.
  `app.test.ts` : préférences v1 enregistrées sans `openShowAll` se chargent avec `false` et
  gardent `density`.
- [ ] **Step 2:** `cd app && npx vitest run src/api src/store` → FAIL.
- [ ] **Step 3:** implémenter.
- [ ] **Step 4:** `npx vitest run src/api src/store && npm run typecheck && npm run lint` → PASS.
- [ ] **Step 5: Commit** `feat(app): Host.list et Host.home, préférences de la fenêtre d'ouverture`

### Task 3: Modèle de la fenêtre d'ouverture (pur)

**Files:**
- Create: `app/src/components/FileBrowser/model.ts`, `app/src/components/FileBrowser/model.test.ts`

**Interfaces:**
- Consumes: `DirEntry` (Tâche 2), `normalizeExtension` (`settings/extensions.ts`).
- Produces :
  ```ts
  export const OPENABLE_EXTENSIONS: readonly string[]; // liste des Global Constraints
  export function isOpenable(name: string, remembered: readonly string[]): boolean; // extension après le dernier « . », sans casse, normalisée
  export interface Filter { showAll: boolean; showHidden: boolean; remembered: readonly string[] }
  export function visibleEntries(entries: readonly DirEntry[], f: Filter): DirEntry[]; // dossiers toujours (sauf cachés)
  export type SortKey = "name" | "size" | "date";
  export interface Sort { key: SortKey; descending: boolean }
  export function sortEntries(entries: readonly DirEntry[], s: Sort): DirEntry[];
  export interface Crumb { label: string; path: string }
  export function crumbs(dir: string): Crumb[]; // "/" → [{label:"/",path:"/"}] ; "/a/b" → "/", "a", "b"
  export function parentOf(dir: string): string | null; // "/" → null
  export function joinPath(dir: string, name: string): string;
  export function dirOfFile(path: string): string;
  export function typeAhead(entries: readonly DirEntry[], buffer: string, from: number): number; // index ou -1
  ```
  Tri : dossiers toujours avant fichiers, quel que soit le sens ; nom par
  `Intl.Collator(undefined, { numeric: true, sensitivity: "base" })` ; taille et date `null`
  après les valeurs connues ; égalité départagée par le nom. `typeAhead` : 1re entrée à partir de
  `from` (en bouclant) dont le nom commence par `buffer`, sans casse.

- [ ] **Step 1: Tests** (`model.test.ts`)

```ts
test("openable extensions include remembered ones", () => {
  expect(isOpenable("a.TS", [])).toBe(true);
  expect(isOpenable("clip.264", [])).toBe(true);
  expect(isOpenable("film.mp4", [])).toBe(false);
  expect(isOpenable("film.xyz", ["xyz"])).toBe(true);
  expect(isOpenable("noext", [])).toBe(false);
});
test("filter hides hidden and non openable files unless asked", () => { /* .cache dossier caché masqué ; notes.txt masqué ; dossier b gardé ; showAll garde notes.txt ; showHidden garde .cache */ });
test("folders come first and names sort naturally", () => {
  // ["b10.ts","B2.ts","dir/","a.ts"] par nom → ["dir","a.ts","B2.ts","b10.ts"] ; descendant → ["dir","b10.ts","B2.ts","a.ts"]
});
test("unknown sizes and dates sort last", () => { /* size null après les tailles connues, dans les deux sens */ });
test("crumbs and parents", () => {
  expect(crumbs("/home/demo")).toEqual([{ label: "/", path: "/" }, { label: "home", path: "/home" }, { label: "demo", path: "/home/demo" }]);
  expect(parentOf("/home")).toBe("/");
  expect(parentOf("/")).toBeNull();
  expect(joinPath("/", "a")).toBe("/a");
  expect(dirOfFile("/a/b.ts")).toBe("/a");
});
test("type-ahead wraps from the active entry", () => { /* ["a1","b1","a2"], "a", from 1 → 2 ; from 3 → 0 ; "z" → -1 */ });
```

- [ ] **Step 2:** `npx vitest run src/components/FileBrowser` → FAIL.
- [ ] **Step 3:** implémenter.
- [ ] **Step 4:** PASS, `npm run typecheck && npm run lint`.
- [ ] **Step 5: Commit** `feat(app): modèle de la fenêtre d'ouverture (filtres, tri, chemin)`

### Task 4: Fenêtre « Ouvrir un fichier » (composant, branchement, e2e, exigence)

**Files:**
- Create: `app/src/components/FileBrowser/FileBrowser.tsx`, `FileBrowser.css`, `FileBrowser.test.tsx`, `PathField.tsx` (champ de chemin + autocomplétion extraits de `OpenDialog.tsx`)
- Modify: `app/src/components/OpenDialog/openFlow.tsx:188` (et ses tests), `locales/fr/ui.ftl`, `locales/en/ui.ftl`, `requirements/mvp/interface.yaml`
- Delete: `app/src/components/OpenDialog/OpenDialog.tsx`, `OpenDialog.css`, `OpenDialog.test.tsx` (leurs tests d'autocomplétion passent dans `FileBrowser.test.tsx` / un `PathField.test.tsx`)
- Test: `app/tests/bridge/open.spec.ts`, `app/tests/mock/welcome.spec.ts`

**Interfaces:**
- Consumes: Tâches 2 et 3 ; `useHost`, `useApp` (`prefs.recent`, `prefs.openShowAll`,
  `prefs.openShowHidden`, `updatePrefs`, `settings.formats.extensions`).
- Produces : `export function FileBrowser(props: { initialPath?: string; onOpen: (path: string) => void; onClose: () => void }): JSX.Element`
  — mêmes props que l'ancien `OpenDialog` ; `openFlow` l'affiche à sa place.
- Repères de test (gardés ou nouveaux) : `data-testid="open-path"` sur le champ de chemin
  (focus à l'ouverture, Entrée sur un fichier ouvre : les aides `showOpenDialog`/`openFile` des
  e2e restent valables) ; `role="dialog"` nommé « Ouvrir un fichier » ; liste
  `role="grid"` (ou `listbox`) `data-testid="open-list"`, lignes `data-testid="open-entry"`
  avec `data-name` ; fil d'Ariane `nav` nommé, boutons ; raccourcis `data-testid="open-home"`,
  `"open-recent"`, `"open-root"` ; cases `"open-show-all"`, `"open-show-hidden"` ; message
  `data-testid="open-list-error"` ; avertissement `data-testid="open-truncated"`.

Comportement (spec §1) :
- Dossier de départ : `initialPath` non vide → son dossier (`dirOfFile`, ou lui-même s'il finit
  par `/`) ; sinon dossier du 1er récent ; sinon `home()`. Si la liste du départ rend `missing` :
  `home()`, puis `/`.
- Une réponse de `list` est ignorée si un autre dossier a été demandé depuis (compteur, comme
  `asked` de l'ancien dialogue).
- Champ de chemin : saisie d'un dossier puis Entrée → navigue dans ce dossier ; d'un fichier →
  `onOpen`. Il reflète le dossier courant (avec `/` final) après chaque navigation, sauf pendant
  que l'utilisateur tape.
- Raccourci « Récents » : la liste montre les récents (chemin complet en nom, taille et date
  enregistrées), sans fil d'Ariane ; Entrée ouvre.
- Liste : en-têtes Nom / Taille / Date cliquables (`aria-sort`), tri par défaut nom croissant ;
  taille avec l'unité (`format/` existant), date au format de la langue ; ligne active
  `aria-selected`, défilée en vue.
- Clavier dans la liste : ↑ ↓ Début Fin PgPréc PgSuiv ; Entrée ; double-clic = Entrée ; Retour
  arrière → parent ; lettres → `typeAhead` (tampon remis à zéro après 1 000 ms) ; Échap ferme
  (dans le champ : replie d'abord les propositions, comme avant).
- Erreurs : `missing` → « Dossier introuvable » ; `denied` → « Accès refusé à ce dossier » ;
  `TransportFailure` → « Liste du dossier indisponible » ; la navigation reste possible.
  `truncated` → « Dossier tronqué aux 10 000 premières entrées ».
- Cases « Tous les fichiers » et « Fichiers cachés » : `updatePrefs`, effet immédiat sans relire
  le dossier.
- Infobulles sur les boutons et cases (balayage des infobulles existant) ; libellés
  `tb-open-tip` et `welcome-open-tip` mis à jour (« Ouvrir un fichier TS ou ES brut »).

- [ ] **Step 1: Tests Vitest** (`FileBrowser.test.tsx`, hôte factice en mémoire) :
  - `opens in the folder of the last recent file` ;
  - `falls back to home then root when the start folder is missing` ;
  - `a stale listing never replaces the folder asked last` (deux `list` en attente, résolues dans l'ordre inverse) ;
  - `shows only openable files and folders by default` puis cases « Tous les fichiers », « Fichiers cachés », gardées dans les préférences ;
  - `sorts by clicking headers, folders first` ;
  - `keyboard: arrows, Enter enters a folder, Backspace goes up, Enter opens a file` (→ `onOpen("/d/a.ts")`) ;
  - `type-ahead jumps to the first matching name and resets after 1 s` (minuteries factices) ;
  - `double-click opens` ;
  - `missing, denied and transport errors are shown in the list` ;
  - `truncated folders show a warning` ;
  - `recent shortcut lists recent files` ;
  - `typing a folder path and Enter navigates there` ;
  - les tests d'autocomplétion de l'ancien `OpenDialog.test.tsx` (déplacés, inchangés sur le fond) ;
  - `focus is trapped and restored on close`.
- [ ] **Step 2:** `npx vitest run src/components/FileBrowser src/components/OpenDialog` → FAIL.
- [ ] **Step 3:** implémenter (composant, CSS sur les variables de thème, catalogues FR/EN, branchement dans `openFlow`, suppression de `OpenDialog`).
- [ ] **Step 4:** Vitest PASS ; `npm run typecheck && npm run lint`.
- [ ] **Step 5: e2e.** `tests/bridge/open.spec.ts` : `covers("UI.OPEN.01")` — ouvrir la fenêtre,
  saisir `corpus/generated/` absolu dans le champ puis Entrée, vérifier que `ts_ref.ts` est listé et
  `es_h264_bin.bin` ne l'est pas, cocher « Tous les fichiers » et le voir, double-cliquer
  `ts_ref.ts` → session ouverte ; rouvrir : la fenêtre part du dossier du corpus (1er récent).
  `tests/mock/welcome.spec.ts` : la fenêtre sur `MOCK_TREE`, navigation `/home/demo` →
  `corpus` → ouverture d'un enregistrement.
- [ ] **Step 6: Exigence.** Ajouter à `requirements/mvp/interface.yaml` :

```yaml
- id: UI.OPEN.01
  title: Fenêtre d'ouverture d'un fichier
  description: La fenêtre « Ouvrir un fichier » parcourt le disque local (fil d'Ariane, dossier personnel, récents, racine), liste les entrées d'un dossier triables par nom, taille et date, filtrées par défaut sur les formats ouvrables, et garde la saisie d'un chemin avec autocomplétion.
  domain: TRANS
  lot: MVP
  acceptance:
    - Dans le dossier du corpus généré, `ts_ref.ts` est listé et `es_h264_bin.bin` ne l'est qu'avec « Tous les fichiers ».
    - Double-cliquer un fichier l'ouvre ; à l'ouverture suivante, la fenêtre part du dossier du dernier fichier ouvert.
    - Un dossier introuvable ou illisible est signalé dans la fenêtre, sans la bloquer.
  levels: [unit, ui]
  source: retours de la revue de M6a (2026-12-15) ; spec 2026-12-15-ouverture-et-molette-design.md
  status: implemented
```

  Relier les tests Vitest de la fenêtre par `covers("UI.OPEN.01")`.
- [ ] **Step 7:** `cargo xtask ui check` → PASS (Vitest, Playwright mock et pont, traçabilité).
- [ ] **Step 8: Commit** `feat(app): fenêtre « Ouvrir un fichier » (navigation dans le disque local)`

### Task 5: Molette dans la barre des vignettes (modèle, hook, e2e, exigence)

**Files:**
- Create: `app/src/components/ThumbnailBar/scroll.ts`, `scroll.test.ts`
- Modify: `app/src/components/ThumbnailBar/ThumbnailBar.tsx` (`useWindowStart` 136-174, requête des vignettes 280-310, rendu), `ThumbnailBar.css`, `ThumbnailBar.test.tsx`, `locales/*/ui.ftl`, `requirements/mvp/navigation.yaml`
- Test: `app/tests/bridge/navigation.spec.ts`

**Interfaces:**
- Consumes: `windowStart` (`thumbnails.ts`), `nav_targets` (contrat), `useEngineQuery`.
- Produces (`scroll.ts`) :
  ```ts
  /** Crans de molette : `acc` en pixels reportés d'un événement à l'autre. */
  export function wheelSteps(acc: number, e: { deltaX: number; deltaY: number; deltaMode: number }, thumbWidth: number): { steps: number; acc: number };
  /** Début de fenêtre décalé en mode « toutes les images ». */
  export function allStart(current: number, offset: number, count: number, published: number): number;
  ```
  `wheelSteps` : delta dominant (|deltaX| > |deltaY| → deltaX) ; `deltaMode` 1 (lignes) ou 2
  (pages) → 1 cran par unité de signe ; `deltaMode` 0 (pixels) : `acc + delta`, un cran par
  `thumbWidth` entière parcourue, le reste gardé dans `acc` ; sauf un événement en pixels de
  |delta| ≥ 50 (molette de souris, Chromium : 100 par cran) : `signe × ceil(|delta| / 100)`
  crans, `acc` remis à 0. Positif = images suivantes.
  `allStart` = `clamp(windowStart(current, count, published) + offset, 0, max(0, published − count))`.

Comportement (spec §2) dans `ThumbnailBar.tsx` :
- État `scroll: { scope: string; offset: number }` où `scope = session:video:mode:presIdx` ;
  un `scope` différent remet le décalage à 0 (recentrage à tout changement d'image, de mode ou de
  piste).
- Mode « all » : `start = allStart(presIdx, offset, count, published)`. Autres modes :
  `start` = départ marché existant, puis `|offset|` pas `next`/`prev` par `nav_targets` à partir
  de lui (arrêt à `type !== "frame"` : le décalage est ramené au nombre de pas faits).
- Écouteur `wheel` natif `{ passive: false }` sur la racine de la barre, `preventDefault()` ;
  aucun changement de `current`.
- Vignettes : si le dernier changement de fenêtre vient de la molette, `thumbsKey` n'est appliqué
  que 150 ms après le dernier cran (une nouvelle valeur pendant l'attente relance l'attente) ;
  sinon immédiatement. Pendant l'attente, les cartes sans image montrent l'état « en attente »
  existant.
- Bouton « Recentrer » (`data-testid="thumb-recenter"`, infobulle) visible si `offset ≠ 0` et
  l'image courante n'est pas dans `items` ; il remet `offset` à 0.

- [ ] **Step 1: Tests du modèle** (`scroll.test.ts`)

```ts
test("one notch per line or page event", () => {
  expect(wheelSteps(0, { deltaX: 0, deltaY: 3, deltaMode: 1 }, 160)).toEqual({ steps: 1, acc: 0 });
  expect(wheelSteps(0, { deltaX: 0, deltaY: -3, deltaMode: 1 }, 160)).toEqual({ steps: -1, acc: 0 });
});
test("mouse wheel in pixels counts per hundred", () => {
  expect(wheelSteps(0, { deltaX: 0, deltaY: 100, deltaMode: 0 }, 160).steps).toBe(1);
  expect(wheelSteps(0, { deltaX: 0, deltaY: -200, deltaMode: 0 }, 160).steps).toBe(-2);
});
test("pixel deltas accumulate to one step per thumb width", () => {
  let acc = 0, total = 0;
  for (let i = 0; i < 40; i++) { const r = wheelSteps(acc, { deltaX: 4, deltaY: 1, deltaMode: 0 }, 160); acc = r.acc; total += r.steps; }
  expect(total).toBe(1); // 160 px parcourus
});
test("allStart clamps against published", () => {
  expect(allStart(50, 0, 11, 100)).toBe(45);
  expect(allStart(50, 3, 11, 100)).toBe(48);
  expect(allStart(50, 1000, 11, 100)).toBe(89);
  expect(allStart(2, -10, 11, 100)).toBe(0);
  expect(allStart(2, 4, 11, 5)).toBe(0); // fenêtre plus large que les images publiées
});
```

- [ ] **Step 2: Tests du composant** (`ThumbnailBar.test.tsx`, moteur synthétique existant) :
  - `wheel scrolls the window without changing the current frame` (cran vers le bas : 1re vignette `pres+1`, `current` inchangé, aucune requête de navigation) ;
  - `wheel in I-frame mode steps by I frames` ;
  - `any current-frame change recenters` ;
  - `recenter button appears when the current frame is out of view and recenters` ;
  - `thumbnails are requested 150 ms after the last notch` (minuteries factices : aucune `request_thumbnails` avant 150 ms, une après) ;
  - `thumbnails are requested immediately after a navigation` ;
  - `wheel never scrolls the page` (`defaultPrevented`).
- [ ] **Step 3:** `npx vitest run src/components/ThumbnailBar` → FAIL.
- [ ] **Step 4:** implémenter (`scroll.ts`, état et écouteur dans `ThumbnailBar.tsx`, bouton, catalogues FR/EN).
- [ ] **Step 5:** Vitest PASS ; `npm run typecheck && npm run lint`.
- [ ] **Step 6: e2e.** `tests/bridge/navigation.spec.ts`, `covers("NAV.THUMB.04")` : sur
  `ts_ref.ts`, survol de la barre, `page.mouse.wheel(0, 300)` → la 1re vignette avance de 3 images,
  l'image courante (barre d'état ou vue Données) inchangée ; « Recentrer » ramène la fenêtre.
- [ ] **Step 7: Exigence.** Ajouter à `requirements/mvp/navigation.yaml` :

```yaml
- id: NAV.THUMB.04
  title: Défilement des vignettes à la molette
  description: La molette (ou un geste horizontal du pavé tactile) fait défiler la barre des vignettes d'une image par cran, ou d'une image du mode choisi, sans changer l'image courante ; tout changement d'image courante recentre la barre, et un bouton « Recentrer » la ramène sur l'image courante.
  domain: F2
  lot: MVP
  acceptance:
    - Sur `ts_ref`, trois crans vers le bas avancent la 1re vignette de trois images sans changer l'image courante.
    - Un changement d'image courante ou « Recentrer » remet l'image courante au centre de la barre.
  levels: [unit, ui]
  source: retours de la revue de M6a (2026-12-15) ; spec 2026-12-15-ouverture-et-molette-design.md
  status: implemented
```

- [ ] **Step 8:** `cargo xtask ui check` → PASS.
- [ ] **Step 9: Commit** `feat(app): défilement des vignettes à la molette (NAV.THUMB.04)`

### Après les tâches (contrôleur)

- `docs/12-revue-m6a.md` : ajouter en tête un point « Retours du porteur traités (2026-12-15) » :
  fenêtre d'ouverture, molette, corpus dans le dépôt ; `docs/05` : retirer de M6b ce que la
  fenêtre intégrée couvre déjà (le dialogue natif reste en M6b).
- `cargo xtask ci` complet sur la branche, puis menu de fin de branche (fusion seulement avec
  l'accord du porteur).
