//! Sprawdzanie poczty: filtr spamu, reguły, autoodpowiedź i powiadomienia.

use super::*;

/// Nagłówki wiadomości potrzebne autoodpowiedzi (nazwy małymi literami); folder musi być wybrany.
pub(super) async fn reply_headers(conn: &mut Conn, uid: u32) -> Result<Vec<(String, String)>, String> {
    let r = conn
        .ok(&format!("UID FETCH {uid} (BODY.PEEK[HEADER.FIELDS (FROM REPLY-TO SUBJECT MESSAGE-ID REFERENCES AUTO-SUBMITTED PRECEDENCE LIST-ID LIST-UNSUBSCRIBE X-AUTO-RESPONSE-SUPPRESS)])"))
        .await?;
    let hdr = r.untagged.iter().find_map(|u| u.lits.first()).map(|b| b.as_slice()).unwrap_or(&[]);
    let (h, _) = mailparse::parse_headers(hdr).map_err(|e| e.to_string())?;
    Ok(h.iter().map(|x| (x.get_key().to_ascii_lowercase(), x.get_value())).collect())
}

// ---------- Sprawdzanie poczty w tle: filtr spamu i powiadomienia ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PollOut {
    pub moved: usize,
    pub notified: usize,
    /// Ile nowych wiadomości doszło od poprzedniego sprawdzenia (do dźwięku).
    pub new_count: usize,
    /// Ile nieprzeczytanych jest w Odebranych (na pierwszej stronie listy) po filtrze spamu.
    pub unread: usize,
    /// Serwer sam zgłasza nową pocztę tego konta, więc wystarczy rzadsze sprawdzanie.
    pub idle: bool,
}

/// Sprawdzenie jednego konta: filtr spamu na nieprzeczytanych z Odebranych, potem powiadomienie o nowych.
/// Przy pierwszym sprawdzeniu po starcie niczego nie ogłasza.
#[tauri::command]
pub async fn imap_poll(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    spam: tauri::State<'_, SpamState>,
    seen: tauri::State<'_, notify::ImapSeen>,
    account: String,
    notify_enabled: bool,
    show_content: bool,
) -> Result<PollOut, String> {
    let creds = load(&account)?;
    let mut conn = open(&creds).await?;
    let res = poll_inner(&mut conn, &app, &state, &spam, &seen, &account, notify_enabled, show_content).await;
    conn.bye().await;
    res
}

pub(super) fn spam_key(account: &str, uid: u32) -> String {
    format!("imap:{account}:{uid}")
}

pub(super) fn cand(account: &str, folder: &str, r: &Row, detail: Option<spam_io::ImapDetail>) -> ImapCand {
    ImapCand {
        key: spam_key(account, r.uid),
        account: account.to_string(),
        folder: folder.to_string(),
        uid: r.uid,
        from: r.from.clone(),
        subject: r.subject.clone(),
        starred: r.starred,
        detail,
    }
}

#[derive(Serialize, Default)]
pub struct ScanOutcome {
    pub moved: usize,
    pub flagged: usize,
    pub checked: usize,
    pub notes: Vec<String>,
}

/// Najwięcej wiadomości na konto, których treść pobiera ręczne sprawdzenie skrzynki (ochrona przed długim pobieraniem).
pub(super) const SCAN_PREVIEWS: usize = 40;

/// Ręczne sprawdzenie filtrem spamu: do 100 ostatnich wiadomości z Odebranych każdego konta, także przeczytanych.
#[tauri::command]
pub async fn spam_scan_now(app: tauri::AppHandle, state: State<'_, AppState>, spam: State<'_, SpamState>) -> Result<ScanOutcome, String> {
    let mut out = ScanOutcome::default();
    for creds in all()? {
        let mut conn = match open(&creds).await {
            Ok(c) => c,
            Err(e) => {
                out.notes.push(format!("{}: {e}", creds.email));
                continue;
            }
        };
        if let Err(e) = scan_account(&mut conn, &app, &state, &spam, &creds.email, &mut out).await {
            out.notes.push(format!("{}: {e}", creds.email));
        }
        conn.bye().await;
    }
    Ok(out)
}

pub(super) async fn scan_account(conn: &mut Conn, app: &tauri::AppHandle, state: &AppState, spam: &SpamState, account: &str, out: &mut ScanOutcome) -> Result<(), String> {
    let inbox = role_folder(conn, "inbox").await?;
    let mut budget = SCAN_PREVIEWS;
    let mut offset = 0;
    for _ in 0..4 {
        let page = list_inner(conn, &inbox, offset).await?;
        let mut cands = Vec::new();
        for r in page.rows.iter().filter(|r| !spam_io::imap_seen(app, spam, &spam_key(account, r.uid))) {
            if budget == 0 {
                break;
            }
            let mut detail = None;
            if !r.starred {
                budget -= 1;
                detail = fetch_preview(conn, &inbox, r.uid, PREVIEW_BYTES).await.ok();
            }
            cands.push(cand(account, &inbox, r, detail));
        }
        out.checked += cands.len();
        let (verdicts, flagged) = spam_io::evaluate_imap(app, spam, &state.http, &cands).await;
        out.flagged += flagged;
        let moved = verdicts.len() as u32;
        for v in verdicts {
            let c = &cands[v.idx];
            match act_inner(conn, &inbox, &[c.uid], "spam").await {
                Ok(to) => {
                    spam_io::imap_moved(app, spam, c, &v.reason, to.folder.as_deref().unwrap_or(""), to.uids.first().map_or(0, |u| u.1));
                    out.moved += 1;
                }
                Err(e) => out.notes.push(format!("Nie udało się przenieść wiadomości: {e}")),
            }
        }
        match page.next {
            // Przeniesione wiadomości skróciły listę, więc następna strona zaczyna się wcześniej.
            Some(n) if budget > 0 => offset = n.saturating_sub(moved),
            _ => break,
        }
    }
    Ok(())
}

pub(super) async fn role_folder(conn: &mut Conn, role: &str) -> Result<String, String> {
    let name = folders_of(conn).await?.into_iter().find(|f| f.role == role).map(|f| f.name);
    name.ok_or_else(|| format!("Nie znaleziono folderu: {}.", if role == "spam" { "Spam" } else { "Odebrane" }))
}

#[derive(Serialize)]
pub struct Learned {
    pub spam: usize,
    pub ham: usize,
}

/// Uczy filtr na własnej poczcie: do 50 ostatnich wiadomości ze Spamu i do 50 przeczytanych z Odebranych każdego konta.
/// Treść służy tylko do policzenia słów na tym urządzeniu.
#[tauri::command]
pub async fn spam_bootstrap(app: tauri::AppHandle, spam: State<'_, SpamState>) -> Result<Learned, String> {
    let (mut bad, mut good, mut last_err) = (Vec::new(), Vec::new(), None);
    for creds in all()? {
        let res = async {
            let mut conn = open(&creds).await?;
            for role in ["spam", "inbox"] {
                let Ok(folder) = role_folder(&mut conn, role).await else { continue };
                for offset in [0, PAGE] {
                    let Ok(page) = list_inner(&mut conn, &folder, offset).await else { break };
                    for r in page.rows.iter().filter(|r| role == "spam" || !r.unread) {
                        let text = fetch_preview(&mut conn, &folder, r.uid, 12_000).await.map(|d| d.text).unwrap_or_default();
                        let item = spam_io::TrainItem {
                            id: format!("i{}{}{folder}", r.uid, creds.email).chars().filter(|c| c.is_ascii_alphanumeric()).take(64).collect(),
                            subject: r.subject.clone(),
                            snippet: text.chars().take(400).collect(),
                            participants: r.from.clone(),
                        };
                        if role == "spam" { bad.push(item) } else { good.push(item) }
                    }
                    if page.next.is_none() {
                        break;
                    }
                }
            }
            conn.bye().await;
            Ok::<(), String>(())
        }
        .await;
        last_err = res.err().or(last_err);
    }
    if let (true, Some(e)) = (bad.is_empty() && good.is_empty(), last_err) {
        return Err(e);
    }
    spam_io::learn(&app, &spam, &bad, &good).await;
    Ok(Learned { spam: bad.len(), ham: good.len() })
}

/// Decyzja użytkownika z dziennika filtra: `is_spam` przenosi do Spamu, inaczej wiadomość wraca do Odebranych
/// (albo zostaje, jeśli tam jest). Filtr uczy się tej decyzji.
#[tauri::command]
pub async fn spam_decide(app: tauri::AppHandle, spam: State<'_, SpamState>, id: String, is_spam: bool) -> Result<(), String> {
    let e = spam_io::open_entry(&app, &id)?;
    if is_spam || e.action == "moved" {
        let creds = load(&e.account)?;
        let mut conn = open(&creds).await?;
        let res = act_inner(&mut conn, &e.folder, &[e.uid], if is_spam { "spam" } else { "inbox" }).await;
        conn.bye().await;
        res?;
    }
    spam_io::decided(&app, &spam, &e, is_spam);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn poll_inner(
    conn: &mut Conn,
    app: &tauri::AppHandle,
    state: &AppState,
    spam: &SpamState,
    seen: &notify::ImapSeen,
    account: &str,
    notify_enabled: bool,
    show_content: bool,
) -> Result<PollOut, String> {
    let folders = folders_of(conn).await?;
    let inbox = folders.iter().find(|f| f.role == "inbox").map(|f| f.name.clone()).unwrap_or_else(|| "INBOX".to_string());
    let page = list_inner(conn, &inbox, 0).await?;
    let unread: Vec<&Row> = page.rows.iter().filter(|r| r.unread).collect();
    // Oceniamy tylko wiadomości, których jeszcze nie oceniono. Dla każdej pobieramy początek treści
    // (do lokalnej oceny filtra); najwyżej PREVIEWS_PER_POLL na jedno sprawdzenie, reszta przy następnym.
    let filter_on = spam_io::imap_filter_active(app);
    let mut cand_rows: Vec<&Row> = Vec::new();
    let mut cands: Vec<ImapCand> = Vec::new();
    let mut previews = 0usize;
    for r in unread.iter().copied() {
        if filter_on && spam_io::imap_seen(app, spam, &spam_key(account, r.uid)) {
            continue;
        }
        let mut detail = None;
        if filter_on && !r.starred {
            if previews >= PREVIEWS_PER_POLL {
                continue;
            }
            previews += 1;
            detail = fetch_preview(conn, &inbox, r.uid, PREVIEW_BYTES).await.ok();
        }
        cand_rows.push(r);
        cands.push(cand(account, &inbox, r, detail));
    }
    let verdicts = spam_io::evaluate_imap(app, spam, &state.http, &cands).await.0;
    let mut moved_uids: Vec<u32> = Vec::new();
    // Nowe wiadomości od zablokowanych nadawców trafiają od razu do Spamu (bez względu na ustawienia filtra).
    if let Ok((_, block)) = spam_io::filters_data(app) {
        for r in unread.iter().copied() {
            if block.is_blocked(&p::bare_addr(&r.from).to_ascii_lowercase()) && act_inner(conn, &inbox, &[r.uid], "spam").await.is_ok() {
                moved_uids.push(r.uid);
            }
        }
    }
    for v in &verdicts {
        let uid = cand_rows[v.idx].uid;
        if moved_uids.contains(&uid) {
            continue;
        }
        if let Ok(to) = act_inner(conn, &inbox, &[uid], "spam").await {
            spam_io::imap_moved(app, spam, &cands[v.idx], &v.reason, to.folder.as_deref().unwrap_or(""), to.uids.first().map_or(0, |u| u.1));
            moved_uids.push(uid);
        }
    }
    let remaining: Vec<&&Row> = unread.iter().filter(|r| !moved_uids.contains(&r.uid)).collect();
    let ids: Vec<String> = remaining.iter().map(|r| r.uid.to_string()).collect();
    let new_ids = match seen.0.lock() {
        Ok(mut m) => notify::diff_new(m.entry(account.to_string()).or_insert(None), &ids),
        Err(_) => Vec::new(),
    };
    let mut notified = 0usize;
    let new_count = new_ids.len();
    // Reguły automatyczne działają na nowych wiadomościach; przeczytane lub zarchiwizowane nie powiadamiają.
    let mut silenced: Vec<u32> = Vec::new();
    {
        use tauri::Manager as _;
        let store = app.state::<Store>();
        let rules = store.rules_list().unwrap_or_default();
        if !rules.is_empty() {
            for r in remaining.iter().filter(|r| new_ids.contains(&r.uid.to_string())) {
                for a in crate::rules::actions_for(&rules, &r.from, &r.subject) {
                    if let Some(level) = crate::rules::flag_level(a) {
                        let _ = store.prio_set(&format!("i:{account}:{inbox}:{}", r.uid), level);
                    } else if act_inner(conn, &inbox, &[r.uid], a).await.is_ok() {
                        silenced.push(r.uid);
                    }
                }
            }
        }
    }
    // Wyciszone rozmowy (po temacie) nie powiadamiają.
    let muted: Vec<String> = {
        use tauri::Manager as _;
        let keys: Vec<String> = remaining
            .iter()
            .filter(|r| new_ids.contains(&r.uid.to_string()))
            .filter_map(|r| crate::commands::mute_key(account, &r.subject))
            .collect();
        app.state::<Store>().muted_of(&keys).unwrap_or_default()
    };
    let is_muted = |subject: &str| crate::commands::mute_key(account, subject).map_or(false, |k| muted.contains(&k));
    // Autoodpowiedź na nowe wiadomości w Odebranych (bez przeniesionych przez filtr i reguły).
    {
        use tauri::Manager as _;
        let store = app.state::<Store>();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        if !new_ids.is_empty() && crate::autoreply::load(&store).active(account, now) {
            let fresh: Vec<u32> = remaining
                .iter()
                .filter(|r| new_ids.contains(&r.uid.to_string()) && !silenced.contains(&r.uid))
                .map(|r| r.uid)
                .take(crate::autoreply::MAX_PER_POLL)
                .collect();
            if !fresh.is_empty() && conn.select(&inbox).await.is_ok() {
                for uid in fresh {
                    let Ok(headers) = reply_headers(conn, uid).await else { continue };
                    let Some(dto) = crate::autoreply::plan(&store, account, account, &headers) else { continue };
                    let _ = imap_send(account.to_string(), dto).await;
                }
            }
        }
    }
    // Telefon: część wiadomości mógł już ogłosić proces w tle.
    let tell = crate::bgcheck::for_app(&format!("i:{account}"), &ids, &new_ids);
    if notify_enabled && !tell.is_empty() {
        let shown: Vec<&&&Row> = remaining
            .iter()
            .filter(|r| tell.contains(&r.uid.to_string()) && !silenced.contains(&r.uid) && !is_muted(r.subject.as_str()))
            .collect();
        let names: Vec<String> = shown.iter().map(|r| notify::sender_name(&r.from)).collect();
        let items: Vec<notify::Item> =
            shown.iter().zip(&names).map(|(r, n)| notify::Item { sender: n, subject: &r.subject, risky: false }).collect();
        if let Some((title, body)) = notify::build_text(&items, show_content) {
            let quick = match shown.as_slice() {
                [r] => Some(notify::Quick { account: account.to_string(), folder: inbox.clone(), uid: r.uid }),
                _ => None,
            };
            notify::send_click(app, &title, &body, format!("i:{account}"), quick);
            notified = items.len();
        }
    }
    Ok(PollOut { moved: moved_uids.len(), notified, new_count, unread: remaining.len(), idle: idle_active(account) })
}

// ---------- Wysyłanie (SMTP, zawsze szyfrowane) ----------
