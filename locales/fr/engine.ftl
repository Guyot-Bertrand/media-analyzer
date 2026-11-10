# Messages du moteur (identifiants Fluent) — catalogue fr.
# Aucune clé tant qu'aucune crate ne déclare de messages ; chaque crate ajoute ses clés avec
# les mêmes variables dans fr et en (vérifié par check_catalog de ma-testkit).

# Couche paquets TS (ma-ts)
ts-resync = Synchronisation TS perdue : { $skipped } octets ignorés avant de retrouver les paquets.
ts-truncated-packet = Dernier paquet TS incomplet : { $bytes } octets présents.
ts-adaptation-length = Champ d'adaptation invalide (longueur { $length }) : paquet ignoré.

# Sections PSI/SI (ma-ts)
ts-psi-incomplete = Section PSI/SI abandonnée avant sa fin ({ $bytes } octets reçus).
ts-psi-crc = Section PSI/SI ignorée : CRC-32 faux (table_id { $table_id }).
ts-pmt-changed = PMT du programme { $program } modifiée (version { $version }).
ts-psi-too-long = Section PSI/SI abandonnée : section_length { $length } trop grande.
ts-psi-invalid = Section PSI/SI invalide ignorée (table_id { $table_id }).

# Continuité et PES (ma-ts)
ts-cc-gap = Rupture du compteur de continuité sur le PID { $pid } : attendu { $expected }, reçu { $got }.
ts-scrambled = Le PID { $pid } est brouillé : sa charge utile est ignorée.
ts-pes-invalid = En-tête PES invalide ou incomplet sur le PID { $pid } : PES ignoré.

# Index vidéo (ma-ts)
ts-au-no-pts = Image sans PTS sur le PID { $pid } : PTS estimé.
ts-au-too-large = Image ignorée sur le PID { $pid } : { $size } octets, plus que la taille maximale d'une image.
ts-au-unresolved = Image ignorée sur le PID { $pid } : position ou PES introuvable dans le flux.
ts-pts-discontinuity = Discontinuité de PTS sur le PID { $pid } : nouveau segment de présentation.
ts-index-forced-publish = Trop d'images en attente sur le PID { $pid } : { $count } images publiées sans attendre de point d'accès.

# Pistes autres que la vidéo (ma-ts)
ts-audio-resync = Piste audio du PID { $pid } : { $skipped } octets hors trame ignorés (resynchronisation).

# Espace de travail (ma-store)
store-workdir-remote = Le dossier de travail { $dir } est sur un système de fichiers réseau : repli sur { $fallback }.
store-workdir-unsafe = Dossier de travail de repli refusé : { $dir } n'est pas privé (motif : { $reason }).
