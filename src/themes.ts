/** Motywy kolorystyczne. Wszystkie kolory są jednolite (bez przezroczystości i rozmycia). */

export type ThemeId =
  | "auto" | "light" | "dark" | "proton" | "proton-dark" | "blue" | "solarized-light" | "solarized-dark"
  | "energy" | "navy" | "navy-dark" | "graphite" | "graphite-dark" | "forest" | "burgundy";

export type Mode = "light" | "dark";

export const THEMES: { id: ThemeId; label: string; mode: Mode | null }[] = [
  { id: "auto", label: "Systemowy (jasny/ciemny)", mode: null },
  { id: "light", label: "Jasny", mode: "light" },
  { id: "dark", label: "Ciemny", mode: "dark" },
  { id: "energy", label: "Oszczędny – czysta czerń (mniej baterii)", mode: "dark" },
  { id: "proton", label: "Proton – fiolet i biel", mode: "light" },
  { id: "proton-dark", label: "Proton ciemny", mode: "dark" },
  { id: "blue", label: "Błękit i biel", mode: "light" },
  { id: "solarized-light", label: "Solarized jasny", mode: "light" },
  { id: "solarized-dark", label: "Solarized ciemny", mode: "dark" },
  { id: "navy", label: "Biurowy – granat i biel", mode: "light" },
  { id: "navy-dark", label: "Biurowy – granat ciemny", mode: "dark" },
  { id: "graphite", label: "Biurowy – grafit jasny", mode: "light" },
  { id: "graphite-dark", label: "Biurowy – grafit ciemny", mode: "dark" },
  { id: "forest", label: "Biurowy – butelkowa zieleń", mode: "light" },
  { id: "burgundy", label: "Biurowy – bordo", mode: "light" },
];

export function isThemeId(s: string | null | undefined): s is ThemeId {
  return THEMES.some((t) => t.id === s);
}

/** Motyw faktycznie użyty na ekranie (dla „Systemowego” wybierany wg ustawienia systemu). */
export function resolveTheme(id: ThemeId, systemDark: boolean): { id: Exclude<ThemeId, "auto">; mode: Mode } {
  if (id === "auto") return systemDark ? { id: "dark", mode: "dark" } : { id: "light", mode: "light" };
  const t = THEMES.find((x) => x.id === id);
  return { id: id as Exclude<ThemeId, "auto">, mode: t?.mode ?? "light" };
}
