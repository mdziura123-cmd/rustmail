import { IS_ANDROID } from "./platform";

/** Powtarzane zadanie. Na telefonie zegar stoi, gdy aplikacji nie widać (bateria), a po powrocie zaległe
 *  zadanie wykonuje się od razu (`keep`: pracuj dalej także w ukryciu, bo coś czeka;
 *  `catchUp: false`: powrót obsługuje już ktoś inny). Na komputerze działa jak setInterval, także w zasobniku. Zwraca funkcję kończącą. */
export function repeat(fn: () => void, ms: number, { keep, catchUp = true }: { keep?: () => Promise<boolean>; catchUp?: boolean } = {}): () => void {
  if (!IS_ANDROID) {
    const t = window.setInterval(fn, ms);
    return () => window.clearInterval(t);
  }
  let t = 0;
  let last = Date.now();
  let ended = false;
  const run = () => { last = Date.now(); fn(); };
  const apply = () => {
    window.clearInterval(t);
    if (document.visibilityState === "hidden") {
      if (!keep) return;
      void keep().catch(() => false).then((k) => {
        if (k && !ended && document.visibilityState === "hidden") { window.clearInterval(t); t = window.setInterval(run, ms); }
      });
      return;
    }
    if (catchUp && Date.now() - last >= ms) run();
    t = window.setInterval(run, ms);
  };
  apply();
  document.addEventListener("visibilitychange", apply);
  return () => { ended = true; window.clearInterval(t); document.removeEventListener("visibilitychange", apply); };
}
