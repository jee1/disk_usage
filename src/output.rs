use std::io::{self, Write};

use serde::Serialize;

use crate::scan::Node;

#[derive(Serialize)]
struct JsonNode<'a> {
    name: &'a str,
    size: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    children: Vec<JsonNode<'a>>,
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    format!("{:.2} {}", size, UNITS[unit])
}

pub fn print_flat(out: &mut impl Write, node: &Node) -> io::Result<()> {
    writeln!(out, "총 합계: {}", human_size(node.size))?;
    for child in &node.children {
        writeln!(out, "{}: {}", child.name, human_size(child.size))?;
    }
    if node.self_size > 0 {
        writeln!(out, "(직속 파일): {}", human_size(node.self_size))?;
    }
    Ok(())
}

pub fn print_tree(out: &mut impl Write, node: &Node) -> io::Result<()> {
    print_tree_inner(out, node, 0)
}

fn print_tree_inner(out: &mut impl Write, node: &Node, depth: usize) -> io::Result<()> {
    writeln!(
        out,
        "{}{}: {}",
        "  ".repeat(depth),
        node.name,
        human_size(node.size)
    )?;
    for child in &node.children {
        print_tree_inner(out, child, depth + 1)?;
    }
    Ok(())
}

fn to_json_node(node: &Node) -> JsonNode<'_> {
    JsonNode {
        name: &node.name,
        size: node.size,
        children: node.children.iter().map(to_json_node).collect(),
    }
}

pub fn print_json(out: &mut impl Write, node: &Node) -> io::Result<()> {
    serde_json::to_writer_pretty(&mut *out, &to_json_node(node)).map_err(io::Error::from)?;
    writeln!(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Node {
        let kid = |name: &str, size| Node {
            name: name.into(),
            size,
            self_size: size,
            file_count: 1,
            dir_count: 0,
            children: vec![],
        };
        Node {
            name: "root".into(),
            size: 3072,
            self_size: 1024,
            file_count: 3,
            dir_count: 0,
            children: vec![kid("a", 2048)],
        }
    }

    fn render(f: impl Fn(&mut Vec<u8>, &Node) -> io::Result<()>) -> String {
        let mut buf = Vec::new();
        f(&mut buf, &sample()).unwrap();
        String::from_utf8(buf).unwrap()
    }

    #[test]
    fn flat_lists_children_and_own_files() {
        let out = render(print_flat);
        assert_eq!(
            out,
            "총 합계: 3.00 KiB\na: 2.00 KiB\n(직속 파일): 1.00 KiB\n"
        );
    }

    #[test]
    fn tree_indents_children() {
        let out = render(print_tree);
        assert_eq!(out, "root: 3.00 KiB\n  a: 2.00 KiB\n");
    }

    #[test]
    fn json_omits_empty_children() {
        let out = render(print_json);
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["children"][0]["name"], "a");
        assert!(v["children"][0].get("children").is_none());
    }

    #[test]
    fn human_size_formats() {
        assert_eq!(human_size(0), "0.00 B");
        assert_eq!(human_size(1536), "1.50 KiB");
    }
}
