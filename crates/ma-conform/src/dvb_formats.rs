//! Formats admis par ETSI TS 101 154 : une ligne de [`AVC`], [`MPEG2`] ou [`HEVC`] par ensemble de la
//! norme. Un flux est admis si **un** ensemble le contient ; sinon, les écarts avec le plus proche
//! sont levés.
//!
//! Tolérances : 704 × 576 et 704 × 480 (image active de 720) ; rapport d'image exact même par un autre
//! SAR que celui du tableau ; MPEG-2 à pixels carrés (`aspect_ratio_information` = 1, hors des codes
//! de §5.1.3 et §5.2.3) si l'image a le bon rapport ; 8 échantillons sur le 16:9 du HEVC ; 10 millionièmes sur la cadence.

use ma_core::facts::{FactId, FactUnit, PictureCoding, VideoFacts};
use ma_core::{Chroma, Codec, Ratio, Scan};

use crate::dvb::EDITION;
use crate::log::{Detail, Sink, text, uint};
use crate::systems::profile_name;
use crate::tables::{h264_limits, h265_limits};
use crate::{Declared, Why, profile, rule};

type Size = (u32, u32);

/// Taille plein écran et ses SAR.
type Row = (Size, &'static [Size]);

const RATE_25: &[Size] = &[(25, 1)];
const RATE_25_50: &[Size] = &[(25, 1), (50, 1)];
const RATE_30: &[Size] = &[(24_000, 1_001), (24, 1), (30_000, 1_001), (30, 1)];
const RATE_30_60: &[Size] = &[
    (24_000, 1_001),
    (24, 1),
    (30_000, 1_001),
    (30, 1),
    (60_000, 1_001),
    (60, 1),
];
/// HEVC progressif (§5.14.1.7).
const RATE_HEVC: &[Size] = &[
    (24_000, 1_001),
    (24, 1),
    (25, 1),
    (30_000, 1_001),
    (30, 1),
    (50, 1),
    (60_000, 1_001),
    (60, 1),
];
/// HEVC entrelacé (tableau 19) : la VUI peut donner le pas des trames d'images codées entières.
const RATE_HEVC_INTERLACED: &[Size] = &[(25, 1), (30_000, 1_001), (50, 1), (60_000, 1_001)];

const WIDE: Size = (16, 9);
const TV: Size = (4, 3);
const CINEMA: Size = (221, 100);

/// Tableau 8 (§5.6.2.3).
const AVC_576: &[Row] = &[
    ((720, 576), &[(12, 11), (16, 11)]),
    ((704, 576), &[(12, 11), (16, 11)]),
    ((544, 576), &[(16, 11), (64, 33)]),
    ((480, 576), &[(18, 11), (24, 11)]),
    ((352, 576), &[(24, 11), (32, 11)]),
    ((352, 288), &[(12, 11), (16, 11)]),
];
/// Tableau 10 (§5.6.3.3).
const AVC_480: &[Row] = &[
    ((720, 480), &[(10, 11), (40, 33)]),
    ((704, 480), &[(10, 11), (40, 33)]),
    ((640, 480), &[(1, 1), (4, 3)]),
    ((544, 480), &[(40, 33), (160, 99)]),
    ((480, 480), &[(15, 11), (20, 11)]),
    ((352, 480), &[(20, 11), (80, 33)]),
    ((352, 240), &[(10, 11), (40, 33)]),
];
/// Tableau 11 (§5.7.1.4).
const AVC_HD: &[Row] = &[
    ((1_920, 1_080), &[(1, 1)]),
    ((1_440, 1_080), &[(4, 3)]),
    ((1_280, 1_080), &[(3, 2)]),
    ((960, 1_080), &[(2, 1)]),
    ((1_280, 720), &[(1, 1)]),
    ((960, 720), &[(4, 3)]),
    ((640, 720), &[(2, 1)]),
];

/// Clauses d'un ensemble.
struct Clauses {
    profile: &'static str,
    level: &'static str,
    size: &'static str,
    rate: &'static str,
    aspect: &'static str,
    colour: &'static str,
}

struct Avc {
    name: &'static str,
    sd: bool,
    levels: &'static [u8],
    rates: &'static [Size],
    rows: &'static [Row],
    clauses: Clauses,
}

const AVC: &[Avc] = &[
    Avc {
        name: "25 Hz H.264/AVC SDTV",
        sd: true,
        levels: &[30],
        rates: RATE_25,
        rows: AVC_576,
        clauses: Clauses {
            profile: "§5.6.1.1",
            level: "§5.6.1.2",
            size: "§5.6.2.3",
            rate: "§5.6.2.2",
            aspect: "§5.6.1.3",
            colour: "§5.6.2.1",
        },
    },
    Avc {
        name: "30 Hz H.264/AVC SDTV",
        sd: true,
        levels: &[30],
        rates: RATE_30,
        rows: AVC_480,
        clauses: Clauses {
            profile: "§5.6.1.1",
            level: "§5.6.1.2",
            size: "§5.6.3.3",
            rate: "§5.6.3.2",
            aspect: "§5.6.1.3",
            colour: "§5.6.3.1",
        },
    },
    Avc {
        name: "50 Hz H.264/AVC HDTV",
        sd: false,
        levels: &[41, 42],
        rates: RATE_25_50,
        rows: AVC_HD,
        clauses: avc_hd("§5.7.4.1", "§5.7.4.2"),
    },
    Avc {
        name: "60 Hz H.264/AVC HDTV",
        sd: false,
        levels: &[41, 42],
        rates: RATE_30_60,
        rows: AVC_HD,
        clauses: avc_hd("§5.7.5.1", "§5.7.5.2"),
    },
    Avc {
        name: "25 Hz H.264/AVC HDTV",
        sd: false,
        levels: &[30, 31, 32, 40],
        rates: RATE_25_50,
        rows: AVC_HD,
        clauses: avc_hd("§5.7.2.1", "§5.7.2.2"),
    },
    Avc {
        name: "30 Hz H.264/AVC HDTV",
        sd: false,
        levels: &[30, 31, 32, 40],
        rates: RATE_30_60,
        rows: AVC_HD,
        clauses: avc_hd("§5.7.3.1", "§5.7.3.2"),
    },
];

const fn avc_hd(level: &'static str, rate: &'static str) -> Clauses {
    Clauses {
        profile: "§5.7.1.1",
        level,
        size: "§5.7.1.4",
        rate,
        aspect: "§5.7.1.2",
        colour: "§5.7.1.3",
    }
}

struct Mpeg2 {
    name: &'static str,
    /// Plus petit `profile_and_level_indication` ; le plus grand est 0x7F.
    lowest: u8,
    rates: &'static [Size],
    aspects: &'static [Size],
    /// Vide : toute taille jusqu'à 1920 × 1088.
    sizes: &'static [Size],
    clauses: Clauses,
}

const fn mpeg2_clauses(
    profile: &'static str,
    rate: &'static str,
    aspect: &'static str,
    size: &'static str,
    colour: &'static str,
) -> Clauses {
    Clauses {
        profile,
        level: profile,
        size,
        rate,
        aspect,
        colour,
    }
}

const MPEG2: &[Mpeg2] = &[
    Mpeg2 {
        name: "25 Hz MPEG-2 SDTV",
        lowest: 0x48,
        rates: RATE_25,
        aspects: &[TV, WIDE, CINEMA],
        sizes: &[
            (720, 576),
            (704, 576),
            (544, 576),
            (480, 576),
            (352, 576),
            (352, 288),
        ],
        clauses: mpeg2_clauses("§5.1.1", "§5.1.2", "§5.1.3", "§5.1.4", ""),
    },
    Mpeg2 {
        name: "30 Hz MPEG-2 SDTV",
        lowest: 0x48,
        rates: RATE_30,
        aspects: &[TV, WIDE, CINEMA],
        sizes: &[
            (720, 480),
            (704, 480),
            (640, 480),
            (544, 480),
            (480, 480),
            (352, 480),
            (352, 240),
        ],
        clauses: mpeg2_clauses("§5.3.1", "§5.3.2", "§5.3.3", "§5.3.4", ""),
    },
    Mpeg2 {
        name: "25 Hz MPEG-2 HDTV",
        lowest: 0x44,
        rates: RATE_25_50,
        aspects: &[WIDE, CINEMA],
        sizes: &[],
        clauses: mpeg2_clauses("§5.2.1", "§5.2.2", "§5.2.3", "§5.2.4", "§5.2.5"),
    },
    Mpeg2 {
        name: "30 Hz MPEG-2 HDTV",
        lowest: 0x44,
        rates: RATE_30_60,
        aspects: &[WIDE, CINEMA],
        sizes: &[],
        clauses: mpeg2_clauses("§5.4.1", "§5.4.2", "§5.4.3", "§5.4.4", "§5.4.5"),
    },
];

/// Primaires, transfert, matrice.
type Colour = [u8; 3];

#[allow(clippy::struct_excessive_bools)] // colonnes indépendantes
struct Hevc {
    name: &'static str,
    hdr: bool,
    main10_only: bool,
    ten_bits: bool,
    /// `general_level_idc` le plus haut.
    level: u8,
    /// Échantillons de luminance d'une image, et la taille qui les nomme.
    luma: u64,
    largest: Size,
    /// Tailles à pixels non carrés.
    stretched: &'static [Size],
    colours: &'static [Colour],
    interlaced: bool,
    clauses: Clauses,
    scan: &'static str,
}

/// Tailles du tableau 20 (§5.14.2.2) : BT.709 n'est exigé que pour elles.
const TABLE_20: &[Size] = &[
    (1_920, 1_080),
    (1_440, 1_080),
    (1_600, 900),
    (1_280, 720),
    (960, 720),
    (960, 540),
];

/// Plus grande image des ensembles HEVC de niveau 4.1, en échantillons.
const HEVC_HD_LUMA: u64 = 2_228_224;

const BT2020_HDR: &[Colour] = &[[9, 14, 9], [9, 16, 9]];

const HEVC: &[Hevc] = &[
    Hevc {
        name: "HEVC HDTV",
        hdr: false,
        main10_only: false,
        ten_bits: false,
        level: 123,
        luma: HEVC_HD_LUMA,
        largest: (1_920, 1_080),
        stretched: &[(1_440, 1_080), (960, 720)],
        colours: &[[1, 1, 1], [1, 11, 1]],
        interlaced: true,
        clauses: hevc_clauses("§5.14.2.1", "§5.14.2.2", "§5.14.2.3"),
        scan: "§5.14.1.7",
    },
    Hevc {
        name: "HEVC UHDTV",
        hdr: false,
        main10_only: true,
        ten_bits: false,
        level: 153,
        luma: 8_912_896,
        largest: (3_840, 2_160),
        stretched: &[(2_880, 2_160), (1_440, 1_080), (960, 720)],
        colours: &[[1, 1, 1], [9, 14, 9]],
        interlaced: true,
        clauses: hevc_clauses("§5.14.3.1", "§5.14.3.2", "§5.14.3.3"),
        scan: "§5.14.1.7",
    },
    Hevc {
        name: "HEVC HDR UHDTV",
        hdr: true,
        main10_only: true,
        ten_bits: true,
        level: 153,
        luma: 8_912_896,
        largest: (3_840, 2_160),
        stretched: &[],
        colours: BT2020_HDR,
        interlaced: false,
        clauses: hevc_clauses("§5.14.4.2", "§5.14.4.3", "§5.14.4.4"),
        scan: "§5.14.4.5",
    },
    Hevc {
        name: "HEVC HDR UHDTV2",
        hdr: false,
        main10_only: true,
        ten_bits: true,
        level: 183,
        luma: 35_651_584,
        largest: (7_680, 4_320),
        stretched: &[],
        colours: &[[9, 14, 9]],
        interlaced: false,
        clauses: hevc_clauses("§5.14.6.2", "§5.14.6.3", "§5.14.6.4"),
        scan: "§5.14.6.5",
    },
    Hevc {
        name: "HEVC HDR UHDTV2",
        hdr: true,
        main10_only: true,
        ten_bits: true,
        level: 183,
        luma: 35_651_584,
        largest: (7_680, 4_320),
        stretched: &[],
        colours: &[[9, 14, 9], [9, 16, 9], [9, 18, 9]],
        interlaced: false,
        clauses: hevc_clauses("§5.14.6.2", "§5.14.6.3", "§5.14.6.4"),
        scan: "§5.14.6.5",
    },
];

const fn hevc_clauses(profile: &'static str, size: &'static str, colour: &'static str) -> Clauses {
    Clauses {
        profile,
        level: profile,
        size,
        rate: "§5.14.1.7",
        aspect: size,
        colour,
    }
}

/// Écart avec un ensemble.
struct Gap {
    field: &'static str,
    found: String,
    expected: String,
    clause: &'static str,
}

impl Gap {
    fn new(
        field: &'static str,
        found: impl Into<String>,
        expected: impl Into<String>,
        clause: &'static str,
    ) -> Gap {
        Gap {
            field,
            found: found.into(),
            expected: expected.into(),
            clause,
        }
    }

    fn weight(&self) -> u32 {
        match self.field {
            "size" | "size_max" => 3,
            "profile" | "frame_rate" => 2,
            _ => 1,
        }
    }
}

/// Champ d'un écart de couleur où rien n'est déclaré.
const NO_COLOUR: &str = "colour_description";

struct Candidate {
    name: &'static str,
    gaps: Vec<Gap>,
    /// Taille plus petite que le plein écran, seule condition qui reste à vérifier.
    smaller: bool,
    /// Cadence non admise, ou non déclarée, tolérée car le flux peut contenir des images fixes.
    still: bool,
}

fn list<T: Copy>(items: &[T], show: impl Fn(T) -> String) -> String {
    items
        .iter()
        .map(|i| show(*i))
        .collect::<Vec<_>>()
        .join(", ")
}

fn show_size(s: Size) -> String {
    format!("{} × {}", s.0, s.1)
}

fn show_ratio(r: Size) -> String {
    match r {
        CINEMA => "2.21:1".to_owned(),
        (a, b) => format!("{a}:{b}"),
    }
}

fn show_rate(r: Size) -> String {
    match r {
        (n, 1) => n.to_string(),
        (n, d) => format!("{n}/{d}"),
    }
}

fn pair(r: Ratio) -> Size {
    (r.num, r.den)
}

/// Égalité à 10 millionièmes près : 2997/100 vaut 30000/1001.
fn same_rate(a: Size, b: Size) -> bool {
    let x = u64::from(a.0) * u64::from(b.1);
    let y = u64::from(b.0) * u64::from(a.1);
    u128::from(x.abs_diff(y)) * 100_000 <= u128::from(y)
}

fn rate_gap(rate: Size, rates: &[Size], clause: &'static str) -> Option<Gap> {
    let known = rates.iter().any(|r| same_rate(rate, *r));
    (!known).then(|| {
        Gap::new(
            "frame_rate",
            show_rate(rate),
            list(rates, show_rate),
            clause,
        )
    })
}

fn declares_colour(f: &VideoFacts) -> bool {
    f.primaries.is_some() || f.transfer.is_some() || f.matrix.is_some()
}

fn no_colour(clause: &'static str) -> Gap {
    Gap::new(NO_COLOUR, "none", "none", clause)
}

fn avc(set: &Avc, f: &VideoFacts, still: bool) -> Candidate {
    let c = &set.clauses;
    let mut gaps = Vec::new();
    if let Some(p) = f.profile {
        if p.idc == 100 || (set.sd && p.idc == 77) {
            // Main : `constraint_set3_flag` n'est pas fixé.
            let (wanted, checked) = if p.idc == 77 { (0x40, 3) } else { (0, 4) };
            let flag = (0..checked).find(|i| (p.compat ^ wanted) & (0x80 >> i) != 0);
            if let Some(i) = flag {
                let show = |v: u32| {
                    let bit = u32::from(v & (0x80 >> i) != 0);
                    format!("constraint_set{i}_flag = {bit}")
                };
                gaps.push(Gap::new(
                    "constraints",
                    show(p.compat),
                    show(wanted),
                    c.profile,
                ));
            }
        } else {
            let idcs: &[u8] = if set.sd { &[77, 100] } else { &[100] };
            let expected = list(idcs, |i| profile_name(Codec::H264, i));
            let found = profile_name(Codec::H264, p.idc);
            gaps.push(Gap::new("profile", found, expected, c.profile));
        }
    }
    if let (Some(l), Some(p)) = (f.level, f.profile)
        && !set.levels.contains(&l.idc)
    {
        let name = |idc: u8, set3| {
            h264_limits(idc, set3, p.idc).map_or(idc.to_string(), |l| l.level.to_owned())
        };
        let found = name(l.idc, p.compat & 0x10 != 0);
        let expected = list(set.levels, |i| name(i, false));
        gaps.push(Gap::new("level", found, expected, c.level));
    }
    let size = (f.seq.width, f.seq.height);
    if let Some((_, sars)) = set.rows.iter().find(|r| r.0 == size) {
        let aspects: &[Size] = if set.sd { &[TV, WIDE] } else { &[WIDE] };
        let sar_fits = f.seq.sar.is_some_and(|s| sars.contains(&pair(s)));
        let shape_fits = f.seq.dar.is_some_and(|d| aspects.contains(&pair(d)));
        if !sar_fits && !shape_fits {
            let found = f.seq.dar.map_or("none".to_owned(), |d| show_ratio(pair(d)));
            gaps.push(Gap::new(
                "aspect",
                found,
                list(aspects, show_ratio),
                c.aspect,
            ));
        }
    } else {
        let sizes = list(set.rows, |r| show_size(r.0));
        gaps.push(Gap::new("size", show_size(size), sizes, c.size));
    }
    let mut pace = Vec::new();
    match f.seq.frame_rate {
        Some(r) => {
            pace.extend(rate_gap(pair(r), set.rates, c.rate));
            if f.fixed_rate == Some(false) {
                pace.push(Gap::new("fixed_frame_rate_flag", "0", "1", "§5.5.3.4"));
            }
        }
        None => pace.push(Gap::new(
            "frame_rate",
            "none",
            list(set.rates, show_rate),
            c.rate,
        )),
    }
    let still = still && !pace.is_empty();
    if !still {
        gaps.append(&mut pace);
    }
    if !declares_colour(f) {
        gaps.push(no_colour(c.colour));
    }
    Candidate {
        name: set.name,
        gaps,
        smaller: false,
        still,
    }
}

fn mpeg2(set: &Mpeg2, f: &VideoFacts) -> Candidate {
    let c = &set.clauses;
    let mut gaps = Vec::new();
    if let Some(p) = f.profile
        && !(set.lowest..0x80).contains(&p.idc)
    {
        let expected = format!("0x{:02X}–0x7F", set.lowest);
        gaps.push(Gap::new(
            "profile",
            format!("0x{:02X}", p.idc),
            expected,
            c.profile,
        ));
    }
    let size = (f.seq.width, f.seq.height);
    let hd = set.sizes.is_empty();
    let largest = set.sizes.first().copied().unwrap_or((1_920, 1_088));
    let fits = size.0 <= largest.0 && size.1 <= largest.1;
    if !fits {
        let expected = format!("≤ {}", show_size(largest));
        gaps.push(Gap::new("size_max", show_size(size), expected, c.size));
    }
    let dar = f.seq.dar.map(pair);
    if !dar.is_some_and(|d| set.aspects.contains(&d)) {
        let found = dar.map_or("none".to_owned(), show_ratio);
        gaps.push(Gap::new(
            "aspect",
            found,
            list(set.aspects, show_ratio),
            c.aspect,
        ));
    }
    if let Some(r) = f.seq.frame_rate {
        gaps.extend(rate_gap(pair(r), set.rates, c.rate));
    }
    if hd && !declares_colour(f) {
        gaps.push(no_colour(c.colour));
    }
    Candidate {
        name: set.name,
        gaps,
        smaller: !hd && fits && !set.sizes.contains(&size),
        still: false,
    }
}

/// Hauteur de l'image entière : celle de `seq` est d'une trame si chacune est codée à part.
fn frame_height(f: &VideoFacts) -> u32 {
    match f.coding {
        PictureCoding::Fields => f.seq.height.saturating_mul(2),
        _ => f.seq.height,
    }
}

/// Image en 16:9, à 8 échantillons de largeur près.
fn is_wide(sar: Size, (width, height): Size) -> bool {
    let shown = u128::from(width) * u128::from(sar.0) * 9;
    let wanted = u128::from(height) * 16 * u128::from(sar.1);
    shown.abs_diff(wanted) <= 8 * 9 * u128::from(sar.1)
}

fn hevc(set: &Hevc, f: &VideoFacts, still: bool, whole: bool) -> Candidate {
    let c = &set.clauses;
    let mut gaps = Vec::new();
    if let Some(p) = f.profile {
        let idcs: &[u8] = if set.main10_only { &[2] } else { &[1, 2] };
        if !idcs.contains(&p.idc) {
            let expected = list(idcs, |i| profile_name(Codec::Hevc, i));
            let found = profile_name(Codec::Hevc, p.idc);
            gaps.push(Gap::new("profile", found, expected, c.profile));
        }
    }
    if let Some(l) = f.level {
        if l.high_tier == Some(true) {
            gaps.push(Gap::new("tier", "High", "Main", c.level));
        }
        if whole && l.idc > set.level {
            let name =
                |idc: u8| h265_limits(idc, false).map_or(idc.to_string(), |l| l.level.to_owned());
            let expected = format!("≤ {}", name(set.level));
            gaps.push(Gap::new("level", name(l.idc), expected, c.level));
        }
    }
    let depths = (f.seq.bit_depth_luma, f.seq.bit_depth_chroma);
    let admitted: &[u8] = if set.ten_bits { &[10] } else { &[8, 10] };
    if depths.0 != depths.1 || !admitted.contains(&depths.0) {
        let found = if depths.0 == depths.1 {
            depths.0.to_string()
        } else {
            format!("{}/{}", depths.0, depths.1)
        };
        let expected = list(admitted, |v| v.to_string());
        gaps.push(Gap::new("bit_depth", found, expected, c.profile));
    }
    let size = (f.seq.width, frame_height(f));
    if u64::from(size.0) * u64::from(size.1) > set.luma {
        let expected = format!("≤ {}", show_size(set.largest));
        gaps.push(Gap::new("size_max", show_size(size), expected, c.size));
    }
    match f.seq.sar.map(pair) {
        None => gaps.push(Gap::new("aspect", "none", "1:1", "§5.14.1.5.1")),
        Some(TV) if set.stretched.contains(&size) => {}
        Some((1, 1)) if is_wide((1, 1), size) => {}
        Some((1, 1)) => {
            let shown = Ratio::reduced(size.0.into(), size.1.into());
            let found = shown.map_or("none".to_owned(), |r| show_ratio(pair(r)));
            gaps.push(Gap::new("aspect", found, "16:9", "§5.14.1.5.1"));
        }
        Some(sar) => gaps.push(Gap::new("aspect", show_ratio(sar), "1:1", c.aspect)),
    }
    let interlaced = f.seq.scan == Scan::Interlaced;
    if interlaced && !(set.interlaced && size.1 == 1_080) {
        gaps.push(Gap::new("scan", "interlaced", "progressive", set.scan));
    }
    let rates = if interlaced {
        RATE_HEVC_INTERLACED
    } else {
        RATE_HEVC
    };
    let rate = f.seq.frame_rate;
    let pace = rate.and_then(|r| rate_gap(pair(r), rates, c.rate));
    let still = still && (rate.is_none() || pace.is_some());
    if !still {
        gaps.extend(pace);
    }
    if !declares_colour(f) {
        gaps.push(no_colour("§5.14.1.5.3"));
    } else if set.level != 123 || TABLE_20.contains(&size) {
        gaps.extend(colour_gaps(set, f));
    }
    Candidate {
        name: set.name,
        gaps,
        smaller: false,
        still,
    }
}

/// Écarts avec le triplet le plus proche.
fn colour_gaps(set: &Hevc, f: &VideoFacts) -> Vec<Gap> {
    const FIELDS: [&str; 3] = [
        "colour_primaries",
        "transfer_characteristics",
        "matrix_coeffs",
    ];
    let found = [f.primaries, f.transfer, f.matrix];
    let wrong = |c: &&Colour| (0..3).filter(|&i| found[i] != Some(c[i])).count();
    let Some(near) = set.colours.iter().min_by_key(wrong) else {
        return Vec::new();
    };
    (0..3)
        .filter(|&i| found[i] != Some(near[i]))
        .map(|i| {
            let mut values: Vec<u8> = set.colours.iter().map(|c| c[i]).collect();
            values.sort_unstable();
            values.dedup();
            // Plusieurs transferts vont avec les mêmes primaires et la même matrice.
            let expected = if i == 1 {
                let fits = |v: &u8| {
                    let mut c = *near;
                    c[1] = *v;
                    set.colours.contains(&c)
                };
                values.retain(fits);
                list(&values, |v| v.to_string())
            } else {
                near[i].to_string()
            };
            let seen = found[i].map_or("none".to_owned(), |v| v.to_string());
            Gap::new(FIELDS[i], seen, expected, set.clauses.colour)
        })
        .collect()
}

/// Clause de l'intervalle entre en-têtes de séquence MPEG-2, selon la définition et la cadence.
pub(crate) fn mpeg2_rap_clause(f: &VideoFacts) -> &'static str {
    let hd = f.seq.width > 720 || f.seq.height > 576;
    let slow = [(25, 1), (50, 1)];
    let rate = f.seq.frame_rate.map(pair);
    let european = rate.is_none_or(|r| slow.iter().any(|s| same_rate(r, *s)));
    match (hd, european) {
        (false, true) => "ETSI TS 101 154 §5.1.7",
        (true, true) => "ETSI TS 101 154 §5.2.7",
        (false, false) => "ETSI TS 101 154 §5.3.7",
        (true, false) => "ETSI TS 101 154 §5.4.7",
    }
}

fn clause(section: &str) -> String {
    format!("ETSI TS 101 154 {section}")
}

pub(crate) fn judge(f: &VideoFacts, declared: &Declared, sink: &mut Sink<'_>) {
    let codec = f.codec();
    signal(codec, f, sink);
    let sequence = sink.log.sequence();
    if let Some(name) = out_of_scope(codec, f) {
        if name != "MPEG-1" {
            let from = f.source(FactId::Profile);
            let unit = from.map_or(FactUnit::Sps, |s| s.unit);
            let field = from.map_or("profile_idc", |s| s.field);
            profile::unjudged(sink, "dvb", name, (unit, field));
        }
        for rule in [&rule::DVB_FORMAT, &rule::DVB_COLOUR] {
            sink.log.not_judged(sequence, rule, Why::OutOfScope);
        }
        return;
    }
    // Images fixes, sous-couches et HDR y sont annoncés : le tableau à suivre en dépend.
    if declared.changed() && codec != Codec::Mpeg2 {
        for rule in [&rule::DVB_FORMAT, &rule::DVB_COLOUR] {
            sink.log.not_judged(sequence, rule, Why::PmtChanged);
        }
        return;
    }
    let d = declared.get();
    let sets: Vec<Candidate> = match codec {
        Codec::H264 => {
            let still = d.avc.is_some_and(|d| d.still_present);
            AVC.iter().map(|s| avc(s, f, still)).collect()
        }
        Codec::Mpeg2 => {
            if f.seq.frame_rate.is_none() {
                sink.log
                    .not_judged(sequence, &rule::DVB_FORMAT, Why::NoRate);
            }
            MPEG2.iter().map(|s| mpeg2(s, f)).collect()
        }
        Codec::Hevc => {
            let still = d.hevc.is_some_and(|d| d.still_present);
            let whole = d.hevc.is_none_or(|d| d.temporal_ids.is_none());
            if !whole {
                sink.log
                    .not_judged(sequence, &rule::DVB_FORMAT, Why::SubLayers);
            }
            if f.seq.frame_rate.is_none() && !still {
                sink.log
                    .not_judged(sequence, &rule::DVB_FORMAT, Why::NoRate);
            }
            let hdr = matches!(f.transfer, Some(16 | 18))
                || f.alternative_transfer == Some(18)
                || d.hevc.is_some_and(|d| d.hdr_wcg_idc == 2);
            HEVC.iter()
                .filter(|s| s.hdr == hdr)
                .map(|s| hevc(s, f, still, whole))
                .collect()
        }
    };
    if sets
        .iter()
        .any(|s| s.gaps.is_empty() && !s.smaller && !s.still)
    {
        return;
    }
    if sets.iter().any(|s| s.still) {
        sink.log
            .not_judged(sequence, &rule::DVB_FORMAT, Why::StillPictures);
    }
    if sets.iter().any(|s| s.gaps.is_empty() && !s.smaller) {
        return;
    }
    if sets.iter().any(|s| s.gaps.is_empty()) {
        sink.log
            .not_judged(sequence, &rule::DVB_FORMAT, Why::SmallerPicture);
        return;
    }
    let weight =
        |s: &&Candidate| s.gaps.iter().map(Gap::weight).sum::<u32>() + u32::from(s.smaller);
    if let Some(near) = sets.iter().min_by_key(weight) {
        for g in &near.gaps {
            raise(near.name, g, f, sink);
        }
    }
}

/// `vid-dvb-format` compare-t-elle `fact` aux ensembles du codec ?
pub(crate) fn compares(fact: FactId, f: &VideoFacts) -> bool {
    match f.codec() {
        Codec::Hevc => true,
        // Sans ensemble qui ait sa taille, ses proportions ne se comparent pas : la taille est en faute.
        Codec::H264 if fact == FactId::Aspect => {
            let size = (f.seq.width, f.seq.height);
            AVC.iter().any(|s| s.rows.iter().any(|r| r.0 == size))
        }
        Codec::H264 => !matches!(fact, FactId::Scan | FactId::BitDepth),
        Codec::Mpeg2 => !matches!(fact, FactId::Scan | FactId::BitDepth | FactId::Level),
    }
}

/// De même pour `vid-dvb-colour`. H.264 et MPEG-2 : la présence d'une description seulement, dite sur la
/// ligne des primaires ; HEVC : les valeurs, sauf en HD aux tailles sans triplet imposé.
pub(crate) fn compares_colour(fact: FactId, f: &VideoFacts) -> bool {
    let size = (f.seq.width, frame_height(f));
    let hd = u64::from(size.0) * u64::from(size.1) <= HEVC_HD_LUMA;
    match f.codec() {
        Codec::Hevc => !hd || TABLE_20.contains(&size),
        Codec::H264 => fact == FactId::Primaries,
        Codec::Mpeg2 => fact == FactId::Primaries && (size.0 > 720 || size.1 > 576),
    }
}

/// Format décrit par une autre clause, ou par aucune.
fn out_of_scope(codec: Codec, f: &VideoFacts) -> Option<&'static str> {
    match codec {
        Codec::H264 => match f.profile?.idc {
            83 | 86 => Some("SVC"),
            118 | 128 | 134 => Some("MVC"),
            _ => None,
        },
        // Plus de 60 images par seconde : §5.14.5.
        Codec::Hevc => {
            let r = f.seq.frame_rate?;
            (u64::from(r.num) > 60 * u64::from(r.den)).then_some("HFR")
        }
        Codec::Mpeg2 => f.profile.is_none().then_some("MPEG-1"),
    }
}

fn raise(nearest: &'static str, g: &Gap, f: &VideoFacts, sink: &mut Sink<'_>) {
    let fact = match g.field {
        "profile" | "constraints" => FactId::Profile,
        "level" | "tier" => FactId::Level,
        "bit_depth" => FactId::BitDepth,
        "size" | "size_max" => FactId::Size,
        "aspect" => FactId::Aspect,
        "scan" => FactId::Scan,
        "transfer_characteristics" => FactId::Transfer,
        "matrix_coeffs" => FactId::Matrix,
        "colour_primaries" | NO_COLOUR => FactId::Primaries,
        _ => FactId::FrameRate,
    };
    let colour = matches!(fact, FactId::Primaries | FactId::Transfer | FactId::Matrix);
    let rule = if colour {
        &rule::DVB_COLOUR
    } else {
        &rule::DVB_FORMAT
    };
    sink.put(rule, g.field, false, || {
        let absent = g.field == NO_COLOUR;
        let mut values = Vec::new();
        if colour {
            values.push(text(if absent { "absent" } else { "value" }));
        }
        values.extend([
            text(if absent { "none" } else { g.field }),
            text(g.found.as_str()),
            text(g.expected.as_str()),
            text(nearest),
            text(EDITION),
            text(clause(g.clause)),
        ]);
        Detail {
            fact: Some(fact),
            field: f.source(fact),
            values,
        }
    });
}

/// Plage et position de la chroma, communes à tous les ensembles d'un codec.
fn signal(codec: Codec, f: &VideoFacts, sink: &mut Sink<'_>) {
    if codec == Codec::Mpeg2 {
        return;
    }
    if codec == Codec::Hevc && f.full_range == Some(true) {
        sink.put(&rule::DVB_RANGE, "", false, || Detail {
            fact: Some(FactId::Range),
            field: f.source(FactId::Range),
            values: vec![text(EDITION), text(clause("§5.14.1.5.2"))],
        });
    }
    if f.seq.chroma != Chroma::C420 {
        return;
    }
    let (name, section) = match codec {
        Codec::Hevc => ("hevc", "§5.14.1.5.4"),
        _ => ("h264", "§5.5.3.3"),
    };
    // HEVC : un type n'est conseillé qu'en balayage progressif, pour BT.709 et BT.2020.
    let advised: Option<u8> = match (codec, f.primaries, f.seq.scan) {
        (Codec::H264, ..) | (_, Some(1), Scan::Progressive) => Some(0),
        (_, Some(9), Scan::Progressive) => Some(2),
        _ => None,
    };
    let reason = match f.chroma_loc {
        None => "absent",
        Some(l) if advised.is_none_or(|a| l == (a, a)) => return,
        Some(_) => "type",
    };
    let (top, bottom) = f.chroma_loc.unwrap_or_default();
    sink.put(&rule::DVB_CHROMA_LOC, reason, false, || Detail {
        fact: Some(FactId::ChromaLoc),
        field: f.source(FactId::ChromaLoc),
        values: vec![
            text(reason),
            text(name),
            uint(top),
            uint(bottom),
            text(advised.map_or("none".to_owned(), |a| a.to_string())),
            text(EDITION),
            text(clause(section)),
        ],
    });
}
