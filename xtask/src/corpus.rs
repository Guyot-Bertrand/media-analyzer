//! Génération du corpus de test (`cargo xtask corpus gen`).
//!
//! Chaque image porte son numéro de présentation (modulo `code_modulo`) sur 16 bits dans une bande
//! en haut de l'image. Les fichiers sont décrits par `corpus/manifest.toml` et créés dans
//! `$MA_CORPUS_DIR` (défaut `~/media-analyzer-corpus/generated`). La génération est idempotente.

use anyhow::{Context, bail};
use ma_ts::PacketFormat;
use serde::Deserialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Taille d'un paquet TS.
const TS_PACKET: usize = 188;
/// PID du flux vidéo écrit par le muxer `mpegts` de `FFmpeg`.
const VIDEO_PID: u16 = 0x100;
/// Taille minimale de `uhd_big`.
const BIG_TARGET_BYTES: u64 = 4_000_000_000;

#[derive(Debug, Deserialize)]
struct Manifest {
    file: Vec<Entry>,
}

/// Description d'un fichier du corpus (voir `corpus/manifest.toml`).
#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // champs de description : lus par les tests de ma-testkit, pas par le générateur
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
    pub code_bits: u32,
    pub code_modulo: u32,
    pub features: Vec<String>,
    pub big: bool,
    pub bitrate: Option<String>,
    pub derived_from: Option<String>,
}

impl Entry {
    fn has(&self, feature: &str) -> bool {
        self.features.iter().any(|f| f == feature)
    }

    /// Largeur et hauteur de l'image.
    fn dims(&self) -> anyhow::Result<(u32, u32)> {
        let (w, h) = self
            .size
            .split_once('x')
            .context("taille « WxH » attendue")?;
        Ok((w.parse()?, h.parse()?))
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

/// Dossier du corpus : `--out`, sinon `$MA_CORPUS_DIR`, sinon `~/media-analyzer-corpus/generated`.
pub fn corpus_dir(out: Option<PathBuf>) -> anyhow::Result<PathBuf> {
    if let Some(p) = out {
        return Ok(p);
    }
    if let Some(p) = std::env::var_os("MA_CORPUS_DIR") {
        return Ok(p.into());
    }
    let home =
        std::env::var_os("HOME").context("HOME non défini : utiliser --out ou MA_CORPUS_DIR")?;
    Ok(PathBuf::from(home).join("media-analyzer-corpus/generated"))
}

/// Filtre `ffmpeg` incrustant le numéro `n mod modulo` sur 16 bits dans la bande du haut.
fn code_filter(w: u32, h: u32, modulo: u32, pix_fmt: &str) -> String {
    let bw = w / 16;
    let bh = h / 24;
    let width = bw * 16;
    format!(
        "format=yuv420p,geq=lum='if(lt(Y,{bh})*lt(X,{width}), \
255*mod(floor(mod(N,{modulo})/pow(2,floor(X/{bw}))),2), lum(X,Y))':\
cb='if(lt(Y,{bh}),128,cb(X,Y))':cr='if(lt(Y,{bh}),128,cr(X,Y))',format={pix_fmt}"
    )
}

/// Arguments d'encodage (codec, profil, structure de GOP) d'une entrée.
fn encoder_args(entry: &Entry) -> anyhow::Result<Vec<String>> {
    let open = u8::from(entry.has("open_gop"));
    let (gop, bframes) = (entry.gop, entry.bframes);
    let strs = |v: &[&str]| v.iter().map(|item| (*item).to_owned()).collect::<Vec<_>>();
    let mut args = match (entry.codec.as_str(), entry.profile.as_str()) {
        ("h264", "High") => strs(&[
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-profile:v",
            "high",
            "-pix_fmt",
            "yuv420p",
        ]),
        ("h264", "High 10") => strs(&[
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-profile:v",
            "high10",
            "-pix_fmt",
            "yuv420p10le",
        ]),
        ("hevc", "Main 10") => strs(&[
            "-c:v",
            "libx265",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p10le",
        ]),
        ("mpeg2video", "Main") => {
            let mut args = strs(&[
                "-c:v",
                "mpeg2video",
                "-profile:v",
                "main",
                "-level:v",
                "main",
                "-pix_fmt",
                "yuv420p",
            ]);
            args.extend(strs(&[
                // GOP fermé : l'encodeur MPEG-2 produit des GOP de (bframes + 1) × k + 1 images
                // (le manifeste doit donner une telle valeur, 13 avec 2 B ; 12 donnerait 10).
                "-g",
                &gop.to_string(),
                "-bf",
                &bframes.to_string(),
                "-flags",
                "+ildct+ilme+cgop",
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
    let params = if entry.codec == "h264" {
        format!(
            "keyint={gop}:min-keyint={gop}:scenecut=0:bframes={bframes}:{b_adapt}:open-gop={open}{interlaced}"
        )
    } else {
        format!(
            "keyint={gop}:min-keyint={gop}:scenecut=0:bframes={bframes}:b-adapt=0:open-gop={open}:repeat-headers=1:log-level=error"
        )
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
    args.extend(strs(&["-b:v", entry.bitrate.as_deref().unwrap_or("4M")]));
    Ok(args)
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
    let pix_fmt = if e.profile.ends_with("10") || e.profile == "High 10" {
        "yuv420p10le"
    } else {
        "yuv420p"
    };
    let src = format!("testsrc2=size={w}x{h}:rate={}", e.fps);
    let filter = code_filter(w, h, e.code_modulo, pix_fmt);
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
    run(cmd.args(["-f", "mpegts"]).arg(tmp_path(dest)))
}

/// Verbose mais explicite : lecture ffprobe d'une valeur de flux.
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

/// Recette de `mpts_3prog` : trois vidéos H.264, un programme chacun.
fn make_mpts(e: &Entry, dest: &Path) -> anyhow::Result<()> {
    let (w, h) = e.dims()?;
    let src = format!("testsrc2=size={w}x{h}:rate={}", e.fps);
    let filter = code_filter(w, h, e.code_modulo, "yuv420p");
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-y"]);
    for _ in 0..3 {
        cmd.args(["-f", "lavfi", "-i", &src]);
    }
    cmd.args(["-map", "0:v", "-map", "1:v", "-map", "2:v"])
        .args(["-frames:v", &e.frames.to_string(), "-vf", &filter])
        .args(encoder_args(e)?);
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

/// ES bruts : `ffmpeg -map 0:v:0 -c copy -f <format>` de la source.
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
    if e.has("extra_streams") {
        return verify_extra_streams(e, path);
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
    if e.big {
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
    let ok = if e.derived_from.is_some() {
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

/// Recette de génération d'une entrée du manifeste.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Recipe {
    RawEs,
    Repacketized(PacketFormat),
    LonePcr,
    ExtraStreams,
    Pes,
    Cut,
    Long,
    Big,
    RefMux,
    MptsTracks,
    Tracks,
    Mpts,
    Encode,
}

/// Recette d'une entrée : dérivée (`derived_from`) ou générée.
fn recipe(e: &Entry) -> Recipe {
    if e.derived_from.is_some() {
        return if e.has("raw_es") {
            Recipe::RawEs
        } else if let Some(f) = packet_format(e) {
            Recipe::Repacketized(f)
        } else if e.has("lone_pcr") {
            Recipe::LonePcr
        } else if e.has("extra_streams") {
            Recipe::ExtraStreams
        } else if e.has("pes_split") || e.has("pes_grouped") {
            Recipe::Pes
        } else {
            Recipe::Cut
        };
    }
    if e.has("long") {
        Recipe::Long
    } else if e.big {
        Recipe::Big
    } else if e.has("ref_mux") {
        Recipe::RefMux
    } else if e.has("tracks") && e.has("mpts") {
        Recipe::MptsTracks
    } else if e.has("tracks") {
        Recipe::Tracks
    } else if e.has("mpts") {
        Recipe::Mpts
    } else {
        Recipe::Encode
    }
}

/// Génère les fichiers manquants du corpus ; renvoie les noms créés.
pub fn generate(root: &Path, big: bool, out: Option<PathBuf>) -> anyhow::Result<Vec<String>> {
    let dir = corpus_dir(out)?;
    let entries = load_manifest(root)?;
    check_tools()?;
    std::fs::create_dir_all(&dir)?;
    let mut created = Vec::new();
    for e in entries.iter().filter(|e| big || !e.big) {
        let dest = dir.join(&e.file);
        if non_empty(&dest) {
            if !e.big || verify(e, &dest).is_ok() {
                println!("    {} : déjà présent", e.name);
                continue;
            }
            println!(
                "    {} : présent mais invalide (ancienne génération ?)",
                e.name
            );
        }
        println!("    {} : génération", e.name);
        let source = match &e.derived_from {
            Some(src) => {
                let src_entry = entries
                    .iter()
                    .find(|s| &s.name == src)
                    .with_context(|| format!("source {src} inconnue"))?;
                dir.join(&src_entry.file)
            }
            None => PathBuf::new(),
        };
        match recipe(e) {
            Recipe::RawEs => make_raw_es(e, &source, &dest)?,
            Recipe::Repacketized(f) => make_repacketized(f, &source, &dest)?,
            Recipe::LonePcr => make_lone_pcr(&source, &dest)?,
            Recipe::ExtraStreams => make_unsupported(&source, &dest)?,
            Recipe::Pes => make_pes(e, &source, &dest)?,
            Recipe::Cut => make_cut(e, &source, &dest)?,
            Recipe::Long => make_long(e, &dest)?,
            Recipe::Big => make_big(e, &dest, &dir)?,
            Recipe::RefMux => make_ref(e, &dest)?,
            Recipe::MptsTracks => make_mpts_tracks(e, &dest)?,
            Recipe::Tracks => make_tracks(e, &dest)?,
            Recipe::Mpts => make_mpts(e, &dest)?,
            Recipe::Encode => encode(e, &dest)?,
        }
        let part = tmp_path(&dest);
        verify(e, &part).with_context(|| format!("vérification de {}", e.name))?;
        if let (Some(src), true) = (&e.derived_from, e.has("pes_split") || e.has("pes_grouped")) {
            let src_entry = entries.iter().find(|s| &s.name == src);
            let source = dir.join(src_entry.map_or("", |s| s.file.as_str()));
            verify_pes(e, &part, &source).with_context(|| format!("vérification de {}", e.name))?;
        }
        std::fs::rename(&part, &dest)?;
        created.push(e.name.clone());
    }
    println!("corpus : {} ({} créé(s))", dir.display(), created.len());
    Ok(created)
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
    fn manifest_in_repo_is_complete() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let entries = load_manifest(root).unwrap();
        assert_eq!(entries.len(), 30);
        assert_eq!(entries.iter().filter(|e| e.big).count(), 2);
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
    fn code_filter_uses_block_geometry() {
        let f = code_filter(1280, 720, 65536, "yuv420p10le");
        assert!(f.contains("lt(Y,30)"), "{f}");
        assert!(f.contains("lt(X,1280)"), "{f}");
        assert!(f.contains("floor(X/80)"), "{f}");
        assert!(f.contains("mod(N,65536)"), "{f}");
        assert!(f.ends_with("format=yuv420p10le"), "{f}");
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
        assert_eq!(corpus_dir(Some("/x".into())).unwrap(), PathBuf::from("/x"));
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
        assert_eq!(of("mpts_3prog"), Recipe::Mpts);
        assert_eq!(of("uhd_big"), Recipe::Big);
        assert_eq!(of("h264_720p_closed"), Recipe::Encode);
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
}
