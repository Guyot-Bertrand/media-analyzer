# Mesures de M8f-bis : image perdue, export de diagnostic

> Plan : `docs/superpowers/plans/2026-12-28-m8f-bis-image-perdue-diagnostic.md` (Tâche 12). Branche `feat/m8f-bis`, commit b9be278e.
> Date : 2026-12-29.
> Machine : celle de `14-mesures-m7.md` (Intel NUC, i7-10710U, 31 Gio, Ubuntu 24.04), **machine de bureau partagée** : la charge est relevée, jamais corrigée par une reprise.

## 1. PERF.LOST.01 : vitesse d'indexation

`index_bench --syntax index` (release) sur `mpts_long.ts` (1,6 Go, 540 000 images, six vidéos, fichier en cache), contre la version d'avant l'étape (7b1e0ce9), construite de la même façon. 14 tours alternés, la référence d'abord un tour sur deux, une seule série sans reprise, rien d'autre de lancé par la tâche, charge à 1 min entre 2,7 (au début) et 1,5.

| Version | Médiane | Minimum | Maximum | Écart interquartile |
|---|---|---|---|---|
| 7b1e0ce9 (avant M8f-bis) | 4 247 ms | 4 056 ms | 4 641 ms | 145 ms |
| b9be278e | 4 199 ms | 4 046 ms | 4 460 ms | 104 ms |

| Comparaison | Rapport des médianes | Médiane des tours appariés | Rapport des minimums | Seuil +2 % |
|---|---|---|---|---|
| b9be278e / 7b1e0ce9 | **0,989** | 0,991 | 0,998 | **tenu** |

- **Lecture.** Aucun ralentissement mesurable, malgré l'empreinte de 32 octets prise à chaque paquet vidéo et les sept octets de plus par image en base. D'un tour à l'autre, l'écart apparié va de -6 à +6,5 % : la série ne dit pas que la version est plus rapide.
- Première image publiée : 115 ms des deux côtés. Mémoire au plus haut : 76 Mo des deux côtés (médianes).
- **Ce que la mesure ne dit pas** : `mpts_long` n'a ni perte ni message, et commence par sa PMT. Le coût d'un fichier très abîmé, ou dont une PMT annoncée n'arrive jamais (un compte par paquet jusqu'à la fin), n'est pas mesuré.
- **Porte de mesures.** `cargo xtask measure --only PERF.LOST.01` refait cette comparaison ; `MA_MEASURE_INDEX_REF` donne l'`index_bench` de référence (construction dans `xtask/src/measure/timing_bench.rs`). Sans lui, le critère manque. PERF.TIMING.01 a le même critère, donc la même référence.

## 2. Absence de faux positifs

`crates/ma-engine/tests/lost_clean.rs` (`clean_corpus_has_no_lost_picture`) : toutes les entrées TS du corpus, gros fichiers compris, les dossiers HLS et DASH, et les flux élémentaires de l'UIT-T (le corpus public n'a pas de TS). Aucune image au début perdu, aucune image abîmée, aucune cause, aucun des six messages de l'étape, hors des six entrées ci-dessous, dont aucune n'est tenue pour saine. Pour chaque fichier seul, un lecteur naïf du compteur de continuité voit la perte de son côté.

| Entrée | Cases | Abîmées | Dépendantes | Preuve |
|---|---|---|---|---|
| `tr_cc` | 0 | 1 | 24 | injecteur : un paquet de la vidéo retiré à 12 s |
| `tr_tei` | 0 | 1 | 24 | injecteur : un paquet de la vidéo en erreur à 2 s |
| `tr_pcr` | 0 | 1 | 0 | injecteur : un paquet de la vidéo retiré à 14,1 s |
| `tr_flood` | 0 | 248 | 238 | injecteur : défauts en masse |
| `tr_flood_5m` | 0 | 5 748 | 5 518 | injecteur : défauts en masse |
| `hls_ts_faults` | 0 | 1 | 0 | segment 3 absent du dossier (sa jonction ne fait pas de case) ; compteur de la vidéo avancé de 5 au segment 5 |

**Chaque message, raison et compte est levé pour de vrai** (`every_message_is_raised`) : dix flux amputés donnent les six messages, les cinq raisons, et les six formes de compte, dont les quatre doutes. La liste attendue vient des valeurs que la base sait relire : une variante nouvelle sans essai fait échouer le test.

**Balayage** (`ma-ts`, `tests/lost_pictures.rs`) : un paquet retiré, à chaque position des 60 premières images de trois vidéos à images B, tables comprises.

| Vidéo | Positions | Autant d'images que l'intact | Moins |
|---|---|---|---|
| `h264_720p_closed` | 7 078 | 7 076 | 2 (3 images de moins) |
| `hevc_720p_open_gop` | 3 459 | 3 457 | 2 (5 images de moins) |
| `mpeg2_576i_open` | 9 107 | 9 105 | 2 (3 images de moins) |

Jamais plus d'images que le fichier intact, aucune panique, et tout PTS et DTS lu est celui du flux, dans le même ordre. Les deux positions où il en manque sont la première PAT et la première PMT : les images d'avant la suivante ne sont pas indexées, et le rapport le dit. Le balayage entier (`any_lost_packet_adds_no_picture`, 7 min 15 s sur huit fils) est hors de la suite ordinaire : `cargo nextest run -p ma-ts --test lost_pictures --run-ignored only any_lost_packet`. La suite en garde une partie, `a_lost_packet_adds_no_picture` : tables, bords de chaque image, un paquet sur 32.

## 3. Fuzz

La cible `ts_index` vérifie en plus que la cause d'une image la précède en ordre de décodage, et que les images perdues ajoutées restent sous leur borne (20 000 par vidéo, puis une par perte). **Aucun plantage.**

| Cible | Durée | Exécutions |
|---|---|---|
| `ts_index` | 600 s | 23 654 |
| `es_h264` | 60 s | 36 713 |
| `es_hevc` | 60 s | 22 450 |
| `es_mpeg2` | 60 s | 57 142 |
| `es_syntax` | 60 s | 12 222 |
| `es_audio` | 60 s | 18 696 |
| `es_detect` | 60 s | 227 338 |

`ts_index` ne fait que 39 exécutions par seconde (une base par entrée) : la borne de 20 000 images n'est pas atteinte par le fuzz ; `hostile_losses_are_bounded` l'atteint.

## 4. Brouillon des notes de M8f-bis

> Brouillon, à reprendre dans les notes de la 0.10.0, à la fin de M8g.

**Images perdues (TS)**

- Une image dont il reste une trace a maintenant sa case et son numéro dans le bandeau, avec ce qui lui manque : « Début perdu », « Perdue », « Tronquée au début du fichier », « Début non lu ». Avant, elle disparaissait sans le dire, et tous les numéros suivants étaient décalés.
- Plusieurs images perdues de suite : une case chacune quand la cadence permet de les compter ; sinon une seule case, « nombre d'images inconnu » ou « environ N images perdues », et la numérotation qui suit est dite approximative.
- Le survol et le panneau Données disent la raison, les octets reçus, la position, les paquets perdus, et si le PTS est lu, estimé ou inconnu. Le rapport a un message qui mène à la case.
- Une image abîmée, ou qui peut dépendre d'une image perdue, porte la marque « Dégradée » jusqu'au point d'accès suivant. Une image refusée par le décodeur nomme l'image qui manque peut-être.
- Les analyses (conformité, timing, buffers, tailles, alignement) laissent ces images de côté et le disent : jamais d'accusation d'après un horodatage estimé, jamais de vert à leur place. L'image coupée par le début d'une capture est normale et n'empêche pas le vert.
- Un compteur de continuité répété avec un autre contenu est signalé comme une perte, et non plus pris pour un doublon.

**Exporter un diagnostic**

- Menus Fichier et Aide, et dialogue d'échec d'ouverture : un fichier **texte** à joindre à une demande d'aide, disponible même quand l'ouverture a échoué. Il contient les versions, les pistes, les en-têtes des paquets autour de l'image choisie, les entrées d'index, les messages et le journal ; ni image, ni son.
- Les noms de fichiers, de dossiers et de serveurs, et les textes tirés du flux, y sont remplacés par des noms fabriqués. Rien n'est envoyé : le fichier est écrit là où vous le demandez, à relire avant de le transmettre.

**À savoir**

- Les cases d'images perdues ne valent que pour le TS. Une capture prise en cours de diffusion a presque toujours une case de plus en tête.
- Les images reçues avant la première PMT ne sont pas dans l'index : un message en donne le nombre.
- Une image dont le début est arrivé avant la première PMT (« Début non lu ») n'est pas un bord normal : elle empêche le vert, à la différence de l'image coupée par le début de la capture. C'est très courant sur une capture brute.
- Une perte d'un multiple exact de 16 paquets ne se voit pas au compteur de continuité, donc n'a pas de case.
