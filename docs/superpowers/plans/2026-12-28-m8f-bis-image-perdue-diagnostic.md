# M8f-bis — image perdue visible, export de diagnostic : plan de mise en œuvre

> **Pour les agents d'exécution :** SOUS-COMPÉTENCE REQUISE : superpowers:subagent-driven-development, tâche par tâche : un agent neuf par tâche, une relecture par tâche, puis une relecture globale (Tâche 13). Les étapes se cochent (`- [ ]`).

**Objectif :** une image dont il reste une trace dans une capture abîmée a sa case, son numéro et sa raison ; un cas rencontré ailleurs se transmet par un fichier texte sans nom réel ni contenu.

**Architecture :** `ma-core` porte la notion d'intégrité, commune à tous les formats. `ma-ts` reconnaît les images perdues : le découpeur sait fermer une image entamée, et une « porte » (`lost.rs`, calcul pur) retient quelques images après une perte, compte celles qui manquent d'après les DTS, puis les insère avant que les suivantes prennent leur numéro. Sans perte, la porte est traversée sans effet. Décodage, analyses, contrat et bandeau lisent cette intégrité. L'export est une tâche du moteur, avec un masquage champ typé par champ typé.

**Pile :** Rust 2024, React + TS, Fluent, Vitest, Playwright. **Aucune dépendance nouvelle.**

**Spec :** `docs/superpowers/specs/2026-12-28-m8f-bis-image-perdue-diagnostic-design.md` (approuvée le 2026-12-28). Exigences : `requirements/m8/image-perdue-diagnostic.yaml` (10, dont `PERF.LOST.01` en draft). Cause : `.superpowers/debug/first-iframe-missing.md` (non commité, présent dans la copie de travail principale seulement ; à donner aux agents des Tâches 1, 3, 4 et 5).

**Point de départ :** plan écrit le 2026-12-28 d'après `feat/m8f` à d58f8f5d, recalé le 2026-12-29 sur `main` à 7b1e0ce9 (fusion de M8f), base des mesures et de la relecture globale. Les corrections sont dans les tâches ; leurs raisons, marquées « R1 » à « R19 », sont dans la section « Recalage », en fin de plan. Aucun numéro de ligne n'est donné.

## Contraintes globales

- Branche `feat/m8f-bis`, tirée de `main` après la fusion de M8f. **Ni version, ni étiquette, ni poussée** (0.10.0 à la fin de M8g) ; fusion locale avec l'accord du porteur seulement.
- **Jamais accuser un flux conforme** : aucune case, marque ni gravité sans perte constatée ou octets reçus. Dans le doute, le résultat prudent. Un PTS estimé ou inconnu n'est la preuve de rien.
- **Jamais de vert sans jugement** : une image au début perdu est « non jugée » avec sa raison, et empêche le vert de l'analyse qui l'a sautée. **Exception (porteur, 2026-12-29)** : l'image coupée par le début de la capture (`CaptureStart`) est un bord normal, comme les bords de M8f : dite avec son nombre et sa raison, elle n'empêche pas le vert. Les autres causes (`SliceStart`, `PesStart`, `Nothing`, `BeforePmt`) l'empêchent. La Tâche 7 teste les deux cas.
- **La vraie cause** : une image dont le début est arrivé avant la PMT n'est pas « tronquée au début du fichier » ; un paquet embrouillé n'est pas une perte ; un nombre inconnu est dit inconnu.
- **Un flux sans perte qui commence sur un début d'image ne change pas d'un octet** : mêmes entrées, mêmes numéros, mêmes messages. `index_guard` et `corpus_align` verts **sans** refaire leurs empreintes ; seules les entrées du corpus qui portent une perte peuvent changer, une par une, chacune justifiée au rapport.
- **Le moteur n'émet aucun texte.** `MsgDef`, textes dans `locales/{fr,en}/engine.ftl` ; interface dans `ui.ftl`. Français : U+00A0 avant « : », U+202F avant « ; », apostrophe ASCII. `cargo xtask i18n check` vert.
- **Contrat seulement agrandi** (`contract_only_grows`) : champs optionnels, variantes nouvelles ; régénération dans la même tâche (`MA_BLESS=1 cargo nextest run -p ma-engine contract`, puis `cargo xtask mock record`).
- **Identité** : nom, machine, chemins `/home/<utilisateur>`, noms de fichiers et de serveurs réels jamais publiés : ni code, ni test, ni document, ni message de commit. Noms témoins fabriqués seulement. La capture du porteur n'entre pas dans le dépôt.
- **Garde de charge** : toute commande lourde (compilation, tests, corpus, fuzz, mesures, CI) passe par `systemd-run --user --scope -p CPUQuota=900% -p MemoryMax=18G -p MemorySwapMax=0 -p TasksMax=6000 nice -n 10 timeout <s> <commande>`. Les commandes ci-dessous sont écrites sans ce préfixe ; il est toujours dû.
- **Entrées hostiles** : aucune panique, boucle ni mémoire sans borne ; mémoire en rapport avec le nombre de paquets lus. Annulation en moins de 500 ms.
- Calcul en entiers ; aucun flottant dans une décision. `unsafe_code = "forbid"` hors de `ma-ffmpeg`.
- Indexation de `mpts_long` : au plus +2 %, comptés depuis le `main` de départ.
- Pas de passage par Claude Design : carte du bandeau et dialogue d'export existants. Deux thèmes, 1366 × 768, tests d'interface sous `xvfb-run -a`.
- Tests en local, sans Internet, sous `timeout`, ciblés pendant les tâches ; CI complète à la Tâche 13 seulement. Disque : veille sous 50 Go.
- `#[covers("ID")]` ou `covers("ID", …)` sur chaque test d'exigence ; seule la Tâche 13 passe une exigence à `implemented`.
- Commits par chemins explicites, terminés par `Co-Authored-By: <nom du modèle> <noreply@anthropic.com>` : chaque agent met le nom de son propre modèle.

## Points d'attention pour la revue

1. **Perte sur un autre PID** (audio, données) à côté d'un trou de cadence vidéo : aucune case (Tâche 4, `loss_on_another_pid_creates_nothing`).
2. **Segment HLS perdu** : une seule case « nombre inconnu », pas une par image du segment (Tâche 4, `lost_segment_gives_one_case`).
3. **Vidéo entrelacée codée par champs, un seul champ perdu** : l'image reste une seule entrée, abîmée ; aucun numéro décalé (Tâche 4, `one_lost_field_adds_no_picture`).
4. **Perte au moment du bouclage du PTS à 33 bits** : même nombre, et PTS des suivantes inchangés (Tâches 4 et 5, `loss_at_the_wrap`, `head_before_a_small_pts`).
5. **PES qui ne commencent pas sur une image** (`h264_720p_pes_split`, `h264_720p_pes_grouped`) avec une perte : aucune image coupée en deux, aucune fausse case (Tâche 3, `unaligned_pes_never_split_a_picture`).

## Choix de ce plan

- **B1 · Compter par les DTS, situer par les PTS.** Les DTS suivent l'ordre de décodage : l'écart entre les deux images datées qui entourent la perte donne le nombre d'images manquantes, donc leurs numéros de décodage, sans attendre. Les PTS des manquantes sont les places vides de la grille de présentation, connues quelques images plus tard.
- **B2 · La porte.** Une perte dans une image, ou entre deux, retient les images suivantes jusqu'à la décision, 64 access units au plus. Une image publiée ne change donc jamais.
- **B3 · « Début perdu » veut dire : aucun début de tranche lu** (MPEG-2 : en-tête d'image non lu). Une image dont une autre tranche se lit après le délimiteur reste « abîmée », car le décodeur en rend une partie aujourd'hui ; la déclasser serait un recul.
- **B4 · Une entrée au début perdu est aussi `damaged`.** Les analyses de M8e et M8f l'écartent déjà à ce titre ; les tâches suivantes ajoutent la raison exacte et ôtent son horodatage des calculs des voisines.
- **B5 · Sans preuve, pas de case.** Cadence variable : si l'écart admet « aucune image perdue », rien n'est ajouté, l'image d'avant reste abîmée. La case « nombre inconnu » demande au moins une image certainement perdue, ou une rupture d'horloge à l'endroit de la perte.
- **B6 · Tête de capture prudente.** Tous les octets d'avant le premier début de PES font **une** entrée, même si le PES groupait plusieurs images ; le message en dit la taille.
- **B7 · « Dégradée » se calcule à l'indexation**, en ordre de décodage : l'état est exact quel que soit l'endroit d'où l'on lit.
- **B8 · L'export est neutre de langue dans ses lignes** (noms de colonnes, codes, identifiants de messages et paramètres), et traduit dans son en-tête et ses titres.

## Structure des fichiers

| Fichier | Rôle |
|---|---|
| `crates/ma-core/src/integrity.rs` (nouveau) | intégrité, raison, compte, origine des horodatages |
| `crates/ma-testkit/src/cut.rs` (nouveau) | amputations d'un TS et carte naïve de ses images |
| `crates/ma-ts/src/lost.rs` (nouveau) | la porte : compte, places, tête de capture ; pur |
| `crates/ma-ts/tests/lost_pictures.rs` (nouveau) | toutes les variantes, contre le fichier intact |
| `crates/ma-es/src/framer.rs`, `crates/ma-ts/src/{pes,index,messages}.rs` | fermeture d'une image entamée, entrées, dépendance |
| `crates/ma-store/src/{frames,schema}.rs` | type inconnu, début perdu dans la table compacte |
| `crates/ma-decode/src/{plan,navigator}.rs`, `crates/ma-engine/src/frames.rs` | refus, saut, navigation |
| `crates/ma-engine/src/export/{names,diagnostic}.rs` (nouveaux) | noms fabriqués ; contenu de l'export |
| `app/src/components/ThumbnailBar/lost.ts` (nouveau) | libellés et détail d'une image perdue, partagés par les vues |

---

### Task 0: recalage après M8f

**Fichiers :** ce plan ; `docs/05-feuille-de-route-mvp.md`.

- [x] Vérifier que M8f est fusionné dans `main` et que plus aucun agent n'y travaille. Créer `feat/m8f-bis` depuis `main` ; noter ce commit : c'est la base des mesures et de la relecture globale.
- [x] Commiter la spec, les exigences et ce plan (`docs(m8f-bis): spec, exigences et plan`).
- [x] Vérifier chaque nom des blocs « Interfaces » contre le code, et corriger le plan. Relever dans une section « Recalage », en fin de plan : `SCHEMA_VERSION` (32 à l'écriture), `RECORD_BYTES` (85), les champs d'`AuInfo`, `FrameEntry`, `FrameInfo`, `FrameItem`, les variantes d'`UnjudgedWhy`, `TimingReason`, `UnjudgedReason` et `NotDecodableReason`, le nombre de cibles de fuzz, et ce que les Tâches 14 à 18 de M8f ont changé dans `ma-open/src/{timing,buffers}/`, `ma-engine/src/export/` et `TitleBar`.
- [x] Chercher tout nouvel emploi de `damaged`, `pts_estimated`, `PictureType` et `FrameEntry { … }` arrivé avec la fin de M8f, et le ranger dans la tâche qui le touche.
- [x] Temps d'indexation de référence : `index_bench --syntax index` (release) sur `mpts_long`, protocole de `docs/23-mesures-m8e.md` §6 ; garder ce binaire pour la Tâche 12.
- [x] Placer M8f-bis entre M8f et M8g dans `docs/05`. Commit `docs(m8f-bis): plan recalé après M8f`.

### Task 1: amputations de test et carte naïve

**Fichiers :** créer `crates/ma-testkit/src/cut.rs` ; modifier `crates/ma-testkit/src/lib.rs`. Sert à toutes les tâches ; aucun fichier de corpus nouveau (tout se fabrique en mémoire).

**Interfaces, produit :**
```rust
pub struct SourcePicture { pub decode: u32, pub pres: u32, pub pts: i64, pub dts: i64, pub kind: char /* 'I','P','B' */,
  pub reference: bool, pub packets: Vec<u64> /* numéros des paquets du PID, dans l'ordre */, pub first_slice: u64 /* paquet du début de la 1re tranche */ }
pub fn picture_map(ts: &[u8], pid: u16) -> Vec<SourcePicture>;
pub fn drop_packets(ts: &[u8], packets: &[u64]) -> Vec<u8>;      // retire, sans retoucher les compteurs
pub fn cut_before(ts: &[u8], packet: u64) -> Vec<u8>;            // garde PAT et PMT en tête, compteurs recalés
pub fn cut_before_raw(ts: &[u8], packet: u64) -> Vec<u8>;        // sans PAT ni PMT remises
pub fn scramble(ts: &mut [u8], packets: &[u64]);                 // transport_scrambling_control = 2
pub fn pmt_after(ts: &[u8], packet: u64) -> Vec<u8>;             // retire les PMT d'avant `packet`
pub fn split_heads(ts: &[u8], pid: u16) -> Vec<u8>;              // R1 : le paquet PUSI ne porte plus que l'en-tête PES et l'AUD
```
**`split_heads` (R1).** Dans le corpus, le début de la 1re tranche est dans le paquet PUSI de presque toutes les images : toutes les P et B, les I H.264 sauf la première du fichier, tout le MPEG-2. Aucune perte de paquet n'y donne « PES reçu, début de tranche perdu ». `split_heads` remet chaque PES en paquets : le paquet PUSI est bourré par son champ d'adaptation et ne porte plus que l'en-tête PES, et l'AUD s'il y en a un ; le reste commence au paquet suivant. Compteurs recalés, PCR gardés, mêmes octets d'ES, mêmes PTS et DTS. Il sert à `pes_received_slice_start_lost` ; les fichiers d'origine servent partout ailleurs.

`dts` de `SourcePicture` vaut `pts` quand le PES n'en porte pas (convention d'`AuInfo::dts`) ; `pts` et `dts` sont déroulés (`pts_wrap`).

`picture_map` a son propre lecteur (paquets, PES, codes de début), écrit d'après H.222.0 : il ne reprend rien de `ma-ts` ni de `ma-es`, sinon les tests se vérifieraient eux-mêmes. Vidéos servant de base : `h264_720p_nob`, `h264_720p_closed`, `h264_720p_recovery`, `h264_720p_pes_grouped`, `h264_720p_pes_split`, `h264_720p_pts_wrap`, `hevc_720p_main10`, `hevc_720p_open_gop`, `mpeg2_576i_closed`, `mpeg2_576i_open`, `mpeg2_pulldown`, `ts_no_aud`. Aucune vidéo du corpus n'est en H.264 ou MPEG-2 codée par champs (une image = deux access units) : `paired_fields(pictures: u32) -> Vec<u8>` en fabrique une, comme les tests de paires de champs de `ma-ts/src/index.rs`.

- [ ] **Étape 1 :** tests : `map_matches_ffprobe` (nombre, PTS, DTS et types de chaque vidéo ci-dessus, contre `ma_testkit::oracle::ffprobe_packets` et `ffprobe_frames`) ; `drop_keeps_every_other_byte` ; `cut_keeps_tables_first` ; `scramble_changes_two_bits_only` ; `split_heads_keeps_the_stream` (mêmes octets d'ES et même sortie de ffprobe ; début de la 1re tranche au 2e paquet au plus tôt). ÉCHEC attendu (module absent).
- [ ] **Étape 2 :** implémenter ; `cargo nextest run -p ma-testkit cut` vert ; commit `test(testkit): amputations d'un TS et carte naïve des images`.

### Task 2: intégrité dans le modèle et dans la base

**Fichiers :** créer `crates/ma-core/src/integrity.rs` ; modifier `crates/ma-core/src/{lib,media}.rs`, `crates/ma-ts/src/index.rs` (`Record`, `AuInfo`), `crates/ma-store/src/{frames,schema}.rs`, `crates/ma-open/src/{registry,readers}.rs` (`FrameInfo`), les constructeurs de `FrameEntry` et les `match` sur `PictureType`, dont ceux de `ma-engine` ; `PictureKind::Unknown` (`"UNKNOWN"`) entre donc au contrat dès cette tâche (R2 : `api/{frames,mod}.rs`, `convert.rs`, `export/{views,timing}.rs`, `contract/`). Prépare `LOST.PIC.01`. **Aucun changement de comportement.**

**Interfaces, produit :**
```rust
pub enum LostWhy { SliceStart, PesStart, Nothing, CaptureStart, BeforePmt }
pub enum CountDoubt { ClockBreak, VariableRate, UnequalDurations, SeveralLosses }
pub enum LostCount { One, About(u32), Unknown(CountDoubt) }
pub struct LostStart { pub why: LostWhy, pub count: LostCount, pub packets: Option<u8> }  // packets : au moins, 1 à 15 (compteur modulo 16)
pub enum Integrity { Whole, Damaged, StartLost(LostStart) }
pub enum StampSource { Read, Estimated, Unknown }
impl Integrity { pub fn is_start_lost(self) -> bool; pub fn to_parts(self) -> (u8, u8, u32); pub fn from_parts(code: u8, packets: u8, detail: u32) -> Option<Integrity>; }

PictureType { I, P, B, Unknown }
FrameEntry { …, pub start_lost: bool }
AuInfo, FrameInfo { …, pub integrity: Integrity, pub pts_source: StampSource, pub dts_estimated: Option<i64>, pub reference: bool, pub depends_on: Option<u32> /* decode_idx de la cause */ }
```
- `damaged` vaut `integrity != Whole` ; `pts_estimated` vaut `pts_source != Read`. `dts` garde son sens (R3 : lu, égal au PTS quand le PES n'en porte pas, `None` pour un PTS estimé) ; un DTS déduit va dans `dts_estimated`. En base, il emploie le champ `dts` de `Record`, `FLAG_DTS` absent, avec un bit dans l'octet des origines : `flags` n'a plus de bit libre.
- `SliceStart` : PES reçu, début de tranche perdu. `PesStart` : paquet de début de PES perdu. `Nothing` : aucun octet reçu. `CaptureStart` : la capture commence dans l'image. `BeforePmt` : son début est arrivé avant la PMT qui déclare la vidéo.
- `Record` gagne sept octets : code d'intégrité `u8`, origines et `reference` `u8`, `packets` `u8`, `detail: u32` (début perdu : le compte ; sinon `depends_on + 1`, 0 si rien). `RECORD_BYTES` passe de 85 à 92 et `SCHEMA_VERSION` de 32 à 33 (trois tests citent « 32 » : `bmff_tracks.rs`, `message_track.rs`, `store.rs`). `au_info_is_compact` fixe `Record` à 88 octets et `AuInfo` à 104 au plus : `Record` va à 96, sa borne ; celle d'`AuInfo`, jamais gardé par image, monte à sa nouvelle taille. `FrameEntry` doit rester à 32 octets (vérifié à la compilation par `RAPS_BOUND_BYTES`).
- Table compacte : pas d'octet de plus. Type inconnu = valeur 3 des deux bits du type ; début perdu = valeur 3 des deux bits de l'image de tête (relue `Leading::None`).
- `Debug` d'`AuInfo` et de `FrameEntry` n'écrit les champs nouveaux que s'ils sortent du cas ordinaire (comme `Unit::samples`). `index_guard` encode ses champs un à un ; c'est `align_golden` qui dépend de `Debug`, par `Alignment` (R4, Tâche 7).
- `AuMeta::picture` vaut `P` par défaut quand le PPS manque, sur un flux sans perte aussi : inchangé (R5). `Unknown` ne vient que d'une entrée au début perdu.

- [ ] **Étape 1 :** tests : `integrity_survives_its_parts` (toutes les variantes ; code inconnu → `None`) ; `compact_table_keeps_unknown_and_lost` ; `record_bytes_roundtrip_and_reject_garbage` étendu (R6 : pas de test d'ancien schéma, une base n'est jamais rouverte) ; `debug_is_unchanged_for_a_whole_picture`.
- [ ] **Étape 2 :** ÉCHEC, implémentation. Chaque `match` sur `PictureType` dit quoi faire d'`Unknown`, jamais « P » par défaut. `cargo nextest run -p ma-core -p ma-store -p ma-ts -p ma-open -p ma-decode -p ma-engine` ; contrat régénéré, `tsc` de `app` vert ; `index_guard` et `corpus_align` verts sans nouvelle empreinte ; commit `feat(ma-core, ma-store, ma-ts): intégrité d'une image, type inconnu, origine des horodatages`.

### Task 3: PES reçu, début de tranche perdu

**Fichiers :** `crates/ma-es/src/{framer,h264,hevc,mpeg2,lib}.rs`, `crates/ma-ts/src/{index,pes,messages}.rs`, `locales/{fr,en}/engine.ftl` ; créer `crates/ma-ts/tests/lost_pictures.rs`. Couvre `LOST.PIC.01`.

**Interfaces, produit :**
```rust
trait AuFramer { …
  /// Des octets manquent ici : l'access unit ouverte est entamée.
  fn lose(&mut self);
  /// Un PES commence ici. Sans effet si rien n'est entamé.
  fn pes_start(&mut self);
}
AuBoundary { …, pub start_read: bool }   // faux : aucun début de tranche lu (MPEG-2 : aucun en-tête d'image)
ResolvedAu { …, start_lost: Option<LostWhy>, lost_packets: Option<u8> }
EsChunk { …, lost_packets: Option<u8>, scrambled: bool }   // scrambled : le trou ne vient que de paquets embrouillés
```
Règles :
- Une access unit **entamée et sans tranche** est fermée au délimiteur d'image (AUD) suivant, ou à la première unité qui ouvre une image et dont le code de début est au premier octet d'un PES. Jamais à un SPS, PPS ou SEI au milieu du PES : ils sont à elle.
- Un PES **qui porte un PTS**, où des octets manquent, et où aucune image lue ne commence avant le PES suivant, donne une entrée : par la norme, un PTS annonce une image qui commence dans ce PES. Ses octets vont du premier octet de ce PES (ou de la perte si l'image d'avant y finissait) au début de l'image suivante. Un PES sans PTS n'en donne jamais (seconde moitié d'une image).
- L'entrée a `why = SliceStart`, PTS et DTS lus, type inconnu (R7 : en MPEG-2 aussi, puisque l'en-tête d'image n'est pas lu ; en-tête lu et tranches perdues : l'image est close de même, « abîmée », avec son vrai type), `rap` `None`, `leading` `None`, `start_lost` vrai. Elle ne sert ni à `last_rap`, ni à la recherche d'un point de reprise autrement que comme une image de référence.
- Trou dû aux seuls paquets embrouillés : aucun effet ici ; comportement d'avant.
- Message `ts-picture-start-lost` (`pid`, `bytes`, `packets` ; `Warning`, famille Vidéo), rattaché à l'image. `packets` = 0 : nombre inconnu ; le texte dit « au moins ».

- [ ] **Étape 1 :** tests dans `lost_pictures.rs` : `pes_received_slice_start_lost`, `#[covers("LOST.PIC.01")]`, sur `nob`, `recovery`, `closed`, `hevc_720p_main10`, `hevc_720p_open_gop` et `mpeg2_576i_closed`, chacune passée par `split_heads` (R1), pour une image I, une P et une B (selon la vidéo) : retirer du 2e paquet de l'image à celui de `first_slice` compris (ou 1 à 4 paquets, à partir du 2e, s'ils le contiennent), puis
```rust
assert_eq!(got.len(), intact.len());
for (g, s) in got.iter().zip(&intact) { assert_eq!((g.entry.pres_idx, g.au.pts_raw, g.au.dts), (s.pres, s.pts, Some(s.dts))); }
assert_eq!(lost, [k]);   // une seule entrée au début perdu : celle qu'on a amputée
```
  puis `pes_header_packet_alone` (toute la suite perdue) ; `other_slice_read_stays_damaged` (B3 : `h264_eos_middle`, deux tranches, par `split_heads`, début de la 1re perdu après le délimiteur ; MPEG-2, en-tête d'image lu et premières tranches perdues ; R8 : aucun fichier du corpus n'a quatre tranches en H.264) ; `no_aud_closes_at_the_pes` (`ts_no_aud`) ; `unaligned_pes_never_split_a_picture` (`pes_split`, `pes_grouped`, une perte à chaque paquet des 40 premières images : jamais plus d'entrées que d'images intactes) ; `scrambled_never_start_lost`, `#[covers("LOST.MSG.01")]` ; `healthy_framing_unchanged` (toutes les vidéos de la Tâche 1, `lose` jamais appelé).
- [ ] **Étape 2 :** ÉCHEC, implémentation ; tests des deux crates, `index_guard`, `corpus_align` ; fuzz `es_h264`, `es_hevc`, `es_mpeg2` et `ts_index`, 60 s, avec des appels à `lose` et `pes_start` dans les cibles `es_*` ; commit `feat(ma-es, ma-ts): image au début perdu quand son PES est reçu`.

### Task 4: images perdues au milieu du flux

**Fichiers :** créer `crates/ma-ts/src/lost.rs` ; modifier `crates/ma-ts/src/{index,messages,pes}.rs`, `locales/{fr,en}/engine.ftl`, `crates/ma-ts/tests/lost_pictures.rs`. Couvre `LOST.PIC.01`, `LOST.PIC.03`.

**Interfaces, produit :**
```rust
pub(crate) enum Missing { None, Exactly(u32), About(u32), Unknown(CountDoubt) }
/// `steps` : derniers écarts de DTS par image (16 au plus) ; `interval` : entre les deux images datées qui entourent la perte ;
/// `known` : images reçues entre elles ; `broken` : rupture d'horloge à l'endroit de la perte.
pub(crate) fn missing(steps: &[i64], interval: i64, known: u32, broken: bool) -> Missing;
/// PTS des `n` images manquantes, croissants ; `None` : la grille ne les donne pas. `seen` : PTS lus autour de la perte.
pub(crate) fn places(seen: &[i64], first_dts: i64, step: i64, n: u32) -> Option<Vec<i64>>;
pub(crate) struct Gate { /* access units retenues, 64 au plus */ }
impl Gate {
  pub(crate) fn push(&mut self, au: ResolvedAu, cadence: &Cadence, out: &mut Vec<Item>);   // sans perte : au va droit dans `out`
  pub(crate) fn flush(&mut self, cadence: &Cadence, out: &mut Vec<Item>);                  // fin du flux, piste figée
}
pub(crate) enum Item { Au(ResolvedAu), Lost(LostPicture) }
pub const MAX_LOST_PICTURES: u32 = 20_000;   // entrées ajoutées au plus par vidéo ; au-delà, une par perte
```
**Déclencheur :** une perte **du PID vidéo** (compteur, `transport_error_indicator`) ou du flux entier (synchronisation, segment perdu), dans l'image ou juste après elle. Ni perte d'un autre PID, ni paquets embrouillés.

**Compte** (`missing`), dans cet ordre :
1. `broken` (discontinuité annoncée ou déclarée, segment perdu) ou `interval` < 0 : `Unknown(ClockBreak)`.
2. Aucun écart connu avant la perte : ceux des images retenues après elle. Aucun non plus : `None` (rien ne le prouve).
3. `interval` > 900 000 (10 s) : `About(interval / médiane − 1 − known)`, `None` si ce nombre n'est pas positif (R10 : une image toutes les 12 s ne donne pas « environ 0 image »).
4. Au moins 4 écarts, tous à moins d'un huitième de la médiane : cadence fixe de pas `s` = moyenne ; `n` = `interval / s` arrondi. `n − 1` ≤ `known` : `None` (R9, B5). Écart à `n × s` de plus de `s / 4` : `Unknown(VariableRate)`. Sinon `Exactly(n − 1 − known)`.
5. Autrement, `a` = ⌈`interval` / plus grand écart⌉ et `b` = ⌊`interval` / plus petit⌋. `a` − 1 ≤ `known` : `None` (B5). `a` = `b` : `Exactly(a − 1 − known)`. Sinon `Unknown` : `UnequalDurations` si les écarts n'ont que deux valeurs, `VariableRate` au-delà.

Deux pertes dans deux images différentes entre deux images datées (PES groupés) : `Unknown(SeveralLosses)` au lieu d'`Exactly`. DTS non dignes de foi (`DtsTrust`) : comme sans écart connu.

**Places :** `places` cherche les places vides entre les PTS lus. La porte attend une image dont le DTS dépasse celui de la dernière manquante de 16 pas, ou 64 images, ou la fin : aucune image plus tardive ne peut avoir un PTS plus petit que son DTS. Nombre de places différent de `n` : `None` ; les entrées gardent leur nombre, donc les numéros de décodage restent justes, au PTS **inconnu**.

**Entrées :** `n` entrées à l'endroit de la perte, par PTS croissant, DTS estimés un pas après l'autre. Octets reçus après la perte et avant le PES suivant : ôtés à l'image d'avant (qui reste abîmée, PTS et DTS inchangés) et donnés à la dernière, `why = PesStart` ; les autres, `why = Nothing`, taille 0, position du premier paquet reçu après la perte. `About` et `Unknown` : une seule entrée, PTS inconnu.

**Pièges relevés dans le code :**
- L'index exige un PTS unique et croissant (R20) : un PTS inconnu y a une clé interne, juste après le plus grand PTS lu avant la perte. Jamais montrée : `pts_source = Unknown`.
- Le PTS d'une entrée ajoutée se calcule **par différence avec une image lue voisine**, jamais par `pts_unwrap` : une valeur ajoutée y décalerait de 2^33 toutes les suivantes.
- `learn`, `seg_pts`, `dts_steps`, `delays` et `reanchor` ne voient jamais une entrée ajoutée ; `see` d'un point de reprise la compte comme image de référence.
- Vidéo par champs : la porte compte des champs. Les manquants se regroupent par paires ; un champ seul dont l'autre est reçu ne fait pas d'entrée, l'image reçue devient `damaged`.
- Vider la porte dans `Track::finish`, avant `EntryBuilder::flush` : `freeze_removed` et la fin du flux y passent tous deux.
- Tant que la porte retient des images, `EntryBuilder::added` est en retard : les événements de syntaxe (`SyntaxEvents::{attach, bound}`) et les access units écartées (`EntryBuilder::skip`) doivent garder leur ordre (R11).
- `FrameInfo::offset` vient de `AuInfo::pes_packet` : pour une entrée ajoutée, c'est le premier paquet reçu après la perte.
- Une perte d'un multiple de 16 paquets est invisible au compteur : les essais choisissent des pertes d'un autre nombre (R12).
- `frame_of` (position → image) : une entrée sans octet commence au même paquet que la suivante ; la position rend l'image qui a des octets.

**Messages** (un par perte, sur la première entrée) : `ts-picture-missing` (`pid`, `count`), `ts-picture-missing-about` (`pid`, `count`), `ts-picture-missing-unknown` (`pid`, `why` parmi `clock_break`, `variable_rate`, `unequal_durations`, `several_losses`) ; tous `Warning`. Les deux derniers ajoutent que les numéros d'images suivants sont approximatifs.

- [ ] **Étape 1 :** tests purs : `counts` :
```rust
let s = [3600; 8];
assert_eq!(missing(&s, 3600, 0, false), None);        assert_eq!(missing(&s, 7200, 0, false), Exactly(1));
assert_eq!(missing(&s, 14_400, 0, false), Exactly(3)); assert_eq!(missing(&s, 7200, 1, false), None);
assert_eq!(missing(&s, 900_000, 0, false), Exactly(249)); assert_eq!(missing(&s, 903_600, 0, false), About(250));
assert_eq!(missing(&s, 7200, 0, true), Unknown(ClockBreak)); assert_eq!(missing(&s, -5, 0, false), Unknown(ClockBreak));
let film = [3003, 4505, 3003, 4505];                  // 3:2
assert_eq!(missing(&film, 7508, 0, false), Exactly(1)); assert_eq!(missing(&film, 12_012, 0, false), Unknown(UnequalDurations));
let vfr = [1500, 3000, 9000, 3600];
assert_eq!(missing(&vfr, 9000, 0, false), None);      assert_eq!(missing(&vfr, 18_000, 0, false), Unknown(VariableRate));
assert_eq!(missing(&[], 7200, 0, false), None);
assert_eq!(missing(&s, 8_700, 1, false), None);       // R9 : aucune image sûrement perdue
assert_eq!(missing(&s, 8_700, 0, false), Unknown(VariableRate));
assert_eq!(missing(&[1_080_000; 8], 1_080_000, 0, false), None);   // R10
```
  `ms_rounded_stamps_still_count` (pas de 2 970 et 3 060) ; `places_fill_the_grid` ; `places_refuse_a_wrong_number`.
- [ ] **Étape 2 :** tests dans `lost_pictures.rs`, sur les mêmes vidéos que la Tâche 3 : `pusi_lost_one_picture` (1 et 3 paquets), `whole_pictures_lost` (1, 2 et 3 images, dont une I et ses B) : nombre d'entrées, numéros et PTS de toutes les images reçues égaux à ceux du fichier intact, ensemble des PTS estimés égal à celui des images retirées ; `loss_inside_a_picture_adds_nothing` ; `long_loss_gives_one_case` (11 s) ; `clock_break_gives_one_case` ; `lost_segment_gives_one_case` ; `loss_on_another_pid_creates_nothing` ; `scrambled_run_creates_nothing` ; `cut_without_loss_creates_nothing` (compteurs recalés, trou de 80 ms) ; `one_lost_field_adds_no_picture` (`paired_fields`) ; `loss_at_the_wrap` ; `hostile_losses_are_bounded` (une perte tous les deux paquets, pas de 300 ticks : entrées ≤ `MAX_LOST_PICTURES` + pertes) ; `publish_period_changes_nothing` (publication à chaque paquet, ou à la fin).
- [ ] **Étape 3 :** ÉCHEC, implémentation ; `index_guard`, `corpus_align` ; passer en revue les entrées du corpus qui portent une perte (R13 : `tr_cc`, `tr_flood`, `tr_flood_5m`, `tr_pcr`, `tr_sync`, `tr_tei`, et les segments perdus de M8a ; `ts_tr` n'en a pas), porter les tranches changées dans `EXCEPTIONS` d'`index_guard`, une par une et avec leur raison, et écrire au rapport ce qui change et pourquoi ; fuzz `ts_index` 120 s ; commit `feat(ma-ts): une entrée par image perdue au milieu du flux`.

### Task 5: début de capture et images d'avant la PMT

**Fichiers :** `crates/ma-ts/src/{lost,pes,index,messages}.rs`, `locales/{fr,en}/engine.ftl`, `crates/ma-ts/tests/lost_pictures.rs`. Couvre `LOST.PIC.02`, `LOST.MSG.01`.

**Interfaces, produit :**
```rust
pub(crate) struct Head { pub bytes: u64, pub packets: u32, pub offset: u64, pub packet: u64, pub end: EsPos }
PesAssembler::head(&mut self) -> Option<Head>;     // octets d'ES reçus avant le premier début de PES, rendus une fois, à ce début
/// PTS de l'image tronquée en tête ; `next` : (PTS, DTS) des images lues après elle.
pub(crate) fn head_place(next: &[(i64, i64)], step: i64) -> Option<i64>;
```
Règles :
- Au moins un octet de charge vidéo, non embrouillé, reçu avant le premier début de PES du PID : une entrée en tête de l'ordre de décodage, taille = ces octets, `why = CaptureStart`. Si le PID a eu un début de PES avant d'être déclaré, ou si une PMT postérieure à la première le déclare : `why = BeforePmt`, puisque c'est l'analyseur, et non le fichier, qui n'a pas le début. Sans début de PES reçu avant la première PMT, l'image est bien coupée par le début du fichier : `CaptureStart`, même si la PMT arrive après elle (R14). La taille ne compte que les octets reçus depuis la déclaration.
- Jonction HLS déclarée, ou PID qui revient : pas une tête de capture.
- `head_place` : DTS supposé `d` = premier DTS − pas. Places candidates : `d` + chaque écart PTS − DTS vu parmi les images qui suivent, jusqu'au deuxième point d'accès ou 64 images, moins les PTS occupés. Le PTS n'est estimé que s'il y a **exactement une** candidate, qu'elle tombe **à l'intérieur** des PTS lus, et qu'elle est la **seule** place vide de cet intérieur. Sinon `None` : PTS inconnu, clé interne juste avant le plus petit PTS du segment, donc en tête du bandeau. Le PTS s'obtient par différence, et peut être négatif (piège de la Tâche 4).
- La porte retient les images de tête le temps de décider (même attente bornée), pour que l'entrée ait le numéro de décodage 0.
- Message `ts-capture-starts-mid-picture` (`pid`, `bytes`, `packets`, `why`) en `Info` : une capture coupée n'est pas un défaut du flux.
- Avant la première PMT : compter, par PID, les paquets à charge utile et les débuts de PES, depuis le premier paquet du fichier (la PAT peut manquer encore), et tant qu'un programme de la PAT n'a pas sa PMT. Quand une vidéo se déclare, message `ts-pictures-before-pmt` (`pid`, `pictures`, `packets`) en `Info`, si `pictures` > 0. Aucune entrée pour ces images entières.

- [ ] **Étape 1 :** tests : `every_cut_is_right_or_unknown`, `#[covers("LOST.PIC.02")]` : pour `nob`, `closed`, `recovery`, `hevc_720p_open_gop` et `mpeg2_576i_open`, couper aux 60 premières images, à 1/4, 1/2, 3/4 et au dernier paquet de chacune :
```rust
assert_eq!(got[0].why, LostWhy::CaptureStart);
assert!(got[0].source == Unknown && got[0].entry.pres_idx == 0 || got[0].au.pts_raw == intact[k].pts);   // juste ou inconnu, jamais faux
assert_eq!(rest_pts, intact_pts_after_k);
```
  `open_gop_i_is_estimated` (`recovery`, I coupée à 1/2 : PTS exact et `Estimated`) ; `never_takes_a_neighbour_hole` (coupe dans la première B d'un groupe dont la P est avant le fichier) ; `cut_on_a_picture_start_is_unchanged` (chaque début d'image : mêmes entrées, numéros et messages qu'avant la tâche, sur une empreinte prise **avant** l'implémentation) ; `head_before_a_small_pts` (premier PTS plus petit que le pas : les suivants inchangés) ; `scrambled_head_creates_nothing` ; `pmt_late_message_only`, `#[covers("LOST.MSG.01")]` (nombre exact d'images) ; `picture_across_the_pmt_says_so` ; `late_pmt_in_the_first_picture_is_a_capture_start` (R14) ; `returning_pid_has_no_head`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; `index_guard`, `corpus_align` ; fuzz `ts_index` 60 s ; commit `feat(ma-ts): capture commencée dans une image, images d'avant la PMT dites`.

### Task 6: dépendances et décodage

**Fichiers :** `crates/ma-ts/src/index.rs` (`EntryBuilder`), `crates/ma-decode/src/{plan,navigator,fake}.rs`, `crates/ma-engine/src/{frames,convert,messages}.rs`, `api/error.rs`, contrat, `app/src/i18n/errors.ts`, `locales/`. Couvre `LOST.UI.02` (moteur), `LOST.UI.01` (navigation).

**Interfaces, produit :** `AuInfo.depends_on` rempli ; `NotDecodable::StartLost` et, dans la même tâche, `NotDecodableReason::StartLost` avec son texte (R2 : conversions et table `NOT_DECODABLE` d'`errors.ts` sont exhaustives) ; `FakeSource::with_start_lost(self, decode_idx: u32)`.

Règles :
- **Tache** : une entrée au début perdu, ou une image abîmée qui sert de référence (`AuMeta::reference` ; HEVC : toujours, voir sa documentation), devient la cause de toutes les suivantes en ordre de décodage. La première cause depuis le dernier point d'accès est gardée : c'est l'image à nommer. Une B abîmée non référencée ne tache rien.
- Elle s'arrête au point d'accès suivant, lui-même exclu. Ses images de tête `Skippable` gardent la cause d'avant lui. Point de reprise : elle s'arrête à l'image R où la reprise est complète ; approché (`exact` faux), elle continue.
- `start_for` et ses variantes bornées : une cible au début perdu rend `StartLost` ; elle n'est jamais un départ. `Raps::decodable` rend la même réponse. Les images qui dépendent d'une perdue restent essayées : c'est le décodeur qui dit s'il les rend.
- `Navigator::send_next` saute une entrée au début perdu, sans la lire ni l'envoyer.
- **Clavier** : `first` et `last` ne changent pas (première et dernière décodables). « Précédente » et « suivante » en mode « Toutes » acceptent aussi une entrée au début perdu située avant `first` ou après `last`, sous la même borne `MAX_NAV_SCAN` ; sans elle, l'image de tête d'une capture ne serait jamais atteinte. Modes RAP et I : inchangés.

- [ ] **Étape 1 :** tests : `taint_runs_to_the_next_access` (I perdue de `nob` : toutes les P jusqu'à l'I suivante, exclue, avec sa cause) ; `leading_pictures_keep_the_old_cause` (`hevc_720p_open_gop`) ; `intra_refresh_clears_at_recovery_end` (`h264_360p_intra_refresh`) ; `lost_non_reference_b_taints_nothing` ; `lost_picture_is_not_decodable` ; `raps_decodable_matches_start_for_on_p_recovery` complété par des entrées au début perdu ; `navigator_skips_start_lost` ; `neighbours_decode_as_before` (code d'image lu dans les images rendues, avant et après la perte) ; `prev_reaches_the_lost_head` ; `goto_reaches_it`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; `cargo nextest run -p ma-decode -p ma-ts -p ma-engine frames` ; commit `feat(ma-ts, ma-decode): dépendance d'une image perdue, refus et saut au décodage`.

### Task 7: les analyses n'accusent ni ne blanchissent

**Fichiers :** `crates/ma-core/src/episodes.rs`, `crates/ma-open/src/{check,conform,syntax,readers}.rs`, `crates/ma-open/src/timing/{pictures,picture,walk,rate,order,audio}.rs`, `crates/ma-open/src/buffers/{pass,models,out}.rs`, `crates/ma-core/src/track.rs`, `crates/ma-ts/src/align.rs` (durée d'image), `crates/ma-align/src/core.rs`, `crates/ma-engine/src/{sheet,timing,buffers,convert}.rs`, `api/{sheet,timing}.rs`, `locales/{fr,en}/{engine,ui}.ftl`, `app/src/components/{VideoSheet/why,TimingView/format}.ts`. Couvre `LOST.ANA.01`.

**Interfaces, produit :** `UnjudgedWhy::StartLost` (code `start-lost`), `TimingReason::StartLost`, `UnjudgedReason::StartLost` (code `start_lost`, compté par `of_lost_pictures`) ; `Pic { …, start_lost: bool, pts_source: StampSource }` ; `SeqStats` et `Alignment` : champ optionnel d'images au début perdu ; `Debug` d'`Alignment` ne l'écrit que s'il est présent (R4 : `align_golden` garde ses empreintes). Listes à tenir : `REASONS` de `ma-engine/src/timing.rs` (53 aujourd'hui), `reason()` de `timing.rs` et de `sheet.rs`. `UnjudgedWhy::StartLost` n'est ni `is_edge` ni `is_exempt` (R16). Version de l'état gardé par la passe des buffers (`pas2`) à monter si son contenu change.

| Analyse | Ce qui doit être vrai |
|---|---|
| Conformité, syntaxe | l'entrée n'est ni lue ni jugée ; jeux de paramètres tenus pour caducs après elle, comme après un segment perdu ; la fiche n'est plus « sûre » et dit pourquoi |
| Dérive, cadence, ordre, écart A/V | elle ne sert de référence à aucun pas ; l'image d'après est jugée comme après une perte (`Cut::Hole`) |
| Buffers (T-STD, CPB, DPB, VBV) | modèles repartis après elle ; aucune taille ni DTS d'elle ; `RefsWalker::restart` au point d'accès suivant |
| Alignement audio | entrée au début perdu, PTS estimé ou inconnu : unités non rattachées, avec la raison ; PTS lu : inchangé. Une image entière au PTS estimé (PES groupés) garde ses unités, comme aujourd'hui (R15) |
| Durée d'une image | une voisine au PTS inconnu est sautée ; au PTS estimé, elle compte |
| Tailles et débits par image | elle est exclue des statistiques par image et par type, et comptée à part ; le débit du PID, lui, compte ses octets |
| Points d'accès | jamais un point d'accès ni un premier point d'accès |

- [ ] **Étape 1 :** tests dans `crates/ma-open/tests/lost_analyses.rs` (nouveau), sur les amputations des Tâches 3 à 5 des vidéos `clean` : `no_error_from_a_lost_picture` (aucun message `vid-*`, `tim-*` ni `buf-*` de plus que sur le fichier intact) ; `each_analysis_says_start_lost` (raison présente et comptée, pour chacune) ; `not_green_with_a_lost_picture` (fiche, timing, buffers) ; `sheet_not_sure`, `#[covers("LOST.ANA.01")]` ; `sizes_ignore_it` ; `previous_duration_ignores_unknown_pts` ; `alignment_says_why` ; `estimated_pts_accuses_nobody` ; dans `ma-core`, la liste des causes et celle des textes restent complètes.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; `cargo nextest run -p ma-open -p ma-engine -p ma-align` ; commit `feat(ma-open, ma-engine): image au début perdu exclue des analyses, avec sa raison`.

### Task 8: contrat et textes du moteur

**Fichiers :** `crates/ma-engine/src/api/{frames,error,ts}.rs`, `crates/ma-engine/src/{frames,convert,image,messages}.rs`, `crates/ma-engine/src/export/{csv,text,views}.rs`, `contract/`, `crates/ma-engine/examples/record_mock.rs`, `locales/{fr,en}/{engine,ui}.ftl`, `app/src/i18n/errors.ts`. Couvre `LOST.UI.01`, `LOST.UI.02` (API).

**Interfaces, produit :**
```rust
FrameItem { …, lost?: LostPicture, pts_unknown?: bool, dts_estimated?: number, degraded_by?: DegradedBy }
LostPicture { why: LostWhyName, count: LostCountView, packets_min?: number }
LostCountView = { type: "one" } | { type: "about", pictures: number } | { type: "unknown", why: CountDoubtName }
DegradedBy { pres_idx: number, decode_idx: number, lost: boolean /* perdue, sinon abîmée */ }
NotDecodableReason { …, MissingReference }        // StartLost : Tâche 6 ; PictureKind::Unknown : Tâche 2
ApiError::NotDecodable { reason, missing?: number /* pres_idx de la cause */ }
```
- `pts` vaut `null` au PTS inconnu ; la clé interne ne sort jamais, ni ici, ni en CSV, ni dans le panneau Données.
- Une image qui a une cause et que le décodeur ne rend pas (R17 : `Outcome::Missing` est privé ; il sort en `FrameError::Decoder` de genre `InvalidData`, que l'image soit absente ou son AU refusée) rend `NotDecodable { MissingReference, missing }` au lieu de `decode-failed`. Sans cause connue : comme avant.
- `syntax_frame` et `frame_data` d'une entrée sans octet : `NotDecodable { StartLost }`, pas une erreur interne.
- Un enregistrement du simulateur sur une vidéo amputée : une image I au début perdu, une paire d'images perdues, une tête de capture.

- [ ] **Étape 1 :** tests : `window_shows_lost_pictures` ; `unknown_pts_is_null_everywhere` (fenêtre, données, CSV, texte) ; `degraded_names_the_cause` ; `missing_reference_names_the_picture` (I perdue de `nob`, décodage réel) ; `syntax_of_an_empty_entry` ; `report_message_leads_to_the_picture` (`report_target` de chacun des messages des Tâches 3 à 5) ; `contract_only_grows`.
- [ ] **Étape 2 :** ÉCHEC, implémentation, régénération du contrat et des enregistrements ; `cargo xtask i18n check` ; commit `feat(ma-engine): images perdues et dégradées au contrat`.

### Task 9: bandeau, vue et panneau Données

**Fichiers :** créer `app/src/components/ThumbnailBar/{lost.ts,lost.test.ts}` ; modifier `ThumbCard.tsx`, `ThumbnailBar.css`, `VideoView/VideoView.tsx`, `DataPanel/DataPanel.tsx`, `app/src/i18n/errors.ts`, `locales/{fr,en}/ui.ftl`, `app/tests/`. Couvre `LOST.UI.01`, `LOST.UI.02`.

**Interfaces, produit :** `lostLabel(t, lost): string` et `lostDetail(t, item): string[]`, partagés par la carte, la vue et le panneau.

Libellés de la case (la raison exacte est au survol et à la sélection) :

| Cas | Français | Anglais |
|---|---|---|
| `slice_start`, `pes_start`, `before_pmt` | Début perdu | Start lost |
| `capture_start` | Tronquée au début du fichier | Cut at start of file |
| `nothing`, compte 1 | Perdue | Lost |
| compte approché | Environ { $n } images perdues | About { $n } pictures lost |
| compte inconnu | Perte, nombre d'images inconnu | Loss, unknown number of pictures |
| autre image que rien ne permet de décoder | non décodable (inchangé) | inchangé |
| marque d'une image abîmée ou dépendante | Dégradée | Degraded |

- Détail, dans l'ordre : raison en une phrase ; octets reçus ; position et paquet ; « au moins { $n } paquets perdus », ou « nombre de paquets perdus inconnu » ; PTS suivi de « estimé », ou « PTS inconnu ». Compte approché ou inconnu : « Les numéros des images suivantes sont approximatifs. »
- « Dégradée » se voit sans survol, sur la miniature décodée, avec une forme en plus de la couleur ; au survol : ses propres octets perdus, ou « peut dépendre de l'image { $n }, perdue » (ou « abîmée »). Texte au conditionnel : la dépendance est possible, pas démontrée.
- Type inconnu : badge « ? » avec son infobulle ; `aria-label` avec le libellé, pas « type UNKNOWN ».
- Miniature refusée par le décodeur : « non décodable » et la raison qui nomme l'image, au lieu d'un cadre vide.
- Grande vue : titre = libellé, corps = détail, boutons existants (image I suivante, message du rapport).

- [ ] **Étape 1 :** tests vitest : `label_for_each_case` ; `detail_says_estimated_or_unknown` ; `degraded_mark_without_hover` ; `missing_reference_names_the_picture` ; `unknown_type_badge` ; `lost_card_selectable_by_keyboard` ; `video_view_shows_the_detail` ; `data_panel_no_internal_pts` ; `both_locales_have_every_label`. Playwright, deux tailles, deux thèmes : les libellés tiennent dans la carte la plus étroite, au besoin sur deux lignes, jamais coupés ; contraste vérifié par `app/src/test/contrast.ts`.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; commit `feat(app): image perdue et image dégradée dans le bandeau`.

### Task 10: export de diagnostic, moteur

**Fichiers :** créer `crates/ma-engine/src/export/{names,diagnostic}.rs`, `crates/ma-engine/tests/diagnostic.rs` ; modifier `export/mod.rs`, `engine.rs`, `session.rs`, `image.rs`, `api/{export,methods,ts,mod}.rs`, `messages.rs`, `crates/ma-ffmpeg/src/lib.rs`, `crates/ma-app/src/lib.rs`, `crates/ma-bridge/src/main.rs`, `crates/ma-desktop/src/test_support.rs` et les autres constructeurs d'`EngineOptions` (tests, exemples), contrat, `locales/{fr,en}/engine.ftl`. Couvre `DIAG.EXPORT.01`, `DIAG.PRIV.01`.

**Interfaces, produit :**
```rust
pub struct DiagnosticExport { pub path: String, pub picture: Option<DiagnosticPicture>, pub lang: Option<Locale> }  // picture : { video, pres_idx }
pub struct ExportDiagnostic { pub job: JobId }
Engine::export_diagnostic(&self, session: SessionId, req: DiagnosticExport) -> Result<Answer<ExportDiagnostic>, ApiError>;
EngineOptions { …, pub versions: Versions }      // { app: String, ffmpeg: String }, donnés par le binaire ; Default : inconnues, et dites telles
ma_ffmpeg::version() -> String                   // av_version_info(), nettoyé à [0-9A-Za-z.+~-]
pub(crate) struct Names { … }                    // une même valeur donne toujours le même nom fabriqué
impl Names { fn file(&mut self, &str) -> String; fn folder(…); fn host(…); fn url(&mut self, &str) -> String; fn text(&mut self, &str) -> String }
pub const DIAG_FIRST_PACKETS: u32 = 500;  pub const DIAG_AROUND_PACKETS: u32 = 200;  pub const DIAG_MAX_BYTES: u64 = 4 << 20;
```
**Disponibilité :** toute session ouverte, en cours d'ouverture, en attente d'un format **ou en échec**. `session_and_media` la refuse aujourd'hui sans média : la méthode part d'`open_session`, qui accepte une session en échec tant qu'elle n'est ni fermée ni remplacée. Sans média, l'export garde l'erreur (type, raison et code, sans son texte), le journal, et les paquets si le fichier local se lit et est un TS ; sinon il dit pourquoi ils manquent. Une session remplacée ou fermée n'est plus exportable.

**Contenu, dans l'ordre :** en-tête (ce que le fichier contient et ne contient pas, dont le texte de FFmpeg ; noms fabriqués ; à relire avant envoi) ; versions, système (`NAME` et `VERSION_ID` d'`/etc/os-release`, architecture ; ni noyau ni nom de machine), mode de décodage et replis ; conteneur, programmes, pistes, codecs, avancement de l'indexation ; paquets ; entrées d'index ; messages (compte par identifiant, puis les 500 premiers) ; journal ; décodage autour de la sélection.
- **Paquets** : numéro, PID, compteur, PUSI, embrouillage, erreur, champ d'adaptation (longueur, drapeaux, PCR), en-tête PES (`stream_id`, longueur, PTS, DTS), types d'unités vidéo. Les 500 premiers du fichier ; 200 avant le premier paquet de l'image et 200 après le dernier, plages réunies si elles se touchent ; d'une image de plus de 400 paquets, les 200 premiers et les 200 derniers. Lus par `read_bytes` (variante HLS) ou dans le fichier. MP4, ES : « pas de paquets TS ».
- **Entrées** : celles qui touchent ces paquets, 400 au plus : numéros, type, PTS et DTS avec leur origine, intégrité, point d'accès, cause, réponse de `start_for`.
- **Décodage** : la session garde les 256 dernières issues d'images (rendue, corrompue, refusée, code) et les replis. L'export **ne lance aucun décodage** ; une image jamais demandée est dite telle.
- **Bornes** : chaque section a la sienne ; au-delà, une ligne dit combien de lignes manquent. 4 Mio en tout.

**Masquage :**
- Aucune recherche-remplacement : l'écrivain n'accepte que des nombres, des codes connus du programme et des noms sortis de `Names`. Un type `Safe` sans constructeur depuis une `String` quelconque le rend vrai à la compilation.
- `Param::{Int, UInt, Pid}` sont écrits. `Param::Text` devient `texte-N`, sauf les couples (message, paramètre) d'une liste fermée dont chaque valeur est une constante du code (par exemple `clause`).
- URL : schéma gardé, hôte, port, chemin, paramètres et identifiants remplacés ou ôtés. `NetFailure.url` contient les identifiants tels que saisis (décision du porteur du 2026-12-22) : ne jamais passer par son `message()`.
- Le paramètre `detail` de `decode-fallback` est du texte de décodeur : remplacé.
- Le journal (`lifecycle`) couvre toutes les sessions depuis le lancement : mêmes règles, y compris pour les fichiers ouverts avant celui-ci.
- Noms de service et de fournisseur, langues libres, métadonnées, `scheme` d'événements, noms de rendus : remplacés.

- [ ] **Étape 1 :** tests : `no_real_name_in_the_file`, `#[covers("DIAG.PRIV.01")]` : noms témoins uniques (dossier, fichier, hôte, utilisateur, mot de passe, paramètre d'URL, nom de service, nom de rendu, fichier ouvert avant), cherchés en clair, encodés en URL, en base64 et en hexadécimal ; nom de machine et d'utilisateur réels du poste de test absents aussi ; `no_payload_byte` (charge vidéo et audio remplie d'un motif témoin : aucune suite de 4 octets, en hexadécimal ni en décimal) ; `every_text_param_is_masked_or_listed` (tout le catalogue) ; `same_name_same_alias` ; `failed_open_still_exports` (fichier sans vidéo, URL injoignable avec identifiants) ; `while_indexing_says_partial` ; `packet_ranges` (sélection au début, au milieu, à la fin ; plages réunies) ; `mp4_says_no_packets` ; `decoding_never_started` ; `size_is_bounded` (fichier hostile à 100 000 messages) ; `header_says_what_is_missing` ; `cancel_leaves_no_file`.
- [ ] **Étape 2 :** ÉCHEC, implémentation, contrat ; commit `feat(ma-engine): export de diagnostic à noms fabriqués`.

### Task 11: export de diagnostic, interface

**Fichiers :** `app/src/components/{ExportDialog/ExportDialog,TitleBar/TitleBar,TitleBar/HelpMenu,AppShell/AppShell,ErrorDialog/ErrorDialog}.tsx`, `locales/{fr,en}/ui.ftl`, tests. Couvre `DIAG.EXPORT.01` (interface).

- `ExportSource` gagne `{ kind: "diagnostic"; presIdx?: number }` : le dialogue existant, sans choix de format, avec trois lignes : ce que contient le fichier, ce qu'il ne contient pas, « rien n'est envoyé ».
- Entrée « Exporter un diagnostic… » dans les menus Fichier **et** Aide (`HelpMenu` ne reçoit aucune propriété aujourd'hui : lui passer la commande de la coque), et bouton dans l'écran d'échec d'ouverture : c'est là qu'elle sert le plus. Sans session : entrée inactive, avec sa raison.
- **Nom proposé fixe** (`diagnostic.txt`, puis `diagnostic-2.txt`) : les autres exports proposent le nom du fichier ouvert, ce qui publierait le nom réel.
- L'image choisie est figée à l'ouverture du dialogue et nommée.

- [ ] **Étape 1 :** tests vitest : `both_menus_open_it` ; `available_after_a_failed_open` ; `inactive_without_session_says_why` ; `proposed_name_has_no_file_name` ; `picture_is_frozen_and_named` ; `says_nothing_is_sent` ; `cancel_and_failure`. Playwright : ouvrir une vidéo amputée, choisir l'image perdue, exporter, relire le fichier.
- [ ] **Étape 2 :** ÉCHEC, implémentation ; commit `feat(app): exporter un diagnostic`.

### Task 12: faux positifs, fuzz, mesures, documentation

**Fichiers :** `crates/ma-engine/tests/lost_clean.rs` (nouveau), `fuzz/fuzz_targets/ts_index.rs`, `crates/ma-ts/examples/index_bench.rs` si besoin, `docs/25-mesures-m8f-bis.md`, `docs/05-*.md`, `BUILD.md`, notes de version en brouillon. Couvre `PERF.LOST.01`.

- [ ] `clean_corpus_has_no_lost_picture` : toutes les entrées TS du corpus sans perte (générées et publiques présentes) : aucune entrée au début perdu, aucune cause, aucun message nouveau. Les exceptions, s'il y en a, sont de vraies coupes, listées une par une avec leur preuve.
- [ ] `every_message_is_raised` : chaque message et chaque `LostWhy`, `LostCount` et `CountDoubt` est réellement produit par un test.
- [ ] Balayage : sur trois vidéos (H.264, HEVC, MPEG-2), retirer un paquet, à chaque position des 60 premières images : jamais plus d'images que le fichier intact, PTS lus inchangés, aucune panique.
- [ ] Cible `ts_index` : vérifier aussi que `depends_on` désigne une entrée antérieure et que les entrées ajoutées restent sous leur borne ; 10 minutes. Cibles `es_*`, 60 s.
- [ ] `PERF.LOST.01` : `index_bench` contre le binaire de la Tâche 0 (`target/ref-m8f-bis/release/examples/index_bench`, à ne pas purger), 14 tours alternés à ordre tournant (`MA_MEASURE_INDEX_REF` donne la référence à `cargo xtask measure`, dont le libellé dit encore « avant M8f »), sous la même garde. Seuil manqué : optimiser (d'abord les sept octets de `Record`), sinon donner le chiffre au porteur sans changer le seuil.
- [ ] Limites à écrire dans `docs/05` : perte d'un multiple exact de 16 paquets, invisible au compteur, donc sans case ; images groupées d'une tête de capture comptées pour une ; images entières d'avant la PMT non indexées ; image entamée dont une autre tranche se lit, laissée « abîmée » (B3).
- [ ] Commits par sujet.

### Task 13: relecture globale et clôture

- [ ] Relecture globale par le modèle le plus capable, depuis la base de la Tâche 0. Trois zones : index (`ma-es`, `ma-ts`, `ma-store`) ; décodage et analyses ; contrat, export et interface. Puis un relecteur pour ce qui passe d'une zone à l'autre : messages en double entre `ts-cc-gap`, `ts-picture-*` et `ts-au-no-pts` ; toute sortie où la clé interne d'un PTS inconnu pourrait paraître ; et un essai hostile du masquage, à partir du seul fichier exporté.
- [ ] Une vague de correction, relecture ciblée ; constats non corrigés dans `docs/05`.
- [ ] CI complète (`timeout 2700 xvfb-run -a cargo xtask ci`), porte de fuzz complète (`cargo xtask fuzz --jobs 6`), `cargo xtask trace` ; exigences couvertes à `implemented`, `PERF.LOST.01` selon sa mesure.
- [ ] Bilan au porteur, avec un exemple d'export à relire et la proposition d'essayer sa propre capture ; fusion locale **avec son accord**. Ni poussée, ni étiquette, ni version : la suite est M8g.

## Auto-revue

- **Dépendances :** 0 → 1 → 2 → 3 → 4 → 5 → 6 → 7 → 8 → 9, puis 10 → 11 (10 demande la 8), puis 12 → 13. La 7 et la 8 touchent toutes deux `ma-engine/src/convert.rs` : pas en parallèle.
- **Tâche la plus risquée :** la 4. Une image retenue par la porte ne doit être ni oubliée, ni publiée deux fois, et rien ne doit changer sans perte.
- **Exigences :** `LOST.PIC.01` 3, 4 · `LOST.PIC.02` 5 · `LOST.PIC.03` 4 · `LOST.UI.01` 6, 8, 9 · `LOST.UI.02` 6, 8, 9 · `LOST.ANA.01` 7 · `LOST.MSG.01` 3, 5 · `DIAG.EXPORT.01` 10, 11 · `DIAG.PRIV.01` 10 · `PERF.LOST.01` 12.

## Recalage

Fait le 2026-12-29 sur `main` à 7b1e0ce9 (fusion de M8f). Branche `feat/m8f-bis`, documents commités en 8c0eda0b.

### Valeurs relevées

| Nom | Valeur sur la base |
|---|---|
| `SCHEMA_VERSION` | 32 |
| `RECORD_BYTES` ; `Record` en mémoire | 85 ; 88 octets (borne 96) |
| `BMFF_RECORD_BYTES`, `ES_RECORD_BYTES` | 41, 25 (non touchés) |
| Cibles de fuzz | 19 (`xtask` en attend 19) |

- **`AuInfo`** : `start`, `end`, `size`, `pts`, `pts_raw`, `dts`, `pts_estimated`, `damaged`, `params`, `pes_packet`, `packet_index`, `nal_type`, `fields`, `captions`, `random_access`, `ends`, `stamps`, `display_fields`, `packet_span`.
- **`FrameEntry`** : `decode_idx`, `pres_idx`, `pts`, `picture`, `rap`, `leading`.
- **`FrameInfo`** : `entry`, `offset`, `packet`, `pts`, `dts`, `pts_estimated`, `size`, `damaged`, `params`, `fields`, `captions`.
- **`FrameItem`** : `pres_idx`, `decode_idx`, `picture`, `rap`, `leading`, `param_sets`, `offset`, `packet`, `pts`, `dts`, `pts_estimated`, `size`, `damaged`, `fields`, `decodable`.
- **`UnjudgedWhy`** (macro `causes!` de `ma-core`) : `Loss`, `Damaged`, `BeforeAccess`, `AccessLate`, `BeforePcr`, `AfterLastPcr`, `PcrAbsent`, `ClockBreak`, `TooManySegments`, `NoStamp`, `UnknownDuration`, `UnknownByte`, `SecondField`, `Picture24h`, `VariableRate`, `UnknownRate`, `LowDelay`, `TrickMode`, `Backlog`, `NoSchedule`, `BeforeBuffering`, `BufferingLate`, `HrdDelay`, `DecodingUnit`, `UnknownSize`, `StreamEdge`, `SequenceEdge`, `Unreadable`, `UnknownRefs`, `MixedDelays`, `RemovalLate`, `UnknownFill`.
- **`TimingReason`** : les mêmes, plus `NoArrival`, `NoTimestamps`, `TooFewPictures`, `NoAudio`, `UnknownLevel`, `Encrypted`, `LevelLimit`, `NothingDeclared`, `RateTooHigh`, `BufferTooLarge`, `UnknownSchedule`, `SeveralCpbs`, `NoClock`, `Extreme`, `DpbTooLarge`, `NoRate`, `UnknownProfile`, `Mpeg1`, `MaybeStill`, `NoHrd`, `NoSei` et `Other`.
- **`UnjudgedReason`** : `NoLimits`, `NoRate`, `NoClock`, `Unplaced`, `TooShort`, `Margin`, `SetsLost`, `Boundaries`, `PmtChanged`, `NoDescriptor`, `SubLayers`, `Undecided`, `SmallerPicture`, `OutOfScope`, `NoAccessPoint`, `NoIndicator`, `HlgOrSdr`, `StillPictures`, `NotCompared`, `Uncomparable`, `AuSkipped`, `AuCut`, `SequencesCut`, `NoFacts`, `Damaged`, `SegmentUnreachable`, `Encrypted`, `ProfileUnjudged`, `Disabled`, `Other`.
- **`NotDecodableReason`** (et `NotDecodable` de `ma-decode`) : `BeforeFirstRap`, `LeadingOfFirstRap`, `BrokenLink`, `OutOfRange`.

### Ce que la fin de M8f a changé

- **`ma-open/src/timing/`** : `pictures.rs` (`Pic::as_fields`, recherche du `pic_struct` d'une ligne de SPS), `walk.rs` (cadence HEVC qui suit `pic_struct`), `picture.rs` (dernier octet daté dans son propre tronçon). `rate.rs`, `order.rs` et `audio.rs` inchangés. `Cut::Hole` et `Doubt::Estimated` servent tels quels à la Tâche 7.
- **`ma-open/src/buffers/`** : familles de règles choisies à la passe, `Unit::joined` aux jonctions déclarées, retraits et fenêtre fine dans `out.rs`, points de reprise espacés, état gardé en version `pas2`.
- **`ma-engine/src/export/`** : nouveau `timing.rs` (CSV par image, défauts en texte) ; `ExportedView::Timing` ; `ExportJob::timings`.
- **`ExportDialog`** : vue `timing` et sa note sur les buffers. **`TitleBar`, `HelpMenu` et `ErrorDialog` : inchangés.**
- **`ma-ts/src/index.rs`** : `StampFlags::AS_FIELDS` seulement.

### Emplois nouveaux, rangés par tâche

| Emploi | Tâche |
|---|---|
| `PictureType` : `kind_name` d'`export/timing.rs`, `picture_kind` d'`export/views.rs`, `convert::picture`, tests de `buffers/out.rs` et de `ma-engine/src/buffers.rs` | 2 |
| `PictureKind` : `PictureTiming::kind` ; dans l'application, badges de `ThumbCard`, `VideoView`, `DataPanel` (`p.picture`) | 2 (contrat), 9 (affichage) |
| `damaged` et `pts_estimated` : `alone()` et `unit()` de `buffers/pass.rs`, `cut` et `unjudged` de `timing/walk.rs`, `out.why` de `timing/picture.rs` | 7 |
| `damaged` : `read_entry` d'`es_read.rs` (lecture au-delà de la fin d'une image abîmée) | 4 |
| `FrameEntry { … }` : aucun nouveau. Constructeurs hors tests : `ma-ts/src/index.rs`, `ma-store/src/frames.rs`, `ma-open/src/{es_file,bmff/index}.rs`, `ma-decode/src/fake.rs`, `ma-testkit/src/corrupt.rs` | 2 |

### Référence d'indexation

Binaire gardé pour la Tâche 12 : `target/ref-m8f-bis/release/examples/index_bench`, construit sur 8c0eda0b (code de 7b1e0ce9), SHA-256 `914e0e45a82a6c5eb36c22c454e53bbc1cae805f8dab0dd1deea3302a054815f`. Sorties brutes : `target/ref-m8f-bis/mesures/`. Ne pas purger ce dossier avant la fin de l'étape.

`index_bench --syntax index` (release) sur `mpts_long.ts` (1,6 Go, 540 000 images), 14 tours, une série sans reprise, fichier en cache, garde de charge du plan, charge entre 1,5 et 1,9 : **médiane 3 962 ms**, minimum 3 841 ms, maximum 4 103 ms, écart interquartile 121 ms. Cette version était mesurée seule : le chiffre situe la machine, il ne sert pas de seuil. La Tâche 12 relance ce binaire en alternance avec le nouveau.

### Conflits trouvés, et ce qui est retenu

| # | Conflit | Retenu |
|---|---|---|
| R1 | Tâche 3 : l'amputation « du 2e paquet à `first_slice` » ne retire rien pour les P, les B, le MPEG-2 et presque toutes les I H.264 : leur 1re tranche commence dans le paquet PUSI (mesuré sur le corpus) | `split_heads` dans le testkit (Tâche 1), employé par ce test |
| R2 | Tâches 2 et 6 : `PictureType::Unknown` et `NotDecodable::StartLost` ne compilent pas sans les variantes du contrat, prévues en Tâche 8, ni sans le texte d'`errors.ts`, prévu en Tâche 9 | chaque variante entre au contrat, avec son texte, dans la tâche qui en a besoin |
| R3 | Tâche 2 dit `dts` « lu, sinon `None` » ; dans le code il vaut le PTS quand le PES n'en porte pas | sens du code gardé, texte corrigé |
| R4 | Tâche 7 ajoute un champ à `Alignment`, dont `align_golden` prend l'empreinte par `Debug` ; la Tâche 2 ne protégeait qu'`AuInfo` et `FrameEntry` | `Debug` d'`Alignment` n'écrit ce champ que s'il est présent |
| R5 | « Jamais P par défaut » contre « un flux sans perte ne change pas » : le découpeur rend P quand le PPS manque | défaut du découpeur gardé ; `Unknown` réservé aux entrées au début perdu |
| R6 | Test `old_schema_refused` : une base n'est jamais rouverte, rien ne la refuse | test retiré |
| R7 | Tâche 3 : type MPEG-2 « lu s'il l'a été », alors que « début perdu » y veut dire en-tête d'image non lu | type toujours inconnu ; en-tête lu : « abîmée » |
| R8 | Tâche 3 : essai à quatre tranches, sans fichier du corpus qui en ait et sans fichier nouveau permis | `h264_eos_middle` (deux tranches) et MPEG-2 |
| R9 | Tâche 4, règle 4 : à cadence fixe, un écart hors grille donne « nombre inconnu » même si les images reçues suffisent, contre B5 et `LOST.PIC.03` | `None` si `n − 1` ≤ `known` |
| R10 | Tâche 4, règle 3 : images espacées de plus de 10 s, « environ 0 image perdue » | `None` si le nombre n'est pas positif |
| R11 | Tâche 4 : la porte retarde `EntryBuilder::added`, dont dépendent les événements de syntaxe et les access units écartées | piège ajouté à la tâche |
| R12 | Tâche 4 : une image d'un multiple de 16 paquets, retirée entière, ne laisse aucune perte au compteur (limite dite en Tâche 12) | essais sur d'autres nombres de paquets |
| R13 | Tâche 4 cite `ts_tr` comme fichier à perte : il n'en a pas ; cinq autres en ont | liste corrigée ; changements portés dans `EXCEPTIONS` d'`index_guard` |
| R14 | Tâche 5 : `BeforePmt` dès que la PMT n'était pas reçue au premier paquet vidéo : une capture réelle serait presque toujours mal dite, contre la spec (« Tronquée au début du fichier ») et « la vraie cause » ; à l'inverse, une vidéo déclarée en cours de fichier serait dite tronquée | `BeforePmt` si un début de PES est arrivé avant la déclaration, ou si une PMT postérieure à la première déclare la vidéo ; sinon `CaptureStart` |
| R15 | Tâche 7 : « PTS estimé : unités non rattachées » toucherait des images entières de flux sains (PES groupés) | limité aux entrées au début perdu |
| R16 | Une capture prise en route a presque toujours une image de tête au début perdu : exclue du vert (contrainte globale), elle rendait neutres des analyses vertes aujourd'hui, car M8f tient les bords de capture (`is_edge`) pour normaux | **tranché par le porteur le 2026-12-29** : `CaptureStart` est un bord normal, les autres causes empêchent le vert (contrainte globale amendée) |
| R17 | Tâche 8 cite `Outcome::Missing`, privé à `ma-decode` | conversion dans le moteur, sur `FrameError::Decoder` de genre `InvalidData` avec une cause connue ; pas de variante nouvelle |
| R18 | La spec veut une case « nombre inconnu » à cadence non établie ; le plan n'en crée pas sans preuve (B5) | le plan : c'est le dernier critère de `LOST.PIC.03` |
| R19 | Noms : `raps_agree_with_start_for` et `record_round_trip` n'existent pas ; durée d'image dans `align.rs`, non `index.rs` ; `EngineOptions` a aussi un constructeur dans `ma-bridge` | noms et listes de fichiers corrigés |
