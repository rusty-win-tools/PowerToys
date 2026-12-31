use super::*;
use std::collections::HashSet;

type Rows = Vec<Vec<String>>;

fn separator(s: &str) -> u8 {
    match s {
        "Tab" => b'\t',
        "Semicolon" => b';',
        "Pipe" => b'|',
        _ => b',',
    }
}

fn read_rows(text: &str, delimiter: &str) -> Result<Rows, String> {
    // csv::Reader intentionally recovers malformed quotes; a converter must not drop them.
    enum State {
        Start,
        Plain,
        Quoted,
        Closing,
    }
    let mut state = State::Start;
    let delim = separator(delimiter);
    for (index, byte) in text.trim_start_matches('\u{feff}').bytes().enumerate() {
        state = match (state, byte) {
            (State::Quoted, b'"') => State::Closing,
            (State::Quoted, _) | (State::Start | State::Closing, b'"') => State::Quoted,
            (_, b'\r' | b'\n') => State::Start,
            (_, b) if b == delim => State::Start,
            (State::Closing, _) | (State::Plain, b'"') => {
                return Err(format!(
                    "Unexpected quote or text after a quoted cell at byte {index}. Escape quotes as \"\"."
                ));
            }
            _ => State::Plain,
        }
    }
    if matches!(state, State::Quoted) {
        return Err("A quoted cell is missing its closing quote.".into());
    }
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delim)
        .has_headers(false)
        .from_reader(text.as_bytes());
    let mut rows = Rows::new();
    for record in reader.records() {
        let row = record.map_err(|e| format!("Table: {e}"))?;
        limit(
            row.len(),
            512,
            "Use at most 512 columns. Check the separator and quotes.",
        )?;
        rows.push(row.iter().map(str::to_owned).collect());
        limit(rows.len(), 20_000, "Use at most 20,000 rows.")?;
    }
    if rows.is_empty() {
        return Err("Enter a table with at least one row.".into());
    }
    Ok(rows)
}

fn write_rows(rows: Rows, delimiter: &str, crlf: bool) -> Done {
    let mut writer = csv::WriterBuilder::new()
        .delimiter(separator(delimiter))
        .terminator(if crlf {
            csv::Terminator::CRLF
        } else {
            csv::Terminator::Any(b'\n')
        })
        .from_writer(Vec::new());
    for row in rows {
        writer.write_record(row).map_err(|e| e.to_string())?;
    }
    let text = String::from_utf8(writer.into_inner().map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    Ok(Output::new(
        text,
        if delimiter == "Tab" { "tsv" } else { "csv" },
    ))
}

pub fn json(r: &Request) -> Done {
    if r.arg(0) == "CSV to JSON" {
        let mut rows = read_rows(&r.text, r.arg(1))?.into_iter();
        let names = rows.next().unwrap();
        if names.iter().any(|k| k.trim().is_empty())
            || names.iter().collect::<HashSet<_>>().len() != names.len()
        {
            return Err(
                "The header needs unique, nonempty names. Fix duplicate or blank columns.".into(),
            );
        }
        limit(
            rows.len() * (names.iter().map(String::len).sum::<usize>() + names.len() * 12),
            REPORT_LIMIT,
            "Expanded table headers exceed 4 MiB. Shorten them or use fewer rows.",
        )?;
        let values = rows
            .map(|row| {
                Json::Object(
                    names
                        .iter()
                        .cloned()
                        .zip(row.into_iter().map(Json::String))
                        .collect(),
                )
            })
            .collect();
        json_output(Json::Array(values))
    } else {
        let Json::Array(items) = read(&r.text)? else {
            return Err("Expected an array of flat objects.".into());
        };
        let mut names = Vec::new();
        let mut seen = HashSet::new();
        for (i, item) in items.iter().enumerate() {
            let Some(fields) = item.as_object() else {
                return Err(format!("Row {} is not an object.", i + 1));
            };
            for (key, v) in fields {
                if key.trim().is_empty() || v.is_object() || v.is_array() {
                    return Err(format!(
                        "Row {} needs named columns with scalar values only.",
                        i + 1
                    ));
                }
                if seen.insert(key) {
                    names.push(key.clone());
                }
            }
        }
        if names.is_empty() {
            return Err("No columns. Add at least one object with fields.".into());
        }
        limit(names.len(), 512, "Use at most 512 columns.")?;
        limit(
            items.len() * names.len(),
            150_000,
            "This sparse table expands to over 150,000 cells.",
        )?;
        let mut rows = vec![names.clone()];
        for item in items {
            rows.push(
                names
                    .iter()
                    .map(|name| match &item[name] {
                        Json::String(s) => s.clone(),
                        Json::Null => String::new(),
                        other => other.to_string(),
                    })
                    .collect(),
            );
        }
        write_rows(rows, r.arg(1), false)
    }
}

pub fn reshape(r: &Request) -> Done {
    let mut rows = read_rows(&r.text, r.arg(0))?;
    if r.on(2) {
        let mut cols = vec![Vec::with_capacity(rows.len()); rows[0].len()];
        for row in rows {
            for (i, value) in row.into_iter().enumerate() {
                cols[i].push(value);
            }
        }
        rows = cols;
    }
    write_rows(rows, r.arg(1), r.on(3))
}

pub fn select(r: &Request) -> Done {
    let mut rows = read_rows(&r.text, r.arg(1))?;
    let cols = r
        .arg(0)
        .split(',')
        .map(|v| whole(v, "Column", 1, rows[0].len()))
        .collect::<Result<Vec<_>, _>>()?;
    if cols.iter().collect::<HashSet<_>>().len() != cols.len() {
        return Err("List each column only once.".into());
    }
    for row in &mut rows {
        *row = cols.iter().map(|i| row[*i - 1].clone()).collect();
    }
    write_rows(rows, r.arg(1), false)
}

pub fn markup(r: &Request) -> Done {
    let rows = read_rows(&r.text, r.arg(1))?;
    let mut out = String::new();
    if r.arg(0) == "HTML" {
        out.push_str("<table>\n");
        for (i, row) in rows.iter().enumerate() {
            let el = if i == 0 { "th" } else { "td" };
            out.push_str("  <tr>");
            for cell in row {
                out.push_str(&format!("<{el}>{}</{el}>", html_escape::encode_text(cell)));
            }
            out.push_str("</tr>\n");
        }
        out.push_str("</table>\n");
        Ok(Output::new(out, "html"))
    } else {
        for (i, row) in rows.iter().enumerate() {
            out.push('|');
            for cell in row {
                let value = html_escape::encode_text(cell)
                    .replace('\\', "\\\\")
                    .replace('|', "\\|")
                    .replace("\r\n", "\n")
                    .replace(['\n', '\r'], "<br>");
                out.push_str(&format!(" {value} |"));
            }
            out.push('\n');
            if i == 0 {
                out.push_str(&format!("|{}\n", " --- |".repeat(row.len())));
            }
        }
        Ok(Output::new(out, "md"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_with_commas_quotes_and_linebreaks_survive_a_roundtrip() {
        let (tool, mut r) = sample("csv-json");
        let input = "name,note\n\"River, Max\",\"line 1\n\"\"day two\"\"\"\n";
        r.text = input.into();
        r.text = tool.run(&r).unwrap().text;
        r.options[0] = "JSON to CSV".into();
        assert_eq!(tool.run(&r).unwrap().text, input);
    }

    #[test]
    fn rejects_lossy_headers_and_irregular_rows() {
        let (tool, mut r) = sample("csv-json");
        for invalid in [
            "a,a\n1,2",
            "a,b\n1",
            "a,b\n1,\"unfinished",
            "a,b\n1,\"value\"extra",
        ] {
            r.text = invalid.into();
            assert!(tool.run(&r).is_err());
        }
    }
}
