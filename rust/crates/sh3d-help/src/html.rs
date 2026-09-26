use std::borrow::Cow;

use encoding_rs::Encoding;

use crate::HelpError;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ParsedHtml {
    pub title: String,
    pub text: String,
    pub keywords: String,
    pub hrefs: Vec<String>,
    pub assets: Vec<ParsedAsset>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParsedAssetKind {
    Stylesheet,
    Image,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedAsset {
    pub kind: ParsedAssetKind,
    pub href: String,
}

pub(crate) fn decode_and_parse(bytes: &[u8]) -> Result<(String, String, ParsedHtml), HelpError> {
    let charset = declared_charset(bytes).unwrap_or_else(|| "iso-8859-1".to_owned());
    let html = decode(bytes, &charset)?;
    let parsed = parse(&html);
    Ok((html, charset, parsed))
}

fn declared_charset(bytes: &[u8]) -> Option<String> {
    let ascii = bytes
        .iter()
        .take(16_384)
        .map(|byte| (*byte as char).to_ascii_lowercase())
        .collect::<String>();
    let index = ascii.find("charset")?;
    let tail = ascii[index + "charset".len()..].trim_start();
    let tail = tail.strip_prefix('=')?.trim_start();
    let tail = tail.trim_start_matches(['\'', '"']);
    let length = tail
        .find(|character: char| {
            character.is_ascii_whitespace() || matches!(character, '\'' | '"' | '>' | ';')
        })
        .unwrap_or(tail.len());
    let label = tail[..length].trim().replace('_', "-");
    (!label.is_empty()).then_some(label)
}

fn decode(bytes: &[u8], charset: &str) -> Result<String, HelpError> {
    let label = charset.to_ascii_lowercase();
    if label == "iso-8859-1" || label == "latin1" {
        return Ok(bytes.iter().map(|byte| char::from(*byte)).collect());
    }
    if label == "iso-8859-15" || label == "latin9" {
        return Ok(bytes.iter().map(|byte| latin9(*byte)).collect());
    }
    let encoding = Encoding::for_label(label.as_bytes())
        .ok_or_else(|| HelpError::UnsupportedEncoding(charset.to_owned()))?;
    let (decoded, _) = encoding.decode_without_bom_handling(bytes);
    Ok(decoded.into_owned())
}

fn latin9(byte: u8) -> char {
    match byte {
        0xa4 => '\u{20ac}',
        0xa6 => '\u{0160}',
        0xa8 => '\u{0161}',
        0xb4 => '\u{017d}',
        0xb8 => '\u{017e}',
        0xbc => '\u{0152}',
        0xbd => '\u{0153}',
        0xbe => '\u{0178}',
        _ => char::from(byte),
    }
}

pub(crate) fn parse(html: &str) -> ParsedHtml {
    let mut parsed = ParsedHtml::default();
    let mut cursor = 0_usize;
    let mut in_title = false;
    let mut ignored_depth = 0_usize;
    while cursor < html.len() {
        let Some(relative) = html[cursor..].find('<') else {
            append_text(&html[cursor..], in_title, ignored_depth, &mut parsed);
            break;
        };
        let start = cursor + relative;
        append_text(&html[cursor..start], in_title, ignored_depth, &mut parsed);
        if html[start..].starts_with("<!--") {
            cursor = html[start + 4..]
                .find("-->")
                .map_or(html.len(), |end| start + 4 + end + 3);
            continue;
        }
        let Some(end) = tag_end(html, start + 1) else {
            break;
        };
        let raw = html[start + 1..end].trim();
        let closing = raw.starts_with('/');
        let raw = raw.trim_start_matches('/').trim_start();
        let name_end = raw
            .find(|character: char| character.is_ascii_whitespace() || character == '/')
            .unwrap_or(raw.len());
        let name = raw[..name_end].to_ascii_lowercase();
        if closing {
            if name == "title" {
                in_title = false;
            } else if matches!(name.as_str(), "script" | "style") {
                ignored_depth = ignored_depth.saturating_sub(1);
            }
        } else {
            let attributes = attributes(&raw[name_end..]);
            match name.as_str() {
                "title" => in_title = true,
                "script" | "style" => ignored_depth += 1,
                "a" => {
                    if let Some(href) = attribute(&attributes, "href") {
                        parsed.hrefs.push(decode_entities(href).into_owned());
                    }
                }
                "img" => {
                    if let Some(src) = attribute(&attributes, "src") {
                        parsed.assets.push(ParsedAsset {
                            kind: ParsedAssetKind::Image,
                            href: decode_entities(src).into_owned(),
                        });
                    }
                }
                "link" => {
                    if attribute(&attributes, "rel")
                        .is_some_and(|rel| rel.eq_ignore_ascii_case("stylesheet"))
                        && let Some(href) = attribute(&attributes, "href")
                    {
                        parsed.assets.push(ParsedAsset {
                            kind: ParsedAssetKind::Stylesheet,
                            href: decode_entities(href).into_owned(),
                        });
                    }
                }
                "meta" => {
                    if attribute(&attributes, "name")
                        .is_some_and(|name| name.eq_ignore_ascii_case("keywords"))
                        && let Some(content) = attribute(&attributes, "content")
                    {
                        let content = decode_entities(content);
                        parsed.keywords.push_str(&content);
                        parsed.keywords.push(' ');
                    }
                }
                _ => {}
            }
        }
        cursor = end + 1;
    }
    parsed.title = parsed.title.trim().to_owned();
    parsed
}

fn tag_end(html: &str, start: usize) -> Option<usize> {
    let mut quote = None;
    for (offset, character) in html[start..].char_indices() {
        if let Some(expected) = quote {
            if character == expected {
                quote = None;
            }
        } else if matches!(character, '\'' | '"') {
            quote = Some(character);
        } else if character == '>' {
            return Some(start + offset);
        }
    }
    None
}

fn attributes(input: &str) -> Vec<(String, String)> {
    let mut output = Vec::new();
    let bytes = input.as_bytes();
    let mut cursor = 0_usize;
    while cursor < bytes.len() {
        while cursor < bytes.len() && (bytes[cursor].is_ascii_whitespace() || bytes[cursor] == b'/')
        {
            cursor += 1;
        }
        let name_start = cursor;
        while cursor < bytes.len()
            && !bytes[cursor].is_ascii_whitespace()
            && !matches!(bytes[cursor], b'=' | b'/')
        {
            cursor += 1;
        }
        if cursor == name_start {
            cursor += 1;
            continue;
        }
        let name = input[name_start..cursor].to_ascii_lowercase();
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let mut value = String::new();
        if cursor < bytes.len() && bytes[cursor] == b'=' {
            cursor += 1;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor < bytes.len() && matches!(bytes[cursor], b'\'' | b'"') {
                let quote = bytes[cursor];
                cursor += 1;
                let value_start = cursor;
                while cursor < bytes.len() && bytes[cursor] != quote {
                    cursor += 1;
                }
                value = input[value_start..cursor].to_owned();
                cursor += usize::from(cursor < bytes.len());
            } else {
                let value_start = cursor;
                while cursor < bytes.len()
                    && !bytes[cursor].is_ascii_whitespace()
                    && bytes[cursor] != b'/'
                {
                    cursor += 1;
                }
                value = input[value_start..cursor].to_owned();
            }
        }
        output.push((name, value));
    }
    output
}

fn attribute<'a>(attributes: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find_map(|(candidate, value)| (candidate == name).then_some(value.as_str()))
}

fn append_text(text: &str, in_title: bool, ignored_depth: usize, parsed: &mut ParsedHtml) {
    if ignored_depth > 0 || text.is_empty() {
        return;
    }
    let decoded = decode_entities(text);
    parsed.text.push_str(&decoded);
    parsed.text.push(' ');
    if in_title {
        parsed.title.push_str(&decoded);
    }
}

fn decode_entities(input: &str) -> Cow<'_, str> {
    if !input.contains('&') {
        return Cow::Borrowed(input);
    }
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0_usize;
    while let Some(relative) = input[cursor..].find('&') {
        let start = cursor + relative;
        output.push_str(&input[cursor..start]);
        let Some(relative_end) = input[start..].find(';') else {
            output.push_str(&input[start..]);
            return Cow::Owned(output);
        };
        let end = start + relative_end;
        let entity = &input[start + 1..end];
        if let Some(character) = entity_character(entity) {
            output.push(character);
        } else {
            output.push_str(&input[start..=end]);
        }
        cursor = end + 1;
    }
    output.push_str(&input[cursor..]);
    Cow::Owned(output)
}

fn entity_character(entity: &str) -> Option<char> {
    if let Some(number) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        return u32::from_str_radix(number, 16)
            .ok()
            .and_then(char::from_u32);
    }
    if let Some(number) = entity.strip_prefix('#') {
        return number.parse::<u32>().ok().and_then(char::from_u32);
    }
    Some(match entity {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "nbsp" => ' ',
        "aacute" => 'á',
        "acirc" => 'â',
        "acute" => '´',
        "agrave" => 'à',
        "aring" => 'å',
        "atilde" => 'ã',
        "auml" => 'ä',
        "beta" => 'β',
        "ccedil" => 'ç',
        "deg" => '°',
        "eacute" | "ecute" => 'é',
        "ecirc" => 'ê',
        "egrave" => 'è',
        "euml" => 'ë',
        "hellip" => '…',
        "iacute" => 'í',
        "icirc" => 'î',
        "iuml" => 'ï',
        "lambda" => 'λ',
        "ntilde" => 'ñ',
        "oacute" => 'ó',
        "ocirc" => 'ô',
        "omicron" => 'ο',
        "ordm" => 'º',
        "otilde" => 'õ',
        "Ouml" => 'Ö',
        "Pi" => 'Π',
        "rho" => 'ρ',
        "sup2" => '²',
        "szlig" => 'ß',
        "times" => '×',
        "uacute" => 'ú',
        "ugrave" => 'ù',
        "uuml" => 'ü',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charset_entities_title_keywords_and_links_are_extracted() {
        let bytes = b"<meta charset=iso-8859-1><title>Aide &eacute;t&eacute;</title>\
            <meta name='keywords' content='maison, meuble'><a HREF='ui.html'>Voir</a>";
        let (_, charset, parsed) = decode_and_parse(bytes).unwrap();
        assert_eq!(charset, "iso-8859-1");
        assert_eq!(parsed.title, "Aide été");
        assert_eq!(parsed.keywords.trim(), "maison, meuble");
        assert_eq!(parsed.hrefs, ["ui.html"]);
    }
}
