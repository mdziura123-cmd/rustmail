#!/usr/bin/env bash
# Tworzy klucz do podpisywania wersji RustMail na Androida (jednorazowo, na Twoim komputerze).
# Potrzebny tylko openssl (jest w Bazzite). Wynik: plik rustmail-android.p12 i dwie wartości do sekretów GitHub.
#
# WAŻNE: zrób kopię pliku .p12 i hasła (np. na pendrive / w menedżerze haseł). Bez tego samego klucza
# telefon nie przyjmie kolejnych aktualizacji – trzeba by odinstalować aplikację i zalogować się od nowa.
set -euo pipefail
umask 077
OUT="${1:-$HOME/rustmail-android.p12}"
if [ -e "$OUT" ]; then echo "Plik $OUT już istnieje – nie nadpisuję."; exit 1; fi
PASS=$(openssl rand -base64 24 | tr -d '/+=' | cut -c1-28)
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
openssl req -x509 -newkey rsa:4096 -sha256 -days 10950 -nodes \
  -subj "/CN=RustMail/O=RustMail/C=PL" -keyout "$TMP/key.pem" -out "$TMP/cert.pem" 2>/dev/null
openssl pkcs12 -export -name rustmail -inkey "$TMP/key.pem" -in "$TMP/cert.pem" \
  -out "$OUT" -passout "pass:$PASS"
echo
echo "Gotowe: $OUT"
echo
echo "Dodaj w GitHub: repozytorium → Settings → Secrets and variables → Actions → New repository secret"
echo
echo "1) Nazwa: ANDROID_KEYSTORE_PASSWORD"
echo "   Wartość: $PASS"
echo
echo "2) Nazwa: ANDROID_KEYSTORE_B64"
echo "   Wartość: zawartość pliku $OUT.b64 (zaraz go utworzę) – skopiuj całą jedną linię."
base64 -w0 "$OUT" > "$OUT.b64"
echo
echo "Po dodaniu obu sekretów usuń plik $OUT.b64. Plik $OUT i hasło przechowuj bezpiecznie."
