# Media Analyzer — passation des maquettes MVP vers le code

Ce dossier contient les maquettes conçues avec Claude Design à partir de `docs/03-brief-design.md`.
Elles sont la **référence visuelle et comportementale** de l'IHM du MVP (Tauri + React + TypeScript).
Le fonctionnel reste défini par `docs/01-analyse-fonctionnelle.md`, la stack par `docs/02-stack-technique.md`.

> Les fichiers `maquettes/*.dc.html` ne sont **pas** du code à copier tel quel : c'est un format de maquette
> (gabarit HTML + petite classe JS). Il faut les **réécrire en composants React/TS**, en reprenant fidèlement
> mise en page, tailles, couleurs, libellés, infobulles et données d'exemple.

---

## 1. Lire le format `.dc.html`

Chaque fichier = un composant.

- `<x-dc> … </x-dc>` : le gabarit (JSX-like). Styles **inline** = valeurs de référence (px exacts).
- `{{chemin}}` : valeur renvoyée par `renderVals()` (simple lecture, jamais d'expression).
- `<sc-for list="{{items}}" as="it">` = `items.map(it => …)` · `<sc-if value="{{cond}}">` = `cond && …`.
- `<dc-import name="Led" state="ok">` = `<Led state="ok" />` (attributs kebab-case → props camelCase).
- `<script type="text/x-dc" data-props='…'>` : `data-props` = **props du composant** (types/valeurs par défaut) ;
  `class Component extends DCLogic` : `this.props`, `this.state` / `setState`, `renderVals()` = logique de rendu.
- Chaque fichier contient en tête de script les **tokens de thème** (`TH.dark` / `TH.light`) et les **libellés FR/EN** (`L.fr` / `L.en`).

## 2. Inventaire

| Fichier | Rôle | Cible React suggérée |
|---|---|---|
| `Main.dc.html` | Coque de l'écran principal : menus, 3 panneaux, onglets, vignettes, rapport, barre d'état ; état partagé (onglet, image courante) | `AppShell.tsx` |
| `TitleBar.dc.html` | Menus + barre d'outils globale | `TitleBar.tsx` |
| `StructureTree.dc.html` | Arbre TS → PAT/CAT/SDT → PMT → ES ; mode replié (rail d'icônes) | `StructureTree.tsx` |
| `VideoView.dc.html` | Onglet Vidéo : zoom, Y/U/V, grilles slices/tiles, overlays « bientôt », états chargement / non décodable | `VideoView.tsx` (+ canvas WebGL) |
| `SyntaxView.dc.html` | Onglet Syntaxe : 2 arbres (paramètres actifs / AU), déc/hex, vue hexadécimale | `SyntaxView.tsx` |
| `TransportView.dc.html` | Onglet Transport : KPI + 12 indicateurs TR 101 290 avec histogrammes ; état partiel | `TransportView.tsx` |
| `BitrateView.dc.html` | Onglet Débits : graphe empilé par PID + tableau | `BitrateView.tsx` |
| `DataPanel.dc.html` | Panneau Données : onglets Séquence/Image et Transport, clé/valeur copiables | `DataPanel.tsx` |
| `Thumbnails.dc.html` | Vignettes + navigation + Aller à + mode RAP/I + barre de position (repères, indexation, zone corrompue, sélection de plage) | `ThumbnailBar.tsx` |
| `Report.dc.html` | Rapport : compteurs-filtres, groupes dépliables, colonnes | `ReportTable.tsx` (virtualisé) |
| `StatusBar.dc.html` | Fichier, taille, indexation + annuler, langue | `StatusBar.tsx` |
| `Led.dc.html` | LED d'état (ok, warn, err, info, run, off) — **forme + couleur** | `Led.tsx` |
| `Accueil.dc.html` | Écran d'accueil (aucun fichier ouvert) | `WelcomeScreen.tsx` |
| `Reglages.dc.html` | Fenêtre de réglages (4 sections, « Tout cocher ») | `SettingsDialog.tsx` |
| `Etats.dc.html` | Planche des états transverses (chargement, non décodable, zone corrompue, dialogues d'erreur, sélection de plage) | référence |
| `Systeme.dc.html` | Système visuel : palettes, LED, badges, typo, composants de base | référence → `tokens.css` |
| `Syntaxe`, `Transport`, `Indexation`, `MainEN`, `Portable` `.dc.html` | Variantes de `Main` (onglet, indexation 64 %, anglais, 1366×768) | captures de recette |
| `canvas.json` | Disposition du canevas (ignorer pour le code) | — |

## 3. Tokens

Voir `tokens.css` (variables CSS sombre/claire, extraites des maquettes). À utiliser partout, aucun hex en dur.
Polices : **IBM Plex Sans** (UI, 12 px / 16 px) et **IBM Plex Mono** (valeurs, PID, offsets, hex, syntaxe ; `font-variant-numeric: tabular-nums`).
À embarquer localement dans l'app (pas de Google Fonts au runtime : application hors ligne).

Règles transverses :
- État = **LED à forme distincte** (disque+coche / triangle+! / octogone+× / cercle i / anneau / pointillés) ; type d'image = **badge plein** (I/IDR `#C8323A`, P `#237A35`, B `#2563D6`, lettre blanche).
- Accent violet réservé à la **sélection et au focus** (focus : contour 2 px `#7C5CFF`, offset 2 px).
- Lignes de tableau 21–22 px, arbres 34–36 px (2 lignes), cibles ≥ 24 px, grille de 4 px.

## 4. Comportements à reproduire

- **Synchronisation** : l'image courante est un état global (store) ; vignettes, vue Vidéo, Données, Syntaxe, position et rapport s'y abonnent.
- Clavier : ←/→, Ctrl+←/→ (I préc./suiv.), Début/Fin, Ctrl+G, F8 / Maj+F8 (erreur suiv./préc.), Ctrl+1/2/3 (panneaux), Alt+1…4 (onglets). Raccourcis rappelés dans les infobulles (`title` dans les maquettes → composant Tooltip).
- Panneaux **redimensionnables et masquables** (les maquettes montrent des séparateurs de 1 px).
- Rapport et syntaxe : listes **virtualisées** (millions de lignes), regroupement des messages répétés.
- Indexation / analyse : non bloquantes, progression + annulation ; la barre de position hachure la partie non indexée.
- i18n FR/EN à chaud : extraire les dictionnaires `L.fr` / `L.en` des maquettes vers des fichiers de traduction ; les noms d'éléments de syntaxe restent en anglais.

## 5. Données d'exemple

Les maquettes contiennent un jeu cohérent (TS 4,02 Go, HEVC Main 10 2160p50 PID 0x0100, AAC 0x0101, E-AC-3 0x0102,
DVB Subtitles 0x0103, SCTE-35 0x01F4, 3 erreurs CC sur 0x0101, 1 PCR accuracy, image courante déc. 12 450 / prés. 12 452).
À reprendre comme **fixtures** (`src/mocks/`) pour développer l'IHM avant que le moteur soit branché.

## 6. Hors périmètre de ces maquettes

Overlays fins (type de bloc, QP, vecteurs) : boutons présents mais désactivés « bientôt ». Découpe : état visuel de sélection seulement.
Onglets futurs (PTS/DTS, buffers, audio, loudness, sous-titres, SCTE-35, qualité, HLS/DASH) : la barre d'onglets doit accepter des onglets contextuels supplémentaires.

## 7. Démarrage suggéré pour Claude Code

1. Lire ce fichier, puis `maquettes/Systeme.dc.html` et `maquettes/Main.dc.html`.
2. Créer `tokens.css`, `Led`, `Tooltip`, puis la coque `AppShell` avec panneaux redimensionnables.
3. Implémenter les composants dans l'ordre : Thumbnails → DataPanel → VideoView → Report → StructureTree → SyntaxView → TransportView → BitrateView → StatusBar → Welcome → Settings.
4. Comparer chaque composant à sa maquette (ouvrir le `.dc.html` comme référence de cotes et de libellés).

---

## M8 — HLS, MPEG-DASH, MP4

Brief : `docs/16-brief-design-m8.md`. Les maquettes M8 sont sur la page « M8 — OTT » du canevas ; les composants mis à jour restent sur la page « MVP ».
Données d'exemple communes : `https://packager-lab.local/live/ch1/master.m3u8` (direct arrêté, 4 variantes H.264, 360p en 404), variante 1080p
analysée (segments 412–421 listés, 367–411 et 422–424 reconstitués, 389 absent), `ad-1` SCTE35-OUT sur 415 et IN sur 418, image courante 7 200 (IDR,
1re image du segment 415). Connexion HTTPS avec « Ignorer les erreurs de certificat » : l'URL est en `https://` partout.

### Alignement sur l'interface réelle (captures `design/m8/references/`)

Repris dans `TitleBar`, `StructureTree`, `Main`, `StatusBar` : menus Fichier · Affichage · Analyse · Aide ; barre d'outils de la capture ;
nom et chemin (ou URL raccourcie, URL entière en infobulle) à droite de la barre de menus ; LED sur les onglets ; « Flux sélectionné / Variante
analysée » à droite des onglets ; barre d'état « Décodage : logiciel · Journal (n) · FR | EN · Moteur connecté ». Les liens du Rapport et de
Transport ne sont plus en violet (règle de focus unique : le violet est réservé à la sélection et au focus).

### Fichiers modifiés

| Fichier | Changement M8 | Cible React |
|---|---|---|
| `Main.dc.html` | Prop `source` (`ts`, `hls`, `cmaf`, `mp4`, `fragment`, `dash`), `analyzed`, onglets contextuels **Segments** et **Manifeste** (et **Variantes** quand aucune variante n'est analysée), props `subtab` (segments, events, alignment) et `split` | `AppShell.tsx` |
| `TitleBar.dc.html` | Menu Fichier ouvert (`menu="file"`) : « Ouvrir une URL… » Ctrl+U, Récents mêlant fichiers et URL (icône globe / fichier) | `TitleBar.tsx`, `RecentMenu.tsx` |
| `Accueil.dc.html` | Bouton « Ouvrir une URL… » ; récents avec URL (nom + hôte seulement) | `WelcomeScreen.tsx` |
| `StructureTree.dc.html` | Racine manifeste (marque DIRECT), variantes (2e ligne listé / reconstitué, erreur d'accès en rouge), rendus audio (M9), variante analysée dépliée sur son sous-arbre TS, action « Analyser cette variante » ; MP4 (`moov`/`trak`), CMAF (`init.mp4`), DASH (MPD → Period → AdaptationSet → Representation). Aucun nœud par segment | `StructureTree.tsx` |
| `Thumbnails.dc.html` | Barre de position OTT : limites de segments (traits fins cliquables), losanges d'événements au-dessus, zones reconstituées en style d'origine, segment absent en trou pointillé, repères du rapport par-dessus ; vignette de début de segment (« seg. 415 ») ; états « aucune variante analysée » et « fragment sans init » | `ThumbnailBar.tsx`, `PositionBar.tsx` |
| `DataPanel.dc.html` | Groupes **Segment** (n°, séquence, URI copiable, origine, début + PDT, durée déclarée/« ≈ ») et **Événements actifs** (cartes repliables, données hex) ; Transport MP4 (track ID, sample ID, timestamp, position) ; onglet **Manifeste** quand aucune variante n'est analysée | `DataPanel.tsx` |
| `TransportView.dc.html` | Bandeau segment au-dessus des indicateurs (index, 1re image, début, durée, URI, origine, préc./suiv.) ; jeu de valeurs OTT ; état **« TR 101 290 sans objet »** pour MP4/CMAF avec résumé des pistes et des fragments | `TransportView.tsx` |
| `Report.dc.html` | Familles HLS, DASH, MP4 (menu ouvrable, `famOpen`) ; colonne Position : `seg. 415 + 0x…`, `1080p · ligne 37` (lien vers Manifeste), chemin DASH ; marque « R » ; message CC rétrogradé | `ReportTable.tsx` |
| `StatusBar.dc.html` | Hôte à la place de la taille, contrôle des manifestes (prop `check`, annulable), marques DIRECT et « Certificat ignoré » (bouton vers Réglages › Réseau) | `StatusBar.tsx` |
| `Reglages.dc.html` | FR/EN et thèmes ; sections **Réseau** (délais, reprises, CA, « Ignorer les erreurs de certificat » + avertissement en ligne), **Espace de travail** (dossier déplacé depuis Journaux, taille max., place occupée, « Vider » grisé + confirmation), **OTT** (reconstitution cochée par défaut, tolérance d'alignement) | `SettingsDialog.tsx` |
| `Etats.dc.html` | Moitié droite : ouverture d'URL (3/6), sondage du serveur, certificat refusé, serveur injoignable, AES-128 non indexé, SAMPLE-AES, rendu audio seul, espace de travail plein, fragment seul, rapport OTT | référence |
| `Systeme.dc.html` | Section M8 : origines L / R / C (variantes A et B, deux thèmes), pictos cadenas, DIRECT, losange, certificat ignoré, URL / fichier | référence → `tokens.css` |

### Fichiers nouveaux

| Fichier | Rôle | Cible React |
|---|---|---|
| `SegmentsView.dc.html` | Onglet Segments : sous-onglets Segments / Événements / Alignement, filtres rapides, tableau virtualisé (n°, séquence, origine, URI, début, durée, taille, état, événements), légende d'origine, détail du segment dessous ou à côté (`detail`) : paquets marquants (TS) ou `BoxTree` (fMP4) | `SegmentsView.tsx`, `SegmentTable.tsx` (virtualisé), `SegmentDetail.tsx` |
| `ManifestView.dc.html` | Texte d'origine non modifiable (gouttière n° de ligne + marge des messages), coloration des balises, blocs de lignes **synthétiques** reconstituées (« R », non numérotées, repliables), case « Afficher les lignes reconstituées » ; MPD DASH avec segments **calculés** (« C ») | `ManifestView.tsx` (virtualisé) |
| `VariantsSummary.dc.html` | Synthèse des variantes et rendus avec mini-frise d'alignement et « Analyser » (Q1, Q5) | `VariantsSummary.tsx` |
| `EventsList.dc.html` | Liste complète des événements (type, origine, instant, segment, image, schéma, id, durée, données hex repliables) | `EventsList.tsx` (virtualisé) |
| `AlignmentView.dc.html` | Frises par variante, limites alignées, décalages hors tolérance en rouge (Q5) | `AlignmentView.tsx` |
| `BoxTree.dc.html` | Arbre des boîtes ISO BMFF (offset, taille) + champs de la boîte sélectionnée façon Syntaxe, LED sur champ fautif (`tfdt` discontinu) ; `file="init"` pour `init.mp4` | `BoxTree.tsx` |
| `FragmentInit.dc.html` | Fragment `.m4s` seul : explication et « Désigner le segment d'initialisation… » (init.mp4 proposé) | `FragmentInitPrompt.tsx` |
| `OpenUrlDialog.dc.html` | Boîte « Ouvrir une URL » : validation en direct (http/https, raison sous le champ), URL récentes, Ctrl+U | `OpenUrlDialog.tsx` |
| `TitleBarMenu.dc.html` | `TitleBar` avec le menu Fichier ouvert | — |
| `M8*.dc.html`, `ManifesteSplit`, `M8b*`, `M8cDASH` | Variantes de `Main` (captures de recette) | — |

### Décisions (Q1 à Q5)

- **Q1** : quand aucune variante n'est analysée, l'onglet **Variantes** (synthèse) s'ouvre par défaut, avec l'onglet Manifeste à côté (`M8Variantes`).
- **Q2** : le détail du segment s'affiche **sous** le tableau, dans l'onglet Segments (`M8Segments`, `M8Portable`). Pas de volet latéral.
- **Q3** : la liste des événements est le sous-onglet **Événements** de Segments, pour la vue globale (`M8Evenements`). Les événements d'un segment donné sont dans le détail du segment. Le panneau du bas reste le seul Rapport.
- **Q4** : style « reconstitué » = hachures 135° + italique + « R » cerclé, partout (tableaux, barre de position, texte du manifeste). Calculé (DASH) = trame de points + « C ».
- **Q5** : **les deux** sont gardés : mini-frise d'alignement dans la synthèse des variantes pour repérer, sous-onglet **Alignement** de Segments pour mesurer (`M8Alignement`).
- Vue Manifeste : **onglet** (`M8Manifeste`). La variante partagée avec Segments (`ManifesteSplit`) est **écartée** par le porteur (2026-12-19) : l'onglet Segments et ses trois sous-onglets jouent déjà ce rôle. Elle n'est pas à implémenter.
- **Maquettes M8 validées par le porteur le 2026-12-19.**

Le code des maquettes garde quelques branches des variantes écartées (`q1="manifest"`, `detail="side"`, `bottom="tabs"`, `origin="b"`) : elles ne sont plus exposées en réglage et ne sont **pas** à implémenter.

### Pages du canevas

1. Écrans MVP · 2. M8 — HLS · 3. M8 — MP4, CMAF, DASH · 4. Système visuel et composants (dont `TitleBarMenu`, menu Fichier ouvert).

### Comportements

- **Origine ≠ état** : un segment reconstitué garde sa LED (OK, avertissement, erreur) ; l'origine passe par motif + lettre (`--origin-*`), jamais par vert/orange/rouge/violet.
- **Chiffré** : cadenas neutre, jamais une erreur. **Direct** : marque DIRECT en avertissement (+ picto).
- **Réseau non bloquant** : ouverture d'URL, contrôle des manifestes, sondage, téléchargements : progression + annulation, ce qui est déjà lu reste utilisable.
- **Sélection synchronisée** : segment ↔ lignes du manifeste ↔ vignettes ↔ barre de position ↔ Données ; double-clic ou Entrée sur un segment = 1re image ; clic sur une position de manifeste du Rapport = vue Manifeste à la ligne.
- **Virtualisation** : tableau des segments (jusqu'à 200 000 lignes), liste des événements, texte du manifeste.
- **Clavier** : Ctrl+U (Ouvrir une URL), Alt+5 / Alt+6 (Segments / Manifeste), Page préc./suiv. (segment préc./suiv. dans Transport), Ctrl+I (segment d'initialisation), Entrée (1re image du segment).
- Les tableaux nouveaux sont de vrais `<table>` (en-tête collant, `table-layout: fixed`, cellules sur une ligne).

### Tokens ajoutés (`tokens.css`)

`--origin-reconstructed`, `--origin-reconstructed-hatch`, `--origin-computed`, `--origin-computed-dot`, `--event`,
`--code-tag` (deux thèmes, contraste AA vérifié sur `--bg-1`), et les alias `--mark-live`, `--mark-cert-ignored`, `--mark-encrypted`. Classes
utilitaires `.origin-reconstructed`, `.origin-computed`.
