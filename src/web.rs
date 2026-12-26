use crate::ai::{summarize_with_openai, test_openai_connection};
use crate::config::{is_autostart_enabled, set_autostart, AppConfig};
use crate::notify::{send_desktop_notification, send_push};
use crate::scheduler::AppState;
use crate::storage::{delete_report, list_reports, load_report, reports_dir, save_report};
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Local;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

const UI_HTML: &str = include_str!("ui.html");
const LOGO_PNG: &[u8] = include_bytes!("../assets/icon.png");

pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(index_page))
        .route("/logo.png", get(logo_png))
        .route("/api/status", get(api_status))
        .route("/api/schedule/refresh", post(api_refresh_schedule))
        .route("/api/config", get(api_get_config).post(api_save_config))
        .route("/api/reports", get(api_list_reports))
        .route(
            "/api/reports/{id}",
            get(api_get_report).delete(api_delete_report),
        )
        .route("/api/reports/{id}/summarize", post(api_summarize_report))
        .route("/api/reports/{id}/push", post(api_push_report))
        .route("/api/trigger/daily", post(api_trigger_daily))
        .route("/api/trigger/prematch", post(api_trigger_prematch))
        .route("/api/trigger/postmatch", post(api_trigger_postmatch))
        .route("/api/ocr/lineup", post(api_ocr_lineup))
        .route("/api/test/push", post(api_test_push))
        .route("/api/test/openai", post(api_test_openai))
        .route("/api/open-reports-dir", post(api_open_reports_dir))
        .route("/api/autostart", post(api_set_autostart))
        .merge(crate::bridge::bridge_routes())
        .with_state(state)
}

async fn index_page() -> Html<&'static str> {
    Html(UI_HTML)
}

async fn logo_png() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "image/png")], LOGO_PNG)
}

async fn api_status(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let cfg = state.config.read().await.clone();
    let schedule = state.schedule_cache.read().await.clone();
    let sched_state = state.sched_state.read().await.clone();
    let reports_path = reports_dir(&state.base_dir).to_string_lossy().to_string();

    Json(json!({
        "local_time": Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        "timezone_offset": Local::now().format("%:z").to_string(),
        "port": cfg.port,
        "daily_time": cfg.daily_time,
        "daily_enabled": cfg.daily_enabled,
        "matchday_enabled": cfg.matchday_enabled,
        "autostart": is_autostart_enabled(),
        "reports_dir": reports_path,
        "last_daily_date": sched_state.last_daily_date,
        "schedule": schedule
    }))
}

async fn api_refresh_schedule(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match state.refresh_schedule().await {
        Ok(sc) => (StatusCode::OK, Json(json!({ "ok": true, "schedule": sc }))),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn api_get_config(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let cfg = state.config.read().await.redacted_for_api();
    Json(cfg)
}

async fn api_save_config(
    State(state): State<Arc<AppState>>,
    Json(mut new_cfg): Json<AppConfig>,
) -> impl IntoResponse {
    {
        let existing = state.config.read().await;
        new_cfg.merge_masked_secrets(&existing);
    }
    if let Err(e) = new_cfg.save(&state.base_dir) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        );
    }
    let redacted = new_cfg.redacted_for_api();
    *state.config.write().await = new_cfg;
    (StatusCode::OK, Json(json!({ "ok": true, "config": redacted })))
}

async fn api_list_reports(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let reports = list_reports(&state.base_dir);
    Json(reports)
}

async fn api_get_report(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match load_report(&state.base_dir, &id) {
        Ok(rec) => (StatusCode::OK, Json(json!({ "ok": true, "report": rec }))),
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn api_delete_report(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match delete_report(&state.base_dir, &id) {
        Ok(_) => (StatusCode::OK, Json(json!({ "ok": true }))),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

#[derive(Deserialize)]
struct SummarizeReq {
    extra_instruction: Option<String>,
}

/// Manual-only AI summarization endpoint
async fn api_summarize_report(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<SummarizeReq>,
) -> impl IntoResponse {
    let mut rec = match load_report(&state.base_dir, &id) {
        Ok(r) => r,
        Err(e) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": e.to_string() })),
            );
        }
    };

    let openai_cfg = state.config.read().await.openai.clone();
    match summarize_with_openai(
        &openai_cfg,
        &rec.title,
        &rec.raw_markdown,
        body.extra_instruction.as_deref(),
    )
    .await
    {
        Ok(summary) => {
            rec.ai_summary = Some(summary);
            rec.ai_model = Some(openai_cfg.model.clone());
            rec.ai_generated_at = Some(Local::now().format("%Y-%m-%d %H:%M:%S").to_string());
            if let Err(e) = save_report(&state.base_dir, &mut rec) {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "ok": false, "error": e.to_string() })),
                );
            }
            (StatusCode::OK, Json(json!({ "ok": true, "report": rec })))
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn api_trigger_daily(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match state.run_daily_news_manual().await {
        Ok(rec) => (StatusCode::OK, Json(json!({ "ok": true, "report": rec }))),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

#[derive(Deserialize, Default)]
struct MatchTriggerReq {
    match_id: Option<String>,
}

async fn api_trigger_prematch(
    State(state): State<Arc<AppState>>,
    body: Option<Json<MatchTriggerReq>>,
) -> impl IntoResponse {
    let req_id = body.and_then(|b| b.0.match_id);
    let schedule = match state.schedule_cache.read().await.clone() {
        Some(sc) => sc,
        None => match state.refresh_schedule().await {
            Ok(sc) => sc,
            Err(e) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "ok": false, "error": e.to_string() })),
                );
            }
        },
    };

    let target = if let Some(mid) = req_id {
        schedule
            .upcoming
            .iter()
            .chain(schedule.recent.iter())
            .find(|m| m.id == mid)
            .cloned()
    } else {
        schedule.upcoming.first().cloned()
    };

    let Some(match_info) = target else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": "未找到即将进行的赫尔城比赛" })),
        );
    };

    match state.run_prematch_manual(&match_info).await {
        Ok((rec, has_lineups)) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "report": rec, "has_lineups": has_lineups })),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn api_trigger_postmatch(
    State(state): State<Arc<AppState>>,
    body: Option<Json<MatchTriggerReq>>,
) -> impl IntoResponse {
    let req_id = body.and_then(|b| b.0.match_id);
    let schedule = match state.schedule_cache.read().await.clone() {
        Some(sc) => sc,
        None => match state.refresh_schedule().await {
            Ok(sc) => sc,
            Err(e) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "ok": false, "error": e.to_string() })),
                );
            }
        },
    };

    let target = if let Some(mid) = req_id {
        schedule
            .recent
            .iter()
            .chain(schedule.upcoming.iter())
            .find(|m| m.id == mid)
            .cloned()
    } else {
        schedule
            .recent
            .iter()
            .find(|m| m.completed)
            .cloned()
            .or_else(|| schedule.recent.first().cloned())
    };

    let Some(match_info) = target else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": "未找到已完场的赫尔城比赛" })),
        );
    };

    match state.run_postmatch_manual(&match_info).await {
        Ok(rec) => (StatusCode::OK, Json(json!({ "ok": true, "report": rec }))),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

/// Manually push/email an existing report (including its AI summary if already generated)
async fn api_push_report(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let mut rec = match load_report(&state.base_dir, &id) {
        Ok(r) => r,
        Err(e) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": e.to_string() })),
            );
        }
    };

    let mut content = rec.raw_markdown.clone();
    if let Some(summary) = &rec.ai_summary {
        content = format!(
            "## 🤖 AI 中文总结\n\n{}\n\n---\n\n{}",
            summary, rec.raw_markdown
        );
    }

    let push_cfg = state.config.read().await.push.clone();
    match send_push(&push_cfg, &rec.title, &content).await {
        Ok(true) => {
            rec.pushed = true;
            let _ = save_report(&state.base_dir, &mut rec);
            (
                StatusCode::OK,
                Json(json!({ "ok": true, "report": rec, "message": "报告已通过推送/邮件发送成功！" })),
            )
        }
        Ok(false) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "外部推送未启用，请先在“设置”中勾选“启用外部消息推送”并配置好收件人" })),
        ),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn api_test_push(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let cfg = state.config.read().await.clone();
    if cfg.desktop_notify {
        send_desktop_notification("Hull City Watcher 测试通知", "本地桌面弹窗通知工作正常！");
    }
    match send_push(
        &cfg.push,
        "Hull City Watcher 推送测试",
        &format!(
            "这是一条来自 Hull City Watcher 的测试推送。\n本地时间：{}",
            Local::now().format("%Y-%m-%d %H:%M:%S")
        ),
    )
    .await
    {
        Ok(pushed) => (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "pushed": pushed,
                "message": if pushed { "桌面通知与外部推送均已发送成功" } else { "已发送桌面通知（外部推送未启用）" }
            })),
        ),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn api_test_openai(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let openai_cfg = state.config.read().await.openai.clone();
    match test_openai_connection(&openai_cfg).await {
        Ok(reply) => (StatusCode::OK, Json(json!({ "ok": true, "reply": reply }))),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

#[derive(Deserialize)]
struct OcrLineupReq {
    image_base64: Option<String>,
    image_url: Option<String>,
    #[serde(default)]
    save_as_report: bool,
}

fn decode_b64_std(input: &str) -> Option<Vec<u8>> {
    let cleaned: String = input
        .split(',')
        .last()
        .unwrap_or(input)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let mut vals = Vec::with_capacity(cleaned.len());
    for ch in cleaned.bytes() {
        let v = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => continue,
            _ => return None,
        };
        vals.push(v);
    }
    let mut out = Vec::with_capacity(vals.len() * 3 / 4);
    let mut i = 0;
    while i + 1 < vals.len() {
        let v0 = vals[i] as u32;
        let v1 = vals[i + 1] as u32;
        out.push(((v0 << 2) | (v1 >> 4)) as u8);
        if i + 2 < vals.len() {
            let v2 = vals[i + 2] as u32;
            out.push((((v1 & 0x0f) << 4) | (v2 >> 2)) as u8);
            if i + 3 < vals.len() {
                let v3 = vals[i + 3] as u32;
                out.push((((v2 & 0x03) << 6) | v3) as u8);
            }
        }
        i += 4;
    }
    Some(out)
}

async fn api_ocr_lineup(
    State(state): State<Arc<AppState>>,
    Json(req): Json<OcrLineupReq>,
) -> impl IntoResponse {
    let squad = crate::ocr::fetch_hull_squad().await;
    let ocr_res = if let Some(b64) = req.image_base64.filter(|s| !s.trim().is_empty()) {
        let Some(bytes) = decode_b64_std(&b64) else {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": "无效的 Base64 图片数据" })),
            );
        };
        if bytes.len() > crate::ocr::MAX_OCR_IMAGE_BYTES {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": "图片体积超过 10 MB 上限" })),
            );
        }
        crate::ocr::ocr_lineup_from_bytes_async(bytes, squad, None).await
    } else if let Some(url) = req.image_url.filter(|s| !s.trim().is_empty()) {
        crate::ocr::ocr_lineup_from_url(url.trim(), &squad).await
    } else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "请上传首发图片或输入图片 URL" })),
        );
    };

    match ocr_res {
        Ok(res) => {
            let mut saved_report = None;
            if req.save_as_report && !res.markdown.is_empty() {
                let title = format!(
                    "官方首发图本地 OCR 识别 ({})",
                    Local::now().format("%Y-%m-%d %H:%M")
                );
                let mut rec = crate::storage::ReportRecord {
                    id: crate::storage::make_report_id("prematch", Some("ocr")),
                    kind: "prematch".to_string(),
                    title: title.clone(),
                    created_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
                    match_id: None,
                    raw_markdown: format!("# {}\n\n{}", title, res.markdown),
                    ai_summary: None,
                    ai_model: None,
                    ai_generated_at: None,
                    pushed: false,
                    md_path: String::new(),
                };
                if save_report(&state.base_dir, &mut rec).is_ok() {
                    saved_report = Some(rec);
                }
            }
            (
                StatusCode::OK,
                Json(json!({ "ok": true, "ocr": res, "report": saved_report })),
            )
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn api_open_reports_dir(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let dir = reports_dir(&state.base_dir);
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer").arg(&dir).spawn();
    }
    Json(json!({ "ok": true, "path": dir.to_string_lossy() }))
}

#[derive(Deserialize)]
struct AutostartReq {
    enable: bool,
}

async fn api_set_autostart(Json(body): Json<AutostartReq>) -> impl IntoResponse {
    match set_autostart(body.enable) {
        Ok(_) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "autostart": is_autostart_enabled() })),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}
