use crate::author;
use std::collections::{HashMap, HashSet};

/// A work as a scan leaves it.
#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    /// Where it was last, or `None` for a new work.
    pub from: Option<&'a [u8]>,
    pub to: &'a [u8],
    pub is_pdf: bool,
    pub hidden: bool,
}

/// Whether the work is one of this hidden author.
pub fn covers(folder: &[u8], path: &[u8], is_pdf: bool) -> bool {
    author::name(path, is_pdf) == Some(folder)
}

/// The new path of a hidden folder that was renamed.
///
/// `left` are the other paths still seen in the library. Any of them in the
/// folder shows that it is still there, and that its works were only moved out.
pub fn follow(folder: &[u8], places: &[Place], left: &[&[u8]]) -> Option<Vec<u8>> {
    let is_there = places
        .iter()
        .any(|place| covers(folder, place.to, place.is_pdf))
        || left.iter().any(|path| covers(folder, path, false));
    if is_there {
        return None;
    }
    let moved: Vec<_> = places
        .iter()
        .filter_map(|place| {
            let from = place.from?;
            covers(folder, from, place.is_pdf).then_some((from, place))
        })
        .collect();
    let (_, first) = moved.first()?;
    let target = author::name(first.to, first.is_pdf)?;
    if !moved
        .iter()
        .all(|(_, place)| covers(target, place.to, place.is_pdf))
    {
        return None;
    }
    // Not work by work: of two with the same content, each may be taken for the
    // other after the rename.
    let mut before: Vec<_> = moved
        .iter()
        .map(|(from, _)| &from[folder.len()..])
        .collect();
    let mut after: Vec<_> = moved
        .iter()
        .map(|(_, place)| &place.to[target.len()..])
        .collect();
    before.sort_unstable();
    after.sort_unstable();
    if before != after {
        return None;
    }
    // Not any work from elsewhere: a slow copy reaches the new folder over
    // several scans, and the works that came first are hidden already.
    let is_shared = places.iter().any(|place| {
        !place.hidden
            && covers(target, place.to, place.is_pdf)
            && place
                .from
                .is_some_and(|from| !covers(folder, from, place.is_pdf))
    });
    (!is_shared).then(|| target.to_vec())
}

/// A work as far as the paths around it are concerned.
#[derive(Debug, Clone)]
pub struct Shelved {
    pub path: Vec<u8>,
    pub is_pdf: bool,
    pub hidden: bool,
    pub missing: bool,
}

/// Tells which paths would give away a hidden work or author.
pub struct Veil<'a> {
    works: HashMap<&'a [u8], bool>,
    authors: HashSet<&'a [u8]>,
}

impl<'a> Veil<'a> {
    /// Missing works count too: one whose pages all broke is gone from the
    /// lists, but its files are reported.
    pub fn new(folders: &'a [Vec<u8>], works: &'a [Shelved]) -> Self {
        let (missing, present): (Vec<_>, Vec<_>) = works.iter().partition(|work| work.missing);
        let mut by_path: HashMap<&[u8], bool> = HashMap::new();
        for work in missing {
            *by_path.entry(&work.path).or_default() |= work.hidden;
        }
        by_path.extend(present.iter().map(|work| (&*work.path, work.hidden)));

        let author = |work: &'a Shelved| author::name(&work.path, work.is_pdf);
        let mut authors: HashSet<&[u8]> = works
            .iter()
            .filter(|work| work.hidden)
            .filter_map(author)
            .collect();
        for shown in present.iter().filter(|work| !work.hidden) {
            if let Some(name) = author(shown) {
                authors.remove(name);
            }
        }
        authors.extend(folders.iter().map(Vec::as_slice));
        Self {
            works: by_path,
            authors,
        }
    }

    pub fn hides(&self, path: &[u8]) -> bool {
        let mut around = Some(path);
        while let Some(folder) = around {
            if let Some(hidden) = self.works.get(folder) {
                return *hidden;
            }
            around = folder
                .iter()
                .rposition(|&byte| byte == b'/')
                .map(|end| &folder[..end]);
        }
        author::name(path, false).is_some_and(|name| self.authors.contains(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moved<'a>(from: &'a str, to: &'a str) -> Place<'a> {
        Place {
            from: Some(from.as_bytes()),
            to: to.as_bytes(),
            is_pdf: to.ends_with(".pdf"),
            hidden: true,
        }
    }

    fn stays(path: &str) -> Place<'_> {
        Place {
            hidden: false,
            ..moved(path, path)
        }
    }

    fn new(path: &str) -> Place<'_> {
        Place {
            from: None,
            ..stays(path)
        }
    }

    fn followed(places: &[Place]) -> Option<String> {
        follow(b"a", places, &[]).map(|path| String::from_utf8(path).unwrap())
    }

    #[test]
    fn a_folder_covers_the_works_in_it_and_itself_but_no_similar_names() {
        for path in ["a", "a/x", "a/series/x"] {
            assert!(covers(b"a", path.as_bytes(), false), "{path}");
        }
        for path in ["ab", "ab/x", "b/a", "b/a/x"] {
            assert!(!covers(b"a", path.as_bytes(), false), "{path}");
        }
        assert!(covers(b"a", b"a/x.pdf", true));
        assert!(!covers(b"a", b"a.pdf", true));
        assert!(!covers(b"a", b"a", true));
        assert!(covers(b"\xff", b"\xff/x", false));
        assert!(!covers(b"\xff", b"\xfe/x", false));
    }

    #[test]
    fn a_renamed_folder_is_followed() {
        let places = [
            moved("a/x", "b/x"),
            moved("a/series/y.pdf", "b/series/y.pdf"),
            stays("c/z"),
        ];
        assert_eq!(followed(&places).as_deref(), Some("b"));
        assert_eq!(followed(&[moved("a", "b")]).as_deref(), Some("b"));
        let bytes = Place {
            from: Some(b"a/x"),
            to: b"\xff/x",
            ..stays("")
        };
        assert_eq!(follow(b"a", &[bytes], &[]), Some(b"\xff".to_vec()));
    }

    #[test]
    fn works_with_the_same_content_may_be_taken_for_each_other() {
        let places = [moved("a/x", "b/y"), moved("a/y", "b/x")];
        assert_eq!(followed(&places).as_deref(), Some("b"));
    }

    #[test]
    fn a_work_added_during_the_rename_changes_nothing() {
        let places = [moved("a/x", "b/x"), new("b/y")];
        assert_eq!(followed(&places).as_deref(), Some("b"));
    }

    #[test]
    fn a_folder_that_is_still_there_is_not_followed() {
        for there in [stays("a/y"), new("a/y"), moved("c/y", "a/y"), new("a")] {
            assert_eq!(followed(&[moved("a/x", "b/x"), there]), None);
        }
        let places = [moved("a/x", "b/x")];
        for path in ["a", "a/copying"] {
            assert_eq!(follow(b"a", &places, &[path.as_bytes()]), None);
        }
        assert!(follow(b"a", &places, &[b"b/copying", b"ab"]).is_some());
    }

    #[test]
    fn works_that_went_different_ways_are_not_followed() {
        for other in ["c/y", "b/series/y", "y", "b/z"] {
            let places = [moved("a/x", "b/x"), moved("a/y", other)];
            assert_eq!(followed(&places), None, "{other}");
        }
        assert_eq!(followed(&[moved("a/x", "b/a/x")]), None);
        assert_eq!(followed(&[moved("a", "b/a")]), None);
        assert_eq!(followed(&[moved("a/x.pdf", "x.pdf")]), None);
    }

    #[test]
    fn an_author_with_works_that_are_shown_is_not_taken_over() {
        for shown in [
            stays("b/y"),
            Place {
                hidden: false,
                ..moved("c/y", "b/y")
            },
        ] {
            assert_eq!(followed(&[moved("a/x", "b/x"), shown]), None);
        }
    }

    #[test]
    fn a_folder_that_arrives_over_several_scans_is_followed() {
        let places = [moved("b/x", "b/x"), moved("a/y", "b/y")];
        assert_eq!(followed(&places).as_deref(), Some("b"));
    }

    #[test]
    fn a_work_shown_on_its_own_does_not_stop_the_rename() {
        let shown = Place {
            hidden: false,
            ..moved("a/y", "b/y")
        };
        let places = [moved("a/x", "b/x"), shown];
        assert_eq!(followed(&places).as_deref(), Some("b"));
    }

    #[test]
    fn nothing_is_followed_without_a_work_that_moved() {
        assert_eq!(followed(&[]), None);
        assert_eq!(followed(&[stays("b/x"), new("c/x")]), None);
    }

    fn shelved(path: &str, hidden: bool) -> Shelved {
        Shelved {
            path: path.into(),
            is_pdf: path.ends_with(".pdf"),
            hidden,
            missing: false,
        }
    }

    fn hidden_paths<'a>(folders: &[&str], works: &[Shelved], paths: &[&'a str]) -> Vec<&'a str> {
        let folders: Vec<_> = folders
            .iter()
            .map(|folder| folder.as_bytes().to_vec())
            .collect();
        let veil = Veil::new(&folders, works);
        let hides = |path: &&&str| veil.hides(path.as_bytes());
        paths.iter().filter(hides).copied().collect()
    }

    #[test]
    fn paths_in_hidden_works_and_folders_are_hidden() {
        let works = [
            shelved("a/x", true),
            shelved("a/y", false),
            shelved("a/z.pdf", true),
            shelved("c/shown", false),
        ];
        let hidden = [
            "a/x",
            "a/x/1.png",
            "a/x/in/1.png",
            "a/z.pdf",
            "c",
            "c/new/1",
        ];
        let shown = [
            "a/xy/1.png",
            "a/y/1.png",
            "a/1.png",
            "c/shown/1.png",
            "1.png",
        ];
        let paths: Vec<_> = hidden.into_iter().chain(shown).collect();
        assert_eq!(hidden_paths(&["c"], &works, &paths), hidden);
    }

    #[test]
    fn the_nearest_work_decides() {
        let works = [shelved("a", true), shelved("a/x", false)];
        let paths = ["a/1.png", "a/x/1.png"];
        assert_eq!(hidden_paths(&[], &works, &paths), ["a/1.png"]);
    }

    #[test]
    fn a_hidden_work_that_is_missing_still_hides_its_files() {
        let gone = |path, hidden| Shelved {
            missing: true,
            ..shelved(path, hidden)
        };
        let works = [
            gone("a/x", true),
            gone("a/x", false),
            shelved("a/y", false),
            gone("a/y", true),
        ];
        let paths = ["a/x/1.png", "a/y/1.png"];
        assert_eq!(hidden_paths(&[], &works, &paths), ["a/x/1.png"]);
    }

    #[test]
    fn an_author_without_any_shown_work_is_not_named() {
        let paths = ["a/new/1.png"];
        let mut works = vec![shelved("a/x", true)];
        assert_eq!(hidden_paths(&[], &works, &paths), paths);
        works.push(shelved("a/y", false));
        assert!(hidden_paths(&[], &works, &paths).is_empty());
    }
}
