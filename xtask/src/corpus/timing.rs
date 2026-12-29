//! Corpus de timing et de buffers (M8f, Tâche 1) : entrées de feature `timing`, recette choisie par
//! le nom (les MP4 sont dans [`super::mp4`]).
//!
//! - HRD H.264 et HEVC : sortie de l'encodeur (`nal_hrd`), multiplexée par `FFmpeg` à un débit
//!   constant d'au plus 1,2 fois (H.264) ou 1,1 fois (HEVC) celui du HRD : le buffer de transport
//!   (TB) se vide alors plus vite qu'il ne se remplit ;
//! - fautifs du HRD : un champ de la source retouché ;
//! - VBV MPEG-2 : `mpeg2video` progressif ; 3:2 par retouche des en-têtes et des horodatages ;
//! - dérives : horodatages et arrivées écrits par [`ma_testkit::tstd_mux`].

use std::path::Path;
use std::process::Command;

use anyhow::{Context, ensure};
use ma_core::{Codec, StampFlags};
use ma_testkit::tstd_mux::{PacketPlan, TestAu, TstdMux, VIDEO_PID, slot_tick};
use ma_testkit::{TraceField, trace_headers};

use super::conf::{Au, Bits, access_units, edit_ts};
use super::{Entry, TS_PACKET, code_filter, encoder_args, h264_type, pix_fmt, run, tmp_path};
use crate::inject;

/// Taille maximale d'un fichier.
const MAX_BYTES: usize = 5_000_000;
/// VBV des entrées MPEG-2 : 74 unités de 16 384 bits.
const VBV_BITS: i64 = 74 * 16_384;
/// Débit déclaré (`bit_rate`) des entrées MPEG-2 à débit variable.
const VBR_BPS: i64 = 3_500_000;
/// Avance maximale des données MPEG-2 sur leur DTS (s) : EB et MB ne contiennent ensemble que
/// 1,9 Mbit au niveau principal, moins que les 0,7 s par défaut de `FFmpeg`.
/// Suffit jusqu'à 4 Mb/s de multiplex : au-delà, l'avance remplit EB puis déborde MB.
const MPEG2_MUXDELAY: &str = "0.45";
/// Rang de décodage de l'image retouchée de `h264_dpb_output_wrong`.
const EDITED_AU: usize = 30;

/// Dérive des DTS de `ts_drift_660`, en ms par heure.
const DRIFT_MS_PER_HOUR: i64 = -660;
/// Marge de la 1re image de `ts_drift_660` (90 kHz) : 45,5 ms ; 34,5 ms après 60 s de dérive.
const DRIFT_MARGIN: i64 = 4095;
/// Paquets par image de `ts_drift_660` (400 par seconde), et ceux que la vidéo peut y prendre.
const DRIFT_SLOTS: u64 = 16;
const DRIFT_VIDEO_SLOTS: usize = 14;
const AUDIO_DRIFT_MS_PER_HOUR: i64 = 100;

/// Arguments `mpeg2video` : images progressives, GOP fermés de `gop` images ; débit constant
/// (`hrd_cbr`, `vbv_delay` écrit) ou variable (`vbv_delay` = 0xFFFF).
pub(super) fn mpeg2_args(e: &Entry) -> Vec<String> {
    let rate = e.bitrate.as_deref().unwrap_or("2M");
    let (gop, bframes, vbv) = (
        e.gop.to_string(),
        e.bframes.to_string(),
        VBV_BITS.to_string(),
    );
    let vbr = VBR_BPS.to_string();
    let mut args = vec![
        "-c:v",
        "mpeg2video",
        "-profile:v",
        "main",
        "-level:v",
        "main",
        "-pix_fmt",
        "yuv420p",
        "-g",
        &gop,
        "-bf",
        &bframes,
        "-flags",
        "+cgop",
        "-sc_threshold",
        "1000000000",
        "-b:v",
        rate,
        "-bufsize",
        &vbv,
    ];
    if e.has("hrd_cbr") {
        args.extend(["-minrate", rate, "-maxrate", rate]);
    } else {
        args.extend(["-maxrate", &vbr]);
    }
    args.into_iter().map(str::to_owned).collect()
}

/// Débit constant du multiplex, et avance des données en MPEG-2.
fn mux_args(e: &Entry) -> anyhow::Result<Vec<String>> {
    let rate = e.muxrate.context("`muxrate` attendu")?.to_string();
    let mut args = vec!["-muxrate".to_owned(), rate];
    if e.codec == "mpeg2video" {
        args.extend(["-muxdelay", MPEG2_MUXDELAY].map(str::to_owned));
    }
    Ok(args)
}

/// Encode l'entrée `e` (`testsrc2` numérotée) dans `out`, avec les options de multiplexage `mux`.
fn encode(e: &Entry, mux: &[String], out: &Path) -> anyhow::Result<()> {
    let (w, h) = e.dims()?;
    run(Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size={w}x{h}:rate={}", e.fps))
        .args(["-frames:v", &e.frames.to_string(), "-vf"])
        .arg(code_filter(w, h, e.code_modulo, pix_fmt(e)))
        .args(encoder_args(e)?)
        .args(mux)
        .args(["-f", "mpegts"])
        .arg(out))
}

/// Écrit l'entrée `e` (source `source`, si elle en a une) dans le fichier temporaire de `dest`.
pub(super) fn make(e: &Entry, source: &Path, dest: &Path) -> anyhow::Result<()> {
    let part = tmp_path(dest);
    match e.name.as_str() {
        "h264_cpb_quarter" => {
            let ts = std::fs::read(source)?;
            // `CpbSize` = (`cpb_size_value_minus1` + 1) << (4 + `cpb_size_scale`). x264 écrit une
            // valeur impaire : le quart exact s'obtient par l'échelle.
            let at = field_at(source, "cpb_size_scale")?;
            let sps = |u: &[u8]| h264_type(u) == Some(7);
            let edit = |scale: u32| scale.checked_sub(2).context("échelle trop petite");
            let out = edit_ts(&ts, |aus| edit_field(aus, sps, at, 4, edit))?;
            std::fs::write(part, out)?;
        }
        "h264_dpb_output_wrong" => {
            let ts = std::fs::read(source)?;
            let at = field_at(source, "dpb_output_delay")?;
            let len = field(source, "dpb_output_delay_length_minus1")?.value + 1;
            // Une durée d'image (deux ticks) de plus, sur une seule image.
            let edit = |delay: u32| Ok(delay + 2);
            let out = edit_ts(&ts, |aus| {
                let one = &mut aus[EDITED_AU..=EDITED_AU];
                edit_field(one, is_pic_timing, at, usize::try_from(len)?, edit)
            })?;
            std::fs::write(part, out)?;
        }
        "mpeg2_vbv_under" => {
            let out = edit_ts(&std::fs::read(source)?, |aus| pad_one_picture(aus))?;
            // Les octets ajoutés ne tiennent pas entre les PCR d'origine : remultiplexé.
            let padded = tmp_path(&dest.with_extension("padded.ts"));
            std::fs::write(&padded, out)?;
            let done = run(Command::new("ffmpeg")
                .args(["-v", "error", "-y", "-i"])
                .arg(&padded)
                .args(["-c", "copy"])
                .args(mux_args(e)?)
                .args(["-f", "mpegts"])
                .arg(part));
            std::fs::remove_file(&padded)?;
            done?;
        }
        "ts_drift_660" | "ts_audio_drift_100" => {
            encode(e, &[], &part)?;
            let aus = access_units(&std::fs::read(&part)?)?;
            let mux = TstdMux::constant(e.muxrate.context("`muxrate` attendu")?);
            let mux = if e.has("audio") {
                audio_drift(mux, &aus)?
            } else {
                video_drift(mux, &aus, e.muxrate.unwrap_or_default())?
            };
            std::fs::write(part, mux.build().0)?;
        }
        _ => {
            encode(e, &mux_args(e)?, &part)?;
            if e.has("pulldown") {
                let ts = std::fs::read(&part)?;
                std::fs::write(part, edit_ts(&ts, |aus| pulldown(aus))?)?;
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Retouches
// ---------------------------------------------------------------------------------------------

/// 1er champ `name` du flux, lu par `trace_headers`.
fn field(path: &Path, name: &str) -> anyhow::Result<TraceField> {
    trace_headers(path)
        .into_iter()
        .filter(|u| !u.extradata)
        .flat_map(|u| u.fields)
        .find(|f| f.name == name)
        .with_context(|| format!("champ {name} absent de {}", path.display()))
}

/// Position (bits, en-tête d'unité compris) du 1er champ `name`.
fn field_at(path: &Path, name: &str) -> anyhow::Result<usize> {
    Ok(usize::try_from(field(path, name)?.pos)?)
}

/// SEI H.264 `pic_timing` seule dans son unité.
fn is_pic_timing(u: &[u8]) -> bool {
    h264_type(u) == Some(6) && u.get(1) == Some(&1)
}

/// Champ de `len` bits à la position `at` des unités `of`, remplacé par `edit`.
fn edit_field(
    aus: &mut [Au],
    of: impl Fn(&[u8]) -> bool,
    at: usize,
    len: usize,
    edit: impl Fn(u32) -> anyhow::Result<u32>,
) -> anyhow::Result<()> {
    let mut n = 0;
    for u in aus.iter_mut().flat_map(|a| &mut a.units) {
        if of(&u.data) {
            let mut b = Bits::new(&u.data, 0);
            b.at = at;
            let new = edit(b.u(len)?)?;
            ensure!(new >> len == 0, "valeur {new} sur plus de {len} bits");
            for i in 0..len {
                b.bits[at + i] = new >> (len - 1 - i) & 1 == 1;
            }
            u.data = b.unit();
            n += 1;
        }
    }
    ensure!(n > 0, "aucune unité à retoucher");
    Ok(())
}

/// Contenu du VBV juste avant le retrait de chaque image, en bits (H.262 C.3.2 : départ plein,
/// entrée au débit déclaré, suspendue quand il est plein). Négatif : octets encore attendus.
fn vbv_contents(aus: &[Au], sizes: &[i64]) -> Vec<i64> {
    let mut content = VBV_BITS;
    let mut out = Vec::with_capacity(sizes.len());
    for (k, size) in sizes.iter().enumerate() {
        if k > 0 {
            let dt = aus[k].dts.cast_signed() - aus[k - 1].dts.cast_signed();
            content = VBV_BITS.min(content + VBR_BPS * dt / 90_000);
        }
        out.push(content);
        content -= size;
    }
    out
}

/// Une image complétée d'octets nuls, 10 % au-delà de ce que contient le VBV à son retrait mais
/// moins que sa taille : la 1re, après le 1er GOP, dont les suivantes arrivent à temps.
fn pad_one_picture(aus: &mut [Au]) -> anyhow::Result<()> {
    let sizes: Vec<i64> = aus
        .iter()
        .map(|a| i64::try_from(a.es().len() * 8))
        .collect::<Result<_, _>>()?;
    let contents = vbv_contents(aus, &sizes);
    ensure!(
        contents.iter().zip(&sizes).all(|(c, s)| c >= s),
        "la source vide déjà son VBV"
    );
    let (k, want) = (13..aus.len() - 13)
        .map(|k| (k, contents[k] / 80 * 88))
        .find(|&(k, want)| {
            let mut sizes = sizes.clone();
            sizes[k] = want;
            let late = |(c, s): (&i64, &i64)| c < s;
            let faults = vbv_contents(aus, &sizes)
                .iter()
                .zip(&sizes)
                .filter(|&p| late(p))
                .count();
            want < VBV_BITS && faults == 1
        })
        .context("aucune image ne convient")?;
    let padding = usize::try_from((want - sizes[k]) / 8)?;
    let last = aus[k].units.last_mut().context("image vide")?;
    last.data.resize(last.data.len() + padding, 0);
    Ok(())
}

/// Champs affichés par l'image de rang d'affichage `i` : 3, 2, 3, 2.
fn fields(i: usize) -> u64 {
    3 - (i % 2) as u64
}

/// Film à 24 images/s déclaré à 30 images/s entrelacées : chaque image dure 3 ou 2 trames
/// (`repeat_first_field`), et les horodatages suivent. Une image est décodée quand commence
/// l'affichage de celle qui la précède (réordonnancement d'une image).
fn pulldown(aus: &mut [Au]) -> anyhow::Result<()> {
    const FIELD: u64 = 1500;
    let mut order: Vec<usize> = (0..aus.len()).collect();
    order.sort_by_key(|&k| aus[k].pts);
    let mut starts = Vec::with_capacity(aus.len());
    let mut at = aus[order[0]].pts;
    for i in 0..aus.len() {
        starts.push(at);
        at += FIELD * fields(i);
    }
    for (k, au) in aus.iter_mut().enumerate() {
        au.dts = match k {
            0 => starts[0] - 2 * FIELD,
            _ => starts[k - 1],
        };
    }
    for (i, &k) in order.iter().enumerate() {
        aus[k].pts = starts[i];
        // Parité continue : haute, basse, basse, haute en tête.
        let (top_first, repeat) = (matches!(i % 4, 0 | 3), fields(i) == 3);
        let mut done = false;
        for u in &mut aus[k].units {
            let d = &mut u.data;
            match (d.first(), d.get(1).map(|b| b >> 4)) {
                // `frame_rate_code` : 30 images/s.
                (Some(0xB3), _) => d[4] = d[4] & 0xF0 | 5,
                // `progressive_sequence` = 0.
                (Some(0xB5), Some(1)) => d[2] &= !0x08,
                (Some(0xB5), Some(8)) => {
                    ensure!(d[5] & 0x80 != 0, "`progressive_frame` attendu");
                    d[4] = d[4] & 0x7D | u8::from(top_first) << 7 | u8::from(repeat) << 1;
                    done = true;
                }
                _ => {}
            }
        }
        ensure!(done, "image {k} sans `picture_coding_extension`");
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Dérives
// ---------------------------------------------------------------------------------------------

/// Access unit prête à multiplexer, son origine des temps ramenée de `from` à `to` (90 kHz), et
/// ses horodatages décalés de `drift` ms par heure.
fn test_au(au: &Au, from: u64, to: i64, drift: i64) -> TestAu {
    let at = |t: u64| {
        let t = t.cast_signed() - from.cast_signed();
        to + t + (t * drift).div_euclid(3_600_000)
    };
    let own = StampFlags::OWN_PES.with(StampFlags::PTS);
    TestAu {
        bytes: au.es(),
        pts: at(au.pts),
        dts: (au.dts != au.pts).then(|| at(au.dts)),
        stamps: if au.dts == au.pts {
            own
        } else {
            own.with(StampFlags::DTS)
        },
    }
}

/// Le dernier paquet de chaque image arrive à cadence exacte ; ses horodatages avancent sur
/// l'horloge de [`DRIFT_MS_PER_HOUR`].
fn video_drift(mux: TstdMux, aus: &[Au], rate: u64) -> anyhow::Result<TstdMux> {
    let first = aus.first().context("aucune image")?.dts;
    let end = slot_tick(rate, 2 * DRIFT_SLOTS) / 300;
    let mut plan = Vec::new();
    let mut out = Vec::new();
    for (k, au) in (0..).zip(aus) {
        ensure!(
            au.dts - first == 3600 * k,
            "cadence de 25 images/s attendue"
        );
        let au = test_au(au, first, end + DRIFT_MARGIN, DRIFT_MS_PER_HOUR);
        let len = au.bytes.len() + if au.dts.is_some() { 19 } else { 14 };
        let packets = len.div_ceil(TS_PACKET - 4);
        ensure!(
            packets <= DRIFT_VIDEO_SLOTS,
            "image {k} : {len} octets, trop pour ses places"
        );
        for p in 0..packets {
            let payload = (len - p * (TS_PACKET - 4)).min(TS_PACKET - 4);
            plan.push(PacketPlan {
                at: slot_tick(rate, (k + 2) * DRIFT_SLOTS - (packets - p) as u64),
                pid: VIDEO_PID,
                adaptation: u8::try_from(TS_PACKET - 4 - payload)?,
                payload,
                duplicate: false,
            });
        }
        out.push(au);
    }
    Ok(mux.video(Codec::H264, out).place(plan))
}

/// Vidéo juste, audio qui prend [`AUDIO_DRIFT_MS_PER_HOUR`] de retard.
fn audio_drift(mux: TstdMux, aus: &[Au]) -> anyhow::Result<TstdMux> {
    let first = aus.first().context("aucune image")?.dts;
    let video = aus.iter().map(|a| test_au(a, first, 54_000, 0)).collect();
    // Trames de 24 ms pour des images de 40 ms.
    let frames = u32::try_from(aus.len())? * 5 / 3;
    Ok(mux
        .video(Codec::H264, video)
        .audio(frames, AUDIO_DRIFT_MS_PER_HOUR))
}

// ---------------------------------------------------------------------------------------------
// Vérification
// ---------------------------------------------------------------------------------------------

/// Fichier de moins de 5 Mo, une access unit par PES, chacune arrivée avant son DTS. Le contenu du
/// HRD, du VBV et des horodatages est contrôlé par le test `corpus_timing` de `ma-testkit`.
pub(super) fn verify(e: &Entry, path: &Path) -> anyhow::Result<()> {
    let ts = std::fs::read(path)?;
    ensure!(ts.len() < MAX_BYTES, "{} : {} octets", e.name, ts.len());
    let aus = access_units(&ts)?;
    ensure!(
        aus.len() == e.frames as usize && aus.iter().all(|a| a.pts >= a.dts),
        "{} : {} access units, ou PTS avant le DTS",
        e.name,
        aus.len()
    );
    let ends = arrivals(&ts);
    ensure!(
        ends.len() == aus.len(),
        "{} : {} arrivées",
        e.name,
        ends.len()
    );
    for (k, (au, end)) in aus.iter().zip(ends).enumerate() {
        ensure!(
            au.dts * 300 > end,
            "{} : image {k} arrivée après son DTS",
            e.name
        );
    }
    Ok(())
}

/// Instant (27 MHz) du dernier paquet de chaque PES vidéo, interpolé entre PCR (extrapolé après le
/// dernier).
fn arrivals(ts: &[u8]) -> Vec<u64> {
    let packets = ts.as_chunks::<TS_PACKET>().0;
    let pcrs: Vec<(usize, u64)> = (0..)
        .zip(packets)
        .filter_map(|(n, p)| Some((n, inject::pcr_of(p)?)))
        .collect();
    let mut ends: Vec<usize> = Vec::new();
    for (n, p) in packets.iter().enumerate() {
        if inject::pid(p) == VIDEO_PID && p[3] & 0x10 != 0 {
            if p[1] & 0x40 != 0 {
                ends.push(n);
            }
            if let Some(last) = ends.last_mut() {
                *last = n;
            }
        }
    }
    if pcrs.len() < 2 {
        return Vec::new();
    }
    ends.into_iter()
        .map(|n| {
            let next = pcrs.partition_point(|p| p.0 <= n).clamp(1, pcrs.len() - 1);
            let (from, to) = (pcrs[next - 1], pcrs[next]);
            from.1 + n.saturating_sub(from.0) as u64 * (to.1 - from.1) / (to.0 - from.0) as u64
        })
        .collect()
}
