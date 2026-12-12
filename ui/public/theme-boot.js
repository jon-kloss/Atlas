// Runs before the first paint, as a classic script in <head>: puts the
// theme the shell started with on <html>, so a Blueprint start never shows
// Night first (the page's own module script runs after the first paint
// opportunity). Same-origin, so the content security policy allows it. Kept
// in step with applyTheme in src/theme.ts; src/theme.dom.test.tsx runs it.
(function () {
  try {
    var shell = window.__ATLAS_SHELL__;
    var theme = shell && shell.theme === "blueprint" ? "blueprint" : "night";
    document.documentElement.dataset.theme = theme;
  } catch (e) {
    // Night is the default in tokens.css.
  }
})();
