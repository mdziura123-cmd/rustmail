import { api } from "./api";

/** Drukuje otwartą wiadomość lub rozmowę. Systemowe okno drukowania pozwala też zapisać PDF („Drukuj do pliku”).
 *  Na wydruk trafia tylko czytnik – resztę ukrywają style @media print. */
export async function printReader(onError?: (m: string) => void) {
  try {
    await api.printPage();
  } catch {
    try { window.print(); } catch { onError?.("Drukowanie nie jest dostępne w tym systemie."); }
  }
}
