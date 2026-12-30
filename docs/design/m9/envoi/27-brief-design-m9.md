# Brief de design : Media Analyzer, M9 — passe 1 (audio)

> Ce brief est autonome. Il sert à concevoir avec Claude Design la **place de l'audio** dans une application desktop Linux d'analyse de fichiers vidéo broadcast, **à partir des maquettes existantes**.
> Sources : `design/m8/envoi/16-brief-design-m8.md` §2 (règles et contraintes), `design/HANDOFF.md` (format `.dc.html`, jetons, comportements), `design/tokens.css`, conception `superpowers/specs/2026-12-30-m9-0-media-sans-video-design.md`.

## 1. Ce qui change

Jusqu'ici tout part d'une **image**. Désormais un opérateur ouvre aussi un flux de **radio** ou un fichier **audio seul**, et, dans un flux de télévision, choisit une **piste audio** pour l'examiner **trame par trame**. Le repère courant devient une image **ou** une trame audio.

Les étapes de l'audio : **M9-0** ouvrir et naviguer, **M9a** syntaxe et conformité par codec, **M9b** forme d'onde, défauts audibles, synchro audio/vidéo, **M9c** loudness, **M9d** écoute et export.

**Cette passe** : la structure de l'interface pour **tout M9** (où vivent les onglets et vues audio), **détaillée pour M9-0 et M9a**. Les vues graphiques de M9b à M9d ne sont que placées (emplacement et titre) : elles feront l'objet d'une passe 2.

## 2. Règles

Celles de `16-brief-design-m8.md` §2 s'appliquent : pas de refonte, FR et EN, deux thèmes, jetons sans hexadécimal en dur, état toujours doublé d'une forme, noms normatifs en monospace, **1366 × 768 obligatoire**, règle de focus unique. Partir des fichiers actuels : ne supprimer ni jeton ni section existante. Noms factices, chemins sous `/home/demo/`.

Propres à l'audio :
- **La vidéo ne change pas** : sans piste audio choisie, l'écran est celui d'aujourd'hui.
- **Un temps calculé se distingue d'un horodatage** (fichier brut sans horodatage : mot « calculé »).
- **Jamais de vert sans jugement** : en M9-0 rien de l'audio n'est jugé ; une piste audio n'a pas de LED verte.
- Une piste non découpée (AC-4, DTS, LPCM, chiffrée) est listée avec la raison, non navigable.

## 3. M9-0 : ouvrir et naviguer

```
[Piste : 0x101 AC-3 fra 5.1 ▾]
▮▮▮▮▮▮▮▮▯▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮   bande de trames (à la place des vignettes)
trame 1 204 / 56 250   00:00:38.528   1 792 o   48 kHz  5.1  448 kb/s
────────●──────────────────────   barre de position
```

- **Sélecteur de piste** ; dans un bouquet (MPTS), choix du programme puis de la piste.
- **Bande de trames** : chaque trame montre sa taille, ses pertes et ses défauts d'en-tête ; une perte en nombre inconnu se voit entre deux trames. Navigation au clavier comme les vignettes.
- **Données de la trame** (panneau droit) : en-tête (fréquence, canaux ou mode, débit, profil ou version, CRC présent), taille, durée, horodatage, paquets TS ou position, segment.
- **Sans vidéo** : pas d'onglet Vidéo ni Timing. Transport, Débits, Boîtes, Segments, Manifeste, Rapport restent. Que devient la zone de la vue image ? (question 1)
- **Avec vidéo** : quand une piste audio est choisie, la bande de trames remplace les vignettes et l'image la plus proche reste affichée.
- **Accueil** : les formats audio s'ajoutent, sans dépasser un écran de 1366 × 768.

## 4. M9a : syntaxe et conformité

- **Syntaxe** d'une trame audio : mêmes arbre, fiche en clair et vues brute et hexadécimale que pour la vidéo.
- **Fiche audio** par piste, en clair : Format, Canaux, Débit, Niveau annoncé (dialnorm), Signalisation (conteneur contre flux), Compatibilité.
- **Rapport** : sous-familles audio ; un message pointe sa trame.

## 5. Places à réserver (passe 2)

Forme d'onde par canal et synchro audio/vidéo (M9b), loudness dans le temps (M9c), commandes d'écoute et export (M9d). Montrer seulement **où** elles iront.

## 6. Données d'exemple

Les fichiers durent le plus souvent quelques minutes, parfois 2 h.

1. **Bouquet radio** (TS, 6 programmes) : « Radio Démo 1 » à « Radio Démo 6 », MPEG-1 couche II 192 kb/s et AAC LATM ; 00:05:00 ; pas de vidéo. Écran principal.
2. **Fichier brut** `/home/demo/audio/interview.ac3` : AC-3 2.0 192 kb/s, temps calculés, 00:03:12, une trame abîmée à 00:01:04.
3. **Chaîne TV** (TS) : vidéo H.264, AC-3 5.1 fra, E-AC-3 qaa, MPEG couche II audiodescription, une piste AC-4 non découpée ; 02:00:00, une perte à 00:12:04.
4. **HLS audio seul** : deux rendus AAC (fra, eng), segments de 6 s.

## 7. Questions ouvertes (deux variantes au plus)

1. Sans vidéo, la place libérée par la vue image : liste des trames en tableau, ou aperçu de toutes les pistes du programme (débit et pertes dans le temps).
2. Sélecteur de piste : au-dessus de la bande de trames, ou par l'arbre de structure seul (et la barre l'affiche).
3. Fiche audio : dans l'onglet Syntaxe comme la fiche vidéo, ou un onglet « Audio ».
4. Bouquet MPTS : comment passer d'une station à l'autre en un geste.

## 8. Livrables

- Vues nouvelles (bande de trames, données de trame, fiche audio) et leurs états, variantes côte à côte sur une page canevas ; fichiers existants mis à jour (`Main`, `Portable`, `Thumbnails`, `DataPanel`, `StatusBar`, `Report`, `StructureTree`, `Accueil`, `Etats`, `SyntaxView`, `FicheView`) ; FR et EN, deux thèmes.
- `tokens.css` : seulement les jetons ajoutés, déclarés dans les deux thèmes, contraste vérifié.
- Section **M9** de `HANDOFF.md`, même format que M8f.
- Captures des quatre exemples (FR, sombre, 1366 × 768 et 1920 × 1080).
