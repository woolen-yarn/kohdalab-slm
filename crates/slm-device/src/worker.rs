//! Single device worker. All output goes through this thread in order.
//!
//! State contract:
//! - `Connected` means the backend confirmed the last frame (`showing`).
//! - A failed draw, a lost display or a display change makes the state
//!   `Unknown`: the output was hidden or may show something else.
//! - Rendering errors happen before anything is sent and leave the state as it
//!   was.
//! - Every send first re-enumerates displays and re-checks the saved identity;
//!   on any doubt the output is closed and the user must reselect.

use crate::backend::{BackendKind, OutputBackend, OutputTarget, ShowReceipt, now_unix_ms};
use crate::demo::{DemoBackend, DemoControl};
use crate::display::{DisplayInfo, DisplaySelection, OutputRequirements, check_output, describe};
use crate::encoding::{InputMode, VideoModeSpec, decode_bgrx, encode_bgrx};
use crate::exulus_usb::{
    ExulusUsbAction, ExulusUsbKind, ExulusUsbRequest, ExulusUsbResult, ExulusUsbState,
    check_readback, validate_request,
};
use crate::profile::DeviceProfile;
use crate::wavelength::WavelengthReading;
use slm_core::experiment::{ExperimentItem, ItemSource, render_item};
use slm_core::{CodeFrame, GenerationProfile, PatternSpec, PhaseMapping};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

/// Sent once per Apply; the size difference between variants does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug)]
pub enum FrameSource {
    Codes(Arc<CodeFrame>),
    Generate {
        spec: PatternSpec,
        profile: GenerationProfile,
    },
    Experiment {
        item: ExperimentItem,
        asset: Option<PathBuf>,
    },
}

#[derive(Clone, Debug)]
pub struct ApplyItem {
    /// Experiment item ID, when applying from the experiment list.
    pub item_id: Option<String>,
    pub label: String,
    pub source: FrameSource,
}

// Apply carries the item inline; commands are rare, so no boxing.
#[allow(clippy::large_enum_variant)]
pub enum Command {
    ListDisplays {
        backend: BackendKind,
    },
    /// Acknowledged by exactly one [`Event::ConnectDone`] with `request`.
    Connect {
        request: u64,
        backend: BackendKind,
        selection: Option<DisplaySelection>,
        mode: Option<InputMode>,
        profile: DeviceProfile,
    },
    Apply {
        request: u64,
        item: ApplyItem,
    },
    Reset {
        request: u64,
    },
    Wavelength {
        backend: BackendKind,
        usb_device: u32,
        requested_nm: Option<u32>,
    },
    /// Thorlabs EXULUS USB list/read/write; only while disconnected.
    ExulusUsb {
        backend: BackendKind,
        request: ExulusUsbRequest,
    },
    /// Acknowledged by exactly one [`Event::DisconnectDone`] with `request`.
    Disconnect {
        request: u64,
    },
    /// Reset, close and stop the thread; replies with a summary.
    Shutdown {
        reply: Sender<Result<String, String>>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Showing {
    pub item_id: Option<String>,
    pub label: String,
    pub receipt: ShowReceipt,
}

/// `Connected` carries the display and receipt; the enum is sent rarely, so
/// its size is not a concern.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum DeviceState {
    Disconnected,
    Connecting,
    Connected {
        backend: BackendKind,
        display: DisplayInfo,
        mode: InputMode,
        showing: Showing,
    },
    /// Output state is not known; reconnect after reselecting the display.
    Unknown {
        reason: String,
    },
}

impl DeviceState {
    pub fn is_connected(&self) -> bool {
        matches!(self, DeviceState::Connected { .. })
    }
}

/// What the SLM display shows, for the GUI's "SLM Output" view.
#[derive(Clone, Debug)]
pub struct ShownFrame {
    pub frame: Arc<CodeFrame>,
    /// Profile max code (color scale).
    pub max_code: u16,
    /// Short display name, e.g. `DISPLAY2 · SLM-200`.
    pub display: String,
    pub receipt: ShowReceipt,
}

#[derive(Clone, Debug)]
pub enum Event {
    Displays {
        backend: BackendKind,
        result: Result<Vec<DisplayInfo>, String>,
        remote_session: bool,
    },
    State(DeviceState),
    /// The frame now on the SLM display, decoded back from the exact buffer
    /// the backend drew (Apply and Reset). Cleared by any state that is not
    /// connected.
    Shown(ShownFrame),
    /// The periodic check found the shown frame still exactly on the SLM
    /// display (Windows: geometry + desktop readback).
    OutputChecked {
        at_unix_ms: u64,
    },
    Applied {
        request: u64,
        item_id: Option<String>,
        label: String,
        receipt: ShowReceipt,
    },
    ApplyFailed {
        request: u64,
        item_id: Option<String>,
        label: String,
        error: String,
        /// `false` when the failure left the SLM output unknown.
        output_known: bool,
    },
    Wavelength(Result<WavelengthReading, String>),
    ExulusUsb {
        request: ExulusUsbRequest,
        result: Result<ExulusUsbResult, String>,
    },
    Log(String),
    /// Worker acknowledgement of one `Connect`. `Ok` carries the receipt of
    /// the backend-confirmed reset frame. `Err` says whether the output is
    /// still known (`true`: this attempt left nothing on screen).
    ConnectDone {
        request: u64,
        result: Result<ShowReceipt, ConnectFailure>,
    },
    /// Worker acknowledgement of one `Disconnect` (also emitted on shutdown
    /// with request 0) after the output was closed or found already closed.
    DisconnectDone {
        request: u64,
        report: DisconnectReport,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConnectFailure {
    pub error: String,
    pub output_known: bool,
}

/// What the reset-before-close step of a disconnect actually did.
#[derive(Clone, Debug, PartialEq)]
pub enum ResetOutcome {
    /// The backend confirmed the uniform reset frame before closing.
    Confirmed(ShowReceipt),
    /// The reset draw failed; the output was hidden and closed unverified.
    Failed(String),
    /// A session was open but its output was not trusted; no reset was sent.
    SkippedUnknown,
    /// No output was open. `was_unknown`: the previous output was unknown.
    NotOpen { was_unknown: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct DisconnectReport {
    pub reset: ResetOutcome,
    /// Uniform raw device code of the reset frame (profile `reset_code`).
    pub reset_code: Option<u16>,
    pub close_error: Option<String>,
    pub summary: String,
}

impl DisconnectReport {
    /// The backend confirmed the reset frame and the output closed without
    /// error. A backend receipt, not an optical measurement.
    pub fn reset_confirmed(&self) -> bool {
        matches!(self.reset, ResetOutcome::Confirmed(_)) && self.close_error.is_none()
    }

    /// Anything short of a confirmed reset and clean close (or nothing open
    /// from a known state) leaves the output unverified.
    pub fn failed(&self) -> bool {
        match &self.reset {
            ResetOutcome::Confirmed(_) => self.close_error.is_some(),
            ResetOutcome::NotOpen { was_unknown } => *was_unknown || self.close_error.is_some(),
            ResetOutcome::Failed(_) | ResetOutcome::SkippedUnknown => true,
        }
    }
}

pub type BackendFactory = Box<dyn Fn(BackendKind) -> Result<Box<dyn OutputBackend>, String> + Send>;

pub fn default_factory(demo: DemoControl) -> BackendFactory {
    Box::new(move |kind| match kind {
        BackendKind::Demo => Ok(Box::new(DemoBackend::new(demo.clone())) as Box<dyn OutputBackend>),
        #[cfg(windows)]
        BackendKind::WindowsDisplay => {
            Ok(Box::new(crate::windows::WindowsBackend::new()) as Box<dyn OutputBackend>)
        }
        #[cfg(not(windows))]
        BackendKind::WindowsDisplay => {
            Err("Windows display output is only available on Windows".into())
        }
    })
}

struct Session {
    backend: Box<dyn OutputBackend>,
    selection: DisplaySelection,
    mode: InputMode,
    video: VideoModeSpec,
    profile: DeviceProfile,
    display: DisplayInfo,
}

/// The model's spec for `mode`; a mode the model does not have resolves to
/// an unsupported spec so the display check refuses it with a reason.
fn resolve_video(profile: &DeviceProfile, mode: InputMode) -> VideoModeSpec {
    profile.video_mode(mode).unwrap_or(VideoModeSpec {
        mode,
        encoding: profile.effective_encoding(),
        refresh_hz: 0.,
        label: "not an input mode of this model",
        unsupported_reason: Some(
            "The confirmed input mode does not belong to the selected SLM model. Confirm the mode again.",
        ),
    })
}

struct Worker {
    factory: BackendFactory,
    events: Sender<Event>,
    notify: Box<dyn Fn() + Send>,
    session: Option<Session>,
    state: DeviceState,
    demo_wavelength_nm: u32,
    /// Simulated USB devices for the Demo backend.
    demo: DemoControl,
    /// When the shown frame was last drawn or re-verified.
    last_check: std::time::Instant,
}

/// How often the shown frame is re-verified while connected.
pub const OUTPUT_CHECK_INTERVAL: Duration = Duration::from_secs(2);

impl Worker {
    fn emit(&self, event: Event) {
        let _ = self.events.send(event);
        (self.notify)();
    }
    fn log(&self, message: impl Into<String>) {
        self.emit(Event::Log(message.into()));
    }
    fn set_state(&mut self, state: DeviceState) {
        if self.state != state {
            self.state = state.clone();
            self.emit(Event::State(state));
        }
    }

    fn list_displays(&mut self, kind: BackendKind) {
        // Reuse the open backend so enumeration matches what output uses.
        let result = match &mut self.session {
            Some(session) if session.backend.kind() == kind => session
                .backend
                .list_displays()
                .map(|d| (d, session.backend.remote_session())),
            _ => (self.factory)(kind).and_then(|mut backend| {
                let remote = backend.remote_session();
                backend.list_displays().map(|d| (d, remote))
            }),
        };
        let (result, remote_session) = match result {
            Ok((displays, remote)) => (Ok(displays), remote),
            Err(e) => (Err(e), false),
        };
        self.emit(Event::Displays {
            backend: kind,
            result,
            remote_session,
        });
    }

    fn reset_frame(profile: &DeviceProfile) -> CodeFrame {
        let raster = profile.generation.raster;
        CodeFrame::uniform(raster.width, raster.height, profile.reset_code)
    }

    fn connect(
        &mut self,
        request: u64,
        kind: BackendKind,
        selection: Option<DisplaySelection>,
        mode: Option<InputMode>,
        profile: DeviceProfile,
    ) {
        let result = self.connect_inner(kind, selection, mode, profile);
        self.emit(Event::ConnectDone { request, result });
    }

    fn connect_inner(
        &mut self,
        kind: BackendKind,
        selection: Option<DisplaySelection>,
        mode: Option<InputMode>,
        profile: DeviceProfile,
    ) -> Result<ShowReceipt, ConnectFailure> {
        let known = |error: String| ConnectFailure {
            error,
            output_known: true,
        };
        if self.session.is_some() {
            let e = "Connect ignored: disconnect first, then select the display and reconnect.";
            self.log(e);
            return Err(known(e.into()));
        }
        if let DeviceState::Unknown { .. } = self.state {
            let e = "Connect ignored: the output state is unknown; disconnect first.";
            self.log(e);
            return Err(ConnectFailure {
                error: e.into(),
                output_known: false,
            });
        }
        if let Err(e) = profile.validate() {
            self.log(format!("Connect refused: {e}"));
            self.set_state(DeviceState::Disconnected);
            return Err(known(format!("Connect refused: {e}")));
        }
        self.set_state(DeviceState::Connecting);
        let mut backend = match (self.factory)(kind) {
            Ok(b) => b,
            Err(e) => {
                self.log(format!("Connect failed: {e}"));
                self.set_state(DeviceState::Disconnected);
                return Err(known(format!("Connect failed: {e}")));
            }
        };
        let raster = profile.generation.raster;
        let requirements = OutputRequirements {
            width: raster.width,
            height: raster.height,
            video: mode.map(|m| resolve_video(&profile, m)),
        };
        let checked = backend
            .list_displays()
            .map_err(|e| format!("Enumerate displays: {e}"))
            .and_then(|displays| {
                check_output(
                    selection.as_ref(),
                    &displays,
                    &requirements,
                    backend.remote_session(),
                )
                .map_err(|reasons| describe(&reasons))
            });
        let display = match checked {
            Ok(d) => d,
            Err(e) => {
                self.log(format!("Connect refused, nothing was sent: {e}"));
                self.set_state(DeviceState::Disconnected);
                return Err(known(format!("Connect refused, nothing was sent: {e}")));
            }
        };
        let (Some(selection), Some(mode)) = (selection, mode) else {
            unreachable!("check_output requires a selection and a confirmed mode")
        };
        let video = resolve_video(&profile, mode);
        let target = OutputTarget {
            display: display.clone(),
            mode,
            video,
        };
        if let Err(e) = backend.open(&target) {
            let _ = backend.close();
            self.log(format!("Connect failed while creating the output: {e}"));
            self.set_state(DeviceState::Disconnected);
            return Err(known(format!(
                "Connect failed while creating the output: {e}"
            )));
        }
        self.session = Some(Session {
            backend,
            selection,
            mode,
            video,
            profile: profile.clone(),
            display: display.clone(),
        });
        let reset = Self::reset_frame(&profile);
        match self.show(&reset) {
            Ok(receipt) => {
                self.log(format!(
                    "Connected to {} ({}); reset pattern code {} shown: {}.",
                    display.label(),
                    mode.short(),
                    profile.reset_code,
                    receipt.verification.label()
                ));
                self.set_state(DeviceState::Connected {
                    backend: kind,
                    display,
                    mode,
                    showing: Showing {
                        item_id: None,
                        label: format!("Reset pattern (code {})", profile.reset_code),
                        receipt: receipt.clone(),
                    },
                });
                Ok(receipt)
            }
            Err(e) => {
                self.log(format!("Initial reset pattern failed: {e}"));
                self.set_state(DeviceState::Unknown { reason: e.clone() });
                Err(ConnectFailure {
                    error: format!("Initial reset pattern failed: {e}"),
                    output_known: false,
                })
            }
        }
    }

    /// Revalidate, encode and draw. On a draw or identity failure the output
    /// is closed and `Err` is returned; the caller marks the state unknown.
    fn show(&mut self, frame: &CodeFrame) -> Result<ShowReceipt, String> {
        let session = self.session.as_mut().ok_or("Not connected")?;
        let raster = session.profile.generation.raster;
        if (frame.width, frame.height) != (raster.width, raster.height) {
            return Err(format!(
                "Frame is {}×{}; the SLM needs {}×{}",
                frame.width, frame.height, raster.width, raster.height
            ));
        }
        let encoded = encode_bgrx(frame, &session.video, session.profile.generation.max_code)?;
        let requirements = OutputRequirements {
            width: raster.width,
            height: raster.height,
            video: Some(session.video),
        };
        let recheck = session
            .backend
            .list_displays()
            .map_err(|e| format!("Enumerate displays: {e}"))
            .and_then(|displays| {
                check_output(
                    Some(&session.selection),
                    &displays,
                    &requirements,
                    session.backend.remote_session(),
                )
                .map_err(|reasons| describe(&reasons))
            })
            .and_then(|display| {
                if display.desktop == session.display.desktop {
                    Ok(display)
                } else {
                    Err("The display moved in the Windows layout since Connect. Reconnect.".into())
                }
            });
        if let Err(e) = recheck {
            let _ = session.backend.close();
            self.session = None;
            return Err(format!("Output stopped and hidden: {e}"));
        }
        match session.backend.show(&encoded) {
            Ok(verification) => {
                let receipt = ShowReceipt {
                    digest: frame.digest(),
                    uniform_code: frame.uniform_code(),
                    verification,
                    display: session.display.label(),
                    mode: session.mode,
                    at_unix_ms: now_unix_ms(),
                };
                self.last_check = std::time::Instant::now();
                // Decode the drawn buffer, so the GUI shows what the display
                // gets, not what was requested.
                let max_code = session.profile.generation.max_code;
                let display = format!(
                    "{} · {}",
                    session.display.gdi_name.trim_start_matches(r"\\.\"),
                    session.display.friendly_name
                );
                match decode_bgrx(&encoded, raster.width, raster.height, &session.video) {
                    Ok(decoded) => self.emit(Event::Shown(ShownFrame {
                        frame: Arc::new(decoded),
                        max_code,
                        display,
                        receipt: receipt.clone(),
                    })),
                    Err(e) => self.log(format!("Cannot decode the shown frame for display: {e}")),
                }
                Ok(receipt)
            }
            Err(e) => {
                let _ = session.backend.close();
                self.session = None;
                Err(format!("Draw failed; output hidden: {e}"))
            }
        }
    }

    fn apply(&mut self, request: u64, item: ApplyItem) {
        let fail = |worker: &mut Worker, error: String, output_known: bool| {
            worker.emit(Event::ApplyFailed {
                request,
                item_id: item.item_id.clone(),
                label: item.label.clone(),
                error,
                output_known,
            });
        };
        let active = self
            .session
            .as_ref()
            .filter(|_| self.state.is_connected())
            .map(|session| (&session.profile.generation, session.profile.model));
        let Some((active, active_model)) = active else {
            let reason = match &self.state {
                DeviceState::Unknown { .. } => {
                    "Output state is unknown; disconnect, reselect and reconnect first"
                }
                _ => "Not connected; nothing was sent",
            };
            fail(
                self,
                reason.into(),
                !matches!(self.state, DeviceState::Unknown { .. }),
            );
            return;
        };
        // Every source that records the profile it was made with (Uniform
        // and imported CSV included) must match the connected panel: same
        // raster, same code range and, when recorded, the same model. A code
        // valid on another model means a different phase here.
        let recorded = match &item.source {
            FrameSource::Generate { profile, .. } => Some((profile, None)),
            FrameSource::Experiment { item, .. } => Some((&item.profile, item.model.as_deref())),
            FrameSource::Codes(_) => None,
        };
        if let Some((profile, model)) = recorded
            && (profile.raster != active.raster
                || profile.max_code != active.max_code
                || model.is_some_and(|m| m != active_model.id()))
        {
            let made_for = model.map_or_else(
                || {
                    format!(
                        "a {}×{} panel with codes 0–{}",
                        profile.raster.width, profile.raster.height, profile.max_code
                    )
                },
                |m| {
                    crate::profile::SlmModel::ALL
                        .iter()
                        .find(|x| x.id() == m)
                        .map_or_else(|| m.to_string(), |x| x.label().to_string())
                },
            );
            fail(
                self,
                format!(
                    "Not sent (previous pattern still shown): pattern was made for {made_for}, not the connected {}. Add it again for this model.",
                    active_model.label()
                ),
                true,
            );
            return;
        }
        let generated = match &item.source {
            FrameSource::Generate { spec, profile } => Some((spec, profile)),
            FrameSource::Experiment { item, .. } => match &item.source {
                ItemSource::Generated { spec } => Some((spec, &item.profile)),
                _ => None,
            },
            _ => None,
        };
        if let Some((spec, profile)) = generated
            && !matches!(spec, PatternSpec::Uniform { .. })
            && (profile.max_code != active.max_code
                || profile.calibration.mapping != active.calibration.mapping
                || (active.calibration.mapping == PhaseMapping::Notebook
                    && profile.calibration != active.calibration))
        {
            fail(
                self,
                "Not sent (previous pattern still shown): pattern phase mapping differs from the connected profile. Reconnect with a matching profile or add a new pattern.".into(),
                true,
            );
            return;
        }
        let frame = match &item.source {
            FrameSource::Codes(frame) => Ok((**frame).clone()),
            FrameSource::Generate { spec, profile } => spec.render(profile).map(|r| r.into_code()),
            FrameSource::Experiment { item, asset } => {
                render_item(item, asset.as_deref()).map(|r| r.into_code())
            }
        };
        let frame = match frame {
            Ok(frame) => frame,
            Err(e) => {
                fail(
                    self,
                    format!("Not sent (previous pattern still shown): {e}"),
                    true,
                );
                return;
            }
        };
        match self.show(&frame) {
            Ok(receipt) => {
                if let DeviceState::Connected {
                    backend,
                    display,
                    mode,
                    ..
                } = self.state.clone()
                {
                    self.set_state(DeviceState::Connected {
                        backend,
                        display,
                        mode,
                        showing: Showing {
                            item_id: item.item_id.clone(),
                            label: item.label.clone(),
                            receipt: receipt.clone(),
                        },
                    });
                }
                self.emit(Event::Applied {
                    request,
                    item_id: item.item_id,
                    label: item.label,
                    receipt,
                });
            }
            Err(e) => {
                // A size or encoding error is caught before drawing and
                // leaves the session open and the previous frame shown.
                if self.session.is_some() {
                    fail(
                        self,
                        format!("Not sent (previous pattern still shown): {e}"),
                        true,
                    );
                } else {
                    self.set_state(DeviceState::Unknown { reason: e.clone() });
                    fail(self, e, false);
                }
            }
        }
    }

    fn reset(&mut self, request: u64) {
        let Some(session) = &self.session else {
            self.emit(Event::ApplyFailed {
                request,
                item_id: None,
                label: "Reset pattern".into(),
                error: "Not connected; nothing was sent".into(),
                output_known: !matches!(self.state, DeviceState::Unknown { .. }),
            });
            return;
        };
        let code = session.profile.reset_code;
        let frame = Arc::new(Self::reset_frame(&session.profile));
        self.apply(
            request,
            ApplyItem {
                item_id: None,
                label: format!("Reset pattern (code {code})"),
                source: FrameSource::Codes(frame),
            },
        );
    }

    /// Reset (when the output is trusted), then close. Emits the
    /// `DisconnectDone` acknowledgement for `request`; `Err` when the output
    /// is left unverified.
    fn disconnect(&mut self, request: u64) -> Result<String, String> {
        let report = self.disconnect_inner();
        let summary = report.summary.clone();
        let failed = report.failed();
        self.emit(Event::DisconnectDone { request, report });
        if failed { Err(summary) } else { Ok(summary) }
    }

    fn disconnect_inner(&mut self) -> DisconnectReport {
        let (reset, reset_code, mut summary) = match &self.session {
            None => {
                let was_unknown = matches!(self.state, DeviceState::Unknown { .. });
                self.set_state(DeviceState::Disconnected);
                let summary = if was_unknown {
                    "Disconnected. The SLM output state was unknown and is still unverified."
                } else {
                    "Already disconnected."
                };
                return DisconnectReport {
                    reset: ResetOutcome::NotOpen { was_unknown },
                    reset_code: None,
                    close_error: None,
                    summary: summary.into(),
                };
            }
            Some(session) => {
                let profile = session.profile.clone();
                if self.state.is_connected() {
                    match self.show(&Self::reset_frame(&profile)) {
                        Ok(receipt) => (
                            ResetOutcome::Confirmed(receipt),
                            Some(profile.reset_code),
                            format!(
                                "Reset pattern code {} sent before closing.",
                                profile.reset_code
                            ),
                        ),
                        Err(e) => (
                            ResetOutcome::Failed(e.clone()),
                            Some(profile.reset_code),
                            format!("Reset before closing failed: {e}."),
                        ),
                    }
                } else {
                    (
                        ResetOutcome::SkippedUnknown,
                        Some(profile.reset_code),
                        "Output state was unknown; no reset was sent.".into(),
                    )
                }
            }
        };
        let mut close_error = None;
        if let Some(mut session) = self.session.take()
            && let Err(e) = session.backend.close()
        {
            summary.push_str(&format!(" Close output failed: {e}."));
            close_error = Some(e);
        }
        self.set_state(DeviceState::Disconnected);
        summary
            .push_str(" Output session ended; what the SLM shows after closing is not verified.");
        DisconnectReport {
            reset,
            reset_code,
            close_error,
            summary,
        }
    }

    fn poll(&mut self) {
        let Some(session) = &mut self.session else {
            return;
        };
        if let Some(reason) = session.backend.take_invalidation() {
            let _ = session.backend.close();
            self.session = None;
            let reason = format!("{reason} Output hidden; reselect the display and reconnect.");
            self.log(reason.clone());
            self.set_state(DeviceState::Unknown { reason });
            return;
        }
        // Keep checking that the applied frame is what the SLM display
        // shows: another window, a notification or color processing on the
        // SLM screen makes the output unknown.
        if !self.state.is_connected() || self.last_check.elapsed() < OUTPUT_CHECK_INTERVAL {
            return;
        }
        self.last_check = std::time::Instant::now();
        match session.backend.recheck() {
            Ok(()) => self.emit(Event::OutputChecked {
                at_unix_ms: now_unix_ms(),
            }),
            Err(e) => {
                let _ = session.backend.close();
                self.session = None;
                let reason = format!(
                    "Output check failed: {e}. The applied pattern may no longer be on the SLM; output hidden. Reselect the display and reconnect."
                );
                self.log(reason.clone());
                self.set_state(DeviceState::Unknown { reason });
            }
        }
    }

    fn run(mut self, commands: Receiver<Command>) {
        loop {
            match commands.recv_timeout(Duration::from_millis(200)) {
                Ok(Command::ListDisplays { backend }) => self.list_displays(backend),
                Ok(Command::Connect {
                    request,
                    backend,
                    selection,
                    mode,
                    profile,
                }) => self.connect(request, backend, selection, mode, profile),
                Ok(Command::Apply { request, item }) => self.apply(request, item),
                Ok(Command::Reset { request }) => self.reset(request),
                Ok(Command::Wavelength {
                    backend,
                    usb_device,
                    requested_nm,
                }) => {
                    let result = self.wavelength(backend, usb_device, requested_nm);
                    self.emit(Event::Wavelength(result));
                }
                Ok(Command::ExulusUsb { backend, request }) => {
                    let result = self.exulus_usb(backend, &request);
                    self.emit(Event::ExulusUsb { request, result });
                }
                Ok(Command::Disconnect { request }) => {
                    let summary = self.disconnect(request);
                    self.log(summary.unwrap_or_else(|e| e));
                }
                Ok(Command::Shutdown { reply }) => {
                    let summary = self.disconnect(0);
                    let _ = reply.send(summary);
                    return;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    let _ = self.disconnect(0);
                    return;
                }
            }
            self.poll();
        }
    }

    fn wavelength(
        &mut self,
        backend: BackendKind,
        usb_device: u32,
        requested_nm: Option<u32>,
    ) -> Result<WavelengthReading, String> {
        if !matches!(self.state, DeviceState::Disconnected) {
            return Err("Disconnect video output before changing the wavelength".into());
        }
        if usb_device == 0
            || requested_nm.is_some_and(|nm| !crate::wavelength::SANTEC_WAVELENGTH_NM.contains(&nm))
        {
            return Err("Enter a USB device number and a wavelength from 450 to 1600 nm".into());
        }
        match backend {
            BackendKind::Demo => {
                if let Some(nm) = requested_nm {
                    self.demo_wavelength_nm = nm;
                }
                Ok(WavelengthReading {
                    nm: self.demo_wavelength_nm,
                    phase_bits: None,
                })
            }
            BackendKind::WindowsDisplay => {
                crate::wavelength::santec_wavelength(usb_device, requested_nm)
            }
        }
    }
}

impl Worker {
    fn exulus_usb(
        &mut self,
        backend: BackendKind,
        request: &ExulusUsbRequest,
    ) -> Result<ExulusUsbResult, String> {
        if !matches!(self.state, DeviceState::Disconnected) {
            return Err("Disconnect video output before using EXULUS USB control".into());
        }
        validate_request(request)?;
        match backend {
            BackendKind::Demo => self.demo.with_exulus(request.kind, |device| {
                let state = |d: &crate::demo::DemoExulus| ExulusUsbState {
                    serial: d.serial.clone(),
                    phase_stroke: (request.kind == ExulusUsbKind::Hd).then_some(d.phase_stroke),
                    flip_h: d.flip_h,
                    flip_v: d.flip_v,
                    test_pattern: (request.kind == ExulusUsbKind::Hd).then_some(d.test_pattern),
                };
                let found = |serial: &str| {
                    if serial == device.serial {
                        Ok(())
                    } else {
                        Err(format!("EXULUS {serial} is not connected"))
                    }
                };
                match &request.action {
                    ExulusUsbAction::List => Ok(ExulusUsbResult::Devices(vec![
                        crate::exulus_usb::ExulusDeviceInfo {
                            serial: device.serial.clone(),
                            description: device.description.clone(),
                        },
                    ])),
                    ExulusUsbAction::Read { serial } => {
                        found(serial)?;
                        Ok(ExulusUsbResult::State(state(device)))
                    }
                    ExulusUsbAction::Write {
                        serial,
                        phase_stroke,
                        flip_h,
                        flip_v,
                        test_pattern_off,
                        save_default,
                    } => {
                        found(serial)?;
                        if !std::mem::take(&mut device.ignore_next_write) {
                            if *test_pattern_off {
                                device.test_pattern = false;
                            }
                            if let Some(mode) = phase_stroke {
                                device.phase_stroke = *mode;
                            }
                            device.flip_h = *flip_h;
                            device.flip_v = *flip_v;
                        }
                        let readback = state(device);
                        check_readback(&request.action, &readback)?;
                        if *save_default {
                            device.saved_defaults += 1;
                        }
                        Ok(ExulusUsbResult::State(readback))
                    }
                }
            }),
            BackendKind::WindowsDisplay => crate::exulus_usb::exulus_usb(request),
        }
    }
}

pub struct DeviceWorker {
    commands: Sender<Command>,
    events: Receiver<Event>,
    thread: Option<JoinHandle<()>>,
    next_request: u64,
}

impl DeviceWorker {
    pub fn spawn(factory: BackendFactory, notify: Box<dyn Fn() + Send>) -> Self {
        Self::spawn_with_demo(factory, DemoControl::default(), notify)
    }

    /// As `spawn`; `demo` also simulates the USB devices of the Demo backend
    /// (pass the same control as the factory so tests see one device).
    pub fn spawn_with_demo(
        factory: BackendFactory,
        demo: DemoControl,
        notify: Box<dyn Fn() + Send>,
    ) -> Self {
        let (commands, command_rx) = channel();
        let (event_tx, events) = channel();
        let worker = Worker {
            factory,
            events: event_tx,
            notify,
            session: None,
            state: DeviceState::Disconnected,
            demo_wavelength_nm: 795,
            demo,
            last_check: std::time::Instant::now(),
        };
        let thread = std::thread::Builder::new()
            .name("slm-device".into())
            .spawn(move || worker.run(command_rx))
            .expect("spawn device worker");
        Self {
            commands,
            events,
            thread: Some(thread),
            next_request: 1,
        }
    }

    pub fn request_id(&mut self) -> u64 {
        let id = self.next_request;
        self.next_request += 1;
        id
    }

    pub fn send(&self, command: Command) -> Result<(), String> {
        self.commands
            .send(command)
            .map_err(|_| "Device worker stopped".to_string())
    }

    pub fn try_events(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    /// Blocking wait for the next event (tests and headless smoke runs).
    pub fn wait_event(&self, timeout: Duration) -> Option<Event> {
        self.events.recv_timeout(timeout).ok()
    }

    /// Reset and close the output, then stop the worker.
    pub fn shutdown(&mut self, timeout: Duration) -> Result<String, String> {
        let (reply, rx) = channel();
        self.send(Command::Shutdown { reply })?;
        let result = rx.recv_timeout(timeout).map_err(|_| {
            "Device worker did not confirm shutdown in time; output state unknown".to_string()
        })?;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        result
    }
}

impl Drop for DeviceWorker {
    fn drop(&mut self) {
        if self.thread.is_some() {
            let _ = self.shutdown(Duration::from_secs(3));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::demo_displays;
    use crate::profile::SlmModel;
    use slm_core::{AngleValue, Geometry, PeriodValue, PhaseValue, WaveComponent, Waveform};

    struct Rig {
        worker: DeviceWorker,
        demo: DemoControl,
    }

    fn rig() -> Rig {
        let demo = DemoControl::default();
        let worker = DeviceWorker::spawn_with_demo(
            default_factory(demo.clone()),
            demo.clone(),
            Box::new(|| {}),
        );
        Rig { worker, demo }
    }

    fn slm_selection() -> DisplaySelection {
        demo_displays()[1].selection()
    }

    impl Rig {
        /// Wait for the first event `f` accepts, within one overall deadline.
        fn until<T>(&self, mut f: impl FnMut(&Event) -> Option<T>) -> T {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
                if let Some(event) = self.worker.wait_event(left)
                    && let Some(value) = f(&event)
                {
                    return value;
                }
            }
            panic!("expected event did not arrive within 5 s");
        }
        fn usb(
            &self,
            kind: ExulusUsbKind,
            action: ExulusUsbAction,
        ) -> Result<ExulusUsbResult, String> {
            self.worker
                .send(Command::ExulusUsb {
                    backend: BackendKind::Demo,
                    request: ExulusUsbRequest { kind, action },
                })
                .unwrap();
            self.until(|e| match e {
                Event::ExulusUsb { result, .. } => Some(result.clone()),
                _ => None,
            })
        }
        fn state(&self) -> DeviceState {
            self.until(|e| match e {
                Event::State(DeviceState::Connecting) => None,
                Event::State(s) => Some(s.clone()),
                _ => None,
            })
        }
        fn connect(&self, mode: Option<InputMode>) -> DeviceState {
            self.worker
                .send(Command::Connect {
                    request: 0,
                    backend: BackendKind::Demo,
                    selection: Some(slm_selection()),
                    mode,
                    profile: DeviceProfile::santec_slm200_candidate(),
                })
                .unwrap();
            self.state()
        }
        /// Apply and return its result with the last `State` seen while
        /// waiting (a failure emits `State(Unknown)` before `ApplyFailed`).
        fn apply_with_state(&mut self, source: FrameSource) -> (Event, Option<DeviceState>) {
            let request = self.worker.request_id();
            self.worker
                .send(Command::Apply {
                    request,
                    item: ApplyItem {
                        item_id: Some("item".into()),
                        label: "test".into(),
                        source,
                    },
                })
                .unwrap();
            let mut last_state = None;
            let event = self.until(|e| match e {
                Event::State(s) => {
                    last_state = Some(s.clone());
                    None
                }
                Event::Applied { request: r, .. } | Event::ApplyFailed { request: r, .. }
                    if *r == request =>
                {
                    Some(e.clone())
                }
                _ => None,
            });
            (event, last_state)
        }
        fn apply(&mut self, source: FrameSource) -> Event {
            self.apply_with_state(source).0
        }
    }

    fn wave_spec() -> FrameSource {
        FrameSource::Generate {
            spec: PatternSpec::SingleWave {
                wave: WaveComponent {
                    period: PeriodValue::px(100.),
                    waveform: Waveform::Ramp,
                    initial_phase: PhaseValue::zero(),
                },
                geometry: Geometry {
                    center_offset_px: [-16, 110],
                    rotation: AngleValue::degrees(15.),
                },
            },
            profile: DeviceProfile::santec_slm200_candidate().generation,
        }
    }

    #[test]
    fn exulus_se1_connects_and_shows_8_bit_gray() {
        let mut r = rig();
        let exulus = DeviceProfile::thorlabs_exulus_se1();
        let display = demo_displays()[2].selection();
        // The 1920 × 1200 SLM-200 output is refused for a 1080-line panel.
        r.worker
            .send(Command::Connect {
                request: 0,
                backend: BackendKind::Demo,
                selection: Some(slm_selection()),
                mode: Some(InputMode::Hz60),
                profile: exulus.clone(),
            })
            .unwrap();
        assert_eq!(r.state(), DeviceState::Disconnected);
        r.worker
            .send(Command::Connect {
                request: 0,
                backend: BackendKind::Demo,
                selection: Some(display),
                mode: Some(InputMode::Hz60),
                profile: exulus.clone(),
            })
            .unwrap();
        assert!(r.state().is_connected());
        let source = FrameSource::Generate {
            spec: PatternSpec::SingleWave {
                wave: WaveComponent {
                    period: PeriodValue::px(16.),
                    waveform: Waveform::Ramp,
                    initial_phase: PhaseValue::zero(),
                },
                geometry: Geometry {
                    center_offset_px: [0, 0],
                    rotation: AngleValue::degrees(0.),
                },
            },
            profile: exulus.generation,
        };
        let expected = match &source {
            FrameSource::Generate { spec, profile } => spec.render(profile).unwrap().into_code(),
            _ => unreachable!(),
        };
        assert!(matches!(r.apply(source), Event::Applied { .. }));
        let shown = r.demo.lock().last_frame.clone().unwrap();
        assert_eq!(shown, expected);
        assert_eq!((shown.width, shown.height), (1920, 1080));
        assert!(shown.data.iter().all(|&c| c <= 255));
        assert!(shown.data.iter().any(|&c| c > 200));
        // A Santec 10-bit pattern is refused; the previous output stays.
        assert!(matches!(r.apply(wave_spec()), Event::ApplyFailed { .. }));
        assert!(matches!(
            r.apply(FrameSource::Codes(Arc::new(CodeFrame::uniform(
                1920, 1080, 256
            )))),
            Event::ApplyFailed { .. }
        ));
        assert_eq!(r.demo.lock().last_frame.as_ref(), Some(&shown));
    }

    fn connect_model(r: &Rig, model: SlmModel, mode: InputMode) -> DeviceState {
        let display = demo_displays()[crate::demo::demo_display_for(model)].selection();
        r.worker
            .send(Command::Connect {
                request: 0,
                backend: BackendKind::Demo,
                selection: Some(display),
                mode: Some(mode),
                profile: DeviceProfile::for_model(model),
            })
            .unwrap();
        r.state()
    }

    fn single_wave(model: SlmModel) -> FrameSource {
        FrameSource::Generate {
            spec: PatternSpec::SingleWave {
                wave: WaveComponent {
                    period: PeriodValue::px(37.),
                    waveform: Waveform::Ramp,
                    initial_phase: PhaseValue::zero(),
                },
                geometry: Geometry {
                    center_offset_px: [5, -3],
                    rotation: AngleValue::degrees(20.),
                },
            },
            profile: DeviceProfile::for_model(model).generation,
        }
    }

    #[test]
    fn every_model_round_trips_on_its_demo_display() {
        for model in SlmModel::ALL {
            let mut r = rig();
            let mode = model.default_video_mode().mode;
            assert!(
                connect_model(&r, model, mode).is_connected(),
                "{}",
                model.label()
            );
            let request = r.worker.request_id();
            r.worker.send(Command::Reset { request }).unwrap();
            r.until(|e| match e {
                Event::Applied { request: q, .. } if *q == request => Some(()),
                Event::ApplyFailed {
                    request: q, error, ..
                } if *q == request => {
                    panic!("{}: reset failed: {error}", model.label())
                }
                _ => None,
            });
            let source = single_wave(model);
            let FrameSource::Generate { spec, profile } = &source else {
                unreachable!()
            };
            let expected = spec.render(profile).unwrap().into_code();
            let event = r.apply(source);
            assert!(
                matches!(event, Event::Applied { .. }),
                "{}: {event:?}",
                model.label()
            );
            assert_eq!(r.demo.lock().last_frame.as_ref(), Some(&expected));
            r.worker.send(Command::Disconnect { request: 0 }).unwrap();
            assert_eq!(r.state(), DeviceState::Disconnected, "{}", model.label());
            assert!(!r.demo.lock().open);
        }
    }

    #[test]
    fn same_raster_models_refuse_each_others_patterns() {
        use slm_core::experiment::ExperimentItem;
        let item = |model: SlmModel, hint: bool, source: ItemSource| ExperimentItem {
            id: "x".into(),
            label: "x".into(),
            profile: DeviceProfile::for_model(model).generation,
            source,
            sweep: None,
            model: hint.then(|| model.id().into()),
        };
        let uniform = || ItemSource::Generated {
            spec: PatternSpec::Uniform { code: 100 },
        };
        let csv = || ItemSource::ImportedCsv {
            file: "p.csv".into(),
            sha256: String::new(),
            original_name: "p.csv".into(),
            width: 1920,
            height: 1200,
        };
        // Santec SLM-200 and EXULUS-HD2/HD3 are all 1920 × 1200 @ 60 Hz.
        for (made_for, connected, hint) in [
            (SlmModel::SantecSlm200, SlmModel::ThorlabsExulusHd2, false),
            (SlmModel::SantecSlm200, SlmModel::ThorlabsExulusHd2, true),
            (SlmModel::ThorlabsExulusHd2, SlmModel::SantecSlm200, false),
            (SlmModel::ThorlabsExulusHd2, SlmModel::SantecSlm200, true),
            (
                SlmModel::ThorlabsExulusHd2,
                SlmModel::ThorlabsExulusHd3,
                true,
            ),
        ] {
            let mut r = rig();
            assert!(connect_model(&r, connected, InputMode::Hz60).is_connected());
            let shown = r.demo.lock().last_frame.clone();
            for source in [uniform(), csv()] {
                let event = r.apply(FrameSource::Experiment {
                    item: item(made_for, hint, source),
                    asset: None,
                });
                match event {
                    Event::ApplyFailed {
                        output_known: true,
                        error,
                        ..
                    } => assert!(error.contains("made for"), "{error}"),
                    other => panic!(
                        "{} item on {}: {other:?}",
                        made_for.label(),
                        connected.label()
                    ),
                }
            }
            assert_eq!(r.demo.lock().last_frame, shown);
        }
    }

    #[test]
    fn shown_event_carries_the_drawn_frame() {
        let mut r = rig();
        assert!(r.connect(Some(InputMode::Hz60)).is_connected());
        let request = r.worker.request_id();
        r.worker
            .send(Command::Apply {
                request,
                item: ApplyItem {
                    item_id: None,
                    label: "wave".into(),
                    source: wave_spec(),
                },
            })
            .unwrap();
        let shown = r.until(|e| match e {
            Event::Shown(s) => Some(s.clone()),
            _ => None,
        });
        let drawn = r.demo.lock().last_frame.clone().unwrap();
        // Decoded from the drawn buffer: identical to what the display got.
        assert_eq!(*shown.frame, drawn);
        assert_eq!(shown.receipt.digest, drawn.digest());
        assert_eq!(shown.max_code, 1023);
        assert!(shown.display.contains("DISPLAY2"), "{}", shown.display);
    }

    #[test]
    fn shown_frame_is_rechecked_while_connected() {
        let mut r = rig();
        assert!(r.connect(Some(InputMode::Hz60)).is_connected());
        assert!(matches!(r.apply(wave_spec()), Event::Applied { .. }));
        // Periodic checks confirm the frame is still on the display.
        r.until(|e| matches!(e, Event::OutputChecked { .. }).then_some(()));
        assert!(r.demo.lock().checks >= 1);
        // Something covers the SLM: output is hidden and becomes unknown.
        r.demo.lock().fail_next_check = Some("covered".into());
        let reason = r.until(|e| match e {
            Event::State(DeviceState::Unknown { reason }) => Some(reason.clone()),
            _ => None,
        });
        assert!(reason.contains("Output check failed: covered"), "{reason}");
        assert!(!r.demo.lock().open);
        // Nothing more is sent until the user reconnects.
        assert!(matches!(
            r.apply(wave_spec()),
            Event::ApplyFailed {
                output_known: false,
                ..
            }
        ));
    }

    #[test]
    fn exulus_4k1_runs_at_30_hz_only() {
        let k4 = SlmModel::ThorlabsExulus4k1;
        let r = rig();
        // The model has no 60 Hz mode: refused before anything is drawn.
        assert_eq!(
            connect_model(&r, k4, InputMode::Hz60),
            DeviceState::Disconnected
        );
        // A 4K display running at 60 Hz does not match the 30 Hz mode.
        let index = crate::demo::demo_display_for(k4);
        r.demo.lock().displays[index].refresh_hz = Some(60.);
        assert_eq!(
            connect_model(&r, k4, InputMode::Hz30),
            DeviceState::Disconnected
        );
        r.demo.lock().displays[index].refresh_hz = Some(30.);
        assert!(connect_model(&r, k4, InputMode::Hz30).is_connected());
        assert_eq!(r.demo.lock().shows, 1);
    }

    #[test]
    fn mismatched_phase_mapping_leaves_the_previous_output() {
        let mut r = rig();
        assert!(r.connect(Some(InputMode::Hz60)).is_connected());
        let FrameSource::Generate { spec, mut profile } = wave_spec() else {
            unreachable!();
        };
        profile.calibration.mapping = PhaseMapping::FullScale2Pi;
        let item = ExperimentItem::generated("different phase mapping".into(), spec, profile);
        let event = r.apply(FrameSource::Experiment { item, asset: None });
        assert!(
            matches!(event, Event::ApplyFailed { output_known: true, error, .. } if error.contains("phase mapping"))
        );
        assert_eq!(r.demo.lock().shows, 1);
    }

    #[test]
    fn unsupported_120hz_sends_nothing() {
        let r = rig();
        assert_eq!(r.connect(Some(InputMode::Hz120)), DeviceState::Disconnected);
        assert_eq!(r.demo.lock().shows, 0);
        assert!(!r.demo.lock().open);
    }

    #[test]
    fn unconfirmed_mode_sends_nothing() {
        let r = rig();
        assert_eq!(r.connect(None), DeviceState::Disconnected);
        assert_eq!(r.demo.lock().shows, 0);
        assert!(!r.demo.lock().open);
    }

    #[test]
    fn connect_shows_reset_then_apply_and_disconnect_resets() {
        let mut r = rig();
        let state = r.connect(Some(InputMode::Hz60));
        let DeviceState::Connected { showing, .. } = state else {
            panic!("not connected: {state:?}")
        };
        assert_eq!(showing.receipt.uniform_code, Some(0));
        assert_eq!(
            r.demo.lock().last_frame.as_ref().unwrap().uniform_code(),
            Some(0)
        );
        let event = r.apply(wave_spec());
        assert!(matches!(event, Event::Applied { .. }), "{event:?}");
        assert_eq!(r.demo.lock().shows, 2);
        assert_ne!(
            r.demo.lock().last_frame.as_ref().unwrap().uniform_code(),
            Some(0)
        );
        // Render error: nothing sent, still connected.
        let bad = FrameSource::Generate {
            spec: PatternSpec::Uniform { code: 2000 },
            profile: DeviceProfile::santec_slm200_candidate().generation,
        };
        let event = r.apply(bad);
        assert!(matches!(
            event,
            Event::ApplyFailed {
                output_known: true,
                ..
            }
        ));
        assert_eq!(r.demo.lock().shows, 2);
        r.worker.send(Command::Disconnect { request: 0 }).unwrap();
        assert_eq!(r.state(), DeviceState::Disconnected);
        let demo = r.demo.lock();
        assert_eq!(demo.shows, 3);
        assert_eq!(demo.last_frame.as_ref().unwrap().uniform_code(), Some(0));
        assert!(!demo.open);
    }

    #[test]
    fn renumbered_or_duplicated_display_stops_output() {
        let mut r = rig();
        assert!(r.connect(Some(InputMode::Hz60)).is_connected());
        let mut displays = demo_displays();
        displays[1].gdi_name = r"\\.\DISPLAY3".into();
        r.demo.lock().displays = displays;
        let event = r.apply(wave_spec());
        assert!(
            matches!(
                event,
                Event::ApplyFailed {
                    output_known: false,
                    ..
                }
            ),
            "{event:?}"
        );
        assert!(!r.demo.lock().open);
        assert_eq!(r.demo.lock().shows, 1);
        // Unknown until disconnected; Apply refuses.
        let event = r.apply(wave_spec());
        assert!(matches!(
            event,
            Event::ApplyFailed {
                output_known: false,
                ..
            }
        ));
    }

    #[test]
    fn display_change_while_idle_marks_unknown() {
        let r = rig();
        assert!(r.connect(Some(InputMode::Hz60)).is_connected());
        let mut displays = demo_displays();
        displays[1].clone_count = 2;
        r.demo
            .simulate_display_change(displays, "Windows display configuration changed.");
        assert!(matches!(r.state(), DeviceState::Unknown { .. }));
        assert!(!r.demo.lock().open);
    }

    #[test]
    fn draw_failure_is_unknown_not_applied() {
        let mut r = rig();
        assert!(r.connect(Some(InputMode::Hz60)).is_connected());
        r.demo.lock().fail_next_show = Some("device lost".into());
        let (event, state) = r.apply_with_state(wave_spec());
        assert!(
            matches!(
                event,
                Event::ApplyFailed {
                    output_known: false,
                    ..
                }
            ),
            "{event:?}"
        );
        assert!(
            matches!(state, Some(DeviceState::Unknown { .. })),
            "{state:?}"
        );
        assert!(!r.demo.lock().open);
    }

    #[test]
    fn remote_session_and_primary_are_refused() {
        let r = rig();
        r.demo.lock().remote_session = true;
        assert_eq!(r.connect(Some(InputMode::Hz60)), DeviceState::Disconnected);
        r.demo.lock().remote_session = false;
        r.worker
            .send(Command::Connect {
                request: 0,
                backend: BackendKind::Demo,
                selection: Some(demo_displays()[0].selection()),
                mode: Some(InputMode::Hz60),
                profile: DeviceProfile::santec_slm200_candidate(),
            })
            .unwrap();
        assert_eq!(r.state(), DeviceState::Disconnected);
        assert_eq!(r.demo.lock().shows, 0);
    }

    #[test]
    fn shutdown_reports_reset_failure() {
        let mut r = rig();
        assert!(r.connect(Some(InputMode::Hz60)).is_connected());
        r.demo.lock().fail_next_show = Some("reset rejected".into());
        let error = r.worker.shutdown(Duration::from_secs(10)).unwrap_err();
        assert!(error.contains("reset rejected"), "{error}");
    }

    #[test]
    fn shutdown_resets() {
        let mut r = rig();
        assert!(r.connect(Some(InputMode::Hz60)).is_connected());
        let _ = r.apply(wave_spec());
        let summary = r.worker.shutdown(Duration::from_secs(10)).unwrap();
        assert!(summary.contains("Reset pattern code 0 sent"), "{summary}");
        assert_eq!(
            r.demo.lock().last_frame.as_ref().unwrap().uniform_code(),
            Some(0)
        );
    }

    #[test]
    fn exulus_usb_demo_round_trip_is_verified_and_only_while_disconnected() {
        use crate::exulus_usb::PhaseStrokeMode;
        let rig = rig();
        let write = |serial: &str, flip_h: bool, test_pattern_off: bool| ExulusUsbAction::Write {
            serial: serial.into(),
            phase_stroke: Some(PhaseStrokeMode::HalfWave),
            flip_h,
            flip_v: false,
            test_pattern_off,
            save_default: true,
        };
        // HDx: List → Read → Write → Read.
        let Ok(ExulusUsbResult::Devices(devices)) =
            rig.usb(ExulusUsbKind::Hd, ExulusUsbAction::List)
        else {
            panic!("list");
        };
        let serial = devices[0].serial.clone();
        rig.demo
            .with_exulus(ExulusUsbKind::Hd, |d| d.test_pattern = true);
        let Ok(ExulusUsbResult::State(before)) = rig.usb(
            ExulusUsbKind::Hd,
            ExulusUsbAction::Read {
                serial: serial.clone(),
            },
        ) else {
            panic!("read");
        };
        assert!(before.test_pattern_on());
        assert_eq!(before.phase_stroke, Some(PhaseStrokeMode::FullWave));
        let Ok(ExulusUsbResult::State(after)) =
            rig.usb(ExulusUsbKind::Hd, write(&serial, true, true))
        else {
            panic!("write");
        };
        assert_eq!(after.phase_stroke, Some(PhaseStrokeMode::HalfWave));
        assert!(after.flip_h && !after.test_pattern_on());
        assert_eq!(
            rig.demo
                .with_exulus(ExulusUsbKind::Hd, |d| d.saved_defaults),
            1
        );
        // A write the device does not take is unverified and saves nothing.
        rig.demo
            .with_exulus(ExulusUsbKind::Hd, |d| d.ignore_next_write = true);
        let e = rig
            .usb(ExulusUsbKind::Hd, write(&serial, false, true))
            .unwrap_err();
        assert!(e.contains("unverified"), "{e}");
        assert_eq!(
            rig.demo
                .with_exulus(ExulusUsbKind::Hd, |d| d.saved_defaults),
            1
        );
        // Unknown serial.
        assert!(
            rig.usb(
                ExulusUsbKind::Hd,
                ExulusUsbAction::Read {
                    serial: "NOPE".into()
                }
            )
            .is_err()
        );
        // SE1: flips only; HD-only fields are refused before any call.
        let se = rig
            .demo
            .with_exulus(ExulusUsbKind::Se, |d| d.serial.clone());
        assert!(rig.usb(ExulusUsbKind::Se, write(&se, true, false)).is_err());
        let Ok(ExulusUsbResult::State(se_state)) = rig.usb(
            ExulusUsbKind::Se,
            ExulusUsbAction::Write {
                serial: se.clone(),
                phase_stroke: None,
                flip_h: false,
                flip_v: true,
                test_pattern_off: false,
                save_default: false,
            },
        ) else {
            panic!("se write");
        };
        assert_eq!(se_state.phase_stroke, None);
        assert_eq!(se_state.test_pattern, None);
        assert!(se_state.flip_v);
        // Refused while video output is connected.
        assert!(rig.connect(Some(InputMode::Hz60)).is_connected());
        let e = rig
            .usb(ExulusUsbKind::Hd, ExulusUsbAction::List)
            .unwrap_err();
        assert!(e.contains("Disconnect"), "{e}");
    }

    fn custom_profile(
        width: u32,
        height: u32,
        encoding: crate::encoding::PixelEncoding,
    ) -> DeviceProfile {
        let mut profile = DeviceProfile::for_model(SlmModel::Custom);
        profile.generation.raster = slm_core::Raster { width, height };
        profile.set_custom_encoding(encoding);
        profile.validate().unwrap();
        profile
    }

    fn connect_custom(r: &Rig, profile: &DeviceProfile, display: DisplayInfo) -> DeviceState {
        r.demo.lock().displays.push(display.clone());
        r.worker
            .send(Command::Connect {
                request: 0,
                backend: BackendKind::Demo,
                selection: Some(display.selection()),
                mode: Some(InputMode::Custom),
                profile: profile.clone(),
            })
            .unwrap();
        r.state()
    }

    #[test]
    fn custom_slms_round_trip_and_refuse_mismatched_displays_and_patterns() {
        use crate::demo::extra_demo_display;
        use crate::encoding::PixelEncoding;
        use slm_core::experiment::ExperimentItem;
        let cases = [
            (custom_profile(1280, 1024, PixelEncoding::Gray8), 255u16),
            (
                custom_profile(1920, 1200, PixelEncoding::SantecTable6),
                1023,
            ),
        ];
        for (n, (profile, max_code)) in cases.iter().enumerate() {
            let raster = profile.generation.raster;
            let mut r = rig();
            let display = extra_demo_display(10 + n as u32, raster.width, raster.height, 60.);
            assert!(connect_custom(&r, profile, display).is_connected());
            let wave = FrameSource::Generate {
                spec: PatternSpec::Uniform { code: *max_code },
                profile: profile.generation,
            };
            assert!(matches!(r.apply(wave), Event::Applied { .. }));
            let frame = r.demo.lock().last_frame.clone().unwrap();
            assert_eq!((frame.width, frame.height), (raster.width, raster.height));
            assert_eq!(frame.uniform_code(), Some(*max_code));
            // Patterns of another Custom setup or another model are refused
            // and the frame stays.
            let other = custom_profile(1280, 1024, PixelEncoding::SantecTable6);
            for (made, model) in [
                (other.generation, "custom"),
                (
                    DeviceProfile::for_model(SlmModel::SantecSlm200).generation,
                    "santec_slm_200",
                ),
            ] {
                let event = r.apply(FrameSource::Experiment {
                    item: ExperimentItem {
                        id: "x".into(),
                        label: "x".into(),
                        profile: made,
                        source: ItemSource::Generated {
                            spec: PatternSpec::Uniform { code: 1 },
                        },
                        sweep: None,
                        model: Some(model.into()),
                    },
                    asset: None,
                });
                assert!(
                    matches!(
                        event,
                        Event::ApplyFailed {
                            output_known: true,
                            ..
                        }
                    ),
                    "{model} item: {event:?}"
                );
            }
            assert_eq!(r.demo.lock().last_frame.as_ref(), Some(&frame));
            r.worker.send(Command::Disconnect { request: 0 }).unwrap();
            assert_eq!(r.state(), DeviceState::Disconnected);
        }
        // Wrong resolution and wrong refresh rate are refused at Connect.
        let profile = custom_profile(1280, 1024, PixelEncoding::Gray8);
        for (n, display) in [
            extra_demo_display(20, 1280, 1000, 60.),
            extra_demo_display(21, 1280, 1024, 75.),
        ]
        .into_iter()
        .enumerate()
        {
            let r = rig();
            let state = connect_custom(&r, &profile, display);
            assert!(!state.is_connected(), "case {n}: {state:?}");
            assert!(!r.demo.lock().open);
        }
    }
    fn connect_ack(
        r: &Rig,
        request: u64,
        mode: Option<InputMode>,
    ) -> Result<ShowReceipt, ConnectFailure> {
        r.worker
            .send(Command::Connect {
                request,
                backend: BackendKind::Demo,
                selection: Some(slm_selection()),
                mode,
                profile: DeviceProfile::santec_slm200(),
            })
            .unwrap();
        r.until(|e| match e {
            Event::ConnectDone { request: q, result } if *q == request => Some(result.clone()),
            _ => None,
        })
    }

    fn disconnect_ack(r: &Rig, request: u64) -> DisconnectReport {
        r.worker.send(Command::Disconnect { request }).unwrap();
        r.until(|e| match e {
            Event::DisconnectDone { request: q, report } if *q == request => Some(report.clone()),
            _ => None,
        })
    }

    #[test]
    fn connect_and_disconnect_are_acknowledged_with_their_request() {
        let r = rig();
        // A refused connect from `Disconnected` changes no state, but is
        // still acknowledged, with the output known (nothing was sent).
        let refused = connect_ack(&r, 7, None).unwrap_err();
        assert!(refused.output_known, "{refused:?}");
        assert_eq!(r.demo.lock().shows, 0);
        let receipt = connect_ack(&r, 8, Some(InputMode::Hz60)).unwrap();
        assert_eq!(receipt.uniform_code, Some(0));
        // A second connect is ignored and acknowledged as a known failure.
        assert!(
            connect_ack(&r, 9, Some(InputMode::Hz60))
                .unwrap_err()
                .output_known
        );
        let report = disconnect_ack(&r, 10);
        assert!(report.reset_confirmed(), "{report:?}");
        assert_eq!(report.reset_code, Some(0));
        assert!(!r.demo.lock().open);
        // Disconnecting again is a no-op, still acknowledged.
        let report = disconnect_ack(&r, 11);
        assert_eq!(report.reset, ResetOutcome::NotOpen { was_unknown: false });
        assert!(!report.reset_confirmed());
    }

    #[test]
    fn failed_reset_before_close_is_reported_not_confirmed() {
        let r = rig();
        connect_ack(&r, 1, Some(InputMode::Hz60)).unwrap();
        r.demo.lock().fail_next_show = Some("device lost".into());
        let report = disconnect_ack(&r, 2);
        assert!(
            matches!(report.reset, ResetOutcome::Failed(_)),
            "{report:?}"
        );
        assert!(!report.reset_confirmed());
        assert!(!r.demo.lock().open);
        // After an unknown output, disconnect reports it was unknown.
        connect_ack(&r, 3, Some(InputMode::Hz60)).unwrap();
        r.demo.lock().pending_invalidation = Some("moved".into());
        assert!(matches!(r.state(), DeviceState::Unknown { .. }));
        assert!(connect_ack(&r, 4, Some(InputMode::Hz60)).is_err_and(|f| !f.output_known));
        let report = disconnect_ack(&r, 5);
        assert_eq!(report.reset, ResetOutcome::NotOpen { was_unknown: true });
    }
}
