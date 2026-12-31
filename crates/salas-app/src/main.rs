#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

const SEARCH_LIMIT: usize = 50;

fn app_icon() -> eframe::egui::IconData {
    let img = image::load_from_memory(include_bytes!("../../../assets/logo/salas-256.png"))
        .expect("el logo embebido es un PNG válido")
        .into_rgba8();
    let (width, height) = img.dimensions();
    eframe::egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    }
}

#[derive(Debug, PartialEq)]
enum Action {
    Gui(Option<PathBuf>),
    Thumbnail {
        size: u32,
        input: PathBuf,
        output: PathBuf,
    },
    Search(String),
    SearchProvider,
    Help,
}

/// `None` si los argumentos de un subcomando no cuadran.
fn parse_args(args: &[OsString]) -> Option<Action> {
    match args.first().and_then(|a| a.to_str()) {
        Some("thumbnail") => {
            let mut size = 256;
            let mut paths = Vec::new();
            let mut rest = args[1..].iter();
            while let Some(arg) = rest.next() {
                if arg == "-s" {
                    size = rest.next()?.to_str()?.parse().ok()?;
                } else {
                    paths.push(PathBuf::from(arg));
                }
            }
            let [input, output] = <[PathBuf; 2]>::try_from(paths).ok()?;
            Some(Action::Thumbnail {
                size,
                input,
                output,
            })
        }
        Some("search") => {
            let words: Vec<_> = args[1..].iter().map(|a| a.to_string_lossy()).collect();
            let query = words.join(" ");
            (!query.trim().is_empty()).then_some(Action::Search(query))
        }
        Some("search-provider") => (args.len() == 1).then_some(Action::SearchProvider),
        Some("--help" | "-h") => Some(Action::Help),
        // Cualquier otra cosa es un fichero a abrir (%f del .desktop).
        _ => Some(Action::Gui(args.first().map(PathBuf::from))),
    }
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let action = parse_args(&args);
    if !matches!(action, Some(Action::Gui(_))) {
        salas_ui::load_cli_settings();
    }
    let result = match action {
        Some(Action::Gui(path)) => {
            salas_ui::run_with_file(app_icon(), path).map_err(|e| e.to_string())
        }
        Some(Action::Thumbnail {
            size,
            input,
            output,
        }) => salas_ui::thumbnail_png(&input, size).and_then(|png| {
            std::fs::write(&output, png).map_err(|e| format!("{}: {e}", output.display()))
        }),
        Some(Action::Search(query)) => {
            let found = salas_ui::search_paths(&query, &salas_ui::search_roots(), SEARCH_LIMIT);
            writeln!(std::io::stdout(), "{}", salas_ui::to_json(&found)).map_err(|e| e.to_string())
        }
        #[cfg(target_os = "linux")]
        Some(Action::SearchProvider) => salas_ui::serve_search_provider(),
        #[cfg(not(target_os = "linux"))]
        Some(Action::SearchProvider) => Err(salas_ui::cli_usage().to_owned()),
        Some(Action::Help) => {
            writeln!(std::io::stdout(), "{}", salas_ui::cli_usage()).map_err(|e| e.to_string())
        }
        None => Err(salas_ui::cli_usage().to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn app_icon_is_256_rgba() {
        let icon = app_icon();
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
    }

    #[test]
    fn thumbnail_args_parse_size_and_paths() {
        assert_eq!(
            parse_args(&args(&["thumbnail", "-s", "128", "a.gb", "b.png"])),
            Some(Action::Thumbnail {
                size: 128,
                input: "a.gb".into(),
                output: "b.png".into(),
            })
        );
        assert_eq!(parse_args(&args(&["thumbnail", "a.gb"])), None);
        assert_eq!(parse_args(&args(&["thumbnail", "-s", "x", "a", "b"])), None);
    }

    #[test]
    fn search_provider_takes_no_arguments() {
        assert_eq!(
            parse_args(&args(&["search-provider"])),
            Some(Action::SearchProvider)
        );
        assert_eq!(parse_args(&args(&["search-provider", "x"])), None);
    }

    #[test]
    fn a_bare_path_is_treated_as_a_file_to_open() {
        assert_eq!(
            parse_args(&args(&["/tmp/x.gb"])),
            Some(Action::Gui(Some("/tmp/x.gb".into())))
        );
        assert_eq!(parse_args(&[]), Some(Action::Gui(None)));
    }
}
