import { lazy, Suspense, type ComponentType } from "react";

const waiting: (() => Promise<unknown>)[] = [];

/** Komponent wczytywany dopiero przy pierwszym użyciu (albo wcześniej, przez loadLater). */
export function later<P extends object>(load: () => Promise<ComponentType<P>>): ComponentType<P> {
  const C = lazy(() => load().then((c) => ({ default: c }))) as unknown as ComponentType<P>;
  waiting.push(load);
  return (props: P) => <Suspense fallback={null}><C {...props} /></Suspense>;
}

/** Wczytuje po kolei wszystko, co czeka – po starcie, żeby pierwsze otwarcie okna było natychmiastowe. */
export async function loadLater() {
  for (const f of waiting.splice(0)) {
    await f().catch(() => undefined);
    await new Promise((r) => window.setTimeout(r, 60));
  }
}
