//! Mesures de la copie locale (M8g, Tâche 12) : plan, copie, ouverture et table d'une copie de
//! `segments` segments (200 000 par défaut, la borne de l'application), servis par un serveur local.
//!
//! ```text
//! cargo run --release -p ma-open --example copy_bench -- <dossier vide> [segments]
//! ```
//!
//! Une ligne « nom, millisecondes » par mesure ; fichiers de 188 octets : le débit n'est pas
//! mesuré, seul le coût par segment l'est. `*_open` : la copie reconnue (table lue) et son manifeste analysé,
//! sans ouvrir de vidéo ; `*_exists` : chaque segment cherché une fois par le résolveur de la copie.

use std::fmt::Write as _;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::copy::names::{CopyDate, CopyName, Names};
use ma_open::ott::copy::open::{CopyResolver, Found, find};
use ma_open::ott::copy::table::{self, Read, TABLE};
use ma_open::ott::copy::{
    CopyChoice, CopyPlan, CopyTarget, DashCopyChoice, plan_dash, plan_hls, run_copy,
};
use ma_open::ott::{NET_CONNECTIONS, NetResolver, open_dash_manifest, open_manifest};
use ma_open::{FsResolver, Location, Resolver};
use ma_testkit::http::TestServer;
use url::Url;

fn timed<T>(name: &str, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = f();
    println!("{name}, {:.1}", start.elapsed().as_secs_f64() * 1000.0);
    out
}

/// Contenu servi : une playlist, un MPD à `SegmentTemplate` et un à `SegmentList`, mêmes segments.
fn content(root: &Path, n: u32) {
    let mut packet = [0xffu8; 188];
    packet[..4].copy_from_slice(&[0x47, 0x1f, 0xff, 0x10]);
    std::fs::create_dir_all(root.join("v")).unwrap();
    let mut hls = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n");
    let mut list = String::new();
    for k in 1..=n {
        std::fs::write(root.join(format!("v/s{k}.ts")), packet).unwrap();
        writeln!(hls, "#EXTINF:2.0,\nv/s{k}.ts").unwrap();
        writeln!(list, "<SegmentURL media=\"v/s{k}.ts\"/>").unwrap();
    }
    hls.push_str("#EXT-X-ENDLIST\n");
    std::fs::write(root.join("media.m3u8"), hls).unwrap();
    let mpd = |inner: &str| {
        format!(
            "<?xml version=\"1.0\"?>\n<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\" \
             mediaPresentationDuration=\"PT{}S\" minBufferTime=\"PT2S\" \
             profiles=\"urn:mpeg:dash:profile:mp2t-main:2011\"><Period><AdaptationSet \
             mimeType=\"video/mp2t\" contentType=\"video\"><Representation id=\"v\" bandwidth=\"752\" \
             codecs=\"avc1.42c015\">{inner}</Representation></AdaptationSet></Period></MPD>\n",
            2 * n
        )
    };
    let number = "<SegmentTemplate media=\"v/s$Number$.ts\" startNumber=\"1\" duration=\"2\"/>";
    std::fs::write(root.join("number.mpd"), mpd(number)).unwrap();
    let list = format!("<SegmentList duration=\"2\">\n{list}</SegmentList>");
    std::fs::write(root.join("list.mpd"), mpd(&list)).unwrap();
}

fn client() -> HttpClient {
    HttpClient::new(HttpConfig::default()).unwrap()
}

/// Copie `plan`, puis l'ouvre, cherche ses segments `urls`, et relit et réécrit sa table.
fn copy_and_open(name: &str, plan: &CopyPlan, dest: &Path, urls: &[Url], dash: bool) {
    std::fs::create_dir(dest).unwrap();
    let no = AtomicBool::new(false);
    let new = CopyTarget::New(CopyName::new(
        &plan.origin,
        &CopyDate::parse("2026-12-30").unwrap(),
    ));
    let out = timed(&format!("{name}_copy"), || {
        run_copy(
            &client(),
            plan,
            dest,
            &new,
            NET_CONNECTIONS,
            &u64::MAX,
            &no,
            &|_| {},
        )
        .unwrap()
    });
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    for run in 1..=3 {
        let r = timed(&format!("{name}_open_{run}"), || {
            let Found::Copy(copy) = find(&out.manifest).unwrap() else {
                panic!("copie attendue");
            };
            let net = NetResolver::remote(
                Arc::new(client()),
                Arc::new(AtomicBool::new(false)),
                Arc::new(FsResolver),
            );
            let r: Arc<dyn Resolver> = Arc::new(CopyResolver::new(copy, net));
            let loc = Location::File(out.manifest.clone());
            if dash {
                open_dash_manifest(&loc, &r, &no).unwrap();
            } else {
                open_manifest(&loc, &r, &no).unwrap();
            }
            r
        });
        if run > 1 {
            continue;
        }
        timed(&format!("{name}_exists"), || {
            for u in urls {
                assert!(r.exists(&Location::Url(u.clone())).unwrap(), "{u}");
            }
        });
    }
    let path = out.manifest.parent().unwrap().join(TABLE);
    println!(
        "{name}_table_octets, {}",
        std::fs::metadata(&path).unwrap().len()
    );
    for run in 1..=3 {
        let t = timed(&format!("{name}_table_read_{run}"), || {
            let f = std::fs::File::open(&path).unwrap();
            match table::read(BufReader::new(f)) {
                Read::Good(t) => t,
                _ => panic!("table"),
            }
        });
        timed(&format!("{name}_table_write_{run}"), || {
            let f = std::fs::File::create(dest.join("essai.txt")).unwrap();
            table::write(&t, std::io::BufWriter::new(f)).unwrap();
        });
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let work = PathBuf::from(args.next().expect("dossier vide attendu"));
    let n: u32 = args.next().map_or(200_000, |v| {
        v.to_str()
            .and_then(|v| v.parse().ok())
            .expect("nombre de segments")
    });
    let root = work.join("serveur");
    content(&root, n);
    let server = TestServer::start(root);
    let urls: Vec<Url> = (1..=n).map(|k| server.url(&format!("v/s{k}.ts"))).collect();
    let no = AtomicBool::new(false);
    let dash = |file: &str| {
        let choice = DashCopyChoice::default();
        plan_dash(&client(), &server.url(file), &choice, Names::new(), &no).unwrap()
    };
    for run in 1..=3 {
        timed(&format!("dash_number_plan_{run}"), || dash("number.mpd"));
        timed(&format!("dash_list_plan_{run}"), || dash("list.mpd"));
    }
    let hls = || {
        let (url, all) = (server.url("media.m3u8"), CopyChoice::default());
        plan_hls(&client(), &url, &all, Names::new(), false, &no).unwrap()
    };
    timed("hls_plan_1", hls);
    timed("hls_plan_2", hls);
    let plan = timed("hls_plan_3", hls);
    copy_and_open("hls", &plan, &work.join("hls"), &urls, false);
    let plan = dash("number.mpd");
    copy_and_open("dash", &plan, &work.join("dash"), &urls, true);
}
