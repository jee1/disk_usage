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

pub fn print_flat(node: &Node) {
    println!("총 합계: {}", human_size(node.size));
    for child in &node.children {
        println!("{}: {}", child.name, human_size(child.size));
    }
    if node.self_size > 0 {
        println!("(직속 파일): {}", human_size(node.self_size));
    }
}

pub fn print_tree(node: &Node) {
    print_tree_inner(node, 0);
}

fn print_tree_inner(node: &Node, depth: usize) {
    let indent = "  ".repeat(depth);
    println!("{}{}: {}", indent, node.name, human_size(node.size));
    for child in &node.children {
        print_tree_inner(child, depth + 1);
    }
}

fn to_json_node(node: &Node) -> JsonNode<'_> {
    JsonNode {
        name: &node.name,
        size: node.size,
        children: node.children.iter().map(to_json_node).collect(),
    }
}

pub fn print_json(node: &Node) {
    let json = to_json_node(node);
    match serde_json::to_string_pretty(&json) {
        Ok(s) => println!("{}", s),
        Err(e) => eprintln!("JSON 변환 실패: {}", e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_size_formats() {
        assert_eq!(human_size(0), "0.00 B");
        assert_eq!(human_size(1536), "1.50 KiB");
    }
}