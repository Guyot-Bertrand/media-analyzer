//! Fichiers ouverts et adresses contactées par un programme, relevés par `strace` : preuve qu'un lecteur
//! d'une copie locale n'en sort pas (`COPY.PLAY.01`, `COPY.TABLE.01`). Outils : BUILD.md §4.

use std::collections::HashMap;
use std::ffi::OsString;
use std::net::{IpAddr, SocketAddr};
use std::os::unix::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use anyhow::{Context, bail, ensure};

/// Ce qu'un lecteur a fait d'un manifeste. Chemins absolus, sans « .. ».
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trace {
    /// Fichiers ouverts, tels que le noyau les désigne : liens suivis.
    pub opened: Vec<PathBuf>,
    /// Chemins demandés, qu'ils aient été ouverts ou non.
    pub tried: Vec<PathBuf>,
    /// Adresses IP demandées, jointes ou non.
    pub connected: Vec<SocketAddr>,
    /// Images et trames audio décodées, tous flux comptés.
    pub frames: u64,
}

impl Trace {
    /// Chemins, ouverts ou essayés, sous `root` mais hors de `allowed`.
    #[must_use]
    pub fn outside(&self, root: &Path, allowed: &Path) -> Vec<&Path> {
        let all = self.opened.iter().chain(&self.tried).map(PathBuf::as_path);
        all.filter(|p| p.starts_with(root) && !p.starts_with(allowed))
            .collect()
    }
}

/// Programme suivi : ce qu'il a ouvert, et son issue.
#[derive(Debug)]
pub struct Traced {
    /// `frames` à 0.
    pub trace: Trace,
    pub status: ExitStatus,
    /// Sorties standard et d'erreur, l'une après l'autre.
    pub output: String,
}

/// `strace -f -e trace=open,openat,openat2,connect ffmpeg -i <manifest> -map 0 -f null -`, `manifest` pouvant
/// être une adresse ; les flux que `FFmpeg` ne sait pas décoder (SCTE-35, ID3) sont laissés. Un manifeste que
/// `FFmpeg` refuse n'est pas une erreur : aucune image.
///
/// # Errors
/// `strace` ou `ffmpeg` absent, processus que le système interdit de tracer, `timeout` dépassé, trace illisible.
pub fn ffmpeg_trace(manifest: &Path, timeout: Duration) -> anyhow::Result<Trace> {
    ffmpeg_trace_with(manifest, &[], timeout)
}

/// [`ffmpeg_trace`], `limits` s'ajoutant aux options de sortie (`-t` : `FFmpeg` attend sans fin la suite d'un
/// MPD en direct).
///
/// # Errors
/// Celles de [`ffmpeg_trace`].
pub fn ffmpeg_trace_with(
    manifest: &Path,
    limits: &[&str],
    timeout: Duration,
) -> anyhow::Result<Trace> {
    ensure!(
        crate::tool_available("ffmpeg"),
        "ffmpeg introuvable : installer le paquet « ffmpeg » (BUILD.md §4)"
    );
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-hide_banner", "-v", "verbose", "-i"])
        .arg(manifest)
        .args(["-map", "0", "-dn", "-ignore_unknown"])
        .args(limits)
        .args(["-f", "null", "-"]);
    let done = traced(&cmd, timeout)?;
    Ok(Trace {
        frames: decoded(&done.output),
        ..done.trace
    })
}

/// Lance `cmd` (programme, arguments, environnement) sous `strace`, dans un dossier vide.
///
/// # Errors
/// Voir [`ffmpeg_trace`].
pub fn traced(cmd: &Command, timeout: Duration) -> anyhow::Result<Traced> {
    let dir = tempfile::tempdir().context("dossier de la trace")?;
    let log = dir.path().join("trace");
    let cwd = dir.path().join("vide");
    std::fs::create_dir(&cwd)?;
    let mut strace = Command::new("strace");
    strace
        .args(["-f", "-y", "-s", "4096"])
        .args(["-e", "trace=open,openat,openat2,connect", "-o"])
        .arg(&log)
        // Sous `strace`, pas l'inverse : tué, lui laisserait le programme courir.
        .args(["timeout", "-s", "KILL"])
        .arg(format!("{:.3}", timeout.as_secs_f64()))
        .arg(cmd.get_program())
        .args(cmd.get_args())
        .current_dir(&cwd)
        .stdin(Stdio::null());
    for (key, value) in cmd.get_envs() {
        match value {
            Some(v) => strace.env(key, v),
            None => strace.env_remove(key),
        };
    }
    let out = strace
        .output()
        .context("strace introuvable : installer le paquet « strace » (BUILD.md §4)")?;
    let output = [out.stdout, out.stderr].concat();
    let output = String::from_utf8_lossy(&output).into_owned();
    // `timeout` se tue lui-même avec le programme : `strace` finit comme lui.
    let killed = std::os::unix::process::ExitStatusExt::signal(&out.status) == Some(9);
    if killed || out.status.code() == Some(137) {
        bail!("{cmd:?} dépasse {timeout:?} : tué");
    }
    let text = std::fs::read(&log).context("trace")?;
    let text = String::from_utf8(text).context("trace")?;
    let trace = parse(&text, &cwd)?;
    // Un programme ouvre au moins ses bibliothèques.
    ensure!(
        !trace.opened.is_empty(),
        "rien de tracé (kernel.yama.ptrace_scope : BUILD.md §4) : {output}"
    );
    Ok(Traced {
        trace,
        status: out.status,
        output,
    })
}

/// Images et trames décodées, d'après le bilan de `FFmpeg` (« 300 frames encoded »).
fn decoded(log: &str) -> u64 {
    log.lines()
        .filter(|l| l.contains("Output stream #"))
        .filter_map(|l| l.split_once(" frames encoded"))
        .filter_map(|(before, _)| before.rsplit(' ').next()?.parse::<u64>().ok())
        .sum()
}

/// Lit la sortie de `strace -f -y -o` ; `cwd` : dossier du programme.
fn parse(text: &str, cwd: &Path) -> anyhow::Result<Trace> {
    let mut out = Trace::default();
    // Appel interrompu par celui d'un autre fil : sa fin vient plus loin, sur une ligne « resumed ».
    let mut pending: HashMap<&str, &str> = HashMap::new();
    for line in text.lines() {
        let Some((pid, call)) = line.split_once(' ') else {
            continue;
        };
        let call = call.trim_start();
        let whole;
        let call = if let Some(start) = call.strip_suffix("<unfinished ...>") {
            pending.insert(pid, start);
            continue;
        } else if let Some(rest) = call.strip_prefix("<... ") {
            let start = pending.remove(pid).unwrap_or_default();
            let end = rest.split_once(" resumed>").map_or("", |r| r.1);
            whole = format!("{start}{end}");
            whole.as_str()
        } else {
            call
        };
        entry(call, cwd, &mut out).with_context(|| format!("ligne de trace : {line}"))?;
    }
    // Programme fini pendant un appel : ce qu'il demandait compte.
    for start in pending.values() {
        entry(start, cwd, &mut out).with_context(|| format!("ligne de trace : {start}"))?;
    }
    Ok(out)
}

/// Un appel entier, ou sans son résultat.
fn entry(call: &str, cwd: &Path, out: &mut Trace) -> anyhow::Result<()> {
    let Some((name, args)) = call.split_once('(') else {
        return Ok(());
    };
    if name == "connect" {
        out.connected.extend(address(args)?);
        return Ok(());
    }
    if !matches!(name, "open" | "openat" | "openat2") {
        return Ok(());
    }
    let (before, rest) = args.split_once('"').context("chemin")?;
    let (path, rest) = string(rest)?;
    // « AT_FDCWD</dossier>, » ou « 5</dossier>, » : le chemin en part.
    let from = match before.split_once('<') {
        Some((_, dir)) => unescape(dir.rsplit_once('>').context("dossier")?.0)?,
        None => cwd.to_owned(),
    };
    out.tried.push(clean(&from.join(path)));
    // « = 3</chemin> » : seule la réussite rend un descripteur.
    let result = rest.rsplit_once(" = ").map(|r| r.1);
    if let Some((_, real)) = result.and_then(|r| r.split_once('<')) {
        let real = real.rsplit_once('>').context("résultat")?.0;
        out.opened.push(clean(&unescape(real)?));
    }
    Ok(())
}

/// Adresse d'un `connect`, si elle est du réseau IP.
fn address(args: &str) -> anyhow::Result<Option<SocketAddr>> {
    let field = |start: &str| {
        let rest = args.split_once(start)?.1;
        rest.split([')', '"', ',']).next()
    };
    let (ip, port) = if args.contains("sa_family=AF_INET,") {
        (field("inet_addr(\""), field("sin_port=htons("))
    } else if args.contains("sa_family=AF_INET6,") {
        (field("inet_pton(AF_INET6, \""), field("sin6_port=htons("))
    } else {
        return Ok(None);
    };
    let ip: IpAddr = ip.context("adresse")?.parse()?;
    Ok(Some(SocketAddr::new(ip, port.context("port")?.parse()?)))
}

/// Chaîne de `strace` dont le guillemet ouvrant est déjà lu : sa valeur, et ce qui suit.
fn string(text: &str) -> anyhow::Result<(PathBuf, &str)> {
    let mut escaped = false;
    let end = text.find(|c| {
        let end = c == '"' && !escaped;
        escaped = c == '\\' && !escaped;
        end
    });
    let (inner, rest) = text.split_at(end.context("guillemet")?);
    Ok((unescape(inner)?, &rest[1..]))
}

/// Échappements de `strace` : ceux du C, et trois chiffres octaux au plus.
fn unescape(text: &str) -> anyhow::Result<PathBuf> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes().peekable();
    while let Some(b) = bytes.next() {
        if b != b'\\' {
            out.push(b);
            continue;
        }
        out.push(match bytes.next().context("échappement")? {
            b'n' => b'\n',
            b't' => b'\t',
            b'r' => b'\r',
            b'v' => 0x0B,
            b'f' => 0x0C,
            b'x' => bail!("échappement hexadécimal"),
            first @ b'0'..=b'7' => {
                let mut value = u32::from(first - b'0');
                for _ in 0..2 {
                    let Some(d) = bytes.next_if(|b| (b'0'..=b'7').contains(b)) else {
                        break;
                    };
                    value = value * 8 + u32::from(d - b'0');
                }
                u8::try_from(value).context("échappement octal")?
            }
            other => other,
        });
    }
    Ok(OsString::from_vec(out).into())
}

/// Chemin absolu sans « . » ni « .. », sans toucher au disque.
fn clean(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: Duration = Duration::from_secs(60);

    #[test]
    fn strace_lines_are_read() {
        let text = concat!(
            "7 openat(AT_FDCWD</w>, \"a/../../x\\303\\251 \\\"q\\\".ts\", O_RDONLY) = 3</x\\303\\251 \\\"q\\\".ts>\n",
            "7 openat(5</d>, \"seg.ts\", O_RDONLY <unfinished ...>\n",
            "8 open(\"/abs\", O_RDONLY) = -1 ENOENT (Aucun fichier ou dossier de ce nom)\n",
            "8 connect(3<socket:[1]>, {sa_family=AF_UNIX, sun_path=\"/run/x\"}, 110) = 0\n",
            "7 <... openat resumed>) = 6</ailleurs/seg.ts>\n",
            "7 connect(3<socket:[1]>, {sa_family=AF_INET, sin_port=htons(80), sin_addr=inet_addr(\"127.0.0.1\")}, 16) = -1 EINPROGRESS (x)\n",
            "7 connect(3, {sa_family=AF_INET6, sin6_port=htons(443), sin6_flowinfo=htonl(0), inet_pton(AF_INET6, \"::1\", &sin6_addr), sin6_scope_id=0}, 28) = 0\n",
            "7 --- SIGCHLD {si_signo=SIGCHLD} ---\n",
            "7 openat(AT_FDCWD</w>, \"dernier\", O_RDONLY <unfinished ...>\n",
            "7 +++ exited with 0 +++\n",
        );
        let t = parse(text, Path::new("/ici")).unwrap();
        let paths = |p: &[&str]| p.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(
            t.tried,
            paths(&["/xé \"q\".ts", "/abs", "/d/seg.ts", "/w/dernier"])
        );
        assert_eq!(t.opened, paths(&["/xé \"q\".ts", "/ailleurs/seg.ts"]));
        let at = ["127.0.0.1:80", "[::1]:443"].map(|a| a.parse().unwrap());
        assert_eq!(t.connected, at);
        assert_eq!(t.outside(Path::new("/"), Path::new("/d")).len(), 5, "{t:?}");
        assert!(parse("7 openat(AT_FDCWD, \"coupé", Path::new("/")).is_err());
    }

    /// Un vrai programme : ce qu'il ouvre par un lien, ce qu'il ne trouve pas, et le délai.
    #[test]
    fn a_real_program_is_followed() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().canonicalize().unwrap();
        std::fs::write(dir.join("vrai é"), "x").unwrap();
        std::os::unix::fs::symlink(dir.join("vrai é"), dir.join("lien")).unwrap();
        let mut cat = Command::new("cat");
        cat.args([dir.join("lien"), dir.join("absent")]);
        let t = traced(&cat, LIMIT).unwrap();
        assert!(!t.status.success() && t.output.starts_with('x'), "{t:?}");
        assert!(t.trace.opened.contains(&dir.join("vrai é")), "{t:?}");
        assert!(!t.trace.opened.contains(&dir.join("lien")));
        for name in ["lien", "absent"] {
            assert!(t.trace.tried.contains(&dir.join(name)), "{t:?}");
        }
        let mut sleep = Command::new("sleep");
        sleep.arg("60");
        let e = traced(&sleep, Duration::from_millis(300)).unwrap_err();
        assert!(e.to_string().contains("dépasse"), "{e:#}");
    }

    #[test]
    fn ffmpeg_frames_are_counted() {
        let file = crate::corpus_file("hls_ts_ref");
        let t = ffmpeg_trace(&file, LIMIT).unwrap();
        // Deux variantes de 300 images, et leur son.
        assert!(t.frames > 600, "{}", t.frames);
        assert_eq!(t.connected, []);
        let absent = ffmpeg_trace(Path::new("/absent/x.m3u8"), LIMIT).unwrap();
        assert_eq!(absent.frames, 0);
        assert!(absent.tried.contains(&"/absent/x.m3u8".into()));
    }
}
