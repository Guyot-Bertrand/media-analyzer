# M8g : copie locale à noms choisis par l'application

Conception, 2026-12-28. Placement : M8, après M8f-bis. **Fin de M8g : version 0.10.0** (avec l'accord du porteur pour tag et publication). Contour : docs/05, « Reports de M8d » (points « Réglé par M8g »).

## But

La copie locale d'un contenu HLS ou DASH reproduit aujourd'hui l'arborescence du serveur (`hôte/chemin`). Les noms viennent du serveur et de l'utilisateur, d'où des limites acceptées en attente : lecteurs qui sortent du dossier (« # », « ? », « & », « $$ »), liens symboliques posés pendant une copie, collisions entre playlist et dossier, fichiers « .old-N ». La copie doit être confinée par construction, pour tout lecteur, tant qu'elle reste où elle a été écrite. **Limite qui demeure** : déplacée ensuite dans un dossier dont le nom contient « # » ou « ? » (« &…; » pour un MPD), FFmpeg coupe le chemin du dossier, quels que soient les noms intérieurs ; `INSTALL.md` la garde.

## Décisions du porteur

- Noms choisis par l'application, table de correspondance, originaux gardés (2026-12-26).
- **L'arborescence du serveur est remplacée**, pas proposée en option (2026-12-28).
- Aucune migration : l'application n'est pas encore utilisée. Aucune reprise des anciennes copies, aucun code de compatibilité ; une ancienne copie reste un manifeste local ordinaire.
- Pas de correctif séparé des limites que ce lot fait disparaître.
- DASH : une requête qui change à chaque segment est **copiée**, pas laissée distante (2026-12-29).
- Destination d'une copie DASH : « & » suivi plus loin d'un « ; », comme les autres cas déjà refusés parce que FFmpeg lit mal le chemin, reste refusé avec un message ; les autres « & » et « $$ » donnent un avertissement (2026-12-29).
- Une Representation DASH non choisie est dite « non copiée » à l'ouverture de la copie, sans aucune requête au serveur, comme en HLS (2026-12-29).
- `NET.DL.01` change aussi : le balayage des fichiers partiels descend d'un niveau, dans les seuls dossiers créés par l'application (2026-12-29).
- La date du nom de dossier est la date **locale**, connue de l'interface, sans dépendance nouvelle (2026-12-29).

## Approches

- **Remplacer (retenue)** : un seul mode ; les limites disparaissent.
- **Deux modes au choix** : garde la vue fidèle au serveur, mais aussi ses limites, et double les essais.
- **Ne renommer que les noms dangereux** : filtrage de caractères, déjà écarté le 2026-12-26 (la liste des cas n'est jamais sûre).

## Disposition

```
<destination>/<nom de la copie>/
  master.m3u8 | manifest.mpd     réécrit, pour tout lecteur
  v1/ index.m3u8, init.mp4, seg-00001.m4s …
  a1/ …
  origine/                       manifestes reçus, octet pour octet
  correspondance.txt             nom local ↔ adresse d'origine
```

- Tous les noms de la copie sont fabriqués par l'application, dans un alphabet restreint (lettres ASCII minuscules, chiffres, « - », « _ », « . »), sans rien reprendre du serveur, extension comprise : elle est choisie d'après le type connu.
- Le nom du dossier de la copie est fabriqué aussi (hôte assaini et date locale, donnée par l'interface), dans le même alphabet. Un numéro s'ajoute s'il est pris. Le sous-dossier est créé dans le dossier choisi, et **la fenêtre affiche le chemin complet avant de lancer** (porteur, 2026-12-29).
- L'application n'écrit que dans un dossier qu'elle a créé et qui porte sa table. Elle n'écrase, ne déplace ni ne supprime rien ailleurs : plus de « .old-N », plus de « .orig » à côté d'un fichier de l'utilisateur.
- Le chemin du dossier choisi est de la responsabilité de l'utilisateur (porteur, 2026-12-28) ; c'est la seule partie que l'application ne choisit pas. « # » et « ? » restent refusés, comme aujourd'hui, avec un **message d'erreur qui explique brièvement pourquoi** (porteur, 2026-12-28) : FFmpeg coupe le chemin à ce caractère, la copie serait illisible. Restent refusés de même, avec leur cause, les autres chemins que l'application refuse déjà parce que FFmpeg les lit mal, dont « & » suivi plus loin d'un « ; » (porteur, 2026-12-29). Pour une copie **DASH** dont le chemin contient un autre « & » ou « $$ », la fenêtre **avertit au moment du choix**, avec une courte explication (FFmpeg peut lire un dossier voisin au lieu de la copie), et laisse continuer. La limite reste dans `INSTALL.md`.

## Manifestes

- **HLS** : chaque URI est remplacée par le nom local relatif ; les numéros de ligne ne changent pas.
- **DASH** : `BaseURL`, `SegmentTemplate` (`$Number$`, `$Time$`, `$Bandwidth$`, `$RepresentationID$`), `SegmentList` et `SegmentBase` pointent vers des noms locaux ; la ligne de chaque élément ne change pas. Un modèle dont les noms ne se laissent pas réécrire fidèlement est développé ou dit non copiable, avec la raison. Le MPD réécrit ne contient que ce qui est copié : ni les Representations non choisies ou non copiables, ni l'AdaptationSet ou la Period qui n'en ont plus, ni ce qui les citait. Une Period retirée ne laisse pas de trou : les autres se suivent (porteur, 2026-12-30).
- **Direct** : le manifeste réécrit est celui d'un contenu fini (porteur, 2026-12-30). HLS : `EXT-X-ENDLIST` ajouté à la fin, type `EVENT` écrit `VOD`, balises de basse latence (`EXT-X-PART`, `EXT-X-PART-INF`, `EXT-X-PRELOAD-HINT`, `EXT-X-RENDITION-REPORT`, `EXT-X-SERVER-CONTROL`) retirées de toute playlist copiée. DASH : `type="static"`, attributs du direct retirés, segments de la fenêtre écrits en `SegmentTimeline` à leur numéro et à leur instant, chaque Period ramenée du premier au dernier segment à copier (la durée est fixée au plan : un segment que le serveur n'a plus au téléchargement, bord de la fenêtre compris, reste dans le manifeste et est dit absent) ; une Representation ou une Period sans aucun segment dans la fenêtre est retirée. Si une durée est inconnue (`SegmentBase` dans une Period sans fin, segment sans durée), ou si le MPD relu ne désigne pas les mêmes segments, il reste en direct. L'application, qui lit l'original, dit toujours « copie d'un direct ».
- **L'application analyse les originaux** (`origine/`) et trouve les fichiers par la table : mêmes messages de conformité qu'en ligne, sauf ceux qui tiennent au réseau. La vue Manifeste montre l'original. Les manifestes réécrits servent aux autres lecteurs.
- Restent comme aujourd'hui : les adresses volontairement distantes (clés, données de session, pilotage, intercalaires, variantes HLS non choisies), comptées et dites ; une requête DASH qui change à chaque segment est copiée comme une autre ; les URI refusées (`file:` et semblables) ; la réécriture en UTF-8, les octets reçus restant dans `origine/`.
- Ouverture : le manifeste racine ou une playlist réécrite passe par la table. Sans table : manifeste local ordinaire. Table invalide : copie refusée, avec la raison. Une adresse absente de la table est « non copiée » et aucune requête ne part ; seules les entrées « distant » peuvent aller en ligne. Une variante ou une Representation non choisie n'a pas d'entrée : l'application la dit « non copiée » à l'ouverture, sans requête au serveur. Dans le manifeste réécrit, la variante garde son adresse absolue, pour les autres lecteurs ; la Representation n'y est plus (amendé le 2026-12-30).

## Table de correspondance

Fichier texte versionné, lisible : une ligne par fichier local avec l'adresse d'origine, l'adresse finale après redirection (les URI relatives s'y résolvent), la taille et l'état (copié ; absent avec sa cause ; **distant**). Elle porte aussi le direct et l'heure de la copie (fenêtres de segments d'un MPD dynamique), le choix fait et l'empreinte des manifestes. Elle est **une donnée non sûre à la lecture** : un nom local hors de l'alphabet, un chemin qui sort du dossier ou un lien est refusé, avec la raison. Les identifiants d'URL y sont gardés (règle du porteur : visibles, outil de diagnostic ; Ruling 28 de M8c).

## Reprise, relance, direct

- La table est écrite, marquée « en cours », avant le premier segment : adresse demandée, choix, empreinte des manifestes reçus. Le dossier est verrouillé tant que la copie s'écrit.
- Relance : on cherche, au premier niveau de la destination seulement, un dossier à table valide. Même adresse et mêmes manifestes : reprise, les fichiers complets sont sautés ; si le choix a changé, la même copie est étendue sans renommer. Manifestes changés (dont un direct) : nouvelle copie, à la nouvelle date un autre jour, « -2 » le même jour (amendé le 2026-12-30) ; elle redemande les segments déjà pris.
- Dans un dossier à table valide, un fichier **listé** dont la taille annoncée a changé est remplacé, quelle que soit la destination. **Fichier abîmé** (décision du porteur du 2026-12-30, Tâche 12c) : à une place que la table dit « copié », un fichier qui n'a plus la taille notée est téléchargé de nouveau et remplacé, même sans preuve au journal de `.verrou` (copie recopiée par `cp -r`) ; si le téléchargement échoue, il est gardé, avec la raison. De même un manifeste reçu, ou réécrit dans une copie finie, dont le contenu a changé. Du texte ou un corps vide n'est jamais accepté à la place d'un média. Le bilan compte ces remplacements, sauf un manifeste réécrit remplacé en élargissant le choix : il devait changer de toute façon, et rien ne dit alors qu'il était abîmé. Limite : un segment abîmé sans changer de taille n'est pas vu. À une place que l'application n'a pas écrite (« etranger », « attendu » sans preuve), un fichier n'est ni remplacé ni supprimé ; un lien, un dossier ou un montage n'est jamais suivi. Un fichier non listé n'est jamais touché ; il est signalé.
- Fichiers partiels : à la racine de la copie ; le balayage au lancement descend d'un niveau, dans les seuls dossiers créés par l'application (ceux à table valide) ; `NET.DL.01` est mis à jour.
- Annulation, espace libre, parallélisme et délais : règles de NET.DL.01 à 03 inchangées (seul le balayage change).
- **Liens posés pendant la copie** : toutes les écritures, renommages, suppressions et lectures se font relativement au dossier de la copie ouvert, en refusant les liens et toute sortie (`openat2` ou équivalent, avec un repli défini pour les noyaux ou systèmes de fichiers qui ne l'ont pas). Les noms fabriqués ne ferment pas cette course à eux seuls.

## Hors champ

Fichier seul (NET.DL.01, nom déjà nettoyé) ; déchiffrement ; xlink et direct (M14) ; export d'une copie vers une arborescence de serveur.

## Contraintes

Celles de M8 : moteur sans texte, contrat seulement agrandi, textes fr et en, jamais accuser un flux conforme, vraie cause dite. Les tests de confinement restent et s'étendent : noms hostiles côté serveur, FFmpeg lisant la copie sans sortir du dossier. `INSTALL.md` et NET.DL.01 à 03 sont mis à jour, les limites disparues retirées.

## Acceptation

- Pour chaque entrée HLS et DASH du corpus : la copie ouverte donne les mêmes messages et les mêmes images qu'en ligne ; FFmpeg seul lit le manifeste réécrit sans accès hors du dossier.
- Avec des noms hostiles (`..`, « # », « ? », « & », « $$ », Unicode, noms longs, playlist et dossier homonymes), aucun n'apparaît dans un nom local et rien n'est écrit hors de la copie.
- « FFmpeg sans accès hors du dossier » se lit : aucun fichier local hors de la copie, et aucun réseau sauf les adresses déclarées distantes.
- Une table trafiquée ne fait lire aucun fichier hors de la copie.

## Laissé au réalisateur

Forme exacte des noms et de la table, choix développement contre réécriture du modèle DASH, partage éventuel du fabricant de noms avec l'export de diagnostic de M8f-bis.
