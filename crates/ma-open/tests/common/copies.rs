//! Copie locale écrite à la main, sans télécharger : manifestes reçus et réécrits, fichiers, table.
//! Les manifestes réécrits ne décrivent pas le contenu d'origine : une analyse qui les lirait se
//! verrait à ses résultats.

#![allow(
    dead_code,
    reason = "chaque fichier de test n'utilise qu'une partie des outils"
)]

use std::path::PathBuf;

use ma_open::ott::copy::names::LocalName;
use ma_open::ott::copy::table::{
    Entry, Head, ManifestLine, TABLE, Table, TableChoice, Why, fingerprint, write,
};
use ma_open::ott::copy::{CopyChoice, DashCopyChoice, ManifestKind};
use ma_open::ott::{MpdTime, RepRef};
use ma_testkit::dash::DashFixture;
use ma_testkit::hls::HlsFixture;
use url::Url;

pub struct Made {
    pub dir: tempfile::TempDir,
    pub root: PathBuf,
    pub table: Table,
}

pub fn name(s: &str) -> LocalName {
    LocalName::parse(s).expect("nom local")
}

impl Made {
    /// Copie vide de `url`, faite à l'instant `unix_ns`.
    pub fn new(format: ManifestKind, url: Url, unix_ns: i128) -> Made {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("exemple.invalid-2026-12-30");
        std::fs::create_dir_all(root.join("origine")).unwrap();
        let choice = match format {
            ManifestKind::Hls => TableChoice::Hls(CopyChoice::default()),
            ManifestKind::Dash => TableChoice::Dash(DashCopyChoice::default()),
        };
        let head = Head {
            done: true,
            format,
            url,
            at: MpdTime { unix_ns },
            live: false,
            choice,
            manifests: Vec::new(),
        };
        let entries = Vec::new();
        Made {
            dir,
            root,
            table: Table { head, entries },
        }
    }

    pub fn put(&self, local: &str, bytes: &[u8]) {
        let path = self.root.join(local);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// Manifeste reçu `bytes` de `url` ; `rewritten` : sa réécriture, rangée en `local`.
    pub fn manifest(&mut self, local: &str, url: Url, bytes: &[u8], rewritten: &str) {
        let original = format!("origine/{}", local.replace('/', "-"));
        self.put(local, rewritten.as_bytes());
        self.put(&original, bytes);
        self.table.head.manifests.push(ManifestLine {
            local: name(local),
            original: name(&original),
            sha256: fingerprint(bytes),
            last: url.clone(),
            url,
        });
    }

    pub fn copied(&mut self, local: &str, url: Url, bytes: &[u8]) {
        self.put(local, bytes);
        self.table.entries.push(Entry::Copied {
            local: name(local),
            len: bytes.len() as u64,
            last: url.clone(),
            url,
        });
    }

    /// La ressource copiée en `local` devient absente, et son fichier est retiré.
    pub fn absent(&mut self, local: &str, why: Why) {
        self.turn(local, |local, url| Entry::Absent {
            local,
            why,
            last: url.clone(),
            url,
        });
    }

    /// La ressource copiée en `local` n'est pas encore reçue : la copie est interrompue.
    pub fn expected(&mut self, local: &str) {
        self.table.head.done = false;
        self.turn(local, |local, url| Entry::Expected { local, url });
    }

    fn turn(&mut self, local: &str, into: impl FnOnce(LocalName, Url) -> Entry) {
        let of =
            |e: &&mut Entry| matches!(e, Entry::Copied { local: l, .. } if l.as_str() == local);
        let e = self.table.entries.iter_mut().find(of).expect("copiée");
        let Entry::Copied { url, .. } = e else {
            unreachable!()
        };
        *e = into(name(local), url.clone());
        std::fs::remove_file(self.root.join(local)).unwrap();
    }

    /// Texte de la table.
    pub fn text(&self) -> String {
        let mut out = Vec::new();
        write(&self.table, &mut out).expect("table");
        String::from_utf8(out).unwrap()
    }

    /// Écrit la table ; rend le manifeste racine.
    pub fn done(&self) -> PathBuf {
        std::fs::write(self.root.join(TABLE), self.text()).unwrap();
        self.root.join(self.table.head.manifests[0].local.as_str())
    }
}

/// Playlist média étrangère au contenu.
pub const WRONG_MEDIA: &str =
    "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:1,\nreecrite.ts\n#EXT-X-ENDLIST\n";
const WRONG_MASTER: &str =
    "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1,NAME=\"reecrite\"\nv1/index.m3u8\n";
/// MPD étranger au contenu.
const WRONG_MPD: &str = r#"<?xml version="1.0"?><MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT1S" minBufferTime="PT1S" profiles="urn:mpeg:dash:profile:isoff-main:2011"/>"#;

/// Copie des variantes `variants` de `fx`, dont les fichiers ont l'adresse `url(chemin)`.
pub fn hls(fx: &HlsFixture, variants: &[usize], url: impl Fn(&str) -> Url) -> Made {
    let read = |path: &str| std::fs::read(fx.dir().join(path)).unwrap();
    let master = url(fx.master());
    let mut made = Made::new(ManifestKind::Hls, master.clone(), 1_798_502_400_000_000_000);
    made.manifest("index.m3u8", master, &read(fx.master()), WRONG_MASTER);
    for &v in variants {
        let folder = format!("v{}", v + 1);
        let path = fx.media(v);
        let local = format!("{folder}/index.m3u8");
        made.manifest(&local, url(&path), &read(&path), WRONG_MEDIA);
        let init = fx.init(v, 0);
        if fx.dir().join(&init).is_file() {
            made.copied(&format!("{folder}/init.mp4"), url(&init), &read(&init));
        }
        for (k, len) in fx.segment_sizes(v).iter().enumerate() {
            let path = fx.segment(v, k);
            let ext = path.rsplit_once('.').unwrap().1;
            let bytes = read(&path);
            assert_eq!(bytes.len() as u64, *len);
            made.copied(
                &format!("{folder}/seg-{:05}.{ext}", k + 1),
                url(&path),
                &bytes,
            );
        }
    }
    made
}

/// Copie des Representations `reps` (rang dans l'unique `AdaptationSet` vidéo) d'une fixture de
/// `dash_template_number`, segments `segments` seulement.
pub fn dash(
    fx: &DashFixture,
    reps: &[u32],
    segments: std::ops::RangeInclusive<u32>,
    unix_ns: i128,
    url: impl Fn(&str) -> Url,
) -> Made {
    let read = |path: &str| std::fs::read(fx.dir.path().join(path)).unwrap();
    let mut made = Made::new(ManifestKind::Dash, url("manifest.mpd"), unix_ns);
    made.table.head.choice = TableChoice::Dash(DashCopyChoice {
        reps: Some(
            reps.iter()
                .map(|&rep| RepRef {
                    period: 0,
                    set: 0,
                    rep,
                })
                .collect(),
        ),
        ..DashCopyChoice::default()
    });
    let mpd = std::fs::read(&fx.mpd).unwrap();
    made.manifest("manifest.mpd", url("manifest.mpd"), &mpd, WRONG_MPD);
    for &rep in reps {
        let init = format!("init-{rep}.m4s");
        made.copied(&format!("v{}/init.mp4", rep + 1), url(&init), &read(&init));
        for n in segments.clone() {
            let path = format!("seg-{rep}-{n}.m4s");
            let local = format!("v{}/seg-{n:05}.m4s", rep + 1);
            made.copied(&local, url(&path), &read(&path));
        }
    }
    made
}
