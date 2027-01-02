use crate::author;
use std::collections::HashMap;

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
    // Not any work from elsewhere: a copy that takes longer than a scan reaches
    // the new folder in parts, and those that came first are hidden already.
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

/// Tells which paths would give away a hidden work, author or a folder between them.
pub struct Veil<'a> {
    works: HashMap<&'a [u8], bool>,
    /// The folders around works, and whether all of those are hidden.
    around: HashMap<&'a [u8], bool>,
    rules: &'a [Vec<u8>],
}

impl<'a> Veil<'a> {
    /// Missing works count too: one whose pages all broke is gone from the
    /// lists, but its files are reported.
    pub fn new(rules: &'a [Vec<u8>], works: &'a [Shelved]) -> Self {
        let (missing, present): (Vec<_>, Vec<_>) = works.iter().partition(|work| work.missing);
        let mut by_path: HashMap<&[u8], bool> = HashMap::new();
        for work in missing {
            *by_path.entry(&work.path).or_default() |= work.hidden;
        }
        by_path.extend(present.iter().map(|work| (&*work.path, work.hidden)));

        let mut around = HashMap::new();
        for work in works.iter().filter(|work| work.hidden) {
            around.extend(folders_of(&work.path).map(|folder| (folder, true)));
        }
        for work in present.iter().filter(|work| !work.hidden) {
            around.extend(folders_of(&work.path).map(|folder| (folder, false)));
        }
        Self {
            works: by_path,
            around,
            rules,
        }
    }

    /// `may_be_work`: the path could be that of a new work, and not only of a
    /// file in one.
    pub fn hides(&self, path: &[u8], may_be_work: bool) -> bool {
        let known = self.works.get(path).or_else(|| {
            let folder = folders_of(path).next().filter(|_| !may_be_work)?;
            self.works.get(folder)
        });
        if let Some(hidden) = known {
            return *hidden;
        }
        // Before the works further out: a new one between them and the path
        // would be hidden.
        if self.rules.iter().any(|rule| covers(rule, path, false)) {
            return true;
        }
        std::iter::once(path)
            .chain(folders_of(path))
            .find_map(|folder| self.works.get(folder).or_else(|| self.around.get(folder)))
            .is_some_and(|hidden| *hidden)
    }
}

/// The folders around a path, the nearest one first.
fn folders_of(path: &[u8]) -> impl Iterator<Item = &[u8]> {
    path.iter()
        .enumerate()
        .rev()
        .filter(|(_, byte)| **byte == b'/')
        .map(|(end, _)| &path[..end])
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
        let hides = |path: &&&str| veil.hides(path.as_bytes(), false);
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

    #[test]
    fn a_folder_with_only_hidden_works_is_not_named() {
        let mut works = vec![shelved("a/series/1", true), shelved("a/y", false)];
        let paths = ["a/series/info.txt", "a/series/more/1.png", "a/info.txt"];
        assert_eq!(hidden_paths(&[], &works, &paths), paths[..2]);
        works.push(shelved("a/series/2", false));
        assert!(hidden_paths(&[], &works, &paths).is_empty());
    }

    #[test]
    fn a_new_work_inside_a_shown_one_is_hidden_with_its_author() {
        let works = [shelved("a", false), shelved("a/x", false)];
        let paths = ["a/1.png", "a/x/1.png", "a/new/1.png", "a/x/new/1.png"];
        assert_eq!(hidden_paths(&["a"], &works, &paths), paths[2..]);

        let folders = [b"a".to_vec()];
        let veil = Veil::new(&folders, &works);
        assert!(veil.hides(b"a/new", true));
        assert!(!veil.hides(b"a/x", true));
        assert!(!Veil::new(&[], &works).hides(b"a/new", true));
    }
}
