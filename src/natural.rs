use std::cmp::Ordering;
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    // Digits without leading zeros. Not parsed into an integer: names may hold
    // more digits than any integer type can.
    Number { len: usize, digits: String },
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct NaturalKey {
    parts: Vec<Part>,
    raw: Vec<u8>,
}

impl NaturalKey {
    pub fn new(raw: &[u8]) -> Self {
        let folded: String = String::from_utf8_lossy(raw)
            .nfkc()
            .flat_map(char::to_lowercase)
            .collect();
        let mut parts = Vec::new();
        let mut rest = folded.as_str();
        while let Some(first) = rest.chars().next() {
            let numeric = first.is_ascii_digit();
            let end = rest
                .find(|c: char| c.is_ascii_digit() != numeric)
                .unwrap_or(rest.len());
            let (head, tail) = rest.split_at(end);
            parts.push(if numeric {
                let digits = head.trim_start_matches('0').to_owned();
                Part::Number {
                    len: digits.len(),
                    digits,
                }
            } else {
                Part::Text(head.to_owned())
            });
            rest = tail;
        }
        Self {
            parts,
            raw: raw.to_vec(),
        }
    }
}

pub fn compare(a: &[u8], b: &[u8]) -> Ordering {
    NaturalKey::new(a).cmp(&NaturalKey::new(b))
}

pub fn display_name(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw).nfc().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(names: &[&str]) -> Vec<String> {
        let mut names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        names.sort_by(|a, b| compare(a.as_bytes(), b.as_bytes()));
        names
    }

    #[test]
    fn numbers_compare_by_value() {
        assert_eq!(
            sorted(&["10.png", "2.png", "1.png", "p10-2.png", "p2-10.png"]),
            ["1.png", "2.png", "10.png", "p2-10.png", "p10-2.png"]
        );
    }

    #[test]
    fn full_width_digits_compare_like_ascii_digits() {
        assert_eq!(
            sorted(&["１０.png", "２.png", "3.png"]),
            ["２.png", "3.png", "１０.png"]
        );
    }

    #[test]
    fn leading_zeros_do_not_change_the_value() {
        assert_eq!(
            sorted(&["10.png", "003.png", "02.png", "1.png"]),
            ["1.png", "02.png", "003.png", "10.png"]
        );
    }

    #[test]
    fn equal_values_fall_back_to_raw_bytes() {
        assert_eq!(compare(b"02.png", b"2.png"), Ordering::Less);
        assert_eq!(compare(b"2.png", b"2.png"), Ordering::Equal);
    }

    #[test]
    fn numbers_longer_than_any_integer_type_still_compare() {
        let small = format!("{}.png", "8".repeat(60));
        let large = format!("1{}.png", "0".repeat(60));
        assert_eq!(compare(small.as_bytes(), large.as_bytes()), Ordering::Less);
    }

    #[test]
    fn composed_and_decomposed_kana_sort_together() {
        let decomposed = "か\u{3099}2.png";
        let composed = "が10.png";
        assert_eq!(
            compare(decomposed.as_bytes(), composed.as_bytes()),
            Ordering::Less
        );
    }

    #[test]
    fn display_name_is_composed() {
        assert_eq!(display_name("か\u{3099}".as_bytes()), "が");
    }

    #[test]
    fn display_name_accepts_invalid_utf8() {
        assert_eq!(display_name(&[b'a', 0xff]), "a\u{fffd}");
    }
}
