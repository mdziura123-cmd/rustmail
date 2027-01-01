//! Przenoszenie i oznaczanie wiadomości, spam od jednego nadawcy.

use super::*;

/// Jedna akcja na jednej wiadomości (powiadomienia, odkładanie).
#[tauri::command]
pub async fn imap_act(store: State<'_, Store>, account: String, folder: String, uid: u32, action: String) -> Result<ActOut, String> {
    imap_act_many(store, account, folder, vec![uid], action).await
}

/// Ta sama akcja na wielu wiadomościach: kilka poleceń dla całości zamiast kilku dla każdej wiadomości.
#[tauri::command]
pub async fn imap_act_many(store: State<'_, Store>, account: String, folder: String, uids: Vec<u32>, action: String) -> Result<ActOut, String> {
    check_uids(&uids)?;
    let creds = load(&account)?;
    let mut conn = open(&creds).await?;
    let res = act_inner(&mut conn, &folder, &uids, &action).await;
    conn.bye().await;
    if matches!(&res, Ok(o) if o.folder.is_some()) {
        forget_moved(&store, &account, &folder, &uids);
    }
    res
}

/// Najwięcej wiadomości w jednej akcji i w jednym poleceniu do serwera.
pub(super) const ACT_MAX: usize = 1000;
pub(super) const ACT_CHUNK: usize = 200;

pub(super) fn check_uids(uids: &[u32]) -> Result<(), String> {
    if uids.is_empty() || uids.contains(&0) {
        return Err("Niepoprawny numer wiadomości.".to_string());
    }
    if uids.len() > ACT_MAX {
        return Err(format!("Zaznaczono za dużo wiadomości (najwięcej {ACT_MAX} naraz)."));
    }
    Ok(())
}

/// Gdzie trafiły wiadomości po przeniesieniu (do cofnięcia).
#[derive(Serialize, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ActOut {
    pub folder: Option<String>,
    /// Pary (stary, nowy numer). Puste, gdy serwer nie podał nowych numerów.
    pub uids: Vec<(u32, u32)>,
}

/// Przenosi wiadomości: najpierw kopia, dopiero po jej powodzeniu usunięcie oryginałów – nic nie zginie po drodze.
/// Serwer kopiuje cały zbiór albo nic, więc błąd oznacza, że ta paczka została na miejscu.
pub(super) async fn move_msgs(conn: &mut Conn, folder: &str, uids: &[u32], target: &str) -> Result<Vec<(u32, u32)>, String> {
    conn.select(folder).await?;
    let mut out = Vec::new();
    for part in uids.chunks(ACT_CHUNK) {
        let set = p::uid_set(part);
        let r = conn.ok(&format!("UID COPY {set} {}", p::quote(target)?)).await?;
        out.extend(p::copy_uids(&r.text));
        conn.ok(&format!("UID STORE {set} +FLAGS.SILENT (\\Deleted)")).await?;
        let _ = conn.cmd(&format!("UID EXPUNGE {set}")).await;
    }
    Ok(out)
}

/// Przenosi wiadomości do wskazanego folderu (przeciąganie, cofnięcie usunięcia).
#[tauri::command]
pub async fn imap_move(store: State<'_, Store>, account: String, folder: String, uids: Vec<u32>, target: String) -> Result<ActOut, String> {
    check_uids(&uids)?;
    let creds = load(&account)?;
    let mut conn = open(&creds).await?;
    let res = move_msgs(&mut conn, &folder, &uids, &target).await;
    conn.bye().await;
    let out = ActOut { uids: res?, folder: Some(target) };
    forget_moved(&store, &account, &folder, &uids);
    Ok(out)
}

pub(super) async fn act_inner(conn: &mut Conn, folder: &str, uids: &[u32], action: &str) -> Result<ActOut, String> {
    let flag = match action {
        "read" => Some("+FLAGS.SILENT (\\Seen)"),
        "unread" => Some("-FLAGS.SILENT (\\Seen)"),
        "star" => Some("+FLAGS.SILENT (\\Flagged)"),
        "unstar" => Some("-FLAGS.SILENT (\\Flagged)"),
        _ => None,
    };
    if let Some(f) = flag {
        conn.select(folder).await?;
        for part in uids.chunks(ACT_CHUNK) {
            conn.ok(&format!("UID STORE {} {f}", p::uid_set(part))).await?;
        }
        return Ok(ActOut::default());
    }
    let (name_pl, here_msg) = match action {
        "trash" => ("Kosz", "Ta wiadomość już jest w koszu."),
        "spam" => ("Spam", "Ta wiadomość już jest w Spamie."),
        "archive" => ("Archiwum", "Ta wiadomość już jest w archiwum."),
        "inbox" => ("Odebrane", "Ta wiadomość już jest w Odebranych."),
        _ => return Err("Nieznana akcja.".to_string()),
    };
    let folders = folders_of(conn).await?;
    if folders.iter().any(|f| f.name == folder && f.role == action) {
        return Err(here_msg.to_string());
    }
    let target = folders.iter().find(|f| f.role == action).ok_or_else(|| format!("Nie znaleziono folderu: {name_pl}."))?.name.clone();
    match move_msgs(conn, folder, uids, &target).await {
        Ok(uids) => Ok(ActOut { folder: Some(target), uids }),
        Err(e) => {
            // Folder mógł zmienić nazwę – następnym razem pytamy serwer o aktualną listę.
            forget_folders(&conn.key);
            Err(e)
        }
    }
}

// ---------- Spam i blokada nadawcy ----------

/// Najwięcej wiadomości IMAP przenoszonych naraz.
pub(super) const SENDER_SPAM_CAP: usize = 500;

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SenderSpamOut {
    /// Ile wiadomości od nadawcy znaleziono poza Spamem, Koszem, Wysłanymi i Roboczymi.
    pub found: usize,
    pub moved: usize,
    /// Prawda, gdy wiadomości jest więcej niż limit jednego przeniesienia.
    pub more: bool,
}

/// „Spam i zablokuj nadawcę” dla konta IMAP. Z `apply = false` tylko liczy (do potwierdzenia).
/// Z `apply = true` przenosi do Spamu i dopisuje nadawcę do listy zablokowanych.
#[tauri::command]
pub async fn imap_sender_spam(app: tauri::AppHandle, account: String, email: String, apply: bool) -> Result<SenderSpamOut, String> {
    let e = email.trim().to_lowercase();
    if !crate::contacts::valid_email(&e) {
        return Err("Niepoprawny adres nadawcy.".to_string());
    }
    if e.eq_ignore_ascii_case(account.trim()) {
        return Err("To Twój własny adres – nie można go zablokować.".to_string());
    }
    let creds = load(&account)?;
    let mut conn = open(&creds).await?;
    let res = sender_spam_inner(&mut conn, &e, apply).await;
    conn.bye().await;
    let out = res?;
    if apply {
        crate::commands::add_sender_rule(app, "blocked".to_string(), e)?;
    }
    Ok(out)
}

pub(super) async fn sender_spam_inner(conn: &mut Conn, email: &str, apply: bool) -> Result<SenderSpamOut, String> {
    let folders = folders_of(conn).await?;
    let target = folders.iter().find(|f| f.role == "spam").map(|f| f.name.clone()).ok_or("Nie znaleziono folderu Spam.")?;
    let mut hits: Vec<(String, u32)> = Vec::new();
    for f in folders.iter().filter(|f| !["spam", "trash", "sent", "drafts"].contains(&f.role.as_str())) {
        if conn.select(&f.name).await.is_err() {
            continue;
        }
        let Ok(r) = conn.ok(&format!("UID SEARCH FROM {}", p::quote(email)?)).await else { continue };
        for u in &r.untagged {
            if let Some(rest) = u.head.strip_prefix("* SEARCH") {
                hits.extend(rest.split_whitespace().filter_map(|x| x.parse::<u32>().ok()).map(|uid| (f.name.clone(), uid)));
            }
        }
    }
    let mut out = SenderSpamOut { found: hits.len(), moved: 0, more: hits.len() > SENDER_SPAM_CAP };
    if apply {
        hits.truncate(SENDER_SPAM_CAP);
        for part in hits.chunk_by(|a, b| a.0 == b.0) {
            let uids: Vec<u32> = part.iter().map(|h| h.1).collect();
            if move_msgs(conn, &part[0].0, &uids, &target).await.is_ok() {
                out.moved += uids.len();
            }
        }
    }
    Ok(out)
}
