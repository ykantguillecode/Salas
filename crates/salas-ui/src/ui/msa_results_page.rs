//! Multiple sequence alignment results viewer tab.

use crate::analysis::msa::{MsaResult, MsaRow, MsaTree, identity_matrix};
use crate::analysis::msa_color::{self, Column, ConservationScore, Scheme};
use crate::analysis::msa_view::{self, RowOrder};
use crate::analysis::phylo::tree::from_msa_tree;
use crate::model::SeqKind;
use crate::ui::layout::collapsing_header;
use crate::ui::theme::{Palette, palette, spacing};
use crate::ui::tree_view::TreeState;
use eframe::egui::{
    self, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, Ui, Vec2,
    text::{LayoutJob, TextFormat},
};
use std::collections::{BTreeSet, HashSet};
use std::fmt::Write as _;

const VIEWER_ROW_HEIGHT: f32 = 22.0;
const VIEWER_RULER_HEIGHT: f32 = 20.0;
const VIEWER_TRACK_HEIGHT: f32 = 20.0;
const VIEWER_SYMBOL_HEIGHT: f32 = 14.0;
/// Huecos a partir de los cuales Jalview no puntúa la conservación de una columna.
const MAX_PERCENT_GAPS: f32 = 25.0;
const VIEWER_NAME_MIN_WIDTH: f32 = 132.0;
const VIEWER_NAME_MAX_WIDTH: f32 = 240.0;
const VIEWER_END_GUTTER: f32 = 44.0;
const VIEWER_MIN_GRID_WIDTH: f32 = 160.0;
const VIEWER_SCROLLBAR_ALLOWANCE: f32 = 14.0;
const VIEWER_BASE_FONT_SIZE: f32 = 13.0;
const VIEWER_MAX_BASES_PER_PAGE: usize = 200;
const VIEWER_BLOCK_GAP: f32 = 12.0;

/// Estado de la pestaña de resultados de alineamiento múltiple.
#[derive(Default)]
pub struct MsaResultsState {
    /// Alineamiento múltiple calculado.
    pub result: Option<MsaResult>,
    /// Último mensaje de exportación correcta.
    pub status: Option<String>,
    /// Último error de exportación.
    pub error: Option<String>,
    settings: ViewSettings,
    /// Lo que se ve según `settings`; `None` cuando hay que recalcularlo.
    view: Option<View>,
    guide_tree_requested: bool,
}

impl MsaResultsState {
    pub fn new(result: MsaResult) -> Self {
        Self {
            result: Some(result),
            ..Self::default()
        }
    }

    /// Lo visible (como en las exportaciones), con su tipo y nombre de origen.
    pub(crate) fn alignment_for_tree(&self) -> Option<(Vec<MsaRow>, SeqKind, String)> {
        let original = self.result.as_ref()?;
        let shown = self.view.as_ref().map_or(original, |view| &view.result);
        let nucleotide = self
            .view
            .as_ref()
            .map_or_else(|| is_nucleotide(&original.rows), |view| view.nucleotide);
        let kind = if nucleotide {
            SeqKind::Dna
        } else {
            SeqKind::Protein
        };
        let source = original.rows.first()?.name.clone();
        Some((shown.rows.clone(), kind, source))
    }

    /// El árbol guía, si se pidió abrirlo en el visor.
    pub(crate) fn take_guide_tree(&mut self) -> Option<TreeState> {
        if !std::mem::take(&mut self.guide_tree_requested) {
            return None;
        }
        let result = self.result.as_ref()?;
        let names: Vec<String> = result.rows.iter().map(|row| row.name.clone()).collect();
        Some(TreeState::new(
            from_msa_tree(&result.tree, &names),
            names.first()?.clone(),
            tr!(
                "Guide tree (UPGMA) built from pairwise distances; not a phylogeny.",
                "Árbol guía (UPGMA) a partir de distancias por pares; no es una filogenia."
            )
            .to_owned(),
        ))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColorMode {
    /// Color de la letra según la base.
    Kind,
    Scheme(Scheme),
    Conservation,
    Quality,
}

impl ColorMode {
    fn available(nucleotide: bool) -> &'static [Self] {
        if nucleotide {
            &[
                Self::Kind,
                Self::Scheme(Scheme::Nucleotide),
                Self::Scheme(Scheme::PercentIdentity),
            ]
        } else {
            &[
                Self::Kind,
                Self::Scheme(Scheme::ClustalX),
                Self::Scheme(Scheme::Zappo),
                Self::Scheme(Scheme::Taylor),
                Self::Scheme(Scheme::Hydrophobicity),
                Self::Scheme(Scheme::Helix),
                Self::Scheme(Scheme::Strand),
                Self::Scheme(Scheme::Turn),
                Self::Scheme(Scheme::Buried),
                Self::Scheme(Scheme::PercentIdentity),
                Self::Scheme(Scheme::Blosum62),
                Self::Conservation,
                Self::Quality,
            ]
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Kind => tr!("Letters", "Letras"),
            Self::Conservation => tr!("Conservation", "Conservación"),
            Self::Quality => tr!("Quality", "Calidad"),
            Self::Scheme(scheme) => match scheme {
                Scheme::ClustalX => "Clustal X",
                Scheme::Zappo => "Zappo",
                Scheme::Taylor => "Taylor",
                Scheme::Hydrophobicity => tr!("Hydrophobicity", "Hidrofobicidad"),
                Scheme::Helix => tr!("Helix propensity", "Propensión a hélice"),
                Scheme::Strand => tr!("Strand propensity", "Propensión a lámina"),
                Scheme::Turn => tr!("Turn propensity", "Propensión a giro"),
                Scheme::Buried => tr!("Buried index", "Índice de enterramiento"),
                Scheme::PercentIdentity => tr!("% identity", "% de identidad"),
                Scheme::Blosum62 => "BLOSUM62",
                Scheme::Nucleotide => tr!("Nucleotide", "Nucleótidos"),
            },
        }
    }
}

/// Bloque seleccionado, en filas y columnas visibles (ambas inclusivas).
#[derive(Clone, Copy, Debug)]
struct Selection {
    anchor: (usize, usize),
    head: (usize, usize),
    dragging: bool,
}

impl Selection {
    fn rows(&self) -> std::ops::RangeInclusive<usize> {
        self.anchor.0.min(self.head.0)..=self.anchor.0.max(self.head.0)
    }

    fn columns(&self) -> std::ops::RangeInclusive<usize> {
        self.anchor.1.min(self.head.1)..=self.anchor.1.max(self.head.1)
    }
}

struct ViewSettings {
    /// `None` = el de partida según el tipo de secuencia.
    coloring: Option<ColorMode>,
    identity_threshold: f32,
    fade_by_conservation: bool,
    conservation_track: bool,
    quality_track: bool,
    consensus_track: bool,
    occupancy_track: bool,
    wrap: bool,
    first_column: usize,
    order: RowOrder,
    /// Fila original de referencia para ordenar por identidad.
    reference: usize,
    /// Filas y columnas ocultas, con sus números originales.
    hidden_rows: BTreeSet<usize>,
    hidden_columns: BTreeSet<usize>,
    hide_gap_columns: bool,
    redundancy: f32,
    selection: Option<Selection>,
}

impl Default for ViewSettings {
    fn default() -> Self {
        Self {
            coloring: None,
            identity_threshold: 0.0,
            fade_by_conservation: false,
            conservation_track: true,
            quality_track: false,
            consensus_track: true,
            occupancy_track: false,
            wrap: true,
            first_column: 0,
            order: RowOrder::Original,
            reference: 0,
            hidden_rows: BTreeSet::new(),
            hidden_columns: BTreeSet::new(),
            hide_gap_columns: false,
            redundancy: 90.0,
            selection: None,
        }
    }
}

/// Alineamiento visible con sus cuentas por columna, calculado una sola vez.
struct View {
    result: MsaResult,
    /// Número original de cada fila y columna visibles.
    rows: Vec<usize>,
    columns: Vec<usize>,
    stats: Vec<Column>,
    conservation: Vec<ConservationScore>,
    quality: Vec<f32>,
    nucleotide: bool,
}

impl View {
    fn new(original: &MsaResult, settings: &ViewSettings) -> Self {
        let rows: Vec<usize> = msa_view::row_order(original, settings.order, settings.reference)
            .into_iter()
            .filter(|row| !settings.hidden_rows.contains(row))
            .collect();
        let (result, columns) = msa_view::visible(
            original,
            &rows,
            &settings.hidden_columns,
            settings.hide_gap_columns,
        );
        let nucleotide = is_nucleotide(&original.rows);
        Self {
            stats: msa_color::columns(&result.rows),
            conservation: msa_color::conservation(&result.rows, MAX_PERCENT_GAPS),
            quality: msa_color::quality(&result.rows),
            result,
            rows,
            columns,
            nucleotide,
        }
    }

    fn coloring(&self, settings: &ViewSettings) -> ColorMode {
        settings.coloring.unwrap_or(if self.nucleotide {
            ColorMode::Kind
        } else {
            ColorMode::Scheme(Scheme::ClustalX)
        })
    }

    /// Color de fondo de una celda; `None` si va sin fondo.
    fn cell_color(&self, settings: &ViewSettings, column: usize, residue: u8) -> Option<Color32> {
        if residue == b'-' || residue == b'.' {
            return None;
        }
        // Intensidad propia de Salas: de blanco al azul medio de Jalview.
        let shade = |fraction: f32| {
            let mix = |to: u8| (255.0 - (255.0 - f32::from(to)) * fraction) as u8;
            [mix(100), mix(100), 255]
        };
        let rgb = match self.coloring(settings) {
            ColorMode::Kind => return None,
            ColorMode::Conservation => shade(self.conservation.get(column)?.fraction()),
            ColorMode::Quality => shade(*self.quality.get(column)?),
            ColorMode::Scheme(scheme) => {
                let stats = self.stats.get(column)?;
                if !msa_color::above_threshold(stats, residue, settings.identity_threshold) {
                    return None;
                }
                let color = msa_color::scheme_color(scheme, stats, residue)?;
                if settings.fade_by_conservation && !self.nucleotide {
                    msa_color::fade_by_conservation(color, *self.conservation.get(column)?)?
                } else {
                    color
                }
            }
        };
        Some(Color32::from_rgb(rgb[0], rgb[1], rgb[2]))
    }

    fn selection_fasta(&self, selection: Selection) -> String {
        let mut fasta = String::new();
        for row in self
            .result
            .rows
            .iter()
            .take(selection.rows().end() + 1)
            .skip(*selection.rows().start())
        {
            let sequence = row.sequence.get(selection.columns()).unwrap_or_default();
            let _ = writeln!(fasta, ">{}\n{sequence}", row.name);
        }
        fasta
    }
}

fn is_nucleotide(rows: &[MsaRow]) -> bool {
    rows.iter().all(|row| {
        row.sequence
            .bytes()
            .all(|b| b"ACGTUN-".contains(&b.to_ascii_uppercase()))
    })
}

/// Muestra la pestaña de resultados del MSA; devuelve `true` si se pidió cerrarla.
pub fn show(ui: &mut Ui, state: &mut MsaResultsState) -> bool {
    let MsaResultsState {
        result,
        status,
        error,
        settings,
        view,
        guide_tree_requested,
    } = state;

    let Some(result) = result.as_ref() else {
        let p = palette(ui);
        ui.add_space(spacing::SP_XL);
        ui.label(
            RichText::new(tr!(
                "No multiple alignment data",
                "Sin datos de alineamiento múltiple"
            ))
            .size(18.0)
            .color(p.fg_muted),
        );
        return false;
    };

    let mut close = false;
    let view = view.get_or_insert_with(|| View::new(result, settings));
    show_result(ui, result, view, settings, status, error, &mut || {
        close = true
    });
    // Se pide por la memoria de egui para no alargar más `show_result`.
    *guide_tree_requested |= ui.data_mut(|data| {
        data.remove_temp::<bool>(guide_tree_id())
            .unwrap_or_default()
    });
    close
}

fn show_result(
    ui: &mut Ui,
    result: &MsaResult,
    view: &mut View,
    settings: &mut ViewSettings,
    status: &mut Option<String>,
    error: &mut Option<String>,
    on_close: &mut dyn FnMut(),
) {
    let p = palette(ui);
    let average = average_conservation(result);

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(tr!("Multiple alignment", "Alineamiento múltiple"))
                .size(16.0)
                .family(crate::ui::fonts::bold()),
        );
        ui.add_space(spacing::SP_SM);
        ui.label(
            RichText::new(trf!(
                "{} sequences · {} columns",
                "{} secuencias · {} columnas",
                result.rows.len(),
                result.aligned_len()
            ))
            .size(11.0)
            .color(p.fg_muted),
        );
    });

    ui.add_space(spacing::SP_XS);

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = spacing::SP_SM;
        stat_chip(
            ui,
            tr!("Sequences", "Secuencias"),
            result.rows.len().to_string(),
        );
        stat_chip(
            ui,
            tr!("Columns", "Columnas"),
            result.aligned_len().to_string(),
        );
        stat_chip(
            ui,
            tr!("Mean conservation", "Conservación media"),
            format!("{:.1} %", average * 100.0),
        );
        stat_chip(
            ui,
            tr!("Tree height", "Altura del árbol"),
            format!("{:.3}", result.tree.height()),
        );
    });

    ui.add_space(spacing::SP_SM);

    let mut export_request = None;
    ui.horizontal_wrapped(|ui| {
        let close = egui::Button::new(tr!("Close", "Cerrar")).frame_when_inactive(false);
        if ui.add(close).clicked() {
            on_close();
        }
        ui.add_space(spacing::SP_SM);

        for (format, label) in [
            (MsaExport::Fasta, tr!("Export FASTA…", "Exportar FASTA…")),
            (
                MsaExport::Clustal,
                tr!("Export Clustal…", "Exportar Clustal…"),
            ),
            (MsaExport::Phylip, tr!("Export PHYLIP…", "Exportar PHYLIP…")),
            (
                MsaExport::Newick,
                tr!(
                    "Export guide tree (Newick)…",
                    "Exportar árbol guía (Newick)…"
                ),
            ),
        ] {
            if ui.add(egui::Button::new(label)).clicked() {
                export_request = Some(format);
            }
            ui.add_space(spacing::SP_XS);
        }
    });

    if let Some(error) = error.as_ref() {
        ui.add_space(spacing::SP_XS);
        ui.colored_label(p.danger, error);
    } else if let Some(status) = status.as_ref() {
        ui.add_space(spacing::SP_XS);
        ui.label(RichText::new(status).color(p.fg_muted).size(11.5));
    }

    ui.add_space(spacing::SP_XS);
    show_guide_tree(ui, result);
    show_identity_matrix(ui, result);
    ui.add_space(spacing::SP_XS);

    // Se exporta lo visible; el árbol guía siempre es el de todas las filas.
    if let Some(format) = export_request {
        let source = match format {
            MsaExport::Newick => result,
            _ => &view.result,
        };
        export_alignment(status, error, source, format);
    }

    show_alignment_viewer(ui, result, view, settings);
}

fn stat_chip(ui: &mut Ui, label: &str, value: String) {
    let p = palette(ui);

    egui::Frame::new()
        .fill(p.bg)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(
            spacing::SP_SM as i8,
            spacing::SP_XS as i8,
        ))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(label).size(10.0).color(p.fg_muted));
                ui.add_space(4.0);
                ui.label(RichText::new(value).strong().monospace().size(11.0));
            });
        });
}

fn guide_tree_id() -> egui::Id {
    egui::Id::unique("msa_open_guide_tree")
}

fn show_guide_tree(ui: &mut Ui, result: &MsaResult) {
    collapsing_header(
        ui,
        tr!("Guide tree (UPGMA)", "Árbol guía (UPGMA)"),
        "msa_guide_tree_open",
        false,
        |ui| {
            egui::ScrollArea::vertical()
                .id_salt("msa_guide_tree")
                .max_height(110.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let tree_text = tree_text(&result.tree, &result.rows);
                    ui.label(RichText::new(tree_text).monospace().size(11.0));
                });

            let names: Vec<String> = result.rows.iter().map(|row| row.name.clone()).collect();
            let newick = result.tree.to_newick(&names);
            ui.add_space(spacing::SP_XS);
            if ui
                .button(tr!(
                    "Open in the tree viewer",
                    "Abrir en el visor de árboles"
                ))
                .clicked()
            {
                ui.data_mut(|data| data.insert_temp(guide_tree_id(), true));
                ui.ctx().request_repaint();
            }
            ui.collapsing("Newick", |ui| {
                ui.label(RichText::new(newick).monospace().size(10.5));
            });
        },
    );
}

fn show_identity_matrix(ui: &mut Ui, result: &MsaResult) {
    collapsing_header(
        ui,
        tr!("Identity matrix (%)", "Matriz de identidad (%)"),
        "msa_identity_open",
        false,
        |ui| {
            let matrix = identity_matrix(&result.rows);
            egui::ScrollArea::both()
                .id_salt("msa_identity_matrix")
                .max_height(220.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    egui::Grid::new("msa_identity_grid")
                        .striped(true)
                        .spacing([spacing::SP_MD, spacing::SP_XS])
                        .show(ui, |ui| {
                            let mono = |text: String| RichText::new(text).monospace().size(11.0);
                            ui.label("");
                            for i in 1..=matrix.len() {
                                ui.label(mono(i.to_string()));
                            }
                            ui.end_row();
                            for (i, (row, values)) in result.rows.iter().zip(&matrix).enumerate() {
                                let font = FontId::monospace(11.0);
                                let name =
                                    truncate_with_ellipsis(ui.painter(), &row.name, &font, 160.0);
                                ui.label(mono(format!("{} {name}", i + 1)));
                                for value in values {
                                    ui.label(mono(
                                        value.map_or("—".to_owned(), |v| format!("{v:.1}")),
                                    ));
                                }
                                ui.end_row();
                            }
                        });
                });
            ui.add_space(spacing::SP_XS);
            ui.label(
                RichText::new(tr!(
                    "Pairwise deletion: columns with a gap in either sequence are skipped. p-distance = 1 − identity.",
                    "Eliminación por pares: se omiten las columnas con hueco en cualquiera de las dos. Distancia p = 1 − identidad."
                ))
                .weak(),
            );
        },
    );
}

fn average_conservation(result: &MsaResult) -> f32 {
    if result.conservation.is_empty() {
        0.0
    } else {
        result.conservation.iter().sum::<f32>() / result.conservation.len() as f32
    }
}

struct ViewerMetrics {
    name_width: f32,
    end_gutter: f32,
    row_width: f32,
    char_width: f32,
    bases: usize,
}

impl ViewerMetrics {
    fn for_ui(ui: &Ui) -> Self {
        let p = palette(ui);
        let font = base_font();
        let char_width = ui
            .painter()
            .layout_no_wrap("M".to_owned(), font, p.fg)
            .size()
            .x
            .max(1.0);

        // Reserva el ancho del scrollbar vertical desde el primer frame para
        // que la regla, la conservación y las filas compartan la misma rejilla.
        let available = (ui.available_width() - VIEWER_SCROLLBAR_ALLOWANCE).max(80.0);
        let name_target = (available * 0.22).clamp(VIEWER_NAME_MIN_WIDTH, VIEWER_NAME_MAX_WIDTH);
        let name_width =
            name_target.min((available - VIEWER_END_GUTTER - VIEWER_MIN_GRID_WIDTH).max(72.0));

        let max_bases =
            ((available - name_width - VIEWER_END_GUTTER) / char_width).floor() as usize;
        let bases = page_bases(max_bases);
        let grid_width = bases as f32 * char_width;

        Self {
            name_width,
            end_gutter: VIEWER_END_GUTTER,
            row_width: name_width + grid_width + VIEWER_END_GUTTER,
            char_width,
            bases,
        }
    }

    fn grid_x(&self, rect: Rect) -> f32 {
        rect.left() + self.name_width
    }
}

fn base_font() -> FontId {
    FontId::monospace(VIEWER_BASE_FONT_SIZE)
}

fn page_bases(max_bases: usize) -> usize {
    if max_bases < 20 {
        max_bases.max(1)
    } else {
        ((max_bases / 10) * 10).clamp(20, VIEWER_MAX_BASES_PER_PAGE)
    }
}

fn block_count(total: usize, bases: usize) -> usize {
    if total == 0 || bases == 0 {
        0
    } else {
        total.div_ceil(bases)
    }
}

fn block_height(view: &View, settings: &ViewSettings) -> f32 {
    let symbols = if view.nucleotide {
        0.0
    } else {
        VIEWER_SYMBOL_HEIGHT
    };
    let mut height =
        VIEWER_RULER_HEIGHT + view.result.rows.len() as f32 * VIEWER_ROW_HEIGHT + VIEWER_BLOCK_GAP;
    if settings.conservation_track {
        height += VIEWER_TRACK_HEIGHT + symbols;
    }
    if settings.quality_track && !view.nucleotide {
        height += VIEWER_TRACK_HEIGHT;
    }
    if settings.consensus_track {
        height += VIEWER_TRACK_HEIGHT + VIEWER_SYMBOL_HEIGHT;
    }
    if settings.occupancy_track {
        height += VIEWER_TRACK_HEIGHT;
    }
    height
}

fn residue_position(sequence: &str, aligned_end: usize) -> usize {
    sequence.as_bytes()[..aligned_end.min(sequence.len())]
        .iter()
        .filter(|&&base| base != b'-' && base != b'.')
        .count()
}

fn show_alignment_viewer(
    ui: &mut Ui,
    original: &MsaResult,
    view: &mut View,
    settings: &mut ViewSettings,
) {
    let p = palette(ui);

    egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(6)
        .inner_margin(egui::Margin::same(spacing::SP_SM as i8))
        .show(ui, |ui| {
            if original.aligned_len() == 0 {
                ui.weak(tr!(
                    "The alignment has no columns.",
                    "El alineamiento no contiene columnas."
                ));
                return;
            }

            let metrics = ViewerMetrics::for_ui(ui);
            if show_viewer_toolbar(ui, original, view, settings, metrics.bases) {
                settings.selection = None;
                *view = View::new(original, settings);
            }
            if let Some(selection) = settings.selection {
                if ui.input(|i| i.events.contains(&egui::Event::Copy)) {
                    ui.ctx().copy_text(view.selection_fasta(selection));
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    settings.selection = None;
                }
            }
            ui.add_space(spacing::SP_XS);

            let total = view.result.aligned_len();
            if total == 0 {
                ui.weak(tr!(
                    "Every column is hidden.",
                    "Todas las columnas están ocultas."
                ));
                return;
            }

            let first = if settings.wrap {
                0
            } else {
                scroll_columns(ui, settings, &metrics, total)
            };
            let p = palette(ui);
            let blocks = if settings.wrap {
                block_count(total, metrics.bases)
            } else {
                1
            };
            let block_height = block_height(view, settings);
            let available_height = ui.available_height().max(VIEWER_RULER_HEIGHT * 4.0);

            egui::ScrollArea::vertical()
                .id_salt("msa_alignment_blocks")
                .max_height(available_height)
                .auto_shrink([false, false])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                .show_rows(ui, block_height, blocks, |ui, visible| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for block in visible {
                        let start = first + block * metrics.bases;
                        let end = (start + metrics.bases).min(total);
                        draw_alignment_block(
                            ui, &metrics, original, view, settings, start, end, &p,
                        );
                    }
                });
        });
}

/// Sin ajuste de línea hay un solo bloque y se elige su primera columna.
fn scroll_columns(
    ui: &mut Ui,
    settings: &mut ViewSettings,
    metrics: &ViewerMetrics,
    total: usize,
) -> usize {
    let last = total.saturating_sub(metrics.bases);
    let mut first = settings.first_column.min(last);
    if last > 0 {
        let delta = ui.input(|i| i.smooth_scroll_delta.x);
        if delta != 0.0 && ui.rect_contains_pointer(ui.max_rect()) {
            let columns = (delta / metrics.char_width).round() as isize;
            first = first.saturating_add_signed(-columns).min(last);
        }
        let mut shown = first + 1;
        ui.add(
            egui::Slider::new(&mut shown, 1..=last + 1)
                .text(tr!("First column", "Primera columna")),
        );
        first = shown - 1;
    }
    settings.first_column = first;
    first
}

/// Devuelve `true` si cambian las filas o columnas visibles.
fn show_viewer_toolbar(
    ui: &mut Ui,
    original: &MsaResult,
    view: &View,
    settings: &mut ViewSettings,
    bases: usize,
) -> bool {
    let p = palette(ui);
    let colors = ViewerColors::for_ui(ui);
    let total = view.result.aligned_len();
    let blocks = block_count(total, bases);
    let mut changed = false;

    ui.horizontal_wrapped(|ui| {
        let summary = if blocks > 1 && settings.wrap {
            trf!(
                "{blocks} blocks · {bases} columns per block",
                "{blocks} bloques · {bases} columnas por bloque"
            )
        } else {
            trn!(
                total,
                "{total} column",
                "{total} columns",
                "{total} columna",
                "{total} columnas"
            )
        };
        let small = |text: String| RichText::new(text).monospace().size(10.5);
        ui.label(small(summary).color(p.fg_muted));
        let hidden_rows = original.rows.len() - view.rows.len();
        let hidden_columns = original.aligned_len() - total;
        if hidden_rows + hidden_columns > 0 {
            ui.label(
                small(trf!(
                    "hidden: {hidden_rows} rows, {hidden_columns} columns",
                    "ocultas: {hidden_rows} filas, {hidden_columns} columnas"
                ))
                .color(p.warning),
            );
        }

        ui.add_space(spacing::SP_XS);
        ui.separator();
        let mut mode = view.coloring(settings);
        ui.label(tr!("Colour", "Color"));
        egui::ComboBox::from_id_salt("msa_coloring")
            .selected_text(mode.label())
            .show_ui(ui, |ui| {
                for &option in ColorMode::available(view.nucleotide) {
                    if ui
                        .selectable_value(&mut mode, option, option.label())
                        .changed()
                    {
                        settings.coloring = Some(option);
                    }
                }
            });
        match mode {
            ColorMode::Kind => {
                for base in *b"ACGT" {
                    ui.label(
                        RichText::new((base as char).to_string())
                            .monospace()
                            .strong()
                            .size(10.5)
                            .color(colors.base(base)),
                    );
                }
            }
            ColorMode::Scheme(_) => {
                ui.add(
                    egui::DragValue::new(&mut settings.identity_threshold)
                        .range(0.0..=100.0)
                        .prefix(tr!("identity ≥ ", "identidad ≥ "))
                        .suffix(" %"),
                );
                if !view.nucleotide {
                    ui.checkbox(
                        &mut settings.fade_by_conservation,
                        tr!("Fade by conservation", "Atenuar por conservación"),
                    );
                }
            }
            ColorMode::Conservation | ColorMode::Quality => {}
        }

        ui.separator();
        ui.checkbox(
            &mut settings.conservation_track,
            tr!("Conservation", "Conservación"),
        );
        if !view.nucleotide {
            ui.checkbox(&mut settings.quality_track, tr!("Quality", "Calidad"));
        }
        ui.checkbox(&mut settings.consensus_track, tr!("Consensus", "Consenso"));
        ui.checkbox(&mut settings.occupancy_track, tr!("Occupancy", "Ocupación"));
        ui.checkbox(&mut settings.wrap, tr!("Wrap", "Ajustar línea"));

        ui.separator();
        egui::containers::menu::MenuButton::new(tr!("Rows and columns", "Filas y columnas"))
            .config(
                egui::containers::menu::MenuConfig::new()
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
            )
            .ui(ui, |ui| {
                changed |= rows_and_columns_menu(ui, original, view, settings);
            });
        // Siempre visible: si apareciera al arrastrar, las filas saltarían.
        let copy = egui::Button::new(tr!("Copy as FASTA", "Copiar como FASTA"));
        if ui.add_enabled(settings.selection.is_some(), copy).clicked()
            && let Some(selection) = settings.selection
        {
            ui.ctx().copy_text(view.selection_fasta(selection));
        }
    });
    changed
}

fn rows_and_columns_menu(
    ui: &mut Ui,
    original: &MsaResult,
    view: &View,
    settings: &mut ViewSettings,
) -> bool {
    let mut changed = false;
    let selection = settings.selection;

    ui.label(tr!("Row order", "Orden de las filas"));
    for (order, label) in [
        (RowOrder::Original, tr!("Original", "Original")),
        (RowOrder::Name, tr!("By name", "Por nombre")),
        (
            RowOrder::Identity,
            tr!(
                "By identity with reference",
                "Por identidad con la referencia"
            ),
        ),
        (RowOrder::Tree, tr!("By guide tree", "Por el árbol guía")),
    ] {
        if ui.radio(settings.order == order, label).clicked() {
            settings.order = order;
            // La referencia es la primera fila seleccionada.
            settings.reference = selection
                .and_then(|s| view.rows.get(*s.rows().start()).copied())
                .unwrap_or(0);
            changed = true;
        }
    }
    ui.separator();
    changed |= ui
        .checkbox(
            &mut settings.hide_gap_columns,
            tr!("Remove gap-only columns", "Quitar columnas solo con huecos"),
        )
        .changed();
    ui.add(
        egui::DragValue::new(&mut settings.redundancy)
            .range(0.0..=100.0)
            .prefix(tr!("identity ≥ ", "identidad ≥ "))
            .suffix(" %"),
    );
    if ui
        .button(tr!(
            "Hide redundant sequences",
            "Ocultar secuencias redundantes"
        ))
        .clicked()
    {
        let redundant = msa_view::redundant_rows(&view.result.rows, settings.redundancy);
        settings
            .hidden_rows
            .extend(redundant.into_iter().map(|row| view.rows[row]));
        changed = true;
    }
    ui.separator();
    let columns = egui::Button::new(tr!(
        "Hide selected columns",
        "Ocultar columnas seleccionadas"
    ));
    if ui.add_enabled(selection.is_some(), columns).clicked()
        && let Some(selection) = selection
    {
        settings
            .hidden_columns
            .extend(selection.columns().filter_map(|c| view.columns.get(c)));
        changed = true;
    }
    let rows = egui::Button::new(tr!("Hide selected rows", "Ocultar filas seleccionadas"));
    // Al menos una fila queda visible.
    let can_hide = selection.is_some_and(|s| s.rows().count() < view.rows.len());
    if ui.add_enabled(can_hide, rows).clicked()
        && let Some(selection) = selection
    {
        settings
            .hidden_rows
            .extend(selection.rows().filter_map(|r| view.rows.get(r)));
        changed = true;
    }
    let hidden =
        view.rows.len() < original.rows.len() || view.columns.len() < original.aligned_len();
    if ui
        .add_enabled(hidden, egui::Button::new(tr!("Show all", "Mostrar todo")))
        .clicked()
    {
        settings.hidden_rows.clear();
        settings.hidden_columns.clear();
        settings.hide_gap_columns = false;
        changed = true;
    }
    changed
}

#[allow(clippy::too_many_arguments)]
fn draw_alignment_block(
    ui: &mut Ui,
    metrics: &ViewerMetrics,
    original: &MsaResult,
    view: &View,
    settings: &mut ViewSettings,
    start: usize,
    end: usize,
    p: &Palette,
) {
    let colors = ViewerColors::for_ui(ui);

    draw_viewer_ruler(ui, metrics, &view.columns[start..end], p);
    for index in 0..view.result.rows.len() {
        draw_sequence_row(
            ui, metrics, original, view, settings, index, start, end, &colors, p,
        );
    }
    if settings.conservation_track {
        draw_conservation_strip(ui, metrics, view, start, end, p);
    }
    if settings.quality_track && !view.nucleotide {
        draw_quality_strip(ui, metrics, view, start, end, p);
    }
    if settings.consensus_track {
        draw_consensus_row(ui, metrics, view, start, end, p);
    }
    if settings.occupancy_track {
        draw_occupancy_strip(ui, metrics, view, start, end, p);
    }

    ui.add_space(VIEWER_BLOCK_GAP);
}

fn draw_viewer_ruler(ui: &mut Ui, metrics: &ViewerMetrics, columns: &[usize], p: &Palette) {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(metrics.row_width, VIEWER_RULER_HEIGHT),
        Sense::hover(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Canvas,
            true,
            trf!(
                "Alignment ruler, columns {} to {}",
                "Regla del alineamiento, columnas {} a {}",
                columns.first().map_or(0, |c| c + 1),
                columns.last().map_or(0, |c| c + 1)
            ),
        )
    });
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, p.bg);
    painter.line_segment(
        [
            egui::pos2(rect.left(), rect.top() + 0.5),
            egui::pos2(rect.right(), rect.top() + 0.5),
        ],
        Stroke::new(1.0, p.divider),
    );

    let name_font = FontId::proportional(10.5);
    painter.text(
        rect.left_top() + Vec2::new(8.0, rect.height() / 2.0),
        Align2::LEFT_CENTER,
        tr!("Sequence", "Secuencia"),
        name_font,
        p.fg_muted,
    );
    painter.text(
        rect.right_center() + Vec2::new(-6.0, 0.0),
        Align2::RIGHT_CENTER,
        "Pos.",
        FontId::proportional(10.5),
        p.fg_muted,
    );

    let separator_x = metrics.grid_x(rect) - 6.0;
    painter.line_segment(
        [
            egui::pos2(separator_x, rect.top()),
            egui::pos2(separator_x, rect.bottom()),
        ],
        Stroke::new(1.0, p.divider),
    );

    let number_font = FontId::monospace(9.5);
    for offset in (0..columns.len()).step_by(10) {
        let x = metrics.grid_x(rect) + offset as f32 * metrics.char_width;
        painter.text(
            egui::pos2(x + 1.0, rect.center().y),
            Align2::LEFT_CENTER,
            (columns[offset] + 1).to_string(),
            number_font.clone(),
            p.fg_subtle,
        );
        painter.line_segment(
            [
                egui::pos2(x, rect.bottom() - 3.0),
                egui::pos2(x, rect.bottom()),
            ],
            Stroke::new(1.0, p.divider),
        );
    }

    painter.line_segment(
        [
            egui::pos2(rect.left(), rect.bottom() - 0.5),
            egui::pos2(rect.right(), rect.bottom() - 0.5),
        ],
        Stroke::new(1.0, p.border),
    );
}

/// Pista de anotación: una barra por columna (altura 0..=1 y color) y,
/// opcionalmente, una letra encima.
fn draw_track(
    ui: &mut Ui,
    metrics: &ViewerMetrics,
    title: &str,
    announcement: String,
    bars: &[(f32, Color32)],
    symbols: Option<&str>,
    p: &Palette,
) -> egui::Response {
    let symbol_height = if symbols.is_some() {
        VIEWER_SYMBOL_HEIGHT
    } else {
        0.0
    };
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(metrics.row_width, VIEWER_TRACK_HEIGHT + symbol_height),
        Sense::hover(),
    );
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, announcement.clone()));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, p.surface);
    painter.text(
        rect.left_top() + Vec2::new(8.0, rect.height() / 2.0),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(9.5),
        p.fg_muted,
    );

    let separator_x = metrics.grid_x(rect) - 6.0;
    painter.line_segment(
        [
            egui::pos2(separator_x, rect.top()),
            egui::pos2(separator_x, rect.bottom()),
        ],
        Stroke::new(1.0, p.divider),
    );

    let base_y = rect.bottom() - 2.0;
    painter.line_segment(
        [
            egui::pos2(metrics.grid_x(rect), base_y),
            egui::pos2(rect.right() - metrics.end_gutter, base_y),
        ],
        Stroke::new(1.0, p.divider),
    );

    for (offset, &(value, color)) in bars.iter().enumerate() {
        let height = value.clamp(0.0, 1.0) * (VIEWER_TRACK_HEIGHT - 6.0);
        let x = metrics.grid_x(rect) + offset as f32 * metrics.char_width;
        painter.rect_filled(
            Rect::from_min_max(
                egui::pos2(x + 0.4, base_y - height),
                egui::pos2(x + metrics.char_width - 0.4, base_y),
            ),
            0.0,
            color,
        );
    }

    if let Some(symbols) = symbols {
        let font = base_font();
        let job = sequence_job(symbols.as_bytes(), &font, p.fg, |_, base| {
            if base == b'-' { p.fg_subtle } else { p.fg }
        });
        let galley = painter.layout_job(job);
        painter.galley(egui::pos2(metrics.grid_x(rect), rect.top()), galley, p.fg);
    }

    painter.line_segment(
        [
            egui::pos2(rect.left(), rect.bottom() - 0.5),
            egui::pos2(rect.right(), rect.bottom() - 0.5),
        ],
        Stroke::new(1.0, p.divider),
    );
    response
}

fn draw_conservation_strip(
    ui: &mut Ui,
    metrics: &ViewerMetrics,
    view: &View,
    start: usize,
    end: usize,
    p: &Palette,
) {
    let values = &view.result.conservation;
    let mean = values.iter().sum::<f32>() / values.len().max(1) as f32 * 100.0;
    let bars: Vec<(f32, Color32)> = values[start..end]
        .iter()
        .map(|&value| {
            let (height, color) = if value >= 0.999 {
                (2.0, p.success)
            } else if value >= 0.8 {
                (5.0, p.success)
            } else if value >= 0.5 {
                (7.0, p.warning)
            } else {
                (10.0, p.danger)
            };
            (height / (VIEWER_TRACK_HEIGHT - 6.0), color)
        })
        .collect();
    // La puntuación de Livingstone-Barton solo tiene sentido en proteínas.
    let symbols: Option<String> = (!view.nucleotide).then(|| {
        view.conservation[start..end]
            .iter()
            .map(|score| score.symbol())
            .collect()
    });
    draw_track(
        ui,
        metrics,
        tr!("Conservation", "Conservación"),
        trf!(
            "Conservation, columns {} to {}, mean {:.0}%",
            "Conservación, columnas {} a {}, media {:.0} %",
            start + 1,
            end,
            mean
        ),
        &bars,
        symbols.as_deref(),
        p,
    );
}

fn draw_quality_strip(
    ui: &mut Ui,
    metrics: &ViewerMetrics,
    view: &View,
    start: usize,
    end: usize,
    p: &Palette,
) {
    let bars: Vec<(f32, Color32)> = view.quality[start..end]
        .iter()
        .map(|&value| (value, p.warning))
        .collect();
    draw_track(
        ui,
        metrics,
        tr!("Quality", "Calidad"),
        trf!(
            "Quality, columns {} to {}",
            "Calidad, columnas {} a {}",
            start + 1,
            end
        ),
        &bars,
        None,
        p,
    );
}

fn draw_occupancy_strip(
    ui: &mut Ui,
    metrics: &ViewerMetrics,
    view: &View,
    start: usize,
    end: usize,
    p: &Palette,
) {
    let bars: Vec<(f32, Color32)> = view.stats[start..end]
        .iter()
        .map(|c| (1.0 - c.gaps as f32 / c.rows.max(1) as f32, p.fg_subtle))
        .collect();
    draw_track(
        ui,
        metrics,
        tr!("Occupancy", "Ocupación"),
        trf!(
            "Occupancy, columns {} to {}",
            "Ocupación, columnas {} a {}",
            start + 1,
            end
        ),
        &bars,
        None,
        p,
    );
}

fn draw_consensus_row(
    ui: &mut Ui,
    metrics: &ViewerMetrics,
    view: &View,
    start: usize,
    end: usize,
    p: &Palette,
) {
    let bars: Vec<(f32, Color32)> = view.stats[start..end]
        .iter()
        .map(|c| (c.identity() / 100.0, p.fg_subtle))
        .collect();
    let response = draw_track(
        ui,
        metrics,
        tr!("Consensus", "Consenso"),
        trf!(
            "Consensus, columns {} to {}, {} sequences",
            "Consenso, columnas {} a {}, {} secuencias",
            start + 1,
            end,
            view.result.rows.len()
        ),
        &bars,
        view.result.consensus.get(start..end),
        p,
    );
    let left = response.rect.left() + metrics.name_width;
    let column = response
        .hover_pos()
        .filter(|pos| pos.x >= left)
        .map(|pos| start + ((pos.x - left) / metrics.char_width) as usize)
        .filter(|&column| column < end);
    response.on_hover_text(match column {
        Some(column) => trf!(
            "Column {}: {:.0}% identity",
            "Columna {}: {:.0} % de identidad",
            view.columns[column] + 1,
            view.stats[column].identity()
        ),
        None => tr!(
            "Majority consensus: the most frequent base in each column of the block.",
            "Consenso mayoritario: la base más frecuente en cada columna del bloque."
        )
        .to_owned(),
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_sequence_row(
    ui: &mut Ui,
    metrics: &ViewerMetrics,
    original: &MsaResult,
    view: &View,
    settings: &mut ViewSettings,
    index: usize,
    start: usize,
    end: usize,
    colors: &ViewerColors,
    p: &Palette,
) {
    let row = &view.result.rows[index];
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(metrics.row_width, VIEWER_ROW_HEIGHT),
        Sense::click_and_drag(),
    );
    response.widget_info(|| {
        let gaps = row.sequence.bytes().filter(|&b| b == b'-').count();
        let name = if row.name.trim().is_empty() {
            tr!("Unnamed sequence", "Secuencia sin nombre")
        } else {
            row.name.as_str()
        };
        egui::WidgetInfo::labeled(
            egui::Role::Canvas,
            true,
            trf!(
                "Aligned sequence {}, {} columns, {} gaps",
                "Secuencia alineada {}, {} columnas, {} huecos",
                name,
                row.sequence.len(),
                gaps
            ),
        )
    });
    if !ui.is_rect_visible(rect) {
        return;
    }
    select_cells(ui, &response, metrics, settings, index, start, end);
    let painter = ui.painter();

    if index % 2 == 1 {
        painter.rect_filled(rect, 0.0, p.bg);
    }
    if response.hovered() {
        painter.rect_filled(
            rect,
            0.0,
            Color32::from_rgba_unmultiplied(
                p.surface_hover.r(),
                p.surface_hover.g(),
                p.surface_hover.b(),
                28,
            ),
        );
    }

    let separator_x = metrics.grid_x(rect) - 6.0;
    painter.line_segment(
        [
            egui::pos2(separator_x, rect.top()),
            egui::pos2(separator_x, rect.bottom()),
        ],
        Stroke::new(1.0, p.divider),
    );

    let name_font = FontId::proportional(11.0);
    let display_name = if row.name.trim().is_empty() {
        tr!("Unnamed sequence", "Secuencia sin nombre").to_owned()
    } else {
        row.name.clone()
    };
    let truncated = truncate_with_ellipsis(
        painter,
        &display_name,
        &name_font,
        (metrics.name_width - 22.0).max(0.0),
    );
    painter.text(
        rect.left_center() + Vec2::new(8.0, 0.0),
        Align2::LEFT_CENTER,
        truncated,
        name_font,
        p.link,
    );

    let sequence = row.sequence.as_bytes();
    let segment = sequence
        .get(start..end.min(sequence.len()))
        .unwrap_or_default();

    // Resalta las celdas que se apartan del consenso, como en MEGA.
    let mode = view.coloring(settings);
    let consensus = view.result.consensus.as_bytes();
    for (offset, &base) in segment.iter().enumerate() {
        if mode != ColorMode::Kind {
            break;
        }
        let expected = consensus.get(start + offset).copied();
        if base == b'-'
            || base == b'.'
            || expected.is_none_or(|expected| expected.eq_ignore_ascii_case(&base))
        {
            continue;
        }

        let color = colors.base(base);
        let alpha = if ui.visuals().dark_mode { 46 } else { 34 };
        let x = metrics.grid_x(rect) + offset as f32 * metrics.char_width;
        painter.rect_filled(
            Rect::from_min_max(
                egui::pos2(x + 0.5, rect.top() + 3.0),
                egui::pos2(x + metrics.char_width - 0.5, rect.bottom() - 3.0),
            ),
            2.0,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha),
        );
    }

    let cells: Vec<Option<Color32>> = segment
        .iter()
        .enumerate()
        .map(|(offset, &base)| view.cell_color(settings, start + offset, base))
        .collect();
    for (offset, color) in cells.iter().enumerate() {
        if let Some(color) = color {
            let x = metrics.grid_x(rect) + offset as f32 * metrics.char_width;
            painter.rect_filled(
                Rect::from_min_size(
                    egui::pos2(x, rect.top() + 1.0),
                    Vec2::new(metrics.char_width, rect.height() - 2.0),
                ),
                0.0,
                *color,
            );
        }
    }

    let font = base_font();
    let job = sequence_job(segment, &font, p.fg, |offset, base| match cells[offset] {
        _ if mode == ColorMode::Kind => colors.base(base),
        Some(background) => text_on(background),
        None if base == b'-' => colors.gap,
        None => p.fg,
    });
    let galley = painter.layout_job(job);
    painter.galley(
        egui::pos2(
            metrics.grid_x(rect),
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        p.fg,
    );

    if let Some(selection) = settings.selection
        && selection.rows().contains(&index)
    {
        let first = (*selection.columns().start()).max(start);
        let after = (selection.columns().end() + 1).min(end);
        if first < after {
            let x =
                |column: usize| metrics.grid_x(rect) + (column - start) as f32 * metrics.char_width;
            painter.rect_filled(
                Rect::from_x_y_ranges(x(first)..=x(after), rect.y_range()),
                0.0,
                p.link.gamma_multiply(0.3),
            );
        }
    }

    // La posición cuenta también los residuos de las columnas ocultas.
    let original_end = view.columns.get(end - 1).map_or(0, |column| column + 1);
    painter.text(
        rect.right_center() + Vec2::new(-6.0, 0.0),
        Align2::RIGHT_CENTER,
        residue_position(&original.rows[view.rows[index]].sequence, original_end).to_string(),
        FontId::monospace(9.5),
        p.fg_subtle,
    );

    response.on_hover_ui(|ui| {
        let residues = row
            .sequence
            .bytes()
            .filter(|base| *base != b'-' && *base != b'.')
            .count();
        // Same width rule as `on_hover_text`.
        ui.set_max_width(ui.spacing().tooltip_width);
        ui.label(trf!(
            "{}\n{} aligned columns · {} residues",
            "{}\n{} columnas alineadas · {} residuos",
            display_name,
            row.sequence.len(),
            residues
        ));
    });
}

/// Arrastrar selecciona un bloque; con Mayús se amplía el que hay.
fn select_cells(
    ui: &Ui,
    response: &egui::Response,
    metrics: &ViewerMetrics,
    settings: &mut ViewSettings,
    row: usize,
    start: usize,
    end: usize,
) {
    let (pointer, pressed, down, shift) = ui.input(|i| {
        (
            i.pointer.interact_pos(),
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.modifiers.shift,
        )
    });
    if let Some(selection) = settings.selection.as_mut() {
        selection.dragging &= down;
    }
    let Some(pointer) = pointer else { return };
    if !response.rect.y_range().contains(pointer.y) {
        return;
    }
    let x = pointer.x - metrics.grid_x(response.rect);
    let column = (start + (x.max(0.0) / metrics.char_width) as usize).min(end - 1);
    if pressed && response.is_pointer_button_down_on() && x >= 0.0 {
        let anchor = match settings.selection {
            Some(selection) if shift => selection.anchor,
            _ => (row, column),
        };
        settings.selection = Some(Selection {
            anchor,
            head: (row, column),
            dragging: true,
        });
    } else if let Some(selection) = settings.selection.as_mut()
        && selection.dragging
    {
        selection.head = (row, column);
    }
}

/// Negro o blanco, el que más se lea sobre `background`.
fn text_on(background: Color32) -> Color32 {
    let [r, g, b, _] = background.to_array().map(f32::from);
    if 0.299 * r + 0.587 * g + 0.114 * b < 110.0 {
        Color32::WHITE
    } else {
        Color32::BLACK
    }
}

fn truncate_with_ellipsis(
    painter: &egui::Painter,
    text: &str,
    font: &FontId,
    max_width: f32,
) -> String {
    if max_width <= 0.0 {
        return String::new();
    }

    let measure = |candidate: &str| {
        painter
            .layout_no_wrap(candidate.to_owned(), font.clone(), Color32::PLACEHOLDER)
            .size()
            .x
    };

    if measure(text) <= max_width {
        return text.to_owned();
    }

    // Conserva el principio y el final: los nombres de variantes suelen
    // compartir un prefijo largo y diferenciarse solo en el sufijo.
    let chars: Vec<char> = text.chars().collect();
    let count = chars.len();
    let mut low = 0;
    let mut high = count;
    while low < high {
        let middle = (low + high).div_ceil(2);
        let prefix_len = (middle / 2).max(1).min(middle);
        let suffix_len = middle - prefix_len;
        let mut candidate = String::new();
        candidate.extend(&chars[..prefix_len]);
        candidate.push('…');
        candidate.extend(&chars[count - suffix_len..]);
        if measure(&candidate) <= max_width {
            low = middle;
        } else {
            high = middle - 1;
        }
    }

    if low == 0 {
        return "…".to_owned();
    }

    let prefix_len = (low / 2).max(1).min(low);
    let suffix_len = low - prefix_len;
    let mut result = String::new();
    result.extend(&chars[..prefix_len]);
    result.push('…');
    result.extend(&chars[count - suffix_len..]);
    result
}

#[derive(Clone, Copy)]
struct ViewerColors {
    a: Color32,
    c: Color32,
    g: Color32,
    t: Color32,
    n: Color32,
    gap: Color32,
    other: Color32,
}

impl ViewerColors {
    fn for_ui(ui: &Ui) -> Self {
        let p = palette(ui);

        if ui.visuals().dark_mode {
            Self {
                a: Color32::from_rgb(0x81, 0xC7, 0x84),
                c: Color32::from_rgb(0x64, 0xB5, 0xF6),
                g: Color32::from_rgb(0xD7, 0xB0, 0x5B),
                t: Color32::from_rgb(0xE5, 0x73, 0x73),
                n: Color32::from_rgb(0xA6, 0xA6, 0xA6),
                gap: Color32::from_rgb(0x77, 0x77, 0x77),
                other: p.fg,
            }
        } else {
            Self {
                a: Color32::from_rgb(0x2E, 0x7D, 0x32),
                c: Color32::from_rgb(0x15, 0x65, 0xC0),
                g: Color32::from_rgb(0x8A, 0x61, 0x10),
                t: Color32::from_rgb(0xB2, 0x3A, 0x3A),
                n: Color32::from_rgb(0x66, 0x66, 0x66),
                gap: Color32::from_rgb(0x8A, 0x8A, 0x8A),
                other: p.fg,
            }
        }
    }

    fn base(&self, base: u8) -> Color32 {
        match base.to_ascii_uppercase() {
            b'A' => self.a,
            b'C' => self.c,
            b'G' => self.g,
            b'T' | b'U' => self.t,
            b'N' => self.n,
            b'-' | b'.' => self.gap,
            _ => self.other,
        }
    }
}

/// Construye una línea monoespaciada agrupando tramos del mismo color.
fn sequence_job(
    sequence: &[u8],
    font: &FontId,
    fallback: Color32,
    color_of: impl Fn(usize, u8) -> Color32,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    job.wrap.max_rows = 1;

    let mut run = String::new();
    let mut run_color = None;

    for (offset, &base) in sequence.iter().enumerate() {
        let color = color_of(offset, base);
        if run_color != Some(color) {
            flush_run(&mut job, &mut run, run_color, font);
            run_color = Some(color);
        }
        run.push(base as char);
    }

    flush_run(&mut job, &mut run, run_color, font);
    if job.sections.is_empty() {
        job.append(
            "",
            0.0,
            TextFormat {
                font_id: font.clone(),
                color: fallback,
                ..Default::default()
            },
        );
    }
    job
}

fn flush_run(job: &mut LayoutJob, run: &mut String, color: Option<Color32>, font: &FontId) {
    if run.is_empty() {
        return;
    }

    job.append(
        run,
        0.0,
        TextFormat {
            font_id: font.clone(),
            color: color.unwrap_or(Color32::PLACEHOLDER),
            ..Default::default()
        },
    );
    run.clear();
}

fn tree_text(tree: &MsaTree, rows: &[crate::analysis::msa::MsaRow]) -> String {
    fn append_branch(
        tree: &MsaTree,
        rows: &[crate::analysis::msa::MsaRow],
        prefix: &str,
        is_last: bool,
        output: &mut String,
    ) {
        let connector = if is_last { "└─ " } else { "├─ " };
        match tree {
            MsaTree::Leaf(index) => {
                let name = rows
                    .get(*index)
                    .map(|row| row.name.as_str())
                    .unwrap_or("sequence");
                let _ = writeln!(output, "{prefix}{connector}{name}");
            }
            MsaTree::Internal {
                left,
                right,
                height,
            } => {
                let marker = if is_last { "└┬" } else { "├┬" };
                let _ = writeln!(output, "{prefix}{marker} {height:.3}");
                let child_prefix = format!("{prefix}{}", if is_last { "   " } else { "│  " });
                append_branch(left, rows, &child_prefix, false, output);
                append_branch(right, rows, &child_prefix, true, output);
            }
        }
    }

    let mut output = String::new();
    match tree {
        MsaTree::Leaf(index) => {
            let name = rows
                .get(*index)
                .map(|row| row.name.as_str())
                .unwrap_or("sequence");
            let _ = writeln!(output, "{name}");
        }
        MsaTree::Internal { left, right, .. } => {
            append_branch(left, rows, "", false, &mut output);
            append_branch(right, rows, "", true, &mut output);
        }
    }
    output
}

#[derive(Clone, Copy)]
enum MsaExport {
    Fasta,
    Clustal,
    Phylip,
    Newick,
}

fn export_data(
    result: &MsaResult,
    format: MsaExport,
) -> (&'static str, &'static str, &'static [&'static str], String) {
    match format {
        MsaExport::Fasta => {
            let mut contents = String::new();
            for row in &result.rows {
                let _ = writeln!(contents, ">{}\n{}", row.name, row.sequence);
            }
            ("fasta", "FASTA", &["fasta", "fa", "fas"], contents)
        }
        MsaExport::Clustal => {
            let width = result
                .rows
                .iter()
                .map(|row| row.name.chars().count())
                .max()
                .unwrap_or(10)
                .clamp(10, 30);
            let mut contents = String::from("CLUSTAL W (1.83) multiple sequence alignment\n\n");
            for start in (0..result.aligned_len()).step_by(60) {
                let end = (start + 60).min(result.aligned_len());
                for row in &result.rows {
                    let _ = writeln!(
                        contents,
                        "{} {}",
                        pad_name(&row.name, width),
                        &row.sequence[start..end]
                    );
                }
                let _ = writeln!(
                    contents,
                    "{} {}\n",
                    " ".repeat(width),
                    clustal_consensus(&result.conservation[start..end])
                );
            }
            ("aln", "Clustal", &["aln", "clustal"], contents)
        }
        MsaExport::Phylip => {
            let mut contents = format!("{} {}\n", result.rows.len(), result.aligned_len());
            let mut used = HashSet::new();
            for row in &result.rows {
                let full = if row.name.is_empty() {
                    "sequence"
                } else {
                    &row.name
                };
                let mut name: String = full.chars().take(10).collect();
                let mut k = 1;
                while !used.insert(name.clone()) {
                    k += 1;
                    let suffix = k.to_string();
                    name = full.chars().take(10 - suffix.len()).collect::<String>() + &suffix;
                }
                let _ = writeln!(contents, "{name:<10} {}", row.sequence);
            }
            ("phy", "PHYLIP", &["phy", "phylip"], contents)
        }
        MsaExport::Newick => {
            let names: Vec<String> = result.rows.iter().map(|row| row.name.clone()).collect();
            (
                "nwk",
                "Newick",
                &["nwk", "newick", "tree"],
                format!(
                    "[Guide tree (UPGMA) built from pairwise distances; not a phylogeny.]\n{}",
                    result.tree.to_newick(&names)
                ),
            )
        }
    }
}

fn pad_name(name: &str, width: usize) -> String {
    let count = name.chars().count();
    if count > width {
        let truncated: String = name.chars().take(width.saturating_sub(1)).collect();
        format!("{truncated}…")
    } else {
        format!("{name:<width$}")
    }
}

fn clustal_consensus(conservation: &[f32]) -> String {
    conservation
        .iter()
        .map(|value| {
            if *value >= 0.999 {
                '*'
            } else if *value >= 0.7 {
                ':'
            } else if *value >= 0.5 {
                '.'
            } else {
                ' '
            }
        })
        .collect()
}

fn export_alignment(
    status: &mut Option<String>,
    error: &mut Option<String>,
    result: &MsaResult,
    format: MsaExport,
) {
    let (extension, filter_name, filters, contents) = export_data(result, format);

    // El Newick es el árbol guía, no una filogenia: el nombre del archivo lo dice.
    let (title, stem) = match format {
        MsaExport::Newick => (
            tr!("Export UPGMA guide tree", "Exportar árbol guía UPGMA"),
            "guide_tree_upgma",
        ),
        _ => (
            tr!(
                "Export multiple alignment",
                "Exportar alineamiento múltiple"
            ),
            result.rows.first().map_or("", |row| row.name.as_str()),
        ),
    };

    crate::ui::alignment_results_page::export_text(
        title,
        stem,
        "msa",
        extension,
        filter_name,
        filters,
        &contents,
        status,
        error,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::alignment::AlignmentConfig;
    use crate::analysis::msa::{MsaInput, progressive};
    use crate::model::SeqKind;

    fn sample() -> MsaResult {
        let inputs = [
            MsaInput {
                name: "alpha".to_owned(),
                sequence: "ACGT".to_owned(),
                kind: SeqKind::Dna,
            },
            MsaInput {
                name: "beta".to_owned(),
                sequence: "ACGT".to_owned(),
                kind: SeqKind::Dna,
            },
            MsaInput {
                name: "gamma".to_owned(),
                sequence: "ACGT".to_owned(),
                kind: SeqKind::Dna,
            },
        ];
        progressive(&inputs, AlignmentConfig::dna_global()).expect("sample MSA")
    }

    #[test]
    fn fasta_export_contains_every_row() {
        let contents = export_data(&sample(), MsaExport::Fasta).3;
        assert!(contents.contains(">alpha\nACGT"));
        assert!(contents.contains(">gamma\nACGT"));
    }

    #[test]
    fn phylip_export_has_header_and_rows() {
        let contents = export_data(&sample(), MsaExport::Phylip).3;
        let mut lines = contents.lines();
        assert_eq!(lines.next(), Some("3 4"));
        let first_row = lines.next().expect("first PHYLIP row");
        assert!(first_row.ends_with("ACGT"));
        assert!(first_row.len() >= 11);
    }

    #[test]
    fn phylip_export_keeps_truncated_names_unique() {
        let inputs = ["A", "B", "C"].map(|suffix| MsaInput {
            name: format!("sample_long_{suffix}"),
            sequence: "ACGT".to_owned(),
            kind: SeqKind::Dna,
        });
        let result = progressive(&inputs, AlignmentConfig::dna_global()).expect("MSA");
        let contents = export_data(&result, MsaExport::Phylip).3;
        let mut names: Vec<&str> = contents.lines().skip(1).map(|line| &line[..11]).collect();
        names.sort_unstable();
        assert_eq!(names, ["sample_lo2 ", "sample_lo3 ", "sample_lon "]);
    }

    #[test]
    fn clustal_export_contains_consensus() {
        let contents = export_data(&sample(), MsaExport::Clustal).3;
        assert!(contents.starts_with("CLUSTAL W"));
        assert!(contents.contains("ACGT"));
        assert!(contents.contains("****"));
    }

    #[test]
    fn tree_text_lists_every_sequence() {
        let result = sample();
        let text = tree_text(&result.tree, &result.rows);
        for row in &result.rows {
            assert!(text.contains(&row.name), "missing {} in {text}", row.name);
        }
    }

    #[test]
    fn newick_export_ends_with_semicolon() {
        let contents = export_data(&sample(), MsaExport::Newick).3;
        assert!(contents.ends_with(';'));
    }

    #[test]
    fn newick_export_states_it_is_a_guide_tree() {
        let contents = export_data(&sample(), MsaExport::Newick).3;
        assert!(contents.starts_with("[Guide tree (UPGMA)"));
        assert!(contents.contains("not a phylogeny"));
        assert!(contents.ends_with(';'));
    }

    #[test]
    fn page_bases_snaps_to_tens_and_respects_the_cap() {
        assert_eq!(page_bases(7), 7);
        assert_eq!(page_bases(25), 20);
        assert_eq!(page_bases(97), 90);
        assert_eq!(page_bases(500), VIEWER_MAX_BASES_PER_PAGE);
    }

    #[test]
    fn block_count_covers_the_final_partial_block() {
        assert_eq!(block_count(0, 90), 0);
        assert_eq!(block_count(90, 90), 1);
        assert_eq!(block_count(91, 90), 2);
        assert_eq!(block_count(306, 90), 4);
    }

    #[test]
    fn residue_positions_ignore_alignment_gaps() {
        let sequence = "A-CG--T";
        assert_eq!(residue_position(sequence, 0), 0);
        assert_eq!(residue_position(sequence, 4), 3);
        assert_eq!(residue_position(sequence, 8), 4);
    }

    #[test]
    fn the_msa_rows_announce_themselves() {
        use egui_kittest::kittest::Queryable;
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let result = sample();
        let mut settings = ViewSettings::default();
        let view = View::new(&result, &settings);
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(900.0, 400.0))
            .with_context_setup(crate::ui::fonts::setup)
            .with_accessibility_check(false)
            .build_ui(move |ui| {
                let metrics = ViewerMetrics::for_ui(ui);
                let p = palette(ui);
                draw_alignment_block(ui, &metrics, &result, &view, &mut settings, 0, 4, &p);
            });
        harness.run();
        harness.get_by_label_contains("Consensus, columns 1 to 4, 3 sequences");
        harness.get_by_label_contains("Aligned sequence alpha, 4 columns, 0 gaps");
        harness.get_by_label_contains("Conservation, columns 1 to 4, mean 100%");
        harness.get_by_label_contains("Alignment ruler, columns 1 to 4");
    }

    fn protein() -> MsaResult {
        let rows = [("alpha", "LKGW"), ("beta", "LKGF"), ("gamma", "LRAW")].map(|(n, s)| {
            crate::analysis::msa::MsaRow {
                name: n.to_owned(),
                sequence: s.to_owned(),
            }
        });
        crate::analysis::msa::from_aligned(rows.into(), SeqKind::Protein).expect("MSA")
    }

    #[test]
    fn the_color_mode_changes_the_residue_colors() {
        let result = protein();
        let mut settings = ViewSettings::default();
        let view = View::new(&result, &settings);
        // Una proteína arranca en Clustal X.
        let clustal = view.cell_color(&settings, 0, b'L');
        assert_eq!(clustal, Some(Color32::from_rgb(128, 179, 230)));
        settings.coloring = Some(ColorMode::Scheme(Scheme::Zappo));
        assert_eq!(
            view.cell_color(&settings, 0, b'L'),
            Some(Color32::from_rgb(255, 175, 175))
        );
        settings.coloring = Some(ColorMode::Kind);
        assert_eq!(view.cell_color(&settings, 0, b'L'), None);
    }

    #[test]
    fn hidden_columns_and_selection_shape_what_is_exported_and_copied() {
        let result = protein();
        let settings = ViewSettings {
            hidden_columns: BTreeSet::from([1]),
            hidden_rows: BTreeSet::from([0]),
            ..ViewSettings::default()
        };
        let view = View::new(&result, &settings);
        let exported = export_data(&view.result, MsaExport::Fasta).3;
        assert_eq!(exported, ">beta\nLGF\n>gamma\nLAW\n");
        let selection = Selection {
            anchor: (1, 2),
            head: (1, 1),
            dragging: false,
        };
        assert_eq!(view.selection_fasta(selection), ">gamma\nAW\n");
    }

    #[test]
    fn dragging_over_two_rows_selects_a_block() {
        use egui_kittest::kittest::Queryable;
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1200.0, 700.0))
            .with_context_setup(crate::ui::fonts::setup)
            .with_accessibility_check(false)
            .build_ui_state(
                |ui, state| {
                    show(ui, state);
                },
                MsaResultsState::new(protein()),
            );
        harness.run();
        let first = harness
            .get_by_label_contains("Aligned sequence alpha")
            .rect();
        let second = harness
            .get_by_label_contains("Aligned sequence beta")
            .rect();
        let from = first.center();
        let to = egui::pos2(from.x, second.center().y);
        harness.drag_at(from);
        harness.run();
        harness.hover_at(to);
        harness.run();
        harness.drop_at(to);
        harness.run();
        let selection = harness.state().settings.selection.expect("selection");
        assert_eq!(selection.rows(), 0..=1);
    }

    #[test]
    fn the_quality_strip_is_hidden_by_default_and_can_be_shown() {
        use egui_kittest::kittest::Queryable;
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1200.0, 700.0))
            .with_context_setup(crate::ui::fonts::setup)
            .with_accessibility_check(false)
            .build_ui_state(
                |ui, state| {
                    show(ui, state);
                },
                MsaResultsState::new(protein()),
            );
        harness.run();
        assert!(
            harness
                .query_by_label_contains("Quality, columns")
                .is_none()
        );
        harness.get_by_label("Quality").click();
        harness.run();
        harness.get_by_label_contains("Quality, columns 1 to 4");
    }
}
