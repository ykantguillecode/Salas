//! Colores, conservación y quality de alineamientos, portados de Jalview.
//!
//! Port of code from Jalview (<https://www.jalview.org>), branch `develop`,
//! Copyright (C) The Jalview Authors, licensed under the GNU GPL version 3 or
//! later: `src/jalview/analysis/Conservation.java`, `analysis/AAFrequency.java`,
//! `schemes/ClustalxColourScheme.java`, `schemes/Consensus.java`,
//! `schemes/ResidueProperties.java`, the other `schemes/*ColourScheme.java`,
//! `renderer/ResidueShader.java` and `util/ColorUtils.java`.
//! Translated to Rust and modified for Salas (GPL-3.0-or-later).

use crate::analysis::alignment::SubstitutionMatrix;
use crate::analysis::msa::MsaRow;

pub type Rgb = [u8; 3];

/// Orden de aminoácidos de `ResidueProperties.aaIndex`; el último es el hueco.
const AA24: &[u8; 24] = b"ARNDCQEGHILKMFPSTWYVBZX*";

fn is_gap(residue: u8) -> bool {
    matches!(residue, b'-' | b'.' | b' ')
}

fn aa_index(residue: u8) -> usize {
    match residue.to_ascii_uppercase() {
        b'U' => 22,
        r if is_gap(r) => 23,
        r => AA24.iter().position(|&aa| aa == r).unwrap_or(23),
    }
}

/// Columna de un alineamiento ya calculada: cuentas por residuo y huecos.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Column {
    pub counts: [u32; 26],
    pub gaps: u32,
    pub rows: u32,
}

impl Column {
    fn count(&self, residue: u8) -> u32 {
        match residue.to_ascii_uppercase() {
            r @ b'A'..=b'Z' => self.counts[usize::from(r - b'A')],
            _ => 0,
        }
    }

    /// Residuos más frecuentes (todos los empatados) y cuántas veces salen.
    pub fn modal(&self) -> (Vec<u8>, u32) {
        let max = self.counts.iter().copied().max().unwrap_or(0);
        let residues = (b'A'..=b'Z')
            .filter(|&r| max > 0 && self.count(r) == max)
            .collect();
        (residues, max)
    }

    /// Porcentaje de identidad del consenso, contando los huecos en el total.
    pub fn identity(&self) -> f32 {
        if self.rows == 0 {
            0.0
        } else {
            self.modal().1 as f32 * 100.0 / self.rows as f32
        }
    }

    /// Umbral estricto de `Consensus.isConserved`, con los huecos en el total.
    fn over(&self, set: &str, percent: u64) -> bool {
        let total: u64 = set.bytes().map(|r| u64::from(self.count(r))).sum();
        total * 100 > percent * u64::from(self.rows)
    }
}

pub fn columns(rows: &[MsaRow]) -> Vec<Column> {
    let width = rows.iter().map(|r| r.sequence.len()).max().unwrap_or(0);
    let mut columns = vec![
        Column {
            rows: rows.len() as u32,
            ..Column::default()
        };
        width
    ];
    for row in rows {
        let sequence = row.sequence.as_bytes();
        for (index, column) in columns.iter_mut().enumerate() {
            match sequence.get(index).map(u8::to_ascii_uppercase) {
                Some(r @ b'A'..=b'Z') => column.counts[usize::from(r - b'A')] += 1,
                Some(r) if !is_gap(r) => {}
                _ => column.gaps += 1,
            }
        }
    }
    columns
}

/// Esquema Clustal X (`ClustalxColourScheme.java`). `None` = sin color.
pub fn clustalx_color(column: &Column, residue: u8) -> Option<Rgb> {
    const BLUE: Rgb = [128, 179, 230];
    const CYAN: Rgb = [26, 179, 179];
    const GREEN: Rgb = [26, 204, 26];
    const RED: Rgb = [230, 51, 26];
    const MAGENTA: Rgb = [204, 77, 204];
    const PINK: Rgb = [230, 128, 128];
    const ORANGE: Rgb = [230, 153, 77];
    const YELLOW: Rgb = [204, 204, 0];
    const HYDROPHOBIC: &str = "WLVIMAFCYHP";

    let over = |set: &str, percent| column.over(set, percent);
    let any85 = |residues: &str| {
        residues
            .char_indices()
            .any(|(i, _)| column.over(&residues[i..=i], 85))
    };
    let hydrophobic = || over(HYDROPHOBIC, 60) || any85("ACFHILMVWYPQ");
    let basic = || over("KR", 60) || any85("KR");

    let (color, applies) = match residue.to_ascii_uppercase() {
        b'C' if over("C", 85) => (PINK, true),
        b'A' | b'C' | b'I' | b'L' | b'M' | b'F' | b'W' | b'V' => (BLUE, hydrophobic()),
        b'H' | b'Y' => (CYAN, hydrophobic()),
        b'S' | b'T' => (
            GREEN,
            over("TS", 50) || any85("ST") || over(HYDROPHOBIC, 60),
        ),
        b'N' => (GREEN, any85("ND") || over("N", 50)),
        b'Q' => (GREEN, over("QE", 50) || any85("QT") || basic()),
        b'K' | b'R' => (RED, basic() || any85("Q")),
        b'E' => (
            MAGENTA,
            over("KR", 60) || any85("DEQ") || over("QE", 50) || over("ED", 50),
        ),
        b'D' => (MAGENTA, over("KR", 60) || any85("DEN") || over("ED", 50)),
        b'G' => (ORANGE, over("G", 0)),
        b'P' => (YELLOW, over("P", 0)),
        _ => return None,
    };
    applies.then_some(color)
}

/// Las diez propiedades fisicoquímicas de `ResidueProperties.propHash`, en orden
/// alfabético: aminoácidos que la cumplen. El hueco y lo desconocido cumplen todas.
pub const PROPERTIES: [(&str, &[u8]); 10] = [
    ("aliphatic", b"ILV"),
    ("aromatic", b"FYWH"),
    ("charged", b"HKRED"),
    ("hydrophobic", b"ILVCAGMFYWHKTX"),
    ("negative", b"ED"),
    ("polar", b"YWHKREQDNSTX"),
    ("positive", b"HKR"),
    ("proline", b"P"),
    ("small", b"VCAGDNSTP"),
    ("tiny", b"AGS"),
];

/// Conservación de Livingstone-Barton: 0-9, `*` (todo idéntico), `+` o `-`
/// (demasiados huecos).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConservationScore {
    Gapped,
    Properties(u8),
    Plus,
    Identical,
}

impl ConservationScore {
    pub fn symbol(self) -> char {
        match self {
            Self::Gapped => '-',
            Self::Properties(n) => char::from(b'0' + n.min(9)),
            Self::Plus => '+',
            Self::Identical => '*',
        }
    }

    /// Valor de 0 a 1 para barras e intensidades (`*` = 11 en Jalview).
    pub fn fraction(self) -> f32 {
        let value = match self {
            Self::Gapped => 0,
            Self::Properties(n) => n,
            Self::Plus => 10,
            Self::Identical => 11,
        };
        f32::from(value) / 11.0
    }
}

/// `Conservation.calculate` + `verdict`, con el umbral del 3 % de Jalview.
pub fn conservation(rows: &[MsaRow], max_percent_gaps: f32) -> Vec<ConservationScore> {
    const CONSERVATION_THRESHOLD: usize = 3;
    let width = rows.iter().map(|r| r.sequence.len()).max().unwrap_or(0);
    let threshold = CONSERVATION_THRESHOLD * rows.len() / 100;

    (0..width)
        .map(|column| {
            // Símbolos canónicos (índice > 20 cuenta como hueco).
            let mut counts = [0usize; 24];
            let mut gaps = 0;
            let mut first = None;
            let mut identical = true;
            for row in rows {
                let residue = row.sequence.as_bytes().get(column).copied();
                let residue = residue.filter(|&r| !is_gap(r));
                match residue {
                    Some(r) => {
                        let r = r.to_ascii_uppercase();
                        identical &= *first.get_or_insert(r) == r;
                    }
                    None => gaps += 1,
                }
                let index = residue.map_or(23, aa_index);
                counts[if index > 20 { 23 } else { index }] += 1;
            }
            if gaps as f32 * 100.0 / rows.len() as f32 >= max_percent_gaps {
                return ConservationScore::Gapped;
            }
            let present: Vec<u8> = (0..24)
                .filter(|&i| counts[i] > threshold)
                .map(|i| if i == 23 { b'-' } else { AA24[i] })
                .collect();
            let conserved = PROPERTIES
                .iter()
                .filter(|(_, members)| {
                    // Sin símbolos no hay propiedad que registrar. `B` no está en
                    // las tablas y vale como el hueco, igual que en Jalview.
                    let has = |r: &u8| members.contains(r) || matches!(*r, b'-' | b'B');
                    !present.is_empty() && (present.iter().all(has) || !present.iter().any(has))
                })
                .count() as u8;
            match conserved {
                10 if identical => ConservationScore::Identical,
                10 => ConservationScore::Plus,
                n => ConservationScore::Properties(n),
            }
        })
        .collect()
}

/// Quality de Jalview (`Conservation.findQuality`) normalizada a 0..=1.
///
// shortcut: quality solo con BLOSUM62; si se añaden más matrices, el
// desplazamiento +4 y S_min dependen de la matriz (ver JAL-728).
pub fn quality(rows: &[MsaRow]) -> Vec<f32> {
    const SHIFT: f64 = 4.0;
    const GAP: usize = 23;
    let matrix: [[f64; 24]; 24] = std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            f64::from(SubstitutionMatrix::BLOSUM62_FULL.score_full(AA24[i], AA24[j]))
        })
    });
    let minimum = matrix.iter().flatten().copied().fold(f64::MAX, f64::min);
    let width = rows.iter().map(|r| r.sequence.len()).max().unwrap_or(0);
    let size = rows.len() as f64;

    let mut gaps = Vec::with_capacity(width);
    let totals: Vec<f64> = (0..width)
        .map(|column| {
            let mut counts = [0u32; 24];
            for row in rows {
                let residue = row.sequence.as_bytes().get(column).copied();
                let index = match residue {
                    Some(r) if !is_gap(r) && r != b'*' => match aa_index(r) {
                        GAP => 22, // desconocido: X
                        index => index,
                    },
                    _ => GAP,
                };
                counts[index] += 1;
            }
            gaps.push(f64::from(counts[GAP]));
            let x: [f64; 24] = std::array::from_fn(|i| {
                let sum: f64 = (0..GAP)
                    .map(|j| f64::from(counts[j]) * matrix[i][j] + SHIFT)
                    .sum();
                (sum + SHIFT + f64::from(counts[GAP]) * minimum) / size
            });
            (0..24)
                .filter(|&k| counts[k] > 0)
                .map(|k| {
                    let square: f64 = (0..GAP)
                        .map(|i| {
                            let score = if k == GAP { minimum } else { matrix[i][k] };
                            (x[i] - (SHIFT + score)).powi(2)
                        })
                        .sum();
                    f64::from(counts[k]) * square.sqrt()
                })
                .sum()
        })
        .collect();

    let max = totals.iter().copied().fold(0.0, f64::max);
    let raw: Vec<f64> = totals
        .iter()
        .zip(&gaps)
        .map(|(total, gaps)| (max - total) * (size - gaps) / size)
        .collect();
    let top = raw.iter().copied().fold(0.0, f64::max);
    raw.iter()
        .map(|&q| if top > 0.0 { (q / top) as f32 } else { 0.0 })
        .collect()
}

/// Esquemas de color de fondo de Jalview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    ClustalX,
    Zappo,
    Taylor,
    Hydrophobicity,
    Helix,
    Strand,
    Turn,
    Buried,
    PercentIdentity,
    Blosum62,
    Nucleotide,
}

const HELIX: [f64; 24] = [
    1.42, 0.98, 0.67, 1.01, 0.70, 1.11, 1.51, 0.57, 1.00, 1.08, 1.21, 1.16, 1.45, 1.13, 0.57, 0.77,
    0.83, 1.08, 0.69, 1.06, 0.84, 1.31, 1.00, 0.0,
];
const STRAND: [f64; 24] = [
    0.83, 0.93, 0.89, 0.54, 1.19, 1.10, 0.37, 0.75, 0.87, 1.60, 1.30, 0.74, 1.05, 1.38, 0.55, 0.75,
    1.19, 1.37, 1.47, 1.70, 0.72, 0.74, 1.0, 0.0,
];
const TURN: [f64; 24] = [
    0.66, 0.95, 1.56, 1.46, 1.19, 0.98, 0.74, 1.56, 0.95, 0.47, 0.59, 1.01, 0.60, 0.60, 1.52, 1.43,
    0.96, 0.96, 1.14, 0.50, 1.51, 0.86, 1.00, 0.0,
];
const BURIED: [f64; 24] = [
    1.7, 0.1, 0.4, 0.4, 4.6, 0.3, 0.3, 1.8, 0.8, 3.1, 2.4, 0.05, 1.9, 2.2, 0.6, 0.8, 0.7, 1.6, 0.5,
    2.9, 0.4, 0.3, 1.358, 0.00,
];
const HYDROPATHY: [f64; 24] = [
    1.8, -4.5, -3.5, -3.5, 2.5, -3.5, -3.5, -0.4, -3.2, 4.5, 3.8, -3.9, 1.9, 2.8, -1.6, -0.8, -0.7,
    -0.9, -1.3, 4.2, -3.5, -3.5, -0.49, 0.0,
];

/// Color de fondo de un residuo en su columna. `None` = sin color (blanco).
pub fn scheme_color(scheme: Scheme, column: &Column, residue: u8) -> Option<Rgb> {
    const MID_BLUE: Rgb = [100, 100, 255];
    const PINK: Rgb = [255, 175, 175];
    const GREEN: Rgb = [0, 255, 0];
    const RED: Rgb = [255, 0, 0];
    const YELLOW: Rgb = [255, 255, 0];
    const MAGENTA: Rgb = [255, 0, 255];
    const ORANGE: Rgb = [255, 200, 0];
    // A R N D C Q E G H I L K M F P S T W Y V
    const ZAPPO: [Rgb; 20] = [
        PINK, MID_BLUE, GREEN, RED, YELLOW, GREEN, RED, MAGENTA, MID_BLUE, PINK, PINK, MID_BLUE,
        PINK, ORANGE, MAGENTA, GREEN, GREEN, ORANGE, ORANGE, PINK,
    ];
    const TAYLOR: [Rgb; 20] = [
        [204, 255, 0],
        [0, 0, 255],
        [204, 0, 255],
        [255, 0, 0],
        [255, 255, 0],
        [255, 0, 204],
        [255, 0, 102],
        [255, 153, 0],
        [0, 102, 255],
        [102, 255, 0],
        [51, 255, 0],
        [102, 0, 255],
        [0, 255, 0],
        [0, 255, 102],
        [255, 204, 0],
        [255, 51, 0],
        [255, 102, 0],
        [0, 204, 255],
        [0, 255, 204],
        [153, 255, 0],
    ];

    if is_gap(residue) {
        return None;
    }
    let residue = residue.to_ascii_uppercase();
    let index = aa_index(residue);
    // `ScoreColourScheme`: puntuación escalada a 0..=1.
    let score = |table: &[f64; 24], min: f64, max: f64| {
        ((table[index] - min) / (max - min)).clamp(0.0, 1.0) as f32
    };
    let rgb = |r: f32, g: f32, b: f32| Some([r, g, b].map(|v| (v * 255.0 + 0.5) as u8));
    match scheme {
        Scheme::ClustalX => clustalx_color(column, residue),
        Scheme::Zappo => ZAPPO.get(index).copied(),
        Scheme::Taylor => TAYLOR.get(index).copied(),
        Scheme::Hydrophobicity => {
            let c = score(&HYDROPATHY, -3.9, 4.5);
            rgb(c, 0.0, 1.0 - c)
        }
        Scheme::Helix => {
            let c = score(&HELIX, 0.57, 1.51);
            rgb(c, 1.0 - c, c)
        }
        Scheme::Strand => {
            let c = score(&STRAND, 0.37, 1.7);
            rgb(c, c, 1.0 - c)
        }
        Scheme::Turn => {
            let c = score(&TURN, 0.47, 1.56);
            rgb(c, 1.0 - c, 1.0 - c)
        }
        Scheme::Buried => {
            let c = score(&BURIED, 0.05, 4.6);
            rgb(0.0, 1.0 - c, c)
        }
        Scheme::PercentIdentity => {
            let identity = column.identity();
            if !column.modal().0.contains(&residue) {
                None
            } else if identity > 80.0 {
                Some(MID_BLUE)
            } else if identity > 60.0 {
                Some([153, 153, 255])
            } else {
                (identity > 40.0).then_some([204, 204, 255])
            }
        }
        Scheme::Blosum62 => {
            let (consensus, _) = column.modal();
            if consensus.contains(&residue) {
                return Some([154, 154, 255]);
            }
            let total: i32 = consensus
                .iter()
                .map(|&c| SubstitutionMatrix::BLOSUM62_FULL.score_full(c, residue))
                .sum();
            (total > 0).then_some([204, 204, 255])
        }
        Scheme::Nucleotide => match residue {
            b'A' => Some([100, 247, 63]),
            b'C' => Some([255, 179, 64]),
            b'G' => Some([235, 65, 60]),
            b'T' | b'U' => Some([60, 136, 238]),
            _ => None,
        },
    }
}

/// Umbral por identidad de `ResidueShader.aboveThreshold`; 0 lo desactiva.
pub fn above_threshold(column: &Column, residue: u8, threshold: f32) -> bool {
    threshold <= 0.0
        || (column.modal().0.contains(&residue.to_ascii_uppercase())
            && column.identity() >= threshold)
}

/// Atenuado por conservación (`ResidueShader.applyConservation`, incremento 30).
pub fn fade_by_conservation(color: Rgb, score: ConservationScore) -> Option<Rgb> {
    const INCREMENT: f32 = 30.0;
    let digit = match score {
        ConservationScore::Identical | ConservationScore::Plus => return Some(color),
        ConservationScore::Gapped => return None,
        ConservationScore::Properties(n) => f32::from(n),
    };
    let factor = (11.0 - digit) / 10.0 * (INCREMENT / 20.0);
    (factor < 1.0).then(|| color.map(|c| c + (f32::from(255 - c) * factor) as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Filas a partir de una columna: un carácter por secuencia.
    fn rows(column: &str) -> Vec<MsaRow> {
        column
            .chars()
            .map(|c| MsaRow {
                name: String::new(),
                sequence: c.to_string(),
            })
            .collect()
    }

    fn color(column: &str, residue: u8) -> Option<Rgb> {
        clustalx_color(&columns(&rows(column))[0], residue)
    }

    #[test]
    fn clustalx_colors_a_conserved_hydrophobic_column_blue() {
        assert_eq!(color("LLLVI", b'L'), Some([128, 179, 230]));
    }

    #[test]
    fn clustalx_prefers_pink_for_a_cysteine_column_over_85_percent() {
        assert_eq!(color("CCCCCCCCCA", b'C'), Some([230, 128, 128]));
        assert_eq!(color("CCCCCAAAAA", b'C'), Some([128, 179, 230]));
    }

    #[test]
    fn clustalx_always_colors_glycine_and_proline() {
        assert_eq!(color("GDDDD", b'G'), Some([230, 153, 77]));
        assert_eq!(color("PDDDD", b'P'), Some([204, 204, 0]));
    }

    #[test]
    fn clustalx_thresholds_are_strict_not_inclusive() {
        assert_eq!(color("KKKKKKAAAA", b'K'), None);
        assert_eq!(color("KKKKKKKAAA", b'K'), Some([230, 51, 26]));
    }

    #[test]
    fn conservation_of_an_identical_column_is_identical() {
        assert_eq!(
            conservation(&rows("LLLL"), 25.0),
            [ConservationScore::Identical]
        );
    }

    #[test]
    fn conservation_of_a_mostly_gapped_column_is_gapped() {
        assert_eq!(
            conservation(&rows("L---"), 25.0),
            [ConservationScore::Gapped]
        );
    }

    #[test]
    fn conservation_counts_properties_for_a_mixed_column() {
        // I y V solo difieren en `small`: 9 de 10.
        assert_eq!(
            conservation(&rows("IIVV"), 25.0),
            [ConservationScore::Properties(9)]
        );
    }

    #[test]
    fn quality_is_highest_for_an_identical_column_and_lower_for_a_random_one() {
        let rows: Vec<MsaRow> = ["WA", "WD", "WK", "WF"]
            .map(|s| MsaRow {
                name: String::new(),
                sequence: s.to_owned(),
            })
            .into();
        let quality = quality(&rows);
        assert_eq!(quality[0], 1.0);
        assert!(quality[1] < 0.8, "{quality:?}");
    }

    #[test]
    fn quality_of_an_all_gap_column_is_zero() {
        assert_eq!(quality(&rows("----")), [0.0]);
    }

    #[test]
    fn schemes_threshold_and_fading() {
        let column = columns(&rows("RRRK"))[0];
        assert_eq!(
            scheme_color(Scheme::Zappo, &column, b'R'),
            Some([100, 100, 255])
        );
        assert_eq!(
            scheme_color(Scheme::PercentIdentity, &column, b'R'),
            Some([153, 153, 255])
        );
        assert_eq!(scheme_color(Scheme::PercentIdentity, &column, b'K'), None);
        assert_eq!(
            scheme_color(Scheme::Blosum62, &column, b'K'),
            Some([204, 204, 255])
        );
        assert_eq!(
            scheme_color(Scheme::Hydrophobicity, &column, b'I'),
            Some([255, 0, 0])
        );
        assert!(above_threshold(&column, b'R', 75.0));
        assert!(!above_threshold(&column, b'K', 75.0));
        assert_eq!(
            fade_by_conservation([0, 0, 0], ConservationScore::Properties(9)),
            Some([76, 76, 76])
        );
        assert_eq!(
            fade_by_conservation([0, 0, 0], ConservationScore::Properties(2)),
            None
        );
    }
}
