// Dokłada do projektu Androida (wygenerowanego przez `tauri android init`) kod RustMail:
// most do systemu (Kotlin), uprawnienia, FileProvider dla aktualizacji i reguły ProGuard.
// Uruchamiane w CI po `tauri android init --ci`, przed `tauri android build`.
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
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
copyFileSync(join(src, "RustMailPlugin.kt"), join(pkgDir, "RustMailPlugin.kt"));

// 2. Ścieżki FileProvidera.
const xmlDir = join(app, "src/main/res/xml");
mkdirSync(xmlDir, { recursive: true });
copyFileSync(join(src, "rustmail_updates.xml"), join(xmlDir, "rustmail_updates.xml"));

// 3. Manifest: uprawnienia i FileProvider.
const mf = join(app, "src/main/AndroidManifest.xml");
let m = readFileSync(mf, "utf8");
const perms = [
  "android.permission.INTERNET",
  "android.permission.POST_NOTIFICATIONS",
  "android.permission.REQUEST_INSTALL_PACKAGES",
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
    </application>`;
  const i = m.lastIndexOf("</application>");
  if (i < 0) throw new Error("Nieoczekiwany AndroidManifest.xml");
  m = m.slice(0, i) + provider.trimStart() + m.slice(i + "</application>".length);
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
