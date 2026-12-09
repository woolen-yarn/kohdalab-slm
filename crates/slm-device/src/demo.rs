//! Simulated output used by `--demo`, tests and macOS. It exercises the same
//! worker path (identity checks, encoding, state) without any display.

use crate::backend::{BackendKind, OutputBackend, OutputTarget, Verification};
use crate::display::{Connector, DisplayInfo, Rect};
use crate::encoding::{InputMode, decode_bgrx};
use crate::exulus_usb::{ExulusUsbKind, PhaseStrokeMode};
use slm_core::CodeFrame;
use std::sync::{Arc, Mutex};

/// Shared knobs and observations for the demo backend.
#[derive(Debug)]
pub struct DemoState {
    pub displays: Vec<DisplayInfo>,
    pub remote_session: bool,
    pub fail_next_show: Option<String>,
    /// Simulated cover: the next periodic output check fails with this.
    pub fail_next_check: Option<String>,
    pub checks: usize,
    pub pending_invalidation: Option<String>,
    pub open: bool,
    pub last_frame: Option<CodeFrame>,
    pub shows: usize,
    pub mode: Option<InputMode>,
    /// Simulated EXULUS USB devices (one HDx, one SE1).
    pub exulus_hd: DemoExulus,
    pub exulus_se: DemoExulus,
}

/// One simulated EXULUS on USB. `phase_stroke` and `test_pattern` are
/// ignored for SE1, which has no such API.
#[derive(Clone, Debug)]
pub struct DemoExulus {
    pub serial: String,
    pub description: String,
    pub phase_stroke: PhaseStrokeMode,
    pub flip_h: bool,
    pub flip_v: bool,
    pub test_pattern: bool,
    /// Simulate a write the device does not take (readback mismatch).
    pub ignore_next_write: bool,
    pub saved_defaults: usize,
}

impl DemoExulus {
    fn new(serial: &str, description: &str) -> Self {
        Self {
            serial: serial.into(),
            description: description.into(),
            phase_stroke: PhaseStrokeMode::FullWave,
            flip_h: false,
            flip_v: false,
            test_pattern: false,
            ignore_next_write: false,
            saved_defaults: 0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct DemoControl(pub Arc<Mutex<DemoState>>);

impl Default for DemoControl {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(DemoState {
            displays: demo_displays(),
            remote_session: false,
            fail_next_show: None,
            fail_next_check: None,
            checks: 0,
            pending_invalidation: None,
            open: false,
            last_frame: None,
            shows: 0,
            mode: None,
            exulus_hd: DemoExulus::new("DEMO-HD-0001", "EXULUS-HD (simulated)"),
            exulus_se: DemoExulus::new("DEMO-SE-0001", "EXULUS-SE (simulated)"),
        })))
    }
}

impl DemoControl {
    pub fn lock(&self) -> std::sync::MutexGuard<'_, DemoState> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Run `f` on the simulated EXULUS of `kind`.
    pub fn with_exulus<T>(&self, kind: ExulusUsbKind, f: impl FnOnce(&mut DemoExulus) -> T) -> T {
        let mut state = self.lock();
        f(match kind {
            ExulusUsbKind::Hd => &mut state.exulus_hd,
            ExulusUsbKind::Se => &mut state.exulus_se,
        })
    }
    /// Simulate Windows renumbering, unplugging or duplicating the SLM.
    pub fn simulate_display_change(&self, displays: Vec<DisplayInfo>, reason: &str) {
        let mut state = self.lock();
        state.displays = displays;
        if state.open {
            state.pending_invalidation = Some(reason.into());
        }
    }
}

/// Simulated displays: control monitor, then one SLM per panel format —
/// 1920 × 1200 @ 60 Hz (SLM-200, EXULUS-HD2/HD3/HD4), 1920 × 1080 @ 60 Hz
/// (EXULUS-SE1/HD1) and 3840 × 2160 @ 30 Hz (EXULUS-4K1).
pub fn demo_displays() -> Vec<DisplayInfo> {
    let base =
        |gdi: &str, name: &str, path: &str, x: i32, w: u32, h: u32, primary: bool, connector| {
            DisplayInfo {
                gdi_name: gdi.into(),
                friendly_name: name.into(),
                monitor_device_path: path.into(),
                adapter: "demo".into(),
                target_id: 0,
                connector,
                desktop: Rect {
                    x,
                    y: 0,
                    width: w,
                    height: h,
                },
                monitor_rect: Some(Rect {
                    x,
                    y: 0,
                    width: w,
                    height: h,
                }),
                signal_active: Some((w, h)),
                refresh_hz: Some(60.),
                bits_per_pixel: Some(32),
                primary,
                clone_count: 1,
                rotated: false,
                advanced_color: Some(false),
                rgb_output: Some(true),
                bits_per_channel: Some(8),
                simulated: true,
            }
        };
    vec![
        base(
            r"\\.\DISPLAY1",
            "Control monitor (demo)",
            r"demo:\\control",
            0,
            2560,
            1440,
            true,
            Connector::DisplayPort,
        ),
        base(
            r"\\.\DISPLAY2",
            "SLM-200 (demo)",
            r"demo:\\slm-200",
            2560,
            1920,
            1200,
            false,
            Connector::Hdmi,
        ),
        base(
            r"\\.\DISPLAY4",
            "EXULUS-SE1 (demo)",
            r"demo:\\exulus-se1",
            4480,
            1920,
            1080,
            false,
            Connector::Hdmi,
        ),
        DisplayInfo {
            refresh_hz: Some(30.),
            ..base(
                r"\\.\DISPLAY5",
                "EXULUS-4K1 (demo)",
                r"demo:\\exulus-4k1",
                6400,
                3840,
                2160,
                false,
                Connector::Hdmi,
            )
        },
    ]
}

/// One more simulated SLM display (e.g. for a Custom SLM in tests): an
/// HDMI output `\\.\DISPLAY<n>` right of the built-in ones. Add it to
/// `DemoState::displays` to make it visible.
pub fn extra_demo_display(n: u32, width: u32, height: u32, refresh_hz: f64) -> DisplayInfo {
    let mut display = demo_displays()[2].clone();
    let x = 10_240 + (n as i32) * 8_192;
    display.gdi_name = format!(r"\\.\DISPLAY{n}");
    display.friendly_name = format!("Custom {width}×{height} (demo)");
    display.monitor_device_path = format!(r"demo:\\custom-{n}");
    display.desktop = Rect {
        x,
        y: 0,
        width,
        height,
    };
    display.monitor_rect = Some(display.desktop);
    display.signal_active = Some((width, height));
    display.refresh_hz = Some(refresh_hz);
    display
}

pub struct DemoBackend {
    control: DemoControl,
    target: Option<OutputTarget>,
}

impl DemoBackend {
    pub fn new(control: DemoControl) -> Self {
        Self {
            control,
            target: None,
        }
    }
}

impl OutputBackend for DemoBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Demo
    }
    fn list_displays(&mut self) -> Result<Vec<DisplayInfo>, String> {
        Ok(self.control.lock().displays.clone())
    }
    fn remote_session(&self) -> bool {
        self.control.lock().remote_session
    }
    fn open(&mut self, target: &OutputTarget) -> Result<(), String> {
        let mut state = self.control.lock();
        state.open = true;
        state.mode = Some(target.mode);
        state.pending_invalidation = None;
        self.target = Some(target.clone());
        Ok(())
    }
    fn show(&mut self, bgrx: &[u8]) -> Result<Verification, String> {
        let target = self.target.as_ref().ok_or("Demo output is not open")?;
        let mut state = self.control.lock();
        if let Some(reason) = state.fail_next_show.take() {
            state.last_frame = None;
            return Err(reason);
        }
        let frame = decode_bgrx(
            bgrx,
            target.display.desktop.width,
            target.display.desktop.height,
            &target.video,
        )?;
        state.last_frame = Some(frame);
        state.shows += 1;
        Ok(Verification::Simulated)
    }
    fn recheck(&mut self) -> Result<(), String> {
        let mut state = self.control.lock();
        if !state.open || state.last_frame.is_none() {
            return Err("Demo output is not showing a frame".into());
        }
        state.checks += 1;
        match state.fail_next_check.take() {
            Some(reason) => Err(reason),
            None => Ok(()),
        }
    }
    fn close(&mut self) -> Result<(), String> {
        let mut state = self.control.lock();
        state.open = false;
        self.target = None;
        Ok(())
    }
    fn take_invalidation(&mut self) -> Option<String> {
        self.control.lock().pending_invalidation.take()
    }
}

/// Index in [`demo_displays`] of the simulated SLM matching `model`'s panel.
pub fn demo_display_for(model: crate::profile::SlmModel) -> usize {
    let raster = model.raster();
    demo_displays()
        .iter()
        .position(|d| {
            !d.primary
                && (d.desktop.width, d.desktop.height) == (raster.width, raster.height)
                && d.refresh_hz == Some(model.default_video_mode().refresh_hz)
        })
        .expect("a demo display for every model")
}
