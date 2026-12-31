//! Text bench rules, independent of the classic editor widget.
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Case {
    #[default]
    Keep,
    Upper,
    Lower,
    Title,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Space {
    #[default]
    Keep,
    Trim,
    Collapse,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Order {
    #[default]
    Keep,
    Ascending,
    Descending,
    Reverse,
}

#[derive(Default, Deserialize)]
pub struct Recipe {
    case: Case,
    spaces: Space,
    order: Order,
    skip_blank: bool,
    unique: bool,
    ignore_case: bool,
}

fn title_case(line: &str) -> String {
    let mut start = true;
    let mut result = String::new();
    for ch in line.to_lowercase().chars() {
        if start && ch.is_alphabetic() {
            result.extend(ch.to_uppercase());
        } else {
            result.push(ch);
        }
        if !matches!(ch, '\'' | '’') {
            start = !ch.is_alphanumeric();
        }
    }
    result
}

fn stats(text: &str) -> String {
    format!(
        "{} lines  ·  {} characters  ·  {} bytes",
        text.lines().count(),
        text.chars().count(),
        text.len()
    )
}

impl Recipe {
    pub fn apply(&self, source: &str) -> Result<Value> {
        ensure!(
            source.len() <= 32 * 1024,
            "Use at most 32 KiB of UTF-8 text."
        );
        let source = source.replace("\r\n", "\n").replace('\r', "\n");
        let mut seen = HashSet::new();
        let mut lines = vec![];
        for line in source.split_terminator('\n') {
            if self.skip_blank && line.trim().is_empty() {
                continue;
            }
            let line = match self.spaces {
                Space::Keep => line.to_string(),
                Space::Trim => line.trim().to_string(),
                Space::Collapse => line.split_whitespace().collect::<Vec<_>>().join(" "),
            };
            let line = match self.case {
                Case::Keep => line,
                Case::Lower => line.to_lowercase(),
                Case::Upper => line.to_uppercase(),
                Case::Title => title_case(&line),
            };
            let key = if self.ignore_case {
                line.to_lowercase()
            } else {
                line.clone()
            };
            if !self.unique || seen.insert(key.clone()) {
                lines.push((key, line));
            }
        }
        match self.order {
            Order::Keep => {}
            Order::Ascending => lines.sort_by(|a, b| a.0.cmp(&b.0)),
            Order::Descending => lines.sort_by(|a, b| b.0.cmp(&a.0)),
            Order::Reverse => lines.reverse(),
        }
        let keep_end = !lines.is_empty() && source.ends_with('\n');
        let mut result = lines
            .into_iter()
            .map(|(_, line)| line)
            .collect::<Vec<_>>()
            .join("\n");
        if keep_end {
            result.push('\n');
        }
        Ok(json!({ "text": result, "input": stats(&source), "output": stats(&result) }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_before_stable_deduplication() {
        let steps = Recipe {
            spaces: Space::Collapse,
            order: Order::Ascending,
            unique: true,
            skip_blank: true,
            ignore_case: true,
            ..Recipe::default()
        };
        let result = steps
            .apply("  Zulu\r\napple\t pie \rZULU\n   \nApple pie\n")
            .unwrap();
        assert_eq!(result["text"], "apple pie\nZulu\n");
    }

    #[test]
    fn respects_utf8_boundaries_and_apostrophes() {
        let steps = Recipe {
            case: Case::Title,
            ..Recipe::default()
        };
        assert_eq!(
            steps.apply("ÉLISE’S first—test\r\n\r\n").unwrap()["text"],
            "Élise’s First—Test\n\n"
        );
        assert!(steps.apply(&"é".repeat(16_385)).is_err());
    }
}
