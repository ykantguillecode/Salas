//! Diálogo «Plugins…»: lista lo encontrado y ejecuta, uno a la vez, lo habilitado.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui::{self, RichText};

use crate::services::plugins::{self, Plugin, PluginError, Request, Response};
use crate::ui::seqview::DocId;
use crate::ui::settings;
use crate::ui::theme::{palette, spacing};
use crate::ui::window_frame::{DialogResponse, WindowFrame};

#[derive(Default)]
pub struct PluginsDialogState {
    pub open: bool,
    pub(crate) plugins: Vec<Plugin>,
    errors: Vec<(PathBuf, PluginError)>,
    job: Option<Job>,
}

struct Job {
    rx: Receiver<Result<Response, String>>,
    label: String,
    doc: DocId,
    revision: u64,
}

pub struct Finished {
    pub label: String,
    /// Documento del que salió la petición y su revisión al pedirla.
    pub doc: DocId,
    pub revision: u64,
    pub result: Result<Response, String>,
}

impl PluginsDialogState {
    pub fn open(&mut self) {
        self.open = true;
        self.reload();
    }

    fn reload(&mut self) {
        let dirs = plugins::search_dirs(&settings::current().plugin_dirs);
        (self.plugins, self.errors) = plugins::discover(&dirs);
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// Lanza el plugin `index` en un hilo, solo si sigue habilitado y no hay otro en marcha.
    pub fn start(
        &mut self,
        index: usize,
        request: Request,
        doc: DocId,
        revision: u64,
    ) -> Result<(), String> {
        let Some(plugin) = self.plugins.get(index).filter(|_| self.job.is_none()) else {
            return Ok(());
        };
        if !plugin.may_run(&settings::current().enabled_plugins) {
            return Err(tr!(
                "This plugin is not enabled, or its executable changed. Enable it in Settings.",
                "Este plugin no está habilitado o su ejecutable ha cambiado. Habilítalo en Ajustes."
            )
            .to_owned());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (label, plugin) = (plugin.label(), plugin.clone());
        std::thread::spawn(move || {
            let _ = tx.send(plugins::run(&plugin, &request));
        });
        self.job = Some(Job {
            rx,
            label,
            doc,
            revision,
        });
        Ok(())
    }

    /// Se llama en cada frame, también con el diálogo cerrado.
    pub fn poll(&mut self, ctx: &egui::Context) -> Option<Finished> {
        let job = self.job.as_ref()?;
        let result = match job.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(200));
                return None;
            }
            Err(TryRecvError::Disconnected) => {
                Err(tr!("The plugin was interrupted.", "El plugin se interrumpió.").to_owned())
            }
        };
        let job = self.job.take()?;
        Some(Finished {
            label: job.label,
            doc: job.doc,
            revision: job.revision,
            result,
        })
    }

    /// Devuelve el índice del plugin que el usuario pide ejecutar.
    pub fn show(&mut self, ctx: &egui::Context, has_document: bool) -> Option<usize> {
        if !self.open {
            return None;
        }
        let width = (ctx.content_rect().width() - 40.0).clamp(360.0, 600.0);
        let response: DialogResponse<Option<usize>> = WindowFrame::show_modal(
            ctx,
            egui::Id::NULL.with("plugins_dialog"),
            "Plugins",
            width,
            |ui| self.body(ui, has_document),
        );
        if response.close_requested || response.inner.is_some() {
            self.open = false;
        }
        response.inner
    }

    fn body(&mut self, ui: &mut egui::Ui, has_document: bool) -> Option<usize> {
        let enabled = settings::current().enabled_plugins;
        if ui.button(tr!("Reload", "Recargar")).clicked() {
            self.reload();
        }
        if let Some(job) = &self.job {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(trf!("Running {}…", "Ejecutando {}…", job.label));
            });
        }
        if self.plugins.is_empty() {
            ui.weak(tr!(
                "No plugins found. Settings > Files shows where to put them.",
                "No hay plugins. Ajustes > Archivos indica dónde ponerlos."
            ));
        }
        if !has_document {
            ui.weak(tr!(
                "Open a sequence to run a plugin.",
                "Abre una secuencia para ejecutar un plugin."
            ));
        }

        let mut chosen = None;
        egui::ScrollArea::vertical()
            .max_height((ui.ctx().content_rect().height() - 240.0).max(120.0))
            .show(ui, |ui| {
                for (index, plugin) in self.plugins.iter().enumerate() {
                    ui.separator();
                    let on = plugin.is_enabled(&enabled);
                    ui.horizontal(|ui| {
                        let ready = on && has_document && !self.busy();
                        if ui
                            .add_enabled(ready, egui::Button::new(tr!("Run", "Ejecutar")))
                            .clicked()
                        {
                            chosen = Some(index);
                        }
                        ui.vertical(|ui| {
                            ui.strong(plugin.label());
                            ui.label(&plugin.description);
                            ui.weak(plugin.exec.display().to_string());
                            if !on {
                                ui.weak(tr!(
                                    "Disabled. Enable it in Settings > Files.",
                                    "Deshabilitado. Habilítalo en Ajustes > Archivos."
                                ));
                            }
                        });
                    });
                }
                for (folder, error) in &self.errors {
                    ui.add_space(spacing::SP_SM);
                    ui.label(
                        RichText::new(format!("{}: {}", folder.display(), error.message()))
                            .color(palette(ui).warning),
                    );
                }
            });
        chosen
    }
}
