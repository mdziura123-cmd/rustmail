//! Autoodpowiedź („jestem na urlopie”) dla Gmaila i kont IMAP.
//!
//! Działa lokalnie, gdy RustMail jest uruchomiony (także w tle w zasobniku): przy sprawdzaniu poczty każda nowa
//! wiadomość w Odebranych może dostać jedną automatyczną odpowiedź. Zasady (jak w serwerowych autoodpowiedziach):
//! - najwyżej jedna odpowiedź na nadawcę na 4 dni (osobno dla każdego konta),
//! - nigdy na listy mailingowe, newslettery, inne autoodpowiedzi, adresy „no-reply” i komunikaty serwera,
//! - nigdy na wiadomości z ostrzeżeniem ani przeniesione przez filtr spamu (odpowiedź potwierdzałaby adres),
//! - tylko w ustawionym okresie i tylko na wybranych kontach.
//! Gmail mógłby robić to na serwerze, ale wymagałoby to dodatkowego uprawnienia Google i ponownego logowania.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::commands::OutgoingDto;

const KEY_CFG: &str = "autoreply_cfg";
const KEY_SEEN: &str = "autoreply_seen";
/// Jedna odpowiedź na nadawcę na tyle czasu.
pub const ONCE_PER_MS: i64 = 4 * 24 * 3600 * 1000;
/// Najwięcej autoodpowiedzi w jednym sprawdzeniu poczty (zabezpieczenie przed zalewem).
pub const MAX_PER_POLL: usize = 10;

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub enabled: bool,
    /// Początek i koniec okresu (milisekundy od 1970); brak = bez ograniczenia.
    pub from_ms: Option<i64>,
    pub until_ms: Option<i64>,
    /// Temat odpowiedzi; pusty = „Re: <temat wiadomości>”.
    pub subject: String,
    /// Treść (zwykły tekst).
    pub body: String,
    /// Konta, na których działa (adresy). Pusta lista = wszystkie.
    pub accounts: Vec<String>,
}

impl Config {
    /// Czy autoodpowiedź działa teraz na tym koncie.
    pub fn active(&self, account: &str, now_ms: i64) -> bool {
        self.enabled
            && !self.body.trim().is_empty()
            && self.from_ms.map_or(true, |f| now_ms >= f)
            && self.until_ms.map_or(true, |u| now_ms <= u)
            && (self.accounts.is_empty()
                || self
                    .accounts
                    .iter()
                    .any(|a| a.eq_ignore_ascii_case(account)))
    }
}

pub fn load(store: &crate::store::Store) -> Config {
    store
        .meta_value(KEY_CFG)
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Sam adres z nagłówka „Imię <adres>” (małymi literami); pusty, gdy go nie ma.
pub fn addr_of(v: &str) -> String {
    let a = match (v.rfind('<'), v.rfind('>')) {
        (Some(s), Some(e)) if e > s => &v[s + 1..e],
        _ => v,
    };
    let a = a.trim().trim_matches('"').to_ascii_lowercase();
    if a.contains('@') && !a.contains(char::is_whitespace) {
        a
    } else {
        String::new()
    }
}

/// Czy na wiadomość o tych nagłówkach (nazwy małymi literami) wolno wysłać autoodpowiedź.
pub fn should_reply(headers: &[(String, String)], me: &str) -> bool {
    let get = |n: &str| {
        headers
            .iter()
            .find(|(k, _)| k == n)
            .map(|(_, v)| v.trim().to_ascii_lowercase())
    };
    let from = addr_of(
        &get("reply-to")
            .filter(|v| !v.is_empty())
            .or_else(|| get("from"))
            .unwrap_or_default(),
    );
    if from.is_empty() || from.eq_ignore_ascii_case(me) {
        return false;
    }
    let local = from.split('@').next().unwrap_or("");
    let robots = [
        "noreply",
        "no-reply",
        "no_reply",
        "donotreply",
        "do-not-reply",
        "mailer-daemon",
        "postmaster",
        "bounce",
        "notifications",
        "notification",
    ];
    if robots.iter().any(|r| local.contains(r)) {
        return false;
    }
    if get("auto-submitted").map_or(false, |v| !v.is_empty() && v != "no") {
        return false;
    }
    if get("precedence").map_or(false, |v| matches!(v.as_str(), "bulk" | "list" | "junk")) {
        return false;
    }
    if get("list-id").map_or(false, |v| !v.is_empty())
        || get("list-unsubscribe").map_or(false, |v| !v.is_empty())
    {
        return false;
    }
    if get("x-auto-response-suppress").map_or(false, |v| {
        v.contains("all") || v.contains("oof") || v.contains("autoreply")
    }) {
        return false;
    }
    true
}

/// Odpowiadamy najwyżej raz na `ONCE_PER_MS` temu samemu nadawcy na danym koncie. Zapisuje odpowiedź.
pub fn take_slot(
    seen: &mut HashMap<String, i64>,
    account: &str,
    sender: &str,
    now_ms: i64,
) -> bool {
    let key = format!(
        "{}|{}",
        account.to_ascii_lowercase(),
        sender.to_ascii_lowercase()
    );
    if seen.get(&key).map_or(false, |t| now_ms - *t < ONCE_PER_MS) {
        return false;
    }
    seen.insert(key, now_ms);
    true
}

fn load_seen(store: &crate::store::Store, now_ms: i64) -> HashMap<String, i64> {
    let mut m: HashMap<String, i64> = store
        .meta_value(KEY_SEEN)
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    m.retain(|_, t| now_ms - *t < 30 * 24 * 3600 * 1000);
    m
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Wiadomość autoodpowiedzi (z nagłówkami wątku, żeby trafiła do tej samej rozmowy).
pub fn build(
    cfg: &Config,
    headers: &[(String, String)],
    thread_id: Option<String>,
) -> Option<OutgoingDto> {
    let get = |n: &str| {
        headers
            .iter()
            .find(|(k, _)| k == n)
            .map(|(_, v)| v.trim().to_string())
            .unwrap_or_default()
    };
    let to_raw = if get("reply-to").is_empty() {
        get("from")
    } else {
        get("reply-to")
    };
    let to = addr_of(&to_raw);
    if to.is_empty() {
        return None;
    }
    let orig = get("subject");
    let subject = if !cfg.subject.trim().is_empty() {
        cfg.subject.trim().to_string()
    } else if orig.to_ascii_lowercase().starts_with("re:") {
        orig.clone()
    } else {
        format!("Re: {orig}")
    };
    let msg_id = get("message-id");
    let refs = get("references");
    let references = match (refs.is_empty(), msg_id.is_empty()) {
        (_, true) => None,
        (true, false) => Some(msg_id.clone()),
        (false, false) => Some(format!("{refs} {msg_id}")),
    };
    let html = cfg
        .body
        .lines()
        .map(|l| {
            if l.trim().is_empty() {
                "<div><br></div>".to_string()
            } else {
                format!("<div>{}</div>", esc(l))
            }
        })
        .collect::<String>();
    Some(OutgoingDto {
        to,
        cc: String::new(),
        bcc: String::new(),
        subject,
        html,
        in_reply_to: (!msg_id.is_empty()).then_some(msg_id),
        references,
        thread_id,
        draft_id: None,
        attachments: Vec::new(),
        pgp_sign: false,
        pgp_encrypt: false,
        pgp_attach_key: false,
        pgp_passphrase: None,
        auto_submitted: true,
    })
}

/// Wspólna część dla Gmaila i IMAP: decyzja i rezerwacja nadawcy. Zwraca gotową wiadomość albo nic.
pub fn plan(
    store: &crate::store::Store,
    account: &str,
    me: &str,
    headers: &[(String, String)],
    thread_id: Option<String>,
) -> Option<OutgoingDto> {
    let now = chrono_now_ms();
    let cfg = load(store);
    if !cfg.active(account, now) || !should_reply(headers, me) {
        return None;
    }
    let dto = build(&cfg, headers, thread_id)?;
    let mut seen = load_seen(store, now);
    if !take_slot(&mut seen, account, &dto.to, now) {
        return None;
    }
    let _ = store.set_meta_value(KEY_SEEN, &serde_json::to_string(&seen).unwrap_or_default());
    Some(dto)
}

fn chrono_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

// ---------- Polecenia dla interfejsu ----------

#[tauri::command]
pub fn autoreply_get(store: tauri::State<'_, crate::store::Store>) -> Config {
    load(&store)
}

#[tauri::command]
pub fn autoreply_set(
    store: tauri::State<'_, crate::store::Store>,
    cfg: Config,
) -> Result<(), String> {
    if cfg.body.chars().count() > 5000 || cfg.subject.chars().count() > 300 {
        return Err("Treść autoodpowiedzi jest za długa.".to_string());
    }
    if let (Some(f), Some(u)) = (cfg.from_ms, cfg.until_ms) {
        if u < f {
            return Err("Koniec okresu jest przed jego początkiem.".to_string());
        }
    }
    store.set_meta_value(
        KEY_CFG,
        &serde_json::to_string(&cfg).map_err(|e| e.to_string())?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter()
            .map(|(k, x)| (k.to_string(), x.to_string()))
            .collect()
    }

    #[test]
    fn replies_only_to_people() {
        let me = "ja@wp.pl";
        assert!(should_reply(&h(&[("from", "Anna <anna@firma.pl>")]), me));
        assert!(!should_reply(&h(&[("from", "Ja <ja@wp.pl>")]), me));
        assert!(!should_reply(
            &h(&[("from", "Sklep <no-reply@sklep.pl>")]),
            me
        ));
        assert!(!should_reply(&h(&[("from", "MAILER-DAEMON@x.pl")]), me));
        assert!(!should_reply(
            &h(&[
                ("from", "anna@firma.pl"),
                ("auto-submitted", "auto-replied")
            ]),
            me
        ));
        assert!(should_reply(
            &h(&[("from", "anna@firma.pl"), ("auto-submitted", "no")]),
            me
        ));
        assert!(!should_reply(
            &h(&[("from", "anna@firma.pl"), ("precedence", "bulk")]),
            me
        ));
        assert!(!should_reply(
            &h(&[("from", "anna@firma.pl"), ("list-id", "<lista.firma.pl>")]),
            me
        ));
        assert!(!should_reply(
            &h(&[
                ("from", "anna@firma.pl"),
                ("list-unsubscribe", "<mailto:x@y>")
            ]),
            me
        ));
        assert!(!should_reply(
            &h(&[
                ("from", "anna@firma.pl"),
                ("x-auto-response-suppress", "OOF, AutoReply")
            ]),
            me
        ));
        assert!(!should_reply(&h(&[("subject", "bez nadawcy")]), me));
    }

    #[test]
    fn once_per_sender_per_account() {
        let mut seen = HashMap::new();
        assert!(take_slot(&mut seen, "ja@wp.pl", "anna@firma.pl", 1_000));
        assert!(!take_slot(&mut seen, "ja@wp.pl", "ANNA@firma.pl", 2_000));
        assert!(take_slot(&mut seen, "ja@gmail.com", "anna@firma.pl", 2_000));
        assert!(take_slot(
            &mut seen,
            "ja@wp.pl",
            "anna@firma.pl",
            1_000 + ONCE_PER_MS
        ));
    }

    #[test]
    fn active_period_and_accounts() {
        let c = Config {
            enabled: true,
            from_ms: Some(100),
            until_ms: Some(200),
            body: "Urlop".into(),
            accounts: vec!["ja@wp.pl".into()],
            ..Default::default()
        };
        assert!(c.active("JA@wp.pl", 150));
        assert!(!c.active("ja@wp.pl", 99));
        assert!(!c.active("ja@wp.pl", 201));
        assert!(!c.active("inne@wp.pl", 150));
        assert!(!Config {
            body: "  ".into(),
            ..c.clone()
        }
        .active("ja@wp.pl", 150));
        assert!(!Config {
            enabled: false,
            ..c
        }
        .active("ja@wp.pl", 150));
    }

    #[test]
    fn reply_keeps_thread_and_escapes_text() {
        let c = Config {
            enabled: true,
            body: "Jestem na urlopie <do 5.01>\n\nPozdrawiam".into(),
            ..Default::default()
        };
        let d = build(
            &c,
            &h(&[
                ("from", "Anna <anna@firma.pl>"),
                ("subject", "Faktura"),
                ("message-id", "<m1@x>"),
                ("references", "<m0@x>"),
            ]),
            Some("t1".into()),
        )
        .unwrap();
        assert_eq!(d.to, "anna@firma.pl");
        assert_eq!(d.subject, "Re: Faktura");
        assert_eq!(d.in_reply_to.as_deref(), Some("<m1@x>"));
        assert_eq!(d.references.as_deref(), Some("<m0@x> <m1@x>"));
        assert!(d.html.contains("&lt;do 5.01&gt;") && d.html.contains("<div><br></div>"));
        assert!(d.auto_submitted);
        let d = build(
            &c,
            &h(&[
                ("from", "a@b.pl"),
                ("reply-to", "biuro@b.pl"),
                ("subject", "RE: Plan"),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(
            (d.to.as_str(), d.subject.as_str()),
            ("biuro@b.pl", "RE: Plan")
        );
    }
}
