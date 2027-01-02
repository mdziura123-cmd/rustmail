import { api } from "./api";
import { IS_ANDROID } from "./platform";
import type { ImapRow } from "./types";
import { senderName } from "./people";

interface Item { from: string; subject: string; dateMs: number; unread: boolean }

/** Ostatni stan kont czekający na przekazanie widżetowi (po starcie praca w tle jest gotowa dopiero po chwili). */
const wait = new Map<string, { unseen: number; rows: Item[] }>();
let timer = 0;

async function flush() {
  window.clearTimeout(timer);
  for (const [account, s] of [...wait]) {
    try {
      if (!(await api.widgetSync(account, s.unseen, s.rows))) { timer = window.setTimeout(() => void flush(), 3000); return; }
    } catch { /* widżet jest dodatkiem */ }
    if (wait.get(account) === s) wait.delete(account);
  }
}

/** Telefon: przekazuje widżetowi stan Odebranych konta. Bez widżetu na ekranie głównym nic nie jest zapisywane. */
export function widgetState(account: string, unseen: number, rows: readonly ImapRow[]) {
  if (!IS_ANDROID) return;
  const newest = [...rows].sort((a, b) => b.dateMs - a.dateMs).slice(0, 6);
  wait.set(account, { unseen, rows: newest.map((r) => ({ from: senderName(r.from), subject: r.subject, dateMs: r.dateMs, unread: r.unread })) });
  window.clearTimeout(timer);
  timer = window.setTimeout(() => void flush(), 1500);
}

// Przed schowaniem aplikacji: ekran główny ma od razu pokazać aktualną liczbę.
if (IS_ANDROID) document.addEventListener("visibilitychange", () => { if (document.visibilityState === "hidden" && wait.size > 0) void flush(); });
