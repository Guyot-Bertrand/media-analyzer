# M4 — Syntaxe vidéo (H.264, HEVC, MPEG-2)

> Document de conception issu de l'échange avec le porteur du projet du 2026-12-04. Il détaille la ligne M4 de `05-feuille-de-route-mvp.md`.
> Entrées : `01-analyse-fonctionnelle.md` (§F5), `02-stack-technique.md` (§3.1, §3.2, §5.3, §5.5, §9), `03-brief-design.md` (§4.4, §4.5, §4.8, §4.9), `05-feuille-de-route-mvp.md` (dont « Reports de M2a vers M4 »), `requirements/mvp/syntaxe.yaml`, code de M2a à M3 (`ma-bits`, `ma-es`, `ma-ts`, `ma-open`, `ma-store`, `ma-core`).
> Normes de référence : ITU-T H.264 (§7.3, §7.4, annexes D et E), ITU-T H.265 (§7.3, §7.4, annexes D et E), ISO/IEC 13818-2 (§6.2, §6.3).

## 1. Intention

Le porteur vérifie la qualité de flux reçus ou capturés et cherche leurs défauts ; quand un défaut apparaît, il va voir où il tombe et ce qui l'entoure (voir la conception de M3, §1). M4 lui donne la **syntaxe des en-têtes vidéo**, champ par champ, pour l'image où il se trouve, et **signale les en-têtes fautifs de tout le fichier** dans le rapport, avec leur position, pour qu'il puisse y aller.

M4 livre, côté moteur, les lecteurs de syntaxe des trois normes vidéo du MVP et les données qu'en tirent l'onglet Syntaxe, le panneau Séquence/Image et les grilles de slices et de tiles. L'affichage relève de M6, l'API de requêtes de M5.

## 2. Décisions du porteur (2026-12-04)

1. **Périmètre : toutes les informations prévues** — les 9 exigences de `syntaxe.yaml`, l'onglet Syntaxe (03 §4.5), le panneau Séquence/Image (03 §4.8) et les grilles de slices et de tiles (03 §4.4).
2. **Contrôle de tout le fichier pendant l'indexation** (option A) : le mode rapide lit et contrôle les en-têtes de chaque image pendant la passe d'indexation et range chaque erreur dans le rapport ; l'arbre détaillé n'est construit qu'à la demande. Le surcoût est mesuré ; s'il dépasse **10 % du temps d'indexation** (règle de M3, mesurée sur `uhd_big` et `mpts_long`), le contrôle de tout le fichier passe à la demande, comme les contrôles TR 101 290.
3. **Organisation** (approche 1, §7) : trois crates `ma-h264`, `ma-h265`, `ma-mpeg2v` ; `ma-es` garde le découpage en images et appelle ces crates en mode rapide à la place de ses mini-lecteurs actuels.
4. Périmètre proposé et accepté (« c'est bon ») : en-têtes de tranche complets mais pas de données de macroblocs ou de CTU ; SEI listées, quelques-unes détaillées (§3.3) ; flux entrelacés couverts ; corpus de conformité ITU-T téléchargé ; pas d'écran (M6).

## 3. Objectifs

### 3.1 Un seul code de lecture, deux modes

Chaque élément de syntaxe est lu par une seule fonction, paramétrée par l'enregistreur de `ma-bits` (`Recorder` : `Fast` ou `TreeRecorder`, 02 §3.2). Le mode rapide sert l'indexation (valeurs utiles à l'index, contrôles), le mode détaillé construit l'arbre. **Les deux modes donnent les mêmes valeurs et les mêmes erreurs** (à tester, y compris par fuzzing différentiel). Le mode rapide doit rester entièrement optimisé : pas d'allocation ni de nom de champ construit quand on n'enregistre rien.

Les mini-lecteurs privés de `ma-es` (`h264.rs` : SPS partiel, PPS, début de la 1re tranche, SEI de point de reprise ; `hevc.rs` : identifiant de PPS ; `mpeg2.rs` : image, GOP, extension) sont **remplacés** par les nouvelles crates. L'index produit doit rester identique sur tout le corpus (mêmes entrées, mêmes types d'image, mêmes points de reprise) : c'est la garde de non-régression de ce remplacement. **Exceptions admises**, seulement si elles sont justifiées par la norme, consignées et listées nommément dans le test (comme les écarts avec TSDuck en M3) — par exemple un SPS à `pic_order_cnt_type` > 2, aujourd'hui lu comme le type 2. Un jeu de paramètres en erreur continue de servir à l'index et aux arbres des images suivantes pour tout ce qui a pu être lu ; ce qui n'a pas pu l'être rend les images qui en dépendent « non interprétables » (message), sans inventer de valeur.

**Ce que lit le mode rapide pendant l'indexation** : tous les jeux de paramètres en entier et **l'en-tête de chaque tranche** de chaque image (pas seulement la 1re), dans la limite d'une borne d'octets gardés par tranche fixée par le concepteur (plus grande que les 64 octets actuels) ; un en-tête qui dépasse la borne est lu jusqu'à elle, sans fausse erreur « tronquée », et lu en entier à la demande. C'est la lecture qui sert le mieux la priorité du porteur (« ne pas rater un vrai défaut »).

**Mesure et bascule (règle des 10 %)** : le surcoût est mesuré par rapport à l'indexation d'avant M4 (`main` à c988648), remplacement des mini-lecteurs compris. S'il dépasse 10 %, l'indexation ne garde que la lecture nécessaire à l'index (jeux de paramètres, 1re tranche) et les contrôles avec leurs messages passent à la demande. Ce contrôle à la demande parcourt les images **par l'index** (lecture des octets de chaque image, comme la navigation) : il marche de la même façon pour un TS et pour un ES brut, sans scanner de paquets.

### 3.2 Arbres de l'image courante (SYN.TREE.01 à 04)

Pour une image (entrée de l'index d'une piste vidéo, TS ou ES brut) :
- **arbre de gauche, paramètres actifs** : HEVC VPS/SPS/PPS, H.264 SPS/PPS référencés par la 1re tranche de l'image ; MPEG-2 sequence_header, sequence_extension et autres extensions de séquence, dernier group_of_pictures_header. Ce sont **les jeux en vigueur à cette image**, même si un SPS de même identifiant est redéfini plus loin ou plus tôt dans le flux. « En vigueur » veut dire **le dernier jeu de cet identifiant reçu avant l'image** (ce que font les décodeurs, FFmpeg et `trace_headers`). Un SPS (ou VPS) redéfini avec un contenu différent hors d'une image IDR/IRAP est interdit par la norme : c'est un contrôle de base (§3.4), signalé à la position de la redéfinition ;
- **arbre de droite, unités de l'image** : toutes les unités (NAL, ou start codes MPEG-2) dans l'ordre du flux, avec leur type, dépliables : en-têtes de tranche complets, SEI, AUD, jeux de paramètres répétés dans l'image, fin de séquence…
- chaque champ porte son **nom normatif** (non traduit), sa **valeur**, sa **longueur** et son **offset en bits depuis le début de l'unité** (RBSP), son **interprétation** quand elle a un sens (« High », « 4.0 », « B », « 4:2:0 »…) sous forme d'identifiant de message et de paramètres (02 §9 : le moteur ne produit pas de texte), et son **état** (correct ou erreur avec la règle violée) ;
- la somme des longueurs d'une unité égale la taille de son RBSP hors octets d'émulation, à l'octet près (SYN.TREE.02) ; la vue hexadécimale (SYN.VIEW.03) a besoin de la correspondance bit du RBSP → octet du flux, **octets d'émulation compris** : elle est fournie avec l'arbre.

Les arbres sont reconstruits à la demande en relisant les octets via l'index (02 §3.1) ; rien n'est stocké pour tout le fichier.

### 3.3 Ce qui est lu

- **H.264** : SPS (dont VUI et HRD, listes de mise à l'échelle), PPS (dont les groupes de tranches FMO et les listes de mise à l'échelle), en-têtes de tranche complets (réordonnancement des listes, tables de pondération, marquage des images de référence), AUD, fin de séquence et de flux, SEI.
- **HEVC** : VPS, SPS (dont VUI, HRD, ensembles de références à court terme, extensions de plage), PPS (dont tiles, listes de mise à l'échelle), en-têtes de segment de tranche complets (dont points d'entrée), AUD, EOS/EOB, SEI.
- **MPEG-2** : sequence_header, sequence_extension, sequence_display_extension, autres extensions (matrices de quantification, image), group_of_pictures_header, picture_header, picture_coding_extension, en-têtes de slice.
- **SEI** (H.264 et HEVC) : chaque message est listé avec son type et sa taille ; sont détaillés le point de reprise, les données utilisateur non enregistrées (UUID), **le timecode** (H.264 `pic_timing` avec `clock_timestamp`, HEVC SEI `time_code`) et, quand le VUI/HRD le permet, l'horloge d'image et la période de tampon. CEA-608/708 relève de M10, les métadonnées HDR de M9 : ces SEI sont listées sans détail.
- **Timecode et AFD** (DATA.PIC.01, « toutes les informations prévues ») : timecode des SEI ci-dessus et du `group_of_pictures_header` MPEG-2 ; **AFD** des données utilisateur (H.264/HEVC : SEI T.35 « DTG1 » ; MPEG-2 : `user_data` « DTG1 »). Les autres données utilisateur T.35 (CEA-608/708) sont listées sans détail (M10).
- **Hors périmètre** : données de tranche (macroblocs, CTU), contrôles de conformité avancés (profils, niveaux, DVB, ordre : V1/M9).

### 3.4 Erreurs de syntaxe dans le rapport (SYN.ERR.01, SYN.ROBUST.01)

- **Contrôles de base** : valeur réservée ou interdite, valeur hors de la plage que la sémantique de la norme impose à l'élément (par exemple `log2_max_frame_num_minus4` ≤ 12, `pic_order_cnt_type` ≤ 2), référence à un jeu de paramètres absent, unité tronquée, données en trop ou en moins à la fin du RBSP (`rbsp_trailing_bits`). Chaque contrôle cite sa règle (section de la norme) dans le message.
- Un élément fautif est marqué dans l'arbre, avec la règle en infobulle (via l'identifiant de message) ; **la lecture continue quand c'est sûr**, sinon l'arbre est partiel et se termine par une erreur « unité tronquée » ou « lecture impossible au-delà ».
- **Pendant l'indexation**, chaque erreur devient un message du rapport (famille « Syntaxe », à ajouter à `Family` ; identifiant de message par règle) avec sa position (octet), l'image concernée et, si possible, la piste. La sourdine (RPT.MUTE.01) s'applique ; un jeu de paramètres fautif répété à chaque image ne doit pas noyer le rapport (une occurrence par contenu distinct et par position est une piste, à décider par le concepteur).
- **Erreurs causées par une perte de transport** : une unité dans une image que l'index sait endommagée (trou de PES, perte de continuité, `damaged`) produit souvent des erreurs de syntaxe en cascade. Même principe qu'en M3 : elles sont **signalées, sans être masquées ni décomptées**, et portent un **lien de cause** vers la perte de transport quand l'image est marquée endommagée.
- Les parseurs ne paniquent jamais (fuzzing de 10 minutes par parseur sans panique, SYN.ROBUST.01).

### 3.5 Données Séquence/Image et grilles

Tirées de la syntaxe, sans décodage :
- **séquence** (DATA.SEQ.01) : codec, profil, niveau (et tier HEVC), résolution (rognage appliqué), fréquence d'images et balayage (VUI ou MPEG-2), SAR/DAR, chroma, profondeur de bits, taille de CTB (HEVC) ; nombre d'images, durée et débit moyen tirés de l'index ;
- **image** (DATA.PIC.01) : type d'image et type de NAL, index de décodage et de présentation (index), **POC calculé** (H.264 §8.2.1, HEVC §8.3.1) ou `temporal_reference` (MPEG-2), structure (image, champ haut, champ bas, MBAFF) et balayage, taille en octets (index), nombre de tranches et de tiles, jeux de paramètres présents dans l'image, timecode et AFD s'ils existent. Le POC calculé dépend des images précédentes : il est recalculé à la demande depuis l'IDR/IRAP qui précède (l'index connaît les points de reprise), sans être stocké par image. Vérification sans `trace_headers` (qui ne le donne pas) : sur le corpus, l'ordre des images par POC calculé égale l'ordre de présentation de l'index (PTS), dans chaque séquence ; les valeurs de syntaxe dont il dépend restent vérifiées contre `trace_headers` ;
- **grilles** : découpage de l'image en tranches (adresse de début de chaque tranche, en macroblocs ou CTU) et, en HEVC, en tiles (colonnes et lignes, uniformes ou non). Rendues en coordonnées de blocs et en pixels de l'image décodée.

### 3.6 Exactitude contre une référence (SYN.TREE.03, SYN.TREE.04)

L'oracle est le filtre `trace_headers` de FFmpeg (02 §5.3), déjà utilisé par le corpus. Sur les flux de conformité ITU-T H.264 et HEVC et sur un MPEG-2 du corpus, chaque champ des jeux de paramètres et des en-têtes de tranche égale celui de `trace_headers`. Un écart volontaire (par exemple un champ que FFmpeg ne lit pas, ou nomme autrement) est justifié par la norme et consigné, comme pour TSDuck en M3.

**Corpus** : un sous-ensemble ciblé des suites de conformité ITU-T H.264 (JVT) et HEVC (JCT-VC), publiques, téléchargées par `cargo xtask corpus fetch` (manifeste avec URL et SHA-256, cache hors Git, 02 §5.5). Choisir des flux qui couvrent : tranches multiples, FMO/ASO (Baseline), entrelacé (PAFF, MBAFF, champs), CABAC/CAVLC, 4:2:2 et 10 bits (High 10, Main 10), tiles uniformes et non uniformes, plusieurs jeux de paramètres, SEI variées. Plus des flux corrompus construits par le générateur (SPS à valeur réservée, NAL tronquée) pour SYN.ERR.01.

## 4. Non-objectifs

- L'onglet Syntaxe, le panneau Données et les overlays eux-mêmes (M6) ; l'API de requêtes et l'ordonnancement (M5).
- Les données de tranche, les décodeurs instrumentés et les overlays fins (M11).
- La conformité avancée (profils, niveaux, DVB, ordre de sortie, HRD calculé) : V1/M9.
- Les autres codecs (AV1, VP9, VVC, VC-1) et les SEI de sous-titres et HDR détaillées.
- La persistance entre sessions (décision de M2b).

## 5. Anti-objectifs (échec même si « ça marche »)

- **Un arbre qui ne correspond pas à l'image affichée** : mauvais jeu de paramètres (le dernier lu au lieu de celui en vigueur), unités d'une autre image. C'est l'anti-objectif « index ≠ image affichée » de 02.
- **Deux lectures de la même syntaxe qui divergent** (index et arbre, mode rapide et détaillé).
- **Une indexation ralentie** au-delà de la règle des 10 % sans bascule à la demande, ou une navigation dégradée.
- **Un rapport noyé** par la même erreur répétée à chaque image.
- **Un champ faux affiché avec assurance** : toute valeur lue est vérifiée contre `trace_headers` ou les flux de conformité ; ce qui ne peut pas l'être est marqué comme tel.
- **Une panique** sur un flux corrompu.

## 6. Contraintes

- Rust stable, `#![forbid(unsafe_code)]` hors des crates qui l'autorisent déjà, clippy `-D warnings`, couverture ≥ 90 % par crate, CI locale (`cargo xtask ci`) ; GitHub ne fait que construire sur une étiquette `v*`.
- Les noms d'éléments restent ceux des normes, en anglais ; interprétations et messages par identifiant et paramètres, traduits FR/EN dans les fichiers Fluent, catalogués.
- **Octets gardés par l'indexeur** : `ma-es` ne garde aujourd'hui que les premiers octets de chaque NAL (64 pour une tranche H.264, `MAX_HEADER_BYTES` sinon). Les jeux de paramètres doivent être lus en entier (un SPS avec VUI et HRD, un PPS avec listes de mise à l'échelle dépassent ces bornes), avec une borne haute raisonnable ; un en-tête de tranche plus long que les octets gardés (points d'entrée HEVC, tables de pondération) ne doit pas produire de fausse erreur « tronquée » en mode rapide.
- Mémoire bornée pendant l'indexation, quel que soit le flux ; aucun état qui croît avec la durée hors de la base de travail.
- Reports de M2a vers M4 (05) à traiter : `Rbsp::nal_bit` linéaire (dichotomie), erreur dans un `group` imbriqué non testée, `pic_order_cnt_type` > 2 accepté, double désemballage de la 1re tranche H.264.

## 7. Approches considérées

1. **Trois crates `ma-h264`, `ma-h265`, `ma-mpeg2v`** sur l'enregistreur de `ma-bits` ; `ma-es` les appelle en mode rapide et perd ses mini-lecteurs. Un seul code de lecture (02), chaque norme isolée avec ses tests, son oracle et sa cible de fuzzing ; coût : remplacer les mini-lecteurs sans changer l'index. **Retenue par le porteur.**
2. **Faire grossir `ma-es` sur place** : pas de nouvelles crates, mais `ma-es` mélangerait découpage et description de syntaxe, devient très gros, tests et fuzzing moins séparés.
3. (Écartée d'emblée) **Garder les mini-lecteurs pour l'index et écrire des lecteurs détaillés à côté** : deux codes pour la même syntaxe, contraire à 02, risque d'écart index/arbre.

## 8. Exigences touchées

SYN.TREE.01 à 04, SYN.ERR.01, SYN.ROBUST.01 (niveaux unit) ; SYN.VIEW.01 à 03 (niveau ui, M6 : M4 fournit les données nécessaires — positions, longueurs, correspondance bits/octets) ; IMG.GRID.01 (données des grilles ; affichage en M6), DATA.SEQ.01 et DATA.PIC.01 (données ; affichage en M6) ; PERF (règle des 10 %). Statut visé : `implemented` seulement pour les niveaux couverts.

## 9. Laissé au concepteur du plan

- L'API publique des trois crates (types des jeux de paramètres, de l'arbre, des données Séquence/Image et des grilles) et la frontière avec `ma-es` (trait `NalParser`).
- La façon de retrouver les jeux de paramètres en vigueur pour une image (position des jeux enregistrée dans l'index ou dans la base de travail, génération par identifiant…), tant qu'elle respecte l'anti-objectif §5.
- La liste exacte des contrôles de base par norme, leurs identifiants de message et la règle anti-noyade du rapport.
- Le placement des messages (sous-famille par norme ?) et la forme de `Family::Syntax`.
- Le choix précis des flux de conformité (taille raisonnable du téléchargement) et des écarts consignés avec `trace_headers`.
- La mesure du surcoût et sa présentation (comme 09 pour M3 : un `docs/10-mesures-m4.md`).
- Le découpage en tâches.

## 10. Choix du rédacteur (à vérifier par le porteur)

Après relecture de la conception par un concepteur (2026-12-04), ces points ont été tranchés par le rédacteur :

1. **Mode rapide** : jeux de paramètres en entier et en-tête de **chaque** tranche (pas seulement la 1re), dans une borne d'octets par tranche (§3.1).
2. **Bascule à la demande** : surcoût mesuré contre l'indexation d'avant M4, remplacement compris ; au-delà de 10 %, seuls les contrôles et leurs messages passent à la demande, par un parcours de l'index valable pour TS et ES brut (§3.1).
3. **Garde de non-régression de l'index** : identique sur le corpus, sauf exceptions justifiées par la norme, consignées et listées dans le test ; un jeu de paramètres en erreur sert encore pour ce qui a été lu (§3.1).
4. **Jeux « en vigueur »** = dernier reçu avant l'image (comme FFmpeg) ; redéfinition différente hors IDR/IRAP signalée comme erreur (§3.2).
5. **POC** : valeur calculée, recalculée à la demande depuis le point de reprise précédent, vérifiée par l'ordre de présentation de l'index (§3.5).
6. **Timecode et AFD** inclus en M4 (DATA.PIC.01) ; autres données T.35 listées sans détail (§3.3).
7. **Erreurs dues à une perte de transport** : signalées, avec lien de cause, jamais masquées (principe de M3, §3.4).
8. SEI détaillées au MVP : point de reprise, données utilisateur non enregistrées, timecode, horloge d'image, période de tampon ; les autres listées sans détail.
9. Grilles rendues à la fois en blocs et en pixels.
