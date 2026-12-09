//! Device workflow: wavelength, EXULUS USB and display requests, worker
//! events, and the connect / disconnect / reset / apply actions with their
//! block reasons.

use super::*;

impl App {
    /// Device, display, mode and profile edits are locked: output is open,
    /// a USB operation runs, or external control holds the device.
    pub(in crate::app) fn device_busy(&self) -> bool {
        self.shut_down
            || self.usb_busy()
            || !matches!(self.device_state, DeviceState::Disconnected)
            || self.lease_block().is_some()
    }

    /// A USB SDK helper (Santec wavelength or EXULUS) is running.
    pub fn usb_busy(&self) -> bool {
        self.wavelength_busy || self.exulus.busy
    }

    /// Start an EXULUS USB list, read or write for the current model.
    pub fn request_exulus(&mut self, op: ExulusOp) {
        let Some(kind) = self.config.profile.model.usb_exulus_kind() else {
            return;
        };
        if self.device_busy() || self.usb_model_pending {
            return;
        }
        let serial = self.exulus.serial.trim().to_string();
        let action = match op {
            ExulusOp::List => ExulusUsbAction::List,
            ExulusOp::Read => ExulusUsbAction::Read { serial },
            ExulusOp::Write => ExulusUsbAction::Write {
                serial,
                phase_stroke: kind.has_phase_stroke().then_some(self.exulus.phase_stroke),
                flip_h: self.exulus.flip_h,
                flip_v: self.exulus.flip_v,
                // The SLM ignores HDMI while its test pattern is on.
                test_pattern_off: kind.has_phase_stroke(),
                save_default: kind.has_phase_stroke() && self.exulus.save_default,
            },
        };
        let request = ExulusUsbRequest { kind, action };
        if let Err(e) = slm_device::exulus_usb::validate_request(&request) {
            self.exulus.status = Some((e, ERROR));
            return;
        }
        let write = request.action.is_write();
        let command = Command::ExulusUsb {
            backend: self.config.output.backend,
            request,
        };
        match self.worker.send(command) {
            Ok(()) => {
                self.exulus.busy = true;
                // Until the readback confirms it, the recorded state is stale.
                if write && self.records_usb_readback() {
                    self.config_dirty |= self.config.profile.exulus_usb.take().is_some();
                }
                self.exulus.status = Some((
                    match op {
                        ExulusOp::List => "Scanning USB…",
                        ExulusOp::Read => "Reading EXULUS…",
                        ExulusOp::Write => "Writing EXULUS, then reading back…",
                    }
                    .into(),
                    AMBER,
                ));
            }
            Err(error) => self.exulus.status = Some((error, ERROR)),
        }
    }

    /// Readbacks go into the profile for real hardware, and in `--demo`;
    /// a simulated readback never enters a real config.
    pub(in crate::app) fn records_usb_readback(&self) -> bool {
        self.config.output.backend != BackendKind::Demo || self.demo
    }

    pub(in crate::app) fn exulus_result(
        &mut self,
        request: ExulusUsbRequest,
        result: Result<ExulusUsbResult, String>,
    ) {
        self.exulus.busy = false;
        let simulated = self.config.output.backend == BackendKind::Demo;
        match result {
            Ok(ExulusUsbResult::Devices(devices)) => {
                if !devices.iter().any(|d| d.serial == self.exulus.serial) {
                    self.exulus.serial = devices
                        .first()
                        .map(|d| d.serial.clone())
                        .unwrap_or_default();
                }
                let text = match devices.len() {
                    0 => "No EXULUS found on USB".to_string(),
                    1 => "1 EXULUS found on USB".to_string(),
                    n => format!("{n} EXULUS found on USB; choose one"),
                };
                let color = if devices.is_empty() { AMBER } else { TEAL };
                self.push_log(Level::Info, text.clone());
                self.exulus.devices = devices;
                self.exulus.status = Some((text, color));
            }
            Ok(ExulusUsbResult::State(state)) => {
                if self.records_usb_readback() {
                    self.config_dirty |= self.config.profile.exulus_usb.as_ref() != Some(&state);
                    self.config.profile.exulus_usb = Some(state.clone());
                }
                self.exulus.adopt(&state);
                let source = if simulated {
                    "Simulated readback"
                } else {
                    "USB readback"
                };
                let saved = matches!(
                    request.action,
                    ExulusUsbAction::Write {
                        save_default: true,
                        ..
                    }
                );
                self.journal_event(
                    "exulus_usb_readback",
                    serde_json::json!({
                        "kind": request.kind,
                        "write": request.action.is_write(),
                        "saved_default": saved,
                        "simulated": simulated,
                        "state": state,
                    }),
                );
                let deviations = state.deviations();
                let mut text = format!("{source}: {}", state.summary());
                if saved {
                    text.push_str(" · saved as device default");
                }
                let (color, level) = if state.test_pattern_on() {
                    text.push_str(". The SLM ignores HDMI while its test pattern is on.");
                    (ERROR, Level::Error)
                } else if !deviations.is_empty() {
                    text.push_str(&format!(
                        ". Differs from Full Wave, no flip: {}.",
                        deviations.join(", ")
                    ));
                    (AMBER, Level::Warn)
                } else {
                    (TEAL, Level::Info)
                };
                self.push_log(level, text.clone());
                self.exulus.status = Some((text, color));
            }
            Err(error) => {
                self.push_log(Level::Error, format!("EXULUS USB: {error}"));
                self.exulus.status = Some((error, ERROR));
            }
        }
    }

    pub(in crate::app) fn initial_wavelength_nm(recorded: Option<f64>) -> String {
        let range = slm_device::wavelength::SANTEC_WAVELENGTH_NM;
        recorded
            .filter(|nm| nm.fract() == 0. && range.contains(&(*nm as u32)))
            .map_or_else(String::new, |nm| nm.to_string())
    }

    pub(in crate::app) fn request_wavelength(&mut self, write: bool) {
        if self.device_busy()
            || self.usb_model_pending
            || !self.config.profile.model.usb_wavelength()
        {
            return;
        }
        let Some(usb_device) = self.wavelength_device_number() else {
            return;
        };
        let requested_nm = if write {
            let Some(nm) = self.wavelength_target() else {
                return;
            };
            Some(nm)
        } else {
            None
        };
        let command = Command::Wavelength {
            backend: self.config.output.backend,
            usb_device,
            requested_nm,
        };
        match self.worker.send(command) {
            Ok(()) => {
                self.wavelength_busy = true;
                if write && self.config.output.backend == BackendKind::WindowsDisplay {
                    self.config_dirty |= self.config.profile.device_wavelength_nm.take().is_some();
                    self.config_dirty |= self.config.profile.device_phase_raw.take().is_some();
                }
                self.wavelength_status = Some((
                    if write {
                        "Writing wavelength…"
                    } else {
                        "Reading wavelength…"
                    }
                    .into(),
                    AMBER,
                ));
            }
            Err(error) => self.wavelength_status = Some((error, ERROR)),
        }
    }

    pub(in crate::app) fn wavelength_target(&self) -> Option<u32> {
        self.wavelength_nm
            .trim()
            .parse()
            .ok()
            .filter(|nm| slm_device::wavelength::SANTEC_WAVELENGTH_NM.contains(nm))
    }

    pub(in crate::app) fn wavelength_device_number(&self) -> Option<u32> {
        self.wavelength_usb_device
            .trim()
            .parse()
            .ok()
            .filter(|n| (1..=255).contains(n))
    }

    pub fn refresh_displays(&mut self) {
        let _ = self.worker.send(Command::ListDisplays {
            backend: self.config.output.backend,
        });
    }

    /// After the model changed: the input-mode confirmation belonged to the
    /// previous model and is dropped, so output stays blocked until the
    /// operator checks the new SLM.
    pub(in crate::app) fn model_changed(&mut self) {
        let model = self.config.profile.model;
        if self.config.output.confirmed_mode.take().is_some() {
            self.config_dirty = true;
        }
        self.mode_ack = false;
        self.mode_choice = model.default_video_mode().mode;
        self.push_log(
            Level::Info,
            format!(
                "SLM model set to {}; confirm its input mode again. Patterns made for another model are refused at Apply.",
                self.config.profile.display_label()
            ),
        );
    }

    /// A Custom SLM's raster, refresh rate or encoding changed: the old
    /// confirmation no longer describes the SLM.
    pub(in crate::app) fn custom_slm_changed(&mut self) {
        if self.config.output.confirmed_mode.take().is_some() {
            self.config_dirty = true;
        }
        self.mode_ack = false;
        self.mode_choice = self.config.profile.default_video_mode().mode;
        self.push_log(
            Level::Warn,
            format!(
                "{}: resolution, refresh rate or encoding changed; confirm the input mode again. Patterns made for the old settings are refused at Apply.",
                self.config.profile.display_label()
            ),
        );
    }

    // ----- worker events ------------------------------------------------

    pub fn process_events(&mut self) {
        for event in self.worker.try_events() {
            match event {
                Event::Displays {
                    backend,
                    result,
                    remote_session,
                } => {
                    if backend != self.config.output.backend {
                        continue;
                    }
                    self.remote_session = remote_session;
                    match result {
                        Ok(displays) => {
                            self.displays = displays;
                            self.displays_error = None;
                        }
                        Err(e) => {
                            self.displays.clear();
                            self.displays_error = Some(e);
                        }
                    }
                }
                Event::Shown(shown) => {
                    self.shown_output = Some(shown);
                }
                Event::OutputChecked { at_unix_ms } => {
                    self.last_output_check_ms = Some(at_unix_ms);
                }
                Event::State(state) => {
                    self.journal_event("device_state", serde_json::json!({"state":format!("{state:?}"), "profile":self.config.profile}));
                    if !state.is_connected() {
                        self.queued_row = None;
                        self.last_output_check_ms = None;
                        self.shown_output = None;
                    }
                    if let DeviceState::Unknown { reason } = &state {
                        if let Some((_, record)) = self.pending.take() {
                            self.status = ApplyStatus::Failed {
                                record,
                                error: reason.clone(),
                                output_known: false,
                            };
                        }
                        self.push_log(Level::Error, format!("Output unknown: {reason}"));
                        self.output_unverified = Some(reason.clone());
                    }
                    match &state {
                        // Disconnect ends here (also when it was a no-op
                        // after a refused connect).
                        DeviceState::Disconnected => self.disconnecting = false,
                        // Connect and apply emit `Connected` only after the
                        // backend confirmed the frame: the one positive event
                        // that clears an unknown output.
                        DeviceState::Connected { .. } => self.output_unverified = None,
                        _ => {}
                    }
                    self.device_state = state;
                }
                Event::Applied {
                    request,
                    label,
                    receipt,
                    ..
                } => {
                    self.finish_apply_job(request, Ok(&receipt));
                    let record = match self.pending.take() {
                        Some((r, record)) if r == request => record,
                        other => {
                            self.pending = other;
                            continue;
                        }
                    };
                    self.push_log(
                        Level::Info,
                        format!("Applied {label}: {}", receipt.verification.label()),
                    );
                    self.journal_event("applied", serde_json::json!({"request":request, "item_id":record.item_id, "label":record.label, "summary":record.summary, "spec":record.spec, "receipt":receipt, "profile":self.config.profile}));
                    self.status = ApplyStatus::Applied(record, receipt);
                }
                Event::ApplyFailed {
                    request,
                    label,
                    error,
                    output_known,
                    ..
                } => {
                    let record = match self.pending.take() {
                        Some((r, record)) if r == request => record,
                        other => {
                            self.pending = other;
                            AppliedRecord {
                                label: label.clone(),
                                item_id: None,
                                summary: String::new(),
                                spec: None,
                            }
                        }
                    };
                    self.push_log(
                        Level::Error,
                        format!(
                            "{label} not applied: {error}{}",
                            if output_known {
                                ""
                            } else {
                                " Output state unknown."
                            }
                        ),
                    );
                    self.journal_event("apply_failed", serde_json::json!({"request":request, "item_id":record.item_id, "error":error, "output_known":output_known}));
                    if !output_known && self.output_unverified.is_none() {
                        self.output_unverified = Some(error.clone());
                    }
                    self.finish_apply_job(request, Err((error.as_str(), output_known)));
                    self.status = ApplyStatus::Failed {
                        record,
                        error,
                        output_known,
                    };
                }
                Event::Wavelength(result) => {
                    self.wavelength_busy = false;
                    let (text, color, level) = match result {
                        Ok(reading) => {
                            let nm = reading.nm;
                            let simulated = self.config.output.backend == BackendKind::Demo;
                            if !simulated || self.demo {
                                self.wavelength_nm = nm.to_string();
                                let value = Some(f64::from(nm));
                                self.config_dirty |=
                                    self.config.profile.device_wavelength_nm != value;
                                self.config.profile.device_wavelength_nm = value;
                            }
                            let source = if simulated {
                                "Simulated readback"
                            } else {
                                "USB readback"
                            };
                            if !simulated || self.demo {
                                self.config_dirty |=
                                    self.config.profile.device_phase_raw != reading.phase_bits;
                                self.config.profile.device_phase_raw = reading.phase_bits;
                            }
                            self.journal_event(
                                "wavelength_readback",
                                serde_json::json!({"nm": nm, "phase_raw":reading.phase_bits}),
                            );
                            if let Some(bits) = reading.phase_bits {
                                self.push_log(
                                    Level::Info,
                                    format!("Maximum phase readback (SDK raw): 0x{bits:08X}"),
                                );
                            }
                            (format!("{source}: {nm} nm"), TEAL, Level::Info)
                        }
                        Err(error) => (error, ERROR, Level::Error),
                    };
                    self.push_log(level, text.clone());
                    self.wavelength_status = Some((text, color));
                }
                Event::ExulusUsb { request, result } => self.exulus_result(request, result),
                Event::ConnectDone { request, result } => {
                    self.finish_connect_job(request, &result);
                }
                Event::DisconnectDone { request, report } => {
                    use slm_device::worker::ResetOutcome;
                    // A reset that was not confirmed before closing leaves
                    // the output unverified, exactly like a failed draw.
                    let unverified = match (&report.reset, &report.close_error) {
                        (ResetOutcome::Failed(e), _) => {
                            Some(format!("Reset before closing failed: {e}"))
                        }
                        (_, Some(e)) => Some(format!("Closing the output failed: {e}")),
                        _ => None,
                    };
                    if let Some(reason) = unverified
                        && self.output_unverified.is_none()
                    {
                        self.push_log(Level::Error, format!("Output unknown: {reason}"));
                        self.output_unverified = Some(reason);
                    }
                    self.disconnecting = false;
                    self.finish_close_job(request, &report);
                }
                Event::Log(text) => {
                    let level = if text.contains("refused") || text.contains("failed") {
                        Level::Warn
                    } else {
                        Level::Info
                    };
                    self.push_log(level, text);
                }
            }
        }
    }

    // ----- actions --------------------------------------------------------

    /// Manual mutations are refused while external control holds the lease
    /// (or its operation/cleanup is still pending). Stop and Take control
    /// in the External control row stay available.
    pub(in crate::app) fn manual_refused(&mut self) -> bool {
        match self.lease_block() {
            Some(reason) => {
                self.push_log(Level::Warn, format!("Not done: {reason}."));
                true
            }
            None => false,
        }
    }

    pub fn connect(&mut self) {
        if !self.manual_refused() {
            self.send_connect();
        }
    }

    /// Connect to the GUI's selected display with the confirmed input mode
    /// (the worker re-checks both before anything is drawn). Returns the
    /// worker request acknowledged by `ConnectDone`.
    pub(in crate::app) fn send_connect(&mut self) -> Option<u64> {
        let Some(display) = self.config.output.display.clone() else {
            self.push_log(Level::Warn, "Select an output display first.");
            return None;
        };
        self.push_log(Level::Info, format!("Connecting to {}…", display.label()));
        if let Some(usb) = &self.config.profile.exulus_usb
            && !usb.deviations().is_empty()
        {
            self.push_log(
                Level::Warn,
                format!(
                    "Last EXULUS USB readback: {}. Check it before measuring.",
                    usb.deviations().join(", ")
                ),
            );
        }
        let request = self.worker.request_id();
        self.worker
            .send(Command::Connect {
                request,
                backend: self.config.output.backend,
                selection: Some(display),
                mode: self.config.confirmed_mode(),
                profile: self.config.profile.clone(),
            })
            .ok()?;
        self.device_state = DeviceState::Connecting;
        Some(request)
    }

    pub fn disconnect(&mut self) {
        if !self.manual_refused() {
            self.send_disconnect();
        }
    }

    /// The worker's reset-then-close path; acknowledged by `DisconnectDone`.
    pub(in crate::app) fn send_disconnect(&mut self) -> Option<u64> {
        self.queued_row = None;
        let request = self.worker.request_id();
        // A disconnect from `Disconnected` emits no state event, so only an
        // open (or opening/unknown) output is tracked as disconnecting.
        let sent = self.worker.send(Command::Disconnect { request }).is_ok();
        if sent {
            self.disconnecting |= !matches!(self.device_state, DeviceState::Disconnected);
        }
        self.push_log(
            Level::Info,
            "Disconnect requested: reset pattern first, then close.",
        );
        sent.then_some(request)
    }

    /// GUI Reset Pattern: refused while the Apply gate is closed (device
    /// state, a pending apply or external control).
    pub fn reset_pattern(&mut self) {
        if self.manual_refused() || self.apply_block().is_some() {
            return;
        }
        self.send_reset();
    }

    /// Show the uniform reset code; acknowledged by `Applied`/`ApplyFailed`.
    pub(in crate::app) fn send_reset(&mut self) -> Option<u64> {
        if self.pending.is_some() {
            return None;
        }
        self.queued_row = None;
        let request = self.worker.request_id();
        let record = AppliedRecord {
            label: format!("Reset pattern (code {})", self.config.profile.reset_code),
            item_id: None,
            summary: format!("Uniform raw code {}", self.config.profile.reset_code),
            spec: Some(PatternSpec::Uniform {
                code: self.config.profile.reset_code,
            }),
        };
        self.journal_event("apply_requested", serde_json::json!({"request":request, "item_id":record.item_id, "label":record.label, "summary":record.summary, "spec":record.spec, "profile":self.config.profile}));
        self.status = ApplyStatus::Applying(record.clone());
        self.pending = Some((request, record));
        if self.worker.send(Command::Reset { request }).is_err() {
            self.pending = None;
            return None;
        }
        Some(request)
    }

    pub fn apply_spec(&mut self, label: String, spec: PatternSpec) {
        if !self.manual_refused() {
            self.send_spec(label, spec);
        }
    }

    pub(in crate::app) fn send_spec(&mut self, label: String, spec: PatternSpec) -> Option<u64> {
        let profile = self.config.profile.generation;
        let record = AppliedRecord {
            label: label.clone(),
            item_id: None,
            summary: spec.summary(&profile.optics),
            spec: Some(spec.clone()),
        };
        self.send_apply(
            record,
            ApplyItem {
                item_id: None,
                label,
                source: FrameSource::Generate { spec, profile },
            },
        )
    }

    /// Returns the worker request acknowledged by `Applied`/`ApplyFailed`.
    pub(in crate::app) fn send_apply(
        &mut self,
        record: AppliedRecord,
        item: ApplyItem,
    ) -> Option<u64> {
        if self.pending.is_some() {
            self.push_log(
                Level::Warn,
                "A pattern is still being applied; wait for the result.",
            );
            return None;
        }
        self.queued_row = None;
        let request = self.worker.request_id();
        self.status = ApplyStatus::Applying(record.clone());
        self.pending = Some((request, record));
        if self.worker.send(Command::Apply { request, item }).is_err() {
            self.pending = None;
            return None;
        }
        Some(request)
    }

    pub fn apply_experiment_item(&mut self, index: usize) {
        if self.apply_block().is_some() {
            return;
        }
        self.send_experiment_item(index);
    }

    /// Apply a list row; the caller has checked the gate.
    pub(in crate::app) fn send_experiment_item(&mut self, index: usize) -> Option<u64> {
        let item = self.experiment.experiment.items.get(index).cloned()?;
        self.set_selection(Some(index));
        self.reveal_row = Some(index);
        self.sweep_preview_row = true;
        let label = format!("#{} {}", index + 1, item.label);
        let record = AppliedRecord {
            label: item.label.clone(),
            item_id: Some(item.id.clone()),
            summary: item.summary(),
            spec: match &item.source {
                slm_core::experiment::ItemSource::Generated { spec } => Some(spec.clone()),
                _ => None,
            },
        };
        let asset = self.experiment.asset_path(&item);
        self.send_apply(
            record,
            ApplyItem {
                item_id: Some(item.id.clone()),
                label,
                source: FrameSource::Experiment { item, asset },
            },
        )
    }

    pub(in crate::app) fn connect_block(&self) -> Option<String> {
        if self.usb_busy() {
            return Some("Wait for the USB operation to finish".into());
        }
        if self.pending.is_some() {
            return Some("Waiting for the device".into());
        }
        let raster = self.config.profile.generation.raster;
        check_output(
            self.config.output.display.as_ref(),
            &self.displays,
            &OutputRequirements {
                width: raster.width,
                height: raster.height,
                video: self.config.confirmed_video(),
            },
            self.remote_session,
        )
        .err()
        .map(|reasons| slm_device::display::describe(&reasons))
    }

    /// Why the manual Apply controls are disabled.
    pub(in crate::app) fn apply_block(&self) -> Option<&'static str> {
        self.lease_block().or_else(|| self.device_apply_block())
    }

    /// Why no pattern can be sent at all (manual or external).
    pub(in crate::app) fn device_apply_block(&self) -> Option<&'static str> {
        if self.shut_down {
            Some("Output session is shutting down")
        } else if self.pending.is_some() {
            Some("Applying… wait for the result")
        } else if matches!(self.device_state, DeviceState::Unknown { .. }) {
            Some("Output unknown: disconnect, reselect and reconnect")
        } else if !self.connected() {
            Some("Connect the device to apply")
        } else {
            None
        }
    }
}
