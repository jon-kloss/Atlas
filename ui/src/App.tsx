// M0 overlay check (#11): two sample panels and a line of text drawn by the
// webview over the natively rendered map. The map itself is never drawn here.
// Input that lands outside the panels goes to the map (#12).

import { InputSurface } from "./input/InputSurface";

export function App() {
  return (
    <main className="overlay">
      <InputSurface />
      <p className="over-scene">
        Text drawn by the webview directly over the native scene
      </p>

      <section className="panel panel-translucent" aria-label="Translucent panel">
        <h2>Translucent panel</h2>
        <p>Night panel colour #0F172B at 90% opacity.</p>
        <p className="quiet">The moving city should show faintly through this panel.</p>
      </section>

      <section className="panel panel-opaque" aria-label="Opaque panel">
        <h2>Opaque panel</h2>
        <p>Night panel colour #0F172B, fully opaque.</p>
        <p className="quiet">Nothing of the city should show through this panel.</p>
      </section>
    </main>
  );
}
