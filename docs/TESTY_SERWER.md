# Testy z prawdziwym serwerem poczty

Zwykłe `cargo test` nie łączy się z siecią. Testy z modułu `live_tests` (`imap_io.rs`) sprawdzają logowanie SSL/TLS i STARTTLS,
wykrywanie serwerów, pobieranie bez załączników (porównane z całą wiadomością), ponowne użycie połączenia i wysyłanie.
Potrzebują lokalnego serwera IMAP (np. Dovecot) i SMTP:

- nazwy `imap.rmtest.pl`, `smtp.rmtest.pl`, `mail.rmtest.pl` i `poczta.rmtest.pl` w `/etc/hosts` wskazujące na 127.0.0.1,
- certyfikat na trzy pierwsze (bez `poczta.`) wystawiony przez własny urząd,
- porty 993, 143 (STARTTLS), 465 i 587 (STARTTLS),
- użytkownicy `jan@rmtest.pl` / `tajne` oraz `janek` / `żółć 1`, foldery Wysłane, Spam, Kosz, Archiwum z oznaczeniami specjalnymi.

```bash
RUSTMAIL_TEST_CA=ca.der RUSTMAIL_TEST_MAILS=katalog-z-plikami-eml cargo test live_tests -- --ignored --test-threads=1
```

Testowy urząd certyfikacji działa tylko w testach – program go nie zna.
