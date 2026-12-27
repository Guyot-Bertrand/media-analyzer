//! Piste d'un message MP4 (F3 de M8b) : la piste déclarée d'un message (`Message::track`, posée
//! par le lecteur) est copiée dans la colonne `messages.track` et entre dans la clé de
//! `message_counts` et de la sourdine ; les compteurs par piste se lisent par cette colonne. Le
//! paramètre `track` seul (piste inconnue du film, forgée dans un fragment) n'y entre pas, et
//! les messages de piste d'un même identifiant ont un plafond commun.

use std::sync::Arc;

use ma_core::{Family, Message, MessageSink, MsgDef, Param, Severity};
use ma_store::{MessageFilter, SCHEMA_VERSION, Store, StoreOptions, TrackCounts, Workspace};
use ma_trace::covers;

const SAMPLE: MsgDef = MsgDef {
    id: "mp4-sample-out-of-file",
    params: &["track", "sample"],
};
const LIMIT: MsgDef = MsgDef {
    id: "mp4-sample-limit",
    params: &["track", "limit", "announced"],
};
const BOX: MsgDef = MsgDef {
    id: "mp4-box-duplicate",
    params: &["kind"],
};

fn store() -> (Arc<Workspace>, Arc<Store>) {
    let w = Arc::new(Workspace::temporary().unwrap());
    let s = w
        .create_store(StoreOptions {
            mute_after: Some(2),
            ..StoreOptions::default()
        })
        .unwrap();
    (w, s)
}

fn on_track(def: &MsgDef, severity: Severity, track: u32) -> Message {
    Message::new(def, severity, Family::Mp4, "Samples")
        .param("track", Param::UInt(u64::from(track)))
        .on_track(track)
}

#[test]
#[covers("MP4.CHECK.01")]
fn message_track_column_counts() {
    assert_eq!(SCHEMA_VERSION, "25");
    let (_w, s) = store();
    let mut sink = s.message_sink();
    // Piste 1 : 3 erreurs (sourdine à 2 : 2 enregistrées), 1 avertissement ; piste 70 000 :
    // 1 erreur ; sans piste : 1 erreur ; paramètre `track` sans piste déclarée : ignoré.
    for _ in 0..3 {
        sink.push(on_track(&SAMPLE, Severity::Error, 1));
    }
    sink.push(on_track(&LIMIT, Severity::Warning, 1));
    sink.push(on_track(&SAMPLE, Severity::Error, 70_000));
    sink.push(
        Message::new(&BOX, Severity::Error, Family::Mp4, "Structure")
            .param("kind", Param::Text("mvhd".into())),
    );
    sink.push(
        Message::new(&SAMPLE, Severity::Error, Family::File, "mp4")
            .param("track", Param::UInt(5))
            .param("sample", Param::UInt(1)),
    );
    sink.flush().unwrap();
    let counts = s
        .message_counts_by_track(&MessageFilter::default())
        .unwrap();
    assert_eq!(
        counts,
        vec![
            TrackCounts {
                track: 1,
                errors: 2,
                warnings: 1,
            },
            TrackCounts {
                track: 70_000,
                errors: 1,
                warnings: 0,
            },
        ]
    );
    // Filtre de famille : les mêmes compteurs ; filtre de gravité : les erreurs seules.
    let mp4 = MessageFilter {
        families: vec![Family::Mp4],
        ..MessageFilter::default()
    };
    assert_eq!(s.message_counts_by_track(&mp4).unwrap(), counts);
    let errors = MessageFilter {
        severities: vec![Severity::Error],
        ..MessageFilter::default()
    };
    let e = s.message_counts_by_track(&errors).unwrap();
    assert_eq!(e[0].warnings, 0);
    assert_eq!(e[0].errors, 2);
    // Les messages relus gardent leur famille.
    let page = s.messages(&mp4, ma_store::PageFrom::Start, 100).unwrap();
    assert_eq!(page.len(), 5);
    assert!(page.iter().all(|m| m.family == Family::Mp4));
}

/// Revue T11 (sécurité) : des `track_ID` forgés (paramètre `track` sans piste déclarée) restent
/// sous la clé « aucune piste » ; des pistes déclarées en nombre ont un plafond commun par
/// identifiant (`TRACK_MUTE_FACTOR` × `mute_after` = 16 × 2).
#[test]
fn track_mute_cannot_be_bypassed() {
    let (_w, s) = store();
    let mut sink = s.message_sink();
    for t in 0..100u32 {
        sink.push(
            Message::new(&SAMPLE, Severity::Error, Family::Mp4, "Samples")
                .param("track", Param::UInt(u64::from(t))),
        );
    }
    for t in 0..100u32 {
        sink.push(on_track(&LIMIT, Severity::Warning, t));
    }
    sink.flush().unwrap();
    let all = MessageFilter::default();
    let page = s.messages(&all, ma_store::PageFrom::Start, 500).unwrap();
    let forged = page.iter().filter(|m| m.id == SAMPLE.id).count();
    let tracked = page.iter().filter(|m| m.id == LIMIT.id).count();
    assert_eq!((forged, tracked), (2, 32));
    let counts = s.message_counts_by_track(&all).unwrap();
    assert_eq!(counts.len(), 32);
    assert!(counts.iter().all(|c| c.errors == 0 && c.warnings == 1));
}
