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

mod conn;
mod accounts;
mod folders;
mod list;
mod parts;
mod read;
mod moves;
mod poll;
mod send;
mod talk;
mod idle;
#[cfg(test)]
mod tests;

use conn::*;
pub use accounts::*;
pub use folders::*;
pub use list::*;
pub use parts::*;
pub use read::*;
pub use moves::*;
pub use poll::*;
pub use send::*;
pub use talk::*;
pub use idle::*;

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
