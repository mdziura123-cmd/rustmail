//! Dane widżetu na ekranie głównym telefonu: liczba nieprzeczytanych i kilka ostatnich wiadomości każdego konta.
//! Plik leży w prywatnym katalogu aplikacji i powstaje tylko wtedy, gdy widżet jest na ekranie (znacznik `widget.on`
//! zakłada `Widget.kt`). Przy włączonej blokadzie albo ukrytej treści powiadomień nadawcy i tematy w ogóle nie są
//! zapisywane. Zapisuje aplikacja i proces w tle, dlatego zmiany chroni blokada pliku.

use std::{collections::BTreeMap, path::Path};

use serde::{Deserialize, Serialize};

const MAX_ROWS: usize = 6;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub from: String,
    pub subject: String,
    pub date_ms: i64,
    pub unread: bool,
}

#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
pub struct Entry {
    pub unseen: u32,
    pub rows: Vec<Item>,
}

type Data = BTreeMap<String, Entry>;

/// Czy na ekranie głównym jest jakiś widżet RustMail.
pub fn on(dir: &Path) -> bool {
    dir.join("widget.on").exists()
}

fn change(dir: &Path, f: impl FnOnce(&mut Data)) -> std::io::Result<()> {
    let lock = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(dir.join("widget.lock"))?;
    lock.lock()?; // zwalnia się razem z plikiem
    let path = dir.join("widget.json");
    let mut all: Data = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    f(&mut all);
    crate::privfs::write_private(&path, &serde_json::to_vec(&all)?).map_err(std::io::Error::other)
}

/// Nowy stan jednego konta. `content = false`: sama liczba. Konta spoza `accounts` (usunięte) znikają.
pub fn put(dir: &Path, account: &str, unseen: u32, mut rows: Vec<Item>, content: bool, accounts: &[String]) -> std::io::Result<()> {
    if !on(dir) {
        return Ok(());
    }
    rows.sort_by(|a, b| b.date_ms.cmp(&a.date_ms));
    rows.truncate(MAX_ROWS);
    for r in &mut rows {
        r.from = r.from.chars().take(80).collect();
        r.subject = r.subject.chars().take(150).collect();
    }
    change(dir, |all| {
        all.retain(|a, _| accounts.contains(a));
        if accounts.iter().any(|a| a == account) {
            all.insert(account.to_string(), Entry { unseen, rows: if content { rows } else { Vec::new() } });
        }
        if !content {
            all.values_mut().for_each(|e| e.rows.clear());
        }
    })
}

/// Usuwa zapisanych nadawców i tematy (po włączeniu blokady albo ukryciu treści).
pub fn hide(dir: &Path) -> std::io::Result<()> {
    if !dir.join("widget.json").exists() {
        return Ok(());
    }
    change(dir, |all| all.values_mut().for_each(|e| e.rows.clear()))
}

/// Usuwa konto, z którego użytkownik się wylogował.
pub fn forget(dir: &Path, account: &str) -> std::io::Result<()> {
    if !dir.join("widget.json").exists() {
        return Ok(());
    }
    change(dir, |all| {
        all.remove(account);
    })
}

/// Stan skrzynki widoczny w aplikacji. Zwraca `false`, gdy praca w tle nie jest jeszcze gotowa (tuż po starcie).
#[tauri::command]
pub async fn widget_sync(account: String, unseen: u32, rows: Vec<Item>) -> Result<bool, String> {
    let Some((dir, content)) = crate::bgcheck::app_dir_content() else { return Ok(false) };
    if on(&dir) {
        let accounts: Vec<String> = crate::imap_io::imap_accounts()?.into_iter().map(|a| a.email).collect();
        put(&dir, &account, unseen, rows, content, &accounts).map_err(|e| e.to_string())?;
        redraw().await;
    }
    Ok(true)
}

/// Prosi Androida o narysowanie widżetu od nowa.
pub async fn redraw() {
    #[cfg(target_os = "android")]
    let _ = tauri::async_runtime::spawn_blocking(crate::android::widget_refresh).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(from: &str, date_ms: i64) -> Item {
        Item { from: from.into(), subject: "Temat".into(), date_ms, unread: true }
    }
    fn read(d: &Path) -> Data {
        serde_json::from_slice(&std::fs::read(d.join("widget.json")).unwrap()).unwrap()
    }

    #[test]
    fn stores_only_what_may_be_shown() {
        let d = std::env::temp_dir().join(format!("rm-widget-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let both = ["a@x.pl".to_string(), "b@x.pl".to_string()];
        // Bez widżetu na ekranie nic nie trafia na dysk.
        put(&d, "a@x.pl", 3, vec![row("Ala", 1)], true, &both).unwrap();
        hide(&d).unwrap();
        assert!(!d.join("widget.json").exists());
        std::fs::write(d.join("widget.on"), "1").unwrap();
        put(&d, "a@x.pl", 153, (0..9).map(|i| row(&format!("N{i}"), i)).collect(), true, &both).unwrap();
        put(&d, "b@x.pl", 1, vec![row("Ola", 5)], true, &both).unwrap();
        let all = read(&d);
        assert_eq!((all["a@x.pl"].unseen, all["a@x.pl"].rows.len(), all["a@x.pl"].rows[0].from.as_str()), (153, MAX_ROWS, "N8"));
        // Ukrycie treści czyści wszystkie konta, także w samym pliku.
        put(&d, "b@x.pl", 2, vec![row("Ola", 5)], false, &both).unwrap();
        let text = std::fs::read_to_string(d.join("widget.json")).unwrap();
        assert!(!text.contains("N8") && !text.contains("Ola") && read(&d)["a@x.pl"].unseen == 153);
        put(&d, "b@x.pl", 2, vec![row("Ola", 5)], true, &both).unwrap();
        hide(&d).unwrap();
        assert!(read(&d).values().all(|e| e.rows.is_empty()));
        // Usunięte konto znika i nie wraca ze spóźnionego zapisu.
        forget(&d, "a@x.pl").unwrap();
        put(&d, "a@x.pl", 9, vec![], true, &both[1..]).unwrap();
        assert_eq!(read(&d).keys().collect::<Vec<_>>(), ["b@x.pl"]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
