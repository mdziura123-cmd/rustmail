//! Budowa wiadomości i załączniki: pobieranie jednej części, podgląd, szukanie w załącznikach, reguły na żądanie.

use super::*;

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Att {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub size: usize,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Msg {
    pub uid: u32,
    pub from: String,
    pub to: String,
    pub cc: String,
    pub subject: String,
    pub date_ms: i64,
    pub message_id: String,
    pub references: String,
    pub reply_to: String,
    pub text: String,
    pub html: String,
    pub attachments: Vec<Att>,
    pub unread: bool,
    pub starred: bool,
    /// Sposób wypisania się z listy mailingowej (nagłówek List-Unsubscribe).
    pub unsubscribe: Option<crate::mailinfo::Unsubscribe>,
    /// Weryfikacja nadawcy przez serwer (Poczta WP i serwery Google): verified | failed | unknown.
    pub auth: String,
    /// Kto weryfikował: wp | google | pusty.
    #[serde(default)]
    pub verifier: String,
    /// Pełny wynik weryfikacji – tylko do oceny ryzyka. Brak w kopiach zapisanych przez wersje przed 1.17:
    /// takich kopii nie da się ocenić na nowo, więc są używane tylko bez połączenia.
    #[serde(default)]
    pub checks: Option<crate::phishing::AuthResults>,
    /// Lokalna ocena ryzyka phishingu.
    pub risk: crate::mailtext::Risk,
    /// Kopia z tego urządzenia, bo nie ma połączenia (tryb offline).
    #[serde(default)]
    pub offline: bool,
    /// Klucz do oznaczenia wiadomości jako bezpiecznej („fałszywy alarm”) i czy już ją tak oznaczono.
    pub safe_key: String,
    pub dismissed: bool,
}

/// Klucz „bezpiecznej” wiadomości IMAP: skrót konta i Message-ID (stały po przeniesieniu między folderami),
/// a gdy go brak – folderu i numeru UID. Same litery i cyfry.
pub(super) fn safe_key(account: &str, folder: &str, uid: u32, message_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let src = if message_id.trim().is_empty() {
        format!("{}\n{folder}\n{uid}", account.to_lowercase())
    } else {
        format!("{}\n{}", account.to_lowercase(), message_id.trim())
    };
    let h = Sha256::digest(src.as_bytes());
    let hex: String = h.iter().map(|b| format!("{b:02x}")).collect();
    format!("w{}", &hex[..40])
}

/// Ocena phishingu. Wynik weryfikacji WP (podpis DKIM domeny nadawcy) zastępuje wynik DMARC, którego ten serwer nie podaje.
pub(super) fn assess_imap(m: &Msg, rules: &crate::blocklist::Rules) -> crate::mailtext::Risk {
    let addr = p::bare_addr(&m.from).to_ascii_lowercase();
    let name = p::display_name(&m.from);
    let auth = match (m.verifier.as_str(), m.auth.as_str()) {
        ("wp", "verified") => crate::phishing::AuthResults { spf: None, dkim: Some("pass".into()), dmarc: Some("pass".into()) },
        ("wp", "failed") => crate::phishing::AuthResults { spf: None, dkim: Some("fail".into()), dmarc: None },
        _ => m.checks.clone().unwrap_or_default(),
    };
    let text: String = m.text.chars().take(100_000).collect();
    let html: String = m.html.chars().take(400_000).collect();
    crate::phishing::assess(&crate::phishing::Signals {
        from_name: &name,
        from_email: &addr,
        reply_to: &m.reply_to,
        subject: &m.subject,
        auth,
        body: &text,
        html: &html,
        attachment_names: m.attachments.iter().map(|a| a.name.clone()).collect(),
        mine: false,
        blocked: rules.is_blocked(&addr),
        allowed: rules.is_allowed(&addr),
    })
    .into()
}

/// Nazwa załącznika, jeśli ta część wiadomości jest załącznikiem.
pub(super) fn att_name(part: &ParsedMail) -> Option<String> {
    let cd = part.get_content_disposition();
    let fname = cd.params.get("filename").or_else(|| part.ctype.params.get("name")).cloned();
    if cd.disposition == DispositionType::Attachment || fname.is_some() {
        Some(fname.unwrap_or_else(|| "załącznik".to_string()))
    } else {
        None
    }
}

/// Zawartość załącznika o danym numerze (w kolejności, w jakiej `walk` je wylicza).
pub(super) fn find_att(part: &ParsedMail, counter: &mut usize, want: usize) -> Option<Vec<u8>> {
    if !part.subparts.is_empty() {
        for s in &part.subparts {
            if let Some(b) = find_att(s, counter, want) {
                return Some(b);
            }
        }
        return None;
    }
    if att_name(part).is_some() {
        if *counter == want {
            return part.get_body_raw().ok();
        }
        *counter += 1;
    }
    None
}

#[tauri::command]
pub async fn imap_download(
    app: tauri::AppHandle,
    account: String,
    folder: String,
    uid: u32,
    index: u32,
    name: String,
) -> Result<crate::commands::SavedFile, String> {
    let bytes = attachment_bytes(&account, &folder, uid, index).await?;
    crate::commands::save_scanned(&app, &name, &bytes).await
}

#[tauri::command]
pub async fn imap_preview(
    app: tauri::AppHandle,
    account: String,
    folder: String,
    uid: u32,
    index: u32,
) -> Result<crate::commands::Preview, String> {
    let bytes = attachment_bytes(&account, &folder, uid, index).await?;
    crate::commands::preview_bytes(&app, &bytes).await
}

/// Stosuje reguły do wiadomości, które już są w skrzynkach. Przy `dry_run` tylko liczy, nic nie zmienia.
#[tauri::command]
pub async fn rules_apply(store: State<'_, Store>, dry_run: bool) -> Result<crate::commands::ApplyReport, String> {
    let rules = store.rules_list().unwrap_or_default();
    if rules.is_empty() {
        return Ok(Default::default());
    }
    Ok(apply_rules_all(&store, &rules, dry_run).await)
}

/// Reguły dla starszych wiadomości: ostatnie 100 skrzynki odbiorczej każdego konta.
pub(super) async fn apply_rules_all(
    store: &Store,
    rules: &[crate::rules::Rule],
    dry_run: bool,
) -> crate::commands::ApplyReport {
    let mut rep = crate::commands::ApplyReport::default();
    let accounts = match all() {
        Ok(a) => a,
        Err(_) => return rep,
    };
    for creds in accounts {
        let mut conn = match open(&creds).await {
            Ok(c) => c,
            Err(_) => continue,
        };
        let inbox = match folders_of(&mut conn).await {
            Ok(f) => f.iter().find(|f| f.role == "inbox").map(|f| f.name.clone()).unwrap_or_else(|| "INBOX".to_string()),
            Err(_) => "INBOX".to_string(),
        };
        let mut rows: Vec<Row> = Vec::new();
        for i in 0..4 {
            let Ok(page) = list_inner(&mut conn, &inbox, i * PAGE).await else { break };
            rows.extend(page.rows);
            if page.next.is_none() {
                break;
            }
        }
        {
            rep.checked += rows.len();
            for r in &rows {
                let acts: Vec<&str> = crate::rules::actions_for(rules, &r.from, &r.subject)
                    .into_iter()
                    .filter(|a| *a != "read" || r.unread)
                    .collect();
                if acts.is_empty() {
                    continue;
                }
                rep.affected += 1;
                if dry_run {
                    continue;
                }
                let mut ok = true;
                for a in acts {
                    if let Some(level) = crate::rules::flag_level(a) {
                        ok &= store.prio_set(&format!("i:{}:{inbox}:{}", creds.email, r.uid), level).is_ok();
                    } else {
                        ok &= act_inner(&mut conn, &inbox, &[r.uid], a).await.is_ok();
                    }
                }
                if ok { rep.done += 1 } else { rep.failed += 1 }
            }
        }
        conn.bye().await;
    }
    rep
}

pub(super) const ATT_SEARCH_MESSAGES: u32 = 25;
pub(super) const ATT_SEARCH_MAX_BYTES: usize = 2 * 1024 * 1024;
pub(super) const ATT_SEARCH_BUDGET: Duration = Duration::from_secs(45);

pub(super) fn is_text_attachment(name: &str, ctype: &str) -> bool {
    let n = name.to_lowercase();
    ctype.starts_with("text/")
        || ["txt", "csv", "tsv", "md", "log", "json", "xml", "html", "htm", "ini", "ics", "yml", "yaml"]
            .iter()
            .any(|e| n.ends_with(&format!(".{e}")))
}

/// Czy któryś tekstowy załącznik (txt, csv, json…) zawiera frazę (małe/duże litery bez znaczenia).
pub(super) fn attachments_contain(part: &ParsedMail, needle: &str) -> bool {
    if !part.subparts.is_empty() {
        return part.subparts.iter().any(|s| attachments_contain(s, needle));
    }
    let Some(name) = att_name(part) else { return false };
    if !is_text_attachment(&name, &part.ctype.mimetype) {
        return false;
    }
    let Ok(raw) = part.get_body_raw() else { return false };
    if raw.len() > ATT_SEARCH_MAX_BYTES {
        return false;
    }
    let text = part.get_body().unwrap_or_else(|_| String::from_utf8_lossy(&raw).into_owned());
    text.to_lowercase().contains(needle)
}

/// Szuka frazy w tekstowych załącznikach ostatnich wiadomości folderu (serwery IMAP zwykle nie indeksują załączników).
#[tauri::command]
pub async fn imap_search_attachments(account: String, folder: String, query: String) -> Result<Page, String> {
    let needle = query.trim().to_lowercase();
    if needle.chars().count() < 2 || needle.chars().count() > 100 {
        return Err("Wpisz frazę o długości od 2 do 100 znaków.".to_string());
    }
    let creds = load(&account)?;
    let mut conn = open(&creds).await?;
    let res = search_att_inner(&mut conn, &folder, &needle).await;
    conn.bye().await;
    res
}

pub(super) async fn search_att_inner(conn: &mut Conn, folder: &str, needle: &str) -> Result<Page, String> {
    let page = list_inner(conn, folder, 0).await?;
    let started = std::time::Instant::now();
    let mut hits: Vec<u32> = Vec::new();
    for r in page.rows.iter().take(ATT_SEARCH_MESSAGES as usize) {
        if started.elapsed() > ATT_SEARCH_BUDGET {
            break;
        }
        if att_search_one(conn, folder, r.uid, needle).await {
            hits.push(r.uid);
        }
    }
    trim_memory();
    let rows: Vec<Row> = page.rows.into_iter().filter(|r| hits.contains(&r.uid)).collect();
    let total = rows.len() as u32;
    Ok(Page { rows, total, ..Default::default() })
}

/// Pobiera tylko tekstowe załączniki wiadomości i szuka w nich frazy.
pub(super) async fn att_search_one(conn: &mut Conn, folder: &str, uid: u32, needle: &str) -> bool {
    if let Some((_, parts)) = structure(conn, uid).await {
        let parts: Vec<&Leaf> = parts.iter().filter(|l| l.named && l.size <= ATT_SEARCH_MAX_BYTES).collect();
        if parts.is_empty() {
            return false;
        }
        let names: Vec<String> = parts.iter().map(|l| format!("{}.MIME", l.path)).collect();
        if let Some(heads) = sections(conn, uid, &names).await {
            for (leaf, head) in parts.iter().zip(heads) {
                let wanted = mailparse::parse_mail(&head).is_ok_and(|m| att_name(&m).is_some_and(|n| is_text_attachment(&n, &m.ctype.mimetype)));
                if !wanted {
                    continue;
                }
                let Some(mut b) = sections(conn, uid, std::slice::from_ref(&leaf.path)).await else { continue };
                if mailparse::parse_mail(&[head, b.remove(0)].concat()).is_ok_and(|m| attachments_contain(&m, needle)) {
                    return true;
                }
            }
            return false;
        }
    }
    let Ok(raw) = fetch_raw(conn, folder, uid).await else { return false };
    mailparse::parse_mail(&raw).is_ok_and(|m| attachments_contain(&m, needle))
}

pub(super) async fn fetch_raw(conn: &mut Conn, folder: &str, uid: u32) -> Result<Vec<u8>, String> {
    conn.select(folder).await?;
    let r = conn.ok(&format!("UID FETCH {uid} (BODY.PEEK[])")).await?;
    for u in &r.untagged {
        if p::parse_fetch(&u.head).is_some() {
            if let Some(raw) = u.lits.first() {
                return Ok(raw.clone());
            }
        }
    }
    Err("Nie znaleziono wiadomości (mogła zostać usunięta).".to_string())
}

/// Podgląd PDF z załącznika wiadomości IMAP.
#[tauri::command]
pub async fn imap_preview_pdf(app: tauri::AppHandle, account: String, folder: String, uid: u32, index: u32) -> Result<crate::pdfview::PdfPreview, String> {
    let bytes = attachment_bytes(&account, &folder, uid, index).await?;
    crate::pdfview::preview(&app, &bytes).await
}

/// Zaproszenie z kalendarza (.ics) z wiadomości IMAP jako tekst.
#[tauri::command]
pub async fn imap_ics(account: String, folder: String, uid: u32, index: u32) -> Result<String, String> {
    let bytes = attachment_bytes(&account, &folder, uid, index).await?;
    crate::commands::ics_text(&bytes)
}

/// Początek treści wiadomości do lokalnej oceny spamu, bez zmiany flag (PEEK).
pub(super) async fn fetch_preview(conn: &mut Conn, folder: &str, uid: u32, bytes: usize) -> Result<spam_io::ImapDetail, String> {
    conn.select(folder).await?;
    let r = conn.ok(&format!("UID FETCH {uid} (BODY.PEEK[]<0.{bytes}>)")).await?;
    let raw = r
        .untagged
        .iter()
        .filter(|u| p::parse_fetch(&u.head).is_some())
        .find_map(|u| u.lits.first().cloned())
        .ok_or("Brak treści wiadomości.")?;
    let mail = mailparse::parse_mail(&raw).map_err(|e| e.to_string())?;
    let (mut text, mut html, mut atts) = (String::new(), String::new(), Vec::new());
    walk(&mail, &mut text, &mut html, &mut atts);
    if text.trim().is_empty() && !html.is_empty() {
        text = crate::mailtext::strip_html(&html);
    }
    Ok(spam_io::ImapDetail {
        text: text.chars().take(3000).collect(),
        html: html.chars().take(40_000).collect(),
        reply_to: mail.headers.get_first_value("Reply-To").unwrap_or_default().chars().take(300).collect(),
        attachment_names: atts.into_iter().map(|a| a.name).take(20).collect(),
    })
}

pub(super) fn walk(part: &ParsedMail, text: &mut String, html: &mut String, atts: &mut Vec<Att>) {
    if !part.subparts.is_empty() {
        for s in &part.subparts {
            walk(s, text, html, atts);
        }
        return;
    }
    let mime = part.ctype.mimetype.to_ascii_lowercase();
    if let Some(fname) = att_name(part) {
        let size = part.get_body_raw().map(|b| b.len()).unwrap_or(0);
        atts.push(Att { id: atts.len().to_string(), name: clip(fname, 150), mime, size });
    } else if mime == "text/plain" {
        if text.is_empty() {
            *text = part.get_body().unwrap_or_default();
        }
    } else if mime == "text/html" && html.is_empty() {
        *html = part.get_body().unwrap_or_default();
    }
}

/// Surowa wiadomość (do odszyfrowania OpenPGP) – bez oznaczania jako przeczytanej.
pub(crate) async fn raw_message(account: &str, folder: &str, uid: u32) -> Result<Vec<u8>, String> {
    if uid == 0 {
        return Err("Niepoprawny numer wiadomości.".to_string());
    }
    let creds = load(account)?;
    let mut conn = open(&creds).await?;
    let res = fetch_raw(&mut conn, folder, uid).await;
    conn.bye().await;
    res
}

/// Zawartość załącznika o danym numerze: z serwera przychodzi tylko ten załącznik, bez reszty wiadomości.
pub(crate) async fn attachment_bytes(account: &str, folder: &str, uid: u32, index: u32) -> Result<Vec<u8>, String> {
    if uid == 0 {
        return Err("Niepoprawny numer wiadomości.".to_string());
    }
    let creds = load(account)?;
    let mut conn = open(&creds).await?;
    let res = attachment_inner(&mut conn, folder, uid, index as usize).await;
    conn.bye().await;
    let out = res?.ok_or_else(|| "Nie znaleziono załącznika w tej wiadomości.".to_string());
    trim_memory();
    out
}

pub(super) async fn attachment_inner(conn: &mut Conn, folder: &str, uid: u32, index: usize) -> Result<Option<Vec<u8>>, String> {
    conn.select(folder).await?;
    if let Some((_, parts)) = structure(conn, uid).await {
        let names: Vec<String> = parts.iter().map(|l| format!("{}.MIME", l.path)).collect();
        if let Some(heads) = sections(conn, uid, &names).await {
            let hit = parts.iter().zip(&heads).filter(|(_, h)| mailparse::parse_mail(h).is_ok_and(|m| att_name(&m).is_some())).nth(index);
            let Some((leaf, head)) = hit else { return Ok(None) };
            if let Some(mut b) = sections(conn, uid, std::slice::from_ref(&leaf.path)).await {
                let whole = [head.as_slice(), &b.remove(0)].concat();
                return Ok(mailparse::parse_mail(&whole).ok().and_then(|m| m.get_body_raw().ok()));
            }
        }
    }
    let raw = fetch_raw(conn, folder, uid).await?;
    let mail = mailparse::parse_mail(&raw).map_err(|e| format!("Nie udało się odczytać wiadomości: {e}"))?;
    Ok(find_att(&mail, &mut 0, index))
}

// ---------- Pobieranie bez załączników ----------
