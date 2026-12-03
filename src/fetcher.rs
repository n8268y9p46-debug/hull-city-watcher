use anyhow::{Context, Result};
use chrono::{DateTime, Local, Utc};
use quick_xml::events::Event;
use quick_xml::Reader;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;

const HULL_TEAM_ID: &str = "306";
/// Official Hull City AFC YouTube channel ID (verified from wearehullcity.co.uk)
const HULL_YOUTUBE_CHANNEL_ID: &str = "UC8MRV5E-Bi5qWomGjOF0ZQg";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchInfo {
    pub id: String,
    pub name: String,
    pub short_name: String,
    pub competition: String,
    pub kickoff_utc: DateTime<Utc>,
    pub kickoff_local: String,
    pub is_home: bool,
    pub home_team: String,
    pub away_team: String,
    pub opponent: String,
    pub home_score: Option<String>,
    pub away_score: Option<String>,
    pub status_name: String,
    pub status_detail: String,
    pub completed: bool,
    pub venue: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewsItem {
    pub title: String,
    pub source: String,
    pub published: String,
    pub link: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleOverview {
    pub updated_at: String,
    pub upcoming: Vec<MatchInfo>,
    pub recent: Vec<MatchInfo>,
}

fn http_client() -> Result<Client> {
    Ok(Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) HullCityWatcher/0.1")
        .build()?)
}

fn parse_espn_event(ev: &Value) -> Option<MatchInfo> {
    let id = ev.get("id")?.as_str()?.to_string();
    let name = ev.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let short_name = ev
        .get("shortName")
        .and_then(|v| v.as_str())
        .unwrap_or(&name)
        .to_string();
    let competition = ev
        .get("season")
        .and_then(|s| s.get("displayName"))
        .and_then(|v| v.as_str())
        .or_else(|| ev.get("league").and_then(|l| l.get("name")).and_then(|v| v.as_str()))
        .unwrap_or("Hull City Match")
        .to_string();

    let date_str = ev.get("date").and_then(|v| v.as_str())?;
    let kickoff_utc = parse_iso_utc(date_str)?;
    let kickoff_local = kickoff_utc
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M")
        .to_string();

    let comp = ev.get("competitions")?.as_array()?.first()?;
    let venue = comp
        .get("venue")
        .and_then(|v| v.get("fullName"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let status_type = comp.get("status").and_then(|s| s.get("type"));
    let status_name = status_type
        .and_then(|t| t.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or("STATUS_SCHEDULED")
        .to_string();
    let status_detail = status_type
        .and_then(|t| t.get("shortDetail"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let completed = status_type
        .and_then(|t| t.get("completed"))
        .and_then(|v| v.as_bool())
        .unwrap_or(status_name == "STATUS_FULL_TIME");

    let mut home_team = String::new();
    let mut away_team = String::new();
    let mut home_score = None;
    let mut away_score = None;
    let mut is_home = false;

    if let Some(competitors) = comp.get("competitors").and_then(|c| c.as_array()) {
        for c in competitors {
            let ha = c.get("homeAway").and_then(|v| v.as_str()).unwrap_or("");
            let team_id = c
                .get("team")
                .and_then(|t| t.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let team_name = c
                .get("team")
                .and_then(|t| t.get("displayName"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let score = c.get("score").and_then(|s| {
                s.as_str()
                    .map(|x| x.to_string())
                    .or_else(|| s.get("displayValue").and_then(|d| d.as_str()).map(|x| x.to_string()))
                    .or_else(|| s.get("value").and_then(|v| v.as_f64()).map(|n| format!("{}", n as i64)))
            });

            if ha == "home" {
                home_team = team_name;
                home_score = score;
                if team_id == HULL_TEAM_ID {
                    is_home = true;
                }
            } else {
                away_team = team_name;
                away_score = score;
            }
        }
    }

    let opponent = if is_home {
        away_team.clone()
    } else {
        home_team.clone()
    };

    Some(MatchInfo {
        id,
        name,
        short_name,
        competition,
        kickoff_utc,
        kickoff_local,
        is_home,
        home_team,
        away_team,
        opponent,
        home_score,
        away_score,
        status_name,
        status_detail,
        completed,
        venue,
    })
}

fn parse_iso_utc(s: &str) -> Option<DateTime<Utc>> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc));
    }
    // ESPN sometimes omits seconds: "2026-12-02T19:30Z"
    if s.len() == 17 && s.ends_with('Z') {
        let fixed = format!("{}:00Z", &s[..16]);
        if let Ok(dt) = DateTime::parse_from_rfc3339(&fixed) {
            return Some(dt.with_timezone(&Utc));
        }
    }
    None
}

pub async fn fetch_schedule() -> Result<ScheduleOverview> {
    let client = http_client()?;
    let url_upcoming = format!(
        "https://site.api.espn.com/apis/site/v2/sports/soccer/all/teams/{}/schedule?fixture=true",
        HULL_TEAM_ID
    );
    let url_recent = format!(
        "https://site.api.espn.com/apis/site/v2/sports/soccer/all/teams/{}/schedule",
        HULL_TEAM_ID
    );

    let (up_res, rec_res) = tokio::join!(
        client.get(&url_upcoming).send(),
        client.get(&url_recent).send()
    );

    let mut upcoming = Vec::new();
    if let Ok(resp) = up_res {
        if let Ok(val) = resp.json::<Value>().await {
            if let Some(events) = val.get("events").and_then(|e| e.as_array()) {
                for ev in events {
                    if let Some(m) = parse_espn_event(ev) {
                        upcoming.push(m);
                    }
                }
            }
        }
    }
    upcoming.sort_by_key(|m| m.kickoff_utc);

    let mut recent = Vec::new();
    if let Ok(resp) = rec_res {
        if let Ok(val) = resp.json::<Value>().await {
            if let Some(events) = val.get("events").and_then(|e| e.as_array()) {
                for ev in events {
                    if let Some(m) = parse_espn_event(ev) {
                        recent.push(m);
                    }
                }
            }
        }
    }
    recent.sort_by(|a, b| b.kickoff_utc.cmp(&a.kickoff_utc));

    Ok(ScheduleOverview {
        updated_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        upcoming,
        recent,
    })
}

/// Fetch Google News RSS items for a search query
pub async fn fetch_google_news_rss(query: &str, max_items: usize) -> Vec<NewsItem> {
    let client = match http_client() {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let encoded: String = query
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b' ' => "+".to_string(),
            _ => format!("%{:02X}", b),
        })
        .collect();
    let url = format!(
        "https://news.google.com/rss/search?q={}&hl=en-GB&gl=GB&ceid=GB:en",
        encoded
    );

    let xml = match client.get(&url).send().await {
        Ok(r) if r.status().is_success() => match r.text().await {
            Ok(t) => t,
            Err(_) => return Vec::new(),
        },
        _ => return Vec::new(),
    };

    parse_rss_items(&xml, max_items)
}

fn parse_rss_items(xml: &str, max_items: usize) -> Vec<NewsItem> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut items = Vec::new();

    let mut in_item = false;
    let mut current_tag = String::new();
    let mut title = String::new();
    let mut link = String::new();
    let mut pub_date = String::new();
    let mut source = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if name == "item" {
                    in_item = true;
                    title.clear();
                    link.clear();
                    pub_date.clear();
                    source.clear();
                } else if in_item {
                    current_tag = name;
                }
            }
            Ok(Event::Text(e)) if in_item => {
                let text = e.unescape().map(|c| c.into_owned()).unwrap_or_default();
                match current_tag.as_str() {
                    "title" => title.push_str(&text),
                    "link" => link.push_str(&text),
                    "pubDate" => pub_date.push_str(&text),
                    "source" => source.push_str(&text),
                    _ => {}
                }
            }
            Ok(Event::CData(e)) if in_item => {
                let text = String::from_utf8_lossy(e.as_ref()).to_string();
                match current_tag.as_str() {
                    "title" => title.push_str(&text),
                    "link" => link.push_str(&text),
                    "source" => source.push_str(&text),
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if name == "item" && in_item {
                    in_item = false;
                    if !title.trim().is_empty() {
                        let published_local = DateTime::parse_from_rfc2822(pub_date.trim())
                            .map(|dt| {
                                dt.with_timezone(&Local)
                                    .format("%Y-%m-%d %H:%M")
                                    .to_string()
                            })
                            .unwrap_or_else(|_| pub_date.trim().to_string());
                        items.push(NewsItem {
                            title: title.trim().to_string(),
                            source: if source.trim().is_empty() {
                                "Google News".to_string()
                            } else {
                                source.trim().to_string()
                            },
                            published: published_local,
                            link: link.trim().to_string(),
                            summary: String::new(),
                        });
                        if items.len() >= max_items {
                            break;
                        }
                    }
                } else if in_item && name == current_tag {
                    current_tag.clear();
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    items
}

pub async fn fetch_espn_team_news(max_items: usize) -> Vec<NewsItem> {
    let client = match http_client() {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let url = format!(
        "https://site.api.espn.com/apis/site/v2/sports/soccer/all/news?team={}",
        HULL_TEAM_ID
    );
    let val: Value = match client.get(&url).send().await {
        Ok(r) if r.status().is_success() => match r.json().await {
            Ok(v) => v,
            Err(_) => return Vec::new(),
        },
        _ => return Vec::new(),
    };

    let mut out = Vec::new();
    if let Some(articles) = val.get("articles").and_then(|a| a.as_array()) {
        for art in articles.iter().take(max_items) {
            let title = art
                .get("headline")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if title.is_empty() {
                continue;
            }
            let summary = art
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let link = art
                .get("links")
                .and_then(|l| l.get("web"))
                .and_then(|w| w.get("href"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let published = art
                .get("published")
                .and_then(|v| v.as_str())
                .and_then(parse_iso_utc)
                .map(|dt| {
                    dt.with_timezone(&Local)
                        .format("%Y-%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();

            out.push(NewsItem {
                title,
                source: "ESPN".to_string(),
                published,
                link,
                summary,
            });
        }
    }
    out
}

pub async fn fetch_espn_summary(event_id: &str) -> Result<Value> {
    let client = http_client()?;
    let url = format!(
        "https://site.api.espn.com/apis/site/v2/sports/soccer/all/summary?event={}",
        event_id
    );
    let resp = client
        .get(&url)
        .send()
        .await
        .with_context(|| format!("获取 ESPN 比赛详情失败: {}", event_id))?;
    if !resp.status().is_success() {
        anyhow::bail!("ESPN 比赛详情接口返回 {}", resp.status());
    }
    Ok(resp.json::<Value>().await?)
}

/// Fetch official Hull City YouTube channel Atom RSS feed (press conferences, highlights, interviews)
pub async fn fetch_hull_youtube_feed(max_items: usize) -> Vec<NewsItem> {
    let client = match http_client() {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let url = format!(
        "https://www.youtube.com/feeds/videos.xml?channel_id={}",
        HULL_YOUTUBE_CHANNEL_ID
    );
    let xml = match client.get(&url).send().await {
        Ok(r) if r.status().is_success() => match r.text().await {
            Ok(t) => t,
            Err(_) => return Vec::new(),
        },
        _ => return Vec::new(),
    };

    let mut reader = Reader::from_str(&xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut items = Vec::new();

    let mut in_entry = false;
    let mut current_tag = String::new();
    let mut title = String::new();
    let mut link = String::new();
    let mut published = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if name == "entry" {
                    in_entry = true;
                    title.clear();
                    link.clear();
                    published.clear();
                } else if in_entry {
                    if name == "link" {
                        for attr in e.attributes().flatten() {
                            if attr.key.as_ref() == b"href" {
                                link = String::from_utf8_lossy(&attr.value).to_string();
                            }
                        }
                    }
                    current_tag = name;
                }
            }
            Ok(Event::Empty(e)) if in_entry => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if name == "link" {
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == b"href" {
                            link = String::from_utf8_lossy(&attr.value).to_string();
                        }
                    }
                }
            }
            Ok(Event::Text(e)) if in_entry => {
                let text = e.unescape().map(|c| c.into_owned()).unwrap_or_default();
                match current_tag.as_str() {
                    "title" => title.push_str(&text),
                    "published" => published.push_str(&text),
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if name == "entry" && in_entry {
                    in_entry = false;
                    if !title.trim().is_empty() {
                        let pub_local = parse_iso_utc(published.trim())
                            .map(|dt| {
                                dt.with_timezone(&Local)
                                    .format("%Y-%m-%d %H:%M")
                                    .to_string()
                            })
                            .unwrap_or_else(|| published.trim().to_string());
                        items.push(NewsItem {
                            title: title.trim().to_string(),
                            source: "Hull City Official YouTube".to_string(),
                            published: pub_local,
                            link: link.trim().to_string(),
                            summary: String::new(),
                        });
                        if items.len() >= max_items {
                            break;
                        }
                    }
                } else if in_entry && name == current_tag {
                    current_tag.clear();
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    items
}

fn append_news_section(md: &mut String, heading: &str, items: &[NewsItem], empty_hint: &str) {
    md.push_str(&format!("## {}\n\n", heading));
    if items.is_empty() {
        md.push_str(empty_hint);
        md.push_str("\n\n");
        return;
    }
    for (idx, item) in items.iter().enumerate() {
        md.push_str(&format!(
            "{}. **[{}]({})** — *{}* ({})\n",
            idx + 1,
            item.title,
            item.link,
            item.source,
            item.published
        ));
        if !item.summary.is_empty() {
            md.push_str(&format!("   > {}\n", item.summary));
        }
    }
    md.push('\n');
}

/// Deduplicate `items` against an existing set of seen title keys so sections don't repeat the same article.
fn dedup_against(items: Vec<NewsItem>, seen: &mut HashSet<String>) -> Vec<NewsItem> {
    let mut out = Vec::new();
    for item in items {
        let key: String = item
            .title
            .to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .take(45)
            .collect();
        if !key.is_empty() && seen.insert(key) {
            out.push(item);
        }
    }
    out
}

/// Build Daily Evening News Report (Markdown) from 7 parallel sources:
/// Official Club Website, Premier League Official, Official YouTube, Official Socials (X/IG),
/// Authoritative UK Media (BBC/Sky/HullLive), ESPN, and General Google News.
pub async fn build_daily_news_report() -> Result<(String, String)> {
    let now_local = Local::now();
    let title = format!(
        "赫尔城每日新闻汇总 ({})",
        now_local.format("%Y-%m-%d")
    );

    let (
        official_site,
        pl_official,
        official_yt,
        official_social,
        uk_media,
        espn_news,
        general_news,
        sched,
    ) = tokio::join!(
        fetch_google_news_rss("site:wearehullcity.co.uk when:7d", 12),
        fetch_google_news_rss("site:premierleague.com \"Hull City\" when:10d", 10),
        fetch_hull_youtube_feed(8),
        fetch_google_news_rss(
            "(site:x.com/HullCity OR site:twitter.com/HullCity OR site:instagram.com/hullcity) when:7d",
            12
        ),
        fetch_google_news_rss(
            "(site:bbc.co.uk OR site:bbc.com OR site:skysports.com OR site:hulldailymail.co.uk) \"Hull City\" when:3d",
            16
        ),
        fetch_espn_team_news(8),
        fetch_google_news_rss("\"Hull City\" when:2d", 18),
        fetch_schedule()
    );

    let mut seen = HashSet::new();
    let official_site = dedup_against(official_site, &mut seen);
    let pl_official = dedup_against(pl_official, &mut seen);
    let official_yt = dedup_against(official_yt, &mut seen);
    let official_social = dedup_against(official_social, &mut seen);

    let mut auth_media = Vec::new();
    auth_media.extend(espn_news);
    auth_media.extend(uk_media);
    let auth_media = dedup_against(auth_media, &mut seen);
    let general_news = dedup_against(general_news, &mut seen);

    let total_count = official_site.len()
        + pl_official.len()
        + official_yt.len()
        + official_social.len()
        + auth_media.len()
        + general_news.len();

    let mut md = String::new();
    md.push_str(&format!("# {}\n\n", title));
    md.push_str(&format!(
        "- 采集时间（本地）：`{}`\n- 资讯总数：**{} 条**（官网 {} · 英超官网 {} · 官方 YouTube {} · 官方社媒 {} · 英媒/ESPN {} · 综合 {}）\n\n",
        now_local.format("%Y-%m-%d %H:%M:%S"),
        total_count,
        official_site.len(),
        pl_official.len(),
        official_yt.len(),
        official_social.len(),
        auth_media.len(),
        general_news.len()
    ));

    if let Ok(sc) = sched {
        if let Some(next) = sc.upcoming.first() {
            md.push_str("## 🗓️ 下一场比赛提醒\n\n");
            md.push_str(&format!(
                "- **{} vs {}**（{}）\n- 开球时间（本地）：`{}`\n- 球场：{}\n\n",
                next.home_team,
                next.away_team,
                next.competition,
                next.kickoff_local,
                if next.venue.is_empty() { "待定" } else { &next.venue }
            ));
        }
    }

    append_news_section(
        &mut md,
        "🏛️ 赫尔城官网动态 (wearehullcity.co.uk)",
        &official_site,
        "近 7 天暂无新的官网收录动态。",
    );
    append_news_section(
        &mut md,
        "🦁 英超官网赫尔城专题 (premierleague.com)",
        &pl_official,
        "近期暂无英超官网赫尔城专题。",
    );
    append_news_section(
        &mut md,
        "🎬 球队官方 YouTube 频道（发布会 / 专访 / 集锦）",
        &official_yt,
        "暂未获取到官方 YouTube 视频动态。",
    );
    append_news_section(
        &mut md,
        "📱 球队官方社媒动态 (@HullCity X / Twitter / Instagram)",
        &official_social,
        "近 7 天暂无收录的官方社媒帖文。",
    );
    append_news_section(
        &mut md,
        "📰 权威英媒与 ESPN（BBC / Sky Sports / Hull Live / ESPN）",
        &auth_media,
        "暂无新的权威英媒报道。",
    );
    append_news_section(
        &mut md,
        "🌍 全网综合补充新闻",
        &general_news,
        "暂无其他补充资讯。",
    );

    Ok((title, md))
}

/// Extract rosters/lineups section from ESPN summary JSON. Returns (markdown, has_lineups).
pub fn extract_lineups_md(summary: &Value) -> (String, bool) {
    let mut md = String::new();
    let Some(rosters) = summary.get("rosters").and_then(|r| r.as_array()) else {
        return (md, false);
    };
    if rosters.is_empty() {
        return (md, false);
    }

    let mut has_any = false;
    for r in rosters {
        let team = r
            .get("team")
            .and_then(|t| t.get("displayName"))
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown");
        let formation = r
            .get("formation")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let players = match r.get("roster").and_then(|p| p.as_array()) {
            Some(arr) if !arr.is_empty() => arr,
            _ => continue,
        };
        has_any = true;
        if formation.is_empty() {
            md.push_str(&format!("### {}\n\n", team));
        } else {
            md.push_str(&format!("### {}（阵型：{}）\n\n", team, formation));
        }

        let mut starters = Vec::new();
        let mut subs = Vec::new();
        for p in players {
            let jersey = p.get("jersey").and_then(|v| v.as_str()).unwrap_or("-");
            let name = p
                .get("athlete")
                .and_then(|a| a.get("displayName"))
                .and_then(|v| v.as_str())
                .unwrap_or("Unknown");
            let pos = p
                .get("position")
                .and_then(|po| po.get("abbreviation"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let starter = p.get("starter").and_then(|v| v.as_bool()).unwrap_or(false);
            let label = if pos.is_empty() {
                format!("#{} {}", jersey, name)
            } else {
                format!("#{} {} ({})", jersey, name, pos)
            };
            if starter {
                starters.push(label);
            } else {
                subs.push(label);
            }
        }
        md.push_str(&format!("**首发 ({})**：{}\n\n", starters.len(), starters.join("、")));
        if !subs.is_empty() {
            md.push_str(&format!("**替补 ({})**：{}\n\n", subs.len(), subs.join("、")));
        }
    }

    (md, has_any)
}

#[derive(Debug, Clone)]
pub struct PrematchSnapshot {
    pub title: String,
    pub markdown: String,
    pub has_lineups: bool,
    pub lineup_sig: String,
    pub key_titles: Vec<String>,
}

fn is_key_prematch_title(title: &str) -> bool {
    let lower = title.to_lowercase();
    const KEYWORDS: &[&str] = &[
        "lineup",
        "line-up",
        "starting xi",
        " xi",
        "team news",
        "injury",
        "injured",
        "ruled out",
        "late change",
        "withdraw",
        "replaces",
        "confirmed",
        "official",
        "squad",
        "bench",
        "starts",
        "press conference",
        "breaking",
    ];
    KEYWORDS.iter().any(|k| lower.contains(k))
}

fn normalize_title_key(title: &str) -> String {
    title
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .take(55)
        .collect()
}

/// Build Pre-Match Report (Lineups, Official YouTube Press Conference, Club/PL Official Preview, Socials, Media)
pub async fn build_prematch_report(match_info: &MatchInfo) -> Result<PrematchSnapshot> {
    let now_local = Local::now();
    let title = format!(
        "赛前汇总：{} vs {} ({})",
        match_info.home_team,
        match_info.away_team,
        match_info.kickoff_local
    );

    let press_query = format!(
        "\"Hull City\" (\"press conference\" OR \"team news\" OR \"injury\" OR \"preview\" OR \"{}\") when:4d",
        match_info.opponent
    );
    let official_query = format!(
        "(site:wearehullcity.co.uk OR site:premierleague.com) \"Hull City\" (\"{}\" OR preview OR \"team news\" OR injury OR matchday) when:7d",
        match_info.opponent
    );
    let social_query = format!(
        "(site:x.com/HullCity OR site:twitter.com/HullCity OR site:instagram.com/hullcity) (\"{}\" OR matchday OR lineup OR XI OR squad OR press) when:5d",
        match_info.opponent
    );

    let (summary_res, official_pre, yt_all, social_pre, press_news) = tokio::join!(
        fetch_espn_summary(&match_info.id),
        fetch_google_news_rss(&official_query, 10),
        fetch_hull_youtube_feed(10),
        fetch_google_news_rss(&social_query, 10),
        fetch_google_news_rss(&press_query, 14)
    );

    let opp_lower = match_info.opponent.to_lowercase();
    let yt_pre: Vec<NewsItem> = yt_all
        .into_iter()
        .filter(|v| {
            let tl = v.title.to_lowercase();
            tl.contains("press conference")
                || tl.contains("pre-match")
                || tl.contains("preview")
                || tl.contains("training")
                || (!opp_lower.is_empty() && tl.contains(&opp_lower))
        })
        .take(6)
        .collect();

    let mut md = String::new();
    md.push_str(&format!("# {}\n\n", title));
    md.push_str(&format!(
        "- 赛事：{}\n- 对阵：**{}（主） vs {}（客）**\n- 开球时间（本地）：`{}`\n- 球场：{}\n- 采集时间（本地）：`{}`\n\n",
        match_info.competition,
        match_info.home_team,
        match_info.away_team,
        match_info.kickoff_local,
        if match_info.venue.is_empty() { "未知" } else { &match_info.venue },
        now_local.format("%Y-%m-%d %H:%M:%S")
    ));

    let mut has_lineups = false;
    let mut lineup_sig = String::new();
    md.push_str("## 📋 首发与替补名单\n\n");
    if let Ok(sum) = &summary_res {
        let (lineup_md, ok) = extract_lineups_md(sum);
        has_lineups = ok;
        if ok {
            lineup_sig = lineup_md.trim().to_string();
            md.push_str(&lineup_md);
        }
    }
    if !has_lineups {
        // Fallback: try local Windows WinRT OCR on official lineup poster image
        if let Some(ocr_res) = crate::ocr::try_auto_ocr_official_lineup(&match_info.opponent).await {
            has_lineups = true;
            lineup_sig = ocr_res.markdown.trim().to_string();
            md.push_str(&ocr_res.markdown);
        } else {
            md.push_str("⏳ 官方首发名单尚未公布（通常在开球前 75 分钟公布，后台会在赛前每 10 分钟自动巡检，并支持在面板中拖入官方首发图本地 OCR 识别）。\n\n");
        }
    }

    let mut seen = HashSet::new();
    let yt_pre = dedup_against(yt_pre, &mut seen);
    let official_pre = dedup_against(official_pre, &mut seen);
    let social_pre = dedup_against(social_pre, &mut seen);
    let press_news = dedup_against(press_news, &mut seen);

    // Collect key pre-match titles (official club/PL/YouTube/social + critical lineup/injury media headlines)
    let mut key_titles = Vec::new();
    for item in yt_pre
        .iter()
        .chain(official_pre.iter())
        .chain(social_pre.iter())
    {
        let k = normalize_title_key(&item.title);
        if !k.is_empty() {
            key_titles.push(k);
        }
    }
    for item in &press_news {
        if is_key_prematch_title(&item.title) {
            let k = normalize_title_key(&item.title);
            if !k.is_empty() {
                key_titles.push(k);
            }
        }
    }

    append_news_section(
        &mut md,
        "🎬 官方 YouTube 赛前发布会与训练视频",
        &yt_pre,
        "暂未检索到本场官方赛前视频。",
    );
    append_news_section(
        &mut md,
        "🏛️ 球队官网 & 英超官网赛前前瞻",
        &official_pre,
        "暂未检索到官网/英超官网赛前报道。",
    );
    append_news_section(
        &mut md,
        "📱 球队官方社媒赛前动态 (@HullCity X / Instagram)",
        &social_pre,
        "暂未检索到赛前官方社媒动态。",
    );
    append_news_section(
        &mut md,
        "🎙️ 媒体赛前新闻发布会 / 伤停与前瞻报道",
        &press_news,
        "暂未检索到相关媒体赛前报道。",
    );

    Ok(PrematchSnapshot {
        title,
        markdown: md,
        has_lineups,
        lineup_sig,
        key_titles,
    })
}

/// Build Post-Match Report (Result, Stats, Key Events, Article, Commentary & Reactions)
pub async fn build_postmatch_report(match_info: &MatchInfo) -> Result<(String, String)> {
    let now_local = Local::now();
    let summary = fetch_espn_summary(&match_info.id).await?;

    // Extract authoritative final score & result from header
    let mut home_name = match_info.home_team.clone();
    let mut away_name = match_info.away_team.clone();
    let mut home_score = match_info.home_score.clone().unwrap_or_else(|| "-".into());
    let mut away_score = match_info.away_score.clone().unwrap_or_else(|| "-".into());
    let mut hull_outcome = "已完场";

    if let Some(comps) = summary
        .get("header")
        .and_then(|h| h.get("competitions"))
        .and_then(|c| c.as_array())
        .and_then(|a| a.first())
        .and_then(|c| c.get("competitors"))
        .and_then(|c| c.as_array())
    {
        for c in comps {
            let ha = c.get("homeAway").and_then(|v| v.as_str()).unwrap_or("");
            let tid = c
                .get("team")
                .and_then(|t| t.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let tname = c
                .get("team")
                .and_then(|t| t.get("displayName"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let sc = c
                .get("score")
                .and_then(|v| v.as_str())
                .unwrap_or("-")
                .to_string();
            if ha == "home" {
                home_name = tname.to_string();
                home_score = sc;
            } else {
                away_name = tname.to_string();
                away_score = sc;
            }
            if tid == HULL_TEAM_ID {
                if let Some(w) = c.get("winner").and_then(|v| v.as_bool()) {
                    hull_outcome = if w { "胜 (WIN)" } else { "未胜" };
                }
            }
        }
        if let (Ok(hs), Ok(as_)) = (home_score.parse::<i32>(), away_score.parse::<i32>()) {
            hull_outcome = if hs == as_ {
                "平 (DRAW)"
            } else if (match_info.is_home && hs > as_) || (!match_info.is_home && as_ > hs) {
                "胜 (WIN)"
            } else {
                "负 (LOSS)"
            };
        }
    }

    let title = format!(
        "赛后汇总：{} {} - {} {} [赫尔城{}]",
        home_name, home_score, away_score, away_name, hull_outcome
    );

    let reaction_query = format!(
        "\"Hull City\" (\"reaction\" OR \"verdict\" OR \"player ratings\" OR \"post-match\" OR \"{}\") when:4d",
        match_info.opponent
    );
    let official_post_query = format!(
        "(site:wearehullcity.co.uk OR site:premierleague.com) \"Hull City\" (\"{}\" OR report OR reaction OR highlights) when:7d",
        match_info.opponent
    );
    let social_post_query = format!(
        "(site:x.com/HullCity OR site:twitter.com/HullCity OR site:instagram.com/hullcity) (\"{}\" OR FT OR \"full-time\" OR win OR reaction) when:5d",
        match_info.opponent
    );
    let (reaction_news, official_post, yt_all, social_post) = tokio::join!(
        fetch_google_news_rss(&reaction_query, 14),
        fetch_google_news_rss(&official_post_query, 10),
        fetch_hull_youtube_feed(10),
        fetch_google_news_rss(&social_post_query, 10)
    );
    let opp_lower = match_info.opponent.to_lowercase();
    let yt_post: Vec<NewsItem> = yt_all
        .into_iter()
        .filter(|v| {
            let tl = v.title.to_lowercase();
            (!opp_lower.is_empty() && tl.contains(&opp_lower))
                || tl.contains("post-match")
                || tl.contains("highlights")
                || tl.contains("reaction")
        })
        .take(6)
        .collect();
    let mut post_seen = HashSet::new();
    let yt_post = dedup_against(yt_post, &mut post_seen);
    let official_post = dedup_against(official_post, &mut post_seen);
    let social_post = dedup_against(social_post, &mut post_seen);
    let reaction_news = dedup_against(reaction_news, &mut post_seen);

    let mut md = String::new();
    md.push_str(&format!("# {}\n\n", title));
    md.push_str(&format!(
        "- 赛事：{}\n- 开球时间（本地）：`{}`\n- 最终比分：**{} {} - {} {}**\n- 赫尔城赛果：**{}**\n- 采集时间（本地）：`{}`\n\n",
        match_info.competition,
        match_info.kickoff_local,
        home_name,
        home_score,
        away_score,
        away_name,
        hull_outcome,
        now_local.format("%Y-%m-%d %H:%M:%S")
    ));

    // Statistics Table
    md.push_str("## 📊 技术统计\n\n");
    if let Some(teams) = summary
        .get("boxscore")
        .and_then(|b| b.get("teams"))
        .and_then(|t| t.as_array())
    {
        if teams.len() == 2 {
            let t0_name = teams[0]
                .get("team")
                .and_then(|t| t.get("displayName"))
                .and_then(|v| v.as_str())
                .unwrap_or("Team A");
            let t1_name = teams[1]
                .get("team")
                .and_then(|t| t.get("displayName"))
                .and_then(|v| v.as_str())
                .unwrap_or("Team B");
            md.push_str(&format!("| 统计项 | {} | {} |\n| --- | :---: | :---: |\n", t0_name, t1_name));

            if let (Some(s0), Some(s1)) = (
                teams[0].get("statistics").and_then(|v| v.as_array()),
                teams[1].get("statistics").and_then(|v| v.as_array()),
            ) {
                for stat in s0 {
                    let key = stat.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    let label = stat.get("label").and_then(|v| v.as_str()).unwrap_or(key);
                    let v0 = stat.get("displayValue").and_then(|v| v.as_str()).unwrap_or("-");
                    let v1 = s1
                        .iter()
                        .find(|x| x.get("name").and_then(|v| v.as_str()) == Some(key))
                        .and_then(|x| x.get("displayValue"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("-");
                    md.push_str(&format!("| {} | {} | {} |\n", label, v0, v1));
                }
            }
            md.push('\n');
        }
    } else {
        md.push_str("暂无技术统计数据。\n\n");
    }

    // Key Events (Goals, Cards, Substitutions)
    md.push_str("## ⚽ 关键事件\n\n");
    if let Some(events) = summary.get("keyEvents").and_then(|v| v.as_array()) {
        let mut count = 0;
        for ev in events {
            let text = ev.get("text").and_then(|v| v.as_str()).unwrap_or("").trim();
            if text.is_empty() {
                continue;
            }
            let clock = ev
                .get("clock")
                .and_then(|c| c.get("displayValue"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let etype = ev
                .get("type")
                .and_then(|t| t.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            md.push_str(&format!("- `{}` **{}**：{}\n", clock, etype, text));
            count += 1;
        }
        if count == 0 {
            md.push_str("暂无关键事件记录。\n");
        }
    } else {
        md.push_str("暂无关键事件记录。\n");
    }
    md.push('\n');

    // Lineups
    let (lineup_md, has_lineups) = extract_lineups_md(&summary);
    if has_lineups {
        md.push_str("## 📋 双方阵容\n\n");
        md.push_str(&lineup_md);
    }

    // Official/ESPN Match Report Article
    if let Some(article) = summary.get("article") {
        let headline = article
            .get("headline")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let story = article
            .get("story")
            .and_then(|v| v.as_str())
            .map(strip_html)
            .unwrap_or_default();
        if !headline.is_empty() || !story.is_empty() {
            md.push_str("## 📝 赛后战报\n\n");
            if !headline.is_empty() {
                md.push_str(&format!("**{}**\n\n", headline));
            }
            if !story.is_empty() {
                let excerpt: String = story.chars().take(3500).collect();
                md.push_str(&excerpt);
                md.push_str("\n\n");
            }
        }
    }

    // Commentary Highlights (Goals, cards, big moments)
    if let Some(comms) = summary.get("commentary").and_then(|v| v.as_array()) {
        let highlights: Vec<String> = comms
            .iter()
            .filter_map(|c| {
                let text = c.get("text").and_then(|v| v.as_str()).unwrap_or("").trim();
                let lower = text.to_lowercase();
                if lower.contains("goal!")
                    || lower.contains("red card")
                    || lower.contains("penalty")
                    || lower.contains("hits the")
                    || lower.contains("match ends")
                {
                    let t = c
                        .get("time")
                        .and_then(|tm| tm.get("displayValue"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    Some(format!("- `{}` {}", t, text))
                } else {
                    None
                }
            })
            .take(20)
            .collect();
        if !highlights.is_empty() {
            md.push_str("## 🗣️ 比赛关键文字解说\n\n");
            for h in highlights {
                md.push_str(&h);
                md.push('\n');
            }
            md.push('\n');
        }
    }

    // Official YouTube, Club/PL Websites, Social Media, and Media Reactions
    append_news_section(
        &mut md,
        "🎬 官方 YouTube 赛后主帅采访与比赛集锦",
        &yt_post,
        "暂未检索到本场官方赛后视频（完场后官方通常在数小时内上传）。",
    );
    append_news_section(
        &mut md,
        "🏛️ 球队官网 & 英超官网赛后战报",
        &official_post,
        "暂未检索到官网/英超官网赛后报道。",
    );
    append_news_section(
        &mut md,
        "📱 球队官方社媒赛后动态 (@HullCity X / Instagram)",
        &social_post,
        "暂未检索到官方社媒赛后帖文。",
    );
    append_news_section(
        &mut md,
        "💬 赛后评论 / 球员评分与英媒反馈",
        &reaction_news,
        "暂未检索到赛后评论报道（刚完场时媒体报道可能延迟 15~30 分钟发布）。",
    );

    Ok((title, md))
}

fn strip_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&rsquo;", "'")
        .replace("&ldquo;", "\"")
        .replace("&rdquo;", "\"")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
