//! Instants d'arrivée, tronçons et marge, comparés aux instants du multiplexeur de test et à des
//! valeurs calculées à la main.

use ma_core::{Codec, StampFlags, TsUnwrapper, VecSink};
use ma_testkit::tstd_mux::{PacketPlan, TestAu, TstdMux, VIDEO_PID};
use ma_timing::{
    ArrivalMap, BreakCause, Certainty, MAX_SEGMENTS, PcrPoint, Segment, TICKS, UnjudgedWhy, WINDOW,
    margin,
};
use ma_trace::covers;
use ma_ts::{PacketFormat, PacketScanner};

use Certainty::{Exact, Extrapolated};

/// 1 000 paquets par seconde.
const RATE: u64 = 1_504_000;
const SLOT: i64 = 27_000;
/// Période du PCR et des horodatages, en ticks de 27 MHz.
const WRAP: i64 = (1 << 33) * 300;

/// Fichier en mémoire.
struct Mem(Vec<u8>);

impl ma_io::ReadAt for Mem {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, ma_io::IoError> {
        let rest = &self.0[self.0.len().min(usize::try_from(offset).unwrap())..];
        let n = rest.len().min(buf.len());
        buf[..n].copy_from_slice(&rest[..n]);
        Ok(n)
    }
}

/// PCR d'un fichier, numérotés et déroulés comme par l'index.
fn pcrs(file: Vec<u8>, format: PacketFormat) -> Vec<PcrPoint> {
    let file = Mem(file);
    let mut scan = PacketScanner::new(&file, format, 0, None);
    let mut unwrap = TsUnwrapper::new(33);
    let mut sink = VecSink::default();
    let mut out = Vec::new();
    while let Some(p) = scan.next(&mut sink).unwrap() {
        let Some(af) = p.packet.adaptation else {
            continue;
        };
        let Some(pcr) = af.pcr else { continue };
        if af.discontinuity {
            unwrap = TsUnwrapper::new(33);
        }
        out.push(PcrPoint {
            packet: p.index,
            pcr: unwrap.unwrap(pcr.base) * 300 + i64::from(pcr.ext),
            discontinuity: af.discontinuity,
            loss: false,
        });
    }
    out
}

fn pt(packet: u64, pcr: i64) -> PcrPoint {
    PcrPoint {
        packet,
        pcr,
        discontinuity: false,
        loss: false,
    }
}

fn announced(packet: u64, pcr: i64) -> PcrPoint {
    PcrPoint {
        discontinuity: true,
        ..pt(packet, pcr)
    }
}

fn map(points: &[PcrPoint]) -> ArrivalMap<std::vec::IntoIter<PcrPoint>> {
    ArrivalMap::new(Vec::from(points).into_iter(), &[])
}

/// (1er paquet, fin, cause) de chaque tronçon.
fn cuts(segments: &[Segment]) -> Vec<(u64, Option<u64>, BreakCause)> {
    for (i, s) in (0..).zip(segments) {
        assert_eq!(s.index, i);
    }
    segments
        .iter()
        .map(|s| (s.first_packet, s.end_packet, s.cause))
        .collect()
}

/// Bourrage au rang `slot` : le flux va au moins jusque-là.
fn far(slot: i64) -> PacketPlan {
    PacketPlan {
        at: slot * SLOT,
        pid: 0x300,
        adaptation: 0,
        payload: 184,
        duplicate: false,
    }
}

/// La cause d'un instant qui ne se juge pas, dans chaque cas.
#[test]
#[covers("TIME.BASE.01")]
fn doubt_names_its_cause() {
    use UnjudgedWhy::{AfterLastPcr, BeforePcr, ClockBreak, Loss, PcrAbsent, TooManySegments};
    // 100 paquets par intervalle de 100 ms.
    let step = 100 * SLOT;
    let mut lossy = pt(400, 4 * step);
    lossy.loss = true;
    let points = [
        pt(100, step),
        pt(200, 2 * step),
        pt(300, 3 * step),
        lossy,
        pt(500, 5 * step),
        // Base suivante non annoncée, puis annoncée.
        pt(600, step),
        pt(700, 2 * step),
        announced(800, 0),
        // Un seul PCR dans sa base, avant une rupture.
        announced(900, 7 * step),
        pt(1_000, 8 * step),
    ];
    let mut m = map(&points);
    let mut why = |packet| {
        m.arrival(packet, 0);
        m.doubt(packet, 0)
    };
    assert_eq!(why(50), Some(BeforePcr));
    assert_eq!(why(150), None);
    assert_eq!(why(350), Some(Loss));
    assert_eq!(why(450), None);
    assert_eq!(why(550), Some(ClockBreak));
    assert_eq!(why(650), None);
    // Fin d'une base annoncée : l'instant est défini.
    assert_eq!(why(750), None);
    assert_eq!(why(850), Some(ClockBreak));
    assert_eq!(why(950), None);
    assert_eq!(why(1_050), Some(AfterLastPcr));
    // Une seconde de flux après le dernier PCR, puis au-delà.
    assert_eq!(why(2_000), Some(AfterLastPcr));
    assert_eq!(why(2_001), Some(PcrAbsent));
    // Un débit pris à un intervalle troué ne vaut pas mieux que lui.
    let mut m = map(&[
        pt(0, 0),
        lossy_at(100, step),
        announced(200, 0),
        pt(300, step),
    ]);
    m.arrival(150, 0);
    assert_eq!(m.doubt(150, 0), Some(Loss));

    let breaks: Vec<_> = (1..=MAX_SEGMENTS as u64)
        .map(|p| (p * 2, BreakCause::Loss))
        .collect();
    let mut m = ArrivalMap::new([pt(0, 0), pt(400_000, step)].into_iter(), &breaks);
    assert_eq!(m.arrival(300_000, 0), None);
    assert_eq!(m.doubt(300_000, 0), Some(TooManySegments));
}

fn lossy_at(packet: u64, pcr: i64) -> PcrPoint {
    PcrPoint {
        loss: true,
        ..pt(packet, pcr)
    }
}

/// Un PCR marqué « perte » vaut une rupture [`BreakCause::Loss`] pour les instants, sans ouvrir de
/// tronçon.
#[test]
#[covers("TIME.BASE.01")]
fn loss_flag_only_blurs_its_interval() {
    let step = 100 * SLOT;
    let mut m = map(&[
        pt(0, 0),
        pt(100, step),
        lossy_at(200, 2 * step),
        pt(300, 3 * step),
    ]);
    let got: Vec<_> = [50, 150, 250]
        .map(|p| m.arrival(p, 0).map(|a| (a.0, a.2)))
        .into();
    assert_eq!(
        got,
        [Some((0, Exact)), Some((0, Extrapolated)), Some((0, Exact))]
    );
    assert_eq!(m.finish().len(), 1);
}

/// Débit constant, débit sans instants entiers, puis débit variable par morceaux (paquets retirés).
#[test]
#[covers("TIME.BASE.01")]
fn interpolation_exact_to_tick() {
    let uneven = TstdMux::constant(7_000_000).audio(40, 0);
    let constant = TstdMux::constant(RATE).place(vec![far(900)]);
    let pieces = constant
        .clone()
        .drop_packets(100..110)
        .drop_packets(200..230)
        .drop_packets(610..611);
    for mux in [constant, uneven, pieces] {
        let (ts, want) = mux.build();
        let points = pcrs(ts, PacketFormat::Ts188);
        let (first, last) = (points[0].packet, points[points.len() - 1].packet);
        assert_eq!(last + 1, want.len() as u64);
        let mut m = map(&points);
        for (n, &at) in (0..).zip(&want) {
            let got = m.arrival(n, 0);
            if n <= first {
                assert_eq!(got, None);
                continue;
            }
            let (segment, t, certainty) = got.unwrap();
            assert_eq!((segment, certainty), (0, Exact));
            assert!((t - at).abs() <= 1, "paquet {n} : {t}, attendu {at}");
        }
        // Un PCR date son propre octet 10, sans arrondi.
        let mut m = map(&points);
        for p in &points {
            assert_eq!(m.arrival(p.packet, 10), Some((0, p.pcr, Exact)));
        }
        assert_eq!(m.finish().len(), 1);
    }
    // À la main : 18 800 octets en 1 880 000 ticks, soit 100 ticks par octet ; puis deux fois plus
    // lent. Arrondi au plus proche.
    let mut m = map(&[
        pt(5, 7),
        pt(105, 1_880_007),
        pt(155, 3_760_007),
        pt(158, 3_760_012),
    ]);
    assert_eq!(m.arrival(5, 11), Some((0, 107, Exact)));
    assert_eq!(m.arrival(5, 187), Some((0, 17_707, Exact)));
    assert_eq!(m.arrival(6, 0), Some((0, 17_807, Exact)));
    assert_eq!(m.arrival(105, 9), Some((0, 1_879_907, Exact)));
    assert_eq!(m.arrival(105, 11), Some((0, 1_880_207, Exact)));
    // 5 ticks pour 564 octets : 56 octets en font 0,496 ; 57 en font 0,505.
    assert_eq!(m.arrival(155, 66), Some((0, 3_760_007, Exact)));
    assert_eq!(m.arrival(155, 67), Some((0, 3_760_008, Exact)));
}

/// Marge de chaque image d'un TS construit, valeurs calculées à la main.
#[test]
#[covers("TIME.MARGIN.01")]
fn margin_of_planned_pictures() {
    let own = StampFlags::PTS
        .with(StampFlags::DTS)
        .with(StampFlags::OWN_PES);
    // En-tête PES de 19 octets : 184 + 184, puis 184.
    let au = |len, dts| TestAu {
        bytes: vec![0xAB; len],
        pts: dts + 3600,
        dts: Some(dts),
        stamps: own,
    };
    let plan = |slot: i64| PacketPlan {
        pid: VIDEO_PID,
        ..far(slot)
    };
    let (ts, _) = TstdMux::constant(RATE)
        .video(Codec::H264, vec![au(349, 9_000), au(165, 12_600)])
        .place(vec![plan(20), plan(61), plan(150), far(300)])
        .build();
    let points = pcrs(ts, PacketFormat::Ts188);
    let mut m = map(&points);
    // Dernier octet : 187/188 de paquet plus tard, soit 26 856 ticks.
    let (_, at, _) = m.arrival(61, 187).unwrap();
    assert!((margin(at, 9_000) - (2_700_000 - 61 * SLOT - 26_856)).abs() <= 1);
    // En retard : DTS à 140 ms, fin d'arrivée à 151 ms.
    let (_, at, _) = m.arrival(150, 187).unwrap();
    assert!((margin(at, 12_600) - (3_780_000 - 150 * SLOT - 26_856)).abs() <= 1);
    assert!(margin(at, 12_600) < 0);
    assert_eq!(margin(at, 12_600 + (1 << 33)), margin(at, 12_600));
}

/// L'horloge boucle à 10 ms : ni les instants ni les marges ne sautent, que le DTS soit déroulé
/// ou non.
#[test]
#[covers("TIME.BASE.01", "TIME.MARGIN.01")]
fn margin_across_pcr_wrap() {
    let (ts, want) = TstdMux::constant(RATE)
        .place(vec![far(300)])
        .discontinuity_at(0, (1 << 33) - 900)
        .build();
    let points = pcrs(ts, PacketFormat::Ts188);
    assert!(points[0].pcr < WRAP && points[points.len() - 1].pcr > WRAP);
    let mut m = map(&points);
    for (n, &at) in (0..).zip(&want).skip(3) {
        let (segment, t, certainty) = m.arrival(n, 0).unwrap();
        assert_eq!((segment, certainty), (0, Exact));
        assert!((t - (WRAP - 270_000 + at)).abs() <= 1, "paquet {n}");
        // DTS lu 5 ms après le bouclage, soit 15 ms après le début du flux.
        for dts in [450, (1 << 33) + 450] {
            assert!((margin(t, dts) - (405_000 - at)).abs() <= 1, "paquet {n}");
        }
    }
    // DTS avant le bouclage, arrivée après : en retard d'un tick de 90 kHz et d'un de 27 MHz.
    assert_eq!(margin(WRAP + 1, (1 << 33) - 1), -301);
    assert_eq!(margin(1, (1 << 33) - 1), -301);
    // Bornes : la demi-période, puis les extrêmes de `i64`.
    assert_eq!(margin(0, (1 << 32) - 1), WRAP / 2 - 300);
    assert_eq!(margin(0, 1 << 32), -WRAP / 2);
    for (a, s) in [(i64::MIN, i64::MAX), (i64::MAX, i64::MIN)] {
        assert!((-WRAP / 2..WRAP / 2).contains(&margin(a, s)));
    }
}

/// PCR égal, en recul, ou en avance de plus de 10 s, sans annonce.
#[test]
#[covers("TIME.BASE.02")]
fn equal_or_backward_pcr_opens_segment() {
    let ten = 10 * TICKS;
    for bad in [270_000, 269_999, -5 * TICKS, 270_001 + ten] {
        let points = [
            pt(0, 0),
            pt(10, 270_000),
            pt(20, bad),
            pt(30, bad + 270_000),
        ];
        let mut m = map(&points);
        assert_eq!(m.arrival(5, 10), Some((0, 135_000, Exact)));
        // Aucun instant normatif : prolongé, jamais jugé.
        assert_eq!(m.arrival(15, 10), Some((0, 405_000, Extrapolated)));
        assert_eq!(m.arrival(25, 10), Some((1, bad + 135_000, Exact)));
        assert_eq!(
            cuts(&m.finish()),
            [
                (0, Some(20), BreakCause::Start),
                (20, None, BreakCause::PcrAnomaly)
            ],
            "{bad}"
        );
    }
    // 10 s juste : permis.
    let mut m = map(&[pt(0, 0), pt(10, ten)]);
    assert_eq!(m.arrival(5, 10), Some((0, ten / 2, Exact)));
    assert_eq!(m.finish().len(), 1);
}

#[test]
#[covers("TIME.BASE.02")]
fn declared_discontinuity_two_segments() {
    let (ts, want) = TstdMux::constant(RATE)
        .place(vec![far(300)])
        .discontinuity_at(130, 5_000_000)
        .build();
    let points = pcrs(ts, PacketFormat::Ts188);
    let new = points.iter().find(|p| p.discontinuity).unwrap().packet;
    let mut m = map(&points);
    for (n, &at) in (0..).zip(&want).skip(3) {
        let (segment, t, certainty) = m.arrival(n, 10).unwrap();
        let (base, seg) = if n < new {
            (0, 0)
        } else {
            (5_000_000 * 300 - 130 * SLOT, 1)
        };
        assert_eq!((segment, certainty), (seg, Exact), "paquet {n}");
        assert!((t - base - at - 1_436).abs() <= 1, "paquet {n}");
    }
    assert_eq!(
        cuts(m.segments()),
        [
            (0, Some(new), BreakCause::Start),
            (new, None, BreakCause::PcrDiscontinuity)
        ]
    );
    // Annoncée, une base qui se suit sans saut ouvre aussi son tronçon.
    let m = map(&[pt(0, 0), announced(10, 270_000)]);
    assert_eq!(m.finish().len(), 2);
}

/// Entre deux bases : débit de l'intervalle précédent, jusqu'à l'octet 10 du paquet du nouveau PCR.
#[test]
#[covers("TIME.BASE.01")]
fn bytes_between_bases_use_old_rate() {
    // 27 000 ticks par paquet, puis 13 500.
    let points = [
        pt(0, 0),
        pt(10, 270_000),
        announced(20, 90_000_000),
        pt(30, 90_135_000),
    ];
    let mut m = map(&points);
    assert_eq!(m.arrival(15, 10), Some((0, 405_000, Exact)));
    assert_eq!(m.arrival(20, 9), Some((0, 539_856, Exact)));
    assert_eq!(m.arrival(20, 10), Some((1, 90_000_000, Exact)));
    assert_eq!(m.arrival(21, 10), Some((1, 90_013_500, Exact)));

    // Une base d'un seul PCR n'a pas de débit à elle : celui d'avant est emprunté, sans être jugé.
    let points = [
        pt(0, 0),
        pt(10, 270_000),
        announced(20, 0),
        announced(30, TICKS),
        pt(40, TICKS + 1),
    ];
    let mut m = map(&points);
    assert_eq!(m.arrival(25, 10), Some((1, 135_000, Extrapolated)));
    // Aucun débit connu : aucun instant, sauf celui du PCR.
    let mut m = map(&[pt(0, 5), announced(10, 0), pt(20, 270_000)]);
    assert_eq!(m.arrival(0, 10), Some((0, 5, Exact)));
    assert_eq!(m.arrival(5, 0), None);
    assert_eq!(m.arrival(15, 10), Some((1, 135_000, Exact)));

    // Base annoncée juste après un PCR anormal : l'ancienne n'a, elle aussi, qu'un PCR.
    let points = [pt(0, 0), pt(10, 270_000), pt(20, 0), announced(30, 0)];
    let mut m = map(&points);
    assert_eq!(m.arrival(25, 10), Some((1, 135_000, Extrapolated)));

    // Même règle sur le multiplexeur, dernier intervalle amputé.
    let (ts, want) = TstdMux::constant(RATE)
        .place(vec![far(300)])
        .discontinuity_at(130, 5_000_000)
        .drop_packets(90..110)
        .drop_packets(125..128)
        .build();
    let points = pcrs(ts, PacketFormat::Ts188);
    let new = points.iter().find(|p| p.discontinuity).unwrap().packet;
    let mut m = map(&points);
    for (n, &at) in (0..).zip(&want).skip(3).take_while(|(n, _)| *n <= new) {
        let (segment, t, certainty) = m.arrival(n, 0).unwrap();
        assert_eq!((segment, certainty), (0, Exact));
        assert!((t - at).abs() <= 1, "paquet {n}");
    }
}

#[test]
#[covers("TIME.BASE.01", "TIME.BASE.02")]
fn before_first_pcr_is_none() {
    let mut m = map(&[pt(7, 0), pt(17, 270_000)]);
    assert_eq!(m.arrival(0, 0), None);
    assert_eq!(m.arrival(7, 9), None);
    assert_eq!(m.arrival(7, 10), Some((0, 0, Exact)));
    assert_eq!(m.arrival(8, 188), None, "octet hors du paquet");
    // Sans PCR (MP4, ES) : aucun instant ; les ruptures découpent quand même l'axe.
    let mut m = ArrivalMap::new(std::iter::empty(), &[(40, BreakCause::Init)]);
    assert_eq!(m.arrival(50, 0), None);
    assert_eq!(
        cuts(&m.finish()),
        [
            (0, Some(40), BreakCause::Start),
            (40, None, BreakCause::Init)
        ]
    );
}

#[test]
#[covers("TIME.BASE.01")]
fn tail_after_last_pcr_not_judged() {
    let mut m = map(&[pt(0, 0), pt(10, 270_000), pt(20, 405_000)]);
    assert_eq!(m.arrival(20, 9), Some((0, 404_928, Exact)));
    assert_eq!(m.arrival(20, 10), Some((0, 405_000, Exact)));
    assert_eq!(m.arrival(20, 104), Some((0, 411_750, Extrapolated)));
    assert_eq!(m.arrival(30, 10), Some((0, 540_000, Extrapolated)));
    // Un seul PCR : aucun débit.
    let mut m = map(&[pt(3, 9)]);
    assert_eq!(m.arrival(3, 10), Some((0, 9, Exact)));
    assert_eq!(m.arrival(4, 0), None);
}

/// Les 16 octets de Reed-Solomon ne comptent pas : mêmes instants qu'en paquets de 188.
#[test]
#[covers("TIME.BASE.01")]
fn packet_204_same_as_188() {
    let (ts, want) = TstdMux::constant(RATE)
        .place(vec![far(300)])
        .drop_packets(100..110)
        .build();
    let rs: Vec<u8> = ts
        .chunks(188)
        .flat_map(|p| [p, &[0xEE; 16][..]].concat())
        .collect();
    let points = pcrs(rs, PacketFormat::Rs204);
    assert_eq!(points, pcrs(ts, PacketFormat::Ts188));
    let mut m = map(&points);
    for (n, &at) in (0..).zip(&want).skip(3) {
        assert!((m.arrival(n, 0).unwrap().1 - at).abs() <= 1, "paquet {n}");
    }
}

/// Les ruptures données coupent l'axe sans toucher aux instants.
#[test]
#[covers("TIME.BASE.02")]
fn given_breaks_cut_without_moving_time() {
    let points = [pt(5, 0), pt(15, 270_000), announced(25, 0), pt(35, 270_000)];
    // Dans le désordre, répétées, au paquet 0, au paquet d'une nouvelle base, après le dernier PCR.
    let breaks = [
        (90, BreakCause::PtsDiscontinuity),
        (10, BreakCause::Loss),
        (10, BreakCause::PtsDiscontinuity),
        (0, BreakCause::Loss),
        (25, BreakCause::Period),
        (2, BreakCause::Loss),
        (35, BreakCause::Loss),
    ];
    let mut m = ArrivalMap::new(points.into_iter(), &breaks);
    assert_eq!(m.arrival(9, 187).unwrap().0, 1);
    assert_eq!(m.arrival(10, 0), Some((2, 133_564, Extrapolated)));
    assert_eq!(m.arrival(10, 10), Some((2, 135_000, Extrapolated)));
    // Une seule rupture au paquet 25, là où la base change : à l'octet 10.
    assert_eq!(m.arrival(25, 9).unwrap().0, 2);
    assert_eq!(m.arrival(25, 10), Some((3, 0, Exact)));
    assert_eq!(m.arrival(35, 0).unwrap().0, 4);
    assert_eq!(m.arrival(90, 0).unwrap().0, 5);
    assert_eq!(
        cuts(m.segments()),
        [
            (0, Some(2), BreakCause::Start),
            (2, Some(10), BreakCause::Loss),
            (10, Some(25), BreakCause::Loss),
            (25, Some(35), BreakCause::Period),
            (35, Some(90), BreakCause::Loss),
            (90, None, BreakCause::PtsDiscontinuity),
        ]
    );
}

/// Une perte fausse tout l'intervalle de PCR qui la contient : les paquets restants s'y étalent.
/// Les instants sont montrés, jamais jugés ; ceux des PCR restent exacts.
#[test]
#[covers("TIME.BASE.01", "TIME.BASE.02")]
fn loss_makes_its_interval_unjudged() {
    // 1 000 paquets par seconde ; 2 000 perdus après le rang 20, entre les PCR 0 et 40.
    let points = [
        pt(0, 0),
        pt(40, 2_040 * SLOT),
        pt(80, 2_080 * SLOT),
        announced(120, 0),
        pt(160, 40 * SLOT),
    ];
    let with = |breaks: &[(u64, BreakCause)]| ArrivalMap::new(points.into_iter(), breaks);
    let mut m = with(&[(21, BreakCause::Loss)]);
    // Arrivé à 19 ms, daté à 969 ms.
    assert_eq!(m.arrival(19, 10), Some((0, 969 * SLOT, Extrapolated)));
    assert_eq!(m.arrival(30, 10), Some((1, 1_530 * SLOT, Extrapolated)));
    assert_eq!(m.arrival(0, 10), Some((0, 0, Exact)));
    assert_eq!(m.arrival(40, 10), Some((1, 2_040 * SLOT, Exact)));
    assert_eq!(m.arrival(41, 10), Some((1, 2_041 * SLOT, Exact)));
    assert_eq!(m.arrival(100, 10), Some((1, 2_100 * SLOT, Exact)));

    // Juste devant le paquet du PCR : l'intervalle qui finit là, pas le suivant.
    let mut m = with(&[(40, BreakCause::Loss)]);
    assert_eq!(m.arrival(39, 10).unwrap().2, Extrapolated);
    assert_eq!(m.arrival(41, 10).unwrap().2, Exact);
    // Cachée par une autre rupture du même paquet.
    let mut m = with(&[(21, BreakCause::PtsDiscontinuity), (21, BreakCause::Loss)]);
    assert_eq!(m.arrival(19, 10).unwrap().2, Extrapolated);
    assert_eq!(m.segments()[1].cause, BreakCause::PtsDiscontinuity);
    // Une autre rupture ne perd rien.
    let mut m = with(&[(21, BreakCause::PtsDiscontinuity)]);
    assert_eq!(m.arrival(19, 10).unwrap().2, Exact);

    // Vers une base annoncée : débit emprunté à un intervalle à perte, ou perte sur le chemin.
    for lost in [60, 100, 120] {
        let mut m = with(&[(lost, BreakCause::Loss)]);
        assert_eq!(m.arrival(90, 10).unwrap().2, Extrapolated, "{lost}");
        assert_eq!(m.arrival(130, 10).unwrap().2, Exact, "{lost}");
    }
}

/// Les PCR sont lus au fil des questions ; seuls les derniers restent en mémoire.
#[test]
#[covers("TIME.BASE.01")]
fn pcrs_are_read_once_and_forgotten() {
    let read = std::cell::Cell::new(0_u64);
    let endless = (0_u64..).map(|k| {
        read.set(k + 1);
        pt(k * 10, i64::try_from(k).unwrap() * 270_000)
    });
    let mut m = ArrivalMap::new(endless, &[]);
    assert_eq!(m.arrival(5, 10), Some((0, 135_000, Exact)));
    assert_eq!(read.get(), 2);
    assert_eq!(m.arrival(1_000_005, 10), Some((0, 27_000_135_000, Exact)));
    let ahead = read.get();
    assert_eq!(ahead, 100_002);
    // En arrière : dans la fenêtre seulement, sans relire.
    let oldest = (ahead - WINDOW as u64) * 10;
    let t = i64::try_from(oldest).unwrap() * SLOT;
    assert_eq!(m.arrival(oldest, 10), Some((0, t, Exact)));
    assert_eq!(m.arrival(oldest, 9), None);
    assert_eq!(read.get(), ahead);
    // Oubliée, et non « avant le premier PCR ».
    assert!(m.forgotten(oldest, 9) && m.forgotten(0, 10));
    assert!(!m.forgotten(oldest, 10) && !m.forgotten(0, 9));
}

/// Entrées hostiles : ni panique, ni mémoire sans borne.
#[test]
#[covers("TIME.BASE.02")]
fn hostile_pcrs_stay_bounded() {
    // Rangs répétés ou en recul : ignorés.
    let mut m = map(&[pt(5, 0), pt(5, 99), announced(3, 7), pt(15, 270_000)]);
    assert_eq!(m.arrival(10, 10), Some((0, 135_000, Exact)));
    // Extrêmes.
    let points = [
        pt(0, i64::MIN),
        pt(1, i64::MAX),
        pt(2, i64::MIN),
        pt(3, i64::MIN + 10 * TICKS),
        pt(4, i64::MAX - 1),
        pt(5, i64::MAX),
    ];
    let mut m = map(&points);
    for p in 0..6 {
        for b in [0, 10, 187] {
            let _ = m.arrival(p, b);
        }
    }
    assert_eq!(
        m.arrival(u64::MAX, 187),
        Some((3, i64::MAX, Extrapolated)),
        "borné, sans dépassement"
    );
    // Chaque PCR ouvre un tronçon : au-delà du plafond, plus rien n'est daté, et c'est dit.
    let max = MAX_SEGMENTS as u64;
    let mut m = ArrivalMap::new((0..max + 50).map(|k| announced(k, 0)), &[]);
    assert_eq!(
        m.arrival(max - 1, 10),
        Some((u32::try_from(max).unwrap() - 1, 0, Exact))
    );
    assert_eq!(m.arrival(max, 10), None);
    assert!(m.capped());
    assert_eq!(m.segments().len(), MAX_SEGMENTS);
    assert_eq!(m.finish()[MAX_SEGMENTS - 1].end_packet, Some(max));
}
