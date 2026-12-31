import { Fragment, useCallback, useEffect, useRef, useState } from "react";
import { api, errText } from "./api";
import { Attachments } from "./Attachments";
import { ReceiveButton } from "./ReceiveButton";
import { MessageBody } from "./MessageBody";
import { MessageMeta } from "./MessageMeta";
import { PgpMessage } from "./PgpMessage";
import { RiskBanner } from "./RiskBanner";
import { MuteButton } from "./MuteButton";
import { SenderSpamButton } from "./SenderSpamButton";
import { trainImap } from "./imapTrain";
import type { ImapActOut, ImapFolder, ImapMsg, ImapRow, MessageView } from "./types";
import { commandFor, isTypingTarget } from "./shortcuts";
import { fmtDate, fmtFull } from "./util";
import { ActIcon } from "./ActIcon";
import { useContextMenu, type MenuEntry } from "./ContextMenu";
import { FOLDERS } from "./folders";
import { imapPrioKey, sortSearchResults } from "./prioSort";
import { prio, usePrioLevels } from "./prio";
import { useFlagsFirst, flagsFirst, setFlagsFirst } from "./listPrefs";
import { PickBar, ReaderBar, ReplyBar, Sheet, SheetAct, SheetGroup } from "./Sheet";
import { toggleViewTools } from "./readerPrefs";
import { flagMatches, type FlagFilter } from "./searchQuery";
import { FlagsFirstToggle, PrioFlag, PrioMenu } from "./PrioUi";
import { EmptyState, emptyFor, ListSkeleton } from "./Empty";
import { printReader } from "./printing";
import { dragSource, RowActions, usePullRefresh, type DragMail, type dropTarget, type RowAct, type swipeRow } from "./rowExtras";
import { QuickReply } from "./QuickReply";
import { getThreadView, groupRows, setThreadView } from "./threads";
import { Avatar } from "./Avatar";
import { ContactCard } from "./ContactCard";
import { clientRect, listText } from "./display";
import { senderName } from "./people";
import { logEvent } from "./eventLog";
import { IS_ANDROID } from "./platform";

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

/** Polskie nazwy i ikony jak w Gmailu. Pierwszy folder danej roli dostaje nazwę z Gmaila, kolejne zachowują własną. */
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

const emailOf = (from: string) => (/<([^>]+)>/.exec(from)?.[1] ?? from).trim().toLowerCase();

export function toView(m: ImapMsg): MessageView {
  return {
    id: String(m.uid), from: m.from, fromEmail: emailOf(m.from), mine: false, dateMs: m.dateMs,
    body: m.text, htmlOnly: !m.text && !!m.html, html: m.html, attachments: [], to: m.to, cc: m.cc,
    replyTo: m.replyTo, messageId: m.messageId, references: m.references, risk: m.risk ?? { level: "none", score: 0, reasons: [] },
    unsubscribe: m.unsubscribe ?? null,
    auth: m.auth ?? "unknown",
  };
}

/** Stan widoku jednego konta IMAP: foldery, bieżący folder i lista wiadomości. */
/** Zawartość pierwszego ekranu konta (z pamięci albo z serwera). */
interface StartView { folders: ImapFolder[]; folder: string; rows: ImapRow[]; next: number | null; counts: Record<string, number> }

export function useImapView(account: string | null) {
  const [folders, setFolders] = useState<ImapFolder[]>([]);
  const [folder, setFolder] = useState("");
  const [rows, setRows] = useState<ImapRow[]>([]);
  const [next, setNext] = useState<number | null>(null);
  const [loading, setLoading] = useState(false);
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
    setCounts((c) => (name in c ? { ...c, [name]: Math.max(0, c[name] + d) } : c));
    window.clearTimeout(countsTimer.current);
    if (account) countsTimer.current = window.setTimeout(() => loadCounts(account), 1500);
  };
  const loadCounts = useCallback((acc: string) => {
    api.imapCounts(acc).then((c) => setCounts(Object.fromEntries(c.map((x) => [x.name, x.unseen])))).catch(() => {});
  }, []);

  const load = useCallback(async (acc: string, name: string, offset: number, append: boolean) => {
    const my = ++seq.current;
    setLoading(true); setErr(null);
    try {
      const p = await api.imapList(acc, name, offset);
      if (my !== seq.current) return;
      await prio.ensure(p.rows.map((r) => imapPrioKey(acc, name, r.uid)));
      if (my !== seq.current) return;
      const lv = (r: ImapRow) => prio.get(imapPrioKey(acc, name, r.uid));
      const ord = (l: ImapRow[]) => (flagsFirst() ? sortSearchResults(l, (r) => r.dateMs, lv) : l);
      setRows((prev) => ord(append ? [...prev, ...p.rows] : p.rows));
      setNext(p.next);
    } catch (e) { if (my === seq.current) setErr(errText(e)); }
    finally { if (my === seq.current) setLoading(false); }
  }, []);

  useEffect(() => {
    seq.current++;
    setFolders([]); setFolder(""); setRows([]); setNext(null); setErr(null); setTerm(""); setCounts({});
    if (!account) return;
    const my = seq.current;
    let dead = false;
    let fresh = false;
    setLoading(true);
    const t0 = performance.now();
    const show = async (s: StartView) => {
      await prio.ensure(s.rows.map((r) => imapPrioKey(account, s.folder, r.uid)));
      if (dead) return false;
      setFolders(s.folders);
      setCounts(s.counts);
      // Gdy w międzyczasie wybrano inny folder albo wyszukiwanie, lista zostaje bez zmian.
      if (my !== seq.current) return true;
      setFolder(s.folder);
      setRows(flagsFirst() ? sortSearchResults(s.rows, (r) => r.dateMs, (r) => prio.get(imapPrioKey(account, s.folder, r.uid))) : s.rows);
      setNext(s.next);
      return true;
    };
    // Najpierw lista z poprzedniego razu (od razu), potem aktualna z serwera.
    api.startCacheGet<StartView>("i:" + account).then(async (c) => {
      if (!c || dead || fresh || !Array.isArray(c.rows) || !Array.isArray(c.folders)) return;
      if (await show({ ...c, next: null })) logEvent("Start", `Zapamiętana lista po ${Math.round(performance.now() - t0)} ms.`);
    }).catch(() => undefined);
    api.imapStart(account).then(async (s) => {
      fresh = true;
      if (await show({ folders: s.folders, folder: s.folder, rows: s.page.rows, next: s.page.next, counts: Object.fromEntries(s.counts.map((x) => [x.name, x.unseen])) })) {
        logEvent("Start", `Lista z serwera po ${Math.round(performance.now() - t0)} ms.`);
      }
    }).catch((e) => { if (!dead && my === seq.current) setErr(errText(e)); })
      .finally(() => { if (!dead && my === seq.current) setLoading(false); });
    return () => { dead = true; };
  }, [account]);

  // Zapamiętanie pierwszej strony skrzynki odbiorczej na następne uruchomienie.
  const inbox = (folders.find((x) => x.role === "inbox") ?? folders[0])?.name;
  useEffect(() => {
    if (!account || !folder || folder !== inbox || term || unreadView || loading || err) return;
    const t = window.setTimeout(() => {
      const newest = [...rows].sort((a, b) => b.dateMs - a.dateMs).slice(0, 25);
      void api.startCachePut("i:" + account, { folders, folder, rows: newest, next: null, counts } satisfies StartView).catch(() => undefined);
    }, 1500);
    return () => window.clearTimeout(t);
  }, [account, folders, folder, inbox, rows, counts, term, unreadView, loading, err]);

  const search = async (q: string, flag: FlagFilter = flagRef.current, inFolder: string = folder, unreadTab = false) => {
    if (!account || !inFolder || !q.trim()) return;
    flagRef.current = flag;
    setUnreadView(unreadTab);
    const my = ++seq.current;
    setTerm(q.trim()); setLoading(true); setErr(null);
    try {
      const att = q.trim().match(/^za[łl]acznik:\s*(.+)$/i);
      const p = att ? await api.imapSearchAttachments(account, inFolder, att[1]) : await api.imapSearch(account, inFolder, q.trim());
      if (my !== seq.current) return;
      await prio.ensure(p.rows.map((r) => imapPrioKey(account, inFolder, r.uid)));
      if (my !== seq.current) return;
      const lv = (r: ImapRow) => prio.get(imapPrioKey(account, inFolder, r.uid));
      setRows(sortSearchResults(p.rows.filter((r) => flagMatches(lv(r), flag)), (r) => r.dateMs, lv)); setNext(null);
    } catch (e) { if (my === seq.current) setErr(errText(e)); }
    finally { if (my === seq.current) setLoading(false); }
  };

  return {
    account, folders, folder, rows, next, loading, err, term, counts, unreadView,
    pickUnread: () => {
      const inbox = folders.find((x) => x.role === "inbox");
      if (account && inbox) { setFolder(inbox.name); void search("is:unread", "any", inbox.name, true); }
    },
    pick: (name: string) => { if (account) { setUnreadView(false); setTerm(""); setFolder(name); void load(account, name, 0, false); } },
    refresh: () => { if (account && folder) { if (term) { void search(term); } else void load(account, folder, 0, false); loadCounts(account); } },
    search: (q: string, flag: FlagFilter = "any") => void search(q, flag),
    clearSearch: () => { setTerm(""); setUnreadView(false); flagRef.current = "any"; if (account && folder) void load(account, folder, 0, false); },
    more: () => { if (account && folder && next !== null) void load(account, folder, next, true); },
    patch: (uid: number, p: Partial<ImapRow>) => {
      const old = rowsRef.current.find((r) => r.uid === uid);
      setRows((prev) => prev.map((r) => (r.uid === uid ? { ...r, ...p } : r)));
      if (old && p.unread !== undefined && p.unread !== old.unread) bumpCount(folder, p.unread ? 1 : -1);
    },
    remove: (uid: number) => {
      const old = rowsRef.current.find((r) => r.uid === uid);
      setRows((prev) => prev.filter((r) => r.uid !== uid));
      if (old?.unread) bumpCount(folder, -1);
    },
  };
}
export type ImapView = ReturnType<typeof useImapView>;

export function ImapSidebarNav({ imap, drop }: { imap: ImapView; drop?: (folder: string) => ReturnType<typeof dropTarget> }) {
  return (
    <>
      {imap.folders.map((f) => {
        const d = folderDisplay(imap.folders)[f.name];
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
}

export function ImapListPane({ imap, role, openUid, selected, onRowClick, onSelectAll, onClear, onBulk, rowMenu, menuButton, rowActs, rowSwipe, rowDrag, onPullRefresh, saveSearch, phone }: {
  imap: ImapView; role: string; openUid: number | null; selected: Set<number>;
  onRowClick: (e: React.MouseEvent, r: ImapRow) => void; onSelectAll: () => void; onClear: () => void; onBulk: (action: string) => void;
  /** Pozycje menu prawego przycisku dla wiadomości. */
  rowMenu: (r: ImapRow) => MenuEntry[];
  /** Przycisk „Foldery” pokazywany w wąskim układzie okna. */
  menuButton?: React.ReactNode;
  /** Szybkie akcje przy najechaniu, gesty dotykowe, przeciąganie i „pociągnij, aby odświeżyć”. */
  rowActs?: (r: ImapRow) => RowAct[];
  rowSwipe?: (r: ImapRow) => ReturnType<typeof swipeRow>;
  rowDrag?: (r: ImapRow) => DragMail;
  onPullRefresh?: () => void;
  /** Przycisk „Zapisz wyszukiwanie” (gdy trwa wyszukiwanie). */
  saveSearch?: React.ReactNode;
  /** Telefon: jeden przycisk „Więcej” zamiast rzędu ikon. */
  phone?: boolean;
}) {
  const cm = useContextMenu();
  const label = imap.unreadView ? "Nieprzeczytane" : imap.term ? `Wyniki: „${imap.term}”` : (folderDisplay(imap.folders)[imap.folder]?.label ?? "");
  const levels = usePrioLevels();
  const pull = usePullRefresh(() => (onPullRefresh ?? imap.refresh)());
  // Rozmowy: wiadomości z tym samym wątkiem pod jednym wierszem (z licznikiem); rozwinięcie pokazuje resztę.
  const [threaded, setThreaded] = useState(getThreadView);
  const [open, setOpen] = useState<Set<string>>(() => new Set());
  const groups = threaded ? groupRows(imap.rows) : imap.rows.map((r) => ({ key: "uid:" + r.uid, rows: [r] }));
  const toggleGroup = (k: string) => setOpen((prev) => { const n = new Set(prev); if (n.has(k)) n.delete(k); else n.add(k); return n; });
  return (
    <section className="list" aria-label="Lista wiadomości" {...pull.handlers}>
      {pull.indicator}
      <header className="list-head">
        {menuButton}
        <h2>{label}{imap.account && <span className="head-acc"><span className="head-sep"> · </span>{imap.account}</span>}</h2>
        {imap.term && saveSearch}
        {!phone && <FlagsFirstToggle />}
        {!phone && <button className={"small thr-mode" + (threaded ? " on" : "")} aria-pressed={threaded}
          title={threaded ? "Pokaż każdą wiadomość osobno" : "Grupuj wiadomości w rozmowy"}
          onClick={() => { const v = !threaded; setThreaded(v); setThreadView(v); }}>
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 5h12v8H8l-4 3zM10 16h6l4 3v-8h-2" /></svg>
          <span>Rozmowy</span>
        </button>}
        <ReceiveButton busy={imap.loading} onClick={imap.refresh} />
        {phone && (
          <button className="icon-btn" aria-label="Opcje listy" aria-haspopup="menu" onClick={(e) => {
            const r = clientRect(e.currentTarget);
            cm.show(r.right - 260, r.bottom + 4, [
              { label: "Grupuj w rozmowy", icon: "reply", checked: threaded, onClick: () => { setThreaded(!threaded); setThreadView(!threaded); } },
              { label: "Flagi na górze listy", icon: "flag", checked: flagsFirst(), onClick: () => setFlagsFirst(!flagsFirst()) },
              "sep",
              { label: "Zaznacz wszystkie", icon: "selectAll", disabled: imap.rows.length === 0, onClick: onSelectAll },
            ]);
          }}><ActIcon n="more" /></button>
        )}
      </header>
      {imap.err && <p className="error pad" role="alert">{imap.err}</p>}
      {selected.size > 0 && phone && (
        <PickBar count={selected.size} onClear={onClear} onMore={(e) => {
          const r = clientRect(e.currentTarget);
          cm.show(r.right - 260, r.bottom + 4, [
            { label: "Oznacz jako nieprzeczytane", icon: "unread", onClick: () => onBulk("unread") },
            { label: role === "spam" ? "To nie spam" : "Oznacz jako spam", icon: role === "spam" ? "notspam" : "spam", onClick: () => onBulk(role === "spam" ? "inbox" : "spam") },
            { label: "Zaznacz wszystkie", icon: "selectAll", onClick: onSelectAll },
          ]);
        }}>
          {role === "inbox" && <button aria-label="Archiwizuj zaznaczone" onClick={() => onBulk("archive")}><ActIcon n="archive" /></button>}
          <button aria-label={role === "trash" ? "Przywróć zaznaczone z kosza" : "Usuń zaznaczone"} onClick={() => onBulk(role === "trash" ? "inbox" : "trash")}><ActIcon n={role === "trash" ? "restore" : "trash"} /></button>
          <button aria-label="Oznacz zaznaczone jako przeczytane" onClick={() => onBulk("read")}><ActIcon n="read" /></button>
        </PickBar>
      )}
      {selected.size > 0 && !phone && (
        <div className="bulkbar" role="toolbar" aria-label="Akcje na zaznaczonych">
          <strong>Zaznaczono: {selected.size}</strong>
          <button className="small" title="Zaznacz wszystkie na liście (Ctrl+A)" aria-label="Zaznacz wszystkie na liście (Ctrl+A)" onClick={onSelectAll}><ActIcon n="selectAll"/></button>
          {role === "inbox" && <button className="small" title="Archiwizuj zaznaczone (e)" aria-label="Archiwizuj zaznaczone (e)" onClick={() => onBulk("archive")}><ActIcon n="archive"/></button>}
          <button className="small" title={role === "trash" ? "Przywróć zaznaczone z kosza" : "Usuń zaznaczone – przenieś do kosza (Delete)"} aria-label={role === "trash" ? "Przywróć zaznaczone z kosza" : "Usuń zaznaczone – przenieś do kosza (Delete)"} onClick={() => onBulk(role === "trash" ? "inbox" : "trash")}><ActIcon n={role === "trash" ? "restore" : "trash"} /></button>
          <button className="small" title={role === "spam" ? "To nie spam – przenieś zaznaczone do skrzynki" : "Oznacz zaznaczone jako spam (!)"} aria-label={role === "spam" ? "To nie spam – przenieś zaznaczone do skrzynki" : "Oznacz zaznaczone jako spam (!)"} onClick={() => onBulk(role === "spam" ? "inbox" : "spam")}><ActIcon n={role === "spam" ? "notspam" : "spam"} /></button>
          <button className="small" title="Oznacz zaznaczone jako przeczytane (Shift+I)" aria-label="Oznacz zaznaczone jako przeczytane (Shift+I)" onClick={() => onBulk("read")}><ActIcon n="read"/></button>
          <button className="small" title="Oznacz zaznaczone jako nieprzeczytane (Shift+U)" aria-label="Oznacz zaznaczone jako nieprzeczytane (Shift+U)" onClick={() => onBulk("unread")}><ActIcon n="unread"/></button>
          <button className="small" title="Odznacz wszystko (Esc)" aria-label="Odznacz wszystko (Esc)" onClick={onClear}><ActIcon n="clear"/></button>
        </div>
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
              <li key={r.uid} className={(selected.has(r.uid) ? "picked" : "") + (head ? "" : " thr-child") + (head && extra > 0 ? " thr-head" : "")} {...rowSwipe?.(r)}>
                <button className={"row with-av" + (r.uid === openUid ? " active" : "") + (unread ? " unread" : "")}
                  aria-pressed={selected.has(r.uid)} {...(rowDrag ? dragSource(() => rowDrag(r)) : {})}
                  onClick={(e) => onRowClick(e, r)} {...cm.bind(() => rowMenu(r))}>
                  <Avatar className="row-av" name={senderName(r.from)} email={emailOf(r.from)} size={head ? 32 : 24} />
                  <span className="who" title={r.from}>{unread && <i className="udot" role="img" aria-label="Nieprzeczytana" />}{senderName(r.from)}</span>
                  <span className="when"><PrioFlag level={levels[imapPrioKey(imap.account ?? "", imap.folder, r.uid)] ?? 0} />{r.starred ? "★ " : ""}{fmtDate(r.dateMs)}</span>
                  <span className="subj">{listText(r.subject) || "(bez tematu)"}</span>
                </button>
                {head && extra > 0 && (
                  <button className="thr-count" aria-expanded={expanded} onClick={() => toggleGroup(g.key)}
                    title={expanded ? "Zwiń rozmowę" : `Pokaż całą rozmowę (${g.rows.length} wiadomości)`}>
                    {g.rows.length}<svg viewBox="0 0 24 24" aria-hidden="true"><path d={expanded ? "M6 15l6-6 6 6" : "M6 9l6 6 6-6"} /></svg>
                  </button>
                )}
                {rowActs && <RowActions acts={rowActs(r)} />}
              </li>
            );
          });
        })}
      </ul>
      {imap.next !== null && <button className="more" disabled={imap.loading} onClick={imap.more}>{imap.loading ? "Wczytywanie…" : "Wczytaj więcej"}</button>}
      {cm.menu}
    </section>
  );
}

interface ReaderProps {
  /** Szukaj wszystkich wiadomości od adresu (karta kontaktu). */
  onSearchFrom?: (email: string) => void;
  /** Pozostałe wiadomości tej rozmowy w folderze (od najnowszej) i otwieranie jednej z nich. */
  thread?: ImapRow[];
  onOpenUid?: (uid: number) => void;
  /** Szybka odpowiedź spod wiadomości (tekst, czy wszystkim, czy wysłać od razu). */
  onQuickReply?: (m: ImapMsg, text: string, all: boolean, send: boolean) => void;
  /** Przycisk „Wróć do listy” w wąskim układzie okna. */
  backButton?: React.ReactNode;
  /** Telefon: powrót do listy; włącza układ z paskiem u góry i odpowiedzią na dole. */
  onBack?: () => void;
  account: string;
  folder: string;
  /** Rola folderu: inbox / sent / trash / spam / drafts / archive / other. */
  role: string;
  uid: number | null;
  onCompose: (kind: "reply" | "replyAll" | "forward", msg: ImapMsg) => void;
  /** „Do kalendarza”: temat i treść wiadomości. */
  onCalendar?: (subject: string, text: string) => void;
  /** Czy skróty klawiszowe otwartej wiadomości są włączone (wyłączone, gdy na liście są zaznaczone wiadomości). */
  keys?: boolean;
  /** Po przeniesieniu wiadomości do innego folderu (kosz, spam, archiwum, skrzynka) – do komunikatu „Cofnij”. */
  onMoved?: (info: { action: string; folder: string; uid: number; out: ImapActOut }) => void;
  /** Otwarcie wersji roboczej do dalszej edycji. */
  onEditDraft?: (msg: ImapMsg) => void;
  /** Polecenie z menu prawego przycisku do wykonania, gdy wiadomość się wczyta (odpowiedz, przekaż dalej). */
  pending?: { uid: number; cmd: "reply" | "replyAll" | "forward" } | null;
  onPendingDone?: () => void;
  /** Wywoływane po zmianie wiadomości (przeczytana, gwiazdka, usunięta…). */
  onChanged: (uid: number, patch: Partial<ImapRow> | "removed") => void;
  /** Nowa wiadomość z tego konta (np. wypisanie z listy przez e-mail). */
  onMail?: (to: string, subject: string, body: string) => void;
  /** Po „Spam i zablokuj nadawcę”: liczba przeniesionych wiadomości. */
  onSenderSpam?: (moved: number) => void;
}

export function ImapReader({ account, folder, role, uid, onChanged, onCompose, onCalendar, onMoved, onEditDraft, pending, onPendingDone, onMail, onSenderSpam, keys = true, backButton, onBack, onQuickReply, thread, onOpenUid, onSearchFrom }: ReaderProps) {
  const [msg, setMsg] = useState<ImapMsg | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const more = useContextMenu();
  const [sheet, setSheet] = useState(false);
  useEffect(() => { setNote(null); setSheet(false); toggleViewTools(false); }, [uid]);
  const [loading, setLoading] = useState(false);
  useEffect(() => {
    if (pending && msg && msg.uid === pending.uid) { onCompose(pending.cmd, msg); onPendingDone?.(); }
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pending, msg]);
  const changed = useRef(onChanged);
  changed.current = onChanged;
  const onMovedRef = useRef(onMoved);
  onMovedRef.current = onMoved;

  useEffect(() => {
    setMsg(null); setErr(null);
    if (uid === null) return;
    let live = true;
    setLoading(true);
    api.imapGet(account, folder, uid).then((m) => {
      if (!live) return;
      setMsg(m); changed.current(uid, { unread: false });
    }).catch((e) => { if (live) setErr(errText(e)); }).finally(() => { if (live) setLoading(false); });
    return () => { live = false; };
  }, [account, folder, uid]);

  const act = async (action: string) => {
    if (!msg) return;
    setErr(null);
    try {
      const out = await api.imapAct(account, folder, msg.uid, action);
      if (action === "spam" || (action === "inbox" && role === "spam")) {
        trainImap(account, folder, [{ uid: msg.uid, subject: msg.subject, from: msg.from, text: msg.text }], action === "spam");
      }
      if (["trash", "spam", "archive", "inbox"].includes(action)) {
        changed.current(msg.uid, "removed");
        onMovedRef.current?.({ action, folder, uid: msg.uid, out });
        setMsg(null);
        return;
      }
      const patch: Partial<ImapRow> = {};
      if (action === "read") patch.unread = false;
      if (action === "unread") patch.unread = true;
      if (action === "star") patch.starred = true;
      if (action === "unstar") patch.starred = false;
      setMsg({ ...msg, unread: patch.unread ?? msg.unread, starred: patch.starred ?? msg.starred });
      changed.current(msg.uid, patch);
    } catch (e) { setErr(errText(e)); }
  };

  // Skróty klawiszowe dla otwartej wiadomości IMAP (działają tylko na tym koncie i tej wiadomości).
  const keyRef = useRef<(e: KeyboardEvent) => void>(() => {});
  keyRef.current = (e: KeyboardEvent) => {
    if (!keys || !msg || isTypingTarget(e.target as HTMLElement | null) || document.querySelector(".modal-back")) return;
    const cmd = commandFor(e);
    if (!cmd) return;
    const run = (f: () => void) => { e.preventDefault(); f(); };
    switch (cmd) {
      case "trash": run(() => void act(role === "trash" ? "inbox" : "trash")); break;
      case "spam": run(() => void act(role === "spam" ? "inbox" : "spam")); break;
      case "archive": if (role === "inbox") run(() => void act("archive")); break;
      case "read": run(() => void act("read")); break;
      case "unread": run(() => void act("unread")); break;
      case "star": run(() => void act(msg.starred ? "unstar" : "star")); break;
      case "reply": run(() => onCompose("reply", msg)); break;
      case "replyAll": run(() => onCompose("replyAll", msg)); break;
      case "forward": run(() => onCompose("forward", msg)); break;
      case "prio0": case "prio1": case "prio2": case "prio3":
        run(() => { prio.set(imapPrioKey(account, folder, msg.uid), Number(cmd.slice(4))).catch(() => setErr("Nie udało się zapisać flagi.")); }); break;
    }
  };
  useEffect(() => {
    const h = (e: KeyboardEvent) => keyRef.current(e);
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
  }, []);

  // Wiadomość ocenioną jako bardzo podejrzana pokazujemy w trybie ścisłym (jak w Gmailu), dopóki
  // użytkownik nie uzna jej za bezpieczną.
  const strict = !!msg && !msg.dismissed && msg.risk?.level === "high";
  const markSafe = async (safe: boolean) => {
    if (!msg?.safeKey) return;
    try {
      await api.setThreadSafe(msg.safeKey, safe);
      setMsg({ ...msg, dismissed: safe });
    } catch (e) { setErr(errText(e)); }
  };

  return (
    <main className="reader" aria-label="Wiadomość">
      {uid !== null && !onBack && backButton}
      {uid !== null && onBack && (
        <ReaderBar onBack={onBack}>
          {msg && (
            <>
              {role === "inbox" && <button aria-label="Archiwizuj" onClick={() => void act("archive")}><ActIcon n="archive" /></button>}
              {role === "trash"
                ? <button aria-label="Przywróć z kosza" onClick={() => void act("inbox")}><ActIcon n="restore" /></button>
                : <button aria-label="Usuń" onClick={() => void act("trash")}><ActIcon n="trash" /></button>}
              <button aria-label="Oznacz jako nieprzeczytaną i wróć" onClick={() => { void act("unread").then(onBack); }}><ActIcon n="unread" /></button>
              <button aria-label="Więcej akcji" aria-haspopup="dialog" onClick={() => setSheet(true)}><ActIcon n="more" /></button>
            </>
          )}
        </ReaderBar>
      )}
      {err && <p className="error pad" role="alert">{err}</p>}
      {note && <p className="hint pad" role="status">{note}</p>}
      {loading && <div className="empty"><p>Wczytywanie wiadomości…</p></div>}
      {!loading && !msg && !err && <EmptyState icon="open" title="Wybierz wiadomość" text="Kliknij wiadomość na liście, aby ją tu przeczytać." />}
      {msg && (
        <>
          <header className="reader-head with-cmdbar">
            <h2>{msg.subject || "(bez tematu)"}</h2>
            {!onBack && <div className="tools actions cmdbar" role="toolbar" aria-label="Akcje na wiadomości">
              <div className="tgroup" role="group" aria-label="Odpowiedź">
                {role === "drafts" && onEditDraft && <button title="Edytuj wersję roboczą" aria-label="Edytuj wersję roboczą" className="primary" onClick={() => onEditDraft(msg)}><ActIcon n="edit"/></button>}
                <button title="Odpowiedz nadawcy (r)" aria-label="Odpowiedz nadawcy (r)" className={role === "drafts" ? "" : "primary"} onClick={() => onCompose("reply", msg)}><ActIcon n="reply"/></button>
                <button title="Odpowiedz wszystkim (a)" aria-label="Odpowiedz wszystkim (a)" onClick={() => onCompose("replyAll", msg)}><ActIcon n="replyAll"/></button>
                <button title="Przekaż dalej (f)" aria-label="Przekaż dalej (f)" onClick={() => onCompose("forward", msg)}><ActIcon n="forward"/></button>
              </div>
              <div className="tgroup" role="group" aria-label="Przenieś">
                {role === "inbox" && <button title="Archiwizuj (e)" aria-label="Archiwizuj (e)" onClick={() => void act("archive")}><ActIcon n="archive"/></button>}
                {!["inbox", "trash", "spam"].includes(role) && <button title="Przenieś do skrzynki odbiorczej" aria-label="Przenieś do skrzynki odbiorczej" onClick={() => void act("inbox")}><ActIcon n="inbox"/></button>}
                {role === "trash" ? <button title="Przywróć z kosza" aria-label="Przywróć z kosza" onClick={() => void act("inbox")}><ActIcon n="restore"/></button> : <button title="Usuń – przenieś do kosza (Delete)" aria-label="Usuń – przenieś do kosza (Delete)" onClick={() => void act("trash")}><ActIcon n="trash"/></button>}
                {role === "spam" ? <button title="To nie jest spam – przenieś do skrzynki" aria-label="To nie jest spam – przenieś do skrzynki" onClick={() => void act("inbox")}><ActIcon n="notspam"/></button> : <button title="Oznacz jako spam (!)" aria-label="Oznacz jako spam (!)" onClick={() => void act("spam")}><ActIcon n="spam"/></button>}
                {!["spam", "sent", "drafts"].includes(role) && (
                  <SenderSpamButton kind="imap" account={account} email={emailOf(msg.from)} onError={(m) => setErr(m)}
                    onDone={(n) => onSenderSpam?.(n)} />
                )}
              </div>
              <div className="tgroup" role="group" aria-label="Oznacz">
                <button title={msg.unread ? "Oznacz jako przeczytaną (Shift+I)" : "Oznacz jako nieprzeczytaną (Shift+U)"} aria-label={msg.unread ? "Oznacz jako przeczytaną (Shift+I)" : "Oznacz jako nieprzeczytaną (Shift+U)"} onClick={() => void act(msg.unread ? "read" : "unread")}><ActIcon n={msg.unread ? "read" : "unread"} /></button>
                <button title={msg.starred ? "Usuń gwiazdkę (s)" : "Dodaj gwiazdkę (s)"} aria-label={msg.starred ? "Usuń gwiazdkę (s)" : "Dodaj gwiazdkę (s)"} aria-pressed={msg.starred} onClick={() => void act(msg.starred ? "unstar" : "star")}><ActIcon n="star" filled={msg.starred} /></button>
                <PrioMenu itemKey={imapPrioKey(account, folder, msg.uid)} onError={(m) => setErr(m)} />
                {role !== "sent" && role !== "drafts" && <MuteButton kind="i" account={account} item={msg.subject} onToast={(t) => setNote(t)} />}
              </div>
              <div className="tgroup" role="group" aria-label="Więcej">
                <button title="Więcej: drukuj, kalendarz" aria-label="Więcej akcji" aria-haspopup="menu"
                  onClick={(e) => {
                    const r = clientRect(e.currentTarget);
                    const items: MenuEntry[] = IS_ANDROID ? [] : [{ label: "Drukuj lub zapisz jako PDF", icon: "print", onClick: () => void printReader() }];
                    if (onCalendar) items.push({ label: "Dodaj do kalendarza", icon: "calendar", onClick: () => onCalendar(msg.subject, msg.text || "") });
                    more.show(Math.max(8, r.right - 240), r.bottom + 4, items);
                  }}><ActIcon n="more"/></button>
              </div>
            </div>}
            {more.menu}
          </header>
          <RiskBanner messages={[toView(msg)]} dismissed={!!msg.dismissed} onSafe={(safe) => void markSafe(safe)} />
          {thread && thread.length > 1 && onOpenUid && (
            <nav className="thr-strip" aria-label="Wiadomości tej rozmowy">
              <span className="thr-label">Rozmowa ({thread.length}):</span>
              {[...thread].reverse().map((t) => (
                <button key={t.uid} className={"thr-item" + (t.uid === msg.uid ? " current" : "") + (t.unread ? " unread" : "")}
                  aria-current={t.uid === msg.uid} disabled={t.uid === msg.uid} onClick={() => onOpenUid(t.uid)}
                  title={`${t.from} – ${fmtFull(t.dateMs)}`}>
                  <span className="thr-from">{senderName(t.from)}</span>
                  <span className="thr-date">{fmtDate(t.dateMs)}</span>
                </button>
              ))}
            </nav>
          )}
          <div className="thread">
            <article className={"bubble received wide" + (!msg.dismissed && msg.risk && msg.risk.level !== "none" ? " risk-" + msg.risk.level : "")}>
              <div className="bubble-head">
                <ContactCard name={senderName(msg.from)} email={emailOf(msg.from)}
                  onWrite={onMail ? (a) => onMail(a, "", "") : undefined} onSearch={onSearchFrom} />
                <span className="mh-who">
                  <span className="mh-line"><strong>{senderName(msg.from)}</strong>{emailOf(msg.from) && <span className="mh-addr">&lt;{emailOf(msg.from)}&gt;</span>}</span>
                  {(msg.to || msg.cc) && <span className="mh-to">{msg.to && <>Do: {msg.to}</>}{msg.cc && <>{msg.to ? " · " : ""}DW: {msg.cc}</>}</span>}
                </span>
                <time>{fmtFull(msg.dateMs)}</time>
              </div>
              <p className="hint msg-to">Do: {msg.to}{msg.cc ? ` · Kopia: ${msg.cc}` : ""}</p>
              {role !== "sent" && role !== "drafts" && (
                <MessageMeta m={toView(msg)} verifier="wp" loadSource={() => api.imapSource(account, folder, msg.uid)}
                  onMail={(to, sub, b) => onMail?.(to, sub, b)} />
              )}
              <PgpMessage key={"pgp" + msg.uid} m={toView(msg)} atts={msg.attachments} strict={strict}
                open={(pass) => api.pgpOpenImap(account, folder, msg.uid, pass)}
                importKey={(a) => api.pgpImportImapAtt(account, folder, msg.uid, Number(a.id))}>
                <MessageBody key={msg.uid} m={toView(msg)} strict={strict} />
                <Attachments
                  m={{ ...toView(msg), attachments: msg.attachments }}
                  strict={strict}
                  dl={(a) => api.imapDownload(account, folder, msg.uid, Number(a.id), a.name)}
                  pv={(a) => api.imapPreview(account, folder, msg.uid, Number(a.id))}
                  ics={(a) => api.imapIcs(account, folder, msg.uid, Number(a.id))}
                  pdf={(a) => api.imapPreviewPdf(account, folder, msg.uid, Number(a.id))}
                />
              </PgpMessage>
            </article>
            {onQuickReply && !onBack && role !== "drafts" && role !== "sent" && (
              <QuickReply key={msg.uid} to={senderName(msg.from)} canAll={Boolean(msg.cc.trim()) || msg.to.includes(",")}
                onSend={(text, all, send) => onQuickReply(msg, text, all, send)} />
            )}
          </div>
          {onBack && role === "drafts" && onEditDraft && (
            <div className="rd-bottom"><button className="primary" onClick={() => onEditDraft(msg)}><ActIcon n="edit" /><span>Edytuj wersję roboczą</span></button></div>
          )}
          {onBack && role !== "drafts" && (
            <ReplyBar onReply={() => onCompose("reply", msg)} onForward={() => onCompose("forward", msg)}
              onAll={msg.cc.trim() || msg.to.includes(",") ? () => onCompose("replyAll", msg) : undefined} />
          )}
          {onBack && sheet && (
            <Sheet title="Więcej akcji" onClose={() => setSheet(false)}>
              <SheetGroup title="Oznacz">
                <button onClick={() => void act(msg.starred ? "unstar" : "star")}><ActIcon n="star" filled={msg.starred} /></button>
                <PrioMenu itemKey={imapPrioKey(account, folder, msg.uid)} onError={(m) => setErr(m)} />
                {role !== "sent" && role !== "drafts" && <MuteButton kind="i" account={account} item={msg.subject} onToast={(t) => setNote(t)} />}
              </SheetGroup>
              <SheetGroup title="Przenieś">
                {!["inbox", "trash", "spam"].includes(role) && <SheetAct icon="inbox" label="Do odebranych" onClick={() => void act("inbox")} />}
                {role === "spam" ? <SheetAct icon="notspam" label="To nie spam" onClick={() => void act("inbox")} /> : <SheetAct icon="spam" label="Spam" onClick={() => void act("spam")} />}
                {!["spam", "sent", "drafts"].includes(role) && (
                  <span data-keep="" className="sheet-keep"><SenderSpamButton kind="imap" account={account} email={emailOf(msg.from)} onError={(m) => setErr(m)} onDone={(n) => onSenderSpam?.(n)} /></span>
                )}
              </SheetGroup>
              <SheetGroup title="Inne">
                {onCalendar && <SheetAct icon="calendar" label="Do kalendarza" onClick={() => onCalendar(msg.subject, msg.text || "")} />}
                <SheetAct icon="gear" label="Widok i tekst" onClick={() => toggleViewTools()} />
              </SheetGroup>
            </Sheet>
          )}
        </>
      )}
    </main>
  );
}
