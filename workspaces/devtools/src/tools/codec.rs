use super::*;
use base64::{Engine, engine::general_purpose as b64};
use data_encoding::{BASE32, BASE32_NOPAD, HEXLOWER};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use sha2::{Digest, Sha256, Sha512};
use std::fmt::Write;

const PHRASE: &str = "Hello, café!";
const DIRECTION: Field = Choice("Mode", &["Encode", "Decode"]);
const B64_OPTIONS: &[Field] = &[
    DIRECTION,
    Choice("Alphabet", &["Standard", "URL safe"]),
    Flag("Padding", true),
];
const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

pub const TOOLS: &[Tool] = &[
    Tool::new("base64", "Base64 text", "Convert UTF-8 text. Decode ignores ASCII whitespace; match the alphabet and padding.", "encode decode b64 url safe", PHRASE, base64_text)
        .options(B64_OPTIONS),
    Tool::new("base64-file", "Base64 files", "Encode raw bytes or decode Base64 to a binary export. Open or drop one file up to 16 MiB.", "attachment binary b64 encode decode", PHRASE, base64_file)
        .input(Input::TextOrFile).options(B64_OPTIONS),
    Tool::new("utf16", "UTF-16 files", "Save UTF-8 text as UTF-16, or open a UTF-16 file to decode it. A file’s byte order mark overrides the selected endianness.", "windows unicode bom le be encoding transcoder", "Café, 雪, 🌱", utf16)
        .input(Input::TextOrFile).options(&[Choice("Direction", &["Text to UTF-16", "UTF-16 to text"]), Choice("Byte order", &["Little-endian", "Big-endian"]), Flag("Write BOM", true)]),
    Tool::new("data-url", "Data URL", "Wrap a file in a Base64 data: URL or unpack one. Decoded files are never opened.", "uri file image embed inline", "A small note.", data_url)
        .input(Input::TextOrFile).options(&[DIRECTION, Value("Media type", "auto")]),
    Tool::new("checksums", "File checksums", "Fingerprint raw bytes or exact UTF-8 text, including line endings. Optional comparison uses a hex digest.", "sha-256 sha-512 crc32 integrity hash file", "abc", checksums)
        .input(Input::TextOrFile).options(&[Choice("Algorithm", &["All", "SHA-256", "SHA-512", "CRC32"]), Value("Compare", "")]),
    Tool::new("hex-view", "Hex inspector", "View byte offsets, hexadecimal and ASCII side by side. Start is a decimal byte offset; zero is first.", "dump file bytes binary inspect", "Record 17\nStatus: Ready", hex_view)
        .input(Input::TextOrFile).options(&[Value("Start", "0"), Value("Bytes", "512"), Choice("Row width", &["16", "8", "32"])]),
    Tool::new("base32", "Base32 text", "Convert UTF-8 with the RFC 4648 alphabet A–Z and 2–7.", "encode decode", PHRASE, base32)
        .options(&[DIRECTION, Flag("Padding", true)]),
    Tool::new("hex", "Hex bytes", "Convert UTF-8 text and hexadecimal byte pairs. Decoding accepts spaces and line breaks.", "hexadecimal base16 encode decode", PHRASE, hex)
        .options(&[DIRECTION, Flag("Spaces", true)]),
    Tool::new("binary", "Binary text", "Read or write UTF-8 as eight-bit groups, most significant bit first.", "bits octets binary encode decode", "Hi!", binary)
        .options(&[DIRECTION, Flag("Spaces", true)]),
    Tool::new("code-points", "Unicode code points", "Convert text and space-separated scalar values. Hex input accepts U+ prefixes.", "character ord decimal unicode decode", "Åπ☀", code_points)
        .options(&[DIRECTION, Choice("Notation", &["Hex", "Decimal"])]),
    Tool::new("string", "JSON string escape", "Quote a string including control characters, or read one complete JSON string literal.", "backslash escape unescape quotes newline", "A \"note\"\nsecond line", string)
        .options(&[Choice("Mode", &["Quote", "Unquote"])]),
    Tool::new("url-codec", "URL encoding", "Encode one component, not an entire URL. Form mode maps spaces to + and literal + to %2B.", "percent query uri escape decode", "café + milk / tea?", url_encode)
        .options(&[DIRECTION, Choice("Style", &["Component", "Form"])]),
    Tool::new("entities", "HTML entities", "Escape text for HTML or decode named and numeric character references. No rendering.", "ampersand quote unescape xml", "<span title=\"A & B\">'hi'</span>", entities)
        .options(&[DIRECTION, Flag("Escape quotes", true)]),
    Tool::new("ascii", "ASCII reference", "Search decimal, hex, binary, characters and control names. Blank lists all 128 codes.", "lookup table control code octet", "LF", ascii)
        .input(Input::Optional),
];

fn base64_engine(r: &Request) -> &'static b64::GeneralPurpose {
    match (r.arg(1), r.on(2)) {
        ("URL safe", true) => &b64::URL_SAFE,
        ("URL safe", false) => &b64::URL_SAFE_NO_PAD,
        (_, true) => &b64::STANDARD,
        (_, false) => &b64::STANDARD_NO_PAD,
    }
}

fn compact(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect()
}

fn decode_b64(bytes: &[u8], engine: &b64::GeneralPurpose) -> Result<Vec<u8>, String> {
    engine
        .decode(compact(bytes))
        .map_err(|e| format!("Base64: {e}. Check the alphabet and padding."))
}

fn decoded(bytes: Vec<u8>) -> Done {
    let text = String::from_utf8(bytes).map_err(|e| {
        format!(
            "Not UTF-8 at byte {}. For binary data, try Base64 files.",
            e.utf8_error().valid_up_to()
        )
    })?;
    plain(text)
}

fn base64_text(r: &Request) -> Done {
    let engine = base64_engine(r);
    if r.arg(0) == "Encode" {
        plain(engine.encode(r.bytes()))
    } else {
        decoded(decode_b64(r.bytes(), engine)?)
    }
}

fn binary_output(bytes: Vec<u8>, media: &str) -> Done {
    let shown = bytes.len().min(512);
    let mut out = Output::new(
        format!(
            "{} bytes  ·  {media}\nSave to export the original bytes.\n\nHex preview · first {shown} bytes\n{}",
            bytes.len(),
            dump(&bytes[..shown], 0, 16)
        ),
        "bin",
    );
    out.binary = Some(bytes.into());
    Ok(out)
}

fn base64_file(r: &Request) -> Done {
    if r.file.is_none() && r.text.is_empty() {
        return Err("Open or drop a file, or enter text first.".into());
    }
    if r.arg(0) == "Encode" {
        plain(base64_engine(r).encode(r.bytes()))
    } else {
        binary_output(decode_b64(r.bytes(), base64_engine(r))?, "binary")
    }
}

fn utf16(r: &Request) -> Done {
    let little = r.arg(1) == "Little-endian";
    if r.arg(0) == "Text to UTF-16" {
        if r.file.is_none() && r.text.is_empty() {
            return Err("Enter text or open a UTF-8 file first.".into());
        }
        let text = std::str::from_utf8(r.bytes())
            .map_err(|_| "Not UTF-8. Check the conversion direction.")?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let units = text.encode_utf16();
        let size = (units.clone().count() + usize::from(r.on(2))) * 2;
        limit(
            size,
            FILE_LIMIT,
            "UTF-16 export exceeds 16 MiB. Use a smaller source file.",
        )?;
        let mut data = Vec::with_capacity(size);
        for unit in r.on(2).then_some(0xfeff).into_iter().chain(units) {
            if data.len().is_multiple_of(65536) {
                r.check()?;
            }
            data.extend(if little {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            });
        }
        let mut result = binary_output(data, if little { "UTF-16 LE" } else { "UTF-16 BE" })?;
        result.extension = "txt";
        Ok(result)
    } else {
        let file = r
            .file
            .as_ref()
            .ok_or("Open or drop a UTF-16 file to decode its bytes.")?;
        let (bytes, le) = match file.data.as_ref() {
            [0xff, 0xfe, tail @ ..] => (tail, true),
            [0xfe, 0xff, tail @ ..] => (tail, false),
            data => (data, little),
        };
        let (pairs, rest) = bytes.as_chunks::<2>();
        if !rest.is_empty() {
            return Err("UTF-16 needs complete two-byte code units.".into());
        }
        let units = pairs.iter().map(|&pair| {
            if le {
                u16::from_le_bytes(pair)
            } else {
                u16::from_be_bytes(pair)
            }
        });
        let mut text = String::with_capacity(bytes.len());
        for (i, scalar) in char::decode_utf16(units).enumerate() {
            if i.is_multiple_of(65536) {
                r.check()?;
            }
            text.push(scalar.map_err(|_| {
                format!("Invalid UTF-16 near character {}. Check byte order.", i + 1)
            })?);
        }
        plain(text)
    }
}

fn is_mime(s: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty()
            && p.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&c))
    };
    s.len() <= 128
        && s.split_once('/')
            .is_some_and(|(kind, subtype)| part(kind) && part(subtype))
}

fn data_url(r: &Request) -> Done {
    if r.file.is_none() && r.text.is_empty() {
        return Err("Open a file or enter some text first.".into());
    }
    if r.arg(0) == "Encode" {
        let name = r.arg(1).trim();
        let mime = if name.eq_ignore_ascii_case("auto") {
            r.file.as_ref().map_or_else(
                || "text/plain".to_owned(),
                |file| {
                    mime_guess::from_path(&file.name)
                        .first_or_octet_stream()
                        .to_string()
                },
            )
        } else {
            name.to_owned()
        };
        if !is_mime(&mime) {
            return Err("Use auto or a media type such as image/png, without parameters.".into());
        }
        plain(format!(
            "data:{mime};base64,{}",
            b64::STANDARD.encode(r.bytes())
        ))
    } else {
        let s = std::str::from_utf8(r.bytes())
            .map_err(|_| "Expected a UTF-8 data URL.")?
            .trim();
        let (meta, body) = s
            .strip_prefix("data:")
            .and_then(|s| s.split_once(','))
            .ok_or("Expected data:type/subtype;base64,…")?;
        let kind = meta
            .strip_suffix(";base64")
            .ok_or("Only Base64 data URLs are supported.")?
            .split(';')
            .next()
            .unwrap_or("");
        if !kind.is_empty() && !is_mime(kind) {
            return Err("Invalid media type in data URL.".into());
        }
        binary_output(
            decode_b64(body.as_bytes(), &b64::STANDARD)?,
            if kind.is_empty() { "text/plain" } else { kind },
        )
    }
}

fn checksums(r: &Request) -> Done {
    let mut sha256 = Sha256::new();
    let mut sha512 = Sha512::new();
    let mut crc = crc32fast::Hasher::new();
    let use_alg = |alg| r.arg(0) == "All" || r.arg(0) == alg;
    for chunk in r.bytes().chunks(64 * 1024) {
        r.check()?;
        if use_alg("SHA-256") {
            sha256.update(chunk);
        }
        if use_alg("SHA-512") {
            sha512.update(chunk);
        }
        if use_alg("CRC32") {
            crc.update(chunk);
        }
    }
    let digests = [
        ("SHA-256", HEXLOWER.encode(&sha256.finalize())),
        ("SHA-512", HEXLOWER.encode(&sha512.finalize())),
        ("CRC32", format!("{:08x}", crc.finalize())),
    ];
    let expected = r.arg(1).trim();
    let mut rows = Vec::new();
    if !expected.is_empty() {
        if !expected.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("Compare expects a hexadecimal digest with no spaces.".into());
        }
        let (name, digest) = digests.iter().find(|(alg, d)| use_alg(alg) && d.len() == expected.len())
            .ok_or("Digest length does not match this algorithm. CRC32: 8, SHA-256: 64, SHA-512: 128 hex digits.")?;
        let verdict = if digest.eq_ignore_ascii_case(expected) {
            "MATCH"
        } else {
            "DIFFERENT"
        };
        rows.push(format!("{name} comparison: {verdict}"));
    }
    for (alg, digest) in digests {
        if use_alg(alg) {
            rows.push(if r.arg(0) == "All" {
                format!("{alg}\n{digest}")
            } else {
                digest
            });
        }
    }
    plain(rows.join("\n\n"))
}

fn dump(bytes: &[u8], start: usize, width: usize) -> String {
    let mut out = String::new();
    for (row, chunk) in bytes.chunks(width).enumerate() {
        let offset = start + row * width;
        let _ = write!(out, "{offset:08X}  ");
        for byte in chunk {
            let _ = write!(out, "{byte:02X} ");
        }
        out.push_str(&"   ".repeat(width - chunk.len()));
        out.push(' ');
        out.extend(chunk.iter().map(|byte| {
            if (32..=126).contains(byte) {
                *byte as char
            } else {
                '.'
            }
        }));
        out.push('\n');
    }
    out
}

fn hex_view(r: &Request) -> Done {
    if r.bytes().is_empty() {
        return Err("Open a nonempty file or enter some text.".into());
    }
    let start = r.count(0, "Start", 0, r.bytes().len() - 1)?;
    let count = r.count(1, "Bytes", 1, 256 * 1024)?;
    let width = r.count(2, "Row width", 8, 32)?;
    plain(dump(
        &r.bytes()[start..r.bytes().len().min(start + count)],
        start,
        width,
    ))
}

fn base32(r: &Request) -> Done {
    let codec = if r.on(1) { &BASE32 } else { &BASE32_NOPAD };
    if r.arg(0) == "Encode" {
        plain(codec.encode(r.bytes()))
    } else {
        decoded(
            codec
                .decode(&compact(r.bytes()).to_ascii_uppercase())
                .map_err(|e| format!("Base32: {e}"))?,
        )
    }
}

fn hex(r: &Request) -> Done {
    if r.arg(0) == "Encode" {
        if r.on(1) {
            plain(
                r.bytes()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        } else {
            plain(HEXLOWER.encode(r.bytes()))
        }
    } else {
        decoded(
            HEXLOWER
                .decode(&compact(r.bytes()).to_ascii_lowercase())
                .map_err(|e| format!("Hexadecimal: {e}"))?,
        )
    }
}

fn binary(r: &Request) -> Done {
    if r.arg(0) == "Encode" {
        plain(
            r.bytes()
                .iter()
                .map(|b| format!("{b:08b}"))
                .collect::<Vec<_>>()
                .join(if r.on(1) { " " } else { "" }),
        )
    } else {
        let bits = compact(r.bytes());
        if !bits.len().is_multiple_of(8) || !bits.iter().all(|c| matches!(c, b'1' | b'0')) {
            return Err("Use complete groups of eight 0s and 1s.".into());
        }
        decoded(
            bits.as_chunks::<8>()
                .0
                .iter()
                .map(|chunk| {
                    chunk
                        .iter()
                        .fold(0, |byte, digit| byte * 2 + (digit - b'0'))
                })
                .collect(),
        )
    }
}

fn code_points(r: &Request) -> Done {
    let hex = r.arg(1) == "Hex";
    if r.arg(0) == "Encode" {
        plain(
            r.text
                .chars()
                .map(|c| {
                    if hex {
                        format!("U+{:04X}", c as u32)
                    } else {
                        (c as u32).to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(" "),
        )
    } else {
        let mut out = String::new();
        for (i, s) in r.text.split_whitespace().enumerate() {
            let digits = if hex {
                s.strip_prefix("U+")
                    .or_else(|| s.strip_prefix("u+"))
                    .unwrap_or(s)
            } else {
                s
            };
            let value = u32::from_str_radix(digits, if hex { 16 } else { 10 })
                .ok()
                .and_then(char::from_u32)
                .ok_or_else(|| format!("Item {} is not a valid Unicode scalar.", i + 1))?;
            out.push(value);
        }
        plain(out)
    }
}

fn string(r: &Request) -> Done {
    if r.arg(0) == "Quote" {
        plain(serde_json::to_string(&r.text).map_err(|e| e.to_string())?)
    } else {
        plain(serde_json::from_str::<String>(&r.text).map_err(|e| format!("JSON string: {e}"))?)
    }
}

pub(super) fn valid_percent(s: &str) -> Result<(), String> {
    let bytes = s.as_bytes();
    for (offset, _) in s.match_indices('%') {
        if !bytes
            .get(offset + 1..offset + 3)
            .is_some_and(|d| d.iter().all(u8::is_ascii_hexdigit))
        {
            return Err(format!(
                "Invalid % escape at byte {offset}. Expect two hexadecimal digits."
            ));
        }
    }
    Ok(())
}

fn url_encode(r: &Request) -> Done {
    let form = r.arg(1) == "Form";
    if r.arg(0) == "Encode" {
        let result = if form {
            url::form_urlencoded::byte_serialize(r.bytes()).collect::<String>()
        } else {
            utf8_percent_encode(&r.text, COMPONENT).to_string()
        };
        plain(result)
    } else {
        valid_percent(&r.text)?;
        let input = if form {
            r.text.replace('+', " ")
        } else {
            r.text.clone()
        };
        plain(
            percent_decode_str(&input)
                .decode_utf8()
                .map_err(|e| format!("Invalid UTF-8: {e}"))?,
        )
    }
}

fn entities(r: &Request) -> Done {
    if r.arg(0) == "Decode" {
        plain(html_escape::decode_html_entities(&r.text))
    } else if r.on(1) {
        plain(html_escape::encode_safe(&r.text))
    } else {
        plain(html_escape::encode_text(&r.text))
    }
}

fn ascii(r: &Request) -> Done {
    const NAMES: &str = "NUL SOH STX ETX EOT ENQ ACK BEL BS TAB LF VT FF CR SO SI DLE DC1 DC2 DC3 DC4 NAK SYN ETB CAN EM SUB ESC FS GS RS US SPACE";
    reference(
        &r.text,
        (0u8..=127).map(|n| {
            let label = match n {
                0..=32 => NAMES.split_whitespace().nth(n as usize).unwrap().to_owned(),
                127 => "DEL".into(),
                _ => (n as char).to_string(),
            };
            format!("{n:>3}   0x{n:02X}   {n:08b}   {label}")
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_codecs_roundtrip_utf8_and_newlines() {
        for id in [
            "base64",
            "base32",
            "hex",
            "binary",
            "code-points",
            "string",
            "url-codec",
            "entities",
        ] {
            let (tool, mut r) = sample(id);
            let input = "a+b & \r\n雪🥝";
            r.text = input.into();
            r.text = tool.run(&r).unwrap().text;
            r.options[0] = "Decode".into();
            assert_eq!(tool.run(&r).unwrap().text, input, "{id}");
        }
    }

    #[test]
    fn malformed_values_are_not_silently_replaced() {
        for (id, input) in [
            ("base64", "/w=="),
            ("binary", "0000002"),
            ("hex", "f"),
            ("code-points", "U+D800"),
            ("url-codec", "%fe"),
            ("url-codec", "xx%az"),
        ] {
            let (tool, mut r) = sample(id);
            r.text = input.into();
            r.options[0] = "Decode".into();
            assert!(tool.run(&r).is_err(), "{id}");
        }
    }

    #[test]
    fn utf16_bom_controls_decoding_and_malformed_pairs_fail() {
        let (tool, mut r) = sample("utf16");
        r.options[1] = "Big-endian".into();
        let data = tool.run(&r).unwrap().binary.unwrap();
        assert!(data.starts_with(&[0xfe, 0xff]));
        r.file = Some(FileInput {
            name: "sample.txt".into(),
            data,
        });
        r.options[0] = "UTF-16 to text".into();
        r.options[1] = "Little-endian".into();
        assert_eq!(tool.run(&r).unwrap().text, tool.sample);
        r.file.as_mut().unwrap().data = Arc::from([0, 0xd8]);
        assert!(tool.run(&r).is_err());
    }

    #[test]
    fn binary_export_recovers_non_text_files() {
        let bytes = [0, 255, 33, 0, 17];
        for id in ["base64-file", "data-url"] {
            let (tool, mut r) = sample(id);
            r.file = Some(FileInput {
                name: "a.png".into(),
                data: Arc::from(bytes),
            });
            r.text = tool.run(&r).unwrap().text;
            r.file = None;
            r.options[0] = "Decode".into();
            assert_eq!(
                tool.run(&r).unwrap().binary.as_deref(),
                Some(bytes.as_slice())
            );
        }
    }

    #[test]
    fn checksum_comparison_includes_line_endings() {
        let (tool, mut r) = sample("checksums");
        r.options[0] = "CRC32".into();
        r.options[1] = "352441C2".into();
        assert!(tool.run(&r).unwrap().text.contains("MATCH"));
        r.text.push('\n');
        assert!(tool.run(&r).unwrap().text.contains("DIFFERENT"));
    }
}
