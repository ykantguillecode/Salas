//! Visor de árboles filogenéticos (rectangular y radial) con exportación a
//! Newick, SVG y PNG.

use std::f32::consts::TAU;

use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Shape, Stroke, epaint::ClippedShape, pos2, vec2,
};

use crate::analysis::phylo::newick::to_newick;
use crate::analysis::phylo::tree::Tree;
use crate::ui::theme::{palette, spacing};

const ROW: f32 = 16.0;
const MARGIN: f32 = 16.0;
const MAX_LABEL: f32 = 260.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TreeLayout {
    Rectangular,
    Radial,
}

pub struct TreeState {
    pub tree: Tree,
    pub title: String,
    /// De dónde salió: método, modelo, réplicas. Se dibuja en la cabecera.
    pub provenance: String,
    layout: TreeLayout,
    show_lengths: bool,
    show_support: bool,
    zoom: f32,
    selected: Option<usize>,
    status: Option<String>,
    error: Option<String>,
}

impl TreeState {
    pub fn new(tree: Tree, title: String, provenance: String) -> Self {
        Self {
            tree,
            title,
            provenance,
            layout: TreeLayout::Rectangular,
            show_lengths: false,
            show_support: true,
            zoom: 1.0,
            selected: None,
            status: None,
            error: None,
        }
    }

    fn newick(&self) -> String {
        // La procedencia viaja como comentario: un árbol guía no pierde el aviso.
        format!(
            "[{}]\n{}",
            self.provenance.replace(['[', ']'], ""),
            to_newick(&self.tree)
        )
    }

    fn summary(&self) -> String {
        let leaves = self.tree.leaves().len();
        let mut text = trn!(
            leaves,
            "Phylogenetic tree, {} leaf",
            "Phylogenetic tree, {} leaves",
            "Árbol filogenético, {} hoja",
            "Árbol filogenético, {} hojas",
            leaves
        );
        if let Some(selected) = self.selected {
            let names: Vec<&str> = clade(&self.tree, selected)
                .into_iter()
                .filter(|&node| self.tree.nodes[node].children.is_empty())
                .filter_map(|node| self.tree.nodes[node].name.as_deref())
                .collect();
            text += &trf!(
                "; selected clade: {}",
                "; clado seleccionado: {}",
                names.join(", ")
            );
        }
        text
    }
}

/// `root` y todos sus descendientes, cada padre antes que sus hijos.
fn clade(tree: &Tree, root: usize) -> Vec<usize> {
    let mut order = Vec::new();
    let mut stack = vec![root];
    while let Some(index) = stack.pop() {
        order.push(index);
        stack.extend(tree.nodes[index].children.iter().rev());
    }
    order
}

/// Distancia de cada nodo a la raíz en 0..=1. Sin longitudes, cladograma con
/// las hojas alineadas. Las longitudes negativas de NJ se dibujan como 0.
fn unit_depths(tree: &Tree) -> Vec<f32> {
    let order = clade(tree, tree.root);
    let mut depths = vec![0.0_f64; tree.nodes.len()];
    for &index in &order {
        if let Some(parent) = tree.nodes[index].parent {
            depths[index] = depths[parent] + tree.nodes[index].length.unwrap_or(0.0).max(0.0);
        }
    }
    let mut max = depths.iter().copied().fold(0.0, f64::max);
    if max <= 0.0 {
        let mut heights = vec![0.0_f64; tree.nodes.len()];
        for &index in order.iter().rev() {
            if let Some(parent) = tree.nodes[index].parent {
                heights[parent] = heights[parent].max(heights[index] + 1.0);
            }
        }
        max = heights[tree.root].max(1.0);
        depths = heights.iter().map(|height| max - height).collect();
    }
    depths.iter().map(|depth| (depth / max) as f32).collect()
}

/// Fila (o turno angular) de cada nodo: las hojas 0, 1, 2…; los internos, a
/// medio camino entre su primer y su último hijo.
fn leaf_slots(tree: &Tree) -> Vec<f32> {
    let mut slots = vec![0.0; tree.nodes.len()];
    for (row, leaf) in tree.leaves().into_iter().enumerate() {
        slots[leaf] = row as f32;
    }
    for &index in clade(tree, tree.root).iter().rev() {
        let children = &tree.nodes[index].children;
        if let (Some(&first), Some(&last)) = (children.first(), children.last()) {
            slots[index] = (slots[first] + slots[last]) / 2.0;
        }
    }
    slots
}

/// Posiciones de los nodos en un rectángulo unitario; pura y testeable sin egui.
pub(crate) fn layout_rectangular(tree: &Tree) -> Vec<Pos2> {
    let last = tree.leaves().len().saturating_sub(1);
    unit_depths(tree)
        .into_iter()
        .zip(leaf_slots(tree))
        .map(|(x, slot)| {
            let y = if last == 0 { 0.5 } else { slot / last as f32 };
            pos2(x, y)
        })
        .collect()
}

pub(crate) fn layout_radial(tree: &Tree) -> Vec<Pos2> {
    let count = tree.leaves().len().max(1) as f32;
    unit_depths(tree)
        .into_iter()
        .zip(leaf_slots(tree))
        .map(|(depth, slot)| {
            let angle = TAU * slot / count;
            pos2(0.5, 0.5) + 0.5 * depth * vec2(angle.cos(), angle.sin())
        })
        .collect()
}

struct Colors {
    line: Color32,
    text: Color32,
    muted: Color32,
    accent: Color32,
}

/// Todo el dibujo como formas: sirve para la pantalla y para el SVG. Devuelve
/// también la posición de cada nodo.
fn drawing(
    painter: &egui::Painter,
    rect: Rect,
    state: &TreeState,
    label_width: f32,
    colors: &Colors,
) -> (Vec<Shape>, Vec<Pos2>) {
    let tree = &state.tree;
    let radial = state.layout == TreeLayout::Radial;
    let (unit, area) = if radial {
        let side = (rect.width().min(rect.height()) - 2.0 * (label_width + MARGIN)).max(40.0);
        (
            layout_radial(tree),
            Rect::from_center_size(rect.center(), vec2(side, side)),
        )
    } else {
        let mut area = rect.shrink(MARGIN);
        area.max.x = (area.max.x - label_width).max(area.min.x + 40.0);
        (layout_rectangular(tree), area)
    };
    let points: Vec<Pos2> = unit
        .iter()
        .map(|p| area.min + p.to_vec2() * area.size())
        .collect();

    let mut highlighted = vec![false; tree.nodes.len()];
    for node in state.selected.map_or(Vec::new(), |node| clade(tree, node)) {
        highlighted[node] = true;
    }

    let mut shapes = Vec::new();
    let text =
        |shapes: &mut Vec<Shape>, at: Pos2, anchor: Align2, label: String, size, color: Color32| {
            let galley = painter.layout_no_wrap(label, FontId::proportional(size), color);
            let corner = anchor.anchor_size(at, galley.size()).min;
            shapes.push(egui::epaint::TextShape::new(corner, galley, color).into());
        };

    for (index, node) in tree.nodes.iter().enumerate() {
        let at = points[index];
        if let Some(parent) = node.parent {
            let from = points[parent];
            let stroke = if highlighted[parent] {
                Stroke::new(2.5, colors.accent)
            } else {
                Stroke::new(1.0, colors.line)
            };
            let elbow = if radial { from } else { pos2(from.x, at.y) };
            if !radial {
                shapes.push(Shape::line_segment([from, elbow], stroke));
            }
            shapes.push(Shape::line_segment([elbow, at], stroke));
            if state.show_lengths
                && let Some(length) = node.length
            {
                text(
                    &mut shapes,
                    elbow.lerp(at, 0.5),
                    Align2::CENTER_TOP,
                    format!("{length:.4}"),
                    9.0,
                    colors.muted,
                );
            }
        }
        if node.children.is_empty() {
            let left = radial && at.x < area.center().x;
            let (offset, anchor) = if left {
                (-5.0, Align2::RIGHT_CENTER)
            } else {
                (5.0, Align2::LEFT_CENTER)
            };
            let color = if highlighted[index] {
                colors.accent
            } else {
                colors.text
            };
            let name = node.name.clone().unwrap_or_default();
            text(
                &mut shapes,
                at + vec2(offset, 0.0),
                anchor,
                name,
                12.0,
                color,
            );
        } else {
            if state.selected == Some(index) {
                shapes.push(Shape::circle_filled(at, 4.0, colors.accent));
            }
            if state.show_support
                && let Some(support) = node.support
            {
                text(
                    &mut shapes,
                    at + vec2(-2.0, -1.0),
                    Align2::RIGHT_BOTTOM,
                    format!("{support:.0}"),
                    10.0,
                    colors.muted,
                );
            }
        }
    }
    (shapes, points)
}

fn label_width(painter: &egui::Painter, tree: &Tree) -> f32 {
    tree.leaf_names()
        .into_iter()
        .map(|name| {
            painter
                .layout_no_wrap(name.to_owned(), FontId::proportional(12.0), Color32::BLACK)
                .size()
                .x
        })
        .fold(0.0, f32::max)
        .min(MAX_LABEL)
}

fn png_message(
    path: &std::path::Path,
    written: Option<Result<(), image::ImageError>>,
) -> Result<String, String> {
    match written {
        Some(Ok(())) => Ok(trf!(
            "Tree saved to {}",
            "Árbol guardado en {}",
            path.display()
        )),
        Some(Err(error)) => Err(trf!(
            "Could not save the tree: {error}",
            "No se pudo guardar el árbol: {error}"
        )),
        None => Err(tr!(
            "The tree view must be fully on screen to save it. Enlarge the window and try again.",
            "La vista del árbol tiene que verse entera para guardarla. Amplía la ventana y vuelve a intentarlo."
        )
        .to_owned()),
    }
}

fn export(state: &mut TreeState, extension: &str, filter: &str, contents: String) {
    crate::ui::alignment_results_page::export_text(
        tr!("Export tree", "Exportar árbol"),
        &state.title,
        "tree",
        extension,
        filter,
        &[extension],
        &contents,
        &mut state.status,
        &mut state.error,
    );
}

/// `true` para cerrar la pestaña.
pub fn show(ui: &mut egui::Ui, state: &mut TreeState) -> bool {
    let p = palette(ui);
    let mut close = false;
    let (mut newick, mut svg, mut png) = (false, false, false);

    ui.horizontal_wrapped(|ui| {
        ui.strong(&state.title);
        ui.separator();
        ui.selectable_value(
            &mut state.layout,
            TreeLayout::Rectangular,
            tr!("Rectangular", "Rectangular"),
        );
        ui.selectable_value(
            &mut state.layout,
            TreeLayout::Radial,
            tr!("Radial", "Radial"),
        );
        ui.separator();
        ui.checkbox(&mut state.show_lengths, tr!("Lengths", "Longitudes"));
        ui.checkbox(&mut state.show_support, tr!("Support", "Soporte"));
        ui.add(egui::Slider::new(&mut state.zoom, 0.5..=8.0).text(tr!("Zoom", "Zoom")));
        ui.separator();
        newick = ui
            .button(tr!("Export Newick…", "Exportar Newick…"))
            .clicked();
        svg = ui.button(tr!("Export SVG…", "Exportar SVG…")).clicked();
        png = ui.button(tr!("Save PNG…", "Guardar PNG…")).clicked();
        close = ui.button(tr!("Close", "Cerrar")).clicked();
    });
    ui.weak(&state.provenance);
    if let Some(error) = &state.error {
        ui.colored_label(p.danger, error);
    } else if let Some(status) = &state.status {
        ui.weak(status);
    }
    ui.add_space(spacing::SP_XS);

    let labels = label_width(ui.painter(), &state.tree);
    let rows = state.tree.leaves().len() as f32;
    let available = ui.available_size();
    let size = match state.layout {
        TreeLayout::Rectangular => vec2(available.x, available.y.max(rows * ROW + 2.0 * MARGIN)),
        TreeLayout::Radial => {
            let needed = rows * ROW / std::f32::consts::PI + 2.0 * (labels + MARGIN);
            egui::Vec2::splat(available.min_elem().max(needed))
        }
    } * state.zoom;

    let area = egui::ScrollArea::both()
        .id_salt("tree_view")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
            let colors = Colors {
                line: p.fg_muted,
                text: p.fg,
                muted: p.fg_muted,
                accent: ui.visuals().hyperlink_color,
            };
            let (shapes, points) = drawing(ui.painter(), rect, state, labels, &colors);
            if let Some(at) = response.interact_pointer_pos()
                && response.clicked()
            {
                state.selected = (0..points.len())
                    .filter(|&node| !state.tree.nodes[node].children.is_empty())
                    .map(|node| (node, points[node].distance(at)))
                    .filter(|&(_, distance)| distance <= 10.0)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(node, _)| node);
                ui.ctx().request_repaint();
            }
            ui.painter().extend(shapes);
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Canvas, true, state.summary())
            });
        });

    if newick {
        export(state, "nwk", "Newick", state.newick());
    }
    if svg {
        let black = Colors {
            line: Color32::BLACK,
            text: Color32::BLACK,
            muted: Color32::DARK_GRAY,
            accent: Color32::from_rgb(0, 90, 200),
        };
        let rect = Rect::from_min_size(Pos2::ZERO, size);
        let shapes: Vec<ClippedShape> = drawing(ui.painter(), rect, state, labels, &black)
            .0
            .into_iter()
            .map(|shape| ClippedShape::new(Rect::EVERYTHING, shape))
            .collect();
        let text = crate::ui::svg_writer::to_svg(&shapes, size, &state.title);
        export(state, "svg", "SVG", text);
    }
    if png {
        crate::ui::png_export::save_png(ui.ctx(), area.inner_rect, "tree.png", png_message);
    }
    close
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::phylo::newick::parse_newick;
    use egui_kittest::kittest::Queryable;

    fn tree() -> Tree {
        parse_newick("((a:1,b:2)90:1,c:1,(d:1,e:3):2);").unwrap()
    }

    fn harness(state: TreeState) -> egui_kittest::Harness<'static, TreeState> {
        egui_kittest::Harness::builder()
            .with_size(egui::vec2(900.0, 600.0))
            .with_context_setup(crate::ui::fonts::setup)
            .with_accessibility_check(false)
            .build_ui_state(
                |ui, state: &mut TreeState| {
                    show(ui, state);
                },
                state,
            )
    }

    #[test]
    fn rectangular_layout_puts_every_leaf_on_its_own_row() {
        let tree = tree();
        let points = layout_rectangular(&tree);
        let mut rows: Vec<f32> = tree.leaves().iter().map(|&i| points[i].y).collect();
        rows.dedup();
        assert_eq!(rows, [0.0, 0.25, 0.5, 0.75, 1.0]);
    }

    #[test]
    fn rectangular_layout_orders_leaves_as_the_tree_does() {
        let tree = tree();
        let points = layout_rectangular(&tree);
        let mut leaves = tree.leaves();
        leaves.sort_by(|&a, &b| points[a].y.total_cmp(&points[b].y));
        let names: Vec<&str> = leaves
            .iter()
            .filter_map(|&i| tree.nodes[i].name.as_deref())
            .collect();
        assert_eq!(names, ["a", "b", "c", "d", "e"]);
    }

    #[test]
    fn radial_layout_spreads_leaves_over_the_full_circle() {
        let tree = parse_newick("(a,b,c,d);").unwrap();
        let points = layout_radial(&tree);
        let leaves: Vec<Pos2> = tree.leaves().iter().map(|&i| points[i]).collect();
        for (found, expected) in leaves.iter().zip([
            pos2(1.0, 0.5),
            pos2(0.5, 1.0),
            pos2(0.0, 0.5),
            pos2(0.5, 0.0),
        ]) {
            assert!(found.distance(expected) < 1e-5, "{found:?} != {expected:?}");
        }
    }

    #[test]
    fn the_canvas_announces_the_number_of_leaves() {
        let mut harness = harness(TreeState::new(tree(), "t".to_owned(), "p".to_owned()));
        harness.run();
        harness.get_by_label("Phylogenetic tree, 5 leaves");
    }

    #[test]
    fn selecting_an_internal_node_highlights_its_clade() {
        let tree = tree();
        let first = tree.nodes[tree.root].children[0];
        let mut state = TreeState::new(tree, "t".to_owned(), "p".to_owned());
        state.selected = Some(first);
        let mut harness = harness(state);
        harness.run();
        harness.get_by_label("Phylogenetic tree, 5 leaves; selected clade: a, b");
    }

    #[test]
    fn exported_newick_reopens_as_the_same_tree() {
        let state = TreeState::new(tree(), "t".to_owned(), "NJ [K2P]".to_owned());
        let reopened = parse_newick(&state.newick()).unwrap();
        assert_eq!(to_newick(&reopened), to_newick(&state.tree));
    }
}
