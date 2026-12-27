# M8e : conformité vidéo et lecture lisible des paramètres — conception

Statut : validée par le porteur le 2026-12-25 (section « Paramètres actifs » comprise). Contour : `2026-12-25-m9-contour.md`. Brief de maquettes : `docs/21-brief-design-m8e.md`.

## 1. Intention

Un **opérateur technique, expert ou non, doit vérifier si un flux vidéo est conforme** (porteur, 2026-12-25). Aujourd'hui l'application montre la syntaxe (arbre bas niveau, lisible par un expert) et lève des erreurs de syntaxe et de plage ; elle ne dit pas si le flux respecte son profil, son niveau, les règles DVB, ni ce que valent ses paramètres en clair.

M8e ajoute :
1. une **fiche en clair** par vidéo : ce que le flux est (image, codage, couleur, HDR, accès, débit), avec un **verdict par ligne** et un lien vers le message et le champ brut ;
2. des **contrôles de conformité aux normes** (H.264, HEVC, MPEG-2 Video, ISO/IEC 13818-1, DVB ETSI TS 101 154) dans le rapport ;
3. une **colonne d'interprétation complète** dans la vue Syntaxe (valeurs nommées, unités).

Succès : sur un flux du corpus, l'opérateur lit la fiche, voit « conforme » ou les écarts, et chaque écart mène en un clic à son message et à son champ.

## 2. Buts, non-buts, anti-buts

**Buts**
- Conformité **aux normes seulement** (décision du porteur, option A). AVC, HEVC, MPEG-2 Video, dans **tout conteneur lu, MP4 compris** (TS, ES, MP4/MOV, fMP4, variantes HLS et DASH ; décision du porteur : option b, passe complète pour le MP4) ; règles propres au TS (DVB, Amd3, indicateur d'accès aléatoire) seulement sur un TS.
- **Règles DVB coupées par défaut**, activées **manuellement et explicitement** par l'opérateur (décision du porteur) : beaucoup de TS ne visent pas une diffusion DVB, et la présence d'une SDT (FFmpeg en écrit une par défaut) ne le prouve pas.
- Fiche en clair, verdicts, colonne d'interprétation, SEI décodées (HDR, T.35).
- Reports rattachés à M8e : point de reprise HEVC (`recovery_poc_cnt`), HEVC entrelacé codé en images (`field_seq_flag` = 0 : cadence), trois `ue` HEVC hors plage sans faute (`vps_num_layer_sets_minus1` > 1023, `vps_num_hrd_parameters`, `chroma_qp_offset_list_len_minus1` > 5), messages et occurrences situés sur l'image de la **vidéo choisie** (aujourd'hui : vidéo par défaut du programme, `Locator::frame`).

**Non-buts**
- **Gabarits de livraison** (valeurs attendues d'un diffuseur) : M15 ou plus tard, si le besoin se confirme.
- PTS/DTS, T-STD, HRD dynamique (CPB/DPB), VBV : **M8f**. M8e lit et interprète les paramètres HRD et les SEI de timing, mais ne simule aucun buffer.
- Découpe TS et extraction d'ES (F15) : hors de M8.
- Décodage des métadonnées dynamiques Dolby Vision (RPU) et HDR10+ au-delà de leur en-tête ; contenu des sous-titres CEA-608/708 (M10) ; VC-1 ; audio (M9).

**Anti-buts** (échecs même si « ça marche »)
- Une fiche dont le verdict contredit le rapport.
- Du texte produit par le moteur (tout passe par des clés Fluent, FR/EN).
- Des faux positifs sur les entrées saines du corpus (elles doivent rester sans message de conformité).
- Une navigation ou une indexation ralenties : la conformité tourne en fond, annulable.

## 3. Contraintes (inchangées)

Contrat de l'interface qui ne fait que croître ; moteur sans texte ; toute opération bornée et annulable en moins de 500 ms ; entrées hostiles (parseurs tolérants, arithmétique vérifiée) ; tests locaux sans Internet ; interface à 1366 × 768 ; typographie FR des `.ftl` (U+00A0 avant « : », U+202F avant « ; ») ; noms factices dans tout ce qui est publié.

## 4. Approches considérées

1. **Couche de faits dans le moteur (retenue par le porteur).** Chaque analyseur produit des faits typés à partir des SPS/PPS/VPS/VUI/SEI ; la fiche, les règles et la colonne d'interprétation les consomment. Une valeur est calculée une fois ; le verdict de la fiche est celui du rapport.
2. Interprétation calculée par l'interface à partir de l'arbre : écartée (doublon avec les règles, contradictions possibles).
3. Règles écrites directement sur l'arbre, fiche séparée : écartée (même doublon, règles illisibles).

## 5. Conception

### 5.1 Faits vidéo

Un type de faits partagé (dans `ma-core`), rempli par `ma-h264`, `ma-h265`, `ma-mpeg2v` :

| Thème | Faits |
|---|---|
| Image | taille codée, taille affichée après recadrage, SAR, DAR, balayage (progressif, entrelacé par trames ou par images, PAFF/MBAFF, `field_seq_flag`), structure d'image (`pic_struct`) |
| Cadence | images/s et trames/s, cadence fixe ou non, source (VUI, `pic_timing`, en-tête MPEG-2) |
| Codage | codec, profil (et drapeaux de contrainte, compatibilités), tier, niveau, format de chroma, profondeurs luma/chroma, codage entropique, images de référence, DPB maximal, tuiles et WPP (HEVC) |
| Couleur | primaires, transfert, matrice, plage (limitée/complète), position de la chroma, présence de la description de couleur |
| HDR | nature déduite (SDR, HLG, PQ/HDR10, HDR10+, Dolby Vision et son profil), mastering display (primaires, point blanc, luminances en cd/m²), CLL (MaxCLL, MaxFALL), transfert alternatif |
| Accès | images clés (IDR, CRA, BLA, I + point de reprise), intervalle mesuré maximal et moyen, signalisation dans le TS (indicateur d'accès aléatoire), AUD présents |
| Débit | HRD présent (NAL, VCL), débit et taille de CPB déclarés, CBR/VBR ; débit mesuré (depuis l'index, fenêtre glissante d'1 s) |

Les données de séquence actuelles (`SeqInfo`, bloc Séquence du panneau Données) sont **dérivées des faits** : une seule source, le type d'API existant reste tel quel (le contrat ne fait que croître).

Chaque fait porte sa **source** : unité (paramètre actif ou SEI) et chemin du champ, pour « aller au champ ». Les faits sont rattachés à une **séquence** : une nouvelle séquence commence quand un paramètre actif change de contenu ; la fiche montre la séquence de l'image courante et permet de passer aux autres. Valeur inconnue (champ absent) : fait « non déclaré », jamais une valeur inventée.

### 5.2 Interprétation et SEI

- **Tables nommées** à ajouter : `colour_primaries`, `transfer_characteristics`, `matrix_coefficients` (ITU-T H.273), `video_format`, `pic_struct`, AFD, types de SEI manquants. Les noms normatifs restent non traduits (`Interp::Name`) ; les libellés descriptifs passent par Fluent (`Interp::Msg`).
- **Unités et valeurs dérivées** dans la colonne d'interprétation : taille après recadrage, cadence, débits HRD en Mb/s, tailles de CPB en Mbit et en secondes, délais en ms, luminances en cd/m².
- **SEI à décoder** (aujourd'hui opaques) : mastering display colour volume (137), content light level (144), alternative transfer characteristics (147), T.35 : HDR10+ (ST 2094-40, en-tête et application), bar data, CEA-708 (`cc_data` : nombre et types, sans texte) ; `time_code` H.264 de `pic_timing` (horodatage). Unité Dolby Vision (NAL 62 HEVC, 28 AVC) : détectée ; configuration lue depuis le descripteur DVB/ATSC Dolby Vision du TS ou la boîte `dvcC`/`dvvC` d'un MP4.

### 5.3 Contrôles de conformité

Famille `Video` du rapport (existante), sous-familles nouvelles : `order` (ordre des unités), `profile`, `level`, `output` (ordre de sortie), `systems` (ISO/IEC 13818-1), `dvb` (TS 101 154), `hdr`. Chaque contrôle a un identifiant, une clause citée, une gravité et des paramètres ; il est activable par sous-famille dans les réglages (F18). Catalogue de départ (à figer dans les exigences) :

- **Ordre des unités** : AVC (AUD en tête, SPS/PPS avant leurs slices, SEI avant la 1re unité VCL de l'access unit, buffering period en tête des SEI, EOS/EOB à leur place) ; HEVC (VPS/SPS/PPS, SEI préfixe et suffixe, AUD) ; MPEG-2 (en-tête de séquence avant GOP et image, extensions obligatoires).
- **Profils** : outils employés compatibles avec le profil déclaré (par exemple CABAC ou B en Baseline, transformée 8×8 hors High, profondeur > 8 bits en Main, chroma 4:2:2 en Main10) ; cohérence des drapeaux de contrainte et de compatibilité.
- **Niveaux** : limites des tables de niveaux (AVC tableau A-1 : MaxMBPS, MaxFS, MaxDpbMbs, MaxBR, MaxCPB, MaxVmvR, avec les facteurs de débit du profil et du HRD, NAL ou VCL ; HEVC tableaux A.6/A.7 selon le tier : MaxLumaPs, MaxCPB, MaxBR, MaxLumaSr, tuiles, segments de slices ; MPEG-2 : taille, cadence d'échantillons, débit, VBV). Débit jugé sur le **déclaré** (HRD) et sur le **mesuré**, distingués dans le message.
- **Ordre de sortie** : AVC (POC = 0 sur IDR, incréments cohérents, monotonie dans l'ordre de sortie) ; HEVC (POC et ordre des PTS cohérents) ; écarts entre ordre des POC et ordre des PTS.
- **Systems (13818-1)** : AUD présent dans chaque access unit AVC/HEVC transporté en TS ; descripteur vidéo AVC/HEVC du PMT cohérent avec le SPS (profil, niveau, drapeaux).
- **DVB (ETSI TS 101 154 V2.10.1 (2026-05), version citée dans les messages ; coupé par défaut)** : intervalle entre points d'accès aléatoire ≤ 5 s en AVC et HEVC, mesuré en DTS (en MPEG-2, 500 ms recommandés seulement) ; indicateur d'accès aléatoire posé sur les paquets qui portent un point d'accès, et paramètres actifs présents à ce point ; contraintes de format SD/HD/UHD (résolutions, cadences, profils et niveaux admis selon le codec) ; VUI requis (aspect, description de couleur, timing) ; signalisation HDR (HLG, PQ) conforme.
- **HDR** : PQ sans SEI mastering display ni CLL (information : TS 101 154 §5.14.4.4.3 l'admet) ; MaxFALL > MaxCLL ; CLL au-delà de la luminance maximale du mastering display ; PQ ou HLG sans primaires BT.2020 ; RPU Dolby Vision sans signalisation (ou l'inverse) ; HDR10+ sans PQ.
- **Reports** : point de reprise HEVC (`recovery_poc_cnt` résolu par POC, comme point d'accès) ; cadence HEVC doublée seulement si `field_seq_flag` = 1, exposée pour l'entrelacé codé en images ; fautes posées sur les trois `ue` hors plage.

### 5.4 Données à ajouter à l'index

- **Indicateur d'accès aléatoire** du TS, par access unit (lu au paquet, aujourd'hui sans consommateur).
- **EOS/EOB** par access unit.
- Le POC n'est pas indexé : il est calculé pendant la passe de conformité, qui parcourt toutes les access units.
Ces ajouts changent la version du schéma de la base temporaire.

### 5.5 Calcul

La conformité tourne avec le contrôle de syntaxe (même passe, en fond, annulable, progression), une fois par vidéo. Elle **démarre d'elle-même après l'indexation** pour la vidéo choisie (politique de lancement existante), et un réglage permet de la couper ; sinon une fiche resterait « en attente » sur un fichier où personne n'a lancé le contrôle.

**Exception : contenu fMP4 ou MP4 distant (décision du porteur, 2026-12-27).** Sur un MP4 ou fMP4 en HTTP, et sur une variante HLS ou DASH en fMP4, la passe **attend « Lancer le contrôle »**, et aucune de ses requêtes ne part avant. L'indexation d'un MP4 n'en lit que les en-têtes : la passe téléchargerait tout le reste. Les segments d'une variante fMP4 sont déjà lus par l'indexation, et ne sont redemandés que si le cache les a lâchés. L'utilisateur doit comprendre clairement pourquoi les détails manquent : la raison, avec un renvoi clair vers ce bouton, se lit partout où le manque se voit (fiche, lignes en attente, rapport, barre d'état). Une variante HLS en TS n'est pas concernée.

**MP4, MOV, fMP4** : le contrôle de syntaxe y tourne aujourd'hui pendant l'indexation, pour toutes les pistes à la fois, et `BmffMedia` n'expose pas de passe à la demande. M8e crée une **passe de conformité à la demande pour le BMFF**, par vidéo, sur le modèle de celle du TS et des ES (décision du porteur : passe complète), sans alourdir l'indexation. La fiche se calcule à partir des paramètres actifs, sans parcourir le flux : elle s'affiche tout de suite, avec des verdicts « en attente » jusqu'à la fin de la passe pour les règles qui demandent le flux entier (intervalles d'accès, ordre de sortie, débit mesuré).

### 5.6 API et interface

- **API** : `video_sheet(video, sequence?)` rend les faits groupés par thème, avec pour chaque ligne une valeur structurée (le texte vient de l'interface), un verdict (conforme, avertissement, erreur, en attente, non applicable, non déclaré), les identifiants des messages liés et la position du champ source. `video_sequences(video)` liste les séquences (première image, paramètres actifs).
- **Fiche en clair** : vue principale de l'onglet **Syntaxe** (pas d'onglet séparé ; maquettes du 2026-12-25, `docs/design/HANDOFF.md` section M8e). Deux bascules : **Vue brute** (arbre à droite) et **Vue hexadécimale** (octets, sous la fiche). La vue brute porte une section repliable « Paramètres actifs », puis l'access unit courante : les VPS, SPS et PPS ne sont dans l'access unit qu'aux points d'accès, et « Champ » doit toujours trouver sa cible.
- **Valeur brute** : seconde colonne discrète si la place suffit, au survol sinon (automatique).
- **Résumé** : barre d'état (« Conformité vidéo : n erreurs · n avertissements », clic = fiche), en plus de la LED de l'onglet.
- **Colonne d'interprétation** : enrichie (5.2).
- **Rapport** : nouvelles sous-familles, filtre par sous-famille.
- **Réglages** : section « Conformité vidéo » (activation par sous-famille).
- **Messages sur la vidéo choisie** : `Locator::frame` utilise la vidéo choisie de l'onglet quand elle appartient au programme du message.

### 5.7 Corpus et tests

- Entrées saines (existantes) : **aucun** message de conformité vidéo (garde contre les faux positifs).
- Entrées fautives nouvelles, générées en local : niveau dépassé (débit, taille), outil hors profil, AUD absents, intervalle d'accès > 5 s, PQ sans SEI, CLL incohérent, ordre de POC faux, indicateur d'accès aléatoire absent, HEVC entrelacé codé en images, HEVC avec point de reprise. Par options d'encodeur (x264, x265, FFmpeg) et par l'injecteur de défauts existant.
- Valeurs exactes de chaque fait vérifiées contre une référence (FFprobe, `-show_streams` et SEI) sur le corpus.
- **Dolby Vision et HDR10+** : aucun fichier réel disponible (porteur). Détection Dolby Vision et décodage de l'en-tête HDR10+ testés **au niveau unitaire, sur des octets construits** (NAL 62/28, descripteur, `dvcC`/`dvvC`, T.35 ST 2094-40) ; la règle « RPU Dolby Vision ↔ signalisation » est gardée. HDR10 (PQ, mastering display, CLL) et HLG : générés par x265.

### 5.8 Exigences

Nouveau fichier `requirements/m8/conformite-video.yaml`, à faire valider par le porteur avant le plan (comme pour M8a–M8d) : faits et fiche, verdicts, interprétation, SEI, chaque sous-famille de contrôles, reports, réglages, performance (durée de la passe de conformité par rapport au contrôle de syntaxe seul : au plus 1,5 fois sur `mpts_long`, décision du porteur du 2026-12-27).

## 6. Décisions

**Du porteur (2026-12-25)** : public = opérateur technique, expert ou non, qui vérifie la conformité ; conformité **aux normes seulement** (gabarits : M15+) ; approche par **couche de faits** ; M8e = conformité vidéo + interprétation lisible, M8f = timing et buffers ; F15 hors de M8 ; **règles DVB coupées par défaut, activées explicitement** ; **MP4 couvert en entier** (passe de conformité à la demande pour le BMFF) ; pas de fichier Dolby Vision ni HDR10+ réel.

**Du porteur (2026-12-27)** : passe **sur demande** pour les MP4, fMP4, HLS et DASH fMP4 distants, avec la raison et le renvoi au bouton partout (§5.5) ; une taille H.264 hors des tableaux DVB reste une **erreur** (règles DVB coupées par défaut), modifiable plus tard.

**Du concepteur (à relire)** : règles de flux sur tout conteneur, règles TS sur TS seulement ; conformité dans la passe du contrôle de syntaxe, **démarrée d'elle-même après l'indexation** (réglage pour la couper) ; activation par sous-famille ; famille `Video` et ses sous-familles ; Dolby Vision détecté et configuration lue, RPU non décodé ; POC non indexé ; débit jugé sur le déclaré et sur le mesuré ; seuil DVB de 5 s fixé par la norme ; **TS 101 154 dernière édition** ; **`SeqInfo` dérivé des faits** ; **exigences validées avant le plan**, moteur en avance sur les maquettes, interface en dernier.

## 7. Laissé au plan

Découpage en tâches (faits et interprétation d'abord, puis règles, puis fiche et interface) ; forme exacte des types de faits ; liste définitive des contrôles et de leurs clauses ; recettes du corpus ; seuils de performance.
