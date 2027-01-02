# RustMail na Androida

Ten sam kod co na komputerze, zbudowany jako aplikacja Androida (arm64 – np. Poco F5). Działa też na tabletach Huawei
z HarmonyOS 2–4.x, które uruchamiają pliki APK (HarmonyOS 5/NEXT już nie). Interfejs ma obejścia dla starszego WebView
(sprawdzany na silnikach Chromium 92 i 103).

## Instalacja z pliku

1. Na stronie wydania (GitHub → Releases) pobierz na telefonie **RustMail-android.apk**.
2. Otwórz pobrany plik. Android zapyta o zgodę na instalowanie z przeglądarki / menedżera plików – zezwól.
3. Zainstaluj i uruchom. Przy pierwszym starcie RustMail zapyta o zgodę na powiadomienia.

## Aktualizacje (jak na komputerze)

RustMail sam sprawdza wydania na GitHubie. Gdy jest nowa wersja, pyta „Zaktualizować?”, pobiera plik,
sprawdza sumę SHA-256 i podpis Ed25519 wydawcy (ten sam klucz co dla AppImage), a potem otwiera systemowy
instalator Androida – wystarczy stuknąć „Zaktualizuj”. Android dodatkowo sprawdza, że nowa wersja jest
podpisana tym samym kluczem APK co zainstalowana. Za pierwszym razem trzeba zezwolić RustMail na
„Instalowanie nieznanych aplikacji” – aplikacja sama otwiera właściwy ekran ustawień.

Przywracania poprzedniej wersji (jak w AppImage) na Androidzie nie ma – system nie pozwala instalować
starszej wersji na nowszą.

## Czym wersja na telefon różni się od komputerowej

- Sekrety (tokeny, hasło WP, klucz bazy) leżą w prywatnym katalogu aplikacji, do którego Android nie wpuszcza
  innych aplikacji i który szyfruje razem z blokadą ekranu (na komputerze: KDE Wallet).
- Kalendarz i ustawienia otwierają się na całym ekranie w aplikacji; dolny pasek działów zostaje widoczny.
- Aktualizacje sprawdza się ręcznie: ikona w Ustawieniach albo na dole panelu folderów (automat jest domyślnie wyłączony).
- Motyw „Oszczędny” (czysta czerń, bez animacji) zmniejsza pobór energii na ekranach OLED/AMOLED.
- Załączniki i eksporty trafiają do folderu **Download/RustMail**.
- Udostępnianie do RustMail: zdjęcie, plik albo tekst z innej aplikacji otwiera nową wiadomość (do 20 plików, razem
  20 MB); linki `mailto:` też. Przyjmowane są wyłącznie adresy `content://` innych aplikacji, więc nikt nie wskaże
  prywatnych plików RustMail, a pole `attach` w linku jest pomijane. Przy blokadzie wiadomość otwiera się po odblokowaniu.
- Odblokowanie odciskiem palca (Ustawienia → Bezpieczeństwo, Android 11+, mocna biometria): włączenie wymaga kodu,
  a kod zostaje jako zapas. Losowy sekret szyfruje klucz z Android Keystore, który działa tylko po przyłożeniu palca;
  nowy odcisk dodany w telefonie unieważnia klucz i trzeba włączyć tę opcję ponownie.
- Widżet na ekran główny: liczba nieprzeczytanych i ostatnie wiadomości ze wszystkich kont. Przy ustawionej blokadzie
  albo ukrytej treści powiadomień pokazuje samą liczbę. Odświeża się razem ze sprawdzaniem poczty w tle, bez własnych
  pobudek; przy wyłączonej pracy w tle – po otwarciu aplikacji.
- Praca w tle (Ustawienia → Powiadomienia): „od razu” (stałe połączenie IMAP IDLE, stałe ciche powiadomienie),
  „co ok. 15 minut”, „co ok. godzinę” albo wyłączona. Działa w osobnym procesie `:bg` bez okna i tylko odczytuje pocztę – filtr spamu,
  reguły, autoodpowiedź i zaplanowana wysyłka wykonują się po otwarciu aplikacji.
- Bateria: w trybie „od razu” jedno otwarte połączenie na konto IMAP, odnawiane co ok. 24 min;
  bez sieci nic nie ponawia; przy oszczędzaniu baterii albo ≤15% sprawdzanie co ok. godzinę. Okno po schowaniu
  zatrzymuje swoje zegary i połączenia – poczty pilnuje wtedy tylko proces `:bg`.
- Przypomnienia z kalendarza to alarmy systemowe – działają także przy zamkniętej aplikacji.
- Brak: drukowania, OpenPGP (wymaga programu GnuPG), skanowania ClamAV, ikony w zasobniku.

## Klucz podpisu APK (jednorazowo, przed pierwszym wydaniem z APK)

Na Bazzite: `bash scripts/android-klucz.sh` i dodaj dwa sekrety, które wypisze
(`ANDROID_KEYSTORE_B64`, `ANDROID_KEYSTORE_PASSWORD`). Bez nich wydanie zawiera tylko AppImage.
**Zachowaj kopię pliku `rustmail-android.p12` i hasła** – bez nich telefon nie przyjmie aktualizacji.

## Budowanie

Workflow `.github/workflows/build-android.yml`: przy każdym wypchnięciu na `main` buduje APK (artefakt
niepodpisany, do sprawdzenia kompilacji), a przy tagu `v*` podpisuje go i dołącza do wydania obok AppImage.
