# Media Analyzer — passation des maquettes MVP vers le code

Ce dossier contient les maquettes conçues avec Claude Design à partir de `docs/03-brief-design.md`.
Elles sont la **référence visuelle et comportementale** de l'IHM du MVP (Tauri + React + TypeScript).
Le fonctionnel reste défini par `docs/01-analyse-fonctionnelle.md`, la stack par `docs/02-stack-technique.md`.

> Les fichiers `maquettes/*.dc.html` ne sont **pas** du code à copier tel quel : c'est un format de maquette
> (gabarit HTML + petite classe JS). Il faut les **réécrire en composants React/TS**, en reprenant fidèlement
> mise en page, tailles, couleurs, libellés, infobulles et données d'exemple.

---


> **Navigation (2026-12-30)** : la sélection dans l'arbre pilote la fenêtre (onglets, panneau Données, bande du bas, filtre du rapport) pour toutes les sources. Voir « M9 › Navigation par la sélection dans l'arbre » et la planche `NavMatrice`. Cette règle prévaut sur les listes d'onglets des sections M8 à M8f.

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

1. Écrans MVP · 2. M8 — HLS · 3. M8c — DASH (esquisse) · 4. Système visuel et composants (dont `TitleBarMenu`, menu Fichier ouvert) · 5. M8b — onglet Boîtes · 6. M8e — conformité vidéo (voir ci-dessous).

### Comportements

- **Origine ≠ état** : un segment reconstitué garde sa LED (OK, avertissement, erreur) ; l'origine passe par motif + lettre (`--origin-*`), jamais par vert/orange/rouge/violet.
- **Légende de la table des segments d'un MPD** (écart avec `SegmentsView.dc.html`, M8d) : listé, reconstitué, calculé, sans l'entrée « absent » à LED rouge. La gravité d'un segment absent y vient du moteur : erreur, avertissement, ou simple information au bord d'un direct. La ligne porte sa LED et « absent (…) ». En HLS, l'entrée reste.
- **Vue Manifeste d'un MPD** (écarts avec `ManifestView.dc.html`, M8d) : nom du fichier en simple étiquette (un MPD n'a rien à choisir) ; segments calculés de la seule Representation choisie dans l'arbre, vidéo ou audio (texte et images : la vue dit qu'il n'y en a pas), amenés à l'écran à ce choix et jamais ensuite, URL complète (le début s'efface en premier), sans la plage de `$Number$` dans l'en-tête ; élément replié terminé par « … </Period> » ; ligne plus large que la vue coupée à l'affichage, jamais dans la copie.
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

---

## M8b — onglet Boîtes (MP4 / MOV / fMP4)

Brief : `docs/19-brief-design-m8b-boites.md`. Toutes les planches sont sur la page **« 5 · M8b — onglet Boîtes »** du canevas.
Données d'exemple : `film.mp4` (1,79 Go, `ftyp`, `free`, `mdat` 1,79 Go, **`moov` en fin** à `0x6AC1E171` ; 3 pistes : H.264 45 000 échantillons,
AAC `fra` kind `main`, AC-3 `eng` kind `commentary` ; `stss` cite l'échantillon 45 012 inexistant → erreur) ; `seg_0415.m4s` (CMAF faible latence,
3 fragments de 48 + 48 + 54 échantillons, `styp`, `sidx`, 2 `emsg`, `prft`, `traf` chiffré `cbcs` avec `sbgp`/`sgpd seig`, `saiz`/`saio`, `senc`,
`tfdt` 37 350 000 : +40 ms par rapport à la fin du segment 414) ; `init.mp4` (`encv` › `sinf` › `frma avc1`, `schm cbcs`, `tenc`, 2 `pssh`, `uuid` PIFF) ;
`enregistrement.mp4` (fMP4 de 50 Go, 40 000 fragments, pour Q4).

### Où vit l'onglet

| Source | Onglets | Contenu de l'onglet Boîtes |
|---|---|---|
| MP4/MOV non fragmenté | Vidéo · Syntaxe · Transport · Débits · **Boîtes** | Fichier entier : bandeau carte (G1 + G2) + arbre + détail |
| Fragment `.m4s` ouvert seul | Vidéo (FragmentInit) · Syntaxe · **Boîtes** | Le segment : bandeau carte (G1) + arbre + détail. Sans segment précédent, la continuité `tfdt` n'est **pas** vérifiable (pas de LED) |
| Variante fMP4 (HLS/DASH) | … · **Segments** · Manifeste | Pas d'onglet Boîtes : frise des fragments (G3) au-dessus de la table, arbre des boîtes du segment dans le détail |

### Fichiers nouveaux

| Fichier | Rôle | Cible React |
|---|---|---|
| `BoxesView.dc.html` | Contenu de l'onglet Boîtes : bandeau carte repliable (Q1 · A) ou sous-onglets Arbre / Carte (Q1 · B), sélection partagée carte ↔ arbre | `BoxesView.tsx` |
| `BoxMap.dc.html` | **G1** carte des octets : bande des boîtes de 1er niveau (mdat à échelle compressée, largeur minimale des petites boîtes), étages « icicle » le long du chemin sélectionné, LED et losanges d'événement au-dessus. **G2** entrelacement des pistes dans le mdat (60 tranches + zoom sur les premiers morceaux). `mode="band"` (bandeau) ou `"full"` (Carte) | `BoxMap.tsx` (SVG ou divs absolus, pas de bibliothèque) |
| `FragmentTimeline.dc.html` | **G3** frise des fragments d'une variante fMP4 : un bloc par `moof` placé par `tfdt` + durée, trous et recouvrements en rouge, points d'accès, `emsg`, références `sidx`, segments reconstitués hachurés | `FragmentTimeline.tsx` |
| `M8bNotes.dc.html` | Décisions proposées G1–G5 et Q1–Q4, avec justification | référence |
| `M8bMP4`, `BoxMP4Clair`, `BoxMP4EN`, `BoxPortable`, `BoxCarte`, `M8bFragment` | Variantes de `Main` (captures de contrôle) | — |
| `BoxQ3A`, `BoxQ3B`, `BoxQ4A`, `BoxQ4B`, `BoxElst`, `BoxStsz`, `BoxInit`, `BoxMapFull`, `BoxMapSeg` | Variantes de `BoxTree` / `BoxMap` | — |

### Fichiers modifiés

| Fichier | Changement | Cible React |
|---|---|---|
| `BoxTree.dc.html` | Réécrit. Barre d'outils (recherche par type sur tout le fichier avec suivant / précédent et compteur, filtre « seulement les boîtes avec un message », « Aller à » offset ou `hh:mm:ss`), fil d'Ariane, arbre (pastille de famille, 4CC, nom du registre, note, état, cadenas, losange, LED, offset hexa, taille), détail : en-tête (offset, taille, en-tête 8/16 largesize, version, flags, norme § MP4RA, état, « Voir le message »), modes **Champs** / **Table** (pages de 200, fenêtre virtualisée, « Aller à l'entrée », lien vers l'image) / **Octets** (pages de 4 Kio, en-tête surligné). `elst` : schéma **G4** sous les champs. Props `file` (mp4, segment, init, frag), `states` (a, b), `group` (count, time), `alone`, `sel`/`onPick` | `BoxTree.tsx`, `BoxDetail.tsx`, `PagedTable.tsx`, `HexView.tsx` |
| `Main.dc.html` | Onglet **Boîtes** (`tab="boxes"`, Alt+*n* selon son rang parmi les onglets montrés : Alt+5 pour un MP4, Alt+6 pour un fMP4 local, Alt+3 pour un fragment seul) pour `source="mp4"` et `"fragment"` ; props `boxmap` (band, tab), `boxsub` (tree, map) | `AppShell.tsx` |
| `SegmentsView.dc.html` | Variante fMP4 : `FragmentTimeline` au-dessus de la table ; détail = `BoxTree` du segment, sans barre d'outils | `SegmentsView.tsx` |
| `StructureTree`, `StatusBar`, `TitleBar`, `Report`, `TransportView`, `DataPanel`, `Thumbnails` | Jeu d'exemple MP4 passé à `film.mp4` (3 pistes, 00:30:00, moov en fin, message `stss`) ; fragment seul : 3 fragments, `tfdt` 37 350 000 | — |

### Décisions proposées (à valider)

- **G1** retenue (fichier et segment seul). **G2** retenue pour un MP4 non fragmenté, dans la carte. **G3** retenue dans Segments d'une variante fMP4.
  **G4** retenue en petit, dans le détail de `elst` seulement. **G5** écartée : `sgpd`/`sbgp` se lisent en table ; des bandes par groupe n'ont de sens que sous une frise d'échantillons, absente de l'application.
- **Q1** : **A, bandeau repliable** au-dessus de l'arbre (carte et arbre visibles ensemble, clic carte = sélection dans l'arbre). B, sous-onglet Carte (`BoxCarte`), donne la carte complète mais coupe ce lien.
- **Q3** : **A, états en mots** : décodée = sans marque ; reconnue non décodée = pastille « octets » ; inconnue = 4CC grisé + pastille pointillée « inconnue » ; tronquée / déborde = pastille rouge + LED d'erreur. Sur la carte : plein / contour de la famille / neutre / contour `--err`. B (pictos en colonne) demande une légende.
- **Q4** : l'arbre ne montre jamais les entrées d'une table (détail, pages de 200). Fichier de 40 000 fragments : **B, groupes par heure puis par 10 min** quand les `tfdt` le permettent, A (groupes de 1 000) sinon. Toujours : fil d'Ariane, « Aller à » offset / instant, recherche par type sur tout le fichier.

### Comportements

- **Chargement à la demande** : filles d'un nœud lues à l'ouverture ; tables et octets demandés au moteur page par page (200 entrées, 4 Kio) ; le `mdat` ne montre que son en-tête et ses premiers octets ; la carte reçoit des agrégats (tranches), jamais toutes les entrées.
- **États d'une boîte** : décodée / reconnue (registre MP4RA : nom et norme, octets) / inconnue (octets) / tronquée / débordante. Tronquée et débordante portent un message du rapport, donc une LED.
- **LED agrégée** : une boîte parente prend la pire LED de ses filles (comme STRUCT.TREE.07) ; la carte pose la LED au-dessus de l'ancêtre visible quand la boîte fautive est trop petite ou repliée.
- **Chiffré** : cadenas neutre sur `encv`, `traf`, `pssh`… jamais une erreur.
- **Liens** : ligne d'une table d'échantillons (`stsz`, `stss`, `trun`) → image correspondante ; boîte fautive → « Voir le message » ; position `moov/trak[1]/…/stss @ 0x…` d'un message du Rapport → onglet Boîtes, boîte sélectionnée et dépliée.
- **Familles de boîtes** : même couleur dans l'arbre (pastille) et sur la carte (remplissage), `--box-*` ; jamais vert, orange, rouge ni violet (réservés aux états et à la sélection).
- **Clavier** : Alt+*n* (onglet Boîtes ; comme tout onglet, Alt+1 à Alt+9 suivent le rang des onglets montrés : Alt+5 pour un MP4, Alt+6 pour un fMP4 local, Alt+3 pour un fragment seul), Ctrl+F (recherche de type), F3 / Maj+F3 (occurrence suivante / précédente), Ctrl+G (Aller à), ← → (replier / déplier), Page préc. / suiv. (page de table), Alt+M (replier la carte), Entrée sur une ligne de table (aller à l'image).
- **Portable 1366 × 768** : nom du registre masqué dans l'arbre, carte réduite (sans G2), « Aller à » raccourci.

### Tokens ajoutés (`tokens.css`)

`--box-file`, `--box-meta`, `--box-track`, `--box-frag`, `--box-media`, `--box-media-text`, `--box-event`, `--box-protect`, `--box-on-fill`,
`--track-1` à `--track-3`, dans les deux thèmes (contraste du libellé ≥ 4,5:1 sur chaque remplissage ; le `mdat` a un filet `--line-strong`).
Classes `.box-state`, `.box-state--unknown`, `.box-state--truncated`, `.box-state--overflow`, `.box-cell--recognized`, `.box-cell--unknown`, `.box-cell--truncated`.

---

## M8e — conformité vidéo, paramètres en clair

Brief : `docs/21-brief-design-m8e.md`. Toutes les planches sont sur la page **« 6 · M8e — conformité vidéo »** du canevas ; les états sont en bas de `Etats` (page 1).
Le verdict est **celui du rapport** : la fiche ne juge rien ; une ligne en erreur ou en avertissement porte toujours au moins un message.

Données d'exemple :
- **Exemple 1 — HEVC UHD HDR10** (le flux `DEMO_UHD_20261014_2000.ts` des autres maquettes, PID 0x0100, séquence 2 sur 3) : 3840 × 2160p50, Main 10, Main tier, niveau 5.1, 4:2:0 10 bits, tuiles 4 × 2 ; BT.2020, PQ, BT.2020 NCL, plage limitée ; HDR10, mastering display P3-D65 1000 / 0,0050 cd/m², MaxCLL 1000, MaxFALL 400 ; image clé toutes les 1,0 s, `random_access_indicator`, AUD présents ; DVB activé ; HRD 25 Mb/s VBR, CPB 30 Mbit, mesuré max 23,8 Mb/s. **Un avertissement** Vidéo › DVB : `chroma_sample_loc_type` = 0 alors que le type 2 est recommandé en BT.2020 (il remplace l'ancien avertissement « SEI mastering display absente » du rapport, qui contredisait l'exemple).
- **Exemple 2 — H.264 HD entrelacé** : 1920 × 1080 MBAFF 25 i/s, High 4.0, CABAC, 4 références, BT.709 ; image clé 0,64 s ; **2 erreurs** : Vidéo › Niveau (HRD NAL 40 Mb/s > 30 Mb/s, maximum du niveau 4.0 en High ; mesuré 18,2) et Vidéo › Systèmes (AUD absents). Niveau et Débit portent le même message ; DVB non activé → lignes DVB « sans objet ».
- **Exemple 3 — MPEG-2 SD** : 720 × 576i25, 4:3, MP@ML ; couleur « non déclarée » (pas de `sequence_display_extension`) ; ordre de sortie et débit mesuré « en attente » (passe à 42 %).

### Fichiers nouveaux

| Fichier | Rôle | Cible React |
|---|---|---|
| `FicheView.dc.html` | Fiche en clair : en-tête (vidéo, séquence n / N avec images de début et fin, ‹ ›, règles DVB, résumé repris du rapport), sept thèmes repliables (Image, Cadence, Codage, Couleur, HDR, Accès, Débit), lignes : libellé, valeur lisible, valeur brute (survol ou colonne), verdict, « Message » (compteur si plusieurs) et « Champ ». Props `ex` (hevc, h264, mpeg2), `state` (ok, running, cancelled, none, noparams), `raw` (hover, column), `compact`, `narrow` (variante B) | `VideoSheet.tsx`, `SheetRow.tsx`, `VerdictMark.tsx` |
| `M8eNotes.dc.html` | Décisions proposées Q1–Q3 et règles | référence |
| `FicheB*`, `FicheBSeule` | Variantes de `Main` (captures de contrôle) | — |
| `FicheQ2Survol`, `FicheQ2Colonne`, `FicheMpeg2`, `FicheH264EN`, `SyntaxeBrut`, `SyntaxeLisible`, `ReportConf`, `ReglagesConf` | Variantes de composants | — |

### Fichiers modifiés

| Fichier | Changement | Cible React |
|---|---|---|
| `SyntaxView.dc.html` | Colonne Interprétation remplie partout (valeurs nommées, unités) ; VUI `chroma_sample_loc_type_top_field` en avertissement avec renvoi au message ; HRD (`bit_rate_value_minus1`, `cpb_size_value_minus1`, `cbr_flag`) ; SEI décodées : `pic_timing` (`pic_struct`), mastering display (primaires, point blanc, luminances), CLL, `user_data_registered_itu_t_t35` (CEA-708 : nombre de paquets `cc_data`, bar data, AFD). Props `sheet` (fiche en vue principale), `raw` (panneau Vue brute), `hexpanel` ; Déc. / Hex. dans l'en-tête de la vue brute | `SyntaxView.tsx` |
| `Main.dc.html` | Props `fiche` (none, syntax ; `tab` reste pour mémoire, écarté), `synraw`, `synhex`, `summary` (led, status), `ficheraw` | `AppShell.tsx` |
| `Report.dc.html` | Famille **Vidéo** ; menu Sous-famille avec cases : Ordre des unités, Profil, Niveau, Ordre de sortie, Systèmes (13818-1), DVB, HDR ; message de niveau avec valeur déclarée, mesurée et limite ; `source="h264"` pour l'exemple 2 | `ReportTable.tsx`, `SubfamilyFilter.tsx` |
| `Reglages.dc.html` | Section **Conformité vidéo** (badge M8e) : « Contrôler la conformité après l'indexation » (cochée), une case par sous-famille, **DVB décochée par défaut** avec la mention « sans effet hors TS » ; « Tout cocher » de la section | `SettingsDialog.tsx` |
| `DataPanel.dc.html` | Bouton « Fiche › » sur Profil et Niveau / tier | `DataPanel.tsx` |
| `StatusBar.dc.html` | Prop `conf` : « Conformité vidéo : 0 erreur · 1 avertissement » avec LED, clic = fiche (Q3 · B) | `StatusBar.tsx` |
| `Etats.dc.html` | Bande « États M8e » : aucune vidéo, passe en cours, passe annulée, paramètres actifs illisibles | référence |

### Décisions (porteur, 2026-12-25)

- **Q1 — décidé par le porteur (2026-12-25)** : pas d'onglet Fiche. L'onglet **Syntaxe** affiche la **fiche en clair** en vue principale. Sa barre d'outils reste (recherche, Tout déplier / replier, Message suivant) avec deux bascules : **Vue hexadécimale** (panneau des octets sous la fiche) et **Vue brute** (à droite, l'arbre de l'access unit : AUD, VPS, SPS, PPS, SEI, tranches). La bascule Brut / Lisible disparaît. **Déc. / Hex.** passe dans l'en-tête de la vue brute : il ne s'applique qu'à la colonne Valeur de cet arbre (ex. `general_level_idc` 153 ou 0x99). Planches `FicheB*`, `FicheBSeule`, et `Syntaxe` (page 1).
- **Q2 — décidé (2026-12-25)** : **valeur brute en seconde colonne discrète** (monospace, `--text-3`) quand la place suffit, **au survol** (infobulle de la ligne) sinon (vue brute ouverte, portable). Choix automatique : `FicheView raw="auto"` (défaut).
- **Q3 — décidé (2026-12-25)** : **résumé dans la barre d'état** (« Conformité vidéo : 0 erreur · 1 avertissement », LED, clic = onglet Syntaxe sur la fiche), en plus de la LED de l'onglet. `Main summary="status"` par défaut.

### Comportements

- **Six verdicts** : conforme, avertissement, erreur (LED, couleur + forme) ; **en attente** (horloge), **sans objet** (cercle barré), **non déclaré** (carré pointillé, valeur en italique grisé) — neutres, `--verdict-*`, toujours avec leur libellé.
- **Le résumé de l'en-tête compte les messages du rapport**, pas les lignes (exemple 2 : 2 erreurs pour trois lignes rouges).
- **Séquences** : la fiche suit l'image courante ; ‹ › passent à la séquence précédente ou suivante (nouveau SPS actif) et la barre de position y va.
- **Liens** : « Message » sélectionne le message dans le rapport (Ctrl+Entrée) ; « Champ » ouvre la vue Syntaxe avec le champ sélectionné (Entrée) ; dans la vue Syntaxe, une ligne en écart renvoie à son message ; Profil et Niveau du panneau Données ouvrent la fiche à la ligne.
- **Passe de conformité** : en arrière-plan, annulable ; tant qu'elle tourne, les lignes qui en dépendent (ordre de sortie, débit mesuré) sont « en attente » et un bandeau montre la progression ; annulée, elles le restent avec « Relancer le contrôle ».
- **DVB** : désactivé par défaut ; sans objet hors TS ; une règle DVB non activée donne « sans objet », jamais « conforme ».
- **Vue brute ouverte** : la fiche passe en mode compact (actions en icônes) ; en 1366 × 768 elle devient étroite (verdict réduit à sa marque). « Champ » ouvre la vue brute si elle est fermée.
- **Portable 1366 × 768** : fiche compacte (libellés plus courts, actions en icônes, valeur brute au survol).
- **Fenêtre basse (moins de 900 px de haut)** : dans l'onglet Syntaxe, octets et rapport repliés au départ (porteur, 2026-12-27). Défaut seulement, jamais enregistré : le choix de l'utilisateur, un par panneau, l'emporte. « Champ » ouvre les octets repliés par défaut, pas ceux que l'utilisateur a fermés. Le rapport replié par défaut garde ses filtres et son défilement.

### Tokens ajoutés (`tokens.css`)

`--verdict-pending`, `--verdict-na`, `--verdict-undeclared` dans les deux thèmes (contraste ≥ 4,5:1 sur `--bg-1`), classes `.verdict--pending`, `.verdict--na`, `.verdict--undeclared`.

### Écarts avec l'export de Claude Design (intégration du 2026-12-25)

- **Limite du niveau 4.0** : l'export et le brief donnaient 20 Mb/s, valeur de Baseline et Main. En High (H.264, tableau A-1 et facteurs cpbBrVclFactor / cpbBrNalFactor), le maximum est 25 Mb/s (HRD VCL) et 30 Mb/s (HRD NAL). L'exemple 2 déclare donc 40 Mb/s pour rester en erreur.
- **VBV MPEG-2** : `vbv_buffer_size_value` = 112 vaut 224 Kio (unités de 16 384 bits), et non 112 Kio.
- **Systèmes (13818-1)** : le T-STD et les en-têtes PES ne sont pas dans M8e (T-STD : M8f) ; textes de `Report` et `Reglages` corrigés.
- Gardés du dépôt : `--origin-reconstructed-text`, raccourcis d'onglet par rang, `ManifesteSplit`, chemins `/home/demo/`.
- **À compléter dans la vue brute** : l'arbre de l'access unit ne contient les VPS, SPS et PPS qu'aux points d'accès. Pour que « Champ » trouve toujours sa cible, la vue brute garde une section repliable « Paramètres actifs » au-dessus de l'access unit courante (choix du concepteur).
- **Gravités** (décision du porteur, 2026-12-25) : obligation de la norme non tenue = erreur, recommandation non suivie = avertissement. En HEVC, l'absence de position de la chroma serait donc une erreur DVB ; l'avertissement de l'exemple 1 porte maintenant sur une recommandation (type 2 en BT.2020).

## M8f — timing et buffers

Brief : `docs/22-brief-design-m8f.md`. Toutes les planches sont sur la page **« 7 · M8f — timing et buffers »** du canevas ; les états sont dans la bande « États M8f » en bas de `Etats` (page 1).
Une estimation n'est **jamais** un verdict : trait pointillé `--estimate`, bandeau des hypothèses, « estimé » dans la légende, pas de rouge, pas de LED d'erreur.

Données d'exemple (noms factices, chemins sous `/home/demo/`) :
- **Exemple 1 — TS H.264 qui dérive** (écran principal, `source="ts264"`) : `/home/demo/captures/regie_A_20261222_0600.ts`, 1080i25 High 4.0, 01:00:00 ; marge DTS − arrivée de 620 à −38 ms, pente −660 ms/h ; **EB vide à 00:56:33** (image 84 830 arrivée 2 ms après son DTS, puis −38 ms à la fin) ; 3 défauts : marche de cadence 40 ms (00:21:40:12, information), marge sous le seuil 40 ms (00:52:44:00, avert.), EB vide (00:56:33:05, erreur).
- **Exemple 2 — TS HEVC sain** (`source="ts"`, le flux UHD 50p des autres maquettes) : marge 780–910 ms sans pente, EB 12–71 %, aucun défaut.
- **Exemple 3 — MP4 H.264 sans HRD** (`source="mp4"`, `/home/demo/Vidéos/film.mp4`) : marge « sans objet : pas d'heure d'arrivée dans un MP4 » ; CPB **estimé** (High 4.0 : 30 Mb/s, 37,5 Mbit, délai de départ 1 s) ; le pic de débit de 00:03:12 vide le buffer estimé → **information** (le modèle ne déborde jamais : un pic se lit comme un creux).
- **Exemple 4 — TS MPEG-2 avec rupture** (composant seul, `TimingView ex="mpeg2"`) : discontinuité à 00:10:00, courbes interrompues ; passe des buffers à 42 %, courbe partielle.

### Fichiers nouveaux

| Fichier | Rôle | Cible React |
|---|---|---|
| `TimingView.dc.html` | Onglet Timing : barre d'outils (Vidéo, Audio, zoom − / Tout le fichier / +, ‹ défaut n / N ›, lecture du curseur en texte `role="status"`) ; trois panneaux empilés sur un axe commun — **Dérive** (marge, écart de cadence, écart A/V, en ms ; ligne 0, seuil 40 ms ; min, max, pente, plus grande marche), **Buffer** (modèle T-STD / CPB NAL·VCL n° de test / DPB / VBV ; TB, MB, EB ; bits ou % ; ligne de taille max ; débordement en couleur + LED), **Défauts** (épisodes : début, durée, pire valeur ; Graphe / Image / Message ; piste de solution). Repli par panneau, ⤢ agrandit un panneau et réduit les autres à leur en-tête. Zoom fin (< 1 s) : entrées en rampe, retraits en marche, n° et type I/P/B. Props `ex` (h264drift, hevc, mp4, mpeg2), `state` (ok, running, cancelled, novideo, es, noaudio, du), `unit` (bands, pct), `hints` (all, selected), `layout` (auto, all, two, one), `zoom` (file, fine), `maxed`, `compact` | `TimingView.tsx`, `TimingPanel.tsx`, `DriftChart.tsx`, `BufferChart.tsx`, `DefectList.tsx` |
| `M8fNotes.dc.html` | Décisions proposées Q1–Q3 et règles | référence |
| `TimingDerive*`, `TimingSain*`, `TimingMp4*`, `TimingPasse`, `TimingQ3*` | Variantes de `Main` (captures de contrôle, 1920 × 1080 et 1366 × 768) | — |
| `TimingComposant`, `TimingZoomFin`, `TimingMpeg2*`, `TimingQ1*`, `TimingQ2*`, `ReportTiming`, `ReglagesTiming`, `DataPanelTiming` | Variantes de composants | — |

### Fichiers modifiés

| Fichier | Changement | Cible React |
|---|---|---|
| `Main.dc.html` | Onglet **Timing** avec sa LED (raccourci Alt+*n* selon son rang parmi les onglets montrés) ; source `ts264` (exemple 1) ; props `tunit`, `thints`, `tlayout` (auto = deux panneaux en compact, trois sinon), `bufpass` (< 100 : passe en cours) ; le panneau Données s'ouvre sur l'onglet Transport quand Timing est actif | `AppShell.tsx` |
| `DataPanel.dc.html` | Groupe **Timing de l'image** : arrivée (début → fin), DTS, PTS, marge (en erreur si négative), n° de PES, taille, délai dans EB ; prop `tab` | `DataPanel.tsx` |
| `Report.dc.html` | Sous-familles **Timing** et **Buffer** (famille Vidéo) ; le message sélectionné s'ouvre sur sa **piste de solution** et un bouton **« Voir dans Timing »** ; `source="ts264"` | `ReportTable.tsx`, `MessageDetail.tsx` |
| `Reglages.dc.html` | Section **Timing et buffers** (badge M8f) : seuil de dérive 40 ms ; « Lancer la passe » : À l'ouverture de l'onglet / Après l'indexation ; cases Timing et Buffer | `SettingsDialog.tsx` |
| `StatusBar.dc.html` | Prop `bufpass` : « Passe des buffers 42 % · Annuler » ; source `ts264` ; chemin MP4 sous `/home/demo/` | `StatusBar.tsx` |
| `TitleBar.dc.html`, `StructureTree.dc.html`, `Thumbnails.dc.html` | Source `ts264` (nom, arbre H.264 + MPEG-1 L2, durée 01:00:00) ; chemins sous `/home/demo/` | — |
| `Etats.dc.html` | Bande « États M8f » : pas de vidéo, ES brut (dérive sans objet), passe en cours, passe annulée, audio absent, HRD par unité de décodage non jugé | référence |

### Décisions (porteur, 2026-12-25)

- **Q1 — décidé : A, trois bandes empilées** TB / MB / EB, chacune avec sa ligne de taille max. Le choix bits / % de l'en-tête ne change que l'échelle de chaque bande (100 % = taille max) ; pas de graphe unique en %, où TB (512 o, rempli et vidé à chaque paquet) couvrait EB. `TimingView unit` : `bands` (bits, défaut) ou `pct`.
- **Q2 — décidé : B, piste de solution sous le défaut sélectionné** seulement ; ‹ › et le clic déplacent la sélection, donc la piste. La même piste est dans le détail du message du rapport. `hints="selected"` par défaut.
- **Q3 — décidé : A, à 1366 × 768 Dérive et Buffer ouverts, Défauts replié** à son en-tête (avec le compte). Les défauts restent accessibles par ‹ défaut n / N › ; ⤢ agrandit un panneau. `layout="auto"` : deux panneaux en compact, trois sinon.

### Comportements

- **Axe partagé** : zoom, défilement et curseur communs aux trois panneaux ; le curseur est l'image courante de l'application ; un clic dans un graphe va à l'image.
- **Clavier** : ← → déplacent le curseur image par image ; ses valeurs sont lues en texte dans la barre d'outils (`role="status"`). Défaut précédent / suivant : ‹ ›.
- **Rupture de flux** : la courbe s'arrête sur un repère vertical ; aucun trait ne relie les deux côtés.
- **Estimé** (exemple 3, MP4 sans HRD) : bandeau avec les hypothèses (profil, niveau, débit, taille, délai de départ), pointillé `--estimate`, « estimé » dans la légende ; un vidage est une **information**.
- **Sans objet** : la marge n'existe pas sans heure d'arrivée (MP4, ES brut) — dit en clair avec le cercle barré ; un ES brut suit le CPB déclaré (NAL, test 0).
- **Passe des buffers** : en arrière-plan, annulable (bandeau et barre d'état) ; ce qui est calculé reste affiché, le reste est hachuré ; annulée, « Relancer la passe ». Moment réglable (ouverture de l'onglet ou après l'indexation).
- **HRD par unité de décodage** : simulé par access unit ; la DU n'est pas jugée (information).
- **Infobulles explicatives** (FR / EN) partout dans l'onglet : nom de chaque bande et case de série (TB, MB, EB, CPB, VBV, DPB : rôle dans le décodeur de référence, taille max, signification d'un vidage ou d'un débordement), bouton du modèle (T-STD et ce que change le choix du modèle), titre de chaque panneau (ce qu'il montre, ligne 0, seuil), chiffres clés (min, max, pente, marche max), clé « taille max », étiquette du seuil, repère de rupture, bandeau « estimé », timecode et durée / pire valeur d'un défaut. Libellé souligné en pointillé = explication au survol (`cursor: help`). Les textes sont dans la table `GL` de `TimingView.dc.html` → `timingGlossary.ts` (i18n).
- **Défaut** : couleur + forme (LED), zone teintée `--timing-defect-zone` sous la courbe ; chaque ligne mène au graphe, à l'image et au message du rapport.

### Tokens ajoutés (`tokens.css`)

`--timing-series-1` à `--timing-series-4`, `--estimate`, `--estimate-bg`, `--timing-defect-zone` dans les deux thèmes ; classes `.timing-line--1` à `--4`, `.timing-line--estimate`, `.timing-break`. Nommées `--timing-series-*` pour ne pas toucher aux `--series-*` existantes de `BitrateView`. Contraste sur `--bg-1` : sombre 7,1 / 9,4 / 8,8 / 8,4:1, estimé 9,5:1 ; clair 5,5 / 3,9 / 4,3 / 6,0:1, estimé 9,6:1 (≥ 3:1 exigé pour un trait de graphe ; chaque série a aussi son style de trait).

### Écarts avec l'export de Claude Design (intégration du 2026-12-25)

- L'export repartait des fichiers M8e d'avant leur intégration : fusion à trois, les corrections de M8e sont gardées (limite 30 Mb/s, VBV 224 Kio, sous-famille Systèmes, exemple `chroma_sample_loc_type`, `--origin-reconstructed-text`, `ManifesteSplit`, raccourcis par rang).
- **Exemple 1** : chiffres remis en accord avec la pente de −660 ms/h : marge de 40 ms atteinte à 00:52:44, nulle vers 00:56:22, −2 ms à 00:56:33, −38 ms à la fin. Le brief donnait −38 ms à 00:56:33.
- **MB** : 128 kbit sans HRD en High 4.0 (H.222.0 §2.14.3.1), et non 1,2 Mbit. EB = 30 Mbit (1200 × MaxCPB), à ne pas confondre avec les 37,5 Mbit du CPB NAL de l'annexe A.
- **Gravités** (porteur, 2026-12-25) : marge sous le seuil = avertissement ; marche de cadence et écart A/V = information (planches corrigées).

## M9 — audio, passe 1 (M9-0 et M9a ; places de M9b à M9d)

Brief : `docs/27-brief-design-m9.md` ; conception `superpowers/specs/2026-12-30-m9-0-media-sans-video-design.md`. Trois pages du canevas, séparées pour garder chaque export léger :
- **« 8 · M9-0 — audio : ouvrir et naviguer »** : les quatre exemples (1920 × 1080 et 1366 × 768), accueil, composants, planche `EtatsM9`.
- **« 9 · M9a — audio : syntaxe et conformité »** : onglet Syntaxe d'une trame audio, fiches audio par codec, rapport, réglages.
- **« 10 · Navigation — la sélection de l'arbre pilote la fenêtre »** : planche `NavMatrice`, un écran par niveau (exemples 1, 3 et 4), portable, place réservée Loudness, planche `M9Notes` (décisions).

Règles propres à l'audio : la vidéo ne change pas sans piste audio choisie ; jamais de vert sans jugement (en M9-0, aucune piste audio n'a de LED verte : état `Led state="none"`) ; un temps calculé se dit (italique, `--time-computed`, mot « calculé ») ; une piste non découpée est listée avec sa raison et n'est pas navigable.

Données d'exemple (noms factices, chemins sous `/home/demo/`) :
- **Exemple 1 — bouquet radio** (`source="radio"`, `/home/demo/captures/bouquet_radio_demo.ts`) : TS, 6 programmes « Radio Démo 1 » à « 6 », chacun MPEG-1 couche II 192 kb/s + AAC LATM 96 kb/s ; 00:05:00 ; sans vidéo. Piste courante 0x0101, trame 4 016 / 12 500 (24 ms, 576 o), juste après une perte (CC 7 → 9). Écran principal.
- **Exemple 2 — fichier brut** (`source="ac3"`, `/home/demo/audio/interview.ac3`) : AC-3 2.0 192 kb/s, 6 000 trames de 32 ms, 00:03:12, **temps calculés** ; trame 2 001 (00:01:04.000) abîmée : CRC1 erroné ; dialnorm 31 (valeur par défaut).
- **Exemple 3 — chaîne TV** (`source="tv"`, `/home/demo/captures/chaine_demo_20261229_2000.ts`) : H.264 1080i25, AC-3 5.1 fra 448 kb/s, E-AC-3 qaa, MPEG couche II audiodescription, AC-4 non découpée ; 02:00:00 ; perte à 00:12:04 avant la trame 22 626, image la plus proche 18 101. `atrack={{ false }}` montre l'écran vidéo inchangé.
- **Exemple 4 — HLS audio seul** (`source="hlsaudio"`, `https://radio-lab.local/live/audio/master.m3u8`) : rendus AAC-LC fra (ouvert) et eng, segments de 6 s en « packed audio », base de temps ID3 PRIV ; trame 3 102, `seg_0011.aac`.

### Fichiers nouveaux

| Fichier | Rôle | Cible React |
|---|---|---|
| `FrameStrip.dc.html` | Bande de trames (à la place des vignettes) : sélecteur de piste (programme › piste ; ‹ › de station selon Q4), lecture du curseur en texte (`role="status"` : trame n / N, temps ou temps « calculé », taille, fréquence, canaux, débit, segment, image la plus proche), actions Liste CSV / Écouter (M9d) / Extrait (M9d), cellules de trame (hauteur = taille, rang dessous, LED erreur si en-tête abîmé), **perte en nombre inconnu** entre deux cellules (« ? » hachuré, bordure `--err` pointillée), **nouvelle base de temps** (repère ↺ pointillé neutre), navigation (début, défaut préc., trame préc., …), Aller à, mode Toutes / Défauts, barre de position. Props `ex` (radio, raw, tv, hls), `selector` (above, tree), `stations` (menu, strip), `menu` (liste des pistes ouverte), `state` (ok, uncut, onlyuncut, discont), `compact`, `indexing` | `FrameStrip.tsx`, `TrackPicker.tsx`, `FrameCell.tsx` |
| `AudioView.dc.html` | Onglet **Audio** : sous-vues Trames (Q1 · A, liste avec en-tête, position, défaut, filtre « Défauts seulement », CSV) ou Pistes (Q1 · B, débit et pertes de toutes les pistes du programme sur un axe commun, piste non découpée hachurée), Fiche (si Q3 · B), **Forme d'onde · synchro (M9b)** et **Loudness (M9c)** en places réservées. Mention « non jugé (M9-0) ». Props `ex`, `q1`, `q3`, `view` (main, sheet, wave, loud), `compact` | `AudioView.tsx`, `AudioFrameTable.tsx`, `AudioTracksOverview.tsx` |
| `EtatsM9.dc.html` | États M9-0 : perte en nombre inconnu, temps calculé, nouvelle base de temps, indexation par fenêtres, piste non découpée, aucune piste navigable, liste des pistes ouverte, sans piste audio choisie, fichier refusé | référence |
| `M9Notes.dc.html` | Décisions proposées Q1–Q4 et règles | référence |
| `M9*`, `M9a*` | Variantes de `Main` et de composants (captures de contrôle) | — |

### Fichiers modifiés

| Fichier | Changement | Cible React |
|---|---|---|
| `Main.dc.html` | Sources `radio`, `ac3`, `tv`, `hlsaudio`, pilotées par le nœud sélectionné (prop `node`, voir « Navigation par la sélection dans l'arbre ») : onglets, panneau Données, bande du bas, filtre du rapport, fil d'Ariane | `AppShell.tsx`, `useSelection.ts` |
| `Thumbnails.dc.html` | Prop `audio` (none, radio, raw, tv, hls) : la zone affiche `FrameStrip` ; props `selector`, `stations` transmises | `ThumbnailBar.tsx` |
| `DataPanel.dc.html` | Prop `audio` : onglet unique **Trame** — groupes Trame (rang, temps + PTS ou « calculé », durée en échantillons, taille, perte ou en-tête abîmé, image la plus proche), En-tête (codec, fréquence, canaux ou mode, débit, CRC), Position (PID, PES, paquets TS, octets ; ou segment et base ID3) | `DataPanel.tsx` |
| `StatusBar.dc.html`, `TitleBar.dc.html` | Les quatre sources audio (nom, chemin, taille, format) | — |
| `StructureTree.dc.html` | Arbres radio (6 programmes, 12 pistes), AC-3 brut, chaîne TV (AC-4 en italique, non découpée), HLS audio (rendu ouvert « analysé », autre rendu à rouvrir) ; pistes audio sans LED verte | `StructureTree.tsx` |
| `Report.dc.html` | Messages audio situés sur leur **trame** (colonne « Trame / image » : `tr. 22 626 · im. 18 101` quand il y a une vidéo) ; sous-familles **Audio** : En-tête, Intégrité, Débit, Niveau annoncé, Signalisation, Compatibilité ; pistes de solution | `ReportTable.tsx`, `SubfamilyFilter.tsx` |
| `SyntaxView.dc.html` | Prop `audio` (ac3tv, ac3raw, mp2radio, aachls) : volet gauche « Signalisation de la piste » (PMT, descripteurs ou EXT-X-MEDIA), volet droit « Trame courante » (AC-3 syncinfo / bsi / audblk / errorcheck ; MPEG header / error_check ; ADTS) ; hexadécimal de la trame ; fiche audio en vue principale | `SyntaxView.tsx` |
| `FicheView.dc.html` | `ex` audio (ac3tv, ac3raw, mp2radio, aachls) : six thèmes Format, Canaux, Débit, Niveau annoncé, Signalisation (conteneur ↔ flux), Compatibilité ; en-tête « Plage » et icône de piste | `VideoSheet.tsx` → `TrackSheet.tsx` |
| `Reglages.dc.html` | Section **Conformité audio** (badge M9a) : une case par sous-famille ; DVB décochée par défaut | `SettingsDialog.tsx` |
| `Accueil.dc.html` | Formats audio (`.aac .ac3 .ec3 .mp2 .mp3`), « Audio brut » et « radio sans vidéo », analyse Audio, deux fichiers récents audio ; tient en 1366 × 768 | `Home.tsx` |
| `Led.dc.html` | État `none` : rien d'affiché (piste audio non jugée) | `Led.tsx` |

`Etats.dc.html` n'est pas modifié : les états M9 sont dans `EtatsM9.dc.html` (page 8), pour ne pas alourdir l'export de la page 1.

### Décisions (porteur, 2026-12-30)

- **Navigation — décidé : la sélection dans l'arbre pilote la fenêtre** (onglets, panneau Données, bande du bas, filtre du rapport). Appliqué d'abord aux sources M9 ; les pages 1 à 7 suivront. Voir la section « Navigation par la sélection dans l'arbre » ci-dessous et la planche `NavMatrice` (page 10).
- **Q1 — décidé** : sur une piste audio, l'onglet par défaut est **Forme d'onde** (M9b) ; en attendant M9b il montre la place réservée et la liste des trames. L'aperçu des pistes est l'onglet **Pistes** du programme (et de la racine d'un fichier brut ou d'un HLS audio).
- **Q2 — décidé** : la piste se choisit **par l'arbre** ; plus de sélecteur au-dessus de la bande (`FrameStrip selector="tree"` par défaut).
- **Q3 — décidé** : la fiche est dans l'onglet **Syntaxe**, dont le contenu dépend de la sélection (fiche audio + trame, fiche vidéo + access unit, syntaxe de table).
- **Q4 — sans objet** : un bouquet a un niveau programme (chaque programme est une station) ; changer de station = choisir une piste d'un autre programme dans l'arbre. Raccourci Ctrl+Page↑ / Page↓ : même piste du programme voisin.

### Navigation par la sélection dans l'arbre (2026-12-30)

| Niveau sélectionné | Onglets (le 1er par défaut) | Panneau Données | Bande du bas | Rapport |
|---|---|---|---|---|
| Racine (fichier TS, master HLS, MPD, MP4, fichier brut) | Transport, Débits ; Manifeste / Variantes (HLS, DASH) ; Boîtes (MP4) ; Pistes (fichier brut, HLS audio) | fichier | barre de position seule | complet |
| Programme · variante · Representation | Pistes, Débits du programme ; Segments (HLS, DASH) ; plus tard synchro A/V | PMT, service, PCR, pistes | piste de référence (vidéo, sinon 1re audio) | filtré sur le programme |
| Piste vidéo | Vidéo, Syntaxe, Débits (de la piste), Timing | image courante | vignettes | filtré sur la piste |
| Piste audio | Forme d'onde, Syntaxe, Débits (de la piste), Loudness | trame courante | bande de trames | filtré sur la piste |
| Table (PAT, PMT, SDT…) | Syntaxe de la table | table | barre de position seule | filtré sur le PID |
| Piste non découpée · rendu non ouvert | Piste (la raison), Débits du PID | PID, descripteur, débit | barre de position seule | filtré sur le PID |

- **Main** : prop `node` (id du nœud de l'arbre ; défaut : la piste par défaut de la source). Table `NAV` : nœud → [niveau, libellé, parent, clé de filtre]. `LVTABS` / `ROOTTABS` : onglets par niveau. Un clic dans l'arbre (`StructureTree on-select`) ou dans le fil d'Ariane change le nœud. Les props `aq1`–`aq4`, `aview` et `atrack` de la première passe M9 sont retirées.
- **Fil d'Ariane** dans la barre d'onglets, à la place de « Flux sélectionné » : chaque segment est un bouton qui remonte au niveau.
- **Onglet conservé** d'une piste à une autre du même type ; au changement de niveau, premier onglet du niveau.
- **Report** : props `scope` et `scopeLabel` ; bandeau « Filtré sur … · Tout afficher » (sélectionne la racine) et compteur des messages hors sélection, avec la LED du plus grave. Chaque message porte `sc` (PID et programme). Un message de transport sur le PID reste dans le filtre ; un message sans `sc` (niveau fichier) n'apparaît qu'à la racine. La barre d'état reste globale.
- **DataPanel** : prop `info` ({tab, rows}) pour les niveaux racine, programme, table et piste non découpée.
- **FrameStrip** : prop `mode` — `strip` (piste audio), `ref` (piste de référence d'un programme, avec la mention), `bar` (barre de position seule, 44 px).
- **AudioView** : prop `bare` (sans sous-onglets : les onglets sont ceux de `Main`) ; `view` : `wave` (place M9b + liste des trames), `tracks`, `loud`.
- **Débits sur une piste** (porteur, 2026-12-30) : l'onglet Débits reste sur une piste et montre le débit de la piste seule — `BitrateView track={pid, name, nominal, vbr, ymax, unit, share, marks, axis, nominalLabel, cursor}` : une série, débit annoncé (ou moyen pour la vidéo, ou calculé des tailles de trame pour un fichier brut) en tireté, pertes en trait `--err` (le débit y chute), tableau min / moyen / max et part du multiplex. Les pistes data embarquées dans la vidéo (sous-titres CEA-608/708, AFD…) : à décider en M10.
- **Portée** : ce modèle est la règle pour **toutes** les sources, et toutes les maquettes le suivent depuis le 2026-12-30 (pages 1 à 10). En cas d'écart entre une ancienne description d'onglets (sections M8 à M8f ci-dessus) et la table ci-dessus, la table prévaut.
- **Toutes les sources dans `Main`** : `NAV` couvre `ts`, `ts264`, `mp4`, `fragment`, `hls`, `cmaf`, `dash` et les sources audio. Niveaux supplémentaires : `variant` (variante HLS/CMAF, Period DASH ; onglets `VARTABS` : Segments, Manifeste, Transport, Débits selon le format), `box` (boîte MP4 ou init CMAF : onglet Boîtes), `data` (sous-titres, SCTE-35, ID3, emsg : carte « analysé avec M10 » et Débits), `closed` (variante non analysée, injoignable, rendu séparé, Representation non analysée : carte avec l'action). Onglets vidéo par format : `VIDTABS` (Timing pour TS et MP4 seulement). Une Representation DASH est une piste vidéo.
- **Onglet demandé sans nœud** (`TABNODE`) : `tab="transport"` sélectionne la racine d'un TS, `tab="segments"` la variante 1080p, `tab="boxes"` la racine MP4, etc. Les anciennes planches restent donc valables sans prop `node`.
- **Tables PSI/SI** : `SyntaxView audio="tbl_pat1 | tbl_pat6 | tbl_sdt | tbl_cat"` — volet « Section » (en-tête long : table_id, section_length, version…) et volet de la boucle (programmes, services avec service_descriptor), CRC_32 vérifié, hexadécimal ; pas de fiche.
- **Rapport** : tous les jeux de messages portent `sc` (PID, programme, variante, boîte) ; à la racine, le rapport est complet.
- **Pistes audio des sources vidéo** : les maquettes réutilisent les jeux de démonstration audio (`AMAP`) ; seule l'étiquette de la piste est juste, les valeurs de trame sont celles des exemples M9.

### Comportements

- **Repère courant** : une image ou une trame audio, donné par la piste sélectionnée dans l'arbre (image pour une piste vidéo, trame pour une piste audio). Sur un programme ou la racine, le repère reste celui de la dernière piste examinée. Passer d'une piste à l'autre garde l'instant au plus près.
- **Rang** : une trame abîmée garde son rang ; des trames perdues ne sont pas numérotées, la perte se montre entre deux trames (bande, liste, rapport).
- **Temps** : PTS quand il existe ; trame sans PTS propre placée par sa durée (« déduit », infobulle) ; fichier brut : « calculé ». Une discontinuité ouvre une nouvelle base de temps (repère neutre).
- **Clavier** : ← → trame par trame, Ctrl+← → défaut précédent / suivant, Début / Fin, Ctrl+G (rang, temps ou « s12 » pour un segment), Ctrl+Page↑ / Page↓ station (Q4 · A).
- **Indexation** : la liste des trames est lue par fenêtres ; la partie non indexée est hachurée, la navigation reste possible dans la partie lue.
- **Pistes non découpées** (AC-4, DTS, LPCM, Opus, chiffrées) : listées, grisées, avec la raison ; un TS qui n'a qu'elles s'ouvre pour Transport et Débits.
- **Fichier refusé** : plusieurs en-têtes consécutifs valides et cohérents sont exigés ; sinon le fichier n'est pas ouvert et la raison est donnée.
- **Places réservées (passe 2)** : sous-vues Forme d'onde · synchro (M9b) et Loudness (M9c) de l'onglet Audio ; boutons Écouter et Extrait (M9d) de la bande de trames, inactifs avec leur badge.

### Tokens ajoutés (`tokens.css`)

`--audio-frame`, `--audio-gap-hatch`, `--time-computed`, `--track-uncut-hatch` dans les deux thèmes ; classes `.audio-frame`, `.audio-frame--damaged`, `.audio-gap`, `.audio-time--computed`, `.audio-break`. Contraste : `--audio-frame` 4,6:1 (sombre) et 3,9:1 (clair) sur `--bg-1` (≥ 3:1 pour une forme) ; `--time-computed` 7,5:1 et 7,0:1 sur `--bg-2`. La trame courante reprend `--accent` ; une trame abîmée et une perte reprennent `--err`, doublés d'une forme (LED, « ? » hachuré).
