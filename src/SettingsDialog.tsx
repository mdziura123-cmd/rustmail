import { useEffect, useState, useSyncExternalStore, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { playSound, SOUNDS, type SoundId } from "./sound";
import { api, errText } from "./api";
import { AddressBook } from "./AddressBook";
import { Templates } from "./Templates";
import { WeatherSettings } from "./WeatherSettings";
import { Backup } from "./Backup";
import { Rules } from "./Rules";
import { LockSettings } from "./LockScreen";
import { PgpSettings } from "./PgpSettings";
import { clearLog, useLog } from "./eventLog";
import { DENSITIES, getBusiness, setBusiness, getDensity, getLabels, getScale, getUndo, setDensity, setLabels, setScale, setUndo, SCALES, UNDO_DELAYS, type Density } from "./display";
import { BINDINGS, customKeys, keyLabel, keyOf, keysVersion, resetKeys, setKey, subscribeKeys } from "./shortcuts";
import { isThemeId, THEMES, type ThemeId } from "./themes";
import { getMailDark, setMailDark } from "./readerPrefs";
import { AutoReplySettings } from "./AutoReplySettings";
import { getProvider, PROVIDERS, setProvider, type Provider } from "./translateProviders";
import type { BgMode, ImapAccount } from "./types";
import { IS_ANDROID } from "./platform";
import { prefetchOn, setPrefetch } from "./readAhead";
import { AndroidBackground, AndroidNotify } from "./AndroidNotify";

export type SettingsTarget = "signature" | "senders" | "offline" | "spam" | "import" | "addAccount";

interface Props {
  /** Telefon i wąskie okno: lista działów i osobny ekran każdego działu zamiast przewijanych zakładek. */
  phone: boolean;
  imap: ImapAccount[];
  activeOnly: boolean;
  onActiveOnly: (on: boolean) => void;
  onSignOut: (email: string) => void;
  /** Serwery i hasło istniejącego konta. */
  onEditAccount: (email: string) => void;
  notify: boolean;
  content: boolean;
  background: boolean;
  onBackground: (on: boolean) => void;
  /** Android: tryb sprawdzania poczty w tle. */
  bgMode: BgMode;
  onBgMode: (m: BgMode) => void;
  onNotify: (on: boolean) => void;
  theme: ThemeId;
  onTheme: (t: ThemeId) => void;
  onKeysChanged: () => void;
  sound: SoundId;
  onSound: (s: SoundId) => void;
  onContent: (on: boolean) => void;
  autoUpdate: boolean;
  /** Wersja programu do zakładki „Aktualizacje”. */
  version?: string;
  onAutoUpdate: (on: boolean) => void;
  hasPrevious: boolean;
  onRollback: () => void;
  onCheckUpdate: () => void;
  onOpen: (what: SettingsTarget) => void;
  onClose: () => void;
  lockIdle: number;
  onLockIdle: (n: number) => void;
}

// Kategorie w bocznym pasku. Ikony to proste ścieżki SVG (24×24, sam obrys), kolor bierze się z motywu.
const TABS = [
  { id: "general", label: "Wygląd", icon: "M12 3a9 9 0 1 0 0 18c1 0 1.5-.7 1.5-1.5 0-1.2-1-1.5-1-2.5S13.3 15 14.5 15H17a4 4 0 0 0 4-4c0-4.4-4-8-9-8zM7.5 11h.01M10 7.5h.01M14.5 7.5h.01" },
  { id: "notify", label: IS_ANDROID ? "Powiadomienia" : "Powiadomienia i tło", icon: "M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9M10 21h4" },
  { id: "accounts", label: "Konta", icon: "M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8M4 21c0-4 4-6 8-6s8 2 8 6" },
  { id: "mail", label: "Poczta", icon: "M3 6h18v12H3zM3 7l9 7 9-7" },
  { id: "contacts", label: "Książka adresów", icon: "M5 3h13v18H5zM3 7h4M3 12h4M3 17h4M11.5 11a2 2 0 1 0 0-4 2 2 0 0 0 0 4M8.5 16c0-1.7 1.4-3 3-3s3 1.3 3 3" },
  { id: "autoreply", label: "Autoodpowiedź", icon: "M4 6h16v10H8l-4 4zM9 11h6M12 8v6" },
  { id: "translate", label: "Tłumacz", icon: "M4 5h8M8 3v2M6 5c0 4 3 7 6 8M10 5c0 4-3 7-6 8M13 21l4-9 4 9M14.5 18h5" },
  { id: "weather", label: "Pogoda", icon: "M7 18h10a4 4 0 0 0 0-8 6 6 0 0 0-11.5 1.5A3.3 3.3 0 0 0 7 18z" },
  { id: "spam", label: "Filtr spamu", icon: "M12 3l9 16H3zM12 10v4M12 17h.01" },
  { id: "security", label: "Bezpieczeństwo", icon: "M5 11h14v10H5zM8 11V7a4 4 0 0 1 8 0v4M12 15v2" },
  { id: "pgp", label: "Szyfrowanie OpenPGP", icon: "M15 3a6 6 0 1 0 0 12 6 6 0 0 0 0-12M10.5 13.5 3 21M6 18l2 2M15 7.5h.01" },
  { id: "shortcuts", label: "Skróty klawiszowe", icon: "M3 6h18v12H3zM7 10h.01M11 10h.01M15 10h.01M7 14h10" },
  { id: "backup", label: "Kopia zapasowa", icon: "M5 3h11l3 3v15H5zM8 3v5h7V3M8 21v-7h8v7" },
  { id: "updates", label: "Aktualizacje", icon: "M3 12a9 9 0 1 0 3-6.7M3 4v5h5" },
  { id: "log", label: "Dziennik", icon: "M9 6h12M9 12h12M9 18h12M4 6h.01M4 12h.01M4 18h.01" },
] as const;
type Tab = (typeof TABS)[number]["id"];
/** Działy w grupach, z krótkim opisem (telefon). OpenPGP i skróty klawiszowe są tylko na komputerze. */
const DESKTOP_ONLY: Tab[] = ["pgp", "shortcuts"];
const GROUPS: { title: string; tabs: [Tab, string][] }[] = [
  { title: "Aplikacja", tabs: [["general", "Motyw, skala, lista wiadomości"], ["notify", "Nowa poczta, praca w tle, bateria"], ["weather", "Miasto i pogoda na pasku"]] },
  { title: "Poczta", tabs: [["accounts", "Dodawanie, serwery i usuwanie"], ["mail", "Podpis, reguły, szablony, offline"], ["contacts", "Zapisane adresy"], ["autoreply", "Odpowiedź w czasie nieobecności"], ["translate", "Tłumaczenie wiadomości"]] },
  { title: "Ochrona", tabs: [["spam", "Wykrywanie spamu"], ["security", "Kod PIN i blokada"], ["pgp", "Klucze i szyfrowanie"], ["backup", "Zapis i przywracanie danych"]] },
  { title: "Program", tabs: [["shortcuts", "Zmiana klawiszy"], ["updates", "Wersja i nowości"], ["log", "Zdarzenia do diagnozy"]] },
];
const TAB_KEY = "rm.settingsTab";

/** Słowa kluczowe do wyszukiwarki ustawień – to, czego ktoś mógłby szukać, a nie ma w nazwie kategorii. */
const KEYWORDS: Record<Tab, string> = {
  general: "tryb biurowy biznes styl czytanie ciemne tło maili rozmiar tekstu motyw kolor ciemny jasny skala rozmiar powiększenie podpisy ikony dotyk gęstość lista zwarta przestronna cofnij wysyłkę",
  notify: "powiadomienia dźwięk zasobnik tło tray minimalizuj zamknij sprawdzanie poczty",
  accounts: "konto poczta gmail wp onet interia o2 imap smtp serwer port hasło dodaj usuń wyloguj",
  mail: "podpis listy nadawców offline import mbox eml reguły szablony",
  contacts: "adresy kontakty książka",
  autoreply: "urlop autoodpowiedź nieobecność automatyczna odpowiedź wakacje out of office",
  translate: "tłumacz tłumaczenie deepl google microsoft klucz api",
  weather: "pogoda miasto temperatura",
  spam: "spam filtr silniki domeny",
  security: "pin blokada kod hasło bezpieczeństwo",
  pgp: "pgp openpgp szyfrowanie podpis klucz",
  shortcuts: "skróty klawisze klawiatura",
  backup: "kopia zapasowa backup przywróć eksport",
  updates: "aktualizacja wersja przywróć poprzednią",
  log: "dziennik log zdarzenia diagnoza",
};
const norm = (t: string) => t.toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "").replace(/ł/g, "l");
const isTab = (v: unknown): v is Tab => TABS.some((t) => t.id === v);

function TabIcon({ d }: { d: string }) {
  return <svg className="set-ico" viewBox="0 0 24 24" aria-hidden="true"><path d={d} /></svg>;
}

/** Karta z nagłówkiem – grupuje powiązane opcje, żeby długie zakładki dało się szybko przejrzeć. */
function Card({ title, solo, children }: { title?: string; solo?: boolean; children: ReactNode }) {
  return (
    <section className={"set-card" + (solo ? " solo" : "")}>
      {title && <h4 className="set-card-title">{title}</h4>}
      {children}
    </section>
  );
}

/** Wiersz „etykieta – kontrolka”. Na szerokim oknie w dwóch kolumnach, na wąskim jedno pod drugim. */
function Row({ id, label, children }: { id: string; label: string; children: ReactNode }) {
  return (
    <div className="set-row">
      <label htmlFor={id}>{label}</label>
      <div className="set-ctl">{children}</div>
    </div>
  );
}

/** Pole wyboru z opisem, który ładnie się zawija. */
function Check({ checked, disabled, onChange, children }: { checked: boolean; disabled?: boolean; onChange: (on: boolean) => void; children: ReactNode }) {
  return (
    <label className={"set-check" + (disabled ? " off" : "")}>
      <input type="checkbox" checked={checked} disabled={disabled} onChange={(e) => onChange(e.target.checked)} />
      <span>{children}</span>
    </label>
  );
}

/** Dziennik zdarzeń z bieżącej sesji (tylko w pamięci) – do diagnozy, gdy coś nie działa. */
function LogView() {
  const log = useLog();
  const text = log.map((e) => `${new Date(e.t).toLocaleTimeString("pl-PL")} [${e.kind}] ${e.text}`).join("\n");
  const [note, setNote] = useState<string | null>(null);
  return (
    <>
      <p className="hint">Ostatnie zdarzenia z tej sesji (do 200). Dziennik jest tylko w pamięci i znika po zamknięciu programu; nie zawiera treści wiadomości.</p>
      <div className="modal-actions">
        <button disabled={log.length === 0} onClick={() => { void navigator.clipboard.writeText(text).then(() => setNote("Skopiowano.")).catch(() => setNote("Nie udało się skopiować.")); }}>Kopiuj</button>
        <button disabled={log.length === 0} onClick={clearLog}>Wyczyść</button>
      </div>
      {note && <p className="hint" role="status">{note}</p>}
      <pre className="log-box" aria-label="Dziennik zdarzeń">{text || "Brak zdarzeń."}</pre>
    </>
  );
}

/** Wybór usługi tłumaczenia i jej klucza API. Klucze trafiają do systemowego magazynu haseł, nie do plików aplikacji. */
function TranslateSettings() {
  const [provider, setProv] = useState<Provider>(getProvider);
  const [keys, setKeys] = useState<{ deepl: boolean; google: boolean; microsoft: boolean }>({ deepl: false, google: false, microsoft: false });
  const [key, setKey] = useState("");
  const [region, setRegion] = useState("");
  const [note, setNote] = useState<string | null>(null);
  const [consent, setConsent] = useState<{ enabled: boolean; granted: string[] } | null>(null);
  const refresh = () => {
    api.translateKeys().then(setKeys).catch(() => {});
    api.translateConsent().then(setConsent).catch(() => {});
  };
  useEffect(refresh, []);
  const info = PROVIDERS.find((p) => p.id === provider) ?? PROVIDERS[0];
  const has = provider !== "mymemory" && keys[provider];
  const choose = (p: Provider) => { setProv(p); setProvider(p); setKey(""); setNote(null); };
  const save = async () => {
    setNote(null);
    try {
      await api.translateSetKey(provider, key, provider === "microsoft" ? region : undefined);
      setKey("");
      setNote("Klucz zapisany.");
      refresh();
    } catch (e) { setNote(errText(e)); }
  };
  const clear = async () => {
    setNote(null);
    try { await api.translateClearKey(provider); setNote("Klucz usunięty."); refresh(); }
    catch (e) { setNote(errText(e)); }
  };
  return (
    <>
      <label className="spam-opt">
        <input type="checkbox" checked={consent?.enabled ?? true}
          onChange={(e) => { api.translateSetEnabled(e.target.checked).then(setConsent).catch((er) => setNote(errText(er))); }} />
        <span>
          <strong>Tłumaczenie online</strong><br />
          <span className="hint">Po wyłączeniu przycisk „Przetłumacz na polski” znika, a aplikacja nie wyśle do żadnej usługi ani jednego znaku treści wiadomości.</span>
        </span>
      </label>
      <p className="hint">Wybierz usługę, której użyje przycisk „Przetłumacz na polski”. Treść wiadomości jest wysyłana do wybranej usługi wyłącznie po kliknięciu i po Twojej zgodzie na tę usługę. Nic nie jest tłumaczone w tle.</p>
      {PROVIDERS.map((p) => (
        <label key={p.id} className="spam-opt">
          <input type="radio" name="tr-provider" checked={provider === p.id} onChange={() => choose(p.id)} />
          <span>
            <strong>{p.name}</strong>
            {p.needsKey && <span className="hint"> {keys[p.id as "deepl" | "google" | "microsoft"] ? "· klucz zapisany ✓" : "· brak klucza"}</span>}
            <br /><span className="hint">{p.hint}</span>
          </span>
        </label>
      ))}
      {info.needsKey && (
        <>
          <div className="modal-actions wrap">
            <input type="password" autoComplete="off" spellCheck={false} placeholder={info.keyHint} value={key}
              aria-label={info.keyHint} onChange={(e) => setKey(e.target.value)} />
            {provider === "microsoft" && (
              <input autoComplete="off" spellCheck={false} placeholder="Region (np. westeurope, domyślnie global)" value={region}
                aria-label="Region zasobu Azure" onChange={(e) => setRegion(e.target.value)} />
            )}
            <button disabled={!key.trim()} onClick={() => void save()}>{has ? "Zmień klucz" : "Zapisz klucz"}</button>
            {has && <button onClick={() => void clear()}>Usuń klucz</button>}
          </div>
          <p className="hint">Klucz jest przechowywany w systemowym magazynie haseł i wysyłany wyłącznie do tej usługi.</p>
        </>
      )}
      <div className="modal-actions wrap">
        <button disabled={!consent || consent.granted.length === 0}
          onClick={() => { api.translateRevoke().then((c) => { setConsent(c); setNote("Zgody cofnięte – przed następnym tłumaczeniem aplikacja zapyta ponownie."); }).catch((er) => setNote(errText(er))); }}>
          Cofnij zgody na wysyłanie treści{consent && consent.granted.length > 0 ? ` (${consent.granted.length})` : ""}
        </button>
      </div>
      {note && <p className="hint" role="status">{note}</p>}
    </>
  );
}

/** Edytor skrótów: „Zmień”, potem naciśnięcie nowego klawisza. Zmiany zapisują się od razu. */
function KeyEditor({ onChanged }: { onChanged: () => void }) {
  useSyncExternalStore(subscribeKeys, keysVersion);
  const [capturing, setCapturing] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    if (!capturing) return;
    const h = (e: KeyboardEvent) => {
      if (["Shift", "Control", "Alt", "Meta", "AltGraph", "CapsLock"].includes(e.key)) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      if (e.key === "Escape") { setCapturing(null); setErr(null); return; }
      if (e.ctrlKey || e.altKey || e.metaKey) { setErr("Skrót nie może używać Ctrl, Alt ani Meta."); return; }
      const b = BINDINGS.find((x) => x.cmd === capturing);
      if (!b) return;
      const r = setKey(b.cmd, e.key);
      if (r) { setErr(r); return; }
      setErr(null); setCapturing(null); onChanged();
    };
    window.addEventListener("keydown", h, true);
    return () => window.removeEventListener("keydown", h, true);
  }, [capturing, onChanged]);
  const changed = Object.keys(customKeys()).length > 0;
  return (
    <>
      <table className="keys">
        <tbody>
          {BINDINGS.map((b) => (
            <tr key={b.cmd}>
              <th scope="row"><kbd>{capturing === b.cmd ? "naciśnij klawisz…" : keyLabel(keyOf(b.cmd))}</kbd></th>
              <td>{b.what}</td>
              <td>
                <button className="small" onClick={() => { setErr(null); setCapturing(capturing === b.cmd ? null : b.cmd); }}>
                  {capturing === b.cmd ? "Anuluj" : "Zmień"}
                </button>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      {err && <p className="error" role="alert">{err}</p>}
      <p className="hint">
        Kliknij „Zmień” i naciśnij nowy klawisz (z Shiftem dla wielkiej litery). Klawisz musi być wolny. Stałe są: Delete (usuń),
        Esc i ? (pomoc), Ctrl+A oraz klik z Ctrl lub Shift. Skróty nie działają podczas pisania w polu tekstowym ani w otwartym oknie.
      </p>
      <div className="modal-actions">
        <button disabled={!changed} onClick={() => { resetKeys(); setCapturing(null); setErr(null); onChanged(); }}>Przywróć domyślne</button>
      </div>
    </>
  );
}

export function SettingsDialog(p: Props) {
  const [tab, setTabState] = useState<Tab>(() => { try { const v = localStorage.getItem(TAB_KEY); return isTab(v) ? v : "general"; } catch { return "general"; } });
  /** Telefon: czy widać listę działów (true), czy wybrany dział. */
  const [menu, setMenu] = useState(true);
  const [msg, setMsg] = useState<string | null>(null);
  const [confirmRollback, setConfirmRollback] = useState(false);
  const [confirmOut, setConfirmOut] = useState<string | null>(null);
  const [scale, setScaleState] = useState(getScale);
  const [undo, setUndoState] = useState(getUndo);
  const [labels, setLabelsState] = useState(getLabels);
  const [ahead, setAhead] = useState(prefetchOn);
  const [density, setDensityState] = useState<Density>(getDensity);
  const [mailDark, setMailDarkState] = useState(getMailDark);
  const [business, setBusinessState] = useState(getBusiness);
  const [q, setQ] = useState("");
  const qn = norm(q.trim());
  /** Działy w kolejności z listy, po przefiltrowaniu wyszukiwarką. */
  const order = GROUPS.flatMap((g) => g.tabs).map(([id]) => TABS.find((t) => t.id === id) ?? TABS[0])
    .filter((t) => !(IS_ANDROID && DESKTOP_ONLY.includes(t.id)) && (!qn || norm(t.label + " " + KEYWORDS[t.id]).includes(qn)));
  const [trayOk, setTrayOk] = useState<boolean | null>(null);
  const [closeMode, setCloseMode] = useState<string>(() => { try { return localStorage.getItem("rm.closemode") === "taskbar" ? "taskbar" : "tray"; } catch { return "tray"; } });
  const setTab = (t: Tab) => {
    setTabState(t);
    setMsg(null);
    try { localStorage.setItem(TAB_KEY, t); } catch { /* pamięć niedostępna */ }
  };
  const pickCloseMode = (m: string) => {
    setCloseMode(m);
    try { localStorage.setItem("rm.closemode", m); } catch { /* pamięć niedostępna */ }
    void api.setCloseMinimize(m === "taskbar").catch(() => undefined);
  };
  useEffect(() => { void api.backgroundState().then(setTrayOk).catch(() => setTrayOk(null)); }, []);
  // Esc zamyka ustawienia – chyba że na wierzchu jest inne okno (np. potwierdzenie z modułu PGP albo kopii zapasowej).
  // Edytor skrótów przechwytuje Esc wcześniej (w fazie capture), więc anulowanie zmiany klawisza nie zamyka okna.
  const { onClose } = p;
  useEffect(() => {
    const h = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      const backs = document.querySelectorAll(".modal-back");
      if (backs.length && !backs[backs.length - 1].classList.contains("settings-back")) return;
      e.preventDefault();
      if (p.phone && !menu) setMenu(true); else onClose();
    };
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
  }, [onClose, p.phone, menu]);
  // Strzałki góra/dół (lub lewo/prawo w wąskim widoku) przełączają kategorie, gdy fokus jest na liście kategorii.
  const navKey = (e: ReactKeyboardEvent) => {
    const d = e.key === "ArrowDown" || e.key === "ArrowRight" ? 1 : e.key === "ArrowUp" || e.key === "ArrowLeft" ? -1 : 0;
    if (!d) return;
    e.preventDefault();
    if (!order.length) return;
    const i = order.findIndex((t) => t.id === tab);
    const next = order[(i + d + order.length) % order.length];
    setTab(next.id);
    document.getElementById("set-tab-" + next.id)?.focus();
  };
  const test = async () => {
    setMsg(null);
    try {
      await api.testNotification();
      setMsg("Wysłano powiadomienie testowe. Jeśli go nie widzisz, sprawdź ustawienia powiadomień systemu.");
    } catch (e) {
      setMsg(errText(e));
    }
  };
  const out = (key: string, run: () => void) =>
    confirmOut === key ? (
      <>
        <button className="small warn" onClick={() => { setConfirmOut(null); run(); }}>Na pewno? Kliknij ponownie</button>
        <button className="small" onClick={() => setConfirmOut(null)}>Anuluj</button>
      </>
    ) : (
      <button className="small" onClick={() => setConfirmOut(key)}>Usuń</button>
    );
  const current = TABS.find((t) => t.id === tab) ?? TABS[0];
  const content = (
    <>
        {tab === "general" && (
          <>
            <Card title="Styl">
              <Check checked={business} onChange={(on) => { setBusinessState(on); setBusiness(on); }}>
                Tryb biurowy <span className="hint">(bez pogody na pasku, animacji wysyłki, dźwięku nowej poczty i emoji na liście)</span>
              </Check>
            </Card>
            <Card title="Motyw i rozmiar">
              <Row id="theme-pick" label="Motyw">
                <select id="theme-pick" value={p.theme} onChange={(e) => p.onTheme(isThemeId(e.target.value) ? e.target.value : "auto")}>
                  {THEMES.map((t) => <option key={t.id} value={t.id}>{t.label}</option>)}
                </select>
              </Row>
              <Row id="scale-pick" label="Skala interfejsu">
                <select id="scale-pick" value={scale} onChange={(e) => { const n = Number(e.target.value); setScaleState(n); setScale(n); }}>
                  {SCALES.map((s) => <option key={s} value={s}>{Math.round(s * 100)}%</option>)}
                </select>
              </Row>
              <Row id="density-pick" label="Gęstość listy wiadomości">
                <select id="density-pick" value={density} onChange={(e) => { const d = e.target.value as Density; setDensityState(d); setDensity(d); }}>
                  {DENSITIES.map((d) => <option key={d.id} value={d.id}>{d.label}</option>)}
                </select>
              </Row>
              <Check checked={labels} onChange={(on) => { setLabelsState(on); setLabels(on); }}>
                Podpisy pod ikonami <span className="hint">(wygodne na ekranie dotykowym)</span>
              </Check>
            </Card>
            <Card title="Czytanie">
              <Check checked={mailDark} onChange={(on) => { setMailDarkState(on); setMailDark(on); }}>
                Ciemne tło treści maili w ciemnym motywie <span className="hint">(w każdej wiadomości można przełączyć na oryginalne kolory)</span>
              </Check>
              <p className="hint">Rozmiar tekstu wiadomości zmienisz w otwartej wiadomości: „⋯” → „Widok i tekst”.</p>
            </Card>
            <Card title="Wysyłanie">
              <Row id="undo-pick" label="Cofnięcie wysyłki (czas na rozmyślenie)">
                <select id="undo-pick" value={undo} onChange={(e) => { const n = Number(e.target.value); setUndoState(n); setUndo(n); }}>
                  {UNDO_DELAYS.map((s) => <option key={s} value={s}>{s === 0 ? "wyłączone" : s + " s"}</option>)}
                </select>
              </Row>
            </Card>
          </>
        )}
        {tab === "notify" && IS_ANDROID && (
          <>
            <Card title="Nowa poczta">
              <AndroidNotify on={p.notify} content={p.content} onToggle={p.onNotify} onContent={p.onContent} />
            </Card>
            <Card title="Gdy aplikacja jest zamknięta">
              <AndroidBackground mode={p.bgMode} notify={p.notify} onMode={p.onBgMode} />
            </Card>
            <Card title="Gdy aplikacja jest otwarta">
              <Check checked={p.activeOnly} onChange={p.onActiveOnly}>Sprawdzaj tylko konto, na którym pracuję</Check>
              <p className="hint">Serwer sam zgłasza nową pocztę; dodatkowo aplikacja sprawdza ją co 5 minut.</p>
            </Card>
          </>
        )}
        {tab === "notify" && !IS_ANDROID && (
          <>
            <Card title="Powiadomienia">
              <Check checked={p.notify} onChange={p.onNotify}>Powiadomienia pulpitowe o nowych wiadomościach</Check>
              <Check checked={p.content} disabled={!p.notify} onChange={p.onContent}>Pokazuj w powiadomieniu nadawcę i temat</Check>
              {business && <p className="hint">Tryb biurowy jest włączony – dźwięk nowej poczty nie gra (Ustawienia → Wygląd).</p>}
              <Row id="sound-pick" label="Dźwięk nowej wiadomości">
                <select id="sound-pick" value={p.sound} onChange={(e) => { const s = e.target.value as SoundId; p.onSound(s); playSound(s); }}>
                  {SOUNDS.map((s) => <option key={s.id} value={s.id}>{s.label}</option>)}
                </select>
                <button type="button" className="small" disabled={p.sound === "off"} onClick={() => playSound(p.sound)}>Odtwórz</button>
              </Row>
              <div className="modal-actions wrap">
                <button disabled={!p.notify} onClick={() => void test()}>Wyślij próbne powiadomienie</button>
              </div>
              {msg && <p className="hint" role="status">{msg}</p>}
              <p className="hint">
                Powiadomienie pokazuje nadawcę i temat (bez tej opcji tylko informację, że przyszła nowa poczta). Treść wiadomości z ostrzeżeniem nigdy nie jest pokazywana.
                Powiadomienia wymagają programu <code>notify-send</code> w systemie. Wiadomość, która dojdzie do już nieprzeczytanego wątku, nie wywoła powiadomienia.
              </p>
            </Card>
            <Card title="Sprawdzanie poczty i praca w tle">
              <Check checked={p.activeOnly} onChange={p.onActiveOnly}>
                Gdy okno jest otwarte, sprawdzaj pocztę tylko na koncie, na którym pracuję <span className="hint">(w zasobniku sprawdzane są wszystkie konta)</span>
              </Check>
              <Check checked={p.background} onChange={p.onBackground}>Po zamknięciu okna zostaw RustMail w tle (ikona w zasobniku)</Check>
              {p.background && (
                <>
                  <Row id="close-mode" label="Po zamknięciu okna">
                    <select id="close-mode" value={closeMode} onChange={(e) => pickCloseMode(e.target.value)}>
                      <option value="tray">schowaj do zasobnika</option>
                      <option value="taskbar">zminimalizuj do paska zadań</option>
                    </select>
                  </Row>
                  <div className="modal-actions wrap">
                    <button type="button" onClick={() => void api.quitApp()}>Zakończ program całkowicie</button>
                  </div>
                  {closeMode === "tray" && (
                    <p className="hint">Lewy przycisk na ikonie RustMail w zasobniku otwiera okno, a prawy pokazuje menu: „Pokaż RustMail” i „Zakończ całkowicie”. Jeśli ikona w zasobniku nie reaguje, przypięta ikona w pasku zadań też otwiera okno, albo wybierz zminimalizowanie do paska zadań.</p>
                  )}
                  {trayOk === false && closeMode === "tray" && (
                    <p className="hint">Ikona w zasobniku nie jest dostępna w tym środowisku, więc zamknięcie okna zamknie program.</p>
                  )}
                </>
              )}
              <p className="hint">Serwer sam zgłasza nową pocztę, a dla pewności aplikacja sprawdza ją co 5 minut (co minutę, jeśli serwer nie umie zgłaszać) – także gdy aplikacja działa w tle (w zasobniku, po zamknięciu okna).</p>
            </Card>
          </>
        )}
        {tab === "accounts" && (
          <>
            <Card title="Twoje konta">
              <ul className="set-acc">
                {p.imap.map((a) => (
                  <li key={"i" + a.email}>
                    <span className="set-acc-name"><strong>{a.email}</strong> <span className="hint">{a.host}</span></span>
                    <span className="set-acc-act"><button className="small" onClick={() => p.onEditAccount(a.email)}>Serwery i hasło</button>{out("i" + a.email, () => p.onSignOut(a.email))}</span>
                  </li>
                ))}
                {p.imap.length === 0 && <li className="hint">Brak kont.</li>}
              </ul>
              <p className="hint">Usunięcie konta kasuje z tego urządzenia jego hasło i zapisane dane. Wiadomości na serwerze zostają.</p>
            </Card>
            <Card title="Dodaj konto">
              <div className="set-grid">
                <button className="set-tile" onClick={() => p.onOpen("addAccount")}>+ Dodaj konto pocztowe…</button>
              </div>
              <p className="hint">Dowolna poczta z dostępem przez IMAP: WP, O2, Onet, Interia, Gmail, iCloud, firmowa. Serwery znanych dostawców wpisują się same, pozostałe można podać ręcznie.</p>
            </Card>
          </>
        )}
        {tab === "mail" && (
          <>
            <Card title="Ustawienia poczty">
              <div className="set-grid">
                <button className="set-tile" onClick={() => p.onOpen("signature")}>Podpis…</button>
                <button className="set-tile" onClick={() => p.onOpen("senders")}>Listy nadawców…</button>
                <button className="set-tile" onClick={() => p.onOpen("offline")}>Tryb offline…</button>
                <button className="set-tile" onClick={() => p.onOpen("import")}>Import poczty z pliku…</button>
              </div>
              <Check checked={ahead} onChange={(on) => { setAhead(on); setPrefetch(on); }}>
                Pobieraj następną wiadomość z wyprzedzeniem <span className="hint">({IS_ANDROID ? "tylko w sieci bez limitu danych, zwykle Wi‑Fi; " : ""}bez dużych załączników)</span>
              </Check>
            </Card>
            <Card><Rules /></Card>
            <Card><Templates /></Card>
          </>
        )}
        {tab === "contacts" && <Card solo><AddressBook /></Card>}
        {tab === "autoreply" && <Card><AutoReplySettings accounts={p.imap.map((a) => a.email)} /></Card>}
        {tab === "translate" && <Card title="Angielski → polski"><TranslateSettings /></Card>}
        {tab === "weather" && <Card solo><WeatherSettings /></Card>}
        {tab === "spam" && (
          <Card>
            <p className="hint">Automatyczne wykrywanie spamu: tryb działania, silniki, listy złośliwych domen i historia decyzji filtra.</p>
            <div className="modal-actions wrap"><button className="primary" onClick={() => p.onOpen("spam")}>Otwórz ustawienia filtra spamu…</button></div>
          </Card>
        )}
        {tab === "security" && <Card><LockSettings idle={p.lockIdle} onIdle={p.onLockIdle} /></Card>}
        {tab === "pgp" && <Card><PgpSettings accounts={p.imap.map((a) => a.email)} /></Card>}
        {tab === "shortcuts" && <Card><KeyEditor onChanged={p.onKeysChanged} /></Card>}
        {tab === "backup" && <Card><Backup /></Card>}
        {tab === "updates" && (
          <Card>
            <Check checked={p.autoUpdate} onChange={p.onAutoUpdate}>Sprawdzaj aktualizacje automatycznie <span className="hint">(raz dziennie; domyślnie wyłączone)</span></Check>
            {p.version && <p className="hint">Zainstalowana wersja: <b>{p.version}</b></p>}
            <div className="modal-actions wrap">
              <button onClick={p.onCheckUpdate}>Sprawdź aktualizację teraz</button>
              {p.hasPrevious && (confirmRollback ? (
                <button className="warn" onClick={() => { setConfirmRollback(false); p.onRollback(); }}>Na pewno? Kliknij ponownie</button>
              ) : (
                <button onClick={() => setConfirmRollback(true)}>Przywróć poprzednią wersję</button>
              ))}
            </div>
          </Card>
        )}
        {tab === "log" && <Card><LogView /></Card>}
    </>
  );
  const visible = GROUPS.map((g) => ({ ...g, tabs: g.tabs.filter(([id]) => order.some((t) => t.id === id)) })).filter((g) => g.tabs.length > 0);
  if (p.phone) {
    return (
      <div className="modal-back settings-back phone-page" role="dialog" aria-modal="true" aria-label="Ustawienia">
        <div className="modal settings-modal set-phone">
          {menu ? (
            <>
              <header className="set-top">
                <h3>Ustawienia</h3>
                <button className="set-round" onClick={p.onCheckUpdate} aria-label="Sprawdź aktualizacje">
                  <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M21 12a9 9 0 1 1-2.64-6.36M21 3v6h-6" /></svg>
                </button>
                {!IS_ANDROID && (
                  <button className="set-round" onClick={p.onClose} title="Zamknij (Esc)" aria-label="Zamknij ustawienia">
                    <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 6l12 12M18 6 6 18" /></svg>
                  </button>
                )}
              </header>
              <div className="set-menu">
                <input className="set-search" type="search" placeholder="Szukaj w ustawieniach…" aria-label="Szukaj w ustawieniach"
                  value={q} onChange={(e) => setQ(e.target.value)} />
                {visible.length === 0 && <p className="hint set-none">Nic nie znaleziono.</p>}
                {visible.map((g) => (
                  <section key={g.title}>
                    <h4>{g.title}</h4>
                    <div className="set-list">
                      {g.tabs.map(([id, desc]) => {
                        const t = TABS.find((x) => x.id === id) ?? TABS[0];
                        return (
                          <button key={id} onClick={() => { setTab(id); setMenu(false); }}>
                            <TabIcon d={t.icon} />
                            <span className="set-item"><span>{t.label}</span><small>{id === "updates" && p.version ? `Masz wersję ${p.version}` : desc}</small></span>
                            <svg className="set-go" viewBox="0 0 24 24" aria-hidden="true"><path d="M9 6l6 6-6 6" /></svg>
                          </button>
                        );
                      })}
                    </div>
                  </section>
                ))}
              </div>
            </>
          ) : (
            <>
              <header className="set-top sub">
                <button className="set-round" onClick={() => setMenu(true)} aria-label="Wróć do listy ustawień">
                  <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M20 12H5M11 6l-6 6 6 6" /></svg>
                </button>
                <h3>{current.label}</h3>
              </header>
              <div className="settings-body" key={tab}>{content}</div>
            </>
          )}
        </div>
      </div>
    );
  }
  return (
    <div className="modal-back settings-back" role="dialog" aria-modal="true" aria-label="Ustawienia"
      onMouseDown={(e) => { if (e.target === e.currentTarget) p.onClose(); }}>
      <div className="modal settings-modal">
        <header className="set-head">
          <h3>Ustawienia</h3>
          <button className="set-round" onClick={p.onCheckUpdate} title="Sprawdź aktualizacje" aria-label="Sprawdź aktualizacje">
            <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M21 12a9 9 0 1 1-2.64-6.36M21 3v6h-6" /></svg>
          </button>
          <button className="set-close" onClick={p.onClose} title="Zamknij (Esc)" aria-label="Zamknij ustawienia">
            <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 6l12 12M18 6 6 18" /></svg>
          </button>
        </header>
        <div className="settings-cols">
          <nav className="settings-tabs" aria-label="Kategorie ustawień" role="tablist" aria-orientation="vertical" onKeyDown={navKey}>
            <input className="set-search" type="search" placeholder="Szukaj w ustawieniach…" aria-label="Szukaj w ustawieniach"
              value={q} onChange={(e) => setQ(e.target.value)}
              onKeyDown={(e) => {
                // Esc w pustej wyszukiwarce zamyka ustawienia, jak wszędzie indziej.
                if (e.key === "Escape" && !q) return;
                e.stopPropagation();
                if (e.key === "Enter" && order.length) { setTab(order[0].id); }
                if (e.key === "Escape" && q) { e.preventDefault(); e.nativeEvent.preventDefault(); setQ(""); }
              }} />
            {order.length === 0 && <p className="hint set-none">Nic nie znaleziono.</p>}
            {visible.map((g) => (
              <div className="set-group" key={g.title} role="presentation">
                <h4 role="presentation">{g.title}</h4>
                {g.tabs.map(([id]) => {
                  const t = TABS.find((x) => x.id === id) ?? TABS[0];
                  return (
                    <button key={id} id={"set-tab-" + id} role="tab" aria-selected={id === tab} tabIndex={id === tab ? 0 : -1}
                      className={"set-tab" + (id === tab ? " active" : "")} title={t.label} onClick={() => setTab(id)}>
                      <TabIcon d={t.icon} />
                      <span>{t.label}</span>
                    </button>
                  );
                })}
              </div>
            ))}
          </nav>
          <div className="settings-body" role="tabpanel" aria-labelledby={"set-tab-" + tab} key={tab}>
            <h3 className="set-title">{current.label}</h3>
            {content}
          </div>
        </div>
      </div>
    </div>
  );
}
