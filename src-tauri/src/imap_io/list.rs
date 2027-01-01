//! Listy wiadomości: strony folderu, kopie offline, znane nagłówki, wyszukiwanie i liczniki.

use super::*;

pub(super) const OFF_FOLDERS: &str = "#foldery";

/// Zapamiętuje wynik, gdy tryb offline jest włączony.
pub(super) fn off_save<T: Serialize>(store: &Store, account: &str, what: &str, v: &T) {
    if store.enabled() {
        if let Ok(j) = serde_json::to_string(v) {
            let _ = store.off_put(account, what, &j);
        }
    }
}

/// Zapamiętany wynik – tylko przy braku połączenia i włączonym trybie offline.
pub(super) fn off_load<T: serde::de::DeserializeOwned>(store: &Store, account: &str, what: &str, err: &str) -> Option<T> {
    if !p::is_connect_error(err) || !store.enabled() {
        return None;
    }
    serde_json::from_str(&store.off_get(account, what)?).ok()
}

#[tauri::command]
pub async fn imap_folders(store: State<'_, Store>, account: String) -> Result<Vec<Folder>, String> {
    let creds = load(&account)?;
    let res = async {
        let mut conn = open(&creds).await?;
        let res = list_folders(&mut conn).await;
        conn.bye().await;
        res
    }
    .await;
    match res {
        Ok(f) => {
            off_save(&store, &account, OFF_FOLDERS, &f);
            Ok(f)
        }
        Err(e) => off_load(&store, &account, OFF_FOLDERS, &e).ok_or(e),
    }
}

/// Zakłada folder na serwerze (albo zwraca istniejący o tej nazwie).
#[tauri::command]
pub async fn imap_folder_create(account: String, name: String) -> Result<Folder, String> {
    let name: String = name.chars().map(|c| if c.is_control() || "/\\.*%".contains(c) { ' ' } else { c }).collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > 60 {
        return Err("Nazwa folderu musi mieć od 1 do 60 znaków.".to_string());
    }
    let creds = load(&account)?;
    let mut conn = open(&creds).await?;
    let res = make_folder(&mut conn, &name).await;
    conn.bye().await;
    res
}

pub(super) async fn make_folder(conn: &mut Conn, name: &str) -> Result<Folder, String> {
    let same = |f: &&Folder| f.label.rsplit(['/', '.']).next().unwrap_or("").to_lowercase() == name.to_lowercase();
    if let Some(f) = list_folders(conn).await?.iter().find(same) {
        return Ok(f.clone());
    }
    let enc = p::mutf7_encode(name);
    // Część serwerów trzyma wszystkie foldery pod skrzynką odbiorczą.
    let mut made = enc.clone();
    if let Err(e) = conn.ok(&format!("CREATE {}", p::quote(&made)?)).await {
        made = format!("INBOX.{enc}");
        conn.ok(&format!("CREATE {}", p::quote(&made)?)).await.map_err(|_| e)?;
    }
    let _ = conn.cmd(&format!("SUBSCRIBE {}", p::quote(&made)?)).await;
    list_folders(conn).await?.iter().find(same).cloned().ok_or_else(|| "Serwer nie utworzył folderu.".to_string())
}

/// Import z pliku: dopisuje wiadomość do folderu z jej oryginalną datą, jako przeczytaną.
#[tauri::command]
pub async fn imap_import(account: String, folder: String, data_base64: String) -> Result<(), String> {
    use base64::Engine as _;
    let raw = base64::engine::general_purpose::STANDARD.decode(data_base64.trim()).map_err(|_| "Niepoprawne dane wiadomości.".to_string())?;
    let (h, _) = mailparse::parse_headers(&raw).map_err(|e| format!("To nie jest wiadomość e-mail: {e}"))?;
    if h.get_first_value("From").is_none() && h.get_first_value("Subject").is_none() {
        return Err("To nie jest wiadomość e-mail.".to_string());
    }
    let when = h.get_first_value("Date").and_then(|d| mailparse::dateparse(&d).ok()).filter(|s| *s > 0);
    let creds = load(&account)?;
    let mut conn = open(&creds).await?;
    let res = append_msg(&mut conn, &folder, "\\Seen", when, &raw).await;
    conn.bye().await;
    res.map(|_| ())
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub uid: u32,
    pub from: String,
    pub subject: String,
    pub date_ms: i64,
    pub unread: bool,
    pub starred: bool,
    /// Klucz rozmowy: identyfikator pierwszej wiadomości wątku (z References / In-Reply-To),
    /// a bez tych nagłówków – temat bez „Re:”, „Odp:”, „Fwd:”. Wiadomości z tym samym kluczem to jedna rozmowa.
    pub thread_key: String,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub rows: Vec<Row>,
    pub next: Option<u32>,
    pub total: u32,
    /// Lista z pamięci tego urządzenia, bo nie ma połączenia (tryb offline).
    #[serde(default)]
    pub offline: bool,
    /// UIDVALIDITY folderu w chwili pobrania.
    #[serde(default)]
    pub validity: u32,
}

pub(super) fn clip(s: String, max: usize) -> String {
    s.chars().filter(|c| !c.is_control() || *c == ' ').take(max).collect()
}

pub(super) fn date_ms(v: Option<String>) -> i64 {
    v.and_then(|d| mailparse::dateparse(&d).ok()).map(|s| s * 1000).unwrap_or(0)
}

#[tauri::command]
pub async fn imap_list(store: State<'_, Store>, account: String, folder: String, offset: u32) -> Result<Page, String> {
    let creds = load(&account)?;
    let res = async {
        let mut conn = open(&creds).await?;
        let res = list_inner(&mut conn, &folder, offset).await;
        conn.bye().await;
        res
    }
    .await;
    let mut page = match res {
        Ok(p) => {
            if offset == 0 {
                save_page(&store, &account, &folder, &p);
            }
            p
        }
        Err(e) if offset == 0 => off_page(&store, &account, &folder, &e).ok_or(e)?,
        Err(e) => return Err(e),
    };
    hide_snoozed(&store, &account, &folder, &mut page);
    Ok(page)
}

/// Zapamiętuje pierwszą stronę folderu. Gdy serwer przenumerował wiadomości, stare kopie treści przestają
/// pasować do numerów, więc są usuwane.
pub(super) fn save_page(store: &Store, account: &str, folder: &str, p: &Page) {
    let known = validities().lock().ok().and_then(|mut v| v.insert((account.to_string(), folder.to_string()), p.validity));
    let before = known.or_else(|| store.enabled().then(|| store.off_get(account, folder)).flatten().and_then(|j| serde_json::from_str::<Page>(&j).ok()).map(|o| o.validity));
    if before.is_some_and(|b| b != 0 && p.validity != 0 && b != p.validity) {
        ram().lock().map(|mut r| r.retain(|m| m.account != account || m.folder != folder)).ok();
        let _ = store.mail_purge_folder(account, folder);
    }
    off_save(store, account, folder, p);
}

pub(super) type Validities = std::collections::HashMap<(String, String), u32>;
pub(super) fn validities() -> &'static std::sync::Mutex<Validities> {
    static V: std::sync::OnceLock<std::sync::Mutex<Validities>> = std::sync::OnceLock::new();
    V.get_or_init(Default::default)
}

/// Ostatnio widziana lista folderu, bez pytania serwera – do pokazania, zanim przyjdzie aktualna.
/// Działa tylko przy włączonym zapisywaniu wiadomości na urządzeniu.
#[tauri::command]
pub fn imap_list_cached(store: State<'_, Store>, account: String, folder: String) -> Option<Page> {
    if !store.enabled() {
        return None;
    }
    let mut page = Page { next: None, ..serde_json::from_str::<Page>(&store.off_get(&account, &folder)?).ok()? };
    hide_snoozed(&store, &account, &folder, &mut page);
    Some(page)
}

pub(super) fn off_page(store: &Store, account: &str, folder: &str, err: &str) -> Option<Page> {
    off_load::<Page>(store, account, folder, err).map(|p| Page { next: None, offline: true, ..p })
}

/// Odłożone wiadomości są ukryte do swojej pory.
pub(super) fn hide_snoozed(store: &Store, account: &str, folder: &str, page: &mut Page) {
    let hidden = store.imap_snooze_hidden(&account.to_ascii_lowercase(), folder);
    if !hidden.is_empty() {
        page.rows.retain(|r| !hidden.contains(&r.uid));
    }
}

#[derive(Serialize)]
pub struct Start {
    pub folders: Vec<Folder>,
    /// Folder, z którego jest lista (skrzynka odbiorcza, a bez niej pierwszy).
    pub folder: String,
    pub page: Page,
    pub counts: Vec<Count>,
}

/// Wszystko, czego potrzebuje pierwszy ekran, w jednym połączeniu z serwerem (foldery, lista, liczniki).
#[tauri::command]
pub async fn imap_start(store: State<'_, Store>, account: String) -> Result<Start, String> {
    let creds = load(&account)?;
    let inbox_of = |folders: &[Folder]| folders.iter().find(|f| f.role == "inbox").or(folders.first()).map(|f| f.name.clone()).unwrap_or_default();
    let res = async {
        let mut conn = open(&creds).await?;
        let res = async {
            let folders = list_folders(&mut conn).await?;
            let folder = inbox_of(&folders);
            let page = if folder.is_empty() { Page::default() } else { list_inner(&mut conn, &folder, 0).await? };
            let counts = counts_of(&mut conn, &folders).await.unwrap_or_default();
            Ok::<Start, String>(Start { folders, folder, page, counts })
        }
        .await;
        conn.bye().await;
        res
    }
    .await;
    let mut s = match res {
        Ok(s) => {
            off_save(&store, &account, OFF_FOLDERS, &s.folders);
            save_page(&store, &account, &s.folder, &s.page);
            s
        }
        Err(e) => {
            let folders: Vec<Folder> = off_load(&store, &account, OFF_FOLDERS, &e).ok_or_else(|| e.clone())?;
            let folder = inbox_of(&folders);
            let page = off_page(&store, &account, &folder, &e).ok_or(e)?;
            Start { folders, folder, page, counts: Vec::new() }
        }
    };
    hide_snoozed(&store, &account, &s.folder, &mut s.page);
    Ok(s)
}

// ---------- Nagłówki, które już znamy ----------

/// Nagłówki wiadomości jednego folderu z tej sesji (tylko w pamięci programu). Nadawca, temat i data wiadomości
/// o danym numerze nigdy się nie zmieniają, dopóki serwer nie przenumeruje folderu (UIDVALIDITY), więc przy
/// odświeżaniu wystarczy pytać o same oznaczenia (przeczytana, gwiazdka), a nagłówki pobierać tylko dla nowych.
#[derive(Default)]
pub(super) struct Heads {
    pub(super) validity: u32,
    pub(super) rows: std::collections::BTreeMap<u32, Row>,
}
pub(super) type HeadMap = std::collections::HashMap<(String, String), Heads>;
pub(super) const HEADS_PER_FOLDER: usize = 400;
pub(super) const HEADS_FOLDERS: usize = 30;

pub(super) fn heads() -> &'static std::sync::Mutex<HeadMap> {
    static H: std::sync::OnceLock<std::sync::Mutex<HeadMap>> = std::sync::OnceLock::new();
    H.get_or_init(Default::default)
}

pub(super) fn heads_put(conn: &Conn, rows: &[Row]) {
    if conn.key.is_empty() || conn.validity == 0 {
        return;
    }
    let Ok(mut all) = heads().lock() else { return };
    let key = (conn.key.clone(), conn.folder.clone());
    if all.len() >= HEADS_FOLDERS && !all.contains_key(&key) {
        all.clear();
    }
    let h = all.entry(key).or_default();
    if h.validity != conn.validity {
        *h = Heads { validity: conn.validity, ..Default::default() };
    }
    h.rows.extend(rows.iter().map(|r| (r.uid, r.clone())));
    // Najstarsze numery wypadają pierwsze.
    while h.rows.len() > HEADS_PER_FOLDER {
        h.rows.pop_first();
    }
}

/// Znane wiersze bieżącego folderu; `None`, gdy nic o nim nie wiadomo.
pub(super) fn heads_of(conn: &Conn) -> Option<std::collections::BTreeMap<u32, Row>> {
    let all = heads().lock().ok()?;
    let h = all.get(&(conn.key.clone(), conn.folder.clone()))?;
    (conn.validity != 0 && h.validity == conn.validity && !h.rows.is_empty()).then(|| h.rows.clone())
}

/// Przeniesione wiadomości: ich kopie pod starymi numerami są już bezużyteczne.
pub(super) fn forget_moved(store: &Store, account: &str, folder: &str, uids: &[u32]) {
    if let Ok(mut h) = heads().lock() {
        if let Some(h) = h.get_mut(&(account.to_string(), folder.to_string())) {
            h.rows.retain(|u, _| !uids.contains(u));
        }
    }
    ram().lock().map(|mut r| r.retain(|m| m.account != account || m.folder != folder || !uids.contains(&m.uid))).ok();
    let _ = store.mail_drop(account, folder, uids);
}

/// Wiersze pierwszej strony: oznaczenia zawsze świeże z serwera, nagłówki tylko dla nieznanych wiadomości.
pub(super) async fn refresh_rows(conn: &mut Conn, prefix: &str) -> Result<Vec<Row>, String> {
    let Some(mut known) = heads_of(conn) else { return fetch_rows(conn, prefix).await };
    let r = conn.ok(&format!("{prefix} (UID FLAGS)")).await?;
    let mut now: Vec<(u32, bool, bool)> = Vec::new();
    for info in r.untagged.iter().filter_map(|u| p::parse_fetch(&u.head)) {
        let has = |f: &str| info.flags.iter().any(|x| x.eq_ignore_ascii_case(f));
        if let (Some(uid), false) = (info.uid, has("\\Deleted")) {
            now.push((uid, !has("\\Seen"), has("\\Flagged")));
        }
    }
    let missing: Vec<u32> = now.iter().map(|x| x.0).filter(|u| !known.contains_key(u)).collect();
    if !missing.is_empty() {
        for row in fetch_rows(conn, &format!("UID FETCH {}", p::uid_set(&missing))).await? {
            known.insert(row.uid, row);
        }
    }
    let mut rows: Vec<Row> = now
        .into_iter()
        .filter_map(|(uid, unread, starred)| known.remove(&uid).map(|r| Row { unread, starred, ..r }))
        .collect();
    rows.sort_by(|a, b| b.uid.cmp(&a.uid));
    heads_put(conn, &rows);
    Ok(rows)
}

pub(super) async fn fetch_rows(conn: &mut Conn, prefix: &str) -> Result<Vec<Row>, String> {
    let r = conn
        .ok(&format!("{prefix} (UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT DATE MESSAGE-ID IN-REPLY-TO REFERENCES)])"))
        .await?;
    let mut rows: Vec<Row> = Vec::new();
    for u in &r.untagged {
        let Some(info) = p::parse_fetch(&u.head) else { continue };
        let Some(uid) = info.uid else { continue };
        if info.flags.iter().any(|f| f.eq_ignore_ascii_case("\\Deleted")) {
            continue;
        }
        let hdr = u.lits.first().map(|b| b.as_slice()).unwrap_or(&[]);
        let (h, _) = mailparse::parse_headers(hdr).unwrap_or((Vec::new(), 0));
        let subject = clip(h.get_first_value("Subject").unwrap_or_default(), 200);
        let thread_key = p::thread_key(
            h.get_first_value("References").as_deref(),
            h.get_first_value("In-Reply-To").as_deref(),
            h.get_first_value("Message-ID").as_deref(),
            &subject,
        );
        rows.push(Row {
            uid,
            from: clip(h.get_first_value("From").unwrap_or_default(), 120),
            thread_key,
            subject,
            date_ms: date_ms(h.get_first_value("Date")),
            unread: !info.flags.iter().any(|f| f.eq_ignore_ascii_case("\\Seen")),
            starred: info.flags.iter().any(|f| f.eq_ignore_ascii_case("\\Flagged")),
        });
    }
    rows.sort_by(|a, b| b.uid.cmp(&a.uid));
    heads_put(conn, &rows);
    Ok(rows)
}

pub(super) async fn list_inner(conn: &mut Conn, folder: &str, offset: u32) -> Result<Page, String> {
    let total = conn.select(folder).await?;
    if total == 0 || offset >= total {
        return Ok(Page { total, validity: conn.validity, ..Default::default() });
    }
    let hi = total - offset;
    let lo = hi.saturating_sub(PAGE - 1).max(1);
    let set = format!("FETCH {lo}:{hi}");
    let rows = if offset == 0 { refresh_rows(conn, &set).await? } else { fetch_rows(conn, &set).await? };
    let next = if lo > 1 { Some(offset + PAGE) } else { None };
    Ok(Page { rows, next, total, offline: false, validity: conn.validity })
}

/// Nagłówki Od/Do/DW ostatnich wiadomości z folderu (do książki adresów). Flag nie zmienia (PEEK).
pub(super) async fn harvest_folder(conn: &mut Conn, folder: &str, count: u32) -> Result<Vec<(String, String, String)>, String> {
    let total = conn.select(folder).await?;
    if total == 0 {
        return Ok(Vec::new());
    }
    let lo = total.saturating_sub(count.saturating_sub(1)).max(1);
    let r = conn.ok(&format!("FETCH {lo}:{total} (BODY.PEEK[HEADER.FIELDS (FROM TO CC)])")).await?;
    let mut out = Vec::new();
    for u in &r.untagged {
        let Some(hdr) = u.lits.first() else { continue };
        let (h, _) = mailparse::parse_headers(hdr).unwrap_or((Vec::new(), 0));
        out.push((
            h.get_first_value("From").unwrap_or_default(),
            h.get_first_value("To").unwrap_or_default(),
            h.get_first_value("Cc").unwrap_or_default(),
        ));
    }
    Ok(out)
}

/// Skrzynka odbiorcza i wysłane konta IMAP: (rola folderu, nagłówki Od/Do/DW). Błąd jednego folderu nie przerywa reszty.
pub async fn harvest_account(account: &str, count: u32) -> Result<Vec<(String, (String, String, String))>, String> {
    let creds = load(account)?;
    let mut conn = open(&creds).await?;
    let mut out = Vec::new();
    let folders = folders_of(&mut conn).await.unwrap_or_default();
    for f in folders.iter().filter(|f| f.role == "inbox" || f.role == "sent") {
        if let Ok(v) = harvest_folder(&mut conn, &f.name, count).await {
            out.extend(v.into_iter().map(|h| (f.role.clone(), h)));
        }
    }
    conn.bye().await;
    Ok(out)
}

/// Trafienia znane bez pytania serwera: z listy tej sesji i – przy włączonym trybie offline – z zapisanych wiadomości.
/// Pokazują się od razu; potem zastępują je pełne wyniki z serwera. Warunki typu `od:` i cudzysłów zna tylko serwer.
#[tauri::command]
pub async fn imap_search_cached(store: State<'_, Store>, account: String, folder: String, query: String) -> Result<Vec<Row>, String> {
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_string).collect();
    if words.is_empty() || words.len() > 12 || query.contains([':', '"']) {
        return Ok(Vec::new());
    }
    let hit = |r: &Row| {
        let t = format!("{} {}", r.subject, r.from).to_lowercase();
        words.iter().all(|w| t.contains(w.as_str()))
    };
    let mut found: std::collections::BTreeMap<u32, Row> = Default::default();
    if store.enabled() {
        let saved = store.mail_search(&account, &folder, &query)?;
        found.extend(saved.iter().filter_map(|j| serde_json::from_str::<Row>(j).ok()).map(|r| (r.uid, r)));
        let page = store.off_get(&account, &folder).and_then(|j| serde_json::from_str::<Page>(&j).ok()).unwrap_or_default();
        found.extend(page.rows.into_iter().filter(|r| hit(r)).map(|r| (r.uid, r)));
    }
    // Lista z tej sesji ma najświeższe oznaczenia, więc jest na końcu.
    if let Some(h) = heads().lock().ok().as_ref().and_then(|h| h.get(&(account, folder))) {
        found.extend(h.rows.values().filter(|r| hit(r)).map(|r| (r.uid, r.clone())));
    }
    let mut rows: Vec<Row> = found.into_values().collect();
    rows.sort_by(|a, b| b.date_ms.cmp(&a.date_ms));
    rows.truncate(50);
    Ok(rows)
}

#[tauri::command]
pub async fn imap_search(store: State<'_, Store>, account: String, folder: String, query: String) -> Result<Page, String> {
    let creds = load(&account)?;
    let res = async {
        let mut conn = open(&creds).await?;
        let res = search_inner(&mut conn, &folder, &query).await;
        conn.bye().await;
        res
    }
    .await;
    match res {
        // Bez połączenia: szukanie w wiadomościach zapisanych na tym urządzeniu.
        Err(e) if p::is_connect_error(&e) && store.enabled() => {
            let rows: Vec<Row> = store.mail_search(&account, &folder, &query)?.iter().filter_map(|j| serde_json::from_str(j).ok()).collect();
            Ok(Page { total: rows.len() as u32, rows, next: None, offline: true, validity: 0 })
        }
        other => other,
    }
}

pub(super) async fn search_inner(conn: &mut Conn, folder: &str, query: &str) -> Result<Page, String> {
    let q = query.trim();
    if q.chars().count() > 300 {
        return Err("Wpisz krótszą frazę.".to_string());
    }
    let parts = p::search_parts(q)?;
    conn.select(folder).await?;
    let prefix = if p::search_needs_utf8(&parts) { "UID SEARCH CHARSET UTF-8 " } else { "UID SEARCH " };
    let r = conn.ok_parts(prefix, &parts).await?;
    let mut uids: Vec<u32> = Vec::new();
    for u in &r.untagged {
        if let Some(rest) = u.head.strip_prefix("* SEARCH") {
            uids.extend(rest.split_whitespace().filter_map(|x| x.parse::<u32>().ok()));
        }
    }
    uids.sort_unstable_by(|a, b| b.cmp(a));
    uids.truncate(50);
    if uids.is_empty() {
        return Ok(Page::default());
    }
    let set = uids.iter().map(|u| u.to_string()).collect::<Vec<_>>().join(",");
    let rows = fetch_rows(conn, &format!("UID FETCH {set}")).await?;
    let total = rows.len() as u32;
    Ok(Page { rows, total, ..Default::default() })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Count {
    pub name: String,
    pub unseen: u32,
}

/// Liczba nieprzeczytanych w Odebranych i w Spamie.
#[tauri::command]
pub async fn imap_counts(account: String) -> Result<Vec<Count>, String> {
    let creds = load(&account)?;
    let mut conn = open(&creds).await?;
    let res = counts_inner(&mut conn).await;
    conn.bye().await;
    res
}

pub(super) async fn counts_inner(conn: &mut Conn) -> Result<Vec<Count>, String> {
    let folders = folders_of(conn).await?;
    counts_of(conn, &folders).await
}

pub(super) async fn counts_of(conn: &mut Conn, folders: &[Folder]) -> Result<Vec<Count>, String> {
    let mut out = Vec::new();
    for f in folders.iter().filter(|f| f.role == "inbox" || f.role == "spam") {
        let Ok(r) = conn.ok(&format!("STATUS {} (UNSEEN)", p::quote(&f.name)?)).await else { continue };
        for u in &r.untagged {
            if let Some(pos) = u.head.find("UNSEEN ") {
                let n: String = u.head[pos + 7..].chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(unseen) = n.parse() {
                    out.push(Count { name: f.name.clone(), unseen });
                }
            }
        }
    }
    Ok(out)
}
