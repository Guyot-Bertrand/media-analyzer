//! Oracles sur le corpus (Tâche 13, TS.ORACLE.01) : chaque défaut injecté est trouvé à sa
//! position, sans occurrence absente du manifeste ; aucune occurrence sur les TS propres, sauf
//! écart consigné (`[[file.tr_gap]]`) ; contre-vérification `TSDuck` sur tout le corpus non `big`
//! pour 1.4, 2.1, 2.3a, 2.3b, 2.4, 2.5 et les débits, tout écart étant consigné avec sa
//! justification (`[[file.tsduck_gap]]`). `tr_flood` (M6a, défauts en masse) est à part : nombre
//! d'occurrences du manifeste et accord avec `TSDuck`, analysé sans sourdine.
//!
//! L'analyse est celle de l'ouverture d'un fichier par `ma-open` (`TransportAnalysis`, deux
//! greffons lancés avec l'indexation : `Launch::WithIndex`, explicite depuis que les réglages par
//! défaut les lancent à la demande, 09 §1) ; `ma-open`
//! dépendant de cette crate, la séquence de `TsReader` est reprise ici (`prepare`, indexation
//! observée, `attach`).

// Positions, tailles et compteurs de tests : bornés par construction.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ma_core::{Cause, CauseKind, Family, Indicator, IndicatorState, Param, Severity};
use ma_store::{
    BitrateStats, MessageFilter, PageFrom, ReadLane, RunKind, RunStatus, Store, StoreOptions,
    StoredMessage, TrStateRow, Workspace,
};
use ma_testkit::{
    CorpusEntry, Expected, Gap, TsduckPcr, all, corpus_file, manifest, tsduck_continuity,
    tsduck_pcrextract, tsduck_pcrverify, tsduck_pid_mean_rates, tsduck_pid_stats,
};
use ma_tr101290::{AnalysisOptions, Launch, TransportAnalysis};
use ma_ts::{FrameLookup, PacketFormat, TsFile, probe};

/// Borne des attentes de fin (jamais atteinte sur une machine saine).
const IDLE: Duration = Duration::from_secs(300);
/// Ticks de 27 MHz par milliseconde.
const MS: i64 = 27_000;
/// Seuils de la norme (valeurs par défaut de `TrConfig`) : 2.3a 40 ms, 2.3b 100 ms, 2.4 500 ns,
/// 2.5 700 ms.
const PCR_REPETITION: i64 = 40 * MS;
const PCR_DISCONTINUITY: i64 = 100 * MS;
const PCR_ACCURACY_NS: u32 = 500;
const PTS_REPETITION: i64 = 700 * MS;
/// Bouclage du PCR (33 bits de base × 300).
const PCR_WRAP: i64 = (1 << 33) * 300;

// ------------------------------------------------------------------ analyse d'un fichier

/// Résultats de l'analyse d'ouverture d'un fichier du corpus.
struct Analysis {
    /// Occurrences (messages TR 101 290 hors informations) de l'analyse TR courante.
    occurrences: Vec<StoredMessage>,
    /// Informations (gravité `Info`).
    infos: Vec<StoredMessage>,
    states: Vec<TrStateRow>,
    rates: BitrateStats,
    ta: Arc<TransportAnalysis>,
    file: TsFile,
    format: PacketFormat,
}

/// Code de la cause : indicateur ou « loss ».
fn cause_code(c: Cause) -> &'static str {
    match c.kind {
        CauseKind::Indicator(i) => i.code(),
        CauseKind::TransportLoss => "loss",
    }
}

fn temp_store(options: StoreOptions) -> Arc<Store> {
    Arc::new(Workspace::temporary().unwrap())
        .create_store(options)
        .unwrap()
}

/// Ouvre `name` comme `ma-open` (analyses d'ouverture greffées sur l'indexation) et relève les
/// résultats.
fn analyze(name: &str) -> Analysis {
    analyze_path(&corpus_file(name), name)
}

/// [`analyze_path`] sans sourdine des messages répétés (`tr_flood`).
fn analyze_unmuted(name: &str) -> Analysis {
    let options = StoreOptions {
        mute_after: None,
        ..StoreOptions::default()
    };
    analyze_with(&corpus_file(name), name, options)
}

/// [`analyze`] d'un fichier quelconque (`name` : libellé des messages d'échec).
fn analyze_path(path: &Path, name: &str) -> Analysis {
    analyze_with(path, name, StoreOptions::default())
}

/// [`analyze_path`] avec les options de la base.
fn analyze_with(path: &Path, name: &str, options: StoreOptions) -> Analysis {
    let (src, format, start) = probe(path).unwrap();
    let len = std::fs::metadata(path).unwrap().len();
    let store = temp_store(options);
    let (ta, observers) = TransportAnalysis::prepare(
        Arc::clone(&store),
        format,
        start,
        len,
        AnalysisOptions {
            tr: Launch::WithIndex,
            bitrate: Launch::WithIndex,
            ..AnalysisOptions::default()
        },
    )
    .unwrap();
    let mut file = TsFile::start_observed(src, format, start, Arc::clone(&store), observers);
    ta.attach(Arc::clone(file.index()), file.reader());
    file.join().unwrap();
    assert!(ta.wait_idle(IDLE), "{name} : analyses non terminées");
    for kind in [RunKind::Tr, RunKind::Bitrate] {
        let info = ta.run(kind).unwrap().expect("analyse attendue");
        assert_eq!(info.status, RunStatus::Complete, "{name} : {kind:?}");
    }
    let run = ta.run(RunKind::Tr).unwrap().unwrap().run;
    let (infos, occurrences) = tr_messages(&store, run)
        .into_iter()
        .partition(|m| m.severity == Severity::Info);
    Analysis {
        occurrences,
        infos,
        states: ta.states().unwrap(),
        rates: ta.bitrate_stats(Duration::from_secs(1)).unwrap(),
        ta,
        file,
        format,
    }
}

fn tr_messages(store: &Store, run: ma_store::RunId) -> Vec<StoredMessage> {
    let f = MessageFilter {
        families: vec![Family::Tr101290],
        ..MessageFilter::default()
    };
    let mut out = Vec::new();
    let mut from = PageFrom::Start;
    loop {
        let page = store.messages(&f, from, 1_000).unwrap();
        let Some(last) = page.last() else { break };
        from = PageFrom::After(last.seq);
        out.extend(page.into_iter().filter(|m| m.run == run));
    }
    out
}

/// Code de l'indicateur d'une occurrence, d'après son identifiant.
fn code_of(id: &str) -> &'static str {
    match id {
        "tr-sync-loss" => "1.1",
        "tr-sync-byte" | "tr-sync-offgrid" => "1.2",
        "tr-pat-interval" | "tr-pat-table-id" | "tr-pat-scrambled" => "1.3",
        "tr-cc-error" | "tr-cc-duplicate" => "1.4",
        "tr-pmt-interval" | "tr-pmt-scrambled" => "1.5",
        "tr-pid-missing" => "1.6",
        "tr-transport-error" => "2.1",
        "tr-crc" => "2.2",
        "tr-pcr-repetition" => "2.3a",
        "tr-pcr-discontinuity" => "2.3b",
        "tr-pcr-accuracy" => "2.4",
        "tr-pts-repetition" | "tr-pts-absent" => "2.5",
        "tr-cat-missing" | "tr-cat-table-id" => "2.6",
        other => panic!("occurrence d'identifiant inconnu : {other}"),
    }
}

fn uint(m: &StoredMessage, name: &str) -> Option<u64> {
    m.params
        .iter()
        .find(|(k, _)| k == name)
        .and_then(|(_, v)| match v {
            Param::UInt(x) => Some(*x),
            _ => None,
        })
}

/// Occurrence ramenée aux champs d'un attendu du manifeste.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Occ {
    ind: &'static str,
    pid: Option<u16>,
    packet: u64,
    since: Option<u64>,
    cause: Option<(String, u64)>,
}

impl std::fmt::Display for Occ {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} paquet {}", self.ind, self.packet)?;
        if let Some(p) = self.pid {
            write!(f, " PID {p:#06x}")?;
        }
        if let Some(s) = self.since {
            write!(f, " depuis {s}")?;
        }
        if let Some((c, p)) = &self.cause {
            write!(f, " cause {c}@{p}")?;
        }
        Ok(())
    }
}

fn occ(m: &StoredMessage) -> Occ {
    Occ {
        ind: code_of(&m.id),
        pid: m.pid,
        packet: m.packet.expect("occurrence sans numéro de paquet"),
        since: uint(m, "since_packet"),
        cause: m.cause.map(|c| (cause_code(c).to_owned(), c.packet)),
    }
}

fn expected(x: &Expected) -> Occ {
    let ind = Indicator::from_code(&x.ind)
        .unwrap_or_else(|| panic!("indicateur inconnu au manifeste : {}", x.ind))
        .code();
    Occ {
        ind,
        pid: x.pid,
        packet: x.packet,
        since: x.since,
        cause: x.cause_parts().map(|(c, p)| (c.to_owned(), p)),
    }
}

/// Un attendu et une occurrence se correspondent : même code, même PID, même paquet (±2 pour un
/// indicateur à intervalle, D6 : le premier paquet hors seuil dépend de l'arrondi du débit
/// estimé), même `since_packet` et même cause.
fn matches(want: &Occ, got: &Occ) -> bool {
    let near = if want.since.is_some() {
        want.packet.abs_diff(got.packet) <= 2
    } else {
        want.packet == got.packet
    };
    want.ind == got.ind
        && want.pid == got.pid
        && near
        && want.since == got.since
        && want.cause == got.cause
}

/// Écarts entre attendus et occurrences : (manquants, en trop), appariés un à un.
fn diff(want: &[Occ], got: &[Occ]) -> (Vec<Occ>, Vec<Occ>) {
    let mut extra: Vec<Occ> = got.to_vec();
    let mut missing = Vec::new();
    for w in want {
        match extra.iter().position(|g| matches(w, g)) {
            Some(k) => {
                extra.remove(k);
            }
            None => missing.push(w.clone()),
        }
    }
    (missing, extra)
}

/// Le gap couvre l'occurrence (indicateur `ind`, PID, paquet) : « * » vaut tout indicateur ; un
/// PID ou un paquet absent vaut tous.
fn covers(g: &Gap, ind: &str, pid: Option<u16>, packet: Option<u64>) -> bool {
    (g.ind == "*" || g.ind == ind)
        && g.pid.is_none_or(|p| pid == Some(p))
        && g.packet.is_none_or(|p| packet == Some(p))
}

/// Écart consigné « fichier entier » (`ind = "*"`, sans PID ni paquet) : `TSDuck` ne lit pas ce
/// fichier jusqu'au bout, aucune contre-vérification n'est possible.
fn whole_file_gap(e: &CorpusEntry) -> Option<&Gap> {
    e.tsduck_gaps()
        .iter()
        .find(|g| g.ind == "*" && g.pid.is_none() && g.packet.is_none())
}

// ------------------------------------------------------------------ sélection du corpus

/// TS du corpus (hors ES bruts et fichiers `big`).
fn ts_corpus() -> Vec<&'static CorpusEntry> {
    all()
        .iter()
        .filter(|e| !e.big && Path::new(&e.file).extension().is_some_and(|x| x == "ts"))
        .collect()
}

/// `tr_flood` : ses 1.4 dépassent la sourdine de la base par défaut (1.4 face à `TSDuck` et
/// corpus propre faussés) ; vérifié à part par [`flood_counts_equal_the_manifest_and_tsduck`].
fn not_flood(e: &'static CorpusEntry) -> bool {
    !e.has("tr_flood")
}

/// TS dans le périmètre de TR 101 290 (hors TTS, dont tous les indicateurs sont « non
/// évaluables » par construction).
fn tr_corpus() -> Vec<&'static CorpusEntry> {
    ts_corpus()
        .into_iter()
        .filter(|e| !e.has("packet_tts"))
        .collect()
}

/// Fichier lu par `TSDuck` : le fichier du corpus, ou sa copie en paquets de 188 octets pour les
/// paquets de 208 octets (`TSDuck` 3.45 ne les lit pas ; les numéros de paquet sont conservés).
struct TsduckInput {
    path: PathBuf,
    temp: bool,
}

impl TsduckInput {
    fn new(name: &str) -> TsduckInput {
        let path = corpus_file(name);
        let (_, format, start) = probe(&path).unwrap();
        if format != PacketFormat::Ts208 {
            return TsduckInput { path, temp: false };
        }
        let data = std::fs::read(&path).unwrap();
        let out: Vec<u8> = data[start as usize..]
            .chunks_exact(format.size())
            .flat_map(|c| c[..188].iter().copied())
            .collect();
        let dst = std::env::temp_dir().join(format!(
            "ma-oracle-188-{name}-{}-{:?}.ts",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::write(&dst, out).unwrap();
        TsduckInput {
            path: dst,
            temp: true,
        }
    }
}

impl Drop for TsduckInput {
    fn drop(&mut self) {
        if self.temp {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Comparaison d'un indicateur à `TSDuck` sur le corpus : pour chaque fichier, l'ensemble de
/// l'analyseur et celui de `TSDuck` (clés (PID, paquet)) ; tout écart non couvert par un
/// `[[file.tsduck_gap]]` de l'indicateur est rapporté. Un gap qui ne couvre aucun écart est
/// rapporté aussi : le manifeste reste exact.
fn compare_to_tsduck(
    ind: &str,
    files: &[&'static CorpusEntry],
    sets: impl Fn(&CorpusEntry, &Path) -> (BTreeSet<(u16, u64)>, BTreeSet<(u16, u64)>),
) {
    let report = tsduck_report(ind, files, sets);
    assert!(report.is_empty(), "{report}");
}

/// Rapport de [`compare_to_tsduck`] (vide : accord).
fn tsduck_report(
    ind: &str,
    files: &[&'static CorpusEntry],
    sets: impl Fn(&CorpusEntry, &Path) -> (BTreeSet<(u16, u64)>, BTreeSet<(u16, u64)>),
) -> String {
    let mut report = String::new();
    let mut compared = 0;
    for e in files {
        if let Some(g) = whole_file_gap(e) {
            eprintln!(
                "{} : contre-vérification TSDuck non faite ({})",
                e.name, g.reason
            );
            continue;
        }
        let input = TsduckInput::new(&e.name);
        let (ours, theirs) = sets(e, &input.path);
        compared += 1;
        let gaps: Vec<&Gap> = e
            .tsduck_gaps()
            .iter()
            .filter(|g| g.ind == ind || g.ind == "*")
            .collect();
        let mut used = vec![false; gaps.len()];
        for (side, set, other) in [
            ("analyseur seul", &ours, &theirs),
            ("TSDuck seul", &theirs, &ours),
        ] {
            for &(pid, packet) in set.difference(other) {
                match gaps
                    .iter()
                    .position(|g| covers(g, ind, Some(pid), Some(packet)))
                {
                    Some(k) => used[k] = true,
                    None => {
                        let _ = writeln!(
                            report,
                            "{} : {ind} PID {pid:#06x} paquet {packet} : {side}",
                            e.name
                        );
                    }
                }
            }
        }
        for (g, u) in gaps.iter().zip(&used) {
            if !u {
                let _ = writeln!(report, "{} : gap {ind} sans écart : {g:?}", e.name);
            }
        }
    }
    assert!(compared > 0, "{ind} : aucun fichier comparé");
    if report.is_empty() {
        report
    } else {
        format!("{ind} face à TSDuck :\n{report}")
    }
}

/// Occurrences de l'indicateur `code` : (PID, paquet).
fn occ_keys(a: &Analysis, code: &str) -> BTreeSet<(u16, u64)> {
    a.occurrences
        .iter()
        .map(occ)
        .filter(|o| o.ind == code)
        .map(|o| (o.pid.expect("occurrence sans PID"), o.packet))
        .collect()
}

/// Occurrences à intervalle de `code` : (PID, `since_packet`).
fn since_keys(a: &Analysis, code: &str) -> BTreeSet<(u16, u64)> {
    a.occurrences
        .iter()
        .map(occ)
        .filter(|o| o.ind == code)
        .map(|o| {
            (
                o.pid.expect("occurrence sans PID"),
                o.since.expect("occurrence sans since_packet"),
            )
        })
        .collect()
}

/// Base de temps reconstruite depuis les PCR de `pcrextract`, indépendamment de l'horloge de
/// l'analyseur : l'instant d'un octet est celui que lui donnent les PCR (ISO/IEC 13818-1
/// §2.4.2.2 : valeur du PCR au paquet qui le porte, interpolation linéaire entre deux PCR) sur le
/// PID de référence (le premier qui porte un PCR, comme l'horloge d'arrivée). Un intervalle
/// invalide de ce PID (ΔPCR ≤ 0 ou > 100 ms : saut, recul) compte au débit médian des intervalles
/// valides, comme dans l'analyseur : un PCR faux ne déplace pas la base de temps.
///
/// `start` : premier paquet doté d'une arrivée dans l'analyseur (deux intervalles valides du PID
/// de référence, plan M3 « Horloge d'arrivée ») ; avant lui, aucun indicateur à intervalle n'est
/// évaluable (Review Focus 1), et un compteur armé avant lui part de lui.
struct TimeBase {
    /// (paquet, instant en ticks) des PCR du PID de référence.
    points: Vec<(u64, f64)>,
    /// Ticks par paquet (médiane des intervalles valides) : intervalles invalides et instants
    /// avant le premier PCR.
    tpp: f64,
    /// Ticks par paquet, débit médian des 15 derniers intervalles valides du PID de référence :
    /// après le dernier PCR, aucun PCR ne date les octets (ISO/IEC 13818-1 §2.4.2.2) ; ils sont
    /// extrapolés à ce débit, la convention de l'horloge d'arrivée.
    tail_tpp: f64,
    start: u64,
}

impl TimeBase {
    fn new(rows: &[TsduckPcr]) -> TimeBase {
        let pcrs: Vec<(u16, u64, i64)> = rows
            .iter()
            .filter_map(|r| r.pcr.map(|v| (r.pid, r.packet, v as i64)))
            .collect();
        // Débit médian (ticks par paquet) des intervalles valides de tous les PID.
        let mut last: BTreeMap<u16, (u64, i64)> = BTreeMap::new();
        let mut rates: Vec<f64> = Vec::new();
        for &(pid, packet, v) in &pcrs {
            if let Some((p0, v0)) = last.insert(pid, (packet, v)) {
                let d = wrapped(v - v0, PCR_WRAP);
                if d > 0 && d <= PCR_DISCONTINUITY && packet > p0 {
                    rates.push(d as f64 / (packet - p0) as f64);
                }
            }
        }
        assert!(
            !rates.is_empty(),
            "pcrextract : aucun intervalle de PCR valide"
        );
        rates.sort_by(f64::total_cmp);
        let tpp = rates[rates.len() / 2];
        let reference = pcrs.first().expect("pcrextract : aucun PCR").0;
        let mut points: Vec<(u64, f64)> = Vec::new();
        let mut prev: Option<(u64, i64)> = None;
        let mut recent: VecDeque<f64> = VecDeque::new();
        for &(pid, packet, v) in pcrs.iter().filter(|x| x.0 == reference) {
            let t = match (prev, points.last()) {
                (Some((p0, v0)), Some(&(_, t0))) => {
                    let d = wrapped(v - v0, PCR_WRAP);
                    if d > 0 && d <= PCR_DISCONTINUITY && packet > p0 {
                        if recent.len() == 15 {
                            recent.pop_front();
                        }
                        recent.push_back(d as f64 / (packet - p0) as f64);
                        t0 + d as f64
                    } else {
                        t0 + (packet - p0) as f64 * tpp
                    }
                }
                _ => 0.0,
            };
            debug_assert_eq!(pid, reference);
            points.push((packet, t));
            prev = Some((packet, v));
        }
        // Début de l'arrivée de l'analyseur : son horloge nourrie des mêmes PCR.
        let mut clock = ma_ts::ArrivalClock::new();
        let start = pcrs
            .iter()
            .find_map(|&(pid, packet, v)| {
                let v = v as u64;
                let pcr = ma_core::Pcr {
                    base: v / 300,
                    ext: (v % 300) as u16,
                };
                clock.see(pid, packet * 188, pcr, false);
                clock.arrival(packet * 188).map(|_| packet)
            })
            .unwrap_or(u64::MAX);
        // Comme l'horloge : moyenne de deux intervalles, médiane basse au-delà.
        let tail_tpp = match recent.len() {
            0 => tpp,
            1 | 2 => recent.iter().sum::<f64>() / recent.len() as f64,
            n => {
                let mut v: Vec<f64> = recent.into_iter().collect();
                v.sort_by(f64::total_cmp);
                v[(n - 1) / 2]
            }
        };
        TimeBase {
            points,
            tpp,
            tail_tpp,
            start,
        }
    }

    /// Instant du paquet `p` (ticks).
    fn at(&self, p: u64) -> f64 {
        let k = self.points.partition_point(|x| x.0 <= p);
        if k == 0 {
            let (p0, t0) = self.points[0];
            return t0 - (p0 - p) as f64 * self.tpp;
        }
        let (p0, t0) = self.points[k - 1];
        match self.points.get(k) {
            Some(&(p1, t1)) => t0 + (t1 - t0) * (p - p0) as f64 / (p1 - p0) as f64,
            None => t0 + (p - p0) as f64 * self.tail_tpp,
        }
    }

    /// Événements d'intervalle recalculés : (PID, paquet du dernier événement) que ne suit aucun
    /// autre événement du PID (ni la fin du fichier, `last` = dernier paquet) avant plus de
    /// `limit` ticks. Un compteur armé avant `start` part de `start` ; rien n'est jugé avant.
    /// `own_clock` (PCR) : un intervalle valide du PID (0 < ΔPCR ≤ 100 ms) se mesure en ΔPCR, le
    /// temps du programme de ce PID (TR 101 290 2.3a, « intervalle entre deux valeurs de PCR
    /// consécutives ») ; les autres en temps de la base.
    fn late(
        &self,
        events: &BTreeMap<u16, Vec<(u64, i64)>>,
        limit: i64,
        last: u64,
        own_clock: bool,
    ) -> BTreeSet<(u16, u64)> {
        let mut out = BTreeSet::new();
        for (&pid, list) in events {
            let nexts = list
                .iter()
                .skip(1)
                .map(|&(p, v)| (p, Some(v)))
                .chain([(last, None)]);
            for (&(p0, v0), (p1, v1)) in list.iter().zip(nexts) {
                if p1 < self.start {
                    continue;
                }
                let own = v1
                    .filter(|_| own_clock)
                    .map(|v1| wrapped(v1 - v0, PCR_WRAP))
                    .filter(|&d| d > 0 && d <= PCR_DISCONTINUITY && p1 > p0);
                let interval = match own {
                    Some(d) => d as f64,
                    None => self.at(p1) - self.at(p0.max(self.start)),
                };
                if interval > limit as f64 {
                    out.insert((pid, p0));
                }
            }
        }
        out
    }
}

/// Paquets (dans l'ordre) portant un PCR, ou un PTS, de chaque PID.
fn by_pid(rows: &[TsduckPcr], pts: bool) -> BTreeMap<u16, Vec<(u64, i64)>> {
    let mut m: BTreeMap<u16, Vec<(u64, i64)>> = BTreeMap::new();
    for r in rows {
        let v = if pts { r.pts } else { r.pcr };
        if let Some(v) = v {
            m.entry(r.pid).or_default().push((r.packet, v as i64));
        }
    }
    m
}

/// Écart signé ramené au plus court sur un compteur qui boucle à `wrap`.
fn wrapped(d: i64, wrap: i64) -> i64 {
    if d > wrap / 2 {
        d - wrap
    } else if d < -wrap / 2 {
        d + wrap
    } else {
        d
    }
}

fn packets_of(a: &Analysis) -> u64 {
    a.file.reader().len() / a.format.size() as u64
}

// ------------------------------------------------------------------ attendus du manifeste

/// TS.ORACLE.01 : sur chaque fichier à défauts injectés, les occurrences sont exactement les
/// attendus du manifeste (aucun manquant, aucun en trop), causes comprises.
#[ma_trace::covers("TS.ORACLE.01")]
#[test]
fn injected_defects_are_found_at_their_positions() {
    let files: Vec<_> = all().iter().filter(|e| e.has("tr_injected")).collect();
    assert_eq!(files.len(), 9);
    let mut report = String::new();
    for e in files {
        assert!(!e.expect().is_empty(), "{} : aucun attendu", e.name);
        let a = analyze(&e.name);
        let got: Vec<Occ> = a.occurrences.iter().map(occ).collect();
        let want: Vec<Occ> = e.expect().iter().map(expected).collect();
        let (missing, extra) = diff(&want, &got);
        for m in &missing {
            let _ = writeln!(report, "{} : manquant : {m}", e.name);
        }
        for x in &extra {
            let _ = writeln!(report, "{} : en trop : {x}", e.name);
        }
    }
    assert!(report.is_empty(), "écarts au manifeste :\n{report}");
}

/// TS.ORACLE.01 : `tr_flood` (défauts de continuité en masse), analysé sans sourdine, a
/// exactement le nombre d'occurrences du manifeste par indicateur, et ses 1.4 sont ceux de
/// `tsp -P continuity` (même paquet, même PID).
#[ma_trace::covers("TS.ORACLE.01")]
#[test]
fn flood_counts_equal_the_manifest_and_tsduck() {
    // `tr_flood_5m` (`big`, banc de mesure du rapport à 5 M de messages) n'est pas généré ici.
    let files: Vec<_> = all()
        .iter()
        .filter(|e| e.has("tr_flood") && !e.big)
        .collect();
    assert_eq!(files.len(), 1);
    for e in files {
        let a = analyze_unmuted(&e.name);
        let mut got: BTreeMap<String, u64> = BTreeMap::new();
        for o in a.occurrences.iter().map(occ) {
            *got.entry(o.ind.to_owned()).or_default() += 1;
        }
        assert_eq!(&got, e.expect_counts(), "{}", e.name);
        let theirs: BTreeSet<(u16, u64)> = tsduck_continuity(&corpus_file(&e.name))
            .into_iter()
            .map(|t| (t.pid, t.packet))
            .collect();
        assert!(
            occ_keys(&a, "1.4") == theirs,
            "{} : 1.4 face à TSDuck",
            e.name
        );
    }
}

/// TS.ORACLE.01 : aucune occurrence sur les TS propres du corpus (hors `tr_injected`, `big` et
/// TTS), sauf `[[file.tr_gap]]` ; 2.4 « correct » sur `ts_ref` et `ts_tr` (CBR), « non
/// évaluable » sur `h264_720p_closed` (débit variable).
#[ma_trace::covers("TS.ORACLE.01")]
#[test]
fn clean_corpus_has_no_occurrence() {
    let files: Vec<_> = tr_corpus()
        .into_iter()
        .filter(|e| !e.has("tr_injected"))
        .filter(|e| not_flood(e))
        .collect();
    assert!(files.len() >= 20, "{}", files.len());
    let mut report = String::new();
    for e in &files {
        let a = analyze(&e.name);
        let mut used = vec![false; e.tr_gaps().len()];
        for o in a.occurrences.iter().map(occ) {
            match e
                .tr_gaps()
                .iter()
                .position(|g| covers(g, o.ind, o.pid, Some(o.packet)))
            {
                Some(k) => used[k] = true,
                None => {
                    let _ = writeln!(report, "{} : {o}", e.name);
                }
            }
        }
        // Un écart consigné qui ne couvre plus aucune occurrence est périmé.
        for (g, u) in e.tr_gaps().iter().zip(&used) {
            if !u {
                let _ = writeln!(report, "{} : tr_gap sans occurrence : {g:?}", e.name);
            }
        }
        let accuracy: Vec<IndicatorState> = a
            .states
            .iter()
            .filter(|s| s.indicator == Indicator::PcrAccuracy)
            .map(|s| s.state)
            .collect();
        let want = match e.name.as_str() {
            "ts_ref" | "ts_tr" => Some(IndicatorState::Correct),
            "h264_720p_closed" => Some(IndicatorState::NotEvaluable),
            _ => None,
        };
        if let Some(w) = want {
            assert!(
                !accuracy.is_empty() && accuracy.iter().all(|&s| s == w),
                "{} : 2.4 {accuracy:?} au lieu de {w:?}",
                e.name
            );
        }
    }
    assert!(
        report.is_empty(),
        "occurrences sur le corpus propre :\n{report}"
    );
}

// ------------------------------------------------------------------ contre-vérification TSDuck

/// 1.4 ⇔ `tsp -P continuity` (même paquet, même PID).
#[ma_trace::covers("TS.ORACLE.01")]
#[test]
fn continuity_matches_tsduck() {
    let files: Vec<_> = tr_corpus().into_iter().filter(|e| not_flood(e)).collect();
    compare_to_tsduck("1.4", &files, |e, path| {
        let a = analyze(&e.name);
        let theirs = tsduck_continuity(path)
            .into_iter()
            .map(|t| (t.pid, t.packet))
            .collect();
        (occ_keys(&a, "1.4"), theirs)
    });
}

/// 2.1 ⇔ paquets invalides par PID de `tsduck_pid_stats` (TEI ; `filter --valid` compte aussi
/// les octets de synchro faux). Clés (PID, nombre).
#[ma_trace::covers("TS.ORACLE.01")]
#[test]
fn tei_matches_tsanalyze() {
    compare_to_tsduck("2.1", &tr_corpus(), |e, path| {
        let a = analyze(&e.name);
        let mut ours: BTreeMap<u16, u64> = BTreeMap::new();
        for (pid, _) in occ_keys(&a, "2.1") {
            *ours.entry(pid).or_default() += 1;
        }
        let theirs = tsduck_pid_stats(path)
            .into_iter()
            .filter(|s| s.2 > 0)
            .map(|s| (s.0, s.2))
            .collect();
        (ours.into_iter().collect(), theirs)
    });
}

/// 2.3a et 2.3b ⇔ PCR de `pcrextract` : 2.3a pour chaque PCR suivi d'aucun autre du PID pendant
/// plus de 40 ms d'arrivée (clés (PID, `since_packet`)) ; 2.3b pour chaque PCR à moins de 0 ou à
/// plus de 100 ms du précédent du PID (clés (PID, paquet)).
#[ma_trace::covers("TS.ORACLE.01")]
#[test]
fn pcr_intervals_match_pcrextract() {
    let files = tr_corpus();
    let repetition = tsduck_report("2.3a", &files, |e, path| {
        let a = analyze(&e.name);
        let rows = tsduck_pcrextract(path);
        let theirs = TimeBase::new(&rows).late(
            &by_pid(&rows, false),
            PCR_REPETITION,
            packets_of(&a) - 1,
            true,
        );
        (since_keys(&a, "2.3a"), theirs)
    });
    let discontinuity = tsduck_report("2.3b", &files, |e, path| {
        let a = analyze(&e.name);
        let mut theirs = BTreeSet::new();
        for (pid, list) in by_pid(&tsduck_pcrextract(path), false) {
            for w in list.windows(2) {
                let d = wrapped(w[1].1 - w[0].1, PCR_WRAP);
                if !(0..=PCR_DISCONTINUITY).contains(&d) {
                    theirs.insert((pid, w[1].0));
                }
            }
        }
        (occ_keys(&a, "2.3b"), theirs)
    });
    assert!(
        repetition.is_empty() && discontinuity.is_empty(),
        "{repetition}{discontinuity}"
    );
}

/// 2.4 ⇔ `pcrverify` à 500 ns, sur les fichiers CBR (`muxrate`) seulement.
#[ma_trace::covers("TS.ORACLE.01")]
#[test]
fn pcr_accuracy_matches_pcrverify() {
    let files: Vec<_> = tr_corpus()
        .into_iter()
        .filter(|e| e.muxrate().is_some())
        .collect();
    assert!(files.len() >= 10, "{}", files.len());
    compare_to_tsduck("2.4", &files, |e, path| {
        let a = analyze(&e.name);
        let theirs = tsduck_pcrverify(path, PCR_ACCURACY_NS)
            .into_iter()
            .map(|t| (t.pid, t.packet))
            .collect();
        (occ_keys(&a, "2.4"), theirs)
    });
}

/// 2.5 ⇔ PTS de `pcrextract` : chaque PTS suivi d'aucun autre du PID pendant plus de 700 ms
/// d'arrivée (clés (PID, `since_packet`)).
#[ma_trace::covers("TS.ORACLE.01")]
#[test]
fn pts_intervals_match_pcrextract() {
    compare_to_tsduck("2.5", &tr_corpus(), |e, path| {
        let a = analyze(&e.name);
        let rows = tsduck_pcrextract(path);
        let theirs = TimeBase::new(&rows).late(
            &by_pid(&rows, true),
            PTS_REPETITION,
            packets_of(&a) - 1,
            false,
        );
        (since_keys(&a, "2.5"), theirs)
    });
}

/// Débits ⇔ `TSDuck` : mêmes PID, débit moyen de chaque PID à 1 % (ou 2 kb/s) de celui que donnent
/// les données de `TSDuck` selon la norme ([`tsduck_pid_mean_rates`] : part en paquets de
/// `tsanalyze` × paquets / durée en PCR de `pcrextract`, ISO/IEC 13818-1 §2.4.2.2). Le débit de
/// `tsanalyze` lui-même est la moyenne non pondérée des débits des intervalles de PCR, biaisée sur
/// un VBR (voir `ma-testkit`). Le débit du multiplex est pris sur l'étendue que mesure
/// l'analyseur, selon **notre convention d'horloge** : du début de la base de temps (`start`, deux
/// intervalles valides du PID de référence) au dernier paquet, les octets qui suivent le dernier
/// PCR étant extrapolés au débit du dernier intervalle valide (la norme ne les date pas). Clés
/// (PID, débit en kb/s arrondi) quand l'écart dépasse la tolérance ; un PID déclaré sans paquet
/// (absent de l'analyseur) vaut 0.
#[ma_trace::covers("TS.ORACLE.01")]
#[test]
fn bitrates_match_tsanalyze() {
    compare_to_tsduck("débit", &ts_corpus(), |e, path| {
        let a = analyze(&e.name);
        // Débit du multiplex sur l'étendue mesurée par l'analyseur (C6 : du premier paquet doté
        // d'une arrivée au dernier paquet), en temps des PCR de `pcrextract` ; parts de
        // `tsanalyze`.
        let shares = tsduck_pid_mean_rates(path);
        let sum: f64 = shares.iter().map(|o| o.1).sum();
        let rows = tsduck_pcrextract(path);
        let tb = TimeBase::new(&rows);
        let last = packets_of(&a) - 1;
        let mux = (last - tb.start) as f64 * 1504.0 * 27e6 / (tb.at(last) - tb.at(tb.start));
        let oracle: Vec<(u16, f64)> = shares
            .iter()
            .map(|&(pid, r)| (pid, r / sum * mux))
            .collect();
        let (mut ours, mut theirs) = (BTreeSet::new(), BTreeSet::new());
        let close = |got: f64, want: f64| {
            let d = (got - want).abs();
            d * 100.0 <= want || d <= 2_000.0
        };
        for p in &a.rates.pids {
            let want = oracle.iter().find(|o| o.0 == p.pid).map(|o| o.1);
            let got = p.mean_bps.unwrap_or(f64::NAN);
            if want.is_none_or(|w| !close(got, w)) {
                ours.insert((p.pid, (got / 1000.0).round() as u64));
            }
        }
        for o in &oracle {
            let got = match a.rates.pids.iter().find(|p| p.pid == o.0) {
                Some(p) => p.mean_bps,
                None => Some(0.0),
            };
            if got.is_none_or(|g| !close(g, o.1)) {
                theirs.insert((o.0, (o.1 / 1000.0).round() as u64));
            }
        }
        (ours, theirs)
    });
}

// ------------------------------------------------------------------ critères sur fichier réel

/// TS.TR1.SYNC.01 sur `tr_sync` : 3 octets de synchro faux à partir du paquet 1 000 ⇒ 1.1 au
/// paquet 1 002, retour à la normale après 5 paquets corrects (1 007) ; 2 octets faux à partir
/// de 20 000 ⇒ deux 1.2 et aucun 1.1.
#[ma_trace::covers("TS.TR1.SYNC.01")]
#[test]
fn corpus_sync_loss_at_1002() {
    let a = analyze("tr_sync");
    let at = |ind: &str| -> Vec<u64> {
        a.occurrences
            .iter()
            .map(occ)
            .filter(|o| o.ind == ind)
            .map(|o| o.packet)
            .collect()
    };
    assert_eq!(at("1.1"), vec![1_002]);
    let byte = at("1.2");
    assert!(byte.contains(&20_000) && byte.contains(&20_001), "{byte:?}");
    let regained: Vec<_> = a
        .infos
        .iter()
        .filter(|m| m.id == "tr-sync-regained")
        .map(|m| m.packet)
        .collect();
    assert_eq!(regained, vec![Some(1_007)]);
    let sync_loss = a
        .states
        .iter()
        .find(|s| s.indicator == Indicator::SyncLoss)
        .unwrap();
    assert_eq!(sync_loss.state, IndicatorState::Error);
}

/// TS.TR1.CC.01 sur `tr_cc` : le paquet retiré de 0x101 donne un 1.4 « attendu n+1, reçu n+2 »
/// au paquet suivant (5 403), n étant le compteur du dernier paquet reçu ; un doublon simple ne
/// donne rien, un doublon double un 1.4 ; le saut annoncé par `discontinuity_indicator` rien.
#[ma_trace::covers("TS.TR1.CC.01")]
#[test]
fn corpus_cc_loss_reports_expected_and_got() {
    let a = analyze("tr_cc");
    let data = std::fs::read(corpus_file("tr_cc")).unwrap();
    let pkt = |i: u64| &data[i as usize * 188..(i as usize + 1) * 188];
    let pid = |i: u64| u16::from_be_bytes([pkt(i)[1] & 0x1F, pkt(i)[2]]);
    // Dernier paquet de 0x101 reçu avant 5 403.
    let prev = (0..5_403u64).rev().find(|&i| pid(i) == 0x101).unwrap();
    let n = u64::from(pkt(prev)[3] & 0x0F);
    let m = a
        .occurrences
        .iter()
        .find(|m| m.pid == Some(0x101) && m.packet == Some(5_403))
        .expect("1.4 au paquet 5 403");
    assert_eq!(m.id, "tr-cc-error");
    assert_eq!(uint(m, "expected"), Some((n + 1) & 0x0F));
    assert_eq!(uint(m, "got"), Some((n + 2) & 0x0F));
    let cc: BTreeSet<u64> = occ_keys(&a, "1.4").into_iter().map(|k| k.1).collect();
    // Doublon simple (copie en 10 732) : rien ; doublon double : la 3e occurrence (16 060).
    assert!(!cc.iter().any(|p| (10_728..=10_732).contains(p)), "{cc:?}");
    let dup = a
        .occurrences
        .iter()
        .find(|m| m.packet == Some(16_060))
        .expect("1.4 au paquet 16 060");
    assert_eq!(dup.id, "tr-cc-duplicate");
    // Saut de 5 annoncé sur 26 682 : rien sur 0x101 jusqu'à 31 922 (0x100).
    assert!(!cc.iter().any(|p| (21_379..31_922).contains(p)), "{cc:?}");
}

/// Paquet à champ d'adaptation seul portant `discontinuity_indicator` (copie de `tr_cc` : à 15 s,
/// un paquet de 0x101 remplacé par un tel paquet au compteur sauté de 7, les suivants renumérotés
/// d'autant) : ni l'analyseur ni `tsp -P continuity` ne signalent de 1.4 à partir de ce paquet.
#[test]
fn adaptation_only_discontinuity_matches_tsduck() {
    const PID: u16 = 0x101;
    const SKIP: u8 = 7;
    let mut data = std::fs::read(corpus_file("tr_cc")).unwrap();
    assert_eq!(
        data.len() % 188,
        0,
        "tr_cc : paquets de 188 octets attendus"
    );
    let pid_of = |p: &[u8]| u16::from_be_bytes([p[1] & 0x1F, p[2]]);
    let count = data.len() / 188;
    // Premier paquet de 0x101 à charge utile, sans PUSI, passé 15 s (4 Mb/s).
    let from = 15 * 4_000_000 / (188 * 8);
    let at = (from..count)
        .find(|&i| {
            let p = &data[i * 188..(i + 1) * 188];
            pid_of(p) == PID && p[1] & 0x40 == 0 && p[3] & 0x10 != 0
        })
        .expect("paquet de 0x101 après 15 s");
    let p = &mut data[at * 188..(at + 1) * 188];
    let cc = (p[3] & 0x0F).wrapping_add(SKIP) & 0x0F;
    // En-tête gardé (PID, priorité) ; champ d'adaptation seul, discontinuity_indicator, bourrage.
    p[3] = 0x20 | cc;
    p[4] = 183;
    p[5] = 0x80;
    p[6..].fill(0xFF);
    for i in at + 1..count {
        let p = &mut data[i * 188..(i + 1) * 188];
        if pid_of(p) == PID {
            p[3] = (p[3] & 0xF0) | ((p[3] & 0x0F).wrapping_add(SKIP) & 0x0F);
        }
    }
    let path = std::env::temp_dir().join(format!(
        "ma-oracle-afdisc-{}-{:?}.ts",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::write(&path, &data).unwrap();
    let at = at as u64;
    let theirs: BTreeSet<(u16, u64)> = tsduck_continuity(&path)
        .into_iter()
        .filter(|ev| ev.packet >= at)
        .map(|ev| (ev.pid, ev.packet))
        .collect();
    let a = analyze_path(&path, "tr_cc (AF seul à discontinuité)");
    let _ = std::fs::remove_file(&path);
    let ours: BTreeSet<(u16, u64)> = occ_keys(&a, "1.4")
        .into_iter()
        .filter(|k| k.1 >= at)
        .collect();
    assert!(theirs.is_empty(), "TSDuck : {theirs:?}");
    assert_eq!(ours, theirs, "1.4 après le paquet {at}");
}

/// Vue Transport (TS.TR.VIEW.01, filtre par PID), côté moteur : sur chaque PID de `tr_cc`, la
/// première et la dernière occurrence 1.4 du résumé mènent à l'image qui contient leur position
/// (`frame_at` du programme 1, index complet), comme la première de tous les PID ci-dessous.
#[test]
fn cc_errors_of_tr_cc_lead_to_their_frames_on_each_pid() {
    let a = analyze("tr_cc");
    let rows: Vec<_> =
        a.ta.summary(&[])
            .unwrap()
            .into_iter()
            .filter(|s| s.indicator == Indicator::Continuity)
            .collect();
    let pids: BTreeSet<Option<u16>> = rows.iter().map(|r| r.pid).collect();
    assert_eq!(pids, BTreeSet::from([Some(0x100), Some(0x101)]));
    for r in rows {
        for o in [r.first, r.last] {
            let frame = match a
                .file
                .index()
                .frame_at(ReadLane::Query, 1, o.offset, true)
                .unwrap()
            {
                FrameLookup::Frame(k) => Some(k),
                other => panic!("pas d'image à l'offset {} : {other:?}", o.offset),
            };
            assert_eq!(o.decode_idx, frame, "{r:?}");
        }
    }
}

/// Critères reformulés de TS.TR.VIEW.01, NAV.ERR.01 et RPT.NAV.01, côté moteur : le premier 1.4
/// du résumé de `tr_cc` mène à son image (`frame_at` du programme 1 à son offset, sur l'index
/// complet) et se trouve au premier attendu 1.4 du manifeste.
#[test]
fn first_cc_error_of_tr_cc_leads_to_its_frame() {
    let a = analyze("tr_cc");
    let first =
        a.ta.summary(&[])
            .unwrap()
            .into_iter()
            .filter(|s| s.indicator == Indicator::Continuity)
            .map(|s| s.first)
            .min_by_key(|f| f.packet)
            .expect("1.4 au résumé");
    let want = manifest("tr_cc")
        .expect()
        .iter()
        .filter(|x| x.ind == "1.4")
        .map(|x| x.packet)
        .min()
        .unwrap();
    assert_eq!(first.packet, want);
    let frame = match a
        .file
        .index()
        .frame_at(ReadLane::Query, 1, first.offset, true)
        .unwrap()
    {
        FrameLookup::Frame(k) => Some(k),
        other => panic!("pas d'image à l'offset {} : {other:?}", first.offset),
    };
    assert_eq!(first.decode_idx, frame);
}
