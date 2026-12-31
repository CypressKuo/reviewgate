use crate::config::ShortcutsConfig;
use crate::shortcuts::{Finding, Language, Severity, detect_language, is_allowed_with_reason};
use std::collections::BTreeSet;
use tree_sitter::{Node, Parser};

fn grammar_for(lang: Language, path: &str) -> Option<tree_sitter::Language> {
    match lang {
        Language::Swift => Some(tree_sitter_swift::LANGUAGE.into()),
        Language::Kotlin => Some(tree_sitter_kotlin_ng::LANGUAGE.into()),
        Language::TypeScript => {
            let lower = path.to_ascii_lowercase();
            if lower.ends_with(".tsx") || lower.ends_with(".jsx") {
                Some(tree_sitter_typescript::LANGUAGE_TSX.into())
            } else {
                Some(tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into())
            }
        }
        Language::Python => Some(tree_sitter_python::LANGUAGE.into()),
        Language::Rust => Some(tree_sitter_rust::LANGUAGE.into()),
        Language::Other => None,
    }
}

fn parse(lang: Language, path: &str, source: &str) -> Option<tree_sitter::Tree> {
    let grammar = grammar_for(lang, path)?;
    let mut parser = Parser::new();
    parser.set_language(&grammar).ok()?;
    parser.parse(source, None)
}

/// Analyze a file's full AST (after, and optionally before) scoped to changed line numbers.
///
/// Detects multi-line empty/comment-only catch/except blocks and assertion-count regressions
/// that single-line diff scanning cannot see accurately.
pub fn analyze_source(
    path: &str,
    after_source: &str,
    before_source: Option<&str>,
    added_lines: &BTreeSet<usize>,
    cfg: &ShortcutsConfig,
) -> Vec<Finding> {
    if !cfg.enabled {
        return Vec::new();
    }
    let lang = detect_language(path);
    if lang == Language::Other {
        return Vec::new();
    }

    let Some(after_tree) = parse(lang, path, after_source) else {
        return Vec::new();
    };

    let mut findings = Vec::new();
    let is_ignored = |rule: &str| cfg.ignore_rules.iter().any(|r| r == rule);
    let source_lines: Vec<&str> = after_source.lines().collect();

    // 1. Multi-line empty or comment-only catch/except blocks intersecting added lines
    if !is_ignored("err/swallowed") {
        let mut catch_nodes = Vec::new();
        collect_empty_catches(
            after_tree.root_node(),
            lang,
            after_source.as_bytes(),
            &mut catch_nodes,
        );

        for node in catch_nodes {
            let start_line = node.start_position().row + 1;
            let end_line = node.end_position().row + 1;
            let touches_diff = added_lines.is_empty()
                || added_lines
                    .iter()
                    .any(|&l| l >= start_line && l <= end_line);
            if !touches_diff {
                continue;
            }
            let current_line = source_lines
                .get(start_line.saturating_sub(1))
                .copied()
                .unwrap_or("");
            let prev_line = start_line
                .checked_sub(2)
                .and_then(|idx| source_lines.get(idx).copied());
            if is_allowed_with_reason(lang, "err/swallowed", current_line, prev_line) {
                continue;
            }
            let snippet = current_line.trim().chars().take(120).collect();
            findings.push(Finding {
                rule_id: "err/swallowed".to_string(),
                severity: Severity::Error,
                path: path.to_string(),
                line: start_line,
                snippet,
                message: "Empty or comment-only catch/except block swallows errors".to_string(),
            });
        }
    }

    // 2. TS/JS `throw new Error("Not implemented...")` stub detection on real AST nodes
    if lang == Language::TypeScript && !is_ignored("stub/unimplemented") {
        let mut stubs = Vec::new();
        collect_ts_not_implemented_throws(
            after_tree.root_node(),
            after_source.as_bytes(),
            &mut stubs,
        );
        for node in stubs {
            let start_line = node.start_position().row + 1;
            let end_line = node.end_position().row + 1;
            let touches_diff = added_lines.is_empty()
                || added_lines
                    .iter()
                    .any(|&l| l >= start_line && l <= end_line);
            if !touches_diff {
                continue;
            }
            let current_line = source_lines
                .get(start_line.saturating_sub(1))
                .copied()
                .unwrap_or("");
            let prev_line = start_line
                .checked_sub(2)
                .and_then(|idx| source_lines.get(idx).copied());
            if is_allowed_with_reason(lang, "stub/unimplemented", current_line, prev_line) {
                continue;
            }
            findings.push(Finding {
                rule_id: "stub/unimplemented".to_string(),
                severity: Severity::Warning,
                path: path.to_string(),
                line: start_line,
                snippet: current_line.trim().chars().take(120).collect(),
                message: "Unimplemented stub error thrown in diff".to_string(),
            });
        }
    }

    // 3. Before vs. After assertion count regression
    if !is_ignored("test/assertion-removed")
        && let Some(before_src) = before_source
        && let Some(before_tree) = parse(lang, path, before_src)
    {
        let before_count = count_assertions(before_tree.root_node(), lang, before_src.as_bytes());
        let after_count = count_assertions(after_tree.root_node(), lang, after_source.as_bytes());
        if before_count > 0 && after_count < before_count {
            let anchor_line = added_lines.iter().next().copied().unwrap_or(1);
            let current_line = source_lines
                .get(anchor_line.saturating_sub(1))
                .copied()
                .unwrap_or("");
            let prev_line = anchor_line
                .checked_sub(2)
                .and_then(|idx| source_lines.get(idx).copied());
            if !is_allowed_with_reason(lang, "test/assertion-removed", current_line, prev_line) {
                findings.push(Finding {
                    rule_id: "test/assertion-removed".to_string(),
                    severity: Severity::Error,
                    path: path.to_string(),
                    line: anchor_line,
                    snippet: format!("assertions: {before_count} -> {after_count}"),
                    message: format!(
                        "Assertion count dropped from {before_count} to {after_count} in modified file"
                    ),
                });
            }
        }
    }

    findings
}

/// Produce masked copies of `source` with exact line numbers preserved:
/// - `code_only`: both string literals and comments blanked with spaces
/// - `no_strings`: only string literals blanked (comments preserved for suppression directives)
pub fn mask_source(path: &str, source: &str) -> Option<(String, String)> {
    let lang = detect_language(path);
    let tree = parse(lang, path, source)?;

    let mut code_only = source.as_bytes().to_vec();
    let mut no_strings = source.as_bytes().to_vec();
    mask_node(tree.root_node(), &mut code_only, &mut no_strings);

    let code_only_str = String::from_utf8(code_only).ok()?;
    let no_strings_str = String::from_utf8(no_strings).ok()?;
    Some((code_only_str, no_strings_str))
}

fn is_string_kind(kind: &str) -> bool {
    matches!(
        kind,
        "string"
            | "string_literal"
            | "raw_string_literal"
            | "char_literal"
            | "line_string_literal"
            | "multiline_string_literal"
            | "template_string"
    )
}

fn blank_range(buf: &mut [u8], start: usize, end: usize) {
    let end = end.min(buf.len());
    for byte in &mut buf[start.min(end)..end] {
        if *byte != b'\n' {
            *byte = b' ';
        }
    }
}

fn mask_node(node: Node<'_>, code_only: &mut [u8], no_strings: &mut [u8]) {
    let kind = node.kind();
    if kind.contains("comment") {
        blank_range(code_only, node.start_byte(), node.end_byte());
        return;
    }
    if is_string_kind(kind) {
        blank_range(code_only, node.start_byte(), node.end_byte());
        blank_range(no_strings, node.start_byte(), node.end_byte());
        return;
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        mask_node(child, code_only, no_strings);
    }
}

fn collect_ts_not_implemented_throws<'a>(node: Node<'a>, src: &[u8], out: &mut Vec<Node<'a>>) {
    if node.kind() == "throw_statement" {
        let text = node.utf8_text(src).unwrap_or("").to_ascii_lowercase();
        if text.contains("new error(") && text.contains("not implemented") {
            out.push(node);
            return;
        }
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_ts_not_implemented_throws(child, src, out);
    }
}

fn collect_empty_catches<'a>(node: Node<'a>, lang: Language, src: &[u8], out: &mut Vec<Node<'a>>) {
    let kind = node.kind();
    match lang {
        Language::TypeScript => {
            if kind == "catch_clause"
                && let Some(body) = find_child_by_kind(node, "statement_block")
                && is_block_empty_or_comments(body)
            {
                out.push(node);
            }
        }
        Language::Kotlin => {
            if kind == "catch_block" {
                let body = find_child_by_kind(node, "statements")
                    .or_else(|| find_child_by_kind(node, "block"));
                match body {
                    Some(b) if is_block_empty_or_comments(b) => out.push(node),
                    None => {
                        // A catch_block with `{}` and no `statements` child
                        out.push(node);
                    }
                    _ => {}
                }
            }
        }
        Language::Swift => {
            if kind == "catch_block" {
                let has_meaningful_stmt = node_has_swift_statement(node);
                if !has_meaningful_stmt {
                    out.push(node);
                }
            }
        }
        Language::Python => {
            if kind == "except_clause"
                && let Some(block) = find_child_by_kind(node, "block")
                && is_python_block_empty_or_pass(block, src)
            {
                out.push(node);
            }
        }
        Language::Rust | Language::Other => {}
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_empty_catches(child, lang, src, out);
    }
}

fn find_child_by_kind<'a>(node: Node<'a>, target: &str) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).find(|c| c.kind() == target)
}

fn is_block_empty_or_comments(block: Node<'_>) -> bool {
    let mut cursor = block.walk();
    for child in block.named_children(&mut cursor) {
        let k = child.kind();
        if !k.contains("comment") {
            return false;
        }
    }
    true
}

fn node_has_swift_statement(catch_node: Node<'_>) -> bool {
    let mut cursor = catch_node.walk();
    for child in catch_node.named_children(&mut cursor) {
        let k = child.kind();
        // Ignore catch header metadata and comments; anything else inside `{ ... }` is a statement.
        if k.contains("comment")
            || k == "catch_keyword"
            || k == "pattern"
            || k == "where_clause"
            || k == "binding_pattern_kind"
            || k == "identifier"
            || k == "value_binding_pattern"
            || k == "type_casting_pattern"
            || k == "simple_identifier"
            || k == "user_type"
        {
            continue;
        }
        if k == "statements" {
            return !is_block_empty_or_comments(child);
        }
        return true;
    }
    false
}

fn is_python_block_empty_or_pass(block: Node<'_>, src: &[u8]) -> bool {
    let mut cursor = block.walk();
    for child in block.named_children(&mut cursor) {
        let k = child.kind();
        if k.contains("comment") || k == "pass_statement" {
            continue;
        }
        if k == "expression_statement" {
            let text = child.utf8_text(src).unwrap_or("").trim();
            if text == "..." {
                continue;
            }
        }
        return false;
    }
    true
}

fn count_assertions(root: Node<'_>, lang: Language, src: &[u8]) -> usize {
    let mut count = 0;
    walk_assertions(root, lang, src, &mut count);
    count
}

fn walk_assertions(node: Node<'_>, lang: Language, src: &[u8], count: &mut usize) {
    let kind = node.kind();
    let is_assert = match lang {
        Language::Rust => {
            if kind == "macro_invocation" {
                let name = node
                    .child_by_field_name("macro")
                    .and_then(|n| n.utf8_text(src).ok())
                    .unwrap_or("");
                matches!(
                    name,
                    "assert"
                        | "assert_eq"
                        | "assert_ne"
                        | "debug_assert"
                        | "debug_assert_eq"
                        | "debug_assert_ne"
                )
            } else {
                false
            }
        }
        Language::Python => {
            if kind == "assert_statement" {
                true
            } else if kind == "call" {
                let callee = node
                    .child_by_field_name("function")
                    .and_then(|n| n.utf8_text(src).ok())
                    .unwrap_or("");
                callee.starts_with("self.assert")
                    || callee == "pytest.raises"
                    || callee.ends_with(".assert_called")
                    || callee.contains(".assert_called_")
            } else {
                false
            }
        }
        Language::TypeScript => {
            if kind == "call_expression" {
                let callee = node
                    .child_by_field_name("function")
                    .and_then(|n| n.utf8_text(src).ok())
                    .unwrap_or("");
                callee == "expect"
                    || callee == "assert"
                    || callee.starts_with("assert.")
                    || callee.starts_with("expect.")
            } else {
                false
            }
        }
        Language::Swift => {
            if kind == "call_expression" {
                let callee = node
                    .named_child(0)
                    .and_then(|n| n.utf8_text(src).ok())
                    .unwrap_or("");
                callee.starts_with("XCTAssert")
                    || callee == "XCTFail"
                    || callee == "#expect"
                    || callee == "#require"
            } else {
                false
            }
        }
        Language::Kotlin => {
            if kind == "call_expression" {
                let callee = node
                    .named_child(0)
                    .and_then(|n| n.utf8_text(src).ok())
                    .unwrap_or("");
                let short = callee.rsplit('.').next().unwrap_or(callee);
                matches!(
                    short,
                    "assertEquals"
                        | "assertNotEquals"
                        | "assertTrue"
                        | "assertFalse"
                        | "assertNull"
                        | "assertNotNull"
                        | "assertThrows"
                        | "assertFailsWith"
                        | "assertThat"
                        | "verify"
                )
            } else {
                false
            }
        }
        Language::Other => false,
    };

    if is_assert {
        *count += 1;
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_assertions(child, lang, src, count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_multiline_empty_and_comment_only_catches() {
        let ts_src = "\
try {
  charge();
} catch (err) {
  // silently ignored
}
";
        let findings = analyze_source(
            "web/pay.ts",
            ts_src,
            None,
            &BTreeSet::from([3]),
            &ShortcutsConfig::default(),
        );
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule_id, "err/swallowed");

        let py_src = "\
try:
    save()
except Exception:
    # ignore
    pass
";
        let py_findings = analyze_source(
            "api/save.py",
            py_src,
            None,
            &BTreeSet::from([3, 5]),
            &ShortcutsConfig::default(),
        );
        assert_eq!(py_findings.len(), 1);
        assert_eq!(py_findings[0].rule_id, "err/swallowed");

        let kt_src = "\
fun run() {
    try {
        pay()
    } catch (e: Exception) {
        // swallow
    }
}
";
        let kt_findings = analyze_source(
            "android/Pay.kt",
            kt_src,
            None,
            &BTreeSet::from([4]),
            &ShortcutsConfig::default(),
        );
        assert_eq!(kt_findings.len(), 1);
        assert_eq!(kt_findings[0].rule_id, "err/swallowed");

        let swift_src = "\
func run() {
    do {
        try save()
    } catch {
        // swallow
    }
}
";
        let swift_findings = analyze_source(
            "ios/Save.swift",
            swift_src,
            None,
            &BTreeSet::from([4]),
            &ShortcutsConfig::default(),
        );
        assert_eq!(swift_findings.len(), 1);
        assert_eq!(swift_findings[0].rule_id, "err/swallowed");
    }

    #[test]
    fn ignores_non_empty_catch_blocks() {
        let ts_src = "\
try {
  charge();
} catch (err) {
  reportError(err);
}
";
        let findings = analyze_source(
            "web/pay.ts",
            ts_src,
            None,
            &BTreeSet::from([3]),
            &ShortcutsConfig::default(),
        );
        assert!(findings.is_empty());
    }

    #[test]
    fn detects_removed_assertions_across_languages() {
        let rs_before = "\
#[test]
fn adds() {
    assert_eq!(1 + 1, 2);
    assert!(true);
}
";
        let rs_after = "\
#[test]
fn adds() {
    assert_eq!(1 + 1, 2);
}
";
        let rs_findings = analyze_source(
            "src/math.rs",
            rs_after,
            Some(rs_before),
            &BTreeSet::from([3]),
            &ShortcutsConfig::default(),
        );
        assert_eq!(rs_findings.len(), 1);
        assert_eq!(rs_findings[0].rule_id, "test/assertion-removed");

        let ts_before = "test('ok', () => { expect(1).toBe(1); expect(2).toBe(2); });";
        let ts_after = "test('ok', () => { expect(1).toBe(1); });";
        let ts_findings = analyze_source(
            "web/math.test.ts",
            ts_after,
            Some(ts_before),
            &BTreeSet::from([1]),
            &ShortcutsConfig::default(),
        );
        assert_eq!(ts_findings.len(), 1);
        assert_eq!(ts_findings[0].rule_id, "test/assertion-removed");

        let py_before = "def test_ok():\n    assert a == 1\n    assert b == 2\n";
        let py_after = "def test_ok():\n    assert a == 1\n";
        let py_findings = analyze_source(
            "tests/test_ok.py",
            py_after,
            Some(py_before),
            &BTreeSet::from([2]),
            &ShortcutsConfig::default(),
        );
        assert_eq!(py_findings.len(), 1);
        assert_eq!(py_findings[0].rule_id, "test/assertion-removed");

        let swift_before = "func testOk() { XCTAssertEqual(1, 1); XCTAssertTrue(true) }";
        let swift_after = "func testOk() { XCTAssertEqual(1, 1) }";
        let swift_findings = analyze_source(
            "ios/Tests/OkTests.swift",
            swift_after,
            Some(swift_before),
            &BTreeSet::from([1]),
            &ShortcutsConfig::default(),
        );
        assert_eq!(swift_findings.len(), 1);
        assert_eq!(swift_findings[0].rule_id, "test/assertion-removed");

        let kt_before = "fun testOk() { assertEquals(1, 1); assertTrue(true) }";
        let kt_after = "fun testOk() { assertEquals(1, 1) }";
        let kt_findings = analyze_source(
            "android/OkTest.kt",
            kt_after,
            Some(kt_before),
            &BTreeSet::from([1]),
            &ShortcutsConfig::default(),
        );
        assert_eq!(kt_findings.len(), 1);
        assert_eq!(kt_findings[0].rule_id, "test/assertion-removed");
    }

    #[test]
    fn masks_inline_strings_and_comments_without_shifting_lines() {
        let rs_src = "let pat = \"#[ignore]\";\n#[ignore]\n// #[allow(dead_code)]\n";
        let Some((code_only, no_strings)) = mask_source("src/lib.rs", rs_src) else {
            panic!("expected Rust source to parse");
        };
        let code_lines: Vec<&str> = code_only.lines().collect();
        let no_str_lines: Vec<&str> = no_strings.lines().collect();
        assert!(!code_lines[0].contains("#[ignore]"));
        assert!(code_lines[1].contains("#[ignore]"));
        assert!(!code_lines[2].contains("#[allow("));
        assert!(!no_str_lines[0].contains("#[ignore]"));
        assert!(no_str_lines[2].contains("#[allow("));
    }
}
