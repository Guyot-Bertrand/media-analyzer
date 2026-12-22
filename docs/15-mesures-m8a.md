# Mesures de M8a : sources HLS sur TS

> Spec : `docs/superpowers/specs/2026-12-19-m8-ott-mp4-design.md` (critères de performance d'OTT). Plan : `docs/superpowers/plans/2026-12-19-m8a-sources-hls.md` (Tâche 20). Branche `feat/m8a`, commit mesuré : 11d51d3.
> Date : 2026-12-22.
> Machine : celle de `14-mesures-m7.md` (Intel NUC, i7-10710U, 31 Gio, Ubuntu 24.04, noyau 6.8.0-155), **machine de bureau partagée** : la charge est relevée, jamais corrigée par une reprise.

## 1. Méthode

- Commande : `cargo xtask measure --only PERF.OTT.OPEN.01` puis `cargo xtask measure --only PERF.OTT.SEEK.01`, fenêtre sous Xvfb (1920 × 1080), binaire `release` avec les crochets de test (`target/measure`). Les deux passes lancent le même banc `@ott` de `app/tests/tauri/measure.e2e.ts` ; chacune garde les critères de son exigence, et `target/measure/results.json` réunit les deux (même commit, copie propre : `dirty` faux).
- Garde de charge du banc de M7 (`waitCalm`, seuil max(4, processeurs / 3) = 4 sur 12) avant chaque série : elle a attendu 60 s avant la série d'ouverture de la passe PERF.OTT.OPEN.01 (machine chargée par la génération du corpus de mesure et une autre activité), aucune attente ailleurs.
- Corpus de mesure (`ott_fixtures` de `xtask/src/measure.rs`, dans `target/measure/ott`, régénérable ; la commande le garde, à supprimer après la campagne par `rm -rf target/measure/ott`) :
  - `open/` : playlist maître de 5 variantes, chacune de 1 800 segments de 6 s déclarés (3 h de VOD par variante, 9 000 segments en tout ; chaque segment est un lien vers un même segment de `hls_ts_ref`) ;
  - `seek/` : une variante 1280 × 720 à 25 i/s, H.264 à 6 Mb/s constants (`nal-hrd=cbr`), sans image B, image IDR toutes les 6 s, 500 segments de 6 s (2,2 Gio), découpée par `ffmpeg -f hls`.
- Serveur : `test-http-server` (`ma-testkit`, construit en `release` par la commande) sur 127.0.0.1, fautes posées sur toutes les requêtes (`--fault '*=…'`) : `latency:1` (1 ms par requête) pour `open/`, `rate:125000000` (1 Gb/s par connexion : chaque requête est bridée séparément, le débit total n'est pas borné) pour `seek/`.
- Espace de travail réglé à sa borne basse (`[workspace] max_size_mib = 1024`) pendant le banc, réglages d'origine remis ensuite : la variante de `seek/` n'y tient pas, et la tête de la variante sort du cache pendant l'indexation et les analyses (lecture de tous les segments). L'état des segments est relu au moteur (`segments`) avant les sauts : 272 segments `read` (lus, plus en cache), 228 `cached`.

## 2. Résultats (commit 11d51d3)

| Exigence | Critère | Valeur | Seuil | Verdict |
|---|---|---|---|---|
| PERF.OTT.OPEN.01 | arbre des 5 variantes affiché, maximum de 5 ouvertures (5 × 1 800 segments, 1 ms) | 874 ms | < 2 000 ms | tenu |
| PERF.OTT.OPEN.01 | réponse de l'arbre à un clic pendant le contrôle de fond, p95 (20 clics) | 27 ms | publié | publié |
| PERF.OTT.SEEK.01 | saut vers un segment hors cache, p95 (50 sauts, 6 s à 6 Mb/s, 1 Gb/s) | 308 ms | < 1 000 ms | tenu |
| PERF.OTT.SEEK.01 | sauts hors cache sans image | 0 | < 1 | tenu |
| PERF.OTT.SEEK.01 | pas suivant dans un segment en cache, p95 (200 pas ; seuil de PERF.STEP.01) | 80 ms | < 100 ms | tenu |
| PERF.OTT.SEEK.01 | saut dans un segment en cache, p95 (100 sauts ; seuil de PERF.SEEK.01) | 242 ms | < 500 ms | tenu |

Détail :

- **Ouverture** : 874, 149, 133, 114 et 125 ms (passe de PERF.OTT.OPEN.01 ; 877, 113, 121, 108 et 95 ms dans celle de PERF.OTT.SEEK.01). La 1re ouverture de l'instance coûte le plus (playlist maître et 5 playlists de 1 800 lignes lues à froid, premier rendu de l'arbre) ; les suivantes, sur la même URL, restent autour de 100 ms. Réponse de l'arbre : médiane 27 ms, au plus 66 ms.
- **Sauts hors cache** : médiane 221 ms, au plus 335 ms. Les 50 segments visés sont tous `read` avant la série et espacés d'au moins 3 (la lecture anticipée met en cache les 2 suivants d'un segment lu) ; chaque saut vise le milieu du segment (75 images à décoder depuis l'IDR). Le transfert d'un segment (4,5 Mo à 1 Gb/s, environ 36 ms) n'est qu'une part du temps : le décodage depuis l'IDR domine.
- **Dans les segments en cache** (les 50 segments que les sauts ont remis en cache) : pas suivants médiane 44 ms, au plus 115 ms (un seul pas au-delà de 100 ms sur 200) ; sauts médiane 140 ms, au plus 287 ms.
- Images : la variante de `seek/` (mire `testsrc2`) ne porte pas de numéro incrusté ; le banc attend l'image annoncée par la vue (`data-pres`), sans contrôle des pixels (`unchecked` = n). Le contrôle des pixels reste celui des bancs de M7 sur `uhd_big`.

Charge relevée (charge moyenne à 1 min) : passe PERF.OTT.OPEN.01, 10,2 au lancement de la fenêtre (juste après la génération du corpus de mesure par `ffmpeg`, avec une autre activité sur la machine : près de 2 000 processus), 3,8 au début de la série d'ouverture après l'attente de la garde, de 2,5 à 2,9 ensuite ; passe PERF.OTT.SEEK.01, 2,5 au lancement, de 1,6 à 2,5 au début des séries.

Campagnes précédentes, invalidées par des changements de code postérieurs (dépendance `ca-certificates` des paquets dans `crates/ma-app/Cargo.toml` ; filtre des sources HLS dans `crates/ma-ts/tests/corpus_index.rs` ; attente bornée dans `app/tests/tauri/hls.e2e.ts`), mêmes critères dans le même ordre que le tableau (le 4e est un nombre de sauts) : 874 ms, 27 ms, 286 ms, 0, 61 ms et 257 ms (commit 710b140, charge de 0,9 à 1,7) ; 840 ms, 27 ms, 302 ms, 0, 56 ms et 254 ms (commit 842f2d4, charge de 1,0 à 3,2) ; 1 060 ms, 27 ms, 334 ms, 0, 64 ms et 241 ms (commit 16336d6, charge de 1,7 à 11,9 ; garde : 70 s d'attente). Tous les critères y étaient tenus. Sur les quatre campagnes, la 1re ouverture va de 815 à 1 060 ms et le saut hors cache au p95 de 286 à 334 ms.

## 3. Réseau réel : non mesuré

Le banc ne sort pas de la machine (aucun test ne dépend d'Internet). Pour juger un serveur réel, la part réseau d'un saut hors cache est le temps de téléchargement d'un segment. Commande à lancer par le porteur, depuis le poste d'analyse, après avoir copié `target/measure/ott/seek/` (régénéré par `cargo xtask measure --only PERF.OTT.SEEK.01`) sur le serveur, servi en HTTP ou HTTPS sous `https://serveur.exemple.invalid/seek/` :

```bash
base=https://serveur.exemple.invalid/seek
for k in $(seq 0 9 441); do
  curl -sS -o /dev/null -w '%{time_total}\n' "$base/seg$k.ts"
done | sort -n | awk '{ t[NR] = $1 } END { i = int(NR * 0.95 + 0.999); printf "p95 téléchargement : %.0f ms sur %d segments\n", t[i] * 1000, NR }'
```

Le saut hors cache vaut alors environ ce temps plus la part locale mesurée ici (environ 270 ms au p95, une fois retiré le transfert local d'environ 36 ms) ; au-delà d'environ 700 ms de téléchargement au p95, PERF.OTT.SEEK.01 ne tient plus sur ce réseau.

## 4. Compteurs de messages par ligne de manifeste (revue de la Tâche 17c) : non mesuré

La revue de la Tâche 17c demande le coût en mémoire et en temps des compteurs `message_counts` tenus par `(analyse, id, PID, programme, gravité, famille, sous-famille, playlist, ligne)` sur un long direct. La commande de mesure ne le permet pas simplement : son serveur sert des fichiers fixes, et un long direct demande une playlist rafraîchie pendant des heures, avec des messages sur ses lignes. Le coût est donc reporté au rapport de la tâche, non mesuré. Ordre de grandeur attendu, d'après le code (`crates/ma-store/src/report.rs`) : une entrée de la table de hachage de l'écrivain par clé distincte (clé avec le nom de la playlist en `Box<str>`, compteurs : de l'ordre de 150 à 200 octets), et `finish` parcourt toute la table à chaque transaction (seules les entrées modifiées sont écrites). Le coût croît avec le nombre de lignes distinctes qui portent un message ; il est à mesurer avec M14 (flux live), qui aura un serveur de direct.
