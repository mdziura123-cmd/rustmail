//! Sprawdzanie pisowni słownikiem Hunspell, lokalnie. Słownik jest wczytywany przy pierwszym użyciu z plików
//! wbudowanych w aplikację i zwalniany po zamknięciu okna pisania.

use std::collections::HashSet;
use std::sync::Mutex;

use spellbook::Dictionary;
use tauri::AppHandle;

struct Loaded {
    lang: String,
    dict: Dictionary,
}

static SPELL: Mutex<Option<Loaded>> = Mutex::new(None);

const MAX_WORDS: usize = 500;
const MAX_LEN: usize = 60;

fn lock() -> std::sync::MutexGuard<'static, Option<Loaded>> {
    SPELL.lock().unwrap_or_else(|e| e.into_inner())
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

fn text(app: &AppHandle, name: &str) -> Result<String, String> {
    let a = app.asset_resolver().get(format!("dict/{name}")).ok_or("Brak pliku słownika w aplikacji.")?;
    String::from_utf8(a.bytes).map_err(|_| "Plik słownika jest uszkodzony.".to_string())
}

fn correct(d: &Dictionary, w: &str) -> bool {
    d.check(w) || d.check(&w.to_lowercase())
}

fn bad_words(d: &Dictionary, words: Vec<String>, own: &HashSet<String>) -> Vec<String> {
    words
        .into_iter()
        .take(MAX_WORDS)
        .filter(|w| !own.contains(w) && !own.contains(&w.to_lowercase()) && w.chars().count() <= MAX_LEN && !correct(d, w))
        .collect()
}

#[tauri::command]
pub async fn spell_load(app: AppHandle, lang: String) -> Result<(), String> {
    if !["pl", "en"].contains(&lang.as_str()) {
        return Err("Nieznany język słownika.".to_string());
    }
    blocking(move || {
        let mut s = lock();
        if s.as_ref().is_some_and(|l| l.lang == lang) {
            return Ok(());
        }
        *s = None;
        let dict = Dictionary::new(&text(&app, &format!("{lang}.aff"))?, &text(&app, &format!("{lang}.dic"))?)
            .map_err(|e| format!("Nie udało się wczytać słownika: {e}"))?;
        *s = Some(Loaded { lang, dict });
        Ok(())
    })
    .await
}

/// Zwraca słowa, których nie ma ani w słowniku, ani na własnej liście użytkownika (`own`).
#[tauri::command]
pub async fn spell_check(words: Vec<String>, own: Vec<String>) -> Result<Vec<String>, String> {
    blocking(move || {
        let s = lock();
        let l = s.as_ref().ok_or("Słownik nie jest wczytany.")?;
        Ok(bad_words(&l.dict, words, &own.into_iter().collect()))
    })
    .await
}

#[tauri::command]
pub async fn spell_suggest(word: String) -> Result<Vec<String>, String> {
    blocking(move || {
        let s = lock();
        let l = s.as_ref().ok_or("Słownik nie jest wczytany.")?;
        let mut out = Vec::new();
        if word.chars().count() <= MAX_LEN {
            l.dict.suggest(&word, &mut out);
        }
        out.truncate(6);
        Ok(out)
    })
    .await
}

/// Zwalnia słownik z pamięci.
#[tauri::command]
pub async fn spell_close() -> Result<(), String> {
    blocking(|| {
        *lock() = None;
        crate::imap_io::trim_memory();
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_bad_words_and_respects_own_list() {
        let aff = "SET UTF-8\nTRY ao\nSFX A Y 1\nSFX A 0 em .\n";
        let d = Dictionary::new(aff, "2\nkot/A\nżółw\n").unwrap();
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let own: HashSet<String> = ["rustmail".to_string()].into();
        assert_eq!(bad_words(&d, words(&["Kot", "kotem", "żółw", "kto", "Rustmail"]), &own), ["kto"]);
        let mut s = Vec::new();
        d.suggest("kto", &mut s);
        assert!(s.contains(&"kot".to_string()), "{s:?}");
    }
}
