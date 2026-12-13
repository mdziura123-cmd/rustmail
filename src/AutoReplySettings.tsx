import { useEffect, useState } from "react";
import { api, errText } from "./api";

export interface AutoReplyCfg {
  enabled: boolean;
  fromMs: number | null;
  untilMs: number | null;
  subject: string;
  body: string;
  accounts: string[];
}

const pad = (n: number) => String(n).padStart(2, "0");
const toInput = (ms: number | null) => {
  if (ms === null) return "";
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
};
/** Data z pola na początek (00:00) albo koniec dnia (23:59:59) w strefie użytkownika. */
const fromInput = (v: string, end: boolean): number | null => {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(v)) return null;
  const [y, m, d] = v.split("-").map(Number);
  return end ? new Date(y, m - 1, d, 23, 59, 59).getTime() : new Date(y, m - 1, d, 0, 0, 0).getTime();
};

/** Ustawienia autoodpowiedzi („jestem na urlopie”). Działa, gdy RustMail jest uruchomiony – także w tle. */
export function AutoReplySettings({ accounts }: { accounts: string[] }) {
  const [cfg, setCfg] = useState<AutoReplyCfg | null>(null);
  const [msg, setMsg] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    api.autoreplyGet().then(setCfg).catch((e) => setMsg(errText(e)));
  }, []);
  if (!cfg) return <p className="hint">{msg ?? "Wczytywanie…"}</p>;
  const set = (p: Partial<AutoReplyCfg>) => { setCfg({ ...cfg, ...p }); setMsg(null); };
  const all = cfg.accounts.length === 0;
  const has = (a: string) => all || cfg.accounts.some((x) => x.toLowerCase() === a.toLowerCase());
  const toggleAcc = (a: string, on: boolean) => {
    const cur = all ? accounts : cfg.accounts;
    const next = on ? [...cur.filter((x) => x !== a), a] : cur.filter((x) => x.toLowerCase() !== a.toLowerCase());
    set({ accounts: next.length === accounts.length ? [] : next });
  };
  const save = async () => {
    if (cfg.enabled && !cfg.body.trim()) { setMsg("Wpisz treść autoodpowiedzi."); return; }
    if (cfg.enabled && !all && cfg.accounts.length === 0) { setMsg("Wybierz co najmniej jedno konto."); return; }
    setBusy(true);
    try {
      await api.autoreplySet(cfg);
      setMsg(cfg.enabled ? "Zapisano – autoodpowiedź jest włączona." : "Zapisano – autoodpowiedź jest wyłączona.");
    } catch (e) { setMsg(errText(e)); } finally { setBusy(false); }
  };
  return (
    <div className="autoreply">
      <label className="set-check">
        <input type="checkbox" checked={cfg.enabled} onChange={(e) => set({ enabled: e.target.checked })} />
        <span>Wysyłaj automatyczną odpowiedź na nowe wiadomości</span>
      </label>
      <div className="ar-dates">
        <label>Od dnia<input type="date" value={toInput(cfg.fromMs)} onChange={(e) => set({ fromMs: fromInput(e.target.value, false) })} /></label>
        <label>Do dnia (włącznie)<input type="date" value={toInput(cfg.untilMs)} onChange={(e) => set({ untilMs: fromInput(e.target.value, true) })} /></label>
      </div>
      <label className="ar-field">Temat <span className="hint">(puste = „Re: temat wiadomości”)</span>
        <input type="text" value={cfg.subject} maxLength={300} placeholder="np. Jestem na urlopie" onChange={(e) => set({ subject: e.target.value })} />
      </label>
      <label className="ar-field">Treść
        <textarea rows={6} value={cfg.body} maxLength={5000}
          placeholder={"Dzień dobry,\njestem na urlopie do 5 stycznia i nie mam dostępu do poczty.\nW pilnych sprawach proszę o kontakt z …"}
          onChange={(e) => set({ body: e.target.value })} />
      </label>
      {accounts.length > 1 && (
        <fieldset className="ar-accs">
          <legend>Konta</legend>
          {accounts.map((a) => (
            <label key={a} className="set-check"><input type="checkbox" checked={has(a)} onChange={(e) => toggleAcc(a, e.target.checked)} /><span>{a}</span></label>
          ))}
        </fieldset>
      )}
      <div className="modal-actions wrap"><button className="primary" disabled={busy} onClick={() => void save()}>Zapisz</button></div>
      {msg && <p className="hint" role="status">{msg}</p>}
      <p className="hint">
        Odpowiedź idzie najwyżej raz na 4 dni do tego samego nadawcy i nigdy do list mailingowych, newsletterów, adresów „no-reply”,
        innych autoodpowiedzi ani wiadomości z ostrzeżeniem lub przeniesionych do Spamu. Działa, gdy RustMail jest uruchomiony
        (także w tle, w zasobniku) – po wyłączeniu komputera nikt nie dostanie odpowiedzi.
      </p>
    </div>
  );
}
