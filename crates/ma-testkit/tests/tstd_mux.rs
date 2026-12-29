//! Multiplexeur à instants exacts, relu par un lecteur naïf écrit ici.

use ma_core::{Codec, StampFlags};
use ma_testkit::tstd_mux::{
    AUDIO_PID, PCR_PID, PMT_PID, PacketPlan, TestAu, TstdMux, VIDEO_PID, slot_tick,
};

/// 1 000 paquets par seconde : un paquet toutes les 27 000 périodes de 27 MHz.
const RATE: u64 = 1_504_000;
const SLOT: i64 = 27_000;
const PTS_DTS: StampFlags = StampFlags::PTS.with(StampFlags::DTS);

/// Paquet relu.
#[derive(Debug, Clone)]
struct Read {
    pid: u16,
    start: bool,
    cc: u8,
    discontinuity: bool,
    pcr: Option<i64>,
    payload: Vec<u8>,
}

fn read(ts: &[u8]) -> Vec<Read> {
    assert_eq!(ts.len() % 188, 0);
    ts.chunks(188)
        .map(|p| {
            assert_eq!(p[0], 0x47);
            let (mut at, mut discontinuity, mut pcr) = (4, false, None);
            if p[3] & 0x20 != 0 {
                at = 5 + usize::from(p[4]);
                if p[4] > 0 {
                    discontinuity = p[5] & 0x80 != 0;
                    if p[5] & 0x10 != 0 {
                        let v = p[6..12].iter().fold(0, |a, &b| a << 8 | i64::from(b));
                        pcr = Some((v >> 15) * 300 + (v & 0x1FF));
                    }
                }
            }
            assert_eq!(p[3] & 0x10 != 0, at < 188);
            Read {
                pid: u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]),
                start: p[1] & 0x40 != 0,
                cc: p[3] & 0x0F,
                discontinuity,
                pcr,
                payload: p[at..].to_vec(),
            }
        })
        .collect()
}

fn stamp(b: &[u8]) -> i64 {
    let v = |i: usize| i64::from(b[i]);
    (v(0) >> 1 & 7) << 30 | v(1) << 22 | (v(2) >> 1) << 15 | v(3) << 7 | v(4) >> 1
}

/// PES d'un PID : (`PTS_DTS_flags`, horodatages, charge utile).
fn pes(packets: &[Read], pid: u16) -> Vec<(u8, Vec<i64>, Vec<u8>)> {
    let mut raw: Vec<Vec<u8>> = Vec::new();
    for p in packets.iter().filter(|p| p.pid == pid) {
        if p.start {
            raw.push(Vec::new());
        }
        raw.last_mut().unwrap().extend(&p.payload);
    }
    raw.iter()
        .map(|b| {
            assert_eq!(b[..3], [0, 0, 1]);
            let end = 9 + usize::from(b[8]);
            let stamps = b[9..end].chunks(5).map(stamp).collect();
            (b[7] >> 6, stamps, b[end..].to_vec())
        })
        .collect()
}

fn au(len: usize, dts: i64, stamps: StampFlags) -> TestAu {
    TestAu {
        bytes: vec![0xAB; len],
        pts: dts + 3600,
        dts: Some(dts),
        stamps,
    }
}

fn plan(slot: i64, adaptation: u8, payload: usize) -> PacketPlan {
    PacketPlan {
        at: slot * SLOT,
        pid: VIDEO_PID,
        adaptation,
        payload,
        duplicate: false,
    }
}

/// (rang, PCR) des paquets qui en portent un.
fn pcrs_of(packets: &[Read]) -> Vec<(i64, i64)> {
    (0..)
        .zip(packets)
        .filter_map(|(n, p)| Some((n, p.pcr?)))
        .collect()
}

/// Instant du 1er octet du paquet `n`, interpolé entre les deux PCR qui l'encadrent, chacun compté à
/// l'octet 10 de son paquet ; après le dernier, au débit du dernier intervalle.
fn from_pcr(pcrs: &[(i64, i64)], n: i64) -> i64 {
    let next = pcrs.partition_point(|p| p.0 < n).clamp(1, pcrs.len() - 1);
    let (from, to) = (pcrs[next - 1], pcrs[next]);
    from.1 + ((n - from.0) * 188 - 10) * (to.1 - from.1) / ((to.0 - from.0) * 188)
}

/// Chaque paquet est à l'instant du plan, tel que le donnent les PCR du flux.
#[test]
fn packets_land_at_planned_ticks() {
    // En-tête PES de 19 octets : 184 + 184 + 100 octets, puis 60.
    let aus = vec![
        au(449, 90_000, PTS_DTS.with(StampFlags::OWN_PES)),
        au(41, 93_600, PTS_DTS.with(StampFlags::OWN_PES)),
    ];
    let mut placed = vec![
        plan(7, 0, 184),
        plan(8, 0, 184),
        plan(38, 0, 184),
        plan(203, 84, 100),
        plan(217, 124, 60),
    ];
    placed[2].duplicate = true;
    let (ts, arrivals) = TstdMux::constant(RATE)
        .video(Codec::H264, aus)
        .place(placed.clone())
        .build();
    let packets = read(&ts);
    assert_eq!(packets.len(), arrivals.len());

    let pcrs = pcrs_of(&packets);
    for (n, &at) in (0..).zip(&arrivals) {
        assert_eq!(at, n * SLOT);
        assert!((from_pcr(&pcrs, n) - at).abs() <= 1, "paquet {n}");
    }
    assert!(pcrs.windows(2).all(|w| w[1].1 - w[0].1 <= 40 * 27_000));
    assert_eq!(
        pcrs.last().unwrap().0 + 1,
        i64::try_from(packets.len()).unwrap()
    );

    let video: Vec<(i64, usize)> = (0..)
        .zip(&packets)
        .filter(|(_, p)| p.pid == VIDEO_PID)
        .map(|(n, p)| (n * SLOT, p.payload.len()))
        .collect();
    let want: Vec<(i64, usize)> = placed.iter().map(|p| (p.at, p.payload)).collect();
    assert_eq!(video, want);
    // Ailleurs : PCR, tables, bourrage.
    for p in packets.iter().filter(|p| p.pid != VIDEO_PID) {
        assert!([0, PMT_PID, PCR_PID, 0x1FFF].contains(&p.pid), "{p:?}");
    }
    // Le doublon répète compteur et charge ; les PES relus sans lui sont ceux d'origine.
    let of_video: Vec<&Read> = packets.iter().filter(|p| p.pid == VIDEO_PID).collect();
    let cc: Vec<u8> = of_video.iter().map(|p| p.cc).collect();
    assert_eq!(cc, [0, 1, 1, 2, 3]);
    assert_eq!(of_video[1].payload, of_video[2].payload);
    let kept: Vec<Read> = [0, 1, 3, 4].map(|k| of_video[k].clone()).to_vec();
    assert_eq!(
        pes(&kept, VIDEO_PID),
        [
            (3, vec![93_600, 90_000], vec![0xAB; 449]),
            (3, vec![97_200, 93_600], vec![0xAB; 41]),
        ]
    );
}

/// Un débit qui ne donne pas d'instants entiers : au tick près.
#[test]
fn ticks_of_an_uneven_rate_are_rounded() {
    assert_eq!(slot_tick(RATE, 3), 3 * SLOT);
    // 188 × 8 × 27e6 / 1e6 = 40 608 ; à 7 Mb/s : 5 801,14.
    assert_eq!(slot_tick(1_000_000, 2), 81_216);
    assert_eq!(slot_tick(7_000_000, 7), 40_608);
    assert_eq!(slot_tick(7_000_000, 1), 5801);
}

#[test]
#[should_panic(expected = "hors de la grille")]
fn off_grid_plan_is_refused() {
    let mut p = plan(7, 0, 184);
    p.at += 1;
    let _ = TstdMux::constant(RATE).place(vec![p]).build();
}

#[test]
#[should_panic(expected = "plus d'une minute")]
fn unreachable_stamp_is_refused() {
    let late = au(10, 100 * 90_000, PTS_DTS.with(StampFlags::OWN_PES));
    let _ = TstdMux::constant(RATE)
        .video(Codec::H264, vec![late])
        .build();
}

#[test]
fn stamps_are_written_as_asked() {
    let own = StampFlags::OWN_PES;
    let aus = vec![
        au(10, 90_000, PTS_DTS.with(own)),
        au(20, 93_600, StampFlags::NONE),
        au(30, 97_200, StampFlags::PTS.with(own)),
        au(40, 100_800, StampFlags::FORBIDDEN.with(own)),
        au(50, 104_400, own),
    ];
    let (ts, _) = TstdMux::constant(RATE).video(Codec::Hevc, aus).build();
    let got: Vec<(u8, Vec<i64>, usize)> = pes(&read(&ts), VIDEO_PID)
        .into_iter()
        .map(|(f, s, b)| (f, s, b.len()))
        .collect();
    assert_eq!(
        got,
        [
            (3, vec![93_600, 90_000], 30),
            (2, vec![100_800], 30),
            (1, vec![100_800], 40),
            (0, vec![], 50),
        ]
    );
    // Bouclage : écrits modulo 2^33.
    let wrapped = au(60, (1 << 33) + 5, PTS_DTS.with(own));
    let (ts, _) = TstdMux::constant(RATE)
        .video(Codec::Hevc, vec![wrapped])
        .discontinuity_at(0, (1 << 33) - 900)
        .build();
    assert_eq!(pes(&read(&ts), VIDEO_PID)[0].1, [3605, 5]);
}

/// Trames de 24 ms, dont les PTS prennent 100 ms de retard par heure.
#[test]
fn audio_drifts_by_the_asked_amount() {
    let (ts, _) = TstdMux::constant(RATE).audio(2500, 100).build();
    let frames = pes(&read(&ts), AUDIO_PID);
    assert_eq!(frames.len(), 2500);
    for (k, (flags, stamps, bytes)) in (0..).zip(&frames) {
        // 60 s : 100 ms/h font 1 tick de 90 kHz par 36 000.
        assert_eq!(
            (*flags, stamps[0]),
            (2, 90_000 + k * 2160 + k * 2160 / 36_000)
        );
        assert_eq!((bytes.len(), bytes[0], bytes[1]), (96, 0xFF, 0xFD));
    }
}

#[test]
fn discontinuity_opens_a_new_base() {
    let video = vec![
        au(100, (1 << 33) + 45_000, PTS_DTS.with(StampFlags::OWN_PES)),
        au(100, 900_000_000, PTS_DTS.with(StampFlags::OWN_PES)),
    ];
    let (ts, arrivals) = TstdMux::constant(RATE)
        .video(Codec::Mpeg2, video)
        .discontinuity_at(0, (1 << 33) - 900)
        .discontinuity_at(700, 899_991_000)
        .build();
    let packets = read(&ts);
    let pcrs: Vec<(usize, i64, bool)> = (0..)
        .zip(&packets)
        .filter_map(|(n, p)| Some((n, p.pcr?, p.discontinuity)))
        .collect();
    // L'horloge part 10 ms avant son bouclage ; l'instant du paquet n'en dépend pas.
    let wrap = (1_i64 << 33) * 300;
    for &(n, pcr, _) in pcrs.iter().filter(|p| p.0 < 700) {
        let at = arrivals[n] + 10 * SLOT / 188;
        assert!(((wrap - 270_000 + at) % wrap - pcr).abs() <= 1, "{n}");
    }
    let new: Vec<_> = pcrs.iter().filter(|p| p.0 >= 700).collect();
    for (n, pcr, _) in &new {
        let at = arrivals[*n] - 700 * SLOT + 10 * SLOT / 188;
        assert!((899_991_000 * 300 + at - pcr).abs() <= 1, "{n}");
    }
    let announced: Vec<usize> = pcrs.iter().filter(|p| p.2).map(|p| p.0).collect();
    assert_eq!(announced, [new[0].0]);
    // La 2e access unit attend sa base.
    let starts: Vec<usize> = (0..packets.len())
        .filter(|&n| packets[n].pid == VIDEO_PID && packets[n].start)
        .collect();
    assert!(starts.len() == 2 && starts[1] >= 700, "{starts:?}");
}

/// Paquets nuls retirés : les PCR gardent leur valeur, et les paquets qui restent entre deux PCR s'y
/// répartissent à un débit plus faible.
#[test]
fn dropped_packets_slow_their_interval_down() {
    let far = PacketPlan {
        pid: 0x300,
        ..plan(500, 0, 184)
    };
    let mux = TstdMux::constant(RATE).place(vec![far]);
    let (whole, all) = mux.clone().build();
    let (cut, times) = mux
        .clone()
        .drop_packets(100..110)
        .drop_packets(200..201)
        .build();
    let gone = |n: usize| (100..110).contains(&n) || n == 200;
    let want: Vec<u8> = (0..)
        .zip(whole.chunks(188))
        .filter(|(n, _)| !gone(*n))
        .flat_map(|(_, p)| p.to_vec())
        .collect();
    assert_eq!(cut, want);
    let packets = read(&cut);
    let pcrs = pcrs_of(&packets);
    assert_eq!(times.len(), packets.len());
    for (n, &at) in (0..).zip(&times).skip(3) {
        assert!((from_pcr(&pcrs, n) - at).abs() <= 1, "paquet {n}");
    }
    // PCR aux rangs 82 et 122 : 40 ms pour 30 paquets au lieu de 40.
    assert_eq!((pcrs[2].0, pcrs[3].0), (82, 112));
    assert!(
        (times[99] - (99 * SLOT + 152_521)).abs() <= 1,
        "{}",
        times[99]
    );
    // Les intervalles entiers ne bougent pas.
    assert_eq!(times[..83], all[..83]);
    assert_eq!(times[113..150], all[123..160]);

    // PCR aux rangs 442, 482 et 501. Sans le dernier, la fin du flux garde le débit de l'intervalle
    // 442 à 482, amputé (40 places pour 30 paquets) ; les paquets retirés après 482 n'y font rien.
    let (cut, times) = mux
        .drop_packets(450..460)
        .drop_packets(490..495)
        .drop_packets(501..502)
        .build();
    let pcrs = pcrs_of(&read(&cut));
    assert_eq!(pcrs.last().unwrap().0, 482 - 10);
    assert_eq!(times.len(), 501 - 15);
    for (n, &at) in (0..).zip(&times).skip(473) {
        assert!((from_pcr(&pcrs, n) - at).abs() <= 1, "paquet {n}");
        assert!(
            (at - times[473] - (n - 473) * SLOT * 40 / 30).abs() <= 1,
            "paquet {n}"
        );
    }
}

/// Entre le dernier PCR d'une base et le premier de la suivante : débit de l'intervalle précédent.
#[test]
fn dropped_packets_between_bases_keep_the_old_rate() {
    let far = PacketPlan {
        pid: 0x300,
        ..plan(300, 0, 184)
    };
    let (cut, times) = TstdMux::constant(RATE)
        .place(vec![far])
        .discontinuity_at(130, 5_000_000)
        .drop_packets(90..110)
        .drop_packets(125..128)
        .build();
    let packets = read(&cut);
    // PCR aux rangs 82, 122 et 162 avant retrait.
    let new = packets.iter().position(|p| p.discontinuity).unwrap();
    assert_eq!(new, 162 - 23);
    let old: Vec<(i64, i64)> = pcrs_of(&packets[..new]);
    for (n, &at) in (0..).zip(&times[..new]).skip(3) {
        assert!((from_pcr(&old, n) - at).abs() <= 1, "paquet {n}");
    }
    // La nouvelle base suit sans trou, à son propre débit.
    let at = i64::try_from(new).unwrap();
    assert!((from_pcr(&old, at) - times[new]).abs() <= 1);
    assert!(times.is_sorted());
    for (k, &t) in (0..).zip(&times[new..]).skip(1) {
        // Octet 10 du PCR à l'ancien débit (2 places par paquet), puis débit plein.
        assert!(
            (t - times[new] - k * SLOT - 10 * SLOT / 188).abs() <= 1,
            "+{k}"
        );
    }
}
