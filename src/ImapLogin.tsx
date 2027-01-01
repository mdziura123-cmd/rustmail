import { useEffect, useRef, useState } from "react";
import { api, errText } from "./api";
import type { ImapAccount, MailServers, Security } from "./types";
import { ModalHead } from "./ModalHead";

interface Props {
  /** Adres istniejącego konta: zmiana serwerów lub hasła zamiast dodawania. */
  account?: string;
  initialEmail?: string;
  onClose: () => void;
  onAdded: (a: ImapAccount) => void;
}

const EMPTY: MailServers = { host: "", port: 993, sec: "tls", user: "", smtpHost: "", smtpPort: 465, smtpSec: "tls" };
const PORTS: Record<"imap" | "smtp", Record<Security, number>> = { imap: { tls: 993, starttls: 143 }, smtp: { tls: 465, starttls: 587 } };
const validEmail = (v: string) => /^[^\s@<>]+@[^\s@<>]+\.[^\s@<>]+$/.test(v.trim());

/** Dodawanie dowolnego konta pocztowego (IMAP do odbierania, SMTP do wysyłania) i zmiana jego ustawień. */
export function ImapLogin({ account, initialEmail, onClose, onAdded }: Props) {
  const [email, setEmail] = useState(account ?? initialEmail ?? "");
  const [pass, setPass] = useState("");
  const [net, setNet] = useState<MailServers>(EMPTY);
  const [manual, setManual] = useState(Boolean(account));
  const [hint, setHint] = useState<string | null>(null);
  const [blocked, setBlocked] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  // Serwery wpisane ręcznie nie są nadpisywane podpowiedzią dla innej domeny.
  const touched = useRef(false);

  useEffect(() => {
    if (!account) return;
    api.imapSettings(account).then(setNet).catch((e) => setErr(errText(e)));
  }, [account]);
  // Znani dostawcy: serwery i wskazówka od razu po wpisaniu adresu (bez łączenia się z czymkolwiek).
  useEffect(() => {
    if (!validEmail(email)) { setHint(null); setBlocked(null); return; }
    let live = true;
    const t = window.setTimeout(() => {
      api.imapPreset(email.trim()).then((p) => {
        if (!live) return;
        setHint(p.hint); setBlocked(p.blocked);
        if (!account && !touched.current) setNet(p.settings ?? EMPTY);
      }).catch(() => undefined);
    }, 250);
    return () => { live = false; window.clearTimeout(t); };
  }, [email, account]);

  const set = (p: Partial<MailServers>) => { touched.current = true; setNet((n) => ({ ...n, ...p })); };
  const ready = validEmail(email) && (Boolean(account) || Boolean(pass)) && !blocked;

  const detect = async (): Promise<MailServers | null> => {
    setBusy("Szukam serwerów…");
    try {
      const s = await api.imapDetect(email.trim());
      setNet(s);
      if (!s.smtpHost) setManual(true);
      return s;
    } catch (e) { setManual(true); setErr(errText(e)); return null; }
  };
  const login = async (receiveOnly: boolean) => {
    setErr(null);
    let s: MailServers | null = net;
    try {
      if (!net.host.trim()) s = await detect();
      if (!s) return;
      setBusy("Sprawdzam połączenie…");
      onAdded(await api.imapLogin(email.trim(), pass, s, receiveOnly));
    } catch (e) { setErr(errText(e)); }
    finally { setBusy(null); }
  };

  const server = (kind: "imap" | "smtp", title: string, host: string, port: number, sec: Security, put: (h: string, p: number, s: Security) => void) => (
    <fieldset className="srv">
      <legend>{title}</legend>
      <label className="srv-host">Serwer
        <input value={host} placeholder={kind + ".twojadomena.pl"} spellCheck={false} autoCapitalize="none" autoComplete="off" onChange={(e) => put(e.target.value, port, sec)} />
      </label>
      <label>Szyfrowanie
        <select value={sec} onChange={(e) => {
          const v = e.target.value as Security;
          put(host, port === PORTS[kind][sec] ? PORTS[kind][v] : port, v);
        }}>
          <option value="tls">SSL/TLS</option>
          <option value="starttls">STARTTLS</option>
        </select>
      </label>
      <label>Port
        <input type="number" min={1} max={65535} value={port || ""} onChange={(e) => put(host, Math.min(65535, Math.max(0, Math.round(Number(e.target.value)) || 0)), sec)} />
      </label>
    </fieldset>
  );

  return (
    <div className="modal-back" role="dialog" aria-modal="true" aria-label={account ? "Ustawienia konta" : "Dodaj konto"}>
      <form className="modal" onSubmit={(e) => { e.preventDefault(); if (!busy && ready) void login(false); }}>
        <ModalHead title={account ? "Ustawienia konta" : "Dodaj konto pocztowe"} onClose={onClose} disabled={busy !== null} esc />
        <div className="imap-login">
          <label>Adres e-mail<input type="email" value={email} disabled={Boolean(account)} autoFocus={!account} onChange={(e) => setEmail(e.target.value)} placeholder="ty@twojadomena.pl" autoCapitalize="none" autoComplete="off" spellCheck={false} /></label>
          <label>Hasło<input type="password" value={pass} onChange={(e) => setPass(e.target.value)} placeholder={account ? "bez zmian" : ""} autoComplete="off" /></label>
          {blocked ? <p className="error" role="alert">{blocked}</p> : hint && <p className="note">{hint}</p>}
          <button type="button" className="linklike plain srv-toggle" aria-expanded={manual} onClick={() => setManual((v) => !v)}>
            {manual ? "Ukryj ustawienia serwerów" : "Ustaw serwery ręcznie"}
          </button>
          {manual && (
            <>
              {server("imap", "Odbieranie (IMAP)", net.host, net.port, net.sec, (host, port, sec) => set({ host, port, sec }))}
              {server("smtp", "Wysyłanie (SMTP)", net.smtpHost, net.smtpPort, net.smtpSec, (smtpHost, smtpPort, smtpSec) => set({ smtpHost, smtpPort, smtpSec }))}
              <label>Login (jeśli inny niż adres e-mail)<input value={net.user} onChange={(e) => set({ user: e.target.value })} placeholder={email} autoCapitalize="none" autoComplete="off" spellCheck={false} /></label>
              <div><button type="button" className="small" disabled={busy !== null || !validEmail(email) || Boolean(blocked)} onClick={() => { setErr(null); touched.current = false; void detect().finally(() => setBusy(null)); }}>Wykryj serwery</button></div>
            </>
          )}
        </div>
        {err && <p className="error" role="alert">{err}</p>}
        {err?.startsWith("Wysyłanie (SMTP)") && !busy && (
          <p><button type="button" className="small" onClick={() => void login(true)}>Zapisz mimo to – tylko odbieranie poczty</button></p>
        )}
        <p className="hint">Połączenie jest zawsze szyfrowane i ze sprawdzonym certyfikatem. Hasło zostaje na tym urządzeniu, w systemowym sejfie haseł.</p>
        <div className="modal-actions">
          <button className="primary" type="submit" disabled={busy !== null || !ready}>{busy ?? (account ? "Zapisz" : "Dodaj konto")}</button>
          <button type="button" disabled={busy !== null} onClick={onClose}>Anuluj</button>
        </div>
      </form>
    </div>
  );
}
