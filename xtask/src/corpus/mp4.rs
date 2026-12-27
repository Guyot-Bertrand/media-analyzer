//! Corpus ISO BMFF (M8b, Tâche 3) : recettes et vérifications des entrées de feature `bmff`
//! (MP4, MOV, fMP4, CMAF, fragment seul, CENC, événements).
//!
//! Les fichiers sont produits par `FFmpeg` (sorties `bitexact`, fils d'encodage fixés) puis, au
//! besoin, réécrits ou construits par `ma_testkit::bmff`, le seul lien de `xtask` vers le BMFF.
//! Chaque outil externe a un délai ([`TOOL_LIMIT`]). La vérification ([`check`]) relit l'empreinte
//! du fichier construit (`fingerprint`), les pistes attendues (`[[file.track]]` : boîtes du fichier
//! et `ffprobe`) et la structure propre à chaque recette.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, bail};
use ma_core::Codec;
use std::sync::atomic::AtomicBool;

use ma_bmff::rates::{SlidingMax, avg_bitrate};
use ma_bmff::{FragmentReader, Limits, SampleBudget};
use ma_testkit::bmff::{
    self, BoxBuf, DefaultsIn, EmsgSpec, FourCc, Layout, Mp4Spec, PsshSpec, SampleEntrySpec,
    SampleSpec, TrackSpec,
};
use ma_testkit::bmff_edit::{self, BoxEdit, BoxSel};
use serde::Deserialize;

use super::{Entry, code_filter, codec_args, fnv1a64, non_empty, parse_dims, tmp_path};

/// Délai de chaque appel à `ffmpeg` / `ffprobe`.
const TOOL_LIMIT: Duration = Duration::from_secs(600);
/// Fils d'encodage fixés : la sortie de x264 dépend du nombre de fils, l'empreinte ne doit pas
/// dépendre de la machine.
pub(super) const ENCODE_THREADS: &str = "4";
/// Schémas des `emsg` du corpus.
pub(super) const SCHEME_SCTE35: &str = "urn:scte:scte35:2013:bin";
pub(super) const SCHEME_ID3: &str = "https://aomedia.org/emsg/ID3";

/// Piste attendue (`[[file.track]]`), dans l'ordre du `moov`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(clippy::struct_field_names)] // `track_id` : clé du manifeste
pub struct Track {
    pub track_id: u32,
    /// `handler_type` du `hdlr`.
    pub handler: String,
    /// Nom `ffprobe` du codec, ou format de l'entrée `stsd` s'il ne le connaît pas (`unknown`).
    pub codec: String,
    pub samples: u32,
}

/// Boîte `emsg` insérée (`[[file.emsg]]`) ; position : `fragment` (fMP4), `variant` + `segment`
/// (HLS CMAF) ou aucune (après le `styp` du fragment seul).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Emsg {
    pub fragment: Option<u32>,
    pub variant: Option<u32>,
    pub segment: Option<u32>,
    pub version: u8,
    pub scheme: String,
    pub value: String,
    pub timescale: u32,
    pub time: u64,
    pub duration: u32,
    pub id: u32,
    /// `message_data` en hexadécimal.
    pub data: String,
}

/// Chiffrement (`[file.cenc]`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cenc {
    pub scheme: String,
    pub kid: String,
    pub key: String,
    pub systems: Vec<String>,
}

/// Fragment seul (`[file.fragment]`) : le segment (`file`) et ses annexes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fragment {
    pub segment: String,
    pub init: String,
    pub bad_init: String,
}

/// Recette d'une entrée ISO BMFF, choisie par son nom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// Encodage `FFmpeg` direct (MP4 ou MOV).
    Encode,
    MovNoFtyp,
    Fmp4Ref,
    Fmp4Emsg,
    Fmp4Evte,
    Cenc,
    TrackIdBig,
    HlsCmaf,
    FragLone,
    /// Source remultiplexée en MP4 sans réencodage (`mp4_long`, `conf_level`,
    /// `h264_hrd_cbr_mp4`).
    Remux,
    /// Vidéo seule aux PTS irréguliers (`mp4_irregular_pts`, [`encode_irregular`]).
    Irregular,
    /// Sources propres de M8c (`mp4_decl`, `fmp4_decl`, `mp4_intra_refresh`, `mp4_open_gop`) :
    /// débits déclarés (`btrt`, `esds`) égaux aux débits mesurés ([`declare_rates`]).
    Decl,
    /// Fichiers fautifs de l'injecteur MP4 (feature `mp4_injected`, M8c `MP4.DECL.06`) : recette
    /// `mp4_edit` appliquée à la source par `ma_testkit::bmff_edit` ([`inject`]).
    Injected,
}

/// Recette de l'entrée `e` ; erreur pour un nom inconnu.
pub(super) fn kind(e: &Entry) -> anyhow::Result<Kind> {
    if e.has("mp4_injected") {
        return Ok(Kind::Injected);
    }
    Ok(match e.name.as_str() {
        "mp4_h264_aac" | "mp4_hevc" | "mp4_aac_ac3" | "mov_h264" => Kind::Encode,
        "mov_noftyp" => Kind::MovNoFtyp,
        "fmp4_ref" | "conf_level_frag" => Kind::Fmp4Ref,
        "fmp4_emsg" => Kind::Fmp4Emsg,
        "fmp4_evte" => Kind::Fmp4Evte,
        "mp4_cenc" => Kind::Cenc,
        "mp4_trackid_big" => Kind::TrackIdBig,
        "hls_cmaf" => Kind::HlsCmaf,
        "frag_lone" => Kind::FragLone,
        "mp4_long" | "conf_level" | "h264_hrd_cbr_mp4" => Kind::Remux,
        "mp4_irregular_pts" => Kind::Irregular,
        "mp4_decl" | "fmp4_decl" | "mp4_intra_refresh" | "mp4_open_gop" => Kind::Decl,
        other => bail!("{other} : pas de recette ISO BMFF"),
    })
}

/// Octets d'une chaîne hexadécimale.
pub(super) fn hex(s: &str) -> anyhow::Result<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        bail!("hexadécimal de longueur impaire : {s}");
    }
    (0..s.len())
        .step_by(2)
        .map(|i| {
            s.get(i..i + 2)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
                .with_context(|| format!("hexadécimal attendu : {s}"))
        })
        .collect()
}

/// Vrai si le chemin `p` a l'extension `ext` (casse ignorée).
fn has_ext(p: &str, ext: &str) -> bool {
    Path::new(p)
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case(ext))
}

/// Entrée MOV (muxeur `mov`).
fn is_mov(e: &Entry) -> bool {
    has_ext(&e.file, "mov")
}

/// Options de sortie déterministe (flux vidéo et audio).
pub(super) const BITEXACT: [&str; 8] = [
    "-fflags",
    "+bitexact",
    "-flags:v",
    "+bitexact",
    "-flags:a",
    "+bitexact",
    "-map_metadata",
    "-1",
];

/// Lance `cmd` (sortie capturée) dans [`TOOL_LIMIT`] ; erreur si l'outil échoue.
pub(super) fn run_tool(cmd: &mut Command) -> anyhow::Result<std::process::Output> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    let out = crate::proc::output_limited(&name, cmd, TOOL_LIMIT)?;
    if !out.status.success() {
        bail!(
            "échec de {name} ({}) : {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(out)
}

pub(super) fn ffmpeg() -> Command {
    let mut c = Command::new("ffmpeg");
    c.args(["-v", "error", "-y"]);
    c
}

// ---------------------------------------------------------------------------------------------
// Génération
// ---------------------------------------------------------------------------------------------

/// Source de l'entrée (`derived_from`), dans le dossier du corpus.
fn source_path(e: &Entry, entries: &[Entry], dir: &Path) -> anyhow::Result<PathBuf> {
    let src = super::source_of(e, entries)?
        .with_context(|| format!("{} : `derived_from` attendu", e.name))?;
    let path = dir.join(&src.file);
    if !non_empty(&path) {
        bail!("{} : source {} absente", e.name, src.name);
    }
    Ok(path)
}

/// Génère l'entrée `e` à `dest` (dossier pour `hls_cmaf`, plus les annexes de `frag_lone`) :
/// fichier écrit en `.part`, vérifié par [`check`], puis mis en place.
pub(super) fn generate(
    e: &Entry,
    dest: &Path,
    entries: &[Entry],
    dir: &Path,
) -> anyhow::Result<()> {
    match kind(e)? {
        Kind::HlsCmaf => return generate_hls_cmaf(e, dest, dir),
        Kind::Injected if e.mp4_target.is_some() => {
            return generate_injected_dir(e, entries, dir);
        }
        _ => {}
    }
    let part = tmp_path(dest);
    let made = make(e, &part, entries, dir).and_then(|()| check(e, &part, dir));
    if let Err(err) = made {
        let _ = std::fs::remove_file(&part);
        return Err(err);
    }
    std::fs::rename(&part, dest)?;
    Ok(())
}

fn make(e: &Entry, part: &Path, entries: &[Entry], dir: &Path) -> anyhow::Result<()> {
    match kind(e)? {
        Kind::Encode => encode(e, part),
        Kind::Irregular => encode_irregular(e, part),
        Kind::MovNoFtyp => {
            let mut b = std::fs::read(source_path(e, entries, dir)?)?;
            ftyp_to_free(&mut b)?;
            Ok(std::fs::write(part, b)?)
        }
        Kind::Fmp4Ref => remux_fragmented(
            &source_path(e, entries, dir)?,
            part,
            "frag_keyframe+empty_moov+delay_moov+default_base_moof+global_sidx",
        ),
        Kind::Fmp4Emsg => {
            remux_fragmented(
                &source_path(e, entries, dir)?,
                part,
                "frag_keyframe+empty_moov+delay_moov+default_base_moof+skip_trailer",
            )?;
            let mut b = std::fs::read(part)?;
            insert_fragment_emsgs(&mut b, &e.emsg)?;
            Ok(std::fs::write(part, b)?)
        }
        Kind::Fmp4Evte => {
            let es = std::fs::read(source_path(e, entries, dir)?)?;
            Ok(std::fs::write(part, build_evte(e, &es)?)?)
        }
        Kind::Cenc => make_cenc(e, &source_path(e, entries, dir)?, part),
        Kind::TrackIdBig => {
            let mut b = std::fs::read(source_path(e, entries, dir)?)?;
            let to = e.track.get(1).context("piste 2 attendue")?.track_id;
            if bmff::set_track_id(&mut b, 2, to) == 0 {
                bail!("piste 2 introuvable");
            }
            Ok(std::fs::write(part, b)?)
        }
        Kind::FragLone => make_frag_lone(e, part, entries, dir),
        Kind::Remux => run_tool(
            ffmpeg()
                .arg("-i")
                .arg(source_path(e, entries, dir)?)
                .args(["-map", "0", "-c", "copy"])
                .args(BITEXACT)
                .args(["-f", "mp4"])
                .arg(part),
        )
        .map(drop),
        Kind::Decl => make_decl(e, part, entries, dir),
        Kind::Injected => Ok(std::fs::write(part, inject(e, entries, dir)?)?),
        Kind::HlsCmaf => unreachable!("dossier : generate_hls_cmaf"),
    }
}

/// Encodage direct : `testsrc2` numéroté (codec et GOP de [`codec_args`]) et `sine` en AAC (et
/// en AC-3 pour `mp4_aac_ac3`), muxeur `mp4` ou `mov` selon l'extension.
fn encode(e: &Entry, part: &Path) -> anyhow::Result<()> {
    let (w, h) = e.dims()?;
    let secs = e.frames / e.fps;
    let mut cmd = ffmpeg();
    cmd.args(["-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size={w}x{h}:rate={}", e.fps))
        .args(["-f", "lavfi", "-i"])
        .arg(format!(
            "sine=frequency=1000:sample_rate=48000:duration={secs}"
        ))
        .args(["-frames:v", &e.frames.to_string(), "-vf"])
        .arg(code_filter(w, h, e.code_modulo, "yuv420p"))
        .args(codec_args(e)?)
        .args(["-threads", ENCODE_THREADS]);
    if e.codec == "hevc" {
        cmd.args(["-tag:v", "hvc1"]);
    }
    let ac3 = e.track.iter().any(|t| t.codec == "ac3");
    if ac3 {
        cmd.args(["-map", "0:v", "-map", "1:a", "-map", "1:a"])
            .args([
                "-c:a:0", "aac", "-b:a:0", "64k", "-c:a:1", "ac3", "-b:a:1", "192k",
            ]);
    } else {
        cmd.args(["-c:a", "aac", "-b:a", "64k"]);
    }
    let format = if is_mov(e) { "mov" } else { "mp4" };
    cmd.args(["-ac", "2"])
        .args(BITEXACT)
        .args(["-f", format])
        .arg(part);
    run_tool(&mut cmd).map(drop)
}

/// `testsrc2` numérotée dont l'image `n` paraît de 0 à 16 ms après `n` / `fps` (cinq retards en
/// alternance) : cadence variable, sans SEI de timing.
fn encode_irregular(e: &Entry, part: &Path) -> anyhow::Result<()> {
    let (w, h) = e.dims()?;
    let mut cmd = ffmpeg();
    cmd.args(["-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size={w}x{h}:rate={}", e.fps))
        .args(["-frames:v", &e.frames.to_string(), "-vf"])
        .arg(format!(
            "{},settb=1/90000,setpts='N*{}+360*mod(7*N,5)'",
            code_filter(w, h, e.code_modulo, "yuv420p"),
            90_000 / e.fps
        ))
        .args(["-fps_mode", "passthrough", "-enc_time_base", "1:90000"])
        .args(codec_args(e)?)
        .args(["-threads", ENCODE_THREADS])
        .args(["-video_track_timescale", "90000"])
        .args(BITEXACT)
        .args(["-f", "mp4"])
        .arg(part);
    run_tool(&mut cmd).map(drop)
}

/// `source` refragmenté sans réencodage (`-movflags flags`). Avec `delay_moov`, `FFmpeg` 6.1
/// garde la liste d'édition de la source dans l'init (sans, il la perd et ramène chaque piste à
/// 0) : vérifié par [`check_edit_lists`]. `FFmpeg` 6.1 écrit aussi
/// `mvhd.next_track_ID` = nombre de pistes (2 pour les pistes 1 et 2) : porté au plus grand
/// `track_ID` + 1 (`fix_next_track_id`), l'entrée doit être propre.
fn remux_fragmented(source: &Path, part: &Path, flags: &str) -> anyhow::Result<()> {
    run_tool(
        ffmpeg()
            .arg("-i")
            .arg(source)
            .args(["-map", "0", "-c", "copy"])
            .args(BITEXACT)
            .args(["-movflags", flags, "-f", "mp4"])
            .arg(part),
    )?;
    let mut b = std::fs::read(part)?;
    if bmff::fix_next_track_id(&mut b).is_some() {
        std::fs::write(part, b)?;
    }
    Ok(())
}

/// La 1re boîte, un `ftyp`, devient `free` (même taille).
fn ftyp_to_free(b: &mut [u8]) -> anyhow::Result<()> {
    match bmff::top_level(b).first() {
        Some(&(0, kind, _)) if kind == *b"ftyp" => {
            b[4..8].copy_from_slice(b"free");
            Ok(())
        }
        _ => bail!("ftyp attendu en tête"),
    }
}

/// Spécification d'écriture d'un `emsg` du manifeste.
pub(super) fn emsg_spec(m: &Emsg) -> anyhow::Result<EmsgSpec> {
    if ![SCHEME_SCTE35, SCHEME_ID3].contains(&m.scheme.as_str()) {
        bail!("emsg {} : schéma {} hors du corpus", m.id, m.scheme);
    }
    Ok(EmsgSpec {
        version: m.version,
        scheme: m.scheme.clone(),
        value: m.value.clone(),
        timescale: m.timescale,
        time: m.time,
        duration: m.duration,
        id: m.id,
        data: hex(&m.data)?,
        before_fragment: 0,
    })
}

/// Octets des `emsg` `list`, à la suite.
fn emsg_bytes<'a>(list: impl IntoIterator<Item = &'a Emsg>) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    for m in list {
        out.extend(bmff::emsg_box(&emsg_spec(m)?));
    }
    Ok(out)
}

/// Offset du `moof` de rang `k` (à partir de 0).
fn nth_moof(b: &[u8], k: u32) -> anyhow::Result<usize> {
    bmff::top_level(b)
        .into_iter()
        .filter(|t| t.1 == *b"moof")
        .nth(usize::try_from(k)?)
        .map(|t| t.0)
        .with_context(|| format!("pas de moof de rang {k}"))
}

/// fMP4 : chaque `emsg` inséré juste avant le `moof` de son rang (`insert_top`, offsets gardés),
/// dans l'ordre du manifeste. Le fichier ne doit avoir ni `sidx` ni `mfra`, que l'insertion ne
/// met pas à jour.
fn insert_fragment_emsgs(b: &mut Vec<u8>, list: &[Emsg]) -> anyhow::Result<()> {
    if bmff::top_level(b)
        .iter()
        .any(|t| t.1 == *b"sidx" || t.1 == *b"mfra")
    {
        bail!("sidx ou mfra présent : leurs offsets ne suivraient pas l'insertion");
    }
    for m in list {
        let k = m.fragment.context("emsg sans `fragment`")?;
        let at = nth_moof(b, k)?;
        bmff::insert_top(b, at, &emsg_bytes([m])?);
    }
    Ok(())
}

/// `emsg` `list` insérés juste après le `styp` en tête de `b` (avant le `sidx`, dont les
/// références partent de sa fin : rien à corriger).
fn insert_after_styp<'a>(
    b: &mut Vec<u8>,
    list: impl IntoIterator<Item = &'a Emsg>,
) -> anyhow::Result<()> {
    let styp = match bmff::top_level(b).first() {
        Some(&(0, kind, size)) if kind == *b"styp" => size,
        _ => bail!("styp attendu en tête du segment"),
    };
    let bytes = emsg_bytes(list)?;
    bmff::insert_top(b, styp, &bytes);
    Ok(())
}

/// Corps d'un `emib` (ISO/IEC 23001-18) : `presentation_time_delta` 0, durée, `id`, schéma,
/// valeur vide, `message_data`.
fn emib(duration: u32, id: u32, data: &[u8]) -> Vec<u8> {
    let mut b = BoxBuf::full(*b"emib", 0, 0);
    b.u32(0).i64(0).u32(duration).u32(id);
    b.bytes(SCHEME_SCTE35.as_bytes()).u8(0).u8(0).bytes(data);
    b.finish()
}

/// Période des `emib` de `fmp4_evte`, en ms (un `emeb` d'une demi-période entre deux).
const EVTE_PERIOD_MS: u32 = 2000;

/// `fmp4_evte` : vidéo de `es` (piste 1) et piste d'événements `evte` (piste 2), fragments de
/// `gop` images.
fn build_evte(e: &Entry, es: &[u8]) -> anyhow::Result<Vec<u8>> {
    let (w, h) = e.dims()?;
    let (config, samples) = bmff::es_samples(es, Codec::H264, 4, 512);
    let video = TrackSpec {
        track_id: 1,
        handler: *b"vide",
        timescale: 12_800,
        language: *b"und",
        entries: vec![SampleEntrySpec::Avc {
            config,
            width: u16::try_from(w)?,
            height: u16::try_from(h)?,
        }],
        samples,
        edits: Vec::new(),
        length_size: 4,
    };
    let scte = super::splice_null_payload()[1..].to_vec();
    let half = EVTE_PERIOD_MS / 2;
    let count = e.frames / e.fps * 1000 / half;
    let events = (0..count)
        .map(|k| SampleSpec {
            data: if k % 2 == 0 {
                emib(half, k / 2 + 1, &scte)
            } else {
                BoxBuf::new(*b"emeb").finish()
            },
            duration: half,
            cts: 0,
            sync: true,
            entry: 1,
        })
        .collect();
    let evte = TrackSpec {
        track_id: 2,
        handler: *b"meta",
        timescale: 1000,
        language: *b"und",
        entries: vec![SampleEntrySpec::Evte],
        samples: events,
        edits: Vec::new(),
        length_size: 4,
    };
    Ok(bmff::build(&Mp4Spec {
        ftyp: Some((*b"iso6", vec![*b"iso6", *b"mp41"])),
        movie_timescale: 1000,
        tracks: vec![video, evte],
        layout: Layout::Fragmented {
            samples_per_fragment: e.gop,
            sidx: false,
            styp: None,
            tfdt: true,
            one_track_per_fragment: false,
            defaults_in: DefaultsIn::Trun,
        },
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    }))
}

/// Identifiant de système DRM d'un `pssh`, par nom.
pub(super) fn system_id(name: &str) -> anyhow::Result<[u8; 16]> {
    let h = match name {
        "Widevine" => "edef8ba979d64acea3c827dcd51d21ed",
        "PlayReady" => "9a04f07998404286ab92e65be0885f95",
        "FairPlay" => "94ce86fb07ff4f43adb893d2fa968ca2",
        other => bail!("système {other} inconnu"),
    };
    hex(h)?
        .try_into()
        .map_err(|_| anyhow::anyhow!("identifiant de système sur 16 octets"))
}

/// Mode de chiffrement de `FFmpeg` pour un `scheme_type`.
pub(super) fn ffmpeg_scheme(scheme: &str) -> anyhow::Result<&'static str> {
    match scheme {
        "cenc" => Ok("cenc-aes-ctr"),
        other => bail!("schéma {other} non produit par FFmpeg"),
    }
}

/// `mp4_cenc` : source chiffrée par `FFmpeg` (`moov` en fin), puis un `pssh` par système ajouté
/// au `moov` (`append_to_moov` : rien ne le suit, aucun offset ne bouge).
fn make_cenc(e: &Entry, source: &Path, part: &Path) -> anyhow::Result<()> {
    let c = e.cenc.as_ref().context("[file.cenc] attendu")?;
    run_tool(
        ffmpeg()
            .arg("-i")
            .arg(source)
            .args(["-map", "0", "-c", "copy"])
            .args(BITEXACT)
            .args(["-encryption_scheme", ffmpeg_scheme(&c.scheme)?])
            .args(["-encryption_key", &c.key, "-encryption_kid", &c.kid])
            .args(["-f", "mp4"])
            .arg(part),
    )?;
    let mut b = std::fs::read(part)?;
    if bmff::top_level(&b).last().map(|t| t.1) != Some(*b"moov") {
        bail!("moov attendu en fin de fichier");
    }
    let kid: [u8; 16] = hex(&c.kid)?
        .try_into()
        .map_err(|_| anyhow::anyhow!("KID sur 16 octets attendu"))?;
    for s in &c.systems {
        let p = PsshSpec {
            system: system_id(s)?,
            kids: vec![kid],
        };
        bmff::append_to_moov(&mut b, &bmff::pssh_box(&p));
    }
    Ok(std::fs::write(part, b)?)
}

/// Dossier de travail d'une entrée (supprimé après usage).
fn work_dir(dir: &Path, e: &Entry) -> anyhow::Result<PathBuf> {
    let w = dir.join(format!("{}.work", e.name));
    if w.exists() {
        std::fs::remove_dir_all(&w)?;
    }
    std::fs::create_dir_all(&w)?;
    Ok(w)
}

/// Rang (à partir de 1, `$Number$` du muxeur `dash`) du segment gardé par `frag_lone`.
const FRAG_LONE_NUMBER: u32 = 3;

/// `frag_lone` : vidéo de la source découpée par le muxeur `dash`, segment [`FRAG_LONE_NUMBER`]
/// et son init ; `emsg` après le `styp` ; init incompatible tirée de `mp4_hevc` (piste passée au
/// `track_ID` 2). Les annexes sont écrites avant le segment (`part`).
fn make_frag_lone(e: &Entry, part: &Path, entries: &[Entry], dir: &Path) -> anyhow::Result<()> {
    let f = e.fragment.as_ref().context("[file.fragment] attendu")?;
    if f.segment != e.file {
        bail!("[file.fragment] segment = file attendu");
    }
    let source = source_path(e, entries, dir)?;
    let hevc = entries
        .iter()
        .find(|x| x.name == "mp4_hevc")
        .map(|x| dir.join(&x.file))
        .filter(|p| non_empty(p))
        .context("mp4_hevc absent : le générer avant frag_lone")?;
    let work = work_dir(dir, e)?;
    let result = (|| -> anyhow::Result<()> {
        run_tool(
            ffmpeg()
                .current_dir(&work)
                .arg("-i")
                .arg(&source)
                .args(["-map", "0:v", "-c", "copy"])
                .args(BITEXACT)
                .args(["-f", "dash", "-seg_duration", "2", "-single_file", "0"])
                .args([
                    "-init_seg_name",
                    "init.m4s",
                    "-media_seg_name",
                    "seg$Number$.m4s",
                ])
                .arg("out.mpd"),
        )?;
        let mut seg = std::fs::read(work.join(format!("seg{FRAG_LONE_NUMBER}.m4s")))?;
        insert_after_styp(&mut seg, &e.emsg)?;
        std::fs::copy(work.join("init.m4s"), dir.join(&f.init))?;
        // Init incompatible : vidéo HEVC fragmentée, `ftyp` + `moov` seulement.
        let hevc_frag = work.join("hevc.mp4");
        run_tool(
            ffmpeg()
                .arg("-i")
                .arg(&hevc)
                .args(["-map", "0:v", "-c", "copy", "-frames:v", "1"])
                .args(BITEXACT)
                .args(["-movflags", "frag_keyframe+empty_moov+default_base_moof"])
                .args(["-f", "mp4"])
                .arg(&hevc_frag),
        )?;
        let mut init = std::fs::read(&hevc_frag)?;
        let end = nth_moof(&init, 0)?;
        init.truncate(end);
        if bmff::set_track_id(&mut init, 1, 2) < 2 {
            bail!("init HEVC : tkhd et trex de la piste 1 attendus");
        }
        std::fs::write(dir.join(&f.bad_init), init)?;
        std::fs::write(part, seg)?;
        Ok(())
    })();
    std::fs::remove_dir_all(&work)?;
    result
}

/// `hls_cmaf` : dossier `<nom>.part` encodé, réécrit, vérifié, puis mis en place.
fn generate_hls_cmaf(e: &Entry, master: &Path, dir: &Path) -> anyhow::Result<()> {
    let out = master.parent().context("playlist maître sans dossier")?;
    let part = tmp_path(out);
    if part.exists() {
        std::fs::remove_dir_all(&part)?;
    }
    std::fs::create_dir_all(&part)?;
    let name = master.file_name().context("playlist maître sans nom")?;
    let made = make_hls_cmaf(e, &part).and_then(|()| check(e, &part.join(name), dir));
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

/// Segments écrits par variante.
fn hls_segments(e: &Entry) -> anyhow::Result<u32> {
    Ok(e.hls.as_ref().context("[file.hls] attendu")?.segments)
}

/// Encode `hls_cmaf` dans `out` (muxeur `hls` en fMP4, `-var_stream_map`), puis marques CMAF et
/// `emsg`.
fn make_hls_cmaf(e: &Entry, out: &Path) -> anyhow::Result<()> {
    let hls = e.hls.as_ref().context("[file.hls] attendu")?;
    let n = e.variant.len();
    let secs = hls.segments * hls.segment_s;
    if e.frames != secs * e.fps || e.gop != hls.segment_s * e.fps {
        bail!("`frames` = segments × durée × fps et `gop` = durée × fps attendus");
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
    let gop = e.gop.to_string();
    let mut cmd = ffmpeg();
    cmd.current_dir(out)
        .args(["-f", "lavfi", "-i"])
        .arg(format!(
            "testsrc2=size={}:rate={}:duration={secs}",
            e.size, e.fps
        ))
        .args(["-filter_complex", &graph]);
    for i in 0..n {
        cmd.args(["-map", &format!("[v{i}]")]);
    }
    cmd.args([
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-profile:v",
        "high",
    ])
    .args(["-pix_fmt", "yuv420p", "-bf", &e.bframes.to_string()])
    .args(["-g", &gop, "-keyint_min", &gop, "-sc_threshold", "0"])
    .arg("-force_key_frames")
    .arg(format!("expr:gte(t,n_forced*{})", hls.segment_s))
    .args(["-threads", ENCODE_THREADS]);
    for (i, v) in e.variant.iter().enumerate() {
        cmd.args([&format!("-b:v:{i}"), &v.bitrate])
            .args([&format!("-maxrate:v:{i}"), &v.bitrate])
            .args([&format!("-bufsize:v:{i}"), &v.bitrate]);
    }
    let map: Vec<String> = (0..n).map(|i| format!("v:{i}")).collect();
    cmd.args(BITEXACT)
        .args(["-f", "hls", "-hls_time", &hls.segment_s.to_string()])
        .args(["-hls_playlist_type", "vod", "-hls_segment_type", "fmp4"])
        .args(["-hls_fmp4_init_filename", "init.mp4"])
        .args(["-hls_segment_filename", "v%v/seg%d.m4s"])
        .args(["-master_pl_name", "master.m3u8"])
        .args(["-var_stream_map", &map.join(" ")])
        .arg("v%v/index.m3u8");
    run_tool(&mut cmd)?;
    for (i, v) in e.variant.iter().enumerate() {
        let init = out.join(v.init.as_deref().context("variante sans `init`")?);
        let b = std::fs::read(&init).with_context(|| format!("{} absent", init.display()))?;
        std::fs::write(&init, with_brand(&b, *b"cmfc")?)?;
        for k in 0..hls.segments {
            let path = out.join(format!("v{i}/seg{k}.m4s"));
            let mut seg = std::fs::read(&path)?;
            cmaf_styp(&mut seg)?;
            let here: Vec<&Emsg> = e
                .emsg
                .iter()
                .filter(|m| m.variant == u32::try_from(i).ok() && m.segment == Some(k))
                .collect();
            if !here.is_empty() {
                insert_after_styp(&mut seg, here)?;
            }
            std::fs::write(&path, seg)?;
        }
    }
    Ok(())
}

/// Marques d'un `ftyp`/`styp` : (majeure, compatibles).
fn brands(b: &[u8], at: usize, size: usize) -> (FourCc, Vec<FourCc>) {
    let four = |o: usize| -> FourCc { b[o..o + 4].try_into().unwrap_or([0; 4]) };
    let compat = (at + 16..at + size).step_by(4).map(four).collect();
    (four(at + 8), compat)
}

/// `ftyp`/`styp` de type `kind` avec ces marques (version mineure 0).
fn brand_box(kind: FourCc, major: FourCc, compat: &[FourCc]) -> Vec<u8> {
    let mut b = BoxBuf::new(kind);
    b.fourcc(major).u32(0);
    for c in compat {
        b.fourcc(*c);
    }
    b.finish()
}

/// Fichier d'init dont le `ftyp` de tête reçoit la marque compatible `brand` (réécrit si elle
/// manque ; l'init n'a aucun offset de données à corriger).
fn with_brand(b: &[u8], brand: FourCc) -> anyhow::Result<Vec<u8>> {
    let Some(&(0, kind, size)) = bmff::top_level(b).first() else {
        bail!("init vide");
    };
    if kind != *b"ftyp" {
        bail!("ftyp attendu en tête de l'init");
    }
    if bmff::top_level(b).iter().any(|t| t.1 == *b"mdat") {
        bail!("init à échantillons : offsets à corriger");
    }
    let (major, mut compat) = brands(b, 0, size);
    if compat.contains(&brand) {
        return Ok(b.to_vec());
    }
    compat.push(brand);
    let mut out = brand_box(*b"ftyp", major, &compat);
    out.extend_from_slice(&b[size..]);
    Ok(out)
}

/// Segment CMAF : `styp` `msdh` / (`msdh`, `cmfs`) en tête ; posé s'il manque, sinon sa 2e marque
/// compatible devient `cmfs` (même taille, rien ne bouge).
fn cmaf_styp(seg: &mut Vec<u8>) -> anyhow::Result<()> {
    match bmff::top_level(seg).first() {
        Some(&(0, kind, size)) if kind == *b"styp" => {
            let (_, compat) = brands(seg, 0, size);
            if !compat.contains(b"cmfs") {
                if compat.len() < 2 {
                    bail!("styp à moins de deux marques compatibles");
                }
                bmff::set_compatible_brand(seg, &[*b"styp"], 1, *b"cmfs");
            }
        }
        _ => bmff::insert_top(
            seg,
            0,
            &brand_box(*b"styp", *b"msdh", &[*b"msdh", *b"cmfs"]),
        ),
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Vérification
// ---------------------------------------------------------------------------------------------

/// Empreinte du fichier `path` égale à `fingerprint` (sans `fingerprint` : rien à vérifier, sauf
/// pour un fichier construit qui en attend une).
fn check_fingerprint(e: &Entry, path: &Path) -> anyhow::Result<()> {
    let Some(want) = e.fingerprint.as_deref() else {
        return Ok(());
    };
    let got = format!("fnv1a64:{:016x}", fnv1a64(&std::fs::read(path)?));
    if got != want {
        return super::fingerprint_differs(e, &got, want);
    }
    Ok(())
}

/// Vérification complète de l'entrée `e` au chemin `path` (fichier, ou playlist maître de
/// `hls_cmaf`), annexes lues dans `dir`.
pub(super) fn check(e: &Entry, path: &Path, dir: &Path) -> anyhow::Result<()> {
    let k = kind(e)?;
    if k == Kind::HlsCmaf {
        return check_hls_cmaf(e, path);
    }
    if k == Kind::Injected {
        return check_injected(e, path);
    }
    check_fingerprint(e, path)?;
    if k == Kind::FragLone {
        return check_frag_lone(e, path, dir);
    }
    let view = box_view(path)?;
    check_tracks(e, &view, path)?;
    let top: Vec<FourCc> = bmff::top_level(&view).iter().map(|t| t.1).collect();
    let count = |kind: &[u8; 4]| top.iter().filter(|t| *t == kind).count();
    match k {
        Kind::Encode if is_mov(e) => {
            let (major, _) = first_brands(&view)?;
            if major != *b"qt  " {
                bail!("ftyp `qt  ` attendu");
            }
        }
        Kind::Encode | Kind::TrackIdBig | Kind::Remux | Kind::Irregular => {
            if top.last() != Some(b"moov") {
                bail!("moov attendu en fin (FFmpeg sans +faststart)");
            }
        }
        Kind::MovNoFtyp => {
            if top.first() != Some(b"free") || count(b"ftyp") != 0 {
                bail!("free en tête et aucun ftyp attendus");
            }
        }
        Kind::Fmp4Ref => {
            if count(b"sidx") != e.track.len() || count(b"moof") == 0 {
                bail!("un sidx global par piste et des moof attendus ({top:?})");
            }
            check_edit_lists(e, &view)?;
        }
        Kind::Fmp4Emsg => {
            check_fragment_emsgs(e, &view)?;
            check_edit_lists(e, &view)?;
        }
        Kind::Fmp4Evte => {
            if count(b"moof") != usize::try_from(e.frames / e.gop)? {
                bail!("un moof par GOP attendu");
            }
        }
        Kind::Cenc => check_cenc(e, &view)?,
        Kind::Decl => check_decl(e, &view, path)?,
        Kind::HlsCmaf | Kind::FragLone | Kind::Injected => unreachable!(),
    }
    Ok(())
}

/// fMP4 refragmenté : une liste d'édition (`edts/elst`) par piste dans l'init (`delay_moov`).
fn check_edit_lists(e: &Entry, view: &[u8]) -> anyhow::Result<()> {
    let elst = bmff::find_boxes(view, &[*b"moov", *b"trak", *b"edts", *b"elst"]).len();
    if elst != e.track.len() {
        bail!("une liste d'édition par piste attendue dans l'init ({elst} trouvées)");
    }
    Ok(())
}

/// Octets lus pour les boîtes : le fichier entier, ou seulement son `moov` au-delà de 64 Mio
/// (fichier `big` non fragmenté).
fn box_view(path: &Path) -> anyhow::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    const WHOLE: u64 = 64 << 20;
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    if len <= WHOLE {
        let mut b = Vec::new();
        f.read_to_end(&mut b)?;
        return Ok(b);
    }
    let mut at = 0u64;
    while at + 8 <= len {
        let mut head = [0u8; 16];
        f.seek(SeekFrom::Start(at))?;
        f.read_exact(&mut head[..8])?;
        let mut size = u64::from(u32::from_be_bytes(head[..4].try_into()?));
        if size == 1 {
            f.read_exact(&mut head[8..])?;
            size = u64::from_be_bytes(head[8..].try_into()?);
        } else if size == 0 {
            size = len - at;
        }
        if size < 8 {
            bail!("{} : boîte illisible à {at}", path.display());
        }
        if head[4..8] == *b"moov" {
            let mut b = vec![0u8; usize::try_from(size)?];
            f.seek(SeekFrom::Start(at))?;
            f.read_exact(&mut b)?;
            return Ok(b);
        }
        at += size;
    }
    bail!("{} : pas de moov", path.display())
}

/// Marques du `ftyp` de tête.
fn first_brands(b: &[u8]) -> anyhow::Result<(FourCc, Vec<FourCc>)> {
    match bmff::top_level(b).first() {
        Some(&(0, kind, size)) if kind == *b"ftyp" => Ok(brands(b, 0, size)),
        _ => bail!("ftyp attendu en tête"),
    }
}

fn be32(b: &[u8], at: usize) -> anyhow::Result<u32> {
    Ok(u32::from_be_bytes(
        b.get(at..at + 4).context("boîte tronquée")?.try_into()?,
    ))
}

/// Début du corps de la boîte à `at` (en-tête compact ou `largesize`).
fn body(b: &[u8], at: usize) -> anyhow::Result<usize> {
    Ok(if be32(b, at)? == 1 { at + 16 } else { at + 8 })
}

/// Piste lue dans les boîtes : `track_ID`, `handler`, format de la 1re entrée `stsd`, nombre
/// d'échantillons (`stsz`, sinon somme des `trun` de ses `traf`).
#[derive(Debug, PartialEq, Eq)]
struct BoxTrack {
    track_id: u32,
    handler: FourCc,
    format: FourCc,
    samples: u64,
}

fn fourcc_at(b: &[u8], at: usize) -> anyhow::Result<FourCc> {
    Ok(b.get(at..at + 4).context("boîte tronquée")?.try_into()?)
}

/// Boîtes au chemin `path` sous la boîte `(o, size)` de type `path[0]`.
fn find_in(b: &[u8], (o, size): (usize, usize), path: &[FourCc]) -> Vec<(usize, usize)> {
    bmff::find_boxes(&b[o..o + size], path)
        .into_iter()
        .map(|(x, s)| (o + x, s))
        .collect()
}

fn box_tracks(b: &[u8]) -> anyhow::Result<Vec<BoxTrack>> {
    let mut out = Vec::new();
    for trak in bmff::find_boxes(b, &[*b"moov", *b"trak"]) {
        let one = |path: &[FourCc]| -> anyhow::Result<usize> {
            find_in(b, trak, path)
                .first()
                .map(|x| x.0)
                .with_context(|| format!("trak sans {path:?}"))
        };
        let tkhd = body(b, one(&[*b"trak", *b"tkhd"])?)?;
        let times = if b.get(tkhd) == Some(&1) { 16 } else { 8 };
        let hdlr = body(b, one(&[*b"trak", *b"mdia", *b"hdlr"])?)?;
        let stbl = [*b"trak", *b"mdia", *b"minf", *b"stbl"];
        let stsd = body(b, one(&[stbl[0], stbl[1], stbl[2], stbl[3], *b"stsd"])?)?;
        let sizes = body(b, one(&[stbl[0], stbl[1], stbl[2], stbl[3], *b"stsz"])?)?;
        out.push(BoxTrack {
            track_id: be32(b, tkhd + 4 + times)?,
            handler: fourcc_at(b, hdlr + 8)?,
            format: fourcc_at(b, stsd + 12)?,
            samples: u64::from(be32(b, sizes + 8)?),
        });
    }
    // Fragments : échantillons des `trun` de chaque `traf`, par `track_ID` du `tfhd`.
    for traf in bmff::find_boxes(b, &[*b"moof", *b"traf"]) {
        let tfhd = find_in(b, traf, &[*b"traf", *b"tfhd"])
            .first()
            .map(|x| x.0)
            .context("traf sans tfhd")?;
        let id = be32(b, body(b, tfhd)? + 4)?;
        let mut n = 0u64;
        for (trun, _) in find_in(b, traf, &[*b"traf", *b"trun"]) {
            n += u64::from(be32(b, body(b, trun)? + 4)?);
        }
        let t = out
            .iter_mut()
            .find(|t| t.track_id == id)
            .with_context(|| format!("traf de la piste {id} inconnue du moov"))?;
        t.samples += n;
    }
    Ok(out)
}

/// `mvhd.next_track_ID` au-delà de tout `track_ID` du `moov` (14496-12 §8.2.2.3) : une entrée
/// propre ne doit pas porter ce défaut.
fn check_next_track_id(view: &[u8]) -> anyhow::Result<()> {
    let next = bmff::next_track_id(view).context("mvhd illisible")?;
    let max = box_tracks(view)?
        .iter()
        .map(|t| t.track_id)
        .max()
        .unwrap_or(0);
    if next <= max {
        bail!("mvhd.next_track_ID {next} ne dépasse pas le track_ID {max}");
    }
    Ok(())
}

/// Flux vus par `ffprobe` : (`track_ID`, codec, paquets comptés).
fn probe_streams(path: &Path) -> anyhow::Result<Vec<(u32, String, u64)>> {
    let out = run_tool(
        Command::new("ffprobe")
            .args(["-v", "quiet", "-count_packets"])
            .args(["-show_entries", "stream=id,codec_name,nb_read_packets"])
            .args(["-of", "csv=p=0"])
            .arg(path),
    )?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut streams = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        // Champs dans l'ordre de ffprobe : codec_name, id, nb_read_packets.
        let f: Vec<&str> = line.trim().trim_end_matches(',').split(',').collect();
        let [codec, id, n] = f[..] else {
            bail!("sortie de ffprobe inattendue : {line}");
        };
        let id = u32::from_str_radix(id.trim_start_matches("0x"), 16)
            .with_context(|| format!("identifiant de flux {id}"))?;
        streams.push((id, codec.to_owned(), n.parse()?));
    }
    Ok(streams)
}

/// Pistes du manifeste égales à celles des boîtes de `view` (dans l'ordre du `moov`) et à celles
/// que `ffprobe` lit dans `probe_path` (un flux par piste ; pour un codec qu'il ne connaît pas,
/// `unknown`, comme `evte`, le format de l'entrée `stsd` en tient lieu).
fn check_tracks(e: &Entry, view: &[u8], probe_path: &Path) -> anyhow::Result<()> {
    check_next_track_id(view)?;
    let boxes = box_tracks(view)?;
    let got: Vec<(u32, String, u64)> = boxes
        .iter()
        .map(|t| {
            (
                t.track_id,
                String::from_utf8_lossy(&t.handler).into_owned(),
                t.samples,
            )
        })
        .collect();
    let want: Vec<(u32, String, u64)> = e
        .track
        .iter()
        .map(|t| (t.track_id, t.handler.clone(), u64::from(t.samples)))
        .collect();
    if got != want {
        bail!("pistes (track_ID, handler, échantillons) {got:?} au lieu de {want:?}");
    }
    // `ffprobe` : un flux par piste ; codec `unknown` (piste `evte`) : format de l'entrée `stsd`.
    let probed = probe_streams(probe_path)?;
    if probed.len() != e.track.len() {
        bail!(
            "ffprobe voit {} flux pour {} pistes",
            probed.len(),
            e.track.len()
        );
    }
    for (t, b) in e.track.iter().zip(&boxes) {
        let (_, codec, n) = probed
            .iter()
            .find(|p| p.0 == t.track_id)
            .with_context(|| format!("piste {} absente pour ffprobe", t.track_id))?;
        let codec = if codec == "unknown" {
            String::from_utf8_lossy(&b.format).into_owned()
        } else {
            codec.clone()
        };
        if codec != t.codec || *n != u64::from(t.samples) {
            bail!(
                "piste {} : ffprobe lit {codec} ({n} paquets) au lieu de {} ({})",
                t.track_id,
                t.codec,
                t.samples
            );
        }
    }
    Ok(())
}

/// `emsg` de `fmp4_emsg` : chacun juste avant le `moof` de son rang, octets égaux à ceux du
/// manifeste ; ni `sidx` ni `mfra`.
fn check_fragment_emsgs(e: &Entry, b: &[u8]) -> anyhow::Result<()> {
    let top = bmff::top_level(b);
    if top.iter().any(|t| t.1 == *b"sidx" || t.1 == *b"mfra") {
        bail!("ni sidx ni mfra attendus");
    }
    let emsgs: Vec<&(usize, FourCc, usize)> = top.iter().filter(|t| t.1 == *b"emsg").collect();
    if emsgs.len() != e.emsg.len() {
        bail!("{} emsg au lieu de {}", emsgs.len(), e.emsg.len());
    }
    for (m, (at, _, size)) in e.emsg.iter().zip(emsgs) {
        let next = nth_moof(b, m.fragment.context("emsg sans fragment")?)?;
        if at + size != next || b[*at..at + size] != emsg_bytes([m])? {
            bail!("emsg {} : absent devant le moof de son rang", m.id);
        }
    }
    Ok(())
}

/// `mp4_cenc` : entrée vidéo `encv`, `moov` en fin, un `pssh` par système, dans l'ordre.
fn check_cenc(e: &Entry, b: &[u8]) -> anyhow::Result<()> {
    let c = e.cenc.as_ref().context("[file.cenc] attendu")?;
    if bmff::top_level(b).last().map(|t| t.1) != Some(*b"moov") {
        bail!("moov attendu en fin");
    }
    let formats: Vec<FourCc> = box_tracks(b)?.iter().map(|t| t.format).collect();
    if formats.first() != Some(b"encv") {
        bail!("entrée vidéo encv attendue ({formats:?})");
    }
    let mut systems = Vec::new();
    for (o, _) in bmff::find_boxes(b, &[*b"moov", *b"pssh"]) {
        let p = body(b, o)? + 4;
        systems.push(b.get(p..p + 16).context("pssh tronqué")?.to_vec());
    }
    let want: Vec<Vec<u8>> = c
        .systems
        .iter()
        .map(|s| system_id(s).map(|x| x.to_vec()))
        .collect::<anyhow::Result<_>>()?;
    if systems != want {
        bail!("pssh : {} systèmes, pas ceux du manifeste", systems.len());
    }
    Ok(())
}

/// Fichier temporaire de vérification (supprimé au retour).
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Vérifie les pistes de `init` suivi de `segments` (fichier temporaire à côté de `near`).
fn check_concat_tracks(e: &Entry, near: &Path, parts: &[PathBuf]) -> anyhow::Result<()> {
    let mut all = Vec::new();
    for p in parts {
        all.extend(std::fs::read(p).with_context(|| format!("{} absent", p.display()))?);
    }
    let scratch = Scratch(tmp_path(&near.with_extension("check.mp4")));
    std::fs::write(&scratch.0, &all)?;
    check_tracks(e, &all, &scratch.0)
}

/// `frag_lone` : `styp`, deux `emsg` (ceux du manifeste), `sidx`, `moof`, `mdat` ; pistes de
/// l'init suivie du segment ; init incompatible : une piste HEVC de `track_ID` 2.
fn check_frag_lone(e: &Entry, path: &Path, dir: &Path) -> anyhow::Result<()> {
    let f = e.fragment.as_ref().context("[file.fragment] attendu")?;
    let seg = std::fs::read(path)?;
    let top: Vec<FourCc> = bmff::top_level(&seg).iter().map(|t| t.1).collect();
    if top != [*b"styp", *b"emsg", *b"emsg", *b"sidx", *b"moof", *b"mdat"] {
        bail!("styp, emsg, emsg, sidx, moof, mdat attendus ({top:?})");
    }
    let styp = bmff::top_level(&seg)[0].2;
    let want = emsg_bytes(&e.emsg)?;
    if seg.get(styp..styp + want.len()) != Some(&want[..]) {
        bail!("emsg du manifeste attendus après le styp");
    }
    check_concat_tracks(e, path, &[dir.join(&f.init), path.to_path_buf()])?;
    let bad =
        std::fs::read(dir.join(&f.bad_init)).with_context(|| format!("{} absent", f.bad_init))?;
    check_next_track_id(&bad).context("init incompatible")?;
    let tracks = box_tracks(&bad)?;
    if tracks.len() != 1
        || tracks[0].track_id != 2
        || tracks[0].format != *b"hvc1"
        || bmff::top_level(&bad).iter().any(|t| t.1 == *b"moof")
    {
        bail!("init incompatible : une piste hvc1 de track_ID 2, sans fragment, attendue");
    }
    Ok(())
}

/// `hls_cmaf` : playlists (`EXT-X-MAP` de l'init, `segments` segments), marque `cmfc` des inits,
/// `styp` CMAF de chaque segment, `emsg` après le `styp` de leur segment, pistes de chaque
/// variante (init suivie de ses segments).
fn check_hls_cmaf(e: &Entry, master: &Path) -> anyhow::Result<()> {
    let root = master.parent().context("playlist maître sans dossier")?;
    let segments = hls_segments(e)?;
    let text = std::fs::read_to_string(master)?;
    for (i, v) in e.variant.iter().enumerate() {
        if !text.contains(&format!("v{i}/index.m3u8")) {
            bail!("variante {i} absente de la playlist maître");
        }
        let init_rel = v.init.as_deref().context("variante sans `init`")?;
        let init_name = Path::new(init_rel)
            .file_name()
            .context("init sans nom")?
            .to_string_lossy()
            .into_owned();
        let media = std::fs::read_to_string(root.join(format!("v{i}/index.m3u8")))?;
        if !media.contains(&format!("#EXT-X-MAP:URI=\"{init_name}\"")) {
            bail!("variante {i} : EXT-X-MAP vers {init_name} attendu");
        }
        let listed = media.lines().filter(|l| has_ext(l, "m4s")).count();
        if listed != usize::try_from(segments)? {
            bail!("variante {i} : {listed} segments listés au lieu de {segments}");
        }
        let init = root.join(init_rel);
        let (_, compat) = first_brands(&std::fs::read(&init)?)?;
        if !compat.contains(b"cmfc") {
            bail!("variante {i} : marque cmfc absente de l'init");
        }
        let mut parts = vec![init];
        for k in 0..segments {
            let path = root.join(format!("v{i}/seg{k}.m4s"));
            let seg = std::fs::read(&path).with_context(|| format!("{} absent", path.display()))?;
            let top = bmff::top_level(&seg);
            let Some(&(0, kind, size)) = top.first() else {
                bail!("segment {k} vide");
            };
            let (major, compat) = brands(&seg, 0, size);
            if kind != *b"styp" || major != *b"msdh" || !compat.contains(b"cmfs") {
                bail!("variante {i}, segment {k} : styp msdh / cmfs attendu en tête");
            }
            let here: Vec<&Emsg> = e
                .emsg
                .iter()
                .filter(|m| m.variant == u32::try_from(i).ok() && m.segment == Some(k))
                .collect();
            let want = emsg_bytes(here.iter().copied())?;
            let n = top.iter().filter(|t| t.1 == *b"emsg").count();
            if n != here.len() || seg.get(size..size + want.len()) != Some(&want[..]) {
                bail!("variante {i}, segment {k} : emsg du manifeste attendus après le styp");
            }
            parts.push(path);
        }
        check_concat_tracks(e, &root.join(format!("v{i}/all")), &parts)
            .with_context(|| format!("variante {i}"))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Sources propres de M8c
// ---------------------------------------------------------------------------------------------

/// `-movflags` de `fmp4_decl`.
const DECL_FRAGMENT_FLAGS: &str = "frag_keyframe+empty_moov+default_base_moof+global_sidx";

/// Sources propres de M8c : `mp4_decl` encodé ([`encode_decl`]), `fmp4_decl` refragmenté sans
/// réencodage, `mp4_intra_refresh` et `mp4_open_gop` remultiplexés de leur TS (`-c copy`) ; puis
/// débits déclarés égaux aux débits mesurés ([`declare_rates`]).
fn make_decl(e: &Entry, part: &Path, entries: &[Entry], dir: &Path) -> anyhow::Result<()> {
    match e.name.as_str() {
        "mp4_decl" => encode_decl(e, part)?,
        "fmp4_decl" => {
            remux_fragmented(&source_path(e, entries, dir)?, part, DECL_FRAGMENT_FLAGS)?;
        }
        _ => {
            run_tool(
                ffmpeg()
                    .arg("-i")
                    .arg(source_path(e, entries, dir)?)
                    .args(["-map", "0", "-c", "copy"])
                    .args(BITEXACT)
                    .args(["-f", "mp4"])
                    .arg(part),
            )?;
        }
    }
    let b = std::fs::read(part)?;
    std::fs::write(part, declare_rates(&b)?)?;
    Ok(())
}

/// `mp4_decl` : `testsrc2` numérotée, libx264 High (`-bf`, `-g` du manifeste, sans coupure de
/// scène), SPS/PPS répétés dans le flux (`repeat-headers=1`), `fixed_frame_rate_flag` à 1
/// (`force-cfr=1` : la fréquence du VUI se compare à la durée des échantillons, M8c Tâche 3),
/// SAR 1:1, couleurs BT.709 en plage limitée ; AAC 48 kHz 128 kb/s ; `moov` en tête
/// (`+faststart`, toute modification du `moov` décale les données : cas exigeant pour
/// l'injecteur).
fn encode_decl(e: &Entry, part: &Path) -> anyhow::Result<()> {
    let (w, h) = e.dims()?;
    let secs = e.frames / e.fps;
    let gop = e.gop.to_string();
    let mut cmd = ffmpeg();
    cmd.args(["-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size={w}x{h}:rate={}", e.fps))
        .args(["-f", "lavfi", "-i"])
        .arg(format!(
            "sine=frequency=1000:sample_rate=48000:duration={secs}"
        ))
        .args(["-frames:v", &e.frames.to_string(), "-vf"])
        .arg(format!(
            "{},setsar=1",
            code_filter(w, h, e.code_modulo, "yuv420p")
        ))
        .args([
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-profile:v",
            "high",
        ])
        .args(["-pix_fmt", "yuv420p", "-bf", &e.bframes.to_string()])
        .args(["-g", &gop, "-sc_threshold", "0"])
        .args(["-x264-params", "repeat-headers=1:force-cfr=1"])
        .args(["-color_primaries", "bt709", "-color_trc", "bt709"])
        .args(["-colorspace", "bt709", "-color_range", "tv"])
        .args(["-threads", ENCODE_THREADS])
        .args(["-c:a", "aac", "-b:a", "128k", "-ac", "2"])
        .args(BITEXACT)
        .args(["-movflags", "+faststart", "-f", "mp4"])
        .arg(part);
    run_tool(&mut cmd).map(drop)
}

/// Débits mesurés d'une piste, en bit/s : max sur fenêtres glissantes d'une seconde et moyen
/// (`ma_bmff::rates`, le code des contrôles de débit de M8c).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Rates {
    pub max: u64,
    pub avg: u64,
}

/// Mesure en cours d'une piste.
struct RateAcc {
    track_id: u32,
    timescale: u32,
    window: SlidingMax,
    bytes: u128,
    ticks: u128,
}

impl RateAcc {
    fn push(&mut self, s: &ma_bmff::Sample) {
        self.window.push(s.dts, s.size);
        self.bytes += u128::from(s.size);
        self.ticks += u128::from(s.duration);
    }

    fn rates(&self) -> Rates {
        Rates {
            max: self.window.max_bps(),
            avg: avg_bitrate(self.bytes, self.ticks, self.timescale),
        }
    }
}

/// Film lu par `ma-bmff` : arbre et `moov`.
fn read_movie(b: &[u8]) -> anyhow::Result<(ma_bmff::BoxTree, ma_bmff::Movie)> {
    let limits = Limits::default();
    let cancel = AtomicBool::new(false);
    let tree = ma_bmff::read_tree(&b, 0..u64::try_from(b.len())?, &limits, &cancel)?;
    let movie = ma_bmff::parse_movie(&b, &tree, &limits, &cancel)?;
    Ok((tree, movie))
}

/// Tous les fragments de `b`, lus à la suite (fichier non fragmenté : aucun).
fn read_fragments(b: &[u8], movie: &ma_bmff::Movie) -> anyhow::Result<Vec<ma_bmff::Fragment>> {
    let mut out = Vec::new();
    if movie.extends.is_none() {
        return Ok(out);
    }
    let limits = Limits::default();
    let cancel = AtomicBool::new(false);
    let len = u64::try_from(b.len())?;
    let mut r = FragmentReader::new(Some(movie));
    let mut at = 0;
    while let Some(f) = r.next(&b, at, len, &limits, &cancel)? {
        if f.range.end <= at {
            bail!("lecture des fragments bloquée à {at}");
        }
        at = f.range.end;
        out.push(f);
    }
    Ok(out)
}

/// Débits mesurés de chaque piste, dans l'ordre du `moov` : échantillons des tables, puis ceux
/// des fragments (par `track_ID`).
pub(super) fn measured_rates(b: &[u8]) -> anyhow::Result<Vec<Rates>> {
    let (tree, movie) = read_movie(b)?;
    let limits = Limits::default();
    let cancel = AtomicBool::new(false);
    let mut budget = SampleBudget::new(&limits);
    let mut acc: Vec<RateAcc> = Vec::new();
    for t in &movie.tracks {
        let mut a = RateAcc {
            track_id: t.track_id,
            timescale: t.timescale,
            window: SlidingMax::new(t.timescale),
            bytes: 0,
            ticks: 0,
        };
        for s in &ma_bmff::samples(&b, &tree, t, &limits, &mut budget, &cancel)?.samples {
            a.push(s);
        }
        acc.push(a);
    }
    for f in read_fragments(b, &movie)? {
        for traf in &f.trafs {
            let a = acc
                .iter_mut()
                .find(|a| a.track_id == traf.track_id)
                .with_context(|| format!("traf de la piste {} inconnue", traf.track_id))?;
            for s in &traf.samples {
                a.push(s);
            }
        }
    }
    Ok(acc.iter().map(RateAcc::rates).collect())
}

fn sel(s: &str) -> anyhow::Result<BoxSel> {
    Ok(BoxSel::parse(s)?)
}

/// Format de la 1re entrée du `stsd` de la piste de rang `i`.
fn entry_format(b: &[u8], i: usize) -> anyhow::Result<FourCc> {
    let (o, _) = bmff_edit::box_range(b, &sel(&format!("moov/trak[{i}]/mdia/minf/stbl/stsd"))?)?;
    // En-tête (8), version et drapeaux (4), compte (4), taille de l'entrée (4).
    fourcc_at(b, body(b, o)? + 12)
}

/// Débits déclarés égaux aux débits mesurés ([`measured_rates`]) : `btrt` (`maxBitrate`,
/// `avgBitrate`, `bufferSizeDB` gardé) et `DecoderConfigDescriptor` de l'`esds` de la 1re entrée
/// de chaque piste. `FFmpeg` 6.1 écrit `maxBitrate` = `avgBitrate` : une source propre doit
/// déclarer ce que les contrôles de M8c mesurent. Une entrée visuelle sans `pasp` en reçoit un
/// (1:1), sans `btrt` aussi (`bmff_edit`, offsets suivis).
pub(super) fn declare_rates(b: &[u8]) -> anyhow::Result<Vec<u8>> {
    let rates = measured_rates(b)?;
    let mut out = b.to_vec();
    for (i, r) in rates.iter().enumerate() {
        let entry = format!(
            "moov/trak[{i}]/mdia/minf/stbl/stsd/{}",
            String::from_utf8_lossy(&entry_format(&out, i)?)
        );
        let has = |b: &[u8], kind: &str| -> anyhow::Result<bool> {
            Ok(bmff_edit::box_range(b, &sel(&format!("{entry}/{kind}"))?).is_ok())
        };
        let visual = matches!(
            &entry_format(&out, i)?,
            b"avc1" | b"avc3" | b"hvc1" | b"hev1"
        );
        let (max, avg) = (u32::try_from(r.max)?, u32::try_from(r.avg)?);
        let mut edits = Vec::new();
        let insert = |bytes: Vec<u8>| -> anyhow::Result<BoxEdit> {
            Ok(BoxEdit::Insert {
                parent: Some(sel(&entry)?),
                after: None,
                bytes,
            })
        };
        if visual && !has(&out, "pasp")? {
            edits.push(insert(bmff::pasp_box(1, 1))?);
        }
        if visual && !has(&out, "btrt")? {
            edits.push(insert(bmff::btrt_box(0, max, avg))?);
        }
        out = bmff_edit::apply(&out, &edits)?;
        let mut sets = Vec::new();
        for kind in ["btrt", "esds"] {
            if has(&out, kind)? {
                for (field, v) in [("max_bitrate", max), ("avg_bitrate", avg)] {
                    sets.push(BoxEdit::Set {
                        at: sel(&format!("{entry}/{kind}"))?,
                        field: field.to_owned(),
                        value: i64::from(v),
                    });
                }
            }
        }
        out = bmff_edit::apply(&out, &sets)?;
    }
    Ok(out)
}

/// Couleurs et SAR du 1er flux vidéo selon `ffprobe` : `(primaries, transfer, space, sar)`.
fn probe_color(path: &Path) -> anyhow::Result<[String; 4]> {
    let out = run_tool(
        Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "v:0", "-show_entries"])
            .arg("stream=color_primaries,color_transfer,color_space,sample_aspect_ratio")
            .args(["-of", "default=noprint_wrappers=1"])
            .arg(path),
    )?;
    let text = String::from_utf8_lossy(&out.stdout);
    let get = |k: &str| -> anyhow::Result<String> {
        text.lines()
            .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
            .map(str::to_owned)
            .with_context(|| format!("ffprobe : {k} absent"))
    };
    Ok([
        get("color_primaries")?,
        get("color_transfer")?,
        get("color_space")?,
        get("sample_aspect_ratio")?,
    ])
}

/// Échantillons synchrones de la 1re piste (vidéo H.264) : `(nombre, nombre qui portent un
/// SPS)`, unités NAL lues par la longueur de préfixe de l'`avcC`.
fn sync_samples_with_sps(b: &[u8]) -> anyhow::Result<(usize, usize)> {
    let (tree, movie) = read_movie(b)?;
    let t = movie.tracks.first().context("aucune piste")?;
    let Some(ma_bmff::CodecConfig::Avc(cfg)) = t.entries.first().map(|e| &e.config) else {
        bail!("1re piste : avcC attendu");
    };
    let n = usize::from(cfg.length_size);
    let limits = Limits::default();
    let mut budget = SampleBudget::new(&limits);
    let list = ma_bmff::samples(&b, &tree, t, &limits, &mut budget, &AtomicBool::new(false))?;
    let (mut sync, mut with) = (0, 0);
    for s in list.samples.iter().filter(|s| s.sync) {
        sync += 1;
        let start = usize::try_from(s.offset)?;
        let data = b
            .get(start..start + usize::try_from(s.size)?)
            .context("échantillon hors du fichier")?;
        let mut p = 0;
        let mut sps = false;
        while p + n < data.len() {
            let len = data[p..p + n]
                .iter()
                .fold(0usize, |a, x| (a << 8) | usize::from(*x));
            sps |= data[p + n] & 0x1F == 7;
            p += n + len;
        }
        with += usize::from(sps);
    }
    Ok((sync, with))
}

/// Boîte qui déclare les drapeaux du 1er échantillon de la vidéo (piste de la 1re `trak`) dans le
/// fragment de rang `k` (à partir de 0) : `(source, offset)` (`Traf::flag_source`).
#[cfg(test)]
fn video_flag_source(b: &[u8], k: usize) -> anyhow::Result<(ma_bmff::FlagSource, u64)> {
    let (_, movie) = read_movie(b)?;
    let id = movie.tracks.first().context("aucune piste")?.track_id;
    let frags = read_fragments(b, &movie)?;
    let f = frags
        .get(k)
        .with_context(|| format!("pas de fragment {k}"))?;
    let t = f
        .trafs
        .iter()
        .find(|t| t.track_id == id)
        .with_context(|| format!("fragment {k} sans la piste {id}"))?;
    Ok(t.flag_source(0))
}

/// Sources propres de M8c : débits déclarés = mesurés ; `pasp` et `btrt` dans l'entrée vidéo ;
/// `mp4_decl` : `moov` en tête, `colr`, BT.709 et SAR 1:1 pour `ffprobe`, SPS dans chaque
/// échantillon synchrone ; `fmp4_decl` : un `sidx` global par piste, un `moof` par GOP ; les
/// autres : `moov` en fin.
fn check_decl(e: &Entry, view: &[u8], path: &Path) -> anyhow::Result<()> {
    let rates = measured_rates(view)?;
    let (_, movie) = read_movie(view)?;
    for (t, r) in movie.tracks.iter().zip(&rates) {
        let entry = t.entries.first().context("piste sans entrée")?;
        let declared = entry
            .btrt
            .map(|x| (x.max_bitrate, x.avg_bitrate))
            .into_iter()
            .chain(entry.esds_rates);
        for d in declared {
            if (u64::from(d.0), u64::from(d.1)) != (r.max, r.avg) {
                bail!(
                    "piste {} : débits déclarés {d:?}, mesurés ({}, {})",
                    t.track_id,
                    r.max,
                    r.avg
                );
            }
        }
        if let Some(v) = &entry.visual
            && (v.pasp != Some((1, 1)) || entry.btrt.is_none())
        {
            bail!("piste {} : pasp 1:1 et btrt attendus", t.track_id);
        }
    }
    let top: Vec<FourCc> = bmff::top_level(view).iter().map(|t| t.1).collect();
    let count = |kind: &[u8; 4]| top.iter().filter(|t| *t == kind).count();
    match e.name.as_str() {
        "mp4_decl" => {
            if top.get(..2) != Some(&[*b"ftyp", *b"moov"][..]) {
                bail!("ftyp puis moov attendus en tête ({top:?})");
            }
            let entry = movie.tracks[0]
                .entries
                .first()
                .context("piste sans entrée")?;
            if entry.decl.colr.is_none() {
                bail!("colr attendu dans l'entrée vidéo");
            }
            let color = probe_color(path)?;
            if color != ["bt709", "bt709", "bt709", "1:1"] {
                bail!("ffprobe : couleurs et SAR {color:?} au lieu de bt709 ×3, 1:1");
            }
            let (sync, with) = sync_samples_with_sps(view)?;
            if sync == 0 || with != sync {
                bail!("SPS dans {with} échantillons synchrones sur {sync}");
            }
        }
        "fmp4_decl" => {
            if count(b"sidx") != e.track.len()
                || count(b"moof") != usize::try_from(e.frames / e.gop)?
            {
                bail!("un sidx par piste et un moof par GOP attendus ({top:?})");
            }
        }
        _ => {
            if top.last() != Some(b"moov") {
                bail!("moov attendu en fin (FFmpeg sans +faststart)");
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Injecteur de défauts MP4 (M8c, `MP4.DECL.06`)
// ---------------------------------------------------------------------------------------------

/// Entrée injectée à plusieurs fichiers : `(racine, chemin de `file` sous la racine)` ; la racine
/// est le 1er composant de `file` (« `mp4x_cmaf_not_sap/v0/index.m3u8` » ⇒ « `mp4x_cmaf_not_sap` »,
/// « `v0/index.m3u8` »).
fn injected_layout(e: &Entry) -> anyhow::Result<(PathBuf, PathBuf)> {
    let file = Path::new(&e.file);
    let mut parts = file.components();
    let root = parts
        .next()
        .with_context(|| format!("{} : `file` vide", e.name))?;
    let rel = parts.as_path().to_path_buf();
    if rel.as_os_str().is_empty() {
        bail!(
            "{} : `file` = <dossier>/<chemin dans la source> attendu",
            e.name
        );
    }
    Ok((PathBuf::from(root.as_os_str()), rel))
}

/// Source d'une entrée injectée et dossier où se lisent `mp4_target` et les `from` des
/// modifications : celui du fichier de la source (dossier de l'entrée HLS pour une source à
/// plusieurs fichiers), le dossier du corpus sinon.
fn injected_source<'a>(
    e: &Entry,
    entries: &'a [Entry],
    dir: &Path,
) -> anyhow::Result<(&'a Entry, PathBuf)> {
    let src = super::source_of(e, entries)?
        .with_context(|| format!("{} : `derived_from` attendu", e.name))?;
    let base = match &e.mp4_target {
        Some(_) => dir
            .join(&src.file)
            .parent()
            .context("source sans dossier")?
            .to_path_buf(),
        None => dir.to_path_buf(),
    };
    Ok((src, base))
}

/// Octets du fichier modifié de l'entrée injectée `e` : sa recette (`mp4_edit`) appliquée dans
/// l'ordre à la source (`mp4_target` de la source s'il est donné). Déterministe.
pub(super) fn inject(e: &Entry, entries: &[Entry], dir: &Path) -> anyhow::Result<Vec<u8>> {
    let (src, base) = injected_source(e, entries, dir)?;
    let path = match &e.mp4_target {
        Some(t) => base.join(t),
        None => dir.join(&src.file),
    };
    if !non_empty(&path) {
        bail!("{} : source {} absente", e.name, path.display());
    }
    if e.mp4_edit.is_empty() {
        bail!("{} : `[[file.mp4_edit]]` attendu", e.name);
    }
    let edits = e
        .mp4_edit
        .iter()
        .enumerate()
        .map(|(i, s)| {
            s.to_edit_from(&base)
                .map_err(|err| anyhow::anyhow!("{} : modification {i} : {err}", e.name))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let bytes = std::fs::read(&path)?;
    bmff_edit::apply(&bytes, &edits).map_err(|err| anyhow::anyhow!("{} : {err}", e.name))
}

/// Entrée injectée à plusieurs fichiers : le dossier du fichier `file` dans la source est copié
/// (`v0/` de `hls_cmaf` : playlist, init et segments), `mp4_target` remplacé par sa version
/// modifiée ; dossier `<racine>.part` vérifié puis mis en place.
fn generate_injected_dir(e: &Entry, entries: &[Entry], dir: &Path) -> anyhow::Result<()> {
    let (root, rel) = injected_layout(e)?;
    let (_, base) = injected_source(e, entries, dir)?;
    let target = Path::new(e.mp4_target.as_deref().context("mp4_target attendu")?);
    let sub = rel.parent().unwrap_or(Path::new(""));
    if target.parent().unwrap_or(Path::new("")) != sub {
        bail!(
            "{} : `mp4_target` attendu dans le dossier de `file` ({})",
            e.name,
            sub.display()
        );
    }
    let out = dir.join(&root);
    let part = tmp_path(&out);
    if part.exists() {
        std::fs::remove_dir_all(&part)?;
    }
    let made = (|| -> anyhow::Result<()> {
        std::fs::create_dir_all(part.join(sub))?;
        let mut names: Vec<_> = std::fs::read_dir(base.join(sub))?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|d| d.file_type().is_ok_and(|t| t.is_file()))
            .map(|d| d.file_name())
            .collect();
        names.sort();
        for n in names {
            std::fs::copy(base.join(sub).join(&n), part.join(sub).join(&n))?;
        }
        std::fs::write(part.join(target), inject(e, entries, dir)?)?;
        check(e, &part.join(&rel), dir)
    })();
    if let Err(err) = made {
        let _ = std::fs::remove_dir_all(&part);
        return Err(err);
    }
    if out.exists() {
        std::fs::remove_dir_all(&out)?;
    }
    std::fs::rename(&part, &out)?;
    Ok(())
}

/// Fichiers (nom, contenu) du dossier `folder`, dans l'ordre des noms.
fn folder_files(folder: &Path) -> anyhow::Result<Vec<(std::ffi::OsString, Vec<u8>)>> {
    let mut names: Vec<_> = std::fs::read_dir(folder)?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|d| d.file_type().is_ok_and(|t| t.is_file()))
        .map(|d| d.file_name())
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|n| {
            let b = std::fs::read(folder.join(&n))?;
            Ok((n, b))
        })
        .collect()
}

/// Octets de l'empreinte d'une entrée à plusieurs fichiers : pour chaque fichier, dans l'ordre
/// des noms, nom, 0, longueur sur 8 octets, contenu.
pub(super) fn files_bytes(files: &[(std::ffi::OsString, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (n, b) in files {
        out.extend_from_slice(n.as_encoded_bytes());
        out.push(0);
        out.extend_from_slice(&(b.len() as u64).to_be_bytes());
        out.extend_from_slice(b);
    }
    out
}

/// Octets dont se calcule l'empreinte d'une entrée injectée au chemin `path` : le fichier, ou,
/// pour une entrée à plusieurs fichiers, les fichiers du dossier de `path` ([`files_bytes`]).
fn injected_bytes(e: &Entry, path: &Path) -> anyhow::Result<Vec<u8>> {
    if e.mp4_target.is_none() {
        return Ok(std::fs::read(path)?);
    }
    let folder = path.parent().context("fichier sans dossier")?;
    Ok(files_bytes(&folder_files(folder)?))
}

/// Empreinte d'une entrée injectée (obligatoire) : une source modifiée la change, et la
/// génération échoue (« source modifiée : mettre à jour le manifeste »).
fn check_injected(e: &Entry, path: &Path) -> anyhow::Result<()> {
    let want = e
        .fingerprint
        .as_deref()
        .with_context(|| format!("{} : `fingerprint` attendu", e.name))?;
    if e.mp4_expect.is_empty() {
        bail!(
            "{} : `[[file.mp4_expect]]` attendu (message principal au moins)",
            e.name
        );
    }
    let got = format!("fnv1a64:{:016x}", fnv1a64(&injected_bytes(e, path)?));
    if got != want {
        return super::fingerprint_differs(e, &got, want);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries() -> Vec<Entry> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        super::super::load_manifest(root).unwrap()
    }

    fn entry(name: &str) -> Entry {
        entries().into_iter().find(|e| e.name == name).unwrap()
    }

    /// Petit fMP4 construit (deux pistes, 4 fragments), sans `FFmpeg`.
    fn small_fmp4() -> Vec<u8> {
        let track = |id: u32, handler: FourCc| TrackSpec {
            track_id: id,
            handler,
            timescale: 1000,
            language: *b"und",
            entries: vec![SampleEntrySpec::Raw {
                fourcc: *b"test",
                body: vec![0; 8],
            }],
            samples: (0..8u8)
                .map(|k| SampleSpec {
                    data: vec![k; 10 + usize::from(k)],
                    duration: 500,
                    cts: 0,
                    sync: k % 2 == 0,
                    entry: 1,
                })
                .collect(),
            edits: Vec::new(),
            length_size: 4,
        };
        bmff::build(&Mp4Spec {
            ftyp: Some((*b"iso6", vec![*b"iso6"])),
            movie_timescale: 1000,
            tracks: vec![track(1, *b"vide"), track(2, *b"soun")],
            layout: Layout::Fragmented {
                samples_per_fragment: 2,
                sidx: false,
                styp: None,
                tfdt: true,
                one_track_per_fragment: false,
                defaults_in: DefaultsIn::Trun,
            },
            co64: false,
            stz2: false,
            emsg: Vec::new(),
            pssh: Vec::new(),
        })
    }

    /// Petit MP4 construit, `moov` en tête : vidéo `avc1` sans `pasp` ni `btrt`, audio `mp4a`.
    fn small_decl() -> Vec<u8> {
        let samples = |n: u8, size: usize, every: u8| -> Vec<SampleSpec> {
            (0..n)
                .map(|k| SampleSpec {
                    data: vec![k; size + usize::from(k < 25) * 400],
                    duration: 1000,
                    cts: 0,
                    sync: k % every == 0,
                    entry: 1,
                })
                .collect()
        };
        let video = TrackSpec {
            track_id: 1,
            handler: *b"vide",
            timescale: 25_000,
            language: *b"und",
            entries: vec![SampleEntrySpec::Avc {
                config: vec![1, 0x64, 0, 0x1e, 0xff, 0xe0, 0],
                width: 64,
                height: 64,
            }],
            samples: samples(60, 300, 25),
            edits: Vec::new(),
            length_size: 4,
        };
        let audio = TrackSpec {
            track_id: 2,
            handler: *b"soun",
            timescale: 48_000,
            language: *b"und",
            entries: vec![SampleEntrySpec::Mp4a {
                esds: bmff::aac_esds(&[0x11, 0x90]),
                rate: 48_000,
                channels: 2,
                qt_version: 0,
            }],
            samples: samples(80, 50, 1),
            edits: Vec::new(),
            length_size: 4,
        };
        bmff::build(&Mp4Spec {
            ftyp: Some((*b"isom", vec![*b"isom"])),
            movie_timescale: 1000,
            tracks: vec![video, audio],
            layout: Layout::MoovFirst,
            co64: false,
            stz2: false,
            emsg: Vec::new(),
            pssh: Vec::new(),
        })
    }

    /// Débits déclarés réécrits aux débits mesurés : `pasp` et `btrt` ajoutés à la vidéo,
    /// `esds` de l'audio, mesures inchangées (offsets suivis), réécriture idempotente.
    #[test]
    fn declare_rates_matches_measured() {
        let b = small_decl();
        let rates = measured_rates(&b).unwrap();
        // La 1re seconde est plus lourde : le max sur une seconde dépasse la moyenne.
        assert!(rates[0].max > rates[0].avg && rates[0].avg > 0, "{rates:?}");
        let out = declare_rates(&b).unwrap();
        assert_eq!(out.len(), b.len() + 16 + 20, "pasp et btrt ajoutés");
        assert_eq!(measured_rates(&out).unwrap(), rates);
        let (_, movie) = read_movie(&out).unwrap();
        let v = &movie.tracks[0].entries[0];
        assert_eq!(v.visual.as_ref().unwrap().pasp, Some((1, 1)));
        let btrt = v.btrt.unwrap();
        assert_eq!(
            (u64::from(btrt.max_bitrate), u64::from(btrt.avg_bitrate)),
            (rates[0].max, rates[0].avg)
        );
        let a = movie.tracks[1].entries[0].esds_rates.unwrap();
        assert_eq!(
            (u64::from(a.0), u64::from(a.1)),
            (rates[1].max, rates[1].avg)
        );
        assert_eq!(declare_rates(&out).unwrap(), out);
    }

    /// Les 4 sources propres de M8c, générées, passent leur vérification (pistes, empreinte,
    /// débits, couleurs, SPS dans le flux, structure) ; la boîte qui déclare les drapeaux de la
    /// vidéo du fragment 2 de `fmp4_decl` est relevée (cible de `mp4x_frag_all_sync`, Tâche 9).
    #[test]
    fn decl_sources_are_checked() {
        let dir = super::super::corpus_dir(None);
        for name in ["mp4_decl", "fmp4_decl", "mp4_intra_refresh", "mp4_open_gop"] {
            let e = entry(name);
            assert_eq!(kind(&e).unwrap(), Kind::Decl);
            let path = dir.join(&e.file);
            assert!(non_empty(&path), "{name} absent : cargo xtask corpus gen");
            check(&e, &path, &dir).unwrap_or_else(|err| panic!("{name} : {err:#}"));
        }
        let b = std::fs::read(dir.join(entry("fmp4_decl").file)).unwrap();
        let (source, offset) = video_flag_source(&b, 2).unwrap();
        println!(
            "fmp4_decl, fragment 2, vidéo : drapeaux déclarés par {} (offset {offset})",
            source.name()
        );
        assert!(matches!(
            source,
            ma_bmff::FlagSource::Tfhd
                | ma_bmff::FlagSource::Trex
                | ma_bmff::FlagSource::TrunFirst
                | ma_bmff::FlagSource::TrunSample
        ));
    }

    /// Recettes de l'injecteur MP4 (feature `mp4_injected`).
    fn injected_entries() -> Vec<Entry> {
        entries()
            .into_iter()
            .filter(|e| e.has("mp4_injected"))
            .collect()
    }

    /// Chemins de boîtes d'une modification (`box`, `parent`, `after`).
    fn selectors(s: &ma_testkit::Mp4EditSpec) -> Vec<&str> {
        [&s.at, &s.parent, &s.after]
            .into_iter()
            .filter_map(|x| x.as_deref())
            .collect()
    }

    /// Toutes les recettes se lisent (`rows`, `bytes` compris) et désignent, à chaque étape,
    /// des boîtes du fichier de leur source (générée) ; un champ nommé existe pour son type de
    /// boîte.
    #[test]
    fn mp4_recipes_parse() {
        let dir = super::super::corpus_dir(None);
        let all = entries();
        let list = injected_entries();
        assert_eq!(list.len(), 67);
        for e in &list {
            assert_eq!(kind(e).unwrap(), Kind::Injected, "{}", e.name);
            assert!(e.name.starts_with("mp4x_"), "{}", e.name);
            assert!(
                !e.mp4_edit.is_empty() && !e.mp4_expect.is_empty(),
                "{}",
                e.name
            );
            let (src, base) = injected_source(e, &all, &dir).unwrap();
            assert!(
                matches!(
                    kind(src).unwrap(),
                    Kind::Decl | Kind::Encode | Kind::Fmp4Emsg | Kind::Fmp4Evte | Kind::HlsCmaf
                ),
                "{} : source {}",
                e.name,
                src.name
            );
            let path = match &e.mp4_target {
                Some(t) => base.join(t),
                None => dir.join(&src.file),
            };
            let mut b = std::fs::read(&path).unwrap_or_else(|err| {
                panic!(
                    "{} : {} ({err}) : cargo xtask corpus gen",
                    e.name,
                    path.display()
                )
            });
            for (i, s) in e.mp4_edit.iter().enumerate() {
                let edit = if s.from.is_some() {
                    for k in &s.boxes {
                        BoxSel::parse(k).unwrap();
                    }
                    s.to_edit_from(&base)
                } else {
                    s.to_edit()
                }
                .unwrap_or_else(|err| panic!("{} : modification {i} : {err}", e.name));
                for at in selectors(s) {
                    let sel = BoxSel::parse(at).unwrap();
                    bmff_edit::box_range(&b, &sel)
                        .unwrap_or_else(|err| panic!("{} : modification {i} : {err}", e.name));
                    if let (Some(field), true) = (&s.field, Some(at) == s.at.as_deref()) {
                        let kind = sel.0.last().unwrap().0;
                        assert!(
                            bmff_edit::field_names(kind).contains(&field.as_str()),
                            "{} : {at} sans champ {field}",
                            e.name
                        );
                    }
                }
                b = bmff_edit::apply(&b, &[edit])
                    .unwrap_or_else(|err| panic!("{} : modification {i} : {err}", e.name));
            }
        }
    }

    /// Fichiers (nom, contenu) de l'entrée injectée `e`, construits en mémoire depuis la source.
    fn injected_files_in_memory(
        e: &Entry,
        all: &[Entry],
        dir: &Path,
    ) -> Vec<(std::ffi::OsString, Vec<u8>)> {
        let bytes = inject(e, all, dir).unwrap();
        let Some(target) = &e.mp4_target else {
            return vec![(e.file.clone().into(), bytes)];
        };
        let (_, base) = injected_source(e, all, dir).unwrap();
        let target = Path::new(target);
        let mut files = folder_files(&base.join(target.parent().unwrap())).unwrap();
        let name = target.file_name().unwrap();
        let slot = files.iter_mut().find(|(n, _)| n == name).unwrap();
        slot.1 = bytes;
        files
    }

    /// Chaque recette, appliquée deux fois à la source générée, donne les mêmes octets, d'empreinte
    /// égale au `fingerprint` du manifeste (et à celle du fichier généré).
    #[ma_trace::covers("MP4.DECL.06")]
    #[test]
    fn mp4_injection_byte_identical() {
        let dir = super::super::corpus_dir(None);
        let all = entries();
        for e in injected_entries() {
            let a = injected_files_in_memory(&e, &all, &dir);
            let b = injected_files_in_memory(&e, &all, &dir);
            assert_eq!(a, b, "{}", e.name);
            let bytes = if e.mp4_target.is_some() {
                files_bytes(&a)
            } else {
                a[0].1.clone()
            };
            let got = format!("fnv1a64:{:016x}", fnv1a64(&bytes));
            assert_eq!(Some(got.as_str()), e.fingerprint.as_deref(), "{}", e.name);
            let path = dir.join(&e.file);
            assert!(
                non_empty(&path),
                "{} absent : cargo xtask corpus gen",
                e.name
            );
            check(&e, &path, &dir).unwrap_or_else(|err| panic!("{} : {err:#}", e.name));
        }
    }

    /// Une recette qui change l'empreinte d'un fichier construit fait échouer `check`.
    #[test]
    fn changed_fingerprint_fails_the_check() {
        let dir = std::env::temp_dir().join(format!("ma-xtask-fp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("f.mp4");
        let mut b = small_fmp4();
        std::fs::write(&path, &b).unwrap();
        let mut e = entry("fmp4_evte");
        e.fingerprint = Some(format!("fnv1a64:{:016x}", fnv1a64(&b)));
        assert!(check_fingerprint(&e, &path).is_ok());
        // Une boîte de plus (recette changée) : même vérification, empreinte différente.
        let free = BoxBuf::new(*b"free").finish();
        bmff::insert_top(&mut b, 0, &free);
        std::fs::write(&path, &b).unwrap();
        let err = check_fingerprint(&e, &path).unwrap_err().to_string();
        assert!(err.contains("empreinte"), "{err}");
        // Par `check` : l'empreinte est jugée avant tout outil externe.
        let err = format!("{:#}", check(&e, &path, &dir).unwrap_err());
        assert!(err.contains("empreinte"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `mvhd.next_track_ID` doit dépasser tout `track_ID` (14496-12 §8.2.2.3).
    #[test]
    fn next_track_id_exceeds_every_track() {
        let mut b = small_fmp4();
        check_next_track_id(&b).unwrap();
        // Comme la sortie fragmentée de FFmpeg 6.1 : `next_track_ID` = nombre de pistes (2).
        let mvhd = bmff::find_boxes(&b, &[*b"moov", *b"mvhd"])[0].0;
        bmff::patch_u32(&mut b, mvhd + 8 + 96, 2);
        let err = check_next_track_id(&b).unwrap_err().to_string();
        assert!(err.contains("next_track_ID"), "{err}");
        assert_eq!(bmff::fix_next_track_id(&mut b), Some(3));
        check_next_track_id(&b).unwrap();
    }

    #[test]
    fn box_tracks_count_fragment_samples() {
        let b = small_fmp4();
        let t = box_tracks(&b).unwrap();
        let ids: Vec<(u32, FourCc, FourCc, u64)> = t
            .iter()
            .map(|x| (x.track_id, x.handler, x.format, x.samples))
            .collect();
        assert_eq!(
            ids,
            [(1, *b"vide", *b"test", 8), (2, *b"soun", *b"test", 8)]
        );
    }

    #[test]
    fn fragment_emsgs_go_before_their_moof() {
        let mut b = small_fmp4();
        let e = entry("fmp4_emsg");
        // Rangs 2, 3, 4 : le petit fichier n'en a que 4 (0 à 3).
        let list: Vec<Emsg> = e.emsg.iter().take(2).cloned().collect();
        insert_fragment_emsgs(&mut b, &list).unwrap();
        let mut e2 = e.clone();
        e2.emsg = list;
        check_fragment_emsgs(&e2, &b).unwrap();
        // Les échantillons restent lisibles (offsets suivis par `insert_top`).
        assert_eq!(box_tracks(&b).unwrap()[0].samples, 8);
        assert!(insert_fragment_emsgs(&mut b, &e.emsg[2..]).is_err());
    }

    #[test]
    fn emsgs_after_styp_keep_the_order() {
        let mut seg = brand_box(*b"styp", *b"msdh", &[*b"msdh", *b"msix"]);
        seg.extend(BoxBuf::new(*b"sidx").finish());
        let e = entry("frag_lone");
        insert_after_styp(&mut seg, &e.emsg).unwrap();
        let top: Vec<FourCc> = bmff::top_level(&seg).iter().map(|t| t.1).collect();
        assert_eq!(top, [*b"styp", *b"emsg", *b"emsg", *b"sidx"]);
        let mut no_styp = BoxBuf::new(*b"moof").finish();
        assert!(insert_after_styp(&mut no_styp, &e.emsg).is_err());
    }

    #[test]
    fn cmaf_brands_are_set() {
        // styp présent : 2e marque compatible remplacée ; absent : posé en tête.
        let mut seg = brand_box(*b"styp", *b"msdh", &[*b"msdh", *b"msix"]);
        seg.extend(BoxBuf::new(*b"moof").finish());
        cmaf_styp(&mut seg).unwrap();
        assert_eq!(brands(&seg, 0, 24), (*b"msdh", vec![*b"msdh", *b"cmfs"]));
        let mut bare = BoxBuf::new(*b"moof").finish();
        cmaf_styp(&mut bare).unwrap();
        let top: Vec<FourCc> = bmff::top_level(&bare).iter().map(|t| t.1).collect();
        assert_eq!(top, [*b"styp", *b"moof"]);
        // Init : marque ajoutée au ftyp, reste intact ; refusée sur un fichier à mdat.
        let mut init = brand_box(*b"ftyp", *b"iso5", &[*b"iso5", *b"iso6"]);
        init.extend(BoxBuf::new(*b"moov").finish());
        let out = with_brand(&init, *b"cmfc").unwrap();
        assert_eq!(
            first_brands(&out).unwrap(),
            (*b"iso5", vec![*b"iso5", *b"iso6", *b"cmfc"])
        );
        assert_eq!(&out[out.len() - 8..], &init[init.len() - 8..]);
        assert_eq!(with_brand(&out, *b"cmfc").unwrap(), out);
        assert!(with_brand(&small_fmp4(), *b"cmfc").is_err());
    }

    #[test]
    fn ftyp_becomes_free_in_place() {
        let mut b = brand_box(*b"ftyp", *b"qt  ", &[*b"qt  "]);
        b.extend(BoxBuf::new(*b"moov").finish());
        let len = b.len();
        ftyp_to_free(&mut b).unwrap();
        assert_eq!((&b[4..8], b.len()), (&b"free"[..], len));
        assert!(ftyp_to_free(&mut b).is_err());
    }

    #[test]
    fn hex_and_systems() {
        assert_eq!(hex("00ff10").unwrap(), [0, 255, 16]);
        assert!(hex("0").is_err() && hex("zz").is_err());
        assert_eq!(system_id("Widevine").unwrap()[0], 0xED);
        assert!(system_id("Autre").is_err());
        assert_eq!(ffmpeg_scheme("cenc").unwrap(), "cenc-aes-ctr");
        assert!(ffmpeg_scheme("cbcs").is_err());
    }

    #[test]
    fn emib_carries_scheme_and_data() {
        let m = emib(EVTE_PERIOD_MS / 2, 1, &[0xFC]);
        assert_eq!(&m[4..8], b"emib");
        assert!(
            m.windows(SCHEME_SCTE35.len())
                .any(|w| w == SCHEME_SCTE35.as_bytes())
        );
        assert_eq!(*m.last().unwrap(), 0xFC);
    }
}
