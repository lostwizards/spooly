//! The app's dark look, themed on a textured build plate: a slate page with a faint dot grid and
//! a green glow along the top, flat cards with a lit top edge, accent stripes instead of tinted
//! fills.

use egui::{
    epaint::{text::VariationCoords, Shadow},
    Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui,
    Vec2,
};
use spooly_core::{color, FilamentBrand};
use std::sync::Arc;

pub const ACCENT: Color32 = Color32::from_rgb(0x00, 0xAE, 0x42);
pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0x4C, 0xC9, 0x6F);
pub const LIME: Color32 = Color32::from_rgb(158, 219, 77);
pub const SKY: Color32 = Color32::from_rgb(84, 166, 242);
pub const AMBER: Color32 = Color32::from_rgb(250, 179, 56);
pub const DANGER: Color32 = Color32::from_rgb(242, 92, 92);
pub const PAGE: Color32 = Color32::from_rgb(22, 23, 26);
/// The floating sidebar panel itself.
pub const SIDEBAR_PANEL: Color32 = Color32::from_rgb(36, 37, 39);
pub const CARD: Color32 = Color32::from_rgb(34, 37, 40);
pub const CARD_RAISED: Color32 = Color32::from_rgb(43, 46, 48);
/// macOS label colours in dark mode: white at 85%, 55% and 25%.
pub const TEXT: Color32 = Color32::from_rgb(223, 223, 224);
pub const TEXT_DIM: Color32 = Color32::from_rgb(146, 148, 150);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(92, 94, 97);
/// Height of the window toolbar (title, subtitle and the page's buttons).
pub const TOOLBAR_HEIGHT: f32 = 52.0;
/// Width of the sidebar column.
pub const SIDEBAR_WIDTH: f32 = 200.0;

/// Weights of San Francisco, as SwiftUI names them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Weight {
    Regular,
    Medium,
    Semibold,
    Bold,
    Heavy,
}

impl Weight {
    const ALL: [Weight; 5] = [Weight::Regular, Weight::Medium, Weight::Semibold, Weight::Bold, Weight::Heavy];

    fn value(self) -> f32 {
        match self {
            Weight::Regular => 400.0,
            Weight::Medium => 510.0,
            Weight::Semibold => 590.0,
            Weight::Bold => 700.0,
            Weight::Heavy => 860.0,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Weight::Regular => "regular",
            Weight::Medium => "medium",
            Weight::Semibold => "semibold",
            Weight::Bold => "bold",
            Weight::Heavy => "heavy",
        }
    }
}

/// SF Pro (`.system(size:weight:)`).
pub fn sf(size: f32, weight: Weight) -> FontId {
    if weight == Weight::Regular {
        FontId::proportional(size)
    } else {
        FontId::new(size, FontFamily::Name(format!("sf-{}", weight.key()).into()))
    }
}

/// SF Pro Rounded (`.system(size:weight:design: .rounded)`).
pub fn rounded(size: f32, weight: Weight) -> FontId {
    FontId::new(size, FontFamily::Name(format!("rounded-{}", weight.key()).into()))
}

pub fn bold(size: f32) -> FontId {
    sf(size, Weight::Bold)
}

pub fn semibold(size: f32) -> FontId {
    sf(size, Weight::Semibold)
}

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

fn read_first(paths: &[&str]) -> Option<Vec<u8>> {
    paths.iter().find_map(|p| std::fs::read(p).ok())
}

/// Fonts: San Francisco (and SF Rounded) at each weight on macOS, the system UI font elsewhere.
/// Nothing is bundled: egui's default font is the fallback.
pub fn setup(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();

    // (file, is variable) for the regular and rounded designs; bold files for platforms without
    // variable fonts.
    let (regular_paths, bold_paths, rounded_paths): (&[&str], &[&str], &[&str]) = if cfg!(target_os = "macos") {
        (
            &["/System/Library/Fonts/SFNS.ttf", "/System/Library/Fonts/Supplemental/Arial.ttf"],
            &["/System/Library/Fonts/Supplemental/Arial Bold.ttf"],
            &["/System/Library/Fonts/SFNSRounded.ttf", "/System/Library/Fonts/Supplemental/Arial Rounded Bold.ttf"],
        )
    } else if cfg!(windows) {
        (&["C:\\Windows\\Fonts\\segoeui.ttf"], &["C:\\Windows\\Fonts\\segoeuib.ttf", "C:\\Windows\\Fonts\\arialbd.ttf"], &[])
    } else {
        (&["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"], &["/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"], &[])
    };
    let is_variable = |bytes: &[u8]| bytes.windows(4).take(4096).any(|w| w == b"fvar");

    // Shared bytes: each weight is the same file with other variation coordinates.
    let regular_bytes = read_first(regular_paths).map(Arc::new);
    let bold_bytes = read_first(bold_paths).map(Arc::new);
    let rounded_bytes = read_first(rounded_paths).map(Arc::new);
    let add = |fonts: &mut FontDefinitions, name: String, bytes: &Arc<Vec<u8>>, coords: Vec<(&'static str, f32)>| {
        let mut data = FontData::from_blob(bytes.clone(), 0);
        if !coords.is_empty() {
            data.tweak.coords = VariationCoords::new(coords);
        }
        fonts.font_data.insert(name, Arc::new(data));
    };
    for weight in Weight::ALL {
        let family = |prefix: &str| FontFamily::Name(format!("{prefix}-{}", weight.key()).into());
        // SF Pro: the Text optical size (17) reads like the system at body sizes.
        let mut stack = vec![];
        match &regular_bytes {
            Some(bytes) if is_variable(bytes) => {
                let name = format!("sf-{}", weight.key());
                add(&mut fonts, name.clone(), bytes, vec![("wght", weight.value()), ("opsz", 17.0)]);
                stack.push(name);
            }
            Some(bytes) => {
                let name = if weight.value() >= 590.0 && bold_bytes.is_some() { "sys-bold" } else { "sys-regular" };
                if !fonts.font_data.contains_key(name) {
                    let b = if name == "sys-bold" { bold_bytes.as_ref().unwrap_or(bytes) } else { bytes };
                    add(&mut fonts, name.into(), b, vec![]);
                }
                stack.push(name.to_string());
            }
            None => {}
        }
        let sf_stack: Vec<String> = stack.iter().cloned().chain(fallback.iter().cloned()).collect();
        if weight == Weight::Regular {
            fonts.families.insert(FontFamily::Proportional, sf_stack.clone());
        }
        fonts.families.insert(family("sf"), sf_stack.clone());
        // SF Rounded, or SF Pro where it is missing.
        let rounded_stack = match &rounded_bytes {
            Some(bytes) if is_variable(bytes) => {
                let name = format!("rounded-{}", weight.key());
                add(&mut fonts, name.clone(), bytes, vec![("wght", weight.value())]);
                std::iter::once(name).chain(fallback.iter().cloned()).collect()
            }
            Some(bytes) => {
                if !fonts.font_data.contains_key("rounded-static") {
                    add(&mut fonts, "rounded-static".into(), bytes, vec![]);
                }
                std::iter::once("rounded-static".to_string()).chain(fallback.iter().cloned()).collect()
            }
            None => sf_stack,
        };
        fonts.families.insert(family("rounded"), rounded_stack);
    }
    ctx.set_fonts(fonts);

    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = PAGE;
    visuals.window_fill = Color32::from_rgb(40, 42, 45);
    visuals.extreme_bg_color = Color32::from_rgb(28, 29, 31);
    visuals.faint_bg_color = CARD_RAISED;
    visuals.selection.bg_fill = ACCENT.gamma_multiply(0.55);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT_TEXT);
    visuals.hyperlink_color = ACCENT_TEXT;
    visuals.override_text_color = Some(TEXT);
    visuals.window_corner_radius = CornerRadius::same(14);
    visuals.menu_corner_radius = CornerRadius::same(10);
    visuals.window_stroke = Stroke::new(1.0, Color32::from_white_alpha(22));
    visuals.window_shadow = Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_black_alpha(110) };
    visuals.popup_shadow = Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(100) };
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_white_alpha(18));
    for w in [&mut visuals.widgets.inactive, &mut visuals.widgets.hovered, &mut visuals.widgets.active, &mut visuals.widgets.open] {
        w.corner_radius = CornerRadius::same(6);
        w.bg_stroke = Stroke::NONE;
    }
    // Bordered macOS buttons: a light fill on the dark page.
    visuals.widgets.inactive.weak_bg_fill = Color32::from_white_alpha(22);
    visuals.widgets.inactive.bg_fill = Color32::from_white_alpha(22);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_white_alpha(32);
    visuals.widgets.hovered.bg_fill = Color32::from_white_alpha(32);
    visuals.widgets.active.weak_bg_fill = Color32::from_white_alpha(44);
    visuals.widgets.active.bg_fill = Color32::from_white_alpha(44);
    visuals.widgets.open.weak_bg_fill = Color32::from_white_alpha(32);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    // Always dark, whatever the system theme.
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, visuals);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = Vec2::new(8.0, 6.0);
        style.spacing.button_padding = Vec2::new(9.0, 3.0);
        style.spacing.interact_size.y = 22.0;
        style.spacing.menu_margin = Margin::same(6);
        style.text_styles.insert(egui::TextStyle::Body, regular(13.0));
        style.text_styles.insert(egui::TextStyle::Button, regular(13.0));
        style.text_styles.insert(egui::TextStyle::Small, regular(10.5));
        style.text_styles.insert(egui::TextStyle::Heading, rounded(22.0, Weight::Heavy));
    });
}

pub fn hex_color(hex: &str) -> Color32 {
    match color::rgb(hex) {
        Some(c) => Color32::from_rgb(c.r, c.g, c.b),
        None => Color32::from_gray(120),
    }
}

/// A rounded rectangle filled with a top-to-bottom gradient.
pub fn vertical_gradient(rect: Rect, radius: CornerRadius, top: Color32, bottom: Color32) -> Shape {
    let path = Shape::rect_filled(rect, radius, Color32::WHITE);
    let mut mesh = egui::Mesh::default();
    let tess = egui::epaint::Tessellator::new(1.0, Default::default(), [1, 1], vec![]);
    let mut tess = tess;
    tess.tessellate_shape(path, &mut mesh);
    for v in &mut mesh.vertices {
        let t = ((v.pos.y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0);
        v.color = lerp_color(top, bottom, t);
    }
    Shape::mesh(mesh)
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

/// Page background: slate, a dot grid like a textured PEI plate, and a green glow at the top.
pub fn paint_page_background(ui: &Ui, rect: Rect) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, PAGE);
    let glow_height = rect.height() * 0.45;
    let mut mesh = egui::Mesh::default();
    let top = ACCENT.gamma_multiply(0.16);
    let mid = ACCENT.gamma_multiply(0.035);
    let stops = [(0.0, top), (0.35, mid), (1.0, Color32::TRANSPARENT)];
    for (i, (t, c)) in stops.iter().enumerate() {
        let y = rect.top() + glow_height * t;
        mesh.colored_vertex(Pos2::new(rect.left(), y), *c);
        mesh.colored_vertex(Pos2::new(rect.right(), y), *c);
        if i > 0 {
            let b = (i as u32) * 2;
            mesh.add_triangle(b - 2, b - 1, b);
            mesh.add_triangle(b - 1, b, b + 1);
        }
    }
    painter.add(Shape::mesh(mesh));
    let spacing = 18.0;
    let dot = Color32::from_white_alpha(10);
    let mut y = rect.top() + spacing / 2.0;
    while y < rect.bottom() {
        let mut x = rect.left() + spacing / 2.0;
        while x < rect.right() {
            painter.circle_filled(Pos2::new(x, y), 0.8, dot);
            x += spacing;
        }
        y += spacing;
    }
}

/// A card: flat slate, a soft drop shadow and a highlight along the top edge. `tint` adds a
/// coloured stripe on the leading edge.
pub fn card<R>(ui: &mut Ui, tint: Option<Color32>, add: impl FnOnce(&mut Ui) -> R) -> R {
    card_with(ui, tint, 14, add)
}

pub fn card_with<R>(ui: &mut Ui, tint: Option<Color32>, padding: i8, add: impl FnOnce(&mut Ui) -> R) -> R {
    let mut margin = Margin::same(padding);
    if tint.is_some() {
        margin.left += 4;
    }
    let where_to_put_background = ui.painter().add(Shape::Noop);
    let response = egui::Frame::new().inner_margin(margin).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    });
    let rect = response.response.rect;
    ui.painter().set(where_to_put_background, card_shape(rect, 12, tint));
    response.inner
}

/// The card surface alone, for views that lay out their own content.
pub fn card_shape(rect: Rect, radius: u8, tint: Option<Color32>) -> Shape {
    let mut shapes = vec![];
    let shadow = Shadow { offset: [0, 4], blur: 12, spread: 0, color: Color32::from_black_alpha(89) };
    shapes.push(shadow.as_shape(rect, CornerRadius::same(radius)).into());
    shapes.push(Shape::rect_filled(rect, CornerRadius::same(radius), CARD));
    if let Some(tint) = tint {
        let stripe = Rect::from_min_max(rect.left_top(), Pos2::new(rect.left() + 4.0, rect.bottom()));
        shapes.push(Shape::rect_filled(stripe, CornerRadius { nw: radius, sw: radius, ne: 0, se: 0 }, tint));
    }
    // Light catching the top edge.
    let y = rect.top() + 0.5;
    let mut mesh = egui::Mesh::default();
    let (l, m, r) = (rect.left() + radius as f32 * 0.6, rect.center().x, rect.right() - radius as f32 * 0.6);
    let hi = Color32::from_white_alpha(41);
    for (x, c) in [(l, Color32::TRANSPARENT), (m, hi), (r, Color32::TRANSPARENT)] {
        mesh.colored_vertex(Pos2::new(x, y - 0.5), c);
        mesh.colored_vertex(Pos2::new(x, y + 0.5), c);
    }
    for b in [0u32, 2] {
        mesh.add_triangle(b, b + 1, b + 2);
        mesh.add_triangle(b + 1, b + 2, b + 3);
    }
    shapes.push(Shape::mesh(mesh));
    Shape::Vec(shapes)
}

/// A clickable card (a bento tile): the whole surface reacts and its border lights up in the
/// accent colour on hover.
pub fn hover_card<R>(ui: &mut Ui, tint: Option<Color32>, padding: i8, add: impl FnOnce(&mut Ui) -> R) -> (R, egui::Response) {
    let where_to_put_background = ui.painter().add(Shape::Noop);
    let mut margin = Margin::same(padding);
    if tint.is_some() {
        margin.left += 4;
    }
    // The card's click is registered below its contents, so clickable rows inside it still work.
    let scope = ui.scope_builder(egui::UiBuilder::new().id_salt("hover-card").sense(Sense::click()), |ui| {
        egui::Frame::new().inner_margin(margin).show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
    });
    let inner = scope.inner;
    let rect = inner.response.rect;
    let response = scope.response;
    let hovered = response.hovered() || ui.rect_contains_pointer(rect);
    let t = ui.ctx().animate_bool_with_time(response.id, hovered, 0.12);
    let mut shape = vec![card_shape(rect, 12, tint)];
    if t > 0.0 {
        shapes_border(&mut shape, rect, ACCENT.gamma_multiply(0.45 * t));
    }
    ui.painter().set(where_to_put_background, Shape::Vec(shape));
    (inner.inner, response)
}

fn shapes_border(shapes: &mut Vec<Shape>, rect: Rect, color: Color32) {
    shapes.push(Shape::Rect(egui::epaint::RectShape::stroke(rect, CornerRadius::same(12), Stroke::new(1.0, color), StrokeKind::Inside)));
}

const TOOLBAR_KEY: &str = "spooly-toolbar-rect";

/// Where the window toolbar is this frame (set by the app before it draws the page).
pub fn set_toolbar_rect(ctx: &egui::Context, rect: Rect) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(TOOLBAR_KEY), rect));
}

fn toolbar_rect(ctx: &egui::Context) -> Option<Rect> {
    ctx.data(|d| d.get_temp(egui::Id::unique(TOOLBAR_KEY)))
}

/// The page's title and subtitle in the window toolbar (like `navigationTitle` and
/// `navigationSubtitle`), with the page's own buttons at its trailing end.
pub fn page_header(ui: &mut Ui, title: &str, subtitle: Option<&str>, trailing: impl FnOnce(&mut Ui)) {
    let Some(bar) = toolbar_rect(ui.ctx()) else { return };
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::unique(TOOLBAR_KEY))).with_clip_rect(bar);
    let x = bar.left() + 20.0;
    let title_galley = painter.layout_no_wrap(title.to_string(), bold(15.0), TEXT);
    let trailing_room = 260.0;
    let max_title = (bar.width() - 40.0 - trailing_room).max(80.0);
    let clip = Rect::from_min_max(bar.min, Pos2::new(x + max_title, bar.bottom()));
    let painter = painter.with_clip_rect(clip);
    match subtitle {
        Some(sub) => {
            painter.galley(Pos2::new(x, bar.center().y - 17.0), title_galley, TEXT);
            painter.text(Pos2::new(x, bar.center().y + 1.0), Align2::LEFT_TOP, sub, regular(12.0), Color32::from_gray(178));
        }
        None => {
            let h = title_galley.size().y;
            painter.galley(Pos2::new(x, bar.center().y - h / 2.0), title_galley, TEXT);
        }
    }
    let area = bar.shrink2(Vec2::new(8.0, 0.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area)
            .layer_id(egui::LayerId::new(egui::Order::Middle, egui::Id::unique(TOOLBAR_KEY).with("buttons")))
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    child.spacing_mut().item_spacing.x = 8.0;
    trailing(&mut child);
}

/// A control of the given size in the middle of the toolbar (like `ToolbarItem(placement:
/// .principal)`).
pub fn toolbar_center(ui: &mut Ui, size: Vec2, add: impl FnOnce(&mut Ui)) {
    let Some(bar) = toolbar_rect(ui.ctx()) else { return };
    let rect = Rect::from_center_size(bar.center(), size);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layer_id(egui::LayerId::new(egui::Order::Middle, egui::Id::unique(TOOLBAR_KEY).with("center")))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    add(&mut child);
}

const GLASS_SIZE: f32 = 36.0;

/// Liquid-glass capsule behind toolbar buttons.
pub fn paint_glass(painter: &egui::Painter, rect: Rect) {
    let r = CornerRadius::same((rect.height() / 2.0) as u8);
    painter.add(Shadow { offset: [0, 2], blur: 8, spread: 0, color: Color32::from_black_alpha(60) }.as_shape(rect, r));
    painter.rect_filled(rect, r, Color32::from_rgba_unmultiplied(14, 15, 15, 235));
    painter.rect_stroke(rect, r, Stroke::new(1.0, Color32::from_white_alpha(16)), StrokeKind::Inside);
}

/// A row of round toolbar buttons sharing one glass capsule. Returns the index clicked.
pub fn toolbar_buttons(ui: &mut Ui, buttons: &[(&str, &str, bool)]) -> (Option<usize>, Vec<egui::Response>) {
    // Laid out right to left: reserve the whole capsule, then place the icons inside.
    let width = GLASS_SIZE + (buttons.len().saturating_sub(1)) as f32 * 40.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, GLASS_SIZE), Sense::hover());
    paint_glass(ui.painter(), rect);
    let mut clicked = None;
    let mut responses = vec![];
    for (i, (glyph, tip, enabled)) in buttons.iter().enumerate() {
        let cell = Rect::from_center_size(
            Pos2::new(rect.left() + GLASS_SIZE / 2.0 + i as f32 * 40.0, rect.center().y),
            Vec2::splat(GLASS_SIZE - 4.0),
        );
        let id = ui.scope_id().with(("toolbar-button", i, *glyph));
        let r = ui.interact(cell, id, if *enabled { Sense::click() } else { Sense::hover() });
        if r.hovered() && *enabled {
            ui.painter().circle_filled(cell.center(), cell.width() / 2.0, Color32::from_white_alpha(14));
        }
        let color = if *enabled { Color32::from_gray(238) } else { Color32::from_gray(100) };
        ui.painter().text(cell.center(), Align2::CENTER_CENTER, *glyph, regular(19.0), color);
        let r = r.on_hover_text(*tip);
        if r.clicked() {
            clicked = Some(i);
        }
        responses.push(r);
    }
    (clicked, responses)
}

/// One round toolbar button.
pub fn toolbar_button(ui: &mut Ui, glyph: &str, tooltip: &str) -> egui::Response {
    let (_, mut r) = toolbar_buttons(ui, &[(glyph, tooltip, true)]);
    r.remove(0)
}

/// Heading above a group: a small square in the accent colour, then the title.
pub fn section_label(ui: &mut Ui, title: &str, trailing: Option<&str>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
        ui.painter().rect_filled(rect, 1.5, ACCENT);
        ui.label(egui::RichText::new(title).font(rounded(13.0, Weight::Bold)));
        if let Some(t) = trailing {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(egui::RichText::new(t).size(11.0).color(TEXT_DIM));
            });
        }
    });
}

/// A filament spool seen from the side: two flanges and the wound filament in its colour.
pub fn spool_glyph(ui: &mut Ui, hex: &str, size: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_spool(ui.painter(), rect, hex);
    response
}

pub fn paint_spool(painter: &egui::Painter, rect: Rect, hex: &str) {
    let size = rect.width();
    let flange_w = size * 0.13;
    let flange = Color32::from_gray(82);
    let r = CornerRadius::same((size * 0.06) as u8);
    painter.rect_filled(Rect::from_min_size(rect.left_top(), Vec2::new(flange_w, size)), r, flange);
    painter.rect_filled(Rect::from_min_size(Pos2::new(rect.right() - flange_w, rect.top()), Vec2::new(flange_w, size)), r, flange);
    let body = Rect::from_center_size(rect.center(), Vec2::new(size * 0.5, size * 0.72));
    let c = hex_color(hex);
    let mut mesh = egui::Mesh::default();
    let darker = c.gamma_multiply(0.78);
    for (y, col) in [(body.top(), darker), (body.center().y, c), (body.bottom(), darker)] {
        mesh.colored_vertex(Pos2::new(body.left(), y), col);
        mesh.colored_vertex(Pos2::new(body.right(), y), col);
    }
    for b in [0u32, 2] {
        mesh.add_triangle(b, b + 1, b + 2);
        mesh.add_triangle(b + 1, b + 2, b + 3);
    }
    painter.add(Shape::mesh(mesh));
    painter.rect_stroke(body, CornerRadius::same((size * 0.08) as u8), Stroke::new(0.5, Color32::from_white_alpha(40)), StrokeKind::Inside);
}

/// A thin segmented gauge, like a progress bar made of layer lines.
pub fn gauge_bar(ui: &mut Ui, fraction: f64, tint: Color32, width: f32) {
    let segments = 20;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 6.0), Sense::hover());
    let gap = 2.0;
    let seg_w = (rect.width() - gap * (segments as f32 - 1.0)) / segments as f32;
    for i in 0..segments {
        let x = rect.left() + i as f32 * (seg_w + gap);
        let filled = (i as f64) < fraction * segments as f64;
        let r = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(seg_w, rect.height()));
        ui.painter().rect_filled(r, 1.0, if filled { tint } else { Color32::from_white_alpha(20) });
    }
}

/// A linear progress bar like macOS `ProgressView`: a thin capsule on a grey track.
pub fn progress_bar(ui: &mut Ui, fraction: f64, tint: Color32, width: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 6.0), Sense::hover());
    ui.painter().rect_filled(rect, 3.0, Color32::from_white_alpha(28));
    let f = fraction.clamp(0.0, 1.0) as f32;
    if f > 0.0 {
        let filled = Rect::from_min_size(rect.min, Vec2::new((rect.width() * f).max(6.0), rect.height()));
        ui.painter().rect_filled(filled, 3.0, tint);
    }
}

/// Grams colour: green when plenty, amber when low, red when almost empty.
pub fn level_color(remaining: f64, capacity: f64, low_threshold: f64) -> Color32 {
    if remaining < low_threshold.min(capacity * 0.25).max(1.0) || (capacity > 0.0 && remaining / capacity < 0.2) {
        DANGER
    } else if remaining < low_threshold * 2.0 && capacity > 0.0 && remaining / capacity < 0.4 {
        AMBER
    } else {
        ACCENT_TEXT
    }
}

/// Brand of a spool on a white plate (initials in the brand colour; no third-party logos are
/// shipped), a tag for any other name.
pub fn brand_badge(ui: &mut Ui, brand: &str, size: f32) {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let radius = CornerRadius::same((size * 0.22).round() as u8);
    let Some(known) = FilamentBrand::matching(brand) else {
        ui.painter().rect_filled(rect, radius, Color32::from_white_alpha(38));
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, egui_phosphor::regular::TAG, regular(size * 0.55), TEXT_DIM);
        response.on_hover_text(brand);
        return;
    };
    let (r, g, b) = known.badge_rgb();
    ui.painter().rect_filled(rect, radius, Color32::WHITE);
    let name = known.display_name().to_string();
    let initials: String = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(2)
        .filter_map(|w| w.chars().next())
        .collect::<String>()
        .to_uppercase();
    let font = rounded(size * if initials.len() > 1 { 0.48 } else { 0.62 }, Weight::Heavy);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, initials, font, Color32::from_rgb(r, g, b));
    response.on_hover_text(name);
}

/// A small filled colour dot.
pub fn color_dot(ui: &mut Ui, hex: &str, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    ui.painter().circle_filled(rect.center(), size / 2.0, hex_color(hex));
    ui.painter().circle_stroke(rect.center(), size / 2.0, Stroke::new(0.5, Color32::from_white_alpha(50)));
}

/// A rounded pill with text, e.g. "#4" or "×2".
pub fn pill(ui: &mut Ui, text: &str, fill: Color32, color: Color32) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), semibold(10.0), color);
    let size = galley.size() + Vec2::new(11.0, 2.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    ui.painter().rect_filled(rect, CornerRadius::same(255), fill);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, color);
    response
}

pub fn dim(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).color(TEXT_DIM)
}

pub fn small_dim(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).size(11.5).color(TEXT_DIM)
}

pub fn strong(text: impl Into<String>, size: f32) -> egui::RichText {
    egui::RichText::new(text.into()).font(bold(size))
}

/// A green tinted button for the main action of a page.
pub fn accent_button(ui: &mut Ui, text: impl Into<String>) -> egui::Response {
    ui.add(
        egui::Button::new(egui::RichText::new(text.into()).color(ACCENT_TEXT))
            .fill(ACCENT.gamma_multiply(0.16))
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(8)),
    )
}
