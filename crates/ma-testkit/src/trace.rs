//! Oracle `trace_headers` de `FFmpeg` : lecture de sa sortie, découpage d'un flux en unités et
//! comparaison avec les arbres de `ma-bits`.
//!
//! Format réel (`FFmpeg` 6.1, `-loglevel repeat+debug`, stderr ; `repeat` : aucune ligne repliée
//! en « Last message repeated N times ») :
//! - `[trace_headers @ 0x…] Extradata` ouvre les unités du `extradata`, `… Packet: …` les termine ;
//! - `… <titre>` ouvre une unité (`Sequence Parameter Set`, `Slice Header`…) ; en MPEG-2, une
//!   unité `Extension Data` est suivie d'un sous-titre (`Sequence Extension`…) dont les positions
//!   continuent : l'unité porte alors le sous-titre ;
//! - `… <pos> <nom> <bits> = <valeur>` est un champ ; la position compte l'en-tête de NAL ;
//! - les lignes `… nal_unit_type: 7(SPS), …` et celles des autres modules sont ignorées ; la
//!   balise peut suivre une ligne de progression (`size=… [trace_headers @ …] Packet: …`).
//!
//! **Trace coupée par un autre fil** : `FFmpeg` 6.1 lit le flux dans un fil (démultiplexeur et
//! analyseur) et applique `trace_headers` dans un autre ; l'état « préfixe à écrire » de
//! `av_log` est commun aux fils. Un message en deux appels de l'analyseur (fonction manquante :
//! `FMO` puis ` is not implemented…`, flux FMO de la conformité) laisse une ligne ouverte : la
//! ligne de trace écrite entre les deux s'y colle sans sa balise (`[NULL @ …] FMOPacket: 780
//! bytes…`, `[NULL @ …] FMO1   nal_ref_idc …`), puis la suite du message s'écrit plus loin avec
//! son propre préfixe (`[NULL @ …]  is not implemented…`, deux espaces). Mesuré sur `FM1_FT_E`,
//! sortie d'erreur dans un tube (comme [`Command::output`]) : environ une exécution sur deux est
//! coupée. La coupure est **réparée** : le texte perdu après `FMO` est réinjecté comme ligne
//! étiquetée, à sa place, et la suite du message retirée ([`recover_split_trace`]). Une coupure
//! de forme inconnue mais signalée (suite sans tête, tête sans suite) fait relire la trace,
//! [`TRACE_ATTEMPTS`] fois au plus ; une coupure qui ne laisse aucune de ces marques n'est pas
//! vue ici : [`compare_trace`] est le filet (écart de champ, jamais un succès silencieux).

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

use ma_bits::{UnitTree, Value};

/// Champ lu : `name` porte les indices (`offset_for_ref_frame[0]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceField {
    pub pos: u64,
    pub name: String,
    pub bits: u32,
    pub value: i64,
}

/// Unité lue ; `title` est le sous-titre pour une extension MPEG-2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceUnit {
    pub title: String,
    pub extradata: bool,
    pub fields: Vec<TraceField>,
}

const TAG: &str = "[trace_headers @ ";

/// Analyse pure de la sortie d'erreur de `trace_headers`.
#[must_use]
pub fn parse_trace(stderr: &str) -> Vec<TraceUnit> {
    let mut units: Vec<TraceUnit> = Vec::new();
    let mut extradata = false;
    // Une unité `Extension Data` attend son sous-titre.
    let mut want_subtitle = false;
    for line in stderr.lines() {
        let Some(at) = line.find(TAG) else { continue };
        let Some(close) = line[at..].find("] ") else {
            continue;
        };
        let text = line[at + close + 2..].trim();
        if text.is_empty() {
            continue;
        }
        if text == "Extradata" {
            extradata = true;
            continue;
        }
        if text.starts_with("Packet:") {
            extradata = false;
            want_subtitle = false;
            continue;
        }
        if text.starts_with(|c: char| c.is_ascii_digit()) {
            if let (Some(f), Some(u)) = (parse_field(text), units.last_mut()) {
                u.fields.push(f);
            }
            continue;
        }
        if text.starts_with("nal_unit_type:") {
            continue;
        }
        if want_subtitle {
            want_subtitle = false;
            if let Some(u) = units.last_mut() {
                text.clone_into(&mut u.title);
                continue;
            }
        }
        want_subtitle = text == "Extension Data";
        units.push(TraceUnit {
            title: text.to_owned(),
            extradata,
            fields: Vec::new(),
        });
    }
    units
}

fn parse_field(text: &str) -> Option<TraceField> {
    let mut it = text.split_whitespace();
    let pos = it.next()?.parse().ok()?;
    let name = it.next()?.to_owned();
    let bin = it.next()?;
    if it.next()? != "=" || bin.is_empty() || !bin.bytes().all(|b| b == b'0' || b == b'1') {
        return None;
    }
    let raw = it.next()?;
    let value = raw
        .parse::<i64>()
        .or_else(|_| raw.parse::<u64>().map(u64::cast_signed))
        .ok()?;
    Some(TraceField {
        pos,
        name,
        bits: u32::try_from(bin.len()).ok()?,
        value,
    })
}

/// `ffmpeg -loglevel repeat+debug -i <path> -map 0:v:0 -c copy -bsf:v trace_headers -f null -`,
/// sortie d'erreur analysée ; une trace coupée par un autre fil est réparée, ou relue si la
/// coupure n'est pas réparable (voir le module).
///
/// # Panics
/// Si `ffmpeg` est absent, ne peut pas être lancé ou se termine en échec (code de sortie non
/// nul, signal) : le message cite la fin de sa sortie d'erreur.
#[must_use]
pub fn trace_headers(path: &Path) -> Vec<TraceUnit> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-loglevel", "repeat+debug", "-i"])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-c",
            "copy",
            "-bsf:v",
            "trace_headers",
            "-f",
            "null",
            "-",
        ]);
    run_trace(cmd)
}

/// Lignes de la sortie d'erreur citées quand `ffmpeg` échoue.
const STDERR_TAIL: usize = 20;

/// Lancements au plus d'une trace dont la coupure n'est pas réparable (voir le module) : dernier
/// recours, les coupures connues étant réparées sans relance.
pub const TRACE_ATTEMPTS: usize = 32;

/// Suite d'un message coupé : son propre préfixe, puis un espace de trop.
const SPLIT_TAIL: &str = "]  is not implemented";

/// Tête d'un message coupé : la fonction manquante, sans sa suite ; le texte perdu la suit.
const SPLIT_HEAD: &str = "] FMO";

/// Balise des lignes réinjectées (l'adresse du filtre est perdue avec sa balise).
const RECOVERED_TAG: &str = "[trace_headers @ recovered] ";

/// Segments de la sortie d'erreur : lignes, et lignes de progression terminées par `\r`.
fn segments(stderr: &str) -> impl Iterator<Item = &str> {
    stderr.split(['\n', '\r'])
}

/// Texte perdu après la tête d'un message coupé, si `seg` en est une : `FMO is not implemented…`
/// en une ligne est un message entier, pas une tête.
fn split_head(seg: &str) -> Option<&str> {
    let at = seg.find(SPLIT_HEAD)?;
    let lost = &seg[at + SPLIT_HEAD.len()..];
    (!lost.starts_with(" is not implemented")).then_some(lost)
}

/// Vrai si un message d'un autre fil a été coupé en deux par une ligne de la trace : sa tête
/// (`FMO` suivi d'autre chose que sa suite) ou sa suite (` is not implemented…` avec son propre
/// préfixe, suivi d'un espace), n'importe où dans la ligne (voir le module).
fn split_by_another_thread(stderr: &str) -> bool {
    segments(stderr).any(|l| l.contains(SPLIT_TAIL) || split_head(l).is_some())
}

/// Répare une trace coupée (voir le module) : chaque tête `[P] FMO<perdu>` devient la ligne
/// `[trace_headers @ recovered] <perdu>` à sa place (rien si `<perdu>` est vide), et la suite
/// `[P]  is not implemented…` qui la ferme est retirée. Rend la sortie telle quelle si elle n'est
/// pas coupée ; `None` si une coupure n'a pas cette forme (suite sans tête, tête sans suite,
/// deux têtes ouvertes).
fn recover_split_trace(stderr: &str) -> Option<Cow<'_, str>> {
    if !split_by_another_thread(stderr) {
        return Some(Cow::Borrowed(stderr));
    }
    let mut out = String::with_capacity(stderr.len());
    let mut open = false;
    for seg in segments(stderr) {
        if seg.contains(SPLIT_TAIL) {
            if !open {
                return None;
            }
            open = false;
            continue;
        }
        if let Some(lost) = split_head(seg) {
            if open {
                return None;
            }
            open = true;
            if !lost.is_empty() {
                out.push_str(RECOVERED_TAG);
                out.push_str(lost);
                out.push('\n');
            }
            continue;
        }
        out.push_str(seg);
        out.push('\n');
    }
    (!open).then_some(Cow::Owned(out))
}

/// Lance `cmd` et analyse sa sortie d'erreur. Un `ffmpeg` en échec (tué, flux refusé) donnerait
/// une trace tronquée, lue ensuite comme un écart de champ : il fait échouer le test, avec la fin
/// de sa sortie d'erreur. Une trace coupée par un autre fil est réparée ; si la coupure n'est pas
/// réparable, la trace est relue, [`TRACE_ATTEMPTS`] fois au plus, puis le test échoue.
fn run_trace(mut cmd: Command) -> Vec<TraceUnit> {
    for _ in 0..TRACE_ATTEMPTS {
        let out = cmd.output().expect("ffmpeg introuvable");
        let err = String::from_utf8_lossy(&out.stderr);
        if !out.status.success() {
            let lines: Vec<&str> = err.lines().collect();
            let tail = lines[lines.len().saturating_sub(STDERR_TAIL)..].join("\n");
            panic!(
                "{cmd:?} en échec ({}) : trace inutilisable ; fin de la sortie d'erreur :\n{tail}",
                out.status
            );
        }
        if let Some(text) = recover_split_trace(&err) {
            return parse_trace(&text);
        }
    }
    panic!(
        "{cmd:?} : trace coupée par un autre fil, coupure non réparable, à chacun des \
         {TRACE_ATTEMPTS} lancements"
    );
}

/// Unités d'un flux Annex B (`true`) ou MPEG-2 (`false`) : (offset du 1er octet après
/// `00 00 01`, octets de l'unité).
///
/// Annex B : les zéros de fin (bourrage, 1er zéro d'un code à quatre octets) sont retirés.
/// MPEG-2 : une unité peut finir par des octets nuls significatifs ; elle garde ses zéros de fin
/// sauf les deux qui appartiennent au `00 00 01` suivant.
#[must_use]
pub fn annexb_units(es: &[u8], four_byte_codes: bool) -> Vec<(usize, &[u8])> {
    let mut codes = Vec::new();
    let mut i = 0;
    while i + 3 <= es.len() {
        if es[i..i + 3] == [0, 0, 1] {
            codes.push(i);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut units = Vec::with_capacity(codes.len());
    for (k, &c) in codes.iter().enumerate() {
        let start = c + 3;
        let mut end = codes.get(k + 1).copied().unwrap_or(es.len());
        if four_byte_codes {
            while end > start && es[end - 1] == 0 {
                end -= 1;
            }
        }
        units.push((start, &es[start..end]));
    }
    units
}

/// Écart admis : `name` exact, ou préfixe terminé par `*` ; `unit` = titre de l'unité chez
/// `trace_headers`, ou `"*"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TraceGap<'a> {
    pub unit: &'a str,
    pub name: &'a str,
    pub reason: &'a str,
}

impl TraceGap<'_> {
    fn covers(&self, unit: &str, name: &str) -> bool {
        (self.unit == "*" || self.unit == unit)
            && match self.name.strip_suffix('*') {
                Some(prefix) => name.starts_with(prefix),
                None => self.name == name,
            }
    }
}

/// Résultat de [`compare_trace`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TraceReport {
    /// Écarts hors `gaps`, en clair ; vide si tout concorde.
    pub mismatches: Vec<String>,
    /// Indices (dans `gaps`) des écarts admis qui n'ont servi à rien.
    pub unused_gaps: Vec<usize>,
}

fn leaf_name(name: &str, idx: &[u32]) -> String {
    use std::fmt::Write;
    idx.iter().fold(name.to_owned(), |mut s, i| {
        let _ = write!(s, "[{i}]");
        s
    })
}

fn leaf_value(v: &Value) -> Option<i64> {
    match *v {
        Value::U(u) => Some(i64::try_from(u).unwrap_or(i64::MAX)),
        Value::S(s) => Some(s),
        Value::Flag(f) => Some(i64::from(f)),
        Value::Opaque => None,
    }
}

/// Compare les arbres de `ours` aux unités de `theirs` (hors `extradata`), appariées dans
/// l'ordre. `titles` associe le titre `trace_headers` au nom du groupe racine de notre arbre.
/// Pour chaque paire, chaque champ de `trace_headers` a chez nous une feuille de même nom (indices
/// compris), même position, même longueur et même valeur, et inversement ; les feuilles opaques
/// et les champs couverts par `gaps` sont sautés.
#[must_use]
pub fn compare_trace(
    ours: &[UnitTree],
    theirs: &[TraceUnit],
    titles: &[(&str, &str)],
    gaps: &[TraceGap<'_>],
) -> TraceReport {
    let mut report = TraceReport::default();
    let mut used = vec![false; gaps.len()];
    let theirs: Vec<&TraceUnit> = theirs.iter().filter(|u| !u.extradata).collect();
    for n in 0..ours.len().max(theirs.len()) {
        match (ours.get(n), theirs.get(n)) {
            (Some(o), Some(t)) => {
                compare_unit(n, o, t, titles, gaps, &mut used, &mut report.mismatches);
            }
            (Some(o), None) => report.mismatches.push(format!(
                "unité {n} : « {} » chez nous, aucune chez trace_headers",
                o.nodes.first().map_or("?", |r| r.name)
            )),
            (None, Some(t)) => report.mismatches.push(format!(
                "unité {n} : « {} » chez trace_headers, aucune chez nous",
                t.title
            )),
            (None, None) => {}
        }
    }
    report.unused_gaps = used
        .iter()
        .enumerate()
        .filter_map(|(i, u)| (!u).then_some(i))
        .collect();
    report
}

fn compare_unit(
    n: usize,
    ours: &UnitTree,
    theirs: &TraceUnit,
    titles: &[(&str, &str)],
    gaps: &[TraceGap<'_>],
    used: &mut [bool],
    out: &mut Vec<String>,
) {
    let root = ours.nodes.first().map_or("?", |r| r.name);
    let expected = titles
        .iter()
        .find(|(t, _)| *t == theirs.title)
        .map(|(_, r)| *r);
    if expected != Some(root) {
        out.push(format!(
            "unité {n} : « {} » chez trace_headers attend le groupe {expected:?}, nous avons « {root} »",
            theirs.title
        ));
        return;
    }
    let mut hit = |name: &str| {
        let mut covered = false;
        for (g, u) in gaps.iter().zip(used.iter_mut()) {
            if g.covers(&theirs.title, name) {
                *u = true;
                covered = true;
            }
        }
        covered
    };
    let mut queues: HashMap<String, std::collections::VecDeque<(u64, u64, i64)>> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for node in &ours.nodes {
        let Some(v) = node.value.as_ref().and_then(leaf_value) else {
            continue;
        };
        let name = leaf_name(node.name, node.idx.as_slice());
        if hit(&name) {
            continue;
        }
        if !queues.contains_key(&name) {
            order.push(name.clone());
        }
        queues
            .entry(name)
            .or_default()
            .push_back((node.bit_offset, node.bit_len, v));
    }
    let title = &theirs.title;
    for f in &theirs.fields {
        if hit(&f.name) {
            continue;
        }
        let Some((pos, len, value)) = queues
            .get_mut(&f.name)
            .and_then(std::collections::VecDeque::pop_front)
        else {
            out.push(format!(
                "{title} : champ {} (pos {}) absent chez nous",
                f.name, f.pos
            ));
            continue;
        };
        let mut diffs = Vec::new();
        if pos != f.pos {
            diffs.push(format!("position {pos} au lieu de {}", f.pos));
        }
        if len != u64::from(f.bits) {
            diffs.push(format!("longueur {len} au lieu de {}", f.bits));
        }
        if value != f.value {
            diffs.push(format!("valeur {value} au lieu de {}", f.value));
        }
        if !diffs.is_empty() {
            out.push(format!("{title} : champ {} : {}", f.name, diffs.join(", ")));
        }
    }
    for name in order {
        for (pos, ..) in queues.remove(&name).unwrap_or_default() {
            out.push(format!(
                "{title} : champ {name} (pos {pos}) en trop chez nous"
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_bits::{End, Faults, Recorder, TreeRecorder};

    const SPS: &str = "\
ffmpeg version 6.1.1
[h264 @ 0x55efc0634780] Decoding VUI
[trace_headers @ 0x55efc07d2fc0] Extradata
[trace_headers @ 0x55efc07d2fc0] Sequence Parameter Set
[trace_headers @ 0x55efc07d2fc0] 0           forbidden_zero_bit                                          0 = 0
[trace_headers @ 0x55efc07d2fc0] 8           profile_idc                                          01100100 = 100
[trace_headers @ 0x55efc07d2fc0] 24          level_idc                                            00101000 = 40
[trace_headers @ 0x55efc07d2fc0] 76          mb_adaptive_frame_field_flag                                1 = 1
[trace_headers @ 0x55efc07d2fc0] 40          uuid_iso_iec_11578[0]                                11011100 = 220
[trace_headers @ 0x55efc07d2fc0] Packet: 49304 bytes, key frame, pts 0, dts -7200, duration 3600.
[trace_headers @ 0x55efc07d2fc0] nal_unit_type: 9(AUD), nal_ref_idc: 0
[extract_extradata @ 0x55efc067f780] nal_unit_type: 7(SPS), nal_ref_idc: 3
size=       0kB time=-00:00:00.08 bitrate=  -0.0kbits/s speed=N/A    [trace_headers @ 0x55efc07d2fc0] Packet: 42382 bytes, pts 10800
[trace_headers @ 0x55efc07d2fc0] Access Unit Delimiter
[trace_headers @ 0x55efc07d2fc0] 8           primary_pic_type                                          111 = 7
[trace_headers @ 0x55efc07d2fc0] 5           delta                                                 0010 = -3
";

    /// Commande qui écrit une trace sur la sortie d'erreur puis échoue (code 3).
    fn failing() -> Command {
        let mut c = Command::new("sh");
        c.args([
            "-c",
            "echo '[trace_headers @ 0x1] Sequence Parameter Set' >&2; echo 'Conversion failed!' >&2; exit 3",
        ]);
        c
    }

    #[test]
    #[should_panic(expected = "Conversion failed!")]
    fn failed_ffmpeg_is_reported_with_its_stderr_tail() {
        // Revue finale de M4, mineur 2 : une trace tronquée par un `ffmpeg` en échec ne doit
        // pas se lire comme un écart de champ.
        let _ = run_trace(failing());
    }

    /// Commande `sh` qui compte ses lancements (une ligne par lancement dans `count`), puis
    /// exécute `body`.
    fn counted(count: &Path, body: &str) -> Command {
        let mut c = Command::new("sh");
        c.arg("-c")
            .arg(format!("echo x >> '{}'; {body}", count.display()));
        c
    }

    fn runs(count: &Path) -> usize {
        std::fs::read_to_string(count).map_or(0, |s| s.lines().count())
    }

    /// Sortie coupée réelle (`FFmpeg` 6.1.1, `FM1_FT_E`, sortie d'erreur dans un tube) : la ligne
    /// `Packet: 780 bytes…` de la trace s'est collée à `FMO` ; la même fenêtre d'une exécution
    /// non coupée sert de référence.
    const REAL_SPLIT: &str = include_str!("testdata/trace_fmo_split.txt");
    const REAL_WHOLE: &str = include_str!("testdata/trace_fmo_whole.txt");

    /// Textes des lignes étiquetées `trace_headers` (sans la balise, dont l'adresse varie).
    fn tagged(text: &str) -> Vec<&str> {
        text.split(['\n', '\r'])
            .filter_map(|l| l.find(TAG).map(|at| &l[at..]))
            .filter_map(|l| l.find("] ").map(|c| &l[c + 2..]))
            .collect()
    }

    #[test]
    fn real_split_trace_is_recovered() {
        assert!(split_by_another_thread(REAL_SPLIT));
        let fixed = recover_split_trace(REAL_SPLIT).expect("coupure réparable");
        assert!(!split_by_another_thread(&fixed));
        assert_eq!(tagged(&fixed), tagged(REAL_WHOLE));
        assert!(
            tagged(&fixed).contains(&"Packet: 780 bytes, no pts, dts 2400095, duration 1."),
            "ligne perdue réinjectée"
        );
        assert_eq!(parse_trace(&fixed), parse_trace(REAL_WHOLE));
        // Sortie entière : rendue telle quelle.
        assert_eq!(recover_split_trace(REAL_WHOLE).as_deref(), Some(REAL_WHOLE));
    }

    /// Une ligne de champ perdue après `FMO` est réinjectée et analysée, du 1er lancement.
    #[test]
    fn split_field_line_is_recovered_without_rerun() {
        let dir = tempfile::tempdir().unwrap();
        let count = dir.path().join("runs");
        let c = counted(
            &count,
            "echo '[trace_headers @ 0x1] Slice Header' >&2; \
             echo '[NULL @ 0x2] FMO1           nal_ref_idc       01 = 1' >&2; \
             echo '[trace_headers @ 0x1] 3           nal_unit_type       00001 = 1' >&2; \
             echo '[NULL @ 0x2]  is not implemented. Update your FFmpeg version.' >&2",
        );
        let units = run_trace(c);
        assert_eq!(runs(&count), 1, "aucune relance");
        assert_eq!(units.len(), 1);
        let names: Vec<_> = units[0].fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["nal_ref_idc", "nal_unit_type"]);
    }

    /// La suite du message est reconnue n'importe où dans la ligne, y compris après une ligne de
    /// progression terminée par `\r`.
    #[test]
    fn split_marker_is_found_after_a_carriage_return() {
        let log = "[trace_headers @ 0x1] Slice Header\n\
                   [NULL @ 0x2] FMO1           nal_ref_idc       01 = 1\n\
                   size=       0kB time=-00:00:00.08 bitrate=  -0.0kbits/s speed=N/A    \r\
                   [NULL @ 0x2]  is not implemented. Update your FFmpeg version.\n";
        assert!(split_by_another_thread(log));
        let fixed = recover_split_trace(log).expect("coupure réparable");
        assert!(!split_by_another_thread(&fixed));
        assert_eq!(parse_trace(&fixed)[0].fields.len(), 1);
        // Message entier (non coupé) : pas une coupure.
        assert!(!split_by_another_thread(
            "[NULL @ 0x2] FMO is not implemented. Update your FFmpeg version."
        ));
    }

    /// Une coupure de forme inconnue (suite sans tête) est relue ; l'essai suivant, entier, est
    /// analysé.
    #[test]
    fn unrecoverable_split_trace_is_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let count = dir.path().join("runs");
        let c = counted(
            &count,
            &format!(
                "if [ $(wc -l < '{}') -gt 1 ]; then \
                 echo '[trace_headers @ 0x1] Slice Header' >&2; \
                 echo '[trace_headers @ 0x1] 1           nal_ref_idc       01 = 1' >&2; \
                 else echo '[trace_headers @ 0x1] Slice Header' >&2; \
                 echo '[NULL @ 0x2]  is not implemented. Update your FFmpeg version.' >&2; fi",
                count.display()
            ),
        );
        let units = run_trace(c);
        assert_eq!(runs(&count), 2);
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].fields.len(), 1, "trace coupée analysée");
        assert_eq!(
            recover_split_trace("[NULL @ 0x2]  is not implemented."),
            None
        );
        assert_eq!(
            recover_split_trace("[NULL @ 0x2] FMOSlice Header\n"),
            None,
            "tête sans suite"
        );
    }

    #[test]
    fn always_split_trace_fails_after_every_attempt() {
        let dir = tempfile::tempdir().unwrap();
        let count = dir.path().join("runs");
        let c = counted(&count, "echo '[NULL @ 0x2]  is not implemented.' >&2");
        let panic =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_trace(c))).unwrap_err();
        let msg = panic
            .downcast_ref::<String>()
            .map(String::as_str)
            .unwrap_or_default();
        assert!(msg.contains("trace coupée par un autre fil"), "{msg}");
        assert_eq!(runs(&count), TRACE_ATTEMPTS);
    }

    #[test]
    fn successful_command_is_parsed() {
        let mut c = Command::new("sh");
        c.args([
            "-c",
            "echo '[trace_headers @ 0x1] Sequence Parameter Set' >&2",
        ]);
        assert_eq!(run_trace(c).len(), 1);
    }

    #[test]
    fn parse_trace_reads_units_and_fields() {
        let u = parse_trace(SPS);
        assert_eq!(u.len(), 2);
        assert_eq!(u[0].title, "Sequence Parameter Set");
        assert!(u[0].extradata);
        assert!(!u[1].extradata);
        let by = |n: &str| u[0].fields.iter().find(|f| f.name == n).unwrap().clone();
        let p = by("profile_idc");
        assert_eq!((p.pos, p.bits, p.value), (8, 8, 100));
        assert_eq!(by("mb_adaptive_frame_field_flag").value, 1);
        assert_eq!(by("uuid_iso_iec_11578[0]").value, 220);
        assert_eq!(u[0].fields.len(), 5);
        assert_eq!(u[1].fields[1].value, -3);
    }

    #[test]
    fn parse_trace_attaches_mpeg2_subtitles() {
        let log = "\
[trace_headers @ 0x1] Extension Data
[trace_headers @ 0x1] 0           extension_start_code                                 10110101 = 181
[trace_headers @ 0x1] 8           extension_start_code_identifier                          0001 = 1
[trace_headers @ 0x1] Sequence Extension
[trace_headers @ 0x1] 12          profile_and_level_indication                         01001000 = 72
[trace_headers @ 0x1] Slice Header
[trace_headers @ 0x1] 0           slice_vertical_position                              00000001 = 1
";
        let u = parse_trace(log);
        assert_eq!(u.len(), 2);
        assert_eq!(u[0].title, "Sequence Extension");
        assert_eq!(u[0].fields.len(), 3);
        assert_eq!(u[0].fields[2].pos, 12);
        assert_eq!(u[1].title, "Slice Header");
    }

    /// Arbre `sps` ; `leaves` = (nom, indices, position, longueur, valeur).
    fn tree(leaves: &[(&'static str, &[u32], u64, u32, u64)]) -> UnitTree {
        let mut r = TreeRecorder::default();
        r.enter("sps", 0);
        for &(name, idx, pos, len, v) in leaves {
            r.index(idx);
            r.field(name, pos, len, Value::U(v));
        }
        r.exit(100, None);
        UnitTree::from_parts(r, &Faults::default(), End::Complete, None, 13)
    }

    fn theirs() -> Vec<TraceUnit> {
        let f = |pos, name: &str, bits, value| TraceField {
            pos,
            name: name.into(),
            bits,
            value,
        };
        vec![TraceUnit {
            title: "Sequence Parameter Set".into(),
            extradata: false,
            fields: vec![f(8, "profile_idc", 8, 100), f(24, "level_idc", 8, 40)],
        }]
    }

    const TITLES: &[(&str, &str)] = &[("Sequence Parameter Set", "sps")];

    fn base() -> Vec<(&'static str, &'static [u32], u64, u32, u64)> {
        vec![
            ("profile_idc", &[], 8, 8, 100),
            ("level_idc", &[], 24, 8, 40),
        ]
    }

    #[test]
    fn compare_trace_accepts_equal_trees() {
        let r = compare_trace(&[tree(&base())], &theirs(), TITLES, &[]);
        assert_eq!(r, TraceReport::default());
    }

    #[test]
    fn compare_trace_reports_value_offset_length_and_missing() {
        let mut cases = Vec::new();
        let mut v = base();
        v[1].4 = 41;
        cases.push(v);
        let mut v = base();
        v[1].2 = 25;
        cases.push(v);
        let mut v = base();
        v[1].3 = 7;
        cases.push(v);
        let mut v = base();
        v.pop();
        cases.push(v);
        for case in cases {
            let r = compare_trace(&[tree(&case)], &theirs(), TITLES, &[]);
            assert_eq!(r.mismatches.len(), 1, "{:?}", r.mismatches);
            assert!(r.mismatches[0].contains("level_idc"), "{:?}", r.mismatches);
        }
    }

    #[test]
    fn compare_trace_reports_extra_field_on_our_side() {
        let mut v = base();
        v.push(("extra_flag", &[], 32, 1, 0));
        let r = compare_trace(&[tree(&v)], &theirs(), TITLES, &[]);
        assert_eq!(r.mismatches.len(), 1);
        assert!(r.mismatches[0].contains("extra_flag"));
        assert!(r.mismatches[0].contains("en trop"));
    }

    #[test]
    fn compare_trace_reports_unit_without_counterpart_and_wrong_root() {
        let r = compare_trace(&[], &theirs(), TITLES, &[]);
        assert_eq!(r.mismatches.len(), 1);
        let r = compare_trace(&[tree(&base()), tree(&base())], &theirs(), TITLES, &[]);
        assert_eq!(r.mismatches.len(), 1);
        let r = compare_trace(&[tree(&base())], &theirs(), &[], &[]);
        assert_eq!(r.mismatches.len(), 1);
    }

    #[test]
    fn compare_trace_ignores_extradata_and_opaque() {
        let mut t = theirs();
        let mut e = t[0].clone();
        e.extradata = true;
        t.insert(0, e);
        let mut r = TreeRecorder::default();
        r.enter("sps", 0);
        r.field("profile_idc", 8, 8, Value::U(100));
        r.field("level_idc", 24, 8, Value::U(40));
        r.field("slice_data", 32, 64, Value::Opaque);
        r.exit(100, None);
        let o = UnitTree::from_parts(r, &Faults::default(), End::Complete, None, 13);
        let rep = compare_trace(&[o], &t, TITLES, &[]);
        assert_eq!(rep, TraceReport::default());
    }

    #[test]
    fn gaps_silence_only_their_pattern() {
        let mut t = theirs();
        for i in 0..5u64 {
            t[0].fields.push(TraceField {
                pos: 40 + i,
                name: format!("delta_scale[{i}]"),
                bits: 1,
                value: 0,
            });
        }
        let mut v = base();
        let names: [&[u32]; 5] = [&[0], &[1], &[2], &[3], &[4]];
        for (i, n) in names.iter().enumerate() {
            // Seul l'indice 3 diffère (valeur) ; les autres sont corrects mais couverts ou non.
            v.push(("delta_scale", n, 40 + i as u64, 1, u64::from(i == 3)));
        }
        let gap = |name| TraceGap {
            unit: "Sequence Parameter Set",
            name,
            reason: "test",
        };
        let r = compare_trace(&[tree(&v)], &t, TITLES, &[gap("delta_scale[3]")]);
        assert_eq!(r, TraceReport::default());
        let r = compare_trace(&[tree(&v)], &t, TITLES, &[gap("delta_scale")]);
        // Sans `*`, « delta_scale » ne couvre aucun champ indicé : l'écart de [3] reste.
        assert_eq!(r.mismatches.len(), 1, "{:?}", r.mismatches);
        assert!(r.mismatches[0].contains("delta_scale[3]"));
        let r = compare_trace(
            &[tree(&v)],
            &t,
            TITLES,
            &[
                gap("delta_scale*"),
                gap("nope"),
                TraceGap {
                    unit: "*",
                    ..gap("zz*")
                },
            ],
        );
        assert_eq!(r.mismatches, Vec::<String>::new());
        assert_eq!(r.unused_gaps, vec![1, 2]);
        // Écart d'une autre unité : n'agit pas.
        let other = TraceGap {
            unit: "Slice Header",
            ..gap("delta_scale*")
        };
        let r = compare_trace(&[tree(&v)], &t, TITLES, &[other]);
        assert_eq!(r.mismatches.len(), 1);
        assert_eq!(r.unused_gaps, vec![0]);
    }

    #[test]
    fn annexb_units_splits_three_and_four_byte_codes() {
        let es = [
            0, 0, 0, 1, 0x67, 1, 0, 0, 0, 0, 1, 0x68, 2, 0, 0, 1, 0x65, 3, 0,
        ];
        let u = annexb_units(&es, true);
        assert_eq!(
            u,
            vec![
                (4, &[0x67, 1][..]),
                (11, &[0x68, 2][..]),
                (16, &[0x65, 3][..])
            ]
        );
        assert_eq!(annexb_units(&[], true), vec![]);
        assert_eq!(annexb_units(&[1, 2, 3], false), vec![]);
    }

    #[test]
    fn annexb_units_keeps_mpeg2_trailing_zeros_but_the_next_code() {
        // Extension de séquence finissant par deux octets nuls, puis 00 00 01 b8.
        let es = [0, 0, 1, 0xb5, 0x14, 0, 0, 0, 0, 1, 0xb8, 0, 0];
        let u = annexb_units(&es, false);
        assert_eq!(u[0], (3, &[0xb5, 0x14, 0, 0][..]));
        assert_eq!(u[1], (10, &[0xb8, 0, 0][..]));
    }

    #[test]
    fn trace_headers_runs_on_the_corpus() {
        let units = trace_headers(&crate::corpus_file("es_h264"));
        let field = |name: &str| {
            units
                .iter()
                .flat_map(|u| &u.fields)
                .filter(|f| f.name == name)
                .collect::<Vec<_>>()
        };
        assert!(field("profile_idc").iter().any(|f| f.value == 100));
        assert_eq!(
            field("first_mb_in_slice")
                .iter()
                .filter(|f| f.value == 0)
                .count(),
            250
        );
        let m = trace_headers(&crate::corpus_file("es_mpeg2"));
        assert!(m.iter().any(|u| u.title == "Picture Coding Extension"));
        assert!(
            m.iter()
                .filter(|u| u.title == "Slice Header")
                .all(|u| u.fields[0].name == "slice_vertical_position" && u.fields[0].pos == 0)
        );
    }
}
