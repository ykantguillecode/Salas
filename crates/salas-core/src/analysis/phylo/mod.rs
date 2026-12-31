//! Filogenia básica: distancias, NJ/UPGMA, parsimonia, bootstrap, Newick y PHYLIP.
//! Sin máxima verosimilitud ni tasas gamma.

pub mod bootstrap;
pub mod cluster;
pub mod distance;
pub mod newick;
pub mod parsimony;
pub mod phylip;
pub mod tree;

use std::collections::HashSet;

use crate::analysis::msa::MsaRow;

/// Nombres de las filas, con sufijo `_2`, `_3`… en los repetidos: los árboles
/// identifican las hojas por nombre.
fn unique_names(rows: &[MsaRow]) -> Vec<String> {
    let mut seen = HashSet::new();
    rows.iter()
        .map(|row| {
            let mut name = row.name.clone();
            let mut copy = 1;
            while !seen.insert(name.clone()) {
                copy += 1;
                name = format!("{}_{copy}", row.name);
            }
            name
        })
        .collect()
}

#[cfg(test)]
fn test_rows(sequences: &[&str]) -> Vec<MsaRow> {
    sequences
        .iter()
        .enumerate()
        .map(|(index, sequence)| MsaRow {
            name: format!("t{index}"),
            sequence: (*sequence).to_owned(),
        })
        .collect()
}
