//! Komendy Tauri udostępniane frontendowi. Każda jest jawnie zarejestrowana w lib.rs;
//! frontend nie ma dostępu do powłoki ani systemu plików.

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::net::{self, AppState};
use crate::compose::{self, OutAttachment, Outgoing};
use crate::blocklist;
use crate::store::{CacheStatus, Store};
use crate::notify;
use crate::spam_io::{self, SpamState};
use crate::{contacts, dismissed, filetype, imap_io, mailtext, remote, safety, scan, signature};

#[derive(Debug, Serialize, PartialEq)]
pub struct AppInfo {
    pub name: &'static str,
    pub version: &'static str,
    pub platform: &'static str,
    pub appimage: bool,
}

pub fn build_info(appimage: bool) -> AppInfo {
    AppInfo {
        name: "RustMail",
        version: env!("CARGO_PKG_VERSION"),
        platform: std::env::consts::OS,
        appimage,
    }
}

#[tauri::command]
pub fn app_info() -> AppInfo {
    // Zmienna APPIMAGE jest ustawiana przez runtime AppImage.
    build_info(std::env::var_os("APPIMAGE").is_some())
}

fn config_file(app: &AppHandle, name: &str) -> Result<std::path::PathBuf, String> {
    Ok(app.path().app_config_dir().map_err(|e| e.to_string())?.join(name))
}

fn dismissed_path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    config_file(app, "dismissed.txt")
}

fn cache_dir(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("cache"))
}

#[tauri::command]
pub fn cache_status(app: AppHandle, store: State<'_, Store>) -> Result<CacheStatus, String> {
    let path = cache_dir(&app)?.join("rustmail.enc.db");
    Ok(store.status(path.to_string_lossy().to_string()))
}

/// Włącza lub wyłącza tryb offline. Zawsze zaczyna od pustej bazy; wyłączenie usuwa zapisaną treść.
#[tauri::command]
pub fn set_offline_enabled(app: AppHandle, store: State<'_, Store>, enabled: bool) -> Result<CacheStatus, String> {
    if !store.available() {
        return Err("Nie udało się otworzyć lokalnej bazy danych.".to_string());
    }
    store.set_enabled(enabled)?;
    cache_status(app, store)
}

#[tauri::command]
pub fn clear_cache(app: AppHandle, store: State<'_, Store>) -> Result<CacheStatus, String> {
    store.clear()?;
    cache_status(app, store)
}

#[derive(Serialize)]
pub struct SenderLists {
    pub blocked: Vec<String>,
    pub allowed: Vec<String>,
}

#[tauri::command]
pub fn get_sender_lists(app: AppHandle) -> Result<SenderLists, String> {
    let (_, r) = spam_io::filters_data(&app)?;
    Ok(SenderLists { blocked: r.blocked, allowed: r.allowed })
}

fn list_file(app: &AppHandle, kind: &str) -> Result<std::path::PathBuf, String> {
    match kind {
        "blocked" => config_file(app, "blocked.txt"),
        "allowed" => config_file(app, "allowed.txt"),
        _ => Err("Nieznany rodzaj listy.".to_string()),
    }
}

/// Dodaje adres lub domenę do listy. Wpis nie może być jednocześnie zablokowany i zaufany.
#[tauri::command]
pub fn add_sender_rule(app: AppHandle, kind: String, entry: String) -> Result<String, String> {
    let path = list_file(&app, &kind)?;
    let other = list_file(&app, if kind == "blocked" { "allowed" } else { "blocked" })?;
    let added = blocklist::add(&path, &entry)?;
    blocklist::remove(&other, &added)?;
    Ok(added)
}

#[tauri::command]
pub fn remove_sender_rule(app: AppHandle, kind: String, entry: String) -> Result<(), String> {
    blocklist::remove(&list_file(&app, &kind)?, &entry)
}

/// Użytkownik uznaje wątek za bezpieczny (fałszywy alarm) albo cofa tę decyzję.
#[tauri::command]
pub fn set_thread_safe(app: AppHandle, id: String, safe: bool) -> Result<(), String> {
    let path = dismissed_path(&app)?;
    if safe { dismissed::add(&path, &id) } else { dismissed::remove(&path, &id) }
}

// ---------- Etap 3: redagowanie, wysyłanie, wersje robocze, akcje ----------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentDto {
    pub name: String,
    pub mime: String,
    pub data_base64: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutgoingDto {
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub html: String,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
    pub draft_id: Option<String>,
    pub attachments: Vec<AttachmentDto>,
    /// OpenPGP: podpisz wiadomość własnym kluczem.
    #[serde(default)]
    pub pgp_sign: bool,
    /// OpenPGP: zaszyfruj do kluczy wszystkich odbiorców (i własnego).
    #[serde(default)]
    pub pgp_encrypt: bool,
    /// OpenPGP: dołącz własny klucz publiczny.
    #[serde(default)]
    pub pgp_attach_key: bool,
    /// Hasło klucza (tylko na czas podpisu; nigdzie nie jest zapisywane). Brak = hasło zapamiętane przez gpg-agent.
    #[serde(default)]
    pub pgp_passphrase: Option<String>,
    /// Wiadomość wysłana automatycznie (autoodpowiedź): dostaje nagłówki Auto-Submitted, żeby inne
    /// autoodpowiedzi na nią nie odpowiadały (bez pętli).
    #[serde(default)]
    pub auto_submitted: bool,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Składa wiadomość z danych z interfejsu. Przy wysyłaniu wymaga co najmniej jednego odbiorcy.
pub(crate) fn prepare(dto: &OutgoingDto, from: &str, require_to: bool) -> Result<Vec<u8>, String> {
    let to = compose::parse_recipients(&dto.to)?;
    let cc = compose::parse_recipients(&dto.cc)?;
    let bcc = compose::parse_recipients(&dto.bcc)?;
    if require_to && to.is_empty() && cc.is_empty() && bcc.is_empty() {
        return Err("Podaj co najmniej jednego odbiorcę.".to_string());
    }
    let mut attachments = Vec::new();
    for a in &dto.attachments {
        let data = STANDARD
            .decode(a.data_base64.trim())
            .map_err(|_| format!("Nie można odczytać załącznika „{}”.", compose::clean_header_value(&a.name)))?;
        attachments.push(OutAttachment { name: a.name.clone(), mime: a.mime.clone(), data });
    }
    // Wersje robocze nigdy nie są szyfrowane na serwerze: zaszyfrowana wiadomość nie może więc trafić tam jawnie.
    if !require_to && dto.pgp_encrypt {
        return Err("Wiadomości szyfrowanej nie zapisuję jako wersji roboczej na serwerze (leżałaby tam bez szyfrowania). Kopia zostaje tylko w zaszyfrowanej bazie lokalnej.".to_string());
    }
    let pgp_on = require_to && (dto.pgp_sign || dto.pgp_encrypt || dto.pgp_attach_key);
    let gpg = if pgp_on { Some(crate::pgp::gpg()?) } else { None };
    if let (Some(g), true) = (&gpg, dto.pgp_attach_key) {
        attachments.push(crate::pgp_send::own_key_attachment(g, from)?);
    }
    let nonce: String = net::random_urlsafe(12).chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let text = mailtext::strip_html(&dto.html);
    let out = Outgoing {
        from: from.to_string(),
        to,
        cc,
        bcc,
        subject: dto.subject.clone(),
        text,
        html: dto.html.clone(),
        in_reply_to: dto.in_reply_to.clone(),
        references: dto.references.clone(),
        attachments,
    };
    let nonce = format!("{nonce}00000000");
    match gpg {
        Some(g) => crate::pgp_send::protect(
            &g,
            &out,
            &nonce,
            &crate::pgp_send::Options { sign: dto.pgp_sign, encrypt: dto.pgp_encrypt, passphrase: dto.pgp_passphrase.as_deref().filter(|p| !p.is_empty()) },
        ),
        None => {
            let raw = compose::build_message(&out, &nonce)?;
            if dto.auto_submitted {
                let mut v = b"Auto-Submitted: auto-replied\r\nX-Auto-Response-Suppress: All\r\n".to_vec();
                v.extend_from_slice(&raw);
                Ok(v)
            } else {
                Ok(raw)
            }
        }
    }
}

// ---------- Etap 4: zdalna zawartość, linki, załączniki (tylko na żądanie użytkownika) ----------

#[tauri::command]
pub async fn fetch_image(url: String) -> Result<String, String> {
    remote::fetch_image(&url).await
}

#[tauri::command]
pub fn open_url(url: String) -> Result<(), String> {
    remote::open_external(&url)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedFile {
    /// Ścieżka zapisanego pliku; `None`, gdy skaner wykrył zagrożenie i plik NIE został zapisany.
    pub path: Option<String>,
    pub risky: bool,
    /// "clean" | "infected" | "unavailable" | "failed"
    pub scan: &'static str,
    pub scan_detail: String,
    /// Ostrzeżenie, gdy zawartość pliku nie zgadza się z jego nazwą.
    pub type_warning: Option<String>,
}

/// Klucz wyciszenia: rozmowa po temacie (`m:konto:temat`).
pub fn mute_key(account: &str, subject: &str) -> Option<String> {
    let subj = crate::mailinfo::normalize_subject(subject);
    (subj.chars().count() >= 3).then(|| format!("m:{}:{subj}", account.trim().to_lowercase()))
}

fn now_millis() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Wycisza rozmowę lub cofa wyciszenie. Dla IMAP `item` to temat (rozmowy łączone po temacie).
#[tauri::command]
pub fn mute_thread(store: State<'_, Store>, account: String, item: String, on: bool) -> Result<(), String> {
    let key = mute_key(&account, &item).ok_or("Tej rozmowy nie można wyciszyć (zbyt krótki temat).")?;
    store.mute_set(&key, on, now_millis())
}

/// Które z podanych rozmów są wyciszone (zwraca te same wartości `items`, które są wyciszone).
#[tauri::command]
pub fn mute_status(store: State<'_, Store>, account: String, items: Vec<String>) -> Result<Vec<String>, String> {
    let pairs: Vec<(String, String)> =
        items.into_iter().take(crate::prio::MAX_KEYS).filter_map(|i| mute_key(&account, &i).map(|k| (k, i))).collect();
    let keys: Vec<String> = pairs.iter().map(|(k, _)| k.clone()).collect();
    let muted = store.muted_of(&keys)?;
    Ok(pairs.into_iter().filter(|(k, _)| muted.contains(k)).map(|(_, i)| i).collect())
}

/// Wynik skanu dla innych modułów (np. podglądu PDF).
pub(crate) async fn scan_status(app: &AppHandle, bytes: &[u8]) -> Result<scan::ScanStatus, String> {
    scan_bytes(app, bytes).await
}

/// Skanuje bajty ClamAV przez krótko żyjący plik tymczasowy (usuwany zaraz po skanie).
async fn scan_bytes(app: &AppHandle, bytes: &[u8]) -> Result<scan::ScanStatus, String> {
    let cache = app.path().app_cache_dir().map_err(|e| e.to_string())?;
    crate::privfs::ensure_private_dir(&cache).map_err(|e| format!("Nie można utworzyć katalogu tymczasowego: {e}"))?;
    let nonce: String = net::random_urlsafe(12).chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let tmp = cache.join(format!("scan-{nonce}.bin"));
    scan::write_private(&tmp, bytes).map_err(|e| format!("Nie można utworzyć pliku do skanowania: {e}"))?;
    let tmp2 = tmp.clone();
    let status = tokio::task::spawn_blocking(move || scan::scan_file(&tmp2)).await.map_err(|e| e.to_string());
    let _ = std::fs::remove_file(&tmp);
    status
}

/// Podgląd obrazu: tylko PNG/JPEG/GIF (typ z zawartości), do 8 MB, po skanie ClamAV.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub data_url: String,
}

const PREVIEW_MAX: usize = 8 * 1024 * 1024;

pub(crate) async fn preview_bytes(app: &AppHandle, bytes: &[u8]) -> Result<Preview, String> {
    if bytes.len() > PREVIEW_MAX {
        return Err("Obraz jest za duży na podgląd (powyżej 8 MB) – pobierz go.".to_string());
    }
    let mime = match filetype::sniff(bytes) {
        filetype::Kind::Png => "image/png",
        filetype::Kind::Jpeg => "image/jpeg",
        filetype::Kind::Gif => "image/gif",
        _ => return Err("Podgląd jest dostępny tylko dla obrazów PNG, JPEG i GIF.".to_string()),
    };
    match scan_bytes(app, bytes).await? {
        scan::ScanStatus::Infected(sig) => return Err(format!("Skaner wykrył zagrożenie ({sig}) – podgląd zablokowany.")),
        _ => {}
    }
    Ok(Preview { data_url: format!("data:{mime};base64,{}", STANDARD.encode(bytes)) })
}

/// Treść zaproszenia z kalendarza (.ics) jako tekst – do odczytania w interfejsie (nic nie jest uruchamiane
/// ani zapisywane). Sprawdzamy rozmiar i to, czy to naprawdę plik kalendarza.
pub(crate) fn ics_text(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() > 512 * 1024 {
        return Err("Plik kalendarza jest za duży.".to_string());
    }
    let t = String::from_utf8_lossy(bytes);
    let s = t.trim_start_matches('\u{feff}').trim_start();
    if !s.get(..15).map_or(false, |h| h.eq_ignore_ascii_case("BEGIN:VCALENDAR")) {
        return Err("To nie jest plik kalendarza (.ics).".to_string());
    }
    Ok(s.to_string())
}

/// Eksport kalendarza: zapisuje gotowy tekst .ics do katalogu pobranych plików i zwraca ścieżkę.
#[tauri::command]
pub fn cal_export(text: String) -> Result<String, String> {
    ics_text(text.as_bytes())?;
    let name = format!("RustMail-kalendarz-{}.ics", now_ms() / 1000);
    let path = remote::save_download(&name, text.as_bytes())?;
    Ok(path.to_string_lossy().into_owned())
}

/// Wynik zastosowania reguł do wiadomości, które już są w skrzynce.
#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ApplyReport {
    /// Ile wiadomości sprawdzono.
    pub checked: usize,
    /// Ile z nich pasuje do jakiejś reguły (i wymaga zmiany).
    pub affected: usize,
    /// Ile zmian faktycznie wykonano (0 przy podglądzie).
    pub done: usize,
    /// Ile zmian się nie udało.
    pub failed: usize,
}

/// Wspólna część pobierania: typ po zawartości, skan ClamAV, zapis w Pobranych.
pub(crate) async fn save_scanned(app: &AppHandle, name: &str, bytes: &[u8]) -> Result<SavedFile, String> {
    let (name, bytes) = (name.to_string(), bytes.to_vec());
    let risky = safety::risky_extension(&name);
    let type_warning = filetype::mismatch(&name, &bytes);

    let status = scan_bytes(app, &bytes).await?;

    let (scan_label, detail) = match &status {
        scan::ScanStatus::Clean => ("clean", String::new()),
        scan::ScanStatus::Infected(sig) => ("infected", sig.clone()),
        scan::ScanStatus::Unavailable => ("unavailable", String::new()),
        scan::ScanStatus::Failed(why) => ("failed", why.clone()),
    };
    if matches!(status, scan::ScanStatus::Infected(_)) {
        return Ok(SavedFile { path: None, risky, scan: scan_label, scan_detail: detail, type_warning });
    }
    let path = remote::save_download(&name, &bytes)?;
    Ok(SavedFile {
        path: Some(path.to_string_lossy().into_owned()),
        risky,
        scan: scan_label,
        scan_detail: detail,
        type_warning,
    })
}

fn signature_path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(app.path().app_config_dir().map_err(|e| e.to_string())?.join("signature.txt"))
}

#[tauri::command]
pub fn get_signature(app: AppHandle) -> Result<String, String> {
    Ok(signature::read_from(&signature_path(&app)?))
}

fn signatures_path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(app.path().app_config_dir().map_err(|e| e.to_string())?.join("signatures.json"))
}

/// Podpisy własne poszczególnych kont (konta bez wpisu używają podpisu domyślnego).
#[tauri::command]
pub fn get_signatures(app: AppHandle) -> Result<std::collections::BTreeMap<String, String>, String> {
    Ok(signature::read_map(&signatures_path(&app)?))
}

#[tauri::command]
pub fn set_signature_for(app: AppHandle, account: String, text: Option<String>) -> Result<(), String> {
    signature::write_entry(&signatures_path(&app)?, &account, text.as_deref())
}

#[tauri::command]
pub fn set_signature(app: AppHandle, text: String) -> Result<(), String> {
    signature::write_to(&signature_path(&app)?, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ics_text_checks_header() {
        assert!(ics_text(b"\xef\xbb\xbfBEGIN:VCALENDAR\r\nEND:VCALENDAR").is_ok());
        assert!(ics_text(b"  begin:vcalendar\nEND:VCALENDAR").is_ok());
        assert!(ics_text(b"<html>").is_err());
        assert!(ics_text(b"").is_err());
    }

    #[test]
    fn reports_name_and_version() {
        let info = build_info(false);
        assert_eq!(info.name, "RustMail");
        assert_eq!(info.version, env!("CARGO_PKG_VERSION"));
        assert!(!info.appimage);
    }

    #[test]
    fn appimage_flag_is_passed_through() {
        assert!(build_info(true).appimage);
    }

    fn dto() -> OutgoingDto {
        OutgoingDto {
            to: "anna@example.com".into(),
            cc: String::new(),
            bcc: String::new(),
            subject: "Temat".into(),
            html: "<p>Witaj</p>".into(),
            in_reply_to: None,
            references: None,
            draft_id: None,
            attachments: vec![],
            pgp_sign: false,
            pgp_encrypt: false,
            pgp_attach_key: false,
            pgp_passphrase: None,
            auto_submitted: false,
        }
    }

    #[test]
    fn send_requires_a_recipient_but_draft_does_not() {
        let empty = OutgoingDto { to: String::new(), ..dto() };
        assert!(prepare(&empty, "ja@example.com", true).is_err());
        assert!(prepare(&empty, "ja@example.com", false).is_ok());
        assert!(prepare(&dto(), "ja@example.com", true).is_ok());
    }

    #[test]
    fn encrypted_message_is_never_saved_as_a_plain_server_draft() {
        let enc = OutgoingDto { pgp_encrypt: true, ..dto() };
        assert!(prepare(&enc, "ja@example.com", false).is_err());
        // Sam podpis nie dotyczy wersji roboczej – zapisuje się zwykła wersja (bez wywołania GnuPG).
        let signed = OutgoingDto { pgp_sign: true, ..dto() };
        let raw = String::from_utf8(prepare(&signed, "ja@example.com", false).unwrap()).unwrap();
        assert!(!raw.contains("multipart/signed"));
    }

    #[test]
    fn bad_recipient_or_attachment_is_rejected() {
        let bad = OutgoingDto { to: "to-nie-adres".into(), ..dto() };
        assert!(prepare(&bad, "ja@example.com", true).is_err());
        let att = OutgoingDto {
            attachments: vec![AttachmentDto { name: "a.txt".into(), mime: "text/plain".into(), data_base64: "!!!".into() }],
            ..dto()
        };
        assert!(prepare(&att, "ja@example.com", true).is_err());
    }

}

// ---------- Powiadomienia i praca w tle ----------

/// Własne powiadomienie z interfejsu (np. powrót odłożonej wiadomości).
#[tauri::command]
pub async fn show_notification(title: String, body: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || notify::send(&title, &body)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn test_notification() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| notify::send("RustMail", "Powiadomienia działają.")).await.map_err(|e| e.to_string())?
}

/// Stan powiadomień w systemie (telefon). Na komputerze zawsze „dozwolone”.
#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct NotifyStatus {
    pub allowed: bool,
    pub channel: bool,
    /// Android nie usypia aplikacji (wyłączone oszczędzanie baterii).
    pub battery: bool,
    /// Producent z osobną listą aplikacji, które mogą działać w tle: `xiaomi`, `huawei` albo pusty.
    pub maker: String,
    /// Ostatnie sprawdzenie w tle (ms, 0 = jeszcze nie było) i jego błąd.
    pub last_at: i64,
    pub last_error: String,
}

/// Telefon: tryb pracy w tle (`instant` | `periodic` | `hourly` | `off`) i co pokazywać w powiadomieniach.
#[tauri::command]
pub async fn bg_configure(app: AppHandle, mode: String, notify: bool, content: bool) -> Result<(), String> {
    if !["instant", "periodic", "hourly", "off"].contains(&mode.as_str()) {
        return Err("Nieznany tryb pracy w tle.".to_string());
    }
    #[cfg(target_os = "android")]
    {
        let s = |p: std::path::PathBuf| p.to_string_lossy().into_owned();
        let data = s(app.path().app_data_dir().map_err(|e| e.to_string())?);
        let conf = s(app.path().app_config_dir().map_err(|e| e.to_string())?);
        let on = notify && mode != "off";
        let dir = tauri::async_runtime::spawn_blocking(move || crate::android::bg_configure(&mode, notify, content, &data, &conf))
            .await
            .map_err(|e| e.to_string())??;
        let dir = std::path::PathBuf::from(dir);
        if !content {
            let _ = crate::widget::hide(&dir);
        }
        crate::bgcheck::set_app_dir(dir, on, content);
        crate::widget::redraw().await;
    }
    #[cfg(not(target_os = "android"))]
    let _ = (app, notify, content);
    Ok(())
}

/// Telefon: przypomnienia z kalendarza jako alarmy systemowe – działają także przy zamkniętej aplikacji.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Reminder {
    pub at: i64,
    pub title: String,
    pub text: String,
}

#[tauri::command]
pub async fn reminders_set(items: Vec<Reminder>) -> Result<(), String> {
    #[cfg(target_os = "android")]
    return tauri::async_runtime::spawn_blocking(move || crate::android::reminders_set(&items)).await.map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "android"))]
    {
        let _ = items;
        Ok(())
    }
}

/// Telefon: ekran wyłączenia oszczędzania baterii (`battery`) albo autostartu (`autostart`).
#[tauri::command]
pub async fn bg_open(what: String) -> Result<(), String> {
    #[cfg(target_os = "android")]
    return tauri::async_runtime::spawn_blocking(move || crate::android::bg_open(&what)).await.map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "android"))]
    {
        let _ = what;
        Ok(())
    }
}

#[tauri::command]
pub async fn notify_status() -> Result<NotifyStatus, String> {
    #[cfg(target_os = "android")]
    return tauri::async_runtime::spawn_blocking(crate::android::notify_status).await.map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "android"))]
    Ok(NotifyStatus { allowed: true, channel: true, battery: true, ..Default::default() })
}

/// Telefon: prośba o zgodę na powiadomienia (albo ekran ustawień, gdy Android już nie pyta).
#[tauri::command]
pub async fn notify_ask() -> Result<(), String> {
    #[cfg(target_os = "android")]
    return tauri::async_runtime::spawn_blocking(crate::android::notify_ask).await.map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "android"))]
    Ok(())
}

/// Telefon: ustawienia kategorii „Nowa poczta” (dźwięk, wibracje, ekran blokady).
#[tauri::command]
pub async fn notify_settings() -> Result<(), String> {
    #[cfg(target_os = "android")]
    return tauri::async_runtime::spawn_blocking(crate::android::notify_settings).await.map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "android"))]
    Ok(())
}

// ---------- Kolejka wysyłania ----------

/// Podsumowanie odbiorców do listy kolejki (adresy z pól Do/DW/UDW, najwyżej 3 + liczba pozostałych).
pub(crate) fn recipients_summary(dto: &OutgoingDto) -> String {
    let all: Vec<String> = [&dto.to, &dto.cc, &dto.bcc]
        .iter()
        .flat_map(|f| f.split([',', ';']).map(|s| s.trim().to_string()).collect::<Vec<_>>())
        .filter(|s| !s.is_empty())
        .collect();
    let mut shown: Vec<String> = all.iter().take(3).map(|s| compose::clean_header_value(s)).collect();
    if all.len() > 3 {
        shown.push(format!("i {} więcej", all.len() - 3));
    }
    shown.join(", ")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FlushResult {
    pub sent: usize,
    pub failed: usize,
}


// ---------- Filtr spamu ----------

#[tauri::command]
pub async fn spam_get_config(app: AppHandle) -> Result<spam_io::Config, String> {
    Ok(spam_io::load_config(&app))
}

#[tauri::command]
pub async fn spam_set_config(app: AppHandle, config: spam_io::Config) -> Result<spam_io::Config, String> {
    spam_io::save_config(&app, config)
}

#[tauri::command]
pub async fn spam_status(app: AppHandle, spam: State<'_, SpamState>) -> Result<spam_io::Status, String> {
    Ok(spam_io::status(&app, &spam))
}

/// Ustawia flagę ważności wiadomości (0 = brak, 1 = bardzo ważne, 2 = ważne, 3 = mniej ważne).
#[tauri::command]
pub fn prio_set(store: State<'_, Store>, key: String, level: u8) -> Result<(), String> {
    store.prio_set(&key, level)
}

#[tauri::command]
pub fn prio_get(store: State<'_, Store>, keys: Vec<String>) -> Result<std::collections::HashMap<String, u8>, String> {
    Ok(store.prio_get(&keys)?.into_iter().collect())
}

/// Kopia robocza pisanej wiadomości trafia do zaszyfrowanej bazy. Limit rozmiaru chroni bazę.
#[tauri::command]
pub fn compose_backup_set(store: State<'_, Store>, json: String) -> Result<(), String> {
    if json.len() > 5_000_000 {
        return Err("Kopia robocza jest zbyt duża.".to_string());
    }
    store.backup_set(&json)
}

#[tauri::command]
pub fn compose_backup_get(store: State<'_, Store>) -> Option<String> {
    store.backup_get()
}

#[tauri::command]
pub fn compose_backup_clear(store: State<'_, Store>) -> Result<(), String> {
    store.backup_clear()
}

/// Usuwa dziennik filtra spamu i wytrenowany model (dane lokalne, bez szyfrowania).
#[tauri::command]
pub fn spam_wipe_data(app: AppHandle, spam: State<'_, SpamState>) -> Result<(), String> {
    spam_io::wipe_data(&app, &spam)
}

#[tauri::command]
pub async fn spam_log(app: AppHandle) -> Result<Vec<spam_io::LogEntry>, String> {
    Ok(spam_io::read_log(&app))
}

#[tauri::command]
pub async fn spam_train(
    app: AppHandle,
    spam: State<'_, SpamState>,
    items: Vec<spam_io::TrainItem>,
    is_spam: bool,
) -> Result<usize, String> {
    Ok(spam_io::train_items(&app, &spam, &items, is_spam))
}

#[tauri::command]
pub async fn spam_refresh_lists(app: AppHandle, state: State<'_, AppState>, spam: State<'_, SpamState>) -> Result<usize, String> {
    let cfg = spam_io::load_config(&app);
    let set = spam_io::ensure_list(&app, &spam, &state.http, &cfg.provider, true).await?;
    Ok(set.len())
}

#[derive(serde::Serialize)]
pub struct ContactOut {
    pub email: String,
    pub name: String,
}

fn contact_out(v: Vec<(String, String)>) -> Vec<ContactOut> {
    v.into_iter().map(|(email, name)| ContactOut { email, name }).collect()
}

/// Podpowiedzi adresów z książki adresów dla wpisywanego tekstu.
#[tauri::command]
pub fn contacts_suggest(store: State<'_, Store>, query: String) -> Result<Vec<ContactOut>, String> {
    Ok(contact_out(store.contacts_suggest(&query, 8)?))
}

/// Zapamiętuje adresy z pola (np. „Jan <jan@x.pl>, ala@y.pl”). Niepoprawne wpisy są pomijane.
#[tauri::command]
pub fn contacts_remember(store: State<'_, Store>, list: String) -> Result<usize, String> {
    let addrs = crate::contacts::parse_list(&list);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    store.contacts_remember(&addrs, now)?;
    Ok(addrs.len())
}

#[tauri::command]
pub fn contacts_list(store: State<'_, Store>) -> Result<Vec<ContactOut>, String> {
    Ok(contact_out(store.contacts_list()?))
}

#[tauri::command]
pub fn contacts_delete(store: State<'_, Store>, email: String) -> Result<(), String> {
    store.contacts_delete(&email)
}

#[tauri::command]
pub fn contacts_clear(store: State<'_, Store>) -> Result<(), String> {
    store.contacts_clear()
}

/// Uzupełnia książkę adresów z ostatnich wiadomości skrzynki odbiorczej i wysłanych wszystkich kont.
/// Adresy z wysłanych liczą się trzykrotnie (pisałeś do tej osoby), z odebranych jednokrotnie. Nic nie zmienia na serwerach.
#[tauri::command]
pub async fn contacts_harvest(store: State<'_, Store>) -> Result<usize, String> {
    use std::collections::HashMap;
    let mine: Vec<String> = imap_io::imap_accounts()?.into_iter().map(|a| a.email.to_lowercase()).collect();
    // (adres → (nazwa, liczba użyć))
    let mut found: HashMap<String, (String, i64)> = HashMap::new();
    let mut add = |sent: bool, h: &(String, String, String)| {
        let w = if sent { 3 } else { 1 };
        // w wysłanych liczą się odbiorcy (Do, DW); w odebranych nadawca, a odbiorcy wiadomości do kilku osób tylko raz
        let fields: [&str; 3] = if sent { [&h.1, &h.2, ""] } else { [&h.0, &h.1, &h.2] };
        for f in fields {
            for a in contacts::parse_list(f) {
                if mine.contains(&a.email) || contacts::is_automatic(&a.email) {
                    continue;
                }
                let e = found.entry(a.email).or_insert((String::new(), 0));
                if e.0.is_empty() {
                    e.0 = a.name;
                }
                e.1 += w;
            }
        }
    };
    for acc in imap_io::imap_accounts()? {
        if let Ok(v) = imap_io::harvest_account(&acc.email, 200).await {
            for (role, h) in &v {
                add(role == "sent", h);
            }
        }
    }
    let items: Vec<(contacts::Addr, i64)> = found.into_iter().map(|(email, (name, n))| (contacts::Addr { email, name }, n)).collect();
    store.contacts_learn(&items)
}

/// Lista pokazywana od razu po uruchomieniu. Leży w zaszyfrowanej bazie i znika przy wylogowaniu konta.
fn start_key(key: &str) -> Result<(), String> {
    if key.starts_with("i:") && key.len() <= 200 {
        Ok(())
    } else {
        Err("Niepoprawny klucz.".to_string())
    }
}

#[tauri::command]
pub fn start_cache_get(store: State<'_, Store>, key: String) -> Result<Option<String>, String> {
    start_key(&key)?;
    Ok(store.start_get(&key))
}

#[tauri::command]
pub fn start_cache_put(store: State<'_, Store>, key: String, json: String) -> Result<(), String> {
    start_key(&key)?;
    if json.len() > 300_000 {
        return Err("Lista jest za duża.".to_string());
    }
    store.start_put(&key, &json)
}
