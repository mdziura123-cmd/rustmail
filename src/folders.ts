/** Rola folderu na serwerze; nazwy i ikony pokazywane w panelu bocznym. */
export type FolderId = "inbox" | "sent" | "drafts" | "spam" | "trash" | "archive";

export interface Folder {
  id: FolderId;
  label: string;
  icon: string; // dane ścieżki SVG (viewBox 24x24)
}

export const FOLDERS: Folder[] = [
  { id: "inbox", label: "Odebrane", icon: "M3 13l3-8h12l3 8v6H3z M3 13h5l1 2h6l1-2h5" },
  { id: "sent", label: "Wysłane", icon: "M3 11l18-8-8 18-2-8z" },
  { id: "drafts", label: "Wersje robocze", icon: "M4 20h4L20 8l-4-4L4 16z" },
  { id: "spam", label: "Spam", icon: "M12 3l9 16H3z M12 10v4 M12 17v.01" },
  { id: "trash", label: "Kosz", icon: "M4 7h16 M9 7V4h6v3 M6 7l1 13h10l1-13" },
  { id: "archive", label: "Archiwum", icon: "M3 4h18v4H3z M5 8v12h14V8 M10 12h4" },
];
