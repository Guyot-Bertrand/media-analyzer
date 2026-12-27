//! Arbres syntaxiques d'une image à la demande (`SyntaxAccess`) : jeux de paramètres en vigueur
//! (arbre de gauche), unités de l'image dans l'ordre du flux (arbre de droite), correspondance
//! bits/octets ; pour un TS et pour un ES brut.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ma_bits::{End, UnitTree, Value, rbsp};
use ma_core::facts::{FactId, FactUnit, HdrNature};
use ma_core::{
    AuSource, BlockRun, Chroma, Codec, Family, Interp, Label, ParamKind, PicStructure, PictureType,
    PixelRect, PtsOrder, RapKind, Ratio, Scan, SeqInfo, SliceArea, SliceShape,
};
use ma_es::{AuUnit, ParamSet};
use ma_io::FileSource;
use ma_open::{
    DEFAULT_SYNTAX_LAUNCH, ES_TRACK, EsFile, EsReader, FrameData, FrameSyntax, FsResolver, Launch,
    Location, MAX_POC_WALK, MediaFile, OpenOptions, Registry, SyntaxAccess, SyntaxError, TsReader,
};
use ma_store::{
    MessageFilter, PageFrom, ReadLane, RunKind, RunStatus, Store, StoreError, StoreOptions,
    Workspace, WriterHold,
};
use ma_testkit::bmff::{
    BoxBuf, Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, build, es_samples,
};
use ma_testkit::{
    annexb_units, corpus_file, corpus_file_if_present, ffprobe_video_stream, parse_trace,
};
use ma_ts::TsAuSource;

const ES: [(&str, Codec); 4] = [
    ("es_h264", Codec::H264),
    ("es_hevc", Codec::Hevc),
    ("es_mpeg2", Codec::Mpeg2),
    ("es_h264_bin", Codec::H264),
];

/// Base neuve dans un espace de travail temporaire (gardé vivant par la base).
fn store() -> Arc<Store> {
    Arc::new(Workspace::temporary().unwrap())
        .create_store(StoreOptions::default())
        .unwrap()
}

/// ES brut `path` indexé entièrement ; le fichier garde l'index vivant.
fn es_file(path: &Path, codec: Codec) -> (EsFile, SyntaxAccess) {
    let mut f = EsFile::start_with_syntax(
        ma_io::Source::File(FileSource::open(path).unwrap()),
        codec,
        store(),
        ma_es::SyntaxLevel::Full,
    );
    f.join().unwrap();
    let syn = f.syntax();
    (f, syn)
}

/// Média du corpus ouvert par le registre, indexé entièrement, et l'accès à la syntaxe de sa
/// 1re vidéo.
fn opened(name: &str) -> (Box<dyn MediaFile>, Arc<SyntaxAccess>) {
    opened_path(&corpus_file(name), Duration::from_secs(60))
}

/// Média `path` ouvert par le registre, indexé en moins de `limit`.
fn opened_path(path: &Path, limit: Duration) -> (Box<dyn MediaFile>, Arc<SyntaxAccess>) {
    let name = path.display();
    let ws = Arc::new(Workspace::temporary().unwrap());
    let media = Registry::mvp()
        .open(
            Location::File(path.to_path_buf()),
            Arc::new(FsResolver),
            &ws,
            StoreOptions::default(),
        )
        .unwrap();
    let t0 = Instant::now();
    while !media.progress().complete {
        assert!(t0.elapsed() < limit, "{name} : indexation trop longue");
        std::thread::sleep(Duration::from_millis(5));
    }
    let video = media.videos()[0].id;
    let last = media.videos().iter().map(|v| v.id).max().unwrap();
    assert!(media.syntax(last + 1).is_none());
    let syn = media.syntax(video).expect("accès à la syntaxe");
    (media, syn)
}

/// 1re feuille `name` d'un arbre, en entier.
fn value(t: &UnitTree, name: &str) -> Option<i64> {
    t.nodes
        .iter()
        .find(|n| n.name == name && n.value.is_some())
        .and_then(|n| match n.value? {
            Value::U(v) => i64::try_from(v).ok(),
            Value::S(v) => Some(v),
            Value::Flag(f) => Some(i64::from(f)),
            Value::Opaque => None,
        })
}

fn count(t: &UnitTree, name: &str) -> usize {
    t.nodes.iter().filter(|n| n.name == name).count()
}

fn frame(syn: &SyntaxAccess, n: u32) -> FrameSyntax {
    syn.frame(n, &|| false)
        .unwrap_or_else(|e| panic!("image {n} : {e:?}"))
}

/// 1re tranche de l'image.
fn first_slice(codec: Codec, units: &[AuUnit]) -> &AuUnit {
    units
        .iter()
        .find(|u| ma_es::is_slice(codec, u.unit_type))
        .expect("tranche")
}

#[ma_trace::covers("SYN.TREE.01")]
#[test]
fn hevc_left_tree_has_vps_sps_pps_of_the_first_slice() {
    let (_media, syn) = opened("es_hevc");
    assert_eq!(syn.codec(), Codec::Hevc);
    for n in [0, 137] {
        let f = frame(&syn, n);
        assert!(f.syntax.interpretable);
        let kinds: Vec<_> = f.syntax.active.iter().map(|a| a.kind).collect();
        assert_eq!(
            kinds,
            [ParamKind::Vps, ParamKind::Sps, ParamKind::Pps],
            "image {n}"
        );
        let [vps, sps, pps] = &f.syntax.active[..] else {
            unreachable!()
        };
        for a in &f.syntax.active {
            assert_eq!(a.trees.len(), 1);
            assert!(a.decode_idx <= n);
        }
        let slice = &first_slice(Codec::Hevc, &f.syntax.units).tree;
        let pps_id = value(slice, "slice_pic_parameter_set_id").unwrap();
        assert_eq!(i64::from(pps.id), pps_id);
        assert_eq!(
            value(&pps.trees[0], "pps_pic_parameter_set_id"),
            Some(pps_id)
        );
        let sps_id = value(&pps.trees[0], "pps_seq_parameter_set_id").unwrap();
        assert_eq!(i64::from(sps.id), sps_id);
        assert_eq!(
            value(&sps.trees[0], "sps_seq_parameter_set_id"),
            Some(sps_id)
        );
        let vps_id = value(&sps.trees[0], "sps_video_parameter_set_id").unwrap();
        assert_eq!(i64::from(vps.id), vps_id);
        assert_eq!(
            value(&vps.trees[0], "vps_video_parameter_set_id"),
            Some(vps_id)
        );
    }
}

/// Unités de chaque paquet chez `trace_headers` (titres), hors `extradata`.
fn trace_packets(path: &Path) -> Vec<Vec<String>> {
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "debug", "-i"])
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
        .expect("ffmpeg introuvable");
    let stderr = String::from_utf8_lossy(&out.stderr);
    // Une ligne `Packet:` ouvre les unités de son paquet.
    let mut chunks = vec![String::new()];
    for line in stderr.lines() {
        if line.contains("[trace_headers @ ") && line.contains("] Packet:") {
            chunks.push(String::new());
        }
        let c = chunks.last_mut().unwrap();
        c.push_str(line);
        c.push('\n');
    }
    chunks
        .iter()
        .skip(1)
        .map(|c| parse_trace(c).into_iter().map(|u| u.title).collect())
        .collect()
}

/// Titre `trace_headers` d'une unité ; `None` pour un titre de sous-unité (charge de SEI).
fn trace_title(codec: Codec, u: &AuUnit) -> &'static str {
    match codec {
        Codec::H264 => match u.unit_type {
            1 | 5 => "Slice Header",
            6 => "Supplemental Enhancement Information",
            7 => "Sequence Parameter Set",
            8 => "Picture Parameter Set",
            9 => "Access Unit Delimiter",
            t => panic!("NAL {t} inattendue"),
        },
        Codec::Hevc => match u.unit_type {
            0..=31 => "Slice Segment Header",
            32 => "Video Parameter Set",
            33 => "Sequence Parameter Set",
            34 => "Picture Parameter Set",
            35 => "Access Unit Delimiter",
            39 => "Prefix Supplemental Enhancement Information",
            40 => "Suffix Supplemental Enhancement Information",
            t => panic!("NAL {t} inattendue"),
        },
        Codec::Mpeg2 => match u.tree.nodes[0].name {
            "sequence_header" => "Sequence Header",
            "sequence_extension" => "Sequence Extension",
            "sequence_display_extension" => "Sequence Display Extension",
            "group_of_pictures_header" => "Group of Pictures Header",
            "picture_header" => "Picture Header",
            "picture_coding_extension" => "Picture Coding Extension",
            "user_data" => "User Data",
            "slice" => "Slice Header",
            r => panic!("unité {r} inattendue"),
        },
    }
}

#[ma_trace::covers("SYN.TREE.01")]
#[test]
fn right_tree_lists_every_nal_in_stream_order() {
    for (name, codec) in [
        ("es_hevc", Codec::Hevc),
        ("es_h264", Codec::H264),
        ("es_mpeg2", Codec::Mpeg2),
    ] {
        let (_media, syn) = opened(name);
        let packets = trace_packets(&corpus_file(name));
        for n in 0..10 {
            let f = frame(&syn, n);
            let ours: Vec<_> = f
                .syntax
                .units
                .iter()
                .map(|u| (u.offset as usize, u.unit_type))
                .collect();
            let theirs: Vec<_> = annexb_units(&f.au, codec != Codec::Mpeg2)
                .into_iter()
                .map(|(at, u)| {
                    let t = if codec == Codec::H264 {
                        u[0] & 0x1F
                    } else if codec == Codec::Hevc {
                        (u[0] >> 1) & 0x3F
                    } else {
                        u[0]
                    };
                    (at, t)
                })
                .collect();
            assert_eq!(ours, theirs, "{name}, image {n}");
            let titles: Vec<_> = f
                .syntax
                .units
                .iter()
                .map(|u| trace_title(codec, u))
                .collect();
            let known: Vec<_> = packets[n as usize]
                .iter()
                .filter(|t| !matches!(t.as_str(), "User Data Unregistered"))
                .map(String::as_str)
                .collect();
            assert_eq!(titles, known, "{name}, image {n}");
        }
    }
}

#[ma_trace::covers("SYN.TREE.02")]
#[test]
fn every_unit_sums_to_its_size() {
    for (name, codec) in ES {
        let (file, syn) = es_file(&corpus_file(name), codec);
        // Images signalées à l'indexation : leurs fautes sont attendues dans l'arbre.
        let reported: Vec<_> = file
            .store()
            .messages(&MessageFilter::default(), PageFrom::Start, 10_000)
            .unwrap()
            .into_iter()
            .filter(|m| m.family == Family::Syntax)
            .filter_map(|m| m.decode_idx)
            .collect();
        let mut units = 0;
        let mut checked = 0;
        for n in 0..50 {
            let f = frame(&syn, n);
            let clean = !reported.contains(&n);
            checked += usize::from(clean);
            for a in f.syntax.active.iter().filter(|_| clean) {
                for t in &a.trees {
                    assert_eq!(t.faults, [], "{name}, image {n}, {:?}", a.kind);
                    assert_eq!(t.end, End::Complete, "{name}, image {n}, {:?}", a.kind);
                }
            }
            for u in &f.syntax.units {
                let at = u.offset as usize;
                let bytes = &f.au[at..at + u.tree.stream_len as usize];
                let size = if codec == Codec::Mpeg2 {
                    bytes.len()
                } else {
                    rbsp(bytes).data.len()
                };
                assert_eq!(
                    u.tree.leaf_bits(),
                    8 * size as u64,
                    "{name}, image {n}, unité à {at}"
                );
                assert_eq!(u.tree.end, End::Complete, "{name}, image {n}, unité à {at}");
                if clean {
                    assert_eq!(u.tree.faults, [], "{name}, image {n}, unité à {at}");
                }
                units += 1;
            }
        }
        assert!(units > 50, "{name} : {units} unités");
        assert_eq!(checked, 50, "{name} : images signalées {reported:?}");
    }
}

/// H.264 fabriqué : SPS 0, PPS 0 (CAVLC, POC de type 0), tranches.
mod avc {
    use ma_bits::{BitWriter, escape};

    fn nal(header: u8, w: BitWriter) -> Vec<u8> {
        let mut v = vec![header];
        v.extend(escape(&w.finish()));
        v
    }

    /// SPS 0 : profil (`100` High, `244` High 4:4:4 ; autre : sans format de chrominance),
    /// `chroma_format_idc`, taille en macroblocs, lignes rognées en bas (en unités de 2).
    pub fn sps(profile: u8, chroma: u32, width_mbs: u32, height_mbs: u32, crop: u32) -> Vec<u8> {
        sps_vui(profile, chroma, width_mbs, height_mbs, crop, false)
    }

    /// [`sps`] Main 20 × 15 macroblocs avec une VUI qui donne 25 images par seconde.
    pub fn sps_25hz() -> Vec<u8> {
        sps_vui(77, 1, 20, 15, 0, true)
    }

    fn sps_vui(
        profile: u8,
        chroma: u32,
        width_mbs: u32,
        height_mbs: u32,
        crop: u32,
        timing: bool,
    ) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.u(8, u64::from(profile));
        w.u(8, 0);
        w.u(8, 40);
        w.ue(0);
        if profile >= 100 {
            w.ue(chroma);
            if chroma == 3 {
                w.u(1, 0);
            }
            w.ue(0);
            w.ue(0);
            w.u(1, 0);
            w.u(1, 0);
        }
        w.ue(0); // log2_max_frame_num_minus4
        w.ue(0); // pic_order_cnt_type
        w.ue(2); // log2_max_pic_order_cnt_lsb_minus4
        w.ue(1);
        w.u(1, 0);
        w.ue(width_mbs - 1);
        w.ue(height_mbs - 1);
        w.u(1, 1);
        w.u(1, 1);
        if crop > 0 {
            w.u(1, 1);
            w.ue(0);
            w.ue(0);
            w.ue(0);
            w.ue(crop);
        } else {
            w.u(1, 0);
        }
        w.u(1, u64::from(timing)); // vui_parameters_present_flag
        if timing {
            w.u(4, 0); // aspect_ratio, overscan, video_signal_type, chroma_loc
            w.u(1, 1); // timing_info_present_flag
            w.u(32, 1); // num_units_in_tick
            w.u(32, 50); // time_scale
            w.u(1, 1); // fixed_frame_rate_flag
            w.u(5, 0); // HRD NAL et VCL, pic_struct, bitstream_restriction
        }
        nal(0x67, w)
    }

    /// PPS 0 sans `deblocking_filter_control_present_flag` : les tranches qui le citent n'ont
    /// pas de `disable_deblocking_filter_idc` (celui de [`pps`] l'a).
    pub fn pps_no_deblocking() -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(0);
        w.ue(0);
        w.u(1, 0);
        w.u(1, 0);
        w.ue(0);
        w.ue(0);
        w.ue(0);
        w.u(1, 0);
        w.u(2, 0);
        w.se(0);
        w.se(0);
        w.se(0);
        w.u(1, 0);
        w.u(1, 0);
        w.u(1, 0);
        nal(0x68, w)
    }

    /// PPS 0 ; `scaling` : `transform_8x8_mode_flag` et `pic_scaling_matrix_present_flag` à 1,
    /// avec ce nombre de `pic_scaling_list_present_flag` à 0.
    pub fn pps(scaling: Option<u32>) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(0);
        w.ue(0);
        w.u(1, 0);
        w.u(1, 0);
        w.ue(0);
        w.ue(0);
        w.ue(0);
        w.u(1, 0);
        w.u(2, 0);
        w.se(0);
        w.se(0);
        w.se(0);
        w.u(1, 1);
        w.u(1, 0);
        w.u(1, 0);
        if let Some(lists) = scaling {
            w.u(1, 1);
            w.u(1, 1);
            w.u(lists, 0);
            w.se(0);
        }
        nal(0x68, w)
    }

    /// Tranche : IDR de type I (`frame` 0), sinon P de référence.
    pub fn slice(idr: bool, frame: u64, first_mb: u32) -> Vec<u8> {
        slice_pps(idr, frame, first_mb, 0)
    }

    /// [`slice`] qui cite le PPS `pps`.
    pub fn slice_pps(idr: bool, frame: u64, first_mb: u32, pps: u32) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(first_mb);
        w.ue(if idr { 7 } else { 5 });
        w.ue(pps);
        w.u(4, frame % 16);
        if idr {
            w.ue(0);
        }
        w.u(6, (2 * frame) % 64);
        if !idr {
            w.u(1, 0);
            w.u(1, 0);
        }
        w.u(1, 0);
        if idr {
            w.u(1, 0);
        }
        w.se(0);
        w.ue(1);
        w.u(16, 0xA5A5);
        nal(if idr { 0x65 } else { 0x41 }, w)
    }

    /// SPS `id` Main minimal de `width_mbs` × 8 macroblocs, lu par [`slice_pps`].
    pub fn sps_id(id: u32, width_mbs: u32) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.u(24, 0x4D_00_28); // Main, niveau 4
        w.ue(id);
        w.ue(0); // log2_max_frame_num_minus4
        w.ue(0); // pic_order_cnt_type
        w.ue(2); // log2_max_pic_order_cnt_lsb_minus4
        w.ue(1);
        w.u(1, 0);
        w.ue(width_mbs - 1);
        w.ue(7);
        w.u(2, 0b11); // frame_mbs_only_flag, direct_8x8_inference_flag
        w.u(2, 0); // rognage, VUI
        nal(0x67, w)
    }

    /// PPS `id` du SPS `sps`, de QP initial 26 + `qp`.
    pub fn pps_id(id: u32, sps: u32, qp: i32) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(id);
        w.ue(sps);
        w.u(2, 0);
        w.ue(0);
        w.ue(0);
        w.ue(0);
        w.u(3, 0);
        w.se(qp);
        w.se(0);
        w.se(0);
        w.u(3, 0b100); // deblocking_filter_control_present_flag
        nal(0x68, w)
    }

    /// SPS 0 entrelacé (PAFF : `frame_mbs_only_flag` = 0, sans MBAFF), Main, 20 × 8 unités
    /// de carte, POC de type 0 sur 6 bits.
    pub fn sps_paff() -> Vec<u8> {
        sps_paff_sized(20, 8)
    }

    /// [`sps_paff`] de `width_mbs` × `height_map_units`.
    pub fn sps_paff_sized(width_mbs: u32, height_map_units: u32) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.u(8, 77);
        w.u(8, 0);
        w.u(8, 40);
        w.ue(0);
        w.ue(0); // log2_max_frame_num_minus4
        w.ue(0); // pic_order_cnt_type
        w.ue(2); // log2_max_pic_order_cnt_lsb_minus4
        w.ue(1);
        w.u(1, 0);
        w.ue(width_mbs - 1);
        w.ue(height_map_units - 1);
        w.u(1, 0); // frame_mbs_only_flag
        w.u(1, 0); // mb_adaptive_frame_field_flag
        w.u(1, 1);
        w.u(1, 0);
        w.u(1, 0);
        nal(0x67, w)
    }

    /// Tranche d'un champ : IDR de type I, sinon P de référence ; `frame_num`, parité, lsb.
    pub fn field_slice(idr: bool, first_mb: u32, frame: u64, bottom: bool, lsb: u64) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(first_mb);
        w.ue(if idr { 7 } else { 5 });
        w.ue(0);
        w.u(4, frame % 16);
        w.u(1, 1); // field_pic_flag
        w.u(1, u64::from(bottom));
        if idr {
            w.ue(0);
        }
        w.u(6, lsb % 64);
        if !idr {
            w.u(1, 0);
            w.u(1, 0);
        }
        w.u(1, 0);
        if idr {
            w.u(1, 0);
        }
        w.se(0);
        w.ue(1);
        w.u(16, 0xA5A5);
        nal(if idr { 0x65 } else { 0x41 }, w)
    }

    /// Tranche P de référence d'une image entière (`field_pic_flag` = 0) sous [`sps_paff`].
    pub fn frame_slice_paff(frame: u64, lsb: u64) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(0);
        w.ue(5);
        w.ue(0);
        w.u(4, frame % 16);
        w.u(1, 0); // field_pic_flag
        w.u(6, lsb % 64);
        w.u(1, 0);
        w.u(1, 0);
        w.u(1, 0);
        w.se(0);
        w.ue(1);
        w.u(16, 0xA5A5);
        nal(0x41, w)
    }

    /// Unités précédées d'un code de début de 4 octets.
    pub fn es(units: &[Vec<u8>]) -> Vec<u8> {
        let mut v = Vec::new();
        for u in units {
            v.extend_from_slice(&[0, 0, 0, 1]);
            v.extend_from_slice(u);
        }
        v
    }

    /// `n` images ; `head(i)` : jeux placés devant l'image `i`, qui est une IDR s'il y en a.
    pub fn stream(n: u64, head: impl Fn(u64) -> Vec<Vec<u8>>) -> Vec<u8> {
        let mut units = Vec::new();
        let mut idr = 0;
        for i in 0..n {
            let sets = head(i);
            let is_idr = !sets.is_empty();
            if is_idr {
                idr = i;
            }
            units.extend(sets);
            units.push(slice(is_idr, i - idr, 0));
        }
        es(&units)
    }
}

fn write_temp(dir: &tempfile::TempDir, name: &str, data: &[u8]) -> std::path::PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, data).unwrap();
    path
}

fn active(f: &FrameSyntax, kind: ParamKind) -> &ma_es::ActiveParam {
    f.syntax
        .active
        .iter()
        .find(|a| a.kind == kind)
        .unwrap_or_else(|| panic!("{kind:?} absent"))
}

#[test]
fn redefined_sps_shows_the_set_in_force_at_each_image() {
    // 1280 × 720, puis 640 × 360 (23 lignes de macroblocs, 8 lignes rognées) à l'IDR 10 ; le
    // PPS n'est pas renvoyé.
    let data = avc::stream(20, |i| match i {
        0 => vec![avc::sps(77, 1, 80, 45, 0), avc::pps(None)],
        10 => vec![avc::sps(77, 1, 40, 23, 4)],
        _ => vec![],
    });
    let dir = tempfile::tempdir().unwrap();
    let (_f, syn) = es_file(&write_temp(&dir, "redef.h264", &data), Codec::H264);
    let width = |n: u32| {
        let f = frame(&syn, n);
        assert!(f.syntax.interpretable);
        let sps = active(&f, ParamKind::Sps);
        let w = value(&sps.trees[0], "pic_width_in_mbs_minus1").unwrap();
        (w, sps.decode_idx, active(&f, ParamKind::Pps).serial)
    };
    let (w9, at9, pps9) = width(9);
    assert_eq!((w9, at9), (79, 0));
    let (w10, at10, _) = width(10);
    assert_eq!((w10, at10), (39, 10));
    let (w15, at15, pps15) = width(15);
    assert_eq!((w15, at15), (39, 10));
    let (w3, at3, pps3) = width(3);
    assert_eq!((w3, at3), (79, 0));
    assert_eq!(pps15, pps9);
    assert_eq!(pps15, pps3);
}

#[test]
fn pps_tree_is_read_under_the_sps_of_its_reception() {
    // PPS à transform_8x8_mode_flag reçu sous un SPS 4:2:0 (6 + 2 listes), SPS redéfini en
    // 4:4:4 (6 + 6 listes) à l'IDR 5.
    let data = avc::stream(8, |i| match i {
        0 => vec![avc::sps(100, 1, 20, 15, 0), avc::pps(Some(8))],
        5 => vec![avc::sps(244, 3, 20, 15, 0)],
        _ => vec![],
    });
    let dir = tempfile::tempdir().unwrap();
    let (_f, syn) = es_file(&write_temp(&dir, "t8.h264", &data), Codec::H264);
    for n in [2, 6] {
        let f = frame(&syn, n);
        let pps = active(&f, ParamKind::Pps);
        assert_eq!(
            count(&pps.trees[0], "pic_scaling_list_present_flag"),
            8,
            "image {n}"
        );
        assert_eq!(pps.trees[0].end, End::Complete);
        assert!(pps.trees[0].faults.is_empty(), "{:?}", pps.trees[0].faults);
        let chroma = value(&active(&f, ParamKind::Sps).trees[0], "chroma_format_idc");
        assert_eq!(chroma, Some(if n < 5 { 1 } else { 3 }));
    }
}

#[test]
fn sets_without_core_are_not_interpretable() {
    // SPS coupé avant `log2_max_frame_num_minus4` (pas `core_ok`) : présent, mais la 1re tranche
    // s'arrête à `pic_parameter_set_id` (étape `Start`).
    let mut sps = avc::sps(77, 1, 20, 15, 0);
    sps.truncate(5);
    let mut units = vec![sps, avc::pps(None), avc::slice(true, 0, 0)];
    units.extend((1..4).map(|i| avc::slice(false, i, 0)));
    let dir = tempfile::tempdir().unwrap();
    let (_f, syn) = es_file(
        &write_temp(&dir, "core.h264", &avc::es(&units)),
        Codec::H264,
    );
    let f = frame(&syn, 0);
    assert!(!f.syntax.interpretable);
    let kinds: Vec<_> = f.syntax.active.iter().map(|a| a.kind).collect();
    assert_eq!(kinds, [ParamKind::Sps, ParamKind::Pps]);
    let t = &first_slice(Codec::H264, &f.syntax.units).tree;
    assert_eq!(value(t, "pic_parameter_set_id"), Some(0));
    assert_eq!(count(t, "frame_num"), 0);
    let ids: Vec<_> = t.faults.iter().map(|f| f.rule.def.id).collect();
    assert_eq!(ids, ["syn-not-interpretable"]);
}

#[test]
fn frame_without_parameter_sets_is_not_interpretable() {
    // Flux pris en cours de route : tranches P sans SPS ni PPS.
    let units: Vec<_> = (1..6).map(|i| avc::slice(false, i, 0)).collect();
    let dir = tempfile::tempdir().unwrap();
    let (_f, syn) = es_file(&write_temp(&dir, "cut.h264", &avc::es(&units)), Codec::H264);
    let f = frame(&syn, 0);
    assert!(!f.damaged);
    assert!(!f.syntax.interpretable);
    assert_eq!(f.syntax.active, []);
    assert_eq!(f.syntax.units.len(), 1);
    let t = &first_slice(Codec::H264, &f.syntax.units).tree;
    // Étape `Start` : lue jusqu'à pic_parameter_set_id, le reste opaque.
    assert_eq!(value(t, "pic_parameter_set_id"), Some(0));
    assert_eq!(count(t, "frame_num"), 0);
    assert_eq!(count(t, "rbsp_data"), 1);
    assert_eq!(t.leaf_bits(), 8 * u64::from(t.stream_len));
    let ids: Vec<_> = t.faults.iter().map(|f| f.rule.def.id).collect();
    assert_eq!(ids, ["syn-h264-slice-pps-missing"]);
}

#[ma_trace::covers("SYN.ROBUST.01")]
#[test]
fn truncated_nal_gives_a_partial_tree() {
    // Image 0 : SPS, PPS, tranche entière, puis 2e tranche coupée dans `slice_type`.
    let mut cut = avc::slice(true, 0, 1);
    cut.truncate(2);
    let mut units = vec![
        avc::sps(77, 1, 20, 15, 0),
        avc::pps(None),
        avc::slice(true, 0, 0),
        cut,
    ];
    units.extend((1..4).map(|i| avc::slice(false, i, 0)));
    let dir = tempfile::tempdir().unwrap();
    let (_f, syn) = es_file(
        &write_temp(&dir, "trunc.h264", &avc::es(&units)),
        Codec::H264,
    );
    let f = frame(&syn, 0);
    assert!(f.syntax.interpretable);
    let (last, others) = f.syntax.units.split_last().unwrap();
    assert_eq!(others.len(), 3);
    for u in others {
        assert_eq!(u.tree.end, End::Complete, "NAL {}", u.unit_type);
        assert!(u.tree.faults.is_empty(), "NAL {}", u.unit_type);
    }
    assert_eq!(last.unit_type, 5);
    assert_eq!(last.tree.end, End::Truncated);
    let ids: Vec<_> = last.tree.faults.iter().map(|f| f.rule.def.id).collect();
    assert_eq!(ids, ["syn-unit-truncated"]);
    assert_eq!(value(&last.tree, "first_mb_in_slice"), Some(1));
    assert_eq!(value(&last.tree, "nal_unit_type"), Some(5));
}

#[test]
fn ts_and_es_give_the_same_trees() {
    let (_ts, ts) = opened("h264_720p_closed");
    let (_es, es) = opened("es_h264");
    for n in 0..20 {
        let (a, b) = (frame(&ts, n), frame(&es, n));
        assert_eq!(a.au, b.au, "image {n}");
        let units = |f: &FrameSyntax| {
            f.syntax
                .units
                .iter()
                .map(|u| (u.offset, u.unit_type, u.tree.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(units(&a), units(&b), "image {n}");
        let active = |f: &FrameSyntax| {
            f.syntax
                .active
                .iter()
                .map(|p| (p.kind, p.id, p.decode_idx, p.trees.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(active(&a), active(&b), "image {n}");
        assert_eq!(a.syntax.active.len(), 2);
    }
}

#[test]
fn mpeg2_left_tree_has_sequence_and_last_gop() {
    let (_media, syn) = opened("es_mpeg2");
    let f = frame(&syn, 20);
    assert!(f.syntax.interpretable);
    let kinds: Vec<_> = f.syntax.active.iter().map(|a| a.kind).collect();
    assert_eq!(kinds, [ParamKind::Mpeg2Sequence, ParamKind::Mpeg2Gop]);
    // Bloc de séquence attendu : celui du flux (en-tête et extensions qui le suivent).
    let es = std::fs::read(corpus_file("es_mpeg2")).unwrap();
    let all = annexb_units(&es, false);
    let block: Vec<_> = all
        .iter()
        .skip_while(|(_, u)| u[0] != 0xB3)
        .enumerate()
        .take_while(|(i, (_, u))| *i == 0 || u[0] == 0xB5)
        .map(|(_, (_, u))| match (u[0], u[1] >> 4) {
            (0xB3, _) => "sequence_header",
            (_, 1) => "sequence_extension",
            (_, 2) => "sequence_display_extension",
            (_, id) => panic!("extension {id} dans le bloc de séquence"),
        })
        .collect();
    let seq = &f.syntax.active[0];
    let roots: Vec<_> = seq.trees.iter().map(|t| t.nodes[0].name).collect();
    assert_eq!(roots, block);
    assert_eq!(&roots[..2], ["sequence_header", "sequence_extension"]);
    let gop = &f.syntax.active[1];
    assert_eq!(gop.decode_idx, 13);
    assert_eq!(gop.trees.len(), 1);
    assert_eq!(gop.trees[0].nodes[0].name, "group_of_pictures_header");
    for t in seq.trees.iter().chain(&gop.trees) {
        assert_eq!(t.end, End::Complete);
        assert_eq!(t.leaf_bits(), 8 * u64::from(t.stream_len));
    }
}

#[test]
fn unknown_frame_is_an_error() {
    let data = avc::stream(3, |i| {
        if i == 0 {
            vec![avc::sps(77, 1, 20, 15, 0), avc::pps(None)]
        } else {
            vec![]
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let (f, syn) = es_file(&write_temp(&dir, "small.h264", &data), Codec::H264);
    assert_eq!(f.source().len(), 3);
    assert!(syn.frame(2, &|| false).is_ok());
    assert!(matches!(
        syn.frame(3, &|| false),
        Err(SyntaxError::UnknownFrame)
    ));
    assert!(matches!(
        syn.frame(u32::MAX, &|| false),
        Err(SyntaxError::UnknownFrame)
    ));
    assert_eq!(ES_TRACK, 0);
}

/// ES brut `path` en cours d'indexation, sur une base dont l'écrivain est retenu dès sa
/// création : rien n'est validé avant que la retenue rendue soit lâchée.
fn es_file_held(path: &Path, codec: Codec) -> (EsFile, SyntaxAccess, WriterHold) {
    let store = Arc::new(Workspace::temporary().unwrap())
        .create_store(StoreOptions::default())
        .unwrap();
    let hold = store.hold_writer().unwrap();
    let f = EsFile::start(
        ma_io::Source::File(FileSource::open(path).unwrap()),
        codec,
        store,
    );
    let syn = f.syntax();
    (f, syn, hold)
}

#[test]
fn uncommitted_entry_is_not_answered() {
    // D10 : les lignes `param_sets` de l'entrée la plus récente peuvent manquer tant que
    // l'écrivain ne les a pas validées ; aucune réponse n'est donnée sur elles. Écrivain retenu
    // (aucune validation) : déterministe, sans délai de validation.
    let data = avc::stream(30, |i| {
        if i % 10 == 0 {
            vec![avc::sps(77, 1, 20, 15, 0), avc::pps(None)]
        } else {
            vec![]
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let path = write_temp(&dir, "late.h264", &data);
    // Écrivain retenu : l'indexation de ces 30 entrées envoie quelques lots (détail, jeux,
    // unités, par publication), moins que `WRITE_QUEUE` : la file n'est jamais pleine (vérifié
    // après le relâchement). Pleine, elle bloquerait l'indexeur et l'attente de la publication
    // échouerait (jamais un passage à tort).
    let (mut f, syn, hold) = es_file_held(&path, Codec::H264);
    let t0 = Instant::now();
    while f.index().published() < 30 {
        assert!(t0.elapsed() < WAIT, "publication");
        std::thread::sleep(Duration::from_millis(1));
    }
    let last = 29;
    assert_eq!(
        f.store().committed_frames(ES_TRACK),
        0,
        "validée malgré la retenue"
    );
    let never = || false;
    for i in [0, last] {
        assert!(matches!(
            syn.frame(i, &never),
            Err(SyntaxError::NotCommitted)
        ));
        assert!(matches!(
            syn.data(i, &never),
            Err(SyntaxError::NotCommitted)
        ));
        assert!(matches!(syn.seq_size(i), Err(SyntaxError::NotCommitted)));
    }
    drop(hold);
    f.store().flush().unwrap();
    let queued = f.store().writer_stats().max_queue;
    assert!(queued < ma_store::WRITE_QUEUE, "{queued} lots en file");
    assert!(syn.frame(last, &never).unwrap().syntax.interpretable);
    assert_eq!(syn.data(last, &never).unwrap().poc, Some(2 * 9));
    assert_eq!(syn.seq_size(last).unwrap(), Some((320, 240)));
    f.join().unwrap();
}

#[test]
fn poc_walk_is_cancellable() {
    // Report de M4 : `data` n'était pas annulable (jusqu'à 4 096 entrées lues). L'image 4 000
    // demande, sans parcours gardé, un parcours de 4 001 entrées depuis l'IDR 0 : le compte des
    // AU lues dit si le parcours a lieu (sans minutage).
    let dir = tempfile::tempdir().unwrap();
    let (_f, syn) = long_gop(&dir, 6_000);
    // Annulé pendant la recherche du point de reprise (2e appel ; le 1er suit la lecture des
    // jeux de l'entrée), avant toute lecture du parcours : seule l'AU demandée est lue.
    let calls = std::cell::Cell::new(0u32);
    let after_sets = || {
        calls.set(calls.get() + 1);
        calls.get() > 1
    };
    let before = syn.au_reads();
    assert!(matches!(
        syn.data(4_000, &after_sets),
        Err(SyntaxError::Cancelled)
    ));
    assert_eq!(
        syn.au_reads() - before,
        1,
        "parcours lu malgré l'annulation"
    );
    // À plus de `MAX_POC_WALK` images du point de reprise : aucun parcours.
    assert_eq!(syn.data(5_000, &|| false).unwrap().poc, None);
    // Annulé en cours de parcours : le parcours gardé reste celui d'avant l'appel.
    assert_eq!(data(&syn, 100).poc, Some(200));
    // Balayage des points de reprise de 4 000 entrées (4 000 appels), puis annulation dans la
    // lecture des entrées, une cinquantaine plus loin.
    calls.set(0);
    let late = || {
        calls.set(calls.get() + 1);
        calls.get() > 4_050
    };
    assert!(matches!(
        syn.data(4_000, &late),
        Err(SyntaxError::Cancelled)
    ));
    assert!(
        calls.get() > 4_000,
        "annulé dans la lecture : {}",
        calls.get()
    );
    let before = syn.au_reads();
    assert_eq!(data(&syn, 101).poc, Some(202));
    assert_eq!(
        syn.au_reads() - before,
        1,
        "parcours d'avant l'appel repris"
    );
    // Sans annulation, la même demande parcourt bien les entrées 102 à 4 000.
    let before = syn.au_reads();
    assert_eq!(data(&syn, 4_000).poc, Some(2 * 4_000));
    assert_eq!(syn.au_reads() - before, 3_899);
}

#[test]
fn seq_size_follows_a_resolution_change() {
    // 1920 × 1080 (68 lignes de macroblocs, 8 lignes rognées), puis 1280 × 720 à l'IDR 10.
    let data = avc::stream(20, |i| match i {
        0 => vec![avc::sps(77, 1, 120, 68, 4), avc::pps(None)],
        10 => vec![avc::sps(77, 1, 80, 45, 0)],
        _ => vec![],
    });
    let dir = tempfile::tempdir().unwrap();
    let (_f, syn) = es_file(&write_temp(&dir, "sizes.h264", &data), Codec::H264);
    for n in [0, 5, 9] {
        assert_eq!(syn.seq_size(n).unwrap(), Some((1920, 1080)), "image {n}");
    }
    for n in [10, 15, 19] {
        assert_eq!(syn.seq_size(n).unwrap(), Some((1280, 720)), "image {n}");
    }
    assert_eq!(syn.seq_size(3).unwrap(), Some((1920, 1080)), "en arrière");
    assert!(matches!(syn.seq_size(20), Err(SyntaxError::UnknownFrame)));
}

// ------------------------------------------------------------ Données de séquence et d'image

fn data(syn: &SyntaxAccess, n: u32) -> FrameData {
    syn.data(n, &|| false)
        .unwrap_or_else(|e| panic!("image {n} : {e:?}"))
}

fn level(major: i64, minor: i64) -> Interp {
    Interp::Msg(Label {
        id: "syn-level",
        args: [major, minor, 0, 0],
    })
}

fn ratio(r: Option<Ratio>) -> Option<(u32, u32)> {
    r.map(|r| (r.num, r.den))
}

#[test]
fn poc_order_equals_presentation_order_on_corpus() {
    // F13 : sources horodatées (TS) seulement ; un ES brut a `pres_idx = decode_idx`.
    let names: Vec<String> = ma_testkit::all()
        .iter()
        .filter(|e| !e.big && Path::new(&e.file).extension().is_some_and(|x| x == "ts"))
        .filter(|e| matches!(e.codec.as_str(), "h264" | "hevc"))
        // Fautifs par construction (M8e) : PTS échangés, POC en double.
        .filter(|e| !e.has("pts_disorder") && !e.has("poc_disorder"))
        .map(|e| e.name.clone())
        .collect();
    assert!(names.contains(&"hevc_720p_open_gop".to_owned()));
    let mut checked = 0;
    for name in &names {
        let (media, syn) = opened(name);
        let src = media.source(media.videos()[0].id).unwrap();
        assert_eq!(src.pts_order(), PtsOrder::Presentation, "{name}");
        let n = src.len();
        let entries: Vec<_> = (0..n).map(|i| src.entry(i).unwrap()).collect();
        let mut starts: Vec<u32> = (0..n)
            .filter(|&i| entries[i as usize].rap != RapKind::None)
            .collect();
        if starts.first() != Some(&0) {
            starts.insert(0, 0);
        }
        starts.push(n);
        for w in starts.windows(2) {
            let (a, b) = (w[0], w[1]);
            let pocs: Vec<Option<i32>> = (a..b).map(|i| data(&syn, i).poc).collect();
            if pocs.iter().any(Option::is_none) {
                // Seul un début de flux pris en cours de route (avant le 1er point de reprise)
                // peut être non interprétable.
                assert!(
                    a == 0 && entries[0].rap == RapKind::None,
                    "{name} : POC absent dans [{a}, {b})"
                );
                continue;
            }
            let mut by_poc: Vec<u32> = (a..b).collect();
            by_poc.sort_by_key(|&i| (pocs[(i - a) as usize], i));
            let mut by_pres: Vec<u32> = (a..b).collect();
            by_pres.sort_by_key(|&i| entries[i as usize].pres_idx);
            assert_eq!(by_poc, by_pres, "{name}, séquence [{a}, {b})");
            checked += 1;
        }
    }
    assert!(checked > 100, "{checked} séquences");
}

/// Niveau au sens de `ffprobe`.
fn ffprobe_level(seq: &SeqInfo) -> Option<i64> {
    match (seq.codec, seq.level?) {
        (Codec::H264, Interp::Msg(l)) => Some(l.args[0] * 10 + l.args[1]),
        (Codec::H264, Interp::Name("1b")) => Some(9),
        (Codec::Hevc, Interp::Msg(l)) => Some(l.args[0] * 30 + l.args[1] * 3),
        (Codec::Mpeg2, Interp::Name(n)) => Some(match n {
            "High" => 4,
            "High 1440" => 6,
            "Main" => 8,
            "Low" => 10,
            _ => return None,
        }),
        _ => None,
    }
}

/// Format de pixel au sens de `ffprobe`.
fn pix_fmt(seq: &SeqInfo) -> String {
    let base = match seq.chroma {
        Chroma::Monochrome => "gray",
        Chroma::C420 => "yuv420p",
        Chroma::C422 => "yuv422p",
        Chroma::C444 => "yuv444p",
    };
    match seq.bit_depth_luma {
        8 => base.to_owned(),
        d => format!("{base}{d}le"),
    }
}

/// `seq` égale `ffprobe` sur `path` ; nombre d'images et durée de `stats` aussi.
fn check_against_ffprobe(path: &Path, syn: &SyntaxAccess, seq: &SeqInfo) {
    let name = path.display();
    let p = ffprobe_video_stream(path);
    assert_eq!((seq.width, seq.height), (p.width, p.height), "{name}");
    assert_eq!(ratio(seq.sar), p.sar, "{name}");
    assert_eq!(ratio(seq.dar), p.dar, "{name}");
    assert_eq!(ratio(seq.frame_rate), p.frame_rate, "{name}");
    let Interp::Name(profile) = seq.profile else {
        panic!("{name} : profil {:?}", seq.profile)
    };
    assert_eq!(Some(profile.to_owned()), p.profile, "{name}");
    assert_eq!(ffprobe_level(seq), p.level, "{name}");
    assert_eq!(pix_fmt(seq), p.pix_fmt, "{name}");
    // F26 : l'ordre des champs n'est pas dans SeqInfo ; seul le balayage est comparé (FFmpeg
    // ne tire pas l'ordre des champs du profil HEVC : « unknown » n'est pas comparé).
    match p.field_order.as_str() {
        "progressive" => assert_eq!(seq.scan, Scan::Progressive, "{name}"),
        "tt" | "bb" | "tb" | "bt" => assert_eq!(seq.scan, Scan::Interlaced, "{name}"),
        _ => {}
    }
    let stats = syn.stats().unwrap();
    assert_eq!(u64::from(stats.frames), p.packets, "{name}");
    let seconds = p.duration.expect("durée ffprobe");
    #[allow(clippy::cast_possible_truncation)]
    let ticks = (seconds * 90_000.0).round() as i64;
    assert_eq!(stats.duration, Some(ticks), "{name}");
    assert!(stats.mean_bps.is_some_and(|b| b > 0), "{name}");
}

#[test]
fn stats_is_constant_time() {
    // Report de M4 : le 1er appel lisait la taille de chaque entrée (390 à 460 ms sur
    // `mpts_long`). Le total est tenu par l'index : seule la fréquence d'images est sondée (au
    // plus 16 entrées, une fois).
    const N: u32 = 200_000;
    let dir = tempfile::tempdir().unwrap();
    let data = avc::stream(u64::from(N), |i| {
        if i % 50 == 0 {
            vec![avc::sps_25hz(), avc::pps(None)]
        } else {
            vec![]
        }
    });
    let (f, syn) = es_file(&write_temp(&dir, "stats.h264", &data), Codec::H264);
    let store = f.store();
    let (reads, lanes) = (syn.au_reads(), lane_reads(store));
    let first = syn.stats().unwrap();
    assert_eq!(first.frames, N);
    assert!(syn.au_reads() - reads <= 16, "sonde de la fréquence seule");
    for (after, before) in lane_reads(store).iter().zip(lanes) {
        assert!(
            after - before <= 2 * 16,
            "{after} − {before} lectures de lignes"
        );
    }
    let (reads, lanes) = (syn.au_reads(), lane_reads(store));
    assert_eq!(syn.stats().unwrap(), first);
    assert_eq!(syn.au_reads(), reads, "aucune entrée lue");
    assert_eq!(lane_reads(store), lanes, "aucune ligne lue");
    // Débit moyen : celui de la somme des tailles des entrées.
    let src = f.source();
    let bytes: u64 = (0..N)
        .map(|i| u64::from(src.au_info(i).unwrap().unwrap().size))
        .sum();
    let d = first.duration.expect("durée");
    assert_eq!(d, i64::from(N) * 3_600);
    let want = u128::from(bytes) * 8 * 90_000 / u128::from(d.unsigned_abs());
    assert_eq!(first.mean_bps.map(u128::from), Some(want));
}

#[test]
fn stats_without_frame_rate_stop_probing() {
    // Revue de la Tâche 5 : une séquence sans fréquence d'images (SPS sans VUI) fixe « pas de
    // fréquence » ; les appels suivants ne lisent plus rien.
    let data = avc::stream(40, |i| {
        if i % 10 == 0 {
            vec![avc::sps(77, 1, 20, 15, 0), avc::pps(None)]
        } else {
            vec![]
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let (_f, syn) = es_file(&write_temp(&dir, "norate.h264", &data), Codec::H264);
    let first = syn.stats().unwrap();
    assert_eq!(
        (first.frames, first.duration, first.mean_bps),
        (40, None, None)
    );
    let reads = syn.au_reads();
    assert_eq!(syn.stats().unwrap(), first);
    assert_eq!(syn.au_reads(), reads, "« pas de fréquence » gardé");
}

#[test]
fn concurrent_stats_during_indexing_stay_consistent() {
    // Revue finale de M4 (mineur) : `frames` était lu hors du verrou du cache. Deux appels
    // pendant l'indexation : celui qui avait lu le nombre d'entrées avant une publication, servi
    // après un appel qui avait sommé les entrées publiées, rendait leurs octets avec l'ancien
    // `frames` (débit moyen trop haut ; vu à chaque exécution avant le correctif, 53
    // publications de 4 096 entrées et 8 fils).
    const N: u32 = 200_000;
    let dir = tempfile::tempdir().unwrap();
    let data = avc::stream(u64::from(N), |i| {
        if i % 50 == 0 {
            vec![avc::sps_25hz(), avc::pps(None)]
        } else {
            vec![]
        }
    });
    let path = write_temp(&dir, "stats.h264", &data);
    let mut f = EsFile::start(
        ma_io::Source::File(FileSource::open(&path).unwrap()),
        Codec::H264,
        store(),
    );
    let syn = Arc::new(f.syntax());
    let seen: Vec<ma_open::SeqStats> = std::thread::scope(|s| {
        let calls: Vec<_> = (0..8)
            .map(|_| {
                let syn = Arc::clone(&syn);
                s.spawn(move || {
                    // Jusqu'à la dernière image publiée ; un résultat gardé quand il change.
                    let mut v: Vec<ma_open::SeqStats> = Vec::new();
                    let t0 = Instant::now();
                    while v.last().is_none_or(|st| st.frames < N) {
                        // Garde contre un blocage (indexation qui n'aboutit pas), pas une
                        // mesure : environ 2,5 s en debug, 10 min laissent toute la marge sous
                        // charge.
                        assert!(t0.elapsed() < Duration::from_mins(10), "indexation bloquée");
                        let st = syn.stats().unwrap();
                        if v.last() != Some(&st) {
                            v.push(st);
                        }
                    }
                    v
                })
            })
            .collect();
        calls.into_iter().flat_map(|c| c.join().unwrap()).collect()
    });
    f.join().unwrap();
    // Octets des `n` premières entrées.
    let src = f.source();
    let mut prefix = vec![0u64];
    for i in 0..src.len() {
        let size = src.au_info(i).unwrap().unwrap().size;
        prefix.push(prefix.last().unwrap() + u64::from(size));
    }
    let mut checked = 0;
    for st in seen.iter().filter(|st| st.frames > 0) {
        // ES brut : durée de `frames` images à 25 Hz, une fois la fréquence lue sur une entrée
        // validée (D10) ; avant, ni durée ni débit.
        let Some(d) = st.duration else {
            assert_eq!(st.mean_bps, None);
            continue;
        };
        assert_eq!(d, i64::from(st.frames) * 3_600);
        let want =
            u128::from(prefix[st.frames as usize]) * 8 * 90_000 / u128::from(d.unsigned_abs());
        assert_eq!(
            st.mean_bps.map(u128::from),
            Some(want),
            "{} images : octets d'autres entrées",
            st.frames
        );
        checked += 1;
    }
    assert!(checked > 1, "{checked} résultats");
}

#[ma_trace::covers("DATA.SEQ.01")]
#[test]
fn sequence_data_of_the_reference_ts() {
    let Some(path) = corpus_file_if_present("uhd_big") else {
        eprintln!("uhd_big absent : test non exécuté (cargo xtask corpus gen --big)");
        return;
    };
    let (_media, syn) = opened_path(&path, Duration::from_mins(15));
    let seq = data(&syn, 0).seq.expect("séquence");
    assert_eq!(seq.codec, Codec::Hevc);
    assert_eq!(seq.profile, Interp::Name("Main 10"));
    assert_eq!(seq.level, Some(level(5, 1)));
    assert_eq!(seq.tier, Some(Interp::Name("Main")));
    assert_eq!((seq.width, seq.height), (3840, 2160));
    assert_eq!(seq.frame_rate, Some(Ratio { num: 50, den: 1 }));
    assert_eq!(seq.scan, Scan::Progressive);
    assert_eq!(seq.sar, Some(Ratio { num: 1, den: 1 }));
    assert_eq!(seq.dar, Some(Ratio { num: 16, den: 9 }));
    assert_eq!(seq.chroma, Chroma::C420);
    assert_eq!((seq.bit_depth_luma, seq.bit_depth_chroma), (10, 10));
    // Le critère d'acceptation cite des CTB de 64 × 64 ; le `uhd_big` du corpus est codé en
    // CTB de 32 × 32 (`log2_min_luma_coding_block_size_minus3` = 1,
    // `log2_diff_max_min_luma_coding_block_size` = 1 chez `trace_headers`).
    assert_eq!(seq.ctb_size, Some(32));
    check_against_ffprobe(&path, &syn, &seq);
}

#[ma_trace::covers("DATA.SEQ.01")]
#[test]
fn sequence_data_match_ffprobe() {
    for name in [
        "h264_720p_closed",
        "h264_1080p_crop_top",
        "h264_1080i_mbaff",
        "hevc_720p_main10",
        "mpeg2_576i_closed",
    ] {
        let (_media, syn) = opened(name);
        let seq = data(&syn, 0)
            .seq
            .unwrap_or_else(|| panic!("{name} : séquence"));
        check_against_ffprobe(&corpus_file(name), &syn, &seq);
        if seq.codec == Codec::Hevc {
            assert!(seq.tier.is_some() && seq.ctb_size.is_some(), "{name}");
        } else {
            assert_eq!((seq.tier, seq.ctb_size), (None, None), "{name}");
        }
    }
    let (_media, syn) = opened("h264_1080p_crop_top");
    let seq = data(&syn, 0).seq.unwrap();
    assert_eq!((seq.coded_height, seq.height), (1088, 1080));
}

#[ma_trace::covers("DATA.PIC.01")]
#[test]
fn picture_data_of_a_frame() {
    for (name, codec) in [
        ("h264_720p_closed", Codec::H264),
        ("hevc_720p_open_gop", Codec::Hevc),
    ] {
        let (_media, syn) = opened(name);
        let ts = TsAuSource::open(&corpus_file(name)).unwrap();
        for n in 0..10 {
            let d = data(&syn, n);
            let info = ts.au_info(n).unwrap().unwrap();
            let entry = ts.entry(n).unwrap();
            assert_eq!(d.entry, entry, "{name}, image {n}");
            assert_eq!(d.size, info.size, "{name}, image {n}");
            assert_eq!(d.pic.picture, entry.picture, "{name}, image {n}");
            assert_eq!(
                d.pic.nal_unit_type,
                Some(info.nal_type),
                "{name}, image {n}"
            );
            assert!(d.pic.nal_unit_name.is_some(), "{name}, image {n}");
            let f = frame(&syn, n);
            let slices = f
                .syntax
                .units
                .iter()
                .filter(|u| ma_es::is_slice(codec, u.unit_type))
                .count();
            assert_eq!(d.pic.slices as usize, slices, "{name}, image {n}");
            let params: Vec<ParamKind> = [
                (ParamSet::VPS, ParamKind::Vps),
                (ParamSet::SPS, ParamKind::Sps),
                (ParamSet::PPS, ParamKind::Pps),
            ]
            .into_iter()
            .filter(|(p, _)| info.params.contains(*p))
            .map(|(_, k)| k)
            .collect();
            assert_eq!(d.pic.params, params, "{name}, image {n}");
            assert!(d.poc.is_some(), "{name}, image {n}");
            assert!(d.seq.is_some(), "{name}, image {n}");
            assert_eq!(d.pic.structure, PicStructure::Frame);
            assert_eq!(d.pic.tiles, (codec == Codec::Hevc).then_some(1));
            assert_eq!(d.pic.temporal_reference, None);
        }
    }
}

#[ma_trace::covers("DATA.PIC.01")]
#[test]
fn picture_data_change_with_the_frame() {
    let (media, syn) = opened("h264_720p_closed");
    let src = media.source(media.videos()[0].id).unwrap();
    let n = (0..src.len() - 1)
        .find(|&i| src.entry(i).unwrap().picture != src.entry(i + 1).unwrap().picture)
        .expect("deux images voisines de types différents");
    let (a, b) = (data(&syn, n), data(&syn, n + 1));
    assert_ne!(a.pic.picture, b.pic.picture);
    assert_eq!(a.pic.picture, src.entry(n).unwrap().picture);
    assert_eq!(b.pic.picture, src.entry(n + 1).unwrap().picture);
    assert_eq!((a.entry.decode_idx, b.entry.decode_idx), (n, n + 1));
    assert_ne!(a.poc, b.poc);
    assert_ne!(a.size, b.size);
    // Retour en arrière : les données de l'image demandée, pas celles de la dernière lue.
    assert_eq!(data(&syn, n), a);
}

/// MPEG-2 fabriqué : unités après un code de début de 3 octets.
mod m2v {
    use ma_bits::BitWriter;

    pub const SH: [u8; 9] = [0xB3, 0x2D, 0x02, 0x40, 0x13, 0xFF, 0xFF, 0xE0, 0x18];
    pub const SEQ_EXT: [u8; 7] = [0xB5, 0x14, 0x8A, 0x00, 0x01, 0x00, 0x00];
    pub const SLICE: [u8; 4] = [0x01, 0x2B, 0x7E, 0x7F];

    fn unit(code: u8, w: BitWriter) -> Vec<u8> {
        let mut v = vec![code];
        v.extend(w.finish());
        v
    }

    /// GOP fermé, code temporel 01:02:03:04.
    pub fn gop() -> Vec<u8> {
        let mut w = BitWriter::new();
        w.u(1, 0);
        w.u(5, 1);
        w.u(6, 2);
        w.u(1, 1);
        w.u(6, 3);
        w.u(6, 4);
        w.u(1, 1);
        w.u(1, 0);
        w.u(5, 0);
        unit(0xB8, w)
    }

    /// En-tête d'image : `temporal_reference`, `picture_coding_type`.
    pub fn picture(tr: u64, pct: u64) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.u(10, tr);
        w.u(3, pct);
        w.u(16, 0xFFFF);
        if pct >= 2 {
            w.u(4, 7);
        }
        if pct == 3 {
            w.u(4, 7);
        }
        w.u(1, 0);
        unit(0x00, w)
    }

    /// Extension de codage d'image : `picture_structure`, entrelacée.
    pub fn pce(structure: u64) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.u(4, 8);
        w.u(16, 0xFFFF);
        w.u(2, 0);
        w.u(2, structure);
        w.u(8, 0x80);
        w.u(1, 0); // progressive_frame
        w.u(1, 0);
        unit(0xB5, w)
    }

    pub fn es(units: &[Vec<u8>]) -> Vec<u8> {
        let mut v = Vec::new();
        for u in units {
            v.extend_from_slice(&[0, 0, 1]);
            v.extend_from_slice(u);
        }
        v
    }
}

#[test]
fn field_pair_entry_has_both_fields() {
    // H.264 PAFF : IDR (champ haut, 2 tranches, lsb 0 ; champ bas, lsb 1), puis une paire P
    // dont le 2d champ (bas, lsb 4) précède le 1er (haut, lsb 6) en présentation.
    let units = vec![
        avc::sps_paff(),
        avc::pps(None),
        avc::field_slice(true, 0, 0, false, 0),
        avc::field_slice(true, 10, 0, false, 0),
        avc::field_slice(false, 0, 0, true, 1),
        avc::field_slice(false, 0, 1, false, 6),
        avc::field_slice(false, 0, 1, true, 4),
        avc::field_slice(false, 0, 2, false, 8),
        avc::field_slice(false, 0, 2, true, 9),
    ];
    let dir = tempfile::tempdir().unwrap();
    let (f, syn) = es_file(
        &write_temp(&dir, "paff.h264", &avc::es(&units)),
        Codec::H264,
    );
    let src = f.source();
    assert_eq!(src.len(), 3);
    for (n, slices, poc) in [(0, 3, 0), (1, 2, 4), (2, 2, 8)] {
        assert_eq!(src.au_info(n).unwrap().unwrap().fields, 2, "entrée {n}");
        let d = data(&syn, n);
        assert_eq!(d.pic.structure, PicStructure::FieldPair, "entrée {n}");
        assert_eq!(d.pic.slices, slices, "entrée {n}");
        assert_eq!(d.poc, Some(poc), "entrée {n}");
        assert_eq!(d.pic.scan, Scan::Interlaced, "entrée {n}");
        assert_eq!(d.seq.as_ref().map(|s| s.scan), Some(Scan::Interlaced));
    }
    assert_eq!(data(&syn, 0).pic.picture, PictureType::I);
    assert_eq!(data(&syn, 0).pic.nal_unit_type, Some(5));
    // MPEG-2 : `mpeg2_576i_closed` s'il a des images de champ, sinon un ES fabriqué.
    let ts = TsAuSource::open(&corpus_file("mpeg2_576i_closed")).unwrap();
    let pair = (0..ts.len()).find(|&n| ts.au_info(n).unwrap().unwrap().fields == 2);
    let (d, slices) = if let Some(n) = pair {
        let (_media, syn) = opened("mpeg2_576i_closed");
        let f = frame(&syn, n);
        let slices = f
            .syntax
            .units
            .iter()
            .filter(|u| ma_es::is_slice(Codec::Mpeg2, u.unit_type))
            .count();
        (data(&syn, n), slices)
    } else {
        let units = vec![
            m2v::SH.to_vec(),
            m2v::SEQ_EXT.to_vec(),
            m2v::gop(),
            m2v::picture(5, 1),
            m2v::pce(1),
            m2v::SLICE.to_vec(),
            m2v::SLICE.to_vec(),
            m2v::picture(5, 2),
            m2v::pce(2),
            m2v::SLICE.to_vec(),
            m2v::picture(6, 2),
            m2v::pce(3),
            m2v::SLICE.to_vec(),
        ];
        let (f, syn) = es_file(
            &write_temp(&dir, "fields.m2v", &m2v::es(&units)),
            Codec::Mpeg2,
        );
        assert_eq!(f.source().len(), 2);
        assert_eq!(f.source().au_info(0).unwrap().unwrap().fields, 2);
        let d = data(&syn, 0);
        assert_eq!(d.pic.temporal_reference, Some(5));
        assert_eq!(d.pic.picture, PictureType::I);
        assert_eq!(data(&syn, 1).pic.structure, PicStructure::Frame);
        (d, 3)
    };
    assert_eq!(d.pic.structure, PicStructure::FieldPair);
    assert_eq!(d.pic.slices as usize, slices);
    assert_eq!(d.pic.scan, Scan::Interlaced);
    assert_eq!(d.poc, None);
}

#[test]
fn field_pair_gives_two_grids() {
    // Review Focus 5 : chaque champ d'une paire a sa grille. H.264 PAFF 720×576 : champs de
    // 45 × 18 macroblocs ; le champ haut a deux tranches (lignes 0 à 8, puis 9 à 17).
    let units = vec![
        avc::sps_paff_sized(45, 18),
        avc::pps(None),
        avc::field_slice(true, 0, 0, false, 0),
        avc::field_slice(true, 405, 0, false, 0),
        avc::field_slice(false, 0, 0, true, 1),
    ];
    let dir = tempfile::tempdir().unwrap();
    let (_f, syn) = es_file(
        &write_temp(&dir, "paff576.h264", &avc::es(&units)),
        Codec::H264,
    );
    let d = data(&syn, 0);
    assert_eq!(d.pic.structure, PicStructure::FieldPair);
    assert_eq!(d.grids.len(), 2);
    let structures: Vec<_> = d.grids.iter().map(|g| g.structure).collect();
    assert_eq!(
        structures,
        [PicStructure::TopField, PicStructure::BottomField]
    );
    for g in &d.grids {
        assert_eq!((g.block, g.width_blocks, g.height_blocks), (16, 45, 18));
        assert_eq!(g.shape, SliceShape::Runs);
        let blocks: u64 = g.slices.iter().map(SliceArea::blocks).sum();
        assert_eq!(blocks, 45 * 18);
    }
    let top = &d.grids[0];
    assert_eq!(top.slices.len(), 2);
    assert_eq!(top.slices[1].first_block, 405);
    assert_eq!(
        top.slices[1].runs[0],
        BlockRun {
            y: 9,
            x0: 0,
            x1: 45
        }
    );
    let px = top.pixels(top.slices[1].runs[0], 720, 576);
    assert_eq!(
        px,
        PixelRect {
            x: 0,
            y: 288,
            w: 720,
            h: 32
        }
    );
    assert_eq!(d.grids[1].slices[0].picture, PictureType::P);
    assert_eq!(d.tiles, None);

    // MPEG-2 : images de champ 720×576, une tranche par ligne de macroblocs du champ.
    let slice = |row: u8| {
        let mut s = m2v::SLICE.to_vec();
        s[0] = row;
        s
    };
    let mut units = vec![m2v::SH.to_vec(), m2v::SEQ_EXT.to_vec(), m2v::gop()];
    for (pct, structure) in [(1, 1), (2, 2)] {
        units.push(m2v::picture(5, pct));
        units.push(m2v::pce(structure));
        units.extend((1..=18).map(slice));
    }
    let (f, syn) = es_file(
        &write_temp(&dir, "fields576.m2v", &m2v::es(&units)),
        Codec::Mpeg2,
    );
    assert_eq!(f.source().len(), 1);
    let d = data(&syn, 0);
    assert_eq!(d.pic.structure, PicStructure::FieldPair);
    let shapes: Vec<_> = d
        .grids
        .iter()
        .map(|g| {
            (
                g.structure,
                g.shape,
                g.width_blocks,
                g.height_blocks,
                g.slices.len(),
            )
        })
        .collect();
    assert_eq!(
        shapes,
        [
            (PicStructure::TopField, SliceShape::Rows, 45, 18, 18),
            (PicStructure::BottomField, SliceShape::Rows, 45, 18, 18)
        ]
    );
    assert_eq!(d.grids[0].slices[0].picture, PictureType::I);
    assert_eq!(d.grids[1].slices[17].picture, PictureType::P);
    assert_eq!(
        d.grids[1].slices[17].runs,
        [BlockRun {
            y: 17,
            x0: 0,
            x1: 45
        }]
    );
    let last = d.grids[1].pixels(d.grids[1].slices[17].runs[0], 720, 576);
    assert_eq!((last.y, last.h), (544, 32));
}

#[test]
fn mbaff_structure() {
    let (_media, syn) = opened("h264_1080i_mbaff");
    for n in 0..10 {
        let d = data(&syn, n);
        assert_eq!(d.pic.structure, PicStructure::Mbaff, "image {n}");
        assert_eq!(d.pic.scan, Scan::Interlaced, "image {n}");
    }
}

#[test]
fn mpeg2_picture_has_temporal_reference_and_gop_timecode() {
    let (_media, syn) = opened("mpeg2_576i_closed");
    let mut gops = 0;
    for n in 0..40 {
        let d = data(&syn, n);
        let f = frame(&syn, n);
        let header = f
            .syntax
            .units
            .iter()
            .find(|u| u.unit_type == 0)
            .expect("picture_header");
        let tr = value(&header.tree, "temporal_reference").and_then(|v| u16::try_from(v).ok());
        assert_eq!(d.pic.temporal_reference, tr, "image {n}");
        assert_eq!(
            (d.pic.nal_unit_type, d.poc, d.pic.tiles),
            (None, None, None)
        );
        let gop = f.syntax.units.iter().find(|u| u.unit_type == 0xB8);
        match gop {
            Some(g) => {
                gops += 1;
                assert!(d.pic.params.contains(&ParamKind::Mpeg2Gop), "image {n}");
                let tc = d.pic.timecode.expect("code temporel du GOP");
                let field = |k| value(&g.tree, k).unwrap();
                assert_eq!(
                    (
                        i64::from(tc.hours),
                        i64::from(tc.minutes),
                        i64::from(tc.seconds),
                        i64::from(tc.frames),
                        i64::from(tc.drop_frame)
                    ),
                    (
                        field("time_code_hours"),
                        field("time_code_minutes"),
                        field("time_code_seconds"),
                        field("time_code_pictures"),
                        field("drop_frame_flag")
                    ),
                    "image {n}"
                );
            }
            None => assert_eq!(d.pic.timecode, None, "image {n}"),
        }
    }
    assert!(gops >= 2, "{gops} GOP");
}

/// `n` images H.264, une seule IDR (la 1re) : aucun autre point de reprise.
fn long_gop(dir: &tempfile::TempDir, n: u64) -> (EsFile, SyntaxAccess) {
    let data = avc::stream(n, |i| {
        if i == 0 {
            vec![avc::sps(77, 1, 20, 15, 0), avc::pps(None)]
        } else {
            vec![]
        }
    });
    es_file(&write_temp(dir, "long.h264", &data), Codec::H264)
}

#[test]
fn poc_walk_is_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let (f, syn) = long_gop(&dir, 5_000);
    assert_eq!(f.source().len(), 5_000);
    assert_eq!(data(&syn, 4_500).poc, None);
    assert!(data(&syn, 4_500).seq.is_some());
    // Lsb 2 × i sur 6 bits, suivi par le msb : 200.
    assert_eq!(data(&syn, 100).poc, Some(200));
    assert_eq!(data(&syn, MAX_POC_WALK - 1).poc, Some(2 * 4_095));
}

#[test]
fn poc_walk_is_reused_forward() {
    let dir = tempfile::tempdir().unwrap();
    let (_f, syn) = long_gop(&dir, 60);
    assert_eq!(data(&syn, 40).poc, Some(80));
    let before = syn.au_reads();
    assert_eq!(data(&syn, 41).poc, Some(82));
    assert_eq!(syn.au_reads() - before, 1);
    // La même image : rien de plus à lire que son entrée.
    let before = syn.au_reads();
    assert_eq!(data(&syn, 41).poc, Some(82));
    assert_eq!(syn.au_reads() - before, 1);
    // En arrière : le parcours repart du point de reprise (entrées 0 à 9, puis la 10).
    let before = syn.au_reads();
    assert_eq!(data(&syn, 10).poc, Some(20));
    assert_eq!(syn.au_reads() - before, 11);
}

#[test]
fn poc_walk_is_lost_after_a_reference_picture_read_short() {
    // Champ de référence P coupé après `dec_ref_pic_marking` (dans `slice_qp_delta`… :
    // `disable_deblocking_filter_idc`) : étape `Picture`, pas `Full`. Un MMCO 5 pourrait s'y
    // cacher : ni son POC ni les suivants, jusqu'à l'IDR suivante.
    let sps = avc::sps_paff();
    let pps = avc::pps(None);
    let mut cut = avc::field_slice(false, 0, 1, false, 6);
    cut.truncate(4);
    let stored = |kind, bytes: &'static [u8], serial| ma_es::StoredParam {
        kind,
        id: 0,
        serial,
        dep: None,
        decode_idx: 0,
        offset: 0,
        bytes,
    };
    let (sps, pps): (&'static [u8], &'static [u8]) =
        (Vec::leak(sps.clone()), Vec::leak(pps.clone()));
    let params = [
        stored(ParamKind::Sps, sps, 0),
        stored(ParamKind::Pps, pps, 1),
    ];
    let mut w = ma_es::PocWalker::new(Codec::H264, &params);
    let pair = |idr: bool, frame, lsb: [u64; 2]| {
        avc::es(&[
            avc::field_slice(idr, 0, frame, false, lsb[0]),
            avc::field_slice(false, 0, frame, true, lsb[1]),
        ])
    };
    assert_eq!(w.next(&pair(true, 0, [0, 1])), Some(0));
    assert_eq!(w.next(&pair(false, 1, [2, 3])), Some(2));
    let short = avc::es(&[cut, avc::field_slice(false, 0, 1, true, 7)]);
    assert_eq!(w.next(&short), None);
    assert_eq!(w.next(&pair(false, 2, [8, 9])), None);
    // IDR : l'état est remis à zéro, le parcours reprend.
    assert_eq!(w.next(&pair(true, 0, [4, 5])), Some(4));
    assert_eq!(w.next(&pair(false, 1, [10, 8])), Some(8));
    // Le même champ lu en entier : POC rendu.
    let mut w = ma_es::PocWalker::new(Codec::H264, &params);
    assert_eq!(w.next(&pair(true, 0, [0, 1])), Some(0));
    assert_eq!(w.next(&pair(false, 1, [6, 7])), Some(6));
    assert_eq!(w.next(&pair(false, 2, [8, 9])), Some(8));
}

// ------------------------------------------------------------ contrôle à la demande (T15)

/// Flux de transport H.264 fabriqué : PAT, PMT (vidéo [`TS_PID`]), un PES par image.
#[derive(Default)]
struct TsBuild {
    packets: Vec<[u8; 188]>,
    cc: std::collections::HashMap<u16, u8>,
}

const TS_PID: u16 = 0x100;
const PMT_PID: u16 = 0x1000;

impl TsBuild {
    fn new() -> TsBuild {
        let mut ts = TsBuild::default();
        ts.psi(0, &ma_ts::testutil::pat(1, 0, &[(1, PMT_PID)]));
        ts.psi(
            PMT_PID,
            &ma_ts::testutil::pmt(1, 0, TS_PID, &[], &[(0x1B, TS_PID, &[])]),
        );
        ts
    }

    fn next_cc(&mut self, pid: u16, n: usize) -> u8 {
        let cc = self.cc.entry(pid).or_insert(0);
        let first = *cc;
        *cc = cc.wrapping_add(u8::try_from(n % 16).unwrap()) & 0x0F;
        first
    }

    fn psi(&mut self, pid: u16, section: &[u8]) {
        let cc = self.next_cc(pid, 0);
        let p = ma_ts::testutil::psi_packets(pid, section, cc);
        self.next_cc(pid, p.len());
        self.packets.extend(p);
    }

    /// PES de l'image `i` ; rend le rang de son 1er paquet.
    fn image(&mut self, i: u64, es: &[u8]) -> usize {
        let at = self.packets.len();
        let cc = self.next_cc(TS_PID, 0);
        let pes = ma_ts::testutil::pes_bytes(Some(3600 * (i + 1)), None, es);
        let p = ma_ts::testutil::pes_packets(TS_PID, cc, &pes, 184);
        self.next_cc(TS_PID, p.len());
        self.packets.extend(p);
        at
    }

    /// PES vidéo quelconque (`stuffing` octets de bourrage dans son en-tête).
    fn pes(&mut self, pts: Option<u64>, es: &[u8], stuffing: usize) {
        let cc = self.next_cc(TS_PID, 0);
        let pes = ma_ts::testutil::pes_bytes_with_id(0xE0, pts, None, es, stuffing);
        let p = ma_ts::testutil::pes_packets(TS_PID, cc, &pes, 184);
        self.next_cc(TS_PID, p.len());
        self.packets.extend(p);
    }

    fn bytes(&self) -> Vec<u8> {
        self.packets.iter().flatten().copied().collect()
    }
}

/// Le champ lit `disable_deblocking_filter_idc` (PPS qui l'annonce).
fn deblocks(u: &AuUnit) -> bool {
    count(&u.tree, "disable_deblocking_filter_idc") > 0
}

#[test]
fn entry_with_too_many_sets_is_not_interpretable() {
    // Revue de la Tâche 5 (A) : au-delà de `MAX_OWN_SETS` lignes dans une entrée, les jeux en
    // vigueur à sa fin ne sont pas connus ; jamais un jeu périmé montré sans le dire.
    let n = ma_store::MAX_OWN_SETS + 88;
    let mut head = vec![avc::sps(77, 1, 20, 15, 0)];
    // PPS 0 redéfini à chaque unité (contenus alternés : une ligne par unité).
    head.extend((0..n).map(|k| {
        if k % 2 == 0 {
            avc::pps_no_deblocking()
        } else {
            avc::pps(None)
        }
    }));
    let es = avc::stream(4, |i| if i == 0 { head.clone() } else { vec![] });
    let dir = tempfile::tempdir().unwrap();
    let (f, syn) = es_file(&write_temp(&dir, "many.h264", &es), Codec::H264);
    let sets = f
        .store()
        .param_sets_for(ReadLane::Query, ES_TRACK, 0)
        .unwrap();
    assert!(sets.truncated, "{} lignes", sets.own.len());
    let s = frame(&syn, 0);
    assert!(!s.syntax.interpretable);
    assert_eq!(s.syntax.active, []);
    // Données : elles ne dépendent que des jeux en vigueur avant la 1re unité (aucun ici, et
    // aucune ligne coupée n'est située avant l'entrée) et des octets de l'entrée, qui portent
    // tous les PPS : séquence, grille, POC et taille sont rendus (POC du GOP gardé).
    let d = data(&syn, 0);
    let seq = d.seq.expect("séquence");
    assert_eq!((seq.width, seq.height), (320, 240));
    assert_eq!((d.grids.len(), d.poc), (1, Some(0)));
    assert_eq!(syn.seq_size(0).unwrap(), Some((320, 240)));
    assert_eq!(data(&syn, 3).poc, Some(6));
    // L'entrée suivante connaît le dernier PPS (en vigueur à l'entrée 0).
    let next = frame(&syn, 1);
    assert!(next.syntax.interpretable);
    assert_eq!(
        active(&next, ParamKind::Pps).serial,
        u32::try_from(n).unwrap()
    );
}

#[test]
fn ts_sets_follow_their_position_in_the_stream() {
    // Revue de la Tâche 5 (D) : paires de champs PAFF, un PES par champ.
    // - Entrée 0 : SPS, PPS A (sans contrôle du filtre), champs sous A.
    // - Image sautée : PPS B (avec contrôle), puis une image entière suivie de plus de
    //   `MAX_AU_BYTES` de remplissage (`ts-au-too-large`, absente de l'index). La ligne du PPS B
    //   passe à l'entrée suivante (1), **hors de ses octets** : elle n'est appliquée avant son
    //   1er champ que parce qu'elle est classée dans `before` (rangée dans `own`, les deux
    //   champs seraient lus sous A).
    // - Entrée 2 : PPS A redéfini entre les deux champs, en tête du PES du 2e champ dont
    //   l'en-tête couvre deux paquets (200 octets de bourrage) : le jeu est porté par le 2e
    //   paquet, l'entrée finit, ancrée au paquet du PUSI.
    let (sps, a, b) = (avc::sps_paff(), avc::pps_no_deblocking(), avc::pps(None));
    let field = |idr, frame: u64, bottom| {
        avc::field_slice(idr, 0, frame, bottom, 4 * frame + u64::from(bottom))
    };
    let mut filler = vec![0x0C];
    filler.resize(ma_ts::MAX_AU_BYTES + 1, 0xFF);
    filler.push(0x80);
    let mut ts = TsBuild::new();
    let pts = |k: u64| Some(1800 * (k + 2));
    ts.pes(
        pts(0),
        &avc::es(&[sps, a.clone(), field(true, 0, false)]),
        0,
    );
    ts.pes(pts(1), &avc::es(&[field(true, 0, true)]), 0);
    ts.pes(
        pts(2),
        &avc::es(&[b, avc::frame_slice_paff(1, 4), filler]),
        0,
    );
    let entry1_at = ts.packets.len() as u64 * 188;
    for k in 2..7 {
        let second = if k == 3 {
            avc::es(&[a.clone(), field(false, k, true)])
        } else {
            avc::es(&[field(false, k, true)])
        };
        ts.pes(pts(2 * k), &avc::es(&[field(false, k, false)]), 0);
        ts.pes(pts(2 * k + 1), &second, if k == 3 { 200 } else { 0 });
    }
    let dir = tempfile::tempdir().unwrap();
    let (media, syn) = opened_path(
        &write_temp(&dir, "sets.ts", &ts.bytes()),
        Duration::from_secs(120),
    );
    assert_eq!(
        syn.stats().unwrap().frames,
        6,
        "image sautée absente de l'index"
    );
    // La ligne du PPS B est rattachée à l'entrée 1 et située avant ses octets.
    let own = media
        .store()
        .param_sets_for(ReadLane::Query, u32::from(TS_PID), 1)
        .unwrap()
        .own;
    let rows: Vec<_> = own.iter().map(|r| (r.kind, r.offset < entry1_at)).collect();
    assert_eq!(rows, [(ParamKind::Pps, true)], "{own:?}");
    let fields = |n: u32| -> Vec<bool> {
        let f = frame(&syn, n);
        assert!(f.syntax.interpretable, "entrée {n}");
        f.syntax
            .units
            .iter()
            .filter(|u| ma_es::is_slice(Codec::H264, u.unit_type))
            .map(deblocks)
            .collect()
    };
    assert_eq!(fields(0), [false, false], "sous A");
    assert_eq!(
        fields(1),
        [true, true],
        "PPS B hors de l'entrée, avant son 1er champ"
    );
    assert_eq!(fields(2), [true, false], "A redéfini entre les champs");
    assert_eq!(fields(3), [false, false]);
    assert!(data(&syn, 2).seq.is_some());
}

/// SPS 0 Main 20 × 8 macroblocs dont `reserved_zero_2bits` vaut 1 (valeur réservée).
fn sps_reserved() -> Vec<u8> {
    let mut v = avc::sps(77, 0, 20, 8, 0);
    v[2] |= 1;
    v
}

/// Images du flux fautif : 0 (SPS à valeur réservée, PPS, IDR), 2 (tranche qui cite le PPS 3,
/// absent), 3 (tranche tronquée), 4 (2e tranche fautive, `first_mb_in_slice` = 5000, à l'octet
/// d'ES 400 : dans le 3e paquet de son PES) ; les autres conformes.
fn faulty_images() -> Vec<Vec<u8>> {
    (0..7u64)
        .map(|i| match i {
            0 => avc::es(&[sps_reserved(), avc::pps(None), avc::slice(true, 0, 0)]),
            2 => avc::es(&[avc::slice_pps(false, 2, 0, 3)]),
            3 => {
                let mut cut = avc::slice(false, 3, 0);
                cut.truncate(3);
                avc::es(&[cut])
            }
            4 => {
                let mut first = avc::slice(false, 4, 0);
                first.resize(400 - 4 - 4, 0xA5);
                let es = avc::es(&[first, avc::slice(false, 4, 5000)]);
                assert_eq!(&es[396..401], &[0, 0, 0, 1, 0x41]);
                es
            }
            _ => avc::es(&[avc::slice(false, i, 0)]),
        })
        .collect()
}

/// Flux fautif en ES brut.
fn faulty_es() -> Vec<u8> {
    faulty_images().concat()
}

/// Flux fautif en TS, le 2e paquet du PES de l'image 4 retiré (image endommagée).
fn faulty_ts() -> Vec<u8> {
    let mut ts = TsBuild::new();
    let mut lost = 0;
    for (i, es) in (0u64..).zip(faulty_images()) {
        let at = ts.image(i, &es);
        if i == 4 {
            lost = at + 1;
        }
    }
    ts.packets.remove(lost);
    ts.bytes()
}

/// `n` images : IDR puis P ; une image sur 100 (rang 50 modulo 100) a une 2e tranche fautive.
fn long_ts(n: u64) -> Vec<u8> {
    let mut ts = TsBuild::new();
    for i in 0..n {
        let es = match i {
            0 => avc::es(&[
                avc::sps(77, 0, 20, 8, 0),
                avc::pps(None),
                avc::slice(true, 0, 0),
            ]),
            _ if i % 100 == 50 => avc::es(&[avc::slice(false, i, 0), avc::slice(false, i, 5000)]),
            _ => avc::es(&[avc::slice(false, i, 0)]),
        };
        ts.image(i, &es);
    }
    ts.bytes()
}

/// Média `path` ouvert par le registre avec le lancement `syntax` (sans attendre l'index).
fn open_launch(path: &Path, syntax: Launch) -> Box<dyn MediaFile> {
    let ws = Arc::new(Workspace::temporary().unwrap());
    Registry::mvp_opts(OpenOptions {
        syntax,
        ..OpenOptions::default()
    })
    .open(
        Location::File(path.to_path_buf()),
        Arc::new(FsResolver),
        &ws,
        StoreOptions::default(),
    )
    .unwrap()
}

/// Attend l'index complet (au plus `limit`).
fn indexed(media: &dyn MediaFile, limit: Duration) {
    let t0 = Instant::now();
    while !media.progress().complete {
        assert!(t0.elapsed() < limit, "indexation trop longue");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Messages de syntaxe enregistrés (toutes analyses).
fn syntax_messages(store: &Store) -> Vec<ma_store::StoredMessage> {
    let f = MessageFilter {
        families: vec![Family::Syntax],
        ..MessageFilter::default()
    };
    store.messages(&f, PageFrom::Start, 100_000).unwrap()
}

/// Champs comparés d'un message : tout sauf l'analyse et le rang.
type MsgKey = (
    String,
    ma_core::Severity,
    String,
    Option<u64>,
    Option<u16>,
    Option<u32>,
    Option<u64>,
    Option<ma_core::Cause>,
    Vec<(String, ma_core::Param)>,
);

fn key(m: &ma_store::StoredMessage) -> MsgKey {
    (
        m.id.clone(),
        m.severity,
        m.sub_family.clone(),
        m.offset,
        m.pid,
        m.decode_idx,
        m.packet,
        m.cause,
        m.params.clone(),
    )
}

const WAIT: Duration = Duration::from_secs(60);

#[test]
fn default_options_follow_the_default_launch() {
    let o = OpenOptions::default();
    assert_eq!(o.syntax, DEFAULT_SYNTAX_LAUNCH);
    let a = ma_tr101290::AnalysisOptions::default();
    assert_eq!((o.analysis.tr, o.analysis.bitrate), (a.tr, a.bitrate));
    assert_eq!(TsReader::default().syntax, DEFAULT_SYNTAX_LAUNCH);
    assert_eq!(EsReader::default().syntax, DEFAULT_SYNTAX_LAUNCH);
    // Le registre du MVP ouvre avec le lancement par défaut.
    let dir = tempfile::tempdir().unwrap();
    let path = write_temp(&dir, "f.h264", &faulty_es());
    let ws = Arc::new(Workspace::temporary().unwrap());
    let media = Registry::mvp()
        .open(
            Location::File(path),
            Arc::new(FsResolver),
            &ws,
            StoreOptions::default(),
        )
        .unwrap();
    let sa = media.syntax_analysis().expect("analyse de syntaxe");
    assert_eq!(sa.launch(), DEFAULT_SYNTAX_LAUNCH);
    // Règle des 10 % (docs/10-mesures-m4.md §1.3) : à la demande. Après l'indexation, aucune
    // analyse de syntaxe ni aucun message, mais les jeux de paramètres sont en base.
    assert_eq!(DEFAULT_SYNTAX_LAUNCH, Launch::OnDemand);
    indexed(media.as_ref(), WAIT);
    assert_eq!(sa.info().unwrap(), None);
    assert_eq!(syntax_messages(media.store()).len(), 0);
    assert_ne!(media.store().param_sets_at(ES_TRACK, 0).unwrap().len(), 0);
    sa.check().unwrap();
    assert_eq!(sa.wait(WAIT), Some(RunStatus::Complete));
    assert_ne!(syntax_messages(media.store()).len(), 0);
}

#[test]
fn on_demand_open_has_no_syntax_message_until_check() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_temp(&dir, "f.ts", &faulty_ts());
    let media = open_launch(&path, Launch::OnDemand);
    indexed(media.as_ref(), WAIT);
    let store = media.store();
    assert_eq!(media.source(u32::from(TS_PID)).unwrap().len(), 7);
    assert_eq!(syntax_messages(store).len(), 0);
    assert_ne!(store.param_sets_at(u32::from(TS_PID), 0).unwrap().len(), 0);
    let sa = media.syntax_analysis().unwrap();
    assert_eq!(sa.launch(), Launch::OnDemand);
    assert_eq!(sa.info().unwrap(), None);
    let run = sa.check().unwrap();
    assert_eq!(sa.wait(WAIT), Some(RunStatus::Complete));
    let info = sa.info().unwrap().unwrap();
    assert_eq!((info.run, info.status), (run, RunStatus::Complete));
    let msgs = syntax_messages(store);
    assert_ne!(msgs.len(), 0);
    assert!(msgs.iter().all(|m| m.run == run));
    assert!(
        msgs.iter()
            .any(|m| m.id == "syn-h264-sps-reserved-zero" && m.decode_idx == Some(0)),
        "{msgs:?}"
    );
}

/// Messages de syntaxe de `path` : (indexation en `WithIndex`, contrôle d'une ouverture en
/// `OnDemand`).
fn index_and_check_messages(path: &Path) -> (Vec<MsgKey>, Vec<MsgKey>) {
    let with = open_launch(path, Launch::WithIndex);
    indexed(with.as_ref(), WAIT);
    let sa = with.syntax_analysis().unwrap();
    assert_eq!(sa.wait(WAIT), Some(RunStatus::Complete));
    let at_index: Vec<MsgKey> = syntax_messages(with.store()).iter().map(key).collect();
    let on_demand = open_launch(path, Launch::OnDemand);
    let sa = on_demand.syntax_analysis().unwrap();
    sa.check().unwrap();
    assert_eq!(sa.wait(WAIT), Some(RunStatus::Complete));
    let checked: Vec<MsgKey> = syntax_messages(on_demand.store()).iter().map(key).collect();
    (at_index, checked)
}

#[test]
fn on_demand_messages_equal_index_time_messages() {
    let dir = tempfile::tempdir().unwrap();
    for (name, data) in [("f.ts", faulty_ts()), ("f.h264", faulty_es())] {
        let path = write_temp(&dir, name, &data);
        let (at_index, checked) = index_and_check_messages(&path);
        assert_eq!(at_index, checked, "{name}");
        let ids: Vec<&str> = at_index.iter().map(|k| k.0.as_str()).collect();
        for id in [
            "syn-h264-sps-reserved-zero",
            "syn-h264-slice-pps-missing",
            "syn-h264-slice-first-mb",
        ] {
            assert!(ids.contains(&id), "{name} : {id} absent de {ids:?}");
        }
        // Tranche tronquée (image 3) : au moins un message.
        assert!(at_index.iter().any(|k| k.5 == Some(3)), "{name} : {ids:?}");
        if name == "f.ts" {
            // Image endommagée : la faute cite la perte, avec paquet et PID.
            let first_mb = at_index
                .iter()
                .find(|k| k.0 == "syn-h264-slice-first-mb")
                .unwrap();
            assert_eq!(first_mb.5, Some(4));
            assert!(first_mb.7.is_some(), "{first_mb:?}");
            assert!(first_mb.6.is_some() && first_mb.4 == Some(TS_PID));
        }
    }
}

#[test]
fn on_demand_check_reads_an_entry_larger_than_max_au_bytes() {
    // Revue finale de M4, Important 2 : la dernière entrée de `es_h264` suivi de 33 Mio de
    // zéros dépasse `MAX_AU_BYTES` ; le contrôle à la demande échouait (`es-au-too-large`).
    // Même cas sur un ES fautif : les messages des deux voies restent égaux, non vides.
    let dir = tempfile::tempdir().unwrap();
    for (name, mut data) in [
        ("es_h264", std::fs::read(corpus_file("es_h264")).unwrap()),
        ("faulty", faulty_es()),
    ] {
        data.resize(data.len() + 33 * (1 << 20), 0);
        let path = write_temp(&dir, &format!("{name}.h264"), &data);
        let (at_index, checked) = index_and_check_messages(&path);
        assert_eq!(at_index, checked, "{name}");
        assert_eq!(
            at_index.is_empty(),
            name == "es_h264",
            "{name} : {at_index:?}"
        );
    }
}

#[test]
fn check_twice_replaces_the_first_run() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_temp(&dir, "f.ts", &faulty_ts());
    // Indexation en `WithIndex` : le contrôle remplace l'analyse de l'indexation (F8).
    let media = open_launch(&path, Launch::WithIndex);
    indexed(media.as_ref(), WAIT);
    let sa = media.syntax_analysis().unwrap();
    assert_eq!(sa.wait(WAIT), Some(RunStatus::Complete));
    let at_index: Vec<MsgKey> = syntax_messages(media.store()).iter().map(key).collect();
    assert_ne!(at_index.len(), 0);
    let first = sa.check().unwrap();
    let second = sa.check().unwrap();
    assert!(second > first);
    assert_eq!(sa.wait(WAIT), Some(RunStatus::Complete));
    assert_eq!(sa.info().unwrap().unwrap().run, second);
    let msgs = syntax_messages(media.store());
    assert!(msgs.iter().all(|m| m.run == second), "{msgs:?}");
    assert_eq!(msgs.iter().map(key).collect::<Vec<_>>(), at_index);
}

#[test]
fn check_reports_progress_to_the_end() {
    let dir = tempfile::tempdir().unwrap();
    for (name, data) in [("f.ts", faulty_ts()), ("f.h264", faulty_es())] {
        let path = write_temp(&dir, name, &data);
        let media = open_launch(&path, Launch::OnDemand);
        let sa = media.syntax_analysis().unwrap();
        sa.check().unwrap();
        assert_eq!(sa.wait(WAIT), Some(RunStatus::Complete));
        let info = sa.info().unwrap().unwrap();
        assert_eq!(info.kind, RunKind::Syntax);
        assert!(info.bytes_total > 0);
        assert_eq!(info.bytes_done, info.bytes_total, "{name}");
    }
    // Avancement intermédiaire publié, jamais en recul.
    let path = write_temp(&dir, "long.ts", &long_ts(20_000));
    let media = open_launch(&path, Launch::OnDemand);
    indexed(media.as_ref(), WAIT);
    let sa = media.syntax_analysis().unwrap();
    let run = sa.check().unwrap();
    let mut seen = Vec::new();
    let t0 = Instant::now();
    loop {
        // Analyse pas encore validée juste après `check` : `None`.
        let info = sa.info().unwrap();
        if let Some(info) = info.filter(|i| i.run == run) {
            seen.push((info.bytes_done, info.bytes_total));
            if info.status != RunStatus::Running {
                assert_eq!(info.status, RunStatus::Complete);
                break;
            }
        }
        assert!(t0.elapsed() < WAIT, "contrôle trop long");
    }
    assert!(
        seen.windows(2).all(|w| w[0].0 <= w[1].0),
        "avancement en recul"
    );
    assert!(
        seen.iter().any(|&(d, t)| d > 0 && d < t),
        "aucun avancement intermédiaire : {:?}",
        seen.iter()
            .map(|s| s.0)
            .collect::<std::collections::BTreeSet<_>>()
    );
}

#[test]
fn syntax_check_cancel_under_500ms() {
    let dir = tempfile::tempdir().unwrap();
    let path = corpus_file_if_present("mpts_long").unwrap_or_else(|| {
        eprintln!(
            "mpts_long absent : flux fabriqué de 50 000 images (cargo xtask corpus gen --big)"
        );
        write_temp(&dir, "long.ts", &long_ts(50_000))
    });
    let media = open_launch(&path, Launch::OnDemand);
    indexed(media.as_ref(), Duration::from_secs(600));
    let sa = media.syntax_analysis().unwrap();
    let run = sa.check().unwrap();
    // Contrôle en cours : avancement publié.
    let t0 = Instant::now();
    loop {
        let info = sa.info().unwrap();
        if info.is_some_and(|i| i.run == run && i.bytes_done > 0) {
            break;
        }
        assert!(t0.elapsed() < WAIT, "le contrôle n'avance pas");
        std::thread::sleep(Duration::from_millis(1));
    }
    let t0 = Instant::now();
    sa.cancel();
    loop {
        let info = sa.info().unwrap().unwrap();
        if info.status == RunStatus::Cancelled {
            break;
        }
        assert_eq!(
            info.status,
            RunStatus::Running,
            "contrôle fini avant l'annulation"
        );
        assert!(
            t0.elapsed() < Duration::from_millis(500),
            "annulation trop lente"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let took = t0.elapsed();
    assert!(took < Duration::from_millis(500), "{took:?}");
    assert_eq!(sa.wait(Duration::from_secs(10)), Some(RunStatus::Cancelled));
    let info = sa.info().unwrap().unwrap();
    assert_eq!((info.run, info.status), (run, RunStatus::Cancelled));
    assert!(info.bytes_done < info.bytes_total, "{info:?}");
    // Messages partiels gardés.
    let msgs = syntax_messages(media.store());
    assert!(msgs.iter().all(|m| m.run == run));
    if path.starts_with(dir.path()) {
        assert_ne!(msgs.len(), 0);
        assert!(msgs.len() < 500, "{}", msgs.len());
    }
}

#[test]
fn close_cancels_the_check() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_temp(&dir, "long.ts", &long_ts(20_000));
    let media = open_launch(&path, Launch::OnDemand);
    // Fermé aussitôt après le lancement, pendant l'indexation : le contrôle ne peut pas être
    // allé au bout (il attend l'index de 20 000 images, puis les relit).
    let sa = media.syntax_analysis().unwrap();
    sa.check().unwrap();
    media.close();
    assert_eq!(sa.wait(Duration::from_secs(10)), Some(RunStatus::Cancelled));
    assert!(media.store().is_discarded());
    // Plus rien à contrôler : la base est supprimée.
    assert!(sa.check().is_err());
}

#[test]
fn oversized_es_entry_is_checked_like_the_index() {
    // Tranche H.264 de 33 Mio (au-delà de `MAX_AU_BYTES`) entre deux autres : indexée, et relue
    // par le contrôle par blocs, sans jamais l'avoir entière en mémoire (revue finale de M4,
    // Important 2 : le contrôle échouait d'abord en `es-au-too-large`).
    let dir = tempfile::tempdir().unwrap();
    let mut data = avc::es(&[
        avc::sps(77, 0, 20, 8, 0),
        avc::pps(None),
        avc::slice(true, 0, 0),
    ]);
    let mut big = avc::slice(false, 1, 0);
    big.extend(std::iter::repeat_n(0xFF_u8, 33 << 20));
    data.extend(avc::es(&[big, avc::slice(false, 2, 0)]));
    let path = write_temp(&dir, "big.h264", &data);
    let (at_index, checked) = index_and_check_messages(&path);
    assert_eq!(at_index, checked);
}

/// En `serial-timing` : l'index de 50 000 images doit être en cours au lancement du contrôle.
#[test]
fn check_waits_for_the_index() {
    let dir = tempfile::tempdir().unwrap();
    let n = 50_000u32;
    let path = write_temp(&dir, "long.ts", &long_ts(u64::from(n)));
    let media = open_launch(&path, Launch::OnDemand);
    let sa = media.syntax_analysis().unwrap();
    let run = sa.check().unwrap();
    assert!(
        !media.progress().complete,
        "index complet avant le contrôle"
    );
    assert_eq!(sa.wait(WAIT), Some(RunStatus::Complete));
    assert!(media.progress().complete);
    let info = sa.info().unwrap().unwrap();
    assert_eq!((info.run, info.bytes_done), (run, info.bytes_total));
    // Les fautes de tout le fichier : une image sur 100.
    let msgs = syntax_messages(media.store());
    assert_eq!(msgs.len(), usize::try_from(n / 100).unwrap());
    assert_eq!(msgs.last().unwrap().decode_idx, Some(n - 50));
}

// ------------------------------------------------------------ flux corrompus du corpus

/// Fichier `syntax_error` du corpus ouvert en `WithIndex`, indexé, son analyse de syntaxe
/// terminée ; accès à la syntaxe de sa vidéo et messages de famille `Syntax`.
fn corrupted(
    name: &str,
) -> (
    Box<dyn MediaFile>,
    Arc<SyntaxAccess>,
    Vec<ma_store::StoredMessage>,
) {
    let media = open_launch(&corpus_file(name), Launch::WithIndex);
    indexed(media.as_ref(), WAIT);
    let sa = media.syntax_analysis().expect("analyse de syntaxe");
    assert_eq!(sa.wait(WAIT), Some(RunStatus::Complete), "{name}");
    let syn = media
        .syntax(media.videos()[0].id)
        .expect("accès à la syntaxe");
    let msgs = syntax_messages(media.store());
    (media, syn, msgs)
}

/// Paramètre `value` d'un message de syntaxe.
fn msg_value(m: &ma_store::StoredMessage) -> i64 {
    m.params
        .iter()
        .find_map(|(k, v)| match (k.as_str(), v) {
            ("value", ma_core::Param::Int(v)) => Some(*v),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{} sans value", m.id))
}

/// Entrées d'index de la vidéo d'un média.
fn entries_of(media: &dyn MediaFile) -> Vec<ma_core::FrameEntry> {
    let src = media.source(media.videos()[0].id).unwrap();
    (0..src.len()).map(|i| src.entry(i).unwrap()).collect()
}

/// Message de réservé du SPS : seul message de syntaxe, image 0, valeur 3, à l'offset du
/// manifeste.
fn check_reserved_message(name: &str, msgs: &[ma_store::StoredMessage]) -> ma_store::StoredMessage {
    let want = ma_testkit::manifest(name).syntax_expect().to_vec();
    assert_eq!(want.len(), 1, "{name}");
    assert_eq!(msgs.len(), 1, "{name} : {msgs:?}");
    let m = msgs[0].clone();
    assert_eq!(m.id, "syn-h264-sps-reserved-zero");
    assert_eq!(msg_value(&m), 3);
    assert_eq!(m.decode_idx, Some(0));
    assert_eq!(m.offset, Some(want[0].offset));
    m
}

/// Feuille `reserved_zero_2bits` du SPS en vigueur à l'image 0 : valeur 3, règle marquée.
fn check_reserved_leaf(syn: &SyntaxAccess) {
    let f = frame(syn, 0);
    let sps = active(&f, ParamKind::Sps);
    let leaf = sps.trees[0]
        .nodes
        .iter()
        .find(|n| n.name == "reserved_zero_2bits" && n.value.is_some())
        .expect("reserved_zero_2bits");
    assert_eq!(leaf.value, Some(Value::U(3)));
    let rule = leaf.error.expect("faute marquée sur la feuille");
    assert_eq!(rule.def.id, "syn-h264-sps-reserved-zero");
    assert_eq!(rule.clause, "H.264 §7.4.2.1.1");
}

#[ma_trace::covers("SYN.ERR.01")]
#[test]
fn reserved_sps_value_is_marked_and_reported() {
    let (media, syn, msgs) = corrupted("syn_sps_reserved");
    check_reserved_leaf(&syn);
    // 10 SPS identiques dans le fichier : un seul message (D4 a), au 3e octet du 1er SPS.
    let m = check_reserved_message("syn_sps_reserved", &msgs);
    let data = std::fs::read(corpus_file("syn_sps_reserved")).unwrap();
    let at = usize::try_from(m.offset.unwrap()).unwrap();
    assert_eq!(&data[at - 3..=at], &[1, 0x67, 0x64, 0x03]);
    assert_eq!((m.pid, m.packet), (None, None));
    let (clean, _) = opened("es_h264");
    let entries = entries_of(media.as_ref());
    assert_eq!(entries.len(), 250);
    assert_eq!(entries, entries_of(clean.as_ref()));
}

/// Valeur interdite (règle de gravité erreur) : feuille marquée, message de syntaxe unique, images
/// toutes interprétables (la lecture de l'arbre continue).
#[ma_trace::covers("SYN.ERR.01")]
#[test]
fn forbidden_sps_value_is_an_error() {
    let (media, syn, msgs) = corrupted("syn_sps_forbidden");
    let f = frame(&syn, 0);
    assert!(f.syntax.interpretable);
    let sps = active(&f, ParamKind::Sps);
    let leaf = sps.trees[0]
        .nodes
        .iter()
        .find(|n| n.name == "bit_depth_luma_minus8" && n.value.is_some())
        .expect("bit_depth_luma_minus8");
    assert_eq!(leaf.value, Some(Value::U(7)));
    let rule = leaf.error.expect("faute marquée sur la feuille");
    assert_eq!(rule.def.id, "syn-h264-sps-bit-depth");
    assert_eq!(rule.clause, "H.264 §7.4.2.1.1");
    assert_eq!(rule.severity, ma_core::Severity::Error);
    let want = ma_testkit::manifest("syn_sps_forbidden")
        .syntax_expect()
        .to_vec();
    assert_eq!(want.len(), 1);
    assert_eq!(msgs.len(), 1, "{msgs:?}");
    let m = &msgs[0];
    assert_eq!(m.id, "syn-h264-sps-bit-depth");
    assert_eq!(m.severity, ma_core::Severity::Error);
    assert_eq!(m.family, Family::Syntax);
    assert_eq!(msg_value(m), 7);
    assert_eq!(m.decode_idx, Some(0));
    assert_eq!(m.offset, Some(want[0].offset));
    assert_eq!(entries_of(media.as_ref()).len(), 250);
    // Les éléments du SPS après `bit_depth_luma_minus8` (réécrit avec décalage des bits) gardent les
    // valeurs de es_h264, VUI compris ; seule la profondeur de luma diffère.
    let leaves = |syn: &SyntaxAccess| -> Vec<(String, String)> {
        let f = frame(syn, 0);
        active(&f, ParamKind::Sps).trees[0]
            .nodes
            .iter()
            // Le nombre de bits de bourrage d'alignement dépend de la longueur : hors comparaison.
            .filter(|n| n.value.is_some() && n.name != "rbsp_alignment_zero_bit")
            .map(|n| (n.name.to_string(), format!("{:?}", n.value)))
            .collect()
    };
    let (_clean, clean_syn, _) = corrupted("es_h264");
    let (before, after) = (leaves(&clean_syn), leaves(&syn));
    assert!(before.len() > 20, "{before:?}");
    assert_eq!(before.len(), after.len(), "{before:?}\n{after:?}");
    for (b, a) in before.iter().zip(&after) {
        if b.0 == "bit_depth_luma_minus8" {
            assert_eq!((b.1.as_str(), a.1.as_str()), ("Some(U(0))", "Some(U(7))"));
        } else {
            assert_eq!(b, a);
        }
    }
}

#[ma_trace::covers("SYN.ERR.01")]
#[test]
fn reserved_sps_value_in_a_ts() {
    let (media, syn, msgs) = corrupted("syn_ts_sps_reserved");
    check_reserved_leaf(&syn);
    let m = check_reserved_message("syn_ts_sps_reserved", &msgs);
    let offset = m.offset.unwrap();
    assert_eq!(offset % 188, 0, "offset du paquet");
    assert_eq!(m.pid, Some(0x100));
    assert_eq!(m.packet, Some(offset / 188));
    let data = std::fs::read(corpus_file("syn_ts_sps_reserved")).unwrap();
    let at = usize::try_from(offset).unwrap();
    assert_eq!(data[at], 0x47);
    let (clean, _) = opened("h264_720p_closed");
    assert_eq!(entries_of(media.as_ref()), entries_of(clean.as_ref()));
}

#[ma_trace::covers("SYN.ROBUST.01")]
#[test]
fn truncated_nal_gives_partial_tree_and_message() {
    let (media, syn, msgs) = corrupted("syn_nal_truncated");
    let f = frame(&syn, 0);
    assert!(!f.syntax.interpretable);
    let pps = f
        .syntax
        .units
        .iter()
        .find(|u| u.unit_type == 34)
        .expect("PPS de l'image 0");
    assert_eq!(pps.tree.end, End::Truncated);
    assert_eq!(pps.tree.stream_len, 3);
    assert_eq!(value(&pps.tree, "pps_pic_parameter_set_id"), Some(0));
    assert_eq!(value(&pps.tree, "pps_seq_parameter_set_id"), Some(0));
    assert_eq!(pps.tree.leaf_bits(), 24);
    let ids: Vec<_> = pps.tree.faults.iter().map(|f| f.rule.def.id).collect();
    assert_eq!(ids, ["syn-unit-truncated"]);
    // Un message de troncature à l'image 0 ; les images qui citent le PPS tronqué (rangé sans
    // `core_ok`) : un seul `syn-not-interpretable`, de valeur l'identifiant du PPS (D4 c, F3).
    let of = |id: &str| msgs.iter().filter(|m| m.id == id).collect::<Vec<_>>();
    // Troncature : 1 bit voulu (`cabac_init_present_flag`) à l'octet 88, juste après les 3
    // octets gardés du PPS (octet 85) ; non interprétable : valeur = identifiant du PPS, à
    // l'octet de `slice_pic_parameter_set_id` de la 1re tranche.
    let truncated = of("syn-unit-truncated");
    assert_eq!(truncated.len(), 1, "{msgs:?}");
    assert_eq!(
        (
            truncated[0].decode_idx,
            truncated[0].offset,
            msg_value(truncated[0])
        ),
        (Some(0), Some(88), 1)
    );
    let ni = of("syn-not-interpretable");
    assert_eq!(ni.len(), 1, "{msgs:?}");
    assert_eq!(
        (ni[0].decode_idx, ni[0].offset, msg_value(ni[0])),
        (Some(0), Some(2392), 0)
    );
    assert_eq!(msgs.len(), 2, "{msgs:?}");
    assert_eq!(entries_of(media.as_ref()).len(), 250);
}

#[test]
fn corrupted_corpus_messages_equal_the_manifest() {
    let files: Vec<_> = ma_testkit::all()
        .iter()
        .filter(|e| e.has("syntax_error"))
        .collect();
    assert_eq!(files.len(), 4);
    for e in files {
        let (_media, _syn, msgs) = corrupted(&e.name);
        let mut got: Vec<_> = msgs
            .iter()
            .map(|m| (m.id.clone(), msg_value(m), m.decode_idx, m.offset))
            .collect();
        got.sort();
        let mut want: Vec<_> = e
            .syntax_expect()
            .iter()
            .map(|x| (x.id.clone(), x.value, Some(x.frame), Some(x.offset)))
            .collect();
        want.sort();
        assert_eq!(got, want, "{}", e.name);
    }
}

/// Lectures de la base par voie : (navigation, requêtes, analyses).
fn lane_reads(store: &Store) -> [u64; 3] {
    [ReadLane::Nav, ReadLane::Query, ReadLane::Analysis].map(|l| store.lane_reads(l))
}

/// Après une réanalyse TR de `ts_tr` et un contrôle de syntaxe (et celui d'un ES brut), toutes
/// les lectures en base de leurs fils passent par la voie des analyses : ni la navigation ni les
/// requêtes de l'écran ne les attendent.
#[test]
fn tr_observer_and_syntax_check_read_on_the_analysis_lane() {
    let on_demand = OpenOptions {
        syntax: Launch::OnDemand,
        analysis: ma_tr101290::AnalysisOptions {
            tr: Launch::OnDemand,
            bitrate: Launch::OnDemand,
            ..ma_tr101290::AnalysisOptions::default()
        },
        background_reader: None,
        ..OpenOptions::default()
    };
    for name in ["ts_tr", "es_h264"] {
        let ws = Arc::new(Workspace::temporary().unwrap());
        let media = Registry::mvp_opts(on_demand.clone())
            .open(
                Location::File(corpus_file(name)),
                Arc::new(FsResolver),
                &ws,
                StoreOptions::default(),
            )
            .unwrap();
        indexed(media.as_ref(), WAIT);
        let store = media.store();
        store.flush().unwrap();
        let before = lane_reads(store);
        if let Some(ta) = media.transport() {
            ta.analyze(&[RunKind::Tr], ta.config()).unwrap();
            assert!(ta.wait_idle(WAIT), "{name} : réanalyse non terminée");
        }
        let sa = media.syntax_analysis().unwrap();
        sa.check().unwrap();
        assert_eq!(sa.wait(WAIT), Some(RunStatus::Complete), "{name}");
        let after = lane_reads(store);
        assert_eq!(
            after[..2],
            before[..2],
            "{name} : lectures hors de la voie des analyses"
        );
        assert!(
            after[2] > before[2],
            "{name} : aucune lecture en base ({after:?})"
        );
    }
}

/// Constructeurs de bas niveau : défaut `IndexOnly`, aligné sur le registre (report M4) ; aucun
/// message de syntaxe sur un fichier fautif, l'index reste complet.
#[test]
fn low_level_defaults_index_only() {
    assert_eq!(ma_es::SyntaxLevel::default(), ma_es::SyntaxLevel::IndexOnly);
    assert_eq!(
        ma_ts::IndexOptions::default().syntax,
        ma_es::SyntaxLevel::IndexOnly
    );
    let (file, format, start) = ma_ts::probe(&corpus_file("syn_ts_sps_reserved")).unwrap();
    let s = store();
    let mut ts = ma_ts::TsFile::start(file, format, start, Arc::clone(&s));
    ts.join().unwrap();
    assert!(ts.index().progress().complete);
    assert_eq!(syntax_messages(&s), []);
    let s = store();
    let es = corpus_file(ES[0].0);
    let mut f = EsFile::start(
        ma_io::Source::File(FileSource::open(&es).unwrap()),
        ES[0].1,
        Arc::clone(&s),
    );
    f.join().unwrap();
    assert_eq!(s.run_info(RunKind::Syntax).unwrap(), None);
}

/// `frame_on` et `data_on` (export d'une vue) : mêmes réponses que `frame` et `data`, jeux de
/// paramètres lus sur la voie donnée, jamais sur la voie des requêtes.
#[test]
fn frame_and_data_on_read_their_sets_on_the_given_lane() {
    let (media, syn) = opened("es_h264");
    let store = media.store();
    let n = 3;
    let screen = (
        format!("{:?}", frame(&syn, n)),
        format!("{:?}", data(&syn, n)),
    );
    let query = store.lane_reads(ReadLane::Query);
    let analysis = store.lane_reads(ReadLane::Analysis);
    let f = syn.frame_on(ReadLane::Analysis, n, &|| false).unwrap();
    let d = syn.data_on(ReadLane::Analysis, n, &|| false).unwrap();
    assert_eq!(store.lane_reads(ReadLane::Query), query);
    assert!(store.lane_reads(ReadLane::Analysis) >= analysis + 2);
    assert_eq!((format!("{f:?}"), format!("{d:?}")), screen);
}

/// Lecteur des passes de fond compté (enveloppe de `OpenOptions::background_reader`).
struct CountedReader {
    inner: Arc<dyn ma_io::ReadAt>,
    reads: Arc<std::sync::atomic::AtomicU64>,
}

impl ma_io::ReadAt for CountedReader {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, ma_io::IoError> {
        self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner.read_at(offset, buf)
    }
}

/// Média `path` ouvert par un registre dont le lecteur des passes de fond est compté ; indexé
/// entièrement.
fn opened_counted(path: &Path) -> (Box<dyn MediaFile>, Arc<std::sync::atomic::AtomicU64>) {
    let reads = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let r = Arc::clone(&reads);
    let reg = Registry::mvp_opts(OpenOptions {
        background_reader: Some(Arc::new(move |inner: Arc<dyn ma_io::ReadAt>| {
            Arc::new(CountedReader {
                inner,
                reads: Arc::clone(&r),
            }) as Arc<dyn ma_io::ReadAt>
        })),
        ..OpenOptions::default()
    });
    let ws = Arc::new(Workspace::temporary().unwrap());
    let media = reg
        .open(
            Location::File(path.to_path_buf()),
            Arc::new(FsResolver),
            &ws,
            StoreOptions::default(),
        )
        .unwrap();
    let t0 = Instant::now();
    while !media.progress().complete {
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "indexation trop longue"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    (media, reads)
}

/// Accès de fond (export d'une vue) : mêmes arbres et données que l'accès de l'écran, octets lus
/// par le lecteur des passes de fond, jamais par le cache de navigation, positions des entrées
/// jamais sur la voie de navigation de la base ; TS et ES brut.
#[test]
fn background_access_never_reads_through_the_navigation_cache() {
    for name in ["ts_ref", "es_h264"] {
        let (media, reads) = opened_counted(&corpus_file(name));
        let video = media.videos()[0].id;
        let screen = media.syntax(video).unwrap();
        let bg = media.syntax_background(video).expect("accès de fond");
        assert!(media.syntax_background(video + 1_000).is_none());
        let n = 3;
        let expected = (
            format!("{:?}", frame(&screen, n)),
            format!("{:?}", data(&screen, n)),
        );
        let mut au = Vec::new();
        screen.au(n, &mut au).unwrap();
        let store = media.store();
        let nav = screen.nav_io_stats();
        let nav_lane = store.lane_reads(ReadLane::Nav);
        let wrapped = reads.load(std::sync::atomic::Ordering::SeqCst);
        let got = (
            format!(
                "{:?}",
                bg.frame_on(ReadLane::Analysis, n, &|| false).unwrap()
            ),
            format!(
                "{:?}",
                bg.data_on(ReadLane::Analysis, n, &|| false).unwrap()
            ),
        );
        let mut bg_au = Vec::new();
        bg.au(n, &mut bg_au).unwrap();
        assert_eq!(got, expected, "{name}");
        assert_eq!(bg_au, au, "{name}");
        assert_eq!(
            screen.nav_io_stats(),
            nav,
            "{name} : cache de navigation lu"
        );
        assert_eq!(bg.nav_io_stats(), nav, "{name} : cache partagé");
        assert_eq!(
            store.lane_reads(ReadLane::Nav),
            nav_lane,
            "{name} : voie de navigation lue"
        );
        assert!(
            reads.load(std::sync::atomic::Ordering::SeqCst) > wrapped,
            "{name} : lecteur des passes de fond jamais lu"
        );
    }
}

/// Le parcours de POC d'un accès de fond est le sien : tenu au milieu de son parcours, il ne
/// retient pas une demande de l'écran ; fini, il ne remplace pas le parcours gardé par l'écran.
#[test]
fn background_walk_neither_blocks_nor_replaces_the_screen_walk() {
    let dir = tempfile::tempdir().unwrap();
    let data_stream = avc::stream(6_000, |i| {
        if i == 0 {
            vec![avc::sps(77, 1, 20, 15, 0), avc::pps(None)]
        } else {
            vec![]
        }
    });
    let (media, _) = opened_counted(&write_temp(&dir, "long.h264", &data_stream));
    let video = media.videos()[0].id;
    let screen = media.syntax(video).unwrap();
    let bg = media.syntax_background(video).unwrap();
    assert_eq!(data(&screen, 100).poc, Some(200));
    let (held_tx, held) = std::sync::mpsc::channel();
    let (release, release_rx) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|scope| {
        let bg = &bg;
        let walking = scope.spawn(move || {
            // Tenu à la 100e consultation de l'annulation : en plein balayage des points de
            // reprise, sous le verrou du parcours de l'accès de fond.
            let calls = std::cell::Cell::new(0u32);
            let cancel = || {
                calls.set(calls.get() + 1);
                if calls.get() == 100 {
                    held_tx.send(()).unwrap();
                    release_rx.recv_timeout(Duration::from_secs(30)).unwrap();
                }
                false
            };
            bg.data_on(ReadLane::Analysis, 4_000, &cancel)
                .map(|d| d.poc)
        });
        held.recv_timeout(Duration::from_secs(30))
            .expect("parcours de fond jamais tenu");
        let (tx, rx) = std::sync::mpsc::channel();
        let screen2 = Arc::clone(&screen);
        let asked = scope.spawn(move || {
            let before = screen2.au_reads();
            let poc = data(&screen2, 101).poc;
            tx.send((poc, screen2.au_reads() - before)).unwrap();
        });
        let (poc, reads) = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("demande de l'écran retenue par le parcours de fond");
        assert_eq!((poc, reads), (Some(202), 1), "parcours de l'écran repris");
        asked.join().unwrap();
        release.send(()).unwrap();
        assert_eq!(walking.join().unwrap().unwrap(), Some(8_000));
    });
    let before = screen.au_reads();
    assert_eq!(data(&screen, 102).poc, Some(204));
    assert_eq!(
        screen.au_reads() - before,
        1,
        "parcours gardé par l'écran remplacé"
    );
}

/// Une requête lit la position de son entrée en base une seule fois (revue de la Tâche 5 : lue
/// pour les octets, pour l'état endommagé et pour le partage des jeux) : voie de la navigation
/// pour l'écran, voie des analyses pour un accès de fond ; TS et ES brut. Entrée 0 : elle porte
/// des jeux (partage par position).
#[test]
fn a_request_reads_its_entry_position_once() {
    for name in ["ts_ref", "es_h264"] {
        let (media, syn) = opened(name);
        let video = media.videos()[0].id;
        let store = Arc::clone(media.store());
        let background = media.syntax_background(video).unwrap();
        for (access, lane) in [(&syn, ReadLane::Nav), (&background, ReadLane::Analysis)] {
            let reads = || store.lane_reads(lane);
            let before = reads();
            let f = frame(access, 0);
            assert_ne!(f.au.len(), 0);
            assert_eq!(reads() - before, 1, "{name}, {lane:?} : frame");
            // Parcours de POC sur la seule entrée 0 (point de reprise) : sa position n'est pas
            // relue.
            let before = reads();
            assert!(data(access, 0).seq.is_some());
            assert_eq!(reads() - before, 1, "{name}, {lane:?} : data");
        }
    }
}

/// Revue finale du lot fix/dette-post-m5 : une erreur de la base sur la lecture du détail de
/// l'entrée reste `SyntaxError::Store` pour l'arbre et la taille de séquence (une erreur de la
/// base n'est pas une erreur d'E/S du fichier) ; la lecture des octets seule la rend en
/// `Read`, comme la source.
#[test]
fn store_error_on_the_entry_detail_stays_a_store_error() {
    let (file, syn) = es_file(&corpus_file("es_h264"), Codec::H264);
    file.store().discard();
    let got = syn.frame(0, &|| false);
    assert!(
        matches!(got, Err(SyntaxError::Store(StoreError::Discarded))),
        "{got:?}"
    );
    let mut au = Vec::new();
    let read = syn.au(0, &mut au);
    assert!(
        matches!(read, Err(ma_core::AuReadError::Discarded)),
        "{read:?}"
    );
}

// ------------------------------------------------------------ Colonne d'interprétation

/// Champs à valeur énumérée des trois normes (VUI, SEI, en-têtes), et champs dérivés écrits
/// avec leur unité : tous doivent avoir une interprétation là où ils sont lus.
const NAMED_FIELDS: [&str; 33] = [
    "nal_unit_type",
    "last_payload_type_byte",
    "aspect_ratio_idc",
    "video_format",
    "colour_primaries",
    "transfer_characteristics",
    "matrix_coefficients",
    "matrix_coeffs",
    "chroma_sample_loc_type_top_field",
    "chroma_sample_loc_type_bottom_field",
    "chroma_format_idc",
    "pic_struct",
    "source_scan_type",
    "ct_type",
    "counting_type",
    "hash_type",
    "preferred_transfer_characteristics",
    "active_format",
    "cc_type",
    "display_primaries_x",
    "display_primaries_y",
    "white_point_x",
    "white_point_y",
    "max_display_mastering_luminance",
    "min_display_mastering_luminance",
    "max_content_light_level",
    "max_pic_average_light_level",
    "aspect_ratio_information",
    "frame_rate_code",
    "profile_and_level_indication",
    "chroma_format",
    "picture_structure",
    "picture_coding_type",
];

#[ma_trace::covers("SYN.INTERP.01")]
#[test]
fn every_enumerated_field_named() {
    for (name, expected) in [
        (
            "hevc_hdr10",
            &[
                "colour_primaries",
                "transfer_characteristics",
                "matrix_coeffs",
                "max_display_mastering_luminance",
                "max_content_light_level",
            ][..],
        ),
        ("h264_1080i_mbaff", &["pic_struct"][..]),
        (
            "mpeg2_576i_closed",
            &[
                "aspect_ratio_information",
                "profile_and_level_indication",
                "picture_structure",
            ][..],
        ),
    ] {
        let (_media, syn) = opened(name);
        let mut seen = std::collections::BTreeSet::new();
        for n in 0..30 {
            let f = frame(&syn, n);
            let trees = f
                .syntax
                .active
                .iter()
                .flat_map(|a| &a.trees)
                .chain(f.syntax.units.iter().map(|u| &u.tree));
            for node in trees.flat_map(|t| &t.nodes) {
                if node.value.is_none() || !NAMED_FIELDS.contains(&node.name) {
                    continue;
                }
                assert!(
                    node.interp.is_some(),
                    "{name}, image {n} : {} sans interprétation",
                    node.name
                );
                seen.insert(node.name);
            }
        }
        for field in expected {
            assert!(seen.contains(field), "{name} : {field} non lu ({seen:?})");
        }
    }
}

// --- Séquences et faits (M8e, T5) --------------------------------------------------------

/// Bornes (1re et dernière image) des séquences, rangs vérifiés.
fn ranges(syn: &SyntaxAccess) -> Vec<(u32, u32)> {
    let s = syn.sequences(&|| false).unwrap();
    assert!(!s.truncated);
    s.list
        .iter()
        .enumerate()
        .map(|(i, q)| {
            assert_eq!(q.index as usize, i);
            (q.first, q.last)
        })
        .collect()
}

/// Ouvre un ES H.264 fait des images `images`, chacune ses unités.
fn avc_images(dir: &tempfile::TempDir, images: &[Vec<Vec<u8>>]) -> (EsFile, SyntaxAccess) {
    let data = avc::es(&images.concat());
    let (f, syn) = es_file(&write_temp(dir, "seq.h264", &data), Codec::H264);
    assert_eq!(syn.stats().unwrap().frames as usize, images.len());
    (f, syn)
}

/// PPS 0 et 1 cités tour à tour, puis PPS 0 redéfini à chaque IDR : une seule séquence.
#[ma_trace::covers("SHEET.SEQ.01")]
#[test]
fn alternating_pps_single_sequence() {
    let dir = tempfile::tempdir().unwrap();
    let mut images = vec![vec![
        avc::sps_id(0, 20),
        avc::pps_id(0, 0, 0),
        avc::pps_id(1, 0, 3),
        avc::slice_pps(true, 0, 0, 0),
    ]];
    images.extend((1..10).map(|i| vec![avc::slice_pps(false, i, 0, u32::from(i % 2 == 1))]));
    images.extend((1..5).map(|q| vec![avc::pps_id(0, 0, q), avc::slice_pps(true, 0, 0, 0)]));
    let (_f, syn) = avc_images(&dir, &images);
    let reads = syn.au_reads();
    assert_eq!(ranges(&syn), [(0, 13)]);
    assert_eq!(syn.au_reads(), reads, "les jeux en base suffisent");
}

/// SPS répété à l'identique à chaque IDR : une séquence. Le corpus à une séquence en rend une.
#[ma_trace::covers("SHEET.SEQ.01")]
#[test]
fn repeated_sps_single_sequence() {
    let dir = tempfile::tempdir().unwrap();
    let data = avc::stream(30, |i| match i % 10 {
        0 => vec![avc::sps(77, 1, 20, 15, 0), avc::pps(None)],
        _ => vec![],
    });
    let (_f, syn) = es_file(&write_temp(&dir, "rep.h264", &data), Codec::H264);
    assert_eq!(ranges(&syn), [(0, 29)]);
    for name in ["es_hevc", "es_mpeg2", "h264_720p_closed", "mp4_hevc"] {
        let (_m, syn) = opened(name);
        let frames = syn.stats().unwrap().frames;
        assert_eq!(ranges(&syn), [(0, frames - 1)], "{name}");
    }
}

/// Deux séquences : bornes là où la taille des images change, faits de chacune.
#[ma_trace::covers("SHEET.SEQ.01", "SHEET.FACT.01")]
#[test]
fn two_sequences_ranges() {
    for name in ["h264_two_sequences", "h264_size_change"] {
        let (_m, syn) = opened(name);
        let frames = syn.stats().unwrap().frames;
        let size = |n| {
            let s = data(&syn, n).seq.unwrap();
            (s.width, s.height)
        };
        let sizes: Vec<_> = (0..frames).map(size).collect();
        let cut = (1..frames)
            .find(|&n| sizes[n as usize] != sizes[n as usize - 1])
            .unwrap();
        assert_eq!(ranges(&syn), [(0, cut - 1), (cut, frames - 1)], "{name}");
        for (seq, at) in [(0, 0), (1, cut)] {
            let f = syn.facts(seq, &|| false).unwrap().expect("faits");
            assert_eq!(Some(f.seq), data(&syn, at).seq, "{name}, séquence {seq}");
        }
        assert!(matches!(
            syn.facts(2, &|| false),
            Err(SyntaxError::UnknownFrame)
        ));
    }
}

/// Deux SPS d'identifiants différents : le SPS actif est celui que cite la 1re tranche, même
/// quand aucun jeu n'est renvoyé.
#[ma_trace::covers("SHEET.SEQ.01")]
#[test]
fn active_sps_follows_the_slice() {
    let dir = tempfile::tempdir().unwrap();
    let mut images = vec![vec![
        avc::sps_id(0, 20),
        avc::sps_id(1, 40),
        avc::pps_id(0, 0, 0),
        avc::pps_id(1, 1, 0),
        avc::slice_pps(true, 0, 0, 0),
    ]];
    // IDR à 5 (SPS 1), 10 (SPS 1), 15 (SPS 0) ; le SPS 1 est redéfini à 17, sans être actif avant 20.
    for i in 1..25u64 {
        let pps = u32::from((5..15).contains(&i) || i >= 20);
        let slice = avc::slice_pps(i % 5 == 0, i % 5, 0, pps);
        images.push(if i == 17 {
            vec![avc::sps_id(1, 60), slice]
        } else {
            vec![slice]
        });
    }
    let (_f, syn) = avc_images(&dir, &images);
    assert_eq!(ranges(&syn), [(0, 4), (5, 14), (15, 19), (20, 24)]);
    let width = |s| syn.facts(s, &|| false).unwrap().unwrap().seq.width;
    assert_eq!([0, 1, 2, 3].map(width), [320, 640, 320, 960]);
    // Résultat gardé : aucune entrée relue.
    let reads = syn.au_reads();
    assert_eq!(ranges(&syn).len(), 4);
    assert_eq!(syn.au_reads(), reads);
}

/// Au-delà de `MAX_SEQUENCES`, la dernière séquence absorbe le reste et la coupe est dite ;
/// l'annulation rend la main.
#[ma_trace::covers("SHEET.SEQ.01")]
#[test]
fn sequences_are_bounded_and_cancellable() {
    let max = u32::try_from(ma_core::facts::MAX_SEQUENCES).unwrap();
    let dir = tempfile::tempdir().unwrap();
    for (n, truncated) in [(max, false), (max + 50, true)] {
        let images: Vec<_> = (0..n)
            .map(|i| {
                vec![
                    avc::sps_id(0, 20 + i % 2),
                    avc::pps_id(0, 0, 0),
                    avc::slice(true, 0, 0),
                ]
            })
            .collect();
        let (_f, syn) = avc_images(&dir, &images);
        let calls = std::cell::Cell::new(0);
        let late = || {
            calls.set(calls.get() + 1);
            calls.get() > 3
        };
        assert!(matches!(syn.sequences(&late), Err(SyntaxError::Cancelled)));
        let s = syn.sequences(&|| false).unwrap();
        assert_eq!((s.list.len(), s.truncated), (max as usize, truncated));
        let last = s.list.last().unwrap();
        assert_eq!((last.first, last.last), (max - 1, n - 1));
    }
}

/// Images d'avant le 1er SPS : d'aucune séquence.
#[ma_trace::covers("SHEET.SEQ.01")]
#[test]
fn images_before_the_first_sps_have_no_sequence() {
    let dir = tempfile::tempdir().unwrap();
    let mut images: Vec<_> = (1..4).map(|i| vec![avc::slice(false, i, 0)]).collect();
    images.push(vec![
        avc::sps_id(0, 20),
        avc::pps_id(0, 0, 0),
        avc::slice(true, 0, 0),
    ]);
    images.push(vec![avc::slice(false, 1, 0)]);
    let (_f, syn) = avc_images(&dir, &images);
    assert_eq!(ranges(&syn), [(3, 4)]);
    let (_f, syn) = avc_images(&dir, &images[..3]);
    assert_eq!(ranges(&syn), []);
}

/// ES brut HEVC codé en trames : une entrée par trame, 50 par seconde ; la durée n'est pas
/// doublée par la cadence affichée (25).
#[ma_trace::covers("SYN.HEVC.FIELD.01")]
#[test]
fn hevc_field_es_duration() {
    let dir = tempfile::tempdir().unwrap();
    for (name, per_second) in [
        ("hevc_interlaced_fields", 50),
        ("hevc_interlaced_frames", 25),
    ] {
        let es = ma_testkit::ffmpeg_es(&corpus_file(name));
        let (_f, syn) = es_file(&write_temp(&dir, "i.hevc", &es), Codec::Hevc);
        let stats = syn.stats().unwrap();
        let want = i64::from(stats.frames) * 90_000 / per_second;
        assert_eq!(stats.duration, Some(want), "{name}");
        let f = syn.facts(0, &|| false).unwrap().unwrap();
        assert_eq!(ratio(f.seq.frame_rate), Some((25, 1)), "{name}");
        // Même durée que le TS, dont les PTS sont ceux du flux.
        let (_m, ts) = opened(name);
        assert_eq!(ts.stats().unwrap().duration, Some(want), "{name}");
    }
}

#[ma_trace::covers("SYN.INTERP.01")]
#[test]
fn cropped_size_only_when_cropping() {
    for (name, expected) in [
        ("h264_720p_closed", None),
        ("hevc_hdr10", None),
        ("h264_1080p_crop_top", Some([1920, 1080, 0, 0])),
    ] {
        let (_media, syn) = opened(name);
        let f = frame(&syn, 0);
        let found: Vec<[i64; 4]> = f
            .syntax
            .active
            .iter()
            .flat_map(|a| &a.trees)
            .flat_map(|t| &t.nodes)
            .filter_map(|n| match n.interp? {
                Interp::Msg(l) if l.id == "syn-cropped-size" => Some(l.args),
                _ => None,
            })
            .collect();
        assert_eq!(found, Vec::from_iter(expected), "{name}");
    }
}

/// MP4 d'une piste HEVC de 25 images par seconde, dans l'entrée `entry`.
fn hevc_mp4(entry: SampleEntrySpec, samples: Vec<SampleSpec>) -> Vec<u8> {
    build(&Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"hvc1"])),
        movie_timescale: 1000,
        tracks: vec![TrackSpec {
            track_id: 1,
            handler: *b"vide",
            timescale: 90_000,
            language: *b"und",
            entries: vec![entry],
            samples,
            edits: Vec::new(),
            length_size: 4,
        }],
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    })
}

/// Métadonnées HDR d'un MP4 : une vidéo PQ dont les images ne portent aucun SEI est HDR10 si son
/// `hvcC` ou ses boîtes `mdcv` et `clli` le disent, Dolby Vision si sa boîte `dvcC` le dit.
#[ma_trace::covers("SHEET.HDR.01", "SHEET.FACT.01")]
#[test]
fn mp4_container_hdr_reaches_the_facts() {
    let dir = tempfile::tempdir().unwrap();
    let es = ma_testkit::ffmpeg_es(&corpus_file("hevc_pq_bare"));
    let (config, samples) = es_samples(&es, Codec::Hevc, 4, 3600);
    let facts = |config: Vec<u8>, extra: Vec<(&[u8; 4], Vec<u8>)>| {
        let entry = SampleEntrySpec::With {
            inner: Box::new(SampleEntrySpec::Hvc {
                config,
                width: 1280,
                height: 720,
            }),
            extra: extra
                .into_iter()
                .map(|(kind, body)| {
                    let mut b = BoxBuf::new(*kind);
                    b.bytes(&body);
                    b.finish()
                })
                .collect(),
        };
        let path = write_temp(&dir, "hdr.mp4", &hevc_mp4(entry, samples.clone()));
        let (m, syn) = opened_path(&path, Duration::from_secs(60));
        let f = syn.facts(0, &|| false).unwrap().unwrap();
        m.close();
        let light = f.content_light.map(|c| (c.max_cll, c.max_fall));
        let source = f.source(FactId::ContentLight).map(|s| s.unit);
        assert_eq!(f.random_access, None);
        (f.hdr.unwrap(), f.mastering.is_some(), light, source)
    };
    assert_eq!(
        facts(config.clone(), vec![]),
        (HdrNature::Pq, false, None, None)
    );
    // Boîtes : volume de mastering (24 octets), niveaux de lumière.
    let boxes = vec![(b"mdcv", vec![1; 24]), (b"clli", vec![1, 0xF4, 0, 200])];
    let light = Some((500, 200));
    assert_eq!(
        facts(config.clone(), boxes.clone()),
        (HdrNature::Hdr10, true, light, Some(FactUnit::Container))
    );
    // `hvcC` avec un tableau de SEI préfixes (niveaux de lumière) : avant les boîtes.
    let sei = [39 << 1, 1, 144, 4, 3, 0xE8, 1, 0x90, 0x80];
    let mut with_sei = config.clone();
    with_sei[22] += 1;
    with_sei.extend([0xA7, 0, 1, 0, u8::try_from(sei.len()).unwrap()]);
    with_sei.extend(sei);
    let light = Some((1000, 400));
    assert_eq!(
        facts(with_sei, boxes),
        (HdrNature::Hdr10, true, light, Some(FactUnit::Sei(144)))
    );
    let dvcc = vec![1, 0, 8 << 1, 0x35, 0x10];
    let dovi = HdrNature::DolbyVision { profile: Some(8) };
    assert_eq!(facts(config, vec![(b"dvcC", dvcc)]).0, dovi);
}

/// TS : l'indicateur d'accès aléatoire de la 1re image et la configuration Dolby Vision de la PMT
/// passent dans les faits ; une vidéo Dolby Vision déclarée en données privées (`stream_type`
/// 0x06, sans couche de base compatible) est analysée en HEVC.
#[ma_trace::covers("SHEET.FACT.01", "SYN.DOVI.01")]
#[test]
fn ts_declarations_reach_the_facts() {
    use ma_ts::testutil::{descriptor, pmt, replace_psi};
    let dir = tempfile::tempdir().unwrap();
    let path = corpus_file("hevc_pq_bare");
    let read = |path: &Path| {
        let (m, syn) = opened_path(path, Duration::from_secs(60));
        let f = syn.facts(0, &|| false).unwrap().unwrap();
        let n = m.source(m.videos()[0].id).unwrap().len();
        m.close();
        (f.codec(), f.hdr.unwrap(), f.random_access, n)
    };
    let (codec, hdr, rai, n) = read(&path);
    assert_eq!((codec, hdr, rai), (Codec::Hevc, HdrNature::Pq, Some(true)));
    let st = TsAuSource::open(&path).unwrap().index().structure();
    let p = &st.programs[0];
    let pid = p.streams[0].pid;
    let ts = std::fs::read(&path).unwrap();
    let with = |stream_type, desc: &[u8]| {
        let section = pmt(p.number, 1, pid, &[], &[(stream_type, pid, desc)]);
        let data = replace_psi(&ts, p.pmt_pid, &[section]).unwrap();
        read(&write_temp(&dir, "dovi.ts", &data))
    };
    let dovi = |profile| HdrNature::DolbyVision {
        profile: Some(profile),
    };
    let config = |profile: u8, compat| descriptor(0xB0, &[1, 0, profile << 1, 0x35, compat]);
    let want = |profile| (Codec::Hevc, dovi(profile), Some(true), n);
    assert_eq!(with(0x24, &config(8, 0x1F)), want(8));
    let private = [descriptor(0x05, b"DOVI"), config(5, 0x0F)].concat();
    assert_eq!(with(0x06, &private), want(5));
}

/// Points de reprise HEVC d'un ES brut et d'un MP4 : même fenêtre (24 images) que celle du TS.
#[ma_trace::covers("SYN.HEVC.RECOVERY.01")]
#[test]
fn hevc_recovery_in_es_and_mp4() {
    let dir = tempfile::tempdir().unwrap();
    let es = ma_testkit::ffmpeg_es(&corpus_file("hevc_recovery"));
    let (config, samples) = es_samples(&es, Codec::Hevc, 4, 3600);
    let entry = SampleEntrySpec::Hvc {
        config,
        width: 640,
        height: 360,
    };
    let es_path = write_temp(&dir, "r.hevc", &es);
    let mp4_path = write_temp(&dir, "r.mp4", &hevc_mp4(entry, samples));
    for path in [es_path, mp4_path] {
        let (m, _syn) = opened_path(&path, Duration::from_secs(60));
        let au = m.source(m.videos()[0].id).unwrap();
        assert_eq!(au.len(), 100);
        let raps: Vec<(u32, RapKind)> = (0..100)
            .map(|d| (d, au.entry(d).unwrap().rap))
            .filter(|(_, r)| *r != RapKind::None)
            .collect();
        let recovery = RapKind::Recovery {
            pres_span: 24,
            broken_link: false,
            exact: false,
        };
        assert_eq!(raps.len(), 4, "{}", path.display());
        for (i, d) in [(1, 25), (2, 50), (3, 75)] {
            assert_eq!(raps[i], (d, recovery), "{}", path.display());
        }
        m.close();
    }
}

/// MP4 `hev1`, jeux du flux dans l'image 0 : ceux du `hvcC`, peut-être périmés, ne sont jamais
/// écrits devant un point de reprise HEVC approché, qui se lit au milieu d'un décodage commencé
/// plus tôt ; ils le sont devant un point exact, où le décodage peut démarrer.
#[ma_trace::covers("SYN.HEVC.RECOVERY.01")]
#[test]
fn mp4_sets_are_inserted_only_at_an_exact_hevc_recovery_point() {
    const SETS: [u8; 3] = [32, 33, 34];
    let dir = tempfile::tempdir().unwrap();
    let es = ma_testkit::ffmpeg_es(&corpus_file("hevc_recovery"));
    let (config, mut samples) = es_samples(&es, Codec::Hevc, 4, 3600);
    let mut head = Vec::new();
    for (_, nal) in annexb_units(&es, true) {
        if SETS.contains(&(nal[0] >> 1 & 0x3F)) && head.len() < 4096 {
            head.extend(u32::try_from(nal.len()).unwrap().to_be_bytes());
            head.extend_from_slice(nal);
        }
    }
    assert!(head.len() > 3 * 4, "jeux absents du flux");
    samples[0].data.splice(..0, head);
    assert!(!samples[25].sync);
    let sei = [39 << 1, 1, 6, 2, 0x06];
    let read = |samples: Vec<SampleSpec>| {
        let entry = SampleEntrySpec::Hvc {
            config: config.clone(),
            width: 640,
            height: 360,
        };
        let mut mp4 = hevc_mp4(entry, samples);
        for at in 0..mp4.len() - 4 {
            if &mp4[at..at + 4] == b"hvc1" {
                mp4[at..at + 4].copy_from_slice(b"hev1");
            }
        }
        let (m, _syn) = opened_path(&write_temp(&dir, "hev1.mp4", &mp4), Duration::from_secs(60));
        let au = m.source(m.videos()[0].id).unwrap();
        let mut buf = Vec::new();
        au.read_au(25, &mut buf).unwrap();
        let sets: Vec<u8> = annexb_units(&buf, true)
            .iter()
            .map(|(_, nal)| nal[0] >> 1 & 0x3F)
            .filter(|t| SETS.contains(t))
            .collect();
        let rap = au.entry(25).unwrap().rap;
        m.close();
        (rap, sets)
    };
    let recovery = |exact| RapKind::Recovery {
        pres_span: 24,
        broken_link: false,
        exact,
    };
    assert_eq!(read(samples.clone()), (recovery(false), vec![]));
    let data = &mut samples[25].data;
    let at = data.windows(5).position(|w| w == sei).expect("SEI") + 5;
    data[at] |= 0x10;
    assert_eq!(read(samples), (recovery(true), SETS.to_vec()));
}

/// Fin de séquence d'un ES brut : celle de l'image qui la porte.
#[test]
fn es_ends_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let es = ma_testkit::ffmpeg_es(&corpus_file("h264_eos_middle"));
    let (f, _syn) = es_file(&write_temp(&dir, "eos.h264", &es), Codec::H264);
    let ends: Vec<u32> = (0..50)
        .filter(|&d| f.index().au(d).unwrap().unwrap().ends.end_of_seq)
        .collect();
    assert_eq!(ends, [24]);
}
