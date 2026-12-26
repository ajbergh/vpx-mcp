# Visual Pinball 10.9 — scripting and the VPM core scripts

vpx-mcp's own summary of the upstream scripting material. The full API surface
(names, types, signatures) is in [api.md](api.md). Sources: `Script API
Reference.md`, `CommandReference.txt`, `Scripts.txt`, `Changelog_Scripts.txt`,
`Upgrading Table 10.8.md`, `Upgrading Table 10.9.0.md`, `Changelog.txt`
(10.9.0) in [upstream docs](https://github.com/vpinball/vpinball/tree/e1e5aeaee36e3db37aeb1190cb6dc9a5a55ef779/docs).

## The script model

- A table embeds a **VBScript** program. A file named like the table with a
  `.vbs` extension next to the `.vpx` **overrides the embedded script** — the
  usual reason a script edit "does nothing".
- Table script: global code runs first (constants, `Option Explicit`), then VPX
  calls event procedures on the table and its parts:
  `TableName_Init`, `TableName_KeyDown(keycode)`, `TableName_KeyUp(keycode)`,
  `TableName_Timer`, `TableName_OptionEvent(...)`, `TableName_Paused` /
  `_UnPaused` / `_Exit`, part events (`<Part>_Hit`, `<Part>_Unhit`,
  `<Part>_Slingshot_Hit`, `<Part>_Timer`, `<Part>_Init`, `<Part>_Animate` since
  10.8, …).
- Since 10.8 the script may adjust **static parts** during initialization and
  `_Init` events (they are prerendered afterwards). 10.9 prerenders static parts
  over several frames and adds `DisableStaticPrerendering`.
- **Time**: `*GameTime` (ms, the usual animation clock), `*PreciseGameTime`
  (seconds, added for emulation synchronisation), `*SystemTime` (ms),
  `*FrameIndex` (frame counter), `*NightDay` (0..100 user setting).
- **Input**: the key code globals (`*LeftFlipperKey`, `*RightFlipperKey`,
  `*StagedLeftFlipperKey`, `*StagedRightFlipperKey`, `*PlungerKey`,
  `*StartGameKey`, `*AddCreditKey`, `*AddCreditKey2`, `*LeftTiltKey`,
  `*RightTiltKey`, `*CenterTiltKey`, `*MechanicalTilt`, `*ExitGame`,
  `*LeftMagnaSave`, `*RightMagnaSave`, `*LockbarKey`, `*JoyCustomKey(i)`,
  `*VPXActionKey(i)`) identify the **actions** that were pressed. In 10.9 every
  raw key event is also delivered to the script, separately from the named
  action event.
- **Environment**: `PlatformOS`, `PlatformCPU`, `PlatformBits`, `RenderingMode`,
  `ShowDT`, `ShowFSS`, `WindowWidth`, `WindowHeight`, `Setting(section, key)`
  for ini values, `GetCustomParam(n)` for `-c1 … -c9`, and the path helpers
  `UserDirectory`, `TablesDirectory`, `MusicDirectory`, `ScriptsDirectory`.
- **Version**: `Version`, `VPBuildVersion`, `VersionMajor`, `VersionMinor`,
  `VersionRevision`.
- **Sound**: `PlaySound(name, loopcount, volume 0..1, pan -1..1, randompitch
  0..1, pitch, useexisting, restart, front_rear_fade)`, `StopSound`,
  `PlayMusic(name, volume)`, `MusicVolume`, `EndMusic`. A negative loop count
  loops forever; `useexisting` reuses a voice; `restart` restarts it.
- **DMD**: `DMDWidth`, `DMDHeight`, `DMDPixels` (byte values, gamma space) and
  `DMDColoredPixels` (long RGB values, sRGB) push a display to the table's own
  DMD rendering; `UseVPMDMD` / `UseVPMColoredDMD` in the controller script feed
  these from PinMAME.
- **Materials from script**: `UpdateMaterial(name, wrapLighting, roughness,
  glossyImageLerp, thickness, edge, edgeAlpha, opacity, base, glossy, clearcoat,
  isMetal, opacityActive, elasticity, elasticityFalloff, friction,
  scatterAngle)`, `GetMaterial(...)`, `UpdateMaterialPhysics(name, elasticity,
  elasticityFalloff, friction, scatterAngle)`, `GetMaterialPhysics(...)`,
  `MaterialColor(name, color)`.
- **Persistence**: `LoadValue(table, name, value)` / `SaveValue(...)` (stored
  under the `user` folder; legacy `VPReg.stg` still read), serial port helpers
  (`GetSerialDevices`, `OpenSerial`, `SetupSerial`, `ReadSerial`,
  `WriteSerial`), `LoadTexture(imageName, fileName)`, `GetTextFile`,
  `PushNotification(message, durationMs, reuseId)`, `ShowCursor`,
  `FireKnocker(count)`, `QuitPlayer(closeType)`, `GetBalls`, `GetElements`,
  `GetElementByName`.
- **Nudge/tilt**: `Nudge(angle, force)` (cabinet model since 10.9),
  `NudgeGetCalibration`/`NudgeSetCalibration(xMax, yMax, xGain, yGain,
  deadZone, tiltSensitivity)`, `NudgeSensorStatus`, `NudgeTiltStatus`.
- The upstream *CommandReference.txt* is an older ("v0.99") reference kept
  current for 10.9 additions; the maintained reference is `Script API
  Reference.md`, whose surface [api.md](api.md) indexes.

## The VPM core scripts (Controller.vbs, core.vbs, system scripts)

ROM tables load the VPM scripts through `GetTextFile` + `ExecuteGlobal`; the
canonical header (from `Scripts.txt`):

```vbscript
Option Explicit          ' recommended
Randomize                ' recommended
On Error Resume Next
ExecuteGlobal GetTextFile("Controller.vbs")
On Error Goto 0
Dim UseVPMDMD            ' or UseVPMColoredDMD / UseVPMModSol, before LoadVPM
LoadVPM "02000000", "xxx.vbs", 3.58   ' min VPinMAME, system script, core scripts version
Const cGameName = "xxxx"      ' PinMAME ROM set name
Const UseSolenoids = 2        ' 2 enables FastFlips, otherwise True
Const UseLamps = True
Set LampCallback   = GetRef("UpdateMultipleLamps")
Set GICallback     = GetRef("UpdateGI")    ' on/off
Set GICallback2    = GetRef("UpdateGI")    ' numeric 0..8 dimming GI
Set MotorCallback  = GetRef("UpdateMotors")

Sub Table1_Init
    vpmInit Me
    With Controller : .GameName = cGameName : .Run : End With
    vpmNudge.TiltSwitch = swTilt : vpmNudge.Sensitivity = 5
    vpmNudge.TiltObj = Array(Bumper1, Bumper2, LeftslingShot, RightslingShot)
    vpmCreateEvents colSwObjects     ' triggers, targets, …
    vpmMapLights    colLamps         ' lamps
    Set bsTrough = New cvpmTrough    ' or cvpmBallStack (legacy), cvpmSaucer
    bsTrough.InitNoTrough BallRelease, swOuthole, 90, 2
End Sub
```

- **Variables the table fills in**: `SolCallback(i)` (solenoid handlers),
  `SolModCallback(i)` with `UseVPMModSol` (`True`/1 = modulated 0..255;
  `2` = physical outputs as 0..1, also `Lights().State`),
  `SolOnAboveZero(i)` (solenoids whose `SolCallback` turns on at any value
  above 0 instead of 0.5), `Lights()`, `LampCallback`, `GICallback`,
  `GICallback2`, `MotorCallback`, `PDLedCallback` (with `UsePdbLeds`).
- **Constants used**: `UseSolenoids`, `UseLamps`, `UseVPMModSol`,
  `UseVPMDMD` / `UseVPMColoredDMD`, `UseVPMNVRAM` (`NVRAMCallback` delivers
  location / new value / old value), `BallSize`, `BallMass` (default 50 VPU and
  1 = 80 g; `BallMass = BallSize^3 / 125000`), `B2SOff`, sound names
  (`SSolenoidOn/Off`, `SFlipperOn/Off`, `SCoin`), `ExtraKeyHelp`.
- **Classes**: `cvpmTimer` (`vpmTimer`: `PulseSwitch`, `AddTimer`,
  `AddTimer2`, `Reset`), `cvpmTrough` (`InitSwitches`, `InitExit`,
  `InitEntrySounds`, `InitExitSounds`, `CreateEvents`, `MaxBallsPerKick`,
  `MaxSlotsPerKick`, `Balls`, `Reset`), `cvpmSaucer` (`InitKicker`,
  `InitAltKick`, `CreateEvents`, `HasBall`, `solOut`, `solOutAlt`),
  `cvpmBallStack` (legacy), `cvpmDropTarget` (`InitDrop`, `CreateEvents`,
  `SolHit`, `SolUnHit`, `SolDropDown`, `SolDropUp`), `cvpmMagnet`,
  `cvpmTurnTable`, `cvpmMech`, `cvpmCaptiveBall`, `cvpmVLock`, `cvpmDips`
  (table options), `cvpmImpulseP`, `cvpmNudge` (`vpmNudge`), `cvpmFlips2`
  (FastFlips, not used directly).
- **Handlers**: `vpmSolFlipper`, `vpmSolDiverter`, `vpmSolWall`,
  `vpmSolToggleWall`, `vpmSolToggleObj`, `vpmSolAutoPlunger`, `vpmSolGate`,
  `vpmSolSound`, `vpmFlasher`, `vpmCreateEvents`, `cpmCreateLights`,
  `vpMin`/`vpMax`, `CheckScript`/`LoadScript` (search beside the table, then the
  VPX script folders).
- **Options**: `cvpmDips` declares checkboxes and groups; 10.9 shows them as
  **table options in the in-game UI** (the old VPinMAME dialog is gone) and
  syncs dip switches through `vpmOptionEvent`. The hardcoded F4/F5/F6/F12 keys
  were removed from the system scripts: display lock/size and VPinMAME volume
  are table options, and `keyFront` follows the *Extra Ball / Buy-In* action
  (default `2`; `keyAddBall` is `B` again).
- **FastFlips**: `UseSolenoids = 2` with `vpmInit Me`; `vpmFlips` is wired up by
  the system scripts (WPC Fliptronics, Data East/early Sega, Whitestar, SAM and
  Capcom support varies, see `WPC.vbs`). Staged flippers are supported by all
  system scripts, with the staged keys defined in `VPMKeys.vbs`.
- **Plugin controllers**: 10.9 ships plugins (AlphaDMD, AltSound, BAM, B2S,
  DMDUtil, DOF, FlexDMD, Inspector, PinMAME, PinUp, Remote Control, Nixie,
  Serum, UpscaleDMD, VNI, WMP). The PinMAME plugin falls back to a registered
  VPinMAME installation's folders when no `pinmame` folder sits next to the
  table; the B2S plugin is the default backglass renderer.

## Script-facing changes in 10.9

- **Input**: the input system was rewritten (SDL everywhere, actions with
  multiple bindings and combinations, staged flippers on one button, hats and
  trigger thresholds as buttons). Existing key/joystick mappings must be redone;
  all key events reach the script; Escape is a normal action (Exit Game).
- **Table options** replace the VPinMAME dip dialog, volume and F4/F5 keys; a
  changed DIP that needs a restart shows a notice.
- **Nudge**: `Nudge` and keyboard nudge drive the cabinet model; the plumb is
  simulated in physics; `NudgePlugIn_*.vbs` files are obsolete.
- **Physics** changes reach scripts through `Flipper.Mass` (no longer reverted),
  `Gate.TwoWay` (also opens/closes the closed side of a one-way gate),
  `Kicker.HitAccuracy` semantics on raised surfaces, and trigger/kicker event
  timing (the ball is no longer moved forward on Hit/Unhit).
- **Removed/deprecated**: `VideoCap` on flashers (reported by the table audit),
  'Fake' stereo, the legacy OpenVR.
- **Texts and names**: table texts are stored as UTF-8 (older files read as
  Windows-1252); element and material names are matched case-insensitively;
  image/sound names differing only by case are reported at load.
- **Core scripts 3.62** (`Changelog_Scripts.txt`): `SolOnAboveZero` added (the
  Capcom flipper coils use it under `UseVPMModSol`), Capcom flipper outputs
  report the flipper strength while on, `cvpmTimer` fixes (`PulseSw` double
  closure, callbacks after an error, `AddTimer2` object ids), `cvpmSaucer`
  external-kicker fix, `cvpmTrough`/`cvpmSaucer` restore switches on
  `vpmTimer.Reset`, `cvpmDropTarget.SolUnhit` fixes walls, `cvpmDips` > 100
  items, `vpmInit` no longer swallows flipper setup errors, `CheckScript`/
  `LoadScript` search beside the table, `Controller.vbs` 1.3, and
  `UltraDMD_Options.vbs` 1.1 moving the UltraDMD options to table options.
- From 10.8 (for tables coming from 10.7): the `Animate` event replaces
  timer-driven visual sync, reflections moved to probes, alpha-blended playfield
  transparency, cutouts without Active materials, per-flasher DMDs, primitive
  depth masking, and the light fading modes.
