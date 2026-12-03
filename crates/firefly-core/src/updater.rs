//! GitHub Release automatic update checker for FireflyStage.

use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const DEFAULT_GITHUB_REPO: &str = "Morphling0717/FireflyStage";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub has_update: bool,
    pub release_name: Option<String>,
    pub release_notes: Option<String>,
    pub html_url: Option<String>,
    pub asset_download_url: Option<String>,
    pub published_at: Option<String>,
    pub checked_at_ms: i64,
    pub status_message: String,
}

fn parse_semver_tuple(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let (core, has_pre) = match trimmed.split_once('-') {
        Some((c, _)) => (c, true),
        None => (trimmed, false),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch, has_pre))
}

/// Returns true when `latest` is strictly newer than `current`.
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver_tuple(current), parse_semver_tuple(latest)) {
        (Some((c_maj, c_min, c_pat, c_pre)), Some((l_maj, l_min, l_pat, l_pre))) => {
            if (l_maj, l_min, l_pat) != (c_maj, c_min, c_pat) {
                (l_maj, l_min, l_pat) > (c_maj, c_min, c_pat)
            } else {
                // Stable release is newer than same-version prerelease
                c_pre && !l_pre
            }
        }
        _ => false,
    }
}

/// Check GitHub Releases API for the latest published release of FireflyStage.
pub async fn check_github_release(current_version: &str, repo: &str) -> UpdateCheckResult {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let repo_clean = if repo.trim().is_empty() {
        DEFAULT_GITHUB_REPO
    } else {
        repo.trim()
    };
    let api_url = format!("https://api.github.com/repos/{repo_clean}/releases/latest");
    let releases_page = format!("https://github.com/{repo_clean}/releases");

    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent(format!("FireflyStage/{current_version}"))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return UpdateCheckResult {
                current_version: current_version.into(),
                latest_version: None,
                has_update: false,
                release_name: None,
                release_notes: None,
                html_url: Some(releases_page),
                asset_download_url: None,
                published_at: None,
                checked_at_ms: now_ms,
                status_message: format!("初始化更新检查客户端失败: {e}"),
            };
        }
    };

    let resp = match client
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return UpdateCheckResult {
                current_version: current_version.into(),
                latest_version: None,
                has_update: false,
                release_name: None,
                release_notes: None,
                html_url: Some(releases_page),
                asset_download_url: None,
                published_at: None,
                checked_at_ms: now_ms,
                status_message: format!("无法连接 GitHub 检查更新: {e}"),
            };
        }
    };

    if resp.status().as_u16() == 404 {
        return UpdateCheckResult {
            current_version: current_version.into(),
            latest_version: Some(current_version.into()),
            has_update: false,
            release_name: None,
            release_notes: None,
            html_url: Some(releases_page),
            asset_download_url: None,
            published_at: None,
            checked_at_ms: now_ms,
            status_message: format!("当前版本 v{current_version}（仓库尚未发布正式 Release）"),
        };
    }

    if !resp.status().is_success() {
        return UpdateCheckResult {
            current_version: current_version.into(),
            latest_version: None,
            has_update: false,
            release_name: None,
            release_notes: None,
            html_url: Some(releases_page),
            asset_download_url: None,
            published_at: None,
            checked_at_ms: now_ms,
            status_message: format!("GitHub API 返回状态码 {}", resp.status()),
        };
    }

    let json: serde_json::Value = match resp.json().await {
        Ok(v) => v,
        Err(e) => {
            return UpdateCheckResult {
                current_version: current_version.into(),
                latest_version: None,
                has_update: false,
                release_name: None,
                release_notes: None,
                html_url: Some(releases_page),
                asset_download_url: None,
                published_at: None,
                checked_at_ms: now_ms,
                status_message: format!("解析 Release 信息失败: {e}"),
            };
        }
    };

    let tag = json["tag_name"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_string();
    let latest_clean = tag.trim_start_matches(['v', 'V']).to_string();
    let has_update = is_newer_version(current_version, &tag);
    let release_name = json["name"].as_str().map(|s| s.to_string());
    let release_notes = json["body"].as_str().map(|s| s.to_string());
    let html_url = json["html_url"]
        .as_str()
        .map(|s| s.to_string())
        .or(Some(releases_page));
    let published_at = json["published_at"].as_str().map(|s| s.to_string());

    // Auto-select Windows NSIS .exe (preferred) or .msi installer asset
    let asset_download_url = json["assets"].as_array().and_then(|assets| {
        let mut exe_url = None;
        let mut msi_url = None;
        for a in assets {
            let name = a["name"].as_str().unwrap_or_default().to_lowercase();
            let dl = a["browser_download_url"].as_str();
            if name.ends_with(".exe") {
                exe_url = dl.map(str::to_string);
            } else if name.ends_with(".msi") {
                msi_url = dl.map(str::to_string);
            }
        }
        exe_url.or(msi_url)
    });

    let status_message = if has_update {
        format!("发现新版本 v{latest_clean}（当前 v{current_version}）")
    } else {
        format!("已是最新版本 v{current_version}")
    };

    UpdateCheckResult {
        current_version: current_version.into(),
        latest_version: if latest_clean.is_empty() {
            None
        } else {
            Some(latest_clean)
        },
        has_update,
        release_name,
        release_notes,
        html_url,
        asset_download_url,
        published_at,
        checked_at_ms: now_ms,
        status_message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_versions_correctly() {
        assert!(is_newer_version("0.1.0", "v0.1.1"));
        assert!(is_newer_version("0.1.0", "v0.2.0"));
        assert!(is_newer_version("0.1.0-beta.1", "v0.1.0"));
        assert!(!is_newer_version("0.1.0", "v0.1.0"));
        assert!(!is_newer_version("0.2.0", "v0.1.9"));
        assert!(!is_newer_version("0.1.0", "v0.1.0-rc.1"));
    }
}
