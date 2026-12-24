# M8 — OTT (HLS, MPEG-DASH) et MP4 (fMP4, MP4/MOV)

> Document de conception issu de l'échange avec le porteur du projet du 2026-12-19 (décisions 1 à 5), complété après la relecture du même jour (décisions 6 à 12). Il détaille la ligne M8 de `05-feuille-de-route-mvp.md` (« Après le MVP »).
> Entrées : `01-analyse-fonctionnelle.md` (F14, tableaux des conteneurs, vue Transport, famille HLS du rapport), `02-stack-technique.md`, `05-feuille-de-route-mvp.md` (sections « Reports de M2b vers M8 » et toutes les lignes « M8 »), `08-mesures-m2b.md` §7, spec M2b §3.3 (registre de formats), spec M5 (moteur, API), code de `main` au tag v0.7.0 (`ma-io`, `ma-open`, `ma-ts`, `ma-engine`, `ma-store`, `app/`).
> Préparé pendant M7 : rien de M8 ne démarre avant la fin de M7 (publication du MVP). Ce document ne suppose rien de M7 au-delà de `main` ; le planificateur reprend l'état de `main` après M7.
> Mis à jour le 2026-12-21 après M8-0 (audit du plan M8a) : discontinuité déclarée ⇒ nouvelle époque à l'offset déclaré (§3.2) ; changement de PID ou de PMT à une discontinuité réglé selon la position (§3.2, décision du porteur du 2026-12-21) ; place occupée comptant le WAL (§3.2) ; événements en TS placés par l'alignement de M8-0 (§3.4) ; alignement entre variantes distingué de l'écart de multiplexage, « variante de base » (§3.3, §3.5).
> Mis à jour le 2026-12-21 (découpage) : M8b = MP4/MOV/fMP4 lecture et conformité, M8c = contrôles MP4 déclaré contre mesuré, M8d = DASH (ex-M8c ; le brief de design `docs/16-brief-design-m8.md` garde l'ancienne numérotation, son « M8c » est M8d).
> Mis à jour le 2026-12-21 après le pré-vol du plan M8a : ressource sans `Range` gardée en mémoire jusqu'à 64 Mio, puis erreur typée (§3.1) ; segment perdu à la lecture traité comme un segment absent (§3.2) ; changement de variante sans relecture du manifeste ni arrêt du contrôle, état du manifeste partagé entre les sessions (§3.3, §11) ; reconstitution faite en première phase du contrôle de fond, jamais à l'ouverture (§3.3 bis).

## 1. Intention

L'outil n'ouvre aujourd'hui qu'un fichier local : TS ou flux élémentaire brut. Le porteur analyse aussi des contenus OTT (HLS, MPEG-DASH). Ces contenus sont **le plus souvent sur un serveur HTTP du réseau local**, parfois sur un partage monté (NFS, SMB) ou rapatriés en local.

Le cas d'usage tient en deux temps :

1. **Contrôle des manifestes** : ouvrir une playlist maître HLS ou un MPD DASH et vérifier le manifeste et chacune de ses variantes (débits, résolutions, codecs, langues). Le contrôle porte sur leur conformité et leur cohérence (durées, découpage, alignement des segments entre variantes, segments déclarés absents ou injoignables). Les messages vont au rapport.
2. **Analyse d'une variante choisie** avec les vues déjà connues d'un TS : image par image, syntaxe, TR 101 290 pour un HLS sur TS, rapport, alignement des pistes. On garde en plus la **notion de segment** : chaque image dit à quel segment elle appartient, et les **boîtes et événements portés par les segments** (`emsg`, `emib`/`emeb`, ID3, SCTE-35…) sont relevés et consultables.

M8 ouvre aussi les **fichiers MP4/MOV et fMP4 seuls**, en local. Ce sont les mêmes lecteurs que ceux des segments fMP4/CMAF.

## 2. Décisions du porteur (2026-12-19)

1. **Sources** : HTTP est le cas principal, le partage monté et le fichier local viennent ensuite. Le client HTTP fait partie du cœur de M8.
2. **Usage** : contrôle des manifestes **puis** analyse d'une variante, les deux.
3. **Manifestes figés seulement** : on suppose le flux arrêté et sa playlist plus mise à jour. Le direct relève de **M14**. M8 **détecte** un manifeste en direct quand c'est possible (HLS sans `#EXT-X-ENDLIST` ou avec `#EXT-X-PLAYLIST-TYPE:EVENT` ; DASH `type="dynamic"`) et lève un **avertissement**. L'analyse porte alors sur ce qui est listé au moment de la lecture, plus les segments reconstitués (décision 12), sans relecture du manifeste.
4. **Approche A enrichie** (§5) : une variante est lue comme **une seule ressource virtuelle**, faite de ses segments mis bout à bout. La **table des segments** et les **événements** sont des objets du moteur, exposés par l'API.
5. **Onglet Segments** dans l'interface (§3.5).
6. **Rendus audio séparés** (rendu `EXT-X-MEDIA` audio, `AdaptationSet` audio DASH) : en M8, ils ont le contrôle du manifeste, la table des segments et les événements, mais **pas l'analyse de leurs trames**. Celle-ci arrive en **M9** avec les fichiers sans vidéo (radio). L'audio multiplexé avec la vidéo (HLS sur TS, MP4 classique) reste analysé comme aujourd'hui.
7. **Événements déclarés dans le manifeste** inclus : `EXT-X-DATERANGE` (dont `SCTE35-OUT`/`SCTE35-IN`/`SCTE35-CMD`), `EXT-X-CUE-OUT`/`EXT-X-CUE-IN` et `EXT-X-CUE-OUT-CONT` en HLS ; `EventStream` en DASH, ainsi que la déclaration `InbandEventStream`. Ce sont des événements dont la source est une ligne du manifeste. Ils partagent la liste, l'onglet Segments et les marques de la barre de position avec les événements portés par les segments, et un contrôle vérifie la cohérence entre les deux.
8. **Continuité chaînée entre segments** : sans `EXT-X-DISCONTINUITY` (ni changement de période ou de segment d'initialisation), les contrôles passent d'un segment au suivant comme dans un fichier continu. Un saut de CC, de PCR ou de PTS entre les segments k et k+1 est un vrai défaut, et le message cite le segment.
9. **HTTPS pris en charge**, avec un certificat ou une autorité (CA) configurable, et une **option pour ignorer les erreurs de certificat**. Le cas attendu est un serveur en HTTP simple, mais ce n'est pas certain.
10. **Chiffrement** : aucun déchiffrement en M8. Les contenus chiffrés ou protégés sont **signalés**. La conception reste ouverte à l'ajout futur d'une **clé fournie** (AES-128 et SAMPLE-AES, voire CENC à clé connue). Les **DRM** (Widevine, PlayReady, FairPlay : licences, CDM) ne seront jamais gérés : trop de complexité.
11. **Espace de travail et cache configurables** : l'emplacement (réglage déjà présent, `work_dir`) et une **taille maximale**, avec une commande **« Vider l'espace de travail »** disponible quand aucun contenu n'est ouvert. Il n'y a pas d'étape dédiée à ce type de réglages : il entre dans M8a, où le cache apparaît.
12. **Segments non listés reconstitués** : un manifeste en direct ne liste souvent qu'une fenêtre (environ une minute), alors que le serveur garde des segments plus anciens, et parfois plus récents. M8 reconstitue la variante à partir des segments présents à côté du manifeste. Les éléments reconstitués sont **clairement distingués** partout où le manifeste et ses segments sont affichés (§3.3 bis).

## 3. Objectifs

### 3.1 Sources et emplacements

- `ma_open::Location` reçoit une variante **URL** (`http`, `https`). `ma_io::Source` reçoit une variante **HTTP** (lectures positionnelles par requêtes `Range`) et une variante **segmentée** (§3.2). Les deux types sont déjà `#[non_exhaustive]` (report M2b).
- Un **résolveur** ouvre une `Location` fichier ou URL. Les URI relatives d'un manifeste sont résolues par rapport à l'emplacement du manifeste, qu'il soit fichier ou URL (RFC 3986). Un manifeste local qui désigne des segments HTTP, ou l'inverse, est accepté.
- **Client HTTP** synchrone, cohérent avec le moteur qui fonctionne par fils sans async. Il reprend proprement après une coupure, applique un **délai d'attente borné** à chaque requête, et ses reprises sont annulables en moins de 500 ms, comme toute tâche (PERF.JOB.01). Il suit les redirections et accepte HTTPS (décision 9) : certificats du système, plus un **réglage** qui ajoute un fichier d'autorité (CA, PEM) ou un certificat de serveur à accepter. Les certificats auto-signés et les autorités internes du réseau local sont ainsi utilisables sans désactiver la vérification. Une option **« Ignorer les erreurs de certificat »** (décision 9), désactivée par défaut, permet malgré tout d'ouvrir un serveur dont le certificat ne passe pas. Quand elle a servi à une ouverture, un message d'avertissement du rapport le signale (hôte, erreur ignorée), ainsi qu'une marque dans la barre d'état. Une réponse sans `Accept-Ranges` est lue d'un bloc et mise en cache : sur disque pour un segment de variante, en mémoire pour une ressource ouverte seule par URL, jusqu'à 64 Mio ; au-delà, une erreur typée explique que le serveur ne permet pas la lecture partielle.
- **Erreurs typées et traduisibles** : hôte injoignable, délai dépassé, statut HTTP (404, 403, 5xx…), certificat refusé, réponse tronquée. Elles passent par la même chaîne de messages que les erreurs d'ouverture (clés Fluent, STRUCT.OPEN.04).
- **Partage monté** : la localité `Remote` existe déjà (`ma_io::locality`). Un manifeste sur un partage lit ses segments comme des fichiers, avec la configuration de cache distante.
- **Regroupement de ce que `TsFile` et `EsFile` font en double** (report M2b, revue finale) : boucles d'attente, `revalidate` et `gate`, traduction de `Cancelled`, `wait_first_frame`, `AuInfo` et `EsAuInfo`, santé partagée entre les sources d'un même fichier (`EsFile::source()`). C'est un préalable : les lecteurs doivent lire toute `Source`, pas seulement `FileSource`.

### 3.2 Variante lue comme une ressource virtuelle (approche A enrichie)

- Une `Source` segmentée présente une variante comme une suite d'octets : le segment d'initialisation (fMP4 : `EXT-X-MAP`, `Initialization` DASH), puis chaque segment média, ou chaque plage `EXT-X-BYTERANGE` ou `SegmentBase`/`sidx`. Les lecteurs existants la lisent comme un fichier : un TS mis bout à bout reste un TS, et un segment d'initialisation suivi des fragments reste un MP4 fragmenté valide.
- **Table des segments** (objet du moteur) : pour chaque segment, son numéro (média séquence HLS ou numéro DASH), son URI, sa plage d'octets dans la ressource virtuelle et dans sa ressource d'origine, son début et sa durée déclarés, son segment d'initialisation, ses marques (`EXT-X-DISCONTINUITY`, changement de période ou de segment d'initialisation, clé de chiffrement) et son état : non lu, en cache, absent (avec l'erreur), lu.
- **Continuité chaînée** (décision 8) : la ressource virtuelle n'introduit aucune discontinuité aux limites de segment. Seules les marques de la table (`EXT-X-DISCONTINUITY`, période, segment d'initialisation, segment absent) en introduisent. Un défaut à une limite de segment est rapporté avec le numéro du segment qui commence.
- Une **image se rattache à son segment** par l'octet où elle commence, en cherchant dans la table.
- **Segment absent ou injoignable** : il garde sa ligne dans la table, avec l'état « absent » et un message d'erreur. Il n'occupe aucun octet dans la ressource virtuelle, et la suite est marquée discontinue pour que les lecteurs ne lèvent pas de faux défauts de continuité. Un segment qui échoue **pendant la lecture** (dimensionné, puis injoignable) devient absent de la même façon : ses octets virtuels restent réservés, l'indexation reprend au segment suivant avec une discontinuité déclarée, et un message cite le segment. Une `EXT-X-DISCONTINUITY` ou un changement de segment d'initialisation passent par le même mécanisme (les segments de PTS de l'index, `ma_ts::index::Segment`, existent déjà côté TS).
- **Discontinuité déclarée et modèle de M8-0** : à l'octet où commence un segment marqué, **chaque programme ouvre une nouvelle époque PCR à cet offset** (pas au PCR suivant : l'audio et les sections multiplexés en tête de segment, avant le 1er PCR, appartiennent déjà à la nouvelle époque, même quand la nouvelle base de PTS saute en avant). Chaque vidéo ouvre un nouveau segment de PTS à son point d'accès suivant, et chaque autre piste un nouveau segment à sa 1re unité de l'époque ; aucune unité n'est rendue pour une image de l'autre côté (DATA.ALIGN.01). Une rupture donne une seule époque, même si le PCR suivant porte aussi `discontinuity_indicator`. Au-delà de 4 096 discontinuités déclarées dans un programme (plafond des époques), la dernière époque s'étend, sans jamais rendre une image complète avec des unités mêlées.
- **Changement de PID ou de PMT à une discontinuité** (publicité insérée avec d'autres identifiants, cas cité par RFC 8216 ; décision du porteur du 2026-12-21, « selon sa position ») : chaque vidéo est alignée d'après le programme qui la déclarait **à sa position** dans la ressource (historique des PMT par offset). Les images d'avant la jonction gardent leur alignement et les pistes de l'ancien programme, même quand la nouvelle PMT ne déclare plus leur vidéo ; celles d'après suivent le nouveau programme.
- **Cache des segments** : sur disque, dans le dossier de l'espace de travail, supprimé avec la base (mêmes règles que la base : fermeture, démarrage suivant, changement de fichier). Les segments sont lus à la demande (indexation, navigation) et anticipés pendant l'indexation séquentielle. Il libère les segments les moins récemment utilisés : un segment retiré est relu sur le réseau si on y revient.
- **Taille maximale de l'espace de travail** (décision 11) : un réglage borne l'ensemble base + cache. La taille d'une base compte son journal (`-wal`, `-shm`), qui peut dépasser le contenu de plusieurs mégaoctets pendant l'indexation ; il est tronqué à la fin de l'indexation. Le cache cède la place en premier. Si la base seule atteint la borne, l'indexation s'arrête comme une indexation annulée (résultats partiels gardés) avec un message qui nomme le réglage. Une ouverture qui trouve moins de place libre sur le disque que la borne le signale sans échouer.
- **« Vider l'espace de travail »** (décision 11) : supprime tout ce que l'instance a laissé dans le dossier de travail (bases, cache, restes d'autres instances arrêtées, selon les règles de SET.WORK.01) quand aucun contenu n'est ouvert ; grisé sinon. Le réglage affiche la place occupée.
- **Ouvert à une clé future** (décision 10) : la `Source` segmentée lit chaque segment à travers une **étape de transformation par segment**, l'identité en M8. Un déchiffrement par clé s'y branchera plus tard sans toucher aux lecteurs. La table des segments garde pour chaque segment sa méthode et l'URI de sa clé, son IV ou sa séquence, et son `KEYFORMAT`.
- **Fichier qui grossit** (report M2b, D5) : hors M8, il va en M14 avec le direct.

### 3.3 Manifestes : lecture et contrôle

- **HLS** (RFC 8216, et ses révisions quand elles sont utiles) : playlist maître (`EXT-X-STREAM-INF`, `EXT-X-MEDIA`, `EXT-X-I-FRAME-STREAM-INF`, `EXT-X-SESSION-*`, `EXT-X-INDEPENDENT-SEGMENTS`) et playlists média (`EXT-X-TARGETDURATION`, `EXTINF`, `EXT-X-MEDIA-SEQUENCE`, `EXT-X-DISCONTINUITY-SEQUENCE`, `EXT-X-BYTERANGE`, `EXT-X-MAP`, `EXT-X-KEY`, `EXT-X-PROGRAM-DATE-TIME`, `EXT-X-ENDLIST`, `EXT-X-PLAYLIST-TYPE`, `EXT-X-VERSION`), et les balises d'événements de la décision 7 (`EXT-X-DATERANGE`, `EXT-X-CUE-OUT`, `EXT-X-CUE-OUT-CONT`, `EXT-X-CUE-IN`). Une playlist média ouverte directement (sans maître) est acceptée.
- **DASH** (ISO/IEC 23009-1) : MPD, `Period`, `AdaptationSet`, `Representation`, `SegmentTemplate` (`$Number$`, `$Time$`, `SegmentTimeline`), `SegmentList`, `SegmentBase` (avec `sidx` par `indexRange`), `BaseURL`, profils, `EventStream` et `InbandEventStream`. Plusieurs `Period` sont mises bout à bout avec une discontinuité entre elles.
- **Données affichées** (01 F14) : maître (version, nombre de variantes et de médias), variante (URI, BANDWIDTH, AVERAGE-BANDWIDTH, CODECS, RESOLUTION, FRAME-RATE, GROUP-ID, NAME, LANGUAGE, DEFAULT, AUTOSELECT, nombre de segments, durée totale, durées min et max, chiffrement), segment (numéro, début, durée, URI, plage d'octets). Pour DASH : profil, `static`/`dynamic`, adaptation sets, durée, codecs, fréquence d'images, balayage, PAR/SAR.
- **Contrôles** (famille de rapport `HLS` ou `DASH`, sous-famille à préciser au plan). Au minimum :
  - syntaxe du manifeste : balises inconnues ou mal formées, attributs obligatoires absents, `EXT-X-VERSION` incompatible avec les balises utilisées ;
  - durées : `EXTINF` supérieure à `EXT-X-TARGETDURATION` (arrondie), somme des durées incohérente entre variantes ;
  - **direct détecté** (décision 3) : avertissement ;
  - **segments injoignables** : chaque segment déclaré est sondé (requête `HEAD`, ou `GET` de la plage du début si `HEAD` est refusé). Un statut en erreur produit un message qui cite le segment ;
  - **alignement entre variantes** : lecture légère de la tête de chaque segment (premier PTS d'un TS, `tfdt` d'un fMP4) pour vérifier que le segment k commence au même instant dans chaque variante vidéo. Les écarts sont donnés par rapport à une **variante de base** (la 1re variante vidéo analysable), avec une tolérance réglable. Ce contrôle et sa tolérance n'ont rien à voir avec l'alignement des pistes d'un programme sur une image (DATA.ALIGN.01) ni avec son écart de multiplexage (2 s, M8-0) ; les libellés parlent d'« alignement des segments ». Le point d'accès aléatoire en tête de segment est vérifié quand `EXT-X-INDEPENDENT-SEGMENTS` ou `@segmentAlignment`/`@startWithSAP` l'annoncent ;
  - cohérence déclarée ou mesurée : CODECS et RESOLUTION déclarés comparés à ce que la tête du premier segment révèle ; BANDWIDTH comparé au débit crête mesuré sur les segments sondés (plage de tolérance à fixer au plan) ;
  - événements : `EXT-X-DATERANGE` mal formés (attributs obligatoires, `END-DATE` avant `START-DATE`, `SCTE35-OUT` sans `SCTE35-IN` correspondant), `CUE-OUT` sans `CUE-IN` ; **cohérence entre événements déclarés et événements des segments** (un `InbandEventStream` déclaré sans aucun `emsg` de ce schéma, un `emsg` d'un schéma non déclaré, une coupure du manifeste sans signal dans les segments quand la variante en porte). Ce contrôle a besoin de l'indexation de la variante : il n'est fait que pour la variante analysée ;
  - **chiffrement et protection** (décision 10), signalés en avertissement : `EXT-X-KEY`/`EXT-X-SESSION-KEY` (méthode, URI de clé, `KEYFORMAT` ; `KEYFORMAT` d'un DRM nommé quand il est reconnu), `ContentProtection` DASH (schéma, `default_KID`), et en MP4 `encv`/`enca`, `sinf`/`schm`/`tenc`, `pssh` (système DRM reconnu par son identifiant). Jamais déchiffré. Une variante en AES-128 (segments entiers chiffrés) a sa table des segments et son contrôle de manifeste, mais pas d'indexation : un message explique pourquoi. En SAMPLE-AES ou CENC, le conteneur reste lisible (structure, segments, boîtes, événements), mais pas le décodage ni la syntaxe vidéo.
- Le contrôle des manifestes est une **analyse** au sens de M5 : une tâche de fond annulable, des résultats partiels consultables, relancée à la demande, avec une progression. Il est rattaché au **manifeste ouvert**, pas à une variante : analyser une variante (ou en changer) ne le relance pas, ne l'arrête pas, et ne relit pas les playlists ; ses messages, sa table d'alignement et les segments reconstitués sont partagés par les sessions successives du même manifeste. Il s'arrête à l'ouverture d'un autre contenu ou à la fermeture.

### 3.3 bis Reconstitution des segments non listés (décision 12)

- **Quand** : automatiquement pour une playlist média en direct (§2, décision 3), sauf si le réglage `ott.reconstruct` est désactivé. Elle se fait aussi à la demande sur une variante VOD, depuis son nœud. C'est la **première phase du contrôle de fond** (§3.3) : l'ouverture du manifeste ne sonde rien (arbre en moins de 2 s, §10), et l'analyse d'une variante reprend les segments déjà reconstitués (ou attend la fin de cette phase pour elle). Avant l'indexation, un segment reconstitué n'a pas de durée : l'arbre en donne le nombre, puis la durée mesurée. Elle est impossible pour une variante en `EXT-X-BYTERANGE` (un seul fichier), ce qu'un message d'information signale.
- **Motif de nommage** : on déduit des URI listées un motif `préfixe + numéro (largeur, zéros) + suffixe`, avec `numéro = séquence + décalage constant` vérifié sur **tous** les segments listés. Sans motif cohérent (noms horodatés, empreintes…), pas de reconstitution, et un message d'information le dit.
- **Découverte** :
  - par **listage** quand c'est possible : dossier local ou partage, ou page d'index HTML d'un serveur HTTP (liens qui suivent le motif) ;
  - sinon par **sondage** : `HEAD` des numéros précédents puis suivants, arrêt après 3 absences de suite, au plus 10 000 par sens.

  On remonte et on descend tant que les numéros se suivent. Un trou de 1 ou 2 numéros dans la plage donne des lignes « absent », elles aussi reconstituées.
- **Ce qu'on ne sait pas d'un segment reconstitué** : sa durée déclarée (on prend la durée mesurée après indexation), ses discontinuités (`EXT-X-DISCONTINUITY` disparues avec la fenêtre), ses balises d'événements et sa clé (on reprend celle du premier segment listé si elle est la même tout le long, sinon on signale l'inconnue). Conséquence : un défaut de continuité (CC, PCR, PTS) à une limite qui touche un segment reconstitué est **rétrogradé en avertissement**, avec la mention « discontinuité éventuellement non déclarée : segment reconstitué ».
- **Affichage, distinction claire** :
  - nœud de variante : « 1 min listée + 4 min 30 reconstituées » ;
  - onglet Segments : colonne « origine » (manifeste ou reconstitué), lignes reconstituées en style distinct, légende ;
  - barre de position : zone reconstituée teintée ;
  - **vue Manifeste** : le texte de la playlist, lignes numérotées, messages du rapport en marge. Les segments reconstitués y sont insérés à leur place comme des lignes **synthétiques**, d'un autre style, non numérotées comme le fichier et préfixées d'un marqueur « reconstitué ». Le texte d'origine n'est jamais modifié, et la vue permet de masquer les lignes reconstituées ;
  - messages du rapport issus d'un segment reconstitué : marqueur « reconstitué ».
- Le contrôle des manifestes (§3.3) inclut les segments reconstitués (joignabilité, alignement entre variantes, débit), avec le même marqueur.

### 3.4 MP4 / MOV / fMP4 et événements

- **Analyseur ISO BMFF propre** (nouvelle crate, sans `unsafe`, comme `ma-ts`). Il lit l'arbre de boîtes et ses positions, `moov`/`trak`/`stbl` (tables d'échantillons, `edts`/`elst`), `moof`/`traf`/`trun`/`tfdt`, `sidx`, `styp`, `emsg` (v0 et v1), les jeux de paramètres (`avcC`, `hvcC`, `esds`, `dac3`/`dec3`), et les atomes QuickTime nécessaires aux MOV courants.
- **Démultiplexage** : les échantillons deviennent des unités d'accès pour le décodage (`ma-decode`) et l'index, et les pistes audio sont découpées en trames comme en TS. Codecs : ceux du MVP (H.264, HEVC, MPEG-2 vidéo ; audio comme en TS).
- **`Alignment` élargi** (report M2b) : `ma_core::Alignment::video_pid` (`u16`) ne peut pas désigner un `track_ID` MP4 (32 bits). On l'élargit, ou on donne au registre un `Alignment` propre.
- **Fragment fMP4 seul** (`.m4s`, sans playlist ni segment d'initialisation ; demande du porteur du 2026-12-19) : il s'ouvre en local, sur un partage ou par URL. On voit ses boîtes (`styp`, `sidx`, `moof`, `mdat`, `emsg`…) et ses événements ; sans les jeux de paramètres, pas d'image, et un message explique pourquoi. L'utilisateur peut **désigner le segment d'initialisation** (fichier ou URL) du fragment ouvert : l'image et la syntaxe reviennent alors, comme pour une variante d'un seul segment. Un segment TS seul s'ouvre déjà comme un TS, et par URL dès M8a.
- **Arbre de structure** : un MP4 a pour racine le fichier, puis `moov` et ses pistes. Une variante fMP4 a pour racine son segment d'initialisation et ses pistes. Un nœud de piste reprend l'état agrégé et les compteurs des nœuds existants (STRUCT.TREE.07).
- **Événements** (objet du moteur, stockés dans l'espace de travail, relevés pendant l'indexation comme les greffons) :
  - `emsg` d'un segment ou d'un fichier fMP4 : `scheme_id_uri`, `value`, `timescale`, instant de présentation, durée, `id`, données en hexadécimal ;
  - `emib`/`emeb` lus comme échantillons d'une piste d'événements (ISO/IEC 23001-18) ;
  - **déclarés dans le manifeste** (décision 7) : `EXT-X-DATERANGE`, `EXT-X-CUE-OUT`/`CUE-IN`, `EventStream` DASH. Leur source est une ligne du manifeste (HLS) ou le chemin d'un élément (DASH), pas une position d'octet. Leur instant vient de `START-DATE` rapporté à `EXT-X-PROGRAM-DATE-TIME`, de la position dans la playlist, ou de `presentationTime`/`timescale` ; un événement dont l'instant ne peut pas être placé sur la variante est gardé dans la liste et marqué « non placé » ;
  - en TS : PES ID3 (métadonnées temporisées HLS) et sections SCTE-35, **repérés** (PID, PTS, taille, segment) sans décodage de leur contenu ; le décodage SCTE-35, y compris dans un `emsg` de schéma SCTE-35, reste en **M10**. Ce sont déjà des pistes de M8-0 (données à PES horodatés, sections SCTE-35), avec leurs segments : l'événement reprend l'unité de piste (octet, piste, segment de piste), et les événements d'une image se trouvent par l'alignement de M8-0, jamais en comparant des PTS bruts, faux de part et d'autre d'une discontinuité.

  Chaque événement a une **source** (segment et octet, ou ligne ou élément du manifeste), un schéma ou un type, et un instant de présentation rattaché à l'image correspondante quand il est placé.

### 3.5 Interface

> **Maquettes validées le 2026-12-19** : `docs/design/maquettes/` (section « M8 » de `docs/design/HANDOFF.md`, exports dans `docs/design/m8/export/`). Elles font foi pour la mise en page. Ajouts par rapport au croquis ci-dessous : un onglet **Variantes** (synthèse, ouvert par défaut quand aucune variante n'est analysée, avec une mini-frise d'alignement), des **sous-onglets Segments, Événements, Alignement** dans l'onglet Segments, la vue Manifeste en onglet (pas d'écran partagé), un réglage de **tolérance d'alignement des segments entre variantes** (section OTT), distinct de l'alignement des pistes d'une image.

```
Structure                     │ Onglets : Vidéo | Transport | Syntaxe | Segments | Rapport
▾ master.m3u8      ⚠          │ ┌ Segments (variante 1080p) ───────────────────────────────┐
  ▸ 1080p  6 Mb/s  ●          │ │ n°  │ URI          │ début   │ durée │ taille │ événements│
  ▸  720p  3 Mb/s  ●          │ │ 41  │ seg_041.m4s  │ 4:06.0  │ 6.0 s │ 4,4 Mo │           │
  ▸ audio fr       ●          │ │ 42 ⚠│ seg_042.m4s  │ 4:12.0  │ 6.0 s │ 4,5 Mo │ emsg ×2   │
▾ 1080p (analysée)            │ └──────────────────────────────────────────────────────────┘
  ▸ init.mp4 (moov, trak…)    │ ▾ seg_042.m4s : styp · emsg (scte35) · emsg (id3) · moof · mdat
  ▸ piste vidéo 1             │   └ détail d'une boîte : champs, comme la vue Syntaxe
Barre de position : ─┬────┬────◆─┬────┬──  (┬ limites de segment, ◆ événement)
```

- **Vue Manifeste** (onglet, disponible dès qu'un manifeste est ouvert) : texte de la playlist maître ou de la playlist média choisie dans l'arbre, avec numéros de ligne et messages en marge ; cliquer sur un message du rapport qui porte une ligne y mène. Les lignes reconstituées suivent le §3.3 bis.
- **Ouvrir une URL** : entrée du menu Fichier, avec raccourci, dans une boîte de saisie qui valide la forme de l'URL. Les URL entrent dans les fichiers récents. Le glisser-déposer d'une URL est un plus, pas une exigence.
- **Identifiants d'URL** (décision du porteur du 2026-12-22, M8b Tâche 0b ; remplace la règle de M8a « aucun `user:pass@` affiché, copié, journalisé ni conservé ») : l'outil sert au diagnostic, on montre ce qui a été saisi, même un secret. Les identifiants (`user:pass@`) et les jetons de la chaîne de requête (URL signées) sont montrés tels quels partout : texte des playlists, paramètres des messages, événements, échecs réseau, arbre, onglets, infobulles, copie, exports texte et CSV, base. Les **récents** gardent l'URL entière et la rouvrent sans ressaisie ; le réglage « Ne pas mémoriser les identifiants dans les récents » (section Réseau, décoché par défaut ; préférence de l'interface, hors du contrat du moteur) retire `user:pass@` des récents avant leur écriture, chaîne de requête gardée ; l'init mémorisé par dossier (M8b, Tâche 20) suit le même réglage. Seuls les **journaux techniques** (formes `Debug` et `Display` des erreurs et des sources réseau) restent masqués (`ma_core::mask_userinfo`).
- **Réglages** :
  - section Réseau : délais d'attente, fichier de CA ou de certificat, « Ignorer les erreurs de certificat » (décision 9), « Ne pas mémoriser les identifiants dans les récents » (identifiants d'URL ci-dessus) ;
  - section de l'espace de travail : emplacement (déjà là), taille maximale, place occupée, « Vider l'espace de travail » (décision 11).
- Un contenu chiffré ou protégé est marqué dans l'arbre de structure (nœud de la variante) et dans l'en-tête.
- **Arbre de structure** : le manifeste, ses variantes et ses médias (LED et compteurs par nœud), puis la variante analysée (segment d'initialisation, pistes). **Les segments n'y figurent pas.** « Analyser cette variante » se lance depuis le nœud d'une variante ; la variante analysée est marquée. Pour un rendu audio séparé (décision 6), cela ouvre sa table des segments et ses événements, sans vue image ni trames ; l'interface indique que l'analyse audio arrive avec M9.
- **Onglet Segments** : tableau paginé de la table des segments (n°, URI, début, durée, taille, état et LED, événements). Sélectionner un segment montre **l'arbre de ses boîtes**, lu à la demande, puis le détail d'une boîte (champs) sur le modèle de la vue Syntaxe. Un TS n'a pas de boîtes : son détail montre ses paquets marquants (PAT/PMT en tête, événements). Les événements déclarés dans le manifeste apparaissent sur la ligne du segment où ils tombent, avec un marqueur de source « manifeste ». Double-clic sur un segment : aller à sa première image.
- **Barre de position** : marques de limites de segment et d'événements, cliquables (aller à l'image).
- **Panneau Données d'une image** : son segment (n°, URI) et les événements actifs pour elle, trouvés par l'alignement (§3.4) (fil rouge « une image et tout ce qui l'accompagne »).
- **Vue Transport** : pour une variante, les champs « segment » de 01 (index, 1re image, début, durée, URI). Pour un MP4 : track ID, timestamp, position, sample ID. Les vues TR 101 290 et débits restent celles du TS quand la variante est un TS.
- **Rapport** : familles `HLS`, `DASH`, `MP4`. La position d'un message dans une variante est « segment n° + octet » ; pour un message de manifeste, c'est la ligne du manifeste (HLS) ou le chemin de l'élément (DASH).
- Un fichier MP4/MOV seul s'ouvre comme un TS aujourd'hui : pas d'onglet Segments s'il n'est pas fragmenté. S'il est fragmenté, chaque `moof`+`mdat` est un segment de la table.

### 3.6 Reports rattachés à M8

- `report.mute_after` appliqué tout de suite, sans attendre l'ouverture suivante (05, D15).
- **Arrivée extrapolée sur un TS à débit variable** (05, revue de la Tâche 12 de M7) : 1.3, 1.5 et 2.5 levés à tort quand une image I dépasse l'hypothèse d'`ArrivalClock` (`crates/ma-ts/src/clock.rs`). Les HLS sur TS ont souvent un débit variable : on corrige en M8a, avec un cas de corpus sans `-muxrate`.

## 4. Découpage en sous-plans

Chaque sous-plan a son propre plan, écrit au moment de le lancer, comme pour M2a/M2b et M6a/M6b. Chacun se termine par un résultat utilisable.

- **Étape préparatoire (M8-0)** (décision du porteur, 2026-12-20) : alignement propre de chaque vidéo d'un programme (remplace le compromis de M7, corrige la réserve de la Tâche 9b de M7) et points de reprise H.264 sur images P (report de M7, NAV.MODE.01). Spec et plan propres ; fusionnée avant M8a. M8b en dépend : les pistes d'un MP4 ont chacune leur repère de temps.
- **M8a — Sources et HLS sur TS** : regroupement de `TsFile` et `EsFile`, `Source` HTTP et `Source` segmentée, cache des segments, résolveur. Lecture et contrôle des playlists HLS (§3.3), dont l'avertissement de direct et l'alignement entre variantes sur TS. Variante TS analysée de bout en bout, événements ID3 et SCTE-35 repérés, table des segments, onglet Segments (sans arbre de boîtes), « Ouvrir une URL », reports du §3.6.
- **M8b — MP4/MOV/fMP4, lecture et conformité** : analyseur ISO BMFF, démultiplexage, `Alignment` élargi, MP4/MOV/fMP4 seuls, puis variantes HLS en fMP4/CMAF (`EXT-X-MAP`). Événements `emsg`, `emib`/`emeb`, et arbre des boîtes dans l'onglet Segments. Fragment fMP4 seul, avec désignation de son segment d'initialisation (§3.4). Contrôles de la famille `MP4` : lisibilité et conformité ISO BMFF et CMAF (niveau 2, décision du porteur du 2026-12-21).
- **M8c — MP4, déclaré contre mesuré** (décision du porteur du 2026-12-21) : contrôles qui comparent ce que le fichier déclare à ce qu'il contient (images-clés `stss`/`trun` contre vrais points d'accès, `avcC`/`hvcC` contre SPS/PPS du flux, `tkhd`/`pasp`/`colr` contre SPS et VUI, durées `mvhd`/`mdhd`/`tkhd` et `elst` contre les échantillons, débit `btrt`/`esds` et fréquence d'images contre les mesures), avec un injecteur de défauts MP4 dans `xtask`.
- **M8d — DASH** : MPD et modèles de segments, contrôles DASH, variantes TS ou fMP4 réutilisant M8a et M8b, périodes multiples.

## 5. Approches considérées

- **A. Variante lue comme une seule ressource virtuelle (retenue, enrichie).** Les segments sont mis bout à bout derrière une `Source`, et les lecteurs existants servent presque tels quels. Elle est enrichie de la table des segments et des événements, exposés par l'API, ce qui suffit à l'onglet Segments, aux marques de la barre et au rattachement image → segment. Limite assumée : les discontinuités (HLS, période, segment d'initialisation, segment absent) passent par la gestion des discontinuités existante, qu'il faut étendre.
- **B. Segments indexés séparément, index agrégés.** Plus fidèle au découpage, mais l'index, l'alignement et le stockage seraient à reprendre. Écartée : elle n'apporte rien à l'affichage voulu. Le seul besoin de traiter les segments indépendamment est l'alignement entre variantes, qu'une lecture légère de la tête de chaque segment couvre, quelle que soit l'approche.
- **C. Démultiplexage HLS/DASH confié à FFmpeg (libavformat).** Écartée : on y perdrait les positions d'octets, l'analyse paquet par paquet et la conformité, qui sont la raison d'être de l'outil (02).

## 6. Non-objectifs

- Le direct : relecture du manifeste, fenêtre glissante, fichier qui grossit (M14).
- Résolution de `xlink` DASH (M14, décision du porteur du 2026-12-23) : un élément à `xlink:href` est signalé, non résolu (`DASH.CHECK.11`).
- Déchiffrement (AES-128, SAMPLE-AES, CENC/CBCS) : signalé, pas déchiffré, mais l'ajout futur d'une clé est prévu (§3.2). DRM : jamais.
- Analyse **simultanée** de plusieurs variantes, ou d'une variante vidéo alignée avec un rendu audio ou sous-titres d'un autre groupe (`EXT-X-MEDIA`, AdaptationSet séparé). On analyse un média à la fois.
- Analyse des trames d'un rendu audio séparé (décision 6, M9).
- WebVTT, IMSC/SMPTE-TT, sous-titres en général (M10, M12) ; décodage SCTE-35 (M10).
- MKV/WebM, codecs AV1/VP9/VVC (M12).
- Authentification HTTP, cookies, jetons signés dans l'URL au-delà de ce qu'une URL porte telle quelle ; proxy autre que celui du système.
- Ouvrir un dossier ou une sélection de segments comme une pseudo-variante (sans manifeste). Décidé par le porteur le 2026-12-19 : l'absence de manifeste est rare, et le mode dégradé suffit, c'est-à-dire ouvrir les segments un par un (segment TS seul dès M8a, fragment fMP4 seul avec son segment d'initialisation en M8b).
- Persistance entre sessions (décision M2b) : rouvrir une URL la relit sur le réseau.

## 7. Anti-objectifs (échec même si « ça marche »)

- Une interface qui gèle pendant une requête réseau, ou une annulation qui attend la fin d'un téléchargement.
- Une fausse alarme TR 101 290 ou de continuité à chaque limite de segment d'un HLS conforme.
- Retélécharger un segment à chaque pas d'image.
- Remplir le disque : le cache des segments dépasse sa borne, ou n'est pas supprimé.
- Un segment absent qui fait échouer l'ouverture de toute la variante.
- Un arbre de structure à des milliers de lignes, une par segment.

## 8. Contraintes

- Rust, sans `unsafe` hors de `ma-ffmpeg` ; GPL-3.0-or-later. Toute nouvelle dépendance (client HTTP, analyseur XML) doit avoir une licence compatible (`cargo deny`) et ne pas tirer d'exécution async dans le moteur.
- **Tests et mesures en local** (GitHub Actions ne sert qu'aux paquets). Les tests HTTP passent par un **serveur de test local** dans le banc, qui sait injecter des pannes (404, lenteur, coupure en cours de réponse, `Range` refusé). Aucun test ne dépend d'Internet.
- **Corpus** : HLS sur TS, HLS fMP4, DASH (`SegmentTemplate` et `SegmentBase`), MP4 et MOV, générés par `cargo xtask corpus` avec FFmpeg (muxers `hls`, `dash`, `mp4`, `mov`), plus des cas fautifs construits (segment absent, `EXTINF` trop long, variantes désalignées, manifeste en direct, `emsg` injectés).
- **Toutes les opérations ont un délai borné** : réseau, tests, bancs.
- Contrat de l'API (M5) : il ne fait que grandir. Les nouvelles requêtes (segments, boîtes d'un segment, événements, manifeste) suivent les règles de durée bornée ou de tâche annulable.
- Interface : FR et EN (clés Fluent), thèmes sombre et clair, règle de focus unique de M7.
- Paquets : les quatre cibles de v0.7.0 restent construites (le client HTTP et ses certificats compris, y compris le paquet 22.04 et son FFmpeg statique).

## 9. Exigences

- Nouveau lot d'exigences `M8` (fichiers `requirements/m8/*.yaml`, même forme que `requirements/mvp/`), écrit au début du plan de M8a pour les trois sous-plans, et validé par le porteur comme celui du MVP à la fin de M0. `current_lot` passe à `M8` à ce moment, pas avant la fin de M7.
- Ajout à faire dans `05-feuille-de-route-mvp.md` au début de M8 (pas pendant M7, qui modifie ce fichier) : M9 reçoit l'analyse des trames des rendus audio séparés HLS et DASH (décision 6).
- Le réglage de taille maximale et « Vider l'espace de travail » complètent SET.WORK.01 par une exigence nouvelle du lot M8, sans réécrire celle du MVP.
- Domaines attendus : sources réseau (dont HTTPS, CA configurable et option d'ignorer les erreurs de certificat), chiffrement signalé, espace de travail, manifestes HLS et DASH, segments et événements, MP4/MOV, interface (onglet Segments, Ouvrir une URL), performances (§10).

## 10. Performances (à confirmer par mesures, cibles de départ)

- Dans une variante dont le segment courant est en cache, les seuils de navigation du MVP (PERF.STEP, PERF.SEEK) s'appliquent tels quels.
- Saut vers un segment pas encore en cache, sur réseau local gigabit : moins de 1 s au p95 pour des segments de 6 s à 6 Mb/s.
- Ouverture d'un manifeste HLS ou DASH : arbre des variantes affiché en moins de 2 s sur réseau local. Le contrôle complet (sondage de tous les segments) se poursuit en tâche de fond.
- Mémoire : la table des segments et les événements vont en base, pas en mémoire, au-delà d'une borne fixée au plan.

## 11. Laissé au concepteur du plan

- Choix des crates (client HTTP synchrone, analyseur XML en lecture), sous les contraintes du §8.
- Place des nouveaux types : crate d'OTT (manifestes) et crate ISO BMFF, ou modules de `ma-open`.
- Modèle de session pour « changer de variante » : nouvelle ouverture qui garde les résultats du contrôle des manifestes, ou sous-média de la session. Contrainte : changer de variante ne relance pas le contrôle des manifestes et ne fige pas l'interface. *Retenu par le plan M8a (pré-vol du 2026-12-21)* : nouvelle session par variante, sur un état de manifeste partagé (§3.3).
- Taille par défaut du cache et forme du réglage ; politique d'anticipation pendant l'indexation et pendant la navigation.
- Liste exacte des contrôles HLS et DASH et leurs sous-familles, à partir des minimums du §3.3.
- Ordre interne des tâches de chaque sous-plan.

## 12. Choix du rédacteur (à vérifier par le porteur)

- MP4/MOV seuls dans M8 (feuille de route), avec les mêmes lecteurs que les segments fMP4.
- Un seul média analysé à la fois.
- Aucune variante analysée d'office : l'ouverture d'un manifeste lance seulement son contrôle, et le porteur choisit la variante. Exception : une playlist média ouverte directement, ou un MPD à une seule `Representation` vidéo, est analysée d'office.
- SCTE-35 et ID3 en TS repérés mais pas décodés (décodage SCTE-35 en M10).
- Taille maximale : une seule borne pour base + cache, le cache cède en premier ; si la base seule l'atteint, l'indexation s'arrête avec résultats partiels.
- Option d'ignorer les erreurs de certificat : globale (pas par hôte), désactivée par défaut, son usage laisse une trace dans le rapport et dans la barre d'état.
- Variante AES-128 : pas d'indexation ; SAMPLE-AES/CENC : conteneur lisible, pas de décodage.
- Segment absent : ligne gardée dans la table, aucun octet dans la ressource virtuelle, discontinuité forcée.
- Contrôle de cohérence entre événements déclarés et événements des segments fait seulement pour la variante analysée (il faut l'avoir indexée).
- Événement de manifeste qu'on ne peut pas placer dans le temps : gardé, marqué « non placé ».
- Reconstitution : automatique pour une playlist en direct (réglage pour la couper), à la demande pour une VOD ; arrêt du sondage après 3 absences de suite, au plus 10 000 segments par sens ; défauts de continuité aux limites touchant un segment reconstitué rétrogradés en avertissement.
- La vue Manifeste (texte de la playlist) est mon interprétation de « dans le manifeste affiché » ; elle sert aussi aux messages qui portent une ligne de manifeste.
