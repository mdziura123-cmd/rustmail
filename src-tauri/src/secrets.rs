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
use dbus_secret_service::{EncryptionType, Error, Item, SecretService};
use std::collections::HashMap;

const SERVICE: &str = "pl.rustmail.client";

fn friendly(e: Error) -> String {
    format!("Systemowy magazyn haseł (KDE Wallet / GNOME Keyring) jest niedostępny: {e}")
}

/// Wpisy mają te same atrybuty co w wersjach do 1.18 (zapisywała je biblioteka `keyring`), dlatego hasła i klucz
/// bazy zapisane wcześniej działają dalej. Nie zmieniaj ich: program przestałby znajdować swoje wpisy.
fn attributes(key: &str) -> HashMap<&str, &str> {
    HashMap::from([("target", "default"), ("service", SERVICE), ("username", key)])
}

/// Połączenie z magazynem; hasła idą przez szynę systemową zaszyfrowane kluczem sesji.
fn connect() -> Result<SecretService, String> {
    SecretService::connect(EncryptionType::Dh).map_err(friendly)
}

/// Jedyny wpis o danej nazwie, w razie potrzeby odblokowany (system pyta wtedy o hasło do magazynu).
fn find<'a>(ss: &'a SecretService, key: &str) -> Result<Option<Item<'a>>, String> {
    let hits = ss.search_items(attributes(key)).map_err(friendly)?;
    let mut items: Vec<Item> = hits.unlocked.into_iter().chain(hits.locked).collect();
    if items.len() > 1 {
        return Err("W systemowym magazynie haseł jest kilka wpisów RustMail o tej samej nazwie.".to_string());
    }
    let Some(item) = items.pop() else { return Ok(None) };
    item.ensure_unlocked().or_else(|_| item.unlock()).map_err(friendly)?;
    Ok(Some(item))
}

pub fn set(key: &str, value: &str) -> Result<(), String> {
    let ss = connect()?;
    if let Some(item) = find(&ss, key)? {
        return item.set_secret(value.as_bytes(), "text/plain").map_err(friendly);
    }
    let box_ = ss.get_default_collection().map_err(friendly)?;
    box_.ensure_unlocked().or_else(|_| box_.unlock()).map_err(friendly)?;
    let mut all = attributes(key);
    all.insert("application", "rust-keyring");
    box_.create_item(&format!("RustMail: {key}"), all, value.as_bytes(), true, "text/plain").map_err(friendly)?;
    Ok(())
}

pub fn get(key: &str) -> Result<Option<String>, String> {
    let ss = connect()?;
    let Some(item) = find(&ss, key)? else { return Ok(None) };
    let raw = item.get_secret().map_err(friendly)?;
    String::from_utf8(raw).map(Some).map_err(|_| "Wpis w systemowym magazynie haseł jest uszkodzony.".to_string())
}

pub fn delete(key: &str) -> Result<(), String> {
    let ss = connect()?;
    match find(&ss, key)? {
        Some(item) => item.delete().map_err(friendly),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wymaga działającego magazynu haseł (np. gnome-keyring w osobnej sesji D-Bus) – patrz docs/TESTY_SERWER.md.
    /// Wpis `stary` zakłada biblioteka `keyring` 3.6.3, a `nowy` jest potem przez nią odczytywany.
    #[test]
    #[ignore]
    fn vault_keeps_entries_of_older_versions() {
        if std::env::var_os("RUSTMAIL_TEST_OLD_VAULT").is_some() {
            assert_eq!(get("stary").unwrap().as_deref(), Some("zażółć 1"));
            set("stary", "zmienione ąę").unwrap();
            assert_eq!(get("stary").unwrap().as_deref(), Some("zmienione ąę"));
            set("nowy", "z nowej wersji ł").unwrap();
        }
        assert_eq!(get("proba").unwrap(), None);
        for v in ["hasło", "", "{\"a\":1}"] {
            set("proba", v).unwrap();
            assert_eq!(get("proba").unwrap().as_deref(), Some(v));
        }
        delete("proba").unwrap();
        delete("proba").unwrap();
        assert_eq!(get("proba").unwrap(), None);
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
