//! Small text tools that make flows useful: pull things out of text, fill a template, read a value from JSON.

use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;

/// Emails, links, phone numbers, numbers, hashtags or a custom pattern, one per line, in the order found.
pub(super) fn extract(
    text: &str,
    what: &str,
    pattern: &str,
    unique: bool,
) -> Result<Vec<String>, String> {
    let expression = match what {
        "emails" => r"[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}",
        "links" => r#"(?i)\b(?:https?://|www\.)[^\s<>"'()\[\]{}]+[^\s<>"'()\[\]{}.,;:!?]"#,
        "phones" => r"\+?\d[\d \-().]{6,}\d",
        "numbers" => r"-?\d+(?:[.,]\d+)*",
        "hashtags" => r"#[\p{L}\p{N}_]+",
        "custom" => {
            if pattern.trim().is_empty() {
                return Err("Enter a pattern to look for.".into());
            }
            pattern
        }
        other => return Err(format!("Unknown kind of item: {other}")),
    };
    let regex =
        Regex::new(expression).map_err(|error| format!("That pattern doesn't work: {error}"))?;
    let mut seen = HashSet::new();
    Ok(regex
        .find_iter(text)
        .map(|found| found.as_str().trim().to_owned())
        .filter(|item| !item.is_empty() && (!unique || seen.insert(item.to_lowercase())))
        .collect())
}

/// `{text}` the input, `{first}` its first line, `{lines}` and `{words}` counts, `{date}` and `{time}` now.
pub(super) fn fill(template: &str, text: &str) -> String {
    let now = chrono::Local::now();
    template
        .replace("\\n", "\n")
        .replace("{first}", text.lines().next().unwrap_or_default())
        .replace("{lines}", &text.lines().count().to_string())
        .replace("{words}", &text.split_whitespace().count().to_string())
        .replace("{date}", &now.format("%Y-%m-%d").to_string())
        .replace("{time}", &now.format("%H:%M").to_string())
        .replace("{text}", text)
}

/// A value from JSON by path: `user.name`, `items[0].price`, `items[*].name` (every item). Text comes out as is,
/// anything else as JSON; `[*]` gives one line per item.
pub(super) fn query(json: &str, path: &str) -> Result<String, String> {
    let root: Value =
        serde_json::from_str(json).map_err(|error| format!("This isn't valid JSON: {error}"))?;
    let mut current = vec![&root];
    for step in steps(path)? {
        let mut next = Vec::new();
        for value in current {
            match &step {
                Step::Key(key) => next.extend(value.get(key.as_str())),
                Step::Index(index) => next.extend(value.get(*index)),
                Step::Every => match value {
                    Value::Array(items) => next.extend(items.iter()),
                    Value::Object(map) => next.extend(map.values()),
                    _ => {}
                },
            }
        }
        if next.is_empty() {
            return Err(format!("Nothing at {path}"));
        }
        current = next;
    }
    Ok(current
        .into_iter()
        .map(|value| match value {
            Value::String(text) => text.clone(),
            other => serde_json::to_string_pretty(other).unwrap_or_default(),
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

enum Step {
    Key(String),
    Index(usize),
    Every,
}

fn steps(path: &str) -> Result<Vec<Step>, String> {
    let mut steps = Vec::new();
    for part in path
        .trim()
        .trim_start_matches('$')
        .split('.')
        .filter(|part| !part.is_empty())
    {
        let (key, mut rest) = part
            .split_once('[')
            .map_or((part, ""), |(key, rest)| (key, rest));
        if !key.is_empty() {
            steps.push(Step::Key(key.to_owned()));
        }
        while !rest.is_empty() {
            let (inside, after) = rest
                .split_once(']')
                .ok_or_else(|| format!("A [ is not closed in {path}"))?;
            steps.push(match inside.trim() {
                "*" => Step::Every,
                index => Step::Index(
                    index
                        .parse()
                        .map_err(|_| format!("[{index}] is not a position"))?,
                ),
            });
            rest = after.trim_start_matches('[');
        }
    }
    Ok(steps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_each_kind_once() {
        let text = "Mail ada@example.com or ADA@example.com, see https://example.com/a?b=1. Call +44 20 7946 0958. #flows 12.5 and 3";
        assert_eq!(
            extract(text, "emails", "", true).unwrap(),
            ["ada@example.com"]
        );
        assert_eq!(extract(text, "emails", "", false).unwrap().len(), 2);
        assert_eq!(
            extract(text, "links", "", true).unwrap(),
            ["https://example.com/a?b=1"]
        );
        assert_eq!(
            extract(text, "phones", "", true).unwrap(),
            ["+44 20 7946 0958"]
        );
        assert_eq!(extract(text, "hashtags", "", true).unwrap(), ["#flows"]);
        assert_eq!(
            extract("INV-12 and INV-7", "custom", r"INV-\d+", true).unwrap(),
            ["INV-12", "INV-7"]
        );
        assert!(extract("x", "custom", "(", true).is_err());
    }

    #[test]
    fn fills_templates() {
        assert_eq!(
            fill(
                "Note: {first} ({lines} lines, {words} words)",
                "Buy milk\nand eggs"
            ),
            "Note: Buy milk (2 lines, 4 words)"
        );
        assert_eq!(fill("a\\nb {text}", "x"), "a\nb x");
    }

    #[test]
    fn queries_json_paths() {
        let json = r#"{"user":{"name":"Ada"},"items":[{"name":"pen","price":2},{"name":"ink","price":5}]}"#;
        assert_eq!(query(json, "user.name").unwrap(), "Ada");
        assert_eq!(query(json, "items[1].price").unwrap(), "5");
        assert_eq!(query(json, "items[*].name").unwrap(), "pen\nink");
        assert!(query(json, "items[9]").is_err());
        assert!(query("{", "a").is_err());
        assert!(query(json, "").unwrap().contains("\"user\""));
    }
}
