//! Árbol común a todo el módulo. Los recorridos son iterativos: un Newick muy
//! anidado no puede desbordar la pila.

use crate::analysis::msa::MsaTree;

#[derive(Clone, Debug, PartialEq)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub root: usize,
    pub rooted: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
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
    /// Árbol de un solo nodo (la raíz, índice 0).
    pub(crate) fn single(rooted: bool) -> Self {
        Self {
            nodes: vec![Node::default()],
            root: 0,
            rooted,
        }
    }

    pub(crate) fn add_child(&mut self, parent: usize, mut node: Node) -> usize {
        let index = self.nodes.len();
        node.parent = Some(parent);
        self.nodes.push(node);
        self.nodes[parent].children.push(index);
        index
    }

    /// Cuelga de `parent` un nodo ya creado.
    pub(crate) fn attach(&mut self, child: usize, parent: usize, length: Option<f64>) {
        self.nodes[child].parent = Some(parent);
        self.nodes[child].length = length;
        self.nodes[parent].children.push(child);
    }

    /// Nodos alcanzables desde la raíz, cada padre antes que sus hijos y los
    /// hijos de izquierda a derecha.
    pub fn preorder(&self) -> Vec<usize> {
        let mut order = Vec::with_capacity(self.nodes.len());
        let mut stack = vec![self.root];
        while let Some(index) = stack.pop() {
            order.push(index);
            stack.extend(self.nodes[index].children.iter().rev());
        }
        order
    }

    pub fn leaves(&self) -> Vec<usize> {
        let mut order = self.preorder();
        order.retain(|&index| self.nodes[index].children.is_empty());
        order
    }

    pub fn leaf_names(&self) -> Vec<&str> {
        self.leaves()
            .into_iter()
            .map(|index| self.nodes[index].name.as_deref().unwrap_or(""))
            .collect()
    }

    /// Profundidad acumulada por longitudes de rama, para dibujar un filograma.
    pub fn depths(&self) -> Vec<f64> {
        let mut depths = vec![0.0; self.nodes.len()];
        for index in self.preorder() {
            if let Some(parent) = self.nodes[index].parent {
                depths[index] = depths[parent] + self.nodes[index].length.unwrap_or(0.0);
            }
        }
        depths
    }

    /// Reenraiza en el punto medio del camino más largo entre dos hojas.
    pub fn midpoint_root(&mut self) {
        let leaves = self.leaves();
        if leaves.len() < 2 {
            return;
        }
        // Grafo sin dirección: (vecino, longitud, soporte de la rama).
        type Edge = (usize, Option<f64>, Option<f32>);
        let mut graph: Vec<Vec<Edge>> = vec![Vec::new(); self.nodes.len()];
        for index in self.preorder() {
            let node = &self.nodes[index];
            if let Some(parent) = node.parent {
                graph[index].push((parent, node.length, node.support));
                graph[parent].push((index, node.length, node.support));
            }
        }
        // La raíz anterior con dos ramas desaparece: sus dos ramas son una sola.
        if let [a, b] = graph[self.root][..] {
            let length = a.1.or(b.1).map(|_| a.1.unwrap_or(0.0) + b.1.unwrap_or(0.0));
            let support = a.2.or(b.2);
            for (from, to) in [(a.0, b.0), (b.0, a.0)] {
                for edge in &mut graph[from] {
                    if edge.0 == self.root {
                        *edge = (to, length, support);
                    }
                }
            }
            graph[self.root].clear();
        }

        // Distancia y vecino hacia el origen, de cada nodo.
        let walk = |start: usize| {
            let mut found = vec![(0.0_f64, None::<Edge>); graph.len()];
            let mut stack = vec![(start, usize::MAX)];
            while let Some((index, from)) = stack.pop() {
                for &(next, length, support) in &graph[index] {
                    if next != from {
                        let distance = found[index].0 + length.unwrap_or(0.0);
                        found[next] = (distance, Some((index, length, support)));
                        stack.push((next, index));
                    }
                }
            }
            found
        };
        let farthest = |found: &[(f64, Option<Edge>)]| {
            leaves
                .iter()
                .copied()
                .max_by(|&a, &b| found[a].0.total_cmp(&found[b].0))
                .unwrap_or(leaves[0])
        };
        let first = farthest(&walk(leaves[0]));
        let found = walk(first);
        let mut below = farthest(&found);
        let half = found[below].0 / 2.0;
        let (above, length, support) = loop {
            let Some((above, length, support)) = found[below].1 else {
                return;
            };
            if found[above].0 <= half {
                break (above, length, support);
            }
            below = above;
        };

        let cut = length.map(|_| found[below].0 - half);
        let rest = length.map(|_| half - found[above].0);
        let mut tree = Tree::single(true);
        let mut stack = vec![
            (above, below, rest, support, 0),
            (below, above, cut, support, 0),
        ];
        while let Some((index, from, length, support, parent)) = stack.pop() {
            let node = Node {
                name: self.nodes[index].name.clone(),
                length,
                support: support.filter(|_| !self.nodes[index].children.is_empty()),
                ..Node::default()
            };
            let new = tree.add_child(parent, node);
            for &(next, length, support) in graph[index].iter().rev() {
                if next != from {
                    stack.push((next, index, length, support, new));
                }
            }
        }
        *self = tree;
    }

    /// Partición de hojas de cada nodo interno, en orden de `nodes`. El bit `i`
    /// es la hoja `i`-ésima por orden alfabético, así que sirve para comparar
    /// árboles de los mismos taxones. Sin raíz, se da siempre el lado que no
    /// contiene la hoja 0. Vacío con más de 128 hojas.
    // shortcut: las biparticiones usan u128, así que el bootstrap y el consenso
    // están limitados a 128 taxones; pasar a Vec<u64> si hace falta más.
    pub fn splits(&self) -> Vec<u128> {
        let mut leaves = self.leaves();
        if leaves.len() > 128 {
            return Vec::new();
        }
        leaves.sort_by(|&a, &b| self.nodes[a].name.cmp(&self.nodes[b].name));
        let mut sets = vec![0u128; self.nodes.len()];
        for (bit, &leaf) in leaves.iter().enumerate() {
            sets[leaf] = 1 << bit;
        }
        let order = self.preorder();
        for &index in order.iter().rev() {
            if let Some(parent) = self.nodes[index].parent {
                sets[parent] |= sets[index];
            }
        }
        let all = sets[self.root];
        (0..self.nodes.len())
            .filter(|&index| !self.nodes[index].children.is_empty())
            .map(|index| {
                let set = sets[index];
                if !self.rooted && set & 1 != 0 {
                    all & !set
                } else {
                    set
                }
            })
            .collect()
    }
}

/// Convierte el árbol UPGMA del alineamiento (alturas) a longitudes de rama.
pub fn from_msa_tree(tree: &MsaTree, names: &[String]) -> Tree {
    let mut out = Tree::single(true);
    let mut stack = vec![(tree, 0usize)];
    while let Some((node, index)) = stack.pop() {
        match node {
            MsaTree::Leaf(leaf) => out.nodes[index].name = names.get(*leaf).cloned(),
            MsaTree::Internal {
                left,
                right,
                height,
            } => {
                for child in [left, right] {
                    let length = f64::from((height - child.height()).max(0.0));
                    let new = out.add_child(
                        index,
                        Node {
                            length: Some(length),
                            ..Node::default()
                        },
                    );
                    stack.push((child, new));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::analysis::phylo::newick::parse_newick;

    #[test]
    fn midpoint_root_splits_the_longest_path_in_half() {
        let mut tree = parse_newick("(a:1,b:1,(c:1,d:7)90:2);").unwrap();
        tree.midpoint_root();
        assert!(tree.rooted);
        assert_eq!(tree.nodes[tree.root].children.len(), 2);
        let depths = tree.depths();
        let depth = |name: &str| {
            let leaf = tree
                .leaves()
                .into_iter()
                .find(|&leaf| tree.nodes[leaf].name.as_deref() == Some(name));
            depths[leaf.unwrap()]
        };
        assert_eq!(depth("d"), 5.0);
        assert_eq!(depth("a"), 5.0);
        assert_eq!(tree.leaves().len(), 4);
        assert!(tree.nodes.iter().any(|node| node.support == Some(90.0)));
    }
}
