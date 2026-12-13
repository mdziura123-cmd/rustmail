// Kółko z inicjałami nadawcy (jak w programach biurowych). Kolor zależy od adresu, więc ta sama osoba ma zawsze
// ten sam kolor. Pełne kolory, bez zdjęć z internetu (nic nie jest pobierane).
import { colorFor, initials } from "./people";

export function Avatar({ name, email, size = 32, className }: { name: string; email?: string; size?: number; className?: string }) {
  const text = initials(name || email || "?");
  return (
    <span className={"avatar" + (className ? " " + className : "")} aria-hidden="true"
      style={{ width: size, height: size, fontSize: Math.round(size * 0.4), background: colorFor(email || name || "?") }}>
      {text}
    </span>
  );
}
