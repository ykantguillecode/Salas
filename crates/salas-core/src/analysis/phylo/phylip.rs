//! Alineamientos en formato PHYLIP estricto (nombres de 10 columnas).

use std::collections::HashSet;
use std::fmt;

use crate::analysis::msa::MsaRow;

// shortcut: solo nombres de 10 columnas; añadir el PHYLIP «relajado» (nombre
// hasta el primer espacio) si aparecen ficheros así.
const NAME_WIDTH: usize = 10;
const BLOCK: usize = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhylipError {
    BadHeader,
    /// Las filas no cuadran con la cabecera o tienen caracteres no válidos.
    BadRows,
}

impl fmt::Display for PhylipError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::BadHeader => trf!(
                "The PHYLIP file does not start with the number of sequences and columns.",
                "El fichero PHYLIP no empieza con el número de secuencias y de columnas."
            ),
            Self::BadRows => trf!(
                "The PHYLIP rows do not match the header or contain invalid characters.",
                "Las filas PHYLIP no cuadran con la cabecera o tienen caracteres no válidos."
            ),
        };
        f.write_str(&text)
    }
}

impl std::error::Error for PhylipError {}

fn append(sequence: &mut String, text: &str) -> Option<()> {
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        if !c.is_ascii_alphabetic() && !"-.?*".contains(c) {
            return None;
        }
        sequence.push(if c == '.' { '-' } else { c });
    }
    Some(())
}

fn named_row(line: &str) -> Option<MsaRow> {
    let split = line
        .char_indices()
        .nth(NAME_WIDTH)
        .map_or(line.len(), |(at, _)| at);
    let mut sequence = String::new();
    append(&mut sequence, &line[split..])?;
    Some(MsaRow {
        name: line[..split].trim().to_owned(),
        sequence,
    })
}

fn interleaved(lines: &[&str], taxa: usize, columns: usize) -> Option<Vec<MsaRow>> {
    if !lines.len().is_multiple_of(taxa) {
        return None;
    }
    let mut rows = lines[..taxa]
        .iter()
        .map(|line| named_row(line))
        .collect::<Option<Vec<_>>>()?;
    for (index, line) in lines.iter().enumerate().skip(taxa) {
        append(&mut rows[index % taxa].sequence, line)?;
    }
    rows.iter()
        .all(|row| row.sequence.len() == columns)
        .then_some(rows)
}

fn sequential(lines: &[&str], taxa: usize, columns: usize) -> Option<Vec<MsaRow>> {
    let mut lines = lines.iter();
    let mut rows = Vec::new();
    for _ in 0..taxa {
        let mut row = named_row(lines.next()?)?;
        while row.sequence.len() < columns {
            append(&mut row.sequence, lines.next()?)?;
        }
        if row.sequence.len() != columns {
            return None;
        }
        rows.push(row);
    }
    lines.next().is_none().then_some(rows)
}

/// Lee PHYLIP intercalado y secuencial.
pub fn parse(text: &str) -> Result<Vec<MsaRow>, PhylipError> {
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    let header: Vec<usize> = lines
        .next()
        .unwrap_or("")
        .split_whitespace()
        .take(2)
        .filter_map(|word| word.parse().ok())
        .collect();
    let [taxa, columns] = header[..] else {
        return Err(PhylipError::BadHeader);
    };
    if taxa == 0 || columns == 0 {
        return Err(PhylipError::BadHeader);
    }
    let lines: Vec<&str> = lines.collect();
    if lines.len() < taxa {
        return Err(PhylipError::BadRows);
    }
    // El intercalado va primero: un secuencial partido en líneas no cuadra
    // como intercalado, porque perdería 10 columnas tomadas por nombre.
    interleaved(&lines, taxa, columns)
        .or_else(|| sequential(&lines, taxa, columns))
        .ok_or(PhylipError::BadRows)
}

/// Nombres de como mucho 10 caracteres, numerados si al recortar coinciden.
fn short_names(rows: &[MsaRow]) -> Vec<String> {
    let mut seen = HashSet::new();
    rows.iter()
        .map(|row| {
            let mut name: String = row.name.chars().take(NAME_WIDTH).collect();
            let mut copy = 1;
            while !seen.insert(name.trim().to_owned()) {
                copy += 1;
                let suffix = format!("_{copy}");
                name = row.name.chars().take(NAME_WIDTH - suffix.len()).collect();
                name.push_str(&suffix);
            }
            name
        })
        .collect()
}

pub fn write(rows: &[MsaRow], interleaved: bool) -> String {
    let columns = rows.first().map_or(0, |row| row.sequence.len());
    let mut out = format!(" {} {columns}\n", rows.len());
    let width = if interleaved { BLOCK } else { columns.max(1) };
    for (index, (row, name)) in rows.iter().zip(short_names(rows)).enumerate() {
        let end = row.sequence.len().min(width);
        out.push_str(&format!("{name:<NAME_WIDTH$}{}\n", &row.sequence[..end]));
        if interleaved && index + 1 == rows.len() {
            for start in (width..columns).step_by(width) {
                out.push('\n');
                for row in rows {
                    let end = row.sequence.len().min(start + width);
                    out.push_str(row.sequence.get(start..end).unwrap_or(""));
                    out.push('\n');
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::test_rows;
    use super::*;

    #[test]
    fn phylip_interleaved_and_sequential_give_the_same_rows() {
        let rows = test_rows(&[
            &"ACGT-".repeat(30),
            &"AC-TT".repeat(30),
            &"GCGTA".repeat(30),
        ]);
        assert_eq!(parse(&write(&rows, true)), Ok(rows.clone()));
        assert_eq!(parse(&write(&rows, false)), Ok(rows));
        let wrapped = " 2 8\nt0        ACGT\nACGT\nt1        TTTT\nGGGG\n";
        assert_eq!(parse(wrapped), Ok(test_rows(&["ACGTACGT", "TTTTGGGG"])));
        assert_eq!(parse("nada"), Err(PhylipError::BadHeader));
        assert_eq!(parse(" 2 8\nt0        ACGT\n"), Err(PhylipError::BadRows));
    }

    #[test]
    fn phylip_names_longer_than_ten_characters_are_truncated_and_kept_unique() {
        let row = |name: &str| MsaRow {
            name: name.to_owned(),
            sequence: "ACGT".to_owned(),
        };
        let text = write(
            &[row("Escherichia_coli"), row("Escherichia_albertii")],
            false,
        );
        let names: Vec<String> = parse(&text).unwrap().into_iter().map(|r| r.name).collect();
        assert_eq!(names, ["Escherichi", "Escheric_2"]);
    }
}
