//! Left rail device UI: the Config card, the SLM device card and the device
//! settings window with its model, wavelength, EXULUS USB and Custom SLM rows.

use super::*;

impl App {
    pub(in crate::app) fn config_card(&mut self, ui: &mut egui::Ui, origin: Pos2, w: f32) -> f32 {
        let inner = w - 22.;
        let half = ((inner - 8.) / 2.).round();
        let busy = self.device_busy();
        // A native file dialog blocks this thread (and API answers) while open.
        let can_open_file_dialog = !self.demo && self.lease_block().is_none();
        let (browse, load, save);
        {
            let mut f = Form::new(ui, origin);
            f.group(
                rect(0., 0., w, 96.),
                if self.config_dirty {
                    "Config · unsaved"
                } else {
                    "Config"
                },
            );
            f.path(
                "config-path",
                rect(11., 27., inner - 78., H),
                &mut self.config_path_text,
            );
            browse = f.button(rect(w - 81., 27., 70., H), "Browse", can_open_file_dialog);
            load = f.button_with(
                rect(11., 59., half, H),
                "Load",
                !busy && !self.demo,
                Tone::Neutral,
                Some(if self.demo {
                    "Demo uses a temporary config"
                } else {
                    "Disconnect before loading another config"
                }),
            );
            save = f.button_with(
                rect(19. + half, 59., inner - 8. - half, H),
                "Save",
                can_open_file_dialog && !self.usb_busy(),
                Tone::Neutral,
                Some(if self.demo {
                    "Demo config is temporary"
                } else if self.usb_busy() {
                    "Wait for the USB operation to finish"
                } else {
                    "Save profile and output settings"
                }),
            );
        }
        if browse
            && let Some(p) = rfd::FileDialog::new()
                .add_filter("KohdaLab SLM config", &["json"])
                .pick_file()
        {
            self.config_path_text = p.display().to_string();
        }
        if load {
            let path = expand_home(self.config_path_text.trim());
            if self.config_dirty {
                self.pending_config_load = Some(path);
            } else {
                self.load_config(&path);
            }
        }
        if save {
            let path = expand_home(self.config_path_text.trim());
            self.save_config_to(&path);
        }
        96.
    }

    pub(in crate::app) fn state_caption(&self) -> (String, Color32) {
        let simulated = self.config.output.backend == BackendKind::Demo;
        match &self.device_state {
            DeviceState::Disconnected => ("----".into(), MUTED),
            DeviceState::Connecting => ("Connecting…".into(), AMBER),
            DeviceState::Connected { display, mode, .. } => (
                format!(
                    "{} · {}{}",
                    display.gdi_name.trim_start_matches(r"\\.\"),
                    mode.short(),
                    if simulated { " · SIM" } else { "" }
                ),
                TEAL,
            ),
            DeviceState::Unknown { .. } => ("Output unknown".into(), ERROR),
        }
    }

    /// SLM device card on TRKR's device-card grid: Device disclosure with
    /// status, a three-column grid, and a separate settings window.
    pub(in crate::app) fn slm_card(&mut self, ui: &mut egui::Ui, origin: Pos2, w: f32) -> f32 {
        let busy = self.device_busy();
        let connected = self.connected();
        let (caption, caption_color) = self.state_caption();
        let leased = self.lease_block();
        let block = leased.map(String::from).or_else(|| self.connect_block());
        // Height is known only after laying out; paint the card first with the
        // previous frame's height so content draws on top of it.
        let id = egui::Id::new("slm-card-height");
        let height = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(160.);
        let lx = 11.;
        let col_width = (w - 34.) / 3.;
        let fx = lx + col_width + 6.;
        let action_x = fx + col_width + 6.;
        let field_w = w - lx - fx;
        let mut f = Form::new(ui, origin);
        f.group(
            rect(0., 0., w, height),
            &format!("SLM · {}", self.config.profile.display_label()),
        );
        f.toggle(
            rect(11., 27., 71., 24.),
            &mut self.device_expanded,
            "Device",
        );
        f.dot(
            Pos2::new(93., 39.),
            if connected {
                GREEN
            } else if matches!(self.device_state, DeviceState::Unknown { .. }) {
                ERROR
            } else {
                Color32::GRAY
            },
        );
        let caption = if matches!(self.device_state, DeviceState::Disconnected) {
            "Disconnected".into()
        } else {
            caption
        };
        f.value(rect(102., 27., w - 113., 24.), caption, caption_color);
        let mut y = 59.;

        if self.device_expanded {
            y = 66.;
            f.enabled = !busy;
            f.label(rect(lx, y, col_width, H), "Backend");
            let mut backend = self.config.output.backend;
            let options: Vec<(BackendKind, String, bool)> = BackendKind::available()
                .iter()
                .filter(|k| !self.demo || **k == BackendKind::Demo)
                .map(|k| (*k, k.label().to_string(), true))
                .collect();
            if f.combo("backend", rect(fx, y, field_w, H), &mut backend, &options) {
                self.config.output.backend = backend;
                self.wavelength_nm =
                    Self::initial_wavelength_nm(self.config.profile.device_wavelength_nm);
                self.wavelength_status = None;
                self.exulus = super::ExulusPanel::from_profile(&self.config.profile);
                self.config.output.display = None;
                self.config.output.confirmed_mode = None;
                self.mode_ack = false;
                self.displays.clear();
                self.refresh_displays();
                self.save_config();
            }
            y += ROW;
            f.label(rect(lx, y, col_width, H), "Mode");
            match self.config.input_mode_confirmation().cloned() {
                Some(c) => {
                    f.value(
                        rect(fx, y, col_width, H),
                        format!("{} · confirmed", c.mode.short()),
                        TEAL,
                    );
                    if f.button_with(
                        rect(action_x, y, col_width, H),
                        "Clear",
                        true,
                        Tone::Neutral,
                        Some(&c.note),
                    ) {
                        self.config.output.confirmed_mode = None;
                        self.push_log(
                            Level::Info,
                            "Input-mode confirmation cleared; output is blocked.",
                        );
                        self.save_config();
                    }
                    y += ROW;
                }
                None => {
                    let model = self.config.profile.model;
                    let profile = self.config.profile.clone();
                    if profile.video_mode(self.mode_choice).is_none() {
                        self.mode_choice = profile.default_video_mode().mode;
                    }
                    let options: Vec<(InputMode, String, bool)> = profile
                        .video_modes()
                        .iter()
                        .map(|v| {
                            let label = if v.mode == InputMode::Custom {
                                format!(
                                    "Custom ({} Hz · {})",
                                    format_display(v.refresh_hz),
                                    v.encoding.label()
                                )
                            } else {
                                v.label.to_string()
                            };
                            (v.mode, label, v.supported())
                        })
                        .collect();
                    f.combo(
                        "mode-choice",
                        rect(fx, y, field_w, H),
                        &mut self.mode_choice,
                        &options,
                    );
                    y += ROW;
                    f.label(rect(lx, y, col_width, H), "Note");
                    f.text("mode-note", rect(fx, y, field_w, H), &mut self.mode_note)
                        .on_hover_text(format!(
                            "What was checked on the SLM. {}",
                            model.spec().confirm_hint
                        ));
                    y += ROW;
                    f.check(
                        rect(lx, y, action_x - lx - 6., H),
                        &mut self.mode_ack,
                        "Checked on SLM",
                    );
                    let target = self
                        .config
                        .output
                        .display
                        .as_ref()
                        .filter(|d| !d.monitor_device_path.is_empty());
                    let ok = self.mode_ack
                        && profile
                            .video_mode(self.mode_choice)
                            .is_some_and(|v| v.supported())
                        && !self.mode_note.trim().is_empty()
                        && target.is_some();
                    if f.button_with(
                        rect(action_x, y, col_width, H),
                        "Confirm",
                        ok,
                        Tone::Neutral,
                        Some(if target.is_some() {
                            model.spec().confirm_hint
                        } else {
                            "Select the SLM display first"
                        }),
                    ) && let Some(target) = target
                    {
                        self.config.output.confirmed_mode = Some(ModeConfirmation::for_profile(
                            &profile,
                            self.mode_choice,
                            target.monitor_device_path.clone(),
                            self.mode_note.trim().to_string(),
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map_or(0, |d| d.as_secs()),
                        ));
                        self.mode_ack = false;
                        self.push_log(
                            Level::Info,
                            format!("Input mode confirmed: {}", self.mode_choice.short()),
                        );
                        self.save_config();
                    }
                    y += ROW;
                }
            }
            if self.config.output.backend == BackendKind::Demo {
                // Demo-only simulation of Windows display events, on the
                // card's full-width three-button grid.
                f.enabled = true;
                f.muted(rect(lx, y, w - 31., 18.), "Simulate (demo only)");
                y += 22.;
                let bw = ((w - 34.) / 3.).floor();
                let mut action = None;
                for (i, name) in [
                    "Renumber",
                    "Unplug",
                    "Duplicate",
                    "Fail Draw",
                    "Cover",
                    "Restore",
                ]
                .iter()
                .enumerate()
                {
                    let (col, row) = (i % 3, i / 3);
                    let r = rect(11. + col as f32 * (bw + 6.), y + row as f32 * ROW, bw, H);
                    if f.button(r, name, true) {
                        action = Some(*name);
                    }
                }
                y += 2. * ROW;
                if let Some(name) = action {
                    self.demo_action(name);
                }
            }
        }

        f.enabled = !busy;
        f.label(rect(lx, y, col_width, H), "Display");
        let current = self.config.output.display.clone();
        let index = current.as_ref().and_then(|s| {
            self.displays.iter().position(|d| {
                d.monitor_device_path == s.monitor_device_path && d.gdi_name == s.gdi_name
            })
        });
        let mut choice = index.unwrap_or(usize::MAX);
        // Short closed text (number · name); full details in the list / hover.
        let short = |gdi: &str, name: &str| {
            let display = gdi.trim_start_matches(r"\\.\");
            let number = display.strip_prefix("DISPLAY").unwrap_or(display);
            format!("{number} · {}", name.trim_end_matches(" (demo)"))
        };
        let closed = match (&current, index) {
            (None, _) => "Select display…".to_string(),
            (Some(s), Some(_)) => short(&s.gdi_name, &s.friendly_name),
            (Some(s), None) => format!("{} (not found)", short(&s.gdi_name, &s.friendly_name)),
        };
        let mut options: Vec<(usize, String, bool)> =
            vec![(usize::MAX, "Select display…".into(), false)];
        options.extend(
            self.displays
                .iter()
                .enumerate()
                .map(|(i, d)| (i, d.label(), true)),
        );
        let full = self
            .displays
            .get(choice)
            .map_or_else(|| "No display selected".into(), |d| d.label());
        let display_rect = rect(fx, y, col_width, H);
        f.ui.interact(
            f.at(display_rect),
            egui::Id::new("output-display-hover"),
            egui::Sense::hover(),
        )
        .on_hover_text(full);
        if f.combo_closed(
            "output-display",
            display_rect,
            &mut choice,
            &options,
            Some(closed),
        ) && let Some(d) = self.displays.get(choice)
        {
            let selection = d.selection();
            self.push_log(
                Level::Info,
                format!("Output display: {} (nothing sent).", selection.label()),
            );
            self.config.output.display = Some(selection);
            if self.config.input_mode_confirmation().is_none() {
                self.config.output.confirmed_mode = None;
                self.mode_ack = false;
            }
            self.save_config();
        }
        if f.button_with(
            rect(action_x, y, col_width, H),
            "Refresh",
            !busy,
            Tone::Neutral,
            Some("Re-list Windows displays"),
        ) {
            self.refresh_displays();
        }
        y += ROW;

        f.enabled = true;
        let connect_reason = block
            .clone()
            .unwrap_or_else(|| "Show the reset pattern on the selected display".into());
        let connect = f.button_with(
            rect(lx, y, col_width, H),
            "Connect",
            matches!(self.device_state, DeviceState::Disconnected) && block.is_none(),
            Tone::Neutral,
            Some(&connect_reason),
        );
        let disconnect = f.button_with(
            rect(fx, y, col_width, H),
            "Disconnect",
            matches!(
                self.device_state,
                DeviceState::Connected { .. } | DeviceState::Unknown { .. }
            ) && self.pending.is_none()
                && leased.is_none(),
            Tone::Neutral,
            Some(leased.unwrap_or("Send the reset pattern, then close the output")),
        );
        let settings = f.button_with(
            rect(action_x, y, col_width, H),
            "Settings",
            true,
            Tone::Neutral,
            Some("Show or hide the device settings window"),
        );
        y += ROW;

        f.label(rect(lx, y, col_width, H), "Reset");
        f.value(
            rect(fx, y, col_width, H),
            format!("code {}", self.config.profile.reset_code),
            TEXT,
        );
        let reset_block = self.apply_block();
        let reset_hint = reset_block.map(str::to_owned).unwrap_or_else(|| {
            format!(
                "Show uniform raw code {} now (not verified dark)",
                self.config.profile.reset_code
            )
        });
        let reset = f.button_with(
            rect(action_x, y, col_width, H),
            "Reset Pattern",
            reset_block.is_none(),
            Tone::Neutral,
            Some(&reset_hint),
        );
        y += ROW;

        let reason = match &self.device_state {
            DeviceState::Disconnected => block.map(|b| (b, AMBER)),
            DeviceState::Unknown { reason } => Some((reason.clone(), ERROR)),
            _ => None,
        };
        if let Some((text, color)) = reason {
            f.note(rect(11., y - 4., w - 22., 18.), &text, color);
            y += 16.;
        }
        if let Some(e) = &self.displays_error {
            f.note(rect(11., y - 4., w - 22., 18.), e, ERROR);
            y += 16.;
        }
        let height = y + 4.;
        ui.data_mut(|d| d.insert_temp(id, height));
        if connect {
            self.connect();
        }
        if disconnect {
            self.disconnect();
        }
        if settings {
            self.settings_open = !self.settings_open;
            if !self.settings_open {
                self.settings_draft = None;
            }
        }
        if reset {
            self.reset_pattern();
        }
        height
    }

    pub(in crate::app) fn demo_action(&mut self, name: &str) {
        let mut displays = demo_displays();
        // Act on the selected demo SLM (SLM-200 or EXULUS-SE1).
        let slm = self
            .config
            .output
            .display
            .as_ref()
            .and_then(|d| {
                displays
                    .iter()
                    .position(|i| i.monitor_device_path == d.monitor_device_path)
            })
            .filter(|&i| i > 0)
            .unwrap_or(1);
        match name {
            "Renumber" => {
                displays[slm].gdi_name = r"\\.\DISPLAY9".into();
                self.demo_control
                    .simulate_display_change(displays, "Windows renumbered the displays.");
            }
            "Unplug" => {
                displays.remove(slm);
                self.demo_control
                    .simulate_display_change(displays, "The SLM display disappeared.");
            }
            "Duplicate" => {
                displays[slm].clone_count = 2;
                self.demo_control
                    .simulate_display_change(displays, "Windows switched to duplicate mode.");
            }
            "Fail Draw" => {
                self.demo_control.lock().fail_next_show = Some("Simulated draw failure".into())
            }
            "Cover" => {
                self.demo_control.lock().fail_next_check = Some(
                    "Desktop readback differs (simulated: another window covers the SLM display)"
                        .into(),
                )
            }
            _ => {
                let mut demo = self.demo_control.lock();
                demo.displays = displays;
                demo.fail_next_check = None;
            }
        }
        self.refresh_displays();
    }

    pub(in crate::app) fn device_settings_window(&mut self, ctx: &egui::Context, origin: Pos2) {
        let mut open = true;
        let mut accept = false;
        let mut cancel = false;
        let width = 380.;
        let actual = self.config.profile.clone();
        let dirty = self.config_dirty;
        let mut draft = self.settings_draft.take().unwrap_or_else(|| actual.clone());
        // USB readbacks belong to the confirmed model's hardware; a draft of a
        // model with another USB control carries none.
        let same_control =
            |p: &slm_device::DeviceProfile| p.model.spec().control == actual.model.spec().control;
        if same_control(&draft) {
            draft.device_wavelength_nm = actual.device_wavelength_nm;
            draft.device_phase_raw = actual.device_phase_raw;
            draft.exulus_usb = actual.exulus_usb.clone();
        } else {
            draft.device_wavelength_nm = None;
            draft.device_phase_raw = None;
            draft.exulus_usb = None;
        }
        // USB results are applied to the confirmed profile, so USB control
        // waits until a model change is confirmed.
        self.usb_model_pending = draft.model != actual.model;
        self.config.profile = draft;
        egui::Window::new("Device Settings")
            .id(egui::Id::new("device-settings-window"))
            .default_pos(Pos2::new(origin.x, 60.))
            .default_width(width)
            .resizable(false)
            .collapsible(false)
            .open(&mut open)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height((ctx.content_rect().height() - 220.).max(150.))
                    .show(ui, |ui| {
                        let start = ui.available_rect_before_wrap().min;
                        let mut form = Form::new(ui, start);
                        let used = self.settings_rows(&mut form, width, 4.);
                        ui.set_min_size(Vec2::new(width, used));
                    });
                ui.label("USB Read/Write and Copy center act immediately.");
                ui.horizontal(|ui| {
                    accept = ui
                        .add_enabled(
                            !self.device_busy() && self.config.profile.validate().is_ok(),
                            egui::Button::new("Use Settings"),
                        )
                        .clicked();
                    cancel = ui.button("Cancel Settings").clicked();
                });
            });
        let draft = self.config.profile.clone();
        self.usb_model_pending = false;
        let write_back = same_control(&draft);
        let hardware_changed = write_back
            && (actual.device_wavelength_nm != draft.device_wavelength_nm
                || actual.device_phase_raw != draft.device_phase_raw
                || actual.exulus_usb != draft.exulus_usb);
        self.config.profile = actual;
        if write_back {
            self.config.profile.device_wavelength_nm = draft.device_wavelength_nm;
            self.config.profile.device_phase_raw = draft.device_phase_raw;
            self.config.profile.exulus_usb = draft.exulus_usb.clone();
        }
        self.config_dirty = dirty || hardware_changed;
        if accept {
            self.config_dirty |= self.config.profile != draft;
            let model_changed = draft.model != self.config.profile.model;
            let custom_changed = !model_changed
                && draft.custom_fingerprint() != self.config.profile.custom_fingerprint();
            self.config.profile = draft;
            if model_changed {
                self.model_changed();
            } else if custom_changed {
                self.custom_slm_changed();
            }
            self.sync_drafts_to_profile(model_changed);
            self.settings_open = false;
        } else if !open || cancel {
            self.settings_open = false;
        } else {
            self.settings_draft = Some(draft);
        }
    }

    pub(in crate::app) fn settings_rows(&mut self, f: &mut Form, w: f32, mut y: f32) -> f32 {
        let locked = self.device_busy();
        let before = self.config.clone();
        f.note(
            rect(11., y, w - 22., H),
            if locked {
                "Disconnect to edit · saved by Config Save"
            } else {
                "Use Settings, then Config Save to persist"
            },
            MUTED,
        );
        y += ROW;
        f.enabled = !locked;
        f.label(rect(20., y, 89., H), "Model");
        let mut model = self.config.profile.model;
        let models: Vec<(SlmModel, String, bool)> = SlmModel::ALL
            .iter()
            .map(|m| (*m, m.label().to_string(), true))
            .collect();
        if f.combo("slm-model", rect(114., y, w - 125., H), &mut model, &models)
            && model != self.config.profile.model
        {
            self.config.profile = self.config.profile.switched_to(model);
            self.wavelength_status = None;
            self.exulus = super::ExulusPanel::from_profile(&self.config.profile);
        }
        y += ROW;
        let raster = self.config.profile.generation.raster;
        f.note(
            rect(20., y, w - 31., H),
            &format!(
                "{}×{} px · codes 0–{} · {}",
                raster.width,
                raster.height,
                self.config.profile.generation.max_code,
                self.config.profile.effective_encoding().label()
            ),
            MUTED,
        );
        y += ROW;
        let usb_model = self.config.profile.model.usb_wavelength()
            || self.config.profile.model.usb_exulus_kind().is_some();
        if usb_model && self.usb_model_pending {
            f.note(
                rect(20., y, w - 31., H),
                "Click Use Settings before using USB control for the new model.",
                AMBER,
            );
            y += ROW;
        }
        let usb_locked = locked || self.usb_model_pending;
        if self.config.profile.model.usb_wavelength() {
            y = self.wavelength_rows(f, w, y, usb_locked);
        } else if let Some(kind) = self.config.profile.model.usb_exulus_kind() {
            y = self.exulus_rows(f, w, y, usb_locked, kind);
        } else if self.config.profile.model == SlmModel::Custom {
            y = self.custom_rows(f, w, y, locked);
        } else {
            f.note(
                rect(20., y, w - 31., H),
                "No USB control on this model; check its settings in the vendor software.",
                MUTED,
            );
            y += ROW;
        }
        f.enabled = !locked;
        let model = self.config.profile.model;
        let p = &mut self.config.profile;
        let (lx, fx, fw, ux) = (20., 114., 96., 216.);
        let row = |f: &mut Form,
                   label: &str,
                   unit: &str,
                   y: &mut f32,
                   edit: &mut dyn FnMut(&mut Form, Rect)| {
            f.label(rect(lx, *y, fx - lx - 6., H), label);
            edit(f, rect(fx, *y, fw, H));
            f.muted(rect(ux, *y, w - ux - 11., H), unit);
            *y += ROW;
        };
        row(f, "Pixel pitch", "µm/px", &mut y, &mut |f, r| {
            f.number("pitch", r, &mut p.generation.optics.pixel_pitch_um, true);
        });
        row(f, "Demag. 1/M", "×", &mut y, &mut |f, r| {
            let mut demag = 1. / p.generation.optics.magnification;
            if f.number("demag", r, &mut demag, true) && demag > 0. {
                p.generation.optics.magnification = 1. / demag;
            }
        });
        use slm_core::PhaseMapping;
        let code_count = f64::from(p.generation.max_code) + 1.;
        let calibration = &mut p.generation.calibration;
        f.label(rect(lx, y, fx - lx - 6., H), "Phase mapping");
        f.combo(
            "phase-mapping",
            rect(fx, y, w - fx - 11., H),
            &mut calibration.mapping,
            &[
                (
                    PhaseMapping::FullScale2Pi,
                    format!("Full scale 0–{} = 2π", p.generation.max_code),
                    true,
                ),
                (PhaseMapping::Notebook, "Notebook calibration".into(), true),
            ],
        );
        y += ROW;
        match calibration.mapping {
            PhaseMapping::Notebook => {
                row(f, "phase0", "code", &mut y, &mut |f, r| {
                    f.number("phase0", r, &mut calibration.phase0, true);
                });
                row(f, "Code period", "codes / 2π", &mut y, &mut |f, r| {
                    f.integer(
                        "code-period",
                        r,
                        &mut calibration.code_period,
                        1.,
                        code_count,
                    );
                });
            }
            PhaseMapping::FullScale2Pi => {
                f.note(
                    rect(lx, y, w - lx - 11., H),
                    model.spec().full_scale_note,
                    MUTED,
                );
                y += ROW;
            }
        }
        row(f, "Mount angle", "°", &mut y, &mut |f, r| {
            f.number("mount", r, &mut p.generation.mount_angle_deg, true);
        });
        let max = f64::from(p.generation.max_code);
        row(f, "Reset code", "code", &mut y, &mut |f, r| {
            f.integer("reset-code", r, &mut p.reset_code, 0., max);
        });
        row(f, "Band width", "px default", &mut y, &mut |f, r| {
            f.integer(
                "band-default",
                r,
                &mut p.generation.default_stripe_width_px,
                1.,
                10_000.,
            );
        });
        row(f, "Default center", "px", &mut y, &mut |f, r| {
            let half = (r.width() - 4.) / 2.;
            let mut cx = p.default_center_offset_px[0];
            let mut cy = p.default_center_offset_px[1];
            f.integer(
                "center-x",
                rect(r.min.x, r.min.y, half, H),
                &mut cx,
                -100_000.,
                100_000.,
            );
            f.integer(
                "center-y",
                rect(r.min.x + half + 4., r.min.y, half, H),
                &mut cy,
                -100_000.,
                100_000.,
            );
            p.default_center_offset_px = [cx, cy];
        });
        if f.button(
            rect(lx, y, w - lx - 11., H),
            "Copy default center to forms",
            !locked,
        ) {
            self.single.geometry.center_offset_px = p.default_center_offset_px;
            self.multi.geometry.center_offset_px = p.default_center_offset_px;
        }
        y += ROW;
        f.label(rect(lx, y, fx - lx - 6., H), "Note");
        f.text(
            "calibration-note",
            rect(fx, y, w - fx - 11., H),
            &mut p.calibration_note,
        )
        .on_hover_text(p.calibration_note.clone());
        y += ROW;
        f.enabled = true;
        if let Err(e) = self.config.profile.validate() {
            f.note(rect(11., y - 4., w - 22., 18.), &e, ERROR);
            y += 16.;
        }
        if self.config != before {
            self.config_dirty = true;
        }
        y
    }

    pub(in crate::app) fn wavelength_rows(
        &mut self,
        f: &mut Form,
        w: f32,
        mut y: f32,
        locked: bool,
    ) -> f32 {
        let simulated = self.config.output.backend == BackendKind::Demo;
        f.enabled = !locked;
        f.label(rect(20., y, 89., H), "Wavelength");
        if f.text("wavelength", rect(114., y, 86., H), &mut self.wavelength_nm)
            .changed()
        {
            self.wavelength_status = None;
        }
        f.muted(rect(206., y, 22., H), "nm");
        if !simulated {
            f.label(rect(232., y, 46., H), "USB #");
            if f.text(
                "wavelength-device",
                rect(279., y, w - 290., H),
                &mut self.wavelength_usb_device,
            )
            .changed()
            {
                self.wavelength_status = None;
            }
        }
        y += ROW;
        let half = (w - 28.) / 2.;
        let device_ok = self.wavelength_device_number().is_some();
        let valid = self.wavelength_target().is_some();
        let read = f.button(rect(11., y, half, H), "Read Wavelength", device_ok);
        let write = f.button_with(
            rect(17. + half, y, half, H),
            "Set Wavelength",
            device_ok && valid,
            Tone::Primary,
            Some(if valid {
                "Write wavelength, preserve the current phase range, and verify by readback"
            } else {
                "Enter an integer from 450 to 1600 nm"
            }),
        );
        f.enabled = true;
        if read || write {
            self.request_wavelength(write);
        }
        y += ROW;
        let (status, color) = match &self.wavelength_status {
            Some((status, color)) => (status.as_str(), *color),
            None if simulated => ("Simulated USB calibration", MUTED),
            None => (
                "Santec USB calibration · disconnect video output first",
                MUTED,
            ),
        };
        f.note(rect(20., y, w - 31., 22.), status, color);
        y + 28.
    }

    /// Custom SLM rows: name, resolution, encoding, refresh rate. Raster and
    /// encoding changes keep the code range, reset code and full-scale
    /// period consistent; Use Settings then clears the mode confirmation.
    pub(in crate::app) fn custom_rows(
        &mut self,
        f: &mut Form,
        w: f32,
        mut y: f32,
        locked: bool,
    ) -> f32 {
        use slm_device::encoding::PixelEncoding;
        use slm_device::profile::{CUSTOM_RASTER_PX, CUSTOM_REFRESH_HZ};
        let (lx, fx) = (20., 114.);
        f.enabled = !locked;
        let profile = &mut self.config.profile;
        let Some(mut custom) = profile.custom.clone() else {
            return y;
        };
        f.label(rect(lx, y, fx - lx - 6., H), "Name");
        f.text(
            "custom-name",
            rect(fx, y, w - fx - 11., H),
            &mut custom.name,
        );
        y += ROW;
        f.label(rect(lx, y, fx - lx - 6., H), "Resolution");
        let half = 70.;
        let (min, max) = (
            f64::from(*CUSTOM_RASTER_PX.start()),
            f64::from(*CUSTOM_RASTER_PX.end()),
        );
        let raster = &mut profile.generation.raster;
        f.integer(
            "custom-width",
            rect(fx, y, half, H),
            &mut raster.width,
            min,
            max,
        );
        f.muted(rect(fx + half + 4., y, 12., H), "×");
        f.integer(
            "custom-height",
            rect(fx + half + 18., y, half, H),
            &mut raster.height,
            min,
            max,
        );
        f.muted(rect(fx + 2. * half + 24., y, 30., H), "px");
        y += ROW;
        f.label(rect(lx, y, fx - lx - 6., H), "Encoding");
        let mut encoding = custom.encoding;
        let options: Vec<(PixelEncoding, String, bool)> = PixelEncoding::ALL
            .iter()
            .map(|e| (*e, e.label().to_string(), true))
            .collect();
        f.combo(
            "custom-encoding",
            rect(fx, y, w - fx - 11., H),
            &mut encoding,
            &options,
        );
        y += ROW;
        f.label(rect(lx, y, fx - lx - 6., H), "Refresh");
        f.number(
            "custom-refresh",
            rect(fx, y, 96., H),
            &mut custom.refresh_hz,
            true,
        );
        f.muted(
            rect(fx + 102., y, w - fx - 113., H),
            format!(
                "Hz ({}–{})",
                CUSTOM_REFRESH_HZ.start(),
                CUSTOM_REFRESH_HZ.end()
            ),
        );
        y += ROW;
        let encoding_changed = encoding != custom.encoding;
        profile.custom = Some(custom);
        if encoding_changed {
            profile.set_custom_encoding(encoding);
        }
        f.note(
            rect(lx, y, w - lx - 11., H),
            "Resolution, refresh or encoding changes clear the mode confirmation.",
            MUTED,
        );
        y + ROW
    }

    /// Thorlabs EXULUS USB rows: device, phase stroke (HDx), flips, test
    /// pattern (HDx), Read / Set with a verified readback.
    pub(in crate::app) fn exulus_rows(
        &mut self,
        f: &mut Form,
        w: f32,
        mut y: f32,
        locked: bool,
        kind: slm_device::exulus_usb::ExulusUsbKind,
    ) -> f32 {
        use slm_device::exulus_usb::PhaseStrokeMode;
        let hd = kind.has_phase_stroke();
        let (lx, fx) = (20., 114.);
        let scan_w = 84.;
        f.enabled = !locked;
        f.label(rect(lx, y, fx - lx - 6., H), "USB device");
        let mut options: Vec<(String, String, bool)> = self
            .exulus
            .devices
            .iter()
            .map(|d| {
                let label = if d.description.is_empty() {
                    d.serial.clone()
                } else {
                    format!("{} · {}", d.serial, d.description)
                };
                (d.serial.clone(), label, true)
            })
            .collect();
        if !self.exulus.serial.is_empty() && !options.iter().any(|o| o.0 == self.exulus.serial) {
            options.push((self.exulus.serial.clone(), self.exulus.serial.clone(), true));
        }
        let mut serial = self.exulus.serial.clone();
        let closed = serial.is_empty().then(|| "Not scanned".to_string());
        if f.combo_closed(
            "exulus-serial",
            rect(fx, y, w - fx - scan_w - 17., H),
            &mut serial,
            &options,
            closed,
        ) {
            self.exulus.serial = serial;
            self.exulus.status = None;
        }
        let scan = f.button_with(
            rect(w - 11. - scan_w, y, scan_w, H),
            "Scan USB",
            true,
            Tone::Neutral,
            Some(&format!("List EXULUS devices with {}", kind.sdk_dll())),
        );
        y += ROW;
        if hd {
            f.label(rect(lx, y, fx - lx - 6., H), "Phase stroke");
            f.combo(
                "exulus-phase-stroke",
                rect(fx, y, w - fx - 11., H),
                &mut self.exulus.phase_stroke,
                &[PhaseStrokeMode::FullWave, PhaseStrokeMode::HalfWave]
                    .map(|m| (m, m.label().to_string(), true)),
            );
            y += ROW;
        }
        f.label(rect(lx, y, fx - lx - 6., H), "Panel flip");
        f.check(rect(fx, y, 80., H), &mut self.exulus.flip_h, "H-flip");
        f.check(rect(fx + 86., y, 80., H), &mut self.exulus.flip_v, "V-flip");
        y += ROW;
        let readback = self.config.profile.exulus_usb.clone();
        if hd {
            f.label(rect(lx, y, fx - lx - 6., H), "Test pattern");
            let (text, color) = match readback.as_ref().and_then(|s| s.test_pattern) {
                Some(true) => ("ON · HDMI input ignored", ERROR),
                Some(false) => ("Off", TEXT),
                None => ("Not read", MUTED),
            };
            f.value(rect(fx, y, 150., H), text, color);
            f.muted(rect(fx + 154., y, w - fx - 165., H), "Set turns it off");
            y += ROW;
            f.check(
                rect(lx, y, w - lx - 11., H),
                &mut self.exulus.save_default,
                "Save as device default after a verified Set",
            );
            y += ROW;
        }
        let half = (w - 28.) / 2.;
        let serial_ok = slm_device::exulus_usb::validate_serial(self.exulus.serial.trim()).is_ok();
        let read = f.button_with(
            rect(11., y, half, H),
            "Read USB",
            serial_ok,
            Tone::Neutral,
            Some("Read the device settings over USB"),
        );
        let set_hint = if !serial_ok {
            "Scan USB and choose a device first".to_string()
        } else if hd {
            format!(
                "Write {}, flips and test pattern off{}, then read every value back",
                self.exulus.phase_stroke.label(),
                if self.exulus.save_default {
                    "; save as default only if the readback matches"
                } else {
                    ""
                }
            )
        } else {
            "Write the flips, then read them back".to_string()
        };
        let write = f.button_with(
            rect(17. + half, y, half, H),
            "Set USB",
            serial_ok,
            Tone::Primary,
            Some(&set_hint),
        );
        f.enabled = true;
        if scan {
            self.request_exulus(super::ExulusOp::List);
        } else if read {
            self.request_exulus(super::ExulusOp::Read);
        } else if write {
            self.request_exulus(super::ExulusOp::Write);
        }
        y += ROW;
        let simulated = self.config.output.backend == BackendKind::Demo;
        let (status, color) = match (&self.exulus.status, &readback) {
            (Some((status, color)), _) => (status.clone(), *color),
            (None, Some(state)) => (format!("Last readback: {}", state.summary()), MUTED),
            (None, None) if simulated => (
                format!("Simulated {}", super::ExulusPanel::kind_label(kind)),
                MUTED,
            ),
            (None, None) => (
                format!(
                    "{} · disconnect video output first · needs {}",
                    super::ExulusPanel::kind_label(kind),
                    kind.dll_list()
                ),
                MUTED,
            ),
        };
        f.note(rect(20., y, w - 31., 34.), &status, color);
        y + 40.
    }
}
