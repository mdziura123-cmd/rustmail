//! Podgląd PDF: pierwsze strony załącznika jako obrazki PNG, zrobione systemowym `pdftoppm` (pakiet poppler-utils).
//! Plik jest najpierw sprawdzany (nagłówek %PDF, rozmiar, skaner antywirusowy jeśli jest), a renderowanie
//! odbywa się w prywatnym katalogu tymczasowym, z limitem czasu i bez zmiennych środowiska AppImage.
//! PDF nie jest „otwierany” ani nic z niego nie jest uruchamiane – powstają tylko obrazki stron.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Serialize;
use tauri::{AppHandle, Manager};

pub const MAX_PDF: usize = 25 * 1024 * 1024;
pub const MAX_PAGES: u32 = 10;
const TIMEOUT: Duration = Duration::from_secs(40);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfPreview {
    /// Strony jako adresy data:image/png.
    pub pages: Vec<String>,
    /// Czy dokument ma więcej stron, niż pokazano.
    pub more: bool,
}

/// Czy bajty wyglądają na PDF (nagłówek może być poprzedzony kilkoma bajtami śmieci – jak w czytnikach PDF).
pub fn looks_like_pdf(b: &[u8]) -> bool {
    b.len() > 8 && b[..b.len().min(1024)].windows(5).any(|w| w == b"%PDF-")
}

fn render(dir: &Path, input: &Path) -> Result<Vec<Vec<u8>>, String> {
    let mut cmd = Command::new("pdftoppm");
    cmd.args([
        "-png",
        "-r",
        "110",
        "-f",
        "1",
        "-l",
        &(MAX_PAGES + 1).to_string(),
        "-scale-to",
        "1500",
    ])
    .arg(input)
    .arg(dir.join("p"))
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    for k in [
        "LD_LIBRARY_PATH",
        "LD_PRELOAD",
        "APPDIR",
        "GDK_PIXBUF_MODULE_FILE",
        "GIO_EXTRA_MODULES",
        "GSETTINGS_SCHEMA_DIR",
        "PYTHONPATH",
        "PERLLIB",
    ] {
        cmd.env_remove(k);
    }
    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "Podgląd PDF wymaga programu pdftoppm (pakiet poppler-utils). W Bazzite: rpm-ostree install poppler-utils, potem restart. Możesz też pobrać plik i otworzyć go w przeglądarce PDF.".to_string()
        } else {
            format!("Nie można uruchomić pdftoppm: {e}")
        }
    })?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() > TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Renderowanie PDF trwało za długo – pobierz plik i otwórz go w przeglądarce PDF.".to_string());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(80)),
            Err(e) => return Err(e.to_string()),
        }
    }
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().map_or(false, |x| x == "png"))
        .collect();
    files.sort();
    let pages: Vec<Vec<u8>> = files.iter().filter_map(|p| std::fs::read(p).ok()).collect();
    if pages.is_empty() {
        return Err("Nie udało się odczytać stron tego PDF (plik może być uszkodzony albo zabezpieczony hasłem).".to_string());
    }
    Ok(pages)
}

/// Strony PDF jako obrazki (po sprawdzeniu pliku skanerem, jeśli jest zainstalowany).
pub async fn preview(app: &AppHandle, bytes: &[u8]) -> Result<PdfPreview, String> {
    if bytes.len() > MAX_PDF {
        return Err("PDF jest za duży na podgląd (powyżej 25 MB) – pobierz go.".to_string());
    }
    if !looks_like_pdf(bytes) {
        return Err("To nie jest plik PDF.".to_string());
    }
    if let crate::scan::ScanStatus::Infected(sig) = crate::commands::scan_status(app, bytes).await?
    {
        return Err(format!(
            "Skaner wykrył zagrożenie ({sig}) – podgląd zablokowany."
        ));
    }
    let cache = app.path().app_cache_dir().map_err(|e| e.to_string())?;
    let nonce: String = crate::auth::random_urlsafe(12)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    let dir = cache.join(format!("pdf-{nonce}"));
    crate::privfs::ensure_private_dir(&dir)
        .map_err(|e| format!("Nie można utworzyć katalogu tymczasowego: {e}"))?;
    let input = dir.join("in.pdf");
    crate::scan::write_private(&input, bytes).map_err(|e| e.to_string())?;
    let d2 = dir.clone();
    let res = tauri::async_runtime::spawn_blocking(move || render(&d2, &d2.join("in.pdf")))
        .await
        .map_err(|e| e.to_string());
    let _ = std::fs::remove_dir_all(&dir);
    let pages = res??;
    let more = pages.len() as u32 > MAX_PAGES;
    Ok(PdfPreview {
        pages: pages
            .into_iter()
            .take(MAX_PAGES as usize)
            .map(|p| format!("data:image/png;base64,{}", STANDARD.encode(p)))
            .collect(),
        more,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_header_detection() {
        assert!(looks_like_pdf(b"%PDF-1.7\n%..."));
        assert!(looks_like_pdf(b"\r\n  %PDF-1.4 abc"));
        assert!(!looks_like_pdf(b"<html>%PD"));
        assert!(!looks_like_pdf(b"MZ\x90\x00 not a pdf at all"));
    }
}
