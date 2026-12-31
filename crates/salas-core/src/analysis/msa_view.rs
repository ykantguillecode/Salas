//! Qué filas y columnas de un alineamiento se ven, y en qué orden.

use std::collections::BTreeSet;

use crate::analysis::msa::{MsaResult, MsaRow, consensus_of, pairwise_identity};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RowOrder {
    #[default]
    Original,
    Name,
    /// Identidad con la fila de referencia, de mayor a menor.
    Identity,
    Tree,
}

/// Índices de las filas de `result` en el orden pedido.
pub fn row_order(result: &MsaResult, order: RowOrder, reference: usize) -> Vec<usize> {
    let rows = &result.rows;
    let mut indices: Vec<usize> = (0..rows.len()).collect();
    match order {
        RowOrder::Original => {}
        RowOrder::Name => indices.sort_by_cached_key(|&i| rows[i].name.to_lowercase()),
        RowOrder::Identity => {
            if let Some(reference) = rows.get(reference) {
                let identity: Vec<f32> = rows
                    .iter()
                    .map(|row| {
                        pairwise_identity(row.sequence.as_bytes(), reference.sequence.as_bytes())
                            .unwrap_or(-1.0)
                    })
                    .collect();
                indices.sort_by(|&a, &b| identity[b].total_cmp(&identity[a]));
            }
        }
        RowOrder::Tree => indices = result.tree.leaves(),
    }
    indices
}

/// Filas que sobran por parecerse a otra al menos un `threshold` %. Se queda la
/// que tiene más residuos.
// shortcut: compara todos los pares en el hilo de la UI (O(filas² × columnas));
// pasar a `JobRequest` si se usa con miles de secuencias.
pub fn redundant_rows(rows: &[MsaRow], threshold: f32) -> Vec<usize> {
    let mut indices: Vec<usize> = (0..rows.len()).collect();
    indices.sort_by_cached_key(|&i| {
        std::cmp::Reverse(rows[i].sequence.bytes().filter(|&b| b != b'-').count())
    });
    let mut kept: Vec<usize> = Vec::new();
    indices.retain(|&i| {
        let redundant = kept.iter().any(|&k| {
            pairwise_identity(rows[i].sequence.as_bytes(), rows[k].sequence.as_bytes())
                .is_some_and(|identity| identity >= threshold)
        });
        if !redundant {
            kept.push(i);
        }
        redundant
    });
    indices
}

/// Alineamiento recortado a las filas `rows` (en ese orden) y sin las columnas
/// ocultas, junto con el número original de cada columna que queda. El árbol se
/// copia tal cual y sigue refiriéndose a las filas originales.
pub fn visible(
    result: &MsaResult,
    rows: &[usize],
    hidden_columns: &BTreeSet<usize>,
    hide_gap_columns: bool,
) -> (MsaResult, Vec<usize>) {
    let sources: Vec<&MsaRow> = rows.iter().filter_map(|&i| result.rows.get(i)).collect();
    let columns: Vec<usize> = (0..result.aligned_len())
        .filter(|&c| !hidden_columns.contains(&c))
        .filter(|&c| {
            !hide_gap_columns
                || sources
                    .iter()
                    .any(|row| row.sequence.as_bytes().get(c).is_some_and(|&b| b != b'-'))
        })
        .collect();
    let rows: Vec<MsaRow> = sources
        .iter()
        .map(|row| MsaRow {
            name: row.name.clone(),
            sequence: columns
                .iter()
                .map(|&c| char::from(row.sequence.as_bytes()[c]))
                .collect(),
        })
        .collect();
    let (consensus, conservation) = consensus_of(&rows);
    let view = MsaResult {
        rows,
        consensus,
        conservation,
        tree: result.tree.clone(),
    };
    (view, columns)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::msa::from_aligned;
    use crate::model::SeqKind;

    fn sample() -> MsaResult {
        let rows = [("c", "AC-GT"), ("a", "TT-GA"), ("b", "AC-GT")].map(|(name, s)| MsaRow {
            name: name.to_owned(),
            sequence: s.to_owned(),
        });
        from_aligned(rows.into(), SeqKind::Dna).expect("alineamiento")
    }

    #[test]
    fn rows_are_ordered_by_name_identity_and_tree() {
        let result = sample();
        assert_eq!(row_order(&result, RowOrder::Name, 0), [1, 2, 0]);
        assert_eq!(row_order(&result, RowOrder::Identity, 0), [0, 2, 1]);
        let mut tree = row_order(&result, RowOrder::Tree, 0);
        tree.sort_unstable();
        assert_eq!(tree, [0, 1, 2]);
    }

    #[test]
    fn redundant_and_gap_only_are_removed() {
        let result = sample();
        assert_eq!(redundant_rows(&result.rows, 100.0), [2]);
        let (view, columns) = visible(&result, &[0, 1], &BTreeSet::from([0]), true);
        assert_eq!(columns, [1, 3, 4]);
        assert_eq!(view.rows[1].sequence, "TGA");
        assert_eq!(view.consensus.len(), 3);
    }
}
