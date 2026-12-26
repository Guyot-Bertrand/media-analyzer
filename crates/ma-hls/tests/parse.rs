//! Lecture des playlists HLS : cas ciblés (une exigence par test) et fichiers de référence
//! (`tests/fixtures/*.m3u8` → `*.golden`, régénérés par `MA_BLESS=1`).
#![allow(clippy::assert_is_empty)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use ma_core::{Param, Severity};
use ma_hls::{
    CueKind, Finding, HlsError, KeyMethod, MasterPlaylist, MediaPlaylist, Playlist, PlaylistType,
    RenditionKind, Url, messages, parse,
};
use ma_trace::covers;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(fixtures().join(name)).unwrap()
}

fn base() -> Url {
    Url::parse("http://h/p/q/master.m3u8").unwrap()
}

fn read(text: &str) -> (Playlist, Vec<Finding>) {
    parse(text, &base()).unwrap()
}

fn master(text: &str) -> (MasterPlaylist, Vec<Finding>) {
    match read(text) {
        (Playlist::Master(m), f) => (m, f),
        (p, _) => panic!("playlist maître attendue : {p:?}"),
    }
}

fn media(text: &str) -> (MediaPlaylist, Vec<Finding>) {
    match read(text) {
        (Playlist::Media(m), f) => (m, f),
        (p, _) => panic!("playlist média attendue : {p:?}"),
    }
}

/// Constats d'un message donné : (ligne, gravité).
fn of(findings: &[Finding], id: &str) -> Vec<(u32, Severity)> {
    findings
        .iter()
        .filter(|f| f.def.id == id)
        .map(|f| (f.line, f.severity))
        .collect()
}

fn param<'a>(f: &'a Finding, name: &str) -> &'a Param {
    &f.params.iter().find(|(n, _)| *n == name).unwrap().1
}

fn text(s: &str) -> Param {
    Param::Text(s.to_owned())
}

#[covers("HLS.PARSE.01")]
#[test]
fn master_two_variants_one_audio() {
    let (m, findings) = master(&fixture("master_two_variants_one_audio.m3u8"));
    assert!(findings.is_empty(), "{findings:?}");
    assert_eq!(m.version, Some(4));
    assert!(m.independent_segments);
    assert_eq!(m.variants.len(), 2);
    let v = &m.variants[0];
    assert_eq!(v.line, 5);
    assert_eq!(url(&v.uri), "http://h/p/q/low/index.m3u8");
    assert_eq!(v.bandwidth, Some(1_280_000));
    assert_eq!(v.average_bandwidth, Some(1_000_000));
    assert_eq!(v.resolution, Some((640, 360)));
    assert_eq!(v.codecs.as_deref(), Some("avc1.4d401e,mp4a.40.2"));
    assert_eq!(v.frame_rate, Some(25.0));
    assert_eq!(v.audio.as_deref(), Some("aud"));
    let v = &m.variants[1];
    assert_eq!(
        (v.line, v.bandwidth, v.resolution),
        (7, Some(2_560_000), Some((1280, 720)))
    );
    assert_eq!(v.codecs.as_deref(), Some("avc1.4d401f,mp4a.40.2"));
    assert_eq!(m.renditions.len(), 1);
    let r = &m.renditions[0];
    assert_eq!(
        (r.line, r.kind, r.group_id.as_str(), r.name.as_str()),
        (4, RenditionKind::Audio, "aud", "Français")
    );
    assert_eq!(r.language.as_deref(), Some("fr"));
    assert!(r.default && r.autoselect);
    assert_eq!(
        r.uri.as_ref().map(url).as_deref(),
        Some("http://h/p/q/audio/fr.m3u8")
    );
    assert!(m.iframe_variants.is_empty() && m.session_keys.is_empty());
}

#[covers("HLS.PARSE.01")]
#[test]
fn master_iframes_session_keys_and_every_rendition_kind() {
    let (m, findings) = master(&fixture("master_full.m3u8"));
    assert_eq!(m.renditions.len(), 4);
    let kinds: Vec<RenditionKind> = m.renditions.iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        [
            RenditionKind::Subtitles,
            RenditionKind::ClosedCaptions,
            RenditionKind::Video,
            RenditionKind::Audio
        ]
    );
    assert_eq!(m.renditions[1].uri, None);
    assert_eq!(m.iframe_variants.len(), 1);
    let i = &m.iframe_variants[0];
    assert_eq!(i.line, 13);
    assert_eq!(url(&i.uri), "http://h/p/q/iframe/low.m3u8");
    assert_eq!(i.bandwidth, Some(86_000));
    assert_eq!(m.session_keys.len(), 1);
    assert_eq!(m.session_keys[0].method, KeyMethod::SampleAes);
    assert_eq!(m.session_keys[0].line, 3);
    assert_eq!(m.variants[1].closed_captions.as_deref(), Some("NONE"));
    // Clé de session FairPlay : seul constat, à sa ligne.
    let ids: Vec<&str> = findings.iter().map(|f| f.def.id).collect();
    assert_eq!(ids, ["hls-encrypted"], "{findings:?}");
    assert_eq!(findings[0].line, 3);
}

#[covers("HLS.PARSE.02")]
#[test]
fn media_vod_with_byterange_and_discontinuity() {
    let (m, findings) = media(&fixture("media_vod_with_byterange_and_discontinuity.m3u8"));
    assert!(findings.is_empty(), "{findings:?}");
    assert_eq!(m.version, Some(4));
    assert_eq!(m.target_duration, Some(6));
    assert_eq!((m.media_sequence, m.discontinuity_sequence), (10, 2));
    assert_eq!(m.playlist_type, Some(PlaylistType::Vod));
    assert!(m.endlist && !m.is_live());
    let seqs: Vec<u64> = m.segments.iter().map(|s| s.seq).collect();
    assert_eq!(seqs, [10, 11, 12, 13]);
    let lines: Vec<u32> = m.segments.iter().map(|s| s.line).collect();
    assert_eq!(lines, [7, 10, 15, 17]);
    let s = &m.segments;
    assert_eq!(url(&s[0].uri), "http://h/p/q/main.ts");
    assert_eq!(s[0].byterange.map(|b| (b.len, b.offset)), Some((1000, 0)));
    // Offset implicite : à la suite de la plage du segment précédent.
    assert_eq!(
        s[1].byterange.map(|b| (b.len, b.offset)),
        Some((2000, 1000))
    );
    assert!((s[1].duration - 5.96).abs() < 1e-9);
    let disc: Vec<bool> = s.iter().map(|s| s.discontinuity).collect();
    assert_eq!(disc, [false, false, true, false]);
    assert_eq!(
        s[2].program_date_time.as_deref(),
        Some("2026-12-19T10:00:00.000Z")
    );
    assert_eq!(s[3].program_date_time, None);
    assert_eq!(url(&s[3].uri), "http://h/p/q/pub/ad2.ts");
}

#[covers("HLS.PARSE.02")]
#[test]
fn media_playlist_without_master_and_key_and_map() {
    let (m, _) = media(&fixture("media_key_fairplay.m3u8"));
    let s = &m.segments;
    assert_eq!(s.len(), 3);
    let k0 = s[0].key.as_ref().unwrap();
    assert_eq!((k0.line, &k0.method), (4, &KeyMethod::SampleAes));
    let k1 = s[1].key.as_ref().unwrap();
    assert_eq!(k1.method, KeyMethod::Aes128);
    assert_eq!(url(k1.uri.as_ref().unwrap()), "http://h/p/q/key.bin");
    let mut iv = [0u8; 16];
    for (i, b) in iv.iter_mut().enumerate() {
        *b = u8::try_from(i).unwrap();
    }
    assert_eq!(k1.iv, Some(iv));
    // METHOD=NONE : plus de clé.
    assert_eq!(s[2].key, None);
    let map = s[2].map.as_ref().unwrap();
    assert_eq!(url(&map.uri), "http://h/p/q/init.mp4");
    assert_eq!(map.byterange.map(|b| (b.len, b.offset)), Some((720, 0)));
    assert_eq!(s[0].map, None);
}

#[covers("NET.HTTP.07")]
#[test]
fn uri_resolution() {
    let text = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6,\n../a/seg%201.ts?tok=x\n\
                #EXTINF:6,\nhttp://autre/x.ts\n#EXT-X-ENDLIST\n";
    let (p, _) = parse(text, &base()).unwrap();
    let Playlist::Media(m) = p else { panic!() };
    assert_eq!(url(&m.segments[0].uri), "http://h/p/a/seg%201.ts?tok=x");
    assert_eq!(url(&m.segments[1].uri), "http://autre/x.ts");
    let file = Url::parse("file:///srv/hls/q/index.m3u8").unwrap();
    let (p, _) = parse(text, &file).unwrap();
    let Playlist::Media(m) = p else { panic!() };
    assert_eq!(
        url(&m.segments[0].uri),
        "file:///srv/hls/a/seg%201.ts?tok=x"
    );
    assert_eq!(url(&m.segments[1].uri), "http://autre/x.ts");
    // Maître : variante relative avec requête, variante absolue.
    let (m, _) = master(&fixture("master_full.m3u8"));
    assert_eq!(url(&m.variants[0].uri), "http://autre/v/low.m3u8");
    assert_eq!(url(&m.variants[1].uri), "http://h/p/mid.m3u8?tok=x");
}

#[covers("HLS.PARSE.03")]
#[test]
fn sloppy_text_is_read() {
    let clean = fixture("media_vod_with_byterange_and_discontinuity.m3u8");
    let mut sloppy = String::from("\u{feff}");
    for (k, line) in clean.lines().enumerate() {
        sloppy.push_str(line);
        sloppy.push_str(if k % 2 == 0 { "  \t\r\n" } else { "\r\n" });
        if k == 3 {
            sloppy.push_str("\r\n   \r\n#EXT-X-FOO:BAR=1\r\n");
        }
    }
    let (p_clean, f_clean) = read(&clean);
    assert!(f_clean.is_empty());
    let (p_sloppy, f_sloppy) = read(&sloppy);
    // Lignes décalées par les 3 lignes ajoutées : comparer sans les numéros.
    let strip = |p: Playlist| {
        let Playlist::Media(mut m) = p else { panic!() };
        for s in &mut m.segments {
            s.line = 0;
        }
        m
    };
    assert_eq!(strip(p_sloppy), strip(p_clean));
    assert_eq!(f_sloppy.len(), 1, "{f_sloppy:?}");
    assert_eq!(f_sloppy[0].def.id, "hls-unknown-tag");
    assert_eq!(f_sloppy[0].severity, Severity::Info);
    assert_eq!(f_sloppy[0].line, 7);
    assert_eq!(param(&f_sloppy[0], "tag"), &text("EXT-X-FOO"));
}

#[covers("HLS.PARSE.04")]
#[test]
fn not_hls_is_error() {
    assert_eq!(
        parse(&fixture("not_hls.m3u8"), &base()),
        Err(HlsError::NotHls)
    );
    for t in [
        "",
        "\u{feff}",
        "\n\n",
        "EXTM3U\n",
        "#EXTM3",
        "<?xml version=\"1.0\"?><MPD/>",
    ] {
        assert_eq!(parse(t, &base()), Err(HlsError::NotHls), "{t:?}");
    }
    // L'en-tête seul suffit : playlist média vide.
    let (p, _) = read("#EXTM3U");
    let Playlist::Media(m) = p else { panic!() };
    assert!(m.segments.is_empty());
}

#[covers("HLS.LIVE.01")]
#[test]
fn live_detected() {
    let (m, f) = media(&fixture("media_live.m3u8"));
    assert!(m.is_live() && !m.endlist);
    assert_eq!(of(&f, "hls-live-playlist"), [(1, Severity::Warning)]);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(m.segments[1].seq, 501);
    let (m, f) = media(&fixture("media_event.m3u8"));
    assert!(m.endlist && m.is_live());
    assert_eq!(m.playlist_type, Some(PlaylistType::Event));
    assert_eq!(of(&f, "hls-live-playlist"), [(1, Severity::Warning)]);
    let (m, f) = media(&fixture("media_vod_with_byterange_and_discontinuity.m3u8"));
    assert!(!m.is_live());
    assert!(of(&f, "hls-live-playlist").is_empty());
}

#[covers("HLS.CHECK.03")]
#[test]
fn extinf_over_target() {
    let (_, f) = media(&fixture("media_extinf_over_target.m3u8"));
    assert_eq!(of(&f, "hls-extinf-over-target"), [(6, Severity::Error)]);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(param(&f[0], "duration"), &text("6.6"));
    assert_eq!(param(&f[0], "target"), &Param::UInt(6));
}

#[covers("HLS.CHECK.02")]
#[test]
fn version_too_low_for_byterange() {
    let (_, f) = media(&fixture("media_version_too_low.m3u8"));
    assert_eq!(of(&f, "hls-version-too-low"), [(5, Severity::Error)]);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(param(&f[0], "feature"), &text("EXT-X-BYTERANGE"));
    assert_eq!(param(&f[0], "required"), &Param::UInt(4));
    assert_eq!(param(&f[0], "version"), &Param::UInt(3));
}

#[covers("HLS.CHECK.02")]
#[test]
fn version_thresholds_follow_rfc_8216() {
    let head = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n";
    let required = |body: &str| -> Vec<(String, u64)> {
        let (_, f) = media(&format!("{head}{body}#EXT-X-ENDLIST\n"));
        f.iter()
            .filter(|f| f.def.id == "hls-version-too-low")
            .map(|f| {
                let Param::Text(feat) = param(f, "feature") else {
                    panic!()
                };
                let Param::UInt(r) = param(f, "required") else {
                    panic!()
                };
                (feat.clone(), *r)
            })
            .collect()
    };
    // Sans EXT-X-VERSION, la version vaut 1.
    assert_eq!(
        required("#EXT-X-KEY:METHOD=AES-128,URI=\"k\",IV=0x01\n#EXTINF:6,\na.ts\n"),
        [("IV".to_owned(), 2)]
    );
    assert_eq!(
        required("#EXT-X-VERSION:2\n#EXTINF:5.5,\na.ts\n"),
        [("EXTINF".to_owned(), 3)]
    );
    assert!(required("#EXT-X-VERSION:3\n#EXTINF:5.5,\na.ts\n").is_empty());
    // Durée entière : version 1 suffit.
    assert!(required("#EXTINF:5,\na.ts\n").is_empty());
    assert_eq!(
        required(
            "#EXT-X-VERSION:4\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"k\",KEYFORMAT=\"x\"\n#EXTINF:6,\na.ts\n"
        ),
        [("KEYFORMAT".to_owned(), 5)]
    );
    // EXT-X-MAP : 6 dans une playlist ordinaire, 5 dans une playlist d'images I.
    assert_eq!(
        required("#EXT-X-VERSION:5\n#EXT-X-MAP:URI=\"i.mp4\"\n#EXTINF:6,\na.mp4\n"),
        [("EXT-X-MAP".to_owned(), 6)]
    );
    assert!(required("#EXT-X-VERSION:6\n#EXT-X-MAP:URI=\"i.mp4\"\n#EXTINF:6,\na.mp4\n").is_empty());
    assert_eq!(
        required(
            "#EXT-X-VERSION:4\n#EXT-X-I-FRAMES-ONLY\n#EXT-X-MAP:URI=\"i.mp4\"\n#EXTINF:6,\n#EXT-X-BYTERANGE:10@0\na.mp4\n"
        ),
        [("EXT-X-MAP".to_owned(), 5)]
    );
    assert!(
        required(
            "#EXT-X-VERSION:5\n#EXT-X-I-FRAMES-ONLY\n#EXT-X-MAP:URI=\"i.mp4\"\n#EXTINF:6,\n#EXT-X-BYTERANGE:10@0\na.mp4\n"
        )
        .is_empty()
    );
    // Un seul constat par fonction, à sa première ligne.
    let (_, f) = media(&format!(
        "{head}#EXTINF:6,\n#EXT-X-BYTERANGE:10@0\na.ts\n#EXTINF:6,\n#EXT-X-BYTERANGE:10\na.ts\n#EXT-X-ENDLIST\n"
    ));
    assert_eq!(of(&f, "hls-version-too-low"), [(4, Severity::Error)]);
}

#[covers("HLS.CHECK.13", "HLS.CHECK.14")]
#[test]
fn daterange_and_cues() {
    let (m, f) = media(&fixture("media_daterange_and_cues.m3u8"));
    assert!(f.is_empty(), "{f:?}");
    assert_eq!(m.dateranges.len(), 3);
    let d = &m.dateranges[0];
    assert_eq!((d.line, d.id.as_str(), d.segment), (7, "pub-1", 1));
    assert_eq!(d.class.as_deref(), Some("com.example.ad"));
    assert_eq!(d.start_date, "2026-12-19T10:00:06Z");
    assert_eq!(d.planned_duration, Some(30.0));
    assert_eq!(
        d.scte35_out.as_deref(),
        Some(
            &[
                0xFC, 0x30, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xF0, 0x0F, 0x05,
                0x00, 0x00, 0x00, 0x01, 0x7F, 0xEF, 0x7F
            ][..]
        )
    );
    let d = &m.dateranges[1];
    assert_eq!((d.line, d.segment), (14, 3));
    assert_eq!(d.end_date.as_deref(), Some("2026-12-19T10:00:18Z"));
    assert_eq!(d.duration, Some(12.0));
    assert_eq!(d.scte35_in.as_deref(), Some(&[0xFC, 0x30, 0x20][..]));
    assert!(m.dateranges[2].end_on_next);
    assert_eq!(m.dateranges[2].segment, 4);
    let cues: Vec<(u32, CueKind, u32)> =
        m.cues.iter().map(|c| (c.line, c.kind, c.segment)).collect();
    assert_eq!(
        cues,
        [
            (
                8,
                CueKind::Out {
                    duration: Some(30.0)
                },
                1
            ),
            (11, CueKind::OutCont, 2),
            (15, CueKind::In, 3),
            (
                19,
                CueKind::Out {
                    duration: Some(12.0)
                },
                4
            ),
            (22, CueKind::In, 5),
        ]
    );
}

/// En direct, une coupure ouverte n'est pas « sans retour » : il n'est pas encore publié (z2-M2).
#[covers("HLS.CHECK.14")]
#[test]
fn open_cue_of_a_live_playlist_is_not_reported() {
    let (_, f) = media(
        "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-CUE-OUT:30\n\
         #EXT-X-DATERANGE:ID=\"x\",START-DATE=\"2026-12-19T10:00:00Z\",SCTE35-OUT=0xFC\n\
         #EXTINF:6,\na.ts\n",
    );
    assert!(of(&f, "hls-cue-unmatched").is_empty(), "{f:?}");
}

/// `EXT-X-GAP` ne vaut que pour le segment suivant ; un seul constat par playlist (z2-I6).
#[covers("HLS.PARSE.02")]
#[test]
fn gap_marks_the_next_segment_only() {
    let (m, f) = media(
        "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6,\na.ts\n#EXT-X-GAP\n#EXTINF:6,\nb.ts\n\
         #EXTINF:6,\n#EXT-X-GAP\nc.ts\n#EXTINF:6,\nd.ts\n#EXT-X-ENDLIST\n",
    );
    let gaps: Vec<bool> = m.segments.iter().map(|s| s.gap).collect();
    assert_eq!(gaps, [false, true, true, false]);
    assert_eq!(of(&f, "hls-gap-segments"), [(5, Severity::Info)]);
    assert_eq!(param(&f[0], "count"), &Param::UInt(2));
    assert_eq!(f.len(), 1, "{f:?}");
}

/// Un segment à l'URI illisible garde son numéro ; sa discontinuité passe au suivant (z2-M3).
#[covers("HLS.PARSE.02")]
#[test]
fn unreadable_uri_keeps_the_numbering() {
    let (m, f) = media(
        "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:10\n#EXTINF:6,\na.ts\n\
         #EXT-X-DISCONTINUITY\n#EXTINF:6,\nhttp://[bad\n#EXTINF:6,\nc.ts\n#EXTINF:6,\nd.ts\n\
         #EXT-X-ENDLIST\n",
    );
    assert_eq!(of(&f, "hls-invalid-uri").len(), 1, "{f:?}");
    let got: Vec<(u64, bool)> = m
        .segments
        .iter()
        .map(|s| (s.seq, s.discontinuity))
        .collect();
    assert_eq!(got, [(10, false), (12, true), (13, false)]);
}

#[covers("HLS.CHECK.14")]
#[test]
fn unmatched_cues_are_reported() {
    let head = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n";
    let (_, f) = media(&format!(
        "{head}#EXT-X-CUE-OUT:30\n#EXTINF:6,\na.ts\n#EXT-X-ENDLIST\n"
    ));
    assert_eq!(of(&f, "hls-cue-unmatched"), [(3, Severity::Warning)]);
    assert_eq!(param(&f[0], "kind"), &text("cue"));
    let (_, f) = media(&format!(
        "{head}#EXT-X-DATERANGE:ID=\"x\",START-DATE=\"2026-12-19T10:00:00Z\",SCTE35-OUT=0xFC\n\
         #EXTINF:6,\na.ts\n#EXT-X-DATERANGE:ID=\"y\",START-DATE=\"2026-12-19T10:00:00Z\",SCTE35-IN=0xFC\n\
         #EXT-X-ENDLIST\n"
    ));
    assert_eq!(of(&f, "hls-cue-unmatched"), [(3, Severity::Warning)]);
    assert_eq!(param(&f[0], "kind"), &text("scte35"));
    assert_eq!(param(&f[0], "id"), &text("x"));
    // Appariées : rien (la playlist de référence en a deux de chaque).
    let (_, f) = media(&format!(
        "{head}#EXT-X-CUE-OUT:30\n#EXTINF:6,\na.ts\n#EXT-X-CUE-IN\n\
         #EXT-X-DATERANGE:ID=\"x\",START-DATE=\"2026-12-19T10:00:00Z\",SCTE35-OUT=0xFC,SCTE35-IN=0xFC\n\
         #EXTINF:6,\nb.ts\n#EXT-X-ENDLIST\n"
    ));
    assert!(f.is_empty(), "{f:?}");
    // Deux CUE-OUT de suite : la première reste ouverte.
    let (_, f) = media(&format!(
        "{head}#EXT-X-CUE-OUT:30\n#EXTINF:6,\na.ts\n#EXT-X-CUE-OUT\n#EXTINF:6,\nb.ts\n#EXT-X-CUE-IN\n#EXT-X-ENDLIST\n"
    ));
    assert_eq!(of(&f, "hls-cue-unmatched"), [(3, Severity::Warning)]);
}

#[covers("HLS.CHECK.13")]
#[test]
fn invalid_dateranges_are_reported() {
    let (m, f) = media(&fixture("media_daterange_invalid.m3u8"));
    let got: Vec<(u32, Param)> = f
        .iter()
        .filter(|f| f.def.id == "hls-daterange-invalid")
        .map(|f| (f.line, param(f, "reason").clone()))
        .collect();
    assert_eq!(
        got,
        [
            (4, text("missing-id")),
            (5, text("missing-start-date")),
            (6, text("end-before-start")),
            (7, text("negative-duration")),
        ]
    );
    assert!(f.iter().all(|f| f.severity == Severity::Error));
    assert_eq!(f.len(), 4, "{f:?}");
    // Gardés dans le modèle, avec leur ligne (vue Manifeste).
    assert_eq!(m.dateranges.len(), 5);
    assert_eq!(m.dateranges[0].id, "");
}

#[covers("HLS.ENC.01")]
#[test]
fn key_drm_named() {
    let (_, f) = media(&fixture("media_key_fairplay.m3u8"));
    let enc: Vec<&Finding> = f.iter().filter(|f| f.def.id == "hls-encrypted").collect();
    assert_eq!(enc.len(), 2, "{f:?}");
    assert_eq!((enc[0].line, enc[0].severity), (4, Severity::Warning));
    assert_eq!(param(enc[0], "method"), &text("SAMPLE-AES"));
    assert_eq!(param(enc[0], "key_uri"), &text("skd://k1"));
    assert_eq!(
        param(enc[0], "keyformat"),
        &text("com.apple.streamingkeydelivery")
    );
    assert_eq!(param(enc[0], "drm"), &text("FairPlay"));
    assert_eq!(param(enc[1], "method"), &text("AES-128"));
    assert_eq!(param(enc[1], "key_uri"), &text("http://h/p/q/key.bin"));
    assert_eq!(param(enc[1], "keyformat"), &text("none"));
    assert_eq!(param(enc[1], "drm"), &text("none"));
    assert_eq!(f.len(), 2, "{f:?}");
    for (kf, drm) in [
        ("urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed", "Widevine"),
        ("com.microsoft.playready", "PlayReady"),
    ] {
        let (_, f) = media(&format!(
            "#EXTM3U\n#EXT-X-VERSION:5\n#EXT-X-TARGETDURATION:6\n\
             #EXT-X-KEY:METHOD=SAMPLE-AES-CTR,URI=\"data:x\",KEYFORMAT=\"{kf}\"\n\
             #EXTINF:6,\na.mp4\n#EXT-X-ENDLIST\n"
        ));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(param(&f[0], "drm"), &text(drm));
        assert_eq!(param(&f[0], "method"), &text("SAMPLE-AES-CTR"));
    }
}

#[covers("HLS.CHECK.01")]
#[test]
fn malformed_attribute_is_reported_at_its_line() {
    let (m, f) = master(&fixture("master_malformed_attribute.m3u8"));
    assert_eq!(of(&f, "hls-malformed-attribute"), [(2, Severity::Error)]);
    let bad = f
        .iter()
        .find(|f| f.def.id == "hls-malformed-attribute")
        .unwrap();
    assert_eq!(param(bad, "tag"), &text("EXT-X-STREAM-INF"));
    assert_eq!(param(bad, "attribute"), &text("BANDWIDTH"));
    assert_eq!(param(bad, "value"), &text("12x4"));
    // La variante est gardée, sans débit ; ses autres attributs sont lus.
    assert_eq!(m.variants.len(), 3);
    assert_eq!(m.variants[0].bandwidth, None);
    assert_eq!(m.variants[0].resolution, Some((640, 360)));
    // Syntaxe de liste cassée : guillemet non fermé, attribut sans `=`.
    for (line, attr) in [
        ("#EXT-X-STREAM-INF:BANDWIDTH=1,CODECS=\"avc1", "CODECS"),
        ("#EXT-X-STREAM-INF:BANDWIDTH=1,PROGRAM-ID", "PROGRAM-ID"),
        ("#EXT-X-STREAM-INF:BANDWIDTH=1,RESOLUTION=640", "RESOLUTION"),
        ("#EXT-X-STREAM-INF:BANDWIDTH=1,FRAME-RATE=abc", "FRAME-RATE"),
    ] {
        let (_, f) = master(&format!("#EXTM3U\n{line}\nv.m3u8\n"));
        let got: Vec<(u32, &Param)> = f
            .iter()
            .filter(|f| f.def.id == "hls-malformed-attribute")
            .map(|f| (f.line, param(f, "attribute")))
            .collect();
        assert_eq!(got, [(2, &text(attr))], "{line}");
    }
    // Conforme : aucun constat de syntaxe.
    let (_, f) = master(&fixture("master_two_variants_one_audio.m3u8"));
    assert!(f.is_empty());
}

#[covers("HLS.CHECK.01")]
#[test]
fn missing_attribute_is_reported() {
    let (_, f) = master(&fixture("master_malformed_attribute.m3u8"));
    let missing: Vec<(u32, &Param, &Param)> = f
        .iter()
        .filter(|f| f.def.id == "hls-missing-attribute")
        .map(|f| (f.line, param(f, "tag"), param(f, "attribute")))
        .collect();
    assert_eq!(
        missing,
        [(4, &text("EXT-X-STREAM-INF"), &text("BANDWIDTH"))]
    );
    let (m, f) = media(&fixture("media_missing_attributes.m3u8"));
    let missing: Vec<(u32, &Param, &Param)> = f
        .iter()
        .filter(|f| f.def.id == "hls-missing-attribute")
        .map(|f| (f.line, param(f, "tag"), param(f, "attribute")))
        .collect();
    assert_eq!(
        missing,
        [
            (1, &text("EXTM3U"), &text("EXT-X-TARGETDURATION")),
            (3, &text("EXT-X-MAP"), &text("URI")),
            (4, &text("EXT-X-KEY"), &text("URI")),
        ]
    );
    assert_eq!(m.target_duration, None);
    assert!(
        f.iter()
            .all(|f| f.severity == Severity::Error || f.def.id == "hls-encrypted")
    );
    // Variante sans ligne d'URI.
    let (m, f) = master("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\n");
    assert!(m.variants.is_empty());
    assert_eq!(of(&f, "hls-missing-attribute"), [(2, Severity::Error)]);
    assert_eq!(param(&f[0], "attribute"), &text("URI"));
}

#[covers("HLS.CHECK.12")]
#[test]
fn group_missing_is_reported() {
    let (_, f) = master(&fixture("master_malformed_attribute.m3u8"));
    assert_eq!(of(&f, "hls-group-missing"), [(6, Severity::Error)]);
    let g = f.iter().find(|f| f.def.id == "hls-group-missing").unwrap();
    assert_eq!(param(g, "attribute"), &text("AUDIO"));
    assert_eq!(param(g, "group"), &text("absent"));
    // Groupes définis (dont CLOSED-CAPTIONS=NONE) : rien.
    let (_, f) = master(&fixture("master_full.m3u8"));
    assert!(of(&f, "hls-group-missing").is_empty());
    // Groupe défini mais d'un autre type.
    let (_, f) = master(
        "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"g\",NAME=\"a\"\n\
         #EXT-X-STREAM-INF:BANDWIDTH=1,SUBTITLES=\"g\"\nv.m3u8\n",
    );
    assert_eq!(of(&f, "hls-group-missing"), [(3, Severity::Error)]);
}

#[covers("HLS.PARSE.04")]
#[test]
fn hostile_input_stays_bounded() {
    // Une ligne de 4 Mio et 200 000 balises inconnues : lu, constats plafonnés.
    let mut t = String::from("#EXTM3U\n#EXT-X-STREAM-INF:CODECS=\"");
    t.push_str(&"a".repeat(4 << 20));
    t.push('\n');
    for _ in 0..200_000 {
        t.push_str("#EXT-X-ZZZ\n");
    }
    let (_, f) = read(&t);
    let unknown = of(&f, "hls-unknown-tag").len();
    assert_eq!(unknown, ma_hls::MAX_FINDINGS_PER_MESSAGE);
    let capped: Vec<&Finding> = f
        .iter()
        .filter(|f| f.def.id == "hls-findings-capped")
        .collect();
    assert_eq!(capped.len(), 1);
    assert_eq!(param(capped[0], "message"), &text("hls-unknown-tag"));
    assert_eq!(
        param(capped[0], "omitted"),
        &Param::UInt(200_000 - ma_hls::MAX_FINDINGS_PER_MESSAGE as u64)
    );
    // Valeur d'un constat tronquée.
    let (_, f) = read(&format!("#EXTM3U\n#EXT-X-{}\n", "Y".repeat(100_000)));
    let Param::Text(tag) = param(&f[0], "tag") else {
        panic!()
    };
    assert!(tag.len() <= 2 * ma_hls::MAX_PARAM_CHARS);
}

#[test]
fn findings_become_hls_messages() {
    let (_, f) = media(&fixture("media_extinf_over_target.m3u8"));
    let m = f[0].to_message();
    assert_eq!(m.id, "hls-extinf-over-target");
    assert_eq!(m.family, ma_core::Family::Hls);
    assert_eq!(m.sub_family, "Parsing");
    assert_eq!(m.severity, Severity::Error);
    assert_eq!(m.params, f[0].params);
}

#[test]
fn catalog_complete() {
    let locales = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    let issues = ma_testkit::check_catalog(messages::MESSAGES, &locales);
    assert!(issues.is_empty(), "{issues:?}");
}

// ---------------------------------------------------------------------------------------------
// Fichiers de référence : chaque `tests/fixtures/*.m3u8` est lu contre la base
// `http://h/p/q/<nom>` ; sa lecture (playlist et constats, avec leurs lignes) est comparée à
// `<nom>.golden`. `MA_BLESS=1` les réécrit.

/// URI résolue (vérifiée à la lecture).
fn url(u: &ma_hls::Uri) -> String {
    u.url().unwrap().to_string()
}

fn dump_key(out: &mut String, k: &ma_hls::Key) {
    let iv = k.iv.map(|iv| {
        iv.iter().fold(String::from("0x"), |mut s, b| {
            let _ = write!(s, "{b:02X}");
            s
        })
    });
    let _ = writeln!(
        out,
        "    key l{} {:?} uri={:?} iv={iv:?} keyformat={:?}",
        k.line,
        k.method,
        k.uri.as_ref().map(url),
        k.keyformat
    );
}

#[allow(clippy::too_many_lines)] // un bloc par élément du modèle
fn dump(p: &Playlist, findings: &[Finding]) -> String {
    let mut o = String::new();
    match p {
        Playlist::Master(m) => {
            let _ = writeln!(
                o,
                "master version={:?} independent_segments={}",
                m.version, m.independent_segments
            );
            for (title, list) in [("variant", &m.variants), ("iframe", &m.iframe_variants)] {
                for v in list {
                    let _ = writeln!(
                        o,
                        "  {title} l{} {} bw={:?} avg={:?} codecs={:?} res={:?} fps={:?} \
                         audio={:?} video={:?} subs={:?} cc={:?}",
                        v.line,
                        url(&v.uri),
                        v.bandwidth,
                        v.average_bandwidth,
                        v.codecs,
                        v.resolution,
                        v.frame_rate,
                        v.audio,
                        v.video,
                        v.subtitles,
                        v.closed_captions
                    );
                }
            }
            for r in &m.renditions {
                let _ = writeln!(
                    o,
                    "  rendition l{} {:?} group={:?} name={:?} lang={:?} default={} autoselect={} uri={:?}",
                    r.line,
                    r.kind,
                    r.group_id,
                    r.name,
                    r.language,
                    r.default,
                    r.autoselect,
                    r.uri.as_ref().map(url)
                );
            }
            for k in &m.session_keys {
                dump_key(&mut o, k);
            }
        }
        Playlist::Media(m) => {
            let _ = writeln!(
                o,
                "media version={:?} target={:?} seq={} disc_seq={} type={:?} endlist={} \
                 independent_segments={} live={}",
                m.version,
                m.target_duration,
                m.media_sequence,
                m.discontinuity_sequence,
                m.playlist_type,
                m.endlist,
                m.independent_segments,
                m.is_live()
            );
            for s in &m.segments {
                let _ = writeln!(
                    o,
                    "  segment l{} #{} {} dur={} range={:?} disc={} pdt={:?} map={:?}",
                    s.line,
                    s.seq,
                    url(&s.uri),
                    s.duration,
                    s.byterange.map(|b| (b.len, b.offset)),
                    s.discontinuity,
                    s.program_date_time,
                    s.map
                        .as_ref()
                        .map(|m| (url(&m.uri), m.byterange.map(|b| (b.len, b.offset))))
                );
                if let Some(k) = &s.key {
                    dump_key(&mut o, k);
                }
            }
            for d in &m.dateranges {
                let _ = writeln!(
                    o,
                    "  daterange l{} seg{} id={:?} class={:?} start={:?} end={:?} dur={:?} \
                     planned={:?} out={:?} in={:?} cmd={:?} end_on_next={}",
                    d.line,
                    d.segment,
                    d.id,
                    d.class,
                    d.start_date,
                    d.end_date,
                    d.duration,
                    d.planned_duration,
                    d.scte35_out.as_ref().map(Vec::len),
                    d.scte35_in.as_ref().map(Vec::len),
                    d.scte35_cmd.as_ref().map(Vec::len),
                    d.end_on_next
                );
            }
            for c in &m.cues {
                let _ = writeln!(o, "  cue l{} seg{} {:?}", c.line, c.segment, c.kind);
            }
        }
    }
    for f in findings {
        let _ = writeln!(
            o,
            "finding l{} {:?} {} {:?}",
            f.line, f.severity, f.def.id, f.params
        );
    }
    o
}

#[covers("HLS.PARSE.01", "HLS.PARSE.02")]
#[test]
fn golden_files() {
    let bless = std::env::var_os("MA_BLESS").is_some_and(|v| v == "1");
    let mut names: Vec<PathBuf> = std::fs::read_dir(fixtures())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "m3u8"))
        .collect();
    names.sort();
    assert!(names.len() >= 10);
    let mut stale = Vec::new();
    for path in names {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let base = Url::parse(&format!("http://h/p/q/{name}")).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let got = match parse(&text, &base) {
            Ok((p, f)) => dump(&p, &f),
            Err(e) => format!("error {e:?}\n"),
        };
        let golden = path.with_extension("golden");
        if bless {
            std::fs::write(&golden, &got).unwrap();
        } else if std::fs::read_to_string(&golden).ok().as_deref() != Some(got.as_str()) {
            stale.push(name);
        }
    }
    assert!(
        stale.is_empty(),
        "lecture différente du fichier de référence (MA_BLESS=1 cargo nextest run -p ma-hls \
         golden_files) : {stale:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// Revue de la Tâche 6 (ronde 1).

#[covers("HLS.PARSE.04")]
#[test]
#[allow(clippy::many_single_char_names)]
fn keys_and_maps_are_shared_and_long_uris_refused() {
    use std::sync::Arc;
    // Clé et section d'initialisation : une seule copie pour tous les segments qu'elles couvrent.
    let mut t = String::from(
        "#EXTM3U\n#EXT-X-VERSION:6\n#EXT-X-TARGETDURATION:6\n\
         #EXT-X-KEY:METHOD=AES-128,URI=\"k.bin\"\n#EXT-X-MAP:URI=\"init.mp4\"\n",
    );
    for k in 0..10_000 {
        let _ = writeln!(t, "#EXTINF:6,\ns{k}.mp4");
    }
    t.push_str("#EXT-X-ENDLIST\n");
    let (m, _) = media(&t);
    assert_eq!(m.segments.len(), 10_000);
    let (k0, m0) = (
        m.segments[0].key.as_ref().unwrap(),
        m.segments[0].map.as_ref().unwrap(),
    );
    assert!(m.segments.iter().all(|s| {
        Arc::ptr_eq(s.key.as_ref().unwrap(), k0) && Arc::ptr_eq(s.map.as_ref().unwrap(), m0)
    }));
    // Une clé à URI de 4 Mio sur 1 000 segments : refusée (hls-invalid-uri), jamais recopiée.
    let long = "a".repeat(4 << 20);
    let mut t =
        format!("#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-KEY:METHOD=AES-128,URI=\"{long}\"\n");
    for k in 0..1_000 {
        let _ = writeln!(t, "#EXTINF:6,\ns{k}.ts");
    }
    let _ = write!(t, "#EXTINF:6,\n{long}\n#EXT-X-ENDLIST\n");
    let (m, f) = media(&t);
    assert_eq!(m.segments.len(), 1_000);
    let k0 = m.segments[0].key.as_ref().unwrap();
    assert_eq!(k0.uri, None);
    assert!(
        m.segments
            .iter()
            .all(|s| Arc::ptr_eq(s.key.as_ref().unwrap(), k0))
    );
    assert_eq!(
        of(&f, "hls-invalid-uri"),
        [(3, Severity::Error), (2005, Severity::Error)]
    );
    let Param::Text(v) = param(
        f.iter().find(|f| f.def.id == "hls-invalid-uri").unwrap(),
        "value",
    ) else {
        panic!()
    };
    assert!(v.len() <= 2 * ma_hls::MAX_PARAM_CHARS);
    // Limite : une URI résolue de MAX_URI_BYTES octets passe, un octet de plus non.
    let base = Url::parse("http://h/").unwrap();
    for (extra, ok) in [(0, true), (1, false)] {
        let seg = "s".repeat(ma_hls::MAX_URI_BYTES - "http://h/".len() + extra);
        let (p, _) = parse(
            &format!("#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6,\n{seg}\n#EXT-X-ENDLIST\n"),
            &base,
        )
        .unwrap();
        let Playlist::Media(m) = p else { panic!() };
        assert_eq!(m.segments.len() == 1, ok, "{extra}");
    }
}

#[covers("HLS.PARSE.02")]
#[test]
fn implicit_byterange_offset_needs_the_same_previous_resource() {
    let head = "#EXTM3U\n#EXT-X-VERSION:4\n#EXT-X-TARGETDURATION:6\n";
    // Segment précédent d'une autre ressource : offset illisible, 0, signalé.
    let (m, f) = media(&format!(
        "{head}#EXTINF:6,\n#EXT-X-BYTERANGE:100@0\na.ts\n#EXTINF:6,\n#EXT-X-BYTERANGE:50\nb.ts\n#EXT-X-ENDLIST\n"
    ));
    assert_eq!(
        m.segments[1].byterange.map(|b| (b.len, b.offset)),
        Some((50, 0))
    );
    assert_eq!(of(&f, "hls-malformed-attribute"), [(8, Severity::Error)]);
    assert_eq!(param(&f[0], "tag"), &text("EXT-X-BYTERANGE"));
    // Aucun segment précédent.
    let (m, f) = media(&format!(
        "{head}#EXTINF:6,\n#EXT-X-BYTERANGE:50\na.ts\n#EXT-X-ENDLIST\n"
    ));
    assert_eq!(
        m.segments[0].byterange.map(|b| (b.len, b.offset)),
        Some((50, 0))
    );
    assert_eq!(of(&f, "hls-malformed-attribute"), [(5, Severity::Error)]);
    // Segment précédent sans plage : pas d'offset implicite non plus.
    let (_, f) = media(&format!(
        "{head}#EXTINF:6,\na.ts\n#EXTINF:6,\n#EXT-X-BYTERANGE:50\na.ts\n#EXT-X-ENDLIST\n"
    ));
    assert_eq!(of(&f, "hls-malformed-attribute"), [(7, Severity::Error)]);
}

#[covers("HLS.CHECK.01")]
#[test]
fn key_without_method_keeps_the_previous_key() {
    let (m, f) = media(
        "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:6,\na.ts\n\
         #EXT-X-KEY:URI=\"k2\"\n#EXTINF:6,\nb.ts\n#EXT-X-ENDLIST\n",
    );
    assert_eq!(m.segments[1].key, m.segments[0].key);
    assert_eq!(
        m.segments[1]
            .key
            .as_ref()
            .unwrap()
            .uri
            .as_ref()
            .map(url)
            .unwrap(),
        "http://h/p/q/k"
    );
    let missing: Vec<(u32, &Param)> = f
        .iter()
        .filter(|f| f.def.id == "hls-missing-attribute")
        .map(|f| (f.line, param(f, "attribute")))
        .collect();
    assert_eq!(missing, [(6, &text("METHOD"))]);
}

#[covers("HLS.CHECK.01")]
#[test]
fn duplicate_attributes_are_reported() {
    let (m, f) = master("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1,BANDWIDTH=2\nv.m3u8\n");
    assert_eq!(m.variants[0].bandwidth, Some(1));
    let got: Vec<(u32, &Param, &Param)> = f
        .iter()
        .filter(|f| f.def.id == "hls-malformed-attribute")
        .map(|f| (f.line, param(f, "attribute"), param(f, "value")))
        .collect();
    assert_eq!(got, [(2, &text("BANDWIDTH"), &text("2"))]);
}

#[covers("HLS.CHECK.13")]
#[test]
fn negative_planned_duration_is_reported() {
    let (m, f) = media(
        "#EXTM3U\n#EXT-X-TARGETDURATION:6\n\
         #EXT-X-DATERANGE:ID=\"p\",START-DATE=\"2026-12-19T10:00:00Z\",PLANNED-DURATION=-3\n\
         #EXTINF:6,\na.ts\n#EXT-X-ENDLIST\n",
    );
    assert_eq!(m.dateranges[0].planned_duration, Some(-3.0));
    assert_eq!(of(&f, "hls-daterange-invalid"), [(3, Severity::Error)]);
    assert_eq!(param(&f[0], "reason"), &text("negative-planned-duration"));
}

#[covers("HLS.CHECK.01")]
#[test]
fn stream_inf_only_attributes_on_iframe_variants_are_reported() {
    let (m, f) = master(
        "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"x\"\n\
         #EXT-X-STREAM-INF:BANDWIDTH=1,AUDIO=\"a\"\nv.m3u8\n\
         #EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=1,URI=\"i.m3u8\",AUDIO=\"a\",SUBTITLES=\"s\",FRAME-RATE=25\n",
    );
    let i = &m.iframe_variants[0];
    assert_eq!(
        (i.audio.as_ref(), i.subtitles.as_ref(), i.frame_rate),
        (None, None, None)
    );
    let got: Vec<(u32, &Param)> = f
        .iter()
        .filter(|f| f.def.id == "hls-malformed-attribute")
        .map(|f| (f.line, param(f, "attribute")))
        .collect();
    assert_eq!(
        got,
        [
            (5, &text("AUDIO")),
            (5, &text("SUBTITLES")),
            (5, &text("FRAME-RATE"))
        ]
    );
    // Écartés : pas de groupe absent pour SUBTITLES="s".
    assert!(of(&f, "hls-group-missing").is_empty());
}

#[test]
fn findings_carry_their_manifest_line() {
    let (_, f) = media(&fixture("media_extinf_over_target.m3u8"));
    let m = f[0].to_message_at("variant:0");
    assert_eq!(m.id, "hls-extinf-over-target");
    assert_eq!(&m.params[..2], &f[0].params[..]);
    assert_eq!(
        &m.params[2..],
        [("playlist", text("variant:0")), ("line", Param::UInt(6))]
    );
}

// ---------------------------------------------------------------------------------------------
// Revue de la Tâche 6 (ronde 2, décision 10) : modèle proportionnel au texte lu.

#[covers("HLS.PARSE.04")]
#[test]
fn model_stays_proportional_to_the_text() {
    use std::sync::Arc;
    // Base de 8 Kio, 16 Mio de segments minimaux (« a » relatif).
    let base = Url::parse(&format!(
        "http://h/{}.m3u8",
        "p".repeat(ma_hls::MAX_URI_BYTES - "http://h/.m3u8".len() - 16)
    ))
    .unwrap();
    assert!(base.as_str().len() > 8_000);
    let mut body = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:1\n");
    let mut n = 0u64;
    while body.len() < 16 << 20 {
        body.push_str("#EXTINF:1,\na\n");
        n += 1;
    }
    body.push_str("#EXT-X-ENDLIST\n");
    let (p, f) = parse(&body, &base).unwrap();
    let Playlist::Media(m) = p else { panic!() };
    assert_eq!(m.segments.len(), ma_hls::MAX_SEGMENTS_PER_PLAYLIST);
    let b0 = m.segments[0].uri.base();
    let written: usize = m.segments.iter().map(|s| s.uri.as_written().len()).sum();
    assert_eq!(written, ma_hls::MAX_SEGMENTS_PER_PLAYLIST);
    assert!(m.segments.iter().all(|s| Arc::ptr_eq(s.uri.base(), b0)));
    // La résolution se fait à la demande.
    assert_eq!(
        m.segments[0].uri.url().unwrap().as_str(),
        base.join("a").unwrap().as_str()
    );
    let over: Vec<&Finding> = f
        .iter()
        .filter(|f| f.def.id == "hls-too-many-entries")
        .collect();
    assert_eq!(over.len(), 1, "{f:?}");
    assert_eq!(param(over[0], "kind"), &text("segments"));
    assert_eq!(
        param(over[0], "omitted"),
        &Param::UInt(n - ma_hls::MAX_SEGMENTS_PER_PLAYLIST as u64)
    );
    // 1er segment écarté : ligne de son EXTINF (en-tête 2 lignes, 2 lignes par segment).
    assert_eq!(
        over[0].line,
        3 + 2 * u32::try_from(ma_hls::MAX_SEGMENTS_PER_PLAYLIST).unwrap()
    );
}

/// Balises `EXT-X-CUE-*` au-delà de [`ma_hls::MAX_SEGMENTS_PER_PLAYLIST`] : écartées comme les
/// `EXT-X-DATERANGE`, un seul `hls-too-many-entries` (`cues`) à la ligne de la 1re écartée.
#[covers("HLS.PARSE.04")]
#[test]
fn cues_are_capped() {
    let max = ma_hls::MAX_SEGMENTS_PER_PLAYLIST;
    let mut t = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:1,\na\n");
    for _ in 0..max + 2 {
        t.push_str("#EXT-X-CUE-OUT-CONT\n");
    }
    t.push_str("#EXT-X-ENDLIST\n");
    let (p, f) = parse(&t, &Url::parse("http://h/p.m3u8").unwrap()).unwrap();
    let Playlist::Media(m) = p else { panic!() };
    assert_eq!(m.cues.len(), max);
    let over: Vec<&Finding> = f
        .iter()
        .filter(|f| f.def.id == "hls-too-many-entries")
        .collect();
    assert_eq!(over.len(), 1, "{over:?}");
    assert_eq!(param(over[0], "kind"), &text("cues"));
    assert_eq!(param(over[0], "omitted"), &Param::UInt(2));
    assert_eq!(over[0].line, 5 + u32::try_from(max).unwrap());
}

#[covers("HLS.PARSE.04")]
#[test]
fn variants_are_capped() {
    let mut t = String::from("#EXTM3U\n");
    for k in 0..=ma_hls::MAX_VARIANTS_PER_PLAYLIST {
        let _ = writeln!(t, "#EXT-X-STREAM-INF:BANDWIDTH={k}\nv{k}.m3u8");
    }
    let (m, f) = master(&t);
    assert_eq!(m.variants.len(), ma_hls::MAX_VARIANTS_PER_PLAYLIST);
    let over: Vec<&Finding> = f
        .iter()
        .filter(|f| f.def.id == "hls-too-many-entries")
        .collect();
    assert_eq!(over.len(), 1);
    assert_eq!(param(over[0], "kind"), &text("variants"));
    assert_eq!(param(over[0], "omitted"), &Param::UInt(1));
}

/// `KEYFORMAT`, `KEYFORMATVERSIONS` et `METHOD` inconnu de plus de `MAX_KEY_ATTRIBUTE_BYTES`
/// octets : `hls-malformed-attribute`, clé gardée, attribut ignoré. Après une clé `NONE`, les
/// segments suivants restent chiffrés (méthode jamais `NONE`) ; un `METHOD` trop long devient la
/// méthode inconnue bornée `"unknown"`. À la limite, l'attribut est gardé tel quel.
#[covers("HLS.PARSE.02")]
#[test]
fn over_long_key_attributes_are_refused() {
    let max = ma_hls::MAX_KEY_ATTRIBUTE_BYTES;
    let head = "#EXTM3U\n#EXT-X-VERSION:5\n#EXT-X-TARGETDURATION:6\n";
    for (attr, quoted) in [
        ("KEYFORMAT", true),
        ("KEYFORMATVERSIONS", true),
        ("METHOD", false),
    ] {
        for (len, ok) in [(max, true), (max + 1, false), (2 << 10, false)] {
            let raw = "x".repeat(len);
            let v = if quoted {
                format!("\"{raw}\"")
            } else {
                raw.clone()
            };
            let key = if attr == "METHOD" {
                format!("#EXT-X-KEY:METHOD={v},URI=\"k.bin\"")
            } else {
                format!("#EXT-X-KEY:METHOD=AES-128,URI=\"k.bin\",{attr}={v}")
            };
            let (m, f) = media(&format!(
                "{head}#EXT-X-KEY:METHOD=NONE\n#EXTINF:6,\ns0.ts\n{key}\n\
                 #EXTINF:6,\ns1.ts\n#EXTINF:6,\ns2.ts\n#EXT-X-ENDLIST\n"
            ));
            for s in &m.segments[1..] {
                let k = s.key.as_ref().expect("clé gardée");
                assert_ne!(k.method, KeyMethod::None, "{attr} {len}");
                match (attr, ok) {
                    ("METHOD", true) => assert_eq!(k.method, KeyMethod::Other(raw.clone())),
                    ("METHOD", false) => {
                        assert_eq!(k.method, KeyMethod::Other("unknown".into()));
                    }
                    ("KEYFORMAT", _) => {
                        assert_eq!(k.method, KeyMethod::Aes128);
                        assert_eq!(k.keyformat.as_deref(), ok.then_some(raw.as_str()));
                    }
                    _ => assert_eq!(k.method, KeyMethod::Aes128),
                }
            }
            let bad = of(&f, "hls-malformed-attribute");
            assert_eq!(bad.is_empty(), ok, "{attr} {len} : {f:?}");
            if !ok {
                assert_eq!(bad, [(7, Severity::Error)]);
            }
        }
    }
}

/// Décision du porteur (2026-12-22, M8b Tâche 0b) : l'outil sert au diagnostic, les
/// identifiants d'URL (`user:pass@`) et les jetons de la chaîne de requête des paramètres de
/// message sont montrés tels qu'ils sont écrits ou résolus : clé chiffrée relative résolue
/// contre une base à identifiants (`hls-encrypted`), URI illisible (`hls-invalid-uri`),
/// attribut mal formé (`hls-malformed-attribute`).
#[test]
fn message_params_show_credentials_as_written() {
    let base = Url::parse("https://user:s3cr3t@h.example/p/media.m3u8?token=t0k").unwrap();
    let t = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-KEY:METHOD=AES-128,URI=\"k.bin?sig=abc\"\n\
             #EXTINF:6,\nhttp://u2:p2@[bad/s0.ts\n\
             #EXT-X-KEY:METHOD=AES-128,URI=\"https://u3:p3@h.example/k2.bin\",IV=https://u4:p4@x\n\
             #EXTINF:6,\ns1.ts\n#EXT-X-ENDLIST\n";
    let (_, f) = parse(t, &base).unwrap();
    let find = |id: &str| {
        f.iter()
            .find(|x| x.def.id == id)
            .unwrap_or_else(|| panic!("{id} attendu : {f:?}"))
    };
    assert_eq!(
        param(find("hls-encrypted"), "key_uri"),
        &text("https://user:s3cr3t@h.example/p/k.bin?sig=abc")
    );
    assert_eq!(
        param(find("hls-invalid-uri"), "value"),
        &text("http://u2:p2@[bad/s0.ts")
    );
    assert_eq!(
        param(find("hls-malformed-attribute"), "value"),
        &text("https://u4:p4@x")
    );
}
