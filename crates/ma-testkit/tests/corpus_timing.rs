//! Corpus de timing (M8f) : chaque fichier porte bien les valeurs que sa recette annonce, lues par
//! `trace_headers`, `ffprobe` ou un lecteur de paquets écrit ici.

use std::collections::BTreeMap;

use ma_testkit::{
    TraceUnit, corpus_file, ffmpeg_es, ffprobe_packets, ffprobe_stream_packets, manifest,
    trace_headers,
};

fn units(name: &str) -> Vec<TraceUnit> {
    let mut units = trace_headers(&corpus_file(name));
    units.retain(|u| !u.extradata);
    units
}

/// Valeurs du champ `name` (indice compris), dans l'ordre du flux.
fn values(units: &[TraceUnit], name: &str) -> Vec<i64> {
    units
        .iter()
        .flat_map(|u| &u.fields)
        .filter(|f| f.name == name)
        .map(|f| f.value)
        .collect()
}

/// Seule valeur du champ `name`, présent dans chaque SPS.
fn one(units: &[TraceUnit], name: &str) -> i64 {
    let v = values(units, name);
    assert!(!v.is_empty(), "{name} absent");
    assert!(v.iter().all(|x| *x == v[0]), "{name} : {v:?}");
    v[0]
}

/// HRD NAL du 1er programme : (`BitRate`, `CpbSize`, `cbr_flag`).
fn hrd(units: &[TraceUnit]) -> (i64, i64, i64) {
    let v = |name: &str| one(units, name);
    (
        (v("bit_rate_value_minus1[0]") + 1) << (6 + v("bit_rate_scale")),
        (v("cpb_size_value_minus1[0]") + 1) << (4 + v("cpb_size_scale")),
        v("cbr_flag[0]"),
    )
}

/// HRD déclaré, SEI de timing sur chaque image et de mise en buffer sur chaque GOP ; les défauts des
/// fichiers fautifs, et eux seuls.
#[test]
fn corpus_hrd_fields_present() {
    let read: BTreeMap<&str, Vec<TraceUnit>> = [
        "h264_hrd_cbr",
        "h264_hrd_cbr_mp4",
        "h264_hrd_vbr",
        "h264_cpb_quarter",
        "h264_dpb_output_wrong",
        "hevc_hrd_vbr",
    ]
    .map(|n| (n, units(n)))
    .into();
    for (name, units) in &read {
        let e = manifest(name);
        let (frames, gops) = (e.frames as usize, (e.frames / e.gop) as usize);
        let removal = if e.codec == "hevc" {
            "au_cpb_removal_delay_minus1"
        } else {
            "cpb_removal_delay"
        };
        assert_eq!(values(units, removal).len(), frames, "{name}");
        // `trace_headers` n'indice pas toujours ce champ.
        let initial = units
            .iter()
            .flat_map(|u| &u.fields)
            .filter(|f| f.name.contains("initial_cpb_removal_delay["))
            .count();
        assert_eq!(initial, gops, "{name}");
        if e.codec == "h264" {
            assert_eq!(one(units, "fixed_frame_rate_flag"), 1, "{name}");
        }
    }
    let of = |name: &str| hrd(&read[name]);
    assert_eq!(of("h264_hrd_cbr"), (1_536_000, 768_000, 1));
    assert_eq!(of("h264_hrd_cbr_mp4"), of("h264_hrd_cbr"));
    assert_eq!(of("h264_hrd_vbr"), (2_000_000, 1_000_000, 0));
    assert_eq!(of("hevc_hrd_vbr"), (2_000_000, 1_000_000, 0));
    assert_eq!(of("h264_cpb_quarter"), (2_000_000, 250_000, 0));
    assert_eq!(of("h264_dpb_output_wrong"), of("h264_hrd_vbr"));

    // Champs différents de la source : (rang de l'unité, nom, avant, après).
    let source = &read["h264_hrd_vbr"];
    let changed = |name: &str| -> Vec<(usize, String, i64, i64)> {
        let ours = &read[name];
        assert_eq!(ours.len(), source.len(), "{name}");
        let mut out = Vec::new();
        for (n, (a, b)) in source.iter().zip(ours).enumerate() {
            assert_eq!(a.fields.len(), b.fields.len(), "{name}");
            for (x, y) in a.fields.iter().zip(&b.fields) {
                if x != y {
                    out.push((n, y.name.clone(), x.value, y.value));
                }
            }
        }
        out
    };
    for (_, name, before, after) in changed("h264_cpb_quarter") {
        assert_eq!((name.as_str(), before - after), ("cpb_size_scale", 2));
    }
    let wrong = changed("h264_dpb_output_wrong");
    assert_eq!(wrong.len(), 1, "{wrong:?}");
    assert_eq!(
        (wrong[0].1.as_str(), wrong[0].3 - wrong[0].2),
        ("dpb_output_delay", 2)
    );
}

/// Fautes d'un CPB NAL, simulé en entier : temps en 1 / (90 000 × `BitRate`) s.
#[derive(Debug, Default, PartialEq, Eq)]
struct CpbFaults {
    overflow: usize,
    underflow: usize,
    /// `initial_cpb_removal_delay` au-delà de C-15, ou de C-16 à débit constant.
    initial_delay: usize,
}

/// H.264 C.1.1, C.1.2 et C.3 ; H.265 C.2.2, C.2.3 et C.4 (mêmes équations pour ces flux).
fn cpb_faults(name: &str) -> CpbFaults {
    let units = units(name);
    let (rate, size, cbr) = hrd(&units);
    let (rate, size) = (i128::from(rate), i128::from(size));
    let hevc = manifest(name).codec == "hevc";
    // `ClockTick` en 90 kHz : l'image en HEVC, la trame en H.264.
    let clock = if hevc { 3600 } else { 1800 };
    // Par image : (délai et décalage initiaux, si un `buffering_period` les donne ; délai de retrait).
    let (mut initial, mut delays) = (None, Vec::new());
    for f in units.iter().flat_map(|u| &u.fields) {
        let value = i128::from(f.value);
        match f.name.split('[').next().unwrap_or_default() {
            n if n.ends_with("initial_cpb_removal_delay") => initial = Some((value, 0)),
            n if n.ends_with("initial_cpb_removal_delay_offset")
                || n.ends_with("initial_cpb_removal_offset") =>
            {
                initial = initial.map(|(delay, _)| (delay, value));
            }
            "cpb_removal_delay" => delays.push((initial.take(), value)),
            "au_cpb_removal_delay_minus1" => delays.push((initial.take(), value + 1)),
            _ => {}
        }
    }
    let packets = ffprobe_packets(&corpus_file(name));
    assert_eq!(packets.len(), delays.len(), "{name}");

    let mut faults = CpbFaults::default();
    // (début et fin d'arrivée, retrait, bits) des images.
    let mut aus: Vec<(i128, i128, i128, i128)> = Vec::new();
    let (mut anchor, mut params) = (0, (0, 0));
    for (n, (p, (period, delay))) in packets.iter().zip(&delays).enumerate() {
        let bits = i128::from(p.size) * 8;
        let before = aus.last().map_or(0, |a| a.1);
        if let Some(new) = period {
            params = *new;
        }
        let removal = match n {
            0 => params.0 * rate,
            _ => anchor + clock * delay * rate,
        };
        let mut lead = params.0;
        if period.is_some() {
            anchor = removal;
            // t_g,90 = (retrait − fin d'arrivée précédente), ici multiplié par le débit.
            let gap = removal - before;
            let late = params.0 * rate >= gap + rate;
            let early = cbr == 1 && (params.0 + 1) * rate <= gap;
            faults.initial_delay += usize::from(n > 0 && (late || early));
        } else {
            lead += params.1;
        }
        let start = if n == 0 || cbr == 1 {
            before
        } else {
            before.max(removal - lead * rate)
        };
        let end = start + bits * 90_000;
        faults.underflow += usize::from(end > removal);
        aus.push((start, end, removal, bits));
    }
    // Contenu juste avant chaque retrait.
    for &(_, _, t, _) in &aus {
        let content: i128 = aus
            .iter()
            .filter(|a| a.2 >= t)
            .map(|a| (t.min(a.1) - a.0).max(0))
            .sum();
        faults.overflow += usize::from(content > size * 90_000);
    }
    faults
}

/// HRD tenu par les flux sains, image par image ; seul le CPB divisé par quatre déborde.
#[test]
fn hrd_holds_but_for_the_quarter_cpb() {
    for name in [
        "h264_hrd_cbr",
        "h264_hrd_vbr",
        "hevc_hrd_vbr",
        "h264_dpb_output_wrong",
    ] {
        assert_eq!(cpb_faults(name), CpbFaults::default(), "{name}");
    }
    let quarter = cpb_faults("h264_cpb_quarter");
    assert!(quarter.overflow > 0, "{quarter:?}");
    assert_eq!((quarter.underflow, quarter.initial_delay), (0, 0));
    // Le MP4 porte le même flux élémentaire. Ses tailles d'échantillon ne se comparent pas au HRD telles
    // quelles : des longueurs de 4 octets y remplacent des codes de début de 3 ou 4.
    let es = |name: &str| ffmpeg_es(&corpus_file(name));
    let same = es("h264_hrd_cbr_mp4") == es("h264_hrd_cbr");
    assert!(same, "flux élémentaires différents");
}

/// T-STD (H.222.0 §2.4.2, §2.14.3.1, §2.17.2). TB ne déborde pas : le multiplex ne dépasse pas son
/// débit de sortie. EB se remplit plus vite que le flux n'arrive : MB déborde quand le contenu des
/// deux dépasse leurs tailles réunies. Chaque image arrive avant son DTS.
#[test]
fn transport_buffers_hold() {
    // (entrée, sortie de TB en bit/s, EB + MB en bits) : BSmux + BSoh + CPB du niveau 3 (12 Mbit) en
    // H.264, du niveau 2.1 (3,3 Mbit) en HEVC, VBV du niveau principal en MPEG-2.
    let mpeg2 = (18_000_000, 60_000 + 20_000 + 1_835_008);
    let h264 = 48_000 + 16_000 + 12_000_000;
    let h264_vbr = (2_400_000, h264);
    let files = [
        ("h264_hrd_cbr", (1_843_200, h264)),
        ("h264_hrd_vbr", h264_vbr),
        ("h264_cpb_quarter", h264_vbr),
        ("h264_dpb_output_wrong", h264_vbr),
        ("hevc_hrd_vbr", (2_200_000, 13_200 + 4_400 + 3_300_000)),
        ("mpeg2_vbv_cbr", mpeg2),
        ("mpeg2_vbv_vbr", mpeg2),
        ("mpeg2_vbv_under", mpeg2),
        ("mpeg2_pulldown", mpeg2),
    ];
    for (name, (leak, size)) in files {
        let entry = manifest(name);
        let source = entry.derived_from.as_deref().map(manifest);
        let muxrate = entry.muxrate().or_else(|| source?.muxrate());
        assert!(muxrate.unwrap() <= leak, "{name}");
        let pes = arrivals(name);
        let mut most = 0;
        for (k, p) in pes.iter().enumerate() {
            assert!(p.end < p.dts, "{name} : image {k}");
            // Avant le retrait de l'image `k` : tout ce qui est arrivé, moins les images d'avant.
            let content: usize = pes[k..]
                .iter()
                .flat_map(|q| &q.packets)
                .filter(|(at, _)| *at <= p.dts)
                .map(|(_, bytes)| bytes * 8)
                .sum();
            most = most.max(content);
        }
        assert!(most <= size, "{name} : {most} bits pour {size}");
    }
}

/// `vbv_delay` écrit à débit constant seulement ; une seule image grossie, dans son VBV.
#[test]
fn mpeg2_vbv_fields() {
    let cbr = values(&units("mpeg2_vbv_cbr"), "vbv_delay");
    assert_eq!(cbr.len(), 130);
    assert!(cbr.iter().all(|d| *d < 0xFFFF));
    for name in ["mpeg2_vbv_vbr", "mpeg2_vbv_under", "mpeg2_pulldown"] {
        let u = units(name);
        assert_eq!(values(&u, "vbv_delay"), [0xFFFF; 130], "{name}");
        assert_eq!(one(&u, "vbv_buffer_size_value"), 74, "{name}");
        assert_eq!(one(&u, "bit_rate_value"), 8750, "{name}");
    }
    let sizes = |name: &str| -> Vec<u32> {
        let packets = ffprobe_stream_packets(&corpus_file(name), 0x100);
        packets.iter().map(|p| p.size).collect()
    };
    let (before, after) = (sizes("mpeg2_vbv_vbr"), sizes("mpeg2_vbv_under"));
    let grown: Vec<(u32, u32)> = before
        .into_iter()
        .zip(after)
        .filter(|(a, b)| a != b)
        .collect();
    assert_eq!(grown.len(), 1, "{grown:?}");
    let (a, b) = grown[0];
    assert!(b > a && b * 8 < 74 * 16_384, "{a} -> {b}");
}

/// Images absentes du VBV, même en partie, à leur retrait. H.262 C.3.2 (`vbv_delay` = 0xFFFF) : départ
/// buffer plein, entrée au débit déclaré, suspendue quand il est plein.
fn vbv_underflows(name: &str) -> usize {
    const SIZE: i64 = 74 * 16_384;
    let packets = ffprobe_packets(&corpus_file(name));
    let (mut content, mut last, mut late) = (SIZE, packets[0].dts.unwrap(), 0);
    for p in &packets {
        let dts = p.dts.unwrap();
        content = SIZE.min(content + (dts - last) * 3_500_000 / 90_000);
        last = dts;
        let bits = i64::from(p.size) * 8;
        late += usize::from(bits > content);
        content -= bits;
    }
    late
}

#[test]
fn only_the_padded_picture_empties_the_vbv() {
    assert_eq!(vbv_underflows("mpeg2_vbv_vbr"), 0);
    assert_eq!(vbv_underflows("mpeg2_pulldown"), 0);
    assert_eq!(vbv_underflows("mpeg2_vbv_under"), 1);
}

/// 3:2 : trois trames, deux trames, parité continue, PTS à la durée affichée.
#[test]
fn pulldown_alternates_three_and_two_fields() {
    let u = units("mpeg2_pulldown");
    assert_eq!(one(&u, "progressive_sequence"), 0);
    assert_eq!(one(&u, "frame_rate_code"), 5);
    assert_eq!(one(&u, "progressive_frame"), 1);
    let (tff, rff) = (
        values(&u, "top_field_first"),
        values(&u, "repeat_first_field"),
    );
    let packets = ffprobe_packets(&corpus_file("mpeg2_pulldown"));
    assert_eq!((tff.len(), packets.len()), (130, 130));
    let mut shown: Vec<_> = packets
        .iter()
        .zip(tff.iter().zip(&rff))
        .map(|(p, (t, r))| (p.pts.unwrap(), *t, *r))
        .collect();
    shown.sort_unstable();
    for (i, w) in shown.windows(2).enumerate() {
        assert_eq!(w[1].0 - w[0].0, 1500 * (2 + w[0].2), "image {i}");
        assert_eq!(w[0].2, i64::from(i % 2 == 0), "image {i}");
        // Un nombre impair de trames change la parité de la suivante.
        assert_eq!(w[1].1, w[0].1 ^ w[0].2, "image {i}");
    }
}

/// PES vidéo d'un TS, instants en 27 MHz.
struct Arrival {
    dts: i64,
    /// Arrivée du dernier octet.
    end: i64,
    /// (arrivée du dernier octet, octets de PES) de chaque paquet.
    packets: Vec<(i64, usize)>,
}

fn arrivals(name: &str) -> Vec<Arrival> {
    let ts = std::fs::read(corpus_file(name)).unwrap();
    let stamp = |b: &[u8]| {
        let v = |i: usize| i64::from(b[i]);
        (v(0) >> 1 & 7) << 30 | v(1) << 22 | (v(2) >> 1) << 15 | v(3) << 7 | v(4) >> 1
    };
    // (octet, PCR) ; dans `pes`, des octets d'abord, des instants ensuite.
    let (mut pcrs, mut pes) = (Vec::<(i64, i64)>::new(), Vec::<Arrival>::new());
    for (first, p) in (0..).step_by(188).zip(ts.chunks(188)) {
        let mut at = 4;
        if p[3] & 0x20 != 0 {
            at = 5 + usize::from(p[4]);
            if p[4] >= 7 && p[5] & 0x10 != 0 {
                let v = p[6..12].iter().fold(0, |a, &b| a << 8 | i64::from(b));
                pcrs.push((first + 10, (v >> 15) * 300 + (v & 0x1FF)));
            }
        }
        if u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]) != 0x100 || at == 188 {
            continue;
        }
        if p[1] & 0x40 != 0 {
            let h = &p[at..];
            let dts = if h[7] >> 6 == 3 { 14 } else { 9 };
            pes.push(Arrival {
                dts: stamp(&h[dts..dts + 5]) * 300,
                end: 0,
                packets: Vec::new(),
            });
        }
        let last = pes.last_mut().unwrap();
        last.packets.push((first + 187, 188 - at));
    }
    for p in &mut pes {
        for (at, _) in &mut p.packets {
            let next = pcrs.partition_point(|c| c.0 <= *at);
            let next = next.clamp(1, pcrs.len() - 1);
            let (from, to) = (pcrs[next - 1], pcrs[next]);
            *at = from.1 + (*at - from.0) * (to.1 - from.1) / (to.0 - from.0);
        }
        p.end = p.packets.last().unwrap().0;
    }
    pes
}

/// Marge avant décodage qui baisse de 660 ms par heure, et passe une seule fois sous 40 ms.
#[test]
fn drift_moves_the_margin() {
    const MS: i64 = 27_000;
    let margins: Vec<i64> = arrivals("ts_drift_660")
        .iter()
        .map(|p| p.dts - p.end)
        .collect();
    assert_eq!(margins.len(), 1500);
    assert!(margins.windows(2).all(|w| w[1] <= w[0]));
    assert!(margins[0] > 45 * MS && margins[1499] < 35 * MS);
    // 1 499 images de 40 ms ; un tick de 90 kHz près.
    let want = 660 * MS * 1499 / 90_000;
    assert!((margins[0] - margins[1499] - want).abs() <= 300);
}

/// L'audio s'écarte de la vidéo de 100 ms par heure ; la vidéo est à sa cadence.
#[test]
fn audio_drifts_from_the_video() {
    let path = corpus_file("ts_audio_drift_100");
    let pts = |pid: u16| -> Vec<i64> {
        let mut v: Vec<i64> = ffprobe_stream_packets(&path, pid)
            .iter()
            .map(|p| p.pts.unwrap())
            .collect();
        v.sort_unstable();
        v
    };
    let (video, audio) = (pts(0x100), pts(0x101));
    assert_eq!((video.len(), audio.len()), (1500, 2500));
    assert_eq!(video[0], audio[0]);
    assert!(video.windows(2).all(|w| w[1] - w[0] == 3600));
    for (k, t) in (0..).zip(&audio) {
        assert_eq!(t - audio[0], k * 2160 + k * 2160 / 36_000);
    }
}

/// PTS irréguliers, toujours croissants ; ni `pic_timing`, ni HRD.
#[test]
fn irregular_mp4_has_no_timing_sei() {
    let mut pts: Vec<i64> = ffprobe_packets(&corpus_file("mp4_irregular_pts"))
        .iter()
        .map(|p| p.pts.unwrap())
        .collect();
    pts.sort_unstable();
    let mut steps: Vec<i64> = pts.windows(2).map(|w| w[1] - w[0]).collect();
    steps.sort_unstable();
    steps.dedup();
    assert_eq!(pts.len(), 125);
    assert_eq!(steps, [2520, 4320]);
    // Le SPS est dans l'`avcC`, donc dans l'`extradata`.
    let u = trace_headers(&corpus_file("mp4_irregular_pts"));
    assert_eq!(values(&u, "cpb_removal_delay"), [] as [i64; 0]);
    assert_eq!(one(&u, "nal_hrd_parameters_present_flag"), 0);
}
