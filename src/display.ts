// Wygląd: skala interfejsu (powiększenie całego widoku) i podpisy pod ikonami (przydatne na dotyku).
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { apply as applyReader } from "./readerPrefs";
import { IS_ANDROID } from "./platform";

const KEY_UNDO = "rm.undo";
export const UNDO_DELAYS = [0, 5, 10, 20, 30] as const;
export function getUndo(): number {
  const n = Number(read(KEY_UNDO));
  return (UNDO_DELAYS as readonly number[]).includes(n) ? n : 5;
}
export function setUndo(n: number) {
  write(KEY_UNDO, String((UNDO_DELAYS as readonly number[]).includes(n) ? n : 5));
}

export const SCALES = [0.9, 1, 1.1, 1.25, 1.5] as const;
const KEY_SCALE = "rm.scale";
const KEY_LABELS = "rm.labels";
const KEY_DENSITY = "rm.density";
const KEY_BUSINESS = "rm.business";

/** Tryb biurowy: bez pogody na pasku, bez animacji wysyłki i dźwięku nowej poczty, bez emoji w listach.
 *  Domyślnie włączony. */
export function getBusiness(): boolean { return read(KEY_BUSINESS) !== "0"; }
export function setBusiness(on: boolean) {
  write(KEY_BUSINESS, on ? "1" : "0");
  document.documentElement.classList.toggle("business", on);
  window.dispatchEvent(new Event("rm-display"));
}
/** Tekst do listy: w trybie biurowym bez emoji. */
export function listText(s: string): string {
  return getBusiness() ? s.replace(/[\u{1F000}-\u{1FAFF}\u{2600}-\u{27BF}\u{2B00}-\u{2BFF}\u{FE0F}\u{200D}]/gu, "").replace(/\s{2,}/g, " ").trim() : s;
}

/** Gęstość listy wiadomości: zwarta (bez fragmentu treści), normalna, przestronna (wygodna przy dotyku). */
export const DENSITIES = [
  { id: "compact", label: "zwarta" },
  { id: "normal", label: "normalna" },
  { id: "comfy", label: "przestronna" },
] as const;
export type Density = (typeof DENSITIES)[number]["id"];
export function getDensity(): Density {
  const v = read(KEY_DENSITY);
  return v === "compact" || v === "comfy" ? v : "normal";
}
export function setDensity(d: Density) {
  write(KEY_DENSITY, d);
  applyDensity(d);
}
function applyDensity(d: Density) {
  const c = document.documentElement.classList;
  c.toggle("density-compact", d === "compact");
  c.toggle("density-comfy", d === "comfy");
}

function read(key: string): string | null {
  try { return localStorage.getItem(key); } catch { return null; }
}
function write(key: string, value: string) {
  try { localStorage.setItem(key, value); } catch { /* pamięć niedostępna – ustawienie działa do zamknięcia */ }
}

export function getScale(): number {
  const n = Number(read(KEY_SCALE));
  return (SCALES as readonly number[]).includes(n) ? n : 1;
}
export function getLabels(): boolean {
  return read(KEY_LABELS) === "1";
}

/** Na Androidzie WebView nie obsługuje setZoom (wywołanie nic nie robi), więc skalujemy stronę przez CSS. */
function applyScale(v: number) {
  if (!IS_ANDROID) { void getCurrentWebview().setZoom(v).catch(() => undefined); return; }
  const el = document.documentElement;
  el.style.setProperty("zoom", String(v));
  el.style.setProperty("--ui-zoom", String(v));
  window.dispatchEvent(new Event("resize"));
}
/** Powiększenie z CSS: przez tyle dzielimy współrzędne ekranu (dotyk, getBoundingClientRect), zanim trafią do stylów. */
export function cssZoom(): number { return IS_ANDROID ? getScale() : 1; }

let probed: { scale: number; rect: number } | null = null;
/** W jakiej skali przeglądarka podaje getBoundingClientRect przy powiększeniu z CSS: nowe silniki (Chrome 128+)
 *  w pikselach ekranu, starsze – w pikselach strony, bez powiększenia. Sprawdzamy na elemencie o znanej szerokości. */
export function rectZoom(): number {
  const scale = cssZoom();
  if (scale === 1) return 1;
  if (probed?.scale !== scale) {
    const d = document.createElement("div");
    d.style.cssText = "position:fixed;left:0;top:0;width:100px;height:0;visibility:hidden";
    document.body.appendChild(d);
    probed = { scale, rect: d.getBoundingClientRect().width / 100 || scale };
    d.remove();
  }
  return probed.rect;
}
/** Położenie elementu w tych samych współrzędnych co zdarzenia dotyku i window.innerWidth. */
export function clientRect(el: Element): { left: number; top: number; right: number; bottom: number; width: number; height: number } {
  const r = el.getBoundingClientRect();
  const k = cssZoom() / rectZoom();
  return { left: r.left * k, top: r.top * k, right: r.right * k, bottom: r.bottom * k, width: r.width * k, height: r.height * k };
}

export function setScale(n: number) {
  const v = (SCALES as readonly number[]).includes(n) ? n : 1;
  write(KEY_SCALE, String(v));
  applyScale(v);
}
export function setLabels(on: boolean) {
  write(KEY_LABELS, on ? "1" : "0");
  document.documentElement.classList.toggle("show-labels", on);
}

/** Stosuje zapisane ustawienia przy starcie. */
export function applyDisplay() {
  applyReader();
  document.documentElement.classList.toggle("show-labels", getLabels());
  applyDensity(getDensity());
  document.documentElement.classList.toggle("business", getBusiness());
  const s = getScale();
  if (s !== 1) applyScale(s);
}
