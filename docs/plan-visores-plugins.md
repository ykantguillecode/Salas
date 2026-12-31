# Plan: visores, conectores y plugins

Rama `feat/visores-y-plugins`. Este documento es la única fuente para los agentes
que implementen las tareas: cada tarea es autocontenida y se hace **en secuencia**
(memoria limitada, y varias tocan los mismos ficheros de `salas-ui`).

Antes de empezar cualquier tarea, lee `CLAUDE.md` de la raíz. Reglas que se aplican
a todas las tareas y que no se repiten en cada una:

- Rust 2024, egui/eframe 0.37. Workspace `salas-i18n -> salas-core -> salas-session -> salas-ui -> salas-app`; las dependencias solo van hacia abajo.
- Todo texto visible con `tr!` / `trf!` / `trn!`. Un caché de texto traducido lleva `crate::i18n::Lang` en la clave.
- Compilar siempre con `nice cargo check --workspace --tests -j2` y `nice cargo test --workspace --no-fail-fast -j2 -- --test-threads=2`. Nunca sin `-j2`.
- `rustfmt --edition 2024 <fichero>` solo en los ficheros editados. Nunca `cargo fmt`.
- Los 16 tests de snapshot wgpu de `ui::app::ui_tests` listados en `CLAUDE.md` ya fallan en esta máquina. Cualquier otro fallo es real.
- **Tests de UI sin snapshots nuevos**: `egui_kittest` con `context.run_ui` o `Harness`, más `crate::ui::fonts::setup` si se dibuja texto.
- `.grsx` solo cambios aditivos con `#[serde(default)]`; no subir `SESSION_FORMAT_VERSION`.
- Un atajo con límite conocido lleva comentario `shortcut: <límite>, <cuándo mejorarlo>`.
- Commits solo si el usuario los pide.

## Dependencias nuevas

Solo una, y ya está en `Cargo.lock` (la arrastra `egui_extras` con la feature `svg`):

```toml
# Cargo.toml raíz, [workspace.dependencies]
resvg = { version = "0.45.1", default-features = false }
```

Se añade como dependencia directa de `salas-ui` **solo en la tarea T7** (rasterizar
el SVG del mapa a PNG para las miniaturas). `usvg =0.45.1` ya es dependencia directa.
Todo lo demás reutiliza lo que ya hay: `ureq` (red), `serde_json`, `zip`, `std::process::Command`.

**No se añade nada más.** En particular: nada de `zbus` (ver T7), nada de motores 3D,
nada de parsers PDB de terceros.

## Restricción de arquitectura que condiciona todo

`Salas` tiene **una sola ranura de trabajo en segundo plano**:
`background_job: Option<BackgroundJob>` (`crates/salas-ui/src/ui/app.rs:196`), y
`JobRequest`/`JobResult` (`crates/salas-ui/src/ui/job.rs:110` y `:170`) son exclusivos:
mientras hay un MSA corriendo no cabe otro trabajo.

Por eso **ninguna llamada de red de este plan usa `JobRequest`**. Todas siguen el
patrón de `crates/salas-ui/src/services/blast.rs:54` (`submit` lanza un hilo y
devuelve un `Receiver`; el estado del diálogo guarda el `Receiver` y hace `try_recv`
en su `show`). Es el patrón que ya existe, no se inventa otro.

## Alta de una pestaña nueva de nivel superior

Dos tareas (T2 y T6) añaden una variante a `Tab`. Los cinco puntos que hay que tocar,
siempre los mismos:

1. `crates/salas-ui/src/ui/app.rs:65` — `pub enum Tab`, variante `Box<…State>`.
2. `crates/salas-ui/src/ui/app.rs:114` — `Tab::title()`, con `trf!`.
3. `crates/salas-ui/src/ui/app/layout.rs:157` — `tab_titles_signature`, nuevo discriminante `hash` (los existentes van de `0u8` a `6u8`; usa el siguiente libre).
4. `crates/salas-ui/src/ui/app/layout.rs:574` — el `match self.tabs.get(index)` que dibuja la pestaña activa; sigue el patrón de `Some(Tab::MsaResults(_))` (`layout.rs:628`): toma el índice, vuelve a pedir `self.tabs.get_mut(index)`, dibuja, y actúa después del dibujo para no chocar con el préstamo.
5. Abrirla con `self.open_tab(tab, Some(notice))` (`crates/salas-ui/src/ui/app/history.rs:43`).

`Tab::unsaved_document()` (`app.rs:77`) no necesita cambios: su `_ => None` cubre las
variantes nuevas, porque ninguna contiene un documento editable.

---

# T1 — Buscador embebido de UniProt y NCBI

**Por qué primero**: es lo de más valor por menos código, no depende de nada y
establece el patrón de red que usan T3 y T8.

Decidido: **buscador embebido en la app**, no extensión de navegador. UniProt REST
y NCBI E-utilities (3 req/s sin clave).

## Ficheros

- Nuevo `crates/salas-ui/src/services/uniprot.rs`
- Nuevo `crates/salas-ui/src/services/entrez.rs`
- Nuevo `crates/salas-ui/src/ui/search_dialog.rs`
- Editar `crates/salas-ui/src/services/mod.rs` (hoy solo `pub mod blast;`)
- Editar `crates/salas-ui/src/ui/mod.rs`, `commands.rs`, `app.rs`, `app/layout.rs`

## Tipos y firmas

```rust
// services/uniprot.rs y services/entrez.rs comparten esta forma.
pub struct Hit {
    pub accession: String,   // P69905, NM_000518.5
    pub name: String,        // nombre de entrada o título
    pub description: String, // organismo + descripción corta
    pub length: Option<usize>,
}

pub enum Source { UniProt, Nucleotide, Protein }  // Nucleotide/Protein = bases del NCBI

pub struct SearchJob {
    pub rx: std::sync::mpsc::Receiver<Result<Vec<Hit>, String>>,
    pub query: String,
    pub source: Source,
}

pub struct FetchJob {
    pub rx: std::sync::mpsc::Receiver<Result<(String, String), String>>, // (nombre de fichero sugerido, texto)
    pub accession: String,
}

// uniprot.rs
pub fn search(query: &str, limit: usize) -> SearchJob;
pub fn fetch(accession: &str) -> FetchJob;     // formato txt (Swiss-Prot)
fn parse_search(json: &str) -> Result<Vec<Hit>, String>;

// entrez.rs
pub fn search(db: Source, query: &str, limit: usize) -> SearchJob;  // esearch + esummary
pub fn fetch(db: Source, accession: &str) -> FetchJob;              // efetch rettype=gb
fn parse_esearch(json: &str) -> Result<Vec<String>, String>;        // lista de UIDs
fn parse_esummary(json: &str) -> Result<Vec<Hit>, String>;
```

Detalles de protocolo:

- UniProt búsqueda: `GET https://rest.uniprot.org/uniprotkb/search?query=<q>&format=json&size=<limit>&fields=accession,id,protein_name,organism_name,length`.
- UniProt descarga: `GET https://rest.uniprot.org/uniprotkb/<acc>.txt` → lo lee el importador Swiss-Prot que ya existe (`formats::SWISSPROT_EXTENSIONS`).
- NCBI: `esearch.fcgi?db=nuccore|protein&term=<q>&retmode=json&retmax=<limit>&tool=Salas`, luego `esummary.fcgi?db=…&id=<uids separados por coma>&retmode=json`, y la descarga con `efetch.fcgi?db=…&id=<acc>&rettype=gb&retmode=text` → importador GenBank.
- `tool=Salas` en todas las peticiones al NCBI, igual que `blast.rs:7`. **Sin `email=`**: no se manda el correo del usuario.
- Límite de 3 req/s del NCBI: el buscador hace como mucho dos peticiones por búsqueda y una por descarga, todas disparadas por un clic del usuario. Añade un `shortcut: sin limitador de frecuencia; el ritmo lo pone el usuario al pulsar. Añadir un mínimo de 340 ms entre peticiones si se automatiza la búsqueda.`
- `ureq::AgentBuilder::new().timeout(Duration::from_secs(30))`, como `blast.rs:69`.
- Codificación de la query: escribe un `fn encode(q: &str) -> String` de 10 líneas (percent-encoding de todo lo que no sea alfanumérico, `-`, `_`, `.`, `~`). No se añade una crate para esto.

## Diálogo

```rust
// ui/search_dialog.rs
#[derive(Default)]
pub struct SearchDialogState {
    pub open: bool,
    source: Source,
    query: String,
    hits: Vec<Hit>,
    search: Option<SearchJob>,
    fetch: Option<FetchJob>,
    error: Option<String>,
}

impl SearchDialogState {
    pub fn open(&mut self);
    /// Devuelve el texto descargado y su nombre cuando llega; la app lo importa.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<Downloaded>;
}

pub struct Downloaded { pub suggested_name: String, pub text: String, pub source: Source }
```

`show` hace `try_recv` de los dos jobs en cada frame y llama a `ctx.request_repaint_after(Duration::from_millis(200))` mientras haya uno vivo.

## Integración

- `commands.rs:135` — nuevo `Command::OpenSequenceSearch`, etiqueta `tr!("Search UniProt and NCBI…", "Buscar en UniProt y NCBI…")`.
- `commands.rs:230` (`TOOLS_MENU`) — `Cmd(OpenSequenceSearch)` el primero, con `Separator` tras él.
- `commands.rs:446` — `enabled`: añádelo al brazo que devuelve `true` siempre.
- `app.rs:254` (campos de estado de diálogos, junto a `alignment_dialog`) — `search_dialog: SearchDialogState`, y su `Default::default()` en `blank()` (`app.rs:392`, junto a `anneal_dialog`).
- `app/layout.rs:814` — brazo `HomeAction::Command(Command::OpenSequenceSearch) => self.search_dialog.open();`.
- Donde se llaman los demás diálogos en `layout.rs::ui` (busca `self.alignment_dialog` en `layout.rs`), llama a `self.search_dialog.show(ctx)` y, si devuelve `Some(Downloaded)`, escribe el texto en un temporal con la extensión correcta (`.txt` UniProt, `.gb` NCBI) y llama a `self.open_sequence(path)` (`app/session_actions.rs:14`). Escribir a temporal y reusar el importador es más corto que exponer un `read_imported_str`.
  - Temporal: `std::env::temp_dir().join(format!("salas-{accession}.gb"))`. Bórralo tras importar.

## Tests

En `services/uniprot.rs` y `services/entrez.rs` (`#[cfg(test)] mod tests`), **sin red**:

- `uniprot_search_json_parses_accession_and_organism`
- `uniprot_search_json_without_results_is_empty`
- `entrez_esearch_json_lists_uids`
- `entrez_esummary_json_parses_title_and_length`
- `malformed_json_is_an_error_not_a_panic`
- `query_encoding_escapes_spaces_and_brackets`

En `ui/search_dialog.rs`:

- `search_dialog_labels_follow_the_language` (patrón de `ui/png_export.rs:98`: fija `Lang::Es`, comprueba, y **vuelve a `Lang::En` al final**).
- `the_dialog_shows_the_error_from_a_failed_search` con `Harness`.

## Terminado cuando

`cargo check` y `cargo test` limpios; el comando aparece en Herramientas; una búsqueda
real de `P69905` en UniProt y de `NM_000518` en el NCBI abre un documento. Si no hay
red, el diálogo muestra el error traducido y no se cuelga.

---

# T2 — Visor de PDB/mmCIF con medida de distancias

Parser propio mínimo y pintado con el `Painter` de egui. **No se añade ningún motor 3D.**

## Ficheros

- Nuevo `crates/salas-core/src/analysis/structure3d.rs` (+ `pub mod structure3d;` en `crates/salas-core/src/analysis/mod.rs`)
- Nuevo `crates/salas-ui/src/ui/structure_viewer.rs`
- Editar `crates/salas-core/src/formats/mod.rs:80` (constante de extensiones)
- Editar `app.rs`, `app/layout.rs`, `app/documents.rs`

## Tipos y firmas (salas-core)

```rust
pub struct Atom {
    pub serial: u32,
    pub name: String,        // " CA ", " N  " — sin recortar; el recorte es cosa de quien dibuja
    pub residue: String,     // ALA
    pub chain: char,
    pub residue_seq: i32,
    pub pos: [f64; 3],
    pub element: String,
    /// B-factor; en los modelos de AlphaFold es el pLDDT (0-100).
    pub b_factor: f32,
}

pub struct Model { pub atoms: Vec<Atom> }

pub struct Structure {
    pub name: String,
    pub models: Vec<Model>,
    /// Lo que diga el fichero: AlphaFold marca sus PDB en los REMARK.
    pub is_predicted: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum StructureError { Empty, NoAtoms, BadLine(usize), TooManyAtoms { atoms: usize, limit: usize } }

pub const MAX_ATOMS: usize = 200_000;

pub fn parse_pdb(text: &str) -> Result<Structure, StructureError>;
pub fn parse_mmcif(text: &str) -> Result<Structure, StructureError>;
/// Elige por el contenido (`data_` al principio = mmCIF), no por la extensión.
pub fn parse(text: &str, name: &str) -> Result<Structure, StructureError>;

impl Structure {
    pub fn chains(&self) -> Vec<char>;
    /// Centro geométrico y radio del modelo `index`, para encuadrar la vista.
    pub fn bounds(&self, model: usize) -> ([f64; 3], f64);
    /// Trazas Cα por cadena, en orden de `residue_seq`.
    pub fn ca_trace(&self, model: usize) -> Vec<(char, Vec<usize>)>;
    /// Enlaces por distancia entre átomos del mismo residuo y peptídicos C-N.
    pub fn bonds(&self, model: usize) -> Vec<(usize, usize)>;
}

pub fn distance(a: &Atom, b: &Atom) -> f64;  // en Å
```

Reglas del parser, estrictas y cortas:

- PDB: solo `ATOM`/`HETATM` por columnas fijas (serial 7-11, name 13-16, resName 18-20, chainID 22, resSeq 23-26, x 31-38, y 39-46, z 47-54, bfactor 61-66, element 77-78), `MODEL`/`ENDMDL`, y `REMARK` buscando `ALPHAFOLD` para `is_predicted`. Una línea `ATOM` mal formada es `BadLine`; todo lo demás se ignora en silencio.
- mmCIF: solo el bucle `loop_ _atom_site.*`. Lee la cabecera del loop para saber el orden de las columnas (nunca asumas el orden), y usa `label_atom_id`, `label_comp_id`, `auth_asym_id` (con `label_asym_id` de reserva), `auth_seq_id`, `Cartn_x/y/z`, `B_iso_or_equiv`, `type_symbol`, `pdbx_PDB_model_num`. Campos entre comillas simples o dobles. Sin soporte de bloques multilínea `;…;` → `shortcut: los valores multilínea de mmCIF (;…;) no se leen; ningún campo de _atom_site los usa en la práctica.`
- `bonds`: enlace si la distancia es ≤ 1.9 Å entre átomos del mismo residuo, más C(i)–N(i+1) ≤ 2.0 Å entre residuos consecutivos de la misma cadena. `shortcut: enlaces por distancia con corte fijo de 1,9 Å, sin tabla de residuos ni enlaces disulfuro; subir a una tabla CONECT/por residuo si aparecen artefactos.`
- Rejilla espacial para `bonds`: celdas de 2 Å en un `HashMap<[i32;3], Vec<usize>>`. Sin ella son 200 000² comparaciones.

## Visor (salas-ui)

```rust
// ui/structure_viewer.rs
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Representation { CaTrace, BallAndStick }

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Coloring { Chain, Plddt, Element }

pub struct StructureState {
    pub structure: Structure,
    pub source_label: String,     // nombre del fichero o "AlphaFold DB — P69905"
    pub attribution: Option<String>, // CC BY 4.0 de AlphaFold; se dibuja siempre que exista
    model: usize,
    representation: Representation,
    coloring: Coloring,
    /// Rotación acumulada (yaw, pitch) en radianes, zoom y desplazamiento.
    yaw: f32, pitch: f32, zoom: f32, pan: egui::Vec2,
    /// Átomos elegidos para medir; como mucho dos.
    picked: Vec<usize>,
}

impl StructureState {
    pub fn new(structure: Structure, source_label: String) -> Self;
    /// Distancia entre los dos átomos elegidos, en Å.
    pub fn measured(&self) -> Option<f64>;
}

/// Devuelve `true` si hay que cerrar la pestaña.
pub fn show(ui: &mut egui::Ui, state: &mut StructureState) -> bool;
```

Proyección: ortográfica, sin perspectiva. Una función pura y testeable, fuera de egui:

```rust
/// Rota el punto centrado y lo proyecta a pantalla. `depth` sirve para ordenar al pintar.
pub(crate) fn project(p: [f64; 3], center: [f64; 3], yaw: f32, pitch: f32, scale: f32, origin: egui::Pos2)
    -> (egui::Pos2, f32);
```

Dibujo: ordena los átomos/enlaces por `depth` descendente y pinta con
`painter.circle_filled` y `painter.line_segment`. Oscurece el color con la
profundidad (lerp hacia `ui.visuals().panel_fill`) para dar sensación de volumen;
nada de iluminación.

Interacción:
- Arrastre con botón primario → `yaw`/`pitch`; con secundario o con Shift → `pan`; rueda → `zoom`.
- Clic (sin arrastre) → el átomo visible más cercano al cursor dentro de 8 px entra en `picked`; al tercer clic se vacía y empieza de nuevo. El valor se muestra como `trf!("Distance: {:.2} Å", "Distancia: {:.2} Å", d)`.
- `widget_info` en el lienzo con el nombre de la estructura, la cadena, el número de átomos y la distancia medida (hay precedente en la fase 17: gel, arcos y consenso).
- Límite de pintado: con más de 50 000 átomos, `BallAndStick` se desactiva y se avisa. `shortcut: con más de 50 000 átomos solo se pinta la traza Cα; subir a mallas o a instanciado si hace falta.`

## Integración

- `formats/mod.rs:80` — `pub const STRUCTURE_EXTENSIONS: &[&str] = &["pdb", "ent", "cif", "mmcif"];`. **No** lo metas en `openable_extensions()` (esa lista alimenta la importación a `Sequence`).
- `app.rs:65` + `app.rs:114` + `layout.rs:157` + `layout.rs:574` — alta de `Tab::Structure3D(Box<StructureState>)` según «Alta de una pestaña nueva».
- `app/documents.rs:654` — en `handle_dropped_files`, brazo nuevo antes del `_`: `e if formats::STRUCTURE_EXTENSIONS.contains(&e) => self.open_structure_path(&path),`.
- Nuevo `pub(super) fn open_structure_path(&mut self, path: &Path)` en `app/documents.rs`, copiando la forma de `open_alignment_path` (`documents.rs:218`): lee, parsea, `self.open_tab(Tab::Structure3D(…), Some(notice))`, y en error pone `self.error`.
- Nuevo `Command::OpenStructureFile` en `commands.rs`, en `TOOLS_MENU`, con un `rfd::FileDialog` filtrado por `STRUCTURE_EXTENSIONS` (patrón de `documents.rs:204`).

## Tests

`analysis/structure3d.rs`:
- `pdb_atom_line_parses_columns` — una línea `ATOM` real de la 1CRN, comprobando nombre, cadena y coordenadas.
- `pdb_models_are_separated_by_model_records`
- `mmcif_loop_respects_the_declared_column_order` — dos ficheros mínimos con el mismo contenido y el orden de columnas invertido dan la misma estructura.
- `mmcif_quoted_values_are_unquoted`
- `distance_between_two_atoms_is_in_angstroms` — dos átomos a (0,0,0) y (3,4,0) → 5,0.
- `bonds_link_consecutive_backbone_atoms`
- `a_file_without_atoms_is_an_error`
- `too_many_atoms_is_an_error_not_a_panic`
- `alphafold_remark_marks_the_structure_as_predicted`

`ui/structure_viewer.rs`:
- `projection_is_identity_without_rotation`
- `rotating_a_quarter_turn_swaps_the_axes`
- `picking_two_atoms_reports_their_distance`
- `a_third_click_starts_a_new_measurement`
- `the_canvas_announces_the_structure` (con `Harness`, leyendo el `widget_info`; precedente en los tests de `widget_info` de la fase 17)

## Terminado cuando

Abrir un `.pdb` y un `.cif` de la misma entrada (por ejemplo 1CRN del PDB) da el mismo
número de átomos y la misma vista; rotar/zoom/pan responde; dos clics dan una distancia
que coincide con la calculada a mano a dos decimales.

---

# T3 — AlphaFold DB y predicción con NVIDIA NIM

Depende de T1 (patrón de red) y T2 (el visor donde cae el resultado).

**Licencias**: AlphaFold DB es CC BY 4.0 → hay que atribuir. La atribución va en
`StructureState::attribution` (se dibuja en la cabecera del visor) y una línea en
«Acerca de» (`crates/salas-ui/src/ui/help_window.rs`). Precedente: las citas de
Pryor et al. y las escaleras Thermo de las fases 16-17.

## Ficheros

- Nuevo `crates/salas-ui/src/services/alphafold.rs`
- Nuevo `crates/salas-ui/src/services/nim.rs`
- Nuevo `crates/salas-ui/src/ui/structure_dialog.rs`
- Editar `settings.rs`, `settings_window.rs`, `commands.rs`, `app.rs`, `app/layout.rs`, `help_window.rs`

## Firmas

```rust
// services/alphafold.rs
pub struct PredictionJob { pub rx: Receiver<Result<Found, String>>, pub label: String }

pub struct Found {
    pub accession: String,
    pub text: String,          // mmCIF o PDB tal cual lo sirve la API
    pub name: String,
    pub plddt_mean: Option<f32>,
}

/// GET https://alphafold.ebi.ac.uk/api/prediction/{acc}
pub fn by_accession(accession: &str) -> PredictionJob;

/// GET https://alphafold.ebi.ac.uk/api/sequence/summary?id=<seq>&type=sequence
/// Solo acepta coincidencia EXACTA de secuencia; filtra las entradas cuyo
/// `oligomeric_state` o `entities` no correspondan a un monómero igual a la consulta.
pub fn by_sequence(sequence: &str) -> PredictionJob;

pub const ATTRIBUTION: &str =
    "AlphaFold DB (EMBL-EBI / Google DeepMind), CC BY 4.0";
```

```rust
// services/nim.rs
/// POST https://health.api.nvidia.com/v1/biology/nvidia/esmfold
/// Cuerpo {"sequence": "..."}; respuesta esperada {"pdbs": ["..."]}.
pub fn esmfold(api_key: &str, sequence: &str) -> PredictionJob;

pub const MAX_ESMFOLD_RESIDUES: usize = 1024;
```

Avisos obligatorios, en `tr!`:

- Antes de llamar a NIM, el diálogo muestra y exige confirmar:
  `tr!("The sequence will be sent to NVIDIA. Do not send unpublished or confidential sequences.", "La secuencia se enviará a NVIDIA. No envíes secuencias sin publicar ni confidenciales.")`
- `shortcut: el formato de respuesta de la API ESMFold de NIM ({"pdbs":[…]}) no está verificado contra el servicio real; si cambia, el error sale por pantalla sin romper nada. Verificar con una clave real.`
- La API de ESMFold de esmatlas está muerta (410): no se usa, y no se añade como alternativa.
- La clave `nvapi-…` se guarda en los ajustes del usuario. No se escribe nunca en `self.notice`, `self.error` ni en logs.

## Integración

- `settings.rs:177` — campos nuevos en `Settings` (que ya es `#[serde(default)]`):
  ```rust
  #[serde(default)]
  pub nvidia_api_key: String,
  ```
  No hace falta tocar `Default` (deriva del `#[serde(default)]` del struct, pero `Settings` implementa `Default` a mano en `settings.rs:182`: añade `nvidia_api_key: String::new()`).
- `settings_window.rs` — un campo de texto con `password(true)` en la pestaña que corresponda, con el aviso de que la secuencia sale a un tercero.
- `commands.rs` — `Command::PredictStructure`, etiqueta `tr!("Predict 3D structure…", "Predecir estructura 3D…")`, en `ACTIONS_MENU` tras `Cmd(OpenCodonTools)`. `enabled`: `st.has_doc && !st.nucleotide` (solo documentos de proteína).
- `ui/structure_dialog.rs` — diálogo con tres opciones: buscar por accession de UniProt, buscar por secuencia exacta en AlphaFold DB, o predecir con NIM. Devuelve `Option<Found>`; la app la convierte con `structure3d::parse` y abre `Tab::Structure3D`, con `attribution: Some(alphafold::ATTRIBUTION.into())` cuando viene de AlphaFold DB.
- El diálogo de T1 gana un botón «Predecir estructura» en los resultados de UniProt, que llama a `alphafold::by_accession`.

## Tests

`services/alphafold.rs` (sin red, con JSON pegado de ejemplo):
- `prediction_json_gives_the_cif_url_and_plddt`
- `sequence_summary_keeps_only_exact_monomer_matches`
- `sequence_summary_with_no_match_is_an_empty_result_not_an_error`
- `an_http_error_body_becomes_a_translated_message`

`services/nim.rs`:
- `esmfold_response_pdbs_field_is_read`
- `a_sequence_over_the_limit_is_rejected_before_the_request`
- `the_api_key_never_appears_in_the_error_message`

## Terminado cuando

Con un documento de proteína de hemoglobina (`P69905`), «Predecir estructura 3D» →
AlphaFold DB abre un visor con color por pLDDT y la atribución visible. Sin clave
de NVIDIA configurada, la opción NIM está deshabilitada con una explicación.

---

# T4 — Colores ClustalX, conservación y quality en el visor de MSA

Esto es el «Jalview ampliado». **No se porta el motor de Jalview**: se portan tres
algoritmos concretos a `salas-core` y se enchufan al visor que ya existe. Jalview es
GPL-3+ y Salas es GPL-3.0-or-later, así que el port es compatible; cada función
portada lleva en su doc comment la referencia al fichero de origen.

Fuentes (copias en `/tmp/claude-1000/s/408372176703/scratchpad/jv/`; si el directorio
ya no existe, están en `gitlab.jalview.org`, `src/jalview/`):
`analysis/Conservation.java`, `schemes/ClustalxColourScheme.java`,
`schemes/ResidueProperties.java`, `analysis/AAFrequency.java`.

**Lo que ya hay y se reutiliza** (no lo reimplementes):
`MsaResult.consensus` y `MsaResult.conservation` (`crates/salas-core/src/analysis/msa.rs:110`),
la tira de conservación (`msa_results_page.rs:555`), la fila de consenso (`:649`),
el coloreado por base (`:973`), `identity_matrix` (`msa.rs:796`) y
`SubstitutionMatrix::BLOSUM62_FULL` (`analysis/alignment.rs:50`).

## Ficheros

- Nuevo `crates/salas-core/src/analysis/msa_color.rs` (+ `pub mod` en `analysis/mod.rs`)
- Editar `crates/salas-ui/src/ui/msa_results_page.rs`

## Firmas

```rust
/// Columna de un alineamiento ya calculada: cuentas por residuo y huecos.
pub struct Column { pub counts: [u16; 26], pub gaps: u16, pub rows: u16 }

pub fn columns(rows: &[MsaRow]) -> Vec<Column>;

/// Esquema Clustal X. `None` = sin color.
pub fn clustalx_color(column: &Column, residue: u8) -> Option<[u8; 3]>;

/// Conservación de Livingstone-Barton: 0-9, `*` (10, todo idéntico) o `-` (demasiados huecos).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConservationScore { Gapped, Properties(u8), Plus, Identical }

pub fn conservation(rows: &[MsaRow], max_percent_gaps: f32) -> Vec<ConservationScore>;

/// Quality de Jalview sobre BLOSUM62, normalizada a 0..=1 por columna.
pub fn quality(rows: &[MsaRow]) -> Vec<f32>;

/// Las diez propiedades fisicoquímicas de ResidueProperties.propHash, en orden alfabético.
pub const PROPERTIES: [(&str, &[u8]); 10];
```

### Especificación de `clustalx_color`

Reglas tal como las dio el usuario; `{set}>p` significa «la suma de las cuentas de
los residuos de `{set}` supera estrictamente el `p` % de las filas **no vacías**»
(`counts` de `{set}` × 100 > p × rows). Umbral estricto, no `>=`.

Define `H = (WLVIMAFCYHP > 60) || (WLVIMAFCYHP > 80)` — en la práctica `>60`;
y la alternativa de residuo: `A,C,F,H,I,L,M,V,W,Y,P,Q > 85` individualmente.
Llama `h()` al predicado resultante.

| Residuos | Color | Condición |
|---|---|---|
| A,I,L,M,F,W,V,C | azul `[0x80,0xA0,0xF0]` | `h()` |
| H,Y | cian `[0x15,0xC0,0xC0]` | `h()` |
| C | rosa `[0xF0,0x80,0x80]` | `C > 85` (gana al azul) |
| S,T | verde `[0x15,0xC0,0x15]` | `TS>50 \|\| S>85 \|\| T>85 \|\| h()` |
| N | verde | `N>85 \|\| D>85 \|\| N>50` |
| Q | verde | `QE>50 \|\| Q>85 \|\| T>85 \|\| KR>60 \|\| K>85 \|\| R>85` |
| K,R | rojo `[0xF0,0x15,0x15]` | `KR>60 \|\| K>85 \|\| R>85 \|\| Q>85` |
| E | magenta `[0xC0,0x48,0xC0]` | `KR>60 \|\| D>85 \|\| E>85 \|\| QE>50 \|\| Q>85 \|\| ED>50` |
| D | magenta | `KR>60 \|\| D>85 \|\| E>85 \|\| N>85 \|\| ED>50` |
| G | naranja `[0xF0,0x90,0x15]` | siempre |
| P | amarillo `[0xC0,0xC0,0x00]` | siempre |

### Especificación de `conservation`

Port directo de `Conservation.java` (`calculate` + `verdict`), con `threshold = 0`:

1. Por columna, para cada una de las 10 propiedades de `PROPERTIES`, decide +1 (todos los residuos observados la tienen), 0 (ninguno la tiene) o −1 (unos sí y otros no). Un residuo desconocido usa el valor de `-` de esa propiedad.
2. Cuenta `count` = propiedades con valor ≠ −1.
3. Si `% de huecos >= max_percent_gaps` → `Gapped`.
4. Si `count < 10` → `Properties(count)`. Si no: `Identical` si la columna tiene un solo residuo distinto, si no `Plus`.

`max_percent_gaps` por defecto 25.0, como Jalview.

### Especificación de `quality`

Port de `Conservation.findQuality`, con `scores = BLOSUM62` y el desplazamiento
`+4` de Jalview (compensa el mínimo de la matriz). Para cada columna `j`:

```
x[i] = ( Σ_{i2} (cons2[j][i2] * S[i][i2] + 4) + 4 + gaps[j] * S_min ) / n
bigtot = Σ_k sqrt( Σ_i (x[i] - (4 + S[i][seq_k(j)]))² )      (gap → S_min en vez de S[i][·])
quality[j] = ((max_bigtot - bigtot) * (n - gaps[j])) / n
```

y al final se divide todo por el máximo para dejarlo en 0..=1. `S_min` es el mínimo
de BLOSUM62. Añade `shortcut: quality solo con BLOSUM62; si se añaden más matrices, el desplazamiento +4 y S_min dependen de la matriz (ver JAL-728).`

## Integración en el visor

- `msa_results_page.rs:947` (el `ResidueColors::for_ui`) y `:973` (`fn base`) — añade un modo de coloreado. En `MsaResultsState` (`:27`) guarda `coloring: ColorMode` con `{ Kind, ClustalX, Conservation, Quality }` y un `Vec<Column>` cacheado (se calcula una vez al crear el estado, no por frame).
- `msa_results_page.rs:406` (`show_viewer_toolbar`) — selector del modo de coloreado y casillas para mostrar/ocultar las tiras de conservación y quality.
- `msa_results_page.rs:555` (`draw_conservation_strip`) — pasa a dibujar la conservación de Livingstone-Barton (dígito/`*`/`+`/`-`) además de la barra; el `MsaResult.conservation` que ya existe se sigue usando como altura de la barra.
- Una tira nueva de quality bajo la de conservación, con la misma función de dibujo parametrizada (no dupliques el código de la tira).
- `msa_results_page.rs:1212` (`clustal_consensus`) — reutilízala; no cambies el formato de exportación, que ya tiene tests.
- `widget_info` de las filas (`:1380` tiene el test) debe seguir anunciando lo mismo; si añades las tiras al anuncio, actualiza ese test.

## Tests

`analysis/msa_color.rs`:
- `clustalx_colors_a_conserved_hydrophobic_column_blue`
- `clustalx_prefers_pink_for_a_cysteine_column_over_85_percent`
- `clustalx_always_colors_glycine_and_proline`
- `clustalx_thresholds_are_strict_not_inclusive` — una columna exactamente al 60 % de KR **no** se colorea.
- `conservation_of_an_identical_column_is_identical`
- `conservation_of_a_mostly_gapped_column_is_gapped`
- `conservation_counts_properties_for_a_mixed_column` — columna `I`/`V` (ambos hidrofóbicos, alifáticos, pequeños…) comprobada a mano contra la tabla de `PROPERTIES`.
- `quality_is_highest_for_an_identical_column` y `quality_is_lower_for_a_random_column`
- `quality_of_an_all_gap_column_is_zero`

`ui/msa_results_page.rs`:
- `the_color_mode_changes_the_residue_colors`
- `the_quality_strip_is_hidden_by_default_and_can_be_shown`

## Terminado cuando

Un alineamiento de 5 globinas abierto con «Abrir archivo de alineamiento…» se colorea
igual que Jalview en las columnas conservadas (compruébalo a ojo contra una captura
de Jalview si la tienes; si no, basta con que los tests de umbral pasen), y las tres
tiras (conservación, quality, consenso) se dibujan sin romper los tests existentes.

---

# T5 — Filogenia en `salas-core`

Reimplementación **básica** de la parte de PHYLIP que se usa de verdad. Solo core y
tests; la GUI es T6. Sin dependencias nuevas, sin UI, sin tocar `salas-ui`.

**Fuera de alcance, declarado**: máxima verosimilitud (`dnaml`, `proml`), modelos con
tasas gamma, `dnapenny`, `retree`, `drawgram`/`drawtree`. Son el grueso de PHYLIP y
no aportan a un visor básico. Si el usuario los quiere, van en otra fase.

## Ficheros

Nuevo módulo `crates/salas-core/src/analysis/phylo/` con:
`mod.rs`, `distance.rs`, `tree.rs`, `cluster.rs`, `parsimony.rs`, `bootstrap.rs`,
`newick.rs`, `phylip.rs`. Y `pub mod phylo;` en `analysis/mod.rs`.

## Tipos

```rust
// tree.rs — árbol común a todo el módulo y al visor de T6.
pub struct Tree {
    pub nodes: Vec<Node>,
    pub root: usize,
    pub rooted: bool,
}

pub struct Node {
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    /// `Some` solo en hojas.
    pub name: Option<String>,
    /// Longitud de la rama al padre.
    pub length: Option<f64>,
    /// Soporte de bootstrap 0..=100 en nodos internos.
    pub support: Option<f32>,
}

impl Tree {
    pub fn leaves(&self) -> Vec<usize>;
    pub fn leaf_names(&self) -> Vec<&str>;
    /// Profundidad acumulada por longitudes de rama, para dibujar un filograma.
    pub fn depths(&self) -> Vec<f64>;
    /// Reenraiza en el punto medio de la rama más larga entre dos hojas.
    pub fn midpoint_root(&mut self);
    /// Particiones (bipartición de hojas) de cada nodo interno, como bitsets.
    pub fn splits(&self) -> Vec<u128>;
}
```

`splits` con `u128` limita a 128 taxones. `shortcut: las biparticiones usan u128, así que el bootstrap y el consenso están limitados a 128 taxones; pasar a Vec<u64> si hace falta más.`

```rust
// distance.rs
pub enum DnaModel { P, Jc69, K2p, F84 }
pub enum ProteinModel { P, Kimura }

pub struct DistanceMatrix { pub names: Vec<String>, pub values: Vec<f64> /* triangular inferior */ }

impl DistanceMatrix { pub fn get(&self, i: usize, j: usize) -> f64; pub fn len(&self) -> usize; }

pub enum DistanceError { TooFewSequences, UnequalLengths, Saturated { i: usize, j: usize } }

pub fn dna_distances(rows: &[MsaRow], model: DnaModel) -> Result<DistanceMatrix, DistanceError>;
pub fn protein_distances(rows: &[MsaRow], model: ProteinModel) -> Result<DistanceMatrix, DistanceError>;
```

Fórmulas (todas con pares que tengan residuo en ambas filas; los huecos se saltan por par):

- `P`: p = diferencias / comparadas.
- `JC69`: d = −3/4 · ln(1 − 4p/3). Si `1 − 4p/3 <= 0` → `Saturated`.
- `K2P`: d = ½·ln(1/(1−2P−Q)) + ¼·ln(1/(1−2Q)), con P = transiciones/n, Q = transversiones/n.
- `F84`: según Felsenstein 1984, con las frecuencias de base estimadas del alineamiento y ratio de transición/transversión `t = 2.0` por defecto (el de `dnadist`).
- Proteína `Kimura`: d = −ln(1 − p − 0.2·p²), el ajuste de `protdist`.

`Saturated` es un error con los índices, no un `NaN` ni un `f64::INFINITY`: la UI lo
convierte en un mensaje. **No** se sustituye por un número grande en silencio.

```rust
// cluster.rs
pub fn neighbor_joining(matrix: &DistanceMatrix) -> Tree;   // sin raíz
pub fn upgma(matrix: &DistanceMatrix) -> Tree;              // con raíz, ultramétrico

// parsimony.rs
/// Puntuación de Fitch de un árbol sobre un alineamiento.
pub fn fitch_score(tree: &Tree, rows: &[MsaRow]) -> u32;
/// Búsqueda heurística: adición por pasos en orden de entrada + NNI hasta que no mejore.
pub fn parsimony_tree(rows: &[MsaRow]) -> Tree;

// bootstrap.rs
pub enum Method { NeighborJoining(DnaModel), Upgma(DnaModel), Parsimony }
/// `replicates` réplicas con columnas remuestreadas con reemplazo, semilla fija.
pub fn bootstrap(rows: &[MsaRow], method: Method, replicates: usize, seed: u64,
                 cancel: &AtomicBool) -> Result<Vec<Tree>, DistanceError>;
/// Consenso de regla de la mayoría; los nodos llevan su frecuencia en `support`.
pub fn majority_consensus(trees: &[Tree]) -> Tree;

// newick.rs
pub fn to_newick(tree: &Tree) -> String;
pub fn parse_newick(text: &str) -> Result<Tree, NewickError>;

// phylip.rs
/// Lee PHYLIP intercalado y secuencial (se distinguen por el ancho de la primera fila).
pub fn parse(text: &str) -> Result<Vec<MsaRow>, PhylipError>;
pub fn write(rows: &[MsaRow], interleaved: bool) -> String;
```

- El generador aleatorio del bootstrap es un xorshift64 de 6 líneas en `bootstrap.rs` con semilla explícita. **No se añade la crate `rand`.** Semilla fija ⇒ resultados reproducibles ⇒ testeables.
- `bootstrap` acepta `&AtomicBool` de cancelación para poder correr dentro de un `JobRequest` (T6) como hacen `msa::progressive_cancellable` (`msa.rs:221`) y `fold`.
- `parsimony_tree` no hace branch-and-bound. `shortcut: parsimonia con adición por pasos + NNI, sin branch-and-bound ni TBR; con más de ~20 taxones el árbol puede no ser el óptimo, y se avisa en la UI.`

## Tests

Todos contra valores calculables a mano o publicados:

`distance.rs`:
- `p_distance_of_identical_sequences_is_zero`
- `p_distance_counts_only_compared_columns` — con huecos.
- `jc69_matches_the_closed_form` — p = 0.2 → d = 0.2326 (±1e-4).
- `k2p_separates_transitions_from_transversions` — secuencias construidas con 2 transiciones y 1 transversión en 10 sitios, comparadas con la fórmula escrita en el test.
- `jc69_saturation_is_an_error` — p = 0.8.
- `kimura_protein_distance_matches_protdist` — p = 0.3 → d = 0.4155 (±1e-3).

`cluster.rs`:
- `neighbor_joining_recovers_the_published_example` — la matriz de 5 taxones del artículo de Saitou y Nei 1987 (tabla 1): comprueba la topología y las longitudes de rama con tolerancia 1e-3. Pon la matriz y el resultado esperado en el propio test.
- `upgma_is_ultrametric` — todas las hojas a la misma profundidad.
- `upgma_joins_the_closest_pair_first`
- `a_two_taxon_matrix_gives_a_single_branch`

`parsimony.rs`:
- `fitch_score_of_an_invariant_alignment_is_zero`
- `fitch_score_counts_one_change_per_informative_site` — el ejemplo clásico de 4 taxones con un sitio informativo.
- `parsimony_tree_of_four_taxa_picks_the_right_topology`

`bootstrap.rs`:
- `the_same_seed_gives_the_same_replicates`
- `a_perfectly_supported_clade_gets_100_percent`
- `majority_consensus_drops_a_clade_below_50_percent`
- `bootstrap_stops_when_cancelled`

`newick.rs` / `phylip.rs`:
- `newick_round_trip_keeps_names_and_lengths`
- `newick_parses_quoted_names_with_spaces`
- `newick_without_a_final_semicolon_is_an_error`
- `newick_support_values_on_internal_nodes_are_read`
- `phylip_interleaved_and_sequential_give_the_same_rows`
- `phylip_names_longer_than_ten_characters_are_truncated_and_kept_unique` (hay precedente: `msa_results_page.rs:1311`)

## Terminado cuando

`cargo test -p salas-core` pasa, incluidos los dos tests contra valores publicados
(Saitou-Nei y `protdist`). Ni un `unwrap` sobre entrada del usuario, ni un `NaN`
que se escape de `DistanceError`.

---

# T6 — Visor de árboles y diálogo de filogenia

Depende de T5.

## Ficheros

- Nuevo `crates/salas-ui/src/ui/tree_view.rs`
- Nuevo `crates/salas-ui/src/ui/phylo_dialog.rs`
- Editar `job.rs`, `app.rs`, `app/layout.rs`, `app/jobs.rs`, `app/documents.rs`, `commands.rs`, `msa_results_page.rs`, `formats/mod.rs`

## Firmas

```rust
// ui/tree_view.rs
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TreeLayout { Rectangular, Radial }

pub struct TreeState {
    pub tree: Tree,
    pub title: String,
    /// De dónde salió: método, modelo, réplicas. Se dibuja en la cabecera.
    pub provenance: String,
    layout: TreeLayout,
    show_lengths: bool,
    show_support: bool,
    zoom: f32,
    scroll: egui::Vec2,
    selected: Option<usize>,
}

impl TreeState { pub fn new(tree: Tree, title: String, provenance: String) -> Self; }

/// `true` para cerrar la pestaña.
pub fn show(ui: &mut egui::Ui, state: &mut TreeState) -> bool;

/// Posiciones de los nodos en un rectángulo unitario; pura y testeable sin egui.
pub(crate) fn layout_rectangular(tree: &Tree) -> Vec<egui::Pos2>;
pub(crate) fn layout_radial(tree: &Tree) -> Vec<egui::Pos2>;
```

El visor dibuja con `Painter`: ramas como segmentos en L (rectangular) o radios
(radial), nombres de hoja a la derecha, soporte sobre los nodos internos. Clic en
un nodo interno lo selecciona y resalta su clado; `widget_info` anuncia el número de
hojas y el clado seleccionado. Exporta a Newick, a SVG (reutiliza
`crate::ui::svg_writer::to_svg`, `ui/sequence_svg.rs` como ejemplo de uso) y a PNG
(`ui/png_export.rs:38`, `screenshot_png`).

```rust
// ui/phylo_dialog.rs
pub struct PhyloDialogState { pub open: bool, /* método, modelo, réplicas, origen del alineamiento */ }

impl PhyloDialogState {
    pub fn open_for(&mut self, rows: Vec<MsaRow>, kind: SeqKind, source: String);
    /// Devuelve el trabajo a lanzar cuando el usuario acepta.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<PhyloJob>;
}
```

## Trabajo en segundo plano

El bootstrap sí es cálculo pesado → **aquí sí** se usa `JobRequest`:

- `job.rs:110` — `JobRequest::Phylo(PhyloJob)`; `job.rs:170` — `JobResult::Phylo { tree: Box<Result<Tree, String>>, provenance: String }`.
- `job.rs:116` — `JobRequest::label()`: `trn!(replicates, "Building tree ({} replicate)…", …)`.
- `job.rs:329` — el `match request` de `fn run`, con `run_phylo(job, cancel, &progress)`; informa progreso por réplica en `progress` (0-100) como hacen los demás.
- `app/jobs.rs:922` — junto al brazo que abre `Tab::MsaResults`, un brazo que abre `Tab::Tree(Box::new(TreeState::new(...)))`.

```rust
pub(crate) struct PhyloJob {
    pub rows: Vec<MsaRow>,
    pub kind: SeqKind,
    pub method: phylo::bootstrap::Method,
    pub replicates: usize,   // 0 = sin bootstrap
    pub seed: u64,
    pub source: String,
}
```

## Integración

- Alta de `Tab::Tree(Box<TreeState>)` según «Alta de una pestaña nueva».
- `formats/mod.rs:80` — `pub const TREE_EXTENSIONS: &[&str] = &["nwk", "newick", "tree", "ph", "tre"];`, y brazo nuevo en `handle_dropped_files` (`app/documents.rs:654`) → `open_tree_path`.
- Nuevo `pub(super) fn open_tree_path(&mut self, path: &Path)` en `app/documents.rs`, calcado de `open_alignment_path` (`:218`).
- `commands.rs` — `Command::OpenPhylogeny` («Phylogenetic tree… / Árbol filogenético…») en `TOOLS_MENU`, habilitado con `st.sequence_docs >= 3` o desde una pestaña de MSA; y `Command::OpenTreeFile` para abrir un Newick del disco.
- `msa_results_page.rs:200` — el `show_guide_tree` actual dibuja el árbol guía como texto (`tree_text`, `:1071`). **Déjalo**, y añade un botón «Abrir en el visor de árboles» que convierta `MsaTree` a `phylo::Tree` y abra `Tab::Tree`. Necesita `fn from_msa_tree(tree: &MsaTree, names: &[String]) -> Tree` en `phylo/tree.rs` (T5 puede dejarlo hecho; si no, hazlo aquí). El árbol guía UPGMA no es un árbol filogenético: la cabecera del visor debe decirlo, como ya hace el test `newick_export_states_it_is_a_guide_tree` (`msa_results_page.rs:1348`).

## Tests

`ui/tree_view.rs`:
- `rectangular_layout_puts_every_leaf_on_its_own_row`
- `rectangular_layout_orders_leaves_as_the_tree_does`
- `radial_layout_spreads_leaves_over_the_full_circle`
- `the_canvas_announces_the_number_of_leaves` (`Harness`)
- `selecting_an_internal_node_highlights_its_clade`

`ui/phylo_dialog.rs`:
- `the_dialog_refuses_fewer_than_three_sequences`
- `the_dialog_builds_a_job_with_the_chosen_model_and_replicates`

`job.rs`:
- `a_phylo_job_labels_itself_with_the_replicate_count`

## Terminado cuando

Desde una pestaña de MSA con 5 secuencias: «Árbol filogenético…» → NJ con K2P y 100
réplicas termina con barra de progreso cancelable y abre un visor con soportes de
bootstrap; exportar a Newick y reabrirlo da el mismo árbol.

---

# T7 — Integración con el escritorio y envío a Severo

Lo que de verdad se puede compilar y probar aquí. Lo que no, se declara.

## Lo que se entrega

1. `salas <fichero>` abre el fichero (argv), y `Exec=salas %f` en el `.desktop`.
2. `salas thumbnail -s <N> <entrada> <salida.png>` headless.
3. `salas search <consulta>` que imprime JSON (rutas + nombre + longitud) buscando en las carpetas recientes y en la carpeta de proyecto.
4. Fichero `.thumbnailer` + XML de MIME, instalados por `build-deb.sh` y `build-linux.sh`. Sirve a GNOME y a Plasma ≥ 6.6.
5. «Enviar a Severo» en el menú.

## Lo que NO se entrega, y por qué

- **macOS QuickLook (appex en Swift) y `.mdimporter`**: no se pueden compilar ni probar en esta máquina (hace falta Xcode y firma). Se entrega en su lugar una sección en `docs/plan-visores-plugins.md` (esta) que dice exactamente qué debe invocar el appex: `salas thumbnail -s 512 <in> <out.png>`. Quien tenga un Mac lo escribe en media tarde.
- **Windows `IThumbnailProvider` (DLL COM)**: igual. Requiere una DLL `cdylib` aparte con registro COM, imposible de probar aquí. Alternativa barata y real: Windows usa la miniatura del propio fichero si existe; no la hay para ZIP. Se declara sin hacer.
- **KRunner (runner D-Bus) y GNOME search provider**: ambos exigen un servicio D-Bus persistente. `zbus 5.19` ya está en `Cargo.lock` (lo arrastra otra dependencia), así que sería posible, pero son ~400 líneas de glue imposible de probar sin sesión de escritorio en los tests. Se entrega `salas search` como el motor que cualquiera de los dos llamaría, y se declara que el proveedor de búsqueda no está hecho. **No lo implementes en esta tarea.**

Escribe estas tres declaraciones también en el `README.md`, sección de empaquetado,
en una lista de «integración de escritorio: qué hay y qué no».

## Ficheros

- Editar `crates/salas-app/src/main.rs`
- Editar `crates/salas-ui/src/lib.rs` (exponer `run_with_file`, `thumbnail_png`, `search_paths`)
- Nuevo `crates/salas-ui/src/services/severo.rs`
- Nuevo `crates/salas-ui/src/thumbnail.rs` (o `ui/thumbnail.rs`, pero `pub` desde `lib.rs`)
- Editar `crates/salas-ui/src/ui/map_export.rs` (hacer `pub(crate)` → accesible desde `thumbnail.rs`; ya lo es)
- Nuevo `packaging/salas.thumbnailer`, `packaging/salas-mime.xml`
- Editar `packaging/salas.desktop`, `packaging/build-deb.sh`, `packaging/build-linux.sh`

## CLI

`main.rs` hoy es `fn main() -> eframe::Result { salas_ui::run(app_icon()) }`. Pásalo a:

```rust
fn main() -> std::process::ExitCode {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    match args.first().and_then(|a| a.to_str()) {
        Some("thumbnail") => cli_thumbnail(&args[1..]),
        Some("search")    => cli_search(&args[1..]),
        Some("--help") | Some("-h") => { print_usage(); ExitCode::SUCCESS }
        // Cualquier otra cosa es un fichero a abrir (%f del .desktop).
        _ => run_gui(args.first().map(PathBuf::from)),
    }
}
```

Sin crate de parseo de argumentos. `thumbnail` acepta `-s <N>` y dos rutas posicionales.
Los subcomandos **no** crean ventana: `cli_thumbnail` y `cli_search` no llaman a `eframe`.

```rust
// crates/salas-ui/src/lib.rs
pub fn run(icon: egui::IconData) -> eframe::Result;                     // se mantiene
pub fn run_with_file(icon: egui::IconData, path: Option<PathBuf>) -> eframe::Result;

/// Renderiza el mapa del primer documento de `input` como PNG cuadrado de `size` px.
/// Acepta .grsx y cualquier formato de `formats::openable_extensions()`.
pub fn thumbnail_png(input: &Path, size: u32) -> Result<Vec<u8>, String>;

pub struct Found { pub path: PathBuf, pub name: String, pub len: usize }
/// Busca secuencias cuyo nombre o accession contenga `query`, en `roots`.
pub fn search_paths(query: &str, roots: &[PathBuf], limit: usize) -> Vec<Found>;
```

`run` pasa a ser `run_with_file(icon, None)`. En `run_with_file`, dentro del closure de
`run_native` y después de `Salas::default()`, si hay ruta: `app.open_session(path)` si
la extensión es `grsx`, si no `app.open_sequence(path)`. Eso obliga a hacer
`pub(crate)` → `pub` esos dos métodos de `app/session_actions.rs:14` y `:352`, o mejor,
añadir en `app.rs` un `pub fn open_initial_path(&mut self, path: PathBuf)` que decida
por la extensión. Haz lo segundo: un método, no dos visibilidades sueltas.

**`save_path` al abrir una sesión**: hoy `open_session_now` (`app/session_actions.rs:382`)
restaura los documentos con `replace_documents` pero no fija `storage.save_path`.
Tras el `self.replace_documents(...)` (`:412`), recorre `self.tabs` y pon
`document.storage.save_path = Some(path.clone())` en cada `Tab::Sequence`. Así
«Guardar sesión» de una sesión recibida de Severo escribe donde se abrió. Test:
`opening_a_session_sets_the_save_path_of_every_document` en `app/tests.rs`.

## Miniatura

```rust
// crates/salas-ui/src/thumbnail.rs
pub fn thumbnail_png(input: &Path, size: u32) -> Result<Vec<u8>, String> {
    // 1. Carga: session::load_session para .grsx, formats::read_imported_path si no.
    // 2. Construye un Document y su DocumentDerived (como hace Document::from_stored / from_import).
    // 3. let svg = crate::ui::map_export::map_svg(&document.view, &document.derived)?;
    // 4. usvg::Tree::from_str + resvg::render sobre un tiny_skia::Pixmap de size×size,
    //    con la transformación de escala que encaja el SVG en el cuadrado.
    // 5. pixmap.encode_png()
}
```

`map_svg` (`ui/map_export.rs:139`) ya es totalmente headless: crea su propio
`egui::Context` y llama a `ui::fonts::setup` (`map_export.rs:115-118`). No hace falta
ventana ni GPU. Eso es lo que hace esta tarea barata.

`usvg::Options` de `map_export.rs:188` (`fn pdf_options`) ya carga las fuentes del
proyecto: reutilízala en vez de escribir otra (hazla `pub(crate) fn svg_options`).

`packaging/salas.thumbnailer`:

```ini
[Thumbnailer Entry]
TryExec=salas
Exec=salas thumbnail -s %s %i %o
MimeType=application/x-salas-session;chemical/seq-na-genbank;
```

`packaging/salas-mime.xml`: un `mime-type` para `application/x-salas-session` con
`<glob pattern="*.grsx"/>` y `<magic>` sobre `PK\x03\x04` + la entrada `manifest.json`
(si el `magic` resulta frágil, deja solo el `glob`; es suficiente).

En `build-deb.sh` y `build-linux.sh`: instalar el `.thumbnailer` en
`/usr/share/thumbnailers/`, el XML en `/usr/share/mime/packages/`, y llamar a
`update-mime-database` en el `postinst` del deb.

`salas.desktop`: `Exec=salas %f` y `MimeType=application/x-salas-session;`.

## Severo

Contrato cerrado con el otro repo. **No toques `~/Proyectos/Severo`.**

```rust
// services/severo.rs
/// Carpeta de datos de Severo. `None` si no se puede determinar.
pub fn data_dir() -> Option<PathBuf>;
/// Escribe la sesión en <data_dir>/inbox/<uuid>.grsx. Crea inbox/ si falta.
pub fn send(documents: &[StoredDocument], active: Option<usize>) -> Result<PathBuf, String>;
```

Reglas exactas:

- Carpeta: si existe `SEVERO_DATA`, su **carpeta padre**; si no, Linux `$XDG_DATA_HOME/severo` o `~/.local/share/severo`; macOS `~/Library/Application Support/severo`; Windows `%APPDATA%\severo`. Usa la crate `dirs` que ya está en el workspace.
- Si la carpeta de Severo **no existe**, no la crees: devuelve un error que diga que Severo no está instalado o no se ha ejecutado nunca.
- `inbox/` sí se crea si falta.
- Escribe `<uuid>.grsx.tmp` y luego `rename` al nombre final (escritura atómica; `rename` dentro del mismo sistema de ficheros).
- UUID: no añadas una crate. `format!("{:016x}{:016x}", nanos, pid_y_contador)` con `SystemTime::UNIX_EPOCH` y un `AtomicU64` basta y es único de sobra para un buzón local. Comenta por qué no es un UUID v4.
- El `.grsx` lo escribe `session::save_session` (`crates/salas-session/src/save.rs`), sin cambios: manifiesto `version = 1`, `format = "genotools-session"`, varios documentos permitidos.

Integración: `Command::SendToSevero` en `FILE_MENU` tras `Cmd(SaveAll)`, etiqueta
`tr!("Send to Severo", "Enviar a Severo")`, `enabled: st.sequence_docs >= 1`, brazo en
`app/layout.rs` junto a `Command::SaveAll` (`layout.rs:867`) que llama a
`self.session_documents()` (`app/session_actions.rs:473`) → `severo::send` → `self.notice`
con la ruta o `self.error`.

## Tests

`services/severo.rs`:
- `data_dir_prefers_the_parent_of_severo_data` (con `SEVERO_DATA` apuntando a un temporal; usa `std::env::set_var` dentro de un test serializado o, mejor, extrae `fn data_dir_from(env: Option<&Path>, home: &Path) -> Option<PathBuf>` y prueba esa, sin tocar el entorno).
- `sending_to_a_missing_severo_folder_is_an_error`
- `send_creates_the_inbox_and_leaves_no_tmp_file`
- `two_sends_in_the_same_millisecond_get_different_names`

`thumbnail.rs`:
- `a_genbank_file_renders_a_non_empty_png`
- `the_png_is_the_requested_size`
- `an_unreadable_file_is_an_error_not_a_panic`

`salas-app/src/main.rs`:
- `thumbnail_args_parse_size_and_paths`
- `a_bare_path_is_treated_as_a_file_to_open`

`app/tests.rs`:
- `opening_a_session_sets_the_save_path_of_every_document`

## Terminado cuando

`cargo run -p salas -- thumbnail -s 256 tests/fixtures/<algo>.gb /tmp/t.png` escribe un
PNG de 256×256 que se ve como el mapa; `cargo run -p salas -- <fichero.gb>` abre la app
con el documento; `salas search <nombre>` imprime JSON. Las tres cosas no abren ventana
cuando no deben. El `.desktop` y los dos ficheros de empaquetado están en `packaging/`
y los scripts los instalan.

---

# T8 — Plugins sin tocar el núcleo

Procesos externos, no bibliotecas dinámicas: sin ABI inestable, sin que un plugin
pueda tumbar la app, y sin dependencias nuevas. Precedente directo en el árbol:
`crates/salas-core/src/analysis/external_align.rs` (detección en `PATH`, `Command`,
timeout, cancelación) — **léelo antes de escribir nada y copia su forma**.

## Modelo de confianza, explícito

- Los plugins se buscan en `<config_dir>/salas/plugins/<nombre>/plugin.json` (usa `crate::config::config_path`, ya importado en `app.rs:48`), y en las carpetas extra que el usuario añada en Ajustes.
- Un plugin recién descubierto está **deshabilitado**. El usuario lo habilita uno a uno en Ajustes, en un panel que muestra la ruta exacta del ejecutable y el texto: `tr!("Plugins run as programs with your permissions. Only enable plugins you trust.", "Los plugins se ejecutan como programas con tus permisos. Habilita solo los que te merezcan confianza.")`
- La lista de habilitados vive en `Settings` por **ruta absoluta del ejecutable**, no por nombre: mover o sustituir el binario lo vuelve a dejar deshabilitado.
- El plugin recibe los datos por stdin y responde por stdout. Nunca se le pasa la clave de NVIDIA ni ninguna otra credencial.
- Timeout de 60 s y un proceso a la vez, como `external_align.rs:39`.

## Formato

`plugin.json`:

```json
{
  "schema": 1,
  "name": "Reverse complement",
  "name_es": "Complemento inverso",
  "description": "…",
  "exec": "./rc",
  "kind": "sequence-transform"
}
```

Un solo `kind` en esta tarea: `sequence-transform`. Entrada y salida por stdout, JSON
de una línea:

```jsonc
// stdin
{"schema":1,"name":"pUC19","kind":"dna","topology":"circular","residues":"ATGC…","selection":{"start":10,"len":20}}
// stdout: o bien
{"residues":"…","name":"pUC19 rc","notice":"…"}
// o bien
{"error":"…"}
```

```rust
// services/plugins.rs
pub struct Plugin {
    pub name: String,
    pub name_es: Option<String>,
    pub description: String,
    pub exec: PathBuf,       // absoluta, resuelta contra la carpeta del plugin.json
    pub manifest: PathBuf,
}

pub enum PluginError { NoManifest, BadManifest(String), UnknownSchema(u32), MissingExec(PathBuf) }

/// Lee todos los plugin.json de `dirs`; los manifiestos rotos se saltan y se devuelven aparte.
pub fn discover(dirs: &[PathBuf]) -> (Vec<Plugin>, Vec<(PathBuf, PluginError)>);

pub struct Request { pub name: String, pub kind: SeqKind, pub topology: Topology,
                     pub residues: String, pub selection: Option<(usize, usize)> }
pub struct Response { pub residues: String, pub name: Option<String>, pub notice: Option<String> }

/// Ejecuta el plugin. Bloquea hasta 60 s; llámalo desde un hilo, no desde el frame.
pub fn run(plugin: &Plugin, request: &Request) -> Result<Response, String>;

impl Plugin { pub fn label(&self) -> String; }  // name_es con Lang::Es, name si no
```

- `run` valida la respuesta: `residues` no vacío, solo caracteres válidos para el `kind` (reutiliza lo que ya valida `formats::fasta::guess_kind` / el validador de `model`), y longitud ≤ la del documento × 4 (un plugin no debería hacer explotar la memoria). Lo que falle es un `Err` traducido, no un `panic`.
- El resultado se aplica al documento **por `History`** (`replace_all`, `crates/salas-core/src/model/edit.rs`), nunca escribiendo `residues` a mano: así el deshacer y el remapeo de features siguen funcionando. Es la regla de `CLAUDE.md`.

## Integración

- `services/mod.rs` — `pub mod plugins;`
- `commands.rs` — **no** metas un `Command` por plugin: el registro de comandos es estático y se prueba con `menu_labels_are_unique` (`commands.rs:613`). En su lugar, un único `Command::OpenPlugins` («Plugins…») al final de `TOOLS_MENU`, que abre un panel con la lista; desde ahí se ejecuta. Un submenú dinámico rompería el registro.
- `app.rs` — `plugins: Vec<Plugin>` + `plugin_errors`, poblados una vez en `Default` (no por frame) y recargables con un botón «Recargar» del panel.
- `settings.rs:177` — `#[serde(default)] pub plugin_dirs: Vec<PathBuf>` y `#[serde(default)] pub enabled_plugins: Vec<PathBuf>`.
- `settings_window.rs` — panel de plugins con el aviso de confianza.
- La ejecución va en un hilo con `Receiver`, patrón de `blast.rs`, **no** en `JobRequest` (un plugin colgado no debe bloquear la única ranura de trabajo).

## Tests

- `a_valid_manifest_is_discovered`
- `a_manifest_with_an_unknown_schema_is_reported_not_discovered`
- `a_manifest_pointing_to_a_missing_exec_is_reported`
- `a_broken_manifest_does_not_hide_the_valid_ones` (dos carpetas, una rota)
- `the_exec_path_is_resolved_against_the_manifest_folder`
- `a_plugin_returning_invalid_residues_is_an_error`
- `a_plugin_returning_an_error_object_shows_its_message`
- `a_plugin_is_disabled_until_the_user_enables_its_exact_path`
- `moving_the_executable_disables_the_plugin_again`
- `running_a_plugin_applies_the_result_through_history` (en `app/tests.rs`: comprueba que después se puede deshacer)

Para los tests de ejecución, escribe un script falso en un temporal, como hizo la
fase 16 con los aligners externos (`external_align.rs` se probó solo con scripts
falsos, ningún programa real). Declara lo mismo aquí.

## Terminado cuando

Un plugin de ejemplo de 15 líneas (script de shell que invierte la secuencia) se
descubre, se habilita, se ejecuta sobre un documento y el cambio se deshace con Ctrl+Z.
Un manifiesto roto no impide cargar los demás ni rompe la app.

---

# Resumen de lo que queda fuera, declarado

| Pedido | Estado |
|---|---|
| Extensión de Chrome/Firefox para NCBI/UniProt | **No se hace.** Sustituida por el buscador embebido (T1), que es lo que el usuario decidió. |
| QuickLook / `.mdimporter` de macOS | **No se hace aquí.** Imposible de compilar y probar en esta máquina. T7 deja el CLI que invocaría. |
| `IThumbnailProvider` de Windows (DLL COM) | **No se hace aquí**, mismo motivo. |
| Runner de KRunner y search provider de GNOME | **No se hace.** Exigen un servicio D-Bus imposible de probar en los tests. T7 deja `salas search` como su motor. |
| Suite PHYLIP completa (`dnaml`, `proml`, `dnapenny`, `drawtree`) | **No se hace.** T5 cubre distancias, NJ/UPGMA, parsimonia heurística, bootstrap y consenso: lo que alimenta un visor básico. |
| Port del motor de Jalview | **No se hace.** T4 porta ClustalX, conservación y quality, que es lo que se ve. |
| Múltiples `kind` de plugin | **No se hace.** T8 define uno (`sequence-transform`) y deja el `schema` versionado para los demás. |
| API ESMFold de esmatlas | Muerta (410). No se usa. |

# Riesgos conocidos

1. **El formato de respuesta de NIM ESMFold (`{"pdbs":[…]}`) no está verificado.** T3 lo trata como no garantizado: si no cuadra, sale un error traducido.
2. **`run_native` dentro de un subcomando**: si por error `cli_thumbnail` arrastra `eframe`, la miniatura intentará abrir una ventana en un entorno sin pantalla. El test `a_genbank_file_renders_a_non_empty_png` debe correr en CI headless para cazarlo.
3. **`map_svg` crea un `egui::Context` por llamada** y hace dos pasadas de layout (`map_export.rs:120`). Para una miniatura está bien; para un lote de cientos de ficheros no. No es el caso de uso.
4. **El bootstrap con 1000 réplicas sobre 100 taxones** puede tardar minutos; por eso va en `JobRequest` con cancelación y progreso. Pon un tope por defecto de 100 réplicas en el diálogo.
5. **Las reglas de Clustal X con umbral estricto** (`>` y no `>=`) son la parte más fácil de equivocar; el test `clustalx_thresholds_are_strict_not_inclusive` existe para eso.
6. **Los 16 snapshots wgpu que ya fallan** harán ruido en cada `cargo test`. Compara contra la lista de `CLAUDE.md` antes de dar por rota una tarea.

## Adenda (prevalece sobre lo anterior)

### T4 ampliada: el motor de Jalview como base
El usuario pidió un visor «rollo Jalview» portando su motor. Además de ClustalX, conservación y quality, T4 porta en `salas-core` (con cabecera de atribución GPL-3+ a Jalview en cada fichero portado; fuentes en https://gitlab.jalview.org/jalview/jalview, rama develop):
- esquemas de color de `schemes/ResidueProperties.java`: Zappo, Taylor, Hydrophobicity, Helix/Strand/Turn propensity, Buried index, % identity, BLOSUM62, nucleótidos; umbral por identidad y atenuado por conservación;
- orden de filas (por nombre, identidad con la referencia, árbol, original), columnas/filas ocultables, quitar columnas solo-gap y secuencias redundantes (umbral %id);
- pistas de anotación bajo el alineamiento (conservación, quality, consenso con %id, ocupación), selección de bloque y copiar como FASTA, vista con ajuste de línea (wrap) y exportación FASTA/Clustal de lo visible.
La vista dibuja solo lo visible (alineamientos grandes).

### T9: búsqueda desde el escritorio (Linux)
`salas search-provider`: servicio D-Bus de sesión que implementa `org.kde.krunner1` y `org.gnome.Shell.SearchProvider2` sobre el mismo motor que `salas search`, con `zbus` (ya en Cargo.lock; dependencia solo en Linux, `cfg(target_os = "linux")`). Activar un resultado ejecuta `salas <fichero>`. Carpetas indexadas: las recientes de Salas y ~/Documents, con límites de tamaño y profundidad. Instalar en packaging/ el .desktop de KRunner dbusplugins, el .ini de GNOME search-providers y los ficheros D-Bus .service. Tests: lógica de coincidencia y forma de las respuestas sin bus.
