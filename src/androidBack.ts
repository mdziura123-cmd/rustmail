import { onBackButtonPress } from "@tauri-apps/api/app";
import { api } from "./api";
import { IS_ANDROID } from "./platform";

/** Otwarte okna, od najniższego (schowane – np. kalendarz z zaczętym wydarzeniem – się nie liczą). */
const openBacks = () => [...document.querySelectorAll(".modal-back")].filter((e) => e.getClientRects().length > 0);
/** Warstwy zamykane klawiszem Esc – „Wstecz” telefonu zamyka je tak samo. */
const LAYERS = ".ctx-menu, .spell-menu, .cc-pop, .tb-search-pop, .acc-pop";

function escape(target: Element): boolean {
  return !target.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
}

/** Zamyka najwyższą warstwę widoczną na ekranie. Zwraca false, gdy nic nie było otwarte. */
export function closeTopLayer(): boolean {
  if (document.querySelector(".lock-back")) return false;
  const pop = document.querySelector(LAYERS);
  if (pop) { escape(pop); return true; }
  const menu = document.querySelector("details[open].prio-menu, details[open].label-menu");
  if (menu) { menu.removeAttribute("open"); return true; }
  const backs = openBacks();
  const top = backs[backs.length - 1];
  if (top) {
    if (!escape(top.firstElementChild ?? top)) {
      // Okno bez obsługi Esc: ten sam skutek co stuknięcie krzyżyka.
      window.setTimeout(() => {
        const now = openBacks();
        if (now[now.length - 1] === top) top.querySelector<HTMLButtonElement>(".modal-x:not(:disabled)")?.click();
      }, 50);
    }
    return true;
  }
  const compose = document.querySelector<HTMLButtonElement>(".compose .confirm [data-back]")
    ?? document.querySelector<HTMLButtonElement>(".compose-head [data-back]");
  if (compose) { compose.click(); return true; }
  return false;
}

/** Podłącza przycisk / gest „Wstecz”. `inApp` cofa widok aplikacji (czytnik, foldery…) i mówi, czy było co cofać. */
export function onAndroidBack(inApp: () => boolean): () => void {
  if (!IS_ANDROID) return () => undefined;
  let dead = false;
  let off: (() => void) | undefined;
  onBackButtonPress(() => {
    if (closeTopLayer()) return;
    if (document.querySelector(".lock-back") || !inApp()) void api.moveToBackground().catch(() => undefined);
  }).then((l) => { const un = () => void l.unregister(); if (dead) un(); else off = un; }).catch(() => undefined);
  return () => { dead = true; off?.(); };
}
