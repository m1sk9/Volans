use crate::natural::display_name;
use std::collections::HashSet;
use unicode_normalization::UnicodeNormalization;

pub const MAX_QUERY: usize = 200;
pub const MAX_FILES: usize = 100;

/// A name as shown, with its form for comparison.
struct Name {
    shown: String,
    folded: String,
}

impl Name {
    fn new(raw: &[u8]) -> Self {
        let shown = display_name(raw);
        Self {
            folded: fold(&shown),
            shown,
        }
    }
}

pub struct Source {
    pub id: String,
    pub path: Vec<u8>,
    pub title: String,
    pub files: Vec<Vec<u8>>,
}

struct Indexed {
    id: String,
    title: String,
    folder: String,
    files: Vec<Name>,
}

/// Kept in memory: a few names per page are small, and stored keys would have
/// to be rebuilt whenever the folding changes.
#[derive(Default)]
pub struct Index {
    works: Vec<Indexed>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Hits {
    /// Works found by title alone first, then with the help of a folder name.
    pub works: Vec<String>,
    /// Pages of other works, whose file name completes the match.
    pub files: Vec<FileHit>,
    pub files_left_out: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct FileHit {
    pub id: String,
    pub page: usize,
    pub name: String,
}

impl Index {
    /// Hits come out in the order of `works`.
    pub fn new(works: Vec<Source>) -> Self {
        let works = works
            .into_iter()
            .map(|work| {
                let folder = work.path.iter().rposition(|&byte| byte == b'/');
                Indexed {
                    title: fold(&work.title),
                    folder: fold(&display_name(&work.path[..folder.unwrap_or(0)])),
                    files: work.files.iter().map(|name| Name::new(name)).collect(),
                    id: work.id,
                }
            })
            .collect();
        Self { works }
    }

    /// Looks only among the works with these IDs, so that not even the number of
    /// files left out tells of any other.
    pub fn find(&self, terms: &[String], among: &HashSet<&str>) -> Hits {
        let mut hits = Hits::default();
        if terms.is_empty() {
            return hits;
        }
        let mut by_folder = Vec::new();
        let asked = |work: &&Indexed| among.contains(work.id.as_str());
        for work in self.works.iter().filter(asked) {
            let in_title = |term: &String| work.title.contains(term);
            let in_folder = |term: &String| work.folder.contains(term);
            if terms.iter().all(in_title) {
                hits.works.push(work.id.clone());
                continue;
            }
            let rest: Vec<_> = terms
                .iter()
                .filter(|term| !in_title(term) && !in_folder(term))
                .collect();
            if rest.is_empty() {
                by_folder.push(work.id.clone());
                continue;
            }
            for (page, file) in (1..).zip(&work.files) {
                if !rest.iter().all(|term| file.folded.contains(*term)) {
                    continue;
                }
                if hits.files.len() == MAX_FILES {
                    hits.files_left_out += 1;
                    continue;
                }
                hits.files.push(FileHit {
                    id: work.id.clone(),
                    page,
                    name: file.shown.clone(),
                });
            }
        }
        hits.works.append(&mut by_folder);
        hits
    }
}

pub fn terms(query: &str) -> Vec<String> {
    let query: String = query.chars().take(MAX_QUERY).collect();
    fold(&query.nfc().collect::<String>())
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

/// Splits a shown name into parts, telling which of them match a term.
pub fn mark(shown: &str, terms: &[String]) -> Vec<(String, bool)> {
    let mut folded = String::new();
    let clusters: Vec<_> = clusters(shown)
        .map(|cluster| {
            let start = folded.len();
            folded.push_str(&fold_cluster(cluster));
            (cluster, start..folded.len())
        })
        .collect();
    let mut marked = vec![false; folded.len()];
    for term in terms.iter().filter(|term| !term.is_empty()) {
        for (start, _) in folded.match_indices(term.as_str()) {
            marked[start..start + term.len()].fill(true);
        }
    }
    let mut parts: Vec<(String, bool)> = Vec::new();
    for (cluster, range) in clusters {
        let hit = marked[range].contains(&true);
        match parts.last_mut() {
            Some((text, last)) if *last == hit => text.push_str(cluster),
            _ => parts.push((cluster.to_owned(), hit)),
        }
    }
    parts
}

fn fold(shown: &str) -> String {
    clusters(shown).map(fold_cluster).collect()
}

/// Full and half width, case, and katakana and hiragana become the same.
fn fold_cluster(cluster: &str) -> String {
    cluster
        .nfkc()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'ァ'..='ヶ' | 'ヽ' | 'ヾ' => char::from_u32(c as u32 - 0x60).unwrap_or(c),
            _ => c,
        })
        .collect()
}

/// A character with the voiced sound marks that belong to it, so that a match
/// in the folded text can be traced back to the shown one.
fn clusters(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let mut chars = rest.char_indices();
        chars.next()?;
        let end = chars
            .find(|&(_, c)| !matches!(c, '\u{3099}' | '\u{309a}' | 'ﾞ' | 'ﾟ'))
            .map_or(rest.len(), |(at, _)| at);
        let (cluster, tail) = rest.split_at(end);
        rest = tail;
        Some(cluster)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(works: &[(&str, &[&str])]) -> Index {
        Index::new(
            works
                .iter()
                .map(|(path, files)| Source {
                    id: (*path).to_owned(),
                    path: path.as_bytes().to_vec(),
                    title: display_name(path.rsplit('/').next().unwrap().as_bytes()),
                    files: files.iter().map(|name| name.as_bytes().to_vec()).collect(),
                })
                .collect(),
        )
    }

    fn find(index: &Index, query: &str) -> Hits {
        let all = index.works.iter().map(|work| work.id.as_str()).collect();
        index.find(&terms(query), &all)
    }

    fn found(index: &Index, query: &str) -> Vec<String> {
        find(index, query).works
    }

    #[test]
    fn every_spelling_of_a_name_finds_every_other() {
        let spellings = [
            "ガラスABC1",
            "カ\u{3099}ラスabc1",
            "ｶﾞﾗｽＡＢＣ１",
            "がらすａｂｃ１",
            "か\u{3099}らすAbC1",
        ];
        for stored in spellings {
            let index = index(&[(stored, &[])]);
            for query in spellings {
                assert_eq!(found(&index, query), [stored], "{query} in {stored}");
            }
        }
    }

    #[test]
    fn kana_without_a_counterpart_and_long_vowels_stay() {
        assert_eq!(fold("ヴーヷ・"), "ゔーヷ・");
        assert_eq!(fold("㍿ﬁ"), "株式会社fi");
    }

    #[test]
    fn all_words_must_match_anywhere_in_the_title_or_folders() {
        let index = index(&[("作者 A/夜の海", &[]), ("作者 B/夜の山", &[])]);
        assert_eq!(found(&index, "夜"), ["作者 A/夜の海", "作者 B/夜の山"]);
        assert_eq!(found(&index, "夜　a"), ["作者 A/夜の海"]);
        assert_eq!(found(&index, "海 山"), [] as [&str; 0]);
        assert_eq!(found(&index, " 　 "), [] as [&str; 0]);
    }

    #[test]
    fn titles_come_before_folders() {
        let index = index(&[("海/一", &[]), ("x/海", &[])]);
        assert_eq!(found(&index, "海"), ["x/海", "海/一"]);
    }

    #[test]
    fn a_file_name_leads_to_its_page_unless_the_work_matches_already() {
        let index = index(&[
            ("作者/葉", &["1.png", "葉脈.png"]),
            ("作者/山", &["1.png", "雪の葉脈.png"]),
        ]);

        let hits = find(&index, "山 葉脈");
        assert!(hits.works.is_empty());
        assert_eq!(
            hits.files,
            [FileHit {
                id: "作者/山".into(),
                page: 2,
                name: "雪の葉脈.png".into()
            }]
        );
        assert_eq!(find(&index, "葉").works, ["作者/葉"]);
        assert_eq!(find(&index, "葉").files.len(), 1);
    }

    #[test]
    fn too_many_files_are_counted_instead_of_listed() {
        let names: Vec<_> = (0..130).map(|number| format!("x{number}.png")).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let hits = find(&index(&[("work", &names)]), "x");
        assert_eq!((hits.files.len(), hits.files_left_out), (MAX_FILES, 30));
    }

    #[test]
    fn works_not_asked_for_are_neither_found_nor_counted() {
        let names: Vec<_> = (0..130).map(|number| format!("x{number}.png")).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let index = index(&[("x", &[]), ("x/a", &[]), ("b", &names), ("c", &["x.png"])]);
        let hits = index.find(&terms("x"), &HashSet::from(["c"]));
        assert!(hits.works.is_empty());
        assert_eq!((hits.files.len(), hits.files_left_out), (1, 0));
        assert_eq!(hits.files[0].id, "c");
        assert_eq!(index.find(&terms("x"), &HashSet::new()), Hits::default());
    }

    #[test]
    fn matches_are_marked_in_the_name_as_shown() {
        let marked = |shown: &str, query: &str| -> String {
            mark(shown, &terms(query))
                .into_iter()
                .map(|(text, hit)| if hit { format!("[{text}]") } else { text })
                .collect()
        };
        assert_eq!(marked("傘の色見本", "見本"), "傘の色[見本]");
        assert_eq!(marked("ｶﾞﾗｽと硝子", "がらす 硝"), "[ｶﾞﾗｽ]と[硝]子");
        assert_eq!(marked("㍿見本", "会社"), "[㍿]見本");
        assert_eq!(marked("WaVe", "av"), "W[aV]e");
        assert_eq!(marked("見本", "ない"), "見本");
    }
}
