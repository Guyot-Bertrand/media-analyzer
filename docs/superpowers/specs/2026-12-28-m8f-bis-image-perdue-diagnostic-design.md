# M8f-bis : image perdue visible, export de diagnostic

Conception approuvée par le porteur le 2026-12-28. Placement : M8, après la fusion de M8f, avant M8g. Pas de version (0.10.0 à la fin de M8g). Cause établie : `.superpowers/debug/first-iframe-missing.md` (non commité).

## But

Sur une capture légèrement corrompue, une image (souvent une I) disparaît aujourd'hui sans le dire : le bandeau saute 80 ms, les numéros sont faux et tout son GOP devient « non décodable » sans que la cause soit visible. Une image dont il reste une trace doit avoir sa case, dire ce qui lui manque et montrer ce qu'on en sait. L'utilisateur doit aussi pouvoir transmettre un cas rencontré loin de la machine de développement.

## Décisions du porteur

- La case apparaît au minimum, avec « non décodable » ou un libellé plus précis et les informations collectées.
- L'image retrouvée est une entrée à part entière de l'index (solution A) et **prend un numéro**.
- Le principe vaut pour toute capture ; seul le TS est traité aujourd'hui.
- Export de diagnostic : bouton utilisable après coup, **texte seulement**, noms de fichiers, dossiers et serveurs fabriqués.
- Pas de case sans trace d'image.
- **Capture commençant au milieu d'une image : une case dès que des octets vidéo sont reçus** (2026-12-28), même sans trou de cadence, quitte à l'avoir en tête de presque toutes les captures et à décaler les numéros d'un rang.

## Hors champ

Décodage partiel étendu (images suivantes sur fond gris, jeux de paramètres pris au GOP suivant) ; extrait binaire du TS ; MP4, fMP4 et ES ; réparation du fichier.

## Approches

- **A, entrée dans l'index (retenue)** : une seule vérité ; bandeau, « Aller à », rapport, export et analyses la voient. Coût : format de la base interne, contrat, numérotation différente sur les fichiers abîmés.
- **B, case fantôme dans le bandeau** : plus léger, mais non sélectionnable comme les autres, absente ailleurs, et les numéros restent faux.

## Image retrouvée

### Notion commune à tous les formats

L'entrée d'index reçoit une **intégrité** : entière, abîmée (l'actuel `damaged`), ou **début perdu**, avec sa raison et ce qui a été reçu (octets, position du premier paquet reçu, paquets perdus quand on les connaît). Le type d'image peut être « inconnu » (aujourd'hui il ressort « P » par défaut). PTS et DTS disent s'ils sont lus ou **estimés**. Ces notions vivent dans `ma-core`, sans rien de propre au TS.

### Cas à reconnaître (TS ; H.264, HEVC, MPEG-2)

| Cas | Trace | PTS, DTS |
|---|---|---|
| PES reçu, début de la 1re tranche perdu | PES avec perte et sans tranche, fermé au PES ou à l'AUD suivant au lieu d'être fondu dans le suivant | lus |
| Paquet PUSI perdu au milieu du flux | perte, et trou d'une image dans la cadence | estimés |
| Capture commençant au milieu d'une image | octets vidéo avant le premier PUSI (avec ou sans trou de cadence) | estimés si un trou d'une image concorde, sinon **inconnus** |

Règles :
- **Pas de case sans trace.** Une entrée n'est créée que si des octets de l'image ont été reçus, ou si une perte coïncide avec un trou de cadence. Une coupe sans perte au milieu d'un GOP (même écart de 80 ms) n'en crée pas.
- **Plusieurs images d'affilée : une case par image** (porteur, 2026-12-28). Leur nombre se déduit de la cadence et des PTS des images d'avant et d'après la perte. Elles sont rangées en ordre de présentation à l'endroit de la perte (leur ordre de décodage entre elles est inconnu), de type inconnu, au PTS estimé, avec un message.
- **Nombre indéductible : une seule case** « Perte, nombre d'images inconnu », avec la raison. Cas : saut d'horloge ou discontinuité de PTS à l'endroit de la perte ; cadence variable ou non établie ; durées d'image inégales (3:2, répétitions) qui laissent deux comptes possibles. La numérotation d'après est alors dite approximative.
- **Segment absent** (HLS, DASH ; à l'ouverture ou perdu à la lecture) : ni case ni message à sa jonction, la ligne « absent » dit déjà ce qui manque (SEG.MISSING.01). Les pertes à l'intérieur des segments reçus gardent leurs cases, sauf quand l'écart entre les images datées qui les entourent passe par la jonction (limites : « Reports de M8f-bis », `docs/05-feuille-de-route-mvp.md`) ; l'image abîmée au bord de la jonction garde sa marque. Les images reçues dont des références peuvent être dans le segment absent (têtes sautables d'un GOP ouvert, segment qui ne commence pas sur un point d'accès) sont dites « Dégradée » jusqu'au point d'accès suivant, avec « segment absent » pour cause, puisqu'aucune image n'est à nommer.
- **Perte très longue** (plus de 10 s) : une seule case « environ N images perdues » ; la numérotation d'après est dite approximative. Borne contre les fichiers hostiles.
- Un flux sans perte **qui commence sur un début d'image** ne change pas d'un octet : mêmes entrées, mêmes numéros.
- L'entrée de début de capture est la première en ordre de décodage (position sûre). Son PTS n'est estimé que si le trou concorde avec la structure des images qui suivent ; sinon il reste inconnu, et le bandeau la place en tête. Elle ne prend jamais le PTS d'un trou qui appartient à une autre image.

### Ce qui est jeté sans rien dire

Les octets d'avant le premier PUSI et les images reçues avant la première PMT donnent un message dans le rapport (combien, pourquoi). Les images d'avant la PMT ne sont pas indexées dans ce lot.

### Décodage et affichage

- Image au début perdu et indécodable : case sans miniature, libellé « Début perdu » ou « Image tronquée au début du fichier ».
- Image abîmée mais décodée : miniature avec la marque « Dégradée » (au-delà de l'infobulle actuelle).
- Images qui dépendent d'une image perdue ou abîmée : marquées jusqu'au prochain point d'accès. Celles que le décodeur ne sort pas restent « Non décodable », avec la raison qui nomme l'image manquante.
- Survol et sélection : raison, octets reçus, position, paquets perdus, PTS avec « estimé ».

### Effet sur les analyses

L'entrée au début perdu est **exclue** de la conformité, des buffers, de la dérive, de l'alignement audio, des tailles et débits par image et de la recherche de point d'accès ; chacune le dit « non jugé » avec la raison, jamais vert à cause d'elle. Un PTS estimé n'accuse personne.

**Amendement du porteur (2026-12-29)** : l'image coupée par le début de la capture est un bord normal. Elle reste exclue des analyses et dite avec sa raison, mais n'empêche pas le vert.

## Export de diagnostic

« Exporter un diagnostic » (menu Fichier et Aide), disponible dès qu'un fichier est ouvert, même si l'ouverture a échoué. Fichier texte, lisible avant envoi :

1. version de l'application et de FFmpeg, mode de décodage, système (sans nom de machine ni d'utilisateur) ;
2. conteneur, programmes, pistes et codecs ;
3. paquets TS : les 500 premiers et 200 de part et d'autre de l'image sélectionnée (numéro, PID, compteur, PUSI, champ d'adaptation, PCR ; en-têtes PES ; types d'unités vidéo) — **aucun octet de charge** d'image ou de son ;
4. les entrées d'index autour de ces paquets (numéro, type, PTS, DTS, intégrité, point d'accès, raison de non-décodage) ;
5. messages du rapport (comptes par identifiant, puis les premiers), journal d'événements de l'application, mode de décodage et replis, résultat ou refus du décodage pour les images autour de la sélection. Le texte brut de FFmpeg n'est **pas** capturé (il ne l'est nulle part aujourd'hui) ; l'en-tête du fichier le dit (choix du réalisateur de la conception, à revoir si un cas le demande).

Noms de fichiers, dossiers, hôtes, chemins d'URL, paramètres et identifiants sont remplacés par des noms fabriqués (`fichier-1`, `hote-1`), partout. Le masquage se fait champ typé par champ typé ; tout texte libre est remplacé par défaut, sans recherche-remplacement. Les noms de service et autres textes tirés du flux (SDT, métadonnées) sont remplacés aussi. Taille bornée (quelques Mo). Le fichier dit en tête ce qu'il contient et ne contient pas. Aucun envoi automatique.

### Ce que le code impose

- Un paquet embrouillé ne compte pas comme une perte : il garde sa propre raison et ne donne jamais « Début perdu ».
- « Non décodable » vient aujourd'hui du point d'accès, pas du décodeur : après une I perdue au milieu du flux, les P suivantes passent pour décodables. La marque de dépendance et « le décodeur n'a rien rendu » demandent un état nouveau.
- Le lot se planifie sur `main` après la fusion de M8f, et réemploie ses drapeaux d'horodatage (`StampFlags`) et ses raisons « non jugé ».

## Contraintes

Celles de M8 : le moteur n'émet aucun texte, le contrat ne fait que grossir, textes `.ftl` fr et en, jamais accuser un flux conforme, jamais de vert sans jugement, dire la vraie cause. Indexation : au plus +2 % sur `mpts_long`. Entrées hostiles bornées. Pas de passage par Claude Design (carte du bandeau et dialogue d'export existants).

## Acceptation

- Les variantes du rapport de cause (corpus amputé, fabriqué par le testkit), chacune avec son résultat attendu :
  - PES reçu, début de tranche perdu : entrée au PTS exact ;
  - PUSI perdu au milieu du flux avec un trou d'une ou plusieurs images : autant d'entrées au PTS estimé ; début de capture au milieu d'une image : entrée au PTS estimé ou inconnu ;
  - nombre indéductible ou perte de plus de 10 s : une case unique et un message ;
  - images d'avant la PMT : message seul.
  Pour les deux premiers groupes : toutes les images retrouvées, PTS des voisines inchangés, numéros égaux à ceux du fichier intact.
- Témoins : coupe sans perte sur un début d'image, et tout le corpus sain : aucune entrée ajoutée. Coupes au milieu d'une image B non référencée, et sans trou visible : une entrée au PTS juste ou inconnu, jamais faux.
- Export : aucun nom réel ni octet de charge dans le fichier (test sur noms et contenu témoins), y compris pour une URL avec identifiants.

## Laissé au réalisateur

Forme de stockage de l'intégrité, seuils de cadence pour reconnaître un trou (dans le sens prudent), mise en page du texte d'export, libellés exacts.
