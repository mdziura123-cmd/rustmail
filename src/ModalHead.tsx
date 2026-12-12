/** Wspólny nagłówek okien: tytuł i krzyżyk zamykania. Z `esc` okno zamyka się też klawiszem Esc
 *  (obsługę Esc dla najwyżej położonego okna ma App – patrz useDialogEsc). */
export function ModalHead({ title, onClose, disabled, esc }: { title: string; onClose?: () => void; disabled?: boolean; esc?: boolean }) {
  return (
    <header className="modal-head">
      <h3>{title}</h3>
      {onClose && (
        <button type="button" className="modal-x" onClick={onClose} disabled={disabled}
          data-esc={esc ? "" : undefined} title={esc ? "Zamknij (Esc)" : "Zamknij"} aria-label="Zamknij okno">
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 6l12 12M18 6 6 18" /></svg>
        </button>
      )}
    </header>
  );
}

/** Esc zamyka najwyżej położone okno, jeśli ma krzyżyk z data-esc. Okna z własną obsługą Esc go nie mają. */
export function closeTopDialogOnEsc(e: KeyboardEvent) {
  if (e.key !== "Escape" || e.defaultPrevented) return;
  const backs = document.querySelectorAll(".modal-back");
  const top = backs[backs.length - 1];
  if (!top) return;
  const x = top.querySelector<HTMLButtonElement>(".modal-x[data-esc]");
  if (!x || x.disabled || x.closest(".modal-back") !== top) return;
  e.preventDefault();
  x.click();
}
