//! Magazyn sekretów.
//! Linux: systemowy pęk kluczy (KDE Wallet / GNOME Keyring przez Secret Service) – tokeny OAuth nigdy nie
//! trafiają do plików ani do bazy danych.
//! Android: plik w prywatnym katalogu aplikacji (patrz moduł `android_store` niżej).

#[cfg(target_os = "android")]
pub use android_store::{delete, get, set, set_dir};

#[cfg(not(target_os = "android"))]
pub use linux_store::{delete, get, set};

#[cfg(not(target_os = "android"))]
mod linux_store {
use keyring::Entry;

const SERVICE: &str = "pl.rustmail.client";

fn friendly(e: keyring::Error) -> String {
    format!("Systemowy magazyn haseł (KDE Wallet / GNOME Keyring) jest niedostępny: {e}")
}

fn entry(key: &str) -> Result<Entry, String> {
    Entry::new(SERVICE, key).map_err(friendly)
}

pub fn set(key: &str, value: &str) -> Result<(), String> {
    entry(key)?.set_password(value).map_err(friendly)
}

pub fn get(key: &str) -> Result<Option<String>, String> {
    match entry(key)?.get_password() {
        Ok(v) => Ok(Some(v)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(friendly(e)),
    }
}

pub fn delete(key: &str) -> Result<(), String> {
    match entry(key)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(friendly(e)),
    }
}
}

/// Android nie ma Secret Service. Sekrety leżą w jednym pliku w prywatnym katalogu danych aplikacji
/// (`/data/data/pl.rustmail.app/...`), do którego system nie wpuszcza innych aplikacji, a który Android
/// szyfruje kluczem powiązanym z blokadą ekranu. Plik ma prawa 0600 i jest zapisywany atomowo.
#[cfg(target_os = "android")]
mod android_store {
    use std::{
        collections::BTreeMap,
        io::Write,
        os::unix::fs::{OpenOptionsExt, PermissionsExt},
        path::PathBuf,
        sync::{Mutex, OnceLock},
    };

    static DIR: OnceLock<PathBuf> = OnceLock::new();
    static LOCK: Mutex<()> = Mutex::new(());

    /// Ustawiane raz przy starcie (katalog danych aplikacji).
    pub fn set_dir(dir: PathBuf) {
        let _ = DIR.set(dir);
    }

    fn path() -> Result<PathBuf, String> {
        DIR.get().map(|d| d.join("secrets.json")).ok_or_else(|| "Magazyn sekretów nie jest gotowy.".to_string())
    }

    fn load() -> Result<BTreeMap<String, String>, String> {
        match std::fs::read(path()?) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("Uszkodzony magazyn sekretów: {e}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(format!("Nie można odczytać magazynu sekretów: {e}")),
        }
    }

    fn save(map: &BTreeMap<String, String>) -> Result<(), String> {
        let p = path()?;
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
            let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700));
        }
        let tmp = p.with_extension("tmp");
        let data = serde_json::to_vec(map).map_err(|e| e.to_string())?;
        {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)
                .map_err(|e| format!("Nie można zapisać magazynu sekretów: {e}"))?;
            f.write_all(&data).map_err(|e| e.to_string())?;
            f.sync_all().map_err(|e| e.to_string())?;
        }
        std::fs::rename(&tmp, &p).map_err(|e| format!("Nie można zapisać magazynu sekretów: {e}"))
    }

    pub fn set(key: &str, value: &str) -> Result<(), String> {
        let _g = LOCK.lock().map_err(|_| "Magazyn sekretów jest zablokowany.".to_string())?;
        let mut m = load()?;
        m.insert(key.to_string(), value.to_string());
        save(&m)
    }

    pub fn get(key: &str) -> Result<Option<String>, String> {
        let _g = LOCK.lock().map_err(|_| "Magazyn sekretów jest zablokowany.".to_string())?;
        Ok(load()?.get(key).cloned())
    }

    pub fn delete(key: &str) -> Result<(), String> {
        let _g = LOCK.lock().map_err(|_| "Magazyn sekretów jest zablokowany.".to_string())?;
        let mut m = load()?;
        if m.remove(key).is_some() {
            save(&m)?;
        }
        Ok(())
    }
}
