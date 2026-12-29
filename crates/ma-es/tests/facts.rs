//! Faits typés d'une vidéo (`video_facts`), comparés à `ffprobe` et à des octets construits.

use std::fmt::Write as _;
use std::path::PathBuf;

use ma_core::facts::{
    DeclaredRate, Entropy, FactId, FactUnit, HdrNature, PictureCoding, VideoFacts,
};
use ma_core::hdr::{ContentLight, DoviConfig, Mastering};
use ma_core::{Chroma, Codec, Interp, Ratio, Scan};
use ma_es::{ContainerHdr, au_data, au_syntax, framer, units, video_facts};

/// Conteneur qui ne dit rien.
const NONE: ContainerHdr = ContainerHdr {
    dovi: None,
    mastering: None,
    content_light: None,
    sei: Vec::new(),
};
use ma_testkit::{CorpusEntry, all, corpus_file, ffmpeg_es, ffprobe_video_stream, manifest};

fn codec_of(e: &CorpusEntry) -> Option<Codec> {
    match e.codec.as_str() {
        "h264" => Some(Codec::H264),
        "hevc" => Some(Codec::Hevc),
        "mpeg2video" => Some(Codec::Mpeg2),
        _ => None,
    }
}

/// Entrées que `ffprobe` n'ouvre pas : paquets de 208 octets, codecs non reconnus.
const NOT_PROBED: [&str; 2] = ["ts208_h264", "ts_unsupported"];

/// Entrées saines du corpus lues par `ffprobe`, dont la 1re vidéo est d'un codec analysé (hors
/// `--big`).
fn clean_entries() -> impl Iterator<Item = (&'static CorpusEntry, Codec)> {
    all()
        .iter()
        .filter(|e| e.clean && !e.big && !NOT_PROBED.contains(&e.name.as_str()))
        .filter_map(|e| Some((e, codec_of(e)?)))
}

/// Unités d'accès de la 1re vidéo de `name`, dans l'ordre de décodage ; les `max` premières.
fn aus(name: &str, codec: Codec, max: usize) -> Vec<Vec<u8>> {
    let es = ffmpeg_es(&corpus_file(name));
    let mut f = framer(codec);
    let mut out = Vec::new();
    f.push(&es, &mut out);
    f.finish(&mut out);
    let at = |v: u64| usize::try_from(v).unwrap();
    out.iter()
        .take(max)
        .map(|b| es[at(b.start)..at(b.end)].to_vec())
        .collect()
}

/// P8 : les données de séquence gardent leurs valeurs. Instantané pris avant que `seq_info` ne
/// devienne une projection des faits. `hevc_interlaced_fields` exclue (cadence divisée par deux,
/// `SYN.HEVC.FIELD.01`).
#[ma_trace::covers("SHEET.FACT.01", "DATA.SEQ.01")]
#[test]
fn seq_info_unchanged() {
    let mut got = String::new();
    for (e, codec) in clean_entries().filter(|(e, _)| e.name != "hevc_interlaced_fields") {
        let first = aus(&e.name, codec, 8)
            .iter()
            .find_map(|au| au_data(codec, au, &[], &[]).seq)
            .unwrap_or_else(|| panic!("{} : séquence", e.name));
        writeln!(got, "{} {first:?}", e.name).unwrap();
    }
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/seq_info.txt");
    if std::env::var_os("MA_BLESS").is_some_and(|v| v == "1") {
        std::fs::write(&path, &got).unwrap();
    }
    let want = std::fs::read_to_string(&path).unwrap();
    for (g, w) in got.lines().zip(want.lines()) {
        assert_eq!(g, w);
    }
    assert_eq!(got.lines().count(), want.lines().count());
}

/// Faits de la 1re image interprétable de `name`, et ses octets.
fn first_facts(name: &str) -> (VideoFacts, Vec<u8>) {
    let codec = codec_of(&manifest(name)).expect("codec analysé");
    aus(name, codec, 8)
        .into_iter()
        .find_map(|au| video_facts(codec, &[], &au, &NONE).map(|f| (f, au)))
        .unwrap_or_else(|| panic!("{name} : faits"))
}

fn ratio(r: Option<Ratio>) -> Option<(u32, u32)> {
    r.map(|r| (r.num, r.den))
}

/// Nom `ffprobe` d'un code de primaires, de transfert ou de matrice présent au corpus ; « non
/// spécifié » (2) y est inconnu.
fn h273(kind: FactId, code: Option<u8>) -> Option<String> {
    let name = match (kind, code?) {
        (_, 2) => return None,
        (_, 1) => "bt709",
        (FactId::Primaries | FactId::Matrix, 5) => "bt470bg",
        (_, 6) => "smpte170m",
        (FactId::Primaries, 9) => "bt2020",
        (FactId::Transfer, 14) => "bt2020-10",
        (FactId::Transfer, 16) => "smpte2084",
        (FactId::Transfer, 18) => "arib-std-b67",
        (FactId::Matrix, 9) => "bt2020nc",
        (k, c) => panic!("{k:?} {c} : nom FFmpeg à ajouter"),
    };
    Some(name.to_owned())
}

/// Écarts connus de `ffprobe`, tous vérifiés ici : HEVC codé en trames (cadence des trames,
/// balayage dit progressif) ; transfert de la SEI 147 à la place de celui de la VUI
/// (`hevc_hlg14_sei`) ; cadence des tics, le double, en ES brut H.264 ; cadence estimée sur les
/// PTS, un pour deux images (`h264_720p_pes_grouped`) ; film en 3:2 (`mpeg2_pulldown`) : cadence des
/// trames, et balayage des images (`progressive_frame`) au lieu de celui de la séquence ; MPEG-2 dit
/// toujours en plage limitée, ce que la norme impose sans champ.
#[ma_trace::covers("SHEET.FACT.01")]
#[test]
fn facts_match_ffprobe() {
    let mut checked = 0;
    for (e, codec) in clean_entries() {
        let name = &e.name;
        let (f, _) = first_facts(name);
        let p = ffprobe_video_stream(&corpus_file(name));
        let seq = &f.seq;
        assert_eq!(f.codec(), codec, "{name}");
        assert_eq!((seq.width, seq.height), (p.width, p.height), "{name}");
        assert_eq!(ratio(seq.sar), p.sar, "{name}");
        assert_eq!(ratio(seq.dar), p.dar, "{name}");
        let rate = match ratio(f.picture_rate) {
            Some((25, 1)) if name == "h264_720p_pes_grouped" => Some((25, 2)),
            Some((30, 1)) if name == "mpeg2_pulldown" => Some((60, 1)),
            Some((n, d)) if codec == Codec::H264 && e.has("raw_es") => Some((2 * n, d)),
            r => r,
        };
        assert_eq!(rate, p.frame_rate, "{name}");
        let fields = f.coding == PictureCoding::Fields;
        assert_eq!(fields, name == "hevc_interlaced_fields", "{name}");
        if !fields {
            assert_eq!(seq.frame_rate, f.picture_rate, "{name}");
            match p.field_order.as_str() {
                "progressive" if name == "mpeg2_pulldown" => {
                    assert_eq!(seq.scan, Scan::Interlaced, "{name}");
                }
                "progressive" => assert_eq!(seq.scan, Scan::Progressive, "{name}"),
                "tt" | "bb" | "tb" | "bt" => assert_eq!(seq.scan, Scan::Interlaced, "{name}"),
                _ => {}
            }
        }
        let Interp::Name(profile) = seq.profile else {
            panic!("{name} : profil {:?}", seq.profile)
        };
        assert_eq!(Some(profile.to_owned()), p.profile, "{name}");
        let level = i64::from(f.level.expect("niveau").idc);
        let level = if codec == Codec::Mpeg2 {
            level & 0xF
        } else {
            level
        };
        // Deux séquences : ffprobe garde le niveau de la 2de (1080p).
        let probed = if name == "h264_two_sequences" {
            (31, Some(40))
        } else {
            (level, Some(level))
        };
        assert_eq!((level, p.level), probed, "{name}");
        let chroma = match seq.chroma {
            Chroma::Monochrome => "gray",
            Chroma::C420 => "yuv420p",
            Chroma::C422 => "yuv422p",
            Chroma::C444 => "yuv444p",
        };
        // Plage complète en 8 bits : FFmpeg la dit par le format (« yuvj »).
        let pix_fmt = match seq.bit_depth_luma {
            8 => chroma.to_owned(),
            d => format!("{chroma}{d}le"),
        };
        assert_eq!(p.pix_fmt.replace("yuvj", "yuv"), pix_fmt, "{name}");
        assert_eq!(h273(FactId::Primaries, f.primaries), p.primaries, "{name}");
        assert_eq!(h273(FactId::Matrix, f.matrix), p.matrix, "{name}");
        let transfer = f.alternative_transfer.or(f.transfer);
        assert_eq!(h273(FactId::Transfer, transfer), p.transfer, "{name}");
        let range = f.full_range.map(|full| if full { "pc" } else { "tv" });
        if codec == Codec::Mpeg2 {
            assert_eq!((range, p.range.as_deref()), (None, Some("tv")), "{name}");
        } else {
            assert_eq!(range, p.range.as_deref(), "{name}");
        }
        checked += 1;
    }
    assert!(checked > 50, "{checked} entrées");
}

/// Un flux sans description de couleur : rien de supposé. « Non spécifié » (2) est déclaré.
#[ma_trace::covers("SHEET.FACT.01")]
#[test]
fn undeclared_colour_is_none() {
    const COLOURS: [FactId; 3] = [FactId::Primaries, FactId::Transfer, FactId::Matrix];
    for name in ["h264_720p_closed", "hevc_720p_main10", "mpeg2_576i_closed"] {
        let (f, _) = first_facts(name);
        assert_eq!(
            (f.primaries, f.transfer, f.matrix),
            (None, None, None),
            "{name}"
        );
        assert_eq!(f.hdr, None, "{name} : nature sans transfert déclaré");
        for id in COLOURS.into_iter().chain([FactId::HdrNature]) {
            assert_eq!(f.source(id), None, "{name} : {id:?}");
        }
    }
    let (f, _) = first_facts("h264_576p_bt601");
    assert_eq!(
        (f.primaries, f.transfer, f.matrix),
        (Some(6), Some(6), Some(6))
    );
    assert!(COLOURS.iter().all(|&id| f.source(id).is_some()));
}

/// Unité SEI préfixe HEVC d'un message.
fn hevc_sei(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = vec![
        0,
        0,
        1,
        39 << 1,
        1,
        kind,
        u8::try_from(payload.len()).unwrap(),
    ];
    v.extend(payload);
    v.push(0x80);
    v
}

/// `au` avec `unit` (code de début compris) devant sa 1re tranche.
fn before_first_slice(au: &[u8], unit: &[u8]) -> Vec<u8> {
    let (at, _) = units(Codec::Hevc, au)
        .find(|(_, u)| ma_es::is_slice(Codec::Hevc, (u[0] >> 1) & 0x3F))
        .unwrap();
    [&au[..at - 3], unit, &au[at - 3..]].concat()
}

#[ma_trace::covers("SHEET.HDR.01")]
#[test]
fn hdr_natures() {
    for (name, want) in [
        ("bars_10bit", HdrNature::Sdr),
        ("hevc_pq_bare", HdrNature::Pq),
        ("hevc_hdr10", HdrNature::Hdr10),
        ("hevc_hlg18", HdrNature::Hlg),
        ("hevc_hlg14_sei", HdrNature::Hlg),
    ] {
        assert_eq!(first_facts(name).0.hdr, Some(want), "{name}");
    }
    let (f, _) = first_facts("hevc_hlg14_sei");
    assert_eq!((f.transfer, f.alternative_transfer), (Some(14), Some(18)));
    assert_eq!(
        f.source(FactId::HdrNature).unwrap().unit,
        FactUnit::Sei(147)
    );
    assert_eq!(f.source(FactId::Transfer).unwrap().unit, FactUnit::Sps);
    // Valeurs de l'encodage : mastering P3-D65 1000 / 0,0050 cd/m², MaxCLL 1000, MaxFALL 400.
    let (f, _) = first_facts("hevc_hdr10");
    assert_eq!(
        f.mastering,
        Some(Mastering {
            primaries: [(13_250, 34_500), (7_500, 3_000), (34_000, 16_000)],
            white: (15_635, 16_450),
            max_luminance: 10_000_000,
            min_luminance: 50,
        })
    );
    assert_eq!(
        f.content_light,
        Some(ContentLight {
            max_cll: 1000,
            max_fall: 400
        })
    );
    // Octets construits : aucun fichier réel.
    let (_, pq) = first_facts("hevc_pq_bare");
    let (_, hlg) = first_facts("hevc_hlg18");
    let nature = |au: &[u8], dovi: Option<&DoviConfig>| {
        let container = ContainerHdr {
            dovi: dovi.copied(),
            ..NONE
        };
        let f = video_facts(Codec::Hevc, &[], au, &container).unwrap();
        (f.hdr.unwrap(), f.source(FactId::HdrNature).map(|s| s.unit))
    };
    let sps = Some(FactUnit::Sps);
    let st2094 = hevc_sei(4, &[0xB5, 0, 0x3C, 0, 1, 4, 1, 0x40, 0x12, 0x34]);
    let plus = before_first_slice(&pq, &st2094);
    assert_eq!(nature(&plus, None), (HdrNature::Hdr10Plus, sps));
    // HDR10+ sans PQ : la nature reste celle du transfert, le fait dynamique est gardé.
    let odd = before_first_slice(&hlg, &st2094);
    assert_eq!(nature(&odd, None), (HdrNature::Hlg, sps));
    let f = video_facts(Codec::Hevc, &[], &odd, &NONE).unwrap();
    assert!(f.dynamic_hdr.hdr10plus);
    assert_eq!(f.source(FactId::DynamicHdr).unwrap().unit, FactUnit::Sei(4));
    // Niveaux de lumière seuls : HDR10.
    let cll = before_first_slice(&pq, &hevc_sei(144, &[3, 0xE8, 1, 0x90]));
    assert_eq!(nature(&cll, None), (HdrNature::Hdr10, sps));
    // Transfert 14 sans SEI 147 à 18 : pas HLG.
    let (_, bt2020) = first_facts("hevc_hlg14_sei");
    let other = before_first_slice(&strip_sei(&bt2020), &hevc_sei(147, &[14]));
    assert_eq!(nature(&other, None), (HdrNature::Sdr, sps));
    // Dolby Vision : unité 62, après les tranches ; profil connu du seul conteneur.
    let rpu = [&pq[..], &[0, 0, 1, 62 << 1, 1, 0x19, 8, 9]].concat();
    let dovi = |profile| HdrNature::DolbyVision { profile };
    assert_eq!(nature(&rpu, None), (dovi(None), None));
    // Types « non spécifiés » : un usage privé, ou une unité 63 seule, n'est pas du Dolby Vision.
    for private in [
        &[0, 0, 1, 62 << 1, 1, 0x20, 8, 9][..],
        &[0, 0, 1, 62 << 1, 1],
        &[0, 0, 1, 63 << 1, 1, 0x19, 8, 9],
    ] {
        let au = [&pq[..], private].concat();
        assert_eq!(nature(&au, None), nature(&pq, None));
        let f = video_facts(Codec::Hevc, &[], &au, &NONE).unwrap();
        assert!(!f.dynamic_hdr.dolby_vision);
    }
    let (_, avc) = first_facts("h264_720p_closed");
    for (first, seen) in [(0x19, true), (0x20, false)] {
        let au = [&avc[..], &[0, 0, 1, 28, first, 8, 9]].concat();
        let f = video_facts(Codec::H264, &[], &au, &NONE).unwrap();
        assert_eq!(f.dynamic_hdr.dolby_vision, seen);
    }
    let c = DoviConfig::from_syntax(8 << 9 | 6 << 3 | 0b101, Some(0x10));
    let declared = (dovi(Some(8)), Some(FactUnit::Container));
    assert_eq!(nature(&rpu, Some(&c)), declared);
    assert_eq!(nature(&pq, Some(&c)), declared);
    let with_dovi = ContainerHdr {
        dovi: Some(c),
        ..NONE
    };
    let f = video_facts(Codec::Hevc, &[], &pq, &with_dovi).unwrap();
    assert_eq!(
        (f.dynamic_hdr.dolby_vision, f.dynamic_hdr.dovi),
        (false, Some(c))
    );
}

/// Métadonnées HDR du conteneur : repli de celles de l'image, SEI de la configuration avant les
/// boîtes ; une vidéo PQ décrite par son seul conteneur est du HDR10.
#[ma_trace::covers("SHEET.HDR.01")]
#[test]
fn container_hdr_completes_the_picture() {
    let (_, pq) = first_facts("hevc_pq_bare");
    let light = |max_cll, max_fall| ContentLight { max_cll, max_fall };
    // NAL SEI de `hvcC` : sans code de début.
    let sei = |n, body: &[u8]| {
        let b = hevc_sei(n, body);
        let at = b.iter().position(|&x| x == 1).unwrap() + 1;
        b[at..].to_vec()
    };
    let boxes = ContainerHdr {
        content_light: Some(light(500, 200)),
        ..NONE
    };
    let read = |au: &[u8], c: &ContainerHdr| {
        let f = video_facts(Codec::Hevc, &[], au, c).unwrap();
        (
            f.hdr.unwrap(),
            f.content_light,
            f.source(FactId::ContentLight).map(|s| s.unit),
        )
    };
    let hdr10 = HdrNature::Hdr10;
    assert_eq!(read(&pq, &NONE), (HdrNature::Pq, None, None));
    assert_eq!(
        read(&pq, &boxes),
        (hdr10, Some(light(500, 200)), Some(FactUnit::Container))
    );
    let both = ContainerHdr {
        sei: vec![Vec::new(), sei(144, &[3, 0xE8, 1, 0x90])],
        ..boxes
    };
    assert_eq!(
        read(&pq, &both),
        (hdr10, Some(light(1000, 400)), Some(FactUnit::Sei(144)))
    );
    // L'image prime.
    let own = before_first_slice(&pq, &hevc_sei(144, &[0, 10, 0, 5]));
    assert_eq!(
        read(&own, &both),
        (hdr10, Some(light(10, 5)), Some(FactUnit::Sei(144)))
    );
    // Transfert préféré (HLG) ; un SEI qui ne vaut que pour son image (HDR10+) n'est pas repris.
    let (_, hlg14) = first_facts("hevc_hlg14_sei");
    let st2094 = sei(4, &[0xB5, 0, 0x3C, 0, 1, 4, 1, 0x40, 0x12, 0x34]);
    let c = ContainerHdr {
        sei: vec![sei(147, &[18]), st2094],
        ..NONE
    };
    assert_eq!(read(&strip_sei(&hlg14), &c).0, HdrNature::Hlg);
    assert_eq!(read(&pq, &c).0, HdrNature::Pq);
}

/// `au` sans ses SEI préfixes HEVC.
fn strip_sei(au: &[u8]) -> Vec<u8> {
    units(Codec::Hevc, au)
        .filter(|(_, u)| (u[0] >> 1) & 0x3F != 39)
        .flat_map(|(_, u)| [&[0, 0, 1], u].concat())
        .collect()
}

#[ma_trace::covers("SYN.HEVC.FIELD.01")]
#[test]
fn hevc_field_rate() {
    for (name, coding, pictures, pic_struct) in [
        ("hevc_interlaced_fields", PictureCoding::Fields, 50, 1),
        ("hevc_interlaced_frames", PictureCoding::Frames, 25, 3),
    ] {
        let (f, _) = first_facts(name);
        assert_eq!(ratio(f.seq.frame_rate), Some((25, 1)), "{name}");
        assert_eq!(ratio(f.picture_rate), Some((pictures, 1)), "{name}");
        assert_eq!(
            (f.coding, f.pic_struct),
            (coding, Some(pic_struct)),
            "{name}"
        );
        assert_eq!(f.seq.scan, Scan::Interlaced, "{name}");
    }
}

/// Le profil vient du SPS actif, même pour une image qui n'en porte pas.
#[ma_trace::covers("SHEET.FACT.02")]
#[test]
fn profile_source_is_sps() {
    let codec = Codec::H264;
    let (_, first) = first_facts("h264_720p_closed");
    // Jeux de la 1re image, donnés comme jeux reçus ; image sans SPS ni PPS.
    let sets: Vec<_> = units(codec, &first)
        .filter_map(|(_, u)| match u[0] & 0x1F {
            7 => Some((ma_core::ParamKind::Sps, u)),
            8 => Some((ma_core::ParamKind::Pps, u)),
            _ => None,
        })
        .enumerate()
        .map(|(i, (kind, bytes))| ma_es::StoredParam {
            kind,
            id: 0,
            serial: u32::try_from(i).unwrap(),
            dep: None,
            decode_idx: 0,
            offset: 0,
            bytes,
        })
        .collect();
    let bare = aus("h264_720p_closed", codec, 2).remove(1);
    assert!(units(codec, &bare).all(|(_, u)| u[0] & 0x1F != 7));
    assert_eq!(video_facts(codec, &[], &bare, &NONE), None, "sans jeux");
    let f = video_facts(codec, &sets, &bare, &NONE).unwrap();
    let s = f.source(FactId::Profile).unwrap();
    assert_eq!((s.unit, s.field), (FactUnit::Sps, "profile_idc"));
    assert_eq!(f.profile.unwrap().idc, 100);
    // Débit : le mesuré est à part, sans champ source.
    assert_eq!(f.measured, ma_core::facts::Measured::default());
    let (f, _) = first_facts("h264_level_rate");
    let Some(DeclaredRate::Hrd { nal, vcl }) = &f.bit_rate else {
        panic!("{:?}", f.bit_rate)
    };
    assert_eq!((nal[0].bit_rate, nal[0].cpb_size), (40_000_000, 30_000_000));
    assert_eq!(vcl, &[]);
    let s = f.source(FactId::Bitrate).unwrap();
    assert_eq!((s.unit, s.field), (FactUnit::Sps, "bit_rate_value_minus1"));
    assert_eq!(f.source(FactId::RapInterval), None);
}

/// Chaque origine nomme un champ présent dans l'arbre de son unité : « aller au champ » a
/// toujours une cible.
#[ma_trace::covers("SHEET.FACT.02")]
#[test]
fn sources_name_a_field_of_the_tree() {
    for name in [
        "h264_720p_closed",
        "h264_1080p_crop_top",
        "h264_1080i_mbaff",
        "h264_576p_bt601",
        "h264_level_rate",
        "h264_baseline_cabac",
        "hevc_hdr10",
        "hevc_hlg14_sei",
        "hevc_interlaced_fields",
        "hevc_interlaced_frames",
        "mpeg2_576i_closed",
    ] {
        let (f, au) = first_facts(name);
        let codec = f.codec();
        let syntax = au_syntax(codec, &au, &[], &[]);
        let mut found = 0;
        for id in FactId::ALL {
            let Some(s) = f.source(id) else { continue };
            let group = match s.unit {
                FactUnit::Vps => "video_parameter_set_rbsp",
                FactUnit::Sps if codec == Codec::H264 => "seq_parameter_set_data",
                FactUnit::Sps => "seq_parameter_set_rbsp",
                FactUnit::Pps => "pic_parameter_set_rbsp",
                FactUnit::SequenceHeader => "sequence_header",
                FactUnit::SequenceExtension => "sequence_extension",
                FactUnit::SequenceDisplayExtension => "sequence_display_extension",
                FactUnit::PictureExtension => "picture_coding_extension",
                FactUnit::Sei(_) => "sei_message",
                FactUnit::Container => panic!("{name} : {id:?} hors du flux"),
            };
            let named = |t: &ma_bits::UnitTree, n: &str| t.nodes.iter().any(|x| x.name == n);
            assert!(
                syntax
                    .units
                    .iter()
                    .any(|u| named(&u.tree, group) && named(&u.tree, s.field)),
                "{name} : {id:?} : {s:?}"
            );
            found += 1;
        }
        assert!(found >= 8, "{name} : {found} origines");
    }
}

/// Faits propres à chaque norme.
#[ma_trace::covers("SHEET.FACT.01")]
#[test]
fn facts_of_each_codec() {
    let (f, _) = first_facts("h264_1080i_mbaff");
    assert_eq!(
        (f.coding, f.entropy),
        (PictureCoding::Mbaff, Some(Entropy::Cabac))
    );
    assert_eq!(f.seq.scan, Scan::Interlaced);
    assert_eq!(f.crop, [0, 0, 0, 8]);
    assert!(f.output.max_reorder.is_some() && f.references.dpb.is_some());
    assert_eq!((f.tiles, f.transform_8x8), (None, Some(true)));
    let (f, _) = first_facts("hevc_720p_main10");
    let t = f.tiles.unwrap();
    assert_eq!((t.columns, t.rows), (1, 1));
    assert_eq!(f.profile.unwrap().space, Some(0));
    assert_eq!(f.level.unwrap().high_tier, Some(false));
    let (f, _) = first_facts("mpeg2_576i_closed");
    assert_eq!(
        f.bit_rate,
        Some(DeclaredRate::Vbv {
            bit_rate: 9_000_000,
            buffer: 1_835_008
        })
    );
    assert_eq!((f.pic_struct, f.delimiters), (Some(3), None));
    assert_eq!(f.profile.unwrap().idc, 0x48);
    for (name, aud) in [("ts_no_aud", false), ("h264_720p_closed", true)] {
        assert_eq!(first_facts(name).0.delimiters, Some(aud), "{name}");
    }
}

/// Entrées coupées ou corrompues : jamais de panique.
#[test]
fn damaged_first_au_never_panics() {
    for name in ["h264_level_rate", "hevc_hdr10", "mpeg2_576i_closed"] {
        let (f, au) = first_facts(name);
        let head = &au[..au.len().min(400)];
        for n in 0..head.len() {
            let _ = video_facts(f.codec(), &[], &head[..n], &NONE);
            for flip in [0xFF, 0x01] {
                let mut bad = head.to_vec();
                bad[n] ^= flip;
                let _ = video_facts(f.codec(), &[], &bad, &NONE);
            }
        }
    }
}

/// Un transfert réservé ou non spécifié ne dit pas la nature du signal ; un transfert nommé qui
/// n'est ni PQ ni HLG dit SDR.
#[ma_trace::covers("SHEET.HDR.01")]
#[test]
fn reserved_transfer_has_no_nature() {
    let (mut f, _) = first_facts("hevc_pq_bare");
    for t in 0..=u8::MAX {
        f.transfer = Some(t);
        f.deduce_hdr();
        let want = match t {
            0 | 2 | 3 | 19.. => None,
            16 => Some(HdrNature::Pq),
            18 => Some(HdrNature::Hlg),
            _ => Some(HdrNature::Sdr),
        };
        assert_eq!(f.hdr, want, "transfert {t}");
        let source = f.source(FactId::HdrNature);
        assert_eq!(source.is_some(), want.is_some(), "transfert {t}");
    }
}
