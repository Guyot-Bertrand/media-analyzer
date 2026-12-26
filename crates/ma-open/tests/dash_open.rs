//! Ouverture d'un MPD DASH dans le modèle OTT (`ma_open::ott::open_dash_manifest`,
//! `DashReader`) : fichier local et URL du serveur de test (`ma_testkit::http`), sur les entrées
//! DASH du corpus (`ma_testkit::dash`). Aucune requête ne sort de la machine.

// Durées de test bornées par construction ; arguments par valeur pour la lisibilité des appels.
#![allow(
    clippy::case_sensitive_file_extension_comparisons,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::needless_pass_by_value,
    clippy::assert_is_empty
)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use ma_core::{Family, Message, Param};
use ma_io::{IoError, NetErrorKind, Source};
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::{
    Container, DASH_READER, NetResolver, OttFormat, OttManifest, REFUSED_SCHEME, VariantRef,
    open_dash_manifest, open_dash_manifest_bytes, open_manifest, sniff_mpd,
};
use ma_open::{FormatKind, FsResolver, Location, OpenError, Registry, Resolver};
use ma_store::{StoreOptions, Workspace};
use ma_testkit::dash::{DashFixture, DashSpec, MpdEdit};
use ma_testkit::http::{Fault, TestServer};
use ma_trace::covers;

/// Résolveur de fichiers espion : compte chaque appel et n'ouvre rien.
#[derive(Default)]
struct Spy(AtomicUsize);

impl Resolver for Spy {
    fn open(&self, _: &Location) -> Result<Source, IoError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(IoError::InvalidData("spy"))
    }
}

fn client() -> Arc<HttpClient> {
    Arc::new(HttpClient::new(HttpConfig::default()).unwrap())
}

fn remote_with(files: Arc<dyn Resolver>) -> Arc<dyn Resolver> {
    Arc::new(NetResolver::remote(
        client(),
        Arc::new(AtomicBool::new(false)),
        files,
    ))
}

fn remote() -> Arc<dyn Resolver> {
    remote_with(Arc::new(FsResolver))
}

fn local() -> Arc<dyn Resolver> {
    Arc::new(NetResolver::local(
        client(),
        Arc::new(AtomicBool::new(false)),
        Arc::new(FsResolver),
    ))
}

fn open(loc: Location, resolver: &Arc<dyn Resolver>) -> Arc<OttManifest> {
    open_dash_manifest(&loc, resolver, &AtomicBool::new(false)).unwrap()
}

fn spec(source: &str, edits: &[(&str, &str)]) -> DashSpec {
    let mut s = DashSpec::new(source);
    s.edits = edits
        .iter()
        .map(|(from, to)| MpdEdit::Replace {
            from: (*from).to_owned(),
            to: (*to).to_owned(),
        })
        .collect();
    s
}

fn text_param(m: &Message, name: &str) -> Option<String> {
    m.params
        .iter()
        .find(|(n, _)| *n == name)
        .and_then(|(_, v)| match v {
            Param::Text(t) => Some(t.clone()),
            _ => None,
        })
}

/// Messages d'un manifeste, réduits à ce qui ne dépend pas de l'emplacement.
fn message_keys(m: &OttManifest) -> Vec<(&'static str, Option<String>)> {
    m.finding_messages()
        .iter()
        .map(|x| (x.id, text_param(x, "path")))
        .collect()
}

/// Résumé d'une variante indépendant de l'emplacement.
type VariantKey = (Option<u64>, Option<String>, Option<(u32, u32)>, u32, u64);

fn variant_keys(m: &OttManifest) -> Vec<VariantKey> {
    m.variants
        .iter()
        .map(|v| {
            (
                v.bandwidth,
                v.codecs.clone(),
                v.resolution,
                v.segments,
                (v.duration * 1000.0).round() as u64,
            )
        })
        .collect()
}

fn requested_paths(server: &TestServer) -> Vec<String> {
    server.requests().into_iter().map(|(_, p, _)| p).collect()
}

fn get_count(server: &TestServer, path: &str) -> usize {
    server
        .requests()
        .iter()
        .filter(|(m, p, _)| m == "GET" && p == path)
        .count()
}

#[covers("DASH.OPEN.01")]
#[test]
fn local_and_url_same_tree() {
    let fx = DashFixture::build(&DashSpec::new("dash_template_number"));
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let by_file = open(Location::File(fx.mpd.clone()), &local());
    let by_url = open(Location::Url(fx.url(&server)), &remote());
    for m in [&by_file, &by_url] {
        assert_eq!(m.format, OttFormat::Dash);
        assert_eq!(m.variants.len(), 2);
        assert_eq!(m.renditions.len(), 1);
        assert!(!m.live);
        assert!(!m.encrypted);
        let dash = m.dash().expect("modèle DASH");
        assert_eq!(dash.variant_reps.len(), 2);
        assert_eq!(dash.rendition_reps.len(), 1);
        assert_eq!(dash.rep(dash.variant_reps[0]).id.as_deref(), Some("0"));
        assert_eq!(dash.rep(dash.rendition_reps[0]).id.as_deref(), Some("2"));
        assert_eq!(dash.container(dash.variant_reps[0]), Container::Mp4);
        assert_eq!(dash.variant_of(dash.variant_reps[1]), Some(1));
        assert_eq!(dash.variant_of(dash.rendition_reps[0]), None);
        assert!(m.text("master").is_some_and(|t| t.contains("<MPD")));
        assert_eq!(m.variants[0].segments, 6);
        assert!(
            m.variants[0].uri.ends_with("seg-0-1.m4s"),
            "{}",
            m.variants[0].uri
        );
        assert!(m.variants.iter().all(|v| v.error.is_none()));
    }
    assert!(by_url.variants[0].uri.starts_with("http://"));
    assert!(by_file.variants[0].uri.starts_with("file://"));
    assert_eq!(variant_keys(&by_file), variant_keys(&by_url));
    assert_eq!(variant_keys(&by_file)[0].4, 12_000);
    assert_eq!(message_keys(&by_file), message_keys(&by_url));
}

#[covers("DASH.OPEN.01")]
#[test]
fn recognized_by_content() {
    let dir = tempfile::tempdir().unwrap();
    let mpd = std::fs::read(ma_testkit::corpus_file("dash_template_number")).unwrap();
    std::fs::write(dir.path().join("x.txt"), &mpd).unwrap();
    std::fs::write(
        dir.path().join("other.xml"),
        "<?xml version=\"1.0\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\"><MPD/></svg>\n",
    )
    .unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    let registry = Registry::mvp();
    let resolver = remote();
    let (_, reader, kind) = registry
        .probe(Location::Url(server.url("x.txt")), Arc::clone(&resolver))
        .unwrap();
    assert_eq!(kind, FormatKind::Other(DASH_READER));
    assert_eq!(registry.names()[reader], DASH_READER);
    // Ouvert par le registre : manifeste seul, format DASH, lecteur `dash`.
    let ws = Arc::new(Workspace::temporary().unwrap());
    let media = registry
        .open(
            Location::Url(server.url("x.txt")),
            Arc::clone(&resolver),
            &ws,
            StoreOptions::default(),
        )
        .unwrap();
    assert_eq!(media.format(), FormatKind::Other(DASH_READER));
    let ott = media.ott().expect("partie OTT");
    assert_eq!(ott.manifest.format, OttFormat::Dash);
    assert_eq!(ott.variant, None);
    media.close();
    // XML d'une autre racine : refusé par la détection, et par la lecture du MPD.
    let other = Location::Url(server.url("other.xml"));
    assert!(matches!(
        registry.probe(other.clone(), Arc::clone(&resolver)),
        Err(OpenError::Unrecognized)
    ));
    let e = open_dash_manifest(&other, &resolver, &AtomicBool::new(false)).unwrap_err();
    assert_eq!(e.message_id(), "dash-not-mpd");
}

#[covers("DASH.OPEN.01")]
#[test]
fn no_segment_request_at_open() {
    let fx = DashFixture::build(&DashSpec::new("dash_template_number"));
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let m = open(Location::Url(fx.url(&server)), &remote());
    assert_eq!(m.variants.len(), 2);
    let paths = requested_paths(&server);
    assert!(!paths.is_empty());
    assert!(paths.iter().all(|p| p == "/manifest.mpd"), "{paths:?}");
    assert_eq!(get_count(&server, "/manifest.mpd"), 1);
}

#[covers("DASH.PARSE.05")]
#[test]
fn redirect_moves_base() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("v2")).unwrap();
    std::fs::copy(
        ma_testkit::corpus_file("dash_template_number"),
        dir.path().join("v2/m.mpd"),
    )
    .unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    server.fault("/m.mpd", Fault::Redirect("/v2/m.mpd".to_owned()));
    let m = open(Location::Url(server.url("m.mpd")), &remote());
    let v2 = server.url("v2/").to_string();
    assert!(m.variants[0].uri.starts_with(&v2), "{}", m.variants[0].uri);
    assert!(m.renditions[0].uri.as_deref().unwrap().starts_with(&v2));
    assert_eq!(m.dash().unwrap().location.path(), "/v2/m.mpd");
    // L'emplacement montré reste celui qui a été demandé.
    assert_eq!(m.location, Location::Url(server.url("m.mpd")));
}

/// Règle d'origine (Ruling 11) : un MPD lu en HTTP(S) ne désigne jamais un fichier local, ni par
/// une `BaseURL` absolue `file://`, ni par une `BaseURL` relative qui remonte, ni par une
/// redirection.
#[covers("DASH.PARSE.05")]
#[test]
fn remote_mpd_never_reads_local() {
    let anchor = r#"<Period id="0" start="PT0.0S">"#;
    for base in [
        "file:///etc/",
        "../../../../../../../../etc/",
        "x-other:/etc/",
    ] {
        let fx = DashFixture::build(&spec(
            "dash_template_number",
            &[(anchor, &format!("{anchor}<BaseURL>{base}</BaseURL>"))],
        ));
        let server = TestServer::start(fx.dir.path().to_path_buf());
        let spy = Arc::new(Spy::default());
        let resolver = remote_with(Arc::clone(&spy) as Arc<dyn Resolver>);
        let m = open(Location::Url(fx.url(&server)), &resolver);
        let dash = m.dash().unwrap();
        let web = base.starts_with("../");
        for &r in dash.variant_reps.iter().chain(&dash.rendition_reps) {
            // L'API ne rend que des URI confinées (sûre par construction) : segments et init.
            let segs = dash.segments(r).unwrap();
            let (init, _) = segs.init().unwrap();
            let mut all: Vec<_> = segs.iter().map(|s| s.uri).collect();
            all.push(init);
            all.push(dash.base_url(r));
            for confined in all {
                assert!(
                    matches!(confined.scheme(), "http" | "https" | REFUSED_SCHEME),
                    "{base} : {confined}"
                );
                assert_eq!(
                    confined.scheme() == REFUSED_SCHEME,
                    !web,
                    "{base} : {confined}"
                );
                if confined.scheme() == REFUSED_SCHEME {
                    assert!(matches!(
                        resolver.open(&Location::Url(confined.clone())),
                        Err(IoError::Net {
                            kind: NetErrorKind::Refused,
                            ..
                        })
                    ));
                }
            }
        }
        for v in &m.variants {
            assert!(!v.uri.starts_with("x-ma-refused"), "{}", v.uri);
            // Base refusée : la variante ne s'ouvre pas, ni d'office.
            let want = (!web).then_some(NetErrorKind::Refused);
            assert_eq!(v.error, want, "{base} : {}", v.uri);
        }
        assert_eq!(m.auto_variant(), None);
        assert_eq!(spy.0.load(Ordering::SeqCst), 0, "{base}");
    }
    // Redirection vers un fichier : refusée, rien de local n'est lu.
    let fx = DashFixture::build(&DashSpec::new("dash_template_number"));
    let server = TestServer::start(fx.dir.path().to_path_buf());
    server.fault(
        "/manifest.mpd",
        Fault::Redirect("file:///etc/passwd".to_owned()),
    );
    let spy = Arc::new(Spy::default());
    let resolver = remote_with(Arc::clone(&spy) as Arc<dyn Resolver>);
    let e = open_dash_manifest(
        &Location::Url(fx.url(&server)),
        &resolver,
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(matches!(e, OpenError::Io(IoError::Net { .. })), "{e:?}");
    assert_eq!(spy.0.load(Ordering::SeqCst), 0);
}

#[covers("DASH.LIVE.01")]
#[test]
fn dynamic_single_mpd_request() {
    let fx = DashFixture::build(&DashSpec::new("dash_dynamic"));
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let registry = Registry::mvp();
    let ws = Arc::new(Workspace::temporary().unwrap());
    let media = registry
        .open(
            Location::Url(fx.url(&server)),
            remote(),
            &ws,
            StoreOptions::default(),
        )
        .unwrap();
    let ott = media.ott().unwrap();
    assert!(ott.manifest.live);
    // Deux Period de trois Representations vidéo chacune.
    assert_eq!(ott.manifest.dash().unwrap().variant_reps.len(), 6);
    std::thread::sleep(std::time::Duration::from_millis(300));
    media.close();
    assert_eq!(get_count(&server, "/manifest.mpd"), 1);
    assert!(
        requested_paths(&server)
            .iter()
            .all(|p| p == "/manifest.mpd")
    );
}

#[covers("DASH.VAR.04")]
#[test]
fn auto_variant_rule() {
    let one = open(
        Location::File(ma_testkit::corpus_file("dash_multiperiod")),
        &local(),
    );
    assert_eq!(one.dash().unwrap().mpd.periods.len(), 2);
    assert_eq!(one.auto_variant(), Some(VariantRef::Variant(0)));
    assert!(one.is_video_variant(0));
    let two = open(
        Location::File(ma_testkit::corpus_file("dash_template_number")),
        &local(),
    );
    assert_eq!(two.auto_variant(), None);
    let three = open(
        Location::File(ma_testkit::corpus_file("dash_dynamic")),
        &local(),
    );
    // Trois Representations vidéo dans chacune de ses deux Period : six variantes.
    assert_eq!(three.variants.len(), 6);
    assert_eq!(three.auto_variant(), None);
}

#[test]
fn audio_only_mpd_opens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("audio.mpd");
    std::fs::write(
        &path,
        r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" profiles="urn:mpeg:dash:profile:isoff-live:2011" type="static" mediaPresentationDuration="PT4S" minBufferTime="PT2S">
<Period id="0">
<AdaptationSet id="1" contentType="audio" mimeType="audio/mp4" codecs="mp4a.40.2" lang="fr">
<SegmentTemplate timescale="1000" duration="2000" initialization="init-$RepresentationID$.m4s" media="seg-$RepresentationID$-$Number$.m4s"/>
<Representation id="2" bandwidth="64000" audioSamplingRate="48000"/>
</AdaptationSet>
</Period>
</MPD>
"#,
    )
    .unwrap();
    let m = open(Location::File(path), &local());
    assert_eq!(m.variants.len(), 0);
    assert_eq!(m.renditions.len(), 1);
    assert_eq!(m.renditions[0].language.as_deref(), Some("fr"));
    assert_eq!(m.renditions[0].kind, ma_open::ott::RenditionKind::Audio);
    assert_eq!(m.auto_variant(), None);
}

/// Tous les messages d'un MPD sont de famille `Dash`, génériques `ott-*` compris (R6) ; ceux
/// d'une playlist HLS restent `Hls`.
#[covers("DASH.CHECK.01")]
#[test]
fn dash_messages_family() {
    let fx = DashFixture::build(&spec(
        "dash_template_number",
        &[(r#" bandwidth="400000""#, "")],
    ));
    write_origin(&fx.mpd);
    let m = open(Location::File(fx.mpd.clone()), &local());
    let msgs = m.finding_messages();
    assert!(
        msgs.iter().any(|x| x.id == "dash-missing-attribute"),
        "{:?}",
        msgs.iter().map(|x| x.id).collect::<Vec<_>>()
    );
    assert!(msgs.iter().any(|x| x.id == "ott-local-copy"));
    for x in &msgs {
        assert_eq!(x.family, Family::Dash, "{}", x.id);
    }
    let missing = msgs
        .iter()
        .find(|x| x.id == "dash-missing-attribute")
        .unwrap();
    assert_eq!(
        text_param(missing, "path").as_deref(),
        Some("Period[0]/AdaptationSet[0]/Representation[1]@bandwidth")
    );
    // Situé dans le MPD, et dans la variante de la Representation.
    assert_eq!(text_param(missing, "playlist").as_deref(), Some("master"));
    assert!(
        missing
            .params
            .iter()
            .any(|(n, v)| *n == "variant" && *v == Param::UInt(1))
    );

    let dir = tempfile::tempdir().unwrap();
    let hls = dir.path().join("index.m3u8");
    std::fs::write(
        &hls,
        "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.5,\nseg0.ts\n#EXT-X-ENDLIST\n",
    )
    .unwrap();
    write_origin(&hls);
    let m = open_manifest(&Location::File(hls), &local(), &AtomicBool::new(false)).unwrap();
    let msgs = m.finding_messages();
    assert!(msgs.iter().any(|x| x.id == "ott-local-copy"));
    for x in &msgs {
        assert_eq!(x.family, Family::Hls, "{}", x.id);
    }
}

fn write_origin(manifest: &Path) {
    let mut p = manifest.as_os_str().to_owned();
    p.push(ma_open::ott::copy::ORIGIN_SUFFIX);
    std::fs::write(p, "http://example.invalid/m\nvod\n").unwrap();
}

#[test]
fn utf16_mpd_opens() {
    let utf8 = std::fs::read_to_string(ma_testkit::corpus_file("dash_template_number")).unwrap();
    let text = utf8.replace("encoding=\"utf-8\"", "encoding=\"UTF-16\"");
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = vec![0xFF, 0xFE];
    for u in text.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    std::fs::write(dir.path().join("m16.mpd"), &bytes).unwrap();
    std::fs::write(dir.path().join("m8.mpd"), utf8.as_bytes()).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    let registry = Registry::mvp();
    let (_, _, kind) = registry
        .probe(Location::Url(server.url("m16.mpd")), remote())
        .unwrap();
    assert_eq!(kind, FormatKind::Other(DASH_READER));
    let a = open(Location::Url(server.url("m16.mpd")), &remote());
    let b = open(Location::Url(server.url("m8.mpd")), &remote());
    assert_eq!(a.variants.len(), 2);
    assert_eq!(variant_keys(&a), variant_keys(&b));
    assert_eq!(message_keys(&a), message_keys(&b));
    assert_eq!(a.renditions.len(), b.renditions.len());
    assert!(a.text("master").unwrap().contains("<MPD"));
}

#[test]
fn mpd_bound_is_text_bound() {
    assert_eq!(ma_dash::MAX_MPD_BYTES, ma_net::MAX_TEXT_BYTES);
}

#[test]
fn container_from_mime_or_profile() {
    let ts = DashFixture::build(&spec(
        "dash_template_number",
        &[(
            r#"<Representation id="1" mimeType="video/mp4""#,
            r#"<Representation id="1" mimeType="video/mp2t""#,
        )],
    ));
    let m = open(Location::File(ts.mpd.clone()), &local());
    let d = m.dash().unwrap();
    assert_eq!(d.container(d.variant_reps[0]), Container::Mp4);
    assert_eq!(d.container(d.variant_reps[1]), Container::Mp2t);
    let profile = DashFixture::build(&spec(
        "dash_template_number",
        &[(
            "urn:mpeg:dash:profile:isoff-live:2011",
            "urn:mpeg:dash:profile:mp2t-simple:2011",
        )],
    ));
    let m = open(Location::File(profile.mpd.clone()), &local());
    let d = m.dash().unwrap();
    assert_eq!(d.container(d.variant_reps[0]), Container::Mp2t);
}

/// Constats d'adressage bornés (S21-1) : 1 200 Representations dont la liste de segments est
/// bornée lèvent au plus `MAX_FINDINGS_PER_MESSAGE` `dash-segment-count-capped`, puis un
/// `dash-findings-capped` ; les `BaseURL` d'un `AdaptationSet` partagé, une fois chacune.
#[covers("DASH.CHECK.01")]
#[test]
fn addressing_findings_bounded() {
    use std::fmt::Write as _;
    let reps = (0..1200).fold(String::new(), |mut acc, i| {
        let _ = write!(
            acc,
            r#"<Representation id="r{i}" bandwidth="1000" width="640" height="360"><SegmentTemplate media="$RepresentationID$-$Number$.m4s" timescale="1"><SegmentTimeline><S t="0" d="1" r="1000000000"/></SegmentTimeline></SegmentTemplate></Representation>"#
        );
        acc
    });
    let text = format!(
        r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" profiles="urn:mpeg:dash:profile:isoff-live:2011" type="static" mediaPresentationDuration="PT10S" minBufferTime="PT2S">
<Period id="0" duration="PT10S">
<AdaptationSet id="0" contentType="video" mimeType="video/mp4" codecs="avc1.64001e"><BaseURL>http://[bad/</BaseURL><BaseURL>two/</BaseURL>
{reps}
</AdaptationSet>
</Period>
</MPD>
"#
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("many.mpd");
    std::fs::write(&path, text).unwrap();
    let m = open(Location::File(path.clone()), &local());
    assert_eq!(m.variants.len(), 1200);
    let msgs = m.finding_messages();
    let count = |id: &str| msgs.iter().filter(|x| x.id == id).count();
    assert_eq!(
        count("dash-segment-count-capped"),
        ma_dash::MAX_FINDINGS_PER_MESSAGE
    );
    let capped: Vec<_> = msgs
        .iter()
        .filter(|x| x.id == "dash-findings-capped")
        .filter(|x| text_param(x, "message").as_deref() == Some("dash-segment-count-capped"))
        .collect();
    assert_eq!(capped.len(), 1);
    assert!(
        capped[0]
            .params
            .iter()
            .any(|(n, v)| *n == "omitted" && *v == Param::UInt(200))
    );
    assert_eq!(count("dash-baseurl-alternate"), 1);
    let bad_base = msgs
        .iter()
        .filter(|x| {
            x.id == "dash-malformed-attribute"
                && text_param(x, "attribute").as_deref() == Some("BaseURL")
        })
        .count();
    assert_eq!(bad_base, 1);
    // Annulation vue avant toute lecture.
    let e =
        open_dash_manifest(&Location::File(path), &local(), &AtomicBool::new(true)).unwrap_err();
    assert!(matches!(e, OpenError::Abandoned), "{e:?}");
}

/// MPD déclaré ISO-8859-1 : ouvert, texte décodé une fois pour la vue Manifeste.
#[test]
fn latin1_mpd_opens() {
    let utf8 = std::fs::read_to_string(ma_testkit::corpus_file("dash_template_number"))
        .unwrap()
        .replace("encoding=\"utf-8\"", "encoding=\"ISO-8859-1\"")
        .replace(
            "<ProgramInformation>",
            "<ProgramInformation><Title>Été</Title>",
        );
    let bytes: Vec<u8> = utf8
        .chars()
        .map(|c| u8::try_from(u32::from(c)).unwrap())
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("latin1.mpd");
    std::fs::write(&path, bytes).unwrap();
    let m = open(Location::File(path), &local());
    assert_eq!(m.variants.len(), 2);
    assert!(m.text("master").unwrap().contains("<Title>Été</Title>"));
}

/// S22-1 : une URL déjà de schéma `x-ma-refused`, dont le chemin commence par `//`, ne fait
/// jamais paniquer la règle d'origine, en HLS (`cited`) comme en DASH ; elle reste refusée.
#[covers("DASH.PARSE.05")]
#[test]
fn refused_scheme_url_never_panics() {
    let evil = "x-ma-refused://h//[bad/";
    // HLS : segment cité par une playlist lue en HTTP.
    let base = url::Url::parse("http://h/a/index.m3u8").unwrap();
    let text =
        format!("#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\n{evil}s.ts\n#EXT-X-ENDLIST\n");
    let (ma_hls::Playlist::Media(media), _) = ma_hls::parse(&text, &base).unwrap() else {
        panic!("playlist média attendue");
    };
    let u = ma_open::ott::cited(&media.segments[0].uri).unwrap();
    assert_eq!(u.scheme(), REFUSED_SCHEME);
    // DASH : `BaseURL` d'un MPD lu en HTTP.
    let anchor = r#"<Period id="0" start="PT0.0S">"#;
    let fx = DashFixture::build(&spec(
        "dash_template_number",
        &[(anchor, &format!("{anchor}<BaseURL>{evil}</BaseURL>"))],
    ));
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let m = open(Location::Url(fx.url(&server)), &remote());
    let dash = m.dash().unwrap();
    for &r in &dash.variant_reps {
        assert_eq!(dash.base_url(r).scheme(), REFUSED_SCHEME);
        let segs = dash.segments(r).unwrap();
        assert_eq!(segs.get(0).unwrap().uri.scheme(), REFUSED_SCHEME);
    }
    assert!(
        m.variants
            .iter()
            .all(|v| v.error == Some(NetErrorKind::Refused))
    );
}

/// L'état `Refused` d'une variante vient de ses vraies URI (1er segment et init), pas de la
/// base seule (re-revue T6, Minor 1).
#[covers("DASH.PARSE.05")]
#[test]
fn refused_state_from_real_uris() {
    let anchor = r#"<Period id="0" start="PT0.0S">"#;
    let tpl = r#"initialization="init-$RepresentationID$.m4s" media="seg-$RepresentationID$-$Number$.m4s""#;
    // Base refusée, mais modèles absolus en HTTP : lisible.
    let fx = DashFixture::build(&spec(
        "dash_template_number",
        &[
            (anchor, &format!("{anchor}<BaseURL>file:///x/</BaseURL>")),
            (
                tpl,
                r#"initialization="http://cdn.invalid/i-$RepresentationID$.m4s" media="http://cdn.invalid/s-$RepresentationID$-$Number$.m4s""#,
            ),
        ],
    ));
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let m = open(Location::Url(fx.url(&server)), &remote());
    assert_eq!(m.variants[0].error, None, "{}", m.variants[0].uri);
    // Base HTTP, mais média absolu en `file:` : refusée.
    let fx = DashFixture::build(&spec(
        "dash_template_number",
        &[(
            tpl,
            r#"initialization="init-$RepresentationID$.m4s" media="file:///etc/s-$RepresentationID$-$Number$.m4s""#,
        )],
    ));
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let m = open(Location::Url(fx.url(&server)), &remote());
    assert_eq!(m.variants[0].error, Some(NetErrorKind::Refused));
    assert_eq!(m.auto_variant(), None);
    // Base HTTP, init absolue en `file:` seulement : refusée aussi.
    let fx = DashFixture::build(&spec(
        "dash_template_number",
        &[(
            tpl,
            r#"initialization="file:///etc/i-$RepresentationID$.m4s" media="seg-$RepresentationID$-$Number$.m4s""#,
        )],
    ));
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let m = open(Location::Url(fx.url(&server)), &remote());
    assert_eq!(m.variants[0].error, Some(NetErrorKind::Refused));
}

/// MPD d'une Period de 4 s, un `AdaptationSet` vidéo de contenu `set_body`, Representations
/// `reps`.
fn one_set_mpd(set_body: &str, reps: &str) -> String {
    format!(
        r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" profiles="urn:mpeg:dash:profile:isoff-live:2011" type="static" mediaPresentationDuration="PT4S" minBufferTime="PT2S">
<Period id="0" duration="PT4S">
<AdaptationSet id="0" contentType="video" mimeType="video/mp4" codecs="avc1.64001e">{set_body}
{reps}
</AdaptationSet>
</Period>
</MPD>
"#
    )
}

fn open_text(text: &str) -> Arc<OttManifest> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("m.mpd");
    std::fs::write(&path, text).unwrap();
    open(Location::File(path), &local())
}

/// `SegmentURL@media` dont la jonction échoue (Ruling 17) : un constat
/// `dash-malformed-attribute` (`media`, `syntax`), et la variante reste ouvrable par ses autres
/// segments. Seul segment de la liste : la variante est en erreur `Protocol`, rien ne s'ouvre
/// d'office.
#[covers("DASH.PARSE.05")]
#[test]
fn unjoinable_segment_url_has_finding() {
    let open = |urls: &str| {
        open_text(&one_set_mpd(
            &format!(r#"<SegmentList duration="2" timescale="1">{urls}</SegmentList>"#),
            r#"<Representation id="v" bandwidth="1000" width="640" height="360"/>"#,
        ))
    };
    let bad = r#"<SegmentURL media="http://[bad/"/>"#;
    let good = r#"<SegmentURL media="s0.m4s"/>"#;
    let both = open(&format!("{good}{bad}"));
    assert_eq!(both.variants[0].error, None);
    assert_eq!(both.variants[0].segments, 2);
    let alone = open(bad);
    assert_eq!(alone.variants[0].error, Some(NetErrorKind::Protocol));
    assert_eq!(alone.auto_variant(), None);
    for m in [both, alone] {
        let msgs = m.finding_messages();
        assert_eq!(
            msgs.iter()
                .filter(|x| x.id == "dash-malformed-attribute"
                    && text_param(x, "attribute").as_deref() == Some("media")
                    && text_param(x, "reason").as_deref() == Some("syntax"))
                .count(),
            1,
            "{:?}",
            message_keys(&m)
        );
    }
}

/// Constats de `SegmentURL` fautives d'une liste : bornés, les suivants comptés
/// (`dash-findings-capped`).
#[covers("DASH.CHECK.01")]
#[test]
fn faulty_segment_urls_capped_in_report() {
    let n = ma_dash::MAX_FINDINGS_PER_MESSAGE + 7;
    let urls = r#"<SegmentURL media="http://[bad/"/>"#.repeat(n);
    let m = open_text(&one_set_mpd(
        &format!(r#"<SegmentList duration="2" timescale="1">{urls}</SegmentList>"#),
        r#"<Representation id="v" bandwidth="1000" width="640" height="360"/>"#,
    ));
    let msgs = m.finding_messages();
    let of = |id: &str| msgs.iter().filter(|x| x.id == id).collect::<Vec<_>>();
    assert_eq!(
        of("dash-malformed-attribute").len(),
        ma_dash::MAX_FINDINGS_PER_MESSAGE
    );
    let capped = of("dash-findings-capped");
    assert_eq!(capped.len(), 1);
    let omitted = capped[0].params.iter().find(|(k, _)| *k == "omitted");
    assert_eq!(omitted.map(|(_, v)| v), Some(&Param::UInt(7)));
}

/// URI montrées des variantes bornées en tout (S24) : sous une base de près de 16 Kio, au-delà
/// de `MAX_SHOWN_URI_BYTES`, l'URI montrée est tronquée, et un constat d'information unique
/// (racine) compte les URI tronquées.
#[covers("DASH.CHECK.01")]
#[test]
fn shown_uris_bounded_in_total() {
    use ma_open::ott::{MAX_SHOWN_URI_BYTES, SHOWN_URI_TRUNCATED_BYTES};
    use std::fmt::Write as _;
    let n = 400usize;
    let reps = (0..n).fold(String::new(), |mut acc, i| {
        let _ = write!(
            acc,
            r#"<Representation id="r{i:03}" bandwidth="{}" width="640" height="360"/>"#,
            1000 + i
        );
        acc
    });
    let base = format!("http://h/{}/", "a".repeat(16_000));
    let m = open_text(&one_set_mpd(
        &format!(
            r#"<BaseURL>{base}</BaseURL><SegmentTemplate media="$RepresentationID$-$Number$.m4s" duration="2" timescale="1"/>"#
        ),
        &reps,
    ));
    assert_eq!(m.variants.len(), n);
    let full = m.variants[0].uri.len();
    assert!(full > 16_000);
    let kept = MAX_SHOWN_URI_BYTES / full;
    let truncated = n - kept;
    assert_eq!(
        m.variants.iter().filter(|v| v.uri.len() == full).count(),
        kept
    );
    assert!(m.variants[kept..].iter().all(|v| v.uri.len()
        <= SHOWN_URI_TRUNCATED_BYTES + '…'.len_utf8()
        && v.uri.starts_with("http://h/")));
    let msgs = m.finding_messages();
    let capped: Vec<_> = msgs
        .iter()
        .filter(|x| x.id == "dash-shown-uris-truncated")
        .collect();
    assert_eq!(capped.len(), 1, "{:?}", message_keys(&m));
    let uint = |name: &str| {
        capped[0]
            .params
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(uint("truncated"), Some(Param::UInt(truncated as u64)));
    assert_eq!(uint("limit"), Some(Param::UInt(MAX_SHOWN_URI_BYTES as u64)));
}

/// MPD reconnu et lu en une seule requête, après redirection comprise ; une autre ressource est
/// abandonnée sur sa tête.
#[covers("DASH.OPEN.01", "DASH.LIVE.01")]
#[test]
fn mpd_sniffed_and_read_in_one_request() {
    let fx = DashFixture::build(&spec("dash_dynamic", &[]));
    // Au-delà d'une tête de 1 Mio, et commentaire avant la racine.
    let mpd = std::fs::read_to_string(&fx.mpd).unwrap();
    let mpd = mpd
        .replacen(
            "<MPD",
            "<!-- ni 16 ni 64 octets ne suffisent à reconnaître un MPD -->\n<MPD",
            1,
        )
        .replacen(
            "</MPD>",
            &format!("<!--{}--></MPD>", " ".repeat(2 << 20)),
            1,
        );
    std::fs::write(&fx.mpd, &mpd).unwrap();
    std::fs::write(
        fx.dir.path().join("a.m3u8"),
        format!("#EXTM3U\n{}", "#\n".repeat(200)),
    )
    .unwrap();
    std::fs::write(fx.dir.path().join("page.html"), "<html><body/></html>").unwrap();
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let to = fx.url(&server).to_string();
    server.fault("/moved.mpd", Fault::Redirect(to.clone()));
    let read = |path: &str| {
        let loc = Location::Url(server.url(path));
        let s = remote().read_if(&loc, 16 << 20, sniff_mpd).unwrap();
        (loc, s)
    };
    let (loc, s) = read("moved.mpd");
    assert!(s.whole && s.bytes == mpd.as_bytes());
    assert_eq!(
        s.location.as_ref().map(ToString::to_string),
        Some(to.clone())
    );
    let m = open_dash_manifest_bytes(&loc, s, &AtomicBool::new(false)).unwrap();
    assert_eq!(m.dash().unwrap().location.as_str(), to);
    assert_eq!(m.location, loc);
    assert_eq!(requested_paths(&server), ["/moved.mpd", "/manifest.mpd"]);
    let (_, s) = read("a.m3u8");
    assert!(!s.whole && s.bytes.starts_with(b"#EXTM3U"));
    // XML d'une autre racine : lu, puis jugé sur sa racine.
    let (_, s) = read("page.html");
    assert!(!ma_dash::is_mpd(&s.bytes));
    // Fichier local : même réponse.
    let file = Location::File(fx.mpd.clone());
    let s = local().read_if(&file, 16 << 20, sniff_mpd).unwrap();
    assert!(s.whole && s.bytes == mpd.as_bytes() && s.location.is_none());
    let e = local().read_if(&file, 1 << 20, sniff_mpd).unwrap_err();
    assert!(
        matches!(
            e,
            IoError::Net {
                kind: NetErrorKind::TooLarge,
                ..
            }
        ),
        "{e:?}"
    );
}
