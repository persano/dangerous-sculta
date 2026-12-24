# Agent feedback views

Three opt-in views for an agent that corrects a model from images, from [P1ayer-1's fork](https://github.com/P1ayer-1/sculta). All are deterministic and pure Rust.

| Question | Command |
| --- | --- |
| What changed between two versions? | `sculta diff before.sculta after.sculta --out diff.png` |
| What is inside? | `sculta section --plane y=0 --out cut.png file.sculta` |
| What is that face or edge called? | `sculta labels --out labels.png file.sculta` |

Build them with `cargo build --release -p sculta-cli --features views` (the default binary and the WASM package do not include them; a default `sculta` answers with the build hint).

## Diff view

Both scripts are rendered through one shared orthographic camera: green marks added surface, red removed surface, and one line gives the changed fraction and the model-space box of the change. `--sheet` writes `before | after | diff`. `--view` takes a preset or `"frame dir=.. target=.. width=.. px=WxH"`.

Limits: the panels are flat-shaded (not the studio render); it compares depth from one direction, so hidden changes are not seen (diff from a second direction); a single isolated pixel is ignored; materials and colours are not compared.

## Section view

Cuts the shown parts with a plane (`x|y|z[=OFFSET]` or `NX,NY,NZ@OFFSET`), draws the cross-section with a grid and scale bar and prints area, loops, perimeter and bounds per part. `--cutaway PNG` also renders the clipped parts in 3D. One plane per call; a plane that misses every part exits with code 1.

## Labelled view

Numbered face (`F7`) and edge (`E25`) tags with a selector for each, usable in `extrude`, `inset`, `mat`, `color` or `bevel`, and whether it picks exactly the tagged geometry. Selectors can be joined with `&` (`top&z<0.15`) and edges filtered by midpoint (`x>v`, `z<v`); that part of the language is in every build. Re-run after any edit.

## Not ported from that fork

Framed camera flags on `sculta render` (`--camera FILE` already covers it), the `depth`/`normal`/`zebra` passes, and the MCP view strings.
