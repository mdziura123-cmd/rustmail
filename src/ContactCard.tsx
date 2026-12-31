// Karta kontaktu po najechaniu na inicjały nadawcy: imię, adres, firma (z domeny) i szybkie akcje.
// Pokazywana przez portal, więc działa także w nagłówku, który sam jest przyciskiem (kliknięcia nie zwijają wiadomości).
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Avatar } from "./Avatar";
import { clientRect, cssZoom } from "./display";
import { companyOf } from "./people";

export function ContactCard({ name, email, size = 36, onWrite, onSearch }: {
  name: string; email: string; size?: number;
  onWrite?: (email: string) => void; onSearch?: (email: string) => void;
}) {
  const [pos, setPos] = useState<{ x: number; y: number } | null>(null);
  const [copied, setCopied] = useState(false);
  const anchor = useRef<HTMLSpanElement>(null);
  const timer = useRef(0);
  const openSoon = () => {
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => {
      const r = anchor.current && clientRect(anchor.current);
      if (r) { const z = cssZoom(); setPos({ x: Math.max(4, Math.min(r.left / z, window.innerWidth / z - 300)), y: r.bottom / z + 6 }); }
    }, 350);
  };
  const closeSoon = () => { window.clearTimeout(timer.current); timer.current = window.setTimeout(() => setPos(null), 200); };
  useEffect(() => () => window.clearTimeout(timer.current), []);
  useEffect(() => {
    if (!pos) return;
    const h = (e: KeyboardEvent) => { if (e.key === "Escape") setPos(null); };
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
  }, [pos]);
  const company = companyOf(email);
  const stop = (e: React.SyntheticEvent) => e.stopPropagation();
  return (
    <span ref={anchor} className="cc-anchor" onMouseEnter={openSoon} onMouseLeave={closeSoon}>
      <Avatar name={name} email={email} size={size} />
      {pos && createPortal(
        <div className="cc-pop" role="dialog" aria-label={"Kontakt: " + (name || email)} style={{ left: pos.x, top: pos.y }}
          onMouseEnter={() => window.clearTimeout(timer.current)} onMouseLeave={closeSoon} onClick={stop} onMouseDown={stop}>
          <div className="cc-top">
            <Avatar name={name} email={email} size={48} />
            <div className="cc-id">
              <strong>{name || email}</strong>
              <span className="cc-mail">{email}</span>
              {company && <span className="cc-company">{company}</span>}
            </div>
          </div>
          <div className="cc-acts">
            {onWrite && <button className="small solid" onClick={() => { setPos(null); onWrite(email); }}>Napisz</button>}
            {onSearch && <button className="small" onClick={() => { setPos(null); onSearch(email); }}>Wszystkie wiadomości</button>}
            <button className="small" onClick={() => { void navigator.clipboard?.writeText(email).then(() => { setCopied(true); window.setTimeout(() => setCopied(false), 1500); }); }}>
              {copied ? "Skopiowano" : "Kopiuj adres"}
            </button>
          </div>
        </div>,
        document.body,
      )}
    </span>
  );
}
