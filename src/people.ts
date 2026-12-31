// Czysta logika o osobach: inicjały, kolor kółka, firma z domeny adresu (testowana w CI).
const COLORS = ["#2f6db5", "#0f8a7e", "#7a4fc4", "#b8562b", "#5b7f2a", "#a23b6c", "#3b6f8f", "#8a6d1d", "#5c5fb8", "#9a4a3a"];

/** Inicjały z nazwy („Anna Nowak” → AN, „biuro@firma.pl” → B). */
export function initials(name: string): string {
  const clean = name.replace(/<[^>]*>/g, "").replace(/["'()[\]]/g, "").trim();
  const base = clean.includes("@") && !clean.includes(" ") ? clean.split("@")[0] : clean;
  const words = base.split(/[\s._-]+/).filter((w) => /\p{L}|\d/u.test(w));
  if (words.length === 0) return "?";
  const first = [...words[0]].find((c) => /\p{L}|\d/u.test(c)) ?? "?";
  const second = words.length > 1 ? [...words[words.length - 1]].find((c) => /\p{L}|\d/u.test(c)) ?? "" : "";
  return (first + second).toUpperCase();
}

/** Sama nazwa nadawcy do listy („"Pyszne.pl" <no-reply@x.pl>” → Pyszne.pl); bez nazwy – adres. */
export function senderName(from: string): string {
  const name = from.replace(/\s*<[^>]*>?\s*$/, "").trim().replace(/^"(.*)"$/, "$1").replace(/\\(["\\])/g, "$1").trim();
  return name || from.replace(/^\s*<|>\s*$/g, "").trim() || from;
}

/** Stały kolor dla adresu (prosty skrót tekstu). */
export function colorFor(key: string): string {
  let h = 0;
  for (const c of key.toLowerCase()) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return COLORS[h % COLORS.length];
}

const FREE = new Set([
  "gmail.com", "googlemail.com", "wp.pl", "o2.pl", "onet.pl", "onet.eu", "op.pl", "interia.pl", "interia.eu", "poczta.fm",
  "gazeta.pl", "tlen.pl", "vp.pl", "yahoo.com", "outlook.com", "hotmail.com", "live.com", "icloud.com", "me.com",
  "proton.me", "protonmail.com", "gmx.com", "gmx.net", "aol.com",
]);

/** Firma z domeny adresu („anna@firma-abc.pl” → „firma-abc.pl”); pusta dla skrzynek prywatnych. */
export function companyOf(email: string): string {
  const d = email.split("@")[1]?.toLowerCase().trim() ?? "";
  return d && !FREE.has(d) ? d : "";
}

