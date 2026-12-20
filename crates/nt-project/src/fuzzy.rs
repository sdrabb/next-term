//! Fuzzy matching, as in `SPC p f`: typing `wsrs` finds `workspace.rs`.
//!
//! Scoring is done by `nucleo-matcher` (the matcher of the Helix editor),
//! which ranks matches at word and path boundaries higher, like fzf.
//! Several space-separated words must all match.

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

/// One matching candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuzzyMatch {
    /// Index of the candidate in the list given to [`fuzzy_filter`].
    pub index: usize,
    /// Higher is better.
    pub score: u32,
    /// Char indices of the matched characters (for highlighting).
    pub positions: Vec<usize>,
}

/// The best (at most `limit`) candidates matching `query`, best first.
/// With an empty query, the first `limit` candidates in their order.
///
/// `paths`: score like file paths (bonus after `/`).
pub fn fuzzy_filter<S: AsRef<str>>(
    query: &str,
    candidates: &[S],
    limit: usize,
    paths: bool,
) -> Vec<FuzzyMatch> {
    if query.trim().is_empty() {
        return (0..candidates.len().min(limit))
            .map(|index| FuzzyMatch {
                index,
                score: 0,
                positions: Vec::new(),
            })
            .collect();
    }

    let config = if paths {
        Config::DEFAULT.match_paths()
    } else {
        Config::DEFAULT
    };
    let mut matcher = Matcher::new(config);
    let pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
    let mut buffer = Vec::new();

    // Score everything (cheap), then keep the best.
    let mut scored: Vec<(usize, u32)> = candidates
        .iter()
        .enumerate()
        .filter_map(|(index, candidate)| {
            let haystack = Utf32Str::new(candidate.as_ref(), &mut buffer);
            pattern
                .score(haystack, &mut matcher)
                .map(|score| (index, score))
        })
        .collect();
    // Best score first; ties: shorter text, then original order.
    scored.sort_unstable_by_key(|&(index, score)| {
        (
            std::cmp::Reverse(score),
            candidates[index].as_ref().len(),
            index,
        )
    });
    scored.truncate(limit);

    // Matched positions only for the results we keep (more expensive).
    scored
        .into_iter()
        .map(|(index, score)| {
            let mut positions = Vec::new();
            let haystack = Utf32Str::new(candidates[index].as_ref(), &mut buffer);
            pattern.indices(haystack, &mut matcher, &mut positions);
            positions.sort_unstable();
            positions.dedup();
            FuzzyMatch {
                index,
                score,
                positions: positions.into_iter().map(|p| p as usize).collect(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_the_best_match_first() {
        let files = [
            "docs/DESIGN.md",
            "crates/next-term/src/workspace.rs",
            "crates/nt-workspace/src/lib.rs",
        ];
        let matches = fuzzy_filter("wsrs", &files, 10, true);
        assert_eq!(matches[0].index, 1);
        assert!(matches.iter().all(|m| m.index != 0));
        // Positions point at the matched chars.
        let text: Vec<char> = files[1].chars().collect();
        let matched: String = matches[0].positions.iter().map(|&p| text[p]).collect();
        assert_eq!(matched.to_lowercase(), "wsrs");
    }

    #[test]
    fn empty_query_keeps_order_and_limit() {
        let items = ["b", "a", "c"];
        let matches = fuzzy_filter("", &items, 2, false);
        let order: Vec<_> = matches.iter().map(|m| m.index).collect();
        assert_eq!(order, vec![0, 1]);
    }

    #[test]
    fn all_words_must_match() {
        let items = ["src/editor.rs", "src/editor_view.rs"];
        let matches = fuzzy_filter("editor view", &items, 10, true);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].index, 1);
    }
}
