// Testy czystej logiki interfejsu RustMail. Uruchamia je `npm test` (scripts/test.mjs) – lokalnie i w CI.
const test = require("node:test");
const assert = require("node:assert/strict");

const lib = (m) => require("../node_modules/.rustmail-tests/" + m + ".js");
const ics = lib("ics");
const threads = lib("threads");
const reply = lib("replyLogic");
const search = lib("searchQuery");
const quote = lib("quoteTrim");
const prio = lib("prioSort");
const addr = lib("addr");
const recur = lib("recur");
const hol = lib("holidays");
const link = lib("linkCheck");
const keys = lib("shortcuts");

const local = (y, m, d, h = 0, mi = 0) => new Date(y, m - 1, d, h, mi).getTime();

// ---------- Zaproszenia i kalendarz .ics ----------

test("ics: zaproszenie z Google (UTC, zawinięte linie, znaki specjalne)", () => {
  const text = [
    "BEGIN:VCALENDAR", "METHOD:REQUEST", "BEGIN:VEVENT",
    "DTSTART:20261215T090000Z", "DTEND:20261215T100000Z",
    "SUMMARY:Spotkanie zespołu\\, plan na 2027",
    "LOCATION:Sala 3\\; piętro 2",
    "DESCRIPTION:Agenda:\\n1. Budżet\\n2. Urlo",
    " py",
    "ORGANIZER;CN=\"Anna Nowak\":mailto:anna@firma.pl",
    "BEGIN:VALARM", "TRIGGER:-PT10M", "DESCRIPTION:przypomnienie", "END:VALARM",
    "END:VEVENT", "END:VCALENDAR",
  ].join("\r\n");
  const [e] = ics.parseIcs(text);
  assert.equal(e.title, "Spotkanie zespołu, plan na 2027");
  assert.equal(e.location, "Sala 3; piętro 2");
  assert.equal(e.description, "Agenda:\n1. Budżet\n2. Urlopy");
  assert.equal(e.startMs, Date.UTC(2026, 11, 15, 9, 0));
  assert.equal(e.endMs - e.startMs, 3600000);
  assert.equal(e.organizer, "Anna Nowak");
  assert.equal(e.allDay, false);
  assert.equal(e.cancelled, false);
});

test("ics: wydarzenie całodniowe, czas trwania, odwołanie i strefa lokalna", () => {
  const all = ics.parseIcs("BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART;VALUE=DATE:20261224\nDTEND;VALUE=DATE:20261225\nSUMMARY:Wigilia\nEND:VEVENT\nEND:VCALENDAR")[0];
  assert.equal(all.allDay, true);
  assert.equal(all.startMs, local(2026, 12, 24));
  assert.ok(all.endMs < local(2026, 12, 25) && all.endMs > local(2026, 12, 24, 23));
  const dur = ics.parseIcs("BEGIN:VEVENT\nDTSTART;TZID=Europe/Warsaw:20270105T140000\nDURATION:PT1H30M\nSUMMARY:Lekarz\nEND:VEVENT")[0];
  assert.equal(dur.startMs, local(2027, 1, 5, 14));
  assert.equal(dur.endMs, local(2027, 1, 5, 15, 30));
  const cancel = ics.parseIcs("BEGIN:VCALENDAR\nMETHOD:CANCEL\nBEGIN:VEVENT\nDTSTART:20270105T140000Z\nSUMMARY:X\nEND:VEVENT\nEND:VCALENDAR")[0];
  assert.equal(cancel.cancelled, true);
  assert.deepEqual(ics.parseIcs("BEGIN:VEVENT\nSUMMARY:bez daty\nEND:VEVENT"), []);
});

test("ics: proste powtarzanie tak, złożone reguły jako pojedyncze", () => {
  const w = ics.parseIcs("BEGIN:VEVENT\nDTSTART:20270104T080000\nRRULE:FREQ=WEEKLY;UNTIL=20270301T000000Z\nSUMMARY:A\nEND:VEVENT")[0];
  assert.equal(w.repeat, "weekly");
  assert.equal(w.untilMs, Date.UTC(2027, 2, 1));
  const c = ics.parseIcs("BEGIN:VEVENT\nDTSTART:20270104T080000\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE\nSUMMARY:B\nEND:VEVENT")[0];
  assert.equal(c.repeat, "none");
  const i2 = ics.parseIcs("BEGIN:VEVENT\nDTSTART:20270104T080000\nRRULE:FREQ=DAILY;INTERVAL=2\nSUMMARY:C\nEND:VEVENT")[0];
  assert.equal(i2.repeat, "none");
});

test("ics: eksport i ponowny import dają te same wydarzenia", () => {
  const events = [
    { id: 1, title: "Urodziny; Ola, 30 lat", notes: "Tort\nKwiaty", startMs: local(2027, 3, 8), endMs: local(2027, 3, 8, 23, 59), allDay: true, remindMin: -1, repeat: "yearly", untilMs: 0 },
    { id: 2, title: "Dentysta", notes: "", startMs: local(2027, 2, 1, 9, 30), endMs: local(2027, 2, 1, 10, 15), allDay: false, remindMin: 30, repeat: "none", untilMs: 0 },
  ];
  const text = ics.toIcs(events, Date.UTC(2026, 11, 13));
  for (const line of text.split("\r\n")) assert.ok(new TextEncoder().encode(line).length <= 75, "linia za długa: " + line);
  const back = ics.parseIcs(text).map(ics.toCalEvent);
  assert.equal(back.length, 2);
  assert.equal(back[0].title, events[0].title);
  assert.equal(back[0].allDay, true);
  assert.equal(back[0].startMs, events[0].startMs);
  assert.equal(back[0].repeat, "yearly");
  assert.equal(back[1].startMs, events[1].startMs);
  assert.equal(back[1].endMs, events[1].endMs);
  assert.equal(back[1].remindMin, 15);
});

test("ics: długie linie z polskimi znakami są zawijane bez dzielenia liter", () => {
  const line = "SUMMARY:" + "żółć ".repeat(40);
  const folded = ics.fold(line);
  assert.equal(ics.unfold(folded).join(""), line);
  assert.ok(!folded.includes("�"));
});

test("ics: rozpoznawanie załącznika kalendarza", () => {
  assert.ok(ics.isIcsAttachment("invite.ics", "application/octet-stream"));
  assert.ok(ics.isIcsAttachment("zaproszenie", "text/calendar; method=REQUEST"));
  assert.ok(!ics.isIcsAttachment("faktura.pdf", "application/pdf"));
});

// ---------- Rozmowy IMAP ----------

test("rozmowy: grupowanie po kluczu z zachowaniem kolejności", () => {
  const rows = [
    { uid: 9, threadKey: "id:a" }, { uid: 8, threadKey: "id:b" }, { uid: 7, threadKey: "id:a" }, { uid: 6 }, { uid: 5, threadKey: "id:b" },
  ];
  const g = threads.groupRows(rows);
  assert.deepEqual(g.map((x) => x.rows.map((r) => r.uid)), [[9, 7], [8, 5], [6]]);
  assert.deepEqual(threads.threadOf(rows, 7).map((r) => r.uid), [9, 7]);
  assert.deepEqual(threads.threadOf(rows, 6).map((r) => r.uid), [6]);
  assert.deepEqual(threads.threadOf(rows, 99), []);
  assert.deepEqual(threads.threadOf(rows, null), []);
});

// ---------- Odpowiedzi ----------

test("odpowiedzi: temat i escapowanie", () => {
  assert.equal(reply.subjectWith("Re", "Faktura"), "Re: Faktura");
  assert.equal(reply.subjectWith("Re", "Odp: Faktura"), "Odp: Faktura");
  assert.equal(reply.subjectWith("Fwd", "Fwd: Plan"), "Fwd: Plan");
  assert.equal(reply.escapeHtml("<a href=\"x\">&</a>"), "&lt;a href=&quot;x&quot;&gt;&amp;&lt;/a&gt;");
});

// ---------- Wyszukiwanie ----------

test("wyszukiwanie: zapytanie z opcji", () => {
  const f = { ...search.EMPTY_FILTERS, from: "anna@firma.pl", dateFrom: "2026-12-01", dateTo: "2026-12-31" };
  assert.equal(search.buildQuery("faktura", f), 'faktura od:"anna@firma.pl" po:2026-12-01 przed:2027-01-01');
  assert.equal(search.buildQuery("", { ...f, subject: 'a "b"' }), 'od:"anna@firma.pl" temat:"a b" po:2026-12-01 przed:2027-01-01');
  assert.equal(search.hasFilters(search.EMPTY_FILTERS), false);
  assert.equal(search.validDate("2026-02-30"), false);
  assert.equal(search.validDate("2026-02-28"), true);
});

// ---------- Cytaty w odpowiedziach ----------

test("cytaty: odcięcie cytatu z atrybucją, bez ukrywania całej treści", () => {
  const s = quote.splitQuoted("Dzięki, pasuje.\n\nW dniu 12.12.2026 Anna napisał(a):\n> Czy wtorek pasuje?\n> Pozdrawiam");
  assert.equal(s.main.trim(), "Dzięki, pasuje.");
  assert.ok(s.quoted.includes("> Czy wtorek pasuje?"));
  const only = quote.splitQuoted("> tylko cytat");
  assert.equal(only.main.trim(), "> tylko cytat");
});

// ---------- Flagi i kolejność wyników ----------

test("flagi: najpierw oflagowane, potem od najnowszych", () => {
  const items = [{ n: "a", d: 1, l: 0 }, { n: "b", d: 5, l: 2 }, { n: "c", d: 3, l: 1 }, { n: "d", d: 9, l: 0 }, { n: "e", d: 7, l: 2 }];
  assert.deepEqual(prio.sortSearchResults(items, (x) => x.d, (x) => x.l).map((x) => x.n), ["c", "e", "b", "d", "a"]);
});

// ---------- Adresy ----------

test("adresy: sprawdzanie i dzielenie pola odbiorców", () => {
  assert.ok(addr.validEmail("jan.kowalski@wp.pl"));
  assert.ok(!addr.validEmail("jan@@wp.pl"));
  assert.ok(!addr.validEmail("jan@wp"));
  assert.deepEqual(addr.splitField('"Kowalski, Jan" <jan@wp.pl>; ola@o2.pl'), ['"Kowalski, Jan" <jan@wp.pl>', "ola@o2.pl"]);
  assert.equal(addr.emailOf("Jan <JAN@WP.PL>"), "jan@wp.pl");
});

// ---------- Kalendarz: powtarzanie i święta ----------

test("kalendarz: powtarzanie miesięczne trzyma koniec miesiąca", () => {
  const e = { title: "Rata", notes: "", startMs: local(2027, 1, 31, 10), endMs: local(2027, 1, 31, 11), allDay: false, remindMin: -1, repeat: "monthly", untilMs: 0 };
  assert.equal(recur.occurrenceStart(e, 1), local(2027, 2, 28, 10));
  assert.equal(recur.occurrenceStart(e, 2), local(2027, 3, 31, 10));
});

test("święta: Wielkanoc i dni wolne", () => {
  const e = hol.easterSunday(2027);
  assert.equal(hol.dayKey(e), "2027-03-28");
  assert.ok(hol.holidayOn(new Date(2026, 10, 11)));
  assert.equal(hol.holidayOn(new Date(2026, 10, 12)), null);
});

// ---------- Bezpieczeństwo linków i plików ----------

test("linki i pliki: podejrzane rozszerzenia i domeny", () => {
  assert.ok(link.riskyFile("faktura.pdf.exe"));
  assert.ok(link.riskyFile("skrypt.SH"));
  assert.ok(!link.riskyFile("faktura.pdf"));
  assert.equal(link.registrable("poczta.wp.pl"), "wp.pl");
  assert.ok(link.isIpHost("192.168.1.49"));
});

// ---------- Skróty klawiszowe ----------

test("skróty: walidacja i zarezerwowane klawisze", () => {
  keys.resetKeys();
  assert.equal(keys.keyLabel("I"), "Shift+i");
  assert.match(keys.validateKey("?", "next") ?? "", /zarezerwowany/);
  assert.match(keys.validateKey("k", "next") ?? "", /już użyty/);
  assert.equal(keys.validateKey("n", "next"), null);
  assert.equal(keys.setKey("next", "n"), null);
  assert.equal(keys.keyOf("next"), "n");
  keys.resetKeys();
  assert.equal(keys.keyOf("next"), "j");
});

// ---------- Wygląd biurowy: inicjały, firma, stopka, wyszukiwanie w palecie ----------

const people = lib("people");
const sig = lib("sigBuilder");
const saved = lib("savedSearches");

test("inicjały i stały kolor nadawcy", () => {
  assert.equal(people.initials("Anna Nowak"), "AN");
  assert.equal(people.initials("\"Kowalski, Jan\" <jan@wp.pl>"), "KJ");
  assert.equal(people.initials("biuro@firma.pl"), "B");
  assert.equal(people.initials("łukasz"), "Ł");
  assert.equal(people.initials(""), "?");
  assert.equal(people.colorFor("Anna@Firma.pl"), people.colorFor("anna@firma.pl"));
});

test("firma z domeny tylko dla skrzynek firmowych", () => {
  assert.equal(people.companyOf("anna@firma-abc.pl"), "firma-abc.pl");
  assert.equal(people.companyOf("jan@wp.pl"), "");
  assert.equal(people.companyOf("x@gmail.com"), "");
});

test("kreator stopki: pola, telefony, puste pola pominięte", () => {
  assert.equal(sig.formatPhone("+48600100200"), "+48 600 100 200");
  assert.equal(sig.formatPhone("221234567"), "22 123 45 67");
  assert.equal(sig.formatPhone("+44 20 7946 0958"), "+44 20 7946 0958");
  const s = sig.buildSignature({ ...sig.EMPTY_SIG, name: " Jan  Kowalski ", title: "Kierownik", company: "Firma Sp. z o.o.", mobile: "600100200", web: "https://www.firma.pl/" });
  assert.equal(s, "Jan Kowalski\nKierownik | Firma Sp. z o.o.\nkom. 600 100 200\nwww.firma.pl");
  assert.equal(sig.buildSignature(sig.EMPTY_SIG), "");
});

test("paleta: dopasowanie słów bez polskich znaków", () => {
  assert.ok(saved.fuzzyMatch("Kopia zapasowa", "kopia"));
  assert.ok(saved.fuzzyMatch("Wysłane Foldery", "wysl fold"));
  assert.ok(saved.fuzzyMatch("Łódź", "lodz"));
  assert.ok(!saved.fuzzyMatch("Kosz", "spam"));
});

test("nazwa nadawcy na liście bez cudzysłowów i adresu", () => {
  assert.equal(people.senderName('"Pyszne.pl" <no-reply@connect.pyszne.pl>'), "Pyszne.pl");
  assert.equal(people.senderName("Anna Nowak <anna@firma.pl>"), "Anna Nowak");
  assert.equal(people.senderName('"Nowak, Anna" <anna@firma.pl'), "Nowak, Anna");
  assert.equal(people.senderName("<biuro@firma.pl>"), "biuro@firma.pl");
  assert.equal(people.senderName("biuro@firma.pl"), "biuro@firma.pl");
});

test("przypomnienia kalendarza dla telefonu", () => {
  const now = new Date(2026, 11, 31, 12, 0).getTime();
  const ev = (o) => ({ title: "x", notes: "", endMs: o.startMs + 3600000, allDay: false, remindMin: 15, repeat: "none", untilMs: 0, ...o });
  const list = recur.reminderList([
    ev({ id: 1, startMs: now + 3600000 }),
    ev({ id: 2, startMs: now + 60000, remindMin: -1 }),
    ev({ id: 3, startMs: now - 7 * 86400000 + 1800000, repeat: "weekly" }),
    ev({ id: 4, startMs: now - 3600000 }),
  ], now);
  assert.deepEqual(list.slice(0, 2).map((r) => [r.event.id, r.at - now]), [[3, 15 * 60000], [1, 45 * 60000]]);
  assert.ok(list.every((r) => r.event.id === 1 || r.event.id === 3));
});

// ---------- Wspólna skrzynka ----------
const uni = lib("unified");

test("numery wspólnej listy prowadzą do właściwego konta", () => {
  const a = uni.virt("a@wp.pl", "INBOX", 7), b = uni.virt("b@x.pl", "Odebrane", 7), max = uni.virt("b@x.pl", "Odebrane", 4294967295);
  assert.ok(a !== b && Number.isSafeInteger(max));
  assert.equal(uni.virt("a@wp.pl", "INBOX", 7), a);
  assert.deepEqual(uni.real("*", "*", a), { account: "a@wp.pl", folder: "INBOX", uid: 7 });
  assert.deepEqual(uni.real("*", "*", max), { account: "b@x.pl", folder: "Odebrane", uid: 4294967295 });
  assert.deepEqual(uni.real("c@x.pl", "Kosz", 9), { account: "c@x.pl", folder: "Kosz", uid: 9 });
  const g = uni.byPlace("*", "*", [a, b, uni.virt("a@wp.pl", "INBOX", 8)]);
  assert.deepEqual(g.map((x) => [x.account, x.folder, x.uids]), [["a@wp.pl", "INBOX", [7, 8]], ["b@x.pl", "Odebrane", [7]]]);
  assert.equal(lib("prioSort").imapPrioKey("*", "*", b), "i:b@x.pl:Odebrane:7");
});

test("wspólna lista bez luk między kontami i bez mieszania rozmów", () => {
  const row = (uid, dateMs) => ({ uid, dateMs, from: "", subject: "", unread: false, starred: false, threadKey: "t" });
  const part = (account, next, ...rows) => ({ account, folder: "I", next, rows: uni.toShared(account, "I", rows) });
  const a = part("a@x.pl", 2, row(1, 100), row(2, 90)), b = part("b@y.pl", null, row(1, 95), row(2, 10));
  const m = uni.merge([a, b]);
  // Wiadomość z datą 10 czeka: konto „a” może mieć jeszcze niewczytane między 90 a 10.
  assert.deepEqual(m.rows.map((r) => r.dateMs), [100, 95, 90]);
  assert.equal(m.more, true);
  assert.equal(uni.nextPart([a, b]).account, "a@x.pl");
  assert.deepEqual(uni.merge([{ ...a, next: null }, b]).rows.map((r) => r.dateMs), [100, 95, 90, 10]);
  assert.equal(lib("threads").groupRows(m.rows).length, 2);
  assert.equal(uni.accLabel("a@x.pl", ["a@x.pl", "b@y.pl"]), "x.pl");
  assert.equal(uni.accLabel("a@x.pl", ["a@x.pl", "b@x.pl"]), "a@x.pl");
});

test("linki mailto z innych aplikacji", () => {
  const { parseMailto } = lib("mailto");
  assert.deepEqual(parseMailto("mailto:a@x.pl?subject=Cze%C5%9B%C4%87&cc=b@x.pl&body=1%0D%0A2&to=c@x.pl"),
    { to: "a@x.pl, c@x.pl", cc: "b@x.pl", bcc: "", subject: "Cześć", body: "1\n2" });
  // Plik z telefonu nie dołączy się z linku, a temat nie dopisze nagłówka.
  const e = parseMailto("MAILTO:a+b@x.pl?attach=/data/data/haslo&subject=x%0D%0ABcc:%20z@z.pl&zle");
  assert.deepEqual([e.to, e.subject, e.bcc, e.body], ["a+b@x.pl", "x Bcc: z@z.pl", "", ""]);
  assert.equal(parseMailto("https://x.pl").to, "");
  assert.equal(parseMailto("mailto:%E0%A4%A@x.pl").to, "%E0%A4%A@x.pl");
});
