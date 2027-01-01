use crate::adapters::EcosystemAdapter;
use crate::evidence::DiffCoverageReport;
use crate::shortcuts::Finding;
use crate::triage::TriagedFile;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Skip,
    Proceed,
    Blocked,
    HumanHandoff,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Skip => "skip",
            Self::Proceed => "proceed",
            Self::Blocked => "blocked",
            Self::HumanHandoff => "human_handoff",
        }
    }

    pub fn exit_code(self) -> i32 {
        match self {
            Self::Skip | Self::Proceed => 0,
            Self::Blocked => 1,
            Self::HumanHandoff => 2,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckResult {
    pub adapter: String,
    pub command: String,
    pub passed: bool,
    pub skipped: bool,
    pub exit_code: Option<i32>,
    pub output_tail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GateReport {
    pub verdict: Verdict,
    pub summary: String,
    pub diff_hash: String,
    pub round: u32,
    pub max_rounds: u32,
    pub total_added: usize,
    pub total_removed: usize,
    pub files: Vec<TriagedFile>,
    pub findings: Vec<Finding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff_coverage: Option<DiffCoverageReport>,
    pub adapters: Vec<EcosystemAdapter>,
    pub check_results: Vec<CheckResult>,
}

impl GateReport {
    pub fn count_by_scope(&self) -> (usize, usize, usize) {
        let mut in_scope = 0;
        let mut adjacent = 0;
        let mut out_of_scope = 0;
        for f in &self.files {
            match f.scope {
                crate::triage::Scope::InScope => in_scope += 1,
                crate::triage::Scope::Adjacent => adjacent += 1,
                crate::triage::Scope::OutOfScope => out_of_scope += 1,
            }
        }
        (in_scope, adjacent, out_of_scope)
    }

    pub fn high_risk_count(&self) -> usize {
        self.files
            .iter()
            .filter(|f| f.risk == crate::triage::Risk::High)
            .count()
    }
}
