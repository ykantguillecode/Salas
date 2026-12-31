//! Plugins: programas externos que transforman una secuencia (JSON por stdin y stdout).
//! Se ejecutan sin shell ni argumentos, con un entorno mínimo (sin credenciales) y solo
//! si el usuario habilitó esa ruta y ese contenido. Su salida es un dato no fiable.

use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::i18n::Lang;
use crate::model::{SeqKind, Topology, edit};

const TIMEOUT: Duration = Duration::from_secs(60);
const MAX_MANIFEST: u64 = 64 * 1024;
/// Margen de salida, aparte de los residuos, para nombre, aviso y el propio JSON.
const MAX_EXTRA_OUTPUT: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plugin {
    pub name: String,
    pub name_es: Option<String>,
    pub description: String,
    /// Absoluta y sin enlaces simbólicos.
    pub exec: PathBuf,
    pub manifest: PathBuf,
    /// Huella del ejecutable al descubrirlo.
    pub hash: u64,
}

/// Lo que el usuario habilitó: esa ruta con ese contenido.
// shortcut: la huella usa `DefaultHasher` (no es criptográfica y puede cambiar al actualizar
// Rust, lo que solo vuelve a deshabilitar) y no cubre ficheros que el ejecutable cargue;
// pasar a SHA-256 si entra una dependencia que lo traiga.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnabledPlugin {
    pub exec: PathBuf,
    pub hash: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PluginError {
    NoManifest,
    BadManifest(String),
    UnknownSchema(u32),
    MissingExec(PathBuf),
}

impl PluginError {
    pub fn message(&self) -> String {
        match self {
            Self::NoManifest => tr!("No plugin.json.", "No hay plugin.json.").to_owned(),
            Self::BadManifest(why) => {
                trf!("Invalid plugin.json: {why}", "plugin.json no válido: {why}")
            }
            Self::UnknownSchema(n) => {
                trf!(
                    "Unknown plugin schema {n}.",
                    "Esquema de plugin {n} desconocido."
                )
            }
            Self::MissingExec(path) => trf!(
                "No executable at {}.",
                "No hay un ejecutable en {}.",
                path.display()
            ),
        }
    }
}

pub struct Request {
    pub name: String,
    pub kind: SeqKind,
    pub topology: Topology,
    pub residues: String,
    /// (inicio, longitud); puede cruzar el origen.
    pub selection: Option<(usize, usize)>,
}

#[derive(Debug)]
pub struct Response {
    pub residues: String,
    pub name: Option<String>,
    pub notice: Option<String>,
}

impl Plugin {
    pub fn label(&self) -> String {
        match &self.name_es {
            Some(es) if crate::i18n::lang() == Lang::Es => es.clone(),
            _ => self.name.clone(),
        }
    }

    pub fn enabled_entry(&self) -> EnabledPlugin {
        EnabledPlugin {
            exec: self.exec.clone(),
            hash: self.hash,
        }
    }

    pub fn is_enabled(&self, enabled: &[EnabledPlugin]) -> bool {
        enabled.contains(&self.enabled_entry())
    }

    /// `is_enabled` contra lo que hay ahora en disco, justo antes de ejecutar.
    pub fn may_run(&self, enabled: &[EnabledPlugin]) -> bool {
        fingerprint(&self.exec).is_some_and(|hash| {
            enabled
                .iter()
                .any(|e| e.exec == self.exec && e.hash == hash)
        })
    }
}

fn fingerprint(path: &Path) -> Option<u64> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::fs::read(path).ok()?.hash(&mut hasher);
    Some(hasher.finish())
}

/// La carpeta de plugins de la configuración y las que añadió el usuario.
pub fn search_dirs(extra: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = crate::config::config_path("plugins").into_iter().collect();
    dirs.extend(extra.iter().cloned());
    dirs
}

/// Lee `<dir>/<nombre>/plugin.json`; los manifiestos rotos se devuelven aparte.
pub fn discover(dirs: &[PathBuf]) -> (Vec<Plugin>, Vec<(PathBuf, PluginError)>) {
    let (mut plugins, mut errors) = (Vec::<Plugin>::new(), Vec::new());
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut folders: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .collect();
        folders.sort();
        for folder in folders {
            match load(&folder) {
                Ok(plugin) => {
                    if !plugins.iter().any(|p| p.manifest == plugin.manifest) {
                        plugins.push(plugin);
                    }
                }
                Err(error) => errors.push((folder, error)),
            }
        }
    }
    (plugins, errors)
}

fn load(folder: &Path) -> Result<Plugin, PluginError> {
    #[derive(Deserialize)]
    struct Manifest {
        name: String,
        name_es: Option<String>,
        #[serde(default)]
        description: String,
        exec: PathBuf,
        kind: String,
    }

    let bad = |why: &dyn std::fmt::Display| PluginError::BadManifest(why.to_string());
    let manifest = folder.join("plugin.json");
    let meta = std::fs::metadata(&manifest).map_err(|_| PluginError::NoManifest)?;
    if !meta.is_file() || meta.len() > MAX_MANIFEST {
        return Err(bad(&tr!(
            "not a regular file under 64 KiB",
            "no es un fichero normal de menos de 64 KiB"
        )));
    }
    let text = std::fs::read_to_string(&manifest).map_err(|e| bad(&e))?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|e| bad(&e))?;
    let schema = value["schema"].as_u64().ok_or_else(|| bad(&"schema"))?;
    if schema != 1 {
        return Err(PluginError::UnknownSchema(
            u32::try_from(schema).unwrap_or(u32::MAX),
        ));
    }
    let m: Manifest = serde_json::from_value(value).map_err(|e| bad(&e))?;
    if m.kind != "sequence-transform" {
        return Err(bad(&format!("kind: {}", clean(&m.kind))));
    }
    // `join` con una ruta absoluta la deja tal cual; nunca se busca en el PATH.
    let joined = folder.join(&m.exec);
    let missing = || PluginError::MissingExec(joined.clone());
    let exec = std::fs::canonicalize(&joined).map_err(|_| missing())?;
    if !crate::analysis::external_align::is_executable(&exec) {
        return Err(missing());
    }
    let hash = fingerprint(&exec).ok_or_else(missing)?;
    Ok(Plugin {
        name: clean(&m.name),
        name_es: m.name_es.as_deref().map(clean),
        description: clean(&m.description),
        exec,
        manifest,
        hash,
    })
}

/// Texto ajeno que se va a mostrar: sin caracteres de control y acotado.
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(500)
        .collect()
}

/// Ejecuta el plugin. Bloquea hasta 60 s; llámalo desde un hilo, no desde el frame.
pub fn run(plugin: &Plugin, request: &Request) -> Result<Response, String> {
    run_within(plugin, request, TIMEOUT)
}

// shortcut: al vencer el plazo solo se mata el proceso lanzado, no los que él haya creado;
// usar grupos de procesos si algún plugin deja huérfanos.
fn run_within(plugin: &Plugin, request: &Request, timeout: Duration) -> Result<Response, String> {
    let input = serde_json::json!({
        "schema": 1,
        "name": request.name,
        "kind": match request.kind {
            SeqKind::Dna => "dna",
            SeqKind::Rna => "rna",
            SeqKind::Protein => "protein",
        },
        "topology": match request.topology {
            Topology::Linear => "linear",
            Topology::Circular => "circular",
        },
        "residues": request.residues,
        "selection": request.selection.map(|(start, len)| {
            serde_json::json!({ "start": start, "len": len })
        }),
    })
    .to_string()
        + "\n";

    let mut command = Command::new(&plugin.exec);
    command.env_clear();
    for name in ["PATH", "HOME", "LANG", "LC_ALL", "TMPDIR", "SystemRoot"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    if let Some(folder) = plugin.manifest.parent() {
        command.current_dir(folder);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            trf!(
                "Could not start the plugin: {e}",
                "No se pudo arrancar el plugin: {e}"
            )
        })?;

    // En hilos: un plugin que no lea o que no cierre su salida no nos bloquea.
    let limit = request.residues.len() * 4 + MAX_EXTRA_OUTPUT;
    let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
    std::thread::spawn(move || {
        if let Some(mut stdin) = stdin {
            // Puede salir sin leerlo todo; lo que cuenta es su respuesta.
            let _ = stdin.write_all(input.as_bytes());
        }
    });
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(stdout) = stdout {
            let _ = stdout.take(limit as u64 + 1).read_to_end(&mut bytes);
        }
        let _ = tx.send(bytes);
    });

    let deadline = Instant::now() + timeout;
    let mut kill = |error: &str| {
        let _ = child.kill();
        let _ = child.wait();
        error.to_owned()
    };
    let late = tr!(
        "The plugin exceeded the time limit.",
        "El plugin superó el tiempo máximo."
    );
    let Ok(output) = rx.recv_timeout(timeout) else {
        return Err(kill(late));
    };
    if output.len() > limit {
        return Err(kill(tr!(
            "The plugin produced too much output.",
            "El plugin devolvió demasiados datos."
        )));
    }
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => break status,
            None if Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(late.to_owned());
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };

    let value: Option<serde_json::Value> = serde_json::from_slice(&output).ok();
    if let Some(error) = value.as_ref().and_then(|v| v["error"].as_str()) {
        return Err(clean(error));
    }
    if !status.success() {
        return Err(trf!(
            "The plugin failed ({status}).",
            "El plugin falló ({status})."
        ));
    }
    let invalid = || {
        tr!(
            "The plugin returned an unreadable response.",
            "El plugin devolvió una respuesta ilegible."
        )
        .to_owned()
    };
    let mut value = value.ok_or_else(invalid)?;
    let serde_json::Value::String(residues) = value["residues"].take() else {
        return Err(invalid());
    };
    // `sanitize` descarta lo que no sea un residuo: si cambia la longitud, sobraba algo.
    if residues.is_empty() || edit::sanitize(request.kind, &residues).len() != residues.len() {
        return Err(tr!(
            "The plugin returned an empty sequence or invalid residues.",
            "El plugin devolvió una secuencia vacía o con residuos no válidos."
        )
        .to_owned());
    }
    if residues.len() > request.residues.len() * 4 {
        return Err(tr!(
            "The plugin returned a sequence more than 4 times longer than the document.",
            "El plugin devolvió una secuencia más de 4 veces más larga que el documento."
        )
        .to_owned());
    }
    let text = |key: &str| {
        value[key]
            .as_str()
            .map(clean)
            .filter(|s| !s.trim().is_empty())
    };
    Ok(Response {
        name: text("name"),
        notice: text("notice"),
        residues,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("salas-plugin-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // macOS resuelve /var a /private/var.
        std::fs::canonicalize(dir).unwrap()
    }

    #[cfg(unix)]
    /// Plugin falso en `<root>/<name>/` con un script de shell como ejecutable.
    pub(crate) fn fake(root: &Path, name: &str, body: &str) -> PathBuf {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        manifest(
            &dir,
            r#"{"schema":1,"name":"Fake","name_es":"Falso","exec":"./run.sh","kind":"sequence-transform"}"#,
        );
        let exec = dir.join("run.sh");
        std::fs::write(&exec, format!("#!/bin/sh\n{body}\n")).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exec, std::fs::Permissions::from_mode(0o755)).unwrap();
        exec
    }

    fn manifest(dir: &Path, text: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("plugin.json"), text).unwrap();
    }

    #[cfg(unix)]
    fn only(root: &Path) -> Plugin {
        discover(&[root.to_owned()]).0.remove(0)
    }

    #[cfg(unix)]
    fn request(residues: &str) -> Request {
        Request {
            name: "x".to_owned(),
            kind: SeqKind::Dna,
            topology: Topology::Linear,
            residues: residues.to_owned(),
            selection: Some((1, 2)),
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_valid_manifest_is_discovered() {
        let root = temp("valid");
        fake(&root, "a", "true");
        let (plugins, errors) = discover(std::slice::from_ref(&root));
        assert!(errors.is_empty());
        assert_eq!(plugins[0].label(), "Fake");
        crate::i18n::set_lang(Lang::Es);
        assert_eq!(plugins[0].label(), "Falso");
        crate::i18n::set_lang(Lang::En);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_manifest_with_an_unknown_schema_is_reported_not_discovered() {
        let root = temp("schema");
        manifest(&root.join("a"), r#"{"schema":7}"#);
        let (plugins, errors) = discover(std::slice::from_ref(&root));
        assert!(plugins.is_empty());
        assert_eq!(errors[0].1, PluginError::UnknownSchema(7));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_manifest_pointing_to_a_missing_exec_is_reported() {
        let root = temp("noexec");
        manifest(
            &root.join("a"),
            r#"{"schema":1,"name":"a","exec":"./nope","kind":"sequence-transform"}"#,
        );
        let (plugins, errors) = discover(std::slice::from_ref(&root));
        assert!(plugins.is_empty());
        assert!(matches!(errors[0].1, PluginError::MissingExec(_)));
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn a_broken_manifest_does_not_hide_the_valid_ones() {
        let root = temp("broken");
        manifest(&root.join("a"), "{not json");
        fake(&root, "b", "true");
        let (plugins, errors) = discover(std::slice::from_ref(&root));
        assert_eq!(plugins.len(), 1);
        assert!(matches!(errors[0].1, PluginError::BadManifest(_)));
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn the_exec_path_is_resolved_against_the_manifest_folder() {
        let root = temp("resolve");
        let exec = fake(&root, "a", "true");
        assert_eq!(only(&root).exec, exec);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn a_plugin_returning_invalid_residues_is_an_error() {
        let root = temp("invalid");
        for (i, out) in [
            r#"{"residues":"AC!T"}"#,
            r#"{"residues":""}"#,
            r#"{"residues":"AAAAAAAAAAAAAAAAA"}"#,
            "garbage",
        ]
        .into_iter()
        .enumerate()
        {
            let case = root.join(i.to_string());
            fake(&case, "a", &format!("echo '{out}'"));
            assert!(run(&only(&case), &request("ACGT")).is_err(), "{out}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn a_plugin_returning_an_error_object_shows_its_message() {
        let root = temp("error");
        fake(&root, "a", "echo '{\"error\":\"needs a CDS\"}'; exit 1");
        assert_eq!(
            run(&only(&root), &request("ACGT")).unwrap_err(),
            "needs a CDS"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn a_plugin_gets_the_request_on_stdin_and_no_extra_environment() {
        let root = temp("stdin");
        // `CARGO_MANIFEST_DIR` está en el entorno de los tests: no debe llegar.
        fake(
            &root,
            "a",
            "[ -z \"$CARGO_MANIFEST_DIR\" ] || exit 3\ngrep '\"len\":2' | grep -q '\"start\":1' && echo '{\"residues\":\"TT\",\"name\":\"n\"}'",
        );
        let response = run(&only(&root), &request("ACGT")).unwrap();
        assert_eq!(
            (response.residues.as_str(), response.name.as_deref()),
            ("TT", Some("n"))
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn a_hung_or_flooding_plugin_is_stopped() {
        let root = temp("hung");
        for (name, body) in [("slow", "exec sleep 30"), ("flood", "exec yes")] {
            let case = root.join(name);
            fake(&case, "a", body);
            let started = Instant::now();
            let timeout = Duration::from_secs(2);
            assert!(run_within(&only(&case), &request("ACGT"), timeout).is_err());
            assert!(started.elapsed() < Duration::from_secs(10));
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn a_plugin_is_disabled_until_the_user_enables_its_exact_path() {
        let root = temp("enable");
        let exec = fake(&root, "a", "true");
        let plugin = only(&root);
        assert!(!plugin.is_enabled(&[]) && !plugin.may_run(&[]));
        let enabled = [plugin.enabled_entry()];
        assert!(plugin.is_enabled(&enabled) && plugin.may_run(&enabled));
        // El mismo camino con otro contenido vuelve a estar deshabilitado.
        std::fs::write(&exec, "#!/bin/sh\nfalse\n").unwrap();
        assert!(!plugin.may_run(&enabled));
        assert!(!only(&root).is_enabled(&enabled));
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn moving_the_executable_disables_the_plugin_again() {
        let root = temp("move");
        fake(&root, "a", "true");
        let enabled = [only(&root).enabled_entry()];
        std::fs::rename(root.join("a"), root.join("b")).unwrap();
        assert!(!only(&root).is_enabled(&enabled));
        let _ = std::fs::remove_dir_all(root);
    }
}
