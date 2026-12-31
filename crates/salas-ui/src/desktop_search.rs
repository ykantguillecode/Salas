//! Búsqueda de secuencias por nombre o accession en carpetas (`salas search`).

use std::path::{Path, PathBuf};

use crate::{formats, session};

// shortcut: recorrido sin índice con topes fijos; indexar si las carpetas reales los superan.
const MAX_DEPTH: usize = 3;
const MAX_FILES: usize = 5000;
const MAX_FILE_SIZE: u64 = 10 * 1024 * 1024;

pub struct Found {
    pub path: PathBuf,
    pub name: String,
    pub len: usize,
}

/// Carpetas de los proyectos, ficheros y sesiones recientes.
pub fn search_roots() -> Vec<PathBuf> {
    let list = |name: &str| -> Vec<PathBuf> {
        crate::config::config_path(name)
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|text| text.lines().map(PathBuf::from).collect())
            .unwrap_or_default()
    };
    let mut roots = list("recent_projects.txt");
    for file in list("recent_files.txt")
        .into_iter()
        .chain(list("recent_sessions.txt"))
    {
        roots.extend(file.parent().map(Path::to_owned));
    }
    roots.sort();
    roots.dedup();
    roots
}

/// Busca secuencias cuyo nombre o accession contenga `query`, en `roots`.
pub fn search_paths(query: &str, roots: &[PathBuf], limit: usize) -> Vec<Found> {
    let query = query.to_lowercase();
    let mut pending: Vec<(PathBuf, usize)> = roots.iter().map(|r| (r.clone(), 0)).collect();
    // Las raíces pueden solaparse: cada fichero se lee una vez.
    let mut seen = std::collections::HashSet::new();
    let mut found = Vec::new();

    while let Some((folder, depth)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(folder) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            if found.len() >= limit || seen.len() >= MAX_FILES {
                found.truncate(limit);
                return found;
            }
            // `file_type` no sigue enlaces: sin ciclos.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() {
                if depth < MAX_DEPTH {
                    pending.push((path, depth + 1));
                }
            } else if kind.is_file()
                && entry.metadata().is_ok_and(|m| m.len() <= MAX_FILE_SIZE)
                && seen.insert(path.clone())
            {
                matches_in(&path, &query, &mut found);
            }
        }
    }
    found.truncate(limit);
    found
}

fn matches_in(path: &Path, query: &str, found: &mut Vec<Found>) {
    let extension = formats::lowercase_extension(path);
    let sequences: Vec<_> = if extension == session::SESSION_EXTENSION {
        session::load_session(path)
            .map(|s| s.documents.into_iter().map(|d| d.data.sequence).collect())
            .unwrap_or_default()
    } else if formats::openable_extensions().contains(&extension.as_str())
        && !formats::READ_EXTENSIONS.contains(&extension.as_str())
    {
        formats::read_imported_path(path)
            .map(|s| s.into_iter().map(|i| i.sequence).collect())
            .unwrap_or_default()
    } else {
        return;
    };
    for sequence in sequences {
        if sequence.name.to_lowercase().contains(query)
            || sequence.meta.accession.to_lowercase().contains(query)
        {
            found.push(Found {
                path: path.to_owned(),
                len: sequence.len(),
                name: sequence.name,
            });
        }
    }
}

pub fn to_json(found: &[Found]) -> String {
    let list: Vec<_> = found
        .iter()
        .map(|f| {
            serde_json::json!({
                "path": f.path.to_string_lossy(),
                "name": f.name,
                "length": f.len,
            })
        })
        .collect();
    serde_json::Value::Array(list).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_matches_name_or_accession_once_per_file() {
        let root = std::env::temp_dir().join(format!("salas-search-{}", std::process::id()));
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/a.fa"), ">Insulin\nACGT\n").unwrap();
        std::fs::write(
            root.join("b.gb"),
            "LOCUS       other   4 bp    DNA     linear SYN 01-JAN-2020\nACCESSION   NM_123\nORIGIN\n        1 acgt\n//\n",
        )
        .unwrap();
        let roots = [root.clone(), root.join("sub")];

        let by_name = search_paths("insul", &roots, 10);
        assert_eq!(by_name.len(), 1);
        assert_eq!((by_name[0].name.as_str(), by_name[0].len), ("Insulin", 4));
        assert_eq!(search_paths("nm_123", &roots, 10).len(), 1);
        assert!(search_paths("insul", &roots, 0).is_empty());
        assert!(to_json(&by_name).contains("\"length\":4"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
