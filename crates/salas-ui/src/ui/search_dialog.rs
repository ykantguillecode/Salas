//! Diálogo para buscar en UniProt y NCBI y abrir lo encontrado.

use std::sync::mpsc::TryRecvError;
use std::time::Duration;

use eframe::egui::{self, RichText};

use crate::services::{FetchJob, Hit, SearchJob, Source, entrez, uniprot};
use crate::ui::theme::{palette, spacing};
use crate::ui::window_frame::{DialogResponse, WindowFrame};

const LIMIT: usize = 25;

#[derive(Default)]
pub struct SearchDialogState {
    pub open: bool,
    source: Source,
    query: String,
    hits: Vec<Hit>,
    /// Base de la que salieron `hits`: el selector puede haber cambiado.
    hits_source: Source,
    /// Consulta sin resultados de la última búsqueda.
    no_results: Option<String>,
    search: Option<SearchJob>,
    fetch: Option<FetchJob>,
    error: Option<String>,
    /// Accesión de UniProt de la que se pidió predecir la estructura.
    pub predict: Option<String>,
}

pub struct Downloaded {
    pub suggested_name: String,
    pub text: String,
}

fn source_label(source: Source) -> &'static str {
    match source {
        Source::UniProt => "UniProt",
        Source::Nucleotide => tr!("NCBI nucleotide", "Nucleótidos del NCBI"),
        Source::Protein => tr!("NCBI protein", "Proteínas del NCBI"),
    }
}

fn lost() -> String {
    tr!(
        "The request was interrupted.",
        "La petición se interrumpió."
    )
    .to_owned()
}

impl SearchDialogState {
    pub fn open(&mut self) {
        *self = Self {
            open: true,
            source: self.source,
            ..Self::default()
        };
    }

    fn poll(&mut self) -> Option<Downloaded> {
        if let Some(job) = &self.search {
            let result = match job.rx.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(lost())),
            };
            if let Some(result) = result {
                self.hits_source = job.source;
                let query = job.query.clone();
                self.search = None;
                match result {
                    Ok(hits) => {
                        self.no_results = hits.is_empty().then_some(query);
                        self.hits = hits;
                    }
                    Err(error) => self.error = Some(error),
                }
            }
        }
        let result = match self.fetch.as_ref()?.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(lost()),
        };
        self.fetch = None;
        match result {
            Ok((suggested_name, text)) => {
                self.open = false;
                Some(Downloaded {
                    suggested_name,
                    text,
                })
            }
            Err(error) => {
                self.error = Some(error);
                None
            }
        }
    }

    /// Devuelve el texto descargado y su nombre cuando llega; la app lo importa.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<Downloaded> {
        if !self.open {
            return None;
        }
        let downloaded = self.poll();
        if !self.open {
            return downloaded;
        }
        let width = (ctx.content_rect().width() - 40.0).clamp(360.0, 640.0);

        let response: DialogResponse<()> = WindowFrame::show_modal(
            ctx,
            egui::Id::NULL.with("search_dialog"),
            tr!("Search UniProt and NCBI", "Buscar en UniProt y NCBI"),
            width,
            |ui| self.body(ui),
        );
        if response.close_requested {
            self.open = false;
        }
        if self.search.is_some() || self.fetch.is_some() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        downloaded
    }

    fn body(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for source in [Source::UniProt, Source::Nucleotide, Source::Protein] {
                ui.selectable_value(&mut self.source, source, source_label(source));
            }
        });
        ui.add_space(spacing::SP_SM);

        let busy = self.search.is_some() || self.fetch.is_some();
        let mut submit = false;
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text(tr!(
                        "Accession, gene or protein",
                        "Accesión, gen o proteína"
                    ))
                    .desired_width(300.0),
            );
            submit = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ready = !busy && !self.query.trim().is_empty();
            submit |= ui
                .add_enabled(ready, egui::Button::new(tr!("Search", "Buscar")))
                .clicked();
            submit &= ready;
            if busy {
                ui.spinner();
            }
        });
        if submit {
            let query = self.query.trim();
            self.search = Some(match self.source {
                Source::UniProt => uniprot::search(query, LIMIT),
                db => entrez::search(db, query, LIMIT),
            });
            self.hits.clear();
            self.no_results = None;
            self.error = None;
        }

        if let Some(error) = &self.error {
            ui.label(RichText::new(error).color(palette(ui).warning));
        }
        if let Some(query) = &self.no_results {
            ui.weak(trf!(
                "No results for {query}.",
                "Sin resultados para {query}."
            ));
        }
        if let Some(job) = &self.fetch {
            ui.weak(trf!("Downloading {}…", "Descargando {}…", job.accession));
        }

        let mut chosen = None;
        let mut predict = None;
        egui::ScrollArea::vertical()
            .max_height((ui.ctx().content_rect().height() - 240.0).max(120.0))
            .show(ui, |ui| {
                for hit in &self.hits {
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!busy, egui::Button::new(tr!("Open", "Abrir")))
                            .clicked()
                        {
                            chosen = Some(hit.accession.clone());
                        }
                        if self.hits_source == Source::UniProt
                            && ui
                                .button(tr!("Predict structure", "Predecir estructura"))
                                .clicked()
                        {
                            predict = Some(hit.accession.clone());
                        }
                        ui.vertical(|ui| {
                            let length = hit.length.map_or(String::new(), |n| {
                                let unit = if self.hits_source == Source::Nucleotide {
                                    "nt"
                                } else {
                                    "aa"
                                };
                                format!(" · {n} {unit}")
                            });
                            ui.strong(format!("{}{length}", hit.accession));
                            ui.label(&hit.name);
                            ui.weak(&hit.description);
                        });
                    });
                }
            });
        if predict.is_some() {
            self.predict = predict;
            self.open = false;
        }
        if let Some(accession) = chosen {
            self.fetch = Some(match self.hits_source {
                Source::UniProt => uniprot::fetch(&accession),
                db => entrez::fetch(db, &accession),
            });
            self.error = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn search_dialog_labels_follow_the_language() {
        assert_eq!(source_label(Source::Protein), "NCBI protein");
        crate::i18n::set_lang(crate::i18n::Lang::Es);
        assert_eq!(source_label(Source::Protein), "Proteínas del NCBI");
        crate::i18n::set_lang(crate::i18n::Lang::En);
    }

    #[test]
    fn the_dialog_shows_the_error_from_a_failed_search() {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Err("no network here".to_owned())).unwrap();
        let mut state = SearchDialogState::default();
        state.open();
        state.search = Some(SearchJob {
            rx,
            query: "P69905".to_owned(),
            source: Source::UniProt,
        });
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(700.0, 600.0))
            .with_context_setup(crate::ui::fonts::setup)
            .with_accessibility_check(false)
            .build_ui_state(
                |ui, state: &mut SearchDialogState| {
                    state.show(ui.ctx());
                },
                state,
            );
        harness.run();
        harness.get_by_label("no network here");
        assert!(harness.state().search.is_none());
    }
}
