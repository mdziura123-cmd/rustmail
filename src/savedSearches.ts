// Zapisane wyszukiwania: stałe skróty w panelu folderów, osobno dla każdego konta (widoku).
export interface Saved { name: string; q: string }

const key = (view: string) => "rm.saved." + view;

export function getSaved(view: string): Saved[] {
  try {
    const v = JSON.parse(localStorage.getItem(key(view)) ?? "[]");
    return Array.isArray(v) ? v.filter((x) => x && typeof x.q === "string" && typeof x.name === "string").slice(0, 30) : [];
  } catch { return []; }
}

function put(view: string, list: Saved[]) {
  try { localStorage.setItem(key(view), JSON.stringify(list)); } catch { /* pamięć niedostępna */ }
  window.dispatchEvent(new Event("rm-saved"));
}

/** Dodaje wyszukiwanie (bez duplikatów; najnowsze na górze). Nazwa = treść zapytania, przycięta. */
export function addSaved(view: string, q: string): Saved[] {
  const t = q.trim();
  if (!t) return getSaved(view);
  const list = [{ name: t.length > 40 ? t.slice(0, 39) + "…" : t, q: t }, ...getSaved(view).filter((s) => s.q !== t)].slice(0, 30);
  put(view, list);
  return list;
}

export function removeSaved(view: string, q: string) {
  put(view, getSaved(view).filter((s) => s.q !== q));
}

/** Dopasowanie do palety poleceń: wszystkie słowa zapytania muszą wystąpić (bez polskich znaków i wielkości liter). */
export function fuzzyMatch(text: string, query: string): boolean {
  const norm = (s: string) => s.toLowerCase().normalize("NFD").replace(/[̀-ͯ]/g, "").replace(/ł/g, "l");
  const t = norm(text);
  return norm(query).split(/\s+/).filter(Boolean).every((w) => t.includes(w));
}
