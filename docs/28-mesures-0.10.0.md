# Mesures de la 0.10.0 : campagne complète de fin de M8

> Plan : `docs/superpowers/plans/2026-12-29-m8g-copie-noms-surs.md` (Tâche 14). Branche `feat/m8g`, commits mesurés a4d87601, 7f7a793c (mêmes sources que le premier, documents seuls changés), 8c9b0993 (banc d'indexation et vignettes changés, §2), puis caeef1aa (même application ; départ au calme ajouté à l'outil).
> Dates : 2026-12-30 (1re campagne), 2026-12-31 (2e, la nuit ; 3e et 4e, le matin).
> Machine : celle de `14-mesures-m7.md` (Intel NUC, i7-10710U, 31 Gio, Ubuntu 24.04), **machine de bureau partagée** : la charge est relevée, jamais corrigée par une reprise.

## 1. Résultat

**La 4e campagne (caeef1aa) tient tous les critères : 60 tenus, 11 publiés, aucun échoué, aucun manquant.** Chacune des trois premières avait au moins un critère échoué. Aucun seuil n'est changé.

| Exigence | Seuil | 1re (a4d87601) | 2e (7f7a793c) | 3e (8c9b0993) | 4e (caeef1aa) |
|---|---|---|---|---|---|
| PERF.STEP.02, `uhd_big`, pas arrière p95 | < 100 ms | **151 ms** | 91 ms | **113 ms** | 95 ms |
| PERF.STEP.02, `uhd_big`, pas arrière max | < 250 ms | **305 ms** | 213 ms | **271 ms** | 137 ms |
| PERF.LOST.01, indexation de `mpts_long` contre 7b1e0ce9 | < 1,02 | 1,013 | **1,031** | 1,016 (nouveau banc) | 1,018 |
| PERF.TIMING.01, indexation de `mpts_long` | < 1,02 | 1,013 (contre 7b1e0ce9) | **1,031** (contre 7b1e0ce9) | **1,025** (contre 4ccc8386, nouveau banc) | 1,019 |
| PERF.JOB.01, réponse p95 pendant l'analyse, décodage logiciel | < 100 ms | 37 ms | **109 ms** | 81 ms | 46 ms |
| Total | | 57 tenus, 9 publiés, 2 échoués, 3 manquants | 57 tenus, 11 publiés, 3 échoués | 57 tenus, 11 publiés, 3 échoués | **60 tenus, 11 publiés** |

**À lire avec deux réserves.**

- **L'indexation passe de justesse, et son coût reste réel.** 1,019 (1,008 à 1,029) après 1,025 (1,016 à 1,035), avec le même code et le même banc : les deux intervalles se recouvrent et contiennent 1,02. Cette passe ne montre pas que le seuil est tenu. L'écart accepté par le porteur (§2) reste donc inscrit, et PERF.TIMING.01 reste `validated`.
- **Le pas arrière tient à 5 ms près, sur un poste calme** (charge de 1,6 au départ de la série). Il a échoué dans deux campagnes sur quatre, celles dont la série partait sous une charge de 2,6 et 3,3.

Méthode : `cargo xtask measure` sous `xvfb-run -a`, avec les limites des commandes lourdes (`CPUQuota=900%`, `nice -n 10`), comme en M8f. `dirty` est faux dans les quatre ; des archives de maquettes jamais commitées étaient masquées à git par un réglage propre à la commande. Chaque campagne a été décidée après l'étude des échecs de la précédente et ne l'efface pas. Sorties brutes hors du dépôt : `.superpowers/sdd/2026-12-29-m8g-copie-noms-surs/task-14-mesures/`.

- **PERF.NET.01**, 3e et 4e campagnes : mesurée **sans contournement**, avec le reste. `/etc/fstab` n'autorise le montage que sous le dépôt principal : les campagnes sont parties de là, sur le commit détaché. 4e : première image 731 ms, sauts p95 512 ms à 5 ms de latence (publiés ; 3e : 735 et 750 ms) ; troncature signalée, 0 échec. Ces valeurs remplacent celles de la 2e campagne (1 379 et 393 ms), prise par un lien symbolique que le porteur n'a pas retenu.
- **PERF.TIMING.01** : jusqu'à la 2e campagne, l'outil ne prenait qu'une référence d'indexation (7b1e0ce9) ; il compare maintenant à 4ccc8386, avant M8f, comme le demande l'exigence.
- **PERF.MP4.OPEN.01** (indexation en moins de 200 ms) est tenue dans les quatre.
- **Statuts** : passent à `implemented` PERF.STEP.01, PERF.STEP.02, PERF.JOB.01, PERF.MP4.OPEN.01, PERF.DASH.OPEN.01 et PERF.DASH.NAV.01. Mesures sous Xvfb : la campagne sur l'écran réel reste reportée (réponse du porteur, 2026-12-20, `05`).

## 2. Les critères échoués

### Indexation : un banc qui moyenne les dispositions, et un petit coût réel

`mpts_long.ts`, 14 tours alternés par campagne contre 7b1e0ce9 :

| | Référence, médiane | 0.10.0, médiane | Rapport des médianes | Tours où la 0.10.0 est plus lente |
|---|---|---|---|---|
| 1re campagne | 4 072 ms | 4 125 ms | 1,013 | 10 sur 14 |
| 2e campagne | 3 975 ms | 4 097 ms | 1,031 | 14 sur 14 |
| Les 28 tours ensemble | | | 1,029 | 24 sur 28 |

- La 1re campagne passait sous le seuil, mais ses tours vont dans le même sens que ceux de la 2e.
- À la fin de M8f-bis (b9be278e), le même banc donnait 0,989 (`25-mesures-m8f-bis.md` §1). L'indexeur a changé depuis : `git log b9be278e..a4d87601 -- crates/ma-ts/src crates/ma-es/src crates/ma-io/src`. Ces commits sont les premiers à examiner ; **aucun n'est mis en cause par une mesure**.

**Recherche menée ensuite (2026-12-31, rien de changé dans le code).** Bisection en alternance, un binaire par commit : l'écart semble apparaître à 8abc805c (1,032), mais le code ajouté n'en explique que 0,2 % des instructions. Les mêmes versions reliées avec huit dispositions de sections chacune (192 passages) : le saut disparaît, les sources actuelles donnent **1,006** contre 7b1e0ce9 (intervalle à 95 % : 0,994 à 1,018), et un même code varie de 3 953 à 4 140 ms selon la disposition (4,7 %, plus que le seuil). Une passe `--only PERF.LOST.01` sans changement a donné **1,017**, pas plus probante que 1,031. Contre 4ccc8386 (PERF.TIMING.01), un petit coût semble réel : 1,019 sur huit dispositions (1,008 à 1,029). Le banc comparait alors un seul binaire par version : il ne savait pas juger un seuil de 2 %. Données : fichiers `indexation-*` de l'espace de travail de l'étape.

**Banc changé (décision du porteur, 2026-12-31).** Méthode fixée avant la mesure (`xtask/src/measure/timing_bench.rs`) : chaque version est construite depuis les sources de son commit, par la même commande, et reliée dans huit ordres de sections (`mold --shuffle-sections`, graines 1 à 8) ; six tours alternés, chaque binaire une fois par tour (144 passages) ; médiane par disposition, moyenne des huit ; intervalle à 95 % d'après la dispersion entre dispositions. Seuil inchangé. Résultat de la 3e campagne :

| | Rapport | Intervalle à 95 % | Moyenne, ms | Dispositions, ms | Écart entre dispositions |
|---|---|---|---|---|---|
| 0.10.0 | | | 4 254 | 4 192 à 4 313 | 2,9 % |
| Contre 7b1e0ce9 (PERF.LOST.01) | **1,016**, tenu | 1,003 à 1,029 | 4 188 | 4 122 à 4 283 | 3,9 % |
| Contre 4ccc8386 (PERF.TIMING.01) | **1,025**, échoué | 1,016 à 1,035 | 4 149 | 4 118 à 4 192 | 1,8 % |

- **Le coût depuis M8f est réel** : l'intervalle exclut 1, et l'étude de la nuit donnait 1,019 (1,008 à 1,029) par la même méthode. Il est de l'ordre du seuil : 1,02 est dans les deux intervalles. Environ 100 ms sur 4,1 s.
- **4e campagne, même code** : 1,019 (1,008 à 1,029) contre 4ccc8386, 1,018 (1,006 à 1,029) contre 7b1e0ce9 ; 4 141 ms contre 4 065 et 4 069.
- M8f-bis y a une part probable (1,016 contre 7b1e0ce9, l'intervalle exclut 1) ; aucun commit n'est désigné.
- **Écart accepté par le porteur le 2026-12-31** : 1,025 (1,016 à 1,035) contre 4ccc8386, pour un seuil de 1,02. Critère échoué à cette campagne, seuil inchangé ; PERF.TIMING.01 revient à `validated`, inscrit dans `05`. Le 1,019 de la 4e campagne ne lève pas cet écart (§1).
- **Publication décidée par le porteur le 2026-12-31** : la 0.10.0 est publiée sans que la garde de livraison (`cargo xtask ci --release`) soit verte. Elle refuse PERF.TIMING.01, qui reste `validated` à cause de cet écart accepté.

### Pas arrière : pas une régression

Bisection après la 1re campagne, `cargo xtask nav-bisect 38c159e4 a4d87601 38c159e4 a4d87601`, trois séries de 200 pas par passage :

| Version | p95 des six séries | Maximum des six séries |
|---|---|---|
| M8f (38c159e4) | 83 à 93 ms | 125 à 219 ms |
| 0.10.0 (a4d87601) | 83 à 87 ms | 121 à 235 ms |

- Les 151 et 305 ms de la 1re campagne ne se reproduisent ni dans la bisection, ni dans la 2e campagne (91 et 213 ms).
- **Cause de la 1re valeur inconnue.** La charge au départ de la série était de 3,3, contre 1,6 dans la 2e campagne ; mais M8f donnait 90 ms à 3,4. La part des autres programmes n'est pas relevée dans les campagnes, seulement dans la bisection (4 %).

**3e campagne : 113 et 271 ms.** La correction des vignettes (ci-dessous) n'en est pas la cause : même binaire, interface sans puis avec elle, passages alternés le même matin, deux séries chacun :

| Interface | p95 des quatre séries | Maximum des quatre séries |
|---|---|---|
| Sans la correction | 127, 137, 136, 126 ms | 213, 209, 298, 161 ms |
| Avec | 117, 98, 131, 148 ms | 181, 137, 191, 260 ms |

- **Les deux dépassent 100 ms ce matin, alors que le code sans la correction donnait 83 à 87 ms la nuit.** Même application : c'est l'état du poste qui change (le relevé des fils, actif pendant ces passages, y ajoute environ 12 % d'un cœur). La charge au départ de la série était de 2,6 dans la 3e campagne, 3,3 dans la 1re, 1,6 dans la 2e, seule tenue : les deux campagnes échouées partaient juste après une dizaine de minutes de constructions. Cause précise non établie.
- La 3e campagne est plus lente un peu partout : indexation de `mpts_long` 4 % au-dessus de la nuit, sauts en décodage logiciel p95 1 078 ms contre 703. Ces sauts non plus ne viennent pas de la correction : 780, 778, 789 ms sans, 778, 789, 784 ms avec, en alternance.

**Règle de départ (décision du porteur, 2026-12-31), fixée avant la 4e campagne.** Tout est construit d'abord, bancs du moteur et binaires d'indexation compris. L'outil attend ensuite une charge à 1 min **sous 1,5**, juste avant le banc de la fenêtre, **au plus 15 min** ; passé ce délai il mesure quand même. La charge et l'attente sont écrites au journal, et chaque série garde sa charge de départ (`launchLoad`). Une seule campagne sous cette règle, sans reprise, aucun seuil changé.

**4e campagne, sous cette règle : tenu, 95 et 137 ms.** Tout était déjà en cache ; charge de 1,3 au départ du banc, sans attente, et de 1,6 au départ de la série.

### Réponse pendant l'analyse, décodage logiciel : cause trouvée et corrigée

37 puis 109 ms ici, 30, 130 et 153 ms en M8f, 178 à 184 ms en M7 ; médiane inchangée (14 ms), réponses jusqu'à 581 ms.

**Cause.** Les vignettes étaient demandées 150 ms après un pas, que son image soit affichée ou non. En logiciel, un lot de vignettes 4K occupe 6 à 7 processeurs. Un seul pas de plus de 150 ms lançait donc un lot avant sa propre image ; le lot ralentissait le pas suivant, qui dépassait 150 ms à son tour, et ainsi de suite : une fois entrée dans cet état, la navigation y restait plus de vingt secondes. Sur trois passes instrumentées (relevé du processeur par fil, appels de la page), 107 des 112 réponses de 100 ms ou plus pendant l'analyse ont un lot en cours ou demandé depuis moins de 1,5 s. La limite `CPUQuota=900%` des commandes lourdes s'y ajoute : le groupe est alors arrêté par moments (168 périodes sur 496 au relevé).

**Correction** (4cc9d0f7) : les 150 ms de repos courent une fois l'image du pas peinte (au plus 2 s d'attente). Au repos, les vignettes arrivent plus tard du seul temps d'affichage de l'image. Quatre passes avant et quatre après, alternées dans un ordre fixé d'avance :

| | Avant | Après |
|---|---|---|
| p95 pendant l'analyse, quatre passes | 180, 208, 167, 179 ms | 44, 59, 51, 51 ms |
| Maximum | 450, 436, 631, 632 ms | 146, 123, 181, 230 ms |
| Réponses de 100 ms ou plus | 41, 40, 35, 37 | 3, 4, 4, 8 |
| p95 pendant l'indexation | 107, 155, 48, 162 ms | 104, 74, 53, 173 ms |

- **Reste** : pendant l'indexation, une soixantaine de pas seulement, et le p95 se joue sur les trois plus lents, tous dans les deux premières secondes après l'ouverture (vignettes de l'ouverture, page qui démarre, index à plein débit). La correction n'y change rien de sûr : ce critère peut encore échouer d'une passe à l'autre.

## 3. Durée de la campagne

Référence à suivre d'un jalon à l'autre (demande du porteur). Heures de Paris, relevées autour de la commande (`date` avant et après).

| | Début | Fin | Durée |
|---|---|---|---|
| 1re campagne (a4d87601) | 22 h 55 min 37 s | 23 h 26 min 03 s | **30 min 26 s** |
| 2e campagne (7f7a793c) | 0 h 02 min 31 s | 0 h 21 min 10 s | **18 min 39 s** |
| PERF.NET.01 à part (7f7a793c) | 0 h 21 min 31 s | 0 h 24 min 25 s | 2 min 54 s |
| 3e campagne (8c9b0993), NFS compris | 8 h 57 min 28 s | 9 h 42 min 38 s | **45 min 10 s** |
| 4e campagne (caeef1aa), NFS compris | 10 h 51 min 52 s | 11 h 24 min 28 s | **32 min 36 s** |

| Étape | 1re | 2e | 3e | 4e | Exigences |
|---|---|---|---|---|---|
| Préparation : interface, constructions, corpus OTT et DASH | environ 7 min 50 s | environ 10 s | 8 min 51 s | 17 s, tout en cache | |
| Partage NFS : mise en place | | | 1 min 47 s | 1 min 45 s | NET |
| Banc de la fenêtre | 15 min 34 s | 13 min 52 s | 15 min 57 s, NFS compris | 16 min 17 s, NFS compris | STEP, SEEK, OPEN, XFER, MEM, JOB, RPT.SCALE, OTT, DASH, redessin de TIMING |
| Banc du moteur | environ 1 min 50 s | environ 20 s | 1 min 56 s, dont 1 min 31 s de construction | 25 s | MP4.OPEN, MP4.NAV |
| Conformité | environ 1 min 50 s | environ 1 min 10 s | 1 min 54 s, dont 40 s de construction | 1 min 12 s | CONF |
| Buffers et TR 101 290 ; indexation comprise jusqu'à la 2e | environ 3 min 20 s | environ 3 min | 47 s | 46 s | TIMING |
| Indexation : construction des 24 binaires | | | 1 min 46 s | en cache, comprise dans la préparation | LOST, TIMING |
| Indexation : 144 passages | | | 12 min 09 s | 11 min 53 s | LOST, TIMING |

- **Pour comparer d'un jalon à l'autre, prendre la durée du banc de la fenêtre et celle des bancs**, pas le total : la 1re campagne a tout reconstruit (6 min 22 s de constructions d'après le journal, et le corpus OTT), la 2e a trouvé tout prêt, la 3e est partie d'un dépôt sans dossier de construction, la 4e a tout trouvé en cache. Le nouveau banc d'indexation ajoute environ 11 min. En M8f, 3 min 10 s de constructions.
- La durée de la fenêtre est celle qu'imprime l'outil ; les autres viennent des heures d'écriture des sorties, à quelques secondes près.
- **Attente de la garde de charge : 0 s** dans les quatre, sur les séries de la fenêtre (champ `waitedS`). Les repos fixes du banc sont compris dans sa durée.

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
| **0.10.0**, 3e (2026-12-31) | 8c9b0993 | **45 min 10 s**, fenêtre 15 min 57 s | commande entière, NFS et indexation sur huit dispositions | ce document |
| **0.10.0**, 4e (2026-12-31) | caeef1aa | **32 min 36 s**, fenêtre 16 min 17 s | commande entière, NFS et indexation sur huit dispositions | ce document |

Durée non retrouvée pour les campagnes complètes de M8b et de M8c (`18-mesures-m8b.md` §3, `20-mesures-m8c.md` §4). M8a, M8d, M8f-bis et M8g n'ont eu que des mesures ciblées.

## 4. Tous les critères

1re campagne : a4d87601 ; 2e : 7f7a793c, PERF.NET.01 compris (passe à part, contournement non retenu) ; 3e : 8c9b0993, d'un seul tenant. La colonne M8f est la campagne de clôture (38c159e4). L'indexation de PERF.TIMING.01 y était comparée à 4ccc8386, sous un autre nom : elle valait 0,965.

| Exigence | Critère | Seuil | M8f | 1re campagne | Verdict | 2e campagne | Verdict | 3e campagne | Verdict | 4e campagne | Verdict |
|---|---|---|---|---|---|---|---|---|---|---|---|
| PERF.CONF.01 | mpts_long : contrôle avec conformité / syntaxe seule | < 1,500 | 1,377 | 1,367 | tenu | 1,467 | tenu | 1,359 | tenu | 1,418 | tenu |
| PERF.CONF.01 | mp4_long : contrôle avec conformité / syntaxe seule | publié | 1,102 | 1,147 | publié | 1,133 | publié | 1,198 | publié | 1,174 | publié |
| PERF.CONF.01 | mp4_long:jump p95 pendant le contrôle (PERF.SEEK.01) | < 500 ms | 29,7 ms | 30,4 ms | tenu | 30,2 ms | tenu | 32,8 ms | tenu | 31,2 ms | tenu |
| PERF.CONF.01 | mp4_long:next p95 pendant le contrôle (PERF.STEP.01) | < 100 ms | 2,0 ms | 2,2 ms | tenu | 2,0 ms | tenu | 2,8 ms | tenu | 2,2 ms | tenu |
| PERF.CONF.01 | mp4_long:prev p95 pendant le contrôle (PERF.STEP.02) | < 100 ms | 3,4 ms | 3,4 ms | tenu | 3,5 ms | tenu | 3,8 ms | tenu | 3,5 ms | tenu |
| PERF.CONF.01 | mp4_long:prev max pendant le contrôle (PERF.STEP.02) | < 250 ms | 32,7 ms | 30,2 ms | tenu | 29,8 ms | tenu | 36,5 ms | tenu | 33,3 ms | tenu |
| PERF.DASH.OPEN.01 | dash:open-number arbre max (SegmentTemplate $Number$) | < 2000 ms | 289 ms | 276 ms | tenu | 254 ms | tenu | 267 ms | tenu | 264 ms | tenu |
| PERF.DASH.OPEN.01 | dash:open-number réponse de l'arbre p95 pendant le contrôle de fond | publié | 28 ms | 31 ms | publié | 32 ms | publié | 28 ms | publié | 28 ms | publié |
| PERF.DASH.OPEN.01 | dash:open-timeline arbre max (SegmentTimeline, 1 800 S) | < 2000 ms | 130 ms | 134 ms | tenu | 115 ms | tenu | 149 ms | tenu | 144 ms | tenu |
| PERF.DASH.OPEN.01 | dash:open-timeline réponse de l'arbre p95 pendant le contrôle de fond | publié | 28 ms | 27 ms | publié | 28 ms | publié | 28 ms | publié | 27 ms | publié |
| PERF.DASH.OPEN.01 | dash:open-list arbre max (SegmentList, 1 800 SegmentURL) | < 2000 ms | 122 ms | 134 ms | tenu | 137 ms | tenu | 137 ms | tenu | 126 ms | tenu |
| PERF.DASH.OPEN.01 | dash:open-list réponse de l'arbre p95 pendant le contrôle de fond | publié | 28 ms | 28 ms | publié | 28 ms | publié | 27 ms | publié | 27 ms | publié |
| PERF.DASH.OPEN.01 | dash:open-base arbre max (SegmentBase) | < 2000 ms | 145 ms | 136 ms | tenu | 132 ms | tenu | 151 ms | tenu | 166 ms | tenu |
| PERF.DASH.OPEN.01 | dash:open-base réponse de l'arbre p95 pendant le contrôle de fond | publié | 27 ms | 27 ms | publié | 27 ms | publié | 28 ms | publié | 28 ms | publié |
| PERF.DASH.OPEN.01 | dash:open-capped arbre max (SegmentTimeline à la borne, DASH.SEG.07) | < 2000 ms | 126 ms | 135 ms | tenu | 116 ms | tenu | 131 ms | tenu | 162 ms | tenu |
| PERF.DASH.OPEN.01 | dash:open-capped réponse de l'arbre p95 pendant le contrôle de fond | publié | 27 ms | 27 ms | publié | 28 ms | publié | 28 ms | publié | 27 ms | publié |
| PERF.DASH.NAV.01 | dash-number:seek-uncached saut vers un segment hors cache p95 ($Number$) | < 1000 ms | 299 ms | 288 ms | tenu | 284 ms | tenu | 302 ms | tenu | 301 ms | tenu |
| PERF.DASH.NAV.01 | dash-number:seek-uncached sauts sans image | < 1 sauts | 0 sauts | 0 sauts | tenu | 0 sauts | tenu | 0 sauts | tenu | 0 sauts | tenu |
| PERF.DASH.NAV.01 | dash-number:step-cached pas suivant p95 en cache (PERF.STEP.01) | < 100 ms | 79 ms | 67 ms | tenu | 64 ms | tenu | 77 ms | tenu | 72 ms | tenu |
| PERF.DASH.NAV.01 | dash-number:seek-cached saut p95 en cache (PERF.SEEK.01) | < 500 ms | 193 ms | 224 ms | tenu | 225 ms | tenu | 206 ms | tenu | 225 ms | tenu |
| PERF.DASH.NAV.01 | dash-single:seek-uncached saut vers un segment hors cache p95 (SegmentBase) | < 1000 ms | 281 ms | 285 ms | tenu | 283 ms | tenu | 313 ms | tenu | 301 ms | tenu |
| PERF.DASH.NAV.01 | dash-single:seek-uncached sauts sans image | < 1 sauts | 0 sauts | 0 sauts | tenu | 0 sauts | tenu | 0 sauts | tenu | 0 sauts | tenu |
| PERF.DASH.NAV.01 | dash-single:step-cached pas suivant p95 en cache (PERF.STEP.01) | < 100 ms | 77 ms | 78 ms | tenu | 77 ms | tenu | 75 ms | tenu | 65 ms | tenu |
| PERF.DASH.NAV.01 | dash-single:seek-cached saut p95 en cache (PERF.SEEK.01) | < 500 ms | 193 ms | 193 ms | tenu | 192 ms | tenu | 208 ms | tenu | 208 ms | tenu |
| PERF.LOST.01 | mpts_long : indexation, durée contre celle de la version de référence | < 1,020 | — | 1,013 | tenu | 1,031 | **échoué** | 1,016 | tenu | 1,018 | tenu |
| PERF.MP4.OPEN.01 | mp4_long première image (médiane de 3) | < 1000 ms | 51,2 ms | 51,6 ms | tenu | 61,1 ms | tenu | 68,8 ms | tenu | 61,5 ms | tenu |
| PERF.MP4.OPEN.01 | mp4_long indexation (médiane de 3) | < 200 ms | 92,6 ms | 84 ms | tenu | 109 ms | tenu | 103 ms | tenu | 125 ms | tenu |
| PERF.MP4.NAV.01 | mp4_long:jump p95 (PERF.SEEK.01) | < 500 ms | 30,5 ms | 31,0 ms | tenu | 30,4 ms | tenu | 33,3 ms | tenu | 31,8 ms | tenu |
| PERF.MP4.NAV.01 | mp4_long:next p95 (PERF.STEP.01) | < 100 ms | 2,2 ms | 2,1 ms | tenu | 2,0 ms | tenu | 2,8 ms | tenu | 2,4 ms | tenu |
| PERF.MP4.NAV.01 | mp4_long:prev p95 (PERF.STEP.02) | < 100 ms | 3,4 ms | 3,4 ms | tenu | 3,4 ms | tenu | 3,5 ms | tenu | 3,6 ms | tenu |
| PERF.MP4.NAV.01 | mp4_long:prev max (PERF.STEP.02) | < 250 ms | 29,9 ms | 28,8 ms | tenu | 31,1 ms | tenu | 34,1 ms | tenu | 31,6 ms | tenu |
| PERF.MP4.NAV.01 | hls_cmaf:v0:jump p95, segments en cache (PERF.SEEK.01) | < 500 ms | 10,5 ms | 10,4 ms | tenu | 10,6 ms | tenu | 10,9 ms | tenu | 10,9 ms | tenu |
| PERF.MP4.NAV.01 | hls_cmaf:v0:next p95, segments en cache (PERF.STEP.01) | < 100 ms | 0,5 ms | 0,5 ms | tenu | 0,5 ms | tenu | 0,5 ms | tenu | 0,5 ms | tenu |
| PERF.MP4.NAV.01 | hls_cmaf:v0:prev p95, segments en cache (PERF.STEP.02) | < 100 ms | 0,7 ms | 0,7 ms | tenu | 0,6 ms | tenu | 0,8 ms | tenu | 0,7 ms | tenu |
| PERF.MP4.NAV.01 | hls_cmaf:v0:prev max, segments en cache (PERF.STEP.02) | < 250 ms | 11,8 ms | 11,7 ms | tenu | 11,4 ms | tenu | 12,3 ms | tenu | 12,2 ms | tenu |
| PERF.OTT.SEEK.01 | ott:seek-uncached saut vers un segment hors cache p95 (6 s à 6 Mb/s, 1 Gb/s) | < 1000 ms | 301 ms | 314 ms | tenu | 299 ms | tenu | 319 ms | tenu | 315 ms | tenu |
| PERF.OTT.SEEK.01 | ott:seek-uncached sauts sans image | < 1 sauts | 0 sauts | 0 sauts | tenu | 0 sauts | tenu | 0 sauts | tenu | 0 sauts | tenu |
| PERF.OTT.SEEK.01 | ott:step-cached pas suivant p95 dans un segment en cache (PERF.STEP.01) | < 100 ms | 80 ms | 67 ms | tenu | 58 ms | tenu | 96 ms | tenu | 67 ms | tenu |
| PERF.OTT.SEEK.01 | ott:seek-cached saut p95 dans un segment en cache (PERF.SEEK.01) | < 500 ms | 207 ms | 222 ms | tenu | 225 ms | tenu | 210 ms | tenu | 224 ms | tenu |
| PERF.OTT.OPEN.01 | ott:open-tree arbre des variantes max (5 × 1 800 segments, 1 ms) | < 2000 ms | 268 ms | 283 ms | tenu | 270 ms | tenu | 283 ms | tenu | 267 ms | tenu |
| PERF.OTT.OPEN.01 | ott:open-tree réponse de l'arbre p95 pendant le contrôle de fond | publié | 29 ms | 27 ms | publié | 28 ms | publié | 28 ms | publié | 32 ms | publié |
| PERF.TIMING.01 | mpts_long : durée par octet, buffers / TR 101 290 | < 2 | 0,155 | 0,149 | tenu | 0,146 | tenu | 0,149 | tenu | 0,147 | tenu |
| PERF.TIMING.01 | mpts_long : indexation, durée contre celle de la version de référence | < 1,020 | — | 1,013 | tenu | 1,031 | **échoué** | 1,025 | **échoué** | 1,019 | tenu |
| PERF.TIMING.01 | mpts_long : graphes redessinés dans la nouvelle fenêtre, p95 | < 100 ms | 62 ms | 61 ms | tenu | 61 ms | tenu | 66 ms | tenu | 63 ms | tenu |
| PERF.TIMING.01 | mpts_long : détail de la fenêtre relu, p95 | publié | 172 ms | 171 ms | publié | 160 ms | publié | 195 ms | publié | 185 ms | publié |
| PERF.OPEN.01 | uhd_big:open-cold première image max (cache froid) | < 2000 ms | 527 ms | 443 ms | tenu | 371 ms | tenu | 386 ms | tenu | 397 ms | tenu |
| PERF.OPEN.01 | uhd_big:jump-beyond-index échecs (attente puis image) | < 1 | 0 | 0 | tenu | 0 | tenu | 0 | tenu | 0 | tenu |
| PERF.SEEK.01 | uhd_big:jump p95 | < 500 ms | 340 ms | 385 ms | tenu | 353 ms | tenu | 402 ms | tenu | 372 ms | tenu |
| PERF.SEEK.01 | uhd_big:jump images fausses | < 1 images | 0 images | 0 images | tenu | 0 images | tenu | 0 images | tenu | 0 images | tenu |
| PERF.SEEK.01 | uhd_big:jump p95 (décodage logiciel) | publié | 691 ms | 767 ms | publié | 703 ms | publié | 1078 ms | publié | 779 ms | publié |
| PERF.STEP.01 | uhd_big:next p95 | < 100 ms | 71 ms | 88 ms | tenu | 74 ms | tenu | 78 ms | tenu | 77 ms | tenu |
| PERF.STEP.01 | uhd_big:next images fausses | < 1 images | 0 images | 0 images | tenu | 0 images | tenu | 0 images | tenu | 0 images | tenu |
| PERF.STEP.01 | uhd_big:next-100pct p95 (images non contrôlées à 100 %) | < 100 ms | 75 ms | 84 ms | tenu | 77 ms | tenu | 85 ms | tenu | 82 ms | tenu |
| PERF.STEP.02 | uhd_big:prev p95 | < 100 ms | 90 ms | 151 ms | **échoué** | 91 ms | tenu | 113 ms | **échoué** | 95 ms | tenu |
| PERF.STEP.02 | uhd_big:prev images fausses | < 1 images | 0 images | 0 images | tenu | 0 images | tenu | 0 images | tenu | 0 images | tenu |
| PERF.STEP.02 | uhd_big:prev max | < 250 ms | 212 ms | 305 ms | **échoué** | 213 ms | tenu | 271 ms | **échoué** | 137 ms | tenu |
| PERF.XFER.01 | uhd_big:xfer-fit octets par image max (zoom Ajusté) | < 4,0 Mo | 0,7 Mo | 0,7 Mo | tenu | 0,7 Mo | tenu | 0,7 Mo | tenu | 0,7 Mo | tenu |
| PERF.XFER.01 | uhd_big:xfer-fit transferts pleine résolution (décodage matériel) | < 1 transferts | 0 transferts | 0 transferts | tenu | 0 transferts | tenu | 0 transferts | tenu | 0 transferts | tenu |
| PERF.MEM.01 | memory-run pic RSS | < 2000 Mo | 1362 Mo | 1270 Mo | tenu | 1311 Mo | tenu | 1276 Mo | tenu | 1286 Mo | tenu |
| PERF.NET.01 | nfs:uhd_big première image (cache froid, 5 ms) | voir l'exigence | — | — | manquant | 1379 ms | publié | 735 ms | publié | 731 ms | publié |
| PERF.NET.01 | nfs:uhd_big:jump p95 (5 ms) | voir l'exigence | — | — | manquant | 393 ms | publié | 750 ms | publié | 512 ms | publié |
| PERF.NET.01 | nfs:truncate échecs (message, application utilisable) | voir l'exigence | — | — | manquant | 0 | tenu | 0 | tenu | 0 | tenu |
| PERF.JOB.01 | uhd_big:job-respond p95 pendant l'indexation | < 100 ms | 50 ms | 40 ms | tenu | 37 ms | tenu | 36 ms | tenu | 35 ms | tenu |
| PERF.JOB.01 | uhd_big:job-respond p95 pendant l'analyse | < 100 ms | 69 ms | 61 ms | tenu | 64 ms | tenu | 46 ms | tenu | 44 ms | tenu |
| PERF.JOB.01 | uhd_big:job-cancel max | < 500 ms | 111 ms | 114 ms | tenu | 100 ms | tenu | 127 ms | tenu | 128 ms | tenu |
| PERF.JOB.01 | uhd_big:job-cancel résultats partiels illisibles | < 1 essais | 0 essais | 0 essais | tenu | 0 essais | tenu | 0 essais | tenu | 0 essais | tenu |
| PERF.JOB.01 | uhd_big:job-respond p95 pendant l'indexation (décodage logiciel) | < 100 ms | 52 ms | 79 ms | tenu | 65 ms | tenu | 48 ms | tenu | 45 ms | tenu |
| PERF.JOB.01 | uhd_big:job-respond p95 pendant l'analyse (décodage logiciel) | < 100 ms | 153 ms | 37 ms | tenu | 109 ms | **échoué** | 81 ms | tenu | 46 ms | tenu |
| RPT.SCALE.01 | tr_flood_5m:report affichage max | < 1000 ms | 77 ms | 102 ms | tenu | 73 ms | tenu | 77 ms | tenu | 66 ms | tenu |
| RPT.SCALE.01 | tr_flood_5m:report fin max | < 1000 ms | 57 ms | 74 ms | tenu | 48 ms | tenu | 61 ms | tenu | 57 ms | tenu |
| RPT.SCALE.01 | tr_flood_5m:report hausse mémoire du moteur | < 200 Mo | 93 Mo | 122 Mo | tenu | 89 Mo | tenu | 90 Mo | tenu | 127 Mo | tenu |
