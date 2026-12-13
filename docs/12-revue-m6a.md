# Revue de M6a — écarts aux maquettes et points à montrer

Document tenu au fil des tâches de M6a et complété à la Tâche 23. Chaque écart visible à une
maquette y est noté, avec sa raison ; le porteur le valide ou le corrige à la revue.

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
  lecture, et « Continuer hors ligne » n'a pas d'équivalent. « Ouvrir comme ES brut… » (choix du
  format) vient avec l'accueil (Tâche 21). Fond assombri derrière le dialogue (absent de la
  maquette, qui montre les dialogues seuls).
- **Champ du chemin** dans la barre d'outils (absent de la maquette) : ouverture minimale par
  chemin, validée par Entrée (Ctrl+O y place le focus), en attendant l'accueil (Tâche 21) et les
  dialogues natifs (M6b).
- **Menus** : Fichier (Ouvrir) et Affichage (bascules des trois panneaux) seulement ; Analyse,
  Outils et Aide sont posés inactifs (focalisables, infobulle « bientôt » / « versions suivantes »).
  Thème, langue et décimal/hexadécimal rejoindront Affichage avec les réglages (Tâche 22).
- **Barre d'outils** : Récents, Exporter la vue, Aller à l'image, Erreur préc./suiv. et Réglages
  sont inactifs jusqu'à leurs tâches (`aria-disabled`, focalisables pour leur infobulle). Le menu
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
