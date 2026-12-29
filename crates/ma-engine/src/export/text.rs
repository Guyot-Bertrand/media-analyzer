//! Texte lisible du rapport, rendu par Fluent dans la langue demandée.
//!
//! En-tête de quatre lignes (`export-report-title`, `export-report-date` en ISO 8601 UTC,
//! `export-report-filter` ou `export-report-filter-none`, `export-report-counts`), plus, pour un
//! fichier qui a une heure d'arrivée (TS), `export-report-arrival` (« estimée d'après les PCR »,
//! RPT.ARRIVAL.01), et une ligne par vidéo dont le contrôle de conformité n'est pas fini
//! (`export-report-check`), puis par contrôle de timing ou de buffers qui manque ou n'a pas tout jugé
//! (`export-timing-*`), une ligne vide, la ligne des titres des six colonnes du rapport (`export-col-*`), puis une ligne par
//! message : `Type⇥Famille⇥Sous-famille⇥Image⇥Position⇥Description`, `—` pour une image ou une
//! position absente. L'image est son numéro dans l'ordre de présentation (celui de la
//! navigation), `—` tant qu'elle n'est pas publiée. Un message dont le contrôle dépend de l'heure
//! d'arrivée (estimée) le dit après sa description (`export-arrival-estimated`, RPT.ARRIVAL.01) ; la piste de
//! solution d'un message suit, annoncée comme telle (`export-hint`, RPT.HINT.01).
//! Une ligne par message : les tabulations et
//! sauts de ligne d'une description rendue (paramètre texte) deviennent des espaces.

use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

use ma_core::MsgDef;

use ma_open::ott::{OttManifest, RenditionKind};

use crate::api::{
    AnalysisWait, ArrivalSource, FamilyName, Locale, ManifestRef, MsgRef, ParamValue, PassState,
    PidFilter, ReportCounts, ReportFilter, ReportRow, Severity, TimingView, VideoCheck,
};
use crate::fluent::Renderer;
use crate::messages;

use super::timing::Said;

/// Valeur absente (image, position).
pub(crate) const ABSENT: &str = "—";

/// Rendu du texte d'un export.
pub(crate) struct TextExport {
    renderer: Renderer,
    lang: Locale,
    /// L'image d'un message est suivie de sa piste.
    tracks: bool,
    /// Lignes d'en-tête des contrôles non finis.
    checks: Vec<String>,
}

fn text(v: &str) -> ParamValue {
    ParamValue::Text(v.to_owned())
}

/// Date `secs` secondes après l'époque Unix, en ISO 8601 UTC (`AAAA-MM-JJTHH:MM:SSZ`).
pub(crate) fn iso8601_utc(secs: u64) -> String {
    let days = secs / 86_400;
    let rest = secs % 86_400;
    // Jours depuis le 1970-01-01 ⇒ date civile (algorithme de H. Hinnant, calendrier grégorien
    // proleptique, ères de 400 ans).
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

/// Date courante en ISO 8601 UTC.
pub(crate) fn now_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    iso8601_utc(secs)
}

pub(crate) fn severity_def(s: Severity) -> MsgDef {
    match s {
        Severity::Error => messages::EXPORT_SEVERITY_ERROR,
        Severity::Warning => messages::EXPORT_SEVERITY_WARNING,
        Severity::Info => messages::EXPORT_SEVERITY_INFO,
    }
}

fn family_def(f: FamilyName) -> MsgDef {
    match f {
        FamilyName::File => messages::EXPORT_FAMILY_FILE,
        FamilyName::Transport => messages::EXPORT_FAMILY_TRANSPORT,
        FamilyName::Video => messages::EXPORT_FAMILY_VIDEO,
        FamilyName::Decode => messages::EXPORT_FAMILY_DECODE,
        FamilyName::Tr101290 => messages::EXPORT_FAMILY_TR101290,
        FamilyName::Syntax => messages::EXPORT_FAMILY_SYNTAX,
        FamilyName::Hls => messages::EXPORT_FAMILY_HLS,
        FamilyName::Mp4 => messages::EXPORT_FAMILY_MP4,
        FamilyName::Dash => messages::EXPORT_FAMILY_DASH,
    }
}

/// Entier groupé par milliers comme l'interface (`formatInt`) : espace fine insécable en
/// français (« 1 234 »), virgule en anglais (« 1,234 »).
pub(crate) fn grouped(n: u64, lang: Locale) -> String {
    let sep = match lang {
        Locale::Fr => '\u{202f}',
        Locale::En => ',',
    };
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(sep);
        }
        out.push(d);
    }
    out
}

/// Débit d'une variante comme l'interface (`bandwidthLabel`) : « 6 Mb/s », « 2,5 Mb/s » (deux
/// décimales au plus), « 800 kb/s ».
fn bandwidth_label(bits: u64, lang: Locale) -> String {
    if bits < 1_000_000 {
        return format!("{} kb/s", grouped((bits + 500) / 1000, lang));
    }
    // Centièmes de Mb/s, arrondis.
    let c = (bits + 5_000) / 10_000;
    let (int, frac) = (c / 100, c % 100);
    let mut out = grouped(int, lang);
    if frac != 0 {
        out.push(match lang {
            Locale::Fr => ',',
            Locale::En => '.',
        });
        let f = format!("{frac:02}");
        out.push_str(f.trim_end_matches('0'));
    }
    out.push_str(" Mb/s");
    out
}

/// Instant de l'axe : `HH:MM:SS.mmm`, tronqué.
pub(crate) fn iso_clock(ticks: i64) -> String {
    let ms = ticks.max(0) / (ma_core::TICKS_PER_SECOND / 1_000);
    let (s, ms) = (ms / 1_000, ms % 1_000);
    format!(
        "{:02}:{:02}:{:02}.{ms:03}",
        s / 3_600,
        s % 3_600 / 60,
        s % 60
    )
}

/// Vidéo entre parenthèses, avec l'espace d'avant : par son PID en TS, ailleurs par sa piste.
pub(crate) fn video_name(r: &Renderer, video: u32, ts: bool) -> String {
    let (scope, video) = if ts {
        ("pid", format!("0x{video:04X}"))
    } else {
        ("track", video.to_string())
    };
    r.render(&MsgRef::with(
        messages::EXPORT_TIMING_VIDEO,
        vec![("scope", text(scope)), ("video", text(&video))],
    ))
}

/// Une ligne : tabulations et sauts de ligne remplacés par des espaces.
pub(crate) fn one_line(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

/// Raison d'une absence de contrôle.
pub(crate) fn off(wait: Option<AnalysisWait>) -> &'static str {
    match wait {
        Some(AnalysisWait::RemoteMedia) => "remote_media",
        Some(AnalysisWait::OnDemand) => "on_demand",
        Some(AnalysisWait::SoftwareDecoding) => "software_decoding",
        Some(AnalysisWait::ConformanceOff) => "conformance_off",
        Some(AnalysisWait::NoRule) => "no_rule",
        Some(AnalysisWait::IndexIncomplete) => "index_incomplete",
        Some(AnalysisWait::DecodeMode) => "decode_mode",
        None => "off",
    }
}

impl TextExport {
    pub fn new(lang: Locale) -> TextExport {
        TextExport {
            renderer: Renderer::new(lang),
            lang,
            tracks: false,
            checks: Vec::new(),
        }
    }

    pub fn with_tracks(self, tracks: bool) -> TextExport {
        TextExport { tracks, ..self }
    }

    /// Avec une ligne d'en-tête par vidéo dont le contrôle de conformité n'est pas fini ; `ts` : une vidéo y est
    /// nommée par son PID, ailleurs par sa piste.
    pub fn with_checks(mut self, checks: &[VideoCheck], ts: bool) -> TextExport {
        let line = |c: &VideoCheck| {
            let (state, percent) = match c.pass {
                PassState::Done => return None,
                PassState::Off => (off(c.wait), 0),
                PassState::Waiting => ("waiting", 0),
                PassState::Running { percent } => ("running", percent),
                PassState::Cancelled { percent } => ("cancelled", percent),
                PassState::Failed { percent } => ("failed", percent),
            };
            let (scope, video) = match (checks.len() > 1, ts) {
                (false, _) => ("only", String::new()),
                (true, true) => ("pid", format!("0x{:04X}", c.video)),
                (true, false) => ("track", c.video.to_string()),
            };
            Some(self.with(
                messages::EXPORT_REPORT_CHECK,
                vec![
                    ("scope", text(scope)),
                    ("video", text(&video)),
                    ("state", text(state)),
                    ("percent", ParamValue::UInt(u64::from(percent))),
                ],
            ))
        };
        self.checks = checks.iter().filter_map(line).collect();
        self
    }

    /// Avec les lignes des contrôles de timing et de buffers de `views`, une vue par vidéo.
    pub fn with_timings(mut self, views: &[TimingView], ts: bool) -> TextExport {
        let lines = views
            .iter()
            .flat_map(|v| Said::new(&self.renderer, v.video, views.len() > 1, ts).lines(v, false));
        let lines: Vec<_> = lines.collect();
        self.checks.extend(lines);
        self
    }

    fn plain(&self, def: MsgDef) -> String {
        self.renderer.render(&MsgRef::plain(def))
    }

    fn with(&self, def: MsgDef, params: Vec<(&str, ParamValue)>) -> String {
        self.renderer.render(&MsgRef::with(def, params))
    }

    /// Critères du filtre rendus, séparés par `export-filter-separator` ; `None` : aucun
    /// critère.
    fn filter(&self, f: &ReportFilter, manifest: Option<&OttManifest>) -> Option<String> {
        let join = |v: Vec<String>| v.join(", ");
        let mut parts = Vec::new();
        if !f.severities.is_empty() {
            let v = f.severities.iter().map(|s| self.plain(severity_def(*s)));
            parts.push(self.with(
                messages::EXPORT_FILTER_SEVERITIES,
                vec![("values", text(&join(v.collect())))],
            ));
        }
        if !f.families.is_empty() {
            let v = f.families.iter().map(|x| self.plain(family_def(*x)));
            parts.push(self.with(
                messages::EXPORT_FILTER_FAMILIES,
                vec![("values", text(&join(v.collect())))],
            ));
        }
        if !f.sub_families.is_empty() {
            parts.push(self.with(
                messages::EXPORT_FILTER_SUB_FAMILIES,
                vec![("values", text(&join(f.sub_families.clone())))],
            ));
        }
        if !f.pids.is_empty() {
            let v = f.pids.iter().map(|p| match p {
                PidFilter::Pid { pid } => format!("0x{pid:04X}"),
                PidFilter::None => self.plain(messages::EXPORT_FILTER_NO_PID),
            });
            parts.push(self.with(
                messages::EXPORT_FILTER_PIDS,
                vec![("values", text(&join(v.collect())))],
            ));
        }
        if !f.ids.is_empty() {
            parts.push(self.with(
                messages::EXPORT_FILTER_IDS,
                vec![("values", text(&join(f.ids.clone())))],
            ));
        }
        if let Some(t) = f.text.as_deref().filter(|t| !t.trim().is_empty()) {
            parts.push(self.with(messages::EXPORT_FILTER_TEXT, vec![("text", text(t))]));
        }
        if let Some(m) = &f.manifest {
            // Même texte que la pastille du rapport (`report-line-filter`) : numéro de ligne
            // groupé par milliers et nom court de la playlist de l'interface.
            parts.push(self.with(
                messages::EXPORT_FILTER_MANIFEST,
                vec![
                    ("line", text(&grouped(u64::from(m.line), self.lang))),
                    ("playlist", text(&self.playlist_name(m.playlist, manifest))),
                ],
            ));
        }
        (!parts.is_empty()).then(|| parts.join(&self.plain(messages::EXPORT_FILTER_SEPARATOR)))
    }

    /// Nom court d'une playlist, celui de l'interface (`playlistName` de l'application) :
    /// « Maître » (« MPD » en DASH), hauteur (« 1080p ») ou débit (« 800 kb/s ») d'une variante, nature et langue
    /// d'un rendu (« Audio fra ») ; à défaut « Variante 2 », « Rendu 1 ». Jamais d'URL.
    fn playlist_name(&self, r: ManifestRef, manifest: Option<&OttManifest>) -> String {
        let number = |n: u32| vec![("number", ParamValue::UInt(u64::from(n)))];
        match r {
            // Nom normatif, jamais traduit.
            ManifestRef::Master if manifest.is_some_and(|m| m.dash().is_some()) => "MPD".to_owned(),
            ManifestRef::Master => self.plain(messages::EXPORT_PLAYLIST_MASTER),
            ManifestRef::Variant { variant } => {
                let v = manifest.and_then(|m| m.variants.iter().find(|v| v.id == variant));
                match v.map(|v| (v.resolution, v.bandwidth)) {
                    Some((Some((_, h)), _)) => format!("{h}p"),
                    Some((None, Some(b))) => bandwidth_label(b, self.lang),
                    _ => self.with(messages::EXPORT_PLAYLIST_VARIANT, number(variant)),
                }
            }
            ManifestRef::Rendition { rendition } => {
                let Some(x) =
                    manifest.and_then(|m| m.renditions.iter().find(|x| x.id == rendition))
                else {
                    return self.with(messages::EXPORT_PLAYLIST_RENDITION, number(rendition));
                };
                let kind = self.plain(match x.kind {
                    RenditionKind::Audio => messages::EXPORT_RENDITION_AUDIO,
                    RenditionKind::Video => messages::EXPORT_RENDITION_VIDEO,
                    RenditionKind::Subtitles => messages::EXPORT_RENDITION_SUBTITLES,
                    RenditionKind::ClosedCaptions => messages::EXPORT_RENDITION_CLOSED_CAPTIONS,
                });
                match &x.language {
                    None => kind,
                    Some(l) => self.with(
                        messages::EXPORT_RENDITION_LANG,
                        vec![("kind", text(&kind)), ("language", text(l))],
                    ),
                }
            }
        }
    }

    /// En-tête : quatre lignes (cinq pour un fichier qui a une heure d'arrivée, `arrival` : son
    /// origine, `export-report-arrival`), puis les contrôles non finis ([`Self::with_checks`]), une ligne vide, titres des
    /// colonnes.
    pub fn header(
        &self,
        file: &str,
        date: &str,
        filter: &ReportFilter,
        c: &ReportCounts,
        arrival: Option<ArrivalSource>,
        manifest: Option<&OttManifest>,
    ) -> String {
        let filter = match self.filter(filter, manifest) {
            Some(f) => self.with(messages::EXPORT_REPORT_FILTER, vec![("filter", text(&f))]),
            None => self.plain(messages::EXPORT_REPORT_FILTER_NONE),
        };
        let lines = [
            self.with(messages::EXPORT_REPORT_TITLE, vec![("file", text(file))]),
            self.with(messages::EXPORT_REPORT_DATE, vec![("date", text(date))]),
            filter,
            self.with(
                messages::EXPORT_REPORT_COUNTS,
                vec![
                    ("errors", ParamValue::UInt(c.errors)),
                    ("warnings", ParamValue::UInt(c.warnings)),
                    ("infos", ParamValue::UInt(c.infos)),
                ],
            ),
        ];
        let columns = [
            messages::EXPORT_COL_TYPE,
            messages::EXPORT_COL_FAMILY,
            messages::EXPORT_COL_SUB_FAMILY,
            messages::EXPORT_COL_FRAME,
            messages::EXPORT_COL_OFFSET,
            messages::EXPORT_COL_DESCRIPTION,
        ]
        .map(|d| self.plain(d));
        let arrival = arrival.map(|a| {
            let name = match a {
                ArrivalSource::Estimated => "estimated",
            };
            self.with(
                messages::EXPORT_REPORT_ARRIVAL,
                vec![("arrival", text(name))],
            )
        });
        let mut out = String::new();
        let checks = self.checks.iter().cloned();
        for l in lines.into_iter().chain(arrival).chain(checks) {
            out.push_str(&one_line(&l));
            out.push('\n');
        }
        out.push('\n');
        out.push_str(&columns.join("\t"));
        out.push('\n');
        out
    }

    /// Ligne du message `r`, fin de ligne comprise.
    pub fn row(&self, out: &mut String, r: &ReportRow) {
        let frame = r
            .frame
            .and_then(|f| f.pres_idx)
            .map_or_else(|| ABSENT.to_owned(), |p| p.to_string());
        let frame = match r.frame {
            Some(f) if self.tracks => self.with(
                messages::EXPORT_FRAME_TRACK,
                vec![
                    ("frame", text(&frame)),
                    ("track", text(&f.video.to_string())),
                ],
            ),
            _ => frame,
        };
        let offset = r
            .offset
            .map_or_else(|| ABSENT.to_owned(), |o| o.to_string());
        let mut description = self.renderer.render(&r.description);
        if r.arrival_source == Some(ArrivalSource::Estimated) {
            description.push(' ');
            description.push_str(&self.plain(messages::EXPORT_ARRIVAL_ESTIMATED));
        }
        // À part du message : une piste n'est pas un diagnostic (RPT.HINT.01).
        if let Some(id) = &r.hint {
            let hint = self.renderer.render(&MsgRef {
                id: id.clone(),
                params: Vec::new(),
            });
            description.push(' ');
            description.push_str(&self.with(messages::EXPORT_HINT, vec![("hint", text(&hint))]));
        }
        let _ = writeln!(
            out,
            "{}\t{}\t{}\t{frame}\t{offset}\t{}",
            self.plain(severity_def(r.severity)),
            self.plain(family_def(r.family)),
            one_line(&r.sub_family),
            one_line(&description),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{ArrivalSource, FrameRef, ManifestPos};

    #[test]
    fn dates_are_iso8601_utc() {
        assert_eq!(iso8601_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso8601_utc(1_798_761_599), "2026-12-31T23:59:59Z");
        assert_eq!(iso8601_utc(4_107_542_400), "2100-03-01T00:00:00Z");
        let now = now_utc();
        assert_eq!(now.len(), "AAAA-MM-JJTHH:MM:SSZ".len(), "{now}");
    }

    fn row() -> ReportRow {
        ReportRow {
            hint: None,
            seq: 1,
            run: 0,
            severity: Severity::Error,
            family: FamilyName::Transport,
            sub_family: "cc".to_owned(),
            indicator: None,
            tr_priority: None,
            frame: Some(FrameRef {
                video: 256,
                decode_idx: 4,
                pres_idx: Some(3),
            }),
            offset: Some(376),
            description: MsgRef {
                id: "ts-cc-gap".to_owned(),
                params: vec![
                    ("pid".to_owned(), ParamValue::Pid(257)),
                    ("expected".to_owned(), ParamValue::UInt(3)),
                    ("got".to_owned(), ParamValue::Int(5)),
                ],
            },
            pid: Some(257),
            packet: None,
            program: None,
            arrival: None,
            cause: None,
            arrival_source: None,
            segment: None,
            manifest: None,
            box_pos: None,
        }
    }

    #[test]
    fn rows_follow_the_language() {
        let fr = TextExport::new(Locale::Fr);
        let mut out = String::new();
        fr.row(&mut out, &row());
        assert_eq!(
            out,
            "Erreur\tTransport\tcc\t3\t376\tRupture du compteur de continuité sur le PID\u{a0}257\u{a0}: \
             attendu\u{a0}3, reçu\u{a0}5.\n"
        );
        let en = TextExport::new(Locale::En);
        let global = ReportRow {
            frame: None,
            offset: None,
            severity: Severity::Info,
            family: FamilyName::File,
            description: MsgRef {
                id: "absent-du-catalogue".to_owned(),
                params: vec![("x".to_owned(), ParamValue::Text("a\tb\nc".to_owned()))],
            },
            ..row()
        };
        let mut out = String::new();
        en.row(&mut out, &global);
        assert_eq!(out, "Information\tFile\tcc\t—\t—\tabsent-du-catalogue\n");
    }

    /// RPT.ARRIVAL.01 : un message marqué dit, après sa description, que son heure d'arrivée est
    /// estimée ; un message sans marque n'a rien.
    #[ma_trace::covers("RPT.ARRIVAL.01")]
    #[test]
    fn estimated_rows_say_so_after_the_description() {
        let marked = ReportRow {
            arrival_source: Some(ArrivalSource::Estimated),
            ..row()
        };
        let fr = TextExport::new(Locale::Fr);
        let mut out = String::new();
        fr.row(&mut out, &marked);
        assert!(
            out.ends_with("reçu\u{a0}5. (heure d'arrivée estimée d'après les PCR)\n"),
            "{out}"
        );
        let en = TextExport::new(Locale::En);
        let mut out = String::new();
        en.row(&mut out, &marked);
        assert!(
            out.ends_with(" (arrival time estimated from the PCRs)\n"),
            "{out}"
        );
        let mut out = String::new();
        en.row(&mut out, &row());
        assert!(!out.contains("estimated"), "{out}");
    }

    /// RPT.ARRIVAL.01 : l'en-tête d'un TS dit, après les compteurs, que l'heure d'arrivée est
    /// estimée ; sans heure d'arrivée (ES), aucune ligne.
    #[ma_trace::covers("RPT.ARRIVAL.01")]
    #[test]
    fn header_says_the_arrival_source() {
        let counts = ReportCounts {
            errors: 0,
            warnings: 0,
            infos: 0,
            muted: 0,
            runs: vec![0],
        };
        let filter = ReportFilter::default();
        let fr = TextExport::new(Locale::Fr);
        let h = fr.header(
            "f.ts",
            "d",
            &filter,
            &counts,
            Some(ArrivalSource::Estimated),
            None,
        );
        let lines: Vec<&str> = h.lines().collect();
        assert_eq!(lines.len(), 7, "{h}");
        assert_eq!(lines[4], "Heure d'arrivée\u{a0}: estimée d'après les PCR");
        assert_eq!(lines[5], "");
        let en = TextExport::new(Locale::En);
        let h = en.header(
            "f.ts",
            "d",
            &filter,
            &counts,
            Some(ArrivalSource::Estimated),
            None,
        );
        assert_eq!(
            h.lines().nth(4),
            Some("Arrival time: estimated from the PCRs")
        );
        let h = en.header("f.264", "d", &filter, &counts, None, None);
        assert_eq!(h.lines().count(), 6, "{h}");
    }

    /// Un contrôle pas fini est dit, avec sa raison ; fini, rien.
    #[ma_trace::covers("VCONF.RUN.01")]
    #[test]
    fn header_says_an_unfinished_check() {
        let check = |video, pass, wait| VideoCheck {
            video,
            pass,
            wait,
            unjudged: None,
        };
        let said =
            |lang, checks: &[VideoCheck], ts| TextExport::new(lang).with_checks(checks, ts).checks;
        let off = check(1, PassState::Off, Some(AnalysisWait::RemoteMedia));
        assert_eq!(
            said(Locale::Fr, std::slice::from_ref(&off), false),
            [
                "Contrôle de conformité vidéo\u{a0}: pas fait (fichier distant\u{a0}: il se lance à la demande)"
            ]
        );
        let all = [
            check(0x100, PassState::Cancelled { percent: 40 }, None),
            check(0x101, PassState::Done, None),
            check(0x102, PassState::Failed { percent: 7 }, None),
        ];
        assert_eq!(
            said(Locale::Fr, &all, true),
            [
                "Contrôle de conformité vidéo (PID 0x0100)\u{a0}: annulé à 40\u{a0}%",
                "Contrôle de conformité vidéo (PID 0x0102)\u{a0}: en échec à 7\u{a0}%",
            ]
        );
        assert_eq!(
            said(Locale::En, &all[..2], false),
            ["Video conformance check (track 256): cancelled at 40%"]
        );
    }

    #[test]
    fn header_names_the_filter_and_the_counts() {
        let counts = ReportCounts {
            errors: 2,
            warnings: 1,
            infos: 0,
            muted: 0,
            runs: vec![0],
        };
        let fr = TextExport::new(Locale::Fr);
        let h = fr.header(
            "/x/tr_cc.ts",
            "2026-12-11T10:00:00Z",
            &ReportFilter::default(),
            &counts,
            None,
            None,
        );
        let lines: Vec<&str> = h.lines().collect();
        assert_eq!(lines.len(), 6, "{h}");
        assert_eq!(lines[0], "Rapport d'analyse\u{a0}: /x/tr_cc.ts");
        assert!(lines[1].ends_with("2026-12-11T10:00:00Z"), "{h}");
        assert_eq!(lines[2], "Filtre\u{a0}: aucun (tous les messages)");
        assert_eq!(
            lines[3],
            "Messages\u{a0}: 2\u{a0}erreurs, 1\u{a0}avertissement, 0\u{a0}information"
        );
        assert_eq!(lines[4], "");
        assert_eq!(
            lines[5],
            "Type\tFamille\tSous-famille\tImage\tPosition\tDescription"
        );
        let filter = ReportFilter {
            severities: vec![Severity::Error, Severity::Warning],
            families: vec![FamilyName::Tr101290],
            sub_families: vec!["p1".to_owned()],
            pids: vec![PidFilter::Pid { pid: 0x101 }, PidFilter::None],
            ids: vec!["ts-cc-gap".to_owned()],
            text: Some("continuité".to_owned()),
            manifest: None,
        };
        let en = TextExport::new(Locale::En);
        let h = en.header("f.ts", "d", &filter, &counts, None, None);
        let line = h.lines().nth(2).unwrap();
        assert_eq!(
            line,
            "Filter: types Error, Warning; families TR 101 290; subfamilies p1; \
             PIDs 0x0101, no PID; identifiers ts-cc-gap; text “continuité”"
        );
        assert_eq!(
            h.lines().nth(3).unwrap(),
            "Messages: 2 errors, 1 warning, 0 info messages"
        );
        let one = ReportCounts {
            errors: 1,
            warnings: 0,
            infos: 1,
            ..counts.clone()
        };
        let h = en.header("f.ts", "d", &ReportFilter::default(), &one, None, None);
        assert_eq!(
            h.lines().nth(3).unwrap(),
            "Messages: 1 error, 0 warnings, 1 info message"
        );
        let fr_filter = fr.header("f.ts", "d", &filter, &counts, None, None);
        assert!(
            fr_filter
                .lines()
                .nth(2)
                .unwrap()
                .contains("Erreur, Avertissement\u{202f}; familles"),
            "{fr_filter}"
        );
    }

    /// Rappel du filtre par ligne de manifeste (Tâche 17c), dans les deux langues, combiné à un
    /// autre critère ; jamais d'URL (la playlist est nommée par sa nature et son rang).
    #[ma_trace::covers("UI.MANIFEST.01", "RPT.EXPORT.01")]
    #[test]
    fn header_names_the_manifest_line() {
        let counts = ReportCounts {
            errors: 1,
            warnings: 0,
            infos: 0,
            muted: 0,
            runs: vec![0],
        };
        let at = |playlist, line| ReportFilter {
            manifest: Some(ManifestPos {
                playlist,
                line,
                path: None,
            }),
            ..ReportFilter::default()
        };
        let fr = TextExport::new(Locale::Fr);
        let en = TextExport::new(Locale::En);
        let line = |x: &TextExport, f: &ReportFilter| {
            x.header("f.m3u8", "d", f, &counts, None, None)
                .lines()
                .nth(2)
                .unwrap()
                .to_owned()
        };
        // Sans manifeste : noms de repli de l'interface (« Variante 2 », « Rendu 1 »).
        let variant = at(ManifestRef::Variant { variant: 2 }, 37);
        assert_eq!(
            line(&fr, &variant),
            "Filtre\u{a0}: ligne\u{a0}37 de Variante 2"
        );
        assert_eq!(line(&en, &variant), "Filter: line 37 of Variant 2");
        // Numéro groupé comme la pastille (`formatInt`).
        assert_eq!(
            line(&fr, &at(ManifestRef::Master, 1_234)),
            "Filtre\u{a0}: ligne\u{a0}1\u{202f}234 de Maître"
        );
        assert_eq!(
            line(&en, &at(ManifestRef::Master, 1_234_567)),
            "Filter: line 1,234,567 of Master"
        );
        assert_eq!(
            line(&en, &at(ManifestRef::Rendition { rendition: 1 }, 5)),
            "Filter: line 5 of Rendition 1"
        );
        let both = ReportFilter {
            severities: vec![Severity::Error],
            ..variant
        };
        assert_eq!(
            line(&en, &both),
            "Filter: types Error; line 37 of Variant 2"
        );
    }

    /// Débit d'une variante sans hauteur : même texte que `bandwidthLabel` de l'interface.
    #[test]
    fn bandwidth_labels_follow_the_interface() {
        assert_eq!(bandwidth_label(800_000, Locale::Fr), "800 kb/s");
        assert_eq!(bandwidth_label(999_499, Locale::En), "999 kb/s");
        assert_eq!(bandwidth_label(6_000_000, Locale::Fr), "6 Mb/s");
        assert_eq!(bandwidth_label(2_500_000, Locale::Fr), "2,5 Mb/s");
        assert_eq!(bandwidth_label(2_345_678, Locale::En), "2.35 Mb/s");
        assert_eq!(bandwidth_label(1_234_000_000, Locale::En), "1,234 Mb/s");
        assert_eq!(grouped(0, Locale::Fr), "0");
        assert_eq!(grouped(999, Locale::En), "999");
        assert_eq!(grouped(1_000, Locale::Fr), "1\u{202f}000");
    }
}
