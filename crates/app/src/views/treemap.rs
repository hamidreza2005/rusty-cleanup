use super::{apart, item_menu, on_screen, size};
use crate::app::{Action, Scanned};
use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use rusty_cleanup_core::marks::Marks;
use rusty_cleanup_core::treemap::{self, HEADER, Tile, TileKind};
use rusty_cleanup_core::{NodeId, Tree};

/// Colour-blind-checked order. The biggest eight folders get a hue, the rest
/// are grey rather than reusing one.
const LIGHT: [u32; 8] = [0x257de0, 0xf47230, 0x00b894, 0xf2a600, 0xee7fac, 0x008a17, 0x6a4ce2, 0xec4647];
const DARK: [u32; 8] = [0x338ced, 0xe76624, 0x00a888, 0xd28e05, 0xe24d8b, 0x0aac23, 0x9887ef, 0xeb6263];

pub struct TreemapView {
    pub root: NodeId,
    tiles: Vec<Tile>,
    built: Option<(NodeId, u64, Rect)>,
}

impl Default for TreemapView {
    fn default() -> Self {
        TreemapView { root: Tree::ROOT, tiles: Vec::new(), built: None }
    }
}

impl TreemapView {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        data: &Scanned,
        marks: &Marks,
        selected: Option<NodeId>,
        actions: &mut Vec<Action>,
    ) {
        let tree = &data.tree;
        while tree.node(self.root).is_removed() {
            self.root = tree.parent(self.root).unwrap_or(Tree::ROOT);
        }
        self.breadcrumb(ui, tree, actions);

        let (area, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
        let key = (self.root, data.version, area);
        if self.built != Some(key) {
            let r = treemap::Rect::new(area.min.x, area.min.y, area.width(), area.height());
            self.tiles = treemap::layout(tree, self.root, r);
            self.built = Some(key);
        }
        if self.tiles.is_empty() {
            ui.painter().text(area.center(), Align2::CENTER_CENTER, "Nothing here", FontId::proportional(14.0), ui.visuals().weak_text_color());
            return;
        }

        let painter = ui.painter_at(area);
        let surface = ui.visuals().panel_fill;
        let dark = ui.visuals().dark_mode;
        for tile in &self.tiles {
            let rect = to_egui(tile.rect).shrink(1.0);
            let fill = color(tile, dark, surface);
            painter.rect_filled(rect, 3.0, fill);
            let label = match tile.kind {
                TileKind::Folder { header, .. } => header,
                TileKind::File => rect.width() > 48.0 && rect.height() > 16.0,
                TileKind::Rest => false,
            };
            if label {
                let clip = rect.shrink2(vec2(3.0, 0.0));
                let ink = if luminance(fill) > 0.36 { Color32::from_gray(0x19) } else { Color32::from_gray(0xf4) };
                let mut text = tree.name(tile.node).to_string();
                if rect.width() > 150.0 {
                    text = format!("{}  {}", apart(text), size(tree.node(tile.node).alloc));
                }
                let at = pos2(clip.min.x, rect.min.y + HEADER / 2.0);
                let text = on_screen(ui, egui::RichText::new(text).font(FontId::proportional(11.0)).color(ink));
                let galley = text.into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, FontId::proportional(11.0));
                let corner = Align2::LEFT_CENTER.anchor_size(at, galley.size()).min;
                painter.with_clip_rect(clip).galley(corner, galley, ink);
            }
            if tile.kind != TileKind::Rest && marks.contains(tile.node) {
                painter.rect(rect, 3.0, Color32::from_black_alpha(90), Stroke::new(2.0, crate::theme::palette(ui).danger), StrokeKind::Inside);
            }
        }
        if let Some(t) = self.tiles.iter().find(|t| Some(t.node) == selected && t.kind != TileKind::Rest) {
            let stroke = Stroke::new(3.0, ui.visuals().strong_text_color());
            painter.rect_stroke(to_egui(t.rect), 2.0, stroke, StrokeKind::Inside);
        }

        // The last tile containing the pointer is the innermost one.
        let under = |p: egui::Pos2| self.tiles.iter().rev().find(|t| t.rect.contains(p.x, p.y)).copied();
        if let Some(tile) = response.hover_pos().and_then(under) {
            painter.rect_stroke(to_egui(tile.rect), 2.0, Stroke::new(1.5, ui.visuals().text_color()), StrokeKind::Inside);
            let node = tree.node(tile.node);
            let path = tree.path(tile.node).display().to_string();
            response.clone().on_hover_ui_at_pointer(|ui| {
                if tile.kind == TileKind::Rest {
                    ui.strong("Items too small to draw");
                    let text = on_screen(ui, format!("in {path}"));
                    ui.label(text);
                } else {
                    ui.strong(size(node.alloc));
                    let path = on_screen(ui, path);
                    ui.label(path);
                    if node.is_dir() {
                        ui.weak("Double-click to zoom in");
                    }
                }
            });
            if response.double_clicked() {
                let folder = if node.is_dir() { Some(tile.node) } else { tree.parent(tile.node) };
                actions.extend(folder.map(Action::Zoom));
            } else if response.clicked() {
                actions.push(Action::Select(tile.node));
            }
        }
        if response.secondary_clicked()
            && let Some(tile) = response.interact_pointer_pos().and_then(under)
        {
            actions.push(Action::Select(tile.node));
        }
        if let Some(id) = selected.filter(|&s| !tree.node(s).is_removed()) {
            item_menu(&response, data, id, true, actions);
        }
    }

    fn breadcrumb(&self, ui: &mut Ui, tree: &Tree, actions: &mut Vec<Action>) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let mut trail: Vec<NodeId> = tree.ancestors(self.root).collect();
            trail.reverse();
            for id in trail {
                let name = if id == Tree::ROOT { tree.root_path().display().to_string() } else { tree.name(id).into() };
                let name = on_screen(ui, name);
                if ui.link(name).on_hover_text("Zoom out to here").clicked() {
                    actions.push(Action::Zoom(id));
                }
                ui.weak("›");
            }
            let name = if self.root == Tree::ROOT { tree.root_path().display().to_string() } else { tree.name(self.root).into() };
            let name = on_screen(ui, name);
            ui.label(name);
        });
    }
}

fn to_egui(r: treemap::Rect) -> Rect {
    Rect::from_min_size(pos2(r.x, r.y), vec2(r.w, r.h))
}

/// Folders are a pale version of their top-level folder's colour, so the
/// files inside stand out against them.
fn color(tile: &Tile, dark: bool, surface: Color32) -> Color32 {
    let hue = match (if dark { DARK } else { LIGHT }).get(tile.branch as usize) {
        Some(&c) => Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8),
        None => Color32::from_gray(if dark { 0x80 } else { 0x90 }),
    };
    let strength = match tile.kind {
        TileKind::File => 0.85,
        TileKind::Rest => 0.5,
        TileKind::Folder { open: false, .. } => 0.65,
        TileKind::Folder { open: true, .. } => 0.22 + 0.05 * f32::from(tile.depth.min(5)),
    };
    surface.lerp_to_gamma(hue, strength)
}

fn luminance(c: Color32) -> f32 {
    let [r, g, b, _] = egui::Rgba::from(c).to_array();
    0.2126 * r + 0.7152 * g + 0.0722 * b
}
