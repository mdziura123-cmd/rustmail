//! Most do systemu Android. Kod po stronie Androida (Kotlin) leży w `src-tauri/android/RustMailPlugin.kt`
//! i jest dokładany do projektu Androida przy budowaniu (`scripts/android-prepare.mjs`).
//! Udostępnia tylko to, czego Rust nie zrobi sam na telefonie: otwarcie adresu w przeglądarce,
//! instalację pobranej (i już zweryfikowanej) aktualizacji oraz powiadomienia.

use std::{path::PathBuf, sync::OnceLock};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use tauri::{
    plugin::{Builder, PluginHandle, TauriPlugin},
    Wry,
};

static HANDLE: OnceLock<PluginHandle<Wry>> = OnceLock::new();

pub fn init() -> TauriPlugin<Wry> {
    Builder::<Wry, ()>::new("rustmail-android")
        .setup(|_app, api| {
            let h = api.register_android_plugin("pl.rustmail.app", "RustMailPlugin")?;
            let _ = HANDLE.set(h);
            Ok(())
        })
        .build()
}

fn call<T: DeserializeOwned>(cmd: &str, args: impl Serialize) -> Result<T, String> {
    let h = HANDLE.get().ok_or_else(|| "Moduł systemu Android nie jest gotowy.".to_string())?;
    h.run_mobile_plugin::<T>(cmd, args).map_err(|e| e.to_string())
}

#[derive(Serialize)]
struct UrlArgs<'a> {
    url: &'a str,
}

#[derive(Serialize)]
struct NotifyArgs<'a> {
    title: &'a str,
    body: &'a str,
}

#[derive(Serialize)]
struct BarsArgs<'a> {
    color: &'a str,
    dark: bool,
}

#[derive(Deserialize)]
struct Flag {
    value: bool,
}

#[derive(Deserialize)]
struct PathOut {
    path: String,
}

/// Otwiera adres (https, http, mailto) w domyślnej aplikacji telefonu.
pub fn open_url(url: &str) -> Result<(), String> {
    call::<serde_json::Value>("openUrl", UrlArgs { url }).map(|_| ())
}

/// Czy użytkownik pozwolił RustMail instalować aplikacje (Ustawienia → Instalowanie nieznanych aplikacji).
pub fn can_install() -> Result<bool, String> {
    call::<Flag>("canInstall", serde_json::json!({})).map(|f| f.value)
}

/// Otwiera ekran systemu, na którym można zezwolić RustMail na instalowanie aktualizacji.
pub fn open_install_settings() -> Result<(), String> {
    call::<serde_json::Value>("openInstallSettings", serde_json::json!({})).map(|_| ())
}

/// Ścieżka, pod którą trzeba zapisać pobraną aktualizację (prywatny katalog podręczny aplikacji).
pub fn update_apk_path() -> Result<PathBuf, String> {
    call::<PathOut>("updatePath", serde_json::json!({})).map(|p| PathBuf::from(p.path))
}

/// Otwiera systemowy instalator dla pliku spod `update_apk_path()`. Android sam sprawdza,
/// czy nowa wersja jest podpisana tym samym kluczem co zainstalowana.
pub fn install_apk() -> Result<(), String> {
    call::<serde_json::Value>("installApk", serde_json::json!({})).map(|_| ())
}

/// Pokazuje powiadomienie; dotknięcie otwiera RustMail.
pub fn notify(title: &str, body: &str) -> Result<(), String> {
    call::<serde_json::Value>("notify", NotifyArgs { title, body }).map(|_| ())
}

/// Kolor tła pod paskami systemu i jasne/ciemne ikony na nich.
pub fn set_bars(color: &str, dark: bool) -> Result<(), String> {
    call::<serde_json::Value>("setBars", BarsArgs { color, dark }).map(|_| ())
}

/// Czy połączenie jest bez limitu danych (zwykle Wi‑Fi). W razie wątpliwości: nie.
pub fn unmetered() -> bool {
    call::<Flag>("unmetered", serde_json::json!({})).is_ok_and(|f| f.value)
}

/// Rysuje widżet na ekranie głównym od nowa (z pliku `widget.json`).
pub fn widget_refresh() {
    let _ = call::<serde_json::Value>("widgetRefresh", serde_json::json!({}));
}

pub fn share_pending() -> Result<bool, String> {
    call::<Flag>("sharePending", serde_json::json!({})).map(|f| f.value)
}

pub fn share_take() -> Result<crate::share::Raw, String> {
    call("shareTake", serde_json::json!({}))
}

pub fn bio_available() -> bool {
    call::<Flag>("bioAvailable", serde_json::json!({})).is_ok_and(|f| f.value)
}

/// Odciski palców w telefonie zmieniły się, więc klucz przestał działać.
pub const BIO_CHANGED: &str = "changed";

#[derive(Serialize)]
struct DataArgs<'a> {
    data: &'a str,
}

#[derive(Deserialize)]
struct BioOut {
    /// Wynik albo `null`, a wtedy `why`: `cancel` (rezygnacja), `changed` (nowe odciski) lub komunikat systemu.
    data: Option<String>,
    why: Option<String>,
}

fn bio(cmd: &str, data: &str) -> Result<Option<String>, String> {
    let r = call::<BioOut>(cmd, DataArgs { data })?;
    match (r.data, r.why.as_deref()) {
        (Some(d), _) => Ok(Some(d)),
        (None, Some("cancel") | None) => Ok(None),
        (None, Some(why)) => Err(why.to_string()),
    }
}

/// Szyfruje dane nowym kluczem z Android Keystore, po przyłożeniu palca. `None` = rezygnacja.
pub fn bio_seal(data: &str) -> Result<Option<String>, String> {
    bio("bioSeal", data)
}

/// Odszyfrowuje dane z `bio_seal`, po przyłożeniu palca. `None` = rezygnacja.
pub fn bio_open(data: &str) -> Result<Option<String>, String> {
    bio("bioOpen", data)
}

/// Chowa aplikację bez jej zamykania.
pub fn move_to_back() -> Result<(), String> {
    call::<serde_json::Value>("moveToBack", serde_json::json!({})).map(|_| ())
}

pub fn notify_status() -> Result<crate::commands::NotifyStatus, String> {
    call("notifyStatus", serde_json::json!({}))
}

pub fn notify_ask() -> Result<(), String> {
    call::<serde_json::Value>("notifyAsk", serde_json::json!({})).map(|_| ())
}

pub fn notify_settings() -> Result<(), String> {
    call::<serde_json::Value>("notifySettings", serde_json::json!({})).map(|_| ())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BgArgs<'a> {
    mode: &'a str,
    /// Konfiguracja dla procesu w tle (JSON `bgcheck::Cfg`); katalog wspólny uzupełnia Kotlin.
    config: String,
}

#[derive(Deserialize)]
struct DirOut {
    dir: String,
}

#[derive(Serialize)]
struct JsonArgs {
    json: String,
}

#[derive(Serialize)]
struct WhatArgs<'a> {
    what: &'a str,
}

/// Zapisuje konfigurację, uruchamia lub wyłącza pracę w tle; zwraca katalog wspólny obu procesów.
pub fn bg_configure(mode: &str, notify: bool, content: bool, data_dir: &str, config_dir: &str) -> Result<String, String> {
    let config = serde_json::json!({ "data_dir": data_dir, "config_dir": config_dir, "notify": notify, "content": content }).to_string();
    call::<DirOut>("bgConfigure", BgArgs { mode, config }).map(|d| d.dir)
}

pub fn reminders_set(items: &[crate::commands::Reminder]) -> Result<(), String> {
    let json = serde_json::to_string(items).map_err(|e| e.to_string())?;
    call::<serde_json::Value>("remindersSet", JsonArgs { json }).map(|_| ())
}

pub fn bg_open(what: &str) -> Result<(), String> {
    call::<serde_json::Value>("bgOpen", WhatArgs { what }).map(|_| ())
}
