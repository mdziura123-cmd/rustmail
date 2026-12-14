import { useState } from "react";
import type { AuthStatus } from "./types";
import { IS_ANDROID } from "./platform";

interface Props {
  auth: AuthStatus;
  error: string | null;
  busy: boolean;
  onSave: (clientId: string, clientSecret: string) => void;
  onSignIn: () => void;
  onClear: () => void;
}

export function AuthPanel({ auth, error, busy, onSave, onSignIn, onClear }: Props) {
  const [id, setId] = useState("");
  const [secret, setSecret] = useState("");
  return (
    <div className="auth">
      <h2>Połącz konto Gmail</h2>
      {error && <p className="error" role="alert">{error}</p>}
      {!auth.configured ? (
        <>
          <p>
            RustMail łączy się z Gmailem przez Twój własny projekt Google Cloud. Instrukcję krok po kroku
            znajdziesz w pliku <code>docs/GOOGLE_OAUTH.md</code>. Wklej tutaj dane klienta typu „Aplikacja komputerowa”.
          </p>
          <label>
            Identyfikator klienta
            <input value={id} onChange={(e) => setId(e.target.value)} placeholder="….apps.googleusercontent.com" spellCheck={false} />
          </label>
          <label>
            Klucz tajny klienta
            <input type="password" value={secret} onChange={(e) => setSecret(e.target.value)} spellCheck={false} />
          </label>
          <button className="solid" disabled={!id.trim() || !secret.trim()} onClick={() => onSave(id, secret)}>
            Zapisz dane klienta
          </button>
          <p className="hint">Dane zapisujemy w systemowym magazynie haseł (KDE Wallet / GNOME Keyring), nigdy w pliku.</p>
        </>
      ) : (
        <>
          <p>Kliknij przycisk, aby zalogować się przez Google. Otworzy się przeglądarka, a po zalogowaniu wrócisz tutaj. RustMail nie widzi Twojego hasła.</p>
          {IS_ANDROID && <p className="hint">Na telefonie: po zalogowaniu w przeglądarce wróć do RustMail (przyciskiem „Wstecz” lub z listy ostatnich aplikacji) – logowanie dokończy się samo.</p>}
          <button className="solid" disabled={busy} onClick={onSignIn}>
            {busy ? "Czekam na logowanie w przeglądarce…" : "Zaloguj przez Google"}
          </button>
          {!auth.builtin && <button disabled={busy} onClick={onClear}>Zmień dane klienta</button>}
        </>
      )}
    </div>
  );
}
