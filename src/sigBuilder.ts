// Kreator stopki firmowej: z pól (imię, stanowisko, firma, telefon, strona) składa równą stopkę tekstową.
// Czysta logika – testowana w CI. Separator „-- ” dodaje sam program przy wstawianiu podpisu.

export interface SigFields { name: string; title: string; company: string; phone: string; mobile: string; email: string; web: string; address: string }
export const EMPTY_SIG: SigFields = { name: "", title: "", company: "", phone: "", mobile: "", email: "", web: "", address: "" };

const clean = (s: string) => s.replace(/[\r\n\t]+/g, " ").replace(/\s{2,}/g, " ").trim();

/** Numer telefonu w czytelnej postaci: „+48 600 100 200”, „22 123 45 67”. Inne zapisy zostają bez zmian. */
export function formatPhone(raw: string): string {
  const t = clean(raw);
  const digits = t.replace(/[^\d+]/g, "");
  const pl = /^(?:\+48|0048)?(\d{9})$/.exec(digits);
  if (!pl) return t;
  const n = pl[1];
  const intl = /^(\+48|0048)/.test(digits) ? "+48 " : "";
  // komórki: 3-3-3, stacjonarne (zaczynają się od numeru kierunkowego 12–95, a nie od 4–8 jak komórki): 2-3-2-2
  return /^[4-8]/.test(n) ? `${intl}${n.slice(0, 3)} ${n.slice(3, 6)} ${n.slice(6)}` : `${intl}${n.slice(0, 2)} ${n.slice(2, 5)} ${n.slice(5, 7)} ${n.slice(7)}`;
}

/** Stopka z wypełnionych pól; puste pola są pomijane. */
export function buildSignature(f: SigFields): string {
  const lines: string[] = [];
  const name = clean(f.name);
  if (name) lines.push(name);
  const role = [clean(f.title), clean(f.company)].filter(Boolean).join(" | ");
  if (role) lines.push(role);
  const phones = [f.phone && "tel. " + formatPhone(f.phone), f.mobile && "kom. " + formatPhone(f.mobile)].filter(Boolean).join(" · ");
  if (phones) lines.push(phones);
  const contact = [clean(f.email), clean(f.web).replace(/^https?:\/\//i, "").replace(/\/$/, "")].filter(Boolean).join(" · ");
  if (contact) lines.push(contact);
  if (clean(f.address)) lines.push(clean(f.address));
  return lines.join("\n");
}
