import type { CalPrefill } from "./Calendar";

export function parseCalPrefill(raw: string | null): CalPrefill | null {
  if (!raw) return null;
  try {
    const v: unknown = JSON.parse(raw);
    if (!v || typeof v !== "object") return null;
    const o = v as Record<string, unknown>;
    if (typeof o.title !== "string" || typeof o.date !== "string" || !/^\d{4}-\d{2}-\d{2}$/.test(o.date)) return null;
    return {
      title: o.title.slice(0, 120),
      notes: typeof o.notes === "string" ? o.notes.slice(0, 2000) : "",
      date: o.date,
      time: typeof o.time === "string" && /^\d{2}:\d{2}$/.test(o.time) ? o.time : undefined,
    };
  } catch { return null; }
}
