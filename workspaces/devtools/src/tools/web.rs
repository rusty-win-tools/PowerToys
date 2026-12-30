mod design;

use super::*;
use percent_encoding::percent_decode_str;
use pulldown_cmark::{Event, Options, Parser, Tag, html};
use semver::{Version, VersionReq};
use std::fmt::Write;
use url::Url;

pub const TOOLS: &[Tool] = &[
    Tool::new("url", "URL inspector", "Parse an HTTP(S) address locally. Inspect normalized components and repeated query values. No requests.", "parse host path query fragment", "https://example.org:8443/notes/read%20me?tag=one&tag=two#start", url),
    Tool::new("query", "Query strings", "Build or parse form queries as JSON arrays of [name, value] strings. Order and duplicate names are preserved.", "parameters search url form encode decode", "q=green+tea&item=12&item=34", query)
        .options(&[Choice("Direction", &["Query to JSON", "JSON to query"])]),
    Tool::new("markdown", "Markdown to HTML", "Create a sanitized HTML fragment. Raw HTML is escaped. Images and non-HTTP(S) links are stripped.", "safe markdown tables commonmark render", "# Build notes\n\n- **Review** updates\n- Run `cargo test`\n\n[Project](https://example.org)", markdown)
        .options(&[Flag("Tables", true), Flag("Strikethrough", true), Flag("Hard breaks", false)]),
    Tool::new("meta", "HTML meta tags", "Use the first line as a page title and the rest as its description. Canonical URL is optional.", "seo metadata opengraph social share", "Field notes\nA lightweight field guide to summer flowers.", meta)
        .options(&[Value("Canonical URL", ""), Value("Author", ""), Flag("Open Graph", true)]),
    Tool::new("status", "HTTP status codes", "Find a status code, phrase or class like 4xx. Blank lists known responses.", "reference web errors rest", "404", status)
        .input(Input::Optional),
    Tool::new("mime", "MIME lookup", "Enter a filename, extension, or media type per line. Based on file extensions only, not content.", "reference type extension content-type", "logo.svg\nwebp\napplication/json", mime),
    Tool::new("git", "Git field guide", "Find a local Git workflow by keyword. These are reference examples only; nothing is run.", "memo cheatsheet reference branches commit status", "branch", git)
        .input(Input::Optional),
    Tool::new("semver", "Version checker", "Check SemVer versions against a Cargo-style requirement. Enter one version per line.", "semantic version range dependency requirement", "1.2.3\n1.8.0\n2.0.0-rc.1", semver)
        .options(&[Value("Requirement", "^1.2")]),
    Tool::new("qr", "QR code", "Encode ordinary text for sharing. Export crisp SVG or PNG with a four-module quiet zone.", "generate offline barcode qr png svg", "Meet in Studio B at 14:00", design::qr)
        .options(&[Choice("Correction", &["M · 15%", "L · 7%", "Q · 25%", "H · 30%"]), Value("Pixels/module", "6")]),
    Tool::new("placeholder", "SVG placeholder", "Create a labeled image with fixed dimensions and CSS colors. The preview approximates font metrics.", "image dummy banner mockup", "Cover art", design::placeholder)
        .options(&[Value("Width", "960"), Value("Height", "540"), Value("Background", "#19385D"), Value("Text color", "#F9FBFF")]),
    Tool::new("color", "Color converter", "Enter one CSS color per line: hex, rgb(), hsl() or names. See 8-bit sRGB, hex and HSL.", "picker rgba hsla palette swatches", "#824AE3\nrgb(20, 170, 141)\ncoral", design::color),
    Tool::new("contrast", "Contrast checker", "Enter the foreground color. Check WCAG 2 text contrast on an opaque background.", "color accessibility aaa ratio aa readable", "#5432AA", design::contrast)
        .options(&[Value("Background", "#FFFFFF")]),
    Tool::new("palette", "Color scale", "Mix a base CSS color with white and black in sRGB. Export a scale of CSS custom properties.", "palette shades tints swatches", "#3D68C4", design::palette)
        .options(&[Value("Steps each side", "4")]),
    Tool::new("gradient", "CSS gradient", "Enter 2–16 CSS colors, one per line. Create evenly spaced gradient stops.", "linear radial background design", "#35226F\n#A544C9\n#F19A55", design::gradient)
        .options(&[Choice("Type", &["Linear", "Radial"]), Value("Angle (deg)", "120")]),
    Tool::new("shadow", "CSS box shadow", "Enter a CSS shadow color. Offsets, blur and spread are in pixels.", "design box-shadow inset", "rgba(18, 27, 44, 0.24)", design::shadow)
        .options(&[Value("X", "0"), Value("Y", "8"), Value("Blur", "24"), Value("Spread", "-4"), Flag("Inset", false)]),
    Tool::new("clamp", "Fluid typography", "Enter minimum and maximum font sizes in px, separated by a space. Interpolate between viewport widths.", "css clamp responsive design rem vw", "16 32", design::clamp)
        .options(&[Value("Min width", "360"), Value("Max width", "1280"), Value("Root px", "16")]),
    Tool::new("css-units", "CSS lengths", "Convert CSS lengths using your root and parent font sizes and viewport width, in pixels.", "pixel rem em pt vw px typography", "24", design::length)
        .options(&[Choice("From", &["px", "rem", "em", "pt", "vw"]), Value("Root px", "16"), Value("Parent px", "18"), Value("Viewport", "1440")]),
];

fn public_url(s: &str) -> Result<Url, String> {
    let text = s.trim();
    if text.contains(char::is_control) {
        return Err("Remove embedded control characters from the URL.".into());
    }
    codec::valid_percent(text)?;
    let url = Url::parse(text).map_err(|e| format!("URL: {e}. Include https:// or http://."))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("Enter an absolute HTTP or HTTPS URL.".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Remove user information from the URL before parsing.".into());
    }
    Ok(url)
}

fn pairs(s: &str) -> Result<Vec<(String, String)>, String> {
    codec::valid_percent(s)?;
    percent_decode_str(s)
        .decode_utf8()
        .map_err(|_| "The query contains bytes outside UTF-8.")?;
    Ok(url::form_urlencoded::parse(s.as_bytes())
        .into_owned()
        .collect())
}

fn url(r: &Request) -> Done {
    let url = public_url(&r.text)?;
    let mut out = format!(
        "Scheme    {}\nHost      {}\nPort      {}\nPath      {}\nFragment  {}\n\nNormalized\n{url}\n",
        url.scheme(),
        url.host_str().unwrap_or(""),
        url.port_or_known_default().unwrap_or_default(),
        url.path(),
        url.fragment().unwrap_or("—")
    );
    if let Some(query) = url.query() {
        out.push_str("\nQuery pairs\n");
        for (key, value) in pairs(query)? {
            let _ = writeln!(out, "{key:?} = {value:?}");
        }
    }
    plain(out)
}

fn query(r: &Request) -> Done {
    if r.arg(0) == "Query to JSON" {
        let q = r.text.trim();
        let values = pairs(q.strip_prefix('?').unwrap_or(q))?;
        Ok(Output::new(
            serde_json::to_string_pretty(&values).map_err(|e| e.to_string())?,
            "json",
        ))
    } else {
        let values = serde_json::from_str::<Vec<(String, String)>>(&r.text)
            .map_err(|e| format!("Expected [[\"name\", \"value\"], …]. {e}"))?;
        plain(
            url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs(values)
                .finish(),
        )
    }
}

fn markdown(r: &Request) -> Done {
    let mut options = Options::empty();
    options.set(Options::ENABLE_TABLES, r.on(0));
    options.set(Options::ENABLE_STRIKETHROUGH, r.on(1));
    let mut depth = 0usize;
    let mut references = 0usize;
    let mut events = Vec::new();
    for event in Parser::new_ext(&r.text, options) {
        limit(
            events.len(),
            100_000,
            "Too many Markdown elements. Split this document first.",
        )?;
        let safe = match event {
            Event::Html(text) | Event::InlineHtml(text) => Event::Text(text),
            Event::SoftBreak if r.on(2) => Event::HardBreak,
            Event::Start(tag) => {
                depth += 1;
                limit(depth, 64, "Markdown is nested more than 64 levels.")?;
                // Multiple links can expand a single long reference definition.
                if let Tag::Link {
                    dest_url, title, ..
                }
                | Tag::Image {
                    dest_url, title, ..
                } = &tag
                {
                    references += dest_url.len() + title.len();
                    limit(
                        references,
                        2 * 1024 * 1024,
                        "Expanded links exceed 2 MiB. Shorten the reference definitions.",
                    )?;
                }
                Event::Start(tag)
            }
            Event::End(tag) => {
                depth = depth.saturating_sub(1);
                Event::End(tag)
            }
            e => e,
        };
        events.push(safe);
    }
    let mut html = String::new();
    html::push_html(&mut html, events.into_iter());
    let safe = ammonia::Builder::default()
        .rm_tags(&["img"])
        .url_relative(ammonia::UrlRelative::Deny)
        .url_schemes(["http", "https"].into_iter().collect())
        .clean(&html)
        .to_string();
    Ok(Output::new(safe, "html"))
}

fn meta(r: &Request) -> Done {
    let mut lines = r.text.lines();
    let title = lines.next().unwrap_or_default().trim();
    if title.is_empty() {
        return Err("Use the first line for a page title.".into());
    }
    let description = lines.map(str::trim).collect::<Vec<_>>().join(" ");
    let title = html_escape::encode_safe(title);
    let description = html_escape::encode_safe(description.trim());
    let mut out = format!(
        "<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{title}</title>\n"
    );
    if !description.is_empty() {
        let _ = writeln!(out, "<meta name=\"description\" content=\"{description}\">");
    }
    if !r.arg(1).trim().is_empty() {
        let _ = writeln!(
            out,
            "<meta name=\"author\" content=\"{}\">",
            html_escape::encode_safe(r.arg(1).trim())
        );
    }
    if !r.arg(0).trim().is_empty() {
        let url = public_url(r.arg(0))?;
        let canonical = html_escape::encode_double_quoted_attribute(url.as_str());
        let _ = writeln!(out, "<link rel=\"canonical\" href=\"{canonical}\">");
        if r.on(2) {
            let _ = writeln!(out, "<meta property=\"og:url\" content=\"{canonical}\">");
        }
    }
    if r.on(2) {
        let _ = writeln!(
            out,
            "<meta property=\"og:type\" content=\"website\">\n<meta property=\"og:title\" content=\"{title}\">"
        );
        if !description.is_empty() {
            let _ = writeln!(
                out,
                "<meta property=\"og:description\" content=\"{description}\">"
            );
        }
    }
    Ok(Output::new(out, "html"))
}

fn status(r: &Request) -> Done {
    let classes = [
        "Informational",
        "Success",
        "Redirection",
        "Client error",
        "Server error",
    ];
    reference(
        &r.text,
        (100..600).filter_map(|n| {
            let reason = http::StatusCode::from_u16(n).ok()?.canonical_reason()?;
            let class = n / 100;
            Some(format!(
                "{n}  {reason}  ·  {class}xx {}",
                classes[class as usize - 1]
            ))
        }),
    )
}

fn mime(r: &Request) -> Done {
    let mut out = String::new();
    for line in r.text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let result = if line.contains('/') {
            mime_guess::get_mime_extensions_str(&line.to_ascii_lowercase())
                .map(|v| v.join(", "))
                .unwrap_or_else(|| "Unknown media type".into())
        } else {
            let ext = line.rsplit('.').next().unwrap_or(line);
            let guess = mime_guess::from_ext(ext);
            if guess.is_empty() {
                "Unknown extension".into()
            } else {
                guess.iter_raw().collect::<Vec<_>>().join(", ")
            }
        };
        append(&mut out, &format!("{line}  →  {result}\n"))?;
    }
    if out.is_empty() {
        return Err("Enter a file extension or media type.".into());
    }
    plain(out)
}

fn git(r: &Request) -> Done {
    let rows = [
        "git status --short --branch\n  Branch and changed files",
        "git diff\n  Unstaged edits against the index",
        "git diff --staged\n  Changes staged for commit",
        "git diff --stat main...HEAD\n  Branch summary since the common ancestor",
        "git diff --check\n  Inspect whitespace mistakes in edits",
        "git log --oneline --decorate -20\n  Latest twenty commits with references",
        "git log --graph --oneline --all\n  Visualize local branch and merge history",
        "git log --follow -- <path>\n  File history across renames",
        "git show --stat <commit>\n  Review a commit summary",
        "git show <commit>:<path>\n  Read a file at a revision",
        "git branch -vv\n  Local branches and tracking relationships",
        "git branch --merged\n  Branches merged into HEAD",
        "git branch --show-current\n  Print current branch",
        "git switch -c <name>\n  Create and switch to a new branch",
        "git switch -\n  Return to previous branch",
        "git add -p\n  Review and stage changes in hunks",
        "git commit --dry-run\n  Preview the next commit without writing it",
        "git tag --list\n  List local tags",
        "git describe --tags --always\n  Identify the current version by nearby tag",
        "git stash list\n  List shelved changes",
        "git stash show --stat\n  Summary of the latest stash",
        "git ls-files\n  List tracked paths",
        "git check-ignore -v -- <path>\n  Find the ignore rule for a path",
        "git worktree list\n  List linked working directories",
        "git rev-parse --show-toplevel\n  Find the working tree root",
    ];
    reference(&r.text, rows.into_iter().map(|row| format!("{row}\n")))
}

fn semver(r: &Request) -> Done {
    let requirement = VersionReq::parse(r.arg(0)).map_err(|e| format!("Requirement: {e}"))?;
    let mut out = String::new();
    for (i, line) in r.text.lines().enumerate() {
        let v = Version::parse(line.trim())
            .map_err(|e| format!("Line {}: {e}. Use major.minor.patch.", i + 1))?;
        let state = if requirement.matches(&v) {
            "Matches"
        } else {
            "Outside"
        };
        append(&mut out, &format!("{state}  {v}\n"))?;
    }
    plain(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_pairs_preserve_repeats_and_unicode() {
        let (tool, mut r) = sample("query");
        let q = "x=a+b&x=%2B&y=%E9%9B%AA";
        r.text = q.into();
        r.text = tool.run(&r).unwrap().text;
        r.options[0] = "JSON to query".into();
        assert_eq!(tool.run(&r).unwrap().text, q);
    }

    #[test]
    fn markdown_limits_deep_documents_and_expanded_references() {
        let (tool, mut r) = sample("markdown");
        r.text = format!("{}Hello", "> ".repeat(80));
        assert!(tool.run(&r).err().is_some_and(|e| e.contains("nested")));
        r.text = format!(
            "{}\n\n[doc]: https://example.org/{}",
            "[link][doc] ".repeat(100),
            "a".repeat(30_000)
        );
        // The parser may also cap expanded links before the renderer receives them.
        match tool.run(&r) {
            Ok(out) => assert!(out.size() < 2 * 1024 * 1024),
            Err(e) => assert!(e.contains("Expanded links")),
        }
    }

    #[test]
    fn markdown_and_meta_emit_inert_content() {
        let (tool, mut r) = sample("markdown");
        r.text = "<b>Title</b>\n\n![remote](https://example.org/file.png) [bad](javascript:noop) **safe**".into();
        let html = tool.run(&r).unwrap().text;
        assert!(html.contains("<strong>safe</strong>"));
        assert!(!html.contains("<b>") && !html.contains("<img") && !html.contains("javascript:"));
        let (tool, mut r) = sample("meta");
        r.text = "A</title><b>\n\" extra=\"abc".into();
        let tags = tool.run(&r).unwrap().text;
        assert!(!tags.contains("<b>") && !tags.contains("\" extra=\""));
    }
}
