// Paleta poleceń (Ctrl+K): szybkie przejście do folderu, konta, akcji, kontaktu albo wyszukiwania – z klawiatury.
import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "./api";
import { ActIcon, type ActIconName } from "./ActIcon";
import { fuzzyMatch } from "./savedSearches";

export interface Cmd { id: string; label: string; group: string; icon?: ActIconName; hint?: string; run: () => void }

export function CommandPalette({ commands, onSearch, onWrite, onClose }: {
  commands: Cmd[];
  onSearch: (q: string) => void;
  onWrite: (email: string) => void;
  onClose: () => void;
}) {
  const [q, setQ] = useState("");
  const [sel, setSel] = useState(0);
  const [people, setPeople] = useState<{ email: string; name: string }[]>([]);
  const input = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  useEffect(() => { input.current?.focus(); }, []);
  // Kontakty z książki adresowej (podpowiedzi przy co najmniej 2 znakach).
  useEffect(() => {
    const t = q.trim();
    if (t.length < 2) { setPeople([]); return; }
    let dead = false;
    const h = window.setTimeout(() => {
      api.contactsSuggest(t).then((r) => { if (!dead) setPeople(r.slice(0, 5)); }).catch(() => undefined);
    }, 150);
    return () => { dead = true; window.clearTimeout(h); };
  }, [q]);
  const items = useMemo<Cmd[]>(() => {
    const t = q.trim();
    const found = t ? commands.filter((c) => fuzzyMatch(c.label + " " + c.group + " " + (c.hint ?? ""), t)) : commands;
    const out = found.slice(0, 40);
    for (const p of people) out.push({ id: "w:" + p.email, group: "Kontakty", icon: "edit", label: `Napisz do: ${p.name || p.email}`, hint: p.name ? p.email : undefined, run: () => onWrite(p.email) });
    if (t) out.push({ id: "s:" + t, group: "Szukaj", icon: "search", label: `Szukaj w poczcie: „${t}”`, run: () => onSearch(t) });
    return out;
  }, [q, commands, people, onSearch, onWrite]);
  useEffect(() => { setSel(0); }, [q]);
  useEffect(() => {
    listRef.current?.querySelector<HTMLElement>(`[data-i="${sel}"]`)?.scrollIntoView({ block: "nearest" });
  }, [sel]);
  const run = (c: Cmd | undefined) => { if (!c) return; onClose(); c.run(); };
  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === "ArrowDown") { e.preventDefault(); setSel((s) => Math.min(items.length - 1, s + 1)); }
    else if (e.key === "ArrowUp") { e.preventDefault(); setSel((s) => Math.max(0, s - 1)); }
    else if (e.key === "Enter") { e.preventDefault(); run(items[sel]); }
    else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); onClose(); }
  };
  let lastGroup = "";
  return (
    <div className="modal-back palette-back" role="dialog" aria-modal="true" aria-label="Paleta poleceń"
      onMouseDown={(e) => { if (e.target === e.currentTarget) onClose(); }}>
      <div className="palette" onKeyDown={onKey}>
        <div className="pal-input">
          <ActIcon n="search" />
          <input ref={input} value={q} onChange={(e) => setQ(e.target.value)} placeholder="Folder, akcja, kontakt albo szukany tekst…"
            aria-label="Polecenie" aria-controls="pal-list" aria-activedescendant={items[sel] ? "pal-" + sel : undefined} spellCheck={false} />
          <kbd>Esc</kbd>
        </div>
        <ul id="pal-list" ref={listRef} role="listbox" className="pal-list">
          {items.length === 0 && <li className="pal-empty">Nic nie pasuje.</li>}
          {items.map((c, i) => {
            const head = c.group !== lastGroup;
            lastGroup = c.group;
            return (
              <li key={c.id} role="presentation">
                {head && <div className="pal-group">{c.group}</div>}
                <button id={"pal-" + i} data-i={i} role="option" aria-selected={i === sel} className={"pal-item" + (i === sel ? " sel" : "")}
                  onMouseMove={() => setSel(i)} onClick={() => run(c)}>
                  {c.icon ? <ActIcon n={c.icon} /> : <span className="pal-dot" />}
                  <span className="pal-label">{c.label}</span>
                  {c.hint && <span className="pal-hint">{c.hint}</span>}
                </button>
              </li>
            );
          })}
        </ul>
        <div className="pal-foot"><span><kbd>↑</kbd><kbd>↓</kbd> wybór</span><span><kbd>Enter</kbd> wykonaj</span><span><kbd>Ctrl</kbd>+<kbd>K</kbd> otwórz z każdego miejsca</span></div>
      </div>
    </div>
  );
}
