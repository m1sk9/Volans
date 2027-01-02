use crate::natural::NaturalKey;
use crate::store::Entry;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

const KEY_BYTES: usize = 32;

/// Turns names into IDs that say nothing about them.
///
/// A hash of the name alone would not do: whoever sees a URL could hash the
/// names of known authors and compare. Neither would a random ID for each author,
/// which would need a place in the database.
pub struct Key([u8; KEY_BYTES]);

impl Key {
    /// Reads the key at `path`, making one if there is none.
    ///
    /// A file that does not hold a key is replaced, because all that is lost is
    /// old URLs. One that cannot be read is an error: a key that lasts only until
    /// the next start would hide the problem.
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)?;
        // Not a temporary file and a rename: of two programs starting at once,
        // one would go on with a key that the other has already replaced.
        file.lock()?;
        let mut stored = Vec::new();
        (&file)
            .take(KEY_BYTES as u64 + 1)
            .read_to_end(&mut stored)?;
        // After a power cut a file can have its length but only zeros in it.
        if let Ok(key) = <[u8; KEY_BYTES]>::try_from(stored.as_slice())
            && key != [0; KEY_BYTES]
        {
            return Ok(Self(key));
        }
        if !stored.is_empty() {
            tracing::warn!("the key for author URLs was damaged and is replaced");
        }
        let mut key = [0; KEY_BYTES];
        File::open("/dev/urandom")?.read_exact(&mut key)?;
        file.set_len(0)?;
        file.rewind()?;
        file.write_all(&key)?;
        file.sync_all()?;
        Ok(Self(key))
    }

    /// The ID of the author of a work, which changes with the name of the folder.
    pub fn id(&self, name: Option<&[u8]>) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.0);
        // No folder has an empty name, so this cannot be taken for one.
        hasher.update(name.unwrap_or_default());
        hasher.finalize()[..16]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

/// The folder directly in the library that holds a work, or that is the work.
pub fn name(path: &[u8], is_pdf: bool) -> Option<&[u8]> {
    match path.iter().position(|&byte| byte == b'/') {
        Some(end) => Some(&path[..end]),
        None if is_pdf => None,
        None => Some(path),
    }
}

pub struct Author {
    pub id: String,
    /// `None` for the works that are not in any folder.
    pub name: Option<Vec<u8>>,
    /// In the order of `entries`. Empty only for a hidden folder.
    pub works: Vec<Entry>,
}

/// Groups works by author, in natural order, with those without one at the end.
/// The authors of `folders` are there even without works.
pub fn group(key: &Key, entries: Vec<Entry>, folders: Vec<Vec<u8>>) -> Vec<Author> {
    let mut works: HashMap<Option<Vec<u8>>, Vec<Entry>> = folders
        .into_iter()
        .map(|folder| (Some(folder), Vec::new()))
        .collect();
    for entry in entries {
        let name = name(&entry.path, entry.is_pdf).map(<[u8]>::to_vec);
        works.entry(name).or_default().push(entry);
    }
    let mut authors: Vec<_> = works
        .into_iter()
        .map(|(name, works)| Author {
            id: key.id(name.as_deref()),
            name,
            works,
        })
        .collect();
    authors.sort_by_cached_key(|author| {
        let name = author.name.as_deref();
        (name.is_none(), name.map(NaturalKey::new))
    });
    authors
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Barrier;
    use tempfile::TempDir;

    fn entry(path: &[u8], is_pdf: bool) -> Entry {
        Entry {
            id: String::new(),
            path: path.to_vec(),
            title: String::new(),
            is_pdf,
            page_count: None,
            progress: None,
            cover: None,
            undrawn: None,
            hidden: false,
        }
    }

    fn names(paths: &[(&[u8], bool)]) -> Vec<(Option<Vec<u8>>, usize)> {
        let entries = paths.iter().map(|(path, pdf)| entry(path, *pdf)).collect();
        group(&Key([1; KEY_BYTES]), entries, Vec::new())
            .into_iter()
            .map(|author| (author.name, author.works.len()))
            .collect()
    }

    #[test]
    fn the_author_is_the_topmost_folder() {
        assert_eq!(name(b"a/book", false), Some(b"a".as_slice()));
        assert_eq!(name(b"a/series/book.pdf", true), Some(b"a".as_slice()));
    }

    #[test]
    fn a_topmost_folder_that_is_a_work_is_its_own_author() {
        assert_eq!(name(b"a", false), Some(b"a".as_slice()));
        assert_eq!(
            names(&[(b"a", false), (b"a/book", false)]),
            [(Some(b"a".to_vec()), 2)]
        );
    }

    #[test]
    fn a_pdf_outside_any_folder_has_no_author() {
        assert_eq!(name(b"a.pdf", true), None);
    }

    #[test]
    fn authors_are_in_natural_order_and_works_without_one_come_last() {
        let name = |name: &str| (Some(name.as_bytes().to_vec()), 1);
        assert_eq!(
            names(&[
                (b"0.pdf", true),
                ("架空 10/a".as_bytes(), false),
                ("架空 ２/a".as_bytes(), false),
                ("か\u{3099}/a".as_bytes(), false),
                ("き/a".as_bytes(), false),
                (b"B/a", false),
                (b"a/a", false),
            ]),
            [
                name("a"),
                name("B"),
                name("か\u{3099}"),
                name("き"),
                name("架空 ２"),
                name("架空 10"),
                (None, 1),
            ]
        );
    }

    #[test]
    fn a_folder_without_works_is_an_author_only_when_asked_for() {
        let folders = vec![b"b".to_vec(), b"a".to_vec()];
        let key = Key([1; KEY_BYTES]);
        let authors: Vec<_> = group(&key, vec![entry(b"b/x", false)], folders)
            .into_iter()
            .map(|author| (author.name.unwrap(), author.works.len()))
            .collect();
        assert_eq!(authors, [(b"a".to_vec(), 0), (b"b".to_vec(), 1)]);
    }

    #[test]
    fn names_that_only_look_the_same_stay_apart() {
        let authors = names(&[(b"\xff/a", false), (b"\xfe/a", false)]);
        assert_eq!(authors.len(), 2);
        let key = Key([1; KEY_BYTES]);
        assert_ne!(key.id(Some(b"\xff")), key.id(Some(b"\xfe")));
    }

    #[test]
    fn an_id_depends_on_the_key_and_the_name() {
        let key = Key([1; KEY_BYTES]);
        let id = key.id(Some(b"a"));
        assert_eq!(id.len(), 32);
        assert_eq!(id, Key([1; KEY_BYTES]).id(Some(b"a")));
        assert_ne!(id, Key([2; KEY_BYTES]).id(Some(b"a")));
        assert_ne!(id, key.id(Some(b"b")));
        assert_ne!(id, key.id(None));
    }

    #[test]
    fn a_key_is_made_once_and_only_its_owner_can_read_it() {
        let folder = TempDir::new().unwrap();
        let path = folder.path().join("key");
        let key = Key::open(&path).unwrap();

        assert_eq!(fs::read(&path).unwrap(), key.0);
        assert_ne!(key.0, [0; KEY_BYTES]);
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(Key::open(&path).unwrap().0, key.0);
        let other = Key::open(&folder.path().join("other")).unwrap();
        assert_ne!(other.0, key.0);
    }

    #[test]
    fn a_damaged_key_is_replaced_for_good() {
        let folder = TempDir::new().unwrap();
        let path = folder.path().join("key");
        for damaged in [vec![], vec![7; 5], vec![7; 33], vec![7; 5000], vec![0; 32]] {
            fs::write(&path, &damaged).unwrap();
            let key = Key::open(&path).unwrap();
            assert_ne!(key.0, [0; KEY_BYTES]);
            assert_eq!(fs::read(&path).unwrap(), key.0);
            assert_eq!(Key::open(&path).unwrap().0, key.0);
        }
    }

    #[test]
    fn a_key_that_cannot_be_read_is_an_error_and_is_left_alone() {
        let folder = TempDir::new().unwrap();
        let path = folder.path().join("key");
        fs::create_dir(&path).unwrap();
        assert!(Key::open(&path).is_err());
        assert!(path.is_dir());
    }

    #[test]
    fn programs_starting_at_once_agree_on_the_key() {
        const STARTS: usize = 8;
        for _ in 0..20 {
            let folder = TempDir::new().unwrap();
            let path = folder.path().join("key");
            let barrier = Barrier::new(STARTS);
            let keys: Vec<_> = std::thread::scope(|scope| {
                let starts: Vec<_> = (0..STARTS)
                    .map(|_| {
                        scope.spawn(|| {
                            barrier.wait();
                            Key::open(&path).unwrap().0
                        })
                    })
                    .collect();
                starts
                    .into_iter()
                    .map(|start| start.join().unwrap())
                    .collect()
            });
            assert!(keys.iter().all(|key| *key == keys[0]));
        }
    }
}
