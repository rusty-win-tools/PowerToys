use crate::scan::Entry;
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use nucleo_matcher::{
    Config, Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};
use std::{cmp::Reverse, collections::BinaryHeap};

pub const MAX_RESULTS: usize = 1000;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    All,
    Files,
    Folders,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All items",
            Self::Files => "Files",
            Self::Folders => "Folders",
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub include: String,
    pub exclude: String,
    pub kind: Kind,
    pub case: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Hit {
    score: Reverse<u32>,
    length: usize,
    pub entry: Entry,
    pub marks: Vec<u32>,
}

struct Globs {
    names: GlobSet,
    paths: GlobSet,
}

impl Globs {
    fn new(value: &str, label: &str) -> Result<Self, String> {
        let mut names = GlobSetBuilder::new();
        let mut paths = GlobSetBuilder::new();
        for pattern in value.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let normalized = pattern.replace('\\', "/");
            let set = if normalized.contains('/') {
                &mut paths
            } else {
                &mut names
            };
            let rule = GlobBuilder::new(&normalized)
                .literal_separator(true)
                .case_insensitive(true)
                .backslash_escape(false)
                .build()
                .map_err(|e| format!("{label}: {e}"))?;
            set.add(rule);
        }
        Ok(Self {
            names: names.build().map_err(|e| format!("{label}: {e}"))?,
            paths: paths.build().map_err(|e| format!("{label}: {e}"))?,
        })
    }

    fn empty(&self) -> bool {
        self.names.is_empty() && self.paths.is_empty()
    }

    fn matches(&self, entry: &Entry) -> bool {
        (!self.names.is_empty() && self.names.is_match(entry.name()))
            || (!self.paths.is_empty() && self.paths.is_match(entry.relative.as_ref()))
    }
}

pub struct Ranker {
    query: Query,
    pattern: Pattern,
    matcher: Matcher,
    chars: Vec<char>,
    include: Globs,
    exclude: Globs,
    best: BinaryHeap<Hit>,
    pub matches: usize,
}

impl Ranker {
    pub fn new(mut query: Query) -> Result<Self, String> {
        query.text = query.text.trim().replace('/', "\\");
        let pattern = Pattern::new(
            &query.text,
            if query.case {
                CaseMatching::Respect
            } else {
                CaseMatching::Ignore
            },
            Normalization::Never,
            AtomKind::Fuzzy,
        );
        Ok(Self {
            include: Globs::new(&query.include, "Include")?,
            exclude: Globs::new(&query.exclude, "Exclude")?,
            query,
            pattern,
            matcher: Matcher::new(Config::DEFAULT.match_paths()),
            chars: Vec::new(),
            best: BinaryHeap::new(),
            matches: 0,
        })
    }

    fn score(&mut self, entry: &Entry) -> Option<(u32, bool)> {
        if self.query.text.is_empty() {
            return Some((0, false));
        }
        let name = entry.name();
        let value = Utf32Str::new(name, &mut self.chars);
        if let Some(score) = self.pattern.score(value, &mut self.matcher) {
            let exact = name.eq_ignore_ascii_case(&self.query.text);
            return Some((score + if exact { 200_000 } else { 100_000 }, true));
        }
        let value = Utf32Str::new(&entry.relative, &mut self.chars);
        self.pattern
            .score(value, &mut self.matcher)
            .map(|s| (s, false))
    }

    pub fn add(&mut self, entry: &Entry) {
        if (self.query.kind == Kind::Files && entry.directory)
            || (self.query.kind == Kind::Folders && !entry.directory)
            || (!self.include.empty() && !self.include.matches(entry))
            || self.exclude.matches(entry)
        {
            return;
        }
        let Some((score, by_name)) = self.score(entry) else {
            return;
        };
        self.matches += 1;
        let mut hit = Hit {
            score: Reverse(score),
            length: if self.query.text.is_empty() {
                0
            } else {
                entry.relative.len()
            },
            entry: entry.clone(),
            marks: vec![],
        };
        if self.best.len() == MAX_RESULTS {
            if self.best.peek().is_some_and(|last| hit >= *last) {
                return;
            }
            self.best.pop();
        }
        if !self.query.text.is_empty() {
            let text = if by_name {
                entry.name()
            } else {
                &entry.relative
            };
            self.pattern.indices(
                Utf32Str::new(text, &mut self.chars),
                &mut self.matcher,
                &mut hit.marks,
            );
            if by_name {
                let offset = entry.relative[..entry.relative.len() - text.len()]
                    .chars()
                    .count() as u32;
                for mark in &mut hit.marks {
                    *mark += offset;
                }
            }
            hit.marks.sort_unstable();
            hit.marks.dedup();
        }
        self.best.push(hit);
    }

    pub fn results(&self) -> Vec<Hit> {
        self.best.clone().into_sorted_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rank(query: Query, paths: &[&str]) -> Vec<Hit> {
        let mut ranker = Ranker::new(query).unwrap();
        for &relative in paths {
            ranker.add(&Entry {
                relative: relative.into(),
                directory: false,
                root: 0,
            });
        }
        ranker.results()
    }

    #[test]
    fn exact_then_fuzzy_names_then_paths_and_character_offsets() {
        let hits = rank(
            Query {
                text: "rpt".into(),
                ..Default::default()
            },
            &[r"reports\time.txt", r"📚\résumé\Report.TXT", r"archive\rpt"],
        );
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].entry.name(), "rpt");
        assert_eq!(hits[1].entry.name(), "Report.TXT");
        for hit in &hits {
            let matched: String = hit
                .marks
                .iter()
                .map(|m| hit.entry.relative.chars().nth(*m as usize).unwrap())
                .collect();
            assert_eq!(matched.to_lowercase(), "rpt");
        }
    }

    #[test]
    fn case_option_and_path_exclusions_apply_before_ranking() {
        let hits = rank(
            Query {
                text: "MF".into(),
                case: true,
                include: "*.txt;*.RS".into(),
                exclude: "**/tmp/**;*.txt".into(),
                ..Default::default()
            },
            &[
                r"src\MyFile.rs",
                r"src\tmp\MyFile.rs",
                "myfile.rs",
                "MyFile.txt",
                "MyFile.md",
            ],
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(&*hits[0].entry.relative, r"src\MyFile.rs");
    }
}
