use crate::config::is_autostart_enabled;
use crate::notify::send_push;
use crate::obfuscate::mask_preview;
use crate::scheduler::AppState;
use crate::storage::{list_reports, load_report, reports_dir, save_report, SchedulerState};
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Local;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

/// Local AI Debug & Summary Bridge (`/api/bridge/*`, bound strictly to 127.0.0.1).
/// Allows local AI agents (Antigravity, Claude Code, Codex, scripts) to inspect live diagnostics,
/// read raw reports, write back locally generated AI summaries, and run debug actions safely
/// without ever exposing plaintext secrets.
pub fn bridge_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/bridge/info", get(bridge_info))
        .route("/api/bridge/debug", get(bridge_debug))
        .route("/api/bridge/logs", get(bridge_logs))
        .route("/api/bridge/reports", get(bridge_reports))
        .route("/api/bridge/reports/{id}/raw", get(bridge_report_raw))
        .route("/api/bridge/reports/{id}/summary", post(bridge_write_summary))
        .route("/api/bridge/action", post(bridge_action))
}

async fn bridge_info(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let port = state.config.read().await.port;
    let base = format!("http://127.0.0.1:{}", port);
    Json(json!({
        "name": "Hull City Watcher Local AI Bridge",
        "version": "1.0",
        "bind": "127.0.0.1 (localhost-only)",
        "base_url": base,
        "security_note": "Debug endpoints never return plaintext API keys or passwords; config.json on disk stores secrets obfuscated with obf:v1.",
        "endpoints": [
            { "method": "GET",  "path": "/api/bridge/info", "desc": "查看本机 AI 调接桥能力清单与接口说明" },
            { "method": "GET",  "path": "/api/bridge/debug", "desc": "获取完整运行诊断快照（脱敏配置、调度器状态、赛程缓存、最近日志）" },
            { "method": "GET",  "path": "/api/bridge/logs?limit=50", "desc": "读取内存环形调试日志" },
            { "method": "GET",  "path": "/api/bridge/reports", "desc": "列出所有本地报告的轻量索引（供本地 AI 挑选总结）" },
            { "method": "GET",  "path": "/api/bridge/reports/{id}/raw", "desc": "直接读取指定报告的原始 Markdown 文本" },
            { "method": "POST", "path": "/api/bridge/reports/{id}/summary", "desc": "本地 AI 写回总结：body={\"summary\":\"...\",\"model\":\"local-ai\",\"push\":false}" },
            { "method": "POST", "path": "/api/bridge/action", "desc": "执行调试动作：body={\"action\":\"refresh_schedule|fetch_daily|fetch_prematch|fetch_postmatch|reset_scheduler_state\",\"match_id\":null}" }
        ]
    }))
}

async fn bridge_debug(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let cfg = state.config.read().await.clone();
    let sched_state = state.sched_state.read().await.clone();
    let schedule = state.schedule_cache.read().await.clone();
    let logs: Vec<_> = state.debug_logs.read().await.iter().cloned().collect();
    let reports = list_reports(&state.base_dir);
    let uptime_secs = (Local::now() - state.started_at).num_seconds().max(0);

    let sanitized_config = json!({
        "port": cfg.port,
        "daily_time": cfg.daily_time,
        "daily_enabled": cfg.daily_enabled,
        "matchday_enabled": cfg.matchday_enabled,
        "prematch_start_minutes_before": cfg.prematch_start_minutes_before,
        "prematch_poll_interval_minutes": cfg.prematch_poll_interval_minutes,
        "postmatch_delay_minutes_after_ft": cfg.postmatch_delay_minutes_after_ft,
        "daily_auto_ai": cfg.daily_auto_ai,
        "postmatch_auto_ai": cfg.postmatch_auto_ai,
        "desktop_notify": cfg.desktop_notify,
        "push": {
            "enabled": cfg.push.enabled,
            "provider": cfg.push.provider,
            "cloudmail_base_url": cfg.push.cloudmail_base_url,
            "cloudmail_send_email": cfg.push.cloudmail_send_email,
            "cloudmail_recipients_configured": !cfg.push.cloudmail_recipients.trim().is_empty(),
            "cloudmail_api_key_masked": mask_preview(&cfg.push.cloudmail_api_key),
            "cloudmail_password_configured": !cfg.push.cloudmail_password.is_empty(),
            "webhook_url_configured": !cfg.push.webhook_url.trim().is_empty(),
            "token_configured": !cfg.push.token.trim().is_empty()
        },
        "openai": {
            "base_url": cfg.openai.base_url,
            "model": cfg.openai.model,
            "api_key_masked": mask_preview(&cfg.openai.api_key)
        }
    });

    Json(json!({
        "ok": true,
        "local_time": Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        "started_at": state.started_at.format("%Y-%m-%d %H:%M:%S").to_string(),
        "uptime_seconds": uptime_secs,
        "base_dir": state.base_dir.to_string_lossy(),
        "reports_dir": reports_dir(&state.base_dir).to_string_lossy(),
        "reports_count": reports.len(),
        "autostart": is_autostart_enabled(),
        "config": sanitized_config,
        "scheduler_state": sched_state,
        "schedule_cache": schedule,
        "recent_logs": logs.into_iter().rev().take(40).collect::<Vec<_>>()
    }))
}

#[derive(Deserialize)]
struct LogsQuery {
    limit: Option<usize>,
}

async fn bridge_logs(
    State(state): State<Arc<AppState>>,
    Query(q): Query<LogsQuery>,
) -> impl IntoResponse {
    let limit = q.limit.unwrap_or(50).min(150);
    let logs: Vec<_> = state
        .debug_logs
        .read()
        .await
        .iter()
        .rev()
        .take(limit)
        .cloned()
        .collect();
    Json(json!({ "ok": true, "count": logs.len(), "logs": logs }))
}

async fn bridge_reports(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let list: Vec<_> = list_reports(&state.base_dir)
        .into_iter()
        .map(|r| {
            json!({
                "id": r.id,
                "kind": r.kind,
                "title": r.title,
                "created_at": r.created_at,
                "match_id": r.match_id,
                "has_ai_summary": r.ai_summary.is_some(),
                "ai_model": r.ai_model,
                "pushed": r.pushed,
                "raw_chars": r.raw_markdown.chars().count(),
                "md_path": r.md_path
            })
        })
        .collect();
    Json(json!({ "ok": true, "count": list.len(), "reports": list }))
}

async fn bridge_report_raw(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match load_report(&state.base_dir, &id) {
        Ok(rec) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/markdown; charset=utf-8")],
            rec.raw_markdown,
        )
            .into_response(),
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct WriteSummaryReq {
    summary: String,
    model: Option<String>,
    #[serde(default)]
    push: bool,
}

async fn bridge_write_summary(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<WriteSummaryReq>,
) -> impl IntoResponse {
    let summary = body.summary.trim().to_string();
    if summary.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "summary 不能为空" })),
        );
    }

    let mut rec = match load_report(&state.base_dir, &id) {
        Ok(r) => r,
        Err(e) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": e.to_string() })),
            );
        }
    };

    let model_name = body
        .model
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| "local-ai-bridge".to_string());

    rec.ai_summary = Some(summary.clone());
    rec.ai_model = Some(model_name.clone());
    rec.ai_generated_at = Some(Local::now().format("%Y-%m-%d %H:%M:%S").to_string());

    let mut pushed = false;
    if body.push {
        let push_cfg = state.config.read().await.push.clone();
        let push_body = format!(
            "## 🤖 AI 中文总结 ({})\n\n{}\n\n---\n\n{}",
            model_name, summary, rec.raw_markdown
        );
        match send_push(&push_cfg, &rec.title, &push_body).await {
            Ok(p) => {
                pushed = p;
                if p {
                    rec.pushed = true;
                }
            }
            Err(e) => {
                state
                    .record_log("WARN", "bridge", format!("桥接写回后推送失败: {}", e))
                    .await;
            }
        }
    }

    if let Err(e) = save_report(&state.base_dir, &mut rec) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        );
    }

    state
        .record_log(
            "INFO",
            "bridge",
            format!("本地 AI ({}) 已写回报告 {} 总结 (push={})", model_name, rec.id, pushed),
        )
        .await;

    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "id": rec.id,
            "model": model_name,
            "pushed": pushed,
            "md_path": rec.md_path
        })),
    )
}

#[derive(Deserialize)]
struct BridgeActionReq {
    action: String,
    match_id: Option<String>,
}

async fn bridge_action(
    State(state): State<Arc<AppState>>,
    Json(req): Json<BridgeActionReq>,
) -> impl IntoResponse {
    state
        .record_log("INFO", "bridge", format!("收到本地 AI 调试动作: {}", req.action))
        .await;

    match req.action.as_str() {
        "refresh_schedule" => match state.refresh_schedule().await {
            Ok(sc) => (StatusCode::OK, Json(json!({ "ok": true, "schedule": sc }))),
            Err(e) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "ok": false, "error": e.to_string() })),
            ),
        },
        "fetch_daily" => match state.run_daily_news_manual().await {
            Ok(rec) => (
                StatusCode::OK,
                Json(json!({ "ok": true, "report_id": rec.id, "title": rec.title, "md_path": rec.md_path })),
            ),
            Err(e) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "ok": false, "error": e.to_string() })),
            ),
        },
        "fetch_prematch" => {
            let sc = match state.schedule_cache.read().await.clone() {
                Some(s) => s,
                None => match state.refresh_schedule().await {
                    Ok(s) => s,
                    Err(e) => {
                        return (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            Json(json!({ "ok": false, "error": e.to_string() })),
                        );
                    }
                },
            };
            let target = if let Some(mid) = req.match_id {
                sc.upcoming.into_iter().chain(sc.recent).find(|m| m.id == mid)
            } else {
                sc.upcoming.into_iter().next()
            };
            let Some(m) = target else {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "ok": false, "error": "未找到目标比赛" })),
                );
            };
            match state.run_prematch_manual(&m).await {
                Ok((rec, has_lineups)) => (
                    StatusCode::OK,
                    Json(json!({ "ok": true, "report_id": rec.id, "has_lineups": has_lineups, "md_path": rec.md_path })),
                ),
                Err(e) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "ok": false, "error": e.to_string() })),
                ),
            }
        }
        "fetch_postmatch" => {
            let sc = match state.schedule_cache.read().await.clone() {
                Some(s) => s,
                None => match state.refresh_schedule().await {
                    Ok(s) => s,
                    Err(e) => {
                        return (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            Json(json!({ "ok": false, "error": e.to_string() })),
                        );
                    }
                },
            };
            let target = if let Some(mid) = req.match_id {
                sc.recent.into_iter().chain(sc.upcoming).find(|m| m.id == mid)
            } else {
                sc.recent.into_iter().find(|m| m.completed)
            };
            let Some(m) = target else {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "ok": false, "error": "未找到已完场比赛" })),
                );
            };
            match state.run_postmatch_manual(&m).await {
                Ok(rec) => (
                    StatusCode::OK,
                    Json(json!({ "ok": true, "report_id": rec.id, "title": rec.title, "md_path": rec.md_path })),
                ),
                Err(e) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "ok": false, "error": e.to_string() })),
                ),
            }
        }
        "reset_scheduler_state" => {
            let fresh = SchedulerState::default();
            let _ = fresh.save(&state.base_dir);
            *state.sched_state.write().await = fresh;
            (
                StatusCode::OK,
                Json(json!({ "ok": true, "message": "调度器去重状态已重置" })),
            )
        }
        other => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": format!("不支持的调试动作: {}", other) })),
        ),
    }
}
