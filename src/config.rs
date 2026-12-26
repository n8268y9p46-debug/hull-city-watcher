use crate::obfuscate::{
    deobfuscate_secret, is_masked_unchanged, is_obfuscated, mask_for_api, obfuscate_secret,
};
use crate::storage::write_atomic;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub port: u16,
    /// Daily evening digest time in local timezone, format "HH:MM"
    pub daily_time: String,
    pub daily_enabled: bool,
    pub matchday_enabled: bool,
    /// Minutes before kickoff for initial pre-match fetch + auto AI summary + push (default 60)
    pub prematch_start_minutes_before: i64,
    /// Polling interval in minutes after initial pre-match fetch until kickoff (default 10)
    pub prematch_poll_interval_minutes: i64,
    /// Minutes after full-time to fetch post-match stats, report & commentary
    pub postmatch_delay_minutes_after_ft: i64,
    /// Whether daily fixed-time push also auto-calls OpenAI summary (default false)
    pub daily_auto_ai: bool,
    /// Whether post-match auto push also auto-calls OpenAI summary (default true)
    pub postmatch_auto_ai: bool,
    pub desktop_notify: bool,
    pub push: PushConfig,
    pub openai: OpenAiConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PushConfig {
    pub enabled: bool,
    /// "cloudmail" | "none" | "wecom" | "feishu" | "dingtalk" | "pushplus" | "serverchan" | "telegram" | "webhook"
    pub provider: String,
    pub webhook_url: String,
    pub token: String,
    pub chat_id: String,
    // Cloud Mail (https://mail.example.com) settings
    pub cloudmail_base_url: String,
    /// Optional static X-API-Key for POST /api/external/send (recommended after patching Cloud Mail Worker)
    pub cloudmail_api_key: String,
    pub cloudmail_login_email: String,
    pub cloudmail_password: String,
    pub cloudmail_send_email: String,
    pub cloudmail_sender_name: String,
    /// Comma / semicolon / newline separated recipient email addresses
    pub cloudmail_recipients: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenAiConfig {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub system_prompt: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            port: 18306,
            daily_time: "21:30".to_string(),
            daily_enabled: true,
            matchday_enabled: true,
            prematch_start_minutes_before: 75,
            prematch_poll_interval_minutes: 10,
            postmatch_delay_minutes_after_ft: 15,
            daily_auto_ai: false,
            postmatch_auto_ai: true,
            desktop_notify: true,
            push: PushConfig::default(),
            openai: OpenAiConfig::default(),
        }
    }
}

impl Default for PushConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: "cloudmail".to_string(),
            webhook_url: String::new(),
            token: String::new(),
            chat_id: String::new(),
            cloudmail_base_url: "https://mail.example.com".to_string(),
            cloudmail_api_key: String::new(),
            cloudmail_login_email: "admin@example.com".to_string(),
            cloudmail_password: String::new(),
            cloudmail_send_email: "news@example.com".to_string(),
            cloudmail_sender_name: "Hull City News".to_string(),
            cloudmail_recipients: String::new(),
        }
    }
}

impl Default for OpenAiConfig {
    fn default() -> Self {
        Self {
            base_url: "https://api.openai.com/v1".to_string(),
            api_key: String::new(),
            model: "gpt-4o-mini".to_string(),
            system_prompt: "你是一名专业的赫尔城（Hull City AFC）足球跟队记者与中文战术分析编辑。请根据用户提供的英文/中英混合赫尔城新闻、赛前发布会、首发名单或赛后数据与战报，用清晰、客观、地道且精炼的中文进行汇总整理。请保留关键比分、球员姓名（可附英文原名）、伤停信息、核心统计数据和亮点评论，使用 Markdown 分点呈现。".to_string(),
        }
    }
}

pub fn app_data_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            // If running inside cargo target/debug or target/release, store data in workspace project dir if Cargo.toml exists up two levels
            if let Some(p2) = dir.parent().and_then(|p| p.parent()) {
                if p2.join("Cargo.toml").exists() {
                    return p2.to_path_buf();
                }
            }
            return dir.to_path_buf();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub fn config_path(base_dir: &Path) -> PathBuf {
    base_dir.join("config.json")
}

impl AppConfig {
    pub fn load(base_dir: &Path) -> Self {
        let path = config_path(base_dir);
        if let Ok(content) = std::fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&content) {
                let needs_migrate = cfg.has_plaintext_secrets();
                cfg.deobfuscate_in_place();
                if needs_migrate {
                    let _ = cfg.save(base_dir);
                }
                return cfg;
            }
        }
        let default_cfg = Self::default();
        let _ = default_cfg.save(base_dir);
        default_cfg
    }

    pub fn save(&self, base_dir: &Path) -> Result<()> {
        let path = config_path(base_dir);
        let mut disk_cfg = self.clone();
        disk_cfg.obfuscate_in_place();
        let json = serde_json::to_string_pretty(&disk_cfg)?;
        write_atomic(&path, json.as_bytes())?;
        Ok(())
    }

    /// Return a copy with all sensitive credentials masked for `/api/config` responses.
    pub fn redacted_for_api(&self) -> Self {
        let mut redacted = self.clone();
        redacted.openai.api_key = mask_for_api(&redacted.openai.api_key);
        redacted.push.cloudmail_api_key = mask_for_api(&redacted.push.cloudmail_api_key);
        redacted.push.cloudmail_password = mask_for_api(&redacted.push.cloudmail_password);
        redacted.push.token = mask_for_api(&redacted.push.token);
        redacted.push.webhook_url = mask_for_api(&redacted.push.webhook_url);
        redacted
    }

    /// Preserve existing secrets whenever the UI submits back a masked placeholder.
    pub fn merge_masked_secrets(&mut self, existing: &AppConfig) {
        if is_masked_unchanged(&self.openai.api_key, &existing.openai.api_key) {
            self.openai.api_key = existing.openai.api_key.clone();
        }
        if is_masked_unchanged(
            &self.push.cloudmail_api_key,
            &existing.push.cloudmail_api_key,
        ) {
            self.push.cloudmail_api_key = existing.push.cloudmail_api_key.clone();
        }
        if is_masked_unchanged(
            &self.push.cloudmail_password,
            &existing.push.cloudmail_password,
        ) {
            self.push.cloudmail_password = existing.push.cloudmail_password.clone();
        }
        if is_masked_unchanged(&self.push.token, &existing.push.token) {
            self.push.token = existing.push.token.clone();
        }
        if is_masked_unchanged(&self.push.webhook_url, &existing.push.webhook_url) {
            self.push.webhook_url = existing.push.webhook_url.clone();
        }
    }

    fn has_plaintext_secrets(&self) -> bool {
        let fields = [
            &self.openai.api_key,
            &self.push.cloudmail_api_key,
            &self.push.cloudmail_password,
            &self.push.token,
            &self.push.webhook_url,
        ];
        fields.iter().any(|f| !f.is_empty() && !is_obfuscated(f))
    }

    fn obfuscate_in_place(&mut self) {
        self.openai.api_key = obfuscate_secret(&self.openai.api_key);
        self.push.cloudmail_api_key = obfuscate_secret(&self.push.cloudmail_api_key);
        self.push.cloudmail_password = obfuscate_secret(&self.push.cloudmail_password);
        self.push.token = obfuscate_secret(&self.push.token);
        self.push.webhook_url = obfuscate_secret(&self.push.webhook_url);
    }

    fn deobfuscate_in_place(&mut self) {
        self.openai.api_key = deobfuscate_secret(&self.openai.api_key);
        self.push.cloudmail_api_key = deobfuscate_secret(&self.push.cloudmail_api_key);
        self.push.cloudmail_password = deobfuscate_secret(&self.push.cloudmail_password);
        self.push.token = deobfuscate_secret(&self.push.token);
        self.push.webhook_url = deobfuscate_secret(&self.push.webhook_url);
    }
}

/// Check if Windows autostart registry entry is enabled
pub fn is_autostart_enabled() -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        let out = std::process::Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "HullCityWatcher",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        matches!(out, Ok(o) if o.status.success())
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Enable or disable Windows autostart via HKCU Run registry key
pub fn set_autostart(enable: bool) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        if enable {
            let exe = std::env::current_exe()?;
            let val = format!("\"{}\"", exe.display());
            let status = std::process::Command::new("reg")
                .args([
                    "add",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "HullCityWatcher",
                    "/t",
                    "REG_SZ",
                    "/d",
                    &val,
                    "/f",
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .status()?;
            if !status.success() {
                anyhow::bail!("写入开机自启注册表失败");
            }
        } else {
            let _ = std::process::Command::new("reg")
                .args([
                    "delete",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "HullCityWatcher",
                    "/f",
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = enable;
        Ok(())
    }
}
