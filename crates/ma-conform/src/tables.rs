//! Limites de niveau, recopiées des normes : H.264 (08/2024) tables A-1 et A-2, H.265 (07/2024)
//! tables A.8 à A.10, H.262 (02/2000) tables 8-11 à 8-14 avec l'amendement 3 (03/2009), qui
//! ajoute le niveau `HighP` sans changer les autres.

/// Limites d'un niveau H.264 (table A-1) pour un profil.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct H264Limits {
    /// « 4.0 », « 1b ».
    pub level: &'static str,
    /// Macroblocs par seconde.
    pub max_mbps: u32,
    /// Macroblocs par image.
    pub max_fs: u32,
    pub max_dpb_mbs: u32,
    /// En unités de `vcl_factor` ou `nal_factor` bits par seconde, comme `max_cpb` en bits.
    pub max_br: u32,
    pub max_cpb: u32,
    /// Échantillons de luminance.
    pub max_vmv_r: u32,
    /// `cpbBrVclFactor` (table A-2 ; 1 000 en Baseline, Main et Extended, §A.3.1).
    pub vcl_factor: u32,
    /// `cpbBrNalFactor`.
    pub nal_factor: u32,
}

/// Niveau, `level_idc` (niveau 1b : 9), `MaxMBPS`, `MaxFS`, `MaxDpbMbs`, `MaxBR`, `MaxCPB`,
/// `MaxVmvR`.
type H264Row = (&'static str, u8, u32, u32, u32, u32, u32, u32);

const H264: [H264Row; 20] = [
    ("1.0", 10, 1_485, 99, 396, 64, 175, 64),
    ("1b", 9, 1_485, 99, 396, 128, 350, 64),
    ("1.1", 11, 3_000, 396, 900, 192, 500, 128),
    ("1.2", 12, 6_000, 396, 2_376, 384, 1_000, 128),
    ("1.3", 13, 11_880, 396, 2_376, 768, 2_000, 128),
    ("2.0", 20, 11_880, 396, 2_376, 2_000, 2_000, 128),
    ("2.1", 21, 19_800, 792, 4_752, 4_000, 4_000, 256),
    ("2.2", 22, 20_250, 1_620, 8_100, 4_000, 4_000, 256),
    ("3.0", 30, 40_500, 1_620, 8_100, 10_000, 10_000, 256),
    ("3.1", 31, 108_000, 3_600, 18_000, 14_000, 14_000, 512),
    ("3.2", 32, 216_000, 5_120, 20_480, 20_000, 20_000, 512),
    ("4.0", 40, 245_760, 8_192, 32_768, 20_000, 25_000, 512),
    ("4.1", 41, 245_760, 8_192, 32_768, 50_000, 62_500, 512),
    ("4.2", 42, 522_240, 8_704, 34_816, 50_000, 62_500, 512),
    ("5.0", 50, 589_824, 22_080, 110_400, 135_000, 135_000, 512),
    ("5.1", 51, 983_040, 36_864, 184_320, 240_000, 240_000, 512),
    ("5.2", 52, 2_073_600, 36_864, 184_320, 240_000, 240_000, 512),
    (
        "6.0", 60, 4_177_920, 139_264, 696_320, 240_000, 240_000, 8_192,
    ),
    (
        "6.1", 61, 8_355_840, 139_264, 696_320, 480_000, 480_000, 8_192,
    ),
    (
        "6.2", 62, 16_711_680, 139_264, 696_320, 800_000, 800_000, 8_192,
    ),
];

/// Limites du niveau `level_idc` ; `None` : niveau que la norme ne définit pas, ou profil hors de
/// l'annexe A. Niveau 1b : `level_idc` 11 avec `constraint_set3_flag` en Baseline, Main et
/// Extended (§A.3.1), `level_idc` 9 ailleurs (§A.3.2).
#[must_use]
pub fn h264_limits(level_idc: u8, constraint_set3: bool, profile_idc: u8) -> Option<H264Limits> {
    let (vcl_factor, nal_factor) = match profile_idc {
        66 | 77 | 88 => (1_000, 1_200),
        100 => (1_250, 1_500),
        110 => (3_000, 3_600),
        122 | 244 | 44 => (4_000, 4_800),
        _ => return None,
    };
    let low = matches!(profile_idc, 66 | 77 | 88);
    let row = match level_idc {
        9 if low => return None,
        11 if low && constraint_set3 => 9,
        idc => idc,
    };
    let &(level, _, max_mbps, max_fs, max_dpb_mbs, max_br, max_cpb, max_vmv_r) =
        H264.iter().find(|r| r.1 == row)?;
    Some(H264Limits {
        level,
        max_mbps,
        max_fs,
        max_dpb_mbs,
        max_br,
        max_cpb,
        max_vmv_r,
        vcl_factor,
        nal_factor,
    })
}

/// Limites d'un niveau et d'un tier HEVC (tables A.8 et A.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct H265Limits {
    pub level: &'static str,
    /// Échantillons de luminance par image, et par seconde.
    pub max_luma_ps: u32,
    pub max_luma_sr: u64,
    /// En unités de `BrVclFactor` ou `BrNalFactor` bits par seconde ; `None` : tier High sous le
    /// niveau 4, que la norme interdit.
    pub max_br: Option<u32>,
    /// En unités de `CpbVclFactor` ou `CpbNalFactor` bits.
    pub max_cpb: Option<u32>,
    pub max_slice_segments: u32,
    pub max_tile_rows: u16,
    pub max_tile_cols: u16,
}

/// Niveau, `general_level_idc`, `MaxLumaPs`, `MaxLumaSr`, `MaxBR` et `MaxCPB` (tiers Main et High ;
/// 0 : aucune valeur), `MaxSliceSegmentsPerPicture`, `MaxTileRows`, `MaxTileCols`.
type H265Row = (
    &'static str,
    u8,
    u32,
    u64,
    [u32; 2],
    [u32; 2],
    u32,
    u16,
    u16,
);

#[rustfmt::skip]
const H265: [H265Row; 17] = [
    ("1.0", 30, 36_864, 552_960, [128, 0], [350, 0], 16, 1, 1),
    ("2.0", 60, 122_880, 3_686_400, [1_500, 0], [1_500, 0], 16, 1, 1),
    ("2.1", 63, 245_760, 7_372_800, [3_000, 0], [3_000, 0], 20, 1, 1),
    ("3.0", 90, 552_960, 16_588_800, [6_000, 0], [6_000, 0], 30, 2, 2),
    ("3.1", 93, 983_040, 33_177_600, [10_000, 0], [10_000, 0], 40, 3, 3),
    ("4.0", 120, 2_228_224, 66_846_720, [12_000, 30_000], [12_000, 30_000], 75, 5, 5),
    ("4.1", 123, 2_228_224, 133_693_440, [20_000, 50_000], [20_000, 50_000], 75, 5, 5),
    ("5.0", 150, 8_912_896, 267_386_880, [25_000, 100_000], [25_000, 100_000], 200, 11, 10),
    ("5.1", 153, 8_912_896, 534_773_760, [40_000, 160_000], [40_000, 160_000], 200, 11, 10),
    ("5.2", 156, 8_912_896, 1_069_547_520, [60_000, 240_000], [60_000, 240_000], 200, 11, 10),
    ("6.0", 180, 35_651_584, 1_069_547_520, [60_000, 240_000], [60_000, 240_000], 600, 22, 20),
    ("6.1", 183, 35_651_584, 2_139_095_040, [120_000, 480_000], [120_000, 480_000], 600, 22, 20),
    ("6.2", 186, 35_651_584, 4_278_190_080, [240_000, 800_000], [240_000, 800_000], 600, 22, 20),
    ("6.3", 189, 80_216_064, 4_812_963_840, [320_000, 1_600_000], [240_000, 1_600_000], 600, 22, 20),
    ("7.0", 210, 142_606_336, 4_812_963_840, [320_000, 1_600_000], [240_000, 1_600_000], 1_800, 44, 40),
    ("7.1", 213, 142_606_336, 8_556_380_160, [480_000, 3_200_000], [480_000, 3_200_000], 1_800, 44, 40),
    ("7.2", 216, 142_606_336, 17_112_760_320, [960_000, 6_400_000], [960_000, 6_400_000], 1_800, 44, 40),
];

/// Limites du niveau `level_idc` (30 fois son numéro) ; `None` : niveau non défini, ou 8.5, sans
/// limite.
#[must_use]
pub fn h265_limits(level_idc: u8, high_tier: bool) -> Option<H265Limits> {
    let r = H265.iter().find(|r| r.1 == level_idc)?;
    let tier = |v: [u32; 2]| Some(v[usize::from(high_tier)]).filter(|v| *v != 0);
    Some(H265Limits {
        level: r.0,
        max_luma_ps: r.2,
        max_luma_sr: r.3,
        max_br: tier(r.4),
        max_cpb: tier(r.5),
        max_slice_segments: r.6,
        max_tile_rows: r.7,
        max_tile_cols: r.8,
    })
}

/// `CpbVclFactor` et `CpbNalFactor` (table A.10) d'un profil Main, Main 10, Main Still Picture ou
/// d'extension de plage, par son nom ; `None` : autre profil.
#[must_use]
pub fn h265_cpb_factors(profile: &str) -> Option<(u32, u32)> {
    let base = profile
        .trim_end_matches(" Intra")
        .trim_end_matches(" Still Picture");
    Some(match base {
        "Monochrome" => (667, 733),
        "Monochrome 10" => (833, 917),
        "Monochrome 12" | "Main" | "Main 10" => (1_000, 1_100),
        "Monochrome 16" => (1_333, 1_467),
        "Main 12" => (1_500, 1_650),
        "Main 4:2:2 10" => (1_667, 1_833),
        "Main 4:2:2 12" | "Main 4:4:4" => (2_000, 2_200),
        "Main 4:4:4 10" => (2_500, 2_750),
        "Main 4:4:4 12" => (3_000, 3_300),
        "Main 4:4:4 16" => (4_000, 4_400),
        _ => return None,
    })
}

/// Limites d'un couple profil et niveau MPEG-2, une seule couche.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mpeg2Limits {
    /// « MP@ML ».
    pub name: &'static str,
    pub max_width: u32,
    pub max_height: u32,
    /// Lignes admises à une autre cadence que 25 images par seconde (§8.2.1).
    pub max_height_not_25: u32,
    /// Images par seconde.
    pub max_frame_rate: u32,
    /// Échantillons de luminance par seconde.
    pub max_sample_rate: u32,
    /// Bits par seconde.
    pub max_bit_rate: u32,
    /// Bits.
    pub max_vbv: u32,
}

/// Limites de `profile_and_level_indication` ; `chroma` : `chroma_format` (1 : 4:2:0), qui change
/// la cadence d'échantillons du profil High. `None` : profil à plusieurs couches ou couple que la
/// norme ne définit pas.
#[must_use]
pub fn mpeg2_limits(profile_and_level: u8, chroma: u8) -> Option<Mpeg2Limits> {
    let by_chroma = |c420, c422| if chroma <= 1 { c420 } else { c422 };
    let (name, size, max_sample_rate, mbps, max_vbv) = match profile_and_level {
        0x4A => ("MP@LL", (352, 288, 288, 30), 3_041_280, 4, 475_136),
        0x58 => ("SP@ML", (720, 576, 480, 30), 10_368_000, 15, 1_835_008),
        0x48 => ("MP@ML", (720, 576, 480, 30), 10_368_000, 15, 1_835_008),
        0x46 => ("MP@H-14", (1440, 1088, 1088, 60), 47_001_600, 60, 7_340_032),
        0x44 => ("MP@HL", (1920, 1088, 1088, 60), 62_668_800, 80, 9_781_248),
        0x42 => (
            "MP@HighP",
            (1920, 1088, 1088, 60),
            125_337_600,
            80,
            9_781_248,
        ),
        0x18 => {
            let rate = by_chroma(14_745_600, 11_059_200);
            ("HP@ML", (720, 576, 576, 30), rate, 20, 2_441_216)
        }
        0x16 => {
            let rate = by_chroma(62_668_800, 47_001_600);
            ("HP@H-14", (1440, 1088, 1088, 60), rate, 80, 9_781_248)
        }
        0x14 => {
            let rate = by_chroma(83_558_400, 62_668_800);
            ("HP@HL", (1920, 1088, 1088, 60), rate, 100, 12_222_464)
        }
        0x85 => ("4:2:2@ML", (720, 608, 512, 30), 11_059_200, 50, 9_437_184),
        0x82 => (
            "4:2:2@HL",
            (1920, 1088, 1088, 60),
            62_668_800,
            300,
            47_185_920,
        ),
        _ => return None,
    };
    let (max_width, max_height, max_height_not_25, max_frame_rate) = size;
    Some(Mpeg2Limits {
        name,
        max_width,
        max_height,
        max_height_not_25,
        max_frame_rate,
        max_sample_rate,
        max_bit_rate: mbps * 1_000_000,
        max_vbv,
    })
}
