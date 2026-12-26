use super::*;

// Lecture indépendante des octets écrits (sans les fonctions de réécriture du module quand le
// test porte sur elles).

fn be16(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes(b[at..at + 2].try_into().unwrap())
}
fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(b[at..at + 4].try_into().unwrap())
}
fn be64(b: &[u8], at: usize) -> u64 {
    u64::from_be_bytes(b[at..at + 8].try_into().unwrap())
}
fn kind(b: &[u8], at: usize) -> FourCc {
    b[at + 4..at + 8].try_into().unwrap()
}
/// (en-tête, taille) de la boîte à `at`, bornée par `end`.
fn head(b: &[u8], at: usize, end: usize) -> (usize, usize) {
    match be32(b, at) {
        0 => (8, end - at),
        1 => (16, usize::try_from(be64(b, at + 8)).unwrap()),
        s => (8, s as usize),
    }
}

/// Décalage des filles dans le corps des conteneurs que le test connaît.
fn child_skip(b: &[u8], at: usize, hdr: usize) -> Option<usize> {
    Some(match &kind(b, at) {
        b"moov" | b"trak" | b"mdia" | b"minf" | b"dinf" | b"stbl" | b"edts" | b"mvex" | b"moof"
        | b"traf" | b"sinf" | b"schi" | b"wave" | b"tref" => 0,
        b"stsd" | b"dref" => 8,
        b"avc1" | b"hvc1" | b"mp4v" | b"encv" => 78,
        b"mp4a" | b"enca" | b"ac-3" => match be16(b, at + hdr + 8) {
            1 => 44,
            2 => 64,
            _ => 28,
        },
        _ => return None,
    })
}

/// Chaque boîte de `start..end` tient exactement, filles comprises.
fn walk(b: &[u8], start: usize, end: usize) -> usize {
    let mut at = start;
    let mut count = 0;
    while at < end {
        assert!(at + 8 <= end, "en-tête coupé à {at}");
        let (hdr, size) = head(b, at, end);
        assert!(size >= hdr && at + size <= end, "taille fausse à {at}");
        count += 1;
        if let Some(skip) = child_skip(b, at, hdr) {
            let body = at + hdr + skip;
            // Terminateur de `wave` : 8 octets nuls.
            let stop = if &kind(b, at) == b"wave" {
                at + size - 8
            } else {
                at + size
            };
            // `mp4a` de 12 octets dans un `wave` : pas une entrée, pas de filles.
            if body <= stop {
                count += walk(b, body, stop);
            }
        }
        at += size;
    }
    assert_eq!(at, end);
    count
}

fn avc_entry() -> SampleEntrySpec {
    SampleEntrySpec::Avc {
        config: vec![1, 0x64, 0, 0x1F, 0xFF, 0xE0, 0],
        width: 320,
        height: 240,
    }
}

fn samples(track: u8, n: usize, size: impl Fn(usize) -> usize) -> Vec<SampleSpec> {
    (0..n)
        .map(|i| SampleSpec {
            data: (0..size(i))
                .map(|k| {
                    track
                        ^ u8::try_from(i % 256).unwrap().wrapping_mul(7)
                        ^ u8::try_from(k % 256).unwrap()
                })
                .collect(),
            duration: 1000,
            cts: if i % 3 == 1 { 2000 } else { 0 },
            sync: i % 5 == 0,
            entry: 1,
        })
        .collect()
}

fn two_tracks(n: usize, uniform: bool) -> Vec<TrackSpec> {
    let size = move |i: usize| if uniform { 40 } else { 20 + i * 13 % 50 };
    vec![
        TrackSpec {
            track_id: 1,
            handler: *b"vide",
            timescale: 25_000,
            language: *b"und",
            entries: vec![avc_entry()],
            samples: samples(1, n, size),
            edits: vec![EditSpec {
                duration: 1000,
                media_time: 2000,
                rate: 0x0001_0000,
            }],
            length_size: 4,
        },
        TrackSpec {
            track_id: 2,
            handler: *b"soun",
            timescale: 48_000,
            language: *b"fra",
            entries: vec![SampleEntrySpec::Mp4a {
                esds: aac_esds(&[0x11, 0x90]),
                rate: 48_000,
                channels: 2,
                qt_version: 0,
            }],
            samples: samples(2, n + 3, size)
                .into_iter()
                .map(|s| SampleSpec {
                    cts: 0,
                    sync: true,
                    ..s
                })
                .collect(),
            edits: Vec::new(),
            length_size: 4,
        },
    ]
}

fn spec(layout: Layout, tracks: Vec<TrackSpec>) -> Mp4Spec {
    Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"iso6", *b"mp41"])),
        movie_timescale: 1000,
        tracks,
        layout,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    }
}

fn fragmented(n: u32, defaults_in: DefaultsIn, one_track: bool) -> Layout {
    Layout::Fragmented {
        samples_per_fragment: n,
        sidx: true,
        styp: Some(vec![*b"msdh", *b"msix"]),
        tfdt: true,
        one_track_per_fragment: one_track,
        defaults_in,
    }
}

/// (offset, taille) des échantillons d'un `trak` d'après `stsc`, `stsz`|`stz2`, `stco`|`co64`.
fn table_samples(b: &[u8], trak: (usize, usize)) -> Vec<(u64, usize)> {
    let stbl_path: [FourCc; 4] = [*b"trak", *b"mdia", *b"minf", *b"stbl"];
    // Le chemin est relatif au `trak` : on parcourt ses filles à la main.
    let mut at = trak.0 + 8;
    for want in &stbl_path[1..] {
        let end = trak.0 + trak.1;
        loop {
            let (_, size) = head(b, at, end);
            if &kind(b, at) == want {
                break;
            }
            at += size;
        }
        at += 8;
    }
    let stbl_end = at - 8 + head(b, at - 8, b.len()).1;
    let mut boxes = std::collections::HashMap::new();
    while at < stbl_end {
        let (_, size) = head(b, at, stbl_end);
        boxes.insert(kind(b, at), at);
        at += size;
    }
    let sizes: Vec<usize> = if let Some(&z) = boxes.get(b"stsz") {
        let count = be32(b, z + 16) as usize;
        (0..count)
            .map(|i| be32(b, z + 20 + 4 * i) as usize)
            .collect()
    } else {
        let z = boxes[b"stz2"];
        let field = b[z + 15];
        let count = be32(b, z + 16) as usize;
        (0..count)
            .map(|i| match field {
                8 => b[z + 20 + i] as usize,
                16 => be16(b, z + 20 + 2 * i) as usize,
                f => panic!("field_size {f}"),
            })
            .collect()
    };
    let chunks: Vec<u64> = if let Some(&c) = boxes.get(b"stco") {
        (0..be32(b, c + 12) as usize)
            .map(|i| u64::from(be32(b, c + 16 + 4 * i)))
            .collect()
    } else {
        let c = boxes[b"co64"];
        (0..be32(b, c + 12) as usize)
            .map(|i| be64(b, c + 16 + 8 * i))
            .collect()
    };
    let stsc = boxes[b"stsc"];
    let runs: Vec<(u32, u32)> = (0..be32(b, stsc + 12) as usize)
        .map(|i| (be32(b, stsc + 16 + 12 * i), be32(b, stsc + 20 + 12 * i)))
        .collect();
    let mut out = Vec::new();
    let mut s = 0;
    for (ci, &off) in chunks.iter().enumerate() {
        let chunk = u32::try_from(ci + 1).unwrap();
        let per = runs.iter().rev().find(|r| r.0 <= chunk).unwrap().1;
        let mut pos = off;
        for _ in 0..per {
            out.push((pos, sizes[s]));
            pos += sizes[s] as u64;
            s += 1;
        }
    }
    assert_eq!(s, sizes.len());
    out
}

#[test]
fn plain_sizes_and_offsets_consistent() {
    for layout in [Layout::MoovFirst, Layout::MoovLast] {
        for (co64, stz2) in [(false, false), (true, true)] {
            let mut sp = spec(layout.clone(), two_tracks(30, false));
            sp.co64 = co64;
            sp.stz2 = stz2;
            let b = build(&sp);
            assert!(walk(&b, 0, b.len()) > 20);
            let top: Vec<FourCc> = top_level(&b).iter().map(|t| t.1).collect();
            match layout {
                Layout::MoovFirst => assert_eq!(top, [*b"ftyp", *b"moov", *b"mdat"]),
                _ => assert_eq!(top, [*b"ftyp", *b"mdat", *b"moov"]),
            }
            let traks = find_boxes(&b, &[*b"moov", *b"trak"]);
            assert_eq!(traks.len(), 2);
            for (t, trak) in sp.tracks.iter().zip(traks) {
                let got = table_samples(&b, trak);
                assert_eq!(got.len(), t.samples.len());
                for ((off, size), s) in got.iter().zip(&t.samples) {
                    let off = usize::try_from(*off).unwrap();
                    assert_eq!(&b[off..off + size], &s.data[..]);
                }
            }
        }
    }
}

#[test]
fn moov_contents_follow_the_spec() {
    let mut sp = spec(Layout::MoovFirst, two_tracks(12, false));
    sp.pssh = vec![PsshSpec {
        system: [7; 16],
        kids: vec![[1; 16]],
    }];
    let b = build(&sp);
    assert_eq!(find_boxes(&b, &[*b"moov", *b"pssh"]).len(), 1);
    let stbl = [*b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl"];
    let at = |k: &FourCc| {
        let mut p = stbl.to_vec();
        p.push(*k);
        find_boxes(&b, &p)
    };
    // `ctts` et `stss` seulement pour la vidéo (décalages non nuls, échantillons non synchrones).
    assert_eq!(at(b"ctts").len(), 1);
    assert_eq!(at(b"stss").len(), 1);
    assert_eq!(at(b"stsd").len(), 2);
    let stss = at(b"stss")[0].0;
    let syncs: Vec<u32> = (0..be32(&b, stss + 12) as usize)
        .map(|i| be32(&b, stss + 16 + 4 * i))
        .collect();
    assert_eq!(syncs, [1, 6, 11]);
    assert_eq!(
        find_boxes(&b, &[*b"moov", *b"trak", *b"edts", *b"elst"]).len(),
        1
    );
    assert_eq!(
        find_boxes(&b, &[*b"moov", *b"trak", *b"mdia", *b"minf", *b"vmhd"]).len(),
        1
    );
    assert_eq!(
        find_boxes(&b, &[*b"moov", *b"trak", *b"mdia", *b"minf", *b"smhd"]).len(),
        1
    );
    // `mdhd` : timescale, durée, langue.
    let mdhd = find_boxes(&b, &[*b"moov", *b"trak", *b"mdia", *b"mdhd"]);
    assert_eq!(be32(&b, mdhd[1].0 + 20), 48_000);
    assert_eq!(be32(&b, mdhd[1].0 + 24), 15_000);
    let lang = be16(&b, mdhd[1].0 + 28);
    assert_eq!(
        [(lang >> 10) & 31, (lang >> 5) & 31, lang & 31].map(|c| u8::try_from(c).unwrap() + 0x60),
        *b"fra"
    );
    // Sans `ftyp` (MOV).
    sp.ftyp = None;
    let mov = build(&sp);
    assert_eq!(top_level(&mov)[0].1, *b"moov");
}

#[test]
fn qt_sound_descriptions_nest_esds_in_wave() {
    for v in [1u8, 2] {
        let mut tracks = two_tracks(4, false);
        tracks[1].entries = vec![SampleEntrySpec::Mp4a {
            esds: aac_esds(&[0x11, 0x90]),
            rate: 48_000,
            channels: 2,
            qt_version: v,
        }];
        let mut sp = spec(Layout::MoovFirst, tracks);
        sp.ftyp = Some((*b"qt  ", vec![*b"qt  "]));
        let b = build(&sp);
        walk(&b, 0, b.len());
        let path = [
            *b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"stsd", *b"mp4a", *b"wave",
            *b"esds",
        ];
        assert_eq!(find_boxes(&b, &path).len(), 1, "version {v}");
    }
}

#[test]
fn encrypted_entry_carries_sinf() {
    let mut tracks = two_tracks(4, false);
    tracks[0].entries = vec![SampleEntrySpec::Encrypted {
        inner: Box::new(avc_entry()),
        scheme: *b"cenc",
        kid: [9; 16],
    }];
    let b = build(&spec(Layout::MoovFirst, tracks));
    let base = [
        *b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"stsd", *b"encv",
    ];
    let mut p = base.to_vec();
    p.extend([*b"sinf", *b"frma"]);
    let frma = find_boxes(&b, &p);
    assert_eq!(&b[frma[0].0 + 8..frma[0].0 + 12], b"avc1");
    p.truncate(base.len() + 1);
    p.extend([*b"schi", *b"tenc"]);
    let tenc = find_boxes(&b, &p)[0].0;
    assert_eq!(&b[tenc + 16..tenc + 32], &[9; 16]);
}

/// Pour chaque `moof` : (rang, données de chaque `traf` lues par `data_offset` et `trun`).
fn fragment_data(b: &[u8]) -> Vec<Vec<(u32, Vec<Vec<u8>>)>> {
    let mut out = Vec::new();
    let top = top_level(b);
    // Tailles par défaut du `trex`, par piste.
    let trex: std::collections::HashMap<u32, usize> =
        find_boxes(b, &[*b"moov", *b"mvex", *b"trex"])
            .iter()
            .map(|t| (be32(b, t.0 + 12), be32(b, t.0 + 24) as usize))
            .collect();
    for (i, &(moof, k, msize)) in top.iter().enumerate() {
        if k != *b"moof" {
            continue;
        }
        let &(mdat, _, mdat_size) = top[i + 1..].iter().find(|t| t.1 == *b"mdat").unwrap();
        let mut trafs = Vec::new();
        let mut at = moof + 8;
        while at < moof + msize {
            let (_, size) = head(b, at, moof + msize);
            if &kind(b, at) == b"traf" {
                let mut c = at + 8;
                let (mut id, mut def_size, mut base) = (0, 0, moof);
                let mut data = Vec::new();
                while c < at + size {
                    let (_, cs) = head(b, c, at + size);
                    match &kind(b, c) {
                        b"tfhd" => {
                            let tf_flags = be32(b, c + 8) & 0xFF_FFFF;
                            id = be32(b, c + 12);
                            def_size = trex.get(&id).copied().unwrap_or(0);
                            // `base_data_offset` explicite (FFmpeg sans `default_base_moof`),
                            // sinon `default-base-is-moof`.
                            if tf_flags & 1 != 0 {
                                base = usize::try_from(be64(b, c + 16)).unwrap();
                            } else {
                                assert_ne!(tf_flags & 0x02_0000, 0, "default-base-is-moof");
                                base = moof;
                            }
                            let mut f = c + 16;
                            for (bit, len) in [(1, 8), (2, 4), (8, 4)] {
                                if tf_flags & bit != 0 {
                                    f += len;
                                }
                            }
                            if tf_flags & 0x10 != 0 {
                                def_size = be32(b, f) as usize;
                            }
                        }
                        b"trun" => {
                            let fl = be32(b, c + 8) & 0xFF_FFFF;
                            let count = be32(b, c + 12) as usize;
                            assert_ne!(fl & 1, 0);
                            let off = be32(b, c + 16) as usize;
                            let mut f = c + 20 + if fl & 4 != 0 { 4 } else { 0 };
                            let mut pos = base + off;
                            assert!(pos >= mdat + 8 && pos <= mdat + mdat_size);
                            for _ in 0..count {
                                let mut size = def_size;
                                if fl & 0x100 != 0 {
                                    f += 4;
                                }
                                if fl & 0x200 != 0 {
                                    size = be32(b, f) as usize;
                                    f += 4;
                                }
                                f += [0x400, 0x800].iter().filter(|&&x| fl & x != 0).count() * 4;
                                assert!(pos + size <= mdat + mdat_size);
                                data.push(b[pos..pos + size].to_vec());
                                pos += size;
                            }
                        }
                        _ => {}
                    }
                    c += cs;
                }
                trafs.push((id, data));
            }
            at += size;
        }
        out.push(trafs);
    }
    out
}

#[test]
fn fragmented_trun_offsets_point_into_mdat() {
    for one_track in [false, true] {
        let tracks = two_tracks(23, false);
        let b = build(&spec(
            fragmented(5, DefaultsIn::Trun, one_track),
            tracks.clone(),
        ));
        walk(&b, 0, b.len());
        let frags = fragment_data(&b);
        // Vidéo : 23 échantillons (5 fragments), son : 26 (6).
        assert_eq!(frags.len(), if one_track { 11 } else { 6 });
        for t in &tracks {
            let got: Vec<Vec<u8>> = frags
                .iter()
                .flatten()
                .filter(|(id, _)| *id == t.track_id)
                .flat_map(|(_, d)| d.clone())
                .collect();
            let want: Vec<Vec<u8>> = t.samples.iter().map(|s| s.data.clone()).collect();
            assert_eq!(got, want);
        }
        let top: Vec<FourCc> = top_level(&b).iter().map(|t| t.1).take(6).collect();
        assert_eq!(
            top,
            [*b"ftyp", *b"moov", *b"styp", *b"sidx", *b"moof", *b"mdat"]
        );
    }
}

#[test]
fn emsg_before_its_fragment() {
    let mut sp = spec(
        fragmented(5, DefaultsIn::Trun, false),
        two_tracks(12, false),
    );
    sp.emsg = vec![EmsgSpec {
        version: 1,
        scheme: "urn:test".into(),
        value: "1".into(),
        timescale: 1000,
        time: 5000,
        duration: 100,
        id: 1,
        data: vec![1, 2, 3],
        before_fragment: 1,
    }];
    let b = build(&sp);
    walk(&b, 0, b.len());
    let top: Vec<FourCc> = top_level(&b).iter().map(|t| t.1).collect();
    let second_moof = top
        .iter()
        .enumerate()
        .filter(|(_, k)| **k == *b"moof")
        .nth(1)
        .unwrap()
        .0;
    assert_eq!(top[second_moof - 1], *b"emsg");
    assert_eq!(top.iter().filter(|k| **k == *b"emsg").count(), 1);
}

#[test]
fn largesize_and_size_zero() {
    let mut f = BoxBuf::new(*b"free");
    f.bytes(&[1, 2, 3]);
    let large = f.clone().large().finish();
    assert_eq!(large[..4], [0, 0, 0, 1]);
    assert_eq!(&large[4..8], b"free");
    assert_eq!(be64(&large, 8), 19);
    assert_eq!(large[16..], [1, 2, 3]);
    let zero = f.clone().to_end().finish();
    assert_eq!(be32(&zero, 0), 0);
    assert_eq!(zero.len(), 11);
    assert_eq!(be32(&f.clone().size_override(100).finish(), 0), 100);
    assert_eq!(be64(&f.clone().large().size_override(7).finish(), 8), 7);
    let mut full = BoxBuf::full(*b"tfdt", 1, 0x02_0001);
    full.u64(5);
    assert_eq!(
        full.finish(),
        [
            0, 0, 0, 20, b't', b'f', b'd', b't', 1, 2, 0, 1, 0, 0, 0, 0, 0, 0, 0, 5
        ]
    );
    // Réécriture : `largesize` lu, taille nulle jusqu'à la fin.
    let mut file = large.clone();
    file.extend(zero);
    assert_eq!(top_level(&file), [(0, *b"free", 19), (19, *b"free", 11)]);
}

fn es(name: &str) -> Vec<u8> {
    std::fs::read(crate::corpus_file(name)).unwrap()
}

/// Unités (sans code de début ni zéros de fin) d'un échantillon à longueur préfixée.
fn prefixed_units(data: &[u8], n: usize) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let len = data[at..at + n]
            .iter()
            .fold(0usize, |a, &x| (a << 8) | x as usize);
        out.push(&data[at + n..at + n + len]);
        at += n + len;
    }
    assert_eq!(at, data.len());
    out
}

fn h264_roundtrip(annexb: &[u8], n: u8) {
    let (config, samples) = es_samples(annexb, Codec::H264, n, 3600);
    assert_eq!(samples.len(), 250);
    assert_eq!(config[0], 1);
    assert_eq!(config[4], 0xFC | (n - 1));
    let units = crate::annexb_units(annexb, true);
    let sps = units.iter().find(|u| u.1[0] & 0x1F == 7).unwrap().1;
    let pps = units.iter().find(|u| u.1[0] & 0x1F == 8).unwrap().1;
    assert_eq!(config[5], 0xE1);
    assert_eq!(be16(&config, 6) as usize, sps.len());
    assert_eq!(&config[8..8 + sps.len()], sps);
    let p = 8 + sps.len();
    assert_eq!(config[p], 1);
    assert_eq!(&config[p + 3..p + 3 + pps.len()], pps);
    // Unités des échantillons = unités du flux, jeux de paramètres retirés.
    let got: Vec<&[u8]> = samples
        .iter()
        .flat_map(|s| prefixed_units(&s.data, n as usize))
        .collect();
    let want: Vec<&[u8]> = units
        .iter()
        .map(|u| u.1)
        .filter(|u| !matches!(u[0] & 0x1F, 7 | 8))
        .collect();
    assert_eq!(got, want);
    assert_eq!(samples.iter().filter(|s| s.sync).count(), 10);
    assert!(samples.iter().all(|s| s.duration == 3600 && s.entry == 1));
    assert!(samples.iter().all(|s| s.cts >= 0) && samples.iter().any(|s| s.cts > 0));
    // Présentation : les instants dts + cts couvrent 0..250 images sans doublon.
    let mut pts: Vec<i64> = samples
        .iter()
        .enumerate()
        .map(|(i, s)| i64::try_from(i).unwrap() * 3600 + i64::from(s.cts))
        .collect();
    pts.sort_unstable();
    let first = pts[0];
    assert!(
        pts.iter()
            .enumerate()
            .all(|(i, p)| p - first == i64::try_from(i).unwrap() * 3600)
    );
}

#[test]
fn es_samples_h264_roundtrip() {
    let annexb = es("es_h264");
    h264_roundtrip(&annexb, 4);
    h264_roundtrip(&annexb, 2);
    // Longueur sur 1 octet : les tranches de `es_h264` dépassent 255 octets ; même flux, unités
    // coupées à 200 octets (le découpeur ne lit que les en-têtes).
    let mut short = Vec::new();
    for (_, u) in crate::annexb_units(&annexb, true) {
        short.extend([0, 0, 0, 1]);
        short.extend(&u[..u.len().min(200)]);
    }
    h264_roundtrip(&short, 1);
    let too_long = std::panic::catch_unwind(|| es_samples(&annexb, Codec::H264, 1, 3600));
    assert!(too_long.is_err());
}

#[test]
fn es_samples_hevc_and_mpeg2() {
    let (config, samples) = es_samples(&es("es_hevc"), Codec::Hevc, 4, 1800);
    assert_eq!(samples.len(), 250);
    assert_eq!(config[0], 1);
    assert_eq!(config[21] & 3, 3);
    // Trois tableaux : VPS, SPS, PPS.
    assert_eq!(config[22], 3);
    assert_eq!([config[23] & 0x3F], [32]);
    let (config, samples) = es_samples(&es("es_mpeg2"), Codec::Mpeg2, 4, 3600);
    assert_eq!(config.len(), 0);
    assert_eq!(samples.len(), 125);
    assert!(samples[0].sync);
    let joined: Vec<u8> = samples.iter().flat_map(|s| s.data.clone()).collect();
    assert_eq!(joined, es("es_mpeg2"));
}

#[test]
fn set_track_id_patches_all() {
    let mut b = build(&spec(
        fragmented(5, DefaultsIn::Trun, false),
        two_tracks(12, false),
    ));
    // tkhd + trex + un tfhd par fragment (3).
    assert_eq!(set_track_id(&mut b, 1, 7), 5);
    let track_headers = find_boxes(&b, &[*b"moov", *b"trak", *b"tkhd"]);
    assert_eq!(be32(&b, track_headers[0].0 + 20), 7);
    assert_eq!(be32(&b, track_headers[1].0 + 20), 2);
    let extends = find_boxes(&b, &[*b"moov", *b"mvex", *b"trex"]);
    assert_eq!(be32(&b, extends[0].0 + 12), 7);
    let fragment_headers = find_boxes(&b, &[*b"moof", *b"traf", *b"tfhd"]);
    let ids: Vec<u32> = fragment_headers
        .iter()
        .map(|t| be32(&b, t.0 + 12))
        .collect();
    assert_eq!(ids, [7, 2, 7, 2, 7, 2]);
    // `mvhd.next_track_ID` dépasse le plus grand identifiant (14496-12 §8.2.2.3).
    assert_eq!(next_track_id(&b), Some(8));
    assert_eq!(set_track_id(&mut b, 1, 9), 0);
    assert_eq!(next_track_id(&b), Some(8));
    // Vers un identifiant plus petit : la valeur ne baisse pas.
    set_track_id(&mut b, 7, 1);
    assert_eq!(next_track_id(&b), Some(8));
    // Fichier non fragmenté, identifiant au-delà de 16 bits.
    let mut long = build(&spec(Layout::MoovFirst, two_tracks(3, false)));
    let mvhd = find_boxes(&long, &[*b"moov", *b"mvhd"])[0].0;
    assert_eq!(long[mvhd + 8], 0);
    set_track_id(&mut long, 2, 70_000);
    assert_eq!(next_track_id(&long), Some(70_001));
    // `tref` : listes d'identifiants.
    let mut trak = BoxBuf::new(*b"trak");
    let mut tref = BoxBuf::new(*b"tref");
    let mut hint = BoxBuf::new(*b"hint");
    hint.u32(1).u32(2).u32(1);
    tref.child(hint);
    trak.child(tref);
    let mut moov = BoxBuf::new(*b"moov");
    moov.child(trak);
    let mut m = moov.finish();
    assert_eq!(set_track_id(&mut m, 1, 4), 2);
    assert_eq!([be32(&m, 32), be32(&m, 36), be32(&m, 40)], [4, 2, 4]);
}

#[test]
fn fix_next_track_id_only_raises() {
    let mut b = build(&spec(Layout::MoovFirst, two_tracks(3, false)));
    assert_eq!(next_track_id(&b), Some(3));
    assert_eq!(fix_next_track_id(&mut b), None);
    let at = find_boxes(&b, &[*b"moov", *b"mvhd"])[0].0 + 8 + 96;
    patch_u32(&mut b, at, 2);
    assert_eq!(fix_next_track_id(&mut b), Some(3));
    assert_eq!(next_track_id(&b), Some(3));
    assert_eq!(fix_next_track_id(&mut BoxBuf::new(*b"free").finish()), None);
}

#[test]
fn shift_tfdt_changes_one_fragment() {
    let mut b = build(&spec(
        fragmented(5, DefaultsIn::Trun, false),
        two_tracks(12, false),
    ));
    let tfdt = |b: &[u8]| -> Vec<u64> {
        find_boxes(b, &[*b"moof", *b"traf", *b"tfdt"])
            .iter()
            .map(|t| be64(b, t.0 + 12))
            .collect()
    };
    assert_eq!(tfdt(&b), [0, 0, 5000, 5000, 10_000, 10_000]);
    shift_tfdt(&mut b, 1, -1000);
    assert_eq!(tfdt(&b), [0, 0, 4000, 4000, 10_000, 10_000]);
}

#[test]
fn defaults_in_tfhd_and_trex() {
    for mode in [DefaultsIn::Trun, DefaultsIn::Tfhd, DefaultsIn::Trex] {
        let tracks = two_tracks(12, true);
        let b = build(&spec(fragmented(5, mode, false), tracks.clone()));
        walk(&b, 0, b.len());
        let mut first_flags = 0;
        for (o, _) in find_boxes(&b, &[*b"moof", *b"traf", *b"trun"]) {
            let fl = be32(&b, o + 8) & 0xFF_FFFF;
            let carries = fl & 0x300;
            match mode {
                DefaultsIn::Trun => assert_eq!(carries, 0x300),
                _ => assert_eq!(carries, 0, "{mode:?}"),
            }
            if fl & 0x04 != 0 {
                // Vidéo : 1er échantillon synchrone, les autres non (drapeaux par défaut).
                assert_eq!(fl & 0x400, 0);
                assert_eq!(be32(&b, o + 20), 0x0200_0000);
                first_flags += 1;
            }
        }
        assert_eq!(first_flags, if mode == DefaultsIn::Trun { 0 } else { 3 });
        for (o, _) in find_boxes(&b, &[*b"moof", *b"traf", *b"tfhd"]) {
            let fl = be32(&b, o + 8) & 0xFF_FFFF;
            match mode {
                DefaultsIn::Tfhd => {
                    assert_eq!(fl & 0x38, 0x38);
                    // duration, size (pas de base_data_offset ni d'index d'entrée).
                    assert_eq!([be32(&b, o + 16), be32(&b, o + 20)], [1000, 40]);
                }
                _ => assert_eq!(fl & 0x38, 0, "{mode:?}"),
            }
        }
        for (o, _) in find_boxes(&b, &[*b"moov", *b"mvex", *b"trex"]) {
            let (dur, size) = (be32(&b, o + 20), be32(&b, o + 24));
            match mode {
                DefaultsIn::Trex => assert_eq!((dur, size), (1000, 40)),
                _ => assert_eq!((dur, size), (0, 0)),
            }
        }
        // Mêmes données lues dans les trois modes.
        let frags = fragment_data(&b);
        let got: Vec<Vec<u8>> = frags
            .iter()
            .flatten()
            .filter(|(id, _)| *id == 1)
            .flat_map(|(_, d)| d.clone())
            .collect();
        let want: Vec<Vec<u8>> = tracks[0].samples.iter().map(|s| s.data.clone()).collect();
        assert_eq!(got, want, "{mode:?}");
    }
}

#[test]
fn insert_after_moof_keeps_trun_offsets() {
    let mut b = build(&spec(
        fragmented(5, DefaultsIn::Trun, false),
        two_tracks(12, false),
    ));
    let before = fragment_data(&b);
    let moof = top_level(&b).into_iter().find(|t| t.1 == *b"moof").unwrap();
    let mut free = BoxBuf::new(*b"emsg");
    free.zeros(10);
    insert_top(&mut b, moof.0 + moof.2, &free.finish());
    walk(&b, 0, b.len());
    let top: Vec<FourCc> = top_level(&b).iter().map(|t| t.1).collect();
    let i = top.iter().position(|k| k == b"moof").unwrap();
    assert_eq!(top[i + 1..i + 3], [*b"emsg", *b"mdat"]);
    // `data_offset` du 1er `moof` décalé de l'`emsg` ; les `moof` suivants, déplacés avec leur
    // `mdat`, inchangés : mêmes données relues.
    assert_eq!(fragment_data(&b), before);
}

#[test]
fn append_to_moov_keeps_chunk_offsets() {
    let sp = spec(Layout::MoovFirst, two_tracks(12, false));
    let mut b = build(&sp);
    let mut mvex = BoxBuf::new(*b"mvex");
    let mut trex = BoxBuf::full(*b"trex", 0, 0);
    trex.u32(1).u32(1).zeros(12);
    mvex.child(trex);
    append_to_moov(&mut b, &mvex.finish());
    walk(&b, 0, b.len());
    assert_eq!(find_boxes(&b, &[*b"moov", *b"mvex", *b"trex"]).len(), 1);
    for (t, trak) in sp.tracks.iter().zip(find_boxes(&b, &[*b"moov", *b"trak"])) {
        for ((off, size), s) in table_samples(&b, trak).iter().zip(&t.samples) {
            let off = usize::try_from(*off).unwrap();
            assert_eq!(&b[off..off + size], &s.data[..]);
        }
    }
}

#[test]
fn compatible_brand_and_patch() {
    let mut b = build(&spec(Layout::MoovFirst, two_tracks(3, false)));
    set_compatible_brand(&mut b, &[*b"ftyp"], 1, *b"cmfc");
    assert_eq!(&b[20..24], b"cmfc");
    patch_u32(&mut b, 8, 0x6162_6364);
    assert_eq!(&b[8..12], b"abcd");
}

/// `ffprobe` relit les fichiers construits depuis `es_h264` (oracle indépendant).
#[test]
fn ffprobe_reads_built_files() {
    let (config, samples) = es_samples(&es("es_h264"), Codec::H264, 4, 512);
    let track = TrackSpec {
        track_id: 1,
        handler: *b"vide",
        timescale: 12_800,
        language: *b"und",
        entries: vec![SampleEntrySpec::Avc {
            config,
            width: 1280,
            height: 720,
        }],
        samples,
        edits: Vec::new(),
        length_size: 4,
    };
    let dir = tempfile::tempdir().unwrap();
    for (name, layout) in [
        ("first.mp4", Layout::MoovFirst),
        ("last.mp4", Layout::MoovLast),
        ("frag.mp4", fragmented(25, DefaultsIn::Trun, false)),
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, build(&spec(layout, vec![track.clone()]))).unwrap();
        let packets = crate::ffprobe_packets(&path);
        assert_eq!(packets.len(), 250, "{name}");
        assert_eq!(packets.iter().filter(|p| p.key).count(), 10, "{name}");
        let mut pts: Vec<i64> = packets.iter().map(|p| p.pts.unwrap()).collect();
        pts.sort_unstable();
        pts.dedup();
        assert_eq!(pts.len(), 250, "{name}");
    }
}

/// Fragments de `FFmpeg` sans `default_base_moof` (`tfhd` à `base_data_offset` explicite, drapeaux
/// 0x000039) : `insert_top` avant, entre et après les `moof` garde les mêmes échantillons, et le
/// décodage de `FFmpeg` reste identique.
#[test]
fn insert_top_keeps_explicit_base_offsets() {
    if !crate::tool_available("ffmpeg") {
        eprintln!("ffmpeg absent : test sauté");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src.mp4");
    crate::oracle::run_checked(
        std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-f", "h264", "-i"])
            .arg(crate::corpus_file("es_h264"))
            .args(["-c", "copy", "-movflags", "frag_keyframe+empty_moov", "-y"])
            .arg(&src),
        "ffmpeg introuvable",
        &src,
    );
    let orig = std::fs::read(&src).unwrap();
    let tfhd = find_boxes(&orig, &[*b"moof", *b"traf", *b"tfhd"]);
    assert!(tfhd.len() > 2);
    assert!(
        tfhd.iter().all(|t| be32(&orig, t.0 + 8) & 1 != 0),
        "base explicite attendue"
    );
    let want = fragment_data(&orig);
    let reference = crate::ffmpeg_framemd5(&src);
    let top = top_level(&orig);
    let moofs: Vec<&(usize, FourCc, usize)> = top.iter().filter(|t| t.1 == *b"moof").collect();
    let mut emsg = BoxBuf::full(*b"emsg", 0, 0);
    emsg.bytes(b"urn:test\0\0").u32(1000).u32(0).u32(0).u32(1);
    let emsg = emsg.finish();
    let mut free = BoxBuf::new(*b"free");
    free.zeros(13);
    let free = free.finish();
    let cases = [
        ("emsg après le 1er moof", moofs[0].0 + moofs[0].2, &emsg),
        ("free avant le 2e moof", moofs[1].0, &free),
        ("free après le moov", top[1].0 + top[1].2, &free),
        ("free en fin", orig.len(), &free),
    ];
    for (name, at, b) in cases {
        let mut bytes = orig.clone();
        insert_top(&mut bytes, at, b);
        walk(&bytes, 0, bytes.len());
        assert_eq!(fragment_data(&bytes), want, "{name}");
        let path = dir.path().join("edited.mp4");
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(crate::ffmpeg_framemd5(&path), reference, "{name}");
    }
}

#[test]
fn rate_over_16_bits_needs_qt_v2() {
    let with_rate = |qt_version: u8| {
        let mut tracks = two_tracks(2, false);
        tracks[1].entries = vec![SampleEntrySpec::Mp4a {
            esds: aac_esds(&[0x11, 0x90]),
            rate: 96_000,
            channels: 2,
            qt_version,
        }];
        let mut sp = spec(Layout::MoovFirst, tracks);
        sp.ftyp = None;
        build(&sp)
    };
    assert!(std::panic::catch_unwind(|| with_rate(0)).is_err());
    assert!(std::panic::catch_unwind(|| with_rate(1)).is_err());
    let b = with_rate(2);
    walk(&b, 0, b.len());
}

#[test]
fn only_closed_raps_are_sync() {
    use ma_es::{AuMeta, RapClass};
    let meta = |rap, first_vcl_type| AuMeta {
        rap,
        first_vcl_type,
        ..AuMeta::default()
    };
    assert!(closed_rap(Codec::H264, &meta(RapClass::Idr, 5)));
    let recovery = RapClass::Recovery {
        frame_cnt: 0,
        broken_link: false,
    };
    assert!(!closed_rap(Codec::H264, &meta(recovery, 1)));
    assert!(closed_rap(Codec::Hevc, &meta(RapClass::Idr, 19)));
    assert!(closed_rap(Codec::Hevc, &meta(RapClass::Bla, 17)));
    assert!(!closed_rap(Codec::Hevc, &meta(RapClass::Bla, 16)));
    assert!(!closed_rap(Codec::Hevc, &meta(RapClass::Cra, 21)));
    let intra = |closed_gop| RapClass::Intra {
        closed_gop,
        broken_link: false,
    };
    assert!(closed_rap(Codec::Mpeg2, &meta(intra(true), 0)));
    assert!(!closed_rap(Codec::Mpeg2, &meta(intra(false), 0)));
    // Corpus : GOP fermés, IDR seulement.
    let (_, hevc) = es_samples(&es("es_hevc"), Codec::Hevc, 4, 1800);
    assert_eq!(hevc.iter().filter(|s| s.sync).count(), 5);
}

/// `SAP_type` du `sidx` : 1 si le 1er échantillon est aussi le 1er présenté, 2 s'il a des images
/// de tête ; 0 (pas de SAP) s'il n'est pas synchrone.
#[test]
fn sidx_sap_type_follows_first_sample() {
    let sap_of = |name: &str, codec, per: u32| -> Vec<u32> {
        let (config, samples) = es_samples(&es(name), codec, 4, 512);
        let entry = match codec {
            Codec::H264 => SampleEntrySpec::Avc {
                config,
                width: 1280,
                height: 720,
            },
            _ => SampleEntrySpec::Mpeg2 {
                width: 720,
                height: 576,
            },
        };
        let track = TrackSpec {
            track_id: 1,
            handler: *b"vide",
            timescale: 12_800,
            language: *b"und",
            entries: vec![entry],
            samples,
            edits: Vec::new(),
            length_size: 4,
        };
        let b = build(&spec(fragmented(per, DefaultsIn::Trun, false), vec![track]));
        find_boxes(&b, &[*b"sidx"])
            .iter()
            .map(|s| be32(&b, s.0 + 48) >> 28)
            .collect()
    };
    let h264 = sap_of("es_h264", Codec::H264, 25);
    assert!(h264.iter().all(|&s| s == 9), "{h264:?}");
    // Fragments qui ne commencent pas sur un point d'accès : pas de SAP.
    assert!(sap_of("es_h264", Codec::H264, 10).contains(&0));
    // MPEG-2, GOP fermés de 13 images : l'encodeur n'y met pas d'image de tête.
    let mpeg2 = sap_of("es_mpeg2", Codec::Mpeg2, 13);
    assert!(mpeg2.iter().all(|&s| s == 9), "{mpeg2:?}");
    // Image de tête : le 2e échantillon est présenté avant le 1er (synchrone) → type 2.
    let mut tracks = two_tracks(4, true);
    tracks.truncate(1);
    tracks[0].samples[0].cts = 2000;
    tracks[0].samples[1].cts = 0;
    let b = build(&spec(fragmented(4, DefaultsIn::Trun, false), tracks));
    let sidx = find_boxes(&b, &[*b"sidx"])[0].0;
    assert_eq!(be32(&b, sidx + 48) >> 28, 0xA);
}

#[test]
fn same_id_other_content_panics() {
    let annexb = es("es_h264");
    let units = crate::annexb_units(&annexb, true);
    let sps = units.iter().find(|u| u.1[0] & 0x1F == 7).unwrap().1;
    let mut other = sps.to_vec();
    other[3] ^= 1;
    let mut stream = annexb.clone();
    stream.extend([0, 0, 0, 1]);
    stream.extend(&other);
    stream.extend(&annexb);
    let err = std::panic::catch_unwind(|| es_samples(&stream, Codec::H264, 4, 3600)).unwrap_err();
    let msg = err.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(msg.contains("deux entrées"), "{msg}");
}

/// `sidx` à deux niveaux : un `sidx` de tête dont chaque référence couvre un `sidx` fils et les
/// `mdat` qu'il référence, à la suite.
#[test]
#[allow(clippy::cast_possible_truncation)] // tailles de test bornées
fn sidx_tree_two_levels() {
    let leaf = |size, duration, sap_type| SidxLeaf {
        size,
        duration,
        sap_type,
    };
    let groups = [
        vec![leaf(100, 10, 1), leaf(50, 20, 0)],
        vec![leaf(30, 5, 2)],
    ];
    let b = sidx_tree(1, 90, 7, &groups);
    let top = top_level(&b);
    let kinds: Vec<FourCc> = top.iter().map(|t| t.1).collect();
    assert_eq!(
        kinds,
        [*b"sidx", *b"sidx", *b"mdat", *b"mdat", *b"sidx", *b"mdat"]
    );
    assert_eq!(top.last().map(|t| t.0 + t.2), Some(b.len()));
    // Tête (version 1) : 2 références vers des `sidx`, tailles = fils + leurs `mdat`.
    let (h, _) = head(&b, 0, b.len());
    let p = h; // version, flags
    assert_eq!((b[p], be32(&b, p + 4), be32(&b, p + 8)), (1, 1, 90));
    assert_eq!((be64(&b, p + 12), be64(&b, p + 20)), (7, 0));
    assert_eq!(be16(&b, p + 30), 2);
    let r0 = be32(&b, p + 32);
    assert_eq!(r0 >> 31, 1);
    assert_eq!(r0 & 0x7FFF_FFFF, (top[1].2 + 150) as u32);
    assert_eq!(be32(&b, p + 36), 30);
    let r1 = be32(&b, p + 44);
    assert_eq!(r1 & 0x7FFF_FFFF, (top[4].2 + 30) as u32);
    assert_eq!(be32(&b, p + 48), 5);
    // 2e fils : instant de début = 7 + 30, une référence de SAP 2 vers un `mdat` de 30 octets.
    let (h, _) = head(&b, top[4].0, b.len());
    let c = top[4].0 + h;
    assert_eq!(be64(&b, c + 12), 37);
    assert_eq!(be16(&b, c + 30), 1);
    assert_eq!(be32(&b, c + 32), 30);
    assert_eq!(be32(&b, c + 40), 0xA000_0000);
    assert_eq!(top[5].2, 30);
}
