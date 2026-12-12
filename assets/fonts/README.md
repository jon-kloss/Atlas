# Bundled fonts

SDD 4.4: IBM Plex Sans for interface text and district names, IBM Plex Mono
for paths and code. Licence: SIL Open Font License 1.1, `OFL.txt` beside
these files (decision 0028: OFL-1.1 is accepted for font files only).

| File | Version | Source |
| --- | --- | --- |
| `IBMPlexSans-Regular.ttf` | IBM Plex Sans 1.1.0 | GitHub release `@ibm/plex-sans@1.1.0` of IBM/plex, `ibm-plex-sans.zip`, `ibm-plex-sans/fonts/complete/ttf/` (SHA-256 `975dcda37d80f038dcd143c22e33ca2d97a0cc5a929aace1c749153b0fe1afa5`) |
| `IBMPlexMono-Regular.ttf` | IBM Plex Mono 2.5.0 | GitHub release `@ibm/plex-mono@2.5.0` of IBM/plex, `ibm-plex-mono.zip`, `ibm-plex-mono/fonts/complete/ttf/` (SHA-256 `7c6fbddca4b700be918f5f6183d9bd4464fa427fe435f0b480d77fe2bb8c5a43`) |

`OFL.txt` is the `LICENSE.txt` of both release zips (identical).

The renderer does not read these files at run time: `atlas-fontbake` bakes
them into `crates/atlas-render/assets/text/` (`cargo run --release -p
atlas-fontbake`), and only the test suites read the TTFs.
