# MVP — M4 Syntaxe vidéo (H.264, HEVC, MPEG-2) : plan d'implémentation

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Le moteur lit, champ par champ, les en-têtes vidéo H.264, HEVC et MPEG-2 : il contrôle ceux de tout le fichier pendant l'indexation (messages « Syntaxe » positionnés) et rend, à la demande et pour une image, les deux arbres syntaxiques, les données Séquence/Image et les grilles de tranches et de tiles.

**Architecture:**
- `ma-bits` reçoit ce qui manque à l'enregistreur : fautes par champ (`Rule`, `Faults`), interprétations, indices, champ opaque, arbre d'unité (`UnitTree`) avec la correspondance bit de l'unité ↔ octet du flux, et les éléments communs aux normes (cadre des SEI, données utilisateur).
- Trois crates nouvelles, sans `unsafe` : `ma-h264`, `ma-h265`, `ma-mpeg2v`. Chacune expose un `Context` (jeux de paramètres reçus) et **une seule** fonction de lecture par unité, générique sur `Recorder` : `Fast` pour l'indexation, `TreeRecorder` pour l'arbre.
- `ma-es` perd ses mini-lecteurs : son découpeur appelle les trois crates en mode rapide, rend des **événements** (jeu de paramètres changé, faute) à côté des frontières d'AU, et offre la façade par norme (`SyntaxContext`, `au_syntax`, `au_data`).
- Les indexeurs (`ma-ts`, `ma-open::es_file`) transforment les événements en messages du rapport (famille `Syntax`) et en lignes `param_sets` de la base de travail (une ligne par changement de contenu). `ma-open` expose l'accès à la demande (`SyntaxAccess`) et le contrôle à la demande (`SyntaxAnalysis`, bascule de la règle des 10 %).

**Tech Stack:** Rust stable (édition 2024), `rusqlite` (déjà présent), `thiserror`, `proptest` (dev), `sha2` (xtask). Oracles : `ffmpeg -bsf:v trace_headers` (FFmpeg 6.1), `ffprobe`. Outils du corpus public : `curl`, `unzip`. Mesures : `index_bench` (`ma-ts`, option `--syntax`).

**Spec:** `docs/superpowers/specs/2026-12-04-m4-syntaxe-video-design.md` (décisions du porteur §2 et choix du rédacteur §10, qui font foi). Entrées : `requirements/mvp/{syntaxe,donnees,image,performance}.yaml`, `docs/02-stack-technique.md` (§3.1, §3.2, §5.3, §5.5), `docs/03-brief-design.md` (§4.4, §4.5, §4.8), `docs/05-feuille-de-route-mvp.md` (« Reports de M2a vers M4 »), `docs/09-mesures-m3.md` (méthode de mesure). Normes : ITU-T H.264 (§7.3, §7.4, §8.2.1, annexes D et E), ITU-T H.265 (§7.3, §7.4, §6.5.1, §8.3.1, annexes D et E), ISO/IEC 13818-2 (§6.2, §6.3).

## Décisions à valider par le porteur

Le plan est écrit en supposant chaque recommandation acceptée. Ce que la spec a tranché (§2, §10) n'est pas repris : contrôle de tout le fichier pendant l'indexation et règle des 10 %, trois crates, en-tête de chaque tranche en mode rapide, jeux « en vigueur » = dernier reçu avant l'image, POC calculé à la demande et non stocké, timecode et AFD inclus, erreurs dues au transport signalées avec lien de cause, liste des SEI détaillées, grilles en blocs et en pixels.

| # | Décision | Recommandation et raison |
|---|---|---|
| D1 | **Statuts des exigences en fin de M4.** | Règle de M2b et M3 (chaque niveau couvert). Passent en `implemented` : SYN.TREE.03, SYN.TREE.04, SYN.ROBUST.01 (niveau `unit` seul). Restent `validated`, couvertes au niveau `unit` : SYN.TREE.01, SYN.TREE.02, SYN.ERR.01, IMG.GRID.01, DATA.SEQ.01, DATA.PIC.01 (`ui` en M6) ; SYN.VIEW.01 à 03 (`ui`). Aucun texte d'exigence n'est reformulé. |
| D2 | **Octets gardés par l'indexeur** (spec §3.1, §6). | Jeux de paramètres : **65 536** octets (`MAX_PARAM_SET_BYTES`) ; tranche H.264 ou HEVC : **1 024** (`MAX_SLICE_HEADER_BYTES`, 64 aujourd'hui) ; tranche MPEG-2 : 16 ; SEI et autres : 4 096 (inchangé). 1 024 octets couvrent les tables de pondération et environ 250 points d'entrée HEVC ; au-delà, l'en-tête est lu jusqu'à la borne sans erreur (`End::Cut`). Coût : une copie et un désemballage de 1 Kio au plus par tranche, mesurés en Tâche 17. L'alternative 256 coûte moins mais coupe les en-têtes WPP en UHD. |
| D3 | **Retrouver les jeux en vigueur** (spec §9). | Table `param_sets` de la base de travail : **une ligne par changement de contenu** d'un jeu (octets du jeu, image qui le porte). « En vigueur à l'image N » = pour chaque identifiant, la dernière ligne dont l'image est ≤ N. Rien en mémoire qui croît avec la durée ; un saut arrière ou avant donne le bon jeu sans relire le flux. Un PPS garde le numéro du SPS qui était en vigueur à sa réception (`dep`) : son arbre est relu avec ce SPS-là, comme à l'indexation. L'alternative (position des jeux dans chaque ligne d'image) grossit chaque ligne de l'index pour une information qui ne change presque jamais. |
| D4 | **Règle anti-noyade du rapport** (spec §3.4, §9). | (a) Un jeu de paramètres **identique** au précédent de même identifiant (empreinte 64 bits et longueur) n'est ni relu ni signalé : un message par contenu distinct, à la position de sa première occurrence. (b) Dans une image, **un message par règle et par type d'unité** (première occurrence) ; l'arbre de l'image les montre toutes. (c) Les fautes de dépendance (jeu absent, image non interprétable) : une fois par (règle, identifiant), réarmées quand un jeu de ce type et de cet identifiant arrive. (d) La sourdine de M3 (1 000 par analyse, identifiant et PID) s'applique par-dessus. |
| D5 | **Forme des messages** (spec §9). | `Family::Syntax`, sous-famille par norme : `h264`, `hevc`, `mpeg2`. **Un identifiant par règle** (`syn-h264-sps-poc-type`…), paramètres uniformes `clause` (section de la norme) et `value` (valeur lue). La liste des règles est dans les Tâches 3 à 7 (environ 70). Gravité : erreur, sauf les valeurs réservées que la norme demande d'ignorer (avertissement). |
| D6 | **Lien de cause vers une perte de transport.** | `Cause` devient `{ kind: CauseKind, packet }` avec `CauseKind::Indicator(Indicator)` (M3) et `CauseKind::TransportLoss` (nouveau : premier paquet reçu après le trou qui a endommagé l'image). Les contrôles TR 101 290 étant lancés à la demande, l'indexation ne connaît pas d'occurrence 1.4 à citer ; elle connaît le trou. Coût : une vingtaine de sites de M3 à adapter. L'alternative (un champ à part dans `Message`) évite ces retouches mais donne deux formes de cause. |
| D7 | **Interprétations** (spec §3.2). | Deux formes : `Interp::Name` pour un **nom normatif** écrit pareil en français et en anglais (« High », « IDR_W_RADL », « B », « 4:2:0 »), non traduit comme les noms d'éléments ; `Interp::Msg` (identifiant Fluent et paramètres) pour ce qui se traduit ou se calcule (« 4.0 », « réservé », « non spécifié », rapports). **Écart à la lettre de la spec §3.2**, qui demande un identifiant de message partout ; il évite environ 150 clés Fluent aux deux textes identiques. Si le porteur refuse, chaque `Name` devient une clé `syn-name-…` (changement local à `ma-bits` et aux catalogues). |
| D8 | **POC après un point de reprise qui n'est pas un IDR** (CRA en milieu de flux, point de reprise H.264). | Le calcul part du dernier point de reprise de l'index avant l'image, **avec l'état initial d'un décodeur qui démarre là** (`PicOrderCntMsb = 0`, `FrameNumOffset = 0`). La valeur peut différer, d'un multiple de `MaxPicOrderCntLsb`, de celle d'un décodeur parti du début du fichier ; l'ordre dans la séquence est juste. Parcours borné à 4 096 images : au-delà, POC absent (`None`). L'alternative (remonter à l'IDR) relit un nombre d'images non borné. |
| D9 | **Corpus de conformité** (spec §3.6, §9). | Source : archives officielles ITU-T (JVT et JCT-VC), 30 flux H.264 et 32 flux HEVC listés en Tâche 8 ; le cache ne garde que le flux extrait. Visé : moins de 300 Mo téléchargés, moins de 100 Mo gardés. Les SHA-256 sont relevés au premier téléchargement puis figés dans le manifeste. Repli si une archive est introuvable : le même flux sur le miroir FATE de FFmpeg, consigné dans le manifeste. |
| D10 | **SEI dont la lecture dépend du SPS** (`pic_timing`, `buffering_period`, `decoding_unit_info`). | Détaillées **dans l'arbre seulement**, avec le SPS de la 1re tranche de l'image ; à l'indexation elles sont listées (type, taille) sans être lues, car le SPS actif n'est pas connu quand la SEI arrive. Une faute à l'intérieur de ces charges est marquée dans l'arbre et n'a pas de message au rapport. |
| D11 | **Grilles hors du cas courant.** | H.264 avec FMO (`num_slice_groups_minus1 > 0`) : la carte des groupes (§8.2.2) n'est pas calculée ; la grille donne l'adresse et le groupe de chaque tranche, marquée `Fmo`. MPEG-2 : une tranche est une ligne de macroblocs (`slice_vertical_position`) ; l'abscisse de début, qui est dans les données de macroblocs, n'est pas lue. Les deux relèvent de M11. |
| D12 | **IMG.GRID.01 au niveau `unit`.** | L'encodeur du corpus (x265) ne fait pas de tiles. Le test `unit` porte sur des en-têtes HEVC **synthétiques** (1920×1080, 4 tranches, 8 tiles) et sur les flux de conformité `TILES_A` et `TILES_B`. Le fichier décodable « 4 slices, 8 tiles » du critère `ui` est à produire en M6 (report inscrit dans 05). |
| D13 | **Dépendance `ma-bits` → `ma-core`** et code commun. | `ma-bits` dépend de `ma-core` (sans dépendance lui-même) pour `MsgDef`, `Severity` et `Interp`. Le cadre des SEI et les données utilisateur (AFD « DTG1 », « GA94 ») communs aux normes vivent dans `ma-bits` (`sei.rs`, `userdata.rs`) plutôt que dans une quatrième crate. |
| D14 | **Mesure de la règle des 10 %** (spec §3.1). | Trois binaires `index_bench` : `main` à c988648 (référence), M4 en lecture d'index seule, M4 en contrôle complet ; `uhd_big` et `mpts_long`, 5 exécutions en séries alternées, machine calme (méthode de 09 §1). Contrôle complet ≤ 10 % sur les deux fichiers ⇒ `DEFAULT_SYNTAX_LAUNCH = Launch::WithIndex` ; sinon `OnDemand`. Si la lecture d'index seule dépasse elle-même 10 %, la bascule ne suffit pas : le coût est profilé et le porteur consulté avant de clore M4. |

## Choix de conception (laissés au concepteur par la spec §9)

Fixés par ce plan ; chacun est porté par un test nommé dans la tâche qui le possède.

- **Unité et offsets.** Une unité est la suite d'octets qui suit `00 00 01` : NAL avec son en-tête (H.264 : 1 octet ; HEVC : 2), ou unité MPEG-2 avec son octet de code. Les offsets de l'arbre sont en bits **depuis le début de l'unité désemballée** (c'est la position qu'imprime `trace_headers`) : `profile_idc` d'un SPS H.264 est à l'offset 8. Une tranche se termine par un champ opaque `slice_data` qui couvre le reste : la somme des longueurs des feuilles égale donc toujours la taille de l'unité désemballée.
- **Fautes.** Une règle violée est poussée dans `Syntax::faults` (tableau fixe de 16, sans allocation) et marquée sur le nœud par l'enregistreur. `Syntax::fault` signale et continue ; `Syntax::stop` signale et rend `BitError::Unreadable` quand la valeur lue commande la suite de la syntaxe (compteur hors plage, type inconnu). Les groupes traversés par l'erreur sont étiquetés `UNREADABLE` ou `TRUNCATED` ; une seule faute est poussée par erreur de lecture.
- **Lecture bornée.** `whole = false` dit que les octets donnés sont le début d'une unité plus longue : la fin des données n'est alors pas une faute (`End::Cut`).
- **Jeu de paramètres en erreur** (spec §3.1) : il remplace le précédent de même identifiant. `core_ok` dit que tout ce dont dépend l'en-tête de tranche a été lu (pour un SPS : tout ce qui précède le VUI). Une tranche dont le PPS ou le SPS est absent, ou sans `core_ok`, est lue jusqu'à l'identifiant de PPS (`Stage::Start`) et signalée une fois (D4 c).
- **Événements du découpeur.** `AuFramer::events` rend, en offsets d'ES, les jeux de paramètres changés et les fautes. L'indexeur rattache un événement à la première entrée ajoutée dont la fin dépasse son offset : c'est elle qui donne l'image (`decode_idx`) du message et de la ligne `param_sets`.
- **Position d'un message.** TS : offset et numéro du paquet qui porte le premier octet du champ fautif, PID, image. ES brut : octet exact dans le fichier, image.
- **Contrôle à la demande** (bascule) : les octets de chaque image, relus par l'index dans l'ordre de décodage, sont poussés dans **le même découpeur** en niveau `Full`. Les messages égalent ceux de l'indexation, par construction.
- **Redéfinition interdite** : un SPS (ou VPS) de contenu différent du précédent de même identifiant, dans une image qui n'est pas IDR (H.264) ou IRAP (HEVC), donne `syn-h264-sps-redefined`, `syn-hevc-sps-redefined` ou `syn-hevc-vps-redefined` à la position du jeu, quand la 1re tranche de l'image est lue.
- **MPEG-2.** Le « jeu de séquence » (`ParamKind::Mpeg2Sequence`) est le bloc `sequence_header` et les extensions qui le suivent jusqu'au premier `group_of_pictures_header` ou `picture_header` ; le GOP est un jeu à part (`Mpeg2Gop`, une ligne par GOP dont le contenu change). Sans `sequence_extension`, le flux est du MPEG-1 : les en-têtes communs sont lus, `SeqInfo::profile` vaut `Name("MPEG-1")`.
- **Extensions non lues** : SVC, MVC, 3D, SCC et multicouche HEVC. Leurs unités sont listées (`Unit::Other`) ; `sps_extension_4bits` non nul est suivi d'un champ opaque `sps_extension_data_flag`.

## Global Constraints

- Les règles de M0 à M3 s'appliquent : GPL-3.0-or-later, édition 2024, Rust stable, `clippy -D warnings` (pedantic), `cargo deny`, **90 % des lignes** par crate `crates/ma-*`, `cargo xtask ci` vert en local, aucune CI GitHub hors étiquette `v*`. Textes et documents en français, identifiants en anglais. Les trois nouvelles crates ont `[lints] workspace = true`.
- `unsafe` **uniquement dans `ma-ffmpeg`**.
- **Un seul code de lecture par élément de syntaxe** (spec §3.1) : aucune fonction propre à un mode. Le mode rapide n'alloue pas par champ et ne construit aucun nom ; les noms sont des `&'static str`.
- **Les deux modes donnent les mêmes valeurs et les mêmes fautes** : testé par unité, par proptest et par fuzzing différentiel.
- **Aucun parseur ne panique** ; une donnée invalide produit une faute et la lecture continue quand c'est sûr.
- **Noms d'éléments : ceux des normes**, en anglais, non traduits. **Le moteur n'émet aucun texte en langue naturelle** : messages et interprétations traduisibles = identifiant Fluent (`[a-z][a-z0-9-]*`) et paramètres typés, présents dans `locales/{fr,en}/engine.ftl` avec les mêmes variables (`catalog_is_complete` dans chaque crate qui déclare des messages : `ma-bits`, `ma-h264`, `ma-h265`, `ma-mpeg2v`).
- **Le moteur ne démultiplexe pas avec FFmpeg** ; `ffmpeg`, `ffprobe` et `trace_headers` restent des oracles. Pas de `mmap` du fichier analysé.
- **Mémoire bornée pendant l'indexation** : `Context` à tableaux fixes (H.264 : 32 SPS, 256 PPS ; HEVC : 16 VPS, 16 SPS, 64 PPS), tampon d'unité ≤ `MAX_PARAM_SET_BYTES`, empreintes des jeux (12 octets par identifiant), événements en attente ≤ 4 096 par piste. PERF.INDEX.02 (< 200 Mo sur `uhd_big`) reste vrai. Rien n'est stocké par image pour la syntaxe ; les arbres sont reconstruits à la demande (02 §3.1).
- **Règle des 10 %** (spec §2.2, §3.1) : surcoût de l'indexation mesuré contre `main` à c988648 sur `uhd_big` et `mpts_long` ; au-delà, contrôles et messages passent à la demande.
- **Index identique** à celui de c988648 sur tout le corpus, sauf exceptions justifiées par la norme et listées nommément dans le test (Tâche 9).
- Contraintes de base de M2b et M3 reconduites (SQLite `bundled`, WAL, un seul écrivain, lots de 8 192 lignes, la navigation n'attend jamais l'écrivain, sourdine `DEFAULT_MUTE_AFTER = 1_000`).
- Tests : locaux seulement ; ressource absente ⇒ message explicite, jamais d'abandon silencieux : `corpus public absent : lancer cargo xtask corpus fetch`, `uhd_big absent : test non exécuté (cargo xtask corpus gen --big)`.
- `#[covers("ID")]` ne marque que les tests qui vérifient un critère d'acceptation de l'exigence citée.
- Commits en français, sous l'identité du dépôt (Bertrand GUYOT), message terminé par `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Le PDF `CMA-1820-User-Guide.pdf` reste hors du dépôt : ne jamais l'ajouter à un commit.
- Machine de référence : NUC i7-10710U, Ubuntu 24.04, FFmpeg 6.1. Mesures au calme : charge sur 1 min < 1,5 au lancement, `uptime` et `top` relevés avant et après chaque série.

## Review Focus

1. **Jeu de paramètres redéfini en cours de flux** (même identifiant, contenu différent, à un IDR) : une image d'avant montre l'ancien jeu, une image d'après le nouveau, dans les deux sens de navigation ; jamais « le dernier lu ». Tests : Tâche 12, `redefined_sps_shows_the_set_in_force_at_each_image` ; Tâche 9, `sps_redefined_outside_idr_is_reported_once`.
2. **Flux pris en cours de route** (capture qui commence avant le premier SPS/PPS) : les premières images sont « non interprétables », avec un seul message par identifiant de jeu manquant, aucune valeur inventée ; tout redevient normal au premier jeu reçu. Test : Tâche 9, `stream_without_parameter_sets_reports_once_then_recovers`.
3. **Déluge de fautes** (chaque tranche d'un long fichier fautive) : le rapport reste borné (D4 et sourdine), les totaux sont exacts, la mémoire de l'indexeur ne croît pas. Test : Tâche 11, `syntax_flood_stays_bounded`.
4. **En-tête de tranche plus long que la borne** (points d'entrée HEVC d'une image WPP, tables de pondération) : aucune faute « tronquée » à l'indexation, en-tête complet dans l'arbre. Tests : Tâche 6, `long_entry_point_list_is_cut_not_truncated` ; Tâche 9, `slice_longer_than_cap_gives_no_fault`.
5. **Entrée d'index faite de deux champs** (PAFF, MPEG-2 en images de champ) : l'arbre de droite liste les unités des deux champs, la structure vaut « paire de champs », le POC est le plus petit des deux, chaque champ a sa grille. Tests : Tâche 13, `field_pair_entry_has_both_fields` ; Tâche 14, `field_pair_gives_two_grids`.

---

## Structure des fichiers

```
crates/ma-core/src/{syntax.rs (nouveau : Interp, Label, ParamKind, SeqInfo, PicInfo, Timecode, grilles), message.rs (Family::Syntax),
                    tr.rs (CauseKind), lib.rs}
crates/ma-bits/{Cargo.toml (ma-core), src/{syntax.rs, reader.rs (Unreadable), rbsp.rs, rules.rs (nouveau), tree.rs (nouveau : UnitTree, End),
                sei.rs (nouveau), userdata.rs (nouveau), lib.rs}}
crates/ma-h264/{Cargo.toml, src/{lib.rs, rules.rs, labels.rs, nal.rs, sps.rs, vui.rs, pps.rs, slice.rs, sei.rs, poc.rs, info.rs, grid.rs},
                tests/{trace_oracle.rs, conformance.rs}}
crates/ma-h265/{Cargo.toml, src/{lib.rs, rules.rs, labels.rs, nal.rs, ptl.rs, vps.rs, sps.rs, vui.rs, pps.rs, slice.rs, sei.rs, poc.rs, info.rs, grid.rs},
                tests/{trace_oracle.rs, conformance.rs}}
crates/ma-mpeg2v/{Cargo.toml, src/{lib.rs, rules.rs, labels.rs, sequence.rs, picture.rs, slice.rs, info.rs, grid.rs}, tests/trace_oracle.rs}
crates/ma-es/src/{framer.rs (NalParser, événements), h264.rs, hevc.rs, mpeg2.rs (réécrits sur les crates), events.rs (nouveau),
                  syntax.rs (nouveau : SyntaxContext, au_syntax, au_data, PocWalker), sei.rs (supprimé), lib.rs}
crates/ma-store/src/{schema.rs, params.rs (nouveau : param_sets), report.rs (Family, cause), runs.rs (RunKind::Syntax), writer.rs, store.rs, lib.rs}
crates/ma-ts/src/{index.rs (événements, trous avec paquet, IndexOptions::syntax), file.rs}, examples/index_bench.rs (--syntax)
crates/ma-open/src/{es_file.rs, readers.rs, registry.rs (OpenOptions, MediaFile::syntax), syntax.rs (nouveau : SyntaxAccess, SyntaxAnalysis), lib.rs},
               tests/{index_guard.rs, syntax.rs, fixtures/index_c988648.tsv}
crates/ma-testkit/src/{oracle.rs (trace_headers, ffprobe_video_stream), trace.rs (nouveau : compare_trace, annexb_units), corpus.rs (corpus public), lib.rs}
crates/ma-tr101290/src/* (Cause::indicator)
xtask/src/{fetch.rs (nouveau), corpus.rs (flux corrompus), main.rs, fuzz.rs}, xtask/Cargo.toml (sha2)
fuzz/fuzz_targets/{syn_h264.rs, syn_hevc.rs, syn_mpeg2.rs}, fuzz/Cargo.toml
corpus/{public.toml (nouveau), manifest.toml}, locales/{fr,en}/engine.ftl, .config/nextest.toml, BUILD.md §4
requirements/mvp/{syntaxe,donnees,image}.yaml, docs/{05-feuille-de-route-mvp.md, 10-mesures-m4.md (nouveau)}
```

---

### Task 1 : `ma-core` et `ma-bits` — socle de l'enregistreur (fautes, interprétations, indices, arbre d'unité, deux reports de M2a)

**Files:**
- Create: `crates/ma-core/src/syntax.rs`, `crates/ma-bits/src/{rules.rs,tree.rs}`
- Modify: `crates/ma-core/src/lib.rs`, `crates/ma-bits/{Cargo.toml,src/{syntax.rs,reader.rs,rbsp.rs,lib.rs}}`, `locales/{fr,en}/engine.ftl`

**Interfaces:**
- Produces (`ma-core`) :

```rust
/// Identifiant Fluent et au plus deux paramètres entiers, dans l'ordre de `MsgDef::params`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Label { pub id: &'static str, pub args: [i64; 2] }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interp { /** Nom normatif, non traduit (D7). */ Name(&'static str), Msg(Label) }
```

- Produces (`ma-bits`, qui dépend désormais de `ma-core`) :

```rust
pub enum BitError { Truncated { at_bit: u64, wanted: u32 }, ExpGolombTooLong { at_bit: u64 },
                    /** Lecture impossible au-delà : une valeur fautive commande la suite. */ Unreadable { at_bit: u64 } }
pub enum Value { U(u64), S(i64), Flag(bool), /** Champ non détaillé (slice_data, charge d'une SEI listée). */ Opaque }
/// Règle de contrôle : son message a toujours les paramètres ["clause", "value"].
pub struct Rule { pub def: MsgDef, pub clause: &'static str, pub severity: Severity }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fault { pub rule: &'static Rule, /** Début du champ fautif, en bits depuis le début de l'unité. */ pub bit: u64, pub value: i64 }
pub const MAX_FAULTS: usize = 16;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Faults { /* tableau fixe, sans allocation */ }
impl Faults { pub fn as_slice(&self) -> &[Fault]; pub fn is_empty(&self) -> bool; pub fn dropped(&self) -> u32; }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Idx { /* au plus 3 indices */ }
impl Idx { pub fn as_slice(&self) -> &[u32]; }
pub trait Recorder {
    fn enter(&mut self, name: &'static str, bit: u64);
    fn exit(&mut self, bit: u64, error: Option<&'static Rule>);
    fn field(&mut self, name: &'static str, bit: u64, len: u32, value: Value);
    /// Indices du prochain champ ou groupe (`offset_for_ref_frame[i]`).
    fn index(&mut self, idx: &[u32]) {}
    /// Interprétation du dernier champ.
    fn interp(&mut self, i: Interp) {}
    /// Marque le dernier champ, ou le groupe ouvert s'il n'a encore aucun champ.
    fn fault(&mut self, rule: &'static Rule) {}
}
pub struct SyntaxNode { pub name: &'static str, pub idx: Idx, pub bit_offset: u64, pub bit_len: u64, pub value: Option<Value>,
                        pub interp: Option<Interp>, pub error: Option<&'static Rule>, pub children: Range<u32> }
pub struct Syntax<'a, 'r, R: Recorder> { pub bits: BitReader<'a>, pub rec: &'r mut R, pub faults: Faults /* + privé */ }
impl<'a, 'r, R: Recorder> Syntax<'a, 'r, R> {
    pub fn new(data: &'a [u8], rec: &'r mut R) -> Self;
    /// `data` est le début d'une unité plus longue : la fin des données n'est pas une faute.
    pub fn partial(data: &'a [u8], rec: &'r mut R) -> Self;
    pub fn at(&mut self, idx: &[u32]) -> &mut Self;                 // s.at(&[i]).se("offset_for_ref_frame")
    pub fn interp(&mut self, i: Interp);
    pub fn fault(&mut self, rule: &'static Rule, value: i64);       // signale sur le dernier champ lu et continue
    pub fn stop<T>(&mut self, rule: &'static Rule, value: i64) -> Result<T, BitError>;   // signale et rend Unreadable
    pub fn opaque(&mut self, name: &'static str, bits: u64) -> Result<(), BitError>;
    /// rbsp_trailing_bits : `rbsp_stop_one_bit`, `rbsp_alignment_zero_bit` ; faute TRAILING si le bit d'arrêt manque,
    /// si l'alignement n'est pas nul ou s'il reste des octets après.
    pub fn trailing_bits(&mut self) -> Result<(), BitError>;
}
pub mod rules { pub static TRUNCATED: Rule; pub static EXP_GOLOMB: Rule; pub static UNREADABLE: Rule; pub static TRAILING: Rule;
                pub static UNIT_TOO_LONG: Rule; pub static NOT_INTERPRETABLE: Rule; pub const MESSAGES: &[MsgDef]; }
pub fn rbsp_into(nal: &[u8], out: &mut Rbsp);                       // comme `rbsp`, tampons réutilisés
impl Rbsp { pub fn nal_bit(&self, rbsp_bit: u64) -> u64;            // dichotomie
            /// Inverse ; un bit d'un octet d'émulation rend le 1er bit de l'octet RBSP suivant.
            pub fn rbsp_bit(&self, nal_bit: u64) -> u64; }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End { Complete, /** Borne d'octets atteinte (`partial`). */ Cut, Truncated, Unreadable }
pub struct UnitTree { pub nodes: Vec<SyntaxNode>, pub faults: Vec<Fault>, pub end: End,
                      /** Octets de l'unité dans le flux, octets d'émulation compris. */ pub stream_len: u32 /* + carte privée */ }
impl UnitTree {
    /// `map` : `None` pour une unité sans octets d'émulation (MPEG-2).
    pub fn from_parts(rec: TreeRecorder, faults: &Faults, end: End, map: Option<&Rbsp>, stream_len: usize) -> UnitTree;
    pub fn stream_bit(&self, unit_bit: u64) -> u64;                 // bit de l'unité désemballée → bit dans le flux
    pub fn unit_bit(&self, stream_bit: u64) -> u64;
    /// Première feuille qui commence dans l'octet `stream_byte` du flux (SYN.VIEW.03).
    pub fn first_field_in_byte(&self, stream_byte: u64) -> Option<usize>;
    pub fn leaf_bits(&self) -> u64;                                 // somme des longueurs des feuilles
}
```

- Identifiants Fluent (tous à variables `clause`, `value`) : `syn-unit-truncated` (erreur ; `value` = bits demandés), `syn-exp-golomb-too-long` (erreur), `syn-unreadable-beyond` (erreur), `syn-trailing-bits` (erreur), `syn-unit-too-long` (avertissement ; `value` = taille), `syn-not-interpretable` (avertissement ; `value` = identifiant du jeu). Interprétations communes : `syn-level` (`major`, `minor`), `syn-ratio` (`num`, `den`), `syn-reserved`, `syn-unspecified`.
- `group` étiquette le nœud à la sortie : `Truncated` ⇒ `&rules::TRUNCATED`, `ExpGolombTooLong` ⇒ `&rules::EXP_GOLOMB`, `Unreadable` ⇒ `&rules::UNREADABLE` (remplacent les codes `"truncated"` et `"exp-golomb-too-long"`). Le groupe **le plus interne** pousse la faute (`TRUNCATED` ou `EXP_GOLOMB`) ; `stop` a déjà poussé la sienne. En lecture `partial`, `Truncated` ne pousse rien et n'étiquette rien.
- `Rbsp::nal_bit` : `removed[k] − k` (indice RBSP du premier octet après le k-ième retrait) est croissant ; la dichotomie cherche le nombre de retraits `n` tels que `removed[k] − k ≤ rbsp_bit / 8`, et rend `rbsp_bit + 8 × n`.

- [ ] **Step 1 : Tests qui échouent** (`ma-bits`) :
  - `nal_bit_matches_linear_scan` (proptest : NAL quelconque de 0 à 4 096 octets) : pour chaque bit RBSP, `nal_bit` égale la version linéaire gardée dans le test, et `rbsp_bit(nal_bit(b)) == b` ; les cas de `rbsp_removes_emulation_prevention_and_maps_offsets` restent (24 → 32, 16 → 24) ;
  - `rbsp_into_equals_rbsp_and_reuses_buffers` : même résultat que `rbsp` ; après un second appel sur un NAL plus court, la capacité de `data` n'a pas diminué ;
  - `nested_group_error_labels_both_levels` (report M2a) : données `[0xFF]`, `group("a", group("b", u("x", 4) puis u("y", 8)))` ⇒ `Err(Truncated { at_bit: 4, wanted: 8 })` ; nœuds `a`, `b`, `x` ; `a.error == b.error == Some(&rules::TRUNCATED)` ; `a.bit_len == b.bit_len == 4` ; `a.children == 1..3` ; `faults.as_slice()` = une faute `{ rule: TRUNCATED, bit: 4, value: 8 }` ;
  - `fault_marks_the_last_field_and_reading_continues` : `u("a", 8)`, `fault(&R, 7)`, `u("b", 8)` ⇒ `nodes[0].error == Some(&R)`, `nodes[1].error == None`, faute `{ R, bit: 0, value: 7 }` ;
  - `stop_labels_groups_unreadable_and_pushes_one_fault` : `group("g", ue("n") puis stop(&R, 99))` ⇒ `Err(Unreadable { .. })`, la feuille `n` porte `R`, `g.error == Some(&rules::UNREADABLE)`, une seule faute (`R`) ;
  - `fast_and_tree_give_same_values_and_faults` (le test existant, étendu aux fautes) ;
  - `partial_input_does_not_fault_on_truncation` : `Syntax::partial(&[0x64])`, `u(8)` puis `u(8)` ⇒ `Err(Truncated)`, `faults.is_empty()`, groupe sans erreur ;
  - `faults_overflow_is_counted` : 20 fautes ⇒ 16 gardées, `dropped() == 4` ;
  - `index_interp_and_opaque_are_recorded` : `at(&[2, 1]).se("d")` ⇒ `idx.as_slice() == [2, 1]` ; `interp(Interp::Name("High"))` sur le dernier champ ; `opaque("slice_data", 37)` ⇒ `Value::Opaque`, `bit_len == 37` ;
  - `trailing_bits_rules` : `[0x80]` ⇒ aucune faute ; `[0x40]` et `[0x80, 0x00]` ⇒ faute `TRAILING` ; en mode `Fast` comme en `TreeRecorder` ;
  - `unit_tree_maps_bits_across_emulation_bytes` : flux `[0x67, 0, 0, 3, 1, 0xAA]` ⇒ `stream_len == 6`, `stream_bit(24) == 32`, `unit_bit(32) == 24`, `unit_bit(24) == 24` (octet d'émulation), `first_field_in_byte(4)` = la feuille à l'offset 24 ;
  - `catalog_is_complete` (`rules::MESSAGES` et les interprétations communes).
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-core -p ma-bits --all-features` ; Expected : FAIL (compilation).
- [ ] **Step 3 : Implémenter**, adapter les tests existants de `syntax.rs` (les étiquettes de groupe sont désormais des règles), puis `ma-es` aux nouvelles variantes (`BitError::Unreadable`).
- [ ] **Step 4 : PASS** — Run: `cargo nextest run --workspace` ; Expected : PASS.
- [ ] **Step 5 : Commit** : `feat(ma-bits): fautes par champ (règles, arrêt de lecture), interprétations, indices, champ opaque, arbre d'unité avec correspondance bits/octets ; nal_bit par dichotomie et erreur dans un groupe imbriqué (reports de M2a)`.

---

### Task 2 : `ma-testkit` — oracle `trace_headers` et comparaison d'arbres

**Files:**
- Create: `crates/ma-testkit/src/trace.rs`
- Modify: `crates/ma-testkit/{Cargo.toml (ma-bits),src/{oracle.rs,lib.rs}}`

**Interfaces:**
- Consumes : `UnitTree`, `SyntaxNode`, `Idx` (Tâche 1).
- Produces :

```rust
pub struct TraceField { pub pos: u64, pub name: String /* indices compris : "offset_for_ref_frame[0]" */, pub bits: u32, pub value: i64 }
pub struct TraceUnit { pub title: String /* "Sequence Parameter Set" */, pub extradata: bool, pub fields: Vec<TraceField> }
/// `ffmpeg -v debug -i <path> -map 0:v:0 -c copy -bsf:v trace_headers -f null -`, sortie d'erreur analysée.
pub fn trace_headers(path: &Path) -> Vec<TraceUnit>;
pub fn parse_trace(stderr: &str) -> Vec<TraceUnit>;                 // pur
/// Unités d'un flux Annex B ou MPEG-2 : (offset du 1er octet après `00 00 01`, octets sans les zéros de fin).
pub fn annexb_units(es: &[u8], four_byte_codes: bool) -> Vec<(usize, &[u8])>;
/// Écart admis : `name` exact, ou préfixe terminé par `*` ; `unit` = titre de l'unité chez trace_headers, ou "*".
pub struct TraceGap { pub unit: &'static str, pub name: &'static str, pub reason: &'static str }
/// Écarts hors `gaps`, en clair ; vide si tout concorde.
pub fn compare_trace(ours: &[UnitTree], theirs: &[TraceUnit], titles: &[(&str, &str)], gaps: &[TraceGap]) -> Vec<String>;
```

- **Format lu** (FFmpeg 6.1) : une ligne `[trace_headers @ 0x…] <titre>` ouvre une unité ; une ligne `[trace_headers @ 0x…] <pos> <nom> <bits en binaire> = <valeur>` est un champ, `bits` étant la longueur de la chaîne binaire ; les unités entre une ligne `Extradata` et la première ligne `Packet` sont marquées `extradata` et ignorées par la comparaison. **À vérifier par l'implémenteur sur la sortie réelle** avant d'écrire `parse_trace` (titres exacts, en-tête de paquet).
- **Comparaison** : unités appariées dans l'ordre ; `titles` associe le titre de `trace_headers` au nom du groupe racine de notre arbre ; une unité sans vis-à-vis est un écart. Pour chaque paire, chaque champ de `trace_headers` a chez nous une feuille de même nom (indices compris), même `pos` (`bit_offset`), même longueur et même valeur, et inversement. Les feuilles `Value::Opaque` et les champs couverts par un `TraceGap` sont sautés.

- [ ] **Step 1 : Tests qui échouent** :
  - `parse_trace_reads_units_and_fields` : sur un extrait figé de sortie réelle (`h264_1080i_mbaff`, relevé à la main), le SPS a `profile_idc` en `pos 8`, `bits 8`, et `mb_adaptive_frame_field_flag = 1` ;
  - `compare_trace_reports_value_offset_length_and_missing` : quatre arbres trafiqués (valeur 41 au lieu de 40 ; offset 25 au lieu de 24 ; longueur 7 ; feuille absente) ⇒ chacun rend exactement un écart qui nomme `level_idc` ;
  - `compare_trace_reports_extra_field_on_our_side` ; `gaps_silence_only_their_pattern` (`"delta_scale*"` saute `delta_scale[3]` et rien d'autre) ;
  - `annexb_units_splits_three_and_four_byte_codes` ;
  - `trace_headers_runs_on_the_corpus` : `trace_headers(corpus_file("es_h264"))` rend au moins une unité dont le champ `profile_idc` vaut 100, et 250 champs `first_mb_in_slice` de valeur 0.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-testkit` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter.**
- [ ] **Step 4 : PASS** — même commande.
- [ ] **Step 5 : Commit** : `test(ma-testkit): oracle trace_headers (unités, champs, positions) et comparaison d'arbres avec écarts consignés`.

---

### Task 3 : `ma-h264` — crate, en-tête de NAL, SPS (VUI, HRD, listes de mise à l'échelle), PPS (FMO), AUD, fins

**Files:**
- Create: `crates/ma-h264/{Cargo.toml,src/{lib.rs,rules.rs,labels.rs,nal.rs,sps.rs,vui.rs,pps.rs},tests/trace_oracle.rs}`
- Modify: `locales/{fr,en}/engine.ftl`

**Interfaces:**
- Consumes : `Syntax`, `Recorder`, `Rule`, `Faults`, `End`, `rules` (Tâche 1) ; `trace_headers`, `compare_trace`, `annexb_units` (Tâche 2).
- Produces :

```rust
pub const SUB_FAMILY: &str = "h264";
pub struct Sps { pub id: u8, pub profile_idc: u8, pub constraint_flags: u8, pub level_idc: u8, pub chroma_format_idc: u8,
    pub separate_colour_plane: bool, pub bit_depth_luma: u8, pub bit_depth_chroma: u8, pub log2_max_frame_num: u8, pub poc: PocParams,
    pub max_num_ref_frames: u8, pub width_mbs: u32, pub height_map_units: u32, pub frame_mbs_only: bool, pub mbaff: bool,
    pub crop: [u32; 4] /* gauche, droite, haut, bas, en unités de rognage */, pub vui: Option<Vui>,
    /** Tout ce qui précède le VUI a été lu. */ pub core_ok: bool, pub complete: bool }
pub enum PocParams { Type0 { log2_max_lsb: u8 },
    Type1 { delta_always_zero: bool, offset_for_non_ref_pic: i32, offset_for_top_to_bottom_field: i32, offset_for_ref_frame: Vec<i32> },
    Type2 }
pub struct Vui { pub sar: Option<(u32, u32)>, pub timing: Option<Timing>, pub nal_hrd: Option<Hrd>, pub vcl_hrd: Option<Hrd>,
                 pub pic_struct_present: bool }
pub struct Timing { pub num_units_in_tick: u32, pub time_scale: u32, pub fixed_frame_rate: bool }
pub struct Hrd { pub cpb_cnt: u8, pub initial_cpb_removal_delay_length: u8, pub cpb_removal_delay_length: u8,
                 pub dpb_output_delay_length: u8, pub time_offset_length: u8 }
pub struct Pps { pub id: u8, pub sps_id: u8, pub cabac: bool, pub bottom_field_pic_order_in_frame_present: bool,
    pub slice_groups: u8, pub slice_group_map_type: u8, pub slice_group_change_rate: u32, pub pic_size_in_map_units: u32,
    pub num_ref_idx_default: [u8; 2], pub weighted_pred: bool, pub weighted_bipred_idc: u8,
    pub deblocking_filter_control_present: bool, pub redundant_pic_cnt_present: bool, pub complete: bool }
#[derive(Default)] pub struct Context { /* [Option<Box<Sps>>; 32], [Option<Box<Pps>>; 256], sei_sps */ }
impl Context {
    pub fn new() -> Context;
    pub fn sps(&self, id: u8) -> Option<&Sps>;
    pub fn pps(&self, id: u8) -> Option<&Pps>;
    /// SPS avec lequel lire les SEI qui en dépendent (D10) ; `None` : elles sont listées sans détail.
    pub fn set_sei_sps(&mut self, id: Option<u8>);
    /// Lit une unité **désemballée**, en-tête de NAL compris ; range le SPS ou le PPS lu dans le contexte.
    pub fn parse<R: Recorder>(&mut self, nal: &[u8], whole: bool, rec: &mut R) -> Parsed;
}
pub struct Parsed { pub nal_unit_type: u8, pub nal_ref_idc: u8, pub unit: Unit, pub faults: Faults, pub end: End }
pub enum Unit { Sps { id: u8 }, Pps { id: u8, sps_id: u8 }, Slice(SliceHeader) /* Tâche 4 */, Sei(SeiInfo) /* Tâche 4 */,
                Aud { primary_pic_type: u8 }, EndOfSeq, EndOfStream, Filler, Other, Unreadable }
pub mod rules { pub const ALL: &[&Rule]; /* une statique par règle */ }
pub const MESSAGES: &[MsgDef];                                      // règles et interprétations de la crate
```

- **Arbre** : groupe racine `nal_unit` ; champs `forbidden_zero_bit`, `nal_ref_idc`, `nal_unit_type` (interprétation `Name` : « SPS », « PPS », « IDR slice »…), puis le groupe de la charge au nom de la norme (`seq_parameter_set_data`, `vui_parameters`, `hrd_parameters`, `scaling_list`, `pic_parameter_set_rbsp`, `access_unit_delimiter_rbsp`…) et `rbsp_trailing_bits`. Unités non lues (`Unit::Other`) : en-tête puis champ opaque `rbsp_data`.
- **Interprétations** : `profile_idc` avec `constraint_set*_flag` ⇒ `Name` (« Baseline », « Constrained Baseline », « Main », « Extended », « High », « Progressive High », « Constrained High », « High 10 », « High 10 Intra », « High 4:2:2 », « High 4:2:2 Intra », « High 4:4:4 Predictive », « High 4:4:4 Intra », « CAVLC 4:4:4 Intra ») ; `level_idc` ⇒ `Msg(syn-level)` avec (major, minor) = (`level_idc / 10`, `level_idc % 10`), et `Name("1b")` pour 11 avec `constraint_set3_flag` (ou 9) ; `chroma_format_idc` ⇒ `Name("4:0:0" | "4:2:0" | "4:2:2" | "4:4:4")` ; `aspect_ratio_idc` ⇒ `Msg(syn-ratio)` (table E-1), `syn-reserved`, `syn-unspecified`.
- **Un jeu lu remplace toujours le précédent de même identifiant**, même en erreur (« Choix de conception ») ; un identifiant hors plage n'est pas rangé.
- **Règles** (toutes `Family::Syntax`, erreur sauf mention ; « arrêt » = `stop`) :

| Identifiant | Élément et condition | Clause |
|---|---|---|
| `syn-h264-forbidden-zero-bit` | `forbidden_zero_bit` = 1 | H.264 §7.4.1 |
| `syn-h264-sps-reserved-zero` | `reserved_zero_2bits` ≠ 0 (avertissement) | §7.4.2.1.1 |
| `syn-h264-sps-id` | `seq_parameter_set_id` > 31 (arrêt) | §7.4.2.1.1 |
| `syn-h264-sps-chroma-format` | `chroma_format_idc` > 3 (arrêt) | §7.4.2.1.1 |
| `syn-h264-sps-bit-depth` | `bit_depth_luma_minus8` ou `bit_depth_chroma_minus8` > 6 | §7.4.2.1.1 |
| `syn-h264-sps-frame-num-bits` | `log2_max_frame_num_minus4` > 12 (arrêt) | §7.4.2.1.1 |
| `syn-h264-sps-poc-type` | `pic_order_cnt_type` > 2 (arrêt ; report M2a) | §7.4.2.1.1 |
| `syn-h264-sps-poc-lsb-bits` | `log2_max_pic_order_cnt_lsb_minus4` > 12 (arrêt) | §7.4.2.1.1 |
| `syn-h264-sps-poc-cycle` | `num_ref_frames_in_pic_order_cnt_cycle` > 255 (arrêt) | §7.4.2.1.1 |
| `syn-h264-sps-ref-frames` | `max_num_ref_frames` > 16 | §7.4.2.1.1, A.3.1 |
| `syn-h264-sps-crop` | rognage plus grand que l'image | §7.4.2.1.1 |
| `syn-h264-vui-aspect-ratio` | `aspect_ratio_idc` réservé (17 à 254 ; avertissement) | §E.2.1, table E-1 |
| `syn-h264-vui-timing` | `num_units_in_tick` ou `time_scale` = 0 | §E.2.1 |
| `syn-h264-hrd-cpb-cnt` | `cpb_cnt_minus1` > 31 (arrêt) | §E.2.2 |
| `syn-h264-pps-id` | `pic_parameter_set_id` > 255 (arrêt) | §7.4.2.2 |
| `syn-h264-pps-sps-missing` | SPS cité absent ou d'identifiant > 31 (`value` = identifiant) | §7.4.2.2 |
| `syn-h264-pps-slice-groups` | `num_slice_groups_minus1` > 7, ou `slice_group_map_type` > 6 (arrêt) | §7.4.2.2 |
| `syn-h264-pps-ref-idx` | `num_ref_idx_l0/l1_default_active_minus1` > 31 | §7.4.2.2 |
| `syn-h264-pps-qp` | `pic_init_qp_minus26`, `pic_init_qs_minus26` ou `chroma_qp_index_offset` hors plage | §7.4.2.2 |

  Les numéros de clause sont ceux de l'édition 2021 (V14) de H.264 : **à vérifier contre l'édition dont dispose l'implémenteur**. L'AUD n'a pas de règle propre (`primary_pic_type` n'a aucune valeur réservée).

- [ ] **Step 1 : Tests qui échouent** (SPS et PPS fabriqués avec `BitWriter` et `escape`, feature `writer` de `ma-bits` en dev) :
  - `#[covers("SYN.TREE.02")] sps_reference_fields` : SPS High de niveau 4.0 (`67 64 00 28 …`) ⇒ feuille `profile_idc` : valeur `U(100)`, `bit_len == 8`, `bit_offset == 8`, `interp == Some(Interp::Name("High"))` ; feuille `level_idc` : `U(40)`, `bit_len == 8`, `bit_offset == 24`, `interp == Some(Interp::Msg(Label { id: "syn-level", args: [4, 0] }))` ;
  - `#[covers("SYN.TREE.02")] leaf_lengths_sum_to_the_unescaped_unit` (proptest sur des SPS et PPS valides fabriqués, octets d'émulation compris) : `tree.leaf_bits() == 8 × longueur de l'unité désemballée`, et `stream_len` = longueur dans le flux ;
  - `sps_with_vui_hrd_and_scaling_lists_is_read_whole` : `complete`, `vui.timing == Some(Timing { 1, 50, true })`, `nal_hrd.cpb_cnt == 1` ;
  - `poc_type_above_two_stops_the_sps` (report M2a) : `pic_order_cnt_type = 3` ⇒ faute `syn-h264-sps-poc-type` de valeur 3 sur la feuille, `end == End::Unreadable`, `core_ok == false`, aucun champ lu après ; le SPS est rangé (`ctx.sps(0)` existe) ;
  - une fonction de test par règle du tableau (`rule_<nom>`), qui vérifie l'identifiant, la valeur, la feuille marquée et si la lecture continue ;
  - `truncated_sps_gives_partial_tree` : SPS coupé au milieu de `pic_width_in_mbs_minus1` ⇒ `End::Truncated`, faute `syn-unit-truncated`, groupes `seq_parameter_set_data` et `nal_unit` étiquetés, feuilles lues présentes ;
  - `partial_read_is_cut_without_fault` : même SPS, `whole = false` ⇒ `End::Cut`, aucune faute ;
  - `pps_scaling_lists_depend_on_the_sps_chroma_format` : même PPS lu avec un SPS 4:2:0 puis 4:4:4 ⇒ 8 puis 12 `pic_scaling_list_present_flag` ;
  - `fast_and_tree_agree` (proptest : unités valides, puis les mêmes avec 1 à 8 bits inversés ou coupées) : `Parsed` identique dans les deux modes (unité, fautes, `end`), contexte identique après ;
  - `#[covers("SYN.ROBUST.01")] parse_never_panics` (proptest : octets quelconques, `whole` quelconque) ;
  - `tests/trace_oracle.rs`, `sps_pps_match_trace_headers_on_corpus` : pour `es_h264`, `h264_720p_high10`, `h264_1080i_mbaff` et `h264_1080p_crop_top` (ES tiré par `ffmpeg_es`), les arbres des SPS, PPS et AUD égalent `trace_headers` ; les écarts admis sont une constante `GAPS: &[TraceGap]` du fichier, chacun avec sa raison ;
  - `catalog_is_complete`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-h264` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter.**
- [ ] **Step 4 : Mutation** — dans `sps.rs`, lire `level_idc` sur 7 bits ⇒ `sps_reference_fields` et `sps_pps_match_trace_headers_on_corpus` échouent tous deux ; rétablir.
- [ ] **Step 5 : PASS** — Run: `cargo nextest run -p ma-h264` ; Expected : PASS.
- [ ] **Step 6 : Commit** : `feat(ma-h264): SPS (VUI, HRD, listes de mise à l'échelle), PPS (groupes de tranches), AUD et fins, contrôles de base, égalité avec trace_headers`.

---

### Task 4 : `ma-h264` — en-tête de tranche complet et SEI ; éléments communs dans `ma-bits`

**Files:**
- Create: `crates/ma-h264/src/{slice.rs,sei.rs}`, `crates/ma-bits/src/{sei.rs,userdata.rs}`
- Modify: `crates/ma-h264/src/{lib.rs,rules.rs,labels.rs}`, `crates/ma-h264/tests/trace_oracle.rs`, `crates/ma-core/src/syntax.rs` (`Timecode`), `crates/ma-bits/src/lib.rs`, `locales/{fr,en}/engine.ftl`

**Interfaces:**
- Consumes : `Context`, `Sps`, `Pps` (Tâche 3).
- Produces (`ma-core`) : `pub struct Timecode { pub hours: u8, pub minutes: u8, pub seconds: u8, pub frames: u16, pub drop_frame: bool }`.
- Produces (`ma-bits`) :

```rust
// sei.rs — cadre commun H.264 §7.3.2.3.1, HEVC §7.3.5
/// Lit `payload_type` et `payload_size` (octets 0xFF cumulés) ; rend (type, taille en octets).
pub fn sei_message_header<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Result<(u32, u32), BitError>;
/// `user_data_unregistered` : `uuid_iso_iec_11578` (16 octets indexés), puis `user_data_payload_byte` opaque.
pub fn user_data_unregistered<R: Recorder>(s: &mut Syntax<'_, '_, R>, size: u32) -> Result<[u8; 16], BitError>;
// userdata.rs
pub enum UserData { Afd { active_format: Option<u8> }, /** « GA94 » 0x03 avec cc_data utile. */ Captions, Other }
/// `user_data_registered_itu_t_t35` : pays, fournisseur, `user_identifier` ; « DTG1 » et « GA94 » détaillés, le reste opaque.
pub fn t35<R: Recorder>(s: &mut Syntax<'_, '_, R>, size: u32) -> Result<UserData, BitError>;
/// Données utilisateur MPEG-2 après `user_data_start_code` : mêmes identifiants, sans l'en-tête T.35.
pub fn mpeg2_user_data<R: Recorder>(s: &mut Syntax<'_, '_, R>, size: u32) -> Result<UserData, BitError>;
```

- Produces (`ma-h264`) :

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage { /** first_mb_in_slice, slice_type, pic_parameter_set_id. */ Start,
                 /** Jusqu'aux champs de POC compris. */ Picture, Full }
pub struct SliceHeader { pub first_mb: u32, pub slice_type: u8, pub pps_id: u32, pub colour_plane_id: u8, pub frame_num: u32,
    pub field_pic: bool, pub bottom_field: bool, pub idr_pic_id: Option<u32>, pub poc_lsb: u32, pub delta_poc_bottom: i32,
    pub delta_poc: [i32; 2], pub redundant_pic_cnt: u32, pub has_mmco5: bool, pub slice_group_change_cycle: u32, pub stage: Stage }
pub fn picture_type(slice_type: u8) -> Option<PictureType>;        // 0, 3, 5, 8 ⇒ P ; 1, 6 ⇒ B ; 2, 4, 7, 9 ⇒ I
pub struct SeiInfo { pub messages: u16, /** 1er message de type 6 ; `None` s'il est absent ou illisible. */ pub recovery_frame_cnt: Option<u32>,
                     pub captions: bool, pub afd: Option<u8>, pub timecode: Option<Timecode> }
```

- **AFD** (`afd_data`, ETSI TS 101 154 annexe B, après « DTG1 ») : 1 bit à 0, `active_format_flag`, 6 bits réservés `000001` ; si le drapeau vaut 1 : 4 bits réservés `1111`, `active_format` (4 bits).
- **Tranche** : `slice_header` complet (§7.3.3) avec `ref_pic_list_modification`, `pred_weight_table`, `dec_ref_pic_marking`, puis `slice_data` opaque jusqu'à la fin de l'unité. Tranche des NAL 1 et 5 ; les NAL 2 à 4 (partitions) et 20 (extension) sont `Unit::Other`.
- **SEI** : chaque message est un groupe `sei_message` (`payload_type` interprété par `Name`, `payload_size`). Détaillés : 6 `recovery_point`, 5 `user_data_unregistered`, 4 `user_data_registered_itu_t_t35`, et, si `set_sei_sps` désigne un SPS avec VUI, 0 `buffering_period` et 1 `pic_timing` (dont `clock_timestamp` ⇒ `timecode`). Les autres : champ opaque `sei_payload`.
- **Règles** ajoutées :

| Identifiant | Élément et condition | Clause |
|---|---|---|
| `syn-h264-slice-pps-missing` | PPS cité absent, ou son SPS absent (`value` = `pic_parameter_set_id`) ; avec PPS ou SPS sans `core_ok` : `syn-not-interpretable` | §7.4.3 |
| `syn-h264-slice-type` | `slice_type` > 9 (arrêt) | §7.4.3, table 7-6 |
| `syn-h264-slice-first-mb` | `first_mb_in_slice` ≥ `PicSizeInMbs` (× 2 en MBAFF) | §7.4.3 |
| `syn-h264-slice-idr-pic-id` | `idr_pic_id` > 65 535 | §7.4.3 |
| `syn-h264-slice-ref-idx` | `num_ref_idx_l0/l1_active_minus1` > 31 (arrêt) | §7.4.3 |
| `syn-h264-slice-cabac-init` | `cabac_init_idc` > 2 | §7.4.3 |
| `syn-h264-slice-qp` | `26 + pic_init_qp_minus26 + slice_qp_delta` hors de −`QpBdOffsetY`..51 | §7.4.3 |
| `syn-h264-slice-rplm` | `modification_of_pic_nums_idc` > 3 (arrêt) | §7.4.3.1 |
| `syn-h264-slice-mmco` | `memory_management_control_operation` > 6 (arrêt) | §7.4.3.3 |
| `syn-h264-slice-weight-denom` | `luma_log2_weight_denom` ou `chroma_log2_weight_denom` > 7 | §7.4.3.2 |
| `syn-h264-slice-deblocking` | `disable_deblocking_filter_idc` > 2, ou décalage hors de −6..6 | §7.4.3 |
| `syn-h264-sei-size` | `payload_size` dépasse la fin de l'unité (arrêt) | §7.4.2.3.1 |

- [ ] **Step 1 : Tests qui échouent** :
  - `slice_header_of_each_kind` : tranches I, P et B fabriquées (CAVLC et CABAC, image, champ haut, champ bas) ⇒ champs de `SliceHeader`, `stage == Full`, dernière feuille `slice_data` opaque, `leaf_bits()` = taille de l'unité ;
  - `slice_with_reordering_weights_and_marking` : listes modifiées, table de pondération explicite, MMCO 1 puis 5 ⇒ `has_mmco5`, indices des feuilles (`luma_weight_l0[2]`) ;
  - `slice_without_pps_stops_at_start` : `stage == Start`, faute `syn-h264-slice-pps-missing` de valeur 5, `picture_type(slice_type)` lisible ;
  - `slice_with_partial_sps_is_not_interpretable` : SPS sans `core_ok` ⇒ `stage == Start`, faute `syn-not-interpretable` ;
  - une fonction de test par règle du tableau ;
  - `slice_partial_read_is_cut` : `whole = false`, 16 premiers octets d'une tranche à longue table de pondération ⇒ `End::Cut`, aucune faute, `stage ≥ Picture` ;
  - `sei_recovery_point_and_captions` : valeurs des tests actuels de `ma-es` (`recovery_frame_cnt`, « GA94 ») ; `sei_first_recovery_point_decides_even_unreadable` ;
  - `sei_afd_dtg1` : charge `B5 00 31 "DTG1" 41 F8` ⇒ `afd == Some(8)` ; feuille `active_format` de valeur 8 ;
  - `sei_pic_timing_timecode_needs_the_sps_hint` : sans `set_sei_sps` ⇒ charge opaque, `timecode == None` ; avec ⇒ `Timecode { hours: 10, minutes: 20, seconds: 30, frames: 12, drop_frame: false }` ;
  - `sei_unregistered_uuid` : 16 feuilles `uuid_iso_iec_11578[i]` ;
  - `fast_and_tree_agree` et `parse_never_panics` étendus aux tranches et aux SEI ;
  - `slices_match_trace_headers_on_corpus` : sur les quatre fichiers de la Tâche 3, toutes les unités (tranches et SEI comprises) égalent `trace_headers`, écarts dans `GAPS`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-bits -p ma-h264 --all-features` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter.**
- [ ] **Step 4 : PASS** — même commande.
- [ ] **Step 5 : Commit** : `feat(ma-h264): en-tête de tranche complet, SEI (point de reprise, données utilisateur, AFD, timecode), cadre SEI et données utilisateur communs dans ma-bits`.

---

### Task 5 : `ma-h265` — crate, en-tête de NAL, VPS, SPS, PPS

**Files:**
- Create: `crates/ma-h265/{Cargo.toml,src/{lib.rs,rules.rs,labels.rs,nal.rs,ptl.rs,vps.rs,sps.rs,vui.rs,pps.rs},tests/trace_oracle.rs}`
- Modify: `locales/{fr,en}/engine.ftl`

**Interfaces:**
- Consumes : Tâches 1 et 2.
- Produces :

```rust
pub const SUB_FAMILY: &str = "hevc";
pub struct Ptl { pub profile_space: u8, pub tier: bool, pub profile_idc: u8, pub compatibility: u32, pub progressive_source: bool,
                 pub interlaced_source: bool, pub frame_only: bool, pub level_idc: u8 }
pub struct Timing { pub num_units_in_tick: u32, pub time_scale: u32 }
pub struct Vps { pub id: u8, pub max_sub_layers: u8, pub timing: Option<Timing>, pub complete: bool }
pub struct StRps { pub num_negative: u8, pub num_positive: u8, pub delta_poc: [i32; 16], pub used: u16 }
pub struct Sps { pub id: u8, pub vps_id: u8, pub max_sub_layers: u8, pub ptl: Ptl, pub chroma_format_idc: u8, pub separate_colour_plane: bool,
    pub width: u32, pub height: u32, pub conf_win: [u32; 4] /* gauche, droite, haut, bas, en unités de rognage */,
    pub bit_depth_luma: u8, pub bit_depth_chroma: u8, pub log2_max_poc_lsb: u8, pub log2_min_cb: u8, pub log2_ctb: u8,
    pub sao: bool, pub st_rps: Vec<StRps>, pub long_term_ref_pics_present: bool, pub num_long_term_ref_pics_sps: u8,
    pub temporal_mvp: bool, pub vui: Option<Vui>, pub core_ok: bool, pub complete: bool }
pub struct Vui { pub sar: Option<(u32, u32)>, pub field_seq: bool, pub frame_field_info_present: bool, pub timing: Option<Timing>,
                 pub hrd: Option<Hrd> }
pub struct Hrd { pub sub_pic_params: bool, pub initial_cpb_removal_delay_length: u8, pub au_cpb_removal_delay_length: u8,
                 pub dpb_output_delay_length: u8 }
pub struct Tiles { pub uniform: bool, pub columns: u16, pub rows: u16, pub column_width_minus1: Vec<u16>, pub row_height_minus1: Vec<u16> }
pub struct Pps { pub id: u8, pub sps_id: u8, pub dependent_slice_segments_enabled: bool, pub output_flag_present: bool,
    pub num_extra_slice_header_bits: u8, pub cabac_init_present: bool, pub num_ref_idx_default: [u8; 2], pub weighted_pred: bool,
    pub weighted_bipred: bool, pub tiles: Option<Tiles>, pub entropy_coding_sync: bool, pub slice_chroma_qp_offsets_present: bool,
    pub deblocking_filter_override_enabled: bool, pub deblocking_filter_disabled: bool, pub loop_filter_across_slices: bool,
    pub lists_modification_present: bool, pub slice_segment_header_extension_present: bool, pub chroma_qp_offset_list_enabled: bool,
    pub complete: bool }
#[derive(Default)] pub struct Context { /* 16 VPS, 16 SPS, 64 PPS, sei_sps */ }
impl Context { pub fn new() -> Context; pub fn vps(&self, id: u8) -> Option<&Vps>; pub fn sps(&self, id: u8) -> Option<&Sps>;
               pub fn pps(&self, id: u8) -> Option<&Pps>; pub fn set_sei_sps(&mut self, id: Option<u8>);
               pub fn parse<R: Recorder>(&mut self, nal: &[u8], whole: bool, rec: &mut R) -> Parsed; }
pub struct Parsed { pub nal_unit_type: u8, pub layer_id: u8, pub temporal_id: u8, pub unit: Unit, pub faults: Faults, pub end: End }
pub enum Unit { Vps { id: u8 }, Sps { id: u8 }, Pps { id: u8, sps_id: u8 }, Slice(SliceHeader) /* Tâche 6 */, Sei(SeiInfo) /* Tâche 6 */,
                Aud { pic_type: u8 }, EndOfSeq, EndOfBitstream, Filler, Other, Unreadable }
pub mod rules { pub const ALL: &[&Rule]; }
pub const MESSAGES: &[MsgDef];
```

- **Arbre** : racine `nal_unit`, groupe `nal_unit_header` (`forbidden_zero_bit`, `nal_unit_type` interprété par `Name` : « TRAIL_N », « IDR_W_RADL », « CRA_NUT », « VPS_NUT »…, `nuh_layer_id`, `nuh_temporal_id_plus1`), puis `video_parameter_set_rbsp`, `seq_parameter_set_rbsp`, `pic_parameter_set_rbsp`, avec `profile_tier_level`, `sub_layer_ordering_info`, `scaling_list_data`, `st_ref_pic_set` (indexé), `vui_parameters`, `hrd_parameters`, `sub_layer_hrd_parameters`, `sps_range_extension`, `pps_range_extension`. Une unité de `nuh_layer_id` > 0 est `Unit::Other`.
- **`st_ref_pic_set` prédit** (`inter_ref_pic_set_prediction_flag`) : les `delta_poc` et drapeaux du jeu sont dérivés du jeu de référence selon §7.4.8 (formules 7-61 et 7-62), car les en-têtes de tranche et les jeux suivants en dépendent.
- **Interprétations** : `general_profile_idc` ⇒ `Name` (« Main », « Main 10 », « Main Still Picture », « Range Extensions » précisé par les drapeaux de contrainte en « Main 4:2:2 10 », « Main 4:4:4 »… quand ils désignent un profil de la table A.2) ; `general_tier_flag` ⇒ `Name("Main" | "High")` ; `general_level_idc` ⇒ `Msg(syn-level)` avec (`level_idc / 30`, `(level_idc % 30) / 3`) ; `chroma_format_idc`, `aspect_ratio_idc` comme en H.264.
- **Règles** :

| Identifiant | Élément et condition | Clause |
|---|---|---|
| `syn-hevc-forbidden-zero-bit` | `forbidden_zero_bit` = 1 | H.265 §7.4.2.2 |
| `syn-hevc-temporal-id` | `nuh_temporal_id_plus1` = 0 ; ou ≠ 1 pour une IRAP, un VPS, un SPS, EOS ou EOB | §7.4.2.2 |
| `syn-hevc-vps-reserved` | `vps_reserved_0xffff_16bits` ≠ 0xFFFF (avertissement) | §7.4.3.1 |
| `syn-hevc-max-sub-layers` | `vps_max_sub_layers_minus1` ou `sps_max_sub_layers_minus1` > 6 (arrêt) | §7.4.3.1, §7.4.3.2.1 |
| `syn-hevc-sps-id` | `sps_seq_parameter_set_id` > 15 (arrêt) | §7.4.3.2.1 |
| `syn-hevc-sps-vps-missing` | VPS cité absent (avertissement ; `value` = identifiant) | §7.4.3.2.1 |
| `syn-hevc-sps-chroma-format` | `chroma_format_idc` > 3 (arrêt) | §7.4.3.2.1 |
| `syn-hevc-sps-size` | largeur ou hauteur nulle, ou non multiple de `MinCbSizeY` | §7.4.3.2.1 |
| `syn-hevc-sps-conf-win` | fenêtre de conformité plus grande que l'image | §7.4.3.2.1 |
| `syn-hevc-sps-bit-depth` | `bit_depth_luma_minus8` ou `bit_depth_chroma_minus8` > 8 | §7.4.3.2.1 |
| `syn-hevc-sps-poc-lsb-bits` | `log2_max_pic_order_cnt_lsb_minus4` > 12 (arrêt) | §7.4.3.2.1 |
| `syn-hevc-sps-ctb-size` | `CtbLog2SizeY` hors de 4..6, ou `MinCbLog2SizeY` > `CtbLog2SizeY` | §7.4.3.2.1 |
| `syn-hevc-sps-st-rps-count` | `num_short_term_ref_pic_sets` > 64 (arrêt) | §7.4.3.2.1 |
| `syn-hevc-st-rps` | `num_negative_pics` ou `num_positive_pics` > 16, ou `delta_idx_minus1` hors plage (arrêt) | §7.4.8 |
| `syn-hevc-sps-lt-count` | `num_long_term_ref_pics_sps` > 32 (arrêt) | §7.4.3.2.1 |
| `syn-hevc-vui-timing` | `vui_num_units_in_tick` ou `vui_time_scale` = 0 | §E.3.1 |
| `syn-hevc-hrd-cpb-cnt` | `cpb_cnt_minus1` > 31 (arrêt) | §E.3.2 |
| `syn-hevc-pps-id` | `pps_pic_parameter_set_id` > 63 (arrêt) | §7.4.3.3.1 |
| `syn-hevc-pps-sps-missing` | SPS cité absent ou d'identifiant > 15 (`value` = identifiant) | §7.4.3.3.1 |
| `syn-hevc-pps-ref-idx` | `num_ref_idx_l0/l1_default_active_minus1` > 14 | §7.4.3.3.1 |
| `syn-hevc-pps-qp` | `init_qp_minus26` hors de −(26 + `QpBdOffsetY`)..25, ou décalages chroma hors de −12..12 | §7.4.3.3.1 |
| `syn-hevc-pps-tiles` | `num_tile_columns_minus1` ≥ `PicWidthInCtbsY`, `num_tile_rows_minus1` ≥ `PicHeightInCtbsY`, ou largeurs explicites qui dépassent l'image (arrêt) | §7.4.3.3.1 |
| `syn-hevc-pps-parallel-merge` | `log2_parallel_merge_level_minus2` > `CtbLog2SizeY` − 2 | §7.4.3.3.1 |

  Clauses de l'édition 2021 (V8) de H.265, **à vérifier** comme en Tâche 3. Les règles qui dépendent du SPS (`pps-qp`, `pps-tiles`, `pps-parallel-merge`) ne sont évaluées que si le SPS cité est présent avec `core_ok`.

- [ ] **Step 1 : Tests qui échouent** :
  - `vps_sps_pps_main10_fields` (jeux fabriqués, 3840×2160, CTB 64) : `ptl.profile_idc == 2`, `ptl.tier == false`, `ptl.level_idc == 153` ; feuille `general_level_idc` : `interp == Some(Msg(Label { id: "syn-level", args: [5, 1] }))` ; `log2_ctb == 6` ; `width == 3840`, `height == 2160` ;
  - `#[covers("SYN.TREE.02")] leaf_lengths_sum_to_the_unescaped_unit` (proptest, VPS, SPS et PPS) ;
  - `inter_predicted_st_rps_is_derived` : jeu 1 prédit du jeu 0 (`delta_rps = −1`, drapeaux `used_by_curr_pic_flag` mêlés) ⇒ `num_negative`, `num_positive` et `delta_poc` calculés à la main dans le test ;
  - `pps_tiles_uniform_and_explicit` : `Tiles { uniform: true, columns: 4, rows: 2, .. }` ; puis `uniform: false`, `column_width_minus1 == [9, 4]` ;
  - `sps_range_extension_is_read` ; `unknown_extension_is_opaque` (`sps_extension_4bits = 0b0100` ⇒ feuille `sps_extension_data_flag` opaque, aucune faute) ;
  - une fonction de test par règle du tableau ; `truncated_vps_gives_partial_tree` ; `partial_read_is_cut_without_fault` ;
  - `fast_and_tree_agree` ; `#[covers("SYN.ROBUST.01")] parse_never_panics` ;
  - `tests/trace_oracle.rs`, `vps_sps_pps_match_trace_headers_on_corpus` : `es_hevc`, `hevc_720p_open_gop`, et `uhd_big` s'il est présent (ES de ses 4 premiers Mio) ; écarts dans `GAPS` ;
  - `catalog_is_complete`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-h265` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter.**
- [ ] **Step 4 : PASS** — même commande.
- [ ] **Step 5 : Commit** : `feat(ma-h265): VPS, SPS (VUI, HRD, ensembles de références, extension de plage), PPS (tiles, listes de mise à l'échelle), contrôles de base, égalité avec trace_headers`.

---

### Task 6 : `ma-h265` — en-tête de segment de tranche complet, SEI, AUD, EOS, EOB

**Files:**
- Create: `crates/ma-h265/src/{slice.rs,sei.rs}`
- Modify: `crates/ma-h265/src/{lib.rs,rules.rs,labels.rs}`, `crates/ma-h265/tests/trace_oracle.rs`, `locales/{fr,en}/engine.ftl`

**Interfaces:**
- Consumes : `Context`, `Sps`, `Pps`, `StRps` (Tâche 5) ; `sei_message_header`, `user_data_unregistered`, `t35`, `Timecode` (Tâche 4).
- Produces :

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage { /** Jusqu'à slice_pic_parameter_set_id. */ Start, /** Jusqu'à slice_pic_order_cnt_lsb compris. */ Picture, Full }
pub struct SliceHeader { pub first_slice_segment_in_pic: bool, pub pps_id: u32, pub dependent: bool, pub segment_address: u32,
    /** 0 B, 1 P, 2 I ; `None` pour un segment dépendant. */ pub slice_type: Option<u8>, pub pic_output: bool, pub poc_lsb: u32,
    pub num_entry_points: u32, pub stage: Stage }
pub fn picture_type(slice_type: u8) -> Option<PictureType>;        // 0 ⇒ B, 1 ⇒ P, 2 ⇒ I
pub fn is_irap(nal_unit_type: u8) -> bool;                          // 16..=23
pub struct SeiInfo { pub messages: u16, pub recovery_poc_cnt: Option<i32>, pub captions: bool, pub afd: Option<u8>,
                     pub timecode: Option<Timecode> }
```

- **Tranche** : `slice_segment_header` complet (§7.3.6.1) avec `st_ref_pic_set` propre à la tranche, images à long terme, `ref_pic_lists_modification`, `pred_weight_table`, `entry_point_offset_minus1[i]`, `slice_segment_header_extension` ; puis `byte_alignment` et `slice_segment_data` opaque. Les bits de `slice_segment_address` et de `short_term_ref_pic_set_idx` viennent du SPS (`Ceil(Log2(PicSizeInCtbsY))`, `Ceil(Log2(num_short_term_ref_pic_sets))`).
- **SEI** (NAL 39 préfixe, 40 suffixe) : détaillés 6 `recovery_point`, 5, 4, 136 `time_code` (⇒ `timecode`, première horloge), et avec `set_sei_sps` : 0 `buffering_period`, 1 `pic_timing`. Les autres (dont 137, 144, 132) : opaques.
- **Règles** ajoutées :

| Identifiant | Élément et condition | Clause |
|---|---|---|
| `syn-hevc-slice-pps-missing` | PPS cité absent, ou son SPS absent (`value` = identifiant) ; sans `core_ok` : `syn-not-interpretable` | H.265 §7.4.7.1 |
| `syn-hevc-slice-address` | `slice_segment_address` ≥ `PicSizeInCtbsY` | §7.4.7.1 |
| `syn-hevc-slice-type` | `slice_type` > 2 (arrêt) | §7.4.7.1 |
| `syn-hevc-slice-irap-type` | image IRAP dont `slice_type` ≠ 2 | §7.4.7.1 |
| `syn-hevc-slice-ref-idx` | `num_ref_idx_l0/l1_active_minus1` > 14 (arrêt) | §7.4.7.1 |
| `syn-hevc-slice-lt-count` | `num_long_term_sps` ou `num_long_term_pics` hors plage (arrêt) | §7.4.7.1 |
| `syn-hevc-slice-weight-denom` | `luma_log2_weight_denom` > 7, ou dénominateur chroma hors de 0..7 | §7.4.7.3 |
| `syn-hevc-slice-merge-cand` | `five_minus_max_num_merge_cand` > 4 | §7.4.7.1 |
| `syn-hevc-slice-qp` | `26 + init_qp_minus26 + slice_qp_delta` hors de −`QpBdOffsetY`..51 | §7.4.7.1 |
| `syn-hevc-slice-entry-points` | `num_entry_point_offsets` au-delà de la borne de §7.4.7.1 (tiles × lignes de CTB), ou `offset_len_minus1` > 31 (arrêt) | §7.4.7.1 |
| `syn-hevc-sei-size` | `payload_size` dépasse la fin de l'unité (arrêt) | §7.4.6 |

- [ ] **Step 1 : Tests qui échouent** :
  - `slice_segment_header_of_each_kind` : IDR, CRA, TRAIL_R P et B, segment dépendant ⇒ champs de `SliceHeader`, `stage == Full`, `leaf_bits()` = taille de l'unité ;
  - `slice_address_width_follows_the_picture_size` : 1920×1080 CTB 64 (510 CTB) ⇒ `slice_segment_address` sur 9 bits ;
  - `long_entry_point_list_is_cut_not_truncated` (Review Focus 4) : en-tête à 400 points d'entrée de 4 octets ; `whole = false` sur ses 1 024 premiers octets ⇒ `End::Cut`, aucune faute, `stage ≥ Picture` ; `whole = true` sur l'unité entière ⇒ `End::Complete`, 400 feuilles `entry_point_offset_minus1[i]` ;
  - `slice_without_pps_stops_at_start` ; `irap_with_p_slice_is_reported` ; une fonction de test par règle ;
  - `sei_time_code_136` : `Timecode { hours: 1, minutes: 2, seconds: 3, frames: 4, drop_frame: true }` ; `sei_recovery_point` ; `sei_afd_dtg1` ; `sei_listed_without_detail` (type 137 ⇒ `payload_type`, `payload_size`, charge opaque, `messages == 1`) ;
  - `fast_and_tree_agree` et `parse_never_panics` étendus ;
  - `slices_match_trace_headers_on_corpus` : mêmes fichiers qu'en Tâche 5, toutes les unités.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-h265` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter.**
- [ ] **Step 4 : PASS** — même commande.
- [ ] **Step 5 : Commit** : `feat(ma-h265): en-tête de segment de tranche complet (points d'entrée compris), SEI (point de reprise, données utilisateur, AFD, time_code), AUD, EOS, EOB`.

---

### Task 7 : `ma-mpeg2v` — séquence, extensions, GOP, image, tranche, données utilisateur

**Files:**
- Create: `crates/ma-mpeg2v/{Cargo.toml,src/{lib.rs,rules.rs,labels.rs,sequence.rs,picture.rs,slice.rs},tests/trace_oracle.rs}`
- Modify: `locales/{fr,en}/engine.ftl`

**Interfaces:**
- Consumes : Tâches 1 et 2 ; `mpeg2_user_data`, `Timecode` (Tâche 4).
- Produces :

```rust
pub const SUB_FAMILY: &str = "mpeg2";
pub struct Sequence { pub horizontal_size: u32, pub vertical_size: u32 /* extensions comprises */, pub aspect_ratio_information: u8,
    pub frame_rate_code: u8, pub frame_rate_ext: (u8, u8) /* n, d */, pub bit_rate: u32, pub profile_and_level: Option<u8>,
    pub progressive_sequence: Option<bool>, pub chroma_format: Option<u8>, pub display_size: Option<(u16, u16)>,
    /** Aucune sequence_extension reçue depuis le sequence_header. */ pub mpeg1: bool }
#[derive(Default)] pub struct Context { /* séquence en vigueur, dernière image, où attendre les extensions */ }
impl Context { pub fn new() -> Context; pub fn sequence(&self) -> Option<&Sequence>;
               /// Lit une unité : l'octet de code de début, puis sa charge.
               pub fn parse<R: Recorder>(&mut self, unit: &[u8], whole: bool, rec: &mut R) -> Parsed; }
pub struct Parsed { pub code: u8, pub unit: Unit, pub faults: Faults, pub end: End }
pub enum Unit { SequenceHeader, SequenceExtension, SequenceDisplayExtension, QuantMatrixExtension,
    PictureCodingExtension { picture_structure: u8, top_field_first: bool, repeat_first_field: bool, progressive_frame: bool },
    OtherExtension { id: u8 }, Gop { timecode: Timecode, closed_gop: bool, broken_link: bool },
    Picture { temporal_reference: u16, picture_coding_type: u8 }, UserData { afd: Option<u8>, captions: bool },
    Slice { vertical_position: u16, quantiser_scale_code: u8 }, SequenceEnd, Other }
pub mod rules { pub const ALL: &[&Rule]; }
pub const MESSAGES: &[MsgDef];
```

- **Arbre** : groupe racine au nom de la norme (`sequence_header`, `sequence_extension`, `sequence_display_extension`, `quant_matrix_extension`, `picture_coding_extension`, `group_of_pictures_header`, `picture_header`, `user_data`, `slice`). Premier champ : l'octet de code (`sequence_header_code`, `extension_start_code`, `group_start_code`, `picture_start_code`, `user_data_start_code`, `slice_start_code`). Une tranche : `slice_vertical_position_extension` si `vertical_size > 2800`, `quantiser_scale_code`, drapeaux et `extra_information_slice`, puis `macroblock_data` opaque. Extensions d'échelonnabilité et autres : `OtherExtension`, charge opaque. **À vérifier contre `trace_headers`** : que l'octet de code est bien le premier champ de l'unité (position 0).
- **Interprétations** : `profile_and_level_indication` ⇒ deux `Name` (« Main », « High », « 4:2:2 »… et « Low », « Main », « High 1440 », « High ») ; `frame_rate_code` ⇒ `Msg(syn-ratio)` (24000/1001, 24, 25, 30000/1001, 30, 50, 60000/1001, 60) ; `aspect_ratio_information` ⇒ `Msg(syn-ratio)` (1:1 échantillon, 4:3, 16:9, 221:100) ; `picture_coding_type` ⇒ `Name("I" | "P" | "B" | "D")` ; `chroma_format` ⇒ `Name` ; `picture_structure` ⇒ `Msg(syn-mpeg2-top-field | syn-mpeg2-bottom-field | syn-mpeg2-frame-picture)`.
- **Règles** (clauses de ISO/IEC 13818-2:2013, à vérifier) :

| Identifiant | Élément et condition | Clause |
|---|---|---|
| `syn-mpeg2-marker-bit` | `marker_bit` = 0 | §6.2.2.1 |
| `syn-mpeg2-seq-size` | `horizontal_size_value` ou `vertical_size_value` = 0 | §6.3.3 |
| `syn-mpeg2-aspect-ratio` | `aspect_ratio_information` = 0 (interdit) ou 5 à 15 (réservé) | §6.3.3, table 6-3 |
| `syn-mpeg2-frame-rate` | `frame_rate_code` = 0 (interdit) ou 9 à 15 (réservé) | §6.3.3, table 6-4 |
| `syn-mpeg2-profile-level` | profil ou niveau réservé (avertissement) | §8, tables 8-2 et 8-3 |
| `syn-mpeg2-chroma-format` | `chroma_format` = 0 (réservé) | §6.3.5, table 6-5 |
| `syn-mpeg2-extension-id` | `extension_start_code_identifier` réservé (avertissement) | §6.3.1, table 6-2 |
| `syn-mpeg2-extension-place` | extension reçue à une place où la norme ne l'admet pas (avertissement) | §6.2.2.2 |
| `syn-mpeg2-picture-type` | `picture_coding_type` = 0 (interdit) ou 5 à 7 (réservé) | §6.3.9, table 6-12 |
| `syn-mpeg2-f-code` | `f_code` = 0 (interdit) ou 10 à 14 (réservé) | §6.3.10 |
| `syn-mpeg2-picture-structure` | `picture_structure` = 0 (réservé) | §6.3.10, table 6-14 |
| `syn-mpeg2-quantiser-scale` | `quantiser_scale_code` = 0 (interdit) | §6.3.16 |
| `syn-mpeg2-slice-position` | ligne de la tranche au-delà de la hauteur de l'image en macroblocs | §6.3.16 |
| `syn-mpeg2-time-code` | minutes ou secondes > 59, heures > 23 (avertissement) | §6.3.8 |
| `syn-mpeg2-seq-changed` | `sequence_header` de contenu différent du précédent, matrices de quantification mises à part, sans `sequence_end_code` entre les deux | §6.1.1.6 |

- [ ] **Step 1 : Tests qui échouent** :
  - `sequence_header_and_extensions` : 720×576, 25 i/s, 4:3, MP@ML, entrelacé ⇒ `Sequence { horizontal_size: 720, vertical_size: 576, aspect_ratio_information: 2, frame_rate_code: 3, profile_and_level: Some(0x48), progressive_sequence: Some(false), chroma_format: Some(1), mpeg1: false, .. }` ;
  - `#[covers("SYN.TREE.02")] leaf_lengths_sum_to_the_unit` (proptest sur les unités fabriquées) ;
  - `gop_time_code` : `Timecode { hours: 10, minutes: 0, seconds: 0, frames: 12, drop_frame: false }`, `closed_gop`, `broken_link` ;
  - `picture_header_and_coding_extension` : `temporal_reference == 5`, `picture_coding_type == 3`, `picture_structure == 3` ;
  - `user_data_afd_and_captions` : « DTG1 » ⇒ `afd == Some(10)` ; « GA94 » 0x03 avec `cc_data` utile ⇒ `captions` (valeurs des tests actuels de `ma-es`) ;
  - `slice_header_tall_picture_has_position_extension` ; `mpeg1_stream_has_no_extension` (`mpeg1 == true`) ;
  - une fonction de test par règle ; `truncated_unit_gives_partial_tree` ; `fast_and_tree_agree` ; `#[covers("SYN.ROBUST.01")] parse_never_panics` ;
  - `#[covers("SYN.TREE.04")] headers_match_trace_headers_on_corpus` : sur `es_mpeg2`, `sequence_header`, `sequence_extension`, `group_of_pictures_header` et `picture_header` sont présents et toutes les unités égalent `trace_headers` (écarts dans `GAPS`) ;
  - `catalog_is_complete`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-mpeg2v` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter.**
- [ ] **Step 4 : PASS** — même commande.
- [ ] **Step 5 : Commit** : `feat(ma-mpeg2v): séquence et extensions, GOP, image, tranche, données utilisateur (AFD, sous-titres), contrôles de base, égalité avec trace_headers`.

---

### Task 8 : Corpus de conformité ITU-T — `cargo xtask corpus fetch`, manifeste, oracle sur les flux

**Files:**
- Create: `xtask/src/fetch.rs`, `corpus/public.toml`, `crates/ma-h264/tests/conformance.rs`, `crates/ma-h265/tests/conformance.rs`
- Modify: `xtask/{Cargo.toml (sha2),src/main.rs}`, `crates/ma-testkit/src/corpus.rs`, `BUILD.md` (§4 : `curl`, `unzip`, commande de téléchargement)

**Interfaces:**
- Consumes : `trace_headers`, `compare_trace` (Tâche 2) ; `Context::parse` (Tâches 3 à 6).
- Produces :
  - `cargo xtask corpus fetch [--only <name>] [--out <dir>] [--record]` : `cargo xtask corpus fetch` n'existe pas aujourd'hui. Pour chaque entrée absente du cache : `curl` de l'archive, SHA-256 comparé à `sha256`, extraction du membre `member` (`unzip -p`), SHA-256 comparé à `member_sha256`, écriture de `<cache>/<name>.<ext>` ; l'archive est supprimée. `--record` : au lieu de comparer, écrit les deux empreintes dans `corpus/public.toml` (premier téléchargement seulement ; les empreintes sont ensuite versionnées). Cache : `$MA_CORPUS_PUBLIC`, sinon `~/media-analyzer-corpus/public`, hors Git.
  - `corpus/public.toml` : `[[stream]] name, codec ("h264" | "hevc"), url, sha256, member, member_sha256, bytes, covers = […], note` et, par flux, `[[stream.trace_gap]] unit, name, reason` et `[[stream.expected_fault]] id, reason`.
  - `ma-testkit` : `pub struct PublicStream { pub name: String, pub codec: Codec, pub covers: Vec<String>, pub trace_gaps: Vec<(String, String, String)> }`, `pub fn public_streams(codec: Codec) -> Vec<PublicStream>`, `pub fn public_file(name: &str) -> PathBuf` (panique avec `corpus public absent : lancer cargo xtask corpus fetch`).
- **Flux H.264** (suite JVT ; archives `https://www.itu.int/wftp3/av-arch/jvt-site/draft_conformance/<NOM>.zip`, profils professionnels sous `…/draft_conformance/FRExt/<NOM>.zip`) :

| Flux | Couvre |
|---|---|
| `BA1_Sony_D`, `BA1_FT_C` | Baseline CAVLC ; plusieurs tranches par image |
| `FM1_BT_B`, `FM1_FT_B`, `FM1_FT_D`, `FM2_SVA_C` | FMO (groupes de tranches de plusieurs types), ordre arbitraire des tranches (ASO) |
| `MPS_MW_A`, `MIDR_MW_D`, `NRF_MW_E` | plusieurs jeux de paramètres ; IDR multiples ; images non référence |
| `MR1_BT_A`, `MR9_BT_B` | références multiples, réordonnancement des listes, marquage (MMCO) |
| `CVWP1_TOSHIBA_E`, `CAWP1_TOSHIBA_E` | tables de pondération, CAVLC et CABAC |
| `CABA3_TOSHIBA_E`, `CABA2_Sony_E` | CABAC, images P et B |
| `CVPA1_TOSHIBA_B`, `CVFI1_Sony_D`, `CAFI1_SVA_C` | PAFF ; images de champ CAVLC et CABAC |
| `CVMA1_Sony_D`, `CAMA1_Sony_C`, `CAPAMA3_Sand_F` | MBAFF CAVLC et CABAC ; PAFF et MBAFF mêlés |
| `CVSE2_Sony_B`, `CVSE3_Sony_H`, `CVSEFDFT3_Sony_E` | SEI variées, SEI de champs |
| `FRExt/FRExt1_Panasonic_D`, `FRExt/HPCV_BRCM_A`, `FRExt/HPCAQ2LQ_BRCM_B` | High : transformée 8×8, listes de mise à l'échelle |
| `FRExt/PPH10I1_Panasonic_A`, `FRExt/PPH422I1_Panasonic_A`, `FRExt/Hi422FR1_SONY_A` | High 10 et High 4:2:2 (10 bits) |

- **Flux HEVC** (suite JCT-VC ; archives `https://www.itu.int/wftp3/av-arch/jctvc-site/bitstream_exchange/draft_conformance/HEVC_v1/<NOM>.zip`, extensions de plage sous `…/draft_conformance/RExt/<NOM>.zip`) :

| Flux | Couvre |
|---|---|
| `SLICES_A_Rovi_3`, `DSLICE_A_HHI_5`, `ENTP_A_Qualcomm_1`, `ENTP_B_Qualcomm_1` | tranches multiples ; segments dépendants et WPP ; points d'entrée |
| `TILES_A_Cisco_3`, `TILES_B_Cisco_1` | tiles uniformes et non uniformes |
| `PPS_A_qualcomm_7`, `PS_B_VIDYO_3`, `VPSID_A_VIDYO_2`, `SLPPLP_A_VIDYO_2`, `VPSSPSPPS_A_MainConcept_1` | plusieurs jeux de paramètres, identifiants, changement de jeu en cours de flux |
| `RPS_A_docomo_5`, `RPS_E_qualcomm_5`, `LTRPSPS_A_FUJITSU_1` | ensembles de références, prédiction entre ensembles, long terme dans le SPS |
| `SLIST_A_Sony_5`, `SLIST_B_Sony_9` | listes de mise à l'échelle (SPS, PPS, prédites) |
| `WP_A_Toshiba_3`, `WP_MAIN10_B_Toshiba_3`, `WPP_A_ericsson_MAIN10_2` | tables de pondération ; Main 10 ; `entropy_coding_sync` |
| `RAP_A_docomo_6`, `RAP_B_Bossen_2`, `NUT_A_ericsson_5`, `POC_A_Bossen_3` | CRA, BLA, RASL et RADL, EOS ; types de NAL ; POC |
| `HRD_A_Fujitsu_3`, `FILLER_A_Sony_1`, `OPFLAG_A_Qualcomm_1`, `EXT_A_ericsson_4`, `TSCL_A_VIDYO_5` | VUI et HRD avec SEI de tampon et d'horloge ; bourrage ; drapeaux de sortie ; extensions d'en-tête ; sous-couches temporelles |
| `CONFWIN_A_Sony_1` | fenêtre de conformité |
| `RExt/Main_422_10_A_Sony_2`, `RExt/Main_422_10_B_Sony_2`, `RExt/Bitdepth_A_RExt_Sony_1` | 4:2:2 10 bits, extension de plage |

- **Incertitudes à lever par l'implémenteur, avant d'écrire `corpus/public.toml`** : ces noms viennent de la mémoire des suites (et de leur reprise dans FATE), pas d'une lecture du serveur. (1) Lister les deux répertoires et corriger noms et **suffixes de version** (le chiffre final des flux HEVC change d'une révision à l'autre ; `TILES_A_Cisco_3` peut être `_2`). (2) Ligne « CABAC » : `CABA3_TOSHIBA_E` est sûr, `CABA2_Sony_E` l'est moins ; garder deux flux CABAC de la liste réelle, dont un à images B. (3) La couverture exacte de `FM1_FT_B`, `FM1_FT_D` et `FM2_SVA_C` (types de carte FMO, ASO) et de `TILES_A` / `TILES_B` (lequel est uniforme) est à lire dans le document de conformité joint à chaque archive, et `covers` rempli d'après lui. (4) Les URL et la présence d'un répertoire `FRExt/` et `RExt/` sont à confirmer. (5) Tailles inconnues : les archives H.264 contiennent souvent l'image décodée (YUV) ; si le total dépasse 300 Mo, retirer d'abord les doublons de couverture. (6) Si une archive manque : repli D9, `https://fate-suite.ffmpeg.org/h264-conformance/` et `…/hevc-conformance/`, noté dans `note`. Chaque catégorie du tableau doit garder au moins un flux ; la liste finale est consignée dans `10-mesures-m4.md` (Tâche 17).

- [ ] **Step 1 : Tests qui échouent** :
  - (`xtask`) `public_manifest_is_well_formed` : noms uniques, `codec` connu, `url` en `https://`, empreintes de 64 chiffres hexadécimaux, `covers` non vide ; `coverage_categories_are_all_present` : l'union des `covers` contient `multi_slice`, `fmo`, `aso`, `paff`, `mbaff`, `field`, `cavlc`, `cabac`, `high10`, `422`, `multi_param_sets`, `sei`, `scaling_lists`, `weighted_pred`, `tiles_uniform`, `tiles_explicit`, `dependent_slices`, `entry_points`, `main10`, `rps_inter`, `long_term`, `cra_bla` ;
  - (`xtask`) `fetch_refuses_a_wrong_digest` : archive locale servie par `file://`, empreinte fausse ⇒ erreur, rien dans le cache ; `fetch_extracts_the_member_once` (second appel : aucun téléchargement) ;
  - (`ma-testkit`) `public_file_panics_with_the_fetch_hint` ;
  - `#[covers("SYN.TREE.03")] conformance_streams_match_trace_headers` (`ma-h264`, puis `ma-h265`) : pour chaque flux du manifeste, toutes les unités (jeux de paramètres, en-têtes de tranche, SEI, AUD) égalent `trace_headers` ; écarts = `GAPS` de la crate et `trace_gap` du flux ; le test échoue si un `trace_gap` ne sert à rien ;
  - `conformance_streams_have_no_fault` : aucun flux de conformité ne produit de faute, sauf entrée `expected_fault` du manifeste avec sa justification par la norme.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p xtask -p ma-testkit -p ma-h264 -p ma-h265` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter `fetch`**, vérifier la liste (incertitudes ci-dessus), puis `cargo xtask corpus fetch --record`.
- [ ] **Step 4 : Corriger les lecteurs** jusqu'à l'égalité ; chaque écart gardé est justifié par la norme dans `reason`.
- [ ] **Step 5 : PASS** — même commande ; puis `cargo deny check`.
- [ ] **Step 6 : Commit** : `feat(xtask): corpus fetch (flux de conformité ITU-T H.264 et HEVC, URL et SHA-256, cache hors Git) ; en-têtes égaux à trace_headers sur ces flux`.

---

### Task 9 : `ma-es` — les mini-lecteurs remplacés par les trois crates, événements, garde « index identique »

**Files:**
- Create: `crates/ma-es/src/events.rs`, `crates/ma-open/tests/{index_guard.rs,fixtures/index_c988648.tsv}`
- Modify: `crates/ma-es/{Cargo.toml,src/{framer.rs,h264.rs,hevc.rs,mpeg2.rs,lib.rs}}`, `crates/ma-core/src/{syntax.rs (`ParamKind`),message.rs (`Family::Syntax`)}`, `crates/ma-store/src/report.rs` (code de la famille), `crates/ma-es/tests/{corpus.rs,synthetic.rs}`
- Delete: `crates/ma-es/src/sei.rs` (repris par `ma_bits::userdata`)

**Interfaces:**
- Consumes : `Context::parse`, `Parsed`, `Unit`, `SliceHeader`, `SeiInfo`, `picture_type`, `is_irap` des trois crates ; `rbsp_into`, `Fast`, `Faults`, `End`, `rules::{UNIT_TOO_LONG, NOT_INTERPRETABLE}`.
- Produces (`ma-core`) : `pub enum Family { File, Transport, Video, Decode, Tr101290, /** Sous-famille : la norme. */ Syntax }` ; `#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub enum ParamKind { Vps, Sps, Pps, Mpeg2Sequence, Mpeg2Gop }` avec `pub fn code(self) -> u8` (0 à 4) et `pub fn from_code(c: u8) -> Option<ParamKind>`.
- Produces (`ma-es`) :

```rust
pub const MAX_HEADER_BYTES: usize = 4096;                           // SEI, AUD, unités MPEG-2 hors tranche : inchangé
pub const MAX_PARAM_SET_BYTES: usize = 65_536;                      // VPS, SPS, PPS (D2)
pub(crate) const MAX_SLICE_HEADER_BYTES: usize = 1_024;             // tranche H.264 et HEVC en niveau Full ; 64 en IndexOnly
pub(crate) const MAX_MPEG2_SLICE_BYTES: usize = 16;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyntaxLevel { /** Jeux de paramètres et 1re tranche ; aucune faute rendue. */ IndexOnly, #[default] Full }
#[derive(Debug, Clone, Copy, Default)] pub struct FramerOptions { pub syntax: SyntaxLevel }
pub fn framer_with(codec: Codec, opts: FramerOptions) -> Box<dyn AuFramer>;   // framer(codec) == framer_with(codec, default)
pub struct ParamSetEvent { /** 1er octet de l'unité dans l'ES, après le code de début. */ pub es_offset: u64,
    /** Numéro d'ordre dans la piste, à partir de 0. */ pub serial: u32, pub kind: ParamKind, pub id: u8,
    /** `serial` du jeu en vigueur dont la lecture de celui-ci a dépendu (H.264 : SPS d'un PPS). */ pub dep: Option<u32>,
    /** Octets du flux : en-tête compris, octets d'émulation compris ; MPEG-2 : codes de début internes compris. */ pub bytes: Box<[u8]> }
pub struct FaultEvent { pub es_offset: u64, /** Octet du champ fautif dans l'unité, octets d'émulation compris. */ pub stream_byte: u32,
    pub unit_type: u8, pub fault: Fault }
pub enum EsEvent { ParamSet(ParamSetEvent), Fault(FaultEvent) }
pub trait AuFramer: Send {
    fn push(&mut self, data: &[u8], out: &mut Vec<AuBoundary>);
    fn finish(&mut self, out: &mut Vec<AuBoundary>);
    /// Événements produits depuis le dernier appel, dans l'ordre du flux.
    fn events(&mut self, out: &mut Vec<EsEvent>);
}
pub fn sub_family(codec: Codec) -> &'static str;                    // "h264" | "hevc" | "mpeg2"
/// Message du rapport d'une faute, sans position : `Family::Syntax`, sous-famille de la norme, `clause` et `value`.
pub fn fault_message(codec: Codec, f: &FaultEvent) -> Message;
```

- **Trait interne** (une seule lecture par unité : report M2a « double désemballage ») :

```rust
pub(crate) trait NalParser: Send {
    fn header_cap(&self, first: u8) -> usize;
    /// Désemballe et lit l'unité une fois (mode rapide), met le contexte à jour, garde le résultat pour `add`,
    /// et rend son rôle. `whole` : faux si l'unité dépassait `header_cap`. `es_offset` : son 1er octet.
    fn read(&mut self, unit: &[u8], whole: bool, es_offset: u64) -> NalKind;
    /// Verse l'unité du dernier `read` dans l'AU courante.
    fn add(&mut self);
    fn take(&mut self) -> AuMeta;
    fn events(&mut self, out: &mut Vec<EsEvent>);
    fn four_byte_codes(&self) -> bool { true }
}
```

- **Règles de l'index, inchangées** : celles des en-têtes de module actuels de `h264.rs`, `hevc.rs` et `mpeg2.rs` (ouverture d'AU, `picture`, `rap`, `leading`, `reference`, `params`, `field`, `frame_num`, `first_vcl_type`, `captions`). Elles lisent désormais `Parsed` : `frame_num` et `field` exigent `stage ≥ Picture` ; le type d'image exige `stage ≥ Start`.
- **Anti-noyade** (D4), dans `ma-es` : (a) empreinte FNV-1a 64 bits et longueur du dernier jeu de chaque (genre, identifiant) : un jeu identique n'est ni relu ni signalé et ne produit pas d'événement ; (b) par AU, une `FaultEvent` par (règle, `unit_type`) ; (c) `*-pps-missing`, `*-sps-missing`, `syn-hevc-sps-vps-missing` et `syn-not-interpretable` : une fois par (règle, `value`), réarmées à la réception d'un jeu de ce genre et de cet identifiant (table bornée à 64 entrées, la plus ancienne chassée).
- **Jeu plus long que `MAX_PARAM_SET_BYTES`** : lu jusqu'à la borne (`whole = false`), faute `UNIT_TOO_LONG` de valeur = taille réelle, `bytes` = les octets gardés.
- **Redéfinition** : voir « Choix de conception » ; l'état « jeu changé en attente de la 1re tranche » est par AU.
- **Niveau `IndexOnly`** : jeux de paramètres lus en entier (événements `ParamSet` rendus), 1re tranche de chaque AU lue sur 64 octets, autres tranches non lues, aucune `FaultEvent`.
- **Garde** : `index_c988648.tsv` contient, par fichier du corpus et par piste vidéo, le nombre d'entrées et une empreinte FNV-1a 64 bits **par tranche de 64 entrées** (octets de `FrameEntry` et de `AuInfo` ou `EsAuInfo`, champ par champ). Il est produit par le test `#[ignore] regen_index_fixture`, lancé **sur le code de c988648, avant toute modification de `ma-es`**.

- [ ] **Step 1 : Fixture de référence** — écrire `index_guard.rs` (test `regen_index_fixture` ignoré et test `index_is_identical_to_c988648`), sans toucher à `ma-es`. Run: `cargo nextest run -p ma-open --run-ignored only -E 'test(regen_index_fixture)'`, puis `cargo nextest run -p ma-open -E 'test(index_is_identical_to_c988648)'` ; Expected : PASS (le code n'a pas changé). Tous les fichiers du manifeste sont couverts, les `big` s'ils sont présents (sinon message explicite).
- [ ] **Step 2 : Mutation de la garde** — forcer `picture = PictureType::P` dans `H264::take` ⇒ `index_is_identical_to_c988648` échoue en nommant le fichier et la première tranche de 64 entrées qui diffère ; rétablir.
- [ ] **Step 3 : Commit** : `test(ma-open): garde « index identique à c988648 » sur tout le corpus (empreintes par tranche de 64 entrées)`.
- [ ] **Step 4 : Tests qui échouent** (`ma-es`) :
  - les tests existants de `tests/corpus.rs` et `tests/synthetic.rs` restent, inchangés dans leurs assertions ;
  - `header_buffer_is_bounded` (adapté) : NAL 6 ⇒ 4 096 ; NAL 7 ⇒ 65 536 ; NAL 5 ⇒ 1 024 ; capacité jamais au-delà de 65 536 ;
  - `param_set_event_only_on_content_change` : `es_h264` (SPS et PPS répétés à chaque IDR, identiques) ⇒ exactement 2 événements `ParamSet` (un SPS, un PPS), `serial` 0 et 1, le PPS a `dep == Some(0)` ; `bytes` égale les octets du flux ;
  - `faulty_sps_repeated_at_every_idr_is_reported_once` (SPS à `reserved_zero_2bits = 3` répété 10 fois) ⇒ une `FaultEvent` `syn-h264-sps-reserved-zero`, `stream_byte == 2` ;
  - `one_fault_per_rule_and_unit_type_per_au` : AU de 8 tranches portant la même faute ⇒ 1 événement ; deux AU ⇒ 2 ;
  - `stream_without_parameter_sets_reports_once_then_recovers` (Review Focus 2) : 5 AU sans SPS ni PPS, puis SPS, PPS et 5 AU ⇒ une seule `syn-h264-slice-pps-missing` (valeur 0), `frame_num == None` pour les 5 premières AU et `Some(_)` ensuite, types d'image lus partout ;
  - `sps_redefined_outside_idr_is_reported_once` (Review Focus 1) : SPS de contenu différent devant une image non IDR ⇒ `syn-h264-sps-redefined` à l'offset de ce SPS ; devant un IDR ⇒ rien ; équivalents HEVC (SPS et VPS, IRAP) ;
  - `slice_longer_than_cap_gives_no_fault` (Review Focus 4) : tranche HEVC à 400 points d'entrée ⇒ aucune `FaultEvent` ;
  - `oversized_param_set_is_reported` : PPS de 70 000 octets ⇒ `syn-unit-too-long` de valeur 70 000, `bytes.len() == 65_536` ;
  - `index_only_level_gives_param_sets_and_no_fault` : mêmes flux fautifs en `IndexOnly` ⇒ mêmes `AuBoundary` qu'en `Full`, événements `ParamSet` identiques, aucune `FaultEvent` ;
  - `events_do_not_depend_on_chunking` (proptest, comme `framing_is_independent_of_chunking`) ;
  - `fault_message_has_family_and_params` : `family == Family::Syntax`, `sub_family == "h264"`, paramètres `clause` (texte) et `value`.
- [ ] **Step 5 : Vérifier l'échec** — Run: `cargo nextest run -p ma-es` ; Expected : FAIL.
- [ ] **Step 6 : Implémenter.** `Family::Syntax` est ajouté à `ma-core` ici, avec son code 5 dans les deux `match` de `ma-store/src/report.rs` (le reste de `ma-store` vient en Tâche 10).
- [ ] **Step 7 : Garde** — Run: `cargo nextest run -p ma-es -p ma-ts -p ma-open` ; Expected : PASS, `index_is_identical_to_c988648` compris. Toute différence est soit corrigée, soit inscrite dans `const EXCEPTIONS: &[(&str /* fichier */, u32 /* 1re entrée de la tranche */, &str /* raison, clause de la norme */)]` du test. Exceptions attendues sur des flux abîmés seulement (aucune sur le corpus propre) : SPS à `pic_order_cnt_type` > 2 (lu autrefois comme le type 2, désormais arrêté : `frame_num` absent) ; jeu de paramètres en erreur (ne remplaçait pas le précédent, le remplace désormais). Le test échoue si une exception listée ne sert plus.
- [ ] **Step 8 : Commit** : `feat(ma-es): découpage sur ma-h264, ma-h265 et ma-mpeg2v (une lecture par unité, en-tête de chaque tranche, jeux entiers), événements de jeux et de fautes, règle anti-noyade ; mini-lecteurs supprimés (reports de M2a)`.

---

### Task 10 : `ma-core` et `ma-store` — famille « Syntaxe », cause « perte de transport », jeux de paramètres en base, analyse `Syntax`

**Files:**
- Create: `crates/ma-store/src/params.rs`, `crates/ma-store/tests/params.rs`
- Modify: `crates/ma-core/src/{tr.rs,lib.rs}`, `crates/ma-store/src/{schema.rs,report.rs,runs.rs,writer.rs,store.rs,lib.rs}`, `crates/ma-tr101290/src/{continuity.rs,analyzer.rs,pcr.rs}` et leurs tests (constructeur de `Cause`), `crates/ma-testkit/src/corpus.rs` (`cause_parts`)

**Interfaces:**
- Consumes : `ParamKind`, `Family::Syntax` (Tâche 9).
- Produces (`ma-core`) :

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CauseKind { Indicator(Indicator), /** Octets perdus dans le transport (trou de continuité, PES sauté). */ TransportLoss }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cause { pub kind: CauseKind, pub packet: u64 }
impl Cause { pub fn indicator(i: Indicator, packet: u64) -> Cause;
             /// `packet` : premier paquet reçu sur le PID après le trou.
             pub fn loss(packet: u64) -> Cause; }
```

- Produces (`ma-store`) :

```rust
pub enum RunKind { Tr, Bitrate, Syntax }                            // rang et code 2
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamSetRow { pub track: u16, pub serial: u32, pub kind: ParamKind, pub id: u8, pub dep: Option<u32>,
    /** Entrée d'index qui porte le jeu. */ pub decode_idx: u32, /** Octet du fichier (TS : octet 0x47 du paquet). */ pub offset: u64,
    pub bytes: Vec<u8> }
impl Store {
    pub fn put_param_sets(&self, rows: Vec<ParamSetRow>) -> Result<(), StoreError>;
    /// Jeux en vigueur à l'image `decode_idx` : pour chaque (genre, identifiant), la ligne de plus grand `serial`
    /// dont `decode_idx` ≤ celui demandé, plus les lignes citées par leur `dep` ; triées par `serial`.
    pub fn param_sets_at(&self, track: u16, decode_idx: u32) -> Result<Vec<ParamSetRow>, StoreError>;
}
```

- **Schéma** : `param_sets(track, serial, kind, id, dep, decode_idx, offset, bytes BLOB, PRIMARY KEY (track, serial)) WITHOUT ROWID`, index `param_sets_in_force(track, kind, id, decode_idx)`. `SCHEMA_VERSION = "8"`. `Family::Syntax` ⇒ code 5. Cause : `cause_ind` vaut le code de l'indicateur, ou `"loss"`.
- Les lignes `param_sets` sont écrites par l'écrivain **dans un lot qui précède ou accompagne** les lignes d'image qui en dépendent.

- [ ] **Step 1 : Tests qui échouent** :
  - (`ma-core`) `cause_constructors` ; (`ma-store`) `stored_message_keeps_a_loss_cause` (aller-retour `Cause::loss(1_234)`) ; `bad_cause_is_an_error` (adapté : code inconnu) ; `syntax_family_roundtrip` (famille 5, filtre par famille) ;
  - `param_sets_in_force_follow_the_frame` : SPS 0 (serial 0, image 0), PPS 0 (serial 1, image 0, `dep` 0), SPS 0 redéfini (serial 2, image 50), PPS 1 (serial 3, image 60, `dep` 2) ⇒ `param_sets_at(t, 49)` rend les serials [0, 1] ; `param_sets_at(t, 50)` rend [0, 1, 2] (le SPS 0 d'origine reste, cité par le `dep` du PPS 0) ; `param_sets_at(t, 60)` rend [0, 1, 2, 3] ; une autre piste ne voit rien ;
  - `param_sets_at_before_any_set_is_empty` ; `param_set_bytes_roundtrip` (65 536 octets) ;
  - `syntax_run_replaces_the_previous_one` : messages de deux analyses `Syntax` successives ⇒ ceux de la première supprimés, ceux de `Tr` et de l'indexation gardés.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-core -p ma-store` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter**, adapter `ma-tr101290` (`Cause::indicator`) et `ma-testkit`.
- [ ] **Step 4 : PASS** — Run: `cargo nextest run --workspace` puis `cd tools/transport-bench/src-tauri && cargo build` ; Expected : PASS et le banc compile.
- [ ] **Step 5 : Commit** : `feat(ma-store): famille Syntaxe, cause « perte de transport », jeux de paramètres en base (une ligne par changement, jeux en vigueur à une image), analyse Syntax`.

---

### Task 11 : Indexeurs — messages « Syntaxe » positionnés, lien de cause, jeux de paramètres écrits en base

**Files:**
- Modify: `crates/ma-ts/src/{index.rs,file.rs,lib.rs}`, `crates/ma-open/src/es_file.rs`, `.config/nextest.toml` (`syntax_flood_stays_bounded` dans `serial-timing`)
- Test: `crates/ma-ts/tests/corpus_index.rs`, `crates/ma-open/tests/es_file.rs`, tests unitaires de `index.rs`

**Interfaces:**
- Consumes : `AuFramer::events`, `EsEvent`, `fault_message`, `framer_with`, `SyntaxLevel` (Tâche 9) ; `ParamSetRow`, `put_param_sets`, `Cause::loss` (Tâche 10).
- Produces :

```rust
pub struct IndexOptions { pub chunk_size: usize, pub publish_every: Duration, /** Défaut : `SyntaxLevel::Full`. */ pub syntax: SyntaxLevel }
pub const MAX_PENDING_EVENTS: usize = 4_096;                        // par piste vidéo
impl TsFile { pub fn start_with_syntax(file: FileSource, format: PacketFormat, start: u64, store: Arc<Store>,
                  observers: Vec<Box<dyn PacketObserver>>, syntax: SyntaxLevel) -> TsFile; }   // start_observed : Full
impl EsFile { pub fn start_with_syntax(file: FileSource, codec: Codec, store: Arc<Store>, syntax: SyntaxLevel) -> EsFile; }
```

- **Rattachement** : après chaque `framer.push`, la piste draine `events` ; chaque événement attend la première entrée ajoutée dont l'octet de fin d'ES dépasse `es_offset` (une AU ignorée, `ts-au-too-large` ou `ts-au-unresolved`, laisse ses événements à l'entrée suivante). À l'ajout de l'entrée (`EntryBuilder::add`, `EsBuilder`), l'événement reçoit son `decode_idx`. Au-delà de `MAX_PENDING_EVENTS`, les plus anciens partent sans image (message sans `decode_idx`, jeu rattaché à l'entrée à venir).
- **Message** : `fault_message(codec, f)`, puis `.pid(pid)`, `.frame(decode_idx)` et, en TS, `.at(offset du paquet)` et `.packet(numéro)` du paquet qui porte l'octet `es_offset + stream_byte` ; en ES brut, `.at(es_offset + stream_byte)`. Si l'entrée est `damaged` : `.cause(Cause::loss(p))`, `p` étant le numéro du premier paquet après le premier trou de l'entrée. `Track::gaps` devient une file de `(offset d'ES, numéro de paquet)`.
- **Jeux** : `ParamSetEvent` ⇒ `ParamSetRow { track: pid (ou ES_TRACK), serial, kind, id, dep, decode_idx, offset, bytes }`, envoyé à l'écrivain avant le lot d'images qui contient son entrée. En fin de flux, un jeu qui suit la dernière image est écrit avec `decode_idx` = nombre d'entrées.

- [ ] **Step 1 : Tests qui échouent** :
  - (`ma-ts`, synthétique `testutil`) `syntax_fault_is_positioned_in_a_ts` : SPS à `reserved_zero_2bits = 3` dans le 3e paquet vidéo ⇒ un message `syn-h264-sps-reserved-zero`, `family == Syntax`, `sub_family == "h264"`, `pid`, `decode_idx == Some(0)`, `offset` = octet 0x47 du 3e paquet vidéo, `packet` = son numéro, `value == 3`, `cause == None` ;
  - `syntax_fault_in_a_damaged_image_cites_the_loss` : un paquet vidéo retiré au milieu de l'image 4, dont une tranche devient illisible ⇒ le message de syntaxe de l'image 4 porte `cause == Some(Cause::loss(n))`, `n` = numéro du paquet qui suit le trou ; le message `ts-cc-gap` est là aussi ; l'entrée est `damaged` ; une faute dans une image intacte du même flux n'a pas de cause ;
  - `events_of_a_skipped_au_go_to_the_next_entry` ; `pending_events_are_bounded` (10 000 fautes avant la première image ⇒ file ≤ 4 096, les plus anciennes écrites sans image, aucune perdue) ;
  - `param_sets_are_stored_with_their_frame` : `h264_720p_closed` ⇒ `param_sets_at(pid, 0)` et `param_sets_at(pid, 249)` rendent les mêmes 2 lignes (SPS, PPS) de `decode_idx == 0` ; les octets égalent ceux de l'ES (`ffmpeg_es`) ;
  - `clean_corpus_has_no_syntax_message` (`ma-ts/tests/corpus_index.rs`) : sur chaque TS propre du corpus (hors fichiers à défauts injectés), aucun message de famille `Syntax` ;
  - (`ma-open`) `es_syntax_fault_is_positioned_at_the_exact_byte` : ES H.264 fabriqué, faute au 3e octet du SPS ⇒ `offset == es_offset + 2`, `decode_idx == Some(0)`, pas de `packet` ; `es_param_sets_are_stored` ; `clean_es_corpus_has_no_syntax_message` (`es_h264`, `es_hevc`, `es_mpeg2`, `es_h264_bin`) ;
  - `syntax_flood_stays_bounded` (Review Focus 3, `serial-timing`) : TS synthétique de 20 000 images dont chaque tranche cite un PPS différent absent (identifiants tournants de 1 à 255) ⇒ 1 000 messages `syn-h264-slice-pps-missing` enregistrés, `total == 20 000` dans `message_groups`, VmHWM qui n'augmente pas de plus de 8 Mio entre 10 000 et 20 000 images ;
  - `index_only_level_writes_param_sets_and_no_syntax_message`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-ts -p ma-open --all-features` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter.**
- [ ] **Step 4 : Mutation** — retirer la règle (b) de l'anti-noyade dans `ma-es` (un événement par faute) ⇒ `one_fault_per_rule_and_unit_type_per_au` échoue ; rétablir. Retirer la condition `damaged` (cause toujours posée) ⇒ `syntax_fault_in_a_damaged_image_cites_the_loss` échoue sur l'image intacte ; rétablir.
- [ ] **Step 5 : PASS** — Run: `cargo nextest run --workspace` ; Expected : PASS, garde `index_is_identical_to_c988648` comprise.
- [ ] **Step 6 : Commit** : `feat(ma-ts, ma-open): messages « Syntaxe » positionnés (octet, paquet, PID, image) avec lien de cause vers la perte de transport, jeux de paramètres en base`.

---

### Task 12 : Jeux en vigueur par image et arbres à la demande (`ma-es::syntax`, `ma-open::SyntaxAccess`)

**Files:**
- Create: `crates/ma-es/src/syntax.rs`, `crates/ma-open/src/syntax.rs`, `crates/ma-open/tests/syntax.rs`
- Modify: `crates/ma-es/src/lib.rs`, `crates/ma-open/src/{registry.rs,readers.rs,es_file.rs,lib.rs}`

**Interfaces:**
- Consumes : `Context::parse` des trois crates, `UnitTree::from_parts` ; `Store::param_sets_at` (Tâche 10) ; `AuSource::read_au`.
- Produces (`ma-es`) :

```rust
pub struct SyntaxContext { /* un Context par norme, tampon de désemballage réutilisé */ }
pub struct UnitRead { pub unit_type: u8, pub faults: Faults, pub end: End }
impl SyntaxContext {
    pub fn new(codec: Codec) -> SyntaxContext;
    pub fn codec(&self) -> Codec;
    /// Lit une unité du flux (octets après le code de début) dans le mode de `rec` et met le contexte à jour.
    pub fn read<R: Recorder>(&mut self, unit: &[u8], whole: bool, rec: &mut R) -> UnitRead;
    /// Arbre détaillé de l'unité, avec sa correspondance bits/octets.
    pub fn tree(&mut self, unit: &[u8]) -> UnitTree;
}
/// Unités de `data` : (offset du 1er octet après le code de début, octets sans les zéros de fin).
pub fn units(codec: Codec, data: &[u8]) -> impl Iterator<Item = (usize, &[u8])> + '_;
pub struct StoredParam<'a> { pub kind: ParamKind, pub id: u8, pub serial: u32, pub dep: Option<u32>, pub decode_idx: u32,
                             pub offset: u64, pub bytes: &'a [u8] }
pub struct ActiveParam { pub kind: ParamKind, pub id: u8, pub serial: u32, /** Image qui porte le jeu. */ pub decode_idx: u32,
                         pub offset: u64, pub trees: Vec<UnitTree> /* une unité, sauf Mpeg2Sequence */ }
pub struct AuUnit { /** 1er octet de l'unité dans l'AU. */ pub offset: u32, pub unit_type: u8, pub tree: UnitTree }
pub struct AuSyntax { /** HEVC : VPS, SPS, PPS ; H.264 : SPS, PPS ; MPEG-2 : séquence, GOP. Dans cet ordre. */ pub active: Vec<ActiveParam>,
                      pub units: Vec<AuUnit>, /** Faux si le PPS ou le SPS de la 1re tranche manque. */ pub interpretable: bool }
pub fn au_syntax(codec: Codec, au: &[u8], params: &[StoredParam<'_>]) -> AuSyntax;
```

- Produces (`ma-open`) :

```rust
#[derive(Debug, thiserror::Error)]
pub enum SyntaxError { #[error("image hors de l'index")] UnknownFrame, #[error(transparent)] Io(#[from] std::io::Error),
                       #[error(transparent)] Store(#[from] StoreError) }
pub struct FrameSyntax { pub entry: FrameEntry, pub damaged: bool, /** Octets de l'entrée (vue hexadécimale). */ pub au: Vec<u8>,
                         pub syntax: AuSyntax }
pub struct SyntaxAccess { /* codec, piste, source d'AU, base */ }
impl SyntaxAccess { pub fn codec(&self) -> Codec; pub fn frame(&self, decode_idx: u32) -> Result<FrameSyntax, SyntaxError>; }
pub trait MediaFile { /* … */ fn syntax(&self, video: u32) -> Option<Arc<SyntaxAccess>> { None } }   // TsMedia et EsMedia le rendent
```

- **`au_syntax`** :
  1. un contexte neuf lit, en mode rapide et **dans l'ordre des `serial`**, tous les jeux de `params` (c'est l'ordre de réception : un PPS est lu sous le SPS de son `dep`, puis le SPS redéfini le remplace) ;
  2. la 1re unité de tranche de l'AU donne l'identifiant de PPS, donc le SPS et le VPS : `set_sei_sps` reçoit ce SPS (D10) ;
  3. les unités de l'AU sont lues dans l'ordre en `TreeRecorder` ⇒ `units` ;
  4. `active` : pour chaque jeu référencé, la ligne de plus grand `serial` de cet identifiant ; son arbre est relu dans un contexte qui ne contient que son `dep`. MPEG-2 : la ligne `Mpeg2Sequence` et la ligne `Mpeg2Gop` de plus grand `serial`.
- **`SyntaxAccess::frame`** : `entry(decode_idx)`, `read_au`, `param_sets_at(piste, decode_idx)`, `au_syntax`. Rien n'est gardé entre deux appels.
- **Correspondance avec le fichier** : en ES brut, octet du fichier = début de l'entrée + `AuUnit::offset` + octet dans l'unité. En TS, la vue hexadécimale montre les octets de l'ES (`FrameSyntax::au`) ; la position de chaque octet dans les paquets relève de la fenêtre de paquets (M10).

- [ ] **Step 1 : Tests qui échouent** :
  - `#[covers("SYN.TREE.01")] hevc_left_tree_has_vps_sps_pps_of_the_first_slice` (`es_hevc`, image 0 et image 137) : `active` = 3 jeux, genres `[Vps, Sps, Pps]`, identifiants égaux à ceux que cite la 1re tranche (`slice_pic_parameter_set_id` ⇒ `pps_seq_parameter_set_id` ⇒ `sps_video_parameter_set_id`, relus dans les arbres) ;
  - `#[covers("SYN.TREE.01")] right_tree_lists_every_nal_in_stream_order` : sur 10 images de `es_hevc`, `es_h264` et `es_mpeg2`, `units` a les mêmes types, dans le même ordre, que `annexb_units` sur les octets de l'AU, et que les unités du paquet correspondant chez `trace_headers` ;
  - `#[covers("SYN.TREE.02")] every_unit_sums_to_its_size` : pour toutes les unités de 50 images de chaque ES du corpus, `leaf_bits() == 8 × taille désemballée` ;
  - `redefined_sps_shows_the_set_in_force_at_each_image` (Review Focus 1) : ES H.264 fabriqué, SPS 0 en 1280×720 à l'IDR 0, redéfini en 640×360 à l'IDR 10 (PPS non renvoyé) ⇒ `frame(9)` : SPS actif de `pic_width_in_mbs_minus1 == 79`, `decode_idx == 0` ; `frame(10)` et `frame(15)` : `39`, `decode_idx == 10` ; puis `frame(3)` de nouveau : `79` ; le PPS actif de `frame(15)` a le `serial` d'origine ;
  - `pps_tree_is_read_under_the_sps_of_its_reception` : PPS à `transform_8x8_mode_flag` reçu sous un SPS 4:2:0, SPS redéfini en 4:4:4 ensuite ⇒ l'arbre du PPS garde 8 `pic_scaling_list_present_flag` ;
  - `frame_without_parameter_sets_is_not_interpretable` : `interpretable == false`, `active` vide, `units` présentes, 1re tranche à `stage Start` ;
  - `truncated_nal_gives_a_partial_tree` (`#[covers("SYN.ROBUST.01")]`) : dernière unité d'une image coupée ⇒ son arbre a `End::Truncated`, une faute `syn-unit-truncated`, les feuilles lues, et les autres unités sont entières ;
  - `ts_and_es_give_the_same_trees` : `frame(n)` de `h264_720p_closed` (TS) et de `es_h264` (son ES) rendent les mêmes `units` et `active` (nœuds égaux) pour 20 images ;
  - `mpeg2_left_tree_has_sequence_and_last_gop` (`es_mpeg2`, image 20) : `active` = séquence (`sequence_header`, `sequence_extension`, et `sequence_display_extension` si le flux en a) et le GOP de l'image 13 ;
  - `unknown_frame_is_an_error`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-es -p ma-open` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter.**
- [ ] **Step 4 : Mutation** — dans `param_sets_at`, retirer la condition `decode_idx ≤ N` (dernier jeu du fichier) ⇒ `redefined_sps_shows_the_set_in_force_at_each_image` échoue sur `frame(9)` ; rétablir.
- [ ] **Step 5 : PASS** — même commande.
- [ ] **Step 6 : Commit** : `feat(ma-open): arbres syntaxiques d'une image à la demande (paramètres en vigueur, unités de l'image, correspondance bits/octets), pour TS et ES brut`.

---

### Task 13 : Données Séquence/Image — POC calculé, structure, timecode, AFD

**Files:**
- Create: `crates/ma-h264/src/{poc.rs,info.rs}`, `crates/ma-h265/src/{poc.rs,info.rs}`, `crates/ma-mpeg2v/src/info.rs`
- Modify: `crates/ma-core/src/syntax.rs`, `crates/ma-es/src/syntax.rs`, `crates/ma-open/src/syntax.rs`, `crates/ma-testkit/src/oracle.rs` (`ffprobe_video_stream`), `crates/ma-open/tests/syntax.rs`

**Interfaces:**
- Consumes : `SyntaxContext`, `units`, `StoredParam` (Tâche 12) ; `Sps`, `SliceHeader`, `SeiInfo`, `Sequence`, `Unit` des trois crates.
- Produces (`ma-core`) :

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct Ratio { pub num: u32, pub den: u32 }
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum Scan { Progressive, Interlaced, Unknown }
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum Chroma { Monochrome, C420, C422, C444 }
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeqInfo { pub codec: Codec, pub profile: Interp, pub level: Option<Interp>, pub tier: Option<Interp>,
    /** Rognage appliqué. */ pub width: u32, pub height: u32, pub coded_width: u32, pub coded_height: u32,
    pub frame_rate: Option<Ratio>, pub scan: Scan, pub sar: Option<Ratio>, pub dar: Option<Ratio>, pub chroma: Chroma,
    pub bit_depth_luma: u8, pub bit_depth_chroma: u8, /** HEVC. */ pub ctb_size: Option<u16> }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PicStructure { Frame, TopField, BottomField, FieldPair, Mbaff }
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PicInfo { pub picture: PictureType, /** H.264 et HEVC. */ pub nal_unit_type: Option<u8>, pub nal_unit_name: Option<&'static str>,
    /** MPEG-2. */ pub temporal_reference: Option<u16>, pub structure: PicStructure, pub scan: Scan, pub slices: u32,
    /** HEVC ; 1 sans tiles. */ pub tiles: Option<u32>, pub params: Vec<ParamKind>, pub timecode: Option<Timecode>, pub afd: Option<u8> }
```

- Produces (crates de norme) :

```rust
// ma-h264
pub fn seq_info(sps: &Sps) -> SeqInfo;
#[derive(Default)] pub struct PocState { /* prevPicOrderCntMsb, prevPicOrderCntLsb, prevFrameNum, prevFrameNumOffset, mmco5 précédent */ }
pub struct Poc { pub top: Option<i32>, pub bottom: Option<i32> }
impl Poc { pub fn value(&self) -> i32; }                            // min des champs présents
impl PocState { /// 1re tranche d'une image (une AU) ; exige `sh.stage ≥ Picture`.
                pub fn next(&mut self, sps: &Sps, nal_unit_type: u8, nal_ref_idc: u8, sh: &SliceHeader) -> Poc; }
// ma-h265
pub fn seq_info(sps: &Sps, vps: Option<&Vps>) -> SeqInfo;
#[derive(Default)] pub struct PocState { /* prevTid0 : lsb et msb ; première image vue */ }
impl PocState { pub fn next(&mut self, sps: &Sps, nal_unit_type: u8, temporal_id: u8, sh: &SliceHeader) -> i32; }
// ma-mpeg2v
pub fn seq_info(seq: &Sequence) -> SeqInfo;
```

- Produces (`ma-es`, `ma-open`) :

```rust
// ma-es
pub struct AuData { pub seq: Option<SeqInfo>, pub pic: PicInfo }
pub fn au_data(codec: Codec, au: &[u8], params: &[StoredParam<'_>]) -> AuData;      // mode rapide
pub struct PocWalker { /* contexte et état de POC */ }
impl PocWalker { pub fn new(codec: Codec, params: &[StoredParam<'_>]) -> PocWalker;
                 /// POC de l'entrée (plus petit des deux champs d'une paire) ; `None` si l'image n'est pas interprétable ou en MPEG-2.
                 pub fn next(&mut self, au: &[u8]) -> Option<i32>; }
// ma-open
pub const MAX_POC_WALK: u32 = 4_096;
pub struct SeqStats { pub frames: u32, /** 90 kHz ; `None` sans horodatage ni fréquence d'images. */ pub duration: Option<i64>,
                      pub mean_bps: Option<u64> }
pub struct FrameData { pub entry: FrameEntry, /** Octets de l'entrée. */ pub size: u32, pub poc: Option<i32>, pub pic: PicInfo,
                       pub seq: Option<SeqInfo> }
impl SyntaxAccess { pub fn data(&self, decode_idx: u32) -> Result<FrameData, SyntaxError>;
                    pub fn stats(&self) -> Result<SeqStats, SyntaxError>; }
```

- **POC H.264** (§8.2.1), pour la 1re tranche de chaque image :

```text
IDR (nal_unit_type 5) : prevMsb = prevLsb = 0 ; prevFrameNumOffset = 0.
Si l'image de référence précédente portait un MMCO 5 : prevMsb = 0, prevLsb = (c'était un champ bas) ? 0 : son TopFieldOrderCnt
  après remise à zéro (tempPicOrderCnt soustrait) ; prevFrameNumOffset = 0.
Type 0 : Max = 1 << log2_max_lsb
  msb = prevMsb + Max  si lsb < prevLsb et prevLsb − lsb ≥ Max / 2
      = prevMsb − Max  si lsb > prevLsb et lsb − prevLsb > Max / 2
      = prevMsb        sinon
  image entière : top = msb + lsb ; bottom = top + delta_pic_order_cnt_bottom
  champ haut : top = msb + lsb ; champ bas : bottom = msb + lsb
  si nal_ref_idc ≠ 0 : prevMsb = msb, prevLsb = lsb
Types 1 et 2 : FrameNumOffset = 0 (IDR) ; prevFrameNumOffset + MaxFrameNum si prevFrameNum > frame_num ; sinon prevFrameNumOffset
Type 1 : n = offset_for_ref_frame.len() ; abs = (n ≠ 0) ? FrameNumOffset + frame_num : 0 ; si nal_ref_idc = 0 et abs > 0 : abs −= 1
  expected = (abs > 0) ? ((abs − 1) / n) × Σ offset_for_ref_frame + Σ offset_for_ref_frame[0 ..= (abs − 1) % n] : 0
  si nal_ref_idc = 0 : expected += offset_for_non_ref_pic
  image : top = expected + delta_poc[0] ; bottom = top + offset_for_top_to_bottom_field + delta_poc[1]
  champ haut : top = expected + delta_poc[0] ; champ bas : bottom = expected + offset_for_top_to_bottom_field + delta_poc[0]
Type 2 : t = (IDR) ? 0 : 2 × (FrameNumOffset + frame_num) − (nal_ref_idc = 0 ? 1 : 0) ; top = bottom = t (le champ présent seul)
Après chaque image : prevFrameNum = frame_num ; prevFrameNumOffset = FrameNumOffset.
```

- **POC HEVC** (§8.3.1) :

```text
IDR, BLA, ou première image vue par l'état (D8) : msb = 0.
Sinon, avec prevLsb et prevMsb de la dernière image de TemporalId 0 qui n'est ni RASL, ni RADL, ni de sous-couche non référence
  (types 0, 2, 4, 6, 8, 10, 12, 14) : même règle de msb que le type 0 de H.264, Max = 1 << log2_max_poc_lsb.
POC = msb + slice_pic_order_cnt_lsb (0 pour un IDR). Mise à jour de prevTid0 si l'image en est une.
```

- **`SyntaxAccess::data`** : `au_data` pour `pic` et `seq` ; POC : `r` = la dernière entrée ≤ `decode_idx` dont `rap != RapKind::None` (0 à défaut) ; si `decode_idx − r ≥ MAX_POC_WALK`, `poc = None` ; sinon un `PocWalker` construit avec `param_sets_at(r)` lit les entrées de `r` à `decode_idx`. Le dernier parcours est gardé (un seul, sous verrou) : une demande pour une image plus loin dans le même parcours le prolonge au lieu de repartir.
- **`PicInfo`** : `structure` = `FieldPair` pour une entrée de deux AU, `Mbaff` si le SPS a `mbaff` et la tranche `field_pic == false`, sinon selon la tranche ou `picture_structure`. `scan` : H.264 `frame_mbs_only` ⇒ `Progressive`, sinon `Interlaced` ; HEVC selon `progressive_source` et `interlaced_source` (`Unknown` si les deux ou aucun) ; MPEG-2 `progressive_frame`. `timecode` et `afd` : des SEI ou du GOP et des données utilisateur de l'entrée ; en MPEG-2, le timecode est celui du GOP de l'entrée s'il y en a un (sinon `None`).
- **`SeqInfo`** : H.264 largeur = 16 × `width_mbs` − rognage, hauteur = 16 × (2 − `frame_mbs_only`) × `height_map_units` − rognage ; fréquence = `time_scale / (2 × num_units_in_tick)` ; HEVC fréquence = `vui_time_scale / vui_num_units_in_tick` (VUI, sinon VPS) ; DAR = SAR × largeur / hauteur, réduit ; MPEG-2 : DAR de `aspect_ratio_information`, SAR déduit. `stats` : `frames` = entrées publiées ; `duration` = dernier PTS − premier + une durée d'image (TS), ou `frames / frame_rate` (ES brut avec fréquence) ; `mean_bps` = octets des entrées × 8 / durée.

- [ ] **Step 1 : Tests qui échouent** :
  - `poc_type0_follows_lsb_and_wraps` : `log2_max_lsb = 4`, lsb successifs (référence) `0, 8, 14, 2, 6` ⇒ POC `0, 8, 14, 18, 22` ; une image non référence de lsb `12` insérée juste après celle de lsb `2` vaut `12` (recul de msb), et l'image de lsb `6` qui la suit vaut toujours `22` ;
  - `poc_type0_field_pair_and_bottom_delta` : image à `delta_pic_order_cnt_bottom = 1` ⇒ `top 4, bottom 5`, `value() == 4` ; champ haut puis champ bas de lsb 6 et 7 ;
  - `poc_type1_cycle` : `offset_for_ref_frame = [2, 4]`, `offset_for_non_ref_pic = −1`, images de référence de `frame_num` 0, 1, 2, 3 ⇒ `0, 2, 6, 8` ; non référence après la 3e ⇒ valeur calculée à la main dans le test ;
  - `poc_type2_is_twice_frame_num` : référence `frame_num` 3 ⇒ 6 ; non référence `frame_num` 4 ⇒ 7 ; bouclage de `frame_num` (Max 16 : 15 puis 0) ⇒ 30 puis 32 ;
  - `poc_resets_after_mmco5` ; `poc_resets_at_idr` ;
  - `hevc_poc_wraps_and_ignores_non_tid0` : Max 16 ; lsb `0, 8, 15` (TemporalId 0), puis `3` ⇒ 19 ; une RASL_N de lsb 12 après un CRA de lsb 2 pris comme première image ⇒ −4 ;
  - `poc_order_equals_presentation_order_on_corpus` : pour chaque fichier H.264 et HEVC du corpus et chaque séquence (d'un point de reprise de l'index au suivant, en ordre de décodage), trier les entrées par `data(i).poc` donne l'ordre de `pres_idx` ; `hevc_720p_open_gop` compris (RASL avant leur CRA) ;
  - `#[covers("DATA.SEQ.01")] sequence_data_of_the_reference_ts` (`uhd_big`, message explicite s'il est absent) : `profile == Name("Main 10")`, `level == Some(Msg(Label { id: "syn-level", args: [5, 1] }))`, `tier == Some(Name("Main"))`, `3840×2160`, `frame_rate == Some(Ratio { 50, 1 })`, `Scan::Progressive`, `sar == Some(Ratio { 1, 1 })`, `dar == Some(Ratio { 16, 9 })`, `Chroma::C420`, 10 bits, `ctb_size == Some(64)` ; `stats().frames` et `duration` égaux à `ffprobe` (1 000 images) ;
  - `#[covers("DATA.SEQ.01")] sequence_data_match_ffprobe` : `h264_720p_closed`, `h264_1080p_crop_top` (hauteur 1080 et non 1088), `h264_1080i_mbaff`, `hevc_720p_main10`, `mpeg2_576i_closed` ⇒ largeur, hauteur, SAR, DAR, fréquence, profil, niveau, format de pixel et ordre des champs de `ffprobe_video_stream` ; `tier` et `ctb_size` valent `None` hors HEVC ;
  - `#[covers("DATA.PIC.01")] picture_data_of_a_frame` : pour 10 images de `h264_720p_closed` et de `hevc_720p_open_gop`, `size` = taille de l'AU (`AuInfo::size`), `picture` et `nal_unit_type` = ceux de l'index, `slices` = nombre d'unités de tranche de l'arbre, `params` = jeux présents dans l'entrée ; `#[covers("DATA.PIC.01")] picture_data_change_with_the_frame` (deux images voisines de types différents) ;
  - `field_pair_entry_has_both_fields` (Review Focus 5) : ES H.264 PAFF fabriqué et `mpeg2_576i_closed` s'il a des images de champ, sinon ES MPEG-2 fabriqué ⇒ `structure == FieldPair`, `poc` = plus petit des deux champs, `slices` = somme des deux ;
  - `mbaff_structure` (`h264_1080i_mbaff`) : `Mbaff`, `Scan::Interlaced` ;
  - `mpeg2_picture_has_temporal_reference_and_gop_timecode` ;
  - `poc_walk_is_bounded` : flux fabriqué de 5 000 images sans point de reprise après la première ⇒ `data(4_500).poc == None`, `data(100).poc == Some(_)` ;
  - `poc_walk_is_reused_forward` : `data(40)` puis `data(41)` ⇒ une seule lecture d'AU pour le second (compteur de lectures de la source).
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-h264 -p ma-h265 -p ma-mpeg2v -p ma-es -p ma-open` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter.**
- [ ] **Step 4 : Mutation** — dans `ma-h265/src/poc.rs`, forcer `msb = prevMsb` ⇒ `hevc_poc_wraps_and_ignores_non_tid0` échoue ; rétablir. Si `poc_order_equals_presentation_order_on_corpus` passe encore sous cette mutation (aucun bouclage dans le corpus), le noter dans `10-mesures-m4.md` §4 : seuls les tests synthétiques prouvent le bouclage.
- [ ] **Step 5 : PASS** — même commande.
- [ ] **Step 6 : Commit** : `feat: données Séquence/Image tirées de la syntaxe (profil, niveau, résolution rognée, fréquence, SAR/DAR, structure, timecode, AFD) et POC calculé à la demande depuis le point de reprise`.

---

### Task 14 : Grilles de tranches et de tiles

**Files:**
- Create: `crates/ma-h264/src/grid.rs`, `crates/ma-h265/src/grid.rs`, `crates/ma-mpeg2v/src/grid.rs`
- Modify: `crates/ma-core/src/syntax.rs`, `crates/ma-es/src/syntax.rs`, `crates/ma-open/src/syntax.rs`, `crates/ma-h265/tests/conformance.rs`

**Interfaces:**
- Consumes : `Sps`, `Pps`, `Tiles`, `SliceHeader`, `Sequence` ; `au_data` (Tâche 13).
- Produces (`ma-core`) :

```rust
/// Suite de blocs d'une même ligne : colonnes `x0..x1` de la ligne `y`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct BlockRun { pub y: u32, pub x0: u32, pub x1: u32 }
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum SliceShape { /** `runs` couvre la tranche. */ Runs, /** FMO : forme non calculée (D11). */ Fmo,
                                                                    /** MPEG-2 : lignes connues, abscisse de début inconnue. */ Rows }
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceArea { /** Rang dans l'ordre des adresses : S0, S1… */ pub index: u32, pub first_block: u32, pub picture: PictureType,
    /** HEVC : nombre de segments dépendants rattachés. */ pub dependent_segments: u32, /** H.264 FMO. */ pub slice_group: Option<u8>,
    pub runs: Vec<BlockRun> }
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceGrid { /** 16, ou la taille du CTB. */ pub block: u16, pub width_blocks: u32, pub height_blocks: u32,
    /** Champ : les lignes de blocs sont celles de ce champ (hauteur en pixels × 2, lignes d'une parité). */ pub structure: PicStructure,
    pub shape: SliceShape, pub slices: Vec<SliceArea> }
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct PixelRect { pub x: u32, pub y: u32, pub w: u32, pub h: u32 }
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TileGrid { pub ctb: u16, /** Bornes en CTB, de 0 à la largeur : `columns + 1` valeurs. */ pub col_bd: Vec<u32>, pub row_bd: Vec<u32>,
                      /** Taille de l'image décodée, avant rognage. */ pub width: u32, pub height: u32 }
impl TileGrid { pub fn count(&self) -> u32;
                /// Tile `i` (T0, T1… en ordre de balayage) : rectangle en CTB (x, y, w, h) et en pixels, borné à l'image.
                pub fn tile(&self, i: u32) -> Option<(PixelRect /* en CTB */, PixelRect /* en pixels */)>; }
impl SliceGrid { /// Rectangle en pixels de l'image décodée d'une suite de blocs, borné à `(width, height)`.
                 pub fn pixels(&self, run: BlockRun, width: u32, height: u32) -> PixelRect; }
```

- Produces : `ma_h264::slice_grid(sps: &Sps, pps: &Pps, slices: &[SliceHeader]) -> SliceGrid` ; `ma_h265::slice_grid(sps: &Sps, pps: &Pps, slices: &[SliceHeader]) -> SliceGrid` ; `ma_h265::tile_grid(sps: &Sps, pps: &Pps) -> TileGrid` ; `ma_mpeg2v::slice_grid(seq: &Sequence, picture_structure: u8, rows: &[u16]) -> SliceGrid` ; `ma_es::AuData` gagne `pub grids: Vec<SliceGrid>` (une par image codée de l'entrée : 1, ou 2 pour une paire de champs) et `pub tiles: Option<TileGrid>` ; `FrameData` les expose (`data(decode_idx)`).
- **Étendue d'une tranche** : les tranches d'une image sont triées par adresse de début (l'ordre du flux peut différer : ASO) ; une tranche va de son adresse à celle de la suivante, la dernière jusqu'à la fin de l'image. H.264 : adresse = `first_mb_in_slice` × (1 + MBAFF), balayage ligne par ligne. HEVC : l'adresse est en **ordre de balayage des tiles** ; les `runs` sont obtenus en convertissant chaque CTB vers sa position en ligne et colonne (§6.5.1, `CtbAddrTsToRs`) ; un segment dépendant s'ajoute à la tranche qui le précède.
- **Tiles** (§6.5.1) : uniformes, `col_bd[i] = (i × PicWidthInCtbsY) / columns` et `row_bd[j] = (j × PicHeightInCtbsY) / rows` (divisions entières) ; explicites, cumul de `column_width_minus1[i] + 1`, la dernière colonne prenant le reste. Sans tiles : une tile, `col_bd = [0, W]`, `row_bd = [0, H]`.

- [ ] **Step 1 : Tests qui échouent** :
  - `#[covers("IMG.GRID.01")] hevc_four_slices_eight_tiles` (D12 ; en-têtes fabriqués : 1920×1080, CTB 64, soit 30 × 17 CTB, tiles uniformes 4 colonnes × 2 lignes, 4 tranches d'adresses 0, 120, 240, 375) ⇒ `tiles.count() == 8` ; `col_bd == [0, 7, 15, 22, 30]`, `row_bd == [0, 8, 17]` ; `tile(5)` = CTB `(7, 8, 8, 9)`, pixels `(448, 512, 512, 568)` ; `grids[0].slices.len() == 4`, d'index 0 à 3 et de `first_block` `[0, 120, 240, 375]` ; les `runs` de S1 couvrent exactement les tiles T2 et T3 (colonnes 15 à 30, lignes 0 à 8) ; la somme des blocs des 4 tranches vaut 510 ;
  - `hevc_explicit_tiles` : `column_width_minus1 = [9, 4]`, `row_height_minus1 = [5]` sur 30 × 17 ⇒ `col_bd == [0, 10, 15, 30]`, `row_bd == [0, 6, 17]` ;
  - `hevc_dependent_segments_join_their_slice` : 2 tranches, la première suivie de 3 segments dépendants ⇒ 2 `SliceArea`, `dependent_segments == 3` ;
  - `h264_raster_slices` : 1280×720 (80 × 45 MB), `first_mb` 0, 1 200, 2 440 ⇒ S0 lignes 0 à 14 entières ; S1 de (0, 15) à (39, 30) ; S2 de (40, 30) à la fin ; `pixels(BlockRun { y: 30, x0: 40, x1: 80 }, 1280, 720) == PixelRect { x: 640, y: 480, w: 640, h: 16 }` ;
  - `h264_aso_slices_are_sorted_by_address` : tranches reçues dans l'ordre 1 200, 0 ⇒ S0 commence en 0 ;
  - `h264_mbaff_doubles_the_address` ; `h264_fmo_gives_addresses_without_runs` (`shape == Fmo`, `slice_group` renseigné, `runs` vide) ;
  - `field_pair_gives_two_grids` (Review Focus 5) : paire de champs 720×576 ⇒ 2 grilles de 45 × 18 MB, structures `TopField` et `BottomField` ; `pixels` d'une ligne de blocs de champ a une hauteur de 32 ;
  - `mpeg2_rows` : 720×576, 36 tranches de lignes 1 à 36 ⇒ `shape == Rows`, 36 `SliceArea`, `runs` = la ligne entière ;
  - `bottom_row_is_clipped_to_the_picture` : 1080 lignes, dernière ligne de CTB ⇒ hauteur en pixels 56 ;
  - (`conformance.rs`) `tiles_conformance_streams_have_consistent_grids` : sur les flux `tiles_uniform` et `tiles_explicit` du manifeste, pour chaque image, la somme des aires des tiles vaut `PicSizeInCtbsY`, et chaque tranche commence au premier CTB d'une tile ou d'une ligne de CTB.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-h264 -p ma-h265 -p ma-mpeg2v -p ma-es -p ma-open` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter.**
- [ ] **Step 4 : PASS** — même commande.
- [ ] **Step 5 : Commit** : `feat: grilles de tranches (H.264, HEVC, MPEG-2) et de tiles (uniformes ou explicites), en blocs et en pixels`.

---

### Task 15 : Contrôle à la demande par l'index (bascule de la règle des 10 %), options d'ouverture

**Files:**
- Modify: `crates/ma-open/src/{syntax.rs,registry.rs,readers.rs,es_file.rs,lib.rs}`, `.config/nextest.toml` (`syntax_check_cancel_under_500ms`)
- Test: `crates/ma-open/tests/syntax.rs`

**Interfaces:**
- Consumes : `framer_with`, `SyntaxLevel`, `EsEvent`, `fault_message` (Tâche 9) ; `RunKind::Syntax`, `message_sink_in`, `RunReporter` (Tâche 10, M3) ; `start_with_syntax` (Tâche 11) ; `ma_tr101290::Launch`.
- Produces :

```rust
pub use ma_tr101290::Launch;
/// Fixé par la mesure de la Tâche 17 (règle des 10 %).
pub const DEFAULT_SYNTAX_LAUNCH: Launch = Launch::WithIndex;
#[derive(Debug, Clone)] pub struct OpenOptions { pub analysis: AnalysisOptions, pub syntax: Launch }
impl Default for OpenOptions { /* AnalysisOptions::default(), DEFAULT_SYNTAX_LAUNCH */ }
impl Registry { pub fn mvp_opts(o: OpenOptions) -> Registry; }      // mvp_with(a) == mvp_opts(OpenOptions { analysis: a, ..default })
pub struct TsReader { pub analysis: AnalysisOptions, pub syntax: Launch }
pub struct EsReader { pub syntax: Launch }
pub struct SyntaxAnalysis { /* base, pistes vidéo, état du fil */ }
impl SyntaxAnalysis {
    pub fn launch(&self) -> Launch;
    /// Lance (ou relance) le contrôle de tout le fichier ; l'analyse précédente est remplacée (M3, D4).
    pub fn check(&self) -> Result<RunId, StoreError>;
    pub fn cancel(&self);
    pub fn info(&self) -> Result<Option<RunInfo>, StoreError>;
    pub fn wait(&self, timeout: Duration) -> Option<RunStatus>;
}
pub trait MediaFile { /* … */ fn syntax_analysis(&self) -> Option<Arc<SyntaxAnalysis>> { None } }
```

- `Launch::WithIndex` ⇒ indexation en `SyntaxLevel::Full`, messages dans l'analyse 0 (indexation) ; `check` reste possible. `Launch::OnDemand` ⇒ indexation en `IndexOnly`, aucun message de syntaxe tant que `check` n'est pas appelé.
- **`check`** (fil `ma-syntax`) : attend la fin de l'indexation (attente annulable) ; `begin_run(RunKind::Syntax, …, octets des entrées)` ; pour chaque piste vidéo, pousse les octets de chaque entrée, de 0 à la dernière, dans un `framer_with(codec, Full)` neuf ; un événement `Fault` dont l'offset tombe dans l'entrée `i` donne le même message qu'en Tâche 11 (`decode_idx = i`, position, PID, paquet, cause si `damaged`), écrit dans `message_sink_in(run)`. Les événements `ParamSet` sont ignorés (déjà en base). Avancement à chaque entrée (`RunReporter::progress`), annulation consultée à chaque entrée, fin `Complete`, `Cancelled` ou `Failed`. `MediaFile::close` annule.

- [ ] **Step 1 : Tests qui échouent** :
  - `default_options_follow_the_default_launch` ;
  - `on_demand_open_has_no_syntax_message_until_check` : flux fautif fabriqué, `Launch::OnDemand` ⇒ index complet, 0 message de famille `Syntax`, `param_sets_at` renseigné ; après `check` et `wait` ⇒ `RunStatus::Complete` et les messages ;
  - `on_demand_messages_equal_index_time_messages` : pour un TS et un ES fautifs fabriqués (SPS à valeur réservée, PPS absent, tranche tronquée, image endommagée par un paquet retiré), les messages de `check` et ceux de l'indexation en `WithIndex` sont égaux champ à champ (identifiant, gravité, sous-famille, `offset`, `pid`, `decode_idx`, `packet`, `cause`, paramètres), `run` mis à part ;
  - `check_twice_replaces_the_first_run` ; `check_reports_progress_to_the_end` (`bytes_done == bytes_total`) ;
  - `syntax_check_cancel_under_500ms` (`serial-timing`, sur `mpts_long` s'il est présent, sinon sur un TS fabriqué de 50 000 images) : `cancel` pendant le contrôle ⇒ état `Cancelled` lisible en moins de 500 ms, messages partiels gardés ;
  - `close_cancels_the_check` ; `check_waits_for_the_index` (lancé pendant l'indexation).
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p ma-open` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter.**
- [ ] **Step 4 : PASS** — Run: `cargo nextest run --workspace` ; Expected : PASS.
- [ ] **Step 5 : Commit** : `feat(ma-open): contrôle de syntaxe à la demande par l'index (même découpeur, mêmes messages, annulable avec progression), options d'ouverture`.

---

### Task 16 : Flux corrompus du corpus et fuzzing différentiel

**Files:**
- Create: `fuzz/fuzz_targets/{syn_h264.rs,syn_hevc.rs,syn_mpeg2.rs}`
- Modify: `xtask/src/{corpus.rs,fuzz.rs}`, `corpus/manifest.toml`, `crates/ma-testkit/src/corpus.rs` (`syntax_expect`), `fuzz/Cargo.toml`, `crates/ma-open/tests/syntax.rs`

**Interfaces:**
- Consumes : `SyntaxAccess::frame`, messages de la Tâche 11, `Context::parse` des trois crates.
- Produces :
  - fichiers générés, dérivés octet à octet (aucun réencodage) :
    - `syn_sps_reserved` (`syn_sps_reserved.h264`, dérivé de `es_h264`) : dans **chaque** SPS, les 2 bits de poids faible du 3e octet de l'unité (`reserved_zero_2bits`) mis à `11` ;
    - `syn_nal_truncated` (`syn_nal_truncated.hevc`, dérivé de `es_hevc`) : le PPS de la 1re image réduit à ses 3 premiers octets ;
    - `syn_ts_sps_reserved` (`.ts`, dérivé de `h264_720p_closed`) : même modification que `syn_sps_reserved`, appliquée dans les paquets TS sans changer leur nombre ;
  - manifeste : `features = ["syntax_error"]` et `[[file.syntax]] id, value, frame, offset` (liste **exhaustive** des messages de famille `Syntax` attendus) ; `ma-testkit` : `CorpusEntry::syntax_expect() -> &[SyntaxExpected { id: String, value: i64, frame: u32, offset: u64 }]` ;
  - cibles de fuzzing `syn_h264`, `syn_hevc`, `syn_mpeg2`, ajoutées à `xtask/src/fuzz.rs::TARGETS` (12 cibles) ; amorces : unités tirées des ES du corpus et des flux de conformité.
- **Cible `syn_*`** : le 1er octet choisit `whole` et la présence d'un contexte amorcé (jeux d'un flux du corpus) ; le reste est découpé en unités (`annexb` ; sans code de début, une seule unité). Chaque unité est lue dans deux contextes jumeaux, l'un en `Fast`, l'autre en `TreeRecorder`. Invariants : mêmes `Parsed` (unité, fautes, `end`) ; feuilles de l'arbre contiguës, croissantes, sans recouvrement ; `leaf_bits() ≤ 8 × taille` avec égalité si `End::Complete` ; chaque faute désigne une feuille ou un groupe existant ; `stream_bit` croissant ; aucune panique.

- [ ] **Step 1 : Tests qui échouent** :
  - `#[covers("SYN.ERR.01")] reserved_sps_value_is_marked_and_reported` (`syn_sps_reserved`) : l'arbre de `frame(0)` a la feuille `reserved_zero_2bits` de valeur 3 avec `error` = la règle `syn-h264-sps-reserved-zero`, dont `clause == "H.264 §7.4.2.1.1"` ; le rapport contient **un seul** message de famille `Syntax` (10 SPS identiques dans le fichier), d'identifiant `syn-h264-sps-reserved-zero`, `value == 3`, `decode_idx == Some(0)`, `offset` = celui du manifeste (3e octet du premier SPS) ; les 250 images restent indexées comme dans `es_h264` (mêmes `FrameEntry`) ;
  - `#[covers("SYN.ERR.01")] reserved_sps_value_in_a_ts` (`syn_ts_sps_reserved`) : même message, avec `pid`, `packet` et l'offset du paquet ;
  - `#[covers("SYN.ROBUST.01")] truncated_nal_gives_partial_tree_and_message` (`syn_nal_truncated`) : `frame(0)` : l'arbre du PPS a `End::Truncated` et ses feuilles lues ; un message `syn-unit-truncated` à l'image 0 ; les images qui citent ce PPS donnent un seul `syn-not-interpretable` ou `syn-hevc-slice-pps-missing` (D4 c) ; l'index a toujours 250 entrées ;
  - `corrupted_corpus_messages_equal_the_manifest` : pour chaque fichier `syntax_error`, les messages de famille `Syntax` égalent `syntax_expect()`, sans manque ni surplus ;
  - (`xtask`) `fuzz_targets_match_directory` (12 cibles) ; `syn_targets_are_seeded_from_units`.
- [ ] **Step 2 : Vérifier l'échec** — Run: `cargo nextest run -p xtask -p ma-open -p ma-testkit` ; Expected : FAIL.
- [ ] **Step 3 : Implémenter** les générateurs, `cargo xtask corpus gen`, les cibles.
- [ ] **Step 4 : PASS** — même commande ; puis `cargo xtask fuzz --secs 20` ; Expected : 12 cibles sans plantage.
- [ ] **Step 5 : Mutation du fuzzing** — dans `ma-h264/src/sps.rs`, ne signaler `syn-h264-sps-bit-depth` que si l'enregistreur est un arbre (condition factice) ⇒ `fast_and_tree_agree` (proptest) échoue, et `cargo xtask fuzz --target syn_h264 --secs 60` trouve l'écart ; rétablir.
- [ ] **Step 6 : Commit** : `test: flux à syntaxe corrompue du corpus (valeur réservée, NAL tronquée), messages attendus au manifeste, fuzzing différentiel rapide/détaillé des trois lecteurs`.

---

### Task 17 : Mesures (règle des 10 %), bascule, statuts et feuille de route

**Files:**
- Create: `docs/10-mesures-m4.md`
- Modify: `crates/ma-ts/examples/index_bench.rs` (`--syntax full|index`, compteurs), `crates/ma-open/src/syntax.rs` (`DEFAULT_SYNTAX_LAUNCH` selon la mesure), `requirements/mvp/{syntaxe,donnees,image}.yaml` (statuts, D1), `docs/05-feuille-de-route-mvp.md`

**Interfaces:**
- Consumes : `IndexOptions::syntax`, `SyntaxAnalysis`, `SyntaxAccess`, `uhd_big`, `mpts_long`.
- Produces : `index_bench --syntax full|index` ⇒ champs JSON ajoutés `syntax` (niveau), `syntax_messages`, `param_sets` ; `docs/10-mesures-m4.md`.

- [ ] **Step 1 : Référence d'avant M4** — `git worktree add target/bench/m4/base c988648`, puis `cargo build --release -p ma-ts --example index_bench` dans ce dossier (binaire `base`). Binaire `m4` : même commande sur la branche. Les deux sont construits **avant** les séries ; aucune compilation pendant une série.
- [ ] **Step 2 : Règle des 10 %** (D14 ; méthode de 09 §1.1) : trois configurations, `base`, `m4 --syntax index`, `m4 --syntax full` ; `uhd_big` puis `mpts_long` ; une chauffe hors mesure ; séries alternées (`base index full` aux exécutions impaires, `full index base` aux paires), 5 exécutions chacune ; `MA_WORK_DIR=target/work` ; charge sur 1 min < 1,5 avant chaque exécution, `uptime` et `top` relevés dans `machine.log`. **Surcoût** d'une configuration = médiane de son `index_ms` / médiane de `base` − 1. `full` ≤ 10 % sur les deux fichiers ⇒ `DEFAULT_SYNTAX_LAUNCH = Launch::WithIndex` ; sinon `Launch::OnDemand`, constante changée avec un renvoi vers 10 §1, et les tests qui supposaient `WithIndex` le demandent explicitement, sans affaiblissement (comme en 09 §1.3). Si `index` dépasse 10 % : profiler (`perf record` sur `index_bench`), consigner où va le coût, et arrêter pour consulter le porteur (D14).
- [ ] **Step 3 : Contrôle à la demande** : `SyntaxAnalysis::check` sur `uhd_big` et `mpts_long` (3 exécutions) ⇒ durée, latence d'annulation (< 500 ms), comparée à l'indexation. Mesuré quel que soit le résultat de l'étape 2.
- [ ] **Step 4 : Accès à la demande** : sur `uhd_big`, pour 200 images tirées au hasard (graine fixe) puis 200 pas consécutifs : durée de `frame`, de `data` (POC compris, parcours froid et parcours prolongé) ⇒ p50, p95, max. Valeurs données à titre d'information pour M5 (aucune exigence ne les borne) ; un p95 au-delà de 100 ms est inscrit dans les reports de 05.
- [ ] **Step 5 : Mémoire et disque** : `vm_hwm_kb` et `db_bytes` de `full` face à `base` sur les deux fichiers ; nombre de lignes `param_sets` ; PERF.INDEX.02 (< 200 Mo) vérifié.
- [ ] **Step 6 : Fuzzing long** (SYN.ROBUST.01) : `cargo xtask fuzz --secs 600` pour `syn_h264`, `syn_hevc`, `syn_mpeg2`, `es_h264`, `es_hevc`, `es_mpeg2` ⇒ aucune panique ; exécutions et couverture relevées.
- [ ] **Step 7 : Rédiger `10-mesures-m4.md`** sur le modèle de 09 :
  - verdict ;
  - §1 règle des 10 % (protocole, tableau des `index_ms`, médianes, max/min, surcoûts, décision appliquée) ;
  - §2 contrôle à la demande ;
  - §3 accès à la demande (arbres, données, POC) ;
  - §4 exactitude : liste finale des flux de conformité et leur couverture, écarts consignés avec `trace_headers` (table des `GAPS` et des `trace_gap`, chacun avec sa justification), exceptions de la garde d'index, flux corrompus, limite du test d'ordre des POC ;
  - §5 mémoire et disque ;
  - §6 fuzzing ;
  - §7 limites : D7, D8, D10, D11, D12, extensions non lues, MPEG-1, vue hexadécimale d'un TS en octets d'ES ;
  - §8 décisions prises pendant l'exécution ;
  - §9 machine, séries et fichiers bruts (`target/bench/m4/`).
- [ ] **Step 8 : Statuts et feuille de route** : D1 appliquée dans les trois fichiers d'exigences. Dans 05 : État `| **M4** | Implémenté (branche mvp/m4-syntaxe-video) ; mesures dans 10-mesures-m4.md ; contrôle de syntaxe : <avec l'indexation / à la demande> (10 §1). |`, la ligne « M4 à M7 » devient « M5 à M7 » ; les 4 lignes de « Reports de M2a vers M4 » sont barrées avec leur renvoi (Tâche 1 : `nal_bit`, groupe imbriqué ; Tâche 3 : `pic_order_cnt_type` ; Tâche 9 : double désemballage) ; nouvelle section « Reports de M4 » : fichier décodable à tiles pour IMG.GRID.01 `ui` (M6, D12), FMO et abscisse des tranches MPEG-2 (M11, D11), position des octets d'une unité dans les paquets TS (M10), taille d'image du `Navigator` par séquence désormais possible avec `SeqInfo` (M5, report de M1 T4), et tout p95 de l'étape 4 au-delà de 100 ms.
- [ ] **Step 9 : Vérifier la garde** — Run: `cargo xtask ci` ; Expected : vert ; couverture ≥ 90 % pour `ma-h264`, `ma-h265`, `ma-mpeg2v` et les crates touchées ; dans `target/trace/matrix.md`, SYN.TREE.03, SYN.TREE.04 et SYN.ROBUST.01 ✓, et SYN.TREE.01, SYN.TREE.02, SYN.ERR.01, IMG.GRID.01, DATA.SEQ.01, DATA.PIC.01 couvertes au niveau `unit`.
- [ ] **Step 10 : Commit** : `docs: mesures de M4 (surcoût du contrôle de syntaxe face à la règle des 10 %, contrôle et arbres à la demande, exactitude contre trace_headers, fuzzing), lancement, statuts, feuille de route`.
