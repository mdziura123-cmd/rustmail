import { Fragment, memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, errText } from "./api";
import { ReceiveButton } from "./ReceiveButton";
import { useStable } from "./useStable";
import type { ImapFolder, ImapRow } from "./types";
import { fmtDate } from "./util";
import { ActIcon } from "./ActIcon";
import { useContextMenu, type MenuEntry } from "./ContextMenu";
import { FOLDERS } from "./folders";
import { imapPrioKey, sortSearchResults } from "./prioSort";
import { prio, usePrioLevels } from "./prio";
import { useFlagsFirst, flagsFirst, setFlagsFirst } from "./listPrefs";
import { PickBar } from "./Sheet";
import { flagMatches, type FlagFilter } from "./searchQuery";
import { PrioFlag } from "./PrioUi";
import { EmptyState, emptyFor, ListSkeleton } from "./Empty";
import { dragSource, RowActions, usePullRefresh, type DragMail, type dropTarget, type RowAct, type swipeRow } from "./rowExtras";
import { getThreadView, groupRows, setThreadView } from "./threads";
import { Avatar } from "./Avatar";
import { clientRect, listText } from "./display";
import { senderName } from "./people";
import { logEvent } from "./eventLog";
import { emailOf } from "./mailView";
import { widgetState } from "./widget";
import { accHue, accLabel, ALL, merge, nextPart, toShared, type Part } from "./unified";

const FOLDER_ICON = Object.fromEntries(FOLDERS.map((f) => [f.id, f])) as Record<string, (typeof FOLDERS)[number]>;
const OTHER_ICON = "M3 7h7l2 2h9v10H3z";

const UNREAD_ICON = "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8z";

function Icon({ d }: { d: string }) {
  return (
    <svg className="icon" viewBox="0 0 24 24" aria-hidden="true">
      <path d={d} />
    </svg>
  );
}

/** Polskie nazwy i ikony folderów. Pierwszy folder danej roli dostaje stałą nazwę, kolejne zachowują własną. */
export function folderDisplay(folders: ImapFolder[]): Record<string, { label: string; icon: string }> {
  const out: Record<string, { label: string; icon: string }> = {};
  const used = new Set<string>();
  for (const f of folders) {
    let role = f.role;
    if (role === "other" && /(^|\/)(archive|archiwum)$/i.test(f.name)) role = "archive";
    const std = FOLDER_ICON[role];
    if (std && !used.has(role)) {
      used.add(role);
      out[f.name] = { label: std.label, icon: std.icon };
    } else {
      out[f.name] = { label: f.label.replace(/\//g, " › "), icon: std ? std.icon : OTHER_ICON };
    }
  }
  return out;
}

/** Zawartość pierwszego ekranu konta (z pamięci albo z serwera). */
interface StartView { folders: ImapFolder[]; folder: string; rows: ImapRow[]; next: number | null; counts: Record<string, number> }

/** Listy folderów obejrzanych w tej sesji: po powrocie do folderu widać je od razu, a aktualna przychodzi po chwili. */
const seen = new Map<string, { rows: ImapRow[]; next: number | null }>();
const seenKey = (account: string, folder: string) => account + "\n" + folder;
/** Zapomina listy konta usuniętego z aplikacji. */
export function forgetLists(account: string) {
  for (const k of [...seen.keys()]) if (k.startsWith(account + "\n") || k.startsWith(ALL + "\n")) seen.delete(k);
}

/** Część wspólnej skrzynki razem z folderami konta (potrzebne do zapamiętania pierwszego ekranu). */
interface AccPart extends Part { folders: ImapFolder[]; counts: Record<string, number>; offline: boolean; err: string | null }
const SHARED: ImapFolder[] = [{ name: ALL, label: "Odebrane", role: "inbox" }];

/** Wiadomości schowane z listy przed odpowiedzią serwera: `done` po powodzeniu, `undo` przywraca je po błędzie. */
export interface Held { done: () => void; undo: (ids: number[]) => void }

/** Stan widoku jednego konta albo wspólnej skrzynki (`account` = ALL, wtedy `accs` to adresy wszystkich kont). */
export function useImapView(account: string | null, accs: string[]) {
  const [folders, setFolders] = useState<ImapFolder[]>([]);
  const [folder, setFolder] = useState("");
  const [rows, setRows] = useState<ImapRow[]>([]);
  const [next, setNext] = useState<number | null>(null);
  const [loading, setLoading] = useState(false);
  /** Lista z pamięci tego urządzenia (brak połączenia, tryb offline). */
  const [offline, setOffline] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [term, setTerm] = useState("");
  const [counts, setCounts] = useState<Record<string, number>>({});
  const seq = useRef(0);
  const levels = usePrioLevels();
  const ff = useFlagsFirst();
  const flagRef = useRef<FlagFilter>("any");
  const [unreadView, setUnreadView] = useState(false);
  const rowsRef = useRef<ImapRow[]>([]);
  rowsRef.current = rows;
  const countsTimer = useRef(0);
  /** Wiadomości w trakcie przenoszenia: nie wracają na listę, nawet gdy odświeży się ona przed odpowiedzią serwera. */
  const moving = useRef(new Set<string>());
  const parts = useRef<AccPart[]>([]);
  const at = useRef({ account, folder });
  at.current = { account, folder };
  const shared = account === ALL;
  const accKey = shared ? accs.join("\n") : "";

  /** Kolejność listy: od najnowszych, a przy „flagi na górze” najpierw oznaczone. */
  const order = (acc: string, name: string, l: ImapRow[]) => {
    const vis = moving.current.size > 0 ? l.filter((r) => !moving.current.has(imapPrioKey(acc, name, r.uid))) : l;
    return flagsFirst() ? sortSearchResults(vis, (r) => r.dateMs, (r) => prio.get(imapPrioKey(acc, name, r.uid))) : vis;
  };

  // Wyniki wyszukiwania (albo cała lista przy włączonym „flagi na górze”) układają się na nowo, gdy zmieni się flaga.
  useEffect(() => {
    if (!account || !folder) return;
    setRows((prev) => {
      const flagged = Boolean(term) || ff;
      const sorted = sortSearchResults(prev, (r) => r.dateMs, (r) => (flagged ? levels[imapPrioKey(account, folder, r.uid)] ?? 0 : 0));
      return sorted.every((r, i) => r === prev[i]) ? prev : sorted;
    });
  }, [levels, term, ff, account, folder]);

  // Licznik nieprzeczytanych zmienia się od razu, a po chwili jest odświeżany z serwera (prawdziwa wartość).
  const bumpCount = (name: string, d: number) => {
    if (d === 0) return;
    setCounts((c) => (name in c ? { ...c, [name]: Math.max(0, c[name] + d) } : c));
    window.clearTimeout(countsTimer.current);
    if (account) countsTimer.current = window.setTimeout(() => loadCounts(account), 1500);
  };
  const loadCounts = useCallback((acc: string) => {
    if (acc !== ALL) {
      api.imapCounts(acc).then((c) => { if (at.current.account === acc) setCounts(Object.fromEntries(c.map((x) => [x.name, x.unseen]))); }).catch(() => {});
      return;
    }
    void Promise.all(parts.current.map((p) => api.imapCounts(p.account).then((c) => { p.counts = Object.fromEntries(c.map((x) => [x.name, x.unseen])); }).catch(() => undefined)))
      .then(() => { if (at.current.account === ALL) setCounts(sharedCounts()); });
  }, []);
  const sharedCounts = () => ({ [ALL]: parts.current.reduce((n, p) => n + (p.counts[p.folder] ?? 0), 0) });

  // ---------- Jedno konto ----------
  const load = async (acc: string, name: string, offset: number, append: boolean) => {
    if (acc === ALL) { await (append ? moreShared() : loadShared()); return; }
    const my = ++seq.current;
    setLoading(true); setErr(null);
    try {
      const p = await api.imapList(acc, name, offset);
      if (my !== seq.current) return;
      await prio.ensure(p.rows.map((r) => imapPrioKey(acc, name, r.uid)));
      if (my !== seq.current) return;
      // Nowa poczta mogła przesunąć numerację stron – ta sama wiadomość nie może być na liście dwa razy.
      setRows((prev) => order(acc, name, append ? [...prev, ...p.rows.filter((r) => !prev.some((x) => x.uid === r.uid))] : p.rows));
      setNext(p.next); setOffline(Boolean(p.offline));
    } catch (e) { if (my === seq.current) setErr(errText(e)); }
    finally { if (my === seq.current) setLoading(false); }
  };

  /** Otwiera folder: najpierw lista z pamięci (sesji albo zaszyfrowanej bazy), potem aktualna z serwera. */
  const show = (acc: string, name: string) => {
    const had = seen.get(seenKey(acc, name));
    setFolder(name); setNext(null); setRows(order(acc, name, had?.rows ?? []));
    let fresh = false;
    void load(acc, name, 0, false).finally(() => { fresh = true; });
    if (had || acc === ALL) return;
    const my = seq.current;
    api.imapListCached(acc, name).then(async (p) => {
      if (!p || p.rows.length === 0) return;
      await prio.ensure(p.rows.map((r) => imapPrioKey(acc, name, r.uid)));
      if (my === seq.current && !fresh) setRows((prev) => (prev.length > 0 ? prev : order(acc, name, p.rows)));
    }).catch(() => undefined);
  };

  // ---------- Wspólna skrzynka ----------
  const publish = async (my: number) => {
    await prio.ensure(parts.current.flatMap((p) => p.rows.map((r) => imapPrioKey(ALL, ALL, r.uid))));
    if (my !== seq.current) return;
    const m = merge(parts.current);
    setRows(order(ALL, ALL, m.rows));
    setNext(m.more ? 1 : null);
    setCounts(sharedCounts());
    for (const p of parts.current) if (p.folder && !p.err) widgetState(p.account, p.counts[p.folder] ?? 0, p.rows);
    setOffline(parts.current.length > 0 && parts.current.every((p) => p.offline));
    const bad = parts.current.filter((p) => p.err);
    setErr(bad.length > 0 ? bad.map((p) => `${p.account}: ${p.err}`).join(" · ") : null);
  };
  /** Odświeża konta równolegle; każde pokazuje się, gdy tylko odpowie, więc wolny serwer nie wstrzymuje reszty. */
  const loadShared = async (only?: string) => {
    const my = ++seq.current;
    setLoading(true);
    await Promise.all(parts.current.filter((p) => !only || p.account === only).map(async (p) => {
      try {
        if (p.folder) {
          const r = await api.imapList(p.account, p.folder, 0);
          if (my !== seq.current) return;
          Object.assign(p, { rows: toShared(p.account, p.folder, r.rows), next: r.next, offline: Boolean(r.offline), err: null });
        } else {
          const s = await api.imapStart(p.account);
          if (my !== seq.current) return;
          const c = Object.fromEntries(s.counts.map((x) => [x.name, x.unseen]));
          Object.assign(p, { folders: s.folders, folder: s.folder, counts: c, rows: toShared(p.account, s.folder, s.page.rows), next: s.page.next, offline: Boolean(s.page.offline), err: null });
          if (!s.page.offline) void api.startCachePut("i:" + p.account, { folders: s.folders, folder: s.folder, rows: s.page.rows.slice(0, 25), next: null, counts: c } satisfies StartView).catch(() => undefined);
        }
      } catch (e) { if (my !== seq.current) return; p.err = errText(e); }
      await publish(my);
    }));
    if (my === seq.current) setLoading(false);
  };
  const moreShared = async () => {
    const my = ++seq.current;
    setLoading(true);
    const before = rowsRef.current.length;
    for (let i = 0; i < 6; i++) {
      const p = nextPart(parts.current);
      if (!p || p.next === null) break;
      try {
        const r = await api.imapList(p.account, p.folder, p.next);
        if (my !== seq.current) return;
        p.rows = [...p.rows, ...toShared(p.account, p.folder, r.rows).filter((x) => !p.rows.some((y) => y.uid === x.uid))];
        p.next = r.next;
      } catch (e) { if (my === seq.current) { setErr(`${p.account}: ${errText(e)}`); setLoading(false); } return; }
      if (merge(parts.current).rows.length >= before + 25) break;
    }
    await publish(my);
    if (my === seq.current) setLoading(false);
  };

  useEffect(() => {
    seq.current++;
    setFolders([]); setFolder(""); setRows([]); setNext(null); setErr(null); setTerm(""); setCounts({}); setOffline(false); setUnreadView(false);
    if (!account) return;
    const t0 = performance.now();
    if (account === ALL) {
      parts.current = accs.map((a) => ({ account: a, folder: "", rows: [], next: null, folders: [], counts: {}, offline: false, err: null }));
      setFolders(SHARED); setFolder(ALL);
      if (accs.length === 0) { setLoading(true); return; }
      const mine = parts.current;
      // Zapamiętane pierwsze strony kont (od razu), potem aktualne z serwerów.
      for (const p of mine) {
        api.startCacheGet<StartView>("i:" + p.account).then((c) => {
          if (!c || parts.current !== mine || p.folder || !Array.isArray(c.rows)) return;
          p.rows = toShared(p.account, c.folder, c.rows); p.counts = c.counts;
          const my = seq.current;
          void publish(my);
        }).catch(() => undefined);
      }
      void loadShared().then(() => logEvent("Start", `Wspólna skrzynka po ${Math.round(performance.now() - t0)} ms.`));
      return;
    }
    const my = seq.current;
    let dead = false;
    let fresh = false;
    setLoading(true);
    const first = async (s: StartView) => {
      await prio.ensure(s.rows.map((r) => imapPrioKey(account, s.folder, r.uid)));
      if (dead) return false;
      setFolders(s.folders);
      setCounts(s.counts);
      // Gdy w międzyczasie wybrano inny folder albo wyszukiwanie, lista zostaje bez zmian.
      if (my !== seq.current) return true;
      setFolder(s.folder);
      setRows(order(account, s.folder, s.rows));
      setNext(s.next);
      return true;
    };
    // Najpierw lista z poprzedniego razu (od razu), potem aktualna z serwera.
    api.startCacheGet<StartView>("i:" + account).then(async (c) => {
      if (!c || dead || fresh || !Array.isArray(c.rows) || !Array.isArray(c.folders)) return;
      if (await first({ ...c, next: null })) logEvent("Start", `Zapamiętana lista po ${Math.round(performance.now() - t0)} ms.`);
    }).catch(() => undefined);
    api.imapStart(account).then(async (s) => {
      fresh = true;
      if (!dead) setOffline(Boolean(s.page.offline));
      if (await first({ folders: s.folders, folder: s.folder, rows: s.page.rows, next: s.page.next, counts: Object.fromEntries(s.counts.map((x) => [x.name, x.unseen])) })) {
        logEvent("Start", `Lista z serwera po ${Math.round(performance.now() - t0)} ms.`);
      }
    }).catch((e) => { if (!dead && my === seq.current) setErr(errText(e)); })
      .finally(() => { if (!dead && my === seq.current) setLoading(false); });
    return () => { dead = true; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [account, accKey]);

  // Zapamiętanie pierwszej strony skrzynki odbiorczej na następne uruchomienie.
  const inbox = (folders.find((x) => x.role === "inbox") ?? folders[0])?.name;
  useEffect(() => {
    if (!account || !folder || term || unreadView || loading || err) return;
    if (!shared) seen.set(seenKey(account, folder), { rows: rows.slice(0, 100), next });
    if (shared) { for (const p of parts.current) if (p.folder && !p.err) widgetState(p.account, p.counts[p.folder] ?? 0, p.rows); return; }
    if (folder !== inbox) return;
    widgetState(account, counts[folder] ?? 0, rows);
    const t = window.setTimeout(() => {
      const newest = [...rows].sort((a, b) => b.dateMs - a.dateMs).slice(0, 25);
      void api.startCachePut("i:" + account, { folders, folder, rows: newest, next: null, counts } satisfies StartView).catch(() => undefined);
    }, 1500);
    return () => window.clearTimeout(t);
  }, [account, shared, folders, folder, inbox, rows, next, counts, term, unreadView, loading, err]);

  /** Wyszukiwanie w folderze konta albo w Odebranych wszystkich kont. */
  const find = async (acc: string, inFolder: string, q: string) => {
    const att = q.match(/^za[łl]acznik:\s*(.+)$/i);
    return att ? api.imapSearchAttachments(acc, inFolder, att[1]) : api.imapSearch(acc, inFolder, q);
  };
  const findShared = async (q: string) => {
    const ready = parts.current.filter((p) => p.folder);
    const got = await Promise.allSettled(ready.map((p) => find(p.account, p.folder, q)));
    const bad = got.flatMap((g, i) => (g.status === "rejected" ? [`${ready[i].account}: ${errText(g.reason)}`] : []));
    if (bad.length > 0 && bad.length === ready.length) throw bad.join(" · ");
    return {
      rows: got.flatMap((g, i) => (g.status === "fulfilled" ? toShared(ready[i].account, ready[i].folder, g.value.rows) : [])),
      offline: got.every((g) => g.status === "fulfilled" && Boolean(g.value.offline)), warn: bad.join(" · "),
    };
  };
  const search = async (q: string, flag: FlagFilter = flagRef.current, inFolder: string = folder, unreadTab = false) => {
    if (!account || !inFolder || !q.trim()) return;
    flagRef.current = flag;
    setUnreadView(unreadTab);
    const my = ++seq.current;
    const again = q.trim() === term;
    setTerm(q.trim()); setLoading(true); setErr(null);
    const fits = (l: ImapRow[]) => {
      const lv = (r: ImapRow) => prio.get(imapPrioKey(account, inFolder, r.uid));
      return sortSearchResults(l.filter((r) => flagMatches(lv(r), flag) && !moving.current.has(imapPrioKey(account, inFolder, r.uid))), (r) => r.dateMs, lv);
    };
    // Trafienia znane na tym urządzeniu widać od razu, a pełne wyniki z serwera zastępują je po chwili.
    let answered = false;
    if (!again && !unreadTab) void (async () => {
      const places = shared ? parts.current.filter((p) => p.folder) : [{ account, folder: inFolder }];
      const got = (await Promise.all(places.map(async (p) => {
        const l = await api.imapSearchCached(p.account, p.folder, q.trim()).catch(() => []);
        return shared ? toShared(p.account, p.folder, l) : l;
      }))).flat();
      if (got.length === 0) return;
      await prio.ensure(got.map((r) => imapPrioKey(account, inFolder, r.uid)));
      if (my === seq.current && !answered) { setRows(fits(got)); setNext(null); }
    })();
    try {
      const p = shared ? await findShared(q.trim()) : { ...(await find(account, inFolder, q.trim())), warn: "" };
      if (my !== seq.current) return;
      await prio.ensure(p.rows.map((r) => imapPrioKey(account, inFolder, r.uid)));
      if (my !== seq.current) return;
      answered = true;
      setRows(fits(p.rows)); setNext(null); setOffline(Boolean(p.offline));
      if (p.warn) setErr(p.warn);
    } catch (e) { if (my === seq.current) setErr(errText(e)); }
    finally { if (my === seq.current) setLoading(false); }
  };

  /** Zmiana wierszy także w częściach wspólnej skrzynki, żeby nie cofnęło jej doczytanie kolejnego konta. */
  const inParts = (f: (rows: ImapRow[], p: AccPart) => ImapRow[]) => { for (const p of parts.current) p.rows = f(p.rows, p); };
  const drop = (ids: number[]) => {
    const gone = new Set(ids);
    const old = rowsRef.current.filter((r) => gone.has(r.uid));
    if (old.length === 0) return old;
    setRows((prev) => prev.filter((r) => !gone.has(r.uid)));
    // Strony liczą się od góry folderu, więc po usunięciu n wiadomości następna zaczyna się o n wcześniej.
    if (shared) inParts((l, p) => { const k = l.filter((r) => !gone.has(r.uid)); if (p.next !== null) p.next = Math.max(0, p.next - (l.length - k.length)); return k; });
    else if (!term) setNext((n) => (n === null ? null : Math.max(0, n - old.length)));
    bumpCount(folder, -old.filter((r) => r.unread).length);
    return old;
  };

  // Stałe odwołania: lista i panel folderów rysują się tylko po zmianie danych, a nie po każdej zmianie w oknie.
  const act = useStable({
    pickUnread: () => {
      const inbox = folders.find((x) => x.role === "inbox");
      if (account && inbox) { setFolder(inbox.name); setRows([]); setNext(null); void search("is:unread", "any", inbox.name, true); }
    },
    pick: (name: string) => { if (account) { setUnreadView(false); setTerm(""); show(account, name); } },
    refresh: (only?: string) => {
      if (!account || !folder) return;
      if (term) void search(term);
      else if (shared) void loadShared(only);
      else void load(account, folder, 0, false);
      loadCounts(account);
    },
    search: (q: string, flag: FlagFilter = "any") => void search(q, flag),
    clearSearch: () => {
      setTerm(""); setUnreadView(false); flagRef.current = "any";
      if (!account || !folder) return;
      if (shared) setRows(order(ALL, ALL, merge(parts.current).rows));
      show(account, folder);
    },
    more: () => { if (account && folder && next !== null) void load(account, folder, next, true); },
    patch: (ids: number | number[], p: Partial<ImapRow>) => {
      const set = new Set(typeof ids === "number" ? [ids] : ids);
      const change = (l: ImapRow[]) => l.map((r) => (set.has(r.uid) ? { ...r, ...p } : r));
      if (p.unread !== undefined) bumpCount(folder, rowsRef.current.filter((r) => set.has(r.uid) && r.unread !== p.unread).length * (p.unread ? 1 : -1));
      setRows(change);
      if (shared) inParts(change);
    },
    /** Po założeniu folderu (import): sama lista folderów, bez zmiany widoku. */
    reloadFolders: () => { if (account && !shared) { api.imapFolders(account).then(setFolders).catch(() => undefined); loadCounts(account); } },
    remove: (ids: number | number[]) => { drop(typeof ids === "number" ? [ids] : ids); },
    /** Chowa wiadomości od razu, zanim serwer potwierdzi przeniesienie. */
    hold: (ids: number[]): Held => {
      const where = { account: account ?? "", folder };
      const key = (id: number) => imapPrioKey(where.account, where.folder, id);
      ids.forEach((id) => moving.current.add(key(id)));
      const old = drop(ids);
      return {
        // Lista pobierana w trakcie przenoszenia mogła jeszcze zawierać te wiadomości – dlatego dopiero po chwili.
        done: () => { window.setTimeout(() => ids.forEach((id) => moving.current.delete(key(id))), 8000); },
        undo: (back) => {
          back.forEach((id) => moving.current.delete(key(id)));
          const rowsBack = old.filter((r) => back.includes(r.uid));
          if (rowsBack.length === 0 || at.current.account !== where.account || at.current.folder !== where.folder) return;
          const merged = (l: ImapRow[], add: ImapRow[]) => [...l, ...add.filter((r) => !l.some((x) => x.uid === r.uid))].sort((a, b) => b.dateMs - a.dateMs);
          setRows((prev) => order(where.account, where.folder, merged(prev, rowsBack)));
          if (where.account === ALL) inParts((l, p) => { const add = rowsBack.filter((r) => r.acc === p.account); if (p.next !== null) p.next += add.length; return merged(l, add); });
          else setNext((n) => (n === null ? null : n + rowsBack.length));
          bumpCount(where.folder, rowsBack.filter((r) => r.unread).length);
        },
      };
    },
  });
  return useMemo(
    () => ({ account, folders, folder, rows, next, loading, offline, err, term, counts, unreadView, ...act }),
    [account, folders, folder, rows, next, loading, offline, err, term, counts, unreadView, act],
  );
}
export type ImapView = ReturnType<typeof useImapView>;

export const ImapSidebarNav = memo(function ImapSidebarNav({ imap, drop }: { imap: ImapView; drop?: (folder: string) => ReturnType<typeof dropTarget> }) {
  const names = folderDisplay(imap.folders);
  return (
    <>
      {imap.folders.map((f) => {
        const d = names[f.name];
        const here = f.name === imap.folder && !imap.unreadView;
        return (
          <Fragment key={f.name}>
            <button className={"folder" + (here ? " active" : "")} title={d.label} onClick={() => imap.pick(f.name)} aria-current={here} {...drop?.(f.name)}>
              <Icon d={d.icon} />
              <span>{d.label}</span>
              {(imap.counts[f.name] ?? 0) > 0 && <span className={"badge" + (f.role === "inbox" ? "" : " muted")}>{imap.counts[f.name]}</span>}
            </button>
            {f.role === "inbox" && (
              <button className={"folder" + (imap.unreadView ? " active" : "")} title="Nieprzeczytane" onClick={imap.pickUnread} aria-current={imap.unreadView}>
                <Icon d={UNREAD_ICON} />
                <span>Nieprzeczytane</span>
              </button>
            )}
          </Fragment>
        );
      })}
      {imap.folders.length === 0 && !imap.loading && !imap.err && <p className="hint pad">Brak folderów.</p>}
    </>
  );
});

/** Jeden wiersz listy. Rysuje się tylko wtedy, gdy zmieni się ta wiadomość, jej zaznaczenie, flaga albo rozwinięcie. */
const ImapRowItem = memo(function ImapRowItem({ r, unread, active, picked, head, extra, expanded, level, group, tag, acts, swipe, drag, onRowClick, onToggle, bind }: {
  r: ImapRow; unread: boolean; active: boolean; picked: boolean; head: boolean;
  /** Ile starszych wiadomości tej rozmowy kryje się pod wierszem. */
  extra: number; expanded: boolean; level: number; group: string;
  /** Rola folderu i sposób pokazywania tekstu – ich zmiana rysuje wiersz na nowo. */
  role: string; disp: number;
  acts: (r: ImapRow) => RowAct[]; swipe: (r: ImapRow) => ReturnType<typeof swipeRow>; drag: (r: ImapRow) => DragMail;
  /** Oznaczenie konta (tylko na wspólnej liście). */
  tag: string;
  onRowClick: (e: React.MouseEvent, r: ImapRow) => void; onToggle: (group: string) => void;
  bind: (r: ImapRow) => ReturnType<ReturnType<typeof useContextMenu>["bind"]>;
}) {
  return (
    <li className={(picked ? "picked" : "") + (head ? "" : " thr-child") + (head && extra > 0 ? " thr-head" : "")} {...swipe(r)}>
      <button className={"row with-av" + (active ? " active" : "") + (unread ? " unread" : "")}
        aria-pressed={picked} {...dragSource(() => drag(r))} onClick={(e) => onRowClick(e, r)} {...bind(r)}>
        <Avatar className="row-av" name={senderName(r.from)} email={emailOf(r.from)} size={head ? 32 : 24} />
        <span className="who" title={r.from}>{unread && <i className="udot" role="img" aria-label="Nieprzeczytana" />}{senderName(r.from)}</span>
        <span className="when"><PrioFlag level={level} />{r.starred ? "★ " : ""}{fmtDate(r.dateMs)}</span>
        <span className="subj">{tag && <span className="acc-tag" title={r.acc} style={{ ["--hue" as string]: accHue(r.acc ?? "") }}>{tag}</span>}{listText(r.subject) || "(bez tematu)"}</span>
      </button>
      {head && extra > 0 && (
        <button className="thr-count" aria-expanded={expanded} onClick={() => onToggle(group)}
          title={expanded ? "Zwiń rozmowę" : `Pokaż całą rozmowę (${extra + 1} wiadomości)`}>
          {extra + 1}<svg viewBox="0 0 24 24" aria-hidden="true"><path d={expanded ? "M6 15l6-6 6 6" : "M6 9l6 6 6-6"} /></svg>
        </button>
      )}
      <RowActions acts={acts(r)} />
    </li>
  );
});

export const ImapListPane = memo(function ImapListPane({ imap, accs, role, openUid, selected, disp, onRowClick, onSelectAll, onClear, onBulk, rowMenu, menuButton, rowActs, rowSwipe, rowDrag, onPullRefresh, saveSearch, notice }: {
  imap: ImapView;
  /** Adresy wszystkich kont (do oznaczeń na wspólnej liście). */
  accs: string[]; role: string; openUid: number | null; selected: Set<number>;
  /** Zmienia się po zmianie sposobu pokazywania tekstu (tryb biurowy). */
  disp: number;
  onRowClick: (e: React.MouseEvent, r: ImapRow) => void; onSelectAll: () => void; onClear: () => void; onBulk: (action: string) => void;
  /** Pozycje menu prawego przycisku dla wiadomości. */
  rowMenu: (r: ImapRow) => MenuEntry[];
  /** Przycisk „Foldery” pokazywany w wąskim układzie okna. */
  menuButton?: React.ReactNode;
  /** Szybkie akcje przy najechaniu, gesty dotykowe, przeciąganie i „pociągnij, aby odświeżyć”. */
  rowActs: (r: ImapRow) => RowAct[];
  rowSwipe: (r: ImapRow) => ReturnType<typeof swipeRow>;
  rowDrag: (r: ImapRow) => DragMail;
  onPullRefresh: () => void;
  /** Przycisk „Zapisz wyszukiwanie” (gdy trwa wyszukiwanie). */
  saveSearch?: React.ReactNode;
  /** Informacja nad listą (wąskie okno i telefon, gdzie nie widać obok wiadomości). */
  notice?: React.ReactNode;
}) {
  const cm = useContextMenu();
  const label = imap.unreadView ? "Nieprzeczytane" : imap.term ? `Wyniki: „${imap.term}”` : (folderDisplay(imap.folders)[imap.folder]?.label ?? "");
  const levels = usePrioLevels();
  const pull = usePullRefresh(onPullRefresh);
  // Rozmowy: wiadomości z tym samym wątkiem pod jednym wierszem (z licznikiem); rozwinięcie pokazuje resztę.
  const [threaded, setThreaded] = useState(getThreadView);
  const [open, setOpen] = useState<Set<string>>(() => new Set());
  const groups = useMemo(() => (threaded ? groupRows(imap.rows) : imap.rows.map((r) => ({ key: "uid:" + r.uid, rows: [r] }))), [threaded, imap.rows]);
  // Starsze wiadomości doczytują się same, gdy przewijanie zbliża się do końca listy. Jedno doczytanie na raz; następne
  // dopiero, gdy lista urosła – dlatego błąd serwera albo pusta strona nie zapętli pobierania (zostaje przycisk).
  const moreRef = useRef<HTMLButtonElement>(null);
  const count = imap.rows.length;
  const canMore = imap.next !== null && !imap.loading && !imap.err && !imap.offline;
  const tried = useRef(false);
  const where = `${imap.account}\n${imap.folder}`;
  const loadMore = imap.more;
  useEffect(() => { tried.current = false; }, [count, where]);
  useEffect(() => {
    const el = moreRef.current;
    if (!el || !canMore || typeof IntersectionObserver === "undefined") return;
    const o = new IntersectionObserver((e) => {
      if (tried.current || !e.some((x) => x.isIntersecting)) return;
      tried.current = true;
      loadMore();
    }, { root: el.closest(".list"), rootMargin: "0px 0px 500px 0px" });
    o.observe(el);
    return () => o.disconnect();
  }, [canMore, count, where, loadMore]);
  const own = useStable({
    toggle: (k: string) => setOpen((prev) => { const n = new Set(prev); if (n.has(k)) n.delete(k); else n.add(k); return n; }),
    bind: (r: ImapRow) => cm.bind(() => rowMenu(r)),
  });
  return (
    <section className="list" aria-label="Lista wiadomości" {...pull.handlers}>
      {pull.indicator}
      <header className="list-head">
        {menuButton}
        <h2>{label}{imap.account && <span className="head-acc"><span className="head-sep"> · </span>{imap.account === ALL ? "wszystkie konta" : imap.account}</span>}</h2>
        {imap.term && saveSearch}
        <ReceiveButton busy={imap.loading} onClick={() => imap.refresh()} />
        <button className="icon-btn" title="Opcje listy" aria-label="Opcje listy" aria-haspopup="menu" onClick={(e) => {
          const r = clientRect(e.currentTarget);
          cm.show(r.right - 260, r.bottom + 4, [
            { label: "Grupuj w rozmowy", icon: "reply", checked: threaded, onClick: () => { setThreaded(!threaded); setThreadView(!threaded); } },
            { label: "Flagi na górze listy", icon: "flag", checked: flagsFirst(), onClick: () => setFlagsFirst(!flagsFirst()) },
            "sep",
            { label: "Zaznacz wszystkie", icon: "selectAll", disabled: imap.rows.length === 0, onClick: onSelectAll },
          ]);
        }}><ActIcon n="more" /></button>
      </header>
      {notice}
      {imap.err && <p className="error pad" role="alert">{imap.err}</p>}
      {imap.offline && (
        <p className="offline-note" role="status">
          Brak połączenia – pokazuję wiadomości zapisane na tym urządzeniu (mogą być nieaktualne).
          {imap.term ? " Wyszukiwanie obejmuje tylko wiadomości, które były już otwierane." : ""}
        </p>
      )}
      {imap.term && imap.loading && !imap.unreadView && imap.rows.length > 0 && <p className="searching" role="status">Szukam dalej na serwerze…</p>}
      {selected.size > 0 && (
        <PickBar count={selected.size} onClear={onClear} onMore={(e) => {
          const r = clientRect(e.currentTarget);
          cm.show(r.right - 260, r.bottom + 4, [
            { label: "Oznacz jako nieprzeczytane", icon: "unread", onClick: () => onBulk("unread") },
            { label: role === "spam" ? "To nie spam" : "Oznacz jako spam", icon: role === "spam" ? "notspam" : "spam", onClick: () => onBulk(role === "spam" ? "inbox" : "spam") },
            { label: "Zaznacz wszystkie", icon: "selectAll", onClick: onSelectAll },
          ]);
        }}>
          {role === "inbox" && <button title="Archiwizuj zaznaczone (e)" aria-label="Archiwizuj zaznaczone" onClick={() => onBulk("archive")}><ActIcon n="archive" /></button>}
          <button aria-label={role === "trash" ? "Przywróć zaznaczone z kosza" : "Usuń zaznaczone"} onClick={() => onBulk(role === "trash" ? "inbox" : "trash")}><ActIcon n={role === "trash" ? "restore" : "trash"} /></button>
          <button title="Oznacz zaznaczone jako przeczytane (Shift+I)" aria-label="Oznacz zaznaczone jako przeczytane" onClick={() => onBulk("read")}><ActIcon n="read" /></button>
        </PickBar>
      )}
      {imap.loading && !imap.err && imap.rows.length === 0 && <ListSkeleton />}
      {!imap.loading && !imap.err && imap.rows.length === 0 && <EmptyState {...emptyFor(imap.unreadView ? "unread" : role, Boolean(imap.term))} />}
      <ul>
        {groups.flatMap((g) => {
          const expanded = open.has(g.key);
          const extra = g.rows.length - 1;
          return g.rows.map((r, i) => {
            if (i > 0 && !expanded) return null;
            const head = i === 0;
            const unread = head && !expanded ? g.rows.some((x) => x.unread) : r.unread;
            return (
              <ImapRowItem key={r.uid} r={r} unread={unread} active={r.uid === openUid} picked={selected.has(r.uid)} head={head} extra={head ? extra : 0}
                expanded={expanded} level={levels[imapPrioKey(imap.account ?? "", imap.folder, r.uid)] ?? 0} group={g.key} tag={r.acc ? accLabel(r.acc, accs) : ""} role={role} disp={disp}
                acts={rowActs} swipe={rowSwipe} drag={rowDrag} onRowClick={onRowClick} onToggle={own.toggle} bind={own.bind} />
            );
          });
        })}
      </ul>
      {imap.next !== null && <button ref={moreRef} className="more" disabled={imap.loading} onClick={imap.more}>{imap.loading ? "Wczytywanie…" : "Wczytaj więcej"}</button>}
      {cm.menu}
    </section>
  );
});
