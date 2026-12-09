//! KohdaLab SLM desktop window.
//!
//! Left: Config, Device (output display, input-mode confirmation, connect,
//! Reset Pattern). Center: Uniform / Single Wave / Multi-Wave / Sweep /
//! Experiment tabs. Right (collapsible): applied condition and log.
//!
//! Status words follow the worker contract: `Applying` while a request is in
//! flight, `Applied` only after the backend confirmed the draw, `Output
//! unknown` after any failure that may have left the SLM in another state.
//! Switching tabs or loading files never sends anything.

use crate::preview::SaveKind;
use crate::theme::{self, AMBER, ERROR, MUTED, TEAL};
use eframe::egui::{self, RichText};
use slm_core::experiment::{ExperimentDoc, ExperimentItem, SweepOrigin, new_id};
use slm_core::heatmap::HeatmapKind;
use slm_core::sweep::{SweepSpec, SweepTarget};
use slm_core::units::format_number;
use slm_core::{
    AngleUnit, AngleValue, Geometry, PatternSpec, PeriodUnit, PeriodValue, PhaseUnit, PhaseValue,
    WaveComponent, Waveform,
};
use slm_device::backend::BackendKind;
use slm_device::demo::{DemoControl, demo_displays};
use slm_device::display::{DisplayInfo, OutputRequirements, check_output};
use slm_device::exulus_usb::{
    ExulusDeviceInfo, ExulusUsbAction, ExulusUsbKind, ExulusUsbRequest, ExulusUsbResult,
    PhaseStrokeMode,
};
use slm_device::worker::{DeviceState, default_factory};
use slm_device::{
    AppConfig, ApplyItem, Command, DeviceWorker, Event, FrameSource, InputMode, ModeConfirmation,
    ShowReceipt, SlmModel,
};
use std::collections::{BTreeSet, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Duration;

mod control;
mod device;
mod experiment;
mod preview_window;
mod ui;
#[cfg(test)]
pub(crate) use ui::{EXTERNAL_CONTROL, EXTERNAL_LEASED};

const MAX_LOG: usize = 500;

/// Whether the active proportional font draws `⁻` (Segoe UI does; egui's
/// bundled font does not). Checked once fonts are loaded.
static SUPERSCRIPT_OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Unit text for display: `µm⁻¹` falls back to `µm^-1` without the glyph.
pub fn ui_text(text: &str) -> String {
    if SUPERSCRIPT_OK.load(std::sync::atomic::Ordering::Relaxed) {
        text.to_string()
    } else {
        text.replace("⁻¹", "^-1")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Uniform,
    Single,
    Multi,
    Sweep,
    Experiment,
}

impl Tab {
    pub const ALL: [Tab; 5] = [
        Tab::Uniform,
        Tab::Single,
        Tab::Multi,
        Tab::Sweep,
        Tab::Experiment,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Tab::Uniform => "Uniform",
            Tab::Single => "Single Wave",
            Tab::Multi => "Multi-Wave",
            Tab::Sweep => "Sweep",
            Tab::Experiment => "Experiment",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AppliedRecord {
    pub label: String,
    pub item_id: Option<String>,
    pub summary: String,
    pub spec: Option<PatternSpec>,
}

#[derive(Clone, Debug)]
pub enum ApplyStatus {
    Idle,
    Applying(AppliedRecord),
    Applied(AppliedRecord, ShowReceipt),
    Failed {
        record: AppliedRecord,
        error: String,
        output_known: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

#[derive(Clone, Debug)]
pub struct LogLine {
    pub time: String,
    pub level: Level,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct WaveDraft {
    pub wave: WaveComponent,
    pub geometry: Geometry,
}

#[derive(Clone, Debug)]
pub struct MultiDraft {
    pub components: Vec<WaveComponent>,
    pub geometry: Geometry,
    pub band_override: bool,
    pub reverse_band_order: bool,
    pub band_width: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SweepBase {
    Uniform,
    Single,
    Multi,
}

#[derive(Clone, Debug)]
pub struct SweepDraft {
    pub base: SweepBase,
    pub target: SweepTarget,
    pub start: f64,
    pub end: f64,
    pub step: f64,
    pub include_end: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Discard {
    New,
    Open,
}

pub struct AppOptions {
    pub config_path: PathBuf,
    pub demo: bool,
    /// Keeps a demo-only config directory alive for the session.
    pub tempdir: Option<tempfile::TempDir>,
    /// Demo launch check: connect, apply one pattern, save a screenshot of
    /// this window to the path, then close.
    pub capture: Option<PathBuf>,
    /// `--gui-api`: start the loopback control API.
    pub gui_api: bool,
}

/// `HH:MM:SSZ` of a Unix time in ms.
pub fn utc_hms(ms: u64) -> String {
    let s = ms / 1000 % 86_400;
    format!("{:02}:{:02}:{:02}Z", s / 3600, s % 3600 / 60, s % 60)
}

#[derive(Debug, Default)]
struct Capture {
    path: PathBuf,
    tab: Option<Tab>,
    frames: u32,
    stage: u8,
    result: Option<Result<(), String>>,
}

enum ExportEvent {
    Progress(usize, usize),
    Finished(Result<Vec<PathBuf>, String>),
}
struct ExportJob {
    cancellable: bool,
    receiver: std::sync::mpsc::Receiver<ExportEvent>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

type RemovedRows = (String, Vec<(usize, ExperimentItem, Option<PathBuf>)>);

/// Which image the preview area shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewView {
    /// The current input (form, sweep, selected row): nothing is sent.
    Input,
    /// The frame on the SLM display, decoded from the drawn buffer.
    Output,
}

pub struct App {
    journal: Option<crate::journal::Journal>,
    undo_removed: Option<RemovedRows>,
    dialog_dirs: std::collections::HashMap<String, PathBuf>,
    pub(crate) settings_draft: Option<slm_device::profile::DeviceProfile>,
    notice: Option<(std::time::Instant, Level, String)>,
    export_job: Option<ExportJob>,
    pub export_progress: Option<(usize, usize)>,
    pub config: AppConfig,
    pub config_path: PathBuf,
    pub config_dirty: bool,
    pub demo: bool,
    _tempdir: Option<tempfile::TempDir>,
    pub worker: DeviceWorker,
    pub demo_control: DemoControl,
    /// Time of the last periodic check that the SLM display still shows the
    /// applied frame; cleared when the output is not connected.
    pub last_output_check_ms: Option<u64>,
    /// The frame on the SLM display (from the worker), while connected.
    pub shown_output: Option<slm_device::ShownFrame>,

    pub device_state: DeviceState,
    pub pending: Option<(u64, AppliedRecord)>,
    pub status: ApplyStatus,
    pub displays: Vec<DisplayInfo>,
    pub displays_error: Option<String>,
    pub remote_session: bool,
    pub tab: Tab,
    pub uniform_code: u16,
    pub single: WaveDraft,
    pub multi: MultiDraft,
    pub sweep: SweepDraft,
    pub experiment: ExperimentDoc,
    pub selected: Option<usize>,
    selected_rows: BTreeSet<usize>,
    selection_anchor: Option<usize>,
    reveal_row: Option<usize>,
    confirm_remove_all: bool,
    auto_apply_rows: bool,
    queued_row: Option<usize>,
    pub heatmaps: HashSet<HeatmapKind>,
    pub log: VecDeque<LogLine>,
    pub right_collapsed: bool,
    unit_error: Option<String>,
    mode_choice: InputMode,
    mode_note: String,
    mode_ack: bool,
    confirm_discard: Option<Discard>,
    shut_down: bool,
    shutdown_reply: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    shutdown_started: Option<std::time::Instant>,
    shutdown_error: Option<String>,
    shutdown_done: bool,
    confirm_close: bool,
    close_allowed: bool,
    pending_config_load: Option<PathBuf>,
    capture: Option<Capture>,
    glyphs_checked: bool,
    pub left_collapsed: bool,
    pub device_expanded: bool,
    pub settings_open: bool,
    wavelength_nm: String,
    wavelength_usb_device: String,
    wavelength_busy: bool,
    wavelength_status: Option<(String, egui::Color32)>,
    /// Thorlabs EXULUS USB control in Device Settings.
    pub exulus: ExulusPanel,
    /// While Device Settings shows an unconfirmed model change, USB control
    /// is off (results would land on the confirmed model's profile).
    usb_model_pending: bool,
    pub config_path_text: String,
    previewer: crate::preview::Previewer,
    pub preview: PreviewState,
    /// Renders the SLM output frame beside the input, on its own thread so
    /// the two never supersede each other.
    output_previewer: crate::preview::Previewer,
    /// Image of the frame on the SLM display (right half of the preview).
    pub output_preview: PreviewState,
    /// External control (`--gui-api`); `None` in standalone use.
    pub control_api: Option<crate::control_api::Server>,
    /// Writer lease, job receipts and request-ID record for the API.
    pub control: crate::control_lease::Engine,
    /// Disconnect sent; cleared when the worker reports `Disconnected`.
    pub disconnecting: bool,
    /// Why the output became unknown; cleared only by a confirmed draw.
    pub output_unverified: Option<String>,
    /// Input / SLM Output switch above the preview.
    pub preview_view: PreviewView,
    /// Sweep tab: preview the explicitly clicked list row instead of the
    /// first sweep value. Preview only; never sends.
    pub sweep_preview_row: bool,
    /// Startup fit to the monitor (normal and demo launches, not captures).
    pub window_fit: WindowFitState,
    /// Full per-value validation of the sweep draft, keyed by the draft and
    /// profile so it is recomputed only after an edit.
    sweep_check: std::cell::RefCell<Option<(String, Result<(), String>)>>,
}

#[derive(Default)]
pub struct WindowFitState {
    pub done: bool,
    pub frames: u32,
    /// Usable screen area once known; caps the minimum window size.
    pub limit: Option<egui::Vec2>,
}

/// Input Pattern preview bookkeeping. `shown` is the key of `texture`; it is
/// drawn only while it equals the key of the current input.
#[derive(Default)]
pub struct PreviewState {
    pub requested: Option<String>,
    pub shown: Option<String>,
    pub texture: Option<egui::TextureHandle>,
    pub info: Option<crate::preview::PreviewImage>,
    pub error: Option<(String, String)>,
}

fn utc_clock() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let day = secs % 86_400;
    format!("{:02}:{:02}:{:02}Z", day / 3600, day % 3600 / 60, day % 60)
}

fn default_wave(profile: &slm_device::DeviceProfile) -> WaveComponent {
    let _ = profile;
    WaveComponent {
        period: PeriodValue::px(200.),
        waveform: Waveform::Ramp,
        initial_phase: PhaseValue::zero(),
    }
}

fn default_geometry(profile: &slm_device::DeviceProfile) -> Geometry {
    Geometry {
        center_offset_px: profile.default_center_offset_px,
        rotation: AngleValue::degrees(0.),
    }
}

impl App {
    pub fn new(ctx: &egui::Context, options: AppOptions) -> Self {
        theme::configure(ctx);
        let (mut config, warning) = if options.demo {
            (AppConfig::default(), None)
        } else {
            AppConfig::load_or_default(&options.config_path)
        };
        if options.demo {
            config.output.backend = BackendKind::Demo;
            let display = demo_displays()[1].selection();
            config.output.confirmed_mode = Some(ModeConfirmation::for_profile(
                &config.profile,
                config.profile.default_video_mode().mode,
                display.monitor_device_path.clone(),
                "Demo: simulated confirmation, no hardware".into(),
                0,
            ));
            config.output.display = Some(display);
        }
        let demo_control = DemoControl::default();
        let repaint = ctx.clone();
        let worker = DeviceWorker::spawn_with_demo(
            default_factory(demo_control.clone()),
            demo_control.clone(),
            Box::new(move || repaint.request_repaint()),
        );
        let profile = config.profile.clone();
        let mut app = Self {
            journal: None,
            undo_removed: None,
            dialog_dirs: Default::default(),
            settings_draft: None,
            notice: None,
            export_job: None,
            export_progress: None,
            config_path: options.config_path,
            config_dirty: false,
            demo: options.demo,
            _tempdir: options.tempdir,
            worker,
            demo_control,
            last_output_check_ms: None,
            shown_output: None,

            device_state: DeviceState::Disconnected,
            pending: None,
            status: ApplyStatus::Idle,
            displays: Vec::new(),
            displays_error: None,
            remote_session: false,
            tab: Tab::Uniform,
            uniform_code: 0,
            single: WaveDraft {
                wave: default_wave(&profile),
                geometry: default_geometry(&profile),
            },
            multi: MultiDraft {
                components: vec![
                    default_wave(&profile),
                    WaveComponent {
                        period: PeriodValue::px(100.),
                        ..default_wave(&profile)
                    },
                ],
                geometry: default_geometry(&profile),
                band_override: false,
                reverse_band_order: false,
                band_width: profile.generation.default_stripe_width_px,
            },
            sweep: SweepDraft {
                base: SweepBase::Uniform,
                target: SweepTarget::UniformCode,
                start: 0.,
                end: f64::from(profile.generation.max_code),
                step: 10.,
                include_end: false,
            },
            experiment: ExperimentDoc::new("Untitled"),
            selected: None,
            selected_rows: BTreeSet::new(),
            selection_anchor: None,
            reveal_row: None,
            confirm_remove_all: false,
            auto_apply_rows: options.demo,
            queued_row: None,
            heatmaps: HeatmapKind::ALL.into_iter().collect(),
            log: VecDeque::new(),
            right_collapsed: false,
            unit_error: None,
            mode_choice: InputMode::Hz60,
            mode_note: String::new(),
            mode_ack: false,
            confirm_discard: None,
            confirm_close: false,
            close_allowed: false,
            pending_config_load: None,
            shut_down: false,
            shutdown_reply: None,
            shutdown_started: None,
            shutdown_error: None,
            shutdown_done: false,
            glyphs_checked: false,
            left_collapsed: false,
            device_expanded: false,
            settings_open: false,
            wavelength_nm: Self::initial_wavelength_nm(
                profile
                    .device_wavelength_nm
                    .or(options.demo.then_some(795.)),
            ),
            wavelength_usb_device: "1".into(),
            wavelength_busy: false,
            wavelength_status: None,
            exulus: ExulusPanel::from_profile(&profile),
            usb_model_pending: false,
            config_path_text: String::new(),
            previewer: {
                let repaint = ctx.clone();
                crate::preview::Previewer::spawn(Box::new(move || repaint.request_repaint()))
            },
            preview: PreviewState::default(),
            output_previewer: {
                let repaint = ctx.clone();
                crate::preview::Previewer::spawn(Box::new(move || repaint.request_repaint()))
            },
            output_preview: PreviewState::default(),
            control_api: None,
            control: Default::default(),
            disconnecting: false,
            output_unverified: None,
            preview_view: PreviewView::Input,
            sweep_preview_row: false,
            window_fit: WindowFitState::default(),
            sweep_check: std::cell::RefCell::new(None),
            capture: options.capture.map(|path| Capture {
                path,
                ..Default::default()
            }),
            config,
        };
        if !app.demo {
            match crate::journal::Journal::open(&app.config_path) {
                Ok(journal) => {
                    let path = journal.path.clone();
                    app.journal = Some(journal);
                    app.push_log(Level::Info, format!("Session log: {}", path.display()));
                }
                Err(e) => app.push_log(Level::Error, format!("Session log unavailable: {e}")),
            }
        }
        app.config_path_text = ui::tilde(&app.config_path);
        if let Some(warning) = warning {
            app.push_log(Level::Warn, warning);
        }
        app.push_log(
            Level::Info,
            if app.demo {
                "Demo session: simulated output only; configuration is temporary.".to_string()
            } else {
                format!("Config: {}", app.config_path.display())
            },
        );
        if options.gui_api {
            let wake = ctx.clone();
            match crate::control_api::Server::start(None, move || wake.request_repaint()) {
                Ok(server) => {
                    app.control_api = Some(server);
                    app.push_log(
                        Level::Info,
                        "External control: GUI API on loopback. A leased client can connect, apply, reset and stop; Stop and Take control stay in this window.",
                    );
                }
                Err(e) => app.push_log(Level::Warn, format!("GUI API not started: {e}")),
            }
        }
        app.refresh_displays();
        app
    }

    /// External control is active (state, Stop and Take control in the tab row).
    pub fn external_control(&self) -> bool {
        self.control_api
            .as_ref()
            .is_some_and(crate::control_api::Server::is_active)
    }

    pub(crate) fn control_snapshot(&self) -> crate::control_api::Snapshot {
        use crate::control_api::LastApply;
        crate::control_api::Snapshot {
            demo: self.demo,
            config: self.config.clone(),
            config_saved: !self.config_dirty,
            device: self.device_state.clone(),
            last_apply: match &self.status {
                ApplyStatus::Idle => LastApply::Idle,
                ApplyStatus::Applying(r) => LastApply::Applying {
                    label: r.label.clone(),
                },
                ApplyStatus::Applied(r, _) => LastApply::Applied {
                    label: r.label.clone(),
                },
                ApplyStatus::Failed {
                    record,
                    error,
                    output_known,
                } => LastApply::Failed {
                    label: record.label.clone(),
                    error: error.clone(),
                    output_known: *output_known,
                },
            },
            wavelength_busy: self.usb_busy(),
            disconnecting: self.disconnecting,
            output_unverified: self.output_unverified.clone(),
            home: slm_device::config::home_dir(),
            lease_owned: self.control.lease.is_some(),
            operation: self
                .control
                .running()
                .map(|job| (job.id.clone(), job.kind.name())),
            closing: self.control.running_close().is_some(),
            last_revocation: self.control.last_revocation.map(|r| r.name()),
            last_output_check_ms: self.last_output_check_ms,
            settings_pending: self.usb_model_pending
                || self
                    .settings_draft
                    .as_ref()
                    .is_some_and(|d| d != &self.config.profile),
        }
    }

    fn journal_event(&mut self, event: &str, details: serde_json::Value) {
        let simulated = self.config.output.backend == BackendKind::Demo;
        if let Some(journal) = &mut self.journal
            && let Err(e) = journal.append(event, details, simulated)
        {
            self.journal = None;
            self.notice = Some((
                std::time::Instant::now(),
                Level::Error,
                format!("Session log write failed: {e}"),
            ));
            self.log.push_back(LogLine {
                time: utc_clock(),
                level: Level::Error,
                text: format!("Session log write failed; recording stopped: {e}"),
            });
        }
    }

    pub fn push_log(&mut self, level: Level, text: impl Into<String>) {
        let text = text.into();
        self.notice = Some((std::time::Instant::now(), level, text.clone()));
        self.journal_event(
            "log",
            serde_json::json!({"level":format!("{level:?}"), "message":text}),
        );
        self.log.push_back(LogLine {
            time: utc_clock(),
            level,
            text,
        });
        while self.log.len() > MAX_LOG {
            self.log.pop_front();
        }
    }

    pub fn connected(&self) -> bool {
        self.device_state.is_connected()
    }

    pub fn save_config(&mut self) -> bool {
        self.save_config_to(&self.config_path.clone())
    }

    pub fn save_config_to(&mut self, path: &Path) -> bool {
        self.config_dirty = true;
        match self.config.save(path) {
            Ok(()) => {
                self.config_path = path.to_owned();
                self.config_path_text = path.display().to_string();
                self.config_dirty = false;
                self.push_log(Level::Info, format!("Config saved: {}", path.display()));
                true
            }
            Err(e) => {
                self.push_log(Level::Error, format!("Config not saved: {e}"));
                false
            }
        }
    }

    /// Bring form values in line with the active profile: codes clamped to
    /// `0..=max_code`; with `reset_center`, form centers set to the profile
    /// default (another panel's offset is meaningless here).
    pub fn sync_drafts_to_profile(&mut self, reset_center: bool) {
        let profile = &self.config.profile;
        let max_code = profile.generation.max_code;
        self.uniform_code = self.uniform_code.min(max_code);
        if self.sweep.target == SweepTarget::UniformCode {
            let max = f64::from(max_code);
            self.sweep.start = self.sweep.start.clamp(0., max);
            self.sweep.end = self.sweep.end.clamp(0., max);
        }
        if reset_center {
            self.single.geometry.center_offset_px = profile.default_center_offset_px;
            self.multi.geometry.center_offset_px = profile.default_center_offset_px;
        }
    }

    pub fn load_config(&mut self, path: &Path) {
        match AppConfig::load(path) {
            Ok((config, note)) => {
                if let Some(note) = note {
                    self.push_log(Level::Warn, note);
                }
                let model_changed = config.profile.model != self.config.profile.model;
                self.wavelength_nm =
                    Self::initial_wavelength_nm(config.profile.device_wavelength_nm);
                self.wavelength_status = None;
                self.exulus = ExulusPanel::from_profile(&config.profile);
                self.config = config;
                self.settings_draft = None;
                self.mode_ack = false;
                self.config_path = path.to_owned();
                self.config_path_text = path.display().to_string();
                self.config_dirty = false;
                self.mode_choice = self.config.profile.model.default_video_mode().mode;
                self.sync_drafts_to_profile(model_changed);
                self.displays.clear();
                self.refresh_displays();
                self.push_log(Level::Info, format!("Config loaded: {}", path.display()));
            }
            Err(e) => self.push_log(Level::Error, format!("Config not loaded: {e}")),
        }
    }

    /// Return true only when a native close may proceed.
    pub fn request_close(&mut self) -> bool {
        if self.shutdown_done {
            return true;
        }
        if self.shut_down {
            return false;
        }
        if self
            .settings_draft
            .as_ref()
            .is_some_and(|draft| draft != &self.config.profile)
        {
            self.settings_open = true;
            self.push_log(Level::Warn, "Settings has unconfirmed edits. Choose Use Settings or Cancel Settings before closing.");
            return false;
        }
        if self.export_job.is_some() {
            self.push_log(
                Level::Warn,
                if self.export_job.as_ref().is_some_and(|j| j.cancellable) {
                    "Export is running. Wait for completion or cancel Export before closing."
                } else {
                    "File save is running. Wait for completion before closing."
                },
            );
            return false;
        }
        if self.usb_busy() {
            self.push_log(
                Level::Warn,
                "Waiting for the USB operation (15 s timeout); no automatic retry.",
            );
            return false;
        }
        if !self.close_allowed && (self.experiment.dirty || (!self.demo && self.config_dirty)) {
            self.confirm_close = true;
            return false;
        }
        self.begin_shutdown();
        false
    }

    fn begin_shutdown(&mut self) {
        if self.shut_down {
            return;
        }
        self.queued_row = None;
        let (sender, receiver) = std::sync::mpsc::channel();
        self.shut_down = true;
        self.shutdown_started = Some(std::time::Instant::now());
        match self.worker.send(Command::Shutdown { reply: sender }) {
            Ok(()) => {
                self.shutdown_reply = Some(receiver);
                self.push_log(Level::Info, "Resetting output before close…");
            }
            Err(e) => {
                self.shutdown_error = Some(e.clone());
                self.push_log(Level::Error, e);
            }
        }
    }

    fn process_shutdown(&mut self, ctx: &egui::Context) {
        let result = self
            .shutdown_reply
            .as_ref()
            .and_then(|rx| match rx.try_recv() {
                Ok(result) => Some(result),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some(Err("Worker stopped without confirming reset".into()))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            });
        if let Some(result) = result {
            self.shutdown_reply = None;
            self.journal_event(
                "shutdown",
                serde_json::json!({"success":result.is_ok(), "result":result}),
            );
            match result {
                Ok(summary) => {
                    self.push_log(Level::Info, summary);
                    self.shutdown_done = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Err(error) => {
                    self.push_log(Level::Error, error.clone());
                    self.shutdown_error = Some(error);
                }
            }
        } else if self.shut_down && !self.shutdown_done {
            if self.shutdown_error.is_none()
                && self
                    .shutdown_started
                    .is_some_and(|t| t.elapsed() > Duration::from_secs(5))
            {
                let error = "Reset has not been confirmed. Output state is unknown; still waiting for the device.".to_string();
                self.push_log(Level::Error, error.clone());
                self.shutdown_error = Some(error);
            }
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn file_dialog(&self, purpose: &str) -> rfd::FileDialog {
        let directory = self
            .dialog_dirs
            .get(purpose)
            .cloned()
            .or_else(|| {
                self.experiment
                    .path
                    .as_ref()
                    .and_then(|p| p.parent().map(Path::to_path_buf))
            })
            .or_else(|| self.config_path.parent().map(Path::to_path_buf));
        let dialog = rfd::FileDialog::new().set_title(purpose);
        match directory {
            Some(p) => dialog.set_directory(p),
            None => dialog,
        }
    }

    fn remember_directory(&mut self, purpose: &str, path: &Path) {
        if let Some(parent) = path.parent() {
            self.dialog_dirs.insert(purpose.into(), parent.into());
        }
    }

    pub fn shutdown(&mut self) {
        // Stop accepting API requests and remove the descriptor.
        self.control_api = None;
        if self.shut_down {
            return;
        }
        self.shut_down = true;
        match self.worker.shutdown(Duration::from_secs(5)) {
            Ok(summary) => eprintln!("KohdaLab SLM: {summary}"),
            Err(e) => eprintln!("KohdaLab SLM: {e}"),
        }
    }
}
impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.glyphs_checked {
            let ok = ctx.fonts_mut(|f| f.has_glyphs(&egui::FontId::proportional(12.), "⁻¹"));
            SUPERSCRIPT_OK.store(ok, std::sync::atomic::Ordering::Relaxed);
            self.glyphs_checked = true;
        }
        self.fit_window_once(ctx);
        self.process_events();
        // After worker events, so status reflects this frame's device state.
        self.process_control_api();
        self.process_export();
        self.process_shutdown(ctx);
        if self.export_job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            if !self.request_close() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                return;
            }
            self.shutdown();
            return;
        }
        if self.auto_apply_rows
            && self.apply_block().is_none()
            && let Some(index) = self.queued_row.take()
        {
            self.apply_experiment_item(index);
        }
        self.process_previews(ctx);
        self.capture_step(ctx);
        if self.pending.is_some() || matches!(self.device_state, DeviceState::Connecting) {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        // Lease expiry is checked per frame; keep frames coming while leased.
        if self.control.lease.is_some() || self.control.running().is_some() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }

    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(root);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.shutdown();
    }
}

/// Request a render when `current` changed; accept only the result for the
/// latest request. Independent of the device worker.
fn pump_preview(
    previewer: &crate::preview::Previewer,
    state: &mut PreviewState,
    current: Option<(String, crate::preview::PreviewSource, String)>,
    colormap: slm_core::heatmap::Colormap,
    ctx: &egui::Context,
    texture_name: &str,
) {
    if let Some((key, source, _)) = current
        && state.requested.as_deref() != Some(key.as_str())
    {
        state.requested = Some(key.clone());
        previewer.request(key, source, colormap);
    }
    for result in previewer.try_results() {
        if state.requested.as_deref() != Some(result.key.as_str()) {
            continue;
        }
        match result.result {
            Ok(image) => {
                let color = egui::ColorImage::from_rgb(
                    [image.width as usize, image.height as usize],
                    &image.rgb,
                );
                let options = egui::TextureOptions {
                    magnification: egui::TextureFilter::Nearest,
                    minification: egui::TextureFilter::Linear,
                    wrap_mode: egui::TextureWrapMode::ClampToEdge,
                    mipmap_mode: Some(egui::TextureFilter::Linear),
                };
                match &mut state.texture {
                    Some(texture) => texture.set(color, options),
                    None => state.texture = Some(ctx.load_texture(texture_name, color, options)),
                }
                state.info = Some(crate::preview::PreviewImage {
                    rgb: Vec::new(),
                    ..image
                });
                state.shown = Some(result.key);
                state.error = None;
            }
            Err(e) => {
                state.shown = None;
                state.error = Some((result.key, e));
            }
        }
    }
}

/// Which EXULUS USB operation a button starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExulusOp {
    List,
    Read,
    Write,
}

/// Device Settings state for Thorlabs EXULUS USB control.
#[derive(Clone, Debug, Default)]
pub struct ExulusPanel {
    pub devices: Vec<ExulusDeviceInfo>,
    pub serial: String,
    /// Values `Set USB` writes (HDx phase stroke; both flips).
    pub phase_stroke: PhaseStrokeMode,
    pub flip_h: bool,
    pub flip_v: bool,
    /// Store the verified settings in the device flash (HDx).
    pub save_default: bool,
    pub busy: bool,
    pub status: Option<(String, egui::Color32)>,
}

impl ExulusPanel {
    /// Start from the profile's last readback, so `Set USB` rewrites what
    /// the device had unless the user changes something.
    pub fn from_profile(profile: &slm_device::DeviceProfile) -> Self {
        let mut panel = Self::default();
        if let Some(state) = &profile.exulus_usb {
            panel.adopt(state);
        }
        panel
    }

    fn adopt(&mut self, state: &slm_device::exulus_usb::ExulusUsbState) {
        self.serial = state.serial.clone();
        self.phase_stroke = state.phase_stroke.unwrap_or_default();
        self.flip_h = state.flip_h;
        self.flip_v = state.flip_v;
    }

    pub fn kind_label(kind: ExulusUsbKind) -> &'static str {
        match kind {
            ExulusUsbKind::Hd => "Thorlabs EXULUS HD USB",
            ExulusUsbKind::Se => "Thorlabs EXULUS SE USB",
        }
    }
}
