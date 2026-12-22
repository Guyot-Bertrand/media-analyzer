# Brief de design : Media Analyzer, M8b — onglet Boîtes (MP4 / MOV / fMP4)

> Ce brief est autonome et court. Il complète le brief M8 (`16-brief-design-m8.md`) sur un seul sujet : **la vue des boîtes ISO BMFF**, en représentation technique classique **et**, là où elle a du sens, en représentation graphique.
> Sources : `design/HANDOFF.md` (format `.dc.html`, tokens, comportements, section « M8 »), `design/tokens.css`, les maquettes M8 livrées (`design/maquettes/BoxTree.dc.html`, `SegmentsView.dc.html`, `FragmentInit.dc.html`, `M8bMP4.dc.html`, `M8bCMAF.dc.html`, `M8bFragment.dc.html`, `Main.dc.html`, `SyntaxView.dc.html`, `Report.dc.html`, `Portable.dc.html`), les captures `design/m8/references/*.png`, et la spec M8 (`superpowers/specs/2026-12-19-m8-ott-mp4-design.md` §3.4, §3.5).

---

## 1. Pourquoi ce complément

La maquette `BoxTree` a été dessinée pour **un segment fMP4 de quelques boîtes** (`styp` › `emsg` › `moof` › `traf` › `mdat`). Depuis, deux décisions élargissent le sujet :

- un **onglet « Boîtes »** existe pour un **MP4/MOV non fragmenté** (fichier entier, sans onglet Segments) et pour un **fragment ouvert seul** (libellé `fragments: 'Boîtes'` déjà présent dans `Main.dc.html`) ;
- **toutes les boîtes** sont reconnues (registre MP4RA : nom et norme) et une liste large est **décodée champ par champ** (`kind`, `elng`, `udta`/`meta`/`ilst`, `tref`, `sgpd`/`sbgp`, `saio`/`saiz`/`senc`, `subs`, `sdtp`, `prft`, `mfra`/`tfra`, `leva`, `ssix`, `colr`, `pasp`, `clap`, `mdcv`/`clli`, `dvcC`, `av1C`, `vpcC`, `emsg`/`emib`/`emeb`, en plus des boîtes de lecture). Une boîte reconnue non décodée montre nom, norme et octets ; une boîte inconnue, ses octets.

**Usage réel** : un ingénieur débogue la sortie d'un packager ou un fichier livré. Il cherche vite **où est quoi** (le `moov` est-il en tête ? les pistes sont-elles bien entrelacées ? un fragment manque-t-il ?) puis **la valeur exacte d'un champ**, et il passe d'une boîte à l'image ou au message du rapport qui la concerne.

## 2. Représentation technique classique (obligatoire)

Sur le modèle de `BoxTree` et `SyntaxView` :

- **Arbre** à gauche : type (4CC), nom (du registre), offset, taille, état (décodée / reconnue / inconnue / tronquée / débordante), LED si un message du rapport porte sur la boîte. Filles chargées à l'ouverture d'un nœud.
- **Détail** à droite : en-tête (offset, taille, largesize, version, drapeaux), puis **champs** (champ, valeur, interprétation, LED sur champ fautif), comme la vue Syntaxe.
- **Tables** (`stsz`, `stts`, `ctts`, `stsc`, `stco`, `trun`, `sgpd`, `sbgp`, `saiz`, `senc`, `tfra`…) : tableau **paginé** (pages de 200, total affiché, saut à une entrée), jamais chargé en entier ; une table peut compter 100 000 entrées et plus.
- **Octets** : vue hexadécimale + ASCII paginée (4 Kio par page) pour une boîte non décodée, et en option pour toute boîte ; le `mdat` ne montre que son en-tête et ses premiers octets.
- **Recherche** dans l'arbre par type (`trun`, `emsg`…) avec « suivant / précédent » ; et filtre « seulement les boîtes avec un message ».
- **Liens** : d'une boîte d'échantillon (`trun`, ligne de `stsz`…) vers l'image correspondante ; d'une boîte fautive vers son message du rapport, et inversement (clic sur la position « moov/…/stsz @ 0x… » du rapport).

À traiter : le **fichier entier** (onglet Boîtes d'un MP4 : `ftyp`, `moov` à des milliers d'entrées, `mdat` de plusieurs Go, `moov` parfois **en fin de fichier**) et le **segment** (onglet Segments d'une variante fMP4, et fragment seul).

## 3. Représentation graphique (là où elle a du sens)

Le porteur souhaite une vue graphique **si elle apporte quelque chose au débogage**. Pistes, à retenir ou écarter avec une phrase de justification chacune :

- **G1. Carte des octets du fichier** : bande horizontale proportionnelle aux tailles (échelle compressée pour le `mdat`, sinon il écrase tout), boîtes de haut niveau colorées par famille, imbrication en étages sous la bande (style « icicle »). Montre d'un coup d'œil `moov` en tête ou en fin, boîtes `free`/`skip`, octets hors boîte, troncature finale. Survol = infobulle ; clic = sélection dans l'arbre.
- **G2. Entrelacement des pistes dans le `mdat`** : bande des morceaux (`stco`/`stsc`, ou `trun` par fragment) colorée par piste (vidéo, audio 1, audio 2…), avec la durée couverte par morceau. Montre un mauvais entrelacement (toute la vidéo puis tout l'audio) qui gêne la lecture progressive.
- **G3. Frise temporelle des fragments** (fMP4, variante) : une ligne par piste, un bloc par fragment placé selon `tfdt` et sa durée, trous et recouvrements en rouge, marques de point d'accès, `emsg` en jalons, références `sidx` au-dessus. C'est la version « boîtes » de la continuité des segments.
- **G4. Liste d'édition** (`elst`) : deux axes, temps du média et temps de présentation, avec les segments d'édition (décalage, vide, débit) ; utile quand le début est décalé ou qu'une piste commence plus tard.
- **G5. Groupes d'échantillons** (`sgpd`/`sbgp` : `roll`, `rap`, `seig`…) en bandes sous la frise des échantillons.

Contraintes : tokens et thèmes sombre et clair, lisible en portable 1366 × 768, accessible au clavier (règle de focus unique de M7), pas de dépendance graphique lourde (SVG ou canvas simples), les données viennent paginées du moteur (une vue graphique ne suppose pas toutes les entrées en mémoire : agrégation par tranche quand il y a trop d'éléments).

## 4. Questions ouvertes (deux variantes au plus chacune)

- **Q1** : où vit la vue graphique ? Bandeau au-dessus de l'arbre, sous-onglet « Carte » à côté de « Arbre », ou panneau repliable.
- **Q2** : quelles vues graphiques retenir parmi G1 à G5 (et dans quel onglet : Boîtes pour un fichier, Segments pour une variante) ?
- **Q3** : comment distinguer boîte décodée, reconnue non décodée, inconnue, tronquée, dans l'arbre et sur la carte, en restant lisible avec les LED dans les deux thèmes ?
- **Q4** : `moov` à 50 000 entrées `stsz` et fichier de 40 000 fragments : que montre l'arbre replié, comment naviguer sans se perdre (fil d'Ariane, « aller à l'offset »).

## 5. Livrables attendus

1. `BoxTree.dc.html` **mis à jour** (fichier entier et segment, tables paginées, vue des octets, recherche, liens), libellés FR et EN (`L.fr`, `L.en`).
2. Un fichier **nouveau** pour la vue graphique retenue (`BoxMap.dc.html` ou autre nom), et les variantes de Q1 à Q4 côte à côte.
3. `Main.dc.html` avec l'onglet Boîtes d'un MP4 non fragmenté ; `M8bMP4.dc.html` et `M8bFragment.dc.html` mis à jour en conséquence.
4. `tokens.css` complété si besoin (couleurs par famille de boîte, par piste), dans les deux thèmes.
5. La section « M8 » de `HANDOFF.md` complétée (fichiers nouveaux et modifiés, cible React, comportements).
6. Captures de contrôle : onglet Boîtes d'un MP4 (moov en fin de fichier) en FR sombre, FR clair et EN sombre ; segment CMAF avec sa vue graphique en FR sombre ; portable 1366 × 768.

## 6. Données d'exemple

- **MP4 non fragmenté** `film.mp4`, 1,8 Go : `ftyp` (`isom`, `iso2`, `avc1`, `mp41`) ; `free` ; `mdat` 1,79 Go ; `moov` **en fin** (`mvhd` ; `trak` vidéo H.264 1920×1080 25 i/s, `stsz` 45 000 entrées, `stss` 1 500, `ctts`, `elst` décalage 2 images, `sgpd`/`sbgp` `roll` ; `trak` audio AAC 48 kHz stéréo, langue `fra`, `kind` `urn:mpeg:dash:role:2011` `main` ; `trak` audio AC-3 `eng` `kind` `commentary` ; `udta` › `meta` › `ilst` titre) ; un message « `stss` cite l'échantillon 45 012 qui n'existe pas » sur la 1re piste.
- **Segment CMAF** `seg_0415.m4s` : `styp` (`msdh`, `msix`, `cmfs`) ; `sidx` ; deux `emsg` (`urn:scte:scte35:2013:bin`, `https://aomedia.org/emsg/ID3`) ; `prft` ; `moof` (`mfhd` 415, `traf` › `tfhd`, `tfdt` 37 350 000, `trun` 48 échantillons, `sbgp`/`sgpd` `seig`, `saiz`/`saio`, `senc`) ; `mdat` ; un `tfdt` discontinu (+40 ms) signalé.
- **Init** `init.mp4` : `ftyp`, `moov` › `mvex` › `trex`, `trak` › `encv` › `sinf` › `frma` `avc1`, `schm` `cbcs`, `tenc` ; deux `pssh` (Widevine, PlayReady) ; une boîte `uuid` PIFF.
