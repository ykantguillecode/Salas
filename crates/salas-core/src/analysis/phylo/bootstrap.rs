//! Bootstrap por remuestreo de columnas y consenso de regla de la mayoría.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

use super::cluster::{neighbor_joining, upgma};
use super::distance::{
    DistanceError, DnaModel, ProteinModel, check_rows, dna_distances, protein_distances,
};
use super::tree::{Node, Tree};
use crate::analysis::msa::MsaRow;

const MAX_TAXA: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    NeighborJoining(DnaModel),
    Upgma(DnaModel),
    ProteinNeighborJoining(ProteinModel),
    ProteinUpgma(ProteinModel),
    Parsimony,
}

/// Un árbol del alineamiento; `None` si se cancela durante la parsimonia.
pub fn build(
    rows: &[MsaRow],
    method: Method,
    cancel: &AtomicBool,
) -> Result<Option<Tree>, DistanceError> {
    check_rows(rows)?;
    Ok(Some(match method {
        Method::NeighborJoining(model) => neighbor_joining(&dna_distances(rows, model)?),
        Method::Upgma(model) => upgma(&dna_distances(rows, model)?),
        Method::ProteinNeighborJoining(model) => neighbor_joining(&protein_distances(rows, model)?),
        Method::ProteinUpgma(model) => upgma(&protein_distances(rows, model)?),
        Method::Parsimony => return Ok(super::parsimony::search(rows, cancel)),
    }))
}

/// Pone en cada nodo interno de `tree` el porcentaje de réplicas que tienen su
/// misma partición; las longitudes de rama no cambian.
pub fn annotate_support(tree: &mut Tree, replicates: &[Tree]) {
    if replicates.is_empty() {
        return;
    }
    let found: Vec<Vec<u128>> = replicates.iter().map(Tree::splits).collect();
    let internal: Vec<usize> = (0..tree.nodes.len())
        .filter(|&index| !tree.nodes[index].children.is_empty())
        .collect();
    for (index, split) in internal.into_iter().zip(tree.splits()) {
        if index != tree.root {
            let count = found
                .iter()
                .filter(|splits| splits.contains(&split))
                .count();
            tree.nodes[index].support = Some(100.0 * count as f32 / replicates.len() as f32);
        }
    }
}

fn xorshift(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

fn resample(rows: &[MsaRow], state: &mut u64) -> Vec<MsaRow> {
    let columns = rows[0].sequence.len();
    let picks: Vec<usize> = (0..columns)
        .map(|_| (xorshift(state) % columns as u64) as usize)
        .collect();
    rows.iter()
        .map(|row| MsaRow {
            name: row.name.clone(),
            sequence: picks
                .iter()
                .map(|&i| char::from(row.sequence.as_bytes()[i]))
                .collect(),
        })
        .collect()
}

/// `replicates` réplicas con columnas remuestreadas con reemplazo, semilla fija.
/// Si se cancela devuelve las que dio tiempo a terminar.
pub fn bootstrap(
    rows: &[MsaRow],
    method: Method,
    replicates: usize,
    seed: u64,
    cancel: &AtomicBool,
    on_replicate: &mut dyn FnMut(usize),
) -> Result<Vec<Tree>, DistanceError> {
    check_rows(rows)?;
    if rows.len() > MAX_TAXA {
        return Err(DistanceError::TooManySequences { limit: MAX_TAXA });
    }
    // xorshift no sale nunca del estado 0.
    let mut state = seed.max(1);
    let mut trees = Vec::new();
    for _ in 0..replicates {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let sample = resample(rows, &mut state);
        let Some(tree) = build(&sample, method, cancel)? else {
            break;
        };
        trees.push(tree);
        on_replicate(trees.len());
    }
    Ok(trees)
}

/// Consenso de regla de la mayoría (más del 50 %); los nodos llevan su
/// frecuencia en `support`. Los árboles deben tener los mismos taxones, con
/// nombres distintos y como mucho 128.
pub fn majority_consensus(trees: &[Tree]) -> Tree {
    let Some(first) = trees.first() else {
        return Tree::single(false);
    };
    let mut names = first.leaf_names();
    names.sort_unstable();
    let taxa = names.len();
    // Sin raíz, un grupo de n-1 hojas es la rama de la que queda fuera.
    let largest = if first.rooted { taxa } else { taxa - 1 };

    let mut counts = BTreeMap::new();
    for tree in trees {
        let mut splits = tree.splits();
        splits.sort_unstable();
        splits.dedup();
        for split in splits {
            let size = split.count_ones() as usize;
            if size > 1 && size < largest {
                *counts.entry(split).or_insert(0usize) += 1;
            }
        }
    }
    let mut kept: Vec<(u128, usize)> = counts
        .into_iter()
        .filter(|&(_, count)| count * 2 > trees.len())
        .collect();
    // Los grupos mayoritarios son compatibles: de mayor a menor, cada uno cuelga
    // del más pequeño ya puesto que lo contiene.
    kept.sort_by_key(|&(split, _)| std::cmp::Reverse(split.count_ones()));

    let mut tree = Tree::single(first.rooted);
    let mut clades: Vec<(u128, usize)> = Vec::new();
    let parent_of = |clades: &[(u128, usize)], set: u128| {
        clades
            .iter()
            .rev()
            .find(|(clade, _)| clade & set == set)
            .map_or(0, |&(_, node)| node)
    };
    for (split, count) in kept {
        let parent = parent_of(&clades, split);
        let node = tree.add_child(
            parent,
            Node {
                support: Some(100.0 * count as f32 / trees.len() as f32),
                ..Node::default()
            },
        );
        clades.push((split, node));
    }
    for (bit, name) in names.into_iter().enumerate().take(MAX_TAXA) {
        let parent = parent_of(&clades, 1 << bit);
        tree.add_child(
            parent,
            Node {
                name: Some(name.to_owned()),
                ..Node::default()
            },
        );
    }
    tree
}

#[cfg(test)]
mod tests {
    use super::super::newick::parse_newick;
    use super::super::test_rows;
    use super::*;

    const NJ: Method = Method::NeighborJoining(DnaModel::P);

    fn run(rows: &[MsaRow], method: Method, seed: u64) -> Vec<Tree> {
        bootstrap(rows, method, 20, seed, &AtomicBool::new(false), &mut |_| {}).unwrap()
    }

    #[test]
    fn the_same_seed_gives_the_same_replicates() {
        let rows = test_rows(&["ACGTACGTAC", "ACGTACGAAA", "TCGAACCTAC", "TGGAACGTAG"]);
        assert_eq!(run(&rows, NJ, 7), run(&rows, NJ, 7));
        assert_ne!(run(&rows, NJ, 7), run(&rows, NJ, 8));
    }

    #[test]
    fn a_perfectly_supported_clade_gets_100_percent() {
        let rows = test_rows(&["AAAAAAAAAA", "AAAAAAAAAA", "GGGGGGGGGG", "GGGGGGGGGG"]);
        for method in [NJ, Method::Upgma(DnaModel::P), Method::Parsimony] {
            let consensus = majority_consensus(&run(&rows, method, 1));
            assert_eq!(consensus.leaves().len(), 4);
            assert!(
                consensus.nodes.iter().any(|n| n.support == Some(100.0)),
                "{method:?}"
            );
        }
    }

    #[test]
    fn majority_consensus_drops_a_clade_below_50_percent() {
        let trees: Vec<Tree> = ["((a,b),c,(d,e));", "((a,b),d,(c,e));", "((a,b),e,(c,d));"]
            .iter()
            .map(|text| parse_newick(text).unwrap())
            .collect();
        let consensus = majority_consensus(&trees);
        let supports: Vec<f32> = consensus.nodes.iter().filter_map(|n| n.support).collect();
        assert_eq!(supports, [100.0]);
        assert_eq!(consensus.leaves().len(), 5);
    }

    #[test]
    fn support_is_annotated_on_the_tree_without_touching_its_lengths() {
        let mut tree = parse_newick("((a:1,b:1):2,c:1,(d:1,e:1):3);").unwrap();
        let replicates = [
            parse_newick("((a,b),c,(d,e));").unwrap(),
            parse_newick("((a,b),d,(c,e));").unwrap(),
        ];
        let lengths: Vec<_> = tree.nodes.iter().map(|n| n.length).collect();
        annotate_support(&mut tree, &replicates);
        let supports: Vec<f32> = tree.nodes.iter().filter_map(|n| n.support).collect();
        assert_eq!(supports, [100.0, 50.0]);
        assert!(tree.nodes.iter().map(|n| n.length).eq(lengths));
    }

    #[test]
    fn bootstrap_stops_when_cancelled() {
        let rows = test_rows(&["ACGT", "ACGA", "TCGA"]);
        let trees = bootstrap(&rows, NJ, 1000, 1, &AtomicBool::new(true), &mut |_| {}).unwrap();
        assert!(trees.is_empty());
    }
}
