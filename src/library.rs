use crate::author::{self, Author, Key};
use crate::media::{self, FileKind, ImageKind};
use crate::natural::NaturalKey;
use crate::scan::{self, Page, Pdf, Scan};
use crate::search::{self, Hits};
use crate::store::{self, Changed, Entry, Scope, Store};
use crate::thumb::{self, Size};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Cursor, Read, Seek, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    pub works: usize,
    pub issues: usize,
    pub deferred: usize,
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

#[derive(Debug, PartialEq, Eq)]
pub enum Thumbnail {
    Ready(Vec<u8>),
    /// Not made yet. Making it takes this share of `THUMBNAIL_SHARES`.
    Absent(u32),
    /// The work is unknown, or its cover cannot be decoded.
    Unavailable,
}

/// What became of a cover sent by a browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drawn {
    /// Stored now, or there was one already.
    Kept,
    /// There is no such PDF.
    UnknownWork,
    /// The PDF is not the one that was drawn any more.
    Outdated,
    /// Not a picture that can be a cover.
    Refused,
}

/// How much thumbnail work may run at once. An ordinary page takes one share
/// and a large picture all of them, which bounds the memory.
pub const THUMBNAIL_SHARES: u32 = 4;

/// Not `thumb::MAX_PIXELS` divided by the shares: a progressive JPEG can take
/// 9 bytes per pixel while it is decoded, or 11 in CMYK, so four of 20 million
/// would need 720 MB or more. Not less either: an A4 page scanned at 300 dpi has
/// 8.7 million pixels, and should not take two shares.
const PIXELS_PER_SHARE: u64 = 9_000_000;

const THUMBNAILS: &str = "thumbs";
const AUTHORS_KEY: &str = "authors.key";
const UNFINISHED: &str = "tmp";

pub struct Library {
    root: PathBuf,
    thumbnails: PathBuf,
    unfinished: AtomicU64,
    authors_key: Key,
    index: Mutex<Option<search::Index>>,
    /// The sizes of the covers of PDFs by the names of their files, or `None` for
    /// a PDF that cannot be drawn. Only what is stored, so that a list does not
    /// read all of them each time.
    drawn: Mutex<HashMap<String, Option<Size>>>,
    store: Mutex<Store>,
    summary: Mutex<Summary>,
    /// What the last scan skipped because it may still be copying.
    deferred: Mutex<Vec<Vec<u8>>>,
    scanning: Mutex<()>,
}

impl Library {
    /// Opens the library at `root`, keeping its state in `data`.
    pub fn open(root: PathBuf, data: &Path) -> Result<Self, Error> {
        let store = Store::open(&data.join("volans.db"))?;
        let thumbnails = data.join(THUMBNAILS);
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&thumbnails)?;
        // Only here: later, an unfinished file may be one still being written.
        remove_thumbnails(&thumbnails, |name| name.ends_with(UNFINISHED))?;
        Ok(Self {
            root,
            thumbnails,
            unfinished: AtomicU64::default(),
            authors_key: Key::open(&data.join(AUTHORS_KEY))?,
            index: Mutex::default(),
            drawn: Mutex::default(),
            store: Mutex::new(store),
            summary: Mutex::default(),
            deferred: Mutex::default(),
            scanning: Mutex::default(),
        })
    }

    pub fn store(&self) -> MutexGuard<'_, Store> {
        lock(&self.store)
    }

    pub fn summary(&self) -> Summary {
        *lock(&self.summary)
    }

    /// How much the last scan skipped because it may still be copying.
    pub fn deferred(&self, scope: Scope) -> Result<usize, Error> {
        let deferred = lock(&self.deferred).clone();
        Ok(self.store().count_within(scope, &deferred)?)
    }

    /// The works in the library, in no order.
    pub fn entries(&self, scope: Scope) -> Result<Vec<Entry>, Error> {
        let (mut entries, pdfs) = {
            let store = self.store();
            (store.entries(scope)?, store.pdfs()?)
        };
        let pdfs: HashMap<_, _> = pdfs.into_iter().collect();
        let mut drawn = lock(&self.drawn);
        for entry in &mut entries {
            if let Some(pdf) = pdfs.get(&entry.id) {
                let version = pdf_version(pdf);
                match self.find_drawn(&mut drawn, &thumbnail_name(&entry.id, &version)) {
                    Some(size) => entry.cover = size,
                    None => entry.undrawn = Some(version),
                }
            }
        }
        Ok(entries)
    }

    /// The works in the library, in the order of the list.
    pub fn works(&self, scope: Scope) -> Result<Vec<Entry>, Error> {
        let mut works = self.entries(scope)?;
        works
            .sort_by_cached_key(|work| (NaturalKey::new(work.title.as_bytes()), work.path.clone()));
        Ok(works)
    }

    /// The hidden ones include the folders without works: nobody could show them
    /// again otherwise, and they would hide what is added to them later.
    pub fn authors(&self, scope: Scope) -> Result<Vec<Author>, Error> {
        let folders = match scope {
            Scope::Hidden => self.store().hidden_folders()?,
            Scope::Shown | Scope::All => Vec::new(),
        };
        Ok(author::group(
            &self.authors_key,
            self.works(scope)?,
            folders,
        ))
    }

    /// Hides or shows an author with every work, or takes `back` what that did
    /// by returning to `hidden`. `None` when there is no such author.
    pub fn set_author_hidden(
        &self,
        id: &str,
        hidden: bool,
        back: Option<&Changed>,
    ) -> Result<Option<Changed>, Error> {
        // One lock for both, or a scan could rename the folder in between.
        let mut store = self.store();
        let folders = store.hidden_folders()?;
        let entries = store.entries(Scope::All)?;
        let names = entries
            .iter()
            .filter_map(|entry| author::name(&entry.path, entry.is_pdf))
            .chain(folders.iter().map(Vec::as_slice));
        let names: HashSet<_> = names.collect();
        let Some(name) = names
            .into_iter()
            .find(|name| self.authors_key.id(Some(name)) == id)
        else {
            return Ok(None);
        };
        Ok(Some(match back {
            Some(back) => {
                store.take_back(back, name, hidden)?;
                Changed::default()
            }
            None => store.set_folder_hidden(name, hidden)?,
        }))
    }

    /// Whether this is the ID shared by the works that are in no folder.
    pub fn is_no_author(&self, id: &str) -> bool {
        self.authors_key.id(None) == id
    }

    pub fn author_id(&self, path: &[u8], is_pdf: bool) -> String {
        self.authors_key.id(author::name(path, is_pdf))
    }

    pub fn rescan(&self) -> Result<Summary, Error> {
        self.rescan_at(SystemTime::now())
    }

    pub fn rescan_at(&self, now: SystemTime) -> Result<Summary, Error> {
        let _one_at_a_time = lock(&self.scanning);
        let previous = self.store().previous()?;
        let scan: Scan = scan::scan(&self.root, &previous, now)?;
        let changed = self.store().apply_scan(&scan, unix_seconds(now))?;
        let summary = Summary {
            works: scan.works.len(),
            issues: scan.issues.len(),
            deferred: scan.deferred.len(),
            changed,
        };
        *lock(&self.summary) = summary;
        *lock(&self.deferred) = scan.deferred;
        if changed {
            *lock(&self.index) = None;
        }
        self.forget_thumbnails()?;
        Ok(summary)
    }

    /// Removes thumbnails of works that are gone and of covers that changed.
    fn forget_thumbnails(&self) -> Result<(), Error> {
        let (covers, pdfs) = {
            let store = self.store();
            (store.covers()?, store.pdfs()?)
        };
        let covers = covers
            .iter()
            .map(|(id, page)| thumbnail_name(id, &page_version(page)));
        let pdfs = pdfs
            .iter()
            .map(|(id, pdf)| thumbnail_name(id, &pdf_version(pdf)));
        let wanted: HashSet<_> = covers.chain(pdfs).collect();
        // Without a file, too, so that a list asks again for a cover that was removed.
        lock(&self.drawn)
            .retain(|name, _| wanted.contains(name) && self.thumbnails.join(name).exists());
        remove_thumbnails(&self.thumbnails, |name| {
            !name.ends_with(UNFINISHED) && !wanted.contains(name)
        })?;
        Ok(())
    }

    /// Looks for a stored thumbnail without making one.
    pub fn thumbnail(&self, id: &str) -> Result<Thumbnail, Error> {
        let cover = self.store().cover(id)?;
        let Some((page, size)) = cover else {
            return self.drawn_thumbnail(id);
        };
        match fs::read(
            self.thumbnails
                .join(thumbnail_name(id, &page_version(&page))),
        ) {
            // An empty file marks a cover that could not be decoded, so that it
            // is not tried again each time the list is shown.
            Ok(body) if body.is_empty() => Ok(Thumbnail::Unavailable),
            Ok(body) => Ok(Thumbnail::Ready(body)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Thumbnail::Absent(shares(
                size.pixels(),
                page.size.unsigned_abs(),
            ))),
            Err(error) => Err(error.into()),
        }
    }

    fn drawn_thumbnail(&self, id: &str) -> Result<Thumbnail, Error> {
        let Some((_, pdf)) = self.store().pdf(id)? else {
            return Ok(Thumbnail::Unavailable);
        };
        let name = thumbnail_name(id, &pdf_version(&pdf));
        match fs::read(self.thumbnails.join(&name)) {
            Ok(body) if !body.is_empty() => Ok(Thumbnail::Ready(body)),
            Ok(_) => Ok(Thumbnail::Unavailable),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // Somebody emptied the folder, so the next list asks for it again.
                lock(&self.drawn).remove(&name);
                Ok(Thumbnail::Unavailable)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// `None` when nothing is stored, or nothing that can be shown.
    fn find_drawn(
        &self,
        drawn: &mut HashMap<String, Option<Size>>,
        name: &str,
    ) -> Option<Option<Size>> {
        if let Some(known) = drawn.get(name) {
            return Some(*known);
        }
        let file = File::open(self.thumbnails.join(name)).ok()?;
        let found = if file.metadata().ok()?.len() == 0 {
            None
        } else {
            Some(thumb::measure(ImageKind::Jpeg, file)?)
        };
        drawn.insert(name.to_owned(), found);
        Some(found)
    }

    /// Stores the cover of a PDF that a browser drew from this version of it.
    /// Without one, remembers that this version cannot be drawn.
    pub fn save_drawn(&self, id: &str, version: &str, body: Option<&[u8]>) -> Result<Drawn, Error> {
        let Some((_, pdf)) = self.store().pdf(id)? else {
            return Ok(Drawn::UnknownWork);
        };
        // The file too: since the scan the browser may have drawn a newer one.
        let is_current = version == pdf_version(&pdf)
            && match self.pdf_path(id)? {
                Some(path) => Pdf::from(&fs::metadata(path)?) == pdf,
                None => false,
            };
        if !is_current {
            return Ok(Drawn::Outdated);
        }
        let (body, size) = match body.map(thumb::render_drawn) {
            Some(Some((body, size))) => (body, Some(size)),
            Some(None) => return Ok(Drawn::Refused),
            None => (Vec::new(), None),
        };
        let name = thumbnail_name(id, version);
        // Held until the file is in place, so that a tab that failed cannot undo
        // the cover of another that did not.
        let mut drawn = lock(&self.drawn);
        let found = self.find_drawn(&mut drawn, &name);
        if found.is_some_and(|found| found.is_some() || size.is_none()) {
            return Ok(Drawn::Kept);
        }
        // Nobody would draw it again if a power cut left an empty file.
        self.store_thumbnail(&name, &body, File::sync_all)?;
        drawn.insert(name, size);
        Ok(Drawn::Kept)
    }

    /// Puts the file in place whole or not at all.
    fn store_thumbnail(
        &self,
        name: &str,
        body: &[u8],
        settle: impl FnOnce(&File) -> io::Result<()>,
    ) -> io::Result<()> {
        let unfinished = self.thumbnails.join(format!(
            "{}.{UNFINISHED}",
            self.unfinished.fetch_add(1, Ordering::Relaxed)
        ));
        let stored = File::create(&unfinished)
            .and_then(|mut file| {
                file.write_all(body)?;
                settle(&file)
            })
            .and_then(|()| fs::rename(&unfinished, self.thumbnails.join(name)));
        if stored.is_err() {
            // The disk may be full, and only the next start would remove it.
            let _ = fs::remove_file(&unfinished);
        }
        stored
    }

    /// `Absent` when the cover needs more than the `granted` shares, because it was
    /// replaced since the scan. Ask again with as many shares as it says.
    pub fn make_thumbnail(&self, id: &str, granted: u32) -> Result<Thumbnail, Error> {
        // Another request may have made it while this one was waiting.
        let found = self.thumbnail(id)?;
        if !matches!(found, Thumbnail::Absent(_)) {
            return Ok(found);
        }
        let Some((page, _)) = self.store().cover(id)? else {
            return Ok(Thumbnail::Unavailable);
        };
        // Nothing is recorded here: the file is missing or being replaced, and
        // the next scan will notice.
        let Some((kind, file)) = self.open_page(id, 1)? else {
            return Ok(Thumbnail::Unavailable);
        };
        let needed = shares(0, file.metadata()?.len());
        if needed > granted {
            return Ok(Thumbnail::Absent(needed));
        }
        let Some(original) = read_image(file)? else {
            return Ok(Thumbnail::Unavailable);
        };
        let pixels = thumb::measure(kind, Cursor::new(&original)).map_or(0, Size::pixels);
        let needed = shares(pixels, original.len() as u64);
        if needed > granted {
            return Ok(Thumbnail::Absent(needed));
        }
        let body = thumb::render(kind, &original);
        if body.is_none() {
            tracing::warn!("a cover could not be decoded");
        }
        let body = body.unwrap_or_default();
        self.store_thumbnail(&thumbnail_name(id, &page_version(&page)), &body, |_| Ok(()))?;
        Ok(if body.is_empty() {
            Thumbnail::Unavailable
        } else {
            Thumbnail::Ready(body)
        })
    }

    /// Searches only `entries`. The index itself does not know what is hidden, so
    /// it cannot be out of date about it.
    pub fn search(&self, terms: &[String], entries: &[Entry]) -> Result<Hits, Error> {
        let among = entries.iter().map(|entry| entry.id.as_str()).collect();
        let mut index = lock(&self.index);
        let index = match &mut *index {
            Some(index) => index,
            empty => {
                let mut works = self.store().search_sources()?;
                works.sort_by_cached_key(|work| {
                    (NaturalKey::new(work.title.as_bytes()), work.path.clone())
                });
                empty.insert(search::Index::new(works))
            }
        };
        Ok(index.find(terms, &among))
    }

    /// The real path of a PDF, checked to still be one inside the library.
    pub fn pdf_path(&self, id: &str) -> Result<Option<PathBuf>, Error> {
        let Some((relative, _)) = self.store().pdf(id)? else {
            return Ok(None);
        };
        let Some(path) = resolve(&self.root, &[&relative])? else {
            return Ok(None);
        };
        let is_pdf = media::detect_reader(File::open(&path)?)? == FileKind::Pdf;
        Ok(is_pdf.then_some(path))
    }

    pub fn read_page(&self, id: &str, number: u32) -> Result<Option<(ImageKind, Vec<u8>)>, Error> {
        let Some((kind, file)) = self.open_page(id, number)? else {
            return Ok(None);
        };
        Ok(read_image(file)?.map(|body| (kind, body)))
    }

    fn open_page(&self, id: &str, number: u32) -> Result<Option<(ImageKind, File)>, Error> {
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
        Ok(Some((page.kind, file)))
    }
}

/// `None` when the file has grown over the limit since the scan.
fn read_image(file: File) -> io::Result<Option<Vec<u8>>> {
    let mut body = Vec::new();
    file.take(media::MAX_IMAGE_BYTES + 1)
        .read_to_end(&mut body)?;
    Ok((body.len() as u64 <= media::MAX_IMAGE_BYTES).then_some(body))
}

/// The name changes with the cover, so an outdated thumbnail is never shown.
fn thumbnail_name(id: &str, version: &str) -> String {
    format!("{id}-{version}.jpg")
}

fn page_version(page: &Page) -> String {
    version(
        page.size,
        page.mtime_ns,
        &[page.kind.mime().as_bytes(), &page.name],
    )
}

/// Without the name, which a rename changes and the file does not.
fn pdf_version(pdf: &Pdf) -> String {
    version(pdf.size, pdf.mtime_ns, &[b"application/pdf"])
}

fn version(size: i64, mtime_ns: i64, rest: &[&[u8]]) -> String {
    let mut hasher = Sha256::new();
    hasher.update([thumb::VERSION]);
    hasher.update(size.to_le_bytes());
    hasher.update(mtime_ns.to_le_bytes());
    for part in rest {
        hasher.update(part);
    }
    hasher.finalize()[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Touches only names this program gives, in case the folder held other files.
fn remove_thumbnails(folder: &Path, unwanted: impl Fn(&str) -> bool) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if is_ours(name) && unwanted(name) {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

fn is_ours(name: &str) -> bool {
    match name.rsplit_once('.') {
        Some((stem, "jpg")) => {
            stem.len() == 49
                && stem.bytes().enumerate().all(|(at, byte)| match at {
                    32 => byte == b'-',
                    _ => byte.is_ascii_hexdigit(),
                })
        }
        Some((stem, UNFINISHED)) => !stem.is_empty() && stem.bytes().all(|b| b.is_ascii_digit()),
        _ => false,
    }
}

fn shares(pixels: u64, bytes: u64) -> u32 {
    let by_pixels = pixels.div_ceil(PIXELS_PER_SHARE);
    let by_bytes = bytes.div_ceil(media::MAX_IMAGE_BYTES / u64::from(THUMBNAIL_SHARES));
    by_pixels
        .max(by_bytes)
        .clamp(1, THUMBNAIL_SHARES.into())
        .try_into()
        .unwrap_or(THUMBNAIL_SHARES)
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
    fn only_names_of_thumbnails_are_removed() {
        let folder = TempDir::new().unwrap();
        let ours = format!("{}-{}.jpg", "a1".repeat(16), "0f".repeat(8));
        for name in [&ours, "7.tmp", "cover.jpg", "notes.tmp", "x.txt"] {
            fs::write(folder.path().join(name), b"x").unwrap();
        }

        remove_thumbnails(folder.path(), |_| true).unwrap();

        let mut left: Vec<_> = fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["cover.jpg", "notes.tmp", "x.txt"]);
    }

    #[test]
    fn large_covers_take_more_of_the_shares() {
        assert_eq!(shares(1, 1), 1);
        assert_eq!(shares(9_000_000, 1), 1);
        assert_eq!(shares(9_000_001, 1), 2);
        assert_eq!(shares(27_000_001, 1), THUMBNAIL_SHARES);
        assert_eq!(shares(thumb::MAX_PIXELS, 1), THUMBNAIL_SHARES);
        assert_eq!(shares(1, 100 * 1024 * 1024), THUMBNAIL_SHARES);
        assert_eq!(shares(u64::MAX, u64::MAX), THUMBNAIL_SHARES);
    }

    #[test]
    fn an_a4_page_scanned_at_300_dpi_takes_one_share() {
        assert_eq!(shares(2480 * 3508, 5_000_000), 1);
    }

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
