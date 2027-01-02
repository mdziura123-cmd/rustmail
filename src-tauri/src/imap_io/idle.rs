//! Natychmiastowe zgłoszenia nowej poczty (IMAP IDLE) i odczyt dla procesu w tle na telefonie.

use super::*;

pub(super) fn idle_wanted() -> &'static std::sync::Mutex<Vec<String>> {
    static W: std::sync::OnceLock<std::sync::Mutex<Vec<String>>> = std::sync::OnceLock::new();
    W.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}
pub(super) fn idle_changed() -> &'static tokio::sync::Notify {
    static N: tokio::sync::Notify = tokio::sync::Notify::const_new();
    &N
}
/// Konta, które w tej chwili mają działające połączenie IDLE.
pub(super) static IDLE_ON: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub(super) fn idle_active(account: &str) -> bool {
    IDLE_ON.lock().is_ok_and(|v| v.iter().any(|a| a == account))
}

/// Wpis na liście `IDLE_ON`; znika razem z sesją, także po błędzie albo przerwaniu.
pub(super) struct IdleMark(pub(super) String);

impl IdleMark {
    pub(super) fn new(account: &str) -> IdleMark {
        if let Ok(mut v) = IDLE_ON.lock() {
            v.push(account.to_string());
        }
        IdleMark(account.to_string())
    }
}

impl Drop for IdleMark {
    fn drop(&mut self) {
        if let Ok(mut v) = IDLE_ON.lock() {
            if let Some(i) = v.iter().position(|a| *a == self.0) {
                v.swap_remove(i);
            }
        }
    }
}

pub(super) static IDLE_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Ustawia konta, dla których działa IDLE (pusta lista wyłącza). Pierwsze wywołanie uruchamia nadzorcę.
#[tauri::command]
pub fn imap_idle_set(app: tauri::AppHandle, accounts: Vec<String>) {
    let known: Vec<String> = all().map(|v| v.into_iter().map(|c| c.email).collect()).unwrap_or_default();
    let mut want: Vec<String> = accounts.into_iter().filter(|a| known.contains(a)).collect();
    want.sort();
    want.dedup();
    if let Ok(mut w) = idle_wanted().lock() {
        *w = want;
    }
    idle_changed().notify_one();
    if !IDLE_STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        tauri::async_runtime::spawn(idle_supervisor(app));
    }
}

pub(super) async fn idle_supervisor(app: tauri::AppHandle) {
    let mut running: std::collections::HashMap<String, tauri::async_runtime::JoinHandle<()>> = std::collections::HashMap::new();
    loop {
        let want: Vec<String> = idle_wanted().lock().map(|w| w.clone()).unwrap_or_default();
        running.retain(|a, h| {
            if want.contains(a) {
                true
            } else {
                h.abort();
                false
            }
        });
        for a in &want {
            if !running.contains_key(a) {
                running.insert(a.clone(), tauri::async_runtime::spawn(idle_account(app.clone(), a.clone())));
            }
        }
        // Bez zegara: nadzorca budzi się tylko po zmianie listy kont.
        idle_changed().notified().await;
    }
}

/// Pętla jednego konta: po błędzie łączy się ponownie z rosnącym odstępem (30 s … 15 min).
pub(super) async fn idle_account(app: tauri::AppHandle, account: String) {
    let mut wait = Duration::from_secs(30);
    loop {
        match idle_session(&app, &account).await {
            Ok(false) => return, // serwer nie obsługuje IDLE – zostaje zwykłe sprawdzanie co minutę
            Ok(true) => wait = Duration::from_secs(30),
            Err(_) => {}
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(Duration::from_secs(15 * 60));
    }
}

/// Jedna sesja IDLE (do ok. 2 godzin, potem świeże połączenie). `Ok(false)` = serwer nie ma IDLE.
pub(super) async fn idle_session(app: &tauri::AppHandle, account: &str) -> Result<bool, String> {
    use tauri::Emitter;
    let creds = load(account)?;
    let mut conn = open(&creds).await?;
    let caps = conn.ok("CAPABILITY").await?;
    if !caps.untagged.iter().any(|u| p::has_capability(&u.head, "IDLE")) {
        conn.bye().await;
        return Ok(false);
    }
    let folders = list_folders(&mut conn).await?;
    let inbox = folders.iter().find(|f| f.role == "inbox").map(|f| f.name.clone()).unwrap_or_else(|| "INBOX".to_string());
    conn.select(&inbox).await?;
    let _on = IdleMark::new(account);
    // RFC 2177 zaleca odnawianie IDLE co najwyżej co 29 minut.
    for _ in 0..4 {
        if conn.idle_wait(Duration::from_secs(25 * 60)).await? {
            let _ = app.emit("imap-new", account.to_string());
            // Krótka przerwa, żeby seria wiadomości dała jedno sprawdzenie.
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    }
    conn.bye().await;
    Ok(true)
}

// ---------- Proces w tle na telefonie (bgcheck.rs): tylko odczyt ----------

/// Liczba wiadomości w skrzynce przy ostatnim sprawdzeniu – wykrywa pocztę, która przyszła między
/// sprawdzeniem a rozpoczęciem IDLE.
pub(super) fn bg_totals() -> &'static std::sync::Mutex<std::collections::HashMap<String, u32>> {
    static T: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, u32>>> = std::sync::OnceLock::new();
    T.get_or_init(Default::default)
}

/// Połączenie z wybraną skrzynką odbiorczą, używane ponownie: nowe logowanie (TLS, hasło, foldery) kosztuje
/// najwięcej transferu i baterii.
pub(super) struct BgConn {
    pub(super) conn: Conn,
    pub(super) inbox: String,
    pub(super) idle: bool,
}

pub(super) fn bg_pool() -> &'static std::sync::Mutex<std::collections::HashMap<String, BgConn>> {
    static P: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, BgConn>>> = std::sync::OnceLock::new();
    P.get_or_init(Default::default)
}

pub(super) fn bg_take(account: &str) -> Option<BgConn> {
    bg_pool().lock().ok()?.remove(account)
}

pub(super) fn bg_put(account: &str, c: BgConn) {
    if let Ok(mut p) = bg_pool().lock() {
        p.insert(account.to_string(), c);
    }
}

/// Zapomina otwarte połączenia (po zmianie sieci są już martwe).
pub fn bg_forget() {
    if let Ok(mut p) = bg_pool().lock() {
        p.clear();
    }
}

/// Zamyka połączenia z pożegnaniem (koniec stałej pracy w tle).
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub async fn bg_close() {
    let list: Vec<BgConn> = bg_pool().lock().map(|mut p| p.drain().map(|(_, c)| c).collect()).unwrap_or_default();
    for mut c in list {
        let _ = tokio::time::timeout(Duration::from_secs(3), c.conn.cmd("LOGOUT")).await;
    }
}

pub(super) async fn bg_connect(account: &str) -> Result<BgConn, String> {
    let creds = load(account)?;
    let mut conn = open(&creds).await?;
    let caps = conn.ok("CAPABILITY").await?;
    let idle = caps.untagged.iter().any(|u| p::has_capability(&u.head, "IDLE"));
    let folders = list_folders(&mut conn).await?;
    let inbox = folders.iter().find(|f| f.role == "inbox").map(|f| f.name.clone()).unwrap_or_else(|| "INBOX".to_string());
    Ok(BgConn { conn, inbox, idle })
}

pub(super) fn bg_seen_total(account: &str, total: u32) -> Option<u32> {
    bg_totals().lock().ok().and_then(|mut t| t.insert(account.to_string(), total))
}

/// Pierwsza strona skrzynki odbiorczej i – gdy `count` – liczba wszystkich nieprzeczytanych.
pub async fn bg_inbox(account: &str, count: bool) -> Result<(Vec<Row>, Option<u32>), String> {
    let mut unseen = None;
    let page = {
        let reused = match bg_take(account) {
            Some(mut c) => list_inner(&mut c.conn, &c.inbox, 0).await.ok().map(|p| (c, p)),
            None => None,
        };
        // Zapamiętane połączenie mogło paść w międzyczasie – wtedy jedno nowe.
        let (mut c, page) = match reused {
            Some(x) => x,
            None => {
                let mut c = bg_connect(account).await?;
                let page = list_inner(&mut c.conn, &c.inbox, 0).await?;
                (c, page)
            }
        };
        if count {
            unseen = unseen_count(&mut c.conn).await;
        }
        bg_put(account, c);
        page
    };
    bg_seen_total(account, page.total);
    Ok((page.rows, unseen))
}

/// Liczba nieprzeczytanych w otwartym folderze. `None`, gdy serwer nie odpowiedział (widżet zachowuje poprzednią).
pub(super) async fn unseen_count(conn: &mut Conn) -> Option<u32> {
    let r = conn.ok("UID SEARCH UNSEEN UNDELETED").await.ok()?;
    Some(r.untagged.iter().filter_map(|u| u.head.strip_prefix("* SEARCH")).map(|t| t.split_whitespace().filter(|x| x.parse::<u32>().is_ok()).count() as u32).sum())
}

/// Czeka na zgłoszenie nowej poczty (IDLE). `Ok(true)` = coś przyszło, `Ok(false)` = minął czas albo przyszedł `stop`.
pub async fn bg_idle(account: &str, max: Duration, stop: tokio::sync::watch::Receiver<bool>) -> Result<bool, String> {
    let started = tokio::time::Instant::now();
    let mut reused = bg_take(account);
    loop {
        let old = reused.is_some();
        let (mut c, missed) = match reused.take() {
            Some(c) => (c, false),
            None => {
                let mut c = bg_connect(account).await?;
                let total = c.conn.select(&c.inbox).await?;
                // Więcej wiadomości niż przy ostatnim sprawdzeniu: coś przyszło, gdy nie było połączenia.
                let missed = bg_seen_total(account, total).is_some_and(|b| total > b);
                (c, missed)
            }
        };
        if !c.idle {
            c.conn.bye().await;
            return Err("Serwer nie obsługuje IDLE.".to_string());
        }
        if missed {
            bg_put(account, c);
            return Ok(true);
        }
        let since = tokio::time::Instant::now();
        match c.conn.idle_until(max.saturating_sub(started.elapsed()), Some(stop.clone())).await {
            Ok(news) => {
                bg_put(account, c);
                return Ok(news);
            }
            // Serwer zamknął działające połączenie (zwykłe po dłuższej ciszy) – łączymy się od nowa bez czekania.
            Err(_) if (old || since.elapsed() > Duration::from_secs(60)) && !*stop.borrow() => {}
            Err(e) => return Err(e),
        }
    }
}
