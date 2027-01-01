//! Filtr spamu – część łącząca czystą logikę (`spam.rs`) z plikami i siecią:
//! ustawienia, model Bayesa, dziennik, pobieranie list domen oraz skanowanie skrzynki.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::blocklist::{self, Rules};
use crate::spam::{self, Decision, Mode, Model, Vote};
use crate::blobmig::{self, BlobDb};
use crate::store::Store;
use crate::dismissed;

const LIST_MAX_AGE: Duration = Duration::from_secs(24 * 3600);
const LIST_MAX_BYTES: usize = 40 * 1024 * 1024;
const LIST_MAX_DOMAINS: usize = 1_500_000;
const SEEN_CAP: usize = 3_000;
const LOG_CAP: usize = 100;
/// Najwyżej tyle znaków treści wiadomości trafia do dziennika (ogranicza ilość poufnych danych na dysku).
const LOG_SNIPPET_CHARS: usize = 80;

/// (id, nazwa, adres). Adresy są stałe – aplikacja nie pobiera niczego spod adresów podanych z zewnątrz.
pub const PROVIDERS: &[(&str, &str, &str)] = &[
    (
        "urlhaus",
        "URLhaus – domeny z malware (abuse.ch, przez malware-filter)",
        "https://malware-filter.gitlab.io/malware-filter/urlhaus-filter-domains.txt",
    ),
    (
        "phishing",
        "Phishing Filter – domeny phishingowe (malware-filter)",
        "https://malware-filter.gitlab.io/malware-filter/phishing-filter-domains.txt",
    ),
    (
        "phishingdb",
        "Phishing.Database – duża lista domen phishingowych",
        "https://phish.co.za/latest/phishing-domains-ACTIVE.txt",
    ),
];

// ---------- Ustawienia ----------

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// "off" | "flag" | "certain" | "aggressive"
    pub mode: String,
    pub headers: bool,
    pub rules: bool,
    pub bayes: bool,
    pub lists: bool,
    pub provider: String,
    pub custom: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            mode: "off".to_string(),
            headers: true,
            rules: true,
            bayes: true,
            lists: false,
            provider: "urlhaus".to_string(),
            custom: Vec::new(),
        }
    }
}

fn clean_config(mut c: Config) -> Config {
    c.mode = Mode::parse(&c.mode).as_str().to_string();
    if !PROVIDERS.iter().any(|p| p.0 == c.provider) {
        c.provider = "urlhaus".to_string();
    }
    let mut seen = HashSet::new();
    c.custom = c
        .custom
        .iter()
        .map(|s| s.chars().filter(|ch| !ch.is_control()).collect::<String>().trim().chars().take(60).collect::<String>())
        .filter(|s| s.chars().count() >= 3 && seen.insert(spam::fold(s)))
        .take(100)
        .collect();
    c
}

fn dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().app_config_dir().map_err(|e| e.to_string())
}

fn write_private(path: &Path, contents: &str) -> Result<(), String> {
    crate::privfs::write_private(path, contents.as_bytes())
}

// Dziennik, model Bayesa i lista ocenionych wątków leżą w zaszyfrowanej bazie (SQLCipher).
// Stare, jawne pliki są migrowane przy pierwszym wczytaniu (patrz `blobmig`).
const KEY_LOG: &str = "spam:log";
const KEY_MODEL: &str = "spam:bayes";
const KEY_SEEN: &str = "spam:seen";
const KEY_SETTINGS: &str = "spam:settings";

fn blob_load(app: &AppHandle, key: &str, legacy: &Path) -> Option<String> {
    let st = app.try_state::<Store>();
    let db: Option<&dyn BlobDb> = match &st {
        Some(s) if s.available() => Some(s.inner()),
        _ => None,
    };
    blobmig::load(db, key, legacy)
}

fn blob_save(app: &AppHandle, key: &str, legacy: &Path, text: &str) -> Result<(), String> {
    let st = app.try_state::<Store>();
    let db: Option<&dyn BlobDb> = match &st {
        Some(s) if s.available() => Some(s.inner()),
        _ => None,
    };
    blobmig::save(db, key, legacy, text)
}

fn blob_wipe(app: &AppHandle, key: &str, legacy: &Path) -> Result<(), String> {
    let st = app.try_state::<Store>();
    let db: Option<&dyn BlobDb> = match &st {
        Some(s) if s.available() => Some(s.inner()),
        _ => None,
    };
    blobmig::wipe(db, key, legacy)
}

pub fn load_config(app: &AppHandle) -> Config {
    let Ok(d) = dir(app) else { return Config::default() };
    let text = blob_load(app, KEY_SETTINGS, &d.join("spam_settings.json")).unwrap_or_default();
    clean_config(serde_json::from_str(&text).unwrap_or_default())
}

pub fn save_config(app: &AppHandle, c: Config) -> Result<Config, String> {
    let c = clean_config(c);
    let json = serde_json::to_string_pretty(&c).map_err(|e| e.to_string())?;
    blob_save(app, KEY_SETTINGS, &dir(app)?.join("spam_settings.json"), &json)?;
    Ok(c)
}

// ---------- Stan w pamięci ----------

struct LoadedList {
    provider: String,
    set: Arc<HashSet<String>>,
    loaded_at: SystemTime,
}

#[derive(Default)]
struct Seen {
    set: HashSet<String>,
    order: Vec<String>,
    loaded: bool,
}

#[derive(Default)]
pub struct SpamState {
    model: Mutex<Option<Model>>,
    list: Mutex<Option<LoadedList>>,
    seen: Mutex<Seen>,
    busy: tokio::sync::Mutex<()>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

// ---------- Model Bayesa ----------

fn model_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(dir(app)?.join("spam_bayes.txt"))
}

fn with_model<R>(app: &AppHandle, st: &SpamState, f: impl FnOnce(&mut Model) -> R) -> R {
    let mut g = lock(&st.model);
    if g.is_none() {
        let text = model_path(app).ok().and_then(|p| blob_load(app, KEY_MODEL, &p)).unwrap_or_default();
        *g = Some(Model::from_text(&text));
    }
    match g.as_mut() {
        Some(m) => f(m),
        None => f(&mut Model::default()),
    }
}

/// Usuwa dziennik i wytrenowany model z dysku oraz z pamięci.
pub fn wipe_data(app: &AppHandle, st: &SpamState) -> Result<(), String> {
    let log = blob_wipe(app, KEY_LOG, &log_path(app)?);
    let model = blob_wipe(app, KEY_MODEL, &model_path(app)?);
    *lock(&st.model) = None;
    log.and(model)
}

fn save_model(app: &AppHandle, st: &SpamState) {
    let text = with_model(app, st, |m| m.to_text());
    if let Ok(p) = model_path(app) {
        let _ = blob_save(app, KEY_MODEL, &p, &text);
    }
}

// ---------- Wątki już ocenione ----------

fn seen_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(dir(app)?.join("spam_seen.txt"))
}

fn seen_has(app: &AppHandle, st: &SpamState, id: &str) -> bool {
    let mut g = lock(&st.seen);
    if !g.loaded {
        let text = seen_path(app).ok().and_then(|p| blob_load(app, KEY_SEEN, &p)).unwrap_or_default();
        for l in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if g.set.insert(l.to_string()) {
                g.order.push(l.to_string());
            }
        }
        g.loaded = true;
    }
    g.set.contains(id)
}

fn seen_add(app: &AppHandle, st: &SpamState, id: &str) {
    let _ = seen_has(app, st, id); // wymusza wczytanie
    let mut g = lock(&st.seen);
    if g.set.insert(id.to_string()) {
        g.order.push(id.to_string());
        if g.order.len() > SEEN_CAP {
            let drop: Vec<String> = g.order.drain(..500).collect();
            for d in drop {
                g.set.remove(&d);
            }
        }
    }
}

fn seen_save(app: &AppHandle, st: &SpamState) {
    let text = lock(&st.seen).order.join("\n");
    if let Ok(p) = seen_path(app) {
        let _ = blob_save(app, KEY_SEEN, &p, &text);
    }
}

// ---------- Dziennik ----------

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub id: String,
    pub ts: i64,
    /// "moved" | "flagged" | "restored" | "spammed" | "dismissed"
    pub action: String,
    pub subject: String,
    pub sender: String,
    #[serde(default)]
    pub snippet: String,
    pub reason: String,
    /// Czy użytkownik może jeszcze coś z tym zrobić (przywrócić / zdecydować).
    pub open: bool,
    /// Gdzie leży wiadomość (do przywrócenia albo przeniesienia z dziennika). Puste w starych wpisach.
    #[serde(default)]
    pub account: String,
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub uid: u32,
}

impl LogEntry {
    fn of(c: &ImapCand, action: &str, reason: String, folder: &str, uid: u32) -> LogEntry {
        LogEntry {
            id: c.key.clone(),
            ts: now_ms(),
            action: action.to_string(),
            subject: c.subject.clone(),
            sender: c.from.clone(),
            snippet: c.detail.as_ref().map(|d| d.text.chars().take(LOG_SNIPPET_CHARS).collect()).unwrap_or_default(),
            reason,
            open: uid > 0,
            account: c.account.clone(),
            folder: folder.to_string(),
            uid,
        }
    }
}

fn log_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(dir(app)?.join("spam_log.json"))
}

pub fn read_log(app: &AppHandle) -> Vec<LogEntry> {
    log_path(app)
        .ok()
        .and_then(|p| blob_load(app, KEY_LOG, &p))
        .and_then(|t| serde_json::from_str::<Vec<LogEntry>>(&t).ok())
        .map(|v| v.into_iter().map(|mut e| { e.open &= e.uid > 0; e }).collect())
        .unwrap_or_default()
}

fn write_log(app: &AppHandle, entries: &[LogEntry]) {
    if let (Ok(p), Ok(json)) = (log_path(app), serde_json::to_string(entries)) {
        let _ = blob_save(app, KEY_LOG, &p, &json);
    }
}

fn log_add(app: &AppHandle, mut entry: LogEntry) {
    entry.snippet = entry.snippet.chars().take(LOG_SNIPPET_CHARS).collect();
    let mut v = read_log(app);
    v.retain(|e| !(e.id == entry.id && e.open));
    v.insert(0, entry);
    v.truncate(LOG_CAP);
    write_log(app, &v);
}

/// Zamyka otwarte wpisy wątku i ustawia nowy stan (np. po przywróceniu przez użytkownika).
fn log_close(app: &AppHandle, id: &str, action: &str) {
    let mut v = read_log(app);
    let mut changed = false;
    for e in v.iter_mut().filter(|e| e.id == id && e.open) {
        e.open = false;
        e.action = action.to_string();
        changed = true;
    }
    if changed {
        write_log(app, &v);
    }
}

// ---------- Listy domen ----------

fn list_cache_path(app: &AppHandle, provider: &str) -> Result<PathBuf, String> {
    let d = app.path().app_data_dir().map_err(|e| e.to_string())?;
    Ok(d.join("spam_lists").join(format!("{provider}.txt")))
}

fn file_age(path: &Path) -> Option<Duration> {
    std::fs::metadata(path).ok()?.modified().ok()?.elapsed().ok()
}

/// Zwraca wczytaną listę domen. Używa pamięci, potem pliku z ostatnich 24 godzin, a dopiero potem pobiera listę.
/// Gdy pobranie się nie uda, a jest starsza kopia, korzysta ze starszej kopii.
pub async fn ensure_list(
    app: &AppHandle,
    st: &SpamState,
    http: &reqwest::Client,
    provider: &str,
    force: bool,
) -> Result<Arc<HashSet<String>>, String> {
    let url = PROVIDERS.iter().find(|p| p.0 == provider).map(|p| p.2).ok_or("Nieznany dostawca listy.")?;
    if !force {
        let g = lock(&st.list);
        if let Some(l) = g.as_ref() {
            let fresh = l.loaded_at.elapsed().map(|e| e < LIST_MAX_AGE).unwrap_or(false);
            if l.provider == provider && fresh {
                return Ok(l.set.clone());
            }
        }
    }
    let path = list_cache_path(app, provider)?;
    if !force && file_age(&path).map(|a| a < LIST_MAX_AGE).unwrap_or(false) {
        if let Ok(text) = std::fs::read_to_string(&path) {
            let set = Arc::new(spam::parse_list(&text, LIST_MAX_DOMAINS));
            if !set.is_empty() {
                *lock(&st.list) = Some(LoadedList { provider: provider.to_string(), set: set.clone(), loaded_at: SystemTime::now() });
                return Ok(set);
            }
        }
    }
    let downloaded = download_list(http, url).await;
    match downloaded {
        Ok(text) => {
            let set = Arc::new(spam::parse_list(&text, LIST_MAX_DOMAINS));
            if set.is_empty() {
                return Err("Pobrana lista jest pusta lub w nieznanym formacie.".to_string());
            }
            let _ = write_private(&path, &text);
            *lock(&st.list) = Some(LoadedList { provider: provider.to_string(), set: set.clone(), loaded_at: SystemTime::now() });
            Ok(set)
        }
        Err(e) => {
            if let Ok(text) = std::fs::read_to_string(&path) {
                let set = Arc::new(spam::parse_list(&text, LIST_MAX_DOMAINS));
                if !set.is_empty() {
                    *lock(&st.list) = Some(LoadedList { provider: provider.to_string(), set: set.clone(), loaded_at: SystemTime::now() });
                    return Ok(set);
                }
            }
            Err(e)
        }
    }
}

async fn download_list(http: &reqwest::Client, url: &str) -> Result<String, String> {
    if !url.starts_with("https://") {
        return Err("Niedozwolony adres listy.".to_string());
    }
    let resp = http
        .get(url)
        .header("Accept", "text/plain")
        .send()
        .await
        .map_err(|e| format!("Brak połączenia z serwerem listy: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("Serwer listy zwrócił błąd {status}."));
    }
    if resp.content_length().map(|l| l as usize > LIST_MAX_BYTES).unwrap_or(false) {
        return Err("Lista jest zbyt duża.".to_string());
    }
    let bytes = resp.bytes().await.map_err(|e| format!("Nie udało się pobrać listy: {e}"))?;
    if bytes.len() > LIST_MAX_BYTES {
        return Err("Lista jest zbyt duża.".to_string());
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

// ---------- Status ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    pub id: &'static str,
    pub label: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub bayes_spam: u32,
    pub bayes_ham: u32,
    pub bayes_tokens: usize,
    pub bayes_ready: bool,
    pub list_domains: usize,
    pub list_provider: Option<String>,
    pub list_age_hours: Option<u64>,
    pub providers: Vec<ProviderInfo>,
}

pub fn status(app: &AppHandle, st: &SpamState) -> Status {
    let (bayes_spam, bayes_ham, bayes_tokens, bayes_ready) =
        with_model(app, st, |m| (m.spam, m.ham, m.token_count(), m.ready()));
    let (list_domains, list_provider, list_age_hours) = match lock(&st.list).as_ref() {
        Some(l) => (
            l.set.len(),
            Some(l.provider.clone()),
            l.loaded_at.elapsed().ok().map(|e| e.as_secs() / 3600),
        ),
        None => (0, None, None),
    };
    Status {
        bayes_spam,
        bayes_ham,
        bayes_tokens,
        bayes_ready,
        list_domains,
        list_provider,
        list_age_hours,
        providers: PROVIDERS.iter().map(|p| ProviderInfo { id: p.0, label: p.1 }).collect(),
    }
}

// ---------- Uczenie ----------

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TrainItem {
    pub id: String,
    pub subject: String,
    pub snippet: String,
    pub participants: String,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Uczy model na wiadomościach (spam lub nie spam), oznacza je jako ocenione i zamyka otwarte wpisy dziennika.
pub fn train_items(app: &AppHandle, st: &SpamState, items: &[TrainItem], is_spam: bool) -> usize {
    let mut changed = 0;
    with_model(app, st, |m| {
        for it in items.iter().filter(|i| valid_id(&i.id)).take(200) {
            let toks = spam::tokenize(&it.subject, &it.snippet, &it.participants);
            if m.train(&it.id, &toks, is_spam) {
                changed += 1;
            }
        }
    });
    for it in items.iter().filter(|i| valid_id(&i.id)).take(200) {
        seen_add(app, st, &it.id);
        log_close(app, &it.id, if is_spam { "spammed" } else { "dismissed" });
    }
    if changed > 0 {
        save_model(app, st);
    }
    seen_save(app, st);
    changed
}

pub(crate) fn filters_data(app: &AppHandle) -> Result<(HashSet<String>, Rules), String> {
    let d = dir(app)?;
    let safe = dismissed::load(&d.join("dismissed.txt"));
    let rules = Rules { blocked: blocklist::load_list(&d.join("blocked.txt")), allowed: blocklist::load_list(&d.join("allowed.txt")) };
    Ok((safe, rules))
}

fn engine_label(e: &str) -> &'static str {
    match e {
        spam::E_HEADERS => "Nagłówki",
        spam::E_RULES => "Reguły",
        spam::E_BAYES => "Bayes",
        _ => "Listy domen",
    }
}

fn join_reasons(votes: &[Vote]) -> String {
    votes.iter().map(|v| format!("{}: {}", engine_label(v.engine), v.reason)).collect::<Vec<_>>().join(" • ")
}

// ---------- Konta IMAP (np. WP) ----------

const MAX_IMAP_MOVES: usize = 20;

/// Początek treści wiadomości z IMAP (pobrany tylko do lokalnej oceny, nigdzie nie wysyłany).
#[derive(Default, Clone)]
pub struct ImapDetail {
    /// Tekst jawny (albo tekst wyciągnięty z HTML), początek wiadomości.
    pub text: String,
    /// Początek HTML (do wyciągnięcia adresów linków).
    pub html: String,
    pub reply_to: String,
    pub attachment_names: Vec<String>,
}

/// Wiadomość ze skrzynki IMAP do oceny: nadawca, temat i (jeśli się udało pobrać) początek treści.
pub struct ImapCand {
    /// Unikalny klucz, np. „imap:konto:uid”.
    pub key: String,
    pub account: String,
    pub folder: String,
    pub uid: u32,
    pub from: String,
    pub subject: String,
    pub starred: bool,
    pub detail: Option<ImapDetail>,
}

/// Czy filtr jest włączony (tylko wtedy warto pobierać początek treści wiadomości).
pub fn imap_filter_active(app: &AppHandle) -> bool {
    Mode::parse(&load_config(app).mode) != Mode::Off
}

/// Czy wiadomość była już oceniona (nie pobieramy jej treści drugi raz).
pub fn imap_seen(app: &AppHandle, st: &SpamState, key: &str) -> bool {
    seen_has(app, st, key)
}

pub struct ImapVerdict {
    pub idx: usize,
    pub reason: String,
}

/// Ocenia wiadomości z IMAP wybranymi silnikami. Zwraca te, które trzeba przenieść do Spamu;
/// podejrzane (tryby „oznaczaj” / „pewne”) trafiają tylko do dziennika, a ich liczba jest drugim wynikiem. Silnik list używa domeny nadawcy
/// (linki w treści nie są pobierane z sieci – oceniana jest tylko ich domena).
pub async fn evaluate_imap(app: &AppHandle, st: &SpamState, http: &reqwest::Client, cands: &[ImapCand]) -> (Vec<ImapVerdict>, usize) {
    let cfg = load_config(app);
    let mode = Mode::parse(&cfg.mode);
    if mode == Mode::Off || cands.is_empty() {
        return (Vec::new(), 0);
    }
    let mut flagged = 0;
    let _g = st.busy.lock().await;
    let Ok((_safe, rules)) = filters_data(app) else { return (Vec::new(), 0) };
    let list = if cfg.lists { ensure_list(app, st, http, &cfg.provider, false).await.ok() } else { None };
    let mut out: Vec<ImapVerdict> = Vec::new();
    for (idx, c) in cands.iter().enumerate() {
        if seen_has(app, st, &c.key) {
            continue;
        }
        let addr = crate::imap_proto::bare_addr(&c.from).to_ascii_lowercase();
        if c.starred || rules.is_allowed(&addr) {
            seen_add(app, st, &c.key);
            continue;
        }
        let d = c.detail.clone().unwrap_or_default();
        let mut votes: Vec<Vote> = Vec::new();
        if cfg.headers {
            // Podszywanie się, podobne domeny, adres odpowiedzi, presja czasu,
            // prośby o hasło i podejrzane linki, bez wyników SPF/DKIM – tych serwer IMAP nie gwarantuje.
            let name = crate::imap_proto::display_name(&c.from);
            let a = crate::phishing::assess(&crate::phishing::Signals {
                from_name: &name,
                from_email: &addr,
                reply_to: &d.reply_to,
                subject: &c.subject,
                auth: crate::phishing::AuthResults::default(),
                body: &d.text,
                html: &d.html,
                attachment_names: d.attachment_names.clone(),
                mine: false,
                blocked: rules.is_blocked(&addr),
                allowed: false,
            });
            votes.extend(spam::headers_vote(a.level.as_str(), &a.reasons));
        }
        if cfg.rules {
            votes.extend(spam::rules_vote(&format!("{} {} {}", c.subject, d.text, c.from), &cfg.custom));
        }
        if cfg.bayes {
            let toks = spam::tokenize(&c.subject, &d.text, &c.from);
            if let Some(p) = with_model(app, st, |m| m.classify(&toks)) {
                votes.extend(spam::bayes_vote(p));
            }
        }
        if let Some(list) = list.as_ref() {
            let mut hosts: Vec<String> = Vec::new();
            for h in spam::extract_hosts(&d.html).into_iter().chain(spam::extract_hosts(&d.text)) {
                if !hosts.contains(&h) && hosts.len() < 300 {
                    hosts.push(h);
                }
            }
            votes.extend(spam::lists_vote(list, spam::domain_of_email(&addr).as_deref(), &hosts));
        }
        match spam::decide(mode, &votes) {
            Decision::Keep => {}
            Decision::Flag => {
                flagged += 1;
                log_add(app, LogEntry::of(c, "flagged", join_reasons(&votes), &c.folder, c.uid));
            }
            Decision::Move => {
                if out.len() >= MAX_IMAP_MOVES {
                    continue; // reszta przy następnym sprawdzeniu
                }
                out.push(ImapVerdict { idx, reason: join_reasons(&votes) });
                continue; // zapamiętamy dopiero po udanym przeniesieniu
            }
        }
        seen_add(app, st, &c.key);
    }
    seen_save(app, st);
    (out, flagged)
}

/// Zapisuje w dzienniku udane przeniesienie wiadomości do Spamu (`folder` i `uid` – gdzie trafiła).
pub fn imap_moved(app: &AppHandle, st: &SpamState, c: &ImapCand, reason: &str, folder: &str, uid: u32) {
    log_add(app, LogEntry::of(c, "moved", reason.to_string(), folder, uid));
    seen_add(app, st, &c.key);
    seen_save(app, st);
}

// ---------- Decyzje użytkownika ----------

/// Wpis dziennika, na który użytkownik może jeszcze zareagować.
pub fn open_entry(app: &AppHandle, id: &str) -> Result<LogEntry, String> {
    read_log(app).into_iter().find(|e| e.id == id && e.open).ok_or_else(|| "Tej decyzji nie można już zmienić.".to_string())
}

/// Zamyka wpis dziennika i uczy filtr decyzją użytkownika.
pub fn decided(app: &AppHandle, st: &SpamState, e: &LogEntry, is_spam: bool) {
    let action = match (is_spam, e.action.as_str()) {
        (true, _) => "spammed",
        (false, "moved") => "restored",
        _ => "dismissed",
    };
    log_close(app, &e.id, action);
    let id: String = format!("i{}{}{}", e.uid, e.account, e.folder).chars().filter(|c| c.is_ascii_alphanumeric()).take(64).collect();
    let item = TrainItem { id, subject: e.subject.clone(), snippet: e.snippet.clone(), participants: e.sender.clone() };
    train_items(app, st, &[item], is_spam);
}

/// Uczy model na podanych przykładach (temat, początek treści, nadawca); identyfikatory chronią przed podwójnym liczeniem.
pub async fn learn(app: &AppHandle, st: &SpamState, spam_items: &[TrainItem], ham_items: &[TrainItem]) {
    let _g = st.busy.lock().await;
    with_model(app, st, |m| {
        for (items, is_spam) in [(spam_items, true), (ham_items, false)] {
            for it in items.iter().filter(|i| valid_id(&i.id)) {
                m.train(&it.id, &spam::tokenize(&it.subject, &it.snippet, &it.participants), is_spam);
            }
        }
    });
    save_model(app, st);
}
