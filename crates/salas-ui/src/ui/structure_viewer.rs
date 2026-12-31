//! Visor 3D de estructuras PDB/mmCIF: proyección ortográfica pintada con el `Painter`.

use crate::analysis::structure3d::{Atom, Structure, distance};
use eframe::egui::{self, Color32, Pos2, Shape, Stroke, Vec2};

/// Por encima de esto solo se pinta la traza.
// shortcut: con más de 50 000 átomos solo se pinta la traza Cα; subir a mallas o a instanciado si
// hace falta.
const BALL_LIMIT: usize = 50_000;
const PICK_RADIUS: f32 = 8.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Representation {
    CaTrace,
    BallAndStick,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Coloring {
    Chain,
    Plddt,
    Element,
}

pub struct StructureState {
    pub structure: Structure,
    /// Nombre del fichero o de la fuente.
    pub source_label: String,
    /// Licencia de los datos; se dibuja siempre que exista.
    pub attribution: Option<String>,
    model: usize,
    representation: Representation,
    coloring: Coloring,
    /// Rotación acumulada en radianes, zoom y desplazamiento.
    yaw: f32,
    pitch: f32,
    zoom: f32,
    pan: Vec2,
    /// Átomos elegidos para medir; como mucho dos.
    picked: Vec<usize>,
    // Calculados una vez por modelo.
    chains: Vec<char>,
    center: [f64; 3],
    radius: f64,
    trace: Vec<(char, Vec<usize>)>,
    bonds: Vec<(usize, usize)>,
}

impl StructureState {
    pub fn new(structure: Structure, source_label: String) -> Self {
        let coloring = if structure.is_predicted {
            Coloring::Plddt
        } else {
            Coloring::Chain
        };
        let mut state = Self {
            chains: structure.chains(),
            structure,
            source_label,
            attribution: None,
            model: 0,
            representation: Representation::CaTrace,
            coloring,
            yaw: 0.0,
            pitch: 0.0,
            zoom: 1.0,
            pan: Vec2::ZERO,
            picked: Vec::new(),
            center: [0.0; 3],
            radius: 0.0,
            trace: Vec::new(),
            bonds: Vec::new(),
        };
        state.select_model(0);
        // Sin Cα (ácidos nucleicos, ligandos) la traza estaría vacía.
        if state.trace.is_empty() {
            state.representation = Representation::BallAndStick;
        }
        state
    }

    fn select_model(&mut self, model: usize) {
        self.model = model;
        self.picked.clear();
        (self.center, self.radius) = self.structure.bounds(model);
        self.trace = self.structure.ca_trace(model);
        self.bonds = if self.atoms().len() > BALL_LIMIT {
            Vec::new()
        } else {
            self.structure.bonds(model)
        };
    }

    fn atoms(&self) -> &[Atom] {
        self.structure
            .models
            .get(self.model)
            .map_or(&[], |m| &m.atoms)
    }

    fn balls(&self) -> bool {
        self.representation == Representation::BallAndStick && self.atoms().len() <= BALL_LIMIT
    }

    /// Los átomos que se pintan, y por tanto los que se pueden elegir.
    fn visible(&self) -> Vec<usize> {
        if self.balls() {
            (0..self.atoms().len()).collect()
        } else {
            self.trace
                .iter()
                .flat_map(|(_, t)| t.iter().copied())
                .collect()
        }
    }

    fn pick(&mut self, atom: usize) {
        if self.picked.len() >= 2 {
            self.picked.clear();
        }
        if !self.picked.contains(&atom) {
            self.picked.push(atom);
        }
    }

    /// Distancia entre los dos átomos elegidos, en Å.
    pub fn measured(&self) -> Option<f64> {
        let [a, b] = self.picked[..] else {
            return None;
        };
        Some(distance(self.atoms().get(a)?, self.atoms().get(b)?))
    }

    fn color(&self, atom: &Atom) -> Color32 {
        const CHAINS: [Color32; 6] = [
            Color32::from_rgb(0x3B, 0x82, 0xC4),
            Color32::from_rgb(0xD9, 0x7B, 0x29),
            Color32::from_rgb(0x3F, 0x9E, 0x5A),
            Color32::from_rgb(0xB8, 0x4A, 0x8F),
            Color32::from_rgb(0x8A, 0x6F, 0xD1),
            Color32::from_rgb(0xB0, 0x9A, 0x20),
        ];
        match self.coloring {
            Coloring::Chain => {
                let index = self.chains.iter().position(|c| *c == atom.chain);
                CHAINS[index.unwrap_or(0) % CHAINS.len()]
            }
            // Las bandas y colores de AlphaFold DB.
            Coloring::Plddt => match atom.b_factor {
                v if v > 90.0 => Color32::from_rgb(0x00, 0x53, 0xD6),
                v if v > 70.0 => Color32::from_rgb(0x65, 0xCB, 0xF3),
                v if v > 50.0 => Color32::from_rgb(0xFF, 0xDB, 0x13),
                _ => Color32::from_rgb(0xFF, 0x7D, 0x45),
            },
            Coloring::Element => match atom.element.to_ascii_uppercase().as_str() {
                "C" => Color32::from_gray(0x80),
                "N" => Color32::from_rgb(0x30, 0x50, 0xF8),
                "O" => Color32::from_rgb(0xE0, 0x30, 0x20),
                "S" => Color32::from_rgb(0xD8, 0xB0, 0x10),
                "P" => Color32::from_rgb(0xF0, 0x80, 0x00),
                "H" => Color32::from_gray(0xB8),
                _ => Color32::from_rgb(0xD0, 0x50, 0xC0),
            },
        }
    }

    fn summary(&self) -> String {
        let name = &self.structure.name;
        let chains: Vec<String> = self.chains.iter().map(char::to_string).collect();
        let chains = chains.join(", ");
        let atoms = self.atoms().len();
        let mut text = trf!(
            "Structure {name}, chains {chains}, {atoms} atoms",
            "Estructura {name}, cadenas {chains}, {atoms} átomos"
        );
        if let Some(d) = self.measured() {
            text.push_str(", ");
            text.push_str(&distance_label(d));
        }
        text
    }
}

fn distance_label(d: f64) -> String {
    trf!("Distance: {:.2} Å", "Distancia: {:.2} Å", d)
}

fn atom_label(atom: &Atom) -> String {
    format!(
        "{} {} {} {}",
        atom.residue,
        atom.residue_seq,
        atom.chain,
        atom.name.trim()
    )
}

/// Rota el punto centrado y lo proyecta a pantalla. `depth` crece al alejarse del observador.
pub(crate) fn project(
    p: [f64; 3],
    center: [f64; 3],
    yaw: f32,
    pitch: f32,
    scale: f32,
    origin: Pos2,
) -> (Pos2, f32) {
    let [x, y, z] = [p[0] - center[0], p[1] - center[1], p[2] - center[2]].map(|v| v as f32);
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let (x, z) = (x * cy + z * sy, z * cy - x * sy);
    let (y, z) = (y * cp - z * sp, y * sp + z * cp);
    (origin + Vec2::new(x, -y) * scale, -z)
}

/// Devuelve `true` si hay que cerrar la pestaña.
pub fn show(ui: &mut egui::Ui, state: &mut StructureState) -> bool {
    let mut close = false;
    ui.horizontal_wrapped(|ui| {
        ui.strong(&state.source_label);
        ui.separator();
        let allowed = state.atoms().len() <= BALL_LIMIT;
        ui.selectable_value(
            &mut state.representation,
            Representation::CaTrace,
            tr!("Cα trace", "Traza Cα"),
        );
        ui.add_enabled_ui(allowed, |ui| {
            ui.selectable_value(
                &mut state.representation,
                Representation::BallAndStick,
                tr!("Ball and stick", "Bolas y varillas"),
            );
        });
        ui.separator();
        ui.label(tr!("Color by", "Colorear por"));
        ui.selectable_value(&mut state.coloring, Coloring::Chain, tr!("Chain", "Cadena"));
        ui.selectable_value(
            &mut state.coloring,
            Coloring::Element,
            tr!("Element", "Elemento"),
        );
        // En una estructura experimental el B-factor no es un pLDDT.
        if state.structure.is_predicted {
            ui.selectable_value(&mut state.coloring, Coloring::Plddt, "pLDDT");
        }
        let models = state.structure.models.len();
        if models > 1 {
            ui.separator();
            ui.label(tr!("Model", "Modelo"));
            let mut number = state.model + 1;
            if ui
                .add(egui::DragValue::new(&mut number).range(1..=models))
                .changed()
            {
                state.select_model(number - 1);
            }
        }
        ui.separator();
        close = ui.button(tr!("Close", "Cerrar")).clicked();
    });
    if state.atoms().len() > BALL_LIMIT {
        ui.label(tr!(
            "More than 50,000 atoms: only the Cα trace is drawn.",
            "Más de 50 000 átomos: solo se dibuja la traza Cα."
        ));
    }
    if let Some(attribution) = &state.attribution {
        ui.weak(attribution);
    }
    let measure = match state.picked[..] {
        [] => tr!(
            "Click two atoms to measure their distance.",
            "Haz clic en dos átomos para medir su distancia."
        )
        .to_owned(),
        _ => {
            let atoms: Vec<String> = state
                .picked
                .iter()
                .map(|&i| atom_label(&state.atoms()[i]))
                .collect();
            match state.measured() {
                Some(d) => format!("{} ({})", distance_label(d), atoms.join(" – ")),
                None => atoms.concat(),
            }
        }
    };
    ui.label(measure);

    canvas(ui, state);
    close
}

fn canvas(ui: &mut egui::Ui, state: &mut StructureState) {
    let size = ui.available_size().max(Vec2::splat(100.0));
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());

    let delta = response.drag_delta();
    let shift = ui.input(|i| i.modifiers.shift);
    if response.dragged_by(egui::PointerButton::Secondary) || (response.dragged() && shift) {
        state.pan += delta;
    } else if response.dragged_by(egui::PointerButton::Primary) {
        state.yaw += delta.x * 0.01;
        state.pitch += delta.y * 0.01;
    }
    if response.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta().y);
        state.zoom = (state.zoom * (scroll * 0.002).exp()).clamp(0.1, 50.0);
    }

    let scale = 0.45 * rect.width().min(rect.height()) / state.radius.max(1.0) as f32 * state.zoom;
    let origin = rect.center() + state.pan;
    let points: Vec<(Pos2, f32)> = state
        .atoms()
        .iter()
        .map(|a| project(a.pos, state.center, state.yaw, state.pitch, scale, origin))
        .collect();
    let visible = state.visible();

    // `clicked` ya excluye los arrastres.
    if response.clicked()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let nearest = visible
            .iter()
            .map(|&i| (i, points[i].0.distance(pointer), points[i].1))
            .filter(|&(_, d, _)| d <= PICK_RADIUS)
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)));
        if let Some((index, ..)) = nearest {
            state.pick(index);
            ui.ctx().request_repaint();
        }
    }

    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, state.summary()));

    let fog = ui.visuals().panel_fill;
    let radius = state.radius.max(1.0) as f32;
    let shade = |index: usize, depth: f32| {
        let far = ((depth / radius + 1.0) / 2.0).clamp(0.0, 1.0);
        state
            .color(&state.atoms()[index])
            .lerp_to_gamma(fog, far * 0.6)
    };
    let mut shapes: Vec<(f32, Shape)> = Vec::new();
    // Cada varilla va en dos mitades, una con el color de cada átomo.
    let mut stick = |a: usize, b: usize, width: f32| {
        let middle = points[a].0.lerp(points[b].0, 0.5);
        for (end, other) in [(a, b), (b, a)] {
            let depth = (3.0 * points[end].1 + points[other].1) / 4.0;
            shapes.push((
                depth,
                Shape::line_segment(
                    [points[end].0, middle],
                    Stroke::new(width, shade(end, depth)),
                ),
            ));
        }
    };
    if state.balls() {
        for &(a, b) in &state.bonds {
            stick(a, b, (0.2 * scale).clamp(1.0, 8.0));
        }
        let ball = (0.35 * scale).clamp(1.0, 14.0);
        for &i in &visible {
            let (pos, depth) = points[i];
            shapes.push((depth, Shape::circle_filled(pos, ball, shade(i, depth))));
        }
    } else {
        for (_, trace) in &state.trace {
            for pair in trace.windows(2) {
                stick(pair[0], pair[1], (0.4 * scale).clamp(1.5, 10.0));
            }
        }
    }
    shapes.sort_by(|a, b| b.0.total_cmp(&a.0));

    let painter = ui.painter_at(rect);
    painter.extend(shapes.into_iter().map(|(_, shape)| shape));

    let mark = Stroke::new(2.0, ui.visuals().strong_text_color());
    for &i in &state.picked {
        painter.circle_stroke(points[i].0, 6.0, mark);
    }
    if let [a, b] = state.picked[..] {
        painter.line_segment([points[a].0, points[b].0], mark);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::structure3d::parse_pdb;
    use egui_kittest::kittest::Queryable;

    fn state() -> StructureState {
        let line = |n: u32, x: f64, y: f64| {
            format!(
                "ATOM  {n:>5}  CA  ALA A{n:>4}    {x:>8.3}{y:>8.3}{:>8.3}",
                0.0
            )
        };
        let text = [line(1, 0.0, 0.0), line(2, 3.0, 4.0), line(3, 6.0, 0.0)].join("\n");
        let mut structure = parse_pdb(&text).unwrap();
        structure.name = "demo".to_owned();
        StructureState::new(structure, "demo.pdb".to_owned())
    }

    #[test]
    fn projection_is_identity_without_rotation() {
        let origin = Pos2::new(100.0, 100.0);
        let (pos, depth) = project([2.0, 3.0, 1.0], [1.0, 1.0, 1.0], 0.0, 0.0, 10.0, origin);
        assert_eq!((pos, depth), (Pos2::new(110.0, 80.0), 0.0));
    }

    #[test]
    fn rotating_a_quarter_turn_swaps_the_axes() {
        let quarter = std::f32::consts::FRAC_PI_2;
        let (pos, depth) = project([1.0, 0.0, 0.0], [0.0; 3], quarter, 0.0, 10.0, Pos2::ZERO);
        assert!(pos.distance(Pos2::ZERO) < 1e-4);
        assert!((depth - 1.0).abs() < 1e-4);
    }

    #[test]
    fn picking_two_atoms_reports_their_distance() {
        let mut state = state();
        state.pick(0);
        assert_eq!(state.measured(), None);
        state.pick(1);
        assert_eq!(state.measured(), Some(5.0));
    }

    #[test]
    fn a_third_click_starts_a_new_measurement() {
        let mut state = state();
        for atom in [0, 1, 2] {
            state.pick(atom);
        }
        assert_eq!(state.picked, [2]);
        assert_eq!(state.measured(), None);
    }

    #[test]
    fn the_canvas_announces_the_structure() {
        let mut state = state();
        state.pick(0);
        state.pick(1);
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(700.0, 500.0))
            .with_context_setup(crate::ui::fonts::setup)
            .with_accessibility_check(false)
            .build_ui_state(
                |ui, state: &mut StructureState| {
                    show(ui, state);
                },
                state,
            );
        harness.run();
        harness.get_by_label("Structure demo, chains A, 3 atoms, Distance: 5.00 Å");
    }
}
