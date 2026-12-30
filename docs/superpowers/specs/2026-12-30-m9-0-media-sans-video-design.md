# M9-0 — Médias sans vidéo et navigation par trame audio (conception)

Statut : approuvée par le porteur le 2026-12-30, avec ses choix « (proposition) ». Contour : `2026-12-25-m9-contour.md`. Approche A choisie par le porteur le 2026-12-30.
Les points marqués « (proposition) » sont des choix du rédacteur, à confirmer.

**Découpage (porteur, 2026-12-30)** : ce document est M9-0b ; la navigation passe avant, en M9-0a (`2026-12-30-m9-0a-navigation-design.md`). Les maquettes (HANDOFF, M9) amendent ce qui suit : la piste se choisit dans l'arbre (pas de sélecteur au-dessus de la bande) ; sur une piste audio, pas d'onglet Vidéo ni d'image à l'écran (seul son numéro est cité) ; onglet « Trames » jusqu'à M9b (porteur) ; débit par piste et vue Pistes viennent de M9-0a.

## Intention

M9 donne à l'audio un diagnostic du même niveau que la vidéo, pour un opérateur technique qui vérifie la conformité d'un flux. M9-0 en est le socle : ouvrir un média qui n'a pas de vidéo, et pouvoir se placer sur une trame audio comme sur une image. Il ne juge encore rien de l'audio.

## Buts

- Ouvrir : un TS sans vidéo (un programme, ou un bouquet de radios en MPTS) ; un fichier audio brut AAC (ADTS, LATM), AC-3, E-AC-3 ou MPEG audio (couches II et III) ; un HLS ou un DASH sans vidéo, « packed audio » HLS compris (proposition) ; un MP4 audio seul, qui s'ouvre déjà.
- Choisir une piste audio et naviguer trame par trame : panneau de données, rapport, « aller à », erreur suivante et précédente, exports suivent la trame courante.
- La même navigation pour les pistes audio d'un flux qui a aussi de la vidéo (M9a en a besoin).
- Montrer par trame ce que dit son en-tête, sa position (octets, paquets TS, segment), son horodatage, les pertes qui la touchent ; par piste, le débit.

## Hors périmètre

- Syntaxe détaillée et conformité par codec (M9a) ; décodage, forme d'onde, silences, synchro A/V (M9b) ; loudness (M9c) ; écoute et export audio (M9d).
- Timing et buffers audio (T-STD audio, marge) : M9b (proposition).
- DTS, Atmos, AC-4, MPEG-H (M13) ; Opus (M12) ; LPCM, SMPTE 302M, AES3 : avec M9a (proposition).
- Flux en direct continu (Icecast, multicast) : M14.

## Ce qui ferait échouer l'étape

- La navigation vidéo change de comportement.
- Une trame ou un temps inventé présenté comme mesuré.
- Un fichier qui n'est pas de l'audio (des octets quelconques) ouvert comme de l'audio.
- Un vert, ou un « conforme », alors que rien de l'audio n'est jugé.

## Approches examinées

- **A, retenue** : la trame audio devient un repère, à côté de l'image. Large (contrat, moteur, rapport, export, interface), mais fait une seule fois.
- **B** : un onglet « Audio » à part avec sa propre liste. Plus rapide, mais rapport, « aller à » et exports doublés.
- **C** : l'instant comme repère pour toutes les pistes. Parlant pour la synchro, mais ambigu aux discontinuités et changement le plus lourd.

## Conception

### Repère courant

Aujourd'hui le repère est `(vidéo, image)`. On ajoute un repère `(piste, trame)`, sans remplacer le premier (le contrat ne fait que s'agrandir). Un média a un seul repère courant : une image, ou une trame audio. Choisir une piste audio passe au repère trame ; choisir une vidéo revient au repère image. Passer de l'un à l'autre garde l'instant au plus près quand les deux pistes ont des temps comparables (proposition).

Une trame est désignée par son rang dans la piste, dans l'ordre du flux. Une unité abîmée ou coupée garde son rang ; des trames perdues en nombre inconnu ne sont pas numérotées (le trou est signalé entre deux trames).

### Index

Le découpeur de `ma-es/src/audio` (en-têtes seuls) et les unités déjà stockées (`Store::units`) servent de base, étendus au MP3 s'il manque. La liste est lue par fenêtres, pendant que l'indexation continue : une piste fait environ 40 à 50 trames par seconde.

### Temps

- Avec horodatage (TS, MP4, segments) : le PTS ; les trames sans PTS propre sont placées par leur durée après la précédente, et cela est dit.
- Sans horodatage (fichiers bruts) : temps calculé à partir du nombre et de la durée des trames depuis le début, désigné « calculé ».
- Une discontinuité (PCR, segment, PTS) ouvre une nouvelle base de temps, dite comme telle.

### Fichiers bruts

Détection par plusieurs en-têtes consécutifs valides et cohérents ; les balises ID3 sont sautées et listées. Si le doute subsiste, le fichier est refusé avec la raison.

### HLS et DASH

Sans variante vidéo, l'application ouvre un rendu audio au lieu de s'arrêter à la table des segments, et les autres rendus se choisissent comme les variantes. Un rendu audio séparé d'un flux avec vidéo devient lui aussi navigable.

### Interface

- Sélecteur de piste audio ; bande de trames à la place des vignettes, avec taille, temps et pertes ; barre de position.
- Sans vidéo : les onglets Vidéo et Timing ne sont pas proposés. Transport, Débits, Boîtes, Segments, Manifeste, Rapport restent.
- MPTS de radios : le programme et la piste se choisissent ; par défaut le premier programme et sa première piste audio (proposition).
- La page d'accueil et le fichier `.desktop` disent les nouveaux formats.

### Analyses

Transport (TR 101 290) et débits fonctionnent sans vidéo. Le contrôle vidéo, Timing et Buffers ne sont pas proposés. Les messages du rapport qui portent sur une piste audio se situent sur sa trame.

### Choix faits à la relecture (propositions)

- **Rendu audio séparé HLS/DASH** : il s'ouvre comme une variante (réouverture, un média à la fois, règle de M8). Pas de navigation simultanée entre la vidéo d'une variante et un rendu séparé.
- **Flux avec vidéo, repère sur une trame audio** : l'image la plus proche reste affichée et les onglets restent ; la bande de trames remplace les vignettes tant qu'une piste audio est choisie.
- **Messages du rapport** : un message d'une piste audio se situe sur sa trame et garde, s'il y a une vidéo, l'image qu'il avait (aucune perte pour la vidéo). « Erreur suivante » parcourt tous les messages situés, ceux du transport compris.
- **Audio non découpé** (AC-4, DTS, Opus, LPCM, piste chiffrée) : la piste est listée avec la raison, non navigable. Un TS qui n'a que de telles pistes s'ouvre pour Transport et Débits, et le dit.
- **Champs par trame** : ce que porte l'en-tête seul (fréquence d'échantillonnage, canaux ou mode, débit, profil ou version, CRC présent, taille, durée) ; les sous-flux E-AC-3 comptés, leur détail en M9a.
- **Exports** : ceux qui existent (données de la trame, diagnostic) et un CSV de la liste des trames.

### Échelle

Selon le porteur (2026-12-30), les captures et fichiers, audio comme vidéo, durent le plus souvent quelques minutes, et jusqu'à 2 h. Cible : 2 h, soit environ 340 000 trames par piste, pour chaque station d'un bouquet ; toutes les pistes sont indexées, la liste est lue par fenêtres, l'application reste utilisable pendant l'indexation. Au-delà, rien ne doit casser (mémoire bornée), sans objectif de rapidité.

## Maquettes

Passe Claude Design après validation de cette conception, avant les exigences et le plan (proposition) : la structure des vues audio de tout M9 (où vivent les nouveaux onglets), détaillée pour M9-0 et M9a. Une seconde passe avant M9b pour les vues graphiques (forme d'onde, synchro, loudness).

## Laissé au réalisateur

Schéma de stockage, forme exacte des requêtes par fenêtre, seuil de détection des fichiers bruts (avec un corpus de faux positifs), découpage en tâches.
