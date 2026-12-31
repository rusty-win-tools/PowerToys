use super::*;
use roxmltree::{Document, Node, ParsingOptions};

fn parse(s: &str) -> Result<Document<'_>, String> {
    let options = ParsingOptions {
        nodes_limit: 35_000,
        allow_dtd: false,
        ..Default::default()
    };
    let doc = Document::parse_with_options(s, options).map_err(|e| format!("XML: {e}"))?;
    if doc
        .descendants()
        .any(|node| node.ancestors().take(67).count() > 66)
    {
        return Err("Use XML with at most 64 nested elements.".into());
    }
    Ok(doc)
}

pub fn format(r: &Request) -> Done {
    let doc = parse(&r.text)?;
    let root = doc.root_element();
    let indent = match r.arg(0) {
        "Compact" => "",
        "Tabs" => "\t",
        "4 spaces" => "    ",
        _ => "  ",
    };
    let mut out = r.text[..root.range().start].to_owned();
    layout(&mut out, &r.text, root, indent, 0)?;
    out.push_str(&r.text[root.range().end..]);
    Ok(Output::new(out, "xml"))
}

fn layout(
    out: &mut String,
    source: &str,
    node: Node<'_, '_>,
    indent: &str,
    depth: usize,
) -> Result<(), String> {
    let raw = &source[node.range()];
    if !node.is_element()
        || node.attribute(("http://www.w3.org/XML/1998/namespace", "space")) == Some("preserve")
        || node.children().all(|c| c.is_text())
        || node.children().any(|c| {
            c.is_text()
                && (!c.text().unwrap_or_default().trim().is_empty()
                    || source[c.range()].starts_with("<![CDATA["))
        })
    {
        return append(out, raw);
    }
    // Reuse the original tags, including namespace prefixes and quoted attributes.
    let mut quote = None;
    let mut end = 0;
    for (i, ch) in raw.char_indices() {
        match quote {
            Some(c) if c == ch => quote = None,
            None if matches!(ch, '"' | '\'') => quote = Some(ch),
            None if ch == '>' => {
                end = i + 1;
                break;
            }
            _ => {}
        }
    }
    let close = raw.rfind("</").ok_or("XML: missing end tag.")?;
    append(out, &raw[..end])?;
    for child in node.children().filter(|c| !c.is_text()) {
        if !indent.is_empty() {
            append(out, &format!("\n{}", indent.repeat(depth + 1)))?;
        }
        layout(out, source, child, indent, depth + 1)?;
    }
    if !indent.is_empty() {
        append(out, &format!("\n{}", indent.repeat(depth)))?;
    }
    append(out, &raw[close..])
}

fn as_json(node: Node<'_, '_>) -> Result<Json, String> {
    if node.tag_name().namespace().is_some() || node.attributes().any(|a| a.namespace().is_some()) {
        return Err("The JSON mapping requires XML without namespaces.".into());
    }
    let mut fields = Map::new();
    for attr in node.attributes() {
        fields.insert(
            format!("@{}", attr.name()),
            Json::String(attr.value().into()),
        );
    }
    let content = node
        .children()
        .filter(|c| c.is_text())
        .filter_map(|c| c.text())
        .collect::<String>();
    if !node.children().any(|c| c.is_element()) {
        if fields.is_empty() {
            return Ok(Json::String(content));
        }
        if !content.is_empty() {
            fields.insert("#text".into(), Json::String(content));
        }
    } else if !content.trim().is_empty() {
        return Err("Mixed text and elements cannot be represented without losing order. Use XML formatter.".into());
    }
    let mut previous = "";
    for child in node.children().filter(|c| c.is_element()) {
        let key = child.tag_name().name();
        let value = as_json(child)?;
        if let Some(old) = fields.get_mut(key) {
            if key != previous {
                return Err(
                    "Group repeated XML siblings together to preserve element order.".into(),
                );
            }
            if let Json::Array(values) = old {
                values.push(value);
            } else {
                *old = Json::Array(vec![old.take(), value]);
            }
        } else {
            fields.insert(key.into(), value);
        }
        previous = key;
    }
    Ok(Json::Object(fields))
}

fn check_name(key: &str) -> Result<(), String> {
    if !key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
        || key == "xmlns"
    {
        return Err(format!(
            "Invalid XML name {key:?}. Use ASCII letters, digits, _, - and . without namespaces."
        ));
    }
    Ok(())
}

fn escaped(value: &Json) -> Result<String, String> {
    let text = match value {
        Json::String(s) => s.to_owned(),
        Json::Bool(_) | Json::Number(_) => value.to_string(),
        _ => {
            return Err(
                "Use strings, numbers or booleans for XML text and attributes; no nulls.".into(),
            );
        }
    };
    Ok(html_escape::encode_double_quoted_attribute(&text)
        .replace('>', "&gt;")
        .replace('\r', "&#13;")
        .replace('\n', "&#10;")
        .replace('\t', "&#9;"))
}

fn element(out: &mut String, name: &str, value: &Json) -> Result<(), String> {
    check_name(name)?;
    if let Json::Array(items) = value {
        if items.is_empty() || items.iter().any(Json::is_array) {
            return Err("Use nonempty, single-level arrays for sibling elements.".into());
        }
        limit(
            name.len() * items.len() * 2,
            REPORT_LIMIT,
            "The repeated XML tag is too long.",
        )?;
        for item in items {
            element(out, name, item)?;
        }
        return Ok(());
    }
    append(out, &format!("<{name}"))?;
    if let Json::Object(fields) = value {
        for (key, v) in fields {
            if let Some(attr) = key.strip_prefix('@') {
                check_name(attr)?;
                append(out, &format!(" {attr}=\"{}\"", escaped(v)?))?;
            }
        }
        append(out, ">")?;
        for (key, v) in fields.iter().filter(|(key, _)| !key.starts_with('@')) {
            if key == "#text" {
                append(out, &escaped(v)?)?;
            } else {
                if fields.contains_key("#text") {
                    return Err("Use either #text or children, not both.".into());
                }
                element(out, key, v)?;
            }
        }
    } else {
        append(out, &format!(">{}", escaped(value)?))?;
    }
    append(out, &format!("</{name}>"))
}

pub fn convert(r: &Request) -> Done {
    if r.arg(0) == "XML to JSON" {
        let doc = parse(&r.text)?;
        if doc.descendants().any(|n| n.is_comment() || n.is_pi()) {
            return Err(
                "Remove XML comments and processing instructions before converting to JSON.".into(),
            );
        }
        let root = doc.root_element();
        let mut map = Map::new();
        map.insert(root.tag_name().name().into(), as_json(root)?);
        json_output(Json::Object(map))
    } else {
        let json = read(&r.text)?;
        let fields = json
            .as_object()
            .filter(|m| m.len() == 1)
            .ok_or("Provide an object with a single root element.")?;
        let (key, value) = fields.iter().next().unwrap();
        if value.is_array() {
            return Err("The XML root cannot be a list. Wrap it in an object.".into());
        }
        let mut out = String::new();
        element(&mut out, key, value)?;
        parse(&out)?;
        Ok(Output::new(out, "xml"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_preserves_entities_repeated_elements_and_attributes() {
        let (tool, mut r) = sample("xml-json");
        r.text = tool.run(&r).unwrap().text;
        assert_eq!(read(&r.text).unwrap()["shelf"]["book"][1], "Atlas & Co.");
        r.options[0] = "JSON to XML".into();
        assert_eq!(tool.run(&r).unwrap().text, XML);
    }

    #[test]
    fn layout_leaves_mixed_content_and_declarations_intact_and_rejects_dtd() {
        let (tool, mut r) = sample("xml");
        r.text = r#"<?xml version="1.0"?><r n=">"><p>Go <b>now</b>!</p><!-- c --></r>"#.into();
        let s = tool.run(&r).unwrap().text;
        assert!(s.contains("\n  <p>Go <b>now</b>!</p>\n  <!-- c -->"));
        assert!(parse(&s).is_ok());
        assert!(parse("<!DOCTYPE r [<!ENTITY txt 'x'>]><r>&txt;</r>").is_err());
    }
}
