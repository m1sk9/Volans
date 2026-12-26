use crate::scan::Fingerprint;
use std::collections::HashMap;

pub struct Known {
    pub path: Vec<u8>,
    pub fingerprint: Fingerprint,
    pub missing: bool,
}

pub struct Found<'a> {
    pub path: &'a [u8],
    pub fingerprint: Fingerprint,
}

/// For each found work, the index of the known work it continues, if any.
/// `known` must list the preferred candidate first among equals.
///
/// A path match alone would hand one work's position to another when folders
/// are renamed in a chain (B to C, then A to B), so a known work whose path is
/// gone or taken over is followed by its fingerprint first.
pub fn reconcile(known: &[Known], found: &[Found]) -> Vec<Option<usize>> {
    let by_path: HashMap<&[u8], usize> = found
        .iter()
        .enumerate()
        .map(|(index, work)| (work.path, index))
        .collect();
    let mut owner: Vec<Option<usize>> = vec![None; found.len()];
    let mut placed = vec![false; known.len()];

    for (index, work) in known.iter().enumerate() {
        if let Some(&at) = by_path.get(work.path.as_slice())
            && owner[at].is_none()
            && found[at].fingerprint == work.fingerprint
        {
            owner[at] = Some(index);
            placed[index] = true;
        }
    }

    loop {
        let mut changed = false;
        for (index, work) in known.iter().enumerate() {
            let displaced = by_path
                .get(work.path.as_slice())
                .is_none_or(|&at| owner[at].is_some());
            if placed[index] || !displaced {
                continue;
            }
            let target = (0..found.len())
                .find(|&at| owner[at].is_none() && found[at].fingerprint == work.fingerprint);
            if let Some(at) = target {
                owner[at] = Some(index);
                placed[index] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    for missing in [false, true] {
        for (index, work) in known.iter().enumerate() {
            if let Some(&at) = by_path.get(work.path.as_slice())
                && work.missing == missing
                && !placed[index]
                && owner[at].is_none()
            {
                owner[at] = Some(index);
                placed[index] = true;
            }
        }
    }
    owner
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(path: &str, content: u8) -> Known {
        Known {
            path: path.into(),
            fingerprint: [content; 32],
            missing: false,
        }
    }

    fn missing(path: &str, content: u8) -> Known {
        Known {
            missing: true,
            ..known(path, content)
        }
    }

    fn found(path: &str, content: u8) -> Found<'_> {
        Found {
            path: path.as_bytes(),
            fingerprint: [content; 32],
        }
    }

    #[test]
    fn same_path_is_the_same_work_even_when_pages_change() {
        assert_eq!(reconcile(&[known("a", 1)], &[found("a", 2)]), [Some(0)]);
    }

    #[test]
    fn same_content_at_a_new_path_is_a_rename() {
        assert_eq!(
            reconcile(&[known("a", 1)], &[found("moved/b", 1)]),
            [Some(0)]
        );
    }

    #[test]
    fn different_content_at_a_new_path_is_a_new_work() {
        assert_eq!(reconcile(&[known("a", 1)], &[found("b", 2)]), [None]);
    }

    #[test]
    fn a_copy_is_a_new_work_while_the_original_stays() {
        assert_eq!(
            reconcile(&[known("a", 1)], &[found("copy", 1), found("a", 1)]),
            [None, Some(0)]
        );
    }

    #[test]
    fn a_chain_of_renames_keeps_every_work() {
        assert_eq!(
            reconcile(
                &[known("b", 2), known("a", 1)],
                &[found("b", 1), found("c", 2)]
            ),
            [Some(1), Some(0)]
        );
    }

    #[test]
    fn a_work_missing_since_an_earlier_scan_is_found_again() {
        assert_eq!(reconcile(&[missing("a", 1)], &[found("a", 1)]), [Some(0)]);
        assert_eq!(reconcile(&[missing("a", 1)], &[found("b", 1)]), [Some(0)]);
    }

    #[test]
    fn a_present_work_wins_over_a_missing_one_at_the_same_path() {
        assert_eq!(
            reconcile(&[missing("a", 1), known("a", 2)], &[found("a", 3)]),
            [Some(1)]
        );
    }
}
