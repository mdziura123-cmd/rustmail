// Testy czystej logiki interfejsu (bez Reacta i Tauri): kompilacja wybranych modułów do CommonJS
// i uruchomienie wbudowanego w Node.js runnera testów. Strefa czasowa jest stała, żeby daty dawały te same wyniki.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const tsc = process.env.TSC || require.resolve("typescript/bin/tsc");
const out = "node_modules/.rustmail-tests";
fs.rmSync(out, { recursive: true, force: true });
execFileSync(process.execPath, [tsc, "-p", "tsconfig.test.json"], { stdio: "inherit" });
fs.writeFileSync(path.join(out, "package.json"), '{ "type": "commonjs" }\n');
const files = fs.readdirSync("tests").filter((f) => f.endsWith(".test.cjs")).sort().map((f) => path.join("tests", f));
execFileSync(process.execPath, ["--test", ...files], { stdio: "inherit", env: { ...process.env, TZ: "Europe/Warsaw" } });
