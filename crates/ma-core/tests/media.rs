//! Contrat par défaut d'une source d'AU.

use ma_core::{AuSource, Codec, FrameEntry, PtsOrder};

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
    fn read_au(&self, _: u32, _: &mut Vec<u8>) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn sources_are_in_presentation_order_by_default() {
    assert_eq!(Empty.pts_order(), PtsOrder::Presentation);
    assert_eq!(PtsOrder::default(), PtsOrder::Presentation);
    assert!(Empty.is_empty());
}
