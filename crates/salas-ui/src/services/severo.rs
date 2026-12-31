//! Envío de la sesión abierta al buzón de Severo (`<datos de Severo>/inbox/`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::session::{self, AncestorBlob, StoredDocument};

/// Carpeta de datos de Severo. `None` si no se puede determinar.
pub fn data_dir() -> Option<PathBuf> {
    let env = std::env::var_os("SEVERO_DATA").map(PathBuf::from);
    data_dir_from(env.as_deref(), dirs::data_dir().as_deref())
}

/// `SEVERO_DATA` manda (su carpeta padre); si no, `severo` en la carpeta de datos del sistema.
fn data_dir_from(env: Option<&Path>, system: Option<&Path>) -> Option<PathBuf> {
    match env.filter(|path| !path.as_os_str().is_empty()) {
        Some(path) => path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(Path::to_owned),
        None => system.map(|dir| dir.join("severo")),
    }
}

/// Escribe la sesión en `<data_dir>/inbox/<id>.grsx`. Crea `inbox/` si falta.
pub fn send(
    documents: &[StoredDocument],
    active: Option<usize>,
    ancestors: &[AncestorBlob],
) -> Result<PathBuf, String> {
    send_to(data_dir().as_deref(), documents, active, ancestors)
}

fn send_to(
    folder: Option<&Path>,
    documents: &[StoredDocument],
    active: Option<usize>,
    ancestors: &[AncestorBlob],
) -> Result<PathBuf, String> {
    // Nunca se crea la carpeta de Severo: sin ella nadie leería el buzón.
    let folder = folder.filter(|dir| dir.is_dir()).ok_or_else(|| {
        tr!(
            "Severo is not installed or has never been run.",
            "Severo no está instalado o no se ha ejecutado nunca."
        )
        .to_owned()
    })?;
    let inbox = folder.join("inbox");
    let fail = |e: std::io::Error| format!("{}: {e}", inbox.display());
    std::fs::create_dir_all(&inbox).map_err(fail)?;

    let name = unique_name();
    let target = inbox.join(format!("{name}.grsx"));
    // Severo ignora `.grsx.tmp`; el renombrado publica el fichero entero.
    let temporary = inbox.join(format!("{name}.grsx.tmp"));
    session::save_session(&temporary, documents, active, ancestors).map_err(|e| e.to_string())?;
    if let Err(error) = std::fs::rename(&temporary, &target) {
        let _ = std::fs::remove_file(&temporary);
        return Err(fail(error));
    }
    Ok(target)
}

/// No es un UUID v4 (no hay crate): instante, proceso y contador bastan para un buzón local.
fn unique_name() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let unique = (u64::from(std::process::id()) << 32) | NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{nanos:016x}{unique:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::seqview::{Document, StoredDocumentExt};

    fn documents() -> Vec<StoredDocument> {
        let sequence = crate::model::Sequence::new_empty(crate::model::SeqKind::Dna);
        vec![StoredDocument::from_document(&Document::new(sequence))]
    }

    fn temp(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("salas-severo-{label}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn data_dir_prefers_the_parent_of_severo_data() {
        let system = Some(Path::new("/system"));
        assert_eq!(
            data_dir_from(Some(Path::new("/x/severo/db.sqlite")), system),
            Some(PathBuf::from("/x/severo"))
        );
        assert_eq!(
            data_dir_from(None, system),
            Some(PathBuf::from("/system/severo"))
        );
        assert_eq!(data_dir_from(None, None), None);
    }

    #[test]
    fn sending_to_a_missing_severo_folder_is_an_error() {
        let missing = temp("missing").join("severo");
        assert!(send_to(Some(&missing), &documents(), None, &[]).is_err());
        assert!(!missing.exists());
    }

    #[test]
    fn send_creates_the_inbox_and_leaves_no_tmp_file() {
        let dir = temp("inbox");
        let path = send_to(Some(&dir), &documents(), Some(0), &[]).unwrap();
        let entries: Vec<_> = std::fs::read_dir(dir.join("inbox"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(entries, std::slice::from_ref(&path));
        assert_eq!(session::load_session(&path).unwrap().documents.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn two_sends_in_the_same_millisecond_get_different_names() {
        let names: std::collections::HashSet<_> = (0..1000).map(|_| unique_name()).collect();
        assert_eq!(names.len(), 1000);
    }
}
