# Mesures de M8e : conformité vidéo

> Plan : `docs/superpowers/plans/2026-12-25-m8e-conformite-video.md` (Tâche 17). Branche `feat/m8e`. Commit mesuré : 08c14621 (§2 et §3).
> Date : 2026-12-27.
> Machine : celle de `14-mesures-m7.md` (Intel NUC, i7-10710U, 31 Gio, Ubuntu 24.04), **machine de bureau partagée** : la charge est relevée, jamais corrigée par une reprise.

Mesures **ciblées** seulement : la campagne complète est à la Tâche 17 du plan M8f. L'indexation (+2,02 % relevé en Tâche 6 pour un seuil de +2 %) est à remesurer en Tâche 18.

## 1. Méthode

- `timeout 1500 cargo xtask measure --only PERF.CONF.01` : binaires release, trois tours alternés. Chaque tour lance le contrôle de syntaxe seul, puis avec la conformité, sur `mpts_long.ts` et sur `mp4_long.mp4` (`syntax_bench --mode check`, `--conformance`) ; puis il navigue dans `mp4_long.mp4` pendant le contrôle (`session_bench --analysis loop-syntax`). Une seule série, sans reprise. Charge à 1 min relevée au début de chaque tour.
- Le rapport est celui des médianes. Il porte sur la passe seule, hors indexation et hors interface.
- `results.json` porte `dirty` : deux archives de maquettes non suivies par git et cette documentation, en cours d'écriture ; le code mesuré est celui du commit.
- Conformité à ses réglages par défaut (règles DVB coupées). Aucun message sur ces deux fichiers.

## 2. PERF.CONF.01, coût de la passe (seuil : 1,25 sur le TS long)

| Fichier | Contrôle | 1 (charge 7,84) | 2 (6,01) | 3 (4,29) | Médiane | Rapport | Verdict |
|---|---|---|---|---|---|---|---|
| `mpts_long.ts` | syntaxe seule | 2 715 | 2 738 | 2 784 | 2 738 ms | | |
| | avec conformité | 3 808 | 3 928 | 3 813 | 3 813 ms | **1,39** | **non tenu** (1,25) |
| `mp4_long.mp4` | syntaxe seule | 355 | 350 | 351 | 351 ms | | |
| | avec conformité | 404 | 407 | 402 | 404 ms | **1,15** | publié, sous 1,25 |

- **Le seuil n'est pas tenu sur `mpts_long`, et n'a pas été changé.** Le surcoût y est de 1,1 s pour environ 270 000 images, soit 4 µs par image. Il suit le nombre d'images, pas leur taille : `mpts_long` est fait d'images très petites, que le contrôle de syntaxe lit presque sans travail. C'est le cas le plus défavorable. Sur une vidéo à débit courant (`mp4_long`), le rapport est de 1,15.
- **Déjà fait** : 1,97 à la première version de la Tâche 11 (deux parcours du flux), 1,44 à la fin de cette tâche. La Tâche 17 calcule les POC sur les en-têtes que la règle d'ordre a déjà lus et garde les règles de profil du SPS actif. Relevé juste avant, un seul tour : 1,50 sur `mpts_long` et 1,18 sur `mp4_long` ; après : le tableau.
- **Pour descendre plus bas**, il faudrait que le découpeur de syntaxe donne ses en-têtes de slice à la conformité, au lieu que chacun les lise (relevé à `callgrind` avant l'optimisation, sur un extrait de 48 Mo : 31 à 40 % des instructions de la conformité). C'est un changement d'architecture entre `ma-es` et `ma-conform`, non fait. **Le gain attendu, un tiers du surcoût, donnerait environ 1,26 (calculé, non mesuré)** : le seuil ne serait pas atteint à coup sûr.
- **À trancher par le porteur** : garder 1,25 et faire ce changement plus tard ; juger le seuil sur `mp4_long` ; ou le porter à 1,5 sur `mpts_long`. Le seuil était « proposé, à confirmer par la mesure ».

## 3. PERF.CONF.01, navigation pendant la passe

`mp4_long.mp4`, décodage matériel, contrôle avec conformité relancé dès qu'il finit. Le pas et le saut passent devant les lectures de fond : une seule passe, retenue, couvre toute la navigation.

| Critère | Seuil | Résultat | Verdict |
|---|---|---|---|
| Saut p95 (PERF.SEEK.01) | < 500 ms | **30 ms** | tenu |
| Pas avant p95 (PERF.STEP.01) | < 100 ms | **2,2 ms** | tenu |
| Pas arrière p95 (PERF.STEP.02) | < 100 ms | **3,4 ms** | tenu |
| Pas arrière, maximum (PERF.STEP.02) | < 250 ms | **31 ms** | tenu |

Mesures du moteur, sans la fenêtre. La passe ne ralentit pas l'indexation : elle ne part qu'une fois l'index complet (87 à 97 ms sur `mp4_long`). L'indexation elle-même a changé dans M8e (découpeur HEVC, drapeaux des images, historique des descripteurs vidéo) : son coût est mesuré à part, avant la fusion (+2,02 % à remesurer).

## 4. Points laissés à mesurer par les relectures

- **`sequences()` pendant l'indexation, plusieurs SPS en vigueur** (T5 m6). ES H.264 fabriqué, 75 000 images, 9 000 points d'accès, deux SPS de numéros différents qui alternent (3 000 séquences) : 0,94 à 0,98 s par appel, soit environ 0,1 ms par point d'accès, à payer à chaque appel fait pendant l'indexation. Le même flux à un seul SPS : 0,1 ms par appel. Après l'indexation, le résultat est gardé (moins de 0,01 ms). Flux extrême ; un flux d'une heure à deux SPS et un point d'accès par seconde coûterait environ 0,4 s (extrapolé). Pas de reprise incrémentale : en dette. Un tour, charge 5.
- **Coût de `PocWalker`** (T9 m8) : il ne lit plus que l'en-tête des slices (Tâche 11) et la passe de conformité ne s'en sert plus. Clos.
- **Point d'accès téléchargé deux fois** (T12 m5). Octets relus par la passe, sources comptées : 64 Ko sur 702 Mo (`mp4_long`), 8 à 32 Ko sur les MP4 courts du corpus, soit **une image par séquence**, celle qui donne les faits. Aucun point d'accès suivant n'est relu. Clos.

## 5. Faux positifs et flux de conformité

- **Corpus sain** : toutes les entrées `clean`, gros fichiers compris (`uhd_big`, `mpts_long`, `ts_cbr25_loop`, `mp4_long`), et douze dossiers HLS et DASH sains : **aucun message**, information comprise. Aucune entrée retirée de `clean`.
- **Fichiers fautifs par ailleurs** (coupure, pertes, PTS, manifestes) : la conformité ne dit rien de leur vidéo.
- **Flux de l'UIT-T présents en local** (`corpus/public`, 65 fichiers H.264 et HEVC) : aucune erreur, aucun avertissement. Deux informations `vid-level-mv` (CVSE2_Sony_B et CVSEFDFT3_Sony_E) : l'amplitude déclarée, 512, dépasse la limite du niveau 2.1 (256). Écart réel de la déclaration, simple majorant : d'où une information.
- **Règles DVB**, activées sur le corpus pour examen : les messages sont des écarts vrais (x264 et x265 sans description de couleur ni position de la chroma, formats hors tableaux, `fixed_frame_rate_flag` à 0). Elles restent coupées par défaut.
- **Fuzz** : cible `conform`, 60 s, 26 769 exécutions, aucun plantage. La séance complète est à la Tâche 18.
