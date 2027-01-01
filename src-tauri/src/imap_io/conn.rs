//! Połączenie z serwerem: TLS/STARTTLS, logowanie, odczyt odpowiedzi, IDLE i ponowne używanie połączeń.

use super::*;

pub(super) fn short(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(200).collect()
}

pub(super) async fn tmo<T>(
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
pub(super) fn tls_config() -> Result<Arc<ClientConfig>, String> {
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

pub(super) struct Resp {
    pub(super) head: String,
    pub(super) lits: Vec<Vec<u8>>,
}

pub(super) struct Reply {
    pub(super) untagged: Vec<Resp>,
    pub(super) ok: bool,
    pub(super) text: String,
}

pub(super) struct Conn {
    pub(super) r: BufReader<Box<dyn AsyncRead + Send + Unpin>>,
    pub(super) w: Box<dyn AsyncWrite + Send + Unpin>,
    pub(super) n: u32,
    /// Serwer zgłosił nową wiadomość przy okazji innego polecenia (nie w trakcie IDLE).
    pub(super) news: bool,
    /// Konto, do którego należy połączenie (puste = nie do ponownego użycia).
    pub(super) key: String,
    /// Połączenie zerwane albo w nieznanym stanie – nie wolno go użyć ponownie.
    pub(super) dead: bool,
    /// Ostatnie użycie według zegara systemowego (w odróżnieniu od stopera liczy też czas uśpienia komputera).
    pub(super) used: std::time::SystemTime,
    /// UIDVALIDITY ostatnio wybranego folderu (0 = serwer nie podał).
    pub(super) validity: u32,
    /// Ostatnio wybrany folder.
    pub(super) folder: String,
}

/// Otwarte połączenia czekające na następne polecenie z okna. Nieużywane przez `POOL_KEEP` są zamykane.
pub(super) fn pool() -> &'static std::sync::Mutex<Vec<Conn>> {
    static P: std::sync::Mutex<Vec<Conn>> = std::sync::Mutex::new(Vec::new());
    &P
}
pub(super) const POOL_KEEP: Duration = Duration::from_secs(150);
pub(super) const POOL_PER_ACCOUNT: usize = 2;

pub(super) fn pool_take(key: &str) -> Option<Conn> {
    let mut v = pool().lock().ok()?;
    let i = v.iter().rposition(|c| c.key == key)?;
    Some(v.remove(i))
}

/// Zamyka czekające połączenia konta (po zmianie hasła, serwera albo usunięciu konta).
pub(super) fn pool_forget(key: &str) {
    if let Ok(mut v) = pool().lock() {
        v.retain(|c| c.key != key);
    }
    if let Ok(mut h) = heads().lock() {
        h.retain(|(a, _), _| a != key);
    }
}

pub(super) fn pool_put(mut c: Conn) -> Option<Conn> {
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
    pub(super) fn new(r: impl AsyncRead + Send + Unpin + 'static, w: impl AsyncWrite + Send + Unpin + 'static) -> Conn {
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
    pub(super) fn unused_for(&self) -> Duration {
        self.used.elapsed().unwrap_or(Duration::MAX)
    }

    /// Czy czekające połączenie nadal działa. Zerwane widać od razu; po dłuższej przerwie pytamy serwer.
    pub(super) async fn alive(&mut self) -> bool {
        match tokio::time::timeout(Duration::ZERO, self.r.fill_buf()).await {
            Ok(Err(_)) => return false,
            Ok(Ok(b)) if b.is_empty() || b.starts_with(b"* BYE") => return false,
            _ => {}
        }
        self.unused_for() < Duration::from_secs(5)
            || matches!(tokio::time::timeout(Duration::from_secs(4), self.cmd("NOOP")).await, Ok(Ok(r)) if r.ok)
    }

    pub(super) async fn read_resp(&mut self) -> Result<Resp, String> {
        let r = self.read_resp_inner().await;
        self.dead |= r.is_err();
        r
    }

    pub(super) async fn read_resp_inner(&mut self) -> Result<Resp, String> {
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

    pub(super) async fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        let r = async {
            tmo(IO_TIMEOUT, self.w.write_all(bytes), "Zapis do serwera").await?;
            tmo(IO_TIMEOUT, self.w.flush(), "Zapis do serwera").await
        }
        .await;
        self.dead |= r.is_err();
        r
    }

    pub(super) async fn collect(&mut self, tag: &str) -> Result<Reply, String> {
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

    pub(super) async fn cmd(&mut self, text: &str) -> Result<Reply, String> {
        self.n += 1;
        let tag = format!("A{:04}", self.n);
        self.send(format!("{tag} {text}\r\n").as_bytes()).await?;
        self.collect(&tag).await
    }

    /// Polecenie złożone z tekstu i literałów (wartości z polskimi znakami). Każdy literał jest wysyłany
    /// dopiero po zgłoszeniu gotowości przez serwer (`+`), a polecenie kończy się po ostatnim fragmencie.
    pub(super) async fn ok_parts(&mut self, prefix: &str, parts: &[p::SPart]) -> Result<Reply, String> {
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

    pub(super) async fn ok(&mut self, text: &str) -> Result<Reply, String> {
        let r = self.cmd(text).await?;
        if r.ok {
            Ok(r)
        } else {
            Err(format!("Serwer odrzucił polecenie: {}", short(&r.text)))
        }
    }

    /// IMAP IDLE: serwer sam zgłasza zmiany w wybranym folderze. Czeka najwyżej `max`; zwraca `true`,
    /// gdy przyszła nowa wiadomość (EXISTS/RECENT). Na koniec zawsze kończy IDLE poleceniem DONE.
    pub(super) async fn idle_wait(&mut self, max: Duration) -> Result<bool, String> {
        self.idle_until(max, None).await
    }

    /// Jak `idle_wait`, ale kończy też (poprawnie, poleceniem DONE) po sygnale `stop` – połączenie zostaje do użycia.
    pub(super) async fn idle_until(&mut self, max: Duration, mut stop: Option<tokio::sync::watch::Receiver<bool>>) -> Result<bool, String> {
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
    pub(super) async fn bye(self) {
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

    pub(super) async fn select(&mut self, folder: &str) -> Result<u32, String> {
        let r = self.ok(&format!("SELECT {}", p::quote(folder)?)).await?;
        // EXISTS w odpowiedzi na SELECT to stan skrzynki, a nie nowa wiadomość.
        self.news = false;
        self.folder = folder.to_string();
        self.validity = r.untagged.iter().find_map(|u| p::uid_validity(&u.head)).unwrap_or(0);
        Ok(r.untagged.iter().filter_map(|u| p::parse_exists(&u.head)).last().unwrap_or(0))
    }
}

pub(super) async fn tcp_connect(host: &str, port: u16) -> Result<TcpStream, String> {
    if !p::valid_host(host) || port == 0 {
        return Err("Niepoprawna nazwa serwera lub port.".to_string());
    }
    match tokio::time::timeout(Duration::from_secs(15), TcpStream::connect((host, port))).await {
        Ok(Ok(s)) => Ok(s),
        Ok(Err(e)) => Err(format!("Nie można połączyć z serwerem {host}: {e}")),
        Err(_) => Err(format!("Serwer {host} nie odpowiada.")),
    }
}

pub(super) async fn tls_wrap(host: &str, tcp: TcpStream) -> Result<TlsStream<TcpStream>, String> {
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

pub(super) async fn tls_connect(host: &str, port: u16) -> Result<TlsStream<TcpStream>, String> {
    tls_wrap(host, tcp_connect(host, port).await?).await
}

pub(super) const NO_STARTTLS: &str = "Serwer nie pozwolił włączyć szyfrowania (STARTTLS). Bez szyfrowania RustMail się nie łączy.";

/// STARTTLS: w jawnej części połączenia wysyłamy wyłącznie prośbę o szyfrowanie – nigdy loginu ani hasła.
/// Dane dosłane przez kogoś po drodze przed rozpoczęciem szyfrowania przerywają połączenie (ochrona przed wstrzyknięciem).
pub(super) async fn starttls(host: &str, port: u16, for_smtp: bool) -> Result<TlsStream<TcpStream>, String> {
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

pub(super) async fn secure(host: &str, port: u16, sec: Sec, smtp: bool) -> Result<TlsStream<TcpStream>, String> {
    match sec {
        Sec::Tls => tls_connect(host, port).await,
        Sec::Starttls => starttls(host, port, smtp).await,
    }
}

pub(super) fn plain_token(c: &Creds) -> String {
    let mut v = vec![0u8];
    v.extend_from_slice(c.user().as_bytes());
    v.push(0);
    v.extend_from_slice(c.password.as_bytes());
    crate::compose::base64_encode(&v)
}

/// Połączenie z kontem: czekające z poprzedniego polecenia albo nowe.
pub(super) async fn open(c: &Creds) -> Result<Conn, String> {
    while let Some(mut conn) = pool_take(&c.email) {
        if conn.alive().await {
            return Ok(conn);
        }
    }
    connect(c).await
}

pub(super) async fn connect(c: &Creds) -> Result<Conn, String> {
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
