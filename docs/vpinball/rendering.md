# Visual Pinball 10.9 — lights, rendering, stereo, VR and mobile

vpx-mcp's own summary of the upstream rendering material. Sources: `Lights.md`,
`Stereo.md`, `VR.md`, `Mobile.md`, `View Setup.md`, `Upgrading Table 10.8.md`,
`Upgrading Table 10.9.0.md`, `Changelog.txt` (10.9.0), `Latency.md` in
[upstream docs](https://github.com/vpinball/vpinball/tree/e1e5aeaee36e3db37aeb1190cb6dc9a5a55ef779/docs).

## Lights

- VPX renders a light as a **lightmap**: a flat surface for the range the light
  illuminates — an opaque surface for **Classic** lights, a transparent additive
  surface for **Halo** lights. A light in 'None' rendering mode draws no
  lightmap but can still reflect on balls.
- **Custom lightmaps** are Flasher or Primitive objects whose `lightmap`
  property names a light; their opacity follows the light's intensity ratio.
  This is how 10.9 tables replace table light objects with baked or animated
  layers.
- **Fading** has three modes: *Incandescent* (physical filament temperature
  model, tints the light slightly red as it cools, temperature readable from
  script), *None* (`LED (None)`, instant), *Linear* (interpolated at the chosen
  speed). A script-side custom fader should use *None*.
- **Shadows**: VPX only supports dynamic shadows between balls and lightmaps
  (lights, or flashers/primitives used as lightmaps), enabled per light with
  *Raytraced Ball Shadows*. For pre-10.8 tables the heuristic
  `Player.LegacyTableBallShadows` (default off) enables them on selected
  lights. The shadow is raytraced between the ball and the light source defined
  in the editor (the light's surface offset by its Z).
- **Light Radius** (new in 10.9) is the radius of the light-emitting surface:
  it sets both the size of the light spot reflected on balls and the softness of
  the raytraced shadows. Default: 0.45 × the bulb mesh size for bulbs, 10 VPU for
  other lights. Tables saved before 10.9 keep that default, so their shadows
  change slightly (softer for inserts, sharper for small bulbs); setting 5
  restores the old shadows.
- **Reflections**: light reflections on balls are rendered when enabled on the
  light. 10.9 reflects lights on balls according to bulb size and distance,
  picks the brightest nearby lights (off lights ignored) and no longer doubles
  inserts already reflected from the playfield.
- **Painted light is not modelled**: light objects do not light walls, ramps or
  primitives and have no shadows of their own; a table that wants real shadowing
  and bounce needs baked layers (see `docs/CINEMAGI.md`).

## Materials, reflection probes and static parts (10.8 → 10.9)

- **Reflection probes** (10.8) replaced playfield-only reflections: two
  rendering passes evaluate reflected incoming light, then draw the object with
  it. Reflections work in VR and free cameras, respect the playfield's real
  geometry (no reflections across a hole), can be applied to any part, and gain
  a roughness parameter for blurry reflections. The default playfield gets a
  probe automatically; a `playfield_mesh` primitive from an older table gets a
  default probe.
- **Playfield transparency**: alpha-blended transparency is supported since
  10.8 (the alpha mask property stays for compatibility and should be 1).
  `playfield_mesh` primitives behave like any other primitive, including
  *Disable Lighting From Below*; cutouts and lower playfields no longer need an
  'Active' material.
- **Primitive depth masking** can be disabled per primitive (needed for
  transparent primitives drawing fake shadows or self-overlapping plastic ramps).
- **Ball rendering**: equirectangular ball maps (view dependent) instead of
  sphere maps; 10.9 raytraces balls analytically per pixel (no mesh facets), adds
  optional true motion blur (BGFX, not VR/headtracking), an improved ball trail
  with strength control, and predicts ball positions for the display time. Balls
  can be created and edited from the editor since 10.9.
- **Flashers** (10.9) render DMD, segment and video displays: choose the
  rendering mode per flasher, then a render profile (Neon Plasma DMD, VFD, CRT,
  …) for the light source, with glass tint/roughness and light position. Segment
  flashers are max-blended. Flashers may sit on the desktop backdrop (replacing
  textbox DMDs there). *Additive Blend* gained a second sub-mode that darkens
  what is behind (Modulate) to fake Fresnel-like reflections.
- **State sources**: lights, flashers, primitives, triggers and textboxes can
  link their state to a shared state source URI (plugin or external controller).
- **Static parts** are prerendered over several frames (not one blocking pass);
  scripts may update static parts during initialization and Init events since
  10.8. `DisableStaticPrerendering` exists as a script global.
- **Normal maps**: backside lighting added, and normal mapping works on parts
  without an albedo texture.

## Tone mapping, HDR, anti-aliasing and filtering (10.9)

- Tonemappers: **Neutral** (keeps sRGB colours authentic), **AgX** (now matches
  Blender/Godot; the punchy and golden variants were removed), plus the older
  curves. 10.9 adds a global **exposure** property.
- **Anti-aliasing**: new **FAAA** post-process mode; supersampling (FSAA) now
  uses bicubic downsampling and is used in VR (replacing the VR resolution
  factor); MSAA is available in BGFX; SMAA was fixed in 10.9.
- **CRT texture filtering**: *Nuance* and *Lottes* mask modes (with
  oversampling), a LCD display profile, and a `pixelated` sampling mode; also in
  the ScoreView plugin.
- **Display brightness** (10.9): DMD and segment displays are calibrated
  physically (1.0 = SDR white ≈ 200 nits): plasma DMD 50 fL (170 cd/m²), LED
  DMD 100 fL, plasma digits 100/210 fL at 1/16 and 1/7 multiplexing. Defaults:
  DMD Dot Brightness 0.85 (plasma) / 2 (LED), segment Brightness 2.5, DMD Unlit
  Dot Tint 0x2E2E2E (plasma) / 0x141414 (LED), Diffuse Glow 1. Values saved by
  betas may be far too bright (scale DMD by ~1/25, segments by ~1/2, or clear
  them).
- **Ancillary displays** no longer use a Reinhard curve (it compressed DMD
  shades); colours are kept, only clipped at white or the HDR peak. A *Color
  Fade* profile setting can fade towards white when the output cannot reach the
  brightness.
- **HDR output** (BGFX: DX11/12, Vulkan on Windows/Linux, Metal on macOS):
  *Wide Color Gamut* in the video settings; a tonemapper bypass, an exposure
  multiplier, SDR white level and HDR headroom followed live, macOS EDR headroom
  with SDR white at 100 nits, *HDR Output Format* (HDR10 with scRGB fallback, or
  scRGB preferred), *HDR Highlight Mapping* (ITU-R BT.2390 per component, hue
  preserving, or custom spline), *HDR Ancillary Windows*, *Color Managed SDR
  Output* (macOS). Switching HDR in the OS needs a player restart.
- **Performance and memory**: texture compression is enabled by default on BGFX
  (BC7/BC1/BC3, ASTC/ETC2 on mobile, BC6H for HDR, RGB9E5/RG11B10F otherwise),
  cached per table under `cache/<table>/`, and aware of free GPU memory;
  DX9/GL have it disabled. The loading screen can skip the prepass compression.
  `-LessCPUthreads` limits parallel work. The performance overlay (F11) shows
  framerate, profiling and flipper latency. 10.9 logs late flips (key to flipper
  move over 10 ms) with a timing breakdown.

## Stereo rendering

Stereo (3D TV, anaglyph glasses, or a VR headset) renders one image per eye; the
legacy DX9 flavour does not support it. Mode: `Player.Stereo3D` (F12 > Stereo
Settings); F10 toggles it, in VR F10 cycles the desktop display.

- **Anaglyph filters**: None, Dubois, Deghost, Luminance (default). Luminance
  calibrates against your glasses/display/eyes (the *Calibrate* wizard in F12,
  6 steps: flipper buttons adjust brightness, magna buttons move between steps)
  and, with *Anaglyph Dyn. Desat* (0–100%, default 100%), suppresses retinal
  rivalry. Best anaglyph results need a *Window* view setup with uniform X/Y/Z
  scaling.
- **3D TV**: rotated cabinets may need rotated passive glasses (circular
  polarisation usually works; some active sets cannot be rotated).
- The old "Fake" 3D mode is removed in 10.9; anaglyph/stereo calibration was
  refined further.

## VR and mixed reality (OpenXR)

- VR is provided through **OpenXR** only in 10.9 (BGFX; OpenVR removed).
  Windows: Meta Quest Link, Virtual Desktop or SteamVR as the active runtime.
  Linux: WiVRn. macOS 14+: OXRSys over USB. Enable the **VR** combo in the
  toolbar (`PlayerVR.AskToTurnOn = 0`), connect the headset first.
- **Space references**: *Room* (real world, unscaled; room models must be real
  scale) and *Playfield* (simulation space: cabinet + playfield + feet scaled so
  the lockbar matches a target width, positioned so the lockbar lands at the
  target height, inclined by the slope; only this space supports physics).
  Authoring: put parts in layers/part groups with a space reference (VR room in
  *Room*, the machine in *Playfield*); the default table holds a standard WPC
  cabinet example.
- **Positioning**: `PlayerVR.RoomYaw`, `RoomOffsetX/Y/Z` (app/session),
  `OverrideLockbarWidth/Height` with `Player.LockbarWidth/Height` (custom
  lockbar, also used by the cabinet preview), per-table `PlayerVR.TableOffsetY/Z`
  (lockbar distance, glass height), `PlayerVR.SeatedTilt` (view only). In play
  the *View move* keys and *Align VR view* (Keypad 5) nudge/recentre the room;
  *Align VR view using controllers* matches the virtual lockbar to two
  controllers and can measure the lockbar width
  (`PlayerVR.ControllerCabWidthOffset`, `ControllerCabYOffset`,
  `ControllerCabZOffset`).
- **In VR** the in-game UI is a world-fixed panel used with controller pointing;
  non-interactive overlays are drawn on the glass; controllers can be input
  sources (thumbstick nudge, plunger) and position the table; sounds are
  spatialised; the desktop window can show black, the scene, the playfield or
  one eye; the player no longer pauses when the desktop window loses focus.
- **AR**: colour-keyed passthrough (Virtual Desktop etc.: key full black with
  the lowest tolerance, enable *Color Keyed Passthrough* =
  `PlayerVR.UsePassthroughColor`, use a table without a full room) or native
  passthrough on Quest (`XR_FB_passthrough`).
- Legacy OpenVR, external window capture and the `VideoCap` flasher script API
  were removed in 10.9; backglass/score view/topper are plugin-rendered flashers
  (a plugin-rendered backglass flasher can be added to non-VR tables).

## Mobile (iOS, Android, Meta Quest, web)

- Same engine; tables come from the community. iOS 26.6+, Android 13+ (64-bit),
  Quest (sideload the Quest APK: developer mode + `adb install`).
- **Touch**: 13 labelled areas (top strip: coin left quarter, extra ball second
  quarter, menu right half; upper half left/right nudge; lower left/right
  flippers; lower middle nudge forward; below the flippers left/right magna
  save; bottom middle lockbar; bottom left start; bottom right plunger), shown
  with names for a few seconds on the first starts and toggleable in the in-game
  menu; haptics for flippers, bumpers and slingshots with a strength setting in
  Input Settings.
- Keyboards and controllers work and are remappable in Input Settings (default
  controller: triggers flippers, right stick plunger, B start, Y coin, left stick
  nudge, Back menu).
- The in-game menu is the desktop one; *Save Globally* or *Save as Table
  Override*. The ScoreView/Backglass displays can be shown as a small window over
  the playfield when the table provides them (`Display Settings` > ScoreView
  Display, enable, width/height/position).
- App settings: appearance, graphics backend (Android: OpenGL ES or Vulkan),
  storage (Android: internal or custom folder), external DMD (ZeDMD-WiFi direct,
  or DMDServer for ZeDMD USB and Pixelcade), web server, *Force VR Rendering
  Mode* (for tables that only draw their backbox/cabinet in VR), log/settings
  viewer, reset.
- On Android the first launch copies assets into the app files; app data lives in
  `/data/data/org.vpinball.vpinball_bgfx/files/`. A table with its files can be
  shipped as `.vpxz` (zip renamed) and unpacked in the web file manager.
- A ROM table without its `pinmame/roms/<rom>.zip` shows a blank display after
  the coin sound; a table that takes no coins may need a reset (restart, or key
  7 / D-pad left); a quiet ROM table keeps its volume in the machine menu
  (keyboard: End opens the coin door, 8/9 change volume).
