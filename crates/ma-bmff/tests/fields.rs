//! Décodage général des champs (`decode_fields`) : une boîte construite par
//! `ma_testkit::bmff::BoxBuf` par type de la liste de `MP4.PARSE.05` et par boîte déjà typée
//! (Tâches 4 à 6) ; tables lues par page ; vue des octets (`hex_page`) ; comptes hostiles.
#![allow(
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::assert_is_empty,
    clippy::trivially_copy_pass_by_ref,
    clippy::decimal_bitwise_operands
)]

use std::ops::Range;

use ma_bmff::{
    BoxTree, ByteSource, DecodeContext, Decoded, FIELD_KEYS, FieldValue, HEX_PAGE, Limits,
    MAX_TABLE_PAGE, ReadError, decode_fields, field_label_key, hex_page, read_header, read_tree,
};
use ma_testkit::bmff::{BoxBuf, aac_esds};
use ma_trace::covers;

use FieldValue::{Bool, FourCc as K, I64, Text, U64, Uuid};

fn decode_page(bytes: &[u8], page: Range<u64>) -> Result<Option<Decoded>, ReadError> {
    let h = read_header(&bytes, 0, bytes.len() as u64).unwrap().unwrap();
    decode_fields(
        &h,
        &bytes,
        &DecodeContext::default(),
        page,
        &Limits::default(),
    )
}

fn decode(bytes: &[u8]) -> Decoded {
    decode_page(bytes, 0..u64::from(MAX_TABLE_PAGE))
        .unwrap()
        .expect("boîte décodée")
}

fn field<'a>(d: &'a Decoded, name: &str) -> &'a FieldValue {
    &d.fields
        .iter()
        .find(|f| f.name == name)
        .unwrap_or_else(|| panic!("champ {name} absent de {:?}", d.fields))
        .value
}

fn text(s: &str) -> FieldValue {
    Text(s.into())
}

/// Colonne `col` des lignes de la table.
fn column(d: &Decoded, col: &str) -> Vec<FieldValue> {
    let t = d.table.as_ref().expect("table");
    let i = t
        .columns
        .iter()
        .position(|c| *c == col)
        .unwrap_or_else(|| panic!("colonne {col} absente de {:?}", t.columns));
    t.rows.iter().map(|r| r[i].clone()).collect()
}

fn bytes_len(v: &FieldValue) -> u64 {
    match v {
        FieldValue::Bytes { len, .. } => *len,
        other => panic!("octets attendus : {other:?}"),
    }
}

fn full(kind: &[u8; 4], version: u8, flags: u32) -> BoxBuf {
    BoxBuf::full(*kind, version, flags)
}

fn plain(kind: &[u8; 4]) -> BoxBuf {
    BoxBuf::new(*kind)
}

fn uuid_box(uuid: [u8; 16], version: u8, flags: u32) -> BoxBuf {
    let mut b = BoxBuf::new(*b"uuid");
    b.bytes(&uuid).u8(version).bytes(&flags.to_be_bytes()[1..]);
    b
}

const KID: [u8; 16] = [0x11; 16];
const WIDEVINE: [u8; 16] = [
    0xed, 0xef, 0x8b, 0xa9, 0x79, 0xd6, 0x4a, 0xce, 0xa3, 0xc8, 0x27, 0xdc, 0xd5, 0x1d, 0x21, 0xed,
];
const PIFF_SENC: [u8; 16] = [
    0xa2, 0x39, 0x4f, 0x52, 0x5a, 0x9b, 0x4f, 0x14, 0xa2, 0x44, 0x6c, 0x42, 0x7c, 0x64, 0x8d, 0xf4,
];
const PIFF_TENC: [u8; 16] = [
    0x89, 0x74, 0xdb, 0xce, 0x7b, 0xe7, 0x4c, 0x51, 0x84, 0xf9, 0x71, 0x48, 0xf9, 0x88, 0x25, 0x54,
];
const PIFF_PSSH: [u8; 16] = [
    0xd0, 0x8a, 0x4f, 0x18, 0x10, 0xf3, 0x4a, 0x82, 0xb6, 0xc8, 0x32, 0xd8, 0xab, 0xa1, 0x83, 0xd3,
];
const TFXD: [u8; 16] = [
    0x6d, 0x1d, 0x9b, 0x05, 0x42, 0xd5, 0x44, 0xe6, 0x80, 0xe2, 0x14, 0x1d, 0xaf, 0xf7, 0x57, 0xb2,
];
const TFRF: [u8; 16] = [
    0xd4, 0x80, 0x7e, 0xf2, 0xca, 0x39, 0x46, 0x95, 0x8e, 0x54, 0x26, 0xcb, 0x9e, 0x46, 0xa7, 0x9f,
];

type Check = Box<dyn Fn(&Decoded)>;

/// Cas : nom, octets de la boîte, vérification.
fn cases() -> Vec<(&'static str, Vec<u8>, Check)> {
    let mut v: Vec<(&'static str, Vec<u8>, Check)> = Vec::new();
    let mut add = |name: &'static str, b: BoxBuf, check: Check| v.push((name, b.finish(), check));

    // ── Liste de MP4.PARSE.05 ──
    let mut b = full(b"kind", 0, 0);
    b.bytes(b"urn:mpeg:dash:role:2011\0main\0");
    add(
        "kind",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "scheme_uri"), &text("urn:mpeg:dash:role:2011"));
            assert_eq!(field(d, "value"), &text("main"));
        }),
    );
    let mut b = full(b"elng", 0, 0);
    b.bytes(b"en-US\0");
    add(
        "elng",
        b,
        Box::new(|d| assert_eq!(field(d, "extended_language"), &text("en-US"))),
    );
    let mut b = plain(b"name");
    b.bytes(b"Track 1");
    add(
        "name",
        b,
        Box::new(|d| assert_eq!(field(d, "name"), &text("Track 1"))),
    );
    let mut b = plain(b"udta");
    b.child({
        let mut n = plain(b"name");
        n.bytes(b"x");
        n
    });
    add(
        "udta",
        b,
        Box::new(|d| assert!(d.fields.is_empty() && d.version.is_none())),
    );
    let mut b = full(b"meta", 0, 0);
    b.child(full(b"hdlr", 0, 0));
    add(
        "meta",
        b,
        Box::new(|d| assert_eq!((d.version, d.flags), (Some(0), Some(0)))),
    );
    let mut b = full(b"hdlr", 0, 0);
    b.u32(0).fourcc(*b"vide").zeros(12).bytes(b"Video\0");
    add(
        "hdlr",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "handler_type"), &K(*b"vide"));
            assert_eq!(field(d, "name"), &text("Video"));
        }),
    );
    // hdlr QuickTime : nom en chaîne comptée.
    let mut b = full(b"hdlr", 0, 0);
    b.fourcc(*b"mhlr")
        .fourcc(*b"soun")
        .zeros(12)
        .u8(5)
        .bytes(b"Sound");
    add(
        "hdlr (QuickTime)",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "pre_defined"), &K(*b"mhlr"));
            assert_eq!(field(d, "name"), &text("Sound"));
        }),
    );
    add(
        "ilst",
        plain(b"ilst"),
        Box::new(|d| assert!(d.fields.is_empty())),
    );
    let mut b = plain(b"data");
    b.u32(1).u32(0).bytes(b"Title");
    add(
        "data",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "data_type"), &U64(1));
            assert_eq!(field(d, "value"), &text("Title"));
        }),
    );
    let mut b = plain(b"data");
    b.u32(21).u32(0).u16(0xFFFE);
    add(
        "data (entier signé)",
        b,
        Box::new(|d| assert_eq!(field(d, "value"), &I64(-2))),
    );
    let mut b = full(b"keys", 0, 0);
    b.u32(1).u32(8 + 5).fourcc(*b"mdta").bytes(b"title");
    add(
        "keys",
        b,
        Box::new(|d| {
            assert_eq!(column(d, "namespace"), [K(*b"mdta")]);
            assert_eq!(column(d, "value"), [text("title")]);
        }),
    );
    let mut b = BoxBuf::new([0xA9, b'n', b'a', b'm']);
    b.u16(5).u16(0).bytes(b"Hello");
    add(
        "©nam (udta QuickTime)",
        b,
        Box::new(|d| assert_eq!(column(d, "text"), [text("Hello")])),
    );
    let mut b = plain(b"tref");
    b.child({
        let mut c = plain(b"cdsc");
        c.u32(1);
        c
    });
    add("tref", b, Box::new(|d| assert!(d.fields.is_empty())));
    let mut b = plain(b"cdsc");
    b.u32(1).u32(2);
    add(
        "tref › cdsc",
        b,
        Box::new(|d| assert_eq!(column(d, "track_id"), [U64(1), U64(2)])),
    );
    let mut b = full(b"sgpd", 1, 0);
    b.fourcc(*b"roll").u32(2).u32(2).i16(-1).i16(3);
    add(
        "sgpd roll",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "grouping_type"), &K(*b"roll"));
            assert_eq!(field(d, "default_length"), &U64(2));
            assert_eq!(column(d, "roll_distance"), [I64(-1), I64(3)]);
        }),
    );
    let mut b = full(b"sgpd", 1, 0);
    b.fourcc(*b"rap ").u32(1).u32(1).u8(0x85);
    add(
        "sgpd rap",
        b,
        Box::new(|d| {
            assert_eq!(column(d, "num_leading_samples_known"), [Bool(true)]);
            assert_eq!(column(d, "num_leading_samples"), [U64(5)]);
        }),
    );
    let mut b = full(b"sgpd", 2, 0);
    b.fourcc(*b"sync").u32(1).u32(1).u32(1).u8(20);
    add(
        "sgpd sync",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "default_group_description_index"), &U64(1));
            assert_eq!(column(d, "nal_unit_type"), [U64(20)]);
        }),
    );
    let mut b = full(b"sgpd", 1, 0);
    b.fourcc(*b"seig")
        .u32(0)
        .u32(1)
        .u32(37)
        .u8(0)
        .u8(0x19)
        .u8(1)
        .u8(0)
        .bytes(&KID)
        .u8(16)
        .bytes(&[0x22; 16]);
    add(
        "sgpd seig (longueur par entrée, IV constant)",
        b,
        Box::new(|d| {
            assert_eq!(column(d, "crypt_byte_block"), [U64(1)]);
            assert_eq!(column(d, "skip_byte_block"), [U64(9)]);
            assert_eq!(column(d, "is_protected"), [Bool(true)]);
            assert_eq!(column(d, "kid"), [Uuid(KID)]);
            assert_eq!(bytes_len(&column(d, "constant_iv")[0]), 16);
        }),
    );
    let mut b = full(b"sbgp", 1, 0);
    b.fourcc(*b"roll")
        .u32(9)
        .u32(2)
        .u32(10)
        .u32(1)
        .u32(5)
        .u32(0);
    add(
        "sbgp",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "grouping_type_parameter"), &U64(9));
            assert_eq!(column(d, "sample_count"), [U64(10), U64(5)]);
            assert_eq!(column(d, "group_description_index"), [U64(1), U64(0)]);
        }),
    );
    let mut b = full(b"saio", 1, 1);
    b.fourcc(*b"cenc").u32(0).u32(1).u64(1234);
    add(
        "saio",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "aux_info_type"), &K(*b"cenc"));
            assert_eq!(column(d, "offset"), [U64(1234)]);
        }),
    );
    let mut b = full(b"saiz", 0, 0);
    b.u8(0).u32(3).bytes(&[16, 16, 22]);
    add(
        "saiz",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "sample_count"), &U64(3));
            assert_eq!(column(d, "sample_info_size"), [U64(16), U64(16), U64(22)]);
        }),
    );
    let mut b = full(b"senc", 0, 2);
    b.u32(2);
    for _ in 0..2 {
        b.bytes(&[7; 8]).u16(1).u16(5).u32(100);
    }
    add(
        "senc (IV de 8 octets déduit)",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "sample_count"), &U64(2));
            assert_eq!(field(d, "iv_size"), &U64(8));
            assert_eq!(column(d, "subsample_count"), [U64(1), U64(1)]);
            assert_eq!(column(d, "subsamples"), [text("5:100"), text("5:100")]);
            assert_eq!(bytes_len(&column(d, "iv")[0]), 8);
        }),
    );
    let mut b = full(b"subs", 0, 0);
    b.u32(1).u32(1).u16(2);
    b.u16(10).u8(1).u8(0).u32(0).u16(20).u8(0).u8(1).u32(7);
    add(
        "subs",
        b,
        Box::new(|d| {
            assert_eq!(column(d, "sample_delta"), [U64(1)]);
            assert_eq!(column(d, "subsamples"), [text("10:1:0:0 20:0:1:7")]);
        }),
    );
    let mut b = full(b"sdtp", 0, 0);
    b.bytes(&[0b0010_0100, 0b0101_1000]);
    add(
        "sdtp",
        b,
        Box::new(|d| {
            assert_eq!(d.table.as_ref().unwrap().total, 2);
            assert_eq!(column(d, "is_leading"), [U64(0), U64(1)]);
            assert_eq!(column(d, "sample_depends_on"), [U64(2), U64(1)]);
            assert_eq!(column(d, "sample_is_depended_on"), [U64(1), U64(2)]);
            assert_eq!(column(d, "sample_has_redundancy"), [U64(0), U64(0)]);
        }),
    );
    let mut b = full(b"prft", 1, 0);
    b.u32(1).u64(0xE000_0000_8000_0000).u64(90_000);
    add(
        "prft",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "reference_track_id"), &U64(1));
            assert_eq!(field(d, "ntp_timestamp"), &U64(0xE000_0000_8000_0000));
            assert_eq!(field(d, "media_time"), &U64(90_000));
        }),
    );
    add(
        "mfra",
        plain(b"mfra"),
        Box::new(|d| assert!(d.fields.is_empty())),
    );
    let mut b = full(b"tfra", 1, 0);
    b.u32(1)
        .u32(0b01_00_11)
        .u32(1)
        .u64(100)
        .u64(2000)
        .u16(1)
        .u8(1)
        .u32(3);
    add(
        "tfra",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "track_id"), &U64(1));
            assert_eq!(column(d, "time"), [U64(100)]);
            assert_eq!(column(d, "moof_offset"), [U64(2000)]);
            assert_eq!(column(d, "traf_number"), [U64(1)]);
            assert_eq!(column(d, "trun_number"), [U64(1)]);
            assert_eq!(column(d, "sample_number"), [U64(3)]);
        }),
    );
    let mut b = full(b"mfro", 0, 0);
    b.u32(64);
    add(
        "mfro",
        b,
        Box::new(|d| assert_eq!(field(d, "size"), &U64(64))),
    );
    let mut b = full(b"leva", 0, 0);
    b.u8(2).u32(1).u8(0).fourcc(*b"roll").u32(1).u8(0x84).u32(5);
    add(
        "leva",
        b,
        Box::new(|d| {
            assert_eq!(column(d, "track_id"), [U64(1), U64(1)]);
            assert_eq!(column(d, "padding_flag"), [Bool(false), Bool(true)]);
            assert_eq!(column(d, "assignment_type"), [U64(0), U64(4)]);
            assert_eq!(column(d, "grouping_type"), [K(*b"roll"), K([0; 4])]);
            assert_eq!(column(d, "sub_track_id"), [U64(0), U64(5)]);
        }),
    );
    let mut b = full(b"ssix", 0, 0);
    b.u32(1).u32(2).u32(100).u32((1 << 24) | 200);
    add(
        "ssix",
        b,
        Box::new(|d| {
            assert_eq!(column(d, "range_count"), [U64(2)]);
            assert_eq!(column(d, "ranges"), [text("0:100 1:200")]);
        }),
    );
    let mut b = full(b"trep", 0, 0);
    b.u32(3);
    add(
        "trep",
        b,
        Box::new(|d| assert_eq!(field(d, "track_id"), &U64(3))),
    );
    let mut b = plain(b"colr");
    b.fourcc(*b"nclx").u16(9).u16(16).u16(9).u8(0x80);
    add(
        "colr nclx",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "colour_type"), &K(*b"nclx"));
            assert_eq!(field(d, "colour_primaries"), &U64(9));
            assert_eq!(field(d, "transfer_characteristics"), &U64(16));
            assert_eq!(field(d, "matrix_coefficients"), &U64(9));
            assert_eq!(field(d, "full_range_flag"), &Bool(true));
        }),
    );
    let mut b = plain(b"colr");
    b.fourcc(*b"prof").bytes(&[1, 2, 3]);
    add(
        "colr ICC",
        b,
        Box::new(|d| assert_eq!(bytes_len(field(d, "icc_profile")), 3)),
    );
    let mut b = plain(b"pasp");
    b.u32(4).u32(3);
    add(
        "pasp",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "h_spacing"), &U64(4));
            assert_eq!(field(d, "v_spacing"), &U64(3));
        }),
    );
    let mut b = plain(b"clap");
    for x in [1920u32, 1, 1080, 1, 0, 1, 0xFFFF_FFFE, 1] {
        b.u32(x);
    }
    add(
        "clap",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "clean_aperture_width_n"), &U64(1920));
            assert_eq!(field(d, "vert_off_n"), &I64(-2));
        }),
    );
    let mut b = plain(b"btrt");
    b.u32(1000).u32(5_000_000).u32(4_000_000);
    add(
        "btrt",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "buffer_size_db"), &U64(1000));
            assert_eq!(field(d, "max_bitrate"), &U64(5_000_000));
            assert_eq!(field(d, "avg_bitrate"), &U64(4_000_000));
        }),
    );
    let mut b = plain(b"fiel");
    b.u8(2).u8(6);
    add(
        "fiel",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "fields"), &U64(2));
            assert_eq!(field(d, "detail"), &U64(6));
        }),
    );
    let mut b = plain(b"mdcv");
    for x in [8500u16, 39850, 6550, 2300, 35400, 14600, 15635, 16450] {
        b.u16(x);
    }
    b.u32(10_000_000).u32(50);
    add(
        "mdcv",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "display_primaries_x_0"), &U64(8500));
            assert_eq!(field(d, "white_point_y"), &U64(16450));
            assert_eq!(
                field(d, "max_display_mastering_luminance"),
                &U64(10_000_000)
            );
            assert_eq!(field(d, "min_display_mastering_luminance"), &U64(50));
        }),
    );
    let mut b = plain(b"clli");
    b.u16(1000).u16(400);
    add(
        "clli",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "max_content_light_level"), &U64(1000));
            assert_eq!(field(d, "max_pic_average_light_level"), &U64(400));
        }),
    );
    for kind in [b"dvcC", b"dvvC"] {
        let mut b = plain(kind);
        b.u8(1)
            .u8(0)
            .u16((8 << 9) | (6 << 3) | 0b101)
            .u8(1 << 4)
            .zeros(19);
        add(
            "dvcC/dvvC",
            b,
            Box::new(|d| {
                assert_eq!(field(d, "dv_version_major"), &U64(1));
                assert_eq!(field(d, "dv_profile"), &U64(8));
                assert_eq!(field(d, "dv_level"), &U64(6));
                assert_eq!(field(d, "rpu_present_flag"), &Bool(true));
                assert_eq!(field(d, "el_present_flag"), &Bool(false));
                assert_eq!(field(d, "bl_present_flag"), &Bool(true));
                assert_eq!(field(d, "dv_bl_signal_compatibility_id"), &U64(1));
            }),
        );
    }
    let mut b = plain(b"av1C");
    b.u8(0x81).u8(0x08).u8(0x0C).u8(0x00).bytes(&[0x0A, 0x0B]);
    add(
        "av1C",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "version"), &U64(1));
            assert_eq!(field(d, "seq_profile"), &U64(0));
            assert_eq!(field(d, "seq_level_idx_0"), &U64(8));
            assert_eq!(field(d, "chroma_subsampling_x"), &Bool(true));
            assert_eq!(field(d, "chroma_subsampling_y"), &Bool(true));
            assert_eq!(field(d, "monochrome"), &Bool(false));
            assert_eq!(bytes_len(field(d, "config_obus")), 2);
        }),
    );
    let mut b = full(b"vpcC", 1, 0);
    b.u8(2)
        .u8(31)
        .u8((10 << 4) | (1 << 1) | 1)
        .u8(9)
        .u8(16)
        .u8(9)
        .u16(0);
    add(
        "vpcC",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "profile"), &U64(2));
            assert_eq!(field(d, "level"), &U64(31));
            assert_eq!(field(d, "bit_depth"), &U64(10));
            assert_eq!(field(d, "chroma_subsampling"), &U64(1));
            assert_eq!(field(d, "video_full_range_flag"), &Bool(true));
            assert_eq!(field(d, "transfer_characteristics"), &U64(16));
        }),
    );
    let mut b = full(b"emsg", 1, 0);
    b.u32(1000)
        .u64(5000)
        .u32(10)
        .u32(7)
        .bytes(b"urn:x\0v\0")
        .bytes(&[1, 2, 3]);
    add(
        "emsg v1",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "scheme_id_uri"), &text("urn:x"));
            assert_eq!(field(d, "value"), &text("v"));
            assert_eq!(field(d, "timescale"), &U64(1000));
            assert_eq!(field(d, "presentation_time"), &U64(5000));
            assert_eq!(field(d, "event_duration"), &U64(10));
            assert_eq!(field(d, "id"), &U64(7));
            assert_eq!(bytes_len(field(d, "message_data")), 3);
        }),
    );
    let mut b = full(b"emsg", 0, 0);
    b.bytes(b"urn:y\0\0")
        .u32(90_000)
        .u32(30)
        .u32(0xFFFF_FFFF)
        .u32(1);
    add(
        "emsg v0",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "presentation_time_delta"), &U64(30));
            assert_eq!(field(d, "event_duration"), &U64(0xFFFF_FFFF));
        }),
    );
    let mut b = full(b"emib", 0, 0);
    b.u32(0).i64(-5).u32(10).u32(2).bytes(b"urn:a\0b\0").u8(9);
    add(
        "emib",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "presentation_time_delta"), &I64(-5));
            assert_eq!(field(d, "event_duration"), &U64(10));
            assert_eq!(field(d, "id"), &U64(2));
            assert_eq!(field(d, "scheme_id_uri"), &text("urn:a"));
            assert_eq!(field(d, "value"), &text("b"));
            assert_eq!(bytes_len(field(d, "message_data")), 1);
        }),
    );
    add(
        "emeb",
        full(b"emeb", 0, 0),
        Box::new(|d| assert_eq!((d.version, d.fields.len()), (Some(0), 0))),
    );
    let mut b = plain(b"evte");
    b.zeros(6).u16(1);
    add(
        "evte",
        b,
        Box::new(|d| assert_eq!(field(d, "data_reference_index"), &U64(1))),
    );
    let mut b = full(b"silb", 0, 0);
    b.u32(1).bytes(b"urn:s\0v\0").u8(1).u8(0);
    add(
        "silb",
        b,
        Box::new(|d| {
            assert_eq!(column(d, "scheme_id_uri"), [text("urn:s")]);
            assert_eq!(column(d, "atleast_one_flag"), [Bool(true)]);
            assert_eq!(field(d, "other_schemes_flag"), &Bool(false));
        }),
    );

    // ── Boîtes typées par les Tâches 4 à 6 ──
    let mut b = plain(b"ftyp");
    b.fourcc(*b"isom")
        .u32(512)
        .fourcc(*b"iso2")
        .fourcc(*b"avc1");
    add(
        "ftyp",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "major_brand"), &K(*b"isom"));
            assert_eq!(field(d, "minor_version"), &U64(512));
            assert_eq!(column(d, "brand"), [K(*b"iso2"), K(*b"avc1")]);
        }),
    );
    let mut b = full(b"mvhd", 0, 0);
    b.u32(1)
        .u32(2)
        .u32(1000)
        .u32(5000)
        .i32(0x1_0000)
        .i16(0x100)
        .zeros(10);
    for m in [0x1_0000i32, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x4000_0000] {
        b.i32(m);
    }
    b.zeros(24).u32(3);
    add(
        "mvhd",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "creation_time"), &U64(1));
            assert_eq!(field(d, "timescale"), &U64(1000));
            assert_eq!(field(d, "duration"), &U64(5000));
            assert_eq!(field(d, "rate"), &I64(0x1_0000));
            assert_eq!(field(d, "volume"), &I64(0x100));
            assert_eq!(field(d, "next_track_id"), &U64(3));
        }),
    );
    let mut b = full(b"tkhd", 1, 3);
    b.u64(1).u64(2).u32(7).u32(0).u64(9000).zeros(8);
    b.i16(0)
        .i16(1)
        .i16(0)
        .u16(0)
        .zeros(36)
        .u32(1920 << 16)
        .u32(1080 << 16);
    add(
        "tkhd",
        b,
        Box::new(|d| {
            assert_eq!((d.version, d.flags), (Some(1), Some(3)));
            assert_eq!(field(d, "track_id"), &U64(7));
            assert_eq!(field(d, "duration"), &U64(9000));
            assert_eq!(field(d, "alternate_group"), &I64(1));
            assert_eq!(field(d, "width"), &U64(1920));
            assert_eq!(field(d, "height"), &U64(1080));
        }),
    );
    let mut b = full(b"mdhd", 0, 0);
    b.u32(0).u32(0).u32(48_000).u32(96_000).u16(0x55C4).u16(0);
    add(
        "mdhd",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "timescale"), &U64(48_000));
            assert_eq!(field(d, "duration"), &U64(96_000));
            assert_eq!(field(d, "language"), &text("und"));
        }),
    );
    let mut b = full(b"vmhd", 0, 1);
    b.u16(0).u16(0).u16(0).u16(0);
    add(
        "vmhd",
        b,
        Box::new(|d| assert_eq!(field(d, "graphics_mode"), &U64(0))),
    );
    let mut b = full(b"smhd", 0, 0);
    b.i16(-256).u16(0);
    add(
        "smhd",
        b,
        Box::new(|d| assert_eq!(field(d, "balance"), &I64(-256))),
    );
    let mut b = full(b"elst", 0, 0);
    b.u32(1).u32(1000).i32(-1).i32(0x1_0000);
    add(
        "elst",
        b,
        Box::new(|d| {
            assert_eq!(column(d, "segment_duration"), [U64(1000)]);
            assert_eq!(column(d, "media_time"), [I64(-1)]);
            assert_eq!(column(d, "media_rate"), [I64(0x1_0000)]);
        }),
    );
    let mut b = full(b"stts", 0, 0);
    b.u32(2).u32(3).u32(100).u32(1).u32(50);
    add(
        "stts",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "entry_count"), &U64(2));
            assert_eq!(column(d, "sample_count"), [U64(3), U64(1)]);
            assert_eq!(column(d, "sample_delta"), [U64(100), U64(50)]);
        }),
    );
    let mut b = full(b"ctts", 1, 0);
    b.u32(1).u32(2).i32(-100);
    add(
        "ctts",
        b,
        Box::new(|d| assert_eq!(column(d, "sample_offset"), [I64(-100)])),
    );
    let mut b = full(b"stsc", 0, 0);
    b.u32(1).u32(1).u32(8).u32(1);
    add(
        "stsc",
        b,
        Box::new(|d| {
            assert_eq!(column(d, "first_chunk"), [U64(1)]);
            assert_eq!(column(d, "samples_per_chunk"), [U64(8)]);
            assert_eq!(column(d, "sample_description_index"), [U64(1)]);
        }),
    );
    let mut b = full(b"stsz", 0, 0);
    b.u32(0).u32(3).u32(10).u32(20).u32(30);
    add(
        "stsz",
        b,
        Box::new(|d| assert_eq!(column(d, "entry_size"), [U64(10), U64(20), U64(30)])),
    );
    let mut b = full(b"stsz", 0, 0);
    b.u32(7).u32(100);
    add(
        "stsz (taille constante)",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "sample_size"), &U64(7));
            assert_eq!(field(d, "sample_count"), &U64(100));
            assert!(d.table.is_none());
        }),
    );
    let mut b = full(b"stz2", 0, 0);
    b.u24_(0).u8(4).u32(3).bytes(&[0x12, 0x30]);
    add(
        "stz2",
        b,
        Box::new(|d| assert_eq!(column(d, "entry_size"), [U64(1), U64(2), U64(3)])),
    );
    let mut b = full(b"stco", 0, 0);
    b.u32(2).u32(100).u32(200);
    add(
        "stco",
        b,
        Box::new(|d| assert_eq!(column(d, "chunk_offset"), [U64(100), U64(200)])),
    );
    let mut b = full(b"co64", 0, 0);
    b.u32(1).u64(1 << 40);
    add(
        "co64",
        b,
        Box::new(|d| assert_eq!(column(d, "chunk_offset"), [U64(1 << 40)])),
    );
    let mut b = full(b"stss", 0, 0);
    b.u32(2).u32(25).u32(1);
    add(
        "stss (ordre du fichier)",
        b,
        Box::new(|d| assert_eq!(column(d, "sample_number"), [U64(25), U64(1)])),
    );
    let mut b = full(b"stsd", 0, 0);
    b.u32(1).child(plain(b"avc1"));
    add(
        "stsd",
        b,
        Box::new(|d| assert_eq!(field(d, "entry_count"), &U64(1))),
    );
    let mut b = full(b"dref", 0, 0);
    b.u32(1).child(full(b"url ", 0, 1));
    add(
        "dref",
        b,
        Box::new(|d| assert_eq!(field(d, "entry_count"), &U64(1))),
    );
    add(
        "url ",
        full(b"url ", 0, 1),
        Box::new(|d| assert_eq!(d.flags, Some(1))),
    );
    let mut b = full(b"cprt", 0, 0);
    b.u16(0x15C7).bytes(b"(c) x\0");
    add(
        "cprt",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "language"), &text("eng"));
            assert_eq!(field(d, "notice"), &text("(c) x"));
        }),
    );
    let mut b = plain(b"avcC");
    b.u8(1)
        .u8(100)
        .u8(0)
        .u8(40)
        .u8(0xFF)
        .u8(0xE1)
        .u16(4)
        .bytes(&[0x67, 1, 2, 3]);
    b.u8(1).u16(2).bytes(&[0x68, 1]);
    add(
        "avcC",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "avc_profile_indication"), &U64(100));
            assert_eq!(field(d, "avc_level_indication"), &U64(40));
            assert_eq!(field(d, "length_size"), &U64(4));
            assert_eq!(column(d, "set"), [text("sps"), text("pps")]);
            assert_eq!(column(d, "length"), [U64(4), U64(2)]);
        }),
    );
    let mut b = plain(b"hvcC");
    b.u8(1)
        .u8(0x21)
        .u32(0x6000_0000)
        .zeros(6)
        .u8(120)
        .u16(0xF000)
        .u8(0xFC);
    b.u8(0xFD).u8(0xF8).u8(0xF8).u16(0).u8(0x0F).u8(1);
    b.u8(0x80 | 33).u16(1).u16(3).bytes(&[0x42, 1, 1]);
    add(
        "hvcC",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "general_profile_idc"), &U64(1));
            assert_eq!(field(d, "general_tier_flag"), &Bool(true));
            assert_eq!(field(d, "general_level_idc"), &U64(120));
            assert_eq!(field(d, "length_size"), &U64(4));
            assert_eq!(column(d, "nal_unit_type"), [U64(33)]);
        }),
    );
    let mut b = full(b"esds", 0, 0);
    b.bytes(&aac_esds(&[0x12, 0x10]));
    add(
        "esds",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "object_type_indication"), &U64(0x40));
            assert_eq!(field(d, "audio_object_type"), &U64(2));
            assert_eq!(field(d, "sampling_frequency"), &U64(44_100));
            assert_eq!(field(d, "channel_configuration"), &U64(2));
        }),
    );
    let mut b = plain(b"dac3");
    // fscod 1, bsid 8, bsmod 0, acmod 7, lfeon 1, bit_rate_code 14.
    b.bytes(&[0x50, 0x3D, 0xC0]);
    add(
        "dac3",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "fscod"), &U64(1));
            assert_eq!(field(d, "bsid"), &U64(8));
            assert_eq!(field(d, "acmod"), &U64(7));
            assert_eq!(field(d, "lfeon"), &Bool(true));
            assert_eq!(field(d, "bit_rate_code"), &U64(14));
        }),
    );
    let mut b = plain(b"dOps");
    b.u8(0).u8(2).u16(312).u32(48_000).i16(0).u8(0);
    add(
        "dOps",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "output_channel_count"), &U64(2));
            assert_eq!(field(d, "pre_skip"), &U64(312));
            assert_eq!(field(d, "input_sample_rate"), &U64(48_000));
        }),
    );
    let mut b = plain(b"avc1");
    b.zeros(6)
        .u16(1)
        .zeros(16)
        .u16(1920)
        .u16(1080)
        .u32(0x48_0000)
        .u32(0x48_0000);
    b.u32(0)
        .u16(1)
        .u8(4)
        .bytes(b"x264")
        .zeros(27)
        .u16(0x18)
        .i16(-1);
    add(
        "avc1 (entrée visuelle)",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "data_reference_index"), &U64(1));
            assert_eq!(field(d, "width"), &U64(1920));
            assert_eq!(field(d, "height"), &U64(1080));
            assert_eq!(field(d, "frame_count"), &U64(1));
            assert_eq!(field(d, "compressor_name"), &text("x264"));
            assert_eq!(field(d, "depth"), &U64(24));
        }),
    );
    let mut b = plain(b"mp4a");
    b.zeros(6)
        .u16(1)
        .u16(0)
        .zeros(6)
        .u16(2)
        .u16(16)
        .u32(0)
        .u32(48_000 << 16);
    add(
        "mp4a (entrée audio)",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "channel_count"), &U64(2));
            assert_eq!(field(d, "sample_size"), &U64(16));
            assert_eq!(field(d, "sample_rate"), &U64(48_000));
        }),
    );
    let mut b = full(b"mehd", 1, 0);
    b.u64(1 << 33);
    add(
        "mehd",
        b,
        Box::new(|d| assert_eq!(field(d, "fragment_duration"), &U64(1 << 33))),
    );
    let mut b = full(b"trex", 0, 0);
    b.u32(1).u32(1).u32(1024).u32(0).u32(0x0101_0000);
    add(
        "trex",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "track_id"), &U64(1));
            assert_eq!(field(d, "default_sample_duration"), &U64(1024));
            assert_eq!(field(d, "default_sample_flags"), &U64(0x0101_0000));
        }),
    );
    let mut b = full(b"mfhd", 0, 0);
    b.u32(3);
    add(
        "mfhd",
        b,
        Box::new(|d| assert_eq!(field(d, "sequence_number"), &U64(3))),
    );
    let mut b = full(b"tfhd", 0, 0x02_0038);
    b.u32(1).u32(1024).u32(500).u32(0x0101_0000);
    add(
        "tfhd",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "track_id"), &U64(1));
            assert_eq!(field(d, "default_sample_duration"), &U64(1024));
            assert_eq!(field(d, "default_sample_size"), &U64(500));
            assert!(d.fields.iter().all(|f| f.name != "base_data_offset"));
        }),
    );
    let mut b = full(b"tfdt", 1, 0);
    b.u64(1 << 40);
    add(
        "tfdt",
        b,
        Box::new(|d| assert_eq!(field(d, "base_media_decode_time"), &U64(1 << 40))),
    );
    let mut b = full(b"trun", 1, 0x0905);
    b.u32(2).i32(100).u32(0x0200_0000);
    b.u32(10).i32(-3).u32(11).i32(4);
    add(
        "trun",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "sample_count"), &U64(2));
            assert_eq!(field(d, "data_offset"), &I64(100));
            assert_eq!(field(d, "first_sample_flags"), &U64(0x0200_0000));
            let t = d.table.as_ref().unwrap();
            assert_eq!(
                t.columns,
                ["sample_duration", "sample_composition_time_offset"]
            );
            assert_eq!(
                column(d, "sample_composition_time_offset"),
                [I64(-3), I64(4)]
            );
        }),
    );
    let mut b = full(b"sidx", 0, 0);
    b.u32(1).u32(90_000).u32(0).u32(0).u16(0).u16(1);
    b.u32(1000).u32(3000).u32((1 << 31) | (1 << 28));
    add(
        "sidx",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "timescale"), &U64(90_000));
            assert_eq!(field(d, "reference_count"), &U64(1));
            assert_eq!(column(d, "referenced_size"), [U64(1000)]);
            assert_eq!(column(d, "subsegment_duration"), [U64(3000)]);
            assert_eq!(column(d, "starts_with_sap"), [Bool(true)]);
            assert_eq!(column(d, "sap_type"), [U64(1)]);
        }),
    );
    let mut b = full(b"pssh", 1, 0);
    b.bytes(&WIDEVINE).u32(1).bytes(&KID).u32(2).bytes(&[1, 2]);
    add(
        "pssh",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "system_id"), &Uuid(WIDEVINE));
            assert_eq!(field(d, "kid_count"), &U64(1));
            assert_eq!(column(d, "kid"), [Uuid(KID)]);
            assert_eq!(field(d, "data_size"), &U64(2));
            assert_eq!(bytes_len(field(d, "data")), 2);
        }),
    );
    let mut b = full(b"tenc", 1, 0);
    b.u8(0).u8(0x19).u8(1).u8(8).bytes(&KID);
    add(
        "tenc",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "default_crypt_byte_block"), &U64(1));
            assert_eq!(field(d, "default_skip_byte_block"), &U64(9));
            assert_eq!(field(d, "default_is_protected"), &U64(1));
            assert_eq!(field(d, "default_per_sample_iv_size"), &U64(8));
            assert_eq!(field(d, "default_kid"), &Uuid(KID));
        }),
    );
    let mut b = full(b"schm", 0, 0);
    b.fourcc(*b"cenc").u32(0x1_0000);
    add(
        "schm",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "scheme_type"), &K(*b"cenc"));
            assert_eq!(field(d, "scheme_version"), &U64(0x1_0000));
        }),
    );
    let mut b = plain(b"frma");
    b.fourcc(*b"avc1");
    add(
        "frma",
        b,
        Box::new(|d| assert_eq!(field(d, "data_format"), &K(*b"avc1"))),
    );
    for kind in [b"moov", b"trak", b"moof", b"traf", b"sinf", b"schi"] {
        add(
            "conteneur",
            plain(kind),
            Box::new(|d| assert!(d.fields.is_empty())),
        );
    }

    // ── UUID connus ──
    let mut b = uuid_box(PIFF_SENC, 0, 0);
    b.u32(1).bytes(&[5; 8]);
    add(
        "senc PIFF",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "iv_size"), &U64(8));
            assert_eq!(bytes_len(&column(d, "iv")[0]), 8);
        }),
    );
    let mut b = uuid_box(PIFF_TENC, 0, 0);
    b.u24_(1).u8(8).bytes(&KID);
    add(
        "tenc PIFF",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "default_algorithm_id"), &U64(1));
            assert_eq!(field(d, "default_iv_size"), &U64(8));
            assert_eq!(field(d, "default_kid"), &Uuid(KID));
        }),
    );
    let mut b = uuid_box(PIFF_PSSH, 0, 0);
    b.bytes(&WIDEVINE).u32(1).u8(9);
    add(
        "pssh PIFF",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "system_id"), &Uuid(WIDEVINE));
            assert_eq!(field(d, "data_size"), &U64(1));
        }),
    );
    let mut b = uuid_box(TFXD, 1, 0);
    b.u64(1_000_000).u64(20_000_000);
    add(
        "tfxd",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "fragment_absolute_time"), &U64(1_000_000));
            assert_eq!(field(d, "fragment_duration"), &U64(20_000_000));
        }),
    );
    let mut b = uuid_box(TFRF, 0, 0);
    b.u8(2).u32(10).u32(1).u32(11).u32(1);
    add(
        "tfrf",
        b,
        Box::new(|d| {
            assert_eq!(field(d, "fragment_count"), &U64(2));
            assert_eq!(column(d, "fragment_absolute_time"), [U64(10), U64(11)]);
        }),
    );
    v
}

/// `u24` absent de `BoxBuf` : trois octets gros-boutistes.
trait U24 {
    fn u24_(&mut self, v: u32) -> &mut Self;
}

impl U24 for BoxBuf {
    fn u24_(&mut self, v: u32) -> &mut Self {
        self.bytes(&v.to_be_bytes()[1..])
    }
}

#[test]
#[covers("MP4.PARSE.05")]
fn decodes_listed_boxes() {
    for (name, bytes, check) in cases() {
        let d = decode_page(&bytes, 0..u64::from(MAX_TABLE_PAGE))
            .unwrap_or_else(|e| panic!("{name} : {e}"))
            .unwrap_or_else(|| panic!("{name} : non décodée"));
        assert!(!d.cut, "{name} : coupée");
        check(&d);
    }
}

/// Chaque boîte de la liste coupée à chaque longueur : jamais de panique, jamais d'erreur autre
/// qu'une structure invalide.
#[test]
fn truncated_listed_boxes_never_fail_hard() {
    for (name, bytes, _) in cases() {
        for n in 8..bytes.len() {
            let cut = &bytes[..n];
            // En-tête `uuid` incomplet : pas de boîte.
            let Some(h) = read_header(&cut, 0, n as u64).unwrap() else {
                continue;
            };
            match decode_fields(
                &h,
                &cut,
                &DecodeContext::default(),
                0..10,
                &Limits::default(),
            ) {
                Ok(_) | Err(ReadError::Invalid) => {}
                Err(e) => panic!("{name} coupée à {n} : {e}"),
            }
        }
    }
}

#[test]
fn sgpd_roll_and_sbgp_paged() {
    let mut b = full(b"sgpd", 1, 0);
    b.fourcc(*b"roll").u32(2).u32(10_000);
    for i in 0..10_000 {
        b.i16(i as i16 - 5_000);
    }
    let bytes = b.finish();
    let src = Counting::new(&bytes);
    let h = read_header(&src, 0, bytes.len() as u64).unwrap().unwrap();
    let d = decode_fields(
        &h,
        &src,
        &DecodeContext::default(),
        200..400,
        &Limits::default(),
    )
    .unwrap()
    .unwrap();
    let t = d.table.as_ref().unwrap();
    assert_eq!(t.total, 10_000);
    assert_eq!(t.rows.len(), 200);
    assert_eq!(t.rows[0], [I64(200 - 5_000)]);
    assert_eq!(t.rows[199], [I64(399 - 5_000)]);
    // Seuls l'en-tête et la page ont été lus (par blocs), pas les 20 Ko de la boîte.
    assert!(src.read() < 9_000, "{} octets lus", src.read());

    let mut b = full(b"sbgp", 0, 0);
    b.fourcc(*b"roll").u32(10_000);
    for i in 0..10_000u32 {
        b.u32(i).u32(i % 3);
    }
    let bytes = b.finish();
    let src = Counting::new(&bytes);
    let h = read_header(&src, 0, bytes.len() as u64).unwrap().unwrap();
    let d = decode_fields(
        &h,
        &src,
        &DecodeContext::default(),
        5_000..5_200,
        &Limits::default(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(d.table.as_ref().unwrap().total, 10_000);
    assert_eq!(column(&d, "sample_count").first(), Some(&U64(5_000)));
    assert_eq!(column(&d, "sample_count").last(), Some(&U64(5_199)));
    assert!(src.read() < 9_000, "{} octets lus sur 80 Ko", src.read());

    // Page plus grande que MAX_TABLE_PAGE : bornée ; page hors table : vide.
    let d = decode_fields(
        &h,
        &src,
        &DecodeContext::default(),
        0..u64::MAX,
        &Limits::default(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(d.table.unwrap().rows.len(), MAX_TABLE_PAGE as usize);
    let d = decode_fields(
        &h,
        &src,
        &DecodeContext::default(),
        20_000..20_010,
        &Limits::default(),
    )
    .unwrap()
    .unwrap();
    assert!(d.table.unwrap().rows.is_empty());
}

/// Table à entrées de taille variable (`senc` à sous-échantillons) : la page demandée est
/// atteinte en parcourant les entrées, sans les garder.
#[test]
fn variable_entries_paged() {
    let mut b = full(b"senc", 0, 2);
    b.u32(5_000);
    for i in 0..5_000u32 {
        let n = (i % 3) as u16 + 1;
        b.bytes(&[1; 8]).u16(n);
        for _ in 0..n {
            b.u16(i as u16).u32(9);
        }
    }
    let bytes = b.finish();
    let d = decode_page(&bytes, 4_000..4_002).unwrap().unwrap();
    assert_eq!(field(&d, "iv_size"), &U64(8));
    assert_eq!(column(&d, "subsample_count"), [U64(2), U64(3)]);
    assert_eq!(
        column(&d, "subsamples"),
        [text("4000:9 4000:9"), text("4001:9 4001:9 4001:9")]
    );
}

#[test]
#[covers("MP4.PARSE.05")]
fn recognised_not_decoded_shows_bytes() {
    let mut b = plain(b"pdin");
    b.u32(1).u32(2);
    let bytes = b.finish();
    assert!(ma_bmff::box_info(*b"pdin", None).is_some());
    assert_eq!(decode_page(&bytes, 0..10).unwrap(), None);
    let h = read_header(&bytes.as_slice(), 0, bytes.len() as u64)
        .unwrap()
        .unwrap();
    assert_eq!(hex_page(&h, &bytes.as_slice(), 0, 64).unwrap(), bytes);
    // `mdat`, `free` : octets seulement.
    for kind in [b"mdat", b"free", b"skip"] {
        let mut b = plain(kind);
        b.zeros(4);
        assert_eq!(decode_page(&b.finish(), 0..10).unwrap(), None);
    }
}

#[test]
#[covers("MP4.PARSE.05")]
fn unknown_box_bytes_paged() {
    let mut b = plain(b"zzzz");
    for i in 0..10_000u32 {
        b.u8(i as u8);
    }
    let bytes = b.finish();
    assert_eq!(decode_page(&bytes, 0..10).unwrap(), None);
    let src = bytes.as_slice();
    let h = read_header(&src, 0, bytes.len() as u64).unwrap().unwrap();
    let p0 = hex_page(&h, &src, 0, HEX_PAGE).unwrap();
    assert_eq!(p0.len(), HEX_PAGE as usize);
    assert_eq!(p0, bytes[..4096]);
    let p2 = hex_page(&h, &src, 8192, HEX_PAGE).unwrap();
    assert_eq!(p2, bytes[8192..]);
    assert!(hex_page(&h, &src, 20_000, 16).unwrap().is_empty());
    assert_eq!(hex_page(&h, &src, 0, HEX_PAGE + 1), Err(ReadError::Invalid));
    // Boîte qui dépasse la source : la page s'arrête à la fin de la source.
    let cut = &bytes[..100];
    assert_eq!(hex_page(&h, &cut, 64, 64).unwrap(), bytes[64..100]);
}

#[test]
fn hostile_field_counts_bounded() {
    // En-tête, version et drapeaux, champs avant le compte, compte de 2^32 − 1, 4 octets.
    let prefix: &[(&[u8; 4], u32, &[u8])] = &[
        (b"stsz", 0, &[0, 0, 0, 0]),
        (b"saiz", 0, &[0]),
        (b"sbgp", 0, b"roll"),
        (b"tfra", 0, &[0, 0, 0, 1, 0, 0, 0, 0]),
        (b"trun", 0x100, &[]),
        (b"stts", 0, &[]),
        (b"ctts", 0, &[]),
        (b"stsc", 0, &[]),
        (b"stco", 0, &[]),
        (b"co64", 0, &[]),
        (b"stss", 0, &[]),
        (b"saio", 0, &[]),
        (b"subs", 0, &[]),
        (b"ssix", 0, &[]),
        (b"keys", 0, &[]),
        (b"elst", 0, &[]),
    ];
    for &(kind, flags, pre) in prefix {
        let mut b = full(kind, 0, flags);
        b.bytes(pre).u32(u32::MAX).u32(1);
        let bytes = b.finish();
        assert!(bytes.len() <= 28, "{}", bytes.len());
        assert_eq!(
            decode_page(&bytes, 0..u64::from(MAX_TABLE_PAGE)),
            Err(ReadError::Invalid),
            "{}",
            String::from_utf8_lossy(kind)
        );
    }
    let mut b = full(b"sgpd", 1, 0);
    b.fourcc(*b"roll").u32(2).u32(u32::MAX).i16(1);
    assert_eq!(decode_page(&b.finish(), 0..10), Err(ReadError::Invalid));
    // Compte cohérent avec la taille annoncée mais source coupée : lignes présentes seulement,
    // vue marquée coupée.
    let mut b = full(b"stco", 0, 0);
    b.u32(4).u32(1).u32(2).u32(3).u32(4);
    let bytes = b.finish();
    let d = decode_page(&bytes[..bytes.len() - 6], 0..10)
        .unwrap()
        .unwrap();
    assert_eq!(d.table.as_ref().unwrap().total, 4);
    assert_eq!(column(&d, "chunk_offset"), [U64(1), U64(2)]);
    assert!(d.cut);
}

/// Texte borné à 1 024 octets, données à 64.
#[test]
fn text_and_bytes_bounded() {
    let mut b = full(b"kind", 0, 0);
    b.bytes(&[b'a'; 5_000]).u8(0).bytes(b"v\0");
    let d = decode(&b.finish());
    match field(&d, "scheme_uri") {
        Text(s) => assert_eq!(s.len(), 1_024),
        other => panic!("{other:?}"),
    }
    assert_eq!(field(&d, "value"), &text("v"));
    let mut b = full(b"emsg", 1, 0);
    b.u32(1).u64(0).u32(0).u32(0).bytes(b"\0\0").zeros(1_000);
    let d = decode(&b.finish());
    match field(&d, "message_data") {
        FieldValue::Bytes { len, head } => assert_eq!((*len, head.len()), (1_000, 64)),
        other => panic!("{other:?}"),
    }
}

/// Source qui compte les octets lus.
struct Counting<'a> {
    bytes: &'a [u8],
    read: std::cell::Cell<u64>,
}

impl<'a> Counting<'a> {
    fn new(bytes: &'a [u8]) -> Counting<'a> {
        Counting {
            bytes,
            read: std::cell::Cell::new(0),
        }
    }

    fn read(&self) -> u64 {
        self.read.get()
    }
}

impl ByteSource for Counting<'_> {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), ReadError> {
        self.read.set(self.read.get() + buf.len() as u64);
        self.bytes.read_at(offset, buf)
    }
}

fn decode_in(bytes: &[u8], ctx: &DecodeContext) -> Result<Option<Decoded>, ReadError> {
    let h = read_header(&bytes, 0, bytes.len() as u64).unwrap().unwrap();
    decode_fields(
        &h,
        &bytes,
        ctx,
        0..u64::from(MAX_TABLE_PAGE),
        &Limits::default(),
    )
}

fn in_parent(parent: &[u8; 4]) -> DecodeContext {
    DecodeContext {
        parent: Some(*parent),
        iv_size: None,
    }
}

fn has(d: &Decoded, name: &str) -> bool {
    d.fields.iter().any(|f| f.name == name)
}

/// `senc` dont les IV ont des tailles mêlées (`seig` : 0 pour les non protégés, 8 et 16) :
/// indécidable sans contexte, champs d'en-tête gardés, jamais `Invalid`.
#[test]
fn senc_mixed_iv_sizes_undecidable() {
    let mut b = full(b"senc", 0, 2);
    b.u32(3);
    b.bytes(&[1; 8]).u16(1).u16(5).u32(100);
    b.u16(1).u16(5).u32(100);
    b.bytes(&[2; 16]).u16(1).u16(5).u32(100);
    let d = decode_in(&b.finish(), &DecodeContext::default())
        .unwrap()
        .unwrap();
    assert_eq!(field(&d, "sample_count"), &U64(3));
    assert_eq!(field(&d, "iv_size_undecidable"), &Bool(true));
    assert!(d.table.is_none() && !has(&d, "iv_size"));
    // Sans sous-échantillons non plus : 8 + 0 octets pour deux échantillons.
    let mut b = full(b"senc", 0, 0);
    b.u32(2).bytes(&[1; 8]);
    let d = decode_in(&b.finish(), &DecodeContext::default())
        .unwrap()
        .unwrap();
    assert_eq!(field(&d, "iv_size_undecidable"), &Bool(true));
    // Compte sans aucune donnée : IV de 0, pas de table (M5).
    let mut b = full(b"senc", 0, 0);
    b.u32(u32::MAX);
    let d = decode_in(&b.finish(), &DecodeContext::default())
        .unwrap()
        .unwrap();
    assert_eq!(field(&d, "iv_size"), &U64(0));
    assert!(d.table.is_none());
}

/// Taille d'IV donnée par l'appelant (`tenc`) : utilisée, non déduite ; source coupée : jamais
/// une taille fausse.
#[test]
fn senc_iv_size_given_or_cut() {
    let mut b = full(b"senc", 0, 2);
    b.u32(3);
    for i in 0..3u16 {
        b.bytes(&[9; 16]).u16(1).u16(i).u32(50);
    }
    let bytes = b.finish();
    let ctx = DecodeContext {
        parent: Some(*b"traf"),
        iv_size: Some(16),
    };
    let d = decode_in(&bytes, &ctx).unwrap().unwrap();
    assert_eq!(field(&d, "iv_size"), &U64(16));
    assert_eq!(field(&d, "iv_size_inferred"), &Bool(false));
    assert_eq!(
        column(&d, "subsamples"),
        [text("0:50"), text("1:50"), text("2:50")]
    );
    // Sans contexte, la seule taille qui couvre la boîte est déduite.
    let d = decode_in(&bytes, &DecodeContext::default())
        .unwrap()
        .unwrap();
    assert_eq!(field(&d, "iv_size"), &U64(16));
    assert_eq!(field(&d, "iv_size_inferred"), &Bool(true));
    // Source coupée dans la dernière entrée : 16 ou indécidable, jamais 8.
    let cut = &bytes[..bytes.len() - 10];
    let d = decode_in(cut, &DecodeContext::default()).unwrap().unwrap();
    assert!(d.cut || has(&d, "iv_size_undecidable"));
    if has(&d, "iv_size") {
        assert_eq!(field(&d, "iv_size"), &U64(16));
    }
    // Avec la taille donnée, les entrées présentes sont lues.
    let d = decode_in(cut, &ctx).unwrap().unwrap();
    assert!(d.cut);
    assert_eq!(column(&d, "subsamples"), [text("0:50"), text("1:50")]);
}

/// MOV de caméra : `stsd › tmcd` est une entrée d'échantillon de code temporel, `tref › tmcd`
/// une référence de piste ; le parent lu dans l'arbre décide.
#[test]
#[covers("MP4.PARSE.05")]
fn tmcd_decided_by_parent() {
    let mut entry = plain(b"tmcd");
    entry
        .zeros(6)
        .u16(1)
        .u32(0)
        .u32(1)
        .u32(30_000)
        .u32(1001)
        .u8(30)
        .u8(0);
    let mut stsd = full(b"stsd", 0, 0);
    stsd.u32(1).child(entry);
    let mut stbl = plain(b"stbl");
    stbl.child(stsd);
    let mut minf = plain(b"minf");
    minf.child(stbl);
    let mut mdia = plain(b"mdia");
    mdia.child(minf);
    let mut refs = plain(b"tref");
    refs.child({
        let mut t = plain(b"tmcd");
        t.u32(2);
        t
    });
    let mut trak = plain(b"trak");
    trak.child(refs).child(mdia);
    let mut moov = plain(b"moov");
    moov.child(trak);
    let mut bytes = plain(b"ftyp");
    bytes.fourcc(*b"qt  ").u32(0);
    let mut file = bytes.finish();
    file.extend(moov.finish());
    let tree: BoxTree = read_tree(
        &file,
        0..file.len() as u64,
        &Limits::default(),
        &std::sync::atomic::AtomicBool::new(false),
    )
    .unwrap();
    let detail = |path: &[[u8; 4]]| {
        let n = tree.find(path)[0];
        let node = &tree.nodes[n as usize];
        let parent = node.parent.map(|p| tree.nodes[p as usize].header.kind);
        let ctx = DecodeContext {
            parent,
            iv_size: None,
        };
        decode_fields(&node.header, &file, &ctx, 0..10, &Limits::default())
            .unwrap()
            .unwrap()
    };
    let e = detail(&[
        *b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"stsd", *b"tmcd",
    ]);
    assert_eq!(field(&e, "data_reference_index"), &U64(1));
    assert_eq!(field(&e, "timescale"), &U64(30_000));
    assert_eq!(field(&e, "frame_duration"), &U64(1001));
    assert_eq!(field(&e, "number_of_frames"), &U64(30));
    assert!(e.table.is_none());
    let r = detail(&[*b"moov", *b"trak", *b"tref", *b"tmcd"]);
    assert_eq!(column(&r, "track_id"), [U64(2)]);
    // Sans parent, `tmcd` n'est pas pris pour une référence.
    let mut t = plain(b"tmcd");
    t.u32(2);
    assert_eq!(
        decode_in(&t.finish(), &DecodeContext::default()).unwrap(),
        None
    );
    // `thmb` de `udta` (vignette) : octets, pas des numéros de piste.
    let mut t = plain(b"thmb");
    t.bytes(&[0xFF, 0xD8, 0xFF, 0xE0]);
    assert_eq!(decode_in(&t.finish(), &in_parent(b"udta")).unwrap(), None);
}

/// Parent connu : `©xxx` de `udta` (même si le texte commence par « data »), élément de
/// `ilst`, `name` de `----`, filles de `dref` et de `wave`.
#[test]
fn parent_decides_ambiguous_types() {
    let mut b = BoxBuf::new([0xA9, b'c', b'm', b't']);
    b.u16(8).u16(0).bytes(b"data1234");
    let bytes = b.finish();
    for ctx in [in_parent(b"udta"), DecodeContext::default()] {
        let d = decode_in(&bytes, &ctx).unwrap().unwrap();
        assert_eq!(column(&d, "text"), [text("data1234")]);
    }
    let d = decode_in(&bytes, &in_parent(b"ilst")).unwrap().unwrap();
    assert!(d.fields.is_empty() && d.table.is_none());
    let mut b = full(b"name", 0, 0);
    b.bytes(b"iTunSMPB");
    let d = decode_in(&b.finish(), &in_parent(b"----"))
        .unwrap()
        .unwrap();
    assert_eq!(field(&d, "name"), &text("iTunSMPB"));
    let mut b = full(b"alis", 0, 1);
    b.u8(1);
    let d = decode_in(&b.finish(), &in_parent(b"dref"))
        .unwrap()
        .unwrap();
    assert_eq!(d.flags, Some(1));
    // `mp4a` de 12 octets dans `wave` : pas une entrée d'échantillon.
    let mut b = plain(b"mp4a");
    b.u32(0);
    assert_eq!(decode_in(&b.finish(), &in_parent(b"wave")).unwrap(), None);
}

/// `hdlr` ISO : chaîne terminée par 0 même si son 1er octet vaut sa longueur moins un.
#[test]
fn iso_hdlr_name_is_c_string() {
    let name = format!("!{}", "1234567890".repeat(4));
    let name = &name[..34];
    let mut b = full(b"hdlr", 0, 0);
    b.u32(0)
        .fourcc(*b"vide")
        .zeros(12)
        .bytes(name.as_bytes())
        .u8(0);
    let d = decode(&b.finish());
    assert_eq!(field(&d, "name"), &text(name));
}

/// Page coupée par la source : ce qui est lu reste (`ftyp`, `elst`), la vue est coupée.
#[test]
fn cut_page_keeps_header_fields() {
    let mut b = plain(b"ftyp");
    b.fourcc(*b"isom").u32(1).fourcc(*b"iso2").fourcc(*b"avc1");
    let bytes = b.finish();
    let d = decode_page(&bytes[..bytes.len() - 2], 0..10)
        .unwrap()
        .unwrap();
    assert_eq!(field(&d, "major_brand"), &K(*b"isom"));
    assert_eq!(column(&d, "brand"), [K(*b"iso2")]);
    assert!(d.cut);
    let mut b = full(b"elst", 0, 0);
    b.u32(2)
        .u32(10)
        .i32(0)
        .i32(0x1_0000)
        .u32(20)
        .i32(5)
        .i32(0x1_0000);
    let bytes = b.finish();
    let d = decode_page(&bytes[..bytes.len() - 4], 0..10)
        .unwrap()
        .unwrap();
    assert_eq!(field(&d, "entry_count"), &U64(2));
    assert_eq!(column(&d, "segment_duration"), [U64(10)]);
    assert!(d.cut);
}

/// Chaque clé rendue par les cas est dans `FIELD_KEYS`, et chaque clé de `FIELD_KEYS` a son
/// libellé en français et en anglais (`locales/*/ui.ftl`).
#[test]
fn field_keys_have_labels() {
    for (name, bytes, _) in cases() {
        let d = decode_page(&bytes, 0..10).unwrap().unwrap();
        let cols = d.table.iter().flat_map(|t| t.columns.iter().copied());
        for k in d.fields.iter().map(|f| f.name).chain(cols) {
            assert!(FIELD_KEYS.contains(&k), "{name} : {k}");
        }
    }
    let mut sorted = FIELD_KEYS.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted, FIELD_KEYS, "FIELD_KEYS triée, sans doublon");
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    for lang in ["fr", "en"] {
        let ftl = std::fs::read_to_string(root.join(lang).join("ui.ftl")).unwrap();
        let keys: std::collections::HashSet<&str> = ftl
            .lines()
            .filter_map(|l| l.split_once(" = ").map(|(k, _)| k.trim()))
            .collect();
        for k in FIELD_KEYS {
            let label = field_label_key(k);
            assert!(keys.contains(label.as_str()), "{lang} : {label} absente");
        }
    }
}
