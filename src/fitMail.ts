// Dopasowanie maila HTML do wąskiego ekranu. Maile mają zwykle tabele o stałej szerokości (np. 600 px), a style
// dla telefonów z <style> są usuwane przy czyszczeniu. Najpierw treść zawija się do ekranu (tekst zostaje czytelny),
// a dopiero gdy to nie wystarczy, cała wiadomość jest proporcjonalnie zmniejszana.

/** Od tej szerokości czytnika mail pokazujemy bez zmian. */
const NARROW = 560;
const MAX_FONT = 30;
const MAX_PAD = 16;
/** Mniejszego tekstu nie da się czytać – resztę można przewinąć w bok. */
const MIN_ZOOM = 0.55;

function reflow(inner: HTMLElement, avail: number) {
  inner.querySelectorAll<HTMLElement>("*").forEach((el) => {
    const s = el.style;
    const w = /^\d+(\.\d+)?(px)?$/.test(s.width) ? parseFloat(s.width) : /^\d+$/.test(el.getAttribute("width") ?? "") ? Number(el.getAttribute("width")) : 0;
    if (w > avail) {
      // Szerokość z maila zostaje górną granicą (np. po obróceniu telefonu).
      if (!s.maxWidth || /%$/.test(s.maxWidth)) s.maxWidth = `${w}px`;
      s.width = "100%";
      if (el.tagName !== "IMG") el.removeAttribute("width");
    }
    if (/px$/.test(s.fontSize) && parseFloat(s.fontSize) > MAX_FONT) {
      s.fontSize = `${MAX_FONT}px`;
      if (/px$/.test(s.lineHeight)) s.lineHeight = "1.2";
    }
    // Tekst z zakazem zawijania (np. kod, stopki) rozpychałby całą wiadomość.
    if (el.tagName === "PRE" || s.whiteSpace === "pre") s.whiteSpace = "pre-wrap";
    else if (s.whiteSpace === "nowrap") s.whiteSpace = "normal";
    for (const p of ["paddingLeft", "paddingRight", "marginLeft", "marginRight"] as const) {
      if (/px$/.test(s[p]) && parseFloat(s[p]) > MAX_PAD) s[p] = `${MAX_PAD}px`;
    }
  });
}

function fit(box: HTMLElement, inner: HTMLElement) {
  inner.style.removeProperty("zoom");
  const cs = getComputedStyle(box);
  const avail = box.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
  if (avail <= 0) return;
  if (avail >= NARROW) { box.classList.remove("fluid"); return; }
  box.style.setProperty("--fit-w", `${Math.floor(avail)}px`);
  box.classList.add("fluid");
  if (inner.scrollWidth <= avail + 1) return;
  reflow(inner, avail);
  const need = inner.scrollWidth;
  if (need > avail + 1) inner.style.setProperty("zoom", String(Math.max(MIN_ZOOM, Math.floor((avail / need) * 1000) / 1000)));
}

/** Pilnuje dopasowania także po wczytaniu obrazów, obróceniu ekranu i zmianie rozmiaru tekstu. Zwraca funkcję sprzątającą. */
export function watchFit(box: HTMLElement): () => void {
  const inner = box.querySelector<HTMLElement>(":scope > .mail-fit");
  if (!inner) return () => undefined;
  let raf = 0;
  const run = () => { cancelAnimationFrame(raf); raf = requestAnimationFrame(() => fit(box, inner)); };
  fit(box, inner);
  let width = box.clientWidth;
  const ro = new ResizeObserver(() => { if (box.clientWidth !== width) { width = box.clientWidth; run(); } });
  ro.observe(box);
  box.addEventListener("load", run, true);
  return () => { cancelAnimationFrame(raf); ro.disconnect(); box.removeEventListener("load", run, true); };
}
