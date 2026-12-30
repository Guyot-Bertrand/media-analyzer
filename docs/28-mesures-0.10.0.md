# Mesures de la 0.10.0 : campagne complète de fin de M8

> Plan : `docs/superpowers/plans/2026-12-29-m8g-copie-noms-surs.md` (Tâche 14). Branche `feat/m8g`, commit mesuré a4d87601.
> Date : 2026-12-30.
> Machine : celle de `14-mesures-m7.md` (Intel NUC, i7-10710U, 31 Gio, Ubuntu 24.04), **machine de bureau partagée** : la charge est relevée, jamais corrigée par une reprise.

## 1. Résultat

**PERF.STEP.02 échoue** : pas arrière sur `uhd_big`, p95 **151 ms** (seuil 100) et maximum **305 ms** (seuil 250). La préparation de la version est arrêtée là : ni paquets, ni CI finale. Aucun seuil n'est changé, aucune reprise n'a été faite.

Une seule campagne, `cargo xtask measure` sous `xvfb-run -a`, avec les limites des commandes lourdes (`CPUQuota=900%`, `nice -n 10`), comme en M8f. `dirty` est faux ; les deux archives de maquettes jamais commitées de `docs/design/m8/export/` étaient masquées à git par un réglage propre à la commande. Critères : **57 tenus, 9 publiés sans seuil, 2 échoués, 3 manquants**. Sorties brutes hors du dépôt : `.superpowers/sdd/2026-12-29-m8g-copie-noms-surs/task-14-mesures/`.

- **PERF.NET.01** manque : partage NFS non monté, comme en M8f (module noyau `nfsd` absent).
- **PERF.LOST.01** : 1,013 contre 7b1e0ce9, pour un seuil de 1,02 : tenu.
- **PERF.TIMING.01** : son critère d'indexation a été mesuré contre la même référence 7b1e0ce9, l'outil n'en prenant qu'une. La comparaison avec 4ccc8386 (avant M8f) **n'est pas refaite** ; le binaire est prêt (`target/ref-m8f/release/examples/index_bench`).
- **PERF.MP4.OPEN.01** (indexation en moins de 200 ms) et **PERF.JOB.01** (décodage logiciel compris, échoué en M8f) sont tenus. Les statuts des exigences ne changent pas tant que la campagne n'est pas close.

## 2. PERF.STEP.02 : ce que disent les sorties

| `uhd_big`, pas arrière, 200 pas | M8f (38c159e4) | 0.10.0 (a4d87601) |
|---|---|---|
| p50 / p95 / max | 70 / 90 / 212 ms | 89 / 151 / 305 ms |
| Pas de 100 ms ou plus | 6 | 61 |
| Charge à 1 min, début et fin | 3,41 et 2,39 | 3,30 et 2,66 |
| `request_frame` p95 / max | 23 / 28 ms | 37 / 98 ms |
| `frame_data` p95 / max | 67 / 96 ms | 90 / 150 ms |
| `request_thumbnails` p95 / max | 22 / 54 ms | 69 / 133 ms |

- **La médiane monte aussi**, à charge semblable : ce n'est pas seulement quelques pas isolés. Le p95 des appels au moteur monte aussi. Le pas avant monte moins (p95 de 71 à 88 ms), le saut de même (340 à 385 ms) : tenus.
- **Cause non établie.** Deux explications restent possibles :
  - une régression : M8f-bis a changé le décodage et le bandeau d'images entre les deux campagnes (`git log 38c159e4..a4d87601 -- crates/ma-decode app/src/video app/src/components/VideoView`) ;
  - la dispersion connue de ce critère : 83 à 170 ms au p95 en M7 pour un code équivalent (`14-mesures-m7.md` §12), 90 à 105 ms en M8f.
- **Pour trancher** : `cargo xtask nav-bisect 38c159e4 a4d87601 38c159e4 a4d87601`, qui alterne les deux versions. Non lancé.

## 3. Durée de la campagne

Référence à suivre d'un jalon à l'autre (demande du porteur). Heures de Paris, relevées autour de la commande (`date` avant et après).

| | Début | Fin | Durée |
|---|---|---|---|
| **Campagne entière** (a4d87601) | 22 h 55 min 37 s | 23 h 26 min 03 s | **30 min 26 s** |

| Étape | Durée | Exigences |
|---|---|---|
| Préparation : interface, constructions, corpus OTT et DASH | environ 7 min 50 s | |
| Banc de la fenêtre | 15 min 34 s | STEP, SEEK, OPEN, XFER, MEM, JOB, RPT.SCALE, OTT, DASH, redessin de TIMING |
| Banc du moteur (dont 1 min 27 s de construction) | environ 1 min 50 s | MP4.OPEN, MP4.NAV |
| Conformité (dont 38 s de construction) | environ 1 min 50 s | CONF |
| Buffers, TR 101 290 et indexation (dont 16 s de construction) | environ 3 min 20 s | TIMING, LOST |

- La durée de la fenêtre est celle qu'imprime l'outil ; les autres viennent des heures d'écriture des sorties, à quelques secondes près.
- **Attente de la garde de charge : 0 s**, sur les séries de la fenêtre (champ `waitedS`). Les repos fixes du banc sont compris dans sa durée.
- Constructions : 6 min 22 s d'après le journal, le dossier `target/measure` ayant été vidé avant. En M8f, 3 min 10 s : une bonne part de l'écart entre les deux campagnes vient de là, pas des mesures.

Séries de la fenêtre, d'après l'horodatage du journal :

| Série | Durée |
|---|---|
| `uhd_big` : pas avant, pas arrière, sauts | 13 s, 42 s, 28 s |
| `uhd_big` : pas avant à 200 ms, pas avant à 100 % | 41 s, 12 s |
| `uhd_big` : ouverture à froid | 1 min 34 s |
| `uhd_big` : annulation, transferts | 18 s, 6 s |
| `tr_flood_5m` : rapport | 1 min 36 s |
| OTT : ouverture, navigation | 6 s, 35 s |
| DASH : ouvertures (cinq), navigation (deux) | 32 s, 1 min 09 s |
| `mpts_long` : fenêtre de l'onglet Timing | 41 s |
| Décodage logiciel : réponse, sauts | 54 s, 55 s |

Le reste du banc est fait d'ouvertures, d'indexations et de repos entre les séries.

### Campagnes passées

Seulement celles dont la durée est écrite ou relevée. Elles ne mesurent pas toutes la même chose : le nombre d'exigences grandit avec les jalons.

| Campagne | Commit | Durée | Ce qu'elle couvre | Source |
|---|---|---|---|---|
| M7, 2e partie (2026-12-19) | dfb577b | 16 min (13 h 13 à 13 h 29) | banc de la fenêtre | `14-mesures-m7.md` §8 |
| M7, écran réel (2026-12-19) | 137d8ad | 23 min (23 h 22 à 23 h 45), dont 14 de séries | commande entière | `14-mesures-m7.md` §10 |
| 0.8.0 (2026-12-20) | fe1a856 | 14 min (23 h 39 à 23 h 53) | séries seules | `14-mesures-m7.md` §13 |
| M8f, 1re (2026-12-29) | 46e6a3e5 | 17 min | commande entière, sans l'indexation comparée | `24-mesures-m8f.md` §1 |
| M8f, 2e (2026-12-29) | 57c1b34e | 23 min | commande entière, sans l'indexation comparée | `24-mesures-m8f.md` §1 |
| M8f, clôture (2026-12-29) | 38c159e4 | 22 min 43 s (12 h 17 min 04 s à 12 h 39 min 47 s), fenêtre 14 min 48 s | commande entière | relevés `charge.txt` et journal conservés |
| **0.10.0** (2026-12-30) | a4d87601 | **30 min 26 s**, fenêtre 15 min 34 s | commande entière | ce document |

Durée non retrouvée pour les campagnes complètes de M8b et de M8c (`18-mesures-m8b.md` §3, `20-mesures-m8c.md` §4). M8a, M8d, M8f-bis et M8g n'ont eu que des mesures ciblées.

## 4. Tous les critères

La colonne M8f est la campagne de clôture (38c159e4). L'indexation de PERF.TIMING.01 y était comparée à 4ccc8386, sous un autre nom : elle valait 0,965.

| Exigence | Critère | Seuil | M8f | 0.10.0 | Verdict |
|---|---|---|---|---|---|
| PERF.CONF.01 | mpts_long : contrôle avec conformité / syntaxe seule | < 1,500 | 1,377 | 1,367 | tenu |
| PERF.CONF.01 | mp4_long : contrôle avec conformité / syntaxe seule | publié | 1,102 | 1,147 | publié |
| PERF.CONF.01 | mp4_long:jump p95 pendant le contrôle (PERF.SEEK.01) | < 500 ms | 29,7 ms | 30,4 ms | tenu |
| PERF.CONF.01 | mp4_long:next p95 pendant le contrôle (PERF.STEP.01) | < 100 ms | 2,0 ms | 2,2 ms | tenu |
| PERF.CONF.01 | mp4_long:prev p95 pendant le contrôle (PERF.STEP.02) | < 100 ms | 3,4 ms | 3,4 ms | tenu |
| PERF.CONF.01 | mp4_long:prev max pendant le contrôle (PERF.STEP.02) | < 250 ms | 32,7 ms | 30,2 ms | tenu |
| PERF.DASH.OPEN.01 | dash:open-number arbre max (SegmentTemplate $Number$) | < 2000 ms | 289 ms | 276 ms | tenu |
| PERF.DASH.OPEN.01 | dash:open-number réponse de l'arbre p95 pendant le contrôle de fond | publié | 28 ms | 31 ms | publié |
| PERF.DASH.OPEN.01 | dash:open-timeline arbre max (SegmentTimeline, 1 800 S) | < 2000 ms | 130 ms | 134 ms | tenu |
| PERF.DASH.OPEN.01 | dash:open-timeline réponse de l'arbre p95 pendant le contrôle de fond | publié | 28 ms | 27 ms | publié |
| PERF.DASH.OPEN.01 | dash:open-list arbre max (SegmentList, 1 800 SegmentURL) | < 2000 ms | 122 ms | 134 ms | tenu |
| PERF.DASH.OPEN.01 | dash:open-list réponse de l'arbre p95 pendant le contrôle de fond | publié | 28 ms | 28 ms | publié |
| PERF.DASH.OPEN.01 | dash:open-base arbre max (SegmentBase) | < 2000 ms | 145 ms | 136 ms | tenu |
| PERF.DASH.OPEN.01 | dash:open-base réponse de l'arbre p95 pendant le contrôle de fond | publié | 27 ms | 27 ms | publié |
| PERF.DASH.OPEN.01 | dash:open-capped arbre max (SegmentTimeline à la borne, DASH.SEG.07) | < 2000 ms | 126 ms | 135 ms | tenu |
| PERF.DASH.OPEN.01 | dash:open-capped réponse de l'arbre p95 pendant le contrôle de fond | publié | 27 ms | 27 ms | publié |
| PERF.DASH.NAV.01 | dash-number:seek-uncached saut vers un segment hors cache p95 ($Number$) | < 1000 ms | 299 ms | 288 ms | tenu |
| PERF.DASH.NAV.01 | dash-number:seek-uncached sauts sans image | < 1 sauts | 0 sauts | 0 sauts | tenu |
| PERF.DASH.NAV.01 | dash-number:step-cached pas suivant p95 en cache (PERF.STEP.01) | < 100 ms | 79 ms | 67 ms | tenu |
| PERF.DASH.NAV.01 | dash-number:seek-cached saut p95 en cache (PERF.SEEK.01) | < 500 ms | 193 ms | 224 ms | tenu |
| PERF.DASH.NAV.01 | dash-single:seek-uncached saut vers un segment hors cache p95 (SegmentBase) | < 1000 ms | 281 ms | 285 ms | tenu |
| PERF.DASH.NAV.01 | dash-single:seek-uncached sauts sans image | < 1 sauts | 0 sauts | 0 sauts | tenu |
| PERF.DASH.NAV.01 | dash-single:step-cached pas suivant p95 en cache (PERF.STEP.01) | < 100 ms | 77 ms | 78 ms | tenu |
| PERF.DASH.NAV.01 | dash-single:seek-cached saut p95 en cache (PERF.SEEK.01) | < 500 ms | 193 ms | 193 ms | tenu |
| PERF.LOST.01 | mpts_long : indexation, durée contre celle de la version de référence | < 1,020 | — | 1,013 | tenu |
| PERF.MP4.OPEN.01 | mp4_long première image (médiane de 3) | < 1000 ms | 51,2 ms | 51,6 ms | tenu |
| PERF.MP4.OPEN.01 | mp4_long indexation (médiane de 3) | < 200 ms | 92,6 ms | 84 ms | tenu |
| PERF.MP4.NAV.01 | mp4_long:jump p95 (PERF.SEEK.01) | < 500 ms | 30,5 ms | 31,0 ms | tenu |
| PERF.MP4.NAV.01 | mp4_long:next p95 (PERF.STEP.01) | < 100 ms | 2,2 ms | 2,1 ms | tenu |
| PERF.MP4.NAV.01 | mp4_long:prev p95 (PERF.STEP.02) | < 100 ms | 3,4 ms | 3,4 ms | tenu |
| PERF.MP4.NAV.01 | mp4_long:prev max (PERF.STEP.02) | < 250 ms | 29,9 ms | 28,8 ms | tenu |
| PERF.MP4.NAV.01 | hls_cmaf:v0:jump p95, segments en cache (PERF.SEEK.01) | < 500 ms | 10,5 ms | 10,4 ms | tenu |
| PERF.MP4.NAV.01 | hls_cmaf:v0:next p95, segments en cache (PERF.STEP.01) | < 100 ms | 0,5 ms | 0,5 ms | tenu |
| PERF.MP4.NAV.01 | hls_cmaf:v0:prev p95, segments en cache (PERF.STEP.02) | < 100 ms | 0,7 ms | 0,7 ms | tenu |
| PERF.MP4.NAV.01 | hls_cmaf:v0:prev max, segments en cache (PERF.STEP.02) | < 250 ms | 11,8 ms | 11,7 ms | tenu |
| PERF.OTT.SEEK.01 | ott:seek-uncached saut vers un segment hors cache p95 (6 s à 6 Mb/s, 1 Gb/s) | < 1000 ms | 301 ms | 314 ms | tenu |
| PERF.OTT.SEEK.01 | ott:seek-uncached sauts sans image | < 1 sauts | 0 sauts | 0 sauts | tenu |
| PERF.OTT.SEEK.01 | ott:step-cached pas suivant p95 dans un segment en cache (PERF.STEP.01) | < 100 ms | 80 ms | 67 ms | tenu |
| PERF.OTT.SEEK.01 | ott:seek-cached saut p95 dans un segment en cache (PERF.SEEK.01) | < 500 ms | 207 ms | 222 ms | tenu |
| PERF.OTT.OPEN.01 | ott:open-tree arbre des variantes max (5 × 1 800 segments, 1 ms) | < 2000 ms | 268 ms | 283 ms | tenu |
| PERF.OTT.OPEN.01 | ott:open-tree réponse de l'arbre p95 pendant le contrôle de fond | publié | 29 ms | 27 ms | publié |
| PERF.TIMING.01 | mpts_long : durée par octet, buffers / TR 101 290 | < 2 | 0,155 | 0,149 | tenu |
| PERF.TIMING.01 | mpts_long : indexation, durée contre celle de la version de référence | < 1,020 | — | 1,013 | tenu |
| PERF.TIMING.01 | mpts_long : graphes redessinés dans la nouvelle fenêtre, p95 | < 100 ms | 62 ms | 61 ms | tenu |
| PERF.TIMING.01 | mpts_long : détail de la fenêtre relu, p95 | publié | 172 ms | 171 ms | publié |
| PERF.OPEN.01 | uhd_big:open-cold première image max (cache froid) | < 2000 ms | 527 ms | 443 ms | tenu |
| PERF.OPEN.01 | uhd_big:jump-beyond-index échecs (attente puis image) | < 1 | 0 | 0 | tenu |
| PERF.SEEK.01 | uhd_big:jump p95 | < 500 ms | 340 ms | 385 ms | tenu |
| PERF.SEEK.01 | uhd_big:jump images fausses | < 1 images | 0 images | 0 images | tenu |
| PERF.SEEK.01 | uhd_big:jump p95 (décodage logiciel) | publié | 691 ms | 767 ms | publié |
| PERF.STEP.01 | uhd_big:next p95 | < 100 ms | 71 ms | 88 ms | tenu |
| PERF.STEP.01 | uhd_big:next images fausses | < 1 images | 0 images | 0 images | tenu |
| PERF.STEP.01 | uhd_big:next-100pct p95 (images non contrôlées à 100 %) | < 100 ms | 75 ms | 84 ms | tenu |
| PERF.STEP.02 | uhd_big:prev p95 | < 100 ms | 90 ms | 151 ms | **échoué** |
| PERF.STEP.02 | uhd_big:prev images fausses | < 1 images | 0 images | 0 images | tenu |
| PERF.STEP.02 | uhd_big:prev max | < 250 ms | 212 ms | 305 ms | **échoué** |
| PERF.XFER.01 | uhd_big:xfer-fit octets par image max (zoom Ajusté) | < 4,0 Mo | 0,7 Mo | 0,7 Mo | tenu |
| PERF.XFER.01 | uhd_big:xfer-fit transferts pleine résolution (décodage matériel) | < 1 transferts | 0 transferts | 0 transferts | tenu |
| PERF.MEM.01 | memory-run pic RSS | < 2000 Mo | 1362 Mo | 1270 Mo | tenu |
| PERF.NET.01 | nfs:uhd_big première image (cache froid, 5 ms) | voir l'exigence | — | — | manquant |
| PERF.NET.01 | nfs:uhd_big:jump p95 (5 ms) | voir l'exigence | — | — | manquant |
| PERF.NET.01 | nfs:truncate échecs (message, application utilisable) | voir l'exigence | — | — | manquant |
| PERF.JOB.01 | uhd_big:job-respond p95 pendant l'indexation | < 100 ms | 50 ms | 40 ms | tenu |
| PERF.JOB.01 | uhd_big:job-respond p95 pendant l'analyse | < 100 ms | 69 ms | 61 ms | tenu |
| PERF.JOB.01 | uhd_big:job-cancel max | < 500 ms | 111 ms | 114 ms | tenu |
| PERF.JOB.01 | uhd_big:job-cancel résultats partiels illisibles | < 1 essais | 0 essais | 0 essais | tenu |
| PERF.JOB.01 | uhd_big:job-respond p95 pendant l'indexation (décodage logiciel) | < 100 ms | 52 ms | 79 ms | tenu |
| PERF.JOB.01 | uhd_big:job-respond p95 pendant l'analyse (décodage logiciel) | < 100 ms | 153 ms | 37 ms | tenu |
| RPT.SCALE.01 | tr_flood_5m:report affichage max | < 1000 ms | 77 ms | 102 ms | tenu |
| RPT.SCALE.01 | tr_flood_5m:report fin max | < 1000 ms | 57 ms | 74 ms | tenu |
| RPT.SCALE.01 | tr_flood_5m:report hausse mémoire du moteur | < 200 Mo | 93 Mo | 122 Mo | tenu |
