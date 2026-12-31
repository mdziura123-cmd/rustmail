// Ustawienia czytnika wiadomości: rozmiar tekstu (niezależny od skali interfejsu) i ciemne tło maili w ciemnym motywie.
// Wartości działają przez zmienną CSS i klasę na <html>, więc wszystkie otwarte wiadomości zmieniają się od razu.
const KEY_SCALE = "rm.readerscale";
const KEY_DARK = "rm.maildark";
export const READER_SCALES = [0.85, 0.95, 1, 1.1, 1.2, 1.35, 1.5, 1.7] as const;

function read(k: string): string | null { try { return localStorage.getItem(k); } catch { return null; } }
function write(k: string, v: string) { try { localStorage.setItem(k, v); } catch { /* pamięć niedostępna */ } }

const listeners = new Set<() => void>();
let version = 0;
const emit = () => { version += 1; listeners.forEach((l) => l()); };
export const subscribeReader = (l: () => void) => { listeners.add(l); return () => { listeners.delete(l); }; };
export const readerVersion = () => version;

export function getReaderScale(): number {
  const n = Number(read(KEY_SCALE));
  return (READER_SCALES as readonly number[]).includes(n) ? n : 1;
}
/** Krok w górę (+1) lub w dół (-1); zwraca nową wartość. */
export function stepReaderScale(dir: 1 | -1): number {
  const list = READER_SCALES as readonly number[];
  const i = list.indexOf(getReaderScale());
  const n = list[Math.min(list.length - 1, Math.max(0, i + dir))];
  write(KEY_SCALE, String(n));
  apply();
  emit();
  return n;
}
export function getMailDark(): boolean { return read(KEY_DARK) !== "0"; }
export function setMailDark(on: boolean) { write(KEY_DARK, on ? "1" : "0"); apply(); emit(); }

export function apply() {
  const r = document.documentElement;
  r.style.setProperty("--reader-scale", String(getReaderScale()));
  r.classList.toggle("mail-dark-on", getMailDark());
}

/** Telefon: narzędzia widoku (zwykły tekst, oryginalne kolory, rozmiar tekstu, źródło) pokazują się na żądanie. */
export function toggleViewTools(on?: boolean) {
  const shown = document.documentElement.classList.toggle("view-tools", on);
  if (shown) document.querySelector(".reader .thread")?.scrollIntoView({ block: "start" });
}
