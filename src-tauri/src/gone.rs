//! Sprzątanie po usuniętej obsłudze Gmaila (API Google): przy pierwszym starcie nowej wersji tokeny znikają z pęku
//! kluczy, dostęp aplikacji do konta Google jest cofany, a niewysłane wiadomości zostają (patrz `Store::gmail_detach`).
//! Poczty w Gmailu nic tu nie zmienia. Adres Gmail można dalej dodać jak każde inne konto (IMAP i hasło do aplikacji).

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::{secrets, signature, store::Store};

const DONE: &str = "gmail_gone";
const NOTICE: &str = "gmail_notice";

#[derive(Serialize, Deserialize, Default)]
pub struct Notice {
    pub accounts: Vec<String>,
    /// Niewysłane wiadomości: (do kogo, temat).
    pub waiting: Vec<(String, String)>,
}

/// Konta z dawnego rejestru: linia na konto, pola „adres, token, zakres” rozdzielone tabulatorem.
fn parse(registry: &str) -> Vec<(String, String)> {
    registry
        .lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let (email, token) = (f.next()?.trim(), f.next()?.trim());
            (email.contains('@') && !token.is_empty()).then(|| (email.to_string(), token.to_string()))
        })
        .collect()
}

pub fn run(app: &AppHandle, store: &Store, http: reqwest::Client) {
    if !store.available() || store.meta_value(DONE).is_some() {
        return;
    }
    let Ok(registry) = secrets::get("accounts_registry") else { return };
    let mut list = parse(&registry.unwrap_or_default());
    if let (Ok(Some(e)), Ok(Some(t))) = (secrets::get("account_email"), secrets::get("refresh_token")) {
        if !list.iter().any(|(x, _)| x.eq_ignore_ascii_case(&e)) {
            list.push((e, t));
        }
    }
    let Ok(waiting) = store.gmail_detach() else { return };
    if let (Ok(dir), Some((email, _))) = (app.path().app_config_dir(), list.first()) {
        let _ = signature::rename_gmail(&dir.join("signatures.json"), &format!("imap:{email}"));
    }
    let mut clean = true;
    for k in ["google_client", "refresh_token", "account_email", "granted_scope", "accounts_registry"] {
        clean &= secrets::delete(k).is_ok();
    }
    if !list.is_empty() || !waiting.is_empty() {
        let n = Notice { accounts: list.iter().map(|(e, _)| e.clone()).collect(), waiting };
        let _ = store.set_meta_value(NOTICE, &serde_json::to_string(&n).unwrap_or_default());
    }
    // Nieudane usunięcie (np. zamknięty portfel) powtórzy się przy następnym starcie.
    if clean {
        let _ = store.set_meta_value(DONE, "1");
    }
    if !list.is_empty() {
        tauri::async_runtime::spawn(async move {
            for (_, token) in list {
                let _ = http.post("https://oauth2.googleapis.com/revoke").form(&[("token", token.as_str())]).send().await;
            }
        });
    }
}

#[tauri::command]
pub fn gmail_notice(store: State<'_, Store>) -> Option<Notice> {
    store.meta_value(NOTICE).and_then(|j| serde_json::from_str(&j).ok())
}

#[tauri::command]
pub fn gmail_notice_done(store: State<'_, Store>) -> Result<(), String> {
    store.set_meta_value(NOTICE, "")
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_old_registry() {
        assert_eq!(super::parse("a@gmail.com\ttok1\tscope\n\nzle\nb@gmail.com\ttok2"), [
            ("a@gmail.com".to_string(), "tok1".to_string()),
            ("b@gmail.com".to_string(), "tok2".to_string()),
        ]);
    }
}
