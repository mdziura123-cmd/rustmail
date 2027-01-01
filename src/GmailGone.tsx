import type { GmailNotice } from "./types";
import { cleanDisplay } from "./util";
import { ModalHead } from "./ModalHead";

/** Jednorazowa informacja po aktualizacji: logowanie przez Google usunięte, co z niewysłanymi wiadomościami. */
export function GmailGone({ notice, onAdd, onClose }: { notice: GmailNotice; onAdd: (email: string) => void; onClose: () => void }) {
  const { accounts, waiting } = notice;
  return (
    <div className="modal-back" role="dialog" aria-modal="true" aria-label="Zmiana obsługi Gmaila">
      <div className="modal">
        <ModalHead title="Logowanie przez Google zostało usunięte" onClose={onClose} esc />
        {accounts.length > 0 && (
          <p>
            Odłączone konta: <strong>{accounts.join(", ")}</strong>. Zapisane dane logowania Google zostały skasowane z tego urządzenia,
            a poczta w Gmailu jest nienaruszona.
          </p>
        )}
        <p>Gmaila możesz dodać z powrotem jak każde inne konto: potrzebne jest „hasło do aplikacji” z ustawień bezpieczeństwa konta Google.</p>
        {waiting.length > 0 && (
          <>
            <p>Niewysłane wiadomości ({waiting.length}) zostały zachowane. Po dodaniu tego samego adresu znajdziesz je w „Do wysłania” i wyślesz ręcznie:</p>
            <ul className="addr-list">
              {waiting.slice(0, 20).map(([to, subject], i) => (
                <li key={i}><span><strong>{cleanDisplay(subject, 80) || "(bez tematu)"}</strong> <span className="hint">do: {cleanDisplay(to, 100)}</span></span></li>
              ))}
            </ul>
          </>
        )}
        <div className="modal-actions">
          {accounts.map((a) => <button key={a} className="primary" onClick={() => onAdd(a)}>Dodaj {a}</button>)}
          <button onClick={onClose}>{waiting.length > 0 ? "Rozumiem, nie pokazuj więcej" : "Rozumiem"}</button>
        </div>
      </div>
    </div>
  );
}
