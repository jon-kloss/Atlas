// Builds the web map's WebAssembly module (#16) into ui/public/webmap/:
//   1. cargo build -p atlas-web --target wasm32-unknown-unknown --release
//   2. wasm-bindgen --target web (wasm-bindgen-cli, same version as the
//      wasm-bindgen crate in Cargo.lock: 0.2.130)
// Usage: pnpm --dir ui webmap:wasm [--debug]
// Fails with the install command when the CLI version differs.
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
// The CLI must be exactly the version of the wasm-bindgen crate in Cargo.lock.
const lock = readFileSync(join(root, "Cargo.lock"), "utf8");
const locked = /\[\[package\]\]\nname = "wasm-bindgen"\nversion = "([^"]+)"/.exec(lock);
if (!locked) {
  console.error("wasm-bindgen is not in Cargo.lock");
  process.exit(1);
}
const WASM_BINDGEN_VERSION = locked[1];
const debug = process.argv.includes("--debug");
const profile = debug ? "debug" : "release";

function run(cmd, args) {
  console.log(`> ${cmd} ${args.join(" ")}`);
  const r = spawnSync(cmd, args, { cwd: root, stdio: "inherit" });
  if (r.error) {
    console.error(`could not run ${cmd}: ${r.error.message}`);
    process.exit(1);
  }
  if (r.status !== 0) process.exit(r.status ?? 1);
}

const version = spawnSync("wasm-bindgen", ["--version"], { encoding: "utf8" });
const found = version.error ? null : version.stdout.trim().split(/\s+/)[1];
if (found !== WASM_BINDGEN_VERSION) {
  console.error(
    `wasm-bindgen ${WASM_BINDGEN_VERSION} is needed (found: ${
      version.error ? "none" : version.stdout.trim()
    }).\nInstall it once with: cargo install wasm-bindgen-cli --version ${WASM_BINDGEN_VERSION} --locked`,
  );
  process.exit(1);
}

const cargoArgs = ["build", "--locked", "-p", "atlas-web", "--target", "wasm32-unknown-unknown"];
if (!debug) cargoArgs.push("--release");
run("cargo", cargoArgs);

const wasm = join(root, "target", "wasm32-unknown-unknown", profile, "atlas_web.wasm");
const out = join(root, "ui", "public", "webmap");
mkdirSync(out, { recursive: true });
run("wasm-bindgen", ["--target", "web", "--no-typescript", "--out-dir", out, wasm]);
const size = statSync(join(out, "atlas_web_bg.wasm")).size;
console.log(`wrote ${out} (atlas_web_bg.wasm: ${size} bytes, ${profile})`);
