//! Custom `egui` visual theme, typography, and card containers for `hfm-server`.

use eframe::egui;

pub(crate) const ACCENT_PRIMARY: egui::Color32 = egui::Color32::from_rgb(88, 101, 242);
pub(crate) const ACCENT_DANGER: egui::Color32 = egui::Color32::from_rgb(185, 55, 65);
pub(crate) const STATUS_OK_FG: egui::Color32 = egui::Color32::from_rgb(110, 231, 155);
pub(crate) const STATUS_OK_BG: egui::Color32 = egui::Color32::from_rgb(24, 58, 42);
pub(crate) const STATUS_ERR_FG: egui::Color32 = egui::Color32::from_rgb(252, 130, 130);
pub(crate) const STATUS_ERR_BG: egui::Color32 = egui::Color32::from_rgb(68, 28, 32);
pub(crate) const STATUS_IDLE_FG: egui::Color32 = egui::Color32::from_rgb(190, 196, 212);
pub(crate) const STATUS_IDLE_BG: egui::Color32 = egui::Color32::from_rgb(38, 41, 52);

const CANVAS_BG: egui::Color32 = egui::Color32::from_rgb(13, 14, 18);
const CARD_BG: egui::Color32 = egui::Color32::from_rgb(26, 28, 36);
const CARD_BORDER: egui::Color32 = egui::Color32::from_rgb(52, 56, 72);
const CONTROL_BG: egui::Color32 = egui::Color32::from_rgb(38, 42, 54);
const CONTROL_HOVER: egui::Color32 = egui::Color32::from_rgb(50, 55, 70);
const CONTROL_ACTIVE: egui::Color32 = egui::Color32::from_rgb(64, 70, 88);
const CONTROL_BORDER: egui::Color32 = egui::Color32::from_rgb(86, 93, 118);

pub(crate) fn apply_theme(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_pixels_per_point(1.15);

    let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();

    style.text_styles.insert(
        egui::TextStyle::Heading,
        egui::FontId::new(20.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Body,
        egui::FontId::new(14.5, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Button,
        egui::FontId::new(14.5, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Small,
        egui::FontId::new(12.5, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Monospace,
        egui::FontId::new(13.5, egui::FontFamily::Monospace),
    );

    style.spacing.item_spacing = egui::vec2(10.0, 9.0);
    style.spacing.button_padding = egui::vec2(14.0, 7.0);
    style.spacing.interact_size.y = 30.0;
    style.spacing.icon_width = 18.0;
    style.spacing.icon_spacing = 8.0;

    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = CANVAS_BG;
    visuals.window_fill = CARD_BG;
    visuals.extreme_bg_color = egui::Color32::from_rgb(17, 19, 25);

    visuals.widgets.noninteractive.bg_fill = CARD_BG;
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, CARD_BORDER);
    visuals.widgets.noninteractive.fg_stroke =
        egui::Stroke::new(1.0, egui::Color32::from_rgb(215, 220, 232));

    visuals.widgets.inactive.bg_fill = CONTROL_BG;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.2, CONTROL_BORDER);
    visuals.widgets.inactive.fg_stroke =
        egui::Stroke::new(1.5, egui::Color32::from_rgb(232, 236, 245));
    visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(7);

    visuals.widgets.hovered.bg_fill = CONTROL_HOVER;
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.4, ACCENT_PRIMARY);
    visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.5, egui::Color32::WHITE);
    visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(7);

    visuals.widgets.active.bg_fill = CONTROL_ACTIVE;
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.5, ACCENT_PRIMARY);
    visuals.widgets.active.fg_stroke = egui::Stroke::new(1.8, egui::Color32::WHITE);
    visuals.widgets.active.corner_radius = egui::CornerRadius::same(7);

    visuals.selection.bg_fill = ACCENT_PRIMARY;
    visuals.selection.stroke = egui::Stroke::new(1.5, egui::Color32::WHITE);

    style.visuals = visuals;
    ctx.set_style_of(egui::Theme::Dark, style);
}

pub(crate) fn card_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(CARD_BG)
        .stroke(egui::Stroke::new(1.0, CARD_BORDER))
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::same(14))
}
