# Lista testów ręcznych (Bazzite KDE)

Kod RustMail nie był uruchamiany przez autora na prawdziwym koncie, więc ta lista jest właściwym odbiorem aplikacji.
Przejdź ją po kolei na AppImage z GitHub Actions. Przy każdym punkcie zapisz: działa / nie działa / co zobaczyłeś.
Nie wklejaj do czatu haseł, tokenów ani treści prywatnych maili – wystarczy opis i zrzut ekranu z zasłoniętymi danymi.

## 0. Uruchomienie
1. `chmod +x RustMail-x86_64.AppImage` i uruchom dwuklikiem lub z terminala (`./RustMail-x86_64.AppImage`).
2. Okno się otwiera, nie jest białe. (Jeśli jest białe: `WEBKIT_DISABLE_DMABUF_RENDERER=0` lub `GDK_BACKEND=x11`.)
3. Zamknięcie i ponowne uruchomienie zachowuje konta (hasła są w pęku kluczy KDE Wallet).

## 1. Konto i odczyt
- [ ] Ustawienia → Konta → „Dodaj konto pocztowe”: znany dostawca (np. WP) działa po samym adresie i haśle; dla własnej domeny działa wykrywanie albo ręczne serwery.
- [ ] Złe hasło, zły serwer i zły port dają czytelny błąd, a konto się nie zapisuje.
- [ ] Foldery: Odebrane, Nieprzeczytane, Wysłane, Wersje robocze, Spam, Kosz, Archiwum i własne foldery.
- [ ] Otwarcie wątku pokazuje dymki, polskie znaki są poprawne, wątek oznacza się jako przeczytany.
- [ ] „Wczytaj więcej” dokłada kolejne wątki.

## 2. Pisanie i wysyłanie
- [ ] Nowa wiadomość do samego siebie: wysyła się, dochodzi, ma poprawny podpis.
- [ ] Odpowiedz / Odpowiedz wszystkim / Przekaż dalej (w odpowiedzi nie ma cytowania całej korespondencji).
- [ ] Załącznik do 20 MB wysyła się; większy jest odrzucany z komunikatem.
- [ ] Czcionka i rozmiar w edytorze działają, wklejanie jest czystym tekstem.
- [ ] Wersja robocza: zapis, ponowne otwarcie z folderu „Wersje robocze”, usunięcie.

## 3. Bezpieczeństwo
- [ ] Obrazy z internetu są zablokowane do kliknięcia „Pokaż obrazy”.
- [ ] Kliknięcie linku pokazuje pasek potwierdzenia z adresem docelowym.
- [ ] Załącznik pobiera się dopiero po kliknięciu do ~/Downloads, nie nadpisuje istniejącego pliku.
- [ ] Plik o ryzykownym rozszerzeniu (np. test.sh) wymaga dodatkowego potwierdzenia.
- [ ] Wiadomość testowa „phishingowa” (np. od siebie z innego adresu, temat „Pilne: zweryfikuj konto”) dostaje ostrzeżenie; folder „Podejrzane” ją pokazuje; „Uznaj za bezpieczne” działa i można cofnąć.
- [ ] Listy nadawców: dodanie i usunięcie adresu/domeny; zablokowany nadawca dostaje czerwone ostrzeżenie.
- [ ] ClamAV (jeśli zainstalowany): plik testowy EICAR (tekst ze strony eicar.org) NIE zostaje zapisany. Bez ClamAV aplikacja pisze, że plik nie był skanowany.

## 4. Wyszukiwanie i tryb offline
- [ ] Szukaj: `od:ktos@wp.pl`, `temat:faktura`, zwykłe słowo. „Wyczyść” wraca do folderu.
- [ ] Ustawienia → Tryb offline → włącz (po potwierdzeniu). Otwórz kilka wątków.
- [ ] Odłącz sieć (tryb samolotowy / wyłącz Wi‑Fi): lista i otwarte wcześniej wątki są widoczne z żółtym banerem; wyszukiwanie działa lokalnie.
- [ ] Wątek, którego nie otwierałeś, pokazuje komunikat, że nie jest zapisany offline.
- [ ] Po powrocie sieci informacja o braku połączenia znika po odświeżeniu listy.
- [ ] „Wyłącz i usuń dane” czyści zapis (liczba zapisanych wątków = 0).
- [ ] Plik bazy ma uprawnienia tylko dla Ciebie: `ls -l ~/.local/share/pl.rustmail.client/cache/` → `-rw-------`.

## 5. Liczniki i powiadomienia
- [ ] Odznaka z liczbą nieprzeczytanych przy „Odebrane” zgadza się ze stroną poczty.
- [ ] Ustawienia → powiadomienia włączone → „Wyślij próbne powiadomienie” pokazuje bańkę KDE. (Wymaga `notify-send`; na Bazzite zwykle jest.)
- [ ] Wyślij sobie wiadomość z drugiego konta: w ciągu ~minuty pojawia się powiadomienie (domyślnie bez nadawcy i tematu).
- [ ] Po włączeniu „Pokazuj nadawcę i temat” bańka pokazuje nadawcę i temat; dla wiadomości z ostrzeżeniem – nigdy.

## 5b. Kolejka wysyłania
- [ ] Odłącz sieć, napisz wiadomość do siebie, kliknij „Wyślij”: pojawia się błąd „Brak połączenia” i propozycja zapisu w kolejce z ostrzeżeniem o braku szyfrowania.
- [ ] „Zapisz w kolejce do wysłania”: okno się zamyka, na dole widać „Do wysłania (1)”.
- [ ] Przywróć sieć: w ciągu ~minuty (lub „Wyślij teraz”) wiadomość wychodzi i jest w „Wysłane”, kolejka się opróżnia. Sprawdź, że przyszła tylko JEDNA kopia.
- [ ] Wiadomość z załącznikiem w kolejce wychodzi z załącznikiem.
- [ ] „Usuń” w oknie kolejki usuwa wiadomość bez wysyłania.
- [ ] Zamknij aplikację z wiadomością w kolejce, uruchom ponownie z siecią: wiadomość wychodzi.

## 5c. Skróty i zaznaczanie
- [ ] `?` otwiera listę skrótów; `Esc`/Zamknij ją zamyka.
- [ ] `j` / `k` przechodzą po liście i otwierają kolejne konwersacje; lista przewija się za zaznaczonym wierszem.
- [ ] `e` archiwizuje otwartą konwersację (z cofnięciem), `#` przenosi do kosza, `!` do spamu, `s` ustawia gwiazdkę, `r`/`a`/`f` otwierają odpowiedź/przekazanie, `c` nową wiadomość.
- [ ] W polu wyszukiwania i w edytorze wiadomości skróty NIE działają (pisanie liter nic nie uruchamia).
- [ ] Ctrl+klik na wątku zaznacza go (podświetlenie z kreską po lewej), Shift+klik zaznacza zakres, Ctrl+A zaznacza wszystkie; pojawia się pasek „Zaznaczono: N”. Zwykłe kliknięcie czyści zaznaczenie i otwiera wątek. „Archiwizuj”, „Usuń”, „Spam”, „Przeczytane” działają na wszystkie zaznaczone; „Cofnij” w komunikacie przywraca je.
- [ ] `x` zaznacza/odznacza, `e` przy zaznaczeniu archiwizuje wszystkie zaznaczone, klawisz `Delete` usuwa zaznaczone (lub otwartą konwersację), `Esc` odznacza.

## 5d. Szyfrowanie bazy (etap 12)
- [ ] Po pierwszym uruchomieniu nowej wersji: `ls ~/.local/share/pl.rustmail.client/cache/` pokazuje `rustmail.enc.db`, a starego `rustmail.db` już nie ma.
- [ ] `head -c 16 ~/.local/share/pl.rustmail.client/cache/rustmail.enc.db | xxd` NIE zaczyna się od tekstu „SQLite format 3”.
- [ ] Jeśli miałeś wiadomości w kolejce lub włączony tryb offline przed aktualizacją: kolejka nadal je zawiera, tryb offline jest włączony (lista zapisanych wątków zaczyna od zera).
- [ ] W portfelu KDE (KWalletManager) jest wpis RustMail z kluczem `db_key`; tryb offline i kolejka działają po restarcie aplikacji.

## 5e. Wiele kont
- [ ] Okrągły przycisk konta pokazuje listę; wybór przełącza skrzynkę, liczniki i foldery.
- [ ] Wiadomość wysłana z drugiego konta ma w polu „Od” adres drugiego konta.
- [ ] Ustawienia → Konta: „Serwery i hasło” zapisuje zmiany dopiero po udanym połączeniu; „Usuń” kasuje tylko to konto.

## 6. Aktualizacje
- [ ] „Sprawdź teraz” w stopce; po wydaniu nowej wersji: instalacja i „Przywróć poprzednią wersję”.

## Co zgłosić
Numer wersji (stopka), punkt z listy, co się stało, tekst komunikatu błędu. Dla problemów z oknem: uruchom z terminala i wklej ostatnie linie.

## 7. Motywy
- [ ] Przełącz każdy z 8 motywów: lista, otwarty wątek, okno pisania, Ustawienia – nic nie jest nieczytelne (biały tekst na białym itp.).
- [ ] „Systemowy” zmienia się razem z ustawieniem jasny/ciemny w KDE (bez restartu).
- [ ] Wybrany motyw zostaje po zamknięciu i otwarciu aplikacji.
- [ ] Ostrzeżenia o ryzyku (czerwony/żółty pasek) i błędy są czytelne w motywach ciemnych.
