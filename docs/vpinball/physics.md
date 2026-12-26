# Visual Pinball 10.9 — physics, nudging, plunger and latency

vpx-mcp's own summary of the upstream physics material. Sources:
`PhysicValues.txt`, `PhysicsPM5.txt`, `Upgrading Table 10.9.0.md`,
`Upgrading Table 10.8.md`, `Changelog.txt` (10.9.0), `Accelerometer Velocity
Input Tech Note.md` / `User Guide.md`, `Plunger Velocity Input Tech Note.md` /
`User Guide.md`, `Open Pinball Device User Guide.md`, `Latency.md`, `Lights.md`
in [upstream docs](https://github.com/vpinball/vpinball/tree/e1e5aeaee36e3db37aeb1190cb6dc9a5a55ef779/docs).

## Units, timestep and the physics engine

- 1 VP unit (VPU) = **0.53975 mm**. A default ball is 50 VPU across (radius 25)
  and 80 g; `BallMass` 1 is that 80 g mass.
- The VP10 engine runs at **1000 Hz** with a **fixed timestep**, simulates ball
  spin, contact and collision friction, sliding-to-rolling transition, and moves
  flippers as rigid bodies driven by the solenoid, the return spring and the
  ball. Physics does not depend on the frame rate.
- Gravity 1 corresponds to Earth gravity at the standard length scale; new
  tables are created with 0.97. Playfield friction 0.075–0.10 controls how
  quickly the ball starts rolling and how strongly spin bends its path.
- Nudge Time (table Physics page, 10 ms units, default 5 = 50 ms) is the swing
  and back-swing time of keyboard nudges, used only by the "VPX 10.8 (cabinet
  model)" keyboard mode.

## Physics profiles (10.8 vs 10.9)

A table chooses its physics behaviour on the Physics page (**Physics Profile**):

- **10.8** — reproduces VPX 10.8, bugs included; tables saved before 10.9 load
  with it so they keep their old feel.
- **10.9** — the corrected engine; new tables use it.

The conversions and figures below come from `Upgrading Table 10.9.0.md`:

- **Flipper inertia** follows the real flipper shape instead of a rod. With
  `k = 3 * I_shape / r²`: dividing Mass by `k` keeps both the 10.8 swing and
  ball response; multiplying Strength by `k` keeps only the 10.8 swing (the
  response then uses the shape). `k` for common flippers:

  | base radius / end radius / length (VPU) | k |
  |---|---|
  | 20.6 / 11.8 / 114.6 (new default, a 3" bat, 147 VPU to the tip) | 0.88 |
  | 21.5 / 13 / 130 (former default) | 0.90 |
  | 20.6 / 11.8 / 117.7 | 0.88 |
  | 25 / 13 / 130 | 0.84 |
  | 15 / 6 / 130 (thin) | 0.75 |
  | 20 / 20 / 130 (wide end) | 1.16 |

- **Wall and rubber friction**: a collision's friction was bounded by the normal
  impulse before the bounce only; 10.9 bounds it by the whole bounce impulse
  (`1 + elasticity` times the old bound). A shallow hit on an elastic rubber
  loses more speed (10° at elasticity 0.8 / friction 0.6: keeps 0.86 instead of
  0.91; 5°: 0.93 vs 0.96; 30°+: unchanged). Dividing friction by
  `1 + elasticity` restores the 10.8 collision friction (exact without falloff)
  but also lowers resting/rolling friction on that part.

- **Gates**: the wire/plate is modelled (a ball is stopped only where the wire
  cannot follow: the closed side of a one-way gate, or against an angle limit).
  The **bracket side plates** of visible gates collide too, reaching 5% of the
  gate length below the axle, so the axle must sit above the ball. A real gate's
  axle is about ball + wire radius (≈52 VPU): **new gates default to Height 56**
  (was 50), and the conversion wizard raises existing gates so the plates clear
  the ball by 1 VPU (50 → 56 for length 100). Invisible gates have no bracket
  collider. A limit of 90° or more lets the ball pass; a lower limit that leaves
  the wire below the ball top stops it (with the gate's own elasticity, friction
  and scatter). `Gate.TwoWay` from script now also opens/closes the closed side.
- **Spinners and gates** mounted high: balls now pass below them; edges and
  contact zones use the actual ball size and the wire/plate height.
- **Kickers**: non-legacy kickers on raised surfaces now capture slow balls
  below `surface height + ball radius * HitAccuracy` (10.8 scaled with the
  surface height); re-check `HitAccuracy` and remove script workarounds.
- **Ball vs ball**: restitution 0.9 (was 0.8), friction (spin exchange), the
  overlap correction splits by mass, a ball locked in a kicker is not moved,
  and resting balls no longer jitter.
- **Contacts**: slow shallow touches, resting-ball support, sliding friction
  (step-length independent), static/dynamic friction on walls, deep-embedded
  slow balls, non-default ball mass and the resting-spin damping heuristic (now
  friction bleeds spin) are fixed; ramp side walls are exact sloped quads;
  reversed (clockwise) walls collide from both sides; friction is no longer
  capped at 1; the glass collider uses its authored elasticity; a rolling ball
  on a flipper gets the full contact friction and is carried by a swinging
  flipper.
- **Triggers and kickers** no longer move the ball forward on Hit/Unhit events
  (scripts relying on trigger timing may need a check).
- Script `Flipper.Mass` is no longer reverted to the editor value when physics
  are refreshed.
- **New part defaults** in 10.9 (loaded tables keep their stored values): gates
  Height 56, Gravity Factor 3 / Damping 0.975 (a gate swings in ~0.35 s instead
  of ~1.3 s); plunger Stroke 141 (3"), Pull Speed 0.25, Release Speed 100 (was
  5 / 80); new physics materials start with the values of a default wall
  (elasticity/friction 0.3); flippers are 20.6 / 114.6 / 11.8 with Mass 1.14,
  Elasticity 0.88, Falloff 0.15, Friction 0.9, Return 0.055; rubbers 0.9 /
  0.17 / 0.9. The template tables use these with Strength 2200 and EOS Torque
  0.75 (no scripted EOS).
- **Nudge and plunger recalibration** in 10.9: the cabinet model was recalibrated
  against real cabinet recordings and the peak acceleration of keyboard and
  gamepad nudges raised from 0.5 g to 0.7 g (nudges move the ball and the plumb
  more); a plunger speed sensor is converted to the travel range from rest to
  full retraction, so launches with a speed sensor are about 17% weaker with the
  usual rest position of 1/6 of the range.

Changing the profile in either editor opens a **conversion wizard** (one undo
step, nothing changes before Apply; not available while tweaking a running
table): introduction, flippers (keep the 10.8 flipper = Mass / k by default,
keep only the 10.8 swing = Strength * k, or use the 10.9 flipper as is), rubbers
(optionally restore 10.8 collision friction), gates (raise the plates, default
on), manual checks (gates, spinners, kickers, global-physics flippers, script
writes to Mass/Strength, `Gate.TwoWay`, `Kicker.HitAccuracy`, nFozzy/Roth and JP
routines) and review, then a list of what to re-test. Going back to 10.8 only
warns about what needs re-tuning. Flippers on a global physics set
(`OverridePhysics`) are not converted.

What to re-test after switching to 10.9: ramps and orbits the ball barely made
(wall friction), cradles, post passes, live and drop catches (flipper friction
and support), captive and Newton balls, locks and troughs (ball vs ball), balls
resting on posts (no spin-damping heuristic), steep ramp sections, lanes beside
gate ends, script logic that depends on trigger timing, and script code that
compensates for a non-default ball mass.

## Values to start from

`PhysicValues.txt` (VPW/nFozzy settings, checked against JP's physics presets);
the flipper and rubber values below assume the 10.8 inertia unless stated:

| Part | Setting | Value |
|---|---|---|
| Playfield | Gravity Constant | 0.97–1.0 |
| | Friction | 0.075+ (higher for slower EM tables) |
| | Elasticity | 0.25 |
| Flipper | Size | a 3" bat reaches 147 VPU: base radius 20.6 / length 114.6 / end radius 11.8 |
| | Mass | 1.0 on the 10.8 profile, **1.14** on the 10.9 profile (same feel, Mass / k) |
| | Strength | 1200–1800 EM, 2200–2800 modern (prefer the lower end) |
| | Elasticity / Falloff | 0.8–0.88 / 0.1–0.15 |
| | Friction | 0.9 |
| | Return Strength | 0.04–0.09 (lower for later eras) |
| | Coil Ramp Up | 0–3 (1 unit ≈ 10 ms to full force) |
| | EOS Torque | 0.6–0.75 over 6–10° (the VPW 0.275–0.3 relies on their scripts) |
| | Scatter Angle | not used by flipper physics |
| Rubber (default) | Elasticity / Falloff / Friction / Scatter | 0.9 / 0.17 / 0.9 / 5 (measured bounce 0.97 at 3.8 VPU/VPT, 0.87 at 16, 0.64 at 56; JP uses 0.25–0.45 falloff for short to long bands) |
| Rubber post | Elasticity / Falloff / Friction / Scatter | 0.9 / 0.15 / 0.9 / 5 |
| Metal side wall | Elasticity / Friction / Scatter | 0.3 / 0.15–0.3 / 5 |
| Metal wire or guide | Elasticity / Friction / Scatter | 0.375–0.5 / 0.1–0.2 / 5 |
| Wood wall | Elasticity / Friction / Scatter | 0.375–0.425 / 0.2–0.3 / 5 |
| Plastic drop target | Elasticity / Friction / Scatter | 0.35–0.4 / 0.15 / 5 |
| Stand-up metal target | Elasticity / Friction / Scatter | 0.3–0.35 / 0.15–0.25 / 5 |

- Scatter Angle (element randomness) multiplies Game Difficulty (0–100%, the
  player can override it): set scatters to 5 and control difficulty with the
  table's Game Difficulty (10–20% or more). Flippers ignore Scatter Angle.
- `PhysicValues.txt` also records jawdax's alternative: gravity 0.8–0.83,
  playfield friction 0.02+, rubbers 0.6 / 0.2 / 0.5–0.6, flipper elasticity
  0.55, friction 0.1–0.2, return 0.058+, coil ramp up 2.4–3.5.
- From `PhysicsPM5.txt` (VP9 → VP10 table conversion): gravity 1, playfield
  friction 0.08–0.10, slope per difficulty (about 6 on modern DMD tables, lower
  for SS and EM), flipper mass 1 (1.14 on 10.9), strength 1000–3000, elasticity
  0.8–0.9, falloff 0.1–0.15, friction 0.9, return 0.04–0.09; the forces of
  plungers, slingshots and bumpers typically need +20–40%; remove BMPR and
  light-tap scripts and velocity helper routines.
- Flipper parameters in detail: Mass is relative to the ball mass; Strength is
  the solenoid torque (twice the mass needs twice the force for the same
  speed); Elasticity Falloff 1.0 halves elasticity at 1 m/s impact; Friction is
  what makes backhands and centre shots work; Return Strength Ratio is the
  spring force relative to the solenoid (at 0.10 the return takes about √10
  times longer); Coil Ramp Up is the time for the coil field to build up and
  fall (hysteresis on release), which makes light taps easier and lowers the
  flipper speed a little.

## Nudging and the plumb (10.9)

10.9 replaced the old acceleration-adding model (which over/under-sampled the
USB stream, needed a "Nudge Filter" that is now removed, and hid a "Gain"
setting in the timestep) with a **cabinet model**: accelerations or velocities
are converted to m/s², filtered by a per-axis Kalman estimator (timestamped
samples, rest detection with bias recalibration), scaled by the sensor's Nudge
Strength and by Cabinet Weight / simulated cabinet mass, and applied to every
moving object as a cabinet (frame) acceleration. There is no Gain setting
anymore.

- **Sources**: game controller nudge (intent from stick moves through the
  cabinet model), cabinet sensors (Intent Sensor or Cabinet Sensor types; the
  Game Controller type has no velocity axes), and digital nudge. Multiple
  sources may be defined; only one is active at a time.
- **Sensor settings** (in-game, Nudge & Tilt Settings): Nudge Sensor Type,
  Side and Front velocity sensors (m/s; Pinscape preset 0.2048 m/s) and optional
  Side/Front acceleration sensors (1/2/4/8 Gravity or a custom scale to m/s²;
  with both mapped VP calibrates the gain between them and combines them), Unit
  scale, Reversed axis, Nudge Strength (0–200%, default 100%), Cabinet Weight
  (Cabinet Sensor only, default 113 kg).
- **Keyboard Nudge Mode**: *VP9* (fixed 5+5 ms push/retract), *VPX 10.8*
  (damped oscillator using the table's Nudge Time), *VPX 10.9* (default: fixed
  25 ms impulses into the cabinet model). Script `Nudge(angle, force)` uses the
  same cabinet model; `NudgeGetCalibration` / `NudgeSetCalibration`,
  `NudgeSensorStatus` and `NudgeTiltStatus` remain available.
- **Plumb simulation** moved into the physics engine; the `NudgePlugIn_*.vbs`
  files are gone. Defaults changed: tilt threshold 4° (was 1°, adjustable up to
  15°), damping 20% (was 100%), so the plumb tilts less easily and swings
  longer. A small overlay fades in near the tilt threshold.
- Visual screen nudge can be driven from sensor nudges (strength / disable in
  the Nudge/Tilt Settings page).

## Plunger input (10.9)

- The mechanical plunger position is rebuilt as a continuous 1 ms estimate from
  the position sensor (Kalman), and the on-screen plunger follows it through the
  table's **Mech Strength** spring; the position is never integrated from speed
  readings.
- Hit speed preference: the external **velocity sensor** when mapped (p.u./s =
  plunger travel lengths per second, positive when retracting; Pinscape preset
  12.5 p.u./s), else an estimate from the last 100 ms of positions — if the
  plunger is more than 10% of its travel forward of the recent apex, VP assumes
  a free release and uses the keyboard-plunger launch model,
  `speed = -(apex - rest) * 100/13`. The speed is rescaled by `(1 - rest)` and
  by the table's **Release Speed / 100** and the plunger mass. Script and
  keyboard `Fire` keep their own internal speed.
- The legacy firing-event detection, the asymetric sensor calibration and the
  position filter are removed.
- Setup: `Plunger Settings` > sensor > **Position sensor**, **Velocity sensor**
  (axis), **Sensor unit** (velocity), **Reversed axis**; the table's plunger
  needs **Mech Plunger** enabled.
- Open Pinball Device inputs appear as named inputs: *Plunger Position*,
  *Plunger Speed*, *Nudge X/Y Acceleration*, *Nudge X/Y Speed* (device
  `OpenPinDev`). OPD is not available on mobile/web; only one unit is supported
  (per-axis last-change-wins, buttons forwarded as press/release). VPX offers a
  default layout on detection; `Input/Device.OpenPinDev.NoAutoLayout` disables
  the offer. Pinball buttons map to the matching actions; up to 32 generic
  buttons appear as Button #1…#32.

## Latency

- **Input latency**: input is polled continuously (target under 1 ms) and fed
  to the engine at 1 ms step precision; the overlay shows average and maximum
  (excluding OS/USB/hardware).
- **Physics/emulation latency**: the PinMAME emulation and the physics run
  continuously, targeting at most 0.5 ms sync difference. **FastFlips**
  (`UseSolenoids = 2` in the VPM core scripts) skips the controller round trip
  for flippers.
- **Visual latency**: preparation, submit, GPU, composition, scanout and display
  stages. Measure with Intel **PresentMon**; the target is a window covering the
  screen (or fullscreen) with `PresentMode` = *Hardware: Independent Flip*. VPX
  renders balls at their predicted display position automatically. BGFX is the
  low-latency flavour; settings: *Frame Pacing* (recommended for BGFX),
  *Vertical Sync*, *Max. Prerendered Frames* 1–3 (default 1), not in VR.
- Under Windows, DXDiag *MPO Caps* should list the flags of the display mode
  (RGB, YUV, HDR, ROTATION) for desktop composition to stay low latency.
