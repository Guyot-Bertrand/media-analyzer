//! Accès au corpus généré par `cargo xtask corpus gen` et à son manifeste, et au corpus de
//! conformité public téléchargé par `cargo xtask corpus fetch` (`corpus/public.toml`).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ma_core::Codec;
use ma_decode::Size;
use serde::Deserialize;

use crate::bmff_edit::{BoxEdit, BoxEditError, BoxSel, box_range};

/// Manifeste versionné, embarqué à la compilation (les bancs n'ont pas le dépôt sous la main).
const MANIFEST_TOML: &str = include_str!("../../../corpus/manifest.toml");

#[derive(Debug, Deserialize)]
struct Manifest {
    file: Vec<CorpusEntry>,
}

/// Manifeste du corpus de conformité public, embarqué à la compilation.
const PUBLIC_TOML: &str = include_str!("../../../corpus/public.toml");

#[derive(Debug, Deserialize)]
struct PublicManifest {
    stream: Vec<PublicEntry>,
}

/// Entrée de `corpus/public.toml` ; seuls les champs utiles aux tests sont lus (`xtask` vérifie
/// la forme complète).
#[derive(Debug, Deserialize)]
struct PublicEntry {
    name: String,
    codec: String,
    covers: Vec<String>,
    #[serde(default = "traced")]
    trace: bool,
    #[serde(default)]
    trace_gap: Vec<PublicGap>,
    #[serde(default)]
    expected_fault: Vec<PublicFault>,
}

fn traced() -> bool {
    true
}

#[derive(Debug, Deserialize)]
struct PublicGap {
    unit: String,
    name: String,
    reason: String,
}

#[derive(Debug, Deserialize)]
struct PublicFault {
    id: String,
    reason: String,
}

/// Flux de conformité public (voir `corpus/public.toml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicStream {
    pub name: String,
    pub codec: Codec,
    pub covers: Vec<String>,
    /// `trace_headers` sait lire le flux (défaut) ; `false` : il est seulement lu par nos
    /// crates (test des fautes), la raison est dans la `note` du manifeste.
    pub trace: bool,
    /// Écarts admis face à `trace_headers` : (unité, nom, raison), comme `TraceGap`.
    pub trace_gaps: Vec<(String, String, String)>,
    /// Fautes attendues : (identifiant de la règle, raison tirée de la norme).
    pub expected_faults: Vec<(String, String)>,
}

fn parse_public(text: &str) -> Vec<PublicStream> {
    let m: PublicManifest = toml::from_str(text).expect("corpus/public.toml invalide");
    m.stream
        .into_iter()
        .map(|e| PublicStream {
            codec: match e.codec.as_str() {
                "h264" => Codec::H264,
                "hevc" => Codec::Hevc,
                other => panic!(
                    "corpus/public.toml : codec « {other} » inconnu ({})",
                    e.name
                ),
            },
            name: e.name,
            covers: e.covers,
            trace: e.trace,
            trace_gaps: e
                .trace_gap
                .into_iter()
                .map(|g| (g.unit, g.name, g.reason))
                .collect(),
            expected_faults: e
                .expected_fault
                .into_iter()
                .map(|f| (f.id, f.reason))
                .collect(),
        })
        .collect()
}

/// Flux de conformité publics du codec `codec`, dans l'ordre du manifeste.
#[must_use]
pub fn public_streams(codec: Codec) -> Vec<PublicStream> {
    parse_public(PUBLIC_TOML)
        .into_iter()
        .filter(|s| s.codec == codec)
        .collect()
}

fn public_dir_from(env: Option<OsString>, root: &Path) -> PathBuf {
    match env.filter(|d| !d.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => root.join("corpus/public"),
    }
}

/// Racine du dépôt (deux niveaux au-dessus de la crate).
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("racine du dépôt introuvable")
        .to_path_buf()
}

fn public_file_in(dir: &Path, name: &str) -> PathBuf {
    let s = parse_public(PUBLIC_TOML)
        .into_iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("flux inconnu de corpus/public.toml : {name}"));
    let ext = if s.codec == Codec::Hevc { "265" } else { "264" };
    let path = dir.join(format!("{name}.{ext}"));
    assert!(
        path.is_file(),
        "corpus public absent : lancer cargo xtask corpus fetch ({name} manquant dans {})",
        dir.display()
    );
    path
}

/// Chemin du flux de conformité `name`, dans `$MA_CORPUS_PUBLIC` (défaut `corpus/public` du
/// dépôt, ignoré par git).
///
/// # Panics
/// Si `name` est inconnu, ou si le flux est absent (« corpus public absent : lancer cargo xtask
/// corpus fetch »).
#[must_use]
pub fn public_file(name: &str) -> PathBuf {
    public_file_in(
        &public_dir_from(std::env::var_os("MA_CORPUS_PUBLIC"), &repo_root()),
        name,
    )
}

/// Description d'un fichier du corpus (voir `corpus/manifest.toml`).
#[derive(Debug, Clone, Deserialize)]
pub struct CorpusEntry {
    pub name: String,
    pub file: String,
    /// Nom ffprobe du codec.
    pub codec: String,
    pub profile: String,
    /// `WxH` ; voir [`CorpusEntry::dims`].
    pub size: String,
    pub fps: u32,
    /// Nombre d'images (un maximum mesuré pour `hevc_720p_cut`).
    pub frames: u32,
    pub gop: u32,
    pub bframes: u32,
    pub code_bits: u32,
    pub code_modulo: u32,
    pub features: Vec<String>,
    pub big: bool,
    pub bitrate: Option<String>,
    pub derived_from: Option<String>,
    /// MPTS : décalage du numéro incrusté par vidéo, dans l'ordre des programmes ; voir
    /// [`CorpusEntry::code_offset`].
    #[serde(default)]
    code_offsets: Vec<u32>,
    /// Débit du multiplex CBR (`-muxrate`), en bit/s ; voir [`CorpusEntry::muxrate`].
    #[serde(default)]
    muxrate: Option<u64>,
    /// Débit attendu par PID (clé « 0x100 ») ; voir [`CorpusEntry::expected_bps`].
    #[serde(default)]
    expected_bps: BTreeMap<String, u64>,
    #[serde(default)]
    expect: Vec<Expected>,
    /// `tr_flood` : nombre d'occurrences attendues par indicateur ; voir
    /// [`CorpusEntry::expect_counts`].
    #[serde(default)]
    expect_count: BTreeMap<String, u64>,
    #[serde(default)]
    tsduck_gap: Vec<Gap>,
    #[serde(default)]
    tr_gap: Vec<Gap>,
    #[serde(default)]
    syntax: Vec<SyntaxExpected>,
    /// Mire : zones de référence de l'image 0 ; voir [`CorpusEntry::zones`].
    #[serde(default)]
    zone: Vec<Zone>,
    /// HLS : découpe et fenêtre listée ; voir [`CorpusEntry::hls`].
    #[serde(default)]
    hls: Option<HlsLayout>,
    /// HLS : variantes ; voir [`CorpusEntry::variants`].
    #[serde(default)]
    variant: Vec<HlsVariant>,
    /// `hls_faults` : défauts appliqués à la source ; voir [`CorpusEntry::hls_faults`].
    #[serde(default)]
    hls_fault: Vec<HlsFault>,
    /// ISO BMFF : pistes attendues ; voir [`CorpusEntry::tracks`].
    #[serde(default)]
    track: Vec<TrackExpected>,
    /// ISO BMFF : boîtes `emsg` insérées ; voir [`CorpusEntry::emsgs`].
    #[serde(default)]
    emsg: Vec<EmsgExpected>,
    /// ISO BMFF : chiffrement ; voir [`CorpusEntry::cenc`].
    #[serde(default)]
    cenc: Option<CencInfo>,
    /// Fragment seul et ses annexes ; voir [`CorpusEntry::fragment`].
    #[serde(default)]
    fragment: Option<FragmentFiles>,
    /// Injecteur MP4 : fichier modifié d'une source à plusieurs fichiers ; voir
    /// [`CorpusEntry::mp4_target`].
    #[serde(default)]
    mp4_target: Option<String>,
    /// Injecteur MP4 : modifications ; voir [`CorpusEntry::mp4_edits`].
    #[serde(default)]
    mp4_edit: Vec<Mp4EditSpec>,
    /// Injecteur MP4 : messages attendus ; voir [`CorpusEntry::mp4_expects`].
    #[serde(default)]
    mp4_expect: Vec<Mp4Expect>,
    /// DASH : MPD et adressage ; voir [`CorpusEntry::dash`].
    #[serde(default)]
    dash: Option<DashLayout>,
    /// DASH : Representations ; voir [`CorpusEntry::representations`].
    #[serde(default)]
    representation: Vec<DashRepresentation>,
    /// DASH : messages attendus ; voir [`CorpusEntry::dash_expects`].
    #[serde(default)]
    dash_expect: Vec<DashExpect>,
    /// Flux sain : aucun message de conformité vidéo, information comprise, règles DVB coupées
    /// (`VCONF.CLEAN.01`).
    #[serde(default)]
    pub clean: bool,
    /// Entrée saine : règles de timing (`tim-*`, `buf-*`) qu'elle lève quand même, vrai défaut de
    /// son encodeur ou de son multiplexeur. Le reste de `clean` vaut toujours.
    #[serde(default)]
    pub timing_except: Vec<String>,
    /// Messages de conformité vidéo attendus ; voir [`CorpusEntry::conf_expects`].
    #[serde(default)]
    conf_expect: Vec<ConfExpected>,
}

/// Message de conformité vidéo attendu (`[[file.conf_expect]]`, M8e) : un message par ligne. La
/// liste d'une entrée est exhaustive avec les réglages par défaut ; une règle `vid-dvb-*` n'est
/// attendue qu'avec les règles DVB actives, et sa présence ne dit rien des autres règles DVB.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfExpected {
    /// Règle (« vid-level-rate »).
    pub id: String,
    /// Occurrences dans la séquence, que l'unique message regroupe (1 par défaut).
    #[serde(default = "one")]
    pub count: u64,
    /// Image du message, en rang de décodage ; absente : non comparée.
    pub frame: Option<u32>,
    /// Champ en cause, sous son nom normatif ; absent : non comparé.
    pub field: Option<String>,
}

/// Entrée DASH (`[file.dash]`, M8d) : dossier `<nom>/` avec le MPD (`mpd`, égal au nom de fichier
/// de `file`), les init et les segments.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DashLayout {
    /// Nom du MPD dans le dossier de l'entrée.
    pub mpd: String,
    /// Adressage des segments : `template_number`, `template_time`, `timeline_number`, `list`,
    /// `single_file` ou `mixed`.
    pub addressing: String,
    /// Nombre de `Period`.
    pub periods: u32,
    /// MPD `type="dynamic"`.
    #[serde(default)]
    pub dynamic: bool,
}

/// Representation d'une entrée DASH (`[[file.representation]]`), dans l'ordre du MPD.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DashRepresentation {
    /// `Representation@id`.
    pub id: String,
    /// `video`, `audio`.
    pub kind: String,
    /// Taille de l'image « `WxH` » (vidéo) ; vide pour l'audio.
    #[serde(default)]
    pub size: String,
    /// `@bandwidth`, en bit/s.
    pub bitrate: u64,
    /// Segments de média écrits.
    pub segments: u32,
}

/// Message de famille `Dash` ou `Mp4` attendu d'une entrée DASH (`[[file.dash_expect]]`, M8d
/// `DASH.CORPUS.01`) ; la liste d'une entrée est exhaustive. `count` : nombre d'occurrences
/// (1 par défaut) ; `path` : chemin de l'élément du MPD, s'il est donné.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DashExpect {
    pub id: String,
    #[serde(default = "one")]
    pub count: u64,
    pub path: Option<String>,
}

fn one() -> u64 {
    1
}

/// Piste attendue d'une entrée ISO BMFF (`[[file.track]]`), dans l'ordre du `moov`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackExpected {
    /// `track_ID` du `tkhd`.
    pub track_id: u32,
    /// `handler_type` du `hdlr` (« vide », « soun », « meta »).
    pub handler: String,
    /// Nom `ffprobe` du codec, ou format de l'entrée `stsd` (« evte »).
    pub codec: String,
    /// Nombre d'échantillons.
    pub samples: u32,
}

/// Boîte `emsg` insérée par la recette (`[[file.emsg]]`) ; position : voir `corpus/manifest.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmsgExpected {
    /// fMP4 : rang (à partir de 0) du `moof` devant lequel la boîte est insérée.
    pub fragment: Option<u32>,
    /// HLS CMAF : variante et segment (rang à partir de 0) dont le `styp` précède la boîte.
    pub variant: Option<u32>,
    pub segment: Option<u32>,
    pub version: u8,
    pub scheme: String,
    pub value: String,
    pub timescale: u32,
    /// `presentation_time` (version 1) ou `presentation_time_delta` (version 0).
    pub time: u64,
    pub duration: u32,
    pub id: u32,
    /// `message_data` en hexadécimal ; voir [`EmsgExpected::data_bytes`].
    pub data: String,
}

impl EmsgExpected {
    /// Octets de `message_data`.
    ///
    /// # Panics
    /// Si `data` n'est pas de l'hexadécimal (le manifeste est vérifié par `xtask`).
    #[must_use]
    pub fn data_bytes(&self) -> Vec<u8> {
        hex_bytes(&self.data)
    }
}

/// Chiffrement d'une entrée (`[file.cenc]`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CencInfo {
    /// `scheme_type` du `schm` (« cenc »).
    pub scheme: String,
    /// KID et clé de test, en hexadécimal.
    pub kid: String,
    pub key: String,
    /// Systèmes des `pssh`, dans l'ordre du `moov`.
    pub systems: Vec<String>,
}

impl CencInfo {
    /// KID par défaut du `tenc` (16 octets).
    ///
    /// # Panics
    /// Si `kid` n'est pas de l'hexadécimal.
    #[must_use]
    pub fn kid_bytes(&self) -> Vec<u8> {
        hex_bytes(&self.kid)
    }
}

/// Fragment seul (`[file.fragment]`) : le segment (`file` de l'entrée) et ses annexes, chemins
/// relatifs au dossier du corpus.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FragmentFiles {
    pub segment: String,
    /// Init de la même représentation.
    pub init: String,
    /// Init incompatible (autre codec, autre `track_ID`).
    pub bad_init: String,
}

/// Message de famille `Mp4` attendu d'un fichier fautif de l'injecteur MP4 (`[[file.mp4_expect]]`,
/// M8c `MP4.DECL.06`) ; la liste d'une entrée est exhaustive. Un champ donné doit égaler le
/// paramètre de même nom du message (`count` : son paramètre `count`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mp4Expect {
    pub id: String,
    pub track: Option<u32>,
    pub field: Option<String>,
    pub count: Option<u64>,
    pub sample: Option<u64>,
    pub fragment: Option<u32>,
}

/// Modification d'une recette de l'injecteur MP4 (`[[file.mp4_edit]]`), forme du manifeste de
/// [`crate::bmff_edit::BoxEdit`] : `op` = `set` (`box`, `field`, `value`), `entry` (`box`,
/// `entry`, `column`, `value`), `table` (`box`, `rows` : une chaîne par ligne, nombres séparés
/// par des espaces), `remove` | `duplicate` (`box`), `insert` (`parent` et `after` facultatifs,
/// `bytes`), `bytes` (`box`, `offset`, `bytes`), `set_size` (`box`, `size`), `truncate`
/// (`len`), `append` (`bytes`, ou `from` : fichier de la source dont les boîtes de premier
/// niveau de types `boxes` sont ajoutées, voir [`Mp4EditSpec::to_edit_from`]). Octets en
/// hexadécimal.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mp4EditSpec {
    pub op: String,
    #[serde(rename = "box")]
    pub at: Option<String>,
    pub field: Option<String>,
    pub value: Option<i64>,
    pub entry: Option<u32>,
    pub column: Option<String>,
    #[serde(default)]
    pub rows: Vec<String>,
    pub bytes: Option<String>,
    pub parent: Option<String>,
    pub after: Option<String>,
    pub offset: Option<u32>,
    pub size: Option<u64>,
    pub len: Option<u64>,
    /// `append` : fichier de la source (chemin relatif à son dossier).
    pub from: Option<String>,
    /// `append` avec `from` : types des boîtes de premier niveau reprises, dans leur ordre.
    #[serde(default)]
    pub boxes: Vec<String>,
}

fn spec_err(op: &str, what: &str) -> BoxEditError {
    BoxEditError::Unsupported(format!("mp4_edit {op} : {what}"))
}

fn spec_hex(op: &str, s: &str) -> Result<Vec<u8>, BoxEditError> {
    let bad = || spec_err(op, &format!("hexadécimal illisible « {s} »"));
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return Err(bad());
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| bad()))
        .collect()
}

impl Mp4EditSpec {
    fn need<T: Clone>(&self, v: Option<&T>, name: &str) -> Result<T, BoxEditError> {
        v.cloned()
            .ok_or_else(|| spec_err(&self.op, &format!("`{name}` attendu")))
    }

    fn sel(&self) -> Result<BoxSel, BoxEditError> {
        BoxSel::parse(&self.need(self.at.as_ref(), "box")?)
    }

    fn hex(&self) -> Result<Vec<u8>, BoxEditError> {
        spec_hex(&self.op, &self.need(self.bytes.as_ref(), "bytes")?)
    }

    /// Modification décrite, sans lecture de fichier (`append` par `from` : erreur, voir
    /// [`Mp4EditSpec::to_edit_from`]).
    ///
    /// # Errors
    /// `op` inconnu, champ requis absent, chemin, ligne ou hexadécimal illisible
    /// ([`BoxEditError::Unsupported`], [`BoxEditError::BadSelector`]).
    pub fn to_edit(&self) -> Result<BoxEdit, BoxEditError> {
        let op = self.op.as_str();
        Ok(match op {
            "set" => BoxEdit::Set {
                at: self.sel()?,
                field: self.need(self.field.as_ref(), "field")?,
                value: self.need(self.value.as_ref(), "value")?,
            },
            "entry" => BoxEdit::Entry {
                at: self.sel()?,
                entry: self.need(self.entry.as_ref(), "entry")?,
                column: self.need(self.column.as_ref(), "column")?,
                value: self.need(self.value.as_ref(), "value")?,
            },
            "table" => BoxEdit::Table {
                at: self.sel()?,
                rows: self
                    .rows
                    .iter()
                    .map(|r| {
                        r.split_whitespace()
                            .map(|x| {
                                x.parse::<i64>()
                                    .map_err(|_| spec_err(op, &format!("ligne illisible « {r} »")))
                            })
                            .collect()
                    })
                    .collect::<Result<_, _>>()?,
            },
            "remove" => BoxEdit::Remove { at: self.sel()? },
            "duplicate" => BoxEdit::Duplicate { at: self.sel()? },
            "insert" => BoxEdit::Insert {
                parent: self.parent.as_deref().map(BoxSel::parse).transpose()?,
                after: self.after.as_deref().map(BoxSel::parse).transpose()?,
                bytes: self.hex()?,
            },
            "bytes" => BoxEdit::Bytes {
                at: self.sel()?,
                offset: self.need(self.offset.as_ref(), "offset")?,
                bytes: self.hex()?,
            },
            "set_size" => BoxEdit::SetSize {
                at: self.sel()?,
                size: self.need(self.size.as_ref(), "size")?,
            },
            "truncate" => BoxEdit::Truncate {
                len: self.need(self.len.as_ref(), "len")?,
            },
            "append" if self.from.is_some() => {
                return Err(spec_err(op, "`from` : lecture du fichier (to_edit_from)"));
            }
            "append" => BoxEdit::Append { bytes: self.hex()? },
            other => return Err(spec_err(other, "op inconnue")),
        })
    }

    /// Comme [`Mp4EditSpec::to_edit`] ; `append` par `from` lit le fichier `from` dans `dir`
    /// (dossier de la source) et en reprend les boîtes de premier niveau de types `boxes`.
    ///
    /// # Errors
    /// Celles de [`Mp4EditSpec::to_edit`] ; fichier illisible, `boxes` vide ou type absent.
    pub fn to_edit_from(&self, dir: &Path) -> Result<BoxEdit, BoxEditError> {
        let (Some(from), "append") = (&self.from, self.op.as_str()) else {
            return self.to_edit();
        };
        let b = std::fs::read(dir.join(from))
            .map_err(|e| spec_err(&self.op, &format!("{from} : {e}")))?;
        if self.boxes.is_empty() {
            return Err(spec_err(&self.op, "`boxes` attendu avec `from`"));
        }
        let mut out = Vec::new();
        for kind in &self.boxes {
            let sel = BoxSel::parse(kind)?;
            let (at, size) = box_range(&b, &sel)?;
            out.extend_from_slice(&b[at..at + size]);
        }
        Ok(BoxEdit::Append { bytes: out })
    }
}

/// Octets d'une chaîne hexadécimale.
fn hex_bytes(s: &str) -> Vec<u8> {
    assert!(
        s.len().is_multiple_of(2),
        "hexadécimal de longueur impaire : {s}"
    );
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hexadécimal attendu"))
        .collect()
}

/// Découpe d'une entrée HLS (`[file.hls]`) : dossier avec `master.m3u8` (le `file` de l'entrée),
/// puis `v<n>/index.m3u8` et `v<n>/seg<k>.ts` par variante.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HlsLayout {
    /// Segments écrits par variante.
    pub segments: u32,
    /// Durée de chaque segment, en secondes.
    pub segment_s: u32,
    /// Segments listés `[premier, dernier]` (inclus) ; absent : tous.
    pub listed: Option<[u32; 2]>,
    /// Playlists en direct (ni type, ni fin de liste).
    #[serde(default)]
    pub live: bool,
}

/// Variante d'une entrée HLS (`[[file.variant]]`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HlsVariant {
    /// Taille de l'image, « `WxH` ».
    pub size: String,
    /// Débit vidéo visé, écrit comme pour `FFmpeg` (« 1M », « 400k »).
    pub bitrate: String,
    /// HLS CMAF : segment d'initialisation, relatif au dossier de l'entrée.
    #[serde(default)]
    pub init: Option<String>,
}

/// Défaut d'une entrée `hls_faults` (`[[file.hls_fault]]`) ; sens de `kind`, `segment` et `value` :
/// voir `corpus/manifest.toml` et `xtask/src/corpus.rs`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HlsFault {
    pub kind: String,
    pub variant: u32,
    pub segment: Option<u32>,
    pub value: Option<f64>,
}

/// Zone de référence d'une mire (`[[file.zone]]`) : valeurs exactes de l'image 0.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Zone {
    pub name: String,
    /// `[x, y, largeur, hauteur]`, en pixels luma.
    pub rect: [u32; 4],
    /// `[Y, U, V]` à la profondeur du fichier.
    pub yuv: [u32; 3],
    /// Damier : valeurs des pixels où `x + y` est impair (`yuv` ailleurs).
    pub yuv_odd: Option<[u32; 3]>,
    /// Barre : couleur nominale (R'G'B' 8 bits).
    pub rgb: Option<[u8; 3]>,
}

impl Zone {
    /// Valeurs `[Y, U, V]` attendues au pixel luma (`x`, `y`) de la zone.
    #[must_use]
    pub fn yuv_at(&self, x: u32, y: u32) -> [u32; 3] {
        match self.yuv_odd {
            Some(odd) if (x + y) % 2 == 1 => odd,
            _ => self.yuv,
        }
    }
}

/// Message de syntaxe attendu d'un fichier `syntax_error` (`[[file.syntax]]`) : la liste du
/// fichier est exhaustive (famille `Syntax`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyntaxExpected {
    /// Identifiant du message (« syn-h264-sps-reserved-zero »).
    pub id: String,
    /// Paramètre `value` du message.
    pub value: i64,
    /// Image du message (`decode_idx`).
    pub frame: u32,
    /// Octet du fichier : celui du champ fautif (ES brut) ou du paquet qui le porte (TS).
    pub offset: u64,
}

/// Occurrence TR 101 290 attendue d'un fichier à défauts injectés (`[[file.expect]]`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expected {
    /// Code de l'indicateur : « 1.4 », « 2.3a »…
    pub ind: String,
    /// PID (ou PID de PMT pour 1.5) ; `None` pour 1.1 et 1.2, qui visent le multiplex.
    pub pid: Option<u16>,
    /// Numéro du paquet de l'occurrence (créneau de la grille, comme `ScanEvent`).
    pub packet: u64,
    /// Indicateur à intervalle : paquet du dernier événement (`since_packet`).
    pub since: Option<u64>,
    /// Lien de cause attendu, « 1.1@1002 » : code et paquet de l'occurrence citée.
    pub cause: Option<String>,
}

impl Expected {
    /// Cause découpée : (code, paquet) ; le code est celui d'un indicateur (« 1.1 ») ou « loss »
    /// (perte de transport).
    #[must_use]
    pub fn cause_parts(&self) -> Option<(&str, u64)> {
        let (ind, at) = self.cause.as_deref()?.split_once('@')?;
        Some((ind, at.parse().ok()?))
    }
}

/// Écart consigné (`[[file.tsduck_gap]]` face à `TSDuck`, `[[file.tr_gap]]` occurrence admise
/// sur un TS propre), avec sa justification.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gap {
    pub ind: String,
    pub pid: Option<u16>,
    pub packet: Option<u64>,
    pub reason: String,
}

impl CorpusEntry {
    /// Décalage du numéro incrusté de la `k`-ième vidéo (ordre des programmes) : son image `n`
    /// porte `(n + décalage) mod code_modulo` ; 0 sans `code_offsets`.
    #[must_use]
    pub fn code_offset(&self, k: usize) -> u32 {
        self.code_offsets.get(k).copied().unwrap_or(0)
    }

    /// Vrai si le fichier porte la caractéristique `feature`.
    #[must_use]
    pub fn has(&self, feature: &str) -> bool {
        self.features.iter().any(|f| f == feature)
    }

    /// Taille de l'image.
    ///
    /// # Panics
    /// Si `size` n'est pas de la forme `WxH` (le manifeste est validé au chargement).
    #[must_use]
    pub fn dims(&self) -> Size {
        parse_dims(&self.size).expect("taille « WxH » attendue")
    }

    /// Occurrences attendues (liste exhaustive, conséquences comprises ; vide hors `tr_injected`).
    #[must_use]
    pub fn expect(&self) -> &[Expected] {
        &self.expect
    }

    /// Nombre d'occurrences attendues par indicateur (« 1.4 » → n) d'un fichier `tr_flood`, trop
    /// nombreuses pour la liste [`CorpusEntry::expect`] ; vide ailleurs.
    #[must_use]
    pub fn expect_counts(&self) -> &BTreeMap<String, u64> {
        &self.expect_count
    }

    /// Écarts à `TSDuck` consignés.
    #[must_use]
    pub fn tsduck_gaps(&self) -> &[Gap] {
        &self.tsduck_gap
    }

    /// Occurrences admises sur ce fichier propre.
    #[must_use]
    pub fn tr_gaps(&self) -> &[Gap] {
        &self.tr_gap
    }

    /// Messages de syntaxe attendus (liste exhaustive ; vide hors `syntax_error`).
    #[must_use]
    pub fn syntax_expect(&self) -> &[SyntaxExpected] {
        &self.syntax
    }

    /// Zones de référence d'une mire (`bars`), valeurs de l'image 0 ; vide ailleurs.
    #[must_use]
    pub fn zones(&self) -> &[Zone] {
        &self.zone
    }

    /// Découpe d'une entrée HLS ; `None` hors HLS.
    #[must_use]
    pub fn hls(&self) -> Option<&HlsLayout> {
        self.hls.as_ref()
    }

    /// Variantes d'une entrée HLS, dans l'ordre de la playlist maître ; vide hors HLS.
    #[must_use]
    pub fn variants(&self) -> &[HlsVariant] {
        &self.variant
    }

    /// Défauts d'une entrée `hls_faults`, dans l'ordre ; vide ailleurs.
    #[must_use]
    pub fn hls_faults(&self) -> &[HlsFault] {
        &self.hls_fault
    }

    /// Pistes attendues d'une entrée ISO BMFF, dans l'ordre du `moov` ; vide ailleurs.
    #[must_use]
    pub fn tracks(&self) -> &[TrackExpected] {
        &self.track
    }

    /// Boîtes `emsg` insérées par la recette, dans l'ordre du fichier ; vide ailleurs.
    #[must_use]
    pub fn emsgs(&self) -> &[EmsgExpected] {
        &self.emsg
    }

    /// Chiffrement ; `None` pour un fichier en clair.
    #[must_use]
    pub fn cenc(&self) -> Option<&CencInfo> {
        self.cenc.as_ref()
    }

    /// Injecteur MP4 (feature `mp4_injected`) : fichier modifié, relatif au dossier de la source,
    /// quand la source a plusieurs fichiers (variante 0 de `hls_cmaf` : `v0/seg3.m4s`) ; `None`
    /// pour une source d'un seul fichier.
    #[must_use]
    pub fn mp4_target(&self) -> Option<&str> {
        self.mp4_target.as_deref()
    }

    /// Injecteur MP4 : modifications appliquées à la source, dans l'ordre ; vide ailleurs.
    #[must_use]
    pub fn mp4_edits(&self) -> &[Mp4EditSpec] {
        &self.mp4_edit
    }

    /// Injecteur MP4 : messages de famille `Mp4` attendus (liste exhaustive) ; vide ailleurs.
    #[must_use]
    pub fn mp4_expects(&self) -> &[Mp4Expect] {
        &self.mp4_expect
    }

    /// MPD et adressage d'une entrée DASH ; `None` ailleurs.
    #[must_use]
    pub fn dash(&self) -> Option<&DashLayout> {
        self.dash.as_ref()
    }

    /// Representations d'une entrée DASH, dans l'ordre du MPD ; vide ailleurs.
    #[must_use]
    pub fn representations(&self) -> &[DashRepresentation] {
        &self.representation
    }

    /// Messages de familles `Dash` et `Mp4` attendus (liste exhaustive) ; vide ailleurs.
    #[must_use]
    pub fn dash_expects(&self) -> &[DashExpect] {
        &self.dash_expect
    }

    /// Messages de conformité vidéo attendus ; vide pour un flux sain ou non jugé.
    #[must_use]
    pub fn conf_expects(&self) -> &[ConfExpected] {
        &self.conf_expect
    }

    /// Fichiers d'un fragment seul ; `None` ailleurs.
    #[must_use]
    pub fn fragment(&self) -> Option<&FragmentFiles> {
        self.fragment.as_ref()
    }

    /// Fichiers annexes (relatifs au dossier du corpus) : init et init incompatible d'un fragment
    /// seul, init de chaque variante HLS CMAF ; vide ailleurs. Voir [`corpus_annex`].
    #[must_use]
    pub fn annexes(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(f) = &self.fragment {
            out.extend([f.init.clone(), f.bad_init.clone()]);
        }
        let dir = Path::new(&self.file).parent().unwrap_or(Path::new(""));
        for v in &self.variant {
            if let Some(init) = &v.init {
                out.push(dir.join(init).to_string_lossy().into_owned());
            }
        }
        out
    }

    /// Débit du multiplex CBR, en bit/s.
    #[must_use]
    pub fn muxrate(&self) -> Option<u64> {
        self.muxrate
    }

    /// Débit attendu du PID `pid` (relevé par `tsanalyze` à la génération), en bit/s.
    #[must_use]
    pub fn expected_bps(&self, pid: u16) -> Option<u64> {
        self.expected_bps
            .iter()
            .find(|(k, _)| parse_pid(k) == Some(pid))
            .map(|(_, &v)| v)
    }
}

/// PID écrit « 0x100 » (ou en décimal).
fn parse_pid(key: &str) -> Option<u16> {
    match key.strip_prefix("0x") {
        Some(h) => u16::from_str_radix(h, 16).ok(),
        None => key.parse().ok(),
    }
}

fn parse_dims(s: &str) -> Option<Size> {
    let (w, h) = s.split_once('x')?;
    Some(Size {
        w: w.parse().ok()?,
        h: h.parse().ok()?,
    })
}

/// Entrées d'un texte au format de `corpus/manifest.toml` (essais des lecteurs).
///
/// # Errors
/// Texte qui n'est pas un manifeste valide.
pub fn parse_manifest(text: &str) -> Result<Vec<CorpusEntry>, String> {
    toml::from_str::<Manifest>(text)
        .map(|m| m.file)
        .map_err(|e| e.to_string())
}

/// Toutes les entrées du manifeste, dans son ordre.
#[must_use]
pub fn all() -> &'static [CorpusEntry] {
    entries()
}

fn entries() -> &'static [CorpusEntry] {
    static ENTRIES: OnceLock<Vec<CorpusEntry>> = OnceLock::new();
    ENTRIES.get_or_init(|| {
        let m: Manifest = toml::from_str(MANIFEST_TOML).expect("corpus/manifest.toml invalide");
        for e in &m.file {
            assert!(
                parse_dims(&e.size).is_some(),
                "manifeste : taille « {} » invalide pour {}",
                e.size,
                e.name
            );
        }
        m.file
    })
}

/// Entrée du manifeste pour `name`.
///
/// # Panics
/// Si le manifeste ne connaît pas `name`.
#[must_use]
pub fn manifest(name: &str) -> CorpusEntry {
    entries()
        .iter()
        .find(|e| e.name == name)
        .unwrap_or_else(|| panic!("fichier de corpus inconnu du manifeste : {name}"))
        .clone()
}

fn corpus_dir_from(env: Option<OsString>, root: &Path) -> PathBuf {
    match env.filter(|d| !d.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => root.join("corpus/generated"),
    }
}

/// Dossier du corpus : `$MA_CORPUS_DIR`, sinon `corpus/generated` du dépôt (ignoré par git).
#[must_use]
pub fn corpus_dir() -> PathBuf {
    corpus_dir_from(std::env::var_os("MA_CORPUS_DIR"), &repo_root())
}

fn file_in(dir: &Path, name: &str) -> Option<PathBuf> {
    let path = dir.join(manifest(name).file);
    path.is_file().then_some(path)
}

fn absent(dir: &Path, name: &str) -> ! {
    let hint = if manifest(name).big { " --big" } else { "" };
    panic!(
        "corpus absent : lancer cargo xtask corpus gen{hint} ({} manquant dans {})",
        name,
        dir.display()
    );
}

fn corpus_file_in(dir: &Path, name: &str) -> PathBuf {
    file_in(dir, name).unwrap_or_else(|| absent(dir, name))
}

/// Chemin du fichier de corpus `name`.
///
/// # Panics
/// Si `name` est inconnu, ou si le fichier est absent (« corpus absent : lancer cargo xtask corpus
/// gen »).
#[must_use]
pub fn corpus_file(name: &str) -> PathBuf {
    corpus_file_in(&corpus_dir(), name)
}

fn annex_in(dir: &Path, name: &str, annex: &str) -> PathBuf {
    let e = manifest(name);
    assert!(
        e.annexes().iter().any(|a| a == annex),
        "{annex} n'est pas une annexe de {name} (voir corpus/manifest.toml)"
    );
    let path = dir.join(annex);
    if !path.is_file() {
        absent(dir, name);
    }
    path
}

/// Chemin du fichier annexe `annex` de l'entrée `name` (voir [`CorpusEntry::annexes`]).
///
/// # Panics
/// Si `name` est inconnu, si `annex` n'est pas une de ses annexes, ou si le fichier est absent
/// (« corpus absent : lancer cargo xtask corpus gen »).
#[must_use]
pub fn corpus_annex(name: &str, annex: &str) -> PathBuf {
    annex_in(&corpus_dir(), name, annex)
}

fn if_present_in(dir: &Path, name: &str) -> Option<PathBuf> {
    assert!(
        manifest(name).big,
        "corpus_file_if_present est réservé aux fichiers `big` : utiliser corpus_file({name})"
    );
    file_in(dir, name)
}

/// Chemin du fichier `big` `name` s'il existe (il n'est généré qu'avec `--big`), sinon `None`.
///
/// # Panics
/// Si `name` est inconnu ou n'est pas un fichier `big` : un fichier ordinaire absent doit faire
/// échouer le test, pas le sauter.
#[must_use]
pub fn corpus_file_if_present(name: &str) -> Option<PathBuf> {
    if_present_in(&corpus_dir(), name)
}

fn has_render_device() -> bool {
    std::fs::read_dir("/dev/dri").is_ok_and(|d| {
        d.filter_map(Result::ok)
            .any(|e| e.file_name().to_string_lossy().starts_with("renderD"))
    })
}

fn gpu_gate(present: bool, required: bool) -> bool {
    if present {
        return true;
    }
    assert!(
        !required,
        "VA-API absent alors que MA_REQUIRE_GPU=1 : pas de périphérique /dev/dri/renderD*"
    );
    eprintln!("VA-API absent : test non exécuté");
    false
}

/// Garde des tests dépendant du GPU : `true` s'il existe un périphérique `/dev/dri/renderD*`.
/// Sinon affiche `VA-API absent : test non exécuté` et renvoie `false`, sauf si `MA_REQUIRE_GPU=1`
/// (alors le test échoue).
///
/// # Panics
/// Si `MA_REQUIRE_GPU=1` et qu'aucun périphérique n'existe.
#[must_use]
pub fn require_vaapi() -> bool {
    gpu_gate(
        has_render_device(),
        std::env::var("MA_REQUIRE_GPU").is_ok_and(|v| v == "1"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_lists_the_corpus() {
        // 79 entrées de M8b et des sources propres de M8c, 67 recettes de l'injecteur MP4 (M8c),
        // 11 entrées DASH (M8d).
        // 28 entrées de conformité vidéo (M8e).
        // 13 entrées de timing et de buffers (M8f).
        assert_eq!(entries().len(), 79 + 67 + 11 + 28 + 13);
        assert_eq!(all().len(), 79 + 67 + 11 + 28 + 13);
        assert_eq!(all().iter().filter(|e| e.has("timing")).count(), 13);
        assert_eq!(all().iter().filter(|e| e.has("conf")).count(), 28);
        assert_eq!(all().iter().filter(|e| e.has("dash")).count(), 11);
        assert_eq!(all().iter().filter(|e| e.has("mp4_injected")).count(), 67);
        assert_eq!(all().iter().filter(|e| e.has("tr_injected")).count(), 9);
        assert_eq!(all().iter().filter(|e| e.has("syntax_error")).count(), 4);
        let flood = manifest("tr_flood");
        assert!(flood.has("tr_flood") && flood.expect().is_empty());
        assert!(flood.expect_counts()["1.4"] >= 100_000);
        assert!(manifest("mpeg2_576i_open").has("open_gop"));
        let e = manifest("hevc_720p_main10");
        assert_eq!(e.codec, "hevc");
        assert_eq!(e.dims(), Size { w: 1280, h: 720 });
        assert!(e.has("closed_gop") && !e.has("rasl"));
        assert_eq!(e.code_modulo, 65536);
        assert!(manifest("uhd_big").big);
        assert_eq!(manifest("uhd_big").bitrate.as_deref(), Some("25M"));
        assert_eq!(
            manifest("hevc_720p_cut").derived_from.as_deref(),
            Some("hevc_720p_main10")
        );
    }

    #[test]
    fn hls_entries_carry_their_layout_variants_and_faults() {
        let r = manifest("hls_ts_ref");
        assert_eq!(r.file, "hls_ts_ref/master.m3u8");
        let h = r.hls().unwrap();
        assert_eq!(
            (h.segments, h.segment_s, h.listed, h.live),
            (6, 2, None, false)
        );
        let sizes: Vec<&str> = r.variants().iter().map(|v| v.size.as_str()).collect();
        assert_eq!(sizes, ["640x360", "320x180"]);
        assert_eq!(r.hls_faults().len(), 0);
        let w = manifest("hls_ts_window");
        let h = w.hls().unwrap();
        assert_eq!((h.segments, h.listed, h.live), (30, Some([12, 17]), true));
        let f = manifest("hls_ts_faults");
        assert_eq!(f.derived_from.as_deref(), Some("hls_ts_ref"));
        let kinds: Vec<&str> = f.hls_faults().iter().map(|x| x.kind.as_str()).collect();
        assert_eq!(
            kinds,
            [
                "removed",
                "extinf",
                "no_endlist",
                "daterange",
                "cue_out",
                "cue_in",
                "shift",
                "cc_jump",
                "scte35",
                "id3",
                "pid_change"
            ]
        );
        // Hors HLS : rien.
        assert!(manifest("ts_ref").hls().is_none() && manifest("ts_ref").variants().is_empty());
    }

    /// Recettes de l'injecteur MP4 : lues avec leurs modifications et leurs attendus.
    #[test]
    fn injected_entries_carry_their_recipe() {
        let list: Vec<&CorpusEntry> = all().iter().filter(|e| e.has("mp4_injected")).collect();
        for e in &list {
            assert!(e.has("bmff"), "{}", e.name);
            assert!(!e.mp4_edits().is_empty(), "{}", e.name);
            assert!(!e.mp4_expects().is_empty(), "{}", e.name);
            for s in e.mp4_edits().iter().filter(|s| s.from.is_none()) {
                s.to_edit()
                    .unwrap_or_else(|err| panic!("{} : {err}", e.name));
            }
        }
        let e = manifest("mp4x_stss_p");
        assert_eq!(e.derived_from.as_deref(), Some("mp4_decl"));
        assert_eq!(e.mp4_target(), None);
        assert_eq!(
            e.mp4_edits()[0].to_edit().unwrap(),
            BoxEdit::Entry {
                at: BoxSel::parse("moov/trak/mdia/minf/stbl/stss").unwrap(),
                entry: 1,
                column: "sample".to_owned(),
                value: 2,
            }
        );
        assert_eq!(e.mp4_expects()[0].id, "mp4-decl-sync-not-rap");
        assert_eq!(e.mp4_expects()[0].sample, Some(2));
        let c = manifest("mp4x_cmaf_fragments");
        assert_eq!(c.mp4_target(), Some("v0/seg3.m4s"));
        assert_eq!(c.mp4_edits()[0].from.as_deref(), Some("v0/seg4.m4s"));
        assert!(
            c.mp4_edits()[0].to_edit().is_err(),
            "`from` : lecture du fichier"
        );
        let t = manifest("mp4x_dts_not_increasing");
        assert_eq!(
            t.mp4_edits()[0].to_edit().unwrap(),
            BoxEdit::Table {
                at: BoxSel::parse("moov/trak/mdia/minf/stbl/stts").unwrap(),
                rows: vec![vec![10, 512], vec![1, 0], vec![89, 512]],
            }
        );
        let b = manifest("mp4x_inband_sps");
        assert_eq!(
            b.mp4_edits()[0].to_edit().unwrap(),
            BoxEdit::Bytes {
                at: BoxSel::parse("moov/trak/mdia/minf/stbl/stsd/avc1/avcC").unwrap(),
                offset: 11,
                bytes: vec![0x1f],
            }
        );
        let bad = Mp4EditSpec {
            op: "bytes".to_owned(),
            at: Some("ftyp".to_owned()),
            field: None,
            value: None,
            entry: None,
            column: None,
            rows: Vec::new(),
            bytes: Some("0g".to_owned()),
            parent: None,
            after: None,
            offset: Some(0),
            size: None,
            len: None,
            from: None,
            boxes: Vec::new(),
        };
        assert!(matches!(bad.to_edit(), Err(BoxEditError::Unsupported(_))));
        let unknown = Mp4EditSpec {
            op: "nope".to_owned(),
            ..bad
        };
        assert!(unknown.to_edit().is_err());
    }

    #[test]
    fn bmff_entries_carry_tracks_events_and_annexes() {
        let names = [
            "mp4_h264_aac",
            "mp4_hevc",
            "mp4_aac_ac3",
            "mov_h264",
            "mov_noftyp",
            "fmp4_ref",
            "fmp4_emsg",
            "fmp4_evte",
            "mp4_cenc",
            "mp4_trackid_big",
            "hls_cmaf",
            "frag_lone",
            "mp4_long",
            "mp4_decl",
            "fmp4_decl",
            "mp4_intra_refresh",
            "mp4_open_gop",
            "conf_level",
            "conf_level_frag",
            "h264_hrd_cbr_mp4",
            "mp4_irregular_pts",
        ];
        // Fichiers fautifs de l'injecteur MP4 (`mp4_injected`) exclus : voir
        // `injected_entries_carry_their_recipe`.
        let bmff: Vec<&str> = all()
            .iter()
            .filter(|e| e.has("bmff") && !e.has("mp4_injected"))
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(bmff, names);
        for n in names {
            assert!(!manifest(n).tracks().is_empty(), "{n} : pistes attendues");
        }
        let ac3 = manifest("mp4_aac_ac3");
        let codecs: Vec<(u32, &str, &str)> = ac3
            .tracks()
            .iter()
            .map(|x| (x.track_id, x.handler.as_str(), x.codec.as_str()))
            .collect();
        assert_eq!(
            codecs,
            [(1, "vide", "h264"), (2, "soun", "aac"), (3, "soun", "ac3")]
        );
        assert_eq!(manifest("mp4_trackid_big").tracks()[1].track_id, 70_000);
        assert_eq!(manifest("fmp4_evte").tracks()[1].handler, "meta");
        assert!(manifest("mp4_long").big);
        // Événements insérés : rangs, versions, schémas.
        let ev = manifest("fmp4_emsg");
        let placed: Vec<(Option<u32>, u8, &str)> = ev
            .emsgs()
            .iter()
            .map(|x| (x.fragment, x.version, x.scheme.as_str()))
            .collect();
        assert_eq!(
            placed,
            [
                (Some(2), 1, "urn:scte:scte35:2013:bin"),
                (Some(3), 0, "https://aomedia.org/emsg/ID3"),
                (Some(4), 1, "urn:scte:scte35:2013:bin"),
            ]
        );
        assert_eq!(ev.emsgs()[0].data_bytes()[0], 0xFC);
        assert_eq!(&ev.emsgs()[1].data_bytes()[..3], b"ID3");
        // Chiffrement.
        let c = manifest("mp4_cenc");
        let cenc = c.cenc().unwrap();
        assert_eq!(cenc.scheme, "cenc");
        assert_eq!(cenc.kid_bytes().len(), 16);
        assert_eq!(cenc.systems, ["Widevine", "PlayReady", "FairPlay"]);
        assert!(manifest("mp4_h264_aac").cenc().is_none());
        // Fragment seul et annexes.
        let f = manifest("frag_lone");
        let frag = f.fragment().unwrap();
        assert_eq!(frag.segment, f.file);
        assert_eq!(
            (frag.init.as_str(), frag.bad_init.as_str()),
            ("frag_lone_init.mp4", "frag_lone_bad_init.mp4")
        );
        assert_eq!(
            f.annexes(),
            ["frag_lone_init.mp4", "frag_lone_bad_init.mp4"]
        );
        // HLS CMAF : variantes avec leur init, emsg au segment 3 de la variante 0.
        let h = manifest("hls_cmaf");
        assert_eq!(h.hls().unwrap().segments, 5);
        let inits: Vec<Option<&str>> = h.variants().iter().map(|v| v.init.as_deref()).collect();
        assert_eq!(inits, [Some("v0/init_0.mp4"), Some("v1/init_1.mp4")]);
        assert_eq!(
            h.annexes(),
            ["hls_cmaf/v0/init_0.mp4", "hls_cmaf/v1/init_1.mp4"]
        );
        assert!(
            h.emsgs()
                .iter()
                .all(|x| x.variant == Some(0) && x.segment == Some(3))
        );
        // Hors BMFF : rien.
        let r = manifest("ts_ref");
        assert!(r.tracks().is_empty() && r.emsgs().is_empty() && r.fragment().is_none());
        assert_eq!(r.annexes(), Vec::<String>::new());
        assert!(manifest("hls_ts_ref").variants()[0].init.is_none());
    }

    #[test]
    fn annex_paths_are_checked_against_the_entry() {
        let dir = std::env::temp_dir().join(format!("ma-annex-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("frag_lone_init.mp4"), b"x").unwrap();
        assert_eq!(
            annex_in(&dir, "frag_lone", "frag_lone_init.mp4"),
            dir.join("frag_lone_init.mp4")
        );
        let absent =
            std::panic::catch_unwind(|| annex_in(&dir, "frag_lone", "frag_lone_bad_init.mp4"));
        let msg = *absent.unwrap_err().downcast::<String>().unwrap();
        assert!(msg.contains("corpus absent"), "{msg}");
        let unknown = std::panic::catch_unwind(|| annex_in(&dir, "frag_lone", "autre.mp4"));
        let msg = *unknown.unwrap_err().downcast::<String>().unwrap();
        assert!(msg.contains("pas une annexe"), "{msg}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn expectations_parse() {
        let m: Manifest = toml::from_str(
            r#"
            [[file]]
            name = "x"
            file = "x.ts"
            codec = "h264"
            profile = "High"
            size = "640x360"
            fps = 25
            frames = 1
            gop = 1
            bframes = 0
            code_bits = 16
            code_modulo = 65536
            features = []
            big = false
            muxrate = 4000000
            expected_bps = { 0x100 = 25000000, 0x1FF = 12 }
            [[file.inject]]
            op = "sync"
            at = 0.376
            count = 3
            [[file.expect]]
            ind = "1.1"
            packet = 1002
            [[file.expect]]
            ind = "1.4"
            pid = 0x101
            packet = 1010
            cause = "1.1@1002"
            [[file.expect]]
            ind = "1.3"
            pid = 0x0000
            packet = 9000
            since = 6400
            [[file.tsduck_gap]]
            ind = "2.4"
            reason = "pcrverify mesure sur tout le fichier"
            [[file.tr_gap]]
            ind = "1.6"
            pid = 0x103
            packet = 7
            reason = "sous-titres clairsemés"
            "#,
        )
        .unwrap();
        let e = &m.file[0];
        assert_eq!(e.muxrate(), Some(4_000_000));
        assert_eq!(e.expected_bps(0x100), Some(25_000_000));
        assert_eq!(e.expected_bps(0x1FF), Some(12));
        assert_eq!(e.expected_bps(0x101), None);
        let x = e.expect();
        assert_eq!(x.len(), 3);
        assert_eq!(
            x[0],
            Expected {
                ind: "1.1".into(),
                pid: None,
                packet: 1002,
                since: None,
                cause: None
            }
        );
        assert_eq!((x[1].pid, x[1].packet), (Some(0x101), 1010));
        assert_eq!(x[1].cause.as_deref(), Some("1.1@1002"));
        assert_eq!(x[1].cause_parts(), Some(("1.1", 1002)));
        assert_eq!(x[2].since, Some(6400));
        assert_eq!(x[2].cause_parts(), None);
        let loss = Expected {
            cause: Some("loss@77".into()),
            ..x[1].clone()
        };
        assert_eq!(loss.cause_parts(), Some(("loss", 77)));
        assert_eq!(e.tsduck_gaps()[0].packet, None);
        assert_eq!(e.tsduck_gaps()[0].ind, "2.4");
        assert_eq!(e.tr_gaps()[0].pid, Some(0x103));
        assert_eq!(e.tr_gaps()[0].packet, Some(7));
        // Les fichiers du dépôt : causes et attendus de tr_sync.
        let sync = manifest("tr_sync");
        assert!(
            sync.expect()
                .iter()
                .any(|x| x.ind == "1.1" && x.packet == 1002)
        );
        assert!(
            sync.expect()
                .iter()
                .any(|x| x.ind == "1.4" && x.cause.as_deref() == Some("1.1@1002"))
        );
        assert_eq!(manifest("ts_tr").expect(), &[] as &[Expected]);
        assert_eq!(manifest("ts_cbr25").muxrate(), Some(27_000_000));
        assert!(manifest("ts_cbr25").expected_bps(0x100).is_some());
    }

    #[test]
    fn syntax_expectations_parse() {
        let m: Manifest = toml::from_str(
            r#"
            [[file]]
            name = "x"
            file = "x.h264"
            codec = "h264"
            profile = "High"
            size = "640x360"
            fps = 25
            frames = 1
            gop = 1
            bframes = 0
            code_bits = 16
            code_modulo = 65536
            features = ["syntax_error"]
            big = false
            [[file.syntax]]
            id = "syn-h264-sps-reserved-zero"
            value = 3
            frame = 0
            offset = 12
            "#,
        )
        .unwrap();
        assert_eq!(
            m.file[0].syntax_expect(),
            [SyntaxExpected {
                id: "syn-h264-sps-reserved-zero".into(),
                value: 3,
                frame: 0,
                offset: 12
            }]
        );
        assert_eq!(
            manifest("es_h264").syntax_expect(),
            &[] as &[SyntaxExpected]
        );
        // Chaque fichier fautif par construction a ses messages attendus.
        for e in all().iter().filter(|e| e.has("syntax_error")) {
            assert!(!e.syntax_expect().is_empty(), "{}", e.name);
            assert!(e.derived_from.is_some(), "{}", e.name);
        }
        let bad = r#"
            [[file]]
            name = "x"
            file = "x.h264"
            codec = "h264"
            profile = "High"
            size = "640x360"
            fps = 25
            frames = 1
            gop = 1
            bframes = 0
            code_bits = 16
            code_modulo = 65536
            features = []
            big = false
            [[file.syntax]]
            id = "a"
            value = 3
            frame = 0
            offset = 12
            pid = 1
            "#;
        assert!(toml::from_str::<Manifest>(bad).is_err());
    }

    /// Chaque entrée de conformité est saine ou a ses messages attendus, jamais les deux.
    #[test]
    fn conformance_expectations_parse() {
        for e in all() {
            assert!(!e.clean || e.conf_expects().is_empty(), "{}", e.name);
            assert!(!e.clean || e.syntax_expect().is_empty(), "{}", e.name);
            assert!(
                e.timing_except
                    .iter()
                    .all(|r| e.clean && (r.starts_with("tim-") || r.starts_with("buf-"))),
                "{}",
                e.name
            );
            assert!(
                !e.has("conf") || e.clean == e.conf_expects().is_empty(),
                "{}",
                e.name
            );
            for x in e.conf_expects() {
                assert!(x.id.starts_with("vid-") && x.count >= 1, "{}", e.name);
                assert!(x.frame.is_none_or(|f| f < e.frames), "{}", e.name);
            }
        }
        assert_eq!(
            manifest("ts_no_aud").conf_expects(),
            [ConfExpected {
                id: "vid-sys-aud".into(),
                count: 50,
                frame: Some(0),
                field: None,
            }]
        );
        let rate = manifest("h264_level_rate");
        assert_eq!(rate.conf_expects()[0].count, 1);
        for n in ["conf_level", "conf_level_frag"] {
            assert_eq!(manifest(n).conf_expects(), rate.conf_expects(), "{n}");
        }
        assert!(manifest("hevc_hdr10").clean && !manifest("hevc_720p_cut").clean);
    }

    #[test]
    #[should_panic(expected = "inconnu du manifeste")]
    fn unknown_name_panics() {
        let _ = manifest("nope");
    }

    #[test]
    fn corpus_dir_resolution() {
        let root = Path::new("/repo");
        assert_eq!(
            corpus_dir_from(Some("/x".into()), root),
            PathBuf::from("/x")
        );
        assert_eq!(
            corpus_dir_from(Some(OsString::new()), root),
            PathBuf::from("/repo/corpus/generated")
        );
        assert_eq!(
            corpus_dir_from(None, root),
            PathBuf::from("/repo/corpus/generated")
        );
    }

    #[test]
    fn default_corpus_dirs_are_in_the_repository() {
        // Défauts dans le dépôt, à côté de `corpus/manifest.toml` (dossiers ignorés par git).
        assert!(repo_root().join("corpus/manifest.toml").is_file());
        assert!(repo_root().join("corpus/public.toml").is_file());
    }

    #[test]
    #[should_panic(expected = "corpus absent : lancer cargo xtask corpus gen (")]
    fn missing_file_panics_with_instruction() {
        let _ = corpus_file_in(Path::new("/nonexistent-corpus"), "h264_720p_closed");
    }

    #[test]
    #[should_panic(expected = "corpus gen --big")]
    fn missing_big_file_suggests_big() {
        let _ = corpus_file_in(Path::new("/nonexistent-corpus"), "uhd_big");
    }

    #[test]
    fn if_present_only_for_big_files() {
        assert_eq!(
            if_present_in(Path::new("/nonexistent-corpus"), "uhd_big"),
            None
        );
        let dir = std::env::temp_dir().join(format!("ma-testkit-corpus-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("uhd_big.ts"), b"x").unwrap();
        let found = if_present_in(&dir, "uhd_big");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, Some(dir.join("uhd_big.ts")));
    }

    #[test]
    #[should_panic(expected = "réservé aux fichiers `big`")]
    fn if_present_rejects_regular_files() {
        let _ = if_present_in(Path::new("/nonexistent-corpus"), "h264_720p_closed");
    }

    #[test]
    #[should_panic(expected = "corpus public absent : lancer cargo xtask corpus fetch")]
    fn public_file_panics_with_the_fetch_hint() {
        let _ = public_file_in(Path::new("/nonexistent-corpus"), "BA1_Sony_D");
    }

    #[test]
    #[should_panic(expected = "flux inconnu de corpus/public.toml")]
    fn public_file_rejects_an_unknown_name() {
        let _ = public_file_in(Path::new("/nonexistent-corpus"), "nope");
    }

    #[test]
    fn public_file_names_follow_the_codec() {
        let dir = std::env::temp_dir().join(format!("ma-testkit-public-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("BA1_Sony_D.264"), b"x").unwrap();
        std::fs::write(dir.join("CONFWIN_A_Sony_1.265"), b"x").unwrap();
        let h264 = public_file_in(&dir, "BA1_Sony_D");
        let hevc = public_file_in(&dir, "CONFWIN_A_Sony_1");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(h264, dir.join("BA1_Sony_D.264"));
        assert_eq!(hevc, dir.join("CONFWIN_A_Sony_1.265"));
    }

    #[test]
    fn public_dir_resolution() {
        let root = Path::new("/repo");
        assert_eq!(
            public_dir_from(Some("/x".into()), root),
            PathBuf::from("/x")
        );
        assert_eq!(
            public_dir_from(Some(OsString::new()), root),
            PathBuf::from("/repo/corpus/public")
        );
        assert_eq!(
            public_dir_from(None, root),
            PathBuf::from("/repo/corpus/public")
        );
    }

    #[test]
    fn public_streams_are_split_by_codec() {
        let h264 = public_streams(Codec::H264);
        let hevc = public_streams(Codec::Hevc);
        assert!(!h264.is_empty() && !hevc.is_empty());
        assert!(
            h264.iter()
                .all(|s| s.codec == Codec::H264 && !s.covers.is_empty())
        );
        assert!(hevc.iter().all(|s| s.codec == Codec::Hevc));
        assert_eq!(public_streams(Codec::Mpeg2), []);
        assert!(h264.iter().chain(&hevc).any(|s| s.trace));
        let s = parse_public(
            r#"
            [[stream]]
            name = "X"
            codec = "hevc"
            covers = ["tiles_uniform"]
            trace = false
            [[stream.trace_gap]]
            unit = "*"
            name = "a*"
            reason = "r1"
            [[stream.expected_fault]]
            id = "syn-x"
            reason = "r2"
            "#,
        );
        assert_eq!(
            s[0].trace_gaps,
            [("*".to_owned(), "a*".to_owned(), "r1".to_owned())]
        );
        assert!(!s[0].trace);
        assert_eq!(
            s[0].expected_faults,
            [("syn-x".to_owned(), "r2".to_owned())]
        );
    }

    #[test]
    #[should_panic(expected = "codec « vp9 » inconnu")]
    fn public_manifest_rejects_an_unknown_codec() {
        let _ = parse_public("[[stream]]\nname = \"X\"\ncodec = \"vp9\"\ncovers = []\n");
    }

    #[test]
    fn gpu_gate_semantics() {
        assert!(gpu_gate(true, true));
        assert!(gpu_gate(true, false));
        assert!(!gpu_gate(false, false));
    }

    #[test]
    #[should_panic(expected = "MA_REQUIRE_GPU=1")]
    fn gpu_gate_fails_when_required() {
        let _ = gpu_gate(false, true);
    }

    #[test]
    fn require_vaapi_matches_device_presence() {
        // Sans MA_REQUIRE_GPU, le résultat suit la présence du périphérique ; avec, il vaut `true`
        // (le périphérique existe, sinon la fonction a paniqué).
        assert_eq!(require_vaapi(), has_render_device());
    }
}
