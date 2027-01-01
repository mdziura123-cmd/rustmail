# Testy z prawdziwym serwerem poczty

Zwykłe `cargo test` nie łączy się z siecią. Testy z modułu `live_tests` (`imap_io.rs`) sprawdzają logowanie SSL/TLS i STARTTLS,
wykrywanie serwerów, pobieranie bez załączników (porównane z całą wiadomością), ponowne użycie połączenia i wysyłanie.
Przy każdej zmianie części w Ruście uruchamia je GitHub Actions („Testy z serwerem poczty”).

Na własnym komputerze (potrzebne: `dovecot-imapd` 2.3, `openssl`, `python3`, `sudo`):

```bash
scripts/live-tests/run.sh
```

Skrypt tworzy w katalogu tymczasowym własny urząd certyfikacji, użytkowników, foldery i wiadomości próbne, uruchamia
serwery na 127.0.0.1 (993, 143, 465, 587), na czas testów dopisuje nazwy `*.rmtest.pl` do `/etc/hosts`, a na końcu sprząta.
Nazwa `poczta.rmtest.pl` celowo nie pasuje do certyfikatu – program ma odmówić takiego połączenia.

Testowy urząd certyfikacji działa tylko w testach – program go nie zna.

## Magazyn haseł (Linux)

Test `vault_keeps_entries_of_older_versions` (`secrets.rs`) potrzebuje działającego magazynu, np. w osobnej sesji:

```bash
dbus-run-session -- bash -c 'echo -n x | gnome-keyring-daemon --unlock --components=secrets; cargo test vault_keeps -- --ignored'
```
