//! Foldery konta i ich role (Odebrane, Wysłane, Spam…).

use super::*;

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub name: String,
    pub label: String,
    pub role: String,
}

/// Liczba wiadomości z odpowiedzi `* STATUS "folder" (MESSAGES n)`.
pub(super) fn status_messages(head: &str) -> Option<u32> {
    let pos = head.find("MESSAGES ")?;
    let digits: String = head[pos + 9..].chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// Dwa foldery o tej samej roli (np. „Wersje robocze” i „Szkice”): zostaje jeden (ten z atrybutem serwera,
/// inaczej pierwszy). Drugi znika z listy, jeśli jest pusty; jeśli ma wiadomości, zostaje jako zwykły folder.
pub(super) async fn dedupe_roles(conn: &mut Conn, out: &mut Vec<Folder>, flagged: &[String]) {
    for role in ["drafts", "sent", "trash", "spam", "archive"] {
        let idx: Vec<usize> = (0..out.len()).filter(|&i| out[i].role == role).collect();
        if idx.len() < 2 {
            continue;
        }
        let keep = idx.iter().copied().find(|&i| flagged.contains(&out[i].name)).unwrap_or(idx[0]);
        let mut drop: Vec<usize> = Vec::new();
        for &i in idx.iter().filter(|&&i| i != keep) {
            let empty = match p::quote(&out[i].name) {
                Ok(q) => match conn.ok(&format!("STATUS {q} (MESSAGES)")).await {
                    Ok(r) => r.untagged.iter().any(|u| status_messages(&u.head) == Some(0)),
                    Err(_) => false,
                },
                Err(_) => false,
            };
            if empty {
                drop.push(i);
            } else {
                out[i].role = "other".to_string();
            }
        }
        drop.sort_unstable_by(|a, b| b.cmp(a));
        for i in drop {
            out.remove(i);
        }
    }
}

pub(super) type FolderCache = std::collections::HashMap<String, (std::time::Instant, Vec<Folder>)>;
pub(super) fn folder_cache() -> &'static std::sync::Mutex<FolderCache> {
    static C: std::sync::OnceLock<std::sync::Mutex<FolderCache>> = std::sync::OnceLock::new();
    C.get_or_init(Default::default)
}

pub(super) fn forget_folders(key: &str) {
    if let Ok(mut c) = folder_cache().lock() {
        c.remove(key);
    }
}

/// Lista folderów z ostatnich 10 minut (rzadko się zmienia), a bez niej prosto z serwera.
pub(super) async fn folders_of(conn: &mut Conn) -> Result<Vec<Folder>, String> {
    if let Ok(c) = folder_cache().lock() {
        if let Some((_, f)) = c.get(&conn.key).filter(|(t, _)| t.elapsed() < Duration::from_secs(600)) {
            return Ok(f.clone());
        }
    }
    list_folders(conn).await
}

pub(super) async fn list_folders(conn: &mut Conn) -> Result<Vec<Folder>, String> {
    let out = list_folders_inner(conn).await?;
    if let (false, Ok(mut c)) = (conn.key.is_empty(), folder_cache().lock()) {
        c.insert(conn.key.clone(), (std::time::Instant::now(), out.clone()));
    }
    Ok(out)
}

pub(super) async fn list_folders_inner(conn: &mut Conn) -> Result<Vec<Folder>, String> {
    let r = conn.ok("LIST \"\" \"*\"").await?;
    let mut out: Vec<Folder> = Vec::new();
    // foldery, których rolę serwer podał wprost (atrybut specjalnego użytku) – mają pierwszeństwo przy dublach
    let mut flagged: Vec<String> = Vec::new();
    for u in &r.untagged {
        let Some(e) = p::parse_list(&u.head, &u.lits) else { continue };
        if e.attrs.iter().any(|a| a.eq_ignore_ascii_case("\\Noselect") || a.eq_ignore_ascii_case("\\NonExistent")) {
            continue;
        }
        if out.iter().any(|f| f.name == e.name) {
            continue;
        }
        let role = p::role_of(&e.name, &e.attrs).to_string();
        if e.attrs.iter().any(|a| matches!(a.to_ascii_lowercase().as_str(), "\\sent" | "\\trash" | "\\junk" | "\\drafts" | "\\archive" | "\\all")) {
            flagged.push(e.name.clone());
        }
        let label = if role == "inbox" { "Odebrane".to_string() } else { p::mutf7_decode(&e.name) };
        out.push(Folder { name: e.name, label, role });
    }
    dedupe_roles(conn, &mut out, &flagged).await;
    let rank = |r: &str| match r {
        "inbox" => 0,
        "sent" => 1,
        "drafts" => 2,
        "spam" => 3,
        "trash" => 4,
        _ => 5,
    };
    out.sort_by(|a, b| rank(&a.role).cmp(&rank(&b.role)).then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase())));
    Ok(out)
}

// ---------- Tryb offline: kopie list i otwieranych wiadomości w zaszyfrowanej bazie ----------
