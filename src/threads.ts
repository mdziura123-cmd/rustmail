// Grupowanie wiadomości IMAP w rozmowy (czysta logika – testowana w CI).

export interface Threadable { uid: number; threadKey?: string; unread?: boolean }
export interface Group<R> { key: string; rows: R[] }

/** Grupuje wiersze po kluczu rozmowy. Kolejność grup = kolejność ich najnowszej wiadomości na liście
 *  (lista przychodzi od najnowszych), w grupie wiadomości też od najnowszej. Wiersz bez klucza to osobna grupa. */
export function groupRows<R extends Threadable>(rows: readonly R[]): Group<R>[] {
  const out: Group<R>[] = [];
  const byKey = new Map<string, Group<R>>();
  for (const r of rows) {
    const key = r.threadKey ? r.threadKey : "uid:" + r.uid;
    const g = byKey.get(key);
    if (g) g.rows.push(r);
    else { const n = { key, rows: [r] }; byKey.set(key, n); out.push(n); }
  }
  return out;
}

/** Rozmowa, do której należy wiadomość (od najnowszej); pusta lista, gdy jej nie ma na liście. */
export function threadOf<R extends Threadable>(rows: readonly R[], uid: number | null): R[] {
  if (uid === null) return [];
  const me = rows.find((r) => r.uid === uid);
  if (!me) return [];
  if (!me.threadKey) return [me];
  return rows.filter((r) => r.threadKey === me.threadKey);
}

const KEY = "rm.imapthreads";
/** Czy lista IMAP pokazuje rozmowy (domyślnie tak). */
export function getThreadView(): boolean { try { return localStorage.getItem(KEY) !== "0"; } catch { return true; } }
export function setThreadView(on: boolean) { try { localStorage.setItem(KEY, on ? "1" : "0"); } catch { /* pamięć niedostępna */ } }
