//! HTML report generation for developer daily activity.

use crate::client::GitLabClient;
use crate::error::{Error, Result, ResultExt};
use crate::tools::commits;
use crate::tools::commits::detect_language;
use crate::tools::lint::{
    FileMetricsPub, Grade, compute_file_metrics, has_ticket_ref, validate_commit_message,
};
use crate::tools::repository::format_size;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Shared print CSS + export button for all HTML reports.
pub(crate) const PRINT_CSS: &str = r#"
@media print {
  body { background: #fff !important; color: #000 !important; padding: 16px !important; }
  h1, h2 { color: #000 !important; border-color: #ccc !important; }
  .card { border-color: #ddd !important; background: #f8f8f8 !important; }
  .card-t { color: #666 !important; }
  .card-v, .card-s { color: #000 !important; }
  .g, .b { color: #1a7f37 !important; }
  .r { color: #cf222e !important; }
  .y { color: #9a6700 !important; }
  .sub, .m, .issue .m { color: #666 !important; }
  th { background: #f0f0f0 !important; color: #333 !important; border-color: #ccc !important; }
  td { border-color: #ddd !important; color: #000 !important; }
  .issue { background: #f8f8f8 !important; border-color: #ddd !important; }
  .risk { border-left-color: #cf222e !important; }
  .warn { border-left-color: #9a6700 !important; }
  .ok { border-left-color: #1a7f37 !important; }
  .bar { print-color-adjust: exact; -webkit-print-color-adjust: exact; }
  footer { color: #999 !important; border-color: #ddd !important; }
  footer a { color: #666 !important; }
  .no-print { display: none !important; }
  @page { margin: 1cm; }
}
"#;

pub(crate) const EXPORT_BUTTON: &str = r#"<div class="no-print" style="position:fixed;top:16px;right:16px;z-index:100">
<button onclick="window.print()" style="background:#238636;color:#fff;border:none;padding:8px 16px;border-radius:6px;font-size:13px;font-weight:600;cursor:pointer">Export PDF</button>
</div>"#;

/// A commit in the developer report.
pub(crate) struct DevCommit {
    pub short_sha: String,
    pub title: String,
    /// HH:MM
    pub time: String,
    pub files: Vec<DevFile>,
}

pub(crate) struct DevFile {
    pub path: String,
    pub additions: u64,
    pub deletions: u64,
    pub is_new: bool,
    pub lang: String,
}

/// Everything the developer report shows, gathered by `generate_dev_report`.
pub(crate) struct DevReportData<'a> {
    pub username: &'a str,
    pub display_name: &'a str,
    pub hours: u32,
    pub events: Vec<Value>,
    pub project_count: usize,
    pub total_additions: u64,
    pub total_deletions: u64,
    pub total_mr_merged: u64,
    /// (project path, commit)
    pub all_commits: Vec<(String, DevCommit)>,
    pub all_files: u64,
    /// Open MRs by the developer.
    pub mrs: Vec<Value>,
}

const DEV_REPORT_CSS: &str = r"*{margin:0;padding:0;box-sizing:border-box}
body{font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;background:#0f0f13;color:#e0e0e0;line-height:1.6}
.c{max-width:860px;margin:0 auto;padding:20px}
.hdr{background:linear-gradient(135deg,#1a1a2e 0%,#16213e 50%,#0f3460 100%);padding:28px;border-radius:14px;margin-bottom:18px;border:1px solid #1e2a3a}
.hdr h1{font-size:22px;color:#fff} .hdr .sub{color:#7a8ba5;font-size:12px;margin-top:2px}
.stats{display:flex;gap:14px;margin-top:16px;flex-wrap:wrap}
.stat{background:rgba(255,255,255,.04);border:1px solid #1e2a3a;border-radius:8px;padding:10px 14px;min-width:80px;text-align:center}
.stat b{font-size:20px;display:block;color:#fff} .stat small{font-size:9px;text-transform:uppercase;color:#5a6a7a;letter-spacing:.5px}
.card{background:#161620;border:1px solid #1e2030;border-radius:10px;padding:20px;margin-bottom:14px}
.card h2{font-size:13px;color:#8892a5;text-transform:uppercase;letter-spacing:.8px;border-bottom:1px solid #1e2030;padding-bottom:8px;margin-bottom:14px}
.commit{margin-bottom:16px;padding-bottom:14px;border-bottom:1px solid #1a1a2a}.commit:last-child{border:none;margin-bottom:0;padding-bottom:0}
.cm-head{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.sha{font-family:monospace;background:#1a1a2e;border:1px solid #252540;padding:2px 7px;border-radius:4px;font-size:11px;color:#64b5f6}
.cm-msg{font-weight:600;color:#e0e0e0;font-size:13px}.cm-time{font-size:11px;color:#555;margin-left:auto}
.badge{display:inline-block;padding:1px 7px;border-radius:3px;font-size:10px;font-weight:600}
.b-lang{background:#1a1a3e;color:#7c8cf5;border:1px solid #2a2a50}
.b-new{background:#0a2a1a;color:#4caf50;border:1px solid #1a4a2a}
.b-open{background:#0a2a1a;color:#4caf50;border:1px solid #1a4a2a}
.b-draft{background:#2a1a00;color:#ff9800;border:1px solid #4a3000}
.b-rc{background:#1a0a2a;color:#ab47bc;border:1px solid #2a1a4a}
.file{display:flex;align-items:center;gap:8px;padding:3px 0;font-size:12px}
.fp{font-family:monospace;color:#9aa0b0;font-size:11px}.add{color:#4caf50}.del{color:#ef5350}
.fs{font-family:monospace;font-size:11px}
.proj-tag{font-family:monospace;font-size:10px;color:#64b5f6;background:#0d1b2a;border:1px solid #1e2a3a;padding:1px 6px;border-radius:4px}
table{width:100%;border-collapse:collapse;font-size:12px}
th{text-align:left;padding:6px 10px;color:#5a6a7a;font-size:10px;text-transform:uppercase;letter-spacing:.5px;border-bottom:1px solid #1e2030}
td{padding:6px 10px;border-bottom:1px solid #151520}
.alert{background:#1a0a0a;border:1px solid #3a1a1a;border-radius:8px;padding:12px 16px;margin-top:12px;font-size:12px;color:#ef9a9a}.alert b{color:#ef5350}
.obs{border-radius:8px;padding:10px 16px;margin-bottom:8px;font-size:12px;border-left:4px solid}
.obs-green{background:#0a1a0a;border-left-color:#4caf50;color:#a5d6a7}
.obs-yellow{background:#1a1a0a;border-left-color:#ff9800;color:#ffe0b2}
.obs-red{background:#1a0a0a;border-left-color:#ef5350;color:#ef9a9a}
.foot{text-align:center;padding:24px;color:#3a3a4a;font-size:10px}
.foot a{color:#4a4a6a;text-decoration:none}
.grp-title{font-size:11px;color:#5a6a7a;text-transform:uppercase;letter-spacing:.5px;padding:8px 0 4px}
";

/// Everything `generate_project_report` gathers from the API, handed to the renderer.
///
/// The explicit contract between fetching and rendering: sixteen loose locals as a
/// function signature would be its own smell, and a struct keeps the renderer's
/// inputs nameable in a test.
pub(crate) struct ProjectReportData<'a> {
    pub project_name: &'a str,
    pub project_desc: &'a str,
    pub ref_param: &'a str,
    pub repo_size: u64,
    pub langs: Value,
    pub binary_files: Vec<String>,
    pub total_files: usize,
    pub contributors: Vec<Value>,
    pub recent_commits: Vec<Value>,
    pub conventional_pass: u32,
    pub ticket_pass: u32,
    pub length_pass: u32,
    pub failing_messages: Vec<(String, String, Vec<String>)>,
    pub commit_total: u32,
    pub total_source: usize,
    pub all_metrics: Vec<FileMetricsPub>,
}

const PROJECT_REPORT_CSS: &str = r"*{margin:0;padding:0;box-sizing:border-box}
body{font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,sans-serif;background:#0d1117;color:#c9d1d9;padding:32px;line-height:1.6}
h1{color:#58a6ff;margin-bottom:8px;font-size:24px}
h2{color:#58a6ff;margin:36px 0 16px;font-size:18px;border-bottom:1px solid #21262d;padding-bottom:8px}
.sub{color:#8b949e;margin-bottom:24px;font-size:14px}
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(180px,1fr));gap:14px;margin:16px 0}
.card{background:#161b22;border:1px solid #21262d;border-radius:8px;padding:18px}
.card-t{color:#8b949e;font-size:11px;text-transform:uppercase;letter-spacing:1px;margin-bottom:6px}
.card-v{font-size:28px;font-weight:700}
.card-s{color:#8b949e;font-size:12px;margin-top:4px}
.g{color:#3fb950}.r{color:#f85149}.y{color:#d29922}.b{color:#58a6ff}
table{width:100%;border-collapse:collapse;margin:12px 0}
th{background:#161b22;color:#8b949e;text-align:left;padding:10px 14px;font-size:11px;text-transform:uppercase;letter-spacing:.5px;border-bottom:2px solid #21262d}
td{padding:10px 14px;border-bottom:1px solid #21262d;font-size:14px}
.bar{height:8px;border-radius:4px;display:inline-block;vertical-align:middle;min-width:4px}
.issue{background:#161b22;border:1px solid #21262d;border-radius:6px;padding:14px 18px;margin:8px 0}
.issue b{font-weight:600}.issue .m{color:#8b949e;font-size:13px;margin-top:4px}
.risk{border-left:3px solid #f85149}.warn{border-left:3px solid #d29922}.ok{border-left:3px solid #3fb950}
footer{margin-top:48px;padding-top:16px;border-top:1px solid #21262d;color:#484f58;font-size:12px}
";

/// Commit-message checks over the report window.
struct CommitStats {
    total: u32,
    conventional: u32,
    ticket: u32,
    length: u32,
}

impl CommitStats {
    fn pct(&self, pass: u32) -> f64 {
        if self.total > 0 {
            pass as f64 / self.total as f64 * 100.0
        } else {
            0.0
        }
    }
}

#[cfg(test)]
mod tests;

mod fetch;
mod fetch2;
mod logic;
mod render;
pub use self::fetch::*;
pub use self::fetch2::*;
pub(crate) use self::logic::*;
pub(crate) use self::render::*;
