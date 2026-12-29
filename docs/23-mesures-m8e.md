# Mesures de M8e : conformité vidéo

> Plan : `docs/superpowers/plans/2026-12-25-m8e-conformite-video.md` (Tâche 17). Branche `feat/m8e`. Commit mesuré : 08c14621 (§2 et §3).
> Date : 2026-12-27.
> Machine : celle de `14-mesures-m7.md` (Intel NUC, i7-10710U, 31 Gio, Ubuntu 24.04), **machine de bureau partagée** : la charge est relevée, jamais corrigée par une reprise.

Mesures **ciblées** seulement : la campagne complète est à la Tâche 17 du plan M8f. L'indexation est remesurée au §6.

## 1. Méthode

- `timeout 1500 cargo xtask measure --only PERF.CONF.01` : binaires release, trois tours alternés. Chaque tour lance le contrôle de syntaxe seul, puis avec la conformité, sur `mpts_long.ts` et sur `mp4_long.mp4` (`syntax_bench --mode check`, `--conformance`) ; puis il navigue dans `mp4_long.mp4` pendant le contrôle (`session_bench --analysis loop-syntax`). Une seule série, sans reprise. Charge à 1 min relevée au début de chaque tour.
- Le rapport est celui des médianes. Il porte sur la passe seule, hors indexation et hors interface.
- `results.json` porte `dirty` : deux archives de maquettes non suivies par git et cette documentation, en cours d'écriture ; le code mesuré est celui du commit.
- Conformité à ses réglages par défaut (règles DVB coupées). Aucun message sur ces deux fichiers.

## 2. PERF.CONF.01, coût de la passe (seuil : 1,5 sur le TS long)

| Fichier | Contrôle | 1 (charge 7,84) | 2 (6,01) | 3 (4,29) | Médiane | Rapport | Verdict |
|---|---|---|---|---|---|---|---|
| `mpts_long.ts` | syntaxe seule | 2 715 | 2 738 | 2 784 | 2 738 ms | | |
| | avec conformité | 3 808 | 3 928 | 3 813 | 3 813 ms | **1,39** | **tenu** (1,5) |
| `mp4_long.mp4` | syntaxe seule | 355 | 350 | 351 | 351 ms | | |
| | avec conformité | 404 | 407 | 402 | 404 ms | **1,15** | publié |

- **Seuil : 1,5 sur `mpts_long`, décision du porteur du 2026-12-27**, prise au vu de cette mesure. **Remesuré à la clôture** (code final ceb0b259, une série, charge 4,9 à 2,9, sous quota de 6 cœurs) : **1,43** sur `mpts_long`, tenu ; 1,12 sur `mp4_long` ; navigation inchangée (saut 30 ms, pas 2,2 et 3,5 ms, maximum 32 ms). La marge restante est mince : 0,07. Le seuil proposé, 1,25, n'était pas tenu. Le surcoût y est de 1,1 s pour environ 270 000 images, soit 4 µs par image. Il suit le nombre d'images, pas leur taille : `mpts_long` est fait d'images très petites, que le contrôle de syntaxe lit presque sans travail. C'est le cas le plus défavorable. Sur une vidéo à débit courant (`mp4_long`), le rapport est de 1,15.
- **Déjà fait** : 1,97 à la première version de la Tâche 11 (deux parcours du flux), 1,44 à la fin de cette tâche. La Tâche 17 calcule les POC sur les en-têtes que la règle d'ordre a déjà lus et garde les règles de profil du SPS actif. Relevé juste avant, un seul tour : 1,50 sur `mpts_long` et 1,18 sur `mp4_long` ; après : le tableau.
- **Pour descendre plus bas**, il faudrait que le découpeur de syntaxe donne ses en-têtes de slice à la conformité, au lieu que chacun les lise (relevé à `callgrind` avant l'optimisation, sur un extrait de 48 Mo : 31 à 40 % des instructions de la conformité). C'est un changement d'architecture entre `ma-es` et `ma-conform`, non fait. **Le gain attendu, un tiers du surcoût, donnerait environ 1,26 (calculé, non mesuré)**.

## 3. PERF.CONF.01, navigation pendant la passe

`mp4_long.mp4`, décodage matériel, contrôle avec conformité relancé dès qu'il finit. Le pas et le saut passent devant les lectures de fond : une seule passe, retenue, couvre toute la navigation.

| Critère | Seuil | Résultat | Verdict |
|---|---|---|---|
| Saut p95 (PERF.SEEK.01) | < 500 ms | **30 ms** | tenu |
| Pas avant p95 (PERF.STEP.01) | < 100 ms | **2,2 ms** | tenu |
| Pas arrière p95 (PERF.STEP.02) | < 100 ms | **3,4 ms** | tenu |
| Pas arrière, maximum (PERF.STEP.02) | < 250 ms | **31 ms** | tenu |

Mesures du moteur, sans la fenêtre. La passe ne ralentit pas l'indexation : elle ne part qu'une fois l'index complet (87 à 97 ms sur `mp4_long`). L'indexation elle-même a changé dans M8e (découpeur HEVC, drapeaux des images, historique des descripteurs vidéo) : son coût est au §6.

## 4. Points laissés à mesurer par les relectures

- **`sequences()` pendant l'indexation, plusieurs SPS en vigueur** (T5 m6). ES H.264 fabriqué, 75 000 images, 9 000 points d'accès, deux SPS de numéros différents qui alternent (3 000 séquences) : 0,94 à 0,98 s par appel, soit environ 0,1 ms par point d'accès, à payer à chaque appel fait pendant l'indexation. Le même flux à un seul SPS : 0,1 ms par appel. Après l'indexation, le résultat est gardé (moins de 0,01 ms). Flux extrême ; un flux d'une heure à deux SPS et un point d'accès par seconde coûterait environ 0,4 s (extrapolé). Pas de reprise incrémentale : en dette. Un tour, charge 5.
- **Coût de `PocWalker`** (T9 m8) : il ne lit plus que l'en-tête des slices (Tâche 11) et la passe de conformité ne s'en sert plus. Clos.
- **Point d'accès téléchargé deux fois** (T12 m5). Octets relus par la passe, sources comptées : 64 Ko sur 702 Mo (`mp4_long`), 8 à 32 Ko sur les MP4 courts du corpus, soit **une image par séquence**, celle qui donne les faits. Aucun point d'accès suivant n'est relu. Clos.

## 5. Faux positifs et flux de conformité

- **Corpus sain** : toutes les entrées `clean`, gros fichiers compris (`uhd_big`, `mpts_long`, `ts_cbr25_loop`, `mp4_long`), et douze dossiers HLS et DASH sains : **aucun message**, information comprise. Aucune entrée retirée de `clean`.
- **Fichiers fautifs par ailleurs** (coupure, pertes, PTS, manifestes) : la conformité ne dit rien de leur vidéo.
- **Flux de l'UIT-T présents en local** (`corpus/public`, 65 fichiers H.264 et HEVC) : aucune erreur, aucun avertissement. Deux informations `vid-level-mv` (CVSE2_Sony_B et CVSEFDFT3_Sony_E) : l'amplitude déclarée, 512, dépasse la limite du niveau 2.1 (256). Écart réel de la déclaration, simple majorant : d'où une information.
- **Règles DVB**, activées sur le corpus pour examen : les messages sont des écarts vrais (x264 et x265 sans description de couleur ni position de la chroma, formats hors tableaux, `fixed_frame_rate_flag` à 0). Elles restent coupées par défaut.
- **Fuzz** : cible `conform`, 60 s, 26 769 exécutions, aucun plantage. Séance complète : §7.

## 6. Clôture (Tâche 18) : vitesse d'indexation

`index_bench --syntax index` (release) sur `mpts_long.ts` (1,6 Go, 540 000 images), trois versions construites de la même façon, 14 tours alternés à ordre tournant, une seule série sans reprise, machine seule sur cette tâche, charge 2,1 à 2,9.

| Version | Médiane | Minimum | Écart interquartile |
|---|---|---|---|
| f5adc0e8 (0.9.1, avant M8e) | 4 508 ms | 4 262 ms | 118 ms |
| cf839546 (avant la Tâche 6) | 4 387 ms | 4 077 ms | 159 ms |
| a54375a8 (fin de M8e) | 4 506 ms | 4 116 ms | 151 ms |

| Comparaison | Rapport des médianes | Médiane des tours appariés | Rapport des minimums | Seuil +2 % |
|---|---|---|---|---|
| Fin de M8e / avant M8e | **-0,04 %** | +0,13 % | -3,4 % | tenu |
| Fin de M8e / avant la Tâche 6 | **+2,72 %** | +2,34 % | +0,97 % | **dépassé** |

- **Lecture.** M8e entier ne ralentit pas l'indexation de façon mesurable. Contre le point de départ de la Tâche 6, le seuil reste dépassé, comme en Tâche 6 (+2,02 %). D'un tour à l'autre, l'écart apparié va de -1,9 à +11,8 % : la série ne tranche pas à 1 % près. Le seuil n'a pas été changé et la série n'a pas été refaite. **Accepté par le porteur le 2026-12-27.**
- **Index `messages_span`** (schéma v25) : cette mesure **ne dit rien de son coût**, le fichier ne produit aucun message. À mesurer sur un flux qui en produit beaucoup.
- **Attente de TR 101 290** quand le contrôle vidéo prend l'unique créneau : non mesurée de bout en bout. Elle dure au plus la passe vidéo, soit environ 4 s pour 1,6 Go (§2), fichier en cache ; davantage sur un disque lent.

## 7. Clôture (Tâche 18) : fuzz, tests

**Fuzz** : les 17 cibles, 600 s chacune, corpus accumulé et amorces : **aucun plantage**, 11,9 millions d'exécutions. Quatre cibles ont tourné l'une après l'autre, les treize autres quatre à la fois ; débits non comparables entre elles.

| Cible | Exécutions | Cible | Exécutions |
|---|---|---|---|
| `ts_scan` | 651 814 | `syn_hevc` | 147 373 |
| `ts_scan_events` | 968 645 | `syn_mpeg2` | 1 409 266 |
| `ts_index` | 29 153 | `es_syntax` | 197 494 |
| `tr_analyzer` | 78 230 | `conform` | 161 515 |
| `es_h264` | 499 712 | `hls_parse` | 2 177 355 |
| `es_hevc` | 517 622 | `bmff_parse` | 1 051 323 |
| `es_mpeg2` | 704 981 | `dash_parse` | 1 798 822 |
| `es_audio` | 195 749 | `syn_h264` | 190 674 |
| `es_detect` | 1 141 065 | | |

**Tests** : Rust 4 522 sur 4 522, couverture d'au moins 90 % pour chaque crate soumise au seuil ; interface 1 259 (vitest), 15 et 164 (Playwright, transport simulé et pont), 18 fichiers sur 18 dans la fenêtre Tauri. Traçabilité sans erreur.

**Avis de sécurité ignoré** : RUSTSEC-2026-0724 (`zbus` 5.19.0, déni de service local), publié le 2026-12-26, amené par `tauri-plugin-single-instance`. Ignoré dans `deny.toml` par décision du porteur du 2026-12-27, tant qu'aucun correctif n'est disponible (`05-feuille-de-route-mvp.md`, « Reports de M8e »).

## 8. Brouillon des notes de M8e

> Brouillon, à reprendre dans les notes de la prochaine version (aucune n'est publiée à la fin de M8e).

**Conformité vidéo : la fiche de l'onglet Syntaxe**

- L'onglet Syntaxe s'ouvre sur une **fiche en clair** de la vidéo H.264, HEVC ou MPEG-2 : image, cadence, codage, couleur, HDR, accès, débit. La vue brute et la vue hexadécimale restent à côté, chacune avec sa bascule.
- Chaque ligne dit d'où vient sa valeur et porte un **verdict** : conforme, avertissement, erreur, en attente, sans objet, non déclaré. Elle mène au message du rapport et au champ du flux, à la souris comme au clavier.
- Une fiche par **séquence** : elle suit l'image courante, et les flèches passent d'une séquence à l'autre.

**Contrôles**

- **Ordre des unités**, **profil** (outils employés, drapeaux de contrainte et de compatibilité), **niveau** (taille, cadence, images de référence, débit et tampon déclarés, débit mesuré sur une seconde), **ordre de sortie**, **HDR**, et dans un TS présence des AUD et **descripteur vidéo de la PMT**.
- **Règles DVB** (ETSI TS 101 154) : accès aléatoire, formats, couleur. Coupées par défaut, à activer dans Réglages › Conformité vidéo.
- Une obligation de la norme non tenue est une erreur, une recommandation non suivie un avertissement. Ce qui n'a pas pu être jugé est dit, avec sa raison ; il n'est jamais montré comme conforme.
- Le contrôle part seul après l'indexation, en fond, et peut être annulé ou relancé. Il attend « Lancer le contrôle » quand il faudrait télécharger le média : MP4 et fMP4 distants, HLS et DASH en fMP4.
- Rapport : la famille Vidéo a sept sous-familles, à filtrer ; la barre d'état donne les erreurs et les avertissements de la vidéo choisie.

**Syntaxe**

- Valeurs nommées et en unités (couleurs, cadence, débit, luminances) ; SEI HDR, horodatages H.264, AFD, bar data, présence de CEA-708 et de HDR10+ décodés ; Dolby Vision reconnu avec son profil.
- HEVC : points de reprise relevés comme points d'accès ; cadence juste des vidéos entrelacées codées en images.

**Défauts corrigés**

- « Aller à » : une valeur tapée pendant qu'un saut aboutissait était effacée (depuis la 0.6.0).
- Un message qui cite une image vise maintenant la vidéo choisie, et non la vidéo par défaut du programme.

**À savoir**

- Un flux élémentaire brut sans cadence sûre, ou un TS sans horodatage, n'est jamais entièrement vert : son débit ne peut pas être jugé, et la fiche le dit.
- Un fichier qui change pendant le contrôle (enregistrement en cours) le fait échouer ; il faut le rouvrir.
- Dolby Vision et HDR10+ n'ont été essayés que sur des données construites, faute de fichiers réels.
- **Limites non vérifiées**, sur lesquelles « conforme » ne dit rien : compression minimale (`MinCR`), nombre de vecteurs et de slices par image en H.264, portée des vecteurs MPEG-2 (`f_code`), limites HEVC qui dépendent du tampon, listes de mise à l'échelle et outils des extensions de plage HEVC, bits par bloc.
- Hors de cette étape : simulation des buffers et contrôle des horodatages (M8f), texte des sous-titres (M10).
