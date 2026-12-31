//! Parsimonia: puntuación de Fitch y búsqueda heurística del árbol.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use super::tree::{Node, Tree};
use crate::analysis::msa::MsaRow;

/// Estados de cada fila como máscaras de bits (una por letra); hueco o
/// desconocido admite cualquiera.
fn states(rows: &[MsaRow]) -> Vec<Vec<u32>> {
    // `N` es desconocido en ácidos nucleicos y asparagina en proteínas.
    let nucleic = rows.iter().all(|row| {
        row.sequence
            .bytes()
            .all(|r| b"ACGTUN-.?".contains(&r.to_ascii_uppercase()))
    });
    rows.iter()
        .map(|row| {
            row.sequence
                .bytes()
                .map(|residue| match residue.to_ascii_uppercase() {
                    b'N' if nucleic => u32::MAX,
                    b'X' => u32::MAX,
                    r @ b'A'..=b'Z' => 1 << (r - b'A'),
                    _ => u32::MAX,
                })
                .collect()
        })
        .collect()
}

/// Fitch generalizado a politomías: en cada nodo quedan los estados más
/// frecuentes entre los hijos y se paga un cambio por cada hijo que no lo tiene.
fn score(tree: &Tree, leaves: &HashMap<&str, &[u32]>, columns: usize) -> u32 {
    let order = tree.preorder();
    let mut sets = vec![Vec::new(); tree.nodes.len()];
    let mut total = 0;
    for &index in order.iter().rev() {
        let node = &tree.nodes[index];
        let set: Vec<u32> = match node.children[..] {
            [] => node
                .name
                .as_deref()
                .and_then(|name| leaves.get(name))
                .map_or_else(|| vec![u32::MAX; columns], |states| states.to_vec()),
            [a, b] => sets[a]
                .iter()
                .zip(&sets[b])
                .map(|(&x, &y): (&u32, &u32)| {
                    if x & y == 0 {
                        total += 1;
                        x | y
                    } else {
                        x & y
                    }
                })
                .collect(),
            _ => (0..columns)
                .map(|column| {
                    let mut counts = [0u32; 32];
                    for &child in &node.children {
                        let set: u32 = sets[child][column];
                        for (bit, count) in counts.iter_mut().enumerate() {
                            *count += (set >> bit) & 1;
                        }
                    }
                    let most = counts.iter().copied().max().unwrap_or(0);
                    total += node.children.len() as u32 - most;
                    (0..32)
                        .filter(|&bit| counts[bit] == most)
                        .fold(0, |set, bit| set | (1 << bit))
                })
                .collect(),
        };
        sets[index] = set;
    }
    total
}

fn by_name<'a>(names: &'a [String], states: &'a [Vec<u32>]) -> HashMap<&'a str, &'a [u32]> {
    names
        .iter()
        .map(String::as_str)
        .zip(states.iter().map(Vec::as_slice))
        .collect()
}

/// Cambios mínimos que explican el alineamiento sobre `tree`; las hojas se
/// emparejan con las filas por nombre.
pub fn fitch_score(tree: &Tree, rows: &[MsaRow]) -> u32 {
    let names = super::unique_names(rows);
    let states = states(rows);
    let columns = states.iter().map(Vec::len).min().unwrap_or(0);
    score(tree, &by_name(&names, &states), columns)
}

/// Intercambia dos subárboles que no se contienen.
fn swap(tree: &mut Tree, a: usize, b: usize) {
    let (Some(pa), Some(pb)) = (tree.nodes[a].parent, tree.nodes[b].parent) else {
        return;
    };
    for child in &mut tree.nodes[pa].children {
        if *child == a {
            *child = b;
        }
    }
    for child in &mut tree.nodes[pb].children {
        if *child == b {
            *child = a;
        }
    }
    tree.nodes[a].parent = Some(pb);
    tree.nodes[b].parent = Some(pa);
}

/// Cuelga una hoja nueva en mitad de la rama que sube desde `below`.
fn insert(tree: &mut Tree, below: usize, name: &str) {
    let Some(parent) = tree.nodes[below].parent else {
        return;
    };
    let joint = tree.nodes.len();
    tree.nodes.push(Node {
        parent: Some(parent),
        children: vec![below],
        ..Node::default()
    });
    for child in &mut tree.nodes[parent].children {
        if *child == below {
            *child = joint;
        }
    }
    tree.nodes[below].parent = Some(joint);
    tree.add_child(
        joint,
        Node {
            name: Some(name.to_owned()),
            ..Node::default()
        },
    );
}

/// Intercambios NNI a través de la rama que sube desde el nodo interno `v`.
fn neighbors(tree: &Tree, v: usize) -> Vec<(usize, usize)> {
    let node = &tree.nodes[v];
    let Some(parent) = node.parent else {
        return Vec::new();
    };
    let Some(&sibling) = tree.nodes[parent].children.iter().find(|&&c| c != v) else {
        return Vec::new();
    };
    if node.children.is_empty() {
        return Vec::new();
    }
    // Las dos ramas de la raíz son una sola: al otro lado están los hijos del hermano.
    let other = if parent == tree.root {
        match tree.nodes[sibling].children.first() {
            Some(&child) => child,
            None => return Vec::new(),
        }
    } else {
        sibling
    };
    node.children.iter().map(|&child| (child, other)).collect()
}

/// `None` si se cancela.
// shortcut: parsimonia con adición por pasos + NNI, sin branch-and-bound ni TBR;
// con más de ~20 taxones el árbol puede no ser el óptimo, y se avisa en la UI.
// Cada candidato se puntúa entero; puntuar solo patrones de columna distintos
// si resulta lento.
pub(super) fn search(rows: &[MsaRow], cancel: &AtomicBool) -> Option<Tree> {
    let names = super::unique_names(rows);
    let states = states(rows);
    let columns = states.iter().map(Vec::len).min().unwrap_or(0);
    let leaves = by_name(&names, &states);
    let mut tree = Tree::single(false);
    for name in names.iter().take(2) {
        tree.add_child(
            0,
            Node {
                name: Some(name.clone()),
                ..Node::default()
            },
        );
    }

    for name in names.iter().skip(2) {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let best = (0..tree.nodes.len())
            .filter(|&below| tree.nodes[below].parent.is_some())
            .map(|below| {
                let mut candidate = tree.clone();
                insert(&mut candidate, below, name);
                (score(&candidate, &leaves, columns), candidate)
            })
            .min_by_key(|(score, _)| *score);
        if let Some((_, candidate)) = best {
            tree = candidate;
        }
    }

    let mut best = score(&tree, &leaves, columns);
    let mut improved = true;
    while improved {
        improved = false;
        for v in 0..tree.nodes.len() {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            for (a, b) in neighbors(&tree, v) {
                let mut candidate = tree.clone();
                swap(&mut candidate, a, b);
                let found = score(&candidate, &leaves, columns);
                if found < best {
                    (tree, best, improved) = (candidate, found, true);
                    break;
                }
            }
        }
    }
    Some(unroot(tree))
}

/// La raíz binaria usada en la búsqueda no significa nada: se quita.
fn unroot(tree: Tree) -> Tree {
    let [a, b] = tree.nodes[tree.root].children[..] else {
        return tree;
    };
    let (keep, other) = if tree.nodes[a].children.is_empty() {
        (b, a)
    } else {
        (a, b)
    };
    if tree.nodes[keep].children.is_empty() {
        return tree;
    }
    // Se copia en un árbol nuevo para no dejar nodos sueltos.
    let mut out = Tree::single(false);
    let mut stack = vec![(other, 0)];
    stack.extend(tree.nodes[keep].children.iter().rev().map(|&c| (c, 0)));
    while let Some((index, parent)) = stack.pop() {
        let new = out.add_child(
            parent,
            Node {
                name: tree.nodes[index].name.clone(),
                ..Node::default()
            },
        );
        stack.extend(tree.nodes[index].children.iter().rev().map(|&c| (c, new)));
    }
    out
}

/// Búsqueda heurística: adición por pasos en orden de entrada + NNI hasta que no mejore.
pub fn parsimony_tree(rows: &[MsaRow]) -> Tree {
    search(rows, &AtomicBool::new(false)).unwrap_or_else(|| Tree::single(false))
}

#[cfg(test)]
mod tests {
    use super::super::newick::parse_newick;
    use super::super::test_rows;
    use super::*;

    #[test]
    fn fitch_score_of_an_invariant_alignment_is_zero() {
        let rows = test_rows(&["ACGT", "ACGT", "AC-T", "ACNT"]);
        let tree = parse_newick("((t0,t1),(t2,t3));").unwrap();
        assert_eq!(fitch_score(&tree, &rows), 0);
    }

    #[test]
    fn fitch_score_counts_one_change_per_informative_site() {
        let rows = test_rows(&["A", "A", "G", "G"]);
        let good = parse_newick("((t0,t1),(t2,t3));").unwrap();
        let bad = parse_newick("((t0,t2),(t1,t3));").unwrap();
        let star = parse_newick("(t0,t1,t2,t3);").unwrap();
        assert_eq!(fitch_score(&good, &rows), 1);
        assert_eq!(fitch_score(&bad, &rows), 2);
        assert_eq!(fitch_score(&star, &rows), 2);
    }

    #[test]
    fn parsimony_tree_of_four_taxa_picks_the_right_topology() {
        let rows = test_rows(&["AAAA", "GGGA", "AAAA", "GGGA"]);
        let tree = parsimony_tree(&rows);
        assert_eq!(fitch_score(&tree, &rows), 3);
        assert_eq!(tree.nodes[tree.root].children.len(), 3);
        // {t1,t3}, el lado sin t0.
        assert!(tree.splits().contains(&0b1010), "{:?}", tree.splits());
    }
}
