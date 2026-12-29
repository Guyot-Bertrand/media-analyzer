//! Génération du corpus de test (`cargo xtask corpus gen`).
//!
//! Chaque image porte son numéro de présentation (modulo `code_modulo`) sur 16 bits dans une bande
//! en haut de l'image. Les fichiers sont décrits par `corpus/manifest.toml` et créés dans
//! `$MA_CORPUS_DIR` (défaut `corpus/generated` du dépôt, ignoré par git). La génération est idempotente.
//!
//! Corpus TR 101 290 (M3) : `ts_tr` (multiplex de base à deux programmes et tables SI), `ts_cbr25`
//! (CBR à 25 Mb/s) et les fichiers `tr_*` dérivés de `ts_tr` par l'injecteur ([`crate::inject`]).
//!
//! Syntaxe vidéo (M4) : les fichiers `syntax_error` sont dérivés octet à octet de leur source
//! ([`derive_syntax_error`]), sans réencodage.
//!
//! ISO BMFF (M8b) : les entrées de feature `bmff` (MP4, MOV, fMP4, CMAF) ont leurs recettes et
//! leurs vérifications dans [`mp4`].
//!
//! Conformité vidéo (M8e) : les entrées de feature `conf` ont leurs retouches et leurs
//! vérifications dans [`conf`].
//!
//! Timing et buffers (M8f) : entrées de feature `timing`, dans [`timing`].

mod conf;
pub(crate) mod dash;
mod mp4;
mod timing;

use anyhow::{Context, bail};
use ma_ts::PacketFormat;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::inject::{self, Inject};

/// Taille d'un paquet TS.
const TS_PACKET: usize = 188;
/// PID du flux vidéo écrit par le muxer `mpegts` de `FFmpeg`.
const VIDEO_PID: u16 = 0x100;
/// Taille minimale de `uhd_big`.
const BIG_TARGET_BYTES: u64 = 4_000_000_000;
/// Taille maximale de `tr_flood` (fichier ouvert par les tests de l'interface sur le pont).
const FLOOD_MAX_BYTES: usize = 200_000_000;

#[derive(Debug, Deserialize)]
struct Manifest {
    file: Vec<Entry>,
}

/// Description d'un fichier du corpus (voir `corpus/manifest.toml`).
#[derive(Debug, Clone, Deserialize)]
pub struct Entry {
    pub name: String,
    pub file: String,
    pub codec: String,
    pub profile: String,
    pub size: String,
    pub fps: u32,
    pub frames: u32,
    pub gop: u32,
    pub bframes: u32,
    /// Largeur du code incrusté (16 bits, fixée par `code_filter`) : lue seulement par les
    /// tests du générateur ; `ma-testkit` lit le manifeste avec sa propre structure.
    #[allow(dead_code)]
    pub code_bits: u32,
    pub code_modulo: u32,
    pub features: Vec<String>,
    pub big: bool,
    pub bitrate: Option<String>,
    pub derived_from: Option<String>,
    /// Débit du multiplex CBR (`-muxrate`), en bit/s.
    pub muxrate: Option<u64>,
    /// `size_change` : taille (« `WxH` ») de la 2e séquence, à partir de l'image `frames / 2`.
    pub second_size: Option<String>,
    /// MPTS : décalage du numéro incrusté par vidéo, dans l'ordre des programmes (absent = 0).
    #[serde(default)]
    pub code_offsets: Vec<u32>,
    /// Empreinte du fichier entier (« fnv1a64:<16 chiffres hexadécimaux> ») : une source
    /// d'injections dont `FFmpeg` changerait le contenu fait échouer la génération (« source
    /// modifiée : mettre à jour le manifeste »).
    pub fingerprint: Option<String>,
    /// Débit attendu par PID (clé « 0x100 »), relevé par `tsanalyze` à la génération.
    #[serde(default)]
    pub expected_bps: BTreeMap<String, u64>,
    /// Injections (fichiers `tr_injected`), appliquées dans l'ordre à la source.
    #[serde(default)]
    pub inject: Vec<Inject>,
    /// Occurrences TR 101 290 attendues (liste exhaustive, conséquences comprises).
    #[serde(default)]
    pub expect: Vec<Expect>,
    /// `tr_flood` : nombre d'occurrences attendues par indicateur (liste exhaustive des
    /// indicateurs, hors 2.4), trop nombreuses pour `[[file.expect]]`.
    #[serde(default)]
    pub expect_count: BTreeMap<String, u64>,
    /// Mire (`bars`) : zones de référence de l'image 0, égales à [`bars_zones`].
    #[serde(default)]
    pub zone: Vec<Zone>,
    /// `afd` : `active_format` (AFD, 4 bits) inséré dans chaque image, vérifié avec `ffprobe`.
    pub afd: Option<u8>,
    /// `two_videos` : valeurs attendues, relevées avec `ffprobe`.
    pub two_videos: Option<TwoVideos>,
    /// HLS (`hls`, `[file.hls]`) : découpe en segments et fenêtre listée.
    pub hls: Option<Hls>,
    /// HLS (`[[file.variant]]`) : variantes, dans l'ordre de la playlist maître.
    #[serde(default)]
    pub variant: Vec<Variant>,
    /// `hls_faults` (`[[file.hls_fault]]`) : défauts appliqués à la source, dans l'ordre.
    #[serde(default)]
    pub hls_fault: Vec<HlsFault>,
    /// ISO BMFF (`[[file.track]]`) : pistes attendues, dans l'ordre du `moov`.
    #[serde(default)]
    pub track: Vec<mp4::Track>,
    /// ISO BMFF (`[[file.emsg]]`) : boîtes `emsg` insérées, dans l'ordre du fichier.
    #[serde(default)]
    pub emsg: Vec<mp4::Emsg>,
    /// ISO BMFF (`[file.cenc]`) : chiffrement.
    pub cenc: Option<mp4::Cenc>,
    /// Fragment seul (`[file.fragment]`) et ses annexes.
    pub fragment: Option<mp4::Fragment>,
    /// Injecteur MP4 (feature `mp4_injected`) : fichier modifié d'une source à plusieurs
    /// fichiers, relatif au dossier de la source (`v0/seg3.m4s`).
    pub mp4_target: Option<String>,
    /// Injecteur MP4 (`[[file.mp4_edit]]`) : modifications appliquées à la source, dans l'ordre.
    #[serde(default)]
    pub mp4_edit: Vec<ma_testkit::Mp4EditSpec>,
    /// Injecteur MP4 (`[[file.mp4_expect]]`) : messages de famille `Mp4` attendus (liste
    /// exhaustive), lus par le test `mp4_injected` de `ma-open`.
    #[serde(default)]
    pub mp4_expect: Vec<ma_testkit::Mp4Expect>,
    /// DASH (`[file.dash]`, M8d) : MPD et adressage.
    pub dash: Option<ma_testkit::DashLayout>,
    /// DASH (`[[file.representation]]`) : Representations, dans l'ordre du MPD.
    #[serde(default)]
    pub representation: Vec<ma_testkit::DashRepresentation>,
    /// DASH (`[[file.dash_expect]]`) : messages de familles `Dash` et `Mp4` attendus (liste exhaustive),
    /// lus par le test `dash_corpus_messages_exact` de `ma-open`.
    #[serde(default)]
    pub dash_expect: Vec<ma_testkit::DashExpect>,
    /// Flux sain : aucun message de conformité vidéo attendu (`VCONF.CLEAN.01`). Lu ici par les
    /// seuls tests du générateur ; les bancs le lisent dans `ma_testkit::CorpusEntry`.
    #[allow(dead_code)]
    #[serde(default)]
    pub clean: bool,
    /// Entrée saine : règles de timing qu'elle lève quand même, comme `ma_testkit::CorpusEntry` ;
    /// lu ici par les seuls tests du générateur.
    #[allow(dead_code)]
    #[serde(default)]
    pub timing_except: Vec<String>,
    /// HEVC HDR : `MaxCLL,MaxFALL` écrits par x265 avec le mastering [`MASTER_DISPLAY`].
    pub max_cll: Option<String>,
    /// H.264 : niveau déclaré par x264 (« 4.0 »), même si le flux le dépasse.
    pub level: Option<String>,
    /// H.264 et HEVC : HRD NAL `[débit en kb/s, CPB en kbit]`, à débit variable, ou constant avec la
    /// feature `hrd_cbr`.
    pub nal_hrd: Option<[u32; 2]>,
}

/// Découpe d'une entrée HLS (`[file.hls]`) : dossier `<nom>/` avec `master.m3u8`, puis
/// `v<n>/index.m3u8` et `v<n>/seg<k>.ts` par variante (`hls_segment_filename` de `FFmpeg`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hls {
    /// Segments écrits par variante.
    pub segments: u32,
    /// Durée de chaque segment (`-hls_time`), en secondes.
    pub segment_s: u32,
    /// Segments listés `[premier, dernier]` (inclus) de chaque playlist média ; absent : tous.
    /// Les autres restent sur le disque (segments à reconstituer).
    pub listed: Option<[u32; 2]>,
    /// Playlists en direct : ni `EXT-X-PLAYLIST-TYPE`, ni `EXT-X-ENDLIST`.
    #[serde(default)]
    pub live: bool,
}

/// Variante d'une entrée HLS (`[[file.variant]]`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    /// Taille de l'image, « `WxH` ».
    pub size: String,
    /// Débit vidéo visé (`-b:v`), écrit comme pour `FFmpeg` (« 1M », « 400k »).
    pub bitrate: String,
    /// HLS CMAF : segment d'initialisation, relatif au dossier de l'entrée.
    pub init: Option<String>,
}

/// Défaut d'une entrée `hls_faults` (`[[file.hls_fault]]`), appliqué à la variante `variant` :
/// `removed` (segment `segment` retiré du dossier, toujours listé), `extinf` (`EXTINF` du segment
/// porté à `value` s), `no_endlist` (`EXT-X-ENDLIST` retiré), `daterange` (date du programme avant
/// le 1er segment et `EXT-X-DATERANGE` de `value` s datée du début du segment), `cue_out`
/// (`EXT-X-CUE-OUT` de `value` s avant le segment), `cue_in` (`EXT-X-CUE-IN` avant le segment ;
/// au-delà du dernier : après tous), `shift` (PCR, PTS et DTS de tous les segments avancés de
/// `value` ticks à 90 kHz).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HlsFault {
    pub kind: String,
    pub variant: u32,
    pub segment: Option<u32>,
    pub value: Option<f64>,
}

/// Valeurs de `ts_two_videos` (`[file.two_videos]`) : un programme avec la vidéo 0x100 (cadence
/// `fps`) et la vidéo 0x110 (cadence `second_fps`, décalée de `offset_ticks`), dont les PTS
/// reculent de `break_back_ticks` sans `discontinuity_indicator`. PTS en ticks de 90 kHz.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TwoVideos {
    /// Cadence de 0x110, en i/s.
    pub second_fps: u32,
    /// Nombre d'images de 0x110.
    pub second_frames: u32,
    /// 1er PTS de 0x100 (P0) et de 0x110 (P0 + `offset_ticks`).
    pub first_pts: i64,
    pub second_first_pts: i64,
    /// Décalage de 0x110 sur 0x100 au départ.
    pub offset_ticks: i64,
    /// Rang de décodage, dans 0x110, de la première image après la rupture (une image IDR).
    pub break_decode_idx: u32,
    /// PTS de 0x110 juste avant la rupture (image précédente en décodage) et juste après.
    pub break_pts_before: i64,
    pub break_pts_after: i64,
    /// Recul du PTS à la rupture.
    pub break_back_ticks: i64,
}

/// Zone de référence d'une mire (`[[file.zone]]`), lue aussi par `ma-testkit` et les tests de
/// l'interface.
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

/// Occurrence attendue (`[[file.expect]]`), lue aussi par `ma-testkit`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    pub ind: String,
    pub pid: Option<u16>,
    pub packet: u64,
    pub since: Option<u64>,
    pub cause: Option<String>,
}

impl Entry {
    fn has(&self, feature: &str) -> bool {
        self.features.iter().any(|f| f == feature)
    }

    /// Largeur et hauteur de l'image.
    fn dims(&self) -> anyhow::Result<(u32, u32)> {
        parse_dims(&self.size)
    }
}

/// Largeur et hauteur d'une taille « `WxH` ».
fn parse_dims(size: &str) -> anyhow::Result<(u32, u32)> {
    let (w, h) = size.split_once('x').context("taille « WxH » attendue")?;
    Ok((w.parse()?, h.parse()?))
}

impl Entry {
    /// Taille de la 2e séquence d'un fichier `size_change`.
    fn second_dims(&self) -> anyhow::Result<(u32, u32)> {
        parse_dims(
            self.second_size
                .as_deref()
                .context("size_change : `second_size` attendu")?,
        )
    }
}

/// Charge le manifeste versionné.
pub fn load_manifest(root: &Path) -> anyhow::Result<Vec<Entry>> {
    let path = root.join("corpus/manifest.toml");
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("lecture de {}", path.display()))?;
    parse_manifest(&text)
}

fn parse_manifest(text: &str) -> anyhow::Result<Vec<Entry>> {
    Ok(toml::from_str::<Manifest>(text)?.file)
}

/// Dossier du corpus : `--out`, sinon `$MA_CORPUS_DIR`, sinon `corpus/generated` du dépôt.
pub fn corpus_dir(out: Option<PathBuf>) -> PathBuf {
    if let Some(p) = out {
        return p;
    }
    if let Some(p) = std::env::var_os("MA_CORPUS_DIR").filter(|p| !p.is_empty()) {
        return p.into();
    }
    crate::repo_root().join("corpus/generated")
}

/// Filtre `ffmpeg` incrustant le numéro `n mod modulo` sur 16 bits dans la bande du haut
/// (`h / 24` lignes de luma, 16 blocs de `w / 16` colonnes).
///
/// Les chromas sont neutralisées (128) sur `lt(Y,{bh})` : en 4:2:0, `Y` y compte des lignes de
/// chroma, la bande neutre couvre donc `2 × bh` lignes de luma, le double de la bande codée. Sans
/// effet sur la lecture du code (luma seule) ; laissé tel quel pour ne pas changer le corpus.
fn code_filter(w: u32, h: u32, modulo: u32, pix_fmt: &str) -> String {
    code_filter_from(w, h, modulo, pix_fmt, 0)
}

/// [`code_filter`] dont la 1re image porte le numéro `first` (2e séquence d'un `size_change`).
fn code_filter_from(w: u32, h: u32, modulo: u32, pix_fmt: &str, first: u32) -> String {
    let n = if first == 0 {
        "N".to_owned()
    } else {
        format!("(N+{first})")
    };
    let bw = w / 16;
    let bh = h / 24;
    let width = bw * 16;
    format!(
        "format=yuv420p,geq=lum='if(lt(Y,{bh})*lt(X,{width}), \
255*mod(floor(mod({n},{modulo})/pow(2,floor(X/{bw}))),2), lum(X,Y))':\
cb='if(lt(Y,{bh}),128,cb(X,Y))':cr='if(lt(Y,{bh}),128,cr(X,Y))',format={pix_fmt}"
    )
}

/// Format de pixels d'une entrée : 10 bits pour les profils « … 10 » (et `coded_10bit`, dont le
/// profil déclaré est retouché), 8 bits sinon. Le même format sert au filtre d'incrustation (`encode`) et à l'encodeur (`encoder_args`).
fn pix_fmt(entry: &Entry) -> &'static str {
    if entry.profile.ends_with("10") || entry.has("coded_10bit") {
        "yuv420p10le"
    } else {
        "yuv420p"
    }
}

/// Arguments d'encodage (codec, profil, structure de GOP, couleurs déclarées) d'une entrée.
fn encoder_args(entry: &Entry) -> anyhow::Result<Vec<String>> {
    let mut args = codec_args(entry)?;
    args.extend(color_args(entry));
    Ok(args)
}

/// Arguments du codec (codec, profil, structure de GOP) d'une entrée.
fn codec_args(entry: &Entry) -> anyhow::Result<Vec<String>> {
    let open = u8::from(entry.has("open_gop"));
    let pix_fmt = pix_fmt(entry);
    let (gop, bframes) = (entry.gop, entry.bframes);
    let strs = |v: &[&str]| v.iter().map(|item| (*item).to_owned()).collect::<Vec<_>>();
    let mut args = match (entry.codec.as_str(), entry.profile.as_str()) {
        ("h264", "High") => x264_args("high", pix_fmt),
        ("h264", "High 10") => x264_args("high10", pix_fmt),
        // Profils déclarés par retouche ([`conf`]) d'un flux codé en High (transformée 8 x 8) et
        // en Main (CABAC).
        ("h264", "Main") if entry.has("conf_edit") => x264_args("high", pix_fmt),
        ("h264", "Baseline") if entry.has("conf_edit") => x264_args("main", pix_fmt),
        ("hevc", "Main" | "Main 10") => strs(&[
            "-c:v",
            "libx265",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            pix_fmt,
        ]),
        ("mpeg2video", "Main") if entry.has("timing") => return Ok(timing::mpeg2_args(entry)),
        ("mpeg2video", "Main") => {
            let mut args = strs(&[
                "-c:v",
                "mpeg2video",
                "-profile:v",
                "main",
                "-level:v",
                "main",
                "-pix_fmt",
                pix_fmt,
            ]);
            // GOP fermé (`+cgop`) : l'encodeur MPEG-2 produit des GOP de (bframes + 1) × k + 1
            // images (le manifeste doit donner une telle valeur, 13 avec 2 B ; 12 donnerait 10).
            // GOP ouvert (`open_gop`, sans `+cgop`) : GOP de `gop` images, `closed_gop = 0` sauf
            // sur le premier ; les B qui précèdent une I en présentation la suivent en décodage.
            let flags = if open == 1 {
                "+ildct+ilme"
            } else {
                "+ildct+ilme+cgop"
            };
            args.extend(strs(&[
                "-g",
                &gop.to_string(),
                "-bf",
                &bframes.to_string(),
                "-flags",
                flags,
                "-sc_threshold",
                "1000000000",
                "-top",
                "1",
            ]));
            args.extend(strs(&[
                "-b:v", "6M", "-maxrate", "9M", "-bufsize", "1835008",
            ]));
            return Ok(args);
        }
        (codec, profile) => bail!("recette inconnue pour {codec} / {profile}"),
    };
    // x264 en GOP ouvert : avec `b-adapt=0` l'I de reprise tombe toujours après une P, sans B de
    // tête. `b-adapt=2` sans pyramide de B place des B qui précèdent l'I en présentation et le
    // suivent en décodage (images `Skippable`).
    let b_adapt = if entry.has("open_gop") && entry.codec == "h264" {
        "b-adapt=2:b-pyramid=none"
    } else {
        "b-adapt=0"
    };
    // H.264 entrelacé : `+ildct+ilme` active l'entrelacement de x264 (MBAFF), `tff=1` fixe l'ordre
    // des trames (haut d'abord).
    let interlaced = if entry.codec == "h264" && entry.has("interlaced") {
        args.extend(strs(&["-flags", "+ildct+ilme"]));
        ":tff=1"
    } else {
        ""
    };
    let flags = x264_flags(entry);
    let params = if entry.codec == "h264" {
        format!(
            "keyint={gop}:min-keyint={gop}:scenecut=0:bframes={bframes}:{b_adapt}:open-gop={open}{interlaced}{flags}"
        )
    } else {
        x265_params(entry, open)
    };
    args.push(
        if entry.codec == "h264" {
            "-x264-params"
        } else {
            "-x265-params"
        }
        .to_owned(),
    );
    args.push(params);
    // Sans perte : aucun débit cible.
    if !entry.has("lossless") {
        args.extend(strs(&["-b:v", entry.bitrate.as_deref().unwrap_or("4M")]));
    }
    Ok(args)
}

/// Arguments communs aux entrées x264 : `profile` codé et format de pixels.
fn x264_args(profile: &str, pix_fmt: &str) -> Vec<String> {
    [
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-profile:v",
        profile,
        "-pix_fmt",
        pix_fmt,
    ]
    .map(str::to_owned)
    .to_vec()
}

/// Paramètres x264 propres à certaines entrées, à la suite des autres.
fn x264_flags(entry: &Entry) -> String {
    let mut flags = String::new();
    // CBR (`ts_cbr25`) : x264 bourre le flux (NAL de remplissage) pour un débit constant.
    if entry.has("cbr") {
        flags.push_str(":nal-hrd=cbr");
    }
    // Rafraîchissement progressif (`intra_refresh`) : une seule image I (la première), puis des P
    // dont une colonne de macroblocs intra balaie l'image en `gop` images ; un SEI recovery point
    // marque le début de chaque balayage (images gop, 2 × gop…).
    if entry.has("intra_refresh") {
        flags.push_str(":intra-refresh=1");
    }
    if let Some(level) = &entry.level {
        let _ = write!(flags, ":level={level}");
    }
    // Un seul fil : avec un VBV, la sortie de x264 à plusieurs fils change d'un lancement à l'autre,
    // et `conf_level` et `conf_level_frag`, qui en dérivent, ont une empreinte.
    if let Some([rate, cpb]) = entry.nal_hrd {
        let mode = if entry.has("hrd_cbr") { "cbr" } else { "vbr" };
        let _ = write!(
            flags,
            ":nal-hrd={mode}:vbv-maxrate={rate}:vbv-bufsize={cpb}:threads=1"
        );
        // AUD écrit par x264, donc compté dans son HRD : `FFmpeg` (mpegts) en ajouterait un de
        // 6 octets par image, et l'écart s'accumulerait à débit constant (H.264 C-16).
        if entry.has("timing") {
            flags.push_str(":aud=1");
        }
    }
    // Cadence fixe déclarée (`fixed_frame_rate_flag` = 1).
    if entry.has("fixed_rate") {
        flags.push_str(":force-cfr=1");
    }
    // Taille de chaque image bornée : VBV d'une image, sans HRD déclaré.
    if entry.has("even_sizes") {
        flags.push_str(":vbv-maxrate=450:vbv-bufsize=18:threads=1");
    }
    if entry.has("two_slices") {
        flags.push_str(":slices=2");
    }
    // Baseline retouché : la prédiction pondérée des P (défaut de `veryfast`) serait un second
    // outil hors profil.
    if entry.profile == "Baseline" {
        flags.push_str(":weightp=0");
    }
    flags
}

/// Mastering P3-D65, 1 000 et 0,0050 cd/m² (x265 : V, B, R, blanc en 0,00002 ; luminances en
/// 0,0001 cd/m²).
const MASTER_DISPLAY: &str =
    "G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,50)";

/// Paramètres x265 d'une entrée HEVC (`open` : GOP ouvert). Sans perte (`lossless`, mire) : x265
/// contourne la quantification.
fn x265_params(entry: &Entry, open: u8) -> String {
    let (gop, bframes) = (entry.gop, entry.bframes);
    let lossless = if entry.has("lossless") {
        "lossless=1:"
    } else {
        ""
    };
    let mut params = format!(
        "{lossless}keyint={gop}:min-keyint={gop}:scenecut=0:bframes={bframes}:b-adapt=0:open-gop={open}:repeat-headers=1:log-level=error"
    );
    if let Some(cll) = &entry.max_cll {
        let _ = write!(params, ":master-display={MASTER_DISPLAY}:max-cll={cll}");
    }
    // HRD NAL ; un seul fil, comme pour x264.
    if let Some([rate, cpb]) = entry.nal_hrd {
        let _ = write!(
            params,
            ":hrd=1:vbv-maxrate={rate}:vbv-bufsize={cpb}:pools=1:frame-threads=1"
        );
    }
    // SEI `alternative_transfer_characteristics` : HLG (18).
    if entry.has("alt_transfer_hlg") {
        params.push_str(":atc-sei=18");
    }
    // Codage en trames (`field_seq_flag` = 1), trame haute d'abord : la source donne les trames.
    if entry.has("interlaced") {
        params.push_str(":interlace=tff");
    }
    // Empreinte MD5 de chaque image (SEI suffixe).
    if entry.has("picture_hash") {
        params.push_str(":hash=1");
    }
    // Rafraîchissement progressif. Les outils coupés laissent passer des échantillons ou des
    // vecteurs de la zone non rafraîchie : avec eux, un décodage commencé à un balayage ne se
    // rétablit jamais, et le point de reprise ajouté par [`conf`] serait faux.
    if entry.has("intra_refresh") {
        params.push_str(
            ":intra-refresh=1:no-temporal-mvp=1:no-sao=1:no-deblock=1:ref=1:constrained-intra=1",
        );
    }
    params
}

/// Couleurs déclarées dans la VUI (M7, Tâche 8) : matrice BT.601 (`color_bt601`) ou BT.709
/// (`color_bt709`, mire de la Tâche 12), plage pleine (`full_range`) ; BT.2020 (M8e) avec la
/// fonction de transfert de [`bt2020_transfer`].
fn color_args(entry: &Entry) -> Vec<String> {
    let mut args = Vec::new();
    if entry.has("color_bt709") {
        args.extend(
            [
                "-colorspace",
                "bt709",
                "-color_primaries",
                "bt709",
                "-color_trc",
                "bt709",
            ]
            .map(str::to_owned),
        );
    }
    if entry.has("color_bt601") {
        args.extend(
            [
                "-colorspace",
                "smpte170m",
                "-color_primaries",
                "smpte170m",
                "-color_trc",
                "smpte170m",
            ]
            .map(str::to_owned),
        );
    }
    if let Some(trc) = bt2020_transfer(entry) {
        args.extend(
            [
                "-colorspace",
                "bt2020nc",
                "-color_primaries",
                "bt2020",
                "-color_trc",
                trc,
            ]
            .map(str::to_owned),
        );
    }
    if entry.has("full_range") {
        args.extend(["-color_range", "pc"].map(str::to_owned));
    }
    args
}

/// Fonction de transfert (nom `FFmpeg`) d'une entrée BT.2020 : PQ (16, `color_pq`), HLG (18,
/// `color_hlg`) ou BT.2020 10 bits (14, `color_bt2020`).
fn bt2020_transfer(entry: &Entry) -> Option<&'static str> {
    [
        ("color_pq", "smpte2084"),
        ("color_hlg", "arib-std-b67"),
        ("color_bt2020", "bt2020-10"),
    ]
    .into_iter()
    .find_map(|(feature, trc)| entry.has(feature).then_some(trc))
}

/// `color_space` et `color_range` attendus de ffprobe pour une entrée à feature de couleur
/// (`color_bt601`, `color_bt709`, BT.2020, `full_range`, `color_unspecified`) ; `None` sans feature de
/// couleur (non vérifié). Une matrice déclarée sans plage fait écrire à l'encodeur une plage
/// limitée (`tv`).
fn expected_color(e: &Entry) -> Option<(&'static str, &'static str)> {
    if e.has("color_unspecified") {
        return Some(("unknown", "unknown"));
    }
    let bt2020 = bt2020_transfer(e).is_some();
    if !e.has("color_bt601") && !e.has("color_bt709") && !e.has("full_range") && !bt2020 {
        return None;
    }
    let space = if bt2020 {
        "bt2020nc"
    } else if e.has("color_bt601") {
        "smpte170m"
    } else if e.has("color_bt709") {
        "bt709"
    } else {
        "unknown"
    };
    let range = if e.has("full_range") { "pc" } else { "tv" };
    Some((space, range))
}

/// Vérifie la matrice et la plage déclarées d'une entrée à feature de couleur.
fn verify_color(e: &Entry, path: &Path) -> anyhow::Result<()> {
    let Some((space, range)) = expected_color(e) else {
        return Ok(());
    };
    let got_space = probe(path, "stream=color_space", &[])?;
    let got_range = probe(path, "stream=color_range", &[])?;
    if got_space != space || got_range != range {
        bail!(
            "{} : couleurs {got_space}/{got_range} au lieu de {space}/{range}",
            e.name
        );
    }
    Ok(())
}

/// Barres de la mire (M7, Tâche 12), de gauche à droite : nom, `[Y, U, V]` 8 bits (BT.709, plage
/// limitée, 75 %, arrondies), couleur nominale R'G'B' 8 bits.
const BARS: [(&str, [u32; 3], [u8; 3]); 8] = [
    ("blanc", [180, 128, 128], [191, 191, 191]),
    ("jaune", [168, 44, 136], [191, 191, 0]),
    ("cyan", [145, 147, 44], [0, 191, 191]),
    ("vert", [133, 63, 52], [0, 191, 0]),
    ("magenta", [63, 193, 204], [191, 0, 191]),
    ("rouge", [51, 109, 212], [191, 0, 0]),
    ("bleu", [28, 212, 120], [0, 0, 191]),
    ("noir", [16, 128, 128], [0, 0, 0]),
];
/// Luma du damier (8 bits) : pixels où `x + y` est pair, puis impair.
const CHECKER_LUMA: [u32; 2] = [16, 235];
/// Marge des zones de référence des barres (pixels luma) : loin des bords de la barre.
const BAR_MARGIN: u32 = 8;

/// Géométrie de la mire d'une image `w` × `h` : (largeur d'une barre, hauteur de la bande du
/// numéro, origine x et y du damier, côté du damier), toutes paires (chroma 4:2:0 alignée).
fn bars_geometry(w: u32, h: u32) -> anyhow::Result<(u32, u32, u32, u32, u32)> {
    let (bar, band, side) = (w / 8, h / 24, h / 6);
    let (cx, cy) = (w / 2 - side / 2, h / 2 - side / 2);
    if !w.is_multiple_of(16) || [bar, band, side, cx, cy].iter().any(|v| v % 2 != 0) {
        bail!("mire : taille {w}x{h} sans géométrie paire");
    }
    Ok((bar, band, cx, cy, side))
}

/// Multiplicateur des valeurs 8 bits à la profondeur de l'entrée (× 4 en 10 bits).
fn depth_mult(e: &Entry) -> u32 {
    if pix_fmt(e) == "yuv420p" { 1 } else { 4 }
}

/// Zones de référence de l'image 0 de la mire `e` (celles que le manifeste doit porter).
fn bars_zones(e: &Entry) -> anyhow::Result<Vec<Zone>> {
    let (w, h) = e.dims()?;
    let (bar, band, cx, cy, side) = bars_geometry(w, h)?;
    let m = depth_mult(e);
    let mid = 128 * m;
    let mut zones = vec![Zone {
        name: "code".to_owned(),
        rect: [0, 0, w, band],
        // Image 0 : numéro 0, tous les blocs noirs.
        yuv: [0, mid, mid],
        yuv_odd: None,
        rgb: None,
    }];
    let top = band + BAR_MARGIN;
    for (i, (name, yuv, rgb)) in (0u32..).zip(BARS) {
        zones.push(Zone {
            name: name.to_owned(),
            rect: [
                bar * i + BAR_MARGIN,
                top,
                bar - 2 * BAR_MARGIN,
                cy - BAR_MARGIN - top,
            ],
            yuv: yuv.map(|c| c * m),
            yuv_odd: None,
            rgb: Some(rgb),
        });
    }
    zones.push(Zone {
        name: "damier".to_owned(),
        rect: [cx, cy, side, side],
        yuv: [CHECKER_LUMA[0] * m, mid, mid],
        yuv_odd: Some([CHECKER_LUMA[1] * m, mid, mid]),
        rgb: None,
    });
    Ok(zones)
}

/// Filtre `ffmpeg` de la mire `e` (source `color` noire à la taille de l'image) : `geq` évalué à la
/// profondeur du fichier (valeurs exactes, sans conversion), bande du numéro comme [`code_filter`].
fn bars_filter(entry: &Entry) -> anyhow::Result<String> {
    let (width, height) = entry.dims()?;
    let (bar, band, cx, cy, side) = bars_geometry(width, height)?;
    let m = depth_mult(entry);
    let fmt = pix_fmt(entry);
    // Valeur de la barre `ld(0)` pour la composante `c`.
    let pick = |c: usize| {
        BARS.iter()
            .enumerate()
            .rev()
            .fold(String::new(), |acc, (i, (_, yuv, _))| {
                let v = yuv[c] * m;
                if acc.is_empty() {
                    v.to_string()
                } else {
                    format!("if(eq(ld(0),{i}),{v},{acc})")
                }
            })
    };
    let code_w = width / 16;
    let modulo = entry.code_modulo;
    let (lo, hi) = (CHECKER_LUMA[0] * m, CHECKER_LUMA[1] * m);
    let patch = |d: u32| {
        format!(
            "between(X,{},{})*between(Y,{},{})",
            cx / d,
            (cx + side) / d - 1,
            cy / d,
            (cy + side) / d - 1
        )
    };
    let lum = format!(
        "st(0,floor(X/{bar}));if(lt(Y,{band}),{white}*mod(floor(mod(N,{modulo})/pow(2,floor(X/{code_w}))),2),\
if({p},if(mod(X+Y,2),{hi},{lo}),{bars}))",
        white = 255 * m,
        p = patch(1),
        bars = pick(0)
    );
    let chroma = |c: usize| {
        format!(
            "st(0,floor(X/{}));if(lt(Y,{})+{},{},{})",
            bar / 2,
            band / 2,
            patch(2),
            128 * m,
            pick(c)
        )
    };
    Ok(format!(
        "format={fmt},geq=lum='{lum}':cb='{}':cr='{}',format={fmt}",
        chroma(1),
        chroma(2)
    ))
}

/// Débit du multiplex de la mire (bit/s). Sans débit fixé, le flux reste conforme en temps des PCR
/// (aucun trou de PCR ni de table de plus de 0,5 s) mais compte une vraie 2.3a (PCR 3 et 301
/// à 80 ms) et l'analyseur y lève aussi 1.3, 1.5 et 2.5 au paquet 422 : ce sont, très
/// probablement, de fausses occurrences de l'arrivée extrapolée (`ma_ts::clock::ArrivalClock`).
/// L'image I sans perte pèse 30 à 60 fois une P (297 paquets entre les PCR 422 et 719, à 40 ms
/// l'un de l'autre), au-delà de l'hypothèse de l'horloge (image I de moins de 25 fois une P) ;
/// la rafale dépasse 1 s au débit médian, le plafond de 100 ms est levé et l'arrivée extrapolée
/// franchit 0,5 s. Le débit constant évite ce cas ; le cas à débit variable est l'entrée
/// `bars_vbr` (feature `vbr`, M8a, Tâche 9 : plafond corrigé, RPT.ARRIVAL.02). Pas de `muxrate`
/// au manifeste : la mire n'entre pas dans les contre-vérifications CBR (2.4).
const BARS_MUXRATE: &str = "3000000";

/// Encode la mire `e` (sans perte, voir [`bars_filter`]), multiplex à débit constant, ou à débit
/// variable (sans `-muxrate`) pour la feature `vbr` (`bars_vbr`, M8a, Tâche 9 ; RPT.ARRIVAL.02).
fn make_bars(e: &Entry, dest: &Path) -> anyhow::Result<()> {
    let (w, h) = e.dims()?;
    let src = format!("color=black:size={w}x{h}:rate={}", e.fps);
    let muxrate: &[&str] = if e.has("vbr") {
        &[]
    } else {
        &["-muxrate", BARS_MUXRATE]
    };
    run(Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", &src])
        .args(["-frames:v", &e.frames.to_string(), "-vf", &bars_filter(e)?])
        .args(encoder_args(e)?)
        .args(muxrate)
        .args(["-f", "mpegts"])
        .arg(tmp_path(dest)))
}

/// Mire : zones du manifeste égales à celles du générateur, et image 0 décodée par `ffmpeg` égale
/// aux zones, pixel par pixel (sans perte).
fn verify_bars(entry: &Entry, path: &Path) -> anyhow::Result<()> {
    if entry.zone != bars_zones(entry)? {
        bail!(
            "{} : zones du manifeste différentes de celles du générateur",
            entry.name
        );
    }
    let (width, height) = entry.dims()?;
    let fmt = pix_fmt(entry);
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", fmt, "-"])
        .output()
        .context("lancement de ffmpeg")?;
    if !out.status.success() {
        bail!("{} : décodage de l'image 0 en échec", entry.name);
    }
    let bytes = if fmt == "yuv420p" { 1 } else { 2 };
    let (cols, rows) = (width as usize, height as usize);
    let plane_offsets = [0, cols * rows, cols * rows * 5 / 4];
    let sample = |c: usize, x: usize, y: usize| -> Option<u32> {
        let (pw, sub) = if c == 0 { (cols, 1) } else { (cols / 2, 2) };
        let i = (plane_offsets[c] + (y / sub) * pw + x / sub) * bytes;
        let b = out.stdout.get(i..i + bytes)?;
        Some(if bytes == 1 {
            u32::from(b[0])
        } else {
            u32::from(u16::from_le_bytes([b[0], b[1]]))
        })
    };
    for z in &entry.zone {
        let [zx, zy, zw, zh] = z.rect.map(|v| v as usize);
        for y in zy..zy + zh {
            for x in zx..zx + zw {
                let want = match z.yuv_odd {
                    Some(odd) if (x + y) % 2 == 1 => odd,
                    _ => z.yuv,
                };
                for (c, &v) in want.iter().enumerate() {
                    let got = sample(c, x, y).context("image 0 trop courte")?;
                    if got != v {
                        bail!(
                            "{} : zone {} ({x}, {y}) composante {c} : {got} au lieu de {v}",
                            entry.name,
                            z.name
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

fn run(cmd: &mut Command) -> anyhow::Result<()> {
    let status = cmd
        .status()
        .with_context(|| format!("lancement de {}", cmd.get_program().display()))?;
    if !status.success() {
        bail!("échec de {} ({status})", cmd.get_program().display());
    }
    Ok(())
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".part");
    s.into()
}

/// Lignes encodées en plus de l'image affichée pour `crop_top` (rognées par le BSF).
const CROP_TOP_ROWS: u32 = 8;
/// Décalage des horodatages de `pts_wrap` (secondes). 2^33 / 90 kHz = 95 443,69 s ; le muxeur
/// `mpegts` ajoute 1,48 s au PTS initial (retard de mux et B), donc 95 438,52 s + 1,48 s fait franchir
/// 2^33 au PTS de l'image 93 (la valeur 95 440 s du plan le ferait dès l'image 56).
const PTS_WRAP_OFFSET: &str = "95438.52";

/// Encode la source de test `testsrc2` avec le numéro incrusté.
fn encode(e: &Entry, dest: &Path) -> anyhow::Result<()> {
    let (w, mut h) = e.dims()?;
    // `crop_top` : encodé 8 lignes plus haut, puis rogné en haut par le BSF `h264_metadata`.
    let crop_top = e.has("crop_top");
    if crop_top {
        h += CROP_TOP_ROWS;
    }
    let src = format!("testsrc2=size={w}x{h}:rate={}", e.fps);
    let filter = code_filter(w, h, e.code_modulo, pix_fmt(e));
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        &src,
        "-frames:v",
        &e.frames.to_string(),
        "-vf",
        &filter,
    ])
    .args(encoder_args(e)?);
    if crop_top {
        cmd.args([
            "-bsf:v",
            &format!("h264_metadata=crop_top={CROP_TOP_ROWS}:crop_bottom=0"),
        ]);
    }
    if e.has("pts_wrap") {
        cmd.args(["-output_ts_offset", PTS_WRAP_OFFSET]);
    }
    if e.has("cbr") {
        let rate = e
            .bitrate
            .as_deref()
            .context("CBR : débit `bitrate` attendu")?;
        let muxrate = e.muxrate.context("CBR : `muxrate` attendu")?;
        cmd.args(["-minrate", rate, "-maxrate", rate, "-bufsize", CBR_BUFSIZE])
            .args(["-muxrate", &muxrate.to_string()]);
    }
    run(cmd.args(["-f", "mpegts"]).arg(tmp_path(dest)))
}

/// Tampon VBV de `ts_cbr25` (une demi-seconde au débit de l'ES).
const CBR_BUFSIZE: &str = "12M";

/// Sortie brute de `ffprobe` (CSV sans nom de champ) : `entries` du 1er flux vidéo, options
/// `extra` en plus ; erreur si `ffprobe` échoue.
fn probe_raw(path: &Path, entries: &str, extra: &[&str]) -> anyhow::Result<String> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0"])
        .args(extra)
        .args(["-show_entries", entries, "-of", "csv=p=0"])
        .arg(path)
        .output()
        .context("lancement de ffprobe")?;
    if !out.status.success() {
        bail!(
            "ffprobe a échoué sur {} : {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Première ligne de sortie de `ffprobe` (il répète les flux dans la section des programmes).
fn probe(path: &Path, entries: &str, extra: &[&str]) -> anyhow::Result<String> {
    let text = probe_raw(path, entries, extra)?;
    Ok(
        // ffprobe ajoute un champ vide final pour certains flux (mpeg2video).
        text.lines()
            .next()
            .unwrap_or_default()
            .trim()
            .trim_end_matches(',')
            .to_owned(),
    )
}

/// Format de paquet d'un fichier dérivé par re-paquetage (`packet_204`, `packet_208`, `packet_tts`).
fn packet_format(e: &Entry) -> Option<PacketFormat> {
    [
        ("packet_204", PacketFormat::Rs204),
        ("packet_208", PacketFormat::Ts208),
        ("packet_tts", PacketFormat::Tts192),
    ]
    .into_iter()
    .find_map(|(feature, format)| e.has(feature).then_some(format))
}

/// Fichier re-paqueté : détecte le format (`FFmpeg` n'est pas juge ici) et vérifie que la taille est
/// un multiple de la période.
fn verify_repacketized(e: &Entry, f: PacketFormat, path: &Path) -> anyhow::Result<()> {
    let data = std::fs::read(path)?;
    let detected = ma_ts::detect_format(&data[..data.len().min(1 << 20)]);
    let ok = detected.is_some_and(|(d, off)| d == f && off == f.sync_offset())
        && data.len() % f.size() == 0;
    if !ok {
        bail!("{} : format {detected:?} au lieu de {f:?}", e.name);
    }
    Ok(())
}

/// PID de la PMT du programme 1 écrit par le muxer `mpegts` de `FFmpeg`.
const PMT_PID: u16 = 0x1000;
/// PID dédié au PCR de `ts_pcr_pid`.
const PCR_PID: u16 = 0x1FF;
/// PID des sections SCTE-35 de `ts_ref`.
const SCTE35_PID: u16 = 0x1F4;
/// Écart maximal (paquets) entre deux PCR seuls de `ts_pcr_pid` : 100 paquets = 25 ms à 6 Mb/s.
const MAX_STEP: usize = 100;
/// Débit de multiplexage de `ts_ref` (`-muxrate 6M`), en paquets de 188 octets par seconde.
const REF_PACKETS_PER_SECOND: usize = 6_000_000 / 8 / TS_PACKET;

/// Flux de `ts_ref` : (`stream_type`, PID, boucle de descripteurs encodée).
fn ref_streams() -> Vec<(u8, u16, Vec<u8>)> {
    use ma_ts::testutil::descriptor;
    vec![
        (0x24, 0x100, vec![]),
        (0x0F, 0x101, vec![]),
        // E-AC-3 : `enhanced_AC-3_descriptor` sans champ optionnel.
        (0x06, 0x102, descriptor(0x7A, &[0x00])),
        // Sous-titres DVB « fra » (type 0x10, pages de composition et auxiliaire 1).
        (0x06, 0x103, descriptor(0x59, b"fra\x10\x00\x01\x00\x01")),
        // SCTE-35 : `registration_descriptor` « CUEI ».
        (0x86, SCTE35_PID, descriptor(0x05, b"CUEI")),
    ]
}

/// PMT du programme 1 avec le `PCR_PID` donné et des flux supplémentaires.
fn ref_pmt(pcr_pid: u16, extra: &[(u8, u16, Vec<u8>)]) -> Vec<u8> {
    let mut streams = ref_streams();
    streams.extend(extra.iter().cloned());
    let borrowed: Vec<(u8, u16, &[u8])> = streams
        .iter()
        .map(|(t, p, d)| (*t, *p, d.as_slice()))
        .collect();
    ma_ts::testutil::pmt(1, 0, pcr_pid, &[], &borrowed)
}

/// Charge utile d'un paquet portant une section SCTE-35 `splice_null` (`pointer_field` 0).
fn splice_null_payload() -> Vec<u8> {
    // table_id 0xFC, section_length 17, protocol_version 0, pts_adjustment 0, cw_index 0,
    // tier 0xFFF, splice_command_length 0, splice_null (0), descriptor_loop_length 0, CRC-32.
    let mut s = vec![
        0xFC, 0x30, 0x11, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xF0, 0x00, 0x00, 0x00,
        0x00,
    ];
    s.extend(ma_ts::crc32_mpeg2(&s).to_be_bytes());
    let mut payload = vec![0];
    payload.extend(s);
    payload
}

/// `ts_ref` : PMT réécrite (même PID, mêmes positions de paquets : la nouvelle PMT remplace chaque
/// occurrence de l'ancienne, avec des paquets nuls voisins si elle est plus longue) puis une
/// section SCTE-35 `splice_null` par seconde à la place de paquets nuls.
fn finish_ref(raw: &[u8]) -> anyhow::Result<Vec<u8>> {
    let ts = ma_ts::testutil::replace_psi(raw, PMT_PID, &[ref_pmt(0x100, &[])])
        .map_err(anyhow::Error::msg)?;
    let payload = splice_null_payload();
    let packets = ts.len() / TS_PACKET;
    let targets: Vec<usize> = (200..packets).step_by(REF_PACKETS_PER_SECOND).collect();
    ma_ts::testutil::fill_nulls(&ts, &targets, |_, k| {
        ma_ts::testutil::packet(
            SCTE35_PID,
            true,
            u8::try_from(k % 16).unwrap_or(0),
            None,
            &payload,
        )
    })
    .map_err(anyhow::Error::msg)
}

/// Recette de `ts_ref` : `FFmpeg` (HEVC, AAC, E-AC-3, service) puis `finish_ref`.
fn make_ref(e: &Entry, dest: &Path) -> anyhow::Result<()> {
    let (w, h) = e.dims()?;
    let src = format!("testsrc2=size={w}x{h}:rate={}", e.fps);
    let filter = code_filter(w, h, e.code_modulo, "yuv420p10le");
    let part = tmp_path(dest);
    let raw = part.with_extension("raw");
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-y", "-f", "lavfi", "-i", &src])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
        .args(["-map", "0:v", "-map", "1:a", "-map", "1:a"])
        .args(["-frames:v", &e.frames.to_string(), "-vf", &filter])
        .args(encoder_args(e)?)
        // VBV serré : l'image I n'occupe pas le multiplex plus de ~25 ms d'affilée.
        .args(["-maxrate", "1M", "-bufsize", "100k"])
        .args([
            "-c:a:0", "aac", "-b:a:0", "128k", "-c:a:1", "eac3", "-b:a:1", "192k", "-ac", "2",
        ])
        .args([
            "-shortest",
            "-streamid",
            "0:256",
            "-streamid",
            "1:257",
            "-streamid",
            "2:258",
        ])
        .args(["-muxrate", "6M"])
        .args(["-metadata", "service_name=MA Référence"])
        .args(["-metadata", "service_provider=Media Analyzer"])
        .args(["-f", "mpegts"])
        .arg(&raw);
    run(&mut cmd)?;
    let ts = finish_ref(&std::fs::read(&raw)?)?;
    std::fs::remove_file(&raw)?;
    std::fs::write(part, ts)?;
    Ok(())
}

/// Filtres d'incrustation des trois vidéos de `mpts_3prog`, un par programme : la vidéo `k`
/// commence au numéro `code_offsets[k]` (vidéos distinctes).
fn mpts_filters(e: &Entry) -> anyhow::Result<Vec<String>> {
    let (w, h) = e.dims()?;
    Ok((0..3)
        .map(|k| {
            let first = e.code_offsets.get(k).copied().unwrap_or(0);
            code_filter_from(w, h, e.code_modulo, "yuv420p", first)
        })
        .collect())
}

/// Recette de `mpts_3prog` : trois vidéos H.264, un programme chacun, numéros décalés par
/// programme (`code_offsets`).
fn make_mpts(e: &Entry, dest: &Path) -> anyhow::Result<()> {
    let (w, h) = e.dims()?;
    let src = format!("testsrc2=size={w}x{h}:rate={}", e.fps);
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-y"]);
    for _ in 0..3 {
        cmd.args(["-f", "lavfi", "-i", &src]);
    }
    cmd.args(["-map", "0:v", "-map", "1:v", "-map", "2:v"])
        .args(["-frames:v", &e.frames.to_string()]);
    for (k, filter) in mpts_filters(e)?.iter().enumerate() {
        cmd.args([format!("-filter:v:{k}").as_str(), filter]);
    }
    cmd.args(encoder_args(e)?);
    for k in 0..3 {
        cmd.args([
            "-program",
            &format!("title=P{}:program_num={}:st={k}", k + 1, k + 1),
        ]);
    }
    run(cmd.args(["-f", "mpegts"]).arg(tmp_path(dest)))
}

/// PID des sous-titres DVB de `ts_tracks`.
const TRACKS_SUBTITLES: u16 = 0x104;
/// PID du Teletext de `ts_tracks`.
const TRACKS_TELETEXT: u16 = 0x105;
/// PID des sections privées de `ts_tracks`.
const TRACKS_PRIVATE: u16 = 0x106;
/// Débit de multiplexage de `ts_tracks` (`-muxrate 4M`), en paquets par seconde.
const TRACKS_PACKETS_PER_SECOND: usize = 4_000_000 / 8 / TS_PACKET;
/// Images de présentation qui portent un PES de sous-titres DVB.
const SUBTITLE_FRAMES: [usize; 4] = [10, 35, 60, 85];
/// Image du PES Teletext horodaté et image où se place le PES Teletext sans PTS.
const TELETEXT_FRAME: usize = 50;
const TELETEXT_NO_PTS_FRAME: usize = 70;
/// Durée d'une section privée : au bout de 2 s.
const PRIVATE_SECTION_SECOND: usize = 2;

/// PMT de `ts_tracks` : H.264, MPEG-1 L2, AC-3, AAC LATM, sous-titres DVB, Teletext, SCTE-35, section privée.
fn tracks_pmt() -> Vec<u8> {
    use ma_ts::testutil::descriptor;
    let streams: Vec<(u8, u16, Vec<u8>)> = vec![
        (0x1B, 0x100, vec![]),
        (0x03, 0x101, vec![]),
        (0x81, 0x102, vec![]),
        (0x11, 0x103, vec![]),
        // `subtitling_descriptor` « fra », type 0x10, pages de composition et auxiliaire 1.
        (
            0x06,
            TRACKS_SUBTITLES,
            descriptor(0x59, b"fra\x10\x00\x01\x00\x01"),
        ),
        // `teletext_descriptor` « fra », type 2 (sous-titres), magazine 1, page 00.
        (0x06, TRACKS_TELETEXT, descriptor(0x56, b"fra\x11\x00")),
        (0x86, SCTE35_PID, descriptor(0x05, b"CUEI")),
        (0x05, TRACKS_PRIVATE, vec![]),
    ];
    let borrowed: Vec<(u8, u16, &[u8])> = streams
        .iter()
        .map(|(t, p, d)| (*t, *p, d.as_slice()))
        .collect();
    ma_ts::testutil::pmt(1, 0, 0x100, &[], &borrowed)
}

/// PES de sous-titres DVB : un seul segment `end_of_display_set` (page 1).
fn subtitle_pes(pts: u64) -> Vec<u8> {
    let payload = [
        0x20, 0x00, // data_identifier, subtitle_stream_id
        0x0F, 0x80, 0x00, 0x01, 0x00, 0x00, // segment end_of_display_set, page 1, longueur 0
        0xFF, // end_of_PES_data_field_marker
    ];
    ma_ts::testutil::pes_bytes_with_id(0xBD, Some(pts), None, &payload, 0)
}

/// PES Teletext (EN 300 472) : en-tête de 45 octets, `data_identifier` 0x10, une unité de données.
fn teletext_pes(pts: Option<u64>) -> Vec<u8> {
    let mut payload = vec![0x10, 0x03, 0x2C, 0xE7, 0xE4, 0x02, 0x02];
    payload.resize(1 + 46, 0x20);
    let stuffing = 36 - if pts.is_some() { 5 } else { 0 };
    ma_ts::testutil::pes_bytes_with_id(0xBD, pts, None, &payload, stuffing)
}

/// Charge utile du paquet portant la section privée : `pointer_field`, `table_id` 0x80, sans
/// `section_syntax_indicator`, corps « MA\0\1 ».
fn private_section_payload() -> Vec<u8> {
    vec![0, 0x80, 0x30, 0x04, b'M', b'A', 0, 1]
}

/// Début de PES des paquets de la vidéo : (indice de paquet, PTS brut), triés par instant de
/// présentation (franchissement de 2^33 pris en compte).
fn video_pes_by_presentation(ts: &[u8]) -> Vec<(usize, u64)> {
    const WRAP: u64 = 1 << 33;
    let mut v: Vec<(usize, u64)> = ts
        .as_chunks::<TS_PACKET>()
        .0
        .iter()
        .enumerate()
        .filter_map(|(i, raw)| {
            let p = ma_ts::parse_packet(raw).ok()?;
            if p.header.pid != VIDEO_PID || !p.header.pusi {
                return None;
            }
            Some((i, ma_ts::parse_pes_header(p.payload).ok()?.pts?))
        })
        .collect();
    let wrapped = v.iter().any(|x| x.1 >= WRAP / 2) && v.iter().any(|x| x.1 < WRAP / 2);
    v.sort_by_key(|x| {
        if wrapped && x.1 < WRAP / 2 {
            x.1 + WRAP
        } else {
            x.1
        }
    });
    v
}

/// `ts_tracks` : PMT à huit flux, puis PES de sous-titres, PES Teletext, sections SCTE-35 et
/// section privée à la place de paquets nuls.
fn finish_tracks(raw: &[u8]) -> anyhow::Result<Vec<u8>> {
    use ma_ts::testutil::{fill_nulls, packet, pes_packets};
    let ts =
        ma_ts::testutil::replace_psi(raw, PMT_PID, &[tracks_pmt()]).map_err(anyhow::Error::msg)?;
    let pes = video_pes_by_presentation(&ts);
    let at = |frame: usize| -> anyhow::Result<(usize, u64)> {
        pes.get(frame)
            .copied()
            .with_context(|| format!("ts_tracks : pas d'image de présentation {frame}"))
    };
    let first_packet = |bytes: &[u8], pid: u16, cc: usize| {
        let mut p = pes_packets(pid, u8::try_from(cc % 16).unwrap_or(0), bytes, 184);
        p.truncate(1);
        p[0]
    };
    // Sections SCTE-35.
    let payload = splice_null_payload();
    let packets = ts.len() / TS_PACKET;
    let targets: Vec<usize> = (200..packets).step_by(TRACKS_PACKETS_PER_SECOND).collect();
    let ts = fill_nulls(&ts, &targets, |_, k| {
        packet(
            SCTE35_PID,
            true,
            u8::try_from(k % 16).unwrap_or(0),
            None,
            &payload,
        )
    })
    .map_err(anyhow::Error::msg)?;
    // Sous-titres DVB.
    let marks = SUBTITLE_FRAMES
        .iter()
        .map(|&f| at(f))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let targets: Vec<usize> = marks.iter().map(|m| m.0).collect();
    let ts = fill_nulls(&ts, &targets, |_, k| {
        first_packet(&subtitle_pes(marks[k].1), TRACKS_SUBTITLES, k)
    })
    .map_err(anyhow::Error::msg)?;
    // Teletext : un PES horodaté (image 50), un sans PTS (image 70).
    let (i50, pts50) = at(TELETEXT_FRAME)?;
    let (i70, _) = at(TELETEXT_NO_PTS_FRAME)?;
    let ts = fill_nulls(&ts, &[i50, i70], |_, k| {
        let pts = (k == 0).then_some(pts50);
        first_packet(&teletext_pes(pts), TRACKS_TELETEXT, k)
    })
    .map_err(anyhow::Error::msg)?;
    // Section privée vers 2 s.
    let section = private_section_payload();
    fill_nulls(
        &ts,
        &[PRIVATE_SECTION_SECOND * TRACKS_PACKETS_PER_SECOND],
        |_, _| packet(TRACKS_PRIVATE, true, 0, None, &section),
    )
    .map_err(anyhow::Error::msg)
}

/// Recette de `ts_tracks` et `ts_tracks_wrap` : `FFmpeg` (H.264, MP2, AC-3, AAC LATM) puis `finish_tracks`.
fn make_tracks(e: &Entry, dest: &Path) -> anyhow::Result<()> {
    let (w, h) = e.dims()?;
    let src = format!("testsrc2=size={w}x{h}:rate={}", e.fps);
    let filter = code_filter(w, h, e.code_modulo, "yuv420p");
    let part = tmp_path(dest);
    let raw = part.with_extension("raw");
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-y", "-f", "lavfi", "-i", &src])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
        .args(["-map", "0:v", "-map", "1:a", "-map", "1:a", "-map", "1:a"])
        .args(["-frames:v", &e.frames.to_string(), "-vf", &filter])
        .args(encoder_args(e)?)
        .args(["-c:a:0", "mp2", "-b:a:0", "128k"])
        .args(["-c:a:1", "ac3", "-b:a:1", "192k"])
        .args(["-c:a:2", "aac", "-b:a:2", "96k"])
        .args(["-ar", "48000", "-ac", "2", "-shortest"])
        .args(["-streamid", "0:256", "-streamid", "1:257"])
        .args(["-streamid", "2:258", "-streamid", "3:259"])
        .args(["-muxrate", "4M", "-mpegts_flags", "+latm"])
        .args(["-metadata", "service_name=MA Pistes"])
        .args(["-metadata", "service_provider=Media Analyzer"]);
    if e.has("pts_wrap") {
        cmd.args(["-output_ts_offset", PTS_WRAP_OFFSET]);
    }
    run(cmd.args(["-f", "mpegts"]).arg(&raw))?;
    let ts = finish_tracks(&std::fs::read(&raw)?)?;
    std::fs::remove_file(&raw)?;
    std::fs::write(part, ts)?;
    Ok(())
}

/// PID de la 2e vidéo de `ts_two_videos`.
const TWO_VIDEOS_SECOND: u16 = 0x110;
/// Durée de `ts_two_videos`, en secondes.
const TWO_VIDEOS_SECONDS: u32 = 20;
/// Décalage des PTS et DTS de 0x110 sur ceux de 0x100 (1,5 s), en ticks : réécrit sur les PES, les
/// deux vidéos étant multiplexées en même temps (un `-itsoffset` retarderait aussi l'arrivée des
/// premiers PES de 0x110, d'où un 2.5 vrai au départ).
const TWO_VIDEOS_OFFSET: u64 = 135_000;
/// Rupture de PTS propre à 0x110 : à la première image IDR dont le DTS passe 10 s après le premier
/// PTS de 0x100 ; le PTS recule de 10 s.
const TWO_VIDEOS_BREAK_AFTER: i64 = 900_000;
const TWO_VIDEOS_BREAK_BACK: u64 = 900_000;

/// L'AU contient une tranche IDR (NAL de type 5).
fn is_idr_au(payload: &[u8]) -> bool {
    payload
        .windows(4)
        .any(|w| w[..3] == [0, 0, 1] && w[3] & 0x1F == 5)
}

/// Premier PTS du PID dans `ts` (PES vus dans l'ordre du fichier, au plus petit PTS).
fn first_pts(ts: &[u8], pid: u16) -> Option<u64> {
    ts.as_chunks::<TS_PACKET>()
        .0
        .iter()
        .filter_map(|raw| {
            let p = ma_ts::parse_packet(raw).ok()?;
            if p.header.pid != pid || !p.header.pusi {
                return None;
            }
            ma_ts::parse_pes_header(p.payload).ok()?.pts
        })
        .min()
}

/// Recette de `ts_two_videos` : `FFmpeg` multiplexe une vidéo H.264 à 25 i/s (0x100), une à 50 i/s
/// aux PTS décalés de 1,5 s (0x110) et de l'audio MPEG-1 Layer II (0x101), puis les PTS et DTS
/// de 0x110 sont réécrits sur les PES : à partir de la première image IDR dont le DTS dépasse de
/// 10 s le premier PTS de 0x100, ils reculent de 10 s, sans `discontinuity_indicator`.
fn make_two_videos(e: &Entry, dest: &Path) -> anyhow::Result<()> {
    let two = e
        .two_videos
        .as_ref()
        .context("`[file.two_videos]` attendu")?;
    let (width, height) = e.dims()?;
    let filter = code_filter(width, height, e.code_modulo, "yuv420p");
    let part = tmp_path(dest);
    let raw = part.with_extension("raw");
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-y"])
        .args([
            "-f",
            "lavfi",
            "-i",
            &format!("testsrc2=size={width}x{height}:rate={}", e.fps),
        ])
        .args([
            "-f",
            "lavfi",
            "-i",
            &format!("testsrc2=size={width}x{height}:rate={}", two.second_fps),
        ])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
        .args(["-map", "0:v", "-map", "1:v", "-map", "2:a"])
        .args(["-filter:v:0", &filter, "-filter:v:1", &filter])
        .args(encoder_args(e)?)
        .args(["-c:a", "mp2", "-b:a", "128k", "-ar", "48000", "-ac", "2"])
        .args(["-t", &TWO_VIDEOS_SECONDS.to_string()])
        .args([
            "-streamid",
            "0:256",
            "-streamid",
            "1:272",
            "-streamid",
            "2:257",
        ])
        // Sans `-program` : FFmpeg place le PCR sur la 1re vidéo (0x100). Débit au-dessus des deux
        // vidéos (4M chacune) et de l'audio, sans quoi le multiplex étire la durée.
        .args(["-muxrate", "12M"]);
    run(cmd.args(["-f", "mpegts"]).arg(&raw))?;
    let ts = std::fs::read(&raw)?;
    std::fs::remove_file(&raw)?;
    let p0 = i64::try_from(first_pts(&ts, VIDEO_PID).context("0x100 sans PTS")?)?;
    let threshold = p0 + TWO_VIDEOS_BREAK_AFTER;
    let ts = ma_ts::testutil::rewrite_video_pes(&ts, TWO_VIDEOS_SECOND, |pes| {
        let mut broken = false;
        pes.into_iter()
            .map(|mut p| {
                let at = i64::try_from(p.dts.or(p.pts).unwrap_or(0)).unwrap_or(0);
                broken = broken || (at >= threshold && is_idr_au(&p.payload));
                let shift = |ticks: u64| {
                    let ticks = ticks + TWO_VIDEOS_OFFSET;
                    if broken {
                        ticks - TWO_VIDEOS_BREAK_BACK
                    } else {
                        ticks
                    }
                };
                p.pts = p.pts.map(shift);
                p.dts = p.dts.map(shift);
                p
            })
            .collect()
    });
    std::fs::write(part, ts)?;
    Ok(())
}

/// PTS (ticks de 90 kHz, dans l'ordre du fichier) des paquets de chaque flux, d'après `ffprobe`,
/// par PID, avec la cadence annoncée (« 25/1 ») des flux vidéo.
fn two_videos_probe(path: &Path) -> anyhow::Result<BTreeMap<u16, (String, Vec<i64>)>> {
    let ffprobe = |entries: &str| -> anyhow::Result<String> {
        let out = Command::new("ffprobe")
            .args(["-v", "error", "-show_entries", entries, "-of", "csv=p=0"])
            .arg(path)
            .output()
            .context("lancement de ffprobe")?;
        if !out.status.success() {
            bail!("ffprobe a échoué sur {}", path.display());
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    // Flux : « index,codec_name,id,r_frame_rate » ; paquets : « stream_index,pts ».
    let mut by_index: BTreeMap<u32, u16> = BTreeMap::new();
    let mut out: BTreeMap<u16, (String, Vec<i64>)> = BTreeMap::new();
    for line in ffprobe("stream=index,codec_name,id,r_frame_rate")?
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let f: Vec<&str> = line.trim().split(',').collect();
        let [index, _, id, rate, ..] = f[..] else {
            bail!("ligne de flux inattendue : {line:?}");
        };
        let pid = u16::from_str_radix(id.trim_start_matches("0x"), 16)?;
        by_index.insert(index.parse()?, pid);
        out.insert(pid, (rate.to_owned(), Vec::new()));
    }
    for line in ffprobe("packet=stream_index,pts")?.lines() {
        let Some((index, pts)) = line.trim().trim_end_matches(',').split_once(',') else {
            continue;
        };
        if let (Some(pid), Ok(pts)) = (by_index.get(&index.parse()?), pts.parse::<i64>())
            && let Some(entry) = out.get_mut(pid)
        {
            entry.1.push(pts);
        }
    }
    Ok(out)
}

/// `ts_two_videos` : un programme à deux vidéos H.264 (25 et 50 i/s), 0x110 décalée de 1,5 s au
/// départ, un recul de PTS sur 0x110 seulement (ni 0x100 ni l'audio), aux valeurs du manifeste.
fn verify_two_videos(e: &Entry, path: &Path) -> anyhow::Result<()> {
    let two = e
        .two_videos
        .as_ref()
        .context("`[file.two_videos]` attendu")?;
    let name = &e.name;
    // Un seul programme, qui porte les deux vidéos et l'audio (structure relue par le projet).
    let (src, format, start) = ma_ts::probe(path)?;
    let mut sink = ma_core::VecSink::default();
    let mut scanner = ma_ts::PacketScanner::new(&src, format, start, None);
    let mut builder = ma_ts::StructureBuilder::new(format);
    while let Some(p) = scanner.next(&mut sink)? {
        builder.push(&p, &mut sink);
    }
    let programs: Vec<Vec<u16>> = builder
        .structure()
        .programs
        .iter()
        .map(|p| {
            let mut pids: Vec<u16> = p.streams.iter().map(|s| s.pid).collect();
            pids.sort_unstable();
            pids
        })
        .collect();
    if programs != [vec![0x100, 0x101, TWO_VIDEOS_SECOND]] {
        bail!("{name} : un programme à 0x100, 0x101 et 0x110 attendu, lu {programs:?}");
    }
    let probed = two_videos_probe(path)?;
    let get = |pid: u16| {
        probed
            .get(&pid)
            .with_context(|| format!("{name} : 0x{pid:x} absent"))
    };
    let (rate1, pts1) = get(VIDEO_PID)?;
    let (rate2, pts2) = get(TWO_VIDEOS_SECOND)?;
    let (_, audio) = get(0x101)?;
    // Cadences et nombres d'images.
    for (got, want) in [(rate1.clone(), e.fps), (rate2.clone(), two.second_fps)] {
        if got != format!("{want}/1") {
            bail!("{name} : cadence {got} au lieu de {want}/1");
        }
    }
    if pts1.len() != e.frames as usize || pts2.len() != two.second_frames as usize {
        bail!(
            "{name} : {} et {} images au lieu de {} et {}",
            pts1.len(),
            pts2.len(),
            e.frames,
            two.second_frames
        );
    }
    // Décalage au départ : 1ers PTS (le plus petit de chaque flux avant la rupture, les B suivent
    // l'I en décodage).
    let first = |v: &[i64]| {
        v.iter()
            .copied()
            .take(two.break_decode_idx as usize)
            .min()
            .unwrap_or(0)
    };
    if (first(pts1), first(pts2)) != (two.first_pts, two.second_first_pts)
        || two.second_first_pts - two.first_pts != two.offset_ticks
    {
        bail!(
            "{name} : 1ers PTS {} et {} au lieu de {} et {} (décalage {})",
            first(pts1),
            first(pts2),
            two.first_pts,
            two.second_first_pts,
            two.offset_ticks
        );
    }
    // Recul de PTS : un seul sur 0x110 (d'au moins 5 s, les B ne reculent que d'une image ; le PTS recule de 10 s à 0,1 s près,
    // l'image qui précède l'IDR étant une B), aucun
    // sur 0x100 ni sur l'audio.
    let backs = |v: &[i64]| -> Vec<(usize, i64, i64)> {
        v.windows(2)
            .enumerate()
            .filter(|(_, w)| w[1] < w[0] - 450_000)
            .map(|(k, w)| (k + 1, w[0], w[1]))
            .collect()
    };
    let want = [(
        two.break_decode_idx as usize,
        two.break_pts_before,
        two.break_pts_after,
    )];
    if backs(pts2) != want
        || (two.break_pts_before - two.break_pts_after - two.break_back_ticks).abs() > 9_000
    {
        bail!(
            "{name} : reculs de PTS de 0x110 {:?} au lieu de {want:?}",
            backs(pts2)
        );
    }
    for (pid, v) in [(VIDEO_PID, pts1), (0x101, audio)] {
        if !backs(v).is_empty() {
            bail!("{name} : 0x{pid:x} recule : {:?}", backs(v));
        }
    }
    // L'IDR de rupture : son rang de décodage est un multiple du GOP.
    if two.break_decode_idx % e.gop != 0 {
        bail!("{name} : la rupture n'est pas sur une image IDR");
    }
    Ok(())
}

/// Entrées `ffmpeg` d'un MPTS à `programs` programmes : une vidéo par programme puis une source
/// sinusoïdale partagée par tous les flux audio. Renvoie l'indice de l'entrée audio.
fn mpts_inputs(cmd: &mut Command, e: &Entry, programs: usize) -> anyhow::Result<usize> {
    let (w, h) = e.dims()?;
    let src = format!("testsrc2=size={w}x{h}:rate={}", e.fps);
    for _ in 0..programs {
        cmd.args(["-f", "lavfi", "-i", &src]);
    }
    cmd.args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"]);
    Ok(programs)
}

/// Recette de `mpts_tracks` : trois programmes « P1 » à « P3 », H.264 + MPEG-1 Layer II.
fn make_mpts_tracks(e: &Entry, dest: &Path) -> anyhow::Result<()> {
    let (w, h) = e.dims()?;
    let filter = code_filter(w, h, e.code_modulo, "yuv420p");
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-y"]);
    let audio = mpts_inputs(&mut cmd, e, 3)?;
    for k in 0..3 {
        cmd.args(["-map", &format!("{k}:v"), "-map", &format!("{audio}:a")]);
    }
    cmd.args(["-frames:v", &e.frames.to_string(), "-vf", &filter])
        .args(encoder_args(e)?)
        .args([
            "-c:a",
            "mp2",
            "-b:a",
            "128k",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-shortest",
        ]);
    for k in 0..3 {
        cmd.args([
            "-program",
            &format!(
                "title=P{}:program_num={}:st={}:st={}",
                k + 1,
                k + 1,
                2 * k,
                2 * k + 1
            ),
        ]);
    }
    run(cmd.args(["-f", "mpegts"]).arg(tmp_path(dest)))
}

/// Recette de `mpts_long` : six programmes « L1 » à « L6 », H.264 + MPEG-1 Layer II + AC-3.
fn make_long(e: &Entry, dest: &Path) -> anyhow::Result<()> {
    const PROGRAMS: usize = 6;
    let (w, h) = e.dims()?;
    let filter = code_filter(w, h, e.code_modulo, "yuv420p");
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-y"]);
    let audio = mpts_inputs(&mut cmd, e, PROGRAMS)?;
    for k in 0..PROGRAMS {
        cmd.args([
            "-map",
            &format!("{k}:v"),
            "-map",
            &format!("{audio}:a"),
            "-map",
            &format!("{audio}:a"),
        ]);
    }
    cmd.args(["-frames:v", &e.frames.to_string(), "-vf", &filter])
        .args(encoder_args(e)?);
    for k in 0..PROGRAMS {
        cmd.args([
            &format!("-c:a:{}", 2 * k),
            "mp2",
            &format!("-b:a:{}", 2 * k),
            "128k",
            &format!("-c:a:{}", 2 * k + 1),
            "ac3",
            &format!("-b:a:{}", 2 * k + 1),
            "192k",
        ]);
    }
    cmd.args(["-ar", "48000", "-ac", "2", "-shortest"]);
    for k in 0..PROGRAMS {
        cmd.args([
            "-program",
            &format!(
                "title=L{}:program_num={}:st={}:st={}:st={}",
                k + 1,
                k + 1,
                3 * k,
                3 * k + 1,
                3 * k + 2
            ),
        ]);
    }
    run(cmd.args(["-f", "mpegts"]).arg(tmp_path(dest)))
}

/// MJD du 13/11/2026 (EN 300 468, annexe C), date des tables de temps de `ts_tr`.
const TR_MJD: u16 = 61_357;
/// Identifiants de `ts_tr` : flux de transport, réseau d'origine (ceux de la SDT de `FFmpeg`),
/// bouquet.
const TR_TS_ID: u16 = 0x0001;
const TR_ONID: u16 = 0xFF01;
const TR_BOUQUET: u16 = 0x0001;
/// PID des tables SI ajoutées à `ts_tr` (EN 300 468 §5.1.3).
const CAT_PID: u16 = 0x0001;
const NIT_PID: u16 = 0x0010;
const SDT_BAT_PID: u16 = 0x0011;
const EIT_PID: u16 = 0x0012;
const TDT_TOT_PID: u16 = 0x0014;

/// Première TDT/TOT de `ts_tr` : la TDT tombe au paquet 1 001 et la TOT au paquet 1 002, où
/// `tr_sync` perd la synchro. Les créneaux 998 à 1 009 de la sortie de `FFmpeg` sont tous nuls :
/// sans ce placement, la perte ne coûterait aucun paquet, et la règle « un 1.4 au premier paquet
/// d'un PID après une perte de synchro renvoie au 1.1 » n'aurait aucun cas dans le corpus.
const TDT_TOT_FIRST: f64 = 0.3765;

/// Octet BCD de `v` (< 100).
fn bcd(v: u32) -> u8 {
    u8::try_from(((v / 10) << 4) | (v % 10)).unwrap_or(0)
}

/// Heure UTC (MJD + hh:mm:ss BCD) `seconds` après le 13/11/2026 à 12:00:00.
fn utc(seconds: u32) -> [u8; 5] {
    let [hi, lo] = TR_MJD.to_be_bytes();
    let t = 12 * 3600 + seconds;
    [hi, lo, bcd(t / 3600 % 24), bcd(t / 60 % 60), bcd(t % 60)]
}

/// Boucle de longueur sur 12 bits (4 bits réservés à 1) suivie de son contenu.
fn loop12(content: &[u8]) -> Vec<u8> {
    let len = u16::try_from(content.len()).unwrap_or(0) & 0x0FFF;
    let mut v = (0xF000 | len).to_be_bytes().to_vec();
    v.extend_from_slice(content);
    v
}

/// Boucle des flux de transport de la NIT et de la BAT : `ts_tr`, ses deux services
/// (`service_list_descriptor`, type 0x01).
fn ts_loop() -> Vec<u8> {
    use ma_ts::testutil::descriptor;
    let services = descriptor(0x41, &[0x00, 0x01, 0x01, 0x00, 0x02, 0x01]);
    let mut entry = [TR_TS_ID.to_be_bytes(), TR_ONID.to_be_bytes()].concat();
    entry.extend(loop12(&services));
    loop12(&entry)
}

/// Section longue de table DVB (EN 300 468 §5.2) : le bit qui suit `section_syntax_indicator`
/// est `reserved_future_use` (1), et non le 0 des tables MPEG ; CRC recalculé.
fn dvb_si(mut s: Vec<u8>) -> Vec<u8> {
    s[1] |= 0x40;
    let n = s.len();
    let crc = ma_ts::crc32_mpeg2(&s[..n - 4]);
    s[n - 4..].copy_from_slice(&crc.to_be_bytes());
    s
}

/// CAT vide (`table_id` 0x01).
fn cat_section() -> Vec<u8> {
    ma_ts::testutil::section(0x01, 0xFFFF, 0, &[])
}

/// NIT du réseau courant (0x40) : `network_name_descriptor` « MA Réseau », boucle des flux.
fn nit_section() -> Vec<u8> {
    let mut body = loop12(&ma_ts::testutil::descriptor(0x40, b"MA Reseau"));
    body.extend(ts_loop());
    dvb_si(ma_ts::testutil::section(0x40, TR_ONID, 0, &body))
}

/// BAT (0x4A) : `bouquet_name_descriptor` « MA Bouquet », boucle des flux.
fn bat_section() -> Vec<u8> {
    let mut body = loop12(&ma_ts::testutil::descriptor(0x47, b"MA Bouquet"));
    body.extend(ts_loop());
    dvb_si(ma_ts::testutil::section(0x4A, TR_BOUQUET, 0, &body))
}

/// EIT présent/suivant du flux courant (0x4E) pour le service 1 : sections 0 (en cours) et 1
/// (suivant), un événement de 20 min chacune avec un `short_event_descriptor`.
fn eit_pf_sections() -> Vec<Vec<u8>> {
    (0u8..2)
        .map(|number| {
            let mut body = [TR_TS_ID.to_be_bytes(), TR_ONID.to_be_bytes()].concat();
            body.extend([0x01, 0x4E]); // segment_last_section_number, last_table_id
            body.extend(u16::from(number + 1).to_be_bytes()); // event_id
            body.extend(utc(u32::from(number) * 1200));
            body.extend([0x00, 0x20, 0x00]); // durée 00:20:00
            let name: &[u8] = if number == 0 { b"Mire" } else { b"Suite" };
            let mut short = b"fra".to_vec();
            short.push(u8::try_from(name.len()).unwrap_or(0));
            short.extend_from_slice(name);
            short.push(0); // texte vide
            let desc = ma_ts::testutil::descriptor(0x4D, &short);
            // running_status : 4 (en cours) ou 1 (pas encore), free_CA_mode 0.
            let running: u16 = if number == 0 { 4 } else { 1 };
            let len = u16::try_from(desc.len()).unwrap_or(0);
            body.extend((running << 13 | len).to_be_bytes());
            body.extend(desc);
            dvb_si(ma_ts::testutil::section_numbered(
                0x4E,
                1,
                0,
                (number, 1),
                &body,
            ))
        })
        .collect()
}

/// Section courte (`section_syntax_indicator` = 0) : `table_id`, longueur, corps.
fn short_section(table_id: u8, body: &[u8]) -> Vec<u8> {
    let len = u16::try_from(body.len()).unwrap_or(0) & 0x0FFF;
    let mut s = vec![table_id];
    s.extend((0x7000 | len).to_be_bytes());
    s.extend_from_slice(body);
    s
}

/// TDT (0x70) : heure UTC, sans CRC.
fn tdt_section(seconds: u32) -> Vec<u8> {
    short_section(0x70, &utc(seconds))
}

/// TOT (0x73) : heure UTC, boucle de descripteurs vide, CRC-32.
fn tot_section(seconds: u32) -> Vec<u8> {
    let mut body = utc(seconds).to_vec();
    body.extend(loop12(&[]));
    body.extend([0; 4]);
    let mut s = short_section(0x73, &body);
    let n = s.len();
    let crc = ma_ts::crc32_mpeg2(&s[..n - 4]);
    s[n - 4..].copy_from_slice(&crc.to_be_bytes());
    s
}

/// Paquet à PUSI portant `sections` à la suite (`pointer_field` 0, bourrage 0xFF).
fn sections_packet(pid: u16, cc: u8, sections: &[Vec<u8>]) -> [u8; TS_PACKET] {
    let mut payload = vec![0u8];
    for s in sections {
        payload.extend_from_slice(s);
    }
    ma_ts::testutil::packet(pid, true, cc, None, &payload)
}

/// Paquets SI de `ts_tr` à placer dans des paquets nuls : (paquet visé, paquet), par PID dans
/// l'ordre des positions. CAT toutes les 0,5 s (à partir de 0,05 s), NIT toutes les 1 s (0,15 s),
/// BAT toutes les 2 s (0,25 s), EIT p/f toutes les 1 s (0,35 s), TDT puis TOT toutes les 5 s
/// (0,3765 s, `TDT_TOT_FIRST`). Les instants de la TDT et de la TOT suivent leur position.
fn tr_base_si_packets(packets: usize, muxrate: u64) -> Vec<(usize, [u8; TS_PACKET])> {
    let schedule = |first: f64, period: f64| {
        (0..)
            .map(move |k| first + period * f64::from(k))
            .map(move |t| (t, inject::start_packet(t, muxrate)))
            .take_while(move |&(_, p)| p < packets)
    };
    let mut out = Vec::new();
    let mut add = |pid: u16, first: f64, period: f64, make: &dyn Fn(f64) -> Vec<Vec<u8>>| {
        let mut cc = 0u8;
        for (t, at) in schedule(first, period) {
            for s in make(t) {
                out.push((at, sections_packet(pid, cc, &[s])));
                cc = (cc + 1) & 0x0F;
            }
        }
    };
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "instants de 0 à 20 s"
    )]
    let secs = |t: f64| t as u32;
    add(CAT_PID, 0.05, 0.5, &|_| vec![cat_section()]);
    add(NIT_PID, 0.15, 1.0, &|_| vec![nit_section()]);
    add(SDT_BAT_PID, 0.25, 2.0, &|_| vec![bat_section()]);
    add(TDT_TOT_PID, TDT_TOT_FIRST, 5.0, &|t| {
        vec![tdt_section(secs(t)), tot_section(secs(t))]
    });
    // EIT p/f : les deux sections dans un même paquet.
    for (k, (_, at)) in schedule(0.35, 1.0).enumerate() {
        let cc = u8::try_from(k % 16).unwrap_or(0);
        out.push((at, sections_packet(EIT_PID, cc, &eit_pf_sections())));
    }
    out
}

/// Renumérote les compteurs de `pid` (paquets tous à charge utile) dans l'ordre du fichier.
fn renumber(ts: &mut [u8], pid: u16) {
    let mut cc = 0u8;
    for p in ts.as_chunks_mut::<TS_PACKET>().0 {
        if p[0] == 0x47 && pid_of(p) == pid {
            p[3] = p[3] & 0xF0 | cc;
            cc = (cc + 1) & 0x0F;
        }
    }
}

/// `ts_tr` : tables SI ajoutées dans des paquets nuls (positions et nombre de paquets
/// conservés), compteurs de 0x0011 (SDT de `FFmpeg` et BAT) renumérotés.
fn finish_tr(raw: &[u8], muxrate: u64) -> anyhow::Result<Vec<u8>> {
    let si = tr_base_si_packets(raw.len() / TS_PACKET, muxrate);
    let mut ts = raw.to_vec();
    for pid in [CAT_PID, NIT_PID, SDT_BAT_PID, EIT_PID, TDT_TOT_PID] {
        let list: Vec<&(usize, [u8; TS_PACKET])> =
            si.iter().filter(|(_, p)| pid_of(p) == pid).collect();
        let targets: Vec<usize> = list.iter().map(|x| x.0).collect();
        ts = ma_ts::testutil::fill_nulls(&ts, &targets, |_, k| list[k].1)
            .map_err(anyhow::Error::msg)?;
    }
    renumber(&mut ts, SDT_BAT_PID);
    Ok(ts)
}

/// Recette de `ts_tr` : deux programmes (« TR1 » H.264 + MPEG-1 L2 sur 0x100/0x101, PCR 0x100 ;
/// « TR2 » MPEG-1 L2 sur 0x201, PCR 0x201), CBR, puis `finish_tr`. `-pes_payload_size 0` : un PES
/// par trame audio de 24 ms.
fn make_tr_base(e: &Entry, dest: &Path) -> anyhow::Result<()> {
    let (w, h) = e.dims()?;
    let muxrate = e.muxrate.context("ts_tr : `muxrate` attendu")?;
    let src = format!("testsrc2=size={w}x{h}:rate={}", e.fps);
    let filter = code_filter(w, h, e.code_modulo, "yuv420p");
    let part = tmp_path(dest);
    let raw = part.with_extension("raw");
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-y", "-f", "lavfi", "-i", &src])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
        .args(["-map", "0:v", "-map", "1:a", "-map", "1:a"])
        .args(["-frames:v", &e.frames.to_string(), "-vf", &filter])
        .args(encoder_args(e)?)
        .args(["-c:a", "mp2", "-b:a", "128k", "-ar", "48000", "-ac", "2"])
        .args(["-shortest", "-streamid", "0:256", "-streamid", "1:257"])
        .args(["-streamid", "2:513"])
        .args(["-program", "title=TR1:program_num=1:st=0:st=1"])
        .args(["-program", "title=TR2:program_num=2:st=2"])
        .args(["-muxrate", &muxrate.to_string(), "-pcr_period", "30"])
        .args(["-pat_period", "0.1", "-sdt_period", "0.5"])
        .args(["-pes_payload_size", "0", "-f", "mpegts"])
        .arg(&raw);
    run(&mut cmd)?;
    let ts = finish_tr(&std::fs::read(&raw)?, muxrate)?;
    std::fs::remove_file(&raw)?;
    std::fs::write(part, ts)?;
    Ok(())
}

/// Empreinte FNV-1a sur 64 bits. Le CRC-32/MPEG-2 du fichier ne convient pas : il est linéaire,
/// et une section modifiée dont le CRC est recalculé le laisse inchangé.
fn fnv1a64(data: &[u8]) -> u64 {
    data.iter().fold(0xCBF2_9CE4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3)
    })
}

/// Source modifiée : l'empreinte du fichier diffère de celle du manifeste.
fn check_fingerprint(e: &Entry, data: &[u8]) -> anyhow::Result<()> {
    let want = e
        .fingerprint
        .as_deref()
        .with_context(|| format!("{} : `fingerprint` attendu", e.name))?;
    let got = format!("fnv1a64:{:016x}", fnv1a64(data));
    if got != want {
        return fingerprint_differs(e, &got, want);
    }
    Ok(())
}

thread_local! {
    /// Empreintes relevées par `gen --update-fingerprints` ; `None` hors de ce mode.
    static FINGERPRINT_UPDATES: std::cell::RefCell<Option<BTreeMap<String, String>>> =
        const { std::cell::RefCell::new(None) };
}

/// Lance `f` en mode relevé : un écart d'empreinte y est noté (nom → valeur lue) au lieu
/// d'échouer ; rend le résultat de `f` et les empreintes notées. Le mode cesse au retour, même
/// sur panique.
fn with_fingerprint_updates<T>(f: impl FnOnce() -> T) -> (T, BTreeMap<String, String>) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            FINGERPRINT_UPDATES.with(|u| u.borrow_mut().take());
        }
    }
    FINGERPRINT_UPDATES.with(|u| *u.borrow_mut() = Some(BTreeMap::new()));
    let reset = Reset;
    let out = f();
    let map = FINGERPRINT_UPDATES.with(|u| u.borrow_mut().take().unwrap_or_default());
    drop(reset);
    (out, map)
}

/// Empreinte `got` lue au lieu de `want` : erreur, sauf en mode relevé (valeur notée).
fn fingerprint_differs(e: &Entry, got: &str, want: &str) -> anyhow::Result<()> {
    let recorded = FINGERPRINT_UPDATES.with(|u| {
        u.borrow_mut()
            .as_mut()
            .map(|m| m.insert(e.name.clone(), got.to_owned()))
            .is_some()
    });
    if recorded {
        println!(
            "    {} : empreinte relevée {got} (manifeste : {want})",
            e.name
        );
        return Ok(());
    }
    bail!(
        "{} : source modifiée : mettre à jour le manifeste (empreinte {got} au lieu de {want} ; \
         FFmpeg ou encodeur changé : cargo xtask corpus gen --update-fingerprints, voir BUILD.md)",
        e.name
    )
}

/// Réécrit dans le texte du manifeste la ligne `fingerprint` de chaque entrée de `updates` (clé
/// de premier niveau de son `[[file]]`, avant ses sous-tables) ; erreur si une entrée est
/// inconnue ou n'a pas de `fingerprint`.
fn rewrite_fingerprints(text: &str, updates: &BTreeMap<String, String>) -> anyhow::Result<String> {
    let mut out = String::with_capacity(text.len());
    let mut current: Option<String> = None;
    let mut top = false;
    let mut done = std::collections::BTreeSet::new();
    for line in text.split_inclusive('\n') {
        let t = line.trim();
        if t == "[[file]]" {
            (current, top) = (None, true);
        } else if t.starts_with('[') {
            top = false;
        } else if top && let Some(v) = t.strip_prefix("name = ") {
            current = Some(v.trim_matches('"').to_owned());
        } else if top
            && t.starts_with("fingerprint = ")
            && let Some(new) = current.as_ref().and_then(|n| updates.get(n))
        {
            let _ = writeln!(out, "fingerprint = \"{new}\"");
            done.insert(current.clone().unwrap_or_default());
            continue;
        }
        out.push_str(line);
    }
    if let Some(n) = updates.keys().find(|n| !done.contains(*n)) {
        bail!("{n} : entrée sans `fingerprint` dans le manifeste");
    }
    Ok(out)
}

/// `ts_tr` : empreinte du manifeste, tables SI présentes, aucune occurrence prévue.
fn verify_tr_base(e: &Entry, path: &Path) -> anyhow::Result<()> {
    let data = std::fs::read(path)?;
    check_fingerprint(e, &data)?;
    for (pid, table_id) in [
        (CAT_PID, 0x01),
        (NIT_PID, 0x40),
        (SDT_BAT_PID, 0x42),
        (SDT_BAT_PID, 0x4A),
        (EIT_PID, 0x4E),
        (TDT_TOT_PID, 0x70),
        (TDT_TOT_PID, 0x73),
    ] {
        let found = data.as_chunks::<TS_PACKET>().0.iter().any(|p| {
            p[0] == 0x47 && pid_of(p) == pid && p[1] & 0x40 != 0 && p[4] == 0 && p[5] == table_id
        });
        if !found {
            bail!(
                "{} : table {table_id:#04x} absente du PID {pid:#06x}",
                e.name
            );
        }
    }
    let occurrences = inject::forecast(&data);
    if !occurrences.is_empty() {
        bail!("{} : occurrences sur la base : {occurrences:?}", e.name);
    }
    Ok(())
}

/// `tsanalyze --json` : débit du multiplex et de chaque PID.
fn tsanalyze_bitrates(path: &Path) -> anyhow::Result<(u64, BTreeMap<u16, u64>)> {
    let out = Command::new("tsanalyze")
        .arg("--json")
        .arg(path)
        .output()
        .context("TSDuck absent : voir BUILD.md §4")?;
    if !out.status.success() {
        bail!("tsanalyze a échoué sur {}", path.display());
    }
    let json: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let mux = json["ts"]["bitrate"]
        .as_u64()
        .context("tsanalyze : débit absent")?;
    let pids = json["pids"]
        .as_array()
        .context("tsanalyze : PID absents")?
        .iter()
        .filter_map(|p| {
            Some((
                u16::try_from(p["id"].as_u64()?).ok()?,
                p["bitrate"].as_u64()?,
            ))
        })
        .collect();
    Ok((mux, pids))
}

/// Écart relatif au plus de 1 %.
fn within_one_percent(got: u64, want: u64) -> bool {
    got.abs_diff(want).saturating_mul(100) <= want
}

/// `ts_cbr25` : multiplex à ±1 % de `muxrate`, chaque PID de `expected_bps` à ±1 % (`tsanalyze`).
fn verify_cbr(e: &Entry, path: &Path) -> anyhow::Result<()> {
    let (mux, pids) = tsanalyze_bitrates(path)?;
    let want = e.muxrate.context("CBR : `muxrate` attendu")?;
    if !within_one_percent(mux, want) {
        bail!("{} : multiplex à {mux} b/s au lieu de {want}", e.name);
    }
    for (key, &bps) in &e.expected_bps {
        let pid = parse_pid(key)?;
        let got = pids.get(&pid).copied().unwrap_or(0);
        if !within_one_percent(got, bps) {
            bail!("{} : PID {key} à {got} b/s au lieu de {bps}", e.name);
        }
    }
    Ok(())
}

/// PID écrit « 0x100 » (ou en décimal) dans une clé du manifeste.
fn parse_pid(key: &str) -> anyhow::Result<u16> {
    Ok(match key.strip_prefix("0x") {
        Some(h) => u16::from_str_radix(h, 16)?,
        None => key.parse()?,
    })
}

/// `tr_*` : dérivé de `ts_tr` par l'injecteur.
fn make_injected(e: &Entry, src_e: &Entry, source: &Path, dest: &Path) -> anyhow::Result<()> {
    let mut ts = std::fs::read(source)?;
    check_fingerprint(src_e, &ts)?;
    let muxrate = e.muxrate.context("injection : `muxrate` attendu")?;
    inject::apply(&mut ts, muxrate, &e.inject)?;
    std::fs::write(tmp_path(dest), ts)?;
    Ok(())
}

/// `tr_*` : même nombre de paquets que la source ; les injections rejouées sur la source donnent
/// le même fichier (donc le même rapport) ; les attendus désignent des paquets qui existent, du
/// bon PID ; et ils sont exactement les occurrences prévues par [`inject::forecast`] (2.4 à part :
/// sur un paquet porteur d'un PCR du PID).
fn verify_injected(e: &Entry, src_e: &Entry, path: &Path, source: &Path) -> anyhow::Result<()> {
    let data = std::fs::read(path)?;
    let mut again = std::fs::read(source)?;
    check_fingerprint(src_e, &again)?;
    if data.len() != again.len() {
        bail!(
            "{} : {} octets au lieu de {}",
            e.name,
            data.len(),
            again.len()
        );
    }
    if e.muxrate != src_e.muxrate {
        bail!("{} : `muxrate` différent de celui de la source", e.name);
    }
    inject::apply(&mut again, e.muxrate.unwrap_or(0), &e.inject)?;
    if again != data {
        bail!(
            "{} : les injections rejouées sur la source donnent un autre fichier",
            e.name
        );
    }
    check_expectations(e, &data)
}

/// Attendus d'un fichier injecté : positions, PID, causes, et accord avec la prévision.
fn check_expectations(e: &Entry, data: &[u8]) -> anyhow::Result<()> {
    if e.has("tr_flood") {
        return check_flood(e, data);
    }
    let slot = |i: u64| {
        let i = usize::try_from(i).unwrap_or(usize::MAX);
        data.get(i * TS_PACKET..(i + 1) * TS_PACKET)
    };
    for x in &e.expect {
        let at =
            |i: u64| slot(i).with_context(|| format!("{} : paquet {i} hors du fichier", e.name));
        let p = at(x.packet)?;
        match (x.ind.as_str(), x.pid, x.since) {
            ("1.1" | "1.2", None, None) if p[0] != 0x47 => {}
            ("1.1" | "1.2", ..) => bail!("{} : {x:?} : créneau à synchro correcte", e.name),
            (_, Some(pid), Some(since)) if since < x.packet && pid_of(at(since)?) == pid => {}
            (_, Some(pid), None) if pid_of(p) == pid => {}
            _ => bail!(
                "{} : {x:?} : paquet d'un autre PID (ou depuis incohérent)",
                e.name
            ),
        }
        if x.ind == "2.4" && inject::pcr_of(p).is_none() {
            bail!("{} : {x:?} : 2.4 hors d'un paquet porteur de PCR", e.name);
        }
        if let Some(c) = &x.cause {
            let (ind, at) = c.split_once('@').context("cause « ind@paquet »")?;
            if !e
                .expect
                .iter()
                .any(|y| y.ind == ind && y.packet.to_string() == at)
            {
                bail!("{} : cause {c} absente des attendus", e.name);
            }
        }
    }
    let want: Vec<Expect> = inject::forecast(data)
        .into_iter()
        .map(|o| Expect {
            ind: o.ind.to_owned(),
            pid: o.pid,
            packet: o.packet,
            since: o.since,
            cause: o.cause,
        })
        .collect();
    let have: Vec<&Expect> = e.expect.iter().filter(|x| x.ind != "2.4").collect();
    let missing: Vec<&Expect> = want.iter().filter(|w| !have.contains(w)).collect();
    let extra: Vec<&&Expect> = have.iter().filter(|h| !want.contains(h)).collect();
    if !missing.is_empty() || !extra.is_empty() {
        bail!(
            "{} : attendus en désaccord avec la prévision ; manquants : {missing:?} ; en trop : {extra:?}",
            e.name
        );
    }
    Ok(())
}

/// `tr_flood` : taille bornée, attendus donnés en nombre (`expect_count`) égaux, indicateur par
/// indicateur, aux occurrences de [`inject::forecast`] (2.4 à part, comme pour les `tr_*`).
/// 2.4 n'est vérifié que par l'oracle de `ma-tr101290` (`flood_counts_equal_the_manifest_and_tsduck`,
/// tous indicateurs comptés).
fn check_flood(e: &Entry, data: &[u8]) -> anyhow::Result<()> {
    // `tr_flood_5m` (`big`) n'est ouvert que par le banc de mesure, jamais par les tests du pont.
    if !e.big && data.len() >= FLOOD_MAX_BYTES {
        bail!(
            "{} : {} octets (au plus {FLOOD_MAX_BYTES})",
            e.name,
            data.len()
        );
    }
    if !e.expect.is_empty() {
        bail!("{} : attendus en nombre seulement (`expect_count`)", e.name);
    }
    let mut got: BTreeMap<String, u64> = BTreeMap::new();
    for o in inject::forecast(data) {
        *got.entry(o.ind.to_owned()).or_default() += 1;
    }
    let want: BTreeMap<String, u64> = e
        .expect_count
        .iter()
        .filter(|(k, _)| k.as_str() != "2.4")
        .map(|(k, &v)| (k.clone(), v))
        .collect();
    if got != want {
        bail!(
            "{} : nombres attendus {want:?}, prévus {got:?} : mettre à jour le manifeste",
            e.name
        );
    }
    Ok(())
}

/// `closed_gop` de chaque en-tête de GOP (00 00 01 B8, ISO/CEI 13818-2 §6.2.2.6) de la vidéo
/// d'un TS, dans l'ordre du flux : charges des paquets de 0x100 mises bout à bout, en-têtes PES
/// retirés.
fn gop_closed_flags(ts: &[u8]) -> Vec<bool> {
    let mut es = Vec::new();
    for raw in ts.as_chunks::<TS_PACKET>().0 {
        let Ok(p) = ma_ts::parse_packet(raw) else {
            continue;
        };
        if p.header.pid != VIDEO_PID {
            continue;
        }
        if p.header.pusi {
            if let Ok(h) = ma_ts::parse_pes_header(p.payload) {
                es.extend_from_slice(p.payload.get(h.header_len..).unwrap_or_default());
            }
        } else {
            es.extend_from_slice(p.payload);
        }
    }
    es.windows(8)
        .filter(|w| w[..4] == [0, 0, 1, 0xB8])
        .map(|w| w[7] & 0x40 != 0)
        .collect()
}

/// MPEG-2 à GOP ouvert : au moins un en-tête de GOP à `closed_gop = 0`.
fn verify_open_gop_mpeg2(e: &Entry, path: &Path) -> anyhow::Result<()> {
    let flags = gop_closed_flags(&std::fs::read(path)?);
    if !flags.contains(&false) {
        bail!("{} : aucun GOP ouvert ({flags:?})", e.name);
    }
    Ok(())
}

/// Rapport d'injection de `name` (sous-commande `corpus inject-report`) : les injections sont
/// rejouées sur la source du corpus.
pub fn inject_report(root: &Path, name: &str, out: Option<PathBuf>) -> anyhow::Result<String> {
    let dir = corpus_dir(out);
    let entries = load_manifest(root)?;
    let e = entries
        .iter()
        .find(|e| e.name == name)
        .with_context(|| format!("{name} : inconnu du manifeste"))?;
    let src_e = source_of(e, &entries)?.with_context(|| format!("{name} : pas de source"))?;
    let source = dir.join(&src_e.file);
    let mut ts = std::fs::read(&source).with_context(|| {
        format!(
            "lecture de {} : lancer cargo xtask corpus gen",
            source.display()
        )
    })?;
    check_fingerprint(src_e, &ts)?;
    let applied = inject::apply(&mut ts, e.muxrate.unwrap_or(0), &e.inject)?;
    Ok(format!(
        "{name} (source {}) : {}",
        src_e.name,
        inject::report(&ts, &e.inject, &applied)
    ))
}

/// Entrée source d'un fichier dérivé.
fn source_of<'a>(e: &Entry, entries: &'a [Entry]) -> anyhow::Result<Option<&'a Entry>> {
    e.derived_from
        .as_ref()
        .map(|src| {
            entries
                .iter()
                .find(|s| &s.name == src)
                .with_context(|| format!("source {src} inconnue"))
        })
        .transpose()
}

/// Séquence de `codec_name` de chaque programme d'un fichier, d'après `ffprobe`.
fn program_codecs(path: &Path) -> anyhow::Result<(Vec<Vec<String>>, f64)> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_programs"])
        .args([
            "-show_entries",
            "program=program_id:program_stream=codec_name:format=duration",
        ])
        .args(["-of", "json"])
        .arg(path)
        .output()
        .context("lancement de ffprobe")?;
    if !out.status.success() {
        bail!("ffprobe a échoué sur {}", path.display());
    }
    let json: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let programs = json["programs"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|p| {
                    p["streams"]
                        .as_array()
                        .map(|s| {
                            s.iter()
                                .filter_map(|x| x["codec_name"].as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default();
    let duration = json["format"]["duration"]
        .as_str()
        .and_then(|d| d.parse().ok())
        .unwrap_or(0.0);
    Ok((programs, duration))
}

/// `mpts_long` : 6 programmes de [h264, mp2, ac3] (18 flux), durée d'au moins `frames / fps - 1` s.
fn verify_long(e: &Entry, path: &Path) -> anyhow::Result<()> {
    let (programs, duration) = program_codecs(path)?;
    let want = f64::from(e.frames) / f64::from(e.fps) - 1.0;
    let expected = vec!["h264".to_owned(), "mp2".to_owned(), "ac3".to_owned()];
    if programs.len() != 6 || programs.iter().any(|p| *p != expected) || duration < want {
        bail!(
            "{} : programmes {programs:?}, {duration} s (attendu 6 × {expected:?}, ≥ {want} s)",
            e.name
        );
    }
    Ok(())
}

/// Arguments d'encodage de la séquence `k` (0 ou 1) d'un `size_change` : ceux de l'entrée ; la 2e
/// séquence déclare en plus BT.709 en plage pleine (`second_bt709_full`), pour que les couleurs du
/// rendu suivent chaque image (M7, Tâche 8).
fn sequence_args(e: &Entry, k: usize) -> anyhow::Result<Vec<String>> {
    let mut args = encoder_args(e)?;
    if k == 1 && e.has("second_bt709_full") {
        args.extend(
            [
                "-colorspace",
                "bt709",
                "-color_primaries",
                "bt709",
                "-color_trc",
                "bt709",
                "-color_range",
                "pc",
            ]
            .map(str::to_owned),
        );
    }
    Ok(args)
}

/// ES bruts : `ffmpeg -map 0:v:0 -c copy -f <format>` de la source.
/// `size_change` : ES H.264 brut de deux séquences encodées à part puis mises bout à bout,
/// `frames / 2` images à `size`, puis autant à `second_size` (nouvelle séquence : SPS, PPS et
/// IDR) ; le numéro incrusté continue d'une séquence à l'autre.
fn make_size_change(e: &Entry, dest: &Path) -> anyhow::Result<()> {
    if e.codec != "h264" {
        bail!("{} : size_change n'est prévu qu'en H.264", e.name);
    }
    let half = e.frames / 2;
    let mut data = Vec::new();
    for (k, (w, h)) in [e.dims()?, e.second_dims()?].into_iter().enumerate() {
        let part = tmp_path(&dest.with_extension(format!("{k}.h264")));
        let src = format!("testsrc2=size={w}x{h}:rate={}", e.fps);
        let first = half * u32::try_from(k)?;
        let filter = code_filter_from(w, h, e.code_modulo, pix_fmt(e), first);
        run(Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", &src])
            .args(["-frames:v", &half.to_string(), "-vf", &filter])
            .args(sequence_args(e, k)?)
            .args(["-f", "h264"])
            .arg(&part))?;
        data.extend(std::fs::read(&part)?);
        std::fs::remove_file(&part)?;
    }
    std::fs::write(tmp_path(dest), data)?;
    Ok(())
}

/// `size_change` : ES brut (code de début en tête), `frames / 2` images à chaque taille, dans
/// l'ordre, selon `ffprobe`.
fn verify_size_change(e: &Entry, path: &Path) -> anyhow::Result<()> {
    verify_raw_es(e, path)?;
    let text = probe_raw(path, "frame=width,height", &[])?;
    let got: Vec<&str> = text
        .lines()
        .map(|l| l.trim().trim_end_matches(','))
        .collect();
    let half = usize::try_from(e.frames / 2)?;
    let (a, b) = (e.dims()?, e.second_dims()?);
    let want: Vec<String> = std::iter::repeat_n(format!("{},{}", a.0, a.1), half)
        .chain(std::iter::repeat_n(format!("{},{}", b.0, b.1), half))
        .collect();
    if got != want {
        bail!(
            "{} : tailles des images {got:?} au lieu de {want:?}",
            e.name
        );
    }
    if e.has("second_bt709_full") {
        let text = probe_raw(path, "frame=color_range,color_space", &[])?;
        let got: Vec<&str> = text
            .lines()
            .map(|l| l.trim().trim_end_matches(','))
            .collect();
        let want: Vec<&str> = std::iter::repeat_n("unknown,unknown", half)
            .chain(std::iter::repeat_n("pc,bt709", half))
            .collect();
        if got != want {
            bail!(
                "{} : couleurs des images {got:?} au lieu de {want:?}",
                e.name
            );
        }
    }
    Ok(())
}

/// Rafraîchissement progressif (`intra_refresh`) : une seule image I (la 1re, `ffprobe`) et un SEI
/// recovery point au début de chaque balayage, sur les images `gop`, `2 × gop`… (`trace_headers`).
fn verify_intra_refresh(e: &Entry, path: &Path) -> anyhow::Result<()> {
    let types: Vec<String> = probe_raw(path, "frame=pict_type", &[])?
        .lines()
        .map(|l| l.trim().trim_end_matches(',').to_owned())
        .filter(|l| !l.is_empty())
        .collect();
    let intra: Vec<usize> = types
        .iter()
        .enumerate()
        .filter(|(_, t)| *t == "I")
        .map(|(i, _)| i)
        .collect();
    if intra != [0] || types.iter().any(|t| t != "I" && t != "P") {
        bail!(
            "{} : images I {intra:?} (une seule attendue, en 0), types {types:?}",
            e.name
        );
    }
    let recovery = recovery_points(path)?;
    let want: Vec<u32> = (1..e.frames.div_ceil(e.gop)).map(|k| k * e.gop).collect();
    if recovery != want {
        bail!(
            "{} : points de reprise {recovery:?} au lieu de {want:?}",
            e.name
        );
    }
    Ok(())
}

/// Images (ordre de décodage) précédées d'un SEI recovery point, d'après `trace_headers` de `FFmpeg`.
fn recovery_points(path: &Path) -> anyhow::Result<Vec<u32>> {
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "repeat+debug", "-i"])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-c",
            "copy",
            "-bsf:v",
            "trace_headers",
            "-f",
            "null",
            "-",
        ])
        .output()
        .context("lancement de ffmpeg (trace_headers)")?;
    if !out.status.success() {
        bail!("trace_headers a échoué sur {}", path.display());
    }
    let mut slices = 0_u32;
    let mut at = Vec::new();
    for line in String::from_utf8_lossy(&out.stderr).lines() {
        let Some((_, text)) = line.split_once("[trace_headers @ ") else {
            continue;
        };
        let text = text.split_once("] ").map_or("", |(_, t)| t.trim());
        if text == "Slice Header" {
            slices += 1;
        } else if text == "Recovery Point" {
            at.push(slices);
        }
    }
    Ok(at)
}

/// Charge utile du SEI `user_data_registered_itu_t_t35` (`payloadType` 4) qui porte l'AFD :
/// ATSC A/53 (pays 0xB5, fournisseur 0x0031), identifiant « DTG1 », `afd_data()` (zéro,
/// `active_format_flag` = 1, `000001`, puis `1111` et `active_format`).
fn afd_sei(active_format: u8) -> Vec<u8> {
    let payload = [
        0xB5,
        0x00,
        0x31,
        b'D',
        b'T',
        b'G',
        b'1',
        0x41,
        0xF0 | (active_format & 0x0F),
    ];
    let mut nal = vec![0x06, 0x04, u8::try_from(payload.len()).unwrap_or(0)];
    nal.extend(payload);
    // rbsp_trailing_bits.
    nal.push(0x80);
    nal
}

/// ES H.264 Annex B `es` avec une NAL SEI (`sei`, sans code de début) devant la 1re tranche de
/// chaque image (première NAL VCL après une NAL non VCL : après AUD, SPS, PPS et SEI de l'encodeur).
fn insert_before_pictures(es: &[u8], sei: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(es.len() + es.len() / 16);
    let mut last = 0;
    let mut prev_vcl = false;
    for (p, unit) in annexb_units(es) {
        let vcl = matches!(h264_type(unit), Some(1 | 5));
        if vcl && !prev_vcl {
            // Code de début de la tranche : `00 00 01`, précédé d'un zéro s'il est sur 4 octets.
            let start = if p >= 4 && es[p - 4] == 0 {
                p - 4
            } else {
                p - 3
            };
            out.extend_from_slice(&es[last..start]);
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(sei);
            last = start;
        }
        prev_vcl = vcl;
    }
    out.extend_from_slice(&es[last..]);
    out
}

/// Fichier `afd` : encodage habituel (sans B : l'ES brut remultiplexé garde PTS = DTS), ES brut
/// extrait, SEI AFD inséré devant chaque image, puis remultiplexé en TS.
fn make_afd(e: &Entry, dest: &Path) -> anyhow::Result<()> {
    let af = e.afd.context("afd : `afd` attendu")?;
    if e.codec != "h264" || e.bframes != 0 {
        bail!("{} : afd demande un H.264 sans B", e.name);
    }
    let stage = dest.with_extension("stage.ts");
    encode(e, &stage)?;
    let es_path = dest.with_extension("stage.h264");
    let afd_path = dest.with_extension("stage.afd.h264");
    let result = (|| {
        run(Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-i"])
            .arg(tmp_path(&stage))
            .args(["-map", "0:v:0", "-c", "copy", "-f", "h264"])
            .arg(&es_path))?;
        let es = std::fs::read(&es_path)?;
        std::fs::write(&afd_path, insert_before_pictures(&es, &afd_sei(af)))?;
        run(Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-framerate",
                &e.fps.to_string(),
                "-f",
                "h264",
                "-i",
            ])
            .arg(&afd_path)
            .args(["-c", "copy", "-f", "mpegts"])
            .arg(tmp_path(dest)))
    })();
    for f in [tmp_path(&stage), es_path, afd_path] {
        let _ = std::fs::remove_file(f);
    }
    result
}

/// Fichier `afd` : chaque image porte l'AFD du manifeste, lu par le décodeur de `FFmpeg`
/// (`ffprobe`, donnée annexe « Active format description »).
fn verify_afd(e: &Entry, path: &Path) -> anyhow::Result<()> {
    let af = e.afd.context("afd : `afd` attendu")?;
    let out = probe_raw(path, "frame_side_data=active_format", &[])?;
    // Une ligne par image : ses données annexes, champs vides compris (SEI de l'encodeur).
    let got: Vec<Vec<&str>> = out
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            l.split(',')
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .collect()
        })
        .collect();
    let want = af.to_string();
    if got.len() != e.frames as usize || got.iter().any(|v| *v != [want.as_str()]) {
        bail!(
            "{} : AFD {got:?} au lieu de {af} sur {} images",
            e.name,
            e.frames
        );
    }
    Ok(())
}

fn make_raw_es(e: &Entry, source: &Path, dest: &Path) -> anyhow::Result<()> {
    let format = match e.codec.as_str() {
        "h264" => "h264",
        "hevc" => "hevc",
        "mpeg2video" => "mpeg2video",
        other => bail!("{} : codec {other} non géré pour un ES brut", e.name),
    };
    run(Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-i"])
        .arg(source)
        .args(["-map", "0:v:0", "-c", "copy", "-f", format])
        .arg(tmp_path(dest)))
}

/// ES brut : non vide et commence par un code de début (le contenu est comparé à `ffmpeg` par les tests).
fn verify_raw_es(e: &Entry, path: &Path) -> anyhow::Result<()> {
    let mut head = [0u8; 4];
    std::fs::File::open(path)?.read_exact(&mut head)?;
    if !(head.starts_with(&[0, 0, 1]) || head == [0, 0, 0, 1]) {
        bail!("{} : pas de code de début en tête", e.name);
    }
    Ok(())
}

/// Unités d'un ES Annex B : (offset du 1er octet après `00 00 01`, octets sans les zéros de
/// fin, qui appartiennent au code de début suivant ou au bourrage).
pub(crate) fn annexb_units(es: &[u8]) -> Vec<(usize, &[u8])> {
    let starts: Vec<usize> = es
        .windows(3)
        .enumerate()
        .filter(|(_, w)| *w == [0, 0, 1])
        .map(|(i, _)| i + 3)
        .collect();
    starts
        .iter()
        .enumerate()
        .map(|(k, &p)| {
            let end = starts.get(k + 1).map_or(es.len(), |&n| n - 3).max(p);
            let unit = &es[p..end];
            let len = unit.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
            (p, &unit[..len])
        })
        .collect()
}

/// Type d'une NAL H.264 (`nal_unit_type`).
fn h264_type(unit: &[u8]) -> Option<u8> {
    unit.first().map(|b| b & 0x1F)
}

/// Type d'une NAL HEVC (`nal_unit_type`).
fn hevc_type(unit: &[u8]) -> Option<u8> {
    unit.first().map(|b| (b >> 1) & 0x3F)
}

/// Octets d'une unité sans ses octets d'émulation (`00 00 03` devient `00 00`).
fn unescape(unit: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(unit.len());
    let mut zeros = 0;
    for &b in unit {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

/// Inverse d'[`unescape`] : `03` inséré après deux zéros devant un octet de 0 à 3.
fn escape(rbsp: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rbsp.len() + rbsp.len() / 64);
    let mut zeros = 0;
    for &b in rbsp {
        if zeros >= 2 && b <= 3 {
            out.push(3);
            zeros = 0;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

/// `reserved_zero_2bits` (2 bits de poids faible du 3e octet de l'unité) mis à `11` dans chaque
/// SPS H.264 de l'ES `es` ; renvoie les octets modifiés.
fn sps_reserved_es(es: &mut [u8]) -> Vec<usize> {
    let at: Vec<usize> = annexb_units(es)
        .into_iter()
        .filter(|(_, u)| h264_type(u) == Some(7) && u.len() >= 3)
        .map(|(p, _)| p + 2)
        .collect();
    for &i in &at {
        es[i] |= 0b11;
    }
    at
}

/// `bit_depth_luma_minus8` du 1er SPS H.264 de l'ES `es` (profil High, `chroma_format_idc` 1, sans plan
/// de couleur séparé) porté à 7 : valeur interdite (profondeur de 15 bits, `syn-h264-sps-bit-depth`) que la
/// lecture de l'arbre tolère. Le code Exp-Golomb passe de 1 à 7 bits : le SPS est réécrit en entier (octets
/// d'émulation retirés, bits suivants décalés, bit d'arrêt et octets d'émulation refaits).
fn sps_forbidden_es(es: &[u8]) -> anyhow::Result<Vec<u8>> {
    let (p, unit) = annexb_units(es)
        .into_iter()
        .find(|(_, u)| h264_type(u) == Some(7))
        .context("aucun SPS")?;
    anyhow::ensure!(unit.len() > 5, "SPS de {} octets", unit.len());
    // Charge utile sans octets d'émulation, en bits.
    let rbsp = unescape(&unit[1..]);
    let bits: Vec<bool> = rbsp
        .iter()
        .flat_map(|b| (0..8).rev().map(move |i| b >> i & 1 == 1))
        .collect();
    // Début des champs : profile_idc, contraintes, level_idc (24 bits) ; puis seq_parameter_set_id et
    // chroma_format_idc (ue) ; la profondeur de luma doit valoir 0 (un seul bit à 1).
    let ue_len = |at: usize| -> anyhow::Result<usize> {
        let z = bits[at..].iter().position(|&b| b).context("ue illisible")?;
        Ok(2 * z + 1)
    };
    let mut at = 24;
    anyhow::ensure!(rbsp[0] == 100, "profil {} : High (100) attendu", rbsp[0]);
    at += ue_len(at)?;
    let chroma = &bits[at..at + ue_len(at)?];
    anyhow::ensure!(
        chroma == [false, true, false],
        "chroma_format_idc différent de 1"
    );
    at += 3;
    anyhow::ensure!(bits[at], "bit_depth_luma_minus8 différent de 0");
    // ue(7) = 0001000.
    let mut out_bits = bits[..at].to_vec();
    out_bits.extend([false, false, false, true, false, false, false]);
    out_bits.extend_from_slice(&bits[at + 1..]);
    // Bits d'arrêt de la charge utile : le dernier bit à 1 et les zéros qui le suivent restent en queue.
    let last = out_bits
        .iter()
        .rposition(|&b| b)
        .context("SPS sans bit d'arrêt")?;
    out_bits.truncate(last + 1);
    while !out_bits.len().is_multiple_of(8) {
        out_bits.push(false);
    }
    let bytes: Vec<u8> = out_bits
        .chunks(8)
        .map(|c| c.iter().fold(0, |a, &b| a << 1 | u8::from(b)))
        .collect();
    let mut sps = vec![unit[0]];
    sps.extend(escape(&bytes));
    Ok([&es[..p], &sps, &es[p + unit.len()..]].concat())
}

/// ES HEVC dont le 1er PPS est réduit à ses 3 premiers octets.
fn truncate_first_pps(es: &[u8]) -> anyhow::Result<Vec<u8>> {
    let (p, unit) = annexb_units(es)
        .into_iter()
        .find(|(_, u)| hevc_type(u) == Some(34))
        .context("aucun PPS")?;
    anyhow::ensure!(unit.len() > 3, "PPS de {} octets", unit.len());
    Ok([&es[..p + 3], &es[p + unit.len()..]].concat())
}

/// Même modification que [`sps_reserved_es`] dans les paquets TS de la vidéo (`VIDEO_PID`) :
/// l'ES est reconstitué des charges utiles (en-têtes PES retirés) avec, pour chaque octet, sa
/// position dans le fichier. Renvoie les octets du fichier modifiés ; erreur sans SPS.
fn sps_reserved_ts(ts: &mut [u8]) -> anyhow::Result<Vec<usize>> {
    let mut es = Vec::new();
    let mut pos = Vec::new();
    for (k, raw) in ts.as_chunks::<TS_PACKET>().0.iter().enumerate() {
        let Ok(p) = ma_ts::parse_packet(raw) else {
            continue;
        };
        if p.header.pid != VIDEO_PID || p.payload.is_empty() {
            continue;
        }
        let mut start = TS_PACKET - p.payload.len();
        if p.header.pusi {
            let pl = p.payload;
            anyhow::ensure!(
                pl.len() >= 9 && pl[..3] == [0, 0, 1],
                "paquet {k} : en-tête PES illisible"
            );
            start += 9 + usize::from(pl[8]);
        }
        let start = start.min(TS_PACKET);
        es.extend_from_slice(&raw[start..]);
        pos.extend((start..TS_PACKET).map(|i| k * TS_PACKET + i));
    }
    let at: Vec<usize> = sps_reserved_es(&mut es)
        .into_iter()
        .map(|i| pos[i])
        .collect();
    anyhow::ensure!(!at.is_empty(), "aucun SPS sur le PID {VIDEO_PID:#x}");
    for &i in &at {
        ts[i] |= 0b11;
    }
    Ok(at)
}

/// Fichier `syntax_error` dérivé octet à octet de `source` (recette choisie par le nom).
fn derive_syntax_error(e: &Entry, source: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut out = source.to_vec();
    match e.name.as_str() {
        "syn_sps_reserved" => {
            anyhow::ensure!(
                !sps_reserved_es(&mut out).is_empty(),
                "{} : aucun SPS",
                e.name
            );
        }
        "syn_sps_forbidden" => out = sps_forbidden_es(source)?,
        "syn_ts_sps_reserved" => {
            sps_reserved_ts(&mut out)?;
        }
        "syn_nal_truncated" => out = truncate_first_pps(source)?,
        other => bail!("{other} : fichier syntax_error sans recette"),
    }
    Ok(out)
}

fn make_syntax_error(e: &Entry, source: &Path, dest: &Path) -> anyhow::Result<()> {
    let out = derive_syntax_error(e, &std::fs::read(source)?)?;
    std::fs::write(tmp_path(dest), out)?;
    Ok(())
}

/// Le fichier égale la dérivation de sa source.
fn verify_syntax_error(e: &Entry, path: &Path, source: &Path) -> anyhow::Result<()> {
    let want = derive_syntax_error(e, &std::fs::read(source)?)?;
    if std::fs::read(path)? != want {
        bail!(
            "{} : contenu différent de la dérivation de sa source",
            e.name
        );
    }
    Ok(())
}

/// `ts_unsupported` : PMT de `ts_ref` avec un flux VC-1 (0xEA) et un flux AC-4 (0x06 + descripteur
/// d'extension 0x15), sans PID de données associé (la PMT les déclare seulement).
fn make_unsupported(source: &Path, dest: &Path) -> anyhow::Result<()> {
    use ma_ts::testutil::descriptor;
    let extra = [
        (0xEA, 0x104, vec![]),
        (0x06, 0x105, descriptor(0x7F, &[0x15])),
    ];
    let ts =
        ma_ts::testutil::replace_psi(&std::fs::read(source)?, PMT_PID, &[ref_pmt(0x100, &extra)])
            .map_err(anyhow::Error::msg)?;
    std::fs::write(tmp_path(dest), ts)?;
    Ok(())
}

/// Positions (indice de paquet) et valeurs (27 MHz) des PCR de la vidéo.
fn video_pcrs(ts: &[u8]) -> Vec<(usize, u64)> {
    ts.as_chunks::<TS_PACKET>()
        .0
        .iter()
        .enumerate()
        .filter_map(|(i, raw)| {
            let p = ma_ts::parse_packet(raw).ok()?;
            let pcr = p.adaptation?.pcr?;
            (p.header.pid == VIDEO_PID).then_some((i, pcr.ticks()))
        })
        .collect()
}

/// `ts_pcr_pid` : `PCR_PID = 0x1FF` et, entre deux PCR vidéo consécutifs, un paquet PCR
/// seul sur 0x1FF à la place du premier paquet nul qui suit le milieu de l'intervalle. Sa valeur est interpolée linéairement
/// (en position de paquet) entre les deux PCR vidéo qui l'encadrent. Les PCR de la vidéo restent.
fn make_lone_pcr(source: &Path, dest: &Path) -> anyhow::Result<()> {
    use ma_ts::testutil::{AfSpec, fill_nulls, packet, replace_psi};
    let raw = std::fs::read(source)?;
    let pcrs = video_pcrs(&raw);
    if pcrs.len() < 3 {
        bail!("{} : moins de 3 PCR vidéo", source.display());
    }
    let ts = replace_psi(&raw, PMT_PID, &[ref_pmt(PCR_PID, &[])]).map_err(anyhow::Error::msg)?;
    // Cibles : des paquets nuls entre le premier et le dernier PCR vidéo, au plus MAX_STEP paquets
    // (25 ms à 6 Mb/s) après le précédent PCR seul, le plus tard possible.
    let nulls: Vec<usize> = ts
        .as_chunks::<TS_PACKET>()
        .0
        .iter()
        .enumerate()
        .filter(|(i, p)| {
            p[1] & 0x1F == 0x1F && p[2] == 0xFF && (pcrs[0].0..=pcrs[pcrs.len() - 1].0).contains(i)
        })
        .map(|(i, _)| i)
        .collect();
    let mut targets = Vec::new();
    let mut at = *nulls
        .first()
        .context("aucun paquet nul entre les PCR vidéo")?;
    loop {
        targets.push(at);
        let next = nulls
            .iter()
            .copied()
            .rfind(|&n| n > at && n <= at + MAX_STEP)
            .or_else(|| nulls.iter().copied().find(|&n| n > at));
        match next {
            Some(n) => at = n,
            None => break,
        }
    }
    let ts = fill_nulls(&ts, &targets, |at, _| {
        let k = pcrs
            .partition_point(|p| p.0 <= at)
            .saturating_sub(1)
            .min(pcrs.len() - 2);
        let ((ia, va), (ib, vb)) = (pcrs[k], pcrs[k + 1]);
        let at_pos = at.clamp(ia, ib);
        let ticks =
            u128::from(va) + u128::from(vb - va) * (at_pos - ia) as u128 / (ib - ia) as u128;
        let ticks = u64::try_from(ticks).unwrap_or(va);
        let pcr = ma_core::Pcr {
            base: ticks / 300,
            ext: u16::try_from(ticks % 300).unwrap_or(0),
        };
        packet(
            PCR_PID,
            false,
            0,
            Some(AfSpec {
                pcr: Some(pcr),
                ..AfSpec::default()
            }),
            &[],
        )
    })
    .map_err(anyhow::Error::msg)?;
    std::fs::write(tmp_path(dest), ts)?;
    Ok(())
}

/// `h264_720p_pes_split` : le PES n porte la 2e moitié de l'AU n puis la 1re moitié de l'AU n+1
/// avec les PTS/DTS de l'AU n+1. Un PES de plus ouvre le fichier (1re moitié de l'AU 0, avec ses
/// propres PTS/DTS) et le dernier PES, sans début d'AU, n'a pas d'horodatage.
fn split_pes(orig: &[ma_ts::testutil::OrigPes]) -> Vec<ma_ts::testutil::NewPes> {
    use ma_ts::testutil::NewPes;
    let halves: Vec<(&[u8], &[u8])> = orig
        .iter()
        .map(|o| o.payload.split_at(o.payload.len() / 2))
        .collect();
    let mut out = Vec::with_capacity(orig.len() + 1);
    for (n, au) in orig.iter().enumerate() {
        // Début de l'AU n : dans le PES qui contient aussi la fin de l'AU n-1.
        let mut payload = n
            .checked_sub(1)
            .map_or_else(Vec::new, |m| halves[m].1.to_vec());
        payload.extend_from_slice(halves[n].0);
        out.push(NewPes {
            pts: au.pts,
            dts: au.dts,
            payload,
        });
    }
    if let Some(&(_, last)) = halves.last() {
        out.push(NewPes {
            pts: None,
            dts: None,
            payload: last.to_vec(),
        });
    }
    out
}

/// `h264_720p_pes_grouped` : 2 AU par PES, avec le PTS/DTS de la première seulement.
fn group_pes(orig: &[ma_ts::testutil::OrigPes]) -> Vec<ma_ts::testutil::NewPes> {
    orig.chunks(2)
        .map(|pair| ma_ts::testutil::NewPes {
            pts: pair[0].pts,
            dts: pair[0].dts,
            payload: pair.iter().flat_map(|o| o.payload.clone()).collect(),
        })
        .collect()
}

/// Dérivés par réécriture des PES vidéo (`pes_split`, `pes_grouped`).
fn make_pes(e: &Entry, source: &Path, dest: &Path) -> anyhow::Result<()> {
    let raw = std::fs::read(source)?;
    let ts = if e.has("pes_split") {
        ma_ts::testutil::rewrite_video_pes(&raw, VIDEO_PID, |o| split_pes(&o))
    } else {
        ma_ts::testutil::rewrite_video_pes(&raw, VIDEO_PID, |o| group_pes(&o))
    };
    std::fs::write(tmp_path(dest), ts)?;
    Ok(())
}

/// Horodatages (PTS, DTS) des paquets vidéo vus par `ffprobe`, dans l'ordre du fichier.
fn packet_timestamps(path: &Path) -> anyhow::Result<Vec<String>> {
    Ok(probe_raw(path, "packet=pts,dts", &[])?
        .lines()
        .map(|l| l.trim().trim_end_matches(',').to_owned())
        .collect())
}

/// Un dérivé par réécriture des PES garde toutes les images de sa source : `pes_split` aussi tous
/// ses PTS/DTS, `pes_grouped` ceux de la première image de chaque PES (la seconde n'en a pas).
fn verify_pes(e: &Entry, path: &Path, source: &Path) -> anyhow::Result<()> {
    let (ours, theirs) = (packet_timestamps(path)?, packet_timestamps(source)?);
    if ours.len() != theirs.len() {
        bail!(
            "{} : {} images au lieu de {}",
            e.name,
            ours.len(),
            theirs.len()
        );
    }
    if e.has("pes_split") && ours != theirs {
        bail!(
            "{} : PTS/DTS différents de ceux de {}",
            e.name,
            source.display()
        );
    }
    if e.has("pes_grouped") && ours.iter().step_by(2).ne(theirs.iter().step_by(2)) {
        bail!(
            "{} : PTS/DTS des premières images de chaque PES différents",
            e.name
        );
    }
    Ok(())
}

/// Écrit la version re-paquetée de `source` dans `dest` (fichier temporaire).
fn make_repacketized(f: PacketFormat, source: &Path, dest: &Path) -> anyhow::Result<()> {
    let data = std::fs::read(source)?;
    std::fs::write(tmp_path(dest), ma_ts::testutil::repacketize(&data, f))?;
    Ok(())
}

/// `ts_unsupported` : `ffprobe` refuse d'ouvrir un flux VC-1 qui ne porte aucune donnée ; la
/// structure est donc relue par le démultiplexeur du projet (PID 0x104 VC-1 et 0x105 AC-4 déclarés).
fn verify_extra_streams(e: &Entry, path: &Path) -> anyhow::Result<()> {
    let (src, format, start) = ma_ts::probe(path)?;
    let mut sink = ma_core::VecSink::default();
    let mut scanner = ma_ts::PacketScanner::new(&src, format, start, None);
    let mut builder = ma_ts::StructureBuilder::new(format);
    while let Some(p) = scanner.next(&mut sink)? {
        builder.push(&p, &mut sink);
    }
    let pids: Vec<u16> = builder
        .structure()
        .programs
        .iter()
        .flat_map(|p| p.streams.iter().map(|s| s.pid))
        .collect();
    if !builder.complete()
        || !sink.messages.is_empty()
        || !pids.contains(&0x104)
        || !pids.contains(&0x105)
    {
        bail!("{} : structure inattendue ({pids:x?})", e.name);
    }
    Ok(())
}

/// Vérifie codec, profil et nombre d'images (ou taille pour `big`) d'un fichier généré.
fn verify(e: &Entry, path: &Path) -> anyhow::Result<()> {
    if e.has("syntax_error") {
        // Fautif par construction : `ffprobe` n'est pas l'oracle ; le contenu est comparé à la
        // dérivation de la source ([`verify_syntax_error`]).
        return Ok(());
    }
    if e.has("extra_streams") {
        return verify_extra_streams(e, path);
    }
    if e.has("size_change") {
        return verify_size_change(e, path);
    }
    if e.has("raw_es") {
        return verify_raw_es(e, path);
    }
    if e.has("long") {
        return verify_long(e, path);
    }
    if let Some(f) = packet_format(e) {
        return verify_repacketized(e, f, path);
    }
    let cp = probe(path, "stream=codec_name,profile", &[])?;
    let want = format!("{},{}", e.codec, e.profile);
    if cp != want {
        bail!("{} : codec/profil {cp:?} au lieu de {want:?}", e.name);
    }
    let dims = probe(path, "stream=width,height", &[])?;
    let want_dims = e.size.replace('x', ",");
    if dims != want_dims {
        bail!("{} : taille {dims:?} au lieu de {want_dims:?}", e.name);
    }
    verify_color(e, path)?;
    if recipe(e) == Recipe::Big {
        let size = std::fs::metadata(path)?.len();
        if size < BIG_TARGET_BYTES {
            bail!("{} : {size} octets < {BIG_TARGET_BYTES}", e.name);
        }
        let n: u64 = probe(path, "stream=nb_read_packets", &["-count_packets"])?.parse()?;
        if !whole_loops(n, e.frames) {
            bail!(
                "{} : {n} images, pas un multiple de {} (raccords de boucle défectueux)",
                e.name,
                e.frames
            );
        }
        return Ok(());
    }
    let n: u32 = probe(path, "stream=nb_read_packets", &["-count_packets"])?.parse()?;
    let ok = if e.derived_from.is_some() && !e.has("loop") {
        (1..=e.frames).contains(&n)
    } else {
        n == e.frames
    };
    if !ok {
        bail!("{} : {n} images au lieu de {}", e.name, e.frames);
    }
    Ok(())
}

/// Positions (octets) des paquets vidéo clés et fin, d'après `ffprobe`.
fn keyframe_positions(path: &Path) -> anyhow::Result<Vec<usize>> {
    let out = probe_raw(path, "packet=pos,flags", &[])?;
    Ok(out
        .lines()
        .filter_map(|l| {
            let (pos, flags) = l.split_once(',')?;
            flags.starts_with('K').then(|| pos.parse().ok()).flatten()
        })
        .collect())
}

/// PID d'un paquet TS (0 si octet de synchro invalide).
fn pid_of(packet: &[u8]) -> u16 {
    u16::from(packet[1] & 0x1f) << 8 | u16::from(packet[2])
}

/// Début de PES vidéo (PUSI sur le PID vidéo).
fn is_video_pes_start(packet: &[u8]) -> bool {
    packet[0] == 0x47 && packet[1] & 0x40 != 0 && pid_of(packet) == VIDEO_PID
}

/// Construit le fichier « coupé » : tables d'avant le premier PES vidéo, puis les paquets de
/// `[mid_first, mid_second)` alignés sur 188 octets, en démarrant sur un début de PES vidéo.
fn cut(ts: &[u8], mid_first: usize, mid_second: usize) -> anyhow::Result<Vec<u8>> {
    let packets: Vec<&[u8]> = ts
        .as_chunks::<TS_PACKET>()
        .0
        .iter()
        .map(<[u8; TS_PACKET]>::as_slice)
        .collect();
    let first_pes = packets
        .iter()
        .position(|p| is_video_pes_start(p))
        .context("aucun PES vidéo")?;
    let start = (mid_first / TS_PACKET..packets.len())
        .find(|&i| is_video_pes_start(packets[i]))
        .context("aucun PES vidéo après le milieu du 1er GOP")?;
    let end = (mid_second / TS_PACKET).min(packets.len());
    if start >= end || start <= first_pes {
        bail!("découpe incohérente : {start}..{end}");
    }
    Ok(packets[..first_pes]
        .iter()
        .chain(&packets[start..end])
        .flat_map(|p| p.iter().copied())
        .collect())
}

/// Fenêtre de découpe (octets) d'un fichier dérivé, selon ses caractéristiques, à partir des
/// positions des images clés de la source :
/// - `starts_mid_gop` : du milieu du 1er GOP au milieu du 2e ;
/// - `starts_at_cra` : du 2e point d'accès (1er CRA après l'IDR initiale) à la fin.
fn cut_window(e: &Entry, keys: &[usize], len: usize) -> anyhow::Result<(usize, usize)> {
    if e.has("starts_mid_gop") {
        Ok((
            usize::midpoint(keys[0], keys[1]),
            usize::midpoint(keys[1], keys[2]),
        ))
    } else if e.has("starts_at_cra") {
        Ok((keys[1], len))
    } else {
        bail!(
            "{} : découpe inconnue (starts_mid_gop ou starts_at_cra attendu)",
            e.name
        )
    }
}

fn make_cut(e: &Entry, source: &Path, dest: &Path) -> anyhow::Result<()> {
    let keys = keyframe_positions(source)?;
    if keys.len() < 3 {
        bail!("{} : moins de 3 images clés dans la source", e.name);
    }
    let data = std::fs::read(source)?;
    let (from, to) = cut_window(e, &keys, data.len())?;
    let bytes = cut(&data, from, to)?;
    std::fs::write(tmp_path(dest), bytes)?;
    Ok(())
}

fn make_big(e: &Entry, dest: &Path, dir: &Path) -> anyhow::Result<()> {
    let seg = dir.join("uhd_big_segment.ts");
    if !non_empty(&seg) {
        let mut seg_entry = e.clone();
        seg_entry.big = false;
        encode(&seg_entry, &seg)?;
        std::fs::rename(tmp_path(&seg), &seg)?;
    }
    let seg_size = std::fs::metadata(&seg)?.len();
    // Le démultiplexeur `concat` (et non `-stream_loop`) : en copie, `-stream_loop` laisse à
    // chaque raccord une cinquantaine d'images P/B sans leur image IDR, que FFmpeg ne sait pas
    // décoder, et ses boucles comptent 998 images au lieu de 1000.
    let list = tmp_path(&dir.join("uhd_big.concat.txt"));
    std::fs::write(
        &list,
        concat_list(&seg, BIG_TARGET_BYTES.div_ceil(seg_size)),
    )?;
    let result = run(Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "concat", "-safe", "0", "-i"])
        .arg(&list)
        .args(["-map", "0", "-c", "copy", "-f", "mpegts"])
        .arg(tmp_path(dest)));
    let _ = std::fs::remove_file(&list);
    result
}

/// `loop` : nombre de répétitions de la source (`frames` / images de la source), entier.
fn loop_times(e: &Entry, src_e: &Entry) -> anyhow::Result<u64> {
    if src_e.frames == 0 || !e.frames.is_multiple_of(src_e.frames) {
        bail!(
            "{} : {} images, pas un multiple des {} de {}",
            e.name,
            e.frames,
            src_e.frames,
            src_e.name
        );
    }
    Ok(u64::from(e.frames / src_e.frames))
}

/// `loop` : la source répétée bout à bout ([`loop_times`] fois) par le démultiplexeur `concat`, en
/// copie (raccords à horodatage continu, comme [`make_big`]), remultiplexée au débit constant
/// `muxrate`.
fn make_loop(e: &Entry, src_e: &Entry, source: &Path, dest: &Path) -> anyhow::Result<()> {
    let times = loop_times(e, src_e)?;
    let muxrate = e.muxrate.context("loop : `muxrate` attendu")?;
    let list = tmp_path(&dest.with_extension("concat.txt"));
    std::fs::write(&list, concat_list(source, times))?;
    let result = run(Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "concat", "-safe", "0", "-i"])
        .arg(&list)
        .args(["-map", "0", "-c", "copy", "-muxrate", &muxrate.to_string()])
        .args(["-f", "mpegts"])
        .arg(tmp_path(dest)));
    let _ = std::fs::remove_file(&list);
    result
}

/// Vrai si `n` images forment des boucles entières de `frames` images. Les fichiers générés avec
/// l'ancien `-stream_loop` en copie (998 images par boucle, raccords indécodables) échouent ici.
fn whole_loops(n: u64, frames: u32) -> bool {
    frames > 0 && n > 0 && n.is_multiple_of(u64::from(frames))
}

/// Liste du démultiplexeur `concat` de `FFmpeg` : `seg` répété `times` fois.
fn concat_list(seg: &Path, times: u64) -> String {
    let quoted = seg.display().to_string().replace('\'', "'\\''");
    let line = format!("file '{quoted}'\n");
    line.repeat(usize::try_from(times).unwrap_or(0))
}

fn non_empty(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.len() > 0)
}

/// Vérifie la présence de `ffmpeg`, `ffprobe` et des encodeurs nécessaires.
fn check_tools() -> anyhow::Result<()> {
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output()
        .context("ffmpeg introuvable : installer le paquet « ffmpeg » (voir BUILD.md)")?;
    let list = String::from_utf8_lossy(&out.stdout);
    for enc in ["libx264", "libx265", "mpeg2video"] {
        if !list.contains(enc) {
            bail!(
                "ffmpeg sans l'encodeur {enc} : installer un ffmpeg avec libx264 et libx265 (voir BUILD.md)"
            );
        }
    }
    Command::new("ffprobe")
        .arg("-version")
        .output()
        .context("ffprobe introuvable : installer le paquet « ffmpeg »")?;
    Ok(())
}

/// Entrée HLS (dossier de playlists et de segments, `hls`).
fn is_hls(e: &Entry) -> bool {
    matches!(recipe(e), Recipe::Hls | Recipe::HlsFaults)
}

/// Date du programme (`EXT-X-PROGRAM-DATE-TIME`) du 1er segment, défaut `daterange`.
const HLS_PDT_BASE: &str = "2026-01-01T00:00:00.000Z";

/// Découpe `[file.hls]` d'une entrée HLS.
fn hls_of(e: &Entry) -> anyhow::Result<&Hls> {
    e.hls
        .as_ref()
        .with_context(|| format!("{} : table [file.hls] attendue", e.name))
}

/// Dossier d'une entrée HLS : celui de sa playlist maître (`file`).
fn hls_dir(master: &Path) -> anyhow::Result<&Path> {
    master
        .parent()
        .context("playlist maître sans dossier parent")
}

/// Génère le dossier d'une entrée HLS dans `<dossier>.part`, le vérifie, puis le met en place
/// (un ancien dossier est remplacé).
fn generate_hls(
    e: &Entry,
    master: &Path,
    source_master: &Path,
    entries: &[Entry],
    dir: &Path,
) -> anyhow::Result<()> {
    let out = hls_dir(master)?;
    let part = tmp_path(out);
    if part.exists() {
        std::fs::remove_dir_all(&part)?;
    }
    std::fs::create_dir_all(&part)?;
    let name = master.file_name().context("playlist maître sans nom")?;
    let made = match recipe(e) {
        Recipe::Hls => make_hls(e, &part),
        _ => make_hls_faults(e, hls_dir(source_master)?, &part),
    }
    .and_then(|()| check(e, &part.join(name), entries, dir))
    .with_context(|| format!("génération de {}", e.name));
    if let Err(err) = made {
        let _ = std::fs::remove_dir_all(&part);
        return Err(err);
    }
    if out.exists() {
        std::fs::remove_dir_all(out)?;
    }
    std::fs::rename(&part, out)?;
    Ok(())
}

/// Encode une entrée HLS : `testsrc2` numéroté à la taille de chaque variante (même numéro
/// d'image dans toutes), une piste AAC (`sine`) multiplexée dans chaque variante, segments de
/// `segment_s` s coupés sur des images IDR (GOP de `gop` images, sans détection de scène) par le
/// muxeur `hls` de `FFmpeg` (`-var_stream_map`) ; puis réécriture des playlists d'une fenêtre
/// listée.
fn make_hls(e: &Entry, out: &Path) -> anyhow::Result<()> {
    let hls = hls_of(e)?;
    let n = e.variant.len();
    if n == 0 || e.variant[0].size != e.size {
        bail!("{} : 1re variante attendue, de la taille `size`", e.name);
    }
    let secs = hls.segments * hls.segment_s;
    if e.frames != secs * e.fps || e.gop != hls.segment_s * e.fps {
        bail!(
            "{} : `frames` = segments × durée × fps et `gop` = durée × fps attendus",
            e.name
        );
    }
    let mut graph = format!("[0:v]split={n}");
    for i in 0..n {
        let _ = write!(graph, "[s{i}]");
    }
    for (i, v) in e.variant.iter().enumerate() {
        let (w, h) = parse_dims(&v.size)?;
        let _ = write!(
            graph,
            ";[s{i}]scale={w}:{h},{}[v{i}]",
            code_filter(w, h, e.code_modulo, "yuv420p")
        );
        std::fs::create_dir_all(out.join(format!("v{i}")))?;
    }
    let mut cmd = Command::new("ffmpeg");
    cmd.current_dir(out)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!(
            "testsrc2=size={}:rate={}:duration={secs}",
            e.size, e.fps
        ))
        .args(["-f", "lavfi", "-i"])
        .arg(format!(
            "sine=frequency=1000:sample_rate=48000:duration={secs}"
        ))
        .args(["-filter_complex", &graph]);
    for i in 0..n {
        cmd.args(["-map", &format!("[v{i}]"), "-map", "1:a"]);
    }
    let gop = e.gop.to_string();
    cmd.args([
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-profile:v",
        "high",
        "-pix_fmt",
        "yuv420p",
        "-bf",
        &e.bframes.to_string(),
        "-g",
        &gop,
        "-keyint_min",
        &gop,
        "-sc_threshold",
        "0",
    ]);
    for (i, v) in e.variant.iter().enumerate() {
        cmd.args([&format!("-b:v:{i}"), &v.bitrate])
            .args([&format!("-maxrate:v:{i}"), &v.bitrate])
            .args([&format!("-bufsize:v:{i}"), &v.bitrate]);
    }
    let map: Vec<String> = (0..n).map(|i| format!("v:{i},a:{i}")).collect();
    cmd.args(["-c:a", "aac", "-b:a", "64k", "-ac", "2"])
        .args(["-f", "hls", "-hls_time", &hls.segment_s.to_string()])
        .args(["-hls_playlist_type", "vod"])
        .args(["-hls_segment_filename", "v%v/seg%d.ts"])
        .args(["-master_pl_name", "master.m3u8"])
        .args(["-var_stream_map", &map.join(" ")])
        .arg("v%v/index.m3u8");
    run(&mut cmd)?;
    if hls.listed.is_some() || hls.live {
        for i in 0..n {
            let path = out.join(format!("v{i}/index.m3u8"));
            let text = std::fs::read_to_string(&path)?;
            std::fs::write(&path, list_window(&text, hls.listed, hls.live)?)?;
        }
    }
    Ok(())
}

/// Segments d'une playlist média : (rang dans la liste, ligne `EXTINF`, ligne de l'URI).
fn media_segments(lines: &[String]) -> Vec<(usize, usize)> {
    let mut segs = Vec::new();
    let mut extinf = None;
    for (i, l) in lines.iter().enumerate() {
        if l.starts_with("#EXTINF:") {
            extinf = Some(i);
        } else if !l.is_empty()
            && !l.starts_with('#')
            && let Some(x) = extinf.take()
        {
            segs.push((x, i));
        }
    }
    segs
}

/// Playlist média réécrite pour ne lister que `listed` (`EXT-X-MEDIA-SEQUENCE` = premier), en
/// direct si `live` (ni type de playlist, ni fin de liste).
fn list_window(text: &str, listed: Option<[u32; 2]>, live: bool) -> anyhow::Result<String> {
    let lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let segs = media_segments(&lines);
    let [first, last] = listed.unwrap_or([0, u32::try_from(segs.len())?.saturating_sub(1)]);
    let (first, last) = (usize::try_from(first)?, usize::try_from(last)?);
    if first > last || last >= segs.len() {
        bail!("fenêtre {first}..={last} hors des {} segments", segs.len());
    }
    let mut out = String::new();
    for l in &lines[..segs[0].0] {
        if live && l.starts_with("#EXT-X-PLAYLIST-TYPE") {
            continue;
        }
        if l.starts_with("#EXT-X-MEDIA-SEQUENCE:") {
            let _ = writeln!(out, "#EXT-X-MEDIA-SEQUENCE:{first}");
        } else {
            out.push_str(l);
            out.push('\n');
        }
    }
    for &(x, u) in &segs[first..=last] {
        let _ = write!(out, "{}\n{}\n", lines[x], lines[u]);
    }
    if !live {
        out.push_str("#EXT-X-ENDLIST\n");
    }
    Ok(out)
}

/// Date ISO 8601 (UTC) `HLS_PDT_BASE` + `secs` secondes (moins d'une heure).
fn hls_date(secs: u32) -> String {
    format!("2026-01-01T00:{:02}:{:02}.000Z", secs / 60 % 60, secs % 60)
}

/// Ligne d'une playlist média avant laquelle insérer une balise « avant le segment `k` » :
/// l'`EXTINF` du segment, sinon (au-delà du dernier) la fin de liste ou la fin du texte.
fn tag_line(lines: &[String], segs: &[(usize, usize)], k: usize) -> usize {
    segs.get(k).map_or_else(
        || {
            lines
                .iter()
                .position(|l| l == "#EXT-X-ENDLIST")
                .unwrap_or(lines.len())
        },
        |s| s.0,
    )
}

/// Défauts `kind` de la variante `v` d'une entrée `hls_faults`.
fn hls_faults_of<'a>(e: &'a Entry, kind: &'a str, v: usize) -> impl Iterator<Item = &'a HlsFault> {
    e.hls_fault
        .iter()
        .filter(move |f| f.kind == kind && f.variant as usize == v)
}

/// PID de la vidéo et de l'audio des segments HLS écrits par `FFmpeg` (`-f hls`), et celui qui
/// remplace l'audio après un changement de PMT (`pid_change`, publicité insérée).
const HLS_VIDEO_PID: u16 = 0x100;
const HLS_AUDIO_PID: u16 = 0x101;
const HLS_AUDIO_PID2: u16 = 0x201;
/// PID des métadonnées temporisées ID3 ajoutées par le défaut `id3`.
const HLS_ID3_PID: u16 = 0x1F5;

/// PMT du programme 1 d'un segment HLS : H.264 et AAC (ADTS) aux PID donnés, plus, si `events`,
/// SCTE-35 (`registration_descriptor` « CUEI ») et ID3 (`metadata_descriptor` « ID3 »).
fn hls_event_pmt(version: u8, video: u16, audio: u16, events: bool) -> Vec<u8> {
    use ma_ts::testutil::descriptor;
    let cuei = descriptor(0x05, b"CUEI");
    let mut id3 = vec![0xFF, 0xFF];
    id3.extend(b"ID3 ");
    id3.push(0xFF);
    id3.extend(b"ID3 ");
    id3.extend([0x00, 0x0F]);
    let id3 = descriptor(0x26, &id3);
    let mut streams: Vec<(u8, u16, &[u8])> = vec![(0x1B, video, &[]), (0x0F, audio, &[])];
    if events {
        streams.push((0x86, SCTE35_PID, &cuei));
        streams.push((0x15, HLS_ID3_PID, &id3));
    }
    ma_ts::testutil::pmt(1, version, video, &[], &streams)
}

/// `ts` dont chaque PMT (PID `PMT_PID`, un paquet) est remplacée par `pmt`, compteurs de
/// continuité d'origine gardés (la suite de segments reste continue).
fn with_pmt(ts: &[u8], pmt: &[u8]) -> anyhow::Result<Vec<u8>> {
    let is_pmt = |p: &[u8]| (u16::from(p[1] & 0x1F) << 8 | u16::from(p[2])) == PMT_PID;
    let ccs: Vec<u8> = ts
        .as_chunks::<TS_PACKET>()
        .0
        .iter()
        .filter(|p| is_pmt(&p[..]))
        .map(|p| p[3] & 0x0F)
        .collect();
    let mut out =
        ma_ts::testutil::replace_psi(ts, PMT_PID, &[pmt.to_vec()]).map_err(anyhow::Error::msg)?;
    let mut pmts = out
        .as_chunks_mut::<TS_PACKET>()
        .0
        .iter_mut()
        .filter(|p| is_pmt(&p[..]));
    for cc in &ccs {
        let p = pmts.next().context("PMT réécrite sur plus de paquets")?;
        p[3] = (p[3] & 0xF0) | cc;
    }
    if pmts.next().is_some() {
        bail!("PMT réécrite sur plus de paquets que l'originale");
    }
    Ok(out)
}

/// Balise ID3v2.4 d'une trame `PRIV` d'horodatage Apple (`com.apple.streaming.transportStreamTimestamp`).
fn hls_id3_tag() -> Vec<u8> {
    let mut data = b"com.apple.streaming.transportStreamTimestamp\0".to_vec();
    data.extend([0, 0, 0, 0, 0, 0, 0, 1]);
    let mut frame = b"PRIV".to_vec();
    #[allow(clippy::cast_possible_truncation)]
    let n = data.len() as u32;
    frame.extend([0, 0, 0, u8::try_from(n).unwrap_or(0x7F)]);
    frame.extend([0, 0]);
    frame.extend(data);
    let mut tag = b"ID3".to_vec();
    tag.extend([4, 0, 0]);
    #[allow(clippy::cast_possible_truncation)]
    let len = frame.len() as u32;
    tag.extend([0, 0, (len >> 7 & 0x7F) as u8, (len & 0x7F) as u8]);
    tag.extend(frame);
    tag
}

/// Paquets `extra` insérés au milieu de `ts` (frontière de paquet).
fn insert_mid(ts: &[u8], extra: &[[u8; 188]]) -> Vec<u8> {
    let at = ts.len() / TS_PACKET / 2 * TS_PACKET;
    let mut out = ts[..at].to_vec();
    for p in extra {
        out.extend_from_slice(p);
    }
    out.extend_from_slice(&ts[at..]);
    out
}

/// Ajoute `by` (modulo 16) au `continuity_counter` de chaque paquet du `pid` : un saut de CC à la
/// tête de `ts`, régulier ensuite.
fn cc_shift(ts: &mut [u8], pid: u16, by: u8) {
    for p in ts.as_chunks_mut::<TS_PACKET>().0 {
        if p[0] == 0x47 && (u16::from(p[1] & 0x1F) << 8 | u16::from(p[2])) == pid {
            p[3] = (p[3] & 0xF0) | ((p[3] & 0x0F).wrapping_add(by) & 0x0F);
        }
    }
}

/// Change les PID des paquets selon `map` (`(ancien, nouveau)`).
fn remap_pids(ts: &mut [u8], map: &[(u16, u16)]) {
    for p in ts.as_chunks_mut::<TS_PACKET>().0 {
        let pid = u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]);
        if let Some(&(_, to)) = map.iter().find(|(from, _)| *from == pid) {
            #[allow(clippy::cast_possible_truncation)]
            {
                p[1] = (p[1] & 0xE0) | (to >> 8) as u8;
                p[2] = (to & 0xFF) as u8;
            }
        }
    }
}

/// PID présents dans un segment TS.
fn ts_pids(ts: &[u8]) -> std::collections::BTreeSet<u16> {
    ts.as_chunks::<TS_PACKET>()
        .0
        .iter()
        .map(|p| u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]))
        .collect()
}

/// Dérive une entrée `hls_faults` du dossier de sa source (copie, puis défauts dans l'ordre).
#[allow(clippy::too_many_lines)]
fn make_hls_faults(e: &Entry, source: &Path, out: &Path) -> anyhow::Result<()> {
    let hls = hls_of(e)?;
    for entry in walkdir::WalkDir::new(source) {
        let entry = entry?;
        let rel = entry.path().strip_prefix(source)?;
        let dest = out.join(rel);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&dest)?;
        } else {
            std::fs::copy(entry.path(), &dest)?;
        }
    }
    // Variantes dont la PMT déclare déjà les PID d'événements (SCTE-35, ID3).
    let mut evented: Vec<usize> = Vec::new();
    for f in &e.hls_fault {
        let vdir = out.join(format!("v{}", f.variant));
        let playlist = vdir.join("index.m3u8");
        let mut lines: Vec<String> = std::fs::read_to_string(&playlist)?
            .lines()
            .map(str::to_owned)
            .collect();
        let segs = media_segments(&lines);
        let seg = || -> anyhow::Result<usize> {
            let k = usize::try_from(f.segment.context("hls_fault : `segment` attendu")?)?;
            Ok(k)
        };
        let value = || f.value.context("hls_fault : `value` attendu");
        match f.kind.as_str() {
            "removed" => std::fs::remove_file(vdir.join(format!("seg{}.ts", seg()?)))?,
            "extinf" => {
                let at = segs.get(seg()?).context("hls_fault : segment absent")?.0;
                lines[at] = format!("#EXTINF:{:.6},", value()?);
            }
            "no_endlist" => lines.retain(|l| l != "#EXT-X-ENDLIST"),
            "daterange" => {
                let k = seg()?;
                let start = u32::try_from(k)? * hls.segment_s;
                let at = tag_line(&lines, &segs, k);
                lines.insert(
                    at,
                    format!(
                        "#EXT-X-DATERANGE:ID=\"m8a-{k}\",START-DATE=\"{}\",DURATION={:.1}",
                        hls_date(start),
                        value()?
                    ),
                );
                let first = tag_line(&lines, &segs, 0);
                lines.insert(first, format!("#EXT-X-PROGRAM-DATE-TIME:{HLS_PDT_BASE}"));
            }
            "cue_out" => {
                let at = tag_line(&lines, &segs, seg()?);
                lines.insert(at, format!("#EXT-X-CUE-OUT:DURATION={:.1}", value()?));
            }
            "cue_in" => {
                let at = tag_line(&lines, &segs, seg()?);
                lines.insert(at, "#EXT-X-CUE-IN".to_owned());
            }
            "shift" => {
                let ticks = value()?;
                for k in 0..hls.segments {
                    let path = vdir.join(format!("seg{k}.ts"));
                    if !path.exists() {
                        continue;
                    }
                    let mut ts = std::fs::read(&path)?;
                    #[allow(clippy::cast_possible_truncation)]
                    ma_testkit::shift_timestamps(&mut ts, ticks as i64);
                    std::fs::write(&path, ts)?;
                }
            }
            "cc_jump" => {
                let path = vdir.join(format!("seg{}.ts", seg()?));
                let mut ts = std::fs::read(&path)?;
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                cc_shift(&mut ts, HLS_VIDEO_PID, value()? as u8);
                std::fs::write(&path, ts)?;
            }
            "scte35" | "id3" => {
                let v = f.variant as usize;
                if !evented.contains(&v) {
                    evented.push(v);
                    for k in 0..hls.segments {
                        let path = vdir.join(format!("seg{k}.ts"));
                        if path.exists() {
                            let ts = std::fs::read(&path)?;
                            std::fs::write(
                                &path,
                                with_pmt(
                                    &ts,
                                    &hls_event_pmt(0, HLS_VIDEO_PID, HLS_AUDIO_PID, true),
                                )?,
                            )?;
                        }
                    }
                }
                let path = vdir.join(format!("seg{}.ts", seg()?));
                let ts = std::fs::read(&path)?;
                let ts = if f.kind == "scte35" {
                    insert_mid(
                        &ts,
                        &[ma_ts::testutil::packet(
                            SCTE35_PID,
                            true,
                            0,
                            None,
                            &splice_null_payload(),
                        )],
                    )
                } else {
                    let (_, pts) = first_video_packet(&path)?;
                    // Une seconde après la 1re image du segment (25 i/s : 25 images de 3 600 ticks).
                    #[allow(clippy::cast_sign_loss)]
                    let at = (pts + 90_000) as u64;
                    let pes =
                        ma_ts::testutil::pes_bytes_with_id(0xBD, Some(at), None, &hls_id3_tag(), 0);
                    insert_mid(
                        &ts,
                        &ma_ts::testutil::pes_packets(HLS_ID3_PID, 0, &pes, 184),
                    )
                };
                std::fs::write(&path, ts)?;
            }
            "pid_change" => {
                let from = seg()?;
                for k in from..usize::try_from(hls.segments)? {
                    let path = vdir.join(format!("seg{k}.ts"));
                    if !path.exists() {
                        continue;
                    }
                    let mut ts = std::fs::read(&path)?;
                    remap_pids(&mut ts, &[(HLS_AUDIO_PID, HLS_AUDIO_PID2)]);
                    std::fs::write(
                        &path,
                        with_pmt(&ts, &hls_event_pmt(1, HLS_VIDEO_PID, HLS_AUDIO_PID2, false))?,
                    )?;
                }
                let at = tag_line(&lines, &segs, from);
                lines.insert(at, "#EXT-X-DISCONTINUITY".to_owned());
            }
            other => bail!("{} : défaut HLS inconnu « {other} »", e.name),
        }
        let mut text = lines.join("\n");
        text.push('\n');
        std::fs::write(&playlist, text)?;
    }
    Ok(())
}

/// 1er paquet vidéo d'un segment : (drapeaux `ffprobe`, PTS en ticks à 90 kHz).
fn first_video_packet(seg: &Path) -> anyhow::Result<(String, i64)> {
    let line = probe(seg, "packet=flags,pts", &["-read_intervals", "%+#1"])?;
    let (pts, flags) = line
        .split_once(',')
        .with_context(|| format!("{} : paquet vidéo illisible ({line:?})", seg.display()))?;
    Ok((flags.to_owned(), pts.parse()?))
}

/// Vérifie un dossier HLS : playlist maître (une ligne par variante, à sa taille), playlists
/// médias (segments listés, séquence, fin de liste), segments sur le disque (chacun commence par
/// une image clé ; H.264 au profil et à la taille de la variante, piste AAC ; nombre d'images),
/// puis, pour `hls_faults`, chaque défaut face à la source.
#[allow(clippy::too_many_lines)]
fn verify_hls(e: &Entry, master: &Path, source: Option<&Path>) -> anyhow::Result<()> {
    let hls = hls_of(e)?;
    let dir = hls_dir(master)?;
    let text = std::fs::read_to_string(master)
        .with_context(|| format!("{} : playlist maître absente", e.name))?;
    let streams: Vec<&str> = text
        .lines()
        .filter(|l| l.starts_with("#EXT-X-STREAM-INF:"))
        .collect();
    if streams.len() != e.variant.len() {
        bail!(
            "{} : {} variantes dans la playlist maître au lieu de {}",
            e.name,
            streams.len(),
            e.variant.len()
        );
    }
    let fault = |kind: &'static str, v: usize| hls_faults_of(e, kind, v);
    for (v, (var, inf)) in e.variant.iter().zip(&streams).enumerate() {
        if !inf.contains(&format!("RESOLUTION={}", var.size)) {
            bail!(
                "{} : variante {v} ({inf}) sans RESOLUTION={}",
                e.name,
                var.size
            );
        }
        let vdir = dir.join(format!("v{v}"));
        let media = std::fs::read_to_string(vdir.join("index.m3u8"))?;
        let lines: Vec<String> = media.lines().map(str::to_owned).collect();
        let listed: Vec<String> = media_segments(&lines)
            .iter()
            .map(|&(_, u)| lines[u].clone())
            .collect();
        let [first, last] = hls.listed.unwrap_or([0, hls.segments - 1]);
        let want: Vec<String> = (first..=last).map(|k| format!("seg{k}.ts")).collect();
        if listed != want {
            bail!(
                "{} : variante {v} liste {listed:?} au lieu de {want:?}",
                e.name
            );
        }
        if !media.contains(&format!("#EXT-X-MEDIA-SEQUENCE:{first}\n")) {
            bail!(
                "{} : variante {v} sans EXT-X-MEDIA-SEQUENCE:{first}",
                e.name
            );
        }
        let ended = hls.live || fault("no_endlist", v).next().is_some();
        if media.contains("#EXT-X-ENDLIST") == ended {
            bail!("{} : variante {v}, fin de liste inattendue", e.name);
        }
        let removed: Vec<u32> = fault("removed", v).filter_map(|f| f.segment).collect();
        let mut frames = 0u32;
        for k in 0..hls.segments {
            let seg = vdir.join(format!("seg{k}.ts"));
            if removed.contains(&k) {
                if seg.exists() {
                    bail!("{} : seg{k}.ts de la variante {v} non retiré", e.name);
                }
                continue;
            }
            let (flags, _) = first_video_packet(&seg)?;
            if !flags.starts_with('K') {
                bail!(
                    "{} : seg{k}.ts de la variante {v} sans image clé en tête",
                    e.name
                );
            }
            if k == 0 {
                let cp = probe(&seg, "stream=codec_name,profile,width,height", &[])?;
                let want = format!("{},{},{}", e.codec, e.profile, var.size.replace('x', ","));
                if cp != want {
                    bail!("{} : variante {v} : {cp:?} au lieu de {want:?}", e.name);
                }
                let audio = Command::new("ffprobe")
                    .args(["-v", "error", "-select_streams", "a:0"])
                    .args(["-show_entries", "stream=codec_name", "-of", "csv=p=0"])
                    .arg(&seg)
                    .output()
                    .context("lancement de ffprobe")?;
                if !String::from_utf8_lossy(&audio.stdout).contains("aac") {
                    bail!("{} : variante {v} sans piste AAC", e.name);
                }
            }
            let n: u32 = probe(&seg, "stream=nb_read_packets", &["-count_packets"])?.parse()?;
            frames += n;
        }
        if removed.is_empty() && frames != e.frames {
            bail!(
                "{} : variante {v} : {frames} images au lieu de {}",
                e.name,
                e.frames
            );
        }
        for f in fault("extinf", v) {
            let want = format!("#EXTINF:{:.6},", f.value.unwrap_or_default());
            if !lines.contains(&want) {
                bail!("{} : variante {v} sans « {want} »", e.name);
            }
        }
        for (kind, tag) in [
            ("daterange", "#EXT-X-DATERANGE:"),
            ("cue_out", "#EXT-X-CUE-OUT:"),
            ("cue_in", "#EXT-X-CUE-IN"),
        ] {
            if fault(kind, v).next().is_some() && !media.contains(tag) {
                bail!("{} : variante {v} sans {tag}", e.name);
            }
        }
        for f in fault("cc_jump", v) {
            let k = f.segment.unwrap_or_default();
            let src = hls_dir(source.context("hls_faults : source attendue")?)?;
            let cc = |p: &Path| -> anyhow::Result<u8> {
                let ts = std::fs::read(p)?;
                ts.as_chunks::<TS_PACKET>()
                    .0
                    .iter()
                    .find(|p| (u16::from(p[1] & 0x1F) << 8 | u16::from(p[2])) == HLS_VIDEO_PID)
                    .map(|p| p[3] & 0x0F)
                    .context("aucun paquet vidéo")
            };
            let (a, b) = (
                cc(&src.join(format!("v{v}/seg{k}.ts")))?,
                cc(&vdir.join(format!("seg{k}.ts")))?,
            );
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let want = f.value.unwrap_or_default() as u8;
            if b.wrapping_sub(a) & 0x0F != want {
                bail!(
                    "{} : variante {v}, seg{k}.ts : CC décalé de {} au lieu de {want}",
                    e.name,
                    b.wrapping_sub(a) & 0x0F
                );
            }
        }
        for (kind, pid) in [("scte35", SCTE35_PID), ("id3", HLS_ID3_PID)] {
            for f in fault(kind, v) {
                let k = f.segment.unwrap_or_default();
                if !ts_pids(&std::fs::read(vdir.join(format!("seg{k}.ts")))?).contains(&pid) {
                    bail!(
                        "{} : variante {v}, seg{k}.ts sans paquet {kind} (PID {pid:#x})",
                        e.name
                    );
                }
            }
        }
        for f in fault("pid_change", v) {
            let k = f.segment.unwrap_or_default();
            let (before, after) = (
                ts_pids(&std::fs::read(
                    vdir.join(format!("seg{}.ts", k.saturating_sub(1))),
                )?),
                ts_pids(&std::fs::read(vdir.join(format!("seg{k}.ts")))?),
            );
            if !before.contains(&HLS_AUDIO_PID)
                || after.contains(&HLS_AUDIO_PID)
                || !after.contains(&HLS_AUDIO_PID2)
                || !after.contains(&HLS_VIDEO_PID)
            {
                bail!(
                    "{} : variante {v} : PID audio non changé au segment {k}",
                    e.name
                );
            }
            if !media.contains("#EXT-X-DISCONTINUITY\n") {
                bail!("{} : variante {v} sans EXT-X-DISCONTINUITY", e.name);
            }
        }
        for f in fault("shift", v) {
            let src = hls_dir(source.context("hls_faults : source attendue")?)?;
            let (_, a) = first_video_packet(&src.join(format!("v{v}/seg0.ts")))?;
            let (_, b) = first_video_packet(&vdir.join("seg0.ts"))?;
            #[allow(clippy::cast_possible_truncation)]
            let want = f.value.unwrap_or_default() as i64;
            if b - a != want {
                bail!(
                    "{} : variante {v} décalée de {} au lieu de {want}",
                    e.name,
                    b - a
                );
            }
        }
    }
    Ok(())
}

/// Recette de génération d'une entrée du manifeste.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Recipe {
    Dash,
    Bmff,
    Hls,
    HlsFaults,
    Inject,
    SyntaxError,
    TrBase,
    Cbr,
    RawEs,
    SizeChange,
    Repacketized(PacketFormat),
    LonePcr,
    ExtraStreams,
    Pes,
    Cut,
    Loop,
    Long,
    Big,
    RefMux,
    MptsTracks,
    TwoVideos,
    Tracks,
    Mpts,
    Bars,
    Afd,
    Conf,
    Timing,
    Encode,
}

/// Recette d'une entrée : dérivée (`derived_from`) ou générée.
fn recipe(e: &Entry) -> Recipe {
    if e.has("dash") {
        return Recipe::Dash;
    }
    if e.has("bmff") {
        return Recipe::Bmff;
    }
    if e.has("timing") {
        return Recipe::Timing;
    }
    if e.derived_from.is_some() {
        return if e.has("hls") {
            Recipe::HlsFaults
        } else if e.has("tr_injected") || e.has("tr_flood") {
            Recipe::Inject
        } else if e.has("syntax_error") {
            Recipe::SyntaxError
        } else if e.has("raw_es") {
            Recipe::RawEs
        } else if let Some(f) = packet_format(e) {
            Recipe::Repacketized(f)
        } else if e.has("lone_pcr") {
            Recipe::LonePcr
        } else if e.has("extra_streams") {
            Recipe::ExtraStreams
        } else if e.has("pes_split") || e.has("pes_grouped") {
            Recipe::Pes
        } else if e.has("loop") {
            Recipe::Loop
        } else {
            Recipe::Cut
        };
    }
    if e.has("hls") {
        Recipe::Hls
    } else if e.has("size_change") {
        Recipe::SizeChange
    } else if e.has("tr_base") {
        Recipe::TrBase
    } else if e.has("cbr") {
        Recipe::Cbr
    } else if e.has("long") {
        Recipe::Long
    } else if e.big {
        Recipe::Big
    } else if e.has("ref_mux") {
        Recipe::RefMux
    } else if e.has("two_videos") {
        Recipe::TwoVideos
    } else if e.has("tracks") && e.has("mpts") {
        Recipe::MptsTracks
    } else if e.has("tracks") {
        Recipe::Tracks
    } else if e.has("mpts") {
        Recipe::Mpts
    } else if e.has("bars") {
        Recipe::Bars
    } else if e.has("afd") {
        Recipe::Afd
    } else if e.has("conf") {
        Recipe::Conf
    } else {
        Recipe::Encode
    }
}

/// Vérification complète d'un fichier : celle de `verify`, puis celle de sa recette (empreinte et
/// tables de `ts_tr`, débits de `ts_cbr25`, injections et attendus des `tr_*`, PES réécrits).
fn check(e: &Entry, path: &Path, entries: &[Entry], dir: &Path) -> anyhow::Result<()> {
    if recipe(e) == Recipe::Bmff {
        return mp4::check(e, path, dir);
    }
    if recipe(e) == Recipe::Dash {
        return dash::check(e, path, dir);
    }
    let source = source_of(e, entries)?;
    let source_path = source.map(|s| dir.join(&s.file));
    if is_hls(e) {
        return verify_hls(e, path, source_path.as_deref());
    }
    verify(e, path)?;
    match (recipe(e), source, &source_path) {
        (Recipe::TrBase, ..) => verify_tr_base(e, path),
        (Recipe::Cbr, ..) => verify_cbr(e, path),
        (Recipe::Loop, ..) => {
            check_fingerprint(e, &std::fs::read(path)?)?;
            verify_cbr(e, path)
        }
        (Recipe::Inject, Some(src_e), Some(src)) => verify_injected(e, src_e, path, src),
        (Recipe::Pes, _, Some(src)) => verify_pes(e, path, src),
        (Recipe::SyntaxError, _, Some(src)) => verify_syntax_error(e, path, src),
        (Recipe::Bars, ..) => verify_bars(e, path),
        (Recipe::TwoVideos, ..) => verify_two_videos(e, path),
        (Recipe::Encode, ..) if e.codec == "mpeg2video" && e.has("open_gop") => {
            verify_open_gop_mpeg2(e, path)
        }
        (Recipe::Encode, ..) if e.has("intra_refresh") => verify_intra_refresh(e, path),
        (Recipe::Afd, ..) => verify_afd(e, path),
        (Recipe::Conf, ..) => conf::verify(e, path),
        (Recipe::Timing, ..) => timing::verify(e, path),
        _ => Ok(()),
    }
}

/// Fichiers revérifiés même déjà présents : `big` (génération longue, parfois interrompue), le
/// corpus TR 101 290 et les fichiers `syntax_error`, dont les attendus dépendent du contenu exact,
/// et le corpus de conformité, les dossiers HLS (un segment retiré à la main se voit), et les entrées ISO BMFF (empreintes et
/// pistes, vérification rapide).
fn recheck_present(e: &Entry) -> bool {
    e.big
        || is_hls(e)
        || matches!(
            recipe(e),
            Recipe::TrBase
                | Recipe::Cbr
                | Recipe::Inject
                | Recipe::SyntaxError
                // Couleurs de la 2e séquence ajoutées en M7 : une ancienne génération est refaite.
                | Recipe::SizeChange
                | Recipe::Conf
                | Recipe::Timing
                | Recipe::Bmff
                | Recipe::Dash
        )
}

/// Entrées retenues : toutes (`big` seulement avec `big`), ou celles de `only` (noms du
/// manifeste, `big` compris), dans l'ordre du manifeste.
fn selected<'a>(
    entries: &'a [Entry],
    big: bool,
    only: &[String],
) -> anyhow::Result<Vec<&'a Entry>> {
    if let Some(n) = only.iter().find(|n| !entries.iter().any(|e| &e.name == *n)) {
        bail!("{n} : inconnu du manifeste");
    }
    Ok(entries
        .iter()
        .filter(|e| {
            if only.is_empty() {
                big || !e.big
            } else {
                only.contains(&e.name)
            }
        })
        .collect())
}

/// Génère les fichiers manquants du corpus (ou ceux de `only`, dont les sources doivent être
/// présentes) ; renvoie les noms créés.
///
/// `update_fingerprints` : les entrées à `fingerprint` retenues (toutes calculées sur une sortie
/// d'encodeur, directe ou dérivée : `ts_tr`, `ts_cbr25`, `ts_cbr25_loop` avec `--big`, entrées
/// ISO BMFF) sont regénérées même présentes ; un écart d'empreinte est noté au lieu d'échouer, et
/// les empreintes notées sont réécrites dans `corpus/manifest.toml` une fois toute la génération
/// vérifiée (contrôles de structure, pistes, attendus TR 101 290). Rien n'est écrit en cas d'échec.
pub fn generate(
    root: &Path,
    big: bool,
    only: &[String],
    update_fingerprints: bool,
    out: Option<PathBuf>,
) -> anyhow::Result<Vec<String>> {
    if !update_fingerprints {
        return generate_in(root, big, only, false, out);
    }
    let (made, updates) = with_fingerprint_updates(|| generate_in(root, big, only, true, out));
    let created = made?;
    if updates.is_empty() {
        println!("empreintes : aucune à changer");
    } else {
        let path = root.join("corpus/manifest.toml");
        let text = std::fs::read_to_string(&path)?;
        std::fs::write(&path, rewrite_fingerprints(&text, &updates)?)?;
        let names: Vec<&str> = updates.keys().map(String::as_str).collect();
        println!(
            "empreintes réécrites dans {} : {}",
            path.display(),
            names.join(", ")
        );
    }
    Ok(created)
}

fn generate_in(
    root: &Path,
    big: bool,
    only: &[String],
    update_fingerprints: bool,
    out: Option<PathBuf>,
) -> anyhow::Result<Vec<String>> {
    let dir = corpus_dir(out);
    let entries = load_manifest(root)?;
    check_tools()?;
    std::fs::create_dir_all(&dir)?;
    let mut created = Vec::new();
    for e in selected(&entries, big, only)? {
        let dest = dir.join(&e.file);
        let force = update_fingerprints && e.fingerprint.is_some();
        if non_empty(&dest) && !force {
            if !recheck_present(e) || check(e, &dest, &entries, &dir).is_ok() {
                println!("    {} : déjà présent", e.name);
                continue;
            }
            println!(
                "    {} : présent mais invalide (ancienne génération ?)",
                e.name
            );
        }
        println!("    {} : génération", e.name);
        if recipe(e) == Recipe::Bmff {
            mp4::generate(e, &dest, &entries, &dir)
                .with_context(|| format!("génération de {}", e.name))?;
            created.push(e.name.clone());
            continue;
        }
        if recipe(e) == Recipe::Dash {
            dash::generate(e, &dest, &entries, &dir)
                .with_context(|| format!("génération de {}", e.name))?;
            created.push(e.name.clone());
            continue;
        }
        let src_e = source_of(e, &entries)?;
        let source = src_e.map_or_else(PathBuf::new, |s| dir.join(&s.file));
        if is_hls(e) {
            generate_hls(e, &dest, &source, &entries, &dir)?;
            created.push(e.name.clone());
            continue;
        }
        match recipe(e) {
            Recipe::Inject => {
                make_injected(e, src_e.context("injection sans source")?, &source, &dest)?;
            }
            Recipe::SyntaxError => make_syntax_error(e, &source, &dest)?,
            Recipe::TrBase => make_tr_base(e, &dest)?,
            Recipe::Cbr | Recipe::Encode => encode(e, &dest)?,
            Recipe::RawEs => make_raw_es(e, &source, &dest)?,
            Recipe::SizeChange => make_size_change(e, &dest)?,
            Recipe::Repacketized(f) => make_repacketized(f, &source, &dest)?,
            Recipe::LonePcr => make_lone_pcr(&source, &dest)?,
            Recipe::ExtraStreams => make_unsupported(&source, &dest)?,
            Recipe::Pes => make_pes(e, &source, &dest)?,
            Recipe::Cut => make_cut(e, &source, &dest)?,
            Recipe::Loop => make_loop(e, src_e.context("répétition sans source")?, &source, &dest)?,
            Recipe::Long => make_long(e, &dest)?,
            Recipe::Big => make_big(e, &dest, &dir)?,
            Recipe::RefMux => make_ref(e, &dest)?,
            Recipe::MptsTracks => make_mpts_tracks(e, &dest)?,
            Recipe::TwoVideos => make_two_videos(e, &dest)?,
            Recipe::Tracks => make_tracks(e, &dest)?,
            Recipe::Mpts => make_mpts(e, &dest)?,
            Recipe::Bars => make_bars(e, &dest)?,
            Recipe::Afd => make_afd(e, &dest)?,
            Recipe::Conf => conf::make(e, &dest)?,
            Recipe::Timing => timing::make(e, &source, &dest)?,
            Recipe::Hls | Recipe::HlsFaults => unreachable!("dossier HLS : generate_hls"),
            Recipe::Bmff => unreachable!("ISO BMFF : mp4::generate"),
            Recipe::Dash => unreachable!("DASH : dash::generate"),
        }
        let part = tmp_path(&dest);
        check(e, &part, &entries, &dir).with_context(|| format!("vérification de {}", e.name))?;
        std::fs::rename(&part, &dest)?;
        created.push(e.name.clone());
    }
    println!("corpus : {} ({} créé(s))", dir.display(), created.len());
    Ok(created)
}

/// Revérifie les fichiers présents du corpus (ou ceux de `only`) comme à la génération :
/// empreintes, pistes, structure. Un fichier absent est signalé et ignoré (sauf s'il est nommé
/// dans `only`) ; échoue si une vérification échoue.
pub fn check_present(root: &Path, only: &[String], out: Option<PathBuf>) -> anyhow::Result<()> {
    let dir = corpus_dir(out);
    let entries = load_manifest(root)?;
    check_tools()?;
    let mut failures = Vec::new();
    let mut checked = 0;
    for e in selected(&entries, true, only)? {
        let path = dir.join(&e.file);
        if !non_empty(&path) {
            if only.is_empty() {
                println!("    {} : absent", e.name);
            } else {
                failures.push(format!("{} : absent de {}", e.name, dir.display()));
            }
            continue;
        }
        checked += 1;
        match check(e, &path, &entries, &dir) {
            Ok(()) => println!("    {} : conforme", e.name),
            Err(err) => {
                println!("    {} : NON CONFORME", e.name);
                failures.push(format!("{} : {err:#}", e.name));
            }
        }
    }
    println!("corpus : {} ({checked} vérifié(s))", dir.display());
    if !failures.is_empty() {
        bail!("{}", failures.join("\n"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkt(pid: u16, pusi: bool, tag: u8) -> Vec<u8> {
        let mut p = vec![0u8; TS_PACKET];
        p[0] = 0x47;
        p[1] = u8::from(pusi) << 6 | (pid >> 8) as u8;
        p[2] = (pid & 0xff) as u8;
        p[3] = tag;
        p
    }

    #[test]
    fn whole_loops_rejects_stream_loop_files() {
        assert!(whole_loops(62_000, 1000));
        assert!(!whole_loops(61_878, 1000));
        assert!(!whole_loops(0, 1000));
        assert!(!whole_loops(1000, 0));
    }

    #[test]
    fn concat_list_repeats_the_segment_and_quotes_the_path() {
        assert_eq!(
            concat_list(Path::new("/c/it's.ts"), 2),
            "file '/c/it'\\''s.ts'\nfile '/c/it'\\''s.ts'\n"
        );
        assert_eq!(concat_list(Path::new("/c/a.ts"), 0), "");
    }

    #[test]
    fn loop_entries_repeat_their_source_a_whole_number_of_times() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        let find = |n: &str| entries.iter().find(|e| e.name == n).unwrap();
        let e = find("ts_cbr25_loop");
        let src = source_of(e, &entries).unwrap().unwrap();
        assert_eq!(
            (recipe(e), src.name.as_str(), e.big),
            (Recipe::Loop, "ts_cbr25", true)
        );
        assert_eq!(loop_times(e, src).unwrap(), 23);
        let mut odd = e.clone();
        odd.frames += 1;
        assert!(loop_times(&odd, src).is_err());
        // Rapport à 5 M : la recette de `tr_flood`, sur la source répétée.
        let flood = find("tr_flood_5m");
        assert_eq!((recipe(flood), flood.big), (Recipe::Inject, true));
        assert_eq!(
            source_of(flood, &entries).unwrap().unwrap().name,
            "ts_cbr25_loop"
        );
        assert_eq!(
            format!("{:?}", flood.inject),
            format!("{:?}", find("tr_flood").inject)
        );
    }

    #[test]
    fn hls_entries_have_their_recipes() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        let find = |n: &str| entries.iter().find(|e| e.name == n).unwrap();
        assert_eq!(recipe(find("hls_ts_ref")), Recipe::Hls);
        assert_eq!(recipe(find("hls_ts_window")), Recipe::Hls);
        assert_eq!(recipe(find("hls_ts_faults")), Recipe::HlsFaults);
        let w = find("hls_ts_window");
        let h = w.hls.as_ref().unwrap();
        // 30 segments de 2 s sur le disque, 6 listés au milieu, en direct.
        assert_eq!(
            (h.segments, h.segment_s, h.listed, h.live),
            (30, 2, Some([12, 17]), true)
        );
        assert_eq!(w.frames, 30 * 2 * w.fps);
        assert_eq!(find("hls_ts_ref").variant.len(), 2);
    }

    /// Les entrées ISO BMFF (13 de M8b, 4 sources propres de M8c, 2 de M8e, 2 de M8f) : lues avec leurs pistes,
    /// recette connue, sources générées avant elles. Les fichiers fautifs de l'injecteur MP4
    /// (`mp4_injected`) sont exclus (tests `mp4_recipes_parse` et `mp4_injection_byte_identical`).
    #[test]
    fn bmff_entries_are_read_with_their_tracks() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        let bmff: Vec<&Entry> = entries
            .iter()
            .filter(|e| e.has("bmff") && !e.has("mp4_injected"))
            .collect();
        let names: Vec<&str> = bmff.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [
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
            ]
        );
        for e in &bmff {
            assert_eq!(recipe(e), Recipe::Bmff, "{}", e.name);
            assert!(!is_hls(e), "{}", e.name);
            assert!(mp4::kind(e).is_ok(), "{}", e.name);
            assert!(recheck_present(e), "{}", e.name);
            // 1re piste : la vidéo, `frames` échantillons.
            let v = &e.track[0];
            assert_eq!(
                (v.handler.as_str(), v.samples),
                ("vide", e.frames),
                "{}",
                e.name
            );
            assert_eq!(v.codec, e.codec, "{}", e.name);
            // Fichiers construits : empreinte (sauf `big` et dossier HLS).
            assert_eq!(
                e.fingerprint.is_some(),
                !e.big && e.hls.is_none(),
                "{}",
                e.name
            );
            // Source générée avant l'entrée (ordre du manifeste).
            if let Some(src) = &e.derived_from {
                let at = |n: &str| entries.iter().position(|x| x.name == n).unwrap();
                assert!(at(src) < at(&e.name), "{}", e.name);
            }
        }
        let find = |n: &str| entries.iter().find(|e| e.name == n).unwrap();
        let big = find("mp4_trackid_big");
        assert_eq!(big.track[1].track_id, 70_000);
        let ac3: Vec<&str> = find("mp4_aac_ac3")
            .track
            .iter()
            .map(|t| t.codec.as_str())
            .collect();
        assert_eq!(ac3, ["h264", "aac", "ac3"]);
        assert_eq!(find("fmp4_evte").track[1].codec, "evte");
        assert_eq!(find("fmp4_emsg").emsg.len(), 3);
        assert_eq!(find("frag_lone").emsg.len(), 2);
        let frag = find("frag_lone").fragment.as_ref().unwrap();
        assert_eq!(frag.segment, find("frag_lone").file);
        let cmaf = find("hls_cmaf");
        assert_eq!(cmaf.variant[1].init.as_deref(), Some("v1/init_1.mp4"));
        assert!(
            cmaf.emsg
                .iter()
                .all(|m| m.variant == Some(0) && m.segment == Some(3))
        );
        assert_eq!(find("mp4_cenc").cenc.as_ref().unwrap().systems.len(), 3);
        // Une entrée inconnue des recettes est refusée.
        let mut odd = find("mp4_hevc").clone();
        odd.name = "mp4_inconnu".to_owned();
        assert!(mp4::kind(&odd).is_err());
    }

    /// `gen --update-fingerprints` : seules les lignes `fingerprint` des entrées nommées changent.
    #[test]
    fn fingerprints_are_rewritten_in_their_entry_only() {
        let text = "# fingerprint = \"x\" en commentaire\n[[file]]\nname = \"a\"\n\
                    fingerprint = \"fnv1a64:0000000000000001\"\n\n[[file.track]]\nname = \"b\"\n\n\
                    [[file]]\nname = \"b\"\nfile = \"b.ts\"\nfingerprint = \"fnv1a64:0000000000000002\"\n\
                    expected_bps = { 0x100 = 1 }\n";
        let mut up = BTreeMap::new();
        up.insert("b".to_owned(), "fnv1a64:00000000000000bb".to_owned());
        let out = rewrite_fingerprints(text, &up).unwrap();
        assert_eq!(
            out,
            text.replace("fnv1a64:0000000000000002", "fnv1a64:00000000000000bb")
        );
        // Entrée inconnue, ou sans `fingerprint` : refusé (rien n'est écrit à moitié).
        up.insert("c".to_owned(), "fnv1a64:00000000000000cc".to_owned());
        assert!(rewrite_fingerprints(text, &up).is_err());
        let mut none = BTreeMap::new();
        none.insert("a".to_owned(), "fnv1a64:00000000000000aa".to_owned());
        let bare = text.replace("fingerprint = \"fnv1a64:0000000000000001\"\n", "");
        assert!(rewrite_fingerprints(&bare, &none).is_err());
    }

    /// En mode relevé, un écart d'empreinte est noté (dernière valeur vue) au lieu d'échouer ;
    /// hors de ce mode, il échoue.
    #[test]
    fn fingerprint_mismatch_is_recorded_in_update_mode() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        let e = entries.iter().find(|e| e.name == "ts_tr").unwrap();
        assert!(check_fingerprint(e, b"autre contenu").is_err());
        let (r, map) = with_fingerprint_updates(|| check_fingerprint(e, b"autre contenu"));
        r.unwrap();
        let want = format!("fnv1a64:{:016x}", fnv1a64(b"autre contenu"));
        assert_eq!(map.get("ts_tr"), Some(&want));
        // Le mode ne survit pas à l'appel.
        assert!(check_fingerprint(e, b"autre contenu").is_err());
    }

    /// Les données des `emsg` du manifeste sont celles des recettes : section SCTE-35
    /// `splice_null` (sans `pointer_field`) ou balise ID3.
    #[test]
    fn emsg_data_in_the_manifest_is_the_recipe_payload() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        let mut n = 0;
        for e in &entries {
            for m in &e.emsg {
                let want = match m.scheme.as_str() {
                    mp4::SCHEME_SCTE35 => splice_null_payload()[1..].to_vec(),
                    mp4::SCHEME_ID3 => hls_id3_tag(),
                    other => panic!("{} : schéma {other}", e.name),
                };
                assert_eq!(mp4::hex(&m.data).unwrap(), want, "{}", e.name);
                n += 1;
            }
        }
        // 7 des entrées ISO BMFF, 2 de `dash_events` (M8d).
        assert_eq!(n, 7 + 2);
    }

    #[test]
    fn window_playlist_lists_only_its_segments() {
        let mut text = String::from(
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:0\n\
             #EXT-X-PLAYLIST-TYPE:VOD\n",
        );
        for k in 0..5 {
            let _ = write!(text, "#EXTINF:2.000000,\nseg{k}.ts\n");
        }
        text.push_str("#EXT-X-ENDLIST\n");
        let live = list_window(&text, Some([1, 3]), true).unwrap();
        assert_eq!(
            live,
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:1\n\
             #EXTINF:2.000000,\nseg1.ts\n#EXTINF:2.000000,\nseg2.ts\n#EXTINF:2.000000,\nseg3.ts\n"
        );
        let vod = list_window(&text, None, false).unwrap();
        assert_eq!(vod, text);
        assert!(list_window(&text, Some([3, 9]), true).is_err());
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let segs = media_segments(&lines);
        assert_eq!(segs.len(), 5);
        assert_eq!(tag_line(&lines, &segs, 0), 5);
        assert_eq!(tag_line(&lines, &segs, 5), lines.len() - 1);
        assert_eq!(hls_date(4), "2026-01-01T00:00:04.000Z");
        assert_eq!(hls_date(75), "2026-01-01T00:01:15.000Z");
    }

    #[test]
    fn manifest_in_repo_is_complete() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        // 79 entrées de M8b et des sources propres de M8c, 67 recettes de l'injecteur MP4 (M8c),
        // 11 entrées DASH (M8d).
        // 28 entrées de conformité vidéo (M8e).
        // 13 entrées de timing et de buffers (M8f).
        assert_eq!(entries.len(), 79 + 67 + 11 + 28 + 13);
        assert_eq!(entries.iter().filter(|e| e.has("timing")).count(), 13);
        assert_eq!(entries.iter().filter(|e| e.has("conf")).count(), 28);
        assert_eq!(entries.iter().filter(|e| e.has("dash")).count(), 11);
        assert_eq!(entries.iter().filter(|e| e.has("mp4_injected")).count(), 67);
        assert_eq!(entries.iter().filter(|e| e.big).count(), 5);
        for e in &entries {
            let kinds = [
                e.has("raw_es"),
                e.has("tracks") && !e.has("mpts") && !e.has("long"),
                e.has("long"),
                e.has("mpts") && !e.has("tracks"),
                e.big,
            ];
            assert!(kinds.iter().filter(|k| **k).count() <= 2, "{}", e.name);
        }
        assert!(
            entries
                .iter()
                .any(|e| e.name == "mpts_long" && e.big && e.frames == 90_000)
        );
        for e in &entries {
            assert_eq!(e.code_bits, 16, "{}", e.name);
            assert!(e.dims().is_ok(), "{}", e.name);
            assert!(encoder_args(e).is_ok(), "{}", e.name);
        }
    }

    #[test]
    fn repacketized_files_are_verified_without_ffprobe() {
        let dir = std::env::temp_dir().join(format!("ma-xtask-repack-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.ts");
        let ts: Vec<u8> = (0..10u8)
            .flat_map(|i| ma_ts::testutil::packet(0x100, false, i, None, &[i]))
            .collect();
        std::fs::write(&src, &ts).unwrap();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        for (name, f) in [
            ("ts204_h264", PacketFormat::Rs204),
            ("ts208_h264", PacketFormat::Ts208),
            ("tts_h264", PacketFormat::Tts192),
        ] {
            let e = entries.iter().find(|e| e.name == name).unwrap();
            assert_eq!(packet_format(e), Some(f));
            let dest = dir.join(format!("{name}.ts"));
            make_repacketized(f, &src, &dest).unwrap();
            let part = tmp_path(&dest);
            verify(e, &part).unwrap();
            assert_eq!(
                std::fs::metadata(&part).unwrap().len(),
                10 * f.size() as u64
            );
        }
        // Un fichier 188 n'est pas un 204.
        let e = entries.iter().find(|e| e.name == "ts204_h264").unwrap();
        assert!(verify(e, &src).is_err());
        let plain = entries
            .iter()
            .find(|e| e.name == "h264_720p_closed")
            .unwrap();
        assert_eq!(packet_format(plain), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn color_features_declare_matrix_and_range() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        let args = |name: &str| {
            let e = entries.iter().find(|e| e.name == name).unwrap();
            encoder_args(e).unwrap().join(" ")
        };
        let bt601 = args("h264_576p_bt601");
        assert!(bt601.contains("-colorspace smpte170m"), "{bt601}");
        assert!(!bt601.contains("-color_range"), "{bt601}");
        let full = args("h264_720p_full_range");
        assert!(full.contains("-colorspace smpte170m"), "{full}");
        assert!(full.contains("-color_range pc"), "{full}");
        for name in ["h264_720p_unspecified", "h264_720p_closed"] {
            let plain = args(name);
            assert!(
                !plain.contains("-colorspace") && !plain.contains("-color_range"),
                "{plain}"
            );
        }
        // ffprobe : valeurs attendues de `color_space` et `color_range` (`unknown` : non déclarée).
        let e = |name: &str| entries.iter().find(|e| e.name == name).unwrap();
        assert_eq!(
            expected_color(e("h264_576p_bt601")),
            Some(("smpte170m", "tv"))
        );
        assert_eq!(
            expected_color(e("h264_720p_full_range")),
            Some(("smpte170m", "pc"))
        );
        assert_eq!(
            expected_color(e("h264_720p_unspecified")),
            Some(("unknown", "unknown"))
        );
        assert_eq!(expected_color(e("h264_720p_closed")), None);
        // `h264_size_change` : 2e séquence en BT.709, plage pleine ; 1re sans couleurs déclarées.
        let sc = e("h264_size_change");
        let first = sequence_args(sc, 0).unwrap().join(" ");
        let second = sequence_args(sc, 1).unwrap().join(" ");
        assert!(
            !first.contains("-colorspace") && !first.contains("-color_range"),
            "{first}"
        );
        assert!(second.contains("-colorspace bt709"), "{second}");
        assert!(second.contains("-color_range pc"), "{second}");
        assert!(recheck_present(sc));
    }

    #[test]
    fn mpts_filters_start_each_program_at_its_offset() {
        let mut e: Entry = toml::from_str(
            "name = \"m\"\nfile = \"m.ts\"\ncodec = \"h264\"\nprofile = \"High\"\nsize = \"640x360\"\n\
             fps = 25\nframes = 50\ngop = 25\nbframes = 2\ncode_bits = 16\ncode_modulo = 65536\n\
             features = [\"mpts\"]\nbig = false\ncode_offsets = [0, 1000, 2000]\n",
        )
        .unwrap();
        let f = mpts_filters(&e).unwrap();
        assert!(f[0].contains("mod(N,65536)"), "{}", f[0]);
        assert!(f[1].contains("mod((N+1000),65536)"), "{}", f[1]);
        assert!(f[2].contains("mod((N+2000),65536)"), "{}", f[2]);
        // Sans `code_offsets` : les trois vidéos numérotées depuis 0.
        e.code_offsets.clear();
        assert!(
            mpts_filters(&e)
                .unwrap()
                .iter()
                .all(|f| f.contains("mod(N,65536)"))
        );
    }

    #[test]
    fn code_filter_uses_block_geometry() {
        let f = code_filter(1280, 720, 65536, "yuv420p10le");
        assert!(f.contains("lt(Y,30)"), "{f}");
        assert!(f.contains("lt(X,1280)"), "{f}");
        assert!(f.contains("floor(X/80)"), "{f}");
        assert!(f.contains("mod(N,65536)"), "{f}");
        assert!(f.ends_with("format=yuv420p10le"), "{f}");
        // 2e séquence d'un `size_change` : numérotation continuée.
        let g = code_filter_from(160, 120, 65536, "yuv420p", 10);
        assert!(g.contains("mod((N+10),65536)"), "{g}");
    }

    #[test]
    fn open_gop_flag_follows_features() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        let args = |n: &str| {
            encoder_args(entries.iter().find(|e| e.name == n).unwrap())
                .unwrap()
                .join(" ")
        };
        assert!(args("hevc_720p_open_gop").contains("open-gop=1"));
        assert!(args("hevc_720p_main10").contains("open-gop=0"));
        assert!(args("h264_720p_recovery").contains("open-gop=1"));
    }

    #[test]
    fn intra_refresh_and_afd_follow_features() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        let find = |n: &str| entries.iter().find(|e| e.name == n).unwrap();
        let args = |n: &str| encoder_args(find(n)).unwrap().join(" ");
        assert!(args("h264_360p_intra_refresh").contains("intra-refresh=1"));
        assert!(!args("h264_720p_closed").contains("intra-refresh"));
        assert_eq!(recipe(find("h264_360p_intra_refresh")), Recipe::Encode);
        let afd = find("h264_360p_afd");
        assert_eq!(
            (recipe(afd), afd.afd, afd.bframes),
            (Recipe::Afd, Some(10), 0)
        );
    }

    #[test]
    fn afd_sei_goes_before_the_first_slice_of_each_picture() {
        // AUD, SPS, PPS, IDR en deux tranches ; AUD, P.
        let es = [
            &[0, 0, 0, 1, 0x09, 0xF0][..],
            &[0, 0, 0, 1, 0x67, 0x64],
            &[0, 0, 0, 1, 0x68, 0xEE],
            &[0, 0, 1, 0x65, 0x88],
            &[0, 0, 1, 0x65, 0x99],
            &[0, 0, 0, 1, 0x09, 0xF0],
            &[0, 0, 1, 0x41, 0x9A],
        ]
        .concat();
        let sei = afd_sei(10);
        assert_eq!(
            sei,
            [
                0x06, 0x04, 0x09, 0xB5, 0x00, 0x31, b'D', b'T', b'G', b'1', 0x41, 0xFA, 0x80
            ]
        );
        let out = insert_before_pictures(&es, &sei);
        let types: Vec<u8> = annexb_units(&out)
            .into_iter()
            .filter_map(|(_, u)| h264_type(u))
            .collect();
        assert_eq!(types, [9, 7, 8, 6, 5, 5, 9, 6, 1]);
        // Le reste de l'ES est intact.
        assert_eq!(out.len(), es.len() + 2 * (4 + sei.len()));
    }

    /// SEI HDR de x265 : chaîne exacte du mastering P3-D65 et de la lumière.
    #[test]
    fn x265_hdr_params_written() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        let args = |n: &str| {
            let e = entries.iter().find(|e| e.name == n).unwrap();
            encoder_args(e).unwrap().join(" ")
        };
        let hdr10 = args("hevc_hdr10");
        assert!(
            hdr10.contains(
                "master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,50):max-cll=1000,400"
            ),
            "{hdr10}"
        );
        for s in [
            "-colorspace bt2020nc",
            "-color_primaries bt2020",
            "-color_trc smpte2084",
            "yuv420p10le",
        ] {
            assert!(hdr10.contains(s), "{s} : {hdr10}");
        }
        assert!(args("hevc_cll_incoherent").contains(":max-cll=400,1000"));
        let bare = args("hevc_pq_bare");
        assert!(bare.contains("smpte2084") && !bare.contains("max-cll"));
        assert!(args("hevc_hlg14_sei").contains(":atc-sei=18"));
        assert!(!args("hevc_720p_main10").contains("master-display"));
    }

    /// `clean = true` : aucun défaut injecté, déduit ou attendu, et une source elle aussi saine.
    #[test]
    fn clean_entries_have_no_injection() {
        const FAULTY: [&str; 6] = [
            "syntax_error",
            "tr_injected",
            "tr_flood",
            "mp4_injected",
            "hls_faults",
            "truncated",
        ];
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        let clean: Vec<&Entry> = entries.iter().filter(|e| e.clean).collect();
        assert!(clean.len() >= 50, "{}", clean.len());
        for e in clean {
            assert!(
                e.inject.is_empty() && e.mp4_edit.is_empty() && e.hls_fault.is_empty(),
                "{}",
                e.name
            );
            assert!(!FAULTY.iter().any(|f| e.has(f)), "{}", e.name);
            if let Some(src) = source_of(e, &entries).unwrap() {
                assert!(src.clean, "{} : source {}", e.name, src.name);
            }
        }
        // Une exception de timing n'a de sens que sur une entrée saine.
        for e in entries.iter().filter(|e| !e.timing_except.is_empty()) {
            assert!(e.clean, "{}", e.name);
        }
    }

    #[test]
    fn unknown_recipe_is_rejected() {
        let mut e = parse_manifest(include_str!("../../corpus/manifest.toml"))
            .unwrap()
            .remove(0);
        e.profile = "Baseline".into();
        assert!(encoder_args(&e).is_err());
    }

    #[test]
    fn cut_keeps_tables_and_starts_on_a_pes() {
        let mut ts = Vec::new();
        ts.extend(pkt(0, true, 0)); // PAT
        ts.extend(pkt(0x1000, true, 1)); // PMT
        ts.extend(pkt(VIDEO_PID, true, 2)); // PES 1
        ts.extend(pkt(VIDEO_PID, false, 3));
        ts.extend(pkt(VIDEO_PID, false, 4)); // milieu : continuation, à sauter
        ts.extend(pkt(VIDEO_PID, true, 5)); // PES 2 : début attendu
        ts.extend(pkt(VIDEO_PID, false, 6));
        ts.extend(pkt(VIDEO_PID, true, 7)); // hors fenêtre
        let out = cut(&ts, 4 * TS_PACKET + 10, 7 * TS_PACKET).unwrap();
        let tags: Vec<u8> = out.chunks(TS_PACKET).map(|p| p[3]).collect();
        assert_eq!(tags, vec![0, 1, 5, 6]);
    }

    #[test]
    fn cut_window_follows_features() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        let get = |n: &str| entries.iter().find(|e| e.name == n).unwrap();
        let keys = [0, 1000, 3000];
        assert_eq!(
            cut_window(get("hevc_720p_cut"), &keys, 5000).unwrap(),
            (500, 2000)
        );
        assert_eq!(
            cut_window(get("hevc_720p_open_gop_from_cra"), &keys, 5000).unwrap(),
            (1000, 5000)
        );
        assert!(cut_window(get("hevc_720p_main10"), &keys, 5000).is_err());
    }

    #[test]
    fn cut_rejects_inconsistent_window() {
        let mut ts = Vec::new();
        ts.extend(pkt(VIDEO_PID, true, 0));
        ts.extend(pkt(VIDEO_PID, true, 1));
        assert!(cut(&ts, 0, 0).is_err());
        assert!(cut(&ts[..TS_PACKET], 0, TS_PACKET).is_err());
        assert!(cut(&[], 0, 0).is_err());
    }

    #[test]
    fn corpus_dir_prefers_explicit_out() {
        assert_eq!(corpus_dir(Some("/x".into())), PathBuf::from("/x"));
    }

    #[test]
    fn splice_null_section_has_a_valid_crc() {
        let payload = splice_null_payload();
        assert_eq!(payload[0], 0, "pointer_field");
        assert_eq!(payload[1], 0xFC);
        let length = usize::from(payload[2] & 0x0F) << 8 | usize::from(payload[3]);
        assert_eq!(payload.len(), 1 + 3 + length);
        assert_eq!(ma_ts::crc32_mpeg2(&payload[1..]), 0);
    }

    #[test]
    fn reference_pmt_declares_the_five_streams_and_extras() {
        let section = ma_ts::testutil::section_of(&ref_pmt(PCR_PID, &[(0xEA, 0x104, vec![])]));
        let pmt = ma_ts::parse_pmt(&section).unwrap();
        assert_eq!(pmt.pcr_pid, PCR_PID);
        let pids: Vec<u16> = pmt.streams.iter().map(|s| s.pid).collect();
        assert_eq!(pids, vec![0x100, 0x101, 0x102, 0x103, 0x1F4, 0x104]);
    }

    #[test]
    fn tracks_pmt_declares_eight_streams() {
        let section = ma_ts::testutil::section_of(&tracks_pmt());
        let pmt = ma_ts::parse_pmt(&section).unwrap();
        let got: Vec<(u8, u16)> = pmt.streams.iter().map(|s| (s.stream_type, s.pid)).collect();
        assert_eq!(
            got,
            vec![
                (0x1B, 0x100),
                (0x03, 0x101),
                (0x81, 0x102),
                (0x11, 0x103),
                (0x06, 0x104),
                (0x06, 0x105),
                (0x86, 0x1F4),
                (0x05, 0x106)
            ]
        );
    }

    #[test]
    fn subtitle_pes_carries_pts_and_end_of_display_set() {
        let pes = subtitle_pes(123_456);
        let h = ma_ts::parse_pes_header(&pes).unwrap();
        assert_eq!(h.stream_id, 0xBD);
        assert_eq!(h.pts, Some(123_456));
        let body = &pes[h.header_len..];
        assert_eq!(
            &body[..2],
            &[0x20, 0x00],
            "data_identifier, subtitle_stream_id"
        );
        assert_eq!(body[2], 0x0F, "sync_byte");
        assert_eq!(body[3], 0x80, "end_of_display_set_segment");
        assert_eq!(body.last(), Some(&0xFF), "end_of_PES_data_field_marker");
        assert!(pes.len() <= 184);
    }

    #[test]
    fn teletext_pes_header_is_45_bytes() {
        for pts in [Some(90_000), None] {
            let pes = teletext_pes(pts);
            let h = ma_ts::parse_pes_header(&pes).unwrap();
            assert_eq!(h.header_len, 45);
            assert_eq!(h.pts, pts);
            assert_eq!(pes[45], 0x10, "data_identifier");
            assert_eq!((pes.len() - 46) % 46, 0, "unités de données de 46 octets");
            assert_eq!(usize::from(h.packet_length), pes.len() - 6);
        }
    }

    #[test]
    fn new_entries_use_their_expected_recipe() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        let of = |n: &str| recipe(entries.iter().find(|e| e.name == n).unwrap());
        assert_eq!(of("ts_tracks"), Recipe::Tracks);
        assert_eq!(of("ts_tracks_wrap"), Recipe::Tracks);
        assert_eq!(of("mpts_tracks"), Recipe::MptsTracks);
        assert_eq!(of("mpts_long"), Recipe::Long);
        for n in ["es_h264", "es_hevc", "es_mpeg2", "es_h264_bin"] {
            assert_eq!(of(n), Recipe::RawEs, "{n}");
        }
        assert_eq!(of("h264_size_change"), Recipe::SizeChange);
        assert_eq!(of("mpts_3prog"), Recipe::Mpts);
        assert_eq!(of("uhd_big"), Recipe::Big);
        assert_eq!(of("h264_720p_closed"), Recipe::Encode);
        assert_eq!(of("ts_tr"), Recipe::TrBase);
        assert_eq!(of("ts_cbr25"), Recipe::Cbr);
        for n in TR_INJECTED {
            assert_eq!(of(n), Recipe::Inject, "{n}");
        }
        for n in [
            "syn_sps_reserved",
            "syn_sps_forbidden",
            "syn_nal_truncated",
            "syn_ts_sps_reserved",
        ] {
            assert_eq!(of(n), Recipe::SyntaxError, "{n}");
        }
    }

    /// ES Annex B fait des unités données, codes de début de 4 octets.
    fn annexb(units: &[&[u8]]) -> Vec<u8> {
        units
            .iter()
            .flat_map(|u| [&[0u8, 0, 0, 1][..], u].concat())
            .collect()
    }

    #[test]
    fn annexb_units_drop_trailing_zeros() {
        let es = [
            annexb(&[&[0x67, 1, 2], &[0x68, 0xEE]]),
            vec![0, 0, 1, 0x65, 0],
        ]
        .concat();
        let units: Vec<(usize, &[u8])> = annexb_units(&es);
        assert_eq!(
            units,
            [
                (4, &[0x67, 1, 2][..]),
                (11, &[0x68, 0xEE][..]),
                (16, &[0x65][..])
            ]
        );
        assert_eq!(annexb_units(&[1, 2, 3]), []);
    }

    #[test]
    fn sps_reserved_bits_are_set_in_every_sps() {
        let mut es = annexb(&[
            &[0x09, 0xF0],
            &[0x67, 0x64, 0x00, 0x1F],
            &[0x68, 0xEE],
            &[0x67, 0x64, 0x40, 0x1F],
        ]);
        let before = es.clone();
        let at = sps_reserved_es(&mut es);
        assert_eq!(at, [12, 26]);
        assert_eq!((es[12], es[26]), (0x03, 0x43));
        assert_eq!(es.len(), before.len());
        let changed = es.iter().zip(&before).filter(|(a, b)| a != b).count();
        assert_eq!(changed, 2);
    }

    #[test]
    fn first_pps_is_cut_to_three_bytes() {
        let pps: &[u8] = &[0x44, 0x01, 0xC0, 0x73, 0xC1, 0x89];
        let es = annexb(&[&[0x40, 0x01, 0x0C], pps, &[0x26, 0x01, 0xAF], pps]);
        let cut = truncate_first_pps(&es).unwrap();
        assert_eq!(
            cut,
            annexb(&[&[0x40, 0x01, 0x0C], &pps[..3], &[0x26, 0x01, 0xAF], pps])
        );
        assert!(truncate_first_pps(&annexb(&[&[0x40, 0x01]])).is_err());
    }

    #[test]
    fn sps_reserved_bits_are_set_inside_ts_packets() {
        use ma_ts::testutil::{packet, pes_bytes, pes_packets};
        // SPS coupé entre deux paquets juste avant son 3e octet ; PES de 2 images.
        let es = annexb(&[
            &[0x09, 0xF0],
            &[0x67, 0x64, 0x00, 0x1F, 0xAC],
            &[0x65, 0x88],
        ]);
        let pes = pes_bytes(Some(0), None, &es);
        let first = 14 + 4 + 2 + 4 + 2;
        let mut ts: Vec<u8> = pes_packets(VIDEO_PID, 0, &pes, first)
            .into_iter()
            .flatten()
            .collect();
        ts.extend(packet(0x101, false, 0, None, &[0x67; 184]));
        let before = ts.clone();
        let at = sps_reserved_ts(&mut ts).unwrap();
        assert_eq!(ts.len(), before.len());
        assert_eq!(at.len(), 1);
        // 3e octet du SPS : 1er octet utile du 2e paquet.
        assert_eq!(at[0] / TS_PACKET, 1);
        assert_eq!(ts[at[0]], 0x03);
        let changed = ts.iter().zip(&before).filter(|(a, b)| a != b).count();
        assert_eq!(changed, 1);
        let mut other = before[TS_PACKET * 2..].to_vec();
        assert!(sps_reserved_ts(&mut other).is_err());
    }

    /// Fichiers dérivés de `ts_tr` par l'injecteur.
    const TR_INJECTED: [&str; 9] = [
        "tr_sync",
        "tr_cc",
        "tr_psi",
        "tr_pid",
        "tr_tei",
        "tr_crc",
        "tr_pcr",
        "tr_pts",
        "tr_scrambled",
    ];

    #[test]
    fn injected_entries_are_consistent() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        let base = entries.iter().find(|e| e.name == "ts_tr").unwrap();
        assert_eq!(base.muxrate, Some(4_000_000));
        assert!(base.has("tr_base") && base.has("mpts"));
        for n in TR_INJECTED {
            let e = entries.iter().find(|e| e.name == n).unwrap();
            assert_eq!(e.derived_from.as_deref(), Some("ts_tr"), "{n}");
            assert_eq!(e.muxrate, base.muxrate, "{n}");
            assert!(!e.inject.is_empty(), "{n} : aucune injection");
            assert!(!e.expect.is_empty(), "{n} : aucun attendu");
            // Chaque cause désigne un attendu du même fichier.
            for x in &e.expect {
                if let Some(c) = &x.cause {
                    let (ind, at) = c.split_once('@').expect("cause « ind@paquet »");
                    let at: u64 = at.parse().expect("paquet de la cause");
                    assert!(
                        e.expect.iter().any(|y| y.ind == ind && y.packet == at),
                        "{n} : cause {c} absente des attendus"
                    );
                }
            }
        }
        let cbr = entries.iter().find(|e| e.name == "ts_cbr25").unwrap();
        assert_eq!(cbr.muxrate, Some(27_000_000));
        let bps = cbr.expected_bps.get("0x100").copied().unwrap();
        assert!((24_500_000..25_500_000).contains(&bps), "{bps}");
    }

    #[test]
    fn fingerprint_sees_a_section_rewritten_with_its_crc() {
        // Le CRC-32/MPEG-2 du fichier ne voit pas une section réécrite avec son CRC ; l'empreinte si.
        let a = [vec![0x55; 7], nit_section(), vec![0xAA; 9]].concat();
        let mut nit = nit_section();
        nit[1] &= !0x40;
        let n = nit.len();
        let crc = ma_ts::crc32_mpeg2(&nit[..n - 4]);
        nit[n - 4..].copy_from_slice(&crc.to_be_bytes());
        let b = [vec![0x55; 7], nit, vec![0xAA; 9]].concat();
        assert_eq!(ma_ts::crc32_mpeg2(&a), ma_ts::crc32_mpeg2(&b));
        assert_ne!(fnv1a64(&a), fnv1a64(&b));
        assert_eq!(fnv1a64(b""), 0xCBF2_9CE4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xAF63_DC4C_8601_EC8C);
    }

    #[test]
    fn tr_base_sections_have_valid_crc() {
        for (name, s, table_id) in [
            ("CAT", cat_section(), 0x01),
            ("NIT", nit_section(), 0x40),
            ("BAT", bat_section(), 0x4A),
            ("EIT", eit_pf_sections().remove(0), 0x4E),
            ("EIT suivant", eit_pf_sections().remove(1), 0x4E),
            ("TOT", tot_section(3), 0x73),
        ] {
            assert_eq!(s[0], table_id, "{name}");
            let length = usize::from(s[1] & 0x0F) << 8 | usize::from(s[2]);
            assert_eq!(s.len(), 3 + length, "{name}");
            assert_eq!(ma_ts::crc32_mpeg2(&s), 0, "{name} : CRC");
            assert!(s.len() <= 183, "{name} : tient dans un paquet");
            // Tables DVB : `reserved_future_use` à 1 après `section_syntax_indicator`.
            let dvb = table_id >= 0x40;
            assert_eq!(s[1] & 0x40 != 0, dvb, "{name} : octet 1 {:#04x}", s[1]);
        }
        // TOT et TDT : sections courtes (section_syntax_indicator = 0) ; la TDT n'a pas de CRC.
        assert_eq!(tot_section(0)[1] & 0x80, 0);
        let tdt = tdt_section(0);
        assert_eq!((tdt[0], tdt[1] & 0x80, tdt.len()), (0x70, 0, 8));
        // Heure UTC : MJD du 13/11/2026 puis 12:00:05 en BCD, 5 s après l'origine.
        assert_eq!(&tdt_section(5)[3..], &[0xEF, 0xAD, 0x12, 0x00, 0x05]);
        // Le PAT de la base annonce les deux programmes de FFmpeg.
        let si = tr_base_si_packets(53_300, 4_000_000);
        let pids: std::collections::BTreeSet<u16> = si.iter().map(|(_, p)| pid_of(p)).collect();
        assert_eq!(
            pids.into_iter().collect::<Vec<_>>(),
            vec![0x0001, 0x0010, 0x0011, 0x0012, 0x0014]
        );
        // TDT au paquet 1 001, TOT au 1 002 (synchro perdue de tr_sync).
        let tdt_tot: Vec<usize> = si
            .iter()
            .filter(|(_, p)| pid_of(p) == 0x0014)
            .map(|x| x.0)
            .take(2)
            .collect();
        assert_eq!(tdt_tot, vec![1_001, 1_001]);
        // Cadences : CAT toutes les 0,5 s, TOT et TDT toutes les 5 s, sur 20 s.
        let count = |pid: u16| si.iter().filter(|(_, p)| pid_of(p) == pid).count();
        assert_eq!(count(0x0001), 40);
        assert_eq!(count(0x0014), 8);
    }

    #[test]
    fn long_recipe_makes_six_programs_and_eighteen_streams() {
        // Échantillon court (250 images) de la recette de `mpts_long`.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut e = load_manifest(root)
            .unwrap()
            .into_iter()
            .find(|e| e.name == "mpts_long")
            .unwrap();
        e.frames = 250;
        let dir = std::env::temp_dir().join(format!("ma-xtask-long-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("long.ts");
        make_long(&e, &dest).unwrap();
        let part = tmp_path(&dest);
        let checked = verify_long(&e, &part);
        std::fs::remove_dir_all(&dir).unwrap();
        checked.unwrap();
    }

    #[test]
    fn tr_flood_is_in_the_manifest_with_expected_counts() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        let e = entries
            .iter()
            .find(|e| e.name == "tr_flood")
            .expect("tr_flood absent du manifeste");
        let src = source_of(e, &entries).unwrap().expect("tr_flood : source");
        assert_eq!(src.name, "ts_cbr25");
        assert!(src.fingerprint.is_some(), "source sans empreinte");
        assert_eq!(e.muxrate, src.muxrate);
        assert_eq!(recipe(e), Recipe::Inject);
        assert!(e.has("tr_flood") && !e.has("tr_injected"));
        // Un défaut de continuité tous les k paquets sur chaque PID d'ES (la vidéo seule).
        let pids: Vec<u16> = e
            .inject
            .iter()
            .map(|op| match *op {
                Inject::CcEvery {
                    pid,
                    every,
                    cc_shift,
                    ..
                } => {
                    assert!(every >= 2 && (2..=14).contains(&cc_shift), "{op:?}");
                    pid
                }
                ref other => panic!("tr_flood : opération inattendue {other:?}"),
            })
            .collect();
        assert_eq!(pids, [VIDEO_PID]);
        // Attendus en nombre (trop nombreux pour `[[file.expect]]`).
        assert_eq!(e.expect, []);
        let counts: Vec<(&str, u64)> = e
            .expect_count
            .iter()
            .map(|(k, &v)| (k.as_str(), v))
            .collect();
        assert_eq!(counts.len(), 1, "{counts:?}");
        assert_eq!(counts[0].0, "1.4");
        assert!(counts[0].1 >= 100_000, "{counts:?}");
    }

    #[test]
    fn flood_counts_are_compared_to_the_forecast() {
        let mut e = parse_manifest(include_str!("../../corpus/manifest.toml"))
            .unwrap()
            .into_iter()
            .find(|e| e.name == "tr_flood")
            .unwrap();
        // Un TS sans défaut : aucune occurrence prévue, le nombre du manifeste est refusé.
        let clean: Vec<u8> = (0u8..4)
            .flat_map(|cc| ma_ts::testutil::packet(VIDEO_PID, false, cc, None, &[0; 184]))
            .collect();
        assert!(check_expectations(&e, &clean).is_err());
        e.expect_count.clear();
        check_expectations(&e, &clean).unwrap();
    }

    #[test]
    fn gop_flags_are_read_from_the_video_pes() {
        // En-tête de GOP (00 00 01 B8) coupé entre deux paquets : time_code nul, closed_gop puis
        // broken_link dans le 4e octet.
        let pes = ma_ts::testutil::pes_bytes_with_id(
            0xE0,
            Some(90_000),
            None,
            &[
                0, 0, 1, 0xB3, 0, 0, 1, 0xB8, 0, 0, 0, 0x40, 0, 0, 1, 0xB8, 0, 0, 0, 0,
            ],
            0,
        );
        let cut = pes.len() - 14;
        let af = || Some(ma_ts::testutil::AfSpec::default());
        let mut ts = ma_ts::testutil::packet(VIDEO_PID, true, 0, af(), &pes[..cut]).to_vec();
        ts.extend(ma_ts::testutil::packet(
            VIDEO_PID,
            false,
            1,
            af(),
            &pes[cut..],
        ));
        assert_eq!(gop_closed_flags(&ts), [true, false]);
    }

    #[test]
    fn bars_zones_in_the_manifest_match_the_generator() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        let e = |name: &str| {
            entries
                .iter()
                .find(|e| e.name == name)
                .unwrap_or_else(|| panic!("{name} absent du manifeste"))
        };
        let (b8, b10, vbr) = (e("bars_8bit"), e("bars_10bit"), e("bars_vbr"));
        // `bars_vbr` (M8a, Tâche 9) : la mire 8 bits, sans `-muxrate` (feature `vbr`).
        assert!(vbr.has("vbr") && !b8.has("vbr") && !b10.has("vbr"));
        assert_eq!((&vbr.size, &vbr.zone), (&b8.size, &b8.zone));
        for b in [b8, b10, vbr] {
            assert!(b.has("bars") && b.has("lossless") && b.has("color_bt709"));
            assert_eq!(recipe(b), Recipe::Bars);
            assert_eq!(b.zone, bars_zones(b).unwrap(), "{}", b.name);
            let args = encoder_args(b).unwrap().join(" ");
            assert!(args.contains("lossless=1"), "{args}");
            assert!(!args.contains("-b:v"), "{args}");
            assert!(args.contains("-colorspace bt709"), "{args}");
            assert_eq!(expected_color(b), Some(("bt709", "tv")));
        }
        // Même mire : mêmes zones, valeurs 10 bits = valeurs 8 bits × 4 ; les huit barres à 75 %.
        assert_eq!(b8.size, b10.size);
        assert_eq!(b8.zone.len(), b10.zone.len());
        for (z8, z10) in b8.zone.iter().zip(&b10.zone) {
            assert_eq!((&z8.name, z8.rect, z8.rgb), (&z10.name, z10.rect, z10.rgb));
            assert_eq!(z8.yuv.map(|c| c * 4), z10.yuv);
            assert_eq!(z8.yuv_odd.map(|v| v.map(|c| c * 4)), z10.yuv_odd);
        }
        assert_eq!(b8.zone.iter().filter(|z| z.rgb.is_some()).count(), 8);
        assert!(
            b8.zone.iter().any(|z| z.name == "jaune"
                && z.yuv == [168, 44, 136]
                && z.rgb == Some([191, 191, 0]))
        );
        // Filtre : une expression par plan, aux valeurs de la profondeur.
        let f10 = bars_filter(b10).unwrap();
        assert!(
            f10.contains("format=yuv420p10le") && f10.contains("672"),
            "{f10}"
        );
    }

    #[test]
    fn mpeg2_open_gop_file_has_open_gops() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        let e = entries
            .iter()
            .find(|e| e.name == "mpeg2_576i_open")
            .expect("mpeg2_576i_open absent du manifeste");
        assert_eq!((e.codec.as_str(), e.bframes), ("mpeg2video", 2));
        assert!(e.has("open_gop") && !e.has("closed_gop"));
        assert!(!encoder_args(e).unwrap().join(" ").contains("cgop"));
        let closed = entries
            .iter()
            .find(|e| e.name == "mpeg2_576i_closed")
            .unwrap();
        assert!(encoder_args(closed).unwrap().join(" ").contains("+cgop"));
        // Le fichier généré : relit les en-têtes de GOP (au moins un `closed_gop = 0`).
        let path = corpus_dir(None).join(&e.file);
        let ts = std::fs::read(&path).unwrap_or_else(|err| {
            panic!("{} : {err} (lancer cargo xtask corpus gen)", path.display())
        });
        let flags = gop_closed_flags(&ts);
        assert!(flags.len() > 1, "{flags:?}");
        assert!(flags.contains(&false), "aucun GOP ouvert : {flags:?}");
    }
}
