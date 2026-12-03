# Mesures de M2b : espace de travail, alignement multi-pistes, registre de formats

> Plan : `docs/superpowers/plans/2026-11-09-mvp-m2b-espace-de-travail.md` (Tâche 13). Branche `mvp/m2b-espace-de-travail`.
> Date : 2026-11-11 ; remesure D4 du 2026-11-12 (§2.6). Suite de `07-mesures-m2a.md`.
> Machine de référence : Intel NUC, i7-10710U (12 fils), 31 Gio de RAM, GPU Intel Comet Lake UHD, pilote iHD **non libre** (VPP présente), Ubuntu 24.04, FFmpeg 6.1.
> Fichiers : `uhd_big` (TS HEVC Main 10, 3840×2160, 50 i/s, 62 000 images, 4 056 183 096 octets, SPTS sans piste audio) et `mpts_long` (TS de **1 h**, 6 programmes, chacun H.264 320×180 à 25 i/s + MPEG-1 Layer II + AC-3, 90 000 images par programme, 1 598 916 312 octets).
> Référence M2a : remesurée **dans la même session** (décision D4), depuis un worktree à `177fedd` (`git worktree add ../ma-m2a 177fedd`, retiré à la fin), en séries alternées avec M2b.
> Mesures sur **disque local, cache de pages chaud**, base de travail dans `target/work` (même disque). JSON bruts : `target/bench/m2b/` (non versionné, voir §9).

## 1. Verdict

**M2b est implémenté. Navigation non dégradée en VA-API, d'après la remesure D4 du 2026-11-12 (§2.6). Le rapport de 1,25 du pas arrière p95 relevé le 2026-11-11 (16,45 ms contre 13,15 ms, séries non appariées) était un artefact de quantile : le nombre de pas de plus de 15 ms est le même pour les deux versions (87 pour M2a, 86 pour M2b, sur 9 exécutions chacune), et le p95 de 200 pas tombe à la frontière d'un paquet lent d'environ 5 % des pas. Le pas arrière n'est plus une condition de fusion. En logiciel, la remesure est non concluante (machine perturbée) ; le verdict de la Tâche 13 (rapport ≤ 1,08) est maintenu.**

- **Remesure D4 du 2026-11-12** (§2.6) : 3 paires de séries VA-API au calme, appariées. Rapports par paire, sur les médianes du p95 : saut **1,01 / 1,02 / 0,99**, pas arrière **1,17 / 1,00 / 1,04**. Le critère strict de 07 §2.1 n'est pas applicable (une seule série VA-API sur 6 le satisfait) : la décision s'appuie sur la distribution complète des pas. Les autres points ci-dessous viennent de la mesure du 2026-11-11 et restent valables (saut, pas avant, 1res images, mémoire).

- **Saut et pas avant** (D4, `uhd_big`) : rapports M2b / M2a des médianes du p95 entre **0,98 et 1,02**, en VA-API comme en logiciel (§2).
- **Séries non appariées** (mesure du 2026-11-11) : les séries VA-API retenues ne forment pas une paire. Celle de M2a vient de la 2e paire, celle de M2b de la 3e (§2.2). À paire égale, le pas arrière donnait **1,25, 1,23 et 1,08** (paires 1 à 3). La remesure du 2026-11-12 (§2.6) lève cette incertitude : des paires appariées, et la même distribution de pas lents des deux côtés.
- **Pas arrière p95** (mesure du 2026-11-11) : 1,25 en VA-API (+3,3 ms), 1,08 en logiciel. L'écart allait dans le même sens dans les 4 paires de séries VA-API (1,08 à 1,25 dans les 3 premières, 1,68 dans la 4e, écartée pour la charge), et la mesure variait jusqu'à 1,73 au sein d'une même série. **La remesure du 2026-11-12 (§2.6) montre que ce rapport est un artefact de quantile** (H3 confirmée), et non une régression. La valeur reste très loin du seuil de 100 ms de PERF.STEP.02.
- **1re image sous écriture** (PERF.OPEN.01, moteur) : sur `uhd_big`, **200–207 ms** contre 192–196 ms pour M2a (rapport 1,04). Sur `mpts_long`, l'écrivain est saturé (file 16/16) : **137–155 ms** contre **127 ms** pour M2a. Le rapport vaut 1,16 (147,4 / 126,9) > 1,10, mais il repose sur **une seule** exécution M2a retenue. Il est publié comme **régression possible** (§3). Les deux restent loin du seuil de 2 s.
- **Indexation de `mpts_long` deux fois plus lente** : 4,28–4,36 s contre 2,24 s pour M2a. L'écrivain y travaille 4,2 s sur 4,3 s, et la contre-pression (C14) freine l'indexeur. Sur `uhd_big` (sans pistes), l'indexation ne bouge pas (§3).
- **Mémoire bornée** : 13,3 à 13,8 octets par image en mémoire (≤ 16). La mémoire ne croît plus avec les PCR. Pour 1 h de MPTS, M2b n'est pas plus sobre que M2a. **Au calme, M2b prend environ +10 Mio de plus que M2a** : 74,2 Mio contre 64,3 Mio, une exécution chacun à 13 h 21 (70,5 à 74,9 Mio avec `index_bench`). C'est l'effet d'un socle constant (caches SQLite, file d'écriture). La mémoire de M2b **dépend de la charge** : sous charge, elle tombe à 52,9–56,2 Mio. L'explication par le remplissage de la file d'écriture est une hypothèse : `max_queue` n'a pas été relevé sous charge. Celle de M2a n'en dépend pas (64,3 à 66,2 Mio sous charge). Les deux versions ne se comparent donc que dans les mêmes conditions (§4.1). Sur 24 h, la projection donne environ **0,2 Go** pour un MPTS de 6 programmes, contre 1,9 Go en M2a. En contrepartie, la **base sur disque pèse environ 195 Mo par heure** pour ce MPTS, soit environ 4,7 Go par 24 h (§4).
- **5 millions de messages** (RPT.SCALE.01, moteur) : pages en 0,11 à 0,18 ms, compteurs et groupes en 0,1 à 0,2 ms, **+101 Mio** de VmHWM (le pic est atteint avant la reconstruction de la recherche, qui ne l'augmente pas). La recherche d'un mot fréquent prend 140 à 200 ms. **Un mot fréquent combiné à un PID rare prend 0,64 à 0,82 s** (1,07 s sur la machine chargée) (§5).
- **Alignement** : exact sur le corpus (tests des Tâches 8 et 9). Environ **365 000 unités par seconde** indexées sur `mpts_long`. `aligned` coûte **0,13 à 0,27 ms au p95** par appel, près d'une épissure comme loin d'elle (§6).
- **Machine chargée** : un build Gradle/Kotlin d'un autre projet a occupé la machine de 13 h 52 jusqu'à la fin de la CI, à 18 h 35 (charge de 3 à 15, `java` jusqu'à 590 %). Sur 8 séries VA-API lancées (4 paires de séries), 2 sont retenues, une par version, et elles ne sont pas de la même paire de séries. En logiciel, la seule paire lancée est retenue en entier. Les mesures de temps prévues après 16 h n'ont pas toutes pu être refaites au calme (§9).
- `mpts_long` dure **1 h** et non 2 h (C3 : la génération à 2 h aurait pris environ 66 min). **La borne haute de 2 h du domaine cible est extrapolée** linéairement à partir de 1 h : voir §4.4.

## 2. Navigation face à M2a (D4)

### 2.1 Protocole

```
# M2b (branche) et M2a (worktree ../ma-m2a à 177fedd), même banc (engine_bench identique hors libération du verrou partagé)
cargo build --release -p ma-ffmpeg --features ma-ffmpeg/ffmpeg6 --example engine_bench
MA_WORK_DIR=target/work target/release/examples/engine_bench --file ~/media-analyzer-corpus/generated/uhd_big.ts \
    --mode auto|sw --view fit:1920x1080 --dwell-ms 0 --progressive --json <out>
```

Protocole de 07 §2.1 (graine fixe) : `open_progressive`, 1re image, fin de l'indexation, 100 sauts aléatoires, 200 pas avant depuis total/4, 200 pas arrière depuis total/2.

- **Vocabulaire** : une **série** est faite de 3 exécutions d'une même version dans un même mode. Une **paire de séries** réunit une série M2a et une série M2b lancées l'une après l'autre ; les rapports « à paire égale » portent sur des paires de séries. Une **paire d'exécutions** est une exécution M2a et une exécution M2b consécutives, à l'intérieur d'une paire de séries.
- **Alternance** : pour chaque mode, une paire de séries est faite de 3 paires d'exécutions, M2a puis M2b à la 1re et à la 3e paire d'exécutions, M2b puis M2a à la 2e.
- **Charge** : `/proc/loadavg` et les 5 processus les plus gourmands (`top`, 2e relevé à 1 s) sont relevés avant et après chaque exécution (`target/bench/m2b/machine.log`). Avant chaque exécution, le script attend que la charge sur 1 min passe sous 1,5, pendant 300 s au plus.
- **Critère d'écartement** (07 §2.1) : une série de 3 exécutions est écartée si le saut p95 ou la durée d'indexation varie de plus de 10 % (max/min > 1,10). Il est appliqué strictement (1,102 écarte).
- **Rapport D4** : médiane des 3 p95 de la série M2b retenue, divisée par celle de la série M2a retenue, pour le saut, le pas avant et le pas arrière. Les rapports sont calculés sur les valeurs brutes des JSON, puis arrondis à 2 décimales. La navigation est déclarée dégradée si l'un de ces rapports dépasse 1,10.
- **Appariement** : le critère d'écartement s'applique série par série. En VA-API, il a écarté une série de chaque paire, sauf à la 1re paire, où il a écarté les deux. Les séries retenues sont donc **M2a de la 2e paire** et **M2b de la 3e paire**, et non une même paire. Les rapports à paire égale sont donnés au §2.3.

### 2.2 Séries retenues

Durées en ms. « 1er » : 1er pas de la série.

Séries retenues : M2a VA-API de la **2e paire**, M2b VA-API de la **3e paire** (non appariées), et la 1re paire logicielle pour les deux versions.

| Version | Mode | Exéc. | 1re image | Indexation | Saut p50 / **p95** / max | Avant p50 / **p95** / max (1er) | Arrière p50 / **p95** / max (1er) | RSS max |
|---|---|---|---|---|---|---|---|---|
| M2a (2e série) | VA-API | 1 | 195,5 | 4 235 | 152,1 / **261,4** / 285,2 | 10,1 / **11,3** / 14,2 (27,7) | 0,0 / **12,7** / 391,7 (399,7) | 394 Mo |
| M2a (2e série) | VA-API | 2 | 195,4 | 4 412 | 155,9 / **286,8** / 328,4 | 10,4 / **12,7** / 16,8 (30,7) | 0,0 / **13,7** / 389,6 (397,4) | 411 Mo |
| M2a (2e série) | VA-API | 3 | 192,5 | 4 280 | 156,1 / **271,6** / 352,3 | 11,9 / **23,3** / 41,2 (46,5) | 0,0 / **13,2** / 428,1 (483,1) | 394 Mo |
| M2b (3e série) | VA-API | 1 | 199,7 | 4 317 | 157,5 / **275,7** / 301,5 | 10,5 / **12,4** / 16,6 (28,8) | 0,0 / **16,6** / 395,7 (411,8) | 400 Mo |
| M2b (3e série) | VA-API | 2 | 207,4 | 4 276 | 160,0 / **275,8** / 294,1 | 10,6 / **14,1** / 21,8 (28,7) | 0,0 / **16,4** / 382,7 (414,4) | 393 Mo |
| M2b (3e série) | VA-API | 3 | 202,8 | 3 974 | 155,4 / **277,3** / 296,7 | 10,6 / **12,9** / 15,2 (30,6) | 0,0 / **13,4** / 418,3 (417,8) | 396 Mo |
| M2a | logiciel | 1 | 497,1 | 4 628 | 351,2 / **530,5** / 581,8 | 10,7 / **13,6** / 15,8 (133,1) | 0,0 / **24,2** / 593,2 (605,0) | 960 Mo |
| M2a | logiciel | 2 | 475,1 | 4 388 | 334,5 / **503,4** / 580,6 | 10,2 / **12,6** / 15,0 (132,9) | 0,0 / **23,6** / 556,3 (586,0) | 961 Mo |
| M2a | logiciel | 3 | 487,0 | 4 374 | 337,3 / **502,1** / 615,1 | 10,1 / **12,9** / 15,4 (138,0) | 0,0 / **24,1** / 553,6 (586,2) | 962 Mo |
| M2b | logiciel | 1 | 489,4 | 4 113 | 332,9 / **512,3** / 549,5 | 10,2 / **12,6** / 19,5 (139,0) | 0,0 / **26,0** / 550,2 (600,6) | 964 Mo |
| M2b | logiciel | 2 | 484,9 | 4 118 | 335,4 / **501,0** / 536,7 | 10,1 / **12,9** / 14,5 (138,1) | 0,0 / **29,1** / 556,2 (585,7) | 964 Mo |
| M2b | logiciel | 3 | 486,4 | 4 099 | 334,0 / **506,4** / 539,7 | 10,2 / **12,4** / 15,4 (137,8) | 0,0 / **25,2** / 558,0 (602,8) | 964 Mo |

Dans les 12 exécutions : aucun repli logiciel imprévu, 0 transfert pleine résolution, 8 images suivantes et 8 précédentes prêtes 1 s après la dernière demande.

| Série | Saut p95 max/min | Indexation max/min | Charge sur 1 min au lancement |
|---|---|---|---|
| M2a VA-API, 2e série | 1,097 | 1,042 | 0,89 ; 0,80 ; 0,89 |
| M2b VA-API, 3e série | 1,006 | 1,086 | 0,74 ; 0,55 ; 0,95 |
| M2a logiciel, 1re série | 1,057 | 1,058 | 0,40 ; 0,90 ; 0,97 |
| M2b logiciel, 1re série | 1,022 | 1,005 | 0,93 ; 0,98 ; 0,98 |

Les exécutions logicielles chargent elles-mêmes la machine : la charge sur 1 min vaut 5,7 à 7,3 juste après chacune d'elles. Le script attend donc 120 à 130 s entre deux exécutions.

### 2.3 Rapports M2b / M2a

| Mesure | VA-API : M2a / M2b (médianes) | Rapport | Logiciel : M2a / M2b | Rapport |
|---|---|---|---|---|
| Saut p95 | 271,6 / 275,8 ms | **1,02** | 503,4 / 506,4 ms | **1,01** |
| Pas avant p95 | 12,65 / 12,90 ms | **1,02** | 12,93 / 12,63 ms | **0,98** |
| Pas arrière p95 | 13,15 / 16,45 ms | **1,25** | 24,12 / 26,01 ms | **1,08** |
| 1re image (pour mémoire) | 195,4 / 202,8 ms | 1,04 | 487,0 / 486,4 ms | 1,00 |
| RSS max (pour mémoire) | 394 / 396 Mo | — | 961 / 964 Mo | — |

**Verdict D4 du 2026-11-11 : dégradée**, par le pas arrière p95 en VA-API (séries retenues, non appariées). Le saut et le pas avant ne le sont pas. **Ce verdict est levé par la remesure du 2026-11-12 (§2.6) : navigation non dégradée en VA-API.** Les valeurs de ce paragraphe et du tableau ci-dessus restent publiées telles que mesurées.

**Ce verdict dépendait d'une exclusion.** À paire de séries égale, le pas arrière donne 1,25 (1re paire), 1,23 (2e), 1,08 (3e) et 1,68 (4e, lancée sous charge) (tableau ci-dessous). Si la série M2a de la 3e paire avait été retenue, la 3e paire seule aurait conclu « non dégradée ». Or cette série est écartée pour une indexation à 1,102, une mesure qui n'est pas le pas arrière, et son pas arrière (15,26 ms) est le plus haut des séries M2a. Les 2 autres paires lancées au calme dépassent toutes les deux 1,10, comme la 4e, lancée sous charge.

Le pas arrière p95 dans **toutes** les paires de séries VA-API, retenues ou écartées (médiane de chaque série de 3) :

| Paire | M2a | M2b | Rapport |
|---|---|---|---|
| 1re (les deux écartées, indexation) | 13,07 | 16,35 | 1,25 |
| 2e (M2b écartée) | 13,15 | 16,21 | 1,23 |
| 3e (M2a écartée, indexation 1,102) | 15,26 | 16,45 | 1,08 |
| 4e (les deux écartées, charge : build Gradle, §2.5) | 24,42 | 40,99 | 1,68 |
| Séries retenues (M2a 2e, M2b 3e) | 13,15 | 16,45 | 1,25 |

Sur les 9 exécutions VA-API de chaque version faites au calme (3 premières paires de séries) : M2a a une médiane de 13,2 ms et dépasse 15 ms 3 fois sur 9 ; M2b a une médiane de 16,3 ms et dépasse 15 ms 6 fois sur 9. Les valeurs se groupent autour de 12–13 ms et de 16–17 ms dans les deux versions ; M2b tombait plus souvent dans le 2e groupe sur ces 9 exécutions. La remesure du §2.6 n'a pas retrouvé cette asymétrie : 5 exécutions sur 9 pour M2a et 6 sur 9 pour M2b ont un p95 au-dessus de 15 ms.

**Dispersion de la mesure.** Le critère d'écartement ne porte que sur le saut et l'indexation. Au sein d'une même série, le pas arrière p95 varie bien plus que 10 % : 1,31 (M2a, 1re série), 1,73 (M2b, 1re série), 1,24 (M2b, 3e série). En M2a, 07 §2.1 publiait déjà 10,4 à 20,1 ms. Le p95 de 200 pas arrière est la 10e plus longue durée : 4 pas sur 200 décodent un GOP entier (environ 400 ms), les autres sont presque tous servis par le cache (p50 = 0). Le p95 tombe donc dans la petite queue des pas qui attendent la fin du préchargement arrière.

### 2.4 Cause cherchée (levée par la remesure du 2026-11-12, §2.6)

La cause cherchée ici pour un « +3 ms » du pas arrière n'existe pas : la remesure du §2.6 montre un artefact de quantile. Les pistes ci-dessous sont gardées comme historique de la recherche.

Ce qui a changé sur le chemin de la navigation entre `177fedd` et M2b :

- **Navigator** (`ma-decode`) : le mode « ordre de présentation » (TS) garde la même logique ; le mode « ordre de décodage » (ES bruts) est ajouté à côté (`PtsOrder`). Le diff ne montre pas de travail en plus par AU en mode TS, hors un `match` sur le mode.
- **Détail d'une AU** (`TsIndex::au`, appelé par `TsAuSource::read_au` et `au_info`) : en M2a, il est lu dans un `Vec` en mémoire ; en M2b, une fois validé, il est lu **en base**, par la connexion de navigation (`frame_row`). Mesure faite (programme temporaire `index_au`, `uhd_big` indexé en entier, 2 000 appels consécutifs, 2 lancements) :

  | Appel | M2a | M2b |
  |---|---|---|
  | `au_info`, p50 / p95 / max | 0,04 / 0,04 / 0,5–1,3 µs | **1,6 / 1,7–2,0 / 29–54 µs** |
  | 2 000 appels | 0,08 ms | 3,4–3,6 ms |

  Le détail en base coûte environ 40 fois plus cher, mais en valeur absolue cela fait environ 0,08 ms pour les 50 AU d'un GOP. **Cela n'explique pas, à lui seul, +3 ms** sur un pas arrière, sauf si le détail est relu bien plus de 50 fois par pas, ce qui n'a pas été compté.
- **Autres pistes, sans mesure** : la connexion de navigation est unique et protégée par un verrou, partagé entre la demande au premier plan et le préchargement arrière ; un processus qui tient en plus les caches SQLite et la file d'écriture.

**Hypothèses** (revue finale de M2b ; état après la remesure du §2.6) :

- **H1 : pages du détail lues à froid.** *Non mesurée, sans objet : aucune régression à expliquer (§2.6).* Le cache de la connexion de navigation fait 4 Mio (`NAV_CACHE_MIB`), alors que la table `frames` d'`uhd_big` pèse environ 5,5 Mo, et la machine était sous pression mémoire (échange plein). Un pas arrière qui relit le détail d'un GOP peut alors lire des pages hors cache. À mesurer : base sur tmpfs, `NAV_CACHE_MIB` à 16 ou `mmap_size`, base préchauffée avant les pas, défauts de page majeurs et `read_bytes` (`/proc/self/io`) pendant les pas.
- **H2 : coût fixe par `read_au`.** *Non mesurée, sans objet : aucune régression à expliquer (§2.6).* Expérience décisive : une variante qui ne libère jamais la traîne (`release_committed` inopérant), donc où tout le détail reste en mémoire comme en M2a. Si le p95 revient vers 13 ms, le passage par la base est en cause. Correctif possible ensuite : lire le détail d'un GOP par une seule requête de plage.
- **H3 : effet de phase.** *Confirmée par la remesure (§2.6).* Les pas forment deux paquets, 12–13 ms et 16–17 ms (§2.3). Un p95 sur 200 pas, qui tombe à la frontière entre les deux, est donc fragile. Mieux vaut compter les pas au-dessus de 15 ms sur plus d'exécutions, ou comparer p90 et p99.
- **H4 : validations de l'écrivain pendant les pas.** *Non mesurée pour elle-même ; le banc patché relevait en passant `writer_stats().commits` : le compte est identique avant et après les pas arrière dans les 14 exécutions M2b relevées (9 VA-API, 5 logiciel), voir §2.6. Écartée.* L'indexation est finie avant les pas, mais il faut vérifier que `writer_stats().commits` reste stable pendant les pas arrière.

Le profil du pas arrière et les expériences H1 et H2 ne sont plus à faire en VA-API : il n'y a pas de régression à corriger (§2.6). **Aucune correction n'a été faite.** Le coût mesuré de `au_info` en base (tableau ci-dessus) reste un fait, sans effet visible sur la navigation.

### 2.5 Séries écartées

| Série | Valeurs (exécutions 1, 2, 3) | max/min | Raison |
|---|---|---|---|
| M2a VA-API, 1re | saut p95 261,8 / 262,9 / 260,4 ; indexation 6 241 / 5 763 / 4 707 | 1,01 / **1,33** | Indexation : cache de pages qui se remplit (`uhd_big` fait 4 Go, 6,6 Go de mémoire disponible au départ, 2 Go d'échange plein). Charge au lancement : 0,94 ; 0,60 ; 0,60. |
| M2b VA-API, 1re | saut p95 264,0 / 265,0 / 263,6 ; indexation 5 987 / 4 524 / 4 019 | 1,01 / **1,49** | Même cause. Charge : 0,74 ; 0,61 ; 0,42. |
| M2b VA-API, 2e | saut p95 267,5 / 265,5 / 302,7 ; indexation 4 031 / 4 005 / 4 550 | **1,14** / **1,14** | Exécution 3 : `claude-desktop` à 45 % au lancement. Charge : 0,86 ; 0,91 ; 0,98. |
| M2a VA-API, 3e | saut p95 271,5 / 270,9 / 273,6 ; indexation 4 704 / 4 271 / 4 360 | 1,01 / **1,102** | Seuil dépassé de peu. Charge : 0,89 ; 0,59 ; 0,50. |
| M2a et M2b VA-API, 4e | saut p95 de 471 à 731 ms ; indexation de 5,4 à 23,2 s | — | Build Gradle d'un autre projet (`java` à 380–590 %), charge de 6 à 15 au lancement, après 300 s d'attente. |

Une 5e série était prévue pour confirmer le pas arrière. Elle n'a pas pu être lancée : il n'y a eu aucune fenêtre calme (charge < 1,5 et aucun `java` au-dessus de 30 %) en 80 min, de 16 h 56 à 18 h 16.

### 2.6 Remesure D4 (2026-11-12)

Remesure demandée par le porteur après le verdict du 2026-11-11, pour lever l'incertitude sur le pas arrière (séries non appariées, p95 fragile). Seules les valeurs des fichiers de `target/bench/m2b/d4bis/` sont publiées ici.

**Protocole.**

- **Binaires** : `engine_bench` en release, construit à `177fedd` (M2a, worktree dédié) et à `a964cfe` (M2b), chaque worktree avec son propre `target/` (un `target/` partagé casse la compilation de M2b). Un patch du banc, non versionné (`d4bis/patch_bench.py`), ajoute au JSON les latences brutes (`"ms"`) de chaque scénario, ce qui permet de calculer p90, p99 et le nombre de pas de plus de 15 ms. Côté M2b, il imprime aussi `writer_stats()` sur stderr, avant les sauts et avant et après les pas arrière. Il ne touche pas aux chemins mesurés.
- **Séries** : 3 paires de séries VA-API (`auto-p1` à `auto-p3`) et 2 paires logicielles (`sw-p1`, `sw-p2`), chaque paire de séries en 3 paires d'exécutions AB, BA, AB (comme au §2.1). Le scénario est celui du §2.1 (`uhd_big`, `--view fit:1920x1080`, `--progressive`). Le banc mesure 199 pas arrière par exécution (le p95 est la 10e plus longue durée, comme au §2.3).
- **Charge** : avant chaque exécution, attente d'une charge sur 1 min inférieure à 1,5 (`launch.csv`, `machine.log`). La charge au lancement vaut de 0,54 à 1,49 sur les 28 exécutions mesurées. Deux exécutions de chauffe (une par version) précèdent les séries, hors mesure.
- **Arrêt à 22 h 20, faute de fenêtre calme.** Relance à 19 h 20 ; 28 exécutions mesurées : 18 VA-API (3 paires complètes), 10 logiciel (la 1re paire complète, la 2e à 4 exécutions sur 6). Pas de fenêtre calme pendant 60 min avant `sw-p2-m2a-3` : un build d'un autre projet occupait la machine (Gradle, `java` à environ 440 %, et un build C++ : `cc1plus`, `lto1-wpa`, `ld` visibles dans `machine.log` à 21 h 20). **Les expériences H1 et H2 n'ont pas été lancées**, et elles sont sans objet puisqu'il n'y a pas de régression à expliquer.

**Résultats VA-API.** Médianes des 3 exécutions de chaque série. « Pas lents » : nombre de pas arrière de plus de 15 ms, par exécution.

| Paire | Version | Saut p95 | Pas avant p95 | Arrière p50 | Arrière p90 | Arrière p95 | Arrière p99 | Pas > 15 ms (exéc. 1, 2, 3) |
|---|---|---|---|---|---|---|---|---|
| 1 | M2a | 267,4 | 10,98 | 0,003 | 8,46 | 13,60 | 355,8 | 10, 9, 9 |
| 1 | M2b | 269,1 | 12,81 | 0,003 | 9,16 | 15,97 | 365,5 | 10, 8, 10 |
| 2 | M2a | 256,1 | 11,07 | 0,003 | 9,04 | 16,02 | 369,7 | 11, 8, 10 |
| 2 | M2b | 261,2 | 11,35 | 0,003 | 8,59 | 16,04 | 374,5 | 10, 10, 9 |
| 3 | M2a | 260,1 | 12,52 | 0,003 | 9,37 | 15,55 | 358,2 | 11, 10, 9 |
| 3 | M2b | 258,2 | 10,97 | 0,003 | 8,69 | 16,10 | 369,4 | 9, 10, 10 |

Rapports M2b / M2a par paire (calculés sur les valeurs brutes, arrondis à 2 décimales) :

| Paire | Saut p95 | Pas avant p95 | Arrière p90 | Arrière p95 | Arrière p99 | Pas > 15 ms (M2a, M2b) |
|---|---|---|---|---|---|---|
| 1 | 1,01 | 1,17 | 1,08 | **1,17** | 1,03 | 28, 28 |
| 2 | 1,02 | 1,03 | 0,95 | **1,00** | 1,01 | 29, 29 |
| 3 | 0,99 | 0,88 | 0,93 | **1,04** | 1,03 | 30, 29 |

**Constat principal : le pas arrière n'est pas dégradé.**

- Le **nombre de pas de plus de 15 ms est le même** : **87 pour M2a, 86 pour M2b**, sommes sur 9 exécutions chacune (8 à 11 pas par exécution, des deux côtés).
- Le **p90 est le même** : médiane des 9 exécutions 9,04 ms (M2a) et 8,69 ms (M2b). Le p99 aussi : 358,2 et 369,4 ms (un pas sur 200 décode un GOP entier).
- Le **p95 est un artefact de quantile.** Sur 199 pas, le p95 est la 10e plus longue durée. Les pas forment deux paquets (12–13 ms, puis 16–17 ms), et le paquet lent compte environ 5 % des pas (8 à 11 pas par exécution), si bien que la 10e valeur tombe **juste à la frontière** : avec 10 pas lents ou plus, le p95 vaut 15,55 à 16,79 ms ; avec 9 pas lents ou moins, il vaut 9,23 à 13,61 ms (18 exécutions). Un seul pas lent de plus ou de moins fait donc basculer le p95 d'environ 13,6 à environ 16 ms. **H3 est confirmée.** Le rapport de 1,25 de la Tâche 13 était un artefact de quantile, et non une régression. Les rapports du p95 par paire (1,17, 1,00, 1,04) en sont une autre illustration : ils vont dans les deux sens avec des nombres de pas lents identiques.
- Le saut p95 est à 0,99–1,02. Le pas avant p95 varie de 0,88 à 1,17 selon la paire, dans les deux sens (10,97 à 12,81 ms) : du bruit, pas une tendance. Le p50 du pas arrière vaut 0,003 ms des deux côtés (cache).
- **H4** : `writer_stats().commits` est identique avant et après les pas arrière dans les 9 exécutions M2b VA-API (114, 76, 73, 74, 99, 73, 72, 73, 74 commits) : l'écrivain ne valide rien pendant les pas.

**Critère strict de 07 §2.1 : non applicable.** Le critère écarte une série dont le saut p95 ou l'indexation varie de plus de 10 % (max/min > 1,10). Sur les 6 séries VA-API, une seule le satisfait (M2a, 2e paire : saut 1,010, indexation 1,029). Les 5 autres sont écartées : indexation de M2a à 1,200 (1re paire) et 1,275 (3e) ; indexation de M2b à 1,671 (1re) et 1,475 (2e), saut de M2b à 1,168 (2e) et 1,258 (3e, une exécution à 323,9 ms ; son indexation, 1,004, est stable). La dispersion de l'indexation de M2b dépasse donc 1,10 dans 2 des 3 séries VA-API, et la 1re exécution de la 1re paire de M2b (6 301 ms d'indexation) suit une attente de 33 min pour la charge. Aucune paire M2a et M2b n'est retenue : le rapport D4 « médiane retenue sur médiane retenue » ne peut pas être calculé. **La décision s'appuie donc sur la distribution complète des 199 pas de chacune des 18 exécutions**, pas sur un p95 par série.

**Logiciel : non concluant.** Seule la 1re paire d'exécutions (`sw-p1-m2a-1`, `sw-p1-m2b-1`) est propre : saut p95 501,4 et 501,4 ms, pas avant p95 13,35 et 12,64 ms, pas arrière p95 25,11 et 29,33 ms, pas arrière p90 1,32 et 1,33 ms, pas lents 15 et 15, indexation 3 867 et 3 960 ms. Les autres exécutions M2b sont dégradées (saut p95 de 582,1 à 870,9 ms, pas avant p95 de 22,27 à 34,14 ms) et **coïncident avec un processus `java` à plus de 350 % dans le `top` de `machine.log`** :

| Exécution M2b | Saut p95 | Pas avant p95 | `java` dans le `top` |
|---|---|---|---|
| `sw-p1-m2b-2` | 870,9 | 34,14 | 20 h 18 : 364 % et 168 % ; 20 h 19 : 511 % et 354 % |
| `sw-p1-m2b-3` | 582,1 | 22,27 | 20 h 32 : 440 % |
| `sw-p2-m2b-1` | 851,1 | 32,65 | 20 h 44 : 417 % |

Deux réserves. Le `top` ne donne que le nom `java` : l'attribution à Gradle d'un autre projet vient des constats antérieurs (§9), pas d'une ligne de `machine.log`. Et deux exécutions M2a sont aussi dégradées sans `java` visible dans le `top` (`sw-p1-m2a-3` : saut p95 579,4 ms ; `sw-p2-m2a-1` : 757,2 ms, pas avant 18,20 ms) ; les exécutions logicielles chargent elles-mêmes la machine (charge de 4,5 à 13,1 juste après chacune). Le rapport en logiciel n'est donc pas calculable proprement. **Le verdict de la Tâche 13 en logiciel (rapport du pas arrière p95 ≤ 1,08, §2.3) est maintenu**, sans nouvelle preuve ni infirmation.

**Verdict : navigation non dégradée en VA-API.** Le pas arrière n'est plus une condition de fusion. La décision D4 est levée.

**Recommandation pour la suite.** Dans le critère D4 des prochains jalons, remplacer le p95 des pas arrière par le **nombre de pas lents** (au-dessus d'un seuil fixé d'avance, par exemple 15 ms) ou par **p90 et p99**. Un p95 sur 200 pas dépend d'un seul pas quand un paquet lent pèse environ 5 %. Garder des séries appariées et des latences brutes (le banc patché les fournit ; à intégrer au banc versionné).

Fichiers : `target/bench/m2b/d4bis/` (JSON et `.err` par exécution, `launch.csv`, `machine.log`, `all.log`, `analyze.py`).

## 3. 1re image sous charge d'écriture (PERF.OPEN.01, moteur)

```
cargo build --release -p ma-ts --example index_bench
target/release/examples/index_bench --file <ts> --work-dir target/work --align-steps 100 --json <out>
# et engine_bench --progressive --mode auto, comme au §2, sur mpts_long, M2a et M2b alternés
```

`index_bench` (M2b) : `first_publish_ms` = retour de `TsFile::wait_first_frame` (1re image publiée) ; `index_ms` = tout validé en base. Durées en ms.

| Fichier | Exéc. | Ouverture | 1re publication | Indexation | Lignes écrites | Lots | File max | Écrivain occupé | Lignes/s d'écrivain | VmHWM | Table compacte | Base |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| `uhd_big` | 2 | 7,9 | 74,2 | 3 761 | 74 400 | 75 | 4 | 64,7 | 1 149 850 | 18,3 Mio | 852 352 o | 10,1 Mo |
| `uhd_big` | 3 | 9,9 | 75,1 | 3 757 | 74 400 | 74 | 4 | 65,6 | 1 134 543 | 18,2 Mio | 852 352 o | 10,2 Mo |
| `mpts_long` | 1 | 12,0 | 120,5 | 4 356 | 2 395 812 | 55 | **16** | 4 235 | 565 718 | 74,9 Mio | 7 188 834 o | 195,8 Mo |
| `mpts_long` | 2 | 7,5 | 100,7 | 4 322 | 2 395 812 | 44 | **16** | 4 221 | 567 638 | 73,4 Mio | 7 188 834 o | 194,9 Mo |
| `mpts_long` | 3 | 7,7 | 99,6 | 4 284 | 2 395 812 | 45 | **16** | 4 185 | 572 488 | 70,5 Mio | 7 188 834 o | 193,6 Mo |

- `mpts_long` : 540 000 images, 280 800 PCR, 1 575 000 unités, 0 message. **L'écrivain est saturé** : occupé 4,2 s sur 4,3 s, file pleine (16/16). La 1re publication reste à **100 à 121 ms** : la navigation n'attend pas l'écrivain (C14).
- `uhd_big` : 62 000 images, 12 400 PCR, aucune unité. L'écrivain travaille 65 ms en tout, et la file ne dépasse pas 4 lots.
- Écartées : `uhd_big` exécutions 1 (charge de 4,19 au lancement, après 300 s d'attente ; indexation 4 198 ms) et 4 (charge de 2,85 ; 11 801 ms).

`engine_bench --progressive` (VA-API) sur `mpts_long` :

| Version | Exéc. | Ouverture | Taille connue | **1re image** | Indexation | RSS max | Charge au lancement |
|---|---|---|---|---|---|---|---|
| M2b | 1 | 114,9 | 151,3 | **155,4** | 4 392 | 204 Mo | 0,88 |
| M2b | 2 | 116,5 | 135,2 | **137,2** | 4 281 | 203 Mo | 0,90 |
| M2b | 3 | 117,8 | 144,4 | **147,4** | 4 275 | 204 Mo | 0,96 |
| M2a | 1 | 106,1 | 124,8 | **126,9** | 2 241 | 204 Mo | 1,10 |

- **1re image** : M2b 137 à 155 ms (médiane 147,4), M2a 126,9 ms. Le rapport vaut **1,16** : au-delà de 1,10, c'est donc publié comme **régression possible** (D4). Il ne repose que sur **une** exécution M2a retenue (voir ci-dessous). L'écart (+10 à +30 ms) vient pour environ 10 ms de l'ouverture (espace de travail, création de la base et du schéma : `open_ms` 115–118 contre 106) ; le reste n'est pas attribué. Les deux restent à moins de 8 % du seuil de 2 s de PERF.OPEN.01, qui se juge en e2e, cache froid.
- **Indexation** : **×1,9 à ×2,0** par rapport à M2a (4,28–4,39 s contre 2,24 s). C'est le coût de C14 sur un MPTS dense : l'écrivain est le goulot et la contre-pression ralentit l'indexeur. Même rapport avec `index_mem` (§4.1) : M2a 4,3–5,3 s, M2b 9,1–9,8 s sur machine chargée ; 2,18 s contre 4,33 s dans un essai au calme à 13 h 21 (`target/bench/m2b/mem/calme-1321.out`).
- **M2a sur `mpts_long`** : le manifeste du corpus de `177fedd` ne connaît pas `mpts_long`, et `engine_bench` refuse un fichier inconnu (`fichier de corpus inconnu du manifeste`, 3 exécutions perdues). L'entrée a été ajoutée au manifeste du worktree seulement, puis 3 paires ont été refaites. Sur ces 6 exécutions, seule la 1re paire a été lancée au calme. M2b y donne 198,0 ms, mais la charge est montée pendant l'exécution (indexation 10,3 s, charge de 6,9 juste après) : elle est écartée. Les 2e et 3e paires sont lancées sous une charge de 2,7 à 12,2 (M2a : 178,2 et 145,9 ms ; M2b : 173,7 et 174,5 ms) : écartées.
- La 1re image sur `uhd_big` (§2.3) ne montre pas d'écart : rapport 1,04 en VA-API, 1,00 en logiciel. Sur ce fichier, l'écrivain ne travaille presque pas.

## 4. Mémoire bornée

### 4.1 Même scénario pour M2a et M2b (C29)

Programme temporaire `index_mem`, identique dans les deux arbres, hors l'appel final à `release_shared_workspace` côté M2b : `TsAuSource::open` (indexation complète de toutes les vidéos, comme `follow_structure`), puis `VmHWM`. 3 paires alternées par fichier. La machine était chargée (Gradle) : les durées ne sont pas publiées. **La mémoire de M2b dépend elle aussi de la charge** (ci-dessous). Une exécution de chaque version faite au calme, à 13 h 21, est ajoutée (`target/bench/m2b/mem/calme-1321.out`) ; c'était un essai de contrôle du programme, pas une série.

| Fichier | M2a sous charge (3 exéc.) | M2b sous charge (3 exéc.) | M2a au calme (13 h 21) | M2b au calme (13 h 21) |
|---|---|---|---|---|
| `mpts_long` (1 h, 6 × 90 000 images) | 64,3 / 65,0 / 66,2 Mio | 52,9 / 53,1 / 56,2 Mio | 64,3 Mio | 74,2 Mio |
| `uhd_big` (20 min, 62 000 images) | 11,9 / 11,5 / 12,0 Mio | 17,6 / 17,3 / 17,3 Mio | — | — |

À 13 h 21, la charge sur 1 min valait 1,80 juste après ces deux exécutions, à cause des compilations qui venaient de se terminer ; aucun processus tiers n'était actif.

`index_bench` au calme (§3) : 70,5 à 74,9 Mio sur `mpts_long`, 18,2 à 18,3 Mio sur `uhd_big`. `engine_bench` (même scénario de navigation, VA-API) : RSS max 204 Mo pour les deux versions sur `mpts_long` ; 394 Mo (M2a) et 396 Mo (M2b) sur `uhd_big`.

- **Sur ces durées, M2b n'est pas plus sobre que M2a.** Au calme, M2b prend 74,2 Mio contre 64,3 Mio pour M2a, soit environ +10 Mio sur 1 h de MPTS (une exécution chacun). M2a garde 84 octets par image et 32 par PCR, soit environ 54 Mo pour `mpts_long`. M2b ne garde que 7,2 Mo de table compacte, mais ajoute un socle **constant** : caches SQLite (16 Mio pour l'écrivain, 16 pour les requêtes, 4 pour la navigation) et file d'écriture (16 lots de 8 192 lignes au plus).
- **La mémoire de M2b dépend de la charge** : 52,9 à 56,2 Mio sous charge. **Hypothèse**, non mesurée : l'écart viendrait du remplissage de la file d'écriture et des caches, un indexeur ralenti remplissant moins la file. `max_queue` n'a pas été relevé sous charge. Au calme, la file est pleine (16/16, relevé par `index_bench`) : 70,5 à 74,9 Mio avec `index_bench`, 74,2 Mio avec `index_mem`. M2a, sans file, ne varie pas (64,3 à 66,2 Mio). **Les deux versions ne se comparent que dans les mêmes conditions** : sous charge, M2b paraît plus sobre que M2a, au calme il ne l'est pas.
- **Table d'images** (`FrameIndex::heap_bytes`) : 7 188 834 octets pour 540 000 images, soit **13,31 o/image** ; 852 352 octets pour 62 000 images, soit **13,75 o/image**. Les deux sont sous la borne de 16 o/image. PERF.INDEX.02 (< 200 Mo sur `uhd_big`) reste vrai : 18 Mio.
- Traîne non validée et trous : 0 après le `flush` final (tests `final_flush_leaves_no_gap_and_no_tail`, `mpts_long_memory_is_bounded`).

### 4.2 Projection sur 24 h, face à 07 §6.5

En M2b, seule la table d'images croît avec la durée en mémoire : environ 13,3 o par image (13,75 en GOP fermé de 50). S'y ajoute un segment par discontinuité (§7). Les PCR, le détail des images, les unités et les messages sont en base. Le socle constant est pris entre 18 Mio (sans pistes) et 75 Mio (MPTS saturé), d'après les mesures.

| Cas (24 h) | M2a (07 §6.5) | M2b : table d'images | M2b : total projeté |
|---|---|---|---|
| SPTS, 1 programme à 25 i/s | **320 Mo** | 2 160 000 × 13,3 o ≈ 29 Mo | **≈ 50 à 105 Mo** |
| MPTS de 6 programmes à 25 i/s | **1,9 Go** | 12 960 000 × 13,3 o ≈ 172 Mo | **≈ 190 à 250 Mo** |

La table d'images croît par blocs ; la réserve au moment d'une réallocation n'est pas mesurée ici. En M2a, elle pouvait doubler les chiffres. Ce sont des projections, pas des mesures : le fichier le plus long mesuré dure 1 h.

### 4.3 Disque : taille de la base de travail

| Fichier | Base (`.sqlite` + `-wal`, fin d'indexation) | Par heure | Projection 24 h |
|---|---|---|---|
| `mpts_long` (6 programmes, 2 pistes audio chacun) | 193,6 à 195,8 Mo | ≈ 195 Mo | **≈ 4,7 Go** |
| `uhd_big` (SPTS, sans piste audio, 50 i/s) | 10,1 à 10,2 Mo pour 20 min 40 s | ≈ 29 Mo | ≈ 0,7 Go |

Pour `mpts_long`, ce sont surtout les unités (1 575 000 trames audio par heure) qui pèsent. La base est supprimée à la fermeture du fichier, et au démarrage suivant après un arrêt brutal (T3). Un disque plein pendant l'indexation n'est pas mesuré.

### 4.4 Extrapolation à 2 h (C3)

Le domaine cible du porteur va de quelques minutes à 2 h. `mpts_long` dure 1 h. Comme l'indexation, la table d'images et la base croissent linéairement avec la durée (seul le socle est constant), un MPTS de 6 programmes de 2 h donnerait environ 14,4 Mo de table d'images. Pour la mémoire, en partant du chiffre au calme (74,2 Mio pour 1 h, file pleine, `index_mem`) et en ajoutant la table d'une heure de plus (environ 7,2 Mo), on obtient **environ 81 Mio** ; sous charge (52,9 à 56,2 Mio pour 1 h), environ 60 à 63 Mio, une borne basse qui dépend de la charge et ne se compare pas au chiffre au calme (§4.1). Le même fichier donnerait environ 390 Mo de base sur disque et 8,6 s d'indexation sur disque local au calme. La 1re image ne dépend pas de la durée. **Ces chiffres sont extrapolés, pas mesurés.**

## 5. RPT.SCALE.01 côté moteur : 5 millions de messages

```
cargo build --release -p ma-store --example report_bench
target/release/examples/report_bench --messages 5000000 --json <out>
```

Depuis M2b, les messages de l'indexeur ne sont plus jetés (fin du puits `Discard` de M2a) : en production, l'indexeur écrit dans `Store::message_sink()`, et ils arrivent dans ce rapport en base. Par exemple, `ts-cc-gap` est vérifié en base par `messages_reach_the_store` et, à 199 999 messages, par `message_flood_keeps_memory_bounded` (`ma-ts`). Le banc ci-dessous passe par le même puits.

50 identifiants, 20 PID, 3 gravités, rendu factice `"{id} sur le PID {pid:?}"`, base dans un `Workspace::temporary` (disque local). Ajouts de cette tâche au banc : `search_pid_ms` (« msg 07 » sur le PID 0x107, 1 message sur 100), `search_frequent_rare_pid_ms` (« bench », présent dans tous les messages, sur le PID 0x1FF0, 1 message sur 100 000) et `vm_hwm_before_rebuild_delta_kb` (pic avant `rebuild_search`). Durées en ms.

| Mesure | Exéc. 1 | Exéc. 3 | Seuil |
|---|---|---|---|
| Insertion de 5 M | 35 452 | 34 842 | — |
| Page du début / de la fin / du milieu | 0,181 / 0,118 / 0,122 | 0,155 / 0,114 / 0,109 | < 1 s |
| Compteurs / groupes | 0,113 / 0,199 | 0,108 / 0,199 | < 1 s |
| Page d'un PID rare | 3,146 | 0,388 | — |
| Recherche « msg 07 » (1 sur 50) | 145,1 | 146,7 | — |
| Recherche « msg 07 » sur le PID 0x107 | 141,1 | 140,2 | — |
| Recherche « bench » (tous), début / fin | 143,2 / 197,2 | 140,9 / 180,3 | — |
| **Recherche « bench » sur le PID rare** | **820,0** | **640,8** | — |
| `rebuild_search` | 16 569 | 17 588 | — |
| VmHWM ajouté, avant / après `rebuild_search` | 101,3 / 101,3 Mio | 100,9 / 100,9 Mio | < 200 Mo |
| Base | 769 604 904 o | 769 604 904 o | — |

- **Écartées** : les exécutions 2 (charge de 2,61 au lancement) et 4 (charge de 5,00). Leurs chiffres sont dans les JSON : pages à 0,11–0,23 ms ; « bench » sur le PID rare à 662,8 ms et **1 071,7 ms**.
- Les pages, les compteurs et les groupes sont environ 5 000 fois sous le seuil d'une seconde, et la mémoire est 2 fois sous celui de 200 Mo. Le test D6 (`five_million_messages_page_fast`, profil dev) le vérifie en CI.
- **Le pic de mémoire est atteint avant la reconstruction**, qui ne l'augmente pas : la valeur est la même avant et après `rebuild_search`. La Tâche 5 attribuait la hausse de 66 à 103 Mio à la reconstruction. Le banc ne relève pas la mémoire juste après l'insertion : le pic peut venir de l'insertion (index `messages(pid)`, FTS5) ou des pages et recherches qui la suivent. Ce point n'est pas départagé.
- **Recherche combinée à un PID** (T5). Avec un mot peu fréquent, la recherche coûte ce qu'elle coûte sans PID (140 ms) : c'est la fusion en préfixe de FTS5 (D2) qui domine. Avec un **mot très fréquent et un PID rare**, elle parcourt les correspondances du mot jusqu'à remplir la page : **0,64 à 0,82 s**, et 1,07 s sur la machine chargée. C'est sous la seconde au calme, mais sans marge. RPT.SCALE.01 n'exige que les pages sans filtre ; ce cas est à garder en tête pour M6 (recherche plus filtre PID dans le rapport).
- Le défilement côté interface (e2e) reste à mesurer en M6/M7. RPT.SCALE.01 reste `validated`.

## 6. Alignement multi-pistes

### 6.1 Exactitude sur le corpus

Elle est prouvée par les tests des Tâches 8 et 9 (`cargo xtask ci`), au niveau `unit` :

- `audio_overlap_matches_ffprobe` : 100 images × 3 pistes audio de `ts_tracks`, égalité exacte avec ffprobe ; `Complete`, `unplaced == 0`.
- `subtitles_last_at_or_before_and_scte35_starts_in`, `mpts_all_programs_aligned`, `alignment_across_pts_wrap` (±1 s autour du bouclage, égal à ffprobe), `captions_flag_is_reported`.
- `splice_never_aligns_a_unit_to_the_wrong_segment` : `ts_tracks` mis bout à bout. Aucune unité n'est rattachée au mauvais segment ; 166, 125 et 188 trames non alignées (MP2, AC-3, AAC), soit environ 4 s par épissure (C15, §7).
- `unplaced_frames_make_the_image_partial` (C20), `alignment_is_partial_until_horizon`, `sparse_tracks_are_never_complete_too_early`, `sections_still_to_read_keep_the_image_partial`, `stopped_indexing_stays_partial` : jamais `Complete` à tort pendant l'indexation.

### 6.2 Débit d'indexation des unités

Sur `mpts_long` (§3) : **1 575 000 unités** (trames MP2 et AC-3 des 6 programmes) indexées et validées en 4,28 à 4,36 s, soit **361 000 à 368 000 unités/s**. Avec les images et les PCR, l'écrivain écrit 2,4 M lignes à 566 000–572 000 lignes par seconde de travail.

### 6.3 Coût de `aligned` par pas de navigation (T9)

`index_bench --align-steps 100` : 100 appels à `TsIndex::aligned` sur des images consécutives de la 1re vidéo alignable (0x100, 2 pistes audio), comme à chaque pas. Trois cas sont mesurés : juste après la 1re publication (écrivain au travail, index non complet), loin d'une épissure (milieu du 1er segment, index complet), et centré sur le début du 2e segment. `mpts_long` n'a pas d'épissure : le cas « près d'une épissure » utilise un fichier dérivé, deux copies des 209 715 128 premiers octets de `mpts_long` mises bout à bout (`head -c`, 419 430 256 octets, 141 576 images, 412 782 unités, 2 segments), supprimé après la mesure. Durées en µs, p50 / p95 / max.

| Fichier | Exéc. | Pendant l'indexation | Loin d'une épissure | Près d'une épissure |
|---|---|---|---|---|
| `mpts_long` | 1 | 158,5 / 242,1 / 291,3 | 128,3 / 177,4 / 240,0 | — |
| `mpts_long` | 2 | 161,7 / 280,5 / 880,5 | 218,3 / 251,7 / 362,3 | — |
| `mpts_long` | 3 | 160,5 / 273,5 / 722,6 | 257,8 / 274,3 / 340,2 | — |
| épissure | 1 | 164,3 / 198,3 / 354,9 | 128,1 / 180,0 / 242,5 | 148,9 / 172,2 / 241,6 |
| épissure | 2 | 157,7 / 276,7 / 1 085,2 | 134,5 / 165,7 / 242,2 | 160,1 / 272,0 / 311,5 |
| épissure | 3 | 168,5 / 244,7 / 434,4 | 135,1 / 145,4 / 167,8 | 157,2 / 164,5 / 223,5 |
| `uhd_big` (aucune piste) | 2, 3 | 0,2 / 0,2 / 0,3 | 1,9–3,1 / 2,6–4,1 / 6,8–17,3 | — |

`aligned` coûte **0,13 à 0,28 ms au p95** et 1,1 ms au plus, soit moins de 0,3 % du budget d'un pas (100 ms). Près d'une épissure, `unaligned_count` sur 3 segments s'ajoute : +10 à +30 µs au p50. Le moteur n'appelle pas encore `aligned` pendant la navigation (exposé en M5, affiché en M6) : ce coût n'entre pas dans les mesures du §2.

## 7. Limites

Celles qui touchent l'utilisateur :

- **Pistes clairsemées : prudence large.** Sur une piste de sections, de sous-titres ou de SCTE-35, la fenêtre des unités sans instant va d'une unité datée à la suivante, soit souvent plusieurs secondes. Une section non alignée (près d'une épissure) met en `NearDiscontinuity` toutes les images jusqu'à la section datée suivante, même loin de l'épissure. Une section lue avant le 2e PCR rend la piste `Partial` jusqu'à la section suivante. C'est voulu : mieux vaut « inconnu » que faux.
- **Environ 4 s non alignées par épissure** (C15). Une unité à moins de 2 s d'arrivée d'un changement de segment est ambiguë quand les deux segments couvrent les mêmes PTS : elle est déclarée non alignée. Sur `ts_tracks` bout à bout : 166, 125 et 188 trames. Les images que ces trames peuvent recouvrir sont `NearDiscontinuity`, y compris des images à plus de 2 s de la coupure quand l'audio est multiplexé en avance (images 45 à 149 du corpus).
- **Programme à plusieurs vidéos** : seule la 1re vidéo de la PMT sert de référence ; `aligned` sur une autre rend `NotReferenceVideo`.
- **PID partagé entre programmes** : aligné dans le 1er programme seulement (ses instants sont dans le repère de ce programme).
- **Recherche par préfixe** (D2, à réévaluer après le MVP) : « discontin » trouve « discontinuité », mais un fragment au milieu d'un mot (« CR » dans « PCR ») ne trouve rien. Un mot très fréquent coûte 140 à 200 ms ; avec un PID rare, 0,64 à 0,82 s (§5). Sous une recherche texte, le compteur `muted` vaut 0 (un message en sourdine n'a pas de texte).
- **`rebuild_search`** (changement de langue) : 15 à 18 s pour 5 M de messages, bloquant, et l'indexation attend pendant ce temps.
- **ES bruts en ordre de décodage** : pas d'horodatage. Le « PTS » d'un ES brut est une clé interne (C25), jamais affichable. Un point de reprise (`Recovery`) se résout en ordre de décodage. Les B qui suivent un RAP avant toute I/P sont des images de tête : derrière le 1er RAP, elles sont déclarées non décodables. ~~Un ES fait seulement de jeux de paramètres donne une entrée au lieu de « pas de vidéo ».~~ Traité (branche `fix/dette-mineure`) : une AU sans tranche n'est plus rendue, l'ouverture rend `NoVideo`.
- **E-AC-3** : la trame fusionnée (indépendante + dépendantes) est rendue avec une trame de retard. Après une trame abîmée, les trames suivantes restent non placées jusqu'au PTS de PES suivant, et l'image est `Partial`. Deux cas restent imparfaits, sans effet sur la durée totale : un `gap()` juste après une dépendante complète en attente de son successeur ignore environ 200 octets et marque `damaged` de façon inexacte ; à la fin du flux, un faux en-tête de dépendante dans les 3 740 derniers octets est accepté (trames de fin avalées, marquées `damaged`). Le corpus n'a pas de flux à dépendantes ni de CEA-708 : ces cas ne sont prouvés que sur des flux synthétiques.
- **Écrivain saturé sur un MPTS dense** : l'indexation de `mpts_long` prend 2 fois plus longtemps qu'en M2a (4,3 s contre 2,2 s pour 1 h). La navigation n'attend pas, mais la 1re image prend 10 à 30 ms de plus (§3). Sur un disque lent, l'effet serait plus fort (non mesuré).
- **Taille de la base** : environ 195 Mo par heure pour un MPTS de 6 programmes avec audio, soit environ 4,7 Go par 24 h dans le dossier de travail (§4.3). Le cas « disque plein » n'est pas mesuré.
- **Fichier qui grossit** (enregistrement en cours, D5) : hors M2b. Comme en M2a, il est vu comme `Modified` : l'ouverture échoue ou la source se bloque. À revoir en M8, avec HLS en direct.
- **Un segment gardé en mémoire par discontinuité** (`VideoIndex::segment_bytes`) : un flux à très nombreuses discontinuités fait croître la mémoire au-delà de la table d'images.
- **Ouverture hors du fil appelant** (report de M2a, 07 §6.5) : `ma-open` ouvre de façon asynchrone et abandonnable (`OpenTask`), et un changement de fichier supprime la base précédente. Un `open(2)` bloqué sur NFS garde son fil jusqu'à son retour. L'indicateur d'attente est à l'interface (M6). Une panique d'un lecteur termine l'ouverture en échec (`Io(InvalidData("ma-open-panic"))`), et non plus en abandon (corrigé après M3, branche `fix/dette-mineure`).
- **Dossier de travail sur un système de fichiers réseau ou FUSE** : repli sur `/var/tmp/media-analyzer-<uid>/work`, avec un message. Un FUSE local (`fuseblk`) est traité comme réseau, par prudence.
- **Unités de sous-titres** : une unité PES n'est rendue qu'au PUSI suivant (ou en fin de flux). Une unité peu fréquente arrive donc tard en base, et l'image reste `Partial` jusque-là.
- **Fichier sans PCR** : le silence d'une piste se juge en octets (`SILENT_BYTES` = 135 Mo, débit de 270 Mbit/s supposé). Un fichier plus rapide pourrait juger muette une piste en retard de moins de 4 s.

## 8. Mesures restant à faire

- **Pas arrière en VA-API** : fait (§2.6), pas de régression ; plus de condition de fusion. **Reste en logiciel** : une paire de séries appariée au calme, pour remplacer le verdict non concluant du §2.6. Les expériences H1 et H2 ne sont pas à faire.
- **Pas et sauts pendant l'indexation de `mpts_long`, face à M2a** : non mesurés (les pas du §2 suivent la fin de l'indexation). En WAL, la connexion de navigation vide son cache à chaque nouvelle transaction de l'écrivain : pendant l'indexation, chaque pas peut relire ses pages en base. À mesurer avec `engine_bench` en lançant les pas avant la fin de l'indexation, M2a et M2b alternés.
- **1re image sur `mpts_long` face à M2a** : seule 1 exécution M2a a été faite au calme (§3). Refaire 3 paires alternées au calme.
- **Côté interface (e2e)** : PERF.OPEN.01, PERF.SEEK.01, PERF.STEP.01/02, défilement du rapport à 5 M de messages (RPT.SCALE.01), ouverture asynchrone avec indicateur (PERF.JOB.01). En M6/M7.
- **NFS de M2b** (facultatif) : `tools/nfs-bench/run.sh --strace --truncate`, lancé par le porteur (07 §7). La base de travail reste sur disque local ; seule la lecture du fichier analysé passe par NFS.
- **Corpus privé** (07 §7) : toujours vide. Il manque de vrais flux broadcast, en particulier avec E-AC-3 à dépendantes, CEA-708, sous-titres DVB réels et épissures réelles.
- **2 h réelles** : générer un `mpts_long` de 2 h (environ 66 min de génération, 3,2 Go) pour vérifier l'extrapolation du §4.4.
- **Disque lent ou plein** pendant l'indexation (C14) : non mesuré.

## 9. Machine, séries et fichiers bruts

**Charge.** Relevés de `/proc/loadavg` et des 5 processus les plus gourmands avant et après chaque exécution : `target/bench/m2b/machine.log`.

- De 13 h 17 à 13 h 51 : machine calme (charge sur 1 min de 0,4 à 1,0 au lancement). Processus visibles : Firefox (10 %), PyCharm, `claude`, `claude-desktop` (une fois 45 %). Le démon Gradle `java` était présent mais inactif.
- De 13 h 52 jusqu'à la fin de la CI, à 18 h 35 : builds Gradle/Kotlin d'un autre projet (`java`, PID 13933, de 200 à 590 % ; démon Kotlin à 220–350 %), avec une charge de 3 à 15, et de courts creux. La CI finale (18 h 26 à 18 h 35) a tourné sous cette charge.
- Mémoire : 6,6 Go disponibles au départ, échange de 2 Go plein ; `uhd_big` (4 Go) ne tient qu'en partie dans le cache de pages. C'est la cause probable des 1res séries écartées.

**Fichiers bruts** (non versionnés) :

| Mesure | Fichiers |
|---|---|
| D4, remesure du 2026-11-12 (§2.6) | `target/bench/m2b/d4bis/{auto,sw}-p{1,2,3}-{m2a,m2b}-{1,2,3}.{json,err}`, `launch.csv`, `machine.log`, `all.log`, `analyze.py` |
| D4, séries 1 (auto, sw), 2, 3, 4 | `target/bench/m2b/d4/{m2a,m2b}-{auto,sw}-{1,2,3}.json`, `d4/s{2,3,4}-{m2a,m2b}-auto-{1,2,3}.json` |
| 1re image, `index_bench` | `target/bench/m2b/open/index-{uhd_big,mpts_long}-{1..4}.json` |
| 1re image, `engine_bench` sur `mpts_long` | `target/bench/m2b/open/engine-m2b-mpts_long-{1,2,3}.json`, `open/engine2-{m2a,m2b}-mpts_long-{1,2,3}.json` (`engine-m2a-*` : échecs, `.err`) |
| Mémoire, `index_mem` (C29) | `target/bench/m2b/mem/{m2a,m2b}-{mpts_long,uhd_big}-{1,2,3}.out` |
| Mémoire au calme, `index_mem` sur `mpts_long`, 13 h 21 (§4.1) | `target/bench/m2b/mem/calme-1321.out` (reconstitué après coup à partir de la transcription de l'implémenteur : sorties M2a et M2b et `/proc/loadavg`, recopiées telles quelles) |
| Alignement près d'une épissure | `target/bench/m2b/align/splice-{1,2,3}.json` |
| 5 M de messages | `target/bench/m2b/report/report-5M-{1..4}.json` |
| CI | `target/bench/m2b/ci.log` (horodaté) |

Les programmes temporaires `index_mem` (§4.1) et `index_au` (§2.4) ne sont pas versionnés ; leur source est gardée dans le rapport local de la Tâche 13, lui aussi non versionné. `index_mem` : `TsAuSource::open(fichier)`, puis lecture de `VmHWM` dans `/proc/self/status`. `index_au` : `TsAuSource::open(uhd_big)`, puis 2 000 appels chronométrés à `au_info(i)`, de 31 000 vers le bas, puis de 15 500 vers le haut.

**CI** (`cargo xtask ci`, 2026-11-11 de 18 h 26 à 18 h 35, machine chargée par Gradle, charge de 12 à 15 à la fin) : vert, en 9 min 21 s en tout.

| Étape | Durée |
|---|---|
| Tests et couverture (777 tests, 3 ignorés) | 357 s |
| dont test D6 `five_million_messages_page_fast` (RPT.SCALE.01, en parallèle des autres) | **211 s** (240 s au passage précédent ; 187 s en Tâche 5) |
| Fuzzing court (7 cibles × 20 s, amorces seules) | **160 s** (22 à 25 s par cible) |
| Traçabilité | 115 exigences, 76 liens ; STRUCT.OPEN.03 et RPT.MUTE.01 `implemented` et couvertes |

Couverture des lignes : `ma-bits` 99,1 %, `ma-core` 100 %, `ma-decode` 98,4 %, `ma-es` 98,9 %, `ma-ffmpeg` 94,5 %, `ma-io` 98,8 %, `ma-open` 93,7 %, `ma-store` 96,9 %, `ma-testkit` 95,8 %, `ma-ts` 98,8 % (`ma-trace` 89,4 %, inchangé depuis M2a). Le test D6 représente à lui seul plus de la moitié de la durée de l'étape de tests.

Au 1er passage, `abandon_during_first_frame_wait_closes_the_file` (`ma-open`, Tâche 12) a échoué une fois : son dernier `release.send(())` rencontrait un récepteur déjà lâché avec le média fermé. C'est une course du test sous charge, pas du code ; le test passe 30 fois sur 30 seul. L'envoi final ignore désormais son résultat.
