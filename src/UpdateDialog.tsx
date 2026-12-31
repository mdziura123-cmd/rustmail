import { useEffect, useRef } from "react";
import type { Stage, Updater } from "./useUpdater";
import { IS_ANDROID } from "./platform";
import { ActIcon } from "./ActIcon";

const STEPS: { id: Stage; label: string }[] = [
  { id: "wait", label: "Kończenie bieżących operacji" },
  { id: "prepare", label: "Sprawdzanie podpisu wydania" },
  { id: "download", label: "Pobieranie nowej wersji" },
  { id: "checksum", label: "Sprawdzanie sumy kontrolnej" },
  { id: "install", label: IS_ANDROID ? "Przekazanie do instalatora Androida" : "Instalowanie" },
];

const stroke = { fill: "none", stroke: "currentColor", strokeWidth: 2, strokeLinecap: "round", strokeLinejoin: "round" } as const;

type Kind = "new" | "run" | "ok" | "err";

/** Barwny nagłówek okna: znak RustMail na tle koloru motywu, a w rogu – co się dzieje. */
function Hero({ kind, pct }: { kind: Kind; pct?: number | null }) {
  const r = 46;
  const len = 2 * Math.PI * r;
  return (
    <div className={"upd-hero " + kind} aria-hidden="true">
      <svg className="upd-deco" viewBox="0 0 400 150" preserveAspectRatio="xMidYMid slice" fill="none" stroke="currentColor" strokeWidth="1.5">
        <circle cx="200" cy="75" r="78" /><circle cx="200" cy="75" r="112" /><circle cx="200" cy="75" r="150" /><circle cx="200" cy="75" r="192" />
      </svg>
      <div className="upd-mark">
        {kind === "run" && (
          <svg className={"upd-ring" + (pct === null ? " busy" : "")} viewBox="0 0 100 100" fill="none" strokeWidth="5">
            <circle className="track" cx="50" cy="50" r={r} />
            <circle className="bar" cx="50" cy="50" r={r} strokeLinecap="round" strokeDasharray={len}
              strokeDashoffset={len * (1 - (pct ?? 25) / 100)} transform="rotate(-90 50 50)" />
          </svg>
        )}
        <span className="upd-logo">
          <svg viewBox="0 0 24 24" {...stroke} strokeWidth={1.7}><rect x="3" y="5" width="18" height="14" rx="3" /><path d="M4 8l8 6 8-6" /></svg>
        </span>
        {kind !== "run" && (
          <span className={"upd-corner " + kind}>
            <svg viewBox="0 0 24 24" {...stroke} strokeWidth={3}>
              {kind === "new" && <path d="M12 19V6M6 12l6-6 6 6" />}
              {kind === "ok" && <path d="M5 12.5l4.5 4.5L19 7.5" />}
              {kind === "err" && <path d="M12 6v7M12 18h.01" />}
            </svg>
          </span>
        )}
      </div>
    </div>
  );
}

function Notes({ text }: { text: string }) {
  const lines = text.split("\n").map((l) => l.replace(/^\s*(?:[-*•]|#+)\s*/, "").replace(/\*\*/g, "").trim()).filter(Boolean).slice(0, 12);
  if (lines.length === 0) return null;
  return (
    <section className="upd-notes" aria-label="Co nowego">
      <h4>Co nowego</h4>
      <ul>
        {lines.map((l, i) => (
          <li key={i}><svg viewBox="0 0 24 24" aria-hidden="true" {...stroke} strokeWidth={2.6}><path d="M5 12.5l4.5 4.5L19 7.5" /></svg><span>{l}</span></li>
        ))}
      </ul>
    </section>
  );
}

/** Okno aktualizacji. Od kliknięcia „Zaktualizuj teraz” do zakończenia zasłania całą aplikację,
 *  żeby w trakcie podmiany plików nic się nie zmieniało (klasa modal-back wyłącza też skróty klawiszowe). */
export function UpdateDialog({ u, phone }: { u: Updater; phone: boolean }) {
  const box = useRef<HTMLDivElement>(null);
  const showAsk = u.asking && u.phase === "available";
  const showRun = u.phase === "installing";
  const showReady = u.phase === "ready" && !u.readyHidden;
  const showErr = u.phase === "error" && (u.installFailed || phone);
  // Telefon nie ma belki stanu, więc przebieg ręcznego sprawdzania też jest w oknie.
  const showCheck = phone && u.manual && u.phase === "checking";
  const showNone = phone && u.phase === "uptodate";
  const open = showAsk || showRun || showReady || showErr || showCheck || showNone;
  useEffect(() => { if (open) box.current?.focus(); }, [open, u.phase]);
  if (!open || (!u.info && !showCheck && !showErr)) return null;

  const from = u.info?.current ?? "";
  const to = u.info?.latest ?? "";
  const cur = STEPS.findIndex((s) => s.id === u.stage);
  const close = showAsk ? u.cancelAsk : showErr || showNone ? u.dismiss : null;
  const pct = u.stage === "download" ? u.progress : u.stage === "checksum" || u.stage === "install" ? 100 : null;

  return (
    <div className="modal-back upd-back" role="dialog" aria-modal="true" aria-labelledby="upd-title"
      onMouseDown={(e) => { if (e.target === e.currentTarget) close?.(); }}
      onKeyDown={(e) => { if (e.key === "Escape" && close) { e.preventDefault(); close(); } }}>
      <div className="modal upd-box" ref={box} tabIndex={-1}>
        {showCheck && (
          <>
            <Hero kind="run" pct={null} />
            <div className="upd-body"><h3 id="upd-title">Sprawdzam, czy jest nowa wersja…</h3></div>
          </>
        )}

        {showNone && (
          <>
            <Hero kind="ok" />
            <div className="upd-body">
              <h3 id="upd-title">Masz najnowszą wersję</h3>
              <p className="upd-sub">RustMail {from}</p>
              <div className="upd-actions"><button className="primary" onClick={u.dismiss}>Super</button></div>
            </div>
          </>
        )}

        {showAsk && (
          <>
            <Hero kind="new" />
            <div className="upd-body">
              <h3 id="upd-title">RustMail {to} już jest</h3>
              <p className="upd-sub">Teraz masz wersję {from}</p>
              <Notes text={u.info?.notes ?? ""} />
              <ul className="upd-facts">
                <li><ActIcon n="notspam" /><span>Podpis wydania jest sprawdzany przed instalacją</span></li>
                <li><ActIcon n="clock" /><span>Trwa zwykle minutę–dwie; konta, poczta i szkice zostają</span></li>
              </ul>
              <div className="upd-actions">
                <button className="primary" onClick={() => void u.install()}>Zaktualizuj teraz</button>
                <button onClick={u.cancelAsk}>Później</button>
              </div>
            </div>
          </>
        )}

        {showRun && (
          <>
            <Hero kind="run" pct={pct} />
            <div className="upd-body">
              <h3 id="upd-title">Aktualizuję do {to}</h3>
              <p className="upd-sub" aria-live="polite">
                {STEPS[cur]?.label ?? ""}{u.stage === "download" && u.progress !== null ? ` – ${u.progress}%` : "…"}
              </p>
              <ol className="upd-dots" aria-label="Etapy aktualizacji">
                {STEPS.map((s, i) => <li key={s.id} className={i < cur ? "done" : i === cur ? "now" : ""} title={s.label} aria-current={i === cur ? "step" : undefined} />)}
              </ol>
              <p className="hint">{IS_ANDROID
                ? "Nie zamykaj aplikacji. Na końcu Android zapyta, czy zainstalować aktualizację."
                : "Nie zamykaj aplikacji. Po zakończeniu poprosimy o ponowne uruchomienie."}</p>
            </div>
          </>
        )}

        {showReady && IS_ANDROID && (
          <>
            <Hero kind="ok" />
            <div className="upd-body">
              <h3 id="upd-title">Jeszcze jedno stuknięcie</h3>
              <p className="upd-sub">Wersja {to} jest pobrana i sprawdzona</p>
              <p className="hint">
                W oknie Androida stuknij „Zaktualizuj” (lub „Zainstaluj”). RustMail zamknie się na chwilę i wróci już w nowej
                wersji. Jeśli okno się nie pojawiło, stuknij „Zainstaluj ponownie”.
              </p>
              <div className="upd-actions">
                <button className="primary" onClick={() => void u.install()}>Zainstaluj ponownie</button>
                <button onClick={u.later}>Zamknij</button>
              </div>
            </div>
          </>
        )}

        {showReady && !IS_ANDROID && (
          <>
            <Hero kind="ok" />
            <div className="upd-body">
              <h3 id="upd-title">Wersja {to} jest gotowa</h3>
              <p className="upd-sub">Uruchom RustMail ponownie, żeby na nią przejść</p>
              <p className="hint">Poprzednia wersja jest zachowana – w razie problemów przywrócisz ją w Ustawieniach.</p>
              <div className="upd-actions">
                <button className="primary" disabled={u.restarting} onClick={() => void u.restart()}>
                  {u.restarting ? "Uruchamianie…" : "Uruchom ponownie teraz"}
                </button>
                <button disabled={u.restarting} onClick={u.later}>Później</button>
              </div>
            </div>
          </>
        )}

        {showErr && (
          <>
            <Hero kind="err" />
            <div className="upd-body">
              <h3 id="upd-title">{u.installFailed ? "Aktualizacja się nie udała" : "Nie udało się sprawdzić"}</h3>
              <p className="error" role="alert">{u.error}</p>
              <p className="hint">Obecna wersja{from ? ` (${from})` : ""} działa dalej bez zmian.</p>
              <div className="upd-actions">
                <button className="primary" onClick={() => void (u.installFailed ? u.install() : u.check(true))}>Spróbuj ponownie</button>
                <button onClick={u.dismiss}>Zamknij</button>
              </div>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
