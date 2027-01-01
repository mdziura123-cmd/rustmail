//! Wspólne operacje na tekście wiadomości: HTML na tekst, rozdzielanie adresów, ocena ryzyka dla interfejsu.
//! Treść wiadomości jest traktowana jako niezaufana.

use serde::{Deserialize, Serialize};

use crate::phishing::Assessment;

/// Ocena ryzyka phishingu przekazywana do interfejsu (powody po polsku).
#[derive(Serialize, Deserialize, Clone)]
pub struct Risk {
    pub level: String,
    pub score: u32,
    pub reasons: Vec<String>,
}

impl From<Assessment> for Risk {
    fn from(a: Assessment) -> Self {
        Risk { level: a.level.as_str().to_string(), score: a.score, reasons: a.reasons }
    }
}

pub fn split_address(from: &str) -> (String, String) {
    let from = from.trim();
    if let (Some(l), Some(r)) = (from.rfind('<'), from.rfind('>')) {
        if l < r {
            let email = from[l + 1..r].trim().to_string();
            let name = from[..l].trim().trim_matches('"').trim().to_string();
            return (name, email);
        }
    }
    (String::new(), from.to_string())
}

// ---------- Dekodowanie tekstu ----------

fn decode_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn remove_block(s: &str, tag: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = String::new();
    let mut pos = 0;
    while let Some(rel) = lower[pos..].find(&open) {
        let start = pos + rel;
        out.push_str(&s[pos..start]);
        match lower[start..].find(&close) {
            Some(end) => pos = start + end + close.len(),
            None => {
                pos = s.len();
                break;
            }
        }
    }
    out.push_str(&s[pos..]);
    out
}

/// Prosty, bezpieczny konwerter HTML na tekst (wynik jest wyświetlany jako zwykły tekst).
pub fn strip_html(html: &str) -> String {
    let cleaned = remove_block(&remove_block(html, "script"), "style");
    let mut out = String::new();
    let mut tag = String::new();
    let mut in_tag = false;
    for ch in cleaned.chars() {
        if in_tag {
            if ch == '>' {
                in_tag = false;
                let closing = tag.starts_with('/');
                let name = tag.trim_start_matches('/').to_ascii_lowercase();
                let first = name.split_whitespace().next().unwrap_or("");
                let block = matches!(first, "p" | "div" | "tr" | "li" | "h1" | "h2" | "h3");
                if (closing && block) || first.starts_with("br") {
                    out.push('\n');
                }
                tag.clear();
            } else {
                tag.push(ch);
            }
        } else if ch == '<' {
            in_tag = true;
        } else {
            out.push(ch);
        }
    }
    decode_entities(out.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_addresses() {
        assert_eq!(
            split_address("\"Anna K\" <anna@example.com>"),
            ("Anna K".to_string(), "anna@example.com".to_string())
        );
        assert_eq!(split_address("bob@example.com"), (String::new(), "bob@example.com".to_string()));
    }

    #[test]
    fn strips_html_and_scripts() {
        let html = "<p>Hej&nbsp;<b>świecie</b></p><script>alert(1)</script><style>p{}</style>";
        let text = strip_html(html);
        assert_eq!(text, "Hej świecie");
        assert!(!text.contains("alert"));
    }
}
