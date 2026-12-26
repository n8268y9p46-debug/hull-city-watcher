use crate::config::OpenAiConfig;
use anyhow::{Context, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: Vec<ChatMessage<'a>>,
    temperature: f32,
}

#[derive(Serialize)]
struct ChatMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatChoiceMessage,
}

#[derive(Deserialize)]
struct ChatChoiceMessage {
    content: Option<String>,
}

fn build_endpoint(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        return trimmed.to_string();
    }
    if let Ok(parsed) = reqwest::Url::parse(trimmed) {
        let path = parsed.path().trim_end_matches('/');
        if path.is_empty() {
            return format!("{}/v1/chat/completions", trimmed);
        }
        return format!("{}/chat/completions", trimmed);
    }
    if trimmed.ends_with("/v1") {
        format!("{}/chat/completions", trimmed)
    } else {
        format!("{}/v1/chat/completions", trimmed)
    }
}

#[cfg(test)]
mod tests {
    use super::build_endpoint;

    #[test]
    fn build_endpoint_handles_bare_root_and_paths() {
        assert_eq!(
            build_endpoint("https://api.openai.com"),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            build_endpoint("https://api.openai.com/"),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            build_endpoint("https://api.openai.com/v1"),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            build_endpoint("https://api.openai.com/v1/chat/completions"),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            build_endpoint("https://example.com/api/v2"),
            "https://example.com/api/v2/chat/completions"
        );
    }
}

/// On-demand OpenAI Chat Completions summarization (ONLY called when user clicks manually).
pub async fn summarize_with_openai(
    cfg: &OpenAiConfig,
    report_title: &str,
    raw_markdown: &str,
    extra_instruction: Option<&str>,
) -> Result<String> {
    if cfg.api_key.trim().is_empty() {
        anyhow::bail!("尚未配置 OpenAI API Key，请在“设置”中填入后重试。");
    }
    if cfg.base_url.trim().is_empty() {
        anyhow::bail!("尚未配置 OpenAI Base URL。");
    }
    if cfg.model.trim().is_empty() {
        anyhow::bail!("尚未配置模型名称（Model）。");
    }

    let endpoint = build_endpoint(&cfg.base_url);
    let mut user_content = format!(
        "请基于以下赫尔城（Hull City）原始采集资料，生成一份条理清晰、重点突出的中文简报。\n\n标题：{}\n\n原始资料：\n{}",
        report_title, raw_markdown
    );
    if let Some(extra) = extra_instruction {
        let extra = extra.trim();
        if !extra.is_empty() {
            user_content.push_str(&format!("\n\n补充要求：{}", extra));
        }
    }

    // Prevent overly massive payloads while keeping plenty of context
    let user_content_trimmed: String = user_content.chars().take(24_000).collect();

    let payload = ChatRequest {
        model: cfg.model.trim(),
        messages: vec![
            ChatMessage {
                role: "system",
                content: cfg.system_prompt.trim(),
            },
            ChatMessage {
                role: "user",
                content: &user_content_trimmed,
            },
        ],
        temperature: 0.3,
    };

    let client = Client::builder().timeout(Duration::from_secs(90)).build()?;
    let resp = client
        .post(&endpoint)
        .bearer_auth(cfg.api_key.trim())
        .json(&payload)
        .send()
        .await
        .with_context(|| format!("请求 OpenAI 接口失败: {}", endpoint))?;

    let status = resp.status();
    let body = resp.text().await?;
    if !status.is_success() {
        anyhow::bail!("OpenAI 接口返回错误 ({}): {}", status, body);
    }

    let parsed: ChatResponse = serde_json::from_str(&body)
        .with_context(|| format!("解析 OpenAI 响应失败: {}", body))?;
    let content = parsed
        .choices
        .into_iter()
        .next()
        .and_then(|c| c.message.content)
        .unwrap_or_default()
        .trim()
        .to_string();

    if content.is_empty() {
        anyhow::bail!("OpenAI 返回了空内容");
    }
    Ok(content)
}

pub async fn test_openai_connection(cfg: &OpenAiConfig) -> Result<String> {
    summarize_with_openai(
        cfg,
        "连接测试",
        "Hull City AFC connection test.",
        Some("请仅回复一句话确认接口连接成功。"),
    )
    .await
}
