//! Wspólny klient HTTP (listy spamu, tłumaczenia) i losowe identyfikatory.

use std::time::Duration;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rand::RngCore;

/// Wspólny stan aplikacji: klient HTTP.
pub struct AppState {
    pub http: reqwest::Client,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            http: reqwest::Client::builder()
                .user_agent("RustMail")
                .timeout(Duration::from_secs(60))
                .build()
                .expect("nie udało się utworzyć klienta HTTP"),
        }
    }
}

pub fn random_urlsafe(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_values_are_unique_and_urlsafe() {
        let (a, b) = (random_urlsafe(32), random_urlsafe(32));
        assert_ne!(a, b);
        assert!(a.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    }
}
