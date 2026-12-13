//! Contrat par défaut d'une source d'AU et erreurs de lecture.

use ma_core::{AuReadError, AuSource, Codec, FrameEntry, PtsOrder};

struct Empty;

impl AuSource for Empty {
    fn codec(&self) -> Codec {
        Codec::H264
    }
    fn len(&self) -> u32 {
        0
    }
    fn entry(&self, _: u32) -> Option<FrameEntry> {
        None
    }
    fn decode_idx_of(&self, _: u32) -> Option<u32> {
        None
    }
    fn read_au(&self, _: u32, _: &mut Vec<u8>) -> Result<(), AuReadError> {
        Err(AuReadError::Other {
            kind: std::io::ErrorKind::InvalidInput,
            detail: "au-out-of-index".into(),
        })
    }
}

#[test]
fn sources_are_in_presentation_order_by_default() {
    assert_eq!(Empty.pts_order(), PtsOrder::Presentation);
    assert_eq!(PtsOrder::default(), PtsOrder::Presentation);
    assert!(Empty.is_empty());
}

#[test]
fn read_errors_are_typed_and_displayed() {
    let err = Empty.read_au(0, &mut Vec::new()).unwrap_err();
    assert!(
        matches!(&err, AuReadError::Other { kind, .. } if *kind == std::io::ErrorKind::InvalidInput)
    );
    let truncated = AuReadError::Truncated {
        expected_len: 10,
        actual_len: 4,
    };
    assert_eq!(
        truncated.to_string(),
        "fichier tronqué : 10 octets attendus, 4 présents"
    );
    assert!(AuReadError::Modified.to_string().contains("modifié"));
    assert_eq!(AuReadError::Discarded.to_string(), "base supprimée");
    assert!(err.to_string().contains("au-out-of-index"), "{err}");
    let boxed: Box<dyn std::error::Error> = Box::new(AuReadError::Discarded);
    assert!(boxed.source().is_none());
}
