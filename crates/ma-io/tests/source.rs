//! `Source` générale : une source quelconque (`SourceImpl`) derrière `Source::Http`.

use std::sync::Arc;

use ma_io::testing::MemSource;
use ma_io::{IoError, Locality, NetErrorKind, ReadAt, Source, SourceImpl};

/// Enveloppe de test : lit une `MemSource`, rend une erreur fixe au contrôle et une reprise fixe.
#[derive(Debug)]
struct Wrapped {
    inner: MemSource,
    resume: Option<u64>,
}

impl ReadAt for Wrapped {
    fn len(&self) -> u64 {
        self.inner.len()
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        self.inner.read_at(offset, buf)
    }
}

impl SourceImpl for Wrapped {
    fn check_unchanged(&self) -> Result<(), IoError> {
        Err(IoError::Net {
            kind: NetErrorKind::Status(404),
            url: "http://127.0.0.1/x.ts".into(),
        })
    }
    fn locality(&self) -> Locality {
        Locality::Remote
    }
    fn resume_after(&self, failed_offset: u64) -> Option<u64> {
        self.resume.map(|r| r + failed_offset)
    }
}

#[test]
fn source_dyn_reads_and_checks() {
    let inner = MemSource::new(b"abcdefgh".to_vec());
    let src = Source::Http(Arc::new(Wrapped {
        inner,
        resume: Some(100),
    }));
    assert_eq!(src.len(), 8);
    let mut buf = [0u8; 3];
    assert_eq!(src.read_at(2, &mut buf).unwrap(), 3);
    assert_eq!(&buf, b"cde");
    match src.check_unchanged() {
        Err(IoError::Net { kind, url }) => {
            assert_eq!(kind, NetErrorKind::Status(404));
            assert_eq!(url, "http://127.0.0.1/x.ts");
        }
        other => panic!("attendu Net, obtenu {other:?}"),
    }
    assert_eq!(src.locality(), Locality::Remote);
    assert_eq!(src.resume_after(5), Some(105));
    assert!(format!("{src:?}").starts_with("Http("));

    // Un fichier ne reprend jamais.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.bin");
    std::fs::write(&path, b"abc").unwrap();
    let file = Source::File(ma_io::FileSource::open(&path).unwrap());
    assert_eq!(file.resume_after(1), None);
    assert!(file.check_unchanged().is_ok());
    assert_eq!(file.locality(), Locality::Local);
}

#[test]
fn net_error_message_and_head_error() {
    let e = IoError::Net {
        kind: NetErrorKind::Timeout,
        url: "http://h/p".into(),
    };
    assert_eq!(e.to_string(), "réseau : Timeout (http://h/p)");
    assert!(matches!(
        ma_io::HeadError::from(e),
        ma_io::HeadError::Io(IoError::Net { .. })
    ));
}
