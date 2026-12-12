// Dodatki do wierszy listy wiadomości: szybkie akcje po najechaniu, przeciąganie do folderów,
// gesty przesunięcia na ekranie dotykowym i „pociągnij, aby odświeżyć”.
import { useRef, useState } from "react";
import { ActIcon, type ActIconName } from "./ActIcon";

// ---------- Szybkie akcje na wierszu ----------
export interface RowAct { icon: ActIconName; label: string; onClick: () => void; disabled?: boolean; danger?: boolean }

/** Ikony akcji pokazywane przy najechaniu na wiersz (lub fokusie klawiaturą). Kliknięcie nie otwiera wiadomości. */
export function RowActions({ acts }: { acts: RowAct[] }) {
  return (
    <div className="row-acts" role="toolbar" aria-label="Szybkie akcje">
      {acts.map((a) => (
        <button key={a.label} className={a.danger ? "danger" : undefined} title={a.label} aria-label={a.label} disabled={a.disabled}
          onClick={(e) => { e.stopPropagation(); a.onClick(); }}
          onMouseDown={(e) => e.stopPropagation()} draggable={false}>
          <ActIcon n={a.icon} />
        </button>
      ))}
    </div>
  );
}

// ---------- Przeciąganie wiadomości na folder ----------
export type DragMail =
  | { kind: "gmail"; ids: string[] }
  | { kind: "imap"; account: string; folder: string; uids: number[] };

let current: DragMail | null = null;
const MIME = "application/x-rustmail";

/** Właściwości dla wiersza, który można przeciągnąć. `get` zwraca, co jest przeciągane (zaznaczone albo ten jeden). */
export function dragSource(get: () => DragMail) {
  return {
    draggable: true,
    onDragStart: (e: React.DragEvent<HTMLElement>) => {
      const d = get();
      current = d;
      const n = d.kind === "gmail" ? d.ids.length : d.uids.length;
      try {
        e.dataTransfer.effectAllowed = "move";
        e.dataTransfer.setData(MIME, "1");
        e.dataTransfer.setData("text/plain", n === 1 ? "1 wiadomość" : `${n} wiadomości`);
        // Własny „obrazek” przeciągania: liczba wiadomości zamiast zrzutu całego wiersza.
        const g = document.createElement("div");
        g.className = "drag-ghost";
        g.textContent = n === 1 ? "Przenieś 1 wiadomość" : `Przenieś ${n} wiadomości`;
        document.body.appendChild(g);
        e.dataTransfer.setDragImage(g, 12, 12);
        window.setTimeout(() => g.remove(), 0);
      } catch { /* starsze silniki – zostaje domyślny obraz */ }
      document.documentElement.classList.add("dragging-mail");
    },
    onDragEnd: () => { current = null; document.documentElement.classList.remove("dragging-mail"); },
  };
}

/** Właściwości dla folderu przyjmującego upuszczone wiadomości. `accept` decyduje, czy dany folder pasuje. */
export function dropTarget(accept: (d: DragMail) => boolean, onDrop: (d: DragMail) => void) {
  const ok = () => current !== null && accept(current);
  return {
    onDragOver: (e: React.DragEvent<HTMLElement>) => {
      if (!ok()) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = "move";
      e.currentTarget.classList.add("drop-hover");
    },
    onDragLeave: (e: React.DragEvent<HTMLElement>) => { e.currentTarget.classList.remove("drop-hover"); },
    onDrop: (e: React.DragEvent<HTMLElement>) => {
      e.currentTarget.classList.remove("drop-hover");
      const d = current;
      current = null;
      document.documentElement.classList.remove("dragging-mail");
      if (!d || !accept(d)) return;
      e.preventDefault();
      onDrop(d);
    },
  };
}

// ---------- Przesunięcie wiersza palcem ----------
interface SwipeState { x: number; y: number; dx: number; lock: 0 | 1 | 2; moved: boolean }
const swipeState = new WeakMap<HTMLElement, SwipeState>();
const ARM = 90;

export interface SwipeSide { label: string; run: () => void }

/** Gesty na wierszu (tylko dotyk): w lewo i w prawo. Ruch w pionie dalej przewija listę. */
export function swipeRow(left?: SwipeSide, right?: SwipeSide) {
  const row = (li: HTMLElement) => li.querySelector<HTMLElement>(".row");
  const reset = (li: HTMLElement) => {
    const r = row(li);
    if (r) { r.style.transition = "transform .18s ease-out"; r.style.transform = ""; }
    li.classList.remove("swiping", "swipe-armed");
    delete li.dataset.swipe;
  };
  return {
    "data-swipe-l": left?.label,
    "data-swipe-r": right?.label,
    onTouchStart: (e: React.TouchEvent<HTMLElement>) => {
      if (e.touches.length !== 1) return;
      const t = e.touches[0];
      swipeState.set(e.currentTarget, { x: t.clientX, y: t.clientY, dx: 0, lock: 0, moved: false });
    },
    onTouchMove: (e: React.TouchEvent<HTMLElement>) => {
      const li = e.currentTarget;
      const s = swipeState.get(li);
      if (!s) return;
      const t = e.touches[0];
      let dx = t.clientX - s.x;
      const dy = t.clientY - s.y;
      if (s.lock === 0) {
        if (Math.abs(dx) > 12 && Math.abs(dx) > Math.abs(dy) * 1.4) s.lock = 1;
        else if (Math.abs(dy) > 10) s.lock = 2;
      }
      if (s.lock !== 1) return;
      if ((dx < 0 && !left) || (dx > 0 && !right)) dx = 0;
      dx = Math.max(-160, Math.min(160, dx));
      s.dx = dx;
      s.moved = true;
      const r = row(li);
      if (r) { r.style.transition = "none"; r.style.transform = `translateX(${dx}px)`; }
      li.classList.add("swiping");
      li.dataset.swipe = dx < 0 ? "left" : "right";
      li.classList.toggle("swipe-armed", Math.abs(dx) >= ARM);
    },
    onTouchEnd: (e: React.TouchEvent<HTMLElement>) => {
      const li = e.currentTarget;
      const s = swipeState.get(li);
      swipeState.delete(li);
      if (!s) return;
      reset(li);
      if (s.moved) {
        li.dataset.swiped = "1";
        window.setTimeout(() => { delete li.dataset.swiped; }, 350);
      }
      if (s.lock === 1 && Math.abs(s.dx) >= ARM) (s.dx < 0 ? left : right)?.run();
    },
    onTouchCancel: (e: React.TouchEvent<HTMLElement>) => { swipeState.delete(e.currentTarget); reset(e.currentTarget); },
    // Po przesunięciu palec puszczony nad wierszem nie otwiera wiadomości.
    onClickCapture: (e: React.MouseEvent<HTMLElement>) => {
      if (e.currentTarget.dataset.swiped) { e.preventDefault(); e.stopPropagation(); }
    },
  };
}

// ---------- Pociągnij, aby odświeżyć ----------
const PULL = 70;

/** Pociągnięcie listy w dół palcem (gdy jest przewinięta na sam początek) odświeża ją. */
export function usePullRefresh(onRefresh: () => void) {
  const [pull, setPull] = useState(0);
  const start = useRef<{ y: number; x: number; active: boolean } | null>(null);
  const handlers = {
    onTouchStart: (e: React.TouchEvent<HTMLElement>) => {
      const el = e.currentTarget;
      start.current = el.scrollTop <= 0 && e.touches.length === 1 ? { y: e.touches[0].clientY, x: e.touches[0].clientX, active: false } : null;
    },
    onTouchMove: (e: React.TouchEvent<HTMLElement>) => {
      const s = start.current;
      if (!s) return;
      const dy = e.touches[0].clientY - s.y;
      const dx = e.touches[0].clientX - s.x;
      if (!s.active) {
        if (dy > 12 && dy > Math.abs(dx) * 1.4 && e.currentTarget.scrollTop <= 0) s.active = true;
        else if (Math.abs(dx) > 12 || dy < -6) { start.current = null; return; }
      }
      if (s.active) setPull(Math.min(110, Math.max(0, dy * 0.6)));
    },
    onTouchEnd: () => {
      if (start.current?.active && pull >= PULL) onRefresh();
      start.current = null;
      setPull(0);
    },
    onTouchCancel: () => { start.current = null; setPull(0); },
  };
  const indicator = pull > 0 ? (
    <div className={"ptr" + (pull >= PULL ? " ready" : "")} style={{ height: pull }} aria-hidden="true">
      <span>{pull >= PULL ? "Puść, aby odświeżyć" : "Pociągnij, aby odświeżyć"}</span>
    </div>
  ) : null;
  return { handlers, indicator };
}
