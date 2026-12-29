# Mesures de M8f : timing et buffers

> Plan : `docs/superpowers/plans/2026-12-25-m8f-timing-buffers.md` (Tâche 17). Branche `feat/m8f`.
> Date : 2026-12-29.
> Machine : celle de `14-mesures-m7.md` (Intel NUC, i7-10710U, 31 Gio, Ubuntu 24.04), **machine de bureau partagée** : la charge est relevée, jamais corrigée par une reprise.

## 0. Campagne de clôture (2026-12-29, commit 38c159e4)

C'est la campagne qui fait foi : copie de travail propre (`dirty` = faux), référence d'indexation d'avant M8f fournie, 22 minutes, charge 2,2 au début et 1,8 à la fin. Lancée sous Xvfb avec les limites des commandes lourdes (`CPUQuota=900%`, `nice -n 10`), sorties brutes conservées hors du dépôt (`task-18-mesures/`). Critères : 57 tenus, 9 publiés sans seuil, 1 échoué, 3 manquants.

| Exigence | Critère | Seuil | Résultat | Verdict |
|---|---|---|---|---|
| PERF.TIMING.01 | durée par octet, buffers / TR 101 290 | < 2 | 0,155 | tenu |
| PERF.TIMING.01 | indexation contre 4ccc8386 | < 1,02 | 0,965 | tenu |
| PERF.TIMING.01 | graphes redessinés, p95 | < 100 ms | 62 ms | tenu |
| PERF.TIMING.01 | détail de la fenêtre relu, p95 | publié | 172 ms | publié |
| PERF.STEP.02 | `uhd_big`, pas arrière p95 | < 100 ms | 90 ms | tenu |
| PERF.JOB.01 | réponse p95 pendant l'indexation, décodage logiciel | < 100 ms | 52 ms | tenu |
| PERF.JOB.01 | réponse p95 pendant l'analyse, décodage logiciel | < 100 ms | **153 ms** | **échoué** |
| PERF.NET.01 | trois critères sur partage NFS | voir l'exigence | manquant | module noyau `nfsd` absent |

PERF.JOB.01 en décodage logiciel reste instable (30, 130 puis 153 ms le même jour ou la veille ; déjà 178 à 184 ms avant M8f, `14-mesures-m7.md`). Cause non recherchée ici. Les §1 et suivants décrivent les campagnes antérieures, faites sur des copies modifiées.

## 1. Campagne complète

Deux campagnes complètes le même matin, `cargo xtask measure` (commits 46e6a3e5 et 57c1b34e), 17 et 23 minutes, sans incident. La première a trouvé un vrai défaut, corrigé ; la seconde a tout remesuré sur le code corrigé. **Les deux sont publiées : la seconde n'efface pas la première.** Résultats marqués `dirty` (documents et deux archives de maquettes non commités) : ils ne valent pas preuve pour la version ; la Tâche 18 rejoue.

**Sorties brutes.** Conservées : la 2e campagne (57c1b34e), la passe de PERF.TIMING.01 du §2 (b9d16c36) et les journaux de fuzz (§6). Les deux premières sont dans l'espace de travail de l'étape, hors du dépôt : `.superpowers/sdd/2026-12-25-m8f-timing-buffers/task-17-mesures/` (`campagne-57c1b34e`, `timing-b9d16c36`). Les journaux de fuzz ne sont que dans `target/fuzz-logs/` : une purge du cache les efface. **Sans sortie brute conservée**, effacées au nettoyage de la tâche, donc non vérifiables après coup :

- toute la colonne « 1re » des deux tableaux, RPT.SCALE.01 à 1 244 ms compris ; les 540 ms et 0,4 ms de sa requête ;
- la passe ciblée de PERF.OPEN.01 (0 échec, 6,3 s) : le seul résultat conservé de cette exigence reste un **échec** ;
- §2 : les chiffres d'`uhd_big` et la réponse du moteur seul, sur 40 fenêtres ;
- §3 en entier (attente des analyses, `messages_span`) ;
- §4 en entier (avant et après, 180 configurations identiques).

La Tâche 18 rejoue la campagne sur un commit propre et garde ses sorties.

### Hors seuil ou manquants

| Exigence | Critère | Seuil | 1re | 2e (code corrigé) | État |
|---|---|---|---|---|---|
| RPT.SCALE.01 | rapport de 5 millions de messages, affichage max | < 1 000 ms | **1 244 ms** | 77 ms | **corrigé** |
| PERF.OPEN.01 | saut au-delà de l'index, échecs | < 1 | 0 | **1** | sonde corrigée, voir plus bas |
| PERF.STEP.02 | `uhd_big`, pas arrière p95 | < 100 ms | 98 ms | **105 ms** | au bord du seuil |
| PERF.JOB.01 | réponse p95 pendant l'indexation, décodage logiciel | < 100 ms | 46 ms | **114 ms** | instable |
| PERF.JOB.01 | réponse p95 pendant l'analyse, décodage logiciel | < 100 ms | 30 ms | **130 ms** | instable |
| PERF.NET.01 | trois critères sur partage NFS | voir l'exigence | manquant | manquant | module noyau `nfsd` absent : `sudo modprobe nfsd`, droits du porteur |

- **RPT.SCALE.01, défaut de M8e.** Les messages de l'image courante (`report_of_frame`) étaient cherchés par l'index des PID : les 5 millions de messages du PID étaient relus à chaque affichage, 540 ms, et les autres lectures attendaient. La recherche passe maintenant par la position : **0,4 ms**. L'essai du plan de requête, qui ne voyait rien, refuse désormais cet index. M8c donnait 60 ms ; aucune campagne complète n'avait tourné depuis.
- **PERF.OPEN.01, saut perdu.** Même signe que l'échec intermittent de M8b (`18-mesures-m8b.md` §3.2). La trace posée en M8c montre cette fois la cause directe : l'interface a reçu « 0 », l'image courante, et non 61 000. La sonde écrivait dans le champ sans l'événement `input` d'une frappe ; React ignore alors la saisie, et un rendu remet « 0 » (vérifié sur un champ d'essai ; avec `input`, la valeur tient). Que ce rendu soit tombé juste entre l'écriture et l'Entrée est **déduit, pas reproduit**. La sonde envoie maintenant `input`. Passe ciblée ensuite (`--only PERF.OPEN.01`) : attente signalée, image 61 000 peinte en 6,3 s, 0 échec. Un seul essai ne prouve pas la fin d'un défaut intermittent ; s'il revient, il faudra le chercher dans l'application.
- **PERF.STEP.02 et PERF.JOB.01** : aucune reprise pour la charge, relevée à 2,0 puis 3,0 au lancement de la série du pas arrière. Ces critères ont déjà varié ainsi (PERF.STEP.02 de 91 à 125 ms, PERF.JOB.01 jusqu'à 184 ms, `14-mesures-m7.md` §8, `18-mesures-m8b.md` §3). Cause non recherchée ici ; le pas arrière n'a plus de marge.

### Tenus dans les deux campagnes

| Exigence | Critère | Seuil | 1re | 2e |
|---|---|---|---|---|
| PERF.CONF.01 | mpts_long : contrôle avec conformité / syntaxe seule | < 1,500 | 1,410 | 1,426 |
| PERF.CONF.01 | mp4_long : contrôle avec conformité / syntaxe seule | publié | 1,137 | 1,114 |
| PERF.CONF.01 | mp4_long:jump p95 pendant le contrôle (PERF.SEEK.01) | < 500 ms | 30,1 ms | 30,0 ms |
| PERF.CONF.01 | mp4_long:next p95 pendant le contrôle (PERF.STEP.01) | < 100 ms | 2,1 ms | 2,3 ms |
| PERF.CONF.01 | mp4_long:prev p95 pendant le contrôle (PERF.STEP.02) | < 100 ms | 3,3 ms | 3,4 ms |
| PERF.CONF.01 | mp4_long:prev max pendant le contrôle (PERF.STEP.02) | < 250 ms | 30,5 ms | 32,2 ms |
| PERF.DASH.OPEN.01 | dash:open-number arbre max (SegmentTemplate $Number$) | < 2000 ms | 257 ms | 263 ms |
| PERF.DASH.OPEN.01 | dash:open-number réponse de l'arbre p95 pendant le contrôle de fond | publié | 36 ms | 28 ms |
| PERF.DASH.OPEN.01 | dash:open-timeline arbre max (SegmentTimeline, 1 800 S) | < 2000 ms | 140 ms | 123 ms |
| PERF.DASH.OPEN.01 | dash:open-timeline réponse de l'arbre p95 pendant le contrôle de fond | publié | 27 ms | 28 ms |
| PERF.DASH.OPEN.01 | dash:open-list arbre max (SegmentList, 1 800 SegmentURL) | < 2000 ms | 133 ms | 138 ms |
| PERF.DASH.OPEN.01 | dash:open-list réponse de l'arbre p95 pendant le contrôle de fond | publié | 27 ms | 28 ms |
| PERF.DASH.OPEN.01 | dash:open-base arbre max (SegmentBase) | < 2000 ms | 126 ms | 121 ms |
| PERF.DASH.OPEN.01 | dash:open-base réponse de l'arbre p95 pendant le contrôle de fond | publié | 28 ms | 28 ms |
| PERF.DASH.OPEN.01 | dash:open-capped arbre max (SegmentTimeline à la borne, DASH.SEG.07) | < 2000 ms | 105 ms | 102 ms |
| PERF.DASH.OPEN.01 | dash:open-capped réponse de l'arbre p95 pendant le contrôle de fond | publié | 27 ms | 27 ms |
| PERF.DASH.NAV.01 | dash-number:seek-uncached saut vers un segment hors cache p95 ($Number$) | < 1000 ms | 285 ms | 286 ms |
| PERF.DASH.NAV.01 | dash-number:seek-uncached sauts sans image | < 1 sauts | 0 sauts | 0 sauts |
| PERF.DASH.NAV.01 | dash-number:step-cached pas suivant p95 en cache (PERF.STEP.01) | < 100 ms | 77 ms | 77 ms |
| PERF.DASH.NAV.01 | dash-number:seek-cached saut p95 en cache (PERF.SEEK.01) | < 500 ms | 192 ms | 193 ms |
| PERF.DASH.NAV.01 | dash-single:seek-uncached saut vers un segment hors cache p95 (SegmentBase) | < 1000 ms | 285 ms | 296 ms |
| PERF.DASH.NAV.01 | dash-single:seek-uncached sauts sans image | < 1 sauts | 0 sauts | 0 sauts |
| PERF.DASH.NAV.01 | dash-single:step-cached pas suivant p95 en cache (PERF.STEP.01) | < 100 ms | 80 ms | 78 ms |
| PERF.DASH.NAV.01 | dash-single:seek-cached saut p95 en cache (PERF.SEEK.01) | < 500 ms | 192 ms | 193 ms |
| PERF.MP4.OPEN.01 | mp4_long première image (médiane de 3) | < 1000 ms | 59,8 ms | 72,2 ms |
| PERF.MP4.OPEN.01 | mp4_long indexation (médiane de 3) | < 200 ms | 89,3 ms | 101 ms |
| PERF.MP4.NAV.01 | mp4_long:jump p95 (PERF.SEEK.01) | < 500 ms | 30,6 ms | 30,5 ms |
| PERF.MP4.NAV.01 | mp4_long:next p95 (PERF.STEP.01) | < 100 ms | 2,0 ms | 2,4 ms |
| PERF.MP4.NAV.01 | mp4_long:prev p95 (PERF.STEP.02) | < 100 ms | 3,3 ms | 3,5 ms |
| PERF.MP4.NAV.01 | mp4_long:prev max (PERF.STEP.02) | < 250 ms | 30,0 ms | 31,9 ms |
| PERF.MP4.NAV.01 | hls_cmaf:v0:jump p95, segments en cache (PERF.SEEK.01) | < 500 ms | 10,7 ms | 10,3 ms |
| PERF.MP4.NAV.01 | hls_cmaf:v0:next p95, segments en cache (PERF.STEP.01) | < 100 ms | 0,5 ms | 0,6 ms |
| PERF.MP4.NAV.01 | hls_cmaf:v0:prev p95, segments en cache (PERF.STEP.02) | < 100 ms | 0,7 ms | 0,6 ms |
| PERF.MP4.NAV.01 | hls_cmaf:v0:prev max, segments en cache (PERF.STEP.02) | < 250 ms | 11,5 ms | 11,8 ms |
| PERF.OTT.SEEK.01 | ott:seek-uncached saut vers un segment hors cache p95 (6 s à 6 Mb/s, 1 Gb/s) | < 1000 ms | 301 ms | 301 ms |
| PERF.OTT.SEEK.01 | ott:seek-uncached sauts sans image | < 1 sauts | 0 sauts | 0 sauts |
| PERF.OTT.SEEK.01 | ott:step-cached pas suivant p95 dans un segment en cache (PERF.STEP.01) | < 100 ms | 60 ms | 69 ms |
| PERF.OTT.SEEK.01 | ott:seek-cached saut p95 dans un segment en cache (PERF.SEEK.01) | < 500 ms | 209 ms | 242 ms |
| PERF.OTT.OPEN.01 | ott:open-tree arbre des variantes max (5 × 1 800 segments, 1 ms) | < 2000 ms | 268 ms | 251 ms |
| PERF.OTT.OPEN.01 | ott:open-tree réponse de l'arbre p95 pendant le contrôle de fond | publié | 27 ms | 27 ms |
| PERF.TIMING.01 | mpts_long : durée par octet, buffers / TR 101 290 | < 2 | 0,145 | 0,149 |
| PERF.TIMING.01 | mpts_long : graphes redessinés dans la nouvelle fenêtre, p95 | < 100 ms | 62 ms | 64 ms |
| PERF.TIMING.01 | mpts_long : détail de la fenêtre relu, p95 | publié | 178 ms | 168 ms |
| PERF.OPEN.01 | uhd_big:open-cold première image max (cache froid) | < 2000 ms | 368 ms | 375 ms |
| PERF.SEEK.01 | uhd_big:jump p95 | < 500 ms | 352 ms | 382 ms |
| PERF.SEEK.01 | uhd_big:jump images fausses | < 1 images | 0 images | 0 images |
| PERF.SEEK.01 | uhd_big:jump p95 (décodage logiciel) | publié | 699 ms | 711 ms |
| PERF.STEP.01 | uhd_big:next p95 | < 100 ms | 74 ms | 73 ms |
| PERF.STEP.01 | uhd_big:next images fausses | < 1 images | 0 images | 0 images |
| PERF.STEP.01 | uhd_big:next-100pct p95 (images non contrôlées à 100 %) | < 100 ms | 76 ms | 82 ms |
| PERF.STEP.02 | uhd_big:prev images fausses | < 1 images | 0 images | 0 images |
| PERF.STEP.02 | uhd_big:prev max | < 250 ms | 203 ms | 235 ms |
| PERF.XFER.01 | uhd_big:xfer-fit octets par image max (zoom Ajusté) | < 4 Mo | 0,7 Mo | 0,7 Mo |
| PERF.XFER.01 | uhd_big:xfer-fit transferts pleine résolution (décodage matériel) | < 1 transferts | 0 transferts | 0 transferts |
| PERF.MEM.01 | memory-run pic RSS | < 2000 Mo | 1288 Mo | 1335 Mo |
| PERF.JOB.01 | uhd_big:job-respond p95 pendant l'indexation | < 100 ms | 33 ms | 37 ms |
| PERF.JOB.01 | uhd_big:job-respond p95 pendant l'analyse | < 100 ms | 64 ms | 59 ms |
| PERF.JOB.01 | uhd_big:job-cancel max | < 500 ms | 129 ms | 134 ms |
| PERF.JOB.01 | uhd_big:job-cancel résultats partiels illisibles | < 1 essais | 0 essais | 0 essais |
| RPT.SCALE.01 | tr_flood_5m:report fin max | < 1000 ms | 56 ms | 56 ms |
| RPT.SCALE.01 | tr_flood_5m:report hausse mémoire du moteur | < 200 Mo | 124 Mo | 108 Mo |

**PERF.MP4.OPEN.01 est tenue au seuil de l'option B** (indexation en moins de 200 ms) dans les deux campagnes.

## 2. PERF.TIMING.01

Passe ciblée `cargo xtask measure --only PERF.TIMING.01` sur le commit b9d16c36 (tour de correction), sorties brutes conservées. Elle est marquée `dirty` elle aussi, donc sans valeur de preuve pour la version (§1). Les deux campagnes (§1) donnent la même chose pour les trois derniers critères. Les seuils des buffers et du redessin sont **proposés, à confirmer par le porteur**.

| Critère | Seuil | Résultat | Verdict |
|---|---|---|---|
| Indexation de `mpts_long.ts` contre 4ccc8386 (avant M8f) | 1,02 | **1,002** (médianes) | tenu |
| Passe des buffers contre TR 101 290, durée par octet, `mpts_long.ts` | < 2 | **0,147** (1 245 contre 183 Mio/s) | tenu |
| Graphes redessinés dans la nouvelle fenêtre, p95 | < 100 ms | **61 ms** (max 70, 44 changements) | tenu |
| Détail de la fenêtre relu, p95 | publié | 160 ms (max 241, 40 changements) | sans seuil |

- **Indexation.** `index_bench --syntax index` (release), 1,6 Go, 14 tours alternés, une série sans reprise, charge 4,3 à 1,7 : médianes 4 040 ms avant, 4 049 ms après. **C'est maintenant un critère de la porte de mesures** : il lui faut l'`index_bench` d'avant M8f (`MA_MEASURE_INDEX_REF`, construction dans `xtask/src/measure/timing_bench.rs`). Sans lui, il est « manquant » et l'exigence n'est pas tenue ; les deux campagnes du §1 ne l'avaient pas.
- **Passe des buffers.** Trois tours, médianes ; TR 101 290 seul, sans les débits. `mpts_long` est fait d'images très petites, favorables aux buffers. **Sur `uhd_big` (4K), le rapport est de 2** : 12,1 s de buffers contre 5,9 s pour TR 101 290 et les débits ensemble (médianes de trois ouvertures, §3). Le critère ne porte que sur le TS long.
- **Redessin.** Application réelle sous Xvfb, analyses finies : du clic de zoom à l'animation qui suit le graphe redessiné avec les valeurs déjà lues. Le détail exact arrive ensuite ; il attend 80 ms que la fenêtre ne bouge plus, puis lit (dessin non compris dans le chiffre). C'est la première lecture du critère, « redessine les graphes » ; compter le détail le ferait dépasser 100 ms.
- **Réponse du moteur seul**, 40 fenêtres d'une seconde : dérive 0,3 ms au plus ; buffers, 8 ms en médiane sur `mpts_long`, 72 ms (124 au plus) sur `ts_cbr25_loop`, qui dépasse le débit de son niveau.

## 3. Dettes de M8e mesurées

**Attente des analyses, de bout en bout** (`session_bench --auto-wait`, réglages par défaut, onglet Timing ouvert, décodage matériel, trois ouvertures par cas, fichier en cache). Secondes depuis l'ouverture, médianes :

| Fichier | 1re image | Index fini | TR 101 290 et débits | Contrôle vidéo | Buffers |
|---|---|---|---|---|---|
| `mpts_long` (1,6 Go) | demandée tôt | 4,3 | 4,6 à 12,5 | 12,6 à 16,3 | 16,6 à 17,6 |
| | après l'index | 4,3 | **8,6 à 16,5** | 4,4 à 8,3 | 16,7 à 17,7 |
| `uhd_big` | demandée tôt | 3,5 | 3,8 à 9,9 | 9,9 à 13,1 | 13,4 à 25,6 |
| | après l'index | 3,4 | **7,2 à 13,1** | 3,5 à 6,9 | 13,4 à 25,6 |

- Dans le cas courant, TR 101 290 passe en premier. Si le mode de décodage n'est connu qu'après l'index, il attend tout le contrôle vidéo : **environ 4 s de plus**, comme estimé en M8e. Le timing (moins de 0,3 s) et les buffers ne le retardent pas : les buffers passent en dernier.
- Fichier en cache : sur un disque lent, l'attente suit la lecture.

**Index `messages_span` étendu aux messages d'image** (schéma v25). Un million de messages placés sur une image, sourdine coupée, base seule, sept tours alternés : 4 063 ms contre 3 778 avec l'ancien index partiel, soit **+7,5 %, 0,3 µs par message**. Aux réglages par défaut, une règle n'enregistre que 1 000 messages par PID : coût négligeable. Clos.

## 4. Débit au-delà du niveau (`ts_cbr25_loop`)

24,5 Mb/s au niveau 3.2 : MB grossit sans fin. L'état sauvegardé dépassait 512 Ko et aucun point de reprise n'était plus écrit.

| | Avant | Après |
|---|---|---|
| Passe des buffers (773 Mo) | 52 à 56 s | 2,4 s |
| Détail d'une seconde à 80 s | 19 s | 0,11 s |
| État sauvegardé, au plus (180 configurations fabriquées) | 9,4 Mo | 390 Ko |

- Mêmes défauts, mêmes épisodes, mêmes premières images ; 180 configurations au-dessus du débit donnent un résultat identique avant et après. **Une valeur change** : la pire valeur de `buf-mb-overflow` sur ce fichier passe de 12 044 981 à 12 044 829 octets (-152, soit 0,001 %), la simulation gardant au plus 65 536 morceaux de MB, elle repart environ neuf paquets plus tôt.
- **Délai dans EB** : la réponse vient en 0,1 s, mais reste **vide** à 80 s, et c'est juste : l'image est encore dans MB à l'instant de son décodage, EB est vide. Ces images ont leur défaut `buf-eb-underflow` ; l'infobulle le dit maintenant.

## 5. Corpus sain, preuves

Un fichier où rien n'est jugé, ou un gros fichier absent, fait échouer l'essai : « aucun constat » n'y suffit pas. Le contenu d'un VBV sans `vbv_delay` (0xFFFF), pris en route, est inconnu tant qu'il n'est pas plein à coup sûr : les images qu'il ne porte peut-être pas ne sont pas jugées, et la vidéo n'est alors jamais « conforme ».

`crates/ma-engine/tests/timing_clean.rs` : toutes les entrées `clean` (gros fichiers compris), douze dossiers HLS et DASH, et les flux de l'UIT-T présents en local. Aucun constat hors de ceux-ci, qui sont de vrais défauts : l'entrée quitte la liste saine de cette seule règle (`timing_except`), et l'essai tient l'image, la pire valeur et le nombre d'épisodes.

| Entrée | Règle | Preuve |
|---|---|---|
| `hevc_720p_open_gop`, `_from_cra` | `buf-tb-overflow` | jusqu'à 15,2 Mb/s entre deux PCR ; TB se vide à 14,52. Simulation naïve 1 668 octets, passe 1 659 |
| `mpeg2_576i_closed`, `_open` | `buf-mb-overflow`, `buf-mb-not-empty` | 541 et 525 Ko reçus avant leur DTS, pour 239 Ko de buffers. Naïve 311 817 octets, passe 312 058. `buf-mb-not-empty` n'a pas sa propre simulation : MB ne se vide jamais, ce que montre l'autre règle |
| `mpts_long`, six vidéos | `buf-tb-overflow`, `buf-mb-overflow` | niveau 1.2 : TB se vide à 0,69 Mb/s, MB à 0,46, et les images partent d'un bloc au débit du multiplex. image 176 : naïve 1 864 octets, passe 1 839 |
| `ts_cbr25`, `ts_cbr25_loop` | `buf-cpb-initial-delay` | FFmpeg ajoute à chaque image un délimiteur de 6 octets que x264 n'a pas compté dans son HRD : 4,4 périodes de 90 kHz par GOP |
| `ts_cbr25_loop` | `buf-mb-overflow`, `buf-eb-underflow` | 24,5 Mb/s au niveau 3.2, limite 24 : MB déborde à 13,0 s dans les deux simulations |
| `ts_cbr25_loop`, `mp4_long` | `tim-cadence-step` | deux images de même PTS à chaque raccord de la boucle, 22 raccords |

Les deux simulations diffèrent de moins de 1,5 % et accusent les mêmes fichiers ; l'origine de ces écarts n'a pas été cherchée cas par cas.

- **Flux de conformité de l'UIT-T `HRD_A_Fujitsu_3` : un vrai écart.** `buf-cpb-initial-delay`, images 32 et 64. Le flux déclare 45 000 périodes de 90 kHz ; la formule C-19 (H.265) n'en admet que 33 875 et 32 065, au débit constant de 599 040 bit/s qu'il déclare. Recalculé à part, d'après la taille des images. Les 64 autres flux publics ne lèvent rien.
- **Chaque règle du catalogue est levée pour de vrai** (`every_timing_rule_is_raised`) : onze fichiers du corpus, sept flux fabriqués, et le modèle seul pour `buf-cpb-initial-alt-range`, faute d'encodeur qui écrive ce délai alternatif.

## 6. Fuzz

Cibles `timing` (instants d'arrivée, cadence, audio, règles) et `buffers` (T-STD, CPB, estimation, DPB, VBV), 60 s ensemble : 108 257 et 29 767 exécutions, **aucun plantage**. `buffers` compare chaque modèle à lui-même, arrêté et relu à des endroits quelconques, et relit des états abîmés dont la somme est refaite. Séance complète des 19 cibles : Tâche 18.
