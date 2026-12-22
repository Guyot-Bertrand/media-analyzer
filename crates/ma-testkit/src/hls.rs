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

use std::fmt::Write as _;
use std::path::Path;

/// Taille des paquets des TS du corpus découpés ici.
const PACKET: usize = 188;
/// Modulo des horodatages MPEG (33 bits).
const WRAP: i64 = 1 << 33;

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
        }
    }
}

/// Fixture écrite dans un dossier temporaire (supprimé au `Drop`). Voir le module.
#[derive(Debug)]
pub struct HlsFixture {
    dir: tempfile::TempDir,
    /// Taille de chaque segment écrit (ou qui l'aurait été), par variante.
    sizes: Vec<Vec<u64>>,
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
        if any_key {
            std::fs::write(root.join("key.bin"), [0x5Au8; 16]).expect("clé factice");
        }
        std::fs::write(root.join("master.m3u8"), master).expect("playlist maître");
        HlsFixture { dir, sizes }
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
        format!("v{v}/seg{k}.ts")
    }

    /// Taille de chaque segment de la variante `v` (absents compris).
    #[must_use]
    pub fn segment_sizes(&self, v: usize) -> &[u64] {
        &self.sizes[v]
    }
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
    let mut s = format!(
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{target}\n#EXT-X-MEDIA-SEQUENCE:{first}\n"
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
        let _ = write!(
            s,
            "#EXTINF:{:.3},\n{prefix}seg{k}.ts\n",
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

/// Champ d'adaptation et charge utile d'un paquet : (début de la charge, drapeaux du champ
/// d'adaptation s'il en a un de longueur non nulle).
fn layout(p: &[u8]) -> (usize, Option<u8>) {
    let afc = (p[3] >> 4) & 3;
    if afc & 2 == 0 {
        return (4, None);
    }
    let len = usize::from(p[4]);
    let flags = (len > 0).then(|| p[5]);
    (5 + len, flags)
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

/// Horodatage de 33 bits d'un en-tête de PES (5 octets).
fn read_ts(b: &[u8]) -> i64 {
    (i64::from((b[0] >> 1) & 7) << 30)
        | (i64::from(b[1]) << 22)
        | (i64::from(b[2] >> 1) << 15)
        | (i64::from(b[3]) << 7)
        | i64::from(b[4] >> 1)
}

/// Octet de rang `shift` (en bits) de `v`, ramené dans [0, 2^33) au préalable.
fn byte(v: i64, shift: u32) -> u8 {
    // Toujours dans [0, 255] : masqué.
    u8::try_from((v.rem_euclid(WRAP) >> shift) & 0xFF).unwrap_or(0)
}

/// Réécrit l'horodatage de 33 bits `v` (modulo 2^33) en gardant le préfixe et les marqueurs.
fn write_ts(b: &mut [u8], v: i64) {
    b[0] = (b[0] & 0xF1) | (byte(v, 29) & 0x0E);
    b[1] = byte(v, 22);
    b[2] = (byte(v, 14) & 0xFE) | 1;
    b[3] = byte(v, 7);
    b[4] = (byte(v << 1, 0) & 0xFE) | 1;
}

/// Flux de PES qui portent un en-tête optionnel (PTS possible).
fn has_header(stream_id: u8) -> bool {
    !matches!(
        stream_id,
        0xBC | 0xBE | 0xBF | 0xF0 | 0xF1 | 0xF2 | 0xF8 | 0xFF
    )
}

/// Décale PCR, PTS et DTS d'un paquet de `shift` ticks à 90 kHz.
fn shift_packet(p: &mut [u8], shift: i64) {
    let (at, flags) = layout(p);
    if let Some(f) = flags
        && f & 0x10 != 0
        && usize::from(p[4]) >= 7
    {
        let b = &mut p[6..12];
        let base = (i64::from(b[0]) << 25)
            | (i64::from(b[1]) << 17)
            | (i64::from(b[2]) << 9)
            | (i64::from(b[3]) << 1)
            | i64::from(b[4] >> 7);
        let base = base + shift;
        b[0] = byte(base, 25);
        b[1] = byte(base, 17);
        b[2] = byte(base, 9);
        b[3] = byte(base, 1);
        b[4] = (b[4] & 0x7F) | ((byte(base, 0) & 1) << 7);
    }
    if p[1] & 0x40 == 0 || (p[3] >> 4) & 1 == 0 || at + 14 > PACKET {
        return;
    }
    let pl = &mut p[at..];
    if pl[0..3] != [0, 0, 1] || !has_header(pl[3]) || pl[6] & 0xC0 != 0x80 {
        return;
    }
    let pts_dts = pl[7] >> 6;
    if pts_dts & 2 != 0 {
        let v = read_ts(&pl[9..14]);
        write_ts(&mut pl[9..14], v + shift);
    }
    if pts_dts == 3 && pl.len() >= 19 {
        let v = read_ts(&pl[14..19]);
        write_ts(&mut pl[14..19], v + shift);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
