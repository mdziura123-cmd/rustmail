// Pliki kalendarza iCalendar (.ics): odczyt zaproszeń i eksport/import lokalnego kalendarza.
// Czysta logika (bez Reacta i Tauri) – testowana w CI.
import type { CalEvent } from "./types";

export interface IcsEvent {
  title: string;
  startMs: number;
  endMs: number;
  allDay: boolean;
  location: string;
  description: string;
  /** none | daily | weekly | monthly | yearly (tylko proste FREQ bez wyjątków). */
  repeat: string;
  untilMs: number;
  /** Zaproszenie odwołane (METHOD:CANCEL lub STATUS:CANCELLED). */
  cancelled: boolean;
  organizer: string;
}

/** Rozwija zawinięte linie (linia zaczynająca się spacją/tabem to ciąg dalszy poprzedniej). */
export function unfold(text: string): string[] {
  const out: string[] = [];
  for (const raw of text.replace(/\r\n?/g, "\n").split("\n")) {
    if ((raw.startsWith(" ") || raw.startsWith("\t")) && out.length) out[out.length - 1] += raw.slice(1);
    else if (raw.length) out.push(raw);
  }
  return out;
}

const unescape = (v: string) => v.replace(/\\n/gi, "\n").replace(/\\([,;\\])/g, "$1");

interface Prop { name: string; params: Record<string, string>; value: string }

function parseLine(line: string): Prop | null {
  // NAZWA;PARAM=x;PARAM2="y:z":wartość – dwukropek w cudzysłowie nie kończy parametrów.
  let i = 0, quoted = false;
  for (; i < line.length; i++) {
    const c = line[i];
    if (c === '"') quoted = !quoted;
    else if (c === ":" && !quoted) break;
  }
  if (i >= line.length) return null;
  const head = line.slice(0, i), value = line.slice(i + 1);
  const [name, ...ps] = head.split(";");
  const params: Record<string, string> = {};
  for (const p of ps) {
    const eq = p.indexOf("=");
    if (eq > 0) params[p.slice(0, eq).toUpperCase()] = p.slice(eq + 1).replace(/^"|"$/g, "");
  }
  return { name: name.toUpperCase(), params, value };
}

/** Czas z DTSTART/DTEND. Z „Z” na końcu – UTC; z TZID albo bez strefy – czas lokalny (przybliżenie,
 *  wystarczające dla zaproszeń z tej samej strefy). Sama data (VALUE=DATE) – początek dnia. */
export function parseIcsTime(value: string, params: Record<string, string> = {}): { ms: number; date: boolean } | null {
  const v = value.trim();
  const d = /^(\d{4})(\d{2})(\d{2})$/.exec(v);
  if (d || params.VALUE === "DATE") {
    const m = d ?? /^(\d{4})(\d{2})(\d{2})/.exec(v);
    if (!m) return null;
    return { ms: new Date(+m[1], +m[2] - 1, +m[3]).getTime(), date: true };
  }
  const t = /^(\d{4})(\d{2})(\d{2})T(\d{2})(\d{2})(\d{2})?(Z)?$/.exec(v);
  if (!t) return null;
  const [y, mo, da, h, mi, s] = [+t[1], +t[2] - 1, +t[3], +t[4], +t[5], +(t[6] ?? 0)];
  const ms = t[7] ? Date.UTC(y, mo, da, h, mi, s) : new Date(y, mo, da, h, mi, s).getTime();
  return Number.isFinite(ms) ? { ms, date: false } : null;
}

const FREQ: Record<string, string> = { DAILY: "daily", WEEKLY: "weekly", MONTHLY: "monthly", YEARLY: "yearly" };

/** Wszystkie wydarzenia (VEVENT) z pliku .ics. Niepoprawne wpisy są pomijane. */
export function parseIcs(text: string): IcsEvent[] {
  const lines = unfold(text);
  const method = (lines.map(parseLine).find((p) => p?.name === "METHOD")?.value ?? "").toUpperCase();
  const out: IcsEvent[] = [];
  let cur: Prop[] | null = null;
  let depth = 0; // zagnieżdżone bloki (VALARM) wewnątrz VEVENT
  for (const line of lines) {
    const up = line.toUpperCase();
    if (up === "BEGIN:VEVENT") { cur = []; depth = 0; continue; }
    if (!cur) continue;
    if (up.startsWith("BEGIN:")) { depth++; continue; }
    if (up.startsWith("END:") && depth > 0) { depth--; continue; }
    if (up === "END:VEVENT") {
      const get = (n: string) => cur!.find((p) => p.name === n);
      const st = get("DTSTART");
      const start = st ? parseIcsTime(st.value, st.params) : null;
      if (start) {
        const en = get("DTEND");
        let end = en ? parseIcsTime(en.value, en.params) : null;
        const dur = get("DURATION")?.value ?? "";
        if (!end && dur) {
          const m = /^P(?:(\d+)W)?(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?)?$/.exec(dur);
          if (m) end = { ms: start.ms + ((+(m[1] ?? 0) * 7 + +(m[2] ?? 0)) * 86400 + +(m[3] ?? 0) * 3600 + +(m[4] ?? 0) * 60) * 1000, date: start.date };
        }
        let endMs = end ? end.ms : start.ms + (start.date ? 86400000 : 3600000);
        // W .ics koniec wydarzenia całodniowego jest „wyłączny” (następny dzień) – u nas to koniec tego dnia.
        if (start.date) endMs = Math.max(start.ms + 86400000 - 60000, endMs - 60000);
        if (endMs < start.ms) endMs = start.ms;
        const rr = get("RRULE")?.value ?? "";
        const freq = /FREQ=([A-Z]+)/i.exec(rr)?.[1]?.toUpperCase() ?? "";
        const simple = freq in FREQ && !/(BY(DAY|MONTHDAY|SETPOS|WEEKNO|YEARDAY)|INTERVAL=(?!1\b))/i.test(rr);
        const until = /UNTIL=([0-9TZ]+)/i.exec(rr)?.[1];
        const status = (get("STATUS")?.value ?? "").toUpperCase();
        out.push({
          title: unescape(get("SUMMARY")?.value ?? "").trim() || "(bez tytułu)",
          startMs: start.ms,
          endMs,
          allDay: start.date,
          location: unescape(get("LOCATION")?.value ?? "").trim(),
          description: unescape(get("DESCRIPTION")?.value ?? "").trim(),
          repeat: simple ? FREQ[freq] : "none",
          untilMs: simple && until ? (parseIcsTime(until)?.ms ?? 0) : 0,
          cancelled: method === "CANCEL" || status === "CANCELLED",
          organizer: (get("ORGANIZER")?.params.CN ?? get("ORGANIZER")?.value.replace(/^mailto:/i, "") ?? "").trim(),
        });
      }
      cur = null;
      continue;
    }
    if (depth === 0) { const p = parseLine(line); if (p) cur.push(p); }
  }
  return out;
}

/** Wydarzenie do zapisania w lokalnym kalendarzu (przypomnienie 15 minut wcześniej, miejsce i opis w notatkach). */
export function toCalEvent(e: IcsEvent): CalEvent {
  const notes = [e.location && "Miejsce: " + e.location, e.organizer && "Organizator: " + e.organizer, e.description].filter(Boolean).join("\n\n");
  return {
    title: e.title.slice(0, 200),
    notes: notes.slice(0, 4000),
    startMs: e.startMs,
    endMs: e.endMs,
    allDay: e.allDay,
    remindMin: e.allDay ? -1 : 15,
    repeat: e.repeat,
    untilMs: e.untilMs,
  };
}

// ---------- Eksport ----------

const esc = (v: string) => v.replace(/\\/g, "\\\\").replace(/;/g, "\\;").replace(/,/g, "\\,").replace(/\r?\n/g, "\\n");
const two = (n: number) => String(n).padStart(2, "0");
const utc = (ms: number) => { const d = new Date(ms); return `${d.getUTCFullYear()}${two(d.getUTCMonth() + 1)}${two(d.getUTCDate())}T${two(d.getUTCHours())}${two(d.getUTCMinutes())}${two(d.getUTCSeconds())}Z`; };
const day = (ms: number) => { const d = new Date(ms); return `${d.getFullYear()}${two(d.getMonth() + 1)}${two(d.getDate())}`; };

/** Zawija linie dłuższe niż 75 bajtów (wymóg formatu), nie dzieląc znaków. */
export function fold(line: string): string {
  const enc = new TextEncoder();
  if (enc.encode(line).length <= 75) return line;
  const parts: string[] = [];
  let cur = "", bytes = 0;
  for (const ch of line) {
    const b = enc.encode(ch).length;
    if (bytes + b > (parts.length ? 74 : 75)) { parts.push(cur); cur = ""; bytes = 0; }
    cur += ch; bytes += b;
  }
  parts.push(cur);
  return parts.join("\r\n ");
}

const RFREQ: Record<string, string> = { daily: "DAILY", weekly: "WEEKLY", monthly: "MONTHLY", yearly: "YEARLY" };

/** Cały kalendarz jako plik .ics (do kopii albo przeniesienia do innego programu). */
export function toIcs(events: CalEvent[], nowMs: number = Date.now()): string {
  const L: string[] = ["BEGIN:VCALENDAR", "VERSION:2.0", "PRODID:-//RustMail//Kalendarz//PL", "CALSCALE:GREGORIAN"];
  for (const e of events) {
    L.push("BEGIN:VEVENT");
    L.push(`UID:rustmail-${e.id ?? e.startMs}-${e.startMs}@rustmail.local`);
    L.push(`DTSTAMP:${utc(nowMs)}`);
    if (e.allDay) {
      L.push(`DTSTART;VALUE=DATE:${day(e.startMs)}`);
      const d = new Date(e.endMs);
      L.push(`DTEND;VALUE=DATE:${day(new Date(d.getFullYear(), d.getMonth(), d.getDate() + 1).getTime())}`);
    } else {
      L.push(`DTSTART:${utc(e.startMs)}`);
      L.push(`DTEND:${utc(e.endMs)}`);
    }
    L.push(fold(`SUMMARY:${esc(e.title)}`));
    if (e.notes) L.push(fold(`DESCRIPTION:${esc(e.notes)}`));
    if (RFREQ[e.repeat]) L.push(`RRULE:FREQ=${RFREQ[e.repeat]}${e.untilMs > 0 ? ";UNTIL=" + utc(e.untilMs) : ""}`);
    if (e.remindMin >= 0) L.push("BEGIN:VALARM", "ACTION:DISPLAY", fold(`DESCRIPTION:${esc(e.title)}`), `TRIGGER:-PT${e.remindMin}M`, "END:VALARM");
    L.push("END:VEVENT");
  }
  L.push("END:VCALENDAR");
  return L.join("\r\n") + "\r\n";
}

/** Czy załącznik wygląda na plik kalendarza. */
export const isIcsAttachment = (name: string, mime: string) => /\.ics$/i.test(name) || /^text\/calendar\b/i.test(mime) || /^application\/ics\b/i.test(mime);
