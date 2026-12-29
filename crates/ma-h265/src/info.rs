//! Faits et données de séquence tirés d'un SPS, de son VPS et de son PPS (SHEET.FACT.01,
//! DATA.SEQ.01), et nom d'un type de NAL.

use ma_bits::rules::RESERVED;
use ma_core::facts::{
    DeclaredRate, Entropy, FactId, FactUnit, LevelFact, PictureCoding, ProfileFact, TilesFact,
    VideoFacts,
};
use ma_core::{Chroma, Codec, Interp, Label, Ratio, Scan, SeqInfo};

use crate::{Hrd, Pps, Sps, Vps, Vui, labels, sat16};

/// Nom normatif du type de NAL (table 7-1) ; `None` pour un type réservé ou non spécifié.
#[must_use]
pub fn nal_unit_name(nal_unit_type: u8) -> Option<&'static str> {
    match labels::nal_unit_type(nal_unit_type) {
        Interp::Name(n) => Some(n),
        Interp::Msg(_) => None,
    }
}

/// Balayage d'après `general_progressive_source_flag` et `general_interlaced_source_flag`
/// (§7.4.4) : `Unknown` si les deux ou aucun.
#[must_use]
pub fn scan(sps: &Sps) -> Scan {
    match (sps.ptl.progressive_source, sps.ptl.interlaced_source) {
        (true, false) => Scan::Progressive,
        (false, true) => Scan::Interlaced,
        _ => Scan::Unknown,
    }
}

/// Données de séquence du SPS (§7.4.3.2.1, §E.3.1) : taille rognée par la fenêtre de
/// conformité, fréquence d'images `time_scale / num_units_in_tick` du VUI, sinon du VPS, divisée
/// par la durée d'une image en tics (`elemental_duration_in_tc_minus1` + 1 du HRD qui suit cette
/// horloge), et encore par deux si `field_seq_flag` = 1 (le tic est alors la durée d'une trame) ;
/// balayage d'après `general_progressive_source_flag` et `general_interlaced_source_flag`
/// (`Unknown` si les deux ou aucun) ; SAR du VUI, DAR déduit. Projection de [`facts`].
#[must_use]
pub fn seq_info(sps: &Sps, vps: Option<&Vps>) -> SeqInfo {
    facts(sps, vps, None).seq
}

/// Débits d'un HRD ; `None` s'il n'a pas été lu en entier (ses débits peuvent être ceux d'une
/// sous-couche inférieure) ou s'il n'en donne aucun.
fn declared_rate(h: Option<&Hrd>) -> Option<DeclaredRate> {
    let h = h.filter(|h| h.complete && (h.nal || h.vcl))?;
    Some(DeclaredRate::Hrd {
        nal: h.nal_rates.clone(),
        vcl: h.vcl_rates.clone(),
    })
}

/// HRD qui donne les longueurs des délais des SEI non imbriquées, sous `sps` et son VPS ; faux si
/// elles ne sont pas sûres (un délai peut alors être là sans pouvoir être lu).
///
/// Celui du SPS, sinon celui du VPS (`CpbDpbDelaysPresentFlag` vient de l'un ou de l'autre,
/// §E.3.2). Le HRD gardé du VPS est celui de l'ensemble de couches 0, à la dernière sous-couche :
/// il ne vaut que
/// - si le flux n'a qu'un calque : sinon, ces SEI suivent le HRD du point de fonctionnement qui
///   contient tous les calques (§D.3.1) ;
/// - si le SPS déclare autant de sous-couches : `cpb_cnt_minus1` peut différer de l'une à l'autre.
pub(crate) fn sei_hrd<'a>(sps: &'a Sps, vps: Option<&'a Vps>) -> (Option<&'a Hrd>, bool) {
    let present = |h: &&Hrd| h.nal || h.vcl;
    let own = sps.vui.as_ref().and_then(|v| v.hrd.as_ref());
    if let Some(h) = own.filter(present) {
        return (Some(h), h.complete);
    }
    // Un SPS coupé avait peut-être son propre HRD ; un VPS perdu ou coupé, le sien.
    let Some(vps) = vps.filter(|_| sps.complete) else {
        return (None, false);
    };
    let single_layer = vps.max_layers_minus1 == 0;
    match vps.hrd.as_ref() {
        Some(h) if present(&h) => {
            let usable = single_layer && h.complete && vps.max_sub_layers == sps.max_sub_layers;
            (usable.then_some(h), usable)
        }
        // Avec plusieurs calques, seul le HRD de l'ensemble 0 est gardé : un autre peut exister.
        _ => (own, single_layer && vps.complete),
    }
}

/// Les infos de trame (`pic_struct`, `source_scan_type`, `duplicate_flag`) sont dans
/// `pic_timing` : `frame_field_info_present_flag` ou, sans VUI, sa valeur déduite (§E.3.1).
#[must_use]
pub fn frame_field_info(sps: &Sps) -> bool {
    match &sps.vui {
        Some(v) => v.frame_field_info_present,
        None => sps.complete && sps.ptl.progressive_source && sps.ptl.interlaced_source,
    }
}

/// Taille d'affichage (largeur, hauteur) et rognage (gauche, droite, haut, bas), en échantillons de
/// luminance.
fn window(sps: &Sps) -> (u32, u32, [u32; 4]) {
    let chroma_array_type = if sps.separate_colour_plane {
        0
    } else {
        sps.chroma_format_idc
    };
    let (sub_w, sub_h) = match chroma_array_type {
        1 => (2, 2),
        2 => (2, 1),
        _ => (1, 1),
    };
    let [left, right, top, bottom] = sps.conf_win;
    let width = sps
        .width
        .saturating_sub(left.saturating_add(right).saturating_mul(sub_w));
    let height = sps
        .height
        .saturating_sub(top.saturating_add(bottom).saturating_mul(sub_h));
    let crop = [
        left.saturating_mul(sub_w),
        right.saturating_mul(sub_w),
        top.saturating_mul(sub_h),
        bottom.saturating_mul(sub_h),
    ];
    (width, height, crop)
}

/// Faits de la VUI.
fn vui_facts(f: &mut VideoFacts, v: &Vui) {
    f.video_format = v.video_format;
    f.primaries = v.colour_primaries;
    f.transfer = v.transfer_characteristics;
    f.matrix = v.matrix_coefficients;
    f.full_range = v.full_range;
    f.chroma_loc = v.chroma_loc;
}

/// Cadence des images codées, puis des images affichées (deux trames codées si `field_seq_flag` = 1).
///
/// À cadence fixe, une image entière affichée en deux ou trois trames (`pic_struct` 3 à 6) dure deux
/// durées élémentaires, sans compter la trame répétée (tableau E.7). Si le SPS annonce `pic_struct`
/// sans que l'appelant le connaisse, la durée de l'image est inconnue : aucune cadence.
fn rates(sps: &Sps, vps: Option<&Vps>, pic_struct: Option<u8>) -> (Option<Ratio>, Option<Ratio>) {
    let vui = sps.vui.as_ref();
    // Une horloge et le HRD qui la suit.
    let (timing, hrd) = match vui {
        Some(v) if v.timing.is_some() => (v.timing, v.hrd.as_ref()),
        _ => (vps.and_then(|v| v.timing), vps.and_then(|v| v.hrd.as_ref())),
    };
    let fixed = hrd.filter(|h| h.complete).and_then(|h| h.picture_ticks);
    let fields = vui.is_some_and(|v| v.field_seq);
    let units = match pic_struct {
        _ if fixed.is_none() || fields || !frame_field_info(sps) => Some(1),
        Some(0 | 7 | 8) => Some(1),
        Some(3..=6) => Some(2),
        _ => None,
    };
    // Sans cadence fixe déclarée, un tic par image.
    let ticks = fixed.unwrap_or(1);
    let rate = |pictures: u64| {
        let t = timing?;
        let ticks = units? * pictures * u64::from(ticks) * u64::from(t.num_units_in_tick);
        Ratio::reduced(u64::from(t.time_scale), ticks)
    };
    (rate(1), rate(if fields { 2 } else { 1 }))
}

/// Faits déclarés par le SPS, le VPS et le PPS actifs, avec leur origine ; ceux des SEI et de
/// l'image restent absents (`ma_es::video_facts` les ajoute). Débit : HRD du SPS, sinon du VPS.
/// Aucune cadence si elle est fixe et dépend de `pic_struct` ([`facts_shown`]).
#[must_use]
pub fn facts(sps: &Sps, vps: Option<&Vps>, pps: Option<&Pps>) -> VideoFacts {
    facts_shown(sps, vps, pps, None)
}

/// [`facts`], avec le `pic_struct` d'une image de la séquence : il dit si les images y durent une ou
/// deux durées élémentaires, la même chose pour toutes (§D.3.3).
#[must_use]
pub fn facts_shown(
    sps: &Sps,
    vps: Option<&Vps>,
    pps: Option<&Pps>,
    pic_struct: Option<u8>,
) -> VideoFacts {
    let (width, height, crop) = window(sps);
    let vui = sps.vui.as_ref();
    let field_seq = vui.is_some_and(|v| v.field_seq);
    let sps_timing = vui.and_then(|v| v.timing);
    let (picture_rate, frame_rate) = rates(sps, vps, pic_struct);
    let sar = vui
        .and_then(|v| v.sar)
        .and_then(|(n, d)| Ratio::reduced(u64::from(n), u64::from(d)));
    let ptl = &sps.ptl;
    let flags = ptl.constraint_flags;
    let profile = labels::profile(
        ptl.profile_idc,
        u8::try_from(flags >> 1).unwrap_or(0),
        flags & 1 == 1,
    )
    .unwrap_or(Interp::Msg(Label {
        id: RESERVED.id,
        args: [0, 0, 0, 0],
    }));
    let ctb = (4..=6)
        .contains(&sps.log2_ctb)
        .then(|| sat16(1u32 << sps.log2_ctb));
    let mut f = VideoFacts::new(SeqInfo {
        codec: Codec::Hevc,
        profile,
        level: Some(labels::level(ptl.level_idc)),
        tier: Some(labels::tier(ptl.tier)),
        width,
        height,
        coded_width: sps.width,
        coded_height: sps.height,
        frame_rate,
        scan: scan(sps),
        sar,
        dar: sar.and_then(|s| Ratio::display(s, width, height)),
        chroma: Chroma::from_format_idc(sps.chroma_format_idc),
        bit_depth_luma: sps.bit_depth_luma,
        bit_depth_chroma: sps.bit_depth_chroma,
        ctb_size: ctb,
    });
    f.picture_rate = picture_rate;
    f.crop = crop;
    if field_seq {
        f.coding = PictureCoding::Fields;
    }
    f.profile = Some(ProfileFact {
        idc: ptl.profile_idc,
        compat: ptl.compatibility,
        constraints: ptl.constraint_flags,
        space: Some(ptl.profile_space),
    });
    f.level = Some(LevelFact {
        idc: ptl.level_idc,
        high_tier: Some(ptl.tier),
    });
    f.output.max_reorder = Some(u32::from(sps.max_num_reorder));
    f.output.max_latency_plus1 = Some(sps.max_latency_increase_plus1);
    f.references.dpb = Some(sps.max_dec_pic_buffering);
    f.entropy = Some(Entropy::Cabac);
    f.tiles = pps.map(|p| {
        let (columns, rows) = p.tiles.as_ref().map_or((1, 1), |t| (t.columns, t.rows));
        TilesFact {
            columns,
            rows,
            wavefront: p.entropy_coding_sync,
        }
    });
    if let Some(v) = vui {
        vui_facts(&mut f, v);
    }
    let sps_rate = declared_rate(vui.and_then(|v| v.hrd.as_ref()));
    let units = Units {
        timing: if sps_timing.is_some() {
            (FactUnit::Sps, "vui_time_scale")
        } else {
            (FactUnit::Vps, "vps_time_scale")
        },
        hrd: if sps_rate.is_some() {
            FactUnit::Sps
        } else {
            FactUnit::Vps
        },
    };
    let vps_hrd = vps.and_then(|v| v.hrd.as_ref());
    let hrd = if sps_rate.is_some() {
        vui.and_then(|v| v.hrd.as_ref())
    } else {
        vps_hrd
    };
    f.bit_rate = sps_rate.or_else(|| declared_rate(vps_hrd));
    f.low_delay_hrd = hrd.filter(|_| f.bit_rate.is_some()).map(|h| h.low_delay);
    sources(&mut f, &units, pps);
    f
}

/// Unités de la cadence et du débit : SPS (VUI), sinon VPS.
struct Units {
    timing: (FactUnit, &'static str),
    hrd: FactUnit,
}

/// Origine de chaque fait déclaré. Le codage entropique n'a pas de champ : toujours CABAC.
fn sources(f: &mut VideoFacts, units: &Units, pps: Option<&Pps>) {
    let cropped = f.crop.iter().any(|&c| c != 0);
    let (sar, transfer) = (f.seq.sar.is_some(), f.transfer.is_some());
    let (range, loc) = (f.full_range.is_some(), f.chroma_loc.is_some());
    for (declared, fact, field) in [
        (true, FactId::Size, "pic_width_in_luma_samples"),
        (true, FactId::Scan, "general_progressive_source_flag"),
        (sar, FactId::Aspect, "aspect_ratio_idc"),
        (
            true,
            FactId::Crop,
            if cropped {
                "conf_win_left_offset"
            } else {
                "conformance_window_flag"
            },
        ),
        (true, FactId::OutputOrder, "sps_max_num_reorder_pics"),
        (true, FactId::Profile, "general_profile_idc"),
        (true, FactId::Level, "general_level_idc"),
        (true, FactId::Chroma, "chroma_format_idc"),
        (true, FactId::BitDepth, "bit_depth_luma_minus8"),
        (true, FactId::References, "sps_max_dec_pic_buffering_minus1"),
        (f.primaries.is_some(), FactId::Primaries, "colour_primaries"),
        (transfer, FactId::Transfer, "transfer_characteristics"),
        (f.matrix.is_some(), FactId::Matrix, "matrix_coeffs"),
        (range, FactId::Range, "video_full_range_flag"),
        (loc, FactId::ChromaLoc, "chroma_sample_loc_type_top_field"),
    ] {
        f.sources.set_if(declared, fact, FactUnit::Sps, field);
    }
    let (unit, field) = units.timing;
    let (rate, hrd) = (f.seq.frame_rate.is_some(), f.bit_rate.is_some());
    f.sources.set_if(rate, FactId::FrameRate, unit, field);
    f.sources
        .set_if(hrd, FactId::Bitrate, units.hrd, "bit_rate_value_minus1");
    let tiled = pps.is_some_and(|p| p.tiles.is_some());
    f.sources.set_if(
        pps.is_some(),
        FactId::Tiles,
        FactUnit::Pps,
        if tiled {
            "num_tile_columns_minus1"
        } else {
            "tiles_enabled_flag"
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Ptl, Tiles, Timing, Vui};
    use ma_core::facts::{HrdRate, OutputOrderFact, ReferencesFact};

    fn r(num: u32, den: u32) -> Option<Ratio> {
        Ratio::reduced(num.into(), den.into())
    }

    fn uhd() -> Sps {
        Sps {
            ptl: Ptl {
                profile_idc: 2,
                level_idc: 153,
                progressive_source: true,
                ..Ptl::default()
            },
            width: 3840,
            height: 2160,
            bit_depth_luma: 10,
            bit_depth_chroma: 10,
            log2_ctb: 6,
            vui: Some(Vui {
                sar: Some((1, 1)),
                ..Vui::default()
            }),
            core_ok: true,
            ..Sps::default()
        }
    }

    /// Débit d'une entrée de HRD, reconnaissable à `n`.
    fn hrd_rate(n: u64) -> HrdRate {
        HrdRate {
            bit_rate: n * 1_000,
            cpb_size: n * 7,
            cbr: n % 2 == 1,
        }
    }

    /// Chaque champ va dans son fait : valeurs toutes différentes, égalité entière.
    #[ma_trace::covers("SHEET.FACT.01")]
    #[test]
    fn each_field_reaches_its_fact() {
        let sps = Sps {
            ptl: Ptl {
                profile_space: 1,
                tier: true,
                profile_idc: 4,
                compatibility: 0x0800_0000,
                constraint_flags: 0x1A1,
                level_idc: 123,
                ..Ptl::default()
            },
            chroma_format_idc: 2,
            width: 640,
            height: 480,
            conf_win: [1, 2, 3, 4],
            max_dec_pic_buffering: 6,
            max_num_reorder: 3,
            max_latency_increase_plus1: 9,
            vui: Some(Vui {
                video_format: Some(5),
                colour_primaries: Some(9),
                transfer_characteristics: Some(18),
                matrix_coefficients: Some(10),
                full_range: Some(true),
                chroma_loc: Some((2, 4)),
                timing: Some(Timing {
                    num_units_in_tick: 1,
                    time_scale: 30,
                }),
                hrd: Some(Hrd {
                    nal: true,
                    vcl: true,
                    cpb_cnt: 2,
                    nal_rates: vec![hrd_rate(11), hrd_rate(12)],
                    vcl_rates: vec![hrd_rate(13), hrd_rate(14)],
                    low_delay: true,
                    complete: true,
                    ..Hrd::default()
                }),
                ..Vui::default()
            }),
            ..Sps::default()
        };
        let pps = Pps {
            tiles: Some(Tiles {
                columns: 7,
                rows: 8,
                ..Tiles::default()
            }),
            entropy_coding_sync: true,
            ..Pps::default()
        };
        let f = facts(&sps, None, Some(&pps));
        let want = VideoFacts {
            crop: [2, 4, 3, 4],
            picture_rate: r(30, 1),
            coding: PictureCoding::Frames,
            output: OutputOrderFact {
                max_reorder: Some(3),
                max_latency_plus1: Some(9),
                ..OutputOrderFact::default()
            },
            profile: Some(ProfileFact {
                idc: 4,
                compat: 0x0800_0000,
                constraints: 0x1A1,
                space: Some(1),
            }),
            level: Some(LevelFact {
                idc: 123,
                high_tier: Some(true),
            }),
            entropy: Some(Entropy::Cabac),
            references: ReferencesFact {
                max_ref_frames: None,
                dpb: Some(6),
            },
            tiles: Some(TilesFact {
                columns: 7,
                rows: 8,
                wavefront: true,
            }),
            video_format: Some(5),
            primaries: Some(9),
            transfer: Some(18),
            matrix: Some(10),
            full_range: Some(true),
            chroma_loc: Some((2, 4)),
            bit_rate: Some(DeclaredRate::Hrd {
                nal: vec![hrd_rate(11), hrd_rate(12)],
                vcl: vec![hrd_rate(13), hrd_rate(14)],
            }),
            low_delay_hrd: Some(true),
            sources: f.sources,
            ..VideoFacts::new(seq_info(&sps, None))
        };
        assert_eq!(f, want);
    }

    #[test]
    fn picture_without_tiles_is_one_tile() {
        let bare = facts(&uhd(), None, Some(&Pps::default()));
        assert_eq!(
            bare.tiles,
            Some(TilesFact {
                columns: 1,
                rows: 1,
                wavefront: false,
            })
        );
    }

    /// La cadence compte `elemental_duration_in_tc_minus1` (§E.3.2) du HRD qui va avec l'horloge.
    #[test]
    fn rate_counts_the_elemental_duration() {
        let timing = |time_scale| {
            Some(Timing {
                num_units_in_tick: 1,
                time_scale,
            })
        };
        let hrd = |ticks, complete| {
            Some(Hrd {
                picture_ticks: ticks,
                complete,
                ..Hrd::default()
            })
        };
        let sps = |time_scale, hrd, field_seq| Sps {
            vui: Some(Vui {
                timing: timing(time_scale),
                hrd,
                field_seq,
                ..Vui::default()
            }),
            ..uhd()
        };
        let rates = |s: &Sps, v: Option<&Vps>| {
            let f = facts(s, v, None);
            (f.seq.frame_rate, f.picture_rate)
        };
        let film = sps(48, hrd(Some(2), true), false);
        assert_eq!(rates(&film, None), (r(24, 1), r(24, 1)));
        let fields = sps(100, hrd(Some(2), true), true);
        assert_eq!(rates(&fields, None), (r(25, 1), r(50, 1)));
        // Cadence non fixe, ou HRD coupé (sous-couche inférieure) : un tic par image.
        for h in [hrd(None, true), hrd(Some(2), false), None] {
            assert_eq!(rates(&sps(50, h, false), None), (r(50, 1), r(50, 1)));
        }
        // L'horloge du VPS va avec le HRD du VPS.
        let vps = Vps {
            timing: timing(100),
            hrd: hrd(Some(2), true),
            ..Vps::default()
        };
        assert_eq!(rates(&uhd(), Some(&vps)), (r(50, 1), r(50, 1)));
        assert_eq!(rates(&sps(50, None, false), Some(&vps)).0, r(50, 1));
    }

    /// Tableau E.7 : une image de deux trames (`pic_struct` 3 à 6) dure deux fois la durée élémentaire.
    /// Le SPS seul ne dit pas `pic_struct` : aucune cadence plutôt qu'une fausse.
    #[test]
    fn rate_of_frames_shown_as_fields() {
        let sps = |fixed: bool, present| Sps {
            ptl: Ptl {
                interlaced_source: true,
                ..Ptl::default()
            },
            vui: Some(Vui {
                timing: Some(Timing {
                    num_units_in_tick: 1,
                    time_scale: 50,
                }),
                hrd: Some(Hrd {
                    picture_ticks: fixed.then_some(1),
                    complete: true,
                    ..Hrd::default()
                }),
                frame_field_info_present: present,
                ..Vui::default()
            }),
            ..uhd()
        };
        let rates = |s: &Sps, pic_struct| {
            let f = facts_shown(s, None, None, pic_struct);
            let named = f.source(FactId::FrameRate).is_some();
            assert_eq!(named, f.seq.frame_rate.is_some());
            (f.seq.frame_rate, f.picture_rate)
        };
        let both = |n| (r(n, 1), r(n, 1));
        for fields in 3..=6 {
            assert_eq!(rates(&sps(true, true), Some(fields)), both(25));
            // Sans cadence fixe, le tableau ne vaut pas : un tic par image (x265 entrelacé).
            assert_eq!(rates(&sps(false, true), Some(fields)), both(50));
        }
        for frame in [0, 7, 8] {
            assert_eq!(rates(&sps(true, true), Some(frame)), both(50));
            assert_eq!(rates(&sps(false, true), Some(frame)), both(50));
        }
        for unknown in [None, Some(1), Some(13)] {
            assert_eq!(rates(&sps(true, true), unknown), (None, None));
            assert_eq!(rates(&sps(false, true), unknown), both(50));
        }
        assert_eq!(rates(&sps(true, false), None), both(50));
    }

    /// Le balayage vient des indicateurs de source, même codé en trames : son origine aussi.
    #[ma_trace::covers("SHEET.FACT.02")]
    #[test]
    fn field_coded_scan_comes_from_the_source_flags() {
        let sps = Sps {
            vui: Some(Vui {
                field_seq: true,
                ..Vui::default()
            }),
            ..uhd()
        };
        let f = facts(&sps, None, None);
        assert_eq!(
            (f.coding, f.seq.scan),
            (PictureCoding::Fields, Scan::Progressive)
        );
        let s = f.source(FactId::Scan).unwrap();
        assert_eq!(
            (s.unit, s.field),
            (FactUnit::Sps, "general_progressive_source_flag")
        );
    }

    #[test]
    fn main10_uhd_with_vps_timing() {
        let vps = Vps {
            timing: Some(Timing {
                num_units_in_tick: 1,
                time_scale: 50,
            }),
            ..Vps::default()
        };
        let s = seq_info(&uhd(), Some(&vps));
        assert_eq!(s.codec, Codec::Hevc);
        assert_eq!(s.profile, Interp::Name("Main 10"));
        assert_eq!(
            s.level,
            Some(Interp::Msg(Label {
                id: "syn-level",
                args: [5, 1, 0, 0]
            }))
        );
        assert_eq!(s.tier, Some(Interp::Name("Main")));
        assert_eq!((s.width, s.height), (3840, 2160));
        assert_eq!(s.frame_rate, r(50, 1));
        assert_eq!(s.scan, Scan::Progressive);
        assert_eq!((s.sar, s.dar), (r(1, 1), r(16, 9)));
        assert_eq!(s.chroma, Chroma::C420);
        assert_eq!((s.bit_depth_luma, s.bit_depth_chroma), (10, 10));
        assert_eq!(s.ctb_size, Some(64));
        // Sans VPS ni temps dans le VUI : fréquence inconnue.
        assert_eq!(seq_info(&uhd(), None).frame_rate, None);
    }

    #[test]
    fn vui_timing_wins_and_window_crops() {
        let sps = Sps {
            width: 1920,
            height: 1088,
            conf_win: [0, 0, 0, 4],
            ptl: Ptl {
                profile_idc: 4,
                // Main 4:2:2 10, lower_bit_rate.
                constraint_flags: (0b1101_0000 << 1) | 1,
                interlaced_source: true,
                tier: true,
                ..Ptl::default()
            },
            chroma_format_idc: 2,
            log2_ctb: 9,
            vui: Some(Vui {
                timing: Some(Timing {
                    num_units_in_tick: 1001,
                    time_scale: 60_000,
                }),
                ..Vui::default()
            }),
            ..uhd()
        };
        let vps = Vps {
            timing: Some(Timing {
                num_units_in_tick: 1,
                time_scale: 25,
            }),
            ..Vps::default()
        };
        let s = seq_info(&sps, Some(&vps));
        assert_eq!(s.profile, Interp::Name("Main 4:2:2 10"));
        assert_eq!(s.tier, Some(Interp::Name("High")));
        // 4:2:2 : SubHeightC 1.
        assert_eq!((s.width, s.height), (1920, 1084));
        assert_eq!((s.coded_width, s.coded_height), (1920, 1088));
        assert_eq!(s.frame_rate, r(60_000, 1001));
        assert_eq!(s.scan, Scan::Interlaced);
        assert_eq!((s.sar, s.dar), (None, None));
        assert_eq!(s.chroma, Chroma::C422);
        assert_eq!(s.ctb_size, None);
        let both = Sps {
            ptl: Ptl {
                progressive_source: true,
                interlaced_source: true,
                profile_idc: 0,
                ..Ptl::default()
            },
            ..sps
        };
        let s = seq_info(&both, None);
        assert_eq!(s.scan, Scan::Unknown);
        assert!(matches!(s.profile, Interp::Msg(l) if l.id == "syn-reserved"));
    }

    #[test]
    fn nal_names() {
        assert_eq!(nal_unit_name(21), Some("CRA_NUT"));
        assert_eq!(nal_unit_name(8), Some("RASL_N"));
        assert_eq!(nal_unit_name(22), None);
        assert_eq!(nal_unit_name(50), None);
    }
}
