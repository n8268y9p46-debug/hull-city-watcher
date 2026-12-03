use crate::config::PushConfig;
use anyhow::{Context, Result};
use chrono::Local;
use reqwest::Client;
use serde_json::{json, Value};
use std::time::Duration;

/// Send a native Windows desktop toast notification without flashing a console window.
pub fn send_desktop_notification(title: &str, body: &str) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        let safe_title = escape_xml(title);
        let safe_body = escape_xml(&body.chars().take(180).collect::<String>());
        let ps_script = format!(
            r#"[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
$xml = New-Object Windows.Data.Xml.Dom.XmlDocument
$xml.LoadXml('<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual></toast>')
$toast = [Windows.UI.Notifications.ToastNotification]::new($xml)
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('Hull City Watcher').Show($toast)"#,
            safe_title, safe_body
        );

        let _ = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                &ps_script,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (title, body);
    }
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Push notification to configured external channel (WeCom, Feishu, DingTalk, PushPlus, ServerChan, Telegram, or Custom Webhook).
pub async fn send_push(cfg: &PushConfig, title: &str, markdown: &str) -> Result<bool> {
    if !cfg.enabled || cfg.provider == "none" || cfg.provider.trim().is_empty() {
        return Ok(false);
    }

    let client = Client::builder().timeout(Duration::from_secs(20)).build()?;
    let excerpt: String = markdown.chars().take(3500).collect();

    match cfg.provider.as_str() {
        "cloudmail" => {
            send_cloudmail(&client, cfg, title, markdown).await?;
        }
        "wecom" => {
            if cfg.webhook_url.trim().is_empty() {
                anyhow::bail!("企业微信 Webhook URL 未配置");
            }
            let resp = client
                .post(cfg.webhook_url.trim())
                .json(&json!({
                    "msgtype": "markdown",
                    "markdown": { "content": format!("### {}\n{}", title, excerpt) }
                }))
                .send()
                .await
                .context("企业微信推送请求失败")?;
            if !resp.status().is_success() {
                anyhow::bail!("企业微信推送返回 {}", resp.status());
            }
        }
        "feishu" => {
            if cfg.webhook_url.trim().is_empty() {
                anyhow::bail!("飞书 Webhook URL 未配置");
            }
            let resp = client
                .post(cfg.webhook_url.trim())
                .json(&json!({
                    "msg_type": "text",
                    "content": { "text": format!("{}\n\n{}", title, excerpt) }
                }))
                .send()
                .await
                .context("飞书推送请求失败")?;
            if !resp.status().is_success() {
                anyhow::bail!("飞书推送返回 {}", resp.status());
            }
        }
        "dingtalk" => {
            if cfg.webhook_url.trim().is_empty() {
                anyhow::bail!("钉钉 Webhook URL 未配置");
            }
            let resp = client
                .post(cfg.webhook_url.trim())
                .json(&json!({
                    "msgtype": "markdown",
                    "markdown": {
                        "title": title,
                        "text": format!("### {}\n\n{}", title, excerpt)
                    }
                }))
                .send()
                .await
                .context("钉钉推送请求失败")?;
            if !resp.status().is_success() {
                anyhow::bail!("钉钉推送返回 {}", resp.status());
            }
        }
        "pushplus" => {
            if cfg.token.trim().is_empty() {
                anyhow::bail!("PushPlus Token 未配置");
            }
            let resp = client
                .post("https://www.pushplus.plus/send")
                .json(&json!({
                    "token": cfg.token.trim(),
                    "title": title,
                    "content": excerpt,
                    "template": "markdown"
                }))
                .send()
                .await
                .context("PushPlus 推送请求失败")?;
            if !resp.status().is_success() {
                anyhow::bail!("PushPlus 推送返回 {}", resp.status());
            }
        }
        "serverchan" => {
            if cfg.token.trim().is_empty() {
                anyhow::bail!("Server酱 SendKey 未配置");
            }
            let url = format!("https://sctapi.ftqq.com/{}.send", cfg.token.trim());
            let resp = client
                .post(&url)
                .form(&[("title", title), ("desp", excerpt.as_str())])
                .send()
                .await
                .context("Server酱推送请求失败")?;
            if !resp.status().is_success() {
                anyhow::bail!("Server酱推送返回 {}", resp.status());
            }
        }
        "telegram" => {
            if cfg.token.trim().is_empty() || cfg.chat_id.trim().is_empty() {
                anyhow::bail!("Telegram Bot Token 或 Chat ID 未配置");
            }
            let url = format!(
                "https://api.telegram.org/bot{}/sendMessage",
                cfg.token.trim()
            );
            let resp = client
                .post(&url)
                .json(&json!({
                    "chat_id": cfg.chat_id.trim(),
                    "text": format!("{}\n\n{}", title, excerpt)
                }))
                .send()
                .await
                .context("Telegram 推送请求失败")?;
            if !resp.status().is_success() {
                anyhow::bail!("Telegram 推送返回 {}", resp.status());
            }
        }
        "webhook" => {
            if cfg.webhook_url.trim().is_empty() {
                anyhow::bail!("自定义 Webhook URL 未配置");
            }
            let resp = client
                .post(cfg.webhook_url.trim())
                .json(&json!({
                    "title": title,
                    "content": excerpt,
                    "timestamp": Local::now().to_rfc3339()
                }))
                .send()
                .await
                .context("自定义 Webhook 推送请求失败")?;
            if !resp.status().is_success() {
                anyhow::bail!("自定义 Webhook 返回 {}", resp.status());
            }
        }
        other => anyhow::bail!("不支持的推送渠道: {}", other),
    }

    Ok(true)
}

/// Automatically authenticate with Cloud Mail (https://mail.hullcity.org.uk) and send an HTML+Text email
/// via `news@hullcity.org.uk` (or configured sender) to user-configured recipient(s).
async fn send_cloudmail(
    client: &Client,
    cfg: &PushConfig,
    title: &str,
    markdown: &str,
) -> Result<()> {
    let base = cfg.cloudmail_base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        anyhow::bail!("Cloud Mail 服务地址未配置");
    }

    let recipients: Vec<String> = cfg
        .cloudmail_recipients
        .split(|c| c == ',' || c == ';' || c == '\n' || c == '\r' || c == ' ')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s.contains('@'))
        .collect();
    if recipients.is_empty() {
        anyhow::bail!("尚未配置有效的收件人邮箱地址，请在“设置”中填写收件人");
    }

    let send_email = if cfg.cloudmail_send_email.trim().is_empty() {
        "news@hullcity.org.uk"
    } else {
        cfg.cloudmail_send_email.trim()
    };
    let sender_name = if cfg.cloudmail_sender_name.trim().is_empty() {
        "Hull City News"
    } else {
        cfg.cloudmail_sender_name.trim()
    };

    let html_body = markdown_to_email_html(title, markdown);

    // Preferred 1-step mode: POST /api/external/send with X-API-Key (no admin password needed)
    if !cfg.cloudmail_api_key.trim().is_empty() {
        let ext_url = format!("{}/api/external/send", base);
        let resp = client
            .post(&ext_url)
            .header("X-API-Key", cfg.cloudmail_api_key.trim())
            .json(&json!({
                "from": send_email,
                "name": sender_name,
                "to": recipients,
                "subject": title,
                "html": html_body,
                "text": markdown
            }))
            .send()
            .await
            .with_context(|| format!("Cloud Mail /api/external/send 请求失败: {}", ext_url))?;

        let status = resp.status();
        let body_text = resp.text().await.unwrap_or_default();
        if let Ok(val) = serde_json::from_str::<Value>(&body_text) {
            let code = val.get("code").and_then(|v| v.as_i64()).unwrap_or(0);
            if code == 200 {
                return Ok(());
            }
            let msg = val
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or(&body_text);
            anyhow::bail!("Cloud Mail External API 发信失败 (code={}): {}", code, msg);
        }
        if !status.is_success() {
            anyhow::bail!("Cloud Mail External API 返回错误 ({}): {}", status, body_text);
        }
        return Ok(());
    }

    // Fallback mode: auto-login via POST /api/login -> GET /api/account/list -> POST /api/email/send
    if cfg.cloudmail_login_email.trim().is_empty() || cfg.cloudmail_password.is_empty() {
        anyhow::bail!("请填写 Cloud Mail X-API-Key（推荐），或填写登录邮箱和密码");
    }

    // 1. Login to Cloud Mail -> POST /api/login
    let login_url = format!("{}/api/login", base);
    let login_resp = client
        .post(&login_url)
        .json(&json!({
            "email": cfg.cloudmail_login_email.trim(),
            "password": cfg.cloudmail_password
        }))
        .send()
        .await
        .with_context(|| format!("Cloud Mail 登录请求失败: {}", login_url))?;

    let login_json: Value = login_resp
        .json()
        .await
        .context("解析 Cloud Mail 登录响应失败")?;
    let login_code = login_json.get("code").and_then(|v| v.as_i64()).unwrap_or(0);
    if login_code != 200 {
        let msg = login_json
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("未知登录错误");
        anyhow::bail!("Cloud Mail 登录失败 (code={}): {}", login_code, msg);
    }

    let token = login_json
        .get("data")
        .and_then(|d| d.get("token"))
        .and_then(|t| t.as_str())
        .filter(|t| !t.is_empty())
        .ok_or_else(|| anyhow::anyhow!("Cloud Mail 登录成功但未返回 token"))?;

    // 2. Lookup accountId for send_email -> GET /api/account/list?accountId=0&size=50
    let acc_url = format!("{}/api/account/list?accountId=0&size=50", base);
    let mut account_id: i64 = 0;
    if let Ok(resp) = client.get(&acc_url).header("Authorization", token).send().await {
        if let Ok(val) = resp.json::<Value>().await {
            if let Some(arr) = val.get("data").and_then(|d| d.as_array()) {
                for item in arr {
                    let em = item.get("email").and_then(|v| v.as_str()).unwrap_or("");
                    if em.eq_ignore_ascii_case(send_email) {
                        if let Some(id) = item.get("accountId").and_then(|v| v.as_i64()) {
                            account_id = id;
                            break;
                        }
                    }
                }
                if account_id == 0 {
                    if let Some(first_id) = arr
                        .first()
                        .and_then(|a| a.get("accountId"))
                        .and_then(|v| v.as_i64())
                    {
                        account_id = first_id;
                    }
                }
            }
        }
    }
    if account_id == 0 {
        anyhow::bail!(
            "在 Cloud Mail 账号列表中未找到发件邮箱 {}，请确认该邮箱已创建且当前登录账号有权使用",
            send_email
        );
    }

    // 3. Send email -> POST /api/email/send
    let send_url = format!("{}/api/email/send", base);
    let payload = json!({
        "sendEmail": send_email,
        "accountId": account_id,
        "name": sender_name,
        "receiveEmail": recipients,
        "subject": title,
        "content": html_body,
        "text": markdown,
        "sendType": "",
        "emailId": 0,
        "attachments": [],
        "draftId": null,
        "manyType": null
    });

    let send_resp = client
        .post(&send_url)
        .header("Authorization", token)
        .json(&payload)
        .send()
        .await
        .with_context(|| format!("Cloud Mail 发信请求失败: {}", send_url))?;

    let send_json: Value = send_resp
        .json()
        .await
        .context("解析 Cloud Mail 发信响应失败")?;
    let send_code = send_json.get("code").and_then(|v| v.as_i64()).unwrap_or(0);
    if send_code != 200 {
        let msg = send_json
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("未知发信错误");
        anyhow::bail!("Cloud Mail 发信失败 (code={}): {}", send_code, msg);
    }

    Ok(())
}

/// Convert Markdown report to a clean, email-client-compatible HTML document with Hull City Amber styling.
fn markdown_to_email_html(title: &str, md: &str) -> String {
    let mut body = String::new();
    let mut in_list = false;
    let mut in_table = false;

    for raw_line in md.lines() {
        let line = raw_line.trim();
        if line.starts_with('|') && line.ends_with('|') {
            if in_list {
                body.push_str("</ul>");
                in_list = false;
            }
            let cells: Vec<&str> = line[1..line.len() - 1].split('|').map(|c| c.trim()).collect();
            if cells
                .iter()
                .all(|c| c.chars().all(|ch| ch == '-' || ch == ':' || ch == ' '))
            {
                continue;
            }
            if !in_table {
                body.push_str(
                    "<table style=\"width:100%;border-collapse:collapse;margin:12px 0;font-size:13px;\"><thead><tr>",
                );
                for c in &cells {
                    body.push_str(&format!(
                        "<th style=\"border:1px solid #e5e7eb;background:#fef3c7;color:#111;padding:6px 8px;\">{}</th>",
                        format_inline_html(c)
                    ));
                }
                body.push_str("</tr></thead><tbody>");
                in_table = true;
            } else {
                body.push_str("<tr>");
                for c in &cells {
                    body.push_str(&format!(
                        "<td style=\"border:1px solid #e5e7eb;padding:6px 8px;text-align:center;\">{}</td>",
                        format_inline_html(c)
                    ));
                }
                body.push_str("</tr>");
            }
            continue;
        } else if in_table {
            body.push_str("</tbody></table>");
            in_table = false;
        }

        if let Some(rest) = line.strip_prefix("### ") {
            if in_list {
                body.push_str("</ul>");
                in_list = false;
            }
            body.push_str(&format!(
                "<h3 style=\"margin:14px 0 6px;font-size:15px;color:#111827;\">{}</h3>",
                format_inline_html(rest)
            ));
        } else if let Some(rest) = line.strip_prefix("## ") {
            if in_list {
                body.push_str("</ul>");
                in_list = false;
            }
            body.push_str(&format!(
                "<h2 style=\"margin:18px 0 8px;font-size:16px;color:#b45309;border-bottom:1px solid #fde68a;padding-bottom:4px;\">{}</h2>",
                format_inline_html(rest)
            ));
        } else if let Some(rest) = line.strip_prefix("# ") {
            if in_list {
                body.push_str("</ul>");
                in_list = false;
            }
            body.push_str(&format!(
                "<h1 style=\"margin:0 0 12px;font-size:19px;color:#111827;\">{}</h1>",
                format_inline_html(rest)
            ));
        } else if let Some(rest) = line.strip_prefix("> ") {
            if in_list {
                body.push_str("</ul>");
                in_list = false;
            }
            body.push_str(&format!(
                "<blockquote style=\"margin:6px 0;padding:6px 12px;border-left:3px solid #f5a12d;background:#fffbeb;color:#4b5563;\">{}</blockquote>",
                format_inline_html(rest)
            ));
        } else if line == "---" {
            if in_list {
                body.push_str("</ul>");
                in_list = false;
            }
            body.push_str("<hr style=\"border:none;border-top:1px solid #e5e7eb;margin:14px 0;\"/>");
        } else if let Some(rest) = strip_list_prefix(line) {
            if !in_list {
                body.push_str("<ul style=\"margin:6px 0;padding-left:20px;\">");
                in_list = true;
            }
            body.push_str(&format!(
                "<li style=\"margin:4px 0;\">{}</li>",
                format_inline_html(rest)
            ));
        } else if line.is_empty() {
            if in_list {
                body.push_str("</ul>");
                in_list = false;
            }
        } else {
            if in_list {
                body.push_str("</ul>");
                in_list = false;
            }
            body.push_str(&format!(
                "<p style=\"margin:6px 0;\">{}</p>",
                format_inline_html(line)
            ));
        }
    }
    if in_table {
        body.push_str("</tbody></table>");
    }
    if in_list {
        body.push_str("</ul>");
    }

    format!(
        r#"<div style="font-family:-apple-system,BlinkMacSystemFont,'Segoe UI','Microsoft YaHei',sans-serif;max-width:720px;margin:0 auto;color:#1f2937;line-height:1.6;">
  <div style="background:#111111;color:#f5a12d;padding:14px 18px;border-radius:8px 8px 0 0;border-bottom:3px solid #f5a12d;">
    <strong style="font-size:16px;">🐯 Hull City Watcher</strong>
    <div style="font-size:12px;color:#d1d5db;margin-top:2px;">{}</div>
  </div>
  <div style="border:1px solid #e5e7eb;border-top:none;padding:16px 18px;border-radius:0 0 8px 8px;background:#ffffff;">
    {}
    <div style="margin-top:18px;padding-top:10px;border-top:1px solid #e5e7eb;font-size:11px;color:#9ca3af;">
      由 Hull City Watcher 自动发送 · 发件地址 news@hullcity.org.uk
    </div>
  </div>
</div>"#,
        escape_xml(title),
        body
    )
}

fn strip_list_prefix(line: &str) -> Option<&str> {
    if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
        return Some(rest);
    }
    // Numbered list: "1. foo"
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i > 0 && i + 1 < bytes.len() && bytes[i] == b'.' && bytes[i + 1] == b' ' {
        return Some(&line[i + 2..]);
    }
    None
}

fn format_inline_html(input: &str) -> String {
    let escaped = escape_xml(input);
    // Convert markdown links [text](url)
    let mut s = String::new();
    let mut rest = escaped.as_str();
    while let Some(open_b) = rest.find('[') {
        s.push_str(&rest[..open_b]);
        let after_b = &rest[open_b + 1..];
        if let Some(close_b) = after_b.find("](") {
            let label = &after_b[..close_b];
            let after_p = &after_b[close_b + 2..];
            if let Some(close_p) = after_p.find(')') {
                let url = &after_p[..close_p];
                if url.starts_with("http://") || url.starts_with("https://") {
                    s.push_str(&format!(
                        "<a href=\"{}\" style=\"color:#2563eb;text-decoration:none;\" target=\"_blank\">{}</a>",
                        url, label
                    ));
                    rest = &after_p[close_p + 1..];
                    continue;
                }
            }
        }
        s.push('[');
        rest = after_b;
    }
    s.push_str(rest);

    // Convert **bold**
    let mut bold_out = String::new();
    let mut parts = s.split("**");
    let mut is_bold = false;
    while let Some(p) = parts.next() {
        if is_bold {
            bold_out.push_str("<strong>");
            bold_out.push_str(p);
            bold_out.push_str("</strong>");
        } else {
            bold_out.push_str(p);
        }
        is_bold = !is_bold;
    }
    bold_out
}
