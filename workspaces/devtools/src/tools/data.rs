mod table;
mod xml;

use super::*;
use serde::{Deserialize, Serialize, de};
use serde_json::{Map, Value as Json, json};
use std::{collections::BTreeSet, fmt};

const OBJECT: &str = r#"{"project":"Orchid","build":42,"items":[{"name":"api","ready":true},{"name":"web","ready":false}]}"#;
const TABLE: &str = "city,visits,note\nKyoto,180,\"spring, early\"\nSeattle,232,summer\n";
const XML: &str = r#"<shelf id="7"><book>Arc</book><book>Atlas &amp; Co.</book></shelf>"#;
const SEPARATORS: &[&str] = &["Comma", "Tab", "Semicolon", "Pipe"];
const STYLES: &[&str] = &["2 spaces", "4 spaces", "Tabs", "Compact"];

pub const TOOLS: &[Tool] = &[
    Tool::new("json", "JSON studio", "Validate, explore the tree, indent or minify a JSON value.", "viewer lint pretty compact sort keys", OBJECT, studio)
        .options(&[Choice("Format", STYLES), Flag("Sort keys", false)]),
    Tool::new("pointer", "JSON pointer", "Read one RFC 6901 path. Escape / as ~1 and ~ as ~0; blank means the root.", "extract find query path", OBJECT, pointer)
        .options(&[Value("Path", "/items/1/name"), Flag("Unquote strings", true)]),
    Tool::new("paths", "JSON paths", "Flatten leaves and empty containers into a map of JSON pointers.", "flatten nested objects array keys", OBJECT, paths),
    Tool::new("json-diff", "JSON diff", "Compare values, ignoring object key order. Export changes as RFC 6902 operations.", "compare patch add remove replace", OBJECT, diff)
        .pair("After", r#"{"project":"Orchid","build":43,"items":[{"name":"api","ready":true}]}"#),
    Tool::new("merge", "JSON merge patch", "Apply an RFC 7396 patch. Null removes object members; arrays are replaced.", "combine update config", OBJECT, merge)
        .pair("Patch", r#"{"items":null,"build":43,"published":true}"#),
    Tool::new("ndjson", "JSON lines", "Convert nonblank JSON lines to an array, or an array to one record per line.", "jsonl ndjson stream", "{\"id\":1}\n{\"id\":2}", lines)
        .options(&[Choice("Direction", &["Lines to array", "Array to lines"])]),
    Tool::new("typescript", "JSON to TypeScript", "Infer a structural type from an example. Arrays collect distinct element types.", "types interface schema ts", OBJECT, typescript)
        .options(&[Value("Type name", "Project")]),
    Tool::new("yaml-json", "JSON and YAML", "Convert JSON or one YAML document with string keys. Aliases and custom tags are not supported.", "yml converter", OBJECT, yaml_json)
        .options(&[Choice("Direction", &["JSON to YAML", "YAML to JSON"])]),
    Tool::new("toml-json", "JSON and TOML", "Convert config tables. TOML dates become strings; null and unsigned-only integers cannot be written as TOML.", "config settings", OBJECT, toml_json)
        .options(&[Choice("Direction", &["JSON to TOML", "TOML to JSON"])]),
    Tool::new("csv-json", "CSV and JSON", "Use a header row and string cells, or a JSON array of flat objects. Missing and null cells become blank.", "table tsv spreadsheet delimiter", TABLE, table::json)
        .options(&[Choice("Direction", &["CSV to JSON", "JSON to CSV"]), Choice("Separator", SEPARATORS)]),
    Tool::new("xml-json", "XML and JSON", "Map elements to string values, @attributes and repeated siblings to arrays. Use #text for text with attributes.", "markup converter", XML, xml::convert)
        .options(&[Choice("Direction", &["XML to JSON", "JSON to XML"])]),
    Tool::new("yaml", "YAML formatter", "Reformat one YAML document by value. Comments and style are not retained; no tags or aliases.", "yml pretty validate", "name: Iris\nservers: [east, west]\nactive: true", yaml),
    Tool::new("toml", "TOML formatter", "Validate and reformat a TOML table. Comments and original key order may change.", "config pretty cargo", "[display]\nwidth=1024\nmodes=['light','dark']", toml)
        .options(&[Flag("Expanded arrays", true)]),
    Tool::new("xml", "XML formatter", "Indent element-only XML without changing mixed content or preserved whitespace. No DTDs.", "validate pretty compact markup", XML, xml::format)
        .options(&[Choice("Indent", STYLES)]),
    Tool::new("sql", "SQL formatter", "Lay out common SQL statements. Formatting only: no execution or database access.", "query pretty indent", "select name,count(*) as visits from events where active=1 group by name order by visits desc;", sql)
        .options(&[Choice("Keywords", &["Uppercase", "Lowercase", "Preserve"]), Choice("Indent", &["2 spaces", "4 spaces", "Tabs"])]),
    Tool::new("csv", "CSV workshop", "Change separators and line endings or transpose a rectangular table. Quoted cells can contain line breaks.", "tsv rows columns transpose delimiter", TABLE, table::reshape)
        .options(&[Choice("Read", SEPARATORS), Choice("Write", &["Tab", "Comma", "Semicolon", "Pipe"]), Flag("Transpose", false), Flag("CRLF", false)]),
    Tool::new("csv-select", "CSV columns", "Select and reorder columns by 1-based position. Use commas, for example 3,1,2.", "project filter extract tsv", TABLE, table::select)
        .options(&[Value("Columns", "2,1"), Choice("Separator", SEPARATORS)]),
    Tool::new("csv-table", "CSV to table", "Make an escaped Markdown or HTML table. The first row supplies headings.", "tsv markdown html", TABLE, table::markup)
        .options(&[Choice("Format", &["Markdown", "HTML"]), Choice("Separator", SEPARATORS)]),
];

// serde_json::Value normally accepts duplicate keys and keeps only the last one.
struct Unique(Json);

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> de::Visitor<'de> for Visitor {
            type Value = Unique;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a JSON value")
            }
            fn visit_bool<E>(self, v: bool) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_f64<E>(self, v: f64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_str<E>(self, v: &str) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_unit<E>(self) -> Result<Unique, E> {
                Ok(Unique(Json::Null))
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Unique, A::Error> {
                let mut values = Vec::new();
                while let Some(Unique(v)) = seq.next_element()? {
                    values.push(v);
                }
                Ok(Unique(Json::Array(values)))
            }
            fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Unique, A::Error> {
                let mut values = Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if values.contains_key(&key) {
                        return Err(de::Error::custom(format!("duplicate key {key:?}")));
                    }
                    values.insert(key, map.next_value::<Unique>()?.0);
                }
                Ok(Unique(Json::Object(values)))
            }
        }
        d.deserialize_any(Visitor)
    }
}

fn read(s: &str) -> Result<Json, String> {
    let value = serde_json::from_str::<Unique>(s)
        .map_err(|e| format!("JSON: {e}"))?
        .0;
    // Refuse silent rounding, including an integer outside the supported 64-bit range.
    let mut bytes = s.bytes().peekable();
    while let Some(c) = bytes.next() {
        if c == b'"' {
            while let Some(ch) = bytes.next() {
                match ch {
                    b'"' => break,
                    b'\\' => {
                        bytes.next();
                    }
                    _ => {}
                }
            }
        } else if c.is_ascii_digit() || c == b'-' {
            let mut token = String::from(c as char);
            while let Some(ch) =
                bytes.next_if(|b| matches!(*b, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-'))
            {
                token.push(ch as char);
            }
            if token.len() > 15 || token.contains(['e', 'E']) {
                let n = token
                    .parse::<serde_json::Number>()
                    .map_err(|e| e.to_string())?;
                if n.is_f64()
                    && (!token.contains(['.', 'e', 'E'])
                        || decimal(&token) != decimal(&n.to_string()))
                {
                    return Err(
                        "A JSON number would lose precision. Quote long numbers as strings.".into(),
                    );
                }
            }
        }
    }
    Ok(value)
}

fn decimal(s: &str) -> (String, i64) {
    let (mantissa, exponent) = s.split_once(['e', 'E']).unwrap_or((s, "0"));
    let exponent = exponent.parse::<i64>().unwrap_or(i64::MIN / 2);
    let places = mantissa.split_once('.').map_or(0, |(_, f)| f.len());
    let digits = mantissa.trim_start_matches('-').replace('.', "");
    let significant = digits.trim_end_matches('0');
    if significant.is_empty() {
        return (String::new(), 0);
    }
    let offset = (digits.len() - significant.len()) as i64 - places as i64;
    (
        significant.trim_start_matches('0').into(),
        exponent.saturating_add(offset),
    )
}

fn json_output(value: Json) -> Done {
    formatted(value, "2 spaces")
}

fn formatted(value: Json, style: &str) -> Done {
    let text = if style == "Compact" {
        serde_json::to_string(&value).map_err(|e| e.to_string())?
    } else {
        let spaces = match style {
            "Tabs" => "\t",
            "4 spaces" => "    ",
            _ => "  ",
        };
        let formatter = serde_json::ser::PrettyFormatter::with_indent(spaces.as_bytes());
        let mut bytes = Vec::new();
        let mut serializer = serde_json::Serializer::with_formatter(&mut bytes, formatter);
        value
            .serialize(&mut serializer)
            .map_err(|e| e.to_string())?;
        String::from_utf8(bytes).map_err(|e| e.to_string())?
    };
    Ok(Output::new(text, "json").preview(Preview::Json(value)))
}

fn studio(r: &Request) -> Done {
    let mut json = read(&r.text)?;
    if r.on(1) {
        json.sort_all_objects();
    }
    formatted(json, r.arg(0))
}

fn pointer(r: &Request) -> Done {
    let mut root = read(&r.text)?;
    let pointer = r.arg(0);
    if !pointer.is_empty() && !pointer.starts_with('/')
        || pointer
            .split('~')
            .skip(1)
            .any(|s| !s.starts_with(['0', '1']))
    {
        return Err("Use a path beginning with / and escape ~ as ~0 and / as ~1.".into());
    }
    let v = root
        .pointer_mut(pointer)
        .ok_or("No value at that path. Check array indices (start at 0) and key spelling.")?
        .take();
    if r.on(1)
        && let Json::String(s) = v
    {
        return plain(s);
    }
    json_output(v)
}

fn child(path: &str, key: &str) -> String {
    format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"))
}

fn paths(r: &Request) -> Done {
    fn visit(
        v: Json,
        path: String,
        out: &mut Map<String, Json>,
        size: &mut usize,
    ) -> Result<(), String> {
        match v {
            Json::Object(map) if !map.is_empty() => {
                for (key, value) in map {
                    visit(value, child(&path, &key), out, size)?;
                }
            }
            Json::Array(values) if !values.is_empty() => {
                for (i, value) in values.into_iter().enumerate() {
                    visit(value, format!("{path}/{i}"), out, size)?;
                }
            }
            _ => {
                *size += path.len();
                limit(
                    *size,
                    REPORT_LIMIT,
                    "The flattened path list exceeds 4 MiB.",
                )?;
                out.insert(path, v);
            }
        }
        Ok(())
    }
    let mut out = Map::new();
    visit(read(&r.text)?, String::new(), &mut out, &mut 0)?;
    json_output(Json::Object(out))
}

fn diff(r: &Request) -> Done {
    fn visit(
        a: &Json,
        b: &Json,
        path: &str,
        ops: &mut Vec<Json>,
        size: &mut usize,
    ) -> Result<(), String> {
        if a == b {
            return Ok(());
        }
        let mut push = |op: Json| -> Result<(), String> {
            *size += op["path"].as_str().map_or(0, str::len) + 64;
            limit(
                *size,
                REPORT_LIMIT,
                "The change list is too large. Compare smaller objects.",
            )?;
            ops.push(op);
            Ok(())
        };
        match (a, b) {
            (Json::Object(left), Json::Object(right)) => {
                for key in left.keys().filter(|k| !right.contains_key(*k)) {
                    push(json!({"op":"remove", "path":child(path, key)}))?;
                }
                for (key, value) in right.iter().filter(|(k, _)| !left.contains_key(*k)) {
                    push(json!({"op":"add", "path":child(path, key), "value":value}))?;
                }
                for (key, value) in left {
                    if let Some(after) = right.get(key) {
                        visit(value, after, &child(path, key), ops, size)?;
                    }
                }
            }
            (Json::Array(left), Json::Array(right)) => {
                for index in (right.len()..left.len()).rev() {
                    push(json!({"op":"remove", "path":format!("{path}/{index}")}))?;
                }
                for value in right.iter().skip(left.len()) {
                    push(json!({"op":"add", "path":format!("{path}/-"), "value":value}))?;
                }
                for (i, (before, after)) in left.iter().zip(right).enumerate() {
                    visit(before, after, &format!("{path}/{i}"), ops, size)?;
                }
            }
            _ => push(json!({"op":"replace", "path":path, "value":b}))?,
        }
        Ok(())
    }
    let a = read(&r.text)?;
    let b = read(&r.second).map_err(|e| format!("After: {e}"))?;
    let mut ops = Vec::new();
    visit(&a, &b, "", &mut ops, &mut 0)?;
    json_output(Json::Array(ops))
}

fn merge(r: &Request) -> Done {
    fn apply(target: &mut Json, patch: Json) {
        if let Json::Object(map) = patch {
            if !target.is_object() {
                *target = json!({});
            }
            let target = target.as_object_mut().unwrap();
            for (key, value) in map {
                if value.is_null() {
                    target.remove(&key);
                } else {
                    apply(target.entry(key).or_insert(Json::Null), value);
                }
            }
        } else {
            *target = patch;
        }
    }
    let mut target = read(&r.text)?;
    apply(
        &mut target,
        read(&r.second).map_err(|e| format!("Patch: {e}"))?,
    );
    json_output(target)
}

fn lines(r: &Request) -> Done {
    if r.arg(0) == "Lines to array" {
        let mut values = Vec::new();
        for (i, s) in r
            .text
            .lines()
            .enumerate()
            .filter(|(_, s)| !s.trim().is_empty())
        {
            values.push(read(s).map_err(|e| format!("Line {}: {e}", i + 1))?);
        }
        json_output(Json::Array(values))
    } else {
        let Json::Array(values) = read(&r.text)? else {
            return Err("Expected a JSON array.".into());
        };
        let mut out = String::new();
        for v in values {
            out.push_str(&v.to_string());
            out.push('\n');
        }
        Ok(Output::new(out, "jsonl"))
    }
}

fn typescript(r: &Request) -> Done {
    fn infer(v: &Json, level: usize) -> String {
        match v {
            Json::Null => "null".into(),
            Json::Bool(_) => "boolean".into(),
            Json::Number(_) => "number".into(),
            Json::String(_) => "string".into(),
            Json::Array(items) if items.is_empty() => "unknown[]".into(),
            Json::Array(items) => {
                let union: BTreeSet<_> = items.iter().map(|v| infer(v, level)).collect();
                format!(
                    "Array<{}>",
                    union.into_iter().collect::<Vec<_>>().join(" | ")
                )
            }
            Json::Object(fields) => {
                let indent = "  ".repeat(level);
                let mut out = String::from("{\n");
                for (k, v) in fields {
                    out.push_str(&format!(
                        "{indent}  {}: {};\n",
                        Json::String(k.clone()),
                        infer(v, level + 1)
                    ));
                }
                format!("{out}{indent}}}")
            }
        }
    }
    let name = r.arg(0).trim();
    if !name.starts_with(|c: char| c.is_ascii_uppercase())
        || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(
            "Start the type name with A–Z and use only letters, digits or underscores.".into(),
        );
    }
    Ok(Output::new(
        format!("export type {name} = {};\n", infer(&read(&r.text)?, 0)),
        "ts",
    ))
}

fn read_yaml(s: &str) -> Result<serde_yaml_ng::Value, String> {
    if s.split(|c: char| c.is_whitespace() || "[]{},:".contains(c))
        .any(|w| w.len() > 1 && w.starts_with(['&', '*', '!']))
    {
        return Err(
            "For a bounded conversion, remove YAML anchors, aliases and tags first.".into(),
        );
    }
    serde_yaml_ng::from_str(s).map_err(|e| format!("YAML: {e}"))
}

fn yaml_json(r: &Request) -> Done {
    use serde_yaml_ng::Value as Yaml;
    fn convert(v: Yaml) -> Result<Json, String> {
        match v {
            Yaml::Mapping(map) => {
                let mut out = Map::new();
                for (k, v) in map {
                    let Yaml::String(key) = k else {
                        return Err(
                            "YAML keys must be strings for JSON. Quote numeric keys.".into()
                        );
                    };
                    out.insert(key, convert(v)?);
                }
                Ok(Json::Object(out))
            }
            Yaml::Sequence(items) => items
                .into_iter()
                .map(convert)
                .collect::<Result<Vec<_>, _>>()
                .map(Json::Array),
            Yaml::Number(ref n) if n.as_f64().is_none_or(|x| !x.is_finite()) => {
                Err("JSON numbers must be finite.".into())
            }
            Yaml::Tagged(_) => Err("YAML tags cannot be converted to JSON.".into()),
            _ => serde_json::to_value(v).map_err(|e| e.to_string()),
        }
    }
    if r.arg(0) == "JSON to YAML" {
        Ok(Output::new(
            serde_yaml_ng::to_string(&read(&r.text)?).map_err(|e| e.to_string())?,
            "yaml",
        ))
    } else {
        json_output(convert(read_yaml(&r.text)?)?)
    }
}

fn yaml(r: &Request) -> Done {
    let text = serde_yaml_ng::to_string(&read_yaml(&r.text)?).map_err(|e| e.to_string())?;
    Ok(Output::new(text, "yaml"))
}

fn read_toml(s: &str) -> Result<toml::Table, String> {
    toml::from_str(s).map_err(|e| format!("TOML: {e}"))
}

fn toml_json(r: &Request) -> Done {
    fn as_json(v: toml::Value) -> Result<Json, String> {
        use toml::Value::*;
        match v {
            Datetime(d) => Ok(Json::String(d.to_string())),
            Float(n) if !n.is_finite() => Err("JSON numbers must be finite.".into()),
            Array(a) => a
                .into_iter()
                .map(as_json)
                .collect::<Result<Vec<_>, _>>()
                .map(Json::Array),
            Table(t) => {
                let mut object = Map::new();
                for (k, v) in t {
                    object.insert(k, as_json(v)?);
                }
                Ok(Json::Object(object))
            }
            _ => serde_json::to_value(v).map_err(|e| e.to_string()),
        }
    }
    fn valid(v: &Json) -> bool {
        match v {
            Json::Null => false,
            Json::Object(m) => m.values().all(valid),
            Json::Array(a) => a.iter().all(valid),
            Json::Number(n) => !n.is_u64() || n.is_i64(),
            _ => true,
        }
    }
    if r.arg(0) == "JSON to TOML" {
        let json = read(&r.text)?;
        if !json.is_object() || !valid(&json) {
            return Err(
                "TOML needs a root object without nulls. Integers must fit signed 64 bits.".into(),
            );
        }
        Ok(Output::new(
            toml::to_string_pretty(&json).map_err(|e| e.to_string())?,
            "toml",
        ))
    } else {
        json_output(as_json(toml::Value::Table(read_toml(&r.text)?))?)
    }
}

fn toml(r: &Request) -> Done {
    let table = read_toml(&r.text)?;
    let text = if r.on(0) {
        toml::to_string_pretty(&table)
    } else {
        toml::to_string(&table)
    };
    Ok(Output::new(text.map_err(|e| e.to_string())?, "toml"))
}

fn sql(r: &Request) -> Done {
    use sqlformat::{FormatOptions, Indent, QueryParams};
    limit(
        r.text.len(),
        24 * 1024,
        "Format up to 24 KiB of SQL at a time.",
    )?;
    limit(
        r.text.matches('(').count(),
        512,
        "Split this SQL into smaller statements first.",
    )?;
    let options = FormatOptions {
        indent: match r.arg(1) {
            "Tabs" => Indent::Tabs,
            "4 spaces" => Indent::Spaces(4),
            _ => Indent::Spaces(2),
        },
        uppercase: match r.arg(0) {
            "Uppercase" => Some(true),
            "Lowercase" => Some(false),
            _ => None,
        },
        ..Default::default()
    };
    Ok(Output::new(
        sqlformat::format(&r.text, &QueryParams::None, &options),
        "sql",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_members_precision_loss_and_bad_paths_are_reported() {
        assert!(read(r#"{"nested":{"a":1,"a":2}}"#).is_err());
        assert!(read("[18446744073709551616]").is_err());
        assert!(read("1.1234567890123456789").is_err());
        assert_eq!(read("18446744073709551615").unwrap(), u64::MAX);
        let (tool, mut r) = sample("pointer");
        r.text = r#"{"a/b":{"~name":"value"}}"#.into();
        r.options[0] = "/a~1b/~0name".into();
        assert_eq!(tool.run(&r).unwrap().text, "value");
        r.options[0] = "/a~2".into();
        assert!(tool.run(&r).is_err());
    }

    #[test]
    fn diff_handles_objects_and_removes_array_entries_from_the_end() {
        let (tool, mut r) = sample("json-diff");
        r.text = r#"{"x":1,"a/b":[1,2,3]}"#.into();
        r.second = r#"{"a/b":[1],"x":1}"#.into();
        let ops = read(&tool.run(&r).unwrap().text).unwrap();
        assert_eq!(
            ops,
            json!([{"op":"remove","path":"/a~1b/2"},{"op":"remove","path":"/a~1b/1"}])
        );
    }

    #[test]
    fn config_round_trips_preserve_data_and_reject_unsupported_values() {
        for id in ["toml-json", "yaml-json"] {
            let (tool, mut r) = sample(id);
            r.text = tool.run(&r).unwrap().text;
            r.options[0] = "reverse".into();
            assert_eq!(
                read(&tool.run(&r).unwrap().text).unwrap(),
                read(OBJECT).unwrap()
            );
        }
        let (tool, mut r) = sample("toml-json");
        r.text = r#"{"nested":{"missing":null}}"#.into();
        assert!(tool.run(&r).is_err());
        assert!(read_yaml("x: &x [1]\ny: [*x, *x]").is_err());
        assert!(read_yaml("title: Salt & pepper").is_ok());
    }
}
