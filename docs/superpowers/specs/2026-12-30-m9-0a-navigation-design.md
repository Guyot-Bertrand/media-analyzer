# M9-0a — Navigation par la sélection dans l'arbre (conception)

Statut : approuvée par le porteur le 2026-12-30, avec ses choix « (proposition) » et ceux de relecture. Maquettes : `design/maquettes/` (pages 1 à 10, planche `NavMatrice`), `design/HANDOFF.md`, « Navigation par la sélection dans l'arbre » — **ce tableau fait foi**. Découpage approuvé par le porteur le 2026-12-30 : M9-0a navigation, M9-0b médias sans vidéo et trames audio (`2026-12-30-m9-0-media-sans-video-design.md`).

## Intention

Le porteur trouvait la navigation confuse. Désormais **ce qui est sélectionné dans l'arbre décide de la fenêtre** : onglets, panneau Données, bande du bas, filtre du rapport. M9-0a l'applique à tout ce que l'application ouvre déjà ; aucun audio nouveau n'est découpé.

## Buts

- Le tableau du HANDOFF pour TS, ES, MP4/MOV/fragment, HLS, CMAF, DASH : niveaux racine, programme / variante / Period, piste vidéo, table, piste non découpée, rendu non ouvert, boîte, données.
- Fil d'Ariane ; onglet gardé d'une piste à une autre du même type, premier onglet du niveau sinon.
- Rapport filtré par la sélection, avec « Tout afficher » et le compte des messages hors sélection et leur gravité la plus haute.
- Débits d'une piste seule (débit annoncé ou moyen, pertes, min / moyen / max, part du multiplex).
- Vue Pistes d'un programme.
- Vue Syntaxe des tables PAT, PMT, SDT, CAT (section, boucle, CRC_32, hexadécimal) ; la PMT a la sienne (porteur, 2026-12-30), le programme reste visible par son nœud.

## Hors périmètre

Trames audio, ouverture sans vidéo (M9-0b) ; syntaxe audio (M9a) ; Forme d'onde, Loudness, synchro au niveau programme (M9b, M9c) ; analyse des pistes de données (M10).

## Ce qui ferait échouer l'étape

- Une vue ou une action d'aujourd'hui devenue inaccessible.
- Un message du rapport caché sans que son existence et sa gravité soient dites.
- L'ouverture d'un fichier vidéo n'arrive plus sur la vue d'aujourd'hui.

## Choix du rédacteur (propositions)

- À l'ouverture, la piste vidéo par défaut est sélectionnée : l'écran d'arrivée est celui d'aujourd'hui.
- Sur un programme ou la racine, l'image courante reste celle de la dernière vidéo examinée ; les raccourcis d'image n'agissent que sur une piste vidéo.
- Une piste audio, avant M9-0b : onglets « Piste » (PID, descripteur, langue, « trames : étape suivante ») et « Débits ». Le groupe « pistes » du panneau Données d'une image reste.
- « Erreur suivante / précédente » parcourt les messages de la sélection (donc du filtre affiché) ; sur la racine, tous.
- Les exports (rapport, CSV, diagnostic) restent complets, filtre ou pas ; la vue exportée suit ce qui est affiché.
- La barre d'état reste globale. La sélection n'est pas gardée d'une ouverture à l'autre.

## Choix faits à la relecture (propositions)

- **Aucune vue d'aujourd'hui ne disparaît** ; là où le tableau des maquettes en oublie une, on l'ajoute : Timing sur une vidéo HLS, CMAF ou DASH ; Variantes d'un DASH ; Segments d'un MP4 fragmenté local ; résumé Transport d'un CMAF ou d'un DASH ; la demande d'init (Ctrl+I) d'un fragment seul. « Analyser » et « Reconstituer les segments non listés » restent sur les lignes de l'arbre.
- **PMT** : une ligne « PMT » sous chaque programme, comme la ligne PAT ; le programme reste son propre nœud.
- **Source à un seul élément** (ES brut vidéo) : la piste, avec les onglets qu'elle a aujourd'hui. Boîte, `moov`, init : niveau boîte. AdaptationSet : comme ses Representations (programme). Piste texte ou EventStream : niveau données.
- **Filtres** : programme = ses PID, sa PMT et son PCR (un PID partagé compte pour chacun) ; table = les messages de son PID ; variante ou Period = sa playlist, ses segments et leurs pistes ; boîte = elle et son contenu. Un message sans élément n'apparaît qu'à la racine.
- **Débits** : là où une analyse de débit existe aujourd'hui ; ailleurs, « sans objet » avec la raison. Débit annoncé : celui du manifeste (seulement si la piste est seule dans sa variante), sinon celui du descripteur, sinon celui du flux ; la source est dite.
- **Tables** : la version courante, avec la liste des versions rencontrées ; un CRC faux est montré comme tel ; sections multiples listées.
- **F8 sans image** : la ligne suivante du rapport est choisie et la barre de position s'y place.

- **Clic sur un message d'un autre élément** (porteur, 2026-12-30) : la fenêtre montre l'élément du message ; le rapport garde son filtre jusqu'à une sélection dans l'arbre ou le fil d'Ariane.

## Approches

La navigation a été conçue dans les maquettes ; l'alternative écartée est de garder la barre d'onglets actuelle et de n'ajouter qu'un filtre : moins de travail, mais la confusion demeure et M9-0b n'aurait pas où se loger.

## Laissé au réalisateur

Modèle de sélection dans l'interface et le moteur, ce que le moteur doit ajouter (débit par PID, sections de table, portée des messages), découpage en tâches.
