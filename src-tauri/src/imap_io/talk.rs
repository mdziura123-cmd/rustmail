//! Rozmowa w dymkach: treść pozostałych wiadomości wątku, razem z Twoimi odpowiedziami z folderu „Wysłane”.

use super::*;

/// Najwięcej wiadomości rozmowy pobieranych z jednego folderu (najnowsze).
const TALK_MAX: usize = 15;

#[derive(Serialize)]
pub struct TalkItem {
    pub folder: String,
    /// Wiadomość leży w „Wysłanych”. Sam adres nadawcy nie wystarcza, bo można go podrobić.
    pub mine: bool,
    /// `None` = wiadomość jest za duża albo podpisana w całości; zobaczysz ją po otwarciu.
    pub msg: Option<Msg>,
    pub uid: u32,
    pub from: String,
    pub date_ms: i64,
}

/// Pozostałe wiadomości rozmowy. Niczego nie oznacza jako przeczytane i nie pobiera dużych załączników.
/// `uids` to wiadomości z tego samego folderu (znane z listy), a z drugiej strony rozmowy (Wysłane, a dla Wysłanych –
/// Odebrane) wiadomości są szukane po identyfikatorze wątku. Bez połączenia zwraca to, co jest na urządzeniu.
#[tauri::command]
pub async fn imap_talk(
    app: tauri::AppHandle, store: State<'_, Store>, account: String, folder: String, uids: Vec<u32>, message_id: String, references: String,
) -> Result<Vec<TalkItem>, String> {
    let mut uids: Vec<u32> = uids.into_iter().filter(|u| *u > 0).collect();
    uids.sort_unstable_by(|a, b| b.cmp(a));
    uids.truncate(TALK_MAX);
    let creds = load(&account)?;
    let res = async {
        let mut conn = open(&creds).await?;
        let res = talk_inner(&mut conn, &creds, &folder, &uids, &message_id, &references, &|f, u| copy_of(&store, &account, f, u)).await;
        conn.bye().await;
        res
    }
    .await;
    let mut out = match res {
        Ok(v) => v,
        Err(e) if p::is_connect_error(&e) => uids.iter().filter_map(|u| copy_of(&store, &account, &folder, *u)).map(|m| item(&folder, false, m)).collect(),
        Err(e) => return Err(e),
    };
    for it in &mut out {
        let Some(m) = &mut it.msg else { continue };
        keep_copy(&store, &account, &it.folder, m);
        if !it.mine {
            judge(&app, &account, &it.folder, m);
        }
        // Dymek pokazuje tekst; HTML jest potrzebny tylko wtedy, gdy wiadomość nie ma wersji tekstowej.
        if !m.text.trim().is_empty() {
            m.html = String::new();
        }
    }
    trim_memory();
    Ok(out)
}

fn item(folder: &str, mine: bool, m: Msg) -> TalkItem {
    TalkItem { folder: folder.to_string(), mine, uid: m.uid, from: m.from.clone(), date_ms: m.date_ms, msg: Some(m) }
}

/// Kopia z tego urządzenia, o ile ma zapisany wynik weryfikacji nadawcy (bez niego nie da się ocenić ryzyka).
fn copy_of(store: &Store, account: &str, folder: &str, uid: u32) -> Option<Msg> {
    let json = ram_get(account, folder, uid).or_else(|| store.enabled().then(|| store.mail_get(account, folder, uid)).flatten())?;
    serde_json::from_str::<Msg>(&json).ok().filter(|m| m.uid == uid && m.checks.is_some())
}

pub(super) async fn talk_inner(
    conn: &mut Conn, creds: &Creds, folder: &str, uids: &[u32], message_id: &str, references: &str, copy: &(dyn Fn(&str, u32) -> Option<Msg> + Sync),
) -> Result<Vec<TalkItem>, String> {
    let folders = folders_of(conn).await?;
    let role = folders.iter().find(|f| f.name == folder).map(|f| f.role.clone()).unwrap_or_default();
    let mut out = Vec::new();
    for uid in uids {
        if let Some(m) = one(conn, creds, folder, *uid, copy).await? {
            out.push(item(folder, role == "sent", m));
        }
    }
    let other = match role.as_str() {
        "sent" => "inbox",
        "trash" | "spam" | "drafts" => return Ok(out),
        _ => "sent",
    };
    let Some(other) = folders.iter().find(|f| f.role == other).map(|f| f.name.clone()) else { return Ok(out) };
    // Brak wyników albo serwer bez takiego wyszukiwania nie przeszkadza w pokazaniu reszty rozmowy.
    for row in far_side(conn, &other, message_id, references).await.unwrap_or_default() {
        let msg = one(conn, creds, &other, row.uid, copy).await?;
        out.push(TalkItem { folder: other.clone(), mine: role != "sent", uid: row.uid, from: row.from, date_ms: row.date_ms, msg });
    }
    Ok(out)
}

async fn one(conn: &mut Conn, creds: &Creds, folder: &str, uid: u32, copy: &(dyn Fn(&str, u32) -> Option<Msg> + Sync)) -> Result<Option<Msg>, String> {
    match copy(folder, uid) {
        Some(m) => Ok(Some(m)),
        None => match prefetch_inner(conn, creds, folder, uid).await {
            // Usunięta w międzyczasie albo nietypowa wiadomość nie psuje reszty rozmowy.
            Err(e) if p::is_connect_error(&e) => Err(e),
            r => Ok(r.ok().flatten()),
        },
    }
}

/// Wiadomości tego samego wątku w drugim folderze, od najnowszej.
async fn far_side(conn: &mut Conn, folder: &str, message_id: &str, references: &str) -> Result<Vec<Row>, String> {
    let key = p::thread_key(Some(references), None, Some(message_id), "");
    let Some(root) = key.strip_prefix("id:") else { return Ok(Vec::new()) };
    let root = p::quote(root)?;
    conn.select(folder).await?;
    let r = conn.ok(&format!("UID SEARCH OR HEADER REFERENCES {root} OR HEADER IN-REPLY-TO {root} HEADER MESSAGE-ID {root}")).await?;
    let mut uids: Vec<u32> = r.untagged.iter().filter_map(|u| u.head.strip_prefix("* SEARCH")).flat_map(|t| t.split_whitespace().filter_map(|x| x.parse().ok()).collect::<Vec<_>>()).collect();
    uids.sort_unstable_by(|a, b| b.cmp(a));
    uids.truncate(TALK_MAX);
    if uids.is_empty() {
        return Ok(Vec::new());
    }
    // Serwer szuka fragmentu tekstu, więc zostają tylko wiadomości o dokładnie tym samym wątku.
    Ok(fetch_rows(conn, &format!("UID FETCH {}", p::uid_set(&uids))).await?.into_iter().filter(|r| r.thread_key == key).collect())
}
