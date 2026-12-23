//! Registre des boîtes (MP4RA figée et compléments) : nom, norme, famille ; UUID connus ; prise
//! en compte par l'arbre (boîte enregistrée lue, non opaque).

#![allow(clippy::assert_is_empty)]

use std::sync::atomic::AtomicBool;

use ma_bmff::{BoxState, Family, Limits, box_info, read_tree, registry_len};
use ma_testkit::bmff::BoxBuf;
use ma_trace::covers;

const PIFF_SENC: [u8; 16] = [
    0xa2, 0x39, 0x4f, 0x52, 0x5a, 0x9b, 0x4f, 0x14, 0xa2, 0x44, 0x6c, 0x42, 0x7c, 0x64, 0x8d, 0xf4,
];

#[test]
#[covers("MP4.PARSE.05")]
fn registry_names_known_boxes() {
    for (kind, spec) in [
        (*b"kind", "ISO"),
        (*b"elng", "ISO"),
        (*b"prft", "ISO"),
        (*b"sgpd", "ISO"),
        (*b"dvcC", "Dolby Vision"),
        (*b"av1C", "AV1-ISOBMFF"),
        (*b"vpcC", "VPxx"),
        (*b"emsg", "DASH"),
        (*b"emib", "Event Message"),
        (*b"senc", "CENC"),
    ] {
        let i = box_info(kind, None).unwrap_or_else(|| panic!("{kind:?}"));
        assert!(!i.name.is_empty());
        assert_eq!(i.spec, spec, "{}", String::from_utf8_lossy(&kind));
    }
    let piff = box_info(*b"uuid", Some(&PIFF_SENC)).unwrap();
    assert_eq!((piff.spec, piff.family), ("PIFF", Family::Uuid));
    let tfxd = [
        0x6d, 0x1d, 0x9b, 0x05, 0x42, 0xd5, 0x44, 0xe6, 0x80, 0xe2, 0x14, 0x1d, 0xaf, 0xf7, 0x57,
        0xb2,
    ];
    assert_eq!(
        box_info(*b"uuid", Some(&tfxd)).unwrap().spec,
        "Smooth Streaming"
    );
    assert_eq!(box_info(*b"uuid", Some(&[7; 16])), None);
    assert_eq!(box_info(*b"uuid", None).unwrap().spec, "ISO");
    assert_eq!(box_info(*b"zzzz", None), None);
    // Escapes « $20 » et familles.
    assert!(box_info(*b"url ", None).is_some(), "url$20");
    assert_eq!(
        box_info(*b"avc1", None).unwrap().family,
        Family::SampleEntry
    );
    assert_eq!(
        box_info(*b"hint", None).unwrap().family,
        Family::TrackReference
    );
    // Conteneurs : ceux que la lecture de l'arbre descend.
    assert!(box_info(*b"moov", None).unwrap().container);
    assert!(box_info(*b"avc1", None).unwrap().container);
    assert!(!box_info(*b"mvhd", None).unwrap().container);
    // Compléments courants (QuickTime, ilst) absents de la MP4RA.
    for k in [
        *b"alis", *b"rsrc", *b"gmhd", *b"wave", *b"ilst", *b"keys", *b"data",
    ] {
        assert!(
            box_info(k, None).is_some(),
            "{}",
            String::from_utf8_lossy(&k)
        );
    }
    assert!(registry_len() > 600);
}

#[test]
#[covers("MP4.PARSE.05")]
fn registered_boxes_are_not_opaque() {
    let mut bytes = BoxBuf::full(*b"prft", 1, 0).finish();
    bytes.extend(BoxBuf::new(*b"zzzz").finish());
    let mut u = BoxBuf::new(*b"uuid");
    u.bytes(&PIFF_SENC);
    bytes.extend(u.finish());
    let mut u = BoxBuf::new(*b"uuid");
    u.bytes(&[7; 16]);
    bytes.extend(u.finish());
    let t = read_tree(
        &bytes,
        0..bytes.len() as u64,
        &Limits::default(),
        &AtomicBool::new(false),
    )
    .unwrap();
    let states: Vec<_> = t
        .roots
        .iter()
        .map(|&r| t.nodes[r as usize].state.clone())
        .collect();
    assert_eq!(
        states,
        [
            BoxState::Ok,
            BoxState::Opaque,
            BoxState::Ok,
            BoxState::Opaque
        ]
    );
}
