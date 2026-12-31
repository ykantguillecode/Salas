//! Lectura y escritura de Newick.

use std::fmt;

use super::tree::{Node, Tree};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewickError {
    MissingSemicolon,
    UnbalancedParentheses,
    /// Longitud de rama ausente o no numérica, en ese byte.
    BadLength(usize),
    Unexpected(usize),
}

impl fmt::Display for NewickError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match *self {
            Self::MissingSemicolon => trf!(
                "The Newick tree does not end with “;”.",
                "El árbol Newick no termina en «;»."
            ),
            Self::UnbalancedParentheses => trf!(
                "The Newick tree has unbalanced parentheses.",
                "El árbol Newick tiene paréntesis sin equilibrar."
            ),
            Self::BadLength(at) => trf!(
                "Invalid branch length at position {at} of the Newick tree.",
                "Longitud de rama no válida en la posición {at} del árbol Newick."
            ),
            Self::Unexpected(at) => trf!(
                "Unexpected text at position {at} of the Newick tree.",
                "Texto inesperado en la posición {at} del árbol Newick."
            ),
        };
        f.write_str(&text)
    }
}

impl std::error::Error for NewickError {}

const SPECIAL: &[char] = &['(', ')', '[', ']', ':', ';', ',', '\''];

fn push_label(out: &mut String, name: &str) {
    if name.contains(|c: char| c.is_whitespace() || SPECIAL.contains(&c)) {
        out.push('\'');
        out.push_str(&name.replace('\'', "''"));
        out.push('\'');
    } else {
        out.push_str(name);
    }
}

pub fn to_newick(tree: &Tree) -> String {
    let mut out = String::new();
    // (nodo, siguiente hijo por escribir)
    let mut stack = vec![(tree.root, 0)];
    while let Some(&(index, next)) = stack.last() {
        let node = &tree.nodes[index];
        if let Some(&child) = node.children.get(next) {
            out.push(if next == 0 { '(' } else { ',' });
            let top = stack.len() - 1;
            stack[top].1 += 1;
            stack.push((child, 0));
            continue;
        }
        stack.pop();
        if !node.children.is_empty() {
            out.push(')');
            if let Some(support) = node.support {
                out.push_str(&support.to_string());
            }
        } else if let Some(name) = &node.name {
            push_label(&mut out, name);
        }
        if let Some(length) = node.length {
            out.push(':');
            out.push_str(&length.to_string());
        }
    }
    out.push(';');
    out
}

/// Los guiones bajos sin comillas se conservan tal cual (no pasan a espacios).
pub fn parse_newick(text: &str) -> Result<Tree, NewickError> {
    let mut tree = Tree::single(false);
    let mut current = tree.root;
    let mut labels: Vec<Option<String>> = vec![None];
    let mut chars = text.char_indices().peekable();
    let ends_label = |c: char| c.is_whitespace() || SPECIAL.contains(&c);
    loop {
        let Some((at, c)) = chars.next() else {
            return Err(NewickError::MissingSemicolon);
        };
        let fresh = tree.nodes[current].children.is_empty()
            && labels[current].is_none()
            && tree.nodes[current].length.is_none();
        match c {
            c if c.is_whitespace() => {}
            '[' => {
                if !chars.any(|(_, c)| c == ']') {
                    return Err(NewickError::Unexpected(at));
                }
            }
            '(' if fresh => {
                current = tree.add_child(current, Node::default());
                labels.push(None);
            }
            ',' | ')' => {
                let parent = tree.nodes[current]
                    .parent
                    .ok_or(NewickError::UnbalancedParentheses)?;
                if c == ',' {
                    current = tree.add_child(parent, Node::default());
                    labels.push(None);
                } else {
                    current = parent;
                }
            }
            ';' => break,
            ':' if tree.nodes[current].length.is_none() => {
                let mut number = String::new();
                while let Some(&(_, c)) = chars.peek() {
                    if c.is_whitespace() && number.is_empty() {
                        chars.next();
                    } else if ends_label(c) {
                        break;
                    } else {
                        number.push(c);
                        chars.next();
                    }
                }
                let length: f64 = number.parse().map_err(|_| NewickError::BadLength(at))?;
                if !length.is_finite() {
                    return Err(NewickError::BadLength(at));
                }
                tree.nodes[current].length = Some(length);
            }
            '\'' if labels[current].is_none() && tree.nodes[current].length.is_none() => {
                let mut label = String::new();
                loop {
                    match chars.next() {
                        Some((_, '\'')) => {
                            if chars.next_if(|&(_, c)| c == '\'').is_none() {
                                break;
                            }
                            label.push('\'');
                        }
                        Some((_, c)) => label.push(c),
                        None => return Err(NewickError::Unexpected(at)),
                    }
                }
                labels[current] = Some(label);
            }
            c if !SPECIAL.contains(&c)
                && labels[current].is_none()
                && tree.nodes[current].length.is_none() =>
            {
                let mut label = String::from(c);
                while let Some((_, c)) = chars.next_if(|&(_, c)| !ends_label(c)) {
                    label.push(c);
                }
                labels[current] = Some(label);
            }
            _ => return Err(NewickError::Unexpected(at)),
        }
    }
    if current != tree.root {
        return Err(NewickError::UnbalancedParentheses);
    }
    if let Some((at, _)) = chars.find(|(_, c)| !c.is_whitespace()) {
        return Err(NewickError::Unexpected(at));
    }
    for (node, label) in tree.nodes.iter_mut().zip(labels) {
        if node.children.is_empty() {
            node.name = Some(label.unwrap_or_default());
        } else {
            // La etiqueta de un nodo interno solo interesa si es un soporte.
            node.support = label
                .and_then(|label| label.parse::<f32>().ok())
                .filter(|support| (0.0..=100.0).contains(support));
        }
    }
    tree.rooted = tree.nodes[tree.root].children.len() == 2;
    Ok(tree)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newick_round_trip_keeps_names_and_lengths() {
        let text = "((alpha:0.125,'it''s b':2)95:0.5,gamma:1,d_4);";
        let tree = parse_newick(text).unwrap();
        assert_eq!(tree.leaf_names(), ["alpha", "it's b", "gamma", "d_4"]);
        assert_eq!(to_newick(&tree), text);
    }

    #[test]
    fn newick_parses_quoted_names_with_spaces() {
        let tree = parse_newick("('Homo sapiens':1, [nota] 'Mus musculus' : 2);\n").unwrap();
        assert_eq!(tree.leaf_names(), ["Homo sapiens", "Mus musculus"]);
        assert!(tree.rooted);
    }

    #[test]
    fn newick_without_a_final_semicolon_is_an_error() {
        assert_eq!(parse_newick("(a,b)"), Err(NewickError::MissingSemicolon));
        assert_eq!(
            parse_newick("((a,b);"),
            Err(NewickError::UnbalancedParentheses)
        );
        assert_eq!(parse_newick("(a:x,b);"), Err(NewickError::BadLength(2)));
        assert!(parse_newick("(a,b)c d;").is_err());
        assert!(parse_newick(&"(".repeat(200_000)).is_err());
    }

    #[test]
    fn newick_support_values_on_internal_nodes_are_read() {
        let tree = parse_newick("((a,b)87.5,c,d);").unwrap();
        let supports: Vec<f32> = tree.nodes.iter().filter_map(|n| n.support).collect();
        assert_eq!(supports, [87.5]);
        assert!(!tree.rooted);
    }
}
