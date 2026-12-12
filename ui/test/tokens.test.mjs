// The design tokens (SDD 4.4) and the rule that nothing else names a colour
// or a font (SDD 18.8). Plain Node, no extra dependency.
import test from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const ui = fileURLToPath(new URL("..", import.meta.url));
const src = join(ui, "src");
const tokens = readFileSync(join(src, "styles/tokens.css"), "utf8");

// The SDD 4.4 table: token, Night, Blueprint.
const TABLE = [
  ["ground", "#070B18", "#F4F1EA"],
  ["panel-opaque", "#0F172B", "#FFFFFF"],
  ["text", "#E9EFFB", "#1B2433"],
  ["quiet-text", "#93A3C4", "#5B6678"],
  ["accent", "#FFB84D", "#B8660A"],
  ["depends-on", "#5CC8FF", "#0072B2"],
  ["used-by", "#FF7A6B", "#D55E00"],
  ["handled", "#3FD0B0", "#009E73"],
];
const OPACITY = { night: "90%", blueprint: "92%" };
const CATEGORIES = ["#E69F00", "#56B4E9", "#009E73", "#F0E442", "#0072B2", "#D55E00", "#CC79A7", "#9AA3B2"];

function stripComments(css) {
  return css.replace(/\/\*[\s\S]*?\*\//g, "");
}

// Rules as [selector, body] pairs (no nesting in tokens.css).
function rules(css) {
  const out = [];
  for (const m of stripComments(css).matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    out.push([m[1].trim().replace(/\s+/g, " "), m[2]]);
  }
  return out;
}

function props(body) {
  const out = new Map();
  for (const m of body.matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) out.set(m[1], m[2].trim());
  return out;
}

function themeSet(name) {
  const wanted =
    name === "night" ? [":root, :root[data-theme=\"night\"]"] : [":root[data-theme=\"blueprint\"]"];
  const rule = rules(tokens).find(([sel]) => wanted.includes(sel));
  assert.ok(rule, `no ${name} rule in tokens.css`);
  return props(rule[1]);
}

test("both themes define the eight SDD tokens with the table's values and opacities", () => {
  const night = themeSet("night");
  const blueprint = themeSet("blueprint");
  for (const [name, n, b] of TABLE) {
    assert.equal(night.get(`--${name}`)?.toUpperCase(), n, `night --${name}`);
    assert.equal(blueprint.get(`--${name}`)?.toUpperCase(), b, `blueprint --${name}`);
  }
  assert.equal(night.get("--panel-opacity"), OPACITY.night);
  assert.equal(blueprint.get("--panel-opacity"), OPACITY.blueprint);
});

test("the panel token is the opaque panel colour at the theme's opacity", () => {
  const shared = props(rules(tokens).find(([sel]) => sel === ":root")[1]);
  assert.match(shared.get("--panel"), /^color-mix\(in srgb, var\(--panel-opaque\) var\(--panel-opacity\), transparent\)$/);
});

test("the category colours are Okabe-Ito, with grey in place of black", () => {
  const shared = props(rules(tokens).find(([sel]) => sel === ":root")[1]);
  CATEGORIES.forEach((hex, i) => {
    assert.equal(shared.get(`--cat-${i}`)?.toUpperCase(), hex, `--cat-${i}`);
  });
  assert.equal(shared.has("--cat-8"), false);
});

test("fonts are Plex first, with a generic family only after it; the text scale defaults to 1", () => {
  const shared = props(rules(tokens).find(([sel]) => sel === ":root")[1]);
  assert.match(shared.get("--font-ui"), /^"IBM Plex Sans", sans-serif$/);
  assert.match(shared.get("--font-mono"), /^"IBM Plex Mono", monospace$/);
  assert.equal(shared.get("--text-scale"), "1");
});

function files(dir, out = []) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) files(p, out);
    else out.push(p);
  }
  return out;
}

test("no file under src/ except tokens.css and the self-test rule names a hex colour or a font family", () => {
  const offenders = [];
  for (const file of files(src)) {
    const rel = relative(src, file).replaceAll("\\", "/");
    if (rel === "styles/tokens.css" || rel === "styles/fonts.css") continue;
    if (rel.includes("/fixture") || rel.endsWith(".json") || rel.endsWith(".snap")) continue;
    if (rel === "api/bindings.ts") continue;
    // The tests name colours on purpose.
    if (/\.test\.(ts|tsx|mjs)$/.test(rel)) continue;
    let text = readFileSync(file, "utf8");
    if (rel === "styles.css") {
      // The self-test patch is a fixed colour the shell looks for (config.rs).
      text = text.replace(/\.selftest-patch\s*\{[^}]*\}/, "");
    }
    text = stripComments(text);
    if (/\.(ts|tsx|mjs)$/.test(rel)) text = text.replace(/^\s*\/\/.*$/gm, "").replace(/\s\/\/ .*$/gm, "");
    if (/#[0-9a-fA-F]{3,8}\b/.test(text)) offenders.push(`${rel}: hex colour`);
    if (/rgba?\(|hsla?\(/.test(text)) offenders.push(`${rel}: rgb or hsl colour`);
    if (/font-family\s*:\s*(?!var\()\S/.test(text)) offenders.push(`${rel}: font-family`);
    if (/Plex|system-ui|Segoe|Helvetica|Arial/.test(text)) offenders.push(`${rel}: font name`);
  }
  assert.deepEqual(offenders, []);
});

test("fonts.css names only the bundled Plex files, and only latin and latin-ext woff2", () => {
  const css = stripComments(readFileSync(join(src, "styles/fonts.css"), "utf8"));
  const urls = [...css.matchAll(/url\("([^"]+)"\)/g)].map((m) => m[1]);
  assert.ok(urls.length >= 10);
  for (const u of urls) {
    assert.match(u, /^@fontsource\/ibm-plex-(sans|mono)\/files\/ibm-plex-(sans|mono)-latin(-ext)?-\d{3}-normal\.woff2$/, u);
    assert.ok(!/^(https?:)?\/\//.test(u), `${u} is remote`);
  }
  const faces = [...css.matchAll(/font-family:\s*"([^"]+)";[\s\S]*?font-weight:\s*(\d+);/g)].map((m) => `${m[1]} ${m[2]}`);
  const set = new Set(faces);
  assert.deepEqual(
    [...set].sort(),
    ["IBM Plex Mono 400", "IBM Plex Mono 500", "IBM Plex Sans 400", "IBM Plex Sans 500", "IBM Plex Sans 600"],
  );
});
