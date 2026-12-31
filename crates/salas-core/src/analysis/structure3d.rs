//! Lectura mínima de estructuras PDB y mmCIF y geometría para el visor 3D.

use std::collections::HashMap;
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub struct Atom {
    pub serial: u32,
    /// Sin recortar; el recorte es cosa de quien dibuja.
    pub name: String,
    pub residue: String,
    // shortcut: un solo carácter por cadena (los ids largos de mmCIF se truncan), pasar a String si
    // hay que abrir ensamblados con más cadenas que letras.
    pub chain: char,
    pub residue_seq: i32,
    pub pos: [f64; 3],
    pub element: String,
    /// B-factor; en los modelos de AlphaFold es el pLDDT (0-100).
    pub b_factor: f32,
}

impl Atom {
    /// Carbono alfa (un calcio también se llama «CA»).
    pub fn is_alpha_carbon(&self) -> bool {
        self.name.trim() == "CA" && !self.element.eq_ignore_ascii_case("CA")
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    pub atoms: Vec<Atom>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Structure {
    pub name: String,
    pub models: Vec<Model>,
    /// Lo que diga el fichero: AlphaFold marca sus PDB en los REMARK.
    pub is_predicted: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum StructureError {
    Empty,
    NoAtoms,
    BadLine(usize),
    TooManyAtoms { atoms: usize, limit: usize },
}

impl fmt::Display for StructureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Empty => tr!("the file is empty", "el archivo está vacío").to_owned(),
            Self::NoAtoms => tr!("no atoms were found", "no se encontraron átomos").to_owned(),
            Self::BadLine(line) => {
                trf!(
                    "line {line} is malformed",
                    "la línea {line} está mal formada"
                )
            }
            Self::TooManyAtoms { limit, .. } => {
                trf!("more than {limit} atoms", "más de {limit} átomos")
            }
        };
        f.write_str(&text)
    }
}

impl std::error::Error for StructureError {}

pub const MAX_ATOMS: usize = 200_000;

/// Reúne los átomos por modelo y aplica el límite común a los dos formatos.
#[derive(Default)]
struct Builder {
    models: Vec<Model>,
    atoms: usize,
}

impl Builder {
    fn new_model(&mut self) {
        self.models.push(Model::default());
    }

    fn push(&mut self, atom: Atom) -> Result<(), StructureError> {
        self.atoms += 1;
        if self.atoms > MAX_ATOMS {
            return Err(StructureError::TooManyAtoms {
                atoms: self.atoms,
                limit: MAX_ATOMS,
            });
        }
        if self.models.is_empty() {
            self.new_model();
        }
        if let Some(model) = self.models.last_mut() {
            model.atoms.push(atom);
        }
        Ok(())
    }

    fn finish(mut self, is_predicted: bool) -> Result<Structure, StructureError> {
        self.models.retain(|model| !model.atoms.is_empty());
        if self.models.is_empty() {
            return Err(StructureError::NoAtoms);
        }
        Ok(Structure {
            name: String::new(),
            models: self.models,
            is_predicted,
        })
    }
}

/// `nan` e `inf` se leen como números, pero romperían el encuadre.
fn coordinate(text: &str) -> Option<f64> {
    text.trim().parse().ok().filter(|v: &f64| v.is_finite())
}

fn pdb_atom(line: &str) -> Option<Atom> {
    let field = |from: usize, to: usize| line.get(from..to);
    let optional = |from: usize, to: usize| line.get(from..to.min(line.len())).unwrap_or("");
    let name = field(12, 16)?.to_owned();
    let mut element = optional(76, 78).trim().to_owned();
    if element.is_empty() {
        element = name
            .chars()
            .find(char::is_ascii_alphabetic)
            .map(String::from)
            .unwrap_or_default();
    }
    Some(Atom {
        // Por encima de 99 999 átomos el serial no cabe y no se usa para nada.
        serial: field(6, 11)?.trim().parse().unwrap_or(0),
        residue: field(17, 20)?.trim().to_owned(),
        chain: field(21, 22)?.chars().next()?,
        residue_seq: field(22, 26)?.trim().parse().ok()?,
        pos: [
            coordinate(field(30, 38)?)?,
            coordinate(field(38, 46)?)?,
            coordinate(field(46, 54)?)?,
        ],
        b_factor: optional(60, 66).trim().parse().unwrap_or(0.0),
        element,
        name,
    })
}

pub fn parse_pdb(text: &str) -> Result<Structure, StructureError> {
    let mut builder = Builder::default();
    let mut is_predicted = false;
    for (index, line) in text.lines().enumerate() {
        if line.starts_with("ATOM  ") || line.starts_with("HETATM") {
            builder.push(pdb_atom(line).ok_or(StructureError::BadLine(index + 1))?)?;
        } else if line.starts_with("MODEL ") {
            builder.new_model();
        } else if line.starts_with("REMARK") {
            is_predicted |= line.to_ascii_uppercase().contains("ALPHAFOLD");
        }
    }
    builder.finish(is_predicted)
}

/// Parte una línea mmCIF en valores, quitando las comillas.
// shortcut: los valores multilínea de mmCIF (;…;) no se leen; ningún campo de _atom_site los usa en
// la práctica.
fn cif_tokens<'a>(line: &'a str, out: &mut Vec<&'a str>) {
    let mut rest = line.trim_start();
    while let Some(first) = rest.chars().next() {
        if first == '#' {
            break;
        }
        let (token, tail) = if first == '"' || first == '\'' {
            let body = &rest[1..];
            // La comilla solo cierra si la sigue un espacio o el final.
            let end = body
                .match_indices(first)
                .map(|(i, _)| i)
                .find(|&i| body[i + 1..].chars().next().is_none_or(char::is_whitespace))
                .unwrap_or(body.len());
            (&body[..end], body.get(end + 1..).unwrap_or(""))
        } else {
            rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len()))
        };
        out.push(token);
        rest = tail.trim_start();
    }
}

pub fn parse_mmcif(text: &str) -> Result<Structure, StructureError> {
    let mut builder = Builder::default();
    let is_predicted = text.trim_start().starts_with("data_AF-");
    let mut columns: Vec<&str> = Vec::new();
    let mut row: Vec<&str> = Vec::new();
    let mut model_number = None;
    let mut last_line = 0;

    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if let Some(column) = trimmed.strip_prefix("_atom_site.") {
            columns.push(column);
            continue;
        }
        if columns.is_empty() {
            continue;
        }
        if trimmed.starts_with(['_', '#'])
            || trimmed.starts_with("loop_")
            || trimmed.starts_with("data_")
        {
            break;
        }
        last_line = index + 1;
        cif_tokens(line, &mut row);
        while row.len() >= columns.len() {
            let values: Vec<&str> = row.drain(..columns.len()).collect();
            let get = |key: &str| {
                columns
                    .iter()
                    .position(|c| *c == key)
                    .map(|i| values[i])
                    .filter(|v| *v != "." && *v != "?")
            };
            let atom = (|| {
                Some(Atom {
                    serial: get("id").and_then(|v| v.parse().ok()).unwrap_or(0),
                    name: get("label_atom_id")?.to_owned(),
                    residue: get("label_comp_id")?.to_owned(),
                    chain: get("auth_asym_id")
                        .or_else(|| get("label_asym_id"))
                        .and_then(|v| v.chars().next())
                        .unwrap_or(' '),
                    residue_seq: get("auth_seq_id").and_then(|v| v.parse().ok()).unwrap_or(0),
                    pos: [
                        coordinate(get("Cartn_x")?)?,
                        coordinate(get("Cartn_y")?)?,
                        coordinate(get("Cartn_z")?)?,
                    ],
                    element: get("type_symbol").unwrap_or("").to_owned(),
                    b_factor: get("B_iso_or_equiv")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0.0),
                })
            })()
            .ok_or(StructureError::BadLine(index + 1))?;
            let number = get("pdbx_PDB_model_num");
            if number != model_number {
                model_number = number;
                builder.new_model();
            }
            builder.push(atom)?;
        }
    }
    // Una fila a medias es un fichero truncado.
    if !row.is_empty() {
        return Err(StructureError::BadLine(last_line));
    }
    builder.finish(is_predicted)
}

/// Elige por el contenido (`data_` al principio = mmCIF), no por la extensión.
pub fn parse(text: &str, name: &str) -> Result<Structure, StructureError> {
    let first = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .ok_or(StructureError::Empty)?;
    let mut structure = if first.starts_with("data_") {
        parse_mmcif(text)?
    } else {
        parse_pdb(text)?
    };
    structure.name = name.to_owned();
    Ok(structure)
}

impl Structure {
    pub fn chains(&self) -> Vec<char> {
        let mut chains = Vec::new();
        for atom in self.models.iter().flat_map(|m| &m.atoms) {
            if !chains.contains(&atom.chain) {
                chains.push(atom.chain);
            }
        }
        chains
    }

    fn atoms(&self, model: usize) -> &[Atom] {
        self.models.get(model).map_or(&[], |m| &m.atoms)
    }

    /// Centro geométrico y radio del modelo `model`, para encuadrar la vista.
    pub fn bounds(&self, model: usize) -> ([f64; 3], f64) {
        let atoms = self.atoms(model);
        let mut center = [0.0; 3];
        for atom in atoms {
            for (sum, v) in center.iter_mut().zip(atom.pos) {
                *sum += v / atoms.len() as f64;
            }
        }
        let radius = atoms
            .iter()
            .map(|a| length(a.pos, center))
            .fold(0.0, f64::max);
        (center, radius)
    }

    /// Trazas Cα por cadena, en orden de `residue_seq`.
    pub fn ca_trace(&self, model: usize) -> Vec<(char, Vec<usize>)> {
        let atoms = self.atoms(model);
        let mut traces: Vec<(char, Vec<usize>)> = Vec::new();
        for (index, atom) in atoms.iter().enumerate() {
            if !atom.is_alpha_carbon() {
                continue;
            }
            match traces.iter_mut().find(|(chain, _)| *chain == atom.chain) {
                Some((_, trace)) => trace.push(index),
                None => traces.push((atom.chain, vec![index])),
            }
        }
        for (_, trace) in &mut traces {
            trace.sort_by_key(|&i| atoms[i].residue_seq);
        }
        traces
    }

    /// Enlaces por distancia entre átomos del mismo residuo y peptídicos C-N.
    // shortcut: enlaces por distancia con corte fijo de 1,9 Å, sin tabla de residuos ni enlaces
    // disulfuro; subir a una tabla CONECT/por residuo si aparecen artefactos.
    pub fn bonds(&self, model: usize) -> Vec<(usize, usize)> {
        let atoms = self.atoms(model);
        let cell = |a: &Atom| a.pos.map(|v| (v / 2.0).floor() as i32);
        let mut grid: HashMap<[i32; 3], Vec<usize>> = HashMap::new();
        let mut bonds = Vec::new();
        for (j, b) in atoms.iter().enumerate() {
            let [x, y, z] = cell(b);
            // Solo contra los ya insertados: cada par se mira una vez.
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        let key = [
                            x.saturating_add(dx),
                            y.saturating_add(dy),
                            z.saturating_add(dz),
                        ];
                        for &i in grid.get(&key).into_iter().flatten() {
                            if bonded(&atoms[i], b) {
                                bonds.push((i, j));
                            }
                        }
                    }
                }
            }
            grid.entry([x, y, z]).or_default().push(j);
        }
        bonds
    }
}

/// `a` va antes que `b` en el fichero.
fn bonded(a: &Atom, b: &Atom) -> bool {
    if a.chain != b.chain {
        return false;
    }
    let d = distance(a, b);
    let same_residue = a.residue_seq == b.residue_seq && a.residue == b.residue;
    // Dos nombres iguales en un residuo son posiciones alternativas, no un enlace.
    (same_residue && a.name != b.name && d <= 1.9)
        || (a.name.trim() == "C"
            && b.name.trim() == "N"
            && matches!(b.residue_seq.saturating_sub(a.residue_seq), 0 | 1)
            && d <= 2.0)
}

fn length(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

/// En Å.
pub fn distance(a: &Atom, b: &Atom) -> f64 {
    length(a.pos, b.pos)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str =
        "ATOM      1  N   THR A   1      17.047  14.099   3.625  1.00 13.79           N  ";

    fn atom(name: &str, residue_seq: i32, x: f64, y: f64) -> Atom {
        Atom {
            serial: 0,
            name: name.to_owned(),
            residue: "ALA".to_owned(),
            chain: 'A',
            residue_seq,
            pos: [x, y, 0.0],
            element: "C".to_owned(),
            b_factor: 0.0,
        }
    }

    #[test]
    fn pdb_atom_line_parses_columns() {
        let s = parse(LINE, "1crn").unwrap();
        let a = &s.models[0].atoms[0];
        assert_eq!((a.serial, a.name.as_str(), a.chain), (1, " N  ", 'A'));
        assert_eq!((a.residue.as_str(), a.residue_seq), ("THR", 1));
        assert_eq!(a.pos, [17.047, 14.099, 3.625]);
        assert_eq!((a.element.as_str(), a.b_factor), ("N", 13.79));
        assert_eq!(
            parse_pdb("ATOM      1  N   THR A   1      xx"),
            Err(StructureError::BadLine(1))
        );
    }

    #[test]
    fn pdb_models_are_separated_by_model_records() {
        let text = format!("MODEL        1\n{LINE}\nENDMDL\nMODEL        2\n{LINE}\nENDMDL\n");
        let s = parse_pdb(&text).unwrap();
        assert_eq!(s.models.len(), 2);
        assert_eq!(s.models[1].atoms.len(), 1);
    }

    #[test]
    fn mmcif_loop_respects_the_declared_column_order() {
        let cif = |columns: &[&str], values: &[&str]| {
            let header: String = columns
                .iter()
                .map(|c| format!("_atom_site.{c}\n"))
                .collect();
            format!("data_x\nloop_\n{header}{}\n#\n", values.join(" "))
        };
        let mut columns = [
            "id",
            "type_symbol",
            "label_atom_id",
            "label_comp_id",
            "auth_asym_id",
            "auth_seq_id",
            "Cartn_x",
            "Cartn_y",
            "Cartn_z",
            "B_iso_or_equiv",
        ];
        let mut values = ["1", "C", "CA", "ALA", "B", "7", "1.0", "2.0", "3.0", "9.5"];
        let a = parse(&cif(&columns, &values), "x").unwrap();
        columns.reverse();
        values.reverse();
        let b = parse(&cif(&columns, &values), "x").unwrap();
        assert_eq!(a, b);
        assert_eq!(a.models[0].atoms[0].pos, [1.0, 2.0, 3.0]);
        assert_eq!(a.models[0].atoms[0].chain, 'B');
    }

    #[test]
    fn mmcif_quoted_values_are_unquoted() {
        let text = "data_x\nloop_\n_atom_site.label_atom_id\n_atom_site.label_comp_id\n\
                    _atom_site.Cartn_x\n_atom_site.Cartn_y\n_atom_site.Cartn_z\n\
                    \"C1'\" 'DA' 0 0 0\n";
        let a = &parse_mmcif(text).unwrap().models[0].atoms[0];
        assert_eq!((a.name.as_str(), a.residue.as_str()), ("C1'", "DA"));
    }

    #[test]
    fn distance_between_two_atoms_is_in_angstroms() {
        let d = distance(&atom("C", 1, 0.0, 0.0), &atom("C", 1, 3.0, 4.0));
        assert_eq!(d, 5.0);
    }

    #[test]
    fn bonds_link_consecutive_backbone_atoms() {
        let s = Structure {
            name: String::new(),
            models: vec![Model {
                atoms: vec![
                    atom("CA", 1, 0.0, 0.0),
                    atom("C", 1, 1.5, 0.0),
                    atom("N", 2, 2.8, 0.0),
                    atom("CA", 2, 4.3, 0.0),
                ],
            }],
            is_predicted: false,
        };
        assert_eq!(s.bonds(0), [(0, 1), (1, 2), (2, 3)]);
        assert_eq!(s.ca_trace(0), [('A', vec![0, 3])]);
    }

    #[test]
    fn a_file_without_atoms_is_an_error() {
        assert_eq!(
            parse("HEADER    X\nEND\n", "x"),
            Err(StructureError::NoAtoms)
        );
        assert_eq!(parse("data_x\n", "x"), Err(StructureError::NoAtoms));
        assert_eq!(parse("\n", "x"), Err(StructureError::Empty));
    }

    #[test]
    fn too_many_atoms_is_an_error_not_a_panic() {
        let text = format!("{LINE}\n").repeat(MAX_ATOMS + 1);
        assert!(matches!(
            parse_pdb(&text),
            Err(StructureError::TooManyAtoms { .. })
        ));
    }

    #[test]
    fn alphafold_remark_marks_the_structure_as_predicted() {
        assert!(!parse_pdb(LINE).unwrap().is_predicted);
        let text = format!("REMARK   1 PREDICTION WITH ALPHAFOLD.\n{LINE}\n");
        assert!(parse_pdb(&text).unwrap().is_predicted);
    }
}
