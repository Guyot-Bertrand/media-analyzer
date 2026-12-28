# M8f — timing et buffers vidéo : conception

> Préparée et **validée par le porteur** le 2026-12-25 (marge sous 40 ms en avertissement). Contour : `2026-12-25-m9-contour.md`. Fonctions F7 (PTS/DTS, partie vidéo) et F8 (buffers) de `docs/01-analyse-fonctionnelle.md`. S'exécute après M8e. Clauses vérifiées dans H.222.0 (08/2023), H.264 (08/2024) et H.265 (07/2024) ; celles marquées « à vérifier » le seront à l'écriture du plan.

## 1. Intention

L'opérateur soupçonne un problème de timing ou de buffer. Il veut voir, **dans cet ordre** (porteur, 2026-12-25) :
1. la **dérive des horodatages** sur tout le fichier ;
2. la **courbe de buffer** ;
3. la **liste des défauts**, expliqués, avec une piste de solution.

Le tout dans un onglet **Timing**, sur un axe de temps commun : on doit voir si une dérive vide le buffer.

## 2. Buts, non-buts, anti-buts

**Buts**
- Trois courbes de dérive : marge avant décodage, écart à la cadence, écart audio/vidéo.
- Occupation des buffers : T-STD (TS), CPB et DPB (HRD H.264 et HEVC), VBV (MPEG-2).
- Contrôles normatifs dans le rapport, liés au graphe et à l'image.
- SEI `buffering_period` et `pic_timing` lisibles en ms.
- Un moteur de timing que M9 réutilise pour l'audio.

**Non-buts**
- Gigue et pertes du réseau (import pcap : jalon ultérieur) ; un TS tiré d'une capture ne garde pas l'heure de réception.
- Buffers audio et analyse fine de la synchronisation A/V (M9) ; P-STD (flux de programme) ; SVC, MVC, HEVC multicouche ; HRD par unité de décodage HEVC (dite « non jugée »).
- Gabarits de livraison (M15 ou après).

**Anti-buts**
- Une estimation prise pour un verdict.
- Une fausse alerte sur un flux sain du corpus, un début de capture ou une coupure.
- Un graphe qui cache un pic en réduisant les points.

## 3. Ce qui est montré selon le contenu

| Contenu | Dérive | Buffer | Défauts de buffer |
|---|---|---|---|
| TS, H.264 ou HEVC | 3 courbes | T-STD (TB, MB, EB), DPB ; CPB en plus si HRD et SEI de timing | erreurs |
| TS, MPEG-2 | 3 courbes | T-STD (TB, MB, EB), VBV | erreurs |
| MP4, fMP4, HLS ou DASH en fMP4, avec HRD et SEI de timing | cadence, A/V | CPB, DPB | erreurs |
| MP4 et fMP4, H.264 ou HEVC, sans l'un des deux | cadence, A/V | CPB **estimé** | aucun ; information seulement |
| ES brut | aucune (pas d'horodatage) | CPB, DPB ou VBV si déclarés, sinon CPB **estimé** à la cadence déclarée | comme ci-dessus |

Une courbe sans objet est nommée avec sa raison ; elle ne disparaît pas en silence.

**Sans HRD déclaré**, H.264 (E.2.2) et H.265 (E.3.3) fixent le débit et la taille par défaut d'après le profil et le niveau, et H.222.0 fixe la taille du T-STD (§2.14.3.1, §2.17.2). Le T-STD d'un TS est donc jugé normalement, même sans HRD. C'est l'**instant de retrait** qui manque hors TS sans SEI de timing, d'où l'estimation.

## 4. Approches considérées

1. **Un onglet « Timing », graphes empilés, axe commun (retenue par le porteur).** Relie la cause à l'effet ; en contrepartie, graphes bas à 1366 × 768, d'où des panneaux repliables et agrandissables.
2. Deux onglets, « PTS/DTS » et « Buffers » : graphes plus grands, lien perdu. Écartée.
3. Courbes ajoutées au graphe de débit de Transport : ne convient ni aux MP4 ni aux ES. Écartée.

## 5. Conception

### 5.1 Base de temps
- **Arrivée (TS)** : instant d'entrée de chaque octet défini par H.222.0 §2.4.2 : interpolation linéaire entre les PCR du programme. C'est la définition normative, pas une approximation. L'horloge d'arrivée de TR 101 290 (`ArrivalClock`) a des plafonds et des reprises propres à ses règles : M8f ne la réutilise que si elle donne la même valeur à l'intérieur d'un intervalle de PCR ; sinon, calcul séparé.
- **DTS, PTS** : valeurs du flux déroulées ; DTS absent = PTS. Horodatage non porté par l'AU : dérivé de la cadence, marqué comme tel, et exclu des règles d'horodatage.
- **Tronçons** : l'axe est découpé aux discontinuités de PCR ou de PTS, pertes de paquets, changements de Period ou d'init. Une courbe s'interrompt à la limite et repart ; aucune règle ne compare deux tronçons.
- Avant le premier PCR et le premier point d'accès : rien n'est jugé.

### 5.2 Dérive
- **Marge avant décodage** (TS) : DTS − arrivée du dernier octet de l'AU. Négative : l'image arrive trop tard.
- **Écart à la cadence** : PTS − PTS attendu, à partir de la première image du tronçon et de la cadence déclarée. `pic_struct` et `repeat_first_field` sont pris en compte. Cadence non déclarée : cadence moyenne du tronçon, rapportée à la cadence normalisée la plus proche (24000/1001, 25, 30000/1001, 50…) si l'écart est d'au plus 200 ppm, et dite « reconnue » ; sinon la moyenne sert de référence, dite « mesurée », et la pente n'est pas affichée (elle serait nulle par construction). Jamais de médiane : les PTS à 90 kHz de 23,976 im/s alternent entre 3 753 et 3 754. Cadence variable déclarée : courbe sans objet.
- **Écart audio/vidéo** : variation, depuis le début du tronçon, de l'écart entre la durée audio portée par les trames et les PTS audio, comparée à la même mesure en vidéo. Une valeur constante est normale ; c'est la pente qui compte. Piste audio au choix, la première du programme par défaut. Calculée depuis les unités audio déjà indexées, sans décodage. Cadence variable ou seulement « mesurée » : courbe sans objet, avec sa raison ; contre sa propre moyenne, l'écart de la vidéo est nul par construction, et la courbe inventerait une dérive ou en cacherait une (relecture de la Tâche 4, 2026-12-27 ; décision du coordinateur, réversible).
- Pour chaque courbe : minimum, maximum, **pente en ms par heure**, plus grande marche. Pas de pente si aucun tronçon ne dure 10 s dans la fenêtre : l'arrondi des horodatages y paraîtrait comme une dérive.

### 5.3 Buffers
- **T-STD** : TB = 512 octets ; Rx, MB, EB et Rbx selon H.222.0 §2.4.2 (MPEG-2), §2.14.3.1 (H.264) et §2.17.2 (HEVC). Pour H.264, les limites sont 1200 × MaxBR et 1200 × MaxCPB **quel que soit le profil**, High compris : plus strictes que l'annexe A. Méthode par fuite par défaut ; méthode HRD si le descripteur de timing a `hrd_management_valid_flag` = 1 ; méthode `vbv_delay` en MPEG-2 si le descripteur STD a `leak_valid` = 0. Retrait au DTS, ou selon le HRD si `low_delay_hrd_flag` = 1.
- **CPB** : annexe C, un test par `SchedSelIdx`, pour NAL et VCL ; l'interface montre un test à la fois, le plus défavorable d'abord.
- **DPB** : occupation en images, sortie selon le HRD, ou au PTS dans un TS (H.222.0 §2.14.3.1 et §2.17.2) ; ailleurs, sans HRD, aucune norme ne donne d'instant au DPB : ordre de sortie seul (H.264 §C.4, H.265 §C.5). Taille d'après `max_dec_frame_buffering` (HEVC : `sps_max_dec_pic_buffering_minus1` + 1) ou le niveau.
- **VBV** : H.262 annexe C ; `vbv_delay` = 0xFFFF : entrée des données selon §C.3.2.
- **CPB estimé** : modèle NAL (tous les octets) ; débit et taille déclarés, sinon ceux du niveau ; arrivée au débit maximal, suspendue quand le buffer est plein (débit variable) ; retrait au DTS ou à la cadence ; délai de départ = remplissage du buffer au débit maximal, borné à 1 s. Ce modèle **ne déborde jamais** : un pic de débit se lit comme un creux, et un buffer vide veut dire que le flux demande plus que le débit supposé. Ces hypothèses sont affichées à côté de la courbe.
- Calcul par événements (entrée de paquet, retrait d'AU), en entiers, sans échantillonnage : un dépassement d'un octet est vu.

### 5.4 Contrôles

Famille `Video`, sous-familles `timing` et `buffer`. Règle de M8e : obligation non tenue = erreur, recommandation = avertissement, fait sans exigence = information. Un message regroupe un épisode (début, fin, pire valeur), pas une image.

| Contrôle | Gravité | Source |
|---|---|---|
| AU arrivée après son DTS (EB vide au décodage), hors `low_delay` | erreur | H.222.0 §2.4.2.7, §2.14.3.1, §2.17.2 |
| TB, MB ou EB déborde | erreur | idem |
| TB jamais vide pendant plus de 1 s (MB aussi, MPEG-2 par fuite) | erreur | idem |
| Délai dans le T-STD > 1 s (MPEG-2) ou > 10 s (H.264, HEVC) ; 60 s pour une image fixe | erreur | idem |
| PTS < DTS ; DTS non croissant ; DTS sans PTS, ou présent alors qu'il égale le PTS ; PTS absent de la première image ou après une discontinuité de décodage | erreur | H.222.0 §2.4.3.7, §2.7.5 |
| DTS et PTS en désaccord avec les instants du HRD | erreur | H.222.0 §2.4.3.7 |
| Marge avant décodage positive mais sous le seuil réglable (40 ms par défaut) | avertissement (exception décidée par le porteur) | sans exigence normative |
| CPB déborde, ou se vide hors `low_delay_hrd_flag` = 1 ; `initial_cpb_removal_delay` incohérent ; DPB déborde | erreur | H.264 §C.3 ; H.265 §C.4 |
| VBV déborde, ou se vide hors `low_delay` = 1 | erreur | H.262 annexe C |
| Instants de sortie du HRD irréguliers alors que la cadence est déclarée fixe (jugé avec les SEI de timing seulement) | erreur | H.264 E.2.1, H.265 E.3.2 |
| Écart à la cadence ou écart A/V dont la valeur absolue, depuis le début du tronçon, dépasse un seuil réglable (40 ms par défaut) ; saut ou irrégularité de PTS. | information | sans exigence normative |
| Buffer estimé vidé | information, « estimation » | — |
| HRD ou SEI de timing absents ; élément non jugé | information | — |

PTS manquant et intervalle de PTS > 700 ms sont déjà dans TR 101 290 (2.5) : pas de second message, un lien.

**Piste de solution** : chaque message de défaut a une seconde clé Fluent, une phrase au conditionnel (« Le délai du multiplexeur est peut-être trop court. »). Elle est dans le détail du message et dans l'export, jamais présentée comme un diagnostic certain.

### 5.5 Calcul et stockage
- **Dérive** : calculée après l'indexation, à partir de l'index et des PCR. Si l'arrivée du dernier octet demande une relecture, le plan choisit entre l'ajouter à l'index et la calculer dans la passe ; l'indexation ne ralentit pas de plus de 2 %.
- **Buffers** : passe de fichier en fond, lancée à la **première ouverture de l'onglet**, ou avec les analyses automatiques si l'opérateur le règle ainsi. Par vidéo, celle qui est choisie d'abord. Annulable en moins de 500 ms, progression visible, courbe affichée au fur et à mesure. Relançable.
- **Stockage** : pour chaque courbe, minimum et maximum par tranche de temps à plusieurs échelles ; le détail d'une fenêtre courte est recalculé à la demande. Un graphe rend toujours min et max, donc aucun pic ne disparaît. Taille bornée, comptée dans l'espace de travail.
- Nouvelle crate pure `ma-buffer` (modèles, sans lecture ni texte) ; timing commun dans une crate `ma-timing`, réutilisée par M9.

### 5.6 API et interface
- API : séries de dérive et de buffer pour une fenêtre et un nombre de points ; chiffres clés ; détail d'une image (arrivée, DTS, PTS, n° de PES, tailles, délais) ; liste des épisodes. Valeurs structurées, sans texte.
- Onglet **Timing**, trois panneaux dans l'ordre Dérive, Buffer, Défauts ; chacun se replie, un seul peut s'agrandir. Zoom, défilement et curseur communs ; le curseur suit l'image courante, un clic va à l'image.
- Dérive : courbes activables, chiffres clés, pente.
- Buffer : modèle au choix, unités en bits ou en pourcentage, ligne de taille maximale, dépassement marqué par la couleur **et** une forme.
- **Estimation** : trait pointillé, bandeau « Estimation : le flux ne déclare pas de HRD » avec les hypothèses, le mot « estimé » dans la légende, les infobulles et l'export. Aucun rouge ni LED d'erreur.
- Détail d'image : panneau Données. LED de l'onglet : erreurs et avertissements de `timing` et `buffer`.
- Export CSV des séries et texte des défauts. Réglages : seuils de dérive, lancement de la passe, sous-familles.

### 5.7 Livraison en deux parties
1. **Dérive** : base de temps, trois courbes, contrôles d'horodatage, onglet.
2. **Buffers** : T-STD, puis CPB, DPB, VBV et estimation.

## 6. Vérification
- Multiplexeur de test qui place chaque paquet à un instant connu : débordement d'un octet, assèchement d'un tick, TB non vidé en 1 s, dérive linéaire exacte.
- Modèles comparés à une simulation naïve octet par octet sur de petits flux ; `vbv_delay` et `initial_cpb_removal_delay` écrits par x264 et x265 comparés au CPB calculé.
- Aucun outil libre de référence identifié pour le T-STD : la simulation naïve et des cas calculés à la main font foi.
- Entrées saines du corpus sans erreur. Si le T-STD signale un flux produit par FFmpeg, chaque cas est analysé : FFmpeg peut réellement produire un TS non conforme.
- Fuzz des modèles ; mesures : durée de la passe, graphe rendu sur un fichier long.

## 7. Décisions

**Du porteur (2026-12-25)** : ordre dérive, buffer, défauts ; présentation 1 ; courbe estimée affichée, clairement marquée ; passe Claude Design à faire.

**Proposées, acceptées sauf avis contraire** : trois courbes de dérive, dont A/V ; passe des buffers à la première ouverture de l'onglet ; écarts de cadence et A/V en information, seuil 40 ms ; deux livraisons.

**Tranchées après relecture (2026-12-25)** : seuil de 40 ms sur la valeur de la marge, pas sur sa variation ; modèle du CPB estimé (NAL, débit variable, jamais de débordement) ; cadence reconnue ou moyenne, jamais médiane ; exceptions `low_delay` ; cadence fixe jugée sur le HRD, pas sur les PTS du conteneur.

**Du porteur, sur maquettes (2026-12-25)** : Q1 = trois bandes TB, MB, EB, bits ou % ne changeant que l'échelle ; Q2 = piste sous le défaut choisi seulement ; Q3 = à 1366 × 768, Dérive et Buffer ouverts, Défauts replié. Infobulles explicatives dans tout l'onglet.

**Laissées au plan** : place de l'arrivée du dernier octet ; échelles stockées ; découpage exact des crates.

## 8. Suite
Validation de cette conception, maquettes (`docs/22-brief-design-m8f.md`), exigences `requirements/m8/timing-buffers.yaml`, plan. Exécution après M8e.
