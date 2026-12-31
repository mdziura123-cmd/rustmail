import { rectZoom } from "./display";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { ActIcon } from "./ActIcon";
import { EMOJI, emojiImgHtml, emojiSrc, keyOfChar } from "./emoji";
import { FONTS, isSafeHref, SIZES, sanitizeHtml } from "./sanitize";

/** Operacje na treści edytora potrzebne do sprawdzania pisowni. */
export interface EditorApi {
  /** Zamienia całe słowo `from` na `to` w tekście edytora. */
  replaceWord: (from: string, to: string) => void;
  /** Podkreśla podane słowa (jeśli przeglądarka obsługuje CSS Custom Highlight API). */
  highlight: (words: string[]) => void;
  /** Wstawia zwykły tekst w miejscu kursora (np. szablon odpowiedzi). */
  insertText: (text: string) => void;
  /** Wywoływane po kliknięciu prawym przyciskiem na słowie; zwraca true, jeśli pokazało własne menu. */
  contextHandler: ((word: string, x: number, y: number) => boolean) | null;
}

interface Props {
  initialHtml: string;
  onChange: (html: string) => void;
  disabled?: boolean;
  apiRef?: { current: EditorApi | null };
  /** Telefon: dodatkowe przyciski dolnego paska (załącznik, pisownia); formatowanie rozwija się przyciskiem „Aa”. */
  phoneBar?: React.ReactNode;
}

const WORD_CH = "\\p{L}\\p{M}\\p{N}_'’";
const esc = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const wordRe = (w: string) => new RegExp(`(?<![${WORD_CH}])${esc(w)}(?![${WORD_CH}])`, "gu");

/**
 * Prosty edytor tekstu sformatowanego (pogrubienie, kursywa, podkreślenie, listy, linki).
 * Wklejany tekst jest zawsze zwykłym tekstem, a upuszczanie plików/HTML jest blokowane.
 */
export function RichEditor({ initialHtml, onChange, disabled, apiRef, phoneBar }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const savedRange = useRef<Range | null>(null);
  const [linkOpen, setLinkOpen] = useState(false);
  const [href, setHref] = useState("https://");
  const [linkErr, setLinkErr] = useState<string | null>(null);
  const [emojiOpen, setEmojiOpen] = useState(false);
  const overlay = useRef<HTMLDivElement>(null);
  const marks = useRef<Range[]>([]);

  // Podkreślenia błędów rysujemy w osobnej warstwie nad edytorem (treść edytora zostaje nietknięta,
  // więc Ctrl+Z działa); zakresy same przesuwają się podczas pisania.
  const drawMarks = () => {
    const ov = overlay.current;
    const el = ref.current;
    if (!ov || !el) return;
    ov.textContent = "";
    const o = ov.getBoundingClientRect();
    const e = el.getBoundingClientRect();
    const z = rectZoom();
    for (const r of marks.current) {
      for (const q of Array.from(r.getClientRects())) {
        if (q.width < 1 || q.bottom < e.top || q.top > e.bottom) continue;
        const d = document.createElement("div");
        d.className = "spell-mark";
        d.style.left = `${(q.left - o.left) / z}px`;
        d.style.top = `${(Math.min(q.bottom, e.bottom) - o.top) / z - 2}px`;
        d.style.width = `${q.width / z}px`;
        ov.appendChild(d);
      }
    }
  };
  useEffect(() => {
    const el = ref.current;
    const redraw = () => drawMarks();
    el?.addEventListener("scroll", redraw);
    window.addEventListener("resize", redraw);
    return () => { el?.removeEventListener("scroll", redraw); window.removeEventListener("resize", redraw); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (ref.current) {
      ref.current.innerHTML = sanitizeHtml(initialHtml);
      ref.current.focus();
      // kursor na początku (nad podpisem i cytatem)
      const sel = window.getSelection();
      if (sel) {
        const r = document.createRange();
        r.setStart(ref.current, 0);
        r.collapse(true);
        sel.removeAllRanges();
        sel.addRange(r);
      }
    }
    // treść początkowa jest ustawiana tylko raz
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  /** Podpowiedź „Napisz wiadomość…” widać tylko w pustym polu. */
  const markBlank = () => { const el = ref.current; if (el && phoneBar) el.classList.toggle("blank", !(el.textContent ?? "").trim() && !el.querySelector("img, li, blockquote")); };
  useEffect(markBlank);
  const emit = () => { markBlank(); onChange(ref.current?.innerHTML ?? ""); };

  // Przed zwykłymi efektami: pasek pisowni bywa częścią edytora i od razu korzysta z tych operacji.
  useLayoutEffect(() => {
    if (!apiRef) return;
    const textNodes = () => {
      const out: Text[] = [];
      if (!ref.current) return out;
      const tw = document.createTreeWalker(ref.current, NodeFilter.SHOW_TEXT);
      for (let n = tw.nextNode(); n; n = tw.nextNode()) out.push(n as Text);
      return out;
    };
    apiRef.current = {
      contextHandler: null,
      replaceWord: (from, to) => {
        const re = wordRe(from);
        for (const t of textNodes()) {
          if (t.parentElement?.closest("blockquote")) continue;
          const v = t.nodeValue ?? "";
          re.lastIndex = 0;
          if (re.test(v)) { re.lastIndex = 0; t.nodeValue = v.replace(re, () => to); }
        }
        onChange(ref.current?.innerHTML ?? "");
      },
      insertText: (text) => {
        const el = ref.current;
        if (!el) return;
        el.focus();
        const sel = window.getSelection();
        if (sel && savedRange.current && el.contains(savedRange.current.startContainer)) {
          sel.removeAllRanges();
          sel.addRange(savedRange.current);
        }
        document.execCommand("insertText", false, text);
        onChange(el.innerHTML);
      },
      highlight: (words) => {
        const ranges: Range[] = [];
        for (const w of words) {
          const re = wordRe(w);
          for (const t of textNodes()) {
            if (t.parentElement?.closest("blockquote")) continue;
            for (const m of (t.nodeValue ?? "").matchAll(re)) {
              const r = document.createRange();
              r.setStart(t, m.index ?? 0);
              r.setEnd(t, (m.index ?? 0) + m[0].length);
              ranges.push(r);
            }
          }
        }
        marks.current = ranges;
        drawMarks();
      },
    };
    return () => {
      apiRef.current = null;
      marks.current = [];
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Prawy przycisk na słowie: pozwala pisowni pokazać podpowiedzi (jak w przeglądarce).
  const onContext = (e: React.MouseEvent) => {
    const h = apiRef?.current?.contextHandler;
    if (!h) return;
    const d = document as Document & { caretRangeFromPoint?: (x: number, y: number) => Range | null };
    const r = d.caretRangeFromPoint?.(e.clientX, e.clientY);
    const node = r?.startContainer;
    if (!r || !node || node.nodeType !== Node.TEXT_NODE || !ref.current?.contains(node)) return;
    if (node.parentElement?.closest("blockquote")) return;
    const text = node.nodeValue ?? "";
    const isW = (c: string) => /[\p{L}\p{M}'’]/u.test(c);
    let a = r.startOffset;
    let b = a;
    while (a > 0 && isW(text[a - 1])) a--;
    while (b < text.length && isW(text[b])) b++;
    const w = text.slice(a, b).replace(/^['’]+|['’]+$/g, "");
    if (w && h(w, e.clientX, e.clientY)) e.preventDefault();
  };

  const insertEmoji = (char: string) => {
    const el = ref.current;
    if (!el) return;
    const key = keyOfChar(char);
    if (!emojiSrc(key)) return;
    el.focus();
    const sel = window.getSelection();
    if (sel && savedRange.current && el.contains(savedRange.current.startContainer)) {
      sel.removeAllRanges();
      sel.addRange(savedRange.current);
    }
    document.execCommand("insertHTML", false, emojiImgHtml(key));
    emit();
  };

  const [fmt, setFmt] = useState(false);
  const cmd = (name: string, value?: string) => {
    ref.current?.focus();
    document.execCommand(name, false, value);
    emit();
  };

  const rememberSelection = () => {
    const sel = window.getSelection();
    if (sel && sel.rangeCount > 0 && ref.current?.contains(sel.anchorNode)) {
      savedRange.current = sel.getRangeAt(0).cloneRange();
    }
  };

  // Lista rozwijana odbiera fokus edytorowi, więc zaznaczenie zapamiętujemy i przywracamy.
  const applyWithSelection = (name: string, value: string) => {
    if (!value) return;
    ref.current?.focus();
    const sel = window.getSelection();
    if (sel && savedRange.current) {
      sel.removeAllRanges();
      sel.addRange(savedRange.current);
    }
    document.execCommand(name, false, value);
    emit();
  };

  const applyLink = () => {
    if (!isSafeHref(href) || href.trim().length < 8) {
      setLinkErr("Adres musi zaczynać się od https://, http:// lub mailto:");
      return;
    }
    ref.current?.focus();
    const sel = window.getSelection();
    if (sel && savedRange.current) {
      sel.removeAllRanges();
      sel.addRange(savedRange.current);
    }
    if (sel && sel.isCollapsed) {
      document.execCommand("insertHTML", false, `<a href="${href.replace(/"/g, "&quot;")}">${href.replace(/</g, "&lt;")}</a>`);
    } else {
      document.execCommand("createLink", false, href.trim());
    }
    setLinkOpen(false);
    setLinkErr(null);
    emit();
  };

  const onPaste = (e: React.ClipboardEvent) => {
    e.preventDefault();
    const text = e.clipboardData.getData("text/plain");
    if (text) document.execCommand("insertText", false, text);
    emit();
  };

  const btn = (label: React.ReactNode, title: string, run: () => void, cls = "") => (
    <button type="button" className={"tb " + cls} title={title} aria-label={title} disabled={disabled}
      onMouseDown={(e) => e.preventDefault()} onClick={run}>
      {label}
    </button>
  );

  return (
    <div className={"editor" + (phoneBar ? " phone-ed" : "")}>
      {(!phoneBar || fmt) && <div className="toolbar" role="toolbar" aria-label="Formatowanie">
        {btn("B", "Pogrubienie", () => cmd("bold"), "b")}
        {btn("I", "Kursywa", () => cmd("italic"), "i")}
        {btn("U", "Podkreślenie", () => cmd("underline"), "u")}
        <select className="tb-select" aria-label="Czcionka" disabled={disabled} value=""
          onMouseDown={rememberSelection} onFocus={rememberSelection}
          onChange={(e) => applyWithSelection("fontName", e.target.value)}>
          <option value="">Czcionka</option>
          {FONTS.map((f) => <option key={f} value={f} style={{ fontFamily: f }}>{f}</option>)}
        </select>
        <select className="tb-select" aria-label="Rozmiar czcionki" disabled={disabled} value=""
          onMouseDown={rememberSelection} onFocus={rememberSelection}
          onChange={(e) => applyWithSelection("fontSize", e.target.value)}>
          <option value="">Rozmiar</option>
          {SIZES.map((s) => <option key={s.value} value={s.value}>{s.label}</option>)}
        </select>
        {btn(<ActIcon n="list" />, "Lista punktowana", () => cmd("insertUnorderedList"))}
        {btn(<ActIcon n="olist" />, "Lista numerowana", () => cmd("insertOrderedList"))}
        {btn(<ActIcon n="link" />, "Wstaw link", () => { rememberSelection(); setLinkOpen((v) => !v); })}
        {btn(<ActIcon n="eraser" />, "Usuń formatowanie zaznaczenia", () => cmd("removeFormat"))}
        {!phoneBar && btn(
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" aria-hidden="true">
            <circle cx="12" cy="12" r="9" /><path d="M8.5 14.5c1 1.4 2.2 2 3.5 2s2.5-.6 3.5-2" /><path d="M9 9.5v.5M15 9.5v.5" />
          </svg>,
          "Wstaw emotkę", () => { rememberSelection(); setEmojiOpen((v) => !v); })}
      </div>}
      {emojiOpen && (
        <div className="emoji-pop" role="listbox" aria-label="Emotki">
          <p className="hint">Odbiorca zobaczy emotkę w swoim programie pocztowym.</p>
          <div className="emoji-grid">
            {EMOJI.map((e) => (
              <button key={e.name} type="button" className="small" disabled={disabled}
                onMouseDown={(ev) => ev.preventDefault()}
                title={e.name} aria-label={e.name}
                onClick={() => insertEmoji(e.char)}>
                <img className="emo big" src={emojiSrc(keyOfChar(e.char))} alt="" draggable={false} />
              </button>
            ))}
          </div>
          <button type="button" className="small" onClick={() => setEmojiOpen(false)}>Zamknij</button>
        </div>
      )}
      {linkOpen && (
        <div className="linkbar">
          <input value={href} onChange={(e) => setHref(e.target.value)} aria-label="Adres linku"
            onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); applyLink(); } }} />
          <button type="button" className="small" onClick={applyLink}>Wstaw</button>
          <button type="button" className="small" onClick={() => { setLinkOpen(false); setLinkErr(null); }}>Anuluj</button>
          {linkErr && <span className="error">{linkErr}</span>}
        </div>
      )}
      <div ref={ref} className="editable" contentEditable={!disabled} suppressContentEditableWarning
        role="textbox" aria-multiline="true" data-placeholder={phoneBar ? "Napisz wiadomość…" : undefined} aria-label="Treść wiadomości"
        onInput={() => { emit(); requestAnimationFrame(drawMarks); }} onContextMenu={onContext} onBlur={rememberSelection} onPaste={onPaste} onDrop={(e) => e.preventDefault()} />
      <div ref={overlay} className="spell-overlay" aria-hidden="true" />
      {phoneBar && (
        <div className="ed-bar" role="toolbar" aria-label="Narzędzia wiadomości">
          <button type="button" className={fmt ? "on" : ""} aria-pressed={fmt} aria-label="Formatowanie tekstu" onMouseDown={(e) => e.preventDefault()} onClick={() => { setEmojiOpen(false); setFmt((v) => !v); }}><b>Aa</b></button>
          <button type="button" className={emojiOpen ? "on" : ""} aria-pressed={emojiOpen} aria-label="Wstaw emotkę" onMouseDown={(e) => e.preventDefault()} onClick={() => { rememberSelection(); setFmt(false); setEmojiOpen((v) => !v); }}>
            <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="9" /><path d="M8.5 14.5c1 1.4 2.2 2 3.5 2s2.5-.6 3.5-2M9 9.5v.5M15 9.5v.5" /></svg>
          </button>
          {phoneBar}
        </div>
      )}
    </div>
  );
}
