//! Sprawdzanie poczty bez okna aplikacji (Android). Na telefonie działa w osobnym procesie (`:bg`), wywoływane przez
//! Kotlin (`Background.kt`) przez JNI: `check` sprawdza konta i zwraca gotowe teksty powiadomień, `wait` czeka na
//! zgłoszenie nowej poczty (IMAP IDLE). Niczego na serwerze nie zmienia: reguły, filtr spamu i autoodpowiedź robi
//! dalej sama aplikacja. Logika jest wspólna dla wszystkich systemów, więc testuje się ją na komputerze.

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Mutex, OnceLock,
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::{auth, blocklist, commands, dismissed, gmail, imap_io, notify, rules, secrets, store::Store};

/// Starszych nieprzeczytanych nie ogłaszamy (np. gdy po usunięciu nowszych wejdą na pierwszą stronę listy).
const MAX_AGE_MS: i64 = 3 * 86_400_000;

#[derive(Serialize, Deserialize, Clone)]
pub struct Cfg {
    /// Katalog wspólny obu procesów (co już ogłoszono, znacznik widoczności aplikacji).
    pub dir: String,
    pub data_dir: String,
    pub config_dir: String,
    pub notify: bool,
    pub content: bool,
    /// Co sprawdzić: `i` = konta IMAP, `g` = Gmail, puste = wszystko.
    #[serde(default)]
    pub scope: String,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Note {
    pub title: String,
    pub body: String,
}

#[derive(Serialize, Default)]
pub struct Report {
    pub notes: Vec<Note>,
    pub error: Option<String>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

// ---------- co już ogłoszono (wspólne dla aplikacji i procesu w tle) ----------

/// Które z `ids` są nowe od ostatniego sprawdzenia przez którykolwiek proces. `None` = pierwsze sprawdzenie konta.
fn shared_new(dir: &Path, key: &str, ids: &[String]) -> std::io::Result<Option<Vec<String>>> {
    std::fs::create_dir_all(dir)?;
    let lock = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(dir.join("seen.lock"))?;
    lock.lock()?; // zwalnia się razem z plikiem
    let path = dir.join("seen.json");
    let mut all: BTreeMap<String, HashSet<String>> =
        std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut seen = all.remove(key);
    let first = seen.is_none();
    let new = notify::diff_new(&mut seen, ids);
    all.insert(key.to_string(), seen.unwrap_or_default());
    crate::privfs::write_private(&path, &serde_json::to_vec(&all)?).map_err(std::io::Error::other)?;
    Ok(if first { None } else { Some(new) })
}

/// Czy wszystkie `ids` były już widziane przy poprzednim sprawdzeniu.
fn nothing_new(dir: &Path, key: &str, ids: &[String]) -> bool {
    let all: BTreeMap<String, HashSet<String>> =
        std::fs::read(dir.join("seen.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    all.get(key).is_some_and(|seen| ids.iter().all(|i| seen.contains(i)))
}

fn app_dir() -> &'static Mutex<Option<(PathBuf, bool)>> {
    static D: OnceLock<Mutex<Option<(PathBuf, bool)>>> = OnceLock::new();
    D.get_or_init(|| Mutex::new(None))
}

/// Aplikacja: katalog wspólny i to, czy proces w tle powiadamia, gdy jej nie widać.
pub fn set_app_dir(dir: PathBuf, background: bool) {
    if let Ok(mut d) = app_dir().lock() {
        *d = Some((dir, background));
    }
}

/// O których nowych wiadomościach ma powiadomić sama aplikacja. Na komputerze o wszystkich. Na telefonie pomija
/// te, które ogłosił już proces w tle, a gdy aplikacji nie widać – zostawia mu wszystko.
pub fn for_app(key: &str, unread: &[String], new: &[String]) -> Vec<String> {
    let Some((dir, background)) = app_dir().lock().ok().and_then(|d| d.clone()) else { return new.to_vec() };
    if background && !dir.join("visible").exists() {
        return Vec::new();
    }
    match shared_new(&dir, key, unread) {
        Ok(Some(fresh)) => new.iter().filter(|i| fresh.contains(i)).cloned().collect(),
        _ => new.to_vec(),
    }
}

// ---------- sprawdzenie ----------

pub struct Mail {
    pub id: String,
    pub from: String,
    /// Adresy nadawców (małymi literami) do porównania z listą zablokowanych.
    pub addrs: Vec<String>,
    pub subject: String,
    pub date_ms: i64,
    pub risky: bool,
    pub mute: Option<String>,
}

struct Filters {
    blocked: blocklist::Rules,
    rules: Vec<rules::Rule>,
    store: Store,
}

fn build(mails: &[Mail], new: &[String], f: &Filters, content: bool, now: i64) -> Option<Note> {
    let keys: Vec<String> = mails.iter().filter(|m| new.contains(&m.id)).filter_map(|m| m.mute.clone()).collect();
    let muted = f.store.muted_of(&keys).unwrap_or_default();
    let shown: Vec<&Mail> = mails
        .iter()
        .filter(|m| new.contains(&m.id) && now - m.date_ms < MAX_AGE_MS)
        .filter(|m| !m.addrs.iter().any(|a| f.blocked.is_blocked(a)))
        .filter(|m| m.mute.as_ref().map_or(true, |k| !muted.contains(k)))
        // Reguła, która wiadomość przeniesie albo oznaczy jako przeczytaną, wycisza też powiadomienie.
        .filter(|m| {
            let from = format!("{} {}", m.from, m.addrs.join(" "));
            rules::actions_for(&f.rules, &from, &m.subject).iter().all(|a| rules::flag_level(a).is_some())
        })
        .collect();
    let items: Vec<notify::Item> =
        shown.iter().map(|m| notify::Item { sender: &m.from, subject: &m.subject, risky: m.risky }).collect();
    notify::build_text(&items, content).map(|(title, body)| Note { title, body })
}

async fn imap_mails(account: &str) -> Result<Vec<Mail>, String> {
    Ok(imap_io::bg_unread(account)
        .await?
        .into_iter()
        .map(|r| {
            let (_, addr) = gmail::split_address(&r.from);
            Mail {
                id: r.uid.to_string(),
                from: notify::sender_name(&r.from),
                addrs: vec![addr.to_ascii_lowercase()],
                mute: commands::mute_key("i", account, &r.subject),
                subject: r.subject,
                date_ms: r.date_ms,
                risky: false,
            }
        })
        .collect())
}

fn gmail_state() -> &'static auth::AppState {
    static STATE: OnceLock<auth::AppState> = OnceLock::new();
    STATE.get_or_init(auth::AppState::new)
}

async fn gmail_mails(email: &str, cfg: &Cfg, blocked: &blocklist::Rules) -> Result<Vec<Mail>, String> {
    let state = gmail_state();
    let safe = dismissed::load(&Path::new(&cfg.config_dir).join("dismissed.txt"));
    let page = gmail::list_threads(state, "unread", None, email, &gmail::Filters { dismissed: &safe, rules: blocked }).await?;
    Ok(page
        .threads
        .into_iter()
        .map(|t| Mail {
            mute: commands::mute_key("g", email, &t.id),
            addrs: t.senders.split_whitespace().map(|s| s.to_ascii_lowercase()).collect(),
            risky: t.risk.level != "none" && !t.dismissed,
            date_ms: t.last_date_ms,
            id: t.id,
            from: t.participants,
            subject: t.subject,
        })
        .collect())
}

fn prepare_secrets(cfg: &Cfg) {
    #[cfg(target_os = "android")]
    secrets::set_dir(Path::new(&cfg.data_dir).join("vault"));
    let _ = cfg;
}

pub async fn check(cfg: &Cfg) -> Report {
    let mut rep = Report::default();
    if !cfg.notify {
        return rep;
    }
    prepare_secrets(cfg);
    let conf = Path::new(&cfg.config_dir);
    let store = match secrets::get("db_key") {
        Ok(Some(k)) => Store::open_reader(&Path::new(&cfg.data_dir).join("cache"), &k, secrets::get("db_raw").ok().flatten().as_deref()),
        _ => Store::disabled(),
    };
    let f = Filters {
        blocked: blocklist::Rules {
            blocked: blocklist::load_list(&conf.join("blocked.txt")),
            allowed: blocklist::load_list(&conf.join("allowed.txt")),
        },
        rules: store.rules_list().unwrap_or_default(),
        store,
    };
    let mut found: Vec<(String, String, Result<Vec<Mail>, String>)> = Vec::new();
    let imap = if cfg.scope == "g" { Vec::new() } else { imap_io::imap_accounts().unwrap_or_default() };
    for a in imap {
        let r = imap_mails(&a.email).await;
        found.push((format!("i:{}", a.email), a.email, r));
    }
    if let (true, Ok(Some(email))) = (cfg.scope != "i", secrets::get(auth::KEY_EMAIL)) {
        let key = format!("g:{email}");
        // Najpierw jedno małe zapytanie o same identyfikatory; szczegóły tylko, gdy jest coś nowego.
        match gmail::unread_ids(gmail_state()).await {
            Ok(ids) if nothing_new(Path::new(&cfg.dir), &key, &ids) => {}
            Ok(_) => {
                let r = gmail_mails(&email, cfg, &f.blocked).await;
                found.push((key, email, r));
            }
            Err(e) => found.push((key, email, Err(e))),
        }
    }
    for (key, account, res) in found {
        match res {
            Ok(mails) => {
                let ids: Vec<String> = mails.iter().map(|m| m.id.clone()).collect();
                match shared_new(Path::new(&cfg.dir), &key, &ids) {
                    Ok(Some(new)) => rep.notes.extend(build(&mails, &new, &f, cfg.content, now_ms())),
                    Ok(None) => {}
                    Err(e) => rep.error = Some(format!("{account}: {e}")),
                }
            }
            Err(e) => rep.error = Some(format!("{account}: {e}")),
        }
    }
    rep
}

/// Po co obudziło się oczekiwanie (wartości zna też `Background.kt`).
pub const WOKE_NOTHING: i32 = 0;
pub const WOKE_IMAP: i32 = 1;
pub const WOKE_GMAIL: i32 = 2;
/// Brak połączenia z żadnym kontem – sprawdzić wszystko, żeby pokazać błąd.
pub const WOKE_RETRY: i32 = 3;

static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();
static NETWORK_CHANGED: AtomicBool = AtomicBool::new(false);
static FAILS: AtomicU32 = AtomicU32::new(0);

/// Przerywa oczekiwanie. `network`: sieć się zmieniła, więc stare połączenia są martwe.
pub fn wake(network: bool) {
    if network {
        NETWORK_CHANGED.store(true, Ordering::SeqCst);
        FAILS.store(0, Ordering::SeqCst);
        imap_io::bg_forget();
    }
    WAKE.notify_one();
}

/// Przerwa po nieudanych połączeniach: 2, 4, 8, najwyżej 15 minut.
fn backoff(fails: u32) -> Duration {
    Duration::from_secs(60 * (2u64 << fails.min(4)).min(15))
}

/// Czeka na zgłoszenie nowej poczty. Między zgłoszeniami nic nie jest sprawdzane: jedno otwarte połączenie na konto,
/// odnawiane co ok. 24 minuty (serwery zamykają bezczynne po 30). Gmail nie zgłasza poczty sam, więc co 10 minut.
pub async fn wait(cfg: &Cfg) -> i32 {
    prepare_secrets(cfg);
    let accounts = imap_io::imap_accounts().unwrap_or_default();
    let has_gmail = matches!(secrets::get(auth::KEY_EMAIL), Ok(Some(_)));
    let max = Duration::from_secs(if has_gmail { 10 * 60 } else { 24 * 60 });
    let timeout_code = if has_gmail { WOKE_GMAIL } else { WOKE_NOTHING };
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let mut set = tokio::task::JoinSet::new();
    let count = accounts.len();
    for a in accounts {
        let stopped = stopped.clone();
        set.spawn(async move { imap_io::bg_idle(&a.email, max + Duration::from_secs(60), stopped).await });
    }
    let deadline = tokio::time::sleep(max);
    tokio::pin!(deadline);
    let mut failed = 0;
    let mut code = loop {
        tokio::select! {
            _ = &mut deadline => break timeout_code,
            _ = WAKE.notified() => break WOKE_NOTHING,
            r = set.join_next(), if !set.is_empty() => match r {
                Some(Ok(Ok(true))) => break WOKE_IMAP,
                Some(Ok(Ok(false))) => {}
                _ => {
                    failed += 1;
                    if failed == count && !has_gmail {
                        let pause = backoff(FAILS.fetch_add(1, Ordering::SeqCst));
                        tokio::select! {
                            _ = tokio::time::sleep(pause) => {}
                            _ = WAKE.notified() => {}
                        }
                        NETWORK_CHANGED.store(false, Ordering::SeqCst);
                        return WOKE_RETRY;
                    }
                    // Reszta kont czeka dalej, a to spróbujemy połączyć najpóźniej za kwadrans.
                    let soon = tokio::time::Instant::now() + backoff(4);
                    if soon < deadline.deadline() {
                        deadline.as_mut().reset(soon);
                    }
                }
            },
        }
    };
    if failed < count {
        FAILS.store(0, Ordering::SeqCst);
    }
    if NETWORK_CHANGED.swap(false, Ordering::SeqCst) {
        set.abort_all();
        while set.join_next().await.is_some() {}
        imap_io::bg_forget();
        return code;
    }
    // Pozostałe konta kończą IDLE poprawnie i zostawiają otwarte połączenia na następny raz.
    let _ = stop.send(true);
    let _ = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(r) = set.join_next().await {
            if matches!(r, Ok(Ok(true))) {
                code = WOKE_IMAP;
            }
        }
    })
    .await;
    code
}

// ---------- wejście z Kotlina ----------

#[cfg(target_os = "android")]
mod jni_entry {
    use super::{check, wait, Cfg, Report};
    use jni::{
        objects::{JClass, JString},
        sys::{jboolean, jint, jstring},
        JNIEnv,
    };
    use std::{sync::OnceLock, time::Duration};

    fn rt() -> &'static tokio::runtime::Runtime {
        static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
        RT.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().expect("tokio")
        })
    }

    fn cfg(env: &mut JNIEnv, s: &JString) -> Option<Cfg> {
        let text: String = env.get_string(s).ok()?.into();
        serde_json::from_str(&text).ok()
    }

    #[no_mangle]
    pub extern "system" fn Java_pl_rustmail_app_Bg_check(mut env: JNIEnv, _c: JClass, s: JString) -> jstring {
        let c = cfg(&mut env, &s);
        let rep = std::panic::catch_unwind(|| match c {
            Some(c) => rt()
                .block_on(async { tokio::time::timeout(Duration::from_secs(100), check(&c)).await })
                .unwrap_or_else(|_| Report { notes: Vec::new(), error: Some("Przekroczono czas sprawdzania poczty.".into()) }),
            None => Report { notes: Vec::new(), error: Some("Niepoprawna konfiguracja.".into()) },
        })
        .unwrap_or_else(|_| Report { notes: Vec::new(), error: Some("Błąd wewnętrzny.".into()) });
        let json = serde_json::to_string(&rep).unwrap_or_else(|_| "{}".into());
        env.new_string(json).map(|j| j.into_raw()).unwrap_or(std::ptr::null_mut())
    }

    #[no_mangle]
    pub extern "system" fn Java_pl_rustmail_app_Bg_waitMail(mut env: JNIEnv, _c: JClass, s: JString) -> jint {
        let c = cfg(&mut env, &s);
        std::panic::catch_unwind(|| match c {
            Some(c) => rt().block_on(wait(&c)),
            None => {
                std::thread::sleep(Duration::from_secs(120));
                super::WOKE_RETRY
            }
        })
        .unwrap_or(super::WOKE_RETRY)
    }

    #[no_mangle]
    pub extern "system" fn Java_pl_rustmail_app_Bg_wake(_env: JNIEnv, _c: JClass, network: jboolean) {
        let _ = std::panic::catch_unwind(|| super::wake(network != 0));
    }

    #[no_mangle]
    pub extern "system" fn Java_pl_rustmail_app_Bg_close(_env: JNIEnv, _c: JClass) {
        let _ = std::panic::catch_unwind(|| rt().block_on(crate::imap_io::bg_close()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rm-bg-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }
    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }
    fn mail(id: &str, from: &str, addr: &str, subject: &str, date_ms: i64) -> Mail {
        Mail { id: id.into(), from: from.into(), addrs: v(&[addr]), subject: subject.into(), date_ms, risky: false, mute: None }
    }
    fn filters() -> Filters {
        Filters { blocked: blocklist::Rules { blocked: v(&["zly@x.pl"]), allowed: vec![] }, rules: vec![], store: Store::disabled() }
    }

    #[test]
    fn each_mail_is_announced_once_across_processes() {
        let d = tmp("seen");
        assert_eq!(shared_new(&d, "i:a", &v(&["1", "2"])).unwrap(), None);
        assert_eq!(shared_new(&d, "i:a", &v(&["3", "2", "1"])).unwrap(), Some(v(&["3"])));
        assert_eq!(shared_new(&d, "i:a", &v(&["3", "2"])).unwrap(), Some(vec![]));
        assert_eq!(shared_new(&d, "i:b", &v(&["3"])).unwrap(), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    // Jeden test, bo stan aplikacji (katalog) jest wspólny dla całego procesu.
    #[test]
    fn app_leaves_hidden_time_to_background() {
        assert_eq!(for_app("i:a", &v(&["1"]), &v(&["1"])), v(&["1"]));
        let d = tmp("app");
        std::fs::create_dir_all(&d).unwrap();
        set_app_dir(d.clone(), true);
        // Niewidoczna: nic nie ogłasza i niczego nie oznacza jako ogłoszone.
        assert!(for_app("i:a", &v(&["1"]), &v(&["1"])).is_empty());
        assert_eq!(shared_new(&d, "i:a", &v(&["1"])).unwrap(), None);
        // Widoczna: pomija to, co ogłosił proces w tle.
        std::fs::write(d.join("visible"), "1").unwrap();
        assert_eq!(for_app("i:a", &v(&["2", "1"]), &v(&["2", "1"])), v(&["2"]));
        *app_dir().lock().unwrap() = None;
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn note_skips_blocked_old_and_ruled() {
        let now = 10 * 86_400_000;
        let mut f = filters();
        let m = [
            mail("1", "Ala", "ala@x.pl", "Cześć", now - 1000),
            mail("2", "Zły", "zly@x.pl", "Okazja", now - 1000),
            mail("3", "Stary", "s@x.pl", "Dawno", now - MAX_AGE_MS - 1),
        ];
        let n = build(&m, &v(&["1", "2", "3"]), &f, true, now).unwrap();
        assert_eq!((n.title.as_str(), n.body.as_str()), ("Ala", "Cześć"));
        assert_eq!(build(&m, &v(&["1"]), &f, false, now).unwrap().title, "Nowa wiadomość");
        assert!(build(&m, &v(&["2", "3"]), &f, true, now).is_none());
        f.rules = vec![rules::Rule { id: 1, field: "from".into(), needle: "ala@x.pl".into(), action: "archive".into() }];
        assert!(build(&m, &v(&["1"]), &f, true, now).is_none());
    }

    #[test]
    fn gmail_details_only_when_something_is_new() {
        let d = tmp("ids");
        assert!(!nothing_new(&d, "g:a", &v(&["1"])));
        shared_new(&d, "g:a", &v(&["1", "2"])).unwrap();
        assert!(nothing_new(&d, "g:a", &v(&["2"])));
        assert!(!nothing_new(&d, "g:a", &v(&["2", "3"])));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn retry_pause_grows_to_quarter() {
        assert_eq!([0, 1, 2, 3, 4, 40].map(|n| backoff(n).as_secs() / 60), [2, 4, 8, 15, 15, 15]);
    }
}
