// Which backend the page uses. Pure, so it is tested without a page.

export type Choice = { kind: "tauri" } | { kind: "mock"; scenario: string };

/**
 * Inside the shell: always Tauri, whatever the URL says. Elsewhere: the mock,
 * with the scenario from `?mock=<scenario>` (default "small").
 */
export function chooseBackend(inShell: boolean, search: string): Choice {
  if (inShell) return { kind: "tauri" };
  const scenario = new URLSearchParams(search).get("mock");
  return { kind: "mock", scenario: scenario === null || scenario === "" ? "small" : scenario };
}
