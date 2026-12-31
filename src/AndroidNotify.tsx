import { useCallback, useEffect, useState } from "react";
import { api, errText } from "./api";
import type { NotifyStatus } from "./types";

/** Ustawienia powiadomień na telefonie: o tym, czy powiadomienie się pokaże i jak zabrzmi, decyduje system Android,
 *  więc pokazujemy jego stan i prowadzimy prosto do właściwego ekranu ustawień. */
export function AndroidNotify({ on, content, onToggle, onContent }: {
  on: boolean; content: boolean; onToggle: (v: boolean) => void; onContent: (v: boolean) => void;
}) {
  const [st, setSt] = useState<NotifyStatus | null>(null);
  const [msg, setMsg] = useState<string | null>(null);
  const refresh = useCallback(() => { api.notifyStatus().then(setSt).catch(() => setSt(null)); }, []);
  // Po powrocie z ustawień Androida albo z okna zgody stan mógł się zmienić.
  useEffect(() => {
    refresh();
    document.addEventListener("visibilitychange", refresh);
    window.addEventListener("focus", refresh);
    return () => { document.removeEventListener("visibilitychange", refresh); window.removeEventListener("focus", refresh); };
  }, [refresh]);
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
