# M2b — Espace de travail, alignement multi-pistes, registre de formats

> Document de conception issu de l'échange avec le porteur du projet du 2026-11-09. Il remplace la ligne M2b « Persistance et rapport » de `05-feuille-de-route-mvp.md`.
> Entrées : `01-analyse-fonctionnelle.md`, `02-stack-technique.md`, `05-feuille-de-route-mvp.md` (dont « Reports de M2a »), `07-mesures-m2a.md`, `requirements/mvp/*.yaml`, code de M2a (`ma-core`, `ma-io`, `ma-es`, `ma-ts`, `ma-decode`).

## 1. Intention

Le premier cas d'usage du porteur : **pointer une image précise d'une vidéo et lire tout ce qui s'y rapporte** :
- ses données propres (type I/P/B, PTS, DTS, taille et autres métadonnées directement liées à l'image) ;
- ce que **les autres pistes** portent au même instant : le sous-titre qui doit s'afficher sur cette image, l'audio, SCTE-35, données privées…

M2a sait déjà rejoindre une image exacte et la décoder, sur des fichiers de plusieurs Go, y compris sur NFS. M2b pose ce qui manque côté moteur pour ce cas d'usage, et règle les deux reports de M2a (mémoire de l'index qui croît avec la durée ; ouverture qui peut bloquer).

Les fichiers rencontrés : **surtout des TS** ; des playlists HLS (dont HLS sur TS) et DASH ; parfois MP4/MKV/MOV ; **rarement** des flux élémentaires bruts.

## 2. Décisions du porteur (2026-11-09)

1. **Pas de persistance d'une session à l'autre.** Rouvrir un fichier plus tard = le réanalyser. Si le besoin se fait sentir, ce sera après le MVP.
2. **SQLite comme espace de travail du fichier courant** : l'index et les messages du rapport du fichier ouvert peuvent vivre dans une base SQLite, pour borner la mémoire. Cette base est **supprimée** :
   - quand on quitte proprement ;
   - à l'ouverture de l'application (restes d'un plantage) ;
   - quand on change de fichier.
3. **Le contenu des sous-titres n'entre pas dans le MVP** : décodage Teletext, DVB Subtitles, CEA-608/708, SCTE-20, DVB-TTML en **M10** ; WebVTT, SMPTE-TT/IMSC en **M12** (numérotation du §8, qui met à jour la section « Après le MVP » de 05).
4. **HLS/DASH avancés en M8**, juste après le MVP, **avec fMP4 et MP4/MOV**. Les étapes post-MVP de 05 sont décalées en conséquence (voir §8).
5. Les étapes post-MVP sont inscrites dans 05 sous forme `Mxx`, **indicatives**, à revoir quand on y arrive.
6. **Audio aligné à la trame dès le MVP** : l'unité audio est la trame (pas le PES), pour que l'audio « de l'image N » soit précis à quelques millisecondes.
7. **Multiplex : tous les programmes** sont indexés et alignés dès l'ouverture ; passer d'un programme à l'autre ne relance pas d'analyse.

## 3. Objectifs de M2b

### 3.1 Espace de travail SQLite du fichier courant
- Une base SQLite par fichier ouvert, dans un **dossier de travail** (réglable, défaut sous `~/.cache/media-analyzer/`), qui reçoit :
  - l'index des images (ce que `ma-ts` garde aujourd'hui en mémoire : entrées d'images, PCR) ;
  - les unités horodatées de chaque piste (§3.2) ;
  - les messages du rapport (identifiant Fluent, arguments, position, PID, horodatage…).
- Suppression : fermeture propre, changement de fichier, démarrage de l'application (toute base laissée dans le dossier de travail est supprimée). Une base appartient à une seule instance de l'application : deux instances lancées en même temps ne doivent pas supprimer la base l'une de l'autre (verrou ou identifiant de processus dans le nom).
- La mémoire du moteur ne dépend plus de la durée du fichier (report M2a, 07 §6.5 : ~320 Mo / 24 h en SPTS, ~1,9 Go / 24 h pour un MPTS de 6 programmes aujourd'hui).
- Les lectures nécessaires à la navigation (saut, pas, `pres_idx` ↔ entrée) restent au niveau de performance de M2a (07 §2), qu'elles passent par la base ou par un cache mémoire borné devant elle.
- Les messages du rapport sont stockés **hors mémoire et paginés** (RPT.SCALE.01 : 5 millions de messages, ouverture et défilement jusqu'à la fin en moins de 1 s, moins de 200 Mo de mémoire en plus).

### 3.2 Alignement multi-pistes (fil rouge « une image et tout ce qui l'accompagne »)
- L'indexation enregistre, pour **chaque PID de chaque programme** (pas seulement la vidéo, et tous les programmes d'un MPTS), les **unités horodatées** : au minimum position dans le fichier, PID, type de flux (PMT : stream_type et descripteurs pertinents — sous-titres DVB, Teletext, AC-3/E-AC-3, AAC, MPEG-1 Layer II, SCTE-35, données privées), PTS (brut et dans le repère de l'index, cf. R20), taille.
- **Unité selon la piste** :
  - **audio : la trame**, repérée par sa synchronisation et son en-tête, sans décoder le son. Codecs du MVP : AAC (ADTS ; LATM/LOAS si présent dans le corpus broadcast), AC-3, E-AC-3, MPEG-1 Layer II (courant en DVB). PTS de chaque trame = PTS du PES pour la première, puis PTS + somme des durées des trames précédentes (durée tirée de l'en-tête : échantillons par trame / fréquence). Codec audio non reconnu : unité = PES, signalée comme telle ;
  - sous-titres (DVB Subtitles, Teletext) et autres données en PES : le PES (un PES = un affichage ou un lot de données) ;
  - données en sections (SCTE-35, données privées) : la section (voir §10.3 pour son horodatage).
- Volume : sur un MPTS de 6 programmes à plusieurs pistes audio, plusieurs centaines à quelques milliers d'unités par seconde ; l'écriture en base ne doit pas retarder la publication progressive de l'index (PERF.OPEN.01).
- Requête générique : **« quelles unités de quelle piste sont actives (ou commencent) à l'image N ? »**, avec une règle d'alignement explicite et documentée (fenêtre autour du PTS de l'image, ou dernière unité dont le PTS ≤ PTS de l'image pour les pistes « à état » comme les sous-titres).
- Les CEA-608/708 voyagent dans la vidéo elle-même (SEI / user data) : M2b se contente de **signaler leur présence** sur l'image si c'est peu coûteux à détecter depuis `ma-es` ; leur décodage est en M10.
- Pas de décodage du contenu des pistes non vidéo dans M2b.
- L'affichage de la liste des unités alignées est en **M6** ; l'exposition par l'API en **M5**. M2b fournit la requête côté moteur et ses tests.

### 3.3 Registre de formats
- À l'ouverture, détection du format par le contenu (pas par l'extension) et aiguillage vers le bon lecteur.
- MVP : **TS** (188/192/204/208, déjà détecté par `ma-ts`) et **ES bruts H.264/HEVC/MPEG-2** (STRUCT.OPEN.03 : reconnus par start codes et syntaxe ; « Fichier ES brut » avec le codec détecté ; un `.bin` H.264 est reconnu). Les ES bruts restent minimaux (le découpage en AU existe dans `ma-es`) : ouverture, navigation, mêmes requêtes qu'un TS à une seule piste.
- Format non reconnu, fichier vide, accès refusé : message clair, sans plantage, application utilisable ensuite (STRUCT.OPEN.04).
- Conçu pour qu'en **M8** on ajoute HLS, DASH, fMP4, MP4/MOV, puis MKV plus tard, **sans refonte** (01, D3) : le registre ne doit pas supposer qu'un « fichier » est un seul fichier local (une playlist désigne des segments), ni que le conteneur est du TS.

### 3.4 Ouverture hors du fil d'interface
- Report M2a : un `open()` sur NFS peut bloquer ~100 s (période de grâce d'un serveur qui redémarre) et ne s'interrompt pas. L'ouverture et la détection du format se font hors du fil appelant, avec un état « ouverture en cours » observable et la possibilité d'abandonner (le fil bloqué peut rester bloqué en arrière-plan, mais l'application ne l'attend pas).
- Changer de fichier pendant une ouverture ou une indexation en cours : l'ancienne tâche est abandonnée, sa base supprimée.

## 4. Non-objectifs

- Persistance entre sessions, réouverture instantanée (PERF.INDEX.01), rapport retrouvé sans réanalyse (RPT.LOG.01) : **reportés après le MVP**.
- Décodage du contenu des sous-titres, de l'audio, de SCTE-35 : M9 (audio), M10 (sous-titres broadcast, CEA-608/708, SCTE-35), M12 (WebVTT, SMPTE-TT) (voir §8).
- HLS, DASH, MP4, MOV, MKV : M8 et suivantes. M2b ne fait que rendre le registre prêt à les recevoir.
- Plusieurs fichiers ouverts en même temps : hors MVP (hypothèse du concepteur, cohérente avec « quand on change de fichier » ; à confirmer).
- API applicative (session, jobs, requêtes) : M5. Interface : M6.

## 5. Anti-objectifs (ce qui serait un échec même si « ça marche »)

- Un fichier temporaire qui s'accumule sur le disque de l'utilisateur (bases jamais supprimées, dossier qui grossit de session en session).
- Une navigation plus lente qu'en M2a parce que chaque saut ou pas interroge SQLite (07 §2 est la référence).
- Un alignement multi-pistes qui donne une unité fausse sans le dire (même principe que R20 : mieux vaut « inconnu » qu'une mauvaise réponse).
- Un registre qui code en dur « fichier unique » ou « TS », obligeant à le refaire en M8.
- L'application qui se fige pendant l'ouverture d'un fichier distant.

## 6. Contraintes

- Contraintes globales de M2a (`global-constraints.md` du plan M2a, à reprendre) : lints pedantic, pas d'`unsafe` hors `ma-ffmpeg`, aucun parseur ne panique, messages = identifiants Fluent, couverture ≥ 90 %, mémoire bornée indépendamment de la taille du fichier.
- Stack (02) : `rusqlite` en build embarquée (SQLite fourni par la crate, pas de dépendance système), Rust stable édition 2024.
- PERF.MEM.01 : application entière sous 2 Go pendant le parcours de mesure.
- PERF.OPEN.01 : 1re image en moins de 2 s avec indexation en fond — l'écriture dans SQLite ne doit pas retarder la publication progressive de l'index (07 : 1re image ~200–270 ms en local et sur NFS aujourd'hui).
- Les fichiers analysés peuvent être sur NFS/SMB en lecture seule : la base de travail est toujours dans le dossier de travail local, jamais à côté du fichier.
- Les tests tournent en local ; la CI GitHub ne fait que construire.

## 7. Exigences touchées

| Exigence | Effet |
|---|---|
| PERF.INDEX.01 (index persistant, réouverture instantanée) | passe en **reportée post-MVP** |
| RPT.LOG.01 (journaux persistants) | passe en **reportée post-MVP** |
| SET.LOG.01 (dossier des journaux et du cache d'index) | « cache d'index » devient « dossier de travail temporaire » ; critère d'acceptation réécrit en conséquence |
| RPT.SCALE.01 (millions de messages, paginés) | stockage et pagination côté moteur en M2b ; mesure de défilement e2e en M6/M7 |
| STRUCT.OPEN.03 (ES bruts), STRUCT.OPEN.04 (format non reconnu) | M2b |
| PERF.MEM.01 | M2b doit borner la mémoire du moteur ; mesure complète en M7 |
| **Nouvelle exigence** à rédiger : alignement multi-pistes (unités de chaque piste actives à l'image N) | M2b (moteur), puis M5/M6 |
| **Nouvelle exigence** à rédiger : nettoyage de l'espace de travail (fermeture, changement de fichier, démarrage) | M2b |

Le référentiel d'exigences ayant été validé par le porteur en M0, ces changements de statut et ces ajouts lui sont soumis avec le plan M2b.

## 8. Feuille de route après le MVP (mise à jour de 05)

Avec HLS/DASH avancés en M8 :

| # | Contenu |
|---|---|
| **M8** | HLS (dont HLS sur TS) et DASH ; fMP4, MP4/MOV |
| **M9** | V1 : timing et audio |
| **M10** | V2 : données broadcast (sous-titres Teletext, DVB Subtitles, CEA-608/708, SCTE-20, DVB-TTML, VPS/WSS), SCTE-35, lecteur TS, qualité |
| **M11** | V3 : décodeurs instrumentés |
| **M12** | V4 restant : MKV/WebM, Opus, WebVTT, SMPTE-TT/IMSC, AV1, VP9, VVC |
| **M13** | V5 : audio nouvelle génération |
| **M14+** | Plus tard : AV2, ligne de commande, VC-1, ASF, FLV, MXF |

Indicatif : chaque étape est revue quand on y arrive.

## 9. Laissé au concepteur du plan

- Le schéma SQLite, l'organisation en crate (`ma-store` comme prévu dans 02, ou autre découpage), la frontière entre ce qui reste en mémoire (fenêtre courante, cache) et ce qui va en base.
- La stratégie d'écriture (transactions par lot, fil d'écriture dédié, mode WAL…) tant que §6 est tenu.
- La règle exacte d'alignement par type de piste, à documenter et tester.
- La forme du registre (trait, énumération…) tant que §3.3 et l'anti-objectif « refonte en M8 » sont respectés.
- Le corpus de test des nouvelles pistes (le TS de référence de M0 contient déjà vidéo, AAC, E-AC-3, sous-titres DVB, SCTE-35).

## 10. Choix du concepteur (à vérifier par le porteur)

Points soulevés par la relecture « constructeur » et tranchés par le concepteur ; ils ne sont pas des décisions du porteur.

1. **Mémoire** : « ne dépend plus de la durée » s'entend pour le détail. Une **table compacte par image reste en mémoire** (de l'ordre de 4 à 16 octets par image : correspondance `pres_idx` ↔ `decode_idx`, RAP, PTS d'index), soit environ 9 à 35 Mo pour 24 h d'un programme à 25 i/s. Le détail des entrées, les PCR, les unités des autres pistes et les messages vont dans SQLite. La navigation garde ainsi le niveau de M2a sans couche de cache devant la base. PERF.MEM.01 (2 Go pour l'application entière) reste le plafond.
2. **ES bruts** (usage rare) : navigation en **ordre de décodage**, sans PTS ni POC calculés. L'absence d'ordre de présentation est **dite** (indicateur exposé par le moteur, affiché en M6 : « ordre de décodage, pas d'horodatage »), jamais silencieuse. Le calcul du POC et d'un PTS synthétique est reporté.
3. **Unités sans PTS** (sections SCTE-35, données privées en sections, PES sans PTS) : horodatées par leur **instant d'arrivée**, interpolé sur le PCR du programme, et **marquées comme tel** (« arrivée », pas « effet »). L'instant d'effet d'un SCTE-35 (`splice_time` + `pts_adjustment`) demande de lire son contenu : M10.
4. **Rapport** : le schéma de M2b porte dès maintenant ce qu'il faut pour les filtres (type, famille, sous-famille, PID), le regroupement (clé règle + PID, compteurs) et la mise en sourdine (compteur total au-delà de N) — RPT.FILTER.01, RPT.GROUP.01, RPT.MUTE.01 — pour ne pas refaire le schéma en M5/M6. La **recherche dans le texte traduit** passe par une table plein texte (FTS de SQLite) remplie avec le texte rendu dans la langue courante ; un changement de langue la reconstruit. Les mesures e2e restent en M6/M7.
5. **Repère temporel des autres pistes** : le PTS d'une piste audio ou de données est ramené dans le repère de l'index en suivant les segments (R14/R20) de la vidéo **de son programme** ; programme sans vidéo : PTS brut seul ; programme à plusieurs vidéos : la vidéo choisie par `TsAuSource`. Autour d'une discontinuité, une unité dont le segment est ambigu est déclarée « non alignée » plutôt qu'alignée au hasard.
6. **Cycle de vie avant M5** : M2b livre les **primitives** (espace de travail avec verrou par instance, nettoyage au démarrage, ouverture asynchrone abandonnable, suppression au changement de fichier) dans les crates du moteur, avec leurs tests ; la « session » applicative de M5 les assemble sans les réécrire.
