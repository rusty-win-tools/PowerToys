use super::*;
use heck::{
    ToKebabCase, ToLowerCamelCase, ToShoutySnakeCase, ToSnakeCase, ToTitleCase, ToUpperCamelCase,
};
use rand::seq::SliceRandom;
use regex::{Regex, RegexBuilder};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
    time::{Duration, Instant},
};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use unicode_segmentation::UnicodeSegmentation;

const NOTE: &str = "First light on the lake.\nFirst light on the hills.\nA heron takes flight.";
const LIST: &str = "Lime\nPear\nFig\nlime\nPear\nPlum";
const CASE: Field = Flag("Ignore case", true);
const PATTERN: Field = Value("Pattern", r"(?P<name>\w+)=(\d+)");

pub const TOOLS: &[Tool] = &[
    Tool::new("stats", "Text statistics", "Count words, graphemes, code points, lines, bytes and estimated reading time.", "length characters count utf-16 unicode", NOTE, statistics)
        .options(&[Value("Words/min", "220")]),
    Tool::new("frequency", "Word frequency", "Rank Unicode words by count, with their share of the total.", "occurrences count histogram", NOTE, frequency)
        .options(&[Value("Top", "25"), CASE]),
    Tool::new("diff", "Text diff", "Compare two documents line by line. The result is a unified diff with context.", "compare patch changes", NOTE, diff)
        .pair("After", "First light on the lake.\nMist on the hills.\nA heron takes flight.")
        .options(&[Value("Context lines", "3"), Flag("Trim line edges", false)]),
    Tool::new("distance", "Edit distance", "Count insertions, deletions or substitutions between two strings by Unicode grapheme, up to 2,048 each.", "levenshtein similarity compare spelling", "kitten", distance)
        .pair("Text B", "sitting").options(&[Flag("Ignore case", false), Flag("Normalize NFC", true)]),
    Tool::new("regex", "Regex lab", "Test a Rust regular expression or replace matches. Captures: $1, ${name}, $$ for a literal dollar.", "regular expression tester groups search replace", "red=18 blue=47\ngreen=25", regex_lab)
        .options(&[PATTERN, Choice("Show", &["Matches", "Replace"]), Value("Replacement", "${name}: $2"), Flag("Ignore case", false)]),
    Tool::new("regex-guide", "Regex reference", "Filter syntax and examples by keyword, or leave blank for the Rust regex quick guide.", "regular expressions cheatsheet", "digit", regex_reference)
        .input(Input::Optional),
    Tool::new("replace", "Find and replace", "Replace literal text without regex syntax. An empty replacement removes matches.", "substitute edit search delete", NOTE, replace)
        .options(&[Value("Find", "light"), Value("Replace", "snow"), Flag("First only", false), Flag("Ignore case", false)]),
    Tool::new("case", "Case converter", "Transform each line into words or an identifier, including acronym and camel-case boundaries.", "pascal camel snake kebab title uppercase lowercase", "XMLHttpRequest value\nproject milestone", case)
        .options(&[Choice("Style", &["camelCase", "PascalCase", "snake_case", "SCREAMING_SNAKE", "kebab-case", "Title Case", "UPPERCASE", "lowercase"])]),
    Tool::new("slug", "URL slug", "Transliterate to ASCII, fold punctuation and join lowercase words, one slug per line.", "path permalink slugify transliteration", "Crème brûlée: a cook’s guide!", slug)
        .options(&[Choice("Separator", &["Hyphen", "Underscore", "Dot"])]),
    Tool::new("nato", "NATO spelling", "Spell English letters and digits phonetically. A slash marks a space.", "phonetic alphabet radio", "Gate 42", nato),
    Tool::new("unicode", "Unicode inspector", "Inspect scalar names, Unicode values, UTF-8 bytes and UTF-16 code units.", "character grapheme code point byte", "café e\u{301} 💡", unicode),
    Tool::new("normalize", "Unicode normalization", "Compose or decompose Unicode, fold compatibility characters, or remove combining marks.", "nfc nfd nfkc nfkd accents diacritics", "cafe\u{301}  ①  ﬁ", normalize)
        .options(&[Choice("Form", &["NFC", "NFD", "NFKC", "NFKD", "Strip marks"])]),
    Tool::new("sort", "Sort lines", "Arrange complete lines alphabetically or as finite decimal numbers. Output uses LF.", "order ascending descending list", LIST, sort)
        .options(&[Choice("Order", &["Text", "Numbers"]), Flag("Descending", false), CASE]),
    Tool::new("unique", "Duplicate finder", "Keep original order and first spelling. Return distinct, repeated or single-occurrence lines.", "deduplicate remove duplicates unique list distinct", LIST, unique)
        .options(&[Choice("Keep", &["Distinct", "Duplicates", "Singles"]), CASE, Flag("Counts", false)]),
    Tool::new("filter", "Line filter", "Include or exclude lines matched by substring, prefix, suffix or regex.", "grep search list exclude", LIST, filter)
        .options(&[Value("Find", "p"), Choice("Test", &["Contains", "Starts with", "Ends with", "Regex"]), CASE, Flag("Exclude", false)]),
    Tool::new("sets", "List comparison", "Compare lines as sets. Return unique values in first-seen order.", "union intersection difference sets compare lists", LIST, sets)
        .pair("List B", "Fig\nApple\nPlum")
        .options(&[Choice("Result", &["In both", "Only A", "Only B", "Either", "Not both"]), CASE]),
    Tool::new("join", "Split and join", r"Change a literal separator. Use \n for a line break, \t for a tab and \\ for a backslash.", "delimiter list implode explode", "lemon, mint, ginger, honey", join)
        .options(&[Value("Split on", ","), Value("Join with", r"\n"), Flag("Trim fields", true), Flag("Skip empty", false)]),
    Tool::new("wrap", "Word wrap", "Wrap existing lines to a display width, optionally reflowing each paragraph.", "reflow column width text", NOTE, wrap)
        .options(&[Value("Columns", "24"), Flag("Reflow", true), Flag("Split long words", true)]),
    Tool::new("indent", "Indentation", "Shift each nonblank line by spaces or tabs. Remove only matching prefixes.", "dedent whitespace code outdent", NOTE, indent)
        .options(&[Choice("Action", &["Add", "Remove"]), Choice("Unit", &["Spaces", "Tabs"]), Value("Count", "2")]),
    Tool::new("numbers", "Line numbers", "Add consecutive numbers, with optional zero padding and a custom separator.", "enumerate ordered list numbering", LIST, line_numbers)
        .options(&[Value("Start", "1"), Value("Separator", ". "), Flag("Pad with zeros", false)]),
    Tool::new("eol", "Line endings", "Normalize CRLF, LF and lone CR. Save to preserve the exact newlines; Windows clipboard may convert them.", "windows unix newline dos mac", "one\r\ntwo\nthree\rfour", endings)
        .options(&[Choice("Line ending", &["LF", "CRLF", "CR"]), Choice("Final break", &["Keep", "Ensure", "Remove"])]),
    Tool::new("sample-lines", "Sample lines", "Shuffle a list or draw rows without replacement. Identical rows count separately.", "random pick shuffle list", LIST, sample_lines)
        .options(&[Choice("Action", &["Draw", "Shuffle all"]), Value("Rows", "3")]),
    Tool::new("lorem", "Lorem ipsum", "Generate placeholder paragraphs for layouts, up to 5,000 words.", "dummy text generator filler", "", lorem)
        .input(Input::None).options(&[Value("Paragraphs", "3"), Value("Words each", "40")]),
    Tool::new("emoji", "Emoji finder", "Search Unicode emoji by name or shortcode. Blank lists all; copy the symbol or its code points.", "symbols reference smileys", "sun", emoji)
        .input(Input::Optional),
];

fn statistics(r: &Request) -> Done {
    let rate = r.count(0, "Reading speed", 1, 5000)?;
    let words = r.text.unicode_words().count();
    let seconds = (words * 60).div_ceil(rate);
    let lines = r.text.replace("\r\n", "\n").replace('\r', "\n");
    let longest = lines
        .lines()
        .map(|line| line.graphemes(true).count())
        .max()
        .unwrap_or(0);
    let rows = [
        ("Words", words),
        ("Graphemes", r.text.graphemes(true).count()),
        ("Unicode scalars", r.text.chars().count()),
        (
            "Without whitespace",
            r.text.chars().filter(|c| !c.is_whitespace()).count(),
        ),
        ("UTF-8 bytes", r.text.len()),
        ("UTF-16 code units", r.text.encode_utf16().count()),
        ("Lines", lines.lines().count()),
        (
            "Nonblank lines",
            lines.lines().filter(|l| !l.trim().is_empty()).count(),
        ),
        ("Longest line", longest),
    ];
    let mut out = String::new();
    for (label, count) in rows {
        let _ = writeln!(out, "{label:<22} {count}");
    }
    let _ = write!(
        out,
        "\nReading time: {} min {} sec",
        seconds / 60,
        seconds % 60
    );
    plain(out)
}

fn distance(r: &Request) -> Done {
    let prepare = |s: &str| {
        let text = fold(s, r.on(0));
        if r.on(1) {
            text.nfc().collect::<String>()
        } else {
            text
        }
    };
    let (a, b) = (prepare(&r.text), prepare(&r.second));
    let a: Vec<_> = a.graphemes(true).collect();
    let b: Vec<_> = b.graphemes(true).collect();
    let length = a.len().max(b.len());
    limit(length, 2048, "Compare up to 2,048 graphemes in each input.")?;
    // The previous row and its diagonal suffice for an exact Levenshtein score.
    let mut costs: Vec<_> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        r.check()?;
        let mut diagonal = costs[0];
        costs[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let old = costs[j + 1];
            costs[j + 1] = (old.min(costs[j]) + 1).min(diagonal + usize::from(x != y));
            diagonal = old;
        }
    }
    let edits = costs[b.len()];
    let score = 100. * (1. - edits as f64 / length.max(1) as f64);
    plain(format!(
        "Minimum edits   {edits}\nSimilarity      {score:.2}%\n\nA: {} graphemes\nB: {} graphemes\n\nSimilarity = 1 − edits / longer length",
        a.len(),
        b.len()
    ))
}

fn fold(s: &str, ignore_case: bool) -> String {
    if ignore_case {
        s.to_lowercase()
    } else {
        s.into()
    }
}

fn frequency(r: &Request) -> Done {
    let max = r.count(0, "Top words", 1, 5000)?;
    let mut counts = HashMap::<String, usize>::new();
    let mut total = 0usize;
    for word in r.text.unicode_words() {
        *counts.entry(fold(word, r.on(1))).or_default() += 1;
        total += 1;
    }
    if total == 0 {
        return Err("No words found. Enter some prose or a list of words.".into());
    }
    let mut rows: Vec<_> = counts.into_iter().collect();
    rows.sort_unstable_by(|(a, x), (b, y)| y.cmp(x).then_with(|| a.cmp(b)));
    let mut out = format!("{total} words · {} distinct\n\n", rows.len());
    for (word, count) in rows.iter().take(max) {
        let _ = writeln!(
            out,
            "{count:>6}  {:>6.2}%  {word}",
            *count as f64 * 100.0 / total as f64
        );
    }
    plain(out)
}

fn diff(r: &Request) -> Done {
    let context = r.count(0, "Context", 0, 100)?;
    let trim = |s: &str| {
        if r.on(1) {
            s.lines().map(str::trim).collect::<Vec<_>>().join("\n")
        } else {
            s.to_owned()
        }
    };
    let (a, b) = (trim(&r.text), trim(&r.second));
    if a == b {
        return plain("No differences.");
    }
    let diff = similar::TextDiff::configure()
        .timeout(Duration::from_secs(2))
        .diff_lines(&a, &b);
    let text = diff
        .unified_diff()
        .context_radius(context)
        .header("before", "after")
        .to_string();
    Ok(Output::new(text, "diff"))
}

fn pattern(s: &str, ignore_case: bool) -> Result<Regex, String> {
    if s.is_empty() {
        return Err("Enter a pattern first.".into());
    }
    RegexBuilder::new(s)
        .case_insensitive(ignore_case)
        .size_limit(2 * 1024 * 1024)
        .dfa_size_limit(2 * 1024 * 1024)
        .nest_limit(64)
        .build()
        .map_err(|e| format!("Regex: {e}"))
}

fn regex_lab(r: &Request) -> Done {
    let re = pattern(r.arg(0), r.on(3))?;
    let replace = r.arg(1) == "Replace";
    limit(re.captures_len(), 33, "Use at most 32 capturing groups.")?;
    if replace {
        limit(
            r.arg(2).matches('$').count(),
            24,
            "Use at most 24 substitutions per match.",
        )?;
    }
    let start = Instant::now();
    let mut out = String::new();
    let mut last = 0;
    let mut count = 0;
    for captures in re.captures_iter(&r.text) {
        count += 1;
        r.check()?;
        if start.elapsed() > Duration::from_secs(3) {
            return Err(
                "Regex time limit reached. Reduce the input or simplify the expression.".into(),
            );
        }
        limit(
            count,
            10_000,
            "More than 10,000 matches. Use a more specific pattern.",
        )?;
        let item = captures.get(0).unwrap();
        if replace {
            append(&mut out, &r.text[last..item.start()])?;
            let mut expanded = String::new();
            captures.expand(r.arg(2), &mut expanded);
            append(&mut out, &expanded)?;
            last = item.end();
        } else {
            append(
                &mut out,
                &format!(
                    "#{count}  bytes {}..{}  {:?}\n",
                    item.start(),
                    item.end(),
                    item.as_str()
                ),
            )?;
            for (index, name) in re.capture_names().enumerate().skip(1) {
                let key = name.map_or_else(|| index.to_string(), str::to_owned);
                let value = captures
                    .get(index)
                    .map_or_else(|| "(unmatched)".into(), |m| format!("{:?}", m.as_str()));
                append(&mut out, &format!("    {key} = {value}\n"))?;
            }
        }
    }
    if replace {
        append(&mut out, &r.text[last..])?;
        plain(out)
    } else {
        plain(format!(
            "{count} matches · zero-based UTF-8 byte ranges\n\n{out}"
        ))
    }
}

fn regex_reference(r: &Request) -> Done {
    let rows = [
        r".           Any scalar except newline",
        r"\d  \D      Unicode decimal digit / not digit",
        r"[0-9]       ASCII digit",
        r"\w  \W      Word character / not word",
        r"\s  \S      Unicode whitespace / not whitespace",
        r"\b  \B      Word boundary / not boundary",
        r"\A  \z      Absolute start / end of input",
        r"^  $        Start / end of input or line in (?m)",
        r"[a-zA-Z_]   Character class, ranges",
        r"[^,]        Negated class: anything except comma",
        r"\p{Greek}   Unicode script property",
        r"\n \r \t    Newline, carriage return, tab",
        r"\.          Literal dot, escape metacharacters",
        r"a|b         Alternation: a or b",
        r"*  +  ?     Zero or more, one or more, optional",
        r"{2,4}       Repeat from two to four times",
        r".*?         Lazy repetition, shortest match",
        r"(abc)       Capture, use $1 in replacement",
        r"(?P<n>abc)  Named capture, use ${n} in replacement",
        r"(?:abc)     Noncapturing group",
        r"(?i)        Case-insensitive",
        r"(?m)        Multiline anchors",
        r"(?s)        Dot matches newline",
        r"(?x)        Ignore whitespace; # begins a comment",
        r"Unsupported: lookaround and backreferences",
    ];
    reference(&r.text, rows.into_iter().map(str::to_owned))
}

fn replace(r: &Request) -> Done {
    let re = pattern(&regex::escape(r.arg(0)), r.on(3))?;
    let mut out = String::new();
    let mut last = 0;
    for m in re.find_iter(&r.text) {
        append(&mut out, &r.text[last..m.start()])?;
        append(&mut out, r.arg(1))?;
        last = m.end();
        if r.on(2) {
            break;
        }
    }
    append(&mut out, &r.text[last..])?;
    plain(out)
}

fn case(r: &Request) -> Done {
    let convert = |line: &str| match r.arg(0) {
        "PascalCase" => line.to_upper_camel_case(),
        "snake_case" => line.to_snake_case(),
        "kebab-case" => line.to_kebab_case(),
        "SCREAMING_SNAKE" => line.to_shouty_snake_case(),
        "Title Case" => line.to_title_case(),
        "UPPERCASE" => line.to_uppercase(),
        "lowercase" => line.to_lowercase(),
        _ => line.to_lower_camel_case(),
    };
    plain(r.text.lines().map(convert).collect::<Vec<_>>().join("\n"))
}

fn slug(r: &Request) -> Done {
    let sep = match r.arg(0) {
        "Underscore" => "_",
        "Dot" => ".",
        _ => "-",
    };
    plain(
        r.text
            .lines()
            .map(|line| {
                deunicode::deunicode(line)
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(sep)
                    .to_ascii_lowercase()
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn nato(r: &Request) -> Done {
    let alphabet = [
        "Alfa", "Bravo", "Charlie", "Delta", "Echo", "Foxtrot", "Golf", "Hotel", "India",
        "Juliett", "Kilo", "Lima", "Mike", "November", "Oscar", "Papa", "Quebec", "Romeo",
        "Sierra", "Tango", "Uniform", "Victor", "Whiskey", "X-ray", "Yankee", "Zulu",
    ];
    let digits = [
        "Zero", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine",
    ];
    plain(
        r.text
            .lines()
            .map(|line| {
                line.chars()
                    .map(|c| match c.to_ascii_uppercase() {
                        'A'..='Z' => {
                            alphabet[(c.to_ascii_uppercase() as u8 - b'A') as usize].into()
                        }
                        '0'..='9' => digits[(c as u8 - b'0') as usize].into(),
                        ' ' => "/".into(),
                        _ => c.to_string(),
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn unicode(r: &Request) -> Done {
    let mut out = String::new();
    for (i, c) in r.text.chars().enumerate() {
        limit(i + 1, 8192, "Inspect up to 8,192 Unicode scalars per run.")?;
        let name = unicode_names2::name(c).map_or_else(|| "UNNAMED".into(), |n| n.to_string());
        let utf8 = data_encoding::HEXUPPER.encode(c.encode_utf8(&mut [0; 4]).as_bytes());
        let _ = writeln!(
            out,
            "{c:?}  U+{:04X}  {name}\n  UTF-8 {utf8}   UTF-16 {:04X?}",
            c as u32,
            c.encode_utf16(&mut [0; 2])
        );
    }
    plain(out)
}

fn normalize(r: &Request) -> Done {
    plain(match r.arg(0) {
        "NFD" => r.text.nfd().collect::<String>(),
        "NFKC" => r.text.nfkc().collect(),
        "NFKD" => r.text.nfkd().collect(),
        "Strip marks" => r
            .text
            .nfd()
            .filter(|c| !is_combining_mark(*c))
            .nfc()
            .collect(),
        _ => r.text.nfc().collect(),
    })
}

fn sort(r: &Request) -> Done {
    let mut lines = r.text.lines().collect::<Vec<_>>();
    if r.arg(0) == "Numbers" {
        let mut rows = lines
            .iter()
            .enumerate()
            .map(|(i, l)| number(l, &format!("Line {}", i + 1)).map(|n| (n, *l)))
            .collect::<Result<Vec<_>, _>>()?;
        rows.sort_by(|(x, _), (y, _)| {
            if r.on(1) {
                y.total_cmp(x)
            } else {
                x.total_cmp(y)
            }
        });
        lines = rows.into_iter().map(|(_, l)| l).collect();
    } else if r.on(1) {
        lines.sort_by_cached_key(|line| std::cmp::Reverse(fold(line, r.on(2))));
    } else {
        lines.sort_by_cached_key(|line| fold(line, r.on(2)));
    }
    plain(lines.join("\n"))
}

fn unique(r: &Request) -> Done {
    let mut seen = HashMap::new();
    let mut rows: Vec<(&str, usize)> = Vec::new();
    for line in r.text.lines() {
        let index = *seen.entry(fold(line, r.on(1))).or_insert_with(|| {
            rows.push((line, 0));
            rows.len() - 1
        });
        rows[index].1 += 1;
    }
    plain(
        rows.into_iter()
            .filter(|(_, n)| match r.arg(0) {
                "Duplicates" => *n > 1,
                "Singles" => *n == 1,
                _ => true,
            })
            .map(|(line, n)| {
                if r.on(2) {
                    format!("{n}\t{line}")
                } else {
                    line.into()
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn filter(r: &Request) -> Done {
    if r.arg(0).is_empty() {
        return Err("Enter a word or pattern to filter lines.".into());
    }
    let escaped = regex::escape(r.arg(0));
    let expr = match r.arg(1) {
        "Starts with" => format!("^{escaped}"),
        "Ends with" => format!("{escaped}$"),
        "Regex" => r.arg(0).into(),
        _ => escaped,
    };
    let re = pattern(&expr, r.on(2))?;
    plain(
        r.text
            .lines()
            .filter(|line| re.is_match(line) != r.on(3))
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn sets(r: &Request) -> Done {
    let key = |s: &str| fold(s, r.on(1));
    let a: HashSet<_> = r.text.lines().map(key).collect();
    let b: HashSet<_> = r.second.lines().map(key).collect();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for line in r.text.lines().chain(r.second.lines()) {
        let k = key(line);
        let (left, right) = (a.contains(&k), b.contains(&k));
        let keep = match r.arg(0) {
            "Only A" => left && !right,
            "Only B" => right && !left,
            "Either" => true,
            "Not both" => left != right,
            _ => left && right,
        };
        if keep && seen.insert(k) {
            out.push(line);
        }
    }
    plain(out.join("\n"))
}

fn separator(s: &str) -> Result<String, String> {
    let mut chars = s.chars();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match chars.next() {
            Some('n') => '\n',
            Some('r') => '\r',
            Some('t') => '\t',
            Some('\\') => '\\',
            _ => return Err(r"Use \n, \r, \t or \\ in a separator.".into()),
        });
    }
    Ok(out)
}

fn join(r: &Request) -> Done {
    let split = separator(r.arg(0))?;
    if split.is_empty() {
        return Err("A split delimiter is required.".into());
    }
    let join = separator(r.arg(1))?;
    let mut out = String::new();
    let mut first = true;
    for field in r.text.split(&split) {
        let field = if r.on(2) { field.trim() } else { field };
        if r.on(3) && field.is_empty() {
            continue;
        }
        if !first {
            append(&mut out, &join)?;
        }
        first = false;
        append(&mut out, field)?;
    }
    plain(out)
}

fn wrap(r: &Request) -> Done {
    let columns = r.count(0, "Column count", 1, 1000)?;
    let text = r.text.replace("\r\n", "\n");
    let input = if r.on(1) {
        text.split("\n\n")
            .map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
            .join("\n\n")
    } else {
        text
    };
    plain(textwrap::fill(
        &input,
        textwrap::Options::new(columns).break_words(r.on(2)),
    ))
}

fn indent(r: &Request) -> Done {
    let unit = if r.arg(1) == "Tabs" { "\t" } else { " " };
    let prefix = unit.repeat(r.count(2, "Indent size", 1, 64)?);
    let mut out = String::new();
    for (i, line) in r.text.lines().enumerate() {
        if i > 0 {
            append(&mut out, "\n")?;
        }
        if r.arg(0) == "Remove" {
            append(&mut out, line.strip_prefix(&prefix).unwrap_or(line))?;
        } else {
            if !line.trim().is_empty() {
                append(&mut out, &prefix)?;
            }
            append(&mut out, line)?;
        }
    }
    plain(out)
}

fn line_numbers(r: &Request) -> Done {
    let start = r.count(0, "Start", 0, 1_000_000_000)?;
    let width = if r.on(2) {
        (start + r.text.lines().count() - 1).to_string().len()
    } else {
        0
    };
    let mut out = String::new();
    for (i, line) in r.text.lines().enumerate() {
        if i > 0 {
            append(&mut out, "\n")?;
        }
        append(
            &mut out,
            &format!("{:0width$}{}{line}", i + start, r.arg(1)),
        )?;
    }
    plain(out)
}

fn endings(r: &Request) -> Done {
    let mut text = r.text.replace("\r\n", "\n").replace('\r', "\n");
    match r.arg(1) {
        "Ensure" if !text.ends_with('\n') => text.push('\n'),
        "Remove" => text.truncate(text.trim_end_matches('\n').len()),
        _ => {}
    }
    plain(text.replace(
        '\n',
        match r.arg(0) {
            "CRLF" => "\r\n",
            "CR" => "\r",
            _ => "\n",
        },
    ))
}

fn sample_lines(r: &Request) -> Done {
    let mut rows: Vec<_> = r.text.lines().collect();
    rows.shuffle(&mut rand::rng());
    if r.arg(0) == "Draw" {
        rows.truncate(r.count(1, "Rows", 1, rows.len())?);
    }
    plain(rows.join("\n"))
}

fn lorem(r: &Request) -> Done {
    let paragraphs = r.count(0, "Paragraphs", 1, 50)?;
    let words = r.count(1, "Words per paragraph", 1, 5000 / paragraphs)?;
    plain(
        (0..paragraphs)
            .map(|i| {
                if i == 0 {
                    lipsum::lipsum(words)
                } else {
                    lipsum::lipsum_words(words)
                }
            })
            .collect::<Vec<_>>()
            .join("\n\n"),
    )
}

fn emoji(r: &Request) -> Done {
    reference(
        &r.text,
        emojis::iter().map(|e| {
            let code = e
                .as_str()
                .chars()
                .map(|c| format!("U+{:04X}", c as u32))
                .collect::<Vec<_>>()
                .join(" ");
            let short = e
                .shortcode()
                .map_or_else(String::new, |s| format!("  :{s}:"));
            format!("{}  {}{short}  {code}", e.as_str(), e.name())
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_graphemes_without_counting_combining_marks_or_emoji_parts_as_edits() {
        let (tool, mut r) = sample("distance");
        assert!(tool.run(&r).unwrap().text.contains("edits   3"));
        r.text = "cafe\u{301}👩‍💻".into();
        r.second = "café".into();
        assert!(tool.run(&r).unwrap().text.contains("edits   1"));
    }

    #[test]
    fn regex_captures_and_literals_are_distinct() {
        let (tool, mut r) = sample("regex");
        r.options[1] = "Replace".into();
        assert_eq!(tool.run(&r).unwrap().text, "red: 18 blue: 47\ngreen: 25");
        r.options[0] = "(?=x)".into();
        assert!(tool.run(&r).is_err());
        let (tool, mut r) = sample("replace");
        r.text = "a.b.c".into();
        r.options[0] = ".".into();
        r.options[1] = "$1".into();
        assert_eq!(tool.run(&r).unwrap().text, "a$1b$1c");
    }

    #[test]
    fn lists_keep_first_spelling_and_order() {
        let (tool, mut r) = sample("unique");
        r.options[0] = "Duplicates".into();
        assert_eq!(tool.run(&r).unwrap().text, "Lime\nPear");
        let (tool, mut r) = sample("sets");
        r.options[0] = "Not both".into();
        assert_eq!(tool.run(&r).unwrap().text, "Lime\nPear\nApple");
    }

    #[test]
    fn handles_mixed_line_endings_and_unicode_normalization() {
        let (tool, mut r) = sample("eol");
        r.options[0] = "CRLF".into();
        assert_eq!(tool.run(&r).unwrap().text, "one\r\ntwo\r\nthree\r\nfour");
        let (tool, r) = sample("normalize");
        assert_eq!(tool.run(&r).unwrap().text, "café  ①  ﬁ");
    }
}
