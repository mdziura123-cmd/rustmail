//! Android: pliki i tekst przekazane do RustMail z innej aplikacji („Udostępnij”) oraz linki `mailto:`.
//! `RustMailPlugin.kt` kopiuje pliki do prywatnego katalogu podręcznego (tylko z adresów `content://` innych aplikacji),
//! a tutaj trafiają do okna pisania i są od razu usuwane. Nic nie jest wysyłane bez użytkownika.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

const MAX_TOTAL: u64 = 20 * 1024 * 1024;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Raw {
    pub pending: bool,
    pub text: String,
    pub subject: String,
    pub to: String,
    pub mailto: String,
    pub error: String,
    pub files: Vec<RawFile>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct RawFile {
    pub path: String,
    pub name: String,
    pub mime: String,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Shared {
    pub text: String,
    pub subject: String,
    pub to: String,
    pub mailto: String,
    pub error: String,
    pub files: Vec<SharedFile>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedFile {
    pub name: String,
    pub mime: String,
    pub data_base64: String,
    pub size: u64,
}

/// Nazwa podana przez inną aplikację: bez ścieżek, znaków sterujących i znaków odwracających kierunek tekstu.
fn clean_name(name: &str, no: usize) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let ok: String = last
        .chars()
        .filter(|c| !c.is_control() && !matches!(*c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .collect();
    let ok = ok.trim().trim_start_matches('.');
    // Przy skracaniu zostaje końcówka z rozszerzeniem.
    let n = ok.chars().count();
    let ok: String = if n > 120 { ok.chars().skip(n - 120).collect() } else { ok.to_string() };
    if ok.is_empty() { format!("plik-{}", no + 1) } else { ok }
}

fn clean_mime(m: &str) -> String {
    let token = |t: &str| !t.is_empty() && t.len() <= 80 && t.chars().all(|c| c.is_ascii_alphanumeric() || "!#$&-^_.+".contains(c));
    match m.split_once('/') {
        Some((a, b)) if token(a) && token(b) => m.to_ascii_lowercase(),
        _ => "application/octet-stream".to_string(),
    }
}

fn unpack(raw: Raw) -> Shared {
    let mut out = Shared { text: raw.text, subject: raw.subject, to: raw.to, mailto: raw.mailto, error: raw.error, files: vec![] };
    let mut total = 0;
    for (i, f) in raw.files.into_iter().enumerate() {
        let data = std::fs::read(&f.path);
        let _ = std::fs::remove_file(&f.path);
        let name = clean_name(&f.name, i);
        let Ok(data) = data else {
            out.error = format!("Nie udało się odczytać pliku „{name}”.");
            continue;
        };
        total += data.len() as u64;
        if total > MAX_TOTAL {
            out.error = "Załączniki mogą mieć łącznie najwyżej 20 MB.".to_string();
            break;
        }
        out.files.push(SharedFile { name, mime: clean_mime(&f.mime), size: data.len() as u64, data_base64: STANDARD.encode(data) });
    }
    out
}

/// Czy jakaś aplikacja przekazała coś, co czeka na otwarcie.
#[tauri::command]
pub async fn share_pending() -> Result<bool, String> {
    #[cfg(target_os = "android")]
    return tauri::async_runtime::spawn_blocking(crate::android::share_pending).await.map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "android"))]
    Ok(false)
}

/// Odbiera przekazane pliki i tekst (jeden raz).
#[tauri::command]
pub async fn share_take() -> Result<Option<Shared>, String> {
    #[cfg(target_os = "android")]
    return tauri::async_runtime::spawn_blocking(|| crate::android::share_take().map(|r| r.pending.then(|| unpack(r)))).await.map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "android"))]
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_types_from_other_apps_are_cleaned() {
        assert_eq!(clean_name("../../etc/zdjęcie 1.jpg", 0), "zdjęcie 1.jpg");
        assert_eq!(clean_name("umowa\u{202e}fdp.exe", 0), "umowafdp.exe");
        assert_eq!(clean_name("..", 2), "plik-3");
        assert_eq!(clean_name("a\r\nb.txt", 0), "ab.txt");
        assert!(clean_name(&format!("{}.pdf", "x".repeat(300)), 0).ends_with(".pdf"));
        assert_eq!(clean_mime("image/JPEG"), "image/jpeg");
        for bad in ["", "image", "image/*;x", "text/plain\r\nBcc: a@b.pl", "a/b/c"] {
            assert_eq!(clean_mime(bad), "application/octet-stream", "{bad}");
        }
    }

    #[test]
    fn files_are_taken_once_and_removed() {
        let p = std::env::temp_dir().join(format!("rm-share-{}", std::process::id()));
        std::fs::write(&p, b"dane").unwrap();
        let f = |p: &std::path::Path| RawFile { path: p.to_string_lossy().into(), name: "a.txt".into(), mime: "text/plain".into() };
        let s = unpack(Raw { pending: true, files: vec![f(&p), f(std::path::Path::new("/nie/ma"))], ..Default::default() });
        assert!(!p.exists() && s.files.len() == 1 && s.error.contains("a.txt"));
        assert_eq!((s.files[0].data_base64.as_str(), s.files[0].size), ("ZGFuZQ==", 4));
    }
}
