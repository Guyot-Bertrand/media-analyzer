//! Passe de conformité vidéo (M8e) d'un MP4, d'un fMP4 et d'une variante fMP4 : mêmes constats que le
//! TS dont ils viennent, jeux hors bande, pistes chiffrées, changements d'init, segments perdus ou
//! injoignables, annulation. Aucune requête ne sort de la machine.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ma_bits::{BitWriter, escape};
use ma_core::{Codec, Family, Param, Severity};
use ma_io::{IoError, Locality, NetErrorKind, ReadAt, Source, SourceImpl};
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::{NetResolver, VariantRef, open_manifest};
use ma_open::{
    BmffReader, CheckOptions, CheckState, Enabled, FormatReader, FsResolver, Input, Launch,
    Location, MediaFile, OpenOptions, Registry, Resolver, SubFamily, SyntaxAnalysis, VariantInput,
};
use ma_store::{MessageFilter, PageFrom, RunStatus, Store, StoreOptions, StoredMessage, Workspace};
use ma_testkit::bmff::{
    DefaultsIn, Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, build, es_samples,
    find_boxes, top_level,
};
use ma_testkit::hls::{HlsFixture, HlsSpec};
use ma_testkit::http::{Fault, TestServer};
use ma_testkit::{corpus_file, ffmpeg_es};
use ma_trace::covers;

const WAIT: Duration = Duration::from_secs(120);

fn store() -> Arc<Store> {
    Arc::new(Workspace::temporary().unwrap())
        .create_store(StoreOptions::default())
        .unwrap()
}

/// Fichier en mémoire, local, qui garde ses lectures.
#[derive(Debug)]
struct Counted {
    data: Vec<u8>,
    reads: Mutex<Vec<(u64, usize)>>,
    /// Durée d'une lecture, en millisecondes.
    delay: AtomicU64,
    /// Durée ajoutée par Mio demandé, en millisecondes : partage réseau lent.
    per_mib: AtomicU64,
}

impl ReadAt for Counted {
    fn len(&self) -> u64 {
        self.data.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        self.reads.lock().unwrap().push((offset, buf.len()));
        let size = self.per_mib.load(Ordering::SeqCst) * buf.len() as u64 / (1 << 20);
        std::thread::sleep(Duration::from_millis(
            self.delay.load(Ordering::SeqCst) + size,
        ));
        let from = usize::try_from(offset).unwrap().min(self.data.len());
        let n = buf.len().min(self.data.len() - from);
        buf[..n].copy_from_slice(&self.data[from..from + n]);
        Ok(n)
    }
}

impl SourceImpl for Counted {
    fn check_unchanged(&self) -> Result<(), IoError> {
        Ok(())
    }

    fn locality(&self) -> Locality {
        Locality::Local
    }
}

fn wait_index(m: &dyn MediaFile) {
    let t0 = Instant::now();
    while m.index_end().is_none() {
        assert!(t0.elapsed() < WAIT, "indexation sans fin");
        std::thread::sleep(Duration::from_millis(2));
    }
    m.index_end().unwrap().unwrap();
}

/// Ouvert et indexé par le lecteur BMFF, tête de 64 Kio, lectures suivantes comptées.
fn open_counted(data: Vec<u8>) -> (Arc<Counted>, Box<dyn MediaFile>) {
    let head = data[..data.len().min(64 << 10)].to_vec();
    let src = Arc::new(Counted {
        data,
        reads: Mutex::default(),
        delay: AtomicU64::new(0),
        per_mib: AtomicU64::new(0),
    });
    let reader = BmffReader {
        syntax: Launch::OnDemand,
        ..BmffReader::default()
    };
    let input = Input {
        location: Location::File("counted.mp4".into()),
        source: Source::Http(Arc::clone(&src) as Arc<dyn SourceImpl>),
        head,
        resolver: Arc::new(FsResolver),
        workspace: None,
    };
    let kind = reader.detect(&input.head).unwrap();
    let media = reader.open(input, kind, store()).unwrap();
    wait_index(media.as_ref());
    (src, media)
}

/// La passe à la demande ne coûte rien à l'indexation : octets lus d'avant la passe.
#[covers("VCONF.RUN.02")]
#[test]
fn index_reads_same_bytes() {
    let got = ["conf_level", "conf_level_frag", "mp4_h264_aac", "mp4_hevc"].map(|name| {
        let (src, media) = open_counted(std::fs::read(corpus_file(name)).unwrap());
        let reads = src.reads.lock().unwrap();
        let bytes: usize = reads.iter().map(|r| r.1).sum();
        drop(media);
        (name, reads.len(), bytes)
    });
    // Relevé avant l'arrivée de la passe (3b9c1553).
    let want = [
        ("conf_level", 17, 131_649),
        ("conf_level_frag", 39, 131_156),
        ("mp4_h264_aac", 237, 950_279),
        ("mp4_hevc", 238, 873_883),
    ];
    assert_eq!(got, want);
}

// ------------------------------------------------------------------ passe

fn all_families() -> CheckOptions {
    CheckOptions {
        conformance: Some(Enabled::default()),
        first: None,
    }
}

fn analysis(m: &dyn MediaFile) -> Arc<SyntaxAnalysis> {
    m.syntax_analysis().expect("contrôle vidéo du média")
}

/// Passe entière, puis son analyse.
fn checked(m: &dyn MediaFile) -> u32 {
    let sa = analysis(m);
    let run = sa.check_with(all_families()).unwrap();
    let end = sa.wait(WAIT);
    assert_eq!(end, Some(RunStatus::Complete), "{:?}", sa.failure());
    for v in m.videos() {
        assert_eq!(sa.check_state(v.id), CheckState::Done);
    }
    run
}

/// Messages du contrôle vidéo (syntaxe, conformité et passe).
fn messages(store: &Store) -> Vec<StoredMessage> {
    let f = MessageFilter {
        families: vec![Family::Video, Family::Syntax],
        ..MessageFilter::default()
    };
    let mut all = store.messages(&f, PageFrom::Start, 100_000).unwrap();
    all.retain(|m| m.family == Family::Syntax || m.id.starts_with("vid-"));
    all
}

fn ids(msgs: &[StoredMessage]) -> Vec<&str> {
    msgs.iter().map(|m| m.id.as_str()).collect()
}

fn param<'a>(m: &'a StoredMessage, name: &str) -> &'a Param {
    let found = m.params.iter().find(|(n, _)| n == name);
    &found
        .unwrap_or_else(|| panic!("{} : {name} : {:?}", m.id, m.params))
        .1
}

fn video(m: &dyn MediaFile) -> u32 {
    m.videos().first().expect("une vidéo").id
}

/// Raisons des règles non jugées de la 1re vidéo, sans doublon.
fn reasons(m: &dyn MediaFile, run: u32) -> Vec<(u32, String)> {
    let rows = m.store().unjudged(run, video(m)).unwrap();
    let mut all: Vec<_> = rows.into_iter().map(|r| (r.seq, r.why)).collect();
    all.sort();
    all.dedup();
    all
}

fn open_path(path: &Path) -> Box<dyn MediaFile> {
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
    )
    .unwrap();
    wait_index(media.as_ref());
    media
}

// ------------------------------------------------------------------ MP4 fabriqués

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
    w.u(if idr { 2 } else { 3 }, 0);
    w.se(0);
    w.ue(1);
    w.u(16, 0xA5A5);
    nal(if idr { 0x65 } else { 0x41 }, w)
}

/// Durée d'une image à 25 images par seconde (90 kHz).
const TICKS: u32 = 3_600;

/// `gops` GOP fermés de `len` images sans faute, de 160 × 128.
fn clean_es(gops: u64, len: u64) -> Vec<u8> {
    let gop = |_| {
        (0..len).flat_map(|i| [if i == 0 { sets(10) } else { vec![] }, slice(i == 0, i)].concat())
    };
    (0..gops).flat_map(gop).collect()
}

fn avc((config, samples): (Vec<u8>, Vec<SampleSpec>)) -> (SampleEntrySpec, Vec<SampleSpec>) {
    let entry = SampleEntrySpec::Avc {
        config,
        width: 160,
        height: 128,
    };
    (entry, samples)
}

/// Images de `h264_level_rate`, dont le SPS annonce un débit au-delà de son niveau.
fn faulty() -> (SampleEntrySpec, Vec<SampleSpec>) {
    let es = ffmpeg_es(&corpus_file("h264_level_rate"));
    avc(es_samples(&es, Codec::H264, 4, TICKS))
}

fn track(id: u32, entries: Vec<SampleEntrySpec>, samples: Vec<SampleSpec>) -> TrackSpec {
    TrackSpec {
        track_id: id,
        handler: *b"vide",
        timescale: 90_000,
        language: *b"und",
        entries,
        samples,
        edits: Vec::new(),
        length_size: 4,
    }
}

fn mp4(tracks: Vec<TrackSpec>) -> Vec<u8> {
    build(&Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"avc1"])),
        movie_timescale: 1000,
        tracks,
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    })
}

const RATE: &str = "vid-level-hrd-rate";

// ------------------------------------------------------------------ tests

/// Un TS et ses deux remultiplexages : mêmes règles enfreintes, aux mêmes images, mêmes règles non
/// jugées, hors de celles qui n'ont de sens qu'en TS.
#[covers("VCONF.RUN.02")]
#[test]
fn same_defects_ts_mp4_fmp4() {
    let [ts, mp4, frag] = ["h264_level_rate", "conf_level", "conf_level_frag"].map(|name| {
        let m = open_path(&corpus_file(name));
        let run = checked(m.as_ref());
        let found: Vec<_> = messages(m.store())
            .into_iter()
            .map(|x| (x.id, x.severity, x.decode_idx))
            .collect();
        let rows = m.store().verdicts(run, video(m.as_ref())).unwrap();
        let verdicts: Vec<_> = rows.into_iter().map(|r| (r.seq, r.rule, r.count)).collect();
        let only_ts = |id: &str| {
            ma_conform::RULES
                .iter()
                .any(|r| r.def.id == id && matches!(r.sub, SubFamily::Systems | SubFamily::Dvb))
        };
        let rows = m.store().unjudged(run, video(m.as_ref())).unwrap();
        let mut unjudged: Vec<_> = rows
            .into_iter()
            .filter(|r| !only_ts(&r.rule))
            .map(|r| (r.seq, r.rule, r.why))
            .collect();
        unjudged.sort();
        (found, verdicts, unjudged)
    });
    assert_eq!(ts.0, [(RATE.to_owned(), Severity::Error, Some(0))]);
    assert_eq!(mp4, ts);
    assert_eq!(frag, ts);
}

/// Jeux dans l'`avcC` seulement : jugés, situés dans l'`avcC`, et toujours connus après une image
/// abîmée ; aucun jeu n'est dit absent.
#[covers("VCONF.RUN.02")]
#[test]
fn out_of_band_params_only() {
    let (entry, mut samples) = faulty();
    // Longueur de la 1re unité hors de l'échantillon : image illisible.
    samples[30].data[0] = 0x7F;
    let data = mp4(vec![track(1, vec![entry], samples)]);
    let avcc = find_boxes(
        &data,
        &[
            *b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"stsd", *b"avc1", *b"avcC",
        ],
    );
    let (_, m) = open_counted(data);
    let run = checked(m.as_ref());
    let msgs = messages(m.store());
    assert_eq!(ids(&msgs), [RATE, "vid-pass-au-skipped"], "{msgs:#?}");
    let skipped = &msgs[1];
    assert_eq!(skipped.severity, Severity::Info);
    assert_eq!((skipped.decode_idx, skipped.track), (Some(30), Some(1)));
    assert_eq!(param(skipped, "count"), &Param::UInt(1));
    let rows = m.store().verdicts(run, 1).unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(avcc.len(), 1);
    assert!(reasons(m.as_ref(), run).contains(&(0, "au_skipped".to_owned())));
}

/// Jeux aussi portés par le flux, puis une image abîmée, puis une IDR que la table ne dit pas point
/// d'accès (l'indexation n'y remet pas les jeux) : ceux de l'`avcC` valent encore, et la
/// passe continue de juger avec eux.
#[covers("VCONF.RUN.02")]
#[test]
fn params_in_force_survive_a_damaged_sample() {
    let (entry, mut samples) = avc(es_samples(&clean_es(2, 10), Codec::H264, 4, TICKS));
    // Les jeux, précédés chacun de leur longueur.
    let mut own = Vec::new();
    let both = sets(10);
    let pps = both.windows(5).rposition(|w| w == [0, 0, 0, 1, 0x68]);
    let (sps, pps) = both.split_at(pps.unwrap());
    for set in [&sps[4..], &pps[4..]] {
        own.extend(u32::try_from(set.len()).unwrap().to_be_bytes());
        own.extend(set);
    }
    samples[3].data.splice(0..0, own);
    samples[5].data[0] = 0x7F;
    samples[10].sync = false;
    let (_, m) = open_counted(mp4(vec![track(1, vec![entry], samples)]));
    let run = checked(m.as_ref());
    let msgs = messages(m.store());
    assert_eq!(ids(&msgs), ["vid-pass-au-skipped"], "{msgs:#?}");
    // L'ordre de sortie est jugé de nouveau dès l'image suivante.
    let said = reasons(m.as_ref(), run);
    assert!(!said.iter().any(|(_, w)| w == "sets_lost"), "{said:?}");
}

/// GOP de 10 images par fragments de 2 : init, puis chaque fragment.
fn fragments() -> (Vec<u8>, Vec<Vec<u8>>) {
    let (entry, samples) = avc(es_samples(&clean_es(2, 10), Codec::H264, 4, TICKS));
    let data = build(&Mp4Spec {
        ftyp: Some((*b"iso6", vec![*b"iso6"])),
        movie_timescale: 1000,
        tracks: vec![track(1, vec![entry], samples)],
        layout: Layout::Fragmented {
            samples_per_fragment: 2,
            sidx: false,
            styp: None,
            tfdt: true,
            one_track_per_fragment: true,
            defaults_in: DefaultsIn::Trun,
        },
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    });
    let boxes = top_level(&data);
    let starts: Vec<_> = boxes
        .iter()
        .filter(|b| b.1 == *b"moof")
        .map(|b| b.0)
        .collect();
    // `mfra` éventuel : pas repris.
    let end = |k: usize| {
        let from = starts[k];
        let mdat = boxes
            .iter()
            .find(|b| b.0 > from && b.1 == *b"mdat")
            .unwrap();
        mdat.0 + mdat.2
    };
    let frags = (0..starts.len())
        .map(|k| data[starts[k]..end(k)].to_vec())
        .collect();
    (data[..starts[0]].to_vec(), frags)
}

/// Fragment absent d'un fMP4 local, au milieu d'un GOP : le trou des `tfdt` le dit, et rien n'est
/// reproché aux images qui en dépendent.
#[covers("VCONF.RUN.02")]
#[test]
fn missing_fragment_accuses_nothing() {
    let (init, frags) = fragments();
    let whole = [init.clone(), frags.concat()].concat();
    let (_, m) = open_counted(whole);
    let run = checked(m.as_ref());
    assert_eq!(ids(&messages(m.store())), [""; 0]);
    assert!(!reasons(m.as_ref(), run).iter().any(|r| r.1 == "damaged"));

    let cut = [init, frags[0].clone(), frags[2..].concat()].concat();
    let (_, m) = open_counted(cut);
    let run = checked(m.as_ref());
    let msgs = messages(m.store());
    assert_eq!(ids(&msgs), [""; 0], "{msgs:#?}");
    assert!(reasons(m.as_ref(), run).contains(&(0, "damaged".to_owned())));
}

/// Une piste chiffrée n'est pas lue : c'est dit, et aucune règle ne passe pour tenue.
#[covers("VCONF.RUN.02")]
#[test]
fn encrypted_track_skipped() {
    let (src, m) = open_counted(std::fs::read(corpus_file("mp4_cenc")).unwrap());
    let before = src.reads.lock().unwrap().len();
    let run = checked(m.as_ref());
    assert_eq!(src.reads.lock().unwrap().len(), before, "aucun octet lu");
    let msgs = messages(m.store());
    assert_eq!(ids(&msgs), ["vid-pass-encrypted"]);
    assert_eq!(msgs[0].severity, Severity::Info);
    let v = video(m.as_ref());
    assert_eq!(msgs[0].track, Some(v));
    assert_eq!(param(&msgs[0], "track"), &Param::UInt(v.into()));
    assert_eq!(reasons(m.as_ref(), run), [(0, "encrypted".to_owned())]);
}

/// Une autre entrée d'échantillon, d'autres jeux : une autre séquence, jugée sur les siens.
#[covers("VCONF.RUN.02")]
#[test]
fn config_change_opens_sequence() {
    let (first, mut samples) = avc(es_samples(&clean_es(2, 10), Codec::H264, 4, TICKS));
    let (second, mut bad) = faulty();
    for s in &mut bad {
        s.entry = 2;
    }
    samples.extend(bad);
    let (_, m) = open_counted(mp4(vec![track(1, vec![first, second], samples)]));
    let run = checked(m.as_ref());
    let msgs = messages(m.store());
    assert_eq!(ids(&msgs), [RATE], "{msgs:#?}");
    assert_eq!(msgs[0].decode_idx, Some(20));
    let rows = m.store().verdicts(run, 1).unwrap();
    assert_eq!(rows.iter().map(|r| r.seq).collect::<Vec<_>>(), [1]);
}

/// Deux vidéos : chaque message est rattaché à sa piste.
#[covers("VCONF.RUN.02")]
#[test]
fn two_videos_mp4_messages_have_track() {
    let tracks = [1, 17].map(|id| {
        let (entry, mut samples) = faulty();
        samples[7].data[0] = 0x7F;
        track(id, vec![entry], samples)
    });
    let (_, m) = open_counted(mp4(tracks.to_vec()));
    let run = checked(m.as_ref());
    let msgs = messages(m.store());
    let got: Vec<_> = msgs
        .iter()
        .map(|m| (m.id.as_str(), m.track, m.pid, m.packet))
        .collect();
    let of = |t| [RATE, "vid-pass-au-skipped"].map(|id| (id, Some(t), None, None));
    assert_eq!(got, [of(1), of(17)].concat());
    for t in [1, 17] {
        assert_eq!(m.store().verdicts(run, t).unwrap().len(), 1);
    }
}

/// Annulation au milieu d'un échantillon de 24 Mio, à 30 ms par lecture : rendue en moins de 500 ms.
#[covers("VCONF.RUN.02")]
#[test]
fn cancel_mid_sample() {
    let (entry, mut samples) = avc(es_samples(&clean_es(1, 3), Codec::H264, 4, TICKS));
    let big = 24 << 20;
    // Unité de remplissage (12).
    let mut filler = u32::try_from(big).unwrap().to_be_bytes().to_vec();
    filler.push(12);
    filler.resize(4 + big, 0xFF);
    samples[1].data.extend(filler);
    let (src, m) = open_counted(mp4(vec![track(1, vec![entry], samples)]));
    let sa = analysis(m.as_ref());
    let before = src.reads.lock().unwrap().len();
    src.delay.store(30, Ordering::SeqCst);
    sa.check_with(all_families()).unwrap();
    let t0 = Instant::now();
    while src.reads.lock().unwrap().len() < before + 6 {
        assert!(t0.elapsed() < WAIT, "{:?}", sa.check_state(1));
        std::thread::sleep(Duration::from_millis(1));
    }
    let t0 = Instant::now();
    sa.cancel();
    assert_eq!(sa.wait(Duration::from_secs(10)), Some(RunStatus::Cancelled));
    let took = t0.elapsed();
    assert!(took < Duration::from_millis(500), "{took:?}");
    let reads = src.reads.lock().unwrap();
    let read: usize = reads[before..].iter().map(|r| r.1).sum();
    assert!(read < big / 2, "{read} octets lus");
}

/// Annulation pendant la relecture d'un échantillon de 24 Mio pour les faits de la 1re séquence : la
/// lecture ne va pas au bout.
#[covers("VCONF.RUN.02")]
#[test]
fn cancel_while_reading_the_facts() {
    let (entry, mut samples) = avc(es_samples(&clean_es(1, 3), Codec::H264, 4, TICKS));
    let big = 24 << 20;
    let mut filler = u32::try_from(big).unwrap().to_be_bytes().to_vec();
    filler.push(12);
    filler.resize(4 + big, 0xFF);
    samples[0].data.extend(filler);
    let (src, m) = open_counted(mp4(vec![track(1, vec![entry], samples)]));
    let sa = analysis(m.as_ref());
    src.reads.lock().unwrap().clear();
    src.per_mib.store(60, Ordering::SeqCst);
    sa.check_with(all_families()).unwrap();
    // 1re lecture : l'image ; 2e, du même octet : les faits.
    let again = || {
        let reads = src.reads.lock().unwrap();
        let first = reads.first().map(|r| r.0);
        reads.iter().filter(|r| Some(r.0) == first).count() > 1
    };
    let t0 = Instant::now();
    while !again() {
        assert!(t0.elapsed() < WAIT, "{:?}", sa.check_state(1));
        std::thread::sleep(Duration::from_millis(1));
    }
    cancelled_quickly(&sa);
}

/// Le contrôle en cours, annulé, s'arrête en moins de 500 ms.
fn cancelled_quickly(sa: &SyntaxAnalysis) {
    let t0 = Instant::now();
    sa.cancel();
    assert_eq!(sa.wait(Duration::from_secs(30)), Some(RunStatus::Cancelled));
    let took = t0.elapsed();
    assert!(took < Duration::from_millis(500), "{took:?}");
}

/// MP4 en HTTP dont le serveur ne répond plus : l'annulation n'attend pas la requête en cours.
#[covers("VCONF.RUN.02")]
#[test]
fn cancel_interrupts_the_request() {
    let path = corpus_file("conf_level");
    let name = format!("/{}", path.file_name().unwrap().to_str().unwrap());
    let server = TestServer::start(path.parent().unwrap().to_owned());
    let client = Arc::new(HttpClient::new(HttpConfig::default()).unwrap());
    let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::remote(
        client,
        Arc::new(AtomicBool::new(false)),
        Arc::new(FsResolver),
    ));
    let media = Registry::mvp_opts(OpenOptions {
        syntax: Launch::OnDemand,
        ..OpenOptions::default()
    })
    .open(
        Location::Url(server.url(&name)),
        resolver,
        &Arc::new(Workspace::temporary().unwrap()),
        StoreOptions::default(),
    )
    .unwrap();
    wait_index(media.as_ref());
    server.fault(&name, Fault::Stall);
    let before = server.requests().len();
    let sa = analysis(media.as_ref());
    sa.check_with(all_families()).unwrap();
    wait_request(&server, before);
    cancelled_quickly(&sa);
}

fn wait_request(server: &TestServer, before: usize) {
    let t0 = Instant::now();
    while server.requests().len() == before {
        assert!(t0.elapsed() < WAIT, "aucune requête");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Segment retenu par le serveur : l'annulation ne l'attend pas, et une nouvelle passe le lit.
#[covers("VCONF.RUN.02")]
#[test]
fn cancel_interrupts_a_segment() {
    for spec in [
        HlsSpec::fmp4("hls_cmaf", 1, 4),
        HlsSpec::new("ts_ref", 1, 4),
    ] {
        let env = fixture(&spec);
        let m = env.media.as_ref();
        evict(&env.ws, m);
        let path = env.fx.as_ref().unwrap().segment(0, 0);
        env.server.fault(&path, Fault::Stall);
        let before = env.server.requests().len();
        let sa = analysis(m);
        sa.check_with(all_families()).unwrap();
        wait_request(&env.server, before);
        cancelled_quickly(&sa);
        env.server.clear_faults(&path);
        checked(m);
    }
}

/// Le contrôle de la vidéo n'est pas « fini », et rien de ce qu'il a lu ne se lit comme acquis.
fn assert_nothing_holds(sa: &SyntaxAnalysis, video: u32, case: &str) {
    let status = sa.status(video).unwrap();
    assert!(
        matches!(status.state, CheckState::Stopped { .. }) && status.settled_to == 0,
        "{case} : {status:?}"
    );
}

/// Fichier réécrit, à la même taille, entre l'index et la passe : elle échoue et le dit, que son
/// nouveau contenu se lise encore ou non, et même trop court pour un contrôle en cours de lecture.
#[covers("VCONF.RUN.02")]
#[test]
fn rewritten_file_fails_the_pass() {
    let of = |gops| {
        mp4(vec![{
            let (entry, samples) = avc(es_samples(&clean_es(gops, 10), Codec::H264, 4, TICKS));
            track(1, vec![entry], samples)
        }])
    };
    let (long, short) = (of(8), of(2));
    let mdat = long.windows(4).position(|w| w == b"mdat").unwrap() + 4;
    let mut unreadable = long.clone();
    unreadable[mdat..].fill(0xFF);
    for (case, clean, bytes) in [
        ("illisible", &long, &unreadable),
        ("lisible", &long, &long),
        ("lisible, 20 images", &short, &short),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("f.mp4");
        std::fs::write(&path, clean).unwrap();
        let m = open_path(&path);
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&path, bytes).unwrap();
        let sa = analysis(m.as_ref());
        sa.check_with(all_families()).unwrap();
        assert_eq!(sa.wait(WAIT), Some(RunStatus::Failed), "{case}");
        let why = format!("{:?}", sa.failure());
        assert!(why.contains("Modified"), "{case} : {why}");
        assert_nothing_holds(&sa, 1, case);
    }
}

// ------------------------------------------------------------------ variantes HLS

struct Env {
    // Ordre de `Drop` : le serveur s'arrête avant que le dossier servi disparaisse.
    server: TestServer,
    fx: Option<HlsFixture>,
    _tmp: Option<tempfile::TempDir>,
    ws: Arc<Workspace>,
    media: Box<dyn MediaFile>,
}

/// Variante 0 de `master`, servie depuis `dir`, indexée jusqu'au bout.
fn variant(
    dir: &Path,
    master: &str,
    fx: Option<HlsFixture>,
    tmp: Option<tempfile::TempDir>,
) -> Env {
    let server = TestServer::start(dir.to_path_buf());
    let cancel = Arc::new(AtomicBool::new(false));
    let client = Arc::new(HttpClient::new(HttpConfig::default()).unwrap());
    let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::remote(
        client,
        Arc::clone(&cancel),
        Arc::new(FsResolver),
    ));
    let ws = Arc::new(Workspace::temporary().unwrap());
    let manifest = open_manifest(
        &Location::Url(server.url(master)),
        &resolver,
        &AtomicBool::new(false),
    )
    .unwrap();
    let input = VariantInput {
        resolver,
        cache: ws.create_seg_cache().unwrap(),
        cancel,
        workspace: Arc::clone(&ws),
        reconstructed: None,
        dash_indexes: None,
    };
    let store = ws.create_store(StoreOptions::default()).unwrap();
    let media = Registry::mvp_opts(OpenOptions {
        syntax: Launch::OnDemand,
        ..OpenOptions::default()
    })
    .open_variant(&manifest, VariantRef::Variant(0), input, store)
    .unwrap();
    wait_index(media.as_ref());
    Env {
        server,
        fx,
        _tmp: tmp,
        ws,
        media,
    }
}

fn fixture(spec: &HlsSpec) -> Env {
    let fx = HlsFixture::build(spec);
    let (dir, master) = (fx.dir().to_path_buf(), fx.master().to_owned());
    variant(&dir, &master, Some(fx), None)
}

/// H.264, HEVC, H.264 (`EXT-X-MAP` à chaque changement), 100 images chacun ; `patch` : init et
/// segments HEVC.
fn three_codecs(patch: impl Fn(&mut Vec<u8>)) -> Env {
    use std::fmt::Write as _;
    let src = corpus_file("dash_multiperiod");
    let src = src.parent().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let mut pl = String::from(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:0\n\
         #EXT-X-PLAYLIST-TYPE:VOD\n",
    );
    for (part, dir, segs) in [(0, "", [1, 2]), (1, "p1/", [1, 2]), (2, "", [3, 4])] {
        let mut bytes = std::fs::read(src.join(format!("{dir}init-0.m4s"))).unwrap();
        if part == 1 {
            patch(&mut bytes);
        }
        std::fs::write(tmp.path().join(format!("i{part}.mp4")), bytes).unwrap();
        writeln!(pl, "#EXT-X-MAP:URI=\"i{part}.mp4\"").unwrap();
        for k in segs {
            let name = format!("s{part}-{k}.m4s");
            let from = src.join(format!("{dir}seg-0-{k}.m4s"));
            let mut bytes = std::fs::read(from).unwrap();
            if part == 1 {
                patch(&mut bytes);
            }
            std::fs::write(tmp.path().join(&name), bytes).unwrap();
            writeln!(pl, "#EXTINF:2.0,\n{name}").unwrap();
        }
    }
    pl.push_str("#EXT-X-ENDLIST\n");
    std::fs::write(tmp.path().join("v.m3u8"), pl).unwrap();
    std::fs::write(
        tmp.path().join("master.m3u8"),
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000000\nv.m3u8\n",
    )
    .unwrap();
    let dir = tmp.path().to_path_buf();
    variant(&dir, "master.m3u8", None, Some(tmp))
}

/// Aucun constat : les seuls messages sont des informations de la passe.
fn assert_silent(msgs: &[StoredMessage]) {
    let wrong: Vec<_> = msgs
        .iter()
        .filter(|m| m.severity != Severity::Info)
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Variante fMP4 saine, contrôlée jusqu'au bout sans rien redemander au serveur.
#[covers("VCONF.RUN.02")]
#[test]
fn hls_fmp4_variant_checked() {
    let env = fixture(&HlsSpec::fmp4("hls_cmaf", 1, 4));
    let before = env.server.requests().len();
    let run = checked(env.media.as_ref());
    assert_eq!(env.server.requests().len(), before);
    let msgs = messages(env.media.store());
    assert_eq!(ids(&msgs), [""; 0], "{msgs:#?}");
    let said = reasons(env.media.as_ref(), run);
    assert!(!said.iter().any(|(_, w)| w == "no_facts"), "{said:?}");
}

/// Chaque codec est jugé par les règles du sien : un niveau HEVC trop bas est vu à la 1re image HEVC,
/// et rien n'est reproché aux parties H.264.
#[covers("VCONF.RUN.02")]
#[test]
fn codec_change_opens_checker() {
    let env = three_codecs(|_| {});
    let run = checked(env.media.as_ref());
    let msgs = messages(env.media.store());
    assert_eq!(ids(&msgs), [""; 0], "{msgs:#?}");
    let said = reasons(env.media.as_ref(), run);
    assert!(!said.iter().any(|(_, w)| w == "no_facts"), "{said:?}");

    // SPS HEVC, hors bande et dans le flux : general_level_idc de 2.1 à 1.
    let env = three_codecs(|bytes| {
        let sps = [0x3F, 0xA0, 0x05, 0x02, 0x01, 0x71];
        let at: Vec<_> = (0..bytes.len() - 6)
            .filter(|&i| bytes[i..i + 6] == sps)
            .collect();
        assert_ne!(at, [] as [usize; 0]);
        for i in at {
            bytes[i] = 30;
        }
    });
    let run = checked(env.media.as_ref());
    let v = video(env.media.as_ref());
    let msgs = messages(env.media.store());
    assert!(ids(&msgs).contains(&"vid-level-size"), "{msgs:#?}");
    for m in msgs.iter().filter(|m| m.severity != Severity::Info) {
        let at = m.decode_idx.unwrap();
        assert!((100..200).contains(&at), "{m:?}");
        assert_eq!(m.track, Some(v));
    }
    let rows = env.media.store().verdicts(run, v).unwrap();
    assert!(rows.iter().all(|r| r.seq == 1), "{rows:?}");
}

/// `EXT-X-DISCONTINUITY` devant une image qui n'est pas un point d'accès : ses références ne sont pas
/// dans la variante, rien ne lui est reproché.
#[covers("VCONF.RUN.02")]
#[test]
fn discontinuity_inside_a_gop_accuses_nothing() {
    use std::fmt::Write as _;
    let (init, frags) = fragments();
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("i.mp4"), init).unwrap();
    let mut pl = String::from(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:1\n#EXT-X-PLAYLIST-TYPE:VOD\n\
         #EXT-X-MAP:URI=\"i.mp4\"\n",
    );
    for (k, bytes) in frags.iter().enumerate().filter(|(k, _)| *k != 1) {
        if k == 2 {
            pl.push_str("#EXT-X-DISCONTINUITY\n");
        }
        std::fs::write(tmp.path().join(format!("{k}.m4s")), bytes).unwrap();
        writeln!(pl, "#EXTINF:0.08,\n{k}.m4s").unwrap();
    }
    pl.push_str("#EXT-X-ENDLIST\n");
    std::fs::write(tmp.path().join("v.m3u8"), pl).unwrap();
    std::fs::write(
        tmp.path().join("master.m3u8"),
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000000\nv.m3u8\n",
    )
    .unwrap();
    let dir = tmp.path().to_path_buf();
    let env = variant(&dir, "master.m3u8", None, Some(tmp));
    let run = checked(env.media.as_ref());
    let msgs = messages(env.media.store());
    assert_eq!(ids(&msgs), [""; 0], "{msgs:#?}");
    assert!(reasons(env.media.as_ref(), run).contains(&(0, "damaged".to_owned())));
}

/// Segment absent dès l'indexation : ses images n'existent pas, rien n'est reproché aux suivantes.
#[covers("VCONF.RUN.02")]
#[test]
fn missing_segment_skipped() {
    let mut spec = HlsSpec::fmp4("hls_cmaf", 1, 4);
    spec.removed.push((0, 2));
    let env = fixture(&spec);
    let run = checked(env.media.as_ref());
    assert_silent(&messages(env.media.store()));
    let said = reasons(env.media.as_ref(), run);
    assert!(said.iter().any(|(_, w)| w == "damaged"), "{said:?}");
}

/// Vide le cache des segments : la passe devra les redemander, sauf le dernier, resté en mémoire.
fn evict(ws: &Workspace, m: &dyn MediaFile) {
    clear_cache(ws);
    let au = m.source(video(m)).unwrap();
    au.read_au(au.len() - 1, &mut Vec::new()).unwrap();
    clear_cache(ws);
}

fn clear_cache(ws: &Workspace) {
    for e in std::fs::read_dir(ws.dir()).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "segs") {
            for f in std::fs::read_dir(&p).unwrap() {
                std::fs::remove_file(f.unwrap().path()).unwrap();
            }
        }
    }
}

/// Segment injoignable au moment de la passe : le reste est contrôlé, la vraie cause est dite, et une
/// passe relancée quand le serveur répond le contrôle.
#[covers("VCONF.RUN.02")]
#[test]
fn unreachable_segment_is_said() {
    let env = fixture(&HlsSpec::fmp4("hls_cmaf", 1, 4));
    let m = env.media.as_ref();
    let path = env.fx.as_ref().unwrap().segment(0, 1);
    evict(&env.ws, m);
    env.server.fault(&path, Fault::NotFound);
    let run = checked(m);
    let msgs = messages(m.store());
    assert_eq!(ids(&msgs), ["vid-pass-segments-unreachable"], "{msgs:#?}");
    let got = &msgs[0];
    assert_eq!(got.severity, Severity::Info);
    assert_eq!((got.decode_idx, got.track), (Some(50), Some(video(m))));
    for (name, want) in [
        ("count", 50),
        ("segments", 1),
        ("first", 50),
        ("status", 404),
    ] {
        assert_eq!(param(got, name), &Param::UInt(want), "{name}");
    }
    assert_eq!(param(got, "error"), &Param::Text("status".into()));
    assert_eq!(param(got, "advice"), &Param::Text("server".into()));
    let why = reasons(m, run);
    assert!(
        why.iter().any(|(_, w)| w == "segment_unreachable"),
        "{why:?}"
    );
    assert!(!why.iter().any(|(_, w)| w == "au_skipped"), "{why:?}");

    env.server.clear_faults(&path);
    let run = checked(m);
    assert_eq!(ids(&messages(m.store())), [""; 0]);
    assert!(
        !reasons(m, run)
            .iter()
            .any(|(_, w)| w == "segment_unreachable")
    );
}

/// De même pour une variante en TS : images nommées par leur PID, aucune faute reprochée aux voisines.
#[covers("VCONF.RUN.01")]
#[test]
fn unreachable_ts_segment_is_said() {
    let env = fixture(&HlsSpec::new("ts_ref", 1, 4));
    let m = env.media.as_ref();
    checked(m);
    let clean = messages(m.store());
    let path = env.fx.as_ref().unwrap().segment(0, 1);
    evict(&env.ws, m);
    env.server.fault(&path, Fault::NotFound);
    let run = checked(m);
    let mut msgs = messages(m.store());
    let at = msgs
        .iter()
        .position(|x| x.id == "vid-pass-segments-unreachable")
        .unwrap_or_else(|| panic!("{msgs:#?}"));
    let got = msgs.remove(at);
    assert_eq!(got.pid.map(u32::from), Some(video(m)));
    assert_eq!(param(&got, "segments"), &Param::UInt(1));
    assert_eq!(param(&got, "status"), &Param::UInt(404));
    assert_eq!(ids(&msgs), ids(&clean), "{msgs:#?}");
    let why = reasons(m, run);
    assert!(why.iter().any(|(_, w)| w == "segment_unreachable"));
}

/// Serveur arrêté : la passe échoue, avec l'erreur du réseau.
#[covers("VCONF.RUN.02")]
#[test]
fn stopped_server_fails_with_the_cause() {
    let env = fixture(&HlsSpec::fmp4("hls_cmaf", 1, 4));
    evict(&env.ws, env.media.as_ref());
    let Env { server, media, .. } = env;
    drop(server);
    let sa = analysis(media.as_ref());
    sa.check_with(all_families()).unwrap();
    assert_eq!(sa.wait(WAIT), Some(RunStatus::Failed));
    let failure = format!("{:?}", sa.failure());
    let kind = format!("{:?}", NetErrorKind::Unreachable);
    assert!(failure.contains(&kind), "{failure}");
}

/// Un flux tout IDR ou d'une seule image n'a rien à comparer : ce n'est pas un contrôle manqué. Des PTS
/// tous égaux en sont un.
#[covers("VCONF.RUN.02", "SHEET.VERDICT.01")]
#[test]
fn nothing_to_compare_is_not_a_gap() {
    let gaps = |(entry, samples)| {
        let (_, media) = open_counted(mp4(vec![track(1, vec![entry], samples)]));
        let run = checked(media.as_ref());
        assert_eq!(ids(&messages(media.store())), [""; 0]);
        let id = video(media.as_ref());
        let why = reasons(media.as_ref(), run);
        let idle = why.contains(&(0, "not_compared".to_owned()));
        let gaps = analysis(media.as_ref()).gaps(run, id).unwrap();
        (
            idle,
            gaps.iter().map(|g| (g.rule, g.why)).collect::<Vec<_>>(),
        )
    };
    let of = |gops, len| avc(es_samples(&clean_es(gops, len), Codec::H264, 4, TICKS));
    assert_eq!(gaps(of(50, 1)), (true, vec![]), "tout IDR");
    assert_eq!(gaps(of(1, 1)), (true, vec![]), "une image");
    assert_eq!(gaps(of(4, 12)), (false, vec![]), "GOP ordinaire");
    let (entry, mut samples) = of(4, 12);
    // Toutes les images d'un GOP présentées au même instant.
    for (n, s) in samples.iter_mut().enumerate() {
        s.cts = (11 - i32::try_from(n % 12).unwrap()) * i32::try_from(TICKS).unwrap();
    }
    let (_, stuck) = gaps((entry, samples));
    assert_eq!(stuck, [(Some("vid-output-pts-order"), "uncomparable")]);
}
