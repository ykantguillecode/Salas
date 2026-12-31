//! Árboles a partir de una matriz de distancias: neighbor-joining y UPGMA.

use super::distance::DistanceMatrix;
use super::tree::{Node, Tree, from_msa_tree};
use crate::analysis::msa::cluster_upgma;

fn square(matrix: &DistanceMatrix) -> Vec<Vec<f64>> {
    (0..matrix.len())
        .map(|i| (0..matrix.len()).map(|j| matrix.get(i, j)).collect())
        .collect()
}

/// Neighbor-joining (Saitou y Nei 1987). Devuelve un árbol sin raíz; puede
/// tener ramas negativas si las distancias no son aditivas, como `neighbor`.
pub fn neighbor_joining(matrix: &DistanceMatrix) -> Tree {
    let mut tree = Tree::single(false);
    let mut active: Vec<usize> = matrix
        .names
        .iter()
        .map(|name| {
            tree.nodes.push(Node {
                name: Some(name.clone()),
                ..Node::default()
            });
            tree.nodes.len() - 1
        })
        .collect();
    let mut d = square(matrix);

    while active.len() > 3 {
        let n = active.len();
        let sums: Vec<f64> = d.iter().map(|row| row.iter().sum()).collect();
        let q = |i: usize, j: usize| (n - 2) as f64 * d[i][j] - sums[i] - sums[j];
        let (mut a, mut b) = (0, 1);
        for i in 0..n {
            for j in i + 1..n {
                if q(i, j) < q(a, b) {
                    (a, b) = (i, j);
                }
            }
        }
        let length_a = d[a][b] / 2.0 + (sums[a] - sums[b]) / (2.0 * (n - 2) as f64);
        let length_b = d[a][b] - length_a;
        let joined = tree.nodes.len();
        tree.nodes.push(Node::default());
        tree.attach(active[a], joined, Some(length_a));
        tree.attach(active[b], joined, Some(length_b));

        let to_joined: Vec<f64> = (0..n)
            .map(|k| (d[a][k] + d[b][k] - d[a][b]) / 2.0)
            .collect();
        // `b > a`: el nuevo nodo ocupa el sitio de `a` y se borra `b`.
        for k in 0..n {
            d[a][k] = to_joined[k];
            d[k][a] = to_joined[k];
        }
        d[a][a] = 0.0;
        d.remove(b);
        for row in &mut d {
            row.remove(b);
        }
        active[a] = joined;
        active.remove(b);
    }

    let root = tree.root;
    match active[..] {
        [a, b, c] => {
            let (ab, ac, bc) = (d[0][1], d[0][2], d[1][2]);
            tree.attach(a, root, Some((ab + ac - bc) / 2.0));
            tree.attach(b, root, Some((ab + bc - ac) / 2.0));
            tree.attach(c, root, Some((ac + bc - ab) / 2.0));
        }
        [a, b] => {
            tree.attach(a, root, Some(d[0][1] / 2.0));
            tree.attach(b, root, Some(d[0][1] / 2.0));
        }
        [a] => tree.attach(a, root, None),
        _ => {}
    }
    tree
}

/// UPGMA: árbol con raíz y ultramétrico.
pub fn upgma(matrix: &DistanceMatrix) -> Tree {
    let distances = square(matrix)
        .into_iter()
        .map(|row| row.into_iter().map(|value| value as f32).collect())
        .collect();
    match cluster_upgma(distances, None) {
        Some(tree) => from_msa_tree(&tree, &matrix.names),
        None => Tree::single(true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matrix(n: usize, lower: &[f64]) -> DistanceMatrix {
        DistanceMatrix {
            names: (1..=n).map(|i| i.to_string()).collect(),
            values: lower.to_vec(),
        }
    }

    #[test]
    fn neighbor_joining_recovers_the_published_example() {
        // Saitou y Nei 1987, tabla 1 (8 OTU, distancias aditivas).
        #[rustfmt::skip]
        let tree = neighbor_joining(&matrix(8, &[
            7.0,
            8.0, 5.0,
            11.0, 8.0, 5.0,
            13.0, 10.0, 7.0, 8.0,
            16.0, 13.0, 10.0, 11.0, 5.0,
            13.0, 10.0, 7.0, 8.0, 6.0, 9.0,
            17.0, 14.0, 11.0, 12.0, 10.0, 13.0, 8.0,
        ]));
        let leaf_lengths = [5.0, 2.0, 1.0, 3.0, 1.0, 4.0, 2.0, 6.0];
        for leaf in tree.leaves() {
            let node = &tree.nodes[leaf];
            let taxon: usize = node.name.as_ref().unwrap().parse().unwrap();
            assert!((node.length.unwrap() - leaf_lengths[taxon - 1]).abs() < 1e-3);
        }
        // Ramas internas, por el lado que no contiene el taxón 1 (bit 0).
        let expected = [
            (0b1111_1100_u128, 2.0), // {1,2}
            (0b1111_1000, 1.0),      // {1,2,3}
            (0b1111_0000, 2.0),      // {1,2,3,4}
            (0b0011_0000, 2.0),      // {5,6}
            (0b1100_0000, 1.0),      // {7,8}
        ];
        let internal: Vec<usize> = (0..tree.nodes.len())
            .filter(|&i| !tree.nodes[i].children.is_empty())
            .collect();
        let found: Vec<(u128, f64)> = internal
            .into_iter()
            .zip(tree.splits())
            .filter_map(|(i, split)| Some((split, tree.nodes[i].length?)))
            .collect();
        assert_eq!(found.len(), expected.len());
        for (split, length) in expected {
            assert!(
                found
                    .iter()
                    .any(|&(s, l)| s == split && (l - length).abs() < 1e-3),
                "{split:b} {found:?}"
            );
        }
    }

    #[test]
    fn upgma_is_ultrametric() {
        let tree = upgma(&matrix(4, &[0.2, 0.6, 0.7, 0.8, 0.9, 0.3]));
        let depths = tree.depths();
        let leaves = tree.leaves();
        assert_eq!(leaves.len(), 4);
        for &leaf in &leaves {
            assert!((depths[leaf] - depths[leaves[0]]).abs() < 1e-6);
        }
    }

    #[test]
    fn upgma_joins_the_closest_pair_first() {
        let tree = upgma(&matrix(3, &[0.8, 0.9, 0.1]));
        assert!(tree.splits().contains(&0b110));
        assert!(tree.rooted);
    }

    #[test]
    fn a_two_taxon_matrix_gives_a_single_branch() {
        let tree = neighbor_joining(&matrix(2, &[0.4]));
        assert_eq!(tree.leaves().len(), 2);
        assert_eq!(tree.nodes.len(), 3);
        let depths = tree.depths();
        let total: f64 = tree.leaves().iter().map(|&leaf| depths[leaf]).sum();
        assert!((total - 0.4).abs() < 1e-12);
    }
}
