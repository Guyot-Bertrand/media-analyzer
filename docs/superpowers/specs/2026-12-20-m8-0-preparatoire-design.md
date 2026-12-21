# Étape préparatoire de M8 (M8-0) : alignement de chaque vidéo, points de reprise sur P

Spec de conception. Le 2026-12-20, le porteur a décidé de commencer M8 par une étape préparatoire. Elle remplace le compromis d'alignement de M7 et traite un point reporté de M7. Elle passe **avant M8a**.

## 1. Intention

Le fil rouge du projet, « une image et tout ce qui l'accompagne », doit valoir **pour n'importe quelle vidéo** d'un programme, et pas seulement pour la première.

M7 a retenu un compromis (spec M7 partie 3 §4, question 11) : toutes les vidéos d'un programme sont supposées partager PTS, cadence et images clés. Une vidéo secondaire reçoit donc l'alignement de l'image de même PTS de la vidéo de référence. Le compromis tombe dès que les vidéos d'un programme divergent :
- MV-HEVC (M12) ;
- angles multiples ;
- épissure propre à une vidéo ;
- MP4 dès M8b, où chaque piste a son propre repère de temps et sa propre liste d'édition.

Chaque étape bâtie sur le compromis (M8b, M9 pour la synchro A/V, M10 pour les sous-titres codés) alourdirait la reprise. D'où la décision de le traiter maintenant.

La même étape corrige deux défauts trouvés en M7 :
1. **Réserve de la Tâche 9b.** Prenons une portion du fichier sans aucune image de la vidéo de référence, dont l'audio reprend les PTS d'une portion précédente. Ses unités sont rattachées au segment 0 et mêlées à celles de la portion précédente. L'alignement est alors dit « complet » à tort.
2. **Points de reprise H.264 sur images P** (rafraîchissement progressif). Le moteur ne retient un point de reprise (SEI recovery point) que sur une image I. Sur `h264_360p_intra_refresh`, le mode RAP ne montre que l'image 0. Un test pont est marqué « échec attendu » (NAV.MODE.01). Le porteur l'a rattaché à cette étape le 2026-12-20.

Pour les sources du porteur (captures tcpdump, sorties de packagers), le second point compte en pratique : une capture qui commence au milieu d'un flux à rafraîchissement progressif n'a aujourd'hui **aucune image décodable**.

## 2. Objectifs

- **O1.** Pour toute vidéo V d'un programme, `alignment(V, N)` rend les unités des autres pistes du programme dans le repère de V. Aucune vidéo de référence n'intervient, et le résultat ne dépend que de V.
- **O2.** Deux vidéos d'un même programme peuvent avoir des PTS, des cadences et des ruptures différents. Chacune est alignée correctement.
- **O3.** Une unité n'est jamais rattachée à une portion du fichier où elle n'est pas. Le défaut de la Tâche 9b est corrigé et un test le fixe.
- **O4.** Un point de reprise H.264 sur une image P ou B devient un point d'accès :
  - il est visible en mode RAP ;
  - il sert de départ au décodage ;
  - l'image 0 cesse d'être le seul départ possible.
- **O5.** Rien ne régresse : alignement du corpus actuel, statuts (`Partial`, `NearDiscontinuity`, `Complete`), MPTS, épissures, bouclage du PTS, temps d'indexation (règle des 10 %), taille de la base temporaire.

## 3. Non-objectifs

- Point de reprise HEVC (SEI `recovery_poc_cnt`). Il demande une autre conception (résolution par POC) et un fichier de corpus. Il reste dans `docs/05`.
- Option « montrer les images avant la reprise » (images grises ou partielles). Non.
- Marque « en reprise » sur les images situées dans la fenêtre de reprise. Non : elles sont décodées depuis le point d'accès précédent et sont justes.
- Décodage du texte des sous-titres codés CEA-608/708 (M10). Cette étape ne change que leur présence (`captions`, déjà lue dans l'image de la vidéo choisie).
- Les usages de la vidéo de référence qui servent à **situer** un message, une occurrence TR 101 290 ou un point de débit sur une image (`ma-engine/src/report.rs`, `ma-ts` `frame_at` / `frame_span`, `ma-tr101290` `reference_program`). Ils restent sur la « vidéo par défaut du programme » (l'actuelle vidéo de référence), renommée dans la documentation seulement.

### 3.1 Reports et jalon de chacun (jalons proposés le 2026-12-20, à confirmer par le porteur)

Chaque report est inscrit dans `docs/05` (Tâche 10 du plan), avec son jalon :

| Report | Jalon | Raison |
|---|---|---|
| Point de reprise HEVC (SEI `recovery_poc_cnt`), résolu par POC, fichier de corpus HEVC à rafraîchissement progressif | **M9** (timing et conformité) | Même famille que l'ordre de sortie et les POC ; M9 revoit le timing des deux codecs. |
| Option « montrer les images avant la reprise » (sortie des images incomplètes, `OUTPUT_CORRUPT`) et marque « en reprise » sur les images de la fenêtre | **M11** (décodeurs instrumentés) | Montrer l'état d'un décodage incomplet relève de l'instrumentation des décodeurs. |
| Messages, occurrences TR 101 290 et points de débit situés sur l'image de la vidéo **choisie** plutôt que sur celle de la vidéo par défaut du programme | **M9** (timing, synchro A/V) | M9 est la première étape qui lit le rapport par rapport à une vidéo précise (synchro A/V). |
| Sous-titres codés CEA-608/708 : texte décodé et minuté par vidéo | **M10** (inchangé) | Le compromis disparaît ici : M10 n'a plus à revenir sur l'alignement. |

## 4. Anti-objectifs

- Un alignement « complet » qui contient des unités d'une autre portion du fichier.
- Une base temporaire ou un temps d'indexation qui croissent avec le nombre de vidéos d'un programme.
- Une image fausse ou partielle affichée parce qu'on a démarré le décodage sur un point de reprise.
- Un « Aller à » plus lent qu'aujourd'hui sur un flux sans point de reprise sur P.

## 5. Approches considérées

L'analyse du code (2026-12-20) a d'abord établi un point commun à toutes les approches. Un segment de PTS est borné dans le temps, jamais dans le fichier. De plus, le segment des unités n'avance que sur un point d'accès de la vidéo de référence (`seg_hint = current_seg(reference)`). Voilà la cause du défaut 9b.

- **A. Un repère par piste et une table de correspondance (retenue par le porteur le 2026-12-20).**
  - Chaque piste découpe ses propres segments.
  - Chaque unité est stockée une fois, dans le repère de sa piste.
  - Une petite table, d'une taille proportionnelle au nombre de discontinuités, relie les segments de chaque vidéo à ceux de chaque piste du programme, en temps et en position dans le fichier.
  - Une seule ligne par unité, quel que soit le nombre de vidéos. Le rattachement différé dans le repère de la référence disparaît, et le défaut 9b disparaît avec la borne en position. C'est le modèle de MP4.
- **B. Un rattachement par couple (unité, vidéo).** On reprend le modèle actuel pour chaque vidéo. C'est la refonte la plus légère, mais la base et le travail de rattachement sont multipliés par le nombre de vidéos. Écartée.
- **C. Segment calculé à chaque requête** à partir du PTS brut et de la position. La base est la plus petite, mais les requêtes deviennent délicates (dernière unité avant un instant, PTS répétés) et l'ambiguïté près d'une limite est à refaire à chaque appel. Écartée.

## 6. Conception de l'alignement (approche A)

### 6.1 Segments de piste

- **Toute piste du programme a ses segments** : audio, sous-titres, Teletext, données en PES, sections, SCTE-35. Ils sont tenus comme ceux des vidéos (`Segment` de `ma-ts/src/index.rs`), avec les mêmes bornes en temps (`lo`, `hi`, `anchor`, `anchor_raw33`), plus des **bornes en position** : octet du premier et du dernier paquet de la piste dans le segment.
- **Les vidéos reçoivent aussi des bornes en position** : premier et dernier paquet de leurs images dans le segment.
- **Ouverture d'un segment de piste.** Pour une piste en PES horodatés, sur l'une de ces deux conditions :
  - un `discontinuity_indicator` de PCR du programme ;
  - un PTS qui recule de plus de 1 s sous le maximum du segment, comme pour les vidéos.

  Contrairement aux vidéos, une piste n'attend pas de point d'accès : elle ouvre son segment à l'unité même. Pour une piste de sections sans PTS (SCTE-35, données), l'instant vient de l'heure d'arrivée estimée d'après les PCR, et le segment suit les ruptures de PCR du programme.
- **L'instant d'une unité** (`time`) est exprimé dans le repère de sa piste, croissant au sein d'un segment. On ne garde plus de `seg_hint` dans le repère de la référence.
- **Étendue d'un segment de piste dans le fichier** (choix du rédacteur, après relecture) : du premier paquet de la piste dans ce segment jusqu'au premier paquet de son segment suivant, **sans dépasser la fin de l'époque du programme** où il se trouve. Une époque se termine sur une rupture de PCR du programme : `discontinuity_indicator`, ou PCR qui recule ou saute de plus de la tolérance de 2.3 de TR 101 290. Le dernier segment s'étend jusqu'à la position indexée courante, puis jusqu'à la fin du fichier. Une piste clairsemée (sous-titres, SCTE-35) ou muette quelques secondes reste donc rattachée aux images qui suivent sa dernière unité (`LastAtOrBefore`). En revanche, une portion recopiée (fichiers mis bout à bout, cas 9b) ouvre une nouvelle époque et ne reçoit rien de la précédente. Les époques ne servent que de bornes, jamais de repère.
- **Une section sur plusieurs paquets** prend le segment du paquet où elle **commence**. L'entrée M10 de `docs/05` sur `SectionUnits::push` est corrigée du même coup.

### 6.2 Table de correspondance

- **Contenu.** Pour chaque couple (segment s d'une vidéo V, segment k d'une piste P) d'un même programme, elle donne :
  - si les deux segments se recouvrent **en position**, à l'écart de multiplexage près (`mux_skew_bytes` de M7 : 2 s au débit moyen) ;
  - le **décalage** entre les deux repères. Il se déduit des ancres, car les deux sont tirés de la même horloge de 33 bits du programme.
- **Taille et mise à jour.** Sa taille suit le produit des discontinuités, pas la durée. Elle est recalculée à chaque publication de l'index.
- **Ambiguïté.** Une image peut toucher deux segments de la piste : près d'une jonction, avec des PTS qui se recouvrent. Les unités en cause sont alors comptées comme **non alignées** (`NearDiscontinuity { unaligned }`), jamais rattachées au hasard. C'est la règle C15 actuelle, déplacée.

### 6.3 Requête d'alignement

L'image N de V a un instant T, une durée D, un segment s et une position o.

Pour chaque piste P du programme de V :
1. Trouver dans la table les segments k de P qui recouvrent s **et** dont les bornes en position contiennent o, à l'écart de multiplexage près. S'il n'y en a aucun, la piste n'a rien pour cette image. S'il y en a plusieurs, l'ambiguïté se traite comme au §6.2.
2. Traduire `[T, T + D)` dans le repère de k.
3. Appliquer les règles actuelles par type de piste (`Overlap`, `LastAtOrBefore`, `StartsIn`) sur `(pid, seg = k, time)`.

**Les statuts gardent leur ordre et leur sens :**
1. `Partial` si l'horizon ne couvre pas l'image, ou si des unités sans instant peuvent y tomber ;
2. puis `NearDiscontinuity` ;
3. puis `Complete`.

**L'horizon** (choix du rédacteur, après relecture) est tenu **par piste**, dans le repère de la piste : un couple (segment k, instant t) jusqu'où ses unités sont définitives. Les composantes actuelles sont gardées : audio en retard sur la vidéo, dernier PCR, PES ouverts, sections en cours. L'image est couverte pour la piste P si la fin de sa fenêtre traduite dans k, plus `MAX_UNIT_TICKS`, ne dépasse pas t, ou si l'horizon est déjà dans un segment postérieur à k. Un audio multiplexé avec plus de 2 s de retard reste donc `Partial` tant qu'il n'est pas écrit. Aucune vidéo n'intervient.

*Précision d'exécution (2026-12-21, Tâche 7)* : l'horizon porte aussi une **position** `offset`, jusqu'où toutes les unités de la piste dont le premier paquet précède cette position sont écrites (au plus la position indexée, au plus le début du PES ou de la section en cours). Elle est tenue pour **toute** piste, y compris une piste encore sans unité, et avance indépendamment du couple (segment, instant). Une piste sans unité, ou muette depuis une rupture de PCR, ne reçoit pas d'instant traduit du dernier PCR quand cette traduction n'est pas sûre (bouclage ou autre base de temps avant sa première unité) : c'est sa position qui dit jusqu'où elle est à jour. Une image sans segment candidat pour une piste est couverte si `offset ≥ o + écart de multiplexage`.

**Écart de multiplexage** : 2 s au débit TS médian du fichier d'après les PCR (`ArrivalClock`), donc le même pour toutes les vidéos. Avant le deuxième PCR, l'image est `Partial`. Le débit peut évoluer pendant l'indexation, ce qui ne change le résultat que près d'une jonction, comme en M7.

**Désambiguïsation** (§6.2) : on départage d'abord par le temps. Seul est retenu le segment k dont la fenêtre traduite tombe dans `[lo − 2 s, hi + 2 s]`. S'il en reste plusieurs, les unités de ces segments qui tombent dans la fenêtre sont comptées comme non alignées (`NearDiscontinuity`). La proximité d'une jonction (règle C19) se calcule à la requête ; l'index partiel `units_unaligned` peut disparaître.

**Repère des valeurs rendues** (choix du rédacteur, après relecture) : `UnitView.time` et `UnitView.seg` sont rendus **dans le repère de V** (instant traduit, segment s de V), pour qu'un client compare `time` à l'instant T de l'image. `seg_hint` porte le segment k de la piste, y compris pour une unité sans instant : c'est le segment de piste qui contient son paquet. Leur documentation est mise à jour.

**Captions.** `captions` reste lu dans l'image de V.

### 6.4 Base temporaire

La base temporaire ne sert que le temps d'une session : aucune migration à prévoir.

- **Table `units`** : on retire `seg_hint`, et `seg` / `time` passent dans le repère de la piste.
- **Nouvelle table `track_segments`** (pid, seg, bornes en temps, ancres, bornes en position). La table de correspondance est recalculée en mémoire et n'est pas stockée.
- **Index et taille.** Les index sont revus pour les requêtes du §6.3 et contrôlés par le test de plans existant (`unit_queries_use_their_indexes`). La taille par unité ne doit pas croître.

### 6.5 Contrat de l'API

Le contrat ne fait que grandir.

- `UnsupportedReason::NotReferenceVideo` et `NoReferenceFrame` restent dans le contrat, mais `alignment` ne les rend plus pour une vidéo d'un programme. Leur documentation le dit.
- Le champ public `seg_hint` (`api/syntax.rs`) reste et désigne désormais le segment de la piste de l'unité. Sa documentation le dit, et le contrat est régénéré.
- Aucun type n'est retiré.

### 6.6 Ce qui disparaît

- Le chemin du compromis de M7 dans `align.rs` : recherche de l'image jumelle, `pres_idx_of_pts` utilisé pour l'alignement, refus `no_reference_frame`.
- La file de rattachement différé dans le repère de la référence (`ProgramUnits.pending`, `RefView`, `resolve`).
- Le basculement des unités en attente quand la PMT change de vidéo de référence.

Les tests du compromis (`corpus_align.rs`, une dizaine : `secondary_video_*`, `two_twins_*`, `estimated_pts_never_matches`…) sont réécrits vers le nouveau comportement, ou retirés s'ils ne portent que sur les jumelles.

## 7. Conception des points de reprise sur P

1. **`ma-es`, `h264.rs` (`take`).** Un point de reprise est retenu sur toute image qui porte le SEI et une tranche, I, P ou B, et qui n'est pas déjà un point d'accès. `broken_link_flag` est gardé dans `RapClass::Recovery` ; `exact_match_flag` reste lu, sans effet.
2. **Index TS et ES, `start_for`, navigateur.**
   - La logique ne change pas : la fenêtre de reprise (`pres_span`, résolue sur `recovery_frame_cnt` images de référence) existe déjà.
   - Une image de la fenêtre se décode depuis le point d'accès précédent.
   - Le décodeur garde ses réglages : FFmpeg ne sort pas les images d'avant la reprise, et on n'affiche jamais d'image partielle.
3. **Liaison rompue.** Si `broken_link_flag` vaut 1, les images de la fenêtre ne peuvent pas être réparées depuis le point d'accès précédent. `start_for` les refuse alors, comme pour un BLA (`BrokenLink`), au lieu de reculer. Le point d'accès s'affiche comme « reprise ».
4. **Plafond de la fenêtre (256 images).** Quand la fenêtre de reprise est plafonnée, elle est traitée comme non résolue : on recule au point d'accès précédent au lieu de démarrer trop tard. Une image ne doit jamais être déclarée « absente de la sortie » à cause du plafond.
5. **Coût de `Raps::new`** (`ma-engine/src/frames.rs`). Le retour en arrière s'arrête dès que le plus ancien point d'accès trouvé est une reprise dont la fenêtre se termine avant le point d'accès suivant. Sur un flux fait presque uniquement de points de reprise, on évite ainsi de remonter jusqu'à 2^18 entrées par fenêtre.
6. **Rien ne change dans le contrat** : `RapName::Recovery` existe déjà.
7. **Piège connu.** `picture_types_and_indices_match_ffprobe` (`ma-ts/tests/source.rs`) compare le drapeau de point d'accès au `key_frame` de l'image décodée par ffprobe. Or ffprobe ne marque clé que l'image 0 sur `h264_360p_intra_refresh`. Ce fichier ne s'ajoute pas à ce test tel quel.

## 8. Corpus et tests

- **Nouveau fichier de corpus `ts_two_videos`.** Un programme, deux vidéos H.264 :
  - cadences différentes (25 et 50 i/s) ;
  - PTS de départ décalés d'au moins 1 s ;
  - de l'audio ;
  - une rupture de PTS propre à une seule des deux vidéos, au milieu du fichier.

  Il est produit par `cargo xtask corpus gen`, avec sa vérification (`verify_*`) et ses valeurs attendues relevées avec ffprobe. Aujourd'hui, aucun fichier du corpus n'a deux vidéos dans un programme.
- **Test du défaut 9b.** Mettre bout à bout `ts_tracks`, puis `ts_tracks` privé de sa vidéo 0x100. Aucune image de 0x100 n'est alors `Complete` avec des unités de la seconde copie, et ces unités ne sont rattachées à aucune image de 0x100.
- **Tests d'alignement de `ts_two_videos`.** Pour chaque vidéo, les unités audio rendues pour une image ont le PTS donné par ffprobe et couvrent la durée de l'image, de part et d'autre de la rupture propre à une seule vidéo.
- **Tests à garder verts sans modification** : `audio_overlap_matches_ffprobe`, `subtitles_last_at_or_before_and_scte35_starts_in`, `splice_never_aligns_a_unit_to_the_wrong_segment`, `mpts_all_programs_aligned`, `alignment_across_pts_wrap`, et les cas sans instant, arrêtés et à piste clairsemée de `corpus_align.rs`. `alignment_is_partial_until_horizon` garde son intention mais est adapté à l'horizon par piste.
- **Points de reprise** :
  - le test `h264_recovery_point_on_i_only` est réécrit, et le cas P devient une reprise ;
  - les tests de corpus de `h264_720p_recovery` sont étendus à `h264_360p_intra_refresh` :
    - fenêtres de 24 images à l'index ;
    - mode RAP sur 0, 25, 50 et 75 ;
    - pixels de « Aller à » 60 identiques à ceux d'un décodage depuis 0 ;
    - l'image 30 jamais demandée depuis 25 ;
  - un test synthétique de liaison rompue ;
  - le test pont de `navigation.spec.ts` perd son `test.fail`.
- **Mesures** :
  - temps d'indexation sur `mpts_long` et `uhd_big`, dans la règle des 10 % par rapport à `main` ;
  - taille de la base sur `mpts_long`, au plus celle de `main` (`docs/08-mesures-m2b.md` donne la référence de méthode) ;
  - résultats consignés dans un `docs/NN-mesures-m8-0.md`.

## 9. Exigences

Ce sont des critères modifiés de l'exigence MVP. Chacun porte une note datée, sans nouveau lot.

- **DATA.ALIGN.01.** Le critère du compromis de M7 (« Une vidéo d'un programme qui n'est pas sa vidéo de référence reçoit l'alignement de l'image de même PTS… ») est **remplacé** par :
  - « Pour toute vidéo d'un programme, les unités des autres pistes sont alignées dans le repère de cette vidéo, y compris quand les vidéos du programme ont des PTS, des cadences ou des ruptures différents (fichier `ts_two_videos`). »
  - et « Une unité n'est jamais rendue pour une image d'une autre portion du fichier ; une portion sans image de la vidéo choisie ne lui prête aucune unité. »
- **NAV.MODE.01.** Le défaut ouvert est fermé : en mode RAP, `h264_360p_intra_refresh` montre les images 0, 25, 50 et 75.
- **NAV.ORACLE.03.** « images I non IDR » devient « toute image portant un SEI recovery point ».

## 10. Documentation

- `docs/04-resultats-spike.md` §5 (choix des RAP) ; doc de `NavMode::Rap` et de `RapClass::Recovery`.
- Doc de module de `ma-ts/src/align.rs` et de `tracks.rs` : nouvelle règle.
- `docs/05` : barrer les entrées « Alignement propre des vidéos d'un programme », « Points de reprise H.264 sur des images P » et l'entrée M10 sur `SectionUnits::push`. Mettre à jour l'entrée sur les sous-titres codés : le compromis n'existe plus et le besoin de M10 est couvert. Garder l'entrée sur le point de reprise HEVC.

## 11. Organisation

- **Branche `feat/m8-0`**, tirée de `feat/m8-preparation` (déjà rebasée sur `main` après M7). Elle contient la spec et le plan de M8, dont celle-ci. Elle est fusionnée dans `main` avec l'accord du porteur, puis M8a part de `main` (plan M8a, Tâche 0).
- **Ordre.** Les points de reprise d'abord : ils sont indépendants et courts. Ensuite l'alignement, en commençant par le corpus et les tests de non-régression qui fixent le comportement actuel.
- **Exécution** par sous-agents, comme M7. Tests et mesures en local, délai borné sur toute opération.

## 12. Laissé au constructeur

- Structures exactes de la table de correspondance et de `track_segments`, nommage, découpage en modules.
- Index SQLite précis, sous la contrainte du test de plans et de la taille.
- Recette ffmpeg de `ts_two_videos` (sources de mire, `-streamid`, décalage par `-itsoffset` ou PTS retouchés ; rupture par concaténation d'une copie retouchée d'une seule vidéo).
- Forme du test 9b (fichier assemblé en mémoire ou entrée de corpus).

## 13. Choix du rédacteur (à vérifier par le porteur)

- Les points de reprise sur P **et sur B** deviennent des points d'accès.
- Pas d'option « images avant la reprise », pas de marque « en reprise ».
- Pour la liaison rompue : affichage « reprise », et images de la fenêtre refusées comme pour un BLA.
- L'HEVC est hors du lot.
- Les exigences sont modifiées sur place (lot MVP), sans nouveau lot.
- La localisation des messages et des occurrences reste sur la vidéo par défaut du programme (§3).
- Le champ `seg_hint` est gardé avec un sens nouveau, plutôt que retiré, à cause du contrat.

**Validé par le porteur le 2026-12-20** : choix du §13 acceptés, spec approuvée ; il demande que chaque report soit noté avec son jalon (§3.1).
