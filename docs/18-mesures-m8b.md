# Mesures de M8b : MP4, MOV, fMP4 et CMAF

> Spec : `docs/superpowers/specs/2026-12-19-m8-ott-mp4-design.md` (critères de performance du MP4). Plan : `docs/superpowers/plans/2026-12-21-m8b-mp4.md` (Tâche 21). Branche `feat/m8b`, commit mesuré : 475c80f (campagne retenue, la 3e ; les deux premières au §4).
> Date : 2026-12-23.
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

**PERF.MP4.OPEN.01, indexation : échoué de peu, dans les trois campagnes.** 12,8 %, 10,6 % puis 10,6 % (§4) ; une exécution isolée avant les campagnes (charge 5,0) donnait 63 contre 660 ms, soit 9,6 %. Pas de reprise pour cause de charge. Lecture : l'index du MP4 se construit à partir des tables, mais lit encore la tête de chaque échantillon (type d'image, point d'accès, images de tête : 5 750 lectures dispersées dans 773 Mo) ; une part fixe d'environ 30 ms (base temporaire, pistes, contrôle du `moov`) s'y ajoute, celle que montre la variante de `hls_cmaf` (250 images, 32 à 38 ms). Le TS, lu d'un trait depuis le cache de pages, s'indexe en 0,65 s. Le contrôle du `moov` (`check_movie`) ne pèse rien ici (5 750 échantillons ; environ 0,45 s à 8 millions, Tâche 11). PERF.MP4.OPEN.01 reste `validated`.

## 3. Campagne complète : exigences du MVP et de M8a (commit 475c80f)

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

## 4. Campagnes précédentes, non retenues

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
- Ouverture par URL d'un fichier TS ou MP4 servi par un serveur qui ne lit pas les plages, sans `HEAD` ou sans longueur (retour sur la 0.9.0 : « Ressource trop grande pour être lue d'un bloc » pour un TS d'un serveur local) ; au-delà de 64 Mio sans plages, message qui propose de télécharger le fichier.
- MP4 dont des images ont le même instant de présentation (concaténations) : navigation sans « Image non identifiable ».
- Mesures : campagne complète refaite (§3), absente de la 0.9.0.
