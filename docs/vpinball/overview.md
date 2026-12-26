# Visual Pinball 10.9 — overview

vpx-mcp's own reference for how Visual Pinball X 10.9 works, written for agents
and maintainers. It is derived from the upstream documentation in
`vpinball/vpinball` `docs/` at commit `e1e5aeaee36e3db37aeb1190cb6dc9a5a55ef779`
(25 December 2026); see [README.md](README.md) for sources and licence. Upstream
links below point at that commit; the linked files hold the full detail.

Sources for this chapter: `README.md`, `Build Differences.md`, `FileLayout.md`,
`Command Line.md`, `CommandLineParameters.txt`, `RegistryKeys.txt`,
`Hotkeys.txt`, `LiveUI.md`, `Frontend.md`, `View Setup.md`, `Stereo.md`,
`Lights.md`, `Latency.md`, `VR.md`, `Mobile.md`, `VPZ File Format.md` in
[upstream docs](https://github.com/vpinball/vpinball/tree/e1e5aeaee36e3db37aeb1190cb6dc9a5a55ef779/docs).

## Flavours and builds

| Flavour | State in 10.9 | Notes |
|---|---|---|
| **BGFX** | default, actively developed | BGFX renders through Vulkan, Metal, DirectX 11/12 and OpenGL/GLES; adds OpenXR VR/AR, HDR output (DX11/12, Vulkan, Metal), real stereo, texture compression (BC7/BC1/BC3, ASTC/ETC2, BC6H), VRR, multithreaded engine (render decoupled from simulation), extra output windows. Needs an SSE4.2 CPU on x86/x64. Windows player + standalone on Windows, Linux, macOS, iOS, Android, Meta Quest, Raspberry Pi, WebAssembly. |
| **Legacy DX9** (`VPinballX-Legacy_DX9-…`) | deprecated reference build | Windows only, legacy Win32 editor and VBScript engine, limited feature set. Single threaded, so higher latency. |
| **Legacy OpenGL** (`VPinballX-Legacy_GL-…`) | deprecated | Windows/Linux/macOS; OpenGL 4.3; its OpenVR VR was removed in 10.9. |
| **Standalone player** | per platform | Runs tables without the editor; also on Windows, where it avoids the OS script-scanning stutters of the legacy VBScript engine. |

- Release artefacts: unqualified names (`VPinballX-<version>-<platform>-…`) are
  the cross-platform build; Windows legacy builds carry `Legacy_BGFX`,
  `Legacy_GL` or `Legacy_DX9` and the legacy editor.
- 10.9 requires Windows 8+ for the Windows builds (Windows 10/11 recommended),
  supports Visual Studio 2019+ (C++20), SDL3 for input, and SDL3 + miniaudio for
  sound (BASS is gone; `ogg` preferred over `wav`, `flac` and `opus` supported).
  The `.vpx` OLE container reader was replaced by a modified POLE implementation.

## Version identity

- `Version` = `VP_VERSION_MAJOR * 1000 + VP_VERSION_MINOR * 100 + VP_VERSION_REVISION`;
  `VersionMajor`, `VersionMinor`, `VersionRevision` expose the parts;
  `VPBuildVersion` = the GitHub build number as `GIT_REVISION / 10000.0`.
- `-v` on the command line prints the version and exits.
- Script globals: `PlatformOS` (windows, linux, android, macos, ios, tvos),
  `PlatformCPU` (x86, arm), `PlatformBits` (32, 64), `RenderingMode`
  (0 = normal 2D, 1 = stereo 3D, 2 = VR), `ShowDT`, `ShowFSS`, `NightDay`
  (0..100), `*GameTime` (ms), `*PreciseGameTime` (s), `*SystemTime`,
  `*FrameIndex`, `GetCustomParam(n)` for `-c1 … -c9`.
- `-c1 <value>` … `-c9 <value>` pass custom parameters to the script.

## File layout (10.9)

10.9 separates three things that used to share one folder:

| Part | Windows | macOS | Linux | Android / Quest | iOS | Web |
|---|---|---|---|---|---|---|
| Application | `C:\Program Files\…` | `/Applications/VPinballX_BGFX.app/` | package | system app folder | app bundle | page |
| Preferences (`VPinballX.ini`, …) | `%APPDATA%\…` | `~/Library/Application Support/VPinballX` | `~/.local/share/VPinballX` | app files dir | app Documents | browser storage (IndexedDB) |
| Tables | user folder under `Documents` | user folder under `~/Documents` | user folder | app files dir | app Documents | opened file/folder copied into browser memory (Chrome/Edge write back) |

- Preferences live in a subfolder per minor version (`10.9`, `10.10`, …), so
  several minor versions can coexist. First run imports a previous installation
  when present.
- The legacy flat layout (everything in the application folder) still works
  through the editor option but is discouraged and will be dropped.
- **One folder per table.** Companion files are searched (1) beside the table
  file under the table file's name, (2) beside it under the containing folder's
  name, (3) in a legacy component folder. Per-table override files follow the
  same rule; with `Global/ProfileName` set, `<table name><profile>.ini` (then
  `<folder name><profile>.ini`) wins.
- **Game-bound content** is keyed by the controller's game id
  `namespace::gameId` (e.g. `pinmame::afm_113`): plugins look in
  `base/namespace/gameId/…` first, then `base/gameId/…` (Serum, VNI, PUP
  videos). Legacy `pinmame/altcolor` stays pinmame-scoped.
- A table folder holds the `.vpx`, its `.ini` overrides, an optional `.vbs`
  script override (wins over the embedded script), the backglass
  `.directb2s`, `.info` metadata, `altsound/`, `autosave/`, `cache/<table>/`
  (compressed textures, `used_textures.xml`, `last_played`), `medias/`,
  `music/`, `pinmame/{roms,nvram,cfg,memmaps,gamedefs,alias.txt}`, `pupvideos/`,
  `scripts/`, `serum/`, `vni/`, `user/VPReg.ini` (also reads legacy
  `VPReg.stg`), and the UltraDMD/FlexDMD folder named by the script.
- `medias/` uses `(Type) name.ext`, looked up case-insensitively; common types
  are `(Playfield)`, `(Backglass)`, `(ScoreView)`, `(Topper)`, `(Wheel)`,
  `(GameHelp)`, `(GameInfo)`, `(Loading)`, `(Logo)`, `(Audio)`, `(AudioLaunch)`.
  Types starting with `Audio` are sound; others are stills, animated images
  (APNG) or videos.
- `<name>.info` is a frontend-shared JSON file: `Info` (title, description,
  authors, manufacturer, year, VPSId, IPDBId), `User` (rating, favorite,
  last run, start count, run time, tags) and `VPX` (version and play
  statistics; **VPX only updates an existing file, it never creates one**).
- On mobile the app also packs a table with its files as `.vpxz` (a zip
  renamed) or accepts `.vpx`, `.vpz`, `.zip`; a built-in web server
  (`http://<phone>:2112`) uploads and manages files.
- `cache/` holds the per-table texture cache and is safe to delete; VPX
  rebuilds it (Reset Cache on mobile).

## Global settings, overrides and registry-only keys

- Global settings: `VPinballX.ini`. A table override file is applied when the
  table plays; the in-game UI saves either globally or as a table override
  (overridden settings show a circle-dot marker). 10.9 only stores actual
  overrides (values that differ from global/app defaults).
- `-Ini <file>` selects another global ini; `-TableIni <file>` another table
  override (only with a table command).
- Settings are adjusted in the in-game UI (F12), which replaces the old TweakUI
  and the old dialogs (PinMAME DIP switches and volume and the old F4/F5 keys
  are now **table options**; DIP changes that need a restart show a notice).
- Not in the UI, read from the ini (or a table ini):
  - `[Player] PhysicsMaxLoops` — legacy cap on physics iterations per frame;
  - `[Player] Autostart`, `AutostartRetry` (1/100 s), `asenable` (0/1) —
    automatic start press delay and retry;
  - `[Player] Mirror` — mirror left↔right, including nudge inputs (not in VR;
    also toggled by holding both flipper buttons at table start);
  - `[Player] MinPhysLoopTime` — artificial lengthening of the physics loop in
    microseconds (DX9/OpenGL only).

## Command line

With no argument VPX starts the mini frontend.

| Option | Effect |
|---|---|
| `-h`, `-help`, `-?` | print the options |
| `-v` | print the version and exit |
| `-RegServer`, `-UnregServer` | register/unregister the COM functions (Windows editor builds only) |
| `-Edit [file]` | start the editor (Win32 editor on Windows editor builds, Live editor elsewhere); a file that fails to load is ignored |
| `-WinEdit [file]` | start the Win32 editor (Windows editor builds) |
| `-LiveEdit [file]` | start the Live editor, optionally loading a table |
| `-Play <file>` | load and play a table |
| `-PovEdit [file]`, `-Pov [file]` | export a POV (running the table in live edit first with `-PovEdit`) |
| `-Audit [file]` | audit a table |
| `-ExtractVBS [file]` | export the table script and exit |
| `-Convert <src> <dst>` | convert between `.vpx` and VPZ pack (a folder target selects folder pack) |
| `-Ini <file>`, `-TableIni <file>` | custom global settings / table override |
| `-PrefPath <path>` | custom preferences path |
| `-LessCPUthreads` | limit parallel execution |
| `-Minimized`, `-ExtMinimized` | deprecated: with `-Play` the debugger is disabled; `-ExtMinimized` is ignored |
| `-CaptureAttract …` | capture attract media: `[n frames] [framerate] [filename] [noloop]` to QOI sequences under `Capture/` beside the table, or `-CaptureAttract spec.json` |
| `-TournamentFile <table> <tournament>` | convert a tournament file to PNG |
| `-c1 … -c9 <value>` | script custom parameters |

`-CaptureAttract spec.json` (comments allowed; relative paths from the spec):
`version: 1`, `table`, `mode` (`video` default, or `still`), `startupWaitSeconds`
(0–300, default 30), `playfieldViewMode` (`system`|`desktop`|`cabinet`|
`fullSingleScreen`), `hide`, `skipEmptyAncillaryDisplays`, `progressEvents`
(`VPXCAPTURE {json}` lines), `workDir`, `video: {fps 1–120, maxFrames 1–36000,
trimToLoop, output f4v|qoi-sequence, crf 0–51, preset}`, `displays` (each of
`playfield`, `backglass`, `scoreview`, `topper` at most once; unlisted ones are
disabled; output `file` `.webp`/`.f4v` or `sequencePrefix`).

## Frontend, Live UI and the in-game UI

- **Mini frontend**: default when no command is given. Scans
  `Frontend.TableFolders` (semicolon separated) for `.vpx`, `.vpz` and VPZ
  folder packs; keeps a scan cache (`table-catalog.cache`), watches the folders,
  maintains per-table texture caches (`Frontend.TextureCacheLimit`,
  `Frontend.CacheDiscardStale`). Table view actions: Play, Edit in live editor,
  Table Info (`.info` metadata), Manage Media, Rescan tables, Enter/Exit VR.
  Chrome tabs: Games, Table, Settings, Plugins, About, Quit. Filtering
  (`Frontend.NavFilter`: none, favorites, tag, manufacturer, decade) and sorting
  (`Frontend.NavSort`: title, year, manufacturer, last played, play count;
  `Frontend.NavSortAscending`) persist; jukebox mode runs after
  `Frontend.JukeboxIdleDelay` seconds (default 120). Media: stills, APNG, videos
  (FFmpeg runtime libraries), audio types `(Audio)`/`(AudioLaunch)` with
  `Frontend.TableAudio`, `Frontend.LaunchAudio`. Media capture
  (`Frontend.CaptureMode` video/still, `CaptureStartupWait`,
  `CaptureVideoLength`, `CaptureVideoFPS`, `CaptureVideoCRF`,
  `CaptureVideoPreset`, per-display enable and width/height) runs the table in
  attract mode with hidden outputs and writes `(Type) table.f4v` / `.webp` into
  the table's `medias/` folder. Themes are YAML layouts per display
  (`Frontend.Theme`, `Frontend.ThemeFolders`), bundled `base` theme.
- **Live UI**: *tweak mode* (F7 in the editor, or during play from the in-game
  UI, not in VR) edits a running table's startup and live state with
  copy-between-them; *edit mode* (`-LiveEdit`, or `-Edit` on platforms without
  the Win32 editor) is a standalone editor with undo, drag-point editing, a
  script pane, a part library, reference images, measure mode and play tests
  (F5 desktop, Shift+F5 VR). The viewport uses Blender-style navigation (middle
  drag orbit, Shift+middle pan, wheel zoom, Z shading modes, keypad views, G/R/S
  modal transforms, Tab drag-point editing).
- **In-game UI**: F12 while playing; works in every mode including VR (a
  world-fixed panel pointed at with controllers) and touch; pages for display,
  audio, input, plunger, nudge/tilt, VR, cabinet settings, table options, live
  editor entry, tournament file creation and a system information page. Flipper
  and magna navigation is unified: flippers select, magna buttons move.
- **VR/XR**: OpenXR only (the legacy OpenVR implementation is gone); room vs
  playfield space references; cabinet/lockbar fitting; AR via colour-keyed
  passthrough or native passthrough.

## Play and editing hotkeys (defaults, remappable)

Editor: F2 sound manager, F3 image manager, F4 material manager, F5 play,
F6 play with user settings, F7 live editor, F8 collection manager, F10/F11 add
control points, Ctrl+N/O/S, Ctrl+C/V, Ctrl+Shift+V paste at, Ctrl+Z undo,
Ctrl+Shift+D/S drawing order, Ctrl+Shift+E find element, Ctrl+B/D/Y/H/F/G/K/L/Q/P/J/R/I/A/E/M/T/W
insert bumper/decal/reel/flasher/flipper/gate/kicker/light/lightseq/plunger/
primitive/ramp/spinner/target/textbox/timer/trigger/wall, Ctrl+Shift+L lock,
middle mouse pan, Ctrl+Space table/backdrop view.

Play: F12 in-game UI, Escape exit (a remappable action in 10.9), P pause,
F11 performance overlay (F1 on macOS), F10 stereo mode (in VR cycles the desktop
display), `-`/`=` volume, Keypad 5 align VR view, D debugger, O debug balls,
Left Alt+1 tournament file, hold both flippers at table start to mirror.

## View setup

- **Perspective camera** (`Camera` mode; `Legacy` kept): Camera X/Y/Z from the
  bottom centre of the playfield, Look At as a percentage of the playfield
  height (0% lockbar, 100% back), vertical Field Of View 25–90°, Horizontal/
  Vertical Offset (lens shift), Table X/Y/Z Scale 50–150% (Lock XYZ Scale),
  Viewport Rotation (quarter turns only in 10.9).
- **Window projection** (`Window` mode, for cabinets): physical screen width and
  height (cm), screen inclination and player X/Y/Z are global (`F12` > Cabinet
  Settings); `Player.CabinetAutofitMode` = Manual, Fit Table or Fit Screen with
  `Cabinet Autofit Pos`; in Manual mode per-table Table X/Y scale, offsets and
  Window Top/Bottom Z. Tables store the cabinet glass heights and playfield
  position that VR cabinet fitting uses.
- 10.9 adds automatic window camera fitting at table start (graphics settings).
