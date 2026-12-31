use reviewgate_core::adapters::EcosystemAdapter;
use reviewgate_core::report::{GateReport, Verdict};
use reviewgate_core::shortcuts::Severity;
use reviewgate_core::triage::{Risk, Scope};

pub fn render_terminal(report: &GateReport) -> String {
    let mut out = String::new();
    let hash_short = short_hash(&report.diff_hash);
    let badge = match report.verdict {
        Verdict::Skip => "SKIP",
        Verdict::Proceed => "PROCEED",
        Verdict::Blocked => "BLOCKED",
        Verdict::HumanHandoff => "HUMAN HANDOFF",
    };

    out.push_str(&format!(
        "reviewgate [{badge}]  round {}/{}  hash {}\n",
        report.round, report.max_rounds, hash_short
    ));
    out.push_str(&format!("  {}\n", report.summary));

    if !report.files.is_empty() {
        let (in_s, adj, oos) = report.count_by_scope();
        out.push_str(&format!(
            "\nFiles ({} total, +{} -{} | in-scope: {in_s}, adjacent: {adj}, out-of-scope: {oos}, high-risk: {})\n",
            report.files.len(),
            report.total_added,
            report.total_removed,
            report.high_risk_count()
        ));
        for f in &report.files {
            let risk = match f.risk {
                Risk::High => "HIGH",
                Risk::Medium => "MED ",
                Risk::Low => "LOW ",
            };
            let scope = match f.scope {
                Scope::InScope => "in-scope    ",
                Scope::Adjacent => "adjacent    ",
                Scope::OutOfScope => "out-of-scope",
            };
            let reason_suffix = if f.reasons.is_empty() {
                String::new()
            } else {
                format!(" ({})", f.reasons.join(", "))
            };
            out.push_str(&format!(
                "  [{risk}] [{scope}] {} (+{}/-{}){reason_suffix}\n",
                f.path, f.added_count, f.removed_count
            ));
        }
    }

    if !report.findings.is_empty() {
        out.push_str(&format!("\nShortcut findings ({})\n", report.findings.len()));
        for finding in &report.findings {
            let sev = match finding.severity {
                Severity::Error => "ERR ",
                Severity::Warning => "WARN",
            };
            out.push_str(&format!(
                "  [{sev}] {}:{}  [{}] {}\n         {}\n",
                finding.path, finding.line, finding.rule_id, finding.message, finding.snippet
            ));
        }
    }

    if !report.check_results.is_empty() {
        out.push_str("\nAdapter lint checks\n");
        for check in &report.check_results {
            let status = if check.skipped {
                "SKIP"
            } else if check.passed {
                "PASS"
            } else {
                "FAIL"
            };
            out.push_str(&format!(
                "  [{status}] {} ({})\n",
                check.adapter, check.command
            ));
            if !check.passed && !check.output_tail.is_empty() {
                for line in check.output_tail.lines() {
                    out.push_str(&format!("         {line}\n"));
                }
            }
        }
    }

    if !report.adapters.is_empty() && report.verdict != Verdict::Skip {
        out.push_str("\nRecommended verification (test teeth)\n");
        for a in &report.adapters {
            out.push_str(&format!(
                "  - {} ({}): {}\n",
                a.name, a.marker, a.recommended_mutation
            ));
        }
    }

    out
}

pub fn render_agent(report: &GateReport) -> String {
    let mut out = String::new();
    let hash_short = short_hash(&report.diff_hash);

    out.push_str(&format!(
        "REVIEWGATE_VERDICT={}\nROUND={}/{}\nDIFF_HASH={hash_short}\n",
        report.verdict.as_str(),
        report.round,
        report.max_rounds
    ));

    match report.verdict {
        Verdict::Skip => {
            out.push_str("ACTION=No changes since last review. Do not re-review.\n");
            return out;
        }
        Verdict::HumanHandoff => {
            out.push_str(
                "ACTION=Max review rounds reached. STOP modifying code and present remaining open items to the human.\n",
            );
        }
        Verdict::Blocked => {
            out.push_str("ACTION=Fix ONLY in-scope issues and shortcut findings below, then re-run reviewgate.\n");
        }
        Verdict::Proceed => {
            out.push_str(
                "ACTION=Review ONLY in-scope files. Treat adjacent files as context only. Do NOT modify out-of-scope files.\n",
            );
        }
    }

    let in_scope: Vec<&str> = report
        .files
        .iter()
        .filter(|f| f.scope == Scope::InScope)
        .map(|f| f.path.as_str())
        .collect();
    let out_of_scope: Vec<&str> = report
        .files
        .iter()
        .filter(|f| f.scope == Scope::OutOfScope)
        .map(|f| f.path.as_str())
        .collect();

    if !in_scope.is_empty() {
        out.push_str("IN_SCOPE:\n");
        for p in in_scope {
            out.push_str(&format!("- {p}\n"));
        }
    }

    if !out_of_scope.is_empty() {
        out.push_str("OUT_OF_SCOPE (DO NOT REFACTOR):\n");
        for p in out_of_scope {
            out.push_str(&format!("- {p}\n"));
        }
    }

    if !report.findings.is_empty() {
        out.push_str("SHORTCUT_FINDINGS:\n");
        for f in &report.findings {
            out.push_str(&format!(
                "- {}:{} [{}] {}\n",
                f.path, f.line, f.rule_id, f.snippet
            ));
        }
    }

    for check in report.check_results.iter().filter(|c| !c.passed && !c.skipped) {
        out.push_str(&format!(
            "FAILED_CHECK {}: {}\n",
            check.adapter, check.command
        ));
    }

    out
}

pub fn render_markdown(report: &GateReport) -> String {
    let mut out = String::new();
    let (in_s, adj, oos) = report.count_by_scope();
    let hash_short = short_hash(&report.diff_hash);

    out.push_str(&format!(
        "### reviewgate — `{}` (round {}/{}, hash `{hash_short}`)\n\n",
        report.verdict.as_str(),
        report.round,
        report.max_rounds
    ));
    out.push_str(&format!("{}\n\n", report.summary));

    if !report.files.is_empty() {
        out.push_str(&format!(
            "| Metric | Count |\n|---|---|\n| In-scope | {in_s} |\n| Adjacent | {adj} |\n| Out-of-scope | {oos} |\n| High-risk files | {} |\n| Shortcut findings | {} |\n\n",
            report.high_risk_count(),
            report.findings.len()
        ));

        out.push_str("```mermaid\nflowchart LR\n");
        out.push_str("  classDef high fill:#f8d7da,stroke:#dc3545,stroke-width:2px;\n");
        out.push_str("  classDef med fill:#fff3cd,stroke:#d39e00,stroke-width:1px;\n");
        out.push_str("  classDef low fill:#d4edda,stroke:#28a745,stroke-width:1px;\n");
        out.push_str("  PR[\"PR Diff\"]\n");
        for (idx, f) in report.files.iter().take(20).enumerate() {
            let cls = match f.risk {
                Risk::High => "high",
                Risk::Medium => "med",
                Risk::Low => "low",
            };
            let label = format!("{}<br/>(+{}/-{})", f.path, f.added_count, f.removed_count);
            out.push_str(&format!("  PR --> F{idx}[\"{label}\"]:::{cls}\n"));
        }
        out.push_str("```\n\n");
    }

    if !report.findings.is_empty() {
        out.push_str("#### Shortcut findings\n\n");
        for f in &report.findings {
            out.push_str(&format!(
                "- `{}:{}` **`{}`** — {} (`{}`)\n",
                f.path, f.line, f.rule_id, f.message, f.snippet
            ));
        }
        out.push('\n');
    }

    if !report.adapters.is_empty() {
        out.push_str("#### Recommended diff verification\n\n");
        for a in &report.adapters {
            out.push_str(&format!(
                "- **{}** (`{}`): `{}`\n",
                a.name, a.marker, a.recommended_mutation
            ));
        }
    }

    out
}

pub fn render_adapters(adapters: &[EcosystemAdapter]) -> String {
    if adapters.is_empty() {
        return "No supported ecosystems detected in this directory.\n".to_string();
    }
    let mut out = String::new();
    for a in adapters {
        out.push_str(&format!("{} (detected via {})\n", a.name, a.marker));
        out.push_str(&format!("  lint:     {}\n", a.recommended_lint));
        out.push_str(&format!("  test:     {}\n", a.recommended_test));
        out.push_str(&format!("  mutation: {}\n", a.recommended_mutation));
    }
    out
}

fn short_hash(hash: &str) -> &str {
    if hash.len() > 12 {
        &hash[..12]
    } else {
        hash
    }
}
