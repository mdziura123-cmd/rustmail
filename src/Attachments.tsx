import { useState } from "react";
import { api, errText, type PdfPreview } from "./api";
import { ModalHead } from "./ModalHead";
import { riskyFile } from "./linkCheck";
import type { Attachment, MessageView, SavedFile } from "./types";
import { fmtSize } from "./util";
import { isIcsAttachment, parseIcs, toCalEvent, type IcsEvent } from "./ics";

function ScanResult({ r }: { r: SavedFile }) {
  const scan =
    r.scan === "clean" ? "Sprawdzono antywirusem ClamAV: nie wykryto zagrożeń."
    : r.scan === "unavailable" ? "" // bez ClamAV nic nie pokazujemy – użytkownik nie korzysta ze skanowania
    : r.scan === "failed" ? `Skanowanie antywirusowe nie powiodło się (${r.scanDetail}). Plik nie został sprawdzony.`
    : "";
  return (
    <span className="scan-result">
      {r.scan === "infected" ? (
        <span className="warn-line">
          Zablokowano: antywirus wykrył zagrożenie ({r.scanDetail}). Plik NIE został zapisany na dysku.
        </span>
      ) : (
        <>
          <span className="ok-line">Zapisano: {r.path}</span>
          {scan && <span className={r.scan === "clean" ? "ok-line" : "warn-line"}>{scan}</span>}
        </>
      )}
      {r.typeWarning && <span className="warn-line">⚠ {r.typeWarning}</span>}
    </span>
  );
}

type Downloader = (a: Attachment) => Promise<SavedFile>;
type Previewer = (a: Attachment) => Promise<{ dataUrl: string }>;
type IcsReader = (a: Attachment) => Promise<string>;
type PdfReader = (a: Attachment) => Promise<PdfPreview>;

const isPdf = (a: Attachment) => /\.pdf$/i.test(a.name) || /^application\/pdf\b/i.test(a.mime);

/** Okno podglądu PDF: strony jedna pod drugą, powiększanie, zamykanie Esc. */
function PdfViewer({ name, pv, onClose }: { name: string; pv: PdfPreview; onClose: () => void }) {
  const [zoom, setZoom] = useState(1);
  return (
    <div className="modal-back pdf-back" role="dialog" aria-modal="true" aria-label={"Podgląd: " + name}
      onMouseDown={(e) => { if (e.target === e.currentTarget) onClose(); }}>
      <div className="modal pdf-modal">
        <header className="pdf-head">
          <ModalHead title={name} onClose={onClose} esc />
          <div className="pdf-tools">
            <span className="hint">Strony: {pv.pages.length}{pv.more ? "+ (pokazano pierwsze)" : ""}</span>
            <button className="small" disabled={zoom <= 0.6} onClick={() => setZoom((z) => Math.max(0.6, +(z - 0.2).toFixed(1)))} aria-label="Pomniejsz">−</button>
            <span className="font-pct">{Math.round(zoom * 100)}%</span>
            <button className="small" disabled={zoom >= 2} onClick={() => setZoom((z) => Math.min(2, +(z + 0.2).toFixed(1)))} aria-label="Powiększ">+</button>
          </div>
        </header>
        <div className="pdf-pages">
          {pv.pages.map((src, i) => (
            <img key={i} src={src} alt={`Strona ${i + 1}`} style={{ width: `${zoom * 100}%` }} />
          ))}
          {pv.more && <p className="hint">Podgląd pokazuje pierwsze strony. Całość zobaczysz po pobraniu pliku.</p>}
        </div>
      </div>
    </div>
  );
}

/** Zaproszenie z pliku .ics: pokazuje datę i godzinę, „Dodaj do kalendarza” zapisuje je w lokalnym kalendarzu. */
function IcsInvite({ m, a, read }: { m: MessageView; a: Attachment; read?: IcsReader }) {
  const [events, setEvents] = useState<IcsEvent[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [added, setAdded] = useState<Set<number>>(() => new Set());
  const load = async () => {
    if (!a.id) return;
    setBusy(true); setNote(null);
    try {
      const text = await (read ? read(a) : api.icsGmail(m.id, a.id));
      const ev = parseIcs(text);
      if (ev.length === 0) setNote("W pliku nie ma żadnego wydarzenia.");
      setEvents(ev.slice(0, 10));
    } catch (e) { setNote(errText(e)); } finally { setBusy(false); }
  };
  const add = async (i: number, e: IcsEvent) => {
    setBusy(true); setNote(null);
    try {
      await api.calSave(toCalEvent(e));
      setAdded((s) => new Set(s).add(i));
      setNote("Dodano do kalendarza (przypomnienie 15 minut wcześniej).");
    } catch (err) { setNote(errText(err)); } finally { setBusy(false); }
  };
  if (!events) {
    return <button className="small ics-btn" disabled={busy || !a.id} onClick={() => void load()}>{busy ? "Odczytywanie…" : "Dodaj do kalendarza…"}</button>;
  }
  return (
    <div className="ics-box">
      {events.map((e, i) => (
        <div key={i} className={"ics-ev" + (e.cancelled ? " cancelled" : "")}>
          <strong>{e.title}</strong>
          <span>{fmtRange(e)}{e.repeat !== "none" ? " · powtarza się" : ""}</span>
          {e.location && <span className="hint">{e.location}</span>}
          {e.cancelled ? <span className="badge-danger">Wydarzenie odwołane</span> : (
            <button className="small solid" disabled={busy || added.has(i)} onClick={() => void add(i, e)}>{added.has(i) ? "Dodano ✓" : "Dodaj do kalendarza"}</button>
          )}
        </div>
      ))}
      {note && <span className="hint" role="status">{note}</span>}
    </div>
  );
}

function fmtRange(e: IcsEvent): string {
  const d = (ms: number) => new Date(ms).toLocaleDateString("pl-PL", { weekday: "short", day: "numeric", month: "long", year: "numeric" });
  const t = (ms: number) => new Date(ms).toLocaleTimeString("pl-PL", { hour: "2-digit", minute: "2-digit" });
  if (e.allDay) {
    const same = new Date(e.startMs).toDateString() === new Date(e.endMs).toDateString();
    return same ? d(e.startMs) + " (cały dzień)" : `${d(e.startMs)} – ${d(e.endMs)}`;
  }
  const same = new Date(e.startMs).toDateString() === new Date(e.endMs).toDateString();
  return same ? `${d(e.startMs)}, ${t(e.startMs)}–${t(e.endMs)}` : `${d(e.startMs)} ${t(e.startMs)} – ${d(e.endMs)} ${t(e.endMs)}`;
}

const isImage = (name: string) => /\.(png|jpe?g|gif)$/i.test(name);

function Row({ m, a, strict, dl, pv, ics, pdf }: { m: MessageView; a: Attachment; strict: boolean; dl?: Downloader; pv?: Previewer; ics?: IcsReader; pdf?: PdfReader }) {
  const risky = riskyFile(a.name);
  const needsConfirm = risky || strict;
  const [confirm, setConfirm] = useState(false);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<SavedFile | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [img, setImg] = useState<string | null>(null);
  const [pdfView, setPdfView] = useState<PdfPreview | null>(null);
  const openPdf = async () => {
    if (!a.id) return;
    setBusy(true);
    setError(null);
    try { setPdfView(await (pdf ? pdf(a) : api.previewPdf(m.id, a.id))); } catch (e) { setError(errText(e)); } finally { setBusy(false); }
  };

  const preview = async () => {
    if (!a.id) return;
    if (img) { setImg(null); return; }
    setBusy(true);
    setError(null);
    try {
      const r = await (pv ? pv(a) : api.previewAttachment(m.id, a.id));
      setImg(r.dataUrl);
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const download = async () => {
    if (!a.id) return;
    setBusy(true);
    setError(null);
    setConfirm(false);
    try {
      setResult(await (dl ? dl(a) : api.downloadAttachment(m.id, a.id, a.name)));
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className={"attach" + (risky ? " risky" : "")}>
      <span>{a.name} · {fmtSize(a.size)}</span>
      {risky && <span className="badge-danger">możliwie niebezpieczny typ pliku</span>}
      {a.id ? (
        confirm ? (
          <>
            <span className="warn-line">{strict ? "Ta wiadomość została oceniona jako wysokiego ryzyka (phishing). " : ""}{risky ? "Ten plik może uruchomić szkodliwy kod. " : ""}Pobierz tylko, jeśli ufasz nadawcy. Plik zostanie zapisany bez prawa uruchamiania.</span>
            <button className="small solid" disabled={busy} onClick={() => void download()}>Pobierz mimo to</button>
            <button className="small" onClick={() => setConfirm(false)}>Anuluj</button>
          </>
        ) : (
          <button className="small" disabled={busy} onClick={() => (needsConfirm ? setConfirm(true) : void download())}>
            {busy ? "Pobieranie i skanowanie…" : "Pobierz"}
          </button>
        )
      ) : (
        <span className="note">brak możliwości pobrania</span>
      )}
      {a.id && !risky && !strict && isImage(a.name) && (
        <button className="small" disabled={busy} onClick={() => void preview()}>{img ? "Ukryj podgląd" : "Podgląd"}</button>
      )}
      {a.id && !risky && !strict && isPdf(a) && (
        <button className="small" disabled={busy} onClick={() => void openPdf()}>{busy ? "Przygotowanie podglądu…" : "Podgląd PDF"}</button>
      )}
      {pdfView && <PdfViewer name={a.name} pv={pdfView} onClose={() => setPdfView(null)} />}
      {a.id && !strict && isIcsAttachment(a.name, a.mime) && <IcsInvite m={m} a={a} read={ics} />}
      {img && <img className="att-preview" src={img} alt={a.name} />}
      {result && <ScanResult r={result} />}
      {error && <span className="error">{error}</span>}
    </div>
  );
}

export function Attachments({ m, strict, dl, pv, ics, pdf }: { m: MessageView; strict: boolean; dl?: Downloader; pv?: Previewer; ics?: IcsReader; pdf?: PdfReader }) {
  if (m.attachments.length === 0) return null;
  return (
    <div className="attachments" aria-label="Załączniki">
      {m.attachments.map((a, i) => <Row key={a.name + i} m={m} a={a} strict={strict} dl={dl} pv={pv} ics={ics} pdf={pdf} />)}
    </div>
  );
}
