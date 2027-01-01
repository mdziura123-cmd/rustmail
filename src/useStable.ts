import { useMemo, useRef } from "react";

/** Funkcje o stałych odwołaniach, które zawsze wywołują najnowszą wersję podaną przy ostatnim rysowaniu.
 *  Elementy w `memo` nie rysują się przez nie na nowo. Zestaw nazw nie może się zmieniać. */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export function useStable<T extends Record<string, (...args: any[]) => unknown>>(fns: T): T {
  const ref = useRef(fns);
  ref.current = fns;
  return useMemo(() => Object.fromEntries(Object.keys(ref.current).map((k) => [k, (...args: unknown[]) => ref.current[k](...args)])) as T, []);
}
