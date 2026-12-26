# Mesures de M8d : MPEG-DASH

> Plan : `docs/superpowers/plans/2026-12-23-m8d-dash.md` (Tâche 18). Branche `feat/m8d`. Commits mesurés : 57adc920 (PERF.DASH.NAV.01, M-13) et 95070c16 (PERF.DASH.OPEN.01, affichages).
> Vague de correction finale (Tâche 19) : mesures refaites au commit 8db994c3, §7 ; **ce sont elles qui valent pour M8d**, les §2 à §4 gardent l'état d'avant.
> Date : 2026-12-26.
> Machine : celle de `14-mesures-m7.md` (Intel NUC, i7-10710U, 31 Gio, Ubuntu 24.04), **machine de bureau partagée** : la charge est relevée, jamais corrigée par une reprise.

Mesures **ciblées** seulement. La campagne complète (toutes les exigences `measure`) est reportée à la Tâche 17 du plan M8f (décision du porteur, 2026-12-26) ; PERF.MP4.OPEN.01 (option B, indexation en moins de 200 ms) y sera jugée.

## 1. Méthode

- `timeout … xvfb-run -a cargo xtask measure --only <exigence>` : binaire de mesure release, fenêtre Tauri sous Xvfb, serveur HTTP de test local. Trois exécutions, médiane des trois ; charge à 1 min relevée avant chacune, sauf pour le §5. Les exécutions n'ont pas toutes été entrelacées, et une série d'affichages (§6) a été arrêtée puis refaite après un changement d'ordre.
- MPD d'ouverture : 3 h, 5 Representations de 1 800 segments de 6 s, un par adressage, plus un à la borne de DASH.SEG.07 (200 000 segments par Representation) ; latence de 1 ms par réponse. Cinq ouvertures par adressage et par exécution, du clic sur « Ouvrir » à l'arbre peint ; la valeur jugée est la plus lente.
- MPD de navigation : segments de 6 s à 6 Mb/s, en `$Number$` et en `SegmentBase` (un fichier, requêtes `Range`), 500 segments, cache plafonné à 1 Gio (Réglages › Espace de travail) pour garder des segments hors du cache.
- `results.json` porte `dirty` : deux archives de maquettes non suivies par git, et cette documentation en cours d'écriture, étaient dans la copie de travail. Le code mesuré est celui des commits cités.

**Premier banc d'ouverture écarté.** Les trois premières exécutions (commit 57adc920, 116 à 988 ms, toutes sous le seuil) rouvraient le même MPD : l'arbre d'avant peut rester affiché un instant sous le numéro de la nouvelle session, et la sonde pouvait le prendre pour le nouveau. Chaque ouverture a désormais un MPD aux `@id` propres, que la sonde attend (95070c16). Les valeurs ci-dessous viennent des trois exécutions faites après cette correction. Le banc OTT (PERF.OTT.OPEN.01) garde ce défaut, déjà noté dans `05-feuille-de-route-mvp.md` ; la campagne de M8f devra en tenir compte.

## 2. PERF.DASH.OPEN.01 (seuil : 2 000 ms)

| Adressage | 1 (charge 1,38) | 2 (1,10) | 3 (1,57) | Médiane | Verdict |
|---|---|---|---|---|---|
| `SegmentTemplate $Number$` | 802 | 820 | 836 | **820 ms** | tenu |
| `SegmentTimeline` (1 800 `S`), à chaud | 118 | 119 | 141 | **119 ms** | tenu |
| `SegmentList` (1 800 `SegmentURL`), à chaud | 116 | 111 | 125 | **116 ms** | tenu |
| `SegmentBase`, à chaud | 112 | 117 | 121 | **117 ms** | tenu |
| `SegmentTimeline` à la borne (200 000), à chaud | 115 | 105 | 116 | **115 ms** | tenu |

- `$Number$` est la première série après le démarrage, les quatre autres sont prises à chaud : sa première ouverture prend 802 à 836 ms, les quatre suivantes 97 à 146 ms. L'écart suit donc l'ordre des ouvertures, pas l'adressage ; sa cause n'a pas été cherchée.
- Interface pendant le contrôle de fond : réponse de l'arbre à un clic, p95 de 27 à 29 ms, aucun échec.

## 3. PERF.DASH.NAV.01

| Critère | Seuil | 1 (charge 1,01) | 2 (3,17) | 3 (2,45) | Médiane | Verdict |
|---|---|---|---|---|---|---|
| `$Number$`, saut hors cache p95 | < 1 000 ms | 361 | 301 | 299 | **301 ms** | tenu |
| `$Number$`, pas en cache p95 (PERF.STEP.01) | < 100 ms | 95 | 76 | 85 | **85 ms** | tenu |
| `$Number$`, saut en cache p95 (PERF.SEEK.01) | < 500 ms | 225 | 242 | 241 | **241 ms** | tenu |
| `SegmentBase`, saut hors cache p95 | < 1 000 ms | 330 | 302 | 329 | **329 ms** | tenu |
| `SegmentBase`, pas en cache p95 | < 100 ms | 85 | 81 | 70 | **81 ms** | tenu |
| `SegmentBase`, saut en cache p95 | < 500 ms | 225 | 224 | 224 | **224 ms** | tenu |
| Sauts sans image (les deux) | 0 | 0 | 0 | 0 | **0** | tenu |

Le pas en cache a peu de marge (95 ms à la première exécution).

## 4. M-13 : parcours du dossier des téléchargements

Copie de `number.mpd` vers l'espace de travail : 9 006 fichiers, 2,77 Go. Test ignoré `dash_copy_walks_bench` (`crates/ma-engine/tests/download.rs`, commande dans son commentaire).

| | 1 (charge 7,56) | 2 (7,43) | 3 (7,40) | Médiane |
|---|---|---|---|---|
| Parcours | 181 | 181 | 181 | 181 |
| Durée cumulée | 1 700 ms | 1 683 ms | 2 250 ms | **1 700 ms** |
| Parcours le plus long | 22 ms | 20 ms | 325 ms | 22 ms |
| Copie entière | 3,8 s | 3,3 s | 26,4 s | 3,8 s |

- **Seuil de 1 s dépassé** : la taille est à mettre en cache en Tâche 19 (fait et remesuré, §7.3 : 0,3 ms).
- Le coût croît comme le carré de la taille copiée (un parcours par 16 Mio écrits environ, de plus en plus long). Extrapolé, non mesuré : de l'ordre de 100 s cumulées pour 20 Gio de segments de même taille, la limite par défaut de l'espace.
- La copie de la 3e exécution est bien plus lente (26 s) ; cause non établie (écritures disque probables). Les parcours n'en expliquent que 2 s.

## 5. Sondage d'un gros MPD (question Q6)

Durée du contrôle de fond complet (tous les segments sondés, 4 connexions), de l'ouverture à la fin. Une exécution, charge non relevée ; test ignoré `dash_probe_bench` (`crates/ma-engine/tests/dash_api.rs`).

| MPD | Latence du serveur | Requêtes | Durée |
|---|---|---|---|
| 3 h, 5 × 1 800 segments | 1 ms | 9 006 | 3,1 s |
| 3 h, 5 × 1 800 segments | 20 ms | 9 006 | 47,1 s |
| à la borne, 5 × 200 000 segments | 1 ms | 1 000 006 | 313,1 s |

- Un MPD courant de 3 h est entièrement contrôlé en quelques secondes sur réseau local et en moins d'une minute à 20 ms de latence. Le contrôle se fait en tâche de fond et ne bloque pas l'interface (§2) : la spec le tolère, **le réglage « au plus N par Representation » n'est pas nécessaire**.
- Le temps suit la latence et le nombre de segments (4 requêtes à la fois) : un MPD à la borne sur un serveur lointain prendrait plus d'une heure (extrapolé : 1 000 000 de requêtes à 20 ms, 4 à la fois, au moins 83 min). Cas extrême, signalé au porteur.

## 6. Affichages (hors critère)

Fenêtre Tauri, WebKitGTK sous Xvfb, du clic aux lignes peintes ; `MA_MEASURE_GREP=@dash-views`, aucun seuil. Médiane de trois exécutions (charge 2,80, 1,26, 1,65), sauf la table à 10 000 lignes : une exécution, trois affichages (`MA_MEASURE_WIDE=1`).

| Affichage | 100 Representations | 1 000 | 10 000 |
|---|---|---|---|
| Table des variantes (non virtualisée) | 0,11 s | 0,83 s | **57 s** (56 à 59) |
| Fenêtre de copie DASH | 0,10 s | 0,17 s | 2,3 s |
| Fenêtre de copie, cocher une case | 24 ms | 22 ms | 78 ms |

- **Table des variantes** : fluide à 100, moins d'une seconde à 1 000 ; à 10 000 la fenêtre est figée environ une minute à chaque affichage. Un MPD réel n'a que quelques dizaines de Representations ; signalé au porteur le 2026-12-26 ; à virtualiser si le besoin apparaît (« Reports de M8d »).
- **Fenêtre de copie à 10 000** : le départ y est refusé pour manque de place (35 Go estimés pour 20 Go libres dans l'espace de travail), avec sa cause ; ce n'est pas une lenteur.
- **Vue Manifeste**, MPD de 13,1 Mo et 310 032 lignes : MPD ouvert en 1,55 s ; vue affichée en 2,0 s, à chaque passage sur l'onglet ; saut à la dernière ligne en 0,16 s.

## 7. Après la vague de correction finale (Tâche 19, commit 8db994c3)

La vague a changé l'ouverture d'un MPD, son contrôle de fond, le cache de blocs (`ma-io`) et la mesure de l'espace de travail pendant une copie. Même méthode qu'au §1 : trois exécutions, PERF.DASH.OPEN.01 et PERF.DASH.NAV.01 alternées, puis le banc M-13 ; aucune reprise. Charge à 1 min relevée au lancement de chaque commande (qui commence par la construction). `results.json` porte `dirty` : les deux archives de maquettes non suivies par git, et cette documentation, écrite pendant le passage du §7.4 ; le code mesuré est celui du commit.

### 7.1 PERF.DASH.OPEN.01 (seuil : 2 000 ms)

| Adressage | 1 (charge 1,13) | 2 (1,54) | 3 (1,45) | Médiane | Avant (§2) | Verdict |
|---|---|---|---|---|---|---|
| `$Number$` (première série après le démarrage) | 1 101 | 798 | 806 | **806 ms** | 820 | tenu |
| `SegmentTimeline`, à chaud | 115 | 126 | 140 | **126 ms** | 119 | tenu |
| `SegmentList`, à chaud | 117 | 110 | 117 | **117 ms** | 116 | tenu |
| `SegmentBase`, à chaud | 108 | 125 | 108 | **108 ms** | 117 | tenu |
| `SegmentTimeline` à la borne, à chaud | 120 | 116 | 116 | **116 ms** | 115 | tenu |

Réponse de l'arbre pendant le contrôle de fond : p95 de 27 à 33 ms.

### 7.2 PERF.DASH.NAV.01

| Critère | Seuil | 1 (charge 2,82) | 2 (1,17) | 3 (1,51) | Médiane | Avant (§3) | Verdict |
|---|---|---|---|---|---|---|---|
| `$Number$`, saut hors cache p95 | < 1 000 ms | 303 | 298 | 285 | **298 ms** | 301 | tenu |
| `$Number$`, pas en cache p95 | < 100 ms | 75 | 60 | 64 | **64 ms** | 85 | tenu |
| `$Number$`, saut en cache p95 | < 500 ms | 226 | 241 | 208 | **226 ms** | 241 | tenu |
| `SegmentBase`, saut hors cache p95 | < 1 000 ms | 301 | 286 | 300 | **300 ms** | 329 | tenu |
| `SegmentBase`, pas en cache p95 | < 100 ms | 77 | 77 | 57 | **77 ms** | 81 | tenu |
| `SegmentBase`, saut en cache p95 | < 500 ms | 237 | 241 | 224 | **237 ms** | 224 | tenu |
| Sauts sans image (les deux) | 0 | 0 | 0 | 0 | **0** | 0 | tenu |

### 7.3 M-13 (seuil : 1 s de parcours cumulés)

| | 1 (charge 5,23) | 2 (5,05) | 3 (5,05) | Médiane | Avant (§4) |
|---|---|---|---|---|---|
| Parcours pendant la copie | 1 | 1 | 1 | 1 | 181 |
| Durée cumulée | 0,2 ms | 0,3 ms | 0,3 ms | **0,3 ms** | 1 700 ms |
| Copie entière | 3,4 s | 1,6 s | 1,5 s | 1,6 s | 3,8 s |

- **Tenu.** Le seul parcours est celui du départ, sur un dossier encore vide ; un parcours du dossier plein prend 14 ms.
- **Portée** : ces copies durent moins que les 5 s de validité de la mesure, qui n'a donc jamais expiré. Une copie plus longue reparcourt le dossier au plus toutes les 5 s, ou toutes les 50 fois la durée du dernier parcours si c'est plus long : environ 2 % du temps de copie au plus, par construction ; non mesuré. Près de la limite de l'espace, la taille est aussi remesurée avant tout refus.

### 7.4 Autres critères touchés par la vague

- **HLS (PERF.OTT.\*)**, refait **une seule fois** (contrôle, table et lecture des segments changés) : arbre des 5 variantes 797 ms (< 2 000 ; charge 4,57) ; saut hors cache 316 ms au p95 (< 1 000), aucun saut sans image, pas en cache 59 ms (< 100), saut en cache 257 ms (< 500 ; charge 2,30). Tenus, proches de `18-mesures-m8b.md`. Le défaut de sonde du §1 (arbre d'avant pris pour le nouveau) reste dans PERF.OTT.OPEN.01.
- **Non refaits, chemins touchés** : fichiers TS et MP4 locaux (PERF.OPEN.01, PERF.STEP.\*, PERF.SEEK.01, PERF.INDEX.\*, PERF.NET.01, PERF.MEM.01, PERF.XFER.01, PERF.PREFETCH.01, PERF.MP4.NAV.01). La vague touche `ma-io` (cache de blocs), l'index et la relecture TS, et la lecture MP4 ; les branches ajoutées au cache ne servent que si un segment est illisible, mais l'absence d'effet n'est pas mesurée. À juger à la campagne complète (Tâche 17 du plan M8f).
- **PERF.MP4.OPEN.01** : non mesuré en M8d, jugé à la même campagne ; il reste `validated`.
- **Statuts** : PERF.DASH.OPEN.01 et PERF.DASH.NAV.01 tiennent leurs seuils mais restent `validated` : `cargo xtask trace` ne compte pas comme preuve des mesures prises sur une copie qui contient des fichiers non suivis (`dirty`). La campagne de M8f, sur une copie propre, les fera passer à `implemented`.
