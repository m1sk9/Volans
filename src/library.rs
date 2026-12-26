use crate::media::{self, FileKind, ImageKind};
use crate::scan::{self, Scan};
use crate::store::{self, Store};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Seek};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    pub works: usize,
    pub issues: usize,
    pub deferred: usize,
    pub pdfs: usize,
    pub changed: bool,
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Store(store::Error),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<store::Error> for Error {
    fn from(error: store::Error) -> Self {
        Self::Store(error)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "io: {error}"),
            Self::Store(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

pub struct Library {
    root: PathBuf,
    store: Mutex<Store>,
    summary: Mutex<Summary>,
    scanning: Mutex<()>,
}

impl Library {
    pub fn new(root: PathBuf, store: Store) -> Self {
        Self {
            root,
            store: Mutex::new(store),
            summary: Mutex::default(),
            scanning: Mutex::default(),
        }
    }

    pub fn store(&self) -> MutexGuard<'_, Store> {
        lock(&self.store)
    }

    pub fn summary(&self) -> Summary {
        *lock(&self.summary)
    }

    pub fn rescan(&self) -> Result<Summary, Error> {
        self.rescan_at(SystemTime::now())
    }

    pub fn rescan_at(&self, now: SystemTime) -> Result<Summary, Error> {
        let _one_at_a_time = lock(&self.scanning);
        let known = self.store().known_pages()?;
        let scan: Scan = scan::scan(&self.root, &known, now)?;
        let changed = self.store().apply_scan(&scan, unix_seconds(now))?;
        let summary = Summary {
            works: scan.works.len(),
            issues: scan.issues.len(),
            deferred: scan.deferred.len(),
            pdfs: scan.pdf_count,
            changed,
        };
        *lock(&self.summary) = summary;
        Ok(summary)
    }

    pub fn read_page(&self, id: &str, number: u32) -> Result<Option<(ImageKind, Vec<u8>)>, Error> {
        let Some(page) = self.store().page(id, number)? else {
            return Ok(None);
        };
        let Some(path) = resolve(&self.root, &[&page.work_path, &page.name])? else {
            return Ok(None);
        };
        let mut file = File::open(path)?;
        // The file may have been replaced since the scan, so the type is judged
        // again on the very handle that is sent.
        if media::detect_reader(&mut file)? != FileKind::Image(page.kind) {
            return Ok(None);
        }
        file.rewind()?;
        let mut body = Vec::new();
        file.take(media::MAX_IMAGE_BYTES + 1)
            .read_to_end(&mut body)?;
        if body.len() as u64 > media::MAX_IMAGE_BYTES {
            return Ok(None);
        }
        Ok(Some((page.kind, body)))
    }
}

/// Joins stored relative paths to the root, refusing anything that leaves it or
/// passes through a symlink.
///
/// Not `canonicalize`: it may spell a name differently from the directory
/// listing, so comparing its result would reject valid files.
fn resolve(root: &Path, relative: &[&[u8]]) -> io::Result<Option<PathBuf>> {
    let mut path = root.to_owned();
    let mut is_file = false;
    for part in relative {
        for component in Path::new(OsStr::from_bytes(part)).components() {
            let Component::Normal(name) = component else {
                return Ok(None);
            };
            path.push(name);
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error),
            };
            if metadata.is_symlink() {
                return Ok(None);
            }
            is_file = metadata.is_file();
        }
    }
    Ok(is_file.then_some(path))
}

pub fn unix_seconds(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|age| i64::try_from(age.as_secs()).ok())
        .unwrap_or(0)
}

// SQLite rolls an unfinished transaction back, so a panic elsewhere does not
// leave state that would justify refusing every later request.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use tempfile::TempDir;

    #[test]
    fn resolve_accepts_files_below_the_root() {
        let root = TempDir::new().unwrap();
        fs::create_dir(root.path().join("か\u{3099}")).unwrap();
        fs::write(root.path().join("か\u{3099}/1.png"), b"x").unwrap();

        let path = resolve(root.path(), &["か\u{3099}".as_bytes(), b"1.png"]).unwrap();

        assert_eq!(path, Some(root.path().join("か\u{3099}/1.png")));
    }

    #[test]
    fn resolve_refuses_to_leave_the_root() {
        let root = TempDir::new().unwrap();
        for part in [b"../etc".as_slice(), b"/etc/hosts", b"a/../../b"] {
            fs::create_dir_all(root.path().join("a")).unwrap();
            assert_eq!(resolve(root.path(), &[part]).unwrap(), None);
        }
    }

    #[test]
    fn resolve_refuses_symlinks_folders_and_missing_files() {
        let root = TempDir::new().unwrap();
        fs::create_dir(root.path().join("real")).unwrap();
        fs::write(root.path().join("real/1.png"), b"x").unwrap();
        symlink(root.path().join("real"), root.path().join("link")).unwrap();
        symlink("1.png", root.path().join("real/2.png")).unwrap();

        for parts in [
            [b"link".as_slice(), b"1.png"],
            [b"real", b"2.png"],
            [b"real", b"3.png"],
            [b"real", b""],
        ] {
            assert_eq!(resolve(root.path(), &parts).unwrap(), None);
        }
    }
}
