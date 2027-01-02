//! Konta: lista, serwery dostawców, wykrywanie ustawień, logowanie i usuwanie.

use super::*;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImapAccount {
    pub email: String,
    pub host: String,
}

#[tauri::command]
pub fn imap_accounts() -> Result<Vec<ImapAccount>, String> {
    Ok(all()?.into_iter().map(|c| ImapAccount { email: c.email, host: c.net.host }).collect())
}

/// Co wiadomo o dostawcy na podstawie samego adresu (bez sieci).
#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub settings: Option<Settings>,
    pub hint: Option<&'static str>,
    /// Powód, dla którego tego konta nie da się dodać.
    pub blocked: Option<&'static str>,
}

pub(super) fn known_settings(email: &str) -> Option<Settings> {
    p::known_servers(email).map(|(host, smtp, port, _)| Settings {
        host: host.to_string(),
        port: 993,
        sec: Sec::Tls,
        user: String::new(),
        smtp_host: smtp.to_string(),
        smtp_port: port,
        smtp_sec: if port == 587 { Sec::Starttls } else { Sec::Tls },
    })
}

#[tauri::command]
pub fn imap_preset(email: String) -> Preset {
    Preset { settings: known_settings(&email), hint: p::known_servers(&email).map(|k| k.3), blocked: p::unsupported(&email) }
}

/// Szuka serwerów własnej domeny pod typowymi nazwami (imap., mail., poczta.…). Liczą się tylko serwery z ważnym
/// certyfikatem na tę nazwę. Hasło nie jest tu używane, a o domenę nie pytamy żadnej obcej usługi.
#[tauri::command]
pub async fn imap_detect(email: String) -> Result<Settings, String> {
    if let Some(s) = known_settings(&email) {
        return Ok(s);
    }
    let domain = email.rsplit('@').next().unwrap_or("").trim().to_ascii_lowercase();
    if !p::valid_host(&domain) {
        return Err("Podaj poprawny adres e-mail.".to_string());
    }
    async fn first(hosts: Vec<String>, tries: &'static [(u16, Sec)], smtp: bool) -> Option<(String, u16, Sec)> {
        for &(port, sec) in tries {
            let jobs: Vec<_> = hosts
                .iter()
                .cloned()
                .map(|h| {
                    tokio::spawn(async move {
                        tokio::time::timeout(Duration::from_secs(8), secure(&h, port, sec, smtp)).await.is_ok_and(|r| r.is_ok())
                    })
                })
                .collect();
            let mut hit = None;
            for (h, j) in hosts.iter().zip(jobs) {
                if j.await.unwrap_or(false) && hit.is_none() {
                    hit = Some((h.clone(), port, sec));
                }
            }
            if hit.is_some() {
                return hit;
            }
        }
        None
    }
    let (imap, smtp) = tokio::join!(
        first(p::guess_hosts(&domain, &["imap", "mail", "poczta", ""]), &[(993, Sec::Tls), (143, Sec::Starttls)], false),
        first(p::guess_hosts(&domain, &["smtp", "mail", "poczta", ""]), &[(465, Sec::Tls), (587, Sec::Starttls)], true),
    );
    let (host, port, sec) = imap.ok_or("Nie udało się znaleźć serwerów tej domeny. Wpisz je ręcznie – adresy podaje dostawca poczty.")?;
    let (smtp_host, smtp_port, smtp_sec) = smtp.unwrap_or((String::new(), 465, Sec::Tls));
    Ok(Settings { host, port, sec, user: String::new(), smtp_host, smtp_port, smtp_sec })
}

/// Serwery zapisanego konta (bez hasła) – do edycji.
#[tauri::command]
pub fn imap_settings(account: String) -> Result<Settings, String> {
    let c = load(&account)?;
    Ok(Settings { smtp_host: c.smtp_host(), ..c.net })
}

/// Dodaje konto albo zapisuje zmiany w istniejącym (puste hasło = bez zmiany). Zapis następuje dopiero po udanym
/// zalogowaniu do serwera odbierania i wysyłania. `receive_only` pomija sprawdzenie wysyłania.
#[tauri::command]
pub async fn imap_login(email: String, password: String, settings: Option<Settings>, receive_only: bool) -> Result<ImapAccount, String> {
    let email = email.trim().to_string();
    if !email.contains('@') || email.len() > 120 || safe_addr(&email).is_err() {
        return Err("Podaj poprawny adres e-mail.".to_string());
    }
    if let Some(why) = p::unsupported(&email) {
        return Err(why.to_string());
    }
    let mut net = match settings.filter(|s| !s.host.trim().is_empty()) {
        Some(s) => s,
        None => imap_detect(email.clone()).await?,
    };
    net.host = net.host.trim().to_ascii_lowercase();
    net.smtp_host = net.smtp_host.trim().to_ascii_lowercase();
    net.user = net.user.trim().to_string();
    if !p::valid_host(&net.host) {
        return Err("Niepoprawna nazwa serwera IMAP.".to_string());
    }
    if net.smtp_host.is_empty() && !receive_only {
        return Err("Wpisz serwer SMTP (do wysyłania).".to_string());
    }
    if !net.smtp_host.is_empty() && !p::valid_host(&net.smtp_host) {
        return Err("Niepoprawna nazwa serwera SMTP.".to_string());
    }
    if net.user.len() > 200 || net.user.chars().any(char::is_control) {
        return Err("Niepoprawny login.".to_string());
    }
    let mut list = all()?;
    let old = list.iter().find(|c| c.email.eq_ignore_ascii_case(&email));
    // Wielkość liter adresu zostaje taka, jak przy pierwszym dodaniu – używają jej klucze zapisanych danych.
    let email = old.map(|c| c.email.clone()).unwrap_or(email);
    let password = match (password.is_empty(), old) {
        (false, _) => password,
        (true, Some(c)) => c.password.clone(),
        (true, None) => return Err("Podaj hasło.".to_string()),
    };
    let creds = Creds { email: email.clone(), password, net };
    pool_forget(&email);
    connect(&creds).await.map_err(|e| format!("Odbieranie (IMAP): {e}"))?.bye().await;
    if !receive_only {
        smtp_login(&creds).await.map_err(|e| format!("Wysyłanie (SMTP): {e}"))?.quit().await;
    }
    let host = creds.net.host.clone();
    match list.iter_mut().find(|c| c.email == email) {
        Some(c) => *c = creds,
        None => list.push(creds),
    }
    save_all(&list)?;
    Ok(ImapAccount { email, host })
}

#[tauri::command]
pub fn imap_logout(store: State<'_, Store>, account: String) -> Result<(), String> {
    let mut list = all()?;
    list.retain(|c| !c.email.eq_ignore_ascii_case(&account));
    save_all(&list)?;
    pool_forget(&account);
    // Wiadomości czekające w kolejce tego konta nie zostają na dysku po wylogowaniu.
    let _ = store.purge_outbox(&outbox_key(&account));
    let _ = store.prio_purge(&format!("i:{account}:"));
    let _ = store.start_delete(&format!("i:{account}"));
    let _ = store.mail_purge(&account);
    ram().lock().map(|mut r| r.retain(|m| m.account != account)).ok();
    validities().lock().map(|mut v| v.retain(|(a, _), _| *a != account)).ok();
    if let Some((dir, _)) = crate::bgcheck::app_dir_content() {
        let _ = crate::widget::forget(&dir, &account);
    }
    Ok(())
}
