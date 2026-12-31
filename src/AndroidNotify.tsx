import { useCallback, useEffect, useState } from "react";
import { api, errText } from "./api";
import { fmtDate } from "./util";
import type { BgMode, NotifyStatus } from "./types";

/** Stan w Androidzie; odświeża się po powrocie z ustawień systemu albo z okna zgody. */
function useStatus(): NotifyStatus | null {
  const [st, setSt] = useState<NotifyStatus | null>(null);
  const refresh = useCallback(() => { api.notifyStatus().then(setSt).catch(() => setSt(null)); }, []);
  useEffect(() => {
    refresh();
    document.addEventListener("visibilitychange", refresh);
    window.addEventListener("focus", refresh);
    return () => { document.removeEventListener("visibilitychange", refresh); window.removeEventListener("focus", refresh); };
  }, [refresh]);
  return st;
}

/** Ustawienia powiadomień na telefonie: o tym, czy powiadomienie się pokaże i jak zabrzmi, decyduje system Android,
 *  więc pokazujemy jego stan i prowadzimy prosto do właściwego ekranu ustawień. */
export function AndroidNotify({ on, content, onToggle, onContent }: {
  on: boolean; content: boolean; onToggle: (v: boolean) => void; onContent: (v: boolean) => void;
}) {
  const st = useStatus();
  const [msg, setMsg] = useState<string | null>(null);
  const run = (f: Promise<void>, ok?: string) => { setMsg(null); f.then(() => { if (ok) setMsg(ok); }).catch((e) => setMsg(errText(e))); };
  const toggle = (v: boolean) => {
    onToggle(v);
    if (v && st && !st.allowed) run(api.notifyAsk());
  };
  const blocked = on && st !== null && (!st.allowed || !st.channel);
  return (
    <>
      <label className="set-check"><input type="checkbox" checked={on} onChange={(e) => toggle(e.target.checked)} /><span>Powiadomienia o nowych wiadomościach</span></label>
      <label className={"set-check" + (on ? "" : " off")}><input type="checkbox" checked={content} disabled={!on} onChange={(e) => onContent(e.target.checked)} /><span>Pokazuj nadawcę i temat</span></label>
      {blocked && (
        <div className="notify-warn" role="alert">
          <p>{st.allowed ? "Kategoria „Nowa poczta” jest wyłączona w ustawieniach Androida, więc powiadomienia się nie pokażą." : "Android blokuje powiadomienia RustMail."}</p>
          <button type="button" className="primary" onClick={() => run(st.allowed ? api.notifySettings() : api.notifyAsk())}>{st.allowed ? "Otwórz ustawienia" : "Zezwól na powiadomienia"}</button>
        </div>
      )}
      <div className="notify-acts">
        <button type="button" className="set-tile" onClick={() => run(api.notifySettings())}>Dźwięk, wibracje i ekran blokady…</button>
        <button type="button" className="set-tile" disabled={!on || blocked} onClick={() => run(api.testNotification(), "Wysłano. Rozwiń pasek powiadomień, żeby je zobaczyć.")}>Wyślij próbne powiadomienie</button>
      </div>
      {msg && <p className="hint" role="status">{msg}</p>}
      <p className="hint">Dźwięk i wibracje ustawia się w Androidzie. Bez nadawcy i tematu zobaczysz tylko, że przyszła nowa poczta. Wiadomości z ostrzeżeniem nigdy nie pokazują treści.</p>
    </>
  );
}

const MODES: { id: BgMode; label: string; desc: string }[] = [
  { id: "instant", label: "Powiadamiaj od razu", desc: "Stałe połączenie z serwerem. Android pokazuje wtedy ciche powiadomienie „RustMail czeka na nową pocztę”; zużywa najwięcej baterii. Gmail jest sprawdzany co ok. 10 minut." },
  { id: "periodic", label: "Sprawdzaj co ok. 15 minut", desc: "Bez stałego powiadomienia. Android może opóźnić sprawdzenie, gdy telefon leży nieużywany." },
  { id: "hourly", label: "Sprawdzaj co ok. godzinę", desc: "Najlżejsze dla baterii spośród trybów z powiadomieniami." },
  { id: "off", label: "Nie sprawdzaj", desc: "Nową pocztę zobaczysz po otwarciu aplikacji." },
];

/** Praca w tle na telefonie: tryb, wyjątek od oszczędzania baterii i wynik ostatniego sprawdzenia. */
export function AndroidBackground({ mode, notify, onMode }: { mode: BgMode; notify: boolean; onMode: (m: BgMode) => void }) {
  const st = useStatus();
  const [msg, setMsg] = useState<string | null>(null);
  const open = (what: "battery" | "autostart") => { setMsg(null); api.bgOpen(what).catch((e) => setMsg(errText(e))); };
  const active = notify && mode !== "off";
  return (
    <>
      <div className="bg-modes" role="radiogroup" aria-label="Sprawdzanie poczty w tle">
        {MODES.map((m) => (
          <label key={m.id} className={"set-check" + (notify ? "" : " off")}>
            <input type="radio" name="bgmode" checked={mode === m.id} disabled={!notify} onChange={() => onMode(m.id)} />
            <span>{m.label}<span className="hint bg-desc">{m.desc}</span></span>
          </label>
        ))}
      </div>
      {!notify && <p className="hint">Najpierw włącz powiadomienia o nowych wiadomościach.</p>}
      {active && st && !st.battery && (
        <div className="notify-warn" role="alert">
          <p>Android oszczędza baterię i może usypiać RustMail. Zezwól na pracę bez ograniczeń, żeby poczta przychodziła na czas.</p>
          <button type="button" className="primary" onClick={() => open("battery")}>Zezwól na pracę w tle</button>
        </div>
      )}
      {active && st?.maker && (
        <div className="notify-acts">
          <button type="button" className="set-tile" onClick={() => open("autostart")}>{st.maker === "huawei" ? "Uruchamianie aplikacji…" : "Autostart…"}</button>
          <p className="hint">{st.maker === "huawei"
            ? "Na urządzeniach Huawei znajdź RustMail na liście, wyłącz zarządzanie automatyczne i zostaw włączone wszystkie trzy przełączniki. Bez tego system zamyka aplikację w tle."
            : "Na telefonach Xiaomi i Poco włącz też autostart, żeby sprawdzanie ruszało po ponownym uruchomieniu telefonu."}</p>
        </div>
      )}
      {active && st !== null && st.lastAt > 0 && (
        <p className={st.lastError ? "error" : "hint"} role="status">Ostatnie sprawdzenie w tle: {fmtDate(st.lastAt)}{st.lastError ? ` – ${st.lastError}` : ""}</p>
      )}
      {msg && <p className="hint" role="status">{msg}</p>}
      {active && <p className="hint">Gdy w telefonie włączysz oszczędzanie baterii albo zostanie najwyżej 15%, poczta jest sprawdzana co ok. godzinę, bez stałego połączenia.</p>}
      <p className="hint">Przypomnienia z kalendarza przychodzą zawsze, bez względu na ten wybór. W tle nie działają filtr spamu, reguły, autoodpowiedź ani zaplanowana wysyłka – wykonają się po otwarciu aplikacji.</p>
    </>
  );
}
