import { useState } from "react";
import { api, errText } from "./api";
import { ModalHead } from "./ModalHead";
import { buildSignature, EMPTY_SIG, type SigFields } from "./sigBuilder";

interface Props {
  /** Podpis domyślny (dla kont bez własnego). */
  initial: string;
  accounts: { id: string; label: string }[];
  /** Podpisy własne kont (klucz: „gmail” albo „imap:adres”). */
  values: Record<string, string>;
  onClose: () => void;
  /** `id` = null oznacza podpis domyślny; `text` = null oznacza powrót konta do podpisu domyślnego. */
  onSaved: (id: string | null, text: string | null) => void;
}

export function SignatureDialog({ initial, accounts, values, onClose, onSaved }: Props) {
  const [sel, setSel] = useState("");
  const [text, setText] = useState(initial);
  const [useDefault, setUseDefault] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [wizard, setWizard] = useState(false);
  const [f, setF] = useState<SigFields>(EMPTY_SIG);
  const field = (k: keyof SigFields, label: string, ph: string) => (
    <label className="sig-field">{label}<input type="text" value={f[k]} placeholder={ph} maxLength={120} onChange={(e) => setF({ ...f, [k]: e.target.value })} /></label>
  );

  const pick = (id: string) => {
    setSel(id);
    setError(null);
    if (id === "") { setText(initial); setUseDefault(false); }
    else { setText(values[id] ?? ""); setUseDefault(values[id] === undefined); }
  };

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      if (sel === "") {
        await api.setSignature(text);
        onSaved(null, text.trim());
      } else if (useDefault) {
        await api.setSignatureFor(sel, null);
        onSaved(sel, null);
      } else {
        await api.setSignatureFor(sel, text);
        onSaved(sel, text.trim());
      }
    } catch (e) {
      setError(errText(e));
      setBusy(false);
    }
  };

  return (
    <div className="modal-back" role="dialog" aria-modal="true" aria-label="Podpis wiadomości">
      <div className="modal">
        <ModalHead title="Podpis wiadomości" onClose={onClose} disabled={busy} esc />
        <p className="hint">
          Podpis jest zapisany tylko na tym komputerze i dodawany do nowych wiadomości oraz odpowiedzi (zwykły tekst).
          Nie jest synchronizowany z podpisem ustawionym w Gmailu. Każde konto może mieć własny podpis; konta bez własnego używają domyślnego.
        </p>
        <label className="check sound-row">
          <span>Dla konta</span>
          <select value={sel} disabled={busy} onChange={(e) => pick(e.target.value)}>
            <option value="">Domyślny</option>
            {accounts.map((a) => <option key={a.id} value={a.id}>{a.label}</option>)}
          </select>
        </label>
        {sel !== "" && (
          <label className="check">
            <input type="checkbox" checked={useDefault} disabled={busy} onChange={(e) => setUseDefault(e.target.checked)} />
            Użyj podpisu domyślnego
          </label>
        )}
        {!useDefault && (
          <div className="sig-wizard">
            <button type="button" className="linklike plain" aria-expanded={wizard} onClick={() => setWizard((w) => !w)}>
              {wizard ? "Ukryj kreator stopki firmowej" : "Kreator stopki firmowej…"}
            </button>
            {wizard && (
              <>
                <div className="sig-grid">
                  {field("name", "Imię i nazwisko", "Jan Kowalski")}
                  {field("title", "Stanowisko", "Kierownik sprzedaży")}
                  {field("company", "Firma", "Firma Sp. z o.o.")}
                  {field("phone", "Telefon", "22 123 45 67")}
                  {field("mobile", "Komórka", "600 100 200")}
                  {field("email", "E-mail", "jan@firma.pl")}
                  {field("web", "Strona", "www.firma.pl")}
                  {field("address", "Adres", "ul. Prosta 1, 00-001 Warszawa")}
                </div>
                <pre className="sig-preview" aria-label="Podgląd stopki">{buildSignature(f) || "Wypełnij pola, aby zobaczyć podgląd."}</pre>
                <div className="modal-actions"><button type="button" disabled={!buildSignature(f)} onClick={() => { setText(buildSignature(f)); setWizard(false); }}>Wstaw do podpisu</button></div>
              </>
            )}
          </div>
        )}
        <textarea value={text} maxLength={2000} rows={6} disabled={useDefault} onChange={(e) => setText(e.target.value)} aria-label="Treść podpisu" />
        {error && <p className="error" role="alert">{error}</p>}
        <div className="modal-actions">
          <button className="primary" disabled={busy} onClick={() => void save()}>{busy ? "Zapisywanie…" : "Zapisz"}</button>
          <button disabled={busy} onClick={onClose}>Anuluj</button>
        </div>
      </div>
    </div>
  );
}
