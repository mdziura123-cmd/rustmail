/** Wersja na telefon z Androidem (ten sam kod co na komputerze; WebView Androida ma „Android” w nazwie). */
export const IS_ANDROID = typeof navigator !== "undefined" && /Android/i.test(navigator.userAgent);

if (IS_ANDROID && typeof document !== "undefined") document.documentElement.classList.add("is-android");
