use crate::storage::RankingSignals;
use arcade_contract::ToolManifest;

/// Raycast's order: how the words match first (exact name or alias, then whole words of the title or keywords, then
/// parts of words, then near spellings), then what you picked before for these words, then the finer match, then
/// favorites and frecency. Usage never lifts a tool over a better kind of match, so an exact name stays reachable
/// however often another tool is used; it only reorders tools that match alike.
pub fn rank<'a>(
    tools: &'a [ToolManifest],
    query: &str,
    signals: &RankingSignals,
) -> Vec<&'a ToolManifest> {
    let query = normalize(query);
    let mut scored: Vec<_> = tools
        .iter()
        .filter_map(|tool| {
            let relevance = relevance(tool, &query);
            if !query.is_empty() && relevance == 0 {
                return None;
            }
            let favorite = if signals.favorites.contains(&tool.id) {
                10_000_000
            } else {
                0
            };
            // Older profiles may hold counts without dates; the plain count still breaks ties.
            let frecency = signals.frecency.get(&tool.id).copied().unwrap_or(0.0);
            let usage = signals.uses.get(&tool.id).copied().unwrap_or(0).min(20) as i64;
            let personal = favorite + (frecency * 100.0) as i64 * 100 + usage;
            Some((
                tool,
                (
                    band(relevance),
                    learned(signals, &query, &tool.id),
                    relevance,
                    personal,
                ),
            ))
        })
        .collect();
    scored.sort_by(|(a, a_key), (b, b_key)| b_key.cmp(a_key).then_with(|| a.name.cmp(&b.name)));
    scored.into_iter().map(|(tool, _)| tool).collect()
}

/// The kind of match, from [`relevance`]: exact name or alias (3), whole words in the title or keywords (2), the
/// start or part of a word, or every word somewhere (1), a near spelling or some of the words (0).
fn band(relevance: i64) -> u8 {
    match relevance {
        95.. => 3,
        82.. => 2,
        65.. => 1,
        _ => 0,
    }
}

/// How strongly you chose this tool for these words before: the same words count twice, a longer search that
/// starts with them (you typed `col`, before you picked it after `color`) once. Capped, so it orders, never runs away.
fn learned(signals: &RankingSignals, query: &str, tool_id: &str) -> u64 {
    if query.is_empty() {
        return 0;
    }
    signals
        .picks
        .iter()
        .filter(|(_, id, _)| id == tool_id)
        .map(|(picked, _, times)| {
            if picked == query {
                times * 2
            } else if picked.starts_with(query) {
                *times
            } else {
                0
            }
        })
        .sum::<u64>()
        .min(40)
}

/// The words a pick is remembered under, or `None` when they shouldn't be kept: nothing typed, or more than a
/// short search (pasted text, an expression for a converter).
pub fn pick_key(query: &str) -> Option<String> {
    let key = normalize(query);
    (!key.is_empty() && key.chars().count() <= 40 && key.split(' ').count() <= 5).then_some(key)
}

fn relevance(tool: &ToolManifest, query: &str) -> i64 {
    if query.is_empty() {
        return 1;
    }
    let name = normalize(&tool.name);
    let aliases: Vec<_> = tool
        .aliases
        .iter()
        .chain(tool.phrases.iter())
        .map(|s| normalize(s))
        .collect();
    if name == query {
        return 100;
    }
    if aliases.iter().any(|s| s == query) {
        return 95;
    }
    // Whole words before parts of words (BR-4): `ip` is the IP tool's word, not the start of `iphone`, and the
    // tool's own name beats an alias that merely mentions the word.
    if starts_with_words(&name, query) {
        return 90;
    }
    if contains_words(&name, query) {
        return 87;
    }
    if aliases.iter().any(|s| starts_with_words(s, query)) {
        return 85;
    }
    if aliases.iter().any(|s| contains_words(s, query)) {
        return 82;
    }
    if name.starts_with(query) {
        return 80;
    }
    if aliases.iter().any(|s| s.starts_with(query)) {
        return 76;
    }
    if name.contains(query) {
        return 72;
    }
    if aliases.iter().any(|s| s.contains(query)) {
        return 70;
    }

    let words: Vec<_> = query.split_whitespace().collect();
    let corpus = format!(
        "{} {} {} {}",
        name,
        aliases.join(" "),
        normalize(&tool.description),
        normalize(&tool.category)
    );
    let matched = words
        .iter()
        .filter(|word| {
            corpus
                .split_whitespace()
                .any(|candidate| candidate == **word || candidate.starts_with(**word))
        })
        .count();
    if matched == words.len() {
        return 65;
    }
    if words.len() > 1 && matched > 0 {
        return 20 + (matched as i64 * 8);
    }

    let mut best = strsim::jaro_winkler(&name, query);
    for alias in &aliases {
        best = best.max(strsim::jaro_winkler(alias, query));
    }
    if best >= 0.82 {
        return (best * 50.0) as i64;
    }
    0
}

/// `text` starts with `query` and the match ends at a word boundary (both are normalized: words split by one space).
fn starts_with_words(text: &str, query: &str) -> bool {
    text.strip_prefix(query)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
}

fn contains_words(text: &str, query: &str) -> bool {
    format!(" {text} ").contains(&format!(" {query} "))
}

fn normalize(input: &str) -> String {
    input
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Arcade;

    #[test]
    fn exact_match_beats_favorite() {
        let runtime = Arcade::in_memory().unwrap();
        let signals = RankingSignals {
            favorites: ["arcade.pdf.merge".to_string()].into(),
            uses: [("arcade.pdf.merge".to_string(), 10_000)].into(),
            ..Default::default()
        };
        let tools = runtime.list_tools();
        let result = rank(&tools, "image resize", &signals);
        assert_eq!(result[0].name, "Image Resize / Resample");
    }

    fn pick(signals: &mut RankingSignals, query: &str, tool_id: &str, times: u64) {
        signals.picks.push((query.into(), tool_id.into(), times));
    }

    fn names<'a>(ranked: &[&'a ToolManifest]) -> Vec<&'a str> {
        ranked.iter().map(|tool| tool.name.as_str()).collect()
    }

    #[test]
    fn without_history_the_match_alone_orders() {
        let runtime = Arcade::in_memory().unwrap();
        let tools = runtime.list_tools();
        let plain = rank(&tools, "pdf", &RankingSignals::default());
        // Exact name beats alias, whole words beat parts of words, and ties read alphabetically.
        let exact = rank(&tools, "merge pdfs", &RankingSignals::default());
        assert_eq!(exact[0].name, "Merge PDFs");
        assert!(plain.len() > 3);
        let first = band(relevance(plain[0], "pdf"));
        assert!(
            plain
                .iter()
                .all(|tool| band(relevance(tool, "pdf")) <= first)
        );
    }

    #[test]
    fn your_picks_lift_a_tool_among_matches_of_the_same_kind() {
        let runtime = Arcade::in_memory().unwrap();
        let tools = runtime.list_tools();
        let before = rank(&tools, "pdf", &RankingSignals::default());
        let kind = band(relevance(before[0], "pdf"));
        let rival = before
            .iter()
            .skip(1)
            .find(|tool| band(relevance(tool, "pdf")) == kind)
            .expect("two tools match pdf alike");
        let mut signals = RankingSignals::default();
        pick(&mut signals, "pdf", &rival.id, 2);
        let after = rank(&tools, "pdf", &signals);
        assert_eq!(after[0].id, rival.id);
        // A shorter search learns from the longer one you finished typing.
        let mut longer = RankingSignals::default();
        pick(&mut longer, "pdf to", &rival.id, 1);
        assert_eq!(rank(&tools, "pdf", &longer)[0].id, rival.id);
        // Picks for other words don't count.
        let mut other = RankingSignals::default();
        pick(&mut other, "image", &rival.id, 9);
        assert_eq!(names(&rank(&tools, "pdf", &other)), names(&before));
    }

    #[test]
    fn picks_never_lift_a_weaker_kind_of_match_over_an_exact_name() {
        let runtime = Arcade::in_memory().unwrap();
        let tools = runtime.list_tools();
        let mut signals = RankingSignals::default();
        pick(&mut signals, "image resize", "arcade.pdf.merge", 40);
        signals.favorites.insert("arcade.pdf.merge".into());
        signals.frecency.insert("arcade.pdf.merge".into(), 100.0);
        assert_eq!(
            rank(&tools, "image resize", &signals)[0].name,
            "Image Resize / Resample"
        );
    }

    #[test]
    fn frecency_orders_tools_that_match_alike() {
        let runtime = Arcade::in_memory().unwrap();
        let tools = runtime.list_tools();
        let before = rank(&tools, "pdf", &RankingSignals::default());
        let kind = (
            band(relevance(before[0], "pdf")),
            relevance(before[0], "pdf"),
        );
        let Some(rival) = before
            .iter()
            .skip(1)
            .find(|tool| (band(relevance(tool, "pdf")), relevance(tool, "pdf")) == kind)
        else {
            return;
        };
        let mut signals = RankingSignals::default();
        signals.frecency.insert(rival.id.clone(), 3.0);
        assert_eq!(rank(&tools, "pdf", &signals)[0].id, rival.id);
        // With nothing typed, the most frecent tool comes first, then favourites-only order.
        let mut empty = RankingSignals::default();
        empty.frecency.insert("arcade.pdf.merge".into(), 5.0);
        assert_eq!(rank(&tools, "", &empty)[0].id, "arcade.pdf.merge");
    }

    #[test]
    fn pick_keys_are_short_search_words_only() {
        assert_eq!(pick_key("  Color  PICK "), Some("color pick".into()));
        assert_eq!(pick_key("   "), None);
        assert_eq!(pick_key("one two three four five six"), None);
        assert_eq!(pick_key(&"x".repeat(41)), None);
    }

    #[test]
    fn aliases_resolve_pdf_merge() {
        let runtime = Arcade::in_memory().unwrap();
        let tools = runtime.list_tools();
        let result = rank(&tools, "join pdf", &RankingSignals::default());
        assert_eq!(result[0].name, "Merge PDFs");
    }
}
