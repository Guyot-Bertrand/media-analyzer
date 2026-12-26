//! Corpus de mesure et critères DASH du banc `@dash-open` et `@dash-nav` (M8d, Tâche 18 :
//! PERF.DASH.OPEN.01, PERF.DASH.NAV.01), à côté de ceux du banc OTT ([`super::ott_fixtures`]), dans
//! le même dossier. Régénérable, ignoré par git.

use super::{Gate, OTT_FFMPEG_LIMIT, OTT_SEEK_SEGMENTS, Value};
use anyhow::Context as _;
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

/// Representations et segments des MPD de PERF.DASH.OPEN.01 (VOD de 3 h en segments de 6 s).
const REPS: u32 = 5;
const SEGMENTS: u32 = 1800;
/// Base de temps des MPD écrits ici (celle du muxeur `dash` de `FFmpeg`).
const TIMESCALE: u64 = 1_000_000;
/// Boucles de la source (`dash_single_file`, 12 s) pour 3 h.
const LOOPS: u32 = 900;

/// Dossiers du corpus DASH, créés s'ils manquent (marqués complets par `.complete`) :
/// - `dash-open/` : `v/` (init et [`SEGMENTS`] segments fMP4 de 6 s, 320×180, tirés de
///   `dash_single_file` mis en boucle), `base.mp4` (le même contenu en un seul fichier, `sidx`
///   global), les dossiers `v0` à `v4` et les fichiers `base0.mp4` à `base4.mp4` (liens), et cinq MPD de
///   [`REPS`] Representations : `number.mpd` (`$Number$`), `timeline.mpd` (un `S` par segment),
///   `list.mpd` (un `SegmentURL` par segment), `base.mpd` (`SegmentBase`), `capped.mpd` (`S` répété un
///   milliard de fois : DASH.SEG.07) ;
/// - `dash-nav/number/` et `dash-nav/single/` : la vidéo de `seek/` ([`OTT_SEEK_SEGMENTS`] segments de
///   6 s à 6 Mb/s) sans réencodage, construite comme `dash_template_number` et `dash_single_file`.
pub(super) fn fixtures(dir: &Path, corpus: &Path) -> anyhow::Result<()> {
    once(&dir.join("dash-open"), |d| open_fixture(d, corpus))?;
    let seek = dir.join("seek/index.m3u8");
    let nav = ["-i", seek.to_str().context("chemin non UTF-8")?];
    once(&dir.join("dash-nav"), |d| {
        for (name, single) in [("number", false), ("single", true)] {
            let out = d.join(name);
            std::fs::create_dir_all(&out)?;
            mux(&out, &nav, OTT_SEEK_SEGMENTS * 6, single)?;
        }
        let n = segment_count(&d.join("number"))?;
        anyhow::ensure!(
            n == OTT_SEEK_SEGMENTS,
            "dash-nav : {n} segments, {OTT_SEEK_SEGMENTS} attendus"
        );
        Ok(())
    })
}

/// `make` dans un dossier `dir` neuf, une seule fois.
fn once(dir: &Path, make: impl FnOnce(&Path) -> anyhow::Result<()>) -> anyhow::Result<()> {
    let mark = dir.join(".complete");
    if mark.is_file() {
        return Ok(());
    }
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    std::fs::create_dir_all(dir)?;
    println!("==> corpus de mesure DASH : {}", dir.display());
    make(dir)?;
    std::fs::write(mark, "")?;
    Ok(())
}

/// Segments `seg-<k>.m4s` du dossier.
fn segment_count(dir: &Path) -> anyhow::Result<u32> {
    let mut n = 0;
    for e in std::fs::read_dir(dir)? {
        n += u32::from(e?.file_name().to_string_lossy().starts_with("seg-"));
    }
    Ok(n)
}

/// Muxeur `dash` de `FFmpeg` sans réencodage dans `out` (`manifest.mpd`) : segments de 6 s nommés par
/// `$Number$`, ou un seul fichier et son `sidx` (`SegmentBase`).
fn mux(out: &Path, input: &[&str], secs: u32, single: bool) -> anyhow::Result<()> {
    let mut ffmpeg = Command::new("ffmpeg");
    ffmpeg
        .current_dir(out)
        .args(["-v", "error", "-y"])
        .args(input)
        .args(["-map", "0:v:0", "-c", "copy", "-tag:v", "avc1", "-t"])
        .arg(secs.to_string())
        .args(["-f", "dash", "-seg_duration", "6"]);
    if single {
        ffmpeg.args(["-single_file", "1", "-global_sidx", "1"]);
    } else {
        ffmpeg.args(["-use_template", "1", "-use_timeline", "0"]);
        ffmpeg.args(["-init_seg_name", "init.m4s"]);
        ffmpeg.args(["-media_seg_name", "seg-$Number$.m4s"]);
    }
    ffmpeg.arg("manifest.mpd");
    anyhow::ensure!(
        crate::proc::run_limited("ffmpeg (corpus DASH)", &mut ffmpeg, OTT_FFMPEG_LIMIT)?,
        "échec de la génération du corpus de mesure DASH"
    );
    if single {
        crate::corpus::dash::on_demand(out, "manifest.mpd")?;
    }
    Ok(())
}

fn open_fixture(dir: &Path, corpus: &Path) -> anyhow::Result<()> {
    let src = corpus.join("dash_single_file/manifest-stream1.mp4");
    anyhow::ensure!(
        src.is_file(),
        "{} absent : lancer cargo xtask corpus gen",
        src.display()
    );
    let loops = (LOOPS - 1).to_string();
    let input = [
        "-stream_loop",
        &loops,
        "-i",
        src.to_str().context("chemin non UTF-8")?,
    ];
    let v = dir.join("v");
    let one = dir.join("one");
    std::fs::create_dir_all(&v)?;
    std::fs::create_dir_all(&one)?;
    mux(&v, &input, SEGMENTS * 6, false)?;
    let n = segment_count(&v)?;
    anyhow::ensure!(
        n == SEGMENTS,
        "dash-open : {n} segments, {SEGMENTS} attendus"
    );
    mux(&one, &input, SEGMENTS * 6, true)?;
    let mpd = std::fs::read_to_string(one.join("manifest.mpd"))?;
    let index = attr(&mpd, "indexRange=\"").context("SegmentBase attendu")?;
    let init = attr(&mpd, "Initialization range=\"").context("Initialization attendue")?;
    std::fs::rename(one.join("manifest-stream0.mp4"), dir.join("base.mp4"))?;
    std::fs::remove_dir_all(&one)?;
    for r in 0..REPS {
        std::os::unix::fs::symlink("v", dir.join(format!("v{r}")))?;
        std::os::unix::fs::symlink("base.mp4", dir.join(format!("base{r}.mp4")))?;
    }
    for a in ["number", "timeline", "list", "base", "capped"] {
        std::fs::write(dir.join(format!("{a}.mpd")), mpd_text(a, index, init))?;
    }
    Ok(())
}

/// Valeur qui suit `key` jusqu'au guillemet.
fn attr<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.split_once(key)?.1.split_once('"').map(|x| x.0)
}

/// MPD de 3 h à [`REPS`] Representations, adressage `kind`.
fn mpd_text(kind: &str, index: &str, init: &str) -> String {
    let profile = match kind {
        "list" => "full",
        "base" => "isoff-on-demand",
        _ => "isoff-live",
    };
    let step = 6 * TIMESCALE;
    let mut s = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" profiles=\"urn:mpeg:dash:profile:{profile}:2011\" \
         type=\"static\" mediaPresentationDuration=\"PT3H\" maxSegmentDuration=\"PT6S\" minBufferTime=\"PT12S\">\n\
         \t<Period id=\"0\" start=\"PT0S\">\n\
         \t\t<AdaptationSet id=\"0\" contentType=\"video\" mimeType=\"video/mp4\" startWithSAP=\"1\" segmentAlignment=\"true\" frameRate=\"25/1\">\n"
    );
    for r in 0..REPS {
        let _ = writeln!(
            s,
            "\t\t\t<Representation id=\"r{r}\" codecs=\"avc1.64000c\" bandwidth=\"{}\" width=\"320\" height=\"180\">",
            500_000 + r
        );
        let template = format!(
            "\t\t\t\t<SegmentTemplate timescale=\"{TIMESCALE}\" initialization=\"v{r}/init.m4s\" media=\"v{r}/seg-$Number$.m4s\" startNumber=\"1\""
        );
        match kind {
            "number" => {
                let _ = writeln!(s, "{template} duration=\"{step}\" />");
            }
            "timeline" => {
                let _ = writeln!(s, "{template}>\n\t\t\t\t\t<SegmentTimeline>");
                for k in 0..u64::from(SEGMENTS) {
                    let _ = writeln!(s, "\t\t\t\t\t\t<S t=\"{}\" d=\"{step}\" />", k * step);
                }
                s.push_str("\t\t\t\t\t</SegmentTimeline>\n\t\t\t\t</SegmentTemplate>\n");
            }
            "capped" => {
                let _ = writeln!(
                    s,
                    "{template}>\n\t\t\t\t\t<SegmentTimeline>\n\t\t\t\t\t\t<S t=\"0\" d=\"1\" r=\"1000000000\" />\n\t\t\t\t\t</SegmentTimeline>\n\t\t\t\t</SegmentTemplate>"
                );
            }
            "list" => {
                let _ = writeln!(
                    s,
                    "\t\t\t\t<SegmentList timescale=\"{TIMESCALE}\" duration=\"{step}\" startNumber=\"1\">\n\t\t\t\t\t<Initialization sourceURL=\"v{r}/init.m4s\" />"
                );
                for k in 1..=SEGMENTS {
                    let _ = writeln!(s, "\t\t\t\t\t<SegmentURL media=\"v{r}/seg-{k}.m4s\" />");
                }
                s.push_str("\t\t\t\t</SegmentList>\n");
            }
            _ => {
                let _ = writeln!(
                    s,
                    "\t\t\t\t<BaseURL>base{r}.mp4</BaseURL>\n\t\t\t\t<SegmentBase indexRange=\"{index}\">\n\t\t\t\t\t<Initialization range=\"{init}\" />\n\t\t\t\t</SegmentBase>"
                );
            }
        }
        s.push_str("\t\t\t</Representation>\n");
    }
    s.push_str("\t\t</AdaptationSet>\n\t</Period>\n</MPD>\n");
    s
}

/// Séries d'un adressage : arbre, réponse (série, nom du critère de chacun).
const OPEN: [(&str, &str, &str); 5] = [
    (
        "dash:open-number",
        "dash:open-number arbre max (SegmentTemplate $Number$)",
        "dash:open-number réponse de l'arbre p95 pendant le contrôle de fond",
    ),
    (
        "dash:open-timeline",
        "dash:open-timeline arbre max (SegmentTimeline, 1 800 S)",
        "dash:open-timeline réponse de l'arbre p95 pendant le contrôle de fond",
    ),
    (
        "dash:open-list",
        "dash:open-list arbre max (SegmentList, 1 800 SegmentURL)",
        "dash:open-list réponse de l'arbre p95 pendant le contrôle de fond",
    ),
    (
        "dash:open-base",
        "dash:open-base arbre max (SegmentBase)",
        "dash:open-base réponse de l'arbre p95 pendant le contrôle de fond",
    ),
    (
        "dash:open-capped",
        "dash:open-capped arbre max (SegmentTimeline à la borne, DASH.SEG.07)",
        "dash:open-capped réponse de l'arbre p95 pendant le contrôle de fond",
    ),
];

/// Séries d'une navigation (sauts hors cache, sauts sans image, pas et sauts en cache) et noms des critères.
const NAV: [[(&str, &str); 4]; 2] = [
    [
        (
            "dash-number:seek-uncached",
            "dash-number:seek-uncached saut vers un segment hors cache p95 ($Number$)",
        ),
        (
            "dash-number:seek-uncached",
            "dash-number:seek-uncached sauts sans image",
        ),
        (
            "dash-number:step-cached",
            "dash-number:step-cached pas suivant p95 en cache (PERF.STEP.01)",
        ),
        (
            "dash-number:seek-cached",
            "dash-number:seek-cached saut p95 en cache (PERF.SEEK.01)",
        ),
    ],
    [
        (
            "dash-single:seek-uncached",
            "dash-single:seek-uncached saut vers un segment hors cache p95 (SegmentBase)",
        ),
        (
            "dash-single:seek-uncached",
            "dash-single:seek-uncached sauts sans image",
        ),
        (
            "dash-single:step-cached",
            "dash-single:step-cached pas suivant p95 en cache (PERF.STEP.01)",
        ),
        (
            "dash-single:seek-cached",
            "dash-single:seek-cached saut p95 en cache (PERF.SEEK.01)",
        ),
    ],
];

/// Critères du banc DASH, corpus de mesure de [`fixtures`] servi en local par `test-http-server` :
/// - PERF.DASH.OPEN.01 (`@dash-open`) : MPD de 3 h à 5 Representations, un par adressage, et celui dont
///   la `SegmentTimeline` est arrêtée à la borne (DASH.SEG.07), latence de 1 ms par requête ; arbre
///   affiché (chaque ouverture : le maximum) ; réponse de l'arbre à un clic pendant le contrôle de
///   fond, publiée.
/// - PERF.DASH.NAV.01 (`@dash-nav`) : comme PERF.OTT.SEEK.01 (6 s à 6 Mb/s, serveur bridé à 1 Gb/s,
///   espace de travail à sa borne basse), en `$Number$` et en `SegmentBase`.
pub(super) fn values(req: &str) -> Vec<Value> {
    const BIG: &[Gate] = &[
        Gate::AtLeast("representations", 5.0),
        Gate::AtLeast("segmentsPerRepresentation", 1800.0),
    ];
    const UNCACHED: &[Gate] = &[Gate::AtLeast("uncachedTargets", 50.0)];
    const CACHED: &[Gate] = &[Gate::AtLeast("cachedTargets", 1.0)];
    match req {
        "PERF.DASH.OPEN.01" => OPEN
            .iter()
            .flat_map(|&(series, tree, respond)| {
                [
                    Value::new(series, "treeMs.max", tree, "ms", Some(2000.0))
                        .count("treeMs.n", 5)
                        .gates(BIG),
                    Value::new(series, "respond.p95", respond, "ms", None)
                        .count("respond.n", 20)
                        .gates(BIG),
                ]
            })
            .collect(),
        "PERF.DASH.NAV.01" => NAV
            .iter()
            .flat_map(|&[far, lost, step, seek]| {
                [
                    Value::new(far.0, "p95", far.1, "ms", Some(1000.0))
                        .count("n", 50)
                        .gates(UNCACHED),
                    Value::new(lost.0, "failures", lost.1, "sauts", Some(1.0))
                        .count("n", 50)
                        .gates(UNCACHED),
                    Value::new(step.0, "p95", step.1, "ms", Some(100.0))
                        .count("n", 200)
                        .gates(CACHED),
                    Value::new(seek.0, "p95", seek.1, "ms", Some(500.0))
                        .count("n", 100)
                        .gates(CACHED),
                ]
            })
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bench_mpds_declare_three_hours_in_every_addressing() {
        let count =
            |kind: &str, what: &str| mpd_text(kind, "801-912", "0-800").matches(what).count();
        for kind in ["number", "timeline", "list", "base", "capped"] {
            assert_eq!(count(kind, "<Representation "), 5, "{kind}");
            assert_eq!(count(kind, "</Representation>"), 5, "{kind}");
            assert_eq!(count(kind, "mediaPresentationDuration=\"PT3H\""), 1);
        }
        assert_eq!(count("number", "duration=\"6000000\""), 5);
        assert_eq!(count("timeline", "<S t="), 5 * 1800);
        assert_eq!(count("timeline", "t=\"10794000000\" d=\"6000000\""), 5);
        assert_eq!(count("list", "<SegmentURL "), 5 * 1800);
        assert_eq!(count("base", "indexRange=\"801-912\""), 5);
        assert_eq!(count("capped", "r=\"1000000000\""), 5);
        assert_eq!(attr("a b=\"0-9\" c", "b=\""), Some("0-9"));
    }

    #[test]
    fn dash_criteria_cover_each_addressing() {
        let of = |req: &str| -> Vec<(Option<f64>, u64)> {
            values(req)
                .iter()
                .map(|v| (v.threshold, v.count.unwrap().1))
                .collect()
        };
        assert_eq!(
            of("PERF.DASH.OPEN.01"),
            [(Some(2000.0), 5), (None, 20)].repeat(5)
        );
        assert_eq!(
            of("PERF.DASH.NAV.01"),
            [
                (Some(1000.0), 50),
                (Some(1.0), 50),
                (Some(100.0), 200),
                (Some(500.0), 100)
            ]
            .repeat(2)
        );
        assert!(values("PERF.OTT.OPEN.01").is_empty());
    }
}
