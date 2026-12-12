# End-to-end tests of the web layer (#204)

Playwright drives Chromium against the app built with the mock backend (no
native shell). Decision 0033.

- Run: `pnpm --dir ui e2e` (first time on a machine: `pnpm --dir ui exec playwright install chromium`).
  It builds into `target/e2e/dist` and serves it with the shell's content security
  policy, read from `crates/atlas-app/tauri.conf.json`.
- Report: `target/e2e/report/` (open `index.html`). Screenshots from `shot(name)`
  are in `target/e2e/results/<test>/`. Traces are kept only for failed tests.
- Reference images for `toHaveScreenshot` are in `e2e/__screenshots__/`. They
  are drawn by the CI image and compared only when `CI` is set (another machine
  draws text edges differently). To update one, take the `-actual.png` from the
  `e2e-report` artifact of a CI run and commit it.
- A cloud container that already has a Chromium whose version differs from the
  pinned Playwright: `ATLAS_E2E_CHROMIUM=<path to chrome> pnpm --dir ui e2e`.
- Any console error, page error, failed request or HTTP 4xx/5xx fails the test.
  Text is set in the app's own bundled IBM Plex files, so screenshots do not
  depend on the machine's fonts.

## Adding a test

A UI story adds one `e2e/<name>.spec.ts` that imports `test` and `expect` from
`./fixtures`: `open(scenario)` opens `/?mock=<scenario>`, `shot(name)` keeps a
screenshot for the gallery, `window.__atlasApi` (after `await
import("/e2eApi.js")`) is the page's API client.
