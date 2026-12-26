# Visual Pinball 10.9.0 — release digest

vpx-mcp's digest of the upstream `Changelog.txt` 10.9.0 section (plus the
script-side `Changelog_Scripts.txt` 3.62 and `Changelog.txt`'s "changed since
beta 1/2" notes) at
[commit e1e5aea](https://github.com/vpinball/vpinball/blob/e1e5aeaee36e3db37aeb1190cb6dc9a5a55ef779/docs/Changelog.txt).
It is a summary, not the full log; consult the upstream file for the long tail.

## May need attention when updating from 10.8

- **Input settings must be redefined**: the input system was rewritten (SDL,
  actions with several bindings/combinations, staged flippers, hats as buttons,
  new actions). The old setup is kept so older VPX versions still work.
- **Displays are calibrated physically**: DMD Dot Brightness defaults are now
  0.85 (plasma profiles) and 2 (LED, was 25), segment Brightness 2.5 (was 5),
  DMD Unlit Dot Tint 0x2E2E2E / 0x141414; ancillary displays no longer use a
  Reinhard curve; *Diffuse Glow* default 1 (was 0.1). Values saved by 10.9
  betas may be far too bright.
- **The 'Extra Ball' action is 'Extra Ball / Buy-In'** (default key `2`, was
  `B`); `keyAddBall` is `B` again.
- **Nudging and the plumb** run on the new cabinet model; tilt threshold default
  4° and damping 20%; `NudgePlugIn_*.vbs` files are gone.
- **Plunger sensor handling** was refactored; launches with a velocity sensor
  are about 17% weaker with the usual rest position (1/6 of the range).
- **Physics Profile** per table (10.8 default for old tables, 10.9 for new
  ones) with the conversion wizard; see [physics.md](physics.md).
- **Gates** default to Height 56 and models their brackets; **light radius**
  changes existing shadows slightly; **folders** moved to the platform layout
  with per-version preferences.

## Major features

- **Standalone player** and a wide platform range: Linux, macOS (incl. HiDPI),
  iOS, Android 14+, Raspberry Pi, Meta Quest, Windows, Web (WebAssembly/WebGPU).
- **BGFX is the default flavour**; DX9 and OpenGL are deprecated. DX11 preferred
  on Windows; SSE4.2 CPU required for BGFX.
- **Latency and stability work**: multithreaded engine, *Frame Pacing* is the
  recommended vsync for BGFX, FastFlips, ball position prediction.
- **LiveEditor** is now a full real-time editor (Blender-like UX, dockable
  panes, undo/redo, script pane, part library, reference images, measure mode,
  play tests).
- **Plugin system**: AlphaDMD, AltSound, BAM, B2S (new renderer, default
  backglass), DMDUtil, DOF, FlexDMD, Inspector (web view of game state),
  PinMAME (with alphanumeric fading), PinUp, Remote Control, Nixie, Serum,
  UpscaleDMD, VNI, WMP; plugins may install per user and add in-game UI pages.
- **Mini frontend** (default start): table wheel, media browser, filtering and
  sorting, jukebox mode, YAML themes, media capture; see
  [overview.md](overview.md).
- **In-game UI** replaces the TweakUI and the old dialogs; table options replace
  the VPinMAME DIP/volume/F4/F5 dialogs; a startup wizard sets up display mode,
  physical displays, outputs, cabinet dimensions and table folders.
- **New folder layout** and per-minor-version preferences; one folder per table;
  settings overrides store only real overrides.
- **VPZ table pack** format (preliminary) and `-Convert`, `-CaptureAttract`,
  `-v`, `-WinEdit`, `-LiveEdit`; see [formats.md](formats.md) and
  [overview.md](overview.md).
- **Rendering**: Neutral tonemapper, AgX aligned with Blender/Godot, exposure,
  FAAA, FSAA in VR, Nuance/Lottes CRT filters, LCD profile, pixelated sampling,
  improved environment/light reflections, per-light Light Radius, analytic
  raytraced balls, ball motion blur (BGFX), ball trail, native ball shadows
  option for pre-10.8 tables, backside lighting, normal maps without albedo,
  flasher DMD/segment/video rendering, additive blend 'Modulate' sub-mode,
  state sources, hierarchical part groups with visibility masks and space
  references (VR room vs playfield).
- **HDR output** (BGFX), wide colour gamut, HDR formats, highlight mapping,
  ancillary HDR windows; SDR white/headroom followed live.
- **OpenXR VR/AR**: cabinet fitting to lockbar width/height, controller
  recentering, controller input, spatial sounds, passthrough, panel UI.
- **Nudging**: game controller intent, cabinet sensors with Kalman filtering and
  bias recalibration, velocity+acceleration fusion, cabinet model, plumb in
  physics, visual screen nudge.
- **Plunger**: continuous position estimate, velocity sensor or keyboard-model
  estimate, Pinscape support.
- **Input**: one SDL path, multiple bindings and combinations per action, stick
  and trigger thresholds as buttons, hats, more keyboard layouts, all key events
  broadcast to the script, Windows keys usable, accessibility shortcuts
  disabled during play, xinput.dll no longer needed.
- **Touch**: 13 labelled areas with an optional overlay.
- **Balls** edited from the editor, analytic raytracing, motion blur.
- **Where Used** dialog, **Audit & Fix** dialog (reports errors/quirks, can
  re-encode images/sounds to WebP/EXR/Opus), cross-instance copy/paste, cabinet
  auto-fit at start, quarter-turn viewport rotation, texture compression on by
  default (per-table cache), SDL3 + miniaudio sound (`ogg` preferred, `flac`,
  `opus`), POLE OLE reader.

## Fixes worth knowing

- **Physics**: the long list of 10.9-profile corrections (contacts, friction,
  flippers, ball vs ball, gates/spinners, triggers/kickers) — see
  [physics.md](physics.md). Under both profiles: the gate wire/plate and the
  spinner plate are pushed by the ball; reversed-order walls collide from both
  sides; friction is no longer capped at 1; the glass uses its authored
  elasticity; resting ball detection and hit-event filtering improved; a heavy
  ball no longer sinks through the playfield at a moving plunger tip; a flipper
  precision freeze was fixed.
- **Rendering**: SMAA quality, linear-view-space ambient occlusion, screen-space
  refractions order, endless-loop primitive animation, top faces of
  reversed-order walls, degenerate drag points, tessellation levels, playfield
  side walls under sloped glass, DX9/GL specific fixes, mipmap generation with
  static rendering, corrupted-gamma PNGs, libjpeg-turbo, texture downscale sizes
  (multiples of 4), ASTC 4x4 on GPUs without BC7.
- **Editor**: a long WinUI fix list (zoom, triggers, lights/primitives/EM reels,
  selection, box selection, flasher centres, light sequencer, EM reel defaults,
  collection manager, layer assignment, renaming, Alt menus, tabbing, undo,
  unsaved-changes prompts, script-change markers, undo restoring selection).
- **Robustness**: malformed table/model/image files, invalid table version not
  saved, atomic save via temporary file, UTF-8 and case-insensitive names,
  locale decimal points, large fade-speed startup time, faster loading and image
  conversion with a skippable prepass compression, static parts prerendered over
  several frames.
- **Platform**: Windows 8 minimum (10/11 recommended), Visual Studio 2019+
  (2026 supported), no DirectX9 SDK needed, Windows XP support removed, C++20.

## Script-side changes

See [scripting.md](scripting.md) for the 10.9 script-facing changes and the
core scripts 3.62 (Controller.vbs 1.3, `SolOnAboveZero`, Capcom flipper strength
outputs, cvpmTimer/cvpmSaucer/cvpmTrough/cvpmDropTarget fixes, table options
instead of F4/F5/F6/F12 keys, `CheckScript`/`LoadScript` beside the table,
UltraDMD options as table options).
