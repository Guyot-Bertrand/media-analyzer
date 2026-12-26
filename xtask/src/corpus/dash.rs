//! Corpus DASH (M8d, Tâche 2) : recettes et vérifications des entrées de feature `dash`.
//!
//! Chaque entrée est un dossier `<nom>/` avec son MPD (`[file.dash] mpd`), ses init et ses
//! segments. Les sources sont celles de `hls_ts_ref` (640×360 et 320×180 H.264 à 25 i/s, AAC),
//! découpées par le muxeur `dash` de `FFmpeg` 6.1.1 (`-seg_duration 2`, sorties `bitexact`, un
//! fil d'encodage) ; les entrées « écrites » réécrivent le MPD (et au besoin les segments) d'une entrée
//! déjà générée. La génération écrit `<nom>.part/`, le vérifie ([`check`]) puis le met en place.
//! Empreinte (`fingerprint`) : celle des fichiers du dossier, chemins relatifs compris
//! (`mp4::files_bytes`), pour toute entrée.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, bail};
use ma_testkit::bmff;

use super::mp4::{BITEXACT, emsg_spec, ffmpeg, files_bytes, run_tool};
use super::{Entry, fnv1a64, non_empty, tmp_path};

/// Recette d'une entrée DASH, choisie par son nom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// Encodage direct par le muxeur `dash` (options de [`mux_args`]).
    Mux,
    /// `SegmentList` sur les segments de `dash_template_number`.
    List,
    /// `EventStream`, `InbandEventStream` et `emsg` sur `dash_template_number`.
    Events,
    /// Copie fautive de `dash_template_number`.
    Faults,
    /// MPD MPEG-2 TS sur les segments de `hls_ts_ref`.
    Ts,
    /// Deux Period : `dash_template_number` (vidéo 0 et audio) puis `mp4_hevc`.
    MultiPeriod,
    /// Source claire de `mp4_cenc` chiffrée en fMP4, découpée, `ContentProtection`.
    Protected,
    /// MPD dynamique à deux Period, segments hors de la fenêtre gardés sur le disque.
    Dynamic,
}

/// Recette de l'entrée `e` ; erreur pour un nom inconnu.
pub(super) fn kind(e: &Entry) -> anyhow::Result<Kind> {
    Ok(match e.name.as_str() {
        "dash_template_number"
        | "dash_template_time"
        | "dash_timeline_number"
        | "dash_single_file" => Kind::Mux,
        "dash_list" => Kind::List,
        "dash_events" => Kind::Events,
        "dash_faults" => Kind::Faults,
        "dash_ts" => Kind::Ts,
        "dash_multiperiod" => Kind::MultiPeriod,
        "dash_protected" => Kind::Protected,
        "dash_dynamic" => Kind::Dynamic,
        other => bail!("{other} : pas de recette DASH"),
    })
}

/// Initialisation et segments nommés par le muxeur `dash` (adressage `$Number$`).
const INIT_NAME: &str = "init-$RepresentationID$.m4s";
const SEG_NUMBER: &str = "seg-$RepresentationID$-$Number$.m4s";
const SEG_TIME: &str = "seg-$RepresentationID$-$Time$.m4s";

/// Options du muxeur `dash` propres à l'entrée.
fn mux_args(e: &Entry) -> anyhow::Result<Vec<&'static str>> {
    Ok(match e.name.as_str() {
        "dash_template_number" => vec![
            "-use_template",
            "1",
            "-use_timeline",
            "0",
            "-init_seg_name",
            INIT_NAME,
            "-media_seg_name",
            SEG_NUMBER,
        ],
        "dash_template_time" => vec![
            "-use_template",
            "1",
            "-use_timeline",
            "1",
            "-init_seg_name",
            INIT_NAME,
            "-media_seg_name",
            SEG_TIME,
        ],
        "dash_timeline_number" | "dash_dynamic" => vec![
            "-use_template",
            "1",
            "-use_timeline",
            "1",
            "-init_seg_name",
            INIT_NAME,
            "-media_seg_name",
            SEG_NUMBER,
        ],
        "dash_single_file" => vec!["-single_file", "1", "-global_sidx", "1"],
        other => bail!("{other} : pas d'encodage DASH"),
    })
}

fn layout(e: &Entry) -> anyhow::Result<&ma_testkit::DashLayout> {
    e.dash
        .as_ref()
        .with_context(|| format!("{} : [file.dash] attendu", e.name))
}

/// Dossier d'une entrée DASH (celui de son MPD).
fn folder(mpd: &Path) -> anyhow::Result<&Path> {
    mpd.parent().context("MPD sans dossier")
}

/// Source d'une entrée écrite (`derived_from`), son dossier dans le corpus.
fn source_dir(e: &Entry, entries: &[Entry], dir: &Path) -> anyhow::Result<PathBuf> {
    let src = super::source_of(e, entries)?
        .with_context(|| format!("{} : `derived_from` attendu", e.name))?;
    let path = dir.join(&src.file);
    if !non_empty(&path) {
        bail!("{} : source {} absente", e.name, src.name);
    }
    Ok(folder(&path)?.to_path_buf())
}

/// Génère l'entrée `e` (MPD `mpd`) : dossier `<nom>.part`, vérifié, puis mis en place.
pub(super) fn generate(e: &Entry, mpd: &Path, entries: &[Entry], dir: &Path) -> anyhow::Result<()> {
    let out = folder(mpd)?;
    let part = tmp_path(out);
    if part.exists() {
        std::fs::remove_dir_all(&part)?;
    }
    std::fs::create_dir_all(&part)?;
    let name = mpd.file_name().context("MPD sans nom")?;
    let made = make(e, &part, entries, dir).and_then(|()| check(e, &part.join(name), dir));
    if let Err(err) = made {
        let _ = std::fs::remove_dir_all(&part);
        return Err(err);
    }
    if out.exists() {
        std::fs::remove_dir_all(out)?;
    }
    std::fs::rename(&part, out)?;
    Ok(())
}

fn make(e: &Entry, out: &Path, entries: &[Entry], dir: &Path) -> anyhow::Result<()> {
    let mpd_name = layout(e)?.mpd.clone();
    match kind(e)? {
        Kind::Mux => {
            encode(e, out, &mpd_name)?;
            match e.name.as_str() {
                "dash_single_file" => on_demand(out, &mpd_name),
                "dash_template_time" => names_from_timeline(out, &mpd_name),
                _ => Ok(()),
            }
        }
        Kind::List | Kind::Events | Kind::Faults => {
            let src = source_dir(e, entries, dir)?;
            copy_files(&src, out)?;
            let text = std::fs::read_to_string(out.join(&mpd_name))?;
            let text = match kind(e)? {
                Kind::List => to_segment_list(&text, out)?,
                Kind::Events => with_events(e, &text, out)?,
                _ => with_faults(&text, out)?,
            };
            Ok(std::fs::write(out.join(&mpd_name), text)?)
        }
        Kind::Ts => make_ts(e, out, &mpd_name, entries, dir),
        Kind::MultiPeriod => make_multiperiod(e, out, &mpd_name, entries, dir),
        Kind::Protected => make_protected(e, out, &mpd_name, entries, dir),
        Kind::Dynamic => {
            encode(e, out, &mpd_name)?;
            make_dynamic(out, &mpd_name)
        }
    }
}

/// Copie des fichiers (sans sous-dossier) de `from` dans `to`.
fn copy_files(from: &Path, to: &Path) -> anyhow::Result<()> {
    for d in std::fs::read_dir(from)? {
        let d = d?;
        if d.file_type()?.is_file() {
            std::fs::copy(d.path(), to.join(d.file_name()))?;
        }
    }
    Ok(())
}

/// Fils de x264 : un seul. À plusieurs, sous débit borné (`-maxrate`), sa sortie change d'une
/// exécution à l'autre, et l'empreinte avec elle.
const REPRODUCIBLE_THREADS: &str = "1";

/// Son retiré de la fin des entrées à `@duration` (`$Number$`) : l'AAC du muxeur se coupe un peu
/// avant chaque multiple de 2 s, donc un son aussi long que l'image finit dans un segment de plus
/// que ceux que le MPD calcule, que rien n'adresse.
const AUDIO_TRIM_MS: u32 = 100;

/// Durée du son de l'entrée `e`, d'une durée d'image de `secs`, en secondes.
fn audio_secs(e: &Entry, secs: u32) -> String {
    let trim = if e.name == "dash_template_number" {
        AUDIO_TRIM_MS
    } else {
        0
    };
    let ms = secs * 1000 - trim;
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

/// Encode la source de `hls_ts_ref` (deux vidéos, AAC) par le muxeur `dash` dans `out`.
fn encode(e: &Entry, out: &Path, mpd_name: &str) -> anyhow::Result<()> {
    let secs = e.frames / e.fps;
    let gop = e.gop.to_string();
    let mut cmd: Command = ffmpeg();
    cmd.current_dir(out)
        .args(["-f", "lavfi", "-i"])
        .arg(format!(
            "testsrc2=size={}:rate={}:duration={secs}",
            e.size, e.fps
        ))
        .args(["-f", "lavfi", "-i"])
        .arg(format!(
            "sine=frequency=1000:sample_rate=48000:duration={}",
            audio_secs(e, secs)
        ));
    let videos: Vec<&ma_testkit::DashRepresentation> = e
        .representation
        .iter()
        .filter(|r| r.kind == "video")
        .collect();
    let mut graph = format!("[0:v]split={}", videos.len());
    for i in 0..videos.len() {
        let _ = write!(graph, "[s{i}]");
    }
    for (i, v) in videos.iter().enumerate() {
        let (w, h) = super::parse_dims(&v.size)?;
        let _ = write!(
            graph,
            ";[s{i}]scale={w}:{h},{}[v{i}]",
            super::code_filter(w, h, e.code_modulo, "yuv420p")
        );
    }
    cmd.args(["-filter_complex", &graph]);
    for i in 0..videos.len() {
        cmd.args(["-map", &format!("[v{i}]")]);
    }
    cmd.args(["-map", "1:a"])
        .args([
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-profile:v",
            "high",
        ])
        .args(["-pix_fmt", "yuv420p", "-bf", &e.bframes.to_string()])
        .args(["-g", &gop, "-keyint_min", &gop, "-sc_threshold", "0"])
        .args(["-threads", REPRODUCIBLE_THREADS]);
    for (i, v) in videos.iter().enumerate() {
        let rate = v.bitrate.to_string();
        cmd.args([&format!("-b:v:{i}"), &rate])
            .args([&format!("-maxrate:v:{i}"), &rate])
            .args([&format!("-bufsize:v:{i}"), &rate]);
    }
    cmd.args(["-c:a", "aac", "-b:a", "64k", "-ac", "2"])
        .args(BITEXACT)
        .args(["-f", "dash", "-seg_duration", "2"])
        .args(["-adaptation_sets", "id=0,streams=v id=1,streams=a"])
        .args(mux_args(e)?)
        .arg(mpd_name);
    run_tool(&mut cmd).map(drop)
}

/// Valeur de l'attribut `name` de la ligne (ou balise) `line`.
fn attr<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    let mut from = 0;
    while let Some(i) = line[from..].find(&key) {
        let at = from + i;
        if line[..at].ends_with(char::is_whitespace) {
            let v = at + key.len();
            let end = line[v..].find('"')?;
            return Some(&line[v..v + end]);
        }
        from = at + key.len();
    }
    None
}

/// `dash_template_time` : `FFmpeg` nomme le 1er segment audio d'après son vrai premier instant
/// (-1024, amorçage de l'AAC) mais écrit `t="0"` dans la timeline. Chaque segment prend le nom que
/// son `S` donne à `$Time$`.
fn names_from_timeline(out: &Path, mpd_name: &str) -> anyhow::Result<()> {
    let text = std::fs::read_to_string(out.join(mpd_name))?;
    for (rep, segments) in timelines(period_block(&text)?)? {
        let have = segment_times(out, &rep)?;
        if have.len() != segments.len() {
            bail!(
                "Representation {rep} : {} segments, {} dans la timeline",
                have.len(),
                segments.len()
            );
        }
        for (old, (new, _)) in have.into_iter().zip(segments) {
            if old == i128::from(new) {
                continue;
            }
            let to = out.join(format!("seg-{rep}-{new}.m4s"));
            if to.exists() {
                bail!("{} existe déjà", to.display());
            }
            std::fs::rename(out.join(format!("seg-{rep}-{old}.m4s")), to)?;
        }
    }
    Ok(())
}

/// Instants des noms `seg-<rep>-<t>.m4s` du dossier, croissants.
fn segment_times(out: &Path, rep: &str) -> anyhow::Result<Vec<i128>> {
    let prefix = format!("seg-{rep}-");
    let mut times = Vec::new();
    for d in std::fs::read_dir(out)? {
        let name = d?.file_name();
        let name = name.to_string_lossy();
        if let Some(t) = name
            .strip_prefix(&prefix)
            .and_then(|x| x.strip_suffix(".m4s"))
        {
            times.push(t.parse().with_context(|| name.to_string())?);
        }
    }
    times.sort_unstable();
    Ok(times)
}

/// `dash_single_file` : si `FFmpeg` n'écrit pas `SegmentBase` + `indexRange` (6.1.1 écrit une
/// `SegmentList` à `mediaRange`), chaque Representation reçoit un `SegmentBase` tiré du `sidx`
/// global de son fichier (`BaseURL`) ; profil passé à `isoff-on-demand:2011`.
pub(crate) fn on_demand(out: &Path, mpd_name: &str) -> anyhow::Result<()> {
    let path = out.join(mpd_name);
    let text = std::fs::read_to_string(&path)?;
    let mut res = String::with_capacity(text.len());
    let mut base: Option<String> = None;
    let mut skipping = false;
    for line in text.lines() {
        let t = line.trim();
        if skipping {
            if t.starts_with("</SegmentList") {
                skipping = false;
            }
            continue;
        }
        if t.starts_with("<BaseURL>") {
            base = t
                .strip_prefix("<BaseURL>")
                .and_then(|s| s.strip_suffix("</BaseURL>"))
                .map(str::to_owned);
        }
        if t.starts_with("<SegmentList") {
            let file = base.take().context("SegmentList sans BaseURL")?;
            let b = std::fs::read(out.join(&file))?;
            let tops = bmff::top_level(&b);
            let &(at, _, size) = tops
                .iter()
                .find(|x| x.1 == *b"sidx")
                .with_context(|| format!("{file} : sidx attendu"))?;
            let indent = &line[..line.len() - line.trim_start().len()];
            let _ = writeln!(
                res,
                "{indent}<SegmentBase indexRange=\"{at}-{}\">",
                at + size - 1
            );
            let _ = writeln!(res, "{indent}\t<Initialization range=\"0-{}\" />", at - 1);
            let _ = writeln!(res, "{indent}</SegmentBase>");
            skipping = !t.ends_with("/>");
            continue;
        }
        res.push_str(line);
        res.push('\n');
    }
    let res = res.replace(
        "urn:mpeg:dash:profile:isoff-live:2011",
        "urn:mpeg:dash:profile:isoff-on-demand:2011",
    );
    Ok(std::fs::write(path, res)?)
}

/// Chemin du segment `k` de la Representation `rep` (`p1-<id>` : Period 1 de `dash_multiperiod`,
/// dossier `p1/`).
fn seg_path(out: &Path, rep: &str, k: u64) -> PathBuf {
    match rep.strip_prefix("p1-") {
        Some(id) => out.join(format!("p1/seg-{id}-{k}.m4s")),
        None => out.join(format!("seg-{rep}-{k}.m4s")),
    }
}

/// Borne des segments comptés par Representation.
const MAX_SEGMENTS: u64 = 10_000;

/// Nombre de segments `seg-<rep>-<k>.m4s` (k = 1, 2…) du dossier.
fn numbered_segments(out: &Path, rep: &str) -> u64 {
    (1..=MAX_SEGMENTS)
        .take_while(|k| seg_path(out, rep, *k).is_file())
        .count() as u64
}

/// `dash_list` : chaque `SegmentTemplate` devient une `SegmentList` qui énumère les segments
/// du dossier (`Initialization` + `SegmentURL`) ; profil passé à `isoff-main:2011`, compatible
/// avec une `SegmentList` (`isoff-live` exige un `SegmentTemplate` ; Ruling 11).
fn to_segment_list(text: &str, out: &Path) -> anyhow::Result<String> {
    let mut res = String::with_capacity(text.len() * 2);
    let mut rep: Option<String> = None;
    let mut skipping = false;
    for line in text.lines() {
        let t = line.trim();
        if skipping {
            if t.starts_with("</SegmentTemplate") {
                skipping = false;
            }
            continue;
        }
        if t.starts_with("<Representation") {
            rep = attr(t, "id").map(str::to_owned);
        }
        if t.starts_with("<SegmentTemplate") {
            let id = rep.clone().context("SegmentTemplate hors Representation")?;
            let indent = &line[..line.len() - t.len()];
            let n = numbered_segments(out, &id);
            if n == 0 {
                bail!("Representation {id} : aucun segment");
            }
            let _ = writeln!(
                res,
                "{indent}<SegmentList timescale=\"{}\" duration=\"{}\" startNumber=\"1\">",
                attr(t, "timescale").context("timescale")?,
                attr(t, "duration").context("duration")?
            );
            let _ = writeln!(
                res,
                "{indent}\t<Initialization sourceURL=\"init-{id}.m4s\" />"
            );
            for k in 1..=n {
                let _ = writeln!(res, "{indent}\t<SegmentURL media=\"seg-{id}-{k}.m4s\" />");
            }
            let _ = writeln!(res, "{indent}</SegmentList>");
            skipping = !t.ends_with("/>");
            continue;
        }
        res.push_str(line);
        res.push('\n');
    }
    Ok(res.replace(
        "urn:mpeg:dash:profile:isoff-live:2011",
        "urn:mpeg:dash:profile:isoff-main:2011",
    ))
}

/// Schéma SCTE-35 des événements DASH (XML et `emsg`).
const SCTE35_SCHEME: &str = "urn:scte:scte35:2013:xml";

/// `dash_events` : `EventStream` SCTE-35 de deux `Event` en tête de la Period,
/// `InbandEventStream` SCTE-35 déclaré dans l'`AdaptationSet` vidéo, et les `emsg` du manifeste
/// (`variant` = rang de la Representation, `segment` = numéro) écrits après le `styp`.
fn with_events(e: &Entry, text: &str, out: &Path) -> anyhow::Result<String> {
    for m in &e.emsg {
        let rep = m.variant.context("emsg : `variant` attendu")?;
        let k = m.segment.context("emsg : `segment` attendu")?;
        let path = out.join(format!("seg-{rep}-{k}.m4s"));
        let mut seg = std::fs::read(&path).with_context(|| format!("{}", path.display()))?;
        let after = bmff::top_level(&seg)
            .first()
            .filter(|t| t.1 == *b"styp")
            .map_or(0, |t| t.0 + t.2);
        bmff::insert_top(&mut seg, after, &bmff::emsg_box(&emsg_spec(m)?));
        std::fs::write(&path, seg)?;
    }
    let period = text.find("<Period").context("Period attendue")?;
    let period_end = period + text[period..].find('>').context("Period non fermée")? + 1;
    let set = text
        .find("<AdaptationSet")
        .context("AdaptationSet attendu")?;
    let set_end = set + text[set..].find('>').context("AdaptationSet non fermé")? + 1;
    let stream = format!(
        "\n\t\t<EventStream schemeIdUri=\"{SCTE35_SCHEME}\" timescale=\"1000\">\n\
         \t\t\t<Event presentationTime=\"3000\" duration=\"2000\" id=\"1\" />\n\
         \t\t\t<Event presentationTime=\"8000\" duration=\"2000\" id=\"2\" />\n\
         \t\t</EventStream>"
    );
    let inband = format!(
        "\n\t\t\t<InbandEventStream schemeIdUri=\"{}\" value=\"\" />",
        super::mp4::SCHEME_SCTE35
    );
    Ok(format!(
        "{}{stream}{}{inband}{}",
        &text[..period_end],
        &text[period_end..set_end],
        &text[set_end..]
    ))
}

/// `timescale` du `mdhd` de la 1re piste de l'init `b`.
fn track_timescale(b: &[u8]) -> anyhow::Result<u32> {
    let (o, _) = *bmff::find_boxes(b, &[*b"moov", *b"trak", *b"mdia", *b"mdhd"])
        .first()
        .context("mdhd attendu")?;
    let body = o + 8;
    let at = if b[body] == 1 { body + 20 } else { body + 12 };
    Ok(u32::from_be_bytes(b[at..at + 4].try_into()?))
}

/// Segment retiré de `dash_faults` (Representation 0).
pub(super) const FAULT_REMOVED: (&str, u32) = ("0", 3);
/// Segment décalé de `dash_faults` (Representation 1) et décalage en millisecondes.
pub(super) const FAULT_SHIFTED: (&str, u32) = ("1", 3);
const FAULT_SHIFT_MS: u64 = 200;
/// `codecs` faux de la Representation 0 et largeur fausse de la Representation 1.
const FAULT_CODECS: &str = "avc1.4d401f";
const FAULT_WIDTH: &str = "352";

/// `dash_faults` : segment 3 de `0` retiré, `tfdt` du segment 3 de `1` avancé de 200 ms,
/// `codecs` de `0` et `width` de `1` faux ; `segmentAlignment="true"` gardé.
fn with_faults(text: &str, out: &Path) -> anyhow::Result<String> {
    if !text.contains("segmentAlignment=\"true\"") {
        bail!("segmentAlignment=\"true\" attendu");
    }
    std::fs::remove_file(out.join(format!("seg-{}-{}.m4s", FAULT_REMOVED.0, FAULT_REMOVED.1)))?;
    let ts = track_timescale(&std::fs::read(
        out.join(format!("init-{}.m4s", FAULT_SHIFTED.0)),
    )?)?;
    let path = out.join(format!("seg-{}-{}.m4s", FAULT_SHIFTED.0, FAULT_SHIFTED.1));
    let mut seg = std::fs::read(&path)?;
    let moofs = bmff::top_level(&seg)
        .iter()
        .filter(|t| t.1 == *b"moof")
        .count();
    let delta = i64::try_from(u64::from(ts) * FAULT_SHIFT_MS / 1000)?;
    for f in 0..moofs {
        bmff::shift_tfdt(&mut seg, f, delta);
    }
    std::fs::write(&path, seg)?;
    let mut res = String::with_capacity(text.len());
    for line in text.lines() {
        let t = line.trim();
        let mut l = line.to_owned();
        if t.starts_with("<Representation") {
            match attr(t, "id") {
                Some("0") => {
                    let c = attr(t, "codecs").context("codecs")?;
                    l = l.replacen(
                        &format!("codecs=\"{c}\""),
                        &format!("codecs=\"{FAULT_CODECS}\""),
                        1,
                    );
                }
                Some("1") => {
                    let w = attr(t, "width").context("width")?;
                    l = l.replacen(
                        &format!("width=\"{w}\""),
                        &format!("width=\"{FAULT_WIDTH}\""),
                        1,
                    );
                }
                _ => {}
            }
        }
        res.push_str(&l);
        res.push('\n');
    }
    Ok(res)
}

/// `dash_ts` : MPD `mp2t-simple` sur les segments des deux variantes de `hls_ts_ref`
/// (`v<n>/seg<k>.ts`, `k` à partir de 0 : `$Number$` avec `startNumber="0"`) ; `BANDWIDTH` et
/// `CODECS` repris de la playlist maître.
fn make_ts(
    e: &Entry,
    out: &Path,
    mpd_name: &str,
    entries: &[Entry],
    dir: &Path,
) -> anyhow::Result<()> {
    let src = source_dir(e, entries, dir)?;
    let master = std::fs::read_to_string(src.join("master.m3u8"))?;
    let infs: Vec<&str> = master
        .lines()
        .filter(|l| l.starts_with("#EXT-X-STREAM-INF:"))
        .collect();
    if infs.len() != e.representation.len() {
        bail!(
            "{} variantes dans hls_ts_ref, {} Representations",
            infs.len(),
            e.representation.len()
        );
    }
    let mut reps = String::new();
    for (n, (inf, r)) in infs.iter().zip(&e.representation).enumerate() {
        if r.id != n.to_string() {
            bail!("Representation {n} : id « {n} » attendu");
        }
        std::fs::create_dir_all(out.join(format!("v{n}")))?;
        for k in 0..r.segments {
            let name = format!("v{n}/seg{k}.ts");
            std::fs::copy(src.join(&name), out.join(&name))
                .with_context(|| format!("hls_ts_ref/{name}"))?;
        }
        let bw = inf
            .split(&[':', ','][..])
            .find_map(|p| p.strip_prefix("BANDWIDTH="))
            .context("BANDWIDTH")?;
        let codecs = inf
            .split("CODECS=\"")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .map(|c| format!(" codecs=\"{c}\""))
            .unwrap_or_default();
        let (w, h) = super::parse_dims(&r.size)?;
        let _ = writeln!(
            reps,
            "\t\t\t<Representation id=\"{n}\"{codecs} bandwidth=\"{bw}\" width=\"{w}\" height=\"{h}\" />"
        );
    }
    let secs = e.frames / e.fps;
    let text = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" profiles=\"urn:mpeg:dash:profile:mp2t-simple:2011\" \
         type=\"static\" mediaPresentationDuration=\"PT{secs}.0S\" maxSegmentDuration=\"PT2.0S\" minBufferTime=\"PT4.0S\">\n\
         \t<Period id=\"0\" start=\"PT0.0S\">\n\
         \t\t<AdaptationSet id=\"0\" contentType=\"video\" mimeType=\"video/mp2t\" segmentAlignment=\"true\" startWithSAP=\"1\">\n\
         \t\t\t<SegmentTemplate timescale=\"1000\" duration=\"2000\" media=\"v$RepresentationID$/seg$Number$.ts\" startNumber=\"0\" />\n\
         {reps}\t\t</AdaptationSet>\n\
         \t</Period>\n\
         </MPD>\n"
    );
    Ok(std::fs::write(out.join(mpd_name), text)?)
}

/// Bloc `<Period …>` … `</Period>` (lignes comprises) du MPD `text`.
fn period_block(text: &str) -> anyhow::Result<&str> {
    let start = text.find("<Period").context("Period attendue")?;
    let start = text[..start].rfind('\n').map_or(0, |i| i + 1);
    let end = text.find("</Period>").context("Period non fermée")? + "</Period>".len();
    Ok(&text[start..end])
}

/// Durée `PT<s>S` d'un attribut `mediaPresentationDuration`, en secondes.
fn presentation_secs(text: &str) -> anyhow::Result<f64> {
    let v = attr(text, "mediaPresentationDuration").context("mediaPresentationDuration")?;
    v.strip_prefix("PT")
        .and_then(|x| x.strip_suffix('S'))
        .context("durée PT<s>S attendue")?
        .parse()
        .context("durée")
}

/// Lignes de `block` sans les Representations dont l'`id` est dans `drop`.
fn without_reps(block: &str, drop: &[&str]) -> String {
    let mut res = String::new();
    let mut skipping = false;
    for line in block.lines() {
        let t = line.trim();
        if t.starts_with("<Representation") && attr(t, "id").is_some_and(|i| drop.contains(&i)) {
            skipping = !t.ends_with("/>");
            continue;
        }
        if skipping {
            if t.starts_with("</Representation") {
                skipping = false;
            }
            continue;
        }
        res.push_str(line);
        res.push('\n');
    }
    res
}

/// `dash_multiperiod` : Period 0 = Representations 0 (vidéo 640×360) et 2 (audio) de
/// `dash_template_number` ; Period 1 = `mp4_hevc` passé au muxeur `dash` en `-c copy`, dans
/// `p1/`, Representations renommées `p1-<id>` (modèles écrits avec l'`id` d'origine).
fn make_multiperiod(
    e: &Entry,
    out: &Path,
    mpd_name: &str,
    entries: &[Entry],
    dir: &Path,
) -> anyhow::Result<()> {
    let src = source_dir(e, entries, dir)?;
    for d in std::fs::read_dir(&src)? {
        let n = d?.file_name();
        let n = n.to_string_lossy();
        if n.starts_with("init-0.")
            || n.starts_with("init-2.")
            || n.starts_with("seg-0-")
            || n.starts_with("seg-2-")
        {
            std::fs::copy(src.join(&*n), out.join(&*n))?;
        }
    }
    let source = entries
        .iter()
        .find(|x| x.name == "mp4_hevc")
        .context("mp4_hevc attendu au manifeste")?;
    let hevc = dir.join(&source.file);
    if !non_empty(&hevc) {
        bail!("mp4_hevc absent : le générer avant dash_multiperiod");
    }
    let ms = source.frames / source.fps * 1000 - AUDIO_TRIM_MS;
    let audio_secs = format!("{}.{:03}", ms / 1000, ms % 1000);
    let p1 = out.join("p1");
    std::fs::create_dir_all(&p1)?;
    run_tool(
        ffmpeg()
            .current_dir(&p1)
            .arg("-i")
            .arg(&hevc)
            // Son un peu plus court que l'image, comme celui de la Period 0 ([`AUDIO_TRIM_MS`]).
            .args(["-t", &audio_secs])
            .arg("-i")
            .arg(&hevc)
            .args(["-map", "0:v", "-map", "1:a", "-c", "copy"])
            .args(BITEXACT)
            .args(["-f", "dash", "-seg_duration", "2"])
            .args(["-adaptation_sets", "id=0,streams=v id=1,streams=a"])
            .args(["-use_template", "1", "-use_timeline", "0"])
            .args(["-init_seg_name", INIT_NAME, "-media_seg_name", SEG_NUMBER])
            .arg("p1.mpd"),
    )?;
    let first = std::fs::read_to_string(src.join(mpd_name))?;
    let second = std::fs::read_to_string(p1.join("p1.mpd"))?;
    std::fs::remove_file(p1.join("p1.mpd"))?;
    let (d0, d1) = (presentation_secs(&first)?, presentation_secs(&second)?);
    let p0 = without_reps(period_block(&first)?, &["1"]);
    let mut b1 = String::new();
    let mut rep = String::new();
    for line in period_block(&second)?.lines() {
        let t = line.trim();
        let mut l = line.to_owned();
        if t.starts_with("<Period") {
            l = l.replacen("id=\"0\"", "id=\"1\"", 1).replacen(
                "start=\"PT0.0S\"",
                &format!("start=\"PT{d0:.1}S\""),
                1,
            );
        } else if t.starts_with("<Representation") {
            attr(t, "id")
                .context("Representation sans id")?
                .clone_into(&mut rep);
            l = l.replacen(&format!("id=\"{rep}\""), &format!("id=\"p1-{rep}\""), 1);
        } else if t.starts_with("<SegmentTemplate") {
            l = l
                .replace("$RepresentationID$", &rep)
                .replace("=\"init-", "=\"p1/init-")
                .replace("=\"seg-", "=\"p1/seg-");
        }
        b1.push_str(&l);
        b1.push('\n');
    }
    let head_end = first.find(period_block(&first)?).context("Period")?;
    let tail_start = head_end + period_block(&first)?.len();
    let duration = format!("mediaPresentationDuration=\"PT{d0:.1}S\"");
    let period0 = "<Period id=\"0\" start=\"PT0.0S\">";
    if !first[..head_end].contains(&duration) || !p0.contains(period0) {
        bail!("MPD de FFmpeg : « {duration} » ou « {period0} » attendu");
    }
    let head = first[..head_end].replacen(
        &duration,
        &format!("mediaPresentationDuration=\"PT{:.1}S\"", d0 + d1),
        1,
    );
    let text = format!(
        "{head}{p0}{b1}{}",
        first[tail_start..].trim_start_matches('\n')
    );
    let text = text.replacen(
        period0,
        &format!("<Period id=\"0\" start=\"PT0.0S\" duration=\"PT{d0:.1}S\">"),
        1,
    );
    Ok(std::fs::write(out.join(mpd_name), text)?)
}

/// Systèmes DRM déclarés par `dash_protected` (`pssh` dans l'init et `cenc:pssh` du MPD).
const PROTECTED_SYSTEMS: [&str; 2] = ["Widevine", "PlayReady"];

/// Base64 (RFC 4648, avec remplissage).
fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(char::from(A[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// UUID « 8-4-4-4-12 » de 16 octets.
fn uuid(b: &[u8; 16]) -> String {
    let h = b.iter().fold(String::new(), |mut h, x| {
        let _ = write!(h, "{x:02x}");
        h
    });
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

/// `dash_protected` (R18) : la source claire de `mp4_cenc` découpée par le muxeur `dash` donne
/// le MPD ; chaque piste est chiffrée par le muxeur `mp4` fragmenté (clé et KID de `[file.cenc]`,
/// fragments de 2 s : sur image clé pour la vidéo), puis coupée en init (avec un `pssh` par
/// système) et segments (`moof` + `mdat`) aux noms du MPD, qui remplacent les segments clairs ;
/// `ContentProtection` `mp4protection` (`cenc`, `cenc:default_KID`) et un par système
/// (`cenc:pssh`) dans chaque `AdaptationSet`. `FFmpeg` 6.1.1 n'écrit ni `senc` ni `saiz`/`saio`
/// dans les fragments : seule l'init porte `encv`/`tenc` (vérifié, avec les `pssh`).
#[allow(clippy::too_many_lines)] // une recette : MPD, chiffrement par piste, découpe, MPD réécrit
fn make_protected(
    e: &Entry,
    out: &Path,
    mpd_name: &str,
    entries: &[Entry],
    dir: &Path,
) -> anyhow::Result<()> {
    let c = e.cenc.as_ref().context("[file.cenc] attendu")?;
    let src = super::source_of(e, entries)?
        .with_context(|| format!("{} : `derived_from` attendu", e.name))?;
    let source = dir.join(&src.file);
    if !non_empty(&source) {
        bail!("{} : source {} absente", e.name, src.name);
    }
    run_tool(
        ffmpeg()
            .current_dir(out)
            .arg("-i")
            .arg(&source)
            .args(["-map", "0", "-c", "copy"])
            .args(BITEXACT)
            .args(["-f", "dash", "-seg_duration", "2"])
            .args(["-adaptation_sets", "id=0,streams=v id=1,streams=a"])
            .args(["-use_template", "1", "-use_timeline", "0"])
            .args(["-init_seg_name", INIT_NAME, "-media_seg_name", SEG_NUMBER])
            .arg(mpd_name),
    )?;
    let kid: [u8; 16] = super::mp4::hex(&c.kid)?
        .try_into()
        .map_err(|_| anyhow::anyhow!("KID sur 16 octets attendu"))?;
    let mut pssh = Vec::new();
    for s in PROTECTED_SYSTEMS {
        let system = super::mp4::system_id(s)?;
        pssh.push((
            system,
            bmff::pssh_box(&bmff::PsshSpec {
                system,
                kids: vec![kid],
            }),
        ));
    }
    // Vidéo : fragment sur image clé après au moins 2 s ; audio (sans image clé) : tous les 2 s.
    let video = [
        "-movflags",
        "frag_keyframe+empty_moov+default_base_moof+skip_trailer",
        "-min_frag_duration",
        "2000000",
    ];
    let audio = [
        "-movflags",
        "empty_moov+default_base_moof+skip_trailer",
        "-frag_duration",
        "2000000",
    ];
    for (rep, map, frag) in [("0", "0:v", video), ("1", "0:a", audio)] {
        let enc = out.join(format!("enc-{rep}.mp4"));
        run_tool(
            ffmpeg()
                .arg("-i")
                .arg(&source)
                .args(["-map", map, "-c", "copy"])
                .args(BITEXACT)
                .args(["-encryption_scheme", super::mp4::ffmpeg_scheme(&c.scheme)?])
                .args(["-encryption_key", &c.key, "-encryption_kid", &c.kid])
                .args(frag)
                .args(["-f", "mp4"])
                .arg(&enc),
        )?;
        let b = std::fs::read(&enc)?;
        std::fs::remove_file(&enc)?;
        let tops = bmff::top_level(&b);
        let first = tops
            .iter()
            .find(|t| t.1 == *b"moof")
            .context("moof attendu")?
            .0;
        let mut init = b[..first].to_vec();
        for (_, p) in &pssh {
            bmff::append_to_moov(&mut init, p);
        }
        std::fs::write(out.join(format!("init-{rep}.m4s")), init)?;
        let moofs: Vec<usize> = tops
            .iter()
            .filter(|t| t.1 == *b"moof")
            .map(|t| t.0)
            .collect();
        // Segments clairs retirés : le découpage du chiffrement fait foi (l'audio du muxeur
        // `dash` a un dernier segment court de plus).
        for k in 1..=numbered_segments(out, rep) {
            std::fs::remove_file(seg_path(out, rep, k))?;
        }
        for (k, &at) in moofs.iter().enumerate() {
            let end = moofs.get(k + 1).copied().unwrap_or(b.len());
            std::fs::write(seg_path(out, rep, k as u64 + 1), &b[at..end])?;
        }
    }
    let text = std::fs::read_to_string(out.join(mpd_name))?;
    let mut res = String::with_capacity(text.len() * 2);
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("<MPD ") {
            res.push_str(&line.replacen("<MPD ", "<MPD xmlns:cenc=\"urn:mpeg:cenc:2013\" ", 1));
            res.push('\n');
            continue;
        }
        res.push_str(line);
        res.push('\n');
        if t.starts_with("<AdaptationSet") {
            let indent = format!("{}\t", &line[..line.len() - t.len()]);
            let _ = writeln!(
                res,
                "{indent}<ContentProtection schemeIdUri=\"urn:mpeg:dash:mp4protection:2011\" value=\"{}\" cenc:default_KID=\"{}\" />",
                c.scheme,
                uuid(&kid)
            );
            for (system, p) in &pssh {
                let _ = writeln!(
                    res,
                    "{indent}<ContentProtection schemeIdUri=\"urn:uuid:{}\">\n{indent}\t<cenc:pssh>{}</cenc:pssh>\n{indent}</ContentProtection>",
                    uuid(system),
                    base64(p)
                );
            }
        }
    }
    Ok(std::fs::write(out.join(mpd_name), res)?)
}

/// Segments de `dash_dynamic` : 5 avant la fenêtre (1 à 5), listés 6 à 8 (Period 0) puis 9 et
/// 10 (Period 1), 2 après (11 et 12).
const DYN_P0: std::ops::RangeInclusive<u64> = 6..=8;
const DYN_P1: std::ops::RangeInclusive<u64> = 9..=10;

/// `(t, d)` de chaque segment (numéros 1, 2…) d'une `SegmentTimeline` (lignes `<S …/>`).
fn timeline(lines: &[&str]) -> anyhow::Result<Vec<(u64, u64)>> {
    let mut out: Vec<(u64, u64)> = Vec::new();
    for l in lines {
        let d: u64 = attr(l, "d").context("S@d")?.parse()?;
        let t: u64 = match attr(l, "t") {
            Some(t) => t.parse()?,
            None => out.last().map_or(0, |(t, d)| t + d),
        };
        let r: u64 = attr(l, "r").map_or(Ok(0), str::parse)?;
        for i in 0..=r {
            out.push((t + i * d, d));
        }
    }
    Ok(out)
}

/// `(t, d)` de chaque segment de chaque Representation d'une Period à `SegmentTimeline`.
fn timelines(block: &str) -> anyhow::Result<BTreeMap<String, Vec<(u64, u64)>>> {
    let mut lines = block.lines().map(str::trim).peekable();
    let mut times = BTreeMap::new();
    let mut rep = String::new();
    while let Some(t) = lines.next() {
        if t.starts_with("<Representation") {
            attr(t, "id").context("id")?.clone_into(&mut rep);
        }
        if t.starts_with("<SegmentTimeline") {
            let mut s = Vec::new();
            while let Some(x) = lines.next_if(|x| x.starts_with("<S ")) {
                s.push(x);
            }
            times.insert(rep.clone(), timeline(&s)?);
        }
    }
    Ok(times)
}

/// `dash_dynamic` : MPD du muxeur (`SegmentTimeline`, `$Number$`) réécrit en direct
/// (`type="dynamic"`, dates fixes) à deux Period ; chaque timeline ne liste que la fenêtre
/// ([`DYN_P0`], [`DYN_P1`]), en `S` explicites ; `EventStream` SCTE-35 de deux `Event` dans la
/// Period 0. Tous les segments restent dans le dossier.
#[allow(clippy::too_many_lines)] // une recette : timelines relevées, deux Period écrites, en-tête
fn make_dynamic(out: &Path, mpd_name: &str) -> anyhow::Result<()> {
    let text = std::fs::read_to_string(out.join(mpd_name))?;
    let block = period_block(&text)?;
    let times = timelines(block)?;
    let mut rep = String::new();
    let mut timescales = BTreeMap::new();
    for l in block.lines() {
        let t = l.trim();
        if t.starts_with("<Representation") {
            attr(t, "id").context("id")?.clone_into(&mut rep);
        }
        if t.starts_with("<SegmentTemplate") {
            timescales.insert(
                rep.clone(),
                attr(t, "timescale").context("timescale")?.parse::<u64>()?,
            );
        }
    }
    let at = |rep: &str, n: u64| -> anyhow::Result<(u64, u64)> {
        let tl = times.get(rep).context("timeline")?;
        tl.get(usize::try_from(n - 1)?)
            .copied()
            .with_context(|| format!("Representation {rep} : segment {n} absent de la timeline"))
    };
    let v_scale = *timescales.get("0").context("timescale de 0")?;
    let p1_start = at("0", *DYN_P1.start())?.0;
    let p1_tenths = p1_start * 10 / v_scale;
    let mut periods = String::new();
    for (p, range) in [(0u32, DYN_P0), (1, DYN_P1)] {
        let mut skipping = false;
        for line in block.lines() {
            let t = line.trim();
            if skipping {
                if t.starts_with("</SegmentTimeline") {
                    skipping = false;
                }
                continue;
            }
            if t.starts_with("<Period") {
                let tenths = if p == 0 { 0 } else { p1_tenths };
                let _ = writeln!(
                    periods,
                    "{}<Period id=\"{p}\" start=\"PT{}.{}S\">",
                    &line[..line.len() - t.len()],
                    tenths / 10,
                    tenths % 10
                );
                if p == 0 {
                    let _ = writeln!(
                        periods,
                        "\t\t<EventStream schemeIdUri=\"{SCTE35_SCHEME}\" timescale=\"1000\">\n\
                         \t\t\t<Event presentationTime=\"11000\" duration=\"2000\" id=\"1\" />\n\
                         \t\t\t<Event presentationTime=\"14000\" duration=\"2000\" id=\"2\" />\n\
                         \t\t</EventStream>"
                    );
                }
                continue;
            }
            if t.starts_with("<Representation") {
                attr(t, "id").context("id")?.clone_into(&mut rep);
            }
            if t.starts_with("<SegmentTemplate") {
                let pto = if p == 0 {
                    0
                } else {
                    at(&rep, *range.start())?.0
                };
                let l = line.replacen(
                    "startNumber=\"1\"",
                    &format!(
                        "startNumber=\"{}\" presentationTimeOffset=\"{pto}\"",
                        range.start()
                    ),
                    1,
                );
                periods.push_str(&l);
                periods.push('\n');
                continue;
            }
            if t.starts_with("<SegmentTimeline") {
                let indent = &line[..line.len() - t.len()];
                let _ = writeln!(periods, "{indent}<SegmentTimeline>");
                for n in range.clone() {
                    let (st, sd) = at(&rep, n)?;
                    let _ = writeln!(periods, "{indent}\t<S t=\"{st}\" d=\"{sd}\" />");
                }
                let _ = writeln!(periods, "{indent}</SegmentTimeline>");
                skipping = !t.ends_with("/>");
                continue;
            }
            periods.push_str(line);
            periods.push('\n');
        }
    }
    let head_end = text.find(block).context("Period")?;
    let mut head = String::new();
    for line in text[..head_end].lines() {
        let t = line.trim();
        if t.starts_with("type=\"static\"") {
            head.push_str(&line.replacen(
                "type=\"static\"",
                "type=\"dynamic\"\n\tavailabilityStartTime=\"2026-01-01T00:00:00Z\"\n\tpublishTime=\"2026-01-01T00:00:20Z\"\n\tminimumUpdatePeriod=\"PT2.0S\"\n\ttimeShiftBufferDepth=\"PT10.0S\"",
                1,
            ));
        } else if t.starts_with("mediaPresentationDuration=") {
            continue;
        } else {
            head.push_str(line);
        }
        head.push('\n');
    }
    if !head.contains("type=\"dynamic\"") {
        bail!("type=\"static\" attendu sur sa ligne dans l'en-tête du MPD");
    }
    let tail = &text[head_end + block.len()..];
    let res = format!("{head}{periods}{}", tail.trim_start_matches('\n'));
    Ok(std::fs::write(out.join(mpd_name), res)?)
}

// ---------------------------------------------------------------------------------------------
// Vérification
// ---------------------------------------------------------------------------------------------

/// Fichiers du dossier `root`, sous-dossiers compris (chemins relatifs, ordre des chemins).
fn tree_files(root: &Path) -> anyhow::Result<Vec<(std::ffi::OsString, Vec<u8>)>> {
    fn walk(
        root: &Path,
        at: &Path,
        out: &mut Vec<(std::ffi::OsString, Vec<u8>)>,
    ) -> anyhow::Result<()> {
        for d in std::fs::read_dir(at)? {
            let d = d?;
            let p = d.path();
            if d.file_type()?.is_dir() {
                walk(root, &p, out)?;
            } else {
                let rel = p.strip_prefix(root)?.to_string_lossy().replace('\\', "/");
                out.push((rel.into(), std::fs::read(&p)?));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(root, root, &mut out)?;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// Empreinte du dossier d'une entrée DASH.
pub(super) fn folder_fingerprint(root: &Path) -> anyhow::Result<String> {
    Ok(format!(
        "fnv1a64:{:016x}",
        fnv1a64(&files_bytes(&tree_files(root)?))
    ))
}

/// Vérification de l'entrée `e` (MPD `mpd`) : empreinte du dossier, MPD (type, `Period`,
/// Representations, adressage) et segments attendus de chaque Representation.
pub(super) fn check(e: &Entry, mpd: &Path, _dir: &Path) -> anyhow::Result<()> {
    let l = layout(e)?;
    if mpd.file_name().and_then(|n| n.to_str()) != Some(l.mpd.as_str()) {
        bail!("{} : `file` doit finir par le MPD `{}`", e.name, l.mpd);
    }
    let root = folder(mpd)?;
    let want = e
        .fingerprint
        .as_deref()
        .with_context(|| format!("{} : `fingerprint` attendu", e.name))?;
    let got = folder_fingerprint(root)?;
    if got != want {
        super::fingerprint_differs(e, &got, want)?;
    }
    let text = std::fs::read_to_string(mpd)?;
    let dynamic = text.contains("type=\"dynamic\"");
    if dynamic != l.dynamic {
        bail!(
            "{} : type dynamique {dynamic}, attendu {}",
            e.name,
            l.dynamic
        );
    }
    let periods = text.matches("<Period").count();
    if periods != l.periods as usize {
        bail!("{} : {periods} Period, {} attendue(s)", e.name, l.periods);
    }
    if e.representation.is_empty() {
        bail!("{} : `[[file.representation]]` attendu", e.name);
    }
    for r in &e.representation {
        let line = text
            .lines()
            .map(str::trim)
            .find(|l| l.starts_with(&format!("<Representation id=\"{}\"", r.id)))
            .with_context(|| format!("{} : Representation {} absente du MPD", e.name, r.id))?;
        let bw = attr(line, "bandwidth").unwrap_or("");
        if bw != r.bitrate.to_string() {
            bail!(
                "{} : Representation {} : bandwidth {bw}, {} attendu",
                e.name,
                r.id,
                r.bitrate
            );
        }
        if !["video", "audio"].contains(&r.kind.as_str()) {
            bail!("{} : kind « {} » inconnu", e.name, r.kind);
        }
    }
    let markers: &[&str] = match l.addressing.as_str() {
        "template_number" => &["<SegmentTemplate", "$Number$"],
        "template_time" => &["<SegmentTemplate", "$Time$", "<SegmentTimeline"],
        "timeline_number" => &["<SegmentTemplate", "$Number$", "<SegmentTimeline"],
        "list" => &["<SegmentList", "<SegmentURL media=", "isoff-main:2011"],
        "single_file" => &[
            "<SegmentBase indexRange=",
            "<BaseURL>",
            "isoff-on-demand:2011",
        ],
        "mixed" => &[],
        other => bail!("{} : adressage « {other} » inconnu", e.name),
    };
    if let Some(m) = markers.iter().find(|m| !text.contains(**m)) {
        bail!(
            "{} : « {m} » attendu dans le MPD ({})",
            e.name,
            l.addressing
        );
    }
    if l.addressing == "template_number" && text.contains("<SegmentTimeline") {
        bail!("{} : SegmentTimeline inattendue", e.name);
    }
    check_segments(e, root, &text)?;
    check_kind(e, root, &text)
}

/// Contrôles propres à la recette de `e` (protection, événements, direct, périodes, défauts).
fn check_kind(e: &Entry, root: &Path, text: &str) -> anyhow::Result<()> {
    if kind(e)? == Kind::Protected {
        for r in &e.representation {
            let init = std::fs::read(root.join(format!("init-{}.m4s", r.id)))?;
            let pssh = bmff::find_boxes(&init, &[*b"moov", *b"pssh"]).len();
            if pssh != PROTECTED_SYSTEMS.len() || !init.windows(4).any(|w| w == b"tenc") {
                bail!("{} : init {} : tenc et {pssh} pssh", e.name, r.id);
            }
            // Segments coupés en `moof` + `mdat` seulement (pas de `mfra` du fMP4 de travail).
            for k in 1..=u64::from(r.segments) {
                let seg = std::fs::read(seg_path(root, &r.id, k))?;
                let tops: Vec<[u8; 4]> = bmff::top_level(&seg).iter().map(|t| t.1).collect();
                if tops != [*b"moof", *b"mdat"] {
                    bail!("{} : segment {k} de {} : boîtes {tops:?}", e.name, r.id);
                }
            }
        }
        if text.matches("<cenc:pssh>").count() != 2 * PROTECTED_SYSTEMS.len() {
            bail!("{} : cenc:pssh attendus dans chaque AdaptationSet", e.name);
        }
    }
    if kind(e)? == Kind::Events {
        check_events(e, root, text)?;
    }
    if kind(e)? == Kind::Dynamic {
        let p0 = format!(
            "startNumber=\"{}\" presentationTimeOffset=\"0\"",
            DYN_P0.start()
        );
        let p1 = format!(
            "startNumber=\"{}\" presentationTimeOffset=\"",
            DYN_P1.start()
        );
        let n = e.representation.len();
        if text.matches(&p0).count() != n
            || text.matches(&p1).count() != n
            || text.contains(&format!("{p1}0\""))
            || text.matches("<Event ").count() != 2
        {
            bail!(
                "{} : fenêtre, presentationTimeOffset ou EventStream inattendus",
                e.name
            );
        }
    }
    if kind(e)? == Kind::MultiPeriod && !text.contains("mediaPresentationDuration=\"PT22.0S\"") {
        bail!("{} : mediaPresentationDuration PT22.0S attendu", e.name);
    }
    if kind(e)? == Kind::MultiPeriod && !text.contains("codecs=\"hvc1") {
        bail!("{} : HEVC attendu en Period 1", e.name);
    }
    if kind(e)? == Kind::Faults {
        let removed = root.join(format!("seg-{}-{}.m4s", FAULT_REMOVED.0, FAULT_REMOVED.1));
        if removed.exists() || e.dash_expect.is_empty() {
            bail!(
                "{} : segment retiré présent ou `[[file.dash_expect]]` vide",
                e.name
            );
        }
    }
    Ok(())
}

/// `dash_events` : `EventStream` à deux `Event`, `InbandEventStream` SCTE-35, et chaque `emsg`
/// du manifeste juste après le `styp` de son segment.
fn check_events(e: &Entry, root: &Path, text: &str) -> anyhow::Result<()> {
    if text.matches("<Event ").count() != 2
        || !text.contains(&format!("<EventStream schemeIdUri=\"{SCTE35_SCHEME}\""))
        || !text.contains(&format!(
            "<InbandEventStream schemeIdUri=\"{}\"",
            super::mp4::SCHEME_SCTE35
        ))
    {
        bail!("{} : EventStream ou InbandEventStream attendus", e.name);
    }
    if e.emsg.is_empty() {
        bail!("{} : `[[file.emsg]]` attendu", e.name);
    }
    for m in &e.emsg {
        let rep = m.variant.context("emsg : `variant` attendu")?;
        let k = m.segment.context("emsg : `segment` attendu")?;
        let seg = std::fs::read(root.join(format!("seg-{rep}-{k}.m4s")))?;
        let tops = bmff::top_level(&seg);
        let want = bmff::emsg_box(&emsg_spec(m)?);
        let ok = tops.first().is_some_and(|t| t.1 == *b"styp")
            && tops
                .get(1)
                .is_some_and(|t| t.1 == *b"emsg" && seg.get(t.0..t.0 + t.2) == Some(&want[..]));
        if !ok {
            bail!(
                "{} : emsg attendu après le styp du segment {k} de {rep}",
                e.name
            );
        }
    }
    Ok(())
}

/// Segments présents par Representation, selon la forme de l'entrée.
fn check_segments(e: &Entry, root: &Path, text: &str) -> anyhow::Result<()> {
    let faults = kind(e)? == Kind::Faults;
    for r in &e.representation {
        let n = u64::from(r.segments);
        let got = match kind(e)? {
            Kind::Ts => (0..MAX_SEGMENTS)
                .take_while(|k| root.join(format!("v{}/seg{k}.ts", r.id)).is_file())
                .count() as u64,
            Kind::Mux if e.name == "dash_template_time" => {
                let have = segment_times(root, &r.id)?;
                let all = timelines(period_block(text)?)?;
                let want = all.get(&r.id).context("SegmentTimeline attendue")?;
                if !have
                    .iter()
                    .copied()
                    .eq(want.iter().map(|s| i128::from(s.0)))
                {
                    bail!(
                        "{} : Representation {} : noms {have:?}, timeline {want:?}",
                        e.name,
                        r.id
                    );
                }
                have.len() as u64
            }
            Kind::Mux if e.name == "dash_single_file" => {
                let file = format!("manifest-stream{}.mp4", r.id);
                if !text.contains(&format!("<BaseURL>{file}</BaseURL>")) {
                    bail!("{} : BaseURL {file} attendue", e.name);
                }
                let b = std::fs::read(root.join(&file))?;
                bmff::top_level(&b)
                    .iter()
                    .filter(|t| t.1 == *b"moof")
                    .count() as u64
            }
            _ => {
                if faults && r.id == FAULT_REMOVED.0 {
                    // Le segment retiré coupe la suite : compter au-delà.
                    (1..=n + 1)
                        .filter(|k| root.join(format!("seg-{}-{k}.m4s", r.id)).is_file())
                        .count() as u64
                        + 1
                } else {
                    numbered_segments(root, &r.id)
                }
            }
        };
        if got != n {
            bail!(
                "{} : Representation {} : {got} segments, {n} attendus",
                e.name,
                r.id
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attr_reads_quoted_values() {
        let l = r#"<Representation id="1" codecs="avc1.64000d" width="320">"#;
        assert_eq!(attr(l, "id"), Some("1"));
        assert_eq!(attr(l, "width"), Some("320"));
        assert_eq!(attr(l, "height"), None);
    }

    #[test]
    fn every_dash_entry_has_a_recipe_and_layout() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let entries = super::super::load_manifest(&root).unwrap();
        let dash: Vec<&Entry> = entries.iter().filter(|e| e.has("dash")).collect();
        assert!(!dash.is_empty());
        for e in dash {
            assert!(kind(e).is_ok(), "{}", e.name);
            let l = layout(e).unwrap();
            assert!(e.file.ends_with(&format!("/{}", l.mpd)), "{}", e.name);
            assert!(e.fingerprint.is_some(), "{}", e.name);
            assert!(!e.representation.is_empty(), "{}", e.name);
        }
    }
}
