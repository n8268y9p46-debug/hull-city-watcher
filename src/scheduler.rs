use crate::ai::summarize_with_openai;
use crate::config::AppConfig;
use crate::fetcher::{
    build_daily_news_report, build_postmatch_report, build_prematch_report, fetch_schedule,
    MatchInfo, PrematchSnapshot, ScheduleOverview,
};
use crate::notify::{send_desktop_notification, send_push};
use crate::storage::{make_report_id, save_report, ReportRecord, SchedulerState};
use anyhow::Result;
use chrono::{DateTime, Local, Utc};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::RwLock;
use tracing::{error, info, warn};

const MAX_DEBUG_LOGS: usize = 150;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DebugLogEntry {
    pub timestamp: String,
    pub level: String,
    pub category: String,
    pub message: String,
}

pub struct AppState {
    pub base_dir: PathBuf,
    pub started_at: DateTime<Local>,
    pub config: RwLock<AppConfig>,
    pub sched_state: RwLock<SchedulerState>,
    pub schedule_cache: RwLock<Option<ScheduleOverview>>,
    pub debug_logs: RwLock<VecDeque<DebugLogEntry>>,
}

impl AppState {
    pub fn new(base_dir: PathBuf) -> Arc<Self> {
        let config = AppConfig::load(&base_dir);
        let sched_state = SchedulerState::load(&base_dir);
        let mut logs = VecDeque::with_capacity(MAX_DEBUG_LOGS);
        logs.push_back(DebugLogEntry {
            timestamp: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            level: "INFO".to_string(),
            category: "system".to_string(),
            message: format!("Hull City Watcher 启动，数据目录: {}", base_dir.display()),
        });
        Arc::new(Self {
            base_dir,
            started_at: Local::now(),
            config: RwLock::new(config),
            sched_state: RwLock::new(sched_state),
            schedule_cache: RwLock::new(None),
            debug_logs: RwLock::new(logs),
        })
    }

    pub async fn record_log(&self, level: &str, category: &str, message: impl Into<String>) {
        let mut logs = self.debug_logs.write().await;
        if logs.len() >= MAX_DEBUG_LOGS {
            logs.pop_front();
        }
        logs.push_back(DebugLogEntry {
            timestamp: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            level: level.to_string(),
            category: category.to_string(),
            message: message.into(),
        });
    }

    pub async fn refresh_schedule(&self) -> Result<ScheduleOverview> {
        let overview = fetch_schedule().await?;
        self.record_log(
            "INFO",
            "schedule",
            format!(
                "已刷新赛程：upcoming={} 场，recent={} 场",
                overview.upcoming.len(),
                overview.recent.len()
            ),
        )
        .await;
        *self.schedule_cache.write().await = Some(overview.clone());
        Ok(overview)
    }

    /// Manual daily news fetch: saves locally ONLY (no auto AI call, no auto email push).
    pub async fn run_daily_news_manual(&self) -> Result<ReportRecord> {
        let (title, raw_markdown) = build_daily_news_report().await?;
        self.persist_report("daily", None, title, raw_markdown, false, false, None)
            .await
    }

    /// Scheduled fixed-time daily news fetch: saves locally + pushes email (optional AI per config).
    pub async fn run_daily_news_scheduled(&self) -> Result<ReportRecord> {
        let cfg = self.config.read().await.clone();
        let (title, raw_markdown) = build_daily_news_report().await?;
        self.persist_report(
            "daily",
            None,
            title,
            raw_markdown,
            true,
            cfg.daily_auto_ai,
            None,
        )
        .await
    }

    /// Manual pre-match fetch: saves locally ONLY (no auto AI call, no auto email push).
    pub async fn run_prematch_manual(&self, match_info: &MatchInfo) -> Result<(ReportRecord, bool)> {
        let snap = build_prematch_report(match_info).await?;
        let has_lineups = snap.has_lineups;
        let rec = self
            .persist_report(
                "prematch",
                Some(match_info.id.clone()),
                snap.title,
                snap.markdown,
                false,
                false,
                None,
            )
            .await?;
        Ok((rec, has_lineups))
    }

    /// Scheduled pre-match fetch (T-60m initial OR 10m key-update): auto AI summary + auto email push!
    pub async fn save_and_push_prematch_auto(
        &self,
        match_info: &MatchInfo,
        snap: &PrematchSnapshot,
        update_reason: Option<&str>,
    ) -> Result<ReportRecord> {
        let (title, extra_prompt) = match update_reason {
            Some(reason) => (
                format!("[赛前关键更新] {}", snap.title),
                Some(format!(
                    "本次触发原因为【{}】。请重点提炼最新公布的首发/替补名单变化、临场伤停或官方关键动态，简明扼要输出中文快报。",
                    reason
                )),
            ),
            None => (
                snap.title.clone(),
                Some("这是开球前约 60 分钟的赛前自动汇总。请用中文重点整理：1）双方首发与替补名单（如已公布）；2）伤停与赛前发布会核心要点；3）官网/英超官网/官方社媒与媒体最新前瞻。".to_string()),
            ),
        };

        self.persist_report(
            "prematch",
            Some(match_info.id.clone()),
            title,
            snap.markdown.clone(),
            true,
            true,
            extra_prompt.as_deref(),
        )
        .await
    }

    /// Send a simple, lightweight kickoff alert (both teams + match kickoff info; no AI call).
    pub async fn send_kickoff_notice(&self, match_info: &MatchInfo) -> Result<()> {
        let cfg = self.config.read().await.clone();
        let title = format!("⚽ 比赛开始：{} vs {}", match_info.home_team, match_info.away_team);
        let venue = if match_info.venue.is_empty() {
            "未知"
        } else {
            &match_info.venue
        };
        let status_text = if match_info.status_detail.is_empty() {
            "比赛已正式开球"
        } else {
            &match_info.status_detail
        };
        let body = format!(
            "# ⚽ 比赛已开始！\n\n- **对阵双方**：**{}（主） vs {}（客）**\n- **赛事**：{}\n- **球场**：{}\n- **开球时间（本地）**：`{}`\n- **状态**：{}\n",
            match_info.home_team,
            match_info.away_team,
            match_info.competition,
            venue,
            match_info.kickoff_local,
            status_text
        );

        if let Err(e) = send_push(&cfg.push, &title, &body).await {
            warn!("开球提醒推送失败: {}", e);
        }
        if cfg.desktop_notify {
            send_desktop_notification(
                &title,
                &format!("{}（{}）已开球！", match_info.competition, venue),
            );
        }
        info!("已发送比赛开始提醒: {}", title);
        Ok(())
    }

    /// Manual post-match fetch: saves locally ONLY (no auto AI call, no auto email push).
    pub async fn run_postmatch_manual(&self, match_info: &MatchInfo) -> Result<ReportRecord> {
        let (title, raw_markdown) = build_postmatch_report(match_info).await?;
        self.persist_report(
            "postmatch",
            Some(match_info.id.clone()),
            title,
            raw_markdown,
            false,
            false,
            None,
        )
        .await
    }

    /// Scheduled post-match fetch (after FT delay): auto AI summary (if configured) + auto email push.
    pub async fn run_postmatch_scheduled(&self, match_info: &MatchInfo) -> Result<ReportRecord> {
        let cfg = self.config.read().await.clone();
        let (title, raw_markdown) = build_postmatch_report(match_info).await?;
        self.persist_report(
            "postmatch",
            Some(match_info.id.clone()),
            title,
            raw_markdown,
            true,
            cfg.postmatch_auto_ai,
            Some("请用中文重点总结本场比赛结果、关键进球与转折点、核心技术统计对比、主帅/媒体赛后评价亮点。"),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn persist_report(
        &self,
        kind: &str,
        match_id: Option<String>,
        title: String,
        raw_markdown: String,
        auto_push: bool,
        auto_ai: bool,
        ai_extra_instruction: Option<&str>,
    ) -> Result<ReportRecord> {
        let cfg = self.config.read().await.clone();

        // Optional automatic OpenAI summary (ONLY for scheduled auto_ai workflows, e.g. T-60m & 10m key updates)
        let mut ai_summary: Option<String> = None;
        let mut ai_model: Option<String> = None;
        let mut ai_generated_at: Option<String> = None;

        if auto_ai && !cfg.openai.api_key.trim().is_empty() {
            match summarize_with_openai(&cfg.openai, &title, &raw_markdown, ai_extra_instruction)
                .await
            {
                Ok(summary) => {
                    ai_summary = Some(summary);
                    ai_model = Some(cfg.openai.model.clone());
                    ai_generated_at = Some(Local::now().format("%Y-%m-%d %H:%M:%S").to_string());
                }
                Err(e) => {
                    warn!("自动调用 AI 总结失败（将降级发送原始汇总）: {}", e);
                }
            }
        }

        // Only push external email/webhook when auto_push == true (scheduled tasks)
        let pushed = if auto_push {
            let push_body = match &ai_summary {
                Some(summary) => format!(
                    "## 🤖 AI 中文总结\n\n{}\n\n---\n\n{}",
                    summary, raw_markdown
                ),
                None => raw_markdown.clone(),
            };
            match send_push(&cfg.push, &title, &push_body).await {
                Ok(p) => p,
                Err(e) => {
                    warn!("自动推送失败: {}", e);
                    false
                }
            }
        } else {
            false
        };

        let mut rec = ReportRecord {
            id: make_report_id(kind, match_id.as_deref()),
            kind: kind.to_string(),
            title: title.clone(),
            created_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            match_id,
            raw_markdown,
            ai_summary,
            ai_model,
            ai_generated_at,
            pushed,
            md_path: String::new(),
        };

        save_report(&self.base_dir, &mut rec)?;

        if auto_push && cfg.desktop_notify {
            let body = if rec.pushed {
                "已完成定时抓取并自动推送邮件，可在控制面板查看详情。"
            } else {
                "已完成定时抓取并保存到本地报告，可打开控制面板查看。"
            };
            send_desktop_notification(&title, body);
        }

        let msg = format!(
            "已生成报告: {} (auto_push={}, pushed={}, has_ai={})",
            rec.id,
            auto_push,
            rec.pushed,
            rec.ai_summary.is_some()
        );
        info!("{} -> {}", msg, rec.md_path);
        self.record_log("INFO", kind, msg).await;
        Ok(rec)
    }
}

/// Parse configured daily digest time like `"9:30"`, `"09:30"`, or `"21:30:00"`.
fn parse_daily_time(input: &str) -> Option<chrono::NaiveTime> {
    let trimmed = input.trim();
    chrono::NaiveTime::parse_from_str(trimmed, "%H:%M")
        .or_else(|_| chrono::NaiveTime::parse_from_str(trimmed, "%H:%M:%S"))
        .ok()
}

fn is_non_playing_status(status_name: &str) -> bool {
    matches!(
        status_name,
        "STATUS_POSTPONED" | "STATUS_CANCELED" | "STATUS_ABANDONED" | "STATUS_SUSPENDED"
    )
}

/// Start background scheduler loop (checks every 60s using system local time).
pub fn spawn_scheduler(state: Arc<AppState>) {
    tokio::spawn(async move {
        if let Err(e) = state.refresh_schedule().await {
            warn!("初始化拉取赛程失败: {}", e);
        }

        let mut tick_count: u64 = 0;
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            interval.tick().await;
            tick_count += 1;

            let cfg = state.config.read().await.clone();
            let now_local = Local::now();
            let today = now_local.format("%Y-%m-%d").to_string();
            let now_hm = now_local.format("%H:%M").to_string();

            // 1. Daily fixed-time digest (local time, pushes once per day)
            if cfg.daily_enabled {
                if let Some(target_time) = parse_daily_time(&cfg.daily_time) {
                    let already_done = {
                        let st = state.sched_state.read().await;
                        st.last_daily_date.as_deref() == Some(today.as_str())
                    };
                    if !already_done && now_local.time() >= target_time {
                        info!("触发每日固定时间赫尔城新闻汇总与自动推送 ({})", now_hm);
                        match state.run_daily_news_scheduled().await {
                            Ok(_) => {
                                let mut st = state.sched_state.write().await;
                                st.last_daily_date = Some(today.clone());
                                let _ = st.save(&state.base_dir);
                            }
                            Err(e) => error!("每日定时新闻抓取失败: {}", e),
                        }
                    }
                }
            }

            // 2. Matchday watcher
            if !cfg.matchday_enabled {
                continue;
            }

            let is_near_match = {
                let cache = state.schedule_cache.read().await;
                let now_utc = Utc::now();
                cache.as_ref().map_or(false, |sc| {
                    sc.upcoming.iter().chain(sc.recent.iter()).any(|m| {
                        let diff_mins = (m.kickoff_utc - now_utc).num_minutes();
                        (-240..=180).contains(&diff_mins)
                    })
                })
            };

            let should_refresh = (is_near_match && tick_count % 2 == 0) || tick_count % 15 == 0;
            if should_refresh {
                if let Err(e) = state.refresh_schedule().await {
                    warn!("定时刷新赛程失败: {}", e);
                }
            }

            let overview = match state.schedule_cache.read().await.clone() {
                Some(sc) => sc,
                None => continue,
            };

            let now_utc = Utc::now();
            let start_lead = cfg.prematch_start_minutes_before.max(10);
            let poll_interval = cfg.prematch_poll_interval_minutes.max(1);

            // 2A. Pre-match: T-60m initial fetch + auto AI summary + push,
            //     then every 10m until kickoff: re-fetch and ONLY auto AI summary + push if key updates exist!
            for m in &overview.upcoming {
                if is_non_playing_status(&m.status_name) {
                    continue;
                }
                let mins_to_ko = (m.kickoff_utc - now_utc).num_minutes();
                if mins_to_ko > start_lead || mins_to_ko < -5 {
                    continue;
                }

                let existing_track = {
                    let st = state.sched_state.read().await;
                    st.prematch_tracks.get(&m.id).cloned().unwrap_or_default()
                };

                if !existing_track.initial_sent {
                    info!(
                        "触发赛前 {} 分钟首次抓取 + 自动 AI 总结推送: {} ({})",
                        start_lead, m.short_name, m.id
                    );
                    match build_prematch_report(m).await {
                        Ok(snap) => {
                            if let Err(e) = state.save_and_push_prematch_auto(m, &snap, None).await {
                                error!("赛前首次汇总保存/推送失败: {}", e);
                            } else {
                                let mut st = state.sched_state.write().await;
                                let entry = st.prematch_tracks.entry(m.id.clone()).or_default();
                                entry.initial_sent = true;
                                entry.last_checked_at = Some(now_utc);
                                entry.last_lineup_sig = snap.lineup_sig;
                                for k in snap.key_titles {
                                    entry.known_key_titles.insert(k);
                                }
                                let _ = st.save(&state.base_dir);
                            }
                        }
                        Err(e) => error!("赛前首次抓取失败: {}", e),
                    }
                } else if mins_to_ko >= 0 {
                    let due = existing_track
                        .last_checked_at
                        .map_or(true, |last| (now_utc - last).num_minutes() >= poll_interval);
                    if !due {
                        continue;
                    }

                    // Mark check timestamp first to avoid rapid retries on transient errors
                    {
                        let mut st = state.sched_state.write().await;
                        let entry = st.prematch_tracks.entry(m.id.clone()).or_default();
                        entry.last_checked_at = Some(now_utc);
                        let _ = st.save(&state.base_dir);
                    }

                    info!(
                        "执行赛前每 {} 分钟关键更新巡检: {} (距开球 {} 分钟)",
                        poll_interval, m.short_name, mins_to_ko
                    );
                    match build_prematch_report(m).await {
                        Ok(snap) => {
                            let lineup_newly_released =
                                existing_track.last_lineup_sig.is_empty() && snap.has_lineups;
                            let lineup_changed = !existing_track.last_lineup_sig.is_empty()
                                && snap.has_lineups
                                && snap.lineup_sig != existing_track.last_lineup_sig;
                            let new_key_count = snap
                                .key_titles
                                .iter()
                                .filter(|k| !existing_track.known_key_titles.contains(*k))
                                .count();

                            let mut reasons = Vec::new();
                            if lineup_newly_released {
                                reasons.push("官方首发与替补名单刚公布".to_string());
                            } else if lineup_changed {
                                reasons.push("首发/替补名单发生临场变动".to_string());
                            }
                            if new_key_count > 0 {
                                reasons.push(format!("新增 {} 条赛前官方/伤停关键动态", new_key_count));
                            }

                            if reasons.is_empty() {
                                info!("赛前巡检无关键更新，跳过 AI 总结与邮件推送 ({})", m.short_name);
                            } else {
                                let reason_str = reasons.join("；");
                                info!("检测到赛前关键更新 [{}]，自动调用 AI 总结并推送邮件", reason_str);
                                match state
                                    .save_and_push_prematch_auto(m, &snap, Some(&reason_str))
                                    .await
                                {
                                    Ok(_) => {
                                        let mut st = state.sched_state.write().await;
                                        let entry =
                                            st.prematch_tracks.entry(m.id.clone()).or_default();
                                        if snap.has_lineups {
                                            entry.last_lineup_sig = snap.lineup_sig;
                                        }
                                        for k in snap.key_titles {
                                            entry.known_key_titles.insert(k);
                                        }
                                        entry.update_count += 1;
                                        let _ = st.save(&state.base_dir);
                                    }
                                    Err(e) => error!("赛前关键更新推送失败: {}", e),
                                }
                            }
                        }
                        Err(e) => warn!("赛前巡检抓取失败: {}", e),
                    }
                }
            }

            // 2A-bis. Match Kickoff simple notification (both teams + kickoff info, once per match, no AI)
            for m in overview.upcoming.iter().chain(overview.recent.iter()) {
                if m.completed || is_non_playing_status(&m.status_name) {
                    continue;
                }
                let already_kicked = state
                    .sched_state
                    .read()
                    .await
                    .fired_kickoff
                    .contains(&m.id);
                if already_kicked {
                    continue;
                }
                let mins_since_ko = (now_utc - m.kickoff_utc).num_minutes();
                let is_live = m.status_name == "STATUS_IN_PROGRESS"
                    || m.status_name == "STATUS_FIRST_HALF"
                    || m.status_name == "STATUS_KICKOFF";
                let kickoff_now = (is_live && (-5..=25).contains(&mins_since_ko))
                    || (0..=15).contains(&mins_since_ko);

                if kickoff_now {
                    info!("检测到比赛开始，发送简短开球提醒: {} ({})", m.short_name, m.id);
                    if let Err(e) = state.send_kickoff_notice(m).await {
                        error!("发送开球提醒失败: {}", e);
                    } else {
                        let mut st = state.sched_state.write().await;
                        st.fired_kickoff.insert(m.id.clone());
                        let _ = st.save(&state.base_dir);
                    }
                }
            }

            // 2B. Post-match: once per match after FT delay
            for m in &overview.recent {
                if !m.completed {
                    continue;
                }
                let hours_since_ko = (now_utc - m.kickoff_utc).num_hours();
                if !(1..=12).contains(&hours_since_ko) {
                    continue;
                }

                let already_fired = state
                    .sched_state
                    .read()
                    .await
                    .fired_postmatch
                    .contains(&m.id);
                if already_fired {
                    continue;
                }

                let ready = {
                    let mut st = state.sched_state.write().await;
                    let (ft_at, inserted) = match st.ft_detected_at.get(&m.id).copied() {
                        Some(t) => (t, false),
                        None => {
                            st.ft_detected_at.insert(m.id.clone(), now_utc);
                            (now_utc, true)
                        }
                    };
                    if inserted {
                        let _ = st.save(&state.base_dir);
                    }
                    (now_utc - ft_at).num_minutes() >= cfg.postmatch_delay_minutes_after_ft
                };

                if ready {
                    info!("触发赛后定时汇总与自动推送: {} ({})", m.short_name, m.id);
                    match state.run_postmatch_scheduled(m).await {
                        Ok(_) => {
                            let mut st = state.sched_state.write().await;
                            st.fired_postmatch.insert(m.id.clone());
                            let _ = st.save(&state.base_dir);
                        }
                        Err(e) => error!("赛后汇总抓取失败: {}", e),
                    }
                }
            }
        }
    });
}
