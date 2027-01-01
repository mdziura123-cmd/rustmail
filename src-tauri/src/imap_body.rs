//! Budowa wiadomości według serwera (BODYSTRUCTURE), żeby pobierać treść bez załączników. Czysta logika, bez sieci.
//! Gdy czegokolwiek nie da się pewnie odczytać, zwracamy `None` i wiadomość jest pobierana w całości.

use crate::imap_proto::LIT;

#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Nil,
    /// Tekst w cudzysłowie, literał albo zwykłe słowo (liczba).
    Str(Vec<u8>),
    List(Vec<Val>),
}

impl Val {
    fn text(&self) -> String {
        match self {
            Val::Str(b) => String::from_utf8_lossy(b).into_owned(),
            _ => String::new(),
        }
    }
    fn num(&self) -> Option<usize> {
        self.text().parse().ok()
    }
    /// Zawartość części wiadomości (pusta część bywa podawana jako NIL).
    pub fn bytes(self) -> Vec<u8> {
        match self {
            Val::Str(b) => b,
            _ => Vec::new(),
        }
    }
    /// Lista słów, np. flagi.
    pub fn words(&self) -> Vec<String> {
        match self {
            Val::List(v) => v.iter().map(Val::text).collect(),
            _ => Vec::new(),
        }
    }
    pub fn size(&self) -> Option<usize> {
        self.num()
    }
}

struct Reader<'a> {
    s: std::iter::Peekable<std::str::Chars<'a>>,
    lits: std::slice::Iter<'a, Vec<u8>>,
}

const MAX_DEPTH: usize = 30;

impl Reader<'_> {
    fn space(&mut self) {
        while self.s.peek() == Some(&' ') {
            self.s.next();
        }
    }

    fn val(&mut self, depth: usize) -> Option<Val> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.space();
        match *self.s.peek()? {
            '(' => {
                self.s.next();
                let mut out = Vec::new();
                loop {
                    self.space();
                    if *self.s.peek()? == ')' {
                        self.s.next();
                        return Some(Val::List(out));
                    }
                    out.push(self.val(depth + 1)?);
                }
            }
            '"' => {
                self.s.next();
                let mut out = String::new();
                loop {
                    match self.s.next()? {
                        '"' => return Some(Val::Str(out.into_bytes())),
                        '\\' => out.push(self.s.next()?),
                        c => out.push(c),
                    }
                }
            }
            LIT => {
                self.s.next();
                Some(Val::Str(self.lits.next()?.clone()))
            }
            ')' => None,
            _ => {
                let mut out = String::new();
                while let Some(&c) = self.s.peek() {
                    if matches!(c, ' ' | '(' | ')' | '"' | LIT) {
                        break;
                    }
                    out.push(c);
                    self.s.next();
                }
                Some(if out.eq_ignore_ascii_case("NIL") { Val::Nil } else { Val::Str(out.into_bytes()) })
            }
        }
    }

    /// Nazwa pola odpowiedzi, np. `UID`, `BODY[1.MIME]`, `BODY[]<0>`.
    fn key(&mut self) -> Option<String> {
        self.space();
        let (mut out, mut inside) = (String::new(), false);
        while let Some(&c) = self.s.peek() {
            if !inside && matches!(c, ' ' | ')' | LIT) {
                break;
            }
            match c {
                '[' => inside = true,
                ']' => inside = false,
                _ => {}
            }
            out.push(c.to_ascii_uppercase());
            self.s.next();
        }
        (!out.is_empty()).then_some(out)
    }
}

/// Wszystkie pola odpowiedzi `* 5 FETCH (UID 7 FLAGS (\Seen) BODY[1] {…})`.
pub fn fetch_items(head: &str, lits: &[Vec<u8>]) -> Option<Vec<(String, Val)>> {
    let rest = head.strip_prefix("* ")?;
    let (n, rest) = rest.split_once(' ')?;
    n.parse::<u32>().ok()?;
    let rest = rest.strip_prefix("FETCH ")?.trim_start().strip_prefix('(')?;
    let mut r = Reader { s: rest.chars().peekable(), lits: lits.iter() };
    let mut out = Vec::new();
    loop {
        r.space();
        if *r.s.peek()? == ')' {
            return Some(out);
        }
        let k = r.key()?;
        out.push((k, r.val(0)?));
    }
}

/// Część wiadomości, która nie zawiera dalszych części.
#[derive(Debug, Clone, PartialEq)]
pub struct Leaf {
    /// Numer do polecenia FETCH, np. `1.2`.
    pub path: String,
    /// Typ małymi literami, np. `text/plain`.
    pub mime: String,
    /// Rozmiar po odkodowaniu (w przybliżeniu).
    pub size: usize,
    /// Serwer oznaczył część jako załącznik albo podał jej nazwę.
    pub named: bool,
}

fn has_param(v: Option<&Val>, name: &str) -> bool {
    match v {
        Some(Val::List(l)) => l.iter().step_by(2).any(|k| k.text().to_ascii_lowercase().starts_with(name)),
        _ => false,
    }
}

fn disposition(v: &Val) -> bool {
    match v {
        Val::List(l) => {
            matches!(l.first(), Some(Val::Str(k)) if k.eq_ignore_ascii_case(b"attachment"))
                || (l.len() == 2 && has_param(l.get(1), "filename"))
        }
        _ => false,
    }
}

/// Wynik `false` oznacza: wiadomość trzeba pobrać w całości (podpis, szyfrowanie, nietypowa budowa).
fn collect(v: &Val, path: &str, out: &mut Vec<Leaf>) -> bool {
    let Val::List(l) = v else { return false };
    if out.len() > 100 {
        return false;
    }
    if let Some(Val::List(_)) = l.first() {
        let parts: Vec<&Val> = l.iter().take_while(|x| matches!(x, Val::List(_))).collect();
        let sub = l.get(parts.len()).map(Val::text).unwrap_or_default().to_ascii_lowercase();
        // Podpis i szyfrowanie sprawdza się na dokładnych bajtach całości.
        if sub.is_empty() || sub == "signed" || sub == "encrypted" {
            return false;
        }
        return parts.iter().enumerate().all(|(i, p)| {
            let n = i + 1;
            collect(p, &if path.is_empty() { n.to_string() } else { format!("{path}.{n}") }, out)
        });
    }
    let (Some(t), Some(s)) = (l.first(), l.get(1)) else { return false };
    let mime = format!("{}/{}", t.text(), s.text()).to_ascii_lowercase();
    if mime.contains("pgp") || mime.contains("pkcs7") {
        return false;
    }
    let Some(octets) = l.get(6).and_then(Val::num) else { return false };
    let base64 = l.get(5).map(Val::text).unwrap_or_default().eq_ignore_ascii_case("base64");
    let size = if base64 { octets / 78 * 57 + octets % 78 * 3 / 4 } else { octets };
    let named = has_param(l.get(2), "name") || l.iter().skip(7).any(disposition);
    out.push(Leaf { path: path.to_string(), mime, size, named });
    true
}

/// Części wiadomości w kolejności, w jakiej stoją w treści. `None` = pobrać całość.
pub fn leaves(structure: &Val) -> Option<Vec<Leaf>> {
    let mut out = Vec::new();
    // Wiadomość bez podziału na części nie ma czego pomijać.
    (collect(structure, "", &mut out) && out.len() > 1 && out.iter().all(|l| !l.path.is_empty())).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn structure(s: &str) -> Option<Vec<Leaf>> {
        let items = fetch_items(&format!("* 3 FETCH (UID 9 FLAGS (\\Seen $X) RFC822.SIZE 900 BODYSTRUCTURE {s})"), &[]).unwrap();
        assert_eq!(items[0], ("UID".to_string(), Val::Str(b"9".to_vec())));
        assert_eq!(items[1].1.words(), ["\\Seen", "$X"]);
        assert_eq!(items[2].1.size(), Some(900));
        leaves(&items[3].1)
    }

    const TXT: &str = r#"("TEXT" "PLAIN" ("CHARSET" "utf-8") NIL NIL "QUOTED-PRINTABLE" 1152 23 NIL NIL NIL)"#;
    const PDF: &str = r#"("APPLICATION" "PDF" ("NAME" "a \"b\".pdf") NIL NIL "BASE64" 7800 NIL ("ATTACHMENT" ("FILENAME" "a.pdf")) NIL)"#;

    #[test]
    fn nested_parts_are_numbered() {
        let v = structure(&format!(
            r#"((({TXT}("TEXT" "HTML" NIL NIL NIL "7BIT" 50 1)) "ALTERNATIVE" ("BOUNDARY" "x") NIL NIL){PDF} "MIXED")"#
        ));
        // Podwójny nawias wokół pierwszej części to osobny poziom bez typu – takiej budowy nie zgadujemy.
        assert!(v.is_none());
        let v = structure(&format!(r#"(({TXT}("TEXT" "HTML" NIL NIL NIL "7BIT" 50 1) "ALTERNATIVE" ("BOUNDARY" "x") NIL NIL){PDF} "MIXED")"#)).unwrap();
        let got: Vec<(&str, &str, usize, bool)> = v.iter().map(|l| (l.path.as_str(), l.mime.as_str(), l.size, l.named)).collect();
        assert_eq!(got, [("1.1", "text/plain", 1152, false), ("1.2", "text/html", 50, false), ("2", "application/pdf", 5700, true)]);
    }

    #[test]
    fn signed_encrypted_and_simple_mail_is_fetched_whole() {
        assert!(structure(TXT).is_none());
        assert!(structure(&format!(r#"({TXT}("APPLICATION" "PGP-SIGNATURE" NIL NIL NIL "7BIT" 800) "SIGNED")"#)).is_none());
        assert!(structure(&format!(r#"({TXT}("APPLICATION" "PKCS7-SIGNATURE" NIL NIL NIL "BASE64" 800) "MIXED")"#)).is_none());
        assert!(structure(r#"(NIL "MIXED")"#).is_none());
    }

    #[test]
    fn attached_message_is_one_part() {
        let rfc = format!(r#"("MESSAGE" "RFC822" NIL NIL NIL "7BIT" 5000 (NIL "temat" NIL NIL NIL NIL NIL NIL NIL NIL) {TXT} 90)"#);
        let v = structure(&format!("({TXT}{rfc} \"MIXED\")")).unwrap();
        assert_eq!((v[1].path.as_str(), v[1].mime.as_str(), v[1].size), ("2", "message/rfc822", 5000));
    }

    #[test]
    fn sections_with_literals_and_empty_parts() {
        let head = format!("* 1 FETCH (UID 4 BODY[HEADER] {LIT} BODY[1.MIME] \"X: 1\" BODY[2] NIL BODY[1] {LIT})");
        let v = fetch_items(&head, &[b"H".to_vec(), b"T".to_vec()]).unwrap();
        let got: Vec<(String, Vec<u8>)> = v.into_iter().map(|(k, v)| (k, v.bytes())).collect();
        assert_eq!(got[1..], [
            ("BODY[HEADER]".to_string(), b"H".to_vec()),
            ("BODY[1.MIME]".to_string(), b"X: 1".to_vec()),
            ("BODY[2]".to_string(), vec![]),
            ("BODY[1]".to_string(), b"T".to_vec()),
        ]);
        assert!(fetch_items("* 1 FETCH (UID 4 BODY[1] ", &[]).is_none());
        assert!(fetch_items("* 5 EXISTS", &[]).is_none());
    }
}
