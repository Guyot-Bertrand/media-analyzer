# Mesures de M8b : MP4, MOV, fMP4 et CMAF

> Spec : `docs/superpowers/specs/2026-12-19-m8-ott-mp4-design.md` (critères de performance du MP4). Plan : `docs/superpowers/plans/2026-12-21-m8b-mp4.md` (Tâche 21). Branche `feat/m8b`. Commits mesurés : 475c80f pour le §2 (3e campagne ; les deux premières au §4) ; 9785697 pour la campagne complète d'avant fusion (§3, après la vague de correction finale).
> Dates : 2026-12-23 ; 2026-12-24 pour le §3.
> Machine : celle de `14-mesures-m7.md` (Intel NUC, i7-10710U, 31 Gio, Ubuntu 24.04, noyau 6.8.0-155, Comet Lake UHD, VA-API), **machine de bureau partagée** : la charge est relevée, jamais corrigée par une reprise.

## 1. Méthode

- **Campagne complète** (reportée de la 0.9.0, F16) : `cargo xtask measure` sans `--only`, sur les 13 exigences de niveau `measure` (MVP, M8a `PERF.OTT.*`, M8b `PERF.MP4.*`). Fenêtre sous Xvfb (1920 × 1080), binaire `release` avec les crochets de test (`target/measure`), garde de charge du banc de M7 (`waitCalm`) avant chaque série de la fenêtre. Résultats : `target/measure/results.json` (commit 475c80f, copie propre : `dirty` faux).
- **Banc du moteur** (nouveau, Tâche 21) : `session_bench` (`crates/ma-engine/examples/session_bench.rs`, `release`, FFmpeg système, libavcodec 60), lancé par `cargo xtask measure` après le banc de la fenêtre. Méthode de `17-mesures-m8-0.md` §1 : 3 exécutions par fichier, **entrelacées** (`mp4_long`, `ts_cbr25_loop`, variante 0 de `hls_cmaf`, puis à nouveau), médiane retenue, charge à 1 min relevée avant chaque tour, jamais de reprise pour cause de charge. Espace de travail jetable sous `target/measure/engine-work`, retiré à la fin. Sorties brutes : `target/measure/raw/engine/`.
  - Scénario de navigation : ouverture, image 0 demandée dès `Ready` (`first_frame_ms`), fin de l'indexation (`index_ms`), puis 100 sauts (graine fixe), 200 pas avant depuis le quart, 200 pas arrière depuis la moitié (123 par sens sur les 250 images de `hls_cmaf`). Le 1er pas de chaque série est compté à part : 199 (122) pas mesurés. Le numéro incrusté de chaque image est contrôlé ; le banc s'arrête au premier écart.
  - `--variant 0` (nouveau) : la playlist maître locale `hls_cmaf/master.m3u8` est ouverte, puis sa variante 0 analysée (`analyze_variant`) ; les temps partent de cet appel. Les segments sont lus pendant l'indexation et en cache ensuite : la navigation porte sur des segments en cache.
- Critères :
  - PERF.MP4.OPEN.01 : 1re image de `mp4_long` < 1 000 ms ; `index_ms` de `mp4_long` < 10 % de celui de `ts_cbr25_loop` (même contenu en TS : `mp4_long` en est le remultiplexage, 5 750 images 720p25, 773 Mo). La 1re image comprend le contrôle du `moov` (`check_movie`, report de la Tâche 11).
  - PERF.MP4.NAV.01 : seuils du MVP sur `mp4_long` et sur la variante 0 de `hls_cmaf` : sauts p95 < 500 ms (PERF.SEEK.01), pas avant p95 < 100 ms (PERF.STEP.01), pas arrière p95 < 100 ms et max < 250 ms (PERF.STEP.02).

## 2. Résultats M8b (commit 475c80f)

| Exigence | Critère | Valeur | Seuil | Verdict |
|---|---|---|---|---|
| PERF.MP4.OPEN.01 | `mp4_long` 1re image (médiane de 3) | 40,5 ms | < 1 000 ms | tenu |
| PERF.MP4.OPEN.01 | `mp4_long` indexation, en % de celle de `ts_cbr25_loop` (médianes de 3) | **10,6 %** (66,2 contre 627,4 ms) | < 10 % | **échoué** |
| PERF.MP4.NAV.01 | `mp4_long` sauts p95 | 33,6 ms | < 500 ms | tenu |
| PERF.MP4.NAV.01 | `mp4_long` pas avant p95 | 3,0 ms | < 100 ms | tenu |
| PERF.MP4.NAV.01 | `mp4_long` pas arrière p95 ; max | 3,9 ms ; 36,3 ms | < 100 ms ; < 250 ms | tenu |
| PERF.MP4.NAV.01 | `hls_cmaf` v0 sauts p95 (segments en cache) | 11,4 ms | < 500 ms | tenu |
| PERF.MP4.NAV.01 | `hls_cmaf` v0 pas avant p95 | 0,5 ms | < 100 ms | tenu |
| PERF.MP4.NAV.01 | `hls_cmaf` v0 pas arrière p95 ; max | 0,7 ms ; 12,3 ms | < 100 ms ; < 250 ms | tenu |

Exécutions (décodage matériel VA-API dans les 9) :

| Tour (charge à 1 min) | `mp4_long` 1re image / index | `ts_cbr25_loop` 1re image / index | rapport | `hls_cmaf` v0 1re image / index |
|---|---|---|---|---|
| 1 (9,04) | 60,1 / 707,4 ms | 145,7 / 1 013,7 ms | 69,8 % | 38,6 / 38,6 ms |
| 2 (7,81) | 40,5 / 64,6 ms | 137,3 / 627,4 ms | 10,3 % | 35,3 / 35,4 ms |
| 3 (7,18) | 39,4 / 66,2 ms | 140,0 / 603,0 ms | 11,0 % | 35,1 / 35,1 ms |

Le 1er tour suit le banc de la fenêtre (charge 9,0) : les deux indexations y sont lentes (`mp4_long` 707 ms) ; la médiane l'écarte.

**PERF.MP4.OPEN.01, indexation : échoué de peu, dans les trois campagnes.** 12,8 %, 10,6 % puis 10,6 % (§4) ; une exécution isolée avant les campagnes (charge 5,0) donnait 63 contre 660 ms, soit 9,6 %. Pas de reprise pour cause de charge. Lecture : l'index du MP4 se construit à partir des tables, mais lit encore la tête de chaque échantillon (type d'image, point d'accès, images de tête : 5 750 lectures dispersées dans 773 Mo) ; une part fixe d'environ 30 ms (base temporaire, pistes, contrôle du `moov`) s'y ajoute, celle que montre la variante de `hls_cmaf` (250 images, 32 à 38 ms). Le TS, lu d'un trait depuis le cache de pages, s'indexe en 627,4 ms (médiane). Le contrôle du `moov` (`check_movie`) ne pèse rien ici (5 750 échantillons) ; au budget de 8 millions d'échantillons, voir §2.1. PERF.MP4.OPEN.01 reste `validated` : voir §2.2 pour la tentative d'optimisation (Ruling 44).

### 2.1 `check_movie` au budget de 8 millions d'échantillons (Ruling 47, report de la Tâche 11)

Test ignoré `check_movie_cost_at_sample_budget` (`crates/ma-bmff/tests/check_movie.rs`), en release : vidéo synthétique de 8 000 000 échantillons d'un octet (`Limits::max_samples`), décalages de composition d'un GOP I P B B (`ctts` non constante), synchrone 1 sur 8 ; fichier de 112 000 630 octets. Arbre, film et tables lus hors mesure ; `check_movie` seul, 3 exécutions.

```
timeout 1800 cargo test --release -p ma-bmff --test check_movie -- --ignored --nocapture check_movie_cost_at_sample_budget
check_movie : 8000000 échantillons, fichier de 112000630 octets ; 3 exécutions [214.2, 227.8, 240.4] ms, médiane 227.8 ms (28.5 ns par échantillon)
```

Coût avant la 1re image d'un film au budget maximal : **environ 0,23 s** (estimation de la Tâche 11 : 0,45 s, à 54 ns par échantillon sur `mp4_long`). Charge à 1 min au lancement : 0,33.

### 2.2 Optimisation tentée de l'indexation (Ruling 44), puis nouvelle mesure

- **Lectures groupées des têtes voisines** (dans l'esprit des lectures distantes groupées jusqu'à 1 Mio de la Tâche 17) : essai sur `mp4_long`, séries locales acceptant un écart de 256 Kio entre têtes (au plus 1 Mio par lecture) contre l'état actuel (une lecture de 4 Kio par tête quand les échantillons ne sont pas contigus). Trois paires alternées (charge 4,5 à 3,6) : indexation **65,2 / 92,9 / 67,3 ms** sans groupement contre **579,8 / 139,8 / 138,8 ms** avec. Les têtes de `mp4_long` sont espacées d'environ 120 Kio (une image 720p à 25 Mb/s) : grouper lit environ 30 fois plus d'octets que les têtes elles-mêmes, et la copie coûte plus que les appels `pread` évités (5 921 lectures de 4 Kio relevées par `strace`). **Essai abandonné**, code inchangé.
- **Schéma de la base en une seule transaction** (part fixe de chaque ouverture : environ 50 instructions validées une à une) : commité (02d917a) sur un premier essai de 3 paires qui semblait gagner 14 ms, puis **retiré** (7b030d8) : 4 paires alternées A/B ne montrent pas d'écart au-delà du bruit (`mp4_long` 65,6 / 72,3 / 69,9 / 67,6 ms sans, 70,0 / 63,3 / 66,7 / 66,9 ms avec ; part fixe de `hls_cmaf` v0 32 à 36 ms des deux côtés).
- **Nouvelle mesure** (`cargo xtask measure --only PERF.MP4.OPEN.01`, commit 7b030d8, copie propre, code de l'index identique à celui de la campagne du §2 ; charge 6,4 / 5,4 / 5,2 avant les tours) :

| Tour | `mp4_long` 1re image / index | `ts_cbr25_loop` 1re image / index | `hls_cmaf` v0 index |
|---|---|---|---|
| 1 | 55,6 / 138,4 ms | 143,4 / 1 098,8 ms | 35,0 ms |
| 2 | 42,8 / 65,3 ms | 135,2 / 619,0 ms | 38,8 ms |
| 3 | 40,1 / 65,5 ms | 138,6 / 630,8 ms | 39,8 ms |

  Médianes : 1re image **42,8 ms** (tenu) ; indexation 65,5 contre 630,8 ms, **10,4 %** (< 10 % : **échoué**). Une mesure intermédiaire au commit 39b96fb (avec le schéma en transaction ; charge 4,6 / 4,1 / 3,5) donnait 43,4 ms et 11,5 % (77,2 contre 669,9 ms).

`target/measure/results.json` ne garde plus que cette mesure : une passe `--only` sur un autre commit remplace le fichier. Les résultats de la campagne complète de 475c80f (§4.1) n'y sont plus, et le code a changé depuis. La campagne complète d'avant fusion (§3, commit 9785697) remplace le fichier.

**Bilan** : cinq mesures entre 10,4 et 12,8 %, une exécution isolée à 9,6 %. Le seuil n'est pas tenu ; PERF.MP4.OPEN.01 reste `validated`. Ce qui reste : environ 35 ms fixes (création de la base temporaire, pistes, contrôle du `moov`, communs à toute ouverture) et environ 30 ms pour les 5 750 têtes ; sur un fichier de cette taille, la part fixe seule fait déjà 5,5 % de l'indexation du TS.

## 3. Campagne complète avant fusion (commit 9785697)

Ruling 49 : campagne complète refaite après la vague de correction finale (16 commits) et les correctifs de la CI d'avant fusion, au commit 9785697, sur une copie propre (`dirty` faux). Commande : `timeout 7200 cargo xtask measure` (sans `--only`), 13 exigences de niveau `measure`. Méthode du §1, inchangée : fenêtre sous Xvfb (1920 × 1080), puis banc du moteur, 3 exécutions entrelacées, médiane, charge relevée, aucune reprise pour cause de charge. Résultats : `target/measure/results.json` (42 valeurs, date 2026-12-23T23:17:16Z).

### 3.1 MP4, fMP4 et CMAF (banc du moteur)

| Exigence | Critère | Valeur | Seuil | Verdict |
|---|---|---|---|---|
| PERF.MP4.OPEN.01 | `mp4_long` 1re image (médiane de 3) | 45,3 ms | < 1 000 ms | tenu |
| PERF.MP4.OPEN.01 | `mp4_long` indexation, en % de celle de `ts_cbr25_loop` (médianes de 3) | **11,1 %** (72,8 contre 657,0 ms) | < 10 % | **échoué** |
| PERF.MP4.NAV.01 | `mp4_long` sauts p95 | 32,2 ms | < 500 ms | tenu |
| PERF.MP4.NAV.01 | `mp4_long` pas avant p95 | 2,9 ms | < 100 ms | tenu |
| PERF.MP4.NAV.01 | `mp4_long` pas arrière p95 ; max | 3,4 ms ; 34,8 ms | < 100 ms ; < 250 ms | tenu |
| PERF.MP4.NAV.01 | `hls_cmaf` v0 sauts p95 (segments en cache) | 10,6 ms | < 500 ms | tenu |
| PERF.MP4.NAV.01 | `hls_cmaf` v0 pas avant p95 | 0,5 ms | < 100 ms | tenu |
| PERF.MP4.NAV.01 | `hls_cmaf` v0 pas arrière p95 ; max | 0,7 ms ; 12,2 ms | < 100 ms ; < 250 ms | tenu |

| Tour (charge à 1 min) | `mp4_long` 1re image / index | `ts_cbr25_loop` 1re image / index | rapport | `hls_cmaf` v0 1re image / index |
|---|---|---|---|---|
| 1 (8,1) | 46,1 / 685,6 ms | 140,6 / 1 025,5 ms | 66,9 % | 33,0 / 33,0 ms |
| 2 (6,85) | 38,0 / 63,0 ms | 149,3 / 657,0 ms | 9,6 % | 34,1 / 34,1 ms |
| 3 (6,3) | 45,3 / 72,8 ms | 150,1 / 647,6 ms | 11,2 % | 33,4 / 33,4 ms |

Décodage matériel (VA-API) dans les 9 exécutions. Comme au §2, le 1er tour suit le banc de la fenêtre et ses deux indexations sont lentes ; la médiane l'écarte. Indexation : 11,1 %, sixième mesure entre 10,4 et 12,8 % ; le tour 2 seul passe sous le seuil (9,6 %). **PERF.MP4.OPEN.01 reste `validated`** (§2.2). PERF.MP4.NAV.01 est tenu dans tous ses critères (`implemented`, couvert par la mesure).

### 3.2 Exigences du MVP et de M8a (banc de la fenêtre)

| Exigence | Critère | Valeur | Seuil | Verdict |
|---|---|---|---|---|
| PERF.OPEN.01 | `uhd_big` 1re image max (cache froid) | 382 ms | < 2 000 ms | tenu |
| PERF.OPEN.01 | saut au-delà de l'index, échecs | **1** | < 1 | **échoué** |
| PERF.SEEK.01 | `uhd_big` sauts p95 ; images fausses | 371 ms ; 0 | < 500 ms ; < 1 | tenu |
| PERF.SEEK.01 | sauts p95, décodage logiciel | 610 ms | publié | publié |
| PERF.STEP.01 | pas avant p95 ; images fausses ; à 100 % p95 | 70 ms ; 0 ; 79 ms | < 100 ms ; < 1 ; < 100 ms | tenu |
| PERF.STEP.02 | pas arrière p95 ; max ; images fausses | **101 ms** ; 162 ms ; 0 | < 100 ms ; < 250 ms ; < 1 | **échoué** (p95) |
| PERF.XFER.01 | octets par image max (Ajusté) ; transferts pleine résolution | 0,7 Mo ; 0 | < 4 Mo ; < 1 | tenu |
| PERF.MEM.01 | pic RSS | 1 340,0 Mo | < 2 000 Mo | tenu |
| PERF.NET.01 | NFS à 5 ms : 1re image, sauts, troncature | — | — | **manquant** |
| PERF.JOB.01 | réponse p95 pendant l'indexation ; pendant l'analyse (matériel) | 30 ms ; 59 ms | < 100 ms | tenu |
| PERF.JOB.01 | annulation max ; résultats partiels illisibles | 120 ms ; 0 | < 500 ms ; < 1 | tenu |
| PERF.JOB.01 | réponse p95 pendant l'indexation (logiciel) | 67 ms | < 100 ms | tenu |
| PERF.JOB.01 | réponse p95 pendant l'analyse (logiciel) | **102 ms** | < 100 ms | **échoué** |
| RPT.SCALE.01 | rapport de 5 millions de messages : affichage ; fin ; hausse mémoire | 73 ms ; 48 ms ; 69,8 Mo | < 1 000 ms ; < 1 000 ms ; < 200 Mo | tenu |
| PERF.OTT.OPEN.01 | arbre des 5 variantes max ; réponse de l'arbre p95 | 245 ms ; 27 ms | < 2 000 ms ; publié | tenu |
| PERF.OTT.SEEK.01 | saut hors cache p95 ; sans image ; pas en cache p95 ; saut en cache p95 | 298 ms ; 0 ; 77 ms ; 257 ms | < 1 000 ; < 1 ; < 100 ; < 500 ms | tenu |

- **PERF.OPEN.01, saut au-delà de l'index : échoué, nouveau.** Le saut « Aller à » vers l'image 61 000 pendant l'indexation de `uhd_big` (cache froid, index `running` au saut) n'a donné ni refus, ni indicateur d'attente (`goto-pending`), ni image en 180 s : saut perdu sans message. Les quatre campagnes précédentes donnaient 0 échec. Charge à 1,2 avant la série : pas une affaire de charge. Une passe de diagnostic (`--only PERF.OPEN.01`, même commit, résultats non retenus, `results.json` de la campagne remis ensuite) donne 0 échec (attente signalée, image à 6,3 s). Défaut intermittent, non reproduit, de l'application ou du banc ; la vague de correction finale ne touche ni `GotoField`, ni `gotoWait`, ni `beginNavigation`. Deux chemins y perdent un saut sans message : session ou vidéo nulle au moment de l'Entrée, et attente remplacée par une autre navigation (`beginNavigation`). À analyser après la fusion.
- **PERF.STEP.02 p95 : 101 ms, échoué de 1 ms.** Critère connu sensible à la charge (105 ms à la 1re campagne du §4, 94 et 91 ms ensuite).
- **PERF.JOB.01, logiciel pendant l'analyse : échoué**, 102 ms (147, 155 et 150 ms aux campagnes précédentes ; 184 ms à M7).
- **PERF.NET.01 manquant** : partage NFS non monté (montage privilégié, `cargo xtask measure --nfs-fstab-line`). Inchangé depuis M7.
- Charge à 1 min : 10,8 au lancement (fin de la CI), 1,2 à 3,5 avant les séries de la fenêtre (garde `waitCalm` : aucune attente), 1,6 à 2,3 avant les séries en décodage logiciel, 8,1 / 6,85 / 6,3 avant les tours du banc du moteur. Aucune reprise.
- Couverture par la mesure (`cargo xtask trace` avec les résultats de tests de la CI : 0 erreur, mesures valides pour HEAD) : exigences `implemented` de niveau `measure` couvertes, PERF.MP4.NAV.01, PERF.OTT.OPEN.01, PERF.OTT.SEEK.01, PERF.SEEK.01, PERF.MEM.01, PERF.XFER.01 et RPT.SCALE.01 ; **non couvertes** : PERF.OPEN.01 (saut au-delà de l'index perdu, ci-dessus) et PERF.NET.01 (NFS). `trace --release` : 14 erreurs, PERF.MP4.OPEN.01 (mesure en échec, `validated`) et MP4.DECL.01 à 06 (non implémentées).

## 4. Campagnes précédentes, non retenues

### 4.1 3e campagne, fenêtre (commit 475c80f)

| Exigence | Critère | Valeur | Seuil | Verdict |
|---|---|---|---|---|
| PERF.OPEN.01 | `uhd_big` 1re image max (cache froid) | 448 ms | < 2 000 ms | tenu |
| PERF.OPEN.01 | saut au-delà de l'index, échecs | 0 | < 1 | tenu |
| PERF.SEEK.01 | `uhd_big` sauts p95 ; images fausses | 371 ms ; 0 | < 500 ms ; < 1 | tenu |
| PERF.SEEK.01 | sauts p95, décodage logiciel | 664 ms | publié | publié |
| PERF.STEP.01 | pas avant p95 ; images fausses ; à 100 % p95 | 66 ms ; 0 ; 80 ms | < 100 ms ; < 1 ; < 100 ms | tenu |
| PERF.STEP.02 | pas arrière p95 ; max ; images fausses | 91 ms ; 162 ms ; 0 | < 100 ms ; < 250 ms ; < 1 | tenu |
| PERF.XFER.01 | octets par image max (Ajusté) ; transferts pleine résolution | 0,7 Mo ; 0 | < 4 Mo ; < 1 | tenu |
| PERF.MEM.01 | pic RSS | 1 270,6 Mo | < 2 000 Mo | tenu |
| PERF.NET.01 | NFS à 5 ms : 1re image, sauts, troncature | — | — | **manquant** |
| PERF.JOB.01 | réponse p95 pendant l'indexation ; pendant l'analyse (matériel) | 48 ms ; 47 ms | < 100 ms | tenu |
| PERF.JOB.01 | annulation max ; résultats partiels illisibles | 120 ms ; 0 | < 500 ms ; < 1 | tenu |
| PERF.JOB.01 | réponse p95 pendant l'indexation (logiciel) | 57 ms | < 100 ms | tenu |
| PERF.JOB.01 | réponse p95 pendant l'analyse (logiciel) | **150 ms** | < 100 ms | **échoué** |
| RPT.SCALE.01 | rapport de 5 millions de messages : affichage ; fin ; hausse mémoire | 92 ms ; 53 ms ; 71,0 Mo | < 1 000 ms ; < 1 000 ms ; < 200 Mo | tenu |
| PERF.OTT.OPEN.01 | arbre des 5 variantes max ; réponse de l'arbre p95 | 291 ms ; 27 ms | < 2 000 ms ; publié | tenu |
| PERF.OTT.SEEK.01 | saut hors cache p95 ; sans image ; pas en cache p95 ; saut en cache p95 | 314 ms ; 0 ; 63 ms ; 238 ms | < 1 000 ; < 1 ; < 100 ; < 500 ms | tenu |

- **PERF.NET.01 manquant** : le partage NFS de mesure (`packaging/ci/nfs-latency.sh`) demande un montage privilégié que la commande n'obtient pas sans le porteur (entrée `fstab` : `cargo xtask measure --nfs-fstab-line`). Inchangé depuis M7.
- **PERF.JOB.01, logiciel pendant l'analyse : échoué** dans les trois campagnes (147, 155 puis 150 ms). Ce critère, comme PERF.STEP.02, est connu sensible à la charge de la machine partagée (`14-mesures-m7.md` §8 : 184 ms dans la campagne de M7). Pas de reprise pour cause de charge.
- Charge à 1 min : 10,7 au lancement de la commande (fin d'une série de tests du pont), relevés ponctuels de 0,7 à 8,5 pendant les séries de la fenêtre (garde `waitCalm` : aucune attente signalée dans la sortie) ; 7,2 à 9,0 avant les tours du banc du moteur.

### 4.2 1re et 2e campagnes

**1re campagne (commit c608c2c).** Deux défauts du banc l'ont rendue incomplète, pas la charge :

- `mp4_long` et `ts_cbr25_loop` échouaient au contrôle des images (numéro de `ts_cbr25` répété 23 fois, période 250 et non 65 536) : corrigé dans `session_bench` (f2645b3).
- Ce contrôle corrigé, `mp4_long` échouait à l'image 1499 (`decode-ambiguous`) : **défaut de l'application**, pas du banc. Les raccords de la concaténation ont 22 PTS répétés ; l'index TS les départage (R20), l'index BMFF les gardait tels quels. Corrigé dans l'index BMFF (f7faebf, test `repeated_pts_get_unique_increasing_keys`).
- Les pas de `mp4_long` comptent 199 mesures pour 200 pas ; le minimum de 200 les laissait manquants (5f2a4c5).

Valeurs (charge 8,5 / 7,9 / 6,7 avant les tours) : `mp4_long` 1re image 45,9 ms, indexation **12,8 %** (82,7 contre 646,7 ms), sauts p95 33,1 ms ; `hls_cmaf` v0 sauts 10,9 ms, pas 0,6 et 0,7 ms, max arrière 12,6 ms. Fenêtre : PERF.STEP.02 p95 **105 ms** (échoué), PERF.JOB.01 logiciel pendant l'analyse **147 ms** (échoué), le reste tenu.

**2e campagne (commit 5f2a4c5)**, complète, invalidée par les commits suivants (formatage et `Cargo.lock` de `fuzz/`, contrat TS régénéré, `covers` d'un test : exigés par `cargo xtask ci`, ils retirent sa valeur de preuve à la mesure). Valeurs (charge 7,4 / 7,3 / 6,8 avant les tours) : `mp4_long` 1re image 40,5 ms, indexation **10,6 %** (69,2 contre 654,5 ms), sauts 33,4 ms, pas 3,0 et 3,6 ms, max arrière 33,0 ms ; `hls_cmaf` v0 11,0 / 0,6 / 0,7 / 12,6 ms. Fenêtre : PERF.STEP.02 p95 94 ms (tenu), PERF.JOB.01 logiciel pendant l'analyse **155 ms** (échoué), le reste tenu, PERF.NET.01 manquant.

## 5. Indexation de `mpts_long` contre la 0.9.0 (report de la Tâche 7)

Après la Tâche 7, `index_ms` de `mpts_long` était à +5,9 %. Mesure : `index_bench` (`cargo run --release -p ma-ts --example index_bench -- --file corpus/generated/mpts_long.ts --align-steps 200`), `main` à bdd9c23 (code de la 0.9.0, 7222010, plus un commit de documentation) construit dans un worktree temporaire (supprimé ensuite avec sa cible), 3 paires entrelacées, médiane.

| | 0.9.0 | branche (f2645b3) | rapport |
|---|---|---|---|
| `index_ms` (4198, 4170, 4242 / 4016, 4128, 4132) | 4 198 ms | 4 128 ms | **×0,98** |
| `db_bytes` brut (1re paire) | 195 550 256 | 187 473 920 | −4,1 % |

Charge à 1 min avant les paires : 4,15 ; 3,82 ; 3,46. L'écart de la Tâche 7 ne se retrouve pas : la branche indexe `mpts_long` aussi vite que la 0.9.0.

## 6. Brouillon pour les notes de version de fin de M8

- Lecture des fichiers ISO BMFF : MP4, MOV, M4A, fMP4 et CMAF (H.264 et HEVC), arbre des boîtes (onglet Boîtes), pistes, échantillons et fragments, contrôles de conformité du MP4 ; fragment seul (`.m4s`) ouvert avec son segment d'initialisation ; contenu chiffré (CENC) signalé, non décodé.
- HLS sur fMP4/CMAF (`EXT-X-MAP`), en plus du HLS sur TS de M8a ; événements `emsg` et ID3.
- Ouverture par URL d'un fichier TS ou MP4 servi par un serveur sans `HEAD`, sans longueur, qui lit les plages sans les annoncer (`Accept-Ranges` absent), ou qui ne lit pas les plages (jusqu'à 64 Mio) : retour sur la 0.9.0, « Ressource trop grande pour être lue d'un bloc » pour un TS d'un serveur local. Un fichier de plus de 64 Mio sur un serveur qui ignore les plages (`python -m http.server`, par exemple) reste refusé ; le message propose de le télécharger.
- MP4 dont des images ont le même instant de présentation (concaténations) : navigation sans « Image non identifiable ».
- Mesures : campagne complète refaite avant la fusion (§3, commit 9785697), absente de la 0.9.0. Hors seuil : indexation du MP4 à 11,1 % de celle du TS (< 10 % visé, PERF.MP4.OPEN.01 reste `validated`), PERF.STEP.02 p95 à 101 ms, PERF.JOB.01 en décodage logiciel pendant l'analyse à 102 ms, un saut au-delà de l'index perdu sans message (PERF.OPEN.01, intermittent, à analyser) ; PERF.NET.01 non mesuré (NFS).
