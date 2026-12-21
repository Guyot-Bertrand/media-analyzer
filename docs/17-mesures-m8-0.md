# Mesures de M8-0 : étape préparatoire (alignement de chaque vidéo, points de reprise sur P)

> Spec : `docs/superpowers/specs/2026-12-20-m8-0-preparatoire-design.md` (§8, critères de performance). Plan : `docs/superpowers/plans/2026-12-20-m8-0-preparatoire.md` (Tâches 0 et 10). Branche `feat/m8-0`, tête mesurée : 30dee8d ; référence : `main` à d1d233a (0.8.0).
> Date : 2026-12-21.
> Machine : celle de `14-mesures-m7.md` (Intel NUC, i7-10710U, 31 Gio, Ubuntu 24.04, noyau 6.8.0-155), **machine de bureau partagée** : la charge est relevée, jamais corrigée par une reprise.

## 1. Méthode

- Banc : `cargo run --release -p ma-ts --example index_bench -- --file <f> --align-steps 200 --json <sortie>`, hors interface, sur `corpus/generated/mpts_long.ts` (1 575 000 unités) et `uhd_big.ts` (HEVC 2160p50, 0 unité). Mêmes arguments des deux côtés.
- `main` est construit dans un worktree temporaire (supprimé ensuite, avec sa cible). Trois exécutions par fichier et par côté, **entrelacées** (main, branche, main, branche…) pour répartir la charge ; médiane retenue. La charge à 1 min est relevée avant chaque paire (de 1,6 à 3,5 selon les séries).
- Critères (spec §8) : `index_ms` de la branche au plus 1,10 × celui de `main` ; `db_bytes` au plus celui de `main` ; `align.{far,near}.p95_us` comparés (PERF.STEP tenu si `align.near.p95_us` < 5 000 ; `near` est `null` sur ces deux fichiers, qui n'ont pas de 2e segment).

## 2. Résultats finaux (tête 30dee8d)

Médianes de 3 exécutions entrelacées.

| Fichier | Mesure | `main` | branche | Rapport |
|---|---|---|---|---|
| `uhd_big` | `index_ms` | 4307 | 3053 | **×0,71** |
| `mpts_long` | `index_ms` | 4137 | 4146 | **×1,00** |
| `uhd_big` | `db_bytes` brut (`.sqlite` + `-wal`) | 9 695 240 | 9 879 440 | +1,9 % |
| `mpts_long` | `db_bytes` brut | 192 147 440 | 193 454 424 | +0,7 % |
| `uhd_big` | contenu après point de contrôle complet | 1715 pages | 1715 pages | identique |
| `mpts_long` | contenu après point de contrôle complet | 44 950 à 45 023 pages | 44 667 pages | −283 à −356 pages |
| `mpts_long` | `align.far.p95_us` (série 6821e7e) | 137,6 (série 1) | 87,1 (série 1) | meilleur |
| `uhd_big` | `align.far.p95_us` (série 6821e7e) | 2,5 | 1,9 | meilleur |
| deux fichiers | `align.near.p95_us` (série 6821e7e) | `null` | `null` | sans objet |
| `mpts_long` | `align.during_index.p95_us` (série 6821e7e) | 194,8 | 0,4 | meilleur |

Les valeurs d'alignement viennent de la première série complète (tête 6821e7e). Les correctifs de la revue finale (une image `Complete` pendant l'indexation le reste) le touchent un peu ; une mesure après eux (une exécution, charge à 1 min de 0,1) donne sur `mpts_long` `align.far.p95_us` 89,4 et `align.during_index.p95_us` 0,4, soit le même ordre que la série 6821e7e. Les mesures d'indexation sont celles de la série finale (`final2`), 3 paires entrelacées, charge à 1 min de 2,5 à 3,5.

## 3. Historique de la mesure d'indexation

| Tête | `uhd_big` | `mpts_long` | Remarque |
|---|---|---|---|
| 6821e7e (1re série) | ×1,106 (5009 contre 4530 ms) | ×1,035 | `uhd_big` hors critère : tâche 10 bloquée |
| 8631f86 | ×0,70 | ×1,11 | `uhd_big` corrigé ; `mpts_long` hors critère |
| e1abbe4 puis 30dee8d | ×0,71 | ×1,00 | critères tenus |

### 3.1 `uhd_big` : placement du code, pas du travail en plus

Profils `callgrind` sur un préfixe de 376 Mo : même nombre d'instructions (+0,1 %), mêmes défauts de cache, mais +37 % de branchements mal prédits, tous dans `Framer<Hevc>::push`. Le code machine de la fonction est identique octet pour octet ; seule son adresse change (le code ajouté ailleurs la décale). La boucle chaude `position(|&b| b == 1)` voit alors sa paire fusionnée comparaison-saut chevaucher une frontière de 32 octets : sur ce processeur (famille Skylake), la mitigation microcode de l'erratum JCC exclut ce bloc du cache de micro-opérations, d'où un ralentissement par octet de flux vidéo. Correctif (8631f86) : recherche vectorisée par `memchr::memchr` dans `crates/ma-es/src/framer.rs`, à sémantique identique et moins sensible au placement ; `memchr` était déjà dans l'arbre. La mesure sur `uhd_big` est donc meilleure que `main`, sans rapport avec l'alignement lui-même.

### 3.2 `mpts_long` : lots d'unités trop nombreux et peu remplis (Ruling 12)

L'indexation de `mpts_long` est limitée par l'écrivain SQLite. À chaque publication (100 ms), la branche envoyait un lot par programme, restes compris, soit une rafale de plus de lots que la file (`WRITE_QUEUE`, 16) : l'indexeur bloquait pendant toute une transaction, puis l'écrivain attendait. Sur `main`, un écrivain plus lent par ligne masquait ce creux ; le tri des unités par piste l'a rendu visible. Le Ruling 12 interdit d'agrandir la borne mémoire (file plus profonde rejetée). Correctif (e1abbe4, note de doc 30dee8d) : `publish_units` réunit unités, segments et horizons de tous les programmes dans un seul envoi, découpé en lots pleins ; `drain_units` réunit de même les lots pleins. Résultat : 212 à 216 lots de ~7 400 lignes (contre 348 de ~4 500 avant), blocage de l'indexeur sur l'envoi des unités ramené de 1,5 s à 0,3–0,5 s. Le pic côté producteur croît avec le nombre de programmes (documenté sur `drain_units`). Option non retenue : file comptée en lignes.

## 4. Taille de la base (Ruling 13)

Le critère « `db_bytes` au plus celui de `main` » vise la place des données. `db_bytes` brut est la somme de `.sqlite` et `-wal` à la fin de `join`, base encore ouverte (WAL, `synchronous=OFF`, point de contrôle automatique à 1000 pages) : il dépend de l'avancement du dernier point de contrôle, donc du calendrier des validations, et non des données (±0,2 à 0,4 Mo entre passes d'un même binaire). Le jugement se fait donc sur le **contenu après point de contrôle complet** (`wal_checkpoint(TRUNCATE)`, pages de 4096 octets) :

- `uhd_big` : 1715 pages des deux côtés, aucune page libre, `frames` et `pcrs` identiques au page près ; la table `track_segments` (1 page, 0 ligne) prend la place de `units_unaligned`, disparue : coût nul.
- `mpts_long` : 44 667 pages contre 44 950 à 45 023 sur `main`, soit 1,1 à 1,4 Mo de moins (unités triées par (PID, rang) avant écriture, ce qui regroupe les pages).

Critère tenu sur le contenu. Le `db_bytes` brut est plus haut de 1,9 % (`uhd_big`) et 0,7 % (`mpts_long`) : écart de WAL non tronqué (le WAL de la branche atteint 10 à 11 Mo sur `mpts_long` contre 8 à 9 Mo, car l'écrivain, qui n'attend plus, prend jusqu'à 16 lots pleins par transaction).

**Idée pour plus tard (pas dans cette branche)** : tronquer le WAL à la fin de l'indexation (`wal_checkpoint(TRUNCATE)` par l'écrivain, ou `journal_size_limit`) ; l'espace disque transitoire retomberait à la taille du contenu (7 024 640 octets pour `uhd_big`, contre ~9,7 Mo sur `main`). Il change le comportement de la base (blocage possible si un lecteur tient un instantané) : sujet à part.

## 5. Écarts consignés à l'exécution

- Les lots d'unités sont triés par (PID, rang) avant écriture (Tâche 6) : ils gardent la taille de la base sous celle de `main` ; sans ce tri, `db_bytes` montait de 0,65 % (Tâche 6 avant le tri, tête dc17105, `index_bench` sur `mpts_long` : 194 697 168 octets contre 193 439 056 sur `main`).
- Les unités sans instant (« untimed ») sont bornées en position, à [o − écart, o + écart] (Tâche 8, 2e fix) : sinon l'alignement d'une piste absente longtemps restait partiel à vie.
- Ruling 12 (borne mémoire inchangée, lots moins nombreux et plus pleins) et Ruling 13 (critère de taille jugé sur le contenu) : voir §3.2 et §4.
- Époques : le saut de PCR en avant n'ouvre une époque qu'au-delà d'1 s (Ruling 1 révisé), plafonnées à 4096 par programme.
