//! Verdicts d'une piste vidéo par séquence, fait et règle, et règles non jugées : attribués au
//! message qu'ils citent, cumulés, indépendants de la sourdine, remplacés avec leur analyse.

use std::sync::Arc;

use ma_core::facts::FactId;
use ma_core::{Family, Message, MessageSink, MsgDef, Severity};
use ma_store::{
    MeasuredRow, MessageFilter, PageFrom, RunKind, Store, StoreOptions, UnjudgedRow, Verdict,
    VerdictRow, Workspace,
};

const LEVEL: MsgDef = MsgDef {
    id: "vid-test-level",
    params: &[],
};

fn store(mute_after: Option<u32>) -> (Arc<Workspace>, Arc<Store>) {
    let w = Arc::new(Workspace::temporary().unwrap());
    let s = w
        .create_store(StoreOptions {
            mute_after,
            ..StoreOptions::default()
        })
        .unwrap();
    (w, s)
}

fn begin(s: &Store) -> u32 {
    s.begin_run(RunKind::Syntax, String::new(), 1).unwrap()
}

fn message() -> Message {
    Message::new(&LEVEL, Severity::Error, Family::Video, "level").pid(0x100)
}

fn verdict(seq: u32, severity: Severity, count: u64) -> Verdict {
    Verdict {
        track: 0x100,
        seq,
        fact: Some(FactId::Level),
        rule: LEVEL.id,
        severity,
        count,
    }
}

fn row(
    seq: u32,
    severity: Severity,
    (count, messages): (u64, u64),
    first: Option<u64>,
) -> VerdictRow {
    VerdictRow {
        seq,
        fact: Some(FactId::Level),
        rule: LEVEL.id.to_owned(),
        severity,
        count,
        messages,
        first_message: first,
    }
}

/// Le verdict cite le 1er message de sa clé, compte toutes les occurrences et garde la pire
/// gravité ; les autres pistes ont les leurs.
#[ma_trace::covers("SHEET.VERDICT.01")]
#[test]
fn verdicts_add_up_and_cite_their_message() {
    let (_w, s) = store(None);
    let run = begin(&s);
    let mut sink = s.message_sink_in(run);
    // Un message sans verdict décale les `seq`.
    sink.push(message());
    sink.push_with(message(), verdict(1, Severity::Warning, 1));
    sink.push_with(message(), verdict(1, Severity::Error, 1));
    sink.flush().unwrap();
    // Compte complété plus tard, sans message.
    sink.verdict(verdict(1, Severity::Warning, 40));
    sink.verdict(Verdict {
        fact: None,
        ..verdict(0, Severity::Info, 2)
    });
    sink.verdict(Verdict {
        track: 7,
        ..verdict(0, Severity::Info, 1)
    });
    sink.flush().unwrap();
    let lone = VerdictRow {
        fact: None,
        ..row(0, Severity::Info, (2, 0), None)
    };
    let all = [lone, row(1, Severity::Error, (42, 2), Some(1))];
    assert_eq!(s.verdicts(run, 0x100).unwrap(), all);
    assert_eq!(s.verdicts(run, 7).unwrap().len(), 1);
    assert_eq!(s.verdicts(run, 8).unwrap(), []);
    let page = s.messages(&MessageFilter::default(), PageFrom::After(0), 1);
    assert_eq!(page.unwrap()[0].seq, 1);
}

/// Message en sourdine : le verdict reste, sans message à citer.
#[ma_trace::covers("SHEET.VERDICT.01")]
#[test]
fn muted_message_keeps_its_verdict() {
    let (_w, s) = store(Some(1));
    let run = begin(&s);
    let mut sink = s.message_sink_in(run);
    sink.push_with(message(), verdict(0, Severity::Error, 1));
    sink.push_with(message(), verdict(1, Severity::Error, 1));
    sink.flush().unwrap();
    let all = [
        row(0, Severity::Error, (1, 1), Some(0)),
        row(1, Severity::Error, (1, 1), None),
    ];
    assert_eq!(s.verdicts(run, 0x100).unwrap(), all);
}

#[ma_trace::covers("SHEET.VERDICT.01")]
#[test]
fn unjudged_rules_keep_their_reason() {
    let (_w, s) = store(None);
    let run = begin(&s);
    let mut sink = s.message_sink_in(run);
    for (seq, why) in [(1, "no_rate"), (0, "margin"), (1, "no_rate")] {
        sink.unjudged(0x100, seq, LEVEL.id, why);
    }
    sink.flush().unwrap();
    let row = |seq, why: &str| UnjudgedRow {
        seq,
        rule: LEVEL.id.to_owned(),
        why: why.to_owned(),
    };
    let all = [row(0, "margin"), row(1, "no_rate")];
    assert_eq!(s.unjudged(run, 0x100).unwrap(), all);
}

/// Une nouvelle analyse vide les verdicts de la précédente, dont les lots tardifs sont jetés.
#[ma_trace::covers("VCONF.RUN.01")]
#[test]
fn a_new_run_replaces_the_verdicts() {
    let (_w, s) = store(None);
    let old = begin(&s);
    let mut late = s.message_sink_in(old);
    late.push_with(message(), verdict(0, Severity::Error, 1));
    late.unjudged(0x100, 0, LEVEL.id, "margin");
    late.measured(0x100, MeasuredRow::default());
    late.flush().unwrap();
    let new = begin(&s);
    late.push_with(message(), verdict(1, Severity::Error, 1));
    late.unjudged(0x100, 1, LEVEL.id, "margin");
    late.flush().unwrap();
    for run in [old, new] {
        assert_eq!(s.verdicts(run, 0x100).unwrap(), []);
        assert_eq!(s.unjudged(run, 0x100).unwrap(), []);
        assert_eq!(s.measured(run, 0x100, 0).unwrap(), None);
    }
}

/// Les valeurs mesurées d'une séquence se complètent.
#[test]
fn measured_values_add_up() {
    let (_w, s) = store(None);
    let run = begin(&s);
    let mut sink = s.message_sink_in(run);
    let row = |max_bps, rap_max| MeasuredRow {
        seq: 3,
        max_bps,
        rap_max,
        rap_mean: rap_max,
    };
    sink.measured(7, row(Some(8_000_000), None));
    sink.measured(7, row(None, Some(90_000)));
    sink.flush().unwrap();
    let both = row(Some(8_000_000), Some(90_000));
    assert_eq!(s.measured(run, 7, 3).unwrap(), Some(both));
    assert_eq!(s.measured(run, 7, 2).unwrap(), None);
    assert_eq!(s.measured(run, 8, 3).unwrap(), None);
}

/// Un lot de verdicts sans message part aussi quand il est plein.
#[test]
fn verdicts_alone_are_sent_in_batches() {
    let (_w, s) = store(None);
    let run = begin(&s);
    let mut sink = s.message_sink_in(run);
    let n = u32::try_from(ma_store::MESSAGE_BATCH).unwrap();
    for seq in 0..=n {
        sink.verdict(verdict(seq, Severity::Info, 1));
    }
    s.flush().unwrap();
    assert_eq!(s.verdicts(run, 0x100).unwrap().len(), n as usize);
    drop(sink);
    s.flush().unwrap();
    assert_eq!(s.verdicts(run, 0x100).unwrap().len(), n as usize + 1);
}

/// Résultats d'une séquence, lus ensemble ; ceux d'une analyse remplacée ne sont pas « aucun résultat ».
#[ma_trace::covers("SHEET.VERDICT.01")]
#[test]
fn results_of_a_sequence_or_of_no_run() {
    let (_w, s) = store(None);
    let old = begin(&s);
    let mut sink = s.message_sink_in(old);
    for seq in 0..3 {
        sink.push_with(message(), verdict(seq, Severity::Error, 1));
        sink.unjudged(0x100, seq, LEVEL.id, "margin");
        sink.measured(
            0x100,
            MeasuredRow {
                seq,
                ..MeasuredRow::default()
            },
        );
    }
    sink.flush().unwrap();
    let found = s.sequence_results(old, 0x100, 1).unwrap().unwrap();
    let mut verdicts = s.verdicts(old, 0x100).unwrap();
    verdicts.retain(|v| v.seq == 1);
    assert_eq!((found.verdicts.len(), &found.verdicts), (1, &verdicts));
    assert_eq!(found.unjudged.len(), 1);
    assert_eq!(found.unjudged[0].seq, 1);
    assert_eq!(found.measured, s.measured(old, 0x100, 1).unwrap());
    let none = s.sequence_results(old, 0x100, 9).unwrap();
    assert_eq!(none, Some(ma_store::SequenceResults::default()));
    let new = begin(&s);
    s.flush().unwrap();
    assert_eq!(s.sequence_results(old, 0x100, 1).unwrap(), None);
    assert!(s.sequence_results(new, 0x100, 1).unwrap().is_some());
}
