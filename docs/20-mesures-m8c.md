# Mesures de M8c : MP4 déclaré contre mesuré, téléchargement

> Spec : `docs/superpowers/specs/2026-12-19-m8-ott-mp4-design.md` (§4 « M8c », §8). Plan : `docs/superpowers/plans/2026-12-21-m8c-mp4-declare.md` (Tâche 10, décisions C7 et C10). Branche `feat/m8c`. Commits mesurés : b1169ad pour le §2 (surcoût des contrôles, banc avec `--no-declared`) et pour le §3 (passe ciblée de PERF.OPEN.01) ; campagne complète d'avant fusion au §4 (à remplir).
> Date : 2026-12-24.
> Machine : celle de `14-mesures-m7.md` (Intel NUC, i7-10710U, 31 Gio, Ubuntu 24.04, noyau 6.8.0-155, Comet Lake UHD, VA-API), **machine de bureau partagée** : la charge est relevée, jamais corrigée par une reprise.

## 1. Méthode

- **Surcoût des contrôles déclaré/mesuré** (C7, C10) : banc du moteur `session_bench` (`crates/ma-engine/examples/session_bench.rs`), release, feature `bench` de `ma-engine` (FFmpeg système, libavcodec 60), scénario `--index-only` (ouverture et indexation, aucune image demandée : `index_ms`, `VmHWM`). L'option `--no-declared` (feature `bench`, crochet `TestHooks::no_declared`) pose `DeclaredOptions::enabled = false` à chaque ouverture : la même indexation sans aucun contrôle de M8c. Méthode de `17-mesures-m8-0.md` §1 : 3 exécutions par fichier et par côté, **entrelacées** (avec puis sans au 1er et au 3e tour, sans puis avec au 2e), médiane retenue, charge à 1 min relevée avant chaque tour, jamais de reprise pour cause de charge ; `timeout 300` sur chaque exécution, espace de travail jetable recréé avant chaque exécution.
  - Fichiers : `mp4_long` (MP4 non fragmenté, 5 750 images 720p25, 702 467 522 octets, vidéo seule, `moov` en fin de fichier avec un `btrt` : le contrôle du débit et son parcours des tables, C7, sont compris) ; `fmp4_long`, fait dans le dossier du banc à partir de `mp4_long` (`ffmpeg -c copy -movflags frag_keyframe+empty_moov+default_base_moof`, 702 488 945 octets, supprimé à la fin) ; `ts_cbr25_loop` (même contenu en TS, 773 270 696 octets) pour le rapport de PERF.MP4.OPEN.01.
  - Cible (C10, Ruling 6) : surcoût médian au plus 5 % de `index_ms`. Rapport `index_ms` de `mp4_long` / `ts_cbr25_loop` relevé et comparé aux 11,1 % de `18-mesures-m8b.md` §3 ; PERF.MP4.OPEN.01 reste `validated` (seuil < 10 % à trancher par le porteur, au plus tard à la relecture globale de M8d).
- **Re-mesure de PERF.OPEN.01** après la Tâche 0b (saut « Aller à » au-delà de l'index perdu sans message à la campagne d'avant fusion de M8b, `18-mesures-m8b.md` §3.2) : `cargo xtask measure --only PERF.OPEN.01` sous `xvfb-run -a` (banc de la fenêtre, tests `@uhd` sur `uhd_big` à cache froid, garde de charge `waitCalm`). La sonde `pageJumpBeyond` (`app/tests/tauri/measure-page.ts`) pose `window.__maGotoTrace` : l'interface y note les étapes du saut (`asked`, `answer`, `wait-begin`, `wait-answer`, `wait-end`, et les chemins qui perdaient un saut : `not-ready`, `dropped`, `wait-replaced`, `wait-cancelled`) ; la sonde publie `diag` (champ en lecture seule à l'Entrée, trace, appels `goto_frame`) dans la série `uhd_big:jump-beyond-index` de `target/measure/raw/window.json`. Critère : saut signalé (`goto-pending`, ou `goto-not-ready` avant que le fichier soit prêt), puis image servie ; 0 échec.

### 1.1 Coût C7 (débits déclarés)

Le contrôle des débits (`MP4.DECL.05`) d'un MP4 non fragmenté fait **un parcours de plus des tables d'échantillons** (`stsz`, `stts`) pour chaque piste qui déclare un débit (`btrt`, ou `esds` pour l'audio) : somme des tailles et des durées pour le débit moyen, fenêtre glissante d'une seconde (`ma_bmff::rates::SlidingMax`) pour le débit max. Les tables sont déjà en mémoire après la lecture du `moov` : aucune lecture du `mdat` (C3). Une piste sans débit déclaré, ou dont les deux champs sont nuls, n'est pas parcourue (`meter_walk`). Une liste d'édition vidéo demande de même un parcours des instants de composition (`walk`, `MP4.DECL.04`), arrêté dès que ses entrées sont trouvées. Les deux parcours lisent l'annulation tous les 4 096 échantillons. D'un fMP4, les débits sont mesurés au fil de l'indexation, et jugés seulement à la fin d'une indexation complète : pas de parcours en plus. Ce parcours est compris dans les mesures de `mp4_long` du §2 (une piste vidéo avec `btrt`).

## 2. Surcoût des contrôles sur l'indexation (commit b1169ad)

Commande (dans le worktree, cible `target/measure`) :

```
timeout 1800 cargo build --release -p ma-engine --example session_bench --features bench,ma-ffmpeg/ffmpeg6 --target-dir target/measure
MA_WORK_DIR=target/measure/m8c-bench/work timeout 300 target/measure/release/examples/session_bench \
    --index-only --file <fichier> --json <sortie> [--no-declared]
```

Valeurs de chaque exécution (`index_ms`, ms ; avec / sans contrôles) :

| Tour (charge à 1 min) | `mp4_long` avec / sans | `fmp4_long` avec / sans | `ts_cbr25_loop` |
|---|---|---|---|
| 1 (8,06) | 64,7 / 64,5 | 61,2 / 60,7 | 1 094,6 |
| 2 (8,30) | 68,8 / 69,5 | 71,3 / 61,2 | 657,4 |
| 3 (8,30) | 64,3 / 65,9 | 61,2 / 65,4 | 659,0 |

Médianes :

| Mesure | avec contrôles | sans contrôles | Surcoût |
|---|---|---|---|
| `mp4_long` `index_ms` | 64,7 ms | 65,9 ms | **−1,8 %** (médiane des écarts par tour : −1,0 %) |
| `fmp4_long` `index_ms` | 61,2 ms | 61,2 ms | **0,0 %** (médiane des écarts par tour : +0,8 %) |
| `mp4_long` `VmHWM` | 57 256 Kio | 57 124 Kio | +132 Kio |
| `fmp4_long` `VmHWM` | 57 472 Kio | 57 096 Kio | +376 Kio |
| `mp4_long` / `ts_cbr25_loop` (avec contrôles) | 64,7 / 659,0 ms | | **9,8 %** |

- **Cible C10 tenue** : surcoût médian nul aux deux fichiers, à l'intérieur du bruit d'une exécution à l'autre (écarts par tour de −6,4 à +16,5 % sur `fmp4_long`, dans les deux sens). Les contrôles ne lisent aucun octet de plus : ils travaillent sur les têtes d'échantillons et les tables que l'indexation lit déjà (C3).
- **Rapport de PERF.MP4.OPEN.01** : 9,8 %, contre 11,1 % au §3 de `18-mesures-m8b.md`. Les deux valeurs ne se comparent pas directement : ici le scénario `--index-only` (aucune image demandée, pas de décodeur ouvert pendant l'indexation), là le scénario de navigation de `cargo xtask measure`, qui demande l'image 0 dès `Ready`. La valeur de référence de PERF.MP4.OPEN.01 reste celle de la campagne complète (§4). PERF.MP4.OPEN.01 reste `validated`.
- Le 1er tour de `ts_cbr25_loop` (1 094,6 ms) est lent, comme le 1er tour des campagnes de M8b ; la médiane l'écarte.
- Charge à 1 min élevée pendant toute la série (8,06 à 8,30, autres programmes du poste) ; aucune reprise. Les deux côtés de chaque paire la subissent de la même façon.
- `fmp4_long` et l'espace de travail du banc supprimés à la fin (`target/measure/m8c-bench`).

## 3. Re-mesure de PERF.OPEN.01 après la Tâche 0b (commit b1169ad)

Commande : `timeout 3000 xvfb-run -a cargo xtask measure --only PERF.OPEN.01` (passe ciblée : construction de `app/dist` et du binaire de mesure, puis tests `@uhd` de `measure.e2e.ts` sous Xvfb). Copie de travail modifiée pendant la passe (cette documentation) : résultats marqués `dirty`, sans valeur de preuve ; ils ne remplacent pas la campagne du §4. `target/measure` sauvegardé avant la passe et remis ensuite (`results.json` de la campagne de M8b, commit 9785697).

| Exigence | Critère | Valeur | Seuil | Verdict |
|---|---|---|---|---|
| PERF.OPEN.01 | `uhd_big` 1re image max (cache froid ; 335, 444, 435 ms) | 444 ms | < 2 000 ms | tenu |
| PERF.OPEN.01 | saut au-delà de l'index, échecs | 0 | < 1 | tenu |

Saut « Aller à » vers l'image 61 000 pendant l'indexation (`indexState` `running` au saut) : aucun refus, indicateur `goto-pending` vu, image peinte à 6 467 ms. Trace de la sonde (`diag`, temps en ms depuis l'Entrée) :

| t | Étape | Détail |
|---|---|---|
| 1 | `asked` | image 61 000, vidéo 256, session 3 ; image courante 0 |
| 14 | `answer` | `target` `unknown` (au-delà de l'index publié) |
| 15 | `wait-begin` | attente posée, indicateur affiché |
| 6 329 | `wait-answer` | index publié jusqu'à 61 200, `target` `frame` |

Champ actif à l'Entrée (`readOnly` faux). Deux appels `goto_frame` (1 → 14 ms, puis 6 325 → 6 329 ms). Aucune étape des chemins qui perdaient un saut (`not-ready`, `dropped`, `wait-replaced`, `wait-cancelled`). Même suite que les cinq essais de la Tâche 0b (image entre 6 185 et 6 388 ms). Le saut perdu de la campagne d'avant fusion de M8b n'est pas reproduit ; s'il revient, la `diag` dira par quel chemin (§4).

Charge à 1 min : 3,85 au lancement de la commande ; 0,94 au lancement de la série `open-cold` (garde `waitCalm` : aucune attente), 2,21 à sa fin.

## 4. Campagne complète avant fusion

Commande : `timeout 7200 xvfb-run -a cargo xtask measure` (sans `--only`), sur une copie propre au commit `ec99c9d` (arbre de fusion), après `cargo xtask ci` (passe complète, puis `--rerun-failed` sur 2 tests vitest en délai dépassé sous charge). Méthode de `18-mesures-m8b.md` §1, inchangée. Machine de bureau partagée : la charge est relevée, jamais corrigée par une reprise. Résultats : `target/measure/results.json`.

| Exigence | Critère | Valeur | Seuil | Verdict |
|---|---|---|---|---|
| PERF.MP4.OPEN.01 | `mp4_long` 1re image (médiane de 3) | 39,8 ms | < 1 000 ms | tenu |
| PERF.MP4.OPEN.01 | `mp4_long` indexation, en % de celle de `ts_cbr25_loop` | **10,2 %** (11,1 % en M8b) | < 10 % | **échoué de peu** |
| PERF.MP4.NAV.01 | `mp4_long` et `hls_cmaf` v0 : sauts, pas avant, pas arrière | tous sous les seuils (`mp4_long` pas arrière p95 3,6 ms, max 34,6 ms ; `hls_cmaf` saut p95 10,9 ms) | < 500 ; < 100 ; < 100 et < 250 ms | tenu |
| PERF.OPEN.01 | `uhd_big` 1re image max ; saut au-delà de l'index, échecs | 753 ms ; 0 | < 2 000 ms ; < 1 | tenu |
| PERF.SEEK.01 | `uhd_big` sauts p95 ; images fausses | **645 ms** (371 ms en M8b) ; 0 | < 500 ms ; < 1 | **échoué** |
| PERF.STEP.01 | `uhd_big` pas avant p95 ; à 100 % | 80 ms ; **234 ms** | < 100 ms | tenu ; **échoué** (100 %) |
| PERF.STEP.02 | `uhd_big` pas arrière p95 ; max | 99 ms ; 169 ms | < 100 ; < 250 ms | tenu (limite) |
| PERF.JOB.01 | réponse p95 pendant l'indexation ; pendant l'analyse (matériel) | **143 ms ; 141 ms** (30 ; 59 ms en M8b) | < 100 ms | **échoué** |
| PERF.JOB.01 | annulation max ; réponse p95 indexation (logiciel) ; analyse (logiciel) | 123 ms ; 51 ms ; **153 ms** | < 500 ; < 100 ; < 100 ms | tenu ; tenu ; **échoué** |
| PERF.OTT.SEEK.01 | saut hors cache p95 ; sans image ; pas en cache p95 ; saut en cache p95 | 301 ms ; 0 ; 64 ms ; 236 ms | < 1 000 ; < 1 ; < 100 ; < 500 ms | tenu |
| PERF.OTT.OPEN.01 | arbre des variantes max | 252 ms | < 2 000 ms | tenu |
| PERF.XFER.01, PERF.MEM.01, RPT.SCALE.01 | octets par image ; pic RSS ; rapport 5 M | 0,7 Mo ; 1 301 Mo ; 60 ms | < 4 Mo ; < 2 000 Mo ; < 1 000 ms | tenu |
| PERF.NET.01 | partage NFS | absent (montage NFS non configuré) | | absent |

- Charge à 1 min : banc de la fenêtre entre 3,1 et 6,3 (série `jump` : 3,40 → 4,05 ; `next-100pct` : 3,48 → 6,04 ; `open-cold` : 3,16 → 6,34 ; séries OTT entre 1,2 et 1,7) ; banc du moteur 9,04, 7,89 puis 6,75 ; 13,0 à la fin de la commande.
- Saut au-delà de l'index : 0 échec, aucune `diag` à relever.
- **Écarts sur `uhd_big` (PERF.SEEK.01, PERF.JOB.01, PERF.STEP.01 à 100 %) :** M8c ne touche ni le décodage TS, ni la navigation, ni l'ordonnanceur des tâches (contrôles déclaré/mesuré propres aux MP4, téléchargement hors du chemin d'ouverture d'un fichier local). Cause probable : la charge de la machine partagée. Non établi : une comparaison A/B ciblée (a47b127 contre le commit de fusion, séries entrelacées) le trancherait ; proposée au porteur, non faite.
- Surcoût des contrôles (§2) : aucun commit postérieur à b1169ad ne touche le chemin d'indexation des MP4 au-delà de la vague finale (comparaison tkhd/SAR, sans passe supplémentaire) ; le §2 vaut.

## 5. Tests lents ignorés, à lancer avant la fusion

Tests `#[ignore]` de la Tâche 9c (NET.DL.02), hors de `cargo xtask ci` (le profil `default` de nextest ne lance pas les tests ignorés) ; leurs versions réduites (`manifest_budget_is_typed`, `many_refused_uris_bounded`) sont dans la CI.

```
timeout 900 cargo nextest run -p ma-open --test ott_copy --run-ignored only \
    -E 'test(=manifest_budget_real_constants) | test(=million_refused_uris_bounded)'
```

Charge à 1 min au lancement : 0,41.

| Test | Ce qu'il vérifie | Résultat (commit b1169ad) |
|---|---|---|
| `manifest_budget_real_constants` | budget de lecture du manifeste aux vraies constantes : `MAX_MEDIA_PLAYLISTS` + 1 playlists, puis plus de `MAX_MANIFEST_SEGMENTS` segments ; plan refusé (`CopyError::ManifestBudget`, message `download-manifest-budget`) | réussi, 16,2 s (debug) |
| `million_refused_uris_bounded` | deux playlists de `MAX_SEGMENTS_PER_PLAYLIST` − 1 URI refusées (environ un million) : copie en moins de 120 s, rapport borné (10 000 listées, le reste compté une fois), sans coût quadratique | réussi, 17,3 s (debug) |

Ajout de M8d, Tâche 17a (copie d'un MPD, NET.DL.03), test unitaire de `ma-open` :

```
timeout 1800 cargo nextest run -p ma-open --run-ignored only \
    -E 'test(/manifest_budget_real_constants|million_refused_uris_bounded|mpd_budget_real_constants/)'
```

| Test | Ce qu'il vérifie | Résultat (M8d, Tâche 17a) |
|---|---|---|
| `mpd_budget_real_constants` | MPD d'une ligne à 200 000 `SegmentURL` absolues, réécrit puis contrôlé (moins de 60 s, moins de 512 Mio de plus) ; la même liste héritée par 5 Representations, un million de places (moins de 120 s) ; modèles hostiles essayés contre 200 000 noms, à URL courtes puis de près de 4 Kio : refus `ManifestBudget` (moins de 300 s chacun) | réussi, 207 s (debug, tour 1 de relecture) : 23 s et 110 Mo ; 67 s, pic du processus 379 Mo ; 41 s et 75 s |

Les autres tests ignorés du dépôt sont des générateurs de fixtures (`regen_*`), des processus enfants lancés par leur test (`ma-store`), ou des bancs (`check_movie_cost_at_sample_budget`, `nav_bench`, `color_bench`) : ils ne sont pas dans cette liste.

## 6. Catalogue des messages de M8c

Textes dans `locales/{fr,en}/engine.ftl` ; le moteur n'émet que l'identifiant et les paramètres.

### 6.1 Déclaré contre mesuré (famille `Mp4`, sous-famille `Declared`)

Définis dans `crates/ma-open/src/messages.rs`, émis par `crates/ma-open/src/bmff/declared.rs`. Paramètres communs : `track`, `field` (nom normatif du champ ou de la boîte qui déclare), `declared`, `measured` ; contexte `box` : chemin de la boîte qui déclare. Un message par (période, piste, message, `field`), avec le compte et la 1re occurrence.

| Identifiant | Gravité | Exigence | Paramètres propres |
|---|---|---|---|
| `mp4-decl-sync-not-rap` | Erreur | MP4.DECL.01 | `sample`, `count`, `nal_type` |
| `mp4-decl-rap-not-sync` | Avertissement | MP4.DECL.01 | `sample`, `count` |
| `mp4-decl-config-field` | Avertissement | MP4.DECL.02 | — |
| `mp4-decl-param-set` | Erreur | MP4.DECL.02 | `kind`, `id`, `count` |
| `mp4-decl-dims` | Avertissement | MP4.DECL.03 | — |
| `mp4-decl-pasp` | Avertissement | MP4.DECL.03 | — |
| `mp4-decl-colr` | Avertissement | MP4.DECL.03 | — |
| `mp4-decl-duration` | Avertissement | MP4.DECL.04 | `declared_ticks`, `measured_ticks`, `timescale` |
| `mp4-decl-elst-not-on-sample` | Avertissement | MP4.DECL.04 | `entry` |
| `mp4-decl-bitrate` | Avertissement | MP4.DECL.05 | `source`, `tolerance_pct` |
| `mp4-decl-frame-rate` | Avertissement | MP4.DECL.05 | — |
| `mp4-decl-limit` | Avertissement | MP4.DECL.01 à 05 | `track`, `limit`, `kind` (`flags`, `findings`, `edits`, `durations`) seulement |

### 6.2 Téléchargement et copie locale (NET.DL.01, NET.DL.02)

Définis dans `crates/ma-engine/src/messages.rs` (`download-*`) et `crates/ma-open/src/messages.rs` (`ott-local-copy*`).

| Identifiant | Nature | Paramètres |
|---|---|---|
| `download-no-space` | refus ou arrêt faute de place (disque ou taille maximale de l'espace de travail) | `needed`, `free` |
| `download-no-dir` | dossier Téléchargements déterminé mais absent | `dir` |
| `download-dir-unknown` | dossier Téléchargements indéterminé (aucun nom technique montré) | — |
| `download-length-mismatch` | corps plus court que `Content-Length`, reprises épuisées ; fichier partiel supprimé | `received`, `expected` |
| `download-stalled` | flux arrêté plus longtemps que le délai de lecture des réglages réseau ; fichier partiel supprimé | `ms` |
| `download-is-playlist` | ressource seule qui est une playlist HLS ou un manifeste DASH : pas ouverte comme fichier téléchargé (fichier supprimé) ; l'interface (Ruling 35) passe pour HLS directement à la fenêtre de copie locale, et pour DASH revient à « Ouvrir une URL », case décochée, avec « copie locale DASH pas encore disponible » (ouverture directe) | `kind` (`hls`, `dash`, lu dans le contenu) |
| `download-manifest-budget` | copie HLS refusée : budget d'un manifeste dépassé (playlists, texte, segments, réécriture, URI par ligne, taille du plan, dossiers) | `playlists`, `text`, `segments`, `cause`, `fewer` (`yes` : moins de variantes peut aider) |
| `download-done` | téléchargement fini (cycle de vie) | `path`, `bytes` |
| `ott-local-copy` | information : le manifeste ouvert est une copie locale | `url` |
| `ott-local-copy-live` | avertissement : copie d'une playlist en direct, instantané des segments listés | `url` |
