//! Diálogo «Árbol filogenético»: método, modelo de distancia y réplicas.

use eframe::egui;

use crate::analysis::msa::MsaRow;
use crate::analysis::phylo::bootstrap::Method;
use crate::analysis::phylo::distance::{DnaModel, ProteinModel};
use crate::model::SeqKind;
use crate::ui::job::PhyloJob;
use crate::ui::layout;
use crate::ui::overlay;
use crate::ui::theme::{palette, spacing};
use crate::ui::window_frame::{DialogResponse, WindowFrame};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    NeighborJoining,
    Upgma,
    Parsimony,
}

impl Choice {
    fn label(self) -> &'static str {
        match self {
            Self::NeighborJoining => "Neighbor joining",
            Self::Upgma => "UPGMA",
            Self::Parsimony => tr!("Parsimony", "Parsimonia"),
        }
    }
}

fn dna_label(model: DnaModel) -> &'static str {
    match model {
        DnaModel::P => tr!("p-distance", "Distancia p"),
        DnaModel::Jc69 => "Jukes-Cantor",
        DnaModel::K2p => "K2P",
        DnaModel::F84 => "F84",
    }
}

fn protein_label(model: ProteinModel) -> &'static str {
    match model {
        ProteinModel::P => tr!("p-distance", "Distancia p"),
        ProteinModel::Kimura => "Kimura",
    }
}

pub struct PhyloDialogState {
    pub open: bool,
    method: Choice,
    dna_model: DnaModel,
    protein_model: ProteinModel,
    /// 0 = sin bootstrap.
    replicates: usize,
    rows: Vec<MsaRow>,
    kind: SeqKind,
    /// Origen del alineamiento.
    source: String,
}

impl Default for PhyloDialogState {
    fn default() -> Self {
        Self {
            open: false,
            method: Choice::NeighborJoining,
            dna_model: DnaModel::K2p,
            protein_model: ProteinModel::Kimura,
            replicates: 100,
            rows: Vec::new(),
            kind: SeqKind::Dna,
            source: String::new(),
        }
    }
}

impl PhyloDialogState {
    pub fn open_for(&mut self, rows: Vec<MsaRow>, kind: SeqKind, source: String) {
        *self = Self {
            open: true,
            rows,
            kind,
            source,
            ..Self::default()
        };
    }

    fn job(&self) -> PhyloJob {
        let protein = self.kind == SeqKind::Protein;
        let method = match self.method {
            Choice::NeighborJoining if protein => {
                Method::ProteinNeighborJoining(self.protein_model)
            }
            Choice::NeighborJoining => Method::NeighborJoining(self.dna_model),
            Choice::Upgma if protein => Method::ProteinUpgma(self.protein_model),
            Choice::Upgma => Method::Upgma(self.dna_model),
            Choice::Parsimony => Method::Parsimony,
        };
        PhyloJob {
            rows: self.rows.clone(),
            kind: self.kind,
            method,
            replicates: self.replicates,
            seed: 1,
            source: self.source.clone(),
        }
    }

    /// Devuelve el trabajo a lanzar cuando el usuario acepta.
    pub(crate) fn show(&mut self, ctx: &egui::Context) -> Option<PhyloJob> {
        if !self.open {
            return None;
        }
        let response: DialogResponse<Option<bool>> = WindowFrame::show_modal(
            ctx,
            egui::Id::NULL.with("phylo_dialog"),
            tr!("Phylogenetic tree", "Árbol filogenético"),
            overlay::dialog_width(ctx, 420.0),
            |ui| self.body(ui),
        );
        let mut choice = response.inner;
        if choice.is_none() && response.close_requested {
            choice = Some(false);
        }
        let accepted = choice?;
        self.open = false;
        accepted.then(|| self.job())
    }

    /// `Some(true)` al aceptar, `Some(false)` al cancelar.
    fn body(&mut self, ui: &mut egui::Ui) -> Option<bool> {
        ui.label(trf!(
            "{} sequences from “{}”",
            "{} secuencias de «{}»",
            self.rows.len(),
            self.source
        ));
        ui.add_space(spacing::SP_SM);
        egui::Grid::new("phylo_grid")
            .spacing([spacing::SP_MD, spacing::SP_XS])
            .show(ui, |ui| {
                ui.label(tr!("Method", "Método"));
                ui.horizontal(|ui| {
                    for choice in [Choice::NeighborJoining, Choice::Upgma, Choice::Parsimony] {
                        ui.radio_value(&mut self.method, choice, choice.label());
                    }
                });
                ui.end_row();

                if self.method != Choice::Parsimony {
                    ui.label(tr!("Distance model", "Modelo de distancia"));
                    ui.horizontal(|ui| {
                        if self.kind == SeqKind::Protein {
                            for model in [ProteinModel::P, ProteinModel::Kimura] {
                                let label = protein_label(model);
                                ui.radio_value(&mut self.protein_model, model, label);
                            }
                        } else {
                            for model in [DnaModel::P, DnaModel::Jc69, DnaModel::K2p, DnaModel::F84]
                            {
                                ui.radio_value(&mut self.dna_model, model, dna_label(model));
                            }
                        }
                    });
                    ui.end_row();
                }

                let label = ui.label(tr!("Bootstrap replicates", "Réplicas de bootstrap"));
                ui.add(egui::DragValue::new(&mut self.replicates).range(0..=1000))
                    .labelled_by(label.id);
                ui.end_row();
            });

        let warning = palette(ui).warning;
        if self.method == Choice::Parsimony && self.rows.len() > 20 {
            ui.colored_label(
                warning,
                tr!(
                    "With more than 20 sequences the heuristic search can be slow and may miss the best tree.",
                    "Con más de 20 secuencias la búsqueda heurística puede ser lenta y no dar con el mejor árbol."
                ),
            );
        }
        let enough = self.rows.len() >= 3;
        if !enough {
            ui.colored_label(
                warning,
                tr!(
                    "At least three sequences are needed.",
                    "Hacen falta al menos tres secuencias."
                ),
            );
        }
        ui.add_space(spacing::SP_MD);
        let reason = tr!(
            "At least three sequences are needed.",
            "Hacen falta al menos tres secuencias."
        );
        let (accept, secondary) = layout::action_bar(
            ui,
            tr!("Build tree", "Construir árbol"),
            (!enough).then_some(reason),
            &[tr!("Cancel", "Cancelar")],
        );
        if accept {
            Some(true)
        } else {
            secondary.first().copied().unwrap_or(false).then_some(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};

    fn rows(count: usize) -> Vec<MsaRow> {
        (0..count)
            .map(|index| MsaRow {
                name: format!("t{index}"),
                sequence: "ACGT".to_owned(),
            })
            .collect()
    }

    #[test]
    fn the_dialog_refuses_fewer_than_three_sequences() {
        let mut state = PhyloDialogState::default();
        state.open_for(rows(2), SeqKind::Dna, "x".to_owned());
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(800.0, 600.0))
            .with_context_setup(crate::ui::fonts::setup)
            .with_accessibility_check(false)
            .build_ui_state(
                |ui, state: &mut PhyloDialogState| {
                    state.show(ui.ctx());
                },
                state,
            );
        harness.run();
        harness.get_by_label("At least three sequences are needed.");
        let button = harness.get_by_label("Build tree");
        assert!(button.accesskit_node().is_disabled());
    }

    #[test]
    fn the_dialog_builds_a_job_with_the_chosen_model_and_replicates() {
        let mut state = PhyloDialogState::default();
        state.open_for(rows(3), SeqKind::Dna, "x".to_owned());
        state.dna_model = DnaModel::Jc69;
        state.replicates = 7;
        let job = state.job();
        assert_eq!(job.method, Method::NeighborJoining(DnaModel::Jc69));
        assert_eq!((job.replicates, job.rows.len()), (7, 3));
        state.kind = SeqKind::Protein;
        assert_eq!(
            state.job().method,
            Method::ProteinNeighborJoining(ProteinModel::Kimura)
        );
    }
}
