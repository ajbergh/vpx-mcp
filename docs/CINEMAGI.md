# Baked light for VPX tables: VLM + CinemaGI

Operational summary of the baked-light method read from the maintainer's copy of
`VLM-CinemaGI-Guide-r2z2.zip` (guide revision `r2z2`, read on 26 December 2026),
plus exactly what `--cinemagi-plan` turns into static checks. Nothing from that
folder is copied into this repository: the guide text and its scripts carry no
licence statement, and the VLM add-on inside it is GPL, by Vincent Bousquet.

## What the method is

VPX light objects draw a glow over the playfield; they do not cast shadows,
bounce or light a ramp. The method works the light out ahead of time, in
Blender, **one lamp at a time**, stores it as images, and adds those images in
the game, each as bright as its lamp.

| Name | What it is |
|---|---|
| **VLM** | VPX Light Mapper, Vincent Bousquet's Blender add-on. Here it is used **only to import** the table's walls, ramps and rubbers; its own full-table bake from the player's camera is an alternative, not a second layer on the same parts |
| **The bake scripts** | drive Blender Cycles directly, one render per lamp |
| **LuxCore** | a second renderer for light focused by moulded plastic (inserts, pop caps) |
| **CinemaGI** | `CinemaGI.vbs`, plain VBScript pasted at the end of the table script: it plays the baked layers from the live lamp levels |

- The bake decides **where** light falls; the lamp decides **when, what colour
  and how bright**. Light adds up, so 80 single-lamp renders mix in any
  combination and no combination is ever baked.
- Everything is rendered **white** and tinted live, and the playfield is
  rendered white too (its art is multiplied in later), so new art needs no new
  render.
- The guide's tool versions: Blender 5.1, Python 3.14, vpxtool 0.33.8,
  pyluxcore 2.11.2, VPX 10.9, VPMU 1.3.0 for ROM tables, an NVIDIA RTX card for
  the scripts as written (LuxCore runs on the processor).

## The job in order

1. **Unpack** the table (`vpxtool extract`). A `.vbs` beside the table overrides
   the one inside it.
2. **List the lamps** from the manual's lamp table and location drawing (number,
   name, colour, type, position), write a CSV and count per type against the
   manual's own totals. Coil-driven flashers sit in the coil table; cabinet and
   backbox lamps are marked so nobody bakes them. Lamp heights and bulb types
   come from the playfield parts drawing.
3. **Tie the lamps to the ROM** or to the table's own rules. Four numberings
   meet — the manual's lamp id, the board address, the emulator's number and
   the table light name. The service-menu single-lamp test settles doubts; the
   guide's `lamp_audit.py` compares manual, binds and a real play log, and every
   line it prints needs an answer.
4. **Build the Blender scene**: import walls, ramps, rubbers and targets with
   VLM's importer, add primitives from the `.obj` files vpxtool writes, scale
   1 unit = 0.00053975 m with VPX's Y toward the player as `-Y`, build materials
   the way VPX multiplies a part's image with its material colour, and check the
   import against the table data (a mirrored or shifted ramp ruins every render
   after it). Leave out the glass, the flippers, hidden parts and **all
   painted-on light** (glow flashers, light pools, fake reflections, older
   lightmaps): baked in, that light appears twice. Bake the pose the game starts
   in.
5. **Smoke test**: two tiny renders, then one insert, one GI string and one
   flasher at low size all the way into VPX. Fix the pipeline while it costs
   seconds.
6. **Bake the playfield light** (one render per lamp, orthographic camera of
   exactly the playfield size, everything else hidden from the camera but still
   blocking light), make layers, add CinemaGI, play it. **Set the light levels
   and compare with gameplay video before the long bakes**: it often shows a
   wrong bulb position.
7. Then the **inserts**, **3D parts and movers**, **caps and clear plastic**, in
   that order of visible gain. Preview every new look small and get it approved
   before rendering large; nearly every wasted hour comes from skipping that.

## Numbers to start from

The guide marks these as starting points to tune by eye, not laws.

- **Fades** (up, down): LED insert 20/55 ms, LED flasher 8/40, LED GI 35/90,
  old-style bulb 45/140. Shorten them when the ROM already sends smooth fades.
- **Playfield renders**: GI and flashers at 4096, inserts at 2048; 96 samples,
  adaptive threshold 0.018, denoised; indirect clamp 3; world black except the
  `Room` light; lamp colour white; EXR half float, linear, never PNG. Test for
  leaks first: every light off must render exactly zero. Relative power inside
  one group matters, absolute power does not.
- **Layers**: `layer = ink(art) × light × exposure`,
  `ink = .71 × art + .29 × its grey` (real ink is never pure, and a little grey
  keeps saturated lamps visible), then a soft shoulder
  `layer / (1 + .95 × layer)` so pools do not clip. Take most of the GI off the
  lens areas (start 76%), crop every layer to where its light lands, and make
  each layer a flat additive flasher 0.5 units above the playfield.
- **Inserts**: the sparkle is the plastic under the print. A block 11.8 units
  (6 mm) thick, IOR 1.49, 1.5% smaller at the bottom, ribs 1.5 units deep with
  frosting .09, lamp 17 units under ribs (24 under frosting) of radius 3.2, two
  lamps from a length-to-width ratio of 1.45 and three from 2.4. Cycles and
  LuxCore combined: `cycles × (1 − mix + mix × clamp(lux, .4, 2.2))`, mix .6 for
  clear lenses and .75 for printed ones. LuxCore: `LIGHTCPU`, `RANDOM`, depth
  12, no pixel filter, small blur; its time limit is wall-clock time, so never
  run two at once. Fit every insert outline to the printed art, not to the
  table's light.
- **Tints in linear**: white 1,1,1; amber 1,.10,.004; yellow 1,.82,.05; lime
  .86,1,.04; light blue .10,.72,1; red 1,.04,.02.
- **Deep colours need gain**: a white bake tinted deep red or blue loses most
  of its light while the real LEDs are bright. The guide's fitted GI trims were
  3.4 to 4.0 for red and blue against 0.8 for the white string.
- **Light levels**, one change at a time from the player's view in a dark room:
  everything off (room around 30% of a normally lit table, keep a floor near
  15%); self-lit parts (`BlendDisableLighting`) so the table can go dark; the
  table's own lights (GI at 0, insert lights around 15% or 0 where a baked lens
  replaces them); white GI alone (bright pools about 7 to 8 times the middle
  tones; 4 times looked flat); coloured GI each alone then mixed; inserts
  against GI; flashers clearly brighter for a very short time; air sheets and
  bloom last and less than expected. Keep one tone mapper (Reinhard) for all
  comparisons, and never darken with black overlays.

## The runtime contract

`CinemaGI.vbs` is table-independent VBScript. The table supplies `GcLevel(n)`,
`GcBindAll()` and `GcFollow()`, and calls `GcInit` once after its lamps exist,
`GcInput n` where a lamp level changes, `GcFrame` once per frame and `GcApply`
after an option changed.

| Layer | Call |
|---|---|
| Projector | `GcBind key, projector, kind, trim, colour, fadeUp, fadeDown, Array(lamps)` |
| Part or mover shell | `GcPart key, layer, strength, gate` |
| Lens | `GcLensAdd key, object, strength` |
| Air sheet | `GcAirSheet key, object` |
| The table's own light | `GcTableLight key, object, isGI` |
| Flasher | `GcIsFlasher key` (follows flash strength instead of output) |

`kind` is 0 for one lamp with a fixed colour, 1 for an RGB lamp with three lamp
numbers and live colour, 2 for a GI string with one lamp and its gel colour, and
3 for RGB hardware shown in one fixed colour. `GcBind` silently turns an RGB
bind with fewer than three lamps into kind 0 and keeps only the first lamp
number of a non-RGB bind; a second bind on the same key is refused and counted
as a bad line. Limits in the script: 256 lamp slots, 64 part or shell layers per
lamp, 4 air sheets and 4 lenses per lamp, 1001 table lights. The log must say
`CinemaGI: <n> lamps bound, … 0 bad lines`.

How a level reaches a layer: `level = level + (target − level) × (1 − exp(−time
/ fade ms))`; the projector gets `IntensityScale = level × trim × output`, a
part or shell `Opacity = 100 × min(1, level × trim × output × strength)`, a lens
`level × lens option × strength` (output does not touch it), an air sheet
`level × trim × output × air option`. The last colour is kept at level 0 so a
lamp fades out in its own colour.

Three things the guide learned the hard way: read `Controller.ChangedLamps`
exactly once per update (reading it clears it, and lamps "randomly" stay dark);
check whether a feed reports 0/1 or 0..255; and if a feed briefly reports many
lit lamps as 0 for about 25 ms (a flicker roughly every 20 s), hold back zeros
for 60 ms when 20 or more lit lamps go off in one batch.

## Pitfalls

| You see | Likely cause |
|---|---|
| Lamps randomly stay dark | `ChangedLamps` read twice |
| Everything twice as bright, or pale | the table's own lights or painted glows still on |
| The table never gets dark | self-lit parts, or a fixed glow in the script |
| GI only right around the bulbs | bulbs inside walls |
| Light beside an insert's graphic | outline taken from the light, not the art |
| Colours too deep | tinted twice |
| Colours orange or lavender | a screen colour used as linear light |
| Black specks or a flickering surface | layer and part at the same height |
| Clear plastic looks milky | diffuse layer on a clear body |
| Ghost of an old part | it is still in a baked group layer |
| Colour jumps when a lamp goes off | colour cleared at level 0 |
| A script change does nothing | a `.vbs` beside the table, or a static part |
| A scene change does nothing | an old render was kept (force it by name) |
| Dark for minutes after starting | the game is booting or waits in its setup menu |
| Playfield turns white | graphics memory full |
| `leds = Array(leds(0))` changes nothing | VBScript locks the array while reading it |
| A lamp key is not found | dictionary keys of different types; convert with `CLng` |

## Final checks on the real player

The lamp audit has an answer for every line and the log says 0 bad lines; each
lamp alone lands in the right place with the right colour and nothing leaks
through walls; all off is dark but readable and all on does not clip; switching
CinemaGI off and on again works and the table's own lights come back; every
insert is checked enlarged, lit and unlit; the same looks are measured against
the video before and after the last change; mover light moves and hides with its
part; a full game including multiball has no flicker, no stuck lamps and a
steady frame rate; the release has no debug console, no `.vbs` beside the table,
no ROM and no video frames; credits and permissions are in place.

## What vpx-mcp checks, and what stays manual

`--cinemagi-plan` implements the parts of the above that are facts about a plan
or a script (see `docs/DEVELOPMENT.md`, "CinemaGI lighting plans"): the
`GcBindAll` block generated with the guide's fade defaults, the runtime limits
and silent failure modes, the tint colour space, the manual lamp audit with
answerable exceptions, and the host-script rules (`ChangedLamps` once, `GcInit`
once, `GcFrame`, `GcInput`, `GcApply`, the three host definitions).

**Not claimed:** no render, no image decode, no frame rate and no lit player
session. The Blender scene, the Cycles and LuxCore bakes, the layers, the insert
outlines, the light levels and every look comparison need the table's own media,
an RTX card and a human eye; the guide's folder holds no table, ROM, manual or
video for that reason.

