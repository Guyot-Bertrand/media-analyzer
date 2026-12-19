# Brief de design : Media Analyzer, M8 (HLS, MPEG-DASH, MP4)

> Ce brief est autonome. Il sert à concevoir avec Claude Design les **ajouts et changements d'interface** de l'étape M8 d'une application desktop Linux d'analyse de fichiers vidéo broadcast, **à partir des maquettes existantes du MVP**.
> Sources : `03-brief-design.md` (brief d'origine, toujours valable), `design/HANDOFF.md` (format `.dc.html`, tokens, comportements), `design/maquettes/*.dc.html` (maquettes du MVP), `design/m8/references/*.png` (captures de l'interface réelle). Seules les maquettes utiles à M8 sont fournies : `Main`, `TitleBar`, `Accueil`, `StructureTree`, `Thumbnails`, `DataPanel`, `TransportView`, `Report`, `StatusBar`, `Reglages`, `Etats`, `Systeme`, `Led`, `SyntaxView` (modèle du détail d'une boîte) et `Portable` (modèle de la variante 1366 × 768), et la spec M8 (`superpowers/specs/2026-12-19-m8-ott-mp4-design.md`) pour le détail fonctionnel.

---

## 1. Ce qui change avec M8

L'application analyse aujourd'hui un **fichier** : MPEG-2 TS ou flux élémentaire brut. M8 lui apprend à ouvrir des contenus **OTT** :

- **HLS** (playlists `.m3u8`) et **MPEG-DASH** (manifestes `.mpd`), dont les segments sont en TS ou en MP4 fragmenté (fMP4/CMAF) ;
- des fichiers **MP4/MOV**, et des segments seuls.

**Usage réel** (à garder en tête pour chaque écran) :

- l'utilisateur est un ingénieur qui **débogue** une sortie de **packager**, ou une **capture** ;
- les contenus sont le plus souvent sur un **serveur HTTP du réseau local**, parfois sur un partage monté ou en local ;
- typiquement, il récupère les fichiers produits pendant **quelques minutes**. Le manifeste, lui, ne liste souvent qu'une **fenêtre d'environ une minute** : c'est un direct arrêté. Les segments plus anciens, encore sur le serveur mais plus listés, sont **reconstitués** par l'application, et doivent être **clairement distingués** des segments listés ;
- deux temps de travail :
  1. **contrôler les manifestes** : conformité, cohérence entre variantes, segments injoignables, alignement ;
  2. **analyser une variante** choisie, image par image, avec les vues déjà connues (Vidéo, Syntaxe, Transport, Débits, Données, Rapport), plus la notion de **segment** et les **événements** (SCTE-35, ID3, `EXT-X-DATERANGE`, `emsg`…).

Découpage en sous-étapes (le niveau de détail attendu suit cet ordre) :

| Sous-étape | Contenu | Détail attendu |
|---|---|---|
| **M8a** | Sources réseau, HLS sur TS, reconstitution, onglet Segments, vue Manifeste, réglages réseau et espace de travail | **maquettes complètes** |
| **M8b** | MP4/MOV, fMP4/CMAF, arbre des boîtes, `emsg`, fragment seul et son segment d'initialisation | maquettes des écrans nouveaux, sans toutes les variantes d'état |
| **M8c** | DASH : MPD, périodes, AdaptationSets, Representations, segments calculés par modèle | esquisse de l'arbre et de la vue Manifeste DASH |

---

## 2. Point de départ et règles

### 2.1 Maquettes existantes et interface réelle

- Les maquettes du MVP (`design/maquettes/*.dc.html`, format décrit dans `design/HANDOFF.md` §1) sont la **base à modifier**. Il faut **mettre à jour les fichiers existants**, pas les redessiner.
- L'interface réelle a évolué depuis ces maquettes. Les captures `design/m8/references/ecran-principal-fr-dark.png` et `ecran-principal-fr-light.png` (1920 × 1080) montrent l'**état réel** de l'écran principal à la fin du MVP. **Là où une capture et une maquette diffèrent, la capture fait foi.** Il faut alors aligner la maquette sur la capture **dans les fichiers que M8 touche** (§4), et seulement là.
- Écarts connus entre les maquettes et l'interface réelle, à reprendre dans les maquettes touchées :
  - **barre de menus** : Fichier, Affichage, Analyse, Aide (le menu Outils a disparu) ;
  - **barre d'outils** : Ouvrir…, Récents, Exporter la vue, Aller à l'image…, Erreur préc., Erreur suiv., puis à droite les boutons de panneaux et Réglages ;
  - **titre de fenêtre** : nom du fichier et chemin, à droite ;
  - **onglets** : chacun porte une **LED d'état** (Syntaxe OK, Transport info…) ; le libellé « Flux sélectionné HEVC · 1280 × 720 · 0x0100 » est à droite de la barre d'onglets ;
  - **arbre de structure** : nœud sur deux lignes, nom en gras avec LED, détail en dessous, PID et numéro à droite ; pied de panneau « 1 programme · 5 flux élémentaires · 2 tables » ;
  - **barre d'état** : nom, taille, format « MPEG-2 TS · 188 o · 1 programme », état d'indexation à gauche ; « Décodage : logiciel », Journal (n), FR | EN, « Moteur connecté » à droite ;
  - **règle de focus unique** : un seul élément a l'anneau violet à la fois.
- Il n'existe pas de capture de l'écran d'accueil ni des réglages : pour ceux-là, la maquette reste la référence, avec ces ajouts déjà livrés au MVP :
  - la liste des **fichiers récents** sur l'accueil (bouton « Récents » de la barre d'outils) ;
  - le champ du **dossier de travail** dans les réglages, section Journaux.

### 2.2 Contraintes (reprises de `03-brief-design.md` §2, toujours valables)

- **Tauri** et **React + TypeScript**. Les maquettes doivent être réalisables en HTML/CSS standard.
- **FR et EN** commutables à chaud, avec des libellés anglais environ 30 % plus longs. Les noms des normes (`EXT-X-DATERANGE`, `moof`, `SegmentTemplate`) restent en anglais, en monospace.
- **Code couleur d'état** : vert = OK, orange = avertissement, rouge = erreur, toujours doublé d'une **forme** (LED de `Led.dc.html`).
- **Types d'image** : I/IDR rouge, P vert, B bleu, en badge plein.
- **Densité** : monospace pour les valeurs, chiffres tabulaires, lignes de 21 à 22 px.
- **Tokens** : `design/tokens.css`, aucun hexadécimal en dur. Un nouveau jeton se déclare dans les **deux thèmes**, avec un contraste AA.
- **Listes virtualisées** : une variante a 10 à 2 000 segments en usage courant, et jusqu'à 200 000 au maximum. Un manifeste peut avoir des milliers de lignes.
- **Tâches de fond non bloquantes**, avec progression et annulation : contrôle des manifestes, sondage du serveur, téléchargement des segments.
- **Clavier** et **infobulles** sur chaque élément, avec la référence normative (RFC 8216, ISO/IEC 23009-1, ISO/IEC 14496-12).

### 2.3 Nouvelles règles de M8

- **« Reconstitué » n'est pas un état.** Un segment reconstitué peut être OK, en avertissement ou en erreur. Sa distinction ne doit donc **pas** passer par le vert, l'orange ou le rouge, ni par l'accent violet (réservé à la sélection et au focus). Piste proposée : un style d'**origine** (fond hachuré discret, italique, marqueur « R ») avec un nouveau jeton `--origin-reconstructed`. Claude Design peut proposer mieux, avec deux variantes à comparer.
- **Trois origines** de segment sont à prévoir, même si M8a n'en utilise que deux :
  - **listé** : dans le manifeste ;
  - **reconstitué** : trouvé sur le serveur, hors du manifeste ;
  - **calculé** : DASH, généré par un `SegmentTemplate`, sans liste explicite (M8c).
- Un contenu **chiffré** (AES-128, SAMPLE-AES, CENC, DRM nommé) a un marqueur propre (cadenas) partout où il apparaît. Ce n'est pas un état d'erreur.
- Un manifeste **en direct** (liste non close) a un marqueur propre. C'est un avertissement, il passe donc aussi par le code couleur d'état.
- **Rien ne fige l'interface pendant une requête réseau** : tout état « en attente du serveur » est visible et annulable.

---

## 3. Données d'exemple

Ce jeu de données est à utiliser dans toutes les maquettes de M8, pour qu'elles restent cohérentes entre elles.

**Manifeste maître** `http://packager-lab.local/live/ch1/master.m3u8` :

- en **direct arrêté** : pas d'`EXT-X-ENDLIST` ;
- `EXT-X-INDEPENDENT-SEGMENTS` ;
- 4 variantes vidéo H.264, segments TS de 6 s :

  | Variante | Débit | Codec |
  |---|---|---|
  | 1080p | 6 Mb/s | `avc1.640028` |
  | 720p | 3 Mb/s | `avc1.64001F` |
  | 540p | 1,5 Mb/s | `avc1.4D401F` |
  | 360p | 0,8 Mb/s | `avc1.4D401E` |

- 2 rendus audio AAC séparés (`fra`, `eng`, groupe `aud`) ;
- la variante 360p est **injoignable** (`404` sur sa playlist).

**Variante 1080p** (`1080p/index.m3u8`) :

- **listée** : séquences 412 à 421 (10 segments, 1 min), `seg_0412.ts` … `seg_0421.ts` ;
- **reconstituée** : 367 à 411 avant la fenêtre (45 segments, 4 min 30) et 422 à 424 après (3 segments) ;
- **absent** : le segment 389 (404), reconstitué lui aussi ;
- `EXT-X-DATERANGE` `ID="ad-1"` `SCTE35-OUT` sur le segment 415, `SCTE35-IN` sur le 418 ;
- PID SCTE-35 `0x01F4`, avec des sections dans les segments 415 et 418 ; PID ID3 `0x0102` avec un ID3 par segment ;
- vidéo `0x0100`, audio multiplexé `0x0101`.

**Messages d'exemple** :

| Gravité | Famille | Message |
|---|---|---|
| erreur | HLS | `EXTINF` 6,6 s > `EXT-X-TARGETDURATION` 6 (ligne 37 de la playlist 1080p) |
| erreur | HLS | segment 418 de 720p décalé de 40 ms par rapport à 1080p |
| erreur | HLS | variante 360p injoignable (404) |
| avertissement | HLS | manifeste en direct (pas d'`EXT-X-ENDLIST`) |
| avertissement | TR 101 290 | 1.4 CC à la limite des segments 390/391, **rétrogradé** car il touche un segment reconstitué, avec la mention « discontinuité éventuellement non déclarée » |
| info | HLS | 48 segments reconstitués par listage du dossier |

**Connexion** : HTTPS avec certificat auto-signé, ouverte avec l'option « Ignorer les erreurs de certificat ». La marque correspondante est visible dans la barre d'état.

**Pour M8b** : un `seg_0415.m4s` CMAF avec `styp`, deux `emsg` (`urn:scte:scte35:2013:bin` et `https://aomedia.org/emsg/ID3`), `moof` (`mfhd`, `traf`/`tfhd`/`tfdt`/`trun`), `mdat`. Et un `init.mp4` (`ftyp`, `moov`/`trak`/`stsd`/`avc1`/`avcC`).

**Pour M8c** : un MPD `type="dynamic"` à 2 `Period` ; un AdaptationSet vidéo à 3 Representations, `SegmentTemplate` avec `SegmentTimeline` ; un AdaptationSet audio ; un `EventStream` SCTE-35.

---

## 4. Maquettes existantes à mettre à jour

| Fichier | Mises à jour M8 |
|---|---|
| `TitleBar.dc.html` | Aligner sur la capture (§2.1). Menu Fichier : « Ouvrir une URL… » (Ctrl+U) sous « Ouvrir… ». Récents mêlant fichiers et URL, avec une icône pour distinguer les deux. Titre de fenêtre : URL raccourcie, l'URL entière en infobulle. |
| `Accueil.dc.html` | Bouton « Ouvrir une URL… » à côté de « Ouvrir… ». Liste des récents avec les URL : sans taille ni date de modification, juste l'hôte en second plan. |
| `StructureTree.dc.html` | Aligner sur la capture. Nouveaux nœuds (voir le tableau qui suit). |
| `Main.dc.html` | Aligner sur la capture. Deux nouveaux onglets contextuels : **Segments** et **Manifeste**. Défini aussi l'état « manifeste ouvert, aucune variante analysée » : quel onglet est actif par défaut, ce que montrent les vignettes et le panneau Données (question ouverte Q1, §6). |
| `Thumbnails.dc.html` | Barre de position : limites de segments (traits fins), événements (losanges cliquables, couleur neutre), zone **reconstituée** (style d'origine), segment **absent** (trou visible), sous les repères du rapport existants. Infobulle d'une limite : n°, URI, début. |
| `DataPanel.dc.html` | Groupe **Segment** : n°, séquence, URI copiable, origine, début, durée déclarée ou mesurée « ≈ ». Groupe **Événements actifs** à cette image : type, schéma, id, durée, données en hexadécimal repliables. M8b : dans l'onglet Transport du panneau, pour un MP4, track ID, sample ID, timestamp et position. |
| `TransportView.dc.html` | Pour une variante, un bandeau segment au-dessus des indicateurs : index, 1re image, début, durée, URI. Pour un MP4 (M8b), les indicateurs TR 101 290 n'ont pas de sens : prévoir l'état « sans objet pour ce conteneur », et ce qui s'affiche à la place (résumé des pistes et des fragments). |
| `Report.dc.html` | Familles **HLS**, **DASH**, **MP4** dans le filtre. Colonne position : « seg. 415 + 0x1A2B0 », « ligne 37 », ou un chemin DASH `Period[1]/AdaptationSet[0]/Representation[v720]`. Marqueur « reconstitué » sur les messages concernés. Cliquer sur une position de manifeste mène à la vue Manifeste. |
| `StatusBar.dc.html` | Aligner sur la capture. Source réseau (hôte) à la place de la taille quand elle est inconnue. Progression du **contrôle des manifestes** (comme les autres analyses, annulable). Marque « certificat ignoré » (hôte en infobulle). Marque « direct ». |
| `Reglages.dc.html` | Nouvelles sections : **Réseau** (délais de connexion et de lecture, reprises, fichier de CA ou certificat, « Ignorer les erreurs de certificat » désactivé par défaut avec un avertissement en ligne quand on le coche) ; **Espace de travail** (le dossier, déplacé depuis Journaux, taille maximale, place occupée, « Vider l'espace de travail » grisé quand un contenu est ouvert, avec confirmation) ; **OTT** (« Reconstituer les segments non listés d'un direct », coché par défaut). |
| `Etats.dc.html` | Nouveaux états (voir la liste qui suit). |
| `Systeme.dc.html` | Nouveaux jetons et pictos : origine reconstituée, calculée, cadenas, direct, événement (losange), marque de certificat ignoré, icône d'URL. |

Nouveaux nœuds de `StructureTree.dc.html` :

| Nœud | Contenu |
|---|---|
| Racine **manifeste** | « HLS · master.m3u8 », marqueurs direct et cadenas, LED agrégée |
| **Variantes** | « 1080p · 6 Mb/s · avc1.640028 », LED, compteurs ; « 1 min listée + 4 min 30 reconstituées » en 2e ligne ; erreur d'accès en rouge (360p) |
| **Rendus** audio et sous-titres | « Audio fra · AAC · aud » |
| **Variante analysée** | marquée, dépliée sur son sous-arbre TS habituel (programme, PID) |
| Actions de la variante | « Analyser cette variante », et « Reconstituer les segments non listés » pour une VOD |
| Rendu audio analysé | mention « analyse audio avec M9 » |
| M8b | racine MP4 : `moov` et ses `trak` ; variante fMP4 : son `init.mp4` |
| M8c | MPD → Period → AdaptationSet → Representation |

**Aucun nœud par segment.**

Nouveaux états de `Etats.dc.html` :
- ouverture d'une URL en cours (« lecture des playlists 3/6 », annuler) ;
- sondage du serveur pour la reconstitution (« 45 segments trouvés… ») ;
- certificat refusé, avec un lien vers les réglages Réseau ;
- serveur injoignable ou délai dépassé ;
- variante AES-128 non indexée (explication) ;
- SAMPLE-AES : conteneur lu, image non décodée ;
- rendu audio seul (M9) ;
- espace de travail plein (indexation arrêtée, résultats partiels) ;
- M8b : fragment fMP4 ouvert seul, sans segment d'initialisation.

---

## 5. Écrans nouveaux

### 5.1 Ouvrir une URL (`OpenUrlDialog.dc.html`)

Petite boîte de dialogue, avec :
- un champ URL validé en direct (http/https seulement, raison affichée sous le champ) ;
- une liste des URL récentes sous le champ ;
- les boutons Ouvrir et Annuler ;
- le rappel du raccourci Ctrl+U.

### 5.2 Onglet Segments (`SegmentsView.dc.html`)

- **Tableau virtualisé** de la table des segments de la variante analysée. Colonnes :
  - n° (index) ;
  - séquence ;
  - **origine** (listé, reconstitué, et calculé en M8c) ;
  - URI, abrégée au nom de fichier, entière en infobulle ;
  - début ;
  - durée (déclarée, ou « ≈ » mesurée) ;
  - taille ;
  - LED et compteurs ;
  - événements (nombre et types en pastilles).
- Les lignes **reconstituées** suivent le style d'origine, avec une légende en pied de tableau. Une ligne **absente** a une LED rouge et la mention « absent (404) ».
- Filtres rapides : toutes, en erreur, avec événements, reconstituées.
- **Détail du segment sélectionné**, en volet sous le tableau ou à côté (question ouverte Q2) :
  - **M8a**, segment TS : ses paquets marquants (PAT et PMT en tête, PCR, sections SCTE-35, PES ID3) et ses événements ;
  - **M8b**, segment fMP4 : l'**arbre de ses boîtes** (`styp` › `emsg` › `moof` › `mfhd`, `traf` › `tfhd`, `tfdt`, `trun` › `mdat`), avec offset et taille de chaque boîte. Le détail d'une boîte reprend la présentation de la vue Syntaxe : nom du champ en monospace, valeur, et LED sur un champ fautif (exemple : `tfdt` discontinu par rapport au segment précédent).
- Double-clic ou Entrée : aller à la 1re image du segment.
- Prévoir une variante **portable 1366 × 768** de cet onglet.

### 5.3 Vue Manifeste (`ManifestView.dc.html`)

C'est le cœur de la demande « distinguer clairement les éléments reconstitués dans le manifeste affiché ». **Le porteur n'a pas encore d'idée arrêtée : c'est l'écran où des variantes sont les plus utiles.**

- Le **texte** de la playlist (maître, variante ou rendu choisi dans l'arbre), en monospace, avec les numéros de ligne du fichier en gouttière et la coloration des balises `#EXT-X-…`.
- Les **messages du rapport en marge**, sur leur ligne : LED et compteur. Survol : texte du message. Clic : filtre du rapport sur cette ligne.
- Les **segments reconstitués**, insérés à leur place comme lignes **synthétiques** (`#EXTINF:≈6.000,` puis `seg_0411.ts`) :
  - sans numéro de ligne du fichier ;
  - marqueur « R » et style d'origine ;
  - un bloc replié par plage (« ▸ 45 segments reconstitués, 367 à 411 ») ;
  - une case « Afficher les lignes reconstituées » : décochée, le texte d'origine exact réapparaît.
- **Le texte d'origine n'est jamais modifié** et il n'est pas éditable.
- M8c : la même vue pour un MPD (XML indenté, repliable par élément), avec les segments **calculés** d'un `SegmentTemplate` déroulables sous l'élément.
- Variantes à explorer : (a) onglet de la zone centrale ; (b) panneau partagé avec l'onglet Segments, le manifeste à gauche et les segments à droite, synchronisés par sélection ; (c) une autre forme que Claude Design jugerait meilleure.

### 5.4 M8b, fragment seul (`FragmentInit.dc.html` ou état de `Main`)

Un `.m4s` ouvert seul montre ses boîtes et ses événements, mais pas d'image. Il faut concevoir :
- l'**explication**, dans la vue Vidéo et dans les vignettes ;
- l'action **« Désigner le segment d'initialisation… »**, qui propose un fichier ou une URL, préremplie avec `init.mp4` du même dossier s'il existe.

### 5.5 Événements

Les événements apparaissent dans plusieurs vues : la colonne et le détail de l'onglet Segments, les losanges de la barre de position, le panneau Données. Il manque une **liste complète des événements** de la variante : type, origine (manifeste ou segment), instant, segment, image, schéma, id, durée, données. Où la placer ? C'est la question ouverte Q3. Claude Design peut proposer, par exemple, un sous-onglet de Segments ou un filtre de la vue Segments.

---

## 6. Questions ouvertes (à traiter en variantes, deux au plus chacune)

- **Q1** : manifeste ouvert, aucune variante analysée. Que montre l'écran principal ? Pistes : vue Manifeste active par défaut, ou bien un tableau de synthèse des variantes (débit, résolution, codecs, segments, durée listée et reconstituée, LED) avec « Analyser » sur chaque ligne.
- **Q2** : détail d'un segment, en volet sous le tableau ou à côté ? À regarder aussi sur portable.
- **Q3** : où vit la liste complète des événements ?
- **Q4** : style d'origine « reconstitué ». Comparer deux propositions, en vérifiant la lisibilité avec les LED d'état et les types d'image dans les deux thèmes.
- **Q5** : comment montrer l'**alignement entre variantes**, un contrôle clé du débogage de packager ? Par exemple, une frise par variante avec les limites de segments alignées et les décalages en rouge, dans l'onglet Segments ou en synthèse (Q1).

---

## 7. Livrables attendus

1. Les fichiers `.dc.html` existants **mis à jour** (§4), au même format, avec les libellés FR et EN (`L.fr`, `L.en`) et les tokens.
2. Les fichiers `.dc.html` **nouveaux** (§5) : `OpenUrlDialog`, `SegmentsView`, `ManifestView`, et pour M8b `BoxTree` (ou intégré à `SegmentsView`) et `FragmentInit`.
3. Les **variantes** des questions Q1 à Q5, côte à côte.
4. `tokens.css` complété des nouveaux jetons, dans les deux thèmes.
5. Une section **« M8 »** ajoutée à `HANDOFF.md`, sur le modèle des sections existantes : inventaire des fichiers nouveaux et modifiés, cible React, comportements.
6. Des captures de contrôle :
   - l'écran principal avec la variante 1080p analysée et l'onglet Segments, en FR sombre, FR clair et EN sombre ;
   - la vue Manifeste avec les lignes reconstituées, en FR sombre ;
   - l'onglet Segments en portable 1366 × 768.
