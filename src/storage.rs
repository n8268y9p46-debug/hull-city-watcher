use anyhow::Result;
use chrono::{DateTime, Local, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportRecord {
    pub id: String,
    /// "daily" | "prematch" | "postmatch"
    pub kind: String,
    pub title: String,
    pub created_at: String,
    pub match_id: Option<String>,
    pub raw_markdown: String,
    pub ai_summary: Option<String>,
    pub ai_model: Option<String>,
    pub ai_generated_at: Option<String>,
    pub pushed: bool,
    pub md_path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PrematchTrack {
    pub initial_sent: bool,
    pub last_checked_at: Option<DateTime<Utc>>,
    pub last_lineup_sig: String,
    pub known_key_titles: HashSet<String>,
    pub update_count: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SchedulerState {
    pub last_daily_date: Option<String>,
    pub prematch_tracks: HashMap<String, PrematchTrack>,
    pub fired_kickoff: HashSet<String>,
    pub fired_postmatch: HashSet<String>,
    pub ft_detected_at: HashMap<String, DateTime<Utc>>,
}

pub fn reports_dir(base_dir: &Path) -> PathBuf {
    let dir = base_dir.join("reports");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn state_path(base_dir: &Path) -> PathBuf {
    base_dir.join("state.json")
}

impl SchedulerState {
    pub fn load(base_dir: &Path) -> Self {
        let p = state_path(base_dir);
        if let Ok(text) = std::fs::read_to_string(p) {
            if let Ok(st) = serde_json::from_str::<SchedulerState>(&text) {
                return st;
            }
        }
        Self::default()
    }

    pub fn save(&self, base_dir: &Path) -> Result<()> {
        let p = state_path(base_dir);
        std::fs::write(p, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }
}

pub fn save_report(base_dir: &Path, report: &mut ReportRecord) -> Result<()> {
    let dir = reports_dir(base_dir);
    let md_file = dir.join(format!("{}.md", report.id));
    let json_file = dir.join(format!("{}.json", report.id));
    report.md_path = md_file.to_string_lossy().to_string();

    let mut full_md = report.raw_markdown.clone();
    if let Some(summary) = &report.ai_summary {
        full_md.push_str("\n\n---\n\n## 🤖 AI 中文总结");
        if let Some(model) = &report.ai_model {
            full_md.push_str(&format!(" (`{}`)", model));
        }
        if let Some(ts) = &report.ai_generated_at {
            full_md.push_str(&format!(" — {}", ts));
        }
        full_md.push_str("\n\n");
        full_md.push_str(summary);
        full_md.push('\n');
    }

    std::fs::write(&md_file, full_md)?;
    std::fs::write(&json_file, serde_json::to_string_pretty(report)?)?;
    Ok(())
}

pub fn load_report(base_dir: &Path, id: &str) -> Result<ReportRecord> {
    let safe_id = sanitize_id(id);
    let json_file = reports_dir(base_dir).join(format!("{}.json", safe_id));
    let text = std::fs::read_to_string(json_file)?;
    Ok(serde_json::from_str(&text)?)
}

pub fn list_reports(base_dir: &Path) -> Vec<ReportRecord> {
    let dir = reports_dir(base_dir);
    let mut items = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    if let Ok(rec) = serde_json::from_str::<ReportRecord>(&text) {
                        items.push(rec);
                    }
                }
            }
        }
    }
    items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    items
}

pub fn delete_report(base_dir: &Path, id: &str) -> Result<()> {
    let safe_id = sanitize_id(id);
    let dir = reports_dir(base_dir);
    let _ = std::fs::remove_file(dir.join(format!("{}.json", safe_id)));
    let _ = std::fs::remove_file(dir.join(format!("{}.md", safe_id)));
    Ok(())
}

pub fn make_report_id(kind: &str, suffix: Option<&str>) -> String {
    let now = Local::now();
    let ts = now.format("%Y-%m-%d_%H%M%S");
    match suffix {
        Some(s) if !s.is_empty() => format!("{}_{}_{}", ts, kind, sanitize_id(s)),
        _ => format!("{}_{}", ts, kind),
    }
}

pub fn sanitize_id(input: &str) -> String {
    input
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect()
}
