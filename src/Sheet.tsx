import { useEffect, useRef, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { ActIcon, type ActIconName } from "./ActIcon";

/** Panel akcji: na Androidzie wysuwany od dołu, na komputerze rozwijany pod przyciskiem „Więcej”. Zamyka go stuknięcie obok, „Wstecz” albo wybranie akcji. */
export function Sheet({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => { box.current?.focus(); }, []);
  // Poza oknem wiadomości: jego kontener ogranicza położenie elementów „fixed” (WebKit, starszy WebView).
  return createPortal((
    <div className="modal-back sheet-back" role="dialog" aria-modal="true" aria-label={title}
      onMouseDown={(e) => { if (e.target === e.currentTarget) onClose(); }}
      onKeyDown={(e) => { if (e.key === "Escape") { e.preventDefault(); onClose(); } }}>
      <div className="modal sheet" ref={box} tabIndex={-1} onClick={(e) => {
        const b = (e.target as HTMLElement).closest("button");
        // Akcja z własnym pytaniem (np. blokada nadawcy) zostawia panel, bo pytanie jest jego częścią.
        if (b && !b.closest("[data-keep]")) onClose();
      }}>
        <span className="sheet-grip" aria-hidden="true" />
        {children}
      </div>
    </div>
  ), document.body);
}

export function SheetGroup({ title, children }: { title: string; children: ReactNode }) {
  return <section className="sheet-group"><h4>{title}</h4><div className="sheet-grid">{children}</div></section>;
}

export function SheetAct({ icon, label, onClick, disabled }: { icon: ActIconName; label: string; onClick: (e: React.MouseEvent<HTMLButtonElement>) => void; disabled?: boolean }) {
  return <button className="own-l" disabled={disabled} onClick={onClick}><ActIcon n={icon} /><span className="sheet-l">{label}</span></button>;
}

/** Górny pasek otwartej wiadomości: powrót (gdy lista i wiadomość nie mieszczą się obok siebie), najczęstsze akcje i „Więcej”. */
export function ReaderBar({ onBack, children }: { onBack?: () => void; children?: ReactNode }) {
  return (
    <div className={"rd-top" + (onBack ? "" : " wide")} role="toolbar" aria-label="Akcje na wiadomości">
      {onBack && (
        <>
          <button onClick={onBack} aria-label="Wróć do listy"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M20 12H5M11 6l-6 6 6 6" /></svg></button>
          <span className="grow" />
        </>
      )}
      {children}
    </div>
  );
}

/** Dolny pasek otwartej wiadomości. */
export function ReplyBar({ onReply, onAll, onForward, disabled }: { onReply: () => void; onAll?: () => void; onForward: () => void; disabled?: boolean }) {
  return (
    <div className="rd-bottom" role="toolbar" aria-label="Odpowiedź">
      <button className="primary" title="Odpowiedz nadawcy (r)" disabled={disabled} onClick={onReply}><ActIcon n="reply" /><span>Odpowiedz</span></button>
      {onAll && <button disabled={disabled} title="Odpowiedz wszystkim (a)" onClick={onAll} aria-label="Odpowiedz wszystkim"><ActIcon n="replyAll" /><span>Wszystkim</span></button>}
      <button disabled={disabled} title="Przekaż dalej (f)" onClick={onForward} aria-label="Przekaż dalej"><ActIcon n="forward" /><span>Przekaż</span></button>
    </div>
  );
}

/** Pasek zaznaczonych wiadomości: trzy najczęstsze akcje, reszta w menu. */
export function PickBar({ count, onClear, children, onMore }: { count: number; onClear: () => void; children: ReactNode; onMore: (e: React.MouseEvent<HTMLButtonElement>) => void }) {
  return (
    <div className="rd-top pickbar" role="toolbar" aria-label="Akcje na zaznaczonych">
      <button onClick={onClear} title="Odznacz wszystko (Esc)" aria-label="Odznacz wszystko"><ActIcon n="clear" /></button>
      <strong>{count}</strong>
      <span className="grow" />
      {children}
      <button title="Więcej akcji" aria-label="Więcej akcji" onClick={onMore}><ActIcon n="more" /></button>
    </div>
  );
}
