# M8e — conformité vidéo et paramètres en clair : plan de mise en œuvre

> **Pour les agents d'exécution :** SOUS-COMPÉTENCE REQUISE : superpowers:subagent-driven-development (recommandé) ou superpowers:executing-plans, tâche par tâche. Les étapes se cochent (`- [ ]`).

**Objectif :** dire à un opérateur, expert ou non, si une vidéo H.264, HEVC ou MPEG-2 est conforme aux normes : une fiche en clair avec un verdict par ligne, des contrôles dans le rapport, une colonne d'interprétation complète.

**Architecture :** les analyseurs gardent davantage de champs et décodent les SEI HDR ; `ma-es` en tire des **faits typés** (`ma_core::facts`). Une crate pure, `ma-conform`, juge ces faits et les access units (règles par sous-famille, sans lecture ni texte). La passe de contrôle de syntaxe existante (`SyntaxAnalysis`) l'alimente, étendue au BMFF, et écrit messages et verdicts en base. Le moteur expose la fiche ; l'interface la place dans l'onglet Syntaxe.

**Pile :** Rust 2024 (workspace existant, **aucune dépendance nouvelle**), React + TS, Fluent, Vitest, Playwright, FFmpeg avec libx264 et libx265 (corpus et oracles seulement).

**Spec :** `docs/superpowers/specs/2026-12-25-m8e-conformite-video-design.md` (validée le 2026-12-25). Exigences : `requirements/m8/conformite-video.yaml` (44, dont `PERF.CONF.01` en draft). Maquettes : `docs/design/HANDOFF.md`, section M8e.

**Point de départ :** plan écrit le 2026-12-25 pendant la Tâche 8 de M8d (`feat/m8d` à 34cab80). **Recalé le 2026-12-27** sur `main` à f5adc0e8 (M8d fusionné en 4736a04c, version 0.9.1) : voir « Recalage », en fin de plan, qui l'emporte sur le reste du texte. Les numéros de ligne ne sont que des repères.

## Contraintes globales

- Branche `feat/m8e`, créée depuis `main` (f5adc0e8). Ni poussée, ni fusion, ni étiquette, ni publication sans l'accord du porteur.
- `unsafe_code = "forbid"` hors de `ma-ffmpeg` ; GPL-3.0-or-later. `ma-conform` ne dépend que de `ma-core`, `ma-bits`, `ma-h264`, `ma-h265`, `ma-mpeg2v`, `ma-es`.
- **Le moteur n'émet aucun texte.** Messages : `MsgDef`, textes dans `locales/{fr,en}/engine.ftl` ; interface dans `ui.ftl`. Français : U+00A0 avant « : », U+202F avant « ; », apostrophe ASCII. `cargo xtask i18n check` vert.
- **Gravité** : obligation de la norme non tenue = `Error` ; recommandation non suivie = `Warning` ; fait utile sans exigence = `Info`. Seules exceptions : celles écrites au catalogue ci-dessous.
- **DVB coupé par défaut**, sans effet hors d'un TS. Aucun gabarit de livraison.
- **La fiche ne juge pas** : tout verdict vient d'une règle qui émet aussi un message.
- **Entrées hostiles** : bornes avant allocation, arithmétique vérifiée, aucune panique, aucune borne silencieuse. Annulation en moins de 500 ms.
- Le contrat ne fait que grandir (`contract_only_grows`) ; champs ajoutés optionnels ; régénération dans la même tâche (`MA_BLESS=1 cargo nextest run -p ma-engine contract`, puis `cargo xtask mock record`).
- L'indexation et la navigation ne ralentissent pas ; `index_guard` et `corpus_align` verts.
- Interface : deux thèmes, règle de focus unique, 1366 × 768 ; tests d'interface sous `xvfb-run -a` seulement.
- Tests en local, sans Internet, sous `timeout` ; ciblés pendant les tâches ; CI complète à la Tâche 18 seulement. Disque : veille sous 50 Go.
- `#[covers("ID")]` ou `covers("ID", …)` sur chaque test d'exigence. Seule la Tâche 18 passe une exigence à `implemented`.
- Aucune identité réelle, aucun chemin `/home/<utilisateur>`. Commits par chemins explicites, terminés par `Co-Authored-By: <nom du modèle> <noreply@anthropic.com>` : **chaque agent met le nom de son propre modèle**, pas celui d'un exemple.

## Points d'attention pour la revue

1. **Messages mis en sourdine** : au-delà de `report.mute_after` (1 000), un message n'est plus écrit. Une séquence tardive en faute ne doit pas paraître conforme : les verdicts ont leur propre table (Tâche 11, `verdict_survives_muting`).
2. **Plusieurs PPS alternés** (x264, encodeurs matériels) : ils n'ouvrent pas une séquence à chaque image (Tâche 5, `alternating_pps_single_sequence`).
3. **Flux qui commence au milieu d'un GOP** (capture tcpdump) : les images avant le premier point d'accès ne lèvent ni faute d'ordre de sortie, ni intervalle d'accès faux (Tâche 9, `capture_starting_mid_gop`).
4. **Coupure du TS** (paquets perdus, discontinuité) : POC, intervalles et débit mesuré repartent après la coupure au lieu d'accuser le codec (Tâche 9, `loss_resets_stream_rules`).
5. **HRD absent** (cas courant des sorties de packager) : débit « non déclaré », jamais comparé à zéro ; seul le débit mesuré est jugé (Tâche 8, `no_hrd_no_declared_rate`).

## Choix de ce plan

- **P1 · Une passe pour le fichier, la vidéo choisie d'abord.** `SyntaxAnalysis` contrôle aujourd'hui toutes les pistes dans une seule analyse (`RunKind::Syntax`). On garde ce modèle ; la vidéo choisie passe en tête, et l'état est connu par piste. Choisir une autre vidéo la place juste après la piste en cours.
- **P2 · Lancement.** `conformance.auto` (vrai par défaut) lance la passe après l'indexation, même si `analysis.launch` vaut `Auto` sans décodage matériel. `analysis.launch = OnDemand`, choisi explicitement, l'emporte.
- **P3 · Une séquence** est délimitée par le contenu du SPS et du VPS actifs (en-tête et extensions de séquence en MPEG-2). Le PPS n'en ouvre pas (point 2) ; ses champs sont lus dans le PPS actif de la première image de la séquence.
- **P4 · Verdict d'une ligne** : chaque règle nomme le fait qu'elle juge. `erreur` ou `avertissement` = pire gravité de ses messages ; sinon `en attente` si une règle active n'a pas fini ; sinon `non déclaré` si la valeur est absente ; sinon `conforme` si au moins une règle active s'est appliquée ; sinon `sans objet`. Les règles `syn-*` existantes comptent pour le fait dont elles jugent le champ.
- **P5 · Ordre des unités H.264** : un SPS, un PPS ou une SEI placé après une slice ouvre par définition une nouvelle access unit (H.264 §7.4.1.2.3). La faute se voit donc comme une access unit dont l'image est incomplète ou un PPS indisponible, et le message le dit ainsi. Le découpeur ne rend jamais d'access unit sans slice : `vid-order-incomplete-au` se lève quand la **première slice d'une image a `first_mb_in_slice` ≠ 0** (hors début de flux, après une coupure, access unit endommagée, ou Baseline et Extended, où l'ordre des slices est libre). Une SEI placée après l'unique slice d'une image est, par définition, en tête de l'image suivante : rien à signaler.
- **P6 · Débit mesuré** : octets des access units sur 1 s glissante de temps de décodage (`SlidingMax` de `ma-bmff` déplacé dans `ma-core`, complété de l'instant du maximum), pour tout conteneur ; ES sans temps : cadence déclarée ; cadence inconnue : non mesuré.
- **P7 · Dolby Vision, HDR10+** : octets construits seulement (aucun fichier réel).
- **P8 · `SeqInfo`** garde sa forme et ses valeurs ; il est calculé depuis les faits. **Seule exception** : la cadence d'un HEVC à `field_seq_flag` = 1, divisée par deux (`SYN.HEVC.FIELD.01` ; `ma_h265::seq_info` ignore ce drapeau aujourd'hui).

## Catalogue des règles

Identifiants `vid-*`, `Family::Video`. **P** : jugée sur les paramètres de la séquence ; **F** : demande le flux.

Aligné le 2026-12-27 (Tâche 17) sur les règles réalisées (`ma_conform::RULES`), écarts acceptés compris (« Écarts acceptés », sous le tableau).

| Sous-famille | Règle | Codec | Gravité | Quand | Clause |
|---|---|---|---|---|---|
| `order` | `vid-order-aud` (AUD ailleurs qu'en tête, ou en double) | AVC, HEVC | Error | F | H.264 §7.4.1.2.3, H.265 §7.4.2.4.4 |
| | `vid-order-incomplete-au` (première slice qui ne commence pas l'image, sans ordre de slices libre ni perte) | AVC | Error | F | H.264 §7.4.1.2.3 |
| | `vid-order-param-unavailable` (slice dont le SPS ou PPS n'est pas encore reçu ; à partir d'une IDR ou IRAP, jamais après une perte) | AVC, HEVC | Error | F | H.264 §7.4.1.2.1, H.265 §7.4.2.4.2 |
| | `vid-order-buffering-period` (pas en première SEI) | AVC | Error | F | H.264 §7.4.1.2.3 |
| | `vid-order-prefix-late`, `vid-order-suffix-early` | HEVC | Error | F | H.265 §7.4.2.4.4 |
| | `vid-order-end` (unité après EOS ou EOB dans l'access unit) | AVC, HEVC | Error | F | idem |
| | `vid-order-mpeg2-extension`, `vid-order-mpeg2-sequence` | MPEG-2 | Error | F | H.262 §6.2.2, §6.1.1 |
| `profile` | `vid-profile-tool` (`tool`, `profile`) | tous | Error | P, F | H.264 §A.2, H.265 §A.3, H.262 §8 |
| | `vid-profile-constraint` (drapeaux de contrainte et de compatibilité, `high_tier` sous le niveau 4) | AVC, HEVC | Error | P, F | H.264 §7.4.2.1.1, H.265 §7.4.4 |
| | `vid-profile-unjudged` | tous | Info | P | — |
| `level` | `vid-level-size`, `-hrd-rate`, `-hrd-cpb` | tous | Error | P | tableaux ci-dessous |
| | `vid-level-dpb` | AVC, HEVC | Error | P | H.264 §A.3, H.265 §A.4.2 |
| | `vid-level-rate` | tous | Error | MPEG-2 : P ; AVC, HEVC : P, confirmé par F | tableaux ci-dessous |
| | `vid-level-mv` (majorant annoncé, vecteurs non lus) | AVC | Info | P | H.264 §A.3, §E.2.1 |
| | `vid-level-tiles`, `-slices`, `-ctb` | HEVC | Error | P, F (`slices`) | H.265 §A.4.1 |
| | `vid-level-measured-rate` | tous | Warning | F | tableaux ci-dessous |
| `output` | `vid-output-idr-poc` | AVC | Error | F | H.264 §8.2.1 |
| | `vid-output-duplicate-poc`, `vid-output-reorder`, `vid-output-pts-order` | AVC, HEVC | Error | F | H.264 §8.2.1, §E.2.1, §C.4.5.3 ; H.265 §8.3.1, §7.4.3.2.1, §C.5.2.4 |
| | `vid-output-mpeg2-temporal-reference` | MPEG-2 | Error | F | H.262 §6.3.9 |
| `hdr` | `vid-hdr-fall-over-cll`, `vid-hdr-primaries`, `vid-hdr-10plus-without-pq`, `vid-hdr-dovi-signalling` | HEVC, AVC | Warning | P, F | cohérence |
| | `vid-hdr-cll-over-mastering`, `vid-hdr-pq-without-metadata` | HEVC, AVC | Info | P | H.264 §D.2.31, H.265 §D.3.35 ; TS 101 154 §5.14.4.4.3 |
| `systems` (TS) | `vid-sys-aud` | AVC, HEVC | Error | F | H.222.0 §2.14.1, §2.17.1 |
| | `vid-sys-descriptor` (`field`, `declared`, `found`) | AVC, HEVC | Error | P | H.222.0 §2.6.64, §2.6.95 |
| `dvb` (TS) | `vid-dvb-rap-interval` (> 5 s en DTS) | AVC, HEVC | Error | F | TS 101 154 §5.5.5.1, §5.14.1.8.1 |
| | `vid-dvb-rap-mean` (> 2 s), `vid-dvb-mpeg2-rap` (> 500 ms) | selon | Warning | F | idem, §5.1.7 |
| | `vid-dvb-rap-indicator` | AVC, HEVC : Error ; MPEG-2 : Warning | | F | §4.1.5.1 |
| | `vid-dvb-rap-params` (seulement si le TS annonce le point d'accès) | AVC, HEVC | Error | F | §3.1, §5.14.1.8.0 |
| | `vid-dvb-format` (`nearest`, `field`) | tous | Error | P | §5.1 à §5.7, §5.14.2 à §5.14.4 |
| | `vid-dvb-colour` (absente : aussi en AVC et MPEG-2) | tous | Error | P | §5.2.5, §5.4.5, §5.6, §5.7.1.3, §5.14.1.5.3 à §5.14.4.4 |
| | `vid-dvb-range` | HEVC | Error | P | §5.14.1.5.2 |
| | `vid-dvb-hlg-sei` (seulement si la PMT ou une SEI annonce du HLG) | HEVC | Error | F | §5.14.4.4.2.1 |
| | `vid-dvb-chroma-loc` | HEVC absente : Error ; AVC absente ou type déconseillé : Warning | | P | §5.5.3.3, §5.14.1.5.4 |

Hors de `ConfRule` (ni fait, ni verdict), émis par la passe de `ma-open`, `Family::Video`, sous-famille « index » (TS, ES) ou « mp4 » comme les messages existants, Info : `vid-pass-encrypted` (piste chiffrée non contrôlée), `vid-pass-au-skipped` (images trop grandes, illisibles ou hors de l'index), `vid-pass-au-cut` (unités au-delà de la borne d'une image), `vid-pass-sequences-cut` (séquences au-delà de la borne), `vid-pass-segments-unreachable` (segments que le serveur ne rend plus).

**Écarts acceptés** (Rulings du suivi, repris ici ; principe : ne jamais accuser un flux conforme, et dire « non jugé » plutôt que « conforme ») :

- `vid-level-mv` est une information : `log2_max_mv_length_vertical` n'est qu'un majorant, les vecteurs ne sont pas lus.
- `vid-level-rate` en H.264 et HEVC : la cadence déclarée n'est jugée que confirmée par les temps du flux (au moins 5 s de suite, plus de 2 % au-dessus de la limite). En MPEG-2, `frame_rate_code` est normatif : les paramètres suffisent.
- Taille H.264 hors des tableaux DVB (640 × 360 par exemple) : **erreur**, comme l'exigence VCONF.DVB.04. Décision du porteur du 2026-12-27, modifiable plus tard si besoin.
- Couleur absente en H.264 et MPEG-2 HD : erreur, le texte de l'ETSI l'exige.
- `vid-dvb-rap-params` et `vid-dvb-hlg-sei` sont plus étroites que VCONF.DVB.03 et VCONF.DVB.05 ; ce qui n'est pas jugé est dit par `Checker::unjudged`.
- Aucune règle de cadence, de sous-titres ni d'AFD, ni ATSC ou DASH-IF : ni les exigences ni ce catalogue n'en demandent.

## Limites de niveau (vérifiées dans les textes le 2026-12-25)

**H.264 (08/2024), tableau A-1.** Débit et CPB en unités de 1 000 en Baseline, Main et Extended ; facteur VCL / NAL : 1 000 / 1 200 (Baseline, Main, Extended), 1 250 / 1 500 (High), 3 000 / 3 600 (High 10), 4 000 / 4 800 (High 4:2:2 et 4:4:4).

| Niveau | MaxMBPS | MaxFS | MaxDpbMbs | MaxBR | MaxCPB | MaxVmvR |
|---|---|---|---|---|---|---|
| 1 | 1 485 | 99 | 396 | 64 | 175 | 64 |
| 1b | 1 485 | 99 | 396 | 128 | 350 | 64 |
| 1.1 | 3 000 | 396 | 900 | 192 | 500 | 128 |
| 1.2 | 6 000 | 396 | 2 376 | 384 | 1 000 | 128 |
| 1.3 | 11 880 | 396 | 2 376 | 768 | 2 000 | 128 |
| 2 | 11 880 | 396 | 2 376 | 2 000 | 2 000 | 128 |
| 2.1 | 19 800 | 792 | 4 752 | 4 000 | 4 000 | 256 |
| 2.2 | 20 250 | 1 620 | 8 100 | 4 000 | 4 000 | 256 |
| 3 | 40 500 | 1 620 | 8 100 | 10 000 | 10 000 | 256 |
| 3.1 | 108 000 | 3 600 | 18 000 | 14 000 | 14 000 | 512 |
| 3.2 | 216 000 | 5 120 | 20 480 | 20 000 | 20 000 | 512 |
| 4 | 245 760 | 8 192 | 32 768 | 20 000 | 25 000 | 512 |
| 4.1 | 245 760 | 8 192 | 32 768 | 50 000 | 62 500 | 512 |
| 4.2 | 522 240 | 8 704 | 34 816 | 50 000 | 62 500 | 512 |
| 5 | 589 824 | 22 080 | 110 400 | 135 000 | 135 000 | 512 |
| 5.1 | 983 040 | 36 864 | 184 320 | 240 000 | 240 000 | 512 |
| 5.2 | 2 073 600 | 36 864 | 184 320 | 240 000 | 240 000 | 512 |
| 6 | 4 177 920 | 139 264 | 696 320 | 240 000 | 240 000 | 8 192 |
| 6.1 | 8 355 840 | 139 264 | 696 320 | 480 000 | 480 000 | 8 192 |
| 6.2 | 16 711 680 | 139 264 | 696 320 | 800 000 | 800 000 | 8 192 |

Largeur et hauteur en macroblocs ≤ √(8 × MaxFS) chacune. `max_dec_frame_buffering` ≤ min(MaxDpbMbs / taille de l'image en macroblocs, 16). Débit et CPB : tenus pour **au moins une** valeur de `SchedSelIdx`. Niveau 1b : `level_idc` 11 avec `constraint_set3_flag` en Baseline, Main et Extended ; `level_idc` 9 ailleurs. `vid-level-mv` : seulement si `bitstream_restriction_flag` = 1 ; 2^`log2_max_mv_length_vertical` / 4 ≤ MaxVmvR.

**H.265 (07/2024), tableaux A.8 et A.9.** Facteur VCL / NAL : 1 000 / 1 100 en Main et Main 10, autres profils au tableau A.10. Haut tier dès le niveau 4.

| Niveau | MaxLumaPs | MaxLumaSr | MaxBR Main / High | MaxCPB Main / High | Segments | Rangées × colonnes de tuiles |
|---|---|---|---|---|---|---|
| 1 | 36 864 | 552 960 | 128 / — | 350 / — | 16 | 1 × 1 |
| 2 | 122 880 | 3 686 400 | 1 500 / — | 1 500 / — | 16 | 1 × 1 |
| 2.1 | 245 760 | 7 372 800 | 3 000 / — | 3 000 / — | 20 | 1 × 1 |
| 3 | 552 960 | 16 588 800 | 6 000 / — | 6 000 / — | 30 | 2 × 2 |
| 3.1 | 983 040 | 33 177 600 | 10 000 / — | 10 000 / — | 40 | 3 × 3 |
| 4 | 2 228 224 | 66 846 720 | 12 000 / 30 000 | 12 000 / 30 000 | 75 | 5 × 5 |
| 4.1 | 2 228 224 | 133 693 440 | 20 000 / 50 000 | 20 000 / 50 000 | 75 | 5 × 5 |
| 5 | 8 912 896 | 267 386 880 | 25 000 / 100 000 | 25 000 / 100 000 | 200 | 11 × 10 |
| 5.1 | 8 912 896 | 534 773 760 | 40 000 / 160 000 | 40 000 / 160 000 | 200 | 11 × 10 |
| 5.2 | 8 912 896 | 1 069 547 520 | 60 000 / 240 000 | 60 000 / 240 000 | 200 | 11 × 10 |
| 6 | 35 651 584 | 1 069 547 520 | 60 000 / 240 000 | 60 000 / 240 000 | 600 | 22 × 20 |
| 6.1 | 35 651 584 | 2 139 095 040 | 120 000 / 480 000 | 120 000 / 480 000 | 600 | 22 × 20 |
| 6.2 | 35 651 584 | 4 278 190 080 | 240 000 / 800 000 | 240 000 / 800 000 | 600 | 22 × 20 |
| 6.3 | 80 216 064 | 4 812 963 840 | 320 000 / 1 600 000 | 240 000 / 1 600 000 | 600 | 22 × 20 |
| 7 | 142 606 336 | 4 812 963 840 | 320 000 / 1 600 000 | 240 000 / 1 600 000 | 1 800 | 44 × 40 |
| 7.1 | 142 606 336 | 8 556 380 160 | 480 000 / 3 200 000 | 480 000 / 3 200 000 | 1 800 | 44 × 40 |
| 7.2 | 142 606 336 | 17 112 760 320 | 960 000 / 6 400 000 | 960 000 / 6 400 000 | 1 800 | 44 × 40 |

Largeur et hauteur ≤ √(8 × MaxLumaPs). CTB de 32 ou 64 dès le niveau 5. DPB : 6 images, portées à min(24, 16) si l'image tient dans MaxLumaPs/4, 12 dans la moitié, 8 dans les trois quarts. Niveau 8.5 : aucune limite, `vid-profile-unjudged`.

**H.262, tableaux 8-11 à 8-14**, profils Simple, Main, High et 4:2:2 (une seule couche ; les autres profils : `vid-profile-unjudged`).

| | Taille, cadence | Échantillons/s | Débit | VBV (bits) |
|---|---|---|---|---|
| MP@LL | 352 × 288, 30 | 3 041 280 | 4 Mb/s | 475 136 |
| SP@ML, MP@ML | 720 × 576, 30 | 10 368 000 | 15 Mb/s | 1 835 008 |
| MP@H-14 | 1440 × 1088, 60 | 47 001 600 | 60 Mb/s | 7 340 032 |
| MP@HL | 1920 × 1088, 60 | 62 668 800 | 80 Mb/s | 9 781 248 |
| HP@ML | 720 × 576, 30 | 14 745 600 (4:2:0), 11 059 200 (4:2:2) | 20 Mb/s | 2 441 216 |
| HP@H-14 | 1440 × 1088, 60 | 62 668 800, 47 001 600 | 80 Mb/s | 9 781 248 |
| HP@HL | 1920 × 1088, 60 | 83 558 400, 62 668 800 | 100 Mb/s | 12 222 464 |
| 4:2:2@ML | 720 × 608 (512 en 30 Hz), 30 | 11 059 200 | 50 Mb/s | 9 437 184 |
| 4:2:2@HL | 1920 × 1088, 60 | 62 668 800 | 300 Mb/s | 47 185 920 |

---

### Task 0: recalage après M8d

**Fichiers :** ce plan ; `docs/05-*.md` (feuille de route).

- [x] Créer `feat/m8e` depuis `main`. Vérifier par `grep` chaque nom cité dans les blocs « Interfaces » et corriger le plan ; vérifier la version du schéma (`SCHEMA_VERSION`) et les noms de M8d (`open_representation`, codec par init de la Tâche 8b).
- [x] Relire les conflits entre tâches ; les écrire dans une section « Recalage ». Espace disque ≥ 50 Go (316 Go).
- [x] Commit `docs(m8e): plan recalé après M8d`.

### Task 1: corpus M8e

**Fichiers :** `corpus/manifest.toml` ; `xtask/src/corpus.rs` (`x265_params`, `color_args`, `derive_syntax_error` ou une fonction sœur `derive_conformance`) ; `xtask/src/inject.rs` (`Inject::RandomAccessClear`) ; `crates/ma-testkit/src/corpus.rs` (`CorpusEntry`).

**Interfaces :** produit les entrées ci-dessous et le champ `clean = true` de `[[file]]` (`CorpusEntry.clean: bool`, et le même champ dans `Entry` de `xtask/src/corpus.rs` : les deux structures lisent le manifeste), liste des flux sains de `VCONF.CLEAN.01`. Produit aussi `[[file.conf_expect]]` (`ConfExpected { id, count, frame: Option<u32>, field: Option<String> }`), sur le modèle de `mp4_expect` et `dash_expect` : `[[file.expect]]` est réservé aux occurrences TR 101 290 et `[[file.syntax]]` à la famille Syntaxe.

| Entrée | Recette |
|---|---|
| `hevc_hdr10` | x265 Main 10, PQ, BT.2020, mastering P3-D65 1000 / 0,0050, CLL 1000,400 |
| `hevc_pq_bare`, `hevc_hlg18`, `hevc_hlg14_sei` | PQ sans SEI ; transfert 18 ; transfert 14 avec SEI 147 = 18 |
| `hevc_cll_incoherent` | CLL 400,1000 |
| `hevc_interlaced_fields`, `hevc_interlaced_frames` | `field_seq_flag` 1, puis entrelacé codé en images (VUI retouché) |
| `hevc_recovery` | rafraîchissement intra, une seule IRAP |
| `h264_level_rate`, `h264_level_fast` | HRD NAL 40 Mb/s puis 1080p50 (260 images), déclarés 4.0 |
| `hevc_level_fast` | 2160p50 déclaré 5.0 |
| `h264_baseline_cabac`, `h264_main_8x8`, `hevc_main_10bits` | `profile_idc` retouché |
| `mpeg2_ml_oversize`, `mpeg2_no_picture_ext` | 1080 déclaré MP@ML ; extension retirée |
| `ts_no_aud`, `ts_no_rai`, `ts_rap_6s`, `ts_rap_mean_3s` | AUD retirés ; indicateur effacé ; GOP de 6 s ; GOP de 3 s |
| `h264_pts_swapped`, `h264_dup_poc` | deux PTS échangés ; `pic_order_cnt_lsb` retouché |
| `h264_aud_late`, `h264_eos_middle`, `hevc_suffix_early` | unités déplacées |
| `h264_two_sequences` | 720p puis 1080p (`h264_size_change`, 320 × 240 puis 160 × 120, reste tel quel) |
| `ts_two_videos` | **existe déjà** (deux vidéos H.264, un programme) : réutilisée, non recréée |
| `conf_level`, `conf_level_frag` (fichiers `.mp4`) | `h264_level_rate` remuxé |

- [ ] **Étape 1 :** tests xtask : `rai_cleared_only_on_video_pid` ; `x265_hdr_params_written` (chaîne exacte `master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,50):max-cll=1000,400`) ; `clean_entries_have_no_injection`. ÉCHEC attendu.
- [ ] **Étape 2 :** implémenter ; générer sous `timeout`, vérifier avec ffprobe ; entrées de moins de 5 Mo sauf besoin écrit.
- [ ] **Étape 3 :** `cargo nextest run -p xtask -p ma-testkit`, puis `cargo nextest run -p ma-ts --test corpus_align` ; commit `test(corpus): cas de conformité vidéo, HDR et HEVC entrelacé`.

### Task 2: champs gardés par les analyseurs

**Fichiers :** `crates/ma-h264/src/{lib,vui,pps,sps}.rs`, `crates/ma-h265/src/{lib,vps,vui,sps,pps,rules}.rs`, `crates/ma-core/src/{facts,lib}.rs` (créer `facts.rs` avec `HrdRate`, complété en Tâche 5), `locales/{fr,en}/engine.ftl`, `crates/ma-mpeg2v/src/{lib,sequence}.rs` et leurs `tests.rs`. Prépare `SHEET.FACT.01`, `VCONF.LEVEL.*` ; couvre `SYN.HEVC.RANGE.01`.

**Interfaces, produit :**
```rust
// ma-core::facts
pub struct HrdRate { pub bit_rate: u64, pub cpb_size: u64, pub cbr: bool }           // par SchedSelIdx, bits/s et bits
// ma-h264
Hrd { …, pub rates: Vec<HrdRate>, }                                                   // ≤ 32
Vui { …, pub video_format: Option<u8>, pub chroma_loc: Option<(u8, u8)>, pub low_delay_hrd: Option<bool>, pub restriction: Option<Restriction> }
pub struct Restriction { pub log2_max_mv_length_vertical: u32, pub max_num_reorder_frames: u32, pub max_dec_frame_buffering: u32 }
Pps { …, pub transform_8x8_mode: Option<bool> }
// ma-h265 (Vui : video_format, chroma_loc ; Hrd.nal_rates / vcl_rates : Vec<HrdRate> de la plus haute sous-couche)
Sps { …, pub max_num_reorder: u8, pub max_latency_increase_plus1: u32 }
// ma-mpeg2v
Sequence { …, pub vbv_buffer_size: u32 /* valeur × 16 384 bits */, pub colour_primaries: Option<u8>, pub transfer_characteristics: Option<u8>, pub video_format: Option<u8>, pub low_delay: Option<bool> }
```

- [ ] **Étape 1 :** tests : `hrd_rates_kept` (390624, échelle 0 → 25 000 000 bits/s) ; `hrd_rate_no_overflow` (valeurs maximales : `u64` exact) ; `restriction_absent_is_none` ; `vbv_112_is_1835008` ; `hevc_range_faults` (`vps_num_layer_sets_minus1` 1024, `vps_num_hrd_parameters` au-delà de `vps_num_layer_sets_minus1 + 1`, `chroma_qp_offset_list_len_minus1` 6 lèvent chacun une faute ; à la borne, aucune).
- [ ] **Étape 2 :** ÉCHEC, puis implémentation ; trois règles `syn-hevc-vps-layer-sets`, `syn-hevc-vps-hrd-count`, `syn-hevc-pps-chroma-qp-list` avec leurs textes.
- [ ] **Étape 3 :** `cargo nextest run -p ma-h264 -p ma-h265 -p ma-mpeg2v`, `trace_headers` du corpus public vert ; commit `feat(syntaxe): champs HRD, VUI et séquence gardés, bornes HEVC signalées`.

### Task 3: SEI HDR, T.35, horodatage, Dolby Vision

**Fichiers :** `crates/ma-bits/src/{sei,userdata}.rs` ; `crates/ma-h264/src/{sei,nal}.rs`, `crates/ma-h265/src/{sei,nal}.rs` ; `crates/ma-ts/src/tables.rs` (lecture du descripteur) ; `crates/ma-bmff/src/{config,sample_entry,registry}.rs` ; créer `crates/ma-core/src/hdr.rs`. Couvre `SYN.SEI.01`, `SYN.SEI.02`, `SYN.SEI.03`, `SYN.DOVI.01`, `VCONF.ROBUST.01` (SEI).

**Interfaces, produit (`ma-core/src/hdr.rs`, sauf mention) :**
```rust
pub struct Mastering { pub primaries: [(u16, u16); 3] /* V, B, R */, pub white: (u16, u16), pub max_luminance: u32, pub min_luminance: u32 } // unités de 0,0001 cd/m²
pub struct ContentLight { pub max_cll: u16, pub max_fall: u16 }
pub struct DoviConfig { pub profile: u8, pub level: u8, pub rpu: bool, pub el: bool, pub bl: bool, pub compatibility: u8 }
pub struct CcCount { pub total: u8, pub cea608: u8, pub dtvcc: u8 }
pub struct BarData { pub top: Option<u16>, pub bottom: Option<u16>, pub left: Option<u16>, pub right: Option<u16> }   // lignes ou colonnes, ATSC A/53
// ma_bits::userdata : l'énumération existante est complétée (elle sert aussi à MPEG-2, qui n'a pas de code de pays)
pub enum UserData { Afd { active_format: Option<u8> }, Bars(BarData), Captions(CcCount), Hdr10Plus { application_version: u8, windows: u8 }, Other { country: Option<u8>, provider: Option<u16> } }
// SeiInfo (AVC, HEVC) : mastering, content_light, alternative_transfer: Option<u8>, hdr10plus: bool, pic_struct: Option<u8>
// Unit::DolbyVision { rpu: bool } : HEVC 62 (RPU) et 63 (couche d'amélioration), AVC 28
pub fn parse_dovi_config(b: &[u8]) -> Option<DoviConfig>;   // ma-bmff, dvcC / dvvC
pub fn dovi_descriptor(d: &Descriptor) -> Option<DoviConfig>; // ma-ts, 0xB0
// ma-bmff : SampleEntry.dovi: Option<DoviConfig>
```
L'horodatage de `pic_timing` H.264 est déjà décodé (`SeiInfo.timecode`) : `SYN.SEI.03` ne demande que ses tests et son interprétation. **Dette z3-m5 de M8d** : `sample_entry.rs` lit aussi `dvh1`, `dvhe` (config `hvcC`) et `dva1`, `dvav` (config `avcC`), sinon une vidéo Dolby Vision en MP4 n'est ni indexée ni contrôlée ; test `dolby_vision_entries_read`, sur octets construits.

- [ ] **Étape 1 :** tests : valeurs exactes de `hevc_hdr10` ; `truncated_sei_faults` (une faute, l'unité suivante est lue) ; `cc_data_20` ; `t35_unknown_provider` ; `avc_timestamp` (10:20:30:12, drop frame) ; `dovi_bytes` (HEVC 62, AVC 28, `dvcC`, `dvvC`, descripteur) ; `hdr10plus_header`.
- [ ] **Étape 2 :** ÉCHEC, puis implémentation par les entrées existantes (`sei_message_header`, `payload`).
- [ ] **Étape 3 :** tests des cinq crates ; fuzz `syn_h264`, `syn_hevc`, `syn_mpeg2`, 60 s chacun ; commit `feat(syntaxe): SEI HDR, T.35, horodatage et Dolby Vision décodés`.

### Task 4: colonne d'interprétation

**Fichiers :** `crates/ma-bits/src/{labels,rules}.rs`, `labels.rs` et points de lecture des trois codecs ; `locales/{fr,en}/engine.ftl`. Couvre `SYN.INTERP.01`.

**Interfaces, produit (`ma_bits::labels`) :** `colour_primaries(v: u8) -> Interp`, `transfer_characteristics`, `matrix_coefficients`, `video_format`, `afd(v: u8)`, `pic_struct_h264`, `pic_struct_h265`, `luminance(v: u32)`, `bit_rate(v: u64)`, `bit_size(v: u64)`, `cropped_size(w, h)`. Noms normatifs : `Interp::Name` ; libellés : `Interp::Msg`.

- [ ] **Étape 1 :** tests : `h273_tables` (1 → BT.709 ; 9 → BT.2020 ; 16 → PQ (SMPTE ST 2084) ; 18 → HLG ; 2 → non spécifié ; réservés → message « réservé ») ; `every_enumerated_field_named` (chaque champ énuméré du VUI et des SEI décodées a une interprétation sur `hevc_hdr10`, `h264_1080i_mbaff`, `mpeg2_576i_closed`).
- [ ] **Étape 2 :** ÉCHEC, implémentation, i18n ; commit `feat(syntaxe): valeurs nommées et en unités dans la colonne d'interprétation`.

### Task 5: faits typés, séquences, nature HDR

**Fichiers :** compléter `crates/ma-core/src/facts.rs`, créer `crates/ma-es/src/facts.rs`, `crates/ma-es/tests/facts.rs` ; modifier `info.rs` des codecs, `ma-es/src/{syntax,decl}.rs`, `ma-open/src/syntax.rs`, `ma-store/src/{params,store}.rs`. Couvre `SHEET.FACT.01`, `SHEET.FACT.02`, `SHEET.SEQ.01`, `SHEET.HDR.01`, `SYN.HEVC.FIELD.01`.

**Interfaces, produit :**
```rust
pub enum FactId { Size, Scan, Aspect, Crop, FrameRate, PicStruct, OutputOrder, Profile, Level, Chroma, BitDepth, Entropy, References, Tiles,
  Primaries, Transfer, Matrix, Range, ChromaLoc, HdrNature, Mastering, ContentLight, DynamicHdr, RapInterval, RandomAccess, Delimiters, Bitrate }
pub enum FactUnit { Vps, Sps, Pps, SequenceHeader, SequenceExtension, SequenceDisplayExtension, PictureExtension, Sei(u32), Container }
pub struct FactSource { pub unit: FactUnit, pub field: &'static str }
pub enum HdrNature { Sdr, Pq, Hdr10, Hdr10Plus, Hlg, DolbyVision { profile: Option<u8> } }
pub struct VideoFacts { pub seq: SeqInfo, /* un champ par FactId, Option quand le flux peut ne pas le déclarer */ }
impl VideoFacts { pub fn source(&self, f: FactId) -> Option<FactSource>; }
pub struct Sequence { pub index: u32, pub first: u32, pub last: u32 }        // rangs de décodage ; `ma_core::facts::Sequence`, non réexporté (homonyme de `ma_mpeg2v::Sequence`)
pub struct Sequences { pub list: Vec<Sequence>, pub truncated: bool }
pub fn video_facts(codec: Codec, params: &[StoredParam<'_>], first_au: &[u8], container: Option<&DoviConfig>) -> Option<VideoFacts>;   // ma-es
impl Store { pub fn param_sets_all(&self, track: u32, after: Option<u64>, limit: u32) -> Result<Vec<ParamSetRow>, StoreError>; }   // tous les jeux d'une piste, par page ; `param_sets_at/on/for` ne suffisent pas
impl SyntaxAccess { pub fn sequences(&self, cancel: &dyn Fn() -> bool) -> Result<Sequences, SyntaxError>; pub fn facts(&self, seq: u32, cancel: &dyn Fn() -> bool) -> Result<Option<VideoFacts>, SyntaxError>; }
```
`seq_info()` de chaque codec devient une projection de ces faits (P8). Au plus `MAX_SEQUENCES` = 4 096 séquences ; au-delà, la dernière absorbe le reste et le dit (`Sequences.truncated`). `sequences()` lit le SPS activé par la première slice aux seules images où un jeu change (d'où `cancel`). `container` vient du descripteur (TS) ou de l'entrée d'échantillon (BMFF), branché en Tâche 6 ; `None` ici. `decl.rs` (`StreamDecl`, M8c) lit déjà profil, niveau, tier et couleurs : le dériver des faits, sans double lecture ni changement des messages `mp4-*`.

**HEVC en trames** (`field_seq_flag` = 1) : l'index garde **une entrée par trame** (pas de paire en HEVC). `VideoFacts.picture_rate` garde la cadence des images codées (50) à côté de la cadence d'images affichée (25) : la durée d'un ES brut (`SyntaxAccess::stats`, `entrées / cadence`), le débit mesuré d'un ES (P6) et `vid-level-rate` prennent la première, sinon la durée doublerait. Test `hevc_field_es_duration`.

- [ ] **Étape 1 :** tests : `facts_match_ffprobe` (tout le corpus `clean`) ; `undeclared_colour_is_none` ; `alternating_pps_single_sequence` ; `repeated_sps_single_sequence` ; `two_sequences_ranges` ; `hdr_natures` (les quatre flux HEVC, plus octets construits) ; `hevc_field_rate` (deux entrées entrelacées : 25 images/s) ; `profile_source_is_sps` ; `seq_info_unchanged` (instantané du corpus pris avant la modification ; `hevc_interlaced_fields` exclue, P8).
- [ ] **Étape 2 :** ÉCHEC, implémentation ; `cargo nextest run -p ma-es -p ma-open` ; commit `feat(ma-es): faits vidéo typés, séquences et nature HDR`.

### Task 6: index — accès aléatoire, fins de séquence, point de reprise HEVC, descripteurs

**Fichiers :** `crates/ma-es/src/` (`AuMeta`), `crates/ma-ts/src/{index,structure,tables}.rs`, `crates/ma-open/src/{es_file,readers}.rs`, `crates/ma-open/src/bmff/index.rs` (`EntryConf.dovi`), `crates/ma-open/src/syntax.rs` (`container` des faits), `crates/ma-store/src/schema.rs`. Couvre `SYN.HEVC.RECOVERY.01` ; prépare `VCONF.DVB.03`, `VCONF.SYS.02`.

**Interfaces, produit :**
```rust
pub struct AuEnds { pub end_of_seq: bool, pub end_of_stream: bool }           // ma-es, AuMeta.ends (ParamSet n'a plus de bit libre)
AuInfo { …, pub random_access: Option<bool>, pub ends: AuEnds }               // `ends` et `random_access` dans les 4 bits libres de l'octet `flags` ; RECORD_BYTES reste 79
pub struct VideoDescriptors { pub avc: Option<AvcDescriptor>, pub hevc: Option<HevcDescriptor>, pub dovi: Option<DoviConfig> }
EsInfo { …, pub video: VideoDescriptors }
```
`random_access` : indicateur du paquet qui porte l'en-tête PES de l'access unit ; `None` si elle ne commence pas un PES. `SCHEMA_VERSION` (`&str`, « 22 » au départ) passe à **« 23 »** ; trois tests la citent : `ma-open/tests/bmff_tracks.rs`, `ma-store/src/store.rs`, `ma-store/tests/message_track.rs`. ES brut : `ends` dans l'octet de drapeaux d'`EsAuInfo` (`ES_RECORD_BYTES` reste 24). **BMFF : `ends` n'est pas indexé** (l'indexation ne lit que les têtes, `VCONF.RUN.02`) ; la passe tire les fins de séquence des octets. `RapClass` n'a pas de point de reprise HEVC par POC : l'étendre. Descripteurs : ceux de la dernière PMT du programme ; `EsInfo` est aussi construit littéralement dans des tests, à compléter.

- [ ] **Étape 1 :** tests : `rai_per_access_unit` (`ts_ref` contre un relevé des paquets par un lecteur naïf du test) ; `ends_recorded` ; `hevc_recovery_is_rap` (`hevc_recovery` : point d'accès résolu par POC, `Recovery`) ; `descriptors_parsed` (0x28, 0x38, 0xB0 ; tronqués → `None`) ; `old_schema_refused`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; `index_guard`, `corpus_align` ; temps d'indexation de `mpts_long` avant et après (écart écrit au rapport, seuil : +2 %) ; fuzz `ts_index` 60 s ; commit `feat(index): indicateur d'accès aléatoire, fins de séquence, point de reprise HEVC`.

### Task 7: crate `ma-conform`, ordre des unités et profils

**Fichiers :** créer `crates/ma-conform/{Cargo.toml,src/{lib,rule,order,profile,messages}.rs,tests/}` ; `locales/*/engine.ftl` ; `Cargo.toml` du workspace. Couvre `VCONF.ORDER.01` à `.03`, `VCONF.PROFILE.01`, `.02`.

**Interfaces, produit :**
```rust
pub enum SubFamily { Order, Profile, Level, Output, Systems, Dvb, Hdr }       // as_str() : "order", …
pub enum Needs { Params, Stream, Both }                                       // Both : règles « P, F » du catalogue
pub struct ConfRule { pub def: MsgDef, pub sub: SubFamily, pub facts: &'static [FactId], pub needs: Needs, pub clause: &'static str }
pub const RULES: &[&ConfRule];  pub const MESSAGES: &[MsgDef];
pub fn fact_of_syntax_rule(id: &str) -> Option<FactId>;                       // règles syn-* (P4)
pub struct Enabled(/* 7 drapeaux */);  impl Default /* tout sauf Dvb */;
pub enum Wrapping { Ts, Other }
pub struct TrackContext<'a> { pub codec: Codec, pub wrapping: Wrapping, pub descriptors: Option<&'a VideoDescriptors>, pub dovi: Option<DoviConfig> }   // dovi : descripteur 0xB0 ou dvcC/dvvC
pub struct AuInput<'a> { pub decode_idx: u32, pub bytes: &'a [u8], pub dts: Option<i64>, pub pts: Option<i64>, pub rap: RapKind, pub random_access: Option<bool>, pub discontinuity: bool }   // dts, pts : 90 kHz
pub struct Finding { pub rule: &'static ConfRule, pub fact: Option<FactId> /* un de rule.facts */, pub severity: Severity, pub decode_idx: u32, pub field: Option<FactSource>, pub params: Vec<(&'static str, Param)> }
pub struct Checker;  impl Checker {
  pub fn new(ctx: &TrackContext<'_>, enabled: Enabled) -> Checker;
  pub fn parameters(&mut self, sets: &[StoredParam<'_>]);                    // jeux hors bande ou reçus avant la 1re access unit
  pub fn sequence(&mut self, seq: &Sequence, facts: &VideoFacts, out: &mut Vec<Finding>);
  pub fn access_unit(&mut self, au: &AuInput<'_>, out: &mut Vec<Finding>);
  pub fn finish(&mut self, out: &mut Vec<Finding>);
}
```
Une règle qui se répète à chaque image donne **un** `Finding` par séquence, par règle et par fait ou outil jugé (CABAC et images B en Baseline : deux messages), puis un compte (`Checker::counts() -> &[(…, u64)]`). Au plus `MAX_AU_UNITS` = 65 536 unités examinées par access unit, dit si dépassé.

**Entrée d'index et access unit.** Une entrée peut porter **deux champs, donc deux access units** (`fields` = 2) : `access_unit` découpe ses octets par image avant de juger, sinon l'AUD du second champ serait « ailleurs qu'en tête ». Le `Checker` lit les unités avec les `Context` des codecs (`SyntaxContext::read` ne rend pas l'unité typée) et tire lui-même les fins de séquence et de flux des octets. `pts` = `AuInfo.pts_raw` (`AuInfo.pts` est une valeur d'index), `None` s'il est estimé ou synthétique (ES brut).

- [ ] **Étape 1 :** tests, un fautif et un sain par règle de `order` et `profile` : `aud_not_first`, `param_unavailable`, `stream_start_without_params_is_silent`, `buffering_period_second`, `hevc_suffix_early`, `unit_after_eos`, `mpeg2_missing_picture_extension`, `mpeg1_not_judged`, `cabac_in_baseline`, `b_slice_in_baseline`, `transform8x8_in_main`, `ten_bits_in_hevc_main`, `main_compat_flag_on_main10`, `unknown_profile_unjudged`, `aud_between_fields_ok`, `two_tools_two_findings`, `catalog_complete` (`check_catalog`).
- [ ] **Étape 2 :** ÉCHEC, implémentation ; commit `feat(ma-conform): ordre des unités et profils`.

### Task 8: niveaux

**Fichiers :** `crates/ma-conform/src/{level,tables}.rs`, tests ; `ma-core` (`SlidingMax` déplacé de `ma-bmff/src/rates.rs`, réexporté par `ma-bmff` ; `avg_bitrate` y reste ; utilisateurs : `ma-open/src/bmff/declared.rs`, `ma-bmff/tests/declared_fields.rs`) ; `crates/ma-conform/src/{lib,messages}.rs`, `locales/*/engine.ftl` (de même en Tâches 9 et 10). Couvre `VCONF.LEVEL.01` à `.04`.

**Interfaces, produit :** `h264_limits(level_idc: u8, constraint_set3: bool, profile_idc: u8) -> Option<H264Limits>`, `h265_limits(level_idc: u8, high_tier: bool) -> Option<H265Limits>`, `mpeg2_limits(profile_and_level: u8, chroma: u8) -> Option<Mpeg2Limits>` ; valeurs des tableaux de ce plan, à l'unité près. `SlidingMax::max_at() -> Option<u64>` (instant du maximum) s'ajoute à `new(timescale)`, `push(dts: u64, size: u32)`, `max_bps()`. Ses instants sont non signés : le `Checker` lui donne un temps déroulé depuis la dernière coupure.

- [ ] **Étape 1 :** tests : `tables_match_standard` (toutes les lignes, contre un fichier de test saisi séparément) ; `h264_high_40_nal_limit` (40 Mb/s : erreur, limite 30 000 000 ; 25 Mb/s : rien ; HRD VCL 26 Mb/s : erreur, limite 25 000 000) ; `one_schedsel_is_enough` ; `h264_1080p50_level40` ; `hevc_2160p50_level50` et `_level51` ; `hevc_tiles_over` ; `mp_ml_1080` ; `vbv_112_ok_113_error` ; `no_hrd_no_declared_rate` ; `measured_rate_warning` (instant et débit exacts sur des tailles construites) ; `level_1b` ; `unknown_frame_rate_skips_rate`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; commit `feat(ma-conform): limites de niveau H.264, HEVC et MPEG-2`.

### Task 9: ordre de sortie et HDR

**Fichiers :** `crates/ma-conform/src/{output,hdr}.rs`, tests. Couvre `VCONF.OUTPUT.01`, `VCONF.HDR.01`.

**Interfaces, consomme :** `PocWalker::{new(codec, &[StoredParam]), next(&au)}` (`ma-es`), `HdrNature`, `Mastering`, `ContentLight`. Les deux champs d'une image H.264 partagent un POC d'image et ne sont pas un doublon ; une image non affichée (`pic_output_flag` = 0, RASL après CRA de tête) sort du contrôle des PTS. `discontinuity` et le début de flux remettent l'état à zéro. `PocWalker` relit chaque access unit et rend un seul POC par entrée (le plus petit des deux champs) : le coût est mesuré par `PERF.CONF.01`. S'il pèse, calculer le POC sur les unités déjà lues par le `Checker`.

- [ ] **Étape 1 :** tests : `swapped_pts`, `duplicate_poc`, `field_pair_is_not_duplicate`, `idr_poc_not_zero`, `b_frames_and_pts_wrap_clean`, `capture_starting_mid_gop`, `loss_resets_stream_rules`, `rasl_after_cra_ignored`, `reorder_over_declared`, `no_pts_skips_pts_order`, `fall_over_cll`, `zero_cll_is_unknown`, `pq_without_bt2020`, `hlg_without_bt2020`, `pq_bare_is_info`, `cll_over_mastering_is_info`, `dovi_without_signalling` et l'inverse.
- [ ] **Étape 2 :** ÉCHEC, implémentation (fenêtre de POC bornée à 32 images) ; commit `feat(ma-conform): ordre de sortie et cohérence HDR`.

### Task 10: règles du TS et de la DVB

**Fichiers :** `crates/ma-conform/src/{systems,dvb,dvb_formats}.rs`, tests. Couvre `VCONF.SYS.01`, `.02`, `VCONF.DVB.01` à `.05` (moteur).

**Décidé :** `dvb_formats.rs` décrit chaque ensemble de TS 101 154 V2.10.1 : MPEG-2 SD 25 et 30 Hz (§5.1, §5.3), HD (§5.2, §5.4) ; H.264 SD (§5.6 : `level_idc` = 30) et HD (§5.7) ; HEVC HD (§5.14.2 : ≤ 4.1, Main ou Main 10, définition hors tableau 20 admise en pixels carrés), UHD (§5.14.3), HDR (§5.14.4). L'implémenteur relit ces clauses dans le texte de l'ETSI et note au rapport la clause de chaque ligne ; **le PDF n'est jamais commité**. Chaque message porte `edition` = « V2.10.1 » et `clause`. SVC, MVC, VC-1 et HFR : `vid-profile-unjudged`.

- [ ] **Étape 1 :** tests : `aud_missing_once_with_count`, `aud_not_applicable_outside_ts`, `descriptor_level_mismatch`, `dvb_off_by_default`, `dvb_ignored_outside_ts`, `rap_6s_error`, `rap_exactly_5s_ok`, `rap_mean_3s_warning`, `mpeg2_1s_warning`, `rai_missing_by_codec`, `hevc_rap_without_vps`, `h264_sd_level31`, `h264_640x360`, `h264_1080i25_high40_ok`, `hevc_unlisted_square_ok`, `chroma_loc_by_codec`, `hlg14_without_sei`, `full_range_hevc`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; commit `feat(ma-conform): règles 13818-1 et DVB TS 101 154`.

### Task 11: passe de conformité, TS et ES

**Fichiers :** `crates/ma-open/src/{check,readers,registry}.rs`, `crates/ma-open/Cargo.toml` (`ma-conform`), `crates/ma-store/src/{schema,store,runs}.rs`, créer `crates/ma-store/src/verdicts.rs`, `crates/ma-open/tests/conformance.rs`. Couvre `VCONF.RUN.01` (moteur), `SHEET.VERDICT.01` (moteur), `VCONF.ROBUST.01`.

**Interfaces, produit :**
```rust
pub struct CheckOptions { pub conformance: Option<Enabled>, pub first: Option<u32> }
impl SyntaxAnalysis { pub fn check_with(&self, o: CheckOptions) -> Result<RunId, StoreError>; pub fn prefer(&self, video: u32); pub fn check_state(&self, video: u32) -> CheckState; }
pub enum CheckState { Waiting, Running { done_to: u32 }, Done, Stopped { done_to: u32 } }   // rang de décodage
// table verdicts(run, track, seq, fact, rule, severity, count, first_message)
pub struct VerdictRow { pub seq: u32, pub fact: Option<FactId>, pub rule: String, pub severity: Severity, pub count: u64, pub first_message: Option<u64> }
impl Store { pub fn verdicts(&self, run: RunId, track: u32) -> Result<Vec<VerdictRow>, StoreError>; }
```
`check()` reste et vaut `check_with` sans conformité. La lecture est partagée : chaque access unit lue pour la syntaxe est donnée au `Checker`. Les fautes `syn-*` alimentent aussi `verdicts` par `fact_of_syntax_rule`. `SCHEMA_VERSION` passe à **« 24 »** (table `verdicts`, vidée avec l'analyse remplacée) ; `ma-store` ne dépend pas de `ma-conform` (`FactId` vient de `ma-core`). `first_message` est `None` si le message a été mis en sourdine.

**Lecture.** L'ES brut est relu par blocs de 1 Mio : il faut assembler l'access unit entière, jusqu'à `MAX_AU_BYTES` ; au-delà, elle est sautée. Une access unit illisible ou trop grande est sautée et comptée (`vid-pass-au-skipped`), l'état des règles de flux repart comme après une coupure ; l'échec de la passe entière (`Stop::Failed`) reste pour un fichier perdu. Même PID et autre codec (dette z7-m3) : la suite n'est pas indexée, donc pas contrôlée.

- [ ] **Étape 1 :** tests : `defects_reported_once_per_sequence` (chaque entrée fautive de la Tâche 1 donne ses messages exacts, `[[file.conf_expect]]`) ; `verdict_survives_muting` (`mute_after` = 1, faute dans la 2e séquence : verdict présent) ; `chosen_video_first` et `prefer_moves_next` (ordre des pistes lu dans l'état) ; `cancel_under_500ms` et reprise par une nouvelle passe ; `conformance_off_same_messages_as_before` ; `oversized_au_skipped_and_said` ; `corrupted_corpus_never_panics`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; `cargo nextest run -p ma-open -p ma-store` ; commit `feat(ma-open): conformité dans la passe de syntaxe, verdicts en base`.

### Task 12: passe à la demande pour MP4, MOV et fMP4

**Fichiers :** `crates/ma-open/src/{check.rs,bmff/media.rs,bmff/source.rs,bmff/index.rs}`, `crates/ma-ts/src/syntax.rs` (`SyntaxEvents` : `on_track`), `crates/ma-open/tests/conformance_bmff.rs`. Couvre `VCONF.RUN.02`.

**Interfaces :** consomme `BmffAuSource::sample`, `read_background`, `BmffIndex::sample_on`, `videos`, `published`, `codec_at`, `codec_start`, `config_offsets`, `Checker::parameters`. Produit `Target::Bmff { … }` et `BmffMedia::syntax_analysis() -> Option<Arc<SyntaxAnalysis>>`. Les paramètres d'`avcC` et `hvcC` sont donnés au contexte avant le premier échantillon et à chaque changement de configuration ; ils ne comptent pas comme unités de l'access unit. `read_background` rend la plage des jeux insérés : la retrancher des octets donnés au `Checker`. Piste chiffrée : non contrôlée, dite `vid-pass-encrypted` (Info). Variantes OTT en fMP4 (HLS, DASH, ouvertes par `open_representation`) : même chemin.

**Codec par init (M8d, Tâche 8b)** : le codec d'une piste peut changer à un nouvel init (`codec_at`, `codec_start`) ; `Target::Bmff` prend le codec au rang, pas à la piste, et ouvre alors un nouveau `Checker` et une nouvelle séquence. `BmffSample.period` qui change, trou de segment ou de `sidx` : `discontinuity`. `dts_raw` et `cts_offset` sont convertis en 90 kHz. Échantillon hors du segment, boîte coupée ou segment en échec : access unit sautée (Tâche 11). Au-delà de `mp4-sample-limit`, rien n'est contrôlé, comme le dit déjà ce message. Les messages de la passe portent `on_track(track_ID)`. L'indexation du moteur lance la syntaxe en `Launch::OnDemand` : pas de message en double.

- [ ] **Étape 1 :** tests : `same_defects_ts_mp4_fmp4` (`h264_level_rate` et ses deux remux : mêmes règles hors `systems` et `dvb`) ; `index_reads_same_bytes` (octets lus à l'indexation, lecteur compteur, égaux à la valeur relevée avant la tâche) ; `out_of_band_params_only` ; `encrypted_track_skipped` ; `config_change_opens_sequence` ; `hls_fmp4_variant_checked` ; `codec_change_opens_checker` ; `missing_segment_skipped` ; `two_videos_mp4_messages_have_track` ; `cancel_mid_sample`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; commit `feat(ma-open): contrôle de syntaxe et de conformité à la demande pour le BMFF`.

### Task 13: moteur — fiche, réglages, lancement, vidéo choisie

**Fichiers :** créer `crates/ma-engine/src/{sheet.rs,api/sheet.rs}` ; modifier `api/{methods,dispatch,settings,ts,mod,job}.rs`, `engine.rs`, `launch.rs`, `transport.rs`, `report.rs`, `export/mod.rs`, `settings.rs`, `contract/engine-api.ts`, `contract/v1-names.txt`, enregistrements du simulateur. Couvre `SHEET.VERDICT.01`, `VCONF.RUN.01`, `VCONF.DVB.01`, `RPT.VIDEO.01`.

**Interfaces, produit :**
```rust
pub fn video_sequences(&self, session: SessionId, video: u32) -> Result<Reply<VideoSequences>, ApiError>;
pub fn video_sheet(&self, session: SessionId, video: u32, sequence: u32) -> Result<Reply<VideoSheet>, ApiError>;
pub struct VideoSheet { video, sequence: u32, pass: PassState, errors: u64, warnings: u64, rows: Vec<SheetRow> }
pub enum PassState { Off, Waiting, Running { percent: u8 }, Cancelled { percent: u8 }, Done }
pub struct SheetRow { theme: SheetTheme, fact: String, value: SheetValue, raw: Vec<RawField>, verdict: Verdict, messages: u64, first_message: Option<u64>, target: Option<FieldTarget> }
pub enum Verdict { Ok, Warning, Error, Pending, NotApplicable, NotDeclared }
pub struct FieldTarget { decode_idx: u32, kind: FactUnitName, id: u8, field: String }      // dans les paramètres actifs ou l'access unit
pub struct ConformanceSettings { auto: bool, order: bool, profile: bool, level: bool, output: bool, systems: bool, dvb: bool, hdr: bool } // dvb: false, le reste true
```
`SheetValue` est une énumération de valeurs structurées (taille, rationnel, débit, nom, luminances…), sans texte. `errors` et `warnings` comptent les messages de conformité de la vidéo, comme le rapport filtré sur elle. `Locator` reçoit la vidéo choisie : elle sert quand le message n'a pas de piste propre et qu'elle appartient au programme.

**Réglages** : `Settings.conformance: Option<ConformanceSettings>` (`#[ts(optional = nullable)]`, comme `mp4`), `None` = défauts.

**Lancement** : `transport::syntax_work` appelle `check_with`. `launch.rs` décide une fois par session, quand le mode de décodage est connu ; avec `Auto`, `conformance.auto` lance la Syntaxe sans attendre ce mode, et la décision suivante ne la relance pas (une seconde soumission sous la clé « syntax » remplacerait la première) : test `syntax_launched_once`. `transport::available` rend désormais Syntaxe pour le BMFF : adapter `launch_table` et les tests de `contract.rs`, `bmff_api.rs` et `transport.rs`. BMFF **distant** (HTTP, variante HLS ou DASH) : la passe lit tout le média, alors que l'indexation n'en lit que les têtes ; la condition tient dans une seule fonction de `launch.rs` (question au porteur, voir « Recalage »).

**Localisation** : `Locator::frame` ne lit la piste d'un message que pour `Family::Mp4` ; la lire aussi pour `Video` et `Syntax`, sinon un MP4 à deux vidéos n'a pas d'image. `frame_at_on` suit la vidéo de référence : il faut une recherche par vidéo. `Locator` est construit dans `report.rs`, `transport.rs` et `export/mod.rs`. `errors` et `warnings` ne comptent que les sept sous-familles : « index » et « mp4 » portent déjà des messages `Video` (`RECOVERY_UNRESOLVED`).

- [ ] **Étape 1 :** tests : `verdict_table` (les six verdicts, un cas chacun, dont réglage coupé et passe annulée jamais « conforme ») ; `every_fact_has_a_rule_or_is_listed` ; `sheet_before_pass_end` ; `auto_launch_after_index`, `auto_off_no_job`, `on_demand_policy_wins` ; `dvb_setting_applies_next_pass` ; `selected_video_locates_messages` (`ts_two_videos`) ; `message_with_own_pid_unchanged` ; `syntax_launched_once` ; `two_videos_mp4_located` ; tests de contrat.
- [ ] **Étape 2 :** ÉCHEC, implémentation, contrat et simulateur régénérés (< 3 Mo) ; commit `feat(ma-engine): fiche vidéo, réglages de conformité, messages sur la vidéo choisie`.

### Task 14: interface — fiche en clair

**Fichiers :** créer `app/src/components/VideoSheet/{VideoSheet,SheetRow,VerdictMark}.tsx`, `format.ts`, CSS et tests ; `locales/*/ui.ftl`. Couvre `UI.SHEET.03`, `UI.SHEET.04`, `UI.SHEET.01` (contenu). Maquette : `FicheView.dc.html`.

- [ ] **Étape 1 :** tests vitest sur trois enregistrements (HEVC HDR10, H.264 en erreur, MPEG-2 en attente) : sept thèmes repliables ; `six_marks_have_labels_and_shapes` ; colonne brute si la place suffit, infobulle au survol **et au focus** sinon ; compteur de messages ; ‹ › entre séquences ; états sans vidéo, illisible, en cours, annulé avec « Relancer le contrôle » ; valeurs FR et EN (`23,8 Mb/s`, `23.8 Mb/s`) ; contraste des trois marques neutres (`test/contrast.ts`).
- [ ] **Étape 2 :** ÉCHEC, implémentation ; commit `feat(app): fiche en clair de la vidéo`.

### Task 15: interface — onglet Syntaxe, liens, barre d'état

**Fichiers :** `app/src/components/{SyntaxView,DataPanel,StatusBar,Tabs,AppShell}/`, `app/src/store/app.ts`. Couvre `UI.SHEET.01`, `UI.SHEET.02`, `UI.CONF.STATUS.01`. Maquettes : `FicheB*`, `SyntaxView`, `StatusBar`.

**Interfaces, produit :** store `SyntaxTarget { video, decodeIdx, kind, id, field, nonce }` et `openSyntaxField(target)`. Vue brute : section repliable « Paramètres actifs », puis access unit courante ; Déc. / Hex. dans son en-tête. Les bascules Vue brute et Vue hexadécimale sont mémorisées comme les autres préférences de vue. `SOURCES.syntax.families` de la LED compte aussi `video`.

- [ ] **Étape 1 :** tests vitest : `field_from_p_picture_opens_active_params` ; `message_revealed_despite_filter` ; `sequence_follows_current_picture` ; `profile_row_of_data_panel_opens_sheet` ; `status_counts_equal_report` ; `status_says_running` ; clavier (Entrée, Ctrl+Entrée) ; recherche et « Message suivant » existants toujours verts.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; Playwright à 1366 × 768 et 1920 × 1080 sous `xvfb-run -a` ; commit `feat(app): fiche en vue principale de l'onglet Syntaxe, vue brute, résumé de conformité`.

### Task 16: interface — sous-familles et réglages

**Fichiers :** `app/src/components/ReportTable/`, `app/src/components/SettingsDialog/` (`ConformanceSection.tsx`, `model.ts`, `overridden.ts`). Couvre `UI.CONF.REPORT.01`, `UI.CONF.SET.01`, `VCONF.DVB.01` (réglage).

`ReportFilter.sub_families` est déjà une liste côté moteur : tâche d'interface seulement. `SubfamilyFilter.tsx` (cité par HANDOFF) est à créer ; une huitième case « Autres » couvre « index » et « mp4 ».

- [ ] **Étape 1 :** tests vitest : menu à cases des sept sous-familles, plus « Autres », quand la famille Vidéo est affichée ; champ libre gardé pour les autres familles ; comptes et export suivent le filtre ; libellés traduits, nom d'API inchangé ; réglages par défaut (tout sauf DVB) ; « Tout cocher » ; « Relancer le contrôle » applique le réglage.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; commit `feat(app): sous-familles de conformité et réglages`.

### Task 17: absence de faux positifs, fuzz, mesures, documentation

**Fichiers :** `crates/ma-engine/tests/conformance_clean.rs` ; `fuzz/fuzz_targets/conform.rs`, `fuzz/Cargo.toml`, `xtask/src/fuzz.rs` (`TARGETS`, 16 → 17) ; `xtask/src/measure.rs`, `crates/ma-engine/examples/session_bench.rs` ; `requirements/m8/conformite-video.yaml` ; e2e ; `docs/23-mesures-m8e.md` (le 22 est pris), `docs/05-*.md`. Couvre `VCONF.CLEAN.01`, `VCONF.ROBUST.01`, `PERF.CONF.01`.

- [ ] `clean_corpus_has_no_finding` sur toutes les entrées `clean` (gros fichiers en étape longue) ; toute entrée retirée de `clean` l'est avec sa raison écrite. `every_rule_has_a_faulty_case` : chaque règle du catalogue est levée par une entrée ou un test nommé.
- [ ] Passe sur les flux de conformité publics ITU-T : chaque message est examiné ; un faux positif est corrigé, un vrai écart est noté.
- [ ] Cible de fuzz `conform` (faits et `Checker`), 60 s ici, porte complète à la Tâche 18.
- [ ] Banc `PERF.CONF.01` (l'exigence passe de `draft` à `validated` avec son banc : `measured_reqs` écarte les `draft`) : passe avec et sans conformité sur `mpts_long` et `mp4_long`, 3 tours. Au-delà de 1,25 : optimiser, sinon présenter le chiffre au porteur sans changer le seuil. **Décision du porteur (2026-12-27) : seuil porté à 1,5 sur `mpts_long` (mesuré : 1,39).**
- [ ] e2e : ouvrir `h264_level_rate`, lire l'erreur dans la fiche, aller au message puis au champ. Commit par sujet.

### Task 18: relecture globale et vague de correction finale

- [ ] Relecture de la branche entière (`f5adc0e8..feat/m8e`) par le modèle le plus capable ; une vague de correction ; relecture ciblée. Elle ne remplace pas la relecture commune M8e + M8f (plan M8f, Tâche 18, base 4736a04c).
- [ ] CI complète (`timeout 2700 xvfb-run -a cargo xtask ci`), porte de fuzz complète, `cargo xtask trace` ; exigences couvertes à `implemented`.
- [ ] Bilan au porteur ; fusion locale. Aucune publication : version complète après M8f (plan M8f, Tâche 19). Brouillon des notes de M8e dans son document de mesures.

## Auto-revue

- **Couverture :** les 44 exigences ont une tâche. Reports de la conception : point de reprise (T6), `field_seq_flag` (T5), trois `ue` (T2), vidéo choisie (T13).
- **Dépendances :** 0 → 1 → 2 → 3 → 4 → 5 → 6 → 7 → 8 → 9 → 10 → 11 → 12 → 13 → 14 → 15 → 16 → 17 → 18. La Tâche 4 est indépendante des Tâches 5 à 12 pour les interfaces ; les Tâches 8, 9 et 10 ne dépendent, pour les règles, que de la 7. Elles restent **en séquence** : 2, 3, 4 et 7 à 12 écrivent `engine.ftl`, 7 à 10 `ma-conform/src/{lib,messages}.rs`, 14 à 16 `ui.ftl`.
- **Vérifié dans les textes :** H.264 (08/2024), H.265 (07/2024), H.222.0 (08/2023), H.262 (02/2000), TS 101 154 V2.10.1. L'édition H.262 de 2000 ne contient pas les amendements suivants : la Tâche 8 le signale si une édition plus récente change une limite.

## Recalage (Tâche 0, 2026-12-27)

Base : `main` f5adc0e8. Vérifié par lecture et `grep`, sans compilation. Le tableau des paires de tâches et le détail des décisions sont au journal d'exécution.

**Noms exacts, inchangés :** `sei_message_header`, `payload`, `PocWalker`, `StoredParam`, `SyntaxAnalysis`, `BmffAuSource::{sample, read_background}`, `BmffIndex::{sample_on, videos, published}`, `Interp::{Name, Msg}`, `check_catalog`, `RunKind::Syntax`, `Locator`, `x265_params`, `color_args`, `derive_syntax_error`, `index_guard`, `corpus_align`.

**Corrigé dans le texte**

| Tâche | Changement |
|---|---|
| 1 | `[[file.conf_expect]]` au lieu de `[[file.expect]]` (TR 101 290) ; `clean` dans les deux structures ; `ts_two_videos` existe déjà |
| 2 | `vps.rs`, `rules.rs`, catalogues ajoutés ; `HrdRate` crée `ma_core::facts` |
| 3 | `UserData` reste dans `ma-bits`, pays optionnel ; `BarData` défini ; entrées Dolby Vision (z3-m5) ; horodatage H.264 déjà décodé |
| 5 | `Sequences` rendu, `cancel` ajouté ; paramètre `container` ; lecture de tous les jeux d'une piste ; `picture_rate` (durée d'un ES en trames) ; `StreamDecl` dérivé ; exception de P8 |
| 6 | Drapeaux dans les bits libres (79 octets) ; schéma « 23 » ; `ends` non indexé en BMFF |
| 7 | `Checker::parameters` ; `AuInput.ends` retiré ; paires de champs ; `Needs::Both` ; plusieurs faits par règle ; `vid-order-incomplete-au` redéfinie |
| 8 | Instant du maximum dans `SlidingMax` |
| 11 | `TrackState` → `CheckState` (nom pris) ; schéma « 24 » ; access units sautées, et dites |
| 12 | Codec par init, périodes, segments absents, `on_track` ; messages `vid-pass-*` au catalogue |
| 13 | Fichiers manquants ; réglages optionnels ; un seul lancement ; piste lue pour `Video` et `Syntax` |
| 16, 17, 18 | Case « Autres » ; document 23 ; relecture commune maintenue en M8f |

**Ce que M8d apporte et que le plan ignorait** (docs/05, « Reports de M8 ») : codec par init (Tâche 12) ; z3-m5 (faite en Tâche 3) ; z7-m3, même PID et autre codec : reste en dette, la passe suit l'index ; limite de 8 000 000 d'échantillons fMP4 : la passe s'arrête avec l'index ; init coupé, segments supprimés ou en échec : access units sautées ; z3-m7, contrôleurs MP4 hors du fuzzing : reste en dette, la cible `conform` ne les couvre pas ; ponctuation mêlée de `fr/ui.ftl` et « Mb/s » contre « Mbit/s » : les textes nouveaux suivent la règle de ce plan et les maquettes (« Mb/s »), sans retoucher les anciens.

**Avis du porteur demandé (Tâche 13) :** démarrage automatique sur un MP4, un fMP4 ou une variante HLS ou DASH **distants**. La conception dit « démarre d'elle-même après l'indexation », mais la passe téléchargerait alors tout le média. Proposé : là, attendre « Lancer le contrôle », les lignes restant « en attente ». Sans réponse avant la Tâche 13, la conception s'applique telle quelle.
