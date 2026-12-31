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
