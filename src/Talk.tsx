import { memo, useEffect, useMemo, useRef, useState } from "react";
import { api } from "./api";
import { ActIcon } from "./ActIcon";
import { Avatar } from "./Avatar";
import { EmojiText } from "./EmojiText";
import { sanitizeMail } from "./mailHtml";
import { emailOf } from "./mailView";
import { senderName } from "./people";
import { splitQuoted } from "./quoteTrim";
import type { ImapMsg, ImapRow, TalkItem } from "./types";
import { fmtDate, fmtFull } from "./util";

/** Dymek przed wczytaniem treści (`msg` nieznane) i po nim. */
export interface Bubble { key: string; folder: string; uid: number; mine: boolean; from: string; dateMs: number; unread: boolean; msg?: ImapMsg | null }

/** Nowa treść wiadomości jako zwykły tekst: bez cytatów, obrazów i linków – dymek niczego nie pobiera ani nie otwiera. */
function plainText(m: ImapMsg): string {
  let t = m.text;
  if (!t.trim() && m.html) {
    const d = document.createElement("div");
    const html = sanitizeMail(m.html, false, true).html.replace(/<(br|\/p|\/div|\/tr|\/li|\/h\d)\b[^>]*>/gi, "$&\n");
    d.innerHTML = html;
    t = (d.textContent ?? "").replace(/[ \t\u00a0]+/g, " ");
  }
  return splitQuoted(t).main.replace(/[ \t]+\n/g, "\n").replace(/\n{3,}/g, "\n\n").trim();
}

/** Wiadomości rozmowy poza otwartą, od najstarszej. `sent` rośnie po wysłaniu wiadomości (pojawia się nowy dymek). Te z listy są od razu (bez treści), reszta po chwili. */
export function useTalk(account: string, folder: string, role: string, msg: ImapMsg | null, thread: ImapRow[] | undefined, sent: number, onRead: (uids: number[]) => void): Bubble[] {
  const rows = useMemo(() => (thread && thread.length > 1 ? thread : []), [thread]);
  const off = role === "drafts" || notTalk(msg, rows, thread);
  // Ta sama rozmowa przy przechodzeniu między jej wiadomościami: dymki zostają na ekranie.
  const ids = rows.map((r) => r.uid).sort((a, b) => a - b).join(",");
  const root = (msg && /<[^<>\s]+>/.exec(msg.references)?.[0]) || msg?.messageId || "";
  const where = `${account}\n${folder}\n${ids || root}`;
  const [got, setGot] = useState<{ where: string; items: TalkItem[]; self: ImapMsg | null }>({ where: "", items: [], self: null });
  const read = useRef(onRead);
  read.current = onRead;
  const uid = msg?.uid ?? null;
  useEffect(() => {
    if (!msg || off) return;
    let live = true;
    const others = rows.filter((r) => r.uid !== msg.uid);
    // Jednocześnie otwierana wiadomość ma pierwszeństwo do połączenia, dlatego czekamy na jej treść (msg).
    api.imapTalk(account, folder, others.map((r) => r.uid), msg.messageId, msg.references).then((items) => {
      if (!live) return;
      setGot({ where, items, self: msg });
      const shown = new Set(items.filter((i) => i.folder === folder && i.msg).map((i) => i.uid));
      const fresh = others.filter((r) => r.unread && shown.has(r.uid)).map((r) => r.uid);
      if (fresh.length > 0) read.current(fresh);
    }).catch(() => { if (live) setGot({ where, items: [], self: msg }); });
    return () => { live = false; };
    // Po przejściu do innej wiadomości tej rozmowy brakuje tylko poprzednio otwartej – dlatego zależy też od numeru.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [where, uid, off, sent]);

  return useMemo(() => {
    if (!msg || off) return [];
    const mineHere = role === "sent";
    const same = got.where === where;
    const byUid = new Map<number, ImapMsg | null>();
    if (same) {
      for (const i of got.items) if (i.folder === folder) byUid.set(i.uid, i.msg);
      if (got.self) byUid.set(got.self.uid, got.self);
    }
    const out: Bubble[] = rows.filter((r) => r.uid !== msg.uid).map((r) => ({
      key: folder + r.uid, folder, uid: r.uid, mine: mineHere, from: r.from, dateMs: r.dateMs, unread: r.unread,
      msg: byUid.has(r.uid) ? byUid.get(r.uid) : same ? null : undefined,
    }));
    if (same) for (const i of got.items) if (i.folder !== folder) {
      out.push({ key: i.folder + i.uid, folder: i.folder, uid: i.uid, mine: i.mine, from: i.from, dateMs: i.date_ms, unread: false, msg: i.msg });
    }
    return out.sort((a, b) => a.dateMs - b.dateMs);
  }, [msg, off, got, where, rows, folder, role]);
}

/** Pojedyncza wiadomość bez odpowiedzi nie jest rozmową – nie pytamy o nią serwera. */
function notTalk(msg: ImapMsg | null, rows: ImapRow[], thread: ImapRow[] | undefined): boolean {
  return thread === undefined || !msg || (rows.length === 0 && !msg.references.trim());
}

/** Dymek jednej wiadomości. Kliknięcie otwiera ją w pełnej postaci (załączniki, obrazy, linki, ostrzeżenia). */
export const TalkBubble = memo(function TalkBubble({ b, onOpen }: { b: Bubble; onOpen?: (uid: number) => void }) {
  const [all, setAll] = useState(false);
  const [long, setLong] = useState(false);
  const box = useRef<HTMLParagraphElement>(null);
  const m = b.msg;
  const text = useMemo(() => (m ? plainText(m) : ""), [m]);
  const risky = !!m && !b.mine && !m.dismissed && m.risk?.level === "high";
  const locked = text.includes("-----BEGIN PGP MESSAGE");
  const hint = m === undefined ? "Wczytywanie…" : m === null ? "Nie da się pokazać treści w dymku." : risky ? "Podejrzana wiadomość – treść ukryta." : locked ? "Wiadomość zaszyfrowana." : !text ? "Bez tekstu." : null;
  useEffect(() => { const el = box.current; if (el && !all) setLong(el.scrollHeight > el.clientHeight + 2); }, [text, all]);
  const name = b.mine ? "Ty" : senderName(b.from);
  return (
    <section className={"talk-row" + (b.mine ? " mine" : "")} aria-label={`${name}, ${fmtFull(b.dateMs)}`}>
      {!b.mine && <Avatar name={name} email={emailOf(b.from)} size={32} />}
      <div className={"talk-b" + (b.unread ? " unread" : "") + (risky ? " risky" : "")}>
        <div className="talk-head"><strong>{name}</strong><time title={fmtFull(b.dateMs)}>{fmtDate(b.dateMs)}</time></div>
        {hint ? <p className="talk-hint">{hint}</p> : <p ref={box} className={"talk-text" + (all ? " all" : "")}><EmojiText text={text} /></p>}
        {m && !risky && m.attachments.length > 0 && <p className="talk-att"><ActIcon n="attach" /><span>{m.attachments.map((a) => a.name).join(", ")}</span></p>}
        {(onOpen || (long && !hint)) && (
          <div className="talk-acts">
            {long && !hint && <button onClick={() => setAll((v) => !v)}>{all ? "Zwiń" : "Pokaż całość"}</button>}
            {onOpen && <button onClick={() => onOpen(b.uid)}>Otwórz</button>}
          </div>
        )}
      </div>
    </section>
  );
});
