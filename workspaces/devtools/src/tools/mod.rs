mod codec;
mod data;
mod math;
mod text;
mod time;
mod web;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub const EDIT_LIMIT: usize = 128 * 1024;
pub const FIELD_LIMIT: usize = 2048;
pub const FILE_LIMIT: usize = 16 * 1024 * 1024;
pub const OUTPUT_LIMIT: usize = 24 * 1024 * 1024;
pub const REPORT_LIMIT: usize = 4 * 1024 * 1024;
pub const CANCELLED: &str = "Cancelled";

pub const NAV: &[(&str, &str)] = &[
    ("\u{e80f}", "All tools"),
    ("\u{e735}", "Favorites"),
    ("\u{e8b7}", "Data"),
    ("\u{e8c9}", "Text"),
    ("\u{e943}", "Codecs & files"),
    ("\u{e790}", "Web & design"),
    ("\u{e8ef}", "Math & units"),
    ("\u{e917}", "Time & IDs"),
];

pub const GROUPS: &[&[Tool]] = &[
    data::TOOLS,
    text::TOOLS,
    codec::TOOLS,
    web::TOOLS,
    math::TOOLS,
    time::TOOLS,
];

pub fn catalog() -> impl Iterator<Item = (usize, &'static Tool)> {
    GROUPS
        .iter()
        .enumerate()
        .flat_map(|(i, group)| group.iter().map(move |tool| (i + 2, tool)))
}

#[derive(Clone, Copy, PartialEq)]
pub enum Input {
    Text,
    TextOrFile,
    Optional,
    None,
}

pub enum Field {
    Choice(&'static str, &'static [&'static str]),
    Value(&'static str, &'static str),
    Flag(&'static str, bool),
}

use Field::{Choice, Flag, Value};

impl Field {
    fn initial(&self) -> String {
        match self {
            Choice(_, values) => values[0].into(),
            Value(_, default) => (*default).into(),
            Flag(_, on) => on.to_string(),
        }
    }
}

pub struct Tool {
    pub id: &'static str,
    pub name: &'static str,
    pub help: &'static str,
    pub tags: &'static str,
    pub sample: &'static str,
    pub pair: Option<(&'static str, &'static str)>,
    pub input: Input,
    pub fields: &'static [Field],
    action: fn(&Request) -> Done,
}

impl Tool {
    const fn new(
        id: &'static str,
        name: &'static str,
        help: &'static str,
        tags: &'static str,
        sample: &'static str,
        action: fn(&Request) -> Done,
    ) -> Self {
        Self {
            id,
            name,
            help,
            tags,
            sample,
            pair: None,
            input: Input::Text,
            fields: &[],
            action,
        }
    }

    const fn options(mut self, fields: &'static [Field]) -> Self {
        self.fields = fields;
        self
    }

    const fn pair(mut self, name: &'static str, sample: &'static str) -> Self {
        self.pair = Some((name, sample));
        self
    }

    const fn input(mut self, kind: Input) -> Self {
        self.input = kind;
        self
    }

    pub fn request(&self, example: bool) -> Request {
        let mut request = Request {
            options: self.fields.iter().map(Field::initial).collect(),
            ..Default::default()
        };
        if example {
            request.text = self.sample.to_owned();
            request.second = self.pair.map_or("", |(_, s)| s).to_owned();
        }
        request
    }

    pub fn matches(&self, group: usize, search: &str) -> bool {
        if search.is_empty() {
            return true;
        }
        let index =
            format!("{} {} {} {}", self.name, self.tags, self.help, NAV[group].1).to_lowercase();
        search
            .to_lowercase()
            .split_whitespace()
            .all(|word| index.contains(word))
    }

    pub fn run(&self, r: &Request) -> Done {
        r.check()?;
        limit(
            r.text.len().max(r.second.len()),
            EDIT_LIMIT,
            "Input is over 128 KiB. Try a smaller selection.",
        )?;
        if r.options.iter().any(|s| s.len() > FIELD_LIMIT) {
            return Err("An option is over 2 KiB. Shorten it and try again.".into());
        }
        if self.input == Input::Text && r.text.is_empty() && self.pair.is_none() {
            return Err("Enter some input, open a UTF-8 file or try the sample.".into());
        }
        if let Some(file) = &r.file {
            limit(
                file.data.len(),
                FILE_LIMIT,
                "File exceeds the 16 MiB limit.",
            )?;
        }
        let result = (self.action)(r)?;
        r.check()?;
        limit(
            result.size().max(result.text.len()),
            OUTPUT_LIMIT,
            "Result exceeds 24 MiB. Try less input.",
        )?;
        Ok(result)
    }
}

#[derive(Clone)]
pub struct FileInput {
    pub name: String,
    pub data: Arc<[u8]>,
}

#[derive(Default, Clone)]
pub struct Request {
    pub text: String,
    pub second: String,
    pub options: Vec<String>,
    pub file: Option<FileInput>,
    pub stop: Arc<AtomicBool>,
}

impl Request {
    pub fn check(&self) -> Result<(), String> {
        if self.stop.load(Ordering::Relaxed) {
            Err(CANCELLED.into())
        } else {
            Ok(())
        }
    }

    fn bytes(&self) -> &[u8] {
        self.file.as_ref().map_or(self.text.as_bytes(), |f| &f.data)
    }

    fn arg(&self, index: usize) -> &str {
        &self.options[index]
    }

    fn on(&self, index: usize) -> bool {
        self.arg(index) == "true"
    }

    fn count(&self, index: usize, name: &str, min: usize, max: usize) -> Result<usize, String> {
        whole(self.arg(index), name, min, max)
    }
}

pub enum Preview {
    Json(serde_json::Value),
    Colors(Vec<[u8; 4]>),
    Contrast {
        fg: [u8; 4],
        bg: [u8; 4],
    },
    Gradient {
        colors: Vec<[u8; 4]>,
        degrees: Option<f32>,
    },
    Qr {
        size: usize,
        dark: Vec<bool>,
    },
    Placeholder {
        size: [u32; 2],
        fg: [u8; 4],
        bg: [u8; 4],
        label: String,
        font_size: f32,
    },
}

pub struct Output {
    pub text: String,
    pub extension: &'static str,
    pub binary: Option<Arc<[u8]>>,
    pub preview: Option<Preview>,
    pub png: Option<Arc<[u8]>>,
}

impl Output {
    fn new(text: impl Into<String>, extension: &'static str) -> Self {
        Self {
            text: text.into(),
            extension,
            binary: None,
            preview: None,
            png: None,
        }
    }

    fn preview(mut self, preview: Preview) -> Self {
        self.preview = Some(preview);
        self
    }

    pub fn size(&self) -> usize {
        self.binary
            .as_ref()
            .map_or(self.text.len(), |data| data.len())
    }
}

type Done = Result<Output, String>;

fn plain(text: impl Into<String>) -> Done {
    Ok(Output::new(text, "txt"))
}

fn number(s: &str, name: &str) -> Result<f64, String> {
    s.trim()
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("{name} must be a finite number. Use a decimal point, not a comma."))
}

fn whole(s: &str, name: &str, min: usize, max: usize) -> Result<usize, String> {
    s.trim()
        .parse()
        .ok()
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| format!("{name} must be a whole number from {min} to {max}."))
}

fn limit(size: usize, max: usize, message: &str) -> Result<(), String> {
    if size > max {
        Err(message.into())
    } else {
        Ok(())
    }
}

fn append(report: &mut String, addition: &str) -> Result<(), String> {
    limit(
        report.len() + addition.len(),
        REPORT_LIMIT,
        "Report exceeds 4 MiB. Try fewer rows or a smaller range.",
    )?;
    report.push_str(addition);
    Ok(())
}

fn reference(query: &str, rows: impl IntoIterator<Item = String>) -> Done {
    limit(
        query.len(),
        256,
        "Filter the reference with a short keyword (up to 256 bytes).",
    )?;
    let search = query.trim().to_lowercase();
    let mut matches = Vec::new();
    for row in rows {
        let line = row.to_lowercase();
        if search.split_whitespace().all(|word| line.contains(word)) {
            matches.push(row);
        }
    }
    if matches.is_empty() {
        Err("No matches. Shorten your search or leave the filter empty to list everything.".into())
    } else {
        plain(matches.join("\n"))
    }
}

#[cfg(test)]
fn sample(id: &str) -> (&'static Tool, Request) {
    let (_, tool) = catalog().find(|(_, t)| t.id == id).expect("tool ID");
    (tool, tool.request(true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_sample_produces_an_exportable_result_and_is_searchable() {
        let mut seen = HashSet::new();
        for (group, tool) in catalog() {
            assert!(seen.insert(tool.id), "duplicate tool {}", tool.id);
            assert!(tool.matches(group, tool.name));
            let out = tool
                .run(&tool.request(true))
                .unwrap_or_else(|e| panic!("{}: {e}", tool.name));
            assert!(out.size() > 0, "empty sample: {}", tool.name);
        }
        println!("{} tools", seen.len());
    }

    #[test]
    fn oversized_and_cancelled_requests_do_not_run() {
        let (tool, mut r) = sample("json");
        r.text = " ".repeat(EDIT_LIMIT + 1);
        assert!(tool.run(&r).err().unwrap().contains("128 KiB"));
        r.stop.store(true, Ordering::Relaxed);
        assert_eq!(tool.run(&r).err().unwrap(), CANCELLED);
    }
}
