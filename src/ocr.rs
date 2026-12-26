use anyhow::{Context, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::time::Duration;

const HULL_TEAM_ID: &str = "306";
pub const MAX_OCR_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const MAX_REDIRECT_HOPS: usize = 3;

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    if ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_unspecified()
        || ip.is_documentation()
    {
        return false;
    }
    // 0.0.0.0/8, 100.64.0.0/10 (CGNAT), 192.0.0.0/24, 198.18.0.0/15 (benchmark), 240.0.0.0/4 (reserved)
    if a == 0
        || (a == 100 && (64..=127).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (b == 18 || b == 19))
        || a >= 240
    {
        return false;
    }
    true
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_ipv4(v4);
    }
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    let seg0 = ip.segments()[0];
    // Unique local fc00::/7, link-local fe80::/10, site-local fec0::/10, documentation 2001:db8::/32
    if (seg0 & 0xfe00) == 0xfc00
        || (seg0 & 0xffc0) == 0xfe80
        || (seg0 & 0xffc0) == 0xfec0
        || (seg0 == 0x2001 && ip.segments()[1] == 0x0db8)
    {
        return false;
    }
    true
}

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

async fn validate_public_https_url(raw_url: &str) -> Result<reqwest::Url> {
    let url = reqwest::Url::parse(raw_url.trim())
        .with_context(|| format!("无效的图片 URL: {}", raw_url))?;
    if url.scheme() != "https" {
        anyhow::bail!("仅允许公网 https:// 图片 URL");
    }
    if !url.username().is_empty() || url.password().is_some() {
        anyhow::bail!("图片 URL 不允许包含用户名或密码");
    }
    let host = url
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("图片 URL 缺少主机名"))?;
    let host_low = host.to_ascii_lowercase();
    if host_low == "localhost"
        || host_low.ends_with(".localhost")
        || host_low.ends_with(".local")
        || host_low.ends_with(".internal")
    {
        anyhow::bail!("禁止访问本机或内网域名");
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        if !is_public_ip(ip) {
            anyhow::bail!("禁止访问内网或保留 IP 地址");
        }
        return Ok(url);
    }
    let port = url.port_or_known_default().unwrap_or(443);
    let addrs = tokio::net::lookup_host((host, port))
        .await
        .with_context(|| format!("无法解析图片域名: {}", host))?;
    let mut resolved_any = false;
    for sa in addrs {
        resolved_any = true;
        if !is_public_ip(sa.ip()) {
            anyhow::bail!("图片域名解析到内网或保留地址，已拒绝访问");
        }
    }
    if !resolved_any {
        anyhow::bail!("图片域名无可用公网解析记录");
    }
    Ok(url)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SquadPlayer {
    pub full_name: String,
    pub surname: String,
    pub jersey: String,
    pub position: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LineupOcrResult {
    pub is_lineup_image: bool,
    pub raw_lines: Vec<String>,
    pub starters: Vec<String>,
    pub substitutes: Vec<String>,
    pub markdown: String,
    pub source_url: Option<String>,
}

/// Fetch Hull City's current squad roster from ESPN to fuzzy-correct OCR surnames.
pub async fn fetch_hull_squad() -> Vec<SquadPlayer> {
    let client = match Client::builder().timeout(Duration::from_secs(12)).build() {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let mut val: Value = Value::Null;
    for league in ["eng.1", "eng.2", "eng.3"] {
        let url = format!(
            "https://site.api.espn.com/apis/site/v2/sports/soccer/{}/teams/{}/roster",
            league, HULL_TEAM_ID
        );
        if let Ok(r) = client.get(&url).send().await {
            if r.status().is_success() {
                if let Ok(v) = r.json::<Value>().await {
                    if v.get("athletes")
                        .and_then(|a| a.as_array())
                        .map_or(false, |arr| !arr.is_empty())
                    {
                        val = v;
                        break;
                    }
                }
            }
        }
    }

    let mut players = Vec::new();
    if let Some(athletes) = val.get("athletes").and_then(|a| a.as_array()) {
        for a in athletes {
            let full_name = a
                .get("displayName")
                .or_else(|| a.get("fullName"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if full_name.is_empty() {
                continue;
            }
            let last_name = a
                .get("lastName")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    full_name
                        .split_whitespace()
                        .last()
                        .unwrap_or(&full_name)
                        .to_string()
                });
            let jersey = a
                .get("jersey")
                .and_then(|v| v.as_str())
                .unwrap_or("-")
                .to_string();
            let position = a
                .get("position")
                .and_then(|p| p.get("abbreviation"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();

            players.push(SquadPlayer {
                full_name,
                surname: last_name,
                jersey,
                position,
            });
        }
    }
    players
}

/// Run Windows built-in WinRT OCR (`Windows.Media.Ocr.OcrEngine`, preferring `en-US`) on a local image file.
/// Zero external binary dependencies, runs locally in ~250ms with no console flash.
pub fn run_windows_ocr_file(image_path: &Path) -> Result<Vec<String>> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        let path_str = image_path.to_string_lossy().replace('\'', "''");
        let ps = format!(
            r#"$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$null = [Windows.Storage.StorageFile, Windows.Storage, ContentType = WindowsRuntime]
$null = [Windows.Graphics.Imaging.BitmapDecoder, Windows.Graphics.Imaging, ContentType = WindowsRuntime]
$null = [Windows.Media.Ocr.OcrEngine, Windows.Media.Ocr, ContentType = WindowsRuntime]
$null = [Windows.Globalization.Language, Windows.Globalization, ContentType = WindowsRuntime]
function Await-WinRT($AsyncTask, $ResultType) {{
    $m = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {{
        $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
    }})[0].MakeGenericMethod($ResultType)
    $t = $m.Invoke($null, @($AsyncTask))
    $t.Wait(-1) | Out-Null
    return $t.Result
}}
$ocr = [Windows.Media.Ocr.OcrEngine]::TryCreateFromLanguage([Windows.Globalization.Language]::new('en-US'))
if (-not $ocr) {{ $ocr = [Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages() }}
if (-not $ocr) {{ throw 'Windows WinRT OcrEngine unavailable' }}
$sf = Await-WinRT ([Windows.Storage.StorageFile]::GetFileFromPathAsync('{}')) ([Windows.Storage.StorageFile])
$stream = Await-WinRT ($sf.OpenAsync([Windows.Storage.FileAccessMode]::Read)) ([Windows.Storage.Streams.IRandomAccessStream])
$decoder = Await-WinRT ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
$bmp = Await-WinRT ($decoder.GetSoftwareBitmapAsync()) ([Windows.Graphics.Imaging.SoftwareBitmap])
$res = Await-WinRT ($ocr.RecognizeAsync($bmp)) ([Windows.Media.Ocr.OcrResult])
$stream.Dispose()
foreach ($line in $res.Lines) {{ Write-Output $line.Text }}"#,
            path_str
        );

        let out = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                &ps,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .context("调用 Windows 内置 WinRT OCR 失败")?;

        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            anyhow::bail!("WinRT OCR 执行失败: {}", err.trim());
        }

        let stdout = String::from_utf8_lossy(&out.stdout);
        let lines: Vec<String> = stdout
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        Ok(lines)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = image_path;
        anyhow::bail!("本地 WinRT OCR 仅支持 Windows 系统");
    }
}

fn normalize_name(s: &str) -> String {
    s.to_uppercase()
        .replace('Ø', "O")
        .replace('Ö', "O")
        .replace('É', "E")
        .replace('È', "E")
        .replace('Á', "A")
        .replace('Í', "I")
        .replace('Ć', "C")
        .replace('Č', "C")
        .replace('—', "-")
        .replace('–', "-")
        .chars()
        .filter(|c| c.is_ascii_alphabetic() || *c == '-' || *c == ' ')
        .collect::<String>()
        .trim()
        .to_string()
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (m, n) = (a.len(), b.len());
    if m == 0 {
        return n;
    }
    if n == 0 {
        return m;
    }
    let mut prev: Vec<usize> = (0..=n).collect();
    let mut curr = vec![0; n + 1];
    for i in 1..=m {
        curr[0] = i;
        for j in 1..=n {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            curr[j] = (prev[j] + 1)
                .min(curr[j - 1] + 1)
                .min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[n]
}

fn match_squad_player<'a>(token: &str, squad: &'a [SquadPlayer]) -> Option<&'a SquadPlayer> {
    let norm = normalize_name(token);
    if norm.len() < 3 {
        return None;
    }
    // Skip obvious poster boilerplate words
    const NOISE: &[&str] = &[
        "LINE-UP",
        "LINEUP",
        "STARTING",
        "STARTING XI",
        "STARTING XL",
        "SUBSTITUTES",
        "SUBS",
        "HULL CITY",
        "HULL",
        "FOREST",
        "MCVITIES",
        "MEVITIES",
        "CRYSTAL PALACE",
        "PREMIER LEAGUE",
    ];
    if NOISE.iter().any(|n| norm == *n) {
        return None;
    }

    let mut best: Option<(&SquadPlayer, usize)> = None;
    for p in squad {
        let sn = normalize_name(&p.surname);
        let fn_norm = normalize_name(&p.full_name);
        // Check exact/hyphenated surname match (e.g. "GOURNA" -> "Gourna-Douath", "HJERTO-DAHL" -> "Hjerto Dahl")
        if sn == norm
            || sn.replace(' ', "-") == norm
            || sn.starts_with(&norm) && norm.len() >= 5
            || fn_norm.ends_with(&norm) && norm.len() >= 3
        {
            return Some(p);
        }
        // Check first segment of hyphenated surname (e.g. "GOURNA" in "GOURNA-DOUATH")
        if let Some(first_part) = sn.split('-').next() {
            if first_part.len() >= 4 && levenshtein(&norm, first_part) <= 1 {
                return Some(p);
            }
        }
        let max_dist = if norm.len() <= 4 {
            1
        } else if norm.len() <= 8 {
            2
        } else {
            3
        };
        let d = levenshtein(&norm, &sn).min(levenshtein(&norm, &sn.replace(' ', "-")));
        if d <= max_dist {
            if best.map_or(true, |(_, bd)| d < bd) {
                best = Some((p, d));
            }
        }
    }
    best.map(|(p, _)| p)
}

fn format_player(p: &SquadPlayer) -> String {
    if p.position.is_empty() {
        format!("#{} {}", p.jersey, p.full_name)
    } else {
        format!("#{} {} ({})", p.jersey, p.full_name, p.position)
    }
}

/// Parse raw WinRT OCR lines from a Hull City official LINE-UP graphic into structured Starting XI + Substitutes.
pub fn parse_hull_lineup_ocr(
    raw_lines: Vec<String>,
    squad: &[SquadPlayer],
    source_url: Option<String>,
) -> LineupOcrResult {
    let mut in_subs = false;
    let mut has_lineup_marker = false;
    let mut starters: Vec<String> = Vec::new();
    let mut substitutes: Vec<String> = Vec::new();
    let mut seen_names = std::collections::HashSet::new();

    for line in &raw_lines {
        let upper = line.to_uppercase();
        if upper.contains("LINE-UP")
            || upper.contains("LINEUP")
            || upper.contains("STARTING X")
            || upper.contains("STARTING 11")
        {
            has_lineup_marker = true;
            in_subs = false;
            continue;
        }
        if upper.contains("SUBSTITUTE") || upper == "SUBS" {
            has_lineup_marker = true;
            in_subs = true;
            continue;
        }

        // Split multi-player rows (e.g. "BUTLAND • GILES • HJERTØ-DAHL • EGAN • MCNAIR" or space/dot separated)
        let mut segments: Vec<&str> = line
            .split(|c| c == '•' || c == '·' || c == '。' || c == ',' || c == '|' || c == '/' || c == '.')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();

        // If a single segment contains multiple whitespace-separated surnames (e.g. "HJERTØ-DAHL MCNAIR"), split further
        let mut expanded: Vec<&str> = Vec::new();
        for seg in &segments {
            if seg.contains(' ') && match_squad_player(seg, squad).is_none() {
                for tok in seg.split_whitespace() {
                    if tok.len() >= 3 {
                        expanded.push(tok);
                    }
                }
            } else {
                expanded.push(seg);
            }
        }
        segments = expanded;

        // If a line has 2+ segments, it's the substitutes footer
        if segments.len() >= 2 {
            in_subs = true;
        }

        for seg in segments {
            // Strip leading jersey number / captain symbol if glued on same line
            let cleaned = seg
                .trim_start_matches(|c: char| c.is_ascii_digit() || c == '©' || c == '#' || c == '.' || c == ' ');
            if cleaned.len() < 3 {
                continue;
            }

            if let Some(p) = match_squad_player(cleaned, squad) {
                if seen_names.insert(p.full_name.clone()) {
                    let formatted = format_player(p);
                    if in_subs || starters.len() >= 11 {
                        substitutes.push(formatted);
                    } else {
                        starters.push(formatted);
                    }
                }
            } else if has_lineup_marker && !squad.is_empty() {
                // Ignore sponsor logos / noise when squad list is available
                continue;
            } else if has_lineup_marker {
                // Fallback when squad list failed to load
                let norm = normalize_name(cleaned);
                if norm.len() >= 3
                    && norm.chars().all(|c| c.is_ascii_uppercase() || c == '-')
                    && seen_names.insert(norm.clone())
                {
                    if in_subs || starters.len() >= 11 {
                        substitutes.push(norm);
                    } else {
                        starters.push(norm);
                    }
                }
            }
        }
    }

    let is_lineup_image = (has_lineup_marker && (starters.len() + substitutes.len()) >= 5)
        || (starters.len() >= 8);

    let mut md = String::new();
    if is_lineup_image {
        md.push_str("### Hull City（本地 OCR 识别自官方首发图）\n\n");
        if let Some(u) = &source_url {
            md.push_str(&format!("- 识别图片来源：{}\n\n", u));
        }
        md.push_str(&format!(
            "**首发 ({})**：{}\n\n",
            starters.len(),
            starters.join("、")
        ));
        if !substitutes.is_empty() {
            md.push_str(&format!(
                "**替补 ({})**：{}\n\n",
                substitutes.len(),
                substitutes.join("、")
            ));
        }
    }

    LineupOcrResult {
        is_lineup_image,
        raw_lines,
        starters,
        substitutes,
        markdown: md,
        source_url,
    }
}

/// Download an image URL (public https:// only, <= 10 MB) and run local Windows WinRT OCR on it.
pub async fn ocr_lineup_from_url(
    image_url: &str,
    squad: &[SquadPlayer],
) -> Result<LineupOcrResult> {
    let client = Client::builder()
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) HullCityWatcher/0.3")
        .build()?;

    let mut current_url = validate_public_https_url(image_url).await?;
    let mut resp = None;
    for _ in 0..=MAX_REDIRECT_HOPS {
        let r = client.get(current_url.clone()).send().await?;
        if r.status().is_redirection() {
            let loc = r
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| anyhow::anyhow!("图片重定向缺少 Location 头"))?;
            let next_url = current_url
                .join(loc)
                .with_context(|| "无效的重定向图片 URL")?;
            current_url = validate_public_https_url(next_url.as_str()).await?;
            continue;
        }
        resp = Some(r);
        break;
    }

    let mut resp = resp.ok_or_else(|| anyhow::anyhow!("图片 URL 重定向次数过多"))?;
    if !resp.status().is_success() {
        anyhow::bail!("下载图片失败: HTTP {}", resp.status());
    }
    if let Some(len) = resp.content_length() {
        if len > MAX_OCR_IMAGE_BYTES as u64 {
            anyhow::bail!("图片响应体超过 10 MB 限制");
        }
    }

    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if bytes.len().saturating_add(chunk.len()) > MAX_OCR_IMAGE_BYTES {
            anyhow::bail!("图片响应体超过 10 MB 限制");
        }
        bytes.extend_from_slice(&chunk);
    }

    ocr_lineup_from_bytes_async(bytes, squad.to_vec(), Some(current_url.to_string())).await
}

/// Async wrapper moving blocking PowerShell WinRT OCR onto Tokio's blocking thread pool.
pub async fn ocr_lineup_from_bytes_async(
    bytes: Vec<u8>,
    squad: Vec<SquadPlayer>,
    source_url: Option<String>,
) -> Result<LineupOcrResult> {
    if bytes.len() > MAX_OCR_IMAGE_BYTES {
        anyhow::bail!("图片体积超过 10 MB 限制");
    }
    tokio::task::spawn_blocking(move || ocr_lineup_from_bytes(&bytes, &squad, source_url))
        .await
        .context("OCR 后台线程异常终止")?
}

/// Run local Windows WinRT OCR on raw image bytes (PNG/JPEG/WebP).
pub fn ocr_lineup_from_bytes(
    bytes: &[u8],
    squad: &[SquadPlayer],
    source_url: Option<String>,
) -> Result<LineupOcrResult> {
    if bytes.len() > MAX_OCR_IMAGE_BYTES {
        anyhow::bail!("图片体积超过 10 MB 限制");
    }
    let ext = if bytes.starts_with(b"\x89PNG") {
        "png"
    } else if bytes.starts_with(b"RIFF") {
        "webp"
    } else {
        "jpg"
    };
    let tmp = std::env::temp_dir().join(format!(
        "hcw_ocr_{}_{}.{}",
        std::process::id(),
        chrono::Utc::now().timestamp_millis(),
        ext
    ));
    std::fs::write(&tmp, bytes)?;
    let raw_res = run_windows_ocr_file(&tmp);
    let _ = std::fs::remove_file(&tmp);
    let raw_lines = raw_res?;
    Ok(parse_hull_lineup_ocr(raw_lines, squad, source_url))
}

/// Try to discover an official Hull City lineup image from `wearehullcity.co.uk` or given article URLs
/// and run local OCR if ESPN hasn't published text lineups yet.
pub async fn try_auto_ocr_official_lineup(opponent: &str) -> Option<LineupOcrResult> {
    let client = Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) HullCityWatcher/0.3")
        .build()
        .ok()?;

    let squad = fetch_hull_squad().await;
    let mut candidate_img_urls: Vec<String> = Vec::new();

    // Check wearehullcity.co.uk/news for any matchday team-news / line-up poster image URLs
    if let Ok(resp) = client.get("https://www.wearehullcity.co.uk/news").send().await {
        if let Ok(html) = resp.text().await {
            let opp_low = opponent.to_lowercase();
            // Extract https image URLs (jpg/jpeg/png/webp) that look like lineup/team-news graphics
            for token in html.split('"') {
                if token.starts_with("https://")
                    && (token.contains(".jpg")
                        || token.contains(".jpeg")
                        || token.contains(".png")
                        || token.contains(".webp"))
                {
                    let tl = token.to_lowercase();
                    if tl.contains("lineup")
                        || tl.contains("line-up")
                        || tl.contains("team-news")
                        || tl.contains("starting")
                        || (!opp_low.is_empty() && tl.contains(&opp_low))
                    {
                        if !candidate_img_urls.contains(&token.to_string()) {
                            candidate_img_urls.push(token.to_string());
                        }
                    }
                }
            }
        }
    }

    for img_url in candidate_img_urls.into_iter().take(4) {
        if let Ok(res) = ocr_lineup_from_url(&img_url, &squad).await {
            if res.is_lineup_image {
                return Some(res);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_ocr_parser_with_live_squad() {
        let squad = fetch_hull_squad().await;
        println!("Fetched Hull City squad size: {}", squad.len());
        assert!(!squad.is_empty(), "ESPN squad fetch should return players");

        let sample_imgs = [
            r"C:\Users\CUFA01\.gemini\antigravity\brain\aeef37eb-5f93-41ba-b38f-518f2f992e02\.user_uploaded\media_1796237791776_44ca168a.jpg",
            r"C:\Users\CUFA01\.gemini\antigravity\brain\aeef37eb-5f93-41ba-b38f-518f2f992e02\.user_uploaded\media_1796237800958_92dd4c5f.jpg",
        ];
        for p in sample_imgs {
            let path = Path::new(p);
            if !path.exists() {
                continue;
            }
            let lines = run_windows_ocr_file(path).expect("WinRT OCR failed");
            let res = parse_hull_lineup_ocr(lines, &squad, None);
            println!("=== {} ===", p);
            println!("is_lineup={} starters={} subs={}", res.is_lineup_image, res.starters.len(), res.substitutes.len());
            println!("{}", res.markdown);
            assert!(res.is_lineup_image);
            assert_eq!(res.starters.len(), 11, "Expected 11 starters, got {:?}", res.starters);
            assert_eq!(res.substitutes.len(), 9, "Expected 9 subs, got {:?}", res.substitutes);
        }
    }
}
