import { useEffect, useState } from "react";
import { api, errText } from "./api";
import type { CacheStatus } from "./types";
import { ModalHead } from "./ModalHead";

interface Props {
  onClose: () => void;
}

export function CacheDialog({ onClose }: Props) {
  const [st, setSt] = useState<CacheStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirmOn, setConfirmOn] = useState(false);

  useEffect(() => {
    api.cacheStatus().then(setSt).catch((e) => setError(errText(e)));
  }, []);

  const run = async (job: () => Promise<CacheStatus>) => {
    setBusy(true);
    setError(null);
    try {
      setSt(await job());
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
      setConfirmOn(false);
    }
  };

  const enable = () =>
    run(() => api.setOfflineEnabled(true));

  return (
    <div className="modal-back" role="dialog" aria-modal="true" aria-label="Tryb offline">
      <div className="modal">
        <ModalHead title="Tryb offline (pamięć lokalna)" onClose={onClose} disabled={busy} esc />
        {!st ? (
          <p className="hint">Wczytywanie…</p>
        ) : !st.available ? (
          <p className="error" role="alert">Nie udało się otworzyć lokalnej bazy danych (sprawdź, czy działa portfel kluczy systemu). Aplikacja działa tylko online.</p>
        ) : (
          <>
            <p className="hint">
              Gdy ta opcja jest włączona, RustMail zapisuje na tym urządzeniu kopie wiadomości, które otwierasz (ostatnie 300: temat,
              uczestnicy, treść; bez załączników i bez obrazów z internetu), oraz ostatnio pokazane listy folderów. Gdy nie ma
              połączenia, możesz je czytać i przeszukiwać. Działa dla wszystkich kont.
            </p>
            <p className="hint warn-text">
              Baza jest <strong>szyfrowana</strong> (SQLCipher), a klucz leży w pęku kluczy systemu (portfel KDE), nie obok
              pliku. Chroni to przed skopiowaniem samego pliku z dysku; nie chroni przed programem uruchomionym na Twoim
              koncie, który może poprosić portfel o klucz. Włącz tylko na komputerze, któremu ufasz. Wyłączenie lub
              wyczyszczenie usuwa wszystkie zapisane wiadomości. Wysyłanie i akcje na poczcie nadal wymagają sieci.
            </p>
            <p className="hint">
              Stan: {st.enabled ? "włączony" : "wyłączony"} · zapisanych wiadomości: {st.mails}
            </p>
            <p className="hint">Plik: <code>{st.dbPath}</code></p>
          </>
        )}
        {error && <p className="error" role="alert">{error}</p>}
        <div className="modal-actions">
          {st?.available && !st.enabled && (
            confirmOn ? (
              <button className="primary" disabled={busy} onClick={() => void enable()}>
                {busy ? "Włączanie…" : "Rozumiem, włącz"}
              </button>
            ) : (
              <button className="primary" disabled={busy} onClick={() => setConfirmOn(true)}>Włącz tryb offline</button>
            )
          )}
          {st?.available && st.enabled && (
            <>
              <button disabled={busy} onClick={() => void run(() => api.clearCache())}>Wyczyść zapisane wątki</button>
              <button disabled={busy} onClick={() => void run(() => api.setOfflineEnabled(false))}>Wyłącz i usuń dane</button>
            </>
          )}
          <button disabled={busy} onClick={onClose}>Zamknij</button>
        </div>
      </div>
    </div>
  );
}
