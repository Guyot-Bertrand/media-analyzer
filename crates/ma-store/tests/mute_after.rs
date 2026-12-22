//! Sourdine du rapport changée en cours de session (RPT.MUTE.02).

use std::sync::Arc;

use ma_core::{Family, Message, MessageSink, MsgDef, Severity};
use ma_store::{MessageFilter, Store, StoreOptions, Workspace};

const CC_GAP: MsgDef = MsgDef {
    id: "ts-cc-gap",
    params: &[],
};

fn write_five(s: &Arc<Store>) {
    let mut sink = s.message_sink();
    for i in 0..5 {
        sink.push(
            Message::new(&CC_GAP, Severity::Warning, Family::Transport, "continuity")
                .pid(0x100)
                .at(i * 188),
        );
    }
    sink.flush().unwrap();
}

fn counts(s: &Arc<Store>) -> (u64, u64) {
    let c = s.message_counts(&MessageFilter::default()).unwrap();
    (c.errors + c.warnings + c.infos, c.muted)
}

#[test]
#[ma_trace::covers("RPT.MUTE.02")]
fn mute_after_change_applies_to_next_message() {
    let w = Arc::new(Workspace::temporary().unwrap());
    let s = w
        .create_store(StoreOptions {
            mute_after: Some(1000),
            ..StoreOptions::default()
        })
        .unwrap();
    write_five(&s);
    assert_eq!(counts(&s), (5, 0));
    s.set_mute_after(Some(2));
    assert_eq!(s.mute_after(), Some(2));
    write_five(&s);
    // Le seuil est déjà dépassé (5 retenus) : aucun des 5 suivants ne passe.
    assert_eq!(counts(&s), (5, 5));
    s.set_mute_after(None);
    assert_eq!(s.mute_after(), None);
    write_five(&s);
    assert_eq!(counts(&s), (10, 5));
}
