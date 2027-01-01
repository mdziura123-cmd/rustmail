// Wspólna skrzynka: wiadomości z Odebranych wszystkich kont na jednej liście (czysta logika – testowana w CI).
// Numery wiadomości powtarzają się między kontami, więc na wspólnej liście każda ma numer rozszerzony:
// (miejsce na liście kont i folderów) × 2^32 + numer z serwera. Zwykłe numery (poniżej 2^32) zostają bez zmian.
import type { ImapRow } from "./types";

/** „Konto” i „folder” wspólnej skrzynki. */
export const ALL = "*";
const SPAN = 2 ** 32;

interface Place { account: string; folder: string }
const places: Place[] = [];

/** Numer na wspólnej liście. */
export function virt(account: string, folder: string, uid: number): number {
  let i = places.findIndex((p) => p.account === account && p.folder === folder);
  if (i < 0) i = places.push({ account, folder }) - 1;
  return (i + 1) * SPAN + uid;
}

/** Prawdziwe konto, folder i numer wiadomości z listy (także zwykłej, gdzie numer jest już prawdziwy). */
export function real(account: string, folder: string, id: number): Place & { uid: number } {
  const p = id < SPAN ? { account, folder } : places[Math.floor(id / SPAN) - 1];
  return { ...p, uid: id % SPAN };
}

/** Dzieli zaznaczone wiadomości na paczki: jedno konto i folder = jedno polecenie. */
export function byPlace(account: string, folder: string, ids: readonly number[]): (Place & { uids: number[]; ids: number[] })[] {
  const out = new Map<string, Place & { uids: number[]; ids: number[] }>();
  for (const id of ids) {
    const r = real(account, folder, id);
    const k = r.account + "\n" + r.folder;
    const g = out.get(k) ?? { account: r.account, folder: r.folder, uids: [], ids: [] };
    g.uids.push(r.uid); g.ids.push(id);
    out.set(k, g);
  }
  return [...out.values()];
}

/** Wiersze konta przygotowane na wspólną listę. Rozmowy różnych kont się nie mieszają. */
export function toShared(account: string, folder: string, rows: readonly ImapRow[]): ImapRow[] {
  return rows.map((r) => ({ ...r, uid: virt(account, folder, r.uid), acc: account, threadKey: r.threadKey ? account + "\n" + r.threadKey : r.threadKey }));
}

/** Wczytana część jednego konta. `next` = od którego miejsca wczytać dalej (null = to już wszystko). */
export interface Part { account: string; folder: string; rows: ImapRow[]; next: number | null }

const oldest = (p: Part) => p.rows.reduce((m, r) => Math.min(m, r.dateMs), Infinity);

/** Konto, którego starsze wiadomości trzeba doczytać, żeby lista mogła iść dalej bez luk. */
export function nextPart(parts: readonly Part[]): Part | null {
  const open = parts.filter((p) => p.next !== null);
  return open.length === 0 ? null : open.reduce((a, b) => (oldest(b) > oldest(a) ? b : a));
}

/** Jedna lista od najnowszych. Wiadomości starsze od miejsca, do którego wczytano wszystkie konta, czekają –
 *  inaczej między nimi brakowałoby jeszcze niewczytanych wiadomości z innych kont. */
export function merge(parts: readonly Part[]): { rows: ImapRow[]; more: boolean } {
  const lim = nextPart(parts);
  const from = lim && lim.rows.length > 0 ? oldest(lim) : -Infinity;
  const rows = parts.flatMap((p) => p.rows.filter((r) => r.dateMs >= from)).sort((a, b) => b.dateMs - a.dateMs);
  return { rows, more: lim !== null };
}

/** Krótkie oznaczenie konta na liście: sama domena, a gdy się powtarza – cały adres. */
export function accLabel(email: string, all: readonly string[]): string {
  const dom = (e: string) => e.slice(e.lastIndexOf("@") + 1).toLowerCase();
  return all.filter((a) => dom(a) === dom(email)).length > 1 ? email : dom(email);
}

/** Stały odcień koloru konta. */
export const accHue = (s: string) => { let h = 0; for (const c of s) h = (h * 31 + c.charCodeAt(0)) % 360; return h; };
