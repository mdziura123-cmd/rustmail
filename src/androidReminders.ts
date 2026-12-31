import { api } from "./api";
import { appLock } from "./appLock";
import { IS_ANDROID } from "./platform";
import { reminderList } from "./recur";

const DAY = 86_400_000;

/** Telefon: przekazuje Androidowi najbliższe przypomnienia z kalendarza jako alarmy (działają przy zamkniętej aplikacji). */
export async function syncReminders(): Promise<void> {
  if (!IS_ANDROID) return;
  const now = Date.now();
  const events = await api.calRange(now - DAY, now + 60 * DAY);
  const hide = appLock.isEnabled();
  await api.remindersSet(reminderList(events, now).map(({ at, startMs, event }) => ({
    at,
    title: hide ? "Przypomnienie z kalendarza" : event.title,
    text: new Date(startMs).toLocaleString("pl-PL", event.allDay
      ? { weekday: "long", day: "numeric", month: "long" }
      : { weekday: "short", day: "numeric", month: "long", hour: "2-digit", minute: "2-digit" }),
  })));
}
