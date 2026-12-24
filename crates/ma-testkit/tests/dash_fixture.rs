//! Fixture DASH (`ma_testkit::dash`) et lecture des champs DASH du manifeste du corpus (M8d,
//! Tâche 2). Les deux premiers tests lisent `dash_template_number` du corpus généré.

use std::io::{Read as _, Write as _};
use std::net::TcpStream;

use ma_testkit::bmff::find_boxes;
use ma_testkit::dash::{DashFixture, DashSpec, MpdEdit};
use ma_testkit::http::TestServer;

/// Statut HTTP d'un `GET` de `path` sur `server`.
fn status(server: &TestServer, path: &str) -> u16 {
    let mut s = TcpStream::connect(("127.0.0.1", server.port())).unwrap();
    s.set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .unwrap();
    write!(
        s,
        "GET /{path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    let head = String::from_utf8_lossy(&out[..out.len().min(32)]).into_owned();
    head.split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or_else(|| panic!("réponse illisible : {head}"))
}

/// `baseMediaDecodeTime` du 1er `tfdt` du fichier.
fn tfdt(b: &[u8]) -> u64 {
    let (o, _) = find_boxes(b, &[*b"moof", *b"traf", *b"tfdt"])[0];
    let body = o + 8;
    if b[body] == 1 {
        u64::from_be_bytes(b[body + 4..body + 12].try_into().unwrap())
    } else {
        u64::from(u32::from_be_bytes(
            b[body + 4..body + 8].try_into().unwrap(),
        ))
    }
}

#[test]
fn fixture_removes_and_shifts() {
    let mut spec = DashSpec::new("dash_template_number");
    spec.removed.push(("0".into(), 3));
    spec.tfdt_shift.push((("0".into(), 2), 2560));
    spec.inflate.push((("1".into(), 4), 100));
    let fx = DashFixture::build(&spec);
    let plain = DashFixture::build(&DashSpec::new("dash_template_number"));

    let server = TestServer::start(fx.dir.path().to_path_buf());
    assert_eq!(status(&server, &fx.segment("0", 3)), 404);
    assert_eq!(status(&server, &fx.segment("0", 4)), 200);
    assert_eq!(status(&server, "manifest.mpd"), 200);
    assert!(fx.url(&server).as_str().ends_with("/manifest.mpd"));

    let read = |f: &DashFixture, r: &str, n: u64| std::fs::read(f.path(r, n)).unwrap();
    assert_eq!(tfdt(&read(&fx, "0", 2)), tfdt(&read(&plain, "0", 2)) + 2560);
    assert_eq!(read(&fx, "0", 4), read(&plain, "0", 4));
    let (a, b) = (read(&fx, "1", 4), read(&plain, "1", 4));
    assert_eq!(a.len(), b.len() + 100);
    assert_eq!(&a[..b.len()], &b[..]);
    assert_eq!(&a[b.len() + 4..b.len() + 8], b"free");
}

#[test]
fn fixture_edits_text_only() {
    let plain = DashFixture::build(&DashSpec::new("dash_template_number"));
    let original = std::fs::read_to_string(&plain.mpd).unwrap();
    let mut spec = DashSpec::new("dash_template_number");
    spec.edits.push(MpdEdit::Replace {
        from: "<MPD ".into(),
        to: "<MPD data-essai=\"1\" ".into(),
    });
    spec.edits.push(MpdEdit::InsertAfter {
        anchor: "</Period>".into(),
        xml: "<!-- après -->".into(),
    });
    let fx = DashFixture::build(&spec);
    let edited = std::fs::read_to_string(&fx.mpd).unwrap();
    let want = original
        .replacen("<MPD ", "<MPD data-essai=\"1\" ", 1)
        .replacen("</Period>", "</Period><!-- après -->", 1);
    assert_eq!(edited, want);
    // Segments intacts.
    assert_eq!(
        std::fs::read(fx.path("2", 1)).unwrap(),
        std::fs::read(plain.path("2", 1)).unwrap()
    );
}

#[test]
fn corpus_reader_knows_dash() {
    let text = r#"
[[file]]
name = "essai"
file = "essai/manifest.mpd"
codec = "h264"
profile = "High"
size = "640x360"
fps = 25
frames = 300
gop = 50
bframes = 2
code_bits = 16
code_modulo = 65536
features = ["dash"]
big = false

[file.dash]
mpd = "manifest.mpd"
addressing = "template_number"
periods = 1

[[file.representation]]
id = "0"
kind = "video"
size = "640x360"
bitrate = 1000000
segments = 6

[[file.representation]]
id = "2"
kind = "audio"
bitrate = 64000
segments = 6

[[file.dash_expect]]
id = "dash-segment-missing"
count = 2
path = "MPD/Period[0]"
"#;
    let e = &ma_testkit::parse_manifest(text).unwrap()[0];
    let d = e.dash().unwrap();
    assert_eq!(
        (d.mpd.as_str(), d.addressing.as_str(), d.periods, d.dynamic),
        ("manifest.mpd", "template_number", 1, false)
    );
    let reps = e.representations();
    assert_eq!(reps.len(), 2);
    assert_eq!(
        (
            reps[1].id.as_str(),
            reps[1].kind.as_str(),
            reps[1].size.as_str()
        ),
        ("2", "audio", "")
    );
    assert_eq!((reps[0].bitrate, reps[0].segments), (1_000_000, 6));
    let x = &e.dash_expects()[0];
    assert_eq!(
        (x.id.as_str(), x.count, x.path.as_deref()),
        ("dash-segment-missing", 2, Some("MPD/Period[0]"))
    );
    // Les entrées DASH du vrai manifeste se lisent aussi.
    let dash: Vec<_> = ma_testkit::all()
        .iter()
        .filter(|e| e.dash().is_some())
        .collect();
    assert!(dash.iter().all(|e| !e.representations().is_empty()));
}
