# Revue de M6a — écarts aux maquettes et points à montrer

Document tenu au fil des tâches de M6a et complété à la Tâche 23. Chaque écart visible à une
maquette y est noté, avec sa raison ; le porteur le valide ou le corrige à la revue.

## Retours du porteur traités (2026-12-15)

Retours de la revue de M6a sur le vrai moteur (point de passage n° 3), branche
`feat/m6a-ouverture-et-molette`, spec `docs/superpowers/specs/2026-12-15-ouverture-et-molette-design.md` :

- **Fenêtre « Ouvrir un fichier »** (UI.OPEN.01) : on parcourt le disque au lieu de taper le
  chemin. Champ de chemin avec autocomplétion (taper ou coller reste possible), fil d'Ariane,
  raccourcis (dossier personnel, récents, racine), liste triable par nom, taille, date, filtrée sur
  les formats ouvrables (cases « Tous les fichiers » et « Fichiers cachés », gardées dans les
  préférences), clavier complet. Le pont sert `GET /host/list` et `GET /host/home` ; elle remplace
  le dialogue de saisie de la Tâche 21. Le dialogue natif reste pour M6b (Tauri) ; cette fenêtre
  reste pour le mode navigateur.
- **Molette dans la barre des vignettes** (NAV.THUMB.04) : un cran décale la fenêtre d'une image
  sans changer l'image courante ; images demandées 150 ms après le dernier cran. Décisions du
  porteur : en modes I et RAP, la fenêtre reste pleine (un cran qui la laisserait incomplète n'est
  pas pris, comme en mode « toutes ») ; aller à l'image courante (« Aller à », message du rapport,
  graphe) recentre la fenêtre, comme tout changement d'image, de mode ou de piste. Un bouton
  « Recentrer » apparaît, du côté de l'image courante, quand elle sort de la fenêtre.
- **Corpus dans le dépôt** : corpus généré dans `corpus/generated/` et corpus public dans
  `corpus/public/` (ignorés par git ; `MA_CORPUS_DIR` et `MA_CORPUS_PUBLIC` les déplacent, voir
  `BUILD.md`).

## Synthèse pour le porteur (Tâche 23)

**Commande de revue** (interface sur le vrai moteur, point de passage n° 3 de `05`) :

```bash
cargo xtask ui serve --release    # construit le pont et l'application, imprime « URL: http://127.0.0.1:<port>/?token=… »
```

Ouvrir l'URL dans Chromium ou Firefox, puis « Ouvrir un fichier… » : parcourir jusqu'au corpus
généré, ou y coller son chemin (`corpus/generated/` du dépôt : `ts_ref.ts`, `tr_cc.ts`, `mpts_3prog.ts`, `ts_pcr_pid.ts`,
`syn_ts_sps_reserved.ts`, `mpeg2_576i_open.ts`…) ou du corpus public
(`corpus/public/` du dépôt). Ctrl+C arrête le pont. Pré-requis : `BUILD.md` §3
« Interface ».

**À décider, par ordre d'importance** (le détail est dans la section de chaque tâche) :

1. **Critères d'acceptation réécrits** (notes datées dans `requirements/mvp/`, ancien texte en
   commentaire) : rapportés au corpus à la Tâche 10 (RPT.TABLE/FILTER/GROUP.01, NAV.BAR.01/02,
   NAV.THUMB.03, NAV.BTN.01, NAV.MODE.01, DATA.TS/SEQ/PIC.01, STRUCT.TREE.01/07, UI.WELCOME.01,
   IMG.GRID.01 ; RPT.TABLE.01 sur `tr_cc` et son message global sur `tts_h264`, `ts_ref` n'ayant
   aucun message) ; STRUCT.TREE.04 (libellés « Vidéo » / « Audio » et mention « non analysé »,
   Tâche 16) ; SYN.ERR.01 (point 4). À valider ou corriger un par un.
2. **SET.LOG.01 et section « Journaux »** (point tranché par le contrôleur, appliqué) : il n'y a
   plus de journal persistant depuis M2b (rapport en base de travail, supprimée à la fermeture).
   La section porte ce qui existe (dossier de travail, sourdine, format d'export par défaut) et
   montre, dans une rubrique « Fichier journal », les réglages de la maquette que le moteur n'a pas
   — écrire le rapport dans un fichier journal, dossier des journaux, comportement à la
   réouverture (Écraser / Versionner), journaliser les messages d'information — **inactifs**
   (`aria-disabled`, focalisables pour leur infobulle, sans effet), avec la mention « bientôt » et
   une infobulle qui dit pourquoi (Tâche 23, ronde 1). **Reformulation de l'exigence proposée au
   porteur** (comme les réécritures de la Tâche 10) : « Dossier de travail temporaire, seuil de
   mise en sourdine, format d'export par défaut ; les journaux persistants (fichier journal et son
   dossier) sont annoncés pour plus tard. » **G3** : `logs.work_dir` est **modifiable** (critère de
   SET.LOG.01), alors que la spec de M6a §3.5 le disait en lecture seule.
3. **Statuts des exigences** (règle P9) : 56 exigences `ui` et `unit, ui` passent à
   `implemented` (55 depuis la revue finale : SYN.ERR.01 est revenue à `validated`). Restent
   `validated`, avec une note datée : UI.WELCOME.01 (dépôt d'un fichier : Tauri, M6b),
   RPT.SCALE.01 (moins de 1 s et moins de 200 Mo : non mesuré à travers le pont),
   TS.TR.PARTIAL.01 (cadence d'une mise à jour par seconde : non mesurée), **SYN.ERR.01** (en
   attente de la décision du porteur, point 4). Les exigences `[ui, e2e]` restent `validated` (M7).
4. **SYN.ERR.01** : couleur d'un élément en faute = gravité rendue par le moteur (rouge erreur,
   **orange avertissement**), tranché par le contrôleur ; le critère dit encore « en rouge » et la
   valeur réservée de `syn_sps_reserved` est un avertissement de `ma-h264` : elle s'affiche en
   orange. Critère ou gravité à aligner. **SYN.ERR.01 reste `validated`** (revue finale, note datée
   du 2026-12-15 dans `syntaxe.yaml`) jusqu'à cette décision : le test vérifie l'orange, pas le
   rouge du critère.
5. **PID hors programme** (report C25 de M5) : l'arbre garde le rangement du moteur (rien n'est
   déplacé ni inventé) ; PCR sur PID dédié montré par une ligne « PID du PCR » sous le programme.
6. **Graphe des débits** : pas de repère de l'image courante (il navigue vers une image sans la
   montrer ; report M6b dans `05`).
7. **Contraste** : `text-3` sur `bg-selected` vaut 4,49:1 en thème sombre ; la paire est évitée,
   `tokens.css` inchangé (décision de design laissée au porteur). Toutes les autres paires texte /
   fond des deux thèmes dépassent 4,5:1.
8. **Licences des outils de développement npm** (jamais livrés) : CC-BY-4.0 et MIT-0 admis en plus
   de la liste globale (`caniuse-lite`, `@csstools/*`). **Plus de dérogation CC-BY-3.0** (revue
   finale) : le vérificateur (`app/scripts/check-licenses.mjs`) lit l'arbre installé par
   `npm ls --all --parseable` et le champ `license` de chaque `package.json`, sans dépendance ;
   `license-checker-rseidelsohn` (qui tirait `spdx-exceptions` et `spdx-ranges`, CC-BY-3.0) est
   retiré. L'arbre de production n'a que la liste globale (et OFL-1.1 pour les polices).
9. **Unités de taille** : multiples de **1024** écrits avec les symboles « Ko, Mo, Go » (« KB, MB,
   GB » en anglais), à trois chiffres significatifs (`app/src/i18n/format.ts`). Autres choix
   possibles : Kio/Mio/Gio, ou base 1000.
10. **Débits** : tables PSI/SI et PID absents de l'arbre partagent `--series-5` (une série par PID,
    même couleur), là où la maquette les regroupe en une série « PSI/SI ».
11. **Éléments de maquette non faits** : réglages (recherche d'un réglage, « Valeurs par défaut »,
    lignes sans réglage derrière : Tâche 22) ; « Ouvrir comme ES brut… » et « Parcourir le serveur
    de fichiers… » (Tâche 21) ; colonne « Mesure max / seuil » du transport (le contrat ne la rend
    pas, Tâche 18) ; bouton « Exporter » d'une vue (Tâche 18) ; « Rechercher » de l'arbre
    (Tâche 16) ; **LED des onglets** de la vue centrale (Syntaxe, Transport) et description du flux
    dans l'en-tête (Tâche 11). Les boutons **Récents** et **Exporter la vue** de la barre d'outils
    sont posés inactifs avec une infobulle « (bientôt) » sans raccourci, comme les menus vides
    (revue finale ; l'ancienne infobulle de Récents promettait une réouverture par l'index en
    cache, sans objet depuis M2b).
12. **État intermédiaire « Ouverture de <chemin>… »** de l'écran principal (absent des maquettes,
    Tâche 21) : vues vides sans requête jusqu'à la session prête.
13. **Noms de `nal_unit_type` H.264** du moteur (« non-IDR slice », « filler data ») montrés tels
    quels, non traduits (report de `05`, accepté à confirmer).
14. **Questions ouvertes** de la Tâche 23 (fin de ce document) : niveau « tier » HEVC, balayages
    à 1920 px seulement.

## Coque de l'écran principal (Tâche 11)

- **Raccourcis dans le navigateur** : en M6a (navigateur), Ctrl+1/2/3 et Alt+chiffre peuvent être
  pris par le navigateur avant la page ; sans objet sous Tauri (M6b). Les raccourcis suivent les
  maquettes : Ctrl+1 structure, Ctrl+2 rapport, Ctrl+3 données.
- **Contraste** : `text-3` sur `bg-selected` vaut 4,49:1 en thème sombre (sous 4,5:1). `tokens.css`
  n'est pas modifié ; une ligne sélectionnée n'emploie que `text` et `text-2`. Toutes les autres
  paires texte / fond des deux thèmes dépassent 4,5:1 (`text-disabled` exclu, WCAG 1.4.3).
- **Dialogues d'erreur** (Etats.dc.html) : le bloc « Détails techniques » de la maquette (appel
  système, errno, signature binaire) n'est pas repris — UI.ERR.01 interdit tout code système ; seule
  la précision du moteur (`MsgRef`) s'affiche sous le message. Les titres suivent le genre d'échec
  (fichier illisible, format non pris en charge, moteur injoignable, autre échec) : le moteur ne
  distingue pas un fichier distant (« Le serveur de fichiers ne répond plus ») d'une autre erreur de
  lecture, et « Continuer hors ligne » n'a pas d'équivalent. « Ouvrir comme ES brut… » : voir
  l'accueil (Tâche 21). Fond assombri derrière le dialogue (absent de la
  maquette, qui montre les dialogues seuls).
- **Champ du chemin** dans la barre d'outils : retiré à la Tâche 21 (comme dans la maquette) ;
  « Ouvrir… » et Ctrl+O affichent le dialogue d'ouverture (voir l'accueil, Tâche 21).
- **Menus** : Fichier (Ouvrir) et Affichage (bascules des trois panneaux) seulement ; Analyse,
  Outils et Aide sont posés inactifs (focalisables, infobulle « bientôt » / « versions suivantes »).
  Thème, langue et décimal/hexadécimal rejoindront Affichage avec les réglages (Tâche 22).
- **Barre d'outils** : seuls **Récents** et **Exporter la vue** restent inactifs à la fin de M6a
  (`aria-disabled`, focalisables, infobulle « (bientôt) » sans raccourci, comme les menus vides) ;
  Aller à l'image, Erreur préc./suiv. et Réglages sont actifs depuis leurs tâches (12, 22). Le menu
  Affichage ne porte que les bascules des panneaux (son infobulle ne promet rien d'autre).
- **Panneaux masqués** : réduits à un rail (40 px sur les côtés, 30 px pour le rapport, cotes de la
  maquette Portable) qui porte un bouton pour les réafficher ; le contenu replié des vues (icônes
  de l'arbre, compteurs du rapport) vient avec les vues.
- **Écran étroit** : en deçà de 1600 px de large (entre les 1366 et 1920 px des maquettes),
  structure, données **et rapport** sont repliés par défaut, comme dans la maquette Portable, tant
  que l'utilisateur n'a rien choisi ; les boutons de la barre d'outils perdent leur libellé.
- **En-tête de la vue centrale** : LED des onglets (Syntaxe, Transport) et description du flux
  sélectionné (codec, définition) absentes pour l'instant ; seul le PID du flux s'affiche.
- **Jetons ajoutés** à `tokens.css` (extraits des maquettes) : `--led-run-track` (piste de la LED
  « en cours » : `line-strong` en sombre, `line` en clair, comme Led.dc.html), `--shadow-tooltip`,
  `--shadow-dialog`.
- **États d'Etats.dc.html couverts par la coque** : les trois dialogues, le chargement et l'image
  non décodable (dans la vue, jamais en dialogue). La zone corrompue (arbre, rapport, barre de
  position) et la sélection de plage viennent avec leurs vues (Tâches 12, 15, 16).

## Vue Vidéo (Tâche 14)

- **Niveau de zoom** : le bouton à liste déroulante de la maquette est une liste native (`select`,
  « Ajusté · 63 % » quand l'ajustement est choisi), seule commande des paliers en fenêtre étroite
  (moins de 1600 px), où les boutons Ajusté / 50 / 100 / 200 / 400 % sont masqués comme dans la
  variante compacte. Les raccourcis (Ctrl++ / Ctrl+- / Ctrl+0, Maj+Y/U/V, G / Maj+G, T / Maj+T)
  s'affichent dans la partie « touches » des infobulles, pas dans leur texte. Ctrl+→ (image I
  suivante) est posé avec la navigation (Tâche 12).
- **Pixels** : 100 % = un pixel source par pixel CSS (le facteur d'échelle de l'écran n'est pas
  appliqué ; le canvas est agrandi par le navigateur en `image-rendering: pixelated`).
- **Bandeau de l'image** (bas gauche) : type d'image, « Déc. · Prés. », puis le **mode de
  décodage** (GPU / Logiciel, badge ajouté) et « corrompue » pour une image décodée malgré une
  erreur du flux (badge ajouté). Le code temporel de la maquette n'est pas affiché : l'instant de
  l'index n'est pas un horodatage pour un ES brut, et le PTS du flux vient avec le panneau Données
  (Tâche 13, rubrique Transport).
- **Image non décodable** : le texte sous le titre est la raison donnée par le moteur (avant le
  premier point d'accès aléatoire, lien rompu…), pas le texte générique de la maquette (zone
  corrompue). « Voir dans le rapport » n'est pas posé : il vient avec le rapport (Tâche 15).
  « Décodage depuis l'image I précédente (2 GOP) » devient « Décodage depuis le point d'accès
  précédent » (le nombre de GOP est un réglage).
- **Erreur de lecture** sur une image déjà affichée (fichier tronqué ou modifié) : bandeau
  d'avertissement sur l'image gardée, avec « Réessayer » (absent des maquettes).
- **Grilles** : les frontières de slices suivent les adresses des tranches (pas seulement des
  lignes horizontales), étiquette S*n* au premier bloc de la tranche ; tiles en tirets, étiquette
  T*n* en haut à droite de la tile. L'infobulle « Tiles » donne les colonnes et lignes de l'image
  affichée ; le bouton est inactif sans tiles (H.264, MPEG-2). Paire de champs : grille du premier
  champ seulement, étirée sur l'image. Barre du pointeur : « MB » au lieu de « CTB » hors HEVC.
- **Glisser, molette, double-clic** (déplacer, zoomer, ajuster) : posés ; la molette passe d'un
  palier au suivant.
- **WebGL2 indisponible** : message dans la vue (pas de repli de rendu côté Rust, spec §3.4).
- **Jetons ajoutés** à `tokens.css` (extraits de VideoView.dc.html, identiques dans les deux
  thèmes, sur l'image) : `--on-type`, `--grid-slice`, `--grid-tile`, `--overlay-label-bg`,
  `--overlay-bg`, `--overlay-text`, `--overlay-text-2`.
- ~~**Colorimétrie fixe** : la conversion est toujours BT.709 en plage limitée (16–235 / 16–240) ;
  le contrat ne porte ni la matrice ni la plage du flux. Effets : un flux en plage pleine
  (`yuvj420p`, JPEG/MJPEG, certains HEVC `video_full_range_flag = 1`) apparaît délavé (noirs gris,
  blancs ternes), et un flux SD en BT.601 a des teintes légèrement décalées (rouges et verts
  surtout). Les valeurs Y/U/V sous le pointeur restent exactes. À reprendre si le contrat expose
  `matrix_coefficients` / `video_full_range_flag` (ajout seulement).~~ Traité (M7, 2de partie,
  Tâche 8, 0d97489 et d835363) : matrice et plage du flux ajoutées au contrat v1, lues dans les
  jeux de paramètres de chaque image et appliquées au rendu (BT.601, BT.709, BT.2020 à luminance
  non constante, plage limitée ou pleine ; repli BT.601 jusqu'à 576 lignes, BT.709 au-delà).
- **Valeurs sous le pointeur sous 100 %** : quand le moteur réduit l'image (Ajusté sur une image
  plus grande que la vue, 50 %), les échantillons rendus sont des moyennes ; la barre affiche
  alors « Y – U – V – » avec l'infobulle « zoomer à 100 % ou plus pour lire les valeurs ». Position,
  bloc, slice et tile restent affichés (ils ne dépendent pas des échantillons).
- **Perte du contexte WebGL** : message dans la vue (« Affichage graphique interrompu »), image
  redessinée à la restauration (absent des maquettes).

## Navigation : vignettes, barre de position, « Aller à » (Tâche 12)

- **Nombre de vignettes** : d'après la largeur de la barre (vignette de 128 px au moins, écart de
  6 px, boutons, colonne « Aller à ») : 11 en 1920 px, 7 en 1366 px, jamais plus de 11 ; moins de
  7 seulement si la fenêtre est plus étroite que la maquette Portable.
- **Badge** : « IDR » pour une image IDR (au lieu de « I » de la maquette), « I » pour les autres
  images I. **Étiquettes** : VPS, SPS, PPS, SEI ; SH et GH en MPEG-2 ; l'AUD et l'extension de
  séquence ne sont pas affichés (ce ne sont pas des unités de paramètres au sens de NAV.THUMB.02).
- **Infobulle de vignette** : index de décodage et de présentation, puis position, paquet et PTS
  du flux (« estimé » s'il manque au flux) ; « clic droit : début / fin de sélection » n'est pas
  posé (découpe : V1). Image non décodable : case hachurée « non décodable » et ligne dans
  l'infobulle ; aucune vignette demandée au moteur pour elle. LED d'erreur ou d'avertissement sur
  les vignettes des images qui portent un message (maquette : LED « msg »).
- **Vignette impossible** : demande refusée par le moteur ou rendu WebGL2 indisponible : la case
  reste sans image (index et type affichés) et l'infobulle en dit la raison ; jamais « en cours »
  sans fin. Un seul arrêt de tabulation dans la liste (la vignette courante), le focus y suit
  l'image courante.
- **Taille des vignettes** : demandées au rapport largeur / hauteur de la première rendue (16/9
  supposé avant), image entière centrée dans la case.
- **Modes** : RAP retient aussi les points de reprise H.264 et les images I MPEG-2 (GOP ouvert
  compris, décision du porteur du 2026-12-08), infobulle complétée en conséquence. Dans les modes
  RAP et I, la fenêtre recule de la moitié des vignettes par `nav_targets` (cible `prev`).
- **« Aller à »** : index de présentation seulement ; l'instant « hh:mm:ss.ms » de l'infobulle de la
  maquette n'est pas pris (à décider : PTS du flux ou instant de l'index). Message de refus sous
  les modes (valeur non numérique, au-delà de la fin, pas encore indexée), l'image ne change pas.
  Ctrl+G et le bouton « Aller à l'image… » de la barre d'outils mettent le focus dans le champ.
- **Barre de position** : la partie indexée porte les images publiées réparties régulièrement ;
  un clic ailleurs que sur un repère mène à l'image la plus proche à cette échelle (voie clavier :
  Ctrl+G, « Aller à »). Les repères sont placés à l'octet de leur message dans le fichier, et le
  curseur à l'octet de l'image courante quand elle est dans la fenêtre des vignettes (même échelle
  que les repères ; sinon à l'échelle des images). Sur un multiplex à débit variable, le point
  cliqué et le curseur qui en résulte peuvent donc ne pas coïncider exactement. Les codes
  temporels aux deux bouts de la barre ne sont pas affichés (durée : panneau Données). La **zone
  corrompue** hachurée en rouge (Etats.dc.html) n'est pas posée : le contrat ne décrit pas de
  zone illisible (les messages 1.1 en donnent le début) ; à reprendre avec le rapport.
- **Repères** : un repère par 1/2000 de la barre (les messages tombés au même endroit sont
  regroupés, infobulle « (+n au même endroit) ») ; erreur l'emporte sur avertissement. Sur
  `tr_cc`, les 6 erreurs 1.4 et les 8 avertissements sont tous marqués (les 1.4 en 4 repères
  rouges). Un seul arrêt de tabulation parmi les repères (le plus proche du curseur) ; F8 / Maj+F8
  est la voie clavier vers les autres. Messages lus par pages de 500, la lecture reprenant après le
  dernier lu quand les compteurs du rapport changent ; 20 000 erreurs et avertissements au plus :
  au-delà (fichier saturé comme `tr_flood`), ni repère ni F8, et l'infobulle de la barre le dit
  (« Repères des 20 000 premiers messages seulement ») ; F8 au bout de la liste lue dit « Rien
  d'autre parmi les 20 000 premiers messages lus », jamais « aucune erreur ».
- **F8 / Maj+F8** : image suivante (précédente) en ordre de présentation qui porte une erreur ou un
  avertissement de la piste montrée, atteinte par `report_target` ; message « Aucune erreur ni
  avertissement après cette image » au bout, seulement si la liste lue est entière et à jour :
  sinon « Liste des messages indisponible : … » (lecture en échec) ou « Lecture des messages en
  cours » (lecture pas finie pour les compteurs courants). Chaque page lue est montrée aussitôt et
  gardée si la lecture est interrompue par de nouveaux compteurs. Boutons « Erreur préc. /
  suiv. » de la barre d'outils actifs.
- **Raccourcis** : ← / → (précédente / suivante du mode), Ctrl+← / Ctrl+→ (I), Début / Fin, Ctrl+G,
  F8 / Maj+F8, inactifs dans un champ de saisie et tant qu'un dialogue modal est ouvert (pour tous
  les raccourcis de l'application) ; les flèches restent au curseur de transparence
  de la vue et au groupe des modes quand ils ont le focus.

## Panneau Données (Tâche 13)

- **Bouton « Exporter »** de l'en-tête absent : l'export des données affichées (`export` de la vue
  `frame_data`) n'est demandé par aucune exigence de M6a ; seul « Masquer » (Ctrl+3) est posé.
- **Panneau replié** : rail générique de la coque (bouton qui rouvre le panneau) ; le badge du type
  et le texte vertical « Données · POC · PTS » de la maquette ne sont pas repris.
- **Copie** : clic sur la valeur (icône de copie visible au survol, au focus et sur la ligne
  copiée, fond `bg-selected`) ; pas de raccourci Ctrl+C (l'infobulle ne le cite pas). L'issue de la
  copie s'affiche en pied de panneau (« Copié : … », ou refus du navigateur), absent de la maquette.
  L'infobulle de la valeur (survol et focus) reprend l'explication de la clé puis « Cliquer pour
  copier la valeur ».
- **Séquence** : « Niveau / tier » vaut « 4.0 · Main tier » en HEVC et « 3.1 · — » hors HEVC (le
  tier n'existe pas : « — » du critère de DATA.SEQ.01) ; MPEG-2 donne le nom du niveau (« Main ·
  — »). Codec : « AVC / H.264 », « MPEG-2 Video ». Durée au format « 00:00:02.000 » dans les deux
  langues. Chroma monochrome écrite « 4:0:0 ».
- **Image** : MPEG-2 montre `temporal_reference` à la place du POC ; type sans `nal_unit_type`
  (badge seul et lettre du type). « Slices · tiles » : nombre de tranches, puis grille de tiles
  « colonnes × lignes » (« 1 × 1 » en HEVC sans tiles, « — » hors HEVC). AUD omis des paramètres
  présents (comme les vignettes) ; noms MPEG-2 normatifs (`sequence_header`…). Code temporel et AFD
  affichés seulement s'ils existent.
- **Transport** : la ligne « En-tête PES » (longueur et options) n'est pas posée — le contrat ne
  porte pas l'en-tête PES d'une image. PTS0 = PTS de l'image de présentation 0 de la piste ; écart
  calculé modulo 2^33. PTS estimé suffixé « (estimé, absent du flux) ».
- **Autres pistes de l'image** (DATA.ALIGN.01, rubrique ajoutée sous « Position », absente de la
  maquette) : une ligne par piste du programme, clé selon la nature (Audio, Sous-titres, Teletext,
  SCTE-35…), infobulle selon la règle d'alignement ; valeur « PID codec · n unités · instants », où
  l'instant est le PTS du flux, le PTS dérivé, ou l'instant d'arrivée (« arrivée 160 055 », sections
  SCTE-35) ; état ajouté s'il n'est pas complet (« liste peut-être incomplète », « près d'une
  discontinuité, jusqu'à N unités non alignées ») et unités sans instant comptées. Sous-titres
  CEA-608/708 : ligne « présents » quand l'image en porte.

## Rapport (Tâche 15)

- **Compteurs-filtres** : dans la maquette, les trois puces sont des bascules « afficher /
  masquer » toutes enfoncées par défaut ; ici, aucune puce enfoncée = tout le rapport, et cliquer
  une puce **ne garde que** cette gravité (RPT.FILTER.01 : « cliquer le compteur des erreurs ne
  laisse que les erreurs ») ; plusieurs puces enfoncées s'additionnent, un second clic relâche. Les
  nombres des puces suivent les autres filtres (famille, sous-famille, recherche), pas la gravité.
- **Famille** : liste native (`select`) des six familles du contrat (Fichier, Transport, Vidéo,
  Décodage, TR 101 290, Syntaxe) au lieu des familles de la maquette (TS, HEVC, H.264, Audio…) ;
  colonne élargie à 84 px pour « TR 101 290 ». **Sous-famille** : champ à saisie libre (nom exact)
  avec les sous-familles des lignes affichées en suggestions — le contrat ne donne pas la liste des
  sous-familles (`p1`, `p2`, `continuity`, `h264`…), affichées telles que le moteur les écrit
  (comme l'export texte), sans traduction.
- **Groupes** : en-tête d'un groupe = son premier message (colonnes renseignées) suivi du badge
  « × N » (occurrences, sourdine comprise) ; un groupe d'un seul message n'a ni flèche ni badge ;
  déplié, il montre tous ses messages enregistrés (le premier y figure aussi). Le titre générique
  de la maquette (« 1.4 Continuity count error ») n'existe pas au catalogue. Groupes coupés au-delà
  de 1 000 (`MAX_GROUPS`) : mention « 1 000 premiers groupes seulement » avec son infobulle
  (« décocher Regrouper pour voir tous les messages »). Regroupement actif par défaut, comme dans
  la maquette.
- **Liste** : une ligne active (fond `bg-selected`, filet accent) au clavier (↑ ↓, Page↑ Page↓,
  Début, Fin, → / ← pour déplier ou replier, Entrée = double-clic) ; un seul arrêt de tabulation
  (la liste, ligne active désignée par `aria-activedescendant`, la liste étant virtualisée). Au-delà
  de 8 millions de px (environ 360 000 lignes), la barre de défilement est mise à l'échelle (une
  position par ligne n'est plus garantie à la souris ; Fin et le clavier atteignent chaque ligne).
  Une autre session ou un autre filtre repart du haut de la liste. Redimensionnée, la liste ramène
  la ligne active dans la vue.
- **Virtualisation propre au lieu de `@tanstack/react-virtual`** (pile, docs/09) : la bibliothèque
  donne à la liste sa hauteur réelle (lignes × 22 px, 110 Mpx pour 5 millions de lignes), au-delà
  de la hauteur maximale d'un élément des navigateurs (environ 17 à 33 millions de px selon le
  moteur) ; les dernières lignes deviennent inatteignables (RPT.SCALE.01). La fenêtre des lignes est
  calculée ici (`ReportTable/pages.ts`), avec une barre mise à l'échelle au-delà de 8 millions de px.
- **Image courante** (UI.SYNC.01) : les messages de l'image courante (`report_of_frame`, 500 au
  plus) sont marqués dans la liste (filet gauche et colonne Image appuyés) ; la liste ne défile pas
  d'elle-même vers eux (la maquette ne montre pas ce suivi ; défiler à chaque image ferait perdre la
  ligne lue).
  ~~Écart connu (relevé en Tâche 19) : `report_of_frame` ne lisait que les messages rattachés à
  l'image sur le PID de la vidéo ; un message situé seulement par sa position, ou TR 101 290 d'un
  autre PID, n'était jamais marqué.~~ Corrigé à la Tâche 23 (ronde 1) : sélection aussi par plage de
  positions de l'image et par programme, nouvel index `messages_span` (voir « Balayages de
  l'écran principal et clôture »).
- **Barre** : le total (« N messages · G groupes », « · N en sourdine », « · analyse en cours »)
  remplace le texte « Indexation en cours » de la maquette ; un échec de lecture d'une page ou des
  compteurs s'affiche dans un bandeau sous la barre, avec « Réessayer », la liste restant affichée.
  Le bouton de repli de la maquette replie le panneau (Ctrl+2), comme celui du panneau Données.
- **Navigation** : double-clic ou Entrée sur un message → `report_target` → image courante de toutes
  les vues ; sans image (message global, image pas encore publiée) : « Ce message ne porte sur
  aucune image affichable » dans la barre. La sélection de l'élément de syntaxe ou de l'indicateur
  associé viendra avec les vues Syntaxe et Transport (Tâches 16 et 17).
- **Export** (dialogue absent des maquettes) : chemin saisi (complété par les entrées du dossier
  que le pont propose), format CSV ou texte (format proposé : `logs.export_format`), dossier
  proposé : `logs.work_dir` s'il est réglé, sinon celui du fichier ouvert ; nom
  « <fichier>-rapport.csv » (« -report » en anglais). Progression et annulation de la tâche du
  moteur dans le dialogue ; issue (fichier écrit, annulé, échec) dans le dialogue. Aucun message
  sous les filtres : « Aucun message à exporter », bouton Exporter inactif ; analyse en cours :
  « l'export ne contiendra que les messages déjà enregistrés ». Annuler pendant le lancement annule
  la tâche dès que le moteur la nomme ; un autre fichier ouvert ferme le dialogue au repos, et un
  export en cours finit sur « fichier fermé ». Ctrl+Maj+R
  ouvre le dialogue (raccourci de l'infobulle de la maquette ; dans un navigateur, il peut être pris
  pour « recharger sans cache » avant la page).
- **`frame_at` relu pour chaque ligne** (spec §3.8, report G2) : sur `tr_flood` (220 194 messages,
  sourdine désactivée), le défilement jusqu'au dernier message à travers le pont n'a pas paru lent
  à l'œil ; rien n'est mesuré (spec §3.3, §7). À reprendre en M6b si l'application réelle le montre.

## Arbre de structure (Tâche 16)

- **Lignes d'information** : la maquette y montre des valeurs que `structure` ne porte pas (débit
  du TS, version de la PAT, « pas d'accès conditionnel », ONID de la SDT, canaux, fréquence,
  langue et débit des pistes audio, langue des sous-titres). Affiché : TSID et taille des paquets
  (« Indexation… n % » pendant l'indexation) ; nombre de programmes sur la PAT ; rien sur la CAT
  et la SDT ; « PMT · PCR_PID 0x0100 · n flux élémentaires » puis le fournisseur de la SDT sur un
  programme ; `stream_type` sur chaque flux ; définition, images par seconde et profil sur une
  vidéo, lus dans la séquence de sa première image (`frame_data`, image 0), sans le niveau. Lecture
  en cours ou en échec dite sur place (« Définition en cours de lecture… », « Définition
  indisponible » avec la raison en infobulle).
- **Libellés** : codecs audio sous leur nom normatif du panneau Données (« Audio AAC (ADTS) » ;
  « Audio MPEG », le nom du codec disant déjà « audio », Tâche 23), le profil AAC n'étant pas connu (« AAC-LC » de la maquette).
- **Flux non analysés** (STRUCT.TREE.04, ronde 1) : le moteur dit ce qu'il analyse de chaque flux
  (`analysis` du nœud de flux, ajouté au contrat v1 : `indexed` piste vidéo indexée, `frames` audio
  découpé en trames, `transport` transport seul), à la même source que le découpage des pistes
  (`ma_ts::stream_unit`). L'interface ne décide rien d'après le codec. Un flux `transport` porte le
  libellé générique de sa nature (« Vidéo », « Audio », « Sous-titres », « SCTE-35 »…), la mention
  « non analysé » sur la ligne d'information (après le codec de la PMT s'il est connu, « AC-4 ») et
  le style grisé et italique de la maquette. Le critère de STRUCT.TREE.04 a suivi (libellés
  « Vidéo » / « Audio » et mention, au lieu de « Vidéo — non analysé »).
- **LED** : toujours l'état agrégé du moteur, y compris sur un flux non analysé (la maquette y
  montre une LED éteinte ; sur `ts_ref`, sous-titres et SCTE-35 sont « Conforme »).
- **PCR sur PID dédié** (STRUCT.TREE.02) : le moteur ne fait pas de nœud pour un PCR_PID qui n'est
  pas un flux de la PMT (aucun PID hors programme n'est inventé ni déplacé : l'arbre garde le
  rangement du moteur). L'interface ajoute sous le programme, après ses flux, une ligne « PID du
  PCR » avec le badge PCR, son PID, sans LED (ses messages comptent dans l'état du programme, dit
  en infobulle) — seulement si ce PID n'est ni la PMT du programme (badge PCR sur le programme,
  pas de PMT en double) ni un flux d'un autre programme (« PCR_PID 0x0201, flux du programme 2 »
  sur la ligne du programme). Relevé sur le pont, `ts_pcr_pid` (avant la ronde 1 : sous-titres et
  SCTE-35 portent désormais leur libellé générique et « non analysé » en information) :
  ```
  Transport Stream            TSID 1 · paquets de 188 o
    PAT                       1 programme                         0x0000    0
    SDT                                                           0x0011   17
    Programme 1 « MA Référence »  PMT · PCR_PID 0x01FF · 5 flux élémentaires · Media Analyzer   0x1000 4096
      Vidéo HEVC              1280 × 720 · 50 im/s · Main 10 · stream_type 0x24   0x0100  256
      Audio AAC (ADTS)        stream_type 0x0F                    0x0101  257
      Audio E-AC-3            stream_type 0x06                    0x0102  258
      Sous-titres — non analysé   stream_type 0x06                0x0103  259
      SCTE-35 — non analysé   stream_type 0x86                    0x01F4  500
      PID du PCR [PCR]        PID dédié au PCR, sans flux élémentaire   0x01FF  511
  ```
- **Recherche du rapport** : une recherche plein texte active affiche sous l'arbre « L'état des
  nœuds ignore la recherche du rapport » (le moteur compte les messages sans elle, docs/05 M6).
- **En-tête** : le bouton « Rechercher » (Ctrl+F) de la maquette n'est pas repris (aucune exigence
  MVP) ; « Masquer » replie le panneau (Ctrl+1). Infobulles des en-têtes de colonnes par le
  composant commun, au survol (en-tête décoratif, non focalisable) ; la mention du badge PCR est
  dans l'infobulle de sa ligne (une seule infobulle par ligne).
- **Rail replié** (STRUCT.TREE.08) : bouton qui déplie, puis une icône par flux avec sa LED et le
  résumé de ses messages en infobulle, comme l'arbre ;
  l'icône du Transport Stream de la maquette n'est pas reprise (elle ne sélectionne rien). Un seul
  arrêt de tabulation pour les icônes (flèches haut / bas entre elles).
- **Clavier** : un seul arrêt de tabulation pour l'arbre (`aria-activedescendant`) ; flèches,
  Début / Fin, ← / → pour replier ou déplier, Entrée ou Espace pour sélectionner un flux. Seuls les
  flux se sélectionnent (TS, tables et programmes n'ont pas de vue propre en M6a). L'infobulle de
  la ligne active (messages, état agrégé, « non analysé ») s'affiche sous l'arbre tant qu'il a le
  focus et décrit la ligne (`aria-describedby`) : l'infobulle au survol n'existe pas au clavier.
- **Relecture** : l'arbre est relu quand la génération du store diffère de celle de l'arbre affiché
  (égalité seulement), quand les compteurs du rapport changent, à la fin de l'indexation, à la fin
  d'une tâche d'analyse (états des indicateurs) et après une relecture de l'état (`resync`). Une
  lecture en vol n'est pas abandonnée : elle finit, puis l'arbre est relu une fois si besoin. Une
  seule lecture sert l'arbre, son rail et les onglets ; à l'ouverture, le store lit aussi la
  structure une fois pour choisir la première vidéo (STRUCT.TREE.06).
- **Hexadécimal** : PID et `stream_type` suivent `ui.hex_uppercase` (SET.DISPLAY.01) ; le choix
  décimal / hexadécimal des réglages vient avec la Tâche 22 (`format/pid.ts`).

## Vue Syntaxe (Tâche 17)

- **Offset** : en bits depuis le début de l'unité désemballée (contrat
  `SyntaxNodeView.bit_offset`), et non depuis le début de l'access unit (légende de la maquette).
  L'en-tête d'une unité dit sa place : « octet N » (1er octet de l'unité dans l'AU, après le code de
  début), sa taille dans le flux et ses octets d'émulation (« octet 20 · 7 octets · 1 octet
  d'émulation ») ; sa colonne « Long. » est la somme des bits de ses nœuds de premier niveau.
- **Libellés des unités** : à droite, selon le codec de la piste (`VideoInfo.codec`) : H.264 et
  HEVC, nom du type de NAL rendu par le moteur, tel quel, et son numéro (« IDR_N_LP (20) », « IDR slice (5) » : noms H.264 du moteur en prose, non traduits, comme
  le veut le brief) ; MPEG-2 : nom de la 1re structure et octet du code de début
  (« picture_header (0x00) »). Pas de « · slice 0 » (rang de tranche non rendu par le contrat). À
  gauche, « VPS 0 », « SPS 0 », « PPS 0 », ou le nom normatif du jeu MPEG-2 (`sequence_header`,
  extensions suivies du nom de leur 1re structure : « sequence_header · … »).
- **Sous-titres des volets** : à gauche les jeux en vigueur (« VPS 0 · SPS 0 · PPS 0 ») sans
  « activés par l'image N » (la ligne de chaque jeu le dit en infobulle : image qui le porte et
  octet de son AU dans le fichier) ; à droite « Image P (déc. D) · N unités · S octets », sans le
  type d'image.
- **Éléments en faute — SYN.ERR.01, à valider par le porteur** : couleur de la gravité de la règle,
  rendue par le moteur (champ `severity` ajouté au nœud, contrat v1 agrandi) : rouge pour une
  erreur, orange pour un avertissement, comme les LED. Tranché par le contrôleur : gravité du
  moteur. La valeur réservée de `syn_sps_reserved` (`syn-h264-sps-reserved-zero`) est un
  **avertissement** dans `ma-h264` : l'élément est **orange**, alors que le critère dit « en rouge »
  (note dans `syntaxe.yaml`). La couleur reste sur la ligne sélectionnée. Information : la maquette
  n'a pas de style de ligne ; LED « info » seule. La LED de l'en-tête d'une unité agrège ses
  éléments (erreur, puis avertissement, puis information).
- **Deux fautes au même bit** (spec §3.8) : le moteur rend les autres règles relevées au bit du
  champ (`more_faults`, ajouté au contrat v1) ; l'infobulle les liste toutes, après la règle du
  nœud. Les règles posées sur un groupe avant son premier champ restent au groupe, toutes
  (`UnitTree::group_rules` de `ma-bits`), jamais à ce champ.
- **Infobulle d'une ligne** : description traduite du terme quand le catalogue en a une
  (`term-<nom>` : `pic_order_cnt_lsb`, `slice_pic_order_cnt_lsb`, `profile_idc`, `level_idc`,
  `nal_unit_type`, `reserved_zero_2bits`), sinon « Élément » ou « Structure de syntaxe de la
  norme » ; puis les règles violées ; puis l'aide « Clic : sélectionner · Double-clic ou Entrée :
  déplier ». Les autres éléments n'ont pas de description propre (catalogue à compléter).
- **Valeurs** : décimal ou hexadécimal (`0x64`, casse de `ui.hex_uppercase`), signe « − » ; un
  drapeau vaut 0 ou 1 ; une donnée opaque (`slice_data`, charge de SEI) « — », sa longueur en
  bits dans sa colonne (la maquette écrit « 104 312 octets » dans la valeur).
- **Recherche** : par sous-chaîne du nom, dans les deux arbres ; toutes les correspondances sont
  soulignées d'accent et leurs parents dépliés, la première sélectionnée ; Entrée ou F3 : suivante
  (Maj : précédente) ; compteur « 1 / 3 » ou « aucun » ; à chaque image, compteur et sélection
  repartent de la première correspondance.
- **Pas à pas** : les arbres de l'image précédente restent affichés (marqués en cours) pendant la
  lecture de la suivante, sans passage par un état de chargement vide. Jamais au-delà : image
  absente de la fenêtre d'images (pas encore publiée, ou détail de son AU pas encore en base,
  image de tête d'une piste comprise) ⇒ « Image N pas encore indexée », fenêtre relue à chaque
  avancée de l'index ; lecture en échec ⇒ l'erreur et « Réessayer » à la place des arbres et de la
  vue hexadécimale.
- **Base déc/hex** : un seul arrêt de tabulation, flèches pour basculer.
- **« Message suivant (F8) »** de la maquette : bouton « Faute suivante » (élément en faute suivant
  des deux arbres), sans raccourci — F8 sert déjà à l'image suivante en erreur (Tâche 12).
  Raccourcis de la vue : Ctrl+H (base), Ctrl+F (recherche), F3, Ctrl+Maj++ / Ctrl+Maj+- (tout
  déplier / replier), Ctrl+Maj+H (vue hexadécimale).
- **Contrôle de syntaxe** (absent de la maquette) : à droite de la barre d'outils, bouton
  « Contrôler la syntaxe » (`start_analysis`, genre `syntax`) tant qu'aucune tâche n'existe pour la
  session, puis l'état de la tâche (en cours avec son avancement, fait, annulé ou en échec avec
  « Relancer le contrôle »). L'arbre montre les fautes de l'image lue ; le rapport ne reçoit les
  messages de syntaxe de tout le fichier qu'avec ce contrôle.
- **Mentions** sous les arbres : unités non détaillées (`omitted`, « N unités suivantes non
  détaillées (au-delà des 8 192 premières) »), image non interprétable, image endommagée ; arbre
  borné (`capped`) dit sur l'en-tête de l'unité (« arbre borné ») et feuilles `not_detailed_data`
  en italique avec leur infobulle.
- **Offset inconnu** (`offset_known` faux) : « octet — » sur l'en-tête de l'unité, mention sous
  l'arbre et infobulle : « Place des unités dans l'image qui porte le jeu inconnue : offsets non
  montrés. » suivie du message `lifecycle-param-units-unknown` du journal quand il y est. L'octet
  de l'AU porteuse dans le fichier (`offset`, exact) est dit comme tel dans l'infobulle du jeu,
  jamais comme place de l'unité ; la vue hexadécimale n'affiche aucun octet pour ces unités.
- **Vue hexadécimale** : octets de l'unité de l'élément sélectionné (adresses en octets depuis le
  début de l'AU qui la porte, `syntax_bytes`), octets d'émulation barrés (légende), octets de
  l'élément sur fond accent. Sous l'en-tête, ajouté : les bits de l'élément, octet par octet, bits
  de l'élément marqués (jusqu'à 8 octets ; au-delà, « bits détaillés pour 8 octets au plus » est
  dit). Octets reçus plus courts que l'unité : ceux qui existent sont montrés et le manque est dit.
  AU plus gardée par le moteur : erreur et « Réessayer », qui relit la syntaxe de l'image puis ses
  octets. Hauteur 150 px (120 en écran étroit) au lieu de 112 / 92 (une ligne de bits de plus).
  Clavier : un arrêt de tabulation, flèches entre les octets, Entrée sur l'octet actif = clic ;
  l'octet actif est décrit sous la grille tant qu'elle a le focus.
- **Lignes virtualisées** (fenêtre maison de `ReportTable/pages.ts`) dans les deux arbres et la vue
  hexadécimale ; un seul arrêt de tabulation par arbre, ligne active décrite sous l'arbre au focus.

## Vue Transport et proposition des analyses (Tâche 18)

- **Une ligne par indicateur, vue du moteur** : le contrat v1 grandit de `TrDashboard.indicators`
  (`IndicatorView` : les 13 indicateurs dans l'ordre de la norme, priorité, pire état de leurs
  lignes par `IndicatorState::worst`, occurrences des résumés réunies, première et dernière
  occurrence). L'interface n'agrège rien. Un indicateur sans ligne n'a jamais été contrôlé : il
  n'est « sans objet » (LED inactive, « — ») que si l'analyse est finie (`complete`) ; annulée, en
  échec ou en cours, il reste « pas encore évalué » (`pending`). Un `pending` d'une analyse qui ne
  tourne plus est dit « données insuffisantes » (LED inactive), jamais « en cours ». « Sans objet »
  ne dit « pour les PID choisis » que sous un filtre. Un indicateur désactivé le reste même quand
  le filtre écarte sa ligne sans PID.
- **13 indicateurs** (2.3a et 2.3b distincts, 2.4 = précision du PCR, 2.5 = PTS, 2.6 = CAT,
  numérotation du moteur) au lieu des 12 de la maquette (2.3 unique, 2.4 discontinuité, 2.5
  précision, 2.6 PTS). Noms normatifs (`Continuity_count_error`…) jamais traduits, infobulle
  `term-<nom>` traduite. Code « 2.3a » : colonne du code élargie à 30 px.
- **Colonne « Mesure max / seuil » absente** : le contrat ne rend pas la pire valeur mesurée par
  indicateur (seulement `mean_bps` de 2.4 par PID). À ajouter au contrat si le porteur la veut.
- **Première / dernière** : instant d'arrivée « hh:mm:ss.mmm » (`OccurrenceRef.arrival`, 27 MHz),
  « paquet N » sans horloge d'arrivée ; infobulle « Paquet N · position P · image I ». Clic : l'image
  de l'occurrence (`OccurrenceRef.frame`) devient courante ; bouton grisé si le moteur ne la situe
  pas. Pas de message du rapport sélectionné (la maquette l'annonce dans l'infobulle).
- **Filtres** : programme ou PID (l'un remplace l'autre). Un programme vaut les PID que l'arbre de
  structure du moteur range sous lui (PMT, flux, PID du PCR : les membres d'un programme pour le
  moteur), envoyés à `tr_dashboard` ; le contrat v1 grandit de `TrHistogramRequest.pids`
  (optionnel, rappelé dans `TrHistogram.pids`) et le moteur somme lui-même les histogrammes des
  PID demandés. Sélecteurs natifs au lieu des boutons à menu de la maquette.
- **Synthèse** : trois tuiles (priorité 1, priorité 2, part du fichier analysée) au lieu de quatre.
  Les tuiles de priorité comptent les erreurs et les avertissements que le moteur rend (pas de règle
  « P1 ⇒ erreur ») ; sans faute, « Aucune faute relevée » et LED neutre (information), jamais un
  « conforme » vert : des indicateurs peuvent être non évaluables, désactivés, sans objet ou pas
  encore évalués. Autres écarts :
  « Débit du multiplex » relève de la vue Débits (Tâche 19) ; « Paquets analysés » devient « Fichier
  analysé » en pour cent et en octets (`AnalysisRef.bytes_done`, le contrat ne compte pas les
  paquets). Sous-titre des tuiles : le premier indicateur en faute et ses occurrences (pas de PID
  ni de mesure).
- **Barre d'outils** : état de l'analyse reflétée (en attente, en cours avec son avancement et
  « résultats partiels », terminée avec la taille lue, interrompue, en échec) ; « Interrompre »
  (`cancel_job` de la tâche reflétée) pendant l'analyse, « Relancer » sinon (TR 101 290 et débits,
  une passe). Relecture du tableau en échec : « État de l'analyse inconnu », ni « en cours » ni
  bouton d'action, jusqu'à une lecture réussie. **Pas de bouton « Exporter »** (Ctrl+E de la maquette) : l'export d'une vue
  (`export_view`) n'est pas branché en M6a.
- **Histogrammes** : 48 parts sur l'étendue analysée en octets (`tr_histogram`), lues pour les
  seuls indicateurs qui ont des occurrences (les autres : parts vides, sans lecture) ; parts au-delà
  des octets lus grisées pendant l'analyse ; échelle des temps de l'en-tête (00:00 … 23:01) absente
  (le découpage est en octets). Couleur des parts touchées : celle de l'état de l'indicateur.
- **Informations PCR** (absentes de la maquette) : sous le tableau, pour le PID du PCR des
  programmes (sélecteur s'il y en a plusieurs) : 16 groupes de `pcr_info` (début, débit moyen,
  écarts extrêmes en ns, PCR jugés).
- **Résultats progressifs** : relecture du tableau de bord à chaque événement de la tâche
  `transport` (et après `resync`), sans minuterie ; une lecture en vol n'est jamais abandonnée,
  elle finit puis le tableau est relu une fois. Histogrammes et PCR relus quand le tableau avance.
- **Clavier** : la grille des indicateurs est un seul arrêt de tabulation (flèches, Début, Fin ;
  Entrée : première occurrence, Maj+Entrée : dernière), la ligne active décrite (état et
  infobulle de l'indicateur).
- **Bandeau « Analyses du fichier »** (aucune maquette) : sous les onglets de la vue centrale.
  Construit d'après `analyses` (genres disponibles, `auto === false`, jamais lancés), relu à
  l'ouverture, à `analysis_available`, quand les tâches changent et après `resync` : une page
  rechargée retrouve la proposition sans l'événement. Raison dite d'après le moteur ou les
  réglages seulement (mode de décodage logiciel rendu par le moteur, décodage matériel désactivé,
  lancement à la demande ; sinon une phrase générale), jamais déduite d'une absence de piste.
  « À lancer : TR 101 290, débits, syntaxe », boutons « Lancer » (`start_analysis` avec ces genres)
  et « Plus tard » (masqué pour la session). Lecture de `analyses` en échec : rien n'est proposé
  (un `start_analysis` en double remplacerait l'analyse de transport en cours et la reprendrait du
  début, voir `launch.rs`), l'échec est dit avec « Réessayer ».

## Vue Débits (Tâche 19)

Maquette : `BitrateView.dc.html`. Composant : `app/src/components/BitrateView/`. Écarts :

- **Navigation par le temps** (TS.BR.02, UI.SYNC.01) : un clic dans le graphe, ou Entrée sur le
  point actif au clavier, rend courante l'image que le moteur a située pour le point le plus proche
  de l'instant (`SeriesPointView.frame` : image de la piste courante qui contient le premier paquet
  du point, comme les occurrences TR 101 290). **Contrat agrandi** : `BitrateSeriesRequest.video`
  (facultatif), `SeriesPointView.frame` et `SeriesPointView.frame_pending` ; l'interface ne fait
  aucun calcul d'instant ni d'index. Index complet (`Progress::complete`), la dernière image
  contient la fin du fichier (`MediaFile::locate_frame_on`), pour les points de débit comme pour
  les messages du rapport situés par leur position ; indexation annulée ou en échec, une position
  non située ne l'est jamais (`frame_pending` faux, pas d'image). Sans image située parce que le point précède la première image,
  le point le plus proche qui en a une ; aucune : « Aucune image située à cet instant ». Point dont
  l'image n'est pas encore connue (index en cours) : « Position pas encore indexée », jamais une
  autre image ; la série est relue quand l'index avance. L'axe des temps va du début de la première tranche à la
  fin de la dernière : 50 % de sa largeur est 50 % de la durée mesurée.
- **Couleurs** : `uplot` dessine sur un canevas ; ses couleurs sont lues dans les variables du
  thème (`--series-1…6`, `--text`, `--text-3`, `--line`) et relues au changement de thème. Séries
  du thème clair ajoutées à `tokens.css` (valeurs de la maquette). Attribution : flux élémentaires
  sur `--series-1…4` dans l'ordre des PID (reprises au-delà de quatre), tables PSI/SI et PID absents
  de l'arbre sur `--series-5`, bourrage sur `--series-6`. **Une série par PID** (critère) : la
  maquette regroupe PAT, PMT, SDT et CAT en une série « PSI/SI » ; ici chacune a la sienne, toutes
  de la même couleur.
- **Empilement** : bandes empilées des débits du moteur (géométrie du dessin), courbe du total =
  `total_bps` du moteur (pas la somme des bandes). « Superposé » : chaque série depuis zéro.
- **Fenêtre** : 100 ms ou 1 s (par défaut), pour les extrêmes du tableau (`bitrate_stats`). « 10 ms »
  de la maquette absent : le moteur mesure par tranches de 100 ms. Sélecteur natif au lieu du bouton
  à menu.
- **Série ramenée** : le graphe demande `MAX_SERIES_POINTS` points ; si le moteur a regroupé des
  tranches, la vue le dit (« Série ramenée à N points : chaque point regroupe jusqu'à K tranches de
  100 ms »).
- **Curseur** : la maquette montre une ligne pointillée et une étiquette « 00:04:09 · vidéo 23,1
  Mbit/s » ; ici, ligne pointillée du curseur `uplot` (couleur d'accent) et étiquette du point actif
  (survol ou clavier) : instant d'arrivée, total, image située, débit de chaque PID. **Pas de repère
  de l'image courante** sur le graphe (il faudrait l'instant d'arrivée de l'image courante).
- **Tableau** : nature des PID lue dans l'arbre du moteur (libellé de la ligne de l'arbre, « PMT ·
  programme N » pour une PMT, « Bourrage (paquets nuls) » pour 0x1FFF, « PID absent de la
  structure » sinon). Ligne du total : « Total multiplex » (pas « Total (CBR) » : l'interface ne
  juge pas le débit constant), débit moyen du multiplex (`mux_bps`) ; min et max « — » (le moteur
  ne les rend pas pour le multiplex) ; **pas de part « 100 % »** (aucune somme faite par
  l'interface). Extrêmes inconnus : « — ». Sans PCR : débits « — » et mention « Aucun PCR : débits
  en bit/s inconnus, parts en paquets seulement ».
- **Interrompre, Relancer** : « Interrompre » (`cancel_job`) arrête toute la passe de transport ;
  son infobulle dit si l'analyse TR 101 290 s'arrête aussi (analyses de la tâche, `JobInfo.runs`).
  « Relancer » ne relance que les débits : une analyse TR 101 290 terminée reste la même, ses
  résultats gardés (vérifié côté moteur,
  `bitrate_relaunch_after_a_finished_pass_keeps_the_tr_analysis`).
- **Chargement du graphe** : `uplot` se charge à la première vue du graphe ; un échec est dit dans
  la zone du graphe avec « Réessayer ».
- **États** : sans analyse, « Lancer l'analyse des débits » (`start_analysis` avec `bitrate`) ;
  pendant une passe de transport en attente ou en cours, « Lancer » et « Relancer » sont désactivés
  (un `start_analysis` la reprendrait du début). Lecture du graphe en échec : dite dans la zone du
  graphe avec « Réessayer », jamais un graphe vide ; série vide : « Aucune tranche mesurée pour
  l'instant » pendant l'analyse, « Aucune tranche datée : le graphe est vide » après. Relecture à
  chaque événement de la tâche `transport`, sans minuterie.
- **Clavier** : le graphe est un seul arrêt de tabulation (flèches gauche et droite, Page
  précédente et suivante par dix, Début, Fin ; Entrée : aller à l'image du point) ; le tableau n'a
  pas d'élément focalisable. Entrée sans point actif : rien. L'étiquette du point actif décrit le
  graphe (`aria-describedby`) ; seuls les changements faits au clavier sont annoncés (région
  `status` à part), pas ceux du survol.
- **Débit moyen du multiplex** en haut à droite du graphe (maquette : « 25,00 Mbit/s ») : écrit
  avec l'unité choisie après arrondi (« 25,0 Mbit/s »).

## Barre d'état et journal du moteur (Tâche 20)

Maquette : `StatusBar.dc.html`. Composants : `app/src/components/StatusBar/`,
`app/src/components/LifecyclePanel/`. Écarts :

- **Format du conteneur** (« MPEG-2 TS · 188 o · 1 programme ») absent : le nombre de programmes
  n'est pas dans `FileInfo` ; ni le format ni la taille des paquets ne sont repris pour ne pas
  montrer une ligne à moitié. **Position** (« Image 12 452 / 69 092 · 00:04:09.040 ») absente : la
  barre de position (Tâche 12) la donne déjà. **Mémoire** (« RAM 612 Mo ») absente : le moteur ne la
  rend pas.
- **Indexation** : pourcentage = octets indexés / taille du fichier rendus par le moteur
  (`IndexInfo`), arrondi par défaut (jamais « 100 % » avant la fin) ; détail « 734 Ko / 1,79 Mo »
  sans durée restante (« ~38 s » de la maquette : aucune estimation faite par l'interface). Fin :
  « Indexation terminée » (LED conforme) au lieu de « Index en cache » (le moteur ne dit pas si
  l'index vient du cache) ; annulée : « Indexation annulée » (LED avertissement) ; en échec :
  « Indexation en échec : <message> » (LED erreur). « TR 101 290 : 3 erreurs, 1 avert. » absent :
  l'onglet Transport et l'arbre le disent. « Annuler » sans raccourci Échap (Échap ferme déjà
  dialogues, journal et menus) : infobulle sans « (Échap) ».
- **Ajouts** (aucune maquette) : tâches de fond de la session (analyse du transport, contrôle de
  syntaxe, export, reconstruction de la recherche ; dernière de chaque genre) en attente, en cours
  avec pourcentage et « Annuler », « tâche annulée », « tâche en échec (<message>) » ; une tâche
  finie s'efface. Mode de décodage de la piste montrée (« Décodage : matériel / logiciel /
  indisponible / inconnu », `decode_mode` du moteur ; rien tant que le moteur n'a rien rendu).
  Bouton « Journal (N) » qui ouvre le **journal du moteur** (`LifecyclePanel`, panneau non modal
  au-dessus de la barre, Échap le ferme) : messages du cycle de vie (`engine.ftl`) et replis du
  décodage de la session (« Image N : Décodage matériel en échec : passage au décodage logiciel
  (…) »). Liaison avec le moteur (« Moteur connecté / Connexion au moteur… / Moteur déconnecté »,
  `data-testid="connection"` repris du témoin de la Tâche 5, retiré de `App.tsx`), « Reconnecter »
  si elle est perdue, « Reconnexion en échec » si l'essai échoue.
- **Langue** : boutons FR / EN comme la maquette ; ils écrivent le réglage `ui.language` du
  moteur. Réglage « system » : le bouton de la langue résolue est enfoncé. Pas de raccourci
  Ctrl+Maj+L (infobulle sans raccourci). Refus du moteur dit dans la barre.
- **Annonces** : la barre n'est pas `role="status"` (la maquette l'est) : une région polie à part
  n'annonce que le dernier changement utile (fin de l'indexation : terminée, annulée, en échec ;
  repli du décodage ; liaison perdue ; reconnexion en échec), jamais le pourcentage ni un cumul.
- **Liaison perdue** : une indexation en cours devient « Indexation : N % au dernier relevé » (LED
  inactive, sans barre de progression), « Annuler » des tâches et de l'indexation inactif
  (`aria-disabled`) avec l'infobulle « Moteur déconnecté : l'annulation sera possible une fois la
  liaison rétablie ».
- **Banc du pont** (UI.STATUS.01) : indexation retenue à mi-parcours par un crochet de test du pont
  (`MA_TEST_HOLD_INDEX`, feature `ma-bridge/test-hooks` ⇒ `ma-ts/test-hooks`,
  `HoldPoint::Published`), relâchée par l'annulation ; sur `h264_720p_closed` (29 %) et non
  `ts_ref` comme le plan le nommait : les images de `ts_ref` ne sont décidées qu'à la fin du
  fichier, il n'est prêt (`wait_first_frame`) qu'indexé en entier. Le pont du banc est construit à
  part (`<target>/e2e`) ; celui de `<target>/debug` (`cargo xtask ui serve`) n'a jamais ce crochet.

## Accueil et ouverture d'un fichier (Tâche 21)

- **Écrans** : l'écran principal n'existe qu'avec un fichier prêt ; sans fichier (aucune session,
  fichier fermé, ouverture en échec ou format à choisir), l'accueil. Un autre fichier ouvert depuis
  l'écran principal le garde jusqu'à l'issue de l'ouverture (l'état des vues n'est pas perdu) ;
  pendant une ouverture lancée depuis l'accueil, celui-ci dit « Ouverture de <chemin>… ».
- **État intermédiaire de l'écran principal** (absent des maquettes) : de la demande d'ouverture à
  la session prête, la barre de titre dit « Ouverture de <chemin>… » à la place du fichier ;
  l'ancienne session est fermée, la nouvelle `opening` : les vues, qui n'interrogent le moteur que
  sur une session prête, restent vides (onglets inactifs) sans requête ni erreur, puis se
  remplissent. Une ouverture en échec rend l'accueil et son dialogue d'erreur.
- **Réglages après mémorisation** : une extension mémorisée par le moteur (`open … remember`) rend
  périmée la copie des réglages de l'interface ; elle est relue quand le fichier est prêt, et
  toute écriture (`set_settings`, qui remplace l'ensemble) part des réglages relus juste avant
  (`saveSettings` reçoit une modification, pas des réglages complets).
- **Zone de dépôt** absente en M6a (`Host.canDropFiles` faux : le navigateur ne donne pas le chemin
  d'un fichier déposé) ; elle vient avec Tauri (M6b, UI.WELCOME.01 reste `validated`). Le cadre en
  pointillés de la maquette est gardé autour du bouton « Ouvrir un fichier… ».
- **« Parcourir le serveur de fichiers… »** non repris : sans dialogue natif, la saisie du chemin
  (avec autocomplétion) sert aussi pour un partage monté. Depuis le 2026-12-15, la fenêtre
  « Ouvrir un fichier » parcourt aussi un partage monté (voir « Retours du porteur traités »).
- **Extensions affichées** : celles que le moteur reconnaît (`KNOWN_EXTENSIONS` : `.ts .m2ts .mts
  .tts .trp · .h264 .264 .avc · .h265 .265 .hevc · .m2v .mpv`), et non la liste de la maquette
  (`.mpg .mpeg` n'y sont pas : le format y est demandé à l'ouverture).
- **Fichiers récents** : colonne « Index » (En cache / À indexer) remplacée par « État »
  (Disponible, Introuvable, Modifié, État inconnu si l'hôte ne répond pas, Vérification… pendant la
  lecture) — reformulation de UI.WELCOME.01 (index en base temporaire depuis M2b). « Modifié » :
  taille ou date de modification lues par `Host.stat` différentes de celles notées à l'ouverture
  (lues aussi par `Host.stat`) ; une date non notée (hôte muet à l'ouverture) ne se compare pas. La
  ligne d'information sous le nom (programmes, codecs) n'est pas reprise : les récents ne gardent
  rien de l'analyse ; elle porte la raison d'un état Introuvable / Modifié / inconnu. Date
  « Ouvert » en date et heure (pas de « Hier »). « Effacer la liste » n'apparaît qu'avec des
  récents ; un récent introuvable reste ouvrable (le moteur dit l'échec). Liste à un seul arrêt de
  tabulation (flèches, Début/Fin, Entrée).
- **Panneau « Formats et analyses disponibles »** : rubriques « Conteneurs et flux » et
  « Analyses » de la maquette ; la rubrique « À venir » (feuille de route) n'est pas reprise.
- **Dialogue d'ouverture** (remplacé le 2026-12-15 par la fenêtre « Ouvrir un fichier », voir
  « Retours du porteur traités » ; absent des maquettes, style des dialogues d'Etats.dc.html) : chemin du
  fichier en `combobox`, entrées du dossier proposées par `Host.complete` (flèches, Entrée complète
  un dossier ou ouvre un fichier), Entrée ouvre la saisie. Après un échec, « Choisir un autre
  fichier… » le rouvre sur le chemin en échec.
- **Choix du format** (état `needs_format`, absent des maquettes, même style) : MPEG-2 TS,
  H.264/AVC, H.265/HEVC, MPEG-2 Video, le format reconnu par le moteur coché d'avance ; case
  « Toujours ouvrir les fichiers « .xyz » dans ce format » cochée par défaut. Le moteur mémorisait
  toujours l'association d'un format imposé (M5) : le contrat a grandi (`OpenRequest.remember`,
  absent = mémorisée comme avant) pour que la case décochée ne mémorise rien. Annuler ferme la
  session « format à choisir ».
- **« Ouvrir comme ES brut… »** (dialogue « Format non pris en charge » de la maquette) non repris :
  à trancher par le porteur (le choix du format pourrait s'y brancher, mais le moteur ne
  mémorise rien pour une extension connue).
- **Menu Fichier** : « Fermer le fichier » ajouté (retour à l'accueil). Le bouton « Récents » de
  l'écran principal reste inactif : les récents sont sur l'accueil.
- **Mock** : les enregistrements commencent par la relecture de `session` avant toute ouverture
  (état `idle`, appel réel du moteur ajouté au scénario de `cargo xtask mock record`) : le mock
  s'ouvre sur l'accueil, et ses specs ouvrent le fichier enregistré par son chemin.

## Fenêtre des réglages (Tâche 22)

Maquette `Reglages.dc.html`. La fenêtre ne montre que des réglages qui existent (moteur ou
préférences de l'interface) ; les lignes de la maquette sans réglage derrière sont retirées, pas
posées inactives — sauf les journaux persistants de la section Journaux, montrés inactifs et
marqués « bientôt » (point tranché par le contrôleur, appliqué à la Tâche 23 : voir la synthèse,
point 2).

- **Disposition** : en-tête, navigation des quatre sections (Affichage, Journaux, TS / TR 101 290,
  Vidéo) à gauche, section à droite, pied Annuler / Appliquer / OK, cotes de la maquette ; la
  fenêtre est un dialogue de 1 100 × 720 px au plus (ramené à la fenêtre), et non la page entière.
  Sections en onglets verticaux (un arrêt de tabulation, flèches, Début / Fin). Ouverture : bouton
  « Réglages » de la barre d'outils ou Ctrl+, ; section de la vue courante (Transport et Débits ⇒
  TS / TR 101 290, Vidéo ⇒ Vidéo, Syntaxe et accueil ⇒ Affichage).
- **Champ « Rechercher un réglage »** et **« Valeurs par défaut »** (pied) non repris : la recherche
  n'a pas d'objet sur quatre sections courtes ; les valeurs par défaut sont celles du moteur, que
  l'interface ne recopie pas (il faudrait un ajout au contrat). À trancher par le porteur.
- **Affichage** : Langue Système / Français / English (« Système » ajouté : les boutons FR/EN de la
  barre d'état écrasaient `ui.language = "system"` sans retour) ; Thème Sombre / Clair / Système ;
  Densité Compacte / Confortable (préférence de l'interface, lignes de 28 px en confortable).
  « Afficher les valeurs de syntaxe en hexadécimal par défaut » (préférence de l'interface : base de
  la vue Syntaxe à son ouverture et quand le réglage change) ; « Chiffres hexadécimaux en
  majuscules » (`ui.hex_uppercase`, arbre, syntaxe, transport) remplace « Afficher les PID en
  hexadécimal et en décimal » (aucun réglage). « Zoom sans lissage » (toujours au plus proche
  voisin) et « Références normatives dans les infobulles » (toujours là) non repris.
- **Journaux** : la maquette décrit des journaux persistants du rapport (fichier journal, dossier
  des journaux, écraser / versionner, messages d'information), que le moteur n'a pas. La section
  porte ce qui existe : dossier de travail (`logs.work_dir`, **modifiable**, appliqué au prochain
  fichier ouvert — G3 : la spec §3.5 le disait en lecture seule, le critère de SET.LOG.01 le veut
  modifiable), dossiers proposés par `Host.complete` ; sourdine après N occurrences
  (`report.mute_after`, décochée ⇒ 0) ; format d'export par défaut (`logs.export_format`).
- **TS / TR 101 290** : codes et noms des indicateurs du moteur (2.3a, 2.3b, 2.4 précision PCR, 2.5
  PTS, 2.6 CAT), non ceux de la maquette (2.3 à 2.6 décalés, pas de CAT). Seuils réglables : 1.3,
  1.5 (intervalle), 1.6 (délai), 2.3a (intervalle), 2.3b (saut), 2.4 (tolérance ns), 2.5
  (intervalle) ; « Hystérésis » de 1.1 non reprise (aucun réglage). Ajoutés : « 1.6 : surveiller aussi
  les flux de données » (`pid_missing_all_streams`), fenêtre du débit moyen (bornes du contrat),
  lancement des analyses Automatique / À la demande / Toujours (`analysis.launch`) à la place de
  « Lancer l'analyse automatiquement ». « Standard DVB » non repris (aucun réglage). « Tout
  cocher » ne coche que les 13 indicateurs (pas « Ignorer TEI », qui n'en est pas un).
- **Vidéo** : décodage matériel, nombre de GOP par saut (bornes du contrat dans l'infobulle) ;
  « Cache d'images décodées », « Mode par défaut de la barre de vignettes » et « Nombre de
  vignettes » non repris (aucun réglage). Ajouté : **formats imposés par extension**
  (`formats.extensions`, absent des maquettes) — extension rangée en minuscules sans point,
  extension vide et collision (« .TS » et « ts ») refusées à la saisie (report 05).
- **Application** : Appliquer et OK n'écrivent que les champs modifiés dans la fenêtre, sur les
  réglages relus juste avant ; l'écriture est conditionnelle (contrat : `SetSettingsRequest.expected`,
  erreur `settings_changed`) et refaite sur une nouvelle relecture si le moteur a changé les
  réglages entre-temps (extension mémorisée à l'ouverture d'un fichier) — 3 essais, puis l'échec
  est dit. Une valeur changée à la fois dans la fenêtre et par le moteur entre-temps (format d'une
  extension mémorisé à l'ouverture d'un fichier) prend la valeur de la fenêtre, et le pied le dit
  (« Votre choix a remplacé une valeur changée par le moteur pendant l'édition : extension .es »). Une valeur
  ramenée aux bornes par le moteur garde la fenêtre ouverte et affiche son message
  (`settings-clamped`). Échec de lecture ou d'écriture dit dans la fenêtre ; un échec d'écriture
  n'applique rien, préférences de l'interface comprises. Pendant l'enregistrement, les champs
  restent modifiables : la saisie est gardée sur les réglages appliqués (lignes d'extension
  fusionnées une à une), dite non appliquée, et OK ne ferme pas la fenêtre dessus.
- **Extensions** : une seule règle de rangement des deux côtés (espaces autour et points de tête
  retirés, minuscules), testée par la même table dans le moteur et l'interface ; le moteur retire
  désormais aussi les espaces autour, écarte une clé vide une fois rangée, et cherche l'extension
  d'un fichier ouvert par la même règle.

## Balayages de l'écran principal et clôture (Tâche 23)

Quatre balayages sur le pont (`app/tests/bridge/sweeps.spec.ts`, `pseudo.spec.ts`, aides
partagées dans `sweep.ts`), à 1920 × 1080, sur les huit états de l'écran principal (quatre
onglets centraux × deux onglets du panneau Données, chaque vue chargée) :

- **Infobulles** (UI.TOOLTIP.01) : tout élément interactif visible (boutons, champs, onglets,
  séparateurs, curseurs, radios, cases, lignes sélectionnables `[role=row][aria-selected]`,
  éléments focalisables) et toute clé de donnée (clés du panneau Données, en-têtes de colonnes,
  cellules d'en-tête comme libellés des lignes d'en-tête décoratives de l'arbre et des volets de
  la Syntaxe) a une infobulle (`data-tip` non vide), sur lui-même ou sur
  le `label` ou le `radiogroup` qui l'entoure (règle du composant `Tooltip` : une liste native ou un
  groupe de radios porte l'infobulle sur son conteneur). Infobulles au focus vérifiées sur une
  valeur du panneau Données et sur « Ouvrir ».
- **Tabulation** (UI.A11Y.01) : depuis le haut de la page, Tab parcourt tous les éléments
  tabulables (un arrêt par groupe de radios natif), chacun avec le contour de focus de la maquette
  (`2px solid` de `--focus`), et passe par les huit zones (menus, barre d'outils, structure, vue,
  données, vignettes, rapport, barre d'état).
- **Langue anglaise** (I18N.LANG.01) : navigateur en `en-US`, aucun texte visible ni infobulle,
  `aria-label`, `title`, `placeholder` ou `aria-valuetext` ne porte de caractère accentué français
  ni de mot français courant de l'interface.
- **Pseudo-langue** (I18N.PSEUDO.01) : `?pseudo=1`, chaque texte visible est transformé (⟦…⟧),
  sauf les données (nombres, hexadécimal, unités) et les noms normatifs ou du fichier, marqués
  `translate="no"` ; aucun texte ne déborde de sa boîte (débordement horizontal sans ellipse ni
  défilement, ou vertical au-delà de 4 px). **Troncature voulue** : un texte coupé par
  `text-overflow: ellipsis` n'est pas un débordement — c'est le traitement prévu des colonnes
  étroites (en-têtes, cellules du rapport, chemins), dont l'infobulle donne le texte entier ; le
  balayage vérifie que rien ne dépasse sans cette coupe, pas que tout tient en entier.
  La pseudo-langue n'existe que dans les constructions de développement et `dist-mock/` : son code
  (`i18n/pseudo.ts`) est chargé par `import()` sous la condition de construction de `main.tsx`, et
  n'est donc pas construit dans `dist/` ; `cargo xtask ci` le vérifie (étape « mock hors de dist »,
  motif `⟦`). Ce balayage sert `dist-mock/` par le pont (option `build` du banc), sans `?mock=`,
  donc sur le vrai moteur.
- **Synchronisation** (UI.SYNC.01, toutes les vues) : sur `tr_cc.ts` (fichier du plan ; rapport à
  plat, famille Transport : 8 messages situés par leur seule position, aux images 50, 150, 200 et
  300), vignette 3, clic au milieu du graphe des débits (image 250), « Aller à » 200, double-clic
  sur la rupture de continuité de l'image 50 : à chaque fois la vignette sélectionnée, la barre de
  position, le panneau Données, la vue Vidéo et la vue Syntaxe (`data-pres` égal), et les lignes
  courantes du rapport (`data-current` sur exactement les lignes dont la colonne « Image » vaut
  l'image) sont sur la même image. Lignes repérées par l'identifiant du message (`data-msg`) et
  leur image (`data-pres`), jamais par leur texte.

**Défauts trouvés et corrigés** :

- **Rapport et image courante** (ronde 1) : `report_of_frame` ne rendait que les messages
  rattachés à l'image sur le PID de la vidéo ; les messages du transport situés par leur seule
  position (ruptures de continuité de `tr_cc`, sur l'audio) et les messages TR 101 290 n'étaient
  jamais marqués. Corrigé dans le moteur : `report_of_frame` rend exactement les messages dont la
  colonne « Image » (`report_target`) est l'image demandée — rattachés à l'image dans un programme
  dont la piste est la vidéo de référence, ou situés par leur position dans l'intervalle de l'image
  (`MediaFile::frame_span_on`, `TsIndex::frame_span`, même règle que `locate_frame_on`) ; index
  partiel `messages_span` de la base (schéma 12). Le contrat ne change que par sa documentation.
- **Infobulles des lignes et des en-têtes en `span`** (ronde 1, balayage élargi) : lignes du
  rapport (description entière et « Double-clic ou Entrée : aller à l'image concernée »), colonnes
  « Élément », « Valeur » et « Interprétation » des volets de la Syntaxe.
- **Libellé « Audio MPEG audio »** (anglais « MPEG audio audio ») : « Audio MPEG » / « MPEG audio »
  (ronde 1).
- **Niveau rendu par un message du moteur** marqué non traduisible (ronde 1) : le niveau et le tier
  ne sont marqués `translate="no"` que s'ils sont des noms normatifs, comme le profil.

- Infobulles manquantes sur les en-têtes de colonnes du rapport (Type, Famille, Sous-famille,
  Description), de la grille TR 101 290 (Priorité 1 / 2, Occurrences, Dernière), du tableau des
  PCR (Début, Débit moyen, Écart min., Écart max., PCR jugés) et du tableau des débits (PID, Type) :
  ajoutées (clés `*-tip` des deux catalogues).
- En-tête « Occurrences » de la grille TR 101 290 qui débordait en pseudo-langue (99 px pour
  70 px) : ellipse sur les en-têtes Occurrences et Dernière (l'infobulle donne le texte entier).
- Données affichées comme du texte traduisible : nom et dossier du fichier, libellés PAT / CAT /
  SDT, PCR, `stream_type` et fournisseur, codes TR (« 2.3a »), types et étiquettes des vignettes,
  « I » de la navigation, valeurs normatives du panneau Données (codec, profil nommé, niveau,
  aspect, type, jeux), Y / U / V, grilles S*n* / T*n*, sous-titre du volet des jeux de la vue
  Syntaxe, type d'un PID des débits : marqués `translate="no"` (ni traducteur du navigateur ni
  pseudo-langue).

**Écarts et questions ouvertes** :

- **Niveau HEVC** : « 4.0 · Main tier » garde « tier » en dur (terme normatif), en anglais dans
  l'interface française.
- **Balayages à 1920 px seulement** : la pseudo-langue n'est pas balayée à des largeurs plus
  petites, où des textes allongés pourraient déborder (report M6b).
- **Fenêtres hors écran principal** (accueil, réglages, dialogues) : hors de ces balayages
  (UI.TOOLTIP.01 et UI.A11Y.01 visent l'écran principal) ; leurs propres tests (Tâches 21, 22) en
  vérifient une partie seulement.

**Documents** : `05` (ligne M6 scindée en M6a / M6b, reports de M6 traités barrés avec leur tâche
et leurs commits, reports M6b nommés, point de passage n° 3 « revue de l'interface sur le vrai
moteur »), `BUILD.md` (§3 « Interface » : Node 24, `npm ci`, navigateur de Playwright,
`cargo xtask ui serve`, `ui check`, étapes de l'interface dans `cargo xtask ci`),
`contract/README.md` (répartiteur, pont, ajouts de M6a au contrat), statuts des exigences.

## Revue finale de M6a — vague de corrections (2026-12-15)

Trois relectures finales (moteur et outillage Rust, cœur de l'application, vues et tests) ;
tous leurs constats sont corrigés dans une seule vague, chacun avec un test rouge avant, vert
après (le détail, constat par constat, est dans le rapport de la vague). Gardés pour M6b, sur
décision du contrôleur : maintien de la connexion WebSocket (Ping/Close), doublons de
`cargo deny`, fermeture des menus sur `relatedTarget` nul (WebKit).

**Moteur, pont, outillage** :

- **Écrivain de la base** : un lot envoyé pendant une retenue (crochet de test) rejoint la
  transaction qui suit la libération, au lieu d'une transaction à part (cause du test instable
  `runs::held_writer_commits_nothing_until_released`).
- **`report_of_frame`** : requête à paramètres liés (cache des requêtes préparées), et les
  messages TR 101 290 ne vont qu'à la vidéo de référence ; histogramme TR d'un ensemble de PID en
  une seule requête (`pid IN (…)`).
- **Pont** : file d'envoi d'un client bornée en octets (64 Mio ; dépassement : client coupé),
  réponse 500 si une lecture d'octets est interrompue, chemins relatifs refusés par `/host`
  (400) ; **jeton** : le navigateur l'envoie comme sous-protocole WebSocket
  (`ma-bridge`, `ma-token.<jeton>`), plus dans l'URL de la connexion (le paramètre `token` reste
  admis pour les clients hors navigateur et les tests).
  *Note du 2026-12-16 (M6b, Tâche 9, c52dad0)* : le paramètre `token` n'est plus admis sur
  `/ws` (`/ws?token=…` → 401, même avec le bon sous-protocole) ; le jeton passe par le seul
  sous-protocole. `?token=` reste sur l'URL de la page (`/media-analyzer/?token=…`), lu puis
  retiré de l'historique.
- **Dossier de travail distant** ramené au dossier de démarrage : nettoyage compté une seule fois.
- **`cargo xtask ui serve`** : dossier cible absolu, processus du pont jamais signalé après sa
  fin, verrou tenu pendant le lancement du pont et de Vite.
- **Catalogues** : trois lignes `}` rejetées (Junk) par Fluent après `tr-kpi-occ` retirées ; un
  test refuse désormais toute entrée Junk des catalogues.

**Application** :

- **Instantané et événements** : l'instantané de reprise ne fait jamais reculer la session, les
  tâches ni le cycle de vie (fusion monotone) ; les événements reçus pendant le premier instantané
  sont rejoués après lui. Un rafraîchissement n'interrompt plus la lecture en vol : il est relu
  une fois après elle.
- **Reconnexion automatique** du pont (attente doublée jusqu'à 30 s), démarrage robuste
  (préférences en mémoire si le stockage du navigateur est refusé ; rendu après le chargement des
  catalogues, échec compris).
- **Image courante absente de l'index** (vues Syntaxe et Données, règle commune `useFrameItem`) :
  l'image est cherchée par son rang de présentation (le panneau Données prenait la première image
  rendue) ; « Image N pas encore indexée » tant que l'indexation avance (fenêtre relue quand elle
  progresse) ; **« Image N non indexée »** quand l'indexation s'est arrêtée avant elle (annulée ou
  en échec) — plus de « chargement » ni d'attente sans fin.
- **Convention modale unique** (`components/Dialog/modal.ts`) : tout dialogue monté rend l'écran
  derrière inerte (le dialogue d'export du rapport ne le faisait pas), une seule garde de
  tabulation, focus rendu à l'élément d'origine s'il est encore dans le document.
- **Infobulles** : celle d'un échec de l'histogramme TR passe par l'infobulle commune (plus de
  `title` natif) ; une infobulle ouverte par le focus clavier reste ouverte quand le pointeur
  quitte l'élément ; termes du glossaire (`Term`) par l'infobulle commune.
- **Bandeau des analyses** : relu à chaque étape du cycle de vie ; « Lancer » inactif tant que la
  relecture qui suit une nouvelle tâche n'est pas revenue (jamais une passe tout juste lancée
  depuis une vue remplacée).
- **Divers** : statistiques de séquence relues selon la cadence de la piste courante (remise à
  zéro au changement de vidéo) ; menu Fichier sans « Fermer le fichier » pendant une ouverture ;
  titre « Ouverture de … » coupé par des points de suspension ; seuils TR 101 290 remplacés nommés
  avec leur libellé ; une seule conversion d'échec (`asFailure`) et un seul motif lancer /
  interrompre (`useSessionAction`) ; tout `console.error` inattendu fait échouer le test qui
  l'écrit.

**Tests** : les valeurs de DATA.TS.01, DATA.PIC.01 et DATA.ALIGN.01 sur le pont sont écrites en
dur, établies sans le moteur (`ffprobe -show_packets` du corpus généré et manifeste), au lieu
d'être relues dans les réponses du moteur. Les trois tests instables (écrivain de la base,
SyntaxView, ExportDialog) sont corrigés à la cause et passés en boucle (100 et 20 répétitions).

## Issues des points ouverts à la fin de M7 (Tâche 16, 2026-12-19)

Passage demandé par la spec de M7, 2de partie (`docs/superpowers/specs/2026-12-16-m7-exigences-publication-design.md`
§7). Le porteur a déjà décidé (même spec, §2) : dix travaux d'interface à faire, colonne « Mesure
max / seuil » et « Valeurs par défaut » après le MVP, **tous les autres écarts de ce document
acceptés** — acceptation définitive avec le oui du porteur sur la page de comparaison (question 5). Issues : **traité** (commit), **accepté** (écart accepté par cette décision),
**reporté** (raison et jalon), **question** (posée au porteur, numéro de la liste de
`05-feuille-de-route-mvp.md`, « Reports de M7 »).

| Point (section de ce document) | Issue |
|---|---|
| Synthèse 1 : critères réécrits à la Tâche 10 de M6a, STRUCT.TREE.04, SYN.ERR.01 | SYN.ERR.01 **traité** (décision du porteur, 52ae779) ; les autres : **question 14** |
| Synthèse 2 : SET.LOG.01 et section « Journaux » | **traité** (spec §2 n° 10 ; 946380a : réglages « bientôt » retirés, description alignée) |
| Synthèse 3 : statuts des exigences | **traité** pour les exigences d'interface et de la fenêtre (Tâches 11 et 13 : 12394f2..fdfabf2, 3147c37) ; restent `validated` UI.LAYOUT.01 et I18N.LANG.01 (**question 5**) et les neuf mesures (campagne de livraison ; **questions 1 à 4**) |
| Synthèse 4 et Vue Syntaxe : SYN.ERR.01 (rouge ou orange) | **traité** (52ae779) |
| Synthèse 5 et Arbre : PID hors programme, « PID du PCR » | **accepté** |
| Synthèse 6 : graphe des débits sans repère de l'image courante | **traité** en M6b (Tâche 8, 0fb656d, 6f2840b) |
| Synthèse 7 et Coque : contraste `text-3` sur `bg-selected` | **accepté** par la formule générale de la spec (paire évitée, `tokens.css` inchangé), signalé dans la **question 5** |
| Synthèse 8 : licences des outils de développement npm | **question 13** (licences élargies en M6b) |
| Synthèse 9 : unités de taille en base 1024 | **accepté** |
| Synthèse 10 et Débits : une série par PID pour les tables | **accepté** |
| Synthèse 11 : « Exporter la vue » de la barre d'outils, Exporter de Transport (Ctrl+E) | **traité** (3072df4, 5d38869) |
| Synthèse 11 : « Récents » de la barre d'outils | **traité** (6942049) |
| Synthèse 11 et Coque : menus Analyse, Outils, Aide | **traité** (6942049, 58f5272 : Analyse et Aide, Outils retiré) |
| Synthèse 11 et Coque : LED des onglets, description du flux dans l'en-tête | **traité** (f1c0378, 92f3a16) |
| Synthèse 11 et Transport : colonne « Mesure max / seuil » | **reporté après le MVP** (spec §2 ; ajout au contrat) |
| Synthèse 11 et Réglages : « Valeurs par défaut » | **reporté après le MVP** (spec §2 ; ajout au contrat) |
| Synthèse 11 et Réglages : « Rechercher un réglage » | **reporté après le MVP** (hors périmètre de la spec M7) |
| Synthèse 11 et Accueil : « Ouvrir comme ES brut… », « Parcourir le serveur de fichiers… » | **accepté** |
| Synthèse 11 et Arbre : bouton « Rechercher » de l'arbre | **accepté** |
| Synthèse 12 et Accueil : état intermédiaire « Ouverture de <chemin>… » | **accepté** |
| Synthèse 13 : noms de `nal_unit_type` H.264 non traduits | **accepté** |
| Synthèse 14 et Balayages : « tier » HEVC en dur | **accepté** ; termes anglais voisins (« Slices », « Tiles », « Skip / merge ») : **question 7** |
| Synthèse 14 et Balayages : balayages à 1920 px seulement | **traité** en M6b (Tâche 12, cfb57ea, d1deb06 : 1280, 1600 et 1920 px, et fenêtre Tauri) |
| Balayages : fenêtres hors de l'écran principal (accueil, réglages, dialogues) | **reporté après le MVP** (UI.TOOLTIP.01 et UI.A11Y.01 visent l'écran principal ; tests propres à ces fenêtres) |
| Coque : raccourcis pris par le navigateur | **accepté** (sans objet dans la fenêtre Tauri) |
| Coque : dialogues d'erreur sans « Détails techniques », fond assombri | **accepté** |
| Coque et barre d'état : format du conteneur, nombre de programmes | **traité** (f1c0378) ; position et RAM : **accepté** |
| Vue Vidéo : liste native du zoom, pixels à 100 %, bandeau sans code temporel, grilles, valeurs sous 100 % | **accepté** |
| Vue Vidéo : image non décodable sans « Voir dans le rapport » | **traité** (f1c0378, 92f3a16) |
| Vue Vidéo : colorimétrie fixe | **traité** (0d97489, d835363 ; barré plus haut) |
| Navigation : « Aller à » sans instant hh:mm:ss.ms | **accepté** |
| Navigation : saut au-delà de la partie indexée refusé | **traité** (Tâche 17b, e7ef06c, 13335ae : attente signalée puis image, PERF.OPEN.01) ; Échap (aujourd'hui sans effet sur l'attente) et barre de position : **question 9** |
| Navigation : barre de position sans zone corrompue ni codes temporels | **accepté** |
| Panneau Données : pas d'« Exporter » ni de raccourci de copie, rail générique, ligne « En-tête PES » absente | **accepté** (l'export des données de l'image passe par « Exporter la vue », 3072df4) |
| Panneau Données : valeurs coupées en largeur réduite (relevé en M7) | **traité** (Tâche 9, fc28239) ; clé sur deux lignes : **question 6** |
| Panneau Données : autres pistes de l'image (DATA.ALIGN.01) | sur la vidéo de référence : **traité** en M6a ; sur une 2e vidéo du programme : **question 11** (8fe9fac) |
| Rapport : compteurs-filtres, familles du contrat, groupes, virtualisation propre | **accepté** |
| Rapport : `frame_at` relu pour chaque ligne | **traité** : rapport à 5 M de messages affiché en 80 ms au plus dans la fenêtre (Tâche 14, f4707ac ; 782f2f7) |
| Arbre : lignes d'information réduites, libellés des codecs, LED des flux non analysés | **accepté** |
| Vue Syntaxe : offsets, libellés, « Faute suivante » sans F8 | **accepté** |
| Vue Transport : 13 indicateurs, première / dernière, filtres, trois tuiles, histogrammes en octets | **accepté** |
| Débits : fenêtre 100 ms ou 1 s, curseur, tableau sans part « 100 % » | **accepté** ; fenêtre non remise à 1 000 ms par session : **question 8** |
| Barre d'état : « Indexation terminée », pas d'Échap pour « Annuler », pas de Ctrl+Maj+L | **accepté** |
| Accueil : extensions du moteur, colonne « État » des récents, panneau des formats | **accepté** |
| Réglages : lignes sans réglage retirées, indicateurs du moteur, réglages ajoutés | **accepté** |
| Bandeau des analyses : place réservée de 36 px | **question 6** (point 1 de la comparaison) |

Les captures de référence de l'écran principal (Tâche 10, 5d1e552) et la page de comparaison
(Tâche 9) attendent l'acceptation du porteur (**question 5**).
