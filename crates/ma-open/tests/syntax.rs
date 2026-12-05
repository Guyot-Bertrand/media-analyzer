//! Arbres syntaxiques d'une image à la demande (`SyntaxAccess`) : jeux de paramètres en vigueur
//! (arbre de gauche), unités de l'image dans l'ordre du flux (arbre de droite), correspondance
//! bits/octets ; pour un TS et pour un ES brut.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ma_bits::{End, UnitTree, Value, rbsp};
use ma_core::{AuSource, Codec, Family, ParamKind};
use ma_es::AuUnit;
use ma_io::FileSource;
use ma_open::{
    ES_TRACK, EsFile, FrameSyntax, FsResolver, Location, MediaFile, Registry, SyntaxAccess,
    SyntaxError,
};
use ma_store::{MessageFilter, PageFrom, Store, StoreOptions, Workspace};
use ma_testkit::{annexb_units, corpus_file, parse_trace};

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
    let mut f = EsFile::start(FileSource::open(path).unwrap(), codec, store());
    f.join().unwrap();
    let syn = f.syntax();
    (f, syn)
}

/// Média du corpus ouvert par le registre, indexé entièrement, et l'accès à la syntaxe de sa
/// 1re vidéo.
fn opened(name: &str) -> (Box<dyn MediaFile>, Arc<SyntaxAccess>) {
    let ws = Arc::new(Workspace::temporary().unwrap());
    let media = Registry::mvp()
        .open(
            Location::File(corpus_file(name)),
            Arc::new(FsResolver),
            &ws,
            StoreOptions::default(),
        )
        .unwrap();
    let t0 = Instant::now();
    while !media.progress().complete {
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "{name} : indexation trop longue"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let video = media.videos()[0].id;
    assert!(media.syntax(video + 1).is_none());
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
    syn.frame(n).unwrap_or_else(|e| panic!("image {n} : {e:?}"))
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
        w.u(1, 0);
        nal(0x67, w)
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
        let mut w = BitWriter::new();
        w.ue(first_mb);
        w.ue(if idr { 7 } else { 5 });
        w.ue(0);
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
    assert!(syn.frame(2).is_ok());
    assert!(matches!(syn.frame(3), Err(SyntaxError::UnknownFrame)));
    assert!(matches!(
        syn.frame(u32::MAX),
        Err(SyntaxError::UnknownFrame)
    ));
    assert_eq!(u32::from(ES_TRACK), 0);
}
