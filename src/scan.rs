use crate::media::{self, FileKind, ImageKind};
use crate::natural::{self, NaturalKey};
use crate::thumb::{self, Size};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, File, Metadata};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const MAX_DEPTH: usize = 8;
pub const SETTLE_TIME: Duration = Duration::from_secs(60);

pub type Fingerprint = [u8; 32];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub name: Vec<u8>,
    pub size: i64,
    pub mtime_ns: i64,
    pub kind: ImageKind,
    /// `None` when the header could not be read.
    pub shape: Option<Size>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pdf {
    pub size: i64,
    pub mtime_ns: i64,
}

impl From<&Metadata> for Pdf {
    fn from(metadata: &Metadata) -> Self {
        Self {
            size: i64::try_from(metadata.len()).unwrap_or(i64::MAX),
            mtime_ns: mtime_ns(metadata),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Images(Vec<Page>),
    Pdf(Pdf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work {
    /// Relative to the library root.
    pub path: Vec<u8>,
    pub title: String,
    pub fingerprint: Fingerprint,
    pub content: Content,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum IssueReason {
    Empty,
    UnsupportedFormat,
    TooLarge,
    Unreadable,
    TooDeep,
    OutsideFolder,
}

impl IssueReason {
    pub const ALL: [Self; 6] = [
        Self::Empty,
        Self::UnsupportedFormat,
        Self::TooLarge,
        Self::Unreadable,
        Self::TooDeep,
        Self::OutsideFolder,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::UnsupportedFormat => "unsupported_format",
            Self::TooLarge => "too_large",
            Self::Unreadable => "unreadable",
            Self::TooDeep => "too_deep",
            Self::OutsideFolder => "outside_folder",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|reason| reason.code() == code)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Issue {
    pub path: Vec<u8>,
    pub reason: IssueReason,
}

#[derive(Debug, Default)]
pub struct Scan {
    pub works: Vec<Work>,
    pub issues: Vec<Issue>,
    /// Folders and PDF files skipped because they may still be being copied.
    pub deferred: Vec<Vec<u8>>,
    /// Folders and PDF files that could not be read.
    pub unreadable: Vec<Vec<u8>>,
}

/// What the previous scan found, keyed by the path of the file relative to the root.
#[derive(Debug, Default)]
pub struct Previous {
    pub pages: HashMap<Vec<u8>, Page>,
    pub pdfs: HashMap<Vec<u8>, (Pdf, Fingerprint)>,
}

pub fn scan(root: &Path, previous: &Previous, now: SystemTime) -> io::Result<Scan> {
    let mut scanner = Scanner {
        previous,
        now,
        result: Scan::default(),
    };
    let entries = list(root)?;
    scanner.visit(root, Path::new(""), 0, entries);
    scanner.result.issues.sort();
    Ok(scanner.result)
}

struct Entries {
    folders: Vec<PathBuf>,
    files: Vec<PathBuf>,
}

struct Scanner<'a> {
    previous: &'a Previous,
    now: SystemTime,
    result: Scan,
}

impl Scanner<'_> {
    fn visit(&mut self, root: &Path, relative: &Path, depth: usize, entries: Entries) {
        self.read_files(root, relative, &entries.files);
        for name in entries.folders {
            let child = relative.join(name);
            if depth == MAX_DEPTH {
                self.issue(&child, IssueReason::TooDeep);
                continue;
            }
            match list(&root.join(&child)) {
                Ok(entries) => self.visit(root, &child, depth + 1, entries),
                Err(_) => {
                    self.issue(&child, IssueReason::Unreadable);
                    self.result.unreadable.push(bytes(&child));
                }
            }
        }
    }

    fn read_files(&mut self, root: &Path, folder: &Path, names: &[PathBuf]) {
        if names.is_empty() {
            return;
        }
        let files: Vec<_> = names
            .iter()
            .map(|name| {
                let path = folder.join(name);
                let metadata = fs::symlink_metadata(root.join(&path));
                (path, metadata)
            })
            .collect();
        // The folder's own mtime catches copies that keep the original file
        // times (`cp -p`, rsync -a), which the files alone would not reveal.
        let folder_changed = fs::symlink_metadata(root.join(folder))
            .is_ok_and(|metadata| self.recently_modified(&metadata));
        let is_root = folder == Path::new("");
        let deferred = !is_root
            && (folder_changed
                || files
                    .iter()
                    .flat_map(|(_, metadata)| metadata)
                    .any(|metadata| self.recently_modified(metadata)));
        if deferred {
            self.result.deferred.push(bytes(folder));
        }

        let mut pages = Vec::new();
        for (path, metadata) in &files {
            let outcome = metadata
                .as_ref()
                .map_err(|_| ())
                .and_then(|metadata| self.read_file(root, path, metadata).map_err(|_| ()));
            match outcome {
                Ok(Outcome::Pdf(pdf)) => {
                    let changing = metadata
                        .as_ref()
                        .is_ok_and(|metadata| self.recently_modified(metadata));
                    self.read_pdf(root, path, pdf, folder_changed || changing);
                }
                Err(()) if self.previous.pdfs.contains_key(path.as_os_str().as_bytes()) => {
                    self.issue(path, IssueReason::Unreadable);
                    self.result.unreadable.push(bytes(path));
                }
                _ if deferred => {}
                Ok(Outcome::Page(_)) if is_root => self.issue(path, IssueReason::OutsideFolder),
                Ok(Outcome::Page(page)) => pages.push(page),
                // Whatever else lies next to the works is none of our business.
                _ if is_root => {}
                Ok(Outcome::Rejected(reason)) => self.issue(path, reason),
                Err(()) => self.issue(path, IssueReason::Unreadable),
            }
        }
        if pages.is_empty() {
            return;
        }
        pages.sort_by_cached_key(|page| NaturalKey::new(&page.name));
        self.result.works.push(Work {
            path: bytes(folder),
            title: natural::display_name(folder.file_name().unwrap_or_default().as_bytes()),
            fingerprint: fingerprint(&pages),
            content: Content::Images(pages),
        });
    }

    /// `changing`: the file may still be being copied.
    fn read_pdf(&mut self, root: &Path, path: &Path, pdf: Pdf, changing: bool) {
        let known = self.previous.pdfs.get(path.as_os_str().as_bytes());
        let fingerprint = match known {
            Some((known, fingerprint)) if *known == pdf => Ok(*fingerprint),
            // A known file under a new name is complete, and waiting would make
            // a renamed work disappear for a while.
            _ if changing && !self.previous.pdfs.values().any(|(known, _)| *known == pdf) => {
                self.result.deferred.push(bytes(path));
                return;
            }
            _ => pdf_fingerprint(&root.join(path)),
        };
        match fingerprint {
            Ok(fingerprint) => self.result.works.push(Work {
                path: bytes(path),
                title: natural::display_name(without_pdf_suffix(
                    path.file_name().unwrap_or_default().as_bytes(),
                )),
                fingerprint,
                content: Content::Pdf(pdf),
            }),
            Err(_) => {
                self.issue(path, IssueReason::Unreadable);
                self.result.unreadable.push(bytes(path));
            }
        }
    }

    fn read_file(&self, root: &Path, path: &Path, metadata: &Metadata) -> io::Result<Outcome> {
        if metadata.len() == 0 {
            return Ok(Outcome::Rejected(IssueReason::Empty));
        }
        let pdf = Pdf::from(metadata);
        let Pdf { size, mtime_ns } = pdf;
        let key = path.as_os_str().as_bytes();
        let known = self
            .previous
            .pages
            .get(key)
            .filter(|page| page.size == size && page.mtime_ns == mtime_ns);
        if let Some(page) = known
            && page.shape.is_some()
        {
            return Ok(Outcome::Page(page.clone()));
        }
        if let Some((known, _)) = self.previous.pdfs.get(key)
            && *known == pdf
        {
            return Ok(Outcome::Pdf(pdf));
        }
        let mut file = match (File::open(root.join(path)), known) {
            (Ok(file), _) => file,
            // Known since before shapes were recorded; it may be readable again later.
            (Err(_), Some(page)) => return Ok(Outcome::Page(page.clone())),
            (Err(error), None) => return Err(error),
        };
        Ok(match media::detect_reader(&mut file)? {
            FileKind::Pdf => Outcome::Pdf(pdf),
            FileKind::Unknown => Outcome::Rejected(IssueReason::UnsupportedFormat),
            FileKind::Image(_) if metadata.len() > media::MAX_IMAGE_BYTES => {
                Outcome::Rejected(IssueReason::TooLarge)
            }
            FileKind::Image(kind) => {
                file.rewind()?;
                Outcome::Page(Page {
                    name: bytes(Path::new(path.file_name().unwrap_or_default())),
                    size,
                    mtime_ns,
                    kind,
                    shape: thumb::measure(kind, file),
                })
            }
        })
    }

    fn recently_modified(&self, metadata: &Metadata) -> bool {
        // A time in the future must not hide a work until the clock catches up.
        metadata
            .modified()
            .ok()
            .and_then(|modified| self.now.duration_since(modified).ok())
            .is_some_and(|age| age < SETTLE_TIME)
    }

    fn issue(&mut self, path: &Path, reason: IssueReason) {
        self.result.issues.push(Issue {
            path: bytes(path),
            reason,
        });
    }
}

enum Outcome {
    Page(Page),
    Pdf(Pdf),
    Rejected(IssueReason),
}

fn list(folder: &Path) -> io::Result<Entries> {
    let mut entries = Entries {
        folders: Vec::new(),
        files: Vec::new(),
    };
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        if ignored(&name) {
            continue;
        }
        // DirEntry::file_type does not follow symlinks, so they match neither.
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            entries.folders.push(name.into());
        } else if file_type.is_file() {
            entries.files.push(name.into());
        }
    }
    Ok(entries)
}

fn ignored(name: &OsStr) -> bool {
    name.as_bytes().starts_with(b".")
        || name.eq_ignore_ascii_case("Thumbs.db")
        || name == "__MACOSX"
}

fn fingerprint(pages: &[Page]) -> Fingerprint {
    let mut hasher = Sha256::new();
    for page in pages {
        hasher.update((page.name.len() as u64).to_le_bytes());
        hasher.update(&page.name);
        hasher.update(page.size.to_le_bytes());
    }
    hasher.finalize().into()
}

const PDF_SAMPLE: u64 = 64 * 1024;

/// Not the whole file: a large one would be read again after every rename.
fn pdf_fingerprint(path: &Path) -> io::Result<Fingerprint> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut hasher = Sha256::new();
    hasher.update(size.to_le_bytes());
    for start in [0, size.saturating_sub(PDF_SAMPLE)] {
        let mut sample = Vec::new();
        file.seek(SeekFrom::Start(start))?;
        file.by_ref().take(PDF_SAMPLE).read_to_end(&mut sample)?;
        hasher.update(&sample);
    }
    Ok(hasher.finalize().into())
}

fn without_pdf_suffix(name: &[u8]) -> &[u8] {
    match name.split_last_chunk::<4>() {
        Some((stem, suffix)) if !stem.is_empty() && suffix.eq_ignore_ascii_case(b".pdf") => stem,
        _ => name,
    }
}

fn mtime_ns(metadata: &Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|age| i64::try_from(age.as_nanos()).ok())
        .unwrap_or(0)
}

fn bytes(path: &Path) -> Vec<u8> {
    path.as_os_str().as_bytes().to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use tempfile::TempDir;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    fn write(root: &TempDir, path: &str, content: &[u8]) {
        let path = root.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn later() -> SystemTime {
        SystemTime::now() + SETTLE_TIME * 2
    }

    fn scan_settled(root: &TempDir) -> Scan {
        scan(root.path(), &Previous::default(), later()).unwrap()
    }

    fn paths(scan: &Scan) -> Vec<String> {
        let mut paths: Vec<_> = scan
            .works
            .iter()
            .map(|work| String::from_utf8(work.path.clone()).unwrap())
            .collect();
        paths.sort();
        paths
    }

    fn pages(work: &Work) -> &[Page] {
        match &work.content {
            Content::Images(pages) => pages,
            Content::Pdf(_) => &[],
        }
    }

    fn issues(scan: &Scan) -> Vec<(String, IssueReason)> {
        scan.issues
            .iter()
            .map(|issue| (String::from_utf8(issue.path.clone()).unwrap(), issue.reason))
            .collect()
    }

    #[test]
    fn each_folder_with_direct_images_is_one_work() {
        let root = TempDir::new().unwrap();
        write(&root, "author/book/1.png", PNG);
        write(&root, "author/series/cover.png", PNG);
        write(&root, "author/series/volume/1.png", PNG);

        let scan = scan_settled(&root);

        assert_eq!(
            paths(&scan),
            ["author/book", "author/series", "author/series/volume"]
        );
        assert!(scan.works.iter().all(|work| pages(work).len() == 1));
        assert!(scan.issues.is_empty());
    }

    #[test]
    fn pages_are_in_natural_order() {
        let root = TempDir::new().unwrap();
        for name in ["10.png", "2.png", "1.png"] {
            write(&root, &format!("book/{name}"), PNG);
        }

        let scan = scan_settled(&root);

        let names: Vec<_> = pages(&scan.works[0]).iter().map(|p| &p.name[..]).collect();
        assert_eq!(names, [&b"1.png"[..], b"2.png", b"10.png"]);
    }

    #[test]
    fn hidden_and_system_files_are_ignored_without_an_issue() {
        let root = TempDir::new().unwrap();
        write(&root, "book/1.png", PNG);
        for ignored in [
            "book/.2.png.Xa81",
            "book/._1.png",
            "book/.DS_Store",
            "book/Thumbs.db",
            "__MACOSX/book/1.png",
            ".hidden/1.png",
        ] {
            write(&root, ignored, PNG);
        }

        let scan = scan_settled(&root);

        assert_eq!(paths(&scan), ["book"]);
        assert_eq!(pages(&scan.works[0]).len(), 1);
        assert!(scan.issues.is_empty());
    }

    #[test]
    fn symlinks_are_not_followed() {
        let root = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        write(&outside, "1.png", PNG);
        write(&root, "book/1.png", PNG);
        symlink(outside.path().join("1.png"), root.path().join("book/2.png")).unwrap();
        symlink(outside.path(), root.path().join("linked")).unwrap();

        let scan = scan_settled(&root);

        assert_eq!(paths(&scan), ["book"]);
        assert_eq!(pages(&scan.works[0]).len(), 1);
    }

    #[test]
    fn broken_files_are_reported_and_left_out() {
        let root = TempDir::new().unwrap();
        write(&root, "book/1.png", PNG);
        write(&root, "book/2.png", b"");
        write(&root, "book/3.png", b"not an image");
        write(&root, "book/4.svg", b"<svg xmlns=\"\"/>");
        write(&root, "book/5.png", PNG);
        fs::set_permissions(
            root.path().join("book/5.png"),
            fs::Permissions::from_mode(0o000),
        )
        .unwrap();

        let scan = scan_settled(&root);

        assert_eq!(pages(&scan.works[0]).len(), 1);
        assert_eq!(
            issues(&scan),
            [
                ("book/2.png".into(), IssueReason::Empty),
                ("book/3.png".into(), IssueReason::UnsupportedFormat),
                ("book/4.svg".into(), IssueReason::UnsupportedFormat),
                ("book/5.png".into(), IssueReason::Unreadable),
            ]
        );
    }

    #[test]
    fn oversized_images_are_reported() {
        let root = TempDir::new().unwrap();
        write(&root, "book/1.png", PNG);
        File::options()
            .write(true)
            .open(root.path().join("book/1.png"))
            .unwrap()
            .set_len(media::MAX_IMAGE_BYTES + 1)
            .unwrap();

        let scan = scan_settled(&root);

        assert!(scan.works.is_empty());
        assert_eq!(
            issues(&scan),
            [("book/1.png".into(), IssueReason::TooLarge)]
        );
    }

    #[test]
    fn images_directly_under_the_root_are_reported() {
        let root = TempDir::new().unwrap();
        write(&root, "1.png", PNG);

        let scan = scan_settled(&root);

        assert!(scan.works.is_empty());
        assert_eq!(
            issues(&scan),
            [("1.png".into(), IssueReason::OutsideFolder)]
        );
    }

    #[test]
    fn each_pdf_file_is_one_work_named_without_its_suffix() {
        let root = TempDir::new().unwrap();
        write(&root, "one.pdf", b"%PDF-1.7 one");
        write(&root, "folder/two.PDF", b"%PDF-1.7 two");
        write(&root, "folder/no suffix", b"%PDF-1.7 three");
        write(&root, "folder/1.png", PNG);

        let scan = scan_settled(&root);

        assert_eq!(
            paths(&scan),
            ["folder", "folder/no suffix", "folder/two.PDF", "one.pdf"]
        );
        let mut titles: Vec<_> = scan.works.iter().map(|work| &work.title).collect();
        titles.sort();
        assert_eq!(titles, ["folder", "no suffix", "one", "two"]);
        assert!(scan.issues.is_empty());
    }

    fn previous(scan: Scan) -> Previous {
        let mut previous = Previous::default();
        for work in scan.works {
            match work.content {
                Content::Images(pages) => previous.pages.extend(pages.into_iter().map(|page| {
                    let path = [&work.path, &b"/"[..], &page.name].concat();
                    (path, page)
                })),
                Content::Pdf(pdf) => {
                    previous.pdfs.insert(work.path, (pdf, work.fingerprint));
                }
            }
        }
        previous
    }

    #[test]
    fn a_pdf_that_is_still_being_copied_waits_without_holding_others_back() {
        let root = TempDir::new().unwrap();
        write(&root, "done.pdf", b"%PDF-1.7 done");
        let known = previous(scan_settled(&root));
        write(&root, "copying.pdf", b"%PDF-1.7 half");

        let scan = scan(root.path(), &known, SystemTime::now()).unwrap();

        assert_eq!(paths(&scan), ["done.pdf"]);
        assert_eq!(scan.deferred, [b"copying.pdf".to_vec()]);
    }

    #[test]
    fn a_renamed_pdf_is_recognized_at_once_with_the_same_fingerprint() {
        let root = TempDir::new().unwrap();
        write(&root, "old.pdf", b"%PDF-1.7 content");
        let first = scan_settled(&root);
        let fingerprint = first.works[0].fingerprint;
        let known = previous(first);
        fs::rename(root.path().join("old.pdf"), root.path().join("new.pdf")).unwrap();

        let scan = scan(root.path(), &known, SystemTime::now()).unwrap();

        assert_eq!(paths(&scan), ["new.pdf"]);
        assert_eq!(scan.works[0].fingerprint, fingerprint);
    }

    #[test]
    fn a_known_pdf_that_cannot_be_read_now_is_not_taken_for_deleted() {
        let root = TempDir::new().unwrap();
        write(&root, "a.pdf", b"%PDF-1.7 one");
        let known = previous(scan_settled(&root));
        write(&root, "a.pdf", b"%PDF-1.7 longer");
        fs::set_permissions(root.path().join("a.pdf"), fs::Permissions::from_mode(0o0)).unwrap();

        let scan = scan(root.path(), &known, later()).unwrap();

        assert_eq!(scan.unreadable, [b"a.pdf".to_vec()]);
        assert_eq!(issues(&scan), [("a.pdf".into(), IssueReason::Unreadable)]);
    }

    #[test]
    fn pdf_fingerprints_differ_by_size_head_and_tail() {
        let root = TempDir::new().unwrap();
        let mut body = vec![b' '; 300_000];
        body[..8].copy_from_slice(b"%PDF-1.7");
        let print = |body: &[u8]| {
            write(&root, "a.pdf", body);
            pdf_fingerprint(&root.path().join("a.pdf")).unwrap()
        };
        let base = print(&body);
        assert_eq!(print(&body), base);
        assert_ne!(print(&body[..299_999]), base);
        for at in [100, 299_000] {
            let mut changed = body.clone();
            changed[at] = b'x';
            assert_ne!(print(&changed), base);
        }
    }

    #[test]
    fn folders_are_followed_down_to_the_depth_limit() {
        let root = TempDir::new().unwrap();
        write(&root, "1/2/3/4/5/6/7/8/1.png", PNG);
        write(&root, "1/2/3/4/5/6/7/8/9/1.png", PNG);

        let scan = scan_settled(&root);

        assert_eq!(paths(&scan), ["1/2/3/4/5/6/7/8"]);
        assert_eq!(
            issues(&scan),
            [("1/2/3/4/5/6/7/8/9".into(), IssueReason::TooDeep)]
        );
    }

    #[test]
    fn a_folder_with_a_recent_file_is_deferred() {
        let root = TempDir::new().unwrap();
        write(&root, "copying/1.png", PNG);
        write(&root, "copying/2.png", b"");

        let scan = scan(root.path(), &Previous::default(), SystemTime::now()).unwrap();

        assert!(scan.works.is_empty() && scan.issues.is_empty());
        assert_eq!(scan.deferred, [b"copying".to_vec()]);
    }

    #[test]
    fn a_copy_that_keeps_old_file_times_is_deferred() {
        let root = TempDir::new().unwrap();
        write(&root, "copying/1.png", PNG);
        let old = SystemTime::now() - Duration::from_secs(86_400);
        File::open(root.path().join("copying/1.png"))
            .unwrap()
            .set_modified(old)
            .unwrap();

        let scan = scan(root.path(), &Previous::default(), SystemTime::now()).unwrap();

        assert_eq!(scan.deferred, [b"copying".to_vec()]);
    }

    #[test]
    fn a_modification_time_in_the_future_does_not_hide_a_work() {
        let root = TempDir::new().unwrap();
        write(&root, "book/1.png", PNG);

        let past = SystemTime::now() - Duration::from_secs(3600);
        let scan = scan(root.path(), &Previous::default(), past).unwrap();

        assert_eq!(paths(&scan), ["book"]);
    }

    #[test]
    fn a_missing_root_is_an_error_instead_of_an_empty_library() {
        let root = TempDir::new().unwrap();
        assert!(
            scan(
                &root.path().join("unmounted"),
                &Previous::default(),
                SystemTime::now()
            )
            .is_err()
        );
    }

    #[test]
    fn fingerprint_ignores_the_folder_name_but_not_the_pages() {
        let root = TempDir::new().unwrap();
        write(&root, "a/1.png", PNG);
        write(&root, "b/1.png", PNG);
        write(&root, "c/2.png", PNG);

        let mut works = scan_settled(&root).works;
        works.sort_by(|a, b| a.path.cmp(&b.path));

        assert_eq!(works[0].fingerprint, works[1].fingerprint);
        assert_ne!(works[0].fingerprint, works[2].fingerprint);
    }

    #[test]
    fn pages_are_measured_once_and_again_when_they_change() {
        let root = TempDir::new().unwrap();
        let picture = |width, height| {
            let mut body = std::io::Cursor::new(Vec::new());
            image::RgbImage::new(width, height)
                .write_to(&mut body, image::ImageFormat::Png)
                .unwrap();
            write(&root, "book/1.png", body.get_ref());
        };
        let shape = |scan: &Scan, at: usize| pages(&scan.works[0])[at].shape;
        picture(30, 40);
        write(&root, "book/2.png", PNG);

        let first = scan_settled(&root);
        let size = Size {
            width: 30,
            height: 40,
        };
        assert_eq!((shape(&first, 0), shape(&first, 1)), (Some(size), None));

        let mut known = previous(first);
        let remembered = Size {
            width: 1,
            height: 2,
        };
        known.pages.get_mut(&b"book/1.png"[..]).unwrap().shape = Some(remembered);
        let same = scan(root.path(), &known, later()).unwrap();
        assert_eq!(shape(&same, 0), Some(remembered));

        picture(50, 60);
        let changed = scan(root.path(), &known, later()).unwrap();
        assert_eq!(shape(&changed, 0).unwrap().width, 50);
    }
}
