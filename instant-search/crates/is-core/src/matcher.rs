//! Launcher-style matching: how well a typed query matches a short name such
//! as an app ("Visual Studio Code") or a settings page ("Power & sleep").
//!
//! Tiers, best first: the whole name; a prefix of the name; a prefix of one
//! of its words; the initials of consecutive words (`vsc`); a substring; the
//! query's letters in order (`ntpd` in "Notepad"). Within a tier a shorter
//! name scores higher, so "Code" beats "Visual Studio Code" for `code`.
//! A query of several words matches when every word does (`power sleep`).
//!
//! Matching ignores case. Pure: no I/O, no allocation beyond small buffers.

/// Scores at or above this are tier floors; a name's length is subtracted
/// within the tier (at most [`LENGTH_PENALTY_CAP`]).
const EXACT: u32 = 1_000;
const PREFIX: u32 = 900;
const WORD_PREFIX: u32 = 800;
const INITIALS: u32 = 700;
const SUBSTRING: u32 = 600;
const SUBSEQUENCE: u32 = 300;
const LENGTH_PENALTY_CAP: u32 = 60;

/// How well `query` matches `name`: higher is better, `None` for no match.
/// An empty query matches nothing.
pub fn score(query: &str, name: &str) -> Option<u32> {
    let q = fold(query.trim());
    if q.is_empty() {
        return None;
    }
    let n = fold(name);
    if let Some(s) = score_one(&q, &n, name) {
        return Some(s);
    }
    // Several words: each must match on its own; the name scores as the
    // weakest of them, one tier below a whole-query match of that kind.
    let words: Vec<Vec<char>> = query.split_whitespace().map(fold).collect();
    if words.len() < 2 {
        return None;
    }
    words
        .iter()
        .map(|w| score_one(w, &n, name))
        .try_fold(u32::MAX, |acc, s| s.map(|s| acc.min(s)))
        .map(|s| s.saturating_sub(100))
}

fn score_one(q: &[char], n: &[char], original: &str) -> Option<u32> {
    let penalty = (n.len() as u32).min(LENGTH_PENALTY_CAP);
    if q == n {
        return Some(EXACT);
    }
    if n.starts_with(q) {
        return Some(PREFIX - penalty);
    }
    let starts = word_starts(original);
    if starts.iter().any(|&s| n[s..].starts_with(q)) {
        return Some(WORD_PREFIX - penalty);
    }
    if q.len() >= 2 && initials_match(q, n, &starts) {
        return Some(INITIALS - penalty);
    }
    if n.windows(q.len()).any(|w| w == q) {
        return Some(SUBSTRING - penalty);
    }
    subsequence(q, n, &starts).map(|bonus| SUBSEQUENCE + bonus - penalty.min(SUBSEQUENCE + bonus))
}

/// Lower-cased characters (first character of each lower-case mapping).
fn fold(s: &str) -> Vec<char> {
    s.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

/// Indexes (in chars) where a word starts: after a non-alphanumeric
/// character, or at a lower-to-upper case change ("PowerShell").
fn word_starts(name: &str) -> Vec<usize> {
    let chars: Vec<char> = name.chars().collect();
    let mut starts = Vec::new();
    for (i, &c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            continue;
        }
        let start = match i.checked_sub(1).map(|p| chars[p]) {
            None => true,
            Some(prev) => !prev.is_alphanumeric() || (prev.is_lowercase() && c.is_uppercase()),
        };
        if start {
            starts.push(i);
        }
    }
    starts
}

/// The query's letters are the first letters of consecutive words, from
/// any word on ("vsc" for "Visual Studio Code", "sc" for it too).
fn initials_match(q: &[char], n: &[char], starts: &[usize]) -> bool {
    let firsts: Vec<char> = starts.iter().map(|&s| n[s]).collect();
    firsts.windows(q.len()).any(|w| w == q)
}

/// The query's characters appear in order. Returns a bonus (0 to 200):
/// more for characters landing on word starts and fewer gaps.
fn subsequence(q: &[char], n: &[char], starts: &[usize]) -> Option<u32> {
    let mut at = 0;
    let mut on_starts = 0u32;
    let mut gaps = 0u32;
    let mut previous: Option<usize> = None;
    for &c in q {
        let found = n[at..].iter().position(|&x| x == c)? + at;
        if starts.contains(&found) {
            on_starts += 1;
        }
        if let Some(p) = previous {
            gaps += (found - p - 1) as u32;
        }
        previous = Some(found);
        at = found + 1;
    }
    Some((on_starts * 40).min(160) + 40u32.saturating_sub(gaps * 4))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rank<'a>(query: &str, names: &[&'a str]) -> Vec<&'a str> {
        let mut scored: Vec<(u32, &str)> = names
            .iter()
            .filter_map(|n| score(query, n).map(|s| (s, *n)))
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
        scored.into_iter().map(|(_, n)| n).collect()
    }

    #[test]
    fn tiers_in_order() {
        let exact = score("notepad", "Notepad").unwrap();
        let prefix = score("note", "Notepad").unwrap();
        let word = score("pad", "Note Pad").unwrap();
        let initials = score("vsc", "Visual Studio Code").unwrap();
        let substring = score("tepa", "Notepad").unwrap();
        let fuzzy = score("ntpd", "Notepad").unwrap();
        assert!(
            exact > prefix && prefix > word && word > initials,
            "{exact} {prefix} {word} {initials}"
        );
        assert!(
            initials > substring && substring > fuzzy,
            "{initials} {substring} {fuzzy}"
        );
    }

    #[test]
    fn launcher_examples() {
        let apps = [
            "Visual Studio Code",
            "Visual Studio 2022",
            "Calculator",
            "Command Prompt",
            "Code Writer",
        ];
        assert_eq!(rank("vsc", &apps)[0], "Visual Studio Code");
        assert_eq!(rank("calc", &apps)[0], "Calculator");
        assert_eq!(
            rank("code", &apps)[0],
            "Code Writer",
            "the shorter prefix match wins"
        );
        assert!(rank("code", &apps).contains(&"Visual Studio Code"));
        assert_eq!(rank("cmd", &apps), ["Command Prompt"]);
    }

    #[test]
    fn camel_case_and_punctuation_start_words() {
        assert!(score("shell", "PowerShell").unwrap() >= WORD_PREFIX - LENGTH_PENALTY_CAP);
        assert!(score("ps", "PowerShell").unwrap() >= INITIALS - LENGTH_PENALTY_CAP);
        assert!(score("sleep", "Power & sleep").unwrap() >= WORD_PREFIX - LENGTH_PENALTY_CAP);
        assert!(score("fi", "Wi-Fi").unwrap() >= WORD_PREFIX - LENGTH_PENALTY_CAP);
    }

    #[test]
    fn several_words_must_all_match() {
        assert!(score("power sleep", "Power & sleep").is_some());
        assert!(score("sleep power", "Power & sleep").is_some());
        assert!(score("power wifi", "Power & sleep").is_none());
        assert!(
            score("power sleep", "Power & sleep").unwrap()
                < score("power", "Power & sleep").unwrap()
        );
    }

    #[test]
    fn case_is_ignored_and_empty_matches_nothing() {
        assert_eq!(score("BLUETOOTH", "Bluetooth"), Some(EXACT));
        assert_eq!(score("", "Bluetooth"), None);
        assert_eq!(score("   ", "Bluetooth"), None);
        assert_eq!(score("xyz", "Bluetooth"), None);
        assert_eq!(
            score("Ünïcode", "ünïcode tools").map(|s| s >= PREFIX - LENGTH_PENALTY_CAP),
            Some(true)
        );
    }

    #[test]
    fn scores_stay_in_range() {
        let names = ["a", "ab", "Visual Studio Code", "x".repeat(500).as_str()].map(String::from);
        for q in ["a", "ab", "vsc", "x", "xx", "zz", "a b"] {
            for n in &names {
                if let Some(s) = score(q, n) {
                    assert!(s <= EXACT, "{q} / {n}: {s}");
                }
            }
        }
    }
}
