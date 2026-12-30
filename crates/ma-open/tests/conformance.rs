//! Passe de conformité vidéo (M8e) : messages et verdicts d'un TS et d'un ES brut, ordre des vidéos,
//! annulation et reprise, entrées illisibles.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ma_bits::{BitWriter, escape};
use ma_core::facts::{FactId, MAX_SEQUENCES};
use ma_core::{Family, Integrity, LostWhy, Param, Severity};
use ma_open::{
    CheckOptions, CheckState, Enabled, FactsQuality, FsResolver, Gap, Launch, Location, MediaFile,
    OpenError, OpenOptions, Registry, SubFamily, SyntaxAnalysis,
};
use ma_store::{
    MessageFilter, PageFrom, RunStatus, Store, StoreOptions, StoredMessage, VerdictRow, Workspace,
};
use ma_testkit::cut::{cut_before, drop_packets, first_pmt_after, picture_map};
use ma_testkit::tstd_mux::VIDEO_PID;
use ma_testkit::{all, corpus_file, corpus_file_if_present, ffmpeg_es};
use ma_trace::covers;

const WAIT: Duration = Duration::from_secs(120);

// ------------------------------------------------------------------ H.264 fabriqué

fn nal(header: u8, w: BitWriter) -> Vec<u8> {
    let mut v = vec![0, 0, 0, 1, header];
    v.extend(escape(&w.finish()));
    v
}

/// SPS 0, Main au niveau 4, `width_mbs` × 8 macroblocs ; PPS 0, CAVLC.
fn sets(width_mbs: u32) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(24, 0x4D_00_28);
    w.ue(0);
    w.ue(0); // log2_max_frame_num_minus4
    w.ue(0); // pic_order_cnt_type
    w.ue(2); // log2_max_pic_order_cnt_lsb_minus4
    w.ue(1);
    w.u(1, 0);
    w.ue(width_mbs - 1);
    w.ue(7);
    w.u(2, 0b11); // frame_mbs_only_flag, direct_8x8_inference_flag
    w.u(2, 0); // rognage, VUI
    let sps = nal(0x67, w);
    let mut w = BitWriter::new();
    w.ue(0);
    w.ue(0);
    w.u(2, 0);
    w.ue(0);
    w.ue(0);
    w.ue(0);
    w.u(3, 0);
    w.se(0);
    w.se(0);
    w.se(0);
    w.u(3, 0b100); // deblocking_filter_control_present_flag
    [sps, nal(0x68, w)].concat()
}

/// Tranche : IDR de type I, sinon P de référence, image `frame` depuis l'IDR.
fn slice(idr: bool, frame: u64) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.ue(0);
    w.ue(if idr { 7 } else { 5 });
    w.ue(0);
    w.u(4, frame % 16);
    if idr {
        w.ue(0);
    }
    w.u(6, (2 * frame) % 64);
    // IDR : dec_ref_pic_marking ; P : num_ref_idx_override, ref_pic_list_modification, marking.
    w.u(if idr { 2 } else { 3 }, 0);
    w.se(0);
    w.ue(1);
    w.u(16, 0xA5A5);
    nal(if idr { 0x65 } else { 0x41 }, w)
}

fn idr(width_mbs: u32) -> Vec<u8> {
    [sets(width_mbs), slice(true, 0)].concat()
}

/// Délimiteur d'access unit.
const AUD: [u8; 6] = [0, 0, 0, 1, 0x09, 0xF0];

/// TS d'une vidéo H.264, monté PES par PES à 25 images par seconde.
struct Mux {
    packets: Vec<[u8; 188]>,
    cc: u8,
    psi: u8,
    pictures: u64,
}

impl Mux {
    const PID: u16 = 0x100;

    fn new() -> Mux {
        let mut m = Mux {
            packets: Vec::new(),
            cc: 0,
            psi: 0,
            pictures: 0,
        };
        m.tables(true);
        m
    }

    /// PAT et PMT ; `video` : la PMT déclare la vidéo (sinon, une piste privée).
    fn tables(&mut self, video: bool) {
        use ma_ts::testutil::{pat, pmt, psi_packets};
        let stream: (u8, u16, &[u8]) = if video {
            (0x1B, Mux::PID, &[])
        } else {
            (0x06, 0x200, &[])
        };
        let table = pmt(1, self.psi, 0x1FFF, &[], &[stream]);
        self.packets
            .extend(psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), self.psi));
        self.packets.extend(psi_packets(0x1000, &table, self.psi));
        self.psi += 1;
    }

    /// Image `au` ; `first` : octets d'ES du 1er paquet. Rend le rang de ce paquet.
    fn picture(&mut self, au: &[u8], first: usize) -> usize {
        use ma_ts::testutil::{pes_bytes, pes_packets};
        let t = 90_000 + self.pictures * 3_600;
        self.pictures += 1;
        let pes = pes_bytes(Some(t + 3_600), Some(t), au);
        let at = self.packets.len();
        let new = pes_packets(Mux::PID, self.cc, &pes, pes.len() - au.len() + first);
        self.cc = self.cc.wrapping_add(u8::try_from(new.len() % 16).unwrap());
        self.packets.extend(new);
        at
    }

    fn bytes(&self) -> Vec<u8> {
        self.packets.concat()
    }
}

// ------------------------------------------------------------------ ouverture

fn write_temp(dir: &tempfile::TempDir, name: &str, data: &[u8]) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, data).unwrap();
    path
}

/// Média ouvert et indexé, contrôle à la demande.
fn open(path: &Path) -> Box<dyn MediaFile> {
    try_open(path).unwrap()
}

fn try_open(path: &Path) -> Result<Box<dyn MediaFile>, OpenError> {
    let ws = Arc::new(Workspace::temporary().unwrap());
    let media = Registry::mvp_opts(OpenOptions {
        syntax: Launch::OnDemand,
        ..OpenOptions::default()
    })
    .open(
        Location::File(path.to_path_buf()),
        Arc::new(FsResolver),
        &ws,
        StoreOptions::default(),
    )?;
    let t0 = Instant::now();
    while !media.progress().complete {
        assert!(t0.elapsed() < Duration::from_secs(600), "indexation");
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(media)
}

fn analysis(media: &dyn MediaFile) -> Arc<SyntaxAnalysis> {
    media.syntax_analysis().unwrap()
}

fn options(enabled: Enabled) -> CheckOptions {
    CheckOptions {
        conformance: Some(enabled),
        first: None,
    }
}

/// Passe entière, puis son analyse.
fn checked(media: &dyn MediaFile, o: CheckOptions) -> u32 {
    let sa = analysis(media);
    let run = sa.check_with(o).unwrap();
    let end = sa.wait(WAIT);
    assert_eq!(end, Some(RunStatus::Complete), "{:?}", sa.failure());
    run
}

fn messages(store: &Store, family: Family) -> Vec<StoredMessage> {
    let f = MessageFilter {
        families: vec![family],
        ..MessageFilter::default()
    };
    let mut all = store.messages(&f, PageFrom::Start, 100_000).unwrap();
    // `Video` porte aussi les messages de l'index (`ts-*`, `es-*`).
    all.retain(|m| family != Family::Video || m.id.starts_with("vid-"));
    all
}

fn uint(m: &StoredMessage, name: &str) -> u64 {
    match m.params.iter().find(|p| p.0 == name) {
        Some((_, Param::UInt(n))) => *n,
        other => panic!("{} : paramètre {name} : {other:?}", m.id),
    }
}

/// 1re vidéo : piste de la base.
fn first_video(media: &dyn MediaFile) -> u32 {
    media.videos()[0].id
}

// ------------------------------------------------------------------ messages et verdicts

/// Chaque entrée fautive du corpus donne exactement les messages de son manifeste, une fois par
/// séquence, avec leur compte dans le verdict ; chaque entrée saine n'en donne aucun.
#[covers("VCONF.RUN.01", "VCONF.CLEAN.01", "SHEET.VERDICT.01")]
#[test]
fn defects_reported_once_per_sequence() {
    let (mut wrong, mut sick, mut clean) = (Vec::new(), 0, 0);
    for e in all() {
        let expects = e.conf_expects();
        let kind = Path::new(&e.file).extension().and_then(|x| x.to_str());
        let ours = matches!(kind, Some("ts" | "h264" | "hevc" | "m2v"));
        if !ours || e.big || (!e.clean && expects.is_empty()) {
            continue;
        }
        let dvb = expects.iter().any(|x| x.id.starts_with("vid-dvb-"));
        let media = open(&corpus_file(&e.name));
        let run = checked(
            media.as_ref(),
            options(Enabled::default().with(SubFamily::Dvb, dvb)),
        );
        let store = media.store();
        let mut got = Vec::new();
        for v in media.videos() {
            let rows = store.verdicts(run, v.id).unwrap();
            for m in messages(store, Family::Video) {
                if m.pid.is_some_and(|p| u32::from(p) != v.id) {
                    continue;
                }
                let of_dvb = m.id.starts_with("vid-dvb-");
                // Le manifeste ne dit rien des autres règles DVB d'un fichier.
                if of_dvb && expects.iter().all(|x| x.id != m.id) {
                    continue;
                }
                let cited: Vec<_> = rows
                    .iter()
                    .filter(|r| r.first_message == Some(m.seq))
                    .collect();
                assert_eq!(cited.len(), 1, "{} : {m:?} {rows:?}", e.name);
                assert_eq!(cited[0].rule, m.id);
                assert_eq!(m.family, Family::Video);
                assert!(m.offset.is_some(), "{m:?}");
                let at = expects.iter().find(|x| x.id == m.id).and_then(|x| x.frame);
                let frame = at.and(m.decode_idx);
                got.push((m.id.clone(), frame, cited[0].count));
            }
        }
        let mut want: Vec<_> = expects
            .iter()
            .map(|x| (x.id.clone(), x.frame, x.count))
            .collect();
        got.sort();
        want.sort();
        if got != want {
            wrong.push(format!("{} : {got:?}, attendu {want:?}", e.name));
        }
        *(if e.clean { &mut clean } else { &mut sick }) += 1;
        media.close();
    }
    println!("{clean} sains, {sick} fautifs");
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(clean >= 20 && sick >= 20, "{clean} {sick}");
}

/// Trois séquences (la dernière égale à la 1re) qui emploient chacune un outil hors de leur profil.
fn three_faulty_sequences(dir: &tempfile::TempDir) -> PathBuf {
    let es: Vec<_> = all()
        .iter()
        .filter(|e| {
            let x = e.conf_expects();
            e.codec == "h264" && x.len() == 1 && x[0].id == "vid-profile-tool"
        })
        .map(|e| ffmpeg_es(&corpus_file(&e.name)))
        .collect();
    let [a, b] = &es[..] else {
        panic!("deux flux H.264 attendus : {}", es.len());
    };
    write_temp(dir, "three.h264", &[&a[..], b, a].concat())
}

/// Sourdine du rapport à 1 message par règle : le verdict des séquences suivantes reste.
#[covers("SHEET.VERDICT.01")]
#[test]
fn verdict_survives_muting() {
    let dir = tempfile::tempdir().unwrap();
    let media = open(&three_faulty_sequences(&dir));
    let store = media.store();
    store.set_mute_after(Some(1));
    let run = checked(media.as_ref(), options(Enabled::default()));
    let kept: Vec<_> = messages(store, Family::Video);
    assert_eq!(
        kept.iter().filter(|m| m.id == "vid-profile-tool").count(),
        1
    );
    let rows = store.verdicts(run, first_video(media.as_ref())).unwrap();
    let tools: Vec<&VerdictRow> = rows
        .iter()
        .filter(|r| r.rule == "vid-profile-tool")
        .collect();
    assert_eq!(tools.iter().map(|r| r.seq).collect::<Vec<_>>(), [0, 1, 2]);
    assert!(tools.iter().all(|r| r.severity == Severity::Error));
    let cited: Vec<_> = tools.iter().map(|r| r.first_message.is_some()).collect();
    assert_eq!(cited, [true, false, false]);
}

/// Une faute de syntaxe dans un champ dont vient un fait donne son verdict à ce fait, sans changer
/// le message ; une faute de structure n'en donne pas.
#[covers("SHEET.VERDICT.01")]
#[test]
fn syntax_faults_reach_the_verdicts() {
    let dir = tempfile::tempdir().unwrap();
    // `reserved_zero_2bits` du SPS à 1.
    let mut es = idr(20);
    es[6] |= 1;
    es.extend(slice(false, 1));
    let media = open(&write_temp(&dir, "reserved.h264", &es));
    let run = checked(media.as_ref(), options(Enabled::default()));
    let syntax = messages(media.store(), Family::Syntax);
    let m = syntax
        .iter()
        .find(|m| m.id == "syn-h264-sps-reserved-zero")
        .unwrap();
    let rows = media
        .store()
        .verdicts(run, first_video(media.as_ref()))
        .unwrap();
    let row = rows.iter().find(|r| r.rule == m.id).unwrap();
    assert_eq!((row.seq, row.fact), (0, Some(FactId::Profile)));
    assert_eq!((row.severity, row.first_message), (m.severity, Some(m.seq)));
}

/// Sans conformité : ni message `vid-*`, ni verdict, et les messages de syntaxe sont les mêmes.
#[covers("VCONF.RUN.01")]
#[test]
fn conformance_off_same_messages_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let mut es = idr(20);
    es[6] |= 1;
    for i in 1..20 {
        es.extend(slice(false, i));
        if i % 5 == 0 {
            es.extend([0, 0, 1, 0x41, 0x80]); // tranche coupée
        }
    }
    let made = write_temp(&dir, "sick.h264", &es);
    let sick = |name: &str| corpus_file(name);
    for path in [made, sick("h264_720p_closed"), sick("mpts_3prog")] {
        let media = open(&path);
        let sa = analysis(media.as_ref());
        let key = |m: &StoredMessage| {
            let at = (m.offset, m.pid, m.decode_idx, m.packet);
            (m.id.clone(), at, format!("{:?}", m.params))
        };
        let run = sa.check().unwrap();
        assert_eq!(sa.wait(WAIT), Some(RunStatus::Complete));
        assert_eq!(sa.conformance(), None);
        let off: Vec<_> = messages(media.store(), Family::Syntax)
            .iter()
            .map(key)
            .collect();
        assert_eq!(messages(media.store(), Family::Video), []);
        for v in media.videos() {
            assert_eq!(media.store().verdicts(run, v.id).unwrap(), []);
            assert_eq!(media.store().unjudged(run, v.id).unwrap(), []);
        }
        checked(media.as_ref(), options(Enabled::default()));
        assert_eq!(sa.conformance(), Some(Enabled::default()));
        let on: Vec<_> = messages(media.store(), Family::Syntax)
            .iter()
            .map(key)
            .collect();
        assert_eq!(on, off, "{}", path.display());
    }
}

/// Une règle que le flux ne permet pas de juger est gardée avec sa raison.
#[covers("SHEET.VERDICT.01")]
#[test]
fn unjudged_rules_are_kept() {
    // ES brut sans cadence : ni niveau de cadence, ni débit.
    let dir = tempfile::tempdir().unwrap();
    let es = [idr(20), slice(false, 1)].concat();
    let media = open(&write_temp(&dir, "short.h264", &es));
    let run = checked(media.as_ref(), options(Enabled::default()));
    let video = first_video(media.as_ref());
    let rows = media.store().unjudged(run, video).unwrap();
    let why = |rule: &str| rows.iter().find(|r| r.rule == rule).map(|r| r.why.as_str());
    assert_eq!(why("vid-level-rate"), Some("no_rate"));
    // Une sous-famille coupée n'y entre pas : c'est le réglage qui le dit.
    let none = Enabled::none().with(SubFamily::Order, true);
    let run = checked(media.as_ref(), options(none));
    assert_eq!(media.store().unjudged(run, video).unwrap(), []);
    let info = analysis(media.as_ref()).info().unwrap().unwrap();
    assert_eq!(info.config, "conformance=order");
}

/// PMT dont le descripteur change en cours de séquence : jamais comparé, et c'est dit. Descripteur
/// faux dans toute la capture : comparé.
#[covers("VCONF.SYS.02")]
#[test]
fn pmt_change_is_not_compared() {
    use ma_ts::testutil::{descriptor, pmt, replace_psi};
    let dir = tempfile::tempdir().unwrap();
    let ts = std::fs::read(corpus_file("h264_720p_closed")).unwrap();
    let st = ma_ts::TsAuSource::open(&corpus_file("h264_720p_closed"))
        .unwrap()
        .index()
        .structure();
    let p = &st.programs[0];
    let pid = p.streams[0].pid;
    // AVC_video_descriptor : High, niveau 1.0 (faux) ou 5.1.
    let with = |version, level: u8| {
        let d = descriptor(40, &[100, 0, level, 0x3F]);
        let section = pmt(p.number, version, pid, &[], &[(0x1B, pid, &d)]);
        replace_psi(&ts, p.pmt_pid, &[section]).unwrap()
    };
    let (low, high) = (with(1, 10), with(2, 51));
    let run = |name: &str, data: &[u8]| {
        let media = open(&write_temp(&dir, name, data));
        let run = checked(media.as_ref(), options(Enabled::default()));
        let found = messages(media.store(), Family::Video)
            .iter()
            .filter(|m| m.id == "vid-sys-descriptor")
            .count();
        let video = first_video(media.as_ref());
        let rows = media.store().unjudged(run, video).unwrap();
        let why = rows.into_iter().find(|r| r.rule == "vid-sys-descriptor");
        (found, why.map(|r| r.why))
    };
    let said = |why: &str| Some(why.to_owned());
    assert_eq!(run("low.ts", &low), (1, None));
    assert_eq!(run("high.ts", &high), (0, None));
    let half = ts.len() / 2 / 188 * 188;
    let both = [&low[..half], &high[half..]].concat();
    assert_eq!(run("both.ts", &both), (0, said("pmt_changed")));
    // Sans descripteur, il n'y a rien à comparer.
    let section = pmt(p.number, 1, pid, &[], &[(0x1B, pid, &[])]);
    let none = replace_psi(&ts, p.pmt_pid, &[section]).unwrap();
    assert_eq!(run("none.ts", &none), (0, said("no_descriptor")));
}

/// Descripteurs de timing (STD, HRD) qui apparaissent et changent en cours de séquence : la
/// comparaison des descripteurs vidéo n'en sait rien, et ils sont lus à part.
#[covers("VCONF.SYS.02")]
#[test]
fn new_descriptors_do_not_change_conformance() {
    use ma_ts::testutil::{descriptor, pmt, replace_psi};
    let dir = tempfile::tempdir().unwrap();
    let source = corpus_file("h264_720p_closed");
    let ts = std::fs::read(&source).unwrap();
    let st = ma_ts::TsAuSource::open(&source)
        .unwrap()
        .index()
        .structure();
    let p = &st.programs[0];
    let pid = p.streams[0].pid;
    // AVC_video_descriptor : High, niveau 5.1 ; puis les descripteurs de timing `more`.
    let with = |version, more: &[&[u8]]| {
        let video = descriptor(40, &[100, 0, 51, 0x3F]);
        let info = [video, more.concat()].concat();
        let section = pmt(p.number, version, pid, &[], &[(0x1B, pid, &info)]);
        replace_psi(&ts, p.pmt_pid, &[section]).unwrap()
    };
    let (std, hrd) = (descriptor(17, &[0xFE]), descriptor(42, &[0xFE, 0x1F]));
    let hevc = descriptor(63, &[3, 0x80]);
    let (bare, timed) = (with(1, &[]), with(2, &[&std, &hrd, &hevc]));
    let half = ts.len() / 2 / 188 * 188;
    let run = |name: &str, data: &[u8]| {
        let media = open(&write_temp(&dir, name, data));
        let run = checked(media.as_ref(), options(Enabled::default()));
        let found: Vec<_> = messages(media.store(), Family::Video)
            .into_iter()
            .map(|m| (m.id, m.severity))
            .collect();
        let rows = media
            .store()
            .unjudged(run, first_video(media.as_ref()))
            .unwrap();
        (found, rows)
    };
    let want = run("bare.ts", &bare);
    assert!(
        want.1.iter().all(|r| r.why != "pmt_changed"),
        "{:?}",
        want.1
    );
    assert_eq!(run("timed.ts", &timed), want);
    let both = [&bare[..half], &timed[half..]].concat();
    assert_eq!(run("both.ts", &both), want);

    let path = write_temp(&dir, "read.ts", &both);
    let file = ma_ts::TsAuSource::open(&path).unwrap();
    let index = file.index();
    let last = both.len() as u64 - 188;
    let read = index.timing_descriptors_between(pid, last, last).unwrap();
    assert_eq!(read.std.map(|d| d.leak_valid), Some(false));
    assert_eq!(read.avc.map(|d| d.hrd_management_valid), Some(true));
    assert_eq!(read.hevc.map(|d| d.target_schedule_idx), Some(Some(0)));
    assert_eq!(index.timing_descriptors_between(pid, 0, last), None);
    assert_eq!(
        index.timing_descriptors_between(pid, 0, 0),
        Some(ma_core::descriptors::TimingDescriptors::default())
    );
}

/// Paquets perdus partout dans un flux sain : la perte n'est jamais imputée au flux.
#[covers("VCONF.CLEAN.01")]
#[test]
fn losses_are_not_faults() {
    let dir = tempfile::tempdir().unwrap();
    let damaged = |media: &dyn MediaFile, run| {
        let rows = media.store().unjudged(run, first_video(media)).unwrap();
        rows.iter().filter(|r| r.why == "damaged").count()
    };
    for name in ["h264_720p_closed", "hevc_hdr10", "mpeg2_576i_closed"] {
        let media = open(&corpus_file(name));
        let run = checked(media.as_ref(), options(Enabled::default()));
        assert_eq!(damaged(media.as_ref(), run), 0, "{name}");
        let mut ts = std::fs::read(corpus_file(name)).unwrap();
        for step in [97, 389, 1_201] {
            let mut n = 0;
            let kept: Vec<u8> = ts
                .as_chunks::<188>()
                .0
                .iter()
                .filter(|p| {
                    // La PAT reste.
                    n += 1;
                    n % step != 0 || (p[1] & 0x1F, p[2]) == (0, 0)
                })
                .flatten()
                .copied()
                .collect();
            ts = kept;
            let media = open(&write_temp(&dir, "lossy.ts", &ts));
            let run = checked(media.as_ref(), options(Enabled::default()));
            let bad: Vec<_> = messages(media.store(), Family::Video)
                .into_iter()
                .filter(|m| m.severity != Severity::Info)
                .collect();
            assert!(bad.is_empty(), "{name}, un paquet sur {step} : {bad:#?}");
            // Les règles que la perte fait taire ne passent pas pour tenues.
            assert!(damaged(media.as_ref(), run) > 0, "{name}, {step}");
            // Pour la vidéo non plus ; une règle qui ne vaut pas pour ce flux n'y est pas.
            let gaps = analysis(media.as_ref()).gaps(run, first_video(media.as_ref()));
            let gaps = gaps.unwrap();
            assert!(gaps.iter().any(|g| g.why == "damaged"), "{name}, {step}");
            let odd = |r: &str| r.starts_with("vid-dvb-") || r.starts_with("vid-order-mpeg2-");
            let of_other = |g: &&ma_open::Gap| name.starts_with('h') && g.rule.is_some_and(odd);
            assert_eq!(gaps.iter().find(of_other), None, "{name}, {step}");
            // Une faute de syntaxe due à la perte reste un message, jamais un verdict sur un fait.
            let rows = media.store().verdicts(run, first_video(media.as_ref()));
            let rows = rows.unwrap();
            assert!(
                rows.iter().all(|r| r.severity == Severity::Info),
                "{rows:#?}"
            );
        }
    }
}

/// Jonction annoncée par `discontinuity_indicator`, la nouvelle base 7 s plus loin : aucun temps
/// n'est comparé à travers elle.
#[covers("VCONF.CLEAN.01")]
#[test]
fn announced_junction_is_not_a_fault() {
    const PID: u16 = 0x100;
    let dir = tempfile::tempdir().unwrap();
    let ts = std::fs::read(corpus_file("h264_720p_closed")).unwrap();
    let media = open(&corpus_file("h264_720p_closed"));
    assert_eq!(first_video(media.as_ref()), u32::from(PID));
    let source = ma_ts::TsAuSource::open(&corpus_file("h264_720p_closed")).unwrap();
    // Un point d'accès du milieu : la 2e moitié commence à son 1er paquet.
    let cut = (20..500)
        .filter_map(|i| source.index().au(PID, i).unwrap())
        .find(|au| au.random_access == Some(true))
        .unwrap()
        .start
        .packet_offset;
    let cut = usize::try_from(cut).unwrap();
    let mut second = ts[cut..].to_vec();
    ma_testkit::shift_timestamps(&mut second, 7 * 90_000);
    // Champ d'adaptation du point d'accès : `discontinuity_indicator`.
    assert!(second[3] & 0x20 != 0 && second[4] > 0);
    second[5] |= 0x80;
    // Les mêmes messages que le fichier d'origine, dont la vidéo n'est pas un format DVB.
    let ids = |path: &Path| {
        let media = open(path);
        let enabled = Enabled::default().with(SubFamily::Dvb, true);
        checked(media.as_ref(), options(enabled));
        let found = messages(media.store(), Family::Video);
        found.into_iter().map(|m| m.id).collect::<Vec<_>>()
    };
    let joined = write_temp(&dir, "joined.ts", &[&ts[..cut], &second].concat());
    assert_eq!(ids(&joined), ids(&corpus_file("h264_720p_closed")));
}

/// Rangs des paquets de `ts` où commence `pattern`.
fn packets_with(ts: &[u8], pattern: &[u8]) -> Vec<usize> {
    let packets = ts.as_chunks::<188>().0.iter().enumerate();
    packets
        .filter(|(_, p)| p.windows(pattern.len()).any(|w| w == pattern))
        .map(|(n, _)| n)
        .collect()
}

/// `ts` sans les paquets `lost`.
fn without(ts: &[u8], lost: &[usize]) -> Vec<u8> {
    let packets = ts.as_chunks::<188>().0.iter().enumerate();
    packets
        .filter(|(n, _)| !lost.contains(n))
        .flat_map(|(_, p)| *p)
        .collect()
}

/// Faute de syntaxe dans une entrée dont un paquet est perdu : elle reste un message, qui cite la
/// perte ; aucun fait n'en est accusé.
#[covers("SHEET.VERDICT.01")]
#[test]
fn syntax_fault_from_a_loss_has_no_verdict() {
    let dir = tempfile::tempdir().unwrap();
    let mut ts = std::fs::read(corpus_file("h264_720p_closed")).unwrap();
    let sps = packets_with(&ts, &[0, 0, 1, 0x67])[1];
    let at = sps * 188;
    let in_packet = ts[at..at + 188]
        .windows(4)
        .position(|w| w == [0, 0, 1, 0x67])
        .unwrap();
    // `reserved_zero_2bits` à 1.
    ts[at + in_packet + 5] |= 1;
    let verdicts = |name: &str, data: &[u8]| {
        let media = open(&write_temp(&dir, name, data));
        let run = checked(media.as_ref(), options(Enabled::default()));
        let said = messages(media.store(), Family::Syntax);
        assert!(said.iter().any(|m| m.id == "syn-h264-sps-reserved-zero"));
        let rows = media.store().verdicts(run, first_video(media.as_ref()));
        rows.unwrap()
            .iter()
            .filter(|r| r.rule == "syn-h264-sps-reserved-zero")
            .count()
    };
    assert_eq!(verdicts("whole.ts", &ts), 1);
    let pid = |n: usize| (ts[n * 188 + 1] & 0x1F, ts[n * 188 + 2]);
    let next = (sps + 1..sps + 100).find(|n| pid(*n) == pid(sps)).unwrap();
    assert_eq!(verdicts("lost.ts", &without(&ts, &[next])), 0);
}

/// Image dont le début est arrivé avant la PMT, puis une IDR intacte au SPS fautif : rien n'est perdu, la
/// faute est celle du flux et le fait l'a pour verdict.
#[covers("SHEET.VERDICT.01", "LOST.ANA.01")]
#[test]
fn syntax_fault_after_a_head_before_the_pmt_is_the_streams() {
    let dir = tempfile::tempdir().unwrap();
    let mut ts = std::fs::read(corpus_file("h264_720p_closed")).unwrap();
    let map = picture_map(&ts, VIDEO_PID);
    let second = (1..map.len()).find(|&i| map[i].kind == 'I').unwrap();
    let head = &map[second - 1].packets;
    assert!(head.len() > 1);
    let sps = packets_with(&ts, &[0, 0, 1, 0x67])[1];
    assert!(map[second].packets.contains(&(sps as u64)));
    let packet = &mut ts[sps * 188..][..188];
    let set = packet
        .windows(4)
        .position(|w| w == [0, 0, 1, 0x67])
        .unwrap();
    // `reserved_zero_2bits` à 1.
    packet[set + 5] |= 1;
    let late = first_pmt_after(&ts, head[0]);
    let media = open(&write_temp(&dir, "late.ts", &late));
    let video = first_video(media.as_ref());
    let first = media.frame_info(video, 0).unwrap().unwrap();
    assert!(
        matches!(first.integrity, Integrity::StartLost(l) if l.why == LostWhy::BeforePmt),
        "{first:#?}"
    );
    let run = checked(media.as_ref(), options(Enabled::default()));
    let said: Vec<_> = messages(media.store(), Family::Syntax)
        .into_iter()
        .filter(|m| m.id == "syn-h264-sps-reserved-zero")
        .map(|m| (m.decode_idx, m.cause))
        .collect();
    assert_eq!(said, [(Some(1), None)]);
    let rows = media.store().verdicts(run, video).unwrap();
    let row = rows.iter().find(|r| r.rule == "syn-h264-sps-reserved-zero");
    assert_eq!(row.and_then(|r| r.fact), Some(FactId::Profile), "{rows:#?}");
    // Le vert, lui, reste empêché.
    let gaps = media.syntax_analysis().unwrap().gaps(run, video).unwrap();
    assert!(gaps.iter().any(|g| g.why == "before_pmt"), "{gaps:?}");
}

/// Ce que dit la passe, par son message `id`, d'images d'avant le 1er point d'accès : fautes de paramètres absents, avec leur image ;
/// compte et 1re image des images non jugées, et si un point d'accès suit ; raisons de la vidéo.
type Early = (Vec<(String, u32)>, Vec<(u64, u64, String)>, Vec<Gap>);

fn early(path: &Path, id: &str) -> Early {
    let media = open(path);
    let run = checked(media.as_ref(), options(Enabled::default()));
    let missing = messages(media.store(), Family::Syntax)
        .into_iter()
        .filter(|m| m.id.ends_with("-missing"))
        .map(|m| (m.id.clone(), m.decode_idx.unwrap()))
        .collect();
    let access = |m: &StoredMessage| {
        let found = m.params.iter().find(|p| p.0 == "access").unwrap();
        let Param::Text(t) = &found.1 else {
            panic!("{found:?}")
        };
        t.clone()
    };
    let said = messages(media.store(), Family::Video)
        .into_iter()
        .filter(|m| m.id == id)
        .map(|m| {
            assert_eq!(m.severity, Severity::Info);
            (uint(&m, "count"), uint(&m, "first"), access(&m))
        })
        .collect();
    let video = first_video(media.as_ref());
    let gaps = media.syntax_analysis().unwrap().gaps(run, video).unwrap();
    (missing, said, gaps)
}

/// Capture prise en cours de GOP : les images d'avant le premier point d'accès citent des paramètres d'avant le
/// fichier. Elles ne sont pas jugées, et c'est dit ; le flux n'en est pas accusé.
#[covers("LOST.ANA.01", "VCONF.RUN.01")]
#[test]
fn pictures_before_the_first_access_point_are_not_accused() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["h264_720p_closed", "hevc_hdr10"] {
        let ts = std::fs::read(corpus_file(name)).unwrap();
        let map = picture_map(&ts, VIDEO_PID);
        let second = (1..map.len()).find(|&i| map[i].kind == 'I').unwrap();
        let k = second - 5;
        assert!(map[k].packets.len() > 2, "{name}");
        // Coupée dans l'image, puis sur son début.
        for (from, head) in [(map[k].packets[1], 1), (map[k].packets[0], 0)] {
            let cut = write_temp(&dir, "cut.ts", &cut_before(&ts, from));
            let (missing, said, gaps) = early(&cut, "vid-pass-before-access");
            let what = format!("{name}, tête : {head}");
            assert_eq!(missing, [], "{what}");
            assert_eq!(said, [(5 - head, head, "later".to_owned())], "{what}");
            assert!(
                gaps.iter().any(|g| g.why == "before_access"),
                "{what} : {gaps:?}"
            );
        }
    }
}

/// Erreur de continuité, sur n'importe quel PID, avant le premier début de PES d'une capture prise en cours de GOP :
/// l'image de tête n'est peut-être pas coupée par le début du fichier, mais le flux n'est pas accusé des
/// paramètres d'avant lui.
#[covers("LOST.ANA.01", "VCONF.RUN.01")]
#[test]
fn a_loss_in_the_head_accuses_nobody() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["h264_720p_closed", "hevc_hdr10"] {
        let ts = std::fs::read(corpus_file(name)).unwrap();
        let map = picture_map(&ts, VIDEO_PID);
        let second = (1..map.len()).find(|&i| map[i].kind == 'I').unwrap();
        let from = map[second - 5].packets[1];
        let mut cut = cut_before(&ts, from);
        // Deux paquets d'un autre PID, compteurs 0 puis 5, après la PAT et la PMT remises.
        let at = cut.len() - (ts.len() - usize::try_from(from).unwrap() * 188);
        let other = [0x10, 0x15].map(|cc| {
            let mut p = [0xAA; 188];
            p[..4].copy_from_slice(&[0x47, 0x01, 0xF0, cc]);
            p
        });
        cut.splice(at..at, other.concat());
        let path = write_temp(&dir, "head.ts", &cut);
        let (missing, said, gaps) = early(&path, "vid-pass-before-access");
        let media = open(&path);
        checked(media.as_ref(), options(Enabled::default()));
        let head = media.frame_info(first_video(media.as_ref()), 0);
        let head = head.unwrap().unwrap().integrity;
        assert!(
            matches!(head, Integrity::StartLost(l) if l.why == LostWhy::PesStart),
            "{name} : {head:?}"
        );
        assert_eq!(missing, [], "{name}");
        assert_eq!(said, [(4, 1, "lost".to_owned())], "{name}");
        let whys: Vec<_> = gaps.iter().map(|g| g.why).collect();
        assert!(whys.contains(&"start_lost"), "{name} : {whys:?}");
        assert!(!whys.contains(&"before_access"), "{name} : {whys:?}");
    }
}

/// Premier point d'accès perdu : les images suivantes ne manquent pas de leurs paramètres parce que la capture
/// est prise en cours de diffusion, mais parce que des paquets ont été perdus.
#[covers("LOST.ANA.01", "VCONF.RUN.01")]
#[test]
fn a_lost_first_access_point_is_not_called_normal() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["h264_720p_closed", "hevc_hdr10"] {
        let ts = std::fs::read(corpus_file(name)).unwrap();
        let map = picture_map(&ts, VIDEO_PID);
        let second = (1..map.len()).find(|&i| map[i].kind == 'I').unwrap();
        let from = map[second - 5].packets[0];
        let tables = cut_before(&ts, from).len() as u64 / 188 - (ts.len() as u64 / 188 - from);
        let shifted = |p: &u64| p - from + tables;
        let point: Vec<u64> = map[second].packets.iter().map(shifted).collect();
        let cut = cut_before(&ts, from);

        // Son début, ou tout entier : cette image n'est pas lue, et les fautes qui suivent disent la perte.
        for lost in [&point[..1], &point] {
            let path = write_temp(&dir, "lost.ts", &drop_packets(&cut, lost));
            let (missing, said, gaps) = early(&path, "vid-pass-before-access");
            let what = format!("{name}, {} paquets perdus", lost.len());
            assert!(
                !missing.is_empty() && missing.iter().all(|m| m.1 > 4),
                "{what} : {missing:?}"
            );
            // Le point d'accès perdu peut avoir été le dernier.
            assert!(
                matches!(&said[..], [(5, 0, a)] if ["later", "none"].contains(&a.as_str())),
                "{what} : {said:?}"
            );
            // HEVC : l'image, lue sans ses jeux de paramètres, est elle-même en faute.
            if name == "hevc_hdr10" && lost.len() == 1 {
                assert!(gaps.iter().any(|g| g.why == "no_facts"), "{gaps:?}");
                continue;
            }
            assert!(
                gaps.iter().any(|g| g.why == "start_lost"),
                "{what} : {gaps:?}"
            );
            let media = open(&path);
            checked(media.as_ref(), options(Enabled::default()));
            for m in messages(media.store(), Family::Syntax) {
                let faulty = m.id.ends_with("-missing");
                assert!(!faulty || m.cause.is_some(), "{what} : {m:?}");
            }
        }

        // Des paquets d'une image d'avant : les paramètres des suivantes ont pu partir avec eux.
        let inside: Vec<u64> = map[second - 5].packets[1..3].iter().map(shifted).collect();
        let path = write_temp(&dir, "inside.ts", &drop_packets(&cut, &inside));
        let (missing, said, gaps) = early(&path, "vid-pass-before-access");
        assert_eq!(missing, [], "{name}");
        assert_eq!(said, [(5, 0, "lost".to_owned())], "{name}");
        assert!(gaps.iter().any(|g| g.why == "damaged"), "{name} : {gaps:?}");
        assert!(
            gaps.iter().all(|g| g.why != "before_access"),
            "{name} : {gaps:?}"
        );
    }
}

/// PMT reçue bien après le début de la capture : un point d'accès a pu passer sans être lu. Rien n'est accusé,
/// mais ce n'est pas dit normal.
#[covers("LOST.ANA.01", "VCONF.RUN.01")]
#[test]
fn a_late_pmt_is_not_called_normal() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["h264_720p_closed", "hevc_hdr10"] {
        let ts = std::fs::read(corpus_file(name)).unwrap();
        let map = picture_map(&ts, VIDEO_PID);
        let second = (1..map.len()).find(|&i| map[i].kind == 'I').unwrap();
        let late = first_pmt_after(&ts, map[second - 5].packets[1]);
        let late = write_temp(&dir, "late.ts", &late);
        let (missing, said, gaps) = early(&late, "vid-pass-before-access");
        assert_eq!(missing, [], "{name}");
        assert_eq!(said, [(4, 1, "before_pmt".to_owned())], "{name}");
        let whys: Vec<_> = gaps.iter().map(|g| g.why).collect();
        assert!(whys.contains(&"before_pmt"), "{name} : {whys:?}");
        assert!(!whys.contains(&"before_access"), "{name} : {whys:?}");
    }
}

/// La même, exactement entre deux images : aucune n'est coupée, mais celles d'avant la PMT n'ont pas été lues.
/// Reçue aussitôt après le début de la capture, elle reste un bord normal.
#[covers("LOST.ANA.01", "VCONF.RUN.01")]
#[test]
fn a_late_pmt_between_two_pictures_is_not_called_normal() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["h264_720p_closed", "hevc_hdr10"] {
        let ts = std::fs::read(corpus_file(name)).unwrap();
        let map = picture_map(&ts, VIDEO_PID);
        let second = (1..map.len()).find(|&i| map[i].kind == 'I').unwrap();
        // PMT 5 images avant le point d'accès ; puis capture prise 8 images avant lui.
        let last = *map[second - 6].packets.last().unwrap();
        let from = map[second - 8].packets[0];
        let cut = cut_before(&ts, from);
        let added = cut.len() as u64 / 188 - (ts.len() as u64 / 188 - from);
        for (ts, access, why, not) in [
            (
                first_pmt_after(&ts, last),
                "before_pmt",
                "before_pmt",
                "before_access",
            ),
            (
                first_pmt_after(&cut, last - from + added),
                "later",
                "before_access",
                "before_pmt",
            ),
        ] {
            let path = write_temp(&dir, "late.ts", &ts);
            let (missing, said, gaps) = early(&path, "vid-pass-before-access");
            let what = format!("{name}, {access}");
            assert_eq!(missing, [], "{what}");
            assert_eq!(said, [(5, 0, access.to_owned())], "{what}");
            let whys: Vec<_> = gaps.iter().map(|g| g.why).collect();
            assert!(whys.contains(&why), "{what} : {whys:?}");
            assert!(!whys.contains(&not), "{what} : {whys:?}");
        }
    }
}

/// SPS et PPS reçus trop tard : l'image du premier point d'accès, elle, est en faute, une seule fois.
#[covers("LOST.ANA.01", "VCONF.RUN.01")]
#[test]
fn a_parameter_set_missing_at_the_access_point_is_a_fault() {
    let dir = tempfile::tempdir().unwrap();
    let early = |path: &Path| early(path, "vid-pass-before-access");
    // Images d'un GOP de 8 ; les jeux ne viennent que devant la dernière.
    let pictures = |all: std::ops::Range<u64>| -> Vec<u8> {
        let last = all.end - 1;
        let one = |i: u64| {
            let before = if i == last { sets(40) } else { Vec::new() };
            [before, slice(i.is_multiple_of(8), i % 8)].concat()
        };
        all.flat_map(one).collect()
    };
    let (missing, said, _) = early(&write_temp(&dir, "none.h264", &pictures(3..30)));
    assert_eq!(missing, [("syn-h264-slice-pps-missing".to_owned(), 5)]);
    assert_eq!(said, [(5, 0, "later".to_owned())]);

    // Sans point d'accès, rien n'est jugé, et ce n'est pas un bord sans effet.
    let (missing, said, gaps) = early(&write_temp(&dir, "short.h264", &pictures(3..8)));
    assert_eq!(missing, []);
    assert_eq!(said, [(4, 0, "none".to_owned())]);
    assert!(gaps.iter().any(|g| g.why == "no_access_point"), "{gaps:?}");

    // Point d'accès en tête : comme avant.
    let (missing, said, _) = early(&write_temp(&dir, "whole.h264", &pictures(0..20)));
    assert_eq!(missing, [("syn-h264-slice-pps-missing".to_owned(), 0)]);
    assert_eq!(said, []);
}

/// PQ dont chaque point d'accès a perdu le paquet de ses métadonnées : leur absence n'est pas
/// reprochée au flux, et c'est dit.
#[covers("VCONF.CLEAN.01")]
#[test]
fn lost_hdr_metadata_is_not_missing_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let mut ts = std::fs::read(corpus_file("hevc_hdr10")).unwrap();
    // SEI préfixe, mastering_display_colour_volume (137, 24 octets), dans le paquet des jeux de
    // paramètres : la fin du paquet, depuis ce SEI, devient du bourrage, et la continuité saute
    // comme si elle avait formé un paquet de plus.
    let sei = [0, 0, 1, 0x4E, 0x01, 0x89, 0x18];
    let raps = packets_with(&ts, &sei);
    assert!(raps.len() >= 2);
    let mut lost = 0;
    for (n, p) in ts.as_chunks_mut::<188>().0.iter_mut().enumerate() {
        if (p[1] & 0x1F, p[2]) != (1, 0) {
            continue;
        }
        p[3] = p[3] & 0xF0 | (p[3] + lost) & 0x0F;
        if raps.contains(&n) {
            let at = p.windows(sei.len()).position(|w| w == sei).unwrap();
            let payload = 5 + usize::from(p[4]);
            assert!(p[3] & 0x20 != 0);
            p.copy_within(payload..at, payload + 188 - at);
            p[payload..payload + 188 - at].fill(0xFF);
            p[4] += u8::try_from(188 - at).unwrap();
            lost += 1;
        }
    }
    let media = open(&write_temp(&dir, "nosei.ts", &ts));
    let run = checked(media.as_ref(), options(Enabled::default()));
    let found = messages(media.store(), Family::Video);
    assert!(
        found.iter().all(|m| m.severity == Severity::Info),
        "{found:#?}"
    );
    let rows = media.store().unjudged(run, first_video(media.as_ref()));
    let rule = "vid-hdr-pq-without-metadata";
    let rows = rows.unwrap();
    let why = rows.iter().find(|r| r.rule == rule).map(|r| r.why.as_str());
    assert_eq!(why, Some("damaged"), "{rows:#?}");
}

/// SPS à cheval sur deux paquets, le second perdu : les octets recollés font un autre SPS, lisible
/// et faux (niveau 1.0). La séquence qu'il ouvre n'est pas jugée sur lui, et c'est dit.
#[covers("VCONF.CLEAN.01")]
#[test]
fn sps_forged_by_a_loss_is_not_judged() {
    let dir = tempfile::tempdir().unwrap();
    let all = sets(40);
    let pps = all
        .windows(5)
        .position(|w| w == [0, 0, 0, 1, 0x68])
        .unwrap();
    let (sps, pps) = all.split_at(pps);
    let sei = |size: usize| {
        let mut v = vec![0, 0, 0, 1, 0x06, 0x05, u8::try_from(size).unwrap()];
        v.resize(7 + size, 0xAA);
        v
    };
    // 1er paquet : 165 octets d'ES, jusqu'à `profile_idc` et les contraintes (7 octets de SPS).
    let mut au = AUD.to_vec();
    au.extend(sei(165 - 6 - 7 - 7 - 1));
    au.push(0x80);
    au.extend(sps);
    assert_eq!(au.len(), 165 - 7 + sps.len());
    au.extend(pps);
    // 2e paquet, perdu : fin du SPS, PPS, début d'une SEI. Le 3e commence dans cette SEI par ce
    // qui se lit, recollé, comme la fin d'un SPS de niveau 1.0.
    let left = 165 + 184 - au.len();
    let mut long = sei(left - 7 + sps.len() - 7);
    long.truncate(left);
    au.extend(long);
    au.push(10);
    au.extend(&sps[8..]);
    au.extend(slice(true, 0));
    let build = |lose: bool| {
        let mut m = Mux::new();
        m.picture(&[&AUD[..], &idr(40)].concat(), 165);
        for i in 1..10 {
            m.picture(&[&AUD[..], &slice(false, i)].concat(), 165);
        }
        let at = m.picture(&au, 165);
        for i in 1..10 {
            m.picture(&[&AUD[..], &slice(false, i)].concat(), 165);
        }
        m.picture(&[&AUD[..], &idr(40)].concat(), 165);
        for i in 1..10 {
            m.picture(&[&AUD[..], &slice(false, i)].concat(), 165);
        }
        if lose {
            m.packets.remove(at + 1);
        }
        m.bytes()
    };
    let run = |name: &str, lose| {
        let media = open(&write_temp(&dir, name, &build(lose)));
        let run = checked(media.as_ref(), options(Enabled::default()));
        let video = first_video(media.as_ref());
        let seqs = media.syntax(video).unwrap().sequences(&|| false).unwrap();
        let ids: Vec<_> = messages(media.store(), Family::Video)
            .into_iter()
            .map(|m| m.id)
            .collect();
        let access = media.syntax(video).unwrap();
        let worth = (0..seqs.list.len()).map(|n| {
            let n = u32::try_from(n).unwrap();
            access.rated_facts(n, &|| false).unwrap().unwrap().quality
        });
        let doubtful = worth.filter(|q| *q == FactsQuality::Doubtful).count();
        assert_eq!(doubtful, usize::from(lose));
        let rows = media.store().unjudged(run, video).unwrap();
        let of = |r: &&ma_store::UnjudgedRow| {
            matches!(r.rule.as_str(), "vid-level-size" | "vid-sys-aud") && r.why == "damaged"
        };
        (
            seqs.list.len(),
            ids,
            rows.iter().filter(of).map(|r| r.seq).collect::<Vec<_>>(),
        )
    };
    assert_eq!(run("whole.ts", false), (1, vec![], vec![]));
    // La séquence intacte qui suit n'hérite pas de la raison.
    assert_eq!(run("lost.ts", true), (3, vec![], vec![1, 1]));
}

/// Perte dans des images d'avant le 1er SPS : elles ne sont d'aucune séquence, et la 1re séquence,
/// intacte, est jugée.
#[covers("SHEET.VERDICT.01")]
#[test]
fn loss_before_the_first_sequence_is_not_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = Mux::new();
    let mut long = slice(false, 1);
    long.extend([0xA5; 600]);
    let lost = m.picture(&[&AUD[..], &long].concat(), 165);
    for i in 2..5 {
        m.picture(&[&AUD[..], &slice(false, i)].concat(), 165);
    }
    m.picture(&[&AUD[..], &idr(20)].concat(), 165);
    for i in 1..10 {
        m.picture(&[&AUD[..], &slice(false, i)].concat(), 165);
    }
    m.packets.remove(lost + 1);
    let media = open(&write_temp(&dir, "late.ts", &m.bytes()));
    let run = checked(media.as_ref(), options(Enabled::default()));
    let video = first_video(media.as_ref());
    let seqs = media.syntax(video).unwrap().sequences(&|| false).unwrap();
    assert_eq!(seqs.list[0].first, 4, "{seqs:?}");
    let rows = media.store().unjudged(run, video).unwrap();
    assert!(rows.iter().all(|r| r.why != "damaged"), "{rows:#?}");
}

/// Le paquet de l'AUD est perdu : la perte abîme l'image d'avant dans l'index, mais c'est la
/// suivante qui n'a plus d'AUD. Elle n'en est pas accusée, et une faute de syntaxe lue dans cette
/// image n'a pas de verdict.
#[covers("VCONF.CLEAN.01", "SHEET.VERDICT.01")]
#[test]
fn loss_between_two_pictures_is_not_a_fault() {
    let dir = tempfile::tempdir().unwrap();
    // `reserved_zero_2bits` à 1 dans le SPS de la 2e IDR.
    let mut sick = idr(20);
    sick[6] |= 1;
    let build = |lose: bool| {
        let mut m = Mux::new();
        let mut lost = 0;
        for i in 0..30 {
            let au = match i {
                0 => idr(20),
                15 => sick.clone(),
                _ => slice(false, i % 15),
            };
            let at = m.picture(&[&AUD[..], &au].concat(), AUD.len());
            if i == 15 {
                lost = at;
            }
        }
        if lose {
            m.packets.remove(lost);
        }
        m.bytes()
    };
    let run = |name: &str, lose| {
        let media = open(&write_temp(&dir, name, &build(lose)));
        let run = checked(media.as_ref(), options(Enabled::default()));
        let said = messages(media.store(), Family::Syntax);
        let faults = said.iter().filter(|m| m.id == "syn-h264-sps-reserved-zero");
        let ids: Vec<_> = messages(media.store(), Family::Video)
            .into_iter()
            .map(|m| m.id)
            .collect();
        let rows = media.store().verdicts(run, first_video(media.as_ref()));
        (faults.count(), ids, rows.unwrap().len())
    };
    assert_eq!(run("whole.ts", false), (1, vec![], 1));
    assert_eq!(run("lost.ts", true), (1, vec![], 0));
}

/// Image ni indexée ni lue, car la PMT ne déclarait plus la vidéo : ce qui la suit n'est pas jugé
/// sur ce qui la précédait.
#[covers("VCONF.CLEAN.01")]
#[test]
fn pictures_of_an_undeclared_pid_are_a_loss() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = Mux::new();
    let p = |i| [&AUD[..], &slice(false, i)].concat();
    let key = [&AUD[..], &idr(20)].concat();
    m.picture(&key, 165);
    (1..4).for_each(|i| {
        m.picture(&p(i), 165);
    });
    m.tables(false);
    m.picture(&key, 165);
    m.tables(true);
    (1..10).for_each(|i| {
        m.picture(&p(i), 165);
    });
    let media = open(&write_temp(&dir, "back.ts", &m.bytes()));
    let run = checked(media.as_ref(), options(Enabled::default()));
    let found = messages(media.store(), Family::Video);
    assert!(found.is_empty(), "{found:#?}");
    let rows = media.store().unjudged(run, first_video(media.as_ref()));
    assert!(rows.unwrap().iter().any(|r| r.why == "damaged"));
}

// ------------------------------------------------------------------ ordre et état

/// Pistes finies, dans l'ordre où l'état les a montrées finies ; `on` : appelé à chaque relevé.
fn order(
    media: &dyn MediaFile,
    sa: &SyntaxAnalysis,
    mut on: impl FnMut(&[CheckState]),
) -> Vec<u32> {
    let videos: Vec<u32> = media.videos().iter().map(|v| v.id).collect();
    let (mut done, t0) = (Vec::new(), Instant::now());
    while done.len() < videos.len() {
        assert!(t0.elapsed() < WAIT, "passe trop longue");
        let states: Vec<_> = videos.iter().map(|v| sa.check_state(*v)).collect();
        let running = states
            .iter()
            .filter(|s| matches!(s, CheckState::Running { .. }))
            .count();
        assert!(running <= 1, "{states:?}");
        let new: Vec<u32> = videos
            .iter()
            .zip(&states)
            .filter(|(v, s)| **s == CheckState::Done && !done.contains(*v))
            .map(|(v, _)| *v)
            .collect();
        assert!(new.len() <= 1, "deux pistes finies entre deux relevés");
        done.extend(new);
        on(&states);
        std::thread::sleep(Duration::from_micros(100));
    }
    done
}

/// Plusieurs vidéos dont le contrôle dure assez pour que son ordre se lise dans l'état.
fn many_videos() -> Box<dyn MediaFile> {
    let media = open(&corpus_file("mpts_3prog"));
    assert_eq!(media.videos().len(), 3);
    media
}

#[covers("VCONF.RUN.01")]
#[test]
fn chosen_video_first() {
    let media = many_videos();
    let sa = analysis(media.as_ref());
    let ids: Vec<u32> = media.videos().iter().map(|v| v.id).collect();
    for v in &ids {
        assert_eq!(sa.check_state(*v), CheckState::Waiting);
    }
    for (first, want) in [
        (Some(ids[2]), [ids[2], ids[0], ids[1]]),
        (None, [ids[0], ids[1], ids[2]]),
        // Vidéo inconnue : ordre des pistes.
        (Some(9_999), [ids[0], ids[1], ids[2]]),
    ] {
        sa.check_with(CheckOptions {
            conformance: Some(Enabled::default()),
            first,
        })
        .unwrap();
        assert_eq!(order(media.as_ref(), &sa, |_| ()), want);
        assert_eq!(sa.wait(WAIT), Some(RunStatus::Complete));
    }
    assert_eq!(sa.check_state(9_999), CheckState::Waiting);
}

/// Même contenu réécrit après l'index : la passe lit tout, puis échoue. Aucune vidéo n'est « finie », pas même
/// celles qui l'étaient avant ce constat.
#[covers("VCONF.RUN.02")]
#[test]
fn rewritten_file_leaves_no_video_done() {
    let dir = tempfile::tempdir().unwrap();
    for (entry, name) in [("mpts_3prog", "f.ts"), ("es_h264", "f.h264")] {
        let bytes = std::fs::read(corpus_file(entry)).unwrap();
        let path = write_temp(&dir, name, &bytes);
        let media = open(&path);
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&path, &bytes).unwrap();
        let sa = analysis(media.as_ref());
        sa.check_with(options(Enabled::default())).unwrap();
        assert_eq!(sa.wait(WAIT), Some(RunStatus::Failed), "{name}");
        let why = format!("{:?}", sa.failure());
        assert!(why.contains("Modified"), "{name} : {why}");
        for v in media.videos() {
            let status = sa.status(v.id).unwrap();
            assert!(
                matches!(status.state, CheckState::Stopped { .. }) && status.settled_to == 0,
                "{name}, {} : {status:?}",
                v.id
            );
            assert_eq!(sa.gaps(status.run, v.id), None, "{name}");
        }
    }
}

/// Ce qui n'a pas été jugé se sait par vidéo, sans lire la base : rien d'un flux sain (pertes :
/// `losses_are_not_faults`).
#[covers("SHEET.VERDICT.01")]
#[test]
fn gaps_say_what_was_not_judged() {
    let media = many_videos();
    let sa = analysis(media.as_ref());
    let run = checked(media.as_ref(), options(Enabled::default()));
    for v in media.videos() {
        assert_eq!(sa.gaps(run, v.id), Some(vec![]));
        assert_eq!(sa.gaps(run + 1, v.id), None);
    }
    sa.check().unwrap();
    assert_eq!(sa.wait(WAIT), Some(RunStatus::Complete));
    assert_eq!(sa.gaps(run, 256), None, "syntaxe seule");
}

/// La vidéo préférée passe juste après celle en cours, qui va au bout.
#[covers("VCONF.RUN.01")]
#[test]
fn prefer_moves_next() {
    let media = many_videos();
    let sa = analysis(media.as_ref());
    let ids: Vec<u32> = media.videos().iter().map(|v| v.id).collect();
    sa.check_with(options(Enabled::default())).unwrap();
    let mut asked = false;
    let got = order(media.as_ref(), &sa, |states| {
        if !asked && matches!(states[0], CheckState::Running { .. }) {
            sa.prefer(ids[2]);
            asked = true;
        }
    });
    assert!(asked);
    assert_eq!(got, [ids[0], ids[2], ids[1]]);
    // Rien à avancer une fois finie.
    sa.prefer(ids[1]);
    assert_eq!(sa.check_state(ids[1]), CheckState::Done);
}

/// Annulée en moins de 500 ms, la passe dit jusqu'où elle est allée ; une nouvelle passe va au bout.
#[covers("VCONF.RUN.01")]
#[test]
fn cancel_under_500ms() {
    let dir = tempfile::tempdir().unwrap();
    let path = corpus_file_if_present("mpts_long").unwrap_or_else(|| {
        let mut es = Vec::new();
        for i in 0..50_000 {
            es.extend(if i % 50 == 0 {
                idr(20)
            } else {
                slice(false, i % 50)
            });
        }
        write_temp(&dir, "long.h264", &es)
    });
    let media = open(&path);
    let sa = analysis(media.as_ref());
    sa.check_with(options(Enabled::default())).unwrap();
    let video = first_video(media.as_ref());
    let t0 = Instant::now();
    while !matches!(sa.check_state(video), CheckState::Running { done_to } if done_to > 100) {
        assert!(t0.elapsed() < WAIT, "{:?}", sa.check_state(video));
        std::thread::sleep(Duration::from_millis(1));
    }
    let t0 = Instant::now();
    sa.cancel();
    assert_eq!(sa.wait(Duration::from_secs(10)), Some(RunStatus::Cancelled));
    let took = t0.elapsed();
    assert!(took < Duration::from_millis(500), "{took:?}");
    let CheckState::Stopped { done_to } = sa.check_state(video) else {
        panic!("{:?}", sa.check_state(video));
    };
    assert!(done_to > 100);
    for v in &media.videos()[1..] {
        assert_eq!(sa.check_state(v.id), CheckState::Stopped { done_to: 0 });
    }
    // Reprise : une nouvelle passe, depuis le début ; menée au bout sur un fichier court.
    if path.starts_with(dir.path()) {
        checked(media.as_ref(), options(Enabled::default()));
        assert_eq!(sa.check_state(video), CheckState::Done);
    } else {
        sa.check_with(options(Enabled::default())).unwrap();
        assert!(!matches!(sa.check_state(video), CheckState::Stopped { .. }));
        sa.cancel();
        assert_eq!(sa.wait(Duration::from_secs(10)), Some(RunStatus::Cancelled));
    }
}

/// Ce qui est dit validé est lisible en base pendant la passe : un défaut des paramètres de la séquence 0
/// l'est dès la 1re image validée, et l'est encore après une annulation.
#[covers("SHEET.VERDICT.01", "VCONF.RUN.01")]
#[test]
fn settled_results_are_readable_before_the_end() {
    let dir = tempfile::tempdir().unwrap();
    // Un flux fautif, puis assez d'images pour que la passe dure.
    let faulty = std::fs::read(three_faulty_sequences(&dir)).unwrap();
    let mut es = faulty;
    for i in 0..50_000 {
        es.extend(if i % 50 == 0 {
            idr(20)
        } else {
            slice(false, i % 50)
        });
    }
    let media = open(&write_temp(&dir, "long.h264", &es));
    let sa = analysis(media.as_ref());
    let video = first_video(media.as_ref());
    assert_eq!(sa.status(video), None);
    let run = sa.check_with(options(Enabled::default())).unwrap();
    let t0 = Instant::now();
    let seen = loop {
        assert!(t0.elapsed() < WAIT);
        let s = sa.status(video).unwrap();
        if s.settled_to > 0 {
            break s;
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    assert!(
        matches!(seen.state, CheckState::Running { done_to } if done_to >= seen.settled_to),
        "{seen:?}"
    );
    assert_eq!(
        (seen.run, seen.conformance),
        (run, Some(Enabled::default()))
    );
    let faulty = |run| {
        let rows = media.store().verdicts(run, video).unwrap();
        rows.iter()
            .any(|r| r.seq == 0 && r.rule == "vid-profile-tool")
    };
    assert!(faulty(run));
    sa.cancel();
    assert_eq!(sa.wait(WAIT), Some(RunStatus::Cancelled));
    let s = sa.status(video).unwrap();
    assert!(matches!(s.state, CheckState::Stopped { done_to } if done_to >= s.settled_to));
    assert!(faulty(run));

    let run = checked(media.as_ref(), options(Enabled::default()));
    let s = sa.status(video).unwrap();
    assert_eq!((s.run, s.state), (run, CheckState::Done));
    assert!(s.settled_to > 50_000, "{s:?}");
    // Flux brut : aucun temps, donc aucune mesure.
    assert_eq!(media.store().measured(run, video, 0).unwrap(), None);
}

/// Une faute de syntaxe d'un SPS n'est connue qu'à l'image suivante : tant qu'elle n'est pas en base, la
/// séquence n'est pas dite validée, passe annulée comprise.
#[covers("SHEET.VERDICT.01")]
#[test]
fn settled_waits_for_the_syntax_verdicts() {
    let dir = tempfile::tempdir().unwrap();
    // `reserved_zero_2bits` du SPS à 1.
    let mut es = idr(20);
    es[6] |= 1;
    for i in 1..50_000 {
        es.extend(slice(false, i));
    }
    let media = open(&write_temp(&dir, "reserved.h264", &es));
    let sa = analysis(media.as_ref());
    let video = first_video(media.as_ref());
    let run = sa.check_with(options(Enabled::default())).unwrap();
    let t0 = Instant::now();
    while sa.status(video).unwrap().settled_to == 0 {
        assert!(t0.elapsed() < WAIT);
        std::thread::sleep(Duration::from_micros(200));
    }
    let known = || {
        let rows = media.store().verdicts(run, video).unwrap();
        rows.iter().any(|r| r.rule == "syn-h264-sps-reserved-zero")
    };
    assert!(known());
    sa.cancel();
    assert_eq!(sa.wait(WAIT), Some(RunStatus::Cancelled));
    assert!(known());
}

/// Le débit et l'intervalle entre points d'accès, mesurés par la passe, sont en base, DVB coupé.
#[covers("SHEET.VERDICT.01")]
#[test]
fn measured_values_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let mut mux = Mux::new();
    // 25 images par seconde, un point d'accès par seconde.
    for i in 0..101 {
        let picture = if i % 25 == 0 {
            idr(20)
        } else {
            slice(false, i % 25)
        };
        mux.picture(&[&AUD[..], &picture].concat(), 4);
    }
    let media = open(&write_temp(&dir, "a.ts", &mux.bytes()));
    let run = checked(media.as_ref(), options(Enabled::default()));
    let m = media.store().measured(run, first_video(media.as_ref()), 0);
    let m = m.unwrap().expect("mesuré");
    assert_eq!((m.rap_max, m.rap_mean), (Some(90_000), Some(90_000)));
    assert!(m.max_bps.is_some_and(|b| b > 0), "{m:?}");
}

/// Ce que valent les faits : sûrs sur un flux intact, douteux si une perte a pu les fausser.
#[covers("SHEET.VERDICT.01")]
#[test]
fn facts_say_what_they_are_worth() {
    let dir = tempfile::tempdir().unwrap();
    let media = open(&three_faulty_sequences(&dir));
    let access = media.syntax(first_video(media.as_ref())).unwrap();
    for seq in 0..3 {
        let read = access.rated_facts(seq, &|| false).unwrap().unwrap();
        assert_eq!(read.quality, FactsQuality::Sure);
        let first = access.sequences(&|| false).unwrap().list[seq as usize].first;
        assert_eq!(read.decode_idx, first);
        assert_eq!(Some(read.facts), access.facts(seq, &|| false).unwrap());
    }
    assert!(access.rated_facts(3, &|| false).is_err());
}

// ------------------------------------------------------------------ entrées illisibles

/// Image de plus de 32 Mio dans un ES : contrôlée en syntaxe, sautée par la conformité, et dite ;
/// les règles du flux de sa séquence ne passent pas pour tenues.
#[covers("VCONF.ROBUST.01")]
#[test]
fn oversized_au_skipped_and_said() {
    let dir = tempfile::tempdir().unwrap();
    let mut es = [idr(20), slice(false, 1)].concat();
    es.extend(slice(false, 2));
    es.extend(std::iter::repeat_n(0xFF_u8, 33 << 20));
    es.extend(slice(false, 3));
    es.extend(idr(40));
    es.extend(slice(false, 1));
    let media = open(&write_temp(&dir, "big.h264", &es));
    let run = checked(media.as_ref(), options(Enabled::default()));
    let msgs = messages(media.store(), Family::Video);
    let said: Vec<_> = msgs
        .iter()
        .filter(|m| m.id == "vid-pass-au-skipped")
        .collect();
    assert_eq!(said.len(), 1, "{msgs:#?}");
    assert_eq!(said[0].severity, Severity::Info);
    assert_eq!((uint(said[0], "count"), uint(said[0], "first")), (1, 2));
    assert_eq!(said[0].decode_idx, Some(2));
    // Une image manque : ni l'ordre ni les POC ne sont en cause.
    assert!(msgs.iter().all(|m| m.severity == Severity::Info));
    let rows = media.store().unjudged(run, first_video(media.as_ref()));
    let skipped: BTreeSet<_> = rows
        .unwrap()
        .into_iter()
        .filter(|r| r.why == "au_skipped")
        .map(|r| (r.seq, r.rule))
        .collect();
    assert!(skipped.contains(&(0, "vid-order-aud".to_owned())));
    assert!(skipped.iter().all(|r| r.0 == 0), "{skipped:?}");
    assert!(!skipped.iter().any(|r| r.1.starts_with("vid-sys-")));
}

/// IDR trop grande, sautée : les images qui la suivent ne sont pas comparées à celles qui la
/// précèdent, dont elles reprennent les POC.
#[covers("VCONF.ROBUST.01")]
#[test]
fn pictures_after_a_skipped_idr_are_not_compared() {
    let dir = tempfile::tempdir().unwrap();
    let mut es = [idr(20), slice(false, 1), slice(false, 2), idr(20)].concat();
    es.extend(std::iter::repeat_n(0xFF_u8, 33 << 20));
    es.extend((1..5).flat_map(|i| slice(false, i)));
    let media = open(&write_temp(&dir, "big.h264", &es));
    checked(media.as_ref(), options(Enabled::default()));
    let ids: Vec<_> = messages(media.store(), Family::Video)
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, ["vid-pass-au-skipped"]);
}

/// Image de plus de 65 536 unités : le reste n'est pas examiné, et c'est dit, sans constat.
#[covers("VCONF.ROBUST.01")]
#[test]
fn units_beyond_the_limit_are_said() {
    let dir = tempfile::tempdir().unwrap();
    let mut es = [idr(20), slice(false, 1)].concat();
    // Remplissage (type 12), sans contrainte de place après la première tranche.
    es.extend([0, 0, 1, 0x0C, 0xFF, 0x80].repeat(65_600));
    es.extend(slice(false, 2));
    let media = open(&write_temp(&dir, "units.h264", &es));
    let run = checked(media.as_ref(), options(Enabled::default()));
    let msgs = messages(media.store(), Family::Video);
    let said: Vec<_> = msgs.iter().map(|m| (m.id.as_str(), m.severity)).collect();
    assert_eq!(said, [("vid-pass-au-cut", Severity::Info)], "{msgs:#?}");
    assert_eq!(uint(&msgs[0], "limit"), 65_536);
    assert_eq!((uint(&msgs[0], "count"), msgs[0].decode_idx), (1, Some(1)));
    let rows = media.store().unjudged(run, first_video(media.as_ref()));
    assert!(rows.unwrap().iter().any(|r| r.why == "au_cut"));
}

/// Au-delà de `MAX_SEQUENCES`, les images ne se rattachent plus à une séquence connue : elles ne
/// sont pas jugées sur les faits d'une autre, et c'est dit.
#[covers("VCONF.ROBUST.01")]
#[test]
fn too_many_sequences_are_cut_and_said() {
    let dir = tempfile::tempdir().unwrap();
    let n = MAX_SEQUENCES + 50;
    let es: Vec<u8> = (0..n)
        .flat_map(|i| idr(if i % 2 == 0 { 20 } else { 21 }))
        .collect();
    let media = open(&write_temp(&dir, "many.h264", &es));
    let run = checked(media.as_ref(), options(Enabled::default()));
    let msgs = messages(media.store(), Family::Video);
    let cut: Vec<_> = msgs
        .iter()
        .filter(|m| m.id == "vid-pass-sequences-cut")
        .collect();
    assert_eq!(cut.len(), 1);
    let last = u32::try_from(MAX_SEQUENCES - 1).unwrap();
    assert_eq!(uint(cut[0], "limit"), MAX_SEQUENCES as u64);
    assert_eq!(cut[0].decode_idx, Some(last));
    let rows = media.store().unjudged(run, first_video(media.as_ref()));
    let rows = rows.unwrap();
    assert!(
        rows.iter()
            .any(|r| r.seq == last && r.rule == "vid-output-reorder" && r.why == "sequences_cut")
    );
}

/// Corpus abîmé au hasard (graine fixe), TS et ES : la passe va au bout, ses messages restent
/// bornés.
#[covers("VCONF.ROBUST.01")]
#[test]
fn corrupted_corpus_never_panics() {
    let dir = tempfile::tempdir().unwrap();
    let mut unknown = Vec::new();
    let mut seed = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        usize::try_from(seed % n as u64).unwrap()
    };
    for name in [
        "h264_720p_closed",
        "h264_1080i_mbaff",
        "hevc_hdr10",
        "hevc_hlg14_sei",
        "mpeg2_576i_closed",
        "es_h264",
        "es_hevc",
        "es_mpeg2",
    ] {
        let clean = std::fs::read(corpus_file(name)).unwrap();
        for rate in [200, 5_000, 100_000] {
            let mut data = clean.clone();
            for _ in 0..(data.len() / rate).max(1) {
                let at = next(data.len());
                data[at] = u8::try_from(next(256)).unwrap();
            }
            let cut = data.len() - next(data.len() / 4);
            data.truncate(cut);
            // En-têtes gardés : le fichier reste ouvrable.
            data[..2_000].copy_from_slice(&clean[..2_000]);
            let ext = corpus_file(name);
            let ext = ext.extension().unwrap().to_str().unwrap();
            if ext == "ts" {
                // Octets de synchronisation gardés : trop de pertes, et ce n'est plus un TS.
                data.iter_mut().step_by(188).for_each(|b| *b = 0x47);
            }
            let media = match try_open(&write_temp(&dir, &format!("x.{ext}"), &data)) {
                Ok(m) => m,
                // Trop abîmé pour être reconnu : rien à contrôler.
                Err(OpenError::Unrecognized) => {
                    unknown.push((name, rate));
                    continue;
                }
                Err(e) => panic!("{name} : {e}"),
            };
            let enabled = Enabled::default().with(SubFamily::Dvb, true);
            let run = checked(media.as_ref(), options(enabled));
            for v in media.videos() {
                let seqs = media.syntax(v.id).unwrap().sequences(&|| false).unwrap();
                let rows = media.store().verdicts(run, v.id).unwrap();
                let bound = 60 * seqs.list.len().max(1);
                assert!(rows.len() <= bound, "{name} : {}", rows.len());
            }
            media.close();
        }
    }
    assert!(unknown.len() <= 3, "{unknown:?}");
}
