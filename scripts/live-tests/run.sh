#!/usr/bin/env bash
# Uruchamia testy `live_tests` na prawdziwym serwerze IMAP (Dovecot) i małym SMTP. Wszystko działa na 127.0.0.1,
# a certyfikaty, hasła i poczta są tworzone na nowo w katalogu tymczasowym. Wymaga: dovecot-imapd, openssl, python3, sudo.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
D="$(mktemp -d)"
SUDO=""; [ "$(id -u)" = 0 ] || SUDO="sudo"
HOSTS="127.0.0.1 imap.rmtest.pl smtp.rmtest.pl mail.rmtest.pl poczta.rmtest.pl"
cleanup() {
  local code=$?
  [ "$code" = 0 ] || { echo "--- dziennik serwera"; $SUDO tail -n 40 "$D/log" || true; }
  $SUDO doveadm -c "$D/dovecot.conf" stop 2>/dev/null || true
  [ -z "${SMTP:-}" ] || $SUDO kill "$SMTP" 2>/dev/null || true
  grep -v "imap.rmtest.pl" /etc/hosts > "$D/hosts" && $SUDO cp "$D/hosts" /etc/hosts
  $SUDO rm -rf "$D"
}
trap cleanup EXIT
chmod 755 "$D"

cd "$D"
openssl req -x509 -newkey rsa:2048 -nodes -keyout ca.key -out ca.pem -days 2 -subj "/CN=Testowy CA" \
  -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" 2>/dev/null
openssl req -newkey rsa:2048 -nodes -keyout srv.key -out srv.csr -subj "/CN=imap.rmtest.pl" 2>/dev/null
# `poczta.rmtest.pl` celowo nie ma w certyfikacie: program ma odmówić połączenia z taką nazwą.
printf 'subjectAltName=DNS:imap.rmtest.pl,DNS:smtp.rmtest.pl,DNS:mail.rmtest.pl\nbasicConstraints=CA:FALSE\n' > ext
openssl x509 -req -in srv.csr -CA ca.pem -CAkey ca.key -CAcreateserial -out srv.pem -days 2 -extfile ext 2>/dev/null
openssl x509 -in ca.pem -outform der -out ca.der
mkdir mails mail run
python3 "$HERE/mails.py" mails
printf 'jan@rmtest.pl:{PLAIN}tajne\njanek:{PLAIN}żółć 1\n' > users

UIDN="$(id -u nobody)"; GIDN="$(id -g nobody)"
$SUDO chown "$UIDN:$GIDN" mail
box() { printf '  mailbox %s {\n    auto = subscribe\n    special_use = \\%s\n  }\n' "$1" "$2"; }
cat > dovecot.conf <<CONF
base_dir = $D/run
log_path = $D/log
protocols = imap
listen = 127.0.0.1
mail_location = maildir:$D/mail/%u
first_valid_uid = 1
first_valid_gid = 1
ssl = required
ssl_cert = <$D/srv.pem
ssl_key = <$D/srv.key
disable_plaintext_auth = yes
auth_mechanisms = plain login
namespace inbox {
  inbox = yes
  separator = /
$(box Wersje Drafts; box Spam Junk; box Wysłane Sent; box Kosz Trash; box Archiwum Archive)
}
passdb {
  driver = passwd-file
  args = scheme=PLAIN $D/users
}
userdb {
  driver = static
  args = uid=$UIDN gid=$GIDN home=$D/mail/%u
}
CONF
echo "$HOSTS" | $SUDO tee -a /etc/hosts > /dev/null
$SUDO dovecot -c "$D/dovecot.conf"
$SUDO python3 "$HERE/smtp.py" "$D/srv.pem" "$D/srv.key" &
SMTP=$!
for port in 993 143 465 587; do
  for _ in $(seq 50); do (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null && continue 2; sleep 0.2; done
  echo "Port $port nie działa"; exit 1
done

cd "$HERE/../../src-tauri"
RUSTMAIL_TEST_CA="$D/ca.der" RUSTMAIL_TEST_MAILS="$D/mails" cargo test --locked live_tests -- --ignored --test-threads=1
