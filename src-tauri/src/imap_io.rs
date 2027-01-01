//! Poczta przez IMAP i SMTP (dowolny serwer).
//! Zasady: połączenie tylko szyfrowane (TLS od początku albo STARTTLS) z weryfikacją certyfikatu – bez wyjątków;
//! hasło w systemowym sejfie; otwarte połączenie jest przez chwilę używane ponownie, żeby nie logować się za każdym razem;
//! treść wiadomości jest pobierana bez załączników, a załącznik dopiero po kliknięciu.

use std::sync::Arc;
use std::time::Duration;

use mailparse::{DispositionType, MailHeaderMap, ParsedMail};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, ReadHalf, WriteHalf};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};
use tokio_rustls::TlsConnector;

use crate::imap_proto::{self as p, LIT};
use crate::imap_body::{self as body, Leaf};
use crate::net::AppState;
use crate::notify;
use crate::secrets;
use crate::spam_io::{self, ImapCand, SpamState};
use crate::store::{OutboxItem, Store};
use tauri::State;

const KEY: &str = "imap_accounts";
const OLD_KEY: &str = "imap_account";
const IO_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_LITERAL: usize = 40 * 1024 * 1024;
const PAGE: u32 = 25;
/// Ile wiadomości na jedno sprawdzenie dostaje ocenę z początkiem treści (oszczędza łącze i serwer).
const PREVIEWS_PER_POLL: usize = 15;
const PREVIEW_BYTES: usize = 30_000;

/// Szyfrowanie: od pierwszego bajtu albo włączane poleceniem STARTTLS przed logowaniem. Innych nie ma.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Default, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Sec {
    #[default]
    Tls,
    Starttls,
}

/// Serwery konta. Puste `user` = adres e-mail, puste `smtp_host` = nazwa wyprowadzona z serwera IMAP (starsze konta).
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub host: String,
    #[serde(default = "port_imap")]
    pub port: u16,
    #[serde(default)]
    pub sec: Sec,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub smtp_host: String,
    #[serde(default = "port_smtp")]
    pub smtp_port: u16,
    #[serde(default)]
    pub smtp_sec: Sec,
}

fn port_imap() -> u16 {
    993
}
fn port_smtp() -> u16 {
    465
}

#[derive(Serialize, Deserialize, Clone)]
struct Creds {
    email: String,
    password: String,
    #[serde(flatten)]
    net: Settings,
}

impl Creds {
    fn user(&self) -> &str {
        if self.net.user.is_empty() { &self.email } else { &self.net.user }
    }
    fn smtp_host(&self) -> String {
        if self.net.smtp_host.is_empty() { p::smtp_host(&self.net.host) } else { self.net.smtp_host.clone() }
    }
    /// Konto na serwerach Google (dodane przez IMAP): kopię do Wysłanych zapisuje tam sam serwer.
    fn is_google(&self) -> bool {
        self.net.host.ends_with(".gmail.com")
    }
}

fn save_all(v: &[Creds]) -> Result<(), String> {
    if v.is_empty() {
        secrets::delete(KEY)
    } else {
        secrets::set(KEY, &serde_json::to_string(v).map_err(|e| e.to_string())?)
    }
}

/// Wszystkie zapisane konta IMAP (z jednorazową migracją z dawnego pojedynczego konta).
fn all() -> Result<Vec<Creds>, String> {
    if let Some(j) = secrets::get(KEY)? {
        return Ok(serde_json::from_str(&j).unwrap_or_default());
    }
    if let Some(j) = secrets::get(OLD_KEY)? {
        if let Ok(c) = serde_json::from_str::<Creds>(&j) {
            let v = vec![c];
            save_all(&v)?;
            let _ = secrets::delete(OLD_KEY);
            return Ok(v);
        }
    }
    Ok(Vec::new())
}

fn load(account: &str) -> Result<Creds, String> {
    all()?
        .into_iter()
        .find(|c| c.email.eq_ignore_ascii_case(account))
        .ok_or_else(|| "Nie znaleziono tego konta IMAP – zaloguj się ponownie.".to_string())
}

fn short(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(200).collect()
}

async fn tmo<T>(
    d: Duration,
    f: impl std::future::Future<Output = std::io::Result<T>>,
    what: &str,
) -> Result<T, String> {
    match tokio::time::timeout(d, f).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(format!("{what}: {e}")),
        Err(_) => Err(format!("{what}: przekroczono czas oczekiwania")),
    }
}

/// Wspólna konfiguracja: kolejne połączenia z tym samym serwerem wznawiają sesję TLS zamiast zaczynać od nowa.
fn tls_config() -> Result<Arc<ClientConfig>, String> {
    static CFG: std::sync::OnceLock<Arc<ClientConfig>> = std::sync::OnceLock::new();
    if let Some(c) = CFG.get() {
        return Ok(c.clone());
    }
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    // Testy z prawdziwym serwerem (docs/TESTY_SERWER.md) mają własny urząd certyfikacji. W programie tego nie ma.
    #[cfg(test)]
    if let Some(ca) = std::env::var_os("RUSTMAIL_TEST_CA") {
        roots.add(std::fs::read(ca).unwrap().into()).unwrap();
    }
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("Konfiguracja TLS: {e}"))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(CFG.get_or_init(|| Arc::new(cfg)).clone())
}

struct Resp {
    head: String,
    lits: Vec<Vec<u8>>,
}

struct Reply {
    untagged: Vec<Resp>,
    ok: bool,
    text: String,
}

struct Conn {
    r: BufReader<Box<dyn AsyncRead + Send + Unpin>>,
    w: Box<dyn AsyncWrite + Send + Unpin>,
    n: u32,
    /// Serwer zgłosił nową wiadomość przy okazji innego polecenia (nie w trakcie IDLE).
    news: bool,
    /// Konto, do którego należy połączenie (puste = nie do ponownego użycia).
    key: String,
    /// Połączenie zerwane albo w nieznanym stanie – nie wolno go użyć ponownie.
    dead: bool,
    /// Ostatnie użycie według zegara systemowego (w odróżnieniu od stopera liczy też czas uśpienia komputera).
    used: std::time::SystemTime,
    /// UIDVALIDITY ostatnio wybranego folderu (0 = serwer nie podał).
    validity: u32,
    /// Ostatnio wybrany folder.
    folder: String,
}

/// Otwarte połączenia czekające na następne polecenie z okna. Nieużywane przez `POOL_KEEP` są zamykane.
fn pool() -> &'static std::sync::Mutex<Vec<Conn>> {
    static P: std::sync::Mutex<Vec<Conn>> = std::sync::Mutex::new(Vec::new());
    &P
}
const POOL_KEEP: Duration = Duration::from_secs(150);
const POOL_PER_ACCOUNT: usize = 2;

fn pool_take(key: &str) -> Option<Conn> {
    let mut v = pool().lock().ok()?;
    let i = v.iter().rposition(|c| c.key == key)?;
    Some(v.remove(i))
}

/// Zamyka czekające połączenia konta (po zmianie hasła, serwera albo usunięciu konta).
fn pool_forget(key: &str) {
    if let Ok(mut v) = pool().lock() {
        v.retain(|c| c.key != key);
    }
    if let Ok(mut h) = heads().lock() {
        h.retain(|(a, _), _| a != key);
    }
}

fn pool_put(mut c: Conn) -> Option<Conn> {
    c.used = std::time::SystemTime::now();
    let Ok(mut v) = pool().lock() else { return Some(c) };
    if v.iter().filter(|x| x.key == c.key).count() >= POOL_PER_ACCOUNT {
        return Some(c);
    }
    v.push(c);
    drop(v);
    tokio::spawn(async {
        tokio::time::sleep(POOL_KEEP + Duration::from_secs(1)).await;
        let old: Vec<Conn> = match pool().lock() {
            Ok(mut v) => {
                let (old, keep) = std::mem::take(&mut *v).into_iter().partition(|c| c.unused_for() >= POOL_KEEP);
                *v = keep;
                old
            }
            Err(_) => return,
        };
        for mut c in old {
            let _ = tokio::time::timeout(Duration::from_secs(5), c.cmd("LOGOUT")).await;
        }
    });
    None
}

impl Conn {
    fn new(r: impl AsyncRead + Send + Unpin + 'static, w: impl AsyncWrite + Send + Unpin + 'static) -> Conn {
        Conn {
            r: BufReader::new(Box::new(r)),
            w: Box::new(w),
            n: 0,
            news: false,
            key: String::new(),
            dead: false,
            used: std::time::SystemTime::now(),
            validity: 0,
            folder: String::new(),
        }
    }

    /// Czas od ostatniego użycia; cofnięty zegar liczy się jak długa przerwa.
    fn unused_for(&self) -> Duration {
        self.used.elapsed().unwrap_or(Duration::MAX)
    }

    /// Czy czekające połączenie nadal działa. Zerwane widać od razu; po dłuższej przerwie pytamy serwer.
    async fn alive(&mut self) -> bool {
        match tokio::time::timeout(Duration::ZERO, self.r.fill_buf()).await {
            Ok(Err(_)) => return false,
            Ok(Ok(b)) if b.is_empty() || b.starts_with(b"* BYE") => return false,
            _ => {}
        }
        self.unused_for() < Duration::from_secs(5)
            || matches!(tokio::time::timeout(Duration::from_secs(4), self.cmd("NOOP")).await, Ok(Ok(r)) if r.ok)
    }

    async fn read_resp(&mut self) -> Result<Resp, String> {
        let r = self.read_resp_inner().await;
        self.dead |= r.is_err();
        r
    }

    async fn read_resp_inner(&mut self) -> Result<Resp, String> {
        let mut head = String::new();
        let mut lits: Vec<Vec<u8>> = Vec::new();
        loop {
            let mut buf: Vec<u8> = Vec::new();
            let n = tmo(IO_TIMEOUT, self.r.read_until(b'\n', &mut buf), "Odczyt z serwera").await?;
            if n == 0 {
                return Err("Serwer zamknął połączenie.".to_string());
            }
            if buf.len() > 2_000_000 {
                return Err("Serwer przysłał zbyt długą linię.".to_string());
            }
            let line = String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string();
            if let Some((pos, len)) = p::trailing_literal(&line) {
                if len > MAX_LITERAL {
                    return Err("Wiadomość jest za duża (limit 40 MB).".to_string());
                }
                head.push_str(&line[..pos]);
                head.push(LIT);
                let mut data = vec![0u8; len];
                tmo(IO_TIMEOUT, self.r.read_exact(&mut data), "Odczyt z serwera").await?;
                lits.push(data);
                continue;
            }
            head.push_str(&line);
            return Ok(Resp { head, lits });
        }
    }

    async fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        let r = async {
            tmo(IO_TIMEOUT, self.w.write_all(bytes), "Zapis do serwera").await?;
            tmo(IO_TIMEOUT, self.w.flush(), "Zapis do serwera").await
        }
        .await;
        self.dead |= r.is_err();
        r
    }

    async fn collect(&mut self, tag: &str) -> Result<Reply, String> {
        let prefix = format!("{tag} ");
        let mut untagged: Vec<Resp> = Vec::new();
        loop {
            let r = self.read_resp().await?;
            if let Some(rest) = r.head.strip_prefix(&prefix) {
                let (st, txt) = rest.split_once(' ').unwrap_or((rest, ""));
                return Ok(Reply { untagged, ok: st.eq_ignore_ascii_case("OK"), text: txt.to_string() });
            }
            if r.head.starts_with('+') {
                continue;
            }
            self.news |= p::idle_signals_new(&r.head.to_ascii_uppercase());
            untagged.push(r);
        }
    }

    async fn cmd(&mut self, text: &str) -> Result<Reply, String> {
        self.n += 1;
        let tag = format!("A{:04}", self.n);
        self.send(format!("{tag} {text}\r\n").as_bytes()).await?;
        self.collect(&tag).await
    }

    /// Polecenie złożone z tekstu i literałów (wartości z polskimi znakami). Każdy literał jest wysyłany
    /// dopiero po zgłoszeniu gotowości przez serwer (`+`), a polecenie kończy się po ostatnim fragmencie.
    async fn ok_parts(&mut self, prefix: &str, parts: &[p::SPart]) -> Result<Reply, String> {
        self.n += 1;
        let tag = format!("A{:04}", self.n);
        let want = format!("{tag} ");
        let mut line = format!("{tag} {prefix}");
        for part in parts {
            match part {
                p::SPart::Text(t) => line.push_str(t),
                p::SPart::Lit(v) => {
                    line.push_str(&format!("{{{}}}\r\n", v.len()));
                    self.send(line.as_bytes()).await?;
                    loop {
                        let r = self.read_resp().await?;
                        if r.head.starts_with('+') {
                            break;
                        }
                        if r.head.starts_with(&want) {
                            return Err("Serwer odrzucił zapytanie.".to_string());
                        }
                    }
                    self.send(v.as_bytes()).await?;
                    line = String::new();
                }
            }
        }
        line.push_str("\r\n");
        self.send(line.as_bytes()).await?;
        let r = self.collect(&tag).await?;
        if r.ok {
            Ok(r)
        } else {
            Err(format!("Serwer odrzucił zapytanie: {}", short(&r.text)))
        }
    }

    async fn ok(&mut self, text: &str) -> Result<Reply, String> {
        let r = self.cmd(text).await?;
        if r.ok {
            Ok(r)
        } else {
            Err(format!("Serwer odrzucił polecenie: {}", short(&r.text)))
        }
    }

    /// IMAP IDLE: serwer sam zgłasza zmiany w wybranym folderze. Czeka najwyżej `max`; zwraca `true`,
    /// gdy przyszła nowa wiadomość (EXISTS/RECENT). Na koniec zawsze kończy IDLE poleceniem DONE.
    async fn idle_wait(&mut self, max: Duration) -> Result<bool, String> {
        self.idle_until(max, None).await
    }

    /// Jak `idle_wait`, ale kończy też (poprawnie, poleceniem DONE) po sygnale `stop` – połączenie zostaje do użycia.
    async fn idle_until(&mut self, max: Duration, mut stop: Option<tokio::sync::watch::Receiver<bool>>) -> Result<bool, String> {
        // Zgłoszenie mogło przyjść w trakcie poprzedniego polecenia (np. pobierania listy).
        let mut news = std::mem::take(&mut self.news);
        self.n += 1;
        let tag = format!("A{:04}", self.n);
        let done_prefix = format!("{tag} ");
        self.send(format!("{tag} IDLE\r\n").as_bytes()).await?;
        loop {
            let r = self.read_resp().await?;
            if r.head.starts_with('+') {
                break;
            }
            if r.head.starts_with(&done_prefix) {
                return Err("Serwer odrzucił tryb IDLE.".to_string());
            }
            // Poczta, która przyszła od ostatniego polecenia, bywa zgłaszana jeszcze przed potwierdzeniem IDLE.
            news |= p::idle_signals_new(&r.head.to_ascii_uppercase());
        }
        let deadline = tokio::time::Instant::now() + max;
        while !news {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                break;
            }
            let mut buf: Vec<u8> = Vec::new();
            let stopped = async {
                match stop.as_mut() {
                    Some(s) => {
                        let _ = s.wait_for(|v| *v).await;
                    }
                    None => std::future::pending().await,
                }
            };
            let got = tokio::select! {
                r = tokio::time::timeout(left, self.r.read_until(b'\n', &mut buf)) => r,
                _ = stopped => break,
            };
            match got {
                Err(_) => break,
                Ok(Err(e)) => return Err(format!("Odczyt z serwera: {e}")),
                Ok(Ok(0)) => return Err("Serwer zamknął połączenie.".to_string()),
                Ok(Ok(_)) => {
                    let line = String::from_utf8_lossy(&buf).to_ascii_uppercase();
                    if line.starts_with("* BYE") {
                        return Err("Serwer zakończył połączenie.".to_string());
                    }
                    if p::idle_signals_new(&line) {
                        news = true;
                        break;
                    }
                }
            }
        }
        self.send(b"DONE\r\n").await?;
        self.collect(&tag).await?;
        Ok(std::mem::take(&mut self.news) || news)
    }

    /// Koniec polecenia z okna: połączenie czeka na następne. Zbędne albo zepsute jest zamykane w tle.
    async fn bye(self) {
        if self.dead {
            return;
        }
        let rest = if self.key.is_empty() { Some(self) } else { pool_put(self) };
        if let Some(mut c) = rest {
            tokio::spawn(async move {
                let _ = tokio::time::timeout(Duration::from_secs(5), c.cmd("LOGOUT")).await;
            });
        }
    }

    async fn select(&mut self, folder: &str) -> Result<u32, String> {
        let r = self.ok(&format!("SELECT {}", p::quote(folder)?)).await?;
        // EXISTS w odpowiedzi na SELECT to stan skrzynki, a nie nowa wiadomość.
        self.news = false;
        self.folder = folder.to_string();
        self.validity = r.untagged.iter().find_map(|u| p::uid_validity(&u.head)).unwrap_or(0);
        Ok(r.untagged.iter().filter_map(|u| p::parse_exists(&u.head)).last().unwrap_or(0))
    }
}

async fn tcp_connect(host: &str, port: u16) -> Result<TcpStream, String> {
    if !p::valid_host(host) || port == 0 {
        return Err("Niepoprawna nazwa serwera lub port.".to_string());
    }
    match tokio::time::timeout(Duration::from_secs(15), TcpStream::connect((host, port))).await {
        Ok(Ok(s)) => Ok(s),
        Ok(Err(e)) => Err(format!("Nie można połączyć z serwerem {host}: {e}")),
        Err(_) => Err(format!("Serwer {host} nie odpowiada.")),
    }
}

async fn tls_wrap(host: &str, tcp: TcpStream) -> Result<TlsStream<TcpStream>, String> {
    let name = ServerName::try_from(host.to_string()).map_err(|_| "Niepoprawna nazwa serwera.".to_string())?;
    tokio::time::timeout(Duration::from_secs(20), TlsConnector::from(tls_config()?).connect(name, tcp))
        .await
        .map_err(|_| format!("Błąd bezpiecznego połączenia (TLS) z {host}: przekroczono czas oczekiwania"))?
        .map_err(|e| {
            let hint = if e.to_string().contains("certificate") {
                " Certyfikat serwera jest niezaufany albo wystawiony na inną nazwę – sprawdź adres serwera u dostawcy poczty."
            } else {
                ""
            };
            format!("Błąd bezpiecznego połączenia (TLS) z {host}: {e}.{hint}")
        })
}

async fn tls_connect(host: &str, port: u16) -> Result<TlsStream<TcpStream>, String> {
    tls_wrap(host, tcp_connect(host, port).await?).await
}

const NO_STARTTLS: &str = "Serwer nie pozwolił włączyć szyfrowania (STARTTLS). Bez szyfrowania RustMail się nie łączy.";

/// STARTTLS: w jawnej części połączenia wysyłamy wyłącznie prośbę o szyfrowanie – nigdy loginu ani hasła.
/// Dane dosłane przez kogoś po drodze przed rozpoczęciem szyfrowania przerywają połączenie (ochrona przed wstrzyknięciem).
async fn starttls(host: &str, port: u16, for_smtp: bool) -> Result<TlsStream<TcpStream>, String> {
    async fn line(r: &mut BufReader<TcpStream>) -> Result<String, String> {
        let mut buf = Vec::new();
        let n = tmo(Duration::from_secs(20), (&mut *r).take(4096).read_until(b'\n', &mut buf), "Odczyt z serwera").await?;
        if n == 0 || buf.last() != Some(&b'\n') {
            return Err("Serwer zamknął połączenie.".to_string());
        }
        Ok(String::from_utf8_lossy(&buf).trim_end().to_string())
    }
    /// Ostatnia linia odpowiedzi SMTP (wcześniejsze mają myślnik po kodzie).
    async fn smtp(r: &mut BufReader<TcpStream>, code: u16) -> Result<(), String> {
        for _ in 0..100 {
            let l = line(r).await?;
            match p::parse_smtp_line(&l) {
                Some((c, true, _)) if c == code => {}
                Some((c, false, _)) if c == code => return Ok(()),
                _ => return Err(NO_STARTTLS.to_string()),
            }
        }
        Err(NO_STARTTLS.to_string())
    }
    async fn say(r: &mut BufReader<TcpStream>, text: &[u8]) -> Result<(), String> {
        tmo(Duration::from_secs(20), r.get_mut().write_all(text), "Zapis do serwera").await
    }
    let mut r = BufReader::new(tcp_connect(host, port).await?);
    if for_smtp {
        smtp(&mut r, 220).await?;
        say(&mut r, b"EHLO rustmail.local\r\n").await?;
        smtp(&mut r, 250).await?;
        say(&mut r, b"STARTTLS\r\n").await?;
        smtp(&mut r, 220).await?;
    } else {
        if !line(&mut r).await?.starts_with("* OK") {
            return Err("Serwer nie odpowiedział jak serwer IMAP.".to_string());
        }
        say(&mut r, b"A0 STARTTLS\r\n").await?;
        loop {
            let l = line(&mut r).await?;
            if l.starts_with("* ") {
                continue;
            }
            if l.to_ascii_uppercase().starts_with("A0 OK") {
                break;
            }
            return Err(NO_STARTTLS.to_string());
        }
    }
    if !r.buffer().is_empty() {
        return Err(NO_STARTTLS.to_string());
    }
    tls_wrap(host, r.into_inner()).await
}

async fn secure(host: &str, port: u16, sec: Sec, smtp: bool) -> Result<TlsStream<TcpStream>, String> {
    match sec {
        Sec::Tls => tls_connect(host, port).await,
        Sec::Starttls => starttls(host, port, smtp).await,
    }
}

fn plain_token(c: &Creds) -> String {
    let mut v = vec![0u8];
    v.extend_from_slice(c.user().as_bytes());
    v.push(0);
    v.extend_from_slice(c.password.as_bytes());
    crate::compose::base64_encode(&v)
}

/// Połączenie z kontem: czekające z poprzedniego polecenia albo nowe.
async fn open(c: &Creds) -> Result<Conn, String> {
    while let Some(mut conn) = pool_take(&c.email) {
        if conn.alive().await {
            return Ok(conn);
        }
    }
    connect(c).await
}

async fn connect(c: &Creds) -> Result<Conn, String> {
    let (r, w) = tokio::io::split(secure(&c.net.host, c.net.port, c.net.sec, false).await?);
    let mut conn = Conn::new(r, w);
    // Przy STARTTLS powitanie było jeszcze przed szyfrowaniem.
    if c.net.sec == Sec::Tls {
        let greet = conn.read_resp().await?;
        if !(greet.head.starts_with("* OK") || greet.head.starts_with("* PREAUTH")) {
            return Err("Serwer nie odpowiedział jak serwer IMAP.".to_string());
        }
    }
    let r = match (p::quote(c.user()), p::quote(&c.password)) {
        (Ok(u), Ok(pw)) => conn.cmd(&format!("LOGIN {u} {pw}")).await?,
        // Polskie znaki w haśle: LOGIN ich nie przenosi, więc ten sam komplet danych idzie jako base64.
        _ => {
            conn.send(b"AUTH AUTHENTICATE PLAIN\r\n").await?;
            let first = conn.read_resp().await?;
            if first.head.starts_with('+') {
                conn.send(format!("{}\r\n", plain_token(c)).as_bytes()).await?;
                conn.collect("AUTH").await?
            } else {
                Reply { untagged: Vec::new(), ok: false, text: first.head }
            }
        }
    };
    if !r.ok {
        let hint = p::known_servers(&c.email).map(|k| k.3).unwrap_or("Niektóre serwery wymagają osobnego hasła do programów pocztowych i włączenia dostępu przez IMAP w ustawieniach poczty.");
        return Err(format!("Serwer odrzucił logowanie ({}). Sprawdź adres, login i hasło. {hint}", short(&r.text)));
    }
    conn.key = c.email.clone();
    Ok(conn)
}

// ---------- Polecenia dla interfejsu ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImapAccount {
    pub email: String,
    pub host: String,
}

#[tauri::command]
pub fn imap_accounts() -> Result<Vec<ImapAccount>, String> {
    Ok(all()?.into_iter().map(|c| ImapAccount { email: c.email, host: c.net.host }).collect())
}

/// Co wiadomo o dostawcy na podstawie samego adresu (bez sieci).
#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub settings: Option<Settings>,
    pub hint: Option<&'static str>,
    /// Powód, dla którego tego konta nie da się dodać.
    pub blocked: Option<&'static str>,
}

fn known_settings(email: &str) -> Option<Settings> {
    p::known_servers(email).map(|(host, smtp, port, _)| Settings {
        host: host.to_string(),
        port: 993,
        sec: Sec::Tls,
        user: String::new(),
        smtp_host: smtp.to_string(),
        smtp_port: port,
        smtp_sec: if port == 587 { Sec::Starttls } else { Sec::Tls },
    })
}

#[tauri::command]
pub fn imap_preset(email: String) -> Preset {
    Preset { settings: known_settings(&email), hint: p::known_servers(&email).map(|k| k.3), blocked: p::unsupported(&email) }
}

/// Szuka serwerów własnej domeny pod typowymi nazwami (imap., mail., poczta.…). Liczą się tylko serwery z ważnym
/// certyfikatem na tę nazwę. Hasło nie jest tu używane, a o domenę nie pytamy żadnej obcej usługi.
#[tauri::command]
pub async fn imap_detect(email: String) -> Result<Settings, String> {
    if let Some(s) = known_settings(&email) {
        return Ok(s);
    }
    let domain = email.rsplit('@').next().unwrap_or("").trim().to_ascii_lowercase();
    if !p::valid_host(&domain) {
        return Err("Podaj poprawny adres e-mail.".to_string());
    }
    async fn first(hosts: Vec<String>, tries: &'static [(u16, Sec)], smtp: bool) -> Option<(String, u16, Sec)> {
        for &(port, sec) in tries {
            let jobs: Vec<_> = hosts
                .iter()
                .cloned()
                .map(|h| {
                    tokio::spawn(async move {
                        tokio::time::timeout(Duration::from_secs(8), secure(&h, port, sec, smtp)).await.is_ok_and(|r| r.is_ok())
                    })
                })
                .collect();
            let mut hit = None;
            for (h, j) in hosts.iter().zip(jobs) {
                if j.await.unwrap_or(false) && hit.is_none() {
                    hit = Some((h.clone(), port, sec));
                }
            }
            if hit.is_some() {
                return hit;
            }
        }
        None
    }
    let (imap, smtp) = tokio::join!(
        first(p::guess_hosts(&domain, &["imap", "mail", "poczta", ""]), &[(993, Sec::Tls), (143, Sec::Starttls)], false),
        first(p::guess_hosts(&domain, &["smtp", "mail", "poczta", ""]), &[(465, Sec::Tls), (587, Sec::Starttls)], true),
    );
    let (host, port, sec) = imap.ok_or("Nie udało się znaleźć serwerów tej domeny. Wpisz je ręcznie – adresy podaje dostawca poczty.")?;
    let (smtp_host, smtp_port, smtp_sec) = smtp.unwrap_or((String::new(), 465, Sec::Tls));
    Ok(Settings { host, port, sec, user: String::new(), smtp_host, smtp_port, smtp_sec })
}

/// Serwery zapisanego konta (bez hasła) – do edycji.
#[tauri::command]
pub fn imap_settings(account: String) -> Result<Settings, String> {
    let c = load(&account)?;
    Ok(Settings { smtp_host: c.smtp_host(), ..c.net })
}

/// Dodaje konto albo zapisuje zmiany w istniejącym (puste hasło = bez zmiany). Zapis następuje dopiero po udanym
/// zalogowaniu do serwera odbierania i wysyłania. `receive_only` pomija sprawdzenie wysyłania.
#[tauri::command]
pub async fn imap_login(email: String, password: String, settings: Option<Settings>, receive_only: bool) -> Result<ImapAccount, String> {
    let email = email.trim().to_string();
    if !email.contains('@') || email.len() > 120 || safe_addr(&email).is_err() {
        return Err("Podaj poprawny adres e-mail.".to_string());
    }
    if let Some(why) = p::unsupported(&email) {
        return Err(why.to_string());
    }
    let mut net = match settings.filter(|s| !s.host.trim().is_empty()) {
        Some(s) => s,
        None => imap_detect(email.clone()).await?,
    };
    net.host = net.host.trim().to_ascii_lowercase();
    net.smtp_host = net.smtp_host.trim().to_ascii_lowercase();
    net.user = net.user.trim().to_string();
    if !p::valid_host(&net.host) {
        return Err("Niepoprawna nazwa serwera IMAP.".to_string());
    }
    if net.smtp_host.is_empty() && !receive_only {
        return Err("Wpisz serwer SMTP (do wysyłania).".to_string());
    }
    if !net.smtp_host.is_empty() && !p::valid_host(&net.smtp_host) {
        return Err("Niepoprawna nazwa serwera SMTP.".to_string());
    }
    if net.user.len() > 200 || net.user.chars().any(char::is_control) {
        return Err("Niepoprawny login.".to_string());
    }
    let mut list = all()?;
    let old = list.iter().find(|c| c.email.eq_ignore_ascii_case(&email));
    // Wielkość liter adresu zostaje taka, jak przy pierwszym dodaniu – używają jej klucze zapisanych danych.
    let email = old.map(|c| c.email.clone()).unwrap_or(email);
    let password = match (password.is_empty(), old) {
        (false, _) => password,
        (true, Some(c)) => c.password.clone(),
        (true, None) => return Err("Podaj hasło.".to_string()),
    };
    let creds = Creds { email: email.clone(), password, net };
    pool_forget(&email);
    connect(&creds).await.map_err(|e| format!("Odbieranie (IMAP): {e}"))?.bye().await;
    if !receive_only {
        smtp_login(&creds).await.map_err(|e| format!("Wysyłanie (SMTP): {e}"))?.quit().await;
    }
    let host = creds.net.host.clone();
    match list.iter_mut().find(|c| c.email == email) {
        Some(c) => *c = creds,
        None => list.push(creds),
    }
    save_all(&list)?;
    Ok(ImapAccount { email, host })
}

#[tauri::command]
pub fn imap_logout(store: State<'_, Store>, account: String) -> Result<(), String> {
    let mut list = all()?;
    list.retain(|c| !c.email.eq_ignore_ascii_case(&account));
    save_all(&list)?;
    pool_forget(&account);
    // Wiadomości czekające w kolejce tego konta nie zostają na dysku po wylogowaniu.
    let _ = store.purge_outbox(&outbox_key(&account));
    let _ = store.prio_purge(&format!("i:{account}:"));
    let _ = store.start_delete(&format!("i:{account}"));
    let _ = store.mail_purge(&account);
    ram().lock().map(|mut r| r.retain(|m| m.account != account)).ok();
    validities().lock().map(|mut v| v.retain(|(a, _), _| *a != account)).ok();
    Ok(())
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub name: String,
    pub label: String,
    pub role: String,
}

/// Liczba wiadomości z odpowiedzi `* STATUS "folder" (MESSAGES n)`.
fn status_messages(head: &str) -> Option<u32> {
    let pos = head.find("MESSAGES ")?;
    let digits: String = head[pos + 9..].chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// Dwa foldery o tej samej roli (np. „Wersje robocze” i „Szkice”): zostaje jeden (ten z atrybutem serwera,
/// inaczej pierwszy). Drugi znika z listy, jeśli jest pusty; jeśli ma wiadomości, zostaje jako zwykły folder.
async fn dedupe_roles(conn: &mut Conn, out: &mut Vec<Folder>, flagged: &[String]) {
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

type FolderCache = std::collections::HashMap<String, (std::time::Instant, Vec<Folder>)>;
fn folder_cache() -> &'static std::sync::Mutex<FolderCache> {
    static C: std::sync::OnceLock<std::sync::Mutex<FolderCache>> = std::sync::OnceLock::new();
    C.get_or_init(Default::default)
}

fn forget_folders(key: &str) {
    if let Ok(mut c) = folder_cache().lock() {
        c.remove(key);
    }
}

/// Lista folderów z ostatnich 10 minut (rzadko się zmienia), a bez niej prosto z serwera.
async fn folders_of(conn: &mut Conn) -> Result<Vec<Folder>, String> {
    if let Ok(c) = folder_cache().lock() {
        if let Some((_, f)) = c.get(&conn.key).filter(|(t, _)| t.elapsed() < Duration::from_secs(600)) {
            return Ok(f.clone());
        }
    }
    list_folders(conn).await
}

async fn list_folders(conn: &mut Conn) -> Result<Vec<Folder>, String> {
    let out = list_folders_inner(conn).await?;
    if let (false, Ok(mut c)) = (conn.key.is_empty(), folder_cache().lock()) {
        c.insert(conn.key.clone(), (std::time::Instant::now(), out.clone()));
    }
    Ok(out)
}

async fn list_folders_inner(conn: &mut Conn) -> Result<Vec<Folder>, String> {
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

const OFF_FOLDERS: &str = "#foldery";

/// Zapamiętuje wynik, gdy tryb offline jest włączony.
fn off_save<T: Serialize>(store: &Store, account: &str, what: &str, v: &T) {
    if store.enabled() {
        if let Ok(j) = serde_json::to_string(v) {
            let _ = store.off_put(account, what, &j);
        }
    }
}

/// Zapamiętany wynik – tylko przy braku połączenia i włączonym trybie offline.
fn off_load<T: serde::de::DeserializeOwned>(store: &Store, account: &str, what: &str, err: &str) -> Option<T> {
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

async fn make_folder(conn: &mut Conn, name: &str) -> Result<Folder, String> {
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

fn clip(s: String, max: usize) -> String {
    s.chars().filter(|c| !c.is_control() || *c == ' ').take(max).collect()
}

fn date_ms(v: Option<String>) -> i64 {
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
fn save_page(store: &Store, account: &str, folder: &str, p: &Page) {
    let known = validities().lock().ok().and_then(|mut v| v.insert((account.to_string(), folder.to_string()), p.validity));
    let before = known.or_else(|| store.enabled().then(|| store.off_get(account, folder)).flatten().and_then(|j| serde_json::from_str::<Page>(&j).ok()).map(|o| o.validity));
    if before.is_some_and(|b| b != 0 && p.validity != 0 && b != p.validity) {
        ram().lock().map(|mut r| r.retain(|m| m.account != account || m.folder != folder)).ok();
        let _ = store.mail_purge_folder(account, folder);
    }
    off_save(store, account, folder, p);
}

type Validities = std::collections::HashMap<(String, String), u32>;
fn validities() -> &'static std::sync::Mutex<Validities> {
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

fn off_page(store: &Store, account: &str, folder: &str, err: &str) -> Option<Page> {
    off_load::<Page>(store, account, folder, err).map(|p| Page { next: None, offline: true, ..p })
}

/// Odłożone wiadomości są ukryte do swojej pory.
fn hide_snoozed(store: &Store, account: &str, folder: &str, page: &mut Page) {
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
struct Heads {
    validity: u32,
    rows: std::collections::BTreeMap<u32, Row>,
}
type HeadMap = std::collections::HashMap<(String, String), Heads>;
const HEADS_PER_FOLDER: usize = 400;
const HEADS_FOLDERS: usize = 30;

fn heads() -> &'static std::sync::Mutex<HeadMap> {
    static H: std::sync::OnceLock<std::sync::Mutex<HeadMap>> = std::sync::OnceLock::new();
    H.get_or_init(Default::default)
}

fn heads_put(conn: &Conn, rows: &[Row]) {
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
fn heads_of(conn: &Conn) -> Option<std::collections::BTreeMap<u32, Row>> {
    let all = heads().lock().ok()?;
    let h = all.get(&(conn.key.clone(), conn.folder.clone()))?;
    (conn.validity != 0 && h.validity == conn.validity && !h.rows.is_empty()).then(|| h.rows.clone())
}

/// Przeniesione wiadomości: ich kopie pod starymi numerami są już bezużyteczne.
fn forget_moved(store: &Store, account: &str, folder: &str, uids: &[u32]) {
    if let Ok(mut h) = heads().lock() {
        if let Some(h) = h.get_mut(&(account.to_string(), folder.to_string())) {
            h.rows.retain(|u, _| !uids.contains(u));
        }
    }
    ram().lock().map(|mut r| r.retain(|m| m.account != account || m.folder != folder || !uids.contains(&m.uid))).ok();
    let _ = store.mail_drop(account, folder, uids);
}

/// Wiersze pierwszej strony: oznaczenia zawsze świeże z serwera, nagłówki tylko dla nieznanych wiadomości.
async fn refresh_rows(conn: &mut Conn, prefix: &str) -> Result<Vec<Row>, String> {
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

async fn fetch_rows(conn: &mut Conn, prefix: &str) -> Result<Vec<Row>, String> {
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

async fn list_inner(conn: &mut Conn, folder: &str, offset: u32) -> Result<Page, String> {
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
async fn harvest_folder(conn: &mut Conn, folder: &str, count: u32) -> Result<Vec<(String, String, String)>, String> {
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

async fn search_inner(conn: &mut Conn, folder: &str, query: &str) -> Result<Page, String> {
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

async fn counts_inner(conn: &mut Conn) -> Result<Vec<Count>, String> {
    let folders = folders_of(conn).await?;
    counts_of(conn, &folders).await
}

async fn counts_of(conn: &mut Conn, folders: &[Folder]) -> Result<Vec<Count>, String> {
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
fn safe_key(account: &str, folder: &str, uid: u32, message_id: &str) -> String {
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
fn assess_imap(m: &Msg, rules: &crate::blocklist::Rules) -> crate::mailtext::Risk {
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
fn att_name(part: &ParsedMail) -> Option<String> {
    let cd = part.get_content_disposition();
    let fname = cd.params.get("filename").or_else(|| part.ctype.params.get("name")).cloned();
    if cd.disposition == DispositionType::Attachment || fname.is_some() {
        Some(fname.unwrap_or_else(|| "załącznik".to_string()))
    } else {
        None
    }
}

/// Zawartość załącznika o danym numerze (w kolejności, w jakiej `walk` je wylicza).
fn find_att(part: &ParsedMail, counter: &mut usize, want: usize) -> Option<Vec<u8>> {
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
async fn apply_rules_all(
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

const ATT_SEARCH_MESSAGES: u32 = 25;
const ATT_SEARCH_MAX_BYTES: usize = 2 * 1024 * 1024;
const ATT_SEARCH_BUDGET: Duration = Duration::from_secs(45);

fn is_text_attachment(name: &str, ctype: &str) -> bool {
    let n = name.to_lowercase();
    ctype.starts_with("text/")
        || ["txt", "csv", "tsv", "md", "log", "json", "xml", "html", "htm", "ini", "ics", "yml", "yaml"]
            .iter()
            .any(|e| n.ends_with(&format!(".{e}")))
}

/// Czy któryś tekstowy załącznik (txt, csv, json…) zawiera frazę (małe/duże litery bez znaczenia).
fn attachments_contain(part: &ParsedMail, needle: &str) -> bool {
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

async fn search_att_inner(conn: &mut Conn, folder: &str, needle: &str) -> Result<Page, String> {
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
async fn att_search_one(conn: &mut Conn, folder: &str, uid: u32, needle: &str) -> bool {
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

async fn fetch_raw(conn: &mut Conn, folder: &str, uid: u32) -> Result<Vec<u8>, String> {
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
async fn fetch_preview(conn: &mut Conn, folder: &str, uid: u32, bytes: usize) -> Result<spam_io::ImapDetail, String> {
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

fn walk(part: &ParsedMail, text: &mut String, html: &mut String, atts: &mut Vec<Att>) {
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

async fn attachment_inner(conn: &mut Conn, folder: &str, uid: u32, index: usize) -> Result<Option<Vec<u8>>, String> {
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

/// Mniejsze wiadomości szybciej pobrać w całości niż pytać o ich budowę.
const WHOLE_MAX: usize = 120_000;

/// Rozmiar i części wiadomości. `None` = trzeba pobrać całość (mała, podpisana, zaszyfrowana albo nietypowa).
async fn structure(conn: &mut Conn, uid: u32) -> Option<(Vec<String>, Vec<Leaf>)> {
    let r = conn.cmd(&format!("UID FETCH {uid} (UID FLAGS RFC822.SIZE BODYSTRUCTURE)")).await.ok().filter(|r| r.ok)?;
    let items = r.untagged.iter().filter_map(|u| body::fetch_items(&u.head, &u.lits)).find(|i| i.iter().any(|(k, _)| k == "BODYSTRUCTURE"))?;
    let get = |name: &str| items.iter().find(|(k, _)| k == name).map(|(_, v)| v);
    if get("RFC822.SIZE")?.size()? <= WHOLE_MAX {
        return None;
    }
    Some((get("FLAGS")?.words(), body::leaves(get("BODYSTRUCTURE")?)?))
}

/// Wskazane fragmenty wiadomości (np. `HEADER`, `1.MIME`, `2`) w tej samej kolejności. `None`, gdy czegoś brakuje.
async fn sections(conn: &mut Conn, uid: u32, names: &[String]) -> Option<Vec<Vec<u8>>> {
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

struct Fetched {
    flags: Vec<String>,
    header: Vec<u8>,
    text: String,
    html: String,
    atts: Vec<Att>,
}

/// Nagłówki, treść i spis załączników bez pobierania samych załączników.
async fn fetch_light(conn: &mut Conn, uid: u32) -> Option<Fetched> {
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

async fn fetch_whole(conn: &mut Conn, uid: u32) -> Result<Fetched, String> {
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
struct RamMail {
    account: String,
    folder: String,
    uid: u32,
    json: String,
}
const RAM_MAX: usize = 4 * 1024 * 1024;
const RAM_ONE: usize = 1024 * 1024;

fn ram() -> &'static std::sync::Mutex<std::collections::VecDeque<RamMail>> {
    static R: std::sync::Mutex<std::collections::VecDeque<RamMail>> = std::sync::Mutex::new(std::collections::VecDeque::new());
    &R
}

fn ram_put(account: &str, folder: &str, uid: u32, json: &str) {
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

fn ram_get(account: &str, folder: &str, uid: u32) -> Option<String> {
    ram().lock().ok()?.iter().find(|m| m.uid == uid && m.account == account && m.folder == folder).map(|m| m.json.clone())
}

/// Ocena ryzyka i „fałszywy alarm” – zawsze według aktualnych list nadawców, także dla kopii.
fn judge(app: &tauri::AppHandle, account: &str, folder: &str, m: &mut Msg) {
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
fn keep_copy(store: &Store, account: &str, folder: &str, m: &Msg) {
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

async fn check_inner(conn: &mut Conn, folder: &str, uid: u32, message_id: &str) -> Result<Check, String> {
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

async fn prefetch_inner(conn: &mut Conn, creds: &Creds, folder: &str, uid: u32) -> Result<Option<Msg>, String> {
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

async fn get_inner(conn: &mut Conn, creds: &Creds, folder: &str, uid: u32) -> Result<Msg, String> {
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

fn build_msg(creds: &Creds, uid: u32, f: Fetched) -> Result<Msg, String> {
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
const ACT_MAX: usize = 1000;
const ACT_CHUNK: usize = 200;

fn check_uids(uids: &[u32]) -> Result<(), String> {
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
async fn move_msgs(conn: &mut Conn, folder: &str, uids: &[u32], target: &str) -> Result<Vec<(u32, u32)>, String> {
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

async fn act_inner(conn: &mut Conn, folder: &str, uids: &[u32], action: &str) -> Result<ActOut, String> {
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
const SENDER_SPAM_CAP: usize = 500;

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

async fn sender_spam_inner(conn: &mut Conn, email: &str, apply: bool) -> Result<SenderSpamOut, String> {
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

/// Nagłówki wiadomości potrzebne autoodpowiedzi (nazwy małymi literami); folder musi być wybrany.
async fn reply_headers(conn: &mut Conn, uid: u32) -> Result<Vec<(String, String)>, String> {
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

fn spam_key(account: &str, uid: u32) -> String {
    format!("imap:{account}:{uid}")
}

fn cand(account: &str, folder: &str, r: &Row, detail: Option<spam_io::ImapDetail>) -> ImapCand {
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
const SCAN_PREVIEWS: usize = 40;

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

async fn scan_account(conn: &mut Conn, app: &tauri::AppHandle, state: &AppState, spam: &SpamState, account: &str, out: &mut ScanOutcome) -> Result<(), String> {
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

async fn role_folder(conn: &mut Conn, role: &str) -> Result<String, String> {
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
async fn poll_inner(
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

struct Smtp {
    r: BufReader<ReadHalf<TlsStream<TcpStream>>>,
    w: WriteHalf<TlsStream<TcpStream>>,
}

impl Smtp {
    async fn reply(&mut self) -> Result<(u16, String), String> {
        let mut text = String::new();
        loop {
            let mut buf: Vec<u8> = Vec::new();
            let n = tmo(IO_TIMEOUT, self.r.read_until(b'\n', &mut buf), "Odczyt z serwera SMTP").await?;
            if n == 0 {
                return Err("Serwer SMTP zamknął połączenie.".to_string());
            }
            let line = String::from_utf8_lossy(&buf).trim_end().to_string();
            let Some((code, more, t)) = p::parse_smtp_line(&line) else {
                return Err("Niepoprawna odpowiedź serwera SMTP.".to_string());
            };
            text.push_str(&t);
            text.push('\n');
            if !more {
                return Ok((code, text));
            }
        }
    }

    async fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        tmo(IO_TIMEOUT, self.w.write_all(bytes), "Zapis do serwera SMTP").await?;
        tmo(IO_TIMEOUT, self.w.flush(), "Zapis do serwera SMTP").await
    }

    async fn expect(&mut self, cmd: &str, ok: &[u16]) -> Result<String, String> {
        self.write(format!("{cmd}\r\n").as_bytes()).await?;
        let (code, text) = self.reply().await?;
        if ok.contains(&code) {
            Ok(text)
        } else {
            Err(format!("Serwer SMTP odrzucił polecenie ({code}): {}", short(&text)))
        }
    }
}

impl Smtp {
    async fn quit(mut self) {
        let _ = tokio::time::timeout(Duration::from_secs(5), self.expect("QUIT", &[221])).await;
    }
}

fn safe_addr(a: &str) -> Result<&str, String> {
    if a.is_empty() || a.chars().any(|c| c.is_control() || c.is_whitespace() || c == '<' || c == '>') {
        return Err("Niepoprawny adres.".to_string());
    }
    Ok(a)
}

/// Połączenie z serwerem wysyłania po udanym zalogowaniu.
async fn smtp_login(c: &Creds) -> Result<Smtp, String> {
    let tls = secure(&c.smtp_host(), c.net.smtp_port, c.net.smtp_sec, true).await?;
    let (r, w) = tokio::io::split(tls);
    let mut s = Smtp { r: BufReader::new(r), w };
    // Przy STARTTLS powitanie było jeszcze przed szyfrowaniem.
    if c.net.smtp_sec == Sec::Tls && s.reply().await?.0 != 220 {
        return Err("Serwer SMTP nie odpowiedział poprawnie.".to_string());
    }
    let caps = s.expect("EHLO rustmail.local", &[250]).await?.to_ascii_uppercase();
    let b64 = |x: &[u8]| crate::compose::base64_encode(x);
    let login_err = |e: String| {
        let hint = p::known_servers(&c.email).map(|k| k.3).unwrap_or("Sprawdź login i hasło oraz czy konto pozwala na wysyłanie przez programy pocztowe.");
        format!("Logowanie do serwera SMTP nie powiodło się ({e}). {hint}")
    };
    let methods: Vec<&str> = caps.lines().filter_map(|l| l.trim().strip_prefix("AUTH").map(|r| r.trim_start_matches('='))).flat_map(str::split_whitespace).collect();
    if methods.contains(&"PLAIN") {
        s.expect(&format!("AUTH PLAIN {}", plain_token(c)), &[235]).await.map_err(login_err)?;
    } else if methods.contains(&"LOGIN") {
        s.expect("AUTH LOGIN", &[334]).await.map_err(login_err)?;
        s.expect(&b64(c.user().as_bytes()), &[334]).await.map_err(login_err)?;
        s.expect(&b64(c.password.as_bytes()), &[235]).await.map_err(login_err)?;
    } else {
        return Err("Serwer SMTP nie obsługuje logowania hasłem (PLAIN ani LOGIN).".to_string());
    }
    Ok(s)
}

async fn smtp_send(c: &Creds, rcpts: &[String], data: &[u8]) -> Result<(), String> {
    let mut s = smtp_login(c).await?;
    s.expect(&format!("MAIL FROM:<{}>", safe_addr(&c.email)?), &[250]).await?;
    for a in rcpts {
        s.expect(&format!("RCPT TO:<{}>", safe_addr(a)?), &[250, 251]).await?;
    }
    s.expect("DATA", &[354]).await?;
    s.write(&p::dot_stuff(data)).await?;
    let (code, text) = s.reply().await?;
    if code != 250 {
        return Err(format!("Serwer SMTP nie przyjął wiadomości ({code}): {}", short(&text)));
    }
    s.quit().await;
    Ok(())
}

async fn append_sent(conn: &mut Conn, folder: &str, raw: &[u8]) -> Result<(), String> {
    append_msg(conn, folder, "\\Seen", None, raw).await.map(|_| ())
}

/// Dopisuje wiadomość do folderu (`when` = data otrzymania, domyślnie teraz). Zwraca jej numer UID, jeśli serwer go poda (rozszerzenie UIDPLUS).
async fn append_msg(conn: &mut Conn, folder: &str, flags: &str, when: Option<i64>, raw: &[u8]) -> Result<Option<u32>, String> {
    conn.n += 1;
    let tag = format!("A{:04}", conn.n);
    let date = when.map(|t| format!("\"{}\" ", p::append_date(t))).unwrap_or_default();
    conn.send(format!("{tag} APPEND {} ({flags}) {date}{{{}}}\r\n", p::quote(folder)?, raw.len()).as_bytes()).await?;
    let want = format!("{tag} ");
    loop {
        let r = conn.read_resp().await?;
        if r.head.starts_with('+') {
            break;
        }
        if r.head.starts_with(&want) {
            return Err(format!("Serwer odrzucił zapis do folderu: {}", short(r.head.strip_prefix(&want).unwrap_or(""))));
        }
    }
    let mut data = raw.to_vec();
    data.extend_from_slice(b"\r\n");
    conn.send(&data).await?;
    let r = conn.collect(&tag).await?;
    if r.ok {
        Ok(p::resp_uid(&r.text, "APPENDUID"))
    } else {
        Err(format!("Serwer odrzucił zapis do folderu: {}", short(&r.text)))
    }
}

// ---------- Wersje robocze (folder „Wersje robocze” na serwerze) ----------

async fn drafts_folder(conn: &mut Conn) -> Result<String, String> {
    let folders = folders_of(conn).await?;
    folders.iter().find(|f| f.role == "drafts").map(|f| f.name.clone()).ok_or_else(|| "Nie znaleziono folderu Wersje robocze na serwerze.".to_string())
}

async fn delete_uid(conn: &mut Conn, folder: &str, uid: u32) -> Result<(), String> {
    conn.select(folder).await?;
    conn.ok(&format!("UID STORE {uid} +FLAGS (\\Deleted)")).await?;
    let _ = conn.cmd(&format!("UID EXPUNGE {uid}")).await;
    Ok(())
}

/// Zapisuje wersję roboczą na serwerze (zastępując poprzednią, jeśli podano jej numer). Zwraca numer UID (0 = nieznany).
#[tauri::command]
pub async fn imap_save_draft(account: String, msg: crate::commands::OutgoingDto, old_uid: Option<u32>) -> Result<u32, String> {
    let creds = load(&account)?;
    let body = crate::commands::prepare(&msg, &creds.email, false)?;
    let token = format!("{}-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0), std::process::id());
    let mut raw = format!("X-RustMail-Draft: {token}\r\n").into_bytes();
    raw.extend_from_slice(&body);
    let mut conn = open(&creds).await?;
    let res = async {
        let folder = drafts_folder(&mut conn).await?;
        let mut uid = append_msg(&mut conn, &folder, "\\Draft \\Seen", None, &raw).await?;
        if uid.is_none() {
            // Serwer nie podał numeru – znajdujemy zapisaną wersję po własnym nagłówku.
            conn.select(&folder).await?;
            let r = conn.ok(&format!("UID SEARCH HEADER X-RustMail-Draft {}", p::quote(&token)?)).await?;
            for u in &r.untagged {
                if let Some(rest) = u.head.strip_prefix("* SEARCH") {
                    uid = rest.split_whitespace().filter_map(|x| x.parse::<u32>().ok()).max();
                }
            }
        }
        if let (Some(old), Some(new)) = (old_uid, uid) {
            if old != new && old > 0 {
                let _ = delete_uid(&mut conn, &folder, old).await;
            }
        }
        Ok(uid.unwrap_or(0))
    }
    .await;
    conn.bye().await;
    res
}

/// Usuwa wersję roboczą z serwera (po wysłaniu albo odrzuceniu).
#[tauri::command]
pub async fn imap_delete_draft(account: String, uid: u32) -> Result<(), String> {
    if uid == 0 {
        return Ok(());
    }
    let creds = load(&account)?;
    let mut conn = open(&creds).await?;
    let res = async {
        let folder = drafts_folder(&mut conn).await?;
        delete_uid(&mut conn, &folder, uid).await
    }
    .await;
    conn.bye().await;
    res
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendResult {
    pub warning: Option<String>,
}

/// Wysyła gotową wiadomość (zbudowaną przez `prepare`) i próbuje zapisać kopię w Wysłanych.
/// Odbiorcy są odczytywani z nagłówków To/Cc/Bcc, więc ta sama ścieżka obsługuje wysyłkę z kolejki.
async fn send_raw(creds: &Creds, raw: &[u8]) -> Result<SendResult, String> {
    let mut rcpts = crate::compose::parse_recipients(&p::recipient_headers(raw))?;
    rcpts.sort();
    rcpts.dedup();
    if rcpts.is_empty() {
        return Err("Podaj co najmniej jednego odbiorcę.".to_string());
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let nonce: String = crate::net::random_urlsafe(12).chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let domain = creds.email.rsplit('@').next().unwrap_or("rustmail.local");
    let prepared = p::smtp_prepare(raw, &format!("{secs}.{nonce}@{domain}"), &p::rfc2822_date(secs));
    smtp_send(creds, &rcpts, &prepared).await?;
    if creds.is_google() {
        return Ok(SendResult { warning: None });
    }
    // Kopia w folderze Wysłane (serwery SMTP same jej nie zapisują). Niepowodzenie nie cofa wysłania.
    let warning = match save_copy(creds, &prepared).await {
        Ok(()) => None,
        Err(e) => Some(format!("Wiadomość wysłano, ale nie zapisano kopii w Wysłanych: {e}")),
    };
    Ok(SendResult { warning })
}

#[tauri::command]
pub async fn imap_send(account: String, msg: crate::commands::OutgoingDto) -> Result<SendResult, String> {
    let creds = load(&account)?;
    let raw = crate::commands::prepare(&msg, &creds.email, true)?;
    send_raw(&creds, &raw).await
}

// ---------- Kolejka „Do wysłania” (gdy nie ma połączenia z serwerem) ----------
// Kolejka leży w zaszyfrowanej bazie lokalnej (osobny klucz każdego konta).
// Do kolejki trafia tylko wiadomość, której wysyłka nie zaczęła się z powodu braku połączenia, i to dopiero po
// zgodzie użytkownika. Błąd po rozpoczęciu wysyłki nie jest ponawiany automatycznie (ryzyko dwukrotnego wysłania).

pub(crate) fn outbox_key(account: &str) -> String {
    format!("imap:{}", account.to_ascii_lowercase())
}

#[tauri::command]
pub async fn imap_outbox_queue(store: State<'_, Store>, account: String, msg: crate::commands::OutgoingDto) -> Result<i64, String> {
    let creds = load(&account)?;
    let raw = crate::commands::prepare(&msg, &creds.email, true)?;
    let subject: String = crate::compose::clean_header_value(&msg.subject).chars().take(200).collect();
    store.enqueue(
        &outbox_key(&account),
        &crate::commands::recipients_summary(&msg),
        &subject,
        msg.draft_id.as_deref().filter(|d| !d.is_empty()),
        &raw,
    )
}

#[tauri::command]
pub fn imap_schedule_message(
    store: State<'_, Store>,
    account: String,
    msg: crate::commands::OutgoingDto,
    send_at_ms: i64,
) -> Result<i64, String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    crate::later::check_time(send_at_ms, now)?;
    let creds = load(&account)?;
    let raw = crate::commands::prepare(&msg, &creds.email, true)?;
    let subject: String = crate::compose::clean_header_value(&msg.subject).chars().take(200).collect();
    store.sched_add(
        &outbox_key(&account),
        send_at_ms,
        &crate::commands::recipients_summary(&msg),
        &subject,
        msg.draft_id.as_deref().filter(|d| !d.is_empty()),
        &raw,
    )
}

#[tauri::command]
pub fn imap_outbox_list(store: State<'_, Store>, account: String) -> Result<Vec<OutboxItem>, String> {
    store.list_outbox(&outbox_key(&account))
}

#[tauri::command]
pub fn imap_outbox_retry(store: State<'_, Store>, account: String, id: i64) -> Result<(), String> {
    store.retry_outbox(&outbox_key(&account), id)
}

#[tauri::command]
pub fn imap_outbox_delete(store: State<'_, Store>, account: String, id: i64) -> Result<(), String> {
    store.delete_outbox(&outbox_key(&account), id)
}

/// Wysyła czekające wiadomości tego konta, od najstarszej. Brak połączenia przerywa pętlę (wiadomość wraca
/// do kolejki); inny błąd oznacza wiadomość jako nieudaną i nie jest ponawiany automatycznie.
#[tauri::command]
pub async fn imap_outbox_flush(store: State<'_, Store>, account: String) -> Result<crate::commands::FlushResult, String> {
    let key = outbox_key(&account);
    let mut out = crate::commands::FlushResult { sent: 0, failed: 0 };
    if store.list_outbox(&key)?.iter().all(|i| i.state != "queued") {
        return Ok(out);
    }
    let creds = load(&account)?;
    for _ in 0..60 {
        let Some(m) = store.claim_next(&key)? else { break };
        match send_raw(&creds, &m.raw).await {
            Ok(_) => {
                store.delete_outbox(&key, m.id)?;
                out.sent += 1;
                if let Some(uid) = m.draft_id.as_deref().and_then(|d| d.parse::<u32>().ok()) {
                    let _ = imap_delete_draft(account.clone(), uid).await;
                }
            }
            Err(e) if p::is_connect_error(&e) => {
                store.set_outbox_state(&key, m.id, "queued", None)?;
                break;
            }
            Err(e) => {
                store.set_outbox_state(&key, m.id, "failed", Some(&e))?;
                out.failed += 1;
            }
        }
    }
    Ok(out)
}

async fn save_copy(creds: &Creds, raw: &[u8]) -> Result<(), String> {
    let mut conn = open(creds).await?;
    let res = async {
        let folders = folders_of(&mut conn).await?;
        let sent = folders.iter().find(|f| f.role == "sent").ok_or("Nie znaleziono folderu Wysłane.")?;
        append_sent(&mut conn, &sent.name, raw).await
    }
    .await;
    conn.bye().await;
    res
}

// ---------- IMAP IDLE: natychmiastowe zgłoszenia nowej poczty ----------
//
// Dla wskazanych kont utrzymujemy jedno połączenie w trybie IDLE na skrzynce odbiorczej. Serwer sam zgłasza
// nową wiadomość, a interfejs dostaje zdarzenie `imap-new` z adresem konta i od razu sprawdza pocztę zwykłą
// drogą (reguły, filtr spamu, powiadomienia). To tylko sygnał – nic nie jest tu pobierane ani zapisywane.
// Interfejs decyduje, które konta mają IDLE (np. tylko aktywne, gdy okno jest otwarte – jak przy sprawdzaniu).
// Serwer bez IDLE po prostu zostaje przy sprawdzaniu co minutę.

fn idle_wanted() -> &'static std::sync::Mutex<Vec<String>> {
    static W: std::sync::OnceLock<std::sync::Mutex<Vec<String>>> = std::sync::OnceLock::new();
    W.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}
fn idle_changed() -> &'static tokio::sync::Notify {
    static N: tokio::sync::Notify = tokio::sync::Notify::const_new();
    &N
}
/// Konta, które w tej chwili mają działające połączenie IDLE.
static IDLE_ON: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn idle_active(account: &str) -> bool {
    IDLE_ON.lock().is_ok_and(|v| v.iter().any(|a| a == account))
}

/// Wpis na liście `IDLE_ON`; znika razem z sesją, także po błędzie albo przerwaniu.
struct IdleMark(String);

impl IdleMark {
    fn new(account: &str) -> IdleMark {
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

static IDLE_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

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

async fn idle_supervisor(app: tauri::AppHandle) {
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
async fn idle_account(app: tauri::AppHandle, account: String) {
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
async fn idle_session(app: &tauri::AppHandle, account: &str) -> Result<bool, String> {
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
fn bg_totals() -> &'static std::sync::Mutex<std::collections::HashMap<String, u32>> {
    static T: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, u32>>> = std::sync::OnceLock::new();
    T.get_or_init(Default::default)
}

/// Połączenie z wybraną skrzynką odbiorczą, używane ponownie: nowe logowanie (TLS, hasło, foldery) kosztuje
/// najwięcej transferu i baterii.
struct BgConn {
    conn: Conn,
    inbox: String,
    idle: bool,
}

fn bg_pool() -> &'static std::sync::Mutex<std::collections::HashMap<String, BgConn>> {
    static P: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, BgConn>>> = std::sync::OnceLock::new();
    P.get_or_init(Default::default)
}

fn bg_take(account: &str) -> Option<BgConn> {
    bg_pool().lock().ok()?.remove(account)
}

fn bg_put(account: &str, c: BgConn) {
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

async fn bg_connect(account: &str) -> Result<BgConn, String> {
    let creds = load(account)?;
    let mut conn = open(&creds).await?;
    let caps = conn.ok("CAPABILITY").await?;
    let idle = caps.untagged.iter().any(|u| p::has_capability(&u.head, "IDLE"));
    let folders = list_folders(&mut conn).await?;
    let inbox = folders.iter().find(|f| f.role == "inbox").map(|f| f.name.clone()).unwrap_or_else(|| "INBOX".to_string());
    Ok(BgConn { conn, inbox, idle })
}

fn bg_seen_total(account: &str, total: u32) -> Option<u32> {
    bg_totals().lock().ok().and_then(|mut t| t.insert(account.to_string(), total))
}

/// Nieprzeczytane z pierwszej strony skrzynki odbiorczej.
pub async fn bg_unread(account: &str) -> Result<Vec<Row>, String> {
    let page = {
        let reused = match bg_take(account) {
            Some(mut c) => list_inner(&mut c.conn, &c.inbox, 0).await.ok().map(|p| (c, p)),
            None => None,
        };
        // Zapamiętane połączenie mogło paść w międzyczasie – wtedy jedno nowe.
        let (c, page) = match reused {
            Some(x) => x,
            None => {
                let mut c = bg_connect(account).await?;
                let page = list_inner(&mut c.conn, &c.inbox, 0).await?;
                (c, page)
            }
        };
        bg_put(account, c);
        page
    };
    bg_seen_total(account, page.total);
    Ok(page.rows.into_iter().filter(|r| r.unread).collect())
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

#[cfg(test)]
mod idle_tests {
    use super::*;

    /// Serwer z podanymi odpowiedziami: po każdej odebranej linii wysyła następną porcję.
    fn server(replies: Vec<&'static str>) -> (Conn, tokio::task::JoinHandle<Vec<String>>) {
        let (a, b) = tokio::io::duplex(4096);
        let (r, w) = tokio::io::split(a);
        let conn = Conn::new(r, w);
        let job = tokio::spawn(async move {
            let (r, mut w) = tokio::io::split(b);
            let mut r = BufReader::new(r);
            let mut got = Vec::new();
            for reply in replies {
                let mut l = String::new();
                r.read_line(&mut l).await.unwrap();
                got.push(l.trim().to_string());
                w.write_all(reply.as_bytes()).await.unwrap();
            }
            got
        });
        (conn, job)
    }

    const LONG: Duration = Duration::from_secs(20);

    #[tokio::test]
    async fn stop_ends_idle_cleanly_and_connection_is_reusable() {
        let (mut c, job) = server(vec!["+ idling\r\n", "A0001 OK\r\n", "* 5 EXISTS\r\nA0002 OK\r\n", "+ idling\r\n* 6 EXISTS\r\n", "A0003 OK\r\n"]);
        let (tx, rx) = tokio::sync::watch::channel(false);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let _ = tx.send(true);
            std::future::pending::<()>().await;
        });
        assert!(!c.idle_until(LONG, Some(rx)).await.unwrap());
        assert_eq!(c.select("INBOX").await.unwrap(), 5);
        assert!(c.idle_until(LONG, None).await.unwrap());
        assert_eq!(job.await.unwrap(), ["A0001 IDLE", "DONE", "A0002 SELECT \"INBOX\"", "A0003 IDLE", "DONE"]);
    }

    #[tokio::test]
    async fn mail_announced_during_another_command_is_not_lost() {
        let (mut c, _job) = server(vec!["* 7 EXISTS\r\nA0001 OK\r\n", "+ idling\r\n", "A0002 OK\r\n", "+ idling\r\n", "A0003 OK\r\n"]);
        c.cmd("NOOP").await.unwrap();
        assert!(c.idle_until(LONG, None).await.unwrap());
        // Zgłoszone raz – następne czekanie jest już spokojne.
        assert!(!c.idle_until(Duration::from_millis(50), None).await.unwrap());
    }

    #[tokio::test]
    async fn closed_connection_is_an_error() {
        let (mut c, _job) = server(vec!["+ idling\r\n"]);
        assert!(c.idle_until(LONG, None).await.is_err());
    }
}

#[cfg(test)]
mod account_tests {
    use super::*;

    #[test]
    fn accounts_saved_by_older_versions_still_work() {
        let old = r#"[{"email":"a@wp.pl","password":"x","host":"imap.wp.pl"}]"#;
        let c = serde_json::from_str::<Vec<Creds>>(old).unwrap().remove(0);
        assert_eq!((c.user(), c.smtp_host().as_str()), ("a@wp.pl", "smtp.wp.pl"));
        assert_eq!((c.net.port, c.net.smtp_port, c.net.sec, c.net.smtp_sec), (993, 465, Sec::Tls, Sec::Tls));
        let back: Creds = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert!(back.net == c.net && back.password == "x");
    }

    #[test]
    fn offline_copies_are_used_only_without_connection() {
        let dir = std::env::temp_dir().join(format!("rm-offio-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = Store::open(&dir, &"k".repeat(43));
        let row = Row { uid: 5, from: "A <a@x.pl>".into(), subject: "T".into(), date_ms: 1, unread: true, starred: false, thread_key: "k".into() };
        let page = Page { rows: vec![row], next: Some(25), total: 30, offline: false, validity: 1 };
        let down = "Nie można połączyć z serwerem imap.x.pl: brak sieci";
        off_save(&s, "a@x.pl", "INBOX", &page);
        assert!(off_page(&s, "a@x.pl", "INBOX", down).is_none(), "tryb offline wyłączony");
        s.set_enabled(true).unwrap();
        off_save(&s, "a@x.pl", "INBOX", &page);
        let p = off_page(&s, "a@x.pl", "INBOX", down).unwrap();
        assert_eq!((p.rows[0].uid, p.next, p.offline), (5, None, true));
        assert!(off_page(&s, "a@x.pl", "INBOX", "Serwer odrzucił logowanie").is_none());
        let m = Msg {
            uid: 5, from: "A".into(), to: String::new(), cc: String::new(), subject: "T".into(), date_ms: 1, message_id: String::new(),
            references: String::new(), reply_to: String::new(), text: "treść".into(), html: String::new(), attachments: vec![], unread: false,
            starred: false, unsubscribe: None, auth: "verified".into(), verifier: "wp".into(), checks: Some(Default::default()),
            risk: crate::mailtext::Risk { level: "none".into(), score: 0, reasons: vec![] }, offline: false, safe_key: "w1".into(), dismissed: false,
        };
        let back: Msg = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!((back.text.as_str(), back.auth.as_str()), ("treść", "verified"));
        // Kopia z wersji 1.16 (bez wyniku weryfikacji) daje się odczytać, ale widać, że jest niepełna.
        let mut old = serde_json::to_value(&m).unwrap();
        old.as_object_mut().unwrap().remove("checks");
        assert!(serde_json::from_value::<Msg>(old).unwrap().checks.is_none());
        // Przenumerowany folder: kopie treści znikają, bo numery wskazywałyby inne wiadomości.
        keep_copy(&s, "a@x.pl", "INBOX", &m);
        save_page(&s, "a@x.pl", "INBOX", &page);
        assert!(s.mail_get("a@x.pl", "INBOX", 5).is_some() && ram_get("a@x.pl", "INBOX", 5).is_some());
        save_page(&s, "a@x.pl", "INBOX", &Page { validity: 2, ..page });
        assert!(s.mail_get("a@x.pl", "INBOX", 5).is_none() && ram_get("a@x.pl", "INBOX", 5).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn presets_and_login_data() {
        let s = known_settings("x@icloud.com").unwrap();
        assert_eq!((s.smtp_port, s.smtp_sec), (587, Sec::Starttls));
        let c = Creds { email: "x@f.pl".into(), password: "zażółć".into(), net: Settings { user: "jan".into(), ..s } };
        assert_eq!(c.user(), "jan");
        assert_eq!(plain_token(&c), crate::compose::base64_encode("\0jan\0zażółć".as_bytes()));
    }
}

/// Testy z prawdziwym serwerem IMAP/SMTP; uruchamiane ręcznie według docs/TESTY_SERWER.md.
#[cfg(test)]
mod live_tests {
    use super::*;

    fn creds(user: &str, password: &str, sec: Sec) -> Creds {
        let tls = sec == Sec::Tls;
        Creds {
            email: "jan@rmtest.pl".into(),
            password: password.into(),
            net: Settings {
                host: "imap.rmtest.pl".into(),
                port: if tls { 993 } else { 143 },
                sec,
                user: user.into(),
                smtp_host: "smtp.rmtest.pl".into(),
                smtp_port: if tls { 465 } else { 587 },
                smtp_sec: sec,
            },
        }
    }

    #[tokio::test]
    #[ignore]
    async fn logs_in_with_both_kinds_of_encryption() {
        for c in [creds("", "tajne", Sec::Tls), creds("", "tajne", Sec::Starttls), creds("janek", "żółć 1", Sec::Tls), creds("janek", "żółć 1", Sec::Starttls)] {
            let mut conn = connect(&c).await.unwrap();
            assert!(conn.select("INBOX").await.is_ok());
            smtp_login(&c).await.unwrap().quit().await;
        }
        assert!(connect(&creds("", "zle", Sec::Tls)).await.err().unwrap().contains("odrzucił logowanie"));
        assert!(smtp_login(&creds("", "zle", Sec::Starttls)).await.err().unwrap().contains("Logowanie"));
        // Nazwa spoza certyfikatu i pomylone szyfrowanie nie przechodzą.
        let mut c = creds("", "tajne", Sec::Tls);
        c.net.host = "poczta.rmtest.pl".into();
        assert!(connect(&c).await.err().unwrap().contains("Certyfikat"));
        c.net = Settings { host: "imap.rmtest.pl".into(), port: 993, sec: Sec::Starttls, ..c.net };
        assert!(connect(&c).await.is_err());
        let s = imap_detect("jan@rmtest.pl".into()).await.unwrap();
        assert_eq!((s.host.as_str(), s.port, s.smtp_host.as_str(), s.smtp_port), ("imap.rmtest.pl", 993, "smtp.rmtest.pl", 465));
    }

    #[tokio::test]
    #[ignore]
    async fn light_download_gives_the_same_mail_as_whole() {
        let c = creds("", "tajne", Sec::Tls);
        let mut conn = connect(&c).await.unwrap();
        let (mut light, mut total) = (0, 0);
        let dir = std::env::var("RUSTMAIL_TEST_MAILS").unwrap();
        let folder = "Testy";
        let _ = conn.cmd("DELETE Testy").await;
        conn.ok("CREATE Testy").await.unwrap();
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).collect();
        files.sort();
        for f in files {
            let raw = std::fs::read(&f).unwrap();
            let uid = append_msg(&mut conn, folder, "\\Flagged", Some(1_000_000_000), &raw).await.unwrap().unwrap();
            conn.select(folder).await.unwrap();
            let b = fetch_whole(&mut conn, uid).await.unwrap();
            total += 1;
            let Some(a) = fetch_light(&mut conn, uid).await else { continue };
            light += 1;
            // Ostatni koniec wiersza należy do granicy części, a nie do treści.
            assert_eq!(a.text.trim_end(), b.text.trim_end(), "{f:?}");
            assert_eq!(a.html.trim_end(), b.html.trim_end(), "{f:?}");
            assert_eq!(a.flags, b.flags, "{f:?}");
            let (ha, hb) = (mailparse::parse_headers(&a.header).unwrap().0, mailparse::parse_headers(&b.header).unwrap().0);
            assert_eq!(ha.len(), hb.len());
            assert_eq!(ha.get_first_value("Subject"), hb.get_first_value("Subject"));
            let n = |v: &[Att]| v.iter().map(|a| (a.name.clone(), a.mime.clone())).collect::<Vec<_>>();
            assert_eq!(n(&a.atts), n(&b.atts), "{f:?}");
            let whole = mailparse::parse_mail(&raw).unwrap();
            for (i, x) in b.atts.iter().enumerate() {
                let one = attachment_inner(&mut conn, folder, uid, i).await.unwrap().unwrap();
                let mut want = find_att(&whole, &mut 0, i).unwrap();
                // Wyjęte z całości załączniki tekstowe miały doklejony koniec wiersza z granicy części.
                if want.len() == one.len() + 2 && want.ends_with(b"\r\n") {
                    want.truncate(one.len());
                }
                assert!(one == want, "{f:?} {i}");
                assert!(one.len().abs_diff(a.atts[i].size) <= 60 + x.size / 30, "{f:?}: {} / {}", one.len(), a.atts[i].size);
            }
            assert!(attachment_inner(&mut conn, folder, uid, b.atts.len()).await.unwrap().is_none());
        }
        println!("bez załączników: {light} z {total}");
        assert!(light >= 6);
        conn.ok("DELETE Testy").await.unwrap();
    }

    #[tokio::test]
    #[ignore]
    async fn connection_is_reused_and_replaced_when_broken() {
        let c = Creds { email: "pool@rmtest.pl".into(), net: Settings { user: "jan@rmtest.pl".into(), ..creds("", "", Sec::Tls).net }, password: "tajne".into() };
        let mut a = open(&c).await.unwrap();
        a.select("INBOX").await.unwrap();
        let n = a.n;
        a.bye().await;
        let mut b = open(&c).await.unwrap();
        assert!(b.n == n, "to samo połączenie");
        let _ = b.cmd("LOGOUT").await;
        b.bye().await;
        // Serwer zamknął połączenie – następne polecenie dostaje nowe, bez błędu.
        let mut d = open(&c).await.unwrap();
        assert!(d.n < n + 2 && d.select("INBOX").await.is_ok());
        let f = folders_of(&mut d).await.unwrap();
        let role = |r: &str| f.iter().find(|f| f.role == r).map(|f| f.label.clone());
        assert_eq!((role("sent"), role("spam")), (Some("Wysłane".into()), Some("Spam".into())));
        d.bye().await;
        pool_forget(&c.email);
        assert!(pool_take(&c.email).is_none());
    }

    #[tokio::test]
    #[ignore]
    async fn folders_import_search_and_moving() {
        let mut conn = connect(&creds("", "tajne", Sec::Tls)).await.unwrap();
        let _ = conn.cmd(&format!("DELETE {}", p::quote(&p::mutf7_encode("Import żółć")).unwrap())).await;
        let f = make_folder(&mut conn, "Import żółć").await.unwrap();
        assert_eq!(f.label, "Import żółć");
        assert_eq!(make_folder(&mut conn, "import ŻÓŁĆ").await.unwrap().name, f.name);
        let dir = std::env::var("RUSTMAIL_TEST_MAILS").unwrap();
        for m in ["00.eml", "06.eml"] {
            append_msg(&mut conn, &f.name, "\\Seen", Some(1_600_000_000), &std::fs::read(format!("{dir}/{m}")).unwrap()).await.unwrap();
        }
        let page = list_inner(&mut conn, &f.name, 0).await.unwrap();
        assert_eq!((page.rows.len(), page.rows[0].unread), (2, false));
        // Fraza jest tylko w załączniku dane.csv pierwszej wiadomości.
        let hit = search_att_inner(&mut conn, &f.name, "treść;1").await.unwrap();
        assert_eq!(hit.rows.iter().map(|r| r.uid).collect::<Vec<_>>(), [page.rows[1].uid]);
        assert_eq!(search_inner(&mut conn, &f.name, "temat:Zażółć").await.unwrap().rows.len(), 2);
        assert!(!fetch_preview(&mut conn, &f.name, page.rows[0].uid, 12_000).await.unwrap().text.is_empty());
        // Cała paczka jednym poleceniem; nieistniejący numer nie przeszkadza, a pary numerów pozwalają cofnąć.
        let all = [page.rows[0].uid, page.rows[1].uid, 9_999];
        let to = act_inner(&mut conn, &f.name, &all, "spam").await.unwrap();
        assert_eq!((to.folder.as_deref(), to.uids.len()), (Some("Spam"), 2));
        let back = move_msgs(&mut conn, "Spam", &to.uids.iter().map(|x| x.1).collect::<Vec<_>>(), &f.name).await.unwrap();
        assert_eq!(back.len(), 2);
        let page = list_inner(&mut conn, &f.name, 0).await.unwrap();
        assert!(page.rows.len() == 2 && page.validity > 0);
        let uids: Vec<u32> = page.rows.iter().map(|r| r.uid).collect();
        act_inner(&mut conn, &f.name, &uids, "unread").await.unwrap();
        // Pobranie z wyprzedzeniem nie oznacza jako przeczytanej; potwierdzenie kopii już tak.
        let c = creds("", "tajne", Sec::Tls);
        let m = prefetch_inner(&mut conn, &c, &f.name, uids[0]).await.unwrap().unwrap();
        assert!(m.unread && list_inner(&mut conn, &f.name, 0).await.unwrap().rows.iter().all(|r| r.unread));
        assert!(!check_inner(&mut conn, &f.name, uids[0], "<inna@x>").await.unwrap().same);
        assert!(!check_inner(&mut conn, &f.name, 9_999, &m.message_id).await.unwrap().same);
        assert!(check_inner(&mut conn, &f.name, uids[0], &m.message_id).await.unwrap().same);
        let after = list_inner(&mut conn, &f.name, 0).await.unwrap();
        assert!(!after.rows.iter().find(|r| r.uid == uids[0]).unwrap().unread);
        act_inner(&mut conn, &f.name, &uids, "trash").await.unwrap();
        assert!(list_inner(&mut conn, &f.name, 0).await.unwrap().rows.is_empty());
        conn.ok(&format!("DELETE {}", p::quote(&f.name).unwrap())).await.unwrap();
    }

    /// Odświeżanie listy pyta o same oznaczenia, a wynik jest taki sam jak przy pobraniu wszystkiego od nowa.
    #[tokio::test]
    #[ignore]
    async fn refreshing_asks_only_for_what_changed() {
        let c = Creds { email: "lekkie@rmtest.pl".into(), net: Settings { user: "jan@rmtest.pl".into(), ..creds("", "", Sec::Tls).net }, password: "tajne".into() };
        let mut a = open(&c).await.unwrap();
        let mut plain = connect(&creds("", "tajne", Sec::Tls)).await.unwrap();
        let _ = a.cmd("DELETE Lekkie").await;
        a.ok("CREATE Lekkie").await.unwrap();
        let mail = |i: u32| format!("From: Anna <a{i}@x.pl>\r\nSubject: Temat {i}\r\nDate: Fri, 01 Jan 2027 10:00:{i:02} +0100\r\nMessage-ID: <l{i}@x.pl>\r\n\r\nTreść").into_bytes();
        for i in 0..30 {
            append_msg(&mut a, "Lekkie", "", None, &mail(i)).await.unwrap();
        }
        let same = |x: &Page, y: &Page| serde_json::to_string(x).unwrap() == serde_json::to_string(y).unwrap();
        let first = list_inner(&mut a, "Lekkie", 0).await.unwrap();
        assert_eq!((first.rows.len(), first.rows[0].subject.as_str()), (PAGE as usize, "Temat 29"));
        // Bez zmian: w odpowiedzi nie ma żadnych nagłówków.
        let r = a.ok("FETCH 6:30 (UID FLAGS)").await.unwrap();
        assert!(r.untagged.iter().all(|u| u.lits.is_empty()) && heads_of(&a).unwrap().len() == PAGE as usize);
        // Zmiany z innego programu: nowa wiadomość, przeczytana, oznaczona i usunięta.
        append_msg(&mut plain, "Lekkie", "", None, &mail(30)).await.unwrap();
        act_inner(&mut plain, "Lekkie", &[first.rows[1].uid], "read").await.unwrap();
        act_inner(&mut plain, "Lekkie", &[first.rows[2].uid], "star").await.unwrap();
        act_inner(&mut plain, "Lekkie", &[first.rows[3].uid], "trash").await.unwrap();
        let (light, whole) = (list_inner(&mut a, "Lekkie", 0).await.unwrap(), list_inner(&mut plain, "Lekkie", 0).await.unwrap());
        assert!(same(&light, &whole));
        assert!(light.rows[0].subject == "Temat 30" && !light.rows[2].unread && light.rows[3].starred);
        // Folder założony od nowa ma te same numery, ale inne wiadomości.
        tokio::time::sleep(Duration::from_millis(1100)).await;
        // Serwer rozłącza programy, które mają otwarty usuwany folder.
        a.select("INBOX").await.unwrap();
        plain.select("INBOX").await.unwrap();
        plain.ok("DELETE Lekkie").await.unwrap();
        plain.ok("CREATE Lekkie").await.unwrap();
        append_msg(&mut plain, "Lekkie", "", None, &mail(55)).await.unwrap();
        let (light, whole) = (list_inner(&mut a, "Lekkie", 0).await.unwrap(), list_inner(&mut plain, "Lekkie", 0).await.unwrap());
        assert!(same(&light, &whole) && light.rows[0].subject == "Temat 55");
        a.select("INBOX").await.unwrap();
        a.ok("DELETE Lekkie").await.unwrap();
        a.bye().await;
        pool_forget(&c.email);
        assert!(heads().lock().unwrap().keys().all(|k| k.0 != c.email));
    }

    #[tokio::test]
    #[ignore]
    async fn sends_and_keeps_a_copy() {
        for sec in [Sec::Tls, Sec::Starttls] {
            let c = creds("", "tajne", sec);
            let raw = b"From: jan@rmtest.pl\r\nTo: a@x.pl\r\nBcc: ukryty@x.pl\r\nSubject: Test\r\n\r\n.kropka\r\n";
            assert!(send_raw(&c, raw).await.unwrap().warning.is_none());
        }
    }
}
