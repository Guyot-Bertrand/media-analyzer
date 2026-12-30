# Textes de l'interface (identifiants Fluent) — catalogue fr.
# Mêmes clés, mêmes attributs et mêmes variables dans en/ui.ftl (vérifié par les tests de
# app/src/i18n) ; aucun identifiant commun avec engine.ftl. Les libellés des vues s'ajoutent au fil
# des tâches de composants, extraits des dictionnaires L.fr des maquettes.

## Actions communes
action-cancel = Annuler
action-close = Fermer
action-retry = Réessayer

## Langue
lang-fr = Français
lang-en = English

## Infobulles des termes normatifs (le terme lui-même n'est jamais traduit)
term-pic_order_cnt_lsb = Bits de poids faible du compteur d’ordre de présentation (POC) de l’image
term-Continuity_count_error = Compteur de continuité incorrect (TR 101 290, indicateur 1.4)
term-profile_idc = Profil auquel le flux est conforme
term-level_idc = Niveau auquel le flux est conforme
term-nal_unit_type = Type de l’unité NAL
term-slice_pic_order_cnt_lsb = Bits de poids faible du compteur d’ordre de présentation (POC) de l’image, en-tête de slice HEVC
term-reserved_zero_2bits = Bits réservés, égaux à 0 dans un flux conforme
term-TS_sync_loss = Perte de synchronisation : au moins deux octets de synchro 0x47 consécutifs faux (TR 101 290, indicateur 1.1)
term-Sync_byte_error = Octet de synchro différent de 0x47 (TR 101 290, indicateur 1.2)
term-PAT_error = PAT absente plus longtemps que le seuil, table_id différent de 0x00 ou PAT embrouillée (TR 101 290, indicateur 1.3)
term-PMT_error = PMT absente plus longtemps que le seuil ou embrouillée (TR 101 290, indicateur 1.5)
term-PID_error = PID référencé absent plus longtemps que le seuil, 5 s par défaut (TR 101 290, indicateur 1.6)
term-Transport_error = transport_error_indicator à 1 dans l’en-tête du paquet (TR 101 290, indicateur 2.1)
term-CRC_error = CRC 32 incorrect dans une table (CAT, PAT, PMT, NIT, EIT, BAT, SDT, TOT) (TR 101 290, indicateur 2.2)
term-PCR_repetition_error = Intervalle entre deux PCR supérieur au seuil, 40 ms par défaut (TR 101 290, indicateur 2.3a)
term-PCR_discontinuity_indicator_error = Écart entre deux PCR supérieur au seuil, 100 ms par défaut, sans discontinuity_indicator (TR 101 290, indicateur 2.3b)
term-PCR_accuracy_error = Précision du PCR hors de ±500 ns par défaut (TR 101 290, indicateur 2.4)
term-PTS_error = Intervalle entre deux PTS supérieur au seuil, 700 ms par défaut (TR 101 290, indicateur 2.5)
term-CAT_error = Paquet embrouillé sans CAT, ou table_id incorrect sur le PID 0x0001 (TR 101 290, indicateur 2.6)

## Erreurs du moteur (ApiError) : jamais de code système
err-no-session = Aucun fichier ouvert.
err-session-closed = Le fichier concerné a été fermé : la réponse ne vaut plus.
err-not-ready-opening = Ouverture du fichier en cours : donnée pas encore disponible.
err-not-ready-not-published = Donnée pas encore publiée par l’indexation.
err-not-ready-not-committed = Donnée pas encore enregistrée par l’indexation.
err-not-ready-index-incomplete = Indexation pas encore terminée : donnée pas encore disponible.
err-not-ready-job-running = Donnée en cours de calcul.
err-not-ready-au-not-loaded = Octets de l’image pas encore chargés : afficher d’abord sa syntaxe.
err-not-ready-other = Donnée pas encore disponible.
err-unknown-video = Piste vidéo { $video } inconnue.
err-unknown-frame = { $order ->
    [decode] Image { $index } (ordre de décodage) inconnue dans la piste vidéo { $video }.
   *[pres] Image { $index } (ordre de présentation) inconnue dans la piste vidéo { $video }.
}
err-unknown-job = Tâche inconnue ou déjà terminée.
err-unknown-download = Le moteur ne suit plus ce téléchargement : il a été relancé, ou le téléchargement est fini depuis longtemps.
err-invalid-request = Requête refusée : champ « { $field } » incorrect.
err-cancelled = Opération annulée.
err-io-truncated = Le fichier a été tronqué pendant la lecture.
err-io-modified = Le fichier a changé depuis son ouverture (enregistrement en cours, ou fichier réécrit). Rouvrez-le pour l'analyser.
err-io-discarded = Les données de travail du fichier ont été supprimées (fichier fermé).
err-io-not-found = Fichier ou dossier introuvable.
err-io-access-denied = Accès refusé : droits insuffisants sur le fichier ou son dossier.
err-io-other = Le fichier n’a pas pu être lu ou écrit.
err-io-is-directory = Le chemin désigne un dossier : choisissez un nom de fichier.
err-io-opened-media = Ce fichier fait partie du contenu ouvert : l’export l’aurait remplacé. Rien n’a été écrit ; choisissez un autre nom.
err-not-decodable-before-first-rap = Image non décodable : elle précède le premier point d’accès aléatoire.
err-not-decodable-leading-of-first-rap = Image non décodable : elle dépend d’images absentes, avant le premier point d’accès aléatoire.
err-not-decodable-broken-link = Image non décodable : elle dépend d’images remplacées par un raccordement (lien rompu).
err-not-decodable-out-of-range = Image non décodable : numéro d’image hors du fichier.
err-not-decodable-start-lost = Image non décodable : son début n’a pas été lu, et le reste ne suffit pas à la décoder.
err-not-decodable-absent-segment = Image non décodable : elle peut dépendre d’images d’un segment absent.
err-not-decodable-missing-reference = { $missing ->
    [unknown] Image non décodable : elle peut dépendre d’une image perdue ou abîmée.
   *[other] Image non décodable : elle peut dépendre de l’image { $missing }, perdue ou abîmée.
}
err-not-decodable-other = Image non décodable.
err-decode = Le décodeur n’a pas pu rendre cette image.
err-unsupported-empty-file = Le fichier est vide : aucun contenu à analyser.
err-unsupported-unrecognized = Format non reconnu ou non pris en charge.
err-unsupported-no-video = Aucun flux vidéo dans ce fichier.
err-unsupported-no-transport = Analyse impossible : ce fichier n’est pas un flux de transport (flux élémentaire brut).
err-unsupported-not-reference-video = Alignement impossible : aucun programme ne déclare cette piste vidéo.
err-unsupported-no-reference-frame = Pas d’image de même instant dans la vidéo de référence du programme : alignement impossible pour cette image.
err-unsupported-codec = Codec ou profil vidéo non pris en charge par le décodeur.
err-unsupported-no-syntax = Syntaxe non disponible pour ce format de fichier.
err-unsupported-encrypted = Variante chiffrée : images indexées et navigables, jamais décodées.
err-unsupported-not-ott = Opération possible seulement sur un contenu OTT (manifeste HLS ou DASH).
err-unsupported-not-mp4 = Opération possible seulement sur un fichier MP4 (ISO BMFF).
err-unsupported-not-fragment = Un segment d'initialisation ne se désigne que pour un fragment ouvert seul.
err-unsupported-not-copied = Absent de la copie locale : cette variante, ce rendu ou cette Representation n’a aucun fichier dans la copie (non choisi, impossible à copier, échec de sa copie, ou fichiers retirés depuis). Pour l’analyser, ouvrir le manifeste d’origine ou refaire la copie.
err-init-incompatible = Segment d'initialisation refusé ; le fragment reste ouvert.
err-download = Échec du téléchargement.
err-manifest = Manifeste illisible.
err-unsupported-path-not-utf8 = Chemin du fichier non pris en charge : ce n’est pas du texte UTF-8.
err-unsupported-other = Opération non prise en charge pour ce fichier.
err-workspace = La base de travail n’a pas pu être créée ou utilisée.
err-settings-changed = Les réglages ont changé pendant l’enregistrement : rien n’a été écrit, réessayez.
err-internal = Erreur interne du moteur.

## Échecs du transport (pont ou enregistrements) : le détail technique n'est pas affiché
err-transport-disconnected = Connexion au moteur perdue.
err-transport-token = Jeton du pont absent ou refusé : relancer « media-analyzer --browser » et ouvrir l’URL qu’il imprime.
err-transport-unknown-method = Requête refusée par le moteur : opération inconnue.
err-transport-bad-request = Requête refusée par le moteur : requête mal formée.
err-transport-bytes-method = Requête refusée par le moteur : opération appelée par la mauvaise voie.
err-transport-mock-miss = Réponse absente des enregistrements de démonstration.
err-transport-http = Le moteur a refusé la requête.
err-transport-other = Échec de la communication avec le moteur.

## Coque : titre, menus et barre d'outils (TitleBar.dc.html)
app-name = Media Analyzer
menu-label = Menu principal
menu-file = Fichier
menu-file-tip = Ouvrir, fichiers récents, export
menu-view = Affichage
menu-view-tip = Afficher ou masquer les panneaux
menu-analysis = Analyse
menu-analysis-tip = Lancer ou interrompre les analyses
menu-help = Aide
menu-help-tip = Raccourcis clavier, diagnostic, version
menu-analysis-run = Lancer TR 101 290 et débits
menu-analysis-run-tip = Lancer l’analyse TR 101 290 et celle des débits, en une passe sur le fichier
menu-analysis-run-busy-tip = Une passe d’analyse du transport est en cours : l’interrompre d’abord
menu-analysis-syntax = Contrôler la syntaxe
menu-analysis-syntax-tip = Contrôler la syntaxe de tout le fichier (messages au rapport)
menu-analysis-syntax-done-tip = Le contrôle de la syntaxe est en cours ou terminé
menu-analysis-stop = Interrompre
menu-analysis-stop-tip = Interrompre les analyses en cours : passe du transport (TR 101 290 et débits), contrôle de la syntaxe, timing et buffers
menu-analysis-stop-none-tip = Aucune analyse en cours
menu-analysis-no-file-tip = Aucun fichier prêt : rien à analyser
menu-help-shortcuts = Raccourcis clavier
menu-help-shortcuts-tip = Afficher la liste des raccourcis clavier
menu-help-about = À propos
menu-help-about-tip = Version de l’application
menu-diagnostic = Exporter un diagnostic…
menu-diagnostic-tip = Écrire un fichier texte sans nom réel ni contenu, à transmettre pour faire étudier un défaut
menu-diagnostic-none-tip = Exporter un diagnostic : aucun fichier ouvert
tb-recent-none-tip = Aucun fichier récent
shortcuts-title = Raccourcis clavier
shortcuts-group-nav = Navigation entre les images
shortcuts-group-screen = Écran principal
shortcuts-tabs = Vue n° (Vidéo, Syntaxe, Transport, Débits)
shortcuts-group-video = Vue Vidéo
shortcuts-group-syntax = Vue Syntaxe
shortcuts-group-report = Rapport
shortcuts-video-alpha-up = Grilles plus visibles
shortcuts-video-alpha-down = Grilles plus transparentes
shortcuts-syntax-next = Résultat suivant de la recherche
about-title = À propos
about-tagline = analyseur de flux vidéo
about-version = Version
about-version-unknown = Version inconnue : l’hôte n’a pas répondu
info-dlg-close-tip = Fermer cette fenêtre
toolbar-label = Barre d’outils
tb-open = Ouvrir…
tb-open-tip = Ouvrir un fichier : TS, ES brut, MP4/MOV/fMP4, playlist HLS ou MPD DASH
tb-recent = Récents
tb-recent-tip = Rouvrir un fichier ouvert récemment
tb-export = Exporter la vue
tb-export-tip = Exporter en CSV ou en texte le contenu de la vue courante, la structure du fichier ou les données de l’image courante
tb-export-video-tip = La vue Vidéo n’a pas de contenu à exporter (image décodée) : choisir Syntaxe, Transport ou Débits
tb-export-none-tip = Exporter la vue : aucun fichier ouvert
tb-goto = Aller à l’image…
tb-goto-tip = Aller à l’image n° (index de présentation)
tb-prev-error = Erreur préc.
tb-prev-error-tip = Aller au message d’erreur précédent
tb-next-error = Erreur suiv.
tb-next-error-tip = Aller au message d’erreur suivant
panels-label = Panneaux
panel-structure = Panneau Structure
panel-structure-tip = Afficher ou masquer l’arbre de structure
panel-data = Panneau Données
panel-data-tip = Afficher ou masquer le panneau Données
panel-report = Panneau Rapport
panel-report-tip = Afficher ou masquer le rapport
settings = Réglages
settings-tip = Réglages de l’application
open-path-label = Chemin du fichier à ouvrir
open-path-placeholder = Chemin d’un dossier, ou d’un fichier TS ou ES brut
open-path-tip = Saisir ou coller un chemin : Entrée va dans un dossier ou ouvre un fichier
file-tip = Fichier ouvert : { $path }
titlebar-opening = Ouverture de { $path }…
key-shift = Maj

## Coque : emplacements, onglets et séparateurs (Main.dc.html)
views-label = Vues d’analyse
stream-selected = Flux sélectionné
stream-selected-tip = PID du flux sélectionné dans l’arbre de structure
stream-head-size = { $width } × { $height }
tab-video = Vidéo
tab-video-tip = Image décodée, zoom, composantes Y/U/V et grilles
tab-syntax = Syntaxe
tab-syntax-tip = Syntaxe bit à bit des paramètres actifs et de l’access unit
tab-transport = Transport
tab-transport-tip = Indicateurs TR 101 290 priorités 1 et 2
tab-bitrate = Débits
tab-bitrate-tip = Débit dans le temps par PID
tab-unavailable-tip = Aucun fichier ouvert : vue indisponible
tab-led-tip = { $tip } — état : { $state }
region-structure = Structure du flux
region-structure-tip = Arbre de structure du fichier ouvert
region-view = Vue d’analyse
region-view-tip = Contenu de l’onglet actif
region-data = Données
region-data-tip = Données de l’image courante et du transport
region-thumbnails = Vignettes
region-thumbnails-tip = Vignettes des images autour de l’image courante
region-report = Rapport
region-report-tip = Messages d’analyse du fichier ouvert
region-status = Barre d’état
separator-tip = Faire glisser pour redimensionner, ou flèches du clavier
rail-structure = Afficher le panneau Structure
rail-data = Afficher le panneau Données
rail-report = Afficher le rapport

## États (LED, chargement, dialogues d'erreur : Led.dc.html, Etats.dc.html)
led-ok = Conforme
led-warn = Avertissement
led-err = Erreur
led-info = Information
led-run = En cours
led-off = Inactif
state-loading = Chargement en cours…
dlg-unreadable-title = Impossible de lire ce fichier
dlg-unsupported-title = Format non pris en charge pour l’instant
dlg-not-copied-title = Contenu absent de la copie locale
dlg-engine-title = Le moteur ne répond plus
dlg-failed-title = L’opération n’a pas abouti
dlg-choose-file = Choisir un autre fichier…
dlg-edit-url = Modifier l’URL…
dlg-edit-url-tip = Fermer ce message et corriger l’URL saisie
dlg-choose-file-tip = Fermer ce message et saisir le chemin d’un autre fichier
dlg-close-tip = Fermer ce message (Échap)
dlg-retry-tip = Retenter la connexion au moteur
view-retry-tip = Redemander les données de cette vue

## Vue Vidéo (VideoView.dc.html, état « non décodable » d'Etats.dc.html)
video-toolbar = Outils de la vue Vidéo
video-zoom = Zoom
video-zoom-in = Zoom avant
video-zoom-in-tip = Zoom avant, sans lissage
video-zoom-out = Zoom arrière
video-zoom-out-tip = Zoom arrière
video-zoom-level = Niveau de zoom
video-zoom-tip = Niveau de zoom : ajusté à la fenêtre ou 50 % à 400 %
video-zoom-fit = Ajusté
video-zoom-fit-pct = Ajusté · { $pct } %
video-zoom-pct = { $pct } %
video-zoom-fit-tip = Ajuster l’image à la fenêtre
video-zoom-pct-tip = Zoom { $pct } %
video-comps = Composantes
video-y-tip = Afficher la luminance Y
video-u-tip = Afficher la chrominance U / Cb
video-v-tip = Afficher la chrominance V / Cr
video-grids = Grilles
video-slices = Slices
video-slices-tip = Grille des slices issue du parsing des en-têtes de slice
video-tiles = Tuiles
video-tiles-tip = Grille des tuiles HEVC ({ $cols } colonnes × { $rows } lignes)
video-tiles-none-tip = Grille des tuiles HEVC : une seule tuile dans cette image
video-overlays = Surimpressions
video-soon = bientôt
video-ovl-block = Type de bloc
video-ovl-block-tip = Type de CU : intra, inter, saut, fusion — avec les décodeurs instrumentés
video-ovl-qp = QP
video-ovl-qp-tip = Carte des QP par bloc — avec les décodeurs instrumentés
video-ovl-mv = Vecteurs
video-ovl-mv-tip = Vecteurs de mouvement L0/L1 — avec les décodeurs instrumentés
video-alpha = Transparence
video-alpha-tip = Opacité des grilles et overlays
video-img-alt = Image décodée courante (rendue dans un canvas WebGL)
video-type-tip = Type d’image : I/IDR rouge, P vert, B bleu
video-dec-pres = Déc. { $dec } · Prés. { $pres }
video-mode-hardware = GPU
video-mode-software = Logiciel
video-mode-unavailable = Décodeur indisponible
video-mode-unknown = Mode inconnu
video-mode-tip = Mode de décodage de l’image affichée : matériel (GPU) ou logiciel
video-corrupt = corrompue
video-corrupt-tip = Image décodée malgré une erreur du flux (AU corrompue ou référence absente)
video-loading = Décodage de l’image { $n }…
video-loading-sub = Décodage depuis le point d’accès précédent
video-bad-title = Image non décodable : { $n }
video-bad-next = Aller à l’image I suivante
video-bad-next-tip = Afficher la prochaine image I décodable
video-bad-next-none-tip = Aucune image I décodable connue après celle-ci
video-bad-report = Voir dans le rapport
video-bad-report-tip = Sélectionner dans le rapport le message du moteur sur cette image (rapport rouvert s’il est replié)
video-bad-report-failed = Messages de l’image illisibles : { $reason }
video-cursor = x { $x }  y { $y }
video-cursor-none = x –  y –
video-cursor-tip = Position du pointeur en pixels luma
video-values = Y { $y }  U { $u }  V { $v }
video-values-none = Y –  U –  V –
video-values-tip = Valeurs des échantillons sous le pointeur ({ $bits } bits)
video-values-reduced-tip = Image réduite par le moteur : zoomer à 100 % ou plus pour lire les valeurs des échantillons
video-context-lost = Affichage graphique interrompu
video-context-lost-body = Le contexte WebGL a été perdu (pilote ou mémoire graphique). L’image sera redessinée dès sa restauration.
video-draw-failed = L’image n’a pas pu être dessinée.
video-where-ctb = CTB { $col },{ $row }
video-where-mb = MB { $col },{ $row }
video-where-slice = slice { $n }
video-where-tile = tile { $n }
video-where-sep = {" · "}
video-where-tip = Bloc (colonne, ligne), slice et tile sous le pointeur
video-hint = Glisser : déplacer · Molette : zoom · Double-clic : ajuster
video-webgl-unavailable = L’affichage de l’image demande WebGL2, indisponible dans ce navigateur.

## Navigation : vignettes, boutons, « Aller à », modes et barre de position (Thumbnails.dc.html)
nav-back = Navigation arrière
nav-forward = Navigation avant
nav-first = Début
nav-first-tip = Première image décodable du fichier
nav-prev-intra = I précédente
nav-prev-intra-tip = Image I précédente (ordre de présentation)
nav-prev = Image précédente
nav-prev-tip = Image précédente du mode de navigation
nav-next = Image suivante
nav-next-tip = Image suivante du mode de navigation
nav-next-intra = I suivante
nav-next-intra-tip = Image I suivante (ordre de présentation)
nav-last = Fin
nav-last-tip = Dernière image décodable du fichier
key-home = Début
key-end = Fin
key-left = ←
key-right = →
key-ctrl-left = Ctrl+←
key-ctrl-right = Ctrl+→
thumbs-label = Vignettes
thumb-label = Image { $pres } ({ $type })
thumb-pres = p { $pres }
thumb-undecodable = non décodable
thumb-tip-indexes = Déc. { $dec } · Prés. { $pres }
thumb-tip-offset = Position : { $offset } o
thumb-tip-packet = Paquet n° { $packet }
thumb-tip-pts = PTS { $pts }
thumb-tip-pts-estimated = PTS { $pts } (estimé, absent du flux)
thumb-tip-no-pts = PTS : absent du flux
thumb-tip-sep = {" · "}
thumb-tip-undecodable = Image non décodable : elle précède le premier point d’accès ou dépend d’une image absente
thumb-tip-damaged = Des octets de cette image ont été perdus dans le transport
thumb-label-degraded = { $type }, dégradée
thumb-label-undecodable = { $type }, non décodable
type-unknown = type inconnu
type-unknown-tip = Type d'image inconnu : l'en-tête qui le donne n'a pas été lu
# Image perdue ou dégradée (vignette, vue Vidéo, panneau Données ; M8f-bis)
lost-label-start = Début perdu
lost-label-not-read = Début non lu
lost-label-capture = Tronquée au début du fichier
lost-label-nothing = Perdue
lost-label-about = { $n ->
    [one] Environ { $n } image perdue
   *[other] Environ { $n } images perdues
}
lost-label-unknown = Perte, nombre d'images inconnu
lost-degraded = Dégradée
lost-why-slice-start = Le début des données de cette image a été perdu dans le transport : elle ne peut pas être décodée.
lost-why-pes-start = Le premier paquet de cette image manque (perdu ou illisible) : elle ne peut pas être décodée.
lost-why-nothing = Cette image a été entièrement perdue dans le transport : sa place est déduite des images voisines.
lost-why-capture-start = Le fichier commence au milieu de cette image : c'est normal pour une capture prise en cours de diffusion.
lost-why-before-pmt = Le début de cette image est avant la table (PMT) qui déclare la vidéo, et n'a pas été lu.
lost-why-about = { $n ->
    [one] Longue perte dans le transport : environ { $n } image manque ici.
   *[other] Longue perte dans le transport : environ { $n } images manquent ici, montrées par une seule case.
}
lost-why-unknown = { $why ->
    [clock_break] Le compteur et l'horloge changent ici (perte, ou fichiers mis bout à bout) : le nombre d'images manquantes ne se déduit pas.
    [variable_rate] Perte ici : la cadence des images voisines n'est pas régulière, ou pas établie, et le nombre d'images manquantes ne se déduit pas.
    [unequal_durations] Des images ont été perdues ici : elles n'ont pas toutes la même durée, et plusieurs nombres sont possibles.
   *[several_losses] Des images ont été perdues ici : plusieurs pertes se suivent, et leur nombre ne se déduit pas.
}
lost-bytes = { $n ->
    [0] Aucun octet reçu
    [one] { $n } octet reçu
   *[other] { $n } octets reçus
}
lost-packets = { $n ->
    [one] Au moins { $n } paquet perdu
   *[other] Au moins { $n } paquets perdus
}
lost-packets-unknown = Nombre de paquets perdus inconnu
lost-pts-estimated = PTS { $pts } (estimé)
lost-pts-unknown = PTS inconnu
lost-numbers-approximate = Les numéros des images suivantes sont approximatifs.
lost-depends-segment = Peut dépendre d'images d'un segment absent
lost-depends = { $state ->
    [lost] Peut dépendre de l'image { $n }, dont le début manque
   *[damaged] Peut dépendre de l'image { $n }, abîmée
}
thumb-recenter = Recentrer
thumb-recenter-tip = Ramener la barre sur l’image courante, sans changer d’image
nav-mode = Mode de navigation
nav-mode-tip = Images affichées dans la barre de vignettes et parcourues par « précédente » et « suivante »
nav-mode-all = Toutes
nav-mode-all-tip = Toutes les images
nav-mode-rap = RAP
nav-mode-rap-tip = Points d’accès aléatoire seulement : IDR, CRA, BLA, point de reprise, image I MPEG-2
nav-mode-intra = I seules
nav-mode-intra-tip = Images I seulement
nav-message-no-frame = Ce message ne porte sur aucune image affichable.
nav-no-next-issue = Aucune erreur ni avertissement après cette image.
nav-no-prev-issue = Aucune erreur ni avertissement avant cette image.
goto = Aller à
goto-aria = Aller à l’image n° (index de présentation)
goto-tip = Index de présentation de l’image, puis Entrée
goto-not-a-number = « { $value } » n’est pas un index d’image : saisir un nombre entier positif.
goto-beyond-end = L’image { $n } est au-delà de la dernière image du fichier.
goto-pending = Attente de l’indexation : image { $n }
goto-index-stopped = L’indexation s’est arrêtée avant l’image { $n }.
goto-no-answer = Pas de réponse du moteur pour l’image { $n } : refaire « Aller à ».
goto-not-ready = Le fichier n’est pas encore prêt : refaire « Aller à » dans un instant.
bar-label = Barre de position
bar-tip = Position dans le fichier : cliquer pour y aller. Repères : erreurs (rouge), avertissements (orange)
bar-not-indexed = Partie hachurée : fichier pas encore indexé
bar-markers-failed = Repères incomplets : { $reason }
thumb-render-unavailable = Vignette non dessinée : WebGL2 indisponible dans ce navigateur
nav-issues-unavailable = Liste des messages indisponible : { $reason }
nav-issues-reading = Lecture des messages en cours ; réessayez dans un instant.
nav-issues-truncated = Rien d’autre parmi les { $n } premiers messages lus ; les suivants ne sont pas parcourus.
bar-markers-truncated = Repères des { $n } premiers messages seulement
bar-marker-more = { $message } (+{ $more } au même endroit)
bar-events = Événements de la variante
bar-event = { $n ->
    [one] { $count } événement : Entrée pour le voir dans Segments › Événements et aller à son image
   *[other] { $count } événements au même endroit : Entrée pour voir le premier dans Segments › Événements et aller à son image
}
bar-event-manifest = { $n ->
    [one] { $count } événement du manifeste : Entrée pour le voir dans Segments › Événements et aller à son image
   *[other] { $count } événements au même endroit, dont du manifeste : Entrée pour voir le premier dans Segments › Événements et aller à son image
}
bar-ott-tip = Traits fins : limites des segments (cliquer pour aller au début du segment). Zones hachurées : segments reconstitués. Losanges au-dessus : événements
bar-ott-failed = Marques des segments indisponibles : { $reason }

## Panneau Données (DataPanel.dc.html)
data-title = Données
data-hide = Masquer
data-hide-tip = Replier le panneau Données
data-tabs = Rubriques des données
data-tab-seq = Séquence / Image
data-tab-seq-tip = Paramètres de la séquence et de l’image courante
data-tab-ts = Transport
data-tab-ts-tip = Horodatage et position dans le Transport Stream, autres pistes alignées sur l’image
data-empty = Aucune image courante
data-empty-body = Ouvrir un fichier : les données de l’image courante s’affichent ici.
data-soon = bientôt
data-copy-tip = Cliquer pour copier la valeur
data-copied = Copié : { $value }
data-copy-failed = Copie refusée par le navigateur : { $reason }
data-group-seq = Séquence
data-group-pic = Image
data-group-stats = Statistiques de prédiction
data-group-ts = Transport
data-group-pos = Position
data-group-timing = Timing de l’image
data-group-tracks = Autres pistes de l’image
data-group-mp4 = Piste
data-mp4-track = Track ID
data-mp4-track-tip = track_ID (tkhd)
data-mp4-sample = Sample ID
data-mp4-sample-tip = Numéro d’échantillon dans la piste, à partir de 1
data-mp4-timestamp = Timestamp
data-mp4-timestamp-tip = Temps de décodage, dans la timescale de la piste (mdhd)
data-mp4-cts = Décalage CTS
data-mp4-cts-tip = composition_time_offset (ctts ou trun)
data-mp4-position = Position
data-mp4-position-tip = Offset de l’échantillon dans le fichier (stco / trun data_offset)
data-mp4-chunk = Chunk
data-mp4-chunk-tip = Chunk contenant l’échantillon (stsc), ou fragment d’un MP4 fragmenté
data-mp4-fragment = fragment { $n }
data-group-segment = Segment
data-group-events = Événements actifs à cette image
data-group-manifest = Manifeste maître
data-group-manifest-dash = MPD
data-group-variant = Variante choisie
data-group-rendition = Rendu choisi
data-codec = Codec
data-codec-tip = Norme de codage du flux vidéo
data-profile = Profil
data-profile-tip = Profil de la séquence active (general_profile_idc, profile_idc ou profile_and_level_indication)
data-level = Niveau / tier
data-level-tip = Niveau de la séquence active ; tier en HEVC (general_tier_flag), « — » hors HEVC
data-resolution = Résolution
data-resolution-tip = Largeur × hauteur affichées, rognage appliqué (SPS ou sequence_header)
data-fps = Fréquence
data-fps-tip = Images par seconde (VUI ou frame_rate_code) et balayage de la séquence
data-fps-value = { $fps } i/s · { $scan ->
    [progressive] progressif
    [interlaced] entrelacé
   *[other] balayage inconnu
}
data-aspect = SAR / DAR
data-aspect-tip = Rapport d’aspect des échantillons (SAR) et de l’image affichée (DAR)
data-chroma = Chroma
data-chroma-tip = Format de chrominance (chroma_format_idc ou chroma_format)
data-depth = Profondeur
data-depth-tip = Bits par échantillon de luminance et de chrominance
data-depth-same = { $bits } bits luma / chroma
data-depth-split = { $luma } bits luma · { $chroma } bits chroma
data-ctb = Taille CTB
data-ctb-tip = Taille d’un CTB en échantillons de luminance (HEVC), « — » hors HEVC
data-frames = Images
data-frames-lost = { $n }, dont { $lost } au début non lu
data-frames-tip = Nombre d’images indexées dans le flux
data-duration = Durée
data-duration-tip = Durée de la piste vidéo d’après l’index (premier au dernier PTS + 1 image)
data-bitrate = Débit moyen
data-bitrate-tip = Débit moyen de la piste vidéo d’après l’index
data-type = Type
data-type-tip = Type d’image et nal_unit_type de la première slice
data-decode = Index de décodage
data-decode-tip = Rang de l’image dans l’ordre de décodage (0 = première image du fichier)
data-pres = Index de présentation
data-pres-tip = Rang dans l’ordre d’affichage — utilisé par « Aller à » (Ctrl+G)
data-poc = POC
data-poc-tip = PicOrderCntVal calculé depuis le point d’accès précédent (H.264 §8.2.1, H.265 §8.3.1)
data-tref = temporal_reference
data-tref-tip = Référence temporelle de l’image (MPEG-2, picture_header)
data-size = Taille
data-size-tip = Taille de l’access unit, en-têtes NAL compris
data-size-value = { $n } octets
data-structure = Structure
data-structure-tip = Image, champ ou paire de champs (pic_struct, field_seq_flag, picture_structure)
data-structure-value = { $s ->
    [top_field] Champ haut
    [bottom_field] Champ bas
    [field_pair] Paire de champs
    [mbaff] Image MBAFF
   *[frame] Image (frame)
}
data-scan = Balayage
data-scan-tip = Balayage de l’image : progressif ou entrelacé
data-scan-value = { $scan ->
    [progressive] Progressif
    [interlaced] Entrelacé
   *[other] Inconnu
}
data-slices = Slices · tuiles
data-slices-tip = Nombre de slices de l’image et grille de tuiles (colonnes × lignes, HEVC)
data-params = Paramètres présents
data-params-tip = Unités de paramètres présentes dans cette access unit
data-timecode = Code temporel
data-timecode-tip = Code temporel porté par l’image (SEI ou group_of_pictures_header)
data-afd = AFD
data-afd-tip = active_format des données utilisateur « DTG1 »
data-stat-intra = Intra
data-stat-inter = Inter
data-stat-skip = Saut / fusion
data-stat-tip = Avec les décodeurs instrumentés (versions suivantes)
data-tab-manifest = Manifeste
data-tab-manifest-tip = Propriétés du manifeste maître et de la playlist choisie dans l’arbre
data-tab-manifest-dash-tip = Propriétés du MPD
data-seg-n = N°
data-seg-n-tip = Rang du segment dans la variante (0 = premier segment connu), sur le nombre de segments
data-seg-seq = Séquence
data-seg-seq-tip = Numéro de séquence média (EXT-X-MEDIA-SEQUENCE + rang, RFC 8216 §4.3.3.2)
data-seg-uri = URI
data-seg-uri-tip = Nom du fichier du segment ; cliquer pour copier l’URL entière, identifiants compris
data-seg-origin = Origine
data-seg-origin-tip = Listé : dans le manifeste. Reconstitué : trouvé sur le serveur, hors du manifeste
data-seg-start = Début
data-seg-start-tip = Début du segment dans la variante
data-seg-duration = Durée
data-seg-duration-tip = Durée EXTINF déclarée, ou « ≈ » mesurée sur les PTS pour un segment reconstitué
data-seg-duration-declared = { $value } · déclarée
data-seg-duration-measured = { $value } · mesurée
data-seg-show = Voir dans Segments
data-seg-show-tip = Montrer ce segment dans la table de l’onglet Segments
data-events-none = Aucun événement actif à cette image
data-event-unfold-tip = Déplier : données en hexadécimal
data-event-fold-tip = Replier les données
data-event-time = Instant
data-event-duration = Durée
data-event-show = Voir dans Événements
data-event-show-tip = Montrer cet événement dans Segments › Événements
data-event-line = Manifeste, ligne { $line }
data-event-line-tip = Montrer la balise de cet événement dans la vue Manifeste
data-man-url = URL
data-man-url-tip = URL du manifeste maître, identifiants compris
data-man-format = Format
data-man-format-tip = Format du manifeste
data-man-type = Type
data-man-type-tip = Direct : une playlist au moins n’a pas d’EXT-X-ENDLIST
data-man-live = Direct (pas d’EXT-X-ENDLIST)
data-man-vod = VOD (liste close)
data-man-variants = Variantes
data-man-variants-tip = EXT-X-STREAM-INF du manifeste maître, dont celles dont la playlist est injoignable
data-man-variants-value = { $n ->
    [one] { $count } variante
   *[other] { $count } variantes
}{ $unreachable ->
    [0] {""}
    [one] {" · 1 injoignable"}
   *[other] {" · "}{ $failed } injoignables
}
data-man-renditions = Rendus
data-man-renditions-tip = EXT-X-MEDIA du manifeste maître
data-man-encryption = Chiffrement
data-man-encryption-tip = EXT-X-KEY d’une méthode autre que NONE
data-man-encrypted = chiffré (EXT-X-KEY)
data-man-clear = aucun
data-var-name = Variante
data-var-name-tip = Variante choisie dans l’arbre
data-var-bandwidth = Débit
data-var-bandwidth-tip = BANDWIDTH déclaré (EXT-X-STREAM-INF), en bits par seconde
data-var-codecs = Codecs
data-var-codecs-tip = CODECS déclarés (EXT-X-STREAM-INF)
data-var-listed = Durée listée
data-var-listed-tip = Somme des EXTINF de la playlist
data-var-reconstructed = Reconstitués
data-var-reconstructed-tip = Segments reconstitués connus (trouvés sur le serveur, hors du manifeste)
data-var-access = Playlist
data-var-access-tip = Lecture de la playlist de la variante
data-var-reachable = lue
data-var-unreachable = injoignable : { $reason }
data-rend-access-tip = Lecture de la playlist du rendu
data-rend-name = Nom
data-rend-name-tip = NAME du rendu (EXT-X-MEDIA)
data-rend-kind = Genre
data-rend-kind-tip = TYPE du rendu (EXT-X-MEDIA)
data-rend-language = Langue
data-rend-language-tip = LANGUAGE du rendu (EXT-X-MEDIA)
data-pid = PID
data-pid-tip = PID du flux élémentaire de l’image
data-pts = PTS
data-pts-tip = Presentation Time Stamp du flux, 90 kHz (ISO/IEC 13818-1 §2.4.3.7)
data-pts-estimated = { $value } (estimé, absent du flux)
data-pts-deduced = { $value } (estimé)
data-pts-unknown = inconnu
data-dts = DTS
data-dts-tip = Decoding Time Stamp du flux, 90 kHz ; « — » s’il n’est pas transmis
data-pts-delta = PTS − PTS0
data-pts-delta-tip = Temps de présentation relatif au premier PTS connu du flux
data-packet = N° de paquet
data-packet-tip = Numéro du paquet TS qui porte le début du PES de l’image
data-offset = Position
data-offset-tip = Offset de l’octet de synchro (0x47) de ce paquet
data-timing-arrival = Arrivée
data-timing-arrival-tip = Arrivée du dernier octet de l’image, en 90 kHz et en secondes, à partir du début du fichier. Un MP4 n’a pas d’arrivée.
data-timing-dts = DTS
data-timing-dts-tip = Instant prévu pour décoder l’image, dans le même repère que l’arrivée : continu, sans retour à zéro, il peut donc différer de la valeur écrite dans le flux
data-timing-dts-derived = { $v } · égal au PTS
data-timing-pts = PTS
data-timing-pts-tip = Instant prévu pour afficher l’image, dans le même repère que l’arrivée : continu, sans retour à zéro, il peut donc différer de la valeur écrite dans le flux
data-timing-margin = Marge
data-timing-margin-tip = Temps entre l’arrivée complète de l’image et son décodage. Sous zéro, l’image arrive trop tard, sauf à 0,012 ms près : c’est la précision permise aux horodatages.
data-timing-unjudged = { $v } · non jugée : { $why }
data-timing-pes = Position du PES
data-timing-pes-tip = Position dans le fichier (en octets) du début du PES qui porte l’image
data-timing-size = Taille
data-timing-size-tip = Taille de l’image dans le flux
data-timing-delay = Délai dans EB
data-timing-delay-tip = Temps passé par l’image dans le buffer EB du décodeur, avant son décodage. Absent sans buffer EB (MP4), tant que le contrôle des buffers n’est pas fini, pour les images entrées avant le début de la courbe, et pour une image qui n’est pas encore dans EB à l’instant de son décodage (elle a alors son défaut dans l’onglet Timing).
data-offset-hex = Position (hex)
data-offset-hex-tip = Même offset en hexadécimal
data-track-audio = Audio
data-track-subtitles = Sous-titres
data-track-teletext = Teletext
data-track-scte35 = SCTE-35
data-track-video_other = Autre vidéo
data-track-data = Données
data-rule-overlap-tip = Trames qui couvrent une partie de la durée de l’image (PTS du flux)
data-rule-last_at_or_before-tip = Dernière unité dont le PTS précède ou égale celui de l’image
data-rule-starts_in-tip = Unités qui arrivent pendant la durée de l’image (instant d’arrivée)
data-units-audio_frame = { $n ->
    [one] { $n } trame
   *[other] { $n } trames
}
data-units-pes = { $n } PES
data-units-section = { $n ->
    [one] { $n } section
   *[other] { $n } sections
}
data-unit-arrival = arrivée { $time }
data-unit-raw = t { $time }
data-unit-derived = PTS { $time } (dérivé)
data-unplaced = { $n } sans instant
data-align-complete = complet
data-align-partial = liste peut-être incomplète
data-align-near = près d’une discontinuité, jusqu’à { $n } unités non alignées
data-captions = CEA-608/708
data-captions-tip = Sous-titres codés dans les données utilisateur de l’image
data-captions-value = présents
data-no-tracks = Aucune autre piste dans le programme de l’image.
data-tracks-start-lost = { $why ->
    [capture_start] Le fichier commence au milieu de cette image, et son instant n'est pas lu : aucune unité des autres pistes ne lui est rattachée.
    [before_pmt] Le début de cette image est avant la table (PMT) qui déclare la vidéo, et son instant n'est pas lu : aucune unité des autres pistes ne lui est rattachée.
    [nothing] Cette image est perdue, et son instant n'est pas lu : aucune unité des autres pistes ne lui est rattachée.
   *[other] Le début de cette image est perdu, et son instant n'est pas lu : aucune unité des autres pistes ne lui est rattachée.
}

## Rapport (Report.dc.html)
report-title = Rapport
report-table = Messages du rapport
report-quick = Filtres rapides
report-chip-error = erreurs
report-chip-warning = avert.
report-chip-info = infos
report-chip-error-tip = N’afficher que les erreurs (cliquer de nouveau pour tout afficher)
report-chip-warning-tip = N’afficher que les avertissements (cliquer de nouveau pour tout afficher)
report-chip-info-tip = N’afficher que les informations (cliquer de nouveau pour tout afficher)
report-all = Toutes
report-family = Famille
report-family-tip = Filtrer par famille de messages
report-family-file = Fichier
report-family-transport = Transport
report-family-video = Vidéo
report-family-decode = Décodage
report-family-tr101290 = TR 101 290
report-family-syntax = Syntaxe
report-family-hls = HLS
report-family-mp4 = MP4
report-sub-mp4-structure = Structure
report-sub-mp4-samples = Échantillons
report-sub-mp4-fragments = Fragments
report-sub-mp4-cmaf = CMAF
report-sub-mp4-declared = Déclaré/mesuré
report-family-dash = DASH
report-sub-dash-mpd = MPD
report-sub-dash-period = Period
report-sub-dash-addressing = Adressage
report-sub-dash-segmenttimeline = SegmentTimeline
report-sub-dash-profile = Profil
report-sub-dash-reachability = Joignabilité
report-sub-dash-alignment = Alignement
report-sub-dash-declared = Déclaré
report-sub-dash-events = Événements
report-sub-dash-protection = Protection
report-sub-dash-live = Direct
report-subfamily = Sous-famille
report-subfamily-tip = Filtrer par sous-famille, nom exact (par exemple p1, continuity, h264)
report-search = Rechercher dans les descriptions
report-search-tip = Mots cherchés en début de mot, tous présents, accents ignorés
report-group = Regrouper
report-group-tip = Regrouper les messages identiques répétés (même message, même PID)
report-export = Exporter
report-export-tip = Exporter le rapport filtré en CSV ou en texte
report-collapse = Replier
report-collapse-tip = Replier le rapport
report-col-type = Type
report-col-type-tip = Gravité du message : erreur, avertissement ou information
report-col-family = Famille
report-col-family-tip = Famille du message : TR 101 290, transport, syntaxe…
report-col-sub = Sous-famille
report-col-sub-tip = Sous-famille du message : priorité TR 101 290, continuité, pistes, codec…
report-col-frame = Image
report-col-frame-tip = Index de présentation de l’image concernée
report-col-offset = Position
report-col-offset-tip = Position en octets dans le fichier
report-col-description = Description
report-col-description-tip = Message du moteur ; double-clic : aller à l’image concernée
report-row-tip = Double-clic ou Entrée : aller à l’image concernée
# Infobulle d’une ligne du rapport au survol : description entière, puis report-row-tip.
report-row-hover-tip = { $description } — { $hint }
report-type-error = Erreur
report-type-warning = Avert.
report-type-info = Info
report-total = { $n ->
    [one] { $count } message
   *[other] { $count } messages
}
report-groups = { $n ->
    [one] { $count } groupe
   *[other] { $count } groupes
}
report-muted = { $count } en sourdine
report-running = analyse en cours
report-groups-truncated = { $count } premiers groupes seulement
report-groups-truncated-tip = Les groupes suivants ne sont pas listés : décocher « Regrouper » pour voir tous les messages.
report-group-count = × { $count }
report-arrival-estimated-tip = Heure d’arrivée estimée d’après les PCR
report-group-expand = Déplier le groupe
report-group-collapse = Replier le groupe
report-group-expand-tip = Afficher les messages du groupe (→)
report-group-collapse-tip = Masquer les messages du groupe (←)
report-group-muted = { $id } : { $count } occurrences en sourdine
report-row-loading = Chargement…
report-read-failed = Lecture du rapport incomplète : { $reason }
report-no-file = Aucun fichier ouvert
report-no-file-body = Ouvrir un fichier : ses messages d’analyse s’affichent ici.
report-empty = Aucun message
report-empty-body = Aucun message enregistré pour ce fichier.
report-empty-filtered = Aucun message ne correspond aux filtres
report-empty-filtered-body = Modifier les filtres ou la recherche.
report-empty-filtered-muted-body = { $n ->
    [one] { $count } occurrence en sourdine, toutes gravités confondues, est comptée sans être listée.
   *[other] { $count } occurrences en sourdine, toutes gravités confondues, sont comptées sans être listées.
}
report-empty-muted = { $n ->
    [one] { $count } occurrence en sourdine
   *[other] { $count } occurrences en sourdine
}
report-empty-muted-body = Elles sont comptées sans être listées : au-delà du seuil de sourdine des réglages, les occurrences suivantes d’un même type ne sont plus enregistrées.
report-empty-running = Aucun message pour l’instant
report-empty-running-body = Analyse en cours : les messages arrivent au fil de l’analyse.

## Export du rapport (dialogue)
export-dlg-title = Exporter le rapport
export-dlg-scope = { $n ->
    [one] { $count } message, filtres du rapport appliqués
   *[other] { $count } messages, filtres du rapport appliqués
}
export-dlg-nothing = Aucun message à exporter avec les filtres du rapport.
export-dlg-partial = Analyse en cours : l’export ne contiendra que les messages déjà enregistrés.
export-dlg-partial-view = Analyse du transport en cours : l’export ne contiendra que ce qui est déjà mesuré.
export-dlg-path = Fichier
export-dlg-path-tip = Chemin absolu du fichier à écrire ; les entrées du dossier sont proposées pendant la saisie
export-dlg-default-name = { $stem }-rapport
export-dlg-format = Format
export-dlg-format-csv = CSV (format machine)
export-dlg-format-csv-tip = Point décimal, UTF-8, identique en toute langue
export-dlg-format-text = Texte lisible
export-dlg-format-text-tip = Colonnes du rapport en texte, dans la langue de l’interface
export-dlg-start = Exporter
export-dlg-start-tip = Écrire le fichier (remplacé s’il existe)
export-dlg-running = Export en cours…
export-dlg-percent = { $percent } %
export-dlg-done = Rapport exporté : { $path }
export-dlg-cancelled = Export annulé : le fichier n’a pas été écrit.
export-dlg-cancelling = Annulation demandée. L’export s’arrête dès que le disque ou le réseau répond, et ce dialogue peut être fermé.
export-dlg-cancel-failed = Annulation non confirmée, l’export peut continuer : { $reason }
export-dlg-failed = Échec de l’export : { $reason }
export-dlg-path-empty = Saisir le chemin du fichier.
export-dlg-path-relative = Saisir un chemin absolu (commençant par /).
export-dlg-cancel-tip = Arrêter l’export en cours
export-dlg-close-tip = Fermer ce dialogue
export-menu-view = Vue { $view }…
export-menu-view-tip = Exporter le contenu de la vue { $view } tel qu’elle le montre
export-menu-structure = Structure du fichier…
export-menu-structure-tip = Exporter l’arbre de structure du fichier (un nœud par ligne)
export-menu-frame = Données de l’image…
export-menu-frame-tip = Exporter les données de l’image courante (panneau Données)
export-dlg-view-title = Exporter le contenu d’une vue
export-dlg-view-structure = Structure du fichier
export-dlg-view-syntax = Syntaxe de l’image { $pres } (rang de décodage { $decode })
export-dlg-view-frame = Données de l’image { $pres } (rang de décodage { $decode })
export-dlg-view-transport-all = Résumé TR 101 290, tous les PID
export-dlg-view-transport = Résumé TR 101 290, PID { $pids }
export-dlg-view-bitrates = Débits par PID, fenêtre de { $ms } ms
export-dlg-view-timing = Timing, une ligne par image, de { $from } à { $to }
export-dlg-view-timing-all = Timing, une ligne par image, tout le fichier
export-dlg-view-timing-text = Timing, tous les défauts de la vidéo, avec leurs pistes de solution
export-dlg-timing-none = Buffers pas contrôlés : leurs colonnes resteront vides. Lancez leur contrôle dans l’onglet Timing pour les remplir.
export-dlg-timing-index = Buffers pas contrôlés : l'indexation s'est arrêtée avant la fin. Leurs colonnes resteront vides. Rouvrez le contenu pour l'indexer en entier.
export-dlg-timing-impossible = Buffers pas contrôlés : ce contenu ne le permet pas. Leurs colonnes resteront vides.
export-dlg-timing-part = Contrôle des buffers arrêté à { $percent } % : leurs colonnes resteront vides au-delà. Relancez-le dans l’onglet Timing pour les remplir.
export-dlg-timing-stale = Le fichier a été réécrit depuis son ouverture : ses images ne peuvent plus être relues, l'export en CSV échouera. Rouvrez-le pour l'analyser à nouveau.
export-dlg-timing-wait = Contrôle des buffers en cours : l'export attendra sa fin pour remplir leurs colonnes.
export-dlg-view-done = Vue exportée : { $path }
export-dlg-view-syntax-wait = Syntaxe de l’image { $pres } (rang de décodage en lecture…)
export-dlg-view-frame-wait = Données de l’image { $pres } (rang de décodage en lecture…)
export-dlg-frame-wait-tip = Inactif tant que le rang de décodage de l’image n’est pas lu
export-dlg-frame-failed = Rang de décodage de l’image { $pres } illisible : { $reason }
export-dlg-frame-missing = Image { $pres } absente de l’index : rien à exporter.
export-dlg-name-structure = { $stem }-arbre
export-dlg-name-syntax = { $stem }-syntaxe
export-dlg-name-frame = { $stem }-donnees-image
export-dlg-name-transport = { $stem }-resume-tr
export-dlg-name-bitrates = { $stem }-debits
export-dlg-name-timing = { $stem }-timing
export-dlg-diag-title = Exporter un diagnostic
export-dlg-diag-frame-ts = Image { $pres } : les paquets TS autour de sa position et les entrées d’index voisines seront décrits, en plus du début du fichier.
export-dlg-diag-frame-index = Image { $pres } : son entrée d’index et celles des images voisines seront décrites, en plus du début du fichier.
export-dlg-diag-start-ts = Aucune image choisie : seuls les paquets TS et l’index du début du fichier seront décrits.
export-dlg-diag-start-index = Aucune image choisie : seul l’index du début du fichier sera décrit.
export-dlg-diag-none = Aucune image choisie.
export-dlg-diag-unopened = Source non ouverte. Ses premiers paquets seront décrits seulement si c’est un fichier TS local que l’application peut lire.
export-dlg-diag-content-ts = Contenu : versions, système, mode de décodage, pistes, en-têtes de paquets TS, index des images, messages du rapport, journal.
export-dlg-diag-content-index = Contenu : versions, système, mode de décodage, pistes, index des images, messages du rapport, journal.
export-dlg-diag-content-unopened = Contenu : versions, système, mode de décodage, état de l’ouverture (avec son erreur si elle a échoué), journal.
export-dlg-diag-name-home = Le dossier prévu n’a pas pu être lu en entier. Un nom libre du dossier personnel est proposé à la place.
export-dlg-diag-name-unchecked = Impossible de vérifier si ce nom est libre. Un fichier du même nom serait remplacé.
export-dlg-diag-absent = Absent : image, son, texte des sous-titres, contenu des paquets, texte brut des erreurs de FFmpeg et noms réels. Fichiers, dossiers, serveurs et services y portent des noms fabriqués (fichier-1, hote-1).
export-dlg-diag-sent = Rien n’est envoyé : l’application écrit seulement ce fichier. Relisez-le avant de le transmettre.
export-dlg-diag-naming-tip = Inactif le temps de trouver un nom de fichier libre dans ce dossier
export-dlg-diag-done = Diagnostic exporté : { $path }

## Arbre de structure (StructureTree.dc.html)
tree-title = Structure
tree-label = Arbre de structure
tree-tip = Flèches pour parcourir, Entrée pour sélectionner un flux, ← et → pour replier ou déplier
tree-hide = Masquer
tree-hide-tip = Replier le panneau Structure en rail d’icônes
tree-show-tip = Déplier le panneau Structure
tree-col-hier = Hiérarchie
tree-col-hier-tip = Conteneur → tables PSI/SI → programmes → flux élémentaires
tree-col-pid-tip = Packet Identifier, en hexadécimal puis en décimal (ISO/IEC 13818-1 §2.4.3.2)
tree-pcr-tip = Ce flux porte le PCR du programme (PCR_PID dans la PMT)
tree-pcr-pmt-tip = Le PCR de ce programme est porté par le PID de sa PMT (PCR_PID = PID de la PMT)
tree-ts-info = TSID { $tsid } · paquets de { $size } o
tree-ts-info-no-id = Paquets de { $size } o
tree-indexing = Indexation… { $percent } %
tree-pat-info = { $n ->
    [one] { $count } programme
   *[other] { $count } programmes
}
tree-program = Programme { $number }
tree-program-service = Programme { $number } « { $service } »
tree-program-info = PMT · PCR_PID { $pcr } · { $streams }
tree-program-info-shared = PMT · PCR_PID { $pcr }, flux du programme { $program } · { $streams }
tree-program-info-no-pcr = PMT · sans PCR · { $streams }
tree-kind-video = Vidéo
tree-kind-audio = Audio
tree-kind-subtitles = Sous-titres
tree-kind-teletext = Télétexte
tree-kind-data = Données
tree-stream-video = Vidéo { $codec }
tree-stream-audio = Audio { $codec }
# Audio MPEG : le nom du codec dit déjà « audio » (« Audio MPEG audio » sinon).
tree-stream-audio-mpeg = Audio MPEG
tree-not-analysed = non analysé
tree-manifest = Manifeste
tree-variant = Variante { $number }
tree-manifest-named = { $format } · { $name }
tree-rendition-audio = Audio
tree-rendition-video = Vidéo
tree-rendition-subtitles = Sous-titres
tree-rendition-closed_captions = Sous-titres codés
tree-rendition-lang = { $kind } { $language }
tree-rendition-m9 = analyse audio avec M9
tree-live = en direct
tree-live-badge = DIRECT
tree-encrypted = Chiffré
tree-encrypted-tip = Contenu chiffré : images indexées et navigables, jamais décodées
tree-analyze-variant = Analyser cette variante
tree-analyze-variant-tip = Indexer cette variante et l’afficher dans les vues (remplace la variante analysée)
tree-analyze-cancel = Annuler
tree-analyze-cancel-tip = Abandonner l’attente et revenir au manifeste
tree-cancel-failed = Retour à l’analyse précédente impossible : { $reason }
tree-variant-pending = Analyse en attente de la reconstitution des segments…
tree-variant-pending-tip = Analyse demandée : elle commence quand la reconstitution des segments de cette variante est finie
tree-variant-analyzed-tip = Variante analysée
tree-variant-error = Playlist injoignable : { $reason }
tree-variant-error-tip = Playlist de la variante injoignable : { $reason }
tree-rendition-error-tip = Playlist du rendu injoignable : { $reason }
tree-variant-failed = Analyse refusée : { $reason }
tree-variant-failed-tip = Analyse de la variante refusée : { $reason }
tree-variant-listed = { $listed } listée
tree-variant-reconstructed = { $reconstructed } reconstituées
tree-variant-listed-reconstructed = { $listed } listée + { $reconstructed } reconstituées
tree-variant-listed-reconstructed-count = { $listed } listée + { $n ->
    [one] { $count } segment reconstitué
   *[other] { $count } segments reconstitués
}
tree-reconstruct = Reconstituer les segments non listés
tree-reconstruct-tip = Chercher sur le serveur les segments de cette VOD absents de la playlist, puis analyser la variante avec eux (Réglages › OTT)
tree-reconstruct-cancel-tip = Abandonner la reconstitution et revenir à l’analyse précédente
tree-reconstruct-pending = Reconstitution des segments non listés…
tree-reconstruct-pending-tip = Reconstitution demandée : la variante est analysée avec les segments retrouvés une fois la recherche finie
tree-segments-reconstructed = { $n ->
    [one] { $count } segment reconstitué
   *[other] { $count } segments reconstitués
}
tree-footer-variants = { $n ->
    [one] { $count } variante
   *[other] { $count } variantes
}
tree-footer-renditions = { $n ->
    [one] { $count } rendu
   *[other] { $count } rendus
}
tree-raw-es = Flux élémentaire { $codec }
tree-bmff-fragment = Fragment · { $name }
tree-bmff-no-init = fMP4 / CMAF · sans segment d’initialisation
tree-bmff-fragments = { $n ->
    [one] { $count } fragment
   *[other] { $count } fragments
}
tree-bmff-not-fragmented = non fragmenté
tree-bmff-movie-info = mvhd · { $tracks } · durée { $duration }
tree-track-kind-video = vidéo
tree-track-kind-audio = audio
tree-track-kind-subtitles = sous-titres
tree-track-kind-teletext = télétexte
tree-track-kind-scte35 = SCTE-35
tree-track-kind-data = données
tree-track-id-tip = track_ID (tkhd)
tree-track-samples = { $n ->
    [one] { $count } échantillon
   *[other] { $count } échantillons
}
tree-footer-tracks = { $n ->
    [one] { $count } piste
   *[other] { $count } pistes
}
tree-count-tip = Messages : erreurs ●, avertissements ▲
tree-video-info = { $width } × { $height } · { $fps } im/s · { $profile }
tree-video-info-no-rate = { $width } × { $height } · { $profile }
tree-video-loading = Définition en cours de lecture…
tree-video-failed = Définition indisponible
tree-video-failed-tip = Lecture de la séquence impossible : { $reason }
tree-pcr-row = PID du PCR
tree-pcr-row-info = PID dédié au PCR, sans flux élémentaire
tree-pcr-row-tip = PID porteur du PCR (PCR_PID de la PMT) sans flux élémentaire ; ses messages comptent dans l’état du programme
tree-tip-ok = Aucun message
tree-tip-pending = Indexation en cours : état provisoire
tree-tip-partial = Copie locale incomplète, une partie n'est pas jugée
tree-tip-errors = { $n ->
    [one] { $count } erreur
   *[other] { $count } erreurs
}
tree-tip-warnings = { $n ->
    [one] { $count } avertissement
   *[other] { $count } avertissements
}
tree-tip-indicator = Indicateur TR 101 290 en défaut sur ce nœud ou ses descendants
tree-tip-agg = État agrégé des nœuds enfants : { $summary }
tree-tip-na = Type de flux reconnu, analyse détaillée non prise en charge dans cette version
tree-footer-programs = { $n ->
    [one] { $count } programme
   *[other] { $count } programmes
}
tree-footer-streams = { $n ->
    [one] { $count } flux élémentaire
   *[other] { $count } flux élémentaires
}
tree-footer-tables = { $n ->
    [one] { $count } table
   *[other] { $count } tables
}
tree-search-note = L’état des nœuds ignore la recherche du rapport
tree-search-note-tip = Les LED comptent tous les messages, sans la recherche plein texte du rapport
tts-notice = TTS : analyses de temps (PCR, tampons) non garanties
tts-notice-tip = Les paquets de ce fichier portent un horodatage de 4 octets : les analyses de temps propres au TS (PCR, tampons) peuvent ne pas être fiables
tree-empty = Aucun fichier ouvert
tree-empty-body = L’arbre du fichier s’affiche ici à son ouverture.
tree-rail-label = Flux du fichier
tree-rail-item-tip = { $label } · { $pid } — { $state }

## Vue Syntaxe (SyntaxView.dc.html)
syntax-toolbar = Outils de la vue Syntaxe
syntax-base = Base
syntax-base-tip = Affichage des valeurs en décimal ou en hexadécimal ; l’interprétation ne change pas
syntax-base-dec = Déc.
syntax-base-hex = Hex.
syntax-search = Rechercher un élément
syntax-search-tip = Rechercher un élément de syntaxe par son nom dans la vue brute (Entrée ou F3 : suivant)
syntax-search-none = aucun
syntax-expand = Tout déplier
syntax-expand-tip = Déplier tous les nœuds de la vue brute
syntax-collapse = Tout replier
syntax-collapse-tip = Replier tous les nœuds de la vue brute
syntax-hex = Vue hexadécimale
syntax-hex-tip = Afficher les octets de l’unité de l’élément sélectionné
syntax-next-fault = Faute suivante
syntax-next-fault-tip = Aller au prochain élément en faute (règle violée) de la vue brute
syntax-legend = Longueur et offset en bits · offset depuis le début de l’unité
syntax-check-tip = Contrôle de syntaxe de tout le fichier : ses fautes s’ajoutent au rapport (famille Syntaxe)
syntax-check-run = Contrôler la syntaxe
syntax-check-rerun = Relancer le contrôle
syntax-check-running = Contrôle de syntaxe en cours
syntax-check-progress = Contrôle de syntaxe : { $percent } %
syntax-check-done = Contrôle de syntaxe fait
syntax-check-cancelled = Contrôle de syntaxe annulé
syntax-check-failed = Contrôle de syntaxe en échec
syntax-empty = Aucune image courante
syntax-empty-body = Ouvrir un fichier vidéo : la syntaxe de l’image courante s’affiche ici.
frame-not-indexed = Image { $n } pas encore indexée
frame-index-stopped = Image { $n } non indexée
frame-index-stopped-body = L’indexation s’est arrêtée (annulée ou en échec) avant cette image : elle ne sera pas indexée pendant cette session.
data-not-indexed-body = Ses données s’affichent dès que l’indexation l’atteint.
syntax-not-indexed-body = Sa syntaxe s’affiche dès que l’indexation l’atteint.
syntax-params-title = Paramètres actifs
syntax-au-title = Access unit courante
syntax-no-params = aucun jeu en vigueur
syntax-au-sub = Image { $pres } (déc. { $decode })
syntax-au-units = { $n ->
    [one] { $count } unité
   *[other] { $count } unités
}
syntax-unit-bytes = { $n ->
    [one] { $count } octet
   *[other] { $count } octets
}
syntax-unit-at = octet { $offset }
syntax-unit-at-unknown = octet —
syntax-unit-emulation = { $n ->
    [one] { $count } octet d’émulation
   *[other] { $count } octets d’émulation
}
syntax-end-cut = coupée à la borne de lecture
syntax-end-truncated = tronquée
syntax-end-unreadable = illisible au-delà d’un champ fautif
syntax-capped = arbre borné
syntax-omitted = { $n ->
    [one] { $count } unité suivante non détaillée (au-delà des { $max } premières)
   *[other] { $count } unités suivantes non détaillées (au-delà des { $max } premières)
}
syntax-not-interpretable = Image non interprétable : jeu de paramètres de sa première slice absent ou illisible
syntax-damaged = Des octets de l’image ont été perdus : la syntaxe peut en être faussée
syntax-units-unknown = Place des unités dans l’image qui porte le jeu inconnue : offsets non montrés.
syntax-set-tip = Jeu porté par l’image { $frame } (ordre de décodage), access unit à l’octet { $offset } du fichier
syntax-set-not-in-au = Jeu absent des octets de l’image qui le porte : octets non disponibles
syntax-unit-tip = Unité à l’octet { $offset } de l’access unit (après son code de début)
syntax-row-hint = Clic : sélectionner · Double-clic ou Entrée : déplier
syntax-col-el = Élément
syntax-col-el-tip = Élément de syntaxe de la norme (structure ou champ), dans l’ordre de lecture du flux
syntax-col-val = Valeur
syntax-col-val-tip = Valeur lue dans le flux, en décimal ou en hexadécimal (choix de la base)
syntax-col-len = Long.
syntax-col-len-tip = Longueur en bits
syntax-col-off = Offset
syntax-col-off-tip = Offset en bits depuis le début de l’unité (sans ses octets d’émulation)
syntax-col-int = Interprétation
syntax-col-int-tip = Sens de la valeur selon la norme (nom, unité, règle violée)
syntax-tree-tip = Flèches : parcourir · Droite et gauche : déplier et replier
syntax-field-tip = Élément de syntaxe de la norme
syntax-group-tip = Structure de syntaxe de la norme
syntax-capped-tip = Suite de l’unité non détaillée : l’arbre a atteint sa borne de nœuds
hex-title = Vue hexadécimale
hex-legend = Octets barrés : émulation (00 00 03)
hex-selection = { $name } · bits { $first } à { $last } · octets { $from }–{ $to } surlignés
hex-selection-empty = { $name } · aucun bit
hex-bits-label = Bits de l’élément sélectionné
hex-bits-too-long = Élément sur { $count } octets : bits détaillés pour { $max } octets au plus
hex-grid-label = Octets de l’unité
hex-grid-tip = Flèches : parcourir les octets · Entrée : sélectionner le premier élément qui commence dans l’octet
hex-active = Octet { $addr } : { $value } ({ $bits })
hex-active-emulation = Octet { $addr } : { $value } ({ $bits }), octet d’émulation
hex-pick = Sélectionner un élément pour afficher ses octets.
hex-short = { $n ->
    [one] Octets reçus plus courts que l’unité : { $shown } octets montrés sur { $total }, { $count } octet manque.
   *[other] Octets reçus plus courts que l’unité : { $shown } octets montrés sur { $total }, { $count } octets manquent.
}

## Vue Transport (TransportView.dc.html)
tr-toolbar = Outils de la vue Transport
tr-seg-label = Segment
tr-seg-prev = Segment précédent
tr-seg-prev-tip = Segment précédent : sa 1re image (Page préc.)
tr-seg-next = Segment suivant
tr-seg-next-tip = Segment suivant : sa 1re image (Page suiv.)
tr-seg-none = { $dir ->
    [1] Aucun segment suivant avec une image indexée
   *[other] Aucun segment précédent avec une image indexée
}
tr-seg-index = Index
tr-seg-index-tip = Rang du segment de l’image courante dans la variante, sur le nombre de segments
tr-seg-of = { $index } / { $total }
tr-seg-first = 1re image
tr-seg-first-tip = Première image indexée du segment (ordre de décodage)
tr-seg-start = Début
tr-seg-start-tip = Début du segment dans la variante
tr-seg-duration = Durée
tr-seg-duration-tip = Durée EXTINF déclarée
tr-seg-duration-measured-tip = Durée mesurée sur les PTS (segment reconstitué)
tr-seg-origin-listed-tip = Origine du segment : listé dans le manifeste
tr-seg-origin-reconstructed-tip = Origine du segment : reconstitué (trouvé sur le serveur, hors du manifeste)
tr-seg-copy = Copier l’URL du segment { $uri }
tr-seg-copy-tip = Copier l’URL entière du segment, identifiants compris
tr-pid = PID
tr-pid-tip = Limiter les indicateurs à un PID
tr-program = Programme
tr-program-tip = Limiter les indicateurs aux PID d’un programme (PMT, flux, PCR)
tr-program-option = Programme { $program }
tr-all = Tous
tr-no-file = Aucun fichier prêt

## Vue Transport d'un MP4 (M8b, TransportView.dc.html)
transport-na-state = Pas d’analyse TR 101 290 : conteneur ISO BMFF
transport-na-title = TR 101 290 sans objet pour ce conteneur
transport-na-mp4 = Les indicateurs TR 101 290 s’appliquent au MPEG-2 TS. Ce fichier est un conteneur MP4 (ISO/IEC 14496-12) : voici à la place le résumé de ses pistes.
transport-na-fragmented = Les segments de cette variante sont en MP4 fragmenté (CMAF) : TR 101 290 ne s’applique pas. Voici le résumé des pistes et des fragments.
transport-mp4-tracks = Pistes
transport-mp4-col-id-tip = track_ID (tkhd)
transport-mp4-col-kind = Type
transport-mp4-col-kind-tip = Nature de la piste (handler_type de hdlr)
transport-mp4-col-codec = Codec
transport-mp4-col-codec-tip = Type de l’entrée d’échantillon (stsd)
transport-mp4-col-duration = Durée
transport-mp4-col-duration-tip = Durée des échantillons de la piste
transport-mp4-col-samples = Échantillons
transport-mp4-col-samples-tip = Nombre d’échantillons indexés de la piste
transport-mp4-col-rate = Débit moyen
transport-mp4-col-rate-tip = Octets des échantillons sur la durée de la piste
transport-mp4-untracked = { $trafs } traf hors des pistes déclarées : { $samples }, { $size }
transport-mp4-fragments = Fragments
transport-mp4-fragments-tip = Paires moof + mdat
transport-mp4-fragmentation = Fragmentation
transport-mp4-fragmentation-tip = Fichier fragmenté s’il a des boîtes moof (mvex dans moov)
transport-mp4-fragmentation-none = aucune (moov + mdat)
transport-mp4-durations = Durées
transport-mp4-durations-tip = Durée la plus courte et la plus longue d’un fragment (trun)
transport-mp4-sidx-tip = Segment index (sidx)
transport-mp4-present = présent
transport-mp4-absent = absent
transport-mp4-col-timescale-tip = Unités de temps par seconde de la piste (mdhd)
transport-mp4-structure = Structure
transport-mp4-moov-start = début de fichier
transport-mp4-moov-end = fin de fichier
transport-mp4-moov-tip = Offset { $offset }. En fin de fichier (après le mdat), la lecture progressive attend la fin du téléchargement
transport-mp4-moov-tip-none = Pas de moov dans le fichier
transport-mp4-mdat-tip = { $n ->
    [one] { $count } boîte mdat, taille totale
   *[other] { $count } boîtes mdat, taille totale
}
transport-mp4-edits = { $n ->
    [one] { $count } entrée
   *[other] { $count } entrées
}
transport-mp4-edits-tip = Entrées de la liste d’édition (edts / elst) de chaque piste
transport-mp4-tfdt-ok = continu
transport-mp4-tfdt-gaps = { $n ->
    [one] { $count } discontinuité
   *[other] { $count } discontinuités
}
transport-mp4-tfdt-tip = baseMediaDecodeTime : trous ou recouvrements entre fragments d’une piste
transport-mp4-events-tip = Événements relevés (emsg, emib)
tr-state-none = Aucune analyse TR 101 290 lancée
tr-none-body = L’analyse TR 101 290 et les débits se font en une passe sur le fichier, en arrière-plan.
tr-state-waiting = Analyse en attente (fin de l’indexation ou passe en cours)
tr-state-running = Analyse en cours · { $percent } % · résultats partiels
tr-state-complete = Analyse terminée · { $size }
tr-state-cancelled = Analyse interrompue · { $percent } % · résultats partiels
tr-state-failed = Analyse en échec · { $percent } % · résultats partiels
tr-state-unreadable = État de l’analyse inconnu : la relecture du tableau de bord a échoué
tr-outdated = Les réglages TR 101 290 ont changé : ces résultats sont ceux des anciens. Relancer l’analyse télécharge à nouveau le contenu, elle attend donc votre demande.
tr-outdated-running = Les réglages TR 101 290 ont changé : cette analyse utilise les anciens. La relancer télécharge à nouveau le contenu, elle attend donc votre demande.
tr-stop = Interrompre
tr-stop-tip = Interrompre l’analyse TR 101 290 — les résultats partiels restent affichés
tr-rerun = Relancer
tr-rerun-tip = Relancer l’analyse avec les réglages actuels (seuils, tests actifs)
tr-run = Lancer l’analyse
tr-run-tip = Lancer l’analyse TR 101 290 et les débits (une passe sur le fichier, en arrière-plan)
tr-grid = Indicateurs TR 101 290
tr-grid-tip = Flèches : changer d’indicateur ; Entrée : aller à la première occurrence ; Maj+Entrée : à la dernière
tr-p1 = Priorité 1
tr-p2 = Priorité 2
tr-p1-tip = Indicateurs de priorité 1 (TR 101 290 §5.2.1) : indispensables au décodage
tr-p2-tip = Indicateurs de priorité 2 (TR 101 290 §5.2.2) : surveillance continue recommandée
tr-col-occ = Occurrences
tr-col-occ-tip = Occurrences relevées par l’analyse en cours (avertissements compris)
tr-col-first = Première
tr-col-first-tip = Cliquer pour aller à l’image concernée
tr-col-last = Dernière
tr-col-last-tip = Instant d’arrivée de la dernière occurrence
tr-col-dist = Répartition
tr-col-dist-tip = Occurrences le long du fichier (en octets) ; en gris, la partie pas encore analysée
tr-kpi-p1-tip = Synthèse des indicateurs de priorité 1 (indispensables au décodage)
tr-kpi-p2-tip = Synthèse des indicateurs de priorité 2 (surveillance recommandée)
tr-kpi-clean = Aucune faute relevée
tr-kpi-errors = { $count ->
    [one] { $count } erreur
   *[other] { $count } erreurs
}
tr-kpi-warnings = { $count ->
    [one] { $count } avertissement
   *[other] { $count } avertissements
}
tr-kpi-occ = { $count ->
    [one] 1 occurrence
   *[other] { $total } occurrences
}
tr-kpi-none = —
tr-kpi-progress = Fichier analysé
tr-kpi-progress-tip = Part du fichier lue par l’analyse TR 101 290
tr-kpi-progress-sub = { $done } sur { $total }
tr-ind-pending = Pas encore évalué
tr-ind-correct = Correct
tr-ind-not-evaluable = Non évaluable
tr-ind-warning = Avertissement
tr-ind-error = Erreur
tr-ind-disabled = Désactivé (réglages)
tr-ind-none = Sans objet
tr-ind-none-filtered = Sans objet pour les PID choisis
tr-ind-pending-final = Données insuffisantes (jamais évalué sur la partie analysée)
tr-at-packet = paquet { $packet }
tr-jump-tip = Paquet { $packet } · position { $offset } · image { $frame } — cliquer pour aller à cette image
tr-jump-none-tip = Paquet { $packet } · position { $offset } · aucune image située
tr-hist = { $count ->
    [one] Répartition : 1 occurrence
   *[other] Répartition : { $total } occurrences
}
tr-pcr = Informations PCR
tr-pcr-pid = PID du PCR
tr-pcr-pid-tip = PID porteur du PCR d’un programme (PMT)
tr-pcr-table-tip = Par groupe de tranches de 100 ms d’arrivée : débit moyen (pente de la dernière minute), écarts extrêmes à cette droite, PCR jugés
tr-pcr-col-time = Début
tr-pcr-col-time-tip = Instant d’arrivée du début du groupe de tranches
tr-pcr-col-rate = Débit moyen
tr-pcr-col-rate-tip = Débit du multiplex déduit des PCR (pente de la dernière minute)
tr-pcr-col-dev-min = Écart min.
tr-pcr-col-dev-min-tip = Plus grand écart négatif d’un PCR à la droite du débit
tr-pcr-col-dev-max = Écart max.
tr-pcr-col-dev-max-tip = Plus grand écart positif d’un PCR à la droite du débit
tr-pcr-col-pcrs = PCR jugés
tr-pcr-col-pcrs-tip = Nombre de PCR jugés dans le groupe de tranches
tr-pcr-pending = Aucun PCR jugé pour l’instant
tr-pcr-none = Aucun PCR jugé sur ce PID

## Proposition des analyses (bandeau, à l'arrivée de analysis_available)
analysis-banner = Analyses du fichier
analysis-banner-software = Décodage logiciel : les analyses ne sont pas lancées d’office, pour garder la navigation fluide.
analysis-banner-on-demand = Analyses lancées à la demande (réglages).
analysis-banner-hw-off = Décodage matériel désactivé (réglages) : les analyses ne sont pas lancées d’office.
analysis-banner-generic = Les analyses de ce fichier n’ont pas été lancées automatiquement.
analysis-banner-failed = L’état des analyses n’a pas pu être lu ({ $reason }) : rien n’est proposé, pour ne pas relancer une analyse déjà en cours.
analysis-reread-tip = Relire l’état des analyses du fichier
analysis-banner-kinds = À lancer : { $kinds }
analysis-kind-tr101290 = TR 101 290
analysis-kind-bitrate = débits
analysis-kind-syntax = syntaxe et conformité vidéo
analysis-kind-timing = timing
analysis-kind-buffers = buffers
analysis-list-separator = { ", " }
analysis-launch = Lancer
analysis-launch-tip = Lancer maintenant ces analyses, en arrière-plan
analysis-later = Plus tard
analysis-later-tip = Masquer la proposition : les analyses se lancent aussi depuis les vues Transport et Syntaxe

## Vue Débits (BitrateView.dc.html)
br-toolbar = Outils de la vue Débits
br-mode = Représentation
br-mode-stacked = Empilé
br-mode-stacked-tip = Séries empilées : la somme donne le débit du multiplex
br-mode-overlaid = Superposé
br-mode-overlaid-tip = Séries superposées, chacune depuis zéro
br-window = Fenêtre
br-window-tip = Fenêtre glissante des débits minimal et maximal du tableau : 100 ms ou 1 s (les débits sont mesurés par tranches de 100 ms)
br-window-option = { $ms ->
    [1000] 1 s
   *[other] { $ms } ms
}
br-total = Total multiplex
br-total-tip = Débit du multiplex sur chaque point, tel que le moteur le mesure
br-pid-tip = { $pid } · { $type }
br-chart-stacked = Débit par PID dans le temps, séries empilées, et débit du multiplex
br-chart-overlaid = Débit par PID dans le temps, séries superposées, et débit du multiplex
br-chart-tip = Cliquer sur le graphe mène à l’image de cet instant ; flèches gauche et droite : point précédent ou suivant ; Entrée : aller à l’image du point
br-point = { $time } · total { $total }
br-point-frame = image { $frame }
br-point-no-frame = aucune image située
br-point-pid = { $pid } { $rate }
br-no-frame = Aucune image située à cet instant
br-reduced = Série ramenée à { $points } points : chaque point regroupe jusqu’à { $slices } tranches de 100 ms
br-reduced-tip = Le moteur rend au plus { $max } points ; un point donne le débit moyen de ses tranches
br-mean-rate-tip = Débit moyen du multiplex sur le fichier analysé
br-table = Débits par PID
br-col-pid = PID
br-col-pid-tip = PID mesuré (hexadécimal)
br-col-type = Type
br-col-type-tip = Nature du PID d’après la structure du flux
br-col-min = Min (Mbit/s)
br-col-min-tip = Débit minimal sur la fenêtre glissante
br-col-avg = Moyen
br-col-avg-tip = Débit moyen : part des paquets du PID × débit du multiplex
br-col-max = Max
br-col-max-tip = Débit maximal sur la fenêtre glissante
br-col-share = Part du multiplex
br-col-share-tip = Part des paquets du PID dans le multiplex
br-total-row = Total multiplex
br-type-pmt = PMT · programme { $program }
br-type-null = Bourrage (paquets nuls)
br-type-other = PID absent de la structure
br-no-file = Aucun fichier prêt
br-state-none = Aucune analyse des débits lancée
br-none-body = Les débits se mesurent en une passe sur le fichier, en arrière-plan.
br-state-unreadable = État de l’analyse inconnu : la relecture des débits a échoué
br-run = Lancer l’analyse des débits
br-run-tip = Lancer l’analyse des débits (une passe sur le fichier, en arrière-plan)
br-busy-tip = Une analyse du transport est en cours : les débits se lancent quand elle est finie
br-stop-tip = Interrompre la passe de transport, qui ne fait que les débits — les résultats partiels restent affichés
br-rerun-tip = Relancer l’analyse des débits seule : une analyse TR 101 290 terminée et ses résultats restent
br-no-time = Aucun PCR : débits en bit/s inconnus, parts en paquets seulement
br-series-waiting = Aucune tranche mesurée pour l’instant
br-series-empty = Aucune tranche datée : le graphe est vide
br-stop-both-tip = Interrompre la passe de transport : l’analyse des débits et l’analyse TR 101 290 qu’elle fait aussi s’arrêtent — les résultats partiels restent affichés
br-stop-unknown-tip = Interrompre la passe de transport : toutes ses analyses s’arrêtent (débits, et TR 101 290 si elle est lancée avec eux) — les résultats partiels restent affichés
br-point-pending = image pas encore connue (position pas encore indexée)
br-frame-pending = Position pas encore indexée : l’image de cet instant sera connue quand l’indexation l’aura atteinte

## Barre d'état (StatusBar.dc.html) et journal du moteur
status-no-file = Aucun fichier ouvert
status-encrypted = Chiffré
status-encrypted-tip = Contenu chiffré : images indexées et navigables, jamais décodées
status-cert-ignored = Certificat ignoré
status-cert-ignored-tip = { $n ->
    [one] Hôte ouvert malgré une erreur de certificat (« Ignorer les erreurs de certificat », Réglages › Réseau) : { $hosts }
   *[other] Hôtes ouverts malgré une erreur de certificat (« Ignorer les erreurs de certificat », Réglages › Réseau) : { $hosts }
}
status-file-tip = Fichier ouvert : { $path }
status-host-tip = Hôte de la source réseau
status-host-unsized-tip = Hôte de la source réseau ; taille totale inconnue
status-size-tip = { $bytes } octets
status-format-packet = { $size } o
status-format-programs = { $n ->
    [one] { $count } programme
   *[other] { $count } programmes
}
status-format-ts-tip = Conteneur détecté, taille des paquets et nombre de programmes (PAT). Heure d’arrivée : { $arrival ->
   *[estimated] estimée d’après les PCR
}
status-format-es-tip = Flux élémentaire brut : format détecté
status-format-fragment = fragment seul
status-format-mp4-tip = Fichier ISO BMFF : forme décidée après la lecture du film (moov)
status-index = Indexation { $percent } %
status-index-detail = { $done } / { $total }
status-index-tip = Indexation du fichier en cours : la partie déjà indexée est utilisable
status-index-cancel = Annuler
status-index-cancel-tip = Interrompre l’indexation — la partie déjà indexée reste utilisable
status-index-complete = Indexation terminée
status-index-complete-tip = Fichier entièrement indexé
status-index-cancelled = Indexation annulée
status-index-cancelled-tip = Indexation interrompue : la partie déjà indexée reste utilisable, l’index ne sera jamais complet
status-index-failed = Indexation en échec : { $reason }
status-index-failed-tip = L’indexation s’est arrêtée avant la fin du fichier : la partie déjà indexée reste utilisable
status-cancel-failed = Annulation refusée : { $reason }
status-index-stale = Indexation : { $percent } % au dernier relevé
status-index-stale-tip = Moteur déconnecté : l’avancement n’est plus suivi, la valeur est celle du dernier relevé
status-cancel-offline-tip = Moteur déconnecté : l’annulation sera possible une fois la liaison rétablie
status-job-transport = Analyse du transport
status-job-syntax_check = Contrôle de syntaxe
status-job-timing = Analyse du timing
status-job-buffers = Contrôle des buffers
status-job-export = Export d’un fichier
status-job-search_rebuild = Reconstruction de la recherche
status-job-video = { $job } ({ $video })
status-job-pending = { $job } : en attente
status-job-running = { $job } : en cours
status-job-percent = { $job } : { $percent } %
status-job-cancelled = { $job } : tâche annulée
status-job-failed = { $job } : tâche en échec ({ $reason })
status-job-tip = Tâche de fond du moteur sur le fichier ouvert
status-job-cancel-tip = Interrompre la tâche — ce qui est déjà calculé reste consultable
status-decode = Décodage : { $mode ->
    [hardware] matériel
    [software] logiciel
    [unavailable] indisponible
   *[unknown] inconnu
}
status-decode-tip = Mode de décodage réel des images de la piste montrée, tel que le moteur le constate : matériel (GPU) ou logiciel (processeur)
status-journal = Journal ({ $count })
status-journal-tip = Messages du moteur : cycle de vie (nettoyage du dossier de travail, recherche, réglages) et repli du décodage
status-connection = { $state ->
    [up] Moteur connecté
    [connecting] Connexion au moteur…
    [taken-over] Application ouverte dans un autre onglet
    [token] Jeton du pont requis
   *[down] Moteur déconnecté
}
status-connection-tip = Liaison avec le moteur d’analyse (pont local)
status-reconnect = Reconnecter
status-reconnect-tip = Rétablir la liaison avec le moteur : l’état du fichier ouvert est relu
status-reconnect-failed = Reconnexion en échec
status-take-back = Reprendre ici
status-take-back-tip = Reprendre la main dans cet onglet : l’autre onglet est alors déconnecté
status-lang = Langue
status-lang-tip = Langue de l’interface — appliquée à chaud
status-lang-fr = FR
status-lang-en = EN
status-lang-failed = Langue non enregistrée : { $reason }
journal-title = Journal du moteur
journal-empty = Aucun message
journal-close = Fermer le journal
journal-close-tip = Fermer le journal (Échap)
journal-fallback = Image { $pres } : { $reason }

## Accueil (Accueil.dc.html) et fichiers récents
welcome-label = Accueil
welcome-title = Ouvrir un fichier à analyser
welcome-intro = Transport Stream, flux élémentaire brut, MP4/MOV/fMP4, HLS ou DASH. Les fichiers de plusieurs Go s’ouvrent immédiatement : l’indexation se poursuit en arrière-plan.
welcome-open = Ouvrir un fichier…
welcome-open-tip = Ouvrir un fichier : TS, ES brut, MP4/MOV/fMP4, playlist HLS ou MPD DASH
welcome-extensions = .ts .m2ts .mts .tts .trp · .h264 .264 .avc · .h265 .265 .hevc · .m2v .mpv · .es .bin · .mp4 .mov .m4v .m4a .m4s .cmfv .cmfa · .m3u8 .m3u .mpd
welcome-extensions-tip = Extensions reconnues ; pour une autre extension, le format est demandé à l’ouverture
welcome-opening = Ouverture de { $path }…
welcome-drop-hint = ou déposez un fichier ici
drop-extra = { $count ->
    [one] 1 autre fichier ignoré
   *[other] { $count } autres fichiers ignorés
}
drop-directory = Un dossier ne peut pas être ouvert : déposez un fichier.
drop-notice-tip = Message du dépôt de fichiers, effacé après quelques secondes ; cliquer dessus le ferme
welcome-recent-title = Fichiers récents
welcome-recent-hint = Un fichier disparu ou modifié depuis sa dernière ouverture est signalé
welcome-recent-clear = Effacer la liste
welcome-recent-clear-tip = Effacer la liste des fichiers récents (les fichiers eux-mêmes ne sont pas touchés)
welcome-recent-empty = Aucun fichier ouvert récemment.
welcome-formats-title = Formats et analyses disponibles
welcome-formats-containers = Conteneurs et sources
welcome-formats-codecs = Codecs et pistes
welcome-formats-checks = Contrôles
welcome-formats-explore = Exploration
welcome-mod-ts = MPEG-2 TS / TTS
welcome-mod-ts-v = paquets 188, 192, 204, 208 o · SPTS, MPTS
welcome-mod-ts-tip = ISO/IEC 13818-1
welcome-mod-es = ES bruts
welcome-mod-es-v = H.264/AVC · H.265/HEVC · MPEG-2 Video
welcome-mod-es-tip = Flux élémentaires vidéo sans conteneur
welcome-mod-mp4 = MP4 / MOV / fMP4
welcome-mod-mp4-v = ISO BMFF, QuickTime, CMAF · fragment seul
welcome-mod-mp4-tip = ISO/IEC 14496-12 et 14496-14 ; arbre des boîtes, pistes et fragments
welcome-mod-hls = HLS
welcome-mod-hls-v = segments TS et fMP4
welcome-mod-hls-tip = RFC 8216 ; un direct est lu une fois, à l’ouverture ; un contenu chiffré est signalé, jamais déchiffré
welcome-mod-dash = DASH
welcome-mod-dash-v = segments fMP4 et TS
welcome-mod-dash-tip = ISO/IEC 23009-1 ; un direct est lu une fois, à l’ouverture ; un contenu chiffré est signalé, jamais déchiffré
welcome-mod-source = Sources
welcome-mod-source-v = fichier local, URL HTTP ou HTTPS · copie locale d’un HLS ou d’un DASH
welcome-mod-source-tip = Un contenu distant s’ouvre sur place, ou se télécharge puis s’ouvre
welcome-mod-video = Vidéo
welcome-mod-video-v = H.264/AVC, H.265/HEVC, MPEG-2 Video : décodés et analysés
welcome-mod-video-tip = SDR, HDR10, HDR10+, HLG et Dolby Vision distingués ; un autre codec vidéo (AV1, VP9, VC-1…) est listé, pas analysé
welcome-mod-audio = Audio
welcome-mod-audio-v = AAC, AC-3, E-AC-3, MPEG Audio : reconnus, pas analysés
welcome-mod-audio-tip = Trames repérées et alignées sur l’image, écart audio/vidéo mesuré ; ni décodage, ni écoute, ni analyse du contenu
welcome-mod-subtitles = Sous-titres
welcome-mod-subtitles-v = DVB, télétexte, WebVTT, TTML : reconnus, pas décodés
welcome-mod-subtitles-tip = DVB et télétexte en TS ; WebVTT, TTML, tx3g et CEA-608 en piste MP4 ; en HLS et DASH, pistes listées avec le manifeste
welcome-mod-ads = Publicité
welcome-mod-ads-v = SCTE-35, marqueurs HLS et DASH : repérés, contenu pas décodé
welcome-mod-ads-tip = Sections SCTE-35 d’un TS, emsg d’un fMP4, EXT-X-CUE-OUT/IN, EXT-X-DATERANGE et EventStream, placés sur les images quand leur instant est connu ; le contenu SCTE-35 n’est pas décodé
welcome-mod-metadata = Métadonnées
welcome-mod-metadata-v = ID3 temporisé, emsg (fMP4) : repérés, contenu pas décodé
welcome-mod-metadata-tip = Événements placés sur les images ; les autres données sont listées comme pistes, sans analyse du contenu
welcome-mod-tr = TR 101 290
welcome-mod-tr-v = priorités 1 et 2 (pas la 3), en TS
welcome-mod-tr-tip = ETSI TR 101 290 : synchronisation, continuité, PAT, PMT, CAT, CRC, PCR et PTS ; les indicateurs de priorité 3 ne sont pas contrôlés
welcome-mod-conformance = Conformité vidéo
welcome-mod-conformance-v = profil, niveau, ordre des unités et de sortie, HDR · DVB en option
welcome-mod-conformance-tip = H.264, HEVC et MPEG-2 contre leur norme ; les règles DVB (ETSI TS 101 154), en TS seulement, s’activent dans les réglages
welcome-mod-timing = Timing, buffers
welcome-mod-timing-v = marge, cadence, écart audio/vidéo · T-STD, CPB, DPB, VBV
welcome-mod-timing-tip = Horodatages et buffers du décodeur de référence ; ce qu’un conteneur ne permet pas de mesurer est dit, avec sa raison
welcome-mod-declared = MP4 / CMAF
welcome-mod-declared-v = boîtes, tables, fragments · déclaré contre mesuré
welcome-mod-declared-tip = Images-clés, configuration du codec, dimensions, couleurs, durées et débits déclarés, comparés au flux
welcome-mod-manifests = HLS / DASH
welcome-mod-manifests-v = syntaxe, segments injoignables, durées, débit, alignement
welcome-mod-manifests-tip = Playlists et MPD contrôlés, puis comparés à leurs segments et d’une variante à l’autre
welcome-mod-structure = Structure
welcome-mod-structure-v = PAT, CAT, PMT, SDT · boîtes MP4 · variantes et segments
welcome-mod-structure-tip = Arbre du fichier ou du manifeste
welcome-mod-bitrate = Débits
welcome-mod-bitrate-v = par PID, dans le temps (TS)
welcome-mod-bitrate-tip = Tableau et graphe du débit de chaque PID d’un TS
welcome-mod-syntax = Syntaxe
welcome-mod-syntax-v = bit à bit : VPS/SPS/PPS, SEI, en-têtes de slices
welcome-mod-syntax-tip = Éléments de syntaxe de chaque image, avec leurs octets ; en MPEG-2, en-têtes de séquence, de GOP et d’image
welcome-mod-image = Image
welcome-mod-image-v = zoom 50–400 %, Y/U/V, slices, tuiles
welcome-mod-image-tip = Image décodée, composantes et grille de découpage
welcome-mod-report = Rapport
welcome-mod-report-v = filtres, regroupement · export CSV, texte, diagnostic
welcome-mod-report-tip = Messages de l’analyse, filtrables et exportables ; le diagnostic décrit un défaut sans nom réel ni contenu du fichier
recent-list-label = Fichiers récents
recent-list-tip = Flèches pour choisir un fichier, Entrée pour l’ouvrir
recent-col-name = Nom
recent-col-size = Taille
recent-col-dir = Emplacement
recent-col-opened = Ouvert
recent-col-state = État
recent-state-checking = Vérification…
recent-state-ok = Disponible
recent-state-missing = Introuvable
recent-state-changed = Modifié
recent-size-unknown = —
recent-state-unknown = État inconnu
recent-info-missing = Fichier introuvable : déplacé, supprimé ou support déconnecté
recent-info-changed = Modifié depuis sa dernière ouverture : { $size }, le { $date }
recent-info-unknown = État du fichier non vérifié : l’hôte n’a pas répondu
recent-row-tip = { $path } — Entrée pour l’ouvrir

## Fenêtre d'ouverture (navigation dans le disque local, saisie du chemin, autocomplétion)
open-dlg-title = Ouvrir un fichier
open-dlg-hint = Transport Stream, flux élémentaire brut, MP4/MOV/fMP4, playlist HLS ou MPD DASH. Double-clic ou Entrée pour ouvrir un fichier ou entrer dans un dossier ; Retour arrière remonte au dossier parent.
open-dlg-suggestions = Entrées du dossier
open-dlg-completion-failed = Propositions indisponibles : saisir le chemin complet.
open-dlg-open = Ouvrir
open-dlg-open-tip = Ouvrir le fichier choisi, ou le chemin saisi (Entrée)
open-dlg-cancel-tip = Fermer ce dialogue sans rien ouvrir (Échap)
open-dlg-title-init = Choisir le segment d’initialisation
open-dlg-hint-init = Segment d’initialisation du fragment ouvert (init.mp4, moov sans échantillons). Double-clic ou Entrée pour le choisir ou entrer dans un dossier ; Retour arrière remonte au dossier parent.
open-dlg-choose = Choisir
open-dlg-choose-tip = Désigner le fichier choisi, ou le chemin saisi, comme segment d’initialisation du fragment, sans l’ouvrir (Entrée)
open-crumbs-label = Dossier courant
open-crumb-tip = Aller au dossier { $path }
open-places-label = Raccourcis
open-home = Dossier personnel
open-home-tip = Aller au dossier personnel
open-recent = Récents
open-recent-tip = Lister les fichiers ouverts récemment
open-root = Racine
open-root-tip = Aller à la racine du disque (/)
open-list-label = Contenu du dossier
open-recent-list-label = Fichiers récents
open-list-tip = Flèches pour choisir, Entrée ou double-clic pour ouvrir, Retour arrière pour remonter, lettres pour sauter à un nom
open-col-name = Nom
open-col-name-tip = Trier par nom ; second clic : ordre inverse
open-col-size = Taille
open-col-size-tip = Trier par taille ; second clic : ordre inverse
open-col-date = Date
open-col-date-tip = Trier par date de modification ; second clic : ordre inverse
open-list-missing = Dossier introuvable
open-list-denied = Accès refusé à ce dossier
open-list-unavailable = Liste du dossier indisponible
open-list-truncated = Liste incomplète : dossier de plus de 10 000 entrées, ou lu en partie seulement
open-list-empty = Aucune entrée à afficher.
open-recent-empty = Aucun fichier ouvert récemment.
open-show-all = Tous les fichiers
open-show-all-tip = Montrer tous les fichiers, pas seulement les formats ouvrables (TS, ES brut, extensions mémorisées dans les réglages)
open-show-hidden = Fichiers cachés
open-show-hidden-tip = Montrer les fichiers et dossiers dont le nom commence par un point
menu-file-close = Fermer le fichier
menu-file-close-tip = Fermer le fichier ouvert et revenir à l’accueil
menu-file-quit = Quitter l’application
menu-file-quit-tip = Arrêter l’application (moteur et serveur local) ; l’onglet peut ensuite être fermé
stopped-title = Application arrêtée
stopped-body = Vous pouvez fermer cet onglet.
update-banner = Mise à jour de l’application
update-banner-text = L’application a été mise à jour : redémarrez-la pour utiliser la nouvelle version.
update-banner-serve = L’ancien service est retiré : arrêtez-le avec
update-banner-serve-then = puis relancez media-analyzer.

## Choix du format (extension inconnue, état needs_format)
fmt-dlg-title = Choisir le format du fichier
fmt-dlg-body = L’extension « { $ext } » n’est pas reconnue : choisir le format dans lequel lire ce fichier.
fmt-dlg-body-noext = Ce fichier n’a pas d’extension : choisir le format dans lequel le lire.
fmt-dlg-detected = Format reconnu dans le contenu : { $format }
fmt-dlg-undetected = Aucun format reconnu dans le contenu.
fmt-dlg-formats = Format du fichier
fmt-ts = MPEG-2 TS
fmt-ts-tip = Transport Stream (ISO/IEC 13818-1)
fmt-h264 = H.264/AVC
fmt-h264-tip = Flux élémentaire brut H.264/AVC (ISO/IEC 14496-10)
fmt-hevc = H.265/HEVC
fmt-hevc-tip = Flux élémentaire brut H.265/HEVC (ISO/IEC 23008-2)
fmt-mpeg2 = MPEG-2 Video
fmt-mpeg2-tip = Flux élémentaire brut MPEG-2 Video (ISO/IEC 13818-2)
fmt-dlg-remember = Toujours ouvrir les fichiers « { $ext } » dans ce format
fmt-dlg-remember-tip = Mémoriser l’association dans les réglages : le fichier suivant de cette extension s’ouvrira directement
fmt-dlg-open = Ouvrir
fmt-dlg-open-tip = Ouvrir le fichier dans le format choisi
fmt-dlg-cancel-tip = Ne pas ouvrir ce fichier (Échap)
## Réglages (Reglages.dc.html)
set-title = Réglages
set-close = Fermer
set-close-tip = Fermer sans appliquer (Échap)
set-sections = Sections des réglages
set-sections-tip = Flèches haut et bas : changer de section
set-nav-note = Les réglages s’ouvrent sur la section de l’analyse courante. Les sections des analyses à venir apparaîtront ici.
set-sec-display = Affichage
set-sec-display-desc = Langue, thème et présentation des valeurs numériques.
set-sec-logs = Journaux
set-sec-logs-desc = Volume du rapport et format d’export.
set-sec-tr101290 = TS / TR 101 290
set-sec-tr101290-desc = Tests de conformité du Transport Stream selon ETSI TR 101 290. Chaque test peut être désactivé ; les seuils s’appliquent à la prochaine analyse.
set-sec-video = Vidéo
set-sec-video-desc = Décodage, navigation image par image et formats imposés à l’ouverture.
set-check-all = Tout cocher
set-check-all-tip = Activer ou désactiver toutes les options de cette section
set-loading = Lecture des réglages…
set-grp-interface = Interface
set-grp-values = Valeurs
set-language = Langue
set-language-tip = Appliquée à chaud, sans redémarrage ; « Système » suit la langue du système
set-lang-system = Système
set-theme = Thème
set-theme-tip = Le thème sombre fait ressortir l’image ; « Système » suit le thème du système
set-theme-dark = Sombre
set-theme-light = Clair
set-theme-system = Système
set-density = Densité des tableaux
set-density-tip = Hauteur des lignes des tableaux
set-density-compact = Compacte
set-density-comfortable = Confortable
set-syntax-hex = Afficher les valeurs de syntaxe en hexadécimal par défaut
set-syntax-hex-tip = Bascule également disponible dans la vue Syntaxe (Ctrl+H)
set-hex-upper = Chiffres hexadécimaux en majuscules
set-hex-upper-tip = PID et valeurs en hexadécimal : 0x01F4 plutôt que 0x01f4 (arbre, syntaxe, transport)
set-work-dir = Dossier de travail
set-work-dir-tip = Bases de travail des fichiers ouverts ; vide : dossier par défaut. Flèches : dossiers proposés
set-work-dir-placeholder = Dossier par défaut
set-work-dir-suggestions = Dossiers proposés
set-work-dir-note = Un nouveau dossier s’applique au prochain fichier ouvert ; le fichier ouvert garde sa base.
set-completion-failed = Dossiers proposés indisponibles : saisir le chemin en entier.
set-grp-volume = Volume
set-mute = Mettre en sourdine un type de message après N occurrences
set-mute-tip = Les occurrences suivantes sont comptées mais non listées ; pris en compte au prochain fichier ouvert
set-mute-n = N =
set-grp-export = Export
set-export-format = Format d’export par défaut
set-export-format-tip = Format proposé à l’export du rapport
set-grp-general = Général
set-launch = Lancement des analyses à la fin de l’indexation
set-launch-tip = Automatique : lancées en décodage matériel, laissées à la demande en décodage logiciel. Un MP4 distant ou un TS lu en HTTP attend toujours une demande : chaque analyse le téléchargerait
set-launch-auto = Automatique
set-launch-on-demand = À la demande
set-launch-always = Toujours
set-tei = Ignorer les paquets avec transport_error_indicator = 1
set-tei-tip = Ces paquets ne sont alors pas analysés par les autres contrôles
set-rate-window = Fenêtre du débit moyen
set-rate-window-tip = Durée sur laquelle le débit moyen est calculé, de { $min } à { $max } s
set-thr-interval = Intervalle max
set-thr-delay = Délai
set-thr-jump = Saut max
set-thr-tolerance = Tolérance ±
set-thr-tip = Seuil de l’indicateur, appliqué à la prochaine analyse
set-unit-ms = ms
set-unit-ns = ns
set-unit-s = s
set-pid-all = 1.6 : surveiller aussi les flux de données (sous-titres, Teletext, SCTE-35)
set-pid-all-tip = Sinon, seuls les flux vidéo et audio et les PID de PCR sont surveillés (TR 101 290 §5.2.1)
set-grp-decoding = Décodage
set-hw = Décodage matériel (VA-API) quand il est disponible
set-hw-tip = Bascule automatique vers le décodage logiciel en cas d’échec ; décoché : toujours logiciel
set-gops = Nombre de GOP décodés lors d’un saut
set-gops-tip = De { $min } à { $max } ; plus de GOP : navigation arrière plus fluide, plus de mémoire
set-gops-unit = GOP
set-grp-formats = Formats imposés par extension
set-ext = Extension
set-ext-tip = Extension du fichier ; rangée en minuscules, sans point
set-ext-format = Format
set-ext-format-tip = Format dans lequel ouvrir les fichiers de cette extension
set-ext-remove = Retirer
set-ext-remove-tip = Retirer cette association
set-ext-add = Ajouter une extension
set-ext-add-tip = Imposer un format à une nouvelle extension
set-ext-none = Aucun format imposé : le format est reconnu dans le contenu du fichier.
set-ext-empty = Extension vide
set-ext-collision = Extension « { $ext } » saisie deux fois
set-num-invalid = nombre entier attendu
set-tr-note = Les modifications TR 101 290 relancent l’analyse du fichier ouvert, sauf s’il doit être téléchargé à nouveau : elle attend alors votre demande.
set-cancel-tip = Fermer sans appliquer (Échap)
set-apply = Appliquer
set-apply-tip = Appliquer sans fermer
set-ok = OK
set-ok-tip = Appliquer et fermer (Entrée)
set-saving = Enregistrement…
set-saved = Réglages appliqués
set-save-failed = Réglages non appliqués : { $reason }
set-overridden = { $count ->
    [one] Votre choix a remplacé une valeur changée par le moteur pendant l’édition : { $fields }
   *[other] Vos choix ont remplacé des valeurs changées par le moteur pendant l’édition : { $fields }
}
set-ovr-ext = extension .{ $ext }
set-ovr-indicators = indicateurs contrôlés
set-unapplied = Modifications faites pendant l’enregistrement non appliquées
set-invalid = Corriger les champs signalés avant d’appliquer
set-clamped-title = Valeurs ramenées par le moteur
set-sec-network = Réseau
set-sec-network-desc = Accès HTTP et HTTPS aux playlists et aux segments. Aucune requête ne fige l’interface : chaque attente est visible et annulable.
set-sec-workspace = Espace de travail
set-sec-workspace-desc = Dossier des bases des contenus ouverts et du cache des segments téléchargés ou reconstitués.
set-sec-ott = OTT
set-sec-ott-desc = Sources HLS et DASH : reconstitution des segments d’un direct et contrôle de l’alignement des segments entre variantes.
set-sec-mp4 = MP4
set-sec-mp4-desc = Fichiers MP4, MOV et fMP4 : comparaison de ce que le fichier déclare avec ce que son flux mesure.
set-net-grp-timeouts = Délais et reprises
set-net-connect = Délai de connexion
set-net-connect-tip = Temps maximal pour établir la connexion TCP et TLS, de { $min } à { $max } ms
set-net-read = Délai de lecture
set-net-read-tip = Temps maximal de chaque lecture sans données reçues, de { $min } à { $max } ms
set-net-retries = Reprises en cas d’échec
set-net-retries-tip = Nouvelles tentatives sur erreur réseau ou HTTP 5xx, de 0 à { $max }
set-net-grp-certs = Certificats
set-net-ca = Fichier de CA ou certificat
set-net-ca-tip = Fichier PEM ajouté aux autorités du système (CA d’un laboratoire, certificat auto-signé) ; vide : autorités du système seulement. Flèches : dossiers et fichiers proposés
set-net-ca-placeholder = Autorités du système seulement
set-net-ca-suggestions = Dossiers et fichiers proposés
set-net-insecure = Ignorer les erreurs de certificat
set-net-insecure-tip = Désactivé par défaut. À réserver à un serveur de test : la connexion n’est plus authentifiée.
set-net-insecure-warn = La connexion HTTPS n’est plus vérifiée : un intermédiaire pourrait se faire passer pour le serveur. Préférez déclarer le certificat ci-dessus. Une marque « Certificat ignoré » reste visible dans la barre d’état.
set-net-grp-recent = URL récentes
set-net-forget-credentials = Ne pas mémoriser les identifiants dans les récents
set-net-forget-credentials-tip = Décoché par défaut : une URL ouverte est gardée entière dans les récents, identifiants (utilisateur et mot de passe) et chaîne de requête compris, et se rouvre sans ressaisie. Coché : utilisateur et mot de passe sont retirés des récents et des segments d’initialisation mémorisés pour les fragments, ceux déjà gardés compris ; la chaîne de requête est gardée. Préférence de cette interface
set-net-note = S’applique à la prochaine ouverture d’une URL ; le contenu ouvert n’est pas relu.
set-ws-grp-folder = Dossier
set-ws-max = Taille maximale
set-ws-max-tip = Bases et cache des segments, de { $min } à { $max } Mio ; au-delà, l’indexation s’arrête et les résultats restent partiels. Appliquée aussitôt
set-ws-max-hint = soit { $size }
set-ws-used = Place occupée
set-ws-used-of = { $used } sur { $max }
set-ws-free = { $free } libres sur le disque
set-ws-used-loading = Lecture de la place occupée…
set-ws-used-failed = Place occupée indisponible : { $reason }
set-ws-grp-cleanup = Nettoyage
set-ws-empty = Vider l’espace de travail…
set-ws-empty-tip = Supprime les bases et le cache des segments ; une confirmation est demandée
set-ws-empty-busy = Indisponible : un contenu est ouvert. Fermez-le d’abord.
set-ws-empty-confirm = Supprimer { $size } de bases et de segments ? Cette action est définitive.
set-ws-empty-confirm-label = Confirmer le vidage de l’espace de travail
set-ws-empty-yes = Vider
set-ws-empty-yes-tip = Supprimer maintenant les bases et le cache des segments
set-ws-empty-no-tip = Garder l’espace de travail tel quel (Échap)
set-ws-emptying = Vidage…
set-ws-emptied = { $count ->
    [0] Espace de travail vidé : aucun fichier à supprimer
    [one] Espace de travail vidé : { $count } fichier supprimé, { $size } libérés
   *[other] Espace de travail vidé : { $count } fichiers supprimés, { $size } libérés
}
set-ws-empty-failed = Espace de travail non vidé : { $reason }
set-ott-grp-recon = Reconstitution
set-ott-recon = Reconstituer les segments non listés d’un direct
set-ott-recon-tip = Sonde le serveur pour retrouver les segments sortis de la fenêtre de la playlist ; ils sont marqués « R ». Pris en compte à la prochaine ouverture
set-ott-grp-align = Alignement des segments entre variantes
set-ott-tolerance = Tolérance de l’alignement des segments
set-ott-tolerance-tip = Écart admis entre les débuts de segment de chaque variante et ceux de la variante de base, de 0 à { $max } ms ; 0 : automatique
set-ott-tolerance-note = 0 : automatique (moitié de la durée d’une image). Compare les variantes d’une playlist entre elles ; sans rapport avec l’alignement des pistes d’un programme sur une image (vue Vidéo).
set-unit-mib = Mio
set-unit-pct = %
set-mp4-grp-rates = Débits déclarés
set-mp4-bitrate-tol = Tolérance des débits déclarés
set-mp4-bitrate-tol-tip = Écart admis entre les débits que déclarent btrt et esds et ceux mesurés sur les échantillons, de { $min } à { $max } %
set-mp4-bitrate-tol-note = Débit moyen signalé s’il s’écarte du débit mesuré de plus de cette part ; débit max signalé si le max mesuré sur une seconde le dépasse de plus de cette part (sauf si le max déclaré égale la moyenne déclarée, comme le fait FFmpeg : il n’est alors pas comparé). Pris en compte à la prochaine ouverture d’un fichier.

## Ouvrir une URL (OpenUrlDialog.dc.html, UI.URL.01)
menu-file-open-url = Ouvrir une URL…
menu-file-open-url-tip = Ouvrir une playlist HLS, un manifeste DASH ou un fichier par HTTP ou HTTPS
open-url-title = Ouvrir une URL
open-url-field = URL d’une playlist HLS, d’un manifeste DASH, d’un segment ou d’un fichier
open-url-err-empty = Saisissez une URL
open-url-err-scheme = Seuls http:// et https:// sont acceptés
open-url-err-syntax = URL mal formée : schéma, « :// », hôte et aucun espace (encodez-le en %20)
open-url-ok-m3u8 = URL valide · playlist HLS (.m3u8)
open-url-ok-mpd = URL valide · manifeste DASH (.mpd)
open-url-ok-other = URL valide · le type sera détecté à la lecture
open-url-recent = URL récentes
open-url-recent-tip = Choisir cette URL, mémorisée telle que saisie, identifiants compris
open-url-recent-bare-tip = Choisir cette URL ; ses identifiants ne sont pas mémorisés (réglage)
open-url-recent-cert = certificat ignoré
open-url-recent-cert-tip = Dernière ouverture avec « Ignorer les erreurs de certificat »
open-url-hint = Entrée : ouvrir · ↓ : URL récentes
open-url-close = Fermer
open-url-close-tip = Fermer (Échap)
open-url-cancel-tip = Échap
open-url-open = Ouvrir
open-url-open-tip = Ouvrir l’URL (Entrée)
welcome-open-url = Ouvrir une URL…
welcome-open-url-tip = Ouvrir une playlist HLS, un manifeste DASH ou un fichier par HTTP ou HTTPS
recent-info-url = URL : état non vérifié avant l’ouverture ; mémorisée telle que saisie, identifiants compris
recent-info-url-bare = URL : état non vérifié avant l’ouverture ; ses identifiants ne sont pas mémorisés (réglage)
err-net-unreachable = Serveur injoignable : { $url }.
err-net-timeout = Délai dépassé : le serveur ne répond plus ({ $url }).
err-net-status = Le serveur a refusé la requête : statut HTTP { $status } ({ $url }).
err-net-certificate = Certificat refusé : la connexion sécurisée n’a pas pu être vérifiée ({ $url }).
err-net-protocol = Réponse du serveur invalide ou interrompue ({ $url }).
err-net-too-large = Ressource trop grande pour être lue d’un bloc : le serveur ne permet pas la lecture partielle (Range). Téléchargez le fichier, puis ouvrez-le en local ({ $url }).
err-net-cancelled = Requête annulée ({ $url }).
err-net-refused = Ressource refusée : une playlist lue sur le réseau ne peut désigner qu’une ressource HTTP ou HTTPS ({ $url }).
err-net-not-copied = Pas dans la copie locale : { $url }. Rien n’a été demandé au serveur.
err-net-not-copied-pending = Pas encore reçu, la copie locale a été interrompue : { $url }. Rien n’a été demandé au serveur.
err-net-not-copied-not-media = Pas dans la copie locale, le serveur a donné un manifeste à la place d’un média : { $url }.
err-net-not-copied-unreadable = Pas dans la copie locale, la playlist reçue est illisible : { $url }.
err-net-not-copied-place = Pas dans la copie locale, son fichier n’a pas pu être écrit : { $url }.
err-net-not-copied-uncopiable = Pas dans la copie locale, sa Representation ne peut pas être copiée : { $url }.
err-net-copy-altered = Copie locale modifiée : le fichier de { $url } manque, est illisible ou a changé. Relancez la même copie pour la réparer.

## Onglets Segments et Variantes (UI.SEG.TAB.01)

tab-segments = Segments
tab-segments-tip = Table des segments de la variante analysée : origine, durée, messages, événements
tab-segments-fmp4-tip = Table des fragments du fichier : début, durée, taille, messages, événements
tab-variants = Variantes
tab-variants-tip = Synthèse des variantes et rendus du manifeste, avec leur alignement
seg-sub-label = Sous-vues de Segments
seg-sub-segments = Segments
seg-sub-segments-tip = Table des segments de la variante analysée
seg-sub-segments-fmp4-tip = Table des fragments du fichier (moof et mdat)
seg-sub-events = Événements
seg-sub-events-tip = Liste complète des événements de la variante : SCTE-35, ID3, EXT-X-DATERANGE
seg-sub-alignment = Alignement des segments
seg-sub-alignment-tip = Limites de segments de chaque variante, alignées sur la variante de base, avec les décalages
seg-table = Table des segments de la variante
seg-table-tip = Flèches pour parcourir, clic pour le détail du segment, Entrée ou double-clic pour aller à sa 1re image
seg-col-n = N°
seg-col-n-tip = Rang dans la variante
seg-col-seq = Séquence
seg-col-seq-tip = Numéro de séquence média (RFC 8216 §4.3.3.2)
seg-col-origin = Origine
seg-col-origin-tip = Listé : dans le manifeste ; reconstitué : trouvé sur le serveur
seg-col-uri = URI
seg-col-uri-tip = Nom de fichier ; URI entière en infobulle
seg-col-start = Début
seg-col-start-tip = Début dans la variante
seg-col-duration = Durée
seg-col-duration-tip = EXTINF déclarée, ou « ≈ » mesurée sur les PTS
seg-col-size = Taille
seg-col-size-tip = Taille du segment, une fois connue
seg-col-state = État
seg-col-state-tip = LED agrégée et nombre d’erreurs ● et d’avertissements ▲
seg-col-events = Événements
seg-col-events-tip = Nombre d’événements du segment (octets et manifeste)
seg-origin-listed = listé
seg-origin-reconstructed = reconstitué
seg-state-unread = non lu
seg-state-cached = en cache
seg-state-read = lu
seg-state-missing = absent ({ $reason })
seg-error-timeout = délai dépassé
seg-error-unreachable = serveur injoignable
seg-error-certificate = certificat refusé
seg-error-protocol = erreur de protocole
seg-error-too-large = trop volumineux
seg-error-cancelled = annulé
seg-error-refused = refusé
seg-error-not-copied = pas dans la copie locale
seg-error-not-copied-pending = pas encore reçu, copie interrompue
seg-error-not-copied-not-media = pas copié : manifeste reçu à la place d’un média
seg-error-not-copied-unreadable = pas copié : playlist reçue illisible
seg-error-not-copied-place = pas copié : fichier impossible à écrire
seg-error-not-copied-uncopiable = pas copié : Representation impossible à copier
seg-error-copy-altered = fichier de la copie manquant, illisible ou changé
seg-error-gap = déclaré par EXT-X-GAP
seg-row-tip = { $uri } — { $state } — double-clic ou Entrée : 1re image
seg-none = Aucun segment
seg-total = { $n ->
    [one] { $count } segment
   *[other] { $count } segments
}
seg-legend = Origine
seg-legend-missing = absent
seg-no-frame = Aucune image indexée dans ce segment pour l’instant
seg-go-failed = Image inaccessible : { $reason }
seg-detail-label = Détail du segment
seg-detail-none = Choisissez un segment pour voir ses paquets marquants et ses événements
seg-detail-none-boxes = Choisissez un fragment pour voir ses boîtes et ses événements
seg-detail-title = Segment { $seq }
seg-detail-go = Aller à la 1re image
seg-detail-go-tip = Aller à la première image du segment (Entrée ou double-clic dans la table)
seg-detail-copy = Copier l’URL
seg-detail-copy-tip = Copier l’URL entière du segment, identifiants compris
seg-detail-copied = URL copiée
seg-detail-copy-failed = Copie impossible
seg-detail-packets = Paquets marquants
seg-detail-no-packets = Aucun paquet marquant relevé
seg-detail-col-packet = Paquet
seg-detail-col-offset = Octet
seg-detail-col-pid = PID
seg-detail-col-table = Type
seg-detail-col-version = Version
seg-detail-events = Événements du segment
seg-detail-no-events = Aucun événement dans ce segment
seg-event-source-manifest = manifeste
seg-event-line = ligne { $line }
seg-event-source-segment = segment · PID { $pid }
seg-event-source-emsg = segment · emsg
seg-event-source-track = segment · piste { $track }
seg-event-source-fragment-emsg = fragment · emsg
seg-event-source-fragment-track = fragment · piste { $track }
seg-event-unplaced = non placé

ev-title = Événements
ev-hint = Double-clic ou Entrée : aller à l’image
ev-table = Événements de la variante
ev-table-tip = Flèches pour parcourir, Entrée ou double-clic pour aller à l’image de l’événement
ev-col-type = Type
ev-col-type-tip = Genre de l’événement
ev-col-origin = Origine
ev-col-origin-tip = Manifeste : balise de la playlist ; segment : donnée dans le segment
ev-col-time = Instant
ev-col-time-tip = Instant dans la variante, ou « non placé »
ev-col-segment = Segment
ev-col-segment-tip = Rang du segment qui porte l’événement
ev-col-frame = Image
ev-col-frame-tip = Image (ordre de décodage) qui commence au plus tard à l’octet de l’événement
ev-col-scheme = Schéma
ev-col-scheme-tip = Schéma ou classe de l’événement
ev-col-id = Identifiant
ev-col-id-tip = Identifiant de l’événement
ev-col-duration = Durée
ev-col-duration-tip = Durée annoncée par l’événement
ev-col-data = Données
ev-col-data-tip = Charge utile en hexadécimal (entière sous la liste)
ev-none = Aucun événement
ev-row-tip = { $kind } · { $time } — double-clic ou Entrée : aller à l’image
ev-total = { $n ->
    [one] { $count } événement
   *[other] { $count } événements
}
ev-data-label = Données de l’événement
ev-data-none = Choisissez un événement pour voir ses données en hexadécimal
ev-data-title = { $kind } n° { $seq }, données en hexadécimal

al-title = Alignement des segments
al-toolbar = Réglages de la comparaison
al-base = Variante de base :
al-base-tip = Variante dont les débuts de segment servent de référence (la 1re variante vidéo analysable)
al-base-mark = base
al-tolerance = Tolérance :
al-tolerance-tip = Écart toléré entre débuts de segment (Réglages › OTT)
al-tolerance-auto = automatique (demi-durée d’image)
al-window = Séquences :
al-out-count = { $n ->
    [0] aucun décalage hors tolérance
    [one] { $count } décalage hors tolérance
   *[other] { $count } décalages hors tolérance
}
al-prev = Séquences précédentes
al-next = Séquences suivantes
al-range = { $first }–{ $last } sur { $total }
al-none = Aucune séquence mesurée pour l’instant
al-shared = même playlist : { $variants }
al-aligned = aligné
al-unreachable = playlist injoignable
al-unmeasured = pas encore mesurée
al-cell-tip = Séquence { $seq }, { $variant } : début { $start }, écart { $offset }
al-cell-out-tip = Séquence { $seq }, { $variant } : { $offset } par rapport à la variante de base ({ $base }), hors de la tolérance ({ $tolerance })
al-cell-none-tip = Séquence { $seq }, { $variant } : début non mesuré
al-legend-boundary = début de segment
al-legend-out = décalage hors tolérance
al-legend-reconstructed = hors de la fenêtre listée

vs-title = Synthèse des variantes et rendus
vs-tolerance = Tolérance d’alignement :
vs-counts = { $variants ->
    [one] 1 variante
   *[other] { $variants } variantes
} · { $renditions ->
    [0] aucun rendu
    [one] 1 rendu
   *[other] { $renditions } rendus
}{ $unreachable ->
    [0] {""}
    [one] {" · 1 injoignable"}
   *[other] {" · "}{ $unreachable } injoignables
}
vs-col-state = État
vs-col-name = Variante / rendu
vs-col-rate = Débit
vs-col-resolution = Résolution
vs-col-codecs = Codecs
vs-col-segments = Segments
vs-col-align = Alignement des segments
vs-col-align-tip = Débuts de segment comparés à la variante de base ; le détail est dans Segments › Alignement des segments
vs-col-encryption = Chiffrement
vs-col-action = Action
vs-segments = { $n ->
    [one] { $count } segment · { $duration }
   *[other] { $count } segments · { $duration }
}
vs-unreachable = injoignable ({ $reason })
vs-align-base = base
vs-align-base-tip = Variante de base de l’alignement des segments
vs-align-ok = aligné
vs-align-ok-tip = { $variant } : débuts de segment dans la tolérance
vs-align-out-tip = { $variant } : { $n ->
    [one] 1 segment hors tolérance
   *[other] { $n } segments hors tolérance
}, pire écart { $offset } (séquence { $seq })
vs-align-none = non mesuré
vs-encrypted = chiffré
vs-clear = aucun
vs-analyze = Analyser
vs-analyze-tip = Analyser cette variante : vignettes, vues et rapport (double-clic sur la ligne)
vs-analyzed = Analysée
vs-analyze-failed = Analyse refusée : { $reason }
vs-m9 = Avec M9
vs-m9-tip = L’analyse audio arrive avec M9
vs-foot = Double-clic sur une ligne ou « Analyser » : analyser la variante. Les segments du serveur ne sont reconstitués qu’à l’analyse (Réglages › OTT).
vs-align-out = { $count } hors tolérance
vs-align-out-far-tip = { $variant } : { $n ->
    [one] 1 segment hors tolérance
   *[other] { $n } segments hors tolérance
}, au-delà des séquences de la frise (détail dans Segments › Alignement des segments)
vs-align-window = Frise : séquences { $first }–{ $last } sur { $total }
al-out-count-page = { $n ->
    [0] aucun décalage hors tolérance sur cette page
    [one] { $count } décalage hors tolérance sur cette page
   *[other] { $count } décalages hors tolérance sur cette page
}
al-out-elsewhere = { $n ->
    [one] { $count } hors tolérance, sur une autre page
   *[other] { $count } hors tolérance, sur d’autres pages
}

## Onglet Manifeste (UI.MANIFEST.01, HLS.RECON.07, RPT.POS.01)

tab-manifest = Manifeste
tab-manifest-tip = Texte du manifeste avec les messages en marge et les segments reconstitués
manifest-toolbar = Outils de la vue Manifeste
manifest-playlist = Playlist affichée
manifest-playlist-tip = Playlist maître, variante ou rendu ; le choix suit aussi la sélection dans l’arbre (flèches pour changer)
manifest-playlist-item-tip = Afficher la playlist { $playlist }
manifest-pl-master = Maître
manifest-pl-rendition = Rendu { $number }
manifest-show-reconstructed = Afficher les lignes reconstituées
manifest-show-reconstructed-tip = Insère à leur place les segments trouvés sur le serveur, en lignes synthétiques non numérotées. Décoché : texte d’origine exact.
manifest-readonly = Texte d’origine · lecture seule
manifest-readonly-tip = Le texte reçu du serveur n’est jamais modifié, identifiants des URL compris ; les lignes ajoutées par l’analyse sont marquées et non numérotées
manifest-lines = { $n ->
    [one] { $count } ligne
   *[other] { $count } lignes
}
manifest-copy = Copier
manifest-copy-tip = Copier le texte d'origine, identifiants des URL compris, sans les lignes reconstituées ; fins de ligne normalisées (LF)
manifest-copied = Texte copié
manifest-copy-failed = Copie impossible
manifest-count-errors = { $n ->
    [0] aucune erreur
    [one] { $count } erreur
   *[other] { $count } erreurs
} sur les lignes de cette playlist
manifest-count-warnings = { $n ->
    [0] aucun avertissement
    [one] { $count } avertissement
   *[other] { $count } avertissements
} sur les lignes de cette playlist
manifest-count-infos = { $n ->
    [0] aucune information
    [one] { $count } information
   *[other] { $count } informations
} sur les lignes de cette playlist
manifest-text = Texte de la playlist { $playlist }
manifest-text-tip = Flèches, Page préc./suiv., Début et Fin pour parcourir ; Entrée sur une ligne à messages : les voir dans le rapport ; ← et → sur une ligne : la faire défiler (lignes longues) ; Entrée, ← ou → sur un bloc reconstitué : le déplier ou le replier
manifest-reconstructed-mark = reconstitué
manifest-reconstructed-tip = Ligne synthétique : segment trouvé sur le serveur, absent de la playlist (non numérotée)
manifest-block = { $n ->
    [one] { $count } segment reconstitué
   *[other] { $count } segments reconstitués
}
manifest-margin-tip = Ligne { $line } : { $errors ->
    [0] aucune erreur
    [one] 1 erreur
   *[other] { $errors } erreurs
}, { $warnings ->
    [0] aucun avertissement
    [one] 1 avertissement
   *[other] { $warnings } avertissements
}, { $infos ->
    [0] aucune information
    [one] 1 information
   *[other] { $infos } informations
}. Occurrences en sourdine comprises. Clic : filtrer le rapport sur cette ligne
manifest-legend-line = n° de ligne du fichier
manifest-legend-margin = messages du rapport sur la ligne (clic : filtrer le rapport sur la ligne)
report-line-filter = ligne { $line } de { $playlist }
report-line-filter-tip = Rapport limité aux messages de cette ligne du manifeste. Clic, Entrée ou Suppr : retirer ce filtre
report-line-filter-remove = Retirer le filtre « { $filter } »
report-pos-manifest = { $playlist } · ligne { $line }
report-pos-manifest-tip = Ouvrir la vue Manifeste sur cette ligne
report-reconstructed = reconstitué
report-reconstructed-tip = Concerne un segment reconstitué (hors du manifeste)

## Champs des boîtes MP4 (clés de ma_bmff::FIELD_KEYS, Tâche 6b)
box-field-acmod = Mode de codage audio (acmod)
box-field-algorithm-id = Algorithme de chiffrement
box-field-alternate-group = Groupe d'alternatives
box-field-assignment-type = Type d'affectation
box-field-atleast-one-flag = Au moins un événement
box-field-audio-object-type = Type d'objet audio
box-field-aux-info-type = Type d'information auxiliaire
box-field-aux-info-type-parameter = Paramètre du type d'information auxiliaire
box-field-avc-level-indication = Niveau AVC
box-field-avc-profile-indication = Profil AVC
box-field-avg-bitrate = Débit moyen
box-field-avg-pdu-size = Taille moyenne de PDU
box-field-balance = Balance (8.8)
box-field-base-data-offset = Offset de base des données
box-field-base-media-decode-time = Temps de décodage de base
box-field-bit-depth = Profondeur de bits
box-field-bit-rate-code = Code de débit
box-field-bl-present-flag = Couche de base présente
box-field-brand = Marque
box-field-bsid = Identifiant de flux (bsid)
box-field-bsmod = Mode de service (bsmod)
box-field-buffer-size-db = Taille du tampon de décodage
box-field-bytes-per-frame = Octets par trame
box-field-channel-configuration = Configuration des voies
box-field-channel-count = Nombre de voies
box-field-channel-mapping-family = Famille d'affectation des voies
box-field-chroma-sample-position = Position des échantillons de chrominance
box-field-chroma-subsampling = Sous-échantillonnage de la chrominance
box-field-chroma-subsampling-x = Sous-échantillonnage horizontal de la chrominance
box-field-chroma-subsampling-y = Sous-échantillonnage vertical de la chrominance
box-field-chunk-offset = Offset du morceau
box-field-clean-aperture-height-d = Hauteur de l'ouverture nette (dénominateur)
box-field-clean-aperture-height-n = Hauteur de l'ouverture nette (numérateur)
box-field-clean-aperture-width-d = Largeur de l'ouverture nette (dénominateur)
box-field-clean-aperture-width-n = Largeur de l'ouverture nette (numérateur)
box-field-codec-initialization-data = Données d'initialisation du codec
box-field-codec-initialization-data-size = Taille des données d'initialisation du codec
box-field-colour-primaries = Primaires de couleur
box-field-colour-type = Type de couleur
box-field-composition-end-time = Fin de composition
box-field-composition-start-time = Début de composition
box-field-composition-to-dts-shift = Décalage composition vers DTS
box-field-compressor-name = Nom du compresseur
box-field-config-obus = OBU de configuration
box-field-configuration-version = Version de la configuration
box-field-constant-iv = IV constant
box-field-creation-time = Date de création
box-field-crypt-byte-block = Blocs chiffrés du motif
box-field-data = Données
box-field-data-format = Format d'origine
box-field-data-offset = Offset des données
box-field-data-reference-index = Index de référence de données
box-field-data-size = Taille des données
box-field-data-type = Type de données
box-field-default-algorithm-id = Algorithme de chiffrement par défaut
box-field-default-constant-iv = IV constant par défaut
box-field-default-constant-iv-size = Taille de l'IV constant par défaut
box-field-default-crypt-byte-block = Blocs chiffrés du motif par défaut
box-field-default-group-description-index = Index de description de groupe par défaut
box-field-default-is-protected = Protégé par défaut
box-field-default-iv-size = Taille d'IV par défaut
box-field-default-kid = KID par défaut
box-field-default-length = Longueur par défaut
box-field-default-per-sample-iv-size = Taille d'IV par échantillon par défaut
box-field-default-sample-description-index = Index de description d'échantillon par défaut
box-field-default-sample-duration = Durée d'échantillon par défaut
box-field-default-sample-flags = Drapeaux d'échantillon par défaut
box-field-default-sample-info-size = Taille d'information d'échantillon par défaut
box-field-default-sample-size = Taille d'échantillon par défaut
box-field-default-skip-byte-block = Blocs en clair du motif par défaut
box-field-dependent-flag = Dépendant
box-field-depth = Profondeur de couleur
box-field-description-length = Longueur de la description
box-field-detail = Ordre des trames
box-field-display-primaries-x-0 = Primaire 0, x
box-field-display-primaries-x-1 = Primaire 1, x
box-field-display-primaries-x-2 = Primaire 2, x
box-field-display-primaries-y-0 = Primaire 0, y
box-field-display-primaries-y-1 = Primaire 1, y
box-field-display-primaries-y-2 = Primaire 2, y
box-field-duration = Durée
box-field-dv-bl-signal-compatibility-id = Compatibilité du signal de la couche de base
box-field-dv-level = Niveau Dolby Vision
box-field-dv-md-compression = Compression des métadonnées Dolby Vision
box-field-dv-profile = Profil Dolby Vision
box-field-dv-version-major = Version majeure Dolby Vision
box-field-dv-version-minor = Version mineure Dolby Vision
box-field-earliest-presentation-time = Premier instant de présentation
box-field-el-present-flag = Couche d'amélioration présente
box-field-entry = Entrée
box-field-entry-count = Nombre d'entrées
box-field-entry-size = Taille
box-field-entry-version = Version de la description
box-field-event-duration = Durée de l'événement
box-field-extended-language = Langue étendue
box-field-field-size = Taille du champ (bits)
box-field-fields = Trames par image
box-field-first-chunk = Premier morceau
box-field-first-offset = Premier offset
box-field-first-sample-flags = Drapeaux du premier échantillon
box-field-fragment-absolute-time = Instant absolu du fragment
box-field-fragment-count = Nombre de fragments
box-field-fragment-duration = Durée du fragment
box-field-frame-count = Images par échantillon
box-field-frame-duration = Durée d'une image
box-field-fscod = Code de fréquence (fscod)
box-field-full-range-flag = Plage complète
box-field-general-level-idc = Niveau
box-field-general-profile-idc = Profil
box-field-general-profile-space = Espace de profil
box-field-general-tier-flag = Palier haut
box-field-graphics-mode = Mode graphique
box-field-greatest-decode-to-display-delta = Plus grand écart décodage-affichage
box-field-group-description-index = Index de description de groupe
box-field-grouping-type = Type de groupement
box-field-grouping-type-parameter = Paramètre du type de groupement
box-field-h-spacing = Espacement horizontal
box-field-handler-type = Type de gestionnaire
box-field-height = Hauteur
box-field-height-fraction = Hauteur, partie fractionnaire (1/65536)
box-field-high-bitdepth = Haute profondeur de bits
box-field-horiz-off-d = Décalage horizontal (dénominateur)
box-field-horiz-off-n = Décalage horizontal (numérateur)
box-field-horiz-resolution = Résolution horizontale (16.16)
box-field-icc-profile = Profil ICC
box-field-id = Identifiant
box-field-initial-presentation-delay-minus-one = Délai initial de présentation moins un
box-field-initial-presentation-delay-present = Délai initial de présentation présent
box-field-input-sample-rate = Fréquence d'entrée
box-field-is-leading = Échantillon de tête
box-field-is-protected = Protégé
box-field-iv = Vecteur d'initialisation
box-field-iv-size = Taille d'IV
box-field-iv-size-inferred = Taille d'IV déduite
box-field-iv-size-override = Taille d'IV propre à la boîte
box-field-iv-size-undecidable = Taille d'IV indécidable
box-field-kid = Identifiant de clé (KID)
box-field-kid-count = Nombre de KID
box-field-language = Langue
box-field-language-code = Code de langue
box-field-layer = Couche
box-field-least-decode-to-display-delta = Plus petit écart décodage-affichage
box-field-length = Longueur
box-field-length-size = Taille des longueurs de NAL
box-field-length-size-of-sample-num = Taille du numéro d'échantillon
box-field-length-size-of-traf-num = Taille du numéro de traf
box-field-length-size-of-trun-num = Taille du numéro de trun
box-field-level = Niveau
box-field-level-count = Nombre de niveaux
box-field-level-independently-decodable = Niveau décodable seul
box-field-lfeon = Voie de basses fréquences
box-field-locale = Paramètres régionaux
box-field-location = Emplacement
box-field-major-brand = Marque principale
box-field-marker = Marqueur
box-field-matrix-a = Matrice a (16.16)
box-field-matrix-b = Matrice b (16.16)
box-field-matrix-c = Matrice c (16.16)
box-field-matrix-coefficients = Coefficients de matrice
box-field-matrix-d = Matrice d (16.16)
box-field-matrix-u = Matrice u (2.30)
box-field-matrix-v = Matrice v (2.30)
box-field-matrix-w = Matrice w (2.30)
box-field-matrix-x = Matrice x (16.16)
box-field-matrix-y = Matrice y (16.16)
box-field-max-bitrate = Débit maximal
box-field-max-content-light-level = Luminance maximale du contenu
box-field-max-display-mastering-luminance = Luminance maximale de l'écran de mastering
box-field-max-pdu-size = Taille maximale de PDU
box-field-max-pic-average-light-level = Luminance moyenne maximale d'image
box-field-mean = Espace de noms
box-field-media-rate = Vitesse (16.16)
box-field-media-time = Instant dans le média
box-field-message-data = Données du message
box-field-min-display-mastering-luminance = Luminance minimale de l'écran de mastering
box-field-minor-version = Version mineure
box-field-modification-time = Date de modification
box-field-monochrome = Monochrome
box-field-moof-offset = Offset du moof
box-field-nal-unit = Unité NAL
box-field-nal-unit-type = Type d'unité NAL
box-field-name = Nom
box-field-namespace = Espace de noms
box-field-next-track-id = Numéro de piste suivant
box-field-notice = Mention
box-field-ntp-timestamp = Horodatage NTP
box-field-num-leading-samples = Échantillons de tête
box-field-num-leading-samples-known = Échantillons de tête connus
box-field-number-of-entry = Nombre d'entrées
box-field-number-of-frames = Images par seconde (arrondi)
box-field-number-of-schemes = Nombre de schémas
box-field-object-type-indication = Type d'objet
box-field-offset = Offset
box-field-opcolor-blue = Couleur d'opération, bleu
box-field-opcolor-green = Couleur d'opération, vert
box-field-opcolor-red = Couleur d'opération, rouge
box-field-other-schemes-flag = Autres schémas possibles
box-field-output-channel-count = Voies de sortie
box-field-output-gain = Gain de sortie (Q7.8 dB)
box-field-padding-flag = Bourrage
box-field-per-sample-iv-size = Taille d'IV par échantillon
box-field-pre-defined = Type de composant
box-field-pre-skip = Échantillons à sauter au début
box-field-presentation-time = Instant de présentation
box-field-presentation-time-delta = Écart d'instant de présentation
box-field-profile = Profil
box-field-profile-compatibility = Compatibilité de profil
box-field-range-count = Nombre de plages
box-field-ranges = Plages (niveau:taille)
box-field-rate = Vitesse (16.16)
box-field-reference-count = Nombre de références
box-field-reference-id = Identifiant de référence
box-field-reference-track-id = Piste de référence
box-field-reference-type = Référence vers un sidx
box-field-referenced-size = Taille référencée
box-field-roll-distance = Distance de recouvrement
box-field-rpu-present-flag = RPU présente
box-field-sample-composition-time-offset = Décalage de composition
box-field-sample-count = Nombre d'échantillons
box-field-sample-delta = Durée d'échantillon
box-field-sample-depends-on = Dépend d'autres échantillons
box-field-sample-description-index = Index de description d'échantillon
box-field-sample-duration = Durée
box-field-sample-flags = Drapeaux
box-field-sample-has-redundancy = Codage redondant
box-field-sample-info-size = Taille d'information d'échantillon
box-field-sample-is-depended-on = Référencé par d'autres échantillons
box-field-sample-number = Numéro d'échantillon
box-field-sample-offset = Décalage de composition
box-field-sample-rate = Fréquence d'échantillonnage
box-field-sample-size = Taille d'échantillon
box-field-samples-per-chunk = Échantillons par morceau
box-field-sampling-frequency = Fréquence d'échantillonnage
box-field-sap-delta-time = Écart du SAP
box-field-sap-type = Type de SAP
box-field-scheme-id-uri = URI du schéma
box-field-scheme-type = Type de schéma
box-field-scheme-uri = URI du schéma
box-field-scheme-version = Version du schéma
box-field-segment-duration = Durée du segment
box-field-seq-level-idx-0 = Niveau de la séquence
box-field-seq-profile = Profil de la séquence
box-field-seq-tier-0 = Palier de la séquence
box-field-sequence-number = Numéro de séquence
box-field-set = Jeu de paramètres
box-field-size = Taille
box-field-skip-byte-block = Blocs en clair du motif
box-field-starts-with-sap = Commence par un SAP
box-field-sub-track-id = Sous-piste
box-field-subsample-count = Nombre de sous-échantillons
box-field-subsamples = Sous-échantillons
box-field-subsegment-count = Nombre de sous-segments
box-field-subsegment-duration = Durée du sous-segment
box-field-system-id = Système de protection
box-field-temporal-layer-id = Couche temporelle
box-field-text = Texte
box-field-time = Instant
box-field-timecode-flags = Drapeaux du code temporel
box-field-timescale = Échelle de temps
box-field-tl-profile-idc = Profil de la couche
box-field-tl-profile-space = Espace de profil de la couche
box-field-tl-tier-flag = Palier haut de la couche
box-field-track-id = Numéro de piste
box-field-traf-number = Numéro de traf
box-field-transfer-characteristics = Caractéristiques de transfert
box-field-trun-number = Numéro de trun
box-field-twelve-bit = Douze bits
box-field-v-spacing = Espacement vertical
box-field-value = Valeur
box-field-version = Version
box-field-vert-off-d = Décalage vertical (dénominateur)
box-field-vert-off-n = Décalage vertical (numérateur)
box-field-vert-resolution = Résolution verticale (16.16)
box-field-video-full-range-flag = Plage complète
box-field-volume = Volume (8.8)
box-field-white-point-x = Point blanc, x
box-field-white-point-y = Point blanc, y
box-field-width = Largeur
box-field-width-fraction = Largeur, partie fractionnaire (1/65536)

## Notes de l'arbre des boîtes MP4 (moteur, Tâche 17)
box-note-brands = marques { $brands }
box-note-track = piste { $id }
box-note-samples = { $count ->
    [one] { $count } échantillon
   *[other] { $count } échantillons
}
box-note-entries = { $count ->
    [one] { $count } entrée
   *[other] { $count } entrées
}
box-note-sequence = séquence { $sequence }
box-note-cut = Lecture de la boîte coupée (fin du fichier ou limite de lecture) : des champs ou des entrées manquent.
box-note-invalid-count = Nombre d'entrées que la taille de la boîte ne peut contenir : la table n'est pas lue.
box-field-tfdt-expected = attendu { $expected } (écart { $delta })
box-field-sequence-previous = précédent { $previous }
box-field-cut = Lecture coupée
box-field-invalid-count = Nombre d'entrées invalide

# Arbre des boîtes, onglet Boîtes, position MP4 du rapport (M8b, Tâche 19, BoxTree.dc.html)
tab-boxes = Boîtes
tab-boxes-tip = Arbre des boîtes ISO BMFF (MP4RA), tables paginées, octets et carte du fichier
stream-head-track = track { $id }
transport-mp4-events = Événements
transport-mp4-events-variant-tip = Événements relevés (emsg, emib) et ceux du manifeste de la variante
report-pos-box = { $path } @ { $offset }
report-pos-box-segment = seg. { $number } + { $offset }
report-pos-box-fragment = fragment { $number } + { $offset }
report-pos-box-tip = Ouvrir la boîte { $path } (offset { $offset })
report-pos-box-segment-tip = Ouvrir la boîte { $path } du segment { $number } (offset { $offset } dans le segment)
report-pos-box-fragment-tip = Ouvrir la boîte { $path } du fragment { $number } (offset { $offset } dans le fragment)
shortcuts-group-boxes = Vue Boîtes
shortcuts-boxes-goto = Aller à un offset ou un instant
shortcuts-boxes-fold = Replier la boîte, ou aller à sa parente
shortcuts-boxes-unfold = Déplier la boîte, ou aller à sa 1re fille
shortcuts-boxes-image = Aller à l’image de la ligne active de la table
key-page-up = Page préc.
key-page-down = Page suiv.
key-enter = Entrée
box-tools = Outils de l’arbre des boîtes
box-search = Rechercher un type de boîte
box-search-ph = type : trun, emsg, stsz…
box-search-tip = Rechercher un type de boîte (4CC) dans tout le fichier. Entrée : suivant, Maj+Entrée : précédent
box-search-prev = Occurrence précédente
box-search-prev-tip = Occurrence précédente
box-search-next = Occurrence suivante
box-search-next-tip = Occurrence suivante
box-only = Seulement les boîtes avec un message
box-only-tip = Ne garder dans l’arbre et la recherche que les boîtes visées par un message du rapport
box-goto = Aller à
box-goto-tip = Aller à un offset (0x… ou décimal) ou, pour un fichier fragmenté, à un instant hh:mm:ss
box-goto-offset-tip = Aller à un offset (0x… ou décimal)
box-goto-ph = 0x… ou hh:mm:ss
box-goto-ph-offset = 0x… ou décimal
box-goto-none = Aucune boîte à cet endroit
box-goto-invalid = Saisir un offset (0x… ou décimal) ou un instant hh:mm:ss
box-goto-invalid-offset = Saisir un offset (0x… ou décimal)
box-goto-time-unfragmented = Un instant ne vaut que pour un fichier fragmenté : saisir un offset (0x… ou décimal)
box-crumb = Chemin de la boîte sélectionnée
box-tree = Boîtes
box-detail = Détail de la boîte
box-none = Sélectionner une boîte pour afficher son détail.
box-col-box = Boîte
box-col-offset = Offset
box-col-offset-tip = Offset du 1er octet de la boîte (en-tête compris)
box-col-size = Taille
box-col-size-tip = Taille de la boîte en octets, en-tête compris
box-size-bytes = { $size } octets
box-lock = Chiffré (pas une erreur)
box-event = Événement
box-more = Lire la suite
box-loading = Lecture…
box-retry = Réessayer
box-legend = États des boîtes
box-legend-decoded = Sans marque : décodée
box-state-recognized = octets
box-state-recognized-head = Reconnue, non décodée
box-state-recognized-tip = Type enregistré (MP4RA), contenu non décodé : octets seulement
box-state-unknown = inconnue
box-state-unknown-head = Inconnue
box-state-unknown-tip = Type absent du registre MP4RA pour ce parent : type, offset et taille seulement
box-state-truncated = tronquée
box-state-truncated-head = Tronquée
box-state-truncated-tip = La boîte annonce plus d’octets que le fichier n’en contient
box-state-overflow = déborde
box-state-overflow-head = Déborde de sa parente
box-state-overflow-tip = La boîte dépasse la fin de sa boîte parente
box-state-invalid = invalide
box-state-invalid-head = Invalide
box-state-invalid-tip = Reste illisible en boîtes : taille annoncée inférieure à l’en-tête, ou en-tête illisible
box-state-limit = limite
box-state-limit-head = Limite de lecture atteinte
box-state-limit-tip = Lecture arrêtée à la limite de profondeur ou de nombre de boîtes
box-state-decoded-head = Décodée
box-state-decoded-tip = Boîte décodée selon sa norme
box-unregistered = non enregistrée
box-message = Voir le message
box-message-tip = Ouvrir le rapport sur le message placé sur cette boîte
box-meta-offset = Offset
box-meta-size = Taille
box-meta-header = En-tête
box-meta-version = version
box-meta-flags = flags
box-meta-large = largesize
box-modes = Présentation du détail
box-mode-fields = Champs
box-mode-fields-tip = Champs décodés, valeur et interprétation
box-mode-table = Table
box-mode-table-tip = Entrées de la table de la boîte, par pages de 200
box-mode-bytes = Octets
box-mode-bytes-tip = Octets de la boîte en hexadécimal, par pages de 4 Kio
box-no-fields = Aucun champ décodé.
box-field-col-name = Champ
box-field-col-value = Valeur
box-field-col-note = Interprétation
box-pager = Pagination de la table
box-page-prev = Page précédente
box-page-prev-tip = Page précédente
box-page-next = Page suivante
box-page-next-tip = Page suivante
box-table-range = entrées { $first } – { $last } sur { $total }
box-jump = Aller à l’entrée
box-table-entry = N°
box-table-image = Image
box-table-image-tip = Aller à cette image
box-bytes-pager = Pagination des octets
box-bytes-prev = Octets précédents
box-bytes-next = Octets suivants
box-bytes-page = Page { $page } sur { $pages }
box-bytes-per-page = 4 Kio par page
box-bytes-title = Octets de la boîte
box-bytes-summary = à partir de { $first } · en-tête de { $header } octets surligné
box-bytes-legend = Adresses : offsets dans le fichier ou le segment
box-g4 = Liste d’édition
box-g4-sub = elst · temps du média → temps de présentation
box-g4-span = { $from } → { $to }
box-g4-media = Temps du média (mdhd, { $timescale })
box-g4-media-plain = Temps du média
box-g4-pres = Temps de présentation (film)
box-g4-skip = media_time { $time } : { $n ->
    [one] { $count } image décodée, non présentée
   *[other] { $count } images décodées, non présentées
}
box-g4-skip-time = media_time { $time } : { $ms } ms non présentées
box-g4-alt = Le média commence { $ms } ms avant la présentation : { $n ->
    [one] la première image est décodée mais pas montrée.
   *[other] les { $count } premières images sont décodées mais pas montrées.
}
box-g4-alt-plain = Liste d’édition : { $n ->
    [one] { $count } entrée
   *[other] { $count } entrées
}
box-group-time = { $from } – { $to } · fragments { $first } – { $last }
box-group-count = fragments { $first } – { $last }
box-group-tip = Groupe de fragments : ses boîtes sont lues à l’ouverture
box-group-fragments = { $count ->
    [one] { $n } fragment
   *[other] { $n } fragments
}

## Carte des octets (G1) et entrelacement des pistes (G2) de l’onglet Boîtes (M8b)
boxmap-title = Carte des octets
boxmap-fold = Replier la carte
boxmap-unfold = Déplier la carte
boxmap-fold-tip = Replier ou déplier la carte (le choix est retenu)
boxmap-file = { $name } · { $size }
boxmap-scale = mdat à échelle compressée
boxmap-scale-tip = Le mdat occupe une largeur fixe, sinon il écraserait le reste ; les petites boîtes ont une largeur minimale. Les offsets restent exacts.
boxmap-fam-tip = Famille de boîte : couleur commune à l’arbre et à la carte
boxmap-fam-file = Fichier
boxmap-fam-meta = Film, métadonnées
boxmap-fam-track = Piste, tables
boxmap-fam-frag = Fragment
boxmap-fam-media = Données
boxmap-fam-event = Événement
boxmap-fam-protect = Protection
boxmap-fam-none = Autre
boxmap-cell-tip = { $kind } · { $offset } · { $size } octets — clic : sélectionner dans l’arbre
boxmap-cell-tip-compressed = { $kind } · { $offset } · { $size } octets · échelle compressée — clic : sélectionner dans l’arbre
boxmap-led = { $kind } : message du rapport
boxmap-evt = { $kind } : { $count ->
    [one] { $n } événement
   *[other] { $n } événements
}
boxmap-truncated = Carte partielle : étages coupés à { $n } boîtes
boxmap-truncated-tip = Le moteur rend au plus { $n } boîtes par étage ; les suivantes ne sont pas dessinées.
boxmap-loading = Lecture de la carte…
boxmap-error = Carte indisponible : { $reason }
boxmap-note-decoded = Décodée
boxmap-note-recognized = Reconnue, non décodée
boxmap-note-unknown = Inconnue
boxmap-note-fault = Tronquée ou débordante
boxmap-g2 = Entrelacement des pistes dans le mdat
boxmap-g2-sub = stco + stsc · tranches de { $slice } s · part de chaque piste en octets
boxmap-g2-track = Piste { $id }
boxmap-g2-slice-tip = { $from } – { $to } · { $parts }
boxmap-g2-slice-empty = { $from } – { $to } · aucun morceau
boxmap-g2-part = piste { $id } : { $size }
boxmap-g2-truncated = Entrelacement partiel : tranches ou pistes coupées, ou table illisible
boxmap-g2-none = Aucun morceau dans les tables
shortcuts-boxes-map = Replier ou déplier la carte des octets

## Frise des fragments (G3) de l’onglet Segments d’un fMP4 (M8b)
frag-timeline-title = Frise des fragments
frag-timeline-sub = tfdt et durée de chaque moof, en temps de décodage · { $count ->
    [one] { $n } fragment
   *[other] { $n } fragments
}
frag-timeline-sub-dash = tfdt et durée de chaque moof, placés dans la présentation · { $count ->
    [one] { $n } fragment
   *[other] { $n } fragments
}
frag-timeline-fold = Replier la frise
frag-timeline-unfold = Déplier la frise
frag-timeline-fold-tip = Replier ou déplier la frise des fragments (le choix est retenu)
frag-timeline-gaps = { $count ->
    [one] { $n } trou
   *[other] { $n } trous
}
frag-timeline-overlaps = { $count ->
    [one] { $n } recouvrement
   *[other] { $n } recouvrements
}
frag-timeline-track = Piste { $id }
frag-timeline-alt = Frise des fragments en temps de décodage : un bloc par fragment, trous et recouvrements en rouge
frag-timeline-frag-tip = Fragment { $frag } · tfdt { $start } · durée { $dur }
frag-timeline-seg-tip = Segment { $seg }
frag-timeline-recon = segment reconstitué
frag-timeline-gap-tip = Trou de { $ms } ms avant le fragment { $frag }
frag-timeline-overlap-tip = Recouvrement de { $ms } ms avant le fragment { $frag }
frag-timeline-rap = Point d’accès
frag-timeline-sidx = Référencé par un sidx
frag-timeline-emsg = { $count ->
    [one] { $n } message emsg
   *[other] { $n } messages emsg
}
frag-timeline-agg-tip = { $n } fragments agrégés · { $from } – { $to } · trous : { $gaps } · recouvrements : { $overlaps } · emsg : { $emsg }
frag-timeline-aggregated = Au-delà de { $n } blocs, fragments agrégés
frag-timeline-leg-frag = Fragment
frag-timeline-leg-recon = Reconstitué
frag-timeline-leg-rap = Point d’accès
frag-timeline-leg-emsg = emsg
frag-timeline-leg-fault = Trou ou recouvrement
frag-timeline-undated = { $count ->
    [one] { $n } sans tfdt, non placé
   *[other] { $n } sans tfdt, non placés
}
frag-timeline-none = Aucun fragment daté
frag-timeline-loading = Lecture de la frise…
frag-timeline-error = Frise indisponible : { $reason }

## Fragment fMP4 ouvert seul (M8b, UI.MP4.FRAG.01, FragmentInit.dc.html)
frag-init-title = Pas d’image : segment d’initialisation manquant
frag-init-body = { $name } est un fragment fMP4 sans moov. Le codec et ses paramètres (stsd, avcC) sont dans le segment d’initialisation de la variante : sans lui, les images ne peuvent pas être décodées.
frag-init-still = Déjà disponible
frag-init-still-boxes = Arbre des boîtes et champs (onglet Boîtes)
frag-init-still-events = { $count ->
    [0] Aucun événement emsg
    [one] 1 événement emsg
   *[other] { $n } événements emsg
}
frag-init-still-events-any = Événements emsg et emib (onglet Boîtes)
frag-init-still-samples = { $count ->
    [one] Horodatage tfdt et { $n } échantillon (trun)
   *[other] Horodatage tfdt et { $n } échantillons (trun)
}
frag-init-still-samples-any = Horodatage tfdt et échantillons (trun)
frag-init-not-yet = Images, syntaxe et débits : après désignation
frag-init-found = Segment d’initialisation trouvé dans le même dossier
frag-init-remembered = Mémorisé pour les fragments de ce dossier
frag-init-none = Aucun segment d’initialisation trouvé dans le dossier du fragment
frag-init-searching = Recherche d’un segment d’initialisation dans le dossier…
frag-init-use = Utiliser { $name }
frag-init-use-tip = Associer ce segment d’initialisation et décoder le fragment (Entrée)
frag-init-pick = Choisir un fichier ou une URL…
frag-init-pick-tip = Désigner un autre segment d’initialisation (Ctrl+I)
frag-init-field = Chemin ou URL du segment d’initialisation
frag-init-field-placeholder = /home/demo/init.mp4 ou https://…/init.mp4
frag-init-browse = Parcourir…
frag-init-browse-tip = Choisir le fichier du segment d’initialisation
frag-init-submit = Utiliser ce segment
frag-init-submit-tip = Désigner ce chemin ou cette URL comme segment d’initialisation (Entrée dans le champ)
frag-init-remote-refused = Un fragment lu sur le réseau ne peut désigner qu’un segment d’initialisation HTTP ou HTTPS ({ $url }) : le fragment reste ouvert.
frag-init-hint = Désigner le segment d’initialisation : Ctrl+I · le choix est mémorisé pour les fragments de ce dossier
frag-init-thumbs-sub = Ce fragment n’a pas de moov : le décodeur ne connaît ni le codec ni ses paramètres.
frag-init-designate = Désigner le segment d’initialisation…
frag-init-designate-tip = Choisir un fichier ou une URL ; le segment trouvé dans le même dossier est proposé s’il existe
shortcuts-frag-init = Désigner le segment d’initialisation d’un fragment ouvert seul
shortcuts-frag-init-use = Utiliser le segment d’initialisation proposé (fragment ouvert seul)

## Ligne d'état du bandeau d'analyse, rien à proposer (Ruling 41)
analysis-status-running = Analyses en cours : { $kinds }
analysis-status-done = Analyses terminées : { $kinds }
analysis-status-stopped = Analyses interrompues : { $kinds }
analysis-status-later = Analyses non lancées : menu Analyse, ou vues Transport et Syntaxe
analysis-status-waiting = Analyses : proposées ou lancées à la fin de l’indexation
analysis-status-auto-hw = lancées automatiquement (décodage matériel VA-API)
analysis-status-auto-always = lancées d’office (réglages)
analysis-status-sep = { " · " }
analysis-status-buffers-tab = buffers : contrôlés à l'ouverture de l'onglet Timing
analysis-kind-manifest = manifeste
frag-init-remote = Fragment lu sur le réseau : désignez l’URL de son segment d’initialisation (aucune recherche dans son dossier)
frag-init-use-remembered = Utiliser { $name } (mémorisé)
frag-init-use-remembered-tip = Associer le segment d’initialisation mémorisé pour les fragments de ce dossier
analysis-status-starting = Analyses en cours de lancement

## Télécharger puis ouvrir (M8c, NET.DL.01, NET.DL.02 ; sans maquette, Ruling 4)

open-url-download = Télécharger puis ouvrir
open-url-download-tip = Facultatif : sans cette case, l’URL s’ouvre directement depuis le serveur. Cochée, la ressource est d’abord copiée en local puis ouverte comme un fichier local ; une playlist HLS (.m3u8) ou un MPD DASH (.mpd) sont copiés avec leurs segments (analyse hors ligne, état figé d’un direct)
open-url-dest = Destination
open-url-dest-workspace = Espace de travail
open-url-dest-workspace-tip = Dans l’espace de travail : compté dans sa taille maximale, supprimé par « Vider l’espace de travail »
open-url-dest-downloads = Dossier Téléchargements
open-url-dest-downloads-tip = Dans votre dossier Téléchargements (XDG_DOWNLOAD_DIR), gardé ; un fichier seul n’écrase jamais un fichier existant, une copie HLS ou DASH a son propre dossier
open-url-download-go-tip = Télécharger puis ouvrir (Entrée)
open-url-direct-warn = Ouverte directement depuis le serveur. Cochez « Télécharger puis ouvrir » pour une copie locale (analyse hors ligne, état figé d’un direct).
download-title = Téléchargement
download-title-hls = Copie locale HLS
download-title-dash = Copie locale DASH
download-starting = Démarrage du téléchargement…
download-bar = Progression du téléchargement
download-progress = { $received } reçus sur { $total }
download-progress-estimate = { $received } reçus sur { $total } estimés
download-progress-unknown = { $received } reçus (taille inconnue)
download-files = Fichiers : { $done } sur { $total }
download-files-unknown = Fichiers : { $done }
download-rate = Débit : { $rate }/s
download-cancel = Annuler
download-cancel-tip = Arrêter le téléchargement : le fichier partiel est supprimé ; une copie locale garde ses fichiers complets, qu’une relance saute (Échap)
download-taken-over = Application ouverte dans un autre onglet.
download-cancel-lost = L’annulation n’a pas été confirmée : le téléchargement peut continuer dans le moteur. { $state ->
    [taken-over] Pour reprendre la main, fermer cette fenêtre, puis « Reprendre ici » dans la barre d’état.
    [down] Pour rétablir la liaison, fermer cette fenêtre, puis « Reconnecter » dans la barre d’état.
   *[other] {""}
}
download-live = { $kind ->
    [dash] MPD en direct
   *[hls] Playlist en direct
} : la copie est un instantané des segments listés au moment du téléchargement ; la suite du direct n’est pas copiée.
download-finished = { $n ->
    [one] Copie terminée : { $count } fichier, { $bytes }. Le manifeste local s’ouvre.
   *[other] Copie terminée : { $count } fichiers, { $bytes }. Le manifeste local s’ouvre.
}
download-online = { $n ->
    [one] { $count } Representation de la copie est lue en ligne : la copie n’est pas entièrement hors ligne.
   *[other] { $count } Representations de la copie sont lues en ligne : la copie n’est pas entièrement hors ligne.
}
download-replaced = { $n ->
    [one] { $count } fichier d’une copie précédente remplacé : sa taille a changé sur le serveur.
   *[other] { $count } fichiers d’une copie précédente remplacés : leur taille a changé sur le serveur.
}
download-repaired = { $n ->
    [one] { $count } fichier abîmé de la copie remplacé : il avait changé depuis la copie.
   *[other] { $count } fichiers abîmés de la copie remplacés : ils avaient changé depuis la copie.
}
download-unverified = { $n ->
    [one] { $count } fichier d’une copie précédente gardé sans vérification : les réponses du serveur ne permettent pas de savoir s’il est à jour.
   *[other] { $count } fichiers d’une copie précédente gardés sans vérification : les réponses du serveur ne permettent pas de savoir s’ils sont à jour.
}
download-missing = { $count ->
    [one] { $count } ressource absente, que la copie garde absente :
   *[other] { $count } ressources absentes, que la copie garde absentes :
}
download-missing-or-damaged = { $count ->
    [one] { $count } ressource absente ou abîmée, non reçue :
   *[other] { $count } ressources absentes ou abîmées, non reçues :
}
download-missing-kept = { $cause } ; le fichier déjà dans la copie est gardé, relancez la même copie pour réessayer
download-missing-more = { $n ->
    [one] et { $count } autre
   *[other] et { $count } autres
}
download-missing-list = Ressources absentes de la copie
download-missing-refused = URI refusée ou non résoluble : { $uri }
download-cause-refused = refusée (fichier local, hors du serveur, trop longue ou non résoluble)
download-cause-unreachable = injoignable
download-cause-protocol = réponse du serveur invalide ou incomplète
download-cause-status = statut HTTP { $status }
download-cause-too-large = trop grande (plus de { $limit })
download-cause-not-media = pas un média (playlist, MPD ou page d’erreur)
download-cause-name-collision = nom local déjà pris par une autre ressource
download-cause-unwritable = écriture impossible
download-cause-link = non écrit : « { $path } » est un lien symbolique { $outside ->
    [yes] qui mène hors du dossier de destination
   *[no] que la copie ne suit pas
}
download-cause-occupied = non écrit : « { $path } » existe déjà et n’a pas été remplacé : rien ne prouve que la copie l’a écrit ; supprimez-le ou déplacez-le, puis relancez la copie pour le recevoir
download-cause-unreadable = manifeste illisible
download-cause-uncopiable = Representation impossible à copier : ses adresses ne se calculent pas, ou aucun MPD réécrit ne peut les désigner
download-cause-mount = non écrit : « { $path } » est un autre disque, monté dans la copie
download-close = Fermer
download-close-tip = Fermer (Échap) ; la copie reste ouverte
download-folder = Dossier de la copie :
download-foreign = Fichiers trouvés dans le dossier de la copie sans en faire partie ; ils n’ont pas été touchés :
hls-copy-title = Copie locale HLS
hls-copy-dest-workspace = Destination : espace de travail
hls-copy-dest-downloads = Destination : dossier Téléchargements
copy-folder-new = Un dossier sera créé pour cette copie dans la destination choisie ; il recevra tous les fichiers :
copy-folder-resumed = Une copie de cette adresse existe déjà ; elle sera complétée dans son dossier :
copy-resumed-space = L’estimation ({ $estimate }) vaut pour tout le choix et dépasse la place libre ({ $free }) ; ce qui est déjà copié n’est pas recopié, ce qui manque à cette copie est complété. La place est vérifiée au lancement.
copy-risk-ampersand = Le chemin contient « & » : FFmpeg, et les lecteurs qui l’emploient, peuvent lire un dossier voisin au lieu de cette copie. La copie reste possible.
copy-risk-dollars = Le chemin contient « $$ » : FFmpeg, et les lecteurs qui l’emploient, peuvent lire un dossier voisin au lieu de cette copie. La copie reste possible.
hls-copy-pending = Lecture du maître et des playlists… (jusqu’à une minute)
hls-copy-variants = Variantes
hls-copy-all = Toutes les variantes
hls-copy-all-tip = Cocher ou décocher toutes les variantes
hls-copy-variant = Variante { $rank }
hls-copy-variant-rate-unknown = débit non déclaré
hls-copy-variant-duration-unknown = durée inconnue
hls-copy-variant-size-unknown = taille inconnue
hls-copy-audio = Rendus audio (EXT-X-MEDIA)
hls-copy-audio-tip = Copier aussi les rendus audio des groupes des variantes choisies
hls-copy-iframe = Playlists I-frame (EXT-X-I-FRAME-STREAM-INF)
hls-copy-iframe-tip = Copier aussi les playlists I-frame du maître
hls-copy-estimate = Estimation : { $estimate } (débit déclaré × durée) · place libre : { $free }
hls-copy-estimate-unknown = Estimation inconnue (débit ou durée non déclarés) · place libre : { $free } ; la place est vérifiée pendant la copie
hls-copy-estimating = Estimation de la taille…
hls-copy-too-large = Place insuffisante : l’estimation ({ $estimate }) dépasse la place libre ({ $free }) de la destination. Choisissez moins de variantes, ou l’autre destination.
hls-copy-none = Cochez au moins une variante.
hls-copy-live = Playlist en direct : la copie sera un instantané des segments listés au moment du téléchargement ; la suite du direct n’est pas copiée.
hls-copy-start = Télécharger
hls-copy-start-tip = Copier les playlists et segments choisis, puis ouvrir le manifeste local
hls-copy-cancel-tip = Échap
hls-copy-close = Fermer
hls-copy-close-tip = Fermer (Échap)
dash-copy-title = Copie locale DASH
dash-copy-pending = Lecture du MPD… (jusqu'à une minute)
dash-copy-reps = Representations
dash-copy-all = Toutes les Representations de la liste
dash-copy-all-tip = Cocher ou décocher toutes les Representations de la liste
dash-copy-set = Period { $period } · AdaptationSet { $aset } · { $kind ->
    [video] vidéo
   *[other] autre contenu
}
dash-copy-audio = Audio ({ $count })
dash-copy-audio-tip = Copier aussi toutes les Representations audio du MPD
dash-copy-text = Sous-titres ({ $count })
dash-copy-text-tip = Copier aussi toutes les Representations de texte du MPD
dash-copy-images = Vignettes ({ $count })
dash-copy-images-tip = Copier aussi toutes les Representations d'images du MPD
dash-copy-too-large = Place insuffisante : l'estimation ({ $estimate }) dépasse la place libre ({ $free }) de la destination. Choisissez moins de Representations, ou l'autre destination.
dash-copy-none = Cochez au moins une Representation ou une option.
dash-copy-live = MPD en direct : la copie sera un instantané des segments disponibles au moment du téléchargement ; la suite du direct n'est pas copiée.
dash-copy-online = { $n ->
    [one] { $count } Representation choisie sera lue en ligne (adresse que la copie ne peut pas rendre locale) : la copie ne se lira pas entièrement hors ligne.
   *[other] { $count } Representations choisies seront lues en ligne (adresses que la copie ne peut pas rendre locales) : la copie ne se lira pas entièrement hors ligne.
}
dash-copy-added = { $n ->
    [one] { $count } Representation ajoutée : une Representation cochée en dépend.
   *[other] { $count } Representations ajoutées : des Representations cochées en dépendent.
}
dash-copy-partial = { $n ->
    [one] { $count } Representation non choisie ne sera pas copiée ; la copie la signalera à l'ouverture.
   *[other] { $count } Representations non choisies ne seront pas copiées ; la copie les signalera à l'ouverture.
}
dash-copy-xlinks = { $n ->
    [one] { $count } élément xlink n'est ni résolu ni copié.
   *[other] { $count } éléments xlink ne sont ni résolus ni copiés.
}
dash-copy-start-tip = Copier le MPD et les segments choisis, puis ouvrir le MPD local
recent-origin = Téléchargé depuis { $url }

## Arbre d'un MPD (M8d, UI.DASH.TREE.01) ; Period, AdaptationSet et Representation ne se traduisent pas
tree-dash-periods = { $n ->
    [0] aucune Period
   *[other] { $count } Period
}
tree-dash-sets = { $n ->
    [0] aucun AdaptationSet
   *[other] { $count } AdaptationSet
}
tree-dash-reps = { $n ->
    [0] aucune Representation
   *[other] { $count } Representation
}
tree-dash-events = { $n ->
    [0] aucun Event
   *[other] { $count } Event
}
tree-dash-duration = durée { $duration }
tree-dash-folded = replié
tree-dash-content-video = vidéo
tree-dash-content-audio = audio
tree-dash-content-text = texte
tree-dash-content-image = image
tree-dash-content-other = autre
tree-dash-segments-pending = segments à lire
tree-dash-segments-computed = { $n ->
    [one] { $count } segment calculé
   *[other] { $count } segments calculés
}
tree-dash-segments-listed = { $n ->
    [one] { $count } segment listé
   *[other] { $count } segments listés
}
tree-dash-segments-computed-window = { $n ->
    [one] { $count } segment calculé dans la fenêtre
   *[other] { $count } segments calculés dans la fenêtre
}
tree-dash-segments-listed-window = { $n ->
    [one] { $count } segment listé dans la fenêtre
   *[other] { $count } segments listés dans la fenêtre
}
tree-dash-live-tip = Contenu en direct (MPD@type="dynamic") : segments de la fenêtre à l'heure de l'ouverture
tree-dash-protected = Protégé
tree-dash-protected-tip = Contenu protégé : signalé, jamais déchiffré
tree-dash-analyzed = analysée
tree-dash-analyzed-tip = Representation analysée
tree-dash-analyze = Analyser cette Representation
tree-dash-analyze-tip = Indexer cette Representation et l'afficher dans les vues (remplace celle qui est analysée)
tree-dash-analyze-audio-tip = Ouvrir la table des segments et les événements de cette Representation, sans vue image (analyse audio avec M9)
tree-dash-pending-tip = Analyse demandée : elle commence quand la Representation est prête
tree-dash-error = Representation injoignable : { $reason }
tree-dash-col-id-tip = Identifiant : PID, track_ID ou @id
status-format-dash-tip = Manifeste MPEG-DASH : MPD@type et nombre de Period

## Onglet Variantes d'un MPD (M8d)
variants-dash-title = Synthèse des Representation
variants-dash-reps = { $n ->
    [one] { $count } Representation analysable
   *[other] { $count } Representation analysables
}
variants-dash-segments = { $n ->
    [one] { $count } segment
   *[other] { $count } segments
}
variants-dash-segments-window = { $n ->
    [one] { $count } segment dans la fenêtre
   *[other] { $count } segments dans la fenêtre
}
variants-dash-protected = protégé
variants-dash-analyze-tip = Analyser cette Representation : vignettes, vues et rapport (double-clic sur la ligne)
variants-dash-m9-tip = Analyse audio avec M9. Table des segments et événements : « Analyser cette Representation » dans l'arbre
variants-dash-align-tip = Débuts de segment comparés à la Representation de base du même AdaptationSet
variants-dash-align-beyond = au-delà de la frise
variants-dash-align-out-tip = { $variant } : { $n ->
    [one] 1 segment hors tolérance
   *[other] { $n } segments hors tolérance
}, pire écart { $offset }{ $at ->
    [none] { "" }
   *[other] { " " }({ $at })
}
variants-dash-align-window = Frise : { $count } premiers segments sur { $total }
variants-dash-foot = Double-clic sur une ligne ou « Analyser » : analyser la Representation. Les segments d'un direct sont ceux de sa fenêtre à l'heure de l'ouverture.
dlg-manifest-title = Manifeste refusé

## Segments, rapport et barre d'un MPD (M8d)
seg-origin-computed = calculé
seg-computed-summary = { $n ->
    [one] { $count } segment calculé · $Number$ { $first }
   *[other] { $count } segments calculés · $Number$ { $first } à { $last }
}
seg-computed-summary-time = { $n ->
    [one] { $count } segment calculé · $Time$ { $first }
   *[other] { $count } segments calculés · $Time$ { $first } à { $last }
}
seg-dash-period-segments = { $period } : { $segments }
seg-events-manifest = { $count } manifeste
seg-dash-rank = n° { $n }
seg-dash-table = Table des segments de la Representation
seg-dash-sub-segments-tip = Table des segments de la Representation analysée
seg-dash-sub-events-tip = Événements des EventStream du MPD et des segments (emsg)
seg-dash-sub-alignment-tip = Débuts de segment de chaque Representation, comparés à la base de son AdaptationSet
seg-dash-col-n-tip = Rang dans la table, toutes Period confondues
seg-dash-col-seq-tip = Period, puis $Number$ du segment, à défaut son $Time$ ; « — » pour un segment tiré d'un index (sidx)
seg-dash-col-origin-tip = Calculé : tiré d'un SegmentTemplate ; listé : SegmentList ou index (sidx) ; reconstitué : trouvé sur le serveur, hors de la fenêtre du direct
seg-dash-col-start-tip = Début dans la présentation
seg-dash-col-duration-tip = Durée déclarée par le MPD ou l'index, ou « ≈ » mesurée sur les PTS
seg-dash-col-events-tip = Nombre d'événements du segment ; « manifeste » : tirés d'un EventStream du MPD
ev-dash-table = Événements de la Representation
ev-dash-none = Aucun événement relevé
ev-dash-col-origin-tip = Manifeste : Event d'un EventStream du MPD ; segment : boîte emsg
ev-dash-col-time-tip = Instant dans la présentation, ou « non placé »
ev-dash-col-frame-tip = Image (ordre de décodage) à l'instant de l'événement
al-dash-hint = Chaque Representation est comparée à la base de son AdaptationSet
al-dash-cell-tip = Segment { $segment }, { $variant } : début { $start }, écart { $offset }
al-dash-cell-out-tip = Segment { $segment }, { $variant } : { $offset } par rapport à la Representation de base ({ $base }), hors de la tolérance ({ $tolerance })
al-dash-cell-none-tip = Segment { $segment }, { $variant } : début non mesuré
al-dash-prev = Segments précédents
al-dash-next = Segments suivants
al-dash-none = Aucun segment mesuré pour l'instant
seg-dash-index-failed = L'index (sidx) de cette Representation n'a pas pu être lu ; ses segments sont inconnus, la cause est au rapport
al-dash-index-failed = index illisible
al-dash-nothing = rien à comparer
al-dash-unreachable = Representation injoignable
variants-dash-align-base-tip = Representation de base de son AdaptationSet
variants-dash-align-alone-tip = Seule Representation mesurable de son AdaptationSet : rien à comparer
data-seg-dash-seq-tip = Period, puis $Number$ du segment, à défaut son $Time$
data-seg-dash-origin-tip = Calculé : tiré d'un SegmentTemplate. Listé : SegmentList ou index (sidx). Reconstitué : trouvé sur le serveur, hors de la fenêtre du direct
data-seg-dash-duration-tip = Durée déclarée par le MPD ou l'index, ou « ≈ » mesurée sur les PTS
tr-seg-origin-computed-tip = Origine du segment : calculé d'un SegmentTemplate du MPD
bar-period-tip = Traits épais : début d'une Period
report-pos-dash = { $path }, ligne { $line } du MPD : ouvrir la vue Manifeste sur cet élément

## Vue Manifeste d'un MPD (M8d)
manifest-show-computed = Afficher les segments calculés
manifest-show-computed-tip = Insère sous leur élément les segments calculés de la Representation choisie dans l'arbre, en lignes synthétiques non numérotées. Décoché : MPD reçu exact.
manifest-computed-tip = Ligne synthétique : segment calculé d'un SegmentTemplate, absent du texte du MPD (non numérotée)
manifest-computed-more = { $count } de plus — afficher la suite
manifest-computed-capped = calcul arrêté à cette borne
manifest-computed-choose = Segments calculés : choisir une Representation dans l'arbre
manifest-computed-other = Segments calculés : Representation vidéo ou audio seulement
manifest-dash-text = Texte du MPD
manifest-dash-text-tip = Flèches, Page préc./suiv., Début et Fin pour parcourir ; ← et → : replier et déplier l'élément ; Entrée sur une ligne à messages : les voir dans le rapport
manifest-dash-copy-tip = Copier le texte du MPD, identifiants des URL compris, sans les segments calculés ; fins de ligne normalisées (LF)
manifest-dash-fold-tip = Replier ou déplier l'élément (← et →)
manifest-dash-folded = { $n ->
    [one] { $count } ligne repliée
   *[other] { $count } lignes repliées
}. Clic : déplier
manifest-dash-count-errors = { $n ->
    [0] aucune erreur
    [one] { $count } erreur
   *[other] { $count } erreurs
} sur les lignes du MPD
manifest-dash-count-warnings = { $n ->
    [0] aucun avertissement
    [one] { $count } avertissement
   *[other] { $count } avertissements
} sur les lignes du MPD
manifest-dash-count-infos = { $n ->
    [0] aucune information
    [one] { $count } information
   *[other] { $count } informations
} sur les lignes du MPD
tab-manifest-dash-tip = Texte du MPD avec les messages en marge et les segments calculés
data-man-live-dash = Direct (type="dynamic")
data-man-vod-dash = Statique (type="static")
data-man-url-dash-tip = URL du MPD, identifiants compris
data-man-video-reps = Representations vidéo
data-man-video-reps-tip = Representations vidéo du MPD, toutes Period confondues, dont celles qui sont injoignables
data-man-reps-value = { $count }{ $unreachable ->
    [0] {""}
    [one] {" · 1 injoignable"}
   *[other] {" · "}{ $failed } injoignables
}
data-man-audio-reps = Representations audio
data-man-audio-reps-tip = Representations audio du MPD, toutes Period confondues
data-man-encryption-dash-tip = Descripteurs ContentProtection du MPD
data-man-encrypted-dash = protégé (ContentProtection)
data-man-type-dash-tip = Direct : MPD de type dynamic, relu par les lecteurs ; statique : MPD de type static

## Fiche en clair de la vidéo (UI.SHEET.01, UI.SHEET.03, UI.SHEET.04)

sheet-title = Fiche en clair de la vidéo
sheet-head = Vidéo et séquence de la fiche
sheet-video = Vidéo
sheet-video-tip = Vidéo décrite par la fiche
sheet-track = piste { $n }
sheet-sequence = Séquence
sheet-sequence-previous = Séquence précédente
sheet-sequence-next = Séquence suivante
sheet-sequence-tip = Suite d'images codées avec les mêmes paramètres ; la fiche suit l'image courante
sheet-sequence-truncated-tip = Le flux a plus de séquences : seules les premières sont listées
sheet-sequence-range = images { $first } – { $last } (ordre de décodage)
sheet-dvb-off = DVB : non
sheet-dvb-on = DVB : oui
sheet-dvb-tip = Règles DVB (ETSI TS 101 154) : jugées ou non par ce contrôle, sinon selon les réglages. Sans effet hors d'un TS
sheet-summary = Messages du rapport
sheet-summary-tip = Messages de conformité du rapport (normes seulement), sur toute la vidéo, puis lignes en attente dans cette séquence
sheet-errors = { $n ->
    [one] erreur
   *[other] erreurs
}
sheet-warnings = { $n ->
    [one] avertissement
   *[other] avertissements
}
sheet-unchecked = pas encore contrôlé
sheet-loading = Fiche en préparation
sheet-col-label = Paramètre
sheet-col-value = Valeur
sheet-col-raw = Valeur brute
sheet-col-verdict = Verdict
sheet-col-actions = Aller à
sheet-fold-tip = Replier ou déplier ce thème
sheet-rows = { $n ->
    [one] { $n } ligne
   *[other] { $n } lignes
}
sheet-rows-error = { $n } en erreur
sheet-rows-warning = { $n } en avertissement
sheet-rows-pending = { $n } en attente
sheet-foot = Valeur brute et raison du verdict : au survol ou au focus · Entrée : aller au champ · Ctrl+Entrée : aller au message
sheet-theme-image = Image
sheet-theme-rate = Cadence
sheet-theme-coding = Codage
sheet-theme-colour = Couleur
sheet-theme-hdr = HDR
sheet-theme-access = Accès
sheet-theme-bitrate = Débit
sheet-fact-size = Taille
sheet-fact-scan = Balayage
sheet-fact-aspect = Rapport d'image
sheet-fact-crop = Recadrage
sheet-fact-frame-rate = Cadence d'images
sheet-fact-pic-struct = Structure d'image
sheet-fact-output-order = Ordre de sortie
sheet-fact-profile = Profil
sheet-fact-level = Niveau
sheet-fact-tier-level = Tier · niveau
sheet-fact-chroma = Échantillonnage
sheet-fact-bit-depth = Profondeur
sheet-fact-entropy = Codage entropique
sheet-fact-references = Références
sheet-fact-tiles = Tuiles
sheet-fact-primaries = Primaires
sheet-fact-transfer = Transfert
sheet-fact-matrix = Matrice
sheet-fact-range = Plage
sheet-fact-chroma-loc = Position chroma
sheet-fact-hdr-nature = Nature
sheet-fact-mastering = Écran de mastering
sheet-fact-content-light = Lumière du contenu
sheet-fact-dynamic-hdr = HDR dynamique
sheet-fact-rap-interval = Intervalle d'accès
sheet-fact-random-access = Indicateur d'accès
sheet-fact-delimiters = Délimiteurs (AUD)
sheet-fact-bitrate = Débit et buffer
sheet-verdict-ok = conforme
sheet-verdict-warning = avertissement
sheet-verdict-error = erreur
sheet-verdict-pending = en attente
sheet-verdict-na = sans objet
sheet-verdict-undeclared = non déclaré
sheet-undeclared-long = Le flux ne déclare pas cette valeur.
sheet-fault-long = Le message du rapport dit la règle et la valeur fautive.
sheet-message = Message
sheet-field = Champ
sheet-message-tip = Aller au premier message de cette ligne dans le rapport
sheet-message-none-tip = Aucun message du rapport sur cette ligne
sheet-message-muted-tip = Les messages de cette ligne sont masqués dans le rapport
sheet-field-tip = Montrer { $field } dans la vue brute
sheet-raw-measured = mesuré sur le flux
sheet-raw-implied = fixé par la norme, sans champ
sheet-raw-seen = déduit des unités du flux
sheet-v-absent = absent du flux
sheet-v-unknown = inconnu
sheet-v-unspecified = non précisé
sheet-v-none = aucun
sheet-v-not-measured = pas mesuré
sheet-v-measure-pending = mesure en attente du contrôle
sheet-v-size = { $size } px
sheet-v-size-field = { $size } px (une trame)
sheet-v-size-coded = codé { $size }
sheet-v-one-field = { $value } (une trame)
sheet-v-progressive = progressif
sheet-v-interlaced = entrelacé
sheet-v-scan-unknown = le flux ne le dit pas
sheet-coding-frames = images entières
sheet-coding-frames-or-fields = images ou trames
sheet-coding-mbaff = MBAFF
sheet-coding-fields = une trame par image codée
sheet-pic-frame = image entière
sheet-v-display-area = zone affichée { $size }
sheet-v-crop-left = gauche { $px }
sheet-v-crop-right = droite { $px }
sheet-v-crop-top = haut { $px }
sheet-v-crop-bottom = bas { $px }
sheet-v-fps = { $rate } im/s
sheet-v-fields-rate = ({ $rate } trames/s)
sheet-v-fixed-rate = cadence fixe
sheet-v-reserved = code { $code } (réservé)
sheet-v-no-reorder = aucun réordonnancement
sheet-v-reorder = { $n ->
    [one] { $n } image réordonnée au plus
   *[other] { $n } images réordonnées au plus
}
sheet-v-latency = latence max { $n ->
    [one] { $n } image
   *[other] { $n } images
}
sheet-v-low-delay = low_delay, sans images B
sheet-v-b-pictures = images B permises
sheet-v-monochrome = monochrome
sheet-v-bits = { $n } bits
sheet-v-bits-two = luma { $luma } bits · chroma { $chroma } bits
sheet-v-transform-8x8 = transformée 8 × 8
sheet-v-refs = { $n ->
    [one] { $n } référence au plus
   *[other] { $n } références au plus
}
sheet-v-dpb = DPB { $n ->
    [one] { $n } image
   *[other] { $n } images
}
sheet-v-no-tiles = une seule tuile
sheet-v-preferred = transfert préféré { $transfer }
sheet-v-range-full = pleine
sheet-v-range-limited = limitée
sheet-v-chroma-loc = type { $n } ({ $place })
sheet-v-pq-bare = PQ sans métadonnées HDR10
sheet-v-dovi-profile = profil { $n }
sheet-v-dovi = profil { $profile }, niveau { $level }
sheet-v-other-primaries = autres primaires
sheet-v-max = max { $value }
sheet-v-mean = moyenne { $value }
sheet-v-one-access = un seul intervalle
sheet-v-indicator-on = présent aux points d'accès
sheet-v-indicator-off = absent des points d'accès
sheet-v-present = présents
sheet-v-missing = absents
sheet-v-hrd-more = et { $n ->
    [one] { $n } autre
   *[other] { $n } autres
}
sheet-v-declared-rate = déclaré { $rate }
sheet-v-measured-max = mesuré max { $rate }
sheet-v-measured-pending = mesuré : en attente
sheet-v-measured-none = débit pas mesuré
sheet-banner = Contrôle de conformité de la vidéo
sheet-launch = Lancer le contrôle
sheet-relaunch = Relancer le contrôle
sheet-launch-tip = Lit toute la vidéo pour juger les lignes en attente et mesurer les débits
sheet-stop = Interrompre
sheet-stop-tip = Arrête le contrôle ; il pourra être relancé
sheet-open-settings = Ouvrir les réglages
sheet-open-settings-tip = Réglages de conformité vidéo
sheet-wait-remote-media = Contrôle pas lancé : contenu distant, il doit relire tout le média, ce qui peut le télécharger.
sheet-wait-on-demand = Contrôle pas lancé : les analyses sont réglées sur « À la demande ».
sheet-wait-software-decoding = Contrôle pas lancé seul : sans décodage matériel, il ralentirait la navigation.
sheet-wait-conformance-off = Contrôle pas lancé : son lancement automatique est coupé dans les réglages.
sheet-wait-no-rule = Aucun contrôle : toutes les règles de conformité sont coupées dans les réglages.
sheet-wait-index-incomplete = Contrôle impossible : l'indexation s'est arrêtée avant la fin. Rouvrez le contenu pour l'indexer en entier.
sheet-wait-unknown = Contrôle pas lancé.
sheet-pass-waiting = Le contrôle démarre dès que les analyses en cours lui laissent la place.
sheet-pass-waiting-index = Le contrôle démarre seul à la fin de l'indexation.
sheet-pass-running = Contrôle de conformité en cours : { $percent } %. Les lignes qui en dépendent sont « en attente ».
sheet-pass-cancelled = Contrôle interrompu à { $percent } % : la suite de la vidéo n'est pas jugée.
sheet-pass-failed = Contrôle en échec à { $percent } %.
sheet-pass-failed-why = Contrôle en échec à { $percent } % : { $reason }
sheet-pending-off = contrôle pas lancé
sheet-pending-no-rule = règles coupées
sheet-pending-index = indexation incomplète
sheet-pending-waiting = contrôle pas encore commencé
sheet-pending-waiting-long = Le contrôle va commencer ; il donnera le verdict de cette ligne.
sheet-pending-running = contrôle en cours
sheet-pending-running-long = Verdict à la fin du contrôle.
sheet-pending-cancelled = contrôle interrompu
sheet-pending-cancelled-long = Le contrôle a été interrompu avant d'avoir jugé cette ligne.
sheet-pending-failed = contrôle en échec
sheet-pending-failed-long = Le contrôle a échoué avant d'avoir jugé cette ligne.
sheet-pending-where = Pour l'obtenir : « Lancer le contrôle », en haut de la fiche.
sheet-pending-where-again = Pour l'obtenir : « Relancer le contrôle », en haut de la fiche.
sheet-note-partial = Des données ont été perdues dans cette séquence : des métadonnées HDR absentes d'ici peuvent exister dans le flux.
sheet-note-doubtful = Une perte a pu fausser les paramètres lus ici : aucune règle ne les juge.
sheet-note-syntax = Une ligne est en faute par un message de la famille Syntaxe du rapport ; les nombres ci-dessus ne comptent que la famille Vidéo.
sheet-note-reread = La fiche n'a pas pu être relue, elle peut être en retard : { $reason }
sheet-no-video-yet = Aucune vidéo trouvée pour l'instant : l'indexation continue
sheet-no-video = Aucune vidéo dans ce contenu
sheet-no-video-body = La fiche décrit un flux vidéo H.264, HEVC ou MPEG-2. La structure montre les flux présents.
sheet-show-structure = Voir la structure
sheet-show-structure-tip = Afficher le panneau Structure
sheet-no-params = Paramètres actifs illisibles
sheet-no-params-yet = L'indexation n'a pas encore trouvé les paramètres de cette vidéo
sheet-no-params-body = Aucun SPS lisible dans toute la vidéo : sans lui, ni taille, ni profil, ni cadence ne sont connus.
sheet-no-params-mpeg2 = Aucun sequence_header lisible dans toute la vidéo : sans lui, ni taille, ni profil, ni cadence ne sont connus.
sheet-no-params-index-stopped = L'indexation s'est arrêtée avant d'avoir trouvé les paramètres de cette vidéo. Rouvrez le contenu pour l'indexer en entier.
sheet-unread-body = Les paramètres de cette séquence n'ont pas pu être lus : la fiche n'a rien à montrer.
sheet-empty-launch = Le contrôle de la vidéo peut en dire la cause dans le rapport.
sheet-go-message = Aller au message
sheet-why-none = aucune règle ne la juge
sheet-why-none-long = Aucune règle de conformité ne porte sur cette valeur.
sheet-why-partial = { $why }, le reste sans défaut
sheet-why-partial-long = Les images intactes ont été contrôlées, sans rien trouver.
sheet-why-no-limits = limites inconnues
sheet-why-no-limits-long = Ce profil ou ce niveau n'a pas de limites connues à comparer.
sheet-why-no-rate = aucune cadence déclarée
sheet-why-no-rate-long = Le flux ne déclare aucune cadence, dont ce calcul a besoin.
sheet-why-no-clock = aucune horloge sûre
sheet-why-no-clock-long = Les images n'ont pas de temps de décodage et la cadence déclarée n'est pas sûre.
sheet-why-unplaced = images sans date
sheet-why-unplaced-long = Des images ne sont pas situées dans le temps : la mesure serait fausse.
sheet-why-too-short = trop peu d'images d'affilée
sheet-why-too-short-long = La séquence n'a pas assez d'images qui se suivent sans coupure pour cette mesure.
sheet-why-margin = trop près de la limite
sheet-why-margin-long = La mesure est trop près de la limite pour affirmer un dépassement.
sheet-why-sets-lost = paramètres perdus
sheet-why-sets-lost-long = Des jeux de paramètres ont été perdus et ne sont jamais revenus.
sheet-why-boundaries = limites d'images incertaines
sheet-why-boundaries-long = Le flux (SVC, MVC ou ordre libre des slices) ne permet pas de dire où commence chaque image.
sheet-why-pmt-changed = PMT modifiée
sheet-why-pmt-changed-long = La PMT change pendant la séquence : pas de descripteur unique à comparer.
sheet-why-no-descriptor = aucun descripteur à comparer
sheet-why-no-descriptor-long = La PMT n'a pas de descripteur vidéo à comparer au flux, ce qui est permis.
sheet-why-sub-layers = descripteur partiel
sheet-why-sub-layers-long = Le descripteur de la PMT ne décrit qu'une partie des sous-couches du flux.
sheet-why-undecided = profils non comparables
sheet-why-undecided-long = Rien ne dit si le profil du flux entre dans celui du descripteur.
sheet-why-smaller-picture = dépend de l'affichage
sheet-why-smaller-picture-long = Cette taille n'est permise que si l'image s'affiche plus petite que l'écran, ce que le flux ne dit pas.
sheet-why-out-of-scope = format hors des règles DVB
sheet-why-out-of-scope-long = Les règles DVB contrôlées ne décrivent pas ce format.
sheet-why-no-access-point = aucun point d'accès
sheet-why-no-access-point-long = Aucun point d'accès n'a été lu dans la séquence.
sheet-why-no-indicator = indicateur inconnu
sheet-why-no-indicator-long = L'indicateur d'accès aléatoire est inconnu à tous les points d'accès.
sheet-why-hlg-or-sdr = HLG ou SDR, non précisé
sheet-why-hlg-or-sdr-long = Le transfert 14 sans SEI vaut pour du SDR comme pour du HLG : le flux ne dit pas lequel.
sheet-why-still-pictures = images fixes annoncées
sheet-why-still-pictures-long = La PMT annonce des images fixes : la cadence n'est pas imposée.
sheet-why-not-compared = rien à comparer
sheet-why-not-compared-long = Chaque image repart d'un nouvel ordre, ou la vidéo n'en a qu'une : la règle est ici sans objet.
sheet-why-uncomparable = images non comparables
sheet-why-uncomparable-long = Des images étaient à comparer, mais leurs PTS sont tous égaux, ou elles ne se suivent pas de façon sûre.
sheet-why-au-skipped = images illisibles ou trop grandes
sheet-why-au-skipped-long = Le contrôle a sauté des images, illisibles ou trop grandes.
sheet-why-au-cut = images lues en partie
sheet-why-au-cut-long = Des images ont trop d'unités : le contrôle ne les a lues qu'en partie.
sheet-why-sequences-cut = trop de séquences
sheet-why-sequences-cut-long = La vidéo a plus de séquences que le contrôle n'en juge : celle-ci est au-delà.
sheet-why-no-facts = aucune image lisible
sheet-why-no-facts-long = Aucune image de la séquence n'a pu être interprétée.
sheet-why-damaged = perte dans le flux
sheet-why-damaged-long = Des paquets ont été perdus dans la séquence : les images touchées ne sont pas jugées.
sheet-why-start-lost = début d'image perdu
sheet-why-start-lost-long = Des images de la séquence ont perdu leur début : elles ne sont ni lues, ni jugées, et des paramètres ont pu être perdus avec elles.
sheet-why-capture-start = première image coupée par le début de la capture
sheet-why-capture-start-long = La capture commence au milieu de la première image : elle n'est pas jugée. C'est normal, et sans effet sur le verdict.
sheet-why-before-pmt = début de la vidéo avant la PMT
sheet-why-before-pmt-long = La vidéo commence avant la table (PMT) qui la déclare, et ce qui précède cette table n'a pas été lu : une image qu'elle coupe n'est pas jugée, et des paramètres placés avant elle peuvent manquer.
sheet-why-near-pmt = première image commencée avant la PMT
sheet-why-near-pmt-long = Le début de la première image est avant la table (PMT) qui déclare la vidéo : elle n'est pas jugée. Cette table arrive moins de 0,5 s après le début de la capture : c'est normal, et sans effet sur le verdict.
sheet-why-before-access = images avant le premier point d'accès
sheet-why-before-access-long = Des images d'avant le premier point d'accès citent des paramètres (SPS, PPS) qui n'ont pas été reçus : elles ne sont pas jugées. C'est normal pour une capture prise en cours de diffusion, et sans effet sur le verdict.
sheet-why-segment-unreachable = segment injoignable
sheet-why-segment-unreachable-long = Un segment n'a pas pu être lu.
sheet-why-encrypted = vidéo chiffrée
sheet-why-encrypted-long = La vidéo est chiffrée : son contenu ne peut pas être contrôlé.
sheet-why-profile-unjudged = profil non couvert
sheet-why-profile-unjudged-long = Les règles ne connaissent pas ce profil ; un message du rapport le dit.
sheet-why-disabled = { $rules } coupées
sheet-why-disabled-long = Les { $rules } sont coupées dans les réglages.
sheet-why-other = raison non précisée
sheet-why-other-long = Le contrôle n'a pas jugé cette valeur, pour une raison que cette version ne nomme pas.
sheet-rules-order = règles d'ordre des unités
sheet-rules-profile = règles de profil
sheet-rules-level = règles de niveau
sheet-rules-output = règles de sortie des images
sheet-rules-systems = règles Systèmes (AUD et descripteur)
sheet-rules-dvb = règles DVB
sheet-rules-hdr = règles HDR

## Onglet Syntaxe : fiche, vue brute et liens (M8e, UI.SHEET.01, UI.SHEET.02, UI.CONF.STATUS.01)
syntax-raw = Vue brute
syntax-raw-tip = Afficher ou masquer, à droite, l'arbre de syntaxe de l'access unit courante (AUD, VPS, SPS, PPS, SEI, tranches)
syntax-params-fold-tip = Replier les paramètres actifs
syntax-params-unfold-tip = Déplier les paramètres actifs
syntax-message-tip = Aller au message de cet élément dans le rapport
syntax-message-gone = Ce message n'est plus dans le rapport : le contrôle a été relancé ou remplacé depuis.
syntax-message-none = Le rapport n'a pas de message pour cet élément à cette image : il est signalé à une autre image, ou compté en sourdine.
syntax-message-unchecked = Pas encore de message au rapport pour cet élément.
syntax-field-missing = Champ « { $field } » introuvable dans la vue brute de l'image { $frame } : son unité y manque ou n'y est pas détaillée.
hex-pick-raw = Ouvrez la vue brute et sélectionnez un élément pour afficher ses octets.
status-conformance = Conformité vidéo : { $state }
status-conformance-off = pas contrôlée
status-conformance-waiting = contrôle en attente
status-conformance-running = contrôle en cours
status-conformance-cancelled = contrôle interrompu
status-conformance-failed = contrôle en échec
status-conformance-unread = état illisible
status-conformance-no-params = paramètres illisibles
status-conformance-no-params-tip = Aucun jeu de paramètres lisible dans cette vidéo.
status-conformance-tip = Messages de conformité du rapport pour la vidéo sélectionnée (normes seulement).
status-conformance-launch = Pour l'obtenir : « Lancer le contrôle », en haut de la fiche.
status-conformance-relaunch = Pour l'obtenir : « Relancer le contrôle », en haut de la fiche.
status-conformance-open = Clic : ouvrir la fiche
report-check = Conformité vidéo
report-empty-unchecked-body = La vidéo n'a pas été contrôlée en entier : la raison est au-dessus.
data-open-sheet = Fiche ›
data-open-sheet-tip = Ouvrir la fiche en clair à la ligne « { $row } », avec son verdict
analysis-banner-remote = Contenu distant : ces analyses doivent relire tout le média, ce qui peut le télécharger.
analysis-banner-conformance-off = Contrôle de la vidéo : son lancement automatique est coupé (réglages).
analysis-banner-no-rule = Contrôle de la vidéo : toutes les règles de conformité sont coupées (réglages), seule la syntaxe serait contrôlée.
analysis-status-impossible = Analyses pas lancées : l'indexation s'est arrêtée avant la fin. Rouvrez le contenu pour l'indexer en entier.
sheet-col-label-tip = Paramètre de la vidéo, en clair
sheet-col-value-tip = Valeur lue dans le flux, dite en clair
sheet-col-raw-tip = Champs du flux et leur valeur codée
sheet-col-verdict-tip = Verdict du contrôle de conformité pour cette ligne
sheet-col-actions-tip = Message du rapport, champ de la vue brute
sheet-rules-all = règles de conformité
sheet-why-disabled-then = Les { $rules } étaient coupées lors de ce contrôle ; les réglages ont changé depuis.
sheet-wait-settings-changed = Contrôle pas lancé : les réglages ont changé depuis l'ouverture du contenu, où ils ne le lançaient pas.
sheet-nothing-yet = aucun défaut jusqu'ici
sheet-not-judged = séquence non jugée
sheet-rows-unjudged = { $n ->
    [one] { $n } non jugée
   *[other] { $n } non jugées
}
sheet-empty-running = Le contrôle de la vidéo pourra en dire la cause dans le rapport.
sheet-empty-no-cause = Le contrôle est fini, et le rapport n'a pas de message sur ces paramètres.
sheet-note-beyond = L'image courante est au-delà des séquences listées, trop nombreuses : la fiche montre la dernière séquence listée, pas celle de l'image.
analysis-banner-settings-changed = Contrôle de la vidéo : les réglages ont changé depuis l'ouverture du contenu, où ils ne le lançaient pas.
status-conformance-running-percent = contrôle en cours, { $percent } %
status-conformance-running-tip = Contrôle de la vidéo en cours : les nombres peuvent encore monter.
status-conformance-syntax = faute de syntaxe
status-conformance-syntax-tip = Une ligne de la fiche est en faute par un message de la famille Syntaxe du rapport, que les nombres ne comptent pas.
status-conformance-unread-tip = Les paramètres de la séquence de l'image courante n'ont pas pu être lus : rien n'y est jugé.

## Sous-familles du rapport et réglages de conformité (M8e, UI.CONF.REPORT.01, UI.CONF.SET.01)
report-sub-video-order = Ordre des unités
report-sub-video-order-tip = Présence et ordre des unités NAL (H.264, HEVC) ou des en-têtes (MPEG-2) dans chaque unité d'accès
report-sub-video-profile = Profil
report-sub-video-profile-tip = Outils utilisés permis par le profil déclaré
report-sub-video-level = Niveau
report-sub-video-level-tip = Taille, cadence, débit et tampons dans les limites du niveau et du tier
report-sub-video-output = Ordre de sortie
report-sub-video-output-tip = Réordonnancement des images, comparé à ce que le flux déclare
report-sub-video-systems = Systèmes
report-sub-video-systems-full = Systèmes (AUD et descripteur)
report-sub-video-systems-tip = Transport de la vidéo en TS (ISO/IEC 13818-1) : délimiteurs d'unité d'accès et descripteur vidéo de la PMT. Sans effet hors d'un TS
report-sub-video-dvb = DVB
report-sub-video-dvb-tip = Règles ETSI TS 101 154 : format, couleur, accès aléatoire. À activer dans les réglages, sans effet hors d'un TS
report-sub-video-hdr = HDR
report-sub-video-hdr-tip = Cohérence du transfert PQ ou HLG avec les primaires et les métadonnées HDR
report-sub-video-pass = Contrôle
report-sub-video-other = Autres
report-sub-video-other-tip = Messages de l'indexation, de la lecture d'un MP4 et du déroulement du contrôle
report-sub-video-timing = Timing
report-sub-video-timing-tip = Dérive des horodatages : marge avant décodage, cadence, écart audio/vidéo
report-sub-video-buffer = Buffer
report-sub-video-buffer-tip = Débordement ou vidage des buffers du décodeur (T-STD, CPB, DPB, VBV)
report-see-timing = Voir dans Timing
report-see-timing-tip = Ouvre l'onglet Timing centré sur ce défaut
report-subfamily-video-tip = Choisir les sous-familles montrées ; les comptes et l'export suivent
report-subfamily-none = Aucune
report-subfamily-all-tip = Tout cocher ou tout décocher
report-empty-no-subfamily = Aucune sous-famille cochée
report-empty-no-subfamily-body = Cochez au moins une case dans « Sous-famille » pour voir ses messages.
set-sec-conformance = Conformité vidéo
set-sec-conformance-desc = Contrôle des vidéos H.264, HEVC et MPEG-2 selon leurs normes. Les verdicts de la fiche et les messages du rapport viennent de ces règles.
set-conf-grp-check = Contrôle
set-conf-auto = Contrôler la conformité après l'indexation
set-conf-auto-tip = Lit toute la vidéo, en arrière-plan ; peut être interrompu. Un contenu distant ou des analyses « À la demande » attendent toujours une demande
set-conf-grp-rules = Sous-familles du rapport (Vidéo)
set-conf-dvb = DVB (ETSI TS 101 154)
set-conf-dvb-note = DVB est décochée par défaut : à activer pour une diffusion DVB. Sans effet hors d'un Transport Stream (MP4, fMP4, flux élémentaire).
set-conf-note = Vaut pour le prochain contrôle ; « Relancer le contrôle », dans la fiche, le refait tout de suite.
set-sec-timing = Timing et buffers
set-sec-timing-desc = Dérive des horodatages et simulation des buffers du décodeur (T-STD, CPB, DPB, VBV), affichées dans l'onglet Timing. Sans modèle déclaré dans le flux, le buffer est estimé et ne produit jamais d'erreur.
set-timing-grp-drift = Dérive
set-timing-threshold = Seuil de dérive
set-timing-threshold-tip = Marge avant décodage, écart à la cadence ou écart audio/vidéo à partir duquel un défaut « Timing » est signalé, de 0 à { $max } ms
set-timing-threshold-note = À 0, trois règles sont coupées : marge basse, écart à la cadence et écart audio/vidéo. Une image qui arrive après son décodage reste signalée.
set-timing-grp-pass = Contrôle des buffers
set-timing-launch = Lancer le contrôle
set-timing-launch-tip = Lecture du flux entier, en arrière-plan et annulable ; ce qui est calculé reste affiché
set-timing-on-open = À l'ouverture de l'onglet
set-timing-after-index = Après l'indexation
set-timing-timing-tip = Marge avant décodage, marches de cadence, écart audio/vidéo
set-timing-buffer-tip = Débordement ou vidage des buffers du décodeur
set-timing-buffer-note = Un buffer estimé (MP4 sans HRD) donne des messages d'information, jamais d'erreur.
set-timing-note = Le seuil s'applique tout de suite aux courbes et aux messages de timing, sans relire le fichier. Pour les buffers déjà contrôlés, utilisez « Contrôler à nouveau » dans l'onglet Timing.
sheet-pass-stale-on = Réglages changés depuis ce contrôle : { $on }, activées depuis, n'ont pas été jugées.
sheet-pass-stale-off = Réglages changés depuis ce contrôle : { $off }, coupées depuis, comptent encore dans les verdicts et le rapport.
sheet-pass-stale-both = Réglages changés depuis ce contrôle : { $on }, activées depuis, n'ont pas été jugées ; { $off }, coupées depuis, comptent encore dans les verdicts et le rapport.
sheet-empty-cause-beyond = Le contrôle est fini. La cause n'a pas été trouvée parmi les { $count } premiers messages du rapport sur des paramètres ; elle peut être dans les suivants.
sheet-empty-cause-muted = Le contrôle est fini. Aucun message listé n'en donne la cause ; elle peut être parmi les messages en sourdine, comptés sans être listés.
analysis-banner-settings-changed-all = Les réglages ont changé depuis l'ouverture du contenu, où ils ne lançaient pas ces analyses.
shortcuts-sheet-field = Ligne de la fiche : aller au champ
shortcuts-sheet-message = Ligne de la fiche ou élément en faute : aller au message
set-conf-dvb-tip = Règles ETSI TS 101 154 : format, couleur, accès aléatoire. Sans effet hors d'un TS
sheet-running-stale-on = Réglages changés depuis son départ : { $on }, activées depuis, n'y sont pas jugées.
sheet-running-stale-off = Réglages changés depuis son départ : { $off }, coupées depuis, comptent encore dans les verdicts et le rapport.
sheet-running-stale-both = Réglages changés depuis son départ : { $on }, activées depuis, n'y sont pas jugées ; { $off }, coupées depuis, comptent encore dans les verdicts et le rapport.
tree-check-reading = contrôle fini, résultat en cours de lecture
tree-check-other = contrôle fini, résultat donné quand la vidéo est sélectionnée
sheet-gaps = { $n ->
    [one] { $n } règle non jugée
   *[other] { $n } règles non jugées
} ({ $why })
sheet-gaps-some = vidéo non jugée en entier ({ $why })
sheet-capture-start = 1 image non jugée, sans effet sur le verdict : première image, coupée par le début de la capture
sheet-near-pmt = 1 image non jugée, sans effet sur le verdict : première image, commencée juste avant la table (PMT) qui déclare la vidéo
sheet-before-access = Images non jugées, sans effet sur le verdict : avant le premier point d'accès, leurs paramètres n'ont pas été reçus
sheet-raw-container = déclaré par le conteneur
sheet-reopen = Rouvrir le fichier
sheet-reopen-tip = Ouvre de nouveau le fichier et l'indexe : ses analyses repartent de zéro
sheet-note-before = Image reçue avant les premiers paramètres : fiche de la séquence qui suit.
report-check-others = { $done ->
    [one] { $done } vidéo sur { $total } contrôlée.
   *[other] { $done } vidéos sur { $total } contrôlées.
}
report-check-others-cancelled = { $done ->
    [one] Contrôle interrompu : { $done } vidéo sur { $total } contrôlée.
   *[other] Contrôle interrompu : { $done } vidéos sur { $total } contrôlées.
}
report-empty-gaps = Pas tout jugé : { $gaps }.
report-timing-off = Timing et buffers pas encore analysés : l'onglet Timing permet de lancer leur analyse.
report-timing-index = Timing et buffers pas analysés : l'indexation s'est arrêtée avant la fin. Rouvrez le contenu pour l'indexer en entier.
report-timing-stale = Timing et buffers pas jugés : le fichier a été réécrit depuis son ouverture, rouvrez-le pour l'analyser à nouveau.
report-timing-running = Analyse de timing en cours : ses défauts arriveront ici.
report-timing-cancelled = Analyse de timing interrompue à { $percent } % : l'onglet Timing permet de la relancer.
report-timing-failed = Analyse de timing en échec à { $percent } % : l'onglet Timing en donne la raison et permet de la relancer.
report-timing-gaps = Timing et buffers : { $gaps }.
report-timing-unjudged = Timing et buffers : rien n'a pu être jugé.
report-buffers-off = Buffers pas encore contrôlés : l'onglet Timing permet de les contrôler.
report-buffers-index = Buffers pas contrôlés : l'indexation s'est arrêtée avant la fin. Rouvrez le contenu pour l'indexer en entier.
report-buffers-waiting = Contrôle des buffers en attente : il démarre seul, après les analyses en cours.
report-buffers-decode-mode = Contrôle des buffers en attente de la première image décodée : elle dit si l'analyse du transport part seule, et celle-ci passe avant.
report-buffers-running = Contrôle des buffers en cours : ses défauts arriveront ici.
report-buffers-cancelled = Contrôle des buffers interrompu à { $percent } % : l'onglet Timing permet de le relancer.
report-buffers-failed = Contrôle des buffers en échec à { $percent } % : l'onglet Timing en donne la raison et permet de le relancer.
report-buffers-rules = Les règles ont changé dans les réglages depuis le contrôle des buffers : l'onglet Timing permet de le relancer.
report-empty-timing-one = Seule la vidéo choisie est comptée ici : chaque vidéo a son verdict dans l'onglet Timing.
report-timing-unplaced = Ce message n'a pas de place sur le graphe : il ne cite ni image, ni défaut listé. L'onglet Timing est ouvert sur sa vidéo.

## Onglet Timing (M8f, TimingView.dc.html)

tab-timing = Timing
tab-timing-tip = Marge avant décodage, régularité des images et écart audio/vidéo dans le temps
shortcuts-group-timing = Onglet Timing
timing-tools = Outils de l'onglet Timing
timing-video = Vidéo
timing-video-tip = Vidéo dont le timing est montré
timing-audio = Audio
timing-audio-tip = Piste audio comparée à la vidéo
timing-audio-none = aucun
timing-zoom = Zoom sur le temps
timing-zoom-all = tout le fichier
timing-zoom-all-label = Montrer tout le fichier
timing-zoom-all-tip = Fenêtre de temps montrée par tous les graphes. Un clic remontre tout le fichier.
timing-zoom-span = De { $from } à { $to }.
timing-zoom-in = Zoom avant sur le temps
timing-zoom-in-tip = Montre moins de temps, en gardant l'image courante. Aussi à la molette sur un graphe.
timing-zoom-out = Zoom arrière sur le temps
timing-zoom-out-tip = Montre plus de temps. Aussi à la molette sur un graphe.
timing-nav = Défauts de timing
timing-prev = Défaut précédent
timing-prev-tip = Choisit le défaut précédent et le montre sur les graphes
timing-next = Défaut suivant
timing-next-tip = Choisit le défaut suivant et le montre sur les graphes
timing-position = défaut { $at } / { $count }
timing-position-none = { $n ->
    [one] { $count } défaut
   *[other] { $count } défauts
}
timing-status = Valeurs à l'image courante
timing-status-tip = Instant et valeurs de l'image courante. Écart de cadence et A/V sont ceux de la petite tranche de temps qui la contient ; zoomer les affine.
timing-read-about = Instant approché (≈) : l'instant exact n'est pas connu, car l'analyse n'est pas finie ou les horodatages de l'image ne le donnent pas.
timing-read-broken = Une rupture tombe dans la tranche de temps de cette image : ses valeurs mêlent les deux côtés, donc l'écart de cadence et A/V ne sont pas donnés.
timing-read-none = image courante non située
timing-read-picture = image { $n } (affichage), { $d } (décodage)
timing-read-picture-short = image { $n } (affich.), { $d } (déc.)
timing-read-margin = marge { $v } ms
timing-read-no-margin = marge inconnue
timing-read-why = Marge inconnue : { $why }.
timing-read-unsure = Marge donnée mais non jugée : { $why }.
timing-read-cadence = écart de cadence { $v } ms
timing-read-av = A/V { $v } ms
timing-read-range = { $min } à { $max }
timing-ms = { $v } ms
timing-s = { $v } s
timing-drift = Dérive
timing-drift-tip = Marge avant décodage, écart à la cadence et écart audio/vidéo, en millisecondes. Une courbe plate est régulière.
timing-buffer = Buffer
timing-buffer-tip = Mémoires où le décodeur garde les données avant de les décoder. Trop vides, l'image arrive trop tard ; trop pleines, des données sont perdues.
timing-defects = Défauts
timing-defects-count = Défauts ({ $count })
timing-defects-tip = Défauts de timing trouvés, chacun avec son début, sa durée et sa pire valeur.
timing-fold-tip = Un clic replie ou déplie ce panneau.
timing-max = Agrandir le panneau { $panel }
timing-max-tip = Donne toute la hauteur à ce panneau ; les autres gardent leur en-tête
timing-restore-tip = Rend leur place aux autres panneaux
timing-margin = marge avant décodage
timing-margin-tip = Temps entre l'arrivée complète d'une image et l'instant prévu pour la décoder (DTS). Sous zéro, l'image arrive trop tard, sauf à 0,012 ms près : c'est la précision permise aux horodatages.
timing-cadence = écart de cadence
timing-cadence-to = écart à { $rate } images/s
timing-cadence-tip = Écart entre l'heure d'affichage (PTS) d'une image et celle qu'elle aurait à cadence régulière. Au-dessus de zéro, l'image s'affiche trop tard ; en dessous, trop tôt.
timing-cadence-declared = Référence : { $rate } images/s, déclarée par le flux.
timing-cadence-recognised = Référence : { $rate } images/s, cadence usuelle reconnue d'après les PTS, hors images absentes.
timing-cadence-measured = Référence : { $rate } images/s, mesurée sur le flux lui-même, hors images absentes : elle ne peut pas montrer une dérive lente.
timing-cadence-varies = La cadence change au cours du fichier ; celle-ci est celle de sa plus longue partie sans rupture.
timing-av = écart audio/vidéo
timing-av-tip = Avance prise ou perdue par la vidéo sur l'audio depuis le début, d'après la durée de ce qui a été reçu. Un écart n'est pas la preuve d'une désynchronisation à l'écoute : une image absente ou une cadence mal déclarée le crée aussi, même si les PTS sont justes.
timing-na-margin = Pas de marge avant décodage : { $why }.
timing-na-cadence = Pas d'écart de cadence : { $why }.
timing-na-av = Pas d'écart audio/vidéo : { $why }.
timing-why-no-arrival = ce format n'a pas d'heure d'arrivée (elle vient des PCR d'un flux de transport)
timing-why-no-timestamps = les images n'ont pas d'horodatage
timing-why-too-few-pictures = trop peu d'images pour mesurer
timing-why-variable-rate = cadence variable, image absente plus tôt dans la suite ou forte gigue
timing-why-no-audio = aucune piste audio à comparer
timing-why-unknown-level = le niveau du flux est inconnu
timing-why-unknown-rate = la cadence n'est ni déclarée ni reconnue
timing-why-encrypted = le contenu est chiffré
timing-why-loss = des paquets sont peut-être perdus, ou un raccord n'est pas signalé
timing-why-not-copied = une partie n'est pas dans la copie locale
timing-why-damaged = des octets de l'image sont perdus
timing-why-before-access = avant le premier point d'accès, comme au début de toute capture
timing-why-access-late = aucun point d'accès dans les 10 premières secondes
timing-why-before-pcr = avant la première horloge (PCR), l'heure d'arrivée est inconnue
timing-why-after-last-pcr = après la dernière horloge (PCR), l'heure d'arrivée est estimée
timing-why-pcr-absent = l'horloge (PCR) manque pendant plus d'une seconde
timing-why-clock-break = l'horloge fait un saut à cet endroit
timing-why-too-many-segments = l'horloge est coupée trop souvent pour dater les images
timing-why-no-stamp = des images n'ont pas d'horodatage à elles
timing-why-unknown-duration = la durée d'affichage d'une image d'avant est inconnue
timing-why-unknown-byte = la fin exacte de l'image dans son paquet n'est pas connue
timing-why-second-field = l'instant de décodage du second champ n'est pas écrit dans le flux
timing-why-picture-24h = le flux annonce des images de 24 heures, qui peuvent se passer d'horodatage
timing-why-low-delay = le flux déclare un faible délai, qui permet à une image d'arriver après son instant de décodage
timing-why-trick-mode = le flux est en lecture spéciale (ralenti, avance rapide), qui permet à une image d'arriver après son instant de décodage
timing-why-backlog = trop de données attendaient dans la simulation, qui est repartie d'un buffer vide
timing-why-no-schedule = le flux annonce des délais (HRD ou vbv_delay), mais ils manquent ou sont illisibles
timing-why-before-buffering = avant la première SEI buffering_period, qui fixe les instants du HRD, comme au début de toute capture
timing-why-buffering-late = la première SEI buffering_period, qui fixe les instants du HRD, vient plus de 10 s après le début, ou à un moment inconnu
timing-why-hrd-delay = le délai de retrait du HRD (cpb_removal_delay) n'avance pas ou repart de 0, ou les valeurs du HRD sont démesurées
timing-why-decoding-unit = le HRD est déclaré par unité de décodage, et seul celui par image est simulé
timing-why-unknown-size = la taille exacte des images est inconnue dans ce conteneur, et le résultat en dépend
timing-why-stream-edge = l'image d'avant la première, ou celle d'après la dernière, est inconnue
timing-why-sequence-edge = une séquence commence ou finit au milieu du flux, ou le contrôle reprend après une perte
timing-why-unreadable = des en-têtes d'image, ou les paramètres qu'ils citent, manquent ou sont illisibles
timing-why-unknown-refs = des images dépendent de références d'avant le début ou d'avant une perte
timing-why-mixed-delays = vbv_delay donne un délai pour certaines images et aucun (0xFFFF) pour d'autres
timing-why-removal-late = en faible délai, une image sort du VBV plus tard que prévu, et les instants suivants ne sont plus sûrs
timing-why-level-limit = la limite de débit ou de buffer du niveau déclaré n'est pas utilisable
timing-why-nothing-declared = le débit ou la taille de buffer déclarés sont nuls
timing-why-rate-too-high = le débit déclaré dépasse dix fois celui du niveau, donc il est sans doute faux
timing-why-buffer-too-large = le buffer déclaré est plus grand que le maximum du niveau, et la norme ne définit plus le modèle
timing-why-unknown-schedule = le descripteur désigne un CPB (target_schedule_idx) que le flux ne déclare pas
timing-why-several-cpbs = le flux déclare plusieurs CPB, et rien ne dit lequel le transport suit
timing-why-no-clock = le HRD est déclaré sans son horloge (num_units_in_tick et time_scale)
timing-why-extreme = les valeurs du HRD sont démesurées, et ne se calculent pas exactement
timing-why-dpb-too-large = le DPB déclaré dépasse 16 images, le maximum de la norme
timing-why-no-rate = ni horodatage ni cadence déclarée, donc les images n'ont pas d'instant
timing-why-unknown-profile = l'analyse ne connaît pas les limites de débit et de buffer de ce profil
timing-why-mpeg1 = la vidéo est en MPEG-1, dont le buffer n'est pas simulé
timing-why-maybe-still = une image est peut-être fixe, avec droit à 60 s dans les buffers, mais la PMT ne le dit pas
timing-why-no-hrd = le flux ne déclare pas de HRD, ce qui n'est pas une erreur
timing-why-no-sei = le flux déclare un HRD, mais pas les SEI qui en donnent les instants
timing-why-unknown-fill = le flux ne dit pas combien de données le VBV contient (vbv_delay = 0xFFFF), et on ne le sait que lorsqu'il est plein à coup sûr
timing-why-start-lost = le début de l'image est perdu : elle n'est pas jugée, et ne sert pas à juger les autres
timing-why-capture-start = première image, coupée par le début de la capture : rien ne manque au flux
timing-why-before-pmt = le début de l'image est avant la table (PMT) qui déclare la vidéo, et n'a pas été lu : l'image n'est pas jugée, et ne sert pas à juger les autres
timing-why-near-pmt = le début de l'image est avant la table (PMT) qui déclare la vidéo, reçue moins de 0,5 s après le début de la capture : c'est normal, et rien ne manque au flux
timing-why-other = raison que cette version ne sait pas nommer
timing-break-tip = { $cause }, à { $at }. Les courbes s'arrêtent et repartent : rien ne les relie.
timing-cut = Aucune courbe à ce zoom : chaque point contient une rupture, et le tracer relierait deux parties sans rapport.
timing-cut-zoom = Zoomer
timing-breaks-more = { $n ->
    [one] Seules les { $shown } premières ruptures de cette fenêtre portent un repère ; { $count } autre est dessinée sans explication. Zoomer la montre.
   *[other] Seules les { $shown } premières ruptures de cette fenêtre portent un repère ; { $count } autres sont dessinées sans explication. Zoomer les montre.
}
timing-break-pcr-discontinuity = Discontinuité d'horloge (PCR) annoncée par le flux
timing-break-pcr-pid = Le PID qui porte l'horloge (PCR) a changé
timing-break-pcr-anomaly = Saut d'horloge (PCR) non annoncé
timing-break-pts-discontinuity = Saut des horodatages (PTS)
timing-break-loss = Paquets perdus, ou raccord non signalé
timing-break-period = Nouvelle période du manifeste
timing-break-init = Nouveau segment d'initialisation
timing-break-other = Rupture de l'axe de temps
timing-threshold = seuil { $ms } ms
timing-threshold-tip = Marge sous laquelle l'analyseur avertit. C'est un réglage : aucune norme ne fixe cette valeur.
timing-drift-alt = Graphe dans le temps : { $curves }. Les valeurs à l'image courante se lisent dans la barre d'outils.
timing-stats = { $curve } { $min } à { $max } ms
timing-stats-tip = Chiffres de la fenêtre de temps montrée, à 100 ms près : le plus petit ou le plus grand peut venir d'une image juste en dehors, même de l'autre côté d'une rupture. La pente dit de combien l'écart change par heure.
timing-stats-none = aucune valeur dans cette fenêtre
timing-reading = lecture…
timing-slope = pente { $v } ms/h
timing-slope-running = pente non calculée : analyse en cours
timing-slope-stopped = pente non calculée : analyse pas terminée
timing-slope-unjudged = pente non calculée : aucune image n'a pu être jugée
timing-slope-measured = pente non calculée : cadence mesurée sur le flux
timing-slope-short = pente non calculée : moins de 10 s sans rupture
timing-slope-none = pente non calculée
timing-step = plus grand saut { $v } ms
timing-partial = valeurs incomplètes
timing-partial-why = valeurs incomplètes : { $why }
timing-pictures = { $n ->
    [one] { $count } image
   *[other] { $count } images
}
timing-worst = au pire { $v } ms
timing-worst-bytes = au pire { $v } octets
timing-worst-bits = au pire { $v } bits
timing-ep-margin-low = Marge avant décodage sous le seuil de { $threshold } ms
timing-ep-pts-before-dts = Affichage prévu avant le décodage (PTS avant DTS)
timing-ep-dts-not-increasing = Instants de décodage (DTS) qui n'avancent pas
timing-ep-dts-without-pts = DTS écrit sans PTS
timing-ep-dts-redundant = DTS écrit alors qu'il est égal au PTS
timing-ep-pts-missing = PTS absent là où il est attendu
timing-ep-cadence-drift = Écart progressif à la cadence
timing-ep-cadence-step = Saut de PTS
timing-ep-av-drift = Écart audio/vidéo qui change
timing-ep-late = Image arrivée après son instant de décodage (DTS)
timing-ep-tb-overflow = Débordement du buffer de transport (TB)
timing-ep-mb-overflow = Débordement du buffer de multiplexage (MB)
timing-ep-eb-overflow = Débordement du buffer de la vidéo (EB)
timing-ep-eb-underflow = Image incomplète dans le buffer de la vidéo (EB) à son décodage
timing-ep-mb-underflow = Données absentes du buffer de multiplexage (MB)
timing-ep-tb-not-empty = Buffer de transport (TB) jamais vide pendant plus d'une seconde
timing-ep-mb-not-empty = Buffer de multiplexage (MB) jamais vide pendant plus d'une seconde
timing-ep-delay = Séjour trop long dans les buffers
timing-ep-au-too-large = Image plus grosse que le buffer de la vidéo (EB)
timing-ep-cpb-overflow = CPB déclaré en débordement
timing-ep-cpb-underflow = CPB déclaré en assèchement
timing-ep-cpb-initial-delay = Délai initial du CPB incohérent
timing-ep-cpb-initial-range = Délai initial du CPB hors limites
timing-ep-cpb-initial-alt-range = Délai initial alternatif du CPB hors limites
timing-ep-hrd-dts = DTS en désaccord avec le HRD
timing-ep-hrd-pts = PTS en désaccord avec le HRD
timing-ep-hrd-output = Sortie irrégulière selon le HRD
timing-ep-estimated-underflow = Buffer estimé vide trop tôt
timing-ep-dpb-overflow = Trop d'images à garder dans le DPB
timing-ep-vbv-overflow = VBV en débordement
timing-ep-vbv-underflow = VBV en assèchement
timing-ep-vbv-rate = Débit d'entrée du VBV trop élevé
timing-ep-other = Défaut { $id }
timing-defect-tip = { $start } · { $meta }. Un clic choisit ce défaut et ouvre sa piste de solution.
timing-graph = Voir sur le graphe
timing-graph-tip = Zoome tous les graphes sur ce défaut
timing-picture = Aller à l'image
timing-picture-tip = Va à la pire image du défaut, { $n } (ordre de décodage, à partir de 0)
timing-message = Voir le message
timing-message-tip = Montre le message de ce défaut dans le rapport
timing-message-muted-tip = Au-delà du seuil de sourdine : compté, pas listé au rapport
timing-message-gone = Ce message n'est plus dans le rapport.
timing-hint = Piste possible :
timing-pages = { $from } à { $to } sur { $listed }
timing-pages-cut = { $from } à { $to } sur les { $listed } défauts listés, dont le pire de chaque sorte ; { $total } en tout
timing-group = { $title } ({ $count })
timing-page-prev = Page précédente
timing-page-next = Page suivante
timing-gaps = { $n ->
    [one] { $n } règle non jugée en entier : { $why }
   *[other] { $n } règles non jugées en entier : { $why }
}
timing-mainly = { $why } (raison principale)
timing-note-edge = { $n ->
    [0] Des images ne sont pas jugées, sans effet sur le verdict : { $why }.
    [one] { $count } image non jugée, sans effet sur le verdict : { $why }.
   *[other] { $count } images non jugées, sans effet sur le verdict : { $why }.
}
timing-note-exempt = { $n ->
    [one] { $count } règle sans objet : { $why }.
   *[other] { $count } règles sans objet : { $why }.
}
timing-pending = Analyse pas terminée
timing-reread = L'onglet n'a pas pu être relu, il peut être en retard : { $reason }
timing-rules-off = Aucun contrôle : les règles de timing et de buffer sont coupées dans les réglages.
timing-rules-timing-off = Les règles de timing sont coupées dans les réglages.
timing-rules-buffer-off = Les règles de buffer sont coupées dans les réglages.
timing-threshold-off = La marge n'est pas contrôlée : son seuil est à 0 dans les réglages.
timing-none = Aucun défaut de timing.
timing-none-but = Aucun défaut trouvé, mais { $gaps }.
timing-none-judged = Aucun défaut trouvé, mais rien n'a pu être jugé.
timing-none-all = Aucun défaut de timing ni de buffer.
timing-none-buffers = Aucun défaut de buffer.
timing-unmeasured = Timing non mesuré : { $why }.
timing-estimate-unjudged = CPB seulement estimé : il n'est pas jugé.
timing-first-access = Il n'y a aucun point d'accès avant { $s } s : un décodeur ne peut pas commencer plus tôt. Les images d'avant ne sont pas jugées.
timing-no-access = Aucune image n'est un point d'accès : rien n'indique où un décodeur peut commencer la lecture. C'est une information, sans effet sur le verdict.
timing-no-video = Pas de vidéo
timing-no-video-body = Le timing se mesure sur les images d'une vidéo, et ce contenu n'en montre aucune.
timing-stale = Le fichier a été réécrit depuis son ouverture : ces mesures ne valent plus. Rouvrez-le pour l'analyser à nouveau.
timing-pass-waiting = L'analyse de timing démarre seule, dès que l'indexation et les analyses en cours lui laissent la place.
timing-pass-running = Analyse de timing en cours : { $percent } %. Les courbes avancent avec elle.
timing-pass-cancelled = Analyse de timing interrompue à { $percent } % : la suite du fichier n'est pas jugée.
timing-pass-failed = Analyse de timing en échec à { $percent } %.
timing-pass-failed-why = Analyse de timing en échec à { $percent } % : { $reason }
timing-launch = Lancer l'analyse
timing-relaunch = Relancer l'analyse
timing-launch-tip = Lit les horodatages de tout le fichier pour tracer les courbes et chercher les défauts
timing-stop-tip = Arrête l'analyse de timing ; elle pourra être relancée
timing-wait-remote-media = Analyse de timing pas lancée : contenu distant, elle doit relire tout le média, ce qui peut le télécharger.
timing-wait-on-demand = Analyse de timing pas lancée : les analyses sont réglées sur « À la demande ».
timing-wait-index-incomplete = Analyse impossible : l'indexation s'est arrêtée avant la fin. Rouvrez le contenu pour l'indexer en entier.
timing-wait-other = Analyse de timing pas lancée.
timing-buffers-unchecked = Buffers non contrôlés
timing-buffers-impossible = Ce contenu ne permet pas de les contrôler. Rien ici ne dit donc s'ils débordent ou se vident.
timing-buffers-remote = Leur contrôle n'a pas été lancé : ce contenu est distant, et relire sa vidéo peut la télécharger en entier.
timing-buffers-behind = Leur contrôle attend la fin d'une autre tâche : { $job }.
timing-buffers-behind-index = Leur contrôle démarre après l'indexation.
timing-buffers-decode-mode = Leur contrôle attend la première image décodée : elle dit si l'analyse du transport part seule, et celle-ci passe avant.
timing-buffers-rules = Les règles ont changé dans les réglages depuis ce contrôle : ses défauts sont ceux des anciennes règles.
timing-buffers-stop-tip = Arrête le contrôle des buffers ; il pourra être relancé
timing-buffers-relaunch = Contrôler à nouveau
timing-buffers-off = Leur contrôle n'a pas été lancé : rien ne dit encore s'ils débordent ou se vident.
timing-buffers-waiting = Leur contrôle démarre dès que les analyses en cours lui laissent la place.
timing-buffers-running = Contrôle en cours : { $percent } %.
timing-buffers-cancelled = Contrôle interrompu à { $percent } %.
timing-buffers-failed = Contrôle en échec à { $percent } %.
timing-buffers-failed-why = Contrôle en échec à { $percent } % : { $reason }
timing-buffers-launch = Contrôler les buffers
timing-buffers-launch-tip = Rejoue l'arrivée des données pour savoir si les buffers du décodeur débordent ou se vident
timing-buffers-undone = non contrôlé
timing-buffers-undone-running = pas encore calculé
timing-buffers-rewritten = Le fichier a été réécrit depuis son ouverture : ce qui est montré ici ne vaut plus. Rouvrez-le pour contrôler ses buffers.
timing-buffers-cancelled-curves = Contrôle interrompu à { $percent } % : les courbes s'arrêtent là, et leurs défauts ne sont pas cherchés.
timing-buffers-none = Aucun buffer n'a pu être simulé.
timing-buffers-none-why = Aucun buffer n'a pu être simulé : { $list }.
timing-buffers-gaps = Contrôle incomplet : { $gaps }.
timing-buffers-no-band = Aucun buffer coché.
timing-model = Modèle de buffer
timing-model-tip = Un seul contrôle calcule tous les modèles : en changer ne relit pas le fichier.
timing-model-missing = Modèles sans courbe ici : { $list }.
timing-model-faulty = { $name } · en défaut
timing-model-faults = { $n ->
    [one] Défauts dans un autre modèle : { $list }.
   *[other] Défauts dans d'autres modèles : { $list }.
}
timing-model-cpb = CPB { $hrd ->
    [nal] NAL
   *[vcl] VCL
} · test { $index }
timing-model-cpb-estimated = CPB estimé
timing-model-sizes = { $name }, remplissage estimé
timing-band-sizes = { $name } (estimé)
timing-sizes-estimated = Remplissage estimé : ce format réécrit le découpage des images, dont la taille d'origine n'est connue qu'à peu près. Un défaut de très peu peut venir de là.
timing-tstd-tip = Décodeur de référence d'un flux de transport (norme H.222.0) : trois buffers à la suite, TB, MB puis EB.
timing-tb-tip = Buffer de transport (TB) : 512 octets, qui reçoivent chaque paquet de la vidéo et se vident vers MB. Il se remplit et se vide sans cesse, c'est normal ; il ne doit pas déborder.
timing-mb-tip = Buffer de multiplexage (MB) : il absorbe l'irrégularité du multiplexage avant EB. S'il déborde, la vidéo arrive trop vite ou trop groupée.
timing-eb-tip = Buffer de la vidéo (EB) : les images codées y attendent leur décodage, et chacune en sort d'un coup à son DTS. Une image encore incomplète à cet instant est arrivée trop tard.
timing-cpb-tip = Buffer d'images codées (CPB) du décodeur de référence de H.264 et HEVC, selon le débit, la taille et les délais que le flux déclare (HRD).
timing-cpb-estimated-tip = Buffer d'images codées (CPB) estimé : le flux ne donne pas de quoi simuler le vrai, donc le débit et la taille sont des hypothèses. Il indique une tendance, jamais une erreur.
timing-dpb-tip = Buffer d'images décodées (DPB) : images gardées pour servir de référence ou pour attendre leur affichage. Il se compte en images.
timing-vbv-tip = Buffer du décodeur de référence de MPEG-2 (VBV) : il se remplit au débit déclaré, et chaque image en sort d'un coup à son décodage. Sans délai dans le flux (vbv_delay = 0xFFFF), son contenu est inconnu au départ : la courbe commence quand il est connu avec certitude.
timing-size = Taille maximale (tireté) : { $v }
timing-size-varies = Taille maximale (tiretés) : de { $min } à { $max } selon les moments du flux, et le pourcentage est celui de la plus grande
timing-size-pending = Taille maximale connue à la fin du contrôle
timing-unit = Échelle des buffers
timing-unit-bits = bits
timing-unit-pictures = images
timing-unit-tip = Change seulement l'écriture des valeurs. Avec %, 100 % est la taille maximale de chaque buffer.
timing-unit-pending-tip = Pas de pourcentage tant que la taille du buffer n'est pas connue.
timing-pct = { $n } %
timing-pct-low = < 1 %
timing-fill = { $name } { $min } à { $max }
timing-fill-pictures = { $name } { $min } à { $max } { $n ->
    [one] image
   *[other] images
}
timing-fill-tip = Remplissage le plus bas et le plus haut dans la fenêtre de temps montrée, à 100 ms près.
timing-fill-estimated-tip = Remplissage estimé le plus bas et le plus haut dans la fenêtre de temps montrée, à 100 ms près.
timing-buffer-alt = Graphe du remplissage de { $name } dans le temps. { $size }. La valeur à l'image courante se lit dans la barre d'outils.
timing-mark-several = { $count } défauts trop proches pour se distinguer à ce zoom ; le pire :
timing-mark-estimated = C'est une information, d'après un buffer estimé.
timing-mark-cpbs = Il concerne un des CPB déclarés, pas forcément celui-ci : son message dit lequel.
timing-estimate-title = Estimé.
timing-estimate-level = Hypothèses : { $rate } et { $size }, valeurs par défaut de son niveau ; délai de départ de { $delay } s.
timing-estimate-named = Hypothèses : { $rate } et { $size }, valeurs par défaut de son niveau ({ $level }) ; délai de départ de { $delay } s.
timing-estimate-declared = Hypothèses : { $rate } et { $size }, déclarés par le flux ; délai de départ de { $delay } s.
timing-estimate-varies = Elles changent plus loin dans le flux.
timing-estimate-pending = Les hypothèses seront connues à la fin du contrôle.
timing-estimate-tip = Le flux ne donne pas de quoi simuler son vrai buffer : celui-ci est estimé. Un creux y est l'effet d'un pic de débit ; c'est une information, pas une erreur. Ce modèle ne déborde jamais.
timing-fine = Images décodées dans la fenêtre
timing-fine-tip = Image { $n } (ordre de décodage, à partir de 0), type { $kind }, retirée à { $at }. Un clic y va.
timing-fine-some = Faute de place, une image sur { $n } a son numéro.
timing-fine-unread = Le détail image par image n'a pas pu être relu dans le fichier : les courbes sont à 100 ms près.
timing-read-fill = { $name } { $v }
timing-read-fill-tip = Le remplissage d'un buffer est donné juste avant que l'image en sorte ; à grande échelle, c'est l'étendue de la petite tranche de temps qui la contient.
timing-read-fill-estimated = Le remplissage donné est celui d'un buffer estimé.
