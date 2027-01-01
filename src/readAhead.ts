/** Pobieranie następnej wiadomości z wyprzedzeniem (domyślnie włączone; na telefonie tylko w sieci bez limitu danych). */
const KEY = "rm.readahead";
export const prefetchOn = (): boolean => { try { return localStorage.getItem(KEY) !== "0"; } catch { return true; } };
export const setPrefetch = (on: boolean) => { try { localStorage.setItem(KEY, on ? "1" : "0"); } catch { /* pamięć niedostępna */ } };
