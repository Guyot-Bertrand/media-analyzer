# Textes de l'interface (identifiants Fluent) — catalogue fr.
# Mêmes clés, mêmes attributs et mêmes variables dans en/ui.ftl (vérifié par les tests de
# app/src/i18n) ; aucun identifiant commun avec engine.ftl. Les libellés des vues s'ajoutent au fil
# des tâches de composants, extraits des dictionnaires L.fr des maquettes.

## Actions communes
action-cancel = Annuler
action-close = Fermer
action-retry = Réessayer

## Langue
lang-label = Langue
lang-tip = Langue de l’interface (Ctrl+Maj+L) — appliquée à chaud
lang-system = Langue du système
lang-fr = Français
lang-en = English

## Infobulles des termes normatifs (le terme lui-même n'est jamais traduit)
term-pic_order_cnt_lsb = Bits de poids faible du compteur d’ordre de présentation (POC) de l’image
term-Continuity_count_error = Compteur de continuité incorrect (TR 101 290, indicateur 1.4)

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
err-invalid-request = Requête refusée : champ « { $field } » incorrect.
err-cancelled = Opération annulée.
err-io-truncated = Le fichier a été tronqué pendant la lecture.
err-io-modified = Le fichier a été modifié pendant la lecture.
err-io-discarded = Les données de travail du fichier ont été supprimées (fichier fermé).
err-io-not-found = Fichier ou dossier introuvable.
err-io-access-denied = Accès refusé : droits insuffisants sur le fichier ou son dossier.
err-io-other = Le fichier n’a pas pu être lu ou écrit.
err-io-is-directory = Le chemin désigne un dossier : choisissez un nom de fichier.
err-not-decodable-before-first-rap = Image non décodable : elle précède le premier point d’accès aléatoire.
err-not-decodable-leading-of-first-rap = Image non décodable : elle dépend d’images absentes, avant le premier point d’accès aléatoire.
err-not-decodable-broken-link = Image non décodable : elle dépend d’images remplacées par un raccordement (lien rompu).
err-not-decodable-out-of-range = Image non décodable : numéro d’image hors du fichier.
err-not-decodable-other = Image non décodable.
err-decode = Le décodeur n’a pas pu rendre cette image.
err-unsupported-empty-file = Le fichier est vide : aucun contenu à analyser.
err-unsupported-unrecognized = Format non reconnu ou non pris en charge.
err-unsupported-no-video = Aucun flux vidéo dans ce fichier.
err-unsupported-no-transport = Analyse impossible : ce fichier n’est pas un flux de transport (flux élémentaire brut).
err-unsupported-not-reference-video = Alignement impossible : cette piste vidéo n’est la vidéo de référence d’aucun programme.
err-unsupported-codec = Codec ou profil vidéo non pris en charge par le décodeur.
err-unsupported-no-syntax = Syntaxe non disponible pour ce format de fichier.
err-unsupported-path-not-utf8 = Chemin du fichier non pris en charge : ce n’est pas du texte UTF-8.
err-unsupported-other = Opération non prise en charge pour ce fichier.
err-workspace = La base de travail n’a pas pu être créée ou utilisée.
err-internal = Erreur interne du moteur.

## Échecs du transport (pont ou enregistrements) : le détail technique n'est pas affiché
err-transport-disconnected = Connexion au moteur perdue.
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
menu-view-tip = Panneaux, thème, langue, décimal/hexadécimal
menu-analysis = Analyse
menu-analysis-tip = Lancer, interrompre ou relancer les analyses (bientôt)
menu-tools = Outils
menu-tools-tip = Découpe, extraction (versions suivantes)
menu-help = Aide
menu-help-tip = Raccourcis clavier, références normatives (bientôt)
toolbar-label = Barre d’outils
tb-open = Ouvrir…
tb-open-tip = Ouvrir un fichier TS ou ES brut : saisir son chemin
tb-recent = Récents
tb-recent-tip = Fichiers récents, réouverture instantanée si l’index est en cache
tb-export = Exporter la vue
tb-export-tip = Exporter le contenu de la vue courante en CSV ou texte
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
open-path-placeholder = Chemin d’un fichier TS ou ES brut
open-path-tip = Saisir le chemin complet d’un fichier, puis Entrée pour l’ouvrir
file-tip = Fichier ouvert : { $path }
key-shift = Maj

## Coque : emplacements, onglets et séparateurs (Main.dc.html)
views-label = Vues d’analyse
stream-selected = Flux sélectionné
stream-selected-tip = PID du flux sélectionné dans l’arbre de structure
tab-video = Vidéo
tab-video-tip = Image décodée, zoom, composantes Y/U/V et grilles
tab-syntax = Syntaxe
tab-syntax-tip = Syntaxe bit à bit des paramètres actifs et de l’access unit
tab-transport = Transport
tab-transport-tip = Indicateurs TR 101 290 priorités 1 et 2
tab-bitrate = Débits
tab-bitrate-tip = Débit dans le temps par PID
tab-unavailable-tip = Aucun fichier ouvert : vue indisponible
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
dlg-engine-title = Le moteur ne répond plus
dlg-failed-title = L’opération n’a pas abouti
dlg-choose-file = Choisir un autre fichier…
dlg-choose-file-tip = Fermer ce message et saisir le chemin d’un autre fichier
dlg-close-tip = Fermer ce message (Échap)
dlg-retry-tip = Retenter la connexion au moteur
view-retry-tip = Redemander les données de cette vue
