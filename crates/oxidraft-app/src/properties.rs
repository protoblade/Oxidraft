//! The Properties palette (PROPERTIES, Ctrl/Cmd+1): general and geometric
//! properties of the selected objects, editable in place.

use eframe::egui::{self, Align, CursorIcon, Frame, Id, Layout, Margin, RichText, Sense, Stroke, Ui, vec2};
use oxidraft_geom::{Point, curve::ArcSeg};
use oxidraft_model::assoc_array::{ArrayLayout, MAX_ITEMS};
use oxidraft_model::{
    Color, CurrentProps, Entity, EntityId, Geometry, HatchPattern, Lineweight, Transparency,
    annotation::{LeaderArrow, angular_measurement, format_angle, format_measurement, measurement, radial_value},
    hatch, linetype,
};

use crate::{
    app::OxidraftApp,
    layers::{NAMED_COLORS, color_name, linetype_menu, lineweight_menu, swatch},
    settings::{Dock, Settings},
    theme,
};

const VARIES: &str = "*VARIES*";
/// The width of the property names; every value takes the rest of the
/// palette's width, at least `MIN_VALUE_WIDTH`.
const LABEL_WIDTH: f32 = 92.0;
const MIN_VALUE_WIDTH: f32 = 110.0;
/// How close to the drawing area's side a dragged palette docks there.
const DOCK_ZONE: f32 = 48.0;

/// A property row's value: read-only text, or a number that can be edited.
enum Value {
    Text(String),
    Number(f64),
    Angle(f64),
    /// Editable text (contents, overrides, pattern names).
    Edit(String),
    /// One of a list, as a dropdown.
    Choice(&'static [&'static str], String),
}

const YES_NO: &[&str] = &["Yes", "No"];

/// A leader's arrowhead: its style's, or one of its own ([`LeaderArrow`]).
const LEADER_ARROWS: &[&str] = &["By style", "Closed filled", "Open", "Dot", "None"];

fn leader_arrow_value(own: Option<LeaderArrow>) -> Value {
    Value::Choice(LEADER_ARROWS, own.map_or(LEADER_ARROWS[0], LeaderArrow::name).into())
}

/// Viewport scales as AutoCAD lists them (paper : model), metric and
/// imperial-friendly.
const SCALES: &[&str] = &[
    "1:1", "1:2", "1:4", "1:5", "1:8", "1:10", "1:16", "1:20", "1:25", "1:30", "1:40", "1:50", "1:100", "1:200",
    "1:250", "1:500", "1:1000", "1:2000", "1:5000", "1:10000", "2:1", "4:1", "5:1", "8:1", "10:1", "100:1", "Custom",
];

/// Model units per paper unit for a scale such as "1:50".
fn scale_ratio(scale: &str) -> Option<f64> {
    let (paper, model) = scale.split_once(':')?;
    let (paper, model) = (paper.trim().parse::<f64>().ok()?, model.trim().parse::<f64>().ok()?);
    (paper > 0.0 && model > 0.0).then(|| model / paper)
}

/// The standard scale a viewport's ratio is, or "Custom".
fn scale_name(ratio: f64) -> &'static str {
    SCALES
        .iter()
        .find(|s| scale_ratio(s).is_some_and(|r| (r - ratio).abs() <= ratio * 1e-6))
        .copied()
        .unwrap_or("Custom")
}

fn yes_no(on: bool) -> Value {
    Value::Choice(YES_NO, if on { "Yes" } else { "No" }.into())
}

impl OxidraftApp {
    /// The Properties palette: docked at the left or right of the drawing
    /// area, or floating. Dragging its title moves it; dropped at either
    /// side of the drawing area, it docks there.
    pub(crate) fn properties_palette(&mut self, ui: &mut Ui) {
        if !self.properties_open {
            return;
        }
        let frame = Frame::NONE.fill(theme::ribbon()).inner_margin(Margin::same(8));
        match self.settings.properties_dock {
            Dock::Left => {
                egui::Panel::left("properties")
                    .frame(frame)
                    .resizable(true)
                    .default_size(280.0)
                    .show(ui, |ui| self.properties_body(ui));
            }
            Dock::Right => {
                egui::Panel::right("properties_right")
                    .frame(frame)
                    .resizable(true)
                    .default_size(280.0)
                    .show(ui, |ui| self.properties_body(ui));
            }
            Dock::Float => {
                let window = egui::Window::new("Properties")
                    .id(Id::unique("properties_float"))
                    .title_bar(false)
                    .movable(false)
                    .resizable(true)
                    .collapsible(false)
                    .default_size([290.0, 520.0])
                    .current_pos(self.properties_pos)
                    .constrain_to(self.dialog_area(ui.ctx()))
                    .frame(frame.stroke(Stroke::new(1.0, theme::tooltip_edge())).corner_radius(3));
                window.show(ui.ctx(), |ui| self.properties_body(ui));
            }
        }
        self.drag_properties(ui.ctx());
    }

    /// Moves the palette while its title is held, and docks it when it's
    /// let go at a side of the drawing area.
    fn drag_properties(&mut self, ctx: &egui::Context) {
        let Some(grab) = self.properties_grab else { return };
        let (pointer, down) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
        let Some(pointer) = pointer else { return };
        let area = self.drawing_rect;
        let side = if pointer.x <= area.left() + DOCK_ZONE {
            Some(Dock::Left)
        } else if pointer.x >= area.right() - DOCK_ZONE {
            Some(Dock::Right)
        } else {
            None
        };
        if down {
            self.properties_pos = pointer - grab;
            ctx.set_cursor_icon(CursorIcon::Grabbing);
            // Where it would dock.
            if let Some(side) = side {
                let strip = match side {
                    Dock::Left => egui::Rect::from_min_size(area.left_top(), vec2(280.0, area.height())),
                    _ => egui::Rect::from_min_max(area.right_top() - vec2(280.0, 0.0), area.right_bottom()),
                };
                let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("dock_hint")));
                painter.rect_filled(strip, 0.0, theme::accent().gamma_multiply(0.25));
            }
            ctx.request_repaint();
            return;
        }
        self.properties_grab = None;
        if let Some(side) = side {
            self.set_properties_dock(ctx, side);
        }
    }

    pub(crate) fn set_properties_dock(&mut self, ctx: &egui::Context, dock: Dock) {
        self.apply_settings(ctx, Settings { properties_dock: dock, ..self.settings.clone() });
    }

    fn properties_body(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Button::new("x").frame(false)).on_hover_text("Close (Cmd+1)").clicked() {
                    self.properties_open = false;
                }
                let dock = self.settings.properties_dock;
                let menu = ui.small_button("Dock").on_hover_text("Dock at the left or right, or float");
                egui::Popup::menu(&menu).show(|ui| {
                    for (label, to) in [("Dock Left", Dock::Left), ("Dock Right", Dock::Right), ("Float", Dock::Float)]
                    {
                        if ui.add_enabled(dock != to, egui::Button::new(label)).clicked() {
                            if to == Dock::Float {
                                self.properties_pos = menu.rect.left_bottom() + vec2(-200.0, 8.0);
                            }
                            self.set_properties_dock(ui.ctx(), to);
                        }
                    }
                });
                if ui
                    .small_button("Quick Select")
                    .on_hover_text("Select objects by type and property (QSELECT)")
                    .clicked()
                {
                    self.open_quick_select();
                }
                // The title is the handle: drag it to move the palette.
                let (rect, title) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::drag());
                ui.painter().text(
                    rect.left_center(),
                    egui::Align2::LEFT_CENTER,
                    "PROPERTIES",
                    egui::FontId::proportional(12.5),
                    theme::text_dim(),
                );
                title.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "PROPERTIES"));
                let title =
                    title.on_hover_cursor(CursorIcon::Grab).on_hover_text("Drag to move; drop at a side to dock");
                if title.drag_started()
                    && let Some(at) = title.interact_pointer_pos()
                {
                    // Docked, it floats from where it was.
                    let corner = if self.settings.properties_dock == Dock::Float {
                        self.properties_pos
                    } else {
                        ui.max_rect().left_top() - vec2(8.0, 8.0)
                    };
                    self.properties_grab = Some(at - corner);
                    if self.settings.properties_dock != Dock::Float {
                        self.properties_pos = corner;
                        self.set_properties_dock(ui.ctx(), Dock::Float);
                    }
                }
            });
        });
        let selected: Vec<Entity> =
            self.engine.selection().iter().filter_map(|&id| self.doc.entity(id).cloned()).collect();
        ui.label(RichText::new(selection_title(&selected)).strong());
        ui.separator();
        egui::ScrollArea::vertical().show(ui, |ui| {
            // Every value as wide as the palette leaves them, so they line up.
            let width = (ui.available_width() - LABEL_WIDTH - 12.0).max(MIN_VALUE_WIDTH);
            section(ui, "General");
            self.general_rows(ui, &selected, width);
            if let [e] = selected.as_slice() {
                section(ui, "Geometry");
                self.geometry_rows(ui, e, width);
                if self.doc.dynamic_values(e.id).is_some() {
                    section(ui, "Custom");
                    self.dynamic_rows(ui, e.id, width);
                }
            }
        });
    }

    fn general_rows(&mut self, ui: &mut Ui, selected: &[Entity], width: f32) {
        egui::Grid::new("props_general").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            // Color, linetype and lineweight: with nothing selected, what new
            // objects get (CECOLOR, CELTYPE, CELWEIGHT), as in AutoCAD.
            let current = self.doc.current_props().clone();
            let none = selected.is_empty();
            label_cell(ui, "Color");
            let common_color = if none { Some(current.color) } else { common(selected.iter().map(|e| e.color)) };
            let text = match common_color {
                Some(Color::ByLayer) => "ByLayer".to_string(),
                Some(Color::ByBlock) => "ByBlock".to_string(),
                Some(Color::Index(i)) => color_name(i),
                None => VARIES.to_string(),
            };
            let mut chosen = None;
            let shown =
                egui::ComboBox::from_id_salt("props_color").width(width).selected_text(text).show_ui(ui, |ui| {
                    if ui.selectable_label(common_color == Some(Color::ByLayer), "ByLayer").clicked() {
                        chosen = Some(Color::ByLayer);
                    }
                    if ui.selectable_label(common_color == Some(Color::ByBlock), "ByBlock").clicked() {
                        chosen = Some(Color::ByBlock);
                    }
                    for &(index, name) in NAMED_COLORS {
                        ui.horizontal(|ui| {
                            swatch(ui, index);
                            if ui.selectable_label(common_color == Some(Color::Index(index)), name).clicked() {
                                chosen = Some(Color::Index(index));
                            }
                        });
                    }
                });
            shown.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Color"));
            match chosen {
                Some(color) if none => self.set_current(CurrentProps { color, ..current.clone() }),
                Some(color) => self.edit(selected.iter().map(|e| e.id), |e| e.color = color),
                None => {}
            }
            ui.end_row();

            // Layer: with nothing selected it sets the current layer, as in AutoCAD.
            label_cell(ui, "Layer");
            let common_layer = if selected.is_empty() {
                Some(self.doc.current_layer().to_string())
            } else {
                common(selected.iter().map(|e| e.layer.clone()))
            };
            let names: Vec<String> = self.doc.layers().iter().map(|l| l.name.clone()).collect();
            let mut chosen = None;
            let shown = egui::ComboBox::from_id_salt("props_layer")
                .width(width)
                .truncate()
                .selected_text(common_layer.clone().unwrap_or_else(|| VARIES.into()))
                .show_ui(ui, |ui| {
                    for name in names {
                        if ui.selectable_label(common_layer.as_deref() == Some(name.as_str()), &name).clicked() {
                            chosen = Some(name);
                        }
                    }
                });
            shown.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Layer"));
            if let Some(layer) = chosen {
                if selected.is_empty() {
                    self.doc.set_current_layer(&layer);
                } else {
                    self.edit(selected.iter().map(|e| e.id), |e| e.layer = layer.clone());
                }
            }
            ui.end_row();

            label_cell(ui, "Linetype");
            let names: Vec<String> = [linetype::BYLAYER, linetype::BYBLOCK]
                .into_iter()
                .map(String::from)
                .chain(self.doc.linetypes().into_iter().map(|l| l.name))
                .collect();
            let common_linetype =
                if none { Some(current.linetype.clone()) } else { common(selected.iter().map(|e| e.linetype.clone())) };
            match linetype_menu(ui, common_linetype.as_deref(), &names, "props_linetype", width, "Linetype") {
                Some(linetype) if none => self.set_current(CurrentProps { linetype, ..current.clone() }),
                Some(linetype) => self.edit(selected.iter().map(|e| e.id), |e| e.linetype = linetype.clone()),
                None => {}
            }
            ui.end_row();

            label_cell(ui, "Lineweight");
            let common_weight =
                if none { Some(current.lineweight) } else { common(selected.iter().map(|e| e.lineweight)) };
            let special = [Lineweight::ByLayer, Lineweight::ByBlock, Lineweight::Default];
            match lineweight_menu(ui, common_weight, &special, "props_lineweight", width, "Lineweight") {
                Some(lineweight) if none => self.set_current(CurrentProps { lineweight, ..current.clone() }),
                Some(lineweight) => self.edit(selected.iter().map(|e| e.id), |e| e.lineweight = lineweight),
                None => {}
            }
            ui.end_row();

            // Transparency: ByLayer, ByBlock, or a percentage.
            label_cell(ui, "Transparency");
            let common_transparency =
                if none { Some(current.transparency) } else { common(selected.iter().map(|e| e.transparency)) };
            let mut chosen = None;
            ui.horizontal(|ui| {
                let shown = common_transparency.map_or(VARIES.to_string(), |t| match t {
                    Transparency::Percent(_) => "Value".to_string(),
                    t => t.label(),
                });
                let r = egui::ComboBox::from_id_salt("props_transparency")
                    .width(width * 0.55)
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        for (t, name) in [(Transparency::ByLayer, "ByLayer"), (Transparency::ByBlock, "ByBlock")] {
                            if ui.selectable_label(common_transparency == Some(t), name).clicked() {
                                chosen = Some(t);
                            }
                        }
                        let value = matches!(common_transparency, Some(Transparency::Percent(_)));
                        if ui.selectable_label(value, "Value").clicked() && !value {
                            chosen = Some(Transparency::Percent(0));
                        }
                    });
                r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Transparency"));
                if let Some(Transparency::Percent(p)) = common_transparency {
                    let mut p = p;
                    let r = ui.add(egui::DragValue::new(&mut p).range(0..=90).speed(0.5));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, "Transparency value"));
                    if r.changed() {
                        chosen = Some(Transparency::Percent(p));
                    }
                }
            });
            match chosen {
                Some(transparency) if none => self.set_current(CurrentProps { transparency, ..current.clone() }),
                Some(transparency) => self.edit(selected.iter().map(|e| e.id), |e| e.transparency = transparency),
                None => {}
            }
            ui.end_row();

            // Annotative: sized for the annotation scale.
            if !none && selected.iter().all(|e| e.geometry.can_be_annotative()) {
                label_cell(ui, "Annotative");
                let common_anno = common(selected.iter().map(|e| e.annotative.is_some()));
                let shown = common_anno.map_or(VARIES, |a| if a { "Yes" } else { "No" });
                let mut chosen = None;
                let r = egui::ComboBox::from_id_salt("props_annotative").width(width).selected_text(shown).show_ui(
                    ui,
                    |ui| {
                        for (v, name) in [(true, "Yes"), (false, "No")] {
                            if ui.selectable_label(common_anno == Some(v), name).clicked() {
                                chosen = Some(v);
                            }
                        }
                    },
                );
                r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Annotative"));
                if let Some(on) = chosen {
                    self.doc.begin("PROPERTIES");
                    for e in selected.iter() {
                        self.doc.set_annotative(e.id, on);
                    }
                    self.doc.commit();
                }
                ui.end_row();
                if let [e] = selected
                    && let Some(a) = &e.annotative
                {
                    label_cell(ui, "Annotative scale");
                    let names: Vec<String> =
                        a.scales.iter().map(|s| oxidraft_model::annoscale::scale_name(*s)).collect();
                    ui.label(names.join(", "));
                    ui.end_row();
                }
            }
        });
    }

    fn geometry_rows(&mut self, ui: &mut Ui, e: &Entity, width: f32) {
        let rows: Vec<(&str, Value)> = match &e.geometry {
            Geometry::Point { position } => {
                vec![("Position X", Value::Number(position.x)), ("Position Y", Value::Number(position.y))]
            }
            Geometry::Line { start, end } => {
                let d = *end - *start;
                vec![
                    ("Start X", Value::Number(start.x)),
                    ("Start Y", Value::Number(start.y)),
                    ("End X", Value::Number(end.x)),
                    ("End Y", Value::Number(end.y)),
                    ("Delta X", Value::Text(fmt(d.x))),
                    ("Delta Y", Value::Text(fmt(d.y))),
                    ("Length", Value::Text(fmt(d.length()))),
                    ("Angle", Value::Text(crate::drawing_units::shown_direction(start.angle_to(*end)))),
                ]
            }
            Geometry::Circle { center, radius } => vec![
                ("Center X", Value::Number(center.x)),
                ("Center Y", Value::Number(center.y)),
                ("Radius", Value::Number(*radius)),
                ("Diameter", Value::Number(radius * 2.0)),
                ("Circumference", Value::Text(fmt(e.geometry.length()))),
                ("Area", Value::Text(fmt(e.geometry.area().unwrap_or(0.0)))),
            ],
            Geometry::Arc { center, radius, start_angle, end_angle } => {
                let arc = ArcSeg::ccw(*center, *radius, *start_angle, *end_angle);
                vec![
                    ("Center X", Value::Number(center.x)),
                    ("Center Y", Value::Number(center.y)),
                    ("Radius", Value::Number(*radius)),
                    ("Start angle", Value::Angle(*start_angle)),
                    ("End angle", Value::Angle(*end_angle)),
                    ("Total angle", Value::Text(oxidraft_model::units::angle(arc.sweep))),
                    ("Arc length", Value::Text(fmt(arc.length()))),
                ]
            }
            Geometry::Polyline { vertices, closed } => {
                let width = match oxidraft_model::constant_width(vertices) {
                    Some(w) => Value::Number(w),
                    None => Value::Text("*VARIES*".into()),
                };
                let mut rows = vec![
                    ("Closed", Value::Text(if *closed { "Yes" } else { "No" }.into())),
                    ("Vertices", Value::Text(vertices.len().to_string())),
                    ("Global width", width),
                    ("Length", Value::Text(fmt(e.geometry.length()))),
                ];
                if let Some(area) = e.geometry.area() {
                    rows.push(("Area", Value::Text(fmt(area))));
                }
                rows
            }
            Geometry::Ellipse(el) => {
                let mut rows = vec![
                    ("Center X", Value::Number(el.center.x)),
                    ("Center Y", Value::Number(el.center.y)),
                    ("Major radius", Value::Number(el.a())),
                    ("Minor radius", Value::Number(el.b())),
                    ("Radius ratio", Value::Text(fmt(el.ratio))),
                ];
                if el.is_full() {
                    rows.push(("Area", Value::Text(fmt(el.area()))));
                } else {
                    rows.push((
                        "Start angle",
                        Value::Text(crate::drawing_units::shown_direction(el.center.angle_to(el.start_point()))),
                    ));
                    rows.push((
                        "End angle",
                        Value::Text(crate::drawing_units::shown_direction(el.center.angle_to(el.end_point()))),
                    ));
                }
                rows.push(("Length", Value::Text(fmt(e.geometry.length()))));
                rows
            }
            Geometry::Spline(sp) => {
                let mut rows = vec![
                    ("Closed", Value::Text(if sp.is_closed() { "Yes" } else { "No" }.into())),
                    ("Degree", Value::Text(sp.degree().to_string())),
                    ("Control vertices", Value::Text(sp.control().len().to_string())),
                    ("Fit points", Value::Text(sp.fit().len().to_string())),
                    ("Length", Value::Text(fmt(e.geometry.length()))),
                ];
                if let Some(area) = e.geometry.area() {
                    rows.push(("Area", Value::Text(fmt(area))));
                }
                rows
            }
            Geometry::Image { image, origin, u, v, clip, adjust } => vec![
                ("Name", Value::Text(image.clone())),
                ("Position X", Value::Number(origin.x)),
                ("Position Y", Value::Number(origin.y)),
                ("Width", Value::Text(fmt(u.length()))),
                ("Height", Value::Text(fmt(v.length()))),
                ("Rotation", Value::Angle(Point::ORIGIN.angle_to(*u))),
                ("Clipped", Value::Text(if clip.len() >= 3 { "Yes" } else { "No" }.into())),
                ("Brightness", Value::Number(f64::from(adjust.brightness))),
                ("Contrast", Value::Number(f64::from(adjust.contrast))),
                ("Fade", Value::Number(f64::from(adjust.fade))),
            ],
            Geometry::Viewport { center, width, height, view_center, view_height, locked, on, .. } => {
                // A locked viewport's scale can't change.
                let ratio = view_height / height.max(1e-12);
                let (standard, custom) = if *locked {
                    (Value::Text(scale_name(ratio).into()), Value::Text(fmt(1.0 / ratio)))
                } else {
                    (Value::Choice(SCALES, scale_name(ratio).into()), Value::Number(1.0 / ratio))
                };
                vec![
                    ("Center X", Value::Number(center.x)),
                    ("Center Y", Value::Number(center.y)),
                    ("Width", Value::Number(*width)),
                    ("Height", Value::Number(*height)),
                    ("On", yes_no(*on)),
                    ("Display locked", yes_no(*locked)),
                    ("Standard scale", standard),
                    ("Custom scale", custom),
                    ("View center X", Value::Text(fmt(view_center.x))),
                    ("View center Y", Value::Text(fmt(view_center.y))),
                ]
            }
            Geometry::Tolerance { position, height, content, .. } => vec![
                ("Text", Value::Edit(content.clone())),
                ("Text height", Value::Number(*height)),
                ("Position X", Value::Number(position.x)),
                ("Position Y", Value::Number(position.y)),
            ],
            Geometry::OrdinateDimension { feature, x_datum, text, scale, .. } => vec![
                ("Measurement", Value::Text(fmt(if *x_datum { feature.x } else { feature.y }))),
                ("Datum", Value::Text(if *x_datum { "X" } else { "Y" }.into())),
                ("Text override", Value::Edit(text.clone().unwrap_or_default())),
                ("Dim scale", Value::Number(*scale)),
            ],
            Geometry::ArcLengthDimension { radius, start_angle, end_angle, text, scale, .. } => vec![
                ("Measurement", Value::Text(fmt(radius * (end_angle - start_angle).rem_euclid(360.0).to_radians()))),
                ("Text override", Value::Edit(text.clone().unwrap_or_default())),
                ("Dim scale", Value::Number(*scale)),
            ],
            Geometry::JoggedDimension { center, point, text, scale, .. } => vec![
                ("Measurement", Value::Text(fmt(center.distance(*point)))),
                ("Text override", Value::Edit(text.clone().unwrap_or_default())),
                ("Dim scale", Value::Number(*scale)),
            ],
            Geometry::AttributeDefinition {
                tag,
                prompt,
                default,
                position,
                height,
                rotation,
                invisible,
                constant,
                ..
            } => vec![
                ("Tag", Value::Edit(tag.clone())),
                ("Prompt", Value::Edit(prompt.clone())),
                ("Default", Value::Edit(default.clone())),
                ("Position X", Value::Number(position.x)),
                ("Position Y", Value::Number(position.y)),
                ("Height", Value::Number(*height)),
                ("Rotation", Value::Angle(*rotation)),
                ("Invisible", yes_no(*invisible)),
                ("Constant", yes_no(*constant)),
            ],
            Geometry::Wipeout { points } => vec![
                ("Vertices", Value::Text(points.len().to_string())),
                ("Area", Value::Text(fmt(hatch::signed_area(points).abs()))),
            ],
            Geometry::Table { position, rotation, widths, heights, text_height, .. } => vec![
                ("Position X", Value::Number(position.x)),
                ("Position Y", Value::Number(position.y)),
                ("Rotation", Value::Angle(*rotation)),
                ("Columns", Value::Text(widths.len().to_string())),
                ("Rows", Value::Text(heights.len().to_string())),
                ("Column width", Value::Number(widths.first().copied().unwrap_or(0.0))),
                ("Row height", Value::Number(heights.get(1).or(heights.first()).copied().unwrap_or(0.0))),
                ("Text height", Value::Number(*text_height)),
                ("Table width", Value::Text(fmt(widths.iter().sum()))),
                ("Table height", Value::Text(fmt(heights.iter().sum()))),
            ],
            Geometry::Xline { base, direction } | Geometry::Ray { base, direction } => vec![
                ("Basepoint X", Value::Number(base.x)),
                ("Basepoint Y", Value::Number(base.y)),
                ("Angle", Value::Angle(Point::ORIGIN.angle_to(*direction))),
            ],
            Geometry::Insert { placement, .. } if e.array.is_some() => {
                let layout = e.array.as_deref().map(|a| &a.layout);
                let mut rows = vec![
                    ("Position X", Value::Number(placement.position.x)),
                    ("Position Y", Value::Number(placement.position.y)),
                    ("Scale", Value::Number(placement.scale)),
                    ("Rotation", Value::Angle(placement.rotation)),
                ];
                match layout {
                    Some(ArrayLayout::Rect { rows: r, columns, row_spacing, column_spacing }) => rows.extend([
                        ("Columns", Value::Number(*columns as f64)),
                        ("Column spacing", Value::Number(*column_spacing)),
                        ("Rows", Value::Number(*r as f64)),
                        ("Row spacing", Value::Number(*row_spacing)),
                    ]),
                    Some(ArrayLayout::Polar { items, fill, rotate, .. }) => rows.extend([
                        ("Items", Value::Number(*items as f64)),
                        ("Fill angle", Value::Number(*fill)),
                        ("Rotate items", yes_no(*rotate)),
                    ]),
                    Some(ArrayLayout::Path { items, align, .. }) => {
                        rows.extend([("Items", Value::Number(*items as f64)), ("Align items", yes_no(*align))]);
                    }
                    None => {}
                }
                rows
            }
            Geometry::Insert { block, placement, attributes, .. } => {
                let mut rows = vec![
                    ("Name", Value::Text(block.clone())),
                    ("Position X", Value::Number(placement.position.x)),
                    ("Position Y", Value::Number(placement.position.y)),
                    ("Scale", Value::Number(placement.scale)),
                    ("Rotation", Value::Angle(placement.rotation)),
                    ("Mirrored", Value::Text(if placement.mirror { "Yes" } else { "No" }.into())),
                ];
                // Attribute values are editable by tag, as in AutoCAD's palette.
                rows.extend(attributes.iter().map(|a| (a.tag.as_str(), Value::Edit(a.value.clone()))));
                rows
            }
            Geometry::Text { position, height, rotation, width, content, look, .. } => vec![
                ("Contents", Value::Edit(content.clone())),
                ("Style", Value::Text(look.style.clone())),
                ("Height", Value::Number(*height)),
                ("Width factor", Value::Number(look.width_factor)),
                ("Obliquing", Value::Number(look.oblique)),
                ("Rotation", Value::Angle(*rotation)),
                ("Width", Value::Number(*width)),
                ("Line space factor", Value::Number(look.line_spacing)),
                // MTEXT's columns: how many (0, none), the gutter between.
                ("Columns", Value::Number(look.columns.as_ref().map_or(0.0, |c| c.count as f64))),
                ("Column gutter", Value::Number(look.columns.as_ref().map_or(0.0, |c| c.gutter))),
                ("Position X", Value::Number(position.x)),
                ("Position Y", Value::Number(position.y)),
            ],
            Geometry::Dimension { p1, p2, rotation, aligned, text, scale, .. } => {
                let value = measurement(*p1, *p2, *rotation, *aligned);
                let mut rows = vec![
                    ("Measurement", Value::Text(e.geometry.in_dim_style(|| format_measurement(value)))),
                    ("Text override", Value::Edit(text.clone().unwrap_or_default())),
                    ("Dim scale", Value::Number(*scale)),
                ];
                if !aligned {
                    rows.push(("Rotation", Value::Angle(*rotation)));
                }
                rows
            }
            Geometry::RadialDimension { center, point, diameter, text, scale, .. } => vec![
                ("Measurement", Value::Text(e.geometry.in_dim_style(|| radial_value(*center, *point, *diameter)))),
                ("Text override", Value::Edit(text.clone().unwrap_or_default())),
                ("Dim scale", Value::Number(*scale)),
            ],
            Geometry::AngularDimension { vertex, p1, p2, text, scale, .. } => vec![
                (
                    "Measurement",
                    Value::Text(e.geometry.in_dim_style(|| format_angle(angular_measurement(*vertex, *p1, *p2)))),
                ),
                ("Text override", Value::Edit(text.clone().unwrap_or_default())),
                ("Dim scale", Value::Number(*scale)),
            ],
            Geometry::Leader { blocks: Some(b), scale, arrow, .. } => {
                let mut rows = vec![
                    ("Source block", Value::Text(b.items.first().map(|i| i.name.clone()).unwrap_or_default())),
                    ("Arrowhead", leader_arrow_value(*arrow)),
                    ("Scale", Value::Number(*scale)),
                ];
                match b.items.as_slice() {
                    [one] => rows.push(("Tag value", Value::Edit(one.value.clone()))),
                    items => rows.push(("Blocks", Value::Text(items.len().to_string()))),
                }
                rows
            }
            Geometry::Leader { content, scale, arrow, .. } => vec![
                ("Contents", Value::Edit(content.clone())),
                ("Arrowhead", leader_arrow_value(*arrow)),
                ("Scale", Value::Number(*scale)),
            ],
            Geometry::Hatch { loops, pattern, scale, angle, .. } => {
                let polys = hatch::polygons(loops);
                let areas: Vec<f64> = polys.iter().map(|p| hatch::signed_area(p).abs()).collect();
                let area = areas.iter().copied().fold(0.0, f64::max) * 2.0 - areas.iter().sum::<f64>();
                let mut rows = vec![
                    ("Pattern", Value::Edit(pattern.name().to_string())),
                    ("Scale", Value::Number(*scale)),
                    ("Angle", Value::Angle(*angle)),
                    ("Area", Value::Text(fmt(area))),
                ];
                if let HatchPattern::Gradient { from, to, .. } = pattern {
                    rows.push(("Gradient color 1", Value::Number(f64::from(*from))));
                    rows.push(("Gradient color 2", Value::Number(f64::from(*to))));
                }
                rows
            }
        };
        egui::Grid::new("props_geometry").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            for (label, value) in rows {
                label_cell(ui, label);
                let changed = match value {
                    Value::Text(t) => {
                        ui.colored_label(theme::text_dim(), t);
                        None
                    }
                    Value::Number(v) => {
                        self.number_field(ui, label, Id::unique(("prop", e.id, label)), v, false, width)
                    }
                    Value::Angle(v) => self.number_field(ui, label, Id::unique(("prop", e.id, label)), v, true, width),
                    Value::Choice(options, current) => {
                        let mut picked = None;
                        let shown = egui::ComboBox::from_id_salt(("prop", e.id, label))
                            .width(width)
                            .selected_text(current.as_str())
                            .show_ui(ui, |ui| {
                                for &o in options {
                                    if ui.selectable_label(o == current, o).clicked() && o != current {
                                        picked = Some(o);
                                    }
                                }
                            });
                        shown.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, label));
                        let yes = picked == Some("Yes");
                        let array = e.array.as_deref().filter(|_| picked.is_some()).and_then(|a| {
                            let mut layout = a.layout.clone();
                            match (&mut layout, label) {
                                (ArrayLayout::Polar { rotate: on, .. }, "Rotate items")
                                | (ArrayLayout::Path { align: on, .. }, "Align items") => *on = yes,
                                _ => return None,
                            }
                            Some(layout)
                        });
                        if let Some(layout) = array {
                            self.doc.begin("PROPERTIES");
                            self.doc.set_array_layout(e.id, layout);
                            self.doc.commit();
                        } else if let Some(g) = picked.and_then(|o| with_text_property(&e.geometry, label, o)) {
                            self.edit([e.id], |x| x.geometry = g.clone());
                        }
                        None
                    }
                    Value::Edit(s) => {
                        if let Some(new) = self.string_field(ui, label, Id::unique(("prop", e.id, label)), &s, width) {
                            match with_text_property(&e.geometry, label, &new) {
                                Some(g) => self.edit([e.id], |x| x.geometry = g.clone()),
                                None => self.engine.log(format!("Invalid value for {label}.")),
                            }
                        }
                        None
                    }
                };
                let array = changed.and_then(|v| with_array_property(&e.array.as_deref()?.layout, label, v));
                if let Some(layout) = array {
                    self.doc.begin("PROPERTIES");
                    self.doc.set_array_layout(e.id, layout);
                    self.doc.commit();
                } else if let Some(v) = changed {
                    let g = with_property(&e.geometry, label, v);
                    match g {
                        Some(g) => self.edit([e.id], |x| x.geometry = g.clone()),
                        None => self.engine.log(format!("Invalid value for {label}.")),
                    }
                }
                ui.end_row();
            }
        });
    }

    /// A dynamic block reference's parameters and visibility state, as
    /// AutoCAD's palette lists them under Custom.
    fn dynamic_rows(&mut self, ui: &mut Ui, id: EntityId, width: f32) {
        let Some(values) = self.doc.dynamic_values(id) else { return };
        let Some(def) = self.doc.dynamic_block(&values.block).cloned() else { return };
        let mut changed = values.clone();
        egui::Grid::new(("dynamic_rows", id)).num_columns(2).spacing([6.0, 4.0]).show(ui, |ui| {
            for p in &def.params {
                // A lookup: its rows, by label.
                if let oxidraft_model::dynamic::Param::Lookup { name, rows, .. } = p {
                    label_cell(ui, name);
                    let now = values.value(name).unwrap_or(0.0) as usize;
                    let shown = rows.get(now).map_or_else(String::new, |r| r.0.clone());
                    let r = egui::ComboBox::from_id_salt(("dyn_lookup", id, name.as_str()))
                        .width(width)
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            for (i, (label, _)) in rows.iter().enumerate() {
                                if ui.selectable_label(i == now, label).clicked() {
                                    changed.values.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
                                    changed.values.push((name.clone(), i as f64));
                                }
                            }
                        });
                    r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, name));
                    ui.end_row();
                    continue;
                }
                for (name, default) in p.properties() {
                    label_cell(ui, &name);
                    let v = values.value(&name).unwrap_or(default);
                    let angle = p.is_angle(&name);
                    let field = Id::unique(("dyn", id, name.as_str()));
                    if let Some(new) = self.number_field(ui, &name, field, v, angle, width) {
                        changed.values.retain(|(n, _)| !n.eq_ignore_ascii_case(&name));
                        changed.values.push((name, new));
                    }
                    ui.end_row();
                }
            }
            if !def.states.is_empty() {
                label_cell(ui, "Visibility");
                let current = values.visibility.clone().unwrap_or_else(|| def.states[0].name.clone());
                let r = egui::ComboBox::from_id_salt(("dyn_vis", id)).width(width).selected_text(&current).show_ui(
                    ui,
                    |ui| {
                        for s in &def.states {
                            if ui.selectable_label(s.name == current, &s.name).clicked() {
                                changed.visibility = Some(s.name.clone());
                            }
                        }
                    },
                );
                r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Visibility"));
                ui.end_row();
            }
        });
        if changed != values {
            self.doc.begin("PROPERTIES");
            self.doc.set_dynamic_values(id, changed);
            self.doc.commit();
        }
    }

    /// An editable number that applies on Enter or when it loses focus.
    fn number_field(&mut self, ui: &mut Ui, label: &str, id: Id, value: f64, angle: bool, width: f32) -> Option<f64> {
        let shown = if angle { format!("{value:.0}") } else { fmt(value) };
        let mut text = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or(shown);
        let response = ui.add(text_field(&mut text, id, width));
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, label));
        self.text_fields.push(id);
        if response.has_focus() {
            ui.data_mut(|d| d.insert_temp(id, text.clone()));
            return None;
        }
        ui.data_mut(|d| d.remove::<String>(id));
        // Esc leaves the field as it was.
        if response.lost_focus() && !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            let v: f64 = text.trim().trim_end_matches('°').parse().ok()?;
            return ((v - value).abs() > 1e-12).then_some(v);
        }
        None
    }

    /// An editable string that applies on Enter or when it loses focus.
    fn string_field(&mut self, ui: &mut Ui, label: &str, id: Id, value: &str, width: f32) -> Option<String> {
        let mut text = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| value.to_string());
        let response = ui.add(text_field(&mut text, id, width));
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, label));
        self.text_fields.push(id);
        if response.has_focus() {
            ui.data_mut(|d| d.insert_temp(id, text.clone()));
            return None;
        }
        ui.data_mut(|d| d.remove::<String>(id));
        let escaped = ui.input(|i| i.key_pressed(egui::Key::Escape));
        (response.lost_focus() && !escaped && text != value).then_some(text)
    }

    /// Applies one undoable edit to several objects.
    /// What new objects get, as one undoable step.
    pub(crate) fn set_current(&mut self, props: CurrentProps) {
        self.doc.begin("Current properties");
        self.doc.set_current_props(props);
        self.doc.commit();
    }

    pub(crate) fn edit(&mut self, ids: impl IntoIterator<Item = EntityId>, f: impl Fn(&mut Entity)) {
        self.doc.begin("PROPERTIES");
        for id in ids {
            self.doc.update(id, &f);
        }
        self.doc.commit();
    }
}

/// An array's layout with one property changed, or `None` if it isn't
/// one of its or the value is invalid.
fn with_array_property(layout: &ArrayLayout, label: &str, v: f64) -> Option<ArrayLayout> {
    let mut layout = layout.clone();
    let count = (v >= 1.0 && v.fract() == 0.0 && v <= MAX_ITEMS as f64).then_some(v as usize);
    match (&mut layout, label) {
        (ArrayLayout::Rect { columns, .. }, "Columns") => *columns = count?,
        (ArrayLayout::Rect { rows, .. }, "Rows") => *rows = count?,
        (ArrayLayout::Rect { column_spacing, .. }, "Column spacing") => *column_spacing = v,
        (ArrayLayout::Rect { row_spacing, .. }, "Row spacing") => *row_spacing = v,
        (ArrayLayout::Polar { items, .. }, "Items") => *items = count.filter(|n| *n >= 2)?,
        (ArrayLayout::Path { items, .. }, "Items") => *items = count?,
        (ArrayLayout::Polar { fill, .. }, "Fill angle") if v != 0.0 && v.abs() <= 360.0 => *fill = v,
        _ => return None,
    }
    (layout.count() <= MAX_ITEMS).then_some(layout)
}

/// The geometry with one property changed, or `None` if the value is invalid.
fn with_property(g: &Geometry, label: &str, v: f64) -> Option<Geometry> {
    let mut g = g.clone();
    match (&mut g, label) {
        (Geometry::Point { position }, "Position X") => position.x = v,
        (Geometry::Point { position }, "Position Y") => position.y = v,
        (Geometry::Line { start, .. }, "Start X") => start.x = v,
        (Geometry::Line { start, .. }, "Start Y") => start.y = v,
        (Geometry::Line { end, .. }, "End X") => end.x = v,
        (Geometry::Line { end, .. }, "End Y") => end.y = v,
        (Geometry::Circle { center, .. } | Geometry::Arc { center, .. }, "Center X") => center.x = v,
        (Geometry::Circle { center, .. } | Geometry::Arc { center, .. }, "Center Y") => center.y = v,
        (Geometry::Circle { radius, .. } | Geometry::Arc { radius, .. }, "Radius") if v > 0.0 => *radius = v,
        (Geometry::Circle { radius, .. }, "Diameter") if v > 0.0 => *radius = v / 2.0,
        (Geometry::Arc { start_angle, .. }, "Start angle") => *start_angle = v.rem_euclid(360.0),
        (Geometry::Arc { end_angle, .. }, "End angle") => *end_angle = v.rem_euclid(360.0),
        (Geometry::Insert { placement, .. }, "Position X") => placement.position = Point::new(v, placement.position.y),
        (Geometry::Insert { placement, .. }, "Position Y") => placement.position = Point::new(placement.position.x, v),
        (Geometry::Insert { placement, .. }, "Scale") if v > 0.0 => placement.scale = v,
        (Geometry::Insert { placement, .. }, "Rotation") => placement.rotation = v.rem_euclid(360.0),
        (Geometry::Text { height, .. }, "Height") if v > 0.0 => *height = v,
        (Geometry::Tolerance { height, .. }, "Text height") if v > 0.0 => *height = v,
        (Geometry::Tolerance { position, .. }, "Position X") => position.x = v,
        (Geometry::Tolerance { position, .. }, "Position Y") => position.y = v,
        (Geometry::Text { rotation, .. }, "Rotation") => *rotation = v.rem_euclid(360.0),
        (Geometry::Text { width, .. }, "Width") if v >= 0.0 => *width = v,
        (Geometry::Text { look, .. }, "Width factor") if v > 0.0 => look.width_factor = v,
        (Geometry::Text { look, .. }, "Obliquing") if v.abs() <= 85.0 => look.oblique = v,
        (Geometry::Text { look, .. }, "Line space factor") if (0.25..=4.0).contains(&v) => look.line_spacing = v,
        (Geometry::Text { look, width, .. }, "Columns") if (0.0..=100.0).contains(&v) => {
            let n = v.round() as usize;
            look.columns = (n > 1).then(|| oxidraft_model::annotation::Columns {
                count: n,
                width: if *width > 0.0 { *width } else { 50.0 },
                gutter: look.columns.as_ref().map_or(5.0, |c| c.gutter),
                heights: Vec::new(),
            });
        }
        (Geometry::Text { look, .. }, "Column gutter") if v >= 0.0 => {
            if let Some(c) = &mut look.columns {
                c.gutter = v;
            }
        }
        (Geometry::Text { position, .. }, "Position X") => position.x = v,
        (Geometry::Text { position, .. }, "Position Y") => position.y = v,
        (
            Geometry::Dimension { scale, .. }
            | Geometry::RadialDimension { scale, .. }
            | Geometry::AngularDimension { scale, .. }
            | Geometry::OrdinateDimension { scale, .. }
            | Geometry::ArcLengthDimension { scale, .. }
            | Geometry::JoggedDimension { scale, .. },
            "Dim scale",
        ) if v > 0.0 => *scale = v,
        (Geometry::Dimension { rotation, .. }, "Rotation") => *rotation = v.rem_euclid(360.0),
        (Geometry::Leader { scale, .. } | Geometry::Hatch { scale, .. }, "Scale") if v > 0.0 => *scale = v,
        (Geometry::Hatch { pattern: HatchPattern::Gradient { from, .. }, .. }, "Gradient color 1")
            if (1.0..=255.0).contains(&v) =>
        {
            *from = v as u8;
        }
        (Geometry::Hatch { pattern: HatchPattern::Gradient { to, .. }, .. }, "Gradient color 2")
            if (1.0..=255.0).contains(&v) =>
        {
            *to = v as u8;
        }
        (Geometry::Hatch { angle, .. }, "Angle") => *angle = v.rem_euclid(360.0),
        (Geometry::Polyline { vertices, .. }, "Global width") if v >= 0.0 => {
            vertices.iter_mut().for_each(|x| *x = x.with_widths(v, v));
        }
        (Geometry::Ellipse(e), "Center X") => e.center.x = v,
        (Geometry::Ellipse(e), "Center Y") => e.center.y = v,
        (Geometry::Ellipse(e), "Major radius") if v > 0.0 => *e = e.with_axes(v, e.b()),
        (Geometry::Ellipse(e), "Minor radius") if v > 0.0 => *e = e.with_axes(e.a(), v),
        (Geometry::Image { origin, .. }, "Position X" | "Position Y") => {
            let o = *origin;
            let to = if label == "Position X" { Point::new(v, o.y) } else { Point::new(o.x, v) };
            return Some(g.translated(to - o));
        }
        (Geometry::Image { adjust, .. }, "Brightness" | "Contrast" | "Fade") if (0.0..=100.0).contains(&v) => {
            let v = v.round() as u8;
            match label {
                "Brightness" => adjust.brightness = v,
                "Contrast" => adjust.contrast = v,
                _ => adjust.fade = v,
            }
        }
        (Geometry::Image { origin, u, .. }, "Rotation") => {
            let (o, turn) = (*origin, v - Point::ORIGIN.angle_to(*u));
            return Some(g.rotated(o, turn));
        }
        (Geometry::Viewport { center, .. }, "Center X" | "Center Y") => {
            let c = *center;
            let to = if label == "Center X" { Point::new(v, c.y) } else { Point::new(c.x, v) };
            return Some(g.translated(to - c));
        }
        (Geometry::Viewport { center, height, .. }, "Width") if v > 0.0 => {
            let (c, h) = (*center, *height);
            return Some(g.reframed(c, v, h));
        }
        (Geometry::Viewport { center, width, .. }, "Height") if v > 0.0 => {
            let (c, w) = (*center, *width);
            return Some(g.reframed(c, w, v));
        }
        (Geometry::Viewport { height, view_height, locked: false, .. }, "Custom scale") if v > 0.0 => {
            *view_height = *height / v;
        }
        (Geometry::AttributeDefinition { position, .. }, "Position X") => position.x = v,
        (Geometry::AttributeDefinition { position, .. }, "Position Y") => position.y = v,
        (Geometry::AttributeDefinition { height, .. }, "Height") if v > 0.0 => *height = v,
        (Geometry::AttributeDefinition { rotation, .. }, "Rotation") => *rotation = v.rem_euclid(360.0),
        (Geometry::Table { position, .. }, "Position X") => position.x = v,
        (Geometry::Table { position, .. }, "Position Y") => position.y = v,
        (Geometry::Table { rotation, .. }, "Rotation") => *rotation = v.rem_euclid(360.0),
        // Every column and row, as the table style's sizes would.
        (Geometry::Table { widths, .. }, "Column width") if v > 0.0 => widths.iter_mut().for_each(|w| *w = v),
        (Geometry::Table { heights, .. }, "Row height") if v > 0.0 => heights.iter_mut().for_each(|h| *h = v),
        (Geometry::Table { text_height, .. }, "Text height") if v > 0.0 => *text_height = v,
        (Geometry::Xline { base, .. } | Geometry::Ray { base, .. }, "Basepoint X") => base.x = v,
        (Geometry::Xline { base, .. } | Geometry::Ray { base, .. }, "Basepoint Y") => base.y = v,
        (Geometry::Xline { direction, .. } | Geometry::Ray { direction, .. }, "Angle") => {
            *direction = Point::ORIGIN.polar(direction.length().max(1.0), v);
        }
        _ => return None,
    }
    Some(g)
}

/// The geometry with one text property changed, or `None` if it's invalid.
fn with_text_property(g: &Geometry, label: &str, s: &str) -> Option<Geometry> {
    let mut g = g.clone();
    if let Geometry::Insert { attributes, .. } = &mut g {
        let a = attributes.iter_mut().find(|a| a.tag == label)?;
        a.value = s.to_string();
        return Some(g);
    }
    match (&mut g, label) {
        (Geometry::Text { content, .. } | Geometry::Leader { content, .. }, "Contents") => *content = s.to_string(),
        (Geometry::Leader { arrow, .. }, "Arrowhead") => {
            *arrow = LeaderArrow::ALL.into_iter().find(|a| a.name() == s);
        }
        (Geometry::Leader { blocks: Some(b), .. }, "Tag value") if b.items.len() == 1 => {
            b.items[0].value = s.to_string();
        }
        (Geometry::Tolerance { content, .. }, "Text") => *content = s.to_string(),
        (
            Geometry::Dimension { text, .. }
            | Geometry::RadialDimension { text, .. }
            | Geometry::AngularDimension { text, .. }
            | Geometry::OrdinateDimension { text, .. }
            | Geometry::ArcLengthDimension { text, .. }
            | Geometry::JoggedDimension { text, .. },
            "Text override",
        ) => {
            *text = Some(s.to_string()).filter(|t| !t.is_empty());
        }
        // A gradient keeps its colors when its kind changes.
        (Geometry::Hatch { pattern, .. }, "Pattern") => {
            let colors = match *pattern {
                HatchPattern::Gradient { from, to, .. } => Some((from, to)),
                _ => None,
            };
            *pattern = match (HatchPattern::from_name(s)?, colors) {
                (HatchPattern::Gradient { kind, .. }, Some((from, to))) => HatchPattern::Gradient { kind, from, to },
                (p, _) => p,
            };
        }
        (Geometry::Viewport { on, .. }, "On") => *on = s == "Yes",
        (Geometry::AttributeDefinition { tag, .. }, "Tag") if !s.trim().is_empty() && !s.contains(' ') => {
            *tag = s.trim().to_uppercase();
        }
        (Geometry::AttributeDefinition { prompt, .. }, "Prompt") => *prompt = s.to_string(),
        (Geometry::AttributeDefinition { default, .. }, "Default") => *default = s.to_string(),
        (Geometry::AttributeDefinition { invisible, .. }, "Invisible") => *invisible = s == "Yes",
        (Geometry::AttributeDefinition { constant, .. }, "Constant") => *constant = s == "Yes",
        (Geometry::Viewport { locked, .. }, "Display locked") => *locked = s == "Yes",
        (Geometry::Viewport { height, view_height, locked: false, .. }, "Standard scale") => {
            *view_height = *height * scale_ratio(s)?;
        }
        _ => return None,
    }
    Some(g)
}

/// "No selection", "Line (1)", or "All (3)" for mixed types.
fn selection_title(selected: &[Entity]) -> String {
    let name = |e: &Entity| match e.array.as_deref() {
        Some(a) => match a.layout {
            ArrayLayout::Rect { .. } => "Array (Rectangular)",
            ArrayLayout::Polar { .. } => "Array (Polar)",
            ArrayLayout::Path { .. } => "Array (Path)",
        },
        None => e.geometry.name(),
    };
    match common(selected.iter().map(name)) {
        _ if selected.is_empty() => "No selection".into(),
        Some(name) => format!("{name} ({})", selected.len()),
        None => format!("All ({})", selected.len()),
    }
}

/// The value all items share, or `None` if they differ (or there are none).
pub(crate) fn common<T: PartialEq>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let first = items.next()?;
    items.all(|x| x == first).then_some(first)
}

/// A property's name, as wide as every other (a long one cut short).
fn label_cell(ui: &mut Ui, text: &str) {
    ui.allocate_ui_with_layout(vec2(LABEL_WIDTH, 20.0), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_width(LABEL_WIDTH);
        ui.add(egui::Label::new(text).truncate());
    });
}

/// A text field `width` wide overall, like the dropdowns beside it.
fn text_field<'a>(text: &'a mut String, id: Id, width: f32) -> egui::TextEdit<'a> {
    egui::TextEdit::singleline(text).id(id).margin(egui::Margin::symmetric(4, 2)).desired_width(width)
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(title).strong().color(theme::accent()));
    ui.add_space(2.0);
}

fn fmt(v: f64) -> String {
    format!("{v:.4}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_line_and_circle_properties() {
        let line = Geometry::Line { start: Point::ORIGIN, end: Point::new(1.0, 1.0) };
        assert_eq!(
            with_property(&line, "End X", 5.0),
            Some(Geometry::Line { start: Point::ORIGIN, end: Point::new(5.0, 1.0) })
        );
        let circle = Geometry::Circle { center: Point::ORIGIN, radius: 1.0 };
        assert_eq!(
            with_property(&circle, "Diameter", 6.0),
            Some(Geometry::Circle { center: Point::ORIGIN, radius: 3.0 })
        );
        assert_eq!(with_property(&circle, "Radius", -1.0), None);
        assert_eq!(with_property(&circle, "End X", 1.0), None);
    }

    #[test]
    fn edits_annotation_properties() {
        let hatch = Geometry::Hatch {
            origin: Default::default(),
            loops: Vec::new(),
            pattern: HatchPattern::Ansi31,
            scale: 1.0,
            angle: 0.0,
        };
        assert!(matches!(
            with_text_property(&hatch, "Pattern", "solid"),
            Some(Geometry::Hatch { pattern: HatchPattern::Solid, .. })
        ));
        assert_eq!(with_text_property(&hatch, "Pattern", "nope"), None);
        let dim = Geometry::Dimension {
            extra: Default::default(),
            p1: Point::ORIGIN,
            p2: Point::new(1.0, 0.0),
            line: Point::new(0.0, 1.0),
            rotation: 0.0,
            aligned: false,
            text: Some("X".into()),
            scale: 1.0,
        };
        assert!(matches!(with_text_property(&dim, "Text override", ""), Some(Geometry::Dimension { text: None, .. })));
        let leader = Geometry::Leader {
            points: vec![Point::ORIGIN, Point::new(5.0, 5.0)],
            content: String::new(),
            scale: 1.0,
            more: Vec::new(),
            blocks: None,
            arrow: None,
        };
        let dot = with_text_property(&leader, "Arrowhead", "Dot").unwrap();
        assert!(matches!(dot, Geometry::Leader { arrow: Some(LeaderArrow::Dot), .. }));
        assert_eq!(with_text_property(&dot, "Arrowhead", LEADER_ARROWS[0]), Some(leader));
    }

    #[test]
    fn edits_viewport_properties() {
        let vp = Geometry::Viewport {
            center: Point::new(100.0, 50.0),
            width: 200.0,
            height: 100.0,
            view_center: Point::new(1000.0, 500.0),
            view_height: 5000.0,
            twist: 0.0,
            frozen: Vec::new(),
            locked: false,
            on: true,
            clip: Vec::new(),
        };
        let get = |g: Option<Geometry>| match g {
            Some(Geometry::Viewport { center, width, height, view_center, view_height, locked, on, .. }) => {
                (center, width, height, view_center, view_height, locked, on)
            }
            g => panic!("{g:?}"),
        };
        assert_eq!(scale_name(50.0), "1:50");
        assert_eq!(scale_name(33.0), "Custom");
        // A standard scale keeps the view's center.
        let (_, _, _, c, h, ..) = get(with_text_property(&vp, "Standard scale", "1:100"));
        assert_eq!((c, h), (Point::new(1000.0, 500.0), 10_000.0));
        assert_eq!(get(with_property(&vp, "Custom scale", 0.1)).4, 1000.0);
        // Wider: more shows at the same scale.
        let (_, w, _, c, h, ..) = get(with_property(&vp, "Width", 300.0));
        assert_eq!((w, c, h), (300.0, Point::new(1000.0, 500.0), 5000.0));
        let (_, _, ht, _, h, ..) = get(with_property(&vp, "Height", 50.0));
        assert_eq!((ht, h), (50.0, 2500.0));
        // Locked: the scale stays.
        let locked = with_text_property(&vp, "Display locked", "Yes").unwrap();
        assert!(get(Some(locked.clone())).5);
        assert_eq!(with_text_property(&locked, "Standard scale", "1:100"), None);
        assert!(!get(with_text_property(&vp, "On", "No")).6);
    }

    #[test]
    fn titles_and_common_values() {
        assert_eq!(selection_title(&[]), "No selection");
        assert_eq!(common([1, 1, 1].into_iter()), Some(1));
        assert_eq!(common([1, 2].into_iter()), None);
    }
}
