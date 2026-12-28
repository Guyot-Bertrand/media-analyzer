# M8f — timing et buffers vidéo : plan de mise en œuvre

> **Pour les agents d'exécution :** SOUS-COMPÉTENCE REQUISE : superpowers:subagent-driven-development (recommandé) ou superpowers:executing-plans, tâche par tâche. Les étapes se cochent (`- [ ]`).

**Objectif :** montrer dans un onglet Timing la dérive des horodatages, l'occupation des buffers du décodeur de référence et la liste des défauts expliqués, sur un axe commun.

**Architecture :** deux crates pures. `ma-timing` : instants d'arrivée, tronçons, courbes de dérive, règles d'horodatage, épisodes. `ma-buffer` : modèles T-STD, CPB, DPB et VBV, calculés par événements en entiers. `ma-open` les alimente par deux analyses : `Timing` (index et PCR seulement, sans relire le fichier) et `Buffers` (une passe sur le fichier, à la demande). `ma-store` garde des courbes réduites en minimum et maximum, et des points de reprise pour recalculer une fenêtre courte. Le moteur expose les séries ; l'interface les dessine avec uPlot.

**Pile :** Rust 2024, React + TS, uPlot, Fluent, Vitest, Playwright. **Aucune dépendance nouvelle.** FFmpeg avec libx264 et libx265 pour le corpus et les oracles.

**Spec :** `docs/superpowers/specs/2026-12-25-m8f-timing-buffers-design.md` (validée le 2026-12-25). Exigences : `requirements/m8/timing-buffers.yaml` (34, dont `PERF.TIMING.01` en draft). Maquettes : `docs/design/HANDOFF.md`, section M8f.

**Point de départ :** plan écrit le 2026-12-25 pendant M8d. **Recalé le 2026-12-27** sur `main` à 4ccc8386 (M8e fusionné en local, version 0.9.1). Les tâches ci-dessous portent déjà les corrections (paragraphes « Recalage ») ; les conflits et décisions sont dans la section « Recalage », en fin de plan, qui l'emporte en cas d'écart. Les numéros de ligne ne sont que des repères.

## Contraintes globales

- Branche `feat/m8f`, créée depuis `main` (4ccc8386). **Ni poussée ni version pour M8e et M8f** : la version complète (0.10.0 proposée) sort à la fin de **M8g** (décision du porteur). Ni fusion, ni étiquette, ni publication sans son accord.
- **Garde de charge** : la machine du porteur s'est figée le 2026-12-27. Toute commande lourde (compilation, tests, corpus, fuzz, mesures, CI, paquets) passe par `systemd-run --user --scope -p CPUQuota=900% -p MemoryMax=18G -p MemorySwapMax=0 -p TasksMax=6000 nice -n 10 timeout <s> <commande>`. Les commandes des tâches sont écrites sans ce préfixe pour rester lisibles ; il est toujours dû. Une mesure et sa référence se prennent sous la même garde.
- **Jamais de vert sans jugement** : un état vert demande que toutes les règles actives et applicables aient été jugées ; sinon neutre, avec le nombre de règles non jugées et la raison. Une règle coupée par l'utilisateur ou sans objet ne bloque pas le vert. Rien à comparer (« sans objet ») n'est pas une comparaison impossible (« non jugé »).
- **La vraie cause, et l'action** : quand quelque chose manque, attend ou échoue, l'interface et l'export disent pourquoi et proposent le bouton utile. Fichier réécrit pendant la passe : tous ses résultats sont caducs, « Rouvrir », pas « Relancer ».
- **MP4 et fMP4 distants (HLS et DASH en fMP4 compris)** : aucune passe qui lit le média ne part seule (décision du porteur en M8e) ; la raison et un bouton de lancement.
- **Préférences** : un défaut n'est jamais enregistré comme un choix ; un choix par panneau (`PanelChoices`, `shownHidden`).
- `unsafe_code = "forbid"` hors de `ma-ffmpeg` ; GPL-3.0-or-later. `ma-timing` et `ma-buffer` ne dépendent que de `ma-core` : ni lecture, ni base, ni texte.
- **Le moteur n'émet aucun texte.** `MsgDef`, textes dans `locales/{fr,en}/engine.ftl`, interface dans `ui.ftl`. Français : U+00A0 avant « : », U+202F avant « ; », apostrophe ASCII. `cargo xtask i18n check` vert.
- **Gravité** : obligation non tenue = `Error` ; recommandation = `Warning` ; sinon `Info`. Seule exception : `tim-margin-low` en `Warning` (décision du porteur).
- **Une estimation n'est jamais un verdict** : `Info` seulement, trait pointillé, mot « estimé » partout où la valeur paraît, export compris.
- **Un message par épisode**, jamais un par image.
- **Calcul exact** : entiers (`i128` si besoin), aucun `f32` ou `f64` dans une décision. Les flottants ne servent qu'aux pentes affichées.
- **Entrées hostiles** : aucune panique, boucle ni mémoire sans borne. Annulation en moins de 500 ms.
- Le contrat ne fait que grandir (`contract_only_grows`) ; champs ajoutés optionnels ; régénération dans la même tâche (`MA_BLESS=1 cargo nextest run -p ma-engine contract`, puis `cargo xtask mock record`).
- `index_guard` et `corpus_align` verts. Indexation de `mpts_long` ralentie de 2 % au plus par M8f, comptés depuis 4ccc8386 (protocole de `docs/23-mesures-m8e.md` §6 : `index_bench --syntax index`, 14 tours alternés).
- Interface : deux thèmes, règle de focus unique, 1366 × 768 ; tests d'interface sous `xvfb-run -a` seulement.
- Tests en local, sans Internet, sous `timeout` ; ciblés pendant les tâches ; CI complète à la Tâche 18 seulement. Disque : veille sous 50 Go.
- `#[covers("ID")]` ou `covers("ID", …)` sur chaque test d'exigence. Seule la Tâche 18 passe une exigence à `implemented`.
- Aucune identité réelle, aucun chemin `/home/<utilisateur>`. PDF de normes jamais commités. Commits par chemins explicites, terminés par `Co-Authored-By: <nom du modèle> <noreply@anthropic.com>` : **chaque agent met le nom de son propre modèle**. Les deux zip de `docs/design/m8/export/` restent non suivis.

## Points d'attention pour la revue

1. **PCR et DTS de part et d'autre du bouclage à 33 bits** : la marge reste exacte (Tâche 2, `margin_across_pcr_wrap`).
2. **Fin de fichier sans PCR suivant** : les derniers octets n'ont pas d'instant normatif ; la courbe est extrapolée, rien n'y est jugé (Tâche 2, `tail_after_last_pcr_not_judged`).
3. **PCR répété ou en recul sans discontinuité annoncée** (multiplexeur défectueux) : nouveau tronçon, ni division par zéro ni marge de plusieurs heures (Tâche 2, `equal_or_backward_pcr_opens_segment`).
4. **Changement de vidéo pendant la passe des buffers** : la passe de l'ancienne s'arrête, sa courbe partielle reste ; jamais de courbe d'une vidéo sous le nom d'une autre (Tâches 6 et 14, `other_video_run_kept`, `switch_video_mid_pass`).
5. **Image plus grosse que EB** : elle ne peut pas y tenir ; un message le dit, et la simulation avance au lieu de rester bloquée (Tâche 9, `au_larger_than_eb_does_not_stall`).

## Choix de ce plan

- **P1 · Instant d'arrivée : calcul propre.** `ma_ts::ArrivalClock` lisse et plafonne ; elle ne sert pas ici. `ArrivalMap` part de la table `pcrs` : interpolation entre deux PCR du programme, comptée à l'octet 10 du paquet (dernier bit de `program_clock_reference_base`), sur 188 octets par paquet quel que soit le format. Entre le dernier PCR d'une base et le premier de la suivante : débit de l'intervalle précédent (§2.4.2.3).
- **P2 · La marge ne demande aucune relecture** : `packet_index` + `packet_span` (Tâche 3) donnent le paquet du dernier octet, et `AuInfo.end` l'octet dans ce paquet. L'indexation ne stocke pas l'arrivée.
- **P3 · Axe commun** : temps de décodage écoulé dans le tronçon, tronçons mis bout à bout (`AxisTime`, ticks de 27 MHz). ES brut : temps à la cadence déclarée.
- **P4 · Image arrivée après son DTS** : c'est un assèchement certain de EB. L'analyse `Timing` le signale (`buf-late`), même si la passe des buffers n'a pas tourné. La passe ne signale (`buf-eb-underflow`) que les images arrivées à temps mais encore dans TB ou MB. Jamais deux messages pour la même image.
- **P5 · Avec la méthode par fuite, EB ne déborde jamais** : quand il est plein, les données attendent dans MB. C'est MB qui déborde, et le message le dit. `buf-eb-overflow` n'existe qu'avec les méthodes HRD et `vbv_delay`.
- **P6 · Départ et reprise** : les modèles partent vides, au premier point d'accès dont le PES commence dans le tronçon. Une access unit dont un octet précède ce départ n'est pas jugée. Un contenu initial inconnu ne peut que cacher un débordement, jamais en inventer un.
- **P7 · Épisode** : ouvert au premier défaut, fermé après 1 s de temps de décodage sans défaut, ou à la fin du tronçon. Au plus 1 000 épisodes par règle et par vidéo ; au-delà, compte total seulement, et l'interface le dit.
- **P8 · Seuil changé** : l'analyse `Timing` est relancée (index seulement). La passe des buffers ne dépend pas du seuil.
- **P9 · Tolérance du HRD** : les temps du HRD sont rationnels ; ils sont comptés en ticks de 27 MHz × 2^20, arrondis en faveur du flux. Accord DTS / HRD : écart toléré d'un tick de 90 kHz et de `STAMP_TOLERANCE`, plus une dérive de 100 ppm d'une image à la suivante. H.222.0 §2.4.3.7 admet deux horloges différentes (« within the accuracy of their respective clocks ») et ne borne que celle du programme (30 ppm) : celle du HRD n'a pas de limite écrite (Tâche 11). La simulation du CPB n'a, elle, aucune tolérance : l'annexe C calcule en valeurs réelles, et les comparaisons se font avant tout arrondi.
- **P9 bis · Tolérance de datation** (décision du contrôleur, Tâche 9, tour 1) : une faute doit dépasser ce que la norme permet aux instants eux-mêmes. En ticks de 27 MHz, `ma_core::{PCR_TOLERANCE, STAMP_TOLERANCE}` et `ma_buffer::Tolerance::STREAM` :
  - **313 pour un retard** = 299 + 14. `DTS = (f × td) DIV 300` (éq. 2-12) : le vrai décodage suit 300 × DTS de moins de 300 ticks. PCR à ±500 ns (§2.4.2.3), soit 13,5 ticks, et un demi-tick d'arrondi de l'arrivée. Sert à `buf-late`, `buf-eb-underflow`, `buf-mb-underflow` et à l'instant où `buf-eb-overflow` compte EB (délais du HRD et `vbv_delay` sont aussi en 90 kHz : H.262 C.3.1, note).
  - **14 pour un séjour** (`buf-delay`) : un DTS tronqué ne peut que l'abréger.
  - **27 entre deux arrivées** (deux PCR en sens contraires) : occupation de TB et de MB, durées d'une seconde. En méthode `Schedule`, MB prend 313, car ses sorties sont des dates déclarées.
  - Une marge de −313 à 0 n'est pas en retard : ni `buf-late`, ni marge négative dans `tim-margin-low` (il dit 0). Au-delà, si la sous-famille `buffer` est coupée, c'est `tim-margin-low` qui dit le retard (`side` = late). La courbe garde la valeur exacte, et l'infobulle dit cette précision.
  - Tolérance 0 : tests exacts seulement (`Tolerance::NONE`, `TimingRules::tolerance(0)`). `TSTD.EB.01` (« en retard d'un tick lève l'erreur ») n'est donc vrai que du modèle à instants exacts, pas d'un flux reçu : à faire préciser par le porteur.
- **P10 · Courbes stockées** : minimum et maximum par tranche de 100 ms, puis ×16 et ×256. Fenêtre de plus de 1 s : tranches. En dessous : nouvelle simulation depuis le point de reprise précédent (tous les 10 s de temps de décodage).

## Paramètres des modèles (relus dans les textes le 2026-12-25)

TB = 512 octets dans tous les cas. Toutes les tailles sont converties en octets par `(bits + 7) / 8`.

| | H.264 (§2.14.3.1) | HEVC (§2.17.2) | MPEG-2 (§2.4.2.4) |
|---|---|---|---|
| R (débit de niveau) | 1200 × MaxBR, tous profils | BrNalFactor × MaxBR | Rmax (tableau 8-13) |
| Rx | 1,2 × BitRate[SchedSelIdx] | (BrNalFactor / BrVclFactor) × BitRate[SchedSelIdx] | 1,2 × Rmax |
| EB | `CpbSize[cpb_cnt_minus1]` du HRD NAL, sinon 1200 × MaxCPB | `CpbSize[SchedSelIdx]`, sinon CpbNalFactor × MaxCPB | `vbv_buffer_size` |
| MB | BSmux + BSoh + 1200 × MaxCPB − EB | BSmux + BSoh + CpbNalFactor × MaxCPB − EB | Low et Main : BSmux + BSoh + VBVmax − `vbv_buffer_size` ; High-1440 et High : BSmux + BSoh |
| BSmux ; BSoh | (0,004 s ; 1/750 s) × max(R, 2 Mb/s) | idem | (0,004 s ; 1/750 s) × Rmax |
| Rbx (fuite) | R | R | Low et Main : Rmax ; High-1440 et High : min(1,05 × débit déclaré, Rmax) |
| Délai maximal | 10 s (image fixe 60 s) | 10 s (60 s) | 1 s (60 s) |
| Autre méthode | HRD si `hrd_management_valid_flag` = 1, `SchedSelIdx` = `cpb_cnt_minus1` | idem, mais `SchedSelIdx` = `target_schedule_idx` du descripteur, 0 s'il est absent (§2.6.98). Par fuite, le texte ne fixe pas l'indice : plusieurs CPB déclarés, pas de T-STD | `vbv_delay` si descripteur STD présent, `leak_valid` = 0, `vbv_delay` ≠ 0xFFFF et hors mode « trick » |

- Sans HRD NAL, `BitRate` vaut la valeur par défaut d'E.2.2 (H.264 : 1200 × MaxBR en Baseline, Main, Extended, sinon `cpbBrNalFactor` × MaxBR) ou d'E.3.3 (HEVC).
- **Repère de test, High 4.0 sans HRD** : R = 24 Mb/s, Rx = 36 Mb/s, EB = 30 Mbit, MB = 96 000 + 32 000 = 128 000 bits.
- Tous les octets d'un paquet entrent dans TB et en sortent à Rx. Seuls l'en-tête et la charge PES vont dans MB ; en-tête TS et champ d'adaptation disparaissent. Un paquet dupliqué ne va pas dans MB. Un en-tête PES quitte MB avec l'octet de charge qui le suit.
- Un paquet entre au débit du transport : le maximum de TB est atteint à son premier ou à son dernier octet.
- BrVclFactor et BrNalFactor (HEVC) = facteur CPB × HbrFactor (H.265 §A.4.2) : `h265_cpb_factors` ne rend que les facteurs CPB, et HbrFactor est aujourd'hui calculé dans `ma-conform/src/level.rs`. L'extraire en une fonction commune, ne pas le recopier.
- Niveau sans limite (HEVC 8.5), profil hors des tableaux de M8e, MPEG-1 : pas de T-STD, `buf-unjudged` avec la raison.

**CPB (H.264 C.1, C.3 ; H.265 C.2, C.4).** Arrivée `tai`, `taf` et retrait `tr,n` selon C-2 à C-11. Un test par `SchedSelIdx`, pour NAL (tous les octets) et VCL (unités VCL et données de remplissage). `cbr_flag` = 1 : `tai(n)` = `taf(n−1)`. Initialisé au premier `buffering_period` ; non réinitialisé ensuite. Contrôle C-15 : `initial_cpb_removal_delay` ≤ ⌈tg,90⌉ ; C-16, débit constant : ⌊tg,90⌋ ≤ délai ≤ ⌈tg,90⌉. H.265 : lire C.2.2 et C.2.3 pour `concatenation_flag` et `cpb_delay_offset` ; `sub_pic_hrd_params_present_flag` : simulé par access unit, `buf-unjudged` raison `decoding-unit`.

**VBV (H.262 annexe C).** Taille `vbv_buffer_size`. `vbv_delay` ≠ 0xFFFF : débit R(n) de C.3.1, qui doit rester ≤ débit déclaré ; = 0xFFFF : C.3.2, entrée au débit déclaré, départ buffer plein, suspendue quand il est plein (pas de débordement possible). Intervalles de retrait : C.9 à C.12. Le débit avant la première image et après la dernière n'est pas connu : non jugé.

**CPB estimé.** Modèle NAL ; débit et taille déclarés, sinon par défaut (E.2.2, E.3.3) ; entrée au débit maximal, suspendue quand le buffer est plein ; premier retrait après min(remplissage complet, 1 s) ; ensuite au DTS, ou à la cadence déclarée pour un ES. Repère : High 4.0 = 30 Mb/s et 37,5 Mbit.

## Catalogue des règles

`Family::Video`. **T** : analyse `Timing` ; **B** : passe `Buffers`. Chaque règle a une piste, `<id>-hint`, au conditionnel.

| Sous-famille | Règle | Gravité | Où | Clause |
|---|---|---|---|---|
| `timing` | `tim-margin-low` (`side`, `threshold`, `worst`) | Warning | T | décision du porteur |
| | `tim-pts-before-dts`, `tim-dts-not-increasing`, `tim-dts-without-pts` | Error | T | H.222.0 §2.4.3.7 |
| | `tim-dts-redundant` (DTS présent et égal au PTS), `tim-pts-missing` (première image, ou après une discontinuité de décodage) | Error | T | H.222.0 §2.7.5 |
| | `tim-cadence-drift`, `tim-cadence-step`, `tim-av-drift` | Info | T | — |
| | `tim-hrd-dts`, `tim-hrd-pts` (prévus en une règle, `tim-hrd-mismatch` ; deux épisodes distincts, Tâche 11) | Error | B | H.222.0 §2.4.3.7 |
| | `tim-hrd-output` (sortie irrégulière, cadence fixe déclarée) | Error | B | H.264 §E.2.1, H.265 §E.3.2 |
| `buffer` | `buf-late` (image arrivée après son DTS) | Error | T | H.222.0 §2.4.2.7, §2.14.3.1, §2.17.2 |
| | `buf-eb-underflow`, `buf-tb-overflow`, `buf-mb-overflow`, `buf-eb-overflow` | Error | B | idem |
| | `buf-tb-not-empty`, `buf-mb-not-empty` (MPEG-2 par fuite), `buf-delay`, `buf-au-too-large` | Error | B | idem |
| | `buf-mb-underflow` (méthodes HRD et `vbv_delay` : octet absent de MB à l'instant fixé ; ajoutée à la Tâche 9) | Error | B | H.222.0 §2.4.2.7, §2.6.67, §2.6.98 |
| | `buf-cpb-overflow`, `buf-cpb-underflow`, `buf-cpb-initial-delay` (`hrd` = nal ou vcl, `index`) | Error | B | H.264 §C.3, H.265 §C.4 |
| | `buf-cpb-initial-range` (délai initial nul, ou plus long que la durée du CPB ; ajoutée à la Tâche 11) | Error | B | H.264 §D.2.2, H.265 §D.3.2 |
| | `buf-dpb-overflow` | Error | B | idem |
| | `buf-vbv-overflow`, `buf-vbv-underflow`, `buf-vbv-rate` | Error | B | H.262 annexe C |
| | `buf-estimated-underflow`, `buf-unjudged` (`reason`), `buf-no-hrd` | Info | B | — |
| | `buf-hrd-no-sei` (HRD déclaré sans ses SEI ; séparée de `buf-no-hrd` à la Tâche 11, car la norme les demande) | Info | B | H.264 §D.2.2, H.265 §D.3.2 |

Exemptions : `low_delay_hrd_flag` = 1 (H.264, HEVC) ou `low_delay` = 1 (MPEG-2) fait taire `buf-late`, `buf-eb-underflow`, `buf-cpb-underflow` et `buf-vbv-underflow`. Une access unit endommagée, ou la première après une perte, n'est jamais jugée. L'intervalle de PTS supérieur à 700 ms reste au 2.5 de TR 101 290.

---

### Task 0: recalage après M8e

**Fichiers :** ce plan ; `docs/05-*.md` (feuille de route).

- [x] Branche `feat/m8f` créée depuis `main` (4ccc8386). Base de la relecture globale M8e + M8f (Tâche 18) : **4736a04c**, fusion de M8d dans `main`. Noms des blocs « Interfaces » vérifiés, plan corrigé, valeurs relevées dans « Recalage ».
- [x] Textes H.222.0 (08/2023), H.264 (08/2024), H.265 (07/2024) et H.262 (02/2000) téléchargés hors du dépôt : `https://www.itu.int/rec/dologin_pub.asp?lang=e&id=T-REC-<n>-<aaaamm>-S!!PDF-E&type=items` (`H.222.0-202308`, `H.264-202408`, `H.265-202407`, `H.262-200002`). Le dossier temporaire peut disparaître : reprendre ces liens. Espace disque : 169 Go.
- [x] Conflits écrits dans « Recalage ». Commit `docs(m8f): plan recalé après M8e`.

### Task 0b: fuzz en parallèle

Demande du porteur (2026-12-27) : la porte complète, une cible à la fois, n'occupe qu'un cœur. À faire tôt : les Tâches 3, 10, 17 et 18 s'en servent.

**Fichiers :** `xtask/src/{fuzz,main}.rs`, `BUILD.md`.

**Interfaces, produit :** `cargo xtask fuzz [--time <s>] [--target <nom>]… [--jobs <N>]` ; `--target` répétable ; `--jobs` de 1 à 8, 5 par défaut (5 ou 6 demandés par le porteur ; libFuzzer limite chaque cible à 2 Go, donc 6 tiennent dans les 18 Go de la garde). L'étape courte de la CI (`short_run`) prend la même valeur par défaut.

- Toutes les cibles sont construites d'abord (`cargo +nightly fuzz build`), une seule fois ; un échec de construction arrête tout, avec sa sortie.
- Puis N à la fois. Sortie de chaque cible dans son propre fichier, jamais mêlée ; à la fin, une ligne par cible : durée, exécutions, exec/s, couverture, code de retour.
- **Un échec n'arrête plus les autres** (aujourd'hui, `run_with` s'arrête à la première cible en faute) ; la commande échoue à la fin et nomme chaque cible en faute, sa sortie et son artefact.
- Ctrl+C et délai dépassé arrêtent tous les groupes de processus lancés, et eux seuls (`xtask/src/proc.rs`).

- [ ] **Étape 1 :** tests, sur de fausses commandes et non sur cargo-fuzz : `at_most_n_at_once` ; `builds_before_any_run` ; `one_failure_does_not_stop_others` ; `summary_has_exit_code_per_target` ; `outputs_not_interleaved` ; `jobs_out_of_range_refused` ; `cancel_kills_every_group`. ÉCHEC attendu.
- [ ] **Étape 2 :** implémenter ; `cargo nextest run -p xtask` ; essai réel `cargo xtask fuzz --time 20 --jobs 5`, durée et mémoire au rapport ; `BUILD.md` ; commit `feat(xtask): fuzz de plusieurs cibles à la fois (--jobs)`.

## Livraison 1 : dérive

### Task 1: multiplexeur de test et corpus

**Fichiers :** créer `crates/ma-testkit/src/tstd_mux.rs` ; modifier `corpus/manifest.toml`, `xtask/src/{corpus,inject}.rs`.

**Interfaces, produit :**
```rust
pub struct TestAu { pub bytes: Vec<u8>, pub pts: i64, pub dts: Option<i64>, pub stamps: StampFlags }   // 90 kHz ; stamps permet 01
pub struct PacketPlan { pub at: i64 /* tick 27 MHz du 1er octet */, pub pid: u16, pub adaptation: u8, pub payload: usize, pub duplicate: bool }
pub struct TstdMux;  impl TstdMux {
  pub fn constant(rate_bps: u64) -> TstdMux;                 // débit constant, PCR toutes les 40 ms au plus
  pub fn video(self, codec: Codec, aus: Vec<TestAu>) -> Self;
  pub fn place(self, plan: Vec<PacketPlan>) -> Self;          // chaque paquet à un instant exact ; bourrage ailleurs
  pub fn audio(self, frames: u32, drift_ms_per_hour: i64) -> Self;
  pub fn discontinuity_at(self, packet: u64, new_base: u64) -> Self;
  pub fn drop_packets(self, range: Range<u64>) -> Self;
  pub fn build(self) -> (Vec<u8>, Vec<i64>);                  // flux, arrivée exacte de chaque paquet
}
```

| Entrée du corpus | Recette |
|---|---|
| `h264_hrd_cbr`, `h264_hrd_vbr`, `hevc_hrd_vbr` | x264 `nal-hrd=cbr` puis `vbr`, x265 `hrd=1`, en TS ; `clean = true` |
| `h264_hrd_cbr.mp4` | le premier, remuxé ; `clean = true` |
| `h264_cpb_quarter` | `h264_hrd_vbr`, `cpb_size_value` divisé par 4 |
| `h264_dpb_output_wrong` | un `dpb_output_delay` retouché, cadence fixe déclarée |
| `mpeg2_vbv_cbr`, `mpeg2_vbv_vbr`, `mpeg2_pulldown` | FFmpeg `mpeg2video`, débit constant, variable, et 3:2 (`repeat_first_field`) ; `clean = true` |
| `mpeg2_vbv_under` | une image grossie par du bourrage au-delà du contenu du VBV |
| `ts_drift_660`, `ts_audio_drift_100` | DTS qui dérivent de −660 ms/h ; audio de 100 ms/h |
| `mp4_irregular_pts` | PTS irréguliers, sans SEI de timing |

**Recalage :**
- `StampFlags` sert ici, avant la Tâche 3, puis à `ma-ts` et à `ma-timing` : elle naît dans `ma-core` (`ma-core/src/stamps.rs`) dès cette tâche.
- `clean = true` veut déjà dire « aucun message de conformité vidéo, information comprise, règles DVB coupées » (`CorpusEntry.clean`, `conformance_clean.rs`, filtre `vid-*`). Les nouvelles entrées saines doivent aussi le tenir. Une entrée écartée d'une seule règle de timing (Tâche 17) reçoit un champ à part, `timing_except = ["<règle>"]` ; elle garde `clean = true`. Champ à lire dans les **deux** structures (`ma-testkit` et `xtask`).
- `declared()` (`xtask/src/corpus/conf.rs`) ne relit pas le HRD des fichiers fabriqués (dette de M8e) : le contrôle par `trace_headers` de l'étape 1 est indispensable pour `h264_cpb_quarter` et `h264_dpb_output_wrong`.

- [ ] **Étape 1 :** tests : `packets_land_at_planned_ticks` (relus par un lecteur naïf du test, PCR compris) ; `corpus_hrd_fields_present` (SEI et HRD vus par `trace_headers`). ÉCHEC attendu.
- [ ] **Étape 2 :** implémenter ; générer sous `timeout`, entrées de moins de 5 Mo ; `cargo nextest run -p ma-testkit -p xtask`, `corpus_align` ; commit `test(corpus): multiplexeur à instants exacts, cas de timing et de HRD`.

### Task 2: crate `ma-timing` — arrivée, tronçons, marge

**Fichiers :** créer `crates/ma-timing/{Cargo.toml,src/{lib,arrival,segments,axis}.rs,tests/}` ; `Cargo.toml` du workspace. Couvre `TIME.BASE.01`, `TIME.BASE.02`, `TIME.MARGIN.01`.

**Interfaces, produit :**
```rust
pub const TICKS: i64 = 27_000_000;
pub struct PcrPoint { pub packet: u64, pub pcr: i64 /* 27 MHz, déroulé, comme PcrRow.pcr */, pub discontinuity: bool }
pub enum BreakCause { Start, PcrDiscontinuity, PcrAnomaly, PtsDiscontinuity, Loss, Period, Init }
pub struct Segment { pub index: u32, pub first_packet: u64, pub end_packet: Option<u64>, pub cause: BreakCause }
pub enum Certainty { Exact, Extrapolated }
pub struct ArrivalMap;  impl ArrivalMap {
  pub fn new(pcrs: impl Iterator<Item = PcrPoint>, breaks: &[(u64, BreakCause)]) -> ArrivalMap;
  pub fn segments(&self) -> &[Segment];
  pub fn arrival(&self, packet: u64, byte: u16) -> Option<(u32 /* segment */, i64, Certainty)>;  // octet 0..188 ; None avant le 1er PCR
}
pub fn margin(arrival: i64, stamp90: i64) -> i64;              // ticks ; différence ramenée à ±2^32 en 90 kHz
pub use ma_core::AxisTime;                                     // struct AxisTime(pub i64), créé dans ma-core par cette tâche
```
Un intervalle entre deux PCR est lu au plus une fois et gardé dans une fenêtre bornée : la mémoire ne croît pas avec la durée. Un écart de PCR nul, négatif ou supérieur à 10 s sans discontinuité annoncée ouvre un tronçon `PcrAnomaly`.

**Recalage :**
- `PcrRow { pid, packet_index, offset, pcr, discontinuity }` : `pcr` est déjà un `i64` déroulé, et `discontinuity` ne marque que les sauts **annoncés** (`discontinuity_indicator`, ou jonction déclarée hors bande), et seulement si le paquet annonceur porte lui-même un PCR. Un saut non annoncé arrive à `false` : `ArrivalMap` le voit s'il est nul, négatif ou de plus de 10 s (`PcrAnomaly`). `ArrivalMap` ne déroule pas une 2e fois ; `margin` ramène l'écart au DTS modulo 2^33.
- La clé de la table est le PID du PCR, à prendre dans le programme de la vidéo ; il peut différer du PID de la vidéo et changer en cours de fichier. `Store::pcrs(pid, de, à)` rend tout un `Vec` : la Tâche 6 le lit par fenêtres.
- Interface rendue : `ArrivalMap<I>` est générique sur l'itérateur et `arrival` prend `&mut self`, sinon tous les PCR resteraient en mémoire. `segments()` rend les tronçons déjà atteints, `finish()` les rend tous ; `forgotten()` et `capped()` disent pourquoi un instant manque.
- `AxisTime` vit dans `ma-core` : les épisodes (`ma-core`) et `ma-buffer` s'en servent.

- [ ] **Étape 1 :** tests : `interpolation_exact_to_tick` (`TstdMux`, débit constant puis variable par morceaux) ; `margin_across_pcr_wrap` ; `equal_or_backward_pcr_opens_segment` ; `declared_discontinuity_two_segments` ; `bytes_between_bases_use_old_rate` ; `before_first_pcr_is_none` ; `tail_after_last_pcr_not_judged` (`Extrapolated`) ; `packet_204_same_as_188`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; commit `feat(ma-timing): instants d'arrivée, tronçons et marge avant décodage`.

### Task 3: index — présence des horodatages et durée affichée

**Fichiers :** `crates/ma-es/src/{lib,h264,hevc,mpeg2}.rs` (`AuMeta`), `crates/ma-ts/src/{index,pes}.rs`, `crates/ma-open/src/es_file.rs`, `crates/ma-store/src/schema.rs`. Prépare `TIME.STAMP.01`, `TIME.CADENCE.01`.

**Interfaces, produit :**
```rust
pub struct StampFlags(u8);  // pts, dts, forbidden (PTS_DTS_flags = 01), own_pes : l'access unit commence un PES
AuInfo { …, pub stamps: StampFlags, pub display_fields: u8, pub packet_span: u32 }   // champs : 0 inconnu, sinon 1 à 6 ; span : du paquet de début à celui du dernier octet
AuMeta { …, pub display_fields: u8 }
```
`display_fields` : MPEG-2, `repeat_first_field`, `top_field_first` et `progressive_sequence` (C.9 à C.12) ; H.264 et HEVC, `pic_struct` (doublement et triplement d'image compris), sinon 2, ou 1 pour un champ seul. `RECORD_BYTES` 79 → 85, `SCHEMA_VERSION` « 25 » → « 26 ».

**Recalage :**
- **P2 n'est pas vrai tel quel** : `AuInfo.end` est une position (`packet_offset`, `skip`) en octets, pas un numéro de paquet, et `packet_index` est celui du début. Diviser des offsets est faux après une perte de synchronisation : le nombre de paquets jusqu'au dernier octet est donc rangé (`packet_span`, `u32`), sinon la marge demanderait une relecture.
- `parse_pes_header` (`ma-ts/src/pes.rs`) perd `PTS_DTS_flags` = 01 (`_ => (None, None)`) : `PesHeader` et le début de PES doivent le porter jusqu'à l'index.
- Les 8 bits de drapeaux de `Record` sont tous pris : `StampFlags` a son octet. `FLAG_STARTS_PES` donne déjà `own_pes`.
- `AuInfo.dts` vaut `pts_raw` quand le PES n'a pas de DTS : la présence réelle vient de `StampFlags` seul. Les règles lisent `pts_raw`, jamais `pts` (valeur de l'index).
- `display_fields` : l'index ne lit pas `pic_timing` (D10). Le découpeur le lit avec le SPS actif, ce qui coûte à l'indexation ; M8e y a déjà ajouté 2,72 % (accepté). Lire le strict début de la SEI, seulement si `pic_struct_present_flag` (ou `frame_field_info_present_flag`), et mesurer avant de poursuivre. Seuil dépassé : optimiser, sinon le chiffre au porteur.
- Lignes à étendre aussi : `EsAuInfo` (`ES_RECORD_BYTES` = 24) et `BmffSample` (`BMFF_RECORD_BYTES` = 40), seulement pour `display_fields`. Sans source, 0 (inconnu), dit et non supposé égal à 2.
- Fichiers en plus : `crates/ma-open/src/bmff/index.rs`. `corpus_align` : `crates/ma-ts/tests/corpus_align.rs` ; `index_guard` : `crates/ma-open/tests/index_guard.rs`.

- [ ] **Étape 1 :** tests : `stamp_flags_match_naive_reader` (`ts_ref`) ; `forbidden_flags_kept` ; `au_inside_pes_has_no_own_stamp` ; `pulldown_fields` (`mpeg2_pulldown` : 3, 2, 3, 2) ; `pic_struct_fields` ; `old_schema_refused`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; `index_guard`, `corpus_align` ; temps d'indexation de `mpts_long` avant et après, écrit au rapport (seuil : + 2 %) ; fuzz `ts_index` 60 s ; commit `feat(index): présence de PTS et DTS, durée affichée de chaque image`.

### Task 4: `ma-timing` — courbes et chiffres clés

**Fichiers :** `crates/ma-timing/src/{cadence,av,stats}.rs`, tests. Couvre `TIME.CADENCE.01`, `TIME.AV.01`, `TIME.STATS.01`.

**Interfaces, produit :**
```rust
pub use ma_core::Rational;                                    // { num: u64, den: u64 }, From<ma_core::Ratio> ; créé dans ma-core
pub enum CadenceSource { Declared, Recognised { ppm: i32 }, Measured }
pub enum NotApplicable { NoArrival, NoTimestamps, VariableRate, NoAudio, UnknownLevel, UnknownRate, Encrypted }
pub fn cadence(declared: Option<Rational>, variable: bool, mean: Option<Rational>) -> Result<(Rational, CadenceSource), NotApplicable>;
pub struct CadenceGap;  impl CadenceGap { pub fn new(rate: Rational) -> Self; pub fn push(&mut self, pres_pts: i64, fields: u8, time_base: Rational) -> i64; pub fn restart(&mut self); }
pub struct AudioGap;    // même forme : pts, durée portée par la trame
pub fn av_gap(video: i64, audio: i64) -> i64;                  // audio − vidéo ; positif : l'audio est en retard
pub struct Stats { pub min: i64, pub max: i64, pub slope_ms_per_hour: Option<f64>, pub max_step: i64 }
pub struct StatsBuilder;  // push(segment, t, v), finish()
```
Cadences normalisées : 24000/1001, 24, 25, 30000/1001, 30, 48, 50, 60000/1001, 60, 100, 120000/1001, 120 ; reconnue à 200 ppm au plus de la **moyenne**. La cadence attendue est comptée depuis le début du tronçon en rationnels, jamais par addition de ticks arrondis. Pente : moindres carrés, chaque tronçon centré sur ses propres moyennes. `Measured` : pente absente. L'écart vidéo utilise les images en ordre de présentation ; l'écart A/V est évalué à chaque image, l'audio interpolé entre ses deux unités voisines.

**Recalage :**
- `Rational` vit dans `ma-core`, à côté de `Ratio` (`u32`), dont il se convertit : `ma-buffer` (Tâche 11) s'en sert et ne dépend pas de `ma-timing`.
- Cadence déclarée : `VideoFacts.picture_rate` est la cadence des images **codées** ; `fixed_rate` n'existe qu'en H.264 ; en HEVC, `Hrd.picture_ticks` absent veut dire « non fixe ». Un H.264 sans `fixed_frame_rate_flag` = 1 n'est pas déclaré variable pour autant : cadence reconnue, sinon mesurée.
- `NotApplicable` est la vraie cause affichée. Une seule image, ou moins de deux images datées : sans objet, pas une courbe plate à zéro.
- **`display_fields` = 0 est courant** (MP4 en champs, piste chiffrée, `pic_timing` annoncé mais manquant) : il lui faut une règle explicite et testée, jamais une avance nulle ni un 2 supposé.

**Interface réelle :** écarts et marges en ticks de 27 MHz. `CadenceGap` prend la cadence des images **affichées** (deux trames par image : `SeqInfo.frame_rate`, pas `picture_rate`, double en HEVC codé en trames). `display_fields` = 0 : dès cette image et jusqu'à la fin du tronçon, l'écart vient des seuls PTS, ramené à une demi-trame au plus de sa moyenne glissante, même si des durées sont connues ensuite ; `deduced()` compte ces points. Ajouts : `MeanRate` (moyenne à donner à `cadence`), `AudioCurve::new(trames, source)` (audio interpolé ; `Err(NoAudio)` sans trame, `Err(UnknownRate)` si la cadence est `Measured`), `to_ticks`, `NotApplicable::TooFewPictures`, `StatsBuilder::for_cadence` (pas de pente si `Measured`). Pas de pente non plus sous 10 s de tronçon. `AudioGap::new(unit)` : secondes par unité de durée.

- [ ] **Étape 1 :** tests : `film_rate_gap_at_most_one_tick` (24 h à 23,976) ; `repeated_picture_steps_40ms` ; `pulldown_has_no_gap` ; `recognised_at_200ppm_not_201` ; `declared_variable_not_applicable` ; `measured_has_no_slope` ; `slope_minus_660_with_jitter` (gigue ±5 ms, écart ≤ 1 ms/h) ; `slope_ignores_break` ; `av_constant_offset_is_zero` ; `av_drift_100ms_per_hour` ; `av_no_audio`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; commit `feat(ma-timing): écart de cadence, écart audio/vidéo, pente`.

### Task 5: règles d'horodatage et épisodes

**Fichiers :** `crates/ma-timing/src/{rules,episodes,messages}.rs`, tests ; `locales/{fr,en}/engine.ftl` ; `xtask/src/i18n.rs` (contrôle des pistes). Couvre `TIME.MARGIN.02`, `TIME.STAMP.01`, `TSTD.EB.01` (`buf-late`), `RPT.HINT.01` (textes).

**Interfaces, produit :**
```rust
pub struct AuTimes { pub decode_idx: u32, pub segment: u32, pub axis: AxisTime, pub pts: Option<i64>, pub dts: Option<i64>, pub stamps: StampFlags,
  pub margin: Option<i64>, pub judged: bool, pub cadence_gap: Option<i64>, pub av_gap: Option<i64>, pub decode_discontinuity: bool, pub low_delay: bool }
pub struct Episode { pub rule: &'static MsgDef, pub severity: Severity, pub first_idx: u32, pub last_idx: u32, pub start: AxisTime, pub end: AxisTime, pub worst: i64, pub worst_idx: u32, pub count: u64 }
pub struct At { pub decode_idx: u32, pub segment: u32, pub axis: AxisTime }   // ma-core
pub struct EpisodeTracker;  impl EpisodeTracker { pub fn hit(&mut self, rule: &'static MsgDef, at: &At, value: i64); pub fn advance(&mut self, at: &At); pub fn finish(self) -> Episodes; }
pub struct Episodes { pub list: Vec<Episode>, pub totals: Vec<(&'static MsgDef, u64)> }
pub struct TimingRules;  impl TimingRules { pub fn new(threshold_ms: u32) -> Self; pub fn push(&mut self, au: &AuTimes, out: &mut EpisodeTracker); pub fn unjudged(&self) -> &[Unjudged]; }
pub struct Unjudged { pub rule: &'static MsgDef, pub why: UnjudgedWhy, pub partial: bool }   // ma-core, commun avec ma-buffer
```
`EpisodeTracker` sert aussi à `ma-buffer` : il vit dans `ma-core` (`ma-core/src/episodes.rs`) et `ma-timing` le réexporte.

**Recalage :**
- `EpisodeTracker` vit dans `ma-core` et ne peut donc pas prendre `AuTimes` (`ma-timing`) : il prend `At`.
- Les règles `buf-*` n'existent qu'aux Tâches 9, 11 et 12 : le test des pistes parcourt les règles définies, et chaque tâche y ajoute les siennes. Seule `buf-late` naît ici.
- **Ni fausse accusation après une perte, ni silence caché** : ce qui n'est pas jugé (perte, image endommagée, après le dernier PCR) sort dans `unjudged`, avec sa cause. `low_delay` rend la règle **sans objet**, ce qui ne bloque pas le vert.
- **`tim-pts-missing` et `AU_NO_PTS`** (`ma-ts`, avertissement d'indexation, famille Vidéo) peuvent viser la même image. `AU_NO_PTS` garde le cas général ; quand `tim-pts-missing` se lève, un seul des deux messages est montré pour l'image. Même contrôle avec `PTS_DISCONTINUITY`, `vid-output-pts-order` et 2.5 de TR 101 290 : écrire au rapport qui dit quoi.
- §2.7.5, lu dans le texte (08/2023) à la relecture de la Tâche 5 : le PTS est exigé sur la première access unit, sans exemption, et après une discontinuité de décodage, sauf en mode « trick ». `low_delay` n'exempte de rien : le paragraphe ne le cite que pour dire où une discontinuité est permise. Une image AVC de 24 h ne porte jamais de PTS ni de DTS. Une image AVC sans PTS peut être permise (SEI de timing, descripteur AVC timing and HRD) : hors des deux cas de la règle, rien n'est dit.
- **`StampFlags::NONE` a deux sens** : l'image suit une autre dans son PES, ou une perte la sépare du début de ce PES. Dans ce 2e cas elle n'est pas `damaged` ; c'est en général la précédente qui l'est. `tim-pts-missing` regarde donc aussi l'image d'avant, sinon elle accuse à tort après une perte ; à tester.

**Interface réelle :**
- `ma-core` : `EpisodeRule { def, hint, severity, sub, clause, worst }` remplace `&'static MsgDef` partout (épisodes, totaux, `Unjudged`) : la gravité et le sens de « pire valeur » (`Worst`) viennent de la règle. `Episode` a son `segment` ; `EpisodeTracker::close` ferme l'épisode d'une règle. `totals` compte les épisodes, ceux au-delà de 1 000 compris.
- `AuTimes` : `margin`, `cadence_gap`, `cadence_step` et `av_gap` sont des `Reading` (`NotApplicable`, `Value`, `Unjudged(cause)`) ; `judged` devient `unjudged: Option<UnjudgedWhy>`, pour l'image entière ; `stamps` est `None` hors d'un TS. `trick_mode` tait `tim-pts-missing` après une discontinuité, et rend `buf-late` et `tim-margin-low` sans objet (§2.4.2.7) ; `avc_24h` tait `tim-pts-missing` partout. Un écart de cadence ou A/V d'une image sans PTS à elle n'est pas jugé (`NoStamp`).
- `Unjudged` a son `count` d'images ; `UnjudgedWhy::is_edge` dit les bords normaux d'une capture. `Clause` (`None`, `Any`, `PerCodec`) donne la clause du codec.
- `TimingRules::new(threshold_ms, cadence)`. `messages::message(&Episode, threshold_ms, codec)` rend le message, placé sur la première image de l'épisode ; `messages::RULES` les liste.
- Choix : seuil à 0, les règles de cadence et d'écart A/V sont coupées aussi ; `tim-cadence-step` part d'une demi-image ; `low_delay` tait aussi `tim-margin-low` ; un `buf-late` couvre les marges basses jusqu'à 1 s après lui.

- [ ] **Étape 1 :** tests, un fautif et un sain par règle du catalogue marquée T, plus : `margin_620_to_minus_38` (un `tim-margin-low`, puis un `buf-late`, sans recouvrement) ; `threshold_zero_no_warning` ; `margin_780_910_silent` ; `episode_closes_after_1s` ; `break_closes_episode` ; `episodes_capped_with_total` (1 001 épisodes) ; `dts_wrap_silent` ; `redundant_dts_once_with_count` ; `low_delay_silences_late` ; `damaged_au_not_judged` ; `every_defined_rule_has_hint_in_both_languages` ; `unjudged_reported_after_loss` ; `single_picture_not_blocked` ; `pts_missing_exemptions`.
- [ ] **Étape 2 :** ÉCHEC, implémentation, i18n ; commit `feat(ma-timing): règles d'horodatage, épisodes, pistes de solution`.

### Task 6: analyse `Timing` et stockage des courbes

**Fichiers :** créer `crates/ma-open/src/timing.rs`, `crates/ma-store/src/curves.rs`, `crates/ma-open/tests/timing.rs` ; modifier `crates/ma-store/src/{schema,runs,store,workspace}.rs`, `crates/ma-open/src/registry.rs`. Couvre `TIME.BASE.02`, `TIME.MARGIN.01`, `TIME.AV.01` (intégration), `BUF.CURVE.01` (stockage).

**Interfaces, produit :**
```rust
pub enum RunKind { …, Timing, Buffers }                        // une analyse courante par (genre, piste) pour ces deux-là
pub enum CurveId { Margin, Cadence, Av, Tb, Mb, Eb, Cpb { vcl: bool, index: u8 }, Dpb, Vbv, CpbEstimated }
pub struct CurveSlice { pub t: i64, pub min: i64, pub max: i64, pub first_idx: u32 }
// curves(run, track, curve, level, block, data) : blocs de 256 tranches ; niveaux 100 ms, 1,6 s, 25,6 s ; tranche vide marquée
// curve_segments(run, track, seg, start, end, cause) ; episodes(run, track, seq, …)
impl Store { pub fn put_curve(…); pub fn curve(&self, run: RunId, track: u32, id: CurveId, from: AxisTime, to: AxisTime, points: u32) -> Result<Vec<CurveSlice>, StoreError>; pub fn episodes(&self, run: RunId, track: u32) -> …; }
pub struct TimingAnalysis;  impl TimingAnalysis { pub fn run(&self, video: u32, audio: Option<u32>, threshold_ms: u32, cancel: &dyn Fn() -> bool) -> Result<RunId, StoreError>; }
// nouvelle API du store : begin_track_run(kind, track, config, bytes_total), current_track_run(kind, track)
```
Sources : TS, `AuInfo`, table `pcrs`, `units` de la piste audio ; BMFF et variantes, index et unités audio, sans marge ; ES, aucune courbe (`NoTimestamps`). `points` ≤ 4 096. Lecture de l'index par blocs, jamais une requête par image.

**Recalage :**
- **Conflit du store** : `begin_run` supprime l'analyse précédente **du même genre**. Lancer la passe d'une 2e vidéo effacerait la courbe de la première, contre le point d'attention 4 et `BUF.PASS.01`. Pour `Timing` et `Buffers`, l'analyse courante est tenue par (genre, piste), avec une colonne de piste dans `runs` ; les autres genres ne changent pas.
- Chaque nouvelle table liée à une analyse entre dans `RUN_TABLES`, sinon elle survit à l'analyse remplacée. `LiveRuns.current` et `current_runs` ont 4 cases fixes. `SCHEMA_VERSION` monte encore.
- Modèle à suivre : `SyntaxAnalysis` et `Job` (`ma-open/src/check.rs`) : thread gardé contre les paniques, `CheckState`, contrôle final du fichier.
- `Epochs` est borné à 4 096 par programme : au-delà, le dire (`unjudged`), pas une courbe fausse.
- Essais sur TS, MP4 et ES.
- **Annonce perdue par l'index** : une annonce ou une jonction HLS portée par un paquet sans PCR laisse le PCR suivant à `false`. Si la nouvelle base est entre 0 et 10 s en avant, elle serait lue comme la même base, en `Exact`, avec un faux débit. Mettre `discontinuity` sur le premier `PcrPoint` qui suit, d'après l'index ou les époques ; une rupture donnée n'y suffit pas, elle ne touche pas aux instants.
- **Pertes** : les donner toutes en `BreakCause::Loss`, avec le premier paquet d'après. Une perte sur un autre PID que la vidéo fausse aussi l'intervalle de PCR. `Extrapolated` se montre et ne se juge pas : `judged: false`, avec la cause dans `unjudged`.
- **Lecture d'`ArrivalMap`** : une table par vidéo, jamais partagée. Demander le début d'une image, puis sa fin ; le retour en arrière est borné à 1 024 PCR (`forgotten()` : défaut de l'appelant). `capped()` (plus de 65 536 tronçons) va dans `unjudged`. Prendre la liste des tronçons par `finish()`.
- **Annulation et erreurs dans l'itérateur** : une seule question peut lire tous les PCR restants ; l'itérateur doit donc voir l'annulation, et garder à part l'erreur du store, qu'`ArrivalMap` ne porte pas.
- Le tronçon 0 part du paquet 0, même avant le premier PCR. Sans PCR (MP4, ES), les ruptures données découpent quand même l'axe.
- **Instant du dernier octet** : `end.skip` compte des octets d'ES, pas la place dans le paquet TS. Sans relecture, cet instant est connu au paquet près (`packet_index + packet_span`) ; prendre l'octet 187 donne une marge prudente.

- **Durée des trames audio** : `Unit.duration` est en 90 kHz, arrondie depuis la dernière ancre de PTS (`ma-ts/src/tracks.rs`). À 44,1 kHz avec une trame par PES, 2 089 au lieu de 2 089,795 : plus d'une seconde de fausse dérive par heure. Donner à `AudioGap` des échantillons et la fréquence (à ranger dans l'index), sinon une courbe fausse ; essai à 44,1 kHz.
- **Cadence** : `declared` = `SeqInfo.frame_rate`, `None` si le flux ne la dit pas fixe ; `mean` toujours donnée (`MeanRate`, `restart()` à chaque tronçon). Images en ordre de présentation. `CadenceGap::deduced()`, comparé avant et après chaque `push`, dit quels points sont déduits : **tous ceux d'après la 1re durée inconnue du tronçon**. Une image répétée ou absente, ou une cadence déclarée fausse, ne s'y voit pas, et une gigue d'une demi-trame ou plus peut y faire glisser l'écart. Ne pas y lever le message de seuil ni de marche ; le dire (`unjudged`).
- **Points déduits** (relecture de la Tâche 4, tour 2) : à ces points, l’écart A/V n’est **pas jugé** non plus (`unjudged`, avec la cause ; aucun message), et la pente du tronçon n’est pas donnée, ou dite partielle (calculée sur les seuls points non déduits, avec la mention). Sinon un saut de PTS commun à l’audio et à la vidéo inventerait une désynchronisation, et des images répétées fausseraient la pente.
- **PTS estimés** (relecture de la Tâche 5, N1) : l’index classe en présentation sur `pts_raw`, estimations comprises ; une estimation fausse laisse un trou à la vraie place de l’image et une voisine datée serait accusée. La garde couvre toute la fenêtre de réordonnancement : aucun écart (cadence, A/V, pente) n’est jugé pour une image à 16 images ou moins, en ordre de présentation, d’une image à PTS estimé (`NoStamp`). Test : l’exemple de `task-5-rereview-1.md`, à 23,976 et à 25 images/s.
- **Mode « trick »** : la Tâche 6 ne relit pas le fichier. `DSM_trick_mode_flag` est lu à l’indexation (en-tête PES) et rangé avec les drapeaux d’horodatage. Il ne vaut que pour les images concernées : les autres se jugent, et la règle n’est pas « sans objet » pour le flux.
- **Image AVC de 24 h** : l’exemption ne vaut que si le flux l’annonce ; quand elle fait taire `tim-pts-missing`, l’image entre dans `unjudged` avec la raison.
- **PCR qui cessent** : `AfterLastPcr` n’est un bord normal que sur 1 s de flux au plus après le dernier PCR ; au-delà, les images non jugées empêchent le vert, raison « les PCR cessent ». Test fautif et test sain.
- **Octet 187 et `buf-late`** : prendre l'octet 187 donne une marge trop petite quand une autre image commence dans le même paquet (jusqu'à 183 octets, environ 0,3 ms à 5 Mb/s). Prudent pour l'avertissement, ce choix accuserait à tort dans `buf-late` : une marge négative qui redeviendrait positive au premier octet possible n'est pas prouvée. La donner `Unjudged`, avec sa cause, ou ranger l'octet exact dans l'index ; à tester.
- **Paires de champs** (`fields` = 2) : l'entrée a le DTS du 1er champ et le dernier octet du 2e. En H.264, chaque champ est une access unit, avec son propre instant de décodage : le 2e peut arriver après le DTS du 1er sans faute. Marge négative : `Unjudged`, comme pour l'octet 187 ; à tester.
- **Causes à ajouter à `UnjudgedWhy`** : octet exact inconnu, et second champ. Aucune des deux n'est un bord normal (`is_edge`).
- **PTS estimé** : `cadence_step` vaut `Unjudged(NoStamp)` aussi quand l'image d'avant, en ordre de présentation, n'a pas de PTS à elle. L'estimation de l'index peut se tromper de plusieurs images (pyramide de B).
- **À donner à `TimingRules`** : `Unjudged(cause)` et non `NotApplicable` quand un instant manque dans un TS ; `cadence_step`, calculé en ordre de présentation, `NotApplicable` à la première image du tronçon ; `decode_discontinuity` ; `low_delay`. L'index ne porte ni le mode « trick » (`DSM_trick_mode_flag` de l'en-tête PES : `trick_mode`) ni l'image AVC de 24 h (annoncée possible par `AVC_24_hour_picture_flag` du descripteur vidéo AVC : `avc_24h`). Les lire ; sinon, ne juger ni `tim-pts-missing` quand l'image de 24 h est possible, ni les règles que `trick_mode` tait.
- **Écart A/V sans objet** si la cadence est variable (`VariableRate`) ou `Measured` (`UnknownRate`, rendu par `AudioCurve::new`) : la vidéo n'a pas de référence. 25 images/s non déclarées à +300 ppm, audio synchrone : 1 080 ms/h de fausse dérive. Test de bout en bout. Décision du coordinateur (2026-12-27), réversible.

- [ ] **Étape 1 :** tests : `ts_drift_660_end_to_end` (pente, un `tim-margin-low`) ; `mp4_has_no_margin` ; `es_has_no_drift` ; `audio_choice` ; `narrow_peak_visible_at_file_scale` (un creux d'une image sur 1 h, 1 000 points) ; `curve_size_bounded` (24 h simulées ≤ 64 Mio, comptés dans l'espace de travail) ; `rerun_replaces_previous` ; `no_file_read` (lecteur compteur : 0 octet) ; `cancel_under_500ms` ; `other_video_run_kept` ; `panic_ends_as_failed` ; `pid_removed_then_back` ; `video_without_own_pcr_pid`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; durée sur `mpts_long` au rapport ; commit `feat(ma-open): analyse de timing, courbes min et max en base`.

### Task 7: moteur — séries, épisodes, réglages

**Fichiers :** créer `crates/ma-engine/src/{timing.rs,api/timing.rs}` ; modifier `api/{methods,job,settings,ts,mod,dispatch}.rs`, `launch.rs`, `report.rs`, `settings.rs`, `contract/engine-api.ts`, simulateur. Couvre `TIME.MARGIN.02` (seuil), `UI.TIMING.08` (moteur), `RPT.HINT.01` (détail du message).

**Interfaces, produit :**
```rust
pub fn timing_view(&self, session: SessionId, video: u32) -> Result<Reply<TimingView>, ApiError>;
pub fn timing_series(&self, session: SessionId, q: SeriesQuery) -> Result<Reply<TimingSeries>, ApiError>;
pub fn timing_picture(&self, session: SessionId, video: u32, decode_idx: u32) -> Result<Reply<PictureTiming>, ApiError>;
pub struct TimingView { video: u32, audio: Vec<AudioChoice>, duration: i64, breaks: Vec<BreakView>, curves: Vec<CurveInfo>, episodes: Vec<EpisodeView>, episodes_total: u64, timing: PassState, buffers: PassState,
  timing_wait: Option<AnalysisWait>, buffers_wait: Option<AnalysisWait>, unjudged: Vec<UnjudgedRule>, stale: bool /* fichier réécrit */ }
pub struct CurveInfo { id: CurveName, available: bool, reason: Option<NotApplicableName>, estimated: bool, max: Option<i64>, unit: CurveUnit, assumptions: Option<Assumptions>, cadence: Option<CadenceName> }
pub struct SeriesQuery { video: u32, audio: Option<u32>, curves: Vec<CurveName>, from: i64, to: i64, points: u32 }
pub struct TimingSeries { from: i64, to: i64, series: Vec<Series /* points {t, min, max}, null aux ruptures, stats */>, complete_to: Option<i64>, pictures: Option<Vec<PictureMark>> }
pub struct EpisodeView { id: String, severity: Severity, start: i64, end: i64, worst: i64, first_idx: u32, message: u64, hint: String /* clé Fluent */ }
pub struct PictureTiming { arrival_first, arrival_last, dts, pts, margin: Option<i64>, pes: Option<u64>, size: u32, eb_delay: Option<i64>, dts_derived: bool }
pub struct TimingSettings { drift_threshold_ms: u32 /* 40, 0 à 1000 */, buffers: BuffersLaunch /* OnOpen | AfterIndex */, timing: bool, buffer: bool }
pub enum AnalysisKind { …, Timing, Buffers }
```
`Timing` est lancée après l'indexation, quelle que soit la politique de décodage : elle ne lit pas le fichier. `analysis.launch = OnDemand` la retient jusqu'à l'ouverture de l'onglet. Changer le seuil la relance. Sous-famille coupée : ni message, ni LED ; la courbe reste.

**Recalage :**
- À reprendre, sans doublon : `PassState` (`api/sheet.rs`), `AnalysisWait`, la forme de `UnjudgedRule` et `VideoCheck` (état **par vidéo**). `start_analysis(kinds)` et l'annulation des tâches existent.
- `AnalysisKind::Buffers` et `buffers: PassState` paraissent au contrat dès cette tâche, mais la passe n'arrive qu'à la Tâche 14 : `available: false` et `Off` d'ici là.
- `JobKind` gagne `Timing` et `Buffers`. `Timing` n'est **pas** une passe de fichier (`file_pass: false`) : elle n'attend pas l'unique créneau (`MAX_FILE_PASSES` = 1).
- `Timing` ne lit que l'index : elle part aussi pour un MP4 distant.
- `select_video` lance `Timing` pour la nouvelle vidéo si elle n'a pas de résultat ; celui de l'ancienne reste.
- **Un seul message pour un PTS absent** : `tim-pts-missing` a un épisode par image ; masquer `ts-au-no-pts` sur la même image et le même PID. Le masquer aussi quand l'image a `PTS_DTS_flags` = 01 (`stamps.forbidden()`), que dit `tim-dts-without-pts`. Il reste partout ailleurs. Au-delà de 1 000 épisodes, l'image n'est plus dans la liste : `ts-au-no-pts` y reste visible, limite acceptée.
- **Vert d'une capture prise en cours de diffusion** (décision du coordinateur, 2026-12-28) : les images non jugées des seuls bords normaux (avant le premier PCR, avant le premier point d'accès, après le dernier PCR ; `is_edge`) n'empêchent pas le vert, mais sont dites, avec leur nombre (`count`) et la raison. Toute autre cause l'empêche. Un flux où rien n'est jugé n'est jamais vert, même si ses seules causes sont des bords (`partial` faux). À tester : bords seuls, bords et une perte, rien de jugé.
- **Premier point d'accès tardif** (décision du coordinateur, 2026-12-28) : « avant le premier point d'accès » n'est un bord normal que sur 10 s de flux au plus (un GOP long reste normal). Au-delà, toutes les images d'avant sont non jugées pour une autre raison (`AccessLate`), qui empêche le vert ; `TimingView.first_access` donne l'instant, pour dire « aucun point d'accès avant N s ». Test des deux côtés de la borne : 10 s justes, et une image de plus.
- **Sans objet, avec sa raison** : en faible délai déclaré, `buf-late` et `tim-margin-low` sont « sans objet : faible délai déclaré », jamais « conformes » ; de même en mode « trick ».
- `SettingsDialog/overridden.ts` nomme chaque réglage remplacé : y ajouter les nouveaux (Tâche 16).

- [ ] **Étape 1 :** tests : `timing_runs_after_index` ; `on_demand_waits_for_view` ; `threshold_change_updates_messages_without_reading` ; `series_window_and_stats` ; `break_yields_null` ; `picture_timing_values` (`TstdMux`) ; `message_detail_carries_hint` ; `sub_family_off_no_message` ; `second_video_keeps_first` ; `view_says_wait_reason` ; `remote_mp4_timing_runs_without_reading` ; `old_settings_file_gets_defaults` ; tests de contrat.
- [ ] **Étape 2 :** ÉCHEC, implémentation, contrat et simulateur (< 3 Mo) ; commit `feat(ma-engine): vue de timing, séries et réglages`.

### Task 8: interface — onglet Timing, dérive et défauts

**Fichiers :** créer `app/src/components/TimingView/{TimingView,DriftPanel,DefectList,Toolbar,CurveChart}.tsx`, `axis.ts`, `format.ts`, CSS et tests ; `Tabs/{tabs,tabLed}.ts` ; `store/app.ts` ; `locales/*/ui.ftl`. Couvre `UI.TIMING.01`, `.02`, `.05`, `.06`. Maquettes : `TimingView`, `TimingDerive*`, `TimingSain*`, `TimingQ2Selection`, `TimingQ3Deux`.

**Interfaces, produit :** store `timing { window: [from, to], open: { drift, buffer, defects }, maximized, episode }` ; `openTiming({ video, episode })`. `open` et `maximized` ne gardent que les **choix** de l'utilisateur (`null` : jamais choisi, d'après la fenêtre). `CurveChart` enveloppe uPlot : enveloppe min et max, ruptures, curseur commun, seuil, bandes de défaut ; repris par la Tâche 15.

**Recalage :**
- **Conflit de LED** : `useTabLeds.ts` compte les familles `["syntax", "video"]` pour l'onglet Syntaxe ; les messages `timing` et `buffer` (famille Vidéo) le coloreraient. Compter par sous-famille : l'onglet Timing prend `timing` et `buffer`, Syntaxe les exclut. `LedTab` gagne `"timing"`.
- À reprendre : `VideoSheet/check.ts` (`isJudged`, `gapsOf`, `allJudged`, `isRewritten`, `isStale`, `canLaunch`), `why.ts`, l'import à la demande d'uPlot de `BitrateView/BitrateChart.tsx`, `PanelChoices` et `shownHidden`.
- Tant que la passe des buffers n'a pas tourné, l'onglet n'est jamais vert : neutre, « buffers non contrôlés », avec le bouton.
- Panneau replié par défaut (petite fenêtre) : son état et le focus survivent, y compris au changement de vidéo. Les rangs d'images affichés disent leur ordre (décodage ou présentation).
- **Écart A/V** : il compare chaque piste à sa durée nominale. Une image absente, ou une cadence déclarée fausse (30 au lieu de 29,97 : 3,6 s/h), y paraît même si les PTS sont synchrones. Ni le libellé, ni l'infobulle, ni la piste de solution ne doivent en conclure à une désynchronisation.
- **Pente absente** : dire pourquoi (cadence mesurée, ou fenêtre de moins de 10 s), jamais 0.
- La source `fragment` n'a que les onglets vidéo et syntaxe (`tabs.ts`) : décider et tester ce que Timing y montre.

- [ ] **Étape 1 :** tests vitest : `zoom_is_shared` ; `cursor_follows_current_picture` et `click_goes_to_picture` ; `arrows_step_one_picture` ; `cursor_values_in_status_role` ; `defects_collapsed_at_1366x768_with_count` ; `prev_next_work_when_collapsed` ; `hint_only_under_selected` ; `not_applicable_says_why` ; `break_has_no_joining_line` ; `tab_only_for_video` ; `tab_led_counts_timing_and_buffer` ; `every_glossary_tip_has_both_languages`, au survol **et au focus** ; une seule surface agrandie ; `default_never_saved_as_choice` ; `folded_panel_keeps_state_and_focus` ; `led_green_only_if_all_judged` ; `syntax_led_ignores_timing` ; `never_curves_of_another_video` ; `rewritten_file_offers_reopen`. Le panneau Buffer existe, avec l'état « passe non lancée ».
- [ ] **Étape 2 :** ÉCHEC, implémentation ; Playwright à 1366 × 768 et 1920 × 1080, deux thèmes, sous `xvfb-run -a` ; commit `feat(app): onglet Timing, dérive et défauts`.

## Livraison 2 : buffers

### Task 9: crate `ma-buffer` — T-STD

**Fichiers :** créer `crates/ma-buffer/{Cargo.toml,src/{lib,fluid,tstd,messages}.rs,tests/{tstd,naive}.rs}`. Couvre `TSTD.MODEL.01`, `TSTD.EB.01`, `TSTD.OVER.01`, `TSTD.DELAY.01`.

**Interfaces, produit :**
```rust
pub enum Transfer { Leak { rbx: u64 }, Schedule }              // Schedule : HRD ou vbv_delay
pub struct TstdParams { pub tb_bytes: u32, pub rx: u64, pub mb_bytes: u64, pub eb_bytes: u64, pub transfer: Transfer, pub max_delay: i64, pub mb_must_empty: bool, pub low_delay: bool }
pub struct Entry { pub t0: i64, pub t1: i64 /* 1er et dernier octet */, pub bytes: u16, pub pes_header: u16, pub payload: u16, pub duplicate: bool }
pub struct Au { pub decode_idx: u32, pub payload_end: u64 /* rang du dernier octet d'ES */, pub removal: i64, pub judged: bool, pub on_time: bool }
pub trait Sink { fn level(&mut self, buf: Buf, t: i64, bytes: u64); fn fault(&mut self, rule: &'static MsgDef, decode_idx: u32, t: i64, value: i64); }
pub struct Tstd;  impl Tstd {
  pub fn new(p: TstdParams) -> Tstd;  pub fn packet(&mut self, e: &Entry, out: &mut dyn Sink);  pub fn access_unit(&mut self, au: &Au, out: &mut dyn Sink);
  pub fn schedule(&mut self, from: u64, to: u64, t0: i64, t1: i64);   // méthode Schedule : intervalle d'entrée dans EB
  pub fn save(&self) -> Vec<u8>;  pub fn restore(b: &[u8]) -> Option<Tstd>;
}
```
`fluid.rs` : niveaux en bits × 27 000 000 (`i128`), écoulement exact entre deux événements. File d'attente de MB et d'images bornée par le délai maximal ; au-delà de 65 536 images en attente, la simulation repart et le dit (`buf-unjudged`, raison `backlog`).

**Recalage :**
- `ma-buffer` ne dépend que de `ma-core` : `TstdParams` reçoit des nombres. C'est `ma-open` (Tâche 13) qui les tire de `VideoFacts` et de `ma-conform::tables` (`h264_limits`, `h265_limits`, `h265_cpb_factors`, `mpeg2_limits`), où `max_br` et `max_cpb` HEVC sont facultatifs.
- `fault` rend une image et un instant ; la mise en épisodes (`EpisodeTracker`, `ma-core`) se fait dans `ma-open`.
- Après une perte : ni accusation, ni vert ; `buf-unjudged` et `Unjudged` avec la cause, une fois par épisode. `low_delay` rend l'assèchement sans objet.
- **`Entry.t0` et `t1` doivent être dans la même base** : au paquet d'une nouvelle base, les octets 0 à 9 sont datés dans l'ancienne. L'appelant (Tâche 13) repart au nouveau tronçon ; `Tstd` ne doit ni paniquer ni boucler si `t1` < `t0`.
- Un instant `Extrapolated` (perte dans l'intervalle de PCR, après le dernier PCR, base non annoncée) donne `Au.judged = false`.

- [ ] **Étape 1 :** écrire la **simulation naïve** du test (`tests/naive.rs` : octet par octet, sans rien reprendre de `src/`). Tests : `equals_naive_h264`, `_hevc`, `_mpeg2_leak`, `_mpeg2_vbv_delay`, `_hrd_schedule` (1 000 multiplexages aléatoires à graine fixe chacun) ; `params_high40_without_hrd` ; `one_tick_late_errors_exact_time_ok` ; `one_byte_over_tb`, `_mb` ; `tb_busy_900ms_ok_1100ms_error` ; `delay_1200ms_mpeg2_only` ; `still_picture_60s` ; `duplicate_not_in_mb` ; `au_larger_than_eb_does_not_stall` ; `low_delay_underflow_silent` ; `start_mid_gop_no_fault` ; `save_restore_same_result` ; `extreme_rates_no_overflow`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; commit `feat(ma-buffer): modèle T-STD exact, H.264, HEVC et MPEG-2`.

### Task 10: SEI de timing — valeurs par image et colonne en ms

**Fichiers :** `crates/ma-h264/src/sei.rs`, `crates/ma-h265/src/sei.rs`, `crates/ma-mpeg2v/src/picture.rs`, créer `crates/ma-es/src/timing.rs` ; `crates/ma-ts/src/tables.rs` (descripteurs) ; `locales/*/engine.ftl`. Couvre `SYN.SEI.04`.

**Interfaces, produit :**
```rust
pub struct InitialDelay { pub delay: u32, pub offset: u32 }     // 90 kHz
pub struct BufferingPeriod { pub nal: Vec<InitialDelay>, pub vcl: Vec<InitialDelay>, pub concatenation: bool, pub cpb_delay_offset: u32, pub dpb_delay_offset: u32 }
pub struct AuTiming { pub buffering: Option<BufferingPeriod>, pub cpb_removal_delay: Option<u32>, pub dpb_output_delay: Option<u32>, pub vbv_delay: Option<u16>, pub vcl_bytes: u32, pub nal_bytes: u32 }
pub fn au_timing(codec: Codec, params: &[StoredParam<'_>], au: &[u8]) -> Option<AuTiming>;
pub struct TimingDescriptor { pub hrd_management_valid: bool }  // AVC §2.6.66, HEVC §2.6.97
pub struct StdDescriptor { pub leak_valid: bool }
```
`nal_bytes` compte le flux d'octets, préfixes de code de départ compris (Type II) ; `vcl_bytes` compte les unités VCL et de remplissage.

**Recalage :**
- **Largement fait par M8e** : `buffering_period` et `pic_timing` montrent déjà leurs délais en ms dans les deux codecs, au tick du SPS actif. Restent : `vbv_delay` MPEG-2 (90 kHz, 0xFFFF nommé) ; en HEVC `cpb_delay_offset`, `dpb_delay_offset`, `au_cpb_removal_delay_delta_minus1`, `pic_dpb_output_du_delay` ; les `covers("SYN.SEI.04")` ; et les **valeurs par image** (`SeiInfo` ne garde que `pic_struct`). Vérifier d'abord, ne pas refaire.
- `InitialDelay` naît dans `ma-core` dès cette tâche.
- `low_delay_hrd` : `Vui.low_delay_hrd` n'existe qu'en H.264. En HEVC, `low_delay_hrd_flag` est lu puis jeté (`ma-h265/src/vui.rs`) : l'ajouter à `ma_h265::Hrd`. `VideoFacts` ne le porte pour aucun codec : l'y ajouter, facultatif. MPEG-2 : `ma_mpeg2v::Sequence.low_delay`, à ne pas confondre avec `ma_core::facts::Sequence`.
- **Piège des descripteurs** : aucun descripteur STD ni « timing and HRD » n'est lu. Ne pas les ajouter à `VideoDescriptors` : la comparaison de M8e y verrait « PMT changée » et rendrait ses règles non jugées. Structure à part, avec un test `new_descriptors_do_not_change_conformance`.
- HRD du VPS quand le SPS HEVC n'en a pas : règle de M8e, à garder.

- [ ] **Étape 1 :** tests : `initial_delay_81000_is_900ms` ; `removal_delay_uses_active_sps_tick` ; `no_tick_no_ms` ; `vbv_delay_ffff_named` ; `au_timing_matches_trace_headers` (les trois entrées HRD) ; `truncated_sei_is_none` ; `descriptors_parsed`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; fuzz `syn_h264`, `syn_hevc`, `syn_mpeg2`, 60 s chacun, lancés ensemble (`--jobs`) ; commit `feat(syntaxe): SEI de timing par image, délais en ms`.

### Task 11: CPB déclaré, CPB estimé, accord avec le TS

**Fichiers :** `crates/ma-buffer/src/{cpb,estimate,hrd_output}.rs`, tests. Couvre `HRD.CPB.01`, `HRD.OUTPUT.01`, `TIME.HRD.01`, `BUF.EST.01`.

**Interfaces, produit :**
```rust
pub use ma_core::facts::HrdRate;                              // { bit_rate, cpb_size, cbr }, existe depuis M8e
pub struct HrdAu<'a> { pub decode_idx: u32, pub bits: u64, pub buffering: Option<&'a InitialDelay>, pub cpb_removal_delay: u32, pub dpb_output_delay: u32, pub concatenation: bool }
pub struct Cpb;  impl Cpb { pub fn new(s: HrdRate, tick: Rational, low_delay: bool) -> Cpb; pub fn push(&mut self, au: &HrdAu<'_>, out: &mut dyn Sink) -> HrdTimes; /* save, restore */ }
pub struct HrdTimes { pub arrival: (i128, i128), pub removal: i128, pub output: i128 }
pub struct StampAgreement;   // compare (DTS, PTS) à HrdTimes : tim-hrd-mismatch
pub struct OutputRegularity; // cadence fixe déclarée : tim-hrd-output
pub struct EstimatedCpb;  impl EstimatedCpb { pub fn new(rate: u64, size: u64) -> Self; pub fn push(&mut self, bits: u64, removal: i64, decode_idx: u32, out: &mut dyn Sink); }
pub struct Assumptions { pub rate: u64, pub size: u64, pub declared: bool, pub start_delay: i64 }
```
`InitialDelay` vit dans `ma-core`, réexporté par `ma-es`.

**Recalage :**
- `Schedule` du plan d'origine doublait `HrdRate` : retiré. Débits déclarés : `VideoFacts.bit_rate` (`DeclaredRate::Hrd { nal, vcl }`, `DeclaredRate::Vbv { bit_rate, buffer }`).
- Rien à comparer n'est pas un défaut de contrôle : sans HRD ni SEI de timing, `HRD.*` et `TIME.HRD.01` sont **sans objet** ; avec un HRD mais une SEI illisible ou un SPS perdu, ils sont **non jugés**, avec la cause.
- Un niveau déjà en faute (`vid-level-hrd-rate`, `vid-level-hrd-cpb`) ne se redit pas en `buf-cpb-*` : ces derniers ne parlent que de la simulation.
- En MP4, un préfixe de longueur (4 octets) remplace un code de début de 3 ou 4 octets : compter 4 partout fausse C-16 (environ 13 ticks de 90 kHz de trop par GOP sur `h264_hrd_cbr_mp4`). Reconstituer la taille Annexe B, ou ne pas juger C-16 (relecture de la Tâche 1).
- `quarter_cpb_faults` : `initial_cpb_removal_delay` y dépasse aussi la durée du CPB réduit (11 250 ticks), conséquence de la même faute.

- [ ] **Étape 1 :** tests : `clean_x264_cbr_vbr_x265` (NAL et VCL, tous les tests déclarés) ; `quarter_cpb_faults` (`h264_cpb_quarter` : test, image, valeur) ; `equals_naive_cpb` ; `initial_delay_bounds_c15_c16` ; `one_bit_over_cpb` ; `low_delay_underflow_silent` ; `concatenation_h265` ; `dts_agrees_on_clean_ts` ; `dts_shifted_one_picture` ; `wrong_output_delay_faults` ; `irregular_mp4_pts_no_error` ; `estimate_high40_30M_37500k` ; `estimate_never_overflows` (10 000 suites aléatoires) ; `estimate_underflow_is_info` ; `estimate_start_capped_1s` ; `unknown_level_no_curve`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; commit `feat(ma-buffer): CPB déclaré et estimé, accord entre horodatages et HRD`.

### Task 12: DPB et VBV

**Fichiers :** `crates/ma-h264/src/slice.rs` (opérations `memory_management_control_operation` gardées), `crates/ma-h265/src/slice.rs` (jeu de références gardé) ; créer `crates/ma-buffer/src/{dpb,vbv}.rs`, `crates/ma-es/src/marking.rs`, tests. Couvre `HRD.DPB.01`, `VBV.MODEL.01`.

**Interfaces, produit :**
```rust
pub enum Marking { Idr { no_output_of_prior: bool }, Sliding, Adaptive(Vec<Mmco>), Hevc { keep_poc: Vec<i32> } }
pub struct DpbPicture { pub decode_idx: u32, pub poc: i32, pub reference: bool, pub second_field: bool, pub output_needed: bool, pub removal: i128, pub output: i128, pub marking: Marking }
pub struct Dpb;  impl Dpb { pub fn new(size: u32, max_refs: u32) -> Dpb; pub fn push(&mut self, p: &DpbPicture, out: &mut dyn Sink); }
pub struct Vbv;  impl Vbv { pub fn new(size_bits: u64, rate: u64, low_delay: bool) -> Vbv; pub fn push(&mut self, decode_idx: u32, bits_after_start_code: u64, vbv_delay: u16, interval: i64, out: &mut dyn Sink); }
```
DPB : H.264 C.2, marquage 8.2.5 (fenêtre glissante, MMCO 1 à 6, références à long terme, paires de champs, `frame_num` manquants) ; H.265 C.3. Taille : `max_dec_frame_buffering` ou `sps_max_dec_pic_buffering_minus1` + 1, sinon le niveau. Temps de retrait et de sortie : HRD s'il existe, sinon DTS et PTS. Après une perte, un `frame_num` manquant n'est pas jugé jusqu'au point d'accès suivant.

**Recalage :**
- `ma-h264/src/slice.rs` : `marking()` ne rend que `has_mmco5`, et `no_output_of_prior_pics_flag` est lu puis jeté. `MAX_MMCO` = 66 borne déjà la liste. Le `SliceHeader` HEVC ne garde pas son jeu de références (`Sps.st_rps` existe).
- POC : `PocWalker` (`ma-es/src/syntax.rs`), à reprendre. Après une perte, ni le POC ni le DPB ne sont jugés jusqu'au point d'accès suivant, et c'est dit.
- `VideoFacts.references.dpb` HEVC n'est **pas** borné à 16 : au-delà, ne pas simuler (`vid-level-dpb` le dit déjà), et le noter non jugé.
- Dette de M8e : un PPS de couche SVC ou MVC de même numéro remplace celui de la base. Un DPB calculé avec lui serait faux : écarter les unités 20 et le PPS de couche, ou ne pas juger le flux.
- `vid-level-dpb` juge la taille **déclarée**, `buf-dpb-overflow` l'occupation **simulée** : textes distincts.
- `buf-vbv-rate` tolère un tick de 90 kHz : dans `mpeg2_vbv_cbr`, R(n) dépasse 3 Mb/s de 0,05 % au plus, par le seul arrondi de `vbv_delay` (relecture de la Tâche 1).

- [ ] **Étape 1 :** tests : `sliding_window_and_mmco` (octets construits, un cas par opération) ; `field_pair_is_one_frame` ; `dpb_clean_corpus` ; `dpb_one_over_faults` ; `dpb_exactly_full_ok` ; `hevc_rps_frees_pictures` ; `loss_not_judged_until_rap` ; `vbv_clean_cbr_vbr` ; `vbv_equals_naive` ; `vbv_under_faults` ; `vbv_ffff_never_overflows` ; `vbv_pulldown_intervals` (C.9 à C.12) ; `vbv_low_delay_silent` ; `vbv_first_and_last_not_judged` ; `all_idr_can_be_green` ; `layer_pps_does_not_replace_base` ; `hevc_dpb_above_16_not_simulated`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; les flux de conformité publics ITU-T déjà au corpus passent sans `buf-dpb-overflow` ; commit `feat(ma-buffer): DPB et VBV`.

### Task 13: passe `Buffers`

**Fichiers :** créer `crates/ma-open/src/buffers.rs`, `crates/ma-open/tests/buffers.rs` ; modifier `crates/ma-store/src/{curves,schema}.rs`, `crates/ma-open/src/registry.rs`. Couvre `BUF.PASS.01` (moteur), `BUF.CURVE.01`, `BUF.ROBUST.01`.

**Interfaces, produit :**
```rust
pub struct BuffersAnalysis;  impl BuffersAnalysis {
  pub fn run(&self, video: u32, cancel: &dyn Fn() -> bool, progress: &dyn Fn(f32)) -> Result<RunId, StoreError>;
  pub fn fine(&self, run: RunId, video: u32, from: AxisTime, to: AxisTime, cancel: &dyn Fn() -> bool) -> Result<FineCurves, AuReadError>;   // ≤ 1 s
}
pub struct FineCurves { pub curves: Vec<(CurveId, Vec<(i64, u64)>)>, pub pictures: Vec<PictureMark /* t, decode_idx, kind */> }
// curve_checkpoints(run, track, t, decode_idx, packet, state) : tous les 10 s, 64 Kio au plus chacun
```
TS : une passe de `PacketScanner` sur les seuls paquets de la vidéo ; instants par `ArrivalMap` ; `AuTiming` lu dans l'access unit assemblée. BMFF et ES : lecture des échantillons en fond (`read_background`). Paramètres reconstruits à chaque nouvelle séquence de M8e. Point de reprise trop gros : non écrit, le précédent sert.

**Recalage :**
- Modèle : `ma-open/src/check.rs` (thread gardé, `CheckState`, `settled_to`, contrôle final du fichier) et `pass_reader.rs` (segments perdus sautés avec leur cause, échec après 3 de suite, blocs de 1 Mio). Ne pas lire par `BlockCache` : il ne transmet pas `read_until` (dette A-m4) et l'annulation perdrait ses 500 ms.
- `BmffAuSource::read_background` est `pub(crate)` : la passe vit dans `ma-open`, cela suffit.
- C'est ici que `VideoFacts` et les tables de limites deviennent des paramètres (HbrFactor compris, par la fonction commune), et que les fautes deviennent des épisodes et des messages.
- Fichier réécrit ou qui grandit : tous les résultats de la passe sont caducs, courbe comprise. Dette C m4 : un fichier supprimé ou un serveur injoignable ne doit pas finir « complet ».
- Tables nouvelles dans `RUN_TABLES` ; `SCHEMA_VERSION` monte encore. Essais sur TS, ES et MP4, et sur un HLS dont un segment manque.
- **Dater chaque paquet à son passage** : attendre l'image suivante pour dater la fin de la précédente sortirait de la fenêtre d'`ArrivalMap` (image fixe de 60 s : 1 500 PCR à 40 ms, pour 1 024 gardés).
- **Paquet d'une nouvelle base** : ses octets 0 à 9 sont dans l'ancienne base, le reste dans la nouvelle ; `t0` et `t1` ne se comparent pas. Repartir au nouveau tronçon, dont la charge utile fait toujours partie.
- **`fine`** : une table ouverte au milieu du fichier renumérote les tronçons depuis 0 et ignore le débit d'avant. La commencer au moins deux PCR plus tôt, lui donner les pertes de ces intervalles, et retrouver le tronçon par `curve_segments`.
- Mêmes `PcrPoint` et mêmes pertes que la Tâche 6 (annonce perdue par l'index comprise) : une seule fonction pour les deux. L'itérateur voit l'annulation et garde l'erreur du store ; `Extrapolated` et `capped()` vont dans `unjudged`.

- **`ma-buffer` tel que livré (Tâche 9)** :
  - `Entry` porte en plus `decode_idx` et `judged` (faux dès qu'un instant est `Extrapolated` : TB et MB ne sont plus jugés jusqu'à ce qu'ils se vident). `Sink::fault` rend une `&'static EpisodeRule`, à donner telle quelle à `EpisodeTracker::hit` ; `Sink::unjudged(why, …)` demande un message `messages::unjudged` et une ligne `Unjudged`.
  - Ordre des appels : `access_unit` aussitôt après le paquet qui finit l'image ; en méthode `Schedule`, `schedule` **avant** les paquets de l'intervalle, donc garder une image d'avance (`vbv_delay` va d'un code de début d'image au suivant) ; `finish` à la fin de chaque tronçon.
  - Rangs d'octets comptés depuis le premier octet de charge donné au modèle, paquets répétés exclus.
  - Paramètres par `TstdParams::{avc, hevc, mpeg2}`, avec la tolérance d'un flux ; `Err(NoModel)` : pas de T-STD, à dire non jugé avec sa cause. Un code et un texte FR et EN par variante, jamais « raison inconnue » : `LevelLimit` (limite du niveau nulle ou démesurée), `NothingDeclared` (débit ou taille de buffer déclarés nuls), `RateTooHigh` (débit déclaré de plus de dix fois celui du niveau), `BufferTooLarge` (buffer déclaré plus grand que celui du niveau), `UnknownSchedule` (`target_schedule_idx` au-delà des CPB), `SeveralCpbs` (HEVC par fuite, plusieurs CPB). Faire la correspondance par un `match` exhaustif, et l'essayer sur chaque variante.
  - HEVC : donner tous les CPB du HRD NAL (`cpbs`) et `target_schedule_idx` (`target`). Par fuite avec plusieurs CPB : `SeveralCpbs`.
  - `Au.on_time` : marge de −313 ticks ou plus (`STAMP_TOLERANCE`), comme `buf-late` ; sinon les deux règles ne se raccordent plus.
  - Une image non jugée quitte EB dès son annonce : lui donner son DTS, même faux, ne retient pas les suivantes.
  - `Sink::unjudged` sort à chaque image (`Damaged`) ou nouveau départ (`ClockBreak`, `Backlog`) : regrouper par cause et par épisode avant d'écrire un message.
  - `buf-unjudged` n'a de texte que pour les raisons du modèle ; y ajouter celles de l'appelant (perte, chiffré, niveau sans limite, profil hors des tableaux, MPEG-1, `after-last-pcr` et les autres causes d'`UnjudgedWhy`, les dix de `NoModel`), sinon il dit « raison inconnue ».
  - Point de reprise : 13 à 18 Ko, mais 117 Ko mesurés quand MB garde 320 Ko, au-delà des 64 Kio prévus. Or un débordement est justement ce que l'on ouvrira : mesurer, et relever la limite s'il le faut.
  - Mode « trick » : méthode par fuite, et `Au.judged` faux (retrait des images B inconnu).
  - `low_delay` en HEVC a deux sources (Tâche 10) : pour exempter une image en retard, prendre `TimingDecl::low_delay` (vrai si le HRD du SPS ou celui du VPS le dit), comme le timing ; pour `CpbParams.low_delay`, `VideoFacts::low_delay_hrd`, celui du HRD dont viennent les débits.
  - `UnjudgedWhy::{Backlog, NoSchedule}` : noms à donner au contrat (`TimingReason`) à la Tâche 14 ; d'ici là, `Other`.

- **CPB, horodatages et estimation tels que livrés (Tâche 11)** :
  - `Cpb` : un objet par test déclaré (`HrdTest` : NAL ou VCL, `SchedSelIdx`), et **un `EpisodeTracker` par objet**, car les mêmes règles servent à tous. `messages::cpb_message` prend ses `CpbParams`.
  - `HrdAu` : une par access unit (`au_timings` en rend deux pour une paire de champs). `removal_delay` tel que codé ; `discardable` et `bla_without_rasl` d'après le type d'unité et `TemporalId` (HEVC seulement).
  - MP4 : donner la taille Annexe B si elle se reconstitue, sinon `nal_slack` = de combien elle peut se tromper (4 octets par unité, plus la taille des jeux de paramètres absents de l'échantillon). C-15 et C-16 ne sont alors plus jugés, et une faute doit dépasser le doute. Chaque abandon sort par `Sink::unjudged(UnknownSize, …)` : à chaque `buffering_period` après la première, et à chaque image dont le résultat dépend de la taille exacte. Le porter dans `unjudged` : il empêche le vert.
  - `skip(why, …)` à chaque image perdue, abîmée, sans jeu de paramètres, ou dont `AuTiming.unreadable` est vrai ; plus rien n'est jugé jusqu'à la `buffering_period` suivante. `Sink::unjudged` sort à chaque image : regrouper.
  - Nouveaux paramètres (SPS changé) : `finish`, puis un nouvel objet. `Sink::level` et les instants comptent depuis l'image où `HrdTimes.restarted` est vrai, pas sur l'axe du programme : placer la courbe par le DTS de cette image, qui correspond à son `HrdTimes.nominal`, et non à l'instant 0 (entrée de son premier bit) : instant du flux = DTS − `nominal` + instant du modèle.
  - HEVC avec `sub_pic_hrd_params_present_flag` : `UnjudgedWhy::DecodingUnit`, dit par l'appelant, pour les seuls tests par unité de décodage ; le HRD par access unit reste simulé.
  - `StampAgreement` et `OutputRegularity` : un seul objet, nourri par le premier test NAL (sinon VCL), car les instants nominaux ne dépendent guère du test. **`StampAgreement` : TS seulement** (H.222.0 ; TIME.HRD.01) : en MP4 l'échelle de temps peut être la milliseconde, et ses arrondis passeraient pour des fautes. Horodatages **portés** seulement, déroulés. Paire de champs : le DTS et le PTS d'un PES visent sa première access unit ; donner `None` au second champ, sauf s'il commence son propre PES ; PTS `None` si l'image n'est pas montrée. Objet neuf à chaque rupture de l'horloge du programme. `messages::stamp_message` demande l'horodatage de l'image `worst_idx` : le garder.
  - `OutputRegularity` seulement si la cadence est déclarée fixe (`fixed_frame_rate_flag` ; HEVC : `fixed_pic_rate_within_cvs_flag`, et `across` d'après `fixed_pic_rate_general_flag`). `ticks` : `output_ticks(…, None, …)` veut dire « `pic_struct` non déclaré par le SPS » ; si le SPS l'annonce mais que la SEI manque ou est illisible, donner `ticks: None`. `drops_prior` : `no_output_of_prior_pics_flag` de l'image, sauf en HEVC pour une CRA avec `NoRaslOutputFlag` = 1 autre que la première image, où il vaut 1 d'office (H.265 §C.3.2). Les dernières images d'un flux, qui peut être coupé, ne sont pas jugées.
  - Sans HRD ou sans SEI : `messages::no_hrd`, une fois. **Hors TS seulement** (BUF.EST.01), ensuite `Assumptions::new` et `EstimatedCpb` ; en TS, le T-STD suffit. `NoModel` a quatre variantes de plus (`NoClock`, `Extreme`, `UnknownLevel`, `UnknownRate`), soit dix textes à prévoir.
  - `HrdAu.time` : DTS de l'image sur l'axe du flux, ou instant déduit de la cadence. Il borne à 10 s l'attente de la première `buffering_period` ; au-delà, ou sans lui, `BufferingLate`, qui empêche le vert.
  - `HrdTimes.vague` (faible délai, taille incertaine) : `removal` et `output` ne sont pas sûrs. Le DPB (Tâche 12) ne doit pas juger ces images.
  - `UnjudgedWhy::{BeforeBuffering, BufferingLate, UnknownSize, HrdDelay, DecodingUnit}` : aussi à nommer dans `TimingReason` à la Tâche 14.

- **DPB et VBV tels que livrés (Tâche 12)** :
  - Références : `ma_es::RefsWalker` (fichier `refs.rs`, et non `marking.rs`), `None` en MPEG-2. `next(au)` rend une `PictureRefs` par image codée, donc deux pour une paire de champs : un appel à `Dpb::push` pour chacune. Sur `Err(cause)` : `Dpb::skip(cause, …)`. Après une perte ou une image abîmée : `skip`, puis au point d'accès suivant `walker.restart()` et `DpbPicture.access` vrai. Sans `restart`, il attend une IDR (HEVC : ou une BLA).
  - **`next` peut rendre une liste vide** : l'entrée ne contient que des images redondantes (H.264) ou une autre couche (HEVC). Ce n'est ni une perte ni une image : ni `push`, ni `skip`, ni point d'accès ; ses octets comptent dans le CPB et le T-STD, pas dans le DPB.
  - **PPS d'une couche SVC ou MVC** : `RefsWalker::new` ne sait pas de quelle couche vient un jeu gardé par l'index. S'il a gardé le PPS de la couche à la place de celui de la base, un départ en milieu de flux donne `Unreadable` jusqu'au PPS de base suivant : non jugé, jamais accusé. À numéros de SPS égaux entre base et couche, le PPS de la couche remplace toujours celui de la base.
  - **Rupture d'horloge** : en `Hrd` et en `Stamps`, à chaque nouveau tronçon (`discontinuity_indicator`, saut de PCR, raccord), un nouveau `Dpb`, ou `skip(ClockBreak, …)`. `Dpb::push` ne voit seul qu'un retrait qui recule de plus que la tolérance : il dit `ClockBreak` et attend un point d'accès. Un saut en avant ne se voit pas : il libère les images en attente, sans fausse erreur, mais peut en cacher une.
  - `DpbClock`, choisi une fois par séquence : `Hrd` si `HrdTimes` existe (`removal` et `output` tels quels) ; sinon `Stamps` en TS (DTS et PTS déroulés, en 1/`HRD_UNITS` de tick) ; sinon `Order` (MP4, ES), où l'instant ne sert qu'à dater. En `Stamps`, une image sans PTS propre a besoin d'un instant déduit (`h264_720p_pes_grouped`) ; sans lui, elle n'est pas jugée (`NoStamp`).
  - `HrdTimes.vague` : ne pas appeler `push`, mais `skip(UnknownSize, …)`. `HrdTimes.restarted` : les instants repartent, donc un nouveau `Dpb`.
  - Taille : `ma_conform::dpb_pictures` ; `None` : non jugé, avec `NoModel::UnknownLevel`. Nouveau `Dpb` dès que la taille, `max_num_ref_frames` ou l'horloge change. Plus de 16 images : `NoModel::DpbTooLarge`, onzième variante, à nommer elle aussi.
  - Des PTS faux peuvent aussi lever `buf-dpb-overflow` en `Stamps` (`h264_pts_swapped`, une fois) : conséquence de la même faute. La piste cite les PTS.
  - VBV : `AuTiming` porte `header_bytes` (jusqu'à la fin du code de début d'image) et `cadence` ; le reste de l'image va dans `body_bits`. Un `VbvPicture` par image codée, `halves` donné par `VbvIntervals::next`. Perte : `Vbv::skip` et `VbvIntervals::restart`. `finish` puis nouvel objet à la fin d'une séquence, ou si ses paramètres changent. `Vbv::new(p, at_start)` et `finish(at_end, …)` : vrais seulement au vrai début et à la vraie fin du flux, jamais à un changement de séquence, à une passe annulée ou à une lecture partielle. MPEG-1 : pas de VBV simulé, à dire.
  - `messages::dpb_message` (il prend l'horloge : la clause en dépend) et `vbv_message` ; un `EpisodeTracker` par objet.
  - Causes nouvelles d'`UnjudgedWhy`, à nommer dans `TimingReason` à la Tâche 14 (`Other` d'ici là) : `StreamEdge`, `SequenceEdge`, `Unreadable`, `UnknownRefs`, `MixedDelays`, `RemovalLate`. `StreamEdge` (vrai début, vraie fin) est un bord normal : `is_edge` le dit, et il n'empêche pas le vert. Les autres l'empêchent, `SequenceEdge` compris (décision du coordinateur, 2026-12-28).

- [ ] **Étape 1 :** tests : `ts_models_by_codec` ; `mp4_hrd_and_estimated` ; `es_declared_and_estimated` ; `fine_equals_full_simulation` (fenêtre au milieu, égale à une simulation complète) ; `single_picture_dip_visible` ; `partial_kept_after_cancel` ; `cancel_under_500ms` ; `loss_restarts_models` ; `parameters_change_mid_stream` ; `encrypted_not_judged` ; `hostile_hrd_and_pcr` ; `curves_counted_in_workspace` ; `rewritten_file_voids_all` ; `growing_file_says_reopen` ; `lost_segments_named` ; `pid_removed_then_back` ; `panic_ends_as_failed` ; `unjudged_listed`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; débit de la passe sur `mpts_long`, comparé à TR 101 290, au rapport ; commit `feat(ma-open): passe des buffers, détail exact d'une fenêtre courte`.

### Task 14: moteur — buffers

**Fichiers :** `crates/ma-engine/src/{timing,launch,report}.rs`, `api/{timing,methods}.rs`, contrat, simulateur. Couvre `BUF.PASS.01`, `BUF.EST.01` (API).

**Interfaces :** consomme la Tâche 13 ; remplit `CurveInfo.{max, estimated, assumptions}`, `TimingSeries.{pictures, complete_to}`, `PictureTiming.eb_delay`. Lancement par `start_analysis([Buffers])`, pour la vidéo choisie : pas de méthode nouvelle.

**Recalage :**
- **MP4 et fMP4 distants** : ni l'ouverture de l'onglet, ni le réglage « après l'indexation » ne lance la passe ; `buffers_wait = RemoteMedia` et le bouton. Précise `BUF.PASS.01`.
- La passe est une passe de fichier : elle attend l'unique créneau derrière TR 101 290 et le contrôle vidéo. L'état dit « en attente » et de quoi. Un lancement demandé par l'utilisateur ne doit pas rester derrière une passe automatique sans que ce soit dit.
- ES brut sans cadence déclarée sûre : aucune horloge, donc neutre avec la raison, jamais vert.
- `sheet.rs::counts` filtre déjà sur les sous-familles de conformité : vérifier que la fiche ne compte pas `timing` et `buffer`.
- Changement de vidéo pendant la passe : la passe de l'ancienne s'arrête, l'état relu après `select_video` est celui de la nouvelle.

- [ ] **Étape 1 :** tests : `not_started_until_view_opened` ; `after_index_setting` ; `reopen_does_not_rerun` ; `switch_video_mid_pass` ; `partial_series_has_complete_to` ; `restart_after_cancel` ; `estimated_flag_and_assumptions` ; `worst_cpb_test_first` ; `led_ignores_info` ; `remote_mp4_waits_for_request` ; `waits_for_slot_and_says_so` ; `not_green_with_unjudged` ; tests de contrat.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; commit `feat(ma-engine): passe des buffers et courbes par modèle`.

### Task 15: interface — panneau Buffer

**Fichiers :** `app/src/components/TimingView/{BufferPanel,BufferBand,EstimateBanner,ModelMenu}.tsx`, tests ; `StatusBar`. Couvre `UI.TIMING.03`, `UI.TIMING.04`, `BUF.PASS.01` (interface). Maquettes : `TimingQ1*`, `TimingMp4*`, `TimingPasse`, `TimingZoomFin`, `TimingMpeg2*`.

**Recalage :**
- Vrai motif et bouton pour chaque état : en attente du créneau, MP4 distant, annulée, en échec, fichier réécrit (« Rouvrir »).
- Barre d'état : plusieurs vidéos et plusieurs passes ; « Annuler » est coupé le premier sur une URL longue (dette T15 n6), à corriger ici puisque la passe s'annule de là.

- [ ] **Étape 1 :** tests vitest : `three_bands_each_with_max_line` ; `percent_changes_scale_only` ; `models_offered_by_content` ; `defect_has_colour_and_shape` ; `estimated_everywhere` (trait, bandeau, légende, infobulle ; aucune LED d'erreur) ; `banner_visible_when_maximised` ; `partial_is_hatched` ; `cancel_and_restart` ; `fine_window_shows_pictures`, avec numéro et type ; `status_bar_progress` ; `status_bar_names_video` ; `cancel_visible_with_long_url` ; `remote_mp4_reason_and_button` ; `unjudged_shown_not_green`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; Playwright, deux tailles, deux thèmes, sous `xvfb-run -a` : les trois bandes gardent au moins 40 px chacune à 1366 × 768 ; commit `feat(app): panneau des buffers`.

### Task 16: autres vues, réglages, export

**Fichiers :** `app/src/components/{DataPanel,ReportTable,SettingsDialog}/` (`TimingSection.tsx`), `crates/ma-engine/src/export/{csv,text}.rs`, `api/export.rs`. Couvre `UI.TIMING.07`, `UI.TIMING.08`, `RPT.HINT.01`, `EXP.TIMING.01`. Maquettes : `DataPanelTiming`, `ReportTiming`, `ReglagesTiming`.

**Décidé :** CSV, une ligne par image : `decode_index, picture_type, arrival_ms, dts_ms, pts_ms, margin_ms, cadence_gap_ms, av_gap_ms`, puis une colonne par buffer (`eb_bits`…) à l'instant du retrait, suffixe `_estimated` si estimé. Millisecondes à 6 décimales, point décimal, champ vide si sans objet.

**Recalage :**
- **L'export dit ce qui n'a pas été contrôlé** (leçon de M8e) : passe non faite, annulée ou en échec, règles non jugées et leur raison ; il nomme la vidéo quand il y en a plusieurs. En CSV, une passe absente laisse la colonne vide, jamais 0.
- `SubfamilyFilter` : `timing` et `buffer` sont nommées, pas rangées dans « Autres ».
- Rapport replié par défaut dans une fenêtre basse : Ctrl+Shift+R doit alors le montrer ou ne rien faire de caché ; « Voir dans Timing » aussi.
- Réglages : libellés dans `overridden.ts` ; un défaut n'est pas écrit comme un choix. Le réglage du seuil dit que 0 coupe trois règles : marge basse, écart à la cadence, écart A/V.
- Les messages d'horodatage donnent l'image et l'écart, pas les PTS et DTS bruts (`TIME.STAMP.01`, « les valeurs ») : le panneau Données doit les montrer, en 90 kHz, pour l'image du message.

- [ ] **Étape 1 :** tests : `picture_group_values`, marge négative en erreur ; `see_in_timing_opens_episode` ; `sub_family_filter` ; `threshold_applies_at_once` ; `settings_defaults` (40 ms, à l'ouverture, deux cases cochées) ; `csv_header_and_rows` ; `csv_estimated_suffix` ; `text_export_has_hints` ; `export_cancel` ; `text_export_says_pass_not_done` (non lancée, annulée, en échec, partielle) ; `text_export_names_video` ; `changed_settings_say_rerun`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; commit `feat(app): timing dans Données, Rapport et Réglages, export CSV`.

### Task 17: absence de faux positifs, fuzz, mesures, documentation

**Fichiers :** `crates/ma-engine/tests/timing_clean.rs` ; `fuzz/fuzz_targets/{timing,buffers}.rs`, `xtask/src/fuzz.rs` ; `xtask/src/measure.rs`, `crates/ma-engine/examples/session_bench.rs` ; e2e ; `docs/24-mesures-m8f.md`, `docs/05-*.md`. Couvre `BUF.CLEAN.01`, `BUF.ROBUST.01`, `PERF.TIMING.01`.

- [ ] `clean_corpus_no_timing_error_or_warning` sur toutes les entrées `clean`, réparties en groupes parallèles. Pour chaque message sur un flux de FFmpeg : preuve par la simulation naïve, écrite dans le document de mesures ; vrai défaut : l'entrée quitte la liste saine de cette règle ; sinon, corriger.
- [ ] `every_timing_rule_is_raised` : chaque règle du catalogue est **réellement levée**. Le test de M8e, `every_rule_has_a_faulty_case`, ne vérifie que l'existence du test cité ; ne pas le copier.
- [ ] Cibles `timing` (`ArrivalMap`, règles) et `buffers` (tous les modèles, `restore` compris), 60 s chacune ensemble (`--jobs`) ; `TARGETS` passe de 17 à 19 ; porte complète à la Tâche 18.
- [ ] Campagne complète `timeout 7200 cargo xtask measure` sur toutes les exigences `measure` de M8 et du MVP, reportée de M8d (la 0.9.1 est sortie sans elle) ; PERF.MP4.OPEN.01 jugé au seuil de l'option B.
- [ ] Banc `PERF.TIMING.01`, 3 tours : indexation, passe des buffers contre TR 101 290, redessin d'une fenêtre. Seuil manqué : optimiser, sinon présenter le chiffre au porteur sans changer le seuil.
- [ ] Dettes de M8e à mesurer ici : coût de l'index `messages_span` sur un flux qui produit beaucoup de messages (zone C m6) ; attente de TR 101 290 et des débits derrière le contrôle vidéo, **de bout en bout dans l'application**, buffers compris (zone C m2).
- [ ] `dash-segment-misaligned` (docs/05, « Reports de M8d », T10 m3) : un message par segment quand l'écart dérive. Le regrouper par `EpisodeTracker` si le changement reste petit ; sinon garder la dette et l'écrire.
- [ ] e2e : ouvrir `ts_drift_660`, aller au défaut suivant, au graphe, puis à l'image. Commit par sujet.

### Task 18: relecture globale et vague de correction finale

- **Dette à inscrire dans `docs/05-feuille-de-route-mvp.md`** : §2.7.5 exige aussi un PTS après un assèchement de EB quand `low_delay` = 1. Aucune règle du catalogue ne le contrôle.

- [ ] Relecture globale de **M8e et M8f ensemble** (demande du porteur du 2026-12-26), par le modèle le plus capable : `git diff 4736a04c..feat/m8f`. La Tâche 18 de M8e, faite avant sa fusion, ne la remplace pas. Une zone par relecteur (analyseurs et faits ; règles de conformité ; timing et buffers ; moteur et contrat ; interface), puis un relecteur pour ce qui passe d'une zone à l'autre : faits de M8e lus par les modèles de M8f, messages en double entre conformité, timing et TR 101 290, gravités cohérentes, coût cumulé des passes à l'ouverture, effets sur HLS, DASH et MP4 livrés par M8a à M8d.
- [ ] Une vague de correction ; relecture ciblée ; constats non corrigés dans `docs/05`.
- [ ] CI complète (`timeout 2700 xvfb-run -a cargo xtask ci`), porte de fuzz complète (`cargo xtask fuzz --jobs 6`), `cargo xtask trace` ; exigences couvertes à `implemented`.
- [ ] **Avis RUSTSEC-2026-0724 (`zbus`)**, ignoré dans `deny.toml` tant qu'aucun correctif n'existe (décision du porteur, 2026-12-27) : chercher une version stable de `tauri-plugin-single-instance` qui emploie `zbus` 6.9 ou plus. Si elle existe : mettre à jour, retirer l'exception de `deny.toml` et l'entrée de `docs/05`, essayer l'instance unique. Sinon : noter la date de la vérification dans `docs/05`.
- [ ] Bilan au porteur ; fusion locale **avec son accord**. Ni poussée, ni étiquette, ni version : la suite est M8g, puis la version complète (`docs/05`, « Version complète de M8 »).

La « Tâche 19 : version complète » est sortie de ce plan : elle est à la fin de M8g (`docs/05-feuille-de-route-mvp.md`, « Version complète de M8 »).

## Recalage (2026-12-27, sur 4ccc8386)

### Valeurs et noms relevés

| Nom | État |
|---|---|
| `SCHEMA_VERSION` | `"25"`, `ma-store/src/schema.rs` ; monte aux Tâches 3, 6 et 13 |
| `RECORD_BYTES` | 79, `ma-ts/src/index.rs` ; aussi `ES_RECORD_BYTES` 24, `BMFF_RECORD_BYTES` 40 |
| `HrdRate` | `{ bit_rate, cpb_size, cbr }`, `ma-core/src/facts.rs` ; dans `DeclaredRate::Hrd { nal, vcl }` |
| `Vui.low_delay_hrd` | `ma-h264` seulement ; HEVC : lu et jeté |
| `Sequence.low_delay` | `ma_mpeg2v::Sequence`, et `VideoFacts.output.low_delay` |
| `h264_limits`, `h265_limits`, `h265_cpb_factors`, `mpeg2_limits` | `ma-conform/src/tables.rs` ; rendent `Option` |
| `VideoFacts` | `ma-core/src/facts.rs` ; sans `low_delay_hrd` |
| `CorpusEntry.clean` | aucun message `vid-*`, règles DVB coupées |
| `RunKind` | `Tr`, `Bitrate`, `Syntax`, `Manifest` ; une analyse courante par genre |
| `MAX_FILE_PASSES` | 1, `ma-engine/src/sched.rs` |

### Conflits, et ce qui est retenu

| # | Conflit | Retenu | Tâches |
|---|---|---|---|
| C1 | `begin_run` efface l'analyse du même genre ; deux vidéos ne peuvent garder leurs courbes | analyse courante par (genre, piste) pour `Timing` et `Buffers` | 6, 13, 14 |
| C2 | `AuInfo.end` n'est pas un numéro de paquet : P2 demanderait une relecture | `packet_span` rangé dans l'index | 3, 6 |
| C3 | `StampFlags` employé en Tâche 1, créé en Tâche 3 ; `AxisTime`, `Rational`, `EpisodeTracker` partagés avec `ma-buffer`, qui ne dépend que de `ma-core` | types communs dans `ma-core`, créés par la première tâche qui s'en sert | 1, 2, 4, 5, 10, 11 |
| C4 | Le test des pistes de la Tâche 5 vise des règles créées aux Tâches 9 à 12 | il parcourt les règles définies ; chaque tâche ajoute les siennes | 5, 9, 11, 12 |
| C5 | `Schedule` double `HrdRate` ; `start_buffers` double `start_analysis` | doublons retirés | 11, 14 |
| C6 | Les messages `timing` et `buffer` coloreraient l'onglet Syntaxe | LED par sous-famille | 8 |
| C7 | Descripteurs de timing ajoutés à `VideoDescriptors` : conformité de M8e non jugée à tort | structure à part | 10 |
| C8 | `BUF.PASS.01` lance la passe à l'ouverture de l'onglet ; un MP4 distant n'est jamais lu sans demande | la règle du MP4 distant l'emporte | 14, 15 |
| C9 | `SYN.SEI.04` déjà fait en grande partie | la Tâche 10 est réduite au reste | 10 |
| C10 | `pic_timing` lu par l'index (Tâche 3), alors que M8e a déjà ralenti l'indexation | lecture minimale, mesurée ; + 2 % comptés depuis 4ccc8386 | 3, 17 |
| C11 | `AnalysisKind::Buffers` au contrat (Tâche 7) avant la passe (Tâche 14) | `available: false` entre les deux | 7, 14 |
| C12 | Retirer `clean` à une entrée pour une règle de timing l'ôterait aussi de la conformité | champ `timing_except` à part | 1, 17 |
| C13 | `AU_NO_PTS` et `tim-pts-missing` pour la même image | un seul message montré | 5 |

## Auto-revue

- **Dépendances :** 0 → 0b → 1 → 2 → 3 → 4 → 5 → 6 → 7 → 8 (livraison 1) → 9 → 10 → 11 → 12 → 13 → 14 → 15 → 16 → 17 → 18. Les Tâches 9 et 10 sont indépendantes l'une de l'autre ; la 0b l'est de toutes, mais passe d'abord.
- **Tâche la plus risquée :** la 12. Le marquage des images de référence H.264 n'existe pas dans le code ; seul `memory_management_control_operation` = 5 est lu aujourd'hui.
- **Éditions :** H.222.0 (08/2023), H.264 (08/2024), H.265 (07/2024), H.262 (02/2000, sans les amendements suivants).
