//! Analyses successives (Tâche 2 de M3) : identifiants, remplacement au lancement, lots périmés
//! jetés, sourdine par analyse, message positionné, état d'une analyse.
#![allow(clippy::assert_is_empty)]

use std::sync::Arc;

use ma_core::{
    ArrivalSource, Cause, CauseKind, Family, Indicator, Message, MessageSink, MsgDef, Param,
    Severity,
};
use ma_store::{
    DEFAULT_MUTE_AFTER, MessageFilter, PageFrom, RunInfo, RunKind, RunReporter, RunStatus, Store,
    StoreError, StoreOptions, StoredMessage, TextRenderer, Workspace,
};

const OCC: MsgDef = MsgDef {
    id: "tr-test-occurrence",
    params: &["n"],
};

fn store_with(mute_after: Option<u32>) -> (Arc<Workspace>, Arc<Store>) {
    let w = Arc::new(Workspace::temporary().unwrap());
    let s = w
        .create_store(StoreOptions {
            mute_after,
            ..StoreOptions::default()
        })
        .unwrap();
    (w, s)
}

/// Message d'identifiant `id` (même définition de paramètres que `OCC`), paramètre `n`.
fn msg(id: &'static str, n: u64) -> Message {
    let def = MsgDef { id, params: &["n"] };
    Message::new(&def, Severity::Error, Family::Tr101290, "p1")
        .param("n", Param::UInt(n))
        .pid(0x101)
}

fn push(sink: &mut impl MessageSink, msgs: impl IntoIterator<Item = Message>) {
    for m in msgs {
        sink.push(m);
    }
}

/// Tous les messages enregistrés, par pages de 100.
fn all(s: &Store) -> Vec<StoredMessage> {
    let f = MessageFilter::default();
    let mut out: Vec<StoredMessage> = Vec::new();
    let mut from = PageFrom::Start;
    loop {
        let page = s.messages(&f, from, 100).unwrap();
        let Some(last) = page.last() else { break };
        from = PageFrom::After(last.seq);
        out.extend(page);
    }
    out
}

fn n_of(m: &StoredMessage) -> u64 {
    match m.params.first() {
        Some((_, Param::UInt(n))) => *n,
        other => panic!("paramètre inattendu : {other:?}"),
    }
}

#[test]
fn default_mute_is_one_thousand() {
    assert_eq!(DEFAULT_MUTE_AFTER, 1_000);
    let d = StoreOptions::default();
    assert_eq!(d.mute_after, Some(1_000));
    assert!(d.renderer.is_none());
    assert!(d.commit_delay.is_zero());
}

#[test]
fn new_run_deletes_previous_run_of_same_kind() {
    let (_w, s) = store_with(None);
    let tr1 = s.begin_run(RunKind::Tr, "a".into(), 0).unwrap();
    let br = s.begin_run(RunKind::Bitrate, String::new(), 0).unwrap();
    assert_eq!((tr1, br), (1, 2));
    let mut tr_sink = s.message_sink_in(tr1);
    let mut br_sink = s.message_sink_in(br);
    let mut ix_sink = s.message_sink();
    push(&mut tr_sink, (0..10).map(|n| msg("tr-run-one", n)));
    push(&mut br_sink, (0..5).map(|n| msg("br-run", n)));
    push(&mut ix_sink, (0..3).map(|n| msg("index-msg", n)));
    tr_sink.flush().unwrap();
    br_sink.flush().unwrap();
    ix_sink.flush().unwrap();
    assert_eq!(all(&s).len(), 18);
    let tr2 = s.begin_run(RunKind::Tr, "b".into(), 0).unwrap();
    assert_eq!(tr2, 3);
    assert_eq!(s.current_run(RunKind::Tr), Some(tr2));
    s.flush().unwrap();
    let left = all(&s);
    let per_run = |r| left.iter().filter(|m| m.run == r).count();
    assert_eq!((per_run(tr1), per_run(br), per_run(0)), (0, 5, 3));
    assert!(left.iter().all(|m| m.id != "tr-run-one"));
    let groups = s.message_groups(&MessageFilter::default()).unwrap();
    let ids: Vec<(&str, u64)> = groups.iter().map(|g| (g.id.as_str(), g.total)).collect();
    assert_eq!(ids, [("br-run", 5), ("index-msg", 3)]);
    let c = s.message_counts(&MessageFilter::default()).unwrap();
    assert_eq!((c.errors, c.muted), (8, 0));
}

#[test]
fn stale_run_batches_are_dropped() {
    let (_w, s) = store_with(None);
    let tr1 = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let mut old = s.message_sink_in(tr1);
    let tr2 = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    assert_ne!(tr1, tr2);
    push(&mut old, (0..50).map(|n| msg("tr-stale", n)));
    old.flush().unwrap();
    // L'analyse courante, elle, écrit.
    let mut cur = s.message_sink_in(tr2);
    push(&mut cur, [msg("tr-live", 0)]);
    cur.flush().unwrap();
    let left = all(&s);
    assert!(left.iter().all(|m| m.run != tr1), "{left:?}");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].run, tr2);
    let groups = s.message_groups(&MessageFilter::default()).unwrap();
    assert_eq!(groups.len(), 1, "{groups:?}");
    // Une analyse jamais commencée n'écrit rien non plus.
    let mut ghost = s.message_sink_in(99);
    push(&mut ghost, [msg("tr-ghost", 0)]);
    ghost.flush().unwrap();
    assert_eq!(all(&s).len(), 1);
}

#[test]
fn mute_counts_per_run() {
    let (_w, s) = store_with(Some(2));
    let tr = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let br = s.begin_run(RunKind::Bitrate, String::new(), 0).unwrap();
    for run in [tr, br] {
        let mut sink = s.message_sink_in(run);
        push(&mut sink, (0..5).map(|n| msg("tr-same", n)));
        sink.flush().unwrap();
    }
    let left = all(&s);
    let per_run = |r| left.iter().filter(|m| m.run == r).count();
    assert_eq!((per_run(tr), per_run(br)), (2, 2));
    let g = s.message_groups(&MessageFilter::default()).unwrap();
    assert_eq!((g.len(), g[0].stored, g[0].total), (1, 4, 10));
    let c = s.message_counts(&MessageFilter::default()).unwrap();
    assert_eq!((c.errors, c.muted), (4, 6));
    // Remplacer l'analyse Tr laisse les compteurs propres à l'analyse Bitrate : 2 sur 5.
    s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    s.flush().unwrap();
    let g = s.message_groups(&MessageFilter::default()).unwrap();
    assert_eq!((g.len(), g[0].stored, g[0].total), (1, 2, 5));
    let c = s.message_counts(&MessageFilter::default()).unwrap();
    assert_eq!((c.errors, c.muted), (2, 3));
}

#[test]
fn stored_message_keeps_positions_and_cause() {
    let (_w, s) = store_with(None);
    let tr = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let cause = Cause::indicator(Indicator::PcrDiscontinuity, u64::from(u32::MAX) + 7);
    let full = Message::new(&OCC, Severity::Warning, Family::Tr101290, "p2")
        .param("n", Param::UInt(1))
        .at(188 * 1_234)
        .pid(0x1FFF)
        .packet(1_234)
        .program(65_535)
        .arrival(-5)
        .estimated()
        .cause(cause);
    let bare =
        Message::new(&OCC, Severity::Error, Family::Tr101290, "p1").param("n", Param::UInt(2));
    let mut sink = s.message_sink_in(tr);
    push(&mut sink, [full, bare]);
    sink.flush().unwrap();
    let got = all(&s);
    assert_eq!(got.len(), 2);
    let a = &got[0];
    assert_eq!(
        (a.run, a.family, a.sub_family.as_str()),
        (tr, Family::Tr101290, "p2")
    );
    assert_eq!(
        (a.offset, a.pid, a.packet, a.program, a.arrival, a.cause),
        (
            Some(188 * 1_234),
            Some(0x1FFF),
            Some(1_234),
            Some(65_535),
            Some(-5),
            Some(cause)
        )
    );
    assert_eq!(a.arrival_source, Some(ArrivalSource::Estimated));
    let b = &got[1];
    assert_eq!(b.arrival_source, None);
    assert_eq!(
        (b.run, b.packet, b.program, b.arrival, b.cause),
        (tr, None, None, None, None)
    );
    // Chaque indicateur relu tel qu'écrit.
    let (_w2, s2) = store_with(None);
    let mut sink = s2.message_sink();
    for (k, &ind) in Indicator::ALL.iter().enumerate() {
        let cause = Cause::indicator(ind, k as u64);
        push(&mut sink, [msg("tr-cause", k as u64).cause(cause)]);
    }
    sink.flush().unwrap();
    let causes: Vec<_> = all(&s2).iter().map(|m| m.cause.unwrap().kind).collect();
    let want: Vec<_> = Indicator::ALL
        .into_iter()
        .map(CauseKind::Indicator)
        .collect();
    assert_eq!(causes, want);
}

#[test]
fn messages_at_after_run_replacement() {
    let (_w, s) = store_with(None);
    let tr = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let mut ix = s.message_sink();
    let mut trs = s.message_sink_in(tr);
    // Entrelacés par paquets de 10 : les `seq` des deux analyses alternent.
    for chunk in 0..100u64 {
        push(&mut ix, (0..10).map(|k| msg("index-msg", chunk * 10 + k)));
        ix.flush().unwrap();
        push(&mut trs, (0..10).map(|k| msg("tr-msg", chunk * 10 + k)));
        trs.flush().unwrap();
    }
    s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    s.flush().unwrap();
    let page = s.messages_at(&MessageFilter::default(), 500, 10).unwrap();
    assert_eq!(page.len(), 10);
    assert!(page.iter().all(|m| m.run == 0 && m.id == "index-msg"));
    assert_eq!(
        page.iter().map(n_of).collect::<Vec<_>>(),
        (500..510).collect::<Vec<_>>()
    );
    // Bornes : premier, dernier, au-delà.
    let f = MessageFilter::default();
    assert_eq!(n_of(&s.messages_at(&f, 0, 1).unwrap()[0]), 0);
    assert_eq!(n_of(&s.messages_at(&f, 999, 5).unwrap()[0]), 999);
    assert!(s.messages_at(&f, 1_000, 5).unwrap().is_empty());
}

#[test]
fn run_info_tracks_progress_and_status() {
    let (_w, s) = store_with(None);
    assert_eq!(s.run_info(RunKind::Tr).unwrap(), None);
    assert_eq!(s.current_run(RunKind::Tr), None);
    let tr = s.begin_run(RunKind::Tr, "pat=500".into(), 1_000).unwrap();
    assert_eq!(s.current_run(RunKind::Tr), Some(tr));
    assert_eq!(s.current_run(RunKind::Bitrate), None);
    s.flush().unwrap();
    let info = |k| s.run_info(k).unwrap().unwrap();
    assert_eq!(
        info(RunKind::Tr),
        RunInfo {
            run: tr,
            kind: RunKind::Tr,
            config: "pat=500".into(),
            status: RunStatus::Running,
            bytes_done: 0,
            bytes_total: 1_000,
        }
    );
    s.set_run_progress(tr, 400).unwrap();
    s.flush().unwrap();
    assert_eq!(info(RunKind::Tr).bytes_done, 400);
    s.end_run(tr, RunStatus::Complete).unwrap();
    s.flush().unwrap();
    assert_eq!(info(RunKind::Tr).status, RunStatus::Complete);
    assert_eq!(s.run_info(RunKind::Bitrate).unwrap(), None);
    // Genre Bitrate, interrompu sur erreur.
    let br = s.begin_run(RunKind::Bitrate, String::new(), 50).unwrap();
    s.end_run(br, RunStatus::Failed).unwrap();
    // Nouvelle analyse Tr, annulée : la précédente disparaît, ses mises à jour tardives aussi.
    let tr2 = s.begin_run(RunKind::Tr, "pat=200".into(), 2_000).unwrap();
    s.set_run_progress(tr2, 700).unwrap();
    s.end_run(tr2, RunStatus::Cancelled).unwrap();
    s.set_run_progress(tr, 999).unwrap();
    s.end_run(tr, RunStatus::Failed).unwrap();
    s.flush().unwrap();
    let t = info(RunKind::Tr);
    assert_eq!(
        (
            t.run,
            t.config.as_str(),
            t.status,
            t.bytes_done,
            t.bytes_total
        ),
        (tr2, "pat=200", RunStatus::Cancelled, 700, 2_000)
    );
    let b = info(RunKind::Bitrate);
    assert_eq!(
        (b.run, b.kind, b.status),
        (br, RunKind::Bitrate, RunStatus::Failed)
    );
    assert_eq!(s.current_run(RunKind::Tr), Some(tr2));
    s.discard();
    assert!(matches!(
        s.begin_run(RunKind::Tr, String::new(), 0),
        Err(StoreError::Discarded)
    ));
    assert!(matches!(
        s.run_info(RunKind::Tr),
        Err(StoreError::Discarded)
    ));
}

struct IdRenderer;

impl TextRenderer for IdRenderer {
    fn render(&self, m: &StoredMessage) -> String {
        m.id.replace('-', " ")
    }
}

/// Les lignes de l'index plein texte d'une analyse supprimée restent, mais aucune recherche ne
/// les rend ; après une reconstruction, l'index ne les contient plus.
#[test]
fn search_ignores_replaced_run() {
    let w = Arc::new(Workspace::temporary().unwrap());
    let s = w
        .create_store(StoreOptions {
            renderer: Some(Arc::new(IdRenderer)),
            ..StoreOptions::default()
        })
        .unwrap();
    let tr = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let mut sink = s.message_sink_in(tr);
    push(&mut sink, (0..4).map(|n| msg("tr-gone", n)));
    sink.flush().unwrap();
    let mut ix = s.message_sink();
    push(&mut ix, [msg("index-kept", 0)]);
    ix.flush().unwrap();
    let f = |t: &str| MessageFilter {
        text: Some(t.to_owned()),
        ..MessageFilter::default()
    };
    assert_eq!(
        s.messages(&f("gone"), PageFrom::Start, 10).unwrap().len(),
        4
    );
    s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    s.flush().unwrap();
    for q in ["gone", "tr"] {
        assert!(s.messages(&f(q), PageFrom::Start, 10).unwrap().is_empty());
        assert!(s.messages_at(&f(q), 0, 10).unwrap().is_empty());
        assert!(s.message_groups(&f(q)).unwrap().is_empty());
        assert_eq!(s.message_counts(&f(q)).unwrap().errors, 0);
    }
    s.rebuild_search(Arc::new(IdRenderer)).unwrap();
    let kept = s.messages(&f("kept"), PageFrom::Start, 10).unwrap();
    assert_eq!((kept.len(), kept[0].seq), (1, 4));
    assert!(
        s.messages(&f("gone"), PageFrom::Start, 10)
            .unwrap()
            .is_empty()
    );
}

/// `RunReporter` : avancement et fin d'une analyse courante, une seule fin.
#[test]
fn reporter_reports_progress_and_ends_once() {
    let (_w, s) = store_with(None);
    let run = s.begin_run(RunKind::Tr, String::new(), 1_000).unwrap();
    let mut r = RunReporter::new(Arc::clone(&s), RunKind::Tr, run);
    assert_eq!(r.run(), run);
    assert!(r.check());
    r.progress(400).unwrap();
    s.flush().unwrap();
    assert_eq!(s.run_info(RunKind::Tr).unwrap().unwrap().bytes_done, 400);
    r.complete(1_000).unwrap();
    // Après la fin : plus rien, `abort` compris.
    assert!(!r.check());
    r.abort(RunStatus::Cancelled);
    r.progress(10).unwrap();
    s.flush().unwrap();
    let info = s.run_info(RunKind::Tr).unwrap().unwrap();
    assert_eq!((info.status, info.bytes_done), (RunStatus::Complete, 1_000));

    // Passe interrompue : `abort` clôt l'analyse avec son état, validé au retour.
    let run = s.begin_run(RunKind::Tr, String::new(), 1_000).unwrap();
    let mut r = RunReporter::new(Arc::clone(&s), RunKind::Tr, run);
    r.abort(RunStatus::Cancelled);
    assert_eq!(
        s.run_info(RunKind::Tr).unwrap().unwrap().status,
        RunStatus::Cancelled
    );
    assert!(!r.check());
}

/// `RunReporter` : une analyse remplacée détache le rapporteur, définitivement ; il n'écrit plus
/// rien, pas même sa fin.
#[test]
fn reporter_detaches_from_a_replaced_run() {
    let (_w, s) = store_with(None);
    let old = s.begin_run(RunKind::Tr, String::new(), 1_000).unwrap();
    let mut r = RunReporter::new(Arc::clone(&s), RunKind::Tr, old);
    // Une analyse d'un autre genre ne la remplace pas.
    s.begin_run(RunKind::Bitrate, String::new(), 1_000).unwrap();
    assert!(r.check());
    let new = s.begin_run(RunKind::Tr, String::new(), 2_000).unwrap();
    assert!(!r.check());
    // Détaché pour de bon : le constat ne se refait pas.
    assert!(!r.check());
    r.progress(500).unwrap();
    r.complete(1_000).unwrap();
    r.abort(RunStatus::Failed);
    s.flush().unwrap();
    let info = s.run_info(RunKind::Tr).unwrap().unwrap();
    assert_eq!(
        (info.run, info.status, info.bytes_done),
        (new, RunStatus::Running, 0)
    );
}

/// `StoreSink::discard` : le lot en cours est abandonné, rien n'est envoyé.
#[test]
fn discarded_sink_sends_nothing() {
    let (_w, s) = store_with(None);
    let run = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let mut sink = s.message_sink_in(run);
    push(&mut sink, (0..10).map(|n| msg("tr-test-occurrence", n)));
    sink.discard();
    s.flush().unwrap();
    assert!(all(&s).is_empty());
}

#[test]
fn syntax_family_roundtrip() {
    let (_w, s) = store_with(None);
    let def = MsgDef {
        id: "syn-h264-sps-poc-type",
        params: &["n"],
    };
    let mut sink = s.message_sink();
    push(
        &mut sink,
        [
            Message::new(&def, Severity::Error, Family::Syntax, "h264")
                .param("n", Param::UInt(3))
                .frame(12),
            msg("tr-other", 1),
        ],
    );
    sink.flush().unwrap();
    let f = MessageFilter {
        families: vec![Family::Syntax],
        ..MessageFilter::default()
    };
    let got = s.messages(&f, PageFrom::Start, 10).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(
        (got[0].family, got[0].sub_family.as_str(), got[0].decode_idx),
        (Family::Syntax, "h264", Some(12))
    );
    assert_eq!(all(&s).len(), 2);
}

#[test]
fn stored_message_keeps_a_loss_cause() {
    let (_w, s) = store_with(None);
    let mut sink = s.message_sink();
    push(&mut sink, [msg("syn-loss", 1).cause(Cause::loss(1_234))]);
    sink.flush().unwrap();
    let got = all(&s);
    assert_eq!(got[0].cause, Some(Cause::loss(1_234)));
    assert_eq!(got[0].cause.map(|c| c.kind), Some(CauseKind::TransportLoss));
}

#[test]
fn syntax_run_replaces_the_previous_one() {
    let (_w, s) = store_with(None);
    let tr = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let syn1 = s.begin_run(RunKind::Syntax, "a".into(), 0).unwrap();
    let mut tr_sink = s.message_sink_in(tr);
    let mut syn_sink = s.message_sink_in(syn1);
    let mut ix_sink = s.message_sink();
    push(&mut tr_sink, (0..4).map(|n| msg("tr-kept", n)));
    push(&mut syn_sink, (0..6).map(|n| msg("syn-first", n)));
    push(&mut ix_sink, (0..3).map(|n| msg("index-msg", n)));
    tr_sink.flush().unwrap();
    syn_sink.flush().unwrap();
    ix_sink.flush().unwrap();
    assert_eq!(all(&s).len(), 13);
    assert_eq!(s.current_run(RunKind::Syntax), Some(syn1));
    assert_eq!(s.current_run(RunKind::Tr), Some(tr));

    let syn2 = s.begin_run(RunKind::Syntax, "b".into(), 0).unwrap();
    assert!(syn2 > syn1);
    let mut syn_sink = s.message_sink_in(syn2);
    push(&mut syn_sink, (0..2).map(|n| msg("syn-second", n)));
    syn_sink.flush().unwrap();
    s.flush().unwrap();
    let left = all(&s);
    let per_run = |r| left.iter().filter(|m| m.run == r).count();
    assert_eq!(
        (per_run(syn1), per_run(syn2), per_run(tr), per_run(0)),
        (0, 2, 4, 3)
    );
    assert!(left.iter().all(|m| m.id != "syn-first"));
    let info = s.run_info(RunKind::Syntax).unwrap().unwrap();
    assert_eq!(
        (info.run, info.kind, info.config.as_str()),
        (syn2, RunKind::Syntax, "b")
    );
    // Une analyse TR n'est pas touchée par une analyse Syntax.
    assert_eq!(s.run_info(RunKind::Tr).unwrap().unwrap().run, tr);
}

/// Lots envoyés pendant la retenue (l'écrivain l'a déjà prise seule) : ils sont validés par la
/// première validation qui suit le relâchement, pas par une suivante (cause de l'instabilité
/// de `held_writer_commits_nothing_until_released`, revue finale M6a R-I1). Déterministe : le
/// test attend que l'écrivain ait pris la retenue (point de synchronisation du crochet) avant
/// d'envoyer la fin de l'analyse, et vérifie que celle-ci a bien rejoint la transaction retenue
/// pendant la retenue (compteur du crochet) : il échoue si la course n'a pas eu lieu.
#[test]
fn held_writer_race_is_exercised() {
    let (_w, s) = store_with(None);
    let run = s.begin_run(RunKind::Syntax, String::new(), 10).unwrap();
    s.flush().unwrap();
    let hold = s.hold_writer().unwrap();
    assert!(
        hold.wait_taken(std::time::Duration::from_secs(60)),
        "retenue jamais prise par l'écrivain"
    );
    let seen = s.commit_seq();
    // Envoyée pendant la retenue : l'écrivain attend déjà, seul.
    s.end_run(run, RunStatus::Complete).unwrap();
    assert_eq!(
        s.run_info(RunKind::Syntax).unwrap().unwrap().status,
        RunStatus::Running
    );
    let joined = hold.release();
    let after = s.wait_commit(seen, std::time::Duration::from_secs(60));
    assert_eq!(after, seen + 1, "une seule validation après le relâchement");
    assert_eq!(
        s.run_info(RunKind::Syntax).unwrap().unwrap().status,
        RunStatus::Complete
    );
    // La course a eu lieu : la fin de l'analyse est arrivée pendant la retenue et a rejoint sa
    // transaction.
    assert_eq!(joined.count(), 1, "aucun lot joint pendant la retenue");
}

/// Crochet de test `hold_writer` : rien de ce qui est envoyé après lui n'est validé avant son
/// relâchement ; `wait_commit` rend la main à la validation suivante, à l'échéance si
/// l'écrivain est retenu, et aussitôt après `discard`.
#[test]
fn held_writer_commits_nothing_until_released() {
    let (_w, s) = store_with(None);
    let run = s.begin_run(RunKind::Syntax, String::new(), 10).unwrap();
    s.flush().unwrap();
    let hold = s.hold_writer().unwrap();
    s.end_run(run, RunStatus::Complete).unwrap();
    let seen = s.commit_seq();
    // Retenu : aucune validation pendant l'attente, qui rend la main à l'échéance.
    let t0 = std::time::Instant::now();
    assert_eq!(
        s.wait_commit(seen, std::time::Duration::from_millis(50)),
        seen
    );
    assert!(t0.elapsed() >= std::time::Duration::from_millis(50));
    assert_eq!(
        s.run_info(RunKind::Syntax).unwrap().unwrap().status,
        RunStatus::Running
    );
    // Relâché : la fin de l'analyse est validée, l'attente se réveille.
    drop(hold);
    let after = s.wait_commit(seen, std::time::Duration::from_secs(60));
    assert!(after > seen, "aucune validation vue");
    assert_eq!(
        s.run_info(RunKind::Syntax).unwrap().unwrap().status,
        RunStatus::Complete
    );
    // Base supprimée pendant une attente (écrivain retenu) : réveil sans attendre l'échéance.
    let _hold = s.hold_writer().unwrap();
    let seen = s.commit_seq();
    let s2 = Arc::clone(&s);
    let t = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(20));
        s2.discard();
    });
    let t0 = std::time::Instant::now();
    let _ = s.wait_commit(seen, std::time::Duration::from_secs(60));
    assert!(
        t0.elapsed() < std::time::Duration::from_secs(30),
        "attente non réveillée"
    );
    t.join().unwrap();
    assert!(matches!(s.hold_writer(), Err(StoreError::Discarded)));
}
