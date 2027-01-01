//! Wysyłanie (SMTP, zawsze szyfrowane), wersje robocze i kolejka „Do wysłania”.

use super::*;

pub(super) struct Smtp {
    pub(super) r: BufReader<ReadHalf<TlsStream<TcpStream>>>,
    pub(super) w: WriteHalf<TlsStream<TcpStream>>,
}

impl Smtp {
    pub(super) async fn reply(&mut self) -> Result<(u16, String), String> {
        let mut text = String::new();
        loop {
            let mut buf: Vec<u8> = Vec::new();
            let n = tmo(IO_TIMEOUT, self.r.read_until(b'\n', &mut buf), "Odczyt z serwera SMTP").await?;
            if n == 0 {
                return Err("Serwer SMTP zamknął połączenie.".to_string());
            }
            let line = String::from_utf8_lossy(&buf).trim_end().to_string();
            let Some((code, more, t)) = p::parse_smtp_line(&line) else {
                return Err("Niepoprawna odpowiedź serwera SMTP.".to_string());
            };
            text.push_str(&t);
            text.push('\n');
            if !more {
                return Ok((code, text));
            }
        }
    }

    pub(super) async fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        tmo(IO_TIMEOUT, self.w.write_all(bytes), "Zapis do serwera SMTP").await?;
        tmo(IO_TIMEOUT, self.w.flush(), "Zapis do serwera SMTP").await
    }

    pub(super) async fn expect(&mut self, cmd: &str, ok: &[u16]) -> Result<String, String> {
        self.write(format!("{cmd}\r\n").as_bytes()).await?;
        let (code, text) = self.reply().await?;
        if ok.contains(&code) {
            Ok(text)
        } else {
            Err(format!("Serwer SMTP odrzucił polecenie ({code}): {}", short(&text)))
        }
    }
}

impl Smtp {
    pub(super) async fn quit(mut self) {
        let _ = tokio::time::timeout(Duration::from_secs(5), self.expect("QUIT", &[221])).await;
    }
}

pub(super) fn safe_addr(a: &str) -> Result<&str, String> {
    if a.is_empty() || a.chars().any(|c| c.is_control() || c.is_whitespace() || c == '<' || c == '>') {
        return Err("Niepoprawny adres.".to_string());
    }
    Ok(a)
}

/// Połączenie z serwerem wysyłania po udanym zalogowaniu.
pub(super) async fn smtp_login(c: &Creds) -> Result<Smtp, String> {
    let tls = secure(&c.smtp_host(), c.net.smtp_port, c.net.smtp_sec, true).await?;
    let (r, w) = tokio::io::split(tls);
    let mut s = Smtp { r: BufReader::new(r), w };
    // Przy STARTTLS powitanie było jeszcze przed szyfrowaniem.
    if c.net.smtp_sec == Sec::Tls && s.reply().await?.0 != 220 {
        return Err("Serwer SMTP nie odpowiedział poprawnie.".to_string());
    }
    let caps = s.expect("EHLO rustmail.local", &[250]).await?.to_ascii_uppercase();
    let b64 = |x: &[u8]| crate::compose::base64_encode(x);
    let login_err = |e: String| {
        let hint = p::known_servers(&c.email).map(|k| k.3).unwrap_or("Sprawdź login i hasło oraz czy konto pozwala na wysyłanie przez programy pocztowe.");
        format!("Logowanie do serwera SMTP nie powiodło się ({e}). {hint}")
    };
    let methods: Vec<&str> = caps.lines().filter_map(|l| l.trim().strip_prefix("AUTH").map(|r| r.trim_start_matches('='))).flat_map(str::split_whitespace).collect();
    if methods.contains(&"PLAIN") {
        s.expect(&format!("AUTH PLAIN {}", plain_token(c)), &[235]).await.map_err(login_err)?;
    } else if methods.contains(&"LOGIN") {
        s.expect("AUTH LOGIN", &[334]).await.map_err(login_err)?;
        s.expect(&b64(c.user().as_bytes()), &[334]).await.map_err(login_err)?;
        s.expect(&b64(c.password.as_bytes()), &[235]).await.map_err(login_err)?;
    } else {
        return Err("Serwer SMTP nie obsługuje logowania hasłem (PLAIN ani LOGIN).".to_string());
    }
    Ok(s)
}

pub(super) async fn smtp_send(c: &Creds, rcpts: &[String], data: &[u8]) -> Result<(), String> {
    let mut s = smtp_login(c).await?;
    s.expect(&format!("MAIL FROM:<{}>", safe_addr(&c.email)?), &[250]).await?;
    for a in rcpts {
        s.expect(&format!("RCPT TO:<{}>", safe_addr(a)?), &[250, 251]).await?;
    }
    s.expect("DATA", &[354]).await?;
    s.write(&p::dot_stuff(data)).await?;
    let (code, text) = s.reply().await?;
    if code != 250 {
        return Err(format!("Serwer SMTP nie przyjął wiadomości ({code}): {}", short(&text)));
    }
    s.quit().await;
    Ok(())
}

pub(super) async fn append_sent(conn: &mut Conn, folder: &str, raw: &[u8]) -> Result<(), String> {
    append_msg(conn, folder, "\\Seen", None, raw).await.map(|_| ())
}

/// Dopisuje wiadomość do folderu (`when` = data otrzymania, domyślnie teraz). Zwraca jej numer UID, jeśli serwer go poda (rozszerzenie UIDPLUS).
pub(super) async fn append_msg(conn: &mut Conn, folder: &str, flags: &str, when: Option<i64>, raw: &[u8]) -> Result<Option<u32>, String> {
    conn.n += 1;
    let tag = format!("A{:04}", conn.n);
    let date = when.map(|t| format!("\"{}\" ", p::append_date(t))).unwrap_or_default();
    conn.send(format!("{tag} APPEND {} ({flags}) {date}{{{}}}\r\n", p::quote(folder)?, raw.len()).as_bytes()).await?;
    let want = format!("{tag} ");
    loop {
        let r = conn.read_resp().await?;
        if r.head.starts_with('+') {
            break;
        }
        if r.head.starts_with(&want) {
            return Err(format!("Serwer odrzucił zapis do folderu: {}", short(r.head.strip_prefix(&want).unwrap_or(""))));
        }
    }
    let mut data = raw.to_vec();
    data.extend_from_slice(b"\r\n");
    conn.send(&data).await?;
    let r = conn.collect(&tag).await?;
    if r.ok {
        Ok(p::resp_uid(&r.text, "APPENDUID"))
    } else {
        Err(format!("Serwer odrzucił zapis do folderu: {}", short(&r.text)))
    }
}

// ---------- Wersje robocze (folder „Wersje robocze” na serwerze) ----------

pub(super) async fn drafts_folder(conn: &mut Conn) -> Result<String, String> {
    let folders = folders_of(conn).await?;
    folders.iter().find(|f| f.role == "drafts").map(|f| f.name.clone()).ok_or_else(|| "Nie znaleziono folderu Wersje robocze na serwerze.".to_string())
}

pub(super) async fn delete_uid(conn: &mut Conn, folder: &str, uid: u32) -> Result<(), String> {
    conn.select(folder).await?;
    conn.ok(&format!("UID STORE {uid} +FLAGS (\\Deleted)")).await?;
    let _ = conn.cmd(&format!("UID EXPUNGE {uid}")).await;
    Ok(())
}

/// Zapisuje wersję roboczą na serwerze (zastępując poprzednią, jeśli podano jej numer). Zwraca numer UID (0 = nieznany).
#[tauri::command]
pub async fn imap_save_draft(account: String, msg: crate::commands::OutgoingDto, old_uid: Option<u32>) -> Result<u32, String> {
    let creds = load(&account)?;
    let body = crate::commands::prepare(&msg, &creds.email, false)?;
    let token = format!("{}-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0), std::process::id());
    let mut raw = format!("X-RustMail-Draft: {token}\r\n").into_bytes();
    raw.extend_from_slice(&body);
    let mut conn = open(&creds).await?;
    let res = async {
        let folder = drafts_folder(&mut conn).await?;
        let mut uid = append_msg(&mut conn, &folder, "\\Draft \\Seen", None, &raw).await?;
        if uid.is_none() {
            // Serwer nie podał numeru – znajdujemy zapisaną wersję po własnym nagłówku.
            conn.select(&folder).await?;
            let r = conn.ok(&format!("UID SEARCH HEADER X-RustMail-Draft {}", p::quote(&token)?)).await?;
            for u in &r.untagged {
                if let Some(rest) = u.head.strip_prefix("* SEARCH") {
                    uid = rest.split_whitespace().filter_map(|x| x.parse::<u32>().ok()).max();
                }
            }
        }
        if let (Some(old), Some(new)) = (old_uid, uid) {
            if old != new && old > 0 {
                let _ = delete_uid(&mut conn, &folder, old).await;
            }
        }
        Ok(uid.unwrap_or(0))
    }
    .await;
    conn.bye().await;
    res
}

/// Usuwa wersję roboczą z serwera (po wysłaniu albo odrzuceniu).
#[tauri::command]
pub async fn imap_delete_draft(account: String, uid: u32) -> Result<(), String> {
    if uid == 0 {
        return Ok(());
    }
    let creds = load(&account)?;
    let mut conn = open(&creds).await?;
    let res = async {
        let folder = drafts_folder(&mut conn).await?;
        delete_uid(&mut conn, &folder, uid).await
    }
    .await;
    conn.bye().await;
    res
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendResult {
    pub warning: Option<String>,
}

/// Wysyła gotową wiadomość (zbudowaną przez `prepare`) i próbuje zapisać kopię w Wysłanych.
/// Odbiorcy są odczytywani z nagłówków To/Cc/Bcc, więc ta sama ścieżka obsługuje wysyłkę z kolejki.
pub(super) async fn send_raw(creds: &Creds, raw: &[u8]) -> Result<SendResult, String> {
    let mut rcpts = crate::compose::parse_recipients(&p::recipient_headers(raw))?;
    rcpts.sort();
    rcpts.dedup();
    if rcpts.is_empty() {
        return Err("Podaj co najmniej jednego odbiorcę.".to_string());
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let nonce: String = crate::net::random_urlsafe(12).chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let domain = creds.email.rsplit('@').next().unwrap_or("rustmail.local");
    let prepared = p::smtp_prepare(raw, &format!("{secs}.{nonce}@{domain}"), &p::rfc2822_date(secs));
    smtp_send(creds, &rcpts, &prepared).await?;
    if creds.is_google() {
        return Ok(SendResult { warning: None });
    }
    // Kopia w folderze Wysłane (serwery SMTP same jej nie zapisują). Niepowodzenie nie cofa wysłania.
    let warning = match save_copy(creds, &prepared).await {
        Ok(()) => None,
        Err(e) => Some(format!("Wiadomość wysłano, ale nie zapisano kopii w Wysłanych: {e}")),
    };
    Ok(SendResult { warning })
}

#[tauri::command]
pub async fn imap_send(account: String, msg: crate::commands::OutgoingDto) -> Result<SendResult, String> {
    let creds = load(&account)?;
    let raw = crate::commands::prepare(&msg, &creds.email, true)?;
    send_raw(&creds, &raw).await
}

// ---------- Kolejka „Do wysłania” (gdy nie ma połączenia z serwerem) ----------
// Kolejka leży w zaszyfrowanej bazie lokalnej (osobny klucz każdego konta).
// Do kolejki trafia tylko wiadomość, której wysyłka nie zaczęła się z powodu braku połączenia, i to dopiero po
// zgodzie użytkownika. Błąd po rozpoczęciu wysyłki nie jest ponawiany automatycznie (ryzyko dwukrotnego wysłania).

pub(crate) fn outbox_key(account: &str) -> String {
    format!("imap:{}", account.to_ascii_lowercase())
}

#[tauri::command]
pub async fn imap_outbox_queue(store: State<'_, Store>, account: String, msg: crate::commands::OutgoingDto) -> Result<i64, String> {
    let creds = load(&account)?;
    let raw = crate::commands::prepare(&msg, &creds.email, true)?;
    let subject: String = crate::compose::clean_header_value(&msg.subject).chars().take(200).collect();
    store.enqueue(
        &outbox_key(&account),
        &crate::commands::recipients_summary(&msg),
        &subject,
        msg.draft_id.as_deref().filter(|d| !d.is_empty()),
        &raw,
    )
}

#[tauri::command]
pub fn imap_schedule_message(
    store: State<'_, Store>,
    account: String,
    msg: crate::commands::OutgoingDto,
    send_at_ms: i64,
) -> Result<i64, String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    crate::later::check_time(send_at_ms, now)?;
    let creds = load(&account)?;
    let raw = crate::commands::prepare(&msg, &creds.email, true)?;
    let subject: String = crate::compose::clean_header_value(&msg.subject).chars().take(200).collect();
    store.sched_add(
        &outbox_key(&account),
        send_at_ms,
        &crate::commands::recipients_summary(&msg),
        &subject,
        msg.draft_id.as_deref().filter(|d| !d.is_empty()),
        &raw,
    )
}

#[tauri::command]
pub fn imap_outbox_list(store: State<'_, Store>, account: String) -> Result<Vec<OutboxItem>, String> {
    store.list_outbox(&outbox_key(&account))
}

#[tauri::command]
pub fn imap_outbox_retry(store: State<'_, Store>, account: String, id: i64) -> Result<(), String> {
    store.retry_outbox(&outbox_key(&account), id)
}

#[tauri::command]
pub fn imap_outbox_delete(store: State<'_, Store>, account: String, id: i64) -> Result<(), String> {
    store.delete_outbox(&outbox_key(&account), id)
}

/// Wysyła czekające wiadomości tego konta, od najstarszej. Brak połączenia przerywa pętlę (wiadomość wraca
/// do kolejki); inny błąd oznacza wiadomość jako nieudaną i nie jest ponawiany automatycznie.
#[tauri::command]
pub async fn imap_outbox_flush(store: State<'_, Store>, account: String) -> Result<crate::commands::FlushResult, String> {
    let key = outbox_key(&account);
    let mut out = crate::commands::FlushResult { sent: 0, failed: 0 };
    if store.list_outbox(&key)?.iter().all(|i| i.state != "queued") {
        return Ok(out);
    }
    let creds = load(&account)?;
    for _ in 0..60 {
        let Some(m) = store.claim_next(&key)? else { break };
        match send_raw(&creds, &m.raw).await {
            Ok(_) => {
                store.delete_outbox(&key, m.id)?;
                out.sent += 1;
                if let Some(uid) = m.draft_id.as_deref().and_then(|d| d.parse::<u32>().ok()) {
                    let _ = imap_delete_draft(account.clone(), uid).await;
                }
            }
            Err(e) if p::is_connect_error(&e) => {
                store.set_outbox_state(&key, m.id, "queued", None)?;
                break;
            }
            Err(e) => {
                store.set_outbox_state(&key, m.id, "failed", Some(&e))?;
                out.failed += 1;
            }
        }
    }
    Ok(out)
}

pub(super) async fn save_copy(creds: &Creds, raw: &[u8]) -> Result<(), String> {
    let mut conn = open(creds).await?;
    let res = async {
        let folders = folders_of(&mut conn).await?;
        let sent = folders.iter().find(|f| f.role == "sent").ok_or("Nie znaleziono folderu Wysłane.")?;
        append_sent(&mut conn, &sent.name, raw).await
    }
    .await;
    conn.bye().await;
    res
}

// ---------- IMAP IDLE: natychmiastowe zgłoszenia nowej poczty ----------
//
// Dla wskazanych kont utrzymujemy jedno połączenie w trybie IDLE na skrzynce odbiorczej. Serwer sam zgłasza
// nową wiadomość, a interfejs dostaje zdarzenie `imap-new` z adresem konta i od razu sprawdza pocztę zwykłą
// drogą (reguły, filtr spamu, powiadomienia). To tylko sygnał – nic nie jest tu pobierane ani zapisywane.
// Interfejs decyduje, które konta mają IDLE (np. tylko aktywne, gdy okno jest otwarte – jak przy sprawdzaniu).
// Serwer bez IDLE po prostu zostaje przy sprawdzaniu co minutę.
