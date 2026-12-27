use crate::media::{self, FileKind, ImageKind};
use crate::natural::{self, NaturalKey};
use crate::thumb::{self, Size};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, File, Metadata};
use std::io;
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work {
    /// Relative to the library root.
    pub path: Vec<u8>,
    pub title: String,
    pub fingerprint: Fingerprint,
    pub pages: Vec<Page>,
    /// Of the first page. `None` when no thumbnail can be made from it.
    pub cover: Option<Size>,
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
    /// Folders skipped because they may still be being copied.
    pub deferred: Vec<Vec<u8>>,
    /// Folders whose contents could not be listed.
    pub unreadable: Vec<Vec<u8>>,
    pub pdf_count: usize,
}

/// What the previous scan found, keyed by the path of the page relative to the root.
#[derive(Debug, Default)]
pub struct Previous {
    pub pages: HashMap<Vec<u8>, Page>,
    pub covers: HashMap<Vec<u8>, Size>,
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
        if depth == 0 {
            self.reject_loose_images(root, &entries.files);
        } else {
            self.read_folder(root, relative, &entries.files);
        }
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

    fn reject_loose_images(&mut self, root: &Path, files: &[PathBuf]) {
        for name in files {
            match File::open(root.join(name)).and_then(media::detect_reader) {
                Ok(FileKind::Image(_)) => self.issue(name, IssueReason::OutsideFolder),
                Ok(FileKind::Pdf) => self.result.pdf_count += 1,
                _ => {}
            }
        }
    }

    fn read_folder(&mut self, root: &Path, relative: &Path, files: &[PathBuf]) {
        if files.is_empty() {
            return;
        }
        let mut metadata = Vec::with_capacity(files.len());
        for name in files {
            metadata.push(fs::symlink_metadata(root.join(relative).join(name)));
        }
        // The folder's own mtime catches copies that keep the original file
        // times (`cp -p`, rsync -a), which the files alone would not reveal.
        let folder = fs::symlink_metadata(root.join(relative));
        if metadata
            .iter()
            .chain([&folder])
            .flatten()
            .any(|metadata| self.recently_modified(metadata))
        {
            self.result.deferred.push(bytes(relative));
            return;
        }

        let mut pages = Vec::new();
        for (name, metadata) in files.iter().zip(metadata) {
            let path = relative.join(name);
            match metadata.and_then(|metadata| self.read_file(root, &path, name, &metadata)) {
                Ok(Outcome::Page(page)) => pages.push(page),
                Ok(Outcome::Pdf) => self.result.pdf_count += 1,
                Ok(Outcome::Rejected(reason)) => self.issue(&path, reason),
                Err(_) => self.issue(&path, IssueReason::Unreadable),
            }
        }
        if pages.is_empty() {
            return;
        }
        pages.sort_by_cached_key(|page| NaturalKey::new(&page.name));
        self.result.works.push(Work {
            path: bytes(relative),
            title: natural::display_name(relative.file_name().unwrap_or_default().as_bytes()),
            fingerprint: fingerprint(&pages),
            cover: self.cover(root, relative, &pages[0]),
            pages,
        });
    }

    fn read_file(
        &self,
        root: &Path,
        path: &Path,
        name: &Path,
        metadata: &Metadata,
    ) -> io::Result<Outcome> {
        if metadata.len() == 0 {
            return Ok(Outcome::Rejected(IssueReason::Empty));
        }
        let size = i64::try_from(metadata.len()).unwrap_or(i64::MAX);
        let mtime_ns = mtime_ns(metadata);
        if let Some(page) = self.previous.pages.get(path.as_os_str().as_bytes())
            && page.size == size
            && page.mtime_ns == mtime_ns
        {
            return Ok(Outcome::Page(page.clone()));
        }
        Ok(
            match File::open(root.join(path)).and_then(media::detect_reader)? {
                FileKind::Pdf => Outcome::Pdf,
                FileKind::Unknown => Outcome::Rejected(IssueReason::UnsupportedFormat),
                FileKind::Image(_) if metadata.len() > media::MAX_IMAGE_BYTES => {
                    Outcome::Rejected(IssueReason::TooLarge)
                }
                FileKind::Image(kind) => Outcome::Page(Page {
                    name: bytes(name),
                    size,
                    mtime_ns,
                    kind,
                }),
            },
        )
    }

    fn cover(&self, root: &Path, folder: &Path, page: &Page) -> Option<Size> {
        let path = folder.join(OsStr::from_bytes(&page.name));
        let key = path.as_os_str().as_bytes();
        if let Some(&size) = self.previous.covers.get(key)
            && self.previous.pages.get(key) == Some(page)
        {
            return Some(size);
        }
        thumb::measure(page.kind, File::open(root.join(path)).ok()?)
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
    Pdf,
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
        assert!(scan.works.iter().all(|work| work.pages.len() == 1));
        assert!(scan.issues.is_empty());
    }

    #[test]
    fn pages_are_in_natural_order() {
        let root = TempDir::new().unwrap();
        for name in ["10.png", "2.png", "1.png"] {
            write(&root, &format!("book/{name}"), PNG);
        }

        let scan = scan_settled(&root);

        let names: Vec<_> = scan.works[0].pages.iter().map(|p| &p.name[..]).collect();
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
        assert_eq!(scan.works[0].pages.len(), 1);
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
        assert_eq!(scan.works[0].pages.len(), 1);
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

        assert_eq!(scan.works[0].pages.len(), 1);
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
    fn pdf_files_are_only_counted() {
        let root = TempDir::new().unwrap();
        write(&root, "one.pdf", b"%PDF-1.7");
        write(&root, "folder/two.pdf", b"%PDF-1.7");

        let scan = scan_settled(&root);

        assert_eq!(scan.pdf_count, 2);
        assert!(scan.works.is_empty() && scan.issues.is_empty());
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
    fn the_cover_is_measured_once_and_again_when_it_changes() {
        let root = TempDir::new().unwrap();
        let cover = |width, height| {
            let mut body = std::io::Cursor::new(Vec::new());
            image::RgbImage::new(width, height)
                .write_to(&mut body, image::ImageFormat::Png)
                .unwrap();
            write(&root, "book/1.png", body.get_ref());
        };
        cover(30, 40);
        write(&root, "book/2.png", PNG);
        write(&root, "broken/1.png", PNG);

        let first = scan_settled(&root);
        let work = |scan: &Scan, path: &[u8]| {
            let mut works = scan.works.iter();
            works.find(|work| work.path == path).unwrap().clone()
        };
        let size = Size {
            width: 30,
            height: 40,
        };
        assert_eq!(work(&first, b"book").cover, Some(size));
        assert_eq!(work(&first, b"broken").cover, None);

        let remembered = Size {
            width: 1,
            height: 2,
        };
        let page = work(&first, b"book").pages[0].clone();
        let mut previous = Previous::default();
        previous.pages.insert(b"book/1.png".to_vec(), page);
        previous.covers.insert(b"book/1.png".to_vec(), remembered);
        let same = scan(root.path(), &previous, later()).unwrap();
        assert_eq!(work(&same, b"book").cover, Some(remembered));

        cover(50, 60);
        let changed = scan(root.path(), &previous, later()).unwrap();
        assert_eq!(work(&changed, b"book").cover.unwrap().width, 50);
    }
}
