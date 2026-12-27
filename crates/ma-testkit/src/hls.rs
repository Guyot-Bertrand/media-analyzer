//! Générateur de fixtures HLS (feature `http`) : un dossier temporaire avec une playlist maître,
//! une playlist média par variante et les segments découpés d'un TS du corpus, à servir par
//! [`crate::http::TestServer`] (ou à lire en fichiers).
//!
//! Disposition : `master.m3u8`, puis `v<n>/index.m3u8` et `v<n>/seg<k>.ts` pour la variante `n`,
//! et `key.bin` (clé factice, jamais utilisée : rien n'est chiffré) quand une variante déclare une
//! clé.
//!
//! **Découpe** : les segments commencent au début d'un PES vidéo (paquet `PUSI`, flux 0xE0 à
//! 0xEF), répartis à parts égales en paquets ; le dernier commence au dernier point d'accès
//! aléatoire de la vidéo (`random_access_indicator`) quand il y en a un après le premier paquet,
//! pour qu'une reprise après la perte d'un segment intermédiaire retrouve des images. Mis bout à
//! bout dans l'ordre, les segments d'une variante sans décalage redonnent le TS d'origine, octet
//! pour octet.
//!
//! **Décalage** ([`HlsSpec::pts_shift`]) : PTS, DTS et PCR de tous les paquets du segment sont
//! avancés (ou reculés) du nombre de ticks à 90 kHz donné, modulo 2^33.
//!
//! **fMP4** ([`HlsSpec::fmp4`]) : la source de chaque variante est une entrée HLS fMP4 du corpus
//! (`hls_cmaf`) ; la variante `n` reprend l'init et les segments de la variante `n mod m` de la
//! source (`m` variantes), écrits `v<n>/init0.mp4` et `v<n>/seg<k>.m4s`, sous `EXT-X-MAP`.
//! Avec [`HlsSpec::map_change_at`] = `Some(k)`, les segments à partir de `k` viennent de la
//! variante suivante de la source (`(n + 1) mod m`), sous un second `EXT-X-MAP` (`init1.mp4`) :
//! changement d'init (taille d'image, jeux de paramètres) sur la même ligne de temps.
//! [`HlsSpec::tfdt_shift`] décale le `tfdt` de chaque `moof` du segment ; [`HlsSpec::emsg`] écrit
//! une boîte `emsg` en tête du segment, après son `styp`.

use std::fmt::Write as _;
use std::path::Path;

use crate::bmff::{EmsgSpec, emsg_box, insert_top, shift_tfdt, top_level};
use crate::ts_time::{layout, shift_packet};

/// Taille des paquets des TS du corpus découpés ici.
const PACKET: usize = 188;

/// Clé déclarée par une variante (`EXT-X-KEY`) ; aucun octet n'est chiffré.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HlsKeySpec {
    /// `METHOD` : `AES-128`, `SAMPLE-AES`…
    pub method: String,
    pub keyformat: Option<String>,
}

/// Variante d'une fixture.
#[derive(Debug, Clone, PartialEq)]
pub struct HlsVariantSpec {
    /// Nom d'un fichier du corpus (`ma_testkit::corpus_file`), TS en paquets de 188 octets.
    pub source: String,
    pub resolution: Option<(u32, u32)>,
    pub bandwidth: u64,
    pub codecs: Option<String>,
    pub key: Option<HlsKeySpec>,
}

/// Description d'une fixture HLS.
#[derive(Debug, Clone, PartialEq)]
pub struct HlsSpec {
    pub variants: Vec<HlsVariantSpec>,
    /// Segments par variante.
    pub segments: usize,
    /// `EXTINF` de chaque segment, en secondes.
    pub segment_duration: f64,
    /// Décalage des PTS, DTS et PCR (ticks à 90 kHz) par `(variante, segment)`.
    pub pts_shift: Vec<((usize, usize), i64)>,
    /// Segments listés mais absents du dossier `(variante, segment)` : 404 du serveur.
    pub removed: Vec<(usize, usize)>,
    /// Segments précédés de `EXT-X-DISCONTINUITY`, dans chaque playlist média.
    pub discontinuities: Vec<usize>,
    /// Playlists en direct : ni `EXT-X-PLAYLIST-TYPE:VOD`, ni `EXT-X-ENDLIST`.
    pub live: bool,
    /// Lignes ajoutées telles quelles avant le segment donné de chaque playlist média
    /// (`EXT-X-DATERANGE`, `EXT-X-CUE-OUT`, `EXT-X-PROGRAM-DATE-TIME`…) ; un rang au-delà du
    /// dernier segment : après tous les segments.
    pub tags: Vec<(usize, String)>,
    /// Rendu audio séparé (`EXT-X-MEDIA:TYPE=AUDIO`, groupe `aud`) de ce `NAME`, référencé par
    /// chaque variante : playlist `a/index.m3u8` qui liste les segments de la variante 0.
    pub audio_rendition: Option<String>,
    /// Fenêtre listée `(premier, dernier)` (segments inclus) : chaque playlist média ne liste
    /// que ces segments, à partir de `EXT-X-MEDIA-SEQUENCE` = `premier` ; tous les segments
    /// restent écrits dans le dossier (segments non listés à reconstituer). `None` : tous.
    pub window: Option<(usize, usize)>,
    /// Variantes en fMP4 (voir le module) : `source` nomme une entrée HLS fMP4 du corpus.
    pub fmp4: bool,
    /// fMP4 : 1er segment sous le second `EXT-X-MAP` (init de la variante suivante de la source).
    pub map_change_at: Option<usize>,
    /// fMP4 : décalage du `tfdt` de chaque `moof` du segment `(variante, segment)`, en ticks du
    /// timescale de la piste (même forme que [`HlsSpec::pts_shift`]).
    pub tfdt_shift: Vec<((usize, usize), i64)>,
    /// fMP4 : `emsg` écrits en tête du segment `(variante, segment)`, après son `styp` (s'il y en a
    /// un), avant tout le reste ; `before_fragment` ignoré.
    pub emsg: Vec<((usize, usize), EmsgSpec)>,
}

impl HlsSpec {
    /// `variants` variantes de `source` découpées en `segments` segments de 2 s déclarées,
    /// 1280×720, `BANDWIDTH` de 1, 2, 3… Mb/s, `CODECS` absent ; VOD, sans clé, décalage,
    /// absence, discontinuité ni balise.
    #[must_use]
    pub fn new(source: &str, variants: usize, segments: usize) -> HlsSpec {
        HlsSpec {
            variants: (0..variants)
                .map(|i| HlsVariantSpec {
                    source: source.to_string(),
                    resolution: Some((1280, 720)),
                    bandwidth: 1_000_000 * (i as u64 + 1),
                    codecs: None,
                    key: None,
                })
                .collect(),
            segments,
            segment_duration: 2.0,
            pts_shift: Vec::new(),
            removed: Vec::new(),
            discontinuities: Vec::new(),
            live: false,
            tags: Vec::new(),
            audio_rendition: None,
            window: None,
            fmp4: false,
            map_change_at: None,
            tfdt_shift: Vec::new(),
            emsg: Vec::new(),
        }
    }

    /// Comme [`HlsSpec::new`], en fMP4 : `source` est une entrée HLS fMP4 du corpus
    /// (`hls_cmaf`) ; segments de 2 s déclarées.
    #[must_use]
    pub fn fmp4(source: &str, variants: usize, segments: usize) -> HlsSpec {
        HlsSpec {
            fmp4: true,
            ..HlsSpec::new(source, variants, segments)
        }
    }
}

/// Fixture écrite dans un dossier temporaire (supprimé au `Drop`). Voir le module.
#[derive(Debug)]
pub struct HlsFixture {
    dir: tempfile::TempDir,
    /// Taille de chaque segment écrit (ou qui l'aurait été), par variante.
    sizes: Vec<Vec<u64>>,
    /// Segments en fMP4 (`.m4s`).
    fmp4: bool,
}

impl HlsFixture {
    /// Écrit la fixture décrite par `spec`.
    ///
    /// # Panics
    /// Source absente du corpus ou qui n'est pas un TS en paquets de 188 octets, `segments` nul,
    /// écriture en échec.
    #[must_use]
    pub fn build(spec: &HlsSpec) -> HlsFixture {
        assert!(spec.segments > 0, "au moins un segment");
        let dir = tempfile::Builder::new()
            .prefix("ma-test-hls-")
            .tempdir()
            .expect("dossier temporaire de la fixture HLS");
        let root = dir.path();
        let mut sizes = Vec::with_capacity(spec.variants.len());
        let mut master = String::from("#EXTM3U\n#EXT-X-VERSION:3\n");
        if let Some(name) = &spec.audio_rendition {
            let _ = writeln!(
                master,
                "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"{name}\",DEFAULT=YES,URI=\"a/index.m3u8\""
            );
            let adir = root.join("a");
            std::fs::create_dir_all(&adir).expect("dossier du rendu");
            std::fs::write(
                adir.join("index.m3u8"),
                media_playlist_at(spec, None, "../v0/"),
            )
            .expect("playlist du rendu");
        }
        let mut any_key = false;
        for (v, var) in spec.variants.iter().enumerate() {
            if spec.fmp4 {
                assert!(spec.audio_rendition.is_none(), "fMP4 : pas de rendu audio");
                sizes.push(write_fmp4_variant(spec, v, var, root));
                write_stream_inf(&mut master, spec, var, v);
                continue;
            }
            let data = std::fs::read(crate::corpus_file(&var.source)).expect("source du corpus");
            assert!(
                !data.is_empty() && data.len().is_multiple_of(PACKET) && data[0] == 0x47,
                "{} : TS en paquets de 188 octets attendu",
                var.source
            );
            let cuts = cut_points(&data, spec.segments);
            let vdir = root.join(format!("v{v}"));
            std::fs::create_dir_all(&vdir).expect("dossier de variante");
            let mut seg_sizes = Vec::with_capacity(spec.segments);
            for k in 0..spec.segments {
                let (a, b) = (cuts[k], cuts[k + 1]);
                let mut seg = data[a..b].to_vec();
                if let Some(&(_, shift)) = spec.pts_shift.iter().find(|(at, _)| *at == (v, k)) {
                    for p in seg.as_chunks_mut::<PACKET>().0 {
                        shift_packet(p, shift);
                    }
                }
                seg_sizes.push(seg.len() as u64);
                if !spec.removed.contains(&(v, k)) {
                    std::fs::write(vdir.join(format!("seg{k}.ts")), &seg).expect("segment");
                }
            }
            sizes.push(seg_sizes);
            any_key |= var.key.is_some();
            std::fs::write(vdir.join("index.m3u8"), media_playlist(spec, var))
                .expect("playlist média");
            write_stream_inf(&mut master, spec, var, v);
        }
        if any_key {
            std::fs::write(root.join("key.bin"), [0x5Au8; 16]).expect("clé factice");
        }
        if spec.fmp4 {
            master = master.replacen("#EXT-X-VERSION:3", "#EXT-X-VERSION:7", 1);
        }
        std::fs::write(root.join("master.m3u8"), master).expect("playlist maître");
        HlsFixture {
            dir,
            sizes,
            fmp4: spec.fmp4,
        }
    }

    /// Dossier de la fixture (à servir par `TestServer::start`).
    #[must_use]
    pub fn dir(&self) -> &Path {
        self.dir.path()
    }

    /// Chemin relatif de la playlist maître.
    #[must_use]
    pub fn master(&self) -> &'static str {
        "master.m3u8"
    }

    /// Chemin relatif de la playlist média de la variante `v`.
    #[must_use]
    pub fn media(&self, v: usize) -> String {
        format!("v{v}/index.m3u8")
    }

    /// Chemin relatif du segment `k` de la variante `v`.
    #[must_use]
    pub fn segment(&self, v: usize, k: usize) -> String {
        if self.fmp4 {
            format!("v{v}/seg{k}.m4s")
        } else {
            format!("v{v}/seg{k}.ts")
        }
    }

    /// Chemin relatif de l'init `n` (0, puis 1 après `map_change_at`) de la variante `v` (fMP4).
    #[must_use]
    pub fn init(&self, v: usize, n: usize) -> String {
        format!("v{v}/init{n}.mp4")
    }

    /// Taille de chaque segment de la variante `v` (absents compris).
    #[must_use]
    pub fn segment_sizes(&self, v: usize) -> &[u64] {
        &self.sizes[v]
    }
}

/// Ligne `EXT-X-STREAM-INF` de la variante `v` et son URI, ajoutées au maître.
fn write_stream_inf(master: &mut String, spec: &HlsSpec, var: &HlsVariantSpec, v: usize) {
    let _ = write!(master, "#EXT-X-STREAM-INF:BANDWIDTH={}", var.bandwidth);
    if let Some((w, h)) = var.resolution {
        let _ = write!(master, ",RESOLUTION={w}x{h}");
    }
    if let Some(c) = &var.codecs {
        let _ = write!(master, ",CODECS=\"{c}\"");
    }
    if spec.audio_rendition.is_some() {
        master.push_str(",AUDIO=\"aud\"");
    }
    let _ = write!(master, "\nv{v}/index.m3u8\n");
}

/// Init et segments d'une variante de l'entrée HLS fMP4 `dir/v<n>` du corpus (URI de
/// `EXT-X-MAP`, puis celles des segments, dans l'ordre de sa playlist).
fn fmp4_source(dir: &Path, n: usize) -> (Vec<u8>, Vec<Vec<u8>>) {
    let vdir = dir.join(format!("v{n}"));
    let text = std::fs::read_to_string(vdir.join("index.m3u8")).expect("playlist de la source");
    let mut init = None;
    let mut segs = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("#EXT-X-MAP:URI=\"") {
            let uri = rest.split('"').next().expect("URI de EXT-X-MAP");
            init = Some(std::fs::read(vdir.join(uri)).expect("init de la source"));
        } else if !line.is_empty() && !line.starts_with('#') {
            segs.push(std::fs::read(vdir.join(line)).expect("segment de la source"));
        }
    }
    (init.expect("EXT-X-MAP dans la source"), segs)
}

/// Variantes de l'entrée HLS fMP4 du corpus `dir` (`v0`, `v1`…).
fn fmp4_variants(dir: &Path) -> usize {
    (0..64)
        .take_while(|n| dir.join(format!("v{n}")).is_dir())
        .count()
}

/// Écrit la variante fMP4 `v` (voir le module) ; rend la taille de chaque segment.
fn write_fmp4_variant(spec: &HlsSpec, v: usize, var: &HlsVariantSpec, root: &Path) -> Vec<u64> {
    let master = crate::corpus_file(&var.source);
    let dir = master.parent().expect("dossier de la source");
    let m = fmp4_variants(dir);
    assert!(m > 0, "{} : entrée HLS fMP4 attendue", var.source);
    let (init_a, segs_a) = fmp4_source(dir, v % m);
    let (init_b, segs_b) = fmp4_source(dir, (v + 1) % m);
    assert!(
        spec.segments <= segs_a.len().min(segs_b.len()),
        "{} : {} segments au plus",
        var.source,
        segs_a.len().min(segs_b.len())
    );
    let vdir = root.join(format!("v{v}"));
    std::fs::create_dir_all(&vdir).expect("dossier de variante");
    std::fs::write(vdir.join("init0.mp4"), &init_a).expect("init");
    if spec.map_change_at.is_some() {
        std::fs::write(vdir.join("init1.mp4"), &init_b).expect("init");
    }
    let mut sizes = Vec::with_capacity(spec.segments);
    for k in 0..spec.segments {
        let changed = spec.map_change_at.is_some_and(|c| k >= c);
        let source = if changed { &segs_b } else { &segs_a };
        let mut seg = source[k].clone();
        if let Some(&(_, shift)) = spec.tfdt_shift.iter().find(|(at, _)| *at == (v, k)) {
            let moofs = top_level(&seg).iter().filter(|t| t.1 == *b"moof").count();
            for f in 0..moofs {
                shift_tfdt(&mut seg, f, shift);
            }
        }
        let boxes: Vec<u8> = spec
            .emsg
            .iter()
            .filter(|(at, _)| *at == (v, k))
            .flat_map(|(_, e)| emsg_box(e))
            .collect();
        if !boxes.is_empty() {
            let after_styp = top_level(&seg)
                .first()
                .filter(|t| t.1 == *b"styp")
                .map_or(0, |t| t.0 + t.2);
            insert_top(&mut seg, after_styp, &boxes);
        }
        sizes.push(seg.len() as u64);
        if !spec.removed.contains(&(v, k)) {
            std::fs::write(vdir.join(format!("seg{k}.m4s")), &seg).expect("segment");
        }
    }
    std::fs::write(vdir.join("index.m3u8"), media_playlist(spec, var)).expect("playlist média");
    sizes
}

/// Texte de la playlist média d'une variante.
fn media_playlist(spec: &HlsSpec, var: &HlsVariantSpec) -> String {
    media_playlist_at(spec, var.key.as_ref(), "")
}

/// Texte d'une playlist média de clé `key`, segments nommés `{prefix}seg{k}.ts`.
fn media_playlist_at(spec: &HlsSpec, key: Option<&HlsKeySpec>, prefix: &str) -> String {
    // Arrondi supérieur de la durée cible, en secondes entières (RFC 8216 §4.3.3.1).
    let target = spec.segment_duration.ceil().max(1.0);
    let (first, last) = spec.window.unwrap_or((0, spec.segments - 1));
    let version = if spec.fmp4 { 7 } else { 3 };
    let mut s = format!(
        "#EXTM3U\n#EXT-X-VERSION:{version}\n#EXT-X-TARGETDURATION:{target}\n#EXT-X-MEDIA-SEQUENCE:{first}\n"
    );
    if !spec.live {
        s.push_str("#EXT-X-PLAYLIST-TYPE:VOD\n");
    }
    if let Some(k) = key {
        let _ = write!(s, "#EXT-X-KEY:METHOD={},URI=\"../key.bin\"", k.method);
        if let Some(f) = &k.keyformat {
            let _ = write!(s, ",KEYFORMAT=\"{f}\"");
        }
        s.push('\n');
    }
    for k in first..=last.min(spec.segments - 1) {
        for (_, tag) in spec.tags.iter().filter(|(at, _)| *at == k) {
            s.push_str(tag);
            s.push('\n');
        }
        if spec.discontinuities.contains(&k) {
            s.push_str("#EXT-X-DISCONTINUITY\n");
        }
        if spec.fmp4 && k == first {
            let n = usize::from(spec.map_change_at.is_some_and(|c| k >= c));
            let _ = writeln!(s, "#EXT-X-MAP:URI=\"{prefix}init{n}.mp4\"");
        } else if spec.fmp4 && spec.map_change_at == Some(k) {
            let _ = writeln!(s, "#EXT-X-MAP:URI=\"{prefix}init1.mp4\"");
        }
        let ext = if spec.fmp4 { "m4s" } else { "ts" };
        let _ = write!(
            s,
            "#EXTINF:{:.3},\n{prefix}seg{k}.{ext}\n",
            spec.segment_duration
        );
    }
    // Balises « avant » un segment au-delà du dernier : après tous les segments.
    for (_, tag) in spec.tags.iter().filter(|(at, _)| *at >= spec.segments) {
        s.push_str(tag);
        s.push('\n');
    }
    if !spec.live {
        s.push_str("#EXT-X-ENDLIST\n");
    }
    s
}

/// Le paquet commence un PES vidéo (`PUSI`, préfixe 00 00 01, flux 0xE0 à 0xEF).
fn video_pes_start(p: &[u8]) -> bool {
    let (at, _) = layout(p);
    p[1] & 0x40 != 0
        && (p[3] >> 4) & 1 != 0
        && at + 4 <= PACKET
        && p[at..at + 3] == [0, 0, 1]
        && (0xE0..=0xEF).contains(&p[at + 3])
}

/// Segment qui commence au PES vidéo `n` (compté de 0) du TS `source` du corpus : les paquets
/// d'avant le 1er PES vidéo (PAT, PMT), puis tous ceux à partir de lui.
///
/// # Panics
/// Source illisible, ou sans PES vidéo `n`.
#[must_use]
pub fn segment_from_picture(source: &str, n: usize) -> Vec<u8> {
    let data = std::fs::read(crate::corpus_file(source)).expect("source du corpus");
    let packets = data.as_chunks::<PACKET>().0;
    let starts: Vec<usize> = (0..packets.len())
        .filter(|&i| video_pes_start(&packets[i]))
        .collect();
    [&packets[..starts[0]], &packets[starts[n]..]]
        .concat()
        .concat()
}

/// Débuts de segments (en octets), plus la fin du fichier : voir le module.
fn cut_points(data: &[u8], segments: usize) -> Vec<usize> {
    let packets: Vec<&[u8]> = data
        .as_chunks::<PACKET>()
        .0
        .iter()
        .map(<[u8; PACKET]>::as_slice)
        .collect();
    let n = packets.len();
    let pes: Vec<usize> = (0..n).filter(|&i| video_pes_start(packets[i])).collect();
    let last_rap = pes
        .iter()
        .copied()
        .rfind(|&i| i > 0 && layout(packets[i]).1.is_some_and(|f| f & 0x40 != 0));
    // Fin de la zone répartie à parts égales : le dernier point d'accès, s'il y en a un.
    let (span_end, tail) = match last_rap {
        Some(r) if segments > 1 => (r, Some(r)),
        _ => (n, None),
    };
    let even = if tail.is_some() {
        segments - 1
    } else {
        segments
    };
    let mut cuts = vec![0usize];
    for k in 1..even {
        let target = span_end * k / even;
        let at = pes
            .iter()
            .copied()
            .find(|&i| i >= target && i < span_end)
            .unwrap_or(target);
        let prev = *cuts.last().unwrap_or(&0);
        cuts.push(at.max(prev + 1).min(n));
    }
    if let Some(r) = tail {
        let prev = *cuts.last().unwrap_or(&0);
        cuts.push(r.max(prev + 1).min(n));
    }
    cuts.push(n);
    cuts.iter().map(|&i| i * PACKET).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ts_time::{WRAP, read_ts, write_ts};

    #[test]
    fn segments_concatenate_to_the_source() {
        let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 3));
        let src = std::fs::read(crate::corpus_file("ts_ref")).unwrap();
        for v in 0..2 {
            let joined: Vec<u8> = (0..3)
                .flat_map(|k| std::fs::read(fx.dir().join(fx.segment(v, k))).unwrap())
                .collect();
            assert_eq!(joined, src);
            assert_eq!(fx.segment_sizes(v).iter().sum::<u64>(), src.len() as u64);
        }
        let master = std::fs::read_to_string(fx.dir().join(fx.master())).unwrap();
        assert!(master.contains("v1/index.m3u8"), "{master}");
        let media = std::fs::read_to_string(fx.dir().join(fx.media(0))).unwrap();
        assert!(media.contains("seg2.ts") && media.contains("#EXT-X-ENDLIST"));
    }

    #[test]
    fn fmp4_variant_with_map_change_shift_and_emsg() {
        let mut spec = HlsSpec::fmp4("hls_cmaf", 1, 5);
        spec.map_change_at = Some(3);
        spec.tfdt_shift.push(((0, 4), 2560));
        spec.emsg.push((
            (0, 2),
            EmsgSpec {
                version: 1,
                scheme: "urn:test".into(),
                value: "1".into(),
                timescale: 1000,
                time: 5000,
                duration: 0,
                id: 7,
                data: vec![1, 2, 3],
                before_fragment: 0,
            },
        ));
        let fx = HlsFixture::build(&spec);
        let media = std::fs::read_to_string(fx.dir().join(fx.media(0))).unwrap();
        assert!(
            media.contains("#EXT-X-MAP:URI=\"init0.mp4\"\n#EXTINF:2.000,\nseg0.m4s"),
            "{media}"
        );
        assert!(
            media.contains("#EXT-X-MAP:URI=\"init1.mp4\"\n#EXTINF:2.000,\nseg3.m4s"),
            "{media}"
        );
        let src = crate::corpus_file("hls_cmaf");
        let src = src.parent().unwrap();
        let a = std::fs::read(src.join("v0/init_0.mp4")).unwrap();
        let b = std::fs::read(src.join("v1/init_1.mp4")).unwrap();
        assert_eq!(std::fs::read(fx.dir().join(fx.init(0, 0))).unwrap(), a);
        assert_eq!(std::fs::read(fx.dir().join(fx.init(0, 1))).unwrap(), b);
        assert_eq!(
            std::fs::read(fx.dir().join(fx.segment(0, 3))).unwrap(),
            std::fs::read(src.join("v1/seg3.m4s")).unwrap()
        );
        let seg2 = std::fs::read(fx.dir().join(fx.segment(0, 2))).unwrap();
        let tops: Vec<[u8; 4]> = top_level(&seg2).iter().map(|t| t.1).collect();
        assert_eq!(&tops[..2], &[*b"styp", *b"emsg"]);
        let tfdt = |seg: &[u8]| {
            let (o, _) = crate::bmff::find_boxes(seg, &[*b"moof", *b"traf", *b"tfdt"])[0];
            let body = o + 8;
            if seg[body] == 1 {
                u64::from_be_bytes(seg[body + 4..body + 12].try_into().unwrap())
            } else {
                u64::from(u32::from_be_bytes(
                    seg[body + 4..body + 8].try_into().unwrap(),
                ))
            }
        };
        let seg4 = std::fs::read(fx.dir().join(fx.segment(0, 4))).unwrap();
        let orig4 = std::fs::read(src.join("v1/seg4.m4s")).unwrap();
        assert_eq!(tfdt(&seg4), tfdt(&orig4) + 2560);
    }

    #[test]
    fn last_segment_starts_at_last_random_access_point() {
        let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 3));
        let seg = std::fs::read(fx.dir().join(fx.segment(0, 2))).unwrap();
        assert!(video_pes_start(&seg[..PACKET]));
        assert_eq!(layout(&seg[..PACKET]).1.map(|f| f & 0x40), Some(0x40));
    }

    #[test]
    fn timestamps_roundtrip_and_shift() {
        let mut b = [0x21u8, 0, 1, 0, 1];
        write_ts(&mut b, 123_456_789);
        assert_eq!(read_ts(&b), 123_456_789);
        assert_eq!(b[0] & 0xF1, 0x21);
        write_ts(&mut b, -1);
        assert_eq!(read_ts(&b), WRAP - 1);
        let mut spec = HlsSpec::new("ts_ref", 1, 3);
        spec.pts_shift.push(((0, 1), 90_000));
        spec.removed.push((0, 2));
        spec.discontinuities.push(1);
        let fx = HlsFixture::build(&spec);
        let plain = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 3));
        let a = std::fs::read(plain.dir().join(plain.segment(0, 1))).unwrap();
        let b = std::fs::read(fx.dir().join(fx.segment(0, 1))).unwrap();
        let first = a
            .as_chunks::<PACKET>()
            .0
            .iter()
            .zip(b.as_chunks::<PACKET>().0)
            .find(|(p, _)| {
                let (at, _) = layout(&p[..]);
                p[1] & 0x40 != 0 && at + 14 <= PACKET && p[at..at + 3] == [0, 0, 1]
            });
        let (p, q) = first.unwrap();
        let (at, _) = layout(p);
        assert_eq!(
            read_ts(&q[at + 9..at + 14]),
            (read_ts(&p[at + 9..at + 14]) + 90_000).rem_euclid(WRAP)
        );
        assert!(!fx.dir().join(fx.segment(0, 2)).exists());
        let media = std::fs::read_to_string(fx.dir().join(fx.media(0))).unwrap();
        assert!(media.contains("#EXT-X-DISCONTINUITY\n#EXTINF:2.000,\nseg1.ts"));
    }
}
