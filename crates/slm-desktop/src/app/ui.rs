//! Window layout following KohdaLab TRKR: left Config + SLM device cards,
//! center tabs with one operation card (form | Output + Run) above the shared
//! experiment list, right Log above a Field/Value table of the applied
//! condition, `<`/`>` collapse buttons at the column edges.
//!
//! Only presentation lives here (split by area into `ui/*`); actions and
//! worker handling are in `app.rs` and its `device`, `experiment`,
//! `preview_window` and `control` modules.

use super::*;
use crate::layout::{Columns, Form, Tone, panel_toggle, rect};
use crate::theme::{BORDER, TEXT};
use eframe::egui::{Color32, Pos2, Rect, Vec2};
use slm_core::heatmap::Colormap;
use slm_core::units::{format_display, snap_significant};

mod device_panel;
mod experiment_list;
mod forms;
mod input_preview;
mod log_applied;
mod operation;

const GREEN: Color32 = Color32::from_rgb(100, 196, 146);
const HEADER_FILL: Color32 = Color32::from_rgb(45, 46, 52);
const ROW: f32 = 32.;
const H: f32 = 26.;
/// Prefix of every External control state label in the tab row.
#[cfg(test)]
pub(crate) const EXTERNAL_CONTROL: &str = "External control";
const EXTERNAL_AVAILABLE: &str = "External control · Available";
pub(crate) const EXTERNAL_LEASED: &str = "External control · Python";
const EXTERNAL_WAITING: &str = "External control · Waiting for device";
const EXTERNAL_UNVERIFIED: &str = "External control · Output unverified";
const EXTERNAL_AVAILABLE_TIP: &str = "Started with --gui-api. A local client can acquire a lease to connect to the selected display, apply patterns, reset and stop. While it holds the lease, manual output controls here are locked; Stop and Take control stay available.";
const EXTERNAL_LEASED_TIP: &str = "A local client holds the SLM lease. Stop: end the lease, send the reset pattern, then close the output. Take control: end the lease and leave the output as it is.";
const EXTERNAL_WAITING_TIP: &str = "Waiting for the device to acknowledge the last external operation or its stop. A new lease is refused until then.";
const EXTERNAL_UNVERIFIED_TIP: &str = "The SLM output is unverified. A new lease is refused until a backend-confirmed Connect in this window.";

impl App {
    pub(super) fn draw(&mut self, root: &mut egui::Ui) {
        let ctx = root.ctx().clone();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BACKGROUND))
            .show_inside(root, |ui| {
                let viewport = ui.max_rect();
                let minimum = Columns::minimum_width(self.right_collapsed, self.left_collapsed);
                // Layout minimum, capped by the usable screen once known.
                let mut min = Vec2::new(minimum, crate::layout::MIN_HEIGHT);
                if let Some(limit) = self.window_fit.limit {
                    min = min.min(limit);
                }
                // Wait for the startup fit, so a small screen never sees the
                // full-layout minimum before the window is fitted.
                if self.window_fit.done || self.capture.is_some() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(min));
                }
                let left_collapsed = self.left_collapsed;
                let right_collapsed = self.right_collapsed;
                let columns = Columns::new(viewport, right_collapsed, left_collapsed);
                let available_width = self.window_fit.limit.map_or(f32::INFINITY, |size| size.x);
                let both_fit = Columns::minimum_width(false, false) <= available_width;
                let left_enabled =
                    !left_collapsed || Columns::minimum_width(true, false) <= available_width;
                let right_enabled =
                    !right_collapsed || Columns::minimum_width(false, true) <= available_width;
                if !left_collapsed {
                    self.left_rail(ui, &columns);
                }
                ui.painter().line_segment(
                    [
                        columns.left.right_top() + Vec2::new(4., 0.),
                        columns.left.right_bottom() + Vec2::new(4., 0.),
                    ],
                    egui::Stroke::new(1_f32, BORDER),
                );
                let left_tip = if !left_collapsed {
                    "Hide device panel"
                } else if left_enabled {
                    "Show device panel"
                } else {
                    "The device panel needs a wider screen"
                };
                if panel_toggle(
                    ui,
                    columns.left_toggle,
                    left_collapsed,
                    left_enabled,
                    left_tip,
                ) {
                    self.left_collapsed = !left_collapsed;
                    self.right_collapsed |= left_collapsed && !both_fit;
                }
                let right_tip = if !right_collapsed {
                    "Hide log"
                } else if right_enabled {
                    "Show log"
                } else {
                    "The log needs a wider screen"
                };
                if panel_toggle(
                    ui,
                    columns.toggle,
                    !right_collapsed,
                    right_enabled,
                    right_tip,
                ) {
                    self.right_collapsed = !right_collapsed;
                    self.left_collapsed |= right_collapsed && !both_fit;
                }
                if !right_collapsed {
                    self.log_view(ui, columns.log);
                    self.applied_table(ui, columns.table);
                }
                self.operation(ui, columns.measurement);
                let bottom = Rect::from_min_max(columns.toolbar.min, columns.list.max);
                self.input_pattern(ui, bottom);
                if self.settings_open {
                    self.device_settings_window(
                        ui.ctx(),
                        Pos2::new(columns.measurement.right() - 378., bottom.top() + 62.),
                    );
                }
            });
        if let Some((at, level, text)) = &self.notice
            && at.elapsed() < std::time::Duration::from_secs(7)
        {
            egui::Area::new(egui::Id::new("operation-notice"))
                .anchor(egui::Align2::RIGHT_BOTTOM, [-16., -16.])
                .interactable(false)
                .show(&ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_max_width(420.);
                        ui.colored_label(
                            match level {
                                Level::Error => ERROR,
                                Level::Warn => AMBER,
                                Level::Info => TEAL,
                            },
                            text,
                        );
                    });
                });
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
        if !ctx
            .memory(|m| m.focused())
            .is_some_and(|id| egui::TextEdit::load_state(&ctx, id).is_some())
            && !self.settings_open
            && !self.confirm_close
            && !self.shut_down
            && self.pending_config_load.is_none()
        {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S))
                && let Some(path) = self
                    .experiment
                    .path
                    .clone()
                    .or_else(|| self.pick_save_path())
            {
                self.save_experiment(&path);
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter))
                && self.apply_block().is_none()
                && let Some(index) = self.selected
            {
                self.apply_experiment_item(index);
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z)) {
                self.undo_remove();
            }
        }
        self.unsaved_dialogs(&ctx);
    }

    fn unsaved_dialogs(&mut self, ctx: &egui::Context) {
        if self.shut_down && !self.shutdown_done {
            let mut force = false;
            egui::Modal::new(egui::Id::new("shutdown-progress")).show(ctx, |ui| {
                ui.heading("Closing output session");
                if let Some(error) = &self.shutdown_error {
                    ui.colored_label(ERROR, error);
                    ui.label("Check the SLM before continuing an experiment. Closing this app does not prove the optical state.");
                    force = ui.button("Close Anyway").clicked();
                } else { ui.label("Resetting output before close…"); ui.spinner(); }
            });
            if force {
                self.journal_event(
                    "shutdown_forced",
                    serde_json::json!({"error":self.shutdown_error}),
                );
                self.shutdown_done = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        } else if self.confirm_close {
            let response = egui::Modal::new(egui::Id::new("unsaved-close")).show(ctx, |ui| {
                ui.heading("Save changes before closing?");
                if self.experiment.dirty {
                    ui.label("The pattern list has unsaved changes.");
                }
                if !self.demo && self.config_dirty {
                    ui.label("The configuration has unsaved changes.");
                }
                if let Some(last) = self
                    .log
                    .back()
                    .filter(|line| matches!(line.level, Level::Error))
                {
                    ui.colored_label(ERROR, &last.text);
                }
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        return 1;
                    }
                    if ui.button("Discard and Close").clicked() {
                        return 2;
                    }
                    if ui.button("Save and Close").clicked() {
                        return 3;
                    }
                    0
                })
                .inner
            });
            let action = response.inner;
            if action == 1 || response.should_close() {
                self.confirm_close = false;
            }
            if action == 2 || (action == 3 && self.save_changes_before_close()) {
                self.confirm_close = false;
                self.close_allowed = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        } else if let Some(path) = self.pending_config_load.clone() {
            let response = egui::Modal::new(egui::Id::new("unsaved-config-load")).show(ctx, |ui| {
                ui.heading("Replace unsaved configuration?");
                ui.label("Load will discard the current configuration changes.");
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        return 1;
                    }
                    if ui.button("Discard and Load").clicked() {
                        return 2;
                    }
                    0
                })
                .inner
            });
            if response.inner == 2 {
                self.load_config(&path);
            }
            if response.inner != 0 || response.should_close() {
                self.pending_config_load = None;
            }
        }
    }

    fn save_changes_before_close(&mut self) -> bool {
        if self.experiment.dirty {
            let Some(path) = self
                .experiment
                .path
                .clone()
                .or_else(|| self.pick_save_path())
            else {
                return false;
            };
            if !self.save_experiment(&path) {
                return false;
            }
        }
        if !self.demo && self.config_dirty {
            let path = expand_home(self.config_path_text.trim());
            if !self.save_config_to(&path) {
                return false;
            }
        }
        true
    }

    // ----- left rail -----------------------------------------------------

    fn left_rail(&mut self, ui: &mut egui::Ui, columns: &Columns) {
        let content = Rect::from_min_max(
            columns.left.min + Vec2::new(2., 2.),
            Pos2::new(columns.left_toggle.min.x - 4., columns.left.max.y - 2.),
        );
        let origin = content.min + Vec2::new(9., 9.);
        let width = content.width() - 18.;
        ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(content));
            let config_h = self.config_card(ui, origin, width);
            let area = Rect::from_min_max(
                Pos2::new(content.min.x, origin.y + config_h + 8.),
                content.max,
            );
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(area)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
                |ui| {
                    ui.set_clip_rect(ui.clip_rect().intersect(area));
                    ui.spacing_mut().scroll = egui::style::ScrollStyle::floating();
                    egui::ScrollArea::vertical()
                        .id_salt("device-scroll")
                        .scroll_bar_visibility(
                            egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                        )
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let top = ui.max_rect().min + Vec2::new(9., 0.);
                            let slm = self.slm_card(ui, top, width);
                            let height = (area.height() - slm - 18.).floor().max(196.);
                            self.list_card(ui, top + Vec2::new(0., slm + 8.), width, height);
                            ui.set_min_size(Vec2::new(ui.available_width(), slm + height + 16.));
                        });
                },
            );
        });
    }
}

/// `~/…` display form of a path, as TRKR shows its config path.
/// A unit-switched period without float noise from the conversion
/// (12 significant digits: 200 px → µm → px gives 200 again).
fn snap_period(mut period: PeriodValue) -> PeriodValue {
    period.value = snap_significant(period.value, 12);
    period
}

pub(super) fn tilde(path: &std::path::Path) -> String {
    match slm_device::config::home_dir()
        .and_then(|home| path.strip_prefix(&home).ok().map(PathBuf::from))
    {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

fn expand_home(text: &str) -> PathBuf {
    match (text.strip_prefix("~/"), slm_device::config::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(text),
    }
}
