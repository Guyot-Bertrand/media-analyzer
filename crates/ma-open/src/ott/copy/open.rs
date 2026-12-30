//! Ouverture d'une copie locale par sa table (M8g, `COPY.OPEN.01`, `COPY.TABLE.01`) : l'analyse lit
//! les manifestes **reçus** (`origine/`), sous leurs adresses d'origine, et [`CopyResolver`] traduit
//! chaque adresse en fichier par la table. Le manifeste réécrit ne sert qu'à désigner la copie.
//!
//! Une adresse que la table ne cite pas est « non copiée », sans requête ; seule une ligne
//! `distant` va en ligne. Table et dossier ne sont pas sûrs : tout se lit par [`CopyDir`], qui ne
//! suit aucun lien.

use std::collections::HashMap;
use std::collections::hash_map::Entry as Slot;
use std::io::{self, BufReader, Read as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ma_io::{
    Cancel, FileSource, IoError, Locality, NetErrorKind, NotCopied, ReadAt, Source, SourceImpl,
};
use url::Url;

use super::dir::{CopyDir, DirError};
use super::names::LocalName;
use super::table::{self, Entry, Head, ManifestLine, Read, TABLE, TableFault, Why};
use crate::ott::{DashClock, MAX_MPD_BYTES, MpdTime, shown_url};
use crate::registry::{Location, OpenError, RangeBody, ReadIf, Resolver, SizedHead};

/// Copie locale ouverte.
pub struct LocalCopy {
    pub dir: CopyDir,
    pub head: Head,
    /// Fichier par lequel la copie est ouverte (manifeste réécrit, ou original).
    path: PathBuf,
    /// Rang de son manifeste dans [`Head::manifests`].
    opened: usize,
    /// Lignes de la table, et leur rang par adresse sans fragment ; la première l'emporte.
    entries: Vec<Entry>,
    index: HashMap<String, Row>,
}

#[derive(Clone, Copy)]
enum Row {
    Manifest(usize),
    Entry(usize),
}

/// Ce que [`find`] dit d'un fichier.
#[derive(Debug)]
pub enum Found {
    /// Manifeste ordinaire : aucune table ne le cite.
    Ordinary,
    Copy(Arc<LocalCopy>),
}

/// Ce que la copie a d'une adresse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State<'a> {
    /// Son fichier, et la taille qu'il doit avoir ; `None` : elle ne fait pas foi (table
    /// `en-cours`, manifeste).
    Local(&'a LocalName, Option<u64>),
    Absent(&'a Why),
    /// Laissée en ligne : la seule qui se demande au serveur.
    Remote,
    /// Pas de ligne dans la table, ou pas encore reçue.
    NotCopied(NotCopied),
}

/// Manifeste reçu : ses octets, son adresse demandée et finale.
pub type Received = (Vec<u8>, Url, Url);

/// Adresse telle que comparée : sans fragment.
fn key(url: &Url) -> String {
    url[..url::Position::AfterQuery].to_owned()
}

/// Lecteur qui garde l'erreur du disque : [`table::read`] ne rend que des défauts de forme.
struct Kept<R> {
    inner: R,
    error: Option<io::Error>,
}

impl<R: io::Read> io::Read for Kept<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf).inspect_err(|e| {
            if e.kind() != io::ErrorKind::Interrupted {
                self.error.get_or_insert_with(|| {
                    e.raw_os_error()
                        .map_or(e.kind().into(), io::Error::from_raw_os_error)
                });
            }
        })
    }
}

/// [`table::read`], une erreur de lecture rendue comme telle.
fn read_table(r: impl io::Read) -> io::Result<Read<table::Table>> {
    let mut r = BufReader::with_capacity(
        1 << 16,
        Kept {
            inner: r,
            error: None,
        },
    );
    let read = table::read(&mut r);
    r.into_inner().error.map_or(Ok(read), Err)
}

/// Copie dont `path` est un manifeste (racine, playlist réécrite, ou original sous `origine/`) : la
/// table est cherchée dans son dossier, puis un étage plus haut. Un manifeste que la table ne cite
/// pas est ordinaire.
///
/// # Errors
/// [`OpenError::CopyTable`] : table refusée, qui ne se lit pas, ou qui est un lien dans le dossier
/// même du manifeste.
pub fn find(path: &Path) -> Result<Found, OpenError> {
    let mut rel = String::new();
    let whole = std::path::absolute(path).map_err(|e| io_failed(DirError::Io(e)))?;
    let mut at = whole.as_path();
    for own in [true, false] {
        let (Some(name), Some(folder)) = (at.file_name().and_then(|n| n.to_str()), at.parent())
        else {
            break;
        };
        rel = if rel.is_empty() {
            name.to_owned()
        } else {
            format!("{name}/{rel}")
        };
        at = folder;
        // Un nom que la table ne pourrait pas citer : elle n'est pas pour lui.
        let Some(name) = LocalName::parse(&rel) else {
            continue;
        };
        if let Some(copy) = find_in(folder, &name, path, own)? {
            return Ok(Found::Copy(Arc::new(copy)));
        }
    }
    Ok(Found::Ordinary)
}

/// Copie du dossier `folder` (`own` : celui du manifeste) si sa table cite le manifeste `name`.
fn find_in(
    folder: &Path,
    name: &LocalName,
    path: &Path,
    own: bool,
) -> Result<Option<LocalCopy>, OpenError> {
    // Rien de ce nom : le dossier n'a pas à être lisible.
    match std::fs::symlink_metadata(folder.join(TABLE)) {
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(None);
        }
        Ok(_) | Err(_) => {}
    }
    // Le dossier lui-même peut être atteint par un lien : c'est l'utilisateur qui l'a désigné.
    let dir = std::fs::canonicalize(folder)
        .map_err(DirError::Io)
        .and_then(|d| CopyDir::open(&d))
        .map_err(table_failed)?;
    let file = match dir.read_table() {
        Ok(f) => f,
        // Le lien d'un autre, dans le dossier parent, ne dit rien de ce manifeste.
        Err(DirError::Link { .. }) if !own => return Ok(None),
        Err(DirError::Link { .. }) => return Err(OpenError::CopyTable(TableFault::Link)),
        // Un dossier de ce nom, ou plus rien.
        Err(DirError::Occupied { .. }) => return Ok(None),
        Err(DirError::Io(e)) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(table_failed(e)),
    };
    let table = match read_table(file).map_err(|e| table_failed(DirError::Io(e)))? {
        Read::NotATable => return Ok(None),
        Read::Bad(fault) => return Err(OpenError::CopyTable(fault)),
        Read::Good(table) => table,
    };
    // Fichier d'un autre programme à la place du manifeste : ordinaire.
    let is_foreign = |e: &Entry| matches!(e, Entry::Foreign { local } if local == name);
    if table.entries.iter().any(is_foreign) {
        return Ok(None);
    }
    let cited = |m: &ManifestLine| m.local == *name || m.original == *name;
    let Some(opened) = table.head.manifests.iter().position(cited) else {
        return Ok(None);
    };
    Ok(Some(LocalCopy::new(dir, table, path.to_owned(), opened)))
}

/// La table est là, mais le disque ne la rend pas.
fn table_failed(e: DirError) -> OpenError {
    let kind = match e {
        DirError::Io(e) => e.kind(),
        _ => io::ErrorKind::CrossesDevices,
    };
    OpenError::CopyTable(TableFault::Io(kind))
}

/// Erreur du disque telle quelle.
fn io_failed(e: DirError) -> OpenError {
    let e = match e {
        DirError::Io(e) => e,
        // Un montage, seul autre cas après ceux de l'appelant.
        _ => io::ErrorKind::CrossesDevices.into(),
    };
    match e.kind() {
        io::ErrorKind::PermissionDenied => OpenError::AccessDenied,
        _ => OpenError::Io(IoError::Os(e)),
    }
}

impl LocalCopy {
    fn new(dir: CopyDir, table: table::Table, path: PathBuf, opened: usize) -> LocalCopy {
        let table::Table { head, entries } = table;
        let mut index = HashMap::with_capacity(head.manifests.len() + entries.len());
        let manifests = head.manifests.iter().enumerate();
        let manifests = manifests.map(|(i, m)| (&m.url, Row::Manifest(i)));
        let resources = entries.iter().enumerate().filter_map(|(i, e)| match e {
            Entry::Copied { url, .. }
            | Entry::Absent { url, .. }
            | Entry::Remote { url }
            | Entry::Uncopiable { url }
            | Entry::Expected { url, .. } => Some((url, Row::Entry(i))),
            Entry::Foreign { .. } => None,
        });
        for (url, row) in manifests.chain(resources) {
            if let Slot::Vacant(slot) = index.entry(key(url)) {
                slot.insert(row);
            }
        }
        LocalCopy {
            dir,
            head,
            path,
            opened,
            entries,
            index,
        }
    }

    /// Chemins de tout ce que la copie a pu écrire : table, verrou, manifestes réécrits et reçus, ressources.
    /// Un fichier étranger n'en est pas.
    pub(crate) fn files(&self) -> impl Iterator<Item = PathBuf> + '_ {
        let manifests = self.head.manifests.iter();
        let manifests = manifests.flat_map(|m| [&m.local, &m.original]);
        let resources = self.entries.iter().filter_map(|e| match e {
            Entry::Copied { local, .. } | Entry::Expected { local, .. } => Some(local),
            Entry::Absent { .. }
            | Entry::Remote { .. }
            | Entry::Uncopiable { .. }
            | Entry::Foreign { .. } => None,
        });
        let names = manifests.chain(resources).map(LocalName::as_str);
        let names = std::iter::once(TABLE).chain(names);
        let names = names.map(|n| self.dir.shown().join(n));
        std::iter::once(self.dir.lock_path()).chain(names)
    }

    fn row(&self, u: &Url) -> Option<Row> {
        self.index.get(&key(u)).copied()
    }

    /// État de l'adresse `u`. Table `en-cours` : un fichier attendu mais présent fait foi ; un fichier
    /// `copie` doit avoir la taille notée, sinon il est abîmé, ou remplacé avant un arrêt brutal.
    #[must_use]
    pub fn state(&self, u: &Url) -> State<'_> {
        match self.row(u) {
            None => State::NotCopied(NotCopied::Unlisted),
            Some(Row::Manifest(i)) => State::Local(&self.head.manifests[i].original, None),
            Some(Row::Entry(i)) => match &self.entries[i] {
                Entry::Copied { local, len, .. } if self.head.done => {
                    State::Local(local, Some(*len))
                }
                Entry::Absent { why, .. } => State::Absent(why),
                Entry::Remote { .. } => State::Remote,
                Entry::Uncopiable { .. } => State::NotCopied(NotCopied::Uncopiable),
                // Sans adresse : jamais trouvée par elle.
                Entry::Foreign { .. } => State::NotCopied(NotCopied::Unlisted),
                e @ (Entry::Copied { local, .. } | Entry::Expected { local, .. }) => {
                    let len = match e {
                        Entry::Copied { len, .. } => Some(*len),
                        _ => None,
                    };
                    match self.dir.read(local) {
                        Err(DirError::Io(e)) if e.kind() == io::ErrorKind::NotFound => {
                            State::NotCopied(NotCopied::Pending)
                        }
                        _ => State::Local(local, len),
                    }
                }
            },
        }
    }

    /// La table laisse `u` en ligne ([`State::Remote`]), sans toucher au disque.
    pub(crate) fn is_remote(&self, u: &Url) -> bool {
        matches!(self.row(u), Some(Row::Entry(i)) if matches!(self.entries[i], Entry::Remote { .. }))
    }

    /// La copie n'a pas `u`, et aucune erreur du réseau ne le dit : pourquoi.
    pub(crate) fn lacks(&self, u: &Url) -> Option<NotCopied> {
        match self.state(u) {
            State::NotCopied(why) => Some(why),
            State::Absent(why) => match why {
                Why::Net(_) => None,
                Why::NotMedia => Some(NotCopied::NotMedia),
                Why::Unreadable => Some(NotCopied::Unreadable),
                Why::Place => Some(NotCopied::Place),
                // Jamais demandé : la playlist le déclare absent.
                Why::Gap => Some(NotCopied::Unlisted),
            },
            State::Local(..) | State::Remote => None,
        }
    }

    /// La copie n'a pas le contenu de `u`, quelle qu'en soit la cause.
    pub(crate) fn is_without(&self, u: &Url) -> bool {
        matches!(self.state(u), State::NotCopied(_) | State::Absent(_))
    }

    /// Manifeste reçu `m` (nom réécrit ou original) : ses octets, son adresse demandée et finale.
    ///
    /// # Errors
    /// `CopyTable(Fingerprint)` : l'original manque, est un lien, ou n'a plus son empreinte ;
    /// `NotFound` : `m` n'est pas un manifeste de la copie ; `AccessDenied` ou `Io` : lecture.
    pub fn original(&self, m: &LocalName) -> Result<Received, OpenError> {
        let cited = |l: &&ManifestLine| l.local == *m || l.original == *m;
        let line = self.head.manifests.iter().find(cited);
        self.read_original(line.ok_or(OpenError::NotFound)?)
    }

    fn read_original(&self, line: &ManifestLine) -> Result<Received, OpenError> {
        let altered = || OpenError::CopyTable(TableFault::Fingerprint);
        let file = match self.dir.read(&line.original) {
            Ok(f) => f,
            Err(DirError::Io(e)) if e.kind() != io::ErrorKind::NotFound => {
                return Err(io_failed(DirError::Io(e)));
            }
            Err(_) => return Err(altered()),
        };
        // Rien de plus long n'a pu être reçu.
        let max = ma_net::MAX_TEXT_BYTES.max(MAX_MPD_BYTES);
        let mut bytes = Vec::new();
        file.take(max + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| io_failed(DirError::Io(e)))?;
        if bytes.len() as u64 > max || table::fingerprint(&bytes) != line.sha256 {
            return Err(altered());
        }
        Ok((bytes, line.url.clone(), line.last.clone()))
    }

    /// Manifeste reçu que désigne `loc` (le fichier ouvert, ou l'adresse d'un manifeste de la
    /// copie), comme [`LocalCopy::original`] ; `None` : `loc` n'en est pas un.
    pub(crate) fn manifest(&self, loc: &Location) -> Option<Result<Received, OpenError>> {
        let i = match loc {
            Location::File(p) if *p == self.path => self.opened,
            Location::Url(u) => match self.row(u)? {
                Row::Manifest(i) => i,
                Row::Entry(_) => return None,
            },
            _ => return None,
        };
        Some(self.read_original(&self.head.manifests[i]))
    }

    /// Chemin du fichier de `u`, pour la localité et les textes ; jamais pour ouvrir.
    #[must_use]
    pub fn shown_path(&self, u: &Url) -> Option<PathBuf> {
        let name = match self.row(u)? {
            Row::Manifest(i) => &self.head.manifests[i].original,
            Row::Entry(i) => match &self.entries[i] {
                Entry::Copied { local, .. } | Entry::Expected { local, .. } => local,
                Entry::Absent { .. }
                | Entry::Uncopiable { .. }
                | Entry::Foreign { .. }
                | Entry::Remote { .. } => return None,
            },
        };
        Some(self.dir.shown().join(name.as_str()))
    }
}

/// Heure de la copie : celle des fenêtres d'un MPD dynamique.
impl DashClock for Head {
    fn now(&self) -> MpdTime {
        self.at
    }
}

impl std::fmt::Debug for LocalCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalCopy")
            .field("path", &self.path)
            .field("head", &self.head)
            .field("entries", &self.entries.len())
            .finish_non_exhaustive()
    }
}

/// Fichier d'une copie ouvert : un échec de sa lecture accuse la copie, jamais un serveur.
struct CopyFile<S> {
    inner: S,
    url: String,
}

impl<S> CopyFile<S> {
    fn blame(&self, e: IoError) -> IoError {
        match e {
            IoError::Os(_) | IoError::Truncated { .. } | IoError::Modified => IoError::Net {
                kind: NetErrorKind::CopyAltered,
                url: self.url.clone(),
            },
            e @ (IoError::Net { .. } | IoError::InvalidData(_)) => e,
        }
    }
}

impl<S> std::fmt::Debug for CopyFile<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("CopyFile")
            .field(&ma_core::mask_userinfo(&self.url))
            .finish()
    }
}

impl<S: ReadAt> ReadAt for CopyFile<S> {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        self.inner.read_at(offset, buf).map_err(|e| self.blame(e))
    }
}

impl SourceImpl for CopyFile<FileSource> {
    fn check_unchanged(&self) -> Result<(), IoError> {
        self.inner.check_unchanged().map_err(|e| self.blame(e))
    }

    fn locality(&self) -> Locality {
        self.inner.locality()
    }
}

/// Fichiers d'une copie, sans aucune requête.
struct CopyFiles(Arc<LocalCopy>);

impl CopyFiles {
    /// Fichier `name`, de taille `len` si elle fait foi ; tout écart accuse la copie.
    fn file(&self, name: &LocalName, len: Option<u64>, url: &str) -> Option<Source> {
        let file = self.0.dir.read(name).ok()?;
        let shown = self.0.dir.shown().join(name.as_str());
        let inner = FileSource::from_file(file, &shown).ok()?;
        let url = url.to_owned();
        len.is_none_or(|n| n == inner.len())
            .then(|| Source::Http(Arc::new(CopyFile { inner, url })))
    }
}

impl Resolver for CopyFiles {
    fn open(&self, loc: &Location) -> Result<Source, IoError> {
        let copy = &self.0;
        let (state, url) = match loc {
            Location::Url(u) => (copy.state(u), shown_url(u)),
            // Le fichier ouvert désigne son manifeste d'origine ; aucun autre ne se lit.
            Location::File(p) if *p == copy.path => {
                let line = &copy.head.manifests[copy.opened];
                (State::Local(&line.original, None), shown_url(&line.url))
            }
            Location::File(p) => {
                return Err(IoError::Net {
                    kind: NetErrorKind::Refused,
                    url: p.display().to_string(),
                });
            }
            Location::Variant { .. } => {
                return Err(IoError::InvalidData(crate::ott::LOCATION_VARIANT));
            }
        };
        let lacking = match loc {
            Location::Url(u) => copy.lacks(u),
            _ => None,
        };
        let kind = match state {
            State::Local(name, len) => match self.file(name, len, &url) {
                Some(source) => return Ok(source),
                None => NetErrorKind::CopyAltered,
            },
            State::Absent(Why::Net(kind)) => kind.clone(),
            State::Absent(_) | State::NotCopied(_) => {
                NetErrorKind::NotCopied(lacking.unwrap_or(NotCopied::Unlisted))
            }
            // Pas du HTTP(S) : une table trafiquée, qui ne fait rien lire.
            State::Remote => NetErrorKind::Refused,
        };
        Err(IoError::Net { kind, url })
    }
}

/// Résolveur d'une copie : chaque adresse par la table, une ligne `distant` seule par `remote`, et
/// seulement en HTTP(S) : une table trafiquée peut dire `distant` une adresse `file:`.
pub struct CopyResolver {
    files: Arc<CopyFiles>,
    remote: Arc<dyn Resolver>,
}

impl CopyResolver {
    /// `remote` : [`crate::ott::NetResolver::remote`], qui ne lit aucun fichier local.
    #[must_use]
    pub fn new(copy: Arc<LocalCopy>, remote: crate::ott::NetResolver) -> CopyResolver {
        CopyResolver {
            files: Arc::new(CopyFiles(copy)),
            remote: Arc::new(remote),
        }
    }

    /// Qui répond pour `loc`.
    fn by(&self, loc: &Location) -> &dyn Resolver {
        match loc {
            Location::Url(u)
                if matches!(u.scheme(), "http" | "https") && self.files.0.is_remote(u) =>
            {
                self.remote.as_ref()
            }
            _ => self.files.as_ref(),
        }
    }
}

impl Resolver for CopyResolver {
    fn local_copy(&self) -> Option<&Arc<LocalCopy>> {
        Some(&self.files.0)
    }

    fn stoppable(&self, stop: Arc<dyn Cancel>) -> Option<Arc<dyn Resolver>> {
        Some(Arc::new(CopyResolver {
            files: Arc::clone(&self.files),
            remote: self.remote.stoppable(stop)?,
        }))
    }

    /// Un chemin local ne vient que de la table.
    fn allows_local_files(&self) -> bool {
        false
    }

    fn open(&self, loc: &Location) -> Result<Source, IoError> {
        self.by(loc).open(loc)
    }

    fn read_known(
        &self,
        loc: &Location,
        range: std::ops::Range<u64>,
        whole: bool,
    ) -> Result<Vec<u8>, IoError> {
        self.by(loc).read_known(loc, range, whole)
    }

    fn exists(&self, loc: &Location) -> Result<bool, IoError> {
        self.by(loc).exists(loc)
    }

    fn read_capped(&self, loc: &Location, max: u64) -> Result<Vec<u8>, IoError> {
        self.by(loc).read_capped(loc, max)
    }

    fn probe_size(&self, loc: &Location) -> Result<Option<u64>, IoError> {
        self.by(loc).probe_size(loc)
    }

    fn read_head(&self, loc: &Location, range: std::ops::Range<u64>) -> Result<Vec<u8>, IoError> {
        self.by(loc).read_head(loc, range)
    }

    fn read_if(&self, loc: &Location, max: u64, want: ma_net::Want) -> Result<ReadIf, IoError> {
        self.by(loc).read_if(loc, max, want)
    }

    fn read_range(
        &self,
        loc: &Location,
        range: std::ops::Range<u64>,
    ) -> Result<RangeBody, IoError> {
        self.by(loc).read_range(loc, range)
    }

    fn read_sized(
        &self,
        loc: &Location,
        range: std::ops::Range<u64>,
    ) -> Result<SizedHead, IoError> {
        self.by(loc).read_sized(loc, range)
    }
}

#[cfg(test)]
mod tests {
    use ma_trace::covers;

    use super::*;

    /// Disque en panne après `ok` octets.
    struct Failing(&'static [u8]);

    impl io::Read for Failing {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            match self.0.read(buf)? {
                0 => Err(io::Error::from_raw_os_error(5)),
                n => Ok(n),
            }
        }
    }

    /// Une erreur du disque n'est ni « pas une table », ni une ligne illisible.
    #[covers("COPY.TABLE.01")]
    #[test]
    fn disk_error_is_said() {
        for start in ["", "media-analyzer correspondance 1\netat\tfin"] {
            let e = read_table(Failing(start.as_bytes())).unwrap_err();
            assert_eq!(e.raw_os_error(), Some(5), "{start}");
        }
        assert_eq!(read_table(&b"du texte\n"[..]).unwrap(), Read::NotATable);
        let e = table_failed(DirError::Io(io::Error::from_raw_os_error(5)));
        assert_eq!(e.message_id(), "open-copy-table");
    }

    /// Source dont chaque lecture échoue.
    struct Broken(fn() -> IoError);

    impl ReadAt for Broken {
        fn len(&self) -> u64 {
            188
        }

        fn read_at(&self, _: u64, _: &mut [u8]) -> Result<usize, IoError> {
            Err((self.0)())
        }
    }

    /// Un échec du disque pendant une lecture accuse la copie, pas un serveur.
    #[covers("COPY.OPEN.01")]
    #[test]
    fn failed_read_blames_the_copy() {
        let os = || IoError::Os(io::Error::from_raw_os_error(5));
        let cut = || IoError::Truncated {
            expected_len: 2,
            actual_len: 1,
        };
        for e in [os, cut, || IoError::Modified] {
            let file = CopyFile {
                inner: Broken(e),
                url: "http://demo:motdepasse@exemple.invalid/1.ts".to_owned(),
            };
            let shown = format!("{file:?}");
            assert!(!shown.contains("motdepasse"), "{shown}");
            let e = file.read_at(0, &mut [0; 188]).unwrap_err();
            assert_eq!(crate::ott::hls::net_kind(&e), NetErrorKind::CopyAltered);
        }
    }
}
