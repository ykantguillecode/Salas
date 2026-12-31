//! `salas search-provider`: búsqueda desde KRunner y GNOME Shell por el bus de sesión.

use std::collections::HashMap;
use std::path::PathBuf;

use zbus::zvariant::Value;

use crate::desktop_search::{Found, search_paths, search_roots};

// Los mismos valores van en los ficheros de packaging/.
const BUS_NAME: &str = "io.github.ykantguillecode.Salas.SearchProvider";
const GNOME_PATH: &str = "/io/github/ykantguillecode/Salas/SearchProvider";
const KRUNNER_PATH: &str = "/krunner";

const LIMIT: usize = 20;
// Con menos letras casi todo coincide y cada tecla recorre las carpetas.
const MIN_QUERY: usize = 3;

type Dict = HashMap<String, Value<'static>>;
/// id, texto, icono, tipo, relevancia y propiedades.
type KRunnerMatch = (String, String, String, i32, f64, Dict);

/// Las recientes de Salas y ~/Documents.
fn provider_roots() -> Vec<PathBuf> {
    // El recorrido empieza por el final: ~/Documents no agota el tope antes que las recientes.
    let mut roots: Vec<PathBuf> = dirs::document_dir().into_iter().collect();
    roots.extend(search_roots());
    roots
}

// shortcut: cada consulta relee los ficheros; cachear por fecha si se nota lento al teclear.
fn search(query: &str, roots: &[PathBuf]) -> Vec<Found> {
    let query = query.trim();
    if query.chars().count() < MIN_QUERY {
        return Vec::new();
    }
    search_paths(query, roots, LIMIT)
}

/// El id lleva todo lo que se muestra: el servicio no guarda estado entre llamadas.
/// shortcut: las rutas que no son UTF-8 se omiten; codificarlas si aparecen.
fn result_id(found: &Found) -> Option<String> {
    Some(serde_json::json!([found.path.to_str()?, found.name, found.len]).to_string())
}

fn parse_id(id: &str) -> Option<Found> {
    let (path, name, len): (String, String, usize) = serde_json::from_str(id).ok()?;
    Some(Found {
        path: path.into(),
        name,
        len,
    })
}

fn description(found: &Found) -> String {
    let len = found.len;
    let residues = trn!(
        len,
        "{len} residue",
        "{len} residues",
        "{len} residuo",
        "{len} residuos"
    );
    format!("{residues} · {}", found.path.display())
}

fn text(value: impl Into<String>) -> Value<'static> {
    Value::from(value.into())
}

fn krunner_matches(query: &str, roots: &[PathBuf]) -> Vec<KRunnerMatch> {
    let wanted = query.trim().to_lowercase();
    search(query, roots)
        .iter()
        .filter_map(|found| {
            // 100 y 30: coincidencia exacta y posible en KRunner.
            let (kind, relevance) = if found.name.to_lowercase() == wanted {
                (100, 1.0)
            } else {
                (30, 0.7)
            };
            let properties = Dict::from([("subtext".into(), text(description(found)))]);
            Some((
                result_id(found)?,
                found.name.clone(),
                "salas".into(),
                kind,
                relevance,
                properties,
            ))
        })
        .collect()
}

fn result_set(terms: &[String], roots: &[PathBuf]) -> Vec<String> {
    search(&terms.join(" "), roots)
        .iter()
        .filter_map(result_id)
        .collect()
}

fn result_metas(ids: &[String]) -> Vec<Dict> {
    ids.iter()
        .filter_map(|id| {
            let found = parse_id(id)?;
            Some(Dict::from([
                ("id".into(), text(id.as_str())),
                ("description".into(), text(description(&found))),
                ("name".into(), text(found.name)),
                ("gicon".into(), text("salas")),
            ]))
        })
        .collect()
}

/// Fichero que abre un id. Cualquiera del bus puede mandar uno: la ruta absoluta
/// evita que `salas` la tome por un subcomando.
fn launch_target(id: &str) -> Option<PathBuf> {
    let path = parse_id(id)?.path;
    (path.is_absolute() && path.is_file()).then_some(path)
}

/// `salas [fichero]`, sin shell.
fn launch(file: Option<PathBuf>) {
    let spawned =
        std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(file).spawn());
    match spawned {
        Ok(mut child) => {
            // Recoge el proceso al cerrarse para no dejar zombis.
            std::thread::spawn(move || child.wait());
        }
        Err(error) => eprintln!("salas: {error}"),
    }
}

struct KRunner;

#[zbus::interface(name = "org.kde.krunner1")]
impl KRunner {
    fn actions(&self) -> Vec<(String, String, String)> {
        Vec::new()
    }

    #[zbus(name = "Match")]
    fn matches(&self, query: &str) -> Vec<KRunnerMatch> {
        krunner_matches(query, &provider_roots())
    }

    fn run(&self, match_id: &str, _action_id: &str) {
        if let Some(path) = launch_target(match_id) {
            launch(Some(path));
        }
    }
}

struct Gnome;

#[zbus::interface(name = "org.gnome.Shell.SearchProvider2")]
impl Gnome {
    fn get_initial_result_set(&self, terms: Vec<String>) -> Vec<String> {
        result_set(&terms, &provider_roots())
    }

    fn get_subsearch_result_set(&self, _previous: Vec<String>, terms: Vec<String>) -> Vec<String> {
        result_set(&terms, &provider_roots())
    }

    fn get_result_metas(&self, identifiers: Vec<String>) -> Vec<Dict> {
        result_metas(&identifiers)
    }

    fn activate_result(&self, identifier: &str, _terms: Vec<String>, _timestamp: u32) {
        if let Some(path) = launch_target(identifier) {
            launch(Some(path));
        }
    }

    fn launch_search(&self, _terms: Vec<String>, _timestamp: u32) {
        launch(None);
    }
}

/// Atiende en el bus de sesión hasta que se cierra la conexión.
pub fn serve_search_provider() -> Result<(), String> {
    let connection = zbus::blocking::connection::Builder::session()
        .and_then(|b| b.serve_at(KRUNNER_PATH, KRunner))
        .and_then(|b| b.serve_at(GNOME_PATH, Gnome))
        .and_then(|b| b.name(BUS_NAME))
        .and_then(|b| b.build())
        .map_err(|e| format!("D-Bus: {e}"))?;
    for message in zbus::blocking::MessageIterator::from(connection) {
        if message.is_err() {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Type;

    #[test]
    fn responses_match_the_search_and_have_the_dbus_shapes() {
        let root = std::env::temp_dir().join(format!("salas-provider-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        // Un nombre hostil: solo es texto.
        let file = root.join("$(x) 'a'.fa");
        std::fs::write(&file, ">Insulin\nACGT\n").unwrap();
        let roots = [root.clone()];

        assert!(krunner_matches("in", &roots).is_empty());
        let matches = krunner_matches("insul", &roots);
        assert_eq!(matches.len(), 1);
        assert_eq!((matches[0].1.as_str(), matches[0].3), ("Insulin", 30));
        assert_eq!(krunner_matches("insulin", &roots)[0].3, 100);

        let ids = result_set(&["insu".into()], &roots);
        assert_eq!(ids, [matches[0].0.clone()]);
        let metas = result_metas(&[ids[0].clone(), "basura".into()]);
        assert_eq!(metas.len(), 1);
        assert_eq!(metas[0]["name"], text("Insulin"));
        assert_eq!(metas[0]["id"], text(ids[0].as_str()));
        assert_eq!(launch_target(&ids[0]), Some(file));

        assert_eq!(launch_target(r#"["search","x",1]"#), None);
        assert_eq!(launch_target(r#"["/no/existe.fa","x",1]"#), None);

        assert_eq!(Vec::<KRunnerMatch>::SIGNATURE.to_string(), "a(sssida{sv})");
        assert_eq!(Vec::<Dict>::SIGNATURE.to_string(), "aa{sv}");
        std::fs::remove_dir_all(root).unwrap();
    }
}
