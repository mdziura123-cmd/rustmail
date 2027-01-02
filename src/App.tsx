import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { prio } from "./prio";
import { imapPrioKey, PRIOS } from "./prioSort";
import { useStable } from "./useStable";
import { TitleSearch } from "./TitleSearch";
import { useContextMenu, type MenuEntry } from "./ContextMenu";
import { textMenuFor } from "./textMenu";
import { buildQuery, EMPTY_FILTERS, filtersError, type Filters } from "./searchQuery";
import { api, errText } from "./api";
import { closeTopDialogOnEsc, ModalHead } from "./ModalHead";
import { EmptyState } from "./Empty";
import { AccountSwitcher } from "./AccountSwitcher";
import { dueOccurrence } from "./recur";
import { findDate } from "./dateFind";
import { describe as describeWx, fmtTemp, useWeather } from "./weather";
import { WxIcon } from "./WxIcon";
import { ActIcon } from "./ActIcon";
import { loadSound, playSound, saveSound, type SoundId } from "./sound";
import { applyCustomKeys, commandFor, customKeys, isTypingTarget, shortcutHelp } from "./shortcuts";
import { UpdateDialog } from "./UpdateDialog";
import { trainImap } from "./imapTrain";
import { LockScreen } from "./LockScreen";
import { appLock, bindAppLock, getIdleMinutes, idleExpired, setIdleMinutes, useAppLock } from "./appLock";
import { folderDisplay, forgetLists, ImapListPane, ImapSidebarNav, useImapView } from "./ImapPanes";
import { toView } from "./mailView";
import { ALL, byPlace, real, virt } from "./unified";
import { prefetchOn } from "./readAhead";
import { buildForward, buildNew, buildReply, escapeHtml, type ComposeInit } from "./replyLogic";
import { StatusBar } from "./StatusBar";
import { updateGate, useUpdater } from "./useUpdater";
import { fmtFull } from "./util";
import { logEvent } from "./eventLog";
import { listen } from "@tauri-apps/api/event";
import { IS_ANDROID } from "./platform";
import { repeat } from "./repeat";
import { onAndroidBack } from "./androidBack";
import { syncReminders } from "./androidReminders";
import type { BgMode } from "./types";
import { parseMailto } from "./mailto";
import type { CalPrefill } from "./Calendar";
import { parseCalPrefill } from "./calPrefill";
import { later, loadLater } from "./later";
import type { AppInfo, GmailNotice, ImapAccount, ImapActOut, ImapMsg, ImapRow, OutboxItem, SchedItem, SnoozeItem } from "./types";
import { isThemeId, resolveTheme, type ThemeId } from "./themes";
import Titlebar from "./Titlebar";
import "./themes.css";
import "./styles.css";
import "./compose.css";
import { printReader } from "./printing";
import { getBusiness, cssZoom } from "./display";
import type { Cmd } from "./CommandPalette";
import { addSaved, getSaved, removeSaved } from "./savedSearches";
import { quickHtml } from "./QuickReply";
import { getThreadView, groupRows, threadOf } from "./threads";
import { dropTarget, swipeRow, type DragMail, type RowAct } from "./rowExtras";

// Okna otwierane na żądanie: ich kod nie jest czytany przy starcie, tylko chwilę później, gdy nic się nie dzieje.
const SettingsDialog = later(() => import("./SettingsDialog").then((m) => m.SettingsDialog));
const CacheDialog = later(() => import("./CacheDialog").then((m) => m.CacheDialog));
const SignatureDialog = later(() => import("./SignatureDialog").then((m) => m.SignatureDialog));
const SenderLists = later(() => import("./SenderLists").then((m) => m.SenderLists));
const SpamDialog = later(() => import("./SpamDialog").then((m) => m.SpamDialog));
const ImportDialog = later(() => import("./ImportDialog").then((m) => m.ImportDialog));
const OutboxDialog = later(() => import("./OutboxDialog").then((m) => m.OutboxDialog));
const WeatherDialog = later(() => import("./WeatherDialog").then((m) => m.WeatherDialog));
const CommandPalette = later(() => import("./CommandPalette").then((m) => m.CommandPalette));
const ImapLogin = later(() => import("./ImapLogin").then((m) => m.ImapLogin));
const GmailGone = later(() => import("./GmailGone").then((m) => m.GmailGone));
const loadReader = () => import("./ImapReader").then((m) => m.ImapReader);
const ImapReader = later(loadReader);
const Compose = later(() => import("./Compose").then((m) => m.Compose));
const CalendarDialog = later(() => import("./Calendar").then((m) => m.CalendarDialog));

type Theme = ThemeId;
const LS = { theme: "rm.theme", left: "rm.left", mid: "rm.mid", auto: "rm.autocheck", notify: "rm.notify", content: "rm.notifycontent", view: "rm.view", keys: "rm.keys", active: "rm.activeonly", bg: "rm.background", bgMode: "rm.bgmode" };
try { applyCustomKeys(JSON.parse(localStorage.getItem("rm.keys") ?? "null")); } catch { /* zapisane skróty są nieczytelne – zostają domyślne */ }
function load(key: string, fallback: string): string {
  try { return localStorage.getItem(key) ?? fallback; } catch { return fallback; }
}
function save(key: string, value: string) {
  try { localStorage.setItem(key, value); } catch { /* pamięć niedostępna – ignorujemy */ }
}
interface ComposeState { key: number; init: ComposeInit; from: string }
interface Toast { key: number; text: string; undo?: () => void }
const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

function useResizer(key: string, initial: number, lo: number, hi: number) {
  const [width, setWidth] = useState(() => clamp(Number(load(key, String(initial))) || initial, lo, hi));
  const onPointerDown = useCallback((e: React.PointerEvent) => {
    const startX = e.clientX;
    const startW = width;
    let last = startW;
    const move = (ev: PointerEvent) => {
      last = clamp(startW + (ev.clientX - startX), lo, hi);
      setWidth(last);
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      save(key, String(last));
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  }, [width, key, lo, hi]);
  return { width, onPointerDown };
}

/** Szerokość okna – do przełączania układu (szeroki / średni / wąski). */
function useWinWidth() {
  const [w, setW] = useState(() => window.innerWidth / cssZoom());
  useEffect(() => {
    const h = () => setW(window.innerWidth / cssZoom());
    window.addEventListener("resize", h);
    return () => window.removeEventListener("resize", h);
  }, []);
  return w;
}

/** Opóźnienie zadań pobocznych tuż po uruchomieniu; później nie ma go wcale. */
function startDelay(ms: number): number { return Math.max(0, Math.round(ms - performance.now())); }

export default function App() {
  const [theme, setTheme] = useState<Theme>(() => { const v = load(LS.theme, "auto"); return isThemeId(v) ? v : "auto"; });
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [autoUpdate, setAutoUpdate] = useState(() => load(LS.auto, "0") === "1");
  const [compose, setCompose] = useState<ComposeState | null>(null);
  const [signature, setSignature] = useState("");
  const [signatures, setSignatures] = useState<Record<string, string>>({});
  // Podpis konta: własny, a gdy go nie ma – domyślny. Klucz: „imap:adres”.
  const sigFor = (id: string) => signatures[id] ?? signature;
  const [sigOpen, setSigOpen] = useState(false);
  const [senderDlg, setSenderDlg] = useState<{ email: string | null } | null>(null);
  const [toast, setToast] = useState<Toast | null>(null);
  const [restore, setRestore] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [filters, setFilters] = useState<Filters>(EMPTY_FILTERS);
  const [filtErr, setFiltErr] = useState<string | null>(null);
  const [optsOpen, setOptsOpen] = useState(false);
  const [cacheOpen, setCacheOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [outbox, setOutbox] = useState<OutboxItem[]>([]);
  const [outboxOpen, setOutboxOpen] = useState(false);
  const [wxOpen, setWxOpen] = useState(false);
  const wx = useWeather();
  /** Android ma jedno okno: kalendarz otwiera się na całym ekranie w aplikacji, a nie w osobnym oknie. */
  const [phoneCal, setPhoneCal] = useState<{ prefill: CalPrefill | null; gen: number } | null>(null);
  const [calHidden, setCalHidden] = useState(false);
  const openCal = (prefill?: string) => {
    if (IS_ANDROID) {
      setCalHidden(false);
      setPhoneCal((c) => ({ prefill: parseCalPrefill(prefill ?? null), gen: (c?.gen ?? 0) + 1 }));
      return;
    }
    void api.openCalendarWindow(prefill).catch((e) => showToast(errText(e)));
  };
  const calFromMail = (subject: string, text: string) => {
    const f = findDate(subject + "\n" + text);
    const prefill = JSON.stringify({ title: subject.slice(0, 120), notes: f.found ? "" : "Nie znaleziono terminu w wiadomości – ustaw datę.", date: f.date, time: f.time });
    openCal(prefill);
  };
  const [scheduled, setScheduled] = useState<SchedItem[]>([]);
  const [snoozed, setSnoozed] = useState<SnoozeItem[]>([]);
  const [helpOpen, setHelpOpen] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [spamOpen, setSpamOpen] = useState(false);
  const [importOpen, setImportOpen] = useState(false);
  /** Okno konta: nowe (`account` puste) albo zmiana serwerów i hasła istniejącego. */
  const [login, setLogin] = useState<{ account?: string; email?: string } | null>(null);
  const [gone, setGone] = useState<GmailNotice | null>(null);
  useEffect(() => { api.gmailNotice().then(setGone).catch(() => undefined); }, []);
  const [imapAccs, setImapAccs] = useState<ImapAccount[]>([]);
  // Książka adresów uzupełnia się sama z odebranych i wysłanych (raz na tydzień, po chwili od startu).
  const harvestReady = imapAccs.length > 0;
  useEffect(() => {
    if (!harvestReady) return;
    let last = 0;
    try { last = Number(localStorage.getItem("rm.harvest") ?? "0"); } catch { /* brak pamięci */ }
    if (Date.now() - last < 7 * 86_400_000) return;
    const t = window.setTimeout(() => {
      api.contactsHarvest().then(() => { try { localStorage.setItem("rm.harvest", String(Date.now())); } catch { /* */ } }).catch(() => {});
    }, 8000);
    return () => window.clearTimeout(t);
  }, [harvestReady]);
  const hasImap = imapAccs.length > 0;
  const [imapTick, setImapTick] = useState(0);
  const [imapLoaded, setImapLoaded] = useState(false);
  const [view, setView] = useState<string>(() => { const v = load(LS.view, ""); return v.startsWith("imap:") ? v : ""; });
  const [imapUid, setImapUid] = useState<number | null>(null);
  const [imapSel, setImapSel] = useState<Set<number>>(new Set());
  const imapAnchor = useRef<number | null>(null);
  const imapAccount = view ? view.slice(5) : null;
  const isAll = imapAccount === ALL;
  const accEmails = useMemo(() => imapAccs.map((a) => a.email), [imapAccs]);
  const imapRef = useRef(imapAccs);
  imapRef.current = imapAccs;
  const imap = useImapView(imapAccount, accEmails);
  /** Otwarta wiadomość: prawdziwe konto, folder i numer (na wspólnej liście numery są rozszerzone). */
  const open = useMemo(() => (imapUid === null || !imapAccount ? null : real(imapAccount, imap.folder, imapUid)), [imapAccount, imap.folder, imapUid]);
  /** Konto, z którego domyślnie pisze się nową wiadomość (na wspólnej liście: ostatnio otwarte albo pierwsze). */
  const lastAcc = useRef(load("rm.lastacc", ""));
  useEffect(() => { if (imapAccount && !isAll) { lastAcc.current = imapAccount; save("rm.lastacc", imapAccount); } }, [imapAccount, isAll]);
  const homeAcc = !isAll ? imapAccount : open?.account ?? (accEmails.includes(lastAcc.current) ? lastAcc.current : accEmails[0] ?? null);
  const homeView = homeAcc ? "imap:" + homeAcc : "";
  useEffect(() => { const t = window.setTimeout(() => void loadReader(), startDelay(900)); return () => window.clearTimeout(t); }, []);
  const changeView = (v: string) => {
    setView(v); save(LS.view, v); setImapUid(null); setImapSel(new Set());
  };
  useEffect(() => {
    api.imapAccounts().then(setImapAccs).catch(() => setImapAccs([])).finally(() => setImapLoaded(true));
  }, []);
  useEffect(() => {
    if (!imapLoaded) return;
    if (imapAccount === ALL ? imapAccs.length < 2 : !imapAccs.some((a) => a.email === imapAccount)) changeView(imapAccs.length ? "imap:" + imapAccs[0].email : "");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [imapLoaded, imapAccs]);
  useEffect(() => { setImapUid(null); setImapSel(new Set()); }, [imap.folder]);
  const [notifyOn, setNotifyOn] = useState(() => load(LS.notify, IS_ANDROID ? "1" : "0") === "1");
  // Domyślnie poczta jest sprawdzana w tle tylko dla konta, na którym pracujesz.
  const [activeOnly, setActiveOnly] = useState(() => load(LS.active, "1") === "1");
  const [notifyContent, setNotifyContent] = useState(() => load(LS.content, "1") === "1");
  // Blokada kodem: przy uruchomieniu (jeśli kod ustawiono) i po bezczynności.
  const { locked, enabled: lockOn, known: lockKnown } = useAppLock();
  // Telefon: praca w tle (osobny proces). Przy włączonym kodzie PIN powiadomienia z tła nie pokazują nadawcy i tematu.
  const [bgMode, setBgMode] = useState<BgMode>(() => { const v = load(LS.bgMode, "instant"); return v === "periodic" || v === "hourly" || v === "off" ? v : "instant"; });
  useEffect(() => {
    if (!IS_ANDROID) return;
    // Tuż po starcie z opóźnieniem: uruchomienie drugiego procesu spowalniałoby pokazanie listy.
    const t = window.setTimeout(() => void api.bgConfigure(bgMode, notifyOn, notifyContent && !lockOn).catch((e) => logEvent("Praca w tle", errText(e))), startDelay(3000));
    return () => window.clearTimeout(t);
  }, [bgMode, notifyOn, notifyContent, lockOn]);
  useEffect(() => {
    if (!IS_ANDROID) return;
    let t = 0;
    const sync = () => { window.clearTimeout(t); t = window.setTimeout(() => void syncReminders().catch((e) => logEvent("Kalendarz", "Przypomnienia: " + errText(e))), 400 + startDelay(5000)); };
    sync();
    window.addEventListener("rm-cal", sync);
    document.addEventListener("visibilitychange", sync);
    return () => { window.clearTimeout(t); window.removeEventListener("rm-cal", sync); document.removeEventListener("visibilitychange", sync); };
  }, [lockOn]);
  const [lockIdle, setLockIdle] = useState(getIdleMinutes);
  const lastActivity = useRef(Date.now());
  useEffect(() => {
    bindAppLock(true);
  }, []);
  useEffect(() => {
    const touch = () => { lastActivity.current = Date.now(); };
    const evs = ["pointerdown", "pointermove", "keydown", "wheel", "touchstart"] as const;
    evs.forEach((e) => window.addEventListener(e, touch, { passive: true }));
    const stop = repeat(() => {
      if (appLock.isEnabled() && !appLock.isLocked() && idleExpired(lastActivity.current, Date.now(), lockIdle)) appLock.lock();
    }, 15_000);
    return () => { evs.forEach((e) => window.removeEventListener(e, touch)); stop(); };
  }, [lockIdle]);
  useEffect(() => { if (!locked) lastActivity.current = Date.now(); }, [locked]);
  useEffect(() => {
    let un: (() => void) | undefined;
    void listen("app-activity", () => { lastActivity.current = Date.now(); }).then((f) => { un = f; });
    return () => un?.();
  }, []);
  // Domyślnie zamknięcie okna zostawia aplikację w zasobniku (poczta i powiadomienia działają dalej).
  const [background, setBackground] = useState(() => load(LS.bg, "1") === "1");
  useEffect(() => { void api.setBackground(background).catch(() => undefined); }, [background]);
  useEffect(() => { void api.setCloseMinimize(load("rm.closemode", "tray") === "taskbar").catch(() => undefined); }, []);
  const toastTimer = useRef<number | undefined>(undefined);
  const composeKey = useRef(0);
  const updater = useUpdater(autoUpdate);
  useEffect(() => { const t = window.setTimeout(loadLater, startDelay(6000)); return () => window.clearTimeout(t); }, []);
  const left = useResizer(LS.left, 240, 180, 360);
  const mid = useResizer(LS.mid, 360, 260, 560);
  // Układ zależny od szerokości okna:
  //  szeroki (≥ 1100 px) – foldery, lista i czytnik obok siebie; panel folderów można zwinąć do ikon,
  //  średni (760–1099 px) – foldery zwinięte do ikon, pełny panel wysuwa się na żądanie,
  //  wąski (< 760 px) – widać listę albo czytnik (z przyciskiem „Wróć”), foldery w wysuwanym panelu.
  const winW = useWinWidth();
  // Zmiana trybu biurowego w Ustawieniach odświeża listy (emoji w tematach).
  const [displayTick, setDisplayTick] = useState(0);
  useEffect(() => {
    const h = () => setDisplayTick((n) => n + 1);
    window.addEventListener("rm-display", h);
    window.addEventListener("rm-saved", h);
    return () => { window.removeEventListener("rm-display", h); window.removeEventListener("rm-saved", h); };
  }, []);
  const layout: "wide" | "medium" | "narrow" = winW < 760 ? "narrow" : winW < 1100 ? "medium" : "wide";
  /** Telefon: moduły na dolnym pasku, menu i konto na górnym, przycisk pisania nad listą. */
  const phone = IS_ANDROID && layout === "narrow";
  const [sideCollapsed, setSideCollapsed] = useState(() => load("rm.sidecollapsed", "0") === "1");
  const [drawer, setDrawer] = useState(false);
  useEffect(() => { setDrawer(false); }, [layout]);
  const sideCompact = layout === "medium" || (layout === "wide" && sideCollapsed);
  const toggleSide = () => {
    if (layout === "wide") { const v = !sideCollapsed; setSideCollapsed(v); save("rm.sidecollapsed", v ? "1" : "0"); }
    else setDrawer((d) => !d);
  };
  useEffect(() => {
    const h = (e: KeyboardEvent) => {
      if (e.key === "Escape" && drawer && !document.querySelector(".modal-back")) { e.preventDefault(); setDrawer(false); return; }
      // Ctrl+K: paleta poleceń (z każdego miejsca, także z pola tekstowego).
      if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "k" && !document.querySelector(".modal-back")) { e.preventDefault(); setPaletteOpen(true); return; }
      // Ctrl+P drukuje otwartą wiadomość (gdy nic innego nie jest otwarte na wierzchu).
      if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "p" && !document.querySelector(".modal-back")
        && document.querySelector(".reader .bubble, .reader .mail-html, .reader .msg")) { e.preventDefault(); void printReader(); return; }
      closeTopDialogOnEsc(e);
    };
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
  }, [drawer]);
  const mounted = useRef(false);

  useEffect(() => {
    const root = document.documentElement;
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const r = resolveTheme(theme, mq.matches);
      root.setAttribute("data-theme", r.id);
      root.setAttribute("data-mode", r.mode);
      if (IS_ANDROID) void api.setSystemBars(getComputedStyle(root).getPropertyValue("--panel-2").trim(), r.mode === "dark").catch(() => undefined);
    };
    apply();
    if (mounted.current) save(LS.theme, theme);
    mounted.current = true;
    if (theme !== "auto") return;
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, [theme]);

  useEffect(() => {
    api.appInfo().then(setInfo).catch(() => setInfo(null));
  }, []);

  const showToast = useCallback((text: string, undo?: () => void) => {
    window.clearTimeout(toastTimer.current);
    setToast({ key: Date.now(), text, undo });
    toastTimer.current = window.setTimeout(() => setToast(null), 9000);
  }, []);

  const startCompose = (init: ComposeInit, from?: string) => {
    if (compose) {
      showToast("Najpierw zapisz lub zamknij redagowaną wiadomość.");
      return;
    }
    composeKey.current += 1;
    setCompose({ key: composeKey.current, init, from: from ?? homeView });
  };

  // Telefon: pliki lub tekst z innej aplikacji („Udostępnij”) otwierają nową wiadomość. Czekają, gdy aplikacja jest
  // zablokowana albo otwarta jest inna wiadomość.
  const takingShare = useRef(false);
  const shareTold = useRef(false);
  const lookForShared = async () => {
    if (!IS_ANDROID || !homeAcc || !lockKnown || locked || takingShare.current || document.visibilityState === "hidden") return;
    takingShare.current = true;
    try {
      if (!(await api.sharePending())) { shareTold.current = false; return; }
      if (compose) {
        if (!shareTold.current) showToast("Udostępnione pliki czekają: wyślij albo zamknij otwartą wiadomość.");
        shareTold.current = true;
        return;
      }
      const s = await api.shareTake();
      if (!s) return;
      const m = parseMailto(s.mailto);
      const text = [m.body, s.text].filter(Boolean).join("\n\n");
      const base = buildNew(sigFor(homeView));
      goMail();
      startCompose({
        ...base, to: [m.to, s.to].filter(Boolean).join(", "), cc: m.cc, bcc: m.bcc, subject: m.subject || s.subject,
        html: text ? `<p>${escapeHtml(text).replace(/\r?\n/g, "<br>")}</p>${base.html}` : base.html,
        atts: s.files, note: s.error || undefined,
      });
    } catch (e) { showToast("Nie udało się odebrać udostępnionych plików: " + errText(e)); }
    finally { takingShare.current = false; }
  };
  const lookRef = useRef(lookForShared);
  lookRef.current = lookForShared;
  useEffect(() => { void lookRef.current(); }, [homeAcc, lockKnown, locked, compose === null]);
  useEffect(() => {
    if (!IS_ANDROID) return;
    const look = () => void lookRef.current();
    document.addEventListener("visibilitychange", look);
    window.addEventListener("focus", look);
    return () => { document.removeEventListener("visibilitychange", look); window.removeEventListener("focus", look); };
  }, []);

  // Kliknięcie w powiadomienie: pokazujemy skrzynkę (i wiadomość, jeśli wiadomo która).
  const openMailRef = useRef<(target: string) => void>(() => {});
  openMailRef.current = (target: string) => {
    logEvent("Powiadomienie", "Kliknięto powiadomienie");
    if (compose) return; // nie przerywamy pisania wiadomości
    if (target.startsWith("i:") && target.length > 2 && !isAll) changeView("imap:" + target.slice(2));
  };
  useEffect(() => {
    let off: (() => void) | undefined;
    let dead = false;
    listen<string>("open-mail", (e) => openMailRef.current(String(e.payload ?? "")))
      .then((f) => { if (dead) f(); else off = f; })
      .catch(() => undefined);
    return () => { dead = true; off?.(); };
  }, []);
  useEffect(() => {
    api.backgroundState().then((ok) => logEvent("System", ok ? "Ikona w zasobniku działa." : "Ikona w zasobniku niedostępna.")).catch(() => undefined);
  }, []);
  useEffect(() => {
    if (!hasImap) return;
    api.getSignature().then(setSignature).catch(() => setSignature(""));
    api.getSignatures().then(setSignatures).catch(() => setSignatures({}));
    // Stara, niezaszyfrowana kopia w localStorage jest usuwana; nowa leży w zaszyfrowanej bazie.
    try { localStorage.removeItem("rm.compose.backup"); } catch { /* ignorujemy */ }
    api.composeBackupGet().then((b) => { if (b) setRestore(b); }).catch(() => { /* ignorujemy */ });
  }, [hasImap]);

  const restoreBackup = () => {
    try {
      const b = JSON.parse(restore ?? "") as { init: ComposeInit; to: string; cc: string; bcc: string; subject: string; html: string };
      startCompose({ ...b.init, to: b.to, cc: b.cc, bcc: b.bcc, subject: b.subject, html: b.html });
    } catch { showToast("Nie udało się odczytać kopii wiadomości."); }
    api.composeBackupClear().catch(() => { /* ignorujemy */ });
    setRestore(null);
  };
  const dropBackup = () => {
    api.composeBackupClear().catch(() => { /* ignorujemy */ });
    setRestore(null);
  };

  const composeFromImap = (account: string, kind: "reply" | "replyAll" | "forward", m: ImapMsg, quick?: { text: string; send: boolean }) => {
    if (compose) { showToast("Najpierw zapisz lub zamknij redagowaną wiadomość."); return; }
    const v = toView(m);
    const init = kind === "forward"
      ? buildForward([v], m.subject, account, sigFor("imap:" + account), fmtFull)
      : buildReply([v], m.subject, account, kind === "replyAll", sigFor("imap:" + account));
    if (!init) return;
    startCompose(quick ? { ...init, html: quickHtml(quick.text) + init.html, autoSend: quick.send && Boolean(quick.text) } : init, "imap:" + account);
  };
  /** Numer wiadomości na bieżącej liście; null, gdy lista pokazuje już inne konto albo folder. */
  const idOn = (account: string, folder: string, uid: number): number | null =>
    isAll ? virt(account, folder, uid) : account === imapAccount && folder === imap.folder ? uid : null;
  // Funkcje dla listy i czytnika: stałe odwołania (dzięki nim lista nie rysuje się przy każdej zmianie gdzie indziej),
  // ale zawsze działające na aktualnym stanie.
  const h = useStable({
    rowClick: (e: React.MouseEvent, r: ImapRow) => imapRowClick(e, r),
    selectAll: () => setImapSel(new Set(imap.rows.map((r) => r.uid))),
    clearSel: () => setImapSel(new Set()),
    bulk: (a: string, only?: number[]) => void imapBulk(a, only),
    rowMenu: (r: ImapRow) => imapRowMenu(r),
    rowActs: (r: ImapRow) => imapActs(r),
    rowSwipe: (r: ImapRow) => imapSwipe(r),
    rowDrag: (r: ImapRow) => imapDrag(r),
    drop: (target: string) => imapDrop(target),
    dropMails: (target: string, d: DragMail) => void dropMails(target, d),
    refresh: () => imap.refresh(),
    back: () => setImapUid(null),
    openUid: (u: number) => { if (open) { setImapSel(new Set()); setImapUid(idOn(open.account, open.folder, u)); } },
    pendingDone: () => setImapPending(null),
    composeFrom: (k: "reply" | "replyAll" | "forward", m: ImapMsg) => { if (open) composeFromImap(open.account, k, m); },
    quickReply: (m: ImapMsg, text: string, all: boolean, send: boolean) => { if (open) composeFromImap(open.account, all ? "replyAll" : "reply", m, { text, send }); },
    mailTo: (to: string, sub: string, b: string) => composeTo(homeView, to, sub, b),
    searchFrom: (a: string) => searchFor(`od:"${a}"`),
    sender: (a: string) => setSenderDlg({ email: a }),
    senderSpam: (n: number) => { setImapUid(null); imap.refresh(); showToast(n > 0 ? `Przeniesiono do Spamu: ${n}. Nadawca zablokowany.` : "Nadawca zablokowany."); },
    calendar: (subject: string, text: string) => calFromMail(subject, text),
    editDraft: (m: ImapMsg) => { if (open) void editImapDraft(open.account, m); },
    move: (action: string, m: ImapMsg, account: string, folder: string) => {
      const id = idOn(account, folder, m.uid);
      if (id !== null) void imapBulk(action, [id], { [id]: m.text });
    },
    changed: (uid: number, p: Partial<ImapRow> | "removed", account: string, folder: string) => {
      const id = idOn(account, folder, uid);
      if (id === null) return;
      if (p === "removed") { imap.remove(id); setImapUid(null); } else imap.patch(id, p);
    },
    restore: () => restoreBackup(),
    dropBackup: () => dropBackup(),
  });

  /** Nowa wiadomość z gotowym adresem i tematem (np. wypisanie z listy przez e-mail). Nic nie wysyła się samo. */
  const composeTo = (from: string, to: string, subject: string, body: string) => {
    const base = buildNew(sigFor(from));
    const html = body ? `<div>${escapeHtml(body).replace(/\n/g, "<br>")}</div>` + base.html : base.html;
    startCompose({ ...base, to, subject, html }, from);
  };
  // ---------- Skróty klawiszowe ----------
  const keyRef = useRef<(e: KeyboardEvent) => void>(() => {});
  keyRef.current = (e: KeyboardEvent) => {
    if (!imapAccount) return;
    // Nawigacja i zaznaczanie na liście; akcje na jednej wiadomości obsługuje otwarta wiadomość.
    if (isTypingTarget(e.target as HTMLElement | null) || compose || document.querySelector(".modal-back")) return;
    if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "a") {
      e.preventDefault();
      setImapSel(new Set(imap.rows.map((r) => r.uid)));
      return;
    }
    const c = commandFor(e);
    if (!c) return;
    const sel = imapSel.size > 0;
    const bulk = (a: string) => { e.preventDefault(); void imapBulk(a); };
    switch (c) {
      case "next":
      case "prev": {
        const i = imap.rows.findIndex((r) => r.uid === imapUid);
        const n = imap.rows[c === "next" ? (i < 0 ? 0 : Math.min(i + 1, imap.rows.length - 1)) : (i <= 0 ? 0 : i - 1)];
        if (n) { e.preventDefault(); setImapUid(n.uid); }
        break;
      }
      case "select": {
        const u = imapUid ?? imap.rows[0]?.uid;
        if (u !== undefined) { e.preventDefault(); setImapSel((p) => { const n = new Set(p); if (n.has(u)) n.delete(u); else n.add(u); return n; }); }
        break;
      }
      case "escape": setImapSel(new Set()); break;
      case "help": e.preventDefault(); setHelpOpen((v) => !v); break;
      case "search": e.preventDefault(); (document.querySelector('input[type="search"]') as HTMLInputElement | null)?.focus(); break;
      case "compose": e.preventDefault(); startCompose(buildNew(sigFor(homeView))); break;
      case "trash": if (sel) bulk(imapRole === "trash" ? "inbox" : "trash"); break;
      case "spam": if (sel) bulk(imapRole === "spam" ? "inbox" : "spam"); break;
      case "archive": if (sel && imapRole === "inbox") bulk("archive"); break;
      case "read": if (sel) bulk("read"); break;
      case "unread": if (sel) bulk("unread"); break;
    }
  };
  useEffect(() => {
    const h = (e: KeyboardEvent) => keyRef.current(e);
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
  }, []);

  const senderChanged = async (moveToSpam: boolean) => {
    setSenderDlg(null);
    if (moveToSpam && imapUid !== null) await imapBulk("spam", [imapUid]);
    else imap.refresh();
  };

  const [sentTick, setSentTick] = useState(0);
  const onSent = (info: { warning?: string | null }) => {
    setSentTick((n) => n + 1);
    setCompose(null);
    showToast(info.warning ? info.warning : "Wiadomość wysłana.");
    imap.refresh();
  };
  const onQueued = () => {
    setCompose(null);
    showToast("Zapisano w kolejce – wiadomość wyśle się, gdy wróci połączenie.");
    void flushQueue(false);
  };
  const onScheduled = (atMs: number) => {
    setCompose(null);
    showToast(`Zaplanowano wysyłkę na ${fmtFull(atMs)}.`);
    void refreshLater();
  };
  const onComposeClosed = (draftSaved: boolean) => {
    setCompose(null);
    if (draftSaved) showToast("Wersja robocza zapisana.");
    if (draftSaved || imapRole === "drafts") imap.refresh();
  };

  const toggleAuto = (on: boolean) => { setAutoUpdate(on); save(LS.auto, on ? "1" : "0"); };

  const signOutImap = async (a: string) => {
    try { await api.imapLogout(a); } catch (e) { showToast(errText(e)); return; }
    forgetLists(a);
    setImapAccs((p) => p.filter((x) => x.email !== a));
    if (imapAccount === a) { const rest = imapAccs.find((x) => x.email !== a); changeView(rest ? "imap:" + rest.email : ""); }
    showToast(`Usunięto konto ${a} z aplikacji.`);
  };

  /** Wyszukiwanie z gotowym tekstem (karta kontaktu, paleta poleceń, zapisane wyszukiwania). */
  const searchFor = (q: string) => {
    setQuery(q); setFilters(EMPTY_FILTERS); setFiltErr(null); setOptsOpen(false);
    imap.search(q, "any");
  };
  const doSearch = () => {
    const err = filtersError(filters);
    setFiltErr(err);
    if (err) return;
    const full = buildQuery(query, filters);
    if (!full) return;
    setOptsOpen(false);
    imap.search(full, filters.flag);
  };

  const [sound, setSound] = useState<SoundId>(loadSound);
  const soundRef = useRef(sound);
  soundRef.current = sound;
  const settingsRef = useRef({ notify: notifyOn, content: notifyContent });
  // Gdy aplikacja jest zablokowana, powiadomienia nie pokazują nadawcy ani tematu.
  settingsRef.current = { notify: notifyOn, content: notifyContent && !locked };
  const bgRef = useRef({ activeOnly, view });
  bgRef.current = { activeOnly, view };
  // Okno schowane (zasobnik/pasek zadań): sprawdzamy wszystkie konta, żeby przychodziły powiadomienia ze wszystkich.
  const windowHidden = () => document.visibilityState === "hidden";
  // Wyszukiwanie na koncie IMAP jest per folder: zmiana konta lub folderu czyści pole i opcje.
  useEffect(() => {
    if (!imapAccount) return;
    setQuery(""); setFilters(EMPTY_FILTERS); setFiltErr(null); setOptsOpen(false);
  }, [imapAccount, imap.folder]);
  // Kolejka „Do wysłania” działa osobno dla każdego konta.
  // Wspólna skrzynka pokazuje razem kolejki wszystkich kont (numery w kolejce są jedne dla całej bazy).
  const accsOf = (account: string) => (account === ALL ? imapRef.current.map((a) => a.email) : [account]);
  const outboxOps = (account: string) => ({
    list: async () => (await Promise.all(accsOf(account).map((a) => api.imapOutboxList(a)))).flat(),
    flush: async () => {
      let sent = 0, failed = 0;
      for (const a of accsOf(account)) { const r = await api.imapOutboxFlush(a); sent += r.sent; failed += r.failed; }
      return { sent, failed };
    },
    retry: async (id: number) => { for (const a of accsOf(account)) await api.imapOutboxRetry(a, id); },
    del: async (id: number) => { for (const a of accsOf(account)) await api.imapOutboxDelete(a, id); },
  });
  const flushQueue = async (manual: boolean, target?: string) => {
    const account = target ?? imapAccountRef.current;
    if (!account) return;
    const ops = outboxOps(account);
    const current = () => account === imapAccountRef.current;
    try {
      let items = await ops.list();
      if (current()) setOutbox(items);
      if (items.some((i) => i.state === "queued")) {
        const r = await ops.flush();
        if (r.sent > 0) showToast(r.sent === 1 ? "Wysłano wiadomość z kolejki." : `Wysłano wiadomości z kolejki: ${r.sent}.`);
        if (r.failed > 0) showToast("Nie udało się wysłać części wiadomości z kolejki – zobacz „Do wysłania”.");
        items = await ops.list();
        if (current()) setOutbox(items);
      } else if (manual) {
        showToast("Kolejka jest pusta albo wymaga Twojej decyzji.");
      }
    } catch (e) { logEvent("Kolejka", "Wysyłanie z kolejki nie powiodło się: " + errText(e)); if (manual) showToast(errText(e)); }
  };
  // Zaplanowane wiadomości i odłożone konwersacje bieżącego widoku (lista w oknie „Do wysłania”).
  const refreshLater = useCallback(async () => {
    const acc = imapAccountRef.current;
    if (!acc) { setScheduled([]); setSnoozed([]); return; }
    const accs = acc === ALL ? imapRef.current.map((a) => a.email) : [acc];
    try { setScheduled((await Promise.all(accs.map((a) => api.scheduleList(a)))).flat()); } catch { setScheduled([]); }
    try {
      const lists = await Promise.all(accs.map(async (a) => (await api.imapSnoozeList(a)).map((s) => ({ id: JSON.stringify([a, s.folder, s.uid]), subject: s.subject, wakeMs: s.wakeMs }))));
      setSnoozed(lists.flat());
    } catch { setSnoozed([]); }
  }, []);
  const flushRef = useRef(flushQueue);
  flushRef.current = flushQueue;
  // Po zmianie widoku pokazujemy kolejkę właściwego konta (tylko odczyt, bez wysyłania).
  useEffect(() => {
    setOutbox([]);
    if (!imapAccount) return;
    outboxOps(imapAccount).list().then((items) => { if (imapAccountRef.current === imapAccount) setOutbox(items); }).catch(() => {});
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [view, isAll && accEmails]);
  // Filtr spamu i powiadomienia. Konto, któremu serwer sam zgłasza pocztę (IDLE), sprawdzamy na wszelki wypadek
  // co 5 minut, pozostałe co minutę.
  const [imapUnread, setImapUnread] = useState<Record<string, number>>({});
  const pushed = useRef<Record<string, { idle: boolean; at: number }>>({});
  const imapPollOnce = useCallback(async (due = false) => {
    for (const a of imapRef.current) {
      const last = pushed.current[a.email];
      if (due && last?.idle && Date.now() - last.at < 5 * 60_000 - 5_000) continue;
      if (bgRef.current.activeOnly && !windowHidden() && bgRef.current.view !== "imap:" + ALL && bgRef.current.view !== "imap:" + a.email) continue;
      try { await flushQueue(false, a.email); } catch { /* ignorujemy */ }
      try {
        const r = await api.imapPoll(a.email, settingsRef.current.notify, settingsRef.current.content);
        pushed.current[a.email] = { idle: r.idle, at: Date.now() };
        if (r.newCount > 0 && !getBusiness()) playSound(soundRef.current);
        setImapUnread((m) => (m[a.email] === r.unread ? m : { ...m, [a.email]: r.unread }));
        if (r.moved > 0) {
          showToast(r.moved === 1 ? `Filtr przeniósł 1 wiadomość z ${a.email} do Spamu.` : `Filtr przeniósł wiadomości z ${a.email} do Spamu: ${r.moved}.`);
          setImapTick((n) => n + 1);
        }
      } catch (e) { logEvent(a.email, "Sprawdzanie poczty nie powiodło się: " + errText(e)); /* spróbujemy za minutę */ }
    }
  }, [showToast]);
  const imapKey = imapAccs.map((a) => a.email).join("|");
  useEffect(() => {
    if (!imapKey) return;
    // Pierwsze sprawdzenie chwilę po starcie – najpierw niech wczyta się lista.
    const first = window.setTimeout(() => void updateGate.run(() => imapPollOnce()), startDelay(4000));
    // Telefon: nową pocztę zgłasza sam serwer (IDLE), więc zwykłe sprawdzanie jest tylko zabezpieczeniem.
    const stop = repeat(() => void updateGate.run(() => imapPollOnce(true)), IS_ANDROID ? 5 * 60_000 : 60_000, { catchUp: false });
    return () => { window.clearTimeout(first); stop(); };
  }, [imapKey, imapPollOnce, view, activeOnly]);
  // Gdy okno znika do zasobnika, od razu sprawdź wszystkie konta (potem robi to timer co minutę).
  // Gdy okno wraca (z zasobnika lub po minimalizacji), odśwież otwarty folder, żeby były widoczne nowe wiadomości.
  const imapViewRef = useRef(imap);
  imapViewRef.current = imap;
  // IMAP IDLE: serwer od razu zgłasza nową pocztę. Konta wybieramy tak samo jak przy sprawdzaniu:
  // przy otwartym oknie i „tylko aktywne konto” – tylko to, na którym pracujesz; w tle – wszystkie.
  useEffect(() => {
    const apply = () => {
      // Telefon: po schowaniu aplikacji jej połączenia się zamykają – poczty pilnuje proces w tle.
      if (IS_ANDROID && windowHidden()) { void api.imapIdleSet([]).catch(() => undefined); return; }
      const accs = imapRef.current.map((a) => a.email);
      const want = bgRef.current.activeOnly && !windowHidden() ? accs.filter((a) => bgRef.current.view === "imap:" + ALL || bgRef.current.view === "imap:" + a) : accs;
      void api.imapIdleSet(want).catch(() => undefined);
    };
    const first = window.setTimeout(apply, startDelay(3000));
    document.addEventListener("visibilitychange", apply);
    return () => { window.clearTimeout(first); document.removeEventListener("visibilitychange", apply); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [imapKey, view, activeOnly]);
  useEffect(() => {
    const offs: (() => void)[] = [];
    let dead = false;
    const keep = (p: Promise<() => void>) => { p.then((f) => { if (dead) f(); else offs.push(f); }).catch(() => undefined); };
    // Nowa poczta zgłoszona przez IDLE: sprawdzamy od razu (reguły, spam, powiadomienia) i odświeżamy otwartą listę.
    keep(listen<string>("imap-new", (e) => {
      logEvent(String(e.payload), "Serwer zgłosił nową wiadomość (IDLE).");
      void updateGate.run(() => imapPollOnce()).then(() => {
        if (imapAccountRef.current === ALL) imapViewRef.current.refresh(String(e.payload));
        else if (imapAccountRef.current === e.payload) imapViewRef.current.refresh();
      });
    }));
    // Akcja wykonana z powiadomienia (przeczytana / archiwizuj): odświeżamy widok.
    keep(listen("mail-changed", () => {
      imapViewRef.current.refresh();
    }));
    return () => { dead = true; offs.forEach((f) => f()); };
  }, [imapPollOnce]);
  useEffect(() => {
    let lastShow = 0;
    const onShow = () => {
      if (document.visibilityState !== "visible") return;
      const now = Date.now();
      if (now - lastShow < 3000) return;
      lastShow = now;
      if (updateGate.busy) return;
      void updateGate.run(() => imapPollOnce());
      imapViewRef.current.refresh();
    };
    const onVis = () => {
      if (document.visibilityState === "hidden") {
        if (IS_ANDROID) return;
        void updateGate.run(() => imapPollOnce());
      } else onShow();
    };
    document.addEventListener("visibilitychange", onVis);
    window.addEventListener("focus", onShow);
    return () => {
      document.removeEventListener("visibilitychange", onVis);
      window.removeEventListener("focus", onShow);
    };
  }, [imapPollOnce]);
  useEffect(() => { void refreshLater(); }, [view, refreshLater, isAll && accEmails]);
  // Co 30 s: zaplanowane wiadomości, którym minął czas, trafiają do kolejki i są wysyłane;
  // odłożone konwersacje wracają do skrzynki jako nieprzeczytane.
  useEffect(() => {
    if (!imapKey) return;
    const tick = async () => {
      try {
        const keys = await api.scheduleRelease();
        for (const k of keys) await flushRef.current(false, k);
        if (keys.length > 0) void refreshLater();
      } catch (e) { logEvent("Zaplanowane", "Zaplanowana wysyłka: " + errText(e)); }
      for (const a of imapRef.current) {
        try {
          const dueI = await api.imapSnoozeDue(a.email);
          let wokeI = 0;
          for (const s of dueI) {
            try {
              await api.imapAct(a.email, s.folder, s.uid, "unread");
              await api.imapSnoozeDone(a.email, s.folder, s.uid);
              wokeI += 1;
              const title = s.subject || "(bez tematu)";
              showToast(`Wraca odłożona wiadomość: ${title}`);
              if (settingsRef.current.notify) void api.showNotification("Odłożona wiadomość wróciła", title).catch(() => undefined);
            } catch (e) { logEvent("Odłożone", a.email + ": " + errText(e)); }
          }
          if (wokeI > 0) { playSound(soundRef.current); setImapTick((n) => n + 1); void refreshLater(); }
        } catch (e) { logEvent("Odłożone", "Odłożone wiadomości: " + errText(e)); }
      }
    };
    void updateGate.run(tick);
    // Telefon: w ukryciu tylko wtedy, gdy czeka zaplanowana wiadomość.
    const waiting = async () => (await Promise.all(imapRef.current.map((a) => api.scheduleList(a.email).catch(() => [])))).some((l) => l.length > 0);
    return repeat(() => void updateGate.run(tick), IS_ANDROID ? 60_000 : 30_000, { keep: waiting });
  }, [imapKey, refreshLater, showToast]);
  // Synchronizacja danych lokalnych przez wybrany folder: przy starcie i co 15 minut (jeśli folder jest ustawiony).
  useEffect(() => {
    const run = async () => {
      try {
        if (await api.syncGet()) {
          const r = await api.syncRun();
          if (r.contacts + r.flags + r.rules + r.events > 0) logEvent("Synchronizacja", `Dopisano z pliku: adresy ${r.contacts}, flagi ${r.flags}, reguły ${r.rules}, wydarzenia ${r.events}.`);
        }
      } catch (e) { logEvent("Synchronizacja", errText(e)); }
    };
    void updateGate.run(run);
    return repeat(() => void updateGate.run(run), 15 * 60_000);
  }, []);
  // Przypomnienia z kalendarza lokalnego (działają bez względu na to, czy jakieś konto jest zalogowane).
  useEffect(() => {
    const check = async () => {
      try {
        const due = await api.calDue(Date.now());
        for (const e of due) {
          const when = e.allDay ? "cały dzień" : new Date(e.startMs).toLocaleTimeString("pl-PL", { hour: "2-digit", minute: "2-digit" });
          showToast(`Wydarzenie: ${e.title} (${when})`);
          if (!IS_ANDROID) void api.showNotification(appLock.isLocked() ? "Przypomnienie z kalendarza" : "Wydarzenie: " + e.title, when).catch(() => undefined);
        }
        let fired = due.length;
        for (const e of await api.calRecurring()) {
          const occ = e.id === undefined ? null : dueOccurrence(e, Date.now());
          if (occ === null || e.id === undefined) continue;
          await api.calMark(e.id, occ);
          const when = e.allDay ? "cały dzień" : new Date(occ).toLocaleTimeString("pl-PL", { hour: "2-digit", minute: "2-digit" });
          showToast(`Wydarzenie: ${e.title} (${when})`);
          if (!IS_ANDROID) void api.showNotification(appLock.isLocked() ? "Przypomnienie z kalendarza" : "Wydarzenie: " + e.title, when).catch(() => undefined);
          fired += 1;
        }
        if (fired > 0) playSound(soundRef.current);
      } catch { /* baza może być niedostępna – spróbujemy za chwilę */ }
    };
    void check();
    return repeat(() => void check(), 30_000);
  }, [showToast]);
  useEffect(() => {
    if (imapTick > 0) imap.refresh();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [imapTick]);
  // Znacznik nowych wiadomości na ikonie w zasobniku i w pasku (wszystkie konta).
  const totalUnread = imapAccs.reduce((n, a) => n + (imapUnread[a.email] ?? 0), 0);
  useEffect(() => {
    document.title = totalUnread > 0 ? `(${totalUnread}) RustMail` : "RustMail";
    void api.setUnread(totalUnread).catch(() => undefined);
  }, [totalUnread]);
  // ---------- Zaznaczanie wielu wiadomości i akcje hurtowe ----------
  const imapRole = imap.folders.find((f) => f.name === imap.folder)?.role ?? "other";
  // ---------- Menu prawego przycisku ----------
  const tm = useContextMenu();
  const [imapPending, setImapPending] = useState<{ uid: number; cmd: "reply" | "replyAll" | "forward" } | null>(null);
  // Odkładanie: wiadomość znika z listy i wraca o wybranej porze.
  const snoozePresets = (): { label: string; ms: number }[] => {
    const now = new Date();
    const at = (d: Date, h: number) => { const x = new Date(d); x.setHours(h, 0, 0, 0); return x.getTime(); };
    const tomorrow = new Date(now); tomorrow.setDate(now.getDate() + 1);
    const monday = new Date(now); monday.setDate(now.getDate() + 1);
    while (monday.getDay() !== 1) monday.setDate(monday.getDate() + 1);
    const list = [{ label: "za 3 godziny", ms: now.getTime() + 3 * 3600_000 }];
    if (now.getHours() < 17) list.push({ label: "dziś o 18:00", ms: at(now, 18) });
    list.push({ label: "jutro o 8:00", ms: at(tomorrow, 8) }, { label: "w poniedziałek o 8:00", ms: at(monday, 8) });
    return list;
  };
  const snoozeImap = async (ids: number[], wakeMs: number) => {
    if (!imapAccount) return;
    const subjects = new Map(imap.rows.map((r) => [r.uid, r.subject]));
    const groups = byPlace(imapAccount, imap.folder, ids);
    if (imapUid !== null && ids.includes(imapUid)) setImapUid(null);
    setImapSel(new Set());
    const held = imap.hold(ids);
    let ok = 0;
    for (const g of groups) {
      try {
        await api.imapActMany(g.account, g.folder, g.uids, "read");
        for (const [i, uid] of g.uids.entries()) await api.imapSnoozeAdd(g.account, g.folder, uid, subjects.get(g.ids[i]) ?? "", wakeMs);
        ok += g.uids.length;
      } catch (e) { held.undo(g.ids); showToast(errText(e)); }
    }
    held.done();
    if (ok === 0) return;
    showToast(`Odłożono (${ok}) do ${fmtFull(wakeMs)}.`);
    void refreshLater();
  };
  const wakeSnoozed = async (id: string) => {
    const [account, folderName, uid] = JSON.parse(id) as [string, string, number];
    try {
      await api.imapAct(account, folderName, uid, "unread");
      await api.imapSnoozeDone(account, folderName, uid);
      void refreshLater();
      imap.refresh();
    } catch (e) { showToast(errText(e)); }
  };

  const imapRowMenu = (r: ImapRow): MenuEntry[] => {
    const acc = imapAccount;
    if (!acc) return [];
    const many = imapSel.has(r.uid) && imapSel.size > 1;
    const uids = many ? [...imapSel] : [r.uid];
    const n = many ? ` (${uids.length})` : "";
    const key = (uid: number) => imapPrioKey(acc, imap.folder, uid);
    const level = many ? 0 : prio.get(key(r.uid));
    const items: MenuEntry[] = [];
    if (!many) {
      const go = (cmd: "reply" | "replyAll" | "forward") => () => { setImapPending({ uid: r.uid, cmd }); setImapUid(r.uid); };
      items.push(
        { label: "Odpowiedz", icon: "reply", onClick: go("reply") },
        { label: "Odpowiedz wszystkim", icon: "replyAll", onClick: go("replyAll") },
        { label: "Przekaż dalej", icon: "forward", onClick: go("forward") },
        "sep",
      );
    }
    items.push(
      r.unread
        ? { label: "Oznacz jako przeczytaną" + n, icon: "read", onClick: () => void imapBulk("read", uids) }
        : { label: "Oznacz jako nieprzeczytaną" + n, icon: "unread", onClick: () => void imapBulk("unread", uids) },
      r.starred
        ? { label: "Usuń gwiazdkę" + n, icon: "star", onClick: () => void imapBulk("unstar", uids) }
        : { label: "Dodaj gwiazdkę" + n, icon: "star", onClick: () => void imapBulk("star", uids) },
      "sep",
    );
    for (const p of PRIOS) items.push({ label: "Flaga: " + p.label.toLowerCase() + n, swatch: p.color, checked: level === p.level, onClick: () => uids.forEach((u) => prio.set(key(u), p.level).catch(() => showToast("Nie udało się zapisać flagi."))) });
    if (many || level > 0) items.push({ label: "Usuń flagę" + n, icon: "flag", onClick: () => uids.forEach((u) => prio.set(key(u), 0).catch(() => showToast("Nie udało się zapisać flagi."))) });
    items.push("sep");
    if (imapRole === "inbox") {
      items.push({ label: "Archiwizuj" + n, icon: "archive", onClick: () => void imapBulk("archive", uids) });
      for (const sp of snoozePresets()) items.push({ label: "Odłóż: " + sp.label + n, icon: "clock", onClick: () => void snoozeImap(uids, sp.ms) });
    }
    if (!["inbox", "trash", "spam"].includes(imapRole)) items.push({ label: "Przenieś do skrzynki odbiorczej" + n, icon: "inbox", onClick: () => void imapBulk("inbox", uids) });
    items.push(imapRole === "spam"
      ? { label: "To nie jest spam" + n, icon: "notspam", onClick: () => void imapBulk("inbox", uids) }
      : { label: "Oznacz jako spam" + n, icon: "spam", onClick: () => void imapBulk("spam", uids) });
    items.push(imapRole === "trash"
      ? { label: "Przywróć z kosza" + n, icon: "restore", onClick: () => void imapBulk("inbox", uids) }
      : { label: "Usuń" + n, icon: "trash", danger: true, onClick: () => void imapBulk("trash", uids) });
    return items;
  };

  // Polskie menu dla pól tekstowych, zaznaczonego tekstu i linków; domyślnego (angielskiego) menu przeglądarki nie pokazujemy.
  useEffect(() => {
    const h = (e: MouseEvent) => {
      if (e.defaultPrevented) return;
      e.preventDefault();
      const items = textMenuFor(e.target, (t) => showToast(t));
      if (items.length > 0) tm.show(e.clientX, e.clientY, items);
    };
    window.addEventListener("contextmenu", h);
    return () => window.removeEventListener("contextmenu", h);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [showToast]);

  const imapRowClick = (e: React.MouseEvent, r: ImapRow) => {
    const toggle = (uid: number) => setImapSel((prev) => { const n = new Set(prev); if (n.has(uid)) n.delete(uid); else n.add(uid); return n; });
    if (e.ctrlKey || e.metaKey) { toggle(r.uid); imapAnchor.current = r.uid; return; }
    if (e.shiftKey && imapAnchor.current !== null) {
      const a = imap.rows.findIndex((x) => x.uid === imapAnchor.current);
      const b = imap.rows.findIndex((x) => x.uid === r.uid);
      if (a >= 0 && b >= 0) {
        const [lo, hi] = a < b ? [a, b] : [b, a];
        setImapSel(new Set(imap.rows.slice(lo, hi + 1).map((x) => x.uid)));
        return;
      }
    }
    setImapSel(new Set());
    imapAnchor.current = r.uid;
    setImapUid(r.uid);
  };
  const imapAccountRef = useRef<string | null>(null);
  imapAccountRef.current = imapAccount;
  const MOVE_TEXT: Record<string, string> = {
    trash: "Przeniesiono do kosza.", spam: "Przeniesiono do Spamu.", archive: "Zarchiwizowano.", inbox: "Przeniesiono do Odebranych.",
  };
  // Komunikat po przeniesieniu wiadomości; „Cofnij” jest dostępne, gdy serwer podał nowe numery wiadomości.
  const imapMoved = (moved: { account: string; from: string; out: ImapActOut }[], text: string) => {
    const undoable = moved.filter((m) => m.out.folder && m.out.uids.length > 0);
    const view0 = imapAccount;
    showToast(text, undoable.length === 0 ? undefined : () => {
      setToast(null);
      void Promise.all(undoable.map((m) => api.imapMove(m.account, m.out.folder as string, m.out.uids.map((u) => u[1]), m.from)))
        .catch((e) => showToast("Nie udało się cofnąć: " + errText(e)))
        .then(() => { if (imapAccountRef.current === view0) imapViewRef.current.refresh(); });
    });
  };
  const editImapDraft = async (account: string, m: ImapMsg) => {
    if (compose) { showToast("Najpierw zapisz lub zamknij redagowaną wiadomość."); return; }
    const html = m.html ? (await import("./sanitize")).sanitizeHtml(m.html) : escapeHtml(m.text).replace(/\r?\n/g, "<br>");
    startCompose({
      mode: "draft", to: m.to, cc: m.cc, bcc: "", subject: m.subject, html, inReplyTo: null,
      references: m.references || null, draftId: String(m.uid),
      note: m.attachments.length > 0 ? "Załączniki z tej wersji roboczej trzeba dodać ponownie." : undefined,
    }, "imap:" + account);
  };
  /** Akcja na wiadomościach. Lista zmienia się od razu, a po błędzie serwera wraca do poprzedniego stanu. */
  const imapBulk = async (action: string, only?: number[], texts: Record<number, string> = {}) => {
    if (!imapAccount) return;
    const ids = only ?? [...imapSel];
    if (ids.length === 0) return;
    if (ids.length > 1000) { showToast("Zaznaczono za dużo wiadomości (najwięcej 1000 naraz)."); return; }
    const set = new Set(ids);
    const rows = imap.rows.filter((r) => set.has(r.uid));
    const groups = byPlace(imapAccount, imap.folder, ids);
    const isMove = ["trash", "spam", "archive", "inbox"].includes(action);
    const train = action === "spam" || (action === "inbox" && imapRole === "spam");
    const held = isMove ? imap.hold(ids) : null;
    const flag: Partial<ImapRow> = action === "star" || action === "unstar" ? { starred: action === "star" } : { unread: action === "unread" };
    if (!isMove) imap.patch(ids, flag);
    setImapSel(new Set());
    if (isMove && imapUid !== null && set.has(imapUid)) setImapUid(null);
    const moved: { account: string; from: string; out: ImapActOut }[] = [];
    const errors: string[] = [];
    let done = 0;
    await Promise.all(groups.map(async (g) => {
      try {
        const out = await api.imapActMany(g.account, g.folder, g.uids, action);
        done += g.uids.length;
        moved.push({ account: g.account, from: g.folder, out });
        if (train) {
          const mine = rows.filter((r) => g.ids.includes(r.uid));
          trainImap(g.account, g.folder, mine.map((r) => ({ uid: real(g.account, g.folder, r.uid).uid, subject: r.subject, from: r.from, text: texts[r.uid] })), action === "spam");
        }
      } catch (e) {
        errors.push(errText(e));
        if (held) held.undo(g.ids);
        else for (const r of rows) if (g.ids.includes(r.uid)) imap.patch(r.uid, "starred" in flag ? { starred: r.starred } : { unread: r.unread });
      }
    }));
    held?.done();
    const base = isMove ? MOVE_TEXT[action].slice(0, -1) : "Gotowe";
    const text = (done > 0 ? base + (ids.length > 1 ? ` (${done})` : "") + "." : "") + (errors.length > 0 ? ` Nie udało się: ${errors.join(" · ")}` : "");
    if (isMove && moved.length > 0) imapMoved(moved, text.trim());
    // Zmianę flagi widać na liście – komunikat jest potrzebny tylko przy wielu wiadomościach albo po błędzie.
    else if (errors.length > 0 || ids.length > 1) showToast(text.trim());
    // Po błędzie część paczki mogła już zostać przeniesiona: aktualny stan zna serwer.
    if (errors.length > 0) imapViewRef.current.refresh();
  };

  // Czytnik zna tylko prawdziwe numery wiadomości.
  const thread = useMemo(() => {
    if (!getThreadView() || !imapAccount) return undefined;
    return threadOf(imap.rows, imapUid).map((r) => (r.acc ? { ...r, uid: real(imapAccount, imap.folder, r.uid).uid } : r));
  }, [imap.rows, imapUid, imapAccount, imap.folder]);
  const readerPending = useMemo(() => (imapPending && open && imapPending.uid === imapUid ? { ...imapPending, uid: open.uid } : null), [imapPending, open, imapUid]);
  // Gdy czytasz wiadomość, następna z listy pobiera się w tle (bez załączników i bez oznaczania jako przeczytana).
  useEffect(() => {
    if (imapUid === null || !imapAccount || !prefetchOn()) return;
    const t = window.setTimeout(() => {
      const list = imapViewRef.current.rows;
      const groups = getThreadView() ? groupRows(list) : list.map((r) => ({ rows: [r] }));
      const i = groups.findIndex((g) => g.rows.some((r) => r.uid === imapUid));
      const next = i < 0 ? undefined : groups[i + 1]?.rows[0];
      if (!next || document.visibilityState === "hidden") return;
      const r = real(imapAccount, imap.folder, next.uid);
      void api.imapPrefetch(r.account, r.folder, r.uid).catch(() => undefined);
    }, 1200);
    return () => window.clearTimeout(t);
  }, [imapUid, imapAccount, imap.folder]);
  const restoreNote = useMemo(() => (
    <div className="banner" role="status">
      <span>Znaleziono niezapisaną wiadomość z poprzedniej sesji.</span>
      <button className="small solid" onClick={() => h.restore()}>Przywróć</button>
      <button className="small" onClick={() => h.dropBackup()}>Usuń</button>
    </div>
    // eslint-disable-next-line react-hooks/exhaustive-deps
  ), []);

  const composeNode = compose ? (
    <Compose key={compose.key} init={compose.init} from={compose.from} onSent={onSent} onQueued={onQueued} onScheduled={onScheduled} onClose={onComposeClosed}
      senders={imapAccs.map((a) => ({ id: "imap:" + a.email, label: a.email }))} />
  ) : null;

  // ---------- Szybkie akcje, gesty i przeciąganie ----------
  // Wiersze listy rysują się tylko po własnej zmianie, więc akcje idą przez `h` (zawsze aktualny stan), a nie przez domknięcia.
  const imapActs = (r: ImapRow): RowAct[] => {
    const acts: RowAct[] = [];
    if (imapRole === "inbox") acts.push({ icon: "archive", label: "Archiwizuj", onClick: () => void h.bulk("archive", [r.uid]) });
    acts.push(r.unread
      ? { icon: "read", label: "Oznacz jako przeczytaną", onClick: () => void h.bulk("read", [r.uid]) }
      : { icon: "unread", label: "Oznacz jako nieprzeczytaną", onClick: () => void h.bulk("unread", [r.uid]) });
    acts.push({ icon: "star", label: r.starred ? "Usuń gwiazdkę" : "Dodaj gwiazdkę", onClick: () => void h.bulk(r.starred ? "unstar" : "star", [r.uid]) });
    acts.push(imapRole === "trash"
      ? { icon: "restore", label: "Przywróć z kosza", onClick: () => void h.bulk("inbox", [r.uid]) }
      : { icon: "trash", label: "Usuń", danger: true, onClick: () => void h.bulk("trash", [r.uid]) });
    return acts;
  };
  const imapSwipe = (r: ImapRow) => swipeRow(
    imapRole === "trash" ? { label: "Przywróć", run: () => void h.bulk("inbox", [r.uid]) }
      : imapRole === "inbox" ? { label: "Archiwizuj", run: () => void h.bulk("archive", [r.uid]) }
      : { label: "Usuń", run: () => void h.bulk("trash", [r.uid]) },
    { label: r.unread ? "Przeczytana" : "Nieprzeczytana", run: () => void h.bulk(r.unread ? "read" : "unread", [r.uid]) },
  );
  const imapDrag = (r: ImapRow): DragMail => ({
    account: imapAccount ?? "", folder: imap.folder,
    uids: imapSel.has(r.uid) && imapSel.size > 1 ? [...imapSel] : [r.uid],
  });
  const dropMails = async (target: string, d: DragMail) => {
    const { account, folder: from } = d;
    setImapSel(new Set());
    if (imapUid !== null && d.uids.includes(imapUid)) setImapUid(null);
    const held = imap.hold(d.uids);
    try {
      const out = await api.imapMove(account, from, d.uids, target);
      held.done();
      imapMoved([{ account, from, out }], `Przeniesiono do „${folderDisplay(imap.folders)[target]?.label ?? target}” (${d.uids.length}).`);
    } catch (e) { held.undo(d.uids); showToast(errText(e)); imap.refresh(); }
  };
  const imapDrop = (target: string) => dropTarget(
    (d) => d.account === imapAccountRef.current && d.folder !== target,
    (d) => void h.dropMails(target, d),
  );

  // ---------- Paleta poleceń (Ctrl+K) ----------
  const paletteCommands = (): Cmd[] => {
    const out: Cmd[] = [];
    if (imapAccount) {
      const disp = folderDisplay(imap.folders);
      for (const f of imap.folders) out.push({ id: "f:" + f.name, group: "Foldery", icon: "folder", label: disp[f.name]?.label ?? f.name, run: () => { setImapUid(null); imap.pick(f.name); } });
    }
    for (const sv of getSaved(view)) out.push({ id: "sv:" + sv.q, group: "Zapisane wyszukiwania", icon: "search", label: sv.name, run: () => searchFor(sv.q) });
    out.push(
      { id: "a:new", group: "Akcje", icon: "edit", label: "Nowa wiadomość", hint: "c", run: newMessage },
      { id: "a:refresh", group: "Akcje", icon: "inbox", label: "Sprawdź pocztę teraz", run: () => imap.refresh() },
      { id: "a:cal", group: "Akcje", icon: "calendar", label: "Otwórz kalendarz", run: () => openCal() },
      { id: "a:settings", group: "Akcje", icon: "gear", label: "Ustawienia", run: () => setSettingsOpen(true) },
      { id: "a:keys", group: "Akcje", icon: "key", label: "Skróty klawiszowe", hint: "?", run: () => setHelpOpen(true) },
      { id: "a:print", group: "Akcje", icon: "print", label: "Drukuj otwartą wiadomość", hint: "Ctrl+P", run: () => void printReader() },
    );
    if (imapAccs.length > 1 && !isAll) out.push({ id: "v:*", group: "Konta", icon: "user", label: "Przełącz na: wszystkie konta", run: () => changeView("imap:" + ALL) });
    for (const a of imapAccs) if (a.email !== imapAccount) out.push({ id: "v:" + a.email, group: "Konta", icon: "user", label: "Przełącz na: " + a.email, run: () => changeView("imap:" + a.email) });
    return out;
  };
  const currentSearch = imap.term;
  const saveSearchBtn = useMemo(() => currentSearch ? (
    <button className="small save-search" title="Zapisz to wyszukiwanie jako skrót w panelu folderów"
      onClick={() => { addSaved(view, currentSearch); showToast("Zapisano wyszukiwanie w panelu folderów."); }}>Zapisz wyszukiwanie</button>
  ) : null, [currentSearch, view, showToast]);
  const savedNav = (() => {
    const list = getSaved(view);
    if (list.length === 0) return null;
    return (
      <>
        <div className="nav-title">Zapisane wyszukiwania</div>
        {list.map((sv) => (
          <div key={sv.q} className="saved-row">
            <button className={"folder" + (currentSearch === sv.q ? " active" : "")} title={sv.q} onClick={() => searchFor(sv.q)}>
              <ActIcon n="search" /><span>{sv.name}</span>
            </button>
            <button className="saved-del" title="Usuń zapisane wyszukiwanie" aria-label={"Usuń zapisane wyszukiwanie: " + sv.name} onClick={() => removeSaved(view, sv.q)}>×</button>
          </div>
        ))}
      </>
    );
  })();

  const endSearch = () => {
    imap.clearSearch(); setQuery(""); setFilters(EMPTY_FILTERS); setFiltErr(null);
  };
  // Wąski układ: czytnik zastępuje listę, gdy otwarta jest wiadomość albo pisanie.
  const paneReader = !!compose || imapUid !== null;
  const newMessage = () => startCompose(buildNew(sigFor(homeView)));
  const canCompose = Boolean(imapAccount);
  const waiting = imapAccount ? outbox.length + scheduled.length + snoozed.length : 0;
  const statusBar = !phone || (waiting > 0 && !paneReader);
  const switcher = imapAccount ? <AccountSwitcher accounts={imapAccs} active={imapAccount} onPick={(a) => changeView("imap:" + a)} /> : null;

  // Telefon: dolny pasek zostaje na ekranie także w kalendarzu i ustawieniach. Zaczęte, niezapisane wydarzenie
  // nie ginie przy przechodzeniu między działami – kalendarz jest wtedy tylko schowany.
  const leaveCal = () => { if (document.querySelector(".cal-form")) setCalHidden(true); else setPhoneCal(null); };
  const section = settingsOpen ? "set" : phoneCal && !calHidden ? "cal" : "mail";
  const goMail = () => { setSettingsOpen(false); leaveCal(); setDrawer(false); };
  const goCal = () => { setSettingsOpen(false); setCalHidden(false); if (!phoneCal) openCal(); };
  const goSettings = () => { leaveCal(); setSettingsOpen(true); };
  // Przy otwartej klawiaturze dolny pasek znika, żeby nie zabierać miejsca.
  useEffect(() => {
    if (!phone) return;
    let full = window.innerHeight;
    let width = window.innerWidth;
    const h = () => {
      if (window.innerWidth !== width) { width = window.innerWidth; full = 0; }
      full = Math.max(full, window.innerHeight);
      document.documentElement.classList.toggle("kb", window.innerHeight < full * 0.78);
    };
    window.addEventListener("resize", h);
    return () => { window.removeEventListener("resize", h); document.documentElement.classList.remove("kb"); };
  }, [phone]);

  // Przycisk / gest „Wstecz” telefonu: zamyka to, co jest na wierzchu, a z listy chowa aplikację.
  const backRef = useRef<() => boolean>(() => false);
  backRef.current = () => {
    if (drawer) { setDrawer(false); return true; }
    if (compose) return true; // zamykanie (z pytaniem o niezapisane zmiany) obsługuje okno pisania
    if (imapUid !== null) { setImapUid(null); return true; }
    if (imapSel.size > 0) { setImapSel(new Set()); return true; }
    if (imap.term) { endSearch(); return true; }
    return false;
  };
  useEffect(() => onAndroidBack(() => backRef.current()), []);
  const midW = layout === "medium" ? Math.min(mid.width, Math.max(260, Math.round(winW * 0.4))) : mid.width;
  const menuBtn = useMemo(() => layout === "narrow" ? (
    <button className="menu-btn" onClick={() => setDrawer(true)} title="Foldery" aria-label="Pokaż foldery">
      <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 6h16M4 12h16M4 18h16" /></svg>
    </button>
  ) : null, [layout]);

  const rail = (
    <nav className="rail" aria-label="Moduły">
      <button className={"rail-btn" + (!phone || section === "mail" ? " active" : "")} aria-current={!phone || section === "mail" ? "page" : undefined} title="Poczta" aria-label="Poczta" onClick={phone ? goMail : undefined}>
        <svg viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="5" width="18" height="14" rx="2" /><path d="M3 7l9 6 9-6" /></svg>
        <span>Poczta</span>
      </button>
      <button className={"rail-btn" + (phone && section === "cal" ? " active" : "")} aria-current={phone && section === "cal" ? "page" : undefined} title="Kalendarz (osobne okno)" aria-label="Kalendarz"
        onClick={() => (phone ? goCal() : openCal())}>
        <svg viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="4" width="18" height="17" rx="2" /><path d="M16 2v4M8 2v4M3 10h18" /></svg>
        <span>Kalendarz</span>
      </button>
      <span className="rail-grow" />
      {wx.pref && (
        <button className="rail-btn wx" onClick={() => setWxOpen(true)}
          title={wx.data ? `${wx.pref.name}: ${describeWx(wx.data.code, wx.data.isDay).text}` : wx.pref.name}
          aria-label={"Pogoda: " + (wx.data ? `${wx.pref.name}, ${describeWx(wx.data.code, wx.data.isDay).text}, ${fmtTemp(wx.data.temp)}C` : wx.pref.name)}>
          {wx.data ? <WxIcon code={wx.data.code} isDay={wx.data.isDay} /> : <span>…</span>}
          {wx.data && <span>{fmtTemp(wx.data.temp)}C</span>}
        </button>
      )}
      <button className={"rail-btn" + (phone && section === "set" ? " active" : "")} aria-current={phone && section === "set" ? "page" : undefined} title="Ustawienia" aria-label="Ustawienia" onClick={() => (phone ? goSettings() : setSettingsOpen(true))}>
        <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="3" /><path d="M12 2v3M12 19v3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M2 12h3M19 12h3M4.9 19.1L7 17M17 7l2.1-2.1" /></svg>
        <span>Ustawienia</span>
      </button>
      {!phone && switcher && <div className="rail-acc">{switcher}</div>}
    </nav>
  );

  return (
    <div className="app">
      {tm.menu}
      {!(phone && paneReader) && <Titlebar start={phone ? menuBtn : undefined} center={imapAccount ? (
        <TitleSearch query={query} onQuery={setQuery} filters={filters} onFilters={setFilters} error={filtErr}
          open={optsOpen} onOpen={setOptsOpen} onSubmit={doSearch}
          active={Boolean(imap.term)}
          onClear={endSearch}
          placeholder={phone ? "Szukaj…" : isAll ? "Szukaj na wszystkich kontach…" : "Szukaj w tym folderze…"} />
      ) : undefined}>{phone && switcher}</Titlebar>}
      <div className={"panes layout-" + layout + (phone ? " phone" : "") + (sideCompact ? " side-compact" : "") + (drawer ? " drawer-open" : "") + (layout === "narrow" ? (paneReader ? " show-reader" : " show-list") : "")}
        style={{ gridTemplateColumns: phone ? "minmax(0, 1fr)" : layout === "narrow" ? "60px minmax(0, 1fr)"
          : drawer ? `60px ${midW}px 6px minmax(0, 1fr)`
          : sideCompact ? `60px 64px ${midW}px 6px minmax(0, 1fr)`
          : `60px ${left.width}px 6px ${midW}px 6px minmax(0, 1fr)` }}>
        {drawer && <div className="drawer-back" onClick={() => setDrawer(false)} aria-hidden="true" />}
        {!phone && rail}
        <aside className={"sidebar" + (drawer ? " drawer" : "")} aria-label="Foldery"
          onClick={(e) => { if (drawer && (e.target as HTMLElement).closest(".folder, .compose-btn")) setDrawer(false); }}>
          <div className="brand">
            <svg viewBox="0 0 24 24" className="logo" aria-hidden="true">
              <rect x="2" y="4" width="20" height="16" rx="4" />
              <path d="M4 8l8 6 8-6" />
            </svg>
            <span className="brand-name">RustMail</span>
            {layout !== "narrow" && (
              <button className="side-toggle" onClick={toggleSide}
                title={layout === "wide" ? (sideCollapsed ? "Rozwiń panel folderów" : "Zwiń panel folderów do ikon") : drawer ? "Schowaj foldery" : "Pokaż pełny panel folderów"}
                aria-label={sideCompact && !drawer ? "Rozwiń panel folderów" : "Zwiń panel folderów"}>
                <svg viewBox="0 0 24 24" aria-hidden="true"><path d={sideCompact && !drawer ? "M9 6l6 6-6 6" : "M15 6l-6 6 6 6"} /></svg>
              </button>
            )}
          </div>
          <button className="primary compose-btn" disabled={!canCompose}
            title="Nowa wiadomość"
            onClick={newMessage}>
            <svg className="compose-ico" viewBox="0 0 24 24" aria-hidden="true"><path d="M4 20h4L19 9l-4-4L4 16zM14 6l4 4" /></svg>
            <span>Nowa wiadomość</span>
          </button>
          <nav>
            {imapAccount && <div className="nav-title">Foldery</div>}
            {imapAccount && <ImapSidebarNav imap={imap} drop={h.drop} />}
            {savedNav}
          </nav>
          <div className="spacer" />
          {phone && (
            <button className="side-upd" onClick={() => { setDrawer(false); void updater.check(true); }}>
              <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M21 12a9 9 0 1 1-2.64-6.36M21 3v6h-6" /></svg>
              <span>Sprawdź aktualizacje<small>{info ? `${info.name} ${info.version}` : "RustMail"}</small></span>
            </button>
          )}
        </aside>

        <div className="handle handle-left" onPointerDown={left.onPointerDown} role="separator" aria-orientation="vertical" />

        {imapAccount ? (
          <>
            <ImapListPane imap={imap} accs={accEmails} role={imapRole} openUid={imapUid} selected={imapSel} disp={displayTick}
              onRowClick={h.rowClick} onSelectAll={h.selectAll} onClear={h.clearSel} onBulk={h.bulk} rowMenu={h.rowMenu}
              menuButton={phone ? null : menuBtn} rowActs={h.rowActs} rowSwipe={h.rowSwipe} rowDrag={h.rowDrag}
              onPullRefresh={h.refresh} saveSearch={saveSearchBtn} notice={restore && layout === "narrow" ? restoreNote : null} />
            <div className="handle" onPointerDown={mid.onPointerDown} role="separator" aria-orientation="vertical" />
            {compose ? <main className="reader" aria-label="Nowa wiadomość">{composeNode}</main> : !open ? (
              <main className="reader" aria-label="Wiadomość">
                {restore && layout !== "narrow" ? restoreNote : null}
                <EmptyState icon="open" title="Wybierz wiadomość" text="Kliknij wiadomość na liście, aby ją tu przeczytać." />
              </main>
            ) : (
              <ImapReader account={open?.account ?? imapAccount} folder={open?.folder ?? imap.folder} role={imapRole} uid={open?.uid ?? null} disp={displayTick}
                dateMs={imap.rows.find((r) => r.uid === imapUid)?.dateMs ?? null}
                keys={imapSel.size === 0} pending={readerPending} onPendingDone={h.pendingDone}
                notice={restore && layout !== "narrow" ? restoreNote : null}
                onBack={layout === "narrow" ? h.back : undefined} thread={thread} onOpenUid={h.openUid} sent={sentTick}
                onCompose={h.composeFrom} onQuickReply={h.quickReply} onMail={h.mailTo} onSearchFrom={h.searchFrom}
                onSender={h.sender} onSenderSpam={h.senderSpam} onCalendar={h.calendar} onEditDraft={h.editDraft}
                onMove={h.move} onChanged={h.changed} />
            )}
          </>
        ) : (
          <>
            <section className="list" aria-label="Lista wiadomości">
              {imapLoaded && (
                <div className="empty start">
                  <h3>Dodaj konto pocztowe</h3>
                  <p>WP, O2, Onet, Interia, Gmail, iCloud, poczta firmowa – każde konto z dostępem przez IMAP.</p>
                  <button className="primary" onClick={() => setLogin({})}>Dodaj konto</button>
                </div>
              )}
            </section>
            <div className="handle" onPointerDown={mid.onPointerDown} role="separator" aria-orientation="vertical" />
            <main className="reader" aria-label="Wiadomość">
              {imapLoaded
                ? <EmptyState icon="mail" title="Brak kont" text="Po dodaniu konta tutaj pojawi się treść wiadomości. Hasło jest przechowywane tylko na tym urządzeniu, a połączenie zawsze szyfrowane." />
                : <div className="empty"><p>Wczytywanie…</p></div>}
            </main>
          </>
        )}
      </div>

      {phone && !paneReader && !drawer && canCompose && imapSel.size === 0 && (
        <button className={"fab" + (statusBar ? " above-status" : "")} title="Nowa wiadomość" aria-label="Nowa wiadomość" onClick={newMessage}>
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 20h4L19 9l-4-4L4 16zM14 6l4 4" /></svg>
        </button>
      )}
      {statusBar && <StatusBar info={info} u={updater} outboxCount={waiting} onOutbox={() => setOutboxOpen(true)} wide={!phone} />}
      {phone && (!paneReader || section !== "mail") && rail}

      {toast && (
        <div className="toast" role="status" key={toast.key}>
          <span>{toast.text}</span>
          {toast.undo && <button className="small" onClick={toast.undo}>Cofnij</button>}
          <button className="small" aria-label="Zamknij powiadomienie" onClick={() => setToast(null)}>✕</button>
        </div>
      )}
      {senderDlg && (
        <SenderLists email={senderDlg.email} onClose={() => setSenderDlg(null)} onChanged={(s) => void senderChanged(s)} />
      )}
      {login && (
        <ImapLogin account={login.account} initialEmail={login.email} onClose={() => setLogin(null)}
          onAdded={(a) => {
            const isNew = !imapAccs.some((x) => x.email === a.email);
            setImapAccs((p) => (isNew ? [...p, a] : p.map((x) => (x.email === a.email ? a : x))));
            setLogin(null);
            // Konto z informacji o Gmailu dodane z powrotem: gdy nie ma kolejnych, informacja znika.
            if (gone) {
              const rest = gone.accounts.filter((x) => x.toLowerCase() !== a.email.toLowerCase());
              if (rest.length === 0) { setGone(null); void api.gmailNoticeDone().catch(() => undefined); }
              else setGone({ ...gone, accounts: rest });
            }
            if (isNew) changeView("imap:" + a.email); else imap.refresh();
            showToast(isNew ? `Dodano konto ${a.email}.` : `Zapisano ustawienia konta ${a.email}.`);
          }} />
      )}
      {gone && !login && !locked && (
        <GmailGone notice={gone} onAdd={(email) => setLogin({ email })}
          onClose={() => { setGone(null); void api.gmailNoticeDone().catch(() => undefined); }} />
      )}
      {importOpen && imapAccount && (
        <ImportDialog accounts={accEmails} initial={homeAcc ?? accEmails[0]} onClose={() => setImportOpen(false)} onChanged={() => imap.reloadFolders()} />
      )}
      {spamOpen && (
        <SpamDialog onClose={() => setSpamOpen(false)} onToast={(t) => showToast(t)}
          onChanged={() => imap.refresh()} />
      )}
      {paletteOpen && (
        <CommandPalette commands={paletteCommands()} onClose={() => setPaletteOpen(false)}
          onSearch={(q) => searchFor(q)}
          onWrite={(a) => composeTo(homeView, a, "", "")} />
      )}
      {helpOpen && (
        <div className="modal-back" role="dialog" aria-modal="true" aria-label="Skróty klawiszowe">
          <div className="modal">
            <ModalHead title="Skróty klawiszowe" onClose={() => setHelpOpen(false)} esc />
            <table className="keys">
              <tbody>
                {shortcutHelp().map((k) => (
                  <tr key={k.keys}><th scope="row"><kbd>{k.keys}</kbd></th><td>{k.what}</td></tr>
                ))}
              </tbody>
            </table>
            <p className="hint">Skróty nie działają podczas pisania w polu tekstowym ani w otwartym oknie.</p>
            <p className="hint">
              Wpisz załącznik:fraza, aby przeszukać pliki tekstowe (txt, csv, json…) w 25 najnowszych wiadomościach folderu.
            </p>
            <div className="modal-actions"><button className="primary" onClick={() => setHelpOpen(false)}>Zamknij</button></div>
          </div>
        </div>
      )}
      {wxOpen && wx.pref && <WeatherDialog pref={wx.pref} data={wx.data} err={wx.err} loading={wx.loading} onRefresh={() => void wx.refresh()} onClose={() => setWxOpen(false)} />}
      {outboxOpen && imapAccount && (
        <OutboxDialog items={outbox} scheduled={scheduled} snoozed={snoozed}
          onCancelScheduled={async (id) => { try { for (const a of accsOf(imapAccount)) await api.scheduleDelete(a, id); } catch (e) { showToast(errText(e)); } void refreshLater(); }}
          onWake={(id) => void wakeSnoozed(id)} onClose={() => setOutboxOpen(false)} onSendNow={() => void flushQueue(true)}
          onRetry={async (id) => { try { await outboxOps(imapAccount).retry(id); } catch (e) { showToast(errText(e)); } await flushQueue(true); }}
          onDelete={async (id) => { try { await outboxOps(imapAccount).del(id); } catch (e) { showToast(errText(e)); } await flushQueue(false); }} />
      )}
      {settingsOpen && (
        <SettingsDialog phone={layout === "narrow"} bgMode={bgMode} onBgMode={(m) => { setBgMode(m); save(LS.bgMode, m); }} version={info?.version} notify={notifyOn} content={notifyContent} background={background} onBackground={(on) => { setBackground(on); save(LS.bg, on ? "1" : "0"); }} imap={imapAccs}
          activeOnly={activeOnly} onActiveOnly={(on) => { setActiveOnly(on); save(LS.active, on ? "1" : "0"); }}
          onEditAccount={(a) => { setSettingsOpen(false); setLogin({ account: a }); }} onSignOut={(a) => { setSettingsOpen(false); void signOutImap(a); }}
          autoUpdate={autoUpdate} onAutoUpdate={toggleAuto} hasPrevious={!!updater.state?.hasPrevious}
          onRollback={() => void updater.rollback()} onCheckUpdate={() => void updater.check(true)}
          theme={theme} onTheme={setTheme}
          onKeysChanged={() => save(LS.keys, JSON.stringify(customKeys()))}
          lockIdle={lockIdle} onLockIdle={(n) => { setLockIdle(n); setIdleMinutes(n); }}
          sound={sound} onSound={(s) => { setSound(s); saveSound(s); }}
          onNotify={(on) => { setNotifyOn(on); save(LS.notify, on ? "1" : "0"); }}
          onContent={(on) => { setNotifyContent(on); save(LS.content, on ? "1" : "0"); }}
          onOpen={(w) => { setSettingsOpen(false); if (w === "signature") setSigOpen(true); else if (w === "senders") setSenderDlg({ email: null }); else if (w === "spam") setSpamOpen(true); else if (w === "import") setImportOpen(true); else if (w === "addAccount") setLogin({}); else setCacheOpen(true); }}
          onClose={() => setSettingsOpen(false)} />
      )}
      {cacheOpen && <CacheDialog onClose={() => setCacheOpen(false)} />}
      {sigOpen && (
        <SignatureDialog initial={signature} values={signatures}
          accounts={imapAccs.map((a) => ({ id: "imap:" + a.email, label: a.email }))}
          onClose={() => setSigOpen(false)}
          onSaved={(id, t) => {
            if (id === null) setSignature(t ?? "");
            else setSignatures((prev) => { const n = { ...prev }; if (t === null) delete n[id]; else n[id] = t; return n; });
            setSigOpen(false);
            showToast("Podpis zapisany.");
          }} />
      )}
      {phoneCal && <div hidden={calHidden}><CalendarDialog key={phoneCal.gen} page={phone} prefill={phoneCal.prefill} onClose={() => setPhoneCal(null)} /></div>}
      <UpdateDialog u={updater} phone={phone} />
      {locked && <LockScreen />}
    </div>
  );
}
