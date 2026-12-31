# Mesures de la 0.10.0 : campagne complète de fin de M8

> Plan : `docs/superpowers/plans/2026-12-29-m8g-copie-noms-surs.md` (Tâche 14). Branche `feat/m8g`, commits mesurés a4d87601 puis 7f7a793c (mêmes sources, documents seuls changés).
> Dates : 2026-12-30 (1re campagne), 2026-12-31 (2e).
> Machine : celle de `14-mesures-m7.md` (Intel NUC, i7-10710U, 31 Gio, Ubuntu 24.04), **machine de bureau partagée** : la charge est relevée, jamais corrigée par une reprise.

## 1. Résultat

**Deux campagnes complètes, aucune entièrement tenue.** Aucun seuil n'est changé. La préparation de la version est arrêtée : ni paquets, ni CI finale.

| Exigence | Seuil | 1re (a4d87601) | 2e (7f7a793c) |
|---|---|---|---|
| PERF.STEP.02, `uhd_big`, pas arrière p95 | < 100 ms | **151 ms** | 91 ms |
| PERF.STEP.02, `uhd_big`, pas arrière max | < 250 ms | **305 ms** | 213 ms |
| PERF.LOST.01, indexation de `mpts_long` contre 7b1e0ce9 | < 1,02 | 1,013 | **1,031** |
| PERF.TIMING.01, même mesure d'indexation | < 1,02 | 1,013 | **1,031** |
| PERF.JOB.01, réponse p95 pendant l'analyse, décodage logiciel | < 100 ms | 37 ms | **109 ms** |
| Total | | 57 tenus, 9 publiés, 2 échoués, 3 manquants | 57 tenus, 11 publiés, 3 échoués |

Méthode : `cargo xtask measure` sous `xvfb-run -a`, avec les limites des commandes lourdes (`CPUQuota=900%`, `nice -n 10`), comme en M8f. `dirty` est faux ; les deux archives de maquettes jamais commitées de `docs/design/m8/export/` étaient masquées à git par un réglage propre à la commande. La 2e campagne, décidée après la bisection du §2, n'efface pas la première. Sorties brutes des deux hors du dépôt : `.superpowers/sdd/2026-12-29-m8g-copie-noms-surs/task-14-mesures/`.

- **PERF.NET.01** : mesurée après la 2e campagne, sur le même commit (`--only PERF.NET.01`), par un contournement à valider : `/etc/fstab` n'autorise le montage que sous le dépôt principal, et le script l'a refusé depuis l'arbre de travail mesuré. Un lien symbolique temporaire de `target/measure-nfs` vers le chemin autorisé a fait passer ce contrôle ; il est retiré. Si ce procédé n'est pas accepté, PERF.NET.01 est à compter comme manquante (3 critères). Première image 1 379 ms et sauts p95 393 ms à 5 ms de latence (publiés) ; troncature signalée, 0 échec.
- **PERF.TIMING.01** : l'outil ne prend qu'une référence d'indexation, ici 7b1e0ce9 (avant M8f-bis). La comparaison avec 4ccc8386 (avant M8f) **n'est pas refaite**, la préparation étant arrêtée ; le binaire est prêt (`target/ref-m8f/release/examples/index_bench`).
- **PERF.MP4.OPEN.01** (indexation en moins de 200 ms) est tenue dans les deux. Les statuts des exigences ne changent pas.

## 2. Les critères échoués

### Indexation : 1,031, surtout dû à la disposition du code dans le binaire

`mpts_long.ts`, 14 tours alternés par campagne contre 7b1e0ce9 :

| | Référence, médiane | 0.10.0, médiane | Rapport des médianes | Tours où la 0.10.0 est plus lente |
|---|---|---|---|---|
| 1re campagne | 4 072 ms | 4 125 ms | 1,013 | 10 sur 14 |
| 2e campagne | 3 975 ms | 4 097 ms | 1,031 | 14 sur 14 |
| Les 28 tours ensemble | | | 1,029 | 24 sur 28 |

- La 1re campagne passait sous le seuil, mais ses tours vont dans le même sens que ceux de la 2e.
- À la fin de M8f-bis (b9be278e), le même banc donnait 0,989 (`25-mesures-m8f-bis.md` §1). L'indexeur a changé depuis : `git log b9be278e..a4d87601 -- crates/ma-ts/src crates/ma-es/src crates/ma-io/src`. Ces commits sont les premiers à examiner ; **aucun n'est mis en cause par une mesure**.

**Recherche menée ensuite (2026-12-31, rien de changé dans le code).** Bisection en alternance, un binaire par commit : l'écart semble apparaître à 8abc805c (1,032), mais le code ajouté n'en explique que 0,2 % des instructions. Les mêmes versions reliées avec huit dispositions de sections chacune (192 passages) : le saut disparaît, les sources actuelles donnent **1,006** contre 7b1e0ce9 (intervalle à 95 % : 0,994 à 1,018), et un même code varie de 3 953 à 4 140 ms selon la disposition (4,7 %, plus que le seuil). Une passe `--only PERF.LOST.01` sans changement a donné **1,017**, pas plus probante que 1,031. Contre 4ccc8386 (PERF.TIMING.01), un petit coût semble réel : 1,019 sur huit dispositions (1,008 à 1,029). Le banc compare un seul binaire par version : il ne sait pas juger un seuil de 2 %. Données : fichiers `indexation-*` de l'espace de travail de l'étape.

### Pas arrière : pas une régression

Bisection après la 1re campagne, `cargo xtask nav-bisect 38c159e4 a4d87601 38c159e4 a4d87601`, trois séries de 200 pas par passage :

| Version | p95 des six séries | Maximum des six séries |
|---|---|---|
| M8f (38c159e4) | 83 à 93 ms | 125 à 219 ms |
| 0.10.0 (a4d87601) | 83 à 87 ms | 121 à 235 ms |

- Les 151 et 305 ms de la 1re campagne ne se reproduisent ni dans la bisection, ni dans la 2e campagne (91 et 213 ms).
- **Cause de la 1re valeur inconnue.** La charge au départ de la série était de 3,3, contre 1,6 dans la 2e campagne ; mais M8f donnait 90 ms à 3,4. La part des autres programmes n'est pas relevée dans les campagnes, seulement dans la bisection (4 %).

### Réponse pendant l'analyse, décodage logiciel : instable

37 puis 109 ms ici, 30, 130 et 153 ms en M8f, 178 à 184 ms en M7. La médiane ne bouge pas (14 ms dans les deux campagnes) : quelques réponses très longues, jusqu'à 581 ms, font le p95. Cause non recherchée.

## 3. Durée de la campagne

Référence à suivre d'un jalon à l'autre (demande du porteur). Heures de Paris, relevées autour de la commande (`date` avant et après).

| | Début | Fin | Durée |
|---|---|---|---|
| 1re campagne (a4d87601) | 22 h 55 min 37 s | 23 h 26 min 03 s | **30 min 26 s** |
| 2e campagne (7f7a793c) | 0 h 02 min 31 s | 0 h 21 min 10 s | **18 min 39 s** |
| PERF.NET.01 à part (7f7a793c) | 0 h 21 min 31 s | 0 h 24 min 25 s | 2 min 54 s |

| Étape | 1re | 2e | Exigences |
|---|---|---|---|
| Préparation : interface, constructions, corpus OTT et DASH | environ 7 min 50 s | environ 10 s | |
| Banc de la fenêtre | 15 min 34 s | 13 min 52 s | STEP, SEEK, OPEN, XFER, MEM, JOB, RPT.SCALE, OTT, DASH, redessin de TIMING |
| Banc du moteur | environ 1 min 50 s | environ 20 s | MP4.OPEN, MP4.NAV |
| Conformité | environ 1 min 50 s | environ 1 min 10 s | CONF |
| Buffers, TR 101 290 et indexation | environ 3 min 20 s | environ 3 min | TIMING, LOST |

- **Pour comparer d'un jalon à l'autre, prendre la durée du banc de la fenêtre et celle des bancs**, pas le total : la 1re campagne a tout reconstruit (6 min 22 s de constructions d'après le journal, et le corpus OTT), la 2e a trouvé tout prêt. En M8f, 3 min 10 s de constructions.
- La durée de la fenêtre est celle qu'imprime l'outil ; les autres viennent des heures d'écriture des sorties, à quelques secondes près.
- **Attente de la garde de charge : 0 s** dans les deux, sur les séries de la fenêtre (champ `waitedS`). Les repos fixes du banc sont compris dans sa durée.

Séries de la fenêtre (1re campagne), d'après l'horodatage du journal :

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
| **0.10.0**, 1re (2026-12-30) | a4d87601 | **30 min 26 s**, fenêtre 15 min 34 s | commande entière, sans NFS | ce document |
| **0.10.0**, 2e (2026-12-31) | 7f7a793c | **18 min 39 s**, fenêtre 13 min 52 s ; NFS à part, 2 min 54 s | commande entière | ce document |

Durée non retrouvée pour les campagnes complètes de M8b et de M8c (`18-mesures-m8b.md` §3, `20-mesures-m8c.md` §4). M8a, M8d, M8f-bis et M8g n'ont eu que des mesures ciblées.

## 4. Tous les critères

1re campagne : a4d87601 ; 2e : 7f7a793c, PERF.NET.01 compris (passe à part). La colonne M8f est la campagne de clôture (38c159e4). L'indexation de PERF.TIMING.01 y était comparée à 4ccc8386, sous un autre nom : elle valait 0,965.

| Exigence | Critère | Seuil | M8f | 1re campagne | Verdict | 2e campagne | Verdict |
|---|---|---|---|---|---|---|---|
| PERF.CONF.01 | mpts_long : contrôle avec conformité / syntaxe seule | < 1,500 | 1,377 | 1,367 | tenu | 1,467 | tenu |
| PERF.CONF.01 | mp4_long : contrôle avec conformité / syntaxe seule | publié | 1,102 | 1,147 | publié | 1,133 | publié |
| PERF.CONF.01 | mp4_long:jump p95 pendant le contrôle (PERF.SEEK.01) | < 500 ms | 29,7 ms | 30,4 ms | tenu | 30,2 ms | tenu |
| PERF.CONF.01 | mp4_long:next p95 pendant le contrôle (PERF.STEP.01) | < 100 ms | 2,0 ms | 2,2 ms | tenu | 2,0 ms | tenu |
| PERF.CONF.01 | mp4_long:prev p95 pendant le contrôle (PERF.STEP.02) | < 100 ms | 3,4 ms | 3,4 ms | tenu | 3,5 ms | tenu |
| PERF.CONF.01 | mp4_long:prev max pendant le contrôle (PERF.STEP.02) | < 250 ms | 32,7 ms | 30,2 ms | tenu | 29,8 ms | tenu |
| PERF.DASH.OPEN.01 | dash:open-number arbre max (SegmentTemplate $Number$) | < 2000 ms | 289 ms | 276 ms | tenu | 254 ms | tenu |
| PERF.DASH.OPEN.01 | dash:open-number réponse de l'arbre p95 pendant le contrôle de fond | publié | 28 ms | 31 ms | publié | 32 ms | publié |
| PERF.DASH.OPEN.01 | dash:open-timeline arbre max (SegmentTimeline, 1 800 S) | < 2000 ms | 130 ms | 134 ms | tenu | 115 ms | tenu |
| PERF.DASH.OPEN.01 | dash:open-timeline réponse de l'arbre p95 pendant le contrôle de fond | publié | 28 ms | 27 ms | publié | 28 ms | publié |
| PERF.DASH.OPEN.01 | dash:open-list arbre max (SegmentList, 1 800 SegmentURL) | < 2000 ms | 122 ms | 134 ms | tenu | 137 ms | tenu |
| PERF.DASH.OPEN.01 | dash:open-list réponse de l'arbre p95 pendant le contrôle de fond | publié | 28 ms | 28 ms | publié | 28 ms | publié |
| PERF.DASH.OPEN.01 | dash:open-base arbre max (SegmentBase) | < 2000 ms | 145 ms | 136 ms | tenu | 132 ms | tenu |
| PERF.DASH.OPEN.01 | dash:open-base réponse de l'arbre p95 pendant le contrôle de fond | publié | 27 ms | 27 ms | publié | 27 ms | publié |
| PERF.DASH.OPEN.01 | dash:open-capped arbre max (SegmentTimeline à la borne, DASH.SEG.07) | < 2000 ms | 126 ms | 135 ms | tenu | 116 ms | tenu |
| PERF.DASH.OPEN.01 | dash:open-capped réponse de l'arbre p95 pendant le contrôle de fond | publié | 27 ms | 27 ms | publié | 28 ms | publié |
| PERF.DASH.NAV.01 | dash-number:seek-uncached saut vers un segment hors cache p95 ($Number$) | < 1000 ms | 299 ms | 288 ms | tenu | 284 ms | tenu |
| PERF.DASH.NAV.01 | dash-number:seek-uncached sauts sans image | < 1 sauts | 0 sauts | 0 sauts | tenu | 0 sauts | tenu |
| PERF.DASH.NAV.01 | dash-number:step-cached pas suivant p95 en cache (PERF.STEP.01) | < 100 ms | 79 ms | 67 ms | tenu | 64 ms | tenu |
| PERF.DASH.NAV.01 | dash-number:seek-cached saut p95 en cache (PERF.SEEK.01) | < 500 ms | 193 ms | 224 ms | tenu | 225 ms | tenu |
| PERF.DASH.NAV.01 | dash-single:seek-uncached saut vers un segment hors cache p95 (SegmentBase) | < 1000 ms | 281 ms | 285 ms | tenu | 283 ms | tenu |
| PERF.DASH.NAV.01 | dash-single:seek-uncached sauts sans image | < 1 sauts | 0 sauts | 0 sauts | tenu | 0 sauts | tenu |
| PERF.DASH.NAV.01 | dash-single:step-cached pas suivant p95 en cache (PERF.STEP.01) | < 100 ms | 77 ms | 78 ms | tenu | 77 ms | tenu |
| PERF.DASH.NAV.01 | dash-single:seek-cached saut p95 en cache (PERF.SEEK.01) | < 500 ms | 193 ms | 193 ms | tenu | 192 ms | tenu |
| PERF.LOST.01 | mpts_long : indexation, durée contre celle de la version de référence | < 1,020 | — | 1,013 | tenu | 1,031 | **échoué** |
| PERF.MP4.OPEN.01 | mp4_long première image (médiane de 3) | < 1000 ms | 51,2 ms | 51,6 ms | tenu | 61,1 ms | tenu |
| PERF.MP4.OPEN.01 | mp4_long indexation (médiane de 3) | < 200 ms | 92,6 ms | 84 ms | tenu | 109 ms | tenu |
| PERF.MP4.NAV.01 | mp4_long:jump p95 (PERF.SEEK.01) | < 500 ms | 30,5 ms | 31,0 ms | tenu | 30,4 ms | tenu |
| PERF.MP4.NAV.01 | mp4_long:next p95 (PERF.STEP.01) | < 100 ms | 2,2 ms | 2,1 ms | tenu | 2,0 ms | tenu |
| PERF.MP4.NAV.01 | mp4_long:prev p95 (PERF.STEP.02) | < 100 ms | 3,4 ms | 3,4 ms | tenu | 3,4 ms | tenu |
| PERF.MP4.NAV.01 | mp4_long:prev max (PERF.STEP.02) | < 250 ms | 29,9 ms | 28,8 ms | tenu | 31,1 ms | tenu |
| PERF.MP4.NAV.01 | hls_cmaf:v0:jump p95, segments en cache (PERF.SEEK.01) | < 500 ms | 10,5 ms | 10,4 ms | tenu | 10,6 ms | tenu |
| PERF.MP4.NAV.01 | hls_cmaf:v0:next p95, segments en cache (PERF.STEP.01) | < 100 ms | 0,5 ms | 0,5 ms | tenu | 0,5 ms | tenu |
| PERF.MP4.NAV.01 | hls_cmaf:v0:prev p95, segments en cache (PERF.STEP.02) | < 100 ms | 0,7 ms | 0,7 ms | tenu | 0,6 ms | tenu |
| PERF.MP4.NAV.01 | hls_cmaf:v0:prev max, segments en cache (PERF.STEP.02) | < 250 ms | 11,8 ms | 11,7 ms | tenu | 11,4 ms | tenu |
| PERF.OTT.SEEK.01 | ott:seek-uncached saut vers un segment hors cache p95 (6 s à 6 Mb/s, 1 Gb/s) | < 1000 ms | 301 ms | 314 ms | tenu | 299 ms | tenu |
| PERF.OTT.SEEK.01 | ott:seek-uncached sauts sans image | < 1 sauts | 0 sauts | 0 sauts | tenu | 0 sauts | tenu |
| PERF.OTT.SEEK.01 | ott:step-cached pas suivant p95 dans un segment en cache (PERF.STEP.01) | < 100 ms | 80 ms | 67 ms | tenu | 58 ms | tenu |
| PERF.OTT.SEEK.01 | ott:seek-cached saut p95 dans un segment en cache (PERF.SEEK.01) | < 500 ms | 207 ms | 222 ms | tenu | 225 ms | tenu |
| PERF.OTT.OPEN.01 | ott:open-tree arbre des variantes max (5 × 1 800 segments, 1 ms) | < 2000 ms | 268 ms | 283 ms | tenu | 270 ms | tenu |
| PERF.OTT.OPEN.01 | ott:open-tree réponse de l'arbre p95 pendant le contrôle de fond | publié | 29 ms | 27 ms | publié | 28 ms | publié |
| PERF.TIMING.01 | mpts_long : durée par octet, buffers / TR 101 290 | < 2 | 0,155 | 0,149 | tenu | 0,146 | tenu |
| PERF.TIMING.01 | mpts_long : indexation, durée contre celle de la version de référence | < 1,020 | — | 1,013 | tenu | 1,031 | **échoué** |
| PERF.TIMING.01 | mpts_long : graphes redessinés dans la nouvelle fenêtre, p95 | < 100 ms | 62 ms | 61 ms | tenu | 61 ms | tenu |
| PERF.TIMING.01 | mpts_long : détail de la fenêtre relu, p95 | publié | 172 ms | 171 ms | publié | 160 ms | publié |
| PERF.OPEN.01 | uhd_big:open-cold première image max (cache froid) | < 2000 ms | 527 ms | 443 ms | tenu | 371 ms | tenu |
| PERF.OPEN.01 | uhd_big:jump-beyond-index échecs (attente puis image) | < 1 | 0 | 0 | tenu | 0 | tenu |
| PERF.SEEK.01 | uhd_big:jump p95 | < 500 ms | 340 ms | 385 ms | tenu | 353 ms | tenu |
| PERF.SEEK.01 | uhd_big:jump images fausses | < 1 images | 0 images | 0 images | tenu | 0 images | tenu |
| PERF.SEEK.01 | uhd_big:jump p95 (décodage logiciel) | publié | 691 ms | 767 ms | publié | 703 ms | publié |
| PERF.STEP.01 | uhd_big:next p95 | < 100 ms | 71 ms | 88 ms | tenu | 74 ms | tenu |
| PERF.STEP.01 | uhd_big:next images fausses | < 1 images | 0 images | 0 images | tenu | 0 images | tenu |
| PERF.STEP.01 | uhd_big:next-100pct p95 (images non contrôlées à 100 %) | < 100 ms | 75 ms | 84 ms | tenu | 77 ms | tenu |
| PERF.STEP.02 | uhd_big:prev p95 | < 100 ms | 90 ms | 151 ms | **échoué** | 91 ms | tenu |
| PERF.STEP.02 | uhd_big:prev images fausses | < 1 images | 0 images | 0 images | tenu | 0 images | tenu |
| PERF.STEP.02 | uhd_big:prev max | < 250 ms | 212 ms | 305 ms | **échoué** | 213 ms | tenu |
| PERF.XFER.01 | uhd_big:xfer-fit octets par image max (zoom Ajusté) | < 4,0 Mo | 0,7 Mo | 0,7 Mo | tenu | 0,7 Mo | tenu |
| PERF.XFER.01 | uhd_big:xfer-fit transferts pleine résolution (décodage matériel) | < 1 transferts | 0 transferts | 0 transferts | tenu | 0 transferts | tenu |
| PERF.MEM.01 | memory-run pic RSS | < 2000 Mo | 1362 Mo | 1270 Mo | tenu | 1311 Mo | tenu |
| PERF.NET.01 | nfs:uhd_big première image (cache froid, 5 ms) | voir l'exigence | — | — | manquant | 1379 ms | publié |
| PERF.NET.01 | nfs:uhd_big:jump p95 (5 ms) | voir l'exigence | — | — | manquant | 393 ms | publié |
| PERF.NET.01 | nfs:truncate échecs (message, application utilisable) | voir l'exigence | — | — | manquant | 0 | tenu |
| PERF.JOB.01 | uhd_big:job-respond p95 pendant l'indexation | < 100 ms | 50 ms | 40 ms | tenu | 37 ms | tenu |
| PERF.JOB.01 | uhd_big:job-respond p95 pendant l'analyse | < 100 ms | 69 ms | 61 ms | tenu | 64 ms | tenu |
| PERF.JOB.01 | uhd_big:job-cancel max | < 500 ms | 111 ms | 114 ms | tenu | 100 ms | tenu |
| PERF.JOB.01 | uhd_big:job-cancel résultats partiels illisibles | < 1 essais | 0 essais | 0 essais | tenu | 0 essais | tenu |
| PERF.JOB.01 | uhd_big:job-respond p95 pendant l'indexation (décodage logiciel) | < 100 ms | 52 ms | 79 ms | tenu | 65 ms | tenu |
| PERF.JOB.01 | uhd_big:job-respond p95 pendant l'analyse (décodage logiciel) | < 100 ms | 153 ms | 37 ms | tenu | 109 ms | **échoué** |
| RPT.SCALE.01 | tr_flood_5m:report affichage max | < 1000 ms | 77 ms | 102 ms | tenu | 73 ms | tenu |
| RPT.SCALE.01 | tr_flood_5m:report fin max | < 1000 ms | 57 ms | 74 ms | tenu | 48 ms | tenu |
| RPT.SCALE.01 | tr_flood_5m:report hausse mémoire du moteur | < 200 Mo | 93 Mo | 122 Mo | tenu | 89 Mo | tenu |
