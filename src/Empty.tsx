// Szkielet listy podczas wczytywania i puste stany z ikoną – zamiast samego napisu „Wczytywanie…”.
const ICONS = {
  inbox: "M3 13l3-8h12l3 8v6H3zM3 13h5l1 3h6l1-3h5",
  mail: "M3 6h18v12H3zM3 7l9 7 9-7",
  open: "M3 9l9-6 9 6v11H3zM3 9l9 6 9-6",
  spam: "M12 3l8 3v6c0 5-3.5 8-8 9-4.5-1-8-4-8-9V6zM9 12l2 2 4-4",
  trash: "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13",
  search: "M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM21 21l-4.3-4.3",
  send: "M22 2 11 13M22 2l-7 20-4-9-9-4z",
} as const;
export type EmptyIcon = keyof typeof ICONS;

export function ListSkeleton({ rows = 7 }: { rows?: number }) {
  return (
    <ul className="skel" aria-busy="true" aria-label="Wczytywanie listy">
      {Array.from({ length: rows }, (_, i) => <li key={i}><i /><i /><i /></li>)}
    </ul>
  );
}

export function EmptyState({ icon, title, text }: { icon: EmptyIcon; title: string; text?: string }) {
  return (
    <div className="empty">
      <svg className="empty-ico" viewBox="0 0 24 24" aria-hidden="true"><path d={ICONS[icon]} /></svg>
      <h3>{title}</h3>
      {text && <p>{text}</p>}
    </div>
  );
}

/** Ikona i tekst pustego folderu według jego rodzaju (Gmail: id folderu, IMAP: rola). */
export function emptyFor(kind: string, searching: boolean): { icon: EmptyIcon; title: string; text?: string } {
  if (searching) return { icon: "search", title: "Nic nie znaleziono", text: "Spróbuj innych słów albo wyczyść filtry wyszukiwania." };
  switch (kind) {
    case "inbox": return { icon: "inbox", title: "Skrzynka odbiorcza jest pusta", text: "Nowe wiadomości pojawią się tutaj." };
    case "unread": return { icon: "open", title: "Wszystko przeczytane", text: "Nie masz nieprzeczytanych wiadomości." };
    case "spam": return { icon: "spam", title: "Brak wiadomości w Spamie", text: "Filtr niczego tu nie odłożył." };
    case "trash": return { icon: "trash", title: "Kosz jest pusty" };
    case "sent": return { icon: "send", title: "Brak wysłanych wiadomości" };
    case "drafts": return { icon: "mail", title: "Brak wersji roboczych" };
    default: return { icon: "mail", title: "Ten folder jest pusty" };
  }
}
