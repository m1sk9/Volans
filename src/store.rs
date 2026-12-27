use crate::media::ImageKind;
use crate::reconcile::{Found, Known, reconcile};
use crate::scan::{Fingerprint, Issue, IssueReason, Page, Previous, Scan, Work};
use crate::thumb::Size;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::path::Path;

const SCHEMA_V1: &str = "
    CREATE TABLE works (
        id TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        path BLOB NOT NULL,
        title TEXT NOT NULL,
        fingerprint BLOB NOT NULL,
        added_at INTEGER NOT NULL,
        missing_since INTEGER
    ) STRICT;
    CREATE UNIQUE INDEX works_present_path ON works (path) WHERE missing_since IS NULL;
    CREATE TABLE pages (
        work_id TEXT NOT NULL REFERENCES works (id),
        number INTEGER NOT NULL,
        name BLOB NOT NULL,
        size INTEGER NOT NULL,
        mtime_ns INTEGER NOT NULL,
        mime TEXT NOT NULL,
        PRIMARY KEY (work_id, number)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE progress (
        work_id TEXT PRIMARY KEY REFERENCES works (id),
        page INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE work_settings (
        work_id TEXT PRIMARY KEY REFERENCES works (id),
        direction TEXT NOT NULL
    ) STRICT;
    CREATE TABLE issues (
        path BLOB NOT NULL,
        reason TEXT NOT NULL,
        PRIMARY KEY (path, reason)
    ) STRICT, WITHOUT ROWID;
";
// `work_settings` stays although nothing uses it now: every work is right-bound,
// but choices saved by the first version are kept in case they come back.
const SCHEMA_V2: &str = "
    ALTER TABLE works ADD COLUMN cover_width INTEGER;
    ALTER TABLE works ADD COLUMN cover_height INTEGER;
";
const SCHEMA_VERSION: i64 = 2;
const IMAGES: &str = "images";
const COVERS: &str = "
    SELECT works.id, name, size, mtime_ns, mime, cover_width, cover_height
    FROM works JOIN pages ON work_id = works.id AND number = 1
    WHERE missing_since IS NULL";

#[derive(Debug)]
pub enum Error {
    Sqlite(rusqlite::Error),
    NewerSchema,
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sqlite(error) => write!(f, "sqlite: {error}"),
            Self::NewerSchema => f.write_str("the database was written by a newer version"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub path: Vec<u8>,
    pub title: String,
    pub page_count: u32,
    pub progress: Option<Progress>,
    pub cover: Option<Size>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub page: u32,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Details {
    pub title: String,
    pub page_count: u32,
    pub page: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageLocation {
    pub work_path: Vec<u8>,
    pub name: Vec<u8>,
    pub kind: ImageKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Update {
    Saved,
    UnknownWork,
    PageOutOfRange,
}

pub struct Store {
    connection: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let connection = Connection::open(path)?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        connection.pragma_update(None, "foreign_keys", true)?;
        let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        let missing = match version {
            0 => [SCHEMA_V1, SCHEMA_V2].concat(),
            1 => SCHEMA_V2.to_owned(),
            SCHEMA_VERSION => return Ok(Self { connection }),
            _ => return Err(Error::NewerSchema),
        };
        connection.execute_batch(&format!(
            "BEGIN; {missing} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
        ))?;
        Ok(Self { connection })
    }

    pub fn previous(&self) -> Result<Previous> {
        let mut statement = self.connection.prepare(
            "SELECT works.path, name, size, mtime_ns, mime, number, cover_width, cover_height
             FROM pages JOIN works ON works.id = work_id
             WHERE missing_since IS NULL",
        )?;
        let mut rows = statement.query([])?;
        let mut previous = Previous::default();
        while let Some(row) = rows.next()? {
            let mut path: Vec<u8> = row.get(0)?;
            let Some(page) = page_from_row(row, 1)? else {
                continue;
            };
            path.push(b'/');
            path.extend_from_slice(&page.name);
            if row.get::<_, u32>(5)? == 1
                && let Some(size) = size_from_row(row, 6)?
            {
                previous.covers.insert(path.clone(), size);
            }
            previous.pages.insert(path, page);
        }
        Ok(previous)
    }

    /// Returns whether anything was written.
    pub fn apply_scan(&mut self, scan: &Scan, now: i64) -> Result<bool> {
        let (rows, known): (Vec<Row>, Vec<Known>) = self
            .work_rows()?
            .into_iter()
            .filter(|(_, known)| known.missing || !undecided(scan, &known.path))
            .unzip();
        let found: Vec<_> = scan
            .works
            .iter()
            .map(|work| Found {
                path: &work.path,
                fingerprint: work.fingerprint,
            })
            .collect();
        let owners = reconcile(&known, &found);

        let transaction = self.connection.transaction()?;
        let before = transaction.total_changes();
        let mut stays = vec![false; known.len()];
        for (work, owner) in scan.works.iter().zip(&owners) {
            if let Some(at) = *owner {
                stays[at] = known[at].path == work.path;
            }
        }
        // Moved works leave the path index too: the path one of them takes over
        // may still belong to another until that one is updated.
        for ((row, known), stays) in rows.iter().zip(&known).zip(stays) {
            if !known.missing && !stays {
                transaction.execute(
                    "UPDATE works SET missing_since = ?2 WHERE id = ?1",
                    params![row.id, now],
                )?;
            }
        }
        for (work, owner) in scan.works.iter().zip(&owners) {
            match *owner {
                None => insert_work(&transaction, work, now)?,
                Some(at) => {
                    let (known, row) = (&known[at], &rows[at]);
                    if known.missing
                        || known.path != work.path
                        || known.fingerprint != work.fingerprint
                        || row.title != work.title
                        || row.cover != work.cover
                    {
                        transaction.execute(
                            "UPDATE works
                             SET path = ?2, title = ?3, fingerprint = ?4, cover_width = ?5,
                                 cover_height = ?6, missing_since = NULL
                             WHERE id = ?1",
                            params![
                                row.id,
                                work.path,
                                work.title,
                                &work.fingerprint[..],
                                work.cover.map(|cover| cover.width),
                                work.cover.map(|cover| cover.height),
                            ],
                        )?;
                    }
                    if pages(&transaction, &row.id)? != work.pages {
                        transaction
                            .execute("DELETE FROM pages WHERE work_id = ?1", params![row.id])?;
                        insert_pages(&transaction, &row.id, &work.pages)?;
                    }
                }
            }
        }
        if issues(&transaction)? != scan.issues {
            transaction.execute("DELETE FROM issues", [])?;
            for issue in &scan.issues {
                transaction.execute(
                    "INSERT INTO issues (path, reason) VALUES (?1, ?2)",
                    params![issue.path, issue.reason.code()],
                )?;
            }
        }
        let changed = transaction.total_changes() != before;
        transaction.commit()?;
        Ok(changed)
    }

    pub fn entries(&self) -> Result<Vec<Entry>> {
        let mut statement = self.connection.prepare(
            "SELECT id, path, title,
                    (SELECT COUNT(*) FROM pages WHERE work_id = id),
                    page, updated_at, cover_width, cover_height
             FROM works LEFT JOIN progress ON progress.work_id = id
             WHERE missing_since IS NULL",
        )?;
        let rows = statement.query_map([], |row| {
            let page_count: u32 = row.get(3)?;
            let page: Option<u32> = row.get(4)?;
            let updated_at: Option<i64> = row.get(5)?;
            Ok(Entry {
                id: row.get(0)?,
                path: row.get(1)?,
                title: row.get(2)?,
                page_count,
                progress: page.zip(updated_at).map(|(page, updated_at)| Progress {
                    page: page.min(page_count),
                    updated_at,
                }),
                cover: size_from_row(row, 6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn details(&self, id: &str) -> Result<Option<Details>> {
        Ok(self
            .connection
            .query_row(
                "SELECT title,
                        (SELECT COUNT(*) FROM pages WHERE work_id = id),
                        (SELECT page FROM progress WHERE work_id = id)
                 FROM works WHERE id = ?1 AND missing_since IS NULL",
                params![id],
                |row| {
                    let page_count: u32 = row.get(1)?;
                    let page: Option<u32> = row.get(2)?;
                    Ok(Details {
                        title: row.get(0)?,
                        page_count,
                        page: page.unwrap_or(1).min(page_count),
                    })
                },
            )
            .optional()?)
    }

    pub fn page(&self, id: &str, number: u32) -> Result<Option<PageLocation>> {
        let location = self
            .connection
            .query_row(
                "SELECT works.path, name, mime
                 FROM pages JOIN works ON works.id = work_id
                 WHERE work_id = ?1 AND number = ?2 AND missing_since IS NULL",
                params![id, number],
                |row| Ok((row.get(0)?, row.get(1)?, row.get::<_, String>(2)?)),
            )
            .optional()?;
        Ok(location.and_then(|(work_path, name, mime)| {
            Some(PageLocation {
                work_path,
                name,
                kind: ImageKind::from_mime(&mime)?,
            })
        }))
    }

    /// The first page and its size as displayed, if a thumbnail can be made from it.
    pub fn cover(&self, id: &str) -> Result<Option<(Page, Size)>> {
        let cover = self
            .connection
            .query_row(&format!("{COVERS} AND works.id = ?1"), params![id], |row| {
                Ok(page_from_row(row, 1)?.zip(size_from_row(row, 5)?))
            })
            .optional()?;
        Ok(cover.flatten())
    }

    /// The IDs and first pages of the works on the shelf.
    pub fn covers(&self) -> Result<Vec<(String, Page)>> {
        let mut statement = self.connection.prepare(COVERS)?;
        let rows =
            statement.query_map([], |row| Ok(Some(row.get(0)?).zip(page_from_row(row, 1)?)))?;
        Ok(rows
            .filter_map(rusqlite::Result::transpose)
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn update(&mut self, id: &str, page: u32, now: i64) -> Result<Update> {
        let Some(details) = self.details(id)? else {
            return Ok(Update::UnknownWork);
        };
        if page == 0 || page > details.page_count {
            return Ok(Update::PageOutOfRange);
        }
        self.connection.execute(
            "INSERT INTO progress (work_id, page, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (work_id) DO UPDATE
             SET page = excluded.page, updated_at = excluded.updated_at
             WHERE page <> excluded.page",
            params![id, page, now],
        )?;
        Ok(Update::Saved)
    }

    pub fn issues(&self) -> Result<Vec<Issue>> {
        issues(&self.connection)
    }

    fn work_rows(&self) -> Result<Vec<(Row, Known)>> {
        let mut statement = self.connection.prepare(
            "SELECT id, path, fingerprint, title, missing_since IS NOT NULL,
                    cover_width, cover_height
             FROM works ORDER BY missing_since IS NOT NULL, missing_since DESC, path",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                Row {
                    id: row.get(0)?,
                    title: row.get(3)?,
                    cover: size_from_row(row, 5)?,
                },
                Known {
                    path: row.get(1)?,
                    fingerprint: row.get::<_, Fingerprint>(2)?,
                    missing: row.get(4)?,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

struct Row {
    id: String,
    title: String,
    cover: Option<Size>,
}

/// The scan could not tell what became of this path, so it must stay as it is.
fn undecided(scan: &Scan, path: &[u8]) -> bool {
    scan.deferred.iter().any(|folder| folder == path)
        || scan.unreadable.iter().any(|folder| {
            path.strip_prefix(folder.as_slice())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/"))
        })
}

fn insert_work(transaction: &Transaction, work: &Work, now: i64) -> Result<()> {
    let id: String = transaction.query_row(
        "INSERT INTO works (id, kind, path, title, fingerprint, added_at, cover_width, cover_height)
         VALUES (lower(hex(randomblob(16))), ?1, ?2, ?3, ?4, ?5, ?6, ?7) RETURNING id",
        params![
            IMAGES,
            work.path,
            work.title,
            &work.fingerprint[..],
            now,
            work.cover.map(|cover| cover.width),
            work.cover.map(|cover| cover.height),
        ],
        |row| row.get(0),
    )?;
    insert_pages(transaction, &id, &work.pages)
}

fn insert_pages(transaction: &Transaction, id: &str, pages: &[Page]) -> Result<()> {
    let mut statement = transaction.prepare_cached(
        "INSERT INTO pages (work_id, number, name, size, mtime_ns, mime)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    for (number, page) in (1_i64..).zip(pages) {
        statement.execute(params![
            id,
            number,
            page.name,
            page.size,
            page.mtime_ns,
            page.kind.mime()
        ])?;
    }
    Ok(())
}

fn pages(connection: &Connection, id: &str) -> Result<Vec<Page>> {
    let mut statement = connection.prepare_cached(
        "SELECT name, size, mtime_ns, mime FROM pages WHERE work_id = ?1 ORDER BY number",
    )?;
    let mut rows = statement.query(params![id])?;
    let mut pages = Vec::new();
    while let Some(row) = rows.next()? {
        pages.extend(page_from_row(row, 0)?);
    }
    Ok(pages)
}

fn page_from_row(row: &rusqlite::Row, first: usize) -> rusqlite::Result<Option<Page>> {
    let Some(kind) = ImageKind::from_mime(&row.get::<_, String>(first + 3)?) else {
        return Ok(None);
    };
    Ok(Some(Page {
        name: row.get(first)?,
        size: row.get(first + 1)?,
        mtime_ns: row.get(first + 2)?,
        kind,
    }))
}

fn size_from_row(row: &rusqlite::Row, first: usize) -> rusqlite::Result<Option<Size>> {
    let width: Option<u32> = row.get(first)?;
    let height: Option<u32> = row.get(first + 1)?;
    Ok(width
        .zip(height)
        .map(|(width, height)| Size { width, height }))
}

fn issues(connection: &Connection) -> Result<Vec<Issue>> {
    let mut statement = connection.prepare("SELECT path, reason FROM issues")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut issues = Vec::new();
    for row in rows {
        let (path, reason) = row?;
        issues.extend(IssueReason::from_code(&reason).map(|reason| Issue { path, reason }));
    }
    issues.sort();
    Ok(issues)
}

#[cfg(test)]
mod tests {
    use super::*;

    const COVER: Size = Size {
        width: 30,
        height: 40,
    };

    fn work(path: &str, content: u8) -> Work {
        Work {
            path: path.into(),
            title: path.rsplit('/').next().unwrap().to_owned(),
            fingerprint: [content; 32],
            pages: (1..=3)
                .map(|number| Page {
                    name: format!("{number}.png").into(),
                    size: content.into(),
                    mtime_ns: 1,
                    kind: ImageKind::Png,
                })
                .collect(),
            cover: None,
        }
    }

    fn scan(works: Vec<Work>) -> Scan {
        Scan {
            works,
            ..Scan::default()
        }
    }

    fn open() -> (tempfile::TempDir, Store) {
        let data = tempfile::TempDir::new().unwrap();
        let store = Store::open(&data.path().join("shelf.db")).unwrap();
        (data, store)
    }

    fn id_at(store: &Store, path: &str) -> Option<String> {
        store
            .entries()
            .unwrap()
            .into_iter()
            .find(|entry| entry.path == path.as_bytes())
            .map(|entry| entry.id)
    }

    #[test]
    fn a_renamed_work_keeps_its_id_and_position() {
        let (_data, mut store) = open();
        store.apply_scan(&scan(vec![work("old", 1)]), 1).unwrap();
        let id = id_at(&store, "old").unwrap();
        store.update(&id, 2, 2).unwrap();

        store
            .apply_scan(&scan(vec![work("moved/new", 1)]), 3)
            .unwrap();

        assert_eq!(id_at(&store, "moved/new"), Some(id.clone()));
        let details = store.details(&id).unwrap().unwrap();
        assert_eq!(details.title, "new");
        assert_eq!(details.page, 2);
    }

    #[test]
    fn a_chain_of_renames_is_saved_in_any_scan_order() {
        for reversed in [false, true] {
            let (_data, mut store) = open();
            store
                .apply_scan(&scan(vec![work("a", 1), work("b", 2)]), 1)
                .unwrap();
            let (a, b) = (id_at(&store, "a").unwrap(), id_at(&store, "b").unwrap());

            let mut works = vec![work("b", 1), work("c", 2)];
            if reversed {
                works.reverse();
            }
            store.apply_scan(&scan(works), 2).unwrap();

            assert_eq!(id_at(&store, "b"), Some(a));
            assert_eq!(id_at(&store, "c"), Some(b));
        }
    }

    #[test]
    fn a_vanished_work_is_hidden_and_resumes_when_it_returns() {
        let (_data, mut store) = open();
        store.apply_scan(&scan(vec![work("a", 1)]), 1).unwrap();
        let id = id_at(&store, "a").unwrap();
        store.update(&id, 3, 2).unwrap();

        store.apply_scan(&scan(vec![]), 3).unwrap();
        assert!(store.entries().unwrap().is_empty());
        assert_eq!(store.details(&id).unwrap(), None);
        assert_eq!(store.page(&id, 1).unwrap(), None);

        store.apply_scan(&scan(vec![work("a", 1)]), 4).unwrap();
        assert_eq!(store.details(&id).unwrap().unwrap().page, 3);
    }

    #[test]
    fn a_work_the_scan_could_not_judge_stays_as_it_was() {
        let (_data, mut store) = open();
        store
            .apply_scan(&scan(vec![work("a", 1), work("dir/b", 2)]), 1)
            .unwrap();
        let before = store.entries().unwrap();

        let undecided = Scan {
            deferred: vec![b"a".to_vec()],
            unreadable: vec![b"dir".to_vec()],
            ..Scan::default()
        };
        assert!(!store.apply_scan(&undecided, 2).unwrap());

        assert_eq!(store.entries().unwrap(), before);
    }

    #[test]
    fn an_unchanged_library_writes_nothing() {
        let (_data, mut store) = open();
        let mut scan = scan(vec![work("a", 1)]);
        scan.issues.push(Issue {
            path: b"a/4.txt".to_vec(),
            reason: IssueReason::UnsupportedFormat,
        });

        assert!(store.apply_scan(&scan, 1).unwrap());
        assert!(!store.apply_scan(&scan, 2).unwrap());
    }

    #[test]
    fn the_position_is_clamped_when_pages_are_removed() {
        let (_data, mut store) = open();
        store.apply_scan(&scan(vec![work("a", 1)]), 1).unwrap();
        let id = id_at(&store, "a").unwrap();
        store.update(&id, 3, 2).unwrap();

        let mut shorter = work("a", 2);
        shorter.pages.truncate(2);
        store.apply_scan(&scan(vec![shorter]), 3).unwrap();

        assert_eq!(store.details(&id).unwrap().unwrap().page, 2);
    }

    #[test]
    fn updates_reject_unknown_works_and_pages_out_of_range() {
        let (_data, mut store) = open();
        store.apply_scan(&scan(vec![work("a", 1)]), 1).unwrap();
        let id = id_at(&store, "a").unwrap();

        assert_eq!(store.update("none", 1, 2).unwrap(), Update::UnknownWork);
        for page in [0, 4] {
            assert_eq!(store.update(&id, page, 2).unwrap(), Update::PageOutOfRange);
        }
        assert_eq!(store.entries().unwrap()[0].progress, None);
    }

    #[test]
    fn state_survives_reopening() {
        let (data, mut store) = open();
        store.apply_scan(&scan(vec![work("a", 1)]), 1).unwrap();
        let id = id_at(&store, "a").unwrap();
        store.update(&id, 2, 2).unwrap();
        drop(store);

        let store = Store::open(&data.path().join("shelf.db")).unwrap();

        assert_eq!(store.details(&id).unwrap().unwrap().page, 2);
    }

    #[test]
    fn a_database_from_the_first_version_keeps_its_positions() {
        let data = tempfile::TempDir::new().unwrap();
        let path = data.path().join("shelf.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(&format!(
            "{SCHEMA_V1} PRAGMA user_version = 1;
             INSERT INTO works (id, kind, path, title, fingerprint, added_at)
             VALUES ('one', 'images', CAST('a' AS BLOB), 'a', x'{}', 1);
             INSERT INTO pages VALUES
                 ('one', 1, CAST('1.png' AS BLOB), 1, 1, 'image/png'),
                 ('one', 2, CAST('2.png' AS BLOB), 1, 1, 'image/png'),
                 ('one', 3, CAST('3.png' AS BLOB), 1, 1, 'image/png');
             INSERT INTO progress VALUES ('one', 2, 5);
             INSERT INTO work_settings VALUES ('one', 'ltr');",
            "01".repeat(32)
        ))
        .unwrap();
        drop(old);

        let mut store = Store::open(&path).unwrap();
        assert_eq!(store.details("one").unwrap().unwrap().page, 2);
        assert_eq!(store.cover("one").unwrap(), None);

        let mut measured = work("a", 1);
        measured.cover = Some(COVER);
        assert!(store.apply_scan(&scan(vec![measured]), 6).unwrap());
        let entry = &store.entries().unwrap()[0];
        assert_eq!((entry.id.as_str(), entry.cover), ("one", Some(COVER)));
        assert_eq!(entry.progress.unwrap().page, 2);
    }

    #[test]
    fn the_size_of_the_cover_is_saved_and_offered_to_the_next_scan() {
        let (_data, mut store) = open();
        let mut measured = work("dir/a", 1);
        measured.cover = Some(COVER);
        let scan = scan(vec![measured]);
        store.apply_scan(&scan, 1).unwrap();

        let previous = store.previous().unwrap();
        assert_eq!(previous.pages.len(), 3);
        assert_eq!(previous.covers.len(), 1);
        assert_eq!(previous.covers[&b"dir/a/1.png"[..]], COVER);
        let id = id_at(&store, "dir/a").unwrap();
        let page = scan.works[0].pages[0].clone();
        assert_eq!(store.cover(&id).unwrap(), Some((page.clone(), COVER)));
        assert_eq!(store.covers().unwrap(), [(id, page)]);
        assert!(!store.apply_scan(&scan, 2).unwrap());
    }

    #[test]
    fn a_database_from_a_newer_version_is_refused() {
        let (data, store) = open();
        store
            .connection
            .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
        drop(store);

        assert!(matches!(
            Store::open(&data.path().join("shelf.db")),
            Err(Error::NewerSchema)
        ));
    }
}
