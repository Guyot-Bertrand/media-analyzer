//! Rapport en base : sourdine, groupes, filtres, pagination par curseur, recherche plein texte.
#![allow(clippy::assert_is_empty, clippy::many_single_char_names)]

use std::sync::Arc;

use ma_core::{Family, Message, MessageSink, MsgDef, Param, Severity};
use ma_store::{
    FrameScope, ManifestSel, MessageFilter, NodeCounts, PageAt, PageFrom, PidSel, RunKind,
    RunScope, Store, StoreError, StoreOptions, StoredMessage, TextRenderer, Workspace,
};
use ma_ts::testutil::packet;
use ma_ts::{PesAssembler, ScannedPacket, parse_packet};
use proptest::prelude::*;

const CC_GAP: MsgDef = MsgDef {
    id: "ts-cc-gap",
    params: &["pid", "expected", "got"],
};
const PCR_LATE: MsgDef = MsgDef {
    id: "ts-pcr-late",
    params: &["pid"],
};
const PCR_REF: MsgDef = MsgDef {
    id: "ts-pcr-ref",
    params: &["pid"],
};
const FILE_SHORT: MsgDef = MsgDef {
    id: "file-short",
    params: &[],
};

fn store_with(opts: StoreOptions) -> (Arc<Workspace>, Arc<Store>) {
    let w = Arc::new(Workspace::temporary().unwrap());
    let s = w.create_store(opts).unwrap();
    (w, s)
}

/// Sans sourdine (C7 de M3 : la sourdine par défaut est à 1 000) ; les tests de sourdine
/// passent leur seuil explicitement.
fn store() -> (Arc<Workspace>, Arc<Store>) {
    store_with(StoreOptions {
        mute_after: None,
        ..StoreOptions::default()
    })
}

/// Écrit `msgs` par le puits du magasin et attend leur validation.
fn push_all(s: &Arc<Store>, msgs: impl IntoIterator<Item = Message>) {
    let mut sink = s.message_sink();
    for m in msgs {
        sink.push(m);
    }
    sink.flush().unwrap();
}

fn cc(pid: u16, offset: u64) -> Message {
    Message::new(&CC_GAP, Severity::Warning, Family::Transport, "continuity")
        .param("pid", Param::Pid(pid))
        .param("expected", Param::UInt(1))
        .param("got", Param::UInt(3))
        .at(offset)
        .pid(pid)
}

fn ids(f: &[&str]) -> Vec<String> {
    f.iter().map(|s| (*s).to_owned()).collect()
}

/// Tous les messages du filtre, par pages de 100 depuis le début.
fn all(s: &Store, f: &MessageFilter) -> Vec<StoredMessage> {
    let mut out: Vec<StoredMessage> = Vec::new();
    let mut from = PageFrom::Start;
    loop {
        let page = s.messages(f, from, 100).unwrap();
        let Some(last) = page.last() else { break };
        from = PageFrom::After(last.seq);
        out.extend(page);
    }
    out
}

fn seqs(v: &[StoredMessage]) -> Vec<u64> {
    v.iter().map(|m| m.seq).collect()
}

/// Rendu factice : une phrase fixe par identifiant, en français ou en anglais.
struct FakeRenderer {
    english: bool,
}

impl TextRenderer for FakeRenderer {
    fn render(&self, m: &StoredMessage) -> String {
        let (fr, en) = match m.id.as_str() {
            "ts-pcr-late" => ("PCR en retard", "PCR late"),
            "ts-cc-gap" => ("discontinuité du compteur", "continuity counter gap"),
            "ts-pcr-ref" => ("horloge de référence absente", "missing reference clock"),
            _ => ("autre", "other"),
        };
        if self.english { en } else { fr }.to_owned()
    }
}

fn renderer(english: bool) -> Arc<dyn TextRenderer> {
    Arc::new(FakeRenderer { english })
}

fn text(t: &str) -> MessageFilter {
    MessageFilter {
        text: Some(t.to_owned()),
        ..MessageFilter::default()
    }
}

#[test]
#[ma_trace::covers("RPT.MUTE.01")]
fn mute_after_100_keeps_100_and_counts_10000() {
    const PID: u16 = 0x101;
    let (_w, s) = store_with(StoreOptions {
        mute_after: Some(100),
        ..StoreOptions::default()
    });
    let mut sink = s.message_sink();
    let mut asm = PesAssembler::new(PID);
    // Le compteur saute de 2 à chaque paquet : 10 000 ruptures après le premier paquet.
    for i in 0..10_001u64 {
        let raw = packet(PID, false, ((i * 2) & 0x0F) as u8, None, &[0; 184]);
        let sp = ScannedPacket {
            offset: i * 188,
            index: i,
            packet: parse_packet(&raw).unwrap(),
        };
        assert!(asm.push(&sp, &mut sink).is_none());
    }
    sink.flush().unwrap();
    let f = MessageFilter {
        ids: ids(&["ts-cc-gap"]),
        ..MessageFilter::default()
    };
    let stored = all(&s, &f);
    assert_eq!(stored.len(), 100);
    // Les 100 premières ruptures sont gardées (paquets 1 à 100).
    assert_eq!(stored[0].offset, Some(188));
    assert_eq!(stored[99].offset, Some(100 * 188));
    let groups = s.message_groups(&f).unwrap();
    assert_eq!(groups.len(), 1);
    let g = &groups[0];
    assert_eq!((g.id.as_str(), g.pid), ("ts-cc-gap", Some(PID)));
    assert_eq!((g.stored, g.total, g.first_seq), (100, 10_000, Some(0)));
    assert_eq!(
        (g.severity, g.family),
        (Severity::Warning, Family::Transport)
    );
    let c = s.message_counts(&f).unwrap();
    assert_eq!((c.errors, c.warnings, c.infos, c.muted), (0, 100, 0, 9_900));
}

#[test]
fn mute_key_is_id_and_pid() {
    let (_w, s) = store_with(StoreOptions {
        mute_after: Some(2),
        ..StoreOptions::default()
    });
    let none = || Message::new(&FILE_SHORT, Severity::Error, Family::File, "size");
    push_all(
        &s,
        [
            cc(1, 0),
            cc(2, 0),
            cc(1, 1),
            cc(1, 2),
            cc(2, 1),
            none(),
            none(),
            none(),
            cc(2, 2),
        ],
    );
    let groups = s.message_groups(&MessageFilter::default()).unwrap();
    let got: Vec<_> = groups
        .iter()
        .map(|g| (g.id.as_str(), g.pid, g.stored, g.total, g.first_seq))
        .collect();
    // « aucun PID » est une valeur de la clé ; `first_seq` : rang du premier message gardé.
    assert_eq!(
        got,
        [
            ("ts-cc-gap", Some(1), 2, 3, Some(0)),
            ("ts-cc-gap", Some(2), 2, 3, Some(1)),
            ("file-short", None, 2, 3, Some(4)),
        ]
    );
    assert_eq!(
        seqs(&all(&s, &MessageFilter::default())),
        [0, 1, 2, 3, 4, 5]
    );
    let c = s.message_counts(&MessageFilter::default()).unwrap();
    assert_eq!((c.errors, c.warnings, c.infos, c.muted), (2, 4, 0, 3));
}

#[test]
fn mute_after_zero_keeps_nothing_but_counts() {
    let (_w, s) = store_with(StoreOptions {
        mute_after: Some(0),
        ..StoreOptions::default()
    });
    push_all(&s, [cc(1, 0), cc(1, 1)]);
    assert!(all(&s, &MessageFilter::default()).is_empty());
    let g = s.message_groups(&MessageFilter::default()).unwrap();
    // Aucun message enregistré : pas de première occurrence où naviguer.
    assert_eq!((g[0].stored, g[0].total, g[0].first_seq), (0, 2, None));
}

/// Même clé `(id, pid)`, gravités différentes, sourdine active : compteurs et groupes exacts
/// sous un filtre de gravité ; `first_seq` n'est jamais celui d'un autre message.
#[test]
fn mixed_severities_of_one_key_under_mute() {
    let (_w, s) = store_with(StoreOptions {
        mute_after: Some(2),
        ..StoreOptions::default()
    });
    let m = |sev| {
        Message::new(&PCR_LATE, sev, Family::Transport, "pcr")
            .param("pid", Param::Pid(1))
            .pid(1)
    };
    let (w, e, i) = (Severity::Warning, Severity::Error, Severity::Info);
    // Enregistrés : W (seq 0), E (seq 1) ; puis tout est en sourdine (I, W, E, E).
    push_all(&s, [m(w), m(e), m(i), m(w), m(e), m(e), cc(9, 0)]);
    let sev = |v: Severity| MessageFilter {
        severities: vec![v],
        ids: ids(&["ts-pcr-late"]),
        ..MessageFilter::default()
    };
    let group = |f: &MessageFilter| {
        let g = s.message_groups(f).unwrap();
        g.iter()
            .map(|g| (g.id.clone(), g.severity, g.stored, g.total, g.first_seq))
            .collect::<Vec<_>>()
    };
    let late = "ts-pcr-late".to_owned();
    assert_eq!(group(&sev(e)), [(late.clone(), e, 1, 3, Some(1))]);
    assert_eq!(group(&sev(w)), [(late.clone(), w, 1, 2, Some(0))]);
    // Ligne entièrement en sourdine : `first_seq` absent (et non le `seq` d'un autre message).
    assert_eq!(group(&sev(i)), [(late.clone(), i, 0, 1, None)]);
    // Sans filtre : un groupe par clé, gravité de la première occurrence, dans l'ordre d'arrivée
    // (le groupe 0x0009 vient après, son `first_seq` est le 3e message enregistré).
    let all_groups = group(&MessageFilter::default());
    assert_eq!(
        all_groups,
        [
            (late.clone(), w, 2, 6, Some(0)),
            ("ts-cc-gap".to_owned(), w, 1, 1, Some(2)),
        ]
    );
    let c = |f: &MessageFilter| {
        let c = s.message_counts(f).unwrap();
        (c.errors, c.warnings, c.infos, c.muted)
    };
    assert_eq!(c(&sev(e)), (1, 0, 0, 2));
    assert_eq!(c(&sev(w)), (0, 1, 0, 1));
    assert_eq!(c(&sev(i)), (0, 0, 0, 1));
    assert_eq!(c(&MessageFilter::default()), (1, 2, 0, 4));
    // Groupes entièrement en sourdine triés à leur place d'arrivée, avant un groupe plus tardif.
    let (_w2, s2) = store_with(StoreOptions {
        mute_after: Some(0),
        ..StoreOptions::default()
    });
    push_all(&s2, [cc(2, 0), cc(1, 0), cc(2, 1)]);
    let order: Vec<_> = s2
        .message_groups(&MessageFilter::default())
        .unwrap()
        .iter()
        .map(|g| (g.pid, g.total, g.first_seq))
        .collect();
    assert_eq!(order, [(Some(2), 2, None), (Some(1), 1, None)]);
}

#[test]
#[ma_trace::covers("RPT.GROUP.01")]
fn cc_errors_are_grouped_per_pid() {
    let (_w, s) = store();
    push_all(
        &s,
        [
            cc(0x101, 0),
            cc(0x102, 188),
            cc(0x101, 376),
            cc(0x102, 564),
            cc(0x101, 752),
        ],
    );
    let groups = s.message_groups(&MessageFilter::default()).unwrap();
    let got: Vec<_> = groups
        .iter()
        .map(|g| (g.id.as_str(), g.pid, g.total))
        .collect();
    assert_eq!(
        got,
        [("ts-cc-gap", Some(0x101), 3), ("ts-cc-gap", Some(0x102), 2)]
    );
    assert!(groups.iter().all(|g| g.stored == g.total));
    // Le groupe « × 3 » se déplie en ses 3 lignes.
    let f = MessageFilter {
        ids: ids(&["ts-cc-gap"]),
        pids: vec![PidSel::Pid(0x101)],
        ..MessageFilter::default()
    };
    let lines = all(&s, &f);
    assert_eq!(seqs(&lines), [0, 2, 4]);
    assert!(lines.iter().all(|m| m.pid == Some(0x101)));
}

#[test]
fn capped_groups_are_the_first_ones() {
    let (_w, s) = store_with(StoreOptions {
        mute_after: None,
        renderer: Some(renderer(false)),
        ..StoreOptions::default()
    });
    // 300 clés, dans l'ordre de leur première occurrence, puis une seconde occurrence de chacune.
    push_all(
        &s,
        (0..600u16).map(|i| cc(0x100 + i % 300, u64::from(i) * 188)),
    );
    for f in [MessageFilter::default(), text("discontinuité")] {
        let all = s.message_groups(&f).unwrap();
        assert_eq!(all.len(), 300, "{f:?}");
        assert!(all.iter().all(|g| g.total == 2), "{f:?}");
        let first = s.message_groups_first(&f, 7).unwrap();
        assert_eq!(first, all[..7], "{f:?}");
        assert_eq!(s.message_groups_first(&f, 0).unwrap(), []);
        assert_eq!(s.message_groups_first(&f, 1_000).unwrap(), all);
    }
}

#[test]
fn filters_combine() {
    let (_w, s) = store();
    let m = |sev, fam, sub, pid: Option<u16>| {
        let m = Message::new(&PCR_LATE, sev, fam, sub).param("pid", Param::Pid(pid.unwrap_or(0)));
        match pid {
            Some(p) => m.pid(p),
            None => m,
        }
    };
    push_all(
        &s,
        [
            m(Severity::Error, Family::Transport, "pcr", Some(1)), // 0
            m(Severity::Warning, Family::Transport, "pcr", Some(2)), // 1
            m(Severity::Info, Family::Video, "gop", Some(1)),      // 2
            m(Severity::Error, Family::Video, "gop", None),        // 3
            m(Severity::Warning, Family::Decode, "slice", Some(1)), // 4
            m(Severity::Error, Family::Transport, "continuity", Some(2)), // 5
        ],
    );
    let q = |f: MessageFilter| seqs(&all(&s, &f));
    let d = MessageFilter::default;
    assert_eq!(q(d()), [0, 1, 2, 3, 4, 5]);
    assert_eq!(
        q(MessageFilter {
            severities: vec![Severity::Error],
            ..d()
        }),
        [0, 3, 5]
    );
    assert_eq!(
        q(MessageFilter {
            severities: vec![Severity::Error, Severity::Info],
            families: vec![Family::Video],
            ..d()
        }),
        [2, 3]
    );
    assert_eq!(
        q(MessageFilter {
            sub_families: vec!["pcr".into(), "slice".into()],
            ..d()
        }),
        [0, 1, 4]
    );
    assert_eq!(
        q(MessageFilter {
            families: vec![Family::Transport],
            pids: vec![PidSel::Pid(2)],
            ..d()
        }),
        [1, 5]
    );
    assert_eq!(
        q(MessageFilter {
            severities: vec![Severity::Error],
            families: vec![Family::Transport],
            sub_families: vec!["continuity".into()],
            pids: vec![PidSel::Pid(2)],
            ids: ids(&["ts-pcr-late"]),
            text: None,
            manifest: None,
            runs: RunScope::Current,
        }),
        [5]
    );
    assert!(
        q(MessageFilter {
            ids: ids(&["absent"]),
            ..d()
        })
        .is_empty()
    );
    let c = s
        .message_counts(&MessageFilter {
            pids: vec![PidSel::Pid(1)],
            ..d()
        })
        .unwrap();
    assert_eq!((c.errors, c.warnings, c.infos, c.muted), (1, 1, 1, 0));
    // Champs relus tels qu'écrits.
    let first = &all(&s, &d())[3];
    assert_eq!(first.id, "ts-pcr-late");
    assert_eq!(
        (
            first.severity,
            first.family,
            first.sub_family.as_str(),
            first.pid
        ),
        (Severity::Error, Family::Video, "gop", None)
    );
}

const HLS_X: MsgDef = MsgDef {
    id: "hls-x",
    params: &[],
};
const HLS_Y: MsgDef = MsgDef {
    id: "hls-y",
    params: &[],
};
const HLS_Z: MsgDef = MsgDef {
    id: "hls-z",
    params: &[],
};

fn on_line(sel: &str, line: u32) -> MessageFilter {
    MessageFilter {
        manifest: Some(ManifestSel {
            playlist: sel.to_owned(),
            line,
        }),
        ..MessageFilter::default()
    }
}

/// Filtre par ligne de manifeste (Tâche 17c) : seul ou combiné (gravité, famille, recherche),
/// pages, compteurs et groupes ; playlist inconnue ou ligne sans message : rien ; les occurrences
/// en sourdine sont comptées sur leur ligne (la clé de sourdine n'a pas de ligne : une ligne peut
/// n'avoir que des occurrences en sourdine).
#[test]
#[ma_trace::covers("UI.MANIFEST.01", "RPT.POS.01")]
fn manifest_line_filter_combines() {
    let (_w, s) = store_with(StoreOptions {
        mute_after: Some(4),
        renderer: Some(renderer(false)),
        ..StoreOptions::default()
    });
    let m = |def, sev, pl: &str, line| {
        Message::new(def, sev, Family::Hls, "Parsing").at_manifest(pl, line)
    };
    push_all(
        &s,
        [
            m(&HLS_X, Severity::Error, "variant:0", 7),   // 0
            m(&HLS_Y, Severity::Warning, "variant:0", 7), // 1
            m(&HLS_X, Severity::Error, "variant:0", 8),   // 2
            m(&HLS_X, Severity::Error, "variant:1", 7),   // 3
            m(&HLS_X, Severity::Info, "master", 7),       // 4
            cc(0x100, 188),                               // 5
            m(&HLS_Y, Severity::Warning, "variant:0", 7), // 6
            m(&HLS_Y, Severity::Warning, "variant:0", 7), // 7
            m(&HLS_Y, Severity::Warning, "variant:0", 7), // 8
            m(&HLS_Y, Severity::Warning, "variant:0", 7), // en sourdine (5e de la clé)
            m(&HLS_Y, Severity::Warning, "variant:0", 9), // en sourdine (6e de la clé)
            Message::new(&HLS_Z, Severity::Error, Family::Hls, "Parsing")
                .param("playlist", Param::Text("variant:0".into())), // 9 : sans ligne
        ],
    );
    let q = |f: MessageFilter| seqs(&all(&s, &f));
    assert_eq!(q(on_line("variant:0", 7)), [0, 1, 6, 7, 8]);
    assert_eq!(q(on_line("variant:0", 8)), [2]);
    assert_eq!(q(on_line("master", 7)), [4]);
    assert!(q(on_line("variant:9", 7)).is_empty());
    assert!(q(on_line("variant:0", 99)).is_empty());
    assert_eq!(
        q(MessageFilter {
            severities: vec![Severity::Error],
            ..on_line("variant:0", 7)
        }),
        [0]
    );
    assert!(
        q(MessageFilter {
            families: vec![Family::Transport],
            ..on_line("variant:0", 7)
        })
        .is_empty()
    );
    assert_eq!(
        q(MessageFilter {
            families: vec![Family::Hls],
            ids: ids(&["hls-y"]),
            ..on_line("variant:0", 7)
        }),
        [1, 6, 7, 8]
    );
    // Recherche plein texte (rendu factice : « autre » pour ces identifiants).
    assert_eq!(
        q(MessageFilter {
            text: Some("autre".into()),
            ..on_line("variant:0", 7)
        }),
        [0, 1, 6, 7, 8]
    );
    let c = s.message_counts(&on_line("variant:0", 7)).unwrap();
    assert_eq!((c.errors, c.warnings, c.infos, c.muted), (1, 4, 0, 1));
    // Ligne 9 : aucune occurrence enregistrée, une en sourdine (jamais « aucun message » muet).
    assert!(q(on_line("variant:0", 9)).is_empty());
    let c = s.message_counts(&on_line("variant:0", 9)).unwrap();
    assert_eq!((c.errors, c.warnings, c.infos, c.muted), (0, 0, 0, 1));
    let g = s.message_groups(&on_line("variant:0", 9)).unwrap();
    assert_eq!(
        g.iter()
            .map(|g| (g.id.as_str(), g.stored, g.total, g.first_seq))
            .collect::<Vec<_>>(),
        [("hls-y", 0, 1, None)]
    );
    let c = s
        .message_counts(&MessageFilter {
            severities: vec![Severity::Warning],
            ..on_line("variant:0", 7)
        })
        .unwrap();
    assert_eq!((c.errors, c.warnings, c.infos), (0, 4, 0));
    assert_eq!(
        s.message_counts(&on_line("variant:9", 7)).unwrap(),
        ma_store::MessageCounts::default()
    );
    let g = s.message_groups(&on_line("variant:0", 7)).unwrap();
    let g: Vec<_> = g
        .iter()
        .map(|g| (g.id.as_str(), g.severity, g.stored, g.total, g.first_seq))
        .collect();
    assert_eq!(
        g,
        [
            ("hls-x", Severity::Error, 1, 1, Some(0)),
            ("hls-y", Severity::Warning, 4, 5, Some(1))
        ]
    );
    // Rang d'une ligne sous le filtre.
    let at = s.messages_at(&on_line("variant:0", 7), 2, 10).unwrap();
    assert_eq!(seqs(&at), [6, 7, 8]);
    // Sans le filtre : la même sourdine, somme de celle des lignes.
    let c = s.message_counts(&MessageFilter::default()).unwrap();
    assert_eq!(c.muted, 2);
}

#[test]
fn pages_cover_everything_once() {
    let (_w, s) = store();
    push_all(&s, (0..10_000u64).map(|i| cc((i % 7) as u16, i * 188)));
    let forward = all(&s, &MessageFilter::default());
    assert_eq!(seqs(&forward), (0..10_000).collect::<Vec<_>>());
    assert_eq!(forward[1234].offset, Some(1234 * 188));
    // Depuis la fin, par `Before` : les mêmes, à l'envers ; chaque page est croissante.
    let mut backward = Vec::new();
    let mut from = PageFrom::End;
    loop {
        let page = s.messages(&MessageFilter::default(), from, 100).unwrap();
        let Some(first) = page.first() else { break };
        assert!(page.windows(2).all(|w| w[0].seq < w[1].seq));
        from = PageFrom::Before(first.seq);
        backward.extend(page.iter().rev().map(|m| m.seq));
    }
    assert_eq!(backward, (0..10_000).rev().collect::<Vec<_>>());
    // Bornes : rien après le dernier, rien avant le premier, page courte au bord.
    let f = MessageFilter::default();
    assert!(
        s.messages(&f, PageFrom::After(9_999), 100)
            .unwrap()
            .is_empty()
    );
    assert!(s.messages(&f, PageFrom::Before(0), 100).unwrap().is_empty());
    assert_eq!(
        seqs(&s.messages(&f, PageFrom::Before(3), 100).unwrap()),
        [0, 1, 2]
    );
    assert_eq!(
        seqs(&s.messages(&f, PageFrom::After(9_997), 100).unwrap()),
        [9_998, 9_999]
    );
}

#[test]
fn messages_at_matches_the_filtered_order() {
    let (_w, s) = store();
    let sev = |i: u64| match i % 3 {
        0 => Severity::Error,
        1 => Severity::Warning,
        _ => Severity::Info,
    };
    push_all(
        &s,
        (0..15_003u64).map(|i| {
            Message::new(&PCR_LATE, sev(i), Family::Transport, "pcr")
                .param("pid", Param::Pid(1))
                .at(i)
        }),
    );
    let f = MessageFilter {
        severities: vec![Severity::Warning],
        ..MessageFilter::default()
    };
    let warnings = all(&s, &f);
    assert_eq!(warnings.len(), 5_001);
    let at = s.messages_at(&f, 5_000, 100).unwrap();
    assert_eq!(seqs(&at), [warnings[5_000].seq]);
    assert_eq!(at[0].offset, Some(3 * 5_000 + 1));
    assert_eq!(
        seqs(&s.messages_at(&f, 10, 3).unwrap()),
        seqs(&warnings[10..13])
    );
    assert!(s.messages_at(&f, 5_001, 10).unwrap().is_empty());
    // Sans filtre : la ligne `n` est le message `n`.
    let none = MessageFilter::default();
    assert_eq!(
        seqs(&s.messages_at(&none, 7_500, 2).unwrap()),
        [7_500, 7_501]
    );
    assert!(s.messages_at(&none, 15_003, 2).unwrap().is_empty());
    // Page et compteurs d'une même lecture.
    let (rows, counts) = s.page_with_counts(&f, PageAt::Row(10), 3).unwrap();
    assert_eq!(seqs(&rows), seqs(&warnings[10..13]));
    assert_eq!(counts, s.message_counts(&f).unwrap());
    assert_eq!(counts.warnings, 5_001);
    let (rows, counts) = s
        .page_with_counts(&none, PageAt::Cursor(PageFrom::End), 2)
        .unwrap();
    assert_eq!(seqs(&rows), [15_001, 15_002]);
    assert_eq!(counts.errors + counts.warnings + counts.infos, 15_003);
}

#[test]
fn search_finds_rendered_words_by_prefix() {
    let (_w, s) = store_with(StoreOptions {
        renderer: Some(renderer(false)),
        mute_after: None,
        ..StoreOptions::default()
    });
    let late = |pid| {
        Message::new(&PCR_LATE, Severity::Warning, Family::Transport, "pcr")
            .param("pid", Param::Pid(pid))
            .pid(pid)
    };
    let refm = Message::new(&PCR_REF, Severity::Error, Family::Transport, "pcr")
        .param("pid", Param::Pid(1));
    push_all(&s, [late(1), cc(1, 0), refm, late(2), cc(2, 0)]);
    let q = |f: MessageFilter| seqs(&all(&s, &f));
    assert_eq!(q(text("pcr")), [0, 3]);
    assert_eq!(q(text("PCR")), [0, 3]);
    assert_eq!(q(text("discontin")), [1, 4]);
    assert_eq!(q(text("reference")), [2]);
    assert_eq!(q(text("Référ")), [2]);
    // Préfixe d'un mot, jamais un morceau au milieu (D2).
    assert!(q(text("CR")).is_empty());
    // Mots combinés par ET, dans n'importe quel ordre.
    assert_eq!(q(text("  retard   pcr ")), [0, 3]);
    assert!(q(text("pcr compteur")).is_empty());
    // Guillemets et opérateurs FTS5 restent du texte.
    assert!(q(text("\"pcr OR")).is_empty());
    assert_eq!(q(text("pcr*")), [0, 3]);
    // Texte combiné aux autres filtres.
    let f = MessageFilter {
        pids: vec![PidSel::Pid(2)],
        ..text("pcr")
    };
    assert_eq!(q(f.clone()), [3]);
    assert_eq!(
        seqs(&s.messages(&text("pcr"), PageFrom::End, 1).unwrap()),
        [3]
    );
    assert_eq!(seqs(&s.messages_at(&text("pcr"), 1, 5).unwrap()), [3]);
    let c = s.message_counts(&text("discontin")).unwrap();
    assert_eq!((c.errors, c.warnings, c.infos, c.muted), (0, 2, 0, 0));
    let g = s.message_groups(&text("pcr")).unwrap();
    let got: Vec<_> = g
        .iter()
        .map(|g| (g.pid, g.stored, g.total, g.first_seq))
        .collect();
    assert_eq!(got, [(Some(1), 1, 1, Some(0)), (Some(2), 1, 1, Some(3))]);
    // Texte vide ou sans mot : pas de filtre.
    assert_eq!(q(text("   ")).len(), 5);
    assert_eq!(q(text("--")).len(), 5);
}

#[test]
fn rebuild_search_switches_language() {
    let (_w, s) = store_with(StoreOptions {
        renderer: Some(renderer(false)),
        mute_after: None,
        ..StoreOptions::default()
    });
    push_all(&s, [cc(1, 0), cc(2, 0)]);
    let q = |t: &str| seqs(&all(&s, &text(t)));
    assert_eq!(q("compteur"), [0, 1]);
    assert!(q("counter").is_empty());
    s.rebuild_search(renderer(true)).unwrap();
    assert!(q("compteur").is_empty());
    assert_eq!(q("counter"), [0, 1]);
    // Les messages suivants sont rendus par le nouveau rendu.
    push_all(&s, [cc(3, 0)]);
    assert_eq!(q("gap"), [0, 1, 2]);
}

#[test]
fn search_without_renderer_is_unavailable() {
    let (_w, s) = store();
    push_all(&s, [cc(1, 0)]);
    let f = text("compteur");
    assert!(matches!(
        s.messages(&f, PageFrom::Start, 10),
        Err(StoreError::SearchUnavailable)
    ));
    assert!(matches!(
        s.messages_at(&f, 0, 10),
        Err(StoreError::SearchUnavailable)
    ));
    assert!(matches!(
        s.message_counts(&f),
        Err(StoreError::SearchUnavailable)
    ));
    assert!(matches!(
        s.message_groups(&f),
        Err(StoreError::SearchUnavailable)
    ));
    // Un rendu fourni plus tard rend les messages déjà écrits cherchables.
    s.rebuild_search(renderer(false)).unwrap();
    assert_eq!(seqs(&all(&s, &f)), [0]);
}

#[test]
fn report_after_discard_is_an_error() {
    let (_w, s) = store();
    let mut sink = s.message_sink();
    sink.push(cc(1, 0));
    s.discard();
    assert!(matches!(sink.flush(), Err(StoreError::Discarded)));
    let f = MessageFilter::default();
    assert!(matches!(
        s.messages(&f, PageFrom::Start, 1),
        Err(StoreError::Discarded)
    ));
    assert!(matches!(s.message_groups(&f), Err(StoreError::Discarded)));
    assert!(matches!(
        s.rebuild_search(renderer(false)),
        Err(StoreError::Discarded)
    ));
}

#[test]
fn sink_drop_sends_the_rest() {
    let (_w, s) = store();
    {
        let mut sink = s.message_sink();
        for i in 0..2_500 {
            sink.push(cc(1, i));
        }
    }
    s.flush().unwrap();
    assert_eq!(all(&s, &MessageFilter::default()).len(), 2_500);
}

const P: MsgDef = MsgDef {
    id: "test-params",
    params: &["a", "b", "c", "d"],
};

fn param() -> impl Strategy<Value = Param> {
    prop_oneof![
        any::<i64>().prop_map(Param::Int),
        any::<u64>().prop_map(Param::UInt),
        any::<u16>().prop_map(Param::Pid),
        ".*".prop_map(Param::Text),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    #[test]
    fn params_roundtrip(values in proptest::collection::vec(param(), 0..=4)) {
        let (_w, s) = store();
        let mut m = Message::new(&P, Severity::Info, Family::File, "x");
        for (name, v) in P.params.iter().zip(&values) {
            m = m.param(name, v.clone());
        }
        push_all(&s, [m.clone()]);
        let got = s.messages(&MessageFilter::default(), PageFrom::Start, 1).unwrap();
        let want: Vec<(String, Param)> =
            m.params.iter().map(|(n, v)| ((*n).to_owned(), v.clone())).collect();
        prop_assert_eq!(&got[0].params, &want);
    }
}

const BULK: MsgDef = MsgDef {
    id: "bulk",
    params: &[],
};

fn bulk() -> Message {
    Message::new(&BULK, Severity::Warning, Family::Transport, "bulk")
}

/// Filtre qui retient tout mais n'est pas « plain » : `seq_at_row` y passe par `OFFSET`.
fn offset_filter() -> MessageFilter {
    MessageFilter {
        severities: vec![Severity::Error, Severity::Warning, Severity::Info],
        ..MessageFilter::default()
    }
}

/// Envoie `n` messages à `sink` puis attend leur validation.
fn send(sink: &mut ma_store::StoreSink, n: u64) {
    for _ in 0..n {
        sink.push(bulk());
    }
    sink.flush().unwrap();
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(6))]
    /// Trois analyses de 0 à 20 000 messages entrelacés, dont une remplacée en cours de route :
    /// le rang par marques rend le `seq` de la requête `OFFSET`. Lots de 64 messages au moins
    /// (revue de la Tâche 2 de M5) : un lot d'un message, une validation par message, porte le
    /// cas à 20 s au lieu de 4 s, sans exercer davantage le rang (l'entrelacement reste plus fin
    /// que l'écart des marques, 4 096).
    #[test]
    fn row_lookup_matches_offset_on_random_runs(
        index in 0u64..=20_000,
        tr_old in 0u64..=20_000,
        tr_new in 0u64..=20_000,
        br in 0u64..=20_000,
        chunk in 64u64..=5_000,
        rows in proptest::collection::vec(any::<u64>(), 50),
    ) {
        let (_w, s) = store();
        let tr1 = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
        let b = s.begin_run(RunKind::Bitrate, String::new(), 0).unwrap();
        let mut sinks = (s.message_sink(), s.message_sink_in(tr1), s.message_sink_in(b));
        let mut left = (index, tr_old, br);
        while left != (0, 0, 0) {
            for (sink, n) in [
                (&mut sinks.0, &mut left.0),
                (&mut sinks.1, &mut left.1),
                (&mut sinks.2, &mut left.2),
            ] {
                let k = (*n).min(chunk);
                send(sink, k);
                *n -= k;
            }
        }
        // Remplacement en cours de route : les messages de `tr1` disparaissent.
        let tr2 = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
        let mut sink = s.message_sink_in(tr2);
        let mut left = (tr_new, index.min(1_000));
        while left != (0, 0) {
            let k = left.0.min(chunk);
            send(&mut sink, k);
            left.0 -= k;
            let k = left.1.min(chunk);
            send(&mut sinks.2, k);
            left.1 -= k;
        }
        let plain = MessageFilter::default();
        let total = s.message_counts(&plain).unwrap().warnings;
        prop_assert_eq!(total, index + br + index.min(1_000) + tr_new);
        for r in rows.iter().map(|r| r % (total + 1)).chain([0, total, total + 1]) {
            let want = s.seq_at_row(&offset_filter(), r).unwrap();
            prop_assert_eq!(s.seq_at_row(&plain, r).unwrap(), want, "ligne {}", r);
            prop_assert_eq!(want.is_none(), r >= total);
            let page = s.messages_at(&plain, r, 3).unwrap();
            prop_assert_eq!(page.first().map(|m| m.seq), want);
            prop_assert!(page.len() <= 3);
        }
    }
}

#[test]
fn filter_without_pid_selects_only_unbound_messages() {
    let (_w, s) = store_with(StoreOptions {
        renderer: Some(renderer(false)),
        mute_after: None,
        ..StoreOptions::default()
    });
    let unbound = |id| Message::new(&FILE_SHORT, Severity::Error, Family::File, id);
    let msgs = (0..3)
        .map(|_| unbound("a"))
        .chain((0..2).map(|i| cc(0x100, i)));
    push_all(&s, msgs);
    let with = |pids: Vec<PidSel>| MessageFilter {
        pids,
        ..MessageFilter::default()
    };
    let n = |f: &MessageFilter| all(&s, f).len();
    assert_eq!(n(&with(vec![PidSel::None])), 3);
    assert_eq!(n(&with(vec![PidSel::Pid(0x100)])), 2);
    assert_eq!(n(&with(vec![PidSel::None, PidSel::Pid(0x100)])), 5);
    // Compteurs, rang et groupes suivent le même critère.
    let f = with(vec![PidSel::None]);
    assert_eq!(s.message_counts(&f).unwrap().errors, 3);
    assert_eq!(
        s.message_counts(&with(vec![PidSel::Pid(0x100)]))
            .unwrap()
            .warnings,
        2
    );
    assert_eq!(s.messages_at(&f, 2, 10).unwrap().len(), 1);
    // « Aucun PID » avec une recherche plein texte : compteurs et page comptent les mêmes messages.
    let searched = MessageFilter {
        text: Some("autre".into()),
        pids: vec![PidSel::None],
        ..MessageFilter::default()
    };
    assert_eq!(all(&s, &searched).len(), 3);
    let counts = s.message_counts(&searched).unwrap();
    assert_eq!((counts.errors, counts.warnings, counts.infos), (3, 0, 0));
    // Le groupe `(id, pid = None)` se déplie en exactement ses messages.
    let group = s
        .message_groups(&f)
        .unwrap()
        .into_iter()
        .find(|g| g.pid.is_none())
        .unwrap();
    assert_eq!((group.id.as_str(), group.total), ("file-short", 3));
    let unfolded = MessageFilter {
        ids: vec![group.id.clone()],
        pids: vec![PidSel::None],
        ..MessageFilter::default()
    };
    let got = all(&s, &unfolded);
    assert_eq!(got.len(), 3);
    assert!(got.iter().all(|m| m.pid.is_none() && m.id == group.id));
    assert_eq!(got[0].seq, group.first_seq.unwrap());
}

/// Parcours de bout en bout (écrivain compris) d'une analyse remplacée. Le périmètre `RunScope`
/// lui-même est discriminé par `groups_and_counts_follow_current_runs` (`store.rs`), où l'ancienne
/// analyse est encore en base.
#[test]
fn replaced_run_is_gone_end_to_end() {
    let (_w, s) = store();
    let tr1 = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let mut sink = s.message_sink_in(tr1);
    send(&mut sink, 10);
    let tr2 = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let mut sink = s.message_sink_in(tr2);
    send(&mut sink, 4);
    let f = MessageFilter::default();
    assert_eq!(s.message_counts(&f).unwrap().warnings, 4);
    assert_eq!(s.messages_at(&f, 0, 100).unwrap().len(), 4);
    assert_eq!(s.seq_at_row(&f, 4).unwrap(), None);
    let all_runs = MessageFilter {
        runs: RunScope::All,
        ..MessageFilter::default()
    };
    assert_eq!(s.message_counts(&all_runs).unwrap().warnings, 4);
    let only = MessageFilter {
        runs: RunScope::Only(vec![tr1]),
        ..MessageFilter::default()
    };
    assert_eq!(s.message_counts(&only).unwrap().warnings, 0);
    assert_eq!(s.seq_at_row(&only, 0).unwrap(), None);
}

#[test]
fn messages_of_frame_filters_pid_and_image() {
    let (_w, s) = store();
    let on = |pid: Option<u16>, idx: u32| {
        let m = Message::new(&FILE_SHORT, Severity::Warning, Family::Video, "x").frame(idx);
        match pid {
            Some(p) => m.pid(p),
            None => m,
        }
    };
    push_all(
        &s,
        [
            on(Some(0x100), 12),
            on(Some(0x100), 13),
            on(Some(0x101), 12),
            on(Some(0x100), 12),
            on(None, 12),
            on(Some(0x100), 12),
        ],
    );
    let f = MessageFilter::default();
    let seqs = |pid, idx, limit| -> Vec<u64> {
        s.messages_of_frame(&f, pid, idx, limit)
            .unwrap()
            .iter()
            .map(|m| m.seq)
            .collect()
    };
    assert_eq!(seqs(Some(0x100), 12, 10), [0, 3, 5]);
    assert_eq!(seqs(Some(0x100), 12, 2), [0, 3]);
    assert_eq!(seqs(Some(0x101), 12, 10), [2]);
    assert_eq!(seqs(None, 12, 10), [4]);
    assert_eq!(seqs(Some(0x100), 14, 10), Vec::<u64>::new());
    assert_eq!(s.message(3).unwrap().unwrap().decode_idx, Some(12));
    assert_eq!(s.message(99).unwrap(), None);
}

/// Messages d'une image d'un TS (UI.SYNC.01) : rattachés à l'image sur la piste, rattachés à
/// l'image dans son programme (TR 101 290, PID d'une autre piste non vidéo, sans PID), et situés
/// par leur seule position dans l'intervalle de l'image.
#[test]
fn messages_in_frame_take_program_and_position() {
    let (_w, s) = store();
    let msg = |family| Message::new(&FILE_SHORT, Severity::Warning, family, "x");
    push_all(
        &s,
        [
            msg(Family::Video).pid(0x100).frame(12), // 0 : piste, image 12
            msg(Family::Tr101290).pid(0x101).program(1).frame(12), // 1 : programme 1, image 12
            msg(Family::Transport).pid(0x101).frame(12), // 2 : PID du programme 1
            msg(Family::Transport).pid(0x200).frame(12), // 3 : autre vidéo
            msg(Family::Transport).pid(0x101).at(1_000), // 4 : début de l'image
            msg(Family::Transport).pid(0x101).at(1_999), // 5 : fin de l'image
            msg(Family::Transport).pid(0x101).at(2_000), // 6 : image suivante
            msg(Family::Transport).pid(0x301).at(1_500), // 7 : autre programme
            msg(Family::Tr101290).pid(0x301).program(2).at(1_500), // 8 : programme 2
            msg(Family::Tr101290).pid(0x301).program(1).at(1_500), // 9 : programme 1 (son program)
            msg(Family::Transport).pid(0x101).at(999), // 10 : image précédente
            msg(Family::Transport).pid(0x101).frame(13), // 11 : image 13
            msg(Family::Transport).pid(0x200).at(1_500), // 12 : autre vidéo, par sa position
            msg(Family::Transport).pid(0x100).at(1_500), // 13 : piste, par sa position
            msg(Family::Tr101290).pid(0x200).program(1).at(1_500), // 14 : TR, à la vidéo par défaut
        ],
    );
    let f = MessageFilter::default();
    let seqs = |scope: &FrameScope, limit| -> Vec<u64> {
        s.messages_in_frame(&f, scope, limit)
            .unwrap()
            .iter()
            .map(|m| m.seq)
            .collect()
    };
    let scope = FrameScope {
        decode_idx: 12,
        pid: Some(0x100),
        programs: vec![1],
        program_pids: vec![0x100, 0x101, 0x200, 0x1000],
        video_pids: vec![0x100, 0x200],
        span: Some((1_000, Some(2_000))),
        ..FrameScope::default()
    };
    assert_eq!(seqs(&scope, 100), [0, 1, 2, 4, 5, 9, 13, 14]);
    assert_eq!(seqs(&scope, 3), [0, 1, 2]);
    // Dernière image d'un index complet : sans borne de fin.
    let open = FrameScope {
        span: Some((1_000, None)),
        ..scope.clone()
    };
    assert_eq!(seqs(&open, 100), [0, 1, 2, 4, 5, 6, 9, 13, 14]);
    // Fin d'image pas encore décidée : rien n'est situé par sa position.
    let undecided = FrameScope {
        span: None,
        ..scope.clone()
    };
    assert_eq!(seqs(&undecided, 100), [0, 1, 2]);
    // Sans programme (piste qui n'est la vidéo par défaut d'aucun programme) : la piste seule.
    let alone = FrameScope {
        programs: Vec::new(),
        ..scope
    };
    assert_eq!(seqs(&alone, 100), [0, 13]);
}

/// Programme à deux vidéos (revue finale M6a R-m2) : un message TR 101 290 rattaché à une image
/// sur le PID d'une vidéo est l'image de la vidéo de référence de son programme (règle de
/// `Locator::frame`), jamais celle de la vidéo de son PID.
#[test]
fn tr101290_messages_go_to_the_reference_video_only() {
    let (_w, s) = store();
    let msg = |family| Message::new(&FILE_SHORT, Severity::Warning, family, "x");
    push_all(
        &s,
        [
            msg(Family::Tr101290).pid(0x100).program(1).frame(12), // 0 : PID de la référence
            msg(Family::Tr101290).pid(0x200).program(1).frame(12), // 1 : PID de l'autre vidéo
            msg(Family::Video).pid(0x200).frame(12),               // 2 : l'autre vidéo
        ],
    );
    let f = MessageFilter::default();
    let seqs = |scope: &FrameScope| -> Vec<u64> {
        s.messages_in_frame(&f, scope, 100)
            .unwrap()
            .iter()
            .map(|m| m.seq)
            .collect()
    };
    let reference = FrameScope {
        decode_idx: 12,
        pid: Some(0x100),
        programs: vec![1],
        program_pids: vec![0x100, 0x200, 0x1000],
        video_pids: vec![0x100, 0x200],
        ..FrameScope::default()
    };
    assert_eq!(seqs(&reference), [0, 1]);
    let other = FrameScope {
        decode_idx: 12,
        pid: Some(0x200),
        video_pids: vec![0x100, 0x200],
        ..FrameScope::default()
    };
    assert_eq!(seqs(&other), [2]);
}

/// Vidéo choisie qui n'est pas celle par défaut (RPT.VIDEO.01) : ses messages et, par leur seule
/// position, ceux de son programme qui ne sont à aucune autre vidéo ; leur `decode_idx` est celui
/// d'une image de la vidéo par défaut.
#[test]
fn placed_programs_match_by_position() {
    let (_w, s) = store();
    let msg = |family| Message::new(&FILE_SHORT, Severity::Warning, family, "x");
    push_all(
        &s,
        [
            msg(Family::Video).pid(0x200).frame(12).at(1_200), // 0 : piste, image 12
            msg(Family::Video).pid(0x200).frame(13).at(1_500), // 1 : piste, autre image
            msg(Family::Transport).pid(0x200).at(1_500),       // 2 : piste, par sa position
            msg(Family::Transport).pid(0x100).at(1_500),       // 3 : autre vidéo
            msg(Family::Transport).pid(0x101).at(1_500),       // 4 : audio
            msg(Family::Tr101290)
                .pid(0x100)
                .program(1)
                .frame(7)
                .at(1_500), // 5 : TR
            msg(Family::Tr101290)
                .pid(0x101)
                .program(1)
                .frame(12)
                .at(2_500), // 6 : hors de l'image
            msg(Family::Transport).pid(0x101).frame(12),       // 7 : sans position
            msg(Family::Transport).pid(0x301).at(1_500),       // 8 : autre programme
        ],
    );
    let scope = FrameScope {
        decode_idx: 12,
        pid: Some(0x200),
        video_pids: vec![0x100, 0x200],
        span: Some((1_000, Some(2_000))),
        placed: vec![1],
        placed_pids: vec![0x100, 0x101, 0x200, 0x1000],
        ..FrameScope::default()
    };
    let rows = s.messages_in_frame(&MessageFilter::default(), &scope, 100);
    let got: Vec<u64> = rows.unwrap().iter().map(|m| m.seq).collect();
    assert_eq!(got, [0, 2, 4, 5]);
}

#[test]
fn counts_by_node_split_pid_and_program() {
    let (_w, s) = store();
    let tr_old = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let node = |sev, pid: Option<u16>, program: Option<u16>| {
        let mut m = Message::new(&FILE_SHORT, sev, Family::Tr101290, "p1");
        if let Some(p) = pid {
            m = m.pid(p);
        }
        if let Some(p) = program {
            m = m.program(p);
        }
        m
    };
    let mut old = s.message_sink_in(tr_old);
    old.push(node(Severity::Error, Some(0x999), Some(9)));
    old.flush().unwrap();
    let tr = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let mut sink = s.message_sink_in(tr);
    for _ in 0..3 {
        sink.push(node(Severity::Error, Some(0x100), Some(1)));
    }
    sink.push(node(Severity::Error, Some(0x100), None));
    for _ in 0..2 {
        sink.push(node(Severity::Error, None, Some(2)));
    }
    sink.push(node(Severity::Warning, Some(0x101), Some(1)));
    sink.push(node(Severity::Info, Some(0x101), Some(1)));
    sink.flush().unwrap();
    let n = |pid, program, errors, warnings| NodeCounts {
        pid,
        program,
        errors,
        warnings,
    };
    let got = s.message_counts_by_node(&MessageFilter::default()).unwrap();
    assert_eq!(
        got,
        [
            n(None, Some(2), 2, 0),
            n(Some(0x100), None, 1, 0),
            n(Some(0x100), Some(1), 3, 0),
            n(Some(0x101), Some(1), 0, 1),
        ]
    );
    let only_errors = MessageFilter {
        severities: vec![Severity::Error],
        ..MessageFilter::default()
    };
    assert_eq!(s.message_counts_by_node(&only_errors).unwrap().len(), 3);
}

/// `messages_on` : la page de `messages` lue sur la voie donnée (export du rapport, voie des
/// analyses), sans toucher à la voie des requêtes.
#[test]
fn messages_on_reads_the_same_page_on_the_given_lane() {
    let (_w, s) = store();
    push_all(&s, (0..10).map(|i| cc(0x100, i * 188)));
    let f = MessageFilter::default();
    let query = s.lane_reads(ma_store::ReadLane::Query);
    let analysis = s.lane_reads(ma_store::ReadLane::Analysis);
    let on = s
        .messages_on(ma_store::ReadLane::Analysis, &f, PageFrom::After(2), 4)
        .unwrap();
    assert_eq!(s.lane_reads(ma_store::ReadLane::Query), query);
    assert_eq!(s.lane_reads(ma_store::ReadLane::Analysis), analysis + 1);
    assert_eq!(on, s.messages(&f, PageFrom::After(2), 4).unwrap());
    assert_eq!(on.len(), 4);
    assert!(on.iter().all(|m| m.seq > 2));
}

/// Décision du porteur (2026-12-22, M8b Tâche 0b) : un paramètre texte qui cite une URL à
/// identifiants est gardé tel quel (rapport, export), identifiants et chaîne de requête compris.
#[test]
fn stored_text_params_keep_url_userinfo() {
    const NET: MsgDef = MsgDef {
        id: "net-status",
        params: &["url", "detail"],
    };
    let (_w, s) = store();
    push_all(
        &s,
        [Message::new(&NET, Severity::Error, Family::Hls, "net")
            .param(
                "url",
                Param::Text("https://user:s3cr3t@h.example/k?token=t0k".into()),
            )
            .param("detail", Param::Text("GET //user:s3cr3t@h/x".into()))],
    );
    let got = all(&s, &MessageFilter::default());
    assert_eq!(got.len(), 1);
    let text = |name: &str| {
        got[0]
            .params
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| format!("{v:?}"))
            .unwrap()
    };
    assert!(
        text("url").contains("https://user:s3cr3t@h.example/k?token=t0k"),
        "{:?}",
        got[0]
    );
    assert!(
        text("detail").contains("GET //user:s3cr3t@h/x"),
        "{:?}",
        got[0]
    );
}
