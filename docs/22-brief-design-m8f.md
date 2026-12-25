# Brief de design : Media Analyzer, M8f (timing et buffers)

> Ce brief est autonome. Il sert à concevoir avec Claude Design l'**onglet Timing** d'une application desktop Linux d'analyse de fichiers vidéo broadcast, **à partir des maquettes existantes**.
> Sources : `16-brief-design-m8.md` §2 (règles et contraintes), `design/HANDOFF.md` (format `.dc.html`, jetons, comportements), `design/tokens.css`, conception `superpowers/specs/2026-12-25-m8f-timing-buffers-design.md`. Maquettes à fournir **dans leur version actuelle du dépôt** : `Main`, `BitrateView`, `DataPanel`, `Report`, `Reglages`, `Etats`, `Led`, `Portable`, `StatusBar`.

## 1. Ce qui change

L'opérateur soupçonne un problème de timing ou de buffer. Il veut voir, dans cet ordre :
1. si les **horodatages dérivent** au fil du fichier ;
2. si un **buffer** du décodeur déborde ou se vide ;
3. la **liste des défauts**, expliqués, avec une piste de solution.

Un **onglet « Timing »** réunit les trois, empilés sur le même axe de temps : on doit voir qu'une dérive vide le buffer.

## 2. Règles

Celles de `16-brief-design-m8.md` §2 s'appliquent : pas de refonte, FR et EN, deux thèmes, jetons sans hexadécimal en dur, état toujours doublé d'une forme, noms normatifs en monospace, **1366 × 768 obligatoire**, règle de focus unique. Partir des fichiers actuels : ne supprimer ni jeton ni section existante. Noms factices, chemins sous `/home/demo/`.

Propres à M8f :
- **Graphes** : même style que `BitrateView` (bibliothèque uPlot, dessin sur canevas). Quatre couleurs de série au plus par graphe, distinctes aussi par le style de trait, contraste suffisant dans les deux thèmes.
- **Une estimation ne ressemble jamais à un verdict** : trait pointillé, bandeau avec les hypothèses, mot « estimé » dans la légende, ni rouge ni LED d'erreur.
- **Coupure du flux** : la courbe s'interrompt, avec un repère vertical ; aucune ligne ne relie les deux côtés.
- Les valeurs du graphe sont aussi lisibles au clavier : le curseur se déplace d'image en image et ses valeurs s'affichent en texte.

## 3. Écran nouveau : l'onglet Timing

```
Timing  [Vidéo 0x100 ▾] [Audio 0x101 ▾]  [− Tout le fichier +]  ‹ défaut 2/3 ›
┌ ▾ Dérive   ☑ marge ☑ cadence ☑ audio/vidéo        pente −42 ms/h  ⤢ ┐
│  graphe                                                              │
├ ▾ Buffer   [T-STD ▾]  ☑ TB ☑ MB ☑ EB   [bits | %]   ─ ─ max       ⤢ ┤
│  graphe                                                              │
├ ▾ Défauts (3) ───────────────────────────────────────────────────────┤
│  ✖ 00:12:04:10  Image arrivée 38 ms après son DTS                    │
│     Piste : le délai du multiplexeur est peut-être trop court.       │
└──────────────────────────────────────────────────────────────────────┘
```

- **Panneaux** : chacun se replie ; ⤢ agrandit un panneau et réduit les autres à leur en-tête. Zoom, défilement et curseur communs. Le curseur est l'image courante de l'application ; un clic va à l'image.
- **Dérive** : marge avant décodage (DTS − arrivée), écart à la cadence, écart audio/vidéo, en ms ; ligne du zéro visible ; chiffres clés (min, max, pente, plus grande marche).
- **Buffer** : modèle au choix (T-STD ; CPB NAL ou VCL et numéro de test ; DPB ; VBV). TB (512 octets) et EB (plusieurs Mbit) n'ont pas la même échelle : proposer des bandes séparées ou un mode en pourcentage. Taille maximale en ligne ; dépassement marqué par la couleur et une forme.
- **Zoom fort** (moins de 1 s) : entrées en rampe, retraits en marche, avec l'index et le type de l'image (I, P, B).
- **Défauts** : épisodes (début, durée, pire valeur) ; une ligne va au graphe, à l'image et au message du rapport.

## 4. Données d'exemple

1. **TS H.264 qui dérive** : 1080i25, 01:00:00, marge de 620 ms à −38 ms, pente −660 ms/h ; EB se vide à 00:56:33 ; 3 défauts. Écran principal.
2. **TS HEVC sain** : UHD 50p, marge de 780 à 910 ms, aucune pente, EB entre 12 et 71 %, aucun défaut.
3. **MP4 H.264 sans HRD** : marge « sans objet : pas d'heure d'arrivée dans un MP4 » ; CPB **estimé** : High 4.0, 30 Mb/s, 37,5 Mbit, délai de départ 1 s ; à 00:03:12, un pic de débit vide le buffer estimé, en information. (Ce modèle ne déborde jamais : un pic se lit comme un creux.)
4. **TS MPEG-2 avec coupure** : discontinuité à 00:10:00, courbes interrompues ; passe des buffers en cours, 42 %, courbe partielle.

## 5. Maquettes existantes à mettre à jour

| Fichier | Changement |
|---|---|
| `Main`, `Portable` | onglet Timing et sa LED |
| `DataPanel` | groupe Timing de l'image : arrivée (début, fin), DTS, PTS, marge, n° de PES, taille, délai dans le buffer |
| `Report` | sous-familles **Timing** et **Buffer** ; détail d'un message avec sa piste de solution ; lien « Voir dans Timing » |
| `Reglages` | section Timing et buffers : seuil de dérive (40 ms), passe des buffers « à l'ouverture de l'onglet » ou « après l'indexation », cases des sous-familles |
| `StatusBar` | passe des buffers en cours |
| `Etats` | pas de vidéo ; ES brut (dérive sans objet) ; passe en cours, annulée ; audio absent ; HRD par unité de décodage non jugé |

## 6. Questions ouvertes (deux variantes au plus)

1. TB, MB et EB : trois bandes empilées, ou un seul graphe en pourcentage.
2. Piste de solution : visible sous chaque défaut, ou seulement sur la ligne choisie.
3. À 1366 × 768 : Dérive et Buffer ouverts avec Défauts replié, ou un seul graphe ouvert à la fois.

## 7. Livrables

- `TimingView.dc.html` et ses états, variantes côte à côte sur une page canevas ; fichiers du §5 mis à jour ; FR et EN, deux thèmes.
- `tokens.css` : seulement les jetons ajoutés (séries, estimation), déclarés dans les deux thèmes, contraste vérifié.
- Section **M8f** de `HANDOFF.md`, même format que M8e.
- Captures des quatre exemples (FR, sombre, 1366 × 768 et 1920 × 1080).
