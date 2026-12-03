use crate::error::Result;
use quick_xml::events::Event;
use quick_xml::reader::Reader;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NfoData {
    pub title: Option<String>,
    pub original_title: Option<String>,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub director: Option<String>,
    pub studio: Option<String>,
    pub actors: Vec<String>,
    pub tags: Vec<String>,
}

fn extract_xml_encoding_hint(bytes: &[u8]) -> Option<String> {
    let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let mut header = &stripped[..stripped.len().min(256)];
    while let Some(&first) = header.first() {
        if first.is_ascii_whitespace() {
            header = &header[1..];
        } else {
            break;
        }
    }
    if header.len() < 7 || !header[..5].eq_ignore_ascii_case(b"<?xml") {
        return None;
    }
    if !header[5].is_ascii_whitespace() {
        return None;
    }
    let close_idx = header.windows(2).position(|w| w == b"?>")?;
    let decl = &header[5..close_idx];

    let mut i = 0;
    while i + 8 <= decl.len() {
        let prev_is_ws = i == 0 || decl[i - 1].is_ascii_whitespace();
        if prev_is_ws && decl[i..i + 8].eq_ignore_ascii_case(b"encoding") {
            let mut rest = &decl[i + 8..];
            while let Some(&b) = rest.first() {
                if b.is_ascii_whitespace() {
                    rest = &rest[1..];
                } else {
                    break;
                }
            }
            if let Some(mut after_eq) = rest.strip_prefix(b"=") {
                while let Some(&b) = after_eq.first() {
                    if b.is_ascii_whitespace() {
                        after_eq = &after_eq[1..];
                    } else {
                        break;
                    }
                }
                if let Some(&quote @ (b'"' | b'\'')) = after_eq.first() {
                    let val_slice = &after_eq[1..];
                    if let Some(end_q) = val_slice.iter().position(|&b| b == quote) {
                        let val = std::str::from_utf8(&val_slice[..end_q]).ok()?.trim();
                        if !val.is_empty() {
                            return Some(val.to_string());
                        }
                    }
                }
            }
        }
        i += 1;
    }
    None
}

pub fn parse_nfo<P: AsRef<Path>>(path: P) -> Result<Option<NfoData>> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(_) => return Ok(None),
    };
    let hint = extract_xml_encoding_hint(&bytes);
    let content = kadr_core::subtitles::decode_subtitle_bytes(&bytes, hint.as_deref());

    let mut reader = Reader::from_str(&content);
    reader.config_mut().trim_text(true);

    let mut nfo = NfoData::default();
    let mut current_tag = String::new();
    let mut in_actor = false;

    let parse_year = |s: &str| -> Option<i32> {
        if let Ok(y) = s.parse::<i32>() {
            return Some(y);
        }
        let chars: Vec<char> = s.chars().collect();
        for window in chars.windows(4) {
            if window.iter().all(|c| c.is_ascii_digit()) {
                let digit_str: String = window.iter().collect();
                if let Ok(y) = digit_str.parse::<i32>() {
                    return Some(y);
                }
            }
        }
        None
    };

    loop {
        let text_content = match reader.read_event()? {
            Event::Start(e) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_lowercase();
                if name == "actor" {
                    in_actor = true;
                }
                current_tag = name;
                None
            }
            Event::End(e) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_lowercase();
                if name == "actor" {
                    in_actor = false;
                }
                current_tag.clear();
                None
            }
            Event::Text(e) => {
                let text = e.unescape()?.trim().to_string();
                if text.is_empty() {
                    None
                } else {
                    Some(text)
                }
            }
            Event::CData(e) => {
                let text = String::from_utf8_lossy(&e).trim().to_string();
                if text.is_empty() {
                    None
                } else {
                    Some(text)
                }
            }
            Event::Eof => break,
            _ => None,
        };

        if let Some(text) = text_content {
            match (current_tag.as_str(), in_actor) {
                ("title", false) => nfo.title = Some(text),
                ("originaltitle", false) | ("original_title", false) => {
                    nfo.original_title = Some(text);
                }
                ("year", false) => {
                    nfo.year = parse_year(&text).or(nfo.year);
                }
                ("premiered", false) | ("releasedate", false) => {
                    if nfo.year.is_none() {
                        nfo.year = parse_year(&text);
                    }
                }
                ("plot", false) | ("overview", false) => nfo.overview = Some(text),
                ("director", false) => nfo.director = Some(text),
                ("studio", false) => nfo.studio = Some(text),
                ("name", true) => nfo.actors.push(text),
                ("genre", false) | ("tag", false) => nfo.tags.push(text),
                _ => {}
            }
        }
    }

    Ok(Some(nfo))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn test_cdata_and_case_insensitive_tags() {
        let xml = r#"<MOVIE>
            <TITLE><![CDATA[The Matrix & Reloaded]]></TITLE>
            <ORIGINAL_TITLE><![CDATA[The Matrix]]></ORIGINAL_TITLE>
            <PREMIERED>1999-03-31</PREMIERED>
            <PLOT><![CDATA[A computer hacker learns from mysterious rebels about the true nature of his reality.]]></PLOT>
            <DIRECTOR>Lana Wachowski</DIRECTOR>
            <STUDIO>Warner Bros.</STUDIO>
            <ACTOR>
                <NAME>Keanu Reeves</NAME>
                <ROLE>Neo</ROLE>
            </ACTOR>
            <GENRE>Action</GENRE>
            <TAG>Sci-Fi</TAG>
        </MOVIE>"#;

        let mut file = NamedTempFile::new().unwrap();
        file.write_all(xml.as_bytes()).unwrap();

        let nfo = parse_nfo(file.path()).unwrap().expect("should parse");
        assert_eq!(nfo.title.as_deref(), Some("The Matrix & Reloaded"));
        assert_eq!(nfo.original_title.as_deref(), Some("The Matrix"));
        assert_eq!(nfo.year, Some(1999));
        assert_eq!(
            nfo.overview.as_deref(),
            Some("A computer hacker learns from mysterious rebels about the true nature of his reality.")
        );
        assert_eq!(nfo.director.as_deref(), Some("Lana Wachowski"));
        assert_eq!(nfo.studio.as_deref(), Some("Warner Bros."));
        assert_eq!(nfo.actors, vec!["Keanu Reeves"]);
        assert_eq!(nfo.tags, vec!["Action", "Sci-Fi"]);
    }

    #[test]
    fn test_malformed_xml_returns_error() {
        let malformed = "<movie><title>Unclosed</movie>";
        let mut file = NamedTempFile::new().unwrap();
        file.write_all(malformed.as_bytes()).unwrap();

        let res = parse_nfo(file.path());
        assert!(res.is_err());
    }

    #[test]
    fn test_legacy_cp1252_and_cp1256_nfo_decoding() {
        // 1. Windows-1252 / Latin-1: 0xE9 == 'é'
        let mut latin_bytes = Vec::new();
        latin_bytes
            .extend_from_slice(b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><movie><title>Am");
        latin_bytes.push(0xE9);
        latin_bytes.extend_from_slice(b"lie</title></movie>");

        let mut latin_file = NamedTempFile::new().unwrap();
        latin_file.write_all(&latin_bytes).unwrap();
        let latin_nfo = parse_nfo(latin_file.path())
            .unwrap()
            .expect("should parse cp1252");
        assert_eq!(latin_nfo.title.as_deref(), Some("Amélie"));

        // 2. Windows-1256 Arabic: "باب الحديد" -> ب(C8) ا(C7) ب(C8) ' ' ا(C7) ل(E1) ح(CD) د(CF) ي(ED) د(CF)
        let mut ar_bytes = Vec::new();
        ar_bytes
            .extend_from_slice(b"<?xml version=\"1.0\" encoding=\"windows-1256\"?><movie><title>");
        ar_bytes.extend_from_slice(&[0xC8, 0xC7, 0xC8, b' ', 0xC7, 0xE1, 0xCD, 0xCF, 0xED, 0xCF]);
        ar_bytes.extend_from_slice(b"</title></movie>");

        let mut ar_file = NamedTempFile::new().unwrap();
        ar_file.write_all(&ar_bytes).unwrap();
        let ar_nfo = parse_nfo(ar_file.path())
            .unwrap()
            .expect("should parse cp1256");
        assert_eq!(ar_nfo.title.as_deref(), Some("باب الحديد"));

        // 3. UTF-16LE BOM .nfo
        let utf16_xml = "<movie><title>UTF-16 Film</title><year>2024</year></movie>";
        let mut utf16_bytes = vec![0xFF, 0xFE];
        for unit in utf16_xml.encode_utf16() {
            utf16_bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let mut utf16_file = NamedTempFile::new().unwrap();
        utf16_file.write_all(&utf16_bytes).unwrap();
        let utf16_nfo = parse_nfo(utf16_file.path())
            .unwrap()
            .expect("should parse utf16le");
        assert_eq!(utf16_nfo.title.as_deref(), Some("UTF-16 Film"));
        assert_eq!(utf16_nfo.year, Some(2024));
    }
}
