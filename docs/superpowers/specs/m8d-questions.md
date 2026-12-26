# M8d — DASH : questions pour le porteur

> Projet du 2026-12-23, à trancher avant d'écrire le plan M8d. Les exigences proposées sont dans `requirements/m8/dash.yaml` (statut `draft`) ; elles citent ces questions par « Q1 » à « Q9 ». Dans le brief de design et les maquettes, « M8c » désigne cette étape.
> Déjà décidé, non rediscuté : MPD statiques seulement (dynamique → avertissement, direct en M14) ; AdaptationSet audio sans analyse des trames (M9) ; aucun déchiffrement ; identifiants d'URL montrés ; tests en local sans Internet ; tout est borné dans le temps ; une ressource distante ne désigne jamais un fichier local.

Les questions vont de la plus importante à la moins importante.

## Q1. Quels modes d'adressage, et jusqu'où ?

DASH a quatre façons de décrire les segments : `SegmentTemplate` avec `$Number$`, `SegmentTemplate` avec `SegmentTimeline` (`$Time$` ou `$Number$`), `SegmentList`, `SegmentBase` (un seul fichier découpé par son `sidx`). S'y ajoutent deux cas plus rares : des segments **TS** (profils mp2t) et des éléments **xlink** (une Period ou un AdaptationSet chargé depuis une autre URL).

- **A. Les quatre adressages en fMP4, TS et xlink signalés seulement.** Le TS se branche sur les lecteurs de M8a (peu de travail en plus, un cas de corpus à écrire à la main) ; xlink donne une information « non résolu ».
- **B. A sans le TS.** Plus court, mais un MPD mp2t ne s'analyse pas (on n'aurait que le contrôle du manifeste).
- **C. A plus la résolution de xlink** (au chargement, profondeur 1, mêmes règles de sécurité). Utile surtout pour l'insertion publicitaire en direct, donc peu pour des MPD figés.

**Recommandation : A.** FFmpeg produit les quatre adressages ; le TS coûte peu ; xlink sert surtout au direct (M14).

## Q2. Plusieurs Period : comment suivre « la même » Representation ?

Une Representation n'existe que dans sa Period. Pour analyser un contenu de bout en bout, il faut retrouver sa suite dans la Period suivante (qui peut avoir d'autres codecs ou résolutions, par exemple une publicité).

- **A. Une Period à la fois.** On analyse une Representation dans sa Period seulement. Simple, mais pas de vue d'ensemble, et pas de contrôle de la jonction.
- **B. Suite automatique, puis choix de l'utilisateur.** On cherche dans la Period suivante le même `@id` d'AdaptationSet et de Representation ; à défaut, même type et débit le plus proche ; à défaut, l'analyse s'arrête à la fin de la Period avec un message. Discontinuité déclarée à chaque jonction (comme `EXT-X-DISCONTINUITY`), changement de codec ou de résolution admis (traité comme un changement de PMT en HLS, « selon la position »).
- **C. Suite seulement si le MPD la déclare** (descripteur `period-continuity` ou `AssetIdentifier`). Exact, mais les packagers le mettent rarement.

**Recommandation : B**, avec C pris en compte quand il est présent (il est alors prioritaire).

## Q3. Quel niveau de conformité ?

- **A. ISO/IEC 23009-1 seulement** : syntaxe, attributs obligatoires, cohérence des Period, de la SegmentTimeline, des durées, de l'alignement, du débit, et les contraintes d'adressage des profils on-demand et live.
- **B. A plus une liste courte de règles DASH-IF IOP**, en avertissement et étiquetées « IOP » : segments dans ±50 % de `@duration`, mêmes codecs dans un AdaptationSet, `@bitstreamSwitching` vérifié sur les segments d'initialisation, `InbandEventStream` déclaré pour chaque schéma d'`emsg`.
- **C. Validation complète par le schéma XSD**, plus IOP complète. Lourd (analyseur XML validant, schémas à embarquer) pour un gain faible.

**Recommandation : B.** Les contraintes CMAF des segments sont déjà vérifiées par M8b (MP4.CHECK.06).

## Q4. MPD dynamique : quels segments considérer ?

Décision 3 : on analyse « ce qui est listé à la lecture ». Avec une SegmentTimeline, c'est clair. Avec un `SegmentTemplate` à `$Number$` sans timeline, le MPD ne liste rien : la fenêtre se calcule avec l'heure courante (`availabilityStartTime`, `timeShiftBufferDepth`).

- **A. Fenêtre calculée avec l'horloge de la machine au moment de la lecture**, puis reconstitution (décision 12) avant et après, par sondage. Dépend de l'heure de la machine (et d'un MPD dont le flux est arrêté, la fenêtre « actuelle » peut ne plus exister, mais la reconstitution retrouve ce qui reste).
- **B. Pas de fenêtre calculée : seule la reconstitution par sondage**, en partant du `startNumber`. Indépendant de l'horloge, mais lent si le numéro de départ est loin des segments présents.
- **C. Avertissement seulement, sans analyse** pour ce cas.

**Recommandation : A**, avec l'heure de calcul citée dans le message. Pour `$Time$`, on ne prolonge que si la durée des segments est constante.

## Q5. Contraintes de profil : erreur ou avertissement ?

Un MPD qui déclare `isoff-live` mais utilise `SegmentList`, par exemple.

- **A. Avertissement** : le contenu reste lisible, c'est la déclaration qui est fausse.
- **B. Erreur**, comme une violation de norme.

**Recommandation : A.** Les erreurs restent pour ce qui empêche ou fausse la lecture.

## Q6. Sondage des segments calculés : tous, ou un échantillon ?

Un modèle peut décrire beaucoup de segments (3 h en segments de 2 s × 5 Representations = 27 000 requêtes).

- **A. Tous, comme en HLS** (4 connexions, tâche de fond annulable). Cohérent, exhaustif, mais long sur les gros MPD.
- **B. Échantillon** : premier, dernier, un sur N, plus tous ceux de la Representation analysée. Rapide, mais un trou peut passer inaperçu.
- **C. A par défaut, avec un réglage « sonder au plus N segments par Representation »** (section OTT).

**Recommandation : A**, comme HLS ; C si les mesures montrent que c'est trop long sur réseau local.

## Q7. Sous-familles du rapport DASH

Proposition : **MPD** (syntaxe, attributs), **Period**, **Adressage** (modèle, liste, `SegmentBase`), **SegmentTimeline**, **Profil**, **Joignabilité**, **Alignement**, **Déclaré** (codecs, résolution, débit), **Événements**, **Protection**, **Direct**. La maquette du rapport utilise déjà MPD, SegmentTimeline et EventStream.

- **A. Cette liste.**
- **B. Moins fin** : MPD, Segments, Alignement, Déclaré, Événements, Protection.

**Recommandation : A**, plus proche de la maquette et plus utile au filtre.

## Q8. Segments calculés dans la vue Manifeste et nombre de segments

Une SegmentTimeline peut décrire des milliers de segments en quelques lignes.

- **A. Segments déroulables sous l'élément, par pages de 100**, pour la Representation choisie, liste virtualisée ; borne de calcul à 200 000 segments par Representation (au-delà, message).
- **B. Pas de segments dans la vue Manifeste**, seulement dans l'onglet Segments ; la vue Manifeste reste le texte seul.
- **C. Tout déroulé d'un coup.** Risque de gel sur une longue timeline.

**Recommandation : A** (c'est ce que montre la maquette, « C » en trame de points).

## Q9. Forme du chemin DASH dans le rapport

- **A. Rang pour Period et AdaptationSet, `@id` pour Representation et Event** : `Period[0]/AdaptationSet[0]/Representation[v720]` (forme de la maquette).
- **B. `@id` partout quand il existe** : `Period[p0]/AdaptationSet[0]/Representation[v720]`. Plus lisible, mais ambigu si un `@id` vaut un nombre.

**Recommandation : A**, avec la ligne de l'élément en plus pour le clic vers la vue Manifeste.

## Points mineurs (choix proposés, à corriger si besoin)

- Origine des segments : `SegmentTemplate` → « calculé » ; `SegmentList` et références d'un `sidx` → « listé ».
- Le `sidx` d'un `SegmentBase` est lu par le contrôle de fond, pas à l'ouverture (l'arbre dit « segments à lire » en attendant), pour tenir les 2 s.
- AdaptationSet de texte (`stpp`, `wvtt`) et de miniatures : listés et contrôlés, sans analyse (M10, M12).
- Le statut `planned` demandé pour les nouvelles exigences n'existe pas dans `cargo xtask` (draft, validated, implemented) : elles sont en `draft`.
- `NET.HTTP.07` dit encore qu'un manifeste HTTP peut désigner des segments en `file://`, contraire au Ruling 11 de M8a appliqué dans le code. À corriger dans `sources.yaml` (non modifié ici).

## Décisions du porteur (2026-12-23)

- **Q1 : A**, avec une précision : la résolution de `xlink` et le direct sont renvoyés à **M14, qui devient obligatoire** (à inscrire dans le plan M8d et la feuille de route).
- **Q3 : B**, en restant souple : la liste des règles DASH-IF IOP peut être complétée au fil du plan ou de l'exécution si un cas utile apparaît.
- **Q2, Q4 à Q9 : recommandations acceptées** (B avec C prioritaire ; A ; A ; A ; A ; A ; A). Points mineurs acceptés.
