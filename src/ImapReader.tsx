import { memo, useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, errText } from "./api";
import { Attachments } from "./Attachments";
import { MessageBody } from "./MessageBody";
import { MessageMeta } from "./MessageMeta";
import { PgpMessage } from "./PgpMessage";
import { RiskBanner } from "./RiskBanner";
import { MuteButton } from "./MuteButton";
import { SenderSpamButton } from "./SenderSpamButton";
import type { ImapMsg, ImapRow } from "./types";
import { commandFor, isTypingTarget } from "./shortcuts";
import { fmtFull } from "./util";
import { ActIcon } from "./ActIcon";
import { imapPrioKey } from "./prioSort";
import { prio } from "./prio";
import { ReaderBar, ReplyBar, Sheet, SheetAct, SheetGroup } from "./Sheet";
import { toggleViewTools } from "./readerPrefs";
import { PrioMenu } from "./PrioUi";
import { EmptyState } from "./Empty";
import { printReader } from "./printing";
import { QuickReply } from "./QuickReply";
import { ContactCard } from "./ContactCard";
import { senderName } from "./people";
import { IS_ANDROID } from "./platform";
import { emailOf, toView } from "./mailView";
import { TalkBubble, useTalk } from "./Talk";

interface ReaderProps {
  /** Zmienia się po zmianie sposobu pokazywania tekstu (tryb biurowy). */
  disp: number;
  /** Informacja nad wiadomością (np. o niedokończonym szkicu). */
  notice?: React.ReactNode;
  /** Opcje nadawcy (blokada, zaufanie). */
  onSender?: (email: string) => void;
  /** Szukaj wszystkich wiadomości od adresu (karta kontaktu). */
  onSearchFrom?: (email: string) => void;
  /** Pozostałe wiadomości tej rozmowy w folderze (od najnowszej) i otwieranie jednej z nich. */
  thread?: ImapRow[];
  onOpenUid?: (uid: number) => void;
  /** Licznik wysłanych wiadomości: po wysłaniu odpowiedzi jej dymek pojawia się w rozmowie. */
  sent: number;
  /** Szybka odpowiedź spod wiadomości (tekst, czy wszystkim, czy wysłać od razu). */
  onQuickReply?: (m: ImapMsg, text: string, all: boolean, send: boolean) => void;
  /** Przycisk „Wróć do listy” w wąskim układzie okna. */
  /** Powrót do listy, gdy lista i wiadomość nie mieszczą się obok siebie. */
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
  /** Przeniesienie wiadomości (kosz, spam, archiwum, skrzynka) – lista robi to od razu i pokazuje „Cofnij”. */
  onMove: (action: string, msg: ImapMsg, account: string, folder: string) => void;
  /** Otwarcie wersji roboczej do dalszej edycji. */
  onEditDraft?: (msg: ImapMsg) => void;
  /** Polecenie z menu prawego przycisku do wykonania, gdy wiadomość się wczyta (odpowiedz, przekaż dalej). */
  pending?: { uid: number; cmd: "reply" | "replyAll" | "forward" } | null;
  onPendingDone?: () => void;
  /** Wywoływane po zmianie wiadomości (przeczytana, gwiazdka, usunięta…). */
  onChanged: (uid: number, patch: Partial<ImapRow> | "removed", account: string, folder: string) => void;
  /** Data wiadomości z listy – po niej poznajemy, czy zapamiętana kopia to ta sama wiadomość. */
  dateMs: number | null;
  /** Nowa wiadomość z tego konta (np. wypisanie z listy przez e-mail). */
  onMail?: (to: string, subject: string, body: string) => void;
  /** Po „Spam i zablokuj nadawcę”: liczba przeniesionych wiadomości. */
  onSenderSpam?: (moved: number) => void;
}

export const ImapReader = memo(function ImapReader({ notice, onSender, account, folder, role, uid, dateMs, onChanged, onCompose, onCalendar, onMove, onEditDraft, pending, onPendingDone, onMail, onSenderSpam, keys = true, onBack, onQuickReply, thread, onOpenUid, onSearchFrom, sent }: ReaderProps) {
  const [msg, setMsg] = useState<ImapMsg | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [sheet, setSheet] = useState(false);
  useEffect(() => { setNote(null); setSheet(false); toggleViewTools(false); }, [uid]);
  const [loading, setLoading] = useState(false);
  useEffect(() => {
    if (pending && msg && msg.uid === pending.uid) { onCompose(pending.cmd, msg); onPendingDone?.(); }
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pending, msg]);
  const changed = useRef(onChanged);
  changed.current = onChanged;
  const dateRef = useRef(dateMs);
  dateRef.current = dateMs;
  /** Potwierdzanie otwartej wiadomości na serwerze (wtedy też staje się przeczytana). */
  const checking = useRef<Promise<unknown>>(Promise.resolve());

  useEffect(() => {
    setMsg(null); setErr(null);
    if (uid === null) return;
    let live = true;
    setLoading(true);
    const show = (m: ImapMsg) => { setMsg(m); setLoading(false); changed.current(uid, { unread: false }, account, folder); };
    const run = async () => {
      // Otwierana już wcześniej (albo pobrana z wyprzedzeniem): widać ją od razu, a serwer potwierdza ją w tle.
      const c = dateRef.current === null ? null : await api.imapGetCached(account, folder, uid, dateRef.current).catch(() => null);
      if (!live) return;
      if (c) {
        show({ ...c, unread: false });
        try {
          const now = await api.imapCheck(account, folder, uid, c.messageId);
          if (!live) return;
          if (now.same) {
            setMsg((m) => (m && m.starred !== now.starred ? { ...m, starred: now.starred } : m));
            return;
          }
          setMsg(null); setLoading(true);
        } catch {
          // Bez połączenia kopia zostaje na ekranie, z informacją skąd pochodzi.
          if (live) setMsg((m) => m && { ...m, offline: true });
          return;
        }
      }
      const m = await api.imapGet(account, folder, uid);
      if (live) show(m);
    };
    checking.current = run().catch((e) => { if (live) setErr(errText(e)); }).finally(() => { if (live) setLoading(false); });
    return () => { live = false; };
  }, [account, folder, uid]);

  const act = async (action: string) => {
    if (!msg) return;
    setErr(null);
    if (["trash", "spam", "archive", "inbox"].includes(action)) { onMove(action, msg, account, folder); return; }
    const now: Partial<ImapRow> = action === "read" || action === "unread" ? { unread: action === "unread" } : { starred: action === "star" };
    const before: Partial<ImapRow> = now.unread !== undefined ? { unread: msg.unread } : { starred: msg.starred };
    const put = (p: Partial<ImapRow>) => {
      setMsg((m) => (m && m.uid === msg.uid ? { ...m, ...(p as Partial<ImapMsg>) } : m));
      changed.current(msg.uid, p, account, folder);
    };
    put(now);
    try {
      // Najpierw musi skończyć się otwieranie, bo ono oznacza wiadomość jako przeczytaną.
      await checking.current;
      await api.imapActMany(account, folder, [msg.uid], action);
    } catch (e) { put(before); setErr(errText(e)); }
  };

  // Skróty klawiszowe dla otwartej wiadomości (działają tylko na tym koncie i tej wiadomości).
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

  // Rozmowa w dymkach. Nieprzeczytane, których treść widać w dymkach, stają się przeczytane.
  const talk = useTalk(account, folder, role, msg && msg.uid === uid ? msg : null, thread, sent, (uids) => {
    api.imapActMany(account, folder, uids, "read").then(() => uids.forEach((u) => changed.current(u, { unread: false }, account, folder))).catch(() => undefined);
  });
  const chat = talk.length > 0;
  const older = msg ? talk.filter((b) => b.dateMs <= msg.dateMs) : [];
  const newer = msg ? talk.filter((b) => b.dateMs > msg.dateMs) : [];
  const bubbleOf = (b: (typeof talk)[number]) => <TalkBubble key={b.key} b={b} onOpen={b.folder === folder ? onOpenUid : undefined} />;
  // Otwarta wiadomość zostaje w polu widzenia, gdy nad nią pojawiają się starsze dymki (dopóki ktoś sam nie przewinie).
  const here = useRef<HTMLElement>(null);
  const moved = useRef(false);
  useEffect(() => { moved.current = false; }, [uid]);
  const above = older.map((b) => b.key + (b.msg === undefined ? "" : "+")).join();
  useLayoutEffect(() => {
    const el = here.current, box = el?.closest<HTMLElement>(".reader");
    if (!el || !box || !above || moved.current) return;
    const scroller = [box, ...box.querySelectorAll<HTMLElement>(".thread")].find((x) => x.scrollHeight > x.clientHeight + 1 && /auto|scroll/.test(getComputedStyle(x).overflowY));
    if (scroller) el.scrollIntoView({ block: el.offsetHeight > scroller.clientHeight * 0.6 ? "start" : "center" });
  }, [above, talk, msg?.uid]);

  // Wiadomość ocenioną jako bardzo podejrzana pokazujemy w trybie ścisłym, dopóki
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
    <main className="reader" aria-label="Wiadomość" onWheel={() => { moved.current = true; }} onTouchMove={() => { moved.current = true; }}>
      {uid !== null && (
        <ReaderBar onBack={onBack}>
          {msg && (
            <>
              {role === "inbox" && <button title="Archiwizuj (e)" aria-label="Archiwizuj" onClick={() => void act("archive")}><ActIcon n="archive" /></button>}
              {role === "trash"
                ? <button title="Przywróć z kosza" aria-label="Przywróć z kosza" onClick={() => void act("inbox")}><ActIcon n="restore" /></button>
                : <button title="Usuń – przenieś do kosza (Delete)" aria-label="Usuń" onClick={() => void act("trash")}><ActIcon n="trash" /></button>}
              <button title="Oznacz jako nieprzeczytaną (Shift+U)" aria-label="Oznacz jako nieprzeczytaną i wróć" onClick={() => { void act("unread"); onBack?.(); }}><ActIcon n="unread" /></button>
              {!onBack && <button title={msg.starred ? "Usuń gwiazdkę (s)" : "Dodaj gwiazdkę (s)"} aria-label={msg.starred ? "Usuń gwiazdkę" : "Dodaj gwiazdkę"} aria-pressed={msg.starred} onClick={() => void act(msg.starred ? "unstar" : "star")}><ActIcon n="star" filled={msg.starred} /></button>}
              <button className="rd-more" title="Więcej akcji" aria-label="Więcej akcji" aria-haspopup="dialog" onClick={() => setSheet(true)}><ActIcon n="more" /></button>
            </>
          )}
        </ReaderBar>
      )}
      {notice}
      {msg?.offline && (
        <div className="banner" role="status"><span>Ta wiadomość pochodzi z pamięci tego urządzenia – nie masz połączenia. Załączniki, akcje i wysyłanie wymagają sieci.</span></div>
      )}
      {err && <p className="error pad" role="alert">{err}</p>}
      {note && <p className="hint pad" role="status">{note}</p>}
      {loading && <div className="empty"><p>Wczytywanie wiadomości…</p></div>}
      {!loading && !msg && !err && <EmptyState icon="open" title="Wybierz wiadomość" text="Kliknij wiadomość na liście, aby ją tu przeczytać." />}
      {msg && (
        <>
          <header className="reader-head with-cmdbar">
            <h2>{msg.subject || "(bez tematu)"}</h2>
          </header>
          <RiskBanner messages={[toView(msg)]} dismissed={!!msg.dismissed} onSafe={(safe) => void markSafe(safe)} />
          <div className={"thread" + (chat ? " talk" : "")} aria-label={chat ? `Rozmowa, wiadomości: ${talk.length + 1}` : undefined}>
            {older.map(bubbleOf)}
            <article ref={here} className={"bubble received wide" + (chat && role === "sent" ? " mine" : "") + (!msg.dismissed && msg.risk && msg.risk.level !== "none" ? " risk-" + msg.risk.level : "")}>
              <div className="bubble-head">
                <ContactCard name={senderName(msg.from)} email={emailOf(msg.from)}
                  onWrite={onMail ? (a) => onMail(a, "", "") : undefined} onSearch={onSearchFrom} />
                <span className="mh-who">
                  <span className="mh-line"><strong>{senderName(msg.from)}</strong>{emailOf(msg.from) && <span className="mh-addr">&lt;{emailOf(msg.from)}&gt;</span>}</span>
                  {(msg.to || msg.cc) && <span className="mh-to">{msg.to && <>Do: {msg.to}</>}{msg.cc && <>{msg.to ? " · " : ""}DW: {msg.cc}</>}</span>}
                </span>
                <time>{fmtFull(msg.dateMs)}</time>
              </div>
              {role !== "sent" && role !== "drafts" && (
                <MessageMeta m={toView(msg)} verifier={msg.verifier} loadSource={() => api.imapSource(account, folder, msg.uid)}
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
            {newer.map(bubbleOf)}
            {onQuickReply && !onBack && role !== "drafts" && role !== "sent" && (
              <QuickReply key={msg.uid} to={senderName(msg.from)} canAll={Boolean(msg.cc.trim()) || msg.to.includes(",")}
                onSend={(text, all, send) => onQuickReply(msg, text, all, send)} />
            )}
          </div>
          {role === "drafts" && onEditDraft && (
            <div className="rd-bottom"><button className="primary" onClick={() => onEditDraft(msg)}><ActIcon n="edit" /><span>Edytuj wersję roboczą</span></button></div>
          )}
          {role !== "drafts" && (
            <ReplyBar onReply={() => onCompose("reply", msg)} onForward={() => onCompose("forward", msg)}
              onAll={msg.cc.trim() || msg.to.includes(",") ? () => onCompose("replyAll", msg) : undefined} />
          )}
          {sheet && (
            <Sheet title="Więcej akcji" onClose={() => setSheet(false)}>
              <SheetGroup title="Oznacz">
                <button aria-pressed={msg.starred} onClick={() => void act(msg.starred ? "unstar" : "star")}><ActIcon n="star" filled={msg.starred} /></button>
                <PrioMenu itemKey={imapPrioKey(account, folder, msg.uid)} onError={(m) => setErr(m)} />
                {role !== "sent" && role !== "drafts" && <MuteButton account={account} item={msg.subject} onToast={(t) => setNote(t)} />}
              </SheetGroup>
              <SheetGroup title="Przenieś">
                {!["inbox", "trash", "spam"].includes(role) && <SheetAct icon="inbox" label="Do odebranych" onClick={() => void act("inbox")} />}
                {role === "spam" ? <SheetAct icon="notspam" label="To nie spam" onClick={() => void act("inbox")} /> : <SheetAct icon="spam" label="Spam" onClick={() => void act("spam")} />}
                {!["spam", "sent", "drafts"].includes(role) && (
                  <span data-keep="" className="sheet-keep"><SenderSpamButton account={account} email={emailOf(msg.from)} onError={(m) => setErr(m)} onDone={(n) => onSenderSpam?.(n)} /></span>
                )}
              </SheetGroup>
              <SheetGroup title="Inne">
                {onCalendar && <SheetAct icon="calendar" label="Do kalendarza" onClick={() => onCalendar(msg.subject, msg.text || "")} />}
                {onSender && !["sent", "drafts"].includes(role) && <SheetAct icon="user" label="Nadawca" onClick={() => onSender(emailOf(msg.from))} />}
                {!IS_ANDROID && <SheetAct icon="print" label="Drukuj / PDF" onClick={() => void printReader()} />}
                <SheetAct icon="gear" label="Widok i tekst" onClick={() => toggleViewTools()} />
              </SheetGroup>
            </Sheet>
          )}
        </>
      )}
    </main>
  );
});
