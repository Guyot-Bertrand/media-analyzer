# M7, fluidité de navigation — plan d'implémentation

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** tenir PERF.STEP.01, PERF.STEP.02 et PERF.SEEK.01 sur `uhd_big` dans la fenêtre de l'application, jugés sur l'écran réel du porteur.

**Architecture:** tout se passe dans l'interface (`app/`). On supprime d'abord la cause prouvée (textes des repères recalculés à chaque rendu), on remesure, puis on traite les demandes en trop de la fenêtre et les lectures en double. Le moteur et son contrat ne changent pas.

**Tech Stack:** React 19, TypeScript, zustand, Vitest, Playwright (pont), WebdriverIO (fenêtre Tauri).

**Spec:** `docs/superpowers/specs/2026-12-16-m7-fluidite-design.md`

## Global Constraints

- Seuils, sur `uhd_big` dans la fenêtre : pas avant p95 < 100 ms (Ajusté et 100 %) ; pas arrière p95 < 100 ms et max < 250 ms ; saut p95 < 500 ms en décodage matériel.
- Verdict sur l'écran réel ; Xvfb pour les comparaisons seulement.
- Contrat du moteur inchangé (`contract/`, `crates/ma-engine/src/api`) ; y toucher demande l'accord du porteur.
- Aucun repère, panneau ni information retiré. Aucun seuil abaissé.
- Les tests de `cargo xtask ci` (en local) comptent des appels, jamais des durées.
- Séries de mesure : garde de charge existante (`waitCalm`), aucune reprise pour cause de charge, ne pas demander de fermer des applications.
- Commentaires, documentation et messages de commit en français ; noms de tests en anglais. Ni fusion, ni push sans accord.

## Review Focus

1. Changement de langue : les textes des repères sont retraduits aussitôt (Tâche 2).
2. Messages qui arrivent pendant l'analyse : repères et nombres se mettent à jour (Tâche 2).
3. Flèche maintenue : un panneau qui abandonne sa lecture partagée n'annule pas celle de l'autre (Tâche 5).
4. Échec d'une lecture partagée : il n'est pas gardé, revenir sur l'image relit (Tâche 5).
5. Onglet Vidéo fermé, ou image en échec : les lignes du rapport de l'image courante restent marquées (Tâche 6).

## Préalable

Paquets 26.04 et 22.04 fusionnés dans `main` ; `feat/m7-fluidite` rebasée dessus ; `cargo xtask ci` vert avant la Tâche 1. Copie de travail séparée (superpowers:using-git-worktrees) si une autre branche est en cours.

## Fichiers

| Fichier | Rôle |
|---|---|
| `app/tests/tauri/calls.ts` (nouveau) | relevé des appels du moteur dans la fenêtre, commun au banc et aux tests |
| `app/tests/tauri/wdio.conf.ts`, `measure.e2e.ts`, `app/package.json` | banc : dossier de sortie, écran réel |
| `app/tests/bridge/profile.spec.ts` (nouveau) | profil du fil de la page pendant les pas |
| `app/src/components/PositionBar/PositionBar.tsx`, `position.ts` | repères mémorisés, textes par table |
| `app/src/components/ThumbnailBar/ThumbnailBar.tsx` | calcul unique des textes |
| `app/src/api/client.ts`, `app/src/hooks/useEngineQuery.ts` | lecture partagée |
| `docs/14-mesures-m7.md` (nouveau) | mesures, causes, verdict |

---

### Task 1: banc prêt et mesure de départ

**Files:**
- Create: `app/tests/tauri/calls.ts`, `docs/14-mesures-m7.md`
- Modify: `app/tests/tauri/measure.e2e.ts`, `app/tests/tauri/wdio.conf.ts`, `app/tests/bridge/measure.spec.ts`, `app/package.json`

**Interfaces:**
- Produces : `calls.ts` exporte `interface Call { m: string; t0: number; t1: number; job: number | null; request: unknown }`, `pageInstrument(): boolean`, `pageCalls(): Call[]` (déplacés de `measure.e2e.ts`, `request` en plus) ; script npm `measure:screen` ; `MA_MEASURE_OUT` vaut par défaut `target/bench/m7/ui`.

- [ ] **Step 1:** déplacer `Call`, `pageInstrument` et `pageCalls` dans `calls.ts` ; chaque relevé de `engine_call` garde son `request`. `measure.e2e.ts` les importe.
- [ ] **Step 2:** défaut de `OUT` (`measure.e2e.ts`, `measure.spec.ts`) et, en mode mesure, de `RESULTS_DIR` / `RESULTS` (`wdio.conf.ts`) : sous `MA_MEASURE_OUT`, sinon `target/bench/m7/ui`.
- [ ] **Step 3:** écran réel : script `"measure:screen": "MA_MEASURE=1 MA_MEASURE_SCREEN=real wdio run tests/tauri/wdio.conf.ts"` (sans `xvfb-run`). Avec `MA_MEASURE_SCREEN=real`, `wdio.conf.ts` garde `WAYLAND_DISPLAY`. `measure.e2e.ts` enregistre `screen` (`real` ou `xvfb`), la taille intérieure, `devicePixelRatio` et le nom du rendu WebGL (`UNMASKED_RENDERER_WEBGL`) ; il échoue si `document.visibilityState` n'est pas `visible` avant une série.
- [ ] **Step 4:** `cd app && npm run typecheck && npm run lint` — attendu : sans erreur.
- [ ] **Step 5:** construire les binaires de mesure (commandes de `13-mesures-m6b.md` §7) et lancer sous Xvfb, `MA_MEASURE_GREP=uhd_big` et `MA_MEASURE_REST_S=60`, puis la même campagne dans le navigateur. Attendu : JSON écrits, `badPixels` à 0.
- [ ] **Step 6:** `docs/14-mesures-m7.md` §1 (machine, commit, protocole) et §2 (départ : p50, p95, max par série, nombre d'appels par pas et par méthode).
- [ ] **Step 7: commit** `test(ui): banc de mesure M7, écran réel et relevé des appels partagé`.

### Task 2: textes des repères calculés une seule fois

**Files:**
- Modify: `app/src/components/PositionBar/position.ts`, `PositionBar.tsx`, `app/src/components/ThumbnailBar/ThumbnailBar.tsx`
- Test: `PositionBar.test.tsx`, `position.test.ts`, `ThumbnailBar.messages.test.tsx`

**Interfaces:**
- Produces : `markerLabels<R extends { seq: number }>(markers: readonly MarkerBucket[], rows: readonly R[], label: (row: R, count: number) => string): ReadonlyMap<number, string>` dans `position.ts` (clé : `MarkerBucket.seq`) ; `PositionBar` reçoit `markerLabels: ReadonlyMap<number, string>` **à la place de** `markerTip`.

- [ ] **Step 1: tests en échec.**
  - `position.test.ts`, `marker labels are built once per marker` : 3 repères sur 1 000 messages ⇒ `label` appelée exactement 3 fois, table de 3 entrées ; message absent ⇒ texte `""`.
  - `ThumbnailBar.messages.test.tsx`, `stepping does not translate marker texts again` : espion sur `FluentBundle.prototype.getMessage` ; repères affichés, compteur remis à zéro, `setCurrent(13)` ⇒ aucun appel avec l'identifiant d'un message de repère (celui des `syntheticIssueRow` du test) ni avec `bar-marker-more`.
  - `marker texts follow the language` (Review Focus 1) : passer de `fr` à `en` ⇒ `aria-label` et `data-tip` du repère en anglais.
  - `markers follow new messages` (Review Focus 2) : nouveaux `reportCounts` et une ligne de plus au même endroit ⇒ `data-count` et le texte « et N de plus » mis à jour.
  - `PositionBar.test.tsx` : appels existants passés à `markerLabels={new Map([[11, "message 11 (2)"], [12, "message 12 (1)"]])}`, attentes inchangées.
- [ ] **Step 2:** `cd app && npx vitest run src/components/PositionBar src/components/ThumbnailBar` — attendu : échec des nouveaux tests.
- [ ] **Step 3:** `markerLabels` par une `Map` des messages par `seq`. Dans `ThumbnailBar`, `useMemo` sur `[markers, issues.rows, msg, t]` ; mêmes textes qu'aujourd'hui.
- [ ] **Step 4:** dans `PositionBar.tsx`, composant `Marker` sous `memo` (props : le repère, `label`, `isStop`, `onMarker`), pour qu'un pas ne rende à nouveau que les repères dont `isStop` change. `onMarker` garde une identité stable d'un rendu à l'autre et appelle toujours la dernière version de `goToMessage`. L'arrêt de tabulation reste le repère le plus proche du curseur.
- [ ] **Step 5:** même commande — attendu : tout passe. Puis `npm run typecheck && npm run lint`.
- [ ] **Step 6: commit** `perf(ui): textes des repères calculés une fois, repères mémorisés`.

### Task 3: remesure et profil du rendu

**Files:**
- Create: `app/tests/bridge/profile.spec.ts`
- Modify: `app/playwright.config.ts`, `docs/14-mesures-m7.md`, puis les composants désignés par le profil et leurs tests

**Interfaces:**
- Consumes : `pageNav`, `stepActions` (`app/tests/bridge/measure.ts`).
- Produces : `target/bench/m7/ui/profile.json` (temps propre du fil de la page par fonction, sur 50 pas).

- [ ] **Step 1:** `profile.spec.ts`, ignoré sans `MA_MEASURE=1` comme `measure.spec.ts` : `uhd_big`, analyses finies, 50 pas avant depuis 15 500, trace CDP (`Tracing`, catégories `devtools.timeline` et `disabled-by-default-v8.cpu_profiler`), 30 premières fonctions par temps propre. Construction avec noms lisibles (`npx vite build --minify false --outDir <dossier temporaire>`, servie par le pont).
- [ ] **Step 2:** campagne Xvfb et navigateur de la Tâche 1 ; résultats en 14 §3, à côté du départ. Attendu : baisse nette dans le navigateur ; sinon, arrêter et revoir le diagnostic avant de continuer.
- [ ] **Step 3:** tableau du profil en 14 §3. Pour **chaque** fonction de l'application, ou composant rendu sans changement de ses données, qui pèse plus de 10 % du fil de la page : un test de composant qui compte les rendus ou les appels pendant un pas (en échec d'abord), la correction, un commit `perf(ui): …`. Rien au-delà de 10 % : le noter et passer à la Tâche 4.
- [ ] **Step 4:** `npx vitest run` complet, typecheck, lint — attendu : verts. **Commit** `docs(mesures): M7, effet des repères et profil du rendu`.

### Task 4: une seule demande d'image par pas dans la fenêtre

**Files:**
- Modify: `app/tests/tauri/video.e2e.ts`, `app/src/components/VideoView/VideoView.tsx` (ou le composant désigné par la cause), `docs/14-mesures-m7.md`
- Test: `app/src/components/VideoView/VideoView.test.tsx`

**Interfaces:**
- Consumes : `pageInstrument`, `pageCalls`, `Call.request` (Tâche 1).

- [ ] **Step 1: reproduire.** Sur `uhd_big` dans la fenêtre, 20 pas : lister pour chaque pas les `request` des `request_frame` et les tailles de `[data-testid="video-stage"]` (`ResizeObserver`). Attendu : 3 demandes par pas, comme en M6b.
- [ ] **Step 2: conclure** (superpowers:systematic-debugging), résultat écrit en 14 §4 :
  - `out_width` / `out_height` diffèrent : la scène change de taille ; trouver l'élément qui bouge ;
  - demandes identiques : l'effet est rejoué ou l'appel renvoyé ; vérifier aussi que le relevé ne compte pas un même appel plusieurs fois ;
  - plus reproduit après les Tâches 2 et 3 : l'écrire, garder les tests ci-dessous.
- [ ] **Step 3: tests.**
  - `VideoView.test.tsx`, `one step sends one frame request` : image 0 affichée, `setCurrent(1)`, image 1 affichée ⇒ `engine.requests` compte exactement une entrée de plus. Y ajouter la condition trouvée à l'étape 2 ; ce cas doit échouer avant la correction.
  - `video.e2e.ts`, `twenty steps send twenty frame requests` : relevé vidé, 20 pas avant ⇒ 20 appels `request_frame`. S'il passe déjà avant la correction (`ts_cbr25`), le dire en 14 §4 : c'est une garde, pas la reproduction.
- [ ] **Step 4:** corriger la cause, sans temporisation ni demande retardée. Un vrai changement de taille ou de zoom envoie toujours sa demande.
- [ ] **Step 5:** reprendre l'étape 1 — attendu : 1 demande par pas. Vitest et `npm run e2e:tauri` verts.
- [ ] **Step 6: attente des appels simples.** Campagne Xvfb, puis comparer `nav_targets` au 42 ms de M6b. Si p50 > 10 ms : mesurer dans la page le retard d'un `setTimeout(0)` pendant les pas. Retard du même ordre : fil de la page occupé ; sinon : IPC. Conclusion en 14 §4 ; une correction dans `crates/ma-desktop` qui garde les commandes et le contrat est permise.
- [ ] **Step 7: commit** `fix(ui): une seule demande d'image par pas dans la fenêtre`.

### Task 5: `frame_data` lu une seule fois par image

**Files:**
- Modify: `app/src/api/client.ts`, `app/src/hooks/useEngineQuery.ts`, `VideoView.tsx`, `app/src/components/DataPanel/DataPanel.tsx`
- Test: `app/src/api/client.test.ts`, `app/src/hooks/useEngineQuery.test.tsx`

**Interfaces:**
- Produces : `EngineClient.queryShared<M extends ReplyMethod>(method: M, request: Req<M>, opts?: { signal?: AbortSignal }): Promise<ReplyValue<M>>` ; option `shared?: boolean` de `useEngineQuery`, qui l'utilise à la place de `query`.

- [ ] **Step 1: tests en échec** (`client.test.ts`) :
  - `shared query sends one call for two readers` : deux lectures identiques, en même temps puis l'une après l'autre ⇒ un seul appel du transport ;
  - `one reader leaving keeps the other's answer` (Review Focus 3) : le 1er abandonne ⇒ il est rejeté par un abandon, le 2e reçoit la valeur, aucun `cancel_job` ; les deux abandonnent ⇒ la lecture est annulée ;
  - `a shared failure is not kept` (Review Focus 4) : échec, puis nouvelle lecture ⇒ 2e appel, valeur reçue ;
  - `shared values are bounded` : 3 images lues, retour à la 1re ⇒ 4e appel.
  - `useEngineQuery.test.tsx`, `video view and data panel read frame data once` : les deux composants montés, un pas ⇒ un seul appel `frame_data` pour la nouvelle image.
- [ ] **Step 2:** `npx vitest run src/api src/hooks` — attendu : échec.
- [ ] **Step 3:** implémenter `queryShared` : clé = méthode et requête JSON (la session y est) ; lecteurs comptés ; les 2 dernières valeurs réussies gardées. `shared: true` pour `frame_data` dans `VideoView` et `DataPanel`.
- [ ] **Step 4:** suite Vitest complète, typecheck, lint — attendu : verts.
- [ ] **Step 5: commit** `perf(ui): frame_data lu une fois par image`.
- [ ] **Step 6:** campagne Xvfb, résultats en 14 §5.

### Task 6: lectures annexes après l'image (conditionnelle)

À faire seulement si, en 14 §5, un des seuils n'est pas tenu avec 20 % de marge sous Xvfb. Sinon, l'écrire en 14 §5 et passer à la Tâche 7.

**Files:**
- Modify: `app/src/store/app.ts`, `VideoView.tsx`, `app/src/components/ReportTable/ReportTable.tsx`, `DataPanel.tsx`
- Test: `VideoView.test.tsx`, `app/src/components/ReportTable/ReportTable.test.tsx`

**Interfaces:**
- Produces : `AppState.viewPending: boolean` (faux au départ) : vrai tant que la vue Vidéo montée attend l'image courante ; remis à faux à l'image affichée, à l'échec et au démontage.

- [ ] **Step 1: tests en échec :**
  - `frame messages are read after the image` : `viewPending` vrai ⇒ aucun `report_of_frame` ; passage à faux ⇒ un appel ;
  - `frame messages are read without the video view` et `… after a failed image` (Review Focus 5) : `viewPending` est faux, l'appel part et la ligne est marquée ;
  - `video view clears pending on unmount`.
- [ ] **Step 2:** lancer ces tests — attendu : échec.
- [ ] **Step 3:** `report_of_frame` (`ReportTable`) et `frame_data` (`DataPanel`) reçoivent une requête `null` tant que `viewPending` est vrai. `DataPanel` garde les valeurs précédentes affichées pendant cette attente, sans clignotement.
- [ ] **Step 4:** Vitest, typecheck, lint verts ; campagne Xvfb ajoutée en 14 §5.
- [ ] **Step 5: commit** `perf(ui): lectures annexes après l'image`.

### Task 7: verdict sur l'écran réel

**Files:**
- Modify: `docs/14-mesures-m7.md`, `docs/05-feuille-de-route-mvp.md`, `requirements/mvp/performance.yaml`

- [ ] **Step 1:** `cargo xtask ci` complet — attendu : vert. Construire les binaires de mesure sur ce commit.
- [ ] **Step 2: prévenir le porteur et attendre son accord** : la fenêtre occupe son écran et doit rester visible pendant les séries.
- [ ] **Step 3:** `MA_MEASURE_GREP=uhd_big MA_MEASURE_REST_S=60 npm run measure:screen`, avec les variables de `13-mesures-m6b.md` §7. Attendu : `screen: "real"`, rendu WebGL matériel (ni llvmpipe, ni SwiftShader), `uhdMode: "hardware"`, `badPixels: 0`. Sinon, la série ne vaut pas verdict.
- [ ] **Step 4:** 14 « Verdict » : chaque seuil, sa mesure, tenu ou non ; mémoire comparée au seuil de 2 Go (PERF.MEM.01).
- [ ] **Step 5:** notes datées dans `performance.yaml`. Les exigences restent `validated` : le banc ne fait pas partie de `cargo xtask ci` (règle de `13` §5) ; accepter une mesure de banc comme preuve sera décidé dans la partie « exigences » de M7. Dans 05 : reports de M6b traités barrés, état de M7.
- [ ] **Step 6:** seuil non tenu : mesure, cause et options remises au porteur ; ni seuil abaissé, ni contrat modifié sans lui.
- [ ] **Step 7: commit** `docs(mesures): M7, verdict de fluidité sur l'écran réel`. Puis relecture de branche et superpowers:finishing-a-development-branch.
