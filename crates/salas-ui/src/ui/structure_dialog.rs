//! Diálogo «Predecir estructura 3D»: AlphaFold DB o ESMFold en NVIDIA NIM.

use std::sync::mpsc::TryRecvError;
use std::time::Duration;

use eframe::egui::{self, RichText};

use crate::services::alphafold::{self, Found, PredictionJob};
use crate::services::nim;
use crate::ui::settings;
use crate::ui::theme::{palette, spacing};
use crate::ui::window_frame::{DialogResponse, WindowFrame};

#[derive(Default)]
pub struct StructureDialogState {
    pub open: bool,
    accession: String,
    /// Proteína del documento; vacía al venir del buscador.
    sequence: String,
    /// El usuario acepta que la secuencia salga hacia NVIDIA.
    confirmed: bool,
    job: Option<PredictionJob>,
    error: Option<String>,
}

impl StructureDialogState {
    pub fn open_for(&mut self, sequence: &str) {
        *self = Self {
            open: true,
            sequence: sequence.to_owned(),
            ..Self::default()
        };
    }

    /// Abre el diálogo ya descargando el modelo de `accession`.
    pub fn fetch_accession(&mut self, accession: &str) {
        *self = Self {
            open: true,
            accession: accession.to_owned(),
            job: Some(alphafold::by_accession(accession)),
            ..Self::default()
        };
    }

    fn poll(&mut self) -> Option<Found> {
        let result = match self.job.as_ref()?.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(tr!(
                "The request was interrupted.",
                "La petición se interrumpió."
            )
            .to_owned()),
        };
        self.job = None;
        match result {
            Ok(found) => {
                self.open = false;
                Some(found)
            }
            Err(error) => {
                self.error = Some(error);
                None
            }
        }
    }

    /// Devuelve el modelo cuando llega; la app lo abre en el visor.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<Found> {
        if !self.open {
            return None;
        }
        let found = self.poll();
        if !self.open {
            return found;
        }
        let width = (ctx.content_rect().width() - 40.0).clamp(360.0, 480.0);
        let response: DialogResponse<()> = WindowFrame::show_modal(
            ctx,
            egui::Id::NULL.with("structure_dialog"),
            tr!("Predict 3D structure", "Predecir estructura 3D"),
            width,
            |ui| self.body(ui),
        );
        if response.close_requested {
            self.open = false;
            self.job = None;
        }
        if self.job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        found
    }

    fn body(&mut self, ui: &mut egui::Ui) {
        let idle = self.job.is_none();
        let mut job = None;

        ui.strong("AlphaFold DB");
        ui.horizontal(|ui| {
            let label = ui.label(tr!("UniProt accession", "Accesión de UniProt"));
            ui.add(egui::TextEdit::singleline(&mut self.accession).desired_width(120.0))
                .labelled_by(label.id);
            let ready = idle && !self.accession.trim().is_empty();
            if ui
                .add_enabled(ready, egui::Button::new(tr!("Get model", "Obtener modelo")))
                .clicked()
            {
                job = Some(alphafold::by_accession(&self.accession));
            }
        });

        if !self.sequence.is_empty() {
            if ui
                .add_enabled(
                    idle,
                    egui::Button::new(tr!(
                        "Search by exact sequence",
                        "Buscar por secuencia exacta"
                    )),
                )
                .clicked()
            {
                job = Some(alphafold::by_sequence(&self.sequence));
            }
            ui.weak(tr!(
                "The sequence is sent to EMBL-EBI.",
                "La secuencia se envía a EMBL-EBI."
            ));

            ui.separator();
            ui.strong("ESMFold (NVIDIA NIM)");
            let key = settings::current().nvidia_api_key;
            let has_key = !key.is_empty();
            if !has_key {
                ui.weak(tr!(
                    "Add your NVIDIA API key in Settings, Files, to use this option.",
                    "Añade tu clave de API de NVIDIA en Ajustes, Archivos, para usar esta opción."
                ));
            }
            ui.add_enabled(
                has_key,
                egui::Checkbox::new(
                    &mut self.confirmed,
                    tr!(
                        "The sequence will be sent to NVIDIA. Do not send unpublished or confidential sequences.",
                        "La secuencia se enviará a NVIDIA. No envíes secuencias sin publicar ni confidenciales."
                    ),
                ),
            );
            if ui
                .add_enabled(
                    idle && has_key && self.confirmed,
                    egui::Button::new(tr!("Predict with ESMFold", "Predecir con ESMFold")),
                )
                .clicked()
            {
                job = Some(nim::esmfold(&key, &self.sequence));
            }
        }

        if job.is_some() {
            self.job = job;
            self.error = None;
        }
        ui.add_space(spacing::SP_SM);
        if let Some(job) = &self.job {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(trf!(
                    "Waiting for the model of {}…",
                    "Esperando el modelo de {}…",
                    job.label
                ));
            });
        }
        if let Some(error) = &self.error {
            ui.label(RichText::new(error).color(palette(ui).warning));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};

    #[test]
    fn without_a_key_the_nim_option_is_disabled_and_explained() {
        let mut state = StructureDialogState::default();
        state.open_for("MKA");
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(700.0, 600.0))
            .with_context_setup(crate::ui::fonts::setup)
            .with_accessibility_check(false)
            .build_ui_state(
                |ui, state: &mut StructureDialogState| {
                    state.show(ui.ctx());
                },
                state,
            );
        harness.run();
        harness.get_by_label("Add your NVIDIA API key in Settings, Files, to use this option.");
        let button = harness.get_by_label("Predict with ESMFold");
        assert!(button.accesskit_node().is_disabled());
    }
}
