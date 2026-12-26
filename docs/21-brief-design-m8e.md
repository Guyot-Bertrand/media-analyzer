# Brief de design : Media Analyzer, M8e (conformité vidéo, paramètres en clair)

> Ce brief est autonome. Il sert à concevoir avec Claude Design les **ajouts d'interface de l'étape M8e** d'une application desktop Linux d'analyse de fichiers vidéo broadcast, **à partir des maquettes existantes**.
> Sources : `03-brief-design.md` (brief d'origine), `16-brief-design-m8.md` §2 (règles et contraintes, toujours valables), `design/HANDOFF.md` (format `.dc.html`, tokens, comportements), `design/maquettes/*.dc.html`, et la conception `superpowers/specs/2026-12-25-m8e-conformite-video-design.md` pour le détail fonctionnel. Maquettes fournies : `Main`, `SyntaxView`, `Syntaxe`, `DataPanel`, `Report`, `Reglages`, `Etats`, `Led`, `Portable`.

---

## 1. Ce qui change avec M8e

L'application montre déjà la **syntaxe** d'un flux vidéo (H.264, HEVC, MPEG-2) : un arbre de champs bas niveau (`profile_idc = 100`, `colour_primaries = 1`…), lisible par un expert, et des erreurs de syntaxe.

**Usage visé** : un **opérateur technique, expert ou non**, doit **vérifier si le flux est conforme aux normes** (H.264, HEVC, MPEG-2, ISO/IEC 13818-1, DVB TS 101 154). Il veut :
1. lire **ce qu'est le flux, en clair** : image, codage, couleur, HDR, accès, débit ;
2. voir **un verdict par ligne** (conforme, avertissement, erreur) ;
3. remonter d'un écart à **son message** dans le rapport et à **son champ** dans l'arbre.

M8e ajoute donc :
- une **fiche en clair** par vidéo (écran nouveau) ;
- une **colonne d'interprétation complète** dans la vue Syntaxe ;
- des **contrôles de conformité** dans le rapport (nouvelles sous-familles) ;
- une section de **réglages** pour activer ou couper ces contrôles.

Il n'y a **pas** de gabarit de livraison (valeurs attendues d'un diffuseur) : le verdict porte sur les normes seulement.

## 2. Point de départ et règles

Toutes les règles de `16-brief-design-m8.md` §2 s'appliquent : mise à jour des maquettes existantes (pas de refonte), captures de l'interface réelle prioritaires sur les maquettes, Tauri + React, FR/EN commutables (EN ≈ 30 % plus long), noms normatifs non traduits et en monospace, code couleur d'état toujours doublé d'une forme (LED), tokens de `design/tokens.css` sans hexadécimal en dur, densité (monospace pour les valeurs, chiffres tabulaires, lignes de 21–22 px), **variante 1366 × 768** obligatoire (modèle : `Portable`), règle de focus unique.

Règles propres à M8e :
- **Le verdict est celui du rapport** : la fiche n'invente aucun jugement ; une ligne en erreur a toujours au moins un message dans le rapport.
- **Six états de verdict** : conforme (vert), avertissement (orange), erreur (rouge), **en attente** (contrôle encore en cours sur le flux entier), **non applicable** (règle sans objet, par exemple DVB sur un MP4, ou DVB non activé), **non déclaré** (champ absent du flux). Les trois derniers doivent se distinguer sans couleur d'état (forme ou style neutre).
- **Valeur et unité lisibles d'abord**, valeur brute ensuite (au survol ou en second plan) : « BT.709 » avant « `colour_primaries = 1` ».
- Un flux peut **changer de paramètres** en cours de route (nouvelle séquence) : la fiche montre la séquence de l'image courante, et permet d'aller aux autres.

## 3. Données d'exemple

À utiliser dans toutes les maquettes (FR et EN) :

**Exemple 1 — HEVC UHD HDR10, conforme sauf un avertissement**
- Image : 3840 × 2160, progressif, 50 im/s, SAR 1:1, 16:9
- Codage : HEVC Main 10, tier Main, niveau 5.1, 4:2:0, 10 bits, tuiles 4 × 2
- Couleur : BT.2020, PQ (SMPTE ST 2084), matrice BT.2020 NCL, plage limitée
- HDR : HDR10 ; mastering display P3-D65, 1000 / 0,0050 cd/m² ; MaxCLL 1000, MaxFALL 400
- Accès : image clé toutes les 1,0 s (max 1,0 s) ; indicateur d'accès aléatoire présent ; AUD présents
- Règles DVB activées par l'opérateur pour ce fichier
- Débit : HRD déclaré 25 Mb/s VBR, CPB 30 Mbit ; mesuré max 23,8 Mb/s
- Avertissement : `dvb` — « Position de la chroma : `chroma_sample_loc_type` = 0, type 2 recommandé en BT.2020 » (exemple de ligne orange)

**Exemple 2 — H.264 HD entrelacé, une erreur de niveau**
- Image : 1920 × 1080, entrelacé (MBAFF), 25 im/s, 16:9
- Codage : High, niveau 4.0, 4:2:0, 8 bits, CABAC, 4 références
- Couleur : BT.709, plage limitée
- Accès : image clé toutes les 0,64 s ; **AUD absents** (erreur `systems`)
- Débit : HRD NAL déclaré **40 Mb/s > 30 Mb/s maximum du niveau 4.0 en High** (erreur `level`) ; mesuré 18,2 Mb/s

**Exemple 3 — MPEG-2 SD, valeurs non déclarées**
- 720 × 576, entrelacé, 25 im/s, 4:3, MP@ML ; pas de description de couleur (ligne « non déclaré ») ; contrôle d'ordre de sortie « en attente » (passe en cours, 42 %).

## 4. Maquettes existantes à mettre à jour

| Fichier | Changement |
|---|---|
| `SyntaxView.dc.html`, `Syntaxe.dc.html` | colonne **Interprétation** remplie partout : valeurs nommées (BT.709, PQ, High, `pic_struct` « trame haute puis basse »), unités (Mb/s, cd/m², ms, px) ; une ligne en erreur de conformité marquée comme les erreurs de syntaxe, avec lien vers son message ; SEI nouvellement décodées (mastering display, CLL, HDR10+, bar data, CEA-708 : nombre de paquets) |
| `Report.dc.html` | famille Vidéo avec sous-familles **Ordre des unités, Profil, Niveau, Ordre de sortie, Systèmes (13818-1), DVB, HDR** ; filtre par sous-famille ; message de niveau avec valeur déclarée, valeur mesurée et limite |
| `Reglages.dc.html` | section **Conformité vidéo** : une case par sous-famille, avec « tout cocher / décocher » ; **DVB décochée par défaut**, à activer explicitement (mention : sans effet hors TS) ; une case « contrôler la conformité après l'indexation » (cochée par défaut) |
| `DataPanel.dc.html` | les lignes profil, niveau et tier existantes renvoient à la fiche |
| `Etats.dc.html` | états de la fiche : aucune vidéo, passe en cours, passe annulée, flux sans paramètres actifs lisibles |

## 5. Écran nouveau : la fiche en clair

Contenu (voir §3) : en-tête (vidéo choisie, codec, séquence n sur N avec ses images de début et de fin, sélecteur de séquence, résumé « n erreurs · n avertissements »), puis **sept thèmes** repliables : Image, Cadence, Codage, Couleur, HDR, Accès, Débit. Chaque ligne : libellé, valeur lisible, verdict (LED ou forme), et deux actions : **aller au message** (si un message existe) et **aller au champ** (vue Syntaxe, champ sélectionné). Une ligne peut porter plusieurs messages (compteur).

Ligne type :

```
Débit   HRD 40 Mb/s (VBR, CPB 30 Mbit) · mesuré 18,2 Mb/s   ✗ niveau 4.0 High : max 30 Mb/s   [message] [champ]
```

**Emplacement : deux variantes à présenter côte à côte** (le porteur choisira) :
- **Variante A — onglet « Fiche »** à côté de Syntaxe, avec sa LED d'état comme les autres onglets ;
- **Variante B — bascule « Brut / Lisible »** en tête de la vue Syntaxe : la fiche remplace l'arbre des paramètres actifs, l'arbre de l'access unit reste à droite.

Les deux variantes en FR et EN, thèmes clair et sombre, et à 1366 × 768.

## 6. Questions ouvertes (deux variantes au plus pour chacune)

1. Emplacement de la fiche (§5, variantes A et B).
2. Valeur brute dans la fiche : au survol de la ligne, ou en seconde colonne discrète.
3. Résumé de conformité dans la barre d'état ou sur la LED de l'onglet seulement.

## 7. Livrables attendus

- Fichiers `.dc.html` mis à jour (§4) et nouveau(x) fichier(s) pour la fiche (§5), FR/EN, deux thèmes, tokens seulement ; variantes côte à côte sur une page canevas.
- `tokens.css` complété si un jeton est nécessaire (déclaré dans les deux thèmes, contraste AA), en particulier pour les états « en attente », « non applicable », « non déclaré ».
- Une section **M8e** dans `design/HANDOFF.md` (même format que M8b) : page canevas, données d'exemple, fichiers modifiés et nouveaux avec leurs cibles React, décisions à faire valider (datées), comportements, jetons.
- Captures de contrôle des écrans principaux (FR, sombre, 1366 × 768 et 1920 × 1080).
