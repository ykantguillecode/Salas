#[macro_use]
extern crate salas_i18n;

pub use salas_i18n::{config, i18n, time};

pub use salas_core::{analysis, export, features, formats, model, report};

mod desktop_search;
#[cfg(target_os = "linux")]
mod search_provider;
mod services;
pub use salas_session as session;
#[cfg(test)]
mod session_tests;
mod thumbnail;
mod ui;

pub use desktop_search::{Found, search_paths, search_roots, to_json};
#[cfg(target_os = "linux")]
pub use search_provider::serve_search_provider;
pub use thumbnail::thumbnail_png;

use eframe::egui;
use std::path::PathBuf;

/// Aplica los ajustes del usuario (idioma incluido) en los subcomandos sin ventana.
pub fn load_cli_settings() {
    ui::settings::set_current(ui::settings::load().0);
}

/// Ayuda de la línea de órdenes.
pub fn cli_usage() -> &'static str {
    tr!(
        "Usage:\n  salas [file]\n  salas thumbnail [-s size] <input> <output.png>\n  salas search <query>\n  salas search-provider (Linux)",
        "Uso:\n  salas [fichero]\n  salas thumbnail [-s tamaño] <entrada> <salida.png>\n  salas search <consulta>\n  salas search-provider (Linux)"
    )
}

/// Abre la ventana principal de Salas y bloquea hasta que se cierra.
pub fn run(icon: egui::IconData) -> eframe::Result {
    run_with_file(icon, None)
}

/// Como `run`, abriendo `path` al arrancar.
pub fn run_with_file(icon: egui::IconData, path: Option<PathBuf>) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            // Arranque amplio; el primer frame lo ajusta al 90 % del monitor.
            .with_inner_size([1400.0, 900.0])
            .with_min_inner_size([900.0, 600.0])
            .with_decorations(false)
            .with_transparent(true)
            .with_app_id("salas") // = StartupWMClass del .desktop
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native(
        "Salas",
        options,
        Box::new(move |cc| {
            ui::fonts::setup(&cc.egui_ctx);
            ui::theme::setup_text_styles(&cc.egui_ctx);
            // Install dark + light visuals, then let the settings decide.
            cc.egui_ctx.set_visuals_of(
                egui::Theme::Dark,
                ui::theme::visuals_for_theme(ui::theme::Theme::Dark),
            );
            cc.egui_ctx.set_visuals_of(
                egui::Theme::Light,
                ui::theme::visuals_for_theme(ui::theme::Theme::Light),
            );
            ui::theme::apply_rounding(&cc.egui_ctx);
            let (user_settings, warning) = ui::settings::load();
            let choice = user_settings.theme;
            let (scale, animations) = (user_settings.ui_scale, user_settings.animations);
            ui::settings::set_current(user_settings);
            ui::settings::apply_theme(&cc.egui_ctx, choice);
            ui::settings::apply_scale(&cc.egui_ctx, scale);
            ui::settings::apply_animations(&cc.egui_ctx, animations);
            ui::theme::watch_system_theme(cc.egui_ctx.clone());
            egui_extras::install_image_loaders(&cc.egui_ctx);
            let mut app = ui::app::Salas::default();
            if let Some(path) = path {
                app.open_initial_path(path);
            }
            // El aviso de los ajustes manda sobre el de la apertura.
            if warning.is_some() {
                app.notice = warning;
            }
            app.rounded_window = true;
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn tr_macro_works_across_crates() {
        use salas_i18n::i18n::{Lang, set_lang};
        let n = 2;
        let plural = || trn!(n, "{n} file", "{n} files", "{n} archivo", "{n} archivos");
        set_lang(Lang::En);
        assert_eq!(tr!("Undo", "Deshacer"), "Undo");
        assert_eq!(trf!("Saved {n}", "Guardado {n}"), "Saved 2");
        assert_eq!(plural(), "2 files");
        set_lang(Lang::Es);
        assert_eq!(tr!("Undo", "Deshacer"), "Deshacer");
        assert_eq!(trf!("Saved {n}", "Guardado {n}"), "Guardado 2");
        assert_eq!(plural(), "2 archivos");
    }
}
