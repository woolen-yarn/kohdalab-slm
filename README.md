<img src="crates/slm-desktop/assets/icon.png" width="64" height="64" align="right" alt="KohdaLab SLM icon">

# KohdaLab SLM

[![CI](https://github.com/woolen-yarn/kohdalab-slm/actions/workflows/test.yml/badge.svg)](https://github.com/woolen-yarn/kohdalab-slm/actions/workflows/test.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

Rust / `egui` desktop app for creating SLM patterns, keeping ordered experiment lists and
switching patterns by hand. Supported SLMs: **Santec SLM-200** (10-bit, HDMI/DVI) and the
**Thorlabs EXULUS** family (SE1, HD2, HD2HP, HD3, HD3HP, HD4, HD1, 4K1; 8-bit, HDMI), all
as a Windows extended desktop, plus a **Custom SLM** with its own raster, packing and refresh
rate. macOS and Linux builds generate, edit and export with simulated output.

Santec SLM-200とThorlabs EXULUSシリーズ（SE1、HD2〜HD4、HD1、4K1）向けのRust製デスクトップアプリです。パターン生成、スイープ、
並べ替えと手動切り替え、CSV／PNG出力に対応します。WindowsではHDMI／DVIで
実機に出力し、macOSとLinuxではシミュレーションで同じ操作を試せます。

[Documentation / ドキュメント](docs/hardware-checklist.md) · [Report an issue / 問題を報告](https://github.com/woolen-yarn/kohdalab-slm/issues)

Agreed specification: [`kohdalab-slm-design.md`](kohdalab-slm-design.md).

> **Hardware status:** The Windows bench LCOS-SLM display showed a 200 px Single Wave
> with matching Windows desktop readback. See the [bench checklist](docs/hardware-checklist.md)
> for optical verification.

## Download / ダウンロード

[Stable release v1.1.0 / 安定版](https://github.com/woolen-yarn/kohdalab-slm/releases/tag/v1.1.0)

| OS / 用途 | Installer / インストーラー | Portable / ポータブル |
| --- | --- | --- |
| Windows x64 · HDMI/DVI or Demo | [Setup](https://github.com/woolen-yarn/kohdalab-slm/releases/download/v1.1.0/KohdaLab-SLM-1.1.0-Setup.exe) | [ZIP](https://github.com/woolen-yarn/kohdalab-slm/releases/download/v1.1.0/kohdalab-slm-1.1.0-windows-x64-portable.zip) |
| macOS Apple Silicon · Demo | [DMG](https://github.com/woolen-yarn/kohdalab-slm/releases/download/v1.1.0/kohdalab-slm-1.1.0-macos-arm64.dmg) | [ZIP](https://github.com/woolen-yarn/kohdalab-slm/releases/download/v1.1.0/kohdalab-slm-1.1.0-macos-arm64-portable.zip) |
| Ubuntu 22.04+ x64 · Demo | [DEB](https://github.com/woolen-yarn/kohdalab-slm/releases/download/v1.1.0/kohdalab-slm-1.1.0-linux-x64.deb) | [tar.gz](https://github.com/woolen-yarn/kohdalab-slm/releases/download/v1.1.0/kohdalab-slm-1.1.0-linux-x64-portable.tar.gz) |

[SHA-256](https://github.com/woolen-yarn/kohdalab-slm/releases/download/v1.1.0/SHA256SUMS.txt) · [Python GUI control / Pythonからの操作](docs/gui-control-api.md)

Windows Setup puts the app in `C:\Program Files\Kohdalab\KohdaLab SLM`.
Windows packages are unsigned. The macOS app is ad-hoc signed and is not notarized.
Start with `--demo --gui-api` to exercise Python control without hardware.
Optical qualification of the Python output path is still pending.

Windows Setupのインストール先は `C:\Program Files\Kohdalab\KohdaLab SLM` です。
Windows版は未署名、macOS版はアドホック署名で公証なしです。初回のPython操作は
`--demo --gui-api` でお試しください。Python出力経路の実機光学検証は未実施です。

## Workspace / 構成

| Crate | Role |
|---|---|
| `crates/slm-core` | Units (px / µm / µm⁻¹, deg / rad / π), Uniform / Single Wave / Multi-Wave generation, one-axis sweeps, experiment JSON, Santec `Y/X` CSV, heatmap PNG. Phase (`PhaseFrame`) and device codes (`CodeFrame`, `u16`) are separate types. |
| `crates/slm-device` | Device profile, config, display identity checks, 10-bit RGB encoding, demo and Windows backends, and the single serialized device worker. |
| `crates/kohdalab-control-protocol` | Unmodified copy of the suite's shared KohdaLab Control Protocol 1 crate (device-free envelope helpers). Do not edit it here; update the shared source. |
| `crates/slm-desktop` | `kohdalab-slm` GUI in the KohdaLab TRKR layout (default 1566 × 900, full-layout minimum width 1566). Left: Config, SLM card on TRKR's device-card grid (Device, Display + Refresh, **Connect | Disconnect | Settings**, Reset Pattern row; **Settings** opens a separate window with pitch, magnification, mount angle, phase0/code period, default band width and center, wavelength, reset code), and a Patterns list shared by every tab. Center: tabs with one form card (pattern inputs only) plus Output/Run, above the **Input Pattern** heatmap (SLM codes of the current input, rendered off the UI thread by the same `render`/`render_item` as a send; a compact colormap selector in the header (**Grayscale** default, **Rainbow** = matplotlib `rainbow`, **Viridis** = matplotlib `viridis` via `colorous`), always on the fixed scale code 0 … device max code with a matching colorbar on the right; the choice is saved in the config as `preview_colormap` (missing or unknown → Grayscale); code range, colormap and frame hash on hover; square pixels; axes follow the image columns/rows, x right and y down, with (0, 0) always at the exact image center on every tab, independent of Center X/Y, rotation and pattern kind, which only change the generated codes; ticks at pixel centers in px, or in sample-plane µm (pitch × magnification) when a period is entered in µm or µm⁻¹; a small open reticle marks the center and is drawn over the image, not into it. Colors never change the codes, CSVs, frame hashes or the sent RGB bits). Right: Log above the applied-condition Field/Value table. `<`/`>` column toggles. |

## Build and run / ビルドと起動

On a screen that can fit only one side panel alongside the center, opening **Device**
or **Log** folds the other panel. The default 1566 × 900 window is fitted to the screen
at startup.

In **Patterns**, **Previous** and **Next** apply the adjacent row relative to the focused
row and stop at the list ends. **Apply Row** applies the focused row. Click to select,
Ctrl/Cmd-click to toggle rows, and Shift-click to select a range. Drag a row to reposition
it, or drag a selected row to move the entire selection in its existing order. **Remove
Selected** deletes the selection, and **Remove All** asks before clearing the list.
With **Auto-apply on click** enabled, a plain row click applies that pattern while
connected. If a send is in progress, only the most recent clicked row waits to be sent.
The toggle starts on in the demo and off in a normal session.
After clicking a Patterns row, the Up and Down keys move the selection and follow
the same auto-apply setting. The outline shows when Patterns has keyboard focus.
In **Run**, **Save CSV…** writes Santec pattern codes and **Save PNG…** writes
the native-size code heatmap for the current Input Pattern in the selected colormap.
Export heatmaps use the same colormap on fixed scales (code 0 … max code, phase 0 … 2π,
sin φ −1 … 1) and record it as `heatmap_colormap` in `manifest.json`. Sweep uses the
selected preview source (**First value** or **List row**). The **Save target** label names the source before saving. The preview header shows **Selected**, **Applying**, and **Applied** separately. Sweep rows show the value and unit in Patterns, with the full item label on hover.

```sh
cargo test --workspace --locked
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo build --release --locked
python3 scripts/check_docs_links.py   # offline Markdown link check (Python 3.11+)
```

`rust-toolchain.toml` pins the release toolchain; CI also checks the declared minimum
`rust-version` from `Cargo.toml` with `cargo +<rust-version> check --locked --workspace --all-targets`.

On Windows, `crates/slm-desktop/build.rs` embeds `assets/icon.ico` and version info into the EXE with `rc.exe` (MSVC; override with `RC`) or `windres` (GNU; override with `WINDRES`). Other platforms need no resource compiler; the window icon comes from `assets/icon.png`.

```sh
kohdalab-slm                       # normal GUI, ~/.kohdalab/slm/config/config.json
kohdalab-slm --config <path>       # normal GUI with another config
kohdalab-slm --demo                # simulated output only, temporary config
kohdalab-slm --demo-wavelength     # demo with wavelength controls open
kohdalab-slm --demo-capture <png> [w h [tab [expanded]]]  # demo check: connect, apply, sweep, step through the list, screenshot own window, close
kohdalab-slm --demo-smoke <dir>    # headless demo vertical slice; writes evidence to a new dir
kohdalab-slm --gui-api [--demo | --demo-wavelength | --config <path>]  # also start the loopback GUI API
```

`--demo`, `--demo-wavelength`, `--demo-capture` and `--demo-smoke` only create the demo backend; they never
enumerate real displays or open an output window.

`--gui-api` is opt-in. It starts a loopback-only control adapter for the common Python
SDK: reads (`describe`, `status`, `config`, `result`) and, under a heartbeat lease,
`connect`, `apply` (a validated `PatternSpec` or a Patterns row), `reset`, `disconnect`
and `stop`. Connect uses only the display selected and the input mode confirmed in the
GUI. Release, lease expiry and listener loss stop the output (reset, then close). The
tab row shows the **External control** state with **Stop** and **Take control**; manual
output controls are locked while a client holds the lease. Settings (model, profile),
display selection and USB settings (Santec wavelength, Thorlabs EXULUS) are never changed by
the API; `control.status` and `control.config` report the model, its display label and the
last EXULUS USB readback, and connect is refused while Device Settings has unconfirmed edits.
See [docs/gui-control-api.md](docs/gui-control-api.md).

`--gui-api` は任意指定です。ループバック限定の窓口を起動し、リース取得後のPythonから
接続・パターン送信・リセット・停止ができます。表示先と入力モードはGUIの設定だけを使います。
タブ行の **Stop** と **Take control** でいつでも操作者が制御を取り戻せます。

## Output safety rules (Windows backend)

- Choosing an **Output Display** sends nothing. `Connect` shows the reset pattern
  (uniform raw code, provisional `0`, configurable). `Disconnect` and normal exit send the
  reset pattern, then close the output window.
- Output is **blocked until the SLM input mode is confirmed** in Device (mode, note,
  explicit checkbox). The confirmation is saved in `config.json` for the selected display,
  the SLM model and its pixel packing. Changing the model clears it; a confirmation for
  another display or model, or one from a schema 1–2 config, counts as unconfirmed.
- Before Connect **and every Apply**, displays are re-enumerated
  (`QueryDisplayConfig` / `DisplayConfigGetDeviceInfo`). Output stops and the state becomes
  **Output unknown** if the saved monitor device path is missing or ambiguous, the GDI
  number changed, the display is duplicated, primary, rotated, not the model's raster,
  GPU-scaled, DPI-mismatched, not at the confirmed mode's refresh rate (±0.5 Hz), not
  32-bit on the desktop, HDR/advanced color, inside a
  Remote Desktop session, or moved since Connect. Windows must report the monitor bounds,
  active signal resolution, color mode, and RGB output at 8 bits per channel. Nothing
  is retargeted automatically.
- The output window is borderless, top-most, non-activating, per-monitor-DPI-aware (v2),
  created hidden and drawn 1:1 with `SetDIBitsToDevice`. `WM_DISPLAYCHANGE`,
  `WM_DPICHANGED` or any move hides it at once. Each draw is checked by window geometry and
  a readback of the composed desktop; the pointer is hidden over the window.
- Session changes (including lock/unlock and RDP), suspend/resume, and display off/dim
  notifications invalidate the output and require explicit reconnection. Notification
  registration failure blocks connection. Hiding the output cannot guarantee a black
  physical SLM: Windows may display its own desktop/lock screen. Verify optically.
- Wavelength SDK calls run in a separate helper process, terminated after 15 seconds
  without a reply. A timeout does not prove that the device was unchanged; re-read the
  wavelength and phase before retrying. No automatic retry is performed.
- `Applied` means the backend confirmed the draw (demo: encoding round-trip; Windows:
  desktop readback). It does **not** prove the optical response.
- **While connected, the shown frame is re-verified every 2 s** without redrawing
  (Windows: window geometry and desktop readback against the applied frame). If another
  window, a notification, the cursor or color processing changes what the SLM display
  shows, the output is hidden and the state becomes **Output unknown**; reconnect to
  continue. The Applied table shows the last matched check (`output_check`).
- **Input / SLM Output** (above the preview) switches the preview between the current
  input (nothing is sent) and the frame on the SLM display. SLM Output is decoded from
  the exact buffer the backend drew (Windows: the same buffer the readback checks),
  updates on every Apply and Reset Pattern, keeps the drawn frame while the input is
  edited, and is empty when not connected or when the output is unknown. Both images
  are kept rendered, so switching is instant. Save buttons always write the input.

## SLM models

Choose the model in **Device Settings → Model**. Every model-specific fact (raster, pitch,
input modes with refresh rate and pixel packing, device control, what to check before
confirming) lives in one `ModelSpec` per model (`crates/slm-device/src/profile.rs`);
the encoder, display checks, worker and GUI read only that spec. Design and audit:
[`docs/multi-slm-architecture.md`](docs/multi-slm-architecture.md).

| Model | Panel | Pitch | Codes | Input modes | Phase reference | USB control |
|---|---|---|---|---|---|---|
| Santec SLM-200 | 1920 × 1200 | 8 µm | 0–1023 | 60 Hz Table 6 (120 Hz Table 7 refused) | 2π set in Santec software | wavelength (Santec SDK) |
| Thorlabs EXULUS-SE1 | 1920 × 1080 | 6.3 µm | 0–255 | 60 Hz gray | 2π @ 633 nm | panel flip (SE SDK) |
| Thorlabs EXULUS-HD2 / HD2HP | 1920 × 1200 | 8 µm | 0–255 | 60 Hz gray | Full Wave 2π @ 633 nm | phase stroke, flip, test pattern (HD SDK) |
| Thorlabs EXULUS-HD3 / HD3HP | 1920 × 1200 | 8 µm | 0–255 | 60 Hz gray | Full Wave 2π @ 1064 nm | phase stroke, flip, test pattern (HD SDK) |
| Thorlabs EXULUS-HD4 | 1920 × 1200 | 8 µm | 0–255 | 60 Hz gray | Full Wave 2π @ 1550 nm | phase stroke, flip, test pattern (HD SDK) |
| Thorlabs EXULUS-HD1 (legacy) | 1920 × 1080 | 6.4 µm | 0–255 | 60 Hz gray (180 Hz Frame Boost refused) | Standard mode 2π @ 633 nm | none |
| Thorlabs EXULUS-4K1 (discontinued) | 3840 × 2160 | 3.74 µm* | 0–255* | 30 Hz gray | 2π @ 633 nm | none |
| Custom SLM | 64–8192 px per side, set in Device Settings | set | 0–255 or 0–1023 | one mode at the set refresh (10–240 Hz) | set by calibration | none |

Sources: EXULUS-SE1 User Guide (DOC-101781 Rev. B); EXULUS-HD2/HD2HP/HD3/HD3HP/HD4 User
Guide (Rev K, CTN013676-D02, spec tables pp. 41–42); Thorlabs SLM product-page printout
(HD1). \*EXULUS-4K1: raster, 30 Hz, 400–850 nm and 2π @ 633 nm come from search excerpts
of the Thorlabs obsolete catalog page; the 3.74 µm pitch comes from a distributor listing
and the 8-bit depth is assumed from the family. Check both against the unit before use.

- **Switching models** keeps the demagnification, mounting angle and band width, resets
  panel size, pixel pitch, code range, phase mapping, reset code and default center, sets
  the form centers to the new default, clamps form codes, clears the input-mode
  confirmation, and drops a USB readback (Santec wavelength, EXULUS state) unless the new
  model uses the same USB SDK.
- **Patterns are tied to the panel.** New list items record the model. At Apply, every
  source — generated, Uniform and imported CSV — must match the connected raster and code
  range, and the model when recorded; otherwise nothing is sent and the previous pattern
  stays. (Items from older files carry no model and are checked by raster and code range.)
- **EXULUS gray levels** are sent as R = G = B = code. The guides give 8-bit, 0–255 gray
  levels but not the HDMI channel; confirm on hardware.
- **Full scale 0–255 = 2π** is exact only at the model's reference wavelength and, for
  HD2–HD4, in Full Wave mode. The mapping rounds `φ/2π · 255`, so 2π − ε lands on 255;
  a device LUT that divides 2π into 256 steps would differ by 1/256 (0.4 %). Compare with
  the vendor software (Gray PNG export) or use **Notebook calibration** (`code period`
  ≤ 256) at other wavelengths.
- **Device-side state is invisible over HDMI**: HD2–HD4 keep Full/Half Wave and panel flip
  on the device; HD1 has Standard/Extended modes. The Device confirmation tooltip lists
  what to check for the selected model. HD2–HD4 and SE1 can be read and set over USB
  (below); HD1 and 4K1 are checked in the vendor software.
- **EXULUS USB control** (Windows, Device Settings, video output disconnected):
  **Scan USB** lists devices, **Read USB** reads the state, **Set USB** writes it and reads
  every value back. HD2–HD4: phase stroke (Full / Half Wave), H/V flip and the built-in
  test pattern (Set always turns it off; while it is on the SLM ignores HDMI and the
  readback is shown as an error). SE1: H/V flip only. **Save as device default** stores
  the settings in the device flash, only after a matching readback. A readback that does
  not match is reported as unverified and clears the recorded state. Each call runs in a
  disposable helper process (15 s, no retry). Copy `EXULUS_HD_Control.dll` (HD; it needs
  only Windows DLLs) or `EXULUS_SE_Control.dll` + `SiUSBXp.dll` (SE), 64-bit, from the
  Thorlabs EXULUS software's `Bin` folder beside `kohdalab-slm.exe`; the app also looks in
  `%ProgramFiles%\Thorlabs\EXULUS` and `%ProgramFiles%\Thorlabs\Thorlabs EXULUS` (and
  their `Bin`). HDx commands are spaced 200 ms apart (the vendor demo uses 500 ms). The last verified readback is saved in the config
  (`profile.exulus_usb`), logged as `exulus_usb_readback`, shown in `control.status`, and
  a deviation from Full Wave / no flip is logged at Connect. Not yet run on hardware.
- **Custom SLM** (`model: "custom"`): for an SLM that is not in the table. In Device
  Settings set its name, resolution (64–8192 px), encoding (8-bit gray R = G = B, or
  Santec Table 6 10-bit) and refresh rate (10–240 Hz); pixel pitch and phase mapping are
  set like any model. The SLM display must match the resolution and refresh rate exactly,
  as for fixed models. The input-mode confirmation records the resolution, refresh rate and
  encoding; changing any of them (not the name) clears it, so output stays blocked until
  the SLM is checked again. Changing the encoding resets the code range, full-scale period
  and reset code; patterns made for another resolution, code range or model are refused at
  Apply. No USB control. Other bit packings are not supported.
- **Gray…** (8-bit models) saves raw codes as an 8-bit grayscale PNG with no colormap,
  for loading into the Thorlabs software's File Mode.
- **4K timing** (EXULUS-4K1, release build, Apple M-series): SingleWave render 75 ms,
  MultiWave (3 components) 292 ms, encode 8–9 ms, decode 5–7 ms, SHA-256 32 ms per frame.
  Re-run with `cargo test --release -p slm-device uhd_timing -- --ignored --nocapture`.

## Encoding (Santec 10-bit over RGB)

**60 Hz** follows SLM-200 manual v14.0 **Table 6 (p. 58)**:
 `R = (c >> 7) << 5`, `G = ((c >> 4) & 7) << 5`,
`B = (c & 15) << 4`. Tests pin 0 → (0,0,0), 1 → (0,0,16), 511 → (96,224,240),
512 → (128,0,0), 1023 → (224,224,240).

**120 Hz (Table 7) is not supported.** The public text extraction does not fix every bit
of the second frame, so the mode cannot be confirmed in the GUI and is refused by
`check_output` and the encoder. Nothing is sent.

## Pattern conventions

- Pixel coordinates follow `SLM.ipynb`: `x = i − W/2 + dx`, `y = j − H/2 + dy`
  (default center `(−16, 110)`). Rotation = pattern angle − profile mount angle.
- **Phase mapping** in Device Settings selects the generated phase-to-code conversion.
  New configs default to **Full scale 0–max = 2π** (stored as `santec_full_scale`). Santec manual v14.0 Figure 42
  describes codes 0–1023 spanning 0–2π. The app wraps generated phase into one cycle,
  scales it over that range, and rounds to the nearest code. Use this mapping with the
  controller calibrated to 2π at the operating wavelength. The rounding convention
  is used by this app and has not been compared to the vendor's pattern generator.
- **Notebook calibration** uses `round(phase0 + φ/(2π)·period) mod period` with NumPy
  ties-to-even (defaults `phase0 = 136`, `period = 888`). Older configs and experiments
  continue to load this mapping. Uniform and imported CSV codes pass through directly.
- Applying a generated phase pattern requires its saved phase mapping to match the
  active output profile, including the Notebook calibration values when selected.
- Notebook parity is tested against a pure-Python port of the notebook formulas
  (`tests/reference/notebook_reference.py` → `notebook_fixtures.json`), including a full
  1920 × 1200 raster hash.
- Multi-Wave bands follow the band coordinate `v = −x sin θ + y cos θ`. **Reverse Band
  Order** counts them along `−v`. That keeps the transform continuous at any angle, and at
  90° it reproduces the notebook's `phi=90` +X band order pixel for pixel (tested,
  including 3 components with 2 px bands). The flag is saved per pattern in experiment
  files and is off by default; files without it load as off.
- `q = 0` gives a coordinate-independent phase (period shown as ∞).
- **Number display.** Converted and derived values (the `= … px · … µm · … µm⁻¹` line,
  list summaries, the Applied table, axis scales) show 6 significant digits; numeric
  fields show 6 digits until focused, then the full value. Switching a period, phase or
  rotation unit stores the converted value snapped to 12 significant digits, so float
  noise does not accumulate (200 px → µm → px is 200 again). Rendering always uses the
  stored value; nothing is rounded to the display.

## Files / 保存ファイル

- Config: `~/.kohdalab/slm/config/config.json` (schema 3, reads schemas 1–2): profile (with
  SLM model), backend, output display identity, input-mode confirmation bound to display,
  model and pixel packing, reset code, default band width.
- Experiment: `<name>.json` (schema 2, reads schema 1) with item IDs, order, entered values and units, the
  generation profile per item and sweep origin. Imported CSVs are copied to
  `<name>.assets/<item-id>.csv` and checked by SHA-256. On load, item IDs must be UUIDs,
  `sha256` must be 64 lowercase hex characters, and asset references must be exactly
  `<dir>.assets/<item-id>.csv` (no absolute paths, `..`, backslashes or drive letters).
  They resolve inside the experiment's directory (symlinks pointing outside are refused).
  Moving the directory, or renaming the JSON with or without its `.assets` directory,
  keeps the references valid.
- Export: `NNN_<item-id>.csv` (Santec `Y/X`), `NNN_<item-id>_{phase,kerr_sin_phase,code}.png`
  (native resolution; raw-code items get the code map only) and `manifest.json`.

## Save protection and session records

Settings refuse to overwrite malformed, future-schema, or foreign application files.
Choose a new Config path if the original cannot be loaded. Unsaved settings are marked
in the Config panel; loading another config requires an explicit discard. List name
changes count as edits. Closing offers Save / Discard / Cancel, and a cancelled or
failed save keeps the window open. List saves also reject incompatible existing files.

Experiment Export runs in the background from a snapshot, with progress and cancellation
between items. Choose a parent folder: each export creates a new `slm-export-<UUID>`
subfolder and never merges into existing exports. Rendering completes in a staging
folder first; the completion manifest is published last. A crash during final copying
can leave an incomplete folder without a manifest. The manifest records schema/app
version, generation profile, pattern source, colormap, and code hashes. Single-pattern
Save CSV / PNG also runs in the background from a snapshot. A single-file save completes
atomically and is not cancellable; closing waits for it. Dialogs remember the last folder
per purpose within the session, and file names derive from the preview caption.

Normal launches append session records to `logs/slm-session-<UUID>.jsonl` alongside
the config directory (default `~/.kohdalab/slm/logs`). Records include UTC timestamps,
apply requests/results, errors, output receipts, profiles, and wavelength/maximum-phase
readback. Demo-backend events are marked simulated; explicit `--demo` sessions do not
persist journals. SDK phase values are recorded as raw values, not assumed to mean 2π.
Journal failures are reported in the GUI. Logs are not automatically rotated.

Closing waits asynchronously for output reset. Failure or an unconfirmed reset keeps
a result dialog open; Close Anyway is an explicit choice. This confirms the software
operation only, not the SLM optical response.

## Editing and keyboard controls

Settings opens in a separate scrollable window with fixed Use Settings / Cancel Settings
buttons. Optical/profile fields are drafts until Use Settings; Config Save persists them.
USB Read/Write and Copy default center to forms are explicitly immediate operations.
The latter changes the Single/Multi forms only and never applies output.

Undo Remove restores the last removed batch, including CSV asset references, while
keeping rows added afterwards. Loading another list clears this undo operation. Add Sweep
selects its first new row, consistent with Add to List; adding or undoing never applies.
With focus outside a text field, Ctrl/Cmd+Enter applies the selected row, Ctrl/Cmd+S saves
the list, and Ctrl/Cmd+Z undoes removal. Existing list Up/Down navigation remains available.
Numeric fields abbreviate long values only for display; focus reveals the full value,
and invalid/empty input retains the last valid value with an explanatory tooltip.

## Not verified / 未検証項目

- Optical response to Windows HDMI/DVI output. The Windows x64 build from
  `x86_64-pc-windows-gnu` ran its GUI demo and passed its demo smoke test on the Windows bench PC.
  A later build also verified Windows desktop readback on the LCOS-SLM display.
- Table 6 on the device itself (the layout comes from the manual, not a bench test).
  120 Hz stays refused until Table 7 is confirmed.
- Physical 1:1 output, orientation, uniform codes 0/1/1023, and the optical response.
- Whether the SLM keeps an image after the output window closes. What happens on RDP
  connect/disconnect, unplug, renumbering, DPI or mode change on real hardware.
- GPU color processing after composition (gamma, Night Light, ICC, dithering), which the
  desktop readback cannot see.
- That the reset code `0` and the notebook calibration match the vendor software.
- EXULUS models on hardware: gray-level transfer over HDMI, panel orientation, Full/Half
  Wave state, the full-scale rounding against the device LUT, and the phase response.
  EXULUS-4K1 pitch and bit depth (see SLM models).
- Python control (later stage).
