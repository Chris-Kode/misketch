//! Fuzzy matching for the command bar: does a typed query match a command,
//! how well, and which characters matched (to show them in weight 500).

/// A successful match of a query against one text.
#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    /// Higher is better. Only comparable between matches of the same query.
    pub score: i32,
    /// Byte offsets in the text of each matched character.
    pub positions: Vec<usize>,
}

const MATCH: i32 = 16;
const WORD_START: i32 = 24;
const TEXT_START: i32 = 12;
const CONSECUTIVE: i32 = 18;
const GAP: i32 = -2;
const LEADING_GAP: i32 = -1;

/// Matches `query` against `text`, case-insensitively, as a subsequence.
/// Matches at word starts (`Frame create` for `fc`), runs of consecutive
/// characters and early matches rank higher; spaces in the query are ignored.
/// `None` when some query character is missing. An empty query matches with
/// score 0.
pub fn fuzzy_match(query: &str, text: &str) -> Option<Match> {
    let query: Vec<char> = query
        .chars()
        .filter(|character| !character.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    if query.is_empty() {
        return Some(Match {
            score: 0,
            positions: Vec::new(),
        });
    }
    let characters: Vec<(usize, char)> = text.char_indices().collect();
    let lower: Vec<char> = characters
        .iter()
        .map(|(_, character)| character.to_lowercase().next().unwrap_or(*character))
        .collect();
    let word_start: Vec<bool> = (0..characters.len())
        .map(|index| is_word_start(&characters, index))
        .collect();

    // best[q][t]: best score with query[..=q] matched and query[q] at text[t];
    // from[q][t]: where query[q - 1] matched on that best path.
    let length = characters.len();
    let mut best: Vec<Vec<Option<i32>>> = vec![vec![None; length]; query.len()];
    let mut from: Vec<Vec<usize>> = vec![vec![0; length]; query.len()];
    for (q, wanted) in query.iter().enumerate() {
        // The best predecessor at least one character back, decayed per
        // skipped character: (score, position).
        let mut gapped: Option<(i32, usize)> = None;
        for t in 0..length {
            if q > 0 && t >= 2 {
                gapped = gapped.map(|(score, at)| (score + GAP, at));
                if let Some(score) = best[q - 1][t - 2] {
                    let candidate = score + GAP;
                    if gapped.is_none_or(|(current, _)| candidate > current) {
                        gapped = Some((candidate, t - 2));
                    }
                }
            }
            if lower[t] != *wanted {
                continue;
            }
            let bonus = MATCH
                + if word_start[t] { WORD_START } else { 0 }
                + if t == 0 { TEXT_START } else { 0 };
            if q == 0 {
                best[q][t] = Some(bonus + LEADING_GAP * t as i32);
                continue;
            }
            let consecutive = (t >= 1)
                .then(|| best[q - 1][t - 1])
                .flatten()
                .map(|score| (score + CONSECUTIVE, t - 1));
            let chosen = match (consecutive, gapped) {
                (Some(a), Some(b)) => Some(if a.0 >= b.0 { a } else { b }),
                (a, b) => a.or(b),
            };
            if let Some((score, previous)) = chosen {
                best[q][t] = Some(score + bonus);
                from[q][t] = previous;
            }
        }
    }

    let last = query.len() - 1;
    let (end, score) = best[last]
        .iter()
        .enumerate()
        .filter_map(|(t, score)| score.map(|score| (t, score)))
        .max_by_key(|(_, score)| *score)?;
    let mut positions = vec![0; query.len()];
    let mut t = end;
    for q in (0..query.len()).rev() {
        positions[q] = characters[t].0;
        if q > 0 {
            t = from[q][t];
        }
    }
    Some(Match { score, positions })
}

fn is_word_start(characters: &[(usize, char)], index: usize) -> bool {
    let Some((_, character)) = characters.get(index) else {
        return false;
    };
    if index == 0 {
        return true;
    }
    let previous = characters[index - 1].1;
    !previous.is_alphanumeric() || (previous.is_lowercase() && character.is_uppercase())
}
