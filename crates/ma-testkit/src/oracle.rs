//! Oracles de test (dev uniquement) : `ffprobe`, `ffmpeg` et `TSDuck`.
//!
//! Le moteur ne démultiplexe pas avec `FFmpeg` : ces fonctions servent uniquement à comparer ses
//! résultats à ceux d'un outil indépendant. Chaque commande est lancée avec `-v error` ; un outil
//! absent ou une erreur d'exécution fait échouer le test avec un message explicite.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

/// Paquet vidéo vu par `ffprobe` (ordre du fichier).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbePacket {
    pub pts: Option<i64>,
    pub dts: Option<i64>,
    pub size: u32,
    pub pos: Option<u64>,
    pub key: bool,
}

/// Paquet d'un flux quelconque vu par `ffprobe` (ordre du fichier), durées en base 1/90 000.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeStreamPacket {
    pub pts: Option<i64>,
    pub duration: Option<i64>,
    pub size: u32,
    pub pos: Option<u64>,
}

/// Image décodée vue par `ffprobe` (ordre de présentation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeFrame {
    pub pts: i64,
    pub pict_type: char,
    pub key: bool,
}

/// 1er flux vidéo vu par `ffprobe` (`-show_streams -count_packets`).
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeVideoStream {
    pub codec_name: String,
    pub profile: Option<String>,
    /// `level` : H.264 `level_idc`, HEVC `general_level_idc`, MPEG-2 code du niveau (4 High,
    /// 6 High 1440, 8 Main, 10 Low) ; `None` si inconnu (−99).
    pub level: Option<i64>,
    pub width: u32,
    pub height: u32,
    /// `sample_aspect_ratio` ; `None` pour « 0:1 » ou absent.
    pub sar: Option<(u32, u32)>,
    pub dar: Option<(u32, u32)>,
    /// `r_frame_rate`.
    pub frame_rate: Option<(u32, u32)>,
    pub pix_fmt: String,
    /// `color_primaries`, `color_transfer`, `color_space`, `color_range` ; `None` si inconnus.
    pub primaries: Option<String>,
    pub transfer: Option<String>,
    pub matrix: Option<String>,
    pub range: Option<String>,
    /// `progressive`, `tt`, `bb`, `tb`, `bt` ou `unknown`.
    pub field_order: String,
    /// `nb_read_packets` : images en TS (un paquet par image).
    pub packets: u64,
    /// `duration`, en secondes.
    pub duration: Option<f64>,
}

/// Rapport « a:b » ou « a/b » ; `None` si un terme est nul ou illisible.
fn ratio(v: &Value) -> Option<(u32, u32)> {
    let s = v.as_str()?;
    let (a, b) = s.split_once([':', '/'])?;
    let (a, b): (u32, u32) = (a.parse().ok()?, b.parse().ok()?);
    (a != 0 && b != 0).then_some((a, b))
}

/// 1er flux vidéo : profil, niveau, taille, rapports, fréquence, format de pixel, ordre des
/// champs, nombre de paquets (le fichier est lu en entier) et durée.
///
/// # Panics
/// Si `ffprobe` est absent, échoue ou produit une sortie inattendue.
#[must_use]
pub fn ffprobe_video_stream(path: &Path) -> ProbeVideoStream {
    let json = ffprobe_json(
        path,
        &[
            "-count_packets",
            "-show_entries",
            "stream=codec_name,profile,level,width,height,sample_aspect_ratio,\
             display_aspect_ratio,r_frame_rate,pix_fmt,color_primaries,color_transfer,\
             color_space,color_range,field_order,nb_read_packets,duration",
        ],
    );
    let st = &json["streams"][0];
    let text = |k: &str| st[k].as_str().map(str::to_owned);
    let colour = |k: &str| text(k).filter(|v| v != "unknown");
    let dim = |k: &str| {
        int(&st[k])
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or_else(|| panic!("ffprobe : {k} absent"))
    };
    ProbeVideoStream {
        codec_name: text("codec_name").expect("ffprobe : codec absent"),
        profile: text("profile"),
        level: int(&st["level"]).filter(|&l| l >= 0),
        width: dim("width"),
        height: dim("height"),
        sar: ratio(&st["sample_aspect_ratio"]),
        dar: ratio(&st["display_aspect_ratio"]),
        frame_rate: ratio(&st["r_frame_rate"]),
        pix_fmt: text("pix_fmt").unwrap_or_default(),
        primaries: colour("color_primaries"),
        transfer: colour("color_transfer"),
        matrix: colour("color_space"),
        range: colour("color_range"),
        field_order: text("field_order").unwrap_or_else(|| "unknown".to_owned()),
        packets: int(&st["nb_read_packets"])
            .and_then(|v| u64::try_from(v).ok())
            .expect("ffprobe : nb_read_packets absent"),
        duration: text("duration").and_then(|d| d.parse().ok()),
    }
}

/// Délai d'un outil externe (`ffmpeg`, `ffprobe`, `TSDuck`) : au-delà, il est tué et le test
/// échoue (le profil nextest `default` ne coupe pas les tests lents).
pub const TOOL_TIMEOUT: Duration = Duration::from_secs(600);

/// Vrai si l'outil `tool` se lance (`tool -version`, dans [`TOOL_TIMEOUT`]) : les tests qui ne
/// sont pas sur le corpus s'en servent pour se sauter proprement sans lui.
#[must_use]
pub fn tool_available(tool: &str) -> bool {
    Command::new(tool)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok_and(|mut c| wait_bounded(&mut c, TOOL_TIMEOUT).is_some_and(|s| s.success()))
}

/// Attend `child` au plus `limit` ; le tue au-delà (`None`).
fn wait_bounded(child: &mut Child, limit: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Lance `cmd` et renvoie sa sortie ; panique si l'outil est absent (`absent_msg`), échoue
/// (stderr repris dans le message) ou dépasse [`TOOL_TIMEOUT`].
pub(crate) fn run_checked(cmd: &mut Command, absent_msg: &str, path: &Path) -> Output {
    let tool = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("{absent_msg} ({e})"));
    // Lecture des deux sorties en parallèle : un tube plein bloquerait l'outil.
    let drain = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut buf);
            }
            buf
        })
    };
    let stdout = drain(
        child
            .stdout
            .take()
            .map(|o| Box::new(o) as Box<dyn Read + Send>),
    );
    let stderr = drain(
        child
            .stderr
            .take()
            .map(|e| Box::new(e) as Box<dyn Read + Send>),
    );
    let status = wait_bounded(&mut child, TOOL_TIMEOUT).unwrap_or_else(|| {
        panic!(
            "{tool} dépasse {} s sur {} : tué",
            TOOL_TIMEOUT.as_secs(),
            path.display()
        )
    });
    let out = Output {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    };
    assert!(
        out.status.success(),
        "{tool} a échoué sur {} : {}",
        path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

/// Sorties d'un appel `ffmpeg -v error -y -nostdin <args>` lancé dans un dossier temporaire
/// neuf (noms de sortie relatifs à ce dossier) : `(nom, octets)` de chaque fichier écrit, par nom ;
/// le dossier est supprimé au retour (rien ne s'accumule). Délai [`TOOL_TIMEOUT`].
///
/// # Panics
/// `ffmpeg` absent, en échec ou trop long ; dossier temporaire impossible à créer ou à lire.
#[must_use]
pub fn ffmpeg_outputs(args: &[&str]) -> Vec<(String, Vec<u8>)> {
    use std::sync::atomic::{AtomicU64, Ordering};
    /// Dossier supprimé à la sortie de portée.
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ma-ffmpeg-out-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dossier temporaire");
    // Supprimé même si `ffmpeg` échoue (panique).
    let guard = Cleanup(dir.clone());
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-y", "-nostdin"])
        .args(args)
        .current_dir(&dir);
    run_checked(
        &mut cmd,
        "ffmpeg introuvable : installer le paquet « ffmpeg »",
        &dir,
    );
    let mut out: Vec<(String, Vec<u8>)> = std::fs::read_dir(&guard.0)
        .expect("lecture du dossier temporaire")
        .filter_map(Result::ok)
        .filter(|e| e.path().is_file())
        .map(|e| {
            (
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read(e.path()).expect("sortie de ffmpeg"),
            )
        })
        .collect();
    out.sort();
    out
}

/// `run_checked` pour `ffmpeg` / `ffprobe`.
fn run_tool(tool: &str, args: &[&str], path: &Path) -> Output {
    run_checked(
        Command::new(tool).args(args).arg(path),
        &format!("{tool} introuvable : installer le paquet « ffmpeg »"),
        path,
    )
}

/// `ffmpeg -v error -i <path> <args>`.
fn ffmpeg_run(path: &Path, args: &[&str]) -> Output {
    run_checked(
        Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(args),
        "ffmpeg introuvable : installer le paquet « ffmpeg »",
        path,
    )
}

fn ffprobe_json(path: &Path, args: &[&str]) -> Value {
    let mut full = vec!["-v", "error", "-select_streams", "v:0"];
    full.extend_from_slice(args);
    full.extend_from_slice(&["-of", "json"]);
    let out = run_tool("ffprobe", &full, path);
    serde_json::from_slice(&out.stdout).expect("sortie JSON de ffprobe invalide")
}

/// Entier que `ffprobe` écrit soit en nombre, soit en chaîne.
fn int(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.parse().ok())
}

/// Paquets du 1er flux vidéo, dans l'ordre du fichier.
///
/// # Panics
/// Si `ffprobe` est absent, échoue ou produit une sortie inattendue.
#[must_use]
pub fn ffprobe_packets(path: &Path) -> Vec<ProbePacket> {
    let json = ffprobe_json(path, &["-show_entries", "packet=pts,dts,size,pos,flags"]);
    json["packets"]
        .as_array()
        .expect("ffprobe : « packets » absent")
        .iter()
        .map(|p| ProbePacket {
            pts: int(&p["pts"]),
            dts: int(&p["dts"]),
            size: u32::try_from(int(&p["size"]).expect("ffprobe : taille absente"))
                .expect("ffprobe : taille hors plage"),
            pos: int(&p["pos"]).and_then(|v| u64::try_from(v).ok()),
            key: p["flags"].as_str().is_some_and(|f| f.starts_with('K')),
        })
        .collect()
}

/// Fréquence d'échantillonnage du 1er flux audio selon `ffprobe` (`stream=sample_rate`),
/// `None` s'il n'y en a pas.
///
/// # Panics
/// Si `ffprobe` est absent, échoue ou produit une sortie inattendue.
#[must_use]
pub fn ffprobe_audio_rate(path: &Path) -> Option<u32> {
    let out = run_tool(
        "ffprobe",
        &[
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=sample_rate",
            "-of",
            "json",
        ],
        path,
    );
    let json: Value = serde_json::from_slice(&out.stdout).expect("sortie JSON de ffprobe invalide");
    let rate = int(&json["streams"][0]["sample_rate"])?;
    Some(u32::try_from(rate).expect("ffprobe : fréquence hors plage"))
}

/// Paquets du flux de PID `pid` (`-select_streams i:<pid>`), dans l'ordre du fichier.
///
/// # Panics
/// Si `ffprobe` est absent, échoue ou produit une sortie inattendue.
#[must_use]
pub fn ffprobe_stream_packets(path: &Path, pid: u16) -> Vec<ProbeStreamPacket> {
    let select = format!("i:{pid}");
    let out = run_tool(
        "ffprobe",
        &[
            "-v",
            "error",
            "-select_streams",
            &select,
            "-show_entries",
            "packet=pts,duration,size,pos",
            "-of",
            "json",
        ],
        path,
    );
    let json: Value = serde_json::from_slice(&out.stdout).expect("sortie JSON de ffprobe invalide");
    json["packets"]
        .as_array()
        .expect("ffprobe : « packets » absent")
        .iter()
        .map(|p| ProbeStreamPacket {
            pts: int(&p["pts"]),
            duration: int(&p["duration"]),
            size: u32::try_from(int(&p["size"]).expect("ffprobe : taille absente"))
                .expect("ffprobe : taille hors plage"),
            pos: int(&p["pos"]).and_then(|v| u64::try_from(v).ok()),
        })
        .collect()
}

/// Images décodées du 1er flux vidéo, triées par PTS (ordre de présentation).
///
/// # Panics
/// Si `ffprobe` est absent, échoue ou produit une sortie inattendue.
#[must_use]
pub fn ffprobe_frames(path: &Path) -> Vec<ProbeFrame> {
    let json = ffprobe_json(
        path,
        &[
            "-show_frames",
            "-show_entries",
            "frame=pts,pict_type,key_frame",
        ],
    );
    let mut frames: Vec<ProbeFrame> = json["frames"]
        .as_array()
        .expect("ffprobe : « frames » absent")
        .iter()
        .map(|f| ProbeFrame {
            pts: int(&f["pts"]).expect("ffprobe : pts d'image absent"),
            pict_type: f["pict_type"]
                .as_str()
                .and_then(|s| s.chars().next())
                .expect("ffprobe : pict_type absent"),
            key: int(&f["key_frame"]) == Some(1),
        })
        .collect();
    frames.sort_by_key(|f| f.pts);
    frames
}

/// Flux élémentaire du 1er flux vidéo, extrait par `ffmpeg -c copy` (Annex B / MPEG-2 brut).
///
/// # Panics
/// Si `ffmpeg` est absent ou échoue, ou si le codec n'est pas H.264, HEVC ou MPEG-2.
#[must_use]
pub fn ffmpeg_es(path: &Path) -> Vec<u8> {
    let codec =
        ffprobe_json(path, &["-show_entries", "stream=codec_name"])["streams"][0]["codec_name"]
            .as_str()
            .expect("ffprobe : codec absent")
            .to_owned();
    let format = match codec.as_str() {
        "h264" => "h264",
        "hevc" => "hevc",
        "mpeg2video" => "mpeg2video",
        other => panic!("ffmpeg_es : codec non géré : {other}"),
    };
    let out = ffmpeg_run(path, &["-map", "0:v:0", "-c", "copy", "-f", format, "-"]);
    out.stdout
}

/// Somme MD5 de chaque image décodée (`-f framemd5`), `(pts, md5)` dans l'ordre de sortie. Le
/// PTS est celui du flux, en 90 kHz (`-copyts`, base de temps du démultiplexeur, sans
/// conversion de cadence) : celui de `ffprobe_frames` et de l'index.
///
/// # Panics
/// Si `ffmpeg` est absent, échoue ou produit une sortie inattendue.
#[must_use]
pub fn ffmpeg_framemd5(path: &Path) -> Vec<(i64, String)> {
    let out = ffmpeg_run(
        path,
        &[
            "-copyts",
            "-map",
            "0:v:0",
            "-fps_mode",
            "passthrough",
            "-enc_time_base",
            "demux",
            "-f",
            "framemd5",
            "-",
        ],
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let cols: Vec<&str> = l.split(',').map(str::trim).collect();
            assert!(cols.len() >= 6, "ligne framemd5 inattendue : {l}");
            (
                cols[2].parse().expect("framemd5 : pts invalide"),
                cols[5].to_owned(),
            )
        })
        .collect()
}

/// Analyse `tsanalyze --json` (`TSDuck`), renvoyée telle quelle.
///
/// # Panics
/// Si l'outil est absent (message « `TSDuck` absent : voir BUILD.md §4 »), échoue ou produit du JSON invalide.
#[must_use]
pub fn tsduck_analyze(path: &Path) -> Value {
    let out = run_checked(
        Command::new("tsanalyze").arg("--json").arg(path),
        "TSDuck absent : voir BUILD.md §4",
        path,
    );
    serde_json::from_slice(&out.stdout).expect("sortie JSON de tsanalyze invalide")
}

/// Événement d'un plugin `TSDuck` : paquet (rang dans le fichier, à partir de 0), PID, valeur
/// (paquets manquants pour `continuity`, gigue en ns pour `pcrverify`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TsduckEvent {
    pub packet: u64,
    pub pid: u16,
    pub value: Option<i64>,
}

/// PCR ou PTS relevé par `pcrextract` : paquet, PID, valeur (PCR en ticks de 27 MHz, PTS en
/// 90 kHz).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TsduckPcr {
    pub packet: u64,
    pub pid: u16,
    pub pcr: Option<u64>,
    pub pts: Option<u64>,
}

const TSDUCK_ABSENT: &str = "TSDuck absent : voir BUILD.md §4";

/// Étiquette du compteur placé en tête de chaque chaîne `tsp` (paquets lus dans le fichier).
const READ_TAG: &str = "lus";

/// Nombre de paquets du fichier : taille repérée sur cinq octets de synchro consécutifs (188,
/// 192 avec préfixe de 4 octets, 204 ou 208), puis longueur / taille.
///
/// # Panics
/// Si le fichier est illisible ou si aucune taille ne convient.
fn packets_in(path: &Path) -> u64 {
    let len = std::fs::metadata(path)
        .unwrap_or_else(|e| panic!("{} : {e}", path.display()))
        .len();
    let mut head = Vec::new();
    std::io::Read::read_to_end(
        &mut std::io::Read::take(
            std::fs::File::open(path).unwrap_or_else(|e| panic!("{} : {e}", path.display())),
            5 * 208 + 4,
        ),
        &mut head,
    )
    .unwrap_or_else(|e| panic!("{} : {e}", path.display()));
    let size = [(188usize, 0usize), (192, 4), (204, 0), (208, 0)]
        .into_iter()
        .find(|&(size, at)| (0..5).all(|k| head.get(at + k * size) == Some(&0x47)))
        .unwrap_or_else(|| panic!("{} : taille de paquet introuvable", path.display()))
        .0;
    len / size as u64
}

/// Paquets lus d'après la ligne du compteur de tête (« count: lus: total: counted N packets »).
fn packets_read(log: &str) -> Option<u64> {
    let rest = log.lines().find_map(|l| {
        l.split_once(&format!("count: {READ_TAG}: total: counted "))?
            .1
            .into()
    })?;
    rest.split_whitespace()
        .next()?
        .replace(',', "")
        .parse()
        .ok()
}

/// Vérifie que `tsp` a lu tout le fichier (`want` paquets) : la ligne du compteur de tête est
/// exigée. Sans elle (outil muet, format changé) ou avec un compte inférieur (`tsp` s'arrête au
/// premier octet de synchro faux, ou sur une taille de paquet qu'il ne lit pas), la comparaison
/// se ferait à vide : l'oracle échoue.
fn check_read_all(log: &str, want: u64, path: &Path) {
    match packets_read(log) {
        Some(n) => assert!(
            n == want,
            "TSDuck n'a lu que {n} paquets sur {want} de {} : {log}",
            path.display()
        ),
        None => panic!(
            "TSDuck : ligne « count: {READ_TAG}: total » absente pour {} : {log}",
            path.display()
        ),
    }
}

/// `tsp --synchronous-log -I file <path> -P count --total --tag lus <plugins…> -O drop` ;
/// renvoie la sortie d'erreur (journal des plugins), après avoir vérifié que tout le fichier a été
/// lu. Journal synchrone : le journal asynchrone par défaut perd des messages quand il en reçoit
/// beaucoup (21 lignes `continuity` sur 110 097 perdues sur `tr_flood`).
fn tsp(path: &Path, plugins: &[&str]) -> String {
    let out = run_checked(
        Command::new("tsp")
            .arg("--synchronous-log")
            .args(["-I", "file"])
            .arg(path)
            .args(["-P", "count", "--total", "--tag", READ_TAG])
            .args(plugins)
            .args(["-O", "drop"]),
        TSDUCK_ABSENT,
        path,
    );
    let log = String::from_utf8_lossy(&out.stderr).into_owned();
    check_read_all(&log, packets_in(path), path);
    log
}

/// Discontinuités de compteur relevées par `tsp -P continuity` (une par paquet signalé, au paquet
/// qui révèle le défaut ; `value` = paquets manquants annoncés).
///
/// # Panics
/// Si `TSDuck` est absent (« `TSDuck` absent : voir BUILD.md §4 ») ou échoue.
#[must_use]
pub fn tsduck_continuity(path: &Path) -> Vec<TsduckEvent> {
    parse_continuity(&tsp(path, &["-P", "continuity", "--json-line"]))
}

/// Lignes `continuity: {json}` du journal ; toute ligne du plugin doit être reconnue.
fn parse_continuity(log: &str) -> Vec<TsduckEvent> {
    log.lines()
        .filter_map(|l| l.split_once("continuity: ").map(|x| x.1))
        .map(|j| {
            let v: Value = serde_json::from_str(j)
                .unwrap_or_else(|e| panic!("continuity : ligne non reconnue ({e}) : {j}"));
            TsduckEvent {
                packet: v["index"].as_u64().expect("continuity : index absent"),
                pid: u16::try_from(v["pid"].as_u64().expect("continuity : PID absent"))
                    .expect("continuity : PID hors plage"),
                value: v["packets"].as_i64(),
            }
        })
        .collect()
}

/// PCR et PTS de chaque PID, dans l'ordre du fichier (`tsp -P pcrextract --csv`).
///
/// # Panics
/// Si `TSDuck` est absent ou échoue, ou si une ligne CSV est inattendue.
#[must_use]
pub fn tsduck_pcrextract(path: &Path) -> Vec<TsduckPcr> {
    // Le CSV va dans un fichier à part : sur la sortie d'erreur, il se mêlerait au journal de tsp.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let csv = std::env::temp_dir().join(format!(
        "ma-pcrextract-{}-{}.csv",
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let csv_arg = csv.to_string_lossy().into_owned();
    tsp(
        path,
        &[
            "-P",
            "pcrextract",
            "--csv",
            "--pcr",
            "--pts",
            "--output-file",
            &csv_arg,
        ],
    );
    let text = std::fs::read_to_string(&csv)
        .unwrap_or_else(|e| panic!("pcrextract : {} illisible : {e}", csv.display()));
    let _ = std::fs::remove_file(&csv);
    parse_pcrextract(&text)
}

/// En-tête du CSV de `pcrextract`, exigé (l'outil a bien produit son tableau).
const PCREXTRACT_HEADER: &str = "PID,Packet index in TS,Packet index in PID,Type,";

/// CSV de `pcrextract` : l'en-tête est exigé, et toute ligne qui commence
/// par un PID numérique doit être reconnue.
fn parse_pcrextract(log: &str) -> Vec<TsduckPcr> {
    assert!(
        log.lines().any(|l| l.starts_with(PCREXTRACT_HEADER)),
        "pcrextract : en-tête du CSV absent : {log}"
    );
    log.lines()
        .filter(|l| {
            l.split(',')
                .next()
                .is_some_and(|c| c.parse::<u16>().is_ok())
        })
        .map(|l| {
            parse_pcrextract_row(l)
                .unwrap_or_else(|| panic!("pcrextract : ligne non reconnue : {l}"))
        })
        .collect()
}

/// Une ligne de données du CSV de `pcrextract`.
fn parse_pcrextract_row(l: &str) -> Option<TsduckPcr> {
    let c: Vec<&str> = l.split(',').collect();
    if c.len() < 6 {
        return None;
    }
    let pid = c[0].parse::<u16>().ok()?;
    let packet = c[1].parse::<u64>().ok()?;
    let value = c[5].parse::<u64>().ok()?;
    let (pcr, pts) = match c[3] {
        "PCR" => (Some(value), None),
        "PTS" => (None, Some(value)),
        _ => return None,
    };
    Some(TsduckPcr {
        packet,
        pid,
        pcr,
        pts,
    })
}

/// Débit du multiplex (bit/s) : médiane des débits des intervalles entre PCR consécutifs d'un même
/// PID (0 < ΔPCR ≤ 100 ms). Contrairement à l'estimation de `tsanalyze`, un PCR qui saute (fichier
/// `tr_pcr`) ne la fausse pas.
fn median_bitrate(pcrs: &[TsduckPcr]) -> u64 {
    let mut last: std::collections::HashMap<u16, (u64, u64)> = std::collections::HashMap::new();
    let mut rates: Vec<u128> = Vec::new();
    for r in pcrs {
        let Some(pcr) = r.pcr else { continue };
        if let Some((p0, v0)) = last.insert(r.pid, (r.packet, pcr))
            && pcr > v0
            && pcr - v0 <= 2_700_000
            && r.packet > p0
        {
            let (bits, ticks) = (u128::from(r.packet - p0) * 188 * 8, u128::from(pcr - v0));
            rates.push((bits * 27_000_000 + ticks / 2) / ticks);
        }
    }
    assert!(
        !rates.is_empty(),
        "pcrverify : aucun intervalle de PCR exploitable"
    );
    rates.sort_unstable();
    u64::try_from(rates[rates.len() / 2]).expect("débit hors plage")
}

/// PCR dont la gigue dépasse `max_ns` d'après `tsp -P pcrverify` (chaque PCR comparé au précédent
/// du même PID, au débit du multiplex : médiane des intervalles de PCR) ; `value` = gigue signée
/// en ns.
///
/// `pcrverify` ne donne pas le numéro du paquet : chaque PCR signalé est rapproché, dans l'ordre,
/// du PCR de `pcrextract` dont la gigue recalculée est la même (à 1 tick près).
///
/// # Panics
/// Si `TSDuck` est absent ou échoue, ou si un PCR signalé n'a pas de correspondant.
#[must_use]
pub fn tsduck_pcrverify(path: &Path, max_ns: u32) -> Vec<TsduckEvent> {
    let pcrs = tsduck_pcrextract(path);
    let bitrate = median_bitrate(&pcrs);
    let max_ticks = u64::from(max_ns) * 27 / 1000;
    let log = tsp(
        path,
        &[
            "-P",
            "pcrverify",
            "--absolute",
            "--bitrate",
            &bitrate.to_string(),
            "--jitter-max",
            &max_ticks.to_string(),
        ],
    );
    let reported = parse_pcrverify(&log);
    // Gigue recalculée de chaque PCR (sauf le premier de son PID) : (PID, paquet, gigue).
    let mut last: std::collections::HashMap<u16, (u64, u64)> = std::collections::HashMap::new();
    let mut computed = Vec::new();
    for r in &pcrs {
        let Some(pcr) = r.pcr else { continue };
        if let Some((p0, v0)) = last.insert(r.pid, (r.packet, pcr)) {
            let expected = i128::from(r.packet - p0) * 188 * 8 * 27_000_000 / i128::from(bitrate);
            let jitter = i128::from(pcr) - i128::from(v0) - expected;
            computed.push((r.pid, r.packet, jitter));
        }
    }
    let mut cursor = 0;
    reported
        .into_iter()
        .map(|(pid, jitter)| {
            let k = computed[cursor..]
                .iter()
                .position(|c| c.0 == pid && (c.2 - i128::from(jitter)).abs() <= 1)
                .unwrap_or_else(|| {
                    panic!("pcrverify : gigue {jitter} sur {pid:#x} sans PCR correspondant")
                });
            let packet = computed[cursor + k].1;
            cursor += k + 1;
            TsduckEvent {
                packet,
                pid,
                value: Some((jitter * 1000 + jitter.signum() * 13) / 27),
            }
        })
        .collect()
}

/// Journal de `pcrverify` : la ligne de bilan (« pcrverify: N PCR OK ») est exigée, et chaque
/// ligne « pcrverify: PID » doit être reconnue ; rend (PID, gigue en ticks) des PCR signalés.
fn parse_pcrverify(log: &str) -> Vec<(u16, i64)> {
    assert!(
        log.lines().any(|l| l
            .split_once("pcrverify: ")
            .is_some_and(|x| x.1.contains(" PCR OK"))),
        "pcrverify : ligne de bilan absente : {log}"
    );
    log.lines()
        .filter_map(|l| l.split_once("pcrverify: PID ").map(|x| x.1))
        .map(|rest| {
            let parsed = (|| {
                let pid = u16::from_str_radix(rest.get(2..6)?, 16).ok()?;
                let jitter = rest
                    .split_once("PCR jitter: ")?
                    .1
                    .split_whitespace()
                    .next()?;
                Some((pid, jitter.replace(',', "").parse().ok()?))
            })();
            parsed.unwrap_or_else(|| panic!("pcrverify : ligne non reconnue : {rest}"))
        })
        .collect()
}

/// Débit (`tsanalyze --json`, paquets TEI exclus) et nombre de paquets TEI de chaque PID
/// (`tsp -P filter --valid --negate -P count`, qui compte aussi les paquets à octet de synchro
/// faux).
///
/// # Panics
/// Si `TSDuck` est absent ou échoue, ou si sa sortie est inattendue.
#[must_use]
pub fn tsduck_pid_stats(path: &Path) -> Vec<(u16, u64, u64)> {
    let json = tsduck_analyze_all(path);
    let invalid = parse_invalid_counts(&tsp(
        path,
        &[
            "-P",
            "filter",
            "--valid",
            "--negate",
            "-P",
            "count",
            "--summary",
            "--total",
        ],
    ));
    json["pids"]
        .as_array()
        .expect("tsanalyze : « pids » absent")
        .iter()
        .map(|p| {
            let pid = u16::try_from(p["id"].as_u64().expect("tsanalyze : id absent"))
                .expect("tsanalyze : PID hors plage");
            let tei = invalid.iter().find(|x| x.0 == pid).map_or(0, |x| x.1);
            (pid, p["bitrate"].as_u64().unwrap_or(0), tei)
        })
        .collect()
}

/// `tsanalyze --json`, après avoir vérifié qu'il a lu tout le fichier (il s'arrête, comme `tsp`,
/// à la synchro perdue).
fn tsduck_analyze_all(path: &Path) -> Value {
    let json = tsduck_analyze(path);
    let read = json["ts"]["packets"]["total"]
        .as_u64()
        .unwrap_or_else(|| panic!("tsanalyze : « ts.packets.total » absent : {json}"));
    let want = packets_in(path);
    assert!(
        read == want,
        "tsanalyze n'a lu que {read} paquets sur {want} de {}",
        path.display()
    );
    json
}

/// Débit moyen de chaque PID (bit/s, 188 octets par paquet) selon la norme, tiré des données de
/// `TSDuck` : part en paquets du PID (`tsanalyze`) × débit moyen du multiplex, soit les paquets
/// des intervalles valides (0 < ΔPCR ≤ 100 ms) du premier PID de PCR divisés par leur durée en
/// PCR (`pcrextract`). ISO/IEC 13818-1 §2.4.2.2 (équation 2-4) donne le débit de chaque intervalle
/// entre deux PCR ; le débit moyen sur une durée est donc le total des octets divisé par le total
/// du temps.
///
/// Le débit de `tsanalyze` n'est pas celui-là sur un multiplex à débit variable : il vaut la
/// moyenne **non pondérée** des débits des intervalles de PCR (vérifié à l'unité près sur
/// `h264_720p_closed`, `hevc_720p_main10`, `hevc_720p_open_gop` et `h264_1080p_crop_top`), qui
/// surpondère les intervalles courts (jusqu'à +15 % sur `hevc_720p_open_gop`). Les deux
/// coïncident sur un CBR.
///
/// # Panics
/// Si `TSDuck` est absent ou échoue, si sa sortie est inattendue, ou sans intervalle de PCR
/// valide.
#[must_use]
pub fn tsduck_pid_mean_rates(path: &Path) -> Vec<(u16, f64)> {
    let json = tsduck_analyze_all(path);
    let pcrs = tsduck_pcrextract(path);
    let reference = pcrs
        .iter()
        .find(|r| r.pcr.is_some())
        .expect("pcrextract : aucun PCR")
        .pid;
    let (mut packets, mut ticks) = (0u64, 0u64);
    let mut last: Option<(u64, u64)> = None;
    for r in pcrs.iter().filter(|r| r.pid == reference) {
        let Some(v) = r.pcr else { continue };
        if let Some((p0, v0)) = last {
            let wrap = (1u64 << 33) * 300;
            let d = (v + wrap - v0) % wrap;
            if d > 0 && d <= 2_700_000 && r.packet > p0 {
                packets += r.packet - p0;
                ticks += d;
            }
        }
        last = Some((r.packet, v));
    }
    assert!(ticks > 0, "pcrextract : aucun intervalle de PCR valide");
    #[allow(clippy::cast_precision_loss)]
    let mux = packets as f64 * 1504.0 * 27e6 / ticks as f64;
    let pids: Vec<(u16, u64)> = json["pids"]
        .as_array()
        .expect("tsanalyze : « pids » absent")
        .iter()
        .map(|p| {
            (
                u16::try_from(p["id"].as_u64().expect("tsanalyze : id absent"))
                    .expect("tsanalyze : PID hors plage"),
                p["packets"]["total"].as_u64().unwrap_or(0),
            )
        })
        .collect();
    let total: u64 = pids.iter().map(|p| p.1).sum();
    assert!(total > 0, "tsanalyze : aucun paquet");
    #[allow(clippy::cast_precision_loss)]
    pids.into_iter()
        .map(|(pid, n)| (pid, n as f64 / total as f64 * mux))
        .collect()
}

/// Comptes par PID du second `count` (paquets invalides) : la ligne de total (« count: total:
/// counted N packets ») est exigée, chaque ligne « count: PID » doit être reconnue, et leur somme
/// doit égaler le total.
fn parse_invalid_counts(log: &str) -> Vec<(u16, u64)> {
    let total: u64 = log
        .lines()
        .find_map(|l| {
            let rest = l.split_once("count: total: counted ")?.1;
            rest.split_whitespace()
                .next()?
                .replace(',', "")
                .parse()
                .ok()
        })
        .unwrap_or_else(|| panic!("count : ligne de total absente : {log}"));
    let per_pid: Vec<(u16, u64)> = log
        .lines()
        .filter_map(|l| l.split_once("count: PID").map(|x| x.1))
        .map(|rest| {
            let parsed = (|| {
                let (pid, n) = rest.split_once("):")?;
                let pid = pid.split_once("(0x")?.1;
                Some((
                    u16::from_str_radix(pid, 16).ok()?,
                    n.split_whitespace().next()?.replace(',', "").parse().ok()?,
                ))
            })();
            parsed.unwrap_or_else(|| panic!("count : ligne non reconnue : {rest}"))
        })
        .collect();
    assert_eq!(
        per_pid.iter().map(|x| x.1).sum::<u64>(),
        total,
        "count : somme des PID différente du total : {log}"
    );
    per_pid
}

/// Racine du dépôt (deux niveaux au-dessus de la crate).
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("racine du dépôt introuvable")
        .to_path_buf()
}

/// Fichiers `*.ts` de `dir` (ou du dossier par défaut `corpus/private`), triés.
fn private_corpus_in(dir: Option<&Path>) -> Vec<PathBuf> {
    let default = repo_root().join("corpus/private");
    let dir = dir.unwrap_or(&default);
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "ts"))
        .collect();
    files.sort();
    files
}

/// Corpus privé du dossier `env` (`$MA_CORPUS_PRIVATE`, s'il est défini) ou du dossier par
/// défaut. Un dossier donné explicitement doit être lisible et contenir au moins un `.ts` : sinon
/// panique qui cite le chemin (une variable mal réglée ne passe jamais pour un corpus absent).
fn private_corpus_from(env: Option<&Path>) -> Vec<PathBuf> {
    if let Some(dir) = env {
        if let Err(e) = std::fs::read_dir(dir) {
            panic!(
                "MA_CORPUS_PRIVATE={} : dossier illisible ({e})",
                dir.display()
            );
        }
        let files = private_corpus_in(Some(dir));
        assert!(
            !files.is_empty(),
            "MA_CORPUS_PRIVATE={} : aucun fichier .ts",
            dir.display()
        );
        return files;
    }
    private_corpus_in(None)
}

/// Fichiers `*.ts` du corpus privé : `$MA_CORPUS_PRIVATE`, sinon `<dépôt>/corpus/private`.
/// Sans la variable, liste vide ⇒ affiche `corpus privé absent : test non exécuté` (le test doit
/// alors s'arrêter).
///
/// # Panics
/// `MA_CORPUS_PRIVATE` défini (non vide) mais illisible ou sans fichier `.ts` : le chemin est
/// cité.
#[must_use]
pub fn private_corpus() -> Vec<PathBuf> {
    let env = std::env::var_os("MA_CORPUS_PRIVATE").filter(|d| !d.is_empty());
    let files = private_corpus_from(env.as_deref().map(Path::new));
    if files.is_empty() {
        eprintln!("corpus privé absent : test non exécuté");
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpus_file;

    #[test]
    fn ffprobe_packets_of_closed_h264() {
        let p = ffprobe_packets(&corpus_file("h264_720p_closed"));
        assert_eq!(p.len(), 250);
        assert!(p[0].key);
        assert!(p.iter().all(|x| x.pts.is_some()));
    }

    #[test]
    fn ffprobe_frames_types() {
        let f = ffprobe_frames(&corpus_file("h264_720p_closed"));
        assert_eq!(f.len(), 250);
        assert_eq!(f.iter().filter(|x| x.pict_type == 'I').count(), 10);
        assert!(f.windows(2).all(|w| w[0].pts < w[1].pts));
    }

    #[test]
    fn manifest_gop_matches_ffprobe() {
        for name in [
            "mpeg2_576i_closed",
            "h264_1080p_crop_top",
            "h264_1080i_mbaff",
            "h264_720p_pts_wrap",
            "h264_720p_nob",
        ] {
            let e = crate::manifest(name);
            let frames = ffprobe_frames(&corpus_file(name));
            assert_eq!(frames.len(), e.frames as usize, "{name}");
            let intra: Vec<usize> = frames
                .iter()
                .enumerate()
                .filter(|(_, f)| f.pict_type == 'I')
                .map(|(i, _)| i)
                .collect();
            assert!(intra.len() >= 2, "{name}");
            assert!(
                intra.windows(2).all(|w| w[1] - w[0] == e.gop as usize),
                "{name} : I aux positions {intra:?}, gop manifeste {}",
                e.gop
            );
        }
    }

    #[test]
    fn new_files_have_their_announced_features() {
        let crop = corpus_file("h264_1080p_crop_top");
        let out = Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "v:0", "-show_entries"])
            .args(["stream=width,height,coded_height", "-of", "csv=p=0"])
            .arg(&crop)
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).lines().next(),
            Some("1920,1080,1080")
        );
        // Le rognage figure dans le SPS : ffprobe affiche la taille rognée.
        // MBAFF : le SPS de h264_1080i_mbaff porte mb_adaptive_frame_field_flag = 1.
        let trace = Command::new("ffmpeg")
            .args(["-v", "debug", "-i"])
            .arg(corpus_file("h264_1080i_mbaff"))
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
            ])
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&trace.stderr)
                .contains("mb_adaptive_frame_field_flag                                1 = 1")
        );
        let wrap = ffprobe_packets(&corpus_file("h264_720p_pts_wrap"));
        let pts: Vec<i64> = wrap.iter().filter_map(|p| p.pts).collect();
        assert!(pts.iter().any(|&t| t < 0) && pts.iter().any(|&t| t > 0 && t < 10_000));
    }

    #[test]
    fn ffmpeg_es_starts_with_start_code() {
        let es = ffmpeg_es(&corpus_file("h264_720p_closed"));
        assert!(es.starts_with(&[0, 0, 0, 1]) || es.starts_with(&[0, 0, 1]));
    }

    #[test]
    fn framemd5_has_one_entry_per_frame() {
        let path = corpus_file("h264_720p_closed");
        let m = ffmpeg_framemd5(&path);
        assert_eq!(m.len(), 250);
        assert_eq!(m[0].1.len(), 32);
        // PTS du flux (90 kHz), ceux de ffprobe.
        let mut pts: Vec<i64> = m.iter().map(|x| x.0).collect();
        pts.sort_unstable();
        let probe: Vec<i64> = ffprobe_frames(&path).iter().map(|f| f.pts).collect();
        assert_eq!(pts, probe);
    }

    #[test]
    fn tsduck_reports_the_video_service() {
        let v = tsduck_analyze(&corpus_file("h264_720p_closed"));
        assert!(v["pids"].as_array().is_some_and(|p| !p.is_empty()), "{v}");
    }

    #[test]
    fn tsduck_continuity_finds_a_removed_packet() {
        let entry = crate::manifest("tr_cc");
        let events = tsduck_continuity(&corpus_file("tr_cc"));
        // Le premier attendu 1.4 du manifeste suit le paquet retiré : TSDuck le voit au même
        // paquet, sur le même PID, avec un paquet manquant.
        let first = entry
            .expect()
            .iter()
            .find(|x| x.ind == "1.4")
            .expect("tr_cc : aucun 1.4 attendu");
        let found = events
            .iter()
            .find(|e| e.packet == first.packet)
            .unwrap_or_else(|| panic!("TSDuck : rien au paquet {} ({events:?})", first.packet));
        assert_eq!(Some(found.pid), first.pid);
        assert_eq!(found.value, Some(1));
        assert_eq!(tsduck_continuity(&corpus_file("ts_tr")), vec![]);
    }

    #[test]
    fn tsduck_pcrextract_lists_pcrs() {
        let rows = tsduck_pcrextract(&corpus_file("ts_tr"));
        let pcrs = |pid: u16| {
            rows.iter()
                .filter(|r| r.pid == pid && r.pcr.is_some())
                .count()
        };
        // 20 s, PCR toutes les 30 ms au plus sur chaque PID de PCR.
        assert!(pcrs(0x100) >= 600, "{}", pcrs(0x100));
        assert!(pcrs(0x201) >= 600, "{}", pcrs(0x201));
        let pts = rows
            .iter()
            .filter(|r| r.pid == 0x101 && r.pts.is_some())
            .count();
        assert!(pts >= 800, "{pts}");
        assert!(rows.iter().all(|r| r.pcr.is_some() != r.pts.is_some()));
        assert!(rows.windows(2).all(|w| w[0].packet <= w[1].packet));
    }

    #[test]
    fn tsduck_pcrverify_reports_the_shifted_pcr() {
        let entry = crate::manifest("tr_pcr");
        let accuracy = entry
            .expect()
            .iter()
            .find(|x| x.ind == "2.4")
            .expect("tr_pcr : 2.4 attendu");
        let events = tsduck_pcrverify(&corpus_file("tr_pcr"), 500);
        // pcrverify compare chaque PCR au précédent du PID : +593 ns sur le PCR décalé.
        let e = events
            .iter()
            .find(|e| e.packet == accuracy.packet)
            .unwrap_or_else(|| {
                panic!(
                    "pcrverify : rien au paquet {} ({events:?})",
                    accuracy.packet
                )
            });
        assert_eq!(e.pid, 0x100);
        assert!((580..=600).contains(&e.value.unwrap()), "{e:?}");
        assert_eq!(tsduck_pcrverify(&corpus_file("ts_tr"), 500), vec![]);
    }

    /// Report de T6 (m7) : un fichier que `TSDuck` ne lit qu'en partie (`tsp` s'arrête au premier
    /// octet de synchro faux de `tr_sync`, au paquet 500) fait échouer l'oracle au lieu de rendre
    /// une liste vide.
    #[test]
    #[should_panic(expected = "TSDuck n'a lu que 500 paquets sur 53300")]
    fn tsduck_oracle_refuses_a_partial_read() {
        let _ = tsduck_continuity(&corpus_file("tr_sync"));
    }

    /// Report de T6 (m7) : chaque oracle exige au moins une ligne reconnue de l'outil.
    #[test]
    fn tsduck_logs_need_a_recognised_line() {
        let silent = "";
        for f in [
            (|l: &str| assert!(packets_read(l).is_some())) as fn(&str),
            |l| drop(parse_pcrextract(l)),
            |l| drop(parse_pcrverify(l)),
            |l| drop(parse_invalid_counts(l)),
        ] {
            let r = std::panic::catch_unwind(|| f(silent));
            assert!(r.is_err());
        }
        // Lignes du plugin au format inconnu : refusées, jamais ignorées.
        for (f, log) in [
            (
                (|l: &str| drop(parse_continuity(l))) as fn(&str),
                "* continuity: PID 0x0101, missing 1",
            ),
            (
                |l| drop(parse_pcrextract(l)),
                "PID,Packet index in TS,Packet index in PID,Type,Count\n256,x,0,PCR,1,5",
            ),
            (
                |l| drop(parse_pcrverify(l)),
                "* pcrverify: PID 0x0100, jitter 593 ns\n* pcrverify: 10 PCR OK",
            ),
            (
                |l| drop(parse_invalid_counts(l)),
                "* count: PID 256: 1\n* count: total: counted 1 packets out of 1",
            ),
        ] {
            let r = std::panic::catch_unwind(|| f(log));
            assert!(r.is_err(), "{log}");
        }
        assert_eq!(
            packets_read("* count: lus: total: counted 53,300 packets out of 53,300"),
            Some(53_300)
        );
        assert_eq!(
            parse_invalid_counts(
                "* count: PID  256 (0x0100):          1 packets\n* count: total: counted 1 packets out of 1"
            ),
            vec![(0x100, 1)]
        );
    }

    #[test]
    fn tsduck_pid_stats_of_cbr25() {
        let entry = crate::manifest("ts_cbr25");
        let stats = tsduck_pid_stats(&corpus_file("ts_cbr25"));
        let mux: u64 = stats.iter().map(|s| s.1).sum();
        let want = entry.muxrate().unwrap();
        assert!(mux.abs_diff(want) * 100 <= want, "multiplex {mux} b/s");
        let video = stats.iter().find(|s| s.0 == 0x100).unwrap();
        let bps = entry.expected_bps(0x100).unwrap();
        assert!(video.1.abs_diff(bps) * 100 <= bps, "{video:?} contre {bps}");
        assert!(stats.iter().all(|s| s.2 == 0), "aucun TEI");
        // TEI comptés par PID (tr_tei : un paquet sur chacun des quatre PID).
        let tei = tsduck_pid_stats(&corpus_file("tr_tei"));
        for pid in [0x100, 0x101, 0x0000, 0x201] {
            assert_eq!(
                tei.iter().find(|s| s.0 == pid).map(|s| s.2),
                Some(1),
                "{pid:#x}"
            );
        }
    }

    #[test]
    fn private_corpus_empty_without_env() {
        let dir = std::env::temp_dir().join(format!("ma-oracle-empty-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("README.md"), b"x").unwrap();
        let found = private_corpus_in(Some(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, Vec::<PathBuf>::new());
        assert_eq!(
            private_corpus_in(Some(Path::new("/nonexistent-private"))),
            Vec::<PathBuf>::new()
        );
    }

    /// `MA_CORPUS_PRIVATE` défini mais inutilisable : panique qui cite le chemin, jamais un
    /// corpus « absent » silencieux.
    #[test]
    #[should_panic(expected = "/nonexistent-private")]
    fn private_corpus_env_unreadable_dir_panics() {
        let _ = private_corpus_from(Some(Path::new("/nonexistent-private")));
    }

    #[test]
    fn private_corpus_env_dir_without_ts_panics() {
        let dir = std::env::temp_dir().join(format!("ma-oracle-no-ts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        let r = std::panic::catch_unwind(|| private_corpus_from(Some(&dir)));
        std::fs::remove_dir_all(&dir).unwrap();
        let msg = r.unwrap_err();
        let msg = msg.downcast_ref::<String>().unwrap();
        assert!(msg.contains(&*dir.to_string_lossy()), "{msg}");
    }

    #[test]
    fn private_corpus_env_dir_with_ts_is_listed() {
        let dir = std::env::temp_dir().join(format!("ma-oracle-ts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.ts"), b"x").unwrap();
        let found = private_corpus_from(Some(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, vec![dir.join("a.ts")]);
    }

    #[test]
    fn private_corpus_reads_env_dir() {
        let dir = std::env::temp_dir().join(format!("ma-oracle-env-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.ts"), b"x").unwrap();
        std::fs::write(dir.join("b.txt"), b"x").unwrap();
        let found = private_corpus_in(Some(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, vec![dir.join("a.ts")]);
    }

    #[test]
    fn ffprobe_stream_packets_of_tracks() {
        let path = corpus_file("ts_tracks");
        for (pid, duration, min) in [(0x101, 2160, 160), (0x102, 2880, 120), (0x103, 1920, 180)] {
            let p = ffprobe_stream_packets(&path, pid);
            assert!(p.len() >= min, "PID {pid:#x} : {} paquets", p.len());
            assert!(p.iter().all(|x| x.duration == Some(duration)), "{pid:#x}");
            assert!(
                p.windows(2)
                    .all(|w| w[1].pts.zip(w[0].pts).map(|(b, a)| b - a) == Some(duration)),
                "{pid:#x}"
            );
        }
    }

    #[test]
    fn raw_es_files_equal_ffmpeg_es() {
        for (es, src) in [
            ("es_h264", "h264_720p_closed"),
            ("es_hevc", "hevc_720p_main10"),
            ("es_mpeg2", "mpeg2_576i_closed"),
        ] {
            let got = std::fs::read(corpus_file(es)).unwrap();
            assert_eq!(got, ffmpeg_es(&corpus_file(src)), "{es}");
        }
        assert_eq!(
            std::fs::read(corpus_file("es_h264_bin")).unwrap(),
            std::fs::read(corpus_file("es_h264")).unwrap()
        );
    }
}
