use crate::hide::{self, Place, Shelved, Veil};
use crate::media::ImageKind;
use crate::reconcile::{Found, Known, reconcile};
use crate::scan::{Content, Fingerprint, Issue, IssueReason, Page, Pdf, Previous, Scan, Work};
use crate::search;
use crate::thumb::{MAX_PIXELS, Size};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::collections::{BTreeSet, HashMap, HashSet};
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
// Shapes of pages stay NULL until the next scan measures them.
const SCHEMA_V3: &str = "
    ALTER TABLE works DROP COLUMN cover_width;
    ALTER TABLE works DROP COLUMN cover_height;
    ALTER TABLE works ADD COLUMN file_size INTEGER;
    ALTER TABLE works ADD COLUMN file_mtime_ns INTEGER;
    ALTER TABLE works ADD COLUMN page_count INTEGER;
    ALTER TABLE pages ADD COLUMN width INTEGER;
    ALTER TABLE pages ADD COLUMN height INTEGER;
    ALTER TABLE work_settings ADD COLUMN spread INTEGER NOT NULL DEFAULT 1;
    ALTER TABLE work_settings ADD COLUMN cover_alone INTEGER NOT NULL DEFAULT 1;
";
// `works.hidden` alone decides what is shown. The folders only hide the works
// that come into them: if they decided, renaming one would show its works.
const SCHEMA_V4: &str = "
    ALTER TABLE works ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;
    CREATE TABLE hidden_folders (
        path BLOB PRIMARY KEY
    ) STRICT, WITHOUT ROWID;
";
const SCHEMA_VERSION: i64 = 4;
const IMAGES: &str = "images";
const PDF: &str = "pdf";
/// A PDF is counted by the browser, so this only keeps nonsense out.
const MAX_PDF_PAGES: u32 = 100_000;
// `works.page_count` is only for PDF files.
const PAGE_COUNT: &str = "
    CASE kind WHEN 'pdf' THEN page_count
    ELSE (SELECT COUNT(*) FROM pages WHERE work_id = id) END";
const COVERS: &str = "
    SELECT works.id, name, size, mtime_ns, mime, width, height
    FROM works JOIN pages ON work_id = works.id AND number = 1
    WHERE missing_since IS NULL";

const PDFS: &str = "FROM works WHERE kind = 'pdf' AND missing_since IS NULL";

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

/// Which works to list. There is no default, so that no list forgets to choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Shown,
    Hidden,
    All,
}

impl Scope {
    fn includes(self, hidden: bool) -> bool {
        match self {
            Self::Shown => !hidden,
            Self::Hidden => hidden,
            Self::All => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub path: Vec<u8>,
    pub title: String,
    pub is_pdf: bool,
    /// `None` for a PDF that nobody has read yet.
    pub page_count: Option<u32>,
    pub progress: Option<Progress>,
    pub cover: Option<Size>,
    /// The version of a PDF that no browser has drawn a cover of yet. The
    /// database does not know, so this is `None` until the library fills it in.
    pub undrawn: Option<String>,
    pub hidden: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub page: u32,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Details {
    pub path: Vec<u8>,
    pub title: String,
    pub is_pdf: bool,
    pub page_count: Option<u32>,
    pub page: u32,
    pub settings: Settings,
    pub hidden: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub spread: bool,
    pub cover_alone: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Change {
    pub page: Option<u32>,
    /// Ignored except for a PDF, whose pages only the browser can count.
    pub page_count: Option<u32>,
    pub spread: Option<bool>,
    pub cover_alone: Option<bool>,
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

/// How a work or a folder was before it was hidden or shown, for taking that
/// back. Not the works that changed: a scan in between may find more of them,
/// and those have to return too.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Before {
    /// Whether anything is different now.
    pub changed: bool,
    /// The IDs of the works it could have changed and left as they were.
    pub kept: Vec<String>,
    /// Whether the folder had its rule.
    pub rule: bool,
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
            0 => [SCHEMA_V1, SCHEMA_V2, SCHEMA_V3, SCHEMA_V4].concat(),
            1 => [SCHEMA_V2, SCHEMA_V3, SCHEMA_V4].concat(),
            2 => [SCHEMA_V3, SCHEMA_V4].concat(),
            3 => SCHEMA_V4.to_owned(),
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
            "SELECT works.path, name, size, mtime_ns, mime, width, height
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
            previous.pages.insert(path, page);
        }
        for (row, known) in self.work_rows()? {
            if let Some(pdf) = row.pdf
                && !known.missing
            {
                previous.pdfs.insert(known.path, (pdf, known.fingerprint));
            }
        }
        Ok(previous)
    }

    /// Returns whether anything was written.
    pub fn apply_scan(&mut self, scan: &Scan, now: i64) -> Result<bool> {
        let folders = self.hidden_folders()?;
        let (judged, kept): (Vec<_>, Vec<_>) = self
            .work_rows()?
            .into_iter()
            .partition(|(_, known)| known.missing || !undecided(scan, &known.path));
        let (rows, known): (Vec<Row>, Vec<Known>) = judged.into_iter().unzip();
        let found: Vec<_> = scan
            .works
            .iter()
            .map(|work| Found {
                path: &work.path,
                fingerprint: work.fingerprint,
            })
            .collect();
        let owners = reconcile(&known, &found);
        let rules = follow_folders(folders, scan, &rows, &known, &owners, &kept);
        let enters = |work: &Work, owner: Option<&Known>| {
            let is_pdf = pdf_of(work).is_some();
            rules.iter().any(|rule| {
                hide::covers(&rule.now, &work.path, is_pdf)
                    && !owner.is_some_and(|known| {
                        !known.missing && hide::covers(&rule.was, &known.path, is_pdf)
                    })
            })
        };

        // A copy whose original is removed later, and a work that `reconcile` took
        // for another one with the same content, would be shown otherwise.
        let hidden: HashSet<Fingerprint> = rows
            .iter()
            .zip(&known)
            .chain(kept.iter().map(|(row, known)| (row, known)))
            .filter(|(row, _)| row.hidden)
            .map(|(_, known)| known.fingerprint)
            .collect();
        let hides = |work: &Work, owner: Option<&Known>| {
            let is_same = owner.is_some_and(|known| {
                !known.missing && known.path == work.path && known.fingerprint == work.fingerprint
            });
            !is_same && (hidden.contains(&work.fingerprint) || enters(work, owner))
        };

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
                None => insert_work(&transaction, work, hides(work, None), now)?,
                Some(at) => {
                    let (known, row) = (&known[at], &rows[at]);
                    if known.missing
                        || known.path != work.path
                        || known.fingerprint != work.fingerprint
                        || row.title != work.title
                        || row.pdf.as_ref() != pdf_of(work)
                    {
                        let pdf = pdf_of(work);
                        transaction.execute(
                            "UPDATE works
                             SET path = ?2, title = ?3, fingerprint = ?4, kind = ?5,
                                 file_size = ?6, file_mtime_ns = ?7, missing_since = NULL,
                                 page_count = CASE fingerprint WHEN ?4 THEN page_count END,
                                 hidden = hidden OR ?8
                             WHERE id = ?1",
                            params![
                                row.id,
                                work.path,
                                work.title,
                                &work.fingerprint[..],
                                kind_of(work),
                                pdf.map(|pdf| pdf.size),
                                pdf.map(|pdf| pdf.mtime_ns),
                                hides(work, Some(known)),
                            ],
                        )?;
                    }
                    if pages(&transaction, &row.id)? != pages_of(work) {
                        transaction
                            .execute("DELETE FROM pages WHERE work_id = ?1", params![row.id])?;
                        insert_pages(&transaction, &row.id, pages_of(work))?;
                    }
                }
            }
        }
        let was: BTreeSet<_> = rules.iter().map(|rule| &rule.was).collect();
        let now: BTreeSet<_> = rules.iter().map(|rule| &rule.now).collect();
        for path in was.difference(&now) {
            transaction.execute("DELETE FROM hidden_folders WHERE path = ?1", params![path])?;
        }
        for path in now.difference(&was) {
            transaction.execute("INSERT INTO hidden_folders VALUES (?1)", params![path])?;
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

    pub fn entries(&self, scope: Scope) -> Result<Vec<Entry>> {
        let mut statement = self.connection.prepare(&format!(
            "SELECT works.id, path, title, kind, {PAGE_COUNT}, page, updated_at,
                    cover.width, cover.height, hidden
             FROM works
             LEFT JOIN progress ON progress.work_id = works.id
             LEFT JOIN pages AS cover ON cover.work_id = works.id AND cover.number = 1
             WHERE missing_since IS NULL AND (?1 IS NULL OR hidden = ?1)"
        ))?;
        let hidden = match scope {
            Scope::Shown => Some(false),
            Scope::Hidden => Some(true),
            Scope::All => None,
        };
        let rows = statement.query_map(params![hidden], |row| {
            let page_count: Option<u32> = row.get(4)?;
            let page: Option<u32> = row.get(5)?;
            let updated_at: Option<i64> = row.get(6)?;
            Ok(Entry {
                id: row.get(0)?,
                path: row.get(1)?,
                title: row.get(2)?,
                is_pdf: row.get::<_, String>(3)? == PDF,
                page_count,
                progress: page.zip(updated_at).map(|(page, updated_at)| Progress {
                    page: page.min(page_count.unwrap_or(page)),
                    updated_at,
                }),
                cover: size_from_row(row, 7)?.filter(can_be_shrunk),
                undrawn: None,
                hidden: row.get(9)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn details(&self, id: &str) -> Result<Option<Details>> {
        Ok(self
            .connection
            .query_row(
                &format!(
                    "SELECT title, kind, {PAGE_COUNT}, path,
                            (SELECT page FROM progress WHERE work_id = id),
                            spread, cover_alone, hidden
                     FROM works LEFT JOIN work_settings ON work_id = id
                     WHERE id = ?1 AND missing_since IS NULL"
                ),
                params![id],
                |row| {
                    let page_count: Option<u32> = row.get(2)?;
                    let page = row.get::<_, Option<u32>>(4)?.unwrap_or(1);
                    Ok(Details {
                        path: row.get(3)?,
                        title: row.get(0)?,
                        is_pdf: row.get::<_, String>(1)? == PDF,
                        page_count,
                        page: page.min(page_count.unwrap_or(page)),
                        settings: Settings {
                            spread: row.get::<_, Option<bool>>(5)?.unwrap_or(true),
                            cover_alone: row.get::<_, Option<bool>>(6)?.unwrap_or(true),
                        },
                        hidden: row.get(7)?,
                    })
                },
            )
            .optional()?)
    }

    /// Numbers of the pages that are wider than they are tall.
    pub fn wide_pages(&self, id: &str) -> Result<Vec<u32>> {
        let mut statement = self.connection.prepare_cached(
            "SELECT number, width, height FROM pages WHERE work_id = ?1 ORDER BY number",
        )?;
        let rows =
            statement.query_map(params![id], |row| Ok((row.get(0)?, size_from_row(row, 1)?)))?;
        let mut wide = Vec::new();
        for row in rows {
            let (number, size) = row?;
            if size.is_some_and(Size::is_wide) {
                wide.push(number);
            }
        }
        Ok(wide)
    }

    /// The path of a PDF relative to the library, and the file as last scanned.
    pub fn pdf(&self, id: &str) -> Result<Option<(Vec<u8>, Pdf)>> {
        Ok(self
            .connection
            .query_row(
                &format!("SELECT path, file_size, file_mtime_ns {PDFS} AND id = ?1"),
                params![id],
                |row| Ok((row.get(0)?, pdf_from_row(row, 1)?)),
            )
            .optional()?)
    }

    /// The IDs and files of the PDFs in the library.
    pub fn pdfs(&self) -> Result<Vec<(String, Pdf)>> {
        let mut statement = self
            .connection
            .prepare(&format!("SELECT id, file_size, file_mtime_ns {PDFS}"))?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, pdf_from_row(row, 1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn search_sources(&self) -> Result<Vec<search::Source>> {
        let mut names: HashMap<String, Vec<Vec<u8>>> = HashMap::new();
        let mut statement = self
            .connection
            .prepare("SELECT work_id, name FROM pages ORDER BY work_id, number")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            names.entry(row.get(0)?).or_default().push(row.get(1)?);
        }
        let entries = self.entries(Scope::All)?.into_iter();
        Ok(entries
            .map(|entry| search::Source {
                files: names.remove(&entry.id).unwrap_or_default(),
                id: entry.id,
                path: entry.path,
                title: entry.title,
            })
            .collect())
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
                page_from_row(row, 1)
            })
            .optional()?;
        Ok(cover.flatten().and_then(|page: Page| {
            let size = page.shape.filter(can_be_shrunk)?;
            Some((page, size))
        }))
    }

    /// The IDs and first pages of the works in the library.
    pub fn covers(&self) -> Result<Vec<(String, Page)>> {
        let mut statement = self.connection.prepare(COVERS)?;
        let rows =
            statement.query_map([], |row| Ok(Some(row.get(0)?).zip(page_from_row(row, 1)?)))?;
        Ok(rows
            .filter_map(rusqlite::Result::transpose)
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn update(&mut self, id: &str, change: &Change, now: i64) -> Result<Update> {
        let Some(details) = self.details(id)? else {
            return Ok(Update::UnknownWork);
        };
        let page_count = if details.is_pdf {
            change.page_count.or(details.page_count)
        } else {
            details.page_count
        };
        let last = page_count.unwrap_or(MAX_PDF_PAGES);
        if last > MAX_PDF_PAGES.max(details.page_count.unwrap_or(0))
            || change.page.is_some_and(|page| page == 0 || page > last)
        {
            return Ok(Update::PageOutOfRange);
        }
        let transaction = self.connection.transaction()?;
        if details.is_pdf && page_count != details.page_count {
            transaction.execute(
                "UPDATE works SET page_count = ?2 WHERE id = ?1",
                params![id, page_count],
            )?;
        }
        if let Some(page) = change.page {
            transaction.execute(
                "INSERT INTO progress (work_id, page, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT (work_id) DO UPDATE
                 SET page = excluded.page, updated_at = excluded.updated_at
                 WHERE page <> excluded.page",
                params![id, page, now],
            )?;
        }
        let settings = Settings {
            spread: change.spread.unwrap_or(details.settings.spread),
            cover_alone: change.cover_alone.unwrap_or(details.settings.cover_alone),
        };
        if settings != details.settings {
            transaction.execute(
                "INSERT INTO work_settings (work_id, direction, spread, cover_alone)
                 VALUES (?1, 'rtl', ?2, ?3)
                 ON CONFLICT (work_id) DO UPDATE
                 SET spread = excluded.spread, cover_alone = excluded.cover_alone",
                params![id, settings.spread, settings.cover_alone],
            )?;
        }
        transaction.commit()?;
        Ok(Update::Saved)
    }

    /// Without what would name a work or an author that the scope leaves out.
    pub fn issues(&self, scope: Scope) -> Result<Vec<Issue>> {
        self.within(scope, issues(&self.connection)?, |issue| {
            // These are also reported for whole folders and PDFs.
            let may_be_work =
                matches!(issue.reason, IssueReason::Unreadable | IssueReason::TooDeep)
                    || issue.path.to_ascii_lowercase().ends_with(b".pdf");
            (&issue.path, may_be_work)
        })
    }

    /// How many of these works, known or not, belong to the scope.
    pub fn count_within(&self, scope: Scope, paths: &[Vec<u8>]) -> Result<usize> {
        let paths = paths.iter().collect();
        Ok(self.within(scope, paths, |path| (path, true))?.len())
    }

    /// `path_of` also tells whether the path may be that of a work.
    fn within<T>(
        &self,
        scope: Scope,
        mut items: Vec<T>,
        path_of: impl Fn(&T) -> (&[u8], bool),
    ) -> Result<Vec<T>> {
        if items.is_empty() || scope == Scope::All {
            return Ok(items);
        }
        let mut statement = self
            .connection
            .prepare("SELECT path, kind, hidden, missing_since IS NOT NULL FROM works")?;
        let works = statement
            .query_map([], |row| {
                Ok(Shelved {
                    path: row.get(0)?,
                    is_pdf: row.get::<_, String>(1)? == PDF,
                    hidden: row.get(2)?,
                    missing: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let folders = self.hidden_folders()?;
        let veil = Veil::new(&folders, &works);
        items.retain(|item| {
            let (path, may_be_work) = path_of(item);
            scope.includes(veil.hides(path, may_be_work))
        });
        Ok(items)
    }

    /// `None` when there is no such work.
    pub fn set_hidden(&mut self, id: &str, hidden: bool) -> Result<Option<Before>> {
        let Some(details) = self.details(id)? else {
            return Ok(None);
        };
        let transaction = self.connection.transaction()?;
        let scope = format!("SELECT id FROM works WHERE {SAME}");
        let mut kept = ids(&transaction, &scope, params![id])?;
        let changed = details.hidden != hidden;
        if changed {
            transaction.execute(
                "UPDATE works SET hidden = ?2 WHERE id = ?1",
                params![id, hidden],
            )?;
            let mut works = vec![id.to_owned()];
            if !hidden {
                works.extend(show_originals(&transaction, "id = ?1", params![id])?);
            }
            kept.retain(|id| !works.contains(id));
            transaction.commit()?;
        }
        Ok(Some(Before {
            changed,
            kept,
            rule: false,
        }))
    }

    /// Returns a work and those with its content to `hidden`, but for those
    /// that `set_hidden` `kept`. `false` when there is no such work; one that is
    /// missing is enough.
    pub fn take_back(&mut self, id: &str, hidden: bool, kept: &[String]) -> Result<bool> {
        let transaction = self.connection.transaction()?;
        let is_known = transaction
            .query_row("SELECT 1 FROM works WHERE id = ?1", params![id], |_| Ok(()))
            .optional()?
            .is_some();
        if is_known {
            let works = ids(
                &transaction,
                &format!("SELECT id FROM works WHERE hidden <> ?2 AND {SAME}"),
                params![id, hidden],
            )?;
            if set_but(&transaction, works, kept, hidden)? {
                transaction.commit()?;
            }
        }
        Ok(is_known)
    }

    /// Returns a folder to `hidden` and to the rule it had, but for the works
    /// that `set_folder_hidden` `kept`. Not the opposite call: showing an author
    /// again would show the books that were hidden one by one before.
    pub fn take_folder_back(&mut self, folder: &[u8], hidden: bool, before: &Before) -> Result<()> {
        let transaction = self.connection.transaction()?;
        let inside = [folder, b"/"].concat();
        // Showing reached the missing originals outside the folder as well.
        let scope = if hidden {
            sharing(true)
        } else {
            INSIDE.to_owned()
        };
        let works = ids(
            &transaction,
            &format!("SELECT id FROM works WHERE hidden <> ?3 AND {scope}"),
            params![folder, inside, hidden],
        )?;
        let is_set = set_but(&transaction, works, &before.kept, hidden)?;
        if set_rule(&transaction, folder, before.rule)? || is_set {
            transaction.commit()?;
        }
        Ok(())
    }

    /// The topmost folders whose works are hidden as they come in.
    pub fn hidden_folders(&self) -> Result<Vec<Vec<u8>>> {
        let mut statement = self.connection.prepare("SELECT path FROM hidden_folders")?;
        let rows = statement.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Hides or shows a topmost folder with every work in it, including those
    /// that are missing and may come back.
    pub fn set_folder_hidden(&mut self, folder: &[u8], hidden: bool) -> Result<Before> {
        let transaction = self.connection.transaction()?;
        let inside = [folder, b"/"].concat();
        let scope = if hidden {
            INSIDE.to_owned()
        } else {
            sharing(false)
        };
        let mut kept = ids(
            &transaction,
            &format!("SELECT id FROM works WHERE {scope}"),
            params![folder, inside],
        )?;
        let is_new = set_rule(&transaction, folder, hidden)?;
        let mut works = ids(
            &transaction,
            &format!("UPDATE works SET hidden = ?3 WHERE hidden <> ?3 AND {INSIDE} RETURNING id"),
            params![folder, inside, hidden],
        )?;
        if !hidden {
            works.extend(show_originals(
                &transaction,
                INSIDE,
                params![folder, inside],
            )?);
        }
        transaction.commit()?;
        let works: HashSet<_> = works.into_iter().collect();
        kept.retain(|id| !works.contains(id));
        Ok(Before {
            changed: is_new || !works.is_empty(),
            kept,
            rule: is_new != hidden,
        })
    }

    fn work_rows(&self) -> Result<Vec<(Row, Known)>> {
        let mut statement = self.connection.prepare(
            "SELECT id, path, fingerprint, title, missing_since IS NOT NULL,
                    file_size, file_mtime_ns, hidden
             FROM works ORDER BY missing_since IS NOT NULL, missing_since DESC, path",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                Row {
                    id: row.get(0)?,
                    title: row.get(3)?,
                    hidden: row.get(7)?,
                    pdf: row
                        .get::<_, Option<i64>>(5)?
                        .zip(row.get::<_, Option<i64>>(6)?)
                        .map(|(size, mtime_ns)| Pdf { size, mtime_ns }),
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

/// The works with the content of the work `?1`, and that work.
const SAME: &str = "(id = ?1 OR fingerprint = (SELECT fingerprint FROM works WHERE id = ?1))";

/// The works in the folder `?1`, whose path with a slash is `?2`.
const INSIDE: &str = "(substr(path, 1, length(?2)) = ?2 OR (path = ?1 AND kind <> 'pdf'))";

/// The works in a folder and those with the content of one that is there:
/// all that showing concerns, or only the missing ones, which it reaches.
fn sharing(only_missing: bool) -> String {
    let missing = if only_missing {
        "missing_since IS NOT NULL AND "
    } else {
        ""
    };
    format!(
        "({INSIDE} OR ({missing}fingerprint IN
             (SELECT fingerprint FROM works WHERE missing_since IS NULL AND {INSIDE})))"
    )
}

/// Shows the missing works with the content of those shown again. Nobody can
/// reach them, and a hidden one would hide its copy at the next rename.
fn show_originals(
    transaction: &Transaction,
    shown: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<String>> {
    // Only the content of what is there: that of a missing work would show a
    // hidden book of another author that has nothing to do with this one.
    ids(
        transaction,
        &format!(
            "UPDATE works SET hidden = 0
             WHERE hidden = 1 AND missing_since IS NOT NULL
               AND fingerprint IN
                   (SELECT fingerprint FROM works WHERE missing_since IS NULL AND {shown})
             RETURNING id"
        ),
        params,
    )
}

/// Sets `works` to `hidden` but for those in `kept`, and tells whether any was.
fn set_but(
    transaction: &Transaction,
    works: Vec<String>,
    kept: &[String],
    hidden: bool,
) -> Result<bool> {
    let kept: HashSet<&str> = kept.iter().map(String::as_str).collect();
    let mut is_set = false;
    for id in works.iter().filter(|id| !kept.contains(id.as_str())) {
        transaction.execute(
            "UPDATE works SET hidden = ?2 WHERE id = ?1",
            params![id, hidden],
        )?;
        is_set = true;
    }
    Ok(is_set)
}

/// The IDs that a statement returns.
fn ids(transaction: &Transaction, sql: &str, params: impl rusqlite::Params) -> Result<Vec<String>> {
    let mut statement = transaction.prepare(sql)?;
    let rows = statement.query_map(params, |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Returns whether the rule of a folder was added or removed.
fn set_rule(transaction: &Transaction, folder: &[u8], hidden: bool) -> Result<bool> {
    let rules = transaction.execute(
        if hidden {
            "INSERT OR IGNORE INTO hidden_folders VALUES (?1)"
        } else {
            "DELETE FROM hidden_folders WHERE path = ?1"
        },
        params![folder],
    )?;
    Ok(rules > 0)
}

struct Row {
    id: String,
    title: String,
    pdf: Option<Pdf>,
    hidden: bool,
}

/// A hidden folder before and after a scan.
struct Rule {
    was: Vec<u8>,
    now: Vec<u8>,
}

fn follow_folders(
    folders: Vec<Vec<u8>>,
    scan: &Scan,
    rows: &[Row],
    known: &[Known],
    owners: &[Option<usize>],
    kept: &[(Row, Known)],
) -> Vec<Rule> {
    if folders.is_empty() {
        return Vec::new();
    }
    let found = scan.works.iter().zip(owners).map(|(work, owner)| Place {
        from: owner.map(|at| known[at].path.as_slice()),
        to: &work.path,
        is_pdf: pdf_of(work).is_some(),
        hidden: owner.is_some_and(|at| rows[at].hidden),
    });
    let kept = kept.iter().map(|(row, known)| Place {
        from: Some(&known.path),
        to: &known.path,
        is_pdf: row.pdf.is_some(),
        hidden: row.hidden,
    });
    let places: Vec<_> = found.chain(kept).collect();
    let issues = scan.issues.iter().map(|issue| &issue.path);
    let left: Vec<_> = issues
        .chain(&scan.deferred)
        .chain(&scan.unreadable)
        .map(Vec::as_slice)
        .collect();
    folders
        .into_iter()
        .map(|was| Rule {
            now: hide::follow(&was, &places, &left).unwrap_or_else(|| was.clone()),
            was,
        })
        .collect()
}

fn kind_of(work: &Work) -> &'static str {
    match work.content {
        Content::Images(_) => IMAGES,
        Content::Pdf(_) => PDF,
    }
}

fn pages_of(work: &Work) -> &[Page] {
    match &work.content {
        Content::Images(pages) => pages,
        Content::Pdf(_) => &[],
    }
}

fn pdf_of(work: &Work) -> Option<&Pdf> {
    match &work.content {
        Content::Images(_) => None,
        Content::Pdf(pdf) => Some(pdf),
    }
}

fn can_be_shrunk(size: &Size) -> bool {
    size.pixels() <= MAX_PIXELS
}

/// The scan could not tell what became of this path, so it must stay as it is.
fn undecided(scan: &Scan, path: &[u8]) -> bool {
    scan.deferred.iter().any(|folder| folder == path)
        || scan.unreadable.iter().any(|folder| {
            path.strip_prefix(folder.as_slice())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/"))
        })
}

fn insert_work(transaction: &Transaction, work: &Work, hidden: bool, now: i64) -> Result<()> {
    let pdf = pdf_of(work);
    let id: String = transaction.query_row(
        "INSERT INTO works
             (id, kind, path, title, fingerprint, added_at, file_size, file_mtime_ns,
              hidden)
         VALUES (lower(hex(randomblob(16))), ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) RETURNING id",
        params![
            kind_of(work),
            work.path,
            work.title,
            &work.fingerprint[..],
            now,
            pdf.map(|pdf| pdf.size),
            pdf.map(|pdf| pdf.mtime_ns),
            hidden,
        ],
        |row| row.get(0),
    )?;
    insert_pages(transaction, &id, pages_of(work))
}

fn insert_pages(transaction: &Transaction, id: &str, pages: &[Page]) -> Result<()> {
    let mut statement = transaction.prepare_cached(
        "INSERT INTO pages (work_id, number, name, size, mtime_ns, mime, width, height)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;
    for (number, page) in (1_i64..).zip(pages) {
        statement.execute(params![
            id,
            number,
            page.name,
            page.size,
            page.mtime_ns,
            page.kind.mime(),
            page.shape.map(|shape| shape.width),
            page.shape.map(|shape| shape.height),
        ])?;
    }
    Ok(())
}

fn pages(connection: &Connection, id: &str) -> Result<Vec<Page>> {
    let mut statement = connection.prepare_cached(
        "SELECT name, size, mtime_ns, mime, width, height
         FROM pages WHERE work_id = ?1 ORDER BY number",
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
        shape: size_from_row(row, first + 4)?,
    }))
}

fn pdf_from_row(row: &rusqlite::Row, first: usize) -> rusqlite::Result<Pdf> {
    Ok(Pdf {
        size: row.get(first)?,
        mtime_ns: row.get(first + 1)?,
    })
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
            content: Content::Images(
                (1..=3)
                    .map(|number| Page {
                        name: format!("{number}.png").into(),
                        size: content.into(),
                        mtime_ns: 1,
                        kind: ImageKind::Png,
                        shape: Some(COVER),
                    })
                    .collect(),
            ),
        }
    }

    fn pdf(path: &str, content: u8) -> Work {
        Work {
            content: Content::Pdf(Pdf {
                size: content.into(),
                mtime_ns: 1,
            }),
            ..work(path, content)
        }
    }

    fn to_page(page: u32) -> Change {
        Change {
            page: Some(page),
            ..Change::default()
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
        let store = Store::open(&data.path().join("volans.db")).unwrap();
        (data, store)
    }

    fn id_at(store: &Store, path: &str) -> Option<String> {
        store
            .entries(Scope::All)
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
        store.update(&id, &to_page(2), 2).unwrap();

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
        store.update(&id, &to_page(3), 2).unwrap();

        store.apply_scan(&scan(vec![]), 3).unwrap();
        assert!(store.entries(Scope::All).unwrap().is_empty());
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
        let before = store.entries(Scope::All).unwrap();

        let undecided = Scan {
            deferred: vec![b"a".to_vec()],
            unreadable: vec![b"dir".to_vec()],
            ..Scan::default()
        };
        assert!(!store.apply_scan(&undecided, 2).unwrap());

        assert_eq!(store.entries(Scope::All).unwrap(), before);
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
        store.update(&id, &to_page(3), 2).unwrap();

        let mut shorter = work("a", 2);
        shorter.content = Content::Images(pages_of(&shorter)[..2].to_vec());
        store.apply_scan(&scan(vec![shorter]), 3).unwrap();

        assert_eq!(store.details(&id).unwrap().unwrap().page, 2);
    }

    #[test]
    fn updates_reject_unknown_works_and_pages_out_of_range() {
        let (_data, mut store) = open();
        store.apply_scan(&scan(vec![work("a", 1)]), 1).unwrap();
        let id = id_at(&store, "a").unwrap();

        assert_eq!(
            store.update("none", &to_page(1), 2).unwrap(),
            Update::UnknownWork
        );
        for page in [0, 4] {
            assert_eq!(
                store.update(&id, &to_page(page), 2).unwrap(),
                Update::PageOutOfRange
            );
        }
        assert_eq!(store.entries(Scope::All).unwrap()[0].progress, None);
    }

    #[test]
    fn state_survives_reopening() {
        let (data, mut store) = open();
        store.apply_scan(&scan(vec![work("a", 1)]), 1).unwrap();
        let id = id_at(&store, "a").unwrap();
        store.update(&id, &to_page(2), 2).unwrap();
        drop(store);

        let store = Store::open(&data.path().join("volans.db")).unwrap();

        assert_eq!(store.details(&id).unwrap().unwrap().page, 2);
    }

    #[test]
    fn databases_from_earlier_versions_keep_positions_and_get_measured() {
        for (version, schema) in [
            (1, SCHEMA_V1.to_owned()),
            (2, [SCHEMA_V1, SCHEMA_V2].concat()),
            (3, [SCHEMA_V1, SCHEMA_V2, SCHEMA_V3].concat()),
        ] {
            let data = tempfile::TempDir::new().unwrap();
            let path = data.path().join("volans.db");
            let old = Connection::open(&path).unwrap();
            old.execute_batch(&format!(
                "{schema} PRAGMA user_version = {version};
                 INSERT INTO works (id, kind, path, title, fingerprint, added_at)
                 VALUES ('one', 'images', CAST('a' AS BLOB), 'a', x'{}', 1);
                 INSERT INTO pages (work_id, number, name, size, mtime_ns, mime) VALUES
                     ('one', 1, CAST('1.png' AS BLOB), 1, 1, 'image/png'),
                     ('one', 2, CAST('2.png' AS BLOB), 1, 1, 'image/png'),
                     ('one', 3, CAST('3.png' AS BLOB), 1, 1, 'image/png');
                 INSERT INTO progress VALUES ('one', 2, 5);
                 INSERT INTO work_settings (work_id, direction) VALUES ('one', 'ltr');",
                "01".repeat(32)
            ))
            .unwrap();
            drop(old);

            let mut store = Store::open(&path).unwrap();
            let details = store.details("one").unwrap().unwrap();
            assert_eq!(details.page, 2);
            assert!(details.settings.spread && details.settings.cover_alone);
            assert!(!details.hidden && store.hidden_folders().unwrap().is_empty());
            assert_eq!(store.cover("one").unwrap(), None);

            assert!(store.apply_scan(&scan(vec![work("a", 1)]), 6).unwrap());
            let entry = &store.entries(Scope::All).unwrap()[0];
            assert_eq!((entry.id.as_str(), entry.cover), ("one", Some(COVER)));
            assert_eq!(entry.progress.unwrap().page, 2);
        }
    }

    #[test]
    fn shapes_are_saved_and_offered_to_the_next_scan() {
        let (_data, mut store) = open();
        let mut mixed = work("dir/a", 1);
        let mut pages = pages_of(&mixed).to_vec();
        pages[1].shape = Some(Size {
            width: 50,
            height: 40,
        });
        pages[2].shape = None;
        mixed.content = Content::Images(pages.clone());
        let scan = scan(vec![mixed, pdf("b.pdf", 7)]);
        store.apply_scan(&scan, 1).unwrap();

        let previous = store.previous().unwrap();
        assert_eq!(previous.pages.len(), 3);
        assert_eq!(previous.pages[&b"dir/a/2.png"[..]], pages[1]);
        assert_eq!(previous.pdfs.len(), 1);
        assert_eq!(previous.pdfs[&b"b.pdf"[..]].1, [7; 32]);
        let id = id_at(&store, "dir/a").unwrap();
        assert_eq!(store.wide_pages(&id).unwrap(), [2]);
        assert_eq!(store.cover(&id).unwrap(), Some((pages[0].clone(), COVER)));
        assert_eq!(store.covers().unwrap(), [(id, pages[0].clone())]);
        assert!(!store.apply_scan(&scan, 2).unwrap());
    }

    #[test]
    fn a_cover_too_large_to_shrink_is_not_offered() {
        let (_data, mut store) = open();
        let mut huge = work("a", 1);
        let mut pages = pages_of(&huge).to_vec();
        pages[0].shape = Some(Size {
            width: 10_000,
            height: 10_000,
        });
        huge.content = Content::Images(pages);
        store.apply_scan(&scan(vec![huge]), 1).unwrap();

        assert_eq!(store.entries(Scope::All).unwrap()[0].cover, None);
        assert_eq!(store.cover(&id_at(&store, "a").unwrap()).unwrap(), None);
    }

    #[test]
    fn a_pdf_is_counted_by_the_browser_until_its_content_changes() {
        let (_data, mut store) = open();
        store
            .apply_scan(&scan(vec![pdf("a.pdf", 1), work("b", 2)]), 1)
            .unwrap();
        let id = id_at(&store, "a.pdf").unwrap();
        assert_eq!(store.details(&id).unwrap().unwrap().page_count, None);
        assert_eq!(store.pdf(&id).unwrap().unwrap().0, b"a.pdf");
        assert_eq!(store.page(&id, 1).unwrap(), None);

        let change = Change {
            page: Some(5),
            page_count: Some(9),
            ..Change::default()
        };
        assert_eq!(store.update(&id, &change, 2).unwrap(), Update::Saved);
        assert_eq!(
            store.update(&id, &to_page(10), 2).unwrap(),
            Update::PageOutOfRange
        );
        let images = id_at(&store, "b").unwrap();
        assert_eq!(
            store.update(&images, &change, 2).unwrap(),
            Update::PageOutOfRange
        );
        assert_eq!(store.pdf(&images).unwrap(), None);

        store
            .apply_scan(&scan(vec![pdf("moved/new.pdf", 1)]), 3)
            .unwrap();
        let details = store.details(&id).unwrap().unwrap();
        assert_eq!((details.page, details.page_count), (5, Some(9)));

        store
            .apply_scan(&scan(vec![pdf("moved/new.pdf", 4)]), 4)
            .unwrap();
        let details = store.details(&id).unwrap().unwrap();
        assert_eq!((details.page, details.page_count), (5, None));
    }

    #[test]
    fn settings_belong_to_one_work_and_do_not_touch_the_position() {
        let (_data, mut store) = open();
        store
            .apply_scan(&scan(vec![work("a", 1), work("b", 2)]), 1)
            .unwrap();
        let (a, b) = (id_at(&store, "a").unwrap(), id_at(&store, "b").unwrap());
        for change in [
            Change {
                spread: Some(false),
                ..Change::default()
            },
            Change {
                cover_alone: Some(false),
                ..Change::default()
            },
        ] {
            store.update(&a, &change, 2).unwrap();
        }

        let settings = store.details(&a).unwrap().unwrap().settings;
        assert!(!settings.spread && !settings.cover_alone);
        assert!(store.details(&b).unwrap().unwrap().settings.spread);
        assert!(
            store
                .entries(Scope::All)
                .unwrap()
                .iter()
                .all(|e| e.progress.is_none())
        );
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
            Store::open(&data.path().join("volans.db")),
            Err(Error::NewerSchema)
        ));
    }

    fn paths(store: &Store, scope: Scope) -> Vec<String> {
        let entries = store.entries(scope).unwrap().into_iter();
        let mut paths: Vec<_> = entries
            .map(|entry| String::from_utf8(entry.path).unwrap())
            .collect();
        paths.sort();
        paths
    }

    fn folders(store: &Store) -> Vec<String> {
        let folders = store.hidden_folders().unwrap().into_iter();
        folders
            .map(|path| String::from_utf8(path).unwrap())
            .collect()
    }

    fn issue(path: &str) -> Issue {
        Issue {
            path: path.into(),
            reason: IssueReason::Empty,
        }
    }

    #[test]
    fn a_hidden_work_is_only_in_the_scopes_that_include_it() {
        let (_data, mut store) = open();
        let works = vec![work("a/x", 1), work("b/y", 2)];
        store.apply_scan(&scan(works), 1).unwrap();
        let id = id_at(&store, "a/x").unwrap();

        assert!(store.set_hidden(&id, true).unwrap().is_some());
        assert_eq!(paths(&store, Scope::Shown), ["b/y"]);
        assert_eq!(paths(&store, Scope::Hidden), ["a/x"]);
        assert_eq!(paths(&store, Scope::All), ["a/x", "b/y"]);
        assert!(store.details(&id).unwrap().unwrap().hidden);

        assert!(store.set_hidden(&id, false).unwrap().is_some());
        assert_eq!(paths(&store, Scope::Hidden), [] as [&str; 0]);
        assert!(store.set_hidden("none", true).unwrap().is_none());
    }

    #[test]
    fn a_work_stays_hidden_when_it_moves_changes_or_returns() {
        let (_data, mut store) = open();
        store.apply_scan(&scan(vec![work("a/x", 1)]), 1).unwrap();
        let id = id_at(&store, "a/x").unwrap();
        store.set_hidden(&id, true).unwrap();
        for works in [
            vec![work("b/renamed", 1)],
            vec![work("b/renamed", 2)],
            vec![],
            vec![work("b/renamed", 2)],
            vec![],
            vec![work("c", 2)],
        ] {
            store.apply_scan(&scan(works), 2).unwrap();
            assert!(store.entries(Scope::Shown).unwrap().is_empty());
        }
        assert_eq!(id_at(&store, "c"), Some(id));
    }

    #[test]
    fn a_hidden_folder_hides_every_work_that_comes_into_it() {
        let (_data, mut store) = open();
        let works = vec![work("a/x", 1), work("ab/y", 2), work("c/z", 3), pdf("a", 4)];
        store.apply_scan(&scan(works), 1).unwrap();
        store.set_folder_hidden(b"a", true).unwrap();
        assert_eq!(paths(&store, Scope::Hidden), ["a/x"]);

        let works = vec![
            work("a/x", 1),
            work("a/new", 5),
            work("a/series/z", 3),
            work("ab/y", 2),
        ];
        store.apply_scan(&scan(works), 2).unwrap();
        assert_eq!(paths(&store, Scope::Hidden), ["a/new", "a/series/z", "a/x"]);
        assert_eq!(paths(&store, Scope::Shown), ["ab/y"]);
    }

    #[test]
    fn a_work_shown_on_its_own_in_a_hidden_folder_stays_shown() {
        let (_data, mut store) = open();
        let works = vec![work("a/x", 1), work("a/y", 2)];
        store.apply_scan(&scan(works), 1).unwrap();
        store.set_folder_hidden(b"a", true).unwrap();
        let id = id_at(&store, "a/x").unwrap();
        store.set_hidden(&id, false).unwrap();

        for works in [
            vec![work("a/x", 1), work("a/y", 2)],
            vec![work("a/renamed", 1), work("a/y", 2)],
            vec![work("b/renamed", 1), work("b/y", 2)],
        ] {
            store.apply_scan(&scan(works), 2).unwrap();
            assert_eq!(store.entries(Scope::Shown).unwrap()[0].id, id);
        }
        assert_eq!(folders(&store), ["b"]);

        // Out of the folder and into another hidden one it is like any other.
        store.apply_scan(&scan(vec![work("c/x", 1)]), 3).unwrap();
        store.set_folder_hidden(b"d", true).unwrap();
        store.apply_scan(&scan(vec![work("d/x", 1)]), 4).unwrap();
        assert!(store.entries(Scope::Shown).unwrap().is_empty());
    }

    #[test]
    fn a_hidden_folder_is_followed_to_its_new_name() {
        let (_data, mut store) = open();
        let works = vec![work("a/x", 1), pdf("a/y.pdf", 2)];
        store.apply_scan(&scan(works), 1).unwrap();
        store.set_folder_hidden(b"a", true).unwrap();

        let works = vec![work("b/x", 1), pdf("b/y.pdf", 2), work("b/new", 3)];
        store.apply_scan(&scan(works.clone()), 2).unwrap();
        assert_eq!(folders(&store), ["b"]);
        assert!(store.entries(Scope::Shown).unwrap().is_empty());

        let works = [works, vec![work("b/later", 4), work("a/x", 5)]].concat();
        store.apply_scan(&scan(works), 3).unwrap();
        assert_eq!(paths(&store, Scope::Shown), ["a/x"]);
    }

    #[test]
    fn a_hidden_folder_copied_to_a_new_name_is_followed_once_the_copy_is_done() {
        let (_data, mut store) = open();
        let works = vec![work("a/x", 1), work("a/y", 2)];
        store.apply_scan(&scan(works), 1).unwrap();
        store.set_folder_hidden(b"a", true).unwrap();

        let copying = |found: Vec<Work>, deferred: &[&str]| Scan {
            deferred: deferred.iter().map(|&path| path.into()).collect(),
            ..scan(found)
        };
        for (scan, folder) in [
            (copying(vec![], &["b/x", "b/y"]), "a"),
            (copying(vec![work("b/x", 1)], &["b/y"]), "b"),
            (copying(vec![work("b/x", 1), work("b/y", 2)], &[]), "b"),
            (
                copying(vec![work("b/x", 1), work("b/y", 2), work("b/z", 3)], &[]),
                "b",
            ),
        ] {
            store.apply_scan(&scan, 2).unwrap();
            assert_eq!(folders(&store), [folder]);
            assert!(store.entries(Scope::Shown).unwrap().is_empty());
        }
    }

    fn hidden_paths(store: &Store) -> Vec<String> {
        let mut statement = store
            .connection
            .prepare("SELECT path FROM works WHERE hidden = 1 ORDER BY path")
            .unwrap();
        let paths = statement
            .query_map([], |row| row.get::<_, Vec<u8>>(0))
            .unwrap();
        paths
            .map(|path| String::from_utf8(path.unwrap()).unwrap())
            .collect()
    }

    #[test]
    fn taking_back_a_hidden_author_shows_all_but_what_was_hidden_before() {
        let (_data, mut store) = open();
        let works = vec![work("a/x", 1), work("a/y", 2), work("b/z", 3)];
        store.apply_scan(&scan(works.clone()), 1).unwrap();
        let kept = id_at(&store, "a/x").unwrap();
        store.set_hidden(&kept, true).unwrap();

        let before = store.set_folder_hidden(b"a", true).unwrap();
        assert_eq!(
            before,
            Before {
                changed: true,
                kept: vec![kept],
                rule: false
            }
        );
        let found = [works, vec![work("a/new", 4)]].concat();
        store.apply_scan(&scan(found), 2).unwrap();
        assert_eq!(hidden_paths(&store), ["a/new", "a/x", "a/y"]);
        store.take_folder_back(b"a", false, &before).unwrap();

        assert_eq!(hidden_paths(&store), ["a/x"]);
        assert!(folders(&store).is_empty());
    }

    #[test]
    fn taking_back_a_shown_author_hides_all_but_what_was_shown_before() {
        let (_data, mut store) = open();
        let works = vec![work("a/x", 1), work("a/y", 2)];
        store.apply_scan(&scan(works.clone()), 1).unwrap();
        store.set_folder_hidden(b"a", true).unwrap();
        let shown = id_at(&store, "a/x").unwrap();
        store.set_hidden(&shown, false).unwrap();

        let before = store.set_folder_hidden(b"a", false).unwrap();
        assert_eq!(
            before,
            Before {
                changed: true,
                kept: vec![shown],
                rule: true
            }
        );
        let found = [works, vec![work("a/new", 4)]].concat();
        store.apply_scan(&scan(found), 2).unwrap();
        assert_eq!(paths(&store, Scope::Shown), ["a/new", "a/x", "a/y"]);
        store.take_folder_back(b"a", true, &before).unwrap();

        assert_eq!(paths(&store, Scope::Shown), ["a/x"]);
        assert_eq!(hidden_paths(&store), ["a/new", "a/y"]);
        assert_eq!(folders(&store), ["a"]);
    }

    #[test]
    fn taking_back_a_shown_author_hides_the_missing_originals_it_showed_and_no_others() {
        let (_data, mut store) = open();
        let all = vec![work("a/x", 1), work("b/x", 1), work("c/x", 1)];
        store.apply_scan(&scan(all), 1).unwrap();
        store.set_folder_hidden(b"a", true).unwrap();
        let original = id_at(&store, "b/x").unwrap();
        store.set_hidden(&original, true).unwrap();

        let before = store.set_folder_hidden(b"a", false).unwrap();
        store.apply_scan(&scan(vec![work("a/x", 1)]), 2).unwrap();
        store.take_folder_back(b"a", true, &before).unwrap();
        // `b/x` was there and stayed hidden, `c/x` was shown before.
        assert_eq!(hidden_paths(&store), ["a/x", "b/x"]);
    }

    #[test]
    fn taking_back_a_shown_book_hides_its_missing_original_and_a_copy_found_since() {
        let (_data, mut store) = open();
        store.apply_scan(&scan(vec![work("a/x", 1)]), 1).unwrap();
        let original = id_at(&store, "a/x").unwrap();
        store.set_hidden(&original, true).unwrap();
        let both = vec![work("a/x", 1), work("b/copy", 1), work("c/other", 2)];
        store.apply_scan(&scan(both), 2).unwrap();
        let there = vec![work("b/copy", 1), work("c/other", 2)];
        store.apply_scan(&scan(there.clone()), 3).unwrap();
        assert_eq!(hidden_paths(&store), ["a/x", "b/copy"]);
        let copy = id_at(&store, "b/copy").unwrap();

        let before = store.set_hidden(&copy, false).unwrap().unwrap();
        assert!(before.changed && before.kept.is_empty());
        assert!(hidden_paths(&store).is_empty());
        // The first takes the place of the original, the second is new.
        let found = [there, vec![work("d/new", 1), work("e/new", 1)]].concat();
        store.apply_scan(&scan(found), 4).unwrap();
        assert!(store.take_back(&copy, true, &before.kept).unwrap());

        assert_eq!(hidden_paths(&store), ["b/copy", "d/new", "e/new"]);
    }

    #[test]
    fn taking_back_a_hidden_book_shows_a_copy_found_since_but_not_one_hidden_since() {
        let (_data, mut store) = open();
        let works = vec![work("a/x", 1), work("b/same", 1)];
        store.apply_scan(&scan(works.clone()), 1).unwrap();
        let id = id_at(&store, "a/x").unwrap();
        let same = id_at(&store, "b/same").unwrap();

        let before = store.set_hidden(&id, true).unwrap().unwrap();
        assert_eq!(before.kept, std::slice::from_ref(&same));
        let found = [works, vec![work("c/new", 1)]].concat();
        store.apply_scan(&scan(found), 2).unwrap();
        store.set_hidden(&same, true).unwrap();
        assert_eq!(hidden_paths(&store), ["a/x", "b/same", "c/new"]);
        assert!(store.take_back(&id, false, &before.kept).unwrap());

        assert_eq!(hidden_paths(&store), ["b/same"]);
    }

    #[test]
    fn a_book_that_is_missing_can_be_taken_back_and_an_unknown_one_cannot() {
        let (_data, mut store) = open();
        store.apply_scan(&scan(vec![work("a/x", 1)]), 1).unwrap();
        let id = id_at(&store, "a/x").unwrap();
        store.set_hidden(&id, true).unwrap();
        let before = store.set_hidden(&id, false).unwrap().unwrap();
        store.apply_scan(&scan(Vec::new()), 2).unwrap();

        assert!(store.set_hidden(&id, true).unwrap().is_none());
        assert!(store.take_back(&id, true, &before.kept).unwrap());
        assert_eq!(hidden_paths(&store), ["a/x"]);
        assert!(!store.take_back("none", true, &[]).unwrap());
    }

    #[test]
    fn showing_an_author_leaves_a_hidden_book_elsewhere_with_the_content_of_a_missing_one() {
        let (_data, mut store) = open();
        let works = vec![work("a/gone", 1), work("a/x", 2), work("c/s", 1)];
        store.apply_scan(&scan(works), 1).unwrap();
        let elsewhere = id_at(&store, "c/s").unwrap();
        store.set_hidden(&elsewhere, true).unwrap();
        store.apply_scan(&scan(vec![work("a/x", 2)]), 2).unwrap();

        store.set_folder_hidden(b"a", true).unwrap();
        store.set_folder_hidden(b"a", false).unwrap();

        assert_eq!(hidden_paths(&store), ["c/s"]);
    }

    #[test]
    fn hiding_what_is_hidden_changes_nothing_and_writes_nothing() {
        let (_data, mut store) = open();
        store.apply_scan(&scan(vec![work("a/x", 1)]), 1).unwrap();
        let id = id_at(&store, "a/x").unwrap();
        store.set_folder_hidden(b"a", true).unwrap();
        let writes = store.connection.total_changes();
        let before = |rule| Before {
            changed: false,
            kept: vec![id.clone()],
            rule,
        };

        assert_eq!(store.set_hidden(&id, true).unwrap(), Some(before(false)));
        assert_eq!(store.set_folder_hidden(b"a", true).unwrap(), before(true));
        store.take_folder_back(b"a", false, &before(true)).unwrap();
        assert!(
            store
                .take_back(&id, false, std::slice::from_ref(&id))
                .unwrap()
        );

        assert_eq!(store.connection.total_changes(), writes);
    }

    #[test]
    fn a_folder_that_may_still_be_there_keeps_its_rule() {
        let left: [fn(&mut Scan); 3] = [
            |scan| scan.deferred = vec![b"a/y".to_vec()],
            |scan| scan.unreadable = vec![b"a".to_vec()],
            |scan| scan.issues = vec![issue("a/junk.txt")],
        ];
        for leave in left {
            let (_data, mut store) = open();
            store.apply_scan(&scan(vec![work("a/x", 1)]), 1).unwrap();
            store.set_folder_hidden(b"a", true).unwrap();
            let mut moved = scan(vec![work("b/x", 1)]);
            leave(&mut moved);
            store.apply_scan(&moved, 2).unwrap();
            assert_eq!(folders(&store), ["a"]);
        }
    }

    #[test]
    fn an_author_with_a_shown_work_the_scan_could_not_judge_is_not_taken_over() {
        let (_data, mut store) = open();
        let works = vec![work("a/x", 1), work("b/y", 2)];
        store.apply_scan(&scan(works), 1).unwrap();
        store.set_folder_hidden(b"a", true).unwrap();
        let moved = Scan {
            deferred: vec![b"b/y".to_vec()],
            ..scan(vec![work("b/x", 1)])
        };
        store.apply_scan(&moved, 2).unwrap();
        assert_eq!(folders(&store), ["a"]);
        assert_eq!(paths(&store, Scope::Shown), ["b/y"]);
    }

    #[test]
    fn hidden_folders_renamed_at_once_keep_apart_or_become_one() {
        let (_data, mut store) = open();
        let works = vec![work("a/x", 1), work("b/y", 2), work("c/z", 3)];
        store.apply_scan(&scan(works), 1).unwrap();
        for folder in [b"a", b"b"] {
            store.set_folder_hidden(folder, true).unwrap();
        }
        let works = vec![work("d/x", 1), work("e/y", 2), work("c/z", 3)];
        store.apply_scan(&scan(works), 2).unwrap();
        assert_eq!(folders(&store), ["d", "e"]);
        let works = vec![work("f/x", 1), work("f/y", 2), work("c/z", 3)];
        store.apply_scan(&scan(works), 3).unwrap();
        assert_eq!(folders(&store), ["f"]);
        assert_eq!(paths(&store, Scope::Shown), ["c/z"]);
    }

    #[test]
    fn showing_a_folder_shows_every_work_in_it_even_one_that_returns_later() {
        let (_data, mut store) = open();
        let works = vec![work("a/x", 1), work("a/y", 2), work("b/z", 3)];
        store.apply_scan(&scan(works.clone()), 1).unwrap();
        for path in ["a/x", "b/z"] {
            let id = id_at(&store, path).unwrap();
            store.set_hidden(&id, true).unwrap();
        }
        store.set_folder_hidden(b"a", true).unwrap();
        store.apply_scan(&scan(works[1..].to_vec()), 2).unwrap();

        store.set_folder_hidden(b"a", false).unwrap();
        assert_eq!(folders(&store), [] as [&str; 0]);
        store.apply_scan(&scan(works), 3).unwrap();
        assert_eq!(paths(&store, Scope::Shown), ["a/x", "a/y"]);
    }

    #[test]
    fn a_folder_hides_works_that_are_missing_when_it_is_hidden() {
        let (_data, mut store) = open();
        store.apply_scan(&scan(vec![work("a/x", 1)]), 1).unwrap();
        store.apply_scan(&scan(vec![]), 2).unwrap();
        store.set_folder_hidden(b"a", true).unwrap();
        store.apply_scan(&scan(vec![work("b", 1)]), 3).unwrap();
        assert!(store.entries(Scope::Shown).unwrap().is_empty());
    }

    #[test]
    fn hiding_again_and_scans_without_changes_write_nothing() {
        let (_data, mut store) = open();
        let scan = scan(vec![work("a/x", 1), work("b/y", 2)]);
        store.apply_scan(&scan, 1).unwrap();
        let id = id_at(&store, "b/y").unwrap();
        store.set_hidden(&id, true).unwrap();
        store.set_folder_hidden(b"a", true).unwrap();
        store.set_folder_hidden(b"empty", true).unwrap();

        let before = store.connection.total_changes();
        store.set_hidden(&id, true).unwrap();
        store.set_folder_hidden(b"a", true).unwrap();
        store.set_folder_hidden(b"none", false).unwrap();
        assert!(!store.apply_scan(&scan, 2).unwrap());
        assert_eq!(store.connection.total_changes(), before);
    }

    #[test]
    fn issues_in_hidden_works_and_folders_are_only_in_their_scope() {
        let (_data, mut store) = open();
        let paths = ["1.png", "a/x/2.png", "b/3.png", "c/y/4.png"];
        let scan = Scan {
            issues: paths.iter().map(|path| issue(path)).collect(),
            ..scan(vec![work("a/x", 1), work("a/z", 2), work("c/y", 3)])
        };
        store.apply_scan(&scan, 1).unwrap();
        let id = id_at(&store, "a/x").unwrap();
        store.set_hidden(&id, true).unwrap();
        store.set_folder_hidden(b"b", true).unwrap();

        let found = |store: &Store, scope| -> Vec<String> {
            let issues = store.issues(scope).unwrap().into_iter();
            issues
                .map(|issue| String::from_utf8(issue.path).unwrap())
                .collect()
        };
        assert_eq!(found(&store, Scope::Shown), ["1.png", "c/y/4.png"]);
        assert_eq!(found(&store, Scope::Hidden), ["a/x/2.png", "b/3.png"]);
        assert_eq!(found(&store, Scope::All), paths);

        // Every page of the hidden book broke, so the book itself is gone.
        let broken = Scan {
            works: scan.works[1..].to_vec(),
            ..scan
        };
        store.apply_scan(&broken, 2).unwrap();
        assert_eq!(found(&store, Scope::Shown), ["1.png", "c/y/4.png"]);
    }

    /// Each scan leaves no hidden content in sight.
    fn hidden_after(before: &[(&str, u8, bool)], scans: &[&[(&str, u8)]]) -> Vec<String> {
        let (_data, mut store) = open();
        let works = before.iter().map(|(path, content, _)| work(path, *content));
        store.apply_scan(&scan(works.collect()), 1).unwrap();
        for (path, _, _) in before.iter().filter(|(_, _, hidden)| *hidden) {
            let id = id_at(&store, path).unwrap();
            store.set_hidden(&id, true).unwrap();
        }
        for found in scans {
            let works = found.iter().map(|(path, content)| work(path, *content));
            store.apply_scan(&scan(works.collect()), 2).unwrap();
        }
        paths(&store, Scope::Hidden)
    }

    #[test]
    fn a_copy_of_a_hidden_work_stays_hidden_after_the_original_is_gone() {
        let before = [("a/x", 1, true), ("a/y", 2, false)];
        let copied: &[(&str, u8)] = &[("a/x", 1), ("a/y", 2), ("b/x", 1)];
        assert_eq!(hidden_after(&before, &[copied]), ["a/x", "b/x"]);
        let gone: &[(&str, u8)] = &[("a/y", 2), ("b/x", 1)];
        assert_eq!(hidden_after(&before, &[copied, gone]), ["b/x"]);
    }

    #[test]
    fn a_hidden_work_whose_place_is_taken_stays_hidden_elsewhere() {
        let before = [("a/x", 1, true)];
        let hidden = hidden_after(&before, &[&[("a/old", 1), ("a/x", 2)]]);
        assert!(hidden.contains(&"a/old".to_owned()));
    }

    #[test]
    fn a_hidden_work_taken_for_a_shown_one_with_the_same_content_stays_hidden() {
        let before = [("a/x", 1, false), ("c/x", 1, true)];
        assert_eq!(hidden_after(&before, &[&[("d/x", 1)]]), ["d/x"]);
    }

    #[test]
    fn hidden_content_put_in_the_place_of_a_shown_work_stays_hidden() {
        let before = [("a/x", 1, true), ("b/y", 2, false)];
        let hidden = hidden_after(&before, &[&[("a/x", 1), ("b/y", 1)]]);
        assert_eq!(hidden, ["a/x", "b/y"]);
        // And where a shown one with the same content was before.
        let before = [("a/x", 1, false), ("c/x", 1, true)];
        let scans: [&[(&str, u8)]; 2] = [&[("c/x", 1)], &[("a/x", 1), ("c/x", 1)]];
        assert_eq!(hidden_after(&before, &scans), ["a/x", "c/x"]);
    }

    #[test]
    fn a_shown_work_with_the_content_of_a_hidden_one_stays_shown_in_its_place() {
        let before = [("a/x", 1, false), ("c/x", 1, true)];
        let same: &[(&str, u8)] = &[("a/x", 1), ("c/x", 1)];
        assert_eq!(hidden_after(&before, &[same, same]), ["c/x"]);
    }

    #[test]
    fn a_shown_copy_whose_file_is_only_touched_stays_shown() {
        let (_data, mut store) = open();
        let works = vec![pdf("a/x.pdf", 1), pdf("b/x.pdf", 1)];
        store.apply_scan(&scan(works.clone()), 1).unwrap();
        let id = id_at(&store, "a/x.pdf").unwrap();
        store.set_hidden(&id, true).unwrap();

        let touched = works.into_iter().map(|work| Work {
            content: Content::Pdf(Pdf {
                size: 1,
                mtime_ns: 2,
            }),
            ..work
        });
        store.apply_scan(&scan(touched.collect()), 2).unwrap();
        assert_eq!(paths(&store, Scope::Shown), ["b/x.pdf"]);
    }

    #[test]
    fn a_copy_of_a_hidden_work_the_scan_could_not_judge_is_hidden() {
        let (_data, mut store) = open();
        store.apply_scan(&scan(vec![work("a/x", 1)]), 1).unwrap();
        let id = id_at(&store, "a/x").unwrap();
        store.set_hidden(&id, true).unwrap();
        let copied = Scan {
            deferred: vec![b"a/x".to_vec()],
            ..scan(vec![work("b/x", 1)])
        };
        store.apply_scan(&copied, 2).unwrap();
        assert_eq!(paths(&store, Scope::Hidden), ["a/x", "b/x"]);
    }

    #[test]
    fn a_hidden_folder_copied_while_it_is_still_there_stays_hidden() {
        let (_data, mut store) = open();
        let works = vec![work("a/x", 1), work("a/y", 2)];
        store.apply_scan(&scan(works.clone()), 1).unwrap();
        store.set_folder_hidden(b"a", true).unwrap();

        let in_part = [works, vec![work("b/x", 1)]].concat();
        store.apply_scan(&scan(in_part), 2).unwrap();
        assert!(store.entries(Scope::Shown).unwrap().is_empty());
        assert_eq!(folders(&store), ["a"]);

        let whole = vec![work("b/x", 1), work("b/y", 2)];
        store.apply_scan(&scan(whole), 3).unwrap();
        assert!(store.entries(Scope::Shown).unwrap().is_empty());
        assert_eq!(folders(&store), ["b"]);
    }

    #[test]
    fn a_folder_copied_whole_before_it_was_removed_keeps_its_rule() {
        let (_data, mut store) = open();
        store.apply_scan(&scan(vec![work("a/x", 1)]), 1).unwrap();
        store.set_folder_hidden(b"a", true).unwrap();
        for works in [
            vec![work("a/x", 1), work("b/x", 1)],
            vec![work("b/x", 1)],
            vec![work("b/x", 1), work("b/new", 2)],
        ] {
            store.apply_scan(&scan(works), 2).unwrap();
            assert_eq!(folders(&store), ["a"]);
        }
        assert_eq!(paths(&store, Scope::Hidden), ["b/x"]);
        assert_eq!(paths(&store, Scope::Shown), ["b/new"]);
    }

    #[test]
    fn works_that_were_skipped_are_counted_in_their_scope() {
        let (_data, mut store) = open();
        let works = vec![work("a/x", 1), work("b/y", 2), work("c/z", 3)];
        store.apply_scan(&scan(works), 1).unwrap();
        store.set_folder_hidden(b"a", true).unwrap();
        let id = id_at(&store, "b/y").unwrap();
        store.set_hidden(&id, true).unwrap();
        let skipped = ["a/x", "a/new", "b/y", "c/z", "new"].map(|path| path.into());
        let count = |scope| store.count_within(scope, &skipped).unwrap();
        assert_eq!(count(Scope::Shown), 2);
        assert_eq!(count(Scope::Hidden), 3);
        assert_eq!(count(Scope::All), 5);
    }

    #[test]
    fn a_copy_shown_again_stays_shown_when_it_is_renamed() {
        let (_data, mut store) = open();
        let scans = [
            vec![work("a/x", 1)],
            vec![work("a/x", 1), work("b/x", 1)],
            vec![work("b/x", 1)],
        ];
        for (at, works) in (1..).zip(scans) {
            store.apply_scan(&scan(works), at).unwrap();
            if at == 1 {
                let id = id_at(&store, "a/x").unwrap();
                store.set_hidden(&id, true).unwrap();
            }
        }
        let id = id_at(&store, "b/x").unwrap();
        store.set_hidden(&id, false).unwrap();
        for path in ["b/y", "c/y"] {
            store.apply_scan(&scan(vec![work(path, 1)]), 4).unwrap();
            assert_eq!(paths(&store, Scope::Shown), [path]);
        }
    }

    #[test]
    fn a_copied_author_shown_again_stays_shown_when_it_is_renamed() {
        let (_data, mut store) = open();
        store.apply_scan(&scan(vec![work("a/x", 1)]), 1).unwrap();
        store.set_folder_hidden(b"a", true).unwrap();
        let both = vec![work("a/x", 1), work("b/x", 1)];
        store.apply_scan(&scan(both), 2).unwrap();
        store.apply_scan(&scan(vec![work("b/x", 1)]), 3).unwrap();
        store.set_folder_hidden(b"b", false).unwrap();
        store.apply_scan(&scan(vec![work("c/x", 1)]), 4).unwrap();
        assert_eq!(paths(&store, Scope::Shown), ["c/x"]);
    }

    #[test]
    fn showing_a_copy_leaves_an_original_that_is_still_there_hidden() {
        let (_data, mut store) = open();
        let works = vec![work("a/x", 1), work("b/x", 1), work("c/other", 2)];
        store.apply_scan(&scan(works), 1).unwrap();
        for folder in [b"a", b"b", b"c"] {
            store.set_folder_hidden(folder, true).unwrap();
        }
        store
            .apply_scan(&scan(vec![work("a/x", 1), work("b/x", 1)]), 2)
            .unwrap();
        let id = id_at(&store, "b/x").unwrap();
        store.set_hidden(&id, false).unwrap();
        assert_eq!(paths(&store, Scope::Shown), ["b/x"]);
        let back = vec![work("a/x", 1), work("b/x", 1), work("c/other", 2)];
        store.apply_scan(&scan(back), 3).unwrap();
        assert_eq!(paths(&store, Scope::Shown), ["b/x"]);
    }

    #[test]
    fn a_broken_pdf_added_to_a_hidden_author_is_not_named_beside_a_shown_book() {
        let (_data, mut store) = open();
        store.apply_scan(&scan(vec![work("a", 1)]), 1).unwrap();
        store.set_folder_hidden(b"a", true).unwrap();
        let id = id_at(&store, "a").unwrap();
        store.set_hidden(&id, false).unwrap();
        let reasons = [IssueReason::Empty, IssueReason::UnsupportedFormat];
        for (name, reason) in ["a/new.pdf", "a/new.PDF"].into_iter().zip(reasons) {
            let found = Scan {
                issues: vec![Issue {
                    path: name.into(),
                    reason,
                }],
                ..scan(vec![work("a", 1)])
            };
            store.apply_scan(&found, 2).unwrap();
            assert!(store.issues(Scope::Shown).unwrap().is_empty());
            assert_eq!(store.issues(Scope::Hidden).unwrap().len(), 1);
        }
    }
}
