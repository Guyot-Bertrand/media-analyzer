# Mesures de M8g : copie locale à noms choisis par l'application

> Plan : `docs/superpowers/plans/2026-12-29-m8g-copie-noms-surs.md` (Tâche 12). Branche `feat/m8g`, commit 6a4c1438.
> Date : 2026-12-30.
> Machine : celle de `14-mesures-m7.md` (Intel NUC, i7-10710U, 31 Gio, Ubuntu 24.04), **machine de bureau partagée** : la charge est relevée, jamais corrigée par une reprise.

Aucun seuil n'est imposé à ces mesures : elles disent ce que la nouvelle copie coûte, contre celle d'avant l'étape (b4644e3f).

## 1. Copie de 200 000 segments

`copy_bench` (`crates/ma-open/examples/`, release) : 200 000 segments, la borne de l'application, de 188 octets chacun, servis par un serveur local. Le débit n'est donc pas mesuré, seulement le coût par segment. Deux passages par version, alternés, la référence d'abord ; charge à 1 min au départ de chacun : 3,5, 2,0, 1,8 et 1,8. L'exemple n'existe pas dans b4644e3f : il y a été adapté à l'ancienne interface, hors du dépôt. Médiane des mesures, minimum et maximum entre parenthèses.

| Opération | Avant (b4644e3f) | M8g | Écart |
|---|---|---|---|
| Plan DASH, `SegmentTemplate` | 619 ms (596 à 646) | 430 ms (424 à 434) | -31 % |
| Plan DASH, `SegmentList` | 2 062 ms (1 943 à 2 072) | 1 397 ms (1 324 à 1 462) | -32 % |
| Plan HLS | 1 102 ms (1 045 à 1 121) | 889 ms (876 à 952) | -19 % |
| Copie HLS | 15,3 s (15,1 à 15,5) | 16,9 s (16,8 à 17,0) | +11 % |
| Copie DASH | 14,9 s (14,7 à 15,1) | 17,2 s (17,1 à 17,3) | +15 % |
| Ouverture de la copie HLS | 119 ms (118 à 120) | 593 ms (569 à 624) | +0,47 s |
| Ouverture de la copie DASH | 0,3 ms (0,3 à 0,5) | 433 ms (408 à 447) | +0,42 s |
| Lecture de la table (HLS, 12,2 Mo) | sans objet | 431 ms (365 à 442) | |
| Écriture de la table (HLS) | sans objet | 390 ms (381 à 413) | |
| Mémoire au plus haut, tout le banc | 369 et 373 Mio | 579 et 617 Mio | |

- **Ouverture.** C'est la lecture et le contrôle de la table : environ 2 µs par segment, en temps proportionnel à leur nombre. Au plus 0,6 s, à la borne ; pour une heure de vidéo en segments de 6 s (600 segments), de l'ordre de 1 ms (calculé, pas mesuré). **Non corrigé** : l'ancienne copie n'avait pas de table à lire, et, d'après la lecture du code (sans profil), la lecture ne refait aucun travail inutile.
- **Copie.** De 8 à 12 µs de plus par segment, dont environ 4 pour la table, écrite deux fois ; le reste vient sans doute du journal et des contrôles de nom (pas mesuré à part). Invisible dès que les segments ont une taille réelle.
- **Ce que l'ouverture mesurée ne couvre pas** : elle s'arrête au manifeste analysé. Chercher les 200 000 segments un à un par le résolveur prend de 39 à 42 s dans les deux versions (0,2 ms par segment), sans écart lisible. Un vrai segment vidéo n'a pas été ouvert.

Refaire : `cargo run --release -p ma-open --example copy_bench -- <dossier vide>` (environ 3 min, 2,5 Go de petits fichiers dans ce dossier).

## 2. Fuzz

60 s par cible (consigne de la Tâche 12 ; le plan prévoyait 10 minutes).

| Cible | Exécutions | Par seconde | Plantages |
|---|---|---|---|
| `copy_table` | 340 619 | 5 584 | aucun |
| `copy_rewrite` (nouvelle) | 86 810 | 1 423 | aucun au dernier passage |

`copy_rewrite` réécrit une playlist ou un MPD quelconque, et vérifie que toute adresse de la sortie est un nom fabriqué, une adresse absolue `http(s)`, une autre adresse laissée distante ou un refus, et que le nombre de lignes ne change pas. Ses premiers passages ont trouvé :

- **un défaut du produit** : un saut de ligne autour du « = » d'un attribut disparaissait du MPD réécrit, et décalait les lignes suivantes. Corrigé (`line_breaks_around_an_equals_sign_are_kept`) ;
- deux erreurs de la cible elle-même, qui prenait pour un attribut `URI` un texte qu'aucun lecteur ne lit ainsi.
