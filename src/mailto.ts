// Adresy mailto: z innych aplikacji (czysta logika – testowana w CI).

export interface Mailto { to: string; cc: string; bcc: string; subject: string; body: string }

const dec = (s: string) => { try { return decodeURIComponent(s); } catch { return s; } };
/** Nagłówek z zewnątrz: jedna linia, bez znaków sterujących. */
// eslint-disable-next-line no-control-regex
const line = (s: string) => s.replace(/[\u0000-\u001f\u007f]+/g, " ").trim();

/** Rozbiera `mailto:`. Inne pola niż odbiorcy, temat i treść (np. `attach`) są pomijane. */
export function parseMailto(url: string): Mailto {
  const out: Mailto = { to: "", cc: "", bcc: "", subject: "", body: "" };
  const m = /^mailto:([^?]*)(?:\?(.*))?$/is.exec(url.trim());
  if (!m) return out;
  const to = [line(dec(m[1]))];
  for (const part of (m[2] ?? "").split("&")) {
    const i = part.indexOf("=");
    if (i < 0) continue;
    const key = part.slice(0, i).toLowerCase(), v = dec(part.slice(i + 1));
    if (key === "to") to.push(line(v));
    else if (key === "cc" || key === "bcc") out[key] = [out[key], line(v)].filter(Boolean).join(", ");
    else if (key === "subject") out.subject = line(v);
    else if (key === "body") out.body = v.replace(/\r\n?/g, "\n");
  }
  out.to = to.filter(Boolean).join(", ");
  return out;
}
