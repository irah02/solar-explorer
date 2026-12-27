# Solar System

A photoreal, interactive 3D orrery for the desktop, built with
[Ripplet](https://github.com/irah02/ripplet) on [GPUI](https://www.gpui.rs).

<p><img src="docs/earth.png" width="420"> <img src="docs/saturn.png" width="420"></p>

```sh
cargo run --release
cargo run --release -- --focus saturn     # start at a body
prime-run cargo run --release              # on NVIDIA Optimus laptops
```

It needs Rust 1.100 or later and, on Linux, the usual GPUI dependencies (Wayland or X11, Vulkan,
fontconfig, xkbcommon). To build against a local Ripplet, copy `.cargo/config.toml.example` to
`.cargo/config.toml`.

## Download

Prebuilt binaries are on the [releases page](https://github.com/irah02/solar-explorer/releases):

* **Windows**: `SolarSystem-windows-x86_64.zip`, then run `solar-explorer.exe`.
* **macOS** (Apple Silicon and Intel): `SolarSystem-macos-universal.zip`. The app isn't notarized by
  Apple, so macOS blocks it the first time. Move `SolarSystem.app` to Applications and try to open
  it, then go to **System Settings → Privacy & Security** and click **Open Anyway**.
* **Linux**: `SolarSystem-linux-x86_64.AppImage`: `chmod +x` it and run it.

## Using it

| | |
|---|---|
| Drag | orbit the camera |
| Scroll | zoom, down to skimming the surface |
| Click a planet, or the rail | fly there |
| ← → | previous / next body |
| Space | pause / resume time |
| N | now: the sky as it is, following the clock |
| Ctrl+Shift+P | every command, by name |
| Esc | back to the overview |

## What's in it

* **The real sky**: planets and the Moon are where they are on the date shown, from their orbital
  elements, starting today. Tests check them against transits, oppositions and eclipses. Live time
  turns Earth to the right hour, so day and night fall where they do outside.
* **Photoreal planets**: per-pixel ray-traced, texture-mapped spheres rendered on all CPU cores
  (rayon) and drawn by GPUI as images, with real axial tilt and spin (Venus and Uranus rotate
  backwards, the Moon is tidally locked).
* **Earth**: day/night terminator with city lights, drifting clouds, sun glint on the oceans, an
  atmosphere halo, city markers and a latitude/longitude readout.
* **Saturn's rings** from the real ring colour/opacity profile, in front of and behind the planet.
* **A camera with a sense of light**: flights arc out and back in, and arrive on the day side so
  the terminator gives each world depth.
* **An atlas, not a dashboard**: serif names (Instrument Serif), monospace figures (IBM Plex Mono),
  one amber accent, and a rail placing every planet at its (square-root) distance from the Sun.

Directions from the Sun are real; distances are square-root compressed and sizes enlarged; true scale would make the planets
invisible. Planet spin is capped at 0.2 days/s so surfaces stay readable at high time warp.

## Install from source (Linux)

```sh
cargo install --path . --locked
install -Dm644 assets/icon.png ~/.local/share/icons/hicolor/256x256/apps/dev.ripplet.SolarExplorer.png
install -Dm644 assets/dev.ripplet.SolarExplorer.desktop -t ~/.local/share/applications/
```

The menu entry launches through `prime-run`; remove that from `Exec=` if you don't use NVIDIA
Optimus.

## AI agents and scripts

`solar-explorer --mcp` lets an agent drive the app: `view.go`, `time.set`, `time.speed`,
`time.live` and `sky.info`. One command from a shell:

```sh
cargo run --release -- --run time.set '{"date": "2025-03-14 06:58"}'   # a total lunar eclipse
```

## How it uses Ripplet

* Signals in context for selection, time rate, notes and the date.
* Each action is one command, which gives it its key, its palette entry and its MCP tool.
* `resource` + `spawn_background` decode the textures off the UI thread.
* `paint::FrameImages` reuses rendered planet images while their inputs are unchanged and frees
  stale GPU textures; planets render at lower resolution while the camera moves.
* `App::font` embeds the typefaces; the overlays are `.cached(...)` components, so the
  60–120 fps scene never re-renders the text.

## Credits

* Planet, ring and star-field textures: [Solar System Scope](https://www.solarsystemscope.com/textures/),
  CC BY 4.0 (`assets/textures/CREDITS.md`).
* Instrument Serif and IBM Plex Mono: SIL Open Font License (`assets/fonts/`).
