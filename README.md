# RustMail

Klient poczty dla Linuksa i Androida: Tauri 2 + Rust + React. Działa z każdą pocztą, która ma dostęp przez IMAP i SMTP
(WP, O2, Onet, Interia, Gmail, iCloud, firmowa). Minimalne uprawnienia, lokalne dane w zaszyfrowanej bazie.

## Budowanie (Bazzite, bez zmian w systemie hosta)

```bash
./scripts/build-appimage.sh
```

Skrypt tworzy kontener distrobox z Ubuntu 22.04, instaluje w nim Rust, Node i WebKitGTK,
uruchamia `tsc` oraz `cargo test`, a potem buduje AppImage. Pierwszy build trwa kilkanaście minut.
Wynik: `dist-release/RustMail-x86_64.AppImage` (+ `.sha256`, `VERSION.txt`).

## Uruchomienie

```bash
chmod +x dist-release/RustMail-x86_64.AppImage
./dist-release/RustMail-x86_64.AppImage
# bez FUSE:
./dist-release/RustMail-x86_64.AppImage --appimage-extract-and-run
```

Jeśli okno jest puste, spróbuj `WEBKIT_DISABLE_DMABUF_RENDERER=0` lub `GDK_BACKEND=x11`.

## Konta pocztowe (od 1.16.0)

Ustawienia → Konta → „Dodaj konto pocztowe”. Wystarczy adres i hasło: serwery znanych dostawców są wpisane w aplikacji, a dla własnej
domeny program sprawdza typowe nazwy (`imap.`, `mail.`, `poczta.`…). Wszystko można też podać ręcznie: serwer IMAP i SMTP, port,
szyfrowanie (SSL/TLS albo STARTTLS) i login. Konto zapisuje się dopiero po udanym zalogowaniu do obu serwerów.

- Połączenie jest zawsze szyfrowane, z ważnym certyfikatem; nie ma opcji wyłączenia. Przy STARTTLS hasło wychodzi dopiero po
  włączeniu szyfrowania, a dane dosłane wcześniej przerywają połączenie.
- Hasło leży w systemowym sejfie (KDE Wallet / GNOME Keyring; na Androidzie w prywatnym katalogu aplikacji).
- Wykrywanie serwerów nie pyta żadnej obcej usługi i nie wysyła hasła.
- **Gmail:** logowanie przez Google (API, OAuth) zostało usunięte. Gmaila dodaje się jak inne konto, hasłem do aplikacji z ustawień
  bezpieczeństwa konta Google. Przy pierwszym uruchomieniu nowej wersji tokeny Google są kasowane, a dostęp cofany; niewysłane wiadomości zostają.
- **Outlook.com / Hotmail:** nie da się dodać – Microsoft wyłączył logowanie hasłem w innych programach.

Treść wiadomości jest pobierana bez załączników; załącznik dopiero po kliknięciu (wiadomości podpisane i zaszyfrowane w całości,
bo podpis sprawdza się na dokładnych bajtach). Nową pocztę zgłasza sam serwer (IMAP IDLE), a aplikacja dodatkowo sprawdza ją co 5 minut.

**Tryb offline** (Ustawienia → Poczta, domyślnie wyłączony) trzyma w zaszyfrowanej bazie 300 ostatnio otwieranych wiadomości (bez
załączników) i ostatnio pokazane listy folderów.

## Szybkość i wspólna skrzynka (od 1.17.0)

- **Wszystkie konta razem:** przełącznik kont → „Wszystkie konta”. Jedna lista Odebranych od najnowszych, z oznaczeniem konta;
  wyszukiwanie, zaznaczanie i nieprzeczytane obejmują wszystkie konta, a odpowiedź wychodzi z konta, na które przyszła wiadomość.
- **Otwarte wcześniej wiadomości** widać od razu (kopia w pamięci programu, a przy włączonym trybie offline także w zaszyfrowanej bazie).
  Serwer potwierdza kopię w tle po Message-ID. Ocena phishingu jest liczona na nowo według aktualnych list nadawców.
  Gdy serwer przenumeruje folder (UIDVALIDITY), kopie tego folderu są usuwane.
- **Przenoszenie i usuwanie** zmienia listę od razu; po błędzie serwera wiadomości wracają z komunikatem. Wiele wiadomości to jedna paczka
  poleceń (najwięcej 1000 naraz).
- **Wyszukiwanie** (od 1.18.0) od razu pokazuje trafienia znane na tym urządzeniu, a potem zastępują je pełne wyniki z serwera.
- **Odświeżanie listy** (od 1.18.0) pyta o same oznaczenia wiadomości; nagłówki pobiera tylko dla nowych. Starsze wiadomości doczytują się
  same przy przewijaniu.
- **Rozmowa w dymkach** (od 1.19.0): cudze wiadomości z lewej, własne (z folderu „Wysłane”) z prawej, otwarta w pełnej postaci. Dymek
  pokazuje sam tekst: niczego nie pobiera z internetu i nie otwiera linków, a treść wiadomości podejrzanej jest ukryta.
- **Pobieranie z wyprzedzeniem:** następna wiadomość z listy, bez dużych załączników i bez oznaczania jako przeczytana. Na telefonie tylko
  w sieci bez limitu danych. Wyłącznik: Ustawienia → Poczta.

## Motywy kolorystyczne

Od 1.11.2 są też motywy biurowe: granat i biel, granat ciemny, grafit jasny i ciemny, butelkowa zieleń, bordo (Ustawienia → Ogólne → Motyw).

Wybierasz je w lewym panelu, na dole („Motyw”): Systemowy, Jasny, Ciemny, Proton (fiolet i biel), Proton ciemny,
Błękit i biel, Solarized jasny, Solarized ciemny. Wszystkie kolory są jednolite – bez rozmycia i przezroczystości.
Kolory każdego motywu są w jednym miejscu: `src/themes.css` (zmienne `--bg`, `--accent` itd.). Nowy motyw = nowy blok
`:root[data-theme="nazwa"]` plus wpis w `src/themes.ts`.

## Emoji

Kolorowe emoji są wycinane z wyświetlanego tekstu (tematy, nadawcy, treść wiadomości, etykiety). Powód: silnik WebKit
w niektórych systemach (np. Bazzite) wysypuje się przy rysowaniu kolorowych czcionek COLRv1 (błąd biblioteki Skia),
co zawieszało foldery Spam i Nieprzeczytane. Wiadomości na serwerze nie są zmieniane – to tylko sposób wyświetlania.

## Filtr spamu

Stopka → „Filtr spamu”. Cztery silniki (nagłówki, reguły, Bayes uczący się z Twoich decyzji, otwarte listy złośliwych domen) i cztery tryby: wyłączony / tylko oznaczaj / przenoś tylko pewne / przenoś wszystko. Domyślnie wyłączony. Wiadomości z gwiazdką i od zaufanych nadawców nie są ruszane; każde przeniesienie można cofnąć w oknie filtra. Listy pobierane są z `malware-filter.gitlab.io` i `phish.co.za` (raz na dobę).

## Import poczty

Stopka → „Import poczty”. Wczytuje pliki `.mbox` i `.eml` wyeksportowane z Outlooka, Yahoo, Thunderbirda itp. na wybrane konto (z oryginalnymi datami; każdy plik → osobny folder, bez Odebranych i bez statusu nieprzeczytane). Nie wymaga haseł do innych kont.

## Nowości z serii 1.9 (skrót)

- **Działanie w tle:** ikona w zasobniku z kropką przy nowych wiadomościach, jedna kopia aplikacji, stały skrót w menu (przypięcie do paska przetrwa aktualizacje), kliknięcie powiadomienia otwiera wiadomość.
- **Wysyłka:** cofnięcie wysyłki (5–30 s), zaplanowana wysyłka (do roku naprzód; wiadomość czeka w lokalnej bazie, wysyła się tylko przy uruchomionej aplikacji).
- **Odkładanie wiadomości:** aplikacja ukrywa wiadomość na liście do wybranej pory, na serwerze zostaje na swoim miejscu.
- **Reguły automatyczne:** nadawca/temat zawiera → przeczytana, archiwizuj, flaga. Działają na nowych wiadomościach, a przyciskiem „Sprawdź…/Zastosuj” także na starszych (do 100 na konto).
- **Podpisy** osobne dla każdego konta, **szablony odpowiedzi** (do 15, w Ustawieniach → Poczta).
- **Podgląd obrazów** (PNG, JPEG, GIF do 8 MB, po skanie ClamAV) w załącznikach.
- **Wyszukiwanie w załącznikach:** `załącznik:fraza` przeszukuje pliki tekstowe w 25 najnowszych wiadomościach folderu.
- **Kalendarz lokalny** (ikona w dolnej belce): wydarzenia, powtarzanie (dzień/tydzień/miesiąc/rok), przypomnienia, „Dodaj do kalendarza” z wiadomości. Dane w zaszyfrowanej bazie, bez połączenia z pocztą.
- **Kopia zapasowa i synchronizacja:** plik JSON (kontakty, flagi, reguły, wydarzenia, ustawienia wyglądu, szablony) oraz synchronizacja przez wskazany folder (plik `rustmail-sync.json`, **niezaszyfrowany**, tylko dopisywanie – usunięcia nie są przenoszone).
- **Kopia bazy przy nowej wersji** (`dbsafe`) oraz dziennik zdarzeń w Ustawieniach.
- Czego nie ma: czytania PDF w wyszukiwaniu.

## Bezpieczeństwo poczty (seria 1.10)

- **Weryfikacja nadawcy:** na koncie Gmail (IMAP) zielona tarcza „Nadawca zweryfikowany”, gdy Google potwierdził DMARC dla domeny z pola „Od”, a czerwona „Nadawca niezweryfikowany”, gdy DMARC się nie powiódł. Zweryfikowany nadawca nie oznacza bezpiecznej treści. W Poczcie WP tarcza opiera się na nagłówku `X-WP-DKIM-Status` od serwera WP: zielona, gdy podpis DKIM jest prawidłowy i należy do domeny z pola „Od”; brak tarczy, gdy podpisała inna domena (np. firma rozsyłająca newslettery) albo nagłówek występuje więcej niż raz (mógł go podstawić nadawca). Nagłówek jest brany pod uwagę tylko dla kont na serwerze wp.pl.
- **Nowy nadawca:** etykieta przy adresach spoza lokalnej książki adresowej (uzupełnianej z wysłanych i odebranych). Pokazuje się dopiero, gdy książka ma co najmniej 10 adresów.
- **Wypisz się:** gdy newsletter podaje nagłówek `List-Unsubscribe`. Po potwierdzeniu otwiera stronę wypisania (tylko https) w przeglądarce albo okno nowej wiadomości na adres wypisania. Nic nie dzieje się samo.
- **Źródło wiadomości:** nagłówki i pełna treść jako zwykły tekst, z kopiowaniem. Bardzo duże wiadomości są przycinane do 3 MB.
- **Wyciszanie rozmowy** (ikona dzwonka): brak powiadomień o kolejnych wiadomościach. Wyciszana jest rozmowa o tym samym temacie (bez Re:/Odp:/Fwd:). Wyciszenie leży w zaszyfrowanej bazie lokalnej.
- **Blokada kodem** (Ustawienia → Bezpieczeństwo): PIN lub hasło, blokada przy uruchomieniu i po bezczynności (1–60 min) albo przyciskiem „Zablokuj teraz”. W portfelu systemu leży tylko skrót PBKDF2-HMAC-SHA256 (210 000 iteracji, losowa sól). Po 5 błędnych próbach kolejne są wstrzymywane (30 s, potem coraz dłużej, najwyżej 15 min). W czasie blokady powiadomienia nie pokazują nadawcy ani tematu. Na Androidzie 11+ można odblokować odciskiem palca (od 1.20.0), a widżet przy blokadzie pokazuje samą liczbę nieprzeczytanych. Okno kalendarza blokuje się razem z oknem poczty (od 1.10.3), a przypomnienia w czasie blokady nie pokazują tytułu wydarzenia. Praca w oknie kalendarza też liczy się jako aktywność (od 1.11.1). To ochrona przed podejrzeniem poczty, a nie szyfrowanie: kto ma dostęp do Twojego konta w systemie, może odczytać portfel.
- **Ostrzeżenia o phishingu** (od 1.10.2): po otwarciu wiadomości reguły lokalne (podrobione domeny i marki, fałszywe linki, groźne załączniki, presja czasu, prośby o hasło) oraz wynik weryfikacji nadawcy od serwera. Bardzo podejrzana wiadomość otwiera się w trybie ścisłym (zablokowane linki i podglądy), z przyciskiem „fałszywy alarm”. Na liście wiadomości ostrzeżenia jeszcze nie widać – ocena wymaga pobrania treści.

## Szyfrowanie i podpis OpenPGP (seria 1.11)

- **Jak działa:** RustMail korzysta z systemowego GnuPG (`gpg`, w Bazzite jest domyślnie) – sam nie implementuje kryptografii. Ma **własny pęk kluczy** w `~/.local/share/pl.rustmail.app/gnupg` (prawa 0700), oddzielny od `~/.gnupg`, i własnego gpg-agenta. GnuPG nie łączy się z siecią: wyłączone jest pobieranie kluczy z serwerów kluczy i WKD.
- **Klucze** (Ustawienia → Szyfrowanie OpenPGP): utworzenie klucza dla konta (Ed25519/Curve25519, ważny 3 lata), import z wklejonego tekstu, z pliku albo jednym kliknięciem z załącznika `.asc` w wiadomości, kopiowanie i zapis klucza publicznego, kopia klucza prywatnego (wymaga hasła), usuwanie. Przy każdym kluczu widać odcisk do porównania z właścicielem.
- **Wysyłanie** (ikony w oknie nowej wiadomości): podpis, szyfrowanie i dołączenie własnego klucza publicznego. Format PGP/MIME (RFC 3156) – otwiera się w Thunderbirdzie, Proton Mail, Mailvelope i innych. Szyfrowanie działa tylko wtedy, gdy każdy odbiorca (Do, DW, UDW) ma klucz; inaczej wiadomość nie zostanie wysłana, a okno pokaże adresy bez klucza. Wiadomość zawsze jest szyfrowana też do własnego klucza (czytelna w Wysłanych). Odbiorcy UDW są ukryci – inni nie poznają ich kluczy. Temat i adresy pozostają jawne. Wiadomość szyfrowana nie jest zapisywana na serwerze jako (jawna) wersja robocza. Klucze bez AEAD/OCB, żeby wiadomości otwierały się także poza GnuPG 2.4.
- **Odbieranie:** przy wiadomości zaszyfrowanej (PGP/MIME albo blok w treści) przycisk „Odszyfruj”; odszyfrowana treść i załączniki są tylko w pamięci (nie trafiają do pamięci podręcznej). Podpisy są sprawdzane od razu: prawidłowy, nieprawidłowy (treść zmieniona), brak klucza nadawcy, klucz wygasły lub unieważniony, oraz ostrzeżenie, gdy podpis jest poprawny, ale klucz nie należy do adresu z pola „Od”.
- **Hasło klucza** podaje się w oknie programu; trafia do GnuPG przez standardowe wejście (nie w argumentach i nie w pliku). gpg-agent pamięta je 10 minut od użycia (najwyżej godzinę) i zapomina po zamknięciu programu albo po „Zapomnij zapamiętane hasła”.
- Czego nie ma: szyfrowania tematu (protected headers), Autocrypt, S/MIME, pobierania kluczy z serwerów kluczy.
- **Spam i zablokuj nadawcę** (od 1.11.3, ikona przekreślonego koła nad wiadomością): po potwierdzeniu z liczbą wiadomości przenosi do Spamu wszystkie wiadomości od nadawcy (do 500 ze wszystkich folderów oprócz Wysłanych i Roboczych) i dopisuje go do listy zablokowanych. Nowe wiadomości od zablokowanych nadawców trafiają od razu do Spamu, bez powiadomień. Oznaczanie jako spam / „to nie spam” uczy lokalny filtr.
- **Boczna belka modułów** (od 1.11.4): po lewej stronie okna, jak w BlueMail – u góry Poczta i Kalendarz (otwiera osobne okno), na dole pogoda, Ustawienia i okrągły wybór konta. Pasek tytułu ma już tylko wyszukiwarkę i przyciski okna, a dolna belka tylko wersję i aktualizacje.
- **Okno aktualizacji** (od 1.11.5): „Zaktualizuj…” otwiera okno z wersją i listą zmian. Po „Zaktualizuj teraz” okno zasłania całą aplikację aż do końca: najpierw kończy trwające zadania w tle (sprawdzanie poczty, wysyłka kolejki, synchronizacja – nowe nie startują), potem pokazuje kroki: podpis wydania, pobieranie z procentami, suma kontrolna, instalacja. Na koniec „Uruchom ponownie teraz” albo „Później”; przy błędzie obecna wersja działa dalej i można spróbować ponownie.
