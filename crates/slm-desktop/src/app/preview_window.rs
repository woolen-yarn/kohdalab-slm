//! Input Pattern and SLM Output previews (current source, sweep validation,
//! render results, saving), the startup window fit and the demo launch capture.

use super::*;

impl App {
    pub fn save_preview_to(&mut self, path: &Path, kind: SaveKind) {
        if self.export_job.is_some() {
            return;
        }
        let Some((_, source, caption)) = self.current_preview() else {
            return;
        };
        let colormap = self.config.preview_colormap;
        let path = path.to_path_buf();
        let (sender, receiver) = std::sync::mpsc::channel();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        std::thread::spawn(move || {
            let result = source.save_to(&path, kind, colormap).map(|()| vec![path]);
            let _ = sender.send(ExportEvent::Finished(result));
        });
        self.export_progress = Some((0, 1));
        self.export_job = Some(ExportJob {
            receiver,
            cancel,
            cancellable: false,
        });
        self.push_log(Level::Info, format!("Saving {caption}…"));
    }

    pub(in crate::app) fn save_preview(&mut self, kind: SaveKind) {
        if self.export_job.is_some() {
            return;
        }
        let Some((_, _, caption)) = self.current_preview() else {
            return;
        };
        let (name, extension) = kind.filter();
        let filename: String = caption
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .take(80)
            .collect();
        let Some(path) = self
            .file_dialog("Save pattern")
            .set_file_name(format!("{filename}.{extension}"))
            .add_filter(name, &[extension])
            .save_file()
        else {
            return;
        };
        self.remember_directory("Save pattern", &path);
        self.save_preview_to(&path, kind);
    }

    /// What the Input Pattern area shows for the current tab: the key, the
    /// source and a caption naming the preview target.
    pub fn current_preview(&self) -> Option<(String, crate::preview::PreviewSource, String)> {
        use crate::preview::PreviewSource;
        let profile = self.config.profile.generation;
        let item_source = |i: usize| {
            let item = self.experiment.experiment.items.get(i)?.clone();
            let caption = format!("List row #{} · {}", i + 1, item.label);
            let asset = self.experiment.asset_path(&item);
            Some((PreviewSource::Item { item, asset }, caption))
        };
        let (source, caption) = match self.tab {
            Tab::Uniform => (
                PreviewSource::Spec {
                    spec: self.uniform_spec(),
                    profile,
                },
                "Uniform form".to_string(),
            ),
            Tab::Single => (
                PreviewSource::Spec {
                    spec: self.single_spec(),
                    profile,
                },
                "Single Wave form".to_string(),
            ),
            Tab::Multi => (
                PreviewSource::Spec {
                    spec: self.multi_spec(),
                    profile,
                },
                "Multi-Wave form".to_string(),
            ),
            Tab::Sweep if self.sweep_preview_row && self.selected.is_some() => {
                item_source(self.selected?)?
            }
            Tab::Sweep => {
                let spec = self.sweep_spec();
                let target = spec.target.label(&spec.base);
                let unit = spec.target.unit(&spec.base).unwrap_or_default();
                match spec.first_pattern().and_then(|(value, first)| {
                    spec.summary().map(|summary| (value, first, summary.count))
                }) {
                    Ok((value, first, count)) => (
                        PreviewSource::Spec {
                            spec: first,
                            profile,
                        },
                        format!(
                            "Sweep first value (1 of {}) · {} = {} {}",
                            count,
                            ui_text(&target),
                            format_number(value),
                            ui_text(&unit)
                        ),
                    ),
                    Err(_) => (
                        PreviewSource::Spec {
                            spec: spec.base,
                            profile,
                        },
                        "Sweep base (sweep values invalid)".to_string(),
                    ),
                }
            }
            Tab::Experiment => item_source(self.selected?)?,
        };
        // The colormap is part of the image key (a change re-renders), but
        // not of the source, so codes and digests never depend on it.
        let key = format!("{}-{:?}", source.key(), self.config.preview_colormap);
        Some((key, source, caption))
    }

    /// Every sweep value validated against the profile; cached per draft.
    pub fn sweep_validation(&self) -> Result<(), String> {
        let spec = self.sweep_spec();
        let profile = self.config.profile.generation;
        let key = serde_json::to_string(&(&spec, &profile)).unwrap_or_default();
        if let Some((k, result)) = self.sweep_check.borrow().as_ref()
            && *k == key
        {
            return result.clone();
        }
        let result = spec.expand().and_then(|items| {
            items.iter().try_for_each(|(v, s)| {
                s.validate(&profile)
                    .map_err(|e| format!("At {}: {e}", format_number(*v)))
            })
        });
        *self.sweep_check.borrow_mut() = Some((key, result.clone()));
        result
    }

    /// The frame on the SLM display as a preview source; `None` when
    /// nothing is known to be shown (not connected, output unknown).
    pub fn output_preview_source(&self) -> Option<(String, crate::preview::PreviewSource, String)> {
        let shown = self.shown_output.as_ref()?;
        let digest = shown.receipt.digest.clone();
        let source = crate::preview::PreviewSource::Output {
            frame: shown.frame.clone(),
            digest: digest.clone(),
            max_code: shown.max_code,
        };
        // Display name only (the model is in the Output group), then the
        // draw time.
        let display = shown.display.split(" · ").next().unwrap_or(&shown.display);
        let caption = format!("{display} · {}", utc_hms(shown.receipt.at_unix_ms));
        let key = format!("output-{digest}-{:?}", self.config.preview_colormap);
        Some((key, source, caption))
    }

    /// The output image matches the frame on the SLM (or nothing is shown).
    pub fn output_preview_ready(&self) -> bool {
        match self.output_preview_source() {
            Some((key, _, _)) => self.output_preview.shown.as_deref() == Some(key.as_str()),
            None => true,
        }
    }

    pub fn preview_ready(&self) -> bool {
        match self.current_preview() {
            Some((key, _, _)) => self.preview.shown.as_deref() == Some(key.as_str()),
            None => true,
        }
    }

    /// Request a render when the input changed; accept only the result for
    /// the latest request. Independent of the device worker.
    pub(in crate::app) fn process_previews(&mut self, ctx: &egui::Context) {
        let colormap = self.config.preview_colormap;
        let input = self.current_preview();
        pump_preview(
            &self.previewer,
            &mut self.preview,
            input,
            colormap,
            ctx,
            "input-pattern",
        );
        let output = self.output_preview_source();
        pump_preview(
            &self.output_previewer,
            &mut self.output_preview,
            output,
            colormap,
            ctx,
            "slm-output",
        );
    }

    /// Fit the startup window to the monitor it opened on, once. Explicit
    /// capture sizes are kept exactly.
    pub(in crate::app) fn fit_window_once(&mut self, ctx: &egui::Context) {
        if self.window_fit.done || self.capture.is_some() {
            return;
        }
        self.window_fit.frames += 1;
        let (monitor, inner) = ctx.input(|i| {
            let v = i.viewport();
            (v.monitor_size, v.inner_rect.map(|r| r.size()))
        });
        match monitor {
            Some(monitor) if monitor.x > 0. && monitor.y > 0. => {
                let requested = inner.unwrap_or(egui::Vec2::new(1566., 900.));
                self.apply_window_fit(ctx, crate::layout::fit_window(monitor, requested));
            }
            // No monitor information (headless, some remote sessions): keep
            // the requested size and the normal minimum.
            _ if self.window_fit.frames > 30 => self.window_fit.done = true,
            _ => ctx.request_repaint(),
        }
    }

    pub fn apply_window_fit(&mut self, ctx: &egui::Context, fit: crate::layout::WindowFit) {
        self.window_fit.done = true;
        self.window_fit.limit = Some(fit.usable);
        self.right_collapsed |= fit.collapse_right;
        self.left_collapsed |= fit.collapse_left;
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(fit.min_inner));
        if fit.maximize {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
        }
        self.push_log(
            Level::Info,
            if fit.maximize {
                format!(
                    "Window fitted to the screen ({:.0} × {:.0} points usable){}.",
                    fit.usable.x,
                    fit.usable.y,
                    match (fit.collapse_left, fit.collapse_right) {
                        (true, _) => "; side panels folded",
                        (false, true) => "; log panel folded",
                        _ => "",
                    }
                )
            } else {
                "Window fits the screen at 1566 × 900.".into()
            },
        );
    }

    /// Capture-only view selection: final tab and expanded cards.
    pub fn set_capture_view(&mut self, view: &str) {
        let Some(capture) = self.capture.as_mut() else {
            return;
        };
        capture.tab = Tab::ALL.into_iter().find(|t| {
            view.to_lowercase()
                .starts_with(&t.label().to_lowercase().replace(' ', "-"))
        });
        if view.split_whitespace().any(|w| w == "expanded") {
            self.device_expanded = true;
        }
        if view.split_whitespace().any(|w| w == "left-collapsed") {
            self.left_collapsed = true;
        }
        if view.split_whitespace().any(|w| w == "right-collapsed") {
            self.right_collapsed = true;
        }
        if view.split_whitespace().any(|w| w == "settings") {
            self.settings_open = true;
        }
        if view.split_whitespace().any(|w| w == "output") {
            self.preview_view = PreviewView::Output;
        }

        // `exulus` (EXULUS-SE1) or `model:<id>`: demo that model on its own
        // simulated display.
        let model = view.split_whitespace().find_map(|w| match w {
            "exulus" => Some(SlmModel::ThorlabsExulusSe1),
            _ => w
                .strip_prefix("model:")
                .and_then(|id| SlmModel::ALL.into_iter().find(|m| m.id() == id)),
        });
        if let Some(model) = model {
            self.config.profile = self.config.profile.switched_to(model);
            let display = demo_displays()[slm_device::demo::demo_display_for(model)].selection();
            self.config.output.confirmed_mode = Some(ModeConfirmation::for_profile(
                &self.config.profile,
                model.default_video_mode().mode,
                display.monitor_device_path.clone(),
                "Demo: simulated confirmation, no hardware".into(),
                0,
            ));
            self.config.output.display = Some(display);
            self.mode_choice = model.default_video_mode().mode;
            self.sync_drafts_to_profile(true);
            self.sweep.end = f64::from(self.config.profile.generation.max_code);
        }
    }

    /// Launch check driven frame by frame (demo only).
    pub(in crate::app) fn capture_step(&mut self, ctx: &egui::Context) {
        let Some(mut capture) = self.capture.take() else {
            return;
        };
        capture.frames += 1;
        ctx.request_repaint_after(Duration::from_millis(30));
        match capture.stage {
            0 if !self.displays.is_empty() && capture.frames > 5 => {
                self.connect();
                capture.stage = 1;
            }
            1 if self.connected() => {
                self.tab = Tab::Single;
                self.single.geometry.rotation.value = 30.;
                let spec = self.single_spec();
                self.apply_spec("Single Wave".into(), spec);
                capture.stage = 2;
            }
            2 if matches!(self.status, ApplyStatus::Applied(..)) => {
                let spec = self.single_spec();
                self.add_to_experiment("Single Wave 30°".into(), spec);
                self.sweep.base = SweepBase::Uniform;
                self.sweep.target = SweepTarget::UniformCode;
                self.sweep.start = 0.;
                let max_code = self.config.profile.generation.max_code;
                self.sweep.end = f64::from(max_code);
                self.sweep.step = if max_code >= 1023 { 100. } else { 25. };
                self.sweep.include_end = true;
                self.add_sweep();
                self.apply_experiment_item(0);
                capture.stage = 10;
            }
            10 if self.pending.is_none() => {
                if let Some(index) = self.adjacent_row(true) {
                    self.apply_experiment_item(index);
                }
                capture.stage = 11;
            }
            11 if self.pending.is_none() => {
                self.set_selection(self.showing_index());
                self.sweep_preview_row = false;
                if let Some(tab) = capture.tab {
                    self.tab = tab;
                }
                capture.frames = 0;
                capture.stage = 3;
            }
            3 if capture.frames > 8 && self.preview_ready() && self.output_preview_ready() => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
                capture.stage = 4;
            }
            4 => {
                let image = ctx.input(|i| {
                    i.raw.events.iter().find_map(|e| match e {
                        egui::Event::Screenshot { image, .. } => Some(image.clone()),
                        _ => None,
                    })
                });
                if let Some(image) = image {
                    let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                    capture.result = Some(
                        image::RgbaImage::from_raw(
                            image.size[0] as u32,
                            image.size[1] as u32,
                            rgba,
                        )
                        .ok_or_else(|| "Screenshot size mismatch".to_string())
                        .and_then(|img| img.save(&capture.path).map_err(|e| e.to_string())),
                    );
                    match &capture.result {
                        Some(Ok(())) => eprintln!("Captured {}", capture.path.display()),
                        Some(Err(e)) => eprintln!("Capture failed: {e}"),
                        None => {}
                    }
                    capture.stage = 5;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            _ if capture.frames > 600 && capture.stage < 5 => {
                eprintln!("Capture timed out at stage {}", capture.stage);
                capture.stage = 5;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            _ => {}
        }
        self.capture = Some(capture);
    }
}
