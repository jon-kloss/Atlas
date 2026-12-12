// The M0 sample panels, kept only for the runs that measure them:
// `--overlay-check`, `--bench shell-frame` and the overlay run sheet
// (docs/reports/m0/overlay-run.md). The shell turns them on with
// `samplePanels`; a normal start never shows them.

export function SamplePanels() {
  return (
    <>
      <p className="over-scene">Text drawn by the webview directly over the native scene</p>

      <section className="panel panel-translucent" aria-label="Translucent panel">
        <h2>Translucent panel</h2>
        <p>Panel colour at the theme's panel opacity.</p>
        <p className="quiet">The moving city should show faintly through this panel.</p>
      </section>

      <section className="panel panel-opaque" aria-label="Opaque panel">
        <h2>Opaque panel</h2>
        <p>Panel colour, fully opaque.</p>
        <p className="quiet">Nothing of the city should show through this panel.</p>
      </section>
    </>
  );
}
