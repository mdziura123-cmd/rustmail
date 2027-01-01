//! „Na później”: zaplanowana wysyłka (wiadomość czeka zaszyfrowana w lokalnej bazie do wskazanej godziny,
//! potem trafia do zwykłej kolejki wysyłania) i odkładanie wiadomości (ukryte na liście do wskazanej godziny).

use tauri::State;

use crate::{imap_io::outbox_key as queue_key, store::{ImapSnoozeItem, SchedItem, Store}};

const MAX_AHEAD_MS: i64 = 366 * 24 * 3600 * 1000;

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Czas musi być w przyszłości (z minutą tolerancji na różnice zegarów) i nie dalej niż rok.
pub fn check_time(at_ms: i64, now: i64) -> Result<(), String> {
    if at_ms < now - 60_000 {
        return Err("Wybrany czas już minął.".to_string());
    }
    if at_ms > now + MAX_AHEAD_MS {
        return Err("Można zaplanować najwyżej rok naprzód.".to_string());
    }
    Ok(())
}

#[tauri::command]
pub fn schedule_list(store: State<'_, Store>, account: String) -> Result<Vec<SchedItem>, String> {
    store.sched_list(&queue_key(&account))
}

#[tauri::command]
pub fn schedule_delete(store: State<'_, Store>, account: String, id: i64) -> Result<(), String> {
    store.sched_delete(&queue_key(&account), id)
}

/// Przenosi wiadomości, którym minął czas, do kolejki wysyłania. Zwraca konta, które mają co wysłać.
#[tauri::command]
pub fn schedule_release(store: State<'_, Store>) -> Result<Vec<String>, String> {
    let keys = store.sched_release(now_ms())?;
    Ok(keys.iter().filter_map(|k| k.strip_prefix("imap:").map(str::to_string)).collect())
}

fn imap_key(account: &str) -> String {
    account.to_ascii_lowercase()
}

/// Odkłada wiadomość IMAP: zostaje na serwerze, ale aplikacja ukrywa ją na liście do wskazanej pory.
#[tauri::command]
pub fn imap_snooze_add(store: State<'_, Store>, account: String, folder: String, uid: u32, subject: String, wake_ms: i64) -> Result<(), String> {
    check_time(wake_ms, now_ms())?;
    if folder.is_empty() || folder.len() > 200 || folder.chars().any(|c| c.is_control()) {
        return Err("Niepoprawny folder.".to_string());
    }
    let subject: String = crate::compose::clean_header_value(&subject).chars().take(200).collect();
    store.imap_snooze_add(&imap_key(&account), &folder, uid, &subject, wake_ms)
}

#[tauri::command]
pub fn imap_snooze_list(store: State<'_, Store>, account: String) -> Result<Vec<ImapSnoozeItem>, String> {
    store.imap_snooze_list(&imap_key(&account), None)
}

#[tauri::command]
pub fn imap_snooze_due(store: State<'_, Store>, account: String) -> Result<Vec<ImapSnoozeItem>, String> {
    store.imap_snooze_list(&imap_key(&account), Some(now_ms()))
}

#[tauri::command]
pub fn imap_snooze_done(store: State<'_, Store>, account: String, folder: String, uid: u32) -> Result<(), String> {
    store.imap_snooze_delete(&imap_key(&account), &folder, uid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_must_be_in_range() {
        let now = 1_000_000_000_000;
        assert!(check_time(now + 3_600_000, now).is_ok());
        assert!(check_time(now - 30_000, now).is_ok());
        assert!(check_time(now - 120_000, now).is_err());
        assert!(check_time(now + MAX_AHEAD_MS + 1, now).is_err());
    }
}
