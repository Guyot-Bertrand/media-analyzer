//! Preuve de ce que la copie a écrit (M8g, `COPY.SAFE.01`), gardée dans son fichier de verrou : une
//! ligne par fichier, écrite **avant** qu'il ne reçoive son nom, avec sa taille et sa date.
//!
//! La table dit quels noms sont à la copie, pas si le fichier qui s'y trouve est le sien : un arrêt
//! brutal, ou l'utilisateur après l'arrêt, peut en avoir mis un autre à une place attendue. À une
//! place que la table ne dit pas écrite, seul un fichier dont la taille et la date sont au journal est
//! remplacé ; nulle part un fichier sans cette preuve n'est supprimé. Une place `copie` se passe de
//! preuve pour être remplacée : voir la réparation, dans `run.rs`.
//!
//! Texte, en ajout seul : [`MAGIC`], puis « nom ⇥ taille ⇥ date » en nanosecondes. Un nom peut avoir
//! plusieurs lignes : arrêtée entre la ligne et le renommage, la copie a encore l'ancien fichier. Une
//! dernière ligne coupée est retirée. **Lu, il n'est pas sûr** : bornes de taille, de ligne, de
//! nombre de noms et de preuves par nom ; ce qui ne se lit pas ne prouve rien.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read as _, Seek as _, SeekFrom};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, PoisonError};

use super::Ticker;
use super::names::LocalName;

const MAGIC: &[u8] = b"media-analyzer journal 1\n";
/// Octets lus au plus.
const MAX_BYTES: u64 = 256 << 20;
/// Octets d'une ligne au plus : un nom, deux nombres.
const MAX_LINE: u64 = 256;
/// Preuves gardées par nom, les dernières : l'ancien fichier, et ceux de quelques arrêts entre la ligne
/// et le renommage. Au-delà, la plus ancienne est oubliée : si son fichier est encore là (quatre arrêts de
/// suite avant le renommage du même nom), il n'est plus prouvé, donc gardé et signalé, jamais remplacé.
const MAX_STAMPS: usize = 4;
/// Noms gardés au plus : autant que de lignes d'une table.
const MAX_NAMES: usize = 1_100_000;

/// Taille et date d'un fichier. Le renommage ne les change pas, un déplacement du dossier non plus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    len: u64,
    mtime_ns: i128,
}

impl Stamp {
    pub(super) fn of(file: &File) -> io::Result<Stamp> {
        let m = file.metadata()?;
        Ok(Stamp {
            len: m.len(),
            mtime_ns: i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec()),
        })
    }
}

/// Pourquoi un fichier de verrou ne donne pas de journal.
#[derive(Debug)]
pub(super) enum Refusal {
    /// Il n'est pas de l'application.
    Foreign,
    Cancelled,
    Io(io::Error),
}

impl From<io::Error> for Refusal {
    fn from(e: io::Error) -> Refusal {
        Refusal::Io(e)
    }
}

pub(super) struct Journal {
    file: File,
    state: Mutex<State>,
}

struct State {
    /// Fin du fichier.
    at: u64,
    known: HashMap<LocalName, Vec<Stamp>>,
}

fn line(text: &[u8]) -> Option<(LocalName, Stamp)> {
    let mut fields = std::str::from_utf8(text).ok()?.split('\t');
    let name = LocalName::parse(fields.next()?)?;
    let stamp = Stamp {
        len: fields.next()?.parse().ok()?,
        mtime_ns: fields.next()?.parse().ok()?,
    };
    fields.next().is_none().then_some((name, stamp))
}

/// Ajoute `stamp`, la plus récente, à `stamps`.
fn keep(stamps: &mut Vec<Stamp>, stamp: Stamp) {
    stamps.retain(|s| *s != stamp);
    if stamps.len() >= MAX_STAMPS {
        stamps.remove(0);
    }
    stamps.push(stamp);
}

impl Journal {
    /// Journal du fichier de verrou `file`, vide ou déjà commencé.
    pub(super) fn open(mut file: File, cancel: &AtomicBool) -> Result<Journal, Refusal> {
        let len = file.metadata()?.len();
        file.seek(SeekFrom::Start(0))?;
        let mut known: HashMap<LocalName, Vec<Stamp>> = HashMap::new();
        let mut at = 0u64;
        if len > 0 {
            let mut r = BufReader::with_capacity(64 << 10, (&file).take(MAX_BYTES));
            let mut first = vec![0; MAGIC.len()];
            match r.read_exact(&mut first) {
                Ok(()) if first == MAGIC => {}
                // Commencé, puis coupé.
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                    let mut got = Vec::new();
                    (&file).seek(SeekFrom::Start(0))?;
                    (&file).take(MAGIC.len() as u64).read_to_end(&mut got)?;
                    if !MAGIC.starts_with(&got) {
                        return Err(Refusal::Foreign);
                    }
                }
                Ok(()) => return Err(Refusal::Foreign),
                Err(e) => return Err(e.into()),
            }
            if first == MAGIC {
                at = MAGIC.len() as u64;
                let mut ticker = Ticker { n: 0, cancel };
                let mut text = Vec::new();
                loop {
                    if ticker.tick() {
                        return Err(Refusal::Cancelled);
                    }
                    text.clear();
                    let n = (&mut r).take(MAX_LINE).read_until(b'\n', &mut text)?;
                    if n == 0 {
                        break;
                    }
                    let whole = text.pop_if(|b| *b == b'\n').is_some();
                    if !whole && (n as u64) < MAX_LINE {
                        // Coupée par un arrêt brutal, ou par la borne de lecture.
                        break;
                    }
                    at += n as u64;
                    if whole
                        && let Some((name, stamp)) = line(&text)
                        && (known.len() < MAX_NAMES || known.contains_key(&name))
                    {
                        keep(known.entry(name).or_default(), stamp);
                    }
                }
            }
        }
        if len > MAX_BYTES {
            // Suite non lue : elle ne prouve rien, mais elle reste.
            at = len;
        } else if at < len {
            file.set_len(at)?;
        }
        let state = Mutex::new(State { at, known });
        Ok(Journal { file, state })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Note que le fichier `stamp` va prendre le nom `name`. Rend les octets écrits.
    pub(super) fn record(&self, name: &LocalName, stamp: Stamp) -> io::Result<u64> {
        let mut s = self.state();
        let mut text = if s.at == 0 {
            MAGIC.to_vec()
        } else {
            Vec::new()
        };
        let entry = format!("{}\t{}\t{}\n", name.as_str(), stamp.len, stamp.mtime_ns);
        text.extend_from_slice(entry.as_bytes());
        self.file.write_all_at(&text, s.at)?;
        let n = text.len() as u64;
        s.at += n;
        keep(s.known.entry(name.clone()).or_default(), stamp);
        Ok(n)
    }

    pub(super) fn file(&self) -> &File {
        &self.file
    }

    /// Octets du journal.
    pub(super) fn len(&self) -> u64 {
        self.state().at
    }

    /// Un fichier `stamp` a été écrit par la copie sous le nom `name`.
    pub(super) fn holds(&self, name: &LocalName, stamp: Stamp) -> bool {
        let s = self.state();
        s.known.get(name).is_some_and(|l| l.contains(&stamp))
    }

    /// La copie a écrit, ou voulu écrire, un fichier de ce nom.
    #[cfg(test)]
    pub(super) fn names(&self, name: &LocalName) -> bool {
        self.state().known.contains_key(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(path: &std::path::Path) -> Result<Journal, Refusal> {
        let file = File::options().read(true).write(true).open(path).unwrap();
        Journal::open(file, &AtomicBool::new(false))
    }

    fn name(s: &str) -> LocalName {
        LocalName::parse(s).unwrap()
    }

    /// Une fin coupée n'efface pas les preuves d'avant et n'en abîme pas de nouvelles.
    #[ma_trace::covers("COPY.SAFE.01")]
    #[test]
    fn a_torn_tail_is_dropped() {
        let path = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let (a, b) = (name("v1/seg-00001.ts"), name("master.m3u8"));
        let [one, two] = [1, 2].map(|len| Stamp {
            len,
            mtime_ns: 1_700_000_000_123_456_789,
        });
        let j = open(&path).unwrap();
        j.record(&a, one).unwrap();
        j.record(&a, two).unwrap();
        drop(j);
        let whole = std::fs::read(&path).unwrap();
        for cut in 0..whole.len() {
            std::fs::write(&path, &whole[..cut]).unwrap();
            let j = open(&path).unwrap();
            j.record(&b, one).unwrap();
            drop(j);
            let j = open(&path).unwrap();
            assert!(j.holds(&b, one), "{cut}");
            assert!(!j.holds(&a, two), "{cut}");
            let first = MAGIC.len() + (whole.len() - MAGIC.len()) / 2;
            assert_eq!(j.holds(&a, one), cut >= first, "{cut}");
        }
        std::fs::write(&path, &whole).unwrap();
        let j = open(&path).unwrap();
        assert!(j.holds(&a, one) && j.holds(&a, two) && !j.names(&b));
    }

    /// Lignes sans fin pour un même nom : seules les dernières sont gardées, à la lecture comme ensuite.
    #[ma_trace::covers("COPY.SAFE.01")]
    #[test]
    fn only_the_last_stamps_of_a_name_are_kept() {
        let path = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let mut text = MAGIC.to_vec();
        for k in 1..=1000 {
            text.extend(format!("index.m3u8\t{k}\t7\n").bytes());
        }
        std::fs::write(&path, text).unwrap();
        let n = name("index.m3u8");
        let holds = |j: &Journal, len| j.holds(&n, Stamp { len, mtime_ns: 7 });
        let j = open(&path).unwrap();
        for k in 1..=1000 {
            assert_eq!(holds(&j, k), k > 996, "{k}");
        }
        // Relue, une preuve ancienne redevient récente.
        let stamp = |len| Stamp { len, mtime_ns: 7 };
        j.record(&n, stamp(997)).unwrap();
        j.record(&n, stamp(1)).unwrap();
        for j in [&j, &open(&path).unwrap()] {
            let kept: Vec<u64> = (1..=1000).filter(|&k| holds(j, k)).collect();
            assert_eq!(kept, [1, 997, 999, 1000]);
        }
    }

    /// Le fichier d'un autre programme n'est pas complété ; des lignes hostiles ne prouvent rien.
    #[ma_trace::covers("COPY.SAFE.01")]
    #[test]
    fn a_foreign_file_is_not_a_journal() {
        let path = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        for text in [
            "autre",
            "x",
            "media-analyzer journal 2\nmaster.m3u8\t1\t1\n",
        ] {
            std::fs::write(&path, text).unwrap();
            assert!(matches!(open(&path), Err(Refusal::Foreign)), "{text}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        }
        let long = "a".repeat(10_000);
        let bad = format!("../x\t1\t1\n\n\t\t\n{long}\nmaster.m3u8\t-1\t1\nmaster.m3u8\t1\t1\t1\n");
        std::fs::write(
            &path,
            [MAGIC, bad.as_bytes(), b"index.m3u8\t1\t1\n"].concat(),
        )
        .unwrap();
        let j = open(&path).unwrap();
        assert!(!j.names(&name("master.m3u8")));
        assert!(j.names(&name("index.m3u8")));
    }
}
