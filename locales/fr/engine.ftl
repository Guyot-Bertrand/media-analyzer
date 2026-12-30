# Messages du moteur (identifiants Fluent) — catalogue fr.
# Aucune clé tant qu'aucune crate ne déclare de messages ; chaque crate ajoute ses clés avec
# les mêmes variables dans fr et en (vérifié par check_catalog de ma-testkit).

# Couche paquets TS (ma-ts)
ts-resync = Synchronisation TS perdue : { $skipped } octets ignorés avant de retrouver les paquets.
ts-truncated-packet = Dernier paquet TS incomplet : { $bytes } octets présents.
ts-adaptation-length = Champ d'adaptation invalide (longueur { $length }) : paquet ignoré.

# Sections PSI/SI (ma-ts)
ts-psi-incomplete = Section PSI/SI abandonnée avant sa fin ({ $bytes } octets reçus).
ts-psi-crc = Section PSI/SI ignorée : CRC-32 faux (table_id { $table_id }).
ts-pmt-changed = PMT du programme { $program } modifiée (version { $version }).
ts-psi-too-long = Section PSI/SI abandonnée : section_length { $length } trop grande.
ts-psi-invalid = Section PSI/SI invalide ignorée (table_id { $table_id }).
ts-psi-pointer = Section PSI/SI ignorée : pointer_field { $pointer } au-delà de la charge utile du paquet ({ $available } octets après lui).
ts-psi-section-missing = Table incomplète (table_id { $table_id }) : section { $section } non reçue (sections 0 à { $last }).

# Continuité et PES (ma-ts)
ts-cc-gap = Rupture du compteur de continuité sur le PID { $pid } : attendu { $expected }, reçu { $got }.
ts-scrambled = Le PID { $pid } est brouillé : sa charge utile est ignorée.
ts-pes-invalid = En-tête PES invalide ou incomplet sur le PID { $pid } : PES ignoré.

# Index vidéo (ma-ts)
ts-au-no-pts = Image sans PTS sur le PID { $pid } : PTS estimé.
ts-au-too-large = Image ignorée sur le PID { $pid } : { $size } octets, plus que la taille maximale d'une image.
ts-au-unresolved = Image ignorée sur le PID { $pid } : position ou PES introuvable dans le flux.
ts-capture-starts-mid-picture = La vidéo du PID { $pid } commence au milieu d'une image : { $why ->
        [before_pmt] le début de cette image est avant la table (PMT) qui déclare la vidéo
        [pes_start] des paquets perdus ou illisibles la précèdent, et le début de cette image a pu en faire partie
       *[capture_start] le début de cette image est avant le début du fichier
    }. Il en reste { $bytes ->
        [one] { $bytes } octet
       *[other] { $bytes } octets
    } dans { $packets ->
        [one] { $packets } paquet
       *[other] { $packets } paquets
    }.
ts-pictures-before-pmt = { $pictures ->
        [one] { $pictures } début de PES reçu
       *[other] { $pictures } débuts de PES reçus
    } sur le PID { $pid } ({ $packets ->
        [one] { $packets } paquet
       *[other] { $packets } paquets
    }) avant la table (PMT) qui déclare la vidéo. L'index commence après cette table.
ts-picture-missing = Paquets perdus sur le PID { $pid } : { $count ->
        [one] { $count } image manque, placée d'après les images voisines
       *[other] { $count } images manquent, placées d'après les images voisines
    }.
ts-picture-missing-about = Longue perte sur le PID { $pid } : { $count ->
        [one] environ { $count } image manque, montrée
       *[other] environ { $count } images manquent, montrées
    } par une seule case. Les numéros des images suivantes sont approximatifs.
ts-picture-missing-unknown = { $why ->
        [clock_break] Rupture sur le PID { $pid } : le compteur et l'horloge changent ici (perte, ou fichiers mis bout à bout), nombre d'images manquantes inconnu
        [variable_rate] Perte sur le PID { $pid }, nombre d'images manquantes inconnu : la cadence des images voisines n'est pas régulière, ou pas établie
        [unequal_durations] Perte sur le PID { $pid }, nombre d'images manquantes inconnu : les images n'ont pas toutes la même durée, plusieurs nombres sont possibles
       *[several_losses] Perte sur le PID { $pid }, nombre d'images manquantes inconnu : plusieurs pertes se suivent entre deux images horodatées
    }. Les numéros des images suivantes sont approximatifs.
ts-picture-start-lost = Début d'image perdu sur le PID { $pid } : { $bytes ->
        [0] aucun octet reçu
        [one] { $bytes } octet reçu
       *[other] { $bytes } octets reçus
    }, { $packets ->
        [0] nombre de paquets perdus inconnu
        [one] au moins { $packets } paquet perdu
       *[other] au moins { $packets } paquets perdus
    }.
ts-pts-discontinuity = Discontinuité de PTS sur le PID { $pid } : nouveau segment de présentation.
ts-index-forced-publish = Trop d'images en attente sur le PID { $pid } : { $count } images publiées sans attendre de point d'accès.
syn-events-lost = Rapport de syntaxe incomplet : { $count } événements (fautes ou jeux de paramètres) perdus, file du découpeur pleine.

# Pistes autres que la vidéo (ma-ts)
ts-audio-resync = Piste audio du PID { $pid } : { $skipped } octets hors trame ignorés (resynchronisation).
ts-events-capped = Plus de { $max } événements (ID3, SCTE-35) dans le fichier : les suivants ne sont pas relevés.

# Espace de travail (ma-store)
store-workdir-remote = Le dossier de travail { $dir } est sur un système de fichiers réseau : repli sur { $fallback }.
store-workdir-unsafe = Dossier de travail refusé : { $dir } n'est pas sûr (motif : { $reason }).
store-workdir-fallback-remote = Le dossier de travail est sur un système de fichiers réseau, et le dossier de repli { $dir } aussi : aucun dossier local où créer la base de travail.
store-workspace-full = L'espace de travail a atteint sa taille maximale ({ $max } Mio, réglage « Taille maximale de l'espace de travail ») : l'indexation s'arrête, les résultats partiels sont gardés.
store-cache-full = L'espace de travail a atteint sa taille maximale ({ $max } Mio, réglage « Taille maximale de l'espace de travail ») : un segment est lu sans être gardé en cache, l'indexation continue.
store-workspace-low-disk = Le disque du dossier de travail { $dir } n'a que { $free } Mio de libre, moins que la taille maximale de l'espace de travail ({ $max } Mio).
store-workspace-busy = L'espace de travail ne peut pas être vidé tant qu'un contenu est ouvert.

# Ouverture d'un fichier (ma-open)
open-empty = Le fichier est vide : aucun contenu à analyser.
open-access-denied = Accès refusé : le fichier ne peut pas être lu (droits insuffisants).
open-not-found = Fichier introuvable : il a peut-être été déplacé ou supprimé.
open-not-copied = Absent de la copie locale : cette variante, ce rendu ou cette Representation n’a aucun fichier dans la copie (non choisi, impossible à copier, échec de sa copie, ou fichiers retirés depuis). Pour l’analyser, ouvrir le manifeste d’origine ou refaire la copie.
open-copy-table = Copie locale refusée : sa table « correspondance.txt » { $fault ->
    [version] vient d'une autre version de media-analyzer
    [too_large] dépasse la taille admise
    [name] contient, ligne { $line }, un nom de fichier que l'application n'a pas pu écrire
    [duplicate] cite deux fois le même fichier, ligne { $line }
    [fingerprint] ne correspond pas aux manifestes d'origine ; l'un d'eux manque ou a été modifié
    [link] est un lien symbolique, ou mène à un lien
    [denied] ne peut pas être lue : accès refusé
    [disk] ne peut pas être lue : erreur du disque
   *[line] est illisible, ligne { $line }
}. Aucun fichier de la copie n'est lu. Refaites la copie.
open-unrecognized = Format non reconnu ou non pris en charge.
open-no-video = Aucun flux vidéo dans ce fichier.
open-io = Le fichier n'a pas pu être lu (erreur de lecture, fichier tronqué ou modifié pendant la lecture).
open-workspace = La base de travail n'a pas pu être créée dans le dossier de travail.
open-abandoned = Ouverture abandonnée : le fichier a été fermé.
open-analysis-settings = Réglages d'analyse refusés : une durée est nulle ou la fenêtre du débit moyen dépasse 10 minutes.

# Index d'un flux élémentaire brut (ma-open)
es-recovery-unresolved = Point de reprise sans image de reprise trouvée : intervalle de reprise borné à { $frames } images.
ott-too-many-segments = La playlist ou la Representation compte { $count } segments, au-delà de la limite de { $max } segments.
ott-plan-overflow = Le manifeste décrit des plages d'octets hors limites : la variante ou la Representation n'est pas ouverte.
ott-segment-lost = Segment { $number } absent : { $error ->
        [status] le serveur a répondu par le statut HTTP { $status }
        [timeout] délai dépassé
        [certificate] certificat refusé
        [protocol] réponse invalide ou incomplète
        [too-large] segment trop grand
        [cancelled] lecture annulée
        [refused] adresse refusée (un manifeste distant ne désigne pas de fichier local)
        [not-copied] pas dans la copie locale (rien n'est demandé au serveur)
        [not-copied-pending] pas encore reçu : la copie locale a été interrompue
        [not-copied-not-media] pas dans la copie locale : le serveur a donné un manifeste à la place d'un média
        [not-copied-unreadable] pas dans la copie locale : la playlist reçue est illisible
        [not-copied-place] pas dans la copie locale : son fichier n'a pas pu être écrit
        [not-copied-uncopiable] pas dans la copie locale : sa Representation ne peut pas être copiée
        [copy-altered] le fichier de la copie locale manque, est illisible ou a changé
       *[unreachable] serveur injoignable
    }. L'indexation reprend au segment suivant, marqué discontinu.
ott-encrypted-not-indexed = Variante chiffrée ({ $method }) : la table des segments est lue, mais le contenu n'est pas indexé (aucun octet n'est déchiffré).
ott-encrypted-no-decode = Variante chiffrée ({ $method }) : le flux de transport est indexé, mais les images ne sont ni décodées ni contrôlées (leurs données sont chiffrées).
ott-audio-rendition-m9 = Rendu audio séparé « { $name } » : seuls la table des segments et les événements sont lus ; l'analyse audio viendra dans une version ultérieure.
ott-manifest-budget = Manifeste trop volumineux : { $skipped } playlists médias ne sont pas lues (au plus { $max } playlists, 64 Mio de texte et 1 000 000 de segments par manifeste).
ott-local-copy = Copie locale de « { $url } ».
ott-local-copy-live = Copie locale d'un contenu en direct (« { $url } ») : instantané des segments listés au moment du téléchargement ; la suite du direct n'est pas copiée.
ott-local-copy-partial = Copie locale interrompue avant la fin : ce qui n'a pas été reçu n'est ni analysé, ni contrôlé. Relancez la même copie pour la compléter.
hls-reconstructed = Segments non listés reconstitués : { $before } avant la fenêtre de la playlist et { $after } après, trouvés { $mode ->
        [listing] par listage du dossier
       *[probe] par sondage du serveur
    }.
hls-reconstruct-no-pattern = Aucun motif de nommage commun aux segments listés (noms horodatés ou à empreinte, numéros qui ne suivent pas la séquence) : les segments non listés ne sont pas reconstitués.
hls-reconstruct-byterange = Variante en EXT-X-BYTERANGE (un seul fichier) : les segments non listés ne peuvent pas être reconstitués.
hls-reconstruct-key-unknown = Les segments listés n'ont pas tous la même clé : la clé des segments reconstitués est inconnue.
hls-duration-mismatch = Durée totale de { $duration } s, différente de celle de la variante de base { $base } ({ $base_duration } s) de plus d'une durée cible ({ $target } s).
hls-segment-count-mismatch = { $count } segments, contre { $base_count } pour la variante de base { $base }, pour une même durée totale.
hls-playlist-unreachable = Playlist média injoignable : { $error ->
        [status] le serveur a répondu par le statut HTTP { $status }
        [timeout] délai dépassé
        [certificate] certificat refusé
        [protocol] réponse invalide, ou qui n'est pas une playlist média HLS
        [too-large] playlist trop grande
        [cancelled] lecture annulée
        [refused] adresse refusée (un manifeste distant ne désigne pas de fichier local)
        [not-copied] pas dans la copie locale (rien n'est demandé au serveur)
        [not-copied-pending] pas encore reçu : la copie locale a été interrompue
        [not-copied-not-media] pas dans la copie locale : le serveur a donné un manifeste à la place d'un média
        [not-copied-unreadable] pas dans la copie locale : la playlist reçue est illisible
        [not-copied-place] pas dans la copie locale : son fichier n'a pas pu être écrit
        [not-copied-uncopiable] pas dans la copie locale : sa Representation ne peut pas être copiée
        [copy-altered] le fichier de la copie locale manque, est illisible ou a changé
       *[unreachable] serveur injoignable
    }.
hls-playlist-not-copied = Non copié : cette playlist média n'est pas dans la copie locale{ $reason ->
        [not-copied-not-media] {""}, le serveur ayant donné autre chose
        [not-copied-unreadable] {""}, car celle qui a été reçue est illisible
        [not-copied-place] {""}, car son fichier n'a pas pu être écrit
        [not-copied-pending] {""}, interrompue avant de la recevoir
       *[not-copied] {""}
    }. Elle n'est ni lue sur le serveur, ni contrôlée.
hls-segment-unreachable = Segment { $number } injoignable : { $error ->
        [status] le serveur a répondu par le statut HTTP { $status }
        [timeout] délai dépassé
        [certificate] certificat refusé
        [protocol] réponse invalide ou incomplète
        [too-large] segment trop grand
        [cancelled] sondage annulé
        [refused] adresse refusée (un manifeste distant ne désigne pas de fichier local)
        [not-copied] pas dans la copie locale (rien n'est demandé au serveur)
        [not-copied-pending] pas encore reçu : la copie locale a été interrompue
        [not-copied-not-media] pas dans la copie locale : le serveur a donné un manifeste à la place d'un média
        [not-copied-unreadable] pas dans la copie locale : la playlist reçue est illisible
        [not-copied-place] pas dans la copie locale : son fichier n'a pas pu être écrit
        [not-copied-uncopiable] pas dans la copie locale : sa Representation ne peut pas être copiée
        [copy-altered] le fichier de la copie locale manque, est illisible ou a changé
       *[unreachable] serveur injoignable
    }.
hls-init-unreachable = Section d'initialisation (EXT-X-MAP) injoignable : { $error ->
        [status] le serveur a répondu par le statut HTTP { $status }
        [timeout] délai dépassé
        [certificate] certificat refusé
        [protocol] réponse invalide ou incomplète
        [too-large] ressource trop grande
        [cancelled] sondage annulé
        [refused] adresse refusée (un manifeste distant ne désigne pas de fichier local)
        [not-copied] pas dans la copie locale (rien n'est demandé au serveur)
        [not-copied-pending] pas encore reçu : la copie locale a été interrompue
        [not-copied-not-media] pas dans la copie locale : le serveur a donné un manifeste à la place d'un média
        [not-copied-unreadable] pas dans la copie locale : la playlist reçue est illisible
        [not-copied-place] pas dans la copie locale : son fichier n'a pas pu être écrit
        [not-copied-uncopiable] pas dans la copie locale : sa Representation ne peut pas être copiée
        [copy-altered] le fichier de la copie locale manque, est illisible ou a changé
       *[unreachable] serveur injoignable
    }.
hls-init-unreadable = Section d'initialisation (EXT-X-MAP) illisible : le serveur répond, mais ces octets ne sont pas l'en-tête d'un MP4 (boîte moov absente ou abîmée).
hls-segment-empty = Segment { $number } vide : le serveur répond, mais sans aucun octet.
hls-media-sequence-shifted = Numéros de séquence décalés de { $shift } par rapport à la variante de base { $base }, pour un même contenu : la RFC 8216 le permet (§6.2.4, §6.3.2), les segments sont comparés avec ce décalage.
hls-segment-misaligned = Défaut d'alignement des segments : le segment { $number } commence à { $offset_ms } ms de celui de la variante de base { $base } (tolérance : { $tolerance_ms } ms).
hls-segment-not-rap = Le segment { $number } ne commence pas par un point d'accès aléatoire, alors que EXT-X-INDEPENDENT-SEGMENTS l'annonce.
hls-codecs-mismatch = CODECS déclaré « { $declared } », mais la tête du 1er segment montre { $codec }{ $profile ->
    [0] {""}
   *[other] {" "}(profil { $profile }, niveau { $level })
}.
hls-resolution-mismatch = RESOLUTION déclarée { $declared }, mais la tête du 1er segment montre { $measured }.
hls-bandwidth-exceeded = Débit crête mesuré de { $measured } b/s (groupe de segments à partir du segment { $number }), au-delà de BANDWIDTH ({ $declared } b/s) de plus de 10 %.
hls-average-bandwidth-off = Débit moyen mesuré de { $measured } b/s, à plus de 10 % de AVERAGE-BANDWIDTH ({ $declared } b/s).
hls-average-bandwidth-unchecked = Débit du rendu audio { $rendition } inconnu : AVERAGE-BANDWIDTH, qui couvre vidéo et audio, non contrôlé.
hls-average-bandwidth-partial = AVERAGE-BANDWIDTH non contrôlé : { $count ->
        [one] un segment manque
       *[other] { $count } segments manquent
    } dans la copie locale, et le débit moyen les compte tous.
hls-events-capped = Plus de { $max } balises d'événements dans la playlist de la variante : les suivantes ne sont pas relevées.
hls-cue-without-scte35 = Coupure déclarée sur le segment { $number } sans section SCTE-35 dans ce segment ni le précédent, alors que la variante porte un PID SCTE-35.
hls-scte35-not-declared = Section SCTE-35 dans le segment { $number } sans balise d'événement du manifeste dans ce segment ni le précédent.

# Contrôles TR 101 290 (ma-tr101290)
tr-sync-loss = Perte de synchronisation (1.1) : trois octets de synchronisation faux consécutifs, ou reprise hors de la grille des paquets.
tr-sync-byte = Octet de synchronisation faux (1.2) : { $value } au lieu de 71 (valeurs décimales ; 71 = 0x47).
tr-sync-offgrid = Octet de synchronisation faux (1.2) : { $skipped } octets parasites à la place du paquet attendu.
tr-sync-regained = Synchronisation retrouvée : cinq octets de synchronisation corrects consécutifs.
tr-cc-error = Erreur de continuité (1.4) : compteur attendu { $expected }, reçu { $got }.
tr-cc-duplicate = Erreur de continuité (1.4) : compteur { $cc } répété plus d'une fois.
tr-transport-error = Erreur de transport (2.1) : indicateur d'erreur de transport à 1.
tr-format-unsupported = Paquets de { $format } octets (horodatés) : hors du périmètre de la TR 101 290, indicateurs non évaluables.
tr-pmt-budget = PMT du programme { $program } ignorée : limite de l'analyse atteinte (trop de flux déclarés par les PMT, ou plus de 32 programmes qui déclarent un même PID).
tr-pat-interval = Erreur de PAT (1.3) : aucune PAT pendant plus de { $limit_ms } ms (depuis le paquet { $since_packet }).
tr-pat-table-id = Erreur de PAT (1.3) : section de table_id { $table_id } sur le PID 0x0000.
tr-pat-scrambled = Erreur de PAT (1.3) : paquet du PID 0x0000 embrouillé (scrambling_control { $scrambling }).
tr-pmt-interval = Erreur de PMT (1.5) : aucune PMT du programme { $program } pendant plus de { $limit_ms } ms (depuis le paquet { $since_packet }).
tr-pmt-scrambled = Erreur de PMT (1.5) : paquet de la PMT du programme { $program } embrouillé (scrambling_control { $scrambling }).
tr-pid-missing = PID manquant (1.6) : aucun paquet pendant plus de { $limit_ms } ms (depuis le paquet { $since_packet }).
tr-crc = Erreur de CRC (2.2) : section { $table } (table_id { $table_id }) à CRC faux.
tr-cat-missing = Erreur de CAT (2.6) : paquet embrouillé sans CAT valide.
tr-cat-table-id = Erreur de CAT (2.6) : section de table_id { $table_id } sur le PID 0x0001.
tr-no-timebase = Aucune base de temps (pas de PCR exploitable) : les contrôles d'intervalle ne sont pas évaluables.
tr-pcr-repetition = Erreur de répétition du PCR (2.3a) : aucun PCR pendant plus de { $limit_ms } ms (depuis le paquet { $since_packet }).
tr-pcr-absent = Erreur de répétition du PCR (2.3a) : aucun PCR pendant plus de { $limit_ms } ms depuis la PMT qui déclare ce PID de PCR (paquet { $since_packet }).
tr-pcr-discontinuity = Discontinuité du PCR (2.3b) : écart de { $delta_ms } ms entre deux PCR consécutifs, sans indicateur de discontinuité.
tr-pcr-accuracy = Erreur de précision du PCR (2.4) : écart de { $error_ns } ns à la droite des PCR voisins.
tr-pcr-accuracy-vbr = Précision du PCR (2.4) non évaluable : moins de 90 % des PCR de ce PID ont pu être jugés (débit local variable, ou PCR espacés de plus de 100 ms).
tr-pts-repetition = Erreur de PTS (2.5) : aucun PTS pendant plus de { $limit_ms } ms (depuis le paquet { $since_packet }, dernier PTS { $last_pts }).
tr-pts-absent = Erreur de PTS (2.5) : aucun PTS pendant plus de { $limit_ms } ms depuis la PMT qui déclare le flux (paquet { $since_packet }).

# Syntaxe vidéo : règles communes (ma-bits)
syn-unit-truncated = Unité tronquée : { $value } bits demandés au-delà de la fin des données ({ $clause }).
syn-exp-golomb-too-long = Code Exp-Golomb de plus de 31 zéros de tête ({ $clause }) : { $value } zéros au moins.
syn-unreadable-beyond = Lecture impossible au-delà de ce champ : sa valeur fautive commande la suite de la syntaxe ({ $clause } ; valeur { $value }).
syn-trailing-bits = Bits de fin de RBSP incorrects ({ $clause }) : bit d'arrêt nul, bit d'alignement non nul ou octets en trop (valeur lue ou octets restants : { $value }).
syn-unit-too-long = Unité de { $value } octets, qui atteint la borne de lecture : lue jusqu'à la borne, comme coupée ({ $clause }).
syn-not-interpretable = Slice non interprétable : jeu de paramètres { $value } absent ou illisible ({ $clause }).

# Syntaxe vidéo : interprétations communes (ma-bits)
syn-level = { $major }.{ $minor }
syn-ratio = { $num }:{ $den }
syn-rate = { $num }/{ $den } Hz
syn-reserved = réservé
syn-unspecified = non spécifié
syn-dovi-rpu = non spécifié par la norme, Dolby Vision probable (métadonnées RPU)
syn-dovi-el = non spécifié par la norme, Dolby Vision probable (couche d'amélioration)
syn-t35-unknown-provider = fournisseur inconnu

# Syntaxe vidéo : valeurs dérivées, avec leur unité (ma-bits)
syn-mbps = { $value } Mb/s
syn-mbps-frac = { $value },{ NUMBER($frac, minimumIntegerDigits: 3, useGrouping: 0) } Mb/s
syn-mbit = { $value } Mbit
syn-mbit-frac = { $value },{ NUMBER($frac, minimumIntegerDigits: 3, useGrouping: 0) } Mbit
syn-cpb = { $value } Mbit ({ $seconds },{ NUMBER($millis, minimumIntegerDigits: 3, useGrouping: 0) } s)
syn-cpb-frac = { $value },{ NUMBER($frac, minimumIntegerDigits: 3, useGrouping: 0) } Mbit ({ $seconds },{ NUMBER($millis, minimumIntegerDigits: 3, useGrouping: 0) } s)
syn-ms = { $value } ms
syn-ms-frac = { $value },{ NUMBER($frac, minimumIntegerDigits: 3, useGrouping: 0) } ms
syn-luminance = { $value } cd/m²
syn-luminance-frac = { $value },{ NUMBER($frac, minimumIntegerDigits: 4, useGrouping: 0) } cd/m²
syn-chromaticity = { $value },{ NUMBER($frac, minimumIntegerDigits: 5, useGrouping: 0) }
syn-cropped-size = image recadrée : { NUMBER($width, useGrouping: 0) } × { NUMBER($height, useGrouping: 0) }

# Syntaxe vidéo : champs énumérés (ma-bits)
syn-pic-struct-frame = image progressive
syn-pic-struct-top = trame supérieure
syn-pic-struct-bottom = trame inférieure
syn-pic-struct-top-bottom = trame supérieure puis inférieure
syn-pic-struct-bottom-top = trame inférieure puis supérieure
syn-pic-struct-top-bottom-top = trames supérieure, inférieure, supérieure répétée
syn-pic-struct-bottom-top-bottom = trames inférieure, supérieure, inférieure répétée
syn-pic-struct-doubling = image doublée
syn-pic-struct-tripling = image triplée
syn-pic-struct-top-prev-bottom = trame supérieure appariée à la trame inférieure précédente
syn-pic-struct-bottom-prev-top = trame inférieure appariée à la trame supérieure précédente
syn-pic-struct-top-next-bottom = trame supérieure appariée à la trame inférieure suivante
syn-pic-struct-bottom-next-top = trame inférieure appariée à la trame supérieure suivante
syn-afd-box-16-9-top = bandes, image 16:9 en haut
syn-afd-box-14-9-top = bandes, image 14:9 en haut
syn-afd-box-wider-16-9 = bandes, image plus large que 16:9, centrée
syn-afd-as-coded = format actif identique à l'image codée
syn-afd-4-3 = 4:3 centré
syn-afd-16-9 = 16:9 centré
syn-afd-14-9 = 14:9 centré
syn-afd-4-3-sp-14-9 = 4:3, zone protégée 14:9
syn-afd-16-9-sp-14-9 = 16:9, zone protégée 14:9
syn-afd-16-9-sp-4-3 = 16:9, zone protégée 4:3
syn-afd-unknown = inconnu
syn-chroma-loc-left = à gauche
syn-chroma-loc-center = au centre
syn-chroma-loc-top-left = en haut à gauche
syn-chroma-loc-top = en haut
syn-chroma-loc-bottom-left = en bas à gauche
syn-chroma-loc-bottom = en bas
syn-counting-no-drop-no-offset = sans saut d'images ni time_offset
syn-counting-no-drop = sans saut d'images
syn-counting-drop-zero = saut du compte 0
syn-counting-drop-max = saut du dernier compte
syn-counting-drop-two = saut des comptes 0 et 1 (drop frame)
syn-counting-drop-individual = saut non spécifié de comptes isolés
syn-counting-drop-unspecified = saut non spécifié d'un nombre quelconque de comptes
syn-scan-progressive = progressif
syn-scan-interlaced = entrelacé
syn-scan-unknown = inconnu

# Syntaxe vidéo : règles H.264 (ma-h264)
syn-h264-forbidden-zero-bit = forbidden_zero_bit vaut { $value } au lieu de 0 ({ $clause }).
syn-h264-sps-reserved-zero = SPS : reserved_zero_2bits vaut { $value } au lieu de 0 ({ $clause }).
syn-h264-sps-id = SPS : seq_parameter_set_id { $value } hors de la plage 0 à 31 ({ $clause }).
syn-h264-sps-chroma-format = SPS : chroma_format_idc { $value } hors de la plage 0 à 3 ({ $clause }).
syn-h264-sps-bit-depth = SPS : profondeur de bits (moins 8) { $value } au-delà de 6 ({ $clause }).
syn-h264-sps-frame-num-bits = SPS : log2_max_frame_num_minus4 { $value } au-delà de 12 ({ $clause }).
syn-h264-sps-poc-type = SPS : pic_order_cnt_type { $value } hors de la plage 0 à 2 ({ $clause }).
syn-h264-sps-poc-lsb-bits = SPS : log2_max_pic_order_cnt_lsb_minus4 { $value } au-delà de 12 ({ $clause }).
syn-h264-sps-poc-cycle = SPS : num_ref_frames_in_pic_order_cnt_cycle { $value } au-delà de 255 ({ $clause }).
syn-h264-sps-ref-frames = SPS : max_num_ref_frames { $value } au-delà de 16 ({ $clause }).
syn-h264-sps-crop = SPS : rognage plus grand que l'image ({ $clause } ; décalages cumulés { $value }).
syn-h264-vui-aspect-ratio = VUI : aspect_ratio_idc { $value } réservé ({ $clause }).
syn-h264-vui-timing = VUI : num_units_in_tick ou time_scale nul ({ $clause } ; valeur { $value }).
syn-h264-hrd-cpb-cnt = HRD : cpb_cnt_minus1 { $value } au-delà de 31 ({ $clause }).
syn-h264-pps-id = PPS : pic_parameter_set_id { $value } hors de la plage 0 à 255 ({ $clause }).
syn-h264-pps-sps-missing = Slice : le PPS qu'elle active cite le SPS { $value }, absent ou hors plage ({ $clause }).
syn-h264-pps-slice-groups = PPS : nombre ou type de slice groups hors plage (valeur { $value }, { $clause }).
syn-h264-pps-ref-idx = PPS : nombre d'images de référence par défaut (moins 1) { $value } au-delà de 31 ({ $clause }).
syn-h264-pps-qp = PPS : QP initial ou décalage de QP de chrominance { $value } hors plage ({ $clause }).
syn-h264-slice-pps-missing = Slice : le PPS { $value } qu'elle cite est absent ({ $clause }).
syn-h264-slice-type = Slice : slice_type { $value } hors de la plage 0 à 9 ({ $clause }).
syn-h264-slice-first-mb = Slice : premier macrobloc { $value } hors de l'image ({ $clause }).
syn-h264-slice-idr-pic-id = Slice : idr_pic_id { $value } au-delà de 65 535 ({ $clause }).
syn-h264-slice-ref-idx = Slice : nombre d'images de référence actives (moins 1) { $value } au-delà de 31 ({ $clause }).
syn-h264-slice-cabac-init = Slice : cabac_init_idc { $value } au-delà de 2 ({ $clause }).
syn-h264-slice-qp = Slice : QP de slice { $value } hors plage ({ $clause }).
syn-h264-slice-rplm = Slice : modification_of_pic_nums_idc { $value } au-delà de 3 ({ $clause }).
syn-h264-slice-mmco = Slice : memory_management_control_operation { $value } au-delà de 6 ({ $clause }).
syn-h264-slice-weight-denom = Slice : dénominateur de pondération (log2) { $value } au-delà de 7 ({ $clause }).
syn-h264-slice-deblocking = Slice : paramètre de filtre de déblocage { $value } hors plage ({ $clause }).
syn-h264-sei-size = SEI : taille de charge { $value } au-delà de la fin de l'unité ({ $clause }).
syn-h264-sps-redefined = SPS { $value } redéfini (contenu différent) dans une image qui n'est pas IDR ({ $clause }).

# Syntaxe vidéo : règles HEVC (ma-h265)
syn-hevc-forbidden-zero-bit = forbidden_zero_bit vaut { $value } au lieu de 0 ({ $clause }).
syn-hevc-temporal-id = En-tête de NAL : nuh_temporal_id_plus1 { $value } interdit pour ce type d'unité ({ $clause }).
syn-hevc-vps-reserved = VPS : vps_reserved_0xffff_16bits vaut { $value } au lieu de 65 535 ({ $clause }).
syn-hevc-vps-layer-sets = VPS : vps_num_layer_sets_minus1 { $value } au-delà de 1023 ({ $clause }).
syn-hevc-vps-hrd-count = VPS : vps_num_hrd_parameters { $value } au-delà du nombre d'ensembles de couches, vps_num_layer_sets_minus1 + 1 ({ $clause }).
syn-hevc-max-sub-layers = Nombre de sous-couches (moins 1) { $value } au-delà de 6 ({ $clause }).
syn-hevc-sps-id = SPS : sps_seq_parameter_set_id { $value } hors de la plage 0 à 15 ({ $clause }).
syn-hevc-sps-vps-missing = Segment de slice : le SPS qu'il active cite le VPS { $value }, absent ({ $clause }).
syn-hevc-sps-chroma-format = SPS : chroma_format_idc { $value } hors de la plage 0 à 3 ({ $clause }).
syn-hevc-sps-size = SPS : dimension d'image { $value } nulle ou non multiple de la taille minimale de bloc de codage ({ $clause }).
syn-hevc-sps-conf-win = SPS : fenêtre de conformité plus grande que l'image ({ $clause } ; décalages cumulés { $value }).
syn-hevc-sps-bit-depth = SPS : profondeur de bits (moins 8) { $value } au-delà de 8 ({ $clause }).
syn-hevc-sps-poc-lsb-bits = SPS : log2_max_pic_order_cnt_lsb_minus4 { $value } au-delà de 12 ({ $clause }).
syn-hevc-sps-ctb-size = SPS : taille de CTB (log2) { $value } hors de la plage 4 à 6 ({ $clause }).
syn-hevc-sps-st-rps-count = SPS : num_short_term_ref_pic_sets { $value } au-delà de 64 ({ $clause }).
syn-hevc-st-rps = Ensemble de références à court terme : nombre d'images ou indice de prédiction { $value } hors plage ({ $clause }).
syn-hevc-sps-lt-count = SPS : num_long_term_ref_pics_sps { $value } au-delà de 32 ({ $clause }).
syn-hevc-vui-timing = VUI : vui_num_units_in_tick ou vui_time_scale nul ({ $clause } ; valeur { $value }).
syn-hevc-hrd-cpb-cnt = HRD : cpb_cnt_minus1 { $value } au-delà de 31 ({ $clause }).
syn-hevc-pps-id = PPS : pps_pic_parameter_set_id { $value } hors de la plage 0 à 63 ({ $clause }).
syn-hevc-pps-sps-missing = Segment de slice : le PPS qu'il active cite le SPS { $value }, absent ou hors plage ({ $clause }).
syn-hevc-pps-ref-idx = PPS : nombre d'images de référence par défaut (moins 1) { $value } au-delà de 14 ({ $clause }).
syn-hevc-pps-qp = PPS : QP initial ou décalage de QP de chrominance { $value } hors plage ({ $clause }).
syn-hevc-pps-tiles = PPS : découpage en tuiles plus grand que l'image (valeur { $value }, { $clause }).
syn-hevc-pps-parallel-merge = PPS : log2_parallel_merge_level_minus2 { $value } au-delà de la taille de CTB ({ $clause }).
syn-hevc-pps-chroma-qp-list = PPS : chroma_qp_offset_list_len_minus1 { $value } au-delà de 5 ({ $clause }).
syn-hevc-slice-pps-missing = Segment de slice : le PPS { $value } qu'il cite est absent ({ $clause }).
syn-hevc-slice-address = Segment de slice : slice_segment_address { $value } hors de l'image ({ $clause }).
syn-hevc-slice-type = Segment de slice : slice_type { $value } hors de la plage 0 à 2 ({ $clause }).
syn-hevc-slice-irap-type = Segment de slice : slice_type { $value } dans une image IRAP, qui n'admet que I (2) ({ $clause }).
syn-hevc-slice-ref-idx = Segment de slice : nombre d'images de référence actives (moins 1) { $value } au-delà de 14 ({ $clause }).
syn-hevc-slice-lt-count = Segment de slice : nombre d'images de référence à long terme { $value } hors plage ({ $clause }).
syn-hevc-slice-weight-denom = Segment de slice : dénominateur de pondération (log2) { $value } hors de la plage 0 à 7 ({ $clause }).
syn-hevc-slice-merge-cand = Segment de slice : five_minus_max_num_merge_cand { $value } au-delà de 4 ({ $clause }).
syn-hevc-slice-qp = Segment de slice : QP de slice { $value } hors plage ({ $clause }).
syn-hevc-slice-entry-points = Segment de slice : nombre ou taille des points d'entrée { $value } hors plage ({ $clause }).
syn-hevc-sei-size = SEI : taille de charge { $value } au-delà de la fin de l'unité ({ $clause }).
syn-hevc-vps-redefined = VPS { $value } redéfini (contenu différent) dans une image qui n'est pas IRAP ({ $clause }).
syn-hevc-sps-redefined = SPS { $value } redéfini (contenu différent) dans une image qui n'est pas IRAP ({ $clause }).

# Syntaxe vidéo : règles MPEG-2 (ma-mpeg2v)
syn-mpeg2-marker-bit = marker_bit vaut { $value } au lieu de 1 ({ $clause }).
syn-mpeg2-seq-size = En-tête de séquence : dimension d'image { $value } nulle ({ $clause }).
syn-mpeg2-aspect-ratio = En-tête de séquence : aspect_ratio_information { $value } interdit ou réservé ({ $clause }).
syn-mpeg2-frame-rate = En-tête de séquence : frame_rate_code { $value } interdit ou réservé ({ $clause }).
syn-mpeg2-profile-level = Extension de séquence : profil ou niveau réservé dans profile_and_level_indication { $value } ({ $clause }).
syn-mpeg2-chroma-format = Extension de séquence : chroma_format { $value } réservé ({ $clause }).
syn-mpeg2-extension-id = Extension : extension_start_code_identifier { $value } réservé ({ $clause }).
syn-mpeg2-extension-place = Extension { $value } reçue à une place où la norme ne l'admet pas ({ $clause }).
syn-mpeg2-picture-type = En-tête d'image : picture_coding_type { $value } interdit ou réservé ({ $clause }).
syn-mpeg2-f-code = Extension de codage d'image : f_code { $value } interdit ou réservé ({ $clause }).
syn-mpeg2-picture-structure = Extension de codage d'image : picture_structure { $value } réservé ({ $clause }).
syn-mpeg2-quantiser-scale = Slice : quantiser_scale_code { $value } interdit ({ $clause }).
syn-mpeg2-slice-position = Slice : position verticale { $value } au-delà de la hauteur de l'image en macroblocs ({ $clause }).
syn-mpeg2-time-code = GOP : time_code hors plage (valeur { $value }, { $clause }).
syn-mpeg2-seq-changed = En-tête de séquence différent du précédent sans sequence_end_code entre les deux (nouvelle valeur { $value }, { $clause }).

# Syntaxe vidéo : interprétations MPEG-2 (ma-mpeg2v)
syn-mpeg2-top-field = trame supérieure
syn-mpeg2-bottom-field = trame inférieure
syn-mpeg2-frame-picture = image entière
syn-mpeg2-vbv-delay-none = aucun délai donné : buffer VBV rempli au débit maximal, jusqu'à être plein

# Erreurs de l'API du moteur (ma-engine)
api-no-session = Aucun fichier ouvert.
api-session-closed = Le fichier concerné a été fermé : la réponse ne vaut plus.
api-not-ready = Donnée pas encore disponible : réessayer quand l'analyse en cours aura avancé.
api-not-ready-au-not-loaded = Octets de l'image pas encore chargés : demander d'abord sa syntaxe.
api-unknown-video = Piste vidéo { $video } inconnue.
api-unknown-frame = { $order ->
    [pres] Image { $index } (ordre de présentation) inconnue dans la piste vidéo { $video }.
   *[decode] Image { $index } (ordre de décodage) inconnue dans la piste vidéo { $video }.
}
api-unknown-job = Tâche inconnue ou déjà oubliée.
api-invalid-request = Requête invalide : champ « { $field } » incorrect.
api-cancelled = Tâche annulée.
api-io-truncated = Le fichier a été tronqué pendant la lecture.
api-io-modified = Le fichier a changé depuis son ouverture (enregistrement en cours, ou fichier réécrit). Rouvrez-le pour l'analyser.
api-io-discarded = Les données de travail du fichier ont été supprimées (fichier fermé).
api-io-not-found = Fichier ou dossier introuvable.
api-io-access-denied = Accès refusé : droits insuffisants sur le fichier ou son dossier.
api-io-other = Erreur d'entrée/sortie sur le fichier.
api-io-is-directory = Le chemin désigne un dossier : choisissez un nom de fichier.
api-io-opened-media = Ce fichier fait partie du contenu ouvert : l'export l'aurait remplacé. Rien n'a été écrit ; choisissez un autre nom.
api-unsupported-empty-file = Le fichier est vide : aucun contenu à analyser.
api-unsupported-unrecognized = Format non reconnu ou non pris en charge.
api-unsupported-no-video = Aucun flux vidéo dans ce fichier.
api-unsupported-no-transport = Analyse impossible : ce fichier n'est pas un flux de transport (flux élémentaire brut).
api-unsupported-not-reference-video = Alignement impossible : aucun programme ne déclare cette piste vidéo.
api-unsupported-no-reference-frame = Pas d'image de même instant dans la vidéo de référence du programme : alignement impossible pour cette image.
api-unsupported-codec = Codec ou profil vidéo non pris en charge par le décodeur.
api-unsupported-no-syntax = Syntaxe non disponible pour ce format de fichier.
api-unsupported-path-not-utf8 = Chemin du fichier non pris en charge : ce n'est pas du texte UTF-8.
api-unsupported-encrypted = Variante chiffrée : ses images sont indexées et navigables, mais jamais décodées.
api-unsupported-not-ott = Requête réservée aux manifestes : le contenu ouvert n’en est pas un, ou aucune variante n’est ouverte.
api-unsupported-not-mp4 = Requête réservée aux fichiers MP4 (ISO BMFF) : le contenu ouvert n’en est pas un.
api-unsupported-not-fragment = Un segment d’initialisation ne se désigne que pour un fragment ouvert seul.
api-unsupported-not-copied = Absent de la copie locale : cette variante, ce rendu ou cette Representation n’a aucun fichier dans la copie (non choisi, impossible à copier, échec de sa copie, ou fichiers retirés depuis). Pour l’analyser, ouvrir le manifeste d’origine ou refaire la copie.
api-settings-changed = Les réglages ont changé depuis leur lecture : rien n'a été écrit, relire puis réessayer.
api-internal = Erreur interne du moteur.
api-not-decodable-before-first-rap = Image non décodable : elle précède le premier point d'accès aléatoire.
api-not-decodable-leading-of-first-rap = Image non décodable : elle dépend d'images absentes, avant le premier point d'accès aléatoire.
api-not-decodable-broken-link = Image non décodable : elle dépend d'images remplacées par un raccordement (lien rompu).
api-not-decodable-out-of-range = Image non décodable : numéro d'image hors du fichier.
api-not-decodable-start-lost = Image non décodable : son début n'a pas été lu, et le reste ne suffit pas à la décoder.
api-not-decodable-absent-segment = Image non décodable : elle peut dépendre d'images d'un segment absent.
api-not-decodable-missing-reference = { $missing ->
    [unknown] Image non décodable : elle peut dépendre d'une image perdue ou abîmée.
   *[other] Image non décodable : elle peut dépendre de l'image { $missing }, perdue ou abîmée.
}

# Décodage des images (ma-engine)
decode-failed = Le décodeur n'a pas pu rendre l'image.
decode-ambiguous = Image non identifiable : plusieurs images du flux portent le même horodatage.
decode-fallback = Décodage matériel en échec : passage au décodage logiciel ({ $detail }).

# Réglages (ma-engine)
settings-invalid = Le fichier de réglages { $file } est illisible : valeurs par défaut utilisées, fichier conservé sous { $kept_as }.
settings-newer-version = Le fichier de réglages vient d'une version plus récente (version { $version }) : valeurs par défaut utilisées, fichier conservé sous { $kept_as }.
settings-clamped = Réglage { $key } hors limites ({ $value }) : ramené à la limite.
settings-write-failed = Impossible d'écrire le fichier de réglages { $file } ({ $kind ->
    [access_denied] accès refusé
    [not_found] fichier ou dossier introuvable
    [is_directory] le chemin désigne un dossier
   *[other] erreur d'entrée-sortie
}) : les changements sont gardés jusqu'à la fermeture de l'application.
settings-unknown-codes = { $kept ->
    [0] Réglage { $key } : { $count } code(s) inconnu(s) et aucun code connu ; valeur par défaut utilisée.
   *[other] Réglage { $key } : { $count } code(s) inconnu(s) ignoré(s).
}

# Cycle de vie (ma-engine)
lifecycle-cleanup-unsafe = Dossier de travail { $dir } non sûr (droits trop larges, autre propriétaire ou lien) : corrigez ses droits ; il ne sera pas nettoyé d'ici là.
lifecycle-cleanup-refused = Dossiers ou fichiers de travail non nettoyés, accès refusé : { $count } (nouvel essai au prochain nettoyage).
lifecycle-cleanup-unreadable = Dossiers ou fichiers de travail illisibles, non nettoyés : { $count } (nouvel essai au prochain nettoyage).
lifecycle-cleanup-failed = Fichiers du dossier de travail non supprimés : { $count } (nouvel essai au prochain nettoyage).
lifecycle-cleanup-removed = Fichiers laissés par une session précédente supprimés du dossier de travail : { $count }.
lifecycle-remove-failed = Fichiers de travail du fichier fermé non supprimés : { $count } (supprimés au prochain démarrage).
lifecycle-threads-stuck = Arrêt du moteur : { $count } fil(s) de travail encore occupé(s), laissé(s) en fond : { $threads }.
lifecycle-param-units-unknown = Unités du jeu de paramètres de l'image { $carrier } (piste { $video }) non situées dans son image : lecture en échec ({ $cause }).
lifecycle-search-rebuild-failed = La recherche dans le rapport n'a pas pu être reconstruite dans la langue choisie ({ $cause ->
    [io] erreur d'entrée-sortie
    [store] erreur de la base
    [cancelled] base arrêtée pendant la reconstruction
   *[internal] erreur interne
}) : elle reste dans l'ancienne langue (nouvel essai au prochain changement de langue).

# Export texte du rapport (ma-engine)
export-report-title = Rapport d'analyse : { $file }
export-report-date = Date de l'export (UTC) : { $date }
export-report-filter = Filtre : { $filter }
export-report-filter-none = Filtre : aucun (tous les messages)
export-report-arrival = Heure d'arrivée : { $arrival ->
   *[estimated] estimée d'après les PCR
}
export-report-check = Contrôle de conformité vidéo{ $scope ->
    [pid] {" "}(PID { $video })
    [track] {" "}(piste { $video })
   *[only] {""}
} : { $state ->
    [remote_media] pas fait (fichier distant : il se lance à la demande)
    [on_demand] pas fait (il se lance à la demande)
    [software_decoding] pas fait (pas de décodage matériel : il se lance à la demande)
    [conformance_off] pas fait (il se lance à la demande)
    [no_rule] pas fait (toutes les règles sont coupées dans les réglages)
    [index_incomplete] pas fait (l'indexation s'est arrêtée avant la fin)
    [waiting] pas encore fait
    [running] en cours à l'export ({ $percent } %)
    [cancelled] annulé à { $percent } %
    [failed] en échec à { $percent } %
   *[off] pas fait
}
export-frame-track = { $frame } (piste { $track })
export-report-counts = Messages : { $errors ->
        [one] { $errors } erreur
       *[other] { $errors } erreurs
    }, { $warnings ->
        [one] { $warnings } avertissement
       *[other] { $warnings } avertissements
    }, { $infos ->
        [one] { $infos } information
       *[other] { $infos } informations
    }
export-filter-severities = types { $values }
export-filter-families = familles { $values }
export-filter-sub-families = sous-familles { $values }
export-filter-pids = PID { $values }
export-filter-no-pid = sans PID
export-filter-ids = identifiants { $values }
export-filter-separator = { " ; " }
export-filter-text = texte « { $text } »
export-filter-manifest = ligne { $line } de { $playlist }
export-playlist-master = Maître
export-playlist-variant = Variante { $number }
export-playlist-rendition = Rendu { $number }
export-rendition-audio = Audio
export-rendition-video = Vidéo
export-rendition-subtitles = Sous-titres
export-rendition-closed-captions = Sous-titres codés
export-rendition-lang = { $kind } { $language }
export-col-type = Type
export-col-family = Famille
export-col-sub-family = Sous-famille
export-col-frame = Image
export-col-offset = Position
export-col-description = Description
export-arrival-estimated = (heure d'arrivée estimée d'après les PCR)
export-severity-error = Erreur
export-severity-warning = Avertissement
export-severity-info = Information
export-family-file = Fichier
export-family-transport = Transport
export-family-video = Vidéo
export-family-decode = Décodage
export-family-tr101290 = TR 101 290
export-family-syntax = Syntaxe
export-family-hls = HLS
export-family-mp4 = MP4
export-family-dash = DASH

# Export du contenu d'une vue (ma-engine)
export-view-title-structure = Structure : { $file }
export-view-title-syntax-tree = Arbre syntaxique de l'image { $decode_idx } (ordre de décodage) de la piste { $video } : { $file }
export-view-title-frame-data = Données Séquence et Image de l'image { $decode_idx } (ordre de décodage) de la piste { $video } : { $file }
export-view-title-tr-summary = Résumé TR 101 290 : { $file }
export-view-title-tr-summary-pids = Résumé TR 101 290 (PID { $pids }) : { $file }
export-view-title-bitrates = Débits (fenêtre glissante de { $window_ms } ms) : { $file }
export-view-decimal-separator = { "," }
export-view-list-separator = { ", " }
export-view-col-id = Identifiant
export-view-col-kind = Nature
export-view-col-pid = PID
export-view-col-program = Programme
export-view-col-stream-type = stream_type
export-view-col-codec = Codec
export-view-col-state = État
export-view-col-errors = Erreurs
export-view-col-warnings = Avertissements
export-view-col-tree = Arbre
export-view-col-unit = Unité
export-view-col-name = Élément
export-view-col-idx = Indices
export-view-col-bit-offset = Position (bits)
export-view-col-bit-len = Longueur (bits)
export-view-col-value = Valeur
export-view-col-interp = Interprétation
export-view-col-fault-id = Faute
export-view-col-fault-clause = Clause
export-view-col-scope = Portée
export-view-col-key = Donnée
export-view-col-indicator = Indicateur
export-view-col-checks = Contrôles
export-view-col-total = Occurrences
export-view-col-first-packet = Premier paquet
export-view-col-first-offset = Première position
export-view-col-last-packet = Dernier paquet
export-view-col-last-offset = Dernière position
export-view-col-packets = Paquets
export-view-col-share = Part
export-view-col-mean-bps = Débit moyen (bit/s)
export-view-col-min-bps = Débit minimal (bit/s)
export-view-col-max-bps = Débit maximal (bit/s)
export-view-key-video = Piste
export-view-key-decode-idx = Numéro (ordre de décodage)
export-view-key-pres-idx = Numéro (ordre de présentation)
export-view-key-time = Instant (90 kHz)
export-view-key-entry-picture = Type d'image (index)
export-view-key-rap = Point d'accès aléatoire
export-view-key-leading = Image de tête
export-view-key-size = Taille (octets)
export-view-key-pic-picture = Type de la 1re slice
export-view-key-nal-unit-name = Nom du type de NAL
export-view-key-structure = Structure
export-view-key-scan = Balayage
export-view-key-slices = Slices
export-view-key-tiles = Tuiles
export-view-key-param-sets = Jeux de paramètres présents
export-view-key-timecode = Code temporel
export-view-key-profile = Profil
export-view-key-level = Niveau
export-view-key-tier = Tier
export-view-key-width = Largeur
export-view-key-height = Hauteur
export-view-key-coded-width = Largeur codée
export-view-key-coded-height = Hauteur codée
export-view-key-frame-rate = Fréquence d'images
export-view-key-sar = Rapport d'aspect des échantillons
export-view-key-dar = Rapport d'aspect de l'image
export-view-key-chroma = Format de chrominance
export-view-key-bit-depth-luma = Profondeur de la luminance (bits)
export-view-key-bit-depth-chroma = Profondeur de la chrominance (bits)
export-view-key-ctb-size = Taille du CTB
export-view-kind-transport-stream = Flux de transport
export-view-kind-program = Programme
export-view-kind-raw-es = Flux élémentaire vidéo
export-view-kind-other = Autre format
export-view-kind-manifest = Manifeste
export-view-kind-variant = Variante
export-view-kind-rendition = Rendu
export-view-kind-video = Vidéo
export-view-kind-audio = Audio
export-view-kind-subtitles = Sous-titres
export-view-kind-teletext = Télétexte
export-view-kind-data = Données
export-view-node-error = Erreur
export-view-node-warning = Avertissement
export-view-node-ok = Correct
export-view-node-pending = En attente
export-view-node-partial = Copie incomplète
export-view-tree-active = Jeux en vigueur
export-view-tree-picture = Image
export-view-scope-sequence = Séquence
export-view-scope-picture = Image
export-view-indicator-pending = Pas encore évalué
export-view-indicator-correct = Correct
export-view-indicator-not-evaluable = Non évaluable
export-view-indicator-warning = Avertissement
export-view-indicator-error = Erreur
export-view-indicator-disabled = Désactivé
export-view-opaque = Non détaillé
export-view-multiplex = Multiplex
export-view-rap-none = Aucun
export-view-rap-recovery = Point de reprise (SEI)
export-view-rap-intra = Image I (MPEG-2)
export-view-leading-none = Non
export-view-leading-skippable = Dépend du point d'accès précédent (RASL)
export-view-leading-decodable = Décodable seule (RADL)
export-view-structure-frame = Image
export-view-structure-top-field = Champ supérieur
export-view-structure-bottom-field = Champ inférieur
export-view-structure-field-pair = Paire de champs
export-view-scan-progressive = Progressif
export-view-scan-interlaced = Entrelacé
export-view-scan-unknown = Inconnu
export-view-chroma-monochrome = Monochrome

# Sources réseau (ma-net)
net-unreachable = Serveur injoignable : { $url } ({ $detail }).
net-timeout = Délai dépassé : le serveur ne répond plus ({ $url }, { $detail }).
net-status = Le serveur a refusé la requête : statut HTTP { $status } ({ $url }, { $detail }).
net-certificate = Certificat refusé : la connexion sécurisée n'a pas pu être vérifiée ({ $url }, { $detail }).
net-protocol = Réponse du serveur invalide ou interrompue ({ $url }, { $detail }).
net-too-large = Ressource trop grande pour être lue d'un bloc : plus de { $limit } octets (serveur sans lecture partielle, ou réponse au-delà du plafond) ({ $url }).
net-cancelled = Requête annulée ({ $url }).
net-refused = Ressource refusée : une playlist lue sur le réseau ne peut désigner qu'une ressource HTTP ou HTTPS, pas un fichier local ({ $url }).
net-not-copied = { $why ->
    [pending] Pas encore reçu, la copie locale a été interrompue : { $url }
    [not_media] Pas dans la copie locale, le serveur a donné un manifeste à la place d'un média : { $url }
    [unreadable] Pas dans la copie locale, la playlist reçue est illisible : { $url }
    [place] Pas dans la copie locale, son fichier n'a pas pu être écrit : { $url }
    [uncopiable] Pas dans la copie locale, sa Representation ne peut pas être copiée : { $url }
   *[unlisted] Pas dans la copie locale : { $url }
}. Rien n'a été demandé au serveur.
net-copy-altered = Copie locale modifiée : le fichier de { $url } manque, est illisible ou a changé. Relancez la même copie pour la réparer.
net-tls-insecure = Certificat ignoré pour { $host } : la connexion n'est pas vérifiée (option « Ignorer les erreurs de certificat » ; erreur ignorée : { $detail }).

# Téléchargement d'une ressource (ma-engine, NET.DL.01)
download-no-space = Place insuffisante pour le téléchargement : { $needed } octets nécessaires, { $free } disponibles dans la destination (disque, ou taille maximale de l'espace de travail).
download-no-dir = Dossier Téléchargements introuvable : « { $dir } » n'existe pas.
download-dir-unknown = Dossier Téléchargements introuvable : il n'a pas pu être déterminé. Choisissez l'espace de travail comme destination.
download-length-mismatch = Téléchargement interrompu : { $received } octets reçus sur { $expected } annoncés ; le fichier partiel est supprimé.
download-stalled = Téléchargement interrompu : aucune donnée reçue depuis { $ms } ms (délai de lecture des réglages réseau) ; le fichier partiel est supprimé.
download-is-playlist = Cette adresse est { $kind ->
        [dash] un manifeste DASH : il s'ouvre directement depuis le serveur, ou par la copie locale DASH (MPD et segments)
        [hls] une playlist HLS : elle s'ouvre directement depuis le serveur, ou par la copie locale HLS (playlist et segments)
       *[other] une playlist ou un manifeste : elle s'ouvre directement depuis le serveur
    }, pas comme un fichier téléchargé seul. Le fichier téléchargé est supprimé.
download-link = Copie impossible : rien n’est écrit, car « { $path } » est un lien symbolique { $outside ->
        [yes] qui mène hors du dossier de destination
       *[no] que la copie ne suit pas
    }. Remplacez ce lien par un vrai dossier, ou choisissez une autre destination.
download-occupied = Copie impossible : « { $path } » { $folder ->
        [yes] est un dossier que la copie ne peut pas remplacer ; il n’a pas été déplacé. Déplacez-le, ou choisissez une autre destination.
       *[no] existe déjà et n’a pas été remplacé : rien ne prouve que la copie l’a écrit tel quel (fichier modifié, venu d’ailleurs, ou copie déplacée sans ses dates). Supprimez-le ou déplacez-le, puis relancez la copie, ou choisissez une autre destination.
    }
download-copy-busy = Copie impossible : une autre copie s’écrit déjà dans « { $path } ». Attendez sa fin, ou annulez-la.
download-mount = Copie impossible : un autre disque est monté sur « { $path } », dans la copie. Démontez-le, ou choisissez une autre destination.
download-lost-playlist = Copie impossible : la copie déjà présente dans « { $path } » a besoin de la playlist { $url }, que le serveur ne rend plus ({ $cause ->
        [status] statut HTTP { $status }
        [unreachable] serveur injoignable
        [timeout] délai dépassé
        [certificate] certificat refusé
        [refused] adresse refusée : trop longue, ou ni HTTP ni HTTPS
        [page] il envoie autre chose à sa place
       *[other] réponse illisible
    }). Réessayez plus tard, déplacez cette copie, ou choisissez une autre destination.
download-manifest-budget = Copie impossible : { $cause ->
        [rewrite] { $kind ->
            [dash] le MPD réécrit dépasse le budget d'écriture d'un manifeste.
           *[hls] une playlist réécrite dépasse le budget d'écriture d'un manifeste.
        }
        [uris] une ligne de playlist porte trop d'URI.
        [uris_element] un élément du MPD porte trop d'URI.
        [plan] le plan de copie (adresses et chemins locaux) dépasse le budget d'un manifeste.
        [dirs] la copie créerait trop de dossiers.
        [representations] le MPD porte trop de Representations (au plus { $reps }).
       *[other] { $kind ->
            [dash] le MPD dépasse le budget de lecture d'un manifeste (au plus { $text } octets de texte et { $segments } segments).
           *[hls] les playlists dépassent le budget de lecture d'un manifeste (au plus { $playlists } playlists, { $text } octets de texte et { $segments } segments).
        }
    }{ $fewer ->
        [yes] {" "}{ $kind ->
            [dash] Choisissez moins de Representations.
           *[hls] Choisissez moins de variantes.
        }
       *[no] {""}
    }
download-location-refused = Copie impossible : le chemin du dossier choisi { $cause ->
        [cut] contient « { $character } ». FFmpeg coupe le chemin à ce caractère : la copie serait illisible
        [ampersand] contient un « & » que FFmpeg lit autrement que le disque : la copie serait illisible
        [character] contient le caractère « { $character } », que FFmpeg lit autrement que le disque : la copie serait illisible
        [identifier] contient un identifiant de modèle DASH (un nom entre deux signes dollar), que FFmpeg remplace : la copie serait illisible
       *[dots] contient un dossier qui se lit « . » ou « .. » : la copie serait illisible
    }. Choisissez une autre destination.
download-done = Téléchargement terminé : { $path } ({ $bytes } octets).

# Lecture des playlists HLS (ma-hls)
hls-not-a-playlist = Ce texte n'est pas une playlist HLS : la première ligne n'est pas #EXTM3U.
hls-unknown-tag = Balise inconnue ignorée : { $tag }.
hls-malformed-attribute = Valeur mal formée : { $attribute } = { $value } ({ $tag }).
hls-missing-attribute = Élément obligatoire absent : { $attribute } ({ $tag }).
hls-version-too-low = { $feature } demande EXT-X-VERSION { $required } au moins ; la playlist déclare la version { $version }.
hls-extinf-over-target = Durée de segment { $duration } s au-delà de la durée cible ({ $target } s) une fois arrondie.
hls-live-playlist = Playlist en direct (sans EXT-X-ENDLIST, ou de type EVENT) : seuls les segments listés à la lecture sont analysés.
hls-encrypted = Contenu chiffré ({ $method }) : il n'est pas déchiffré. Clé : { $key_uri ->
    [none] non indiquée
   *[other] { $key_uri }
}{ $keyformat ->
    [none] {""}
   *[other] , KEYFORMAT { $keyformat }
}{ $drm ->
    [none] {""}
   *[other] {""} (DRM { $drm })
}.
hls-daterange-invalid = EXT-X-DATERANGE invalide ({ $id ->
    [none] sans ID
   *[other] ID { $id }
}) : { $reason ->
    [missing-id] ID absent
    [missing-start-date] START-DATE absent
    [end-before-start] END-DATE avant START-DATE
    [negative-planned-duration] PLANNED-DURATION négative
   *[negative-duration] DURATION négative
}.
hls-cue-unmatched = { $kind ->
    [scte35] SCTE35-OUT sans SCTE35-IN de même ID ({ $id })
   *[cue] EXT-X-CUE-OUT sans EXT-X-CUE-IN
} : coupure sans retour.
hls-group-missing = Groupe { $attribute } « { $group } » cité par la variante mais défini par aucun EXT-X-MEDIA de ce type.
hls-gap-segments = { $count } segment(s) déclaré(s) absent(s) par EXT-X-GAP : ni lus, ni contrôlés.
hls-invalid-uri = URI impossible à résoudre contre l'emplacement de la playlist : { $value }.
hls-mixed-playlist = Balises de playlist maître et de playlist média mêlées : lue comme une playlist maître.
hls-findings-capped = Message { $message } trop fréquent : { $omitted } occurrence(s) suivante(s) non gardée(s).
hls-too-many-entries = Playlist trop longue : { $omitted } { $kind ->
    [segments] segment(s)
    [dateranges] EXT-X-DATERANGE
    [cues] balise(s) EXT-X-CUE
    [variants] variante(s)
    [iframe-variants] variante(s) I-frame
    [renditions] rendu(s)
   *[session-keys] clé(s) de session
} écarté(s) au-delà de { $limit } ; les premiers restent analysés.

# Lecture ISO BMFF : arbre des boîtes (ma-bmff)
mp4-box-truncated = Boîte tronquée : { $size } octets annoncés, { $available } présents avant la fin du fichier ou du segment.
mp4-box-overflow = Boîte débordant de son parent ({ $parent }) ; la lecture reprend au parent.
mp4-box-size-invalid = Taille de boîte invalide ({ $size } octets, moins que son en-tête) ; la suite du parent n'est pas lue.
mp4-box-header-truncated = En-tête de boîte coupé par la fin du fichier ou du segment : { $needed } octets attendus, { $available } présents.
mp4-box-remnant = { $size } octet(s) en fin de boîte parente, trop peu pour une boîte ; ils ne sont pas lus.
mp4-box-limit = Limite de lecture atteinte ({ $kind ->
    [depth] profondeur
   *[boxes] nombre de boîtes
} : { $limit }) ; la suite de la branche n'est pas lue.
mp4-codec-unsupported = Piste vidéo { $track } au format { $format }, que l'analyseur ne lit pas : elle est listée sans images.
mp4-samples-beyond-file = Piste { $track } coupée : ses échantillons dépassent la fin du fichier à partir de l'échantillon { $sample } ({ $announced } annoncés) ; les échantillons qui précèdent restent lisibles.
mp4-samples-beyond-segment = Piste { $track } : { $count } échantillon(s) dépassent la fin de leur segment, plus court qu'annoncé ; ils sont écartés, la lecture reprend au segment suivant.
mp4-head-units-limit = Limite de l'analyseur atteinte sur la piste { $track } : plus de { $limit } unités avant la 1re tranche de l'échantillon { $sample } ; son type d'image reste inconnu.
mp4-param-sets-limit = Limite de l'analyseur atteinte sur la piste { $track } : { $limit } jeux de paramètres gardés ; les suivants ne sont pas gardés.
mp4-presentation-order = Piste { $track } : images réordonnées au-delà de la fenêtre de l'analyseur ({ $window } échantillons) ; à partir d'ici, l'ordre de présentation n'est plus celui des instants.
mp4-sample-entry-invalid = Piste { $track } : l'échantillon { $sample } cite l'entrée { $entry }, absente ou d'un autre codec ; ses images ne sont ni analysées ni décodées.
mp4-encrypted = Piste { $track } chiffrée (schéma { $scheme }, { $kid_known ->
    [0] sans KID par défaut
   *[other] KID par défaut { $kid }
}) ; { $known_systems ->
    [0] aucun système DRM reconnu dans les pssh
   *[other] systèmes DRM reconnus dans les pssh : { $systems }
}{ $unknown_systems ->
    [0] {""}
   *[other] , plus { $unknown_systems } système(s) inconnu(s)
}. Rien n'est déchiffré : { $part ->
    [part] la partie chiffrée de la piste n'est ni décodée, ni analysée en syntaxe, ni indexée ; ses images en clair restent lisibles
   *[all] la piste entière n'est ni décodée ni analysée en syntaxe, échantillons en clair compris ; une vidéo est indexée d'après ses tables seules (points d'accès d'après stss ; types d'image et GOP non lus)
}.
mp4-track-id-duplicate = Deux pistes portent l'identifiant { $track } : seule la première est lue, l'autre est écartée.
mp4-no-video = Aucune piste vidéo lue par l'analyseur : le fichier s'ouvre sans images ; ses { $tracks } autre(s) piste(s) sont listées avec leurs unités.
mp4-track-order = Piste { $track } : l'échantillon { $sample } recule dans le temps au-delà de la fenêtre de l'analyseur ({ $window } échantillons) ; des alignements donnés complets avant la fin de l'indexation ont pu l'omettre.
mp4-too-many-fragments = Limite de l'analyseur atteinte : la liste des fragments s'arrête à { $limit } fragments ; les fragments suivants sont indexés mais pas listés.
mp4-fragments-without-mvex = Fichier non conforme : { $fragments } fragment(s) (moof) sans déclaration de film fragmenté (mvex) dans le moov ; seuls les échantillons du moov sont lus, les fragments sont ignorés.
mp4-video-tracks-limit = Limite de l'analyseur atteinte : { $tracks } pistes vidéo ; { $limit } sont indexées image par image (en clair d'abord, puis chiffrées, dans l'ordre du fichier), les autres sont listées sans index d'images.
mp4-init-change-track = Nouvel init : { $reason ->
        [codec] la piste vidéo { $track } y change de codec ; ses images suivantes sont indexées dans le nouveau codec.
        [unsupported] la piste vidéo { $track } y passe à un codec que l'analyseur ne lit pas ; ses images suivantes ne sont pas indexées.
        [encrypted] la piste vidéo { $track }, en clair jusque-là, y est chiffrée ; ses images en clair restent lisibles, celles de la partie chiffrée ne sont pas indexées.
        [config] la piste { $track } y change de codec ; sa nouvelle configuration est appliquée.
        [new] la piste { $track } y apparaît sans être dans le film ; ses échantillons ne sont pas indexés.
        [entries] limite de l'analyseur atteinte, plus de { $limit } entrées d'échantillon pour la piste vidéo { $track } ; les images des entrées nouvelles ne sont pas lues.
       *[absent] la piste { $track } n'y est plus ; ses échantillons suivants ne sont pas indexés.
    }
mp4-events-capped = Limite de l'analyseur atteinte : plus de { $max } événements MP4 (emsg, emib) dans le fichier ; les suivants ne sont pas relevés.
mp4-events-unsettled = Limite de l'analyseur atteinte : plus de { $limit } événements MP4 attendent d'être situés par rapport aux images ; les plus anciens sont dits non placés sans attendre la fin de l'indexation, à tort s'ils tombent sur une image lue ensuite.
mp4-event-bytes-capped = Limite de l'analyseur atteinte : plus de { $limit } octets d'échantillons de pistes d'événements lus dans le fichier ; les échantillons suivants ne sont pas lus, leurs événements pas relevés.
mp4-event-sample-invalid = Piste d'événements { $track } : l'échantillon { $sample } est illisible (boîte autre que emib ou emeb, coupée, ou chaîne sans terminateur) ; ses événements ne sont pas relevés.
mp4-event-sample-too-large = Limite de l'analyseur atteinte : l'échantillon { $sample } de la piste d'événements { $track } fait { $size } octets, au-delà de { $limit } octets lus au plus ; ses événements ne sont pas relevés.
mp4-fragment-no-init = Fragment ouvert sans son segment d'initialisation : ses boîtes, ses fragments et ses événements sont lus, mais aucune image ne peut l'être sans lui (piste(s) { $tracks }). Désignez son segment d'initialisation pour voir les images.
mp4-init-incompatible = Segment d'initialisation refusé : { $reason ->
        [not-init] ce n'est pas un segment d'initialisation (un moov de film fragmenté en tête, sans échantillons à sa suite, est attendu).
        [unknown-track] la piste { $track } du fragment n'y est pas déclarée.
        [codec] le codec vidéo de la piste { $track } n'est pas pris en charge.
        [codec-mismatch] le codec qu'il déclare pour la piste { $track } ne correspond pas aux échantillons du fragment.
        [fragment-too-large] le fragment fait { $size } octets ; relu avec un init, un fragment est lu en entier, au plus { $limit } octets.
       *[unreadable] il n'a pas pu être lu (trop grand, coupé ou illisible).
    } Le fragment reste ouvert.
mp4-sample-limit = Limite de l'analyseur atteinte sur la piste { $track } : { $limit } échantillons lus sur { $announced } annoncés ; la suite n'est pas lue.
mp4-box-read-limit = Boîte trop grande pour être lue en entier ({ $size } octets) : seuls les { $limit } premiers octets sont exploités.
mp4-count-limit = Limite de l'analyseur atteinte ({ $kind ->
    [tracks] pistes
    [sample-entries] entrées d'échantillon
    [track-fragments] fragments de piste
    [child-boxes] boîtes filles d'un moof ou d'un traf
    [emsg] boîtes emsg
    [sidx] boîtes sidx
    [pssh] boîtes pssh
    [event-boxes] boîtes d'événement (emib)
    [chunks] morceaux comparés pour les recouvrements d'échantillons
    [sidx-references] références de sidx en attente de leurs fragments
    [emsg-events] événements emsg distincts comparés
   *[parameter-sets] jeux de paramètres
} : { $limit }) ; les suivants sont ignorés.

# Contrôles de conformité MP4 (ma-bmff, check_movie)
mp4-box-missing = Boîte obligatoire absente : { $kind } { $parent ->
    [top] au premier niveau du fichier
   *[other] dans { $parent }
}.
mp4-box-duplicate = Boîte { $kind } en double là où une seule est permise ({ $count } en trop) ; seule la première est lue.
mp4-box-version-unknown = Version { $version } inconnue pour la boîte { $kind } ; elle est lue comme la dernière version connue.
mp4-box-flags-unknown = Drapeaux inconnus pour la boîte { $kind } (valeur { $flags }) ; ils sont ignorés.
mp4-sample-count-mismatch = Piste { $track } : { $table } compte { $count } échantillon(s), { $expected } annoncé(s) par la table des tailles.
mp4-sample-out-of-file = Piste { $track } : l'échantillon { $sample } dépasse la fin du fichier ({ $count } échantillon(s) sur { $announced } annoncés).
mp4-sample-outside-mdat = Piste { $track } : l'échantillon { $sample } n'est pas (en entier) dans une boîte de données (mdat) ({ $count } en tout sur la piste).
mp4-sample-overlap = Piste { $track } : l'échantillon { $sample } recouvre l'échantillon { $other_sample } de la piste { $other_track } ({ $count } morceau(x) de la piste en recouvrement).
mp4-stss-out-of-range = Piste { $track } : la table des points d'accès (stss) cite l'échantillon { $sample }, hors des { $samples } échantillons de la piste ({ $count } entrée(s) hors bornes).
mp4-dts-not-increasing = Piste { $track } : l'instant de décodage de l'échantillon { $sample } n'est pas postérieur à celui du précédent (durée nulle dans stts ; { $count } en tout sur la piste).
mp4-negative-pts = Piste { $track } : l'échantillon { $sample } a un instant de présentation négatif (décalage de composition), sans liste d'édition qui le compense ({ $count } en tout sur la piste).
mp4-data-external = Piste { $track } : ses échantillons sont dans un autre fichier (référence de données externe, dref) ; leur emplacement n'est pas contrôlé.
mp4-elst-beyond-track = Piste { $track } : l'entrée { $entry } de la liste d'édition va au-delà de la fin du média de la piste.
mp4-elst-rate-unsupported = Piste { $track } : l'entrée { $entry } de la liste d'édition a une vitesse { $rate } ; elle est lue à vitesse 1.
mp4-elst-partial = Piste { $track } : liste d'édition prise en charge en partie ({ $entries ->
    [0] aucune entrée normale) ; seules les entrées vides en tête sont appliquées, le média est présenté depuis son début.
    [1] entrée vide après l'entrée normale) ; seule l'entrée normale est appliquée.
   *[other] { $entries } entrées normales) ; seule la première entrée normale est appliquée.
}

# Contrôles des fragments, CMAF et emsg (ma-bmff, FragmentChecker)
mp4-mfhd-not-increasing = Fragment { $fragment } : numéro de séquence (mfhd) { $sequence }, non supérieur à celui du fragment précédent ({ $previous }).
mp4-tfdt-gap = Fragment { $fragment }, piste { $track } : le temps de décodage de base (tfdt) vaut { $found }, alors que le fragment précédent de la piste finit à { $expected } : écart de { $delta } ticks (positif : trou, négatif : recouvrement), au-delà de la tolérance d'un tick.
mp4-trun-outside-mdat = Fragment { $fragment }, piste { $track } : { $count } échantillon(s) du trun ne sont pas en entier dans la boîte de données (mdat) qui suit le moof.
mp4-tfhd-unknown-track = Fragment { $fragment } : le tfhd cite la piste { $track }, absente du moov.
mp4-sidx-mismatch = Fragment { $fragment } : la référence { $reference } de l'index de segment (sidx) ne correspond pas aux fragments qu'elle couvre ({ $field ->
    [size] sa taille ne finit pas à la fin d'un fragment
    [duration] sa durée diffère de celle des échantillons de la piste
   *[sap] point d'accès annoncé, mais le 1er échantillon n'est pas synchrone
}).
mp4-cmaf-multiple-tracks = Fragment { $fragment } : { $count } fragments de piste (traf) ; CMAF n'en permet qu'un par fragment.
mp4-cmaf-multiple-fragments = Fragment { $fragment } : 2e fragment ou morceau (chunk) du même segment ; le segment CMAF est découpé en plusieurs fragments ou morceaux.
mp4-cmaf-not-sap = Fragment { $fragment }, piste { $track } : le segment ne commence pas par un échantillon synchrone (point d'accès), comme CMAF l'exige.
mp4-cmaf-tfdt-missing = Fragment { $fragment }, piste { $track } : temps de décodage de base (tfdt) absent, exigé par CMAF.
mp4-cmaf-init-has-samples = Piste { $track } : le segment d'initialisation CMAF porte { $count } échantillon(s) ; il ne doit en porter aucun.
mp4-cmaf-emsg-after-moof = Fragment { $fragment } : boîte emsg après le 1er moof du segment ; CMAF l'exige avant.
mp4-emsg-version-unknown = Fragment { $fragment } : boîte emsg de version { $version } inconnue ; ses champs ne sont pas lus.
mp4-emsg-scheme-empty = Fragment { $fragment } : boîte emsg sans schéma (scheme_id_uri vide).
mp4-emsg-timescale-zero = Fragment { $fragment } : boîte emsg de timescale nul ; son instant et sa durée n'ont pas d'unité.
mp4-emsg-misplaced = Fragment { $fragment } : boîte emsg après le 1er moof du segment ; elle doit le précéder (ISO/IEC 23009-1).
mp4-emsg-conflict = Fragment { $fragment } : boîte emsg de même schéma ({ $scheme }), valeur et identifiant ({ $id }) qu'une précédente, mais aux données différentes.

# Déclaré contre mesuré (ma-open, M8c) : ce que le MP4 déclare comparé à ce que le flux mesure
mp4-decl-sync-not-rap = Piste { $track } : { $field } déclare l'échantillon { $sample } synchrone ({ $declared }), mais le flux n'y a pas de point d'accès (image { $measured }, type de NAL { $nal_type }) ; { $count } échantillon(s) dans ce cas pour { $field } sur la période.
mp4-decl-rap-not-sync = Piste { $track } : l'échantillon { $sample } est un point d'accès du flux ({ $measured }), mais { $field } ne le déclare pas synchrone ({ $declared }) ; { $count } échantillon(s) dans ce cas pour { $field } sur la période.
mp4-decl-config-field = Piste { $track } : la configuration du codec déclare { $field } = { $declared }, le flux a { $measured }.
mp4-decl-param-set = Piste { $track } : le jeu de paramètres { $kind } { $id } de l'entrée d'échantillon diffère de celui du flux ({ $field } : déclaré { $declared }, mesuré { $measured }) ; { $count } occurrence(s).
mp4-decl-dims = Piste { $track } : dimension déclarée { $field } = { $declared }, le flux a { $measured }.
mp4-decl-pasp = Piste { $track } : rapport d'aspect des pixels déclaré (pasp, { $field }) { $declared }, le flux a { $measured }.
mp4-decl-colr = Piste { $track } : couleur déclarée (colr) { $field } = { $declared }, le flux a { $measured }.
mp4-decl-duration = Piste { $track } : durée déclarée par { $field } de { $declared } ms ({ $declared_ticks } ticks), celle des échantillons est de { $measured } ms ({ $measured_ticks } ticks, timescale { $timescale }).
mp4-decl-elst-not-on-sample = Piste { $track } : l'entrée { $entry } de la liste d'édition vidéo commence au temps média { $declared } ({ $field }, timescale de la piste), qui n'est l'instant de composition d'aucun échantillon ; l'échantillon le plus proche est composé à { $measured }.
mp4-decl-bitrate = Piste { $track } : débit déclaré { $field } ({ $source }) de { $declared } bit/s, débit mesuré de { $measured } bit/s, écart au-delà de { $tolerance_pct } %.
mp4-decl-frame-rate = Piste { $track } : le flux déclare une fréquence de { $declared } images par seconde ({ $field } du VUI ou de l'en-tête de séquence), les durées d'échantillons du MP4 (timescale ÷ durée) en donnent { $measured }.
mp4-decl-limit = Piste { $track } : limite du contrôle déclaré/mesuré atteinte { $kind ->
        [findings] ({ $limit } constats gardés ou en attente) ; certains de ses écarts entre déclaré et mesuré ne sont plus rendus.
        [edits] ({ $limit } entrées de liste d'édition) ; ses entrées suivantes ne sont plus comparées aux échantillons.
        [durations] ({ $limit } durées d'échantillon distinctes) ; sa durée d'image n'est plus connue, et ni ses durées déclarées ni sa liste d'édition ne sont plus jugées.
       *[flags] ({ $limit } plages de drapeaux en attente) ; les drapeaux synchrones de ses fragments suivants ne sont plus comparés au flux.
    }

## MPD MPEG-DASH (ma-dash)

dash-encoding-unsupported = Encodage du MPD non pris en charge (UTF-8, UTF-16 avec BOM ou ISO-8859-1 seulement).
dash-xml-malformed = XML mal formé : le MPD ne peut pas être lu.
dash-not-mpd = Pas un MPD : la racine est { $root }.
dash-doctype-refused = DOCTYPE refusé : un MPD ne déclare ni DTD ni entité.
dash-too-large = MPD refusé, borne dépassée : { $limit }.
dash-unknown-element = Élément inconnu gardé sans être lu : { $element }.
dash-malformed-attribute = Valeur mal formée : { $attribute } = { $value } ({ $reason ->
    [calendar] durée en années ou en mois
    [entity] entité inconnue
    [range] plage d'octets inversée
    [overflow] plage d'octets dont la fin dépasse 64 bits
    [missing] attribut obligatoire absent
    [unsafe_id] identifiant inutilisable dans un chemin, aucun segment
    [zero] valeur nulle, aucun segment
    [too_long] URL de plus de 16 Kio, ignorée
   *[syntax] syntaxe
}).
dash-findings-capped = Message { $message } trop fréquent : { $omitted } occurrence(s) suivante(s) non gardée(s).
dash-check-budget = Budget des contrôles de SegmentTimeline épuisé ({ $limit } entrées S) : timeline de { $skipped } Representation(s) non examinée(s).
dash-shown-uris-truncated = URI montrées des Representations au-delà de { $limit } octets en tout : { $truncated } URI tronquée(s).
dash-segment-info-conflict = Deux types d'adressage des segments au même niveau ({ $level }) : aucun segment.
dash-template-invalid = Modèle d'URL invalide : { $template } ; aucun segment.
dash-segment-count-capped = Plus de { $limit } segments : liste bornée.
dash-baseurl-alternate = BaseURL de remplacement non suivie : { $url }.
dash-missing-attribute = Attribut obligatoire absent : { $attribute }.
dash-attribute-ignored = Attribut non pris en charge, ignoré : { $attribute }. Le nombre ou les numéros des segments calculés peuvent être faux.
dash-duplicate-id = Identifiant répété : { $element }@id = { $id }.
dash-no-segment-info = Representation sans information de segment ni BaseURL : aucun segment.
dash-timeline-gap = Trou de { $ticks } unités ({ $ms } ms) dans la SegmentTimeline avant le segment { $segment }.
dash-timeline-overlap = Chevauchement de { $ticks } unités ({ $ms } ms) dans la SegmentTimeline avant le segment { $segment }.
dash-timeline-repeat-invalid = Répétition S@r invalide ({ $repeat }) ; la SegmentTimeline n'est pas lue au-delà.
dash-timeline-outside-period = Segment { $segment } hors de sa Period ({ $where ->
    [before_offset] avant presentationTimeOffset
   *[after_end] après la fin de la Period
}).
dash-segment-too-long = Segment { $segment } plus long que MPD@maxSegmentDuration.
dash-period-overlap = Period commençant { $ms } ms avant la fin de la précédente.
dash-period-gap = Trou de { $ms } ms avant cette Period.
dash-period-sum-mismatch = Somme des durées des Period ({ $sum_ms } ms) différente de mediaPresentationDuration ({ $total_ms } ms).
dash-period-empty = Period sans AdaptationSet.
dash-profile-violation = Profil { $profile } non suivi : { $rule ->
    [segment_base_index] SegmentBase avec indexRange attendu, un fichier par Representation
   *[segment_template] SegmentTemplate attendu
}.
dash-profile-unknown = Profil non reconnu : { $profile }.
dash-namespace-legacy = Ancien espace de noms du MPD accepté : { $namespace }.
dash-adaptationset-mixed = AdaptationSet hétérogène : { $what ->
    [content_type] types de contenu différents (ISO/IEC 23009-1)
    [container] conteneurs différents (ISO/IEC 23009-1)
   *[codec] familles de codec différentes (DASH-IF IOP)
}
dash-bandwidth-duplicate = Deux Representations de l'AdaptationSet ont le même débit déclaré.
dash-xlink-unresolved = Lien xlink non suivi : { $href }.
dash-live-mpd = MPD dynamique (direct), jamais relu : availabilityStartTime { $availability_start ->
        [none] absent
       *[other] { $availability_start }
    }, minimumUpdatePeriod { $minimum_update_period ->
        [none] absent
       *[other] { $minimum_update_period } ms
    }, timeShiftBufferDepth { $time_shift_buffer_depth ->
        [none] absent
       *[other] { $time_shift_buffer_depth } ms
    }.
dash-protected = Contenu protégé : { $scheme }{ $value ->
        [none] {""}
       *[other] {" "}({ $value })
    }, { $kid ->
        [none] sans default_KID
       *[other] default_KID { $kid }
    }, { $systems ->
        [none] aucun système DRM déclaré
       *[other] systèmes { $systems }
    }.
dash-event-id-conflict = Deux Event d'identifiant { $id } aux données ou instants différents.
dash-event-after-period = Event à { $ms } ms, après la fin de sa Period.
dash-inband-unused = InbandEventStream { $scheme } déclaré, mais aucun emsg de ce schéma dans la Representation analysée.
dash-emsg-undeclared = { $count } emsg du schéma { $scheme } sans InbandEventStream de ce schéma dans le MPD (DASH-IF IOP)
dash-inband-not-checked = InbandEventStream déclaré pour cette Representation en MPEG-TS, dont les emsg ne sont pas lus : cohérence non contrôlée.
dash-events-capped = Plus de { $max } Event dans le MPD : les suivants ne sont pas relevés.
dash-segment-duration-deviation = Segment { $segment } de { $ms } ms, à plus de 50 % des { $declared_ms } ms de @duration (DASH-IF IOP)
dash-representation-duration-mismatch = { $basis ->
    [end] Dernier segment décrit de la Representation fini à { $ms } ms, pour une Period close de { $period_ms } ms.
   *[total] Segments de la Representation d'une durée totale de { $ms } ms, pour une Period de { $period_ms } ms.
}
dash-segment-count-mismatch = Representation vidéo de { $count } segments, contre { $reference } pour la première de l'AdaptationSet, à durée égale.
dash-bitstream-switching-incompatible = bitstreamSwitching déclaré sur des profils de codec différents : { $codecs }, initialisations incompatibles (DASH-IF IOP)
dash-live-window = Fenêtre du direct calculée à { $now } : segments { $first } à { $last }.
dash-live-window-empty = Fenêtre du direct calculée à { $now } : { $reason ->
    [undated] availabilityStartTime absent, la fenêtre ne peut pas être calculée
   *[none] aucun segment disponible (Period pas encore commencée, déjà sortie de la fenêtre, ou horloge de la machine décalée)
}.
dash-index-range-invalid = Index sidx illisible (indexRange { $range ->
    [none] absent
   *[other] { $range }
}) : { $reason ->
    [not_sidx] la plage ne tombe pas sur une boîte sidx entière
    [not_found] aucune boîte sidx juste après le segment d'initialisation
    [timescale] sidx imbriqué d'un autre timescale, non pris en charge
    [empty] sidx sans aucune référence
    [too_deep] sidx imbriqués au-delà de la borne { $limit }
    [too_large] borne { $limit } dépassée
    [too_many_segments] plus de segments que la borne { $limit }
   *[malformed] références incohérentes
} ; aucun segment.
dash-sidx-empty-child = { $count } sidx imbriqué(s) sans aucune référence : leur durée n'a pas de segment.
dash-sidx-outside-period = { $count } segment(s) du sidx hors de la Period { $period } (presentationTimeOffset et durée) : non repris dans cette Period.
dash-sidx-straddles-period = { $count } segment(s) du sidx dépassent une limite de la Period { $period } : gardé(s) en entier ; leurs images peuvent aussi être comptées dans une Period voisine, s'il y en a une.
dash-sidx-references-too-many = L'ouverture de la Representation demande d'examiner { $count } références de sidx, toutes Period comprises, au-delà de la limite de { $limit } : elle n'est pas ouverte.
dash-period-no-segment = Aucun segment dans la Period { $period } pour la Representation analysée.
dash-index-unreachable = Index sidx non lu ({ $uri }) : { $error ->
        [status] le serveur a répondu par le statut HTTP { $status }
        [timeout] délai dépassé
        [certificate] certificat refusé
        [protocol] réponse invalide ou incomplète
        [too-large] fichier trop grand
        [cancelled] lecture annulée
        [refused] adresse refusée (un manifeste distant ne désigne pas de fichier local)
        [not-copied] pas dans la copie locale (rien n'est demandé au serveur)
        [not-copied-pending] pas encore reçu : la copie locale a été interrompue
        [not-copied-not-media] pas dans la copie locale : le serveur a donné un manifeste à la place d'un média
        [not-copied-unreadable] pas dans la copie locale : la playlist reçue est illisible
        [not-copied-place] pas dans la copie locale : son fichier n'a pas pu être écrit
        [not-copied-uncopiable] pas dans la copie locale : sa Representation ne peut pas être copiée
        [copy-altered] le fichier de la copie locale manque, est illisible ou a changé
       *[unreachable] serveur injoignable
    }.
dash-rep-not-copied = Representation { $online ->
        [yes] lue en ligne : ses segments ne sont ni copiés, ni contrôlés dans la copie locale
       *[no] non copiée : aucun de ses segments n'est dans la copie locale
    }.
dash-segment-empty = Segment { $segment } vide : le serveur répond, mais sans aucun octet.
dash-init-unreadable = Segment d'initialisation illisible : le serveur répond, mais ces octets ne sont pas l'en-tête d'un MP4 (boîte moov absente ou abîmée).
dash-segment-unreachable = Segment { $segment } injoignable : { $error ->
        [status] le serveur a répondu par le statut HTTP { $status }
        [timeout] délai dépassé
        [certificate] certificat refusé
        [protocol] réponse invalide ou incomplète
        [too-large] ressource trop grande
        [cancelled] sondage annulé
        [refused] adresse refusée (un manifeste distant ne désigne pas de fichier local)
        [not-copied] pas dans la copie locale (rien n'est demandé au serveur)
        [not-copied-pending] pas encore reçu : la copie locale a été interrompue
        [not-copied-not-media] pas dans la copie locale : le serveur a donné un manifeste à la place d'un média
        [not-copied-unreadable] pas dans la copie locale : la playlist reçue est illisible
        [not-copied-place] pas dans la copie locale : son fichier n'a pas pu être écrit
        [not-copied-uncopiable] pas dans la copie locale : sa Representation ne peut pas être copiée
        [copy-altered] le fichier de la copie locale manque, est illisible ou a changé
       *[unreachable] serveur injoignable
    }.
dash-init-unreachable = Segment d'initialisation injoignable : { $error ->
        [status] le serveur a répondu par le statut HTTP { $status }
        [timeout] délai dépassé
        [certificate] certificat refusé
        [protocol] réponse invalide ou incomplète
        [too-large] ressource trop grande
        [cancelled] sondage annulé
        [refused] adresse refusée (un manifeste distant ne désigne pas de fichier local)
        [not-copied] pas dans la copie locale (rien n'est demandé au serveur)
        [not-copied-pending] pas encore reçu : la copie locale a été interrompue
        [not-copied-not-media] pas dans la copie locale : le serveur a donné un manifeste à la place d'un média
        [not-copied-unreadable] pas dans la copie locale : la playlist reçue est illisible
        [not-copied-place] pas dans la copie locale : son fichier n'a pas pu être écrit
        [not-copied-uncopiable] pas dans la copie locale : sa Representation ne peut pas être copiée
        [copy-altered] le fichier de la copie locale manque, est illisible ou a changé
       *[unreachable] serveur injoignable
    }.
dash-bandwidth-exceeded = Débit déclaré trop faible (@bandwidth : { $declared } b/s) : le segment { $segment } arriverait trop tard avec un @minBufferTime de { $buffer_ms } ms ; il faudrait au moins { $needed } b/s.
dash-bandwidth-unchecked = @bandwidth non vérifié : { $reason ->
    [size] taille inconnue pour { $count } segment(s), à partir du segment { $segment } ; le calcul reprend après chacun
    [overflow] tailles ou instants hors des valeurs admises
   *[undeclared] @bandwidth, @minBufferTime ou durée absents
}.
dash-bandwidth-measured = Débit moyen mesuré : { $measured } b/s{ $declared ->
    [0] {""}
   *[other] {" "}(@bandwidth : { $declared } b/s)
}.
dash-index-not-kept = Limite de l'analyseur atteinte : l'index sidx a été lu, mais n'est pas gardé (au plus { $limit } octets d'index par session) ; il sera relu à l'ouverture de la Representation.
dash-reconstructed = Segments hors de la fenêtre du MPD, trouvés par sondage du serveur : { $before } avant et { $after } après.
dash-reconstructed-cut = Table de la Representation presque pleine (au plus { $segments } segments et { $bytes } octets d'adresses) : { $kept } segments hors de la fenêtre du direct gardés, les plus proches d'elle, et { $left_out } écartés.
dash-reconstruct-not-template = Direct en { $addressing } : seul un SegmentTemplate permet de chercher les segments hors de la fenêtre du MPD.
dash-reconstruct-variable-duration = La durée des segments (S@d) change dans la SegmentTimeline : les adresses en Time hors de la fenêtre ne se calculent pas, ces segments ne sont pas cherchés.
dash-reconstruct-no-pattern = Le modèle d'adresse ne varie pas par un seul Number ou Time, ou ses valeurs sont hors bornes : les segments hors de la fenêtre du MPD ne sont pas cherchés.
dash-live-edge-missing = Segments absents du serveur, ou encore vides, au bord de la fenêtre du direct : { $before ->
    [0] aucun au début
   *[other] { $before } au début, à partir du segment { $before_number } ({ $before_uri }), que le serveur a pu retirer depuis l'heure de la fenêtre
} ; { $after ->
    [0] aucun à la fin
   *[other] { $after } à la fin, à partir du segment { $after_number } ({ $after_uri }), peut-être pas encore publiés ou horloge de la machine en avance
}.
dash-control-capped = Limite de l'analyseur atteinte : { $what ->
    [reconstruct] segments hors de la fenêtre du direct non cherchés, ou en partie seulement, pour { $skipped } Representation(s) (budget de { $limit } sondages pour tout le MPD, où comptent aussi les Period parcourues et les adresses longues)
    [reconstruct_side] { $limit } segments cherchés d'un côté de la fenêtre du direct pour { $skipped } Representation(s) ; le serveur peut en garder d'autres
    [reconstruct_table] recherche des segments hors de la fenêtre du direct arrêtée ou non faite pour { $skipped } Representation(s), leur table étant pleine (au plus { $limit } segments, ceux du MPD d'abord) ; le serveur en garde peut-être d'autres
    [references] plus de { $limit } références de sidx à comparer aux Period ; débit et durées non contrôlés pour { $skipped } Representation(s)
    [heads] têtes de segments non lues pour { $skipped } Representation(s) (plus de { $limit } segments à lire, index non gardé, ou serveur sans lecture partielle) ; leur alignement et leurs points d'accès ne sont pas contrôlés
    [head_bytes] 1re image non lue dans les { $limit } premiers octets d'un segment au moins, pour { $skipped } Representation(s) ; le point d'accès de ces segments, et leur alignement si aucun horodatage n'a été lu, ne sont pas contrôlés
    [inits] segment d'initialisation de plus de { $limit } octets pour { $skipped } Representation(s) ; valeurs déclarées et protection non contrôlées
   *[segments] plus de { $limit } segments à sonder ; ceux de { $skipped } Representation(s) ne le sont pas
}.
dash-segment-misaligned = Défaut d'alignement des segments : le segment { $segment } commence à { $offset_ms } ms de celui de la variante de base { $base }{ $declared ->
    [true] {" "}d'après les instants déclarés
   *[false] {""}
}{ $count ->
    [1] {""}
   *[other] {" "}({ $steady ->
        [false] jusqu'à { $worst_ms } ms d'écart
       *[true] même écart
    } sur { $count } segments de suite)
}.
dash-segment-not-sap = Le segment { $segment } commence par { $measured ->
    [0] une image qui n'est pas un point d'accès
   *[other] un point d'accès de type { $measured }
}, alors que le type { $declared } est annoncé{ $count ->
    [1] {""}
   *[other] {" "}({ $count } segments dans ce cas)
}.
dash-codecs-mismatch = @codecs déclaré « { $declared } », mais le 1er segment montre { $codec }{ $profile ->
    [0] {""}
   *[other] {" "}(profil { $profile }, niveau { $level })
}.
dash-resolution-mismatch = Taille déclarée { $declared }, mais le 1er segment montre { $measured }.
dash-framerate-mismatch = @frameRate déclaré { $declared }, mais le 1er segment montre { $measured } images par seconde.
dash-sar-mismatch = @sar déclaré { $declared }, mais le 1er segment montre { $measured }.
dash-mime-mismatch = @mimeType déclaré { $declared }, mais le 1er segment est en { $measured ->
    [mp2t] MPEG-2 TS
    [mp4] MP4
   *[other] { $measured }
}.
dash-kid-mismatch = default_KID déclaré { $declared }, mais le segment d'initialisation a { $measured }.
dash-protection-mismatch = { $declared ->
    [true] ContentProtection déclaré, mais aucune piste du segment d'initialisation n'est chiffrée
   *[false] Piste chiffrée dans le segment d'initialisation, sans ContentProtection déclaré
}.
dash-period-no-match = Aucune Representation analysable de la Period { $period } ne prolonge celle de la Period précédente : l'analyse s'arrête à la fin de celle-ci.
dash-segment-uris-too-large = Les adresses des segments dépassent { $limit } octets en tout : la Representation n'est pas ouverte.
dash-element-misplaced = Élément { $element } sous { $parent } : niveau où il n'est pas lu, ignoré.
dash-essential-property = EssentialProperty déclaré : { $scheme }{ $value ->
        [none] {""}
       *[other] {" "}({ $value })
    } ; un lecteur qui ne comprend pas ce schéma ignore l'élément qui le porte.

# Conformité vidéo (ma-conform)
vid-pass-au-skipped = Contrôle vidéo : { $count ->
    [one] { $count } image n'a pas été contrôlée en entier, car elle est illisible ou trop grande (image { $first }, ordre de décodage, à partir de 0)
   *[other] { $count } images n'ont pas été contrôlées en entier, car elles sont illisibles ou trop grandes (la première : image { $first }, ordre de décodage, à partir de 0)
}.
vid-pass-before-access = Contrôle vidéo : { $count ->
    [one] { $count } image n'a pas été jugée (image { $first }, ordre de décodage, à partir de 0)
   *[other] { $count } images n'ont pas été jugées (la première : image { $first }, ordre de décodage, à partir de 0)
}. { $access ->
    [none] Des paramètres (SPS, PPS) manquent, et aucun point d'accès n'a été lu dans le fichier : la vidéo ne peut pas être jugée. Si le flux en contient, une capture plus longue permettra de la juger
    [before_pmt] Des paramètres (SPS, PPS) manquent avant le premier point d'accès lu : la vidéo commence avant la table (PMT) qui la déclare, et ce qui précède cette table n'a pas été lu
    [lost] Des paramètres (SPS, PPS) manquent avant le premier point d'accès lu : des paquets ont été perdus depuis le début du fichier, et ont pu les emporter
   *[later] Avant le premier point d'accès, des paramètres (SPS, PPS) manquent : c'est normal pour une capture prise en cours de diffusion
}.
vid-pass-au-cut = Contrôle vidéo : { $count ->
    [one] { $count } image contient plus de { $limit } unités (image { $first }, ordre de décodage, à partir de 0). Seules les { $limit } premières ont été contrôlées
   *[other] { $count } images contiennent plus de { $limit } unités (la première : image { $first }, ordre de décodage, à partir de 0). Seules les { $limit } premières de chacune ont été contrôlées
}.
vid-pass-sequences-cut = Contrôle vidéo : les paramètres de la vidéo changent au moins { $limit } fois. Les images à partir de l'image { $first } (ordre de décodage, à partir de 0) n'ont pas été contrôlées.
vid-pass-encrypted = Contrôle vidéo : la piste { $track } est chiffrée. Ses images ne sont ni lues ni contrôlées.
vid-pass-segments-unreachable = Contrôle vidéo incomplet : { $count ->
    [one] { $count } image (image { $first }, ordre de décodage, à partir de 0) n'a pas été contrôlée
   *[other] { $count } images (la première : image { $first }, ordre de décodage, à partir de 0) n'ont pas été contrôlées
}, car { $segments ->
    [one] le segment { $number } ne peut plus être lu
   *[other] { $segments } segments ne peuvent plus être lus (le premier : segment { $number })
} : { $error ->
    [status] le serveur a répondu par le statut HTTP { $status }
    [timeout] délai dépassé
    [protocol] réponse invalide ou incomplète
    [too-large] segment trop grand
    [not-copied] pas dans la copie locale
    [not-copied-pending] pas encore reçu : la copie locale a été interrompue
    [not-copied-not-media] pas dans la copie locale : le serveur a donné un manifeste à la place d'un média
    [not-copied-unreadable] pas dans la copie locale : la playlist reçue est illisible
    [not-copied-place] pas dans la copie locale : son fichier n'a pas pu être écrit
    [not-copied-uncopiable] pas dans la copie locale : sa Representation ne peut pas être copiée
    [copy-altered] le fichier de la copie locale manque, est illisible ou a changé
   *[unreachable] serveur injoignable
}.{ $advice ->
    [server] {" "}Relancez le contrôle quand le serveur répond de nouveau.
    [complete] {" "}Complétez la copie, puis relancez le contrôle.
    [remake] {" "}Relancez la même copie pour la réparer, puis relancez le contrôle.
   *[none] {""}
}
vid-order-aud = { $reason ->
    [repeat] Deuxième AUD dans la même access unit (unité n° { $rank })
    [inside] AUD (unité n° { $rank }) suivie d'une slice qui n'est pas la 1re de son image : soit l'AUD coupe cette image en deux, soit le début de l'image manque
   *[late] AUD en position { $rank } dans l'access unit : { $unit } la précède
}. Une access unit n'a qu'une AUD, en première position ({ $clause }).
vid-order-incomplete-au = La 1re slice de l'image a first_mb_in_slice = { $first_mb } au lieu de 0 : { $unit ->
    [none] le début de l'image manque dans le flux
   *[other] soit l'unité { $unit } placée avant elle coupe une image en deux, soit le début de l'image manque
} ({ $clause }).
vid-order-param-unavailable = La slice (unité n° { $rank }, { $unit }) dépend du { $set } n° { $id }, qu'aucune unité lisible n'a apporté avant elle : l'image n'est pas décodable ({ $clause }).
vid-order-buffering-period = SEI buffering_period en { $message ->
    [1] 1er message
   *[other] { $message }e message
} de { $sei ->
    [1] la 1re SEI
   *[other] la { $sei }e SEI
} de l'access unit : elle doit être le 1er message de la 1re SEI ({ $clause }).
vid-order-prefix-late = Unité { $unit } (n° { $rank }) après la dernière slice de l'image : elle doit la précéder, ou ouvrir l'access unit suivante ({ $clause }).
vid-order-suffix-early = Unité { $unit } (n° { $rank }) avant la 1re slice de l'image : elle doit la suivre ({ $clause }).
vid-order-end = Unité { $unit } (n° { $rank }) après { $end ->
    [stream] l'unité de fin de flux, qui doit être la dernière de l'access unit
   *[sequence] l'unité de fin de séquence, qui doit suivre toute l'image
} ({ $clause }).
vid-order-mpeg2-extension = { $missing ->
    [sequence_extension] L'en-tête de séquence
   *[picture_coding_extension] L'en-tête d'image
} n'est pas suivi de { $missing }, obligatoire juste après lui en MPEG-2 : l'unité n° { $rank } est { $unit } ({ $clause }).
vid-order-mpeg2-sequence = { $reason ->
    [gop_first] En-tête de GOP placé avant l'en-tête de séquence de la même image : il doit le suivre
    [after_end] Image après sequence_end_code, sans nouvel en-tête de séquence : le flux est terminé à cet endroit
    [b_picture] La 1re image qui suit un en-tête de séquence est de type B : elle doit être de type I ou P
   *[second_field] En-tête de séquence répété entre les deux trames d'une même image
} ({ $clause }).
vid-profile-tool = Profil { $profile } : { $tool ->
    [cabac] codage entropique CABAC, interdit : seul CAVLC est admis
    [transform_8x8] transformée 8 × 8 activée, interdite
    [b_slices] slices B, interdites
    [sp_si_slices] slices SP ou SI, interdites
    [data_partitioning] slices partitionnées (NAL 2 à 4), interdites
    [interlace] codage entrelacé permis par le SPS (frame_mbs_only_flag = 0), interdit
    [chroma] chrominance { $value }, au-delà de { $limit }
    [monochrome] image monochrome (4:0:0), alors que seul le 4:2:0 est admis
    [bit_depth] { $value } bits par échantillon, au-delà de { $limit }
    [slice_groups] { $value } groupes de slices, au-delà de { $limit }
    [redundant_pictures] images redondantes annoncées par le PPS (redundant_pic_cnt_present_flag = 1), interdites
    [weighted_prediction] prédiction pondérée, interdite
    [reference_frames] { $value } images de référence déclarées, alors que chaque image doit être une IDR sans référence
    [reordering] réordonnancement déclaré de { $value } images, alors que chaque image doit être une IDR
    [dpb_size] tampon d'images décodées de taille { $value }, au-delà de { $limit }
    [non_idr_pictures] image non IDR, alors que toutes doivent être des IDR (profil Intra)
    [non_irap_pictures] image non IRAP, alors que toutes doivent être des IRAP (profil Intra)
    [separate_planes] plans de couleur codés séparément (separate_colour_plane_flag = 1), interdits
    [several_pictures] plus d'une image, alors que le flux doit n'en contenir qu'une
    [tiles_and_wavefronts] tuiles et traitement en vagues (WPP) activés ensemble, combinaison interdite
    [tile_width] colonne de tuiles large de { $value } échantillons, sous le minimum de { $limit }
    [tile_height] rangée de tuiles haute de { $value } échantillons, sous le minimum de { $limit }
    [chroma_qp_offset_list] liste de décalages de QP de chrominance (chroma_qp_offset_list_enabled_flag = 1), interdite
    [field_pictures] trames codées séparément (field_seq_flag = 1)
    [b_pictures] images B, interdites
    [intra_dc_precision] précision des coefficients DC intra de { $value } bits, au-delà de { $limit }
    [frame_rate_extension] frame_rate_extension_n/d = { $value }, alors que les deux champs doivent valoir 0
    [aspect_ratio] rapport d'affichage 2,21:1 (aspect_ratio_information = 4), qu'aucun profil n'admet
    [repeat_first_field] repeat_first_field = 1, interdit à cette cadence
    [scalable_extension] extension d'échelonnabilité, interdite
   *[other] outil interdit { $tool }
} ({ $clause }).
vid-profile-constraint = { $tool ->
    [flag_one] { $flag } vaut 1, alors que le niveau { $claim } lui impose de valoir 0 : le tier High n'existe qu'à partir du niveau 4
    [flag_zero] { $flag } vaut 0, alors que le profil { $claim } lui impose de valoir 1
   *[other] { $flag } = 1 annonce { $claim ->
        [frames] un flux sans trame codée séparément
        [no_b] un flux sans slice B
       *[other] le respect du profil { $claim }
    }, ce que le flux contredit : { $tool ->
        [high_syntax] chroma_format_idc est dans le SPS, comme dans tout profil High, ce que le profil { $claim } interdit
        [cabac] codage entropique CABAC, interdit : seul CAVLC est admis
        [transform_8x8] transformée 8 × 8 activée, interdite
        [b_slices] slices B, interdites
        [sp_si_slices] slices SP ou SI, interdites
        [data_partitioning] slices partitionnées (NAL 2 à 4), interdites
        [interlace] codage entrelacé permis par le SPS (frame_mbs_only_flag = 0), interdit
        [chroma] chrominance { $value }, au-delà de { $limit }
        [monochrome] image monochrome (4:0:0), alors que seul le 4:2:0 est admis
        [bit_depth] { $value } bits par échantillon, au-delà de { $limit }
        [slice_groups] { $value } groupes de slices, au-delà de { $limit }
        [redundant_pictures] images redondantes annoncées par le PPS (redundant_pic_cnt_present_flag = 1), interdites
        [weighted_prediction] prédiction pondérée, interdite
        [reference_frames] { $value } images de référence déclarées, alors que chaque image doit être une IDR sans référence
        [reordering] réordonnancement déclaré de { $value } images, alors que chaque image doit être une IDR
        [dpb_size] tampon d'images décodées de taille { $value }, au-delà de { $limit }
        [non_idr_pictures] image non IDR, alors que toutes doivent être des IDR (profil Intra)
        [non_irap_pictures] image non IRAP, alors que toutes doivent être des IRAP (profil Intra)
        [separate_planes] plans de couleur codés séparément (separate_colour_plane_flag = 1), interdits
        [several_pictures] plus d'une image, alors que le flux doit n'en contenir qu'une
        [tiles_and_wavefronts] tuiles et traitement en vagues (WPP) activés ensemble, combinaison interdite
        [tile_width] colonne de tuiles large de { $value } échantillons, sous le minimum de { $limit }
        [tile_height] rangée de tuiles haute de { $value } échantillons, sous le minimum de { $limit }
        [chroma_qp_offset_list] liste de décalages de QP de chrominance (chroma_qp_offset_list_enabled_flag = 1), interdite
        [field_pictures] trames codées séparément (field_seq_flag = 1)
       *[other] outil interdit { $tool }
    }
} ({ $clause }).
vid-profile-unjudged = { $reason ->
    [scope] Profil { $profile } : non pris en charge par le contrôle de conformité. Les outils et les limites de ce profil ne sont pas vérifiés
    [combination] Profil { $profile } : les drapeaux de contrainte du SPS ne désignent aucun profil de la table A.2 de H.265. Aucun outil ni aucune limite ne peut être vérifié
    [space] { $profile } : valeur réservée, qui rend le profil déclaré ininterprétable. Aucun outil ni aucune limite n'est vérifié
    [level] Niveau 8.5 déclaré (profil { $profile }) : la norme n'y fixe aucune limite. Taille, débit et tampon ne sont pas vérifiés
    [dvb] { $profile } : format de diffusion que le contrôle DVB ne couvre pas encore. Taille, cadence, niveau et couleur ne sont pas vérifiés pour DVB
    [mpeg1] Flux MPEG-1 (aucune sequence_extension) : sans profil ni niveau MPEG-2, sa conformité n'est pas vérifiée
    [level_unknown] { $profile } : la norme ne définit pas ce niveau pour ce profil. Taille, cadence, débit et tampon ne sont pas vérifiés
   *[unknown] { $profile } : valeur réservée ou inconnue. Aucun outil ni aucune limite n'est vérifié
}.
vid-level-size = Niveau { $level } : { $size ->
    [declared] taille déclarée
   *[coded] taille codée
} de { $width } × { $height }, { $what ->
    [width] largeur au-delà de { $limit }
    [height] hauteur au-delà de { $limit }
    [height_not_25] hauteur au-delà de { $limit } lignes, admise à 25 images/s seulement
    [macroblocks] soit { $value } macroblocs, au-delà de { $limit }
   *[samples] soit { $value } échantillons de luminance, au-delà de { $limit }
} ({ $clause }).
vid-level-rate = Niveau { $level } : { $source ->
    [measured] cadence de { $rate },{ $frac } images/s, mesurée sur les temps de décodage
   *[declared] cadence déclarée de { $rate } images/s
}, { $what ->
    [frame_rate] au-delà de { $limit } images/s
    [macroblocks] soit { $value } macroblocs/s pour cette taille d'image, au-delà de { $limit }
   *[samples] soit { $value } échantillons de luminance/s pour cette taille d'image, au-delà de { $limit }
} ({ $clause }).
vid-level-dpb = Niveau { $level } : { $field ->
    [max_num_ref_frames] { $value } images de référence déclarées ({ $field })
    [sps_max_dec_pic_buffering_minus1] tampon d'images décodées (DPB) de { $value } images, déclaré par { $field } + 1
   *[max_dec_frame_buffering] tampon d'images décodées (DPB) de { $value } images, déclaré par { $field }
}, au-delà de { $limit } pour cette taille d'image ({ $clause }).
vid-level-hrd-rate = Débit déclaré ({ $hrd ->
    [VBV] bit_rate
   *[other] HRD { $hrd }
}) de { $value } bit/s, au-delà de { $limit } bit/s, maximum { $hrd ->
    [VBV] du niveau
   *[other] { $hrd } du niveau
} { $level }{ $tier ->
    [none] { "" }
   *[other] , tier { $tier },
}{ $hrd ->
    [VBV] { "" }
   *[other] { " " }en profil { $profile }
} ({ $clause }).
vid-level-hrd-cpb = Taille de tampon déclarée ({ $hrd ->
    [VBV] VBV
   *[other] CPB, HRD { $hrd }
}) de { $value } bits, au-delà de { $limit } bits, maximum { $hrd ->
    [VBV] du niveau
   *[other] { $hrd } du niveau
} { $level }{ $tier ->
    [none] { "" }
   *[other] , tier { $tier },
}{ $hrd ->
    [VBV] { "" }
   *[other] { " " }en profil { $profile }
} ({ $clause }).
vid-level-mv = Le SPS annonce des vecteurs de mouvement verticaux jusqu'à { $value } échantillons (log2_max_mv_length_vertical), alors que le niveau { $level } les limite à { $limit }. Ce n'est qu'un majorant : le flux reste conforme si ses vecteurs réels, non mesurés ici, tiennent dans le niveau ({ $clause }).
vid-level-coding = Niveau { $level } : { $field ->
    [direct_8x8_inference_flag] direct_8x8_inference_flag vaut 0, alors que ce niveau exige 1 : le mode direct doit y prendre ses vecteurs par bloc de 8 × 8
   *[frame_mbs_only_flag] codage entrelacé permis par le SPS (frame_mbs_only_flag vaut 0), alors que ce niveau n'admet que des images entières
} ({ $clause }).
vid-level-tiles = Niveau { $level } : { $value } { $what ->
    [rows] rangées
   *[columns] colonnes
} de tuiles, au-delà de { $limit } ({ $clause }).
vid-level-slices = Niveau { $level } : { $value } segments de slice dans l'image, au-delà de { $limit } ({ $clause }).
vid-level-ctb = Niveau { $level } : blocs CTB de { $value } × { $value }, alors que seuls 32 × 32 et 64 × 64 sont admis dès le niveau 5 ({ $clause }).
vid-level-measured-rate = Débit mesuré de { $value } bit/s sur une seconde, toutes unités comprises, au-delà de { $limit } bit/s, maximum { $hrd ->
    [VBV] du niveau
   *[other] { $hrd } du niveau
} { $level }{ $tier ->
    [none] { "" }
   *[other] , tier { $tier },
}{ $hrd ->
    [VBV] { "" }
   *[other] { " " }en profil { $profile }
}. Cette seconde finit { $clock ->
    [rate] à { $ms } ms du début de la séquence, d'après la cadence déclarée (flux sans horodatage)
   *[dts] au DTS { $ms } ms
}. C'est une mesure, pas le débit déclaré : le tampon du décodeur peut absorber une pointe, elle ne prouve pas à elle seule un écart à la norme ({ $clause }).
vid-output-idr-poc = Image IDR de POC { $poc } : le POC d'une IDR doit être 0, l'ordre d'affichage repart d'elle ({ $clause }).
vid-output-duplicate-poc = POC { $poc } déjà porté par l'image { $other } (ordre de décodage, à partir de 0) de la même séquence : l'ordre d'affichage des deux images est indéterminé ({ $clause }).
vid-output-reorder = { $value ->
    [1] 1 image décodée avant celle-ci s'affiche
   *[other] { $value } images décodées avant celle-ci s'affichent
} après elle, alors que { $field } en annonce { $limit } au plus : un décodeur qui s'y fie peut afficher les images dans le désordre ({ $clause }).
vid-output-pts-order = L'ordre des PTS contredit l'ordre d'affichage du flux vidéo : cette image a le POC { $poc } et le PTS { $pts }, l'image { $other } (ordre de décodage, à partir de 0) a le POC { $other_poc } et le PTS { $other_pts } (PTS en 90 kHz). Le POC le plus petit doit s'afficher en premier ({ $clause }).
vid-output-mpeg2-temporal-reference = temporal_reference = { $value } au lieu de { $expected } : { $after ->
    [gop] la 1re image affichée après un en-tête de GOP doit porter 0
   *[picture] il doit avancer de 1 depuis l'image affichée juste avant, l'image { $other } (ordre de décodage, à partir de 0). Une image manque, est en trop, ou est mal numérotée
} ({ $clause }).
vid-hdr-fall-over-cll = MaxFALL ({ $fall } cd/m²) dépasse MaxCLL ({ $cll } cd/m²) : la luminosité moyenne d'une image ne peut pas dépasser celle de son pixel le plus lumineux. Ces deux maximums annoncés se contredisent, ou sont inversés ({ $clause }).
vid-hdr-primaries = Transfert { $transfer } { $primaries ->
    [none] sans primaires déclarées
    [2] avec des primaires non spécifiées (colour_primaries = 2)
   *[other] avec des primaires autres que BT.2020 (colour_primaries = { $primaries })
} : { $clause } ne définit { $transfer } qu'avec les primaires BT.2020 (colour_primaries = 9). Un écran peut afficher des couleurs fausses.
vid-hdr-10plus-without-pq = Métadonnées HDR10+ ({ $clause }) dans un flux { $transfer ->
    [none] dont le transfert n'est pas déclaré
    [2] dont le transfert n'est pas spécifié (transfer_characteristics = 2)
   *[other] qui n'est pas déclaré en PQ (transfer_characteristics = { $transfer })
} : HDR10+ s'emploie avec le transfert PQ (transfer_characteristics = 16). Un lecteur peut ignorer ces métadonnées.
vid-hdr-dovi-signalling = { $reason ->
    [no_rpu] Dolby Vision déclaré par le conteneur (profil { $profile }, avec métadonnées dynamiques), mais aucune image lue de la séquence ne porte ces métadonnées (RPU, unité NAL { $nal })
   *[unsignalled] Unité NAL { $nal } dans le flux, d'ordinaire réservée à Dolby Vision, mais { $container ->
        [ts] aucun descripteur Dolby Vision n'a été reconnu dans la PMT
       *[mp4] la piste n'a pas de configuration Dolby Vision (boîte dvcC ou dvvC)
    } : si c'est bien du Dolby Vision, un lecteur ne le saura pas
}.
vid-hdr-cll-over-mastering = MaxCLL ({ $cll } cd/m²) dépasse la luminance maximale de l'écran de mastering ({ $luminance } cd/m²) : c'est permis, mais des pixels sont plus lumineux que ce que cet écran a pu montrer lors de l'étalonnage ({ $clause }).
vid-hdr-pq-without-metadata = Vidéo PQ sans métadonnées HDR statiques : { $reason ->
    [zero] ni écran de mastering, ni niveau de lumière (les valeurs présentes signifient toutes « non indiqué »)
   *[absent] ni écran de mastering, ni niveaux de lumière du contenu
}. C'est permis : l'écran adapte l'image sans connaître la luminosité du contenu ({ $clause }).
vid-sys-aud = Image sans délimiteur d'access unit (AUD) : dans un TS, chaque access unit doit commencer par le sien. Sans lui, un décodeur ou un multiplexeur peut mal séparer les images ({ $clause }).
vid-sys-descriptor = Descripteur vidéo de la PMT, { $field ->
    [profile_idc] profil { $declared } annoncé, mais la vidéo est au profil { $found }, qui n'y est pas inclus
    [level_idc] niveau { $declared } annoncé, mais la vidéo demande le niveau { $found }
    [tier_flag] tier { $declared } annoncé, mais la vidéo est au tier { $found }
    [source_scan] balayage { $declared ->
        [interlaced] entrelacé
       *[progressive] progressif
    } annoncé, mais le SPS déclare un balayage { $found ->
        [interlaced] entrelacé
       *[progressive] progressif
    }
    [frame_only_constraint_flag] frame_only_constraint_flag = 1 (images entières seulement), mais chaque image codée est une trame
    [HDR_WCG_idc] HDR_WCG_idc = { $declared } (sans HDR), mais la vidéo est en { $found }
   *[other] { $field } = { $declared }, mais la vidéo déclare { $found }
}. Un récepteur qui se fie à la PMT peut accepter une vidéo qu'il ne sait pas décoder, ou mal l'afficher ({ $clause }).
vid-dvb-rap-interval = { $reason ->
    [between] { $ms } ms entre deux points d'accès (depuis l'image { $other }, ordre de décodage, à partir de 0)
    [start] { $ms } ms avant le premier point d'accès (depuis l'image { $other }, ordre de décodage, à partir de 0)
    [end] { $ms } ms sans nouveau point d'accès (depuis l'image { $other }, ordre de décodage, à partir de 0)
   *[none] Aucun point d'accès en { $ms } ms (depuis l'image { $other }, ordre de décodage, à partir de 0)
} : DVB en exige un toutes les { $limit } ms au plus. Un récepteur qui change de chaîne attend jusque-là sa première image ({ $clause }, { $edition }).
vid-dvb-rap-mean = Points d'accès espacés de { $ms } ms en moyenne (sur { $intervals } intervalles) : DVB recommande { $limit } ms au plus, pour un changement de chaîne rapide ({ $clause }, { $edition }).
vid-dvb-mpeg2-rap = { $reason ->
    [between] { $ms } ms entre deux en-têtes de séquence suivis d'une image I (depuis l'image { $other }, ordre de décodage, à partir de 0)
    [start] { $ms } ms avant le premier en-tête de séquence suivi d'une image I (depuis l'image { $other }, ordre de décodage, à partir de 0)
    [end] { $ms } ms sans nouvel en-tête de séquence suivi d'une image I (depuis l'image { $other }, ordre de décodage, à partir de 0)
   *[none] Aucun en-tête de séquence suivi d'une image I en { $ms } ms (depuis l'image { $other }, ordre de décodage, à partir de 0)
} : DVB en recommande un toutes les { $limit } ms au moins, pour un changement de chaîne rapide ({ $clause }, { $edition }).
vid-dvb-rap-indicator = Point d'accès dont le paquet TS a random_access_indicator = 0 : DVB { $codec ->
    [mpeg2] recommande
   *[other] exige
} qu'il vaille 1. Un récepteur ou un multiplexeur qui s'y fie ne voit pas ce point ({ $clause }, { $edition }).
vid-dvb-rap-params = Le TS annonce un point d'accès (random_access_indicator = 1), mais { $missing ->
    [VPS] le VPS
    [SPS] le SPS
   *[PPS] le PPS
} manque avant l'image : un récepteur qui commence ici ne peut pas la décoder ({ $clause }, { $edition }).
vid-dvb-format = Format hors des profils de diffusion DVB, le plus proche étant { $nearest } : { $field ->
    [profile] profil { $found }, admis : { $expected }
    [constraints] { $found }, attendu : { $expected }
    [level] niveau { $found }, admis : { $expected }
    [tier] tier { $found }, attendu : { $expected }
    [bit_depth] { $found } bits par échantillon, admis : { $expected }
    [size] taille { $found }, admises en plein écran : { $expected }. Une autre taille n'est permise que pour une image affichée plus petite que l'écran, ce que le flux ne dit pas
    [size_max] taille { $found }, au-delà du maximum admis : { $expected }
    [frame_rate] { $found ->
        [none] cadence non déclarée, admises : { $expected }
       *[other] cadence de { $found } images par seconde, admises : { $expected }
    }
    [fixed_frame_rate_flag] fixed_frame_rate_flag = { $found }, attendu : { $expected } (cadence fixe)
    [aspect] { $found ->
        [none] rapport d'image ou d'échantillon non déclaré, admis : { $expected }
       *[other] rapport d'image ou d'échantillon { $found }, admis : { $expected }
    }
   *[scan] balayage entrelacé, admis en HEVC seulement en 1 080 lignes, hors HDR
} ({ $clause }, { $edition }).
vid-dvb-colour = { $reason ->
    [absent] Couleur non décrite dans le flux : DVB exige de la signaler pour ce format ({ $nearest }). Le récepteur doit la deviner, au risque de couleurs fausses
   *[value] { $field } = { $found }, attendu : { $expected } pour { $nearest }. Un récepteur DVB peut afficher des couleurs fausses
} ({ $clause }, { $edition }).
vid-dvb-range = Vidéo HEVC en plage complète (video_full_range_flag = 1) : DVB exige la plage limitée. Un récepteur qui l'attend écrase les noirs et les blancs ({ $clause }, { $edition }).
vid-dvb-hlg-sei = Point d'accès HLG (transfer_characteristics = 14) sans la SEI alternative_transfer_characteristics : DVB l'exige à chaque point d'accès. Un récepteur qui commence ici affiche la vidéo en SDR ({ $clause }, { $edition }).
vid-dvb-chroma-loc = { $reason ->
    [absent] Position de la chroma non déclarée : DVB { $codec ->
        [hevc] exige
       *[h264] recommande
    } de la signaler{ $advised ->
        [none] {""}
       *[other] {" "}(type { $advised } conseillé)
    }
   *[type] Position de la chroma de type { $top } (trame supérieure) et { $bottom } (trame inférieure) : DVB recommande le type { $advised }
}. Le récepteur peut décaler légèrement les couleurs ({ $clause }, { $edition }).

# Timing et buffers vidéo (ma-timing) ; `-hint` : piste de solution
tim-margin-low = { $side ->
    [late] Image arrivée trop tard : le dernier octet de l'image { $picture } (ordre de décodage, à partir de 0) arrive { $worst },{ $frac } ms après son instant de décodage (DTS, ou PTS si le DTS est absent), pour une marge voulue de { $threshold } ms{ $count ->
        [1] {""}
       *[other] {" "}({ $count } images sous ce seuil en { $duration } ms)
    }. L'image peut être sautée ou figée.
   *[early] Marge avant décodage faible : { $worst },{ $frac } ms au plus bas, à l'image { $picture } (ordre de décodage, à partir de 0), pour un seuil de { $threshold } ms{ $count ->
        [1] {""}
       *[other] {" "}({ $count } images en { $duration } ms)
    }. Aucune norme ne fixe ce seuil, mais si la marge baisse encore, des images arriveront trop tard au décodeur.
}
tim-margin-low-hint = Le délai du multiplexeur est peut-être trop court, ou son débit trop juste pour cette vidéo. Si la marge baisse lentement, l'horloge de l'encodeur pourrait ne pas suivre celle du multiplexeur.
tim-pts-before-dts = PTS inférieur au DTS : l'image { $picture } (ordre de décodage, à partir de 0) devrait s'afficher { $worst },{ $frac } ms avant d'être décodée{ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Le décodeur ne peut pas l'afficher à temps ({ $clause }).
tim-pts-before-dts-hint = Le décalage entre DTS et PTS est peut-être trop petit pour les images B du flux. Il pourrait falloir l'augmenter dans l'encodeur ou le multiplexeur.
tim-dts-not-increasing = DTS non croissant : à l'image { $picture } (ordre de décodage, à partir de 0), l'instant de décodage (DTS, ou PTS si le DTS est absent) { $change ->
    [same] est le même que celui de l'image datée précédente
   *[back] recule de { $worst },{ $frac } ms par rapport à l'image datée précédente
}{ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Le décodeur peut sauter des images ou se resynchroniser ({ $clause }).
tim-dts-not-increasing-hint = Un raccord ou un redémarrage de l'encodeur n'est peut-être pas signalé comme une discontinuité. Si le flux a des images B et aucun DTS, le multiplexeur devrait sans doute écrire les DTS.
tim-dts-without-pts = DTS annoncé sans PTS à l'image { $picture } (ordre de décodage, à partir de 0) : PTS_DTS_flags = 01, valeur interdite{ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Le décodeur peut ne pas savoir quand afficher l'image ({ $clause }).
tim-dts-without-pts-hint = Le multiplexeur n'a peut-être pas reçu le PTS de l'image, ou l'en-tête PES pourrait avoir été abîmé avant le multiplexage.
tim-dts-redundant = DTS présent à l'image { $picture } (ordre de décodage, à partir de 0) alors qu'il est égal au PTS{ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Il ne doit être écrit que s'il en diffère ({ $clause }).
tim-dts-redundant-hint = Le multiplexeur écrit peut-être toujours les deux horodatages. Un réglage pourrait suffire pour n'écrire que le PTS quand ils sont égaux. La lecture ne devrait pas en souffrir.
tim-pts-missing = PTS absent { $place ->
    [start] de la première image de la vidéo
   *[break] de la première image après une discontinuité de décodage
}, où il est obligatoire. Le décodeur peut ne pas savoir quand l'afficher ({ $clause }).
tim-pts-missing-hint = Si le fichier est un extrait ou un montage, la coupe a peut-être été faite entre deux images datées. Sinon, le multiplexeur pourrait ne pas dater l'image qui suit un raccord.
tim-cadence-drift = Écart à la cadence : l'image { $picture } (ordre de décodage, à partir de 0) s'affiche { $worst },{ $frac } ms trop { $side ->
    [late] tard
   *[early] tôt
} par rapport à la cadence de référence, comptée depuis le début du tronçon (seuil : { $threshold } ms){ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}.
tim-cadence-drift-hint = Des images ont peut-être été répétées ou perdues avant l'encodage, ou l'horloge de la source pourrait différer un peu de la cadence annoncée. Une cadence variable non déclarée donnerait le même effet.
tim-cadence-step = Saut de PTS : l'image { $picture } (ordre de décodage, à partir de 0) s'affiche { $worst },{ $frac } ms plus { $side ->
    [late] tard
   *[early] tôt
} que la cadence ne le prévoit après l'image affichée juste avant{ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}.
tim-cadence-step-hint = Une image a peut-être été répétée ou perdue à cet endroit, à la capture, à l'encodage ou au montage. Un changement de cadence donnerait le même effet.
tim-av-drift = Écart entre audio et vidéo : à l'image { $picture } (ordre de décodage, à partir de 0), l'audio a pris { $worst },{ $frac } ms { $side ->
    [late] de retard
   *[early] d'avance
} sur la vidéo depuis le début du tronçon (seuil : { $threshold } ms){ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Chaque piste est comparée à sa durée théorique : ce n'est pas la preuve d'un décalage audible.
tim-av-drift-hint = L'audio et la vidéo ne suivent peut-être pas la même horloge, ou des images ou des trames audio pourraient manquer. Une écoute vers la fin du fichier pourrait le confirmer.
buf-late = Image arrivée trop tard : le dernier octet de l'image { $picture } (ordre de décodage, à partir de 0) arrive { $worst },{ $frac } ms après son instant de décodage (DTS, ou PTS si le DTS est absent){ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Le buffer du décodeur (EB) n'a pas l'image entière à temps : elle peut être sautée ou figée ({ $clause }).
buf-late-hint = Le délai du multiplexeur est peut-être trop court, ou le débit du transport insuffisant pendant une pointe de débit de la vidéo. Augmenter l'un ou l'autre, ou réduire les pointes à l'encodage, pourrait suffire. Si le retard commence à un saut d'horloge (PCR), même signalé, les horodatages (PTS et DTS) n'ont peut-être pas suivi ce saut : les recaler sur la nouvelle horloge.
buf-tb-overflow = Débordement du buffer de transport (TB) : { $worst } octets pour { $size }, à l'image { $picture } (ordre de décodage, à partir de 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Le récepteur peut perdre des paquets de la vidéo ({ $clause }).
buf-tb-overflow-hint = Les paquets de la vidéo sont peut-être envoyés en rafales. Le multiplexeur pourrait les répartir plus régulièrement.
buf-mb-overflow = Débordement du buffer de multiplexage (MB) : { $worst } octets pour { $size }, à l'image { $picture } (ordre de décodage, à partir de 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Le récepteur peut perdre des données de la vidéo ({ $clause }).
buf-mb-overflow-hint = La vidéo arrive peut-être trop en avance : quand le buffer suivant (EB) est plein, les données s'accumulent ici. Réduire le délai du multiplexeur ou lisser l'envoi pourrait suffire. Si le buffer de transport (TB) déborde sur les mêmes images, la cause est sans doute la même : des images envoyées d'un bloc.
buf-eb-overflow = Débordement du buffer de la vidéo (EB) : { $worst } octets pour { $size }, avant le décodage de l'image { $picture } (ordre de décodage, à partir de 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Le décodeur peut perdre des données ({ $clause }).
buf-eb-overflow-hint = Les délais déclarés dans la vidéo (HRD ou vbv_delay) ne correspondent peut-être pas aux DTS, ou l'encodeur pourrait dépasser la taille de buffer qu'il déclare.
buf-eb-underflow = Image incomplète à son décodage : le dernier octet de l'image { $picture } (ordre de décodage, à partir de 0) est reçu à temps, mais entre dans le buffer de la vidéo (EB) { $worst },{ $frac } ms après l'instant de décodage{ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. L'image peut être sautée ou figée ({ $clause }).
buf-eb-underflow-hint = L'image arrive peut-être trop juste, encore retenue dans les buffers précédents : augmenter un peu le délai du multiplexeur, ou réduire les pointes de débit à l'encodage, pourrait suffire. Si le flux déclare ses délais (HRD ou vbv_delay), ils finissent peut-être après le DTS : c'est alors l'encodeur qu'il faudrait corriger.
buf-mb-underflow = Données absentes du buffer de multiplexage (MB) : un octet de l'image { $picture } (ordre de décodage, à partir de 0) y arrive { $worst },{ $frac } ms après l'instant où le flux déclare qu'il en sort{ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Un décodeur qui suit les délais déclarés peut manquer de données ({ $clause }).
buf-mb-underflow-hint = Le multiplexeur n'envoie peut-être pas la vidéo selon les délais qu'elle déclare (HRD ou vbv_delay). S'il ne les suit pas, il devrait sans doute annoncer la méthode par fuite dans le descripteur.
buf-tb-not-empty = Buffer de transport (TB) jamais vide pendant { $worst },{ $frac } ms, jusqu'à l'image { $picture } (ordre de décodage, à partir de 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Il doit se vider au moins une fois par seconde ({ $clause }).
buf-tb-not-empty-hint = Le débit de la vidéo dans le transport dépasse peut-être longtemps celui que permet le débit déclaré (HRD) ou le niveau. Baisser ce débit, ou déclarer un débit ou un niveau plus élevé, pourrait suffire.
buf-mb-not-empty = Buffer de multiplexage (MB) jamais vide pendant { $worst },{ $frac } ms, jusqu'à l'image { $picture } (ordre de décodage, à partir de 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Il doit se vider au moins une fois par seconde ({ $clause }).
buf-mb-not-empty-hint = La vidéo arrive peut-être trop en avance, et le buffer suivant (EB) reste plein. Réduire le délai du multiplexeur pourrait suffire.
buf-delay = Séjour trop long dans les buffers : le premier octet de l'image { $picture } (ordre de décodage, à partir de 0) arrive { $worst },{ $frac } ms avant son décodage, pour { $limit } s au plus{ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Un récepteur peut manquer de mémoire ({ $clause }).
buf-delay-hint = Le délai du multiplexeur est peut-être trop long, ou le débit de la vidéo très bas pour la taille de buffer utilisée. Réduire ce délai pourrait suffire.
buf-au-too-large = Image plus grosse que le buffer de la vidéo (EB) : { $worst } octets pour { $size }, à l'image { $picture } (ordre de décodage, à partir de 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Elle ne peut pas y tenir entière à son décodage ({ $clause }).
buf-au-too-large-hint = L'encodeur ne limite peut-être pas la taille des images, ou la taille de buffer ou le niveau déclarés pourraient être trop petits pour ce flux.
buf-cpb-overflow = CPB en débordement (HRD { $hrd ->
    [nal] NAL
   *[vcl] VCL
}, test { $index }) : { $worst } bits pour une taille déclarée de { $size }, juste avant le retrait de l'image { $picture } (ordre de décodage, à partir de 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Un décodeur dimensionné pour ce flux peut perdre des données ({ $clause }).
buf-cpb-overflow-hint = La taille ou le débit du HRD sont peut-être mal déclarés, ou le contrôle de débit de l'encodeur pourrait ne pas en tenir compte. Un remultiplexage qui retire des données de remplissage donnerait aussi ce type d'écart.
buf-cpb-underflow = CPB en assèchement (HRD { $hrd ->
    [nal] NAL
   *[vcl] VCL
}, test { $index }) : à l'image { $picture } (ordre de décodage, à partir de 0), le dernier bit arrive { $worst },{ $frac } ms après l'instant de retrait déclaré{ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Un décodeur qui suit ces instants n'a pas encore toute l'image ({ $clause }).
buf-cpb-underflow-hint = L'image est peut-être trop grosse pour le débit déclaré, ou les délais des SEI pourraient ne plus correspondre au flux. Si des images peuvent être en retard par choix (faible délai), low_delay_hrd_flag devrait sans doute valoir 1.
buf-cpb-initial-delay = Délai initial du CPB incohérent (HRD { $hrd ->
    [nal] NAL
   *[vcl] VCL
}, test { $index }) : à l'image { $picture } (ordre de décodage, à partir de 0), initial_cpb_removal_delay est trop { $side ->
    [short] court
   *[long] long
} de { $worst },{ $frac } ms pour ce que le flux a déjà transmis{ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Un décodeur qui démarre là ne retrouve pas les mêmes instants que s'il avait lu depuis le début ({ $clause }).
buf-cpb-initial-delay-hint = Des données ont peut-être été ajoutées ou retirées après l'encodage sans recalcul des SEI, ou le débit réel pourrait différer du débit déclaré. À débit constant, vérifier les données de remplissage pourrait aider.
buf-cpb-initial-range = Délai initial du CPB hors limites (HRD { $hrd ->
    [nal] NAL
   *[vcl] VCL
}, test { $index }) : à l'image { $picture } (ordre de décodage, à partir de 0), initial_cpb_removal_delay { $kind ->
    [zero] est nul, ce qui est interdit
   *[long] vaut { $worst },{ $frac } ms, plus que les { $max },{ $max_frac } ms que le CPB contient au débit déclaré
}{ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
} ({ $clause }).
buf-cpb-initial-range-hint = La taille de CPB déclarée est peut-être trop petite, ou le délai pourrait avoir été calculé pour un autre débit.
buf-cpb-initial-alt-range = Délai initial alternatif du CPB hors limites (HRD { $hrd ->
    [nal] NAL
   *[vcl] VCL
}, test { $index }) : à l'image { $picture } (ordre de décodage, à partir de 0), initial_alt_cpb_removal_delay { $kind ->
    [zero] est nul, ce qui est interdit
   *[long] vaut { $worst },{ $frac } ms, plus que les { $max },{ $max_frac } ms que le CPB contient au débit déclaré
}{ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
} ({ $clause }).
buf-cpb-initial-alt-range-hint = La taille de CPB déclarée est peut-être trop petite, ou le délai pourrait avoir été calculé pour un autre débit.
tim-hrd-dts = DTS en désaccord avec le HRD : à l'image { $picture } (ordre de décodage, à partir de 0), le DTS est { $found },{ $found_frac } s, alors que les SEI donnent { $expected },{ $expected_frac } s, soit { $worst },{ $frac } ms trop { $side ->
    [early] tôt
   *[late] tard
}{ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Selon l'horloge suivie, un décodeur ne décode pas cette image au même instant ({ $clause }).
tim-hrd-dts-hint = Le multiplexeur a peut-être recalculé les DTS sans tenir compte des SEI, ou des images pourraient avoir été retirées ou dupliquées après l'encodage.
tim-hrd-pts = PTS en désaccord avec le HRD : à l'image { $picture } (ordre de décodage, à partir de 0), le PTS est { $found },{ $found_frac } s, alors que les SEI donnent { $expected },{ $expected_frac } s, soit { $worst },{ $frac } ms trop { $side ->
    [early] tôt
   *[late] tard
}{ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Selon l'horloge suivie, un décodeur n'affiche pas cette image au même instant ({ $clause }).
tim-hrd-pts-hint = Le délai de sortie de cette image (dpb_output_delay) est peut-être faux dans sa SEI, ou le multiplexeur pourrait avoir modifié son PTS.
tim-hrd-output = Sortie irrégulière selon le HRD : la cadence est déclarée fixe, mais l'image { $picture } (ordre de décodage, à partir de 0) sort { $worst },{ $frac } ms trop { $side ->
    [early] tôt
   *[late] tard
} après la précédente{ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Un décodeur qui suit ces instants peut saccader ({ $clause }).
tim-hrd-output-hint = Le délai de sortie d'une image (dpb_output_delay) est peut-être faux, ou une image pourrait avoir été retirée après l'encodage. Si la cadence varie vraiment, elle ne devrait sans doute pas être déclarée fixe.
buf-estimated-underflow = Buffer estimé vide trop tôt : à l'image { $picture } (ordre de décodage, à partir de 0), le dernier bit arriverait { $worst },{ $frac } ms après le décodage{ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Estimation avec un débit de { $rate } bit/s et un buffer de { $size } bits, { $source ->
    [declared] déclarés par le flux
   *[level] valeurs par défaut du niveau, car le flux ne déclare pas de HRD NAL
}.
buf-estimated-underflow-hint = Ce n'est pas une erreur : le vrai débit d'entrée n'est pas connu. Une image ou une scène est peut-être trop grosse pour une diffusion à ce débit.
buf-no-hrd = CPB déclaré sans objet : le flux ne déclare pas de HRD. Ce n'est pas une erreur.
buf-no-hrd-hint = Pour une diffusion à débit constant ou contrôlé, activer le HRD dans l'encodeur (par exemple nal-hrd avec x264) pourrait permettre ce contrôle.
buf-hrd-no-sei = CPB déclaré non simulé : le flux déclare un HRD, mais il manque au moins une des deux SEI qui en donnent les instants, buffering_period et pic_timing. La norme les demande toutes les deux dans le flux, sauf si elles sont transmises par un autre moyen ({ $clause }).
buf-hrd-no-sei-hint = L'encodeur devrait sans doute écrire ces SEI, ou ne pas déclarer de HRD. Un outil de remultiplexage les a peut-être retirées.
buf-dpb-overflow = Trop d'images à garder dans le DPB : { $worst } pour une taille de { $size }, à l'image { $picture } (ordre de décodage, à partir de 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Un décodeur dimensionné pour ce flux peut perdre des images, ou les montrer trop tôt ({ $clause }).
buf-dpb-overflow-hint = La taille du DPB (max_dec_frame_buffering ou sps_max_dec_pic_buffering_minus1), ou le niveau s'il la fixe, est peut-être trop petite pour ce flux. Des instants de sortie trop tardifs (dpb_output_delay ou PTS) donneraient aussi ce type d'écart.
buf-vbv-overflow = VBV en débordement : { $worst } bits pour un buffer de { $size }, à l'image { $picture } (ordre de décodage, à partir de 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Un décodeur dimensionné pour ce flux peut perdre des données ({ $clause }).
buf-vbv-overflow-hint = Le contrôle de débit de l'encodeur ne tient peut-être pas compte de vbv_buffer_size, ou les vbv_delay pourraient être faux. Un remultiplexage qui retire du bourrage donnerait aussi ce type d'écart.
buf-vbv-underflow = VBV en assèchement : à l'image { $picture } (ordre de décodage, à partir de 0), le dernier bit arrive { $worst },{ $frac } ms après le retrait{ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
}. Un décodeur dimensionné pour ce flux peut manquer cette image ({ $clause }).
buf-vbv-underflow-hint = Une image ou une scène est peut-être trop grosse pour le débit et le buffer déclarés. Limiter la taille des images dans l'encodeur, ou augmenter vbv_buffer_size, pourrait suffire.
buf-vbv-rate = Débit d'entrée du VBV trop élevé : les vbv_delay demandent { $worst } bit/s pour { $limit } bit/s déclarés, à partir de l'image { $picture } (ordre de décodage, à partir de 0){ $count ->
    [1] {""}
   *[other] {" "}({ $count } images en { $duration } ms)
} ({ $clause }).
buf-vbv-rate-hint = Le débit de la séquence est peut-être sous-estimé, ou les vbv_delay n'ont pas été recalculés après une modification du flux. Un montage sans réencodage pourrait l'expliquer.
buf-unjudged = Buffers : un contrôle ou plus ne juge pas cette image, et peut-être les suivantes : { $reason ->
    [backlog] trop de données en attente dans la simulation, repartie d'un buffer vide
    [clock-break] l'horloge du programme recule ou saute à cet endroit. Les buffers repartent sans leur contenu d'avant, et le DPB ne juge plus rien jusqu'au point d'accès suivant
    [no-schedule] le flux annonce des délais (HRD ou vbv_delay), mais ils manquent ou sont illisibles
    [damaged] des données de l'image manquent
    [before-buffering] le flux commence avant la première SEI buffering_period, qui fixe les instants du HRD
    [buffering-late] la première SEI buffering_period, qui fixe les instants du HRD, vient plus de 10 s après le début, ou à un moment inconnu
    [unknown-size] la taille exacte des images est inconnue dans ce conteneur (préfixes de longueur au lieu de codes de début), et le résultat en dépend
    [hrd-delay] le délai de retrait (cpb_removal_delay) n'avance pas ou repart de 0, ou les valeurs du HRD sont démesurées
    [decoding-unit] le HRD est déclaré par unité de décodage, et seul celui par image est simulé
    [unknown-duration] la durée d'affichage de l'image précédente est inconnue (pic_struct réservé)
    [loss] des paquets sont perdus, et les délais ne se suivent plus
    [no-stamp] des images n'ont pas d'horodatage
    [stream-edge] première ou dernières images du flux : celle qui les précède ou qui les suit est inconnue, et le résultat en dépend
    [sequence-edge] une séquence commence ou finit à cette image, ou le contrôle reprend après une perte : l'image qui la précède ou qui la suit n'est pas connue, et le résultat en dépend
    [unreadable] l'en-tête de l'image, ou les paramètres qu'il cite, manquent ou sont illisibles
    [unknown-refs] l'image change le sort d'images de référence d'avant le début ou d'avant une perte, qu'on ne connaît pas
    [mixed-delays] vbv_delay donne un délai pour certaines images et aucun (0xFFFF) pour d'autres
    [removal-late] en faible délai, une image est retirée du VBV plus tard que prévu, et les instants suivants ne sont plus sûrs
    [unknown-fill] le flux ne dit pas combien de données le VBV contient (vbv_delay = 0xFFFF), et on ne le sait que lorsqu'il est plein à coup sûr : l'image n'y est peut-être pas entière
    [start-lost] le début de l'image est perdu : elle n'est pas jugée, et ne sert pas à juger les autres
    [capture-start] première image, coupée par le début de la capture : rien ne manque au flux
    [before-pmt] le début de l'image est avant la table (PMT) qui déclare la vidéo, et n'a pas été lu : l'image n'est pas jugée, et ne sert pas à juger les autres
    [near-pmt] le début de l'image est avant la table (PMT) qui déclare la vidéo, reçue moins de 0,5 s après le début de la capture : c'est normal, et rien ne manque au flux
    [before-access] le flux commence avant le premier point d'accès : ces images ne peuvent pas être décodées seules
    [access-late] le premier point d'accès vient plus de 10 s après le début du flux
    [before-pcr] le premier PCR n'est pas encore arrivé : l'heure d'arrivée des paquets est inconnue
    [after-last-pcr] le dernier PCR est passé : l'heure d'arrivée des paquets n'est plus qu'estimée
    [pcr-absent] plus d'une seconde de flux n'a pas de PCR : l'heure d'arrivée des paquets est inconnue
    [too-many-segments] l'horloge du programme a trop de ruptures : l'analyse ne date plus les paquets suivants
    [unknown-byte] la fin de l'image n'est connue qu'au paquet près, et le résultat en dépend
    [second-field] l'image est le second champ d'une paire, et son instant de décodage n'est pas déclaré
    [picture-24h] le flux annonce des images de 24 heures, sans PTS : celle-ci en est peut-être une
    [variable-rate] la cadence est variable et n'est pas déclarée
    [unknown-rate] la cadence n'est pas déclarée, seulement mesurée
    [low-delay] le flux est déclaré à faible délai : une image peut y arriver en retard
    [trick-mode] le flux est en mode « trick » (avance ou retour rapide) : les règles normales ne s'appliquent pas
    [level-limit] la limite de débit ou de buffer du niveau déclaré n'est pas utilisable
    [nothing-declared] le débit ou la taille de buffer déclarés sont nuls
    [rate-too-high] le débit déclaré dépasse dix fois celui du niveau : la valeur est sans doute fausse
    [buffer-too-large] le buffer déclaré est plus grand que le maximum du niveau, et le modèle de la norme n'est alors pas défini
    [unknown-schedule] le descripteur désigne un CPB (target_schedule_idx) que le flux ne déclare pas
    [several-cpbs] le flux déclare plusieurs CPB, et rien ne dit lequel le transport suit
    [no-clock] le HRD est déclaré sans son horloge (num_units_in_tick et time_scale) : ses délais n'ont pas de durée
    [extreme] les valeurs du HRD sont démesurées, et ne se calculent pas exactement
    [unknown-level] le niveau est absent ou inconnu, et la taille ou le débit qu'il fixe ne sont pas déclarés
    [dpb-too-large] le DPB déclaré dépasse 16 images, le maximum de la norme
    [no-rate] ni horodatages ni cadence déclarée : les images n'ont pas d'instant
    [encrypted] la vidéo est chiffrée : ses en-têtes et ses délais sont illisibles
    [unknown-profile] le profil n'a pas de limites de débit et de buffer connues de l'analyse
    [mpeg1] la vidéo est en MPEG-1, dont le buffer n'est pas simulé
    [maybe-still] l'image est peut-être une image fixe, qui a droit à 60 s dans les buffers, mais la PMT ne le déclare pas
   *[other] raison inconnue
}.
buf-unjudged-hint = Le reste du flux est peut-être jugé normalement. Si la cause se répète, vérifier d'abord les horodatages et les pertes de paquets pourrait aider.

# Export texte de l'onglet Timing, et contrôles de timing et de buffers pas finis (ma-engine)
export-view-title-timing = Défauts de timing et de buffers{ $video } : { $file }
export-timing-video = { $scope ->
    [pid] {" "}(PID { $video })
   *[track] {" "}(piste { $video })
}
export-timing-count = Défauts trouvés : { $count }
export-timing-pass = { $pass ->
    [timing] Analyse de timing
   *[buffers] Contrôle des buffers
}{ $video } : { $state ->
    [remote_media] pas fait (contenu distant : il se lance à la demande)
    [on_demand] pas fait (il se lance à la demande)
    [index_incomplete] pas fait (l'indexation s'est arrêtée avant la fin)
    [decode_mode] pas encore fait (attend la première image décodée)
    [waiting] pas encore fait
    [running] en cours à l'export ({ $percent } %)
    [cancelled] interrompu à { $percent } %, défauts pas cherchés
    [failed] en échec à { $percent } %, défauts pas cherchés
   *[off] pas fait
}
export-timing-stale = Fichier réécrit depuis son ouverture{ $video } : les résultats de timing et de buffers ne valent plus. Le rouvrir pour l'analyser à nouveau.
export-timing-rules = { $part ->
    [timing] Règles de timing coupées dans les réglages{ $video }
    [buffer] Règles de buffer coupées dans les réglages{ $video }
    [threshold] Seuil de dérive à 0{ $video } : marge basse, écart à la cadence et écart audio/vidéo pas contrôlés
   *[changed] Règles changées depuis le contrôle des buffers{ $video } : ses défauts sont ceux des anciennes règles
}
export-timing-missing = Pas mesuré{ $video } : { $curves } ({ $why })
export-timing-curve = { $curve ->
    [margin] marge avant décodage
    [cadence] écart à la cadence
    [av] écart audio/vidéo
    [tb] TB
    [mb] MB
    [eb] EB
    [cpb] CPB
    [dpb] DPB
    [vbv] VBV
    [cpb_estimated] CPB estimé
   *[other] autre courbe
}
export-timing-unjudged = { $part ->
    [none] Pas jugé
   *[some] Jugé en partie
}{ $video } : { $rules }, { $count ->
    [0] nombre d'images inconnu
    [one] { $count } image non jugée
   *[other] { $count } images non jugées
} ({ $why })
export-timing-rule = { $rule ->
    [tim-margin-low] Marge avant décodage sous le seuil
    [tim-pts-before-dts] Affichage prévu avant le décodage (PTS avant DTS)
    [tim-dts-not-increasing] Instants de décodage (DTS) qui n'avancent pas
    [tim-dts-without-pts] DTS écrit sans PTS
    [tim-dts-redundant] DTS écrit alors qu'il est égal au PTS
    [tim-pts-missing] PTS absent là où il est attendu
    [tim-cadence-drift] Écart progressif à la cadence
    [tim-cadence-step] Saut de PTS
    [tim-av-drift] Écart audio/vidéo qui change
    [buf-late] Image arrivée après son instant de décodage (DTS)
    [buf-tb-overflow] Débordement du buffer de transport (TB)
    [buf-mb-overflow] Débordement du buffer de multiplexage (MB)
    [buf-eb-overflow] Débordement du buffer de la vidéo (EB)
    [buf-eb-underflow] Image incomplète dans le buffer de la vidéo (EB) à son décodage
    [buf-mb-underflow] Données absentes du buffer de multiplexage (MB)
    [buf-tb-not-empty] Buffer de transport (TB) jamais vide pendant plus d'une seconde
    [buf-mb-not-empty] Buffer de multiplexage (MB) jamais vide pendant plus d'une seconde
    [buf-delay] Séjour trop long dans les buffers
    [buf-au-too-large] Image plus grosse que le buffer de la vidéo (EB)
    [buf-cpb-overflow] CPB déclaré en débordement
    [buf-cpb-underflow] CPB déclaré en assèchement
    [buf-cpb-initial-delay] Délai initial du CPB incohérent
    [buf-cpb-initial-range] Délai initial du CPB hors limites
    [buf-cpb-initial-alt-range] Délai initial alternatif du CPB hors limites
    [tim-hrd-dts] DTS en désaccord avec le HRD
    [tim-hrd-pts] PTS en désaccord avec le HRD
    [tim-hrd-output] Sortie irrégulière selon le HRD
    [buf-estimated-underflow] Buffer estimé vide trop tôt
    [buf-dpb-overflow] Trop d'images à garder dans le DPB
    [buf-vbv-overflow] VBV en débordement
    [buf-vbv-underflow] VBV en assèchement
    [buf-vbv-rate] Débit d'entrée du VBV trop élevé
   *[other] { $rule }
}
export-timing-muted = Au-delà du seuil de sourdine : compté, pas listé au rapport ({ $rule })
export-hint = Piste possible : { $hint }
export-col-start = Début
export-col-duration = Durée (s)
export-col-decode-index = Image (ordre de décodage)
export-col-pictures = Images
export-col-hint = Piste possible
export-timing-why = { $reason ->
    [no_arrival] ce format n'a pas d'heure d'arrivée (elle vient des PCR d'un flux de transport)
    [no_timestamps] les images n'ont pas d'horodatage
    [too_few_pictures] trop peu d'images pour mesurer
    [variable_rate] cadence variable, image absente plus tôt dans la suite ou forte gigue
    [no_audio] aucune piste audio à comparer
    [unknown_level] le niveau du flux est inconnu
    [unknown_rate] la cadence n'est ni déclarée ni reconnue
    [encrypted] le contenu est chiffré
    [loss] des paquets sont peut-être perdus, ou un raccord n'est pas signalé
    [not_copied] une partie n'est pas dans la copie locale
    [damaged] des octets de l'image sont perdus
    [before_access] avant le premier point d'accès, comme au début de toute capture
    [access_late] aucun point d'accès dans les 10 premières secondes
    [before_pcr] avant la première horloge (PCR), l'heure d'arrivée est inconnue
    [after_last_pcr] après la dernière horloge (PCR), l'heure d'arrivée est estimée
    [pcr_absent] l'horloge (PCR) manque pendant plus d'une seconde
    [clock_break] l'horloge fait un saut à cet endroit
    [too_many_segments] l'horloge est coupée trop souvent pour dater les images
    [no_stamp] des images n'ont pas d'horodatage à elles
    [unknown_duration] la durée d'affichage d'une image d'avant est inconnue
    [unknown_byte] la fin exacte de l'image dans son paquet n'est pas connue
    [second_field] l'instant de décodage du second champ n'est pas écrit dans le flux
    [picture24h] le flux annonce des images de 24 heures, qui peuvent se passer d'horodatage
    [low_delay] le flux déclare un faible délai, qui permet à une image d'arriver après son instant de décodage
    [trick_mode] le flux est en lecture spéciale (ralenti, avance rapide), qui permet à une image d'arriver après son instant de décodage
    [backlog] trop de données attendaient dans la simulation, qui est repartie d'un buffer vide
    [no_schedule] le flux annonce des délais (HRD ou vbv_delay), mais ils manquent ou sont illisibles
    [before_buffering] avant la première SEI buffering_period, qui fixe les instants du HRD, comme au début de toute capture
    [buffering_late] la première SEI buffering_period, qui fixe les instants du HRD, vient plus de 10 s après le début, ou à un moment inconnu
    [hrd_delay] le délai de retrait du HRD (cpb_removal_delay) n'avance pas ou repart de 0, ou les valeurs du HRD sont démesurées
    [decoding_unit] le HRD est déclaré par unité de décodage, et seul celui par image est simulé
    [unknown_size] la taille exacte des images est inconnue dans ce conteneur, et le résultat en dépend
    [stream_edge] l'image d'avant la première, ou celle d'après la dernière, est inconnue
    [sequence_edge] une séquence commence ou finit au milieu du flux, ou le contrôle reprend après une perte
    [unreadable] des en-têtes d'image, ou les paramètres qu'ils citent, manquent ou sont illisibles
    [unknown_refs] des images dépendent de références d'avant le début ou d'avant une perte
    [mixed_delays] vbv_delay donne un délai pour certaines images et aucun (0xFFFF) pour d'autres
    [removal_late] en faible délai, une image sort du VBV plus tard que prévu, et les instants suivants ne sont plus sûrs
    [level_limit] la limite de débit ou de buffer du niveau déclaré n'est pas utilisable
    [nothing_declared] le débit ou la taille de buffer déclarés sont nuls
    [rate_too_high] le débit déclaré dépasse dix fois celui du niveau, donc il est sans doute faux
    [buffer_too_large] le buffer déclaré est plus grand que le maximum du niveau, et la norme ne définit plus le modèle
    [unknown_schedule] le descripteur désigne un CPB (target_schedule_idx) que le flux ne déclare pas
    [several_cpbs] le flux déclare plusieurs CPB, et rien ne dit lequel le transport suit
    [no_clock] le HRD est déclaré sans son horloge (num_units_in_tick et time_scale)
    [extreme] les valeurs du HRD sont démesurées, et ne se calculent pas exactement
    [dpb_too_large] le DPB déclaré dépasse 16 images, le maximum de la norme
    [no_rate] ni horodatage ni cadence déclarée, donc les images n'ont pas d'instant
    [unknown_profile] l'analyse ne connaît pas les limites de débit et de buffer de ce profil
    [mpeg1] la vidéo est en MPEG-1, dont le buffer n'est pas simulé
    [maybe_still] une image est peut-être fixe, avec droit à 60 s dans les buffers, mais la PMT ne le dit pas
    [no_hrd] le flux ne déclare pas de HRD, ce qui n'est pas une erreur
    [no_sei] le flux déclare un HRD, mais pas les SEI qui en donnent les instants
    [unknown_fill] le flux ne dit pas combien de données le VBV contient (vbv_delay = 0xFFFF), et on ne le sait que lorsqu'il est plein à coup sûr
    [start_lost] le début de l'image est perdu : elle n'est pas jugée, et ne sert pas à juger les autres
    [capture_start] première image, coupée par le début de la capture : rien ne manque au flux
    [before_pmt] le début de l'image est avant la table (PMT) qui déclare la vidéo, et n'a pas été lu : l'image n'est pas jugée, et ne sert pas à juger les autres
    [near_pmt] le début de l'image est avant la table (PMT) qui déclare la vidéo, reçue moins de 0,5 s après le début de la capture : c'est normal, et rien ne manque au flux
   *[other] raison que cette version ne sait pas nommer
}
export-diag-title = Diagnostic de Media Analyzer
export-diag-content = Contenu : versions, structure du flux, en-têtes des premiers paquets et de ceux autour de l'image choisie s'il y en a une, index, messages, journal, issues de décodage connues
export-diag-content-index = Contenu : versions, structure du fichier, index des images, messages, journal, issues de décodage connues
export-diag-content-unopened = Contenu : versions, état de l'ouverture (avec son erreur si elle a échoué), journal ; en-têtes des premiers paquets seulement si la source est un TS local lisible
export-diag-absent = Absent : image, son, texte des sous-titres, contenu des paquets, noms réels (fichiers, dossiers, adresses, services), texte brut des erreurs de FFmpeg
export-diag-names = Noms fabriqués : fichier-1, dossier-1, hote-1, texte-1. Le même nom désigne toujours la même chose dans ce fichier.
export-diag-review = À relire avant l'envoi
export-diag-versions = Versions et système
export-diag-session = Session et décodeur
export-diag-container = Conteneur, programmes et pistes
export-diag-packets = Paquets
export-diag-entries = Index des images
export-diag-messages = Messages du rapport
export-diag-journal = Journal du programme
export-diag-decoding = Décodage autour de l'image choisie
