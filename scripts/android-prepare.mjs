// Dokłada do projektu Androida (wygenerowanego przez `tauri android init`) kod RustMail:
// most do systemu (Kotlin), uprawnienia, FileProvider dla aktualizacji i reguły ProGuard.
// Uruchamiane w CI po `tauri android init --ci`, przed `tauri android build`.
import { copyFileSync, cpSync, existsSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const root = new URL("..", import.meta.url).pathname;
const gen = join(root, "src-tauri/gen/android");
const app = join(gen, "app");
const src = join(root, "src-tauri/android");
if (!existsSync(app)) throw new Error("Brak projektu Androida – najpierw `tauri android init`.");

function find(dir, name) {
  for (const e of readdirSync(dir)) {
    const p = join(dir, e);
    if (statSync(p).isDirectory()) { const r = find(p, name); if (r) return r; }
    else if (e === name) return p;
  }
  return null;
}

// 1. Kotlin obok MainActivity (ten sam pakiet pl.rustmail.app).
const main = find(join(app, "src/main"), "MainActivity.kt");
if (!main) throw new Error("Nie znaleziono MainActivity.kt");
const pkgDir = main.slice(0, main.lastIndexOf("/"));
for (const f of ["RustMailPlugin.kt", "Background.kt", "Bio.kt", "Share.kt", "Widget.kt"]) copyFileSync(join(src, f), join(pkgDir, f));

// 2. Zasoby: ścieżki FileProvidera i wygląd widżetu.
cpSync(join(src, "res"), join(app, "src/main/res"), { recursive: true });

// 3. Manifest: uprawnienia i FileProvider.
const mf = join(app, "src/main/AndroidManifest.xml");
let m = readFileSync(mf, "utf8");
const perms = [
  "android.permission.INTERNET",
  "android.permission.POST_NOTIFICATIONS",
  "android.permission.REQUEST_INSTALL_PACKAGES",
  // Praca w tle (sprawdzanie poczty) i przypomnienia z kalendarza o dokładnej godzinie.
  "android.permission.ACCESS_NETWORK_STATE",
  "android.permission.FOREGROUND_SERVICE",
  "android.permission.FOREGROUND_SERVICE_SPECIAL_USE",
  "android.permission.RECEIVE_BOOT_COMPLETED",
  "android.permission.WAKE_LOCK",
  "android.permission.REQUEST_IGNORE_BATTERY_OPTIMIZATIONS",
  "android.permission.USE_EXACT_ALARM",
  "android.permission.SCHEDULE_EXACT_ALARM",
  // Odblokowanie aplikacji odciskiem palca.
  "android.permission.USE_BIOMETRIC",
];
for (const p of perms) {
  if (!m.includes(`"${p}"`)) m = m.replace(/<application/, `<uses-permission android:name="${p}" />\n    <application`);
}
if (!m.includes("rustmail_updates")) {
  const provider = `
        <provider
            android:name="pl.rustmail.app.UpdateFileProvider"
            android:authorities="\${applicationId}.updates"
            android:exported="false"
            android:grantUriPermissions="true">
            <meta-data
                android:name="android.support.FILE_PROVIDER_PATHS"
                android:resource="@xml/rustmail_updates" />
        </provider>
        <!-- Osobny proces: zamknięcie okna kończy proces aplikacji razem z silnikiem Tauri. -->
        <service android:name="pl.rustmail.app.MailService" android:process=":bg" android:exported="false"
            android:foregroundServiceType="specialUse">
            <property android:name="android.app.PROPERTY_SPECIAL_USE_FGS_SUBTYPE"
                android:value="Stałe połączenie IMAP z serwerem poczty (natychmiastowe powiadomienia)" />
        </service>
        <service android:name="pl.rustmail.app.MailJob" android:process=":bg" android:exported="false"
            android:permission="android.permission.BIND_JOB_SERVICE" />
        <receiver android:name="pl.rustmail.app.MailWidget" android:process=":bg" android:exported="false"
            android:label="RustMail">
            <intent-filter>
                <action android:name="android.appwidget.action.APPWIDGET_UPDATE" />
            </intent-filter>
            <meta-data android:name="android.appwidget.provider" android:resource="@xml/rm_widget_info" />
        </receiver>
        <receiver android:name="pl.rustmail.app.ReminderReceiver" android:process=":bg" android:exported="false" />
        <receiver android:name="pl.rustmail.app.StartReceiver" android:process=":bg" android:exported="false">
            <intent-filter>
                <action android:name="android.intent.action.BOOT_COMPLETED" />
                <action android:name="android.intent.action.MY_PACKAGE_REPLACED" />
            </intent-filter>
        </receiver>
    </application>`;
  const i = m.lastIndexOf("</application>");
  if (i < 0) throw new Error("Nieoczekiwany AndroidManifest.xml");
  m = m.slice(0, i) + provider.trimStart() + m.slice(i + "</application>".length);
}
// „Udostępnij” z innych aplikacji i linki mailto otwierają główne okno (nowa wiadomość).
if (!m.includes("android.intent.action.SEND_MULTIPLE")) {
  const i = m.indexOf("</activity>");
  if (i < 0 || !m.slice(0, i).includes('android:launchMode="singleTask"')) throw new Error("Nieoczekiwane główne okno w AndroidManifest.xml");
  const filters = `    <intent-filter>
                <action android:name="android.intent.action.SEND" />
                <action android:name="android.intent.action.SEND_MULTIPLE" />
                <category android:name="android.intent.category.DEFAULT" />
                <data android:mimeType="*/*" />
            </intent-filter>
            <intent-filter>
                <action android:name="android.intent.action.SENDTO" />
                <action android:name="android.intent.action.VIEW" />
                <category android:name="android.intent.category.DEFAULT" />
                <category android:name="android.intent.category.BROWSABLE" />
                <data android:scheme="mailto" />
            </intent-filter>
        `;
  m = m.slice(0, i) + filters + m.slice(i);
}
// Dwa wpisy tej samej klasy: Android rejestruje tylko pierwszy, a drugi przestaje działać bez ostrzeżenia.
const names = [...m.matchAll(/<provider[^>]*?android:name="([^"]+)"/g)].map((x) => x[1]);
const dup = names.find((n, i) => names.indexOf(n) !== i);
if (dup) throw new Error("Powtórzony provider w AndroidManifest.xml: " + dup);
writeFileSync(mf, m);

// 4. ProGuard: klasy wołane przez Tauri po nazwie nie mogą zostać usunięte ani przemianowane.
const pg = join(app, "proguard-rules.pro");
const rule = "\n-keep class pl.rustmail.app.** { *; }\n";
const cur = existsSync(pg) ? readFileSync(pg, "utf8") : "";
if (!cur.includes("pl.rustmail.app.**")) writeFileSync(pg, cur + rule);

console.log("Projekt Androida przygotowany:", pkgDir);
