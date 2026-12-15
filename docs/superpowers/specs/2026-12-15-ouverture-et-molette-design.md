# Fenêtre « Ouvrir un fichier » et molette des vignettes — conception

Approuvée par le porteur le 2026-12-15 (retours de la revue de M6a, point de passage n° 3).

## Intention

Deux gênes relevées par le porteur en testant M6a sur le vrai moteur :

1. Ouvrir un fichier demande de taper son chemin (dialogue de saisie avec autocomplétion). Il faut
   pouvoir parcourir le disque et choisir le fichier.
2. La barre des vignettes est toujours centrée sur l'image courante : pour voir les images voisines,
   il faut changer d'image. La molette doit faire défiler les vignettes sans changer l'image
   courante.

## Approches (pour l'ouverture)

- **Fenêtre de navigation dans l'application** (retenue) : le pont liste un dossier, l'interface
  l'affiche. Testable (Vitest, Playwright), identique en navigateur et sous Tauri.
- **Dialogue natif ouvert par le pont** (`rfd`, portail XDG) : rien à dessiner, mais fenêtre hors
  du navigateur (parfois derrière), peu testable. Écartée pour M6a ; le dialogue natif de Tauri
  arrive en M6b, la fenêtre intégrée restant pour le mode navigateur.

## 1. Fenêtre « Ouvrir un fichier »

- **Points d'entrée** : bouton « Ouvrir… » de l'accueil, icône d'ouverture de la barre de titre,
  Ctrl+O (hors champ de saisie, aucune autre modale ouverte). Elle remplace le dialogue de saisie
  actuel (`OpenDialog`) ; un échec d'ouverture la rouvre sur le dossier du fichier, avec son
  chemin dans le champ (comportement actuel conservé).
- **Dossier de départ** : celui du dernier fichier ouvert (1er récent) s'il existe encore, sinon le
  dossier personnel.
- **Disposition** :
  - en haut, le champ de chemin avec l'autocomplétion actuelle (taper ou coller un chemin ; un
    dossier saisi y navigue, un fichier saisi s'ouvre) ;
  - fil d'Ariane cliquable du dossier courant ;
  - à gauche, raccourcis : dossier personnel, récents (fichiers de la liste des récents), racine ;
  - liste triable par nom, taille, date (clic sur l'en-tête, second clic inverse) ; dossiers en
    tête quel que soit le tri ; tri par défaut : nom croissant, comparaison naturelle sans casse.
- **Filtres** : par défaut, seuls les dossiers et les fichiers d'extension ouvrable : liste fixe
  de l'interface (`ts`, `m2ts`, `mts`, `tts`, `trp`, `h264`, `264`, `avc`, `h265`, `265`, `hevc`,
  `m2v`, `mpv`, `es`) plus les extensions mémorisées dans les réglages (`formats.extensions`),
  normalisées par `normalizeExtension`. Case « Tous les fichiers ». Fichiers cachés (`.…`)
  masqués, case « Fichiers cachés ». Choix des deux cases gardés dans les préférences de
  l'interface. Le moteur détecte le format par le contenu : le filtre n'est qu'une aide.
- **Clavier** : flèches haut/bas, Début/Fin, Page préc./suiv. ; Entrée ouvre un fichier ou entre
  dans un dossier ; Retour arrière remonte au parent (hors champ de chemin) ; saisie de lettres
  dans la liste : saut à la 1re entrée dont le nom commence par ces lettres (tampon remis à zéro
  après 1 s) ; Échap ferme. Double-clic : comme Entrée. Focus piégé (`useModal`, `trapTab`).
- **Cas limites** : dossier illisible (droits) ou disparu : message dans la liste, navigation
  toujours possible ; plus de 10 000 entrées : les 10 000 premières (ordre du nom), avertissement
  « dossier tronqué » ; liens symboliques suivis (type et taille de la cible), lien cassé montré
  comme fichier sans taille ; noms non UTF-8 omis (comme l'autocomplétion).
- **Pont** : `GET /host/list?dir=<absolu>` → `{ entries: [{ name, is_dir, size, modified_ms }],
  truncated }` ; 400 chemin relatif, 404 absent, 403 illisible. `GET /host/home` →
  `{ path }`. Mêmes contrôles (Host, Origin, jeton `x-ma-token`) que `/host/stat`. Interface
  `Host` de l'application : `list(dir)` et `home()` ; le mock sert une arborescence fixe.

## 2. Molette dans la barre des vignettes

- Un cran de molette (vertical, ou horizontal d'un pavé tactile) décale la fenêtre des vignettes
  d'une image, sans changer l'image courante ; vers le bas ou la droite : images suivantes. Les
  deltas en pixels (pavé tactile) s'accumulent : une vignette par largeur de vignette parcourue.
- En mode « toutes les images », le décalage se compte en index de présentation, borné à
  `[0, published − count]`. Dans les modes I et points de reprise, un cran avance d'une image du
  mode (`nav_targets`, cibles `next` / `prev`) ; arrêt aux bouts.
- **Recentrage** : tout changement d'image courante (navigation, clic sur une vignette, « Aller
  à », rapport, graphe) recentre la fenêtre sur elle ; changer de mode ou de piste aussi. Un
  bouton « Recentrer » apparaît quand l'image courante est hors de la fenêtre ; il recentre sans
  changer d'image.
- **Défilement rapide** : la fenêtre (index, types, étiquettes) suit tout de suite ; les images
  des vignettes ne sont demandées qu'après 150 ms sans cran (la file de décodage n'est pas
  déplacée par un défilement : report M6b sur les vignettes lointaines, `11-mesures-m5.md` §9).
  Pendant l'attente, une vignette montre son cadre vide (état « en attente » existant).
- La molette dans la barre n'est jamais transmise à la page (`preventDefault`, écouteur non
  passif).

## Exigences

- Nouvelle `UI.OPEN.01` (fenêtre d'ouverture) et `NAV.THUMB.04` (défilement à la molette), lot
  MVP, statut `implemented` à la fin, critères ci-dessus rapportés au corpus généré.

## Laissé au constructeur

Découpage des composants, forme exacte des états dans le magasin, libellés FR/EN (parité testée,
espaces insécables en français), icônes (`TitleBar/icons.tsx`).
