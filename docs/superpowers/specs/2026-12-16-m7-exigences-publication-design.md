# M7, deuxième partie : exigences, interface finale et publication — conception

Date : 2026-12-16. Approuvée par le porteur, recette mise à part. Branche `feat/m7-fluidite`. Suit la première
partie (`2026-12-16-m7-fluidite-design.md`) ; l'exécution attend la fin de M6 (paquets 26.04 et
22.04 fusionnés).

## Intention

Finir le MVP : chaque exigence est prouvée ou explicitement reportée, l'interface a la forme que le
porteur accepte, et une version qui ne tient pas ses promesses ne peut pas être livrée.

## Décisions du porteur (2026-12-16)

- **Tests et mesures en local seulement** ; GitHub Actions ne fait que les paquets.
- **SYN.ERR.01** : la gravité du moteur est gardée, le critère est corrigé (rouge pour une erreur,
  orange pour un avertissement).
- **Écarts aux maquettes** : tri ci-dessous (§2), puis validation à l'œil ; les captures acceptées
  deviennent la référence.

- **Recette** : le porteur la fait à part, dans un autre contexte, sur des fichiers qui ne peuvent pas
  venir ici. Elle ne bloque pas M7 ; ses retours seront des demandes ultérieures.
- **Traduction** : rattraper les écarts que le contrôle révèle fait partie de M7.

## Constat

28 exigences sont `validated`. Deux sont hors MVP (PERF.INDEX.01, RPT.LOG.01). Restent 26 :

| Groupe | Exigences |
|---|---|
| Trois à compléter ou à vérifier | NAV.GOTO.01, I18N.KEYS.01, STRUCT.OPEN.02 |
| Treize sans test dans la fenêtre | I18N.LANG.01, IMG.VIEW.01, IMG.ZOOM.01, IMG.YUV.01, IMG.PIX.01, UI.LAYOUT.01, UI.SYNC.01, NAV.ERR.01, RPT.NAV.01, SET.WORK.01, STRUCT.TREE.05, STRUCT.TREE.06, TS.TR.VIEW.01 |
| Neuf mesures | PERF.OPEN.01, PERF.SEEK.01, PERF.STEP.01, PERF.STEP.02, PERF.XFER.01, PERF.MEM.01, PERF.NET.01, PERF.JOB.01, RPT.SCALE.01 |
| Une décision, prise | SYN.ERR.01 |

## Conception

### 1. Trous à combler

- **STRUCT.OPEN.02** : sur un TTS (`packet_size` 192, déjà rendu par le moteur), l'arbre et la vue
  Transport disent que les analyses de temps ne sont pas garanties. Niveau `ui` ajouté.
- **I18N.KEYS.01** : `cargo xtask i18n check`, nommée par le critère, n'existe pas. L'ajouter et
  l'appeler dans `cargo xtask ci` : clé absente d'une langue, paramètres différents, clé utilisée
  nulle part (`ui.ftl` et `engine.ftl`). Les clés composées dans le code (`panel-${id}`) sont
  couvertes par des préfixes déclarés. Reprend `ma-testkit/src/catalog.rs`.
  Relevé du 2026-12-16 : mêmes clés et mêmes paramètres dans les deux langues (1 063 pour
  l'interface, 341 pour le moteur). Restent à relire les 144 textes identiques en français et en
  anglais (noms normatifs, ou oublis) et les textes ajoutés par cette partie ; corriger les écarts.
- **SYN.ERR.01** : critère réécrit avec note datée ; test de l'orange gardé ; nouveau fichier du
  corpus dont un élément a une valeur interdite, affiché en rouge, règle en infobulle, message
  « Syntaxe » au rapport.
- **NAV.GOTO.01** : tests présents aux deux niveaux ; relire les deux critères, puis
  `implemented`.

### 2. Interface finale

| # | Travail | Règle |
|---|---|---|
| 1 | « Exporter la vue » | `export_view` du moteur, dialogue d'export existant réutilisé ; inactif, avec sa raison, sur la vue Vidéo |
| 2 | « Récents » | même liste et mêmes états que l'accueil |
| 3 | Menus | Analyse : lancer, interrompre ; Aide : raccourcis, version ; Outils retiré |
| 4 | LED des onglets Syntaxe et Transport | état rendu par le moteur ; rien n'est déduit ; pas encore analysé = inactive |
| 5 | En-tête de la vue | codec et définition à côté du PID |
| 6 | Image non décodable | « Voir dans le rapport » mène au message de l'image ; absent s'il n'y en a pas |
| 7 | Barre d'état | format, taille des paquets, nombre de programmes ; pour un ES, son format seul |
| 8 | Focus | une règle `:focus-visible` commune, avec le jeton `--focus` |
| 9 | Couleurs de la vidéo | voir ci-dessous |
| 10 | Réglages de fichier journal « bientôt » | retirés ; description de SET.LOG.01 alignée sur ce qui existe |

**Couleurs.** Le moteur ajoute à la description de l'image rendue la matrice et la plage du flux
(ajout seulement au contrat v1). Le rendu WebGL et sa référence en TypeScript les appliquent :
BT.601, BT.709, BT.2020 à luminance non constante, plage limitée ou pleine. Matrice non précisée :
BT.601 jusqu'à 576 lignes, BT.709 au-delà ; plage non précisée : limitée. Autre matrice : même
repli. Les valeurs Y/U/V sous le pointeur ne changent pas. Pas de conversion HDR.

**Écarts acceptés** : tous les autres de `12-revue-m6a.md`. **Après le MVP** : colonne « Mesure
max / seuil », « Valeurs par défaut » des réglages.

### 3. Validation visuelle

1. Une fois le §2 fini, une page locale montre côte à côte maquette et application : écran principal
   en français et en anglais, thèmes sombre et clair.
2. Le porteur accepte, ou fait corriger.
3. Les captures acceptées entrent dans le dépôt. Un test local refuse tout écart au-delà d'un seuil,
   fixé d'après la variation constatée entre captures identiques répétées.

Captures prises par le Chromium de Playwright sur les données d'exemple, pour être reproductibles ;
la fenêtre Tauri vérifie la disposition (zones présentes et à leur place), pas les pixels.
UI.LAYOUT.01 et I18N.LANG.01 sont réécrites en ce sens : la référence est la capture acceptée, et
non plus la maquette. Les captures se refont par une commande explicite, jamais d'elles-mêmes.

### 4. Tests dans la fenêtre

Un test e2e Tauri par critère des treize exigences, sur les fichiers du corpus qu'elles nomment.
IMG.VIEW.01 reçoit aussi son test `unit`. Un défaut révélé est corrigé dans cette partie, avec son
test d'abord.

### 5. Mesures avant version

- `cargo xtask measure` : une commande locale lance les neuf mesures et compare aux seuils. Elle
  reprend le banc existant et en retire le code dupliqué entre navigateur et fenêtre.
- Elle écrit un résultat par exigence, avec la date, le commit et la machine.
- Les mesures restent hors de `cargo xtask ci` : trop longues, et sensibles à la charge du poste.
- À ajouter : ouverture à froid, NFS à 5 ms de latence, rapport à 5 millions de messages dans
  l'interface, navigation pendant une analyse, annulation en moins de 500 ms.
- Sans seuil dans le critère (saut en logiciel, NFS), la mesure est publiée sans faire échouer.
- Écran réel : le porteur est prévenu et donne son accord avant chaque série. Garde de charge
  habituelle, pas de reprise pour cause de charge.
- Si l'ouverture à froid ou le montage NFS demande des droits d'administration, la commande le dit
  et la mesure compte comme manquante, jamais comme réussie.

### 6. Garde de livraison

`cargo xtask trace --release` refuse la version si une exigence du MVP n'est pas `implemented`, si un
niveau de test manque, ou si une mesure manque, a échoué ou porte sur un autre commit. Seule
exception : des commits postérieurs qui ne touchent que `docs/`, les statuts de `requirements/` et les
numéros de version.

Elle se lance en local, avant de poser le tag ; la procédure de version le dit.

### 7. Clôture et publication

- Passage des points ouverts de `12-revue-m6a.md` et des reports « M7 » de `05` : traité, reporté
  avec sa raison, ou présenté au porteur. Aucun ne reste sans réponse.
- Publication après accord explicite du porteur (fusion, push, tag), sans attendre sa recette.

## Ordre

§1 et §2, puis §3, §4, §5, §6, §7. La validation visuelle ne vient qu'après les changements
d'interface, pour ne faire les captures qu'une fois.

## Hors périmètre

- Recette du porteur, faite à part.
- Fichiers sans vidéo (radio), AppImage, journaux persistants, recherche d'un réglage.
- Tests ou mesures sur GitHub Actions.
- Abaisser un seuil ou retirer un critère sans décision du porteur.

## Approches

1. **Maquettes** : captures acceptées à l'œil comme référence (retenue), ou comparaison directe à la
   maquette. La seconde imposerait un seuil assez large pour les écarts voulus, qui cacherait aussi
   de vrais défauts.
2. **Mesures** : commande à part exigée à la livraison (retenue), ou seuils dans `cargo xtask ci`.
   La seconde allongerait chaque passage et échouerait selon la charge du poste.

## Choix faits à la rédaction, à contrôler

- Repli des couleurs quand le flux ne précise rien (576 lignes).
- Captures de référence dans Chromium, pas dans la fenêtre.
- Mesure valable pour un commit, sauf changements de documentation ou de version.

## Laissé au réalisateur

Forme du fichier de résultats, découpage des composants, moyen de simuler la latence NFS, fabrication
du fichier à valeur interdite.
