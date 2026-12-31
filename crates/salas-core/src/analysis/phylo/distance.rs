//! Matrices de distancias evolutivas a partir de un alineamiento. Cada par usa
//! solo las columnas con residuo conocido en ambas filas.

use std::fmt;

use crate::analysis::msa::MsaRow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DnaModel {
    P,
    Jc69,
    K2p,
    F84,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProteinModel {
    P,
    Kimura,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DistanceMatrix {
    pub names: Vec<String>,
    /// Triangular inferior sin diagonal: (1,0), (2,0), (2,1)…
    pub values: Vec<f64>,
}

impl DistanceMatrix {
    pub fn get(&self, i: usize, j: usize) -> f64 {
        if i == j {
            return 0.0;
        }
        let (high, low) = (i.max(j), i.min(j));
        self.values[high * (high - 1) / 2 + low]
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DistanceError {
    TooFewSequences,
    /// El bootstrap y el consenso no admiten más (`Tree::splits`).
    TooManySequences {
        limit: usize,
    },
    UnequalLengths,
    /// Las filas `i` y `j` no comparten ninguna columna con residuo.
    NoOverlap {
        i: usize,
        j: usize,
    },
    Saturated {
        i: usize,
        j: usize,
    },
}

impl fmt::Display for DistanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match *self {
            Self::TooFewSequences => trf!(
                "At least two sequences are needed.",
                "Hacen falta al menos dos secuencias."
            ),
            Self::TooManySequences { limit } => trf!(
                "Bootstrap is limited to {limit} sequences.",
                "El bootstrap está limitado a {limit} secuencias."
            ),
            Self::UnequalLengths => trf!(
                "The aligned rows have different lengths.",
                "Las filas alineadas tienen distinta longitud."
            ),
            Self::NoOverlap { i, j } => {
                let (i, j) = (i + 1, j + 1);
                trf!(
                    "Sequences {i} and {j} share no comparable positions.",
                    "Las secuencias {i} y {j} no comparten posiciones comparables."
                )
            }
            Self::Saturated { i, j } => {
                let (i, j) = (i + 1, j + 1);
                trf!(
                    "Sequences {i} and {j} are too different for this model (saturated).",
                    "Las secuencias {i} y {j} difieren demasiado para este modelo (saturación)."
                )
            }
        };
        f.write_str(&text)
    }
}

impl std::error::Error for DistanceError {}

pub(crate) fn check_rows(rows: &[MsaRow]) -> Result<(), DistanceError> {
    if rows.len() < 2 {
        return Err(DistanceError::TooFewSequences);
    }
    if rows
        .iter()
        .any(|row| row.sequence.len() != rows[0].sequence.len())
    {
        return Err(DistanceError::UnequalLengths);
    }
    Ok(())
}

/// A, C, G, T/U → 0..4; cualquier otra cosa (hueco, ambigüedad) no se compara.
fn base(residue: u8) -> Option<usize> {
    match residue.to_ascii_uppercase() {
        b'A' => Some(0),
        b'C' => Some(1),
        b'G' => Some(2),
        b'T' | b'U' => Some(3),
        _ => None,
    }
}

fn amino(residue: u8) -> Option<u8> {
    let residue = residue.to_ascii_uppercase();
    (residue.is_ascii_uppercase() && residue != b'X').then_some(residue)
}

fn matrix(
    rows: &[MsaRow],
    pair: impl Fn(&[u8], &[u8]) -> Option<Option<f64>>,
) -> Result<DistanceMatrix, DistanceError> {
    check_rows(rows)?;
    let mut values = Vec::with_capacity(rows.len() * (rows.len() - 1) / 2);
    for i in 1..rows.len() {
        for j in 0..i {
            let (a, b) = (rows[i].sequence.as_bytes(), rows[j].sequence.as_bytes());
            // Fuera `None`: sin columnas comparables. Dentro `None`: saturado.
            let distance = pair(a, b)
                .ok_or(DistanceError::NoOverlap { i: j, j: i })?
                .filter(|distance| distance.is_finite())
                .ok_or(DistanceError::Saturated { i: j, j: i })?;
            // `+ 0.0` quita el cero negativo de -ln(1).
            values.push(distance + 0.0);
        }
    }
    Ok(DistanceMatrix {
        names: super::unique_names(rows),
        values,
    })
}

/// -ln(x), o `None` si el modelo está saturado.
fn minus_ln(x: f64) -> Option<f64> {
    (x > 0.0).then(|| -x.ln())
}

pub fn dna_distances(rows: &[MsaRow], model: DnaModel) -> Result<DistanceMatrix, DistanceError> {
    // Frecuencias de base de todo el alineamiento (solo las usa F84).
    let mut counts = [0.0_f64; 4];
    for row in rows {
        for index in row.sequence.bytes().filter_map(base) {
            counts[index] += 1.0;
        }
    }
    let total: f64 = counts.iter().sum();
    // Si falta alguna base el modelo degenera; se usan frecuencias iguales.
    let frequencies = if counts.contains(&0.0) {
        [0.25; 4]
    } else {
        counts.map(|count| count / total)
    };

    matrix(rows, |a, b| {
        let mut pairs = [[0u32; 4]; 4];
        for (&x, &y) in a.iter().zip(b) {
            if let (Some(x), Some(y)) = (base(x), base(y)) {
                pairs[x][y] += 1;
            }
        }
        let n: u32 = pairs.iter().flatten().sum();
        if n == 0 {
            return None;
        }
        let fraction = |count: u32| f64::from(count) / f64::from(n);
        let same: u32 = (0..4).map(|k| pairs[k][k]).sum();
        // Transiciones: A<->G (0,2) y C<->T (1,3).
        let transitions = pairs[0][2] + pairs[2][0] + pairs[1][3] + pairs[3][1];
        let p = fraction(n - same);
        let ts = fraction(transitions);
        let tv = fraction(n - same - transitions);
        Some(match model {
            DnaModel::P => Some(p),
            DnaModel::Jc69 => minus_ln(1.0 - 4.0 * p / 3.0).map(|l| 0.75 * l),
            DnaModel::K2p => minus_ln(1.0 - 2.0 * ts - tv)
                .zip(minus_ln(1.0 - 2.0 * tv))
                .map(|(first, second)| 0.5 * first + 0.25 * second),
            DnaModel::F84 if same == n => Some(0.0),
            DnaModel::F84 => f84(&pairs, frequencies),
        })
    })
}

/// Distancia de máxima verosimilitud bajo F84 con razón transición/transversión
/// fija en 2,0, como `dnadist` por defecto.
fn f84(pairs: &[[u32; 4]; 4], pi: [f64; 4]) -> Option<f64> {
    const RATIO: f64 = 2.0;
    const MAX: f64 = 10.0;
    let class = [pi[0] + pi[2], pi[1] + pi[3]]; // purinas, pirimidinas
    let a_term = pi[0] * pi[2] / class[0] + pi[1] * pi[3] / class[1];
    let b_term = pi[0] * pi[2] + pi[1] * pi[3];
    let c_term = class[0] * class[1];
    // Tasas: `general` sustituye por cualquier base, `within` solo dentro de su
    // clase; escaladas para que la distancia sea sustituciones por sitio.
    let relative = ((RATIO * c_term - b_term) / a_term).max(0.0);
    let general = 1.0 / (2.0 * (b_term + c_term + relative * a_term));
    let within = relative * general;

    let likelihood = |d: f64| {
        let none = (-(within + general) * d).exp();
        let only_within = (-general * d).exp() * (1.0 - (-within * d).exp());
        let any = 1.0 - (-general * d).exp();
        let mut sum = 0.0;
        for (i, row) in pairs.iter().enumerate() {
            for (j, &count) in row.iter().enumerate() {
                if count == 0 {
                    continue;
                }
                let mut probability = any * pi[j];
                if i % 2 == j % 2 {
                    probability += only_within * pi[j] / class[j % 2];
                }
                if i == j {
                    probability += none;
                }
                sum += f64::from(count) * probability.ln();
            }
        }
        sum
    };
    // Búsqueda ternaria: la verosimilitud tiene un solo máximo.
    let (mut low, mut high) = (1e-9, MAX);
    for _ in 0..100 {
        let third = (high - low) / 3.0;
        if likelihood(low + third) < likelihood(high - third) {
            low += third;
        } else {
            high -= third;
        }
    }
    (low < MAX - 0.01).then_some(low)
}

pub fn protein_distances(
    rows: &[MsaRow],
    model: ProteinModel,
) -> Result<DistanceMatrix, DistanceError> {
    matrix(rows, |a, b| {
        let (mut compared, mut different) = (0u32, 0u32);
        for (&x, &y) in a.iter().zip(b) {
            if let (Some(x), Some(y)) = (amino(x), amino(y)) {
                compared += 1;
                different += u32::from(x != y);
            }
        }
        if compared == 0 {
            return None;
        }
        let p = f64::from(different) / f64::from(compared);
        Some(match model {
            ProteinModel::P => Some(p),
            ProteinModel::Kimura => minus_ln(1.0 - p - 0.2 * p * p),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::super::test_rows;
    use super::*;

    fn dna(a: &str, b: &str, model: DnaModel) -> Result<f64, DistanceError> {
        dna_distances(&test_rows(&[a, b]), model).map(|m| m.get(0, 1))
    }

    #[test]
    fn p_distance_of_identical_sequences_is_zero() {
        for model in [DnaModel::P, DnaModel::Jc69, DnaModel::K2p, DnaModel::F84] {
            assert_eq!(dna("ACGTACGT", "ACGTACGT", model), Ok(0.0));
        }
    }

    #[test]
    fn p_distance_counts_only_compared_columns() {
        assert_eq!(dna("ACGT-AN", "ACCTA-A", DnaModel::P), Ok(0.25));
        assert_eq!(
            dna("AC--", "--GT", DnaModel::P),
            Err(DistanceError::NoOverlap { i: 0, j: 1 })
        );
    }

    #[test]
    fn jc69_matches_the_closed_form() {
        let d = dna("AAAAAAAAAA", "AAAAAAAACC", DnaModel::Jc69).unwrap();
        assert!((d - 0.2326).abs() < 1e-4, "{d}");
    }

    #[test]
    fn k2p_separates_transitions_from_transversions() {
        let d = dna("AAAAAAAAAA", "GGCAAAAAAA", DnaModel::K2p).unwrap();
        let (p, q) = (0.2_f64, 0.1_f64);
        let expected = 0.5 * (1.0 / (1.0 - 2.0 * p - q)).ln() + 0.25 * (1.0 / (1.0 - 2.0 * q)).ln();
        assert!((d - expected).abs() < 1e-12, "{d}");
    }

    #[test]
    fn f84_agrees_with_k2p_at_equal_frequencies_and_ratio_two() {
        // Por cada base: 151 transiciones y 45 transversiones de cada tipo en 1000.
        let (mut a, mut b) = (String::new(), String::new());
        for (from, to) in [("A", "GCT"), ("G", "ATC"), ("C", "TAG"), ("T", "CGA")] {
            a.push_str(&from.repeat(1000));
            for (target, times) in to.chars().zip([151, 45, 45]) {
                b.extend(std::iter::repeat_n(target, times));
            }
            b.push_str(&from.repeat(759));
        }
        let k2p = dna(&a, &b, DnaModel::K2p).unwrap();
        let f84 = dna(&a, &b, DnaModel::F84).unwrap();
        assert!((k2p - f84).abs() < 2e-3, "{k2p} {f84}");
    }

    #[test]
    fn jc69_saturation_is_an_error() {
        for model in [DnaModel::Jc69, DnaModel::F84] {
            assert_eq!(
                dna("AAAAAAAAAA", "CCCCCCCCAA", model),
                Err(DistanceError::Saturated { i: 0, j: 1 })
            );
        }
    }

    #[test]
    fn kimura_protein_distance_matches_protdist() {
        let rows = test_rows(&["MKVLAAGIFW", "MKVLAAGWYY"]);
        let d = protein_distances(&rows, ProteinModel::Kimura)
            .unwrap()
            .get(0, 1);
        // -ln(1 - 0.3 - 0.2 * 0.09)
        assert!((d - 0.3827).abs() < 1e-3, "{d}");
    }
}
