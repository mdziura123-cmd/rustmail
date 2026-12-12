import { useEffect, useRef, useState } from "react";
import { ActIcon } from "./ActIcon";

/** Szybka odpowiedź pod wiadomością. „Wyślij” przechodzi przez zwykłe okno pisania (podpis, OpenPGP, cofnięcie wysyłki),
 *  które pokazuje odliczanie z „Cofnij”; „Pełne okno” otwiera je z tekstem do dalszej edycji. */
export function QuickReply({ to, canAll, disabled, onSend }: {
  to: string;
  canAll: boolean;
  disabled?: boolean;
  onSend: (text: string, all: boolean, send: boolean) => void;
}) {
  const [text, setText] = useState("");
  const [all, setAll] = useState(false);
  const box = useRef<HTMLTextAreaElement>(null);
  // Pole rośnie razem z tekstem (do 12 linii), potem się przewija.
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = Math.min(el.scrollHeight, 260) + "px";
  }, [text]);
  const go = (send: boolean) => {
    if (send && !text.trim()) return;
    onSend(text.trim(), all, send);
    setText("");
  };
  return (
    <div className="quick-reply">
      <textarea ref={box} rows={2} value={text} disabled={disabled} spellCheck
        placeholder={`Odpowiedz ${to}…`} aria-label="Szybka odpowiedź"
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => { if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) { e.preventDefault(); go(true); } }} />
      <div className="qr-foot">
        {canAll && (
          <label className="qr-all">
            <input type="checkbox" checked={all} onChange={(e) => setAll(e.target.checked)} /> Odpowiedz wszystkim
          </label>
        )}
        <span className="qr-hint">Ctrl+Enter wysyła</span>
        <button className="small" disabled={disabled} onClick={() => go(false)} title="Otwórz w pełnym oknie pisania (załączniki, formatowanie)">Pełne okno</button>
        <button className="small solid primary qr-send" disabled={disabled || !text.trim()} onClick={() => go(true)}>
          <ActIcon n="send" /> Wyślij
        </button>
      </div>
    </div>
  );
}

/** Zwykły tekst z pola szybkiej odpowiedzi jako HTML wiadomości. */
export function quickHtml(text: string): string {
  const esc = text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  return esc.split(/\r?\n/).map((l) => `<div>${l || "<br>"}</div>`).join("");
}
