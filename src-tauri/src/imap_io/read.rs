//! Otwieranie wiadomości: pobieranie bez załączników, kopie w pamięci i w bazie, potwierdzanie kopii.

use super::*;

/// Mniejsze wiadomości szybciej pobrać w całości niż pytać o ich budowę.
pub(super) const WHOLE_MAX: usize = 120_000;

/// Rozmiar i części wiadomości. `None` = trzeba pobrać całość (mała, podpisana, zaszyfrowana albo nietypowa).
pub(super) async fn structure(conn: &mut Conn, uid: u32) -> Option<(Vec<String>, Vec<Leaf>)> {
    let r = conn.cmd(&format!("UID FETCH {uid} (UID FLAGS RFC822.SIZE BODYSTRUCTURE)")).await.ok().filter(|r| r.ok)?;
    let items = r.untagged.iter().filter_map(|u| body::fetch_items(&u.head, &u.lits)).find(|i| i.iter().any(|(k, _)| k == "BODYSTRUCTURE"))?;
    let get = |name: &str| items.iter().find(|(k, _)| k == name).map(|(_, v)| v);
    if get("RFC822.SIZE")?.size()? <= WHOLE_MAX {
        return None;
    }
    Some((get("FLAGS")?.words(), body::leaves(get("BODYSTRUCTURE")?)?))
}

/// Wskazane fragmenty wiadomości (np. `HEADER`, `1.MIME`, `2`) w tej samej kolejności. `None`, gdy czegoś brakuje.
pub(super) async fn sections(conn: &mut Conn, uid: u32, names: &[String]) -> Option<Vec<Vec<u8>>> {
    let list = names.iter().map(|n| format!("BODY.PEEK[{n}]")).collect::<Vec<_>>().join(" ");
    let r = conn.cmd(&format!("UID FETCH {uid} ({list})")).await.ok().filter(|r| r.ok)?;
    let mut got: std::collections::HashMap<String, Vec<u8>> = std::collections::HashMap::new();
    for u in &r.untagged {
        for (k, v) in body::fetch_items(&u.head, &u.lits).into_iter().flatten() {
            got.insert(k, v.bytes());
        }
    }
    names.iter().map(|n| got.remove(&format!("BODY[{n}]"))).collect()
}

pub(super) struct Fetched {
    pub(super) flags: Vec<String>,
    pub(super) header: Vec<u8>,
    pub(super) text: String,
    pub(super) html: String,
    pub(super) atts: Vec<Att>,
}

/// Nagłówki, treść i spis załączników bez pobierania samych załączników.
pub(super) async fn fetch_light(conn: &mut Conn, uid: u32) -> Option<Fetched> {
    const TEXT_MAX: usize = 4 * 1024 * 1024;
    let (flags, parts) = structure(conn, uid).await?;
    let is_text = |l: &Leaf| l.mime == "text/plain" || l.mime == "text/html";
    let bodies: Vec<String> = parts.iter().filter(|l| is_text(l) && !l.named && l.size <= TEXT_MAX).take(6).map(|l| l.path.clone()).collect();
    let mut names = vec!["HEADER".to_string()];
    names.extend(parts.iter().map(|l| format!("{}.MIME", l.path)));
    names.extend(bodies.iter().cloned());
    let mut got = sections(conn, uid, &names).await?.into_iter();
    let header = got.next()?;
    let heads: Vec<Vec<u8>> = got.by_ref().take(parts.len()).collect();
    let mut have: std::collections::HashMap<String, Vec<u8>> = bodies.into_iter().zip(got).collect();
    let mut f = Fetched { flags, header, text: String::new(), html: String::new(), atts: Vec::new() };
    for (leaf, head) in parts.iter().zip(heads) {
        // Te same zasady co w `walk`, tylko treść dokładamy do nagłówków części.
        let (name, mime) = {
            let m = mailparse::parse_mail(&head).ok()?;
            (att_name(&m), m.ctype.mimetype.to_ascii_lowercase())
        };
        if let Some(n) = name {
            f.atts.push(Att { id: f.atts.len().to_string(), name: clip(n, 150), mime, size: leaf.size });
            continue;
        }
        let slot = match mime.as_str() {
            "text/plain" if f.text.is_empty() => &mut f.text,
            "text/html" if f.html.is_empty() => &mut f.html,
            _ => continue,
        };
        let b = match have.remove(&leaf.path) {
            Some(b) => b,
            None => sections(conn, uid, std::slice::from_ref(&leaf.path)).await?.remove(0),
        };
        *slot = mailparse::parse_mail(&[head, b].concat()).ok()?.get_body().unwrap_or_default();
    }
    Some(f)
}

pub(super) async fn fetch_whole(conn: &mut Conn, uid: u32) -> Result<Fetched, String> {
    let r = conn.ok(&format!("UID FETCH {uid} (FLAGS BODY.PEEK[])")).await?;
    let (flags, raw) = r
        .untagged
        .iter()
        .find_map(|u| p::parse_fetch(&u.head).zip(u.lits.first()))
        .ok_or("Nie znaleziono wiadomości (mogła zostać usunięta).")?;
    let mail = mailparse::parse_mail(raw).map_err(|e| format!("Nie udało się odczytać wiadomości: {e}"))?;
    let mut f = Fetched { flags: flags.flags, header: Vec::new(), text: String::new(), html: String::new(), atts: Vec::new() };
    walk(&mail, &mut f.text, &mut f.html, &mut f.atts);
    f.header = raw[..mailparse::parse_headers(raw).map(|(_, n)| n).unwrap_or(raw.len())].to_vec();
    Ok(f)
}

/// Po dużej wiadomości lub załączniku oddaje systemowi zwolnioną pamięć (Linux z glibc; Android robi to sam).
pub(crate) fn trim_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: funkcja glibc bez wymagań wobec wywołującego.
        unsafe {
            malloc_trim(0);
        }
    }
}

/// Źródło wiadomości (nagłówki i całość) – bez oznaczania jako przeczytanej.
#[tauri::command]
pub async fn imap_source(account: String, folder: String, uid: u32) -> Result<crate::mailinfo::Source, String> {
    Ok(crate::mailinfo::source_of(&raw_message(&account, &folder, uid).await?))
}

// ---------- Kopie otwieranych wiadomości ----------

/// Wiadomość trzymana w pamięci programu (nie na dysku) – żeby wracanie do niej nie wymagało ponownego pobierania.
pub(super) struct RamMail {
    pub(super) account: String,
    pub(super) folder: String,
    pub(super) uid: u32,
    pub(super) json: String,
}
pub(super) const RAM_MAX: usize = 4 * 1024 * 1024;
pub(super) const RAM_ONE: usize = 1024 * 1024;

pub(super) fn ram() -> &'static std::sync::Mutex<std::collections::VecDeque<RamMail>> {
    static R: std::sync::Mutex<std::collections::VecDeque<RamMail>> = std::sync::Mutex::new(std::collections::VecDeque::new());
    &R
}

pub(super) fn ram_put(account: &str, folder: &str, uid: u32, json: &str) {
    let Ok(mut r) = ram().lock() else { return };
    r.retain(|m| m.uid != uid || m.account != account || m.folder != folder);
    if json.len() > RAM_ONE {
        return;
    }
    r.push_back(RamMail { account: account.into(), folder: folder.into(), uid, json: json.into() });
    while r.iter().map(|m| m.json.len()).sum::<usize>() > RAM_MAX {
        r.pop_front();
    }
}

pub(super) fn ram_get(account: &str, folder: &str, uid: u32) -> Option<String> {
    ram().lock().ok()?.iter().find(|m| m.uid == uid && m.account == account && m.folder == folder).map(|m| m.json.clone())
}

/// Ocena ryzyka i „fałszywy alarm” – zawsze według aktualnych list nadawców, także dla kopii.
pub(super) fn judge(app: &tauri::AppHandle, account: &str, folder: &str, m: &mut Msg) {
    if let Ok((safe, rules)) = spam_io::filters_data(app) {
        m.safe_key = safe_key(account, folder, m.uid, &m.message_id);
        m.dismissed = safe.contains(&m.safe_key);
        // Wiadomości wysłane przez użytkownika nie są oceniane.
        if m.checks.is_some() && !p::bare_addr(&m.from).eq_ignore_ascii_case(account) {
            m.risk = assess_imap(m, &rules);
        }
    }
}

/// Zapamiętuje otwartą wiadomość: w pamięci programu, a przy włączonym trybie offline także w zaszyfrowanej bazie.
pub(super) fn keep_copy(store: &Store, account: &str, folder: &str, m: &Msg) {
    let Ok(j) = serde_json::to_string(m) else { return };
    ram_put(account, folder, m.uid, &j);
    if !store.enabled() {
        return;
    }
    let row = Row {
        uid: m.uid,
        from: m.from.clone(),
        subject: m.subject.clone(),
        date_ms: m.date_ms,
        unread: m.unread,
        starred: m.starred,
        thread_key: p::thread_key(Some(&m.references), None, Some(&m.message_id), &m.subject),
    };
    if let Ok(r) = serde_json::to_string(&row) {
        let plain = if m.text.trim().is_empty() { crate::mailtext::strip_html(&m.html) } else { m.text.clone() };
        let _ = store.mail_put(account, folder, m.uid, m.date_ms, &r, &j, &format!("{} {} {} {plain}", m.subject, m.from, m.to));
    }
}

#[tauri::command]
pub async fn imap_get(app: tauri::AppHandle, store: State<'_, Store>, account: String, folder: String, uid: u32) -> Result<Msg, String> {
    if uid == 0 {
        return Err("Niepoprawny numer wiadomości.".to_string());
    }
    let creds = load(&account)?;
    let res = async {
        let mut conn = open(&creds).await?;
        let res = get_inner(&mut conn, &creds, &folder, uid).await;
        conn.bye().await;
        res
    }
    .await;
    let mut m = match res {
        Ok(m) => m,
        Err(e) if p::is_connect_error(&e) && store.enabled() => {
            let j = store.mail_get(&account, &folder, uid).ok_or("Brak połączenia, a tej wiadomości nie ma w pamięci tego urządzenia.")?;
            Msg { offline: true, ..serde_json::from_str(&j).map_err(|e| e.to_string())? }
        }
        Err(e) => return Err(e),
    };
    judge(&app, &account, &folder, &mut m);
    if !m.offline {
        keep_copy(&store, &account, &folder, &Msg { unread: false, ..m.clone() });
    }
    trim_memory();
    Ok(m)
}

/// Kopia wiadomości, bez pytania serwera: pokazywana od razu, a `imap_check` potwierdza ją w tle.
/// `date_ms` i `from` to dane z listy – kopia innej wiadomości o tym samym numerze nie przejdzie.
#[tauri::command]
pub async fn imap_get_cached(app: tauri::AppHandle, store: State<'_, Store>, account: String, folder: String, uid: u32, date_ms: i64) -> Result<Option<Msg>, String> {
    let json = ram_get(&account, &folder, uid).or_else(|| store.enabled().then(|| store.mail_get(&account, &folder, uid)).flatten());
    let Some(mut m) = json.and_then(|j| serde_json::from_str::<Msg>(&j).ok()) else { return Ok(None) };
    if m.uid != uid || m.date_ms != date_ms || m.checks.is_none() {
        return Ok(None);
    }
    judge(&app, &account, &folder, &mut m);
    Ok(Some(m))
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Check {
    /// Ta sama wiadomość nadal jest pod tym numerem.
    pub same: bool,
    pub starred: bool,
}

/// Potwierdza kopię na serwerze (ten sam Message-ID) i oznacza wiadomość jako przeczytaną. Kosztuje kilkaset bajtów.
#[tauri::command]
pub async fn imap_check(account: String, folder: String, uid: u32, message_id: String) -> Result<Check, String> {
    if uid == 0 {
        return Err("Niepoprawny numer wiadomości.".to_string());
    }
    let creds = load(&account)?;
    let mut conn = open(&creds).await?;
    let res = check_inner(&mut conn, &folder, uid, &message_id).await;
    conn.bye().await;
    res
}

pub(super) async fn check_inner(conn: &mut Conn, folder: &str, uid: u32, message_id: &str) -> Result<Check, String> {
    conn.select(folder).await?;
    let r = conn.ok(&format!("UID FETCH {uid} (UID FLAGS BODY.PEEK[HEADER.FIELDS (MESSAGE-ID)])")).await?;
    let hit = r.untagged.iter().find_map(|u| p::parse_fetch(&u.head).filter(|i| i.uid == Some(uid)).zip(u.lits.first()));
    let Some((info, hdr)) = hit else { return Ok(Check { same: false, starred: false }) };
    let id = mailparse::parse_headers(hdr).ok().and_then(|(h, _)| h.get_first_value("Message-ID")).unwrap_or_default();
    let has = |f: &str| info.flags.iter().any(|x| x.eq_ignore_ascii_case(f));
    if clip(id, 300) != message_id || has("\\Deleted") {
        return Ok(Check { same: false, starred: false });
    }
    if !has("\\Seen") {
        let _ = conn.cmd(&format!("UID STORE {uid} +FLAGS (\\Seen)")).await;
    }
    Ok(Check { same: true, starred: has("\\Flagged") })
}

/// Pobiera z wyprzedzeniem wiadomość, którą użytkownik prawdopodobnie otworzy jako następną. Nie oznacza jej
/// jako przeczytanej i nie pobiera dużych załączników. Zwraca `false`, gdy nic nie trzeba było pobierać.
#[tauri::command]
pub async fn imap_prefetch(store: State<'_, Store>, account: String, folder: String, uid: u32) -> Result<bool, String> {
    // Kopie sprzed 1.17 nie mają zapisanego wyniku weryfikacji nadawcy, więc nie liczą się jako gotowe.
    let ready = |j: String| serde_json::from_str::<Msg>(&j).is_ok_and(|m| m.checks.is_some());
    if uid == 0 || ram_get(&account, &folder, uid).is_some() || (store.enabled() && store.mail_get(&account, &folder, uid).is_some_and(ready)) {
        return Ok(false);
    }
    #[cfg(target_os = "android")]
    if !crate::android::unmetered() {
        return Ok(false);
    }
    let creds = load(&account)?;
    let mut conn = open(&creds).await?;
    let res = prefetch_inner(&mut conn, &creds, &folder, uid).await;
    conn.bye().await;
    let Some(m) = res? else { return Ok(false) };
    keep_copy(&store, &account, &folder, &m);
    trim_memory();
    Ok(true)
}

pub(super) async fn prefetch_inner(conn: &mut Conn, creds: &Creds, folder: &str, uid: u32) -> Result<Option<Msg>, String> {
    conn.select(folder).await?;
    let f = match fetch_light(conn, uid).await {
        Some(f) => f,
        None => {
            // Bez podziału na części (mała, podpisana, zaszyfrowana): w całości tylko wtedy, gdy jest mała.
            let r = conn.ok(&format!("UID FETCH {uid} (UID RFC822.SIZE)")).await?;
            let size = r.untagged.iter().filter_map(|u| body::fetch_items(&u.head, &u.lits)).flatten().find(|(k, _)| k == "RFC822.SIZE").and_then(|(_, v)| v.size());
            if size.is_none_or(|s| s > WHOLE_MAX) {
                return Ok(None);
            }
            fetch_whole(conn, uid).await?
        }
    };
    build_msg(creds, uid, f).map(Some)
}

pub(super) async fn get_inner(conn: &mut Conn, creds: &Creds, folder: &str, uid: u32) -> Result<Msg, String> {
    conn.select(folder).await?;
    let f = match fetch_light(conn, uid).await {
        Some(f) => f,
        None => fetch_whole(conn, uid).await?,
    };
    let msg = build_msg(creds, uid, f)?;
    // Oznaczamy jako przeczytaną (nieudane oznaczenie nie przeszkadza w czytaniu).
    if msg.unread {
        let _ = conn.cmd(&format!("UID STORE {uid} +FLAGS (\\Seen)")).await;
    }
    Ok(msg)
}

pub(super) fn build_msg(creds: &Creds, uid: u32, f: Fetched) -> Result<Msg, String> {
    let (h, _) = mailparse::parse_headers(&f.header).map_err(|e| format!("Nie udało się odczytać wiadomości: {e}"))?;
    let val = |n: &str, max: usize| clip(h.get_first_value(n).unwrap_or_default(), max);
    // Wynikom weryfikacji ufamy tylko na serwerach, które same je dopisują – gdzie indziej mógł to zrobić nadawca.
    let (mut verifier, mut auth, mut checks) = ("", "unknown", crate::phishing::AuthResults::default());
    if crate::mailinfo::is_wp_host(&creds.net.host) {
        let from = h.get_first_value("From").unwrap_or_default();
        let from_email = crate::contacts::parse_list(&from).into_iter().next().map(|a| a.email).unwrap_or_default();
        verifier = "wp";
        auth = crate::mailinfo::wp_dkim_verdict(&h.get_all_values("X-WP-DKIM-Status"), &from_email);
    } else if creds.is_google() {
        // Tylko najwyższy nagłówek: dopisał go Google przy odbiorze, niższe mogły przyjść z wiadomością.
        checks = crate::phishing::parse_auth_results(&[&h.get_first_value("Authentication-Results").unwrap_or_default()]);
        verifier = "google";
        auth = crate::mailinfo::auth_verdict(checks.dmarc.as_deref());
    }
    Ok(Msg {
        uid,
        from: val("From", 200),
        to: val("To", 500),
        cc: val("Cc", 500),
        subject: val("Subject", 300),
        date_ms: date_ms(h.get_first_value("Date")),
        message_id: val("Message-ID", 300),
        references: val("References", 2000),
        reply_to: val("Reply-To", 300),
        text: f.text.chars().take(500_000).collect(),
        html: f.html.chars().take(1_500_000).collect(),
        attachments: f.atts,
        unread: !f.flags.iter().any(|f| f.eq_ignore_ascii_case("\\Seen")),
        starred: f.flags.iter().any(|f| f.eq_ignore_ascii_case("\\Flagged")),
        unsubscribe: crate::mailinfo::parse_list_unsubscribe(
            &h.get_first_value("List-Unsubscribe").unwrap_or_default(),
            &h.get_first_value("List-Unsubscribe-Post").unwrap_or_default(),
        ),
        auth: auth.to_string(),
        verifier: verifier.to_string(),
        checks: Some(checks),
        risk: crate::mailtext::Risk { level: "none".to_string(), score: 0, reasons: vec![] },
        offline: false,
        safe_key: String::new(),
        dismissed: false,
    })
}
