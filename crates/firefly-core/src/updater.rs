//! Signed China-mirror-first automatic updater for FireflyStage.
//!
//! - Primary feed: `https://firefly.uliuli.cn/updates/latest.json` (Hong Kong mirror, Ed25519 signed).
//! - Fallback feed: GitHub Releases API (read-only metadata + browser link; NEVER silently falls back on signature tampering).
//! - In-app streaming downloader with progress events, multi-URL failover, SHA-256 verification, and TOCTOU pre-launch re-check.
//! - Live-safe: never auto-restarts or auto-installs during a live stream.

use base64::Engine as _;
use ed25519_dalek::{Signature, VerifyingKey};
use parking_lot::Mutex;
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;
use url::Url;

pub const DEFAULT_GITHUB_REPO: &str = "Morphling0717/FireflyStage";
pub const DEFAULT_MIRROR_FEED_URL: &str = "https://firefly.uliuli.cn/updates/latest.json";
/// 32-byte raw Ed25519 verifying public key for `firefly.uliuli.cn` signed manifests (Base64).
pub const DEFAULT_UPDATE_PUBLIC_KEY_B64: &str = "2dEoPjxWcigXGfO8NcEyH+qL34KtYFTHVL/o/nynFdM=";
pub const MAX_INSTALLER_SIZE_BYTES: u64 = 512 * 1024 * 1024;

const ALLOWED_DOWNLOAD_HOSTS: &[&str] = &[
    "firefly.uliuli.cn",
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

fn default_stage_idle() -> String {
    "idle".to_string()
}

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
    /// `"china_mirror"` | `"github"` | `""`
    #[serde(default)]
    pub source: String,
    /// True only when the manifest passed strict Ed25519 signature verification.
    #[serde(default)]
    pub verified: bool,
    /// True when an Ed25519-verified Windows installer can be downloaded inside the app.
    #[serde(default)]
    pub can_download: bool,
    /// `"idle"` | `"checking"` | `"available"` | `"downloading"` | `"verifying"` | `"ready"` | `"error"`
    #[serde(default = "default_stage_idle")]
    pub stage: String,
    #[serde(default)]
    pub installer_file_name: Option<String>,
    #[serde(default)]
    pub installer_size: u64,
    #[serde(default)]
    pub installer_sha256: Option<String>,
    #[serde(default)]
    pub downloaded_bytes: u64,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub percent: u8,
    #[serde(default)]
    pub speed_bytes_per_sec: u64,
    #[serde(default)]
    pub error: Option<String>,
}

impl UpdateCheckResult {
    pub fn initial(current_version: &str, repo: &str) -> Self {
        Self {
            current_version: current_version.to_string(),
            latest_version: Some(current_version.to_string()),
            has_update: false,
            release_name: None,
            release_notes: None,
            html_url: Some(format!("https://github.com/{repo}/releases")),
            asset_download_url: None,
            published_at: None,
            checked_at_ms: 0,
            status_message: format!("当前版本 v{current_version}"),
            source: String::new(),
            verified: false,
            can_download: false,
            stage: "idle".to_string(),
            installer_file_name: None,
            installer_size: 0,
            installer_sha256: None,
            downloaded_bytes: 0,
            total_bytes: 0,
            percent: 0,
            speed_bytes_per_sec: 0,
            error: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawWindowsAsset {
    file_name: String,
    size: u64,
    sha256: String,
    urls: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSignedManifest {
    schema: u32,
    version: String,
    title: String,
    published_at: String,
    notes: String,
    release_page_url: String,
    windows: RawWindowsAsset,
    signature: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CanonicalWindowsAsset<'a> {
    file_name: &'a str,
    size: u64,
    sha256: &'a str,
    urls: &'a [String],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CanonicalManifestPayload<'a> {
    schema: u32,
    version: &'a str,
    title: &'a str,
    published_at: &'a str,
    notes: &'a str,
    release_page_url: &'a str,
    windows: CanonicalWindowsAsset<'a>,
}

#[derive(Debug, Clone)]
pub struct VerifiedManifest {
    pub version: String,
    pub title: String,
    pub notes: String,
    pub published_at: String,
    pub release_page_url: String,
    pub file_name: String,
    pub size: u64,
    pub sha256: String,
    pub urls: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestError {
    /// Cryptographic Ed25519 signature verification failed — MUST NEVER silently fall back!
    InvalidSignature(String),
    /// Structural / schema / host / filename validation error.
    InvalidFormat(String),
}

impl std::fmt::Display for ManifestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ManifestError::InvalidSignature(s) | ManifestError::InvalidFormat(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for ManifestError {}

fn parse_semver_tuple(raw: &str) -> Option<(u64, u64, u64, bool, String)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let (core, pre) = match trimmed.split_once('-') {
        Some((c, p)) => (c, Some(p.to_string())),
        None => (trimmed, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let has_pre = pre.as_ref().is_some_and(|s| !s.is_empty());
    Some((major, minor, patch, has_pre, pre.unwrap_or_default()))
}

/// Returns true when `latest` is strictly newer than `current`.
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver_tuple(current), parse_semver_tuple(latest)) {
        (
            Some((c_maj, c_min, c_pat, c_pre, c_pre_str)),
            Some((l_maj, l_min, l_pat, l_pre, l_pre_str)),
        ) => {
            if (l_maj, l_min, l_pat) != (c_maj, c_min, c_pat) {
                (l_maj, l_min, l_pat) > (c_maj, c_min, c_pat)
            } else if c_pre != l_pre {
                // Stable release is newer than same-version prerelease
                c_pre && !l_pre
            } else {
                l_pre && l_pre_str > c_pre_str
            }
        }
        _ => false,
    }
}

fn installer_filename_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^FireflyStage_[0-9A-Za-z._-]+-setup\.exe$").expect("valid installer regex")
    })
}

fn installer_version_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^FireflyStage_([0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?)_x64-setup\.exe$")
            .expect("valid version regex")
    })
}

pub fn is_safe_installer_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.contains("..")
        && !name.contains('/')
        && !name.contains('\\')
        && installer_filename_regex().is_match(name)
}

pub fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn is_safe_release_url(raw: &str, repo: &str) -> bool {
    if raw.len() > 512 {
        return false;
    }
    let Ok(parsed) = Url::parse(raw) else {
        return false;
    };
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    parsed
        .host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("github.com"))
        && parsed.path().starts_with(&format!("/{repo}/releases/"))
}

pub fn is_safe_download_url(raw: &str, allow_loopback: bool) -> bool {
    if raw.len() > 1024 {
        return false;
    }
    let Ok(parsed) = Url::parse(raw) else {
        return false;
    };
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    if allow_loopback
        && parsed.scheme() == "http"
        && (host.eq_ignore_ascii_case("127.0.0.1") || host.eq_ignore_ascii_case("localhost"))
    {
        return true;
    }
    parsed.scheme() == "https"
        && ALLOWED_DOWNLOAD_HOSTS
            .iter()
            .any(|allowed| host.eq_ignore_ascii_case(allowed))
}

fn decode_verifying_key(pub_key_b64: &str) -> Result<VerifyingKey, ManifestError> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(pub_key_b64.trim())
        .map_err(|_| ManifestError::InvalidFormat("内置更新公钥格式无效".into()))?;
    // Accept either raw 32-byte Ed25519 key or 44-byte X.509 SPKI DER (last 32 bytes).
    let key_slice: &[u8] = if raw.len() == 32 {
        &raw
    } else if raw.len() == 44 {
        &raw[12..44]
    } else {
        return Err(ManifestError::InvalidFormat("内置更新公钥长度无效".into()));
    };
    let key_arr: [u8; 32] = key_slice
        .try_into()
        .map_err(|_| ManifestError::InvalidFormat("内置更新公钥字节无效".into()))?;
    VerifyingKey::from_bytes(&key_arr)
        .map_err(|_| ManifestError::InvalidFormat("内置更新公钥解析失败".into()))
}

/// Strictly parse and cryptographically verify an Ed25519-signed `latest.json` manifest.
pub fn verify_signed_manifest_json(
    raw_json: &str,
    public_key_b64: &str,
    allow_loopback: bool,
) -> Result<VerifiedManifest, ManifestError> {
    let raw: RawSignedManifest = serde_json::from_str(raw_json)
        .map_err(|e| ManifestError::InvalidFormat(format!("更新清单 JSON 解析失败: {e}")))?;

    if raw.schema != 1 {
        return Err(ManifestError::InvalidFormat("更新清单格式版本不受支持".into()));
    }
    let Some((maj, min, pat, has_pre, pre_str)) = parse_semver_tuple(&raw.version) else {
        return Err(ManifestError::InvalidFormat("更新清单版本号无效".into()));
    };
    if raw.signature.trim().is_empty() {
        return Err(ManifestError::InvalidSignature(
            "更新清单缺少 Ed25519 数字签名，已拒绝使用".into(),
        ));
    }
    if raw.title.len() > 512 || raw.notes.len() > 32_768 || raw.published_at.len() > 64 {
        return Err(ManifestError::InvalidFormat("更新清单字段长度超出安全限制".into()));
    }
    if !is_safe_installer_filename(&raw.windows.file_name) {
        return Err(ManifestError::InvalidFormat("更新清单安装包文件名无效".into()));
    }
    if !is_valid_sha256_hex(&raw.windows.sha256) {
        return Err(ManifestError::InvalidFormat("更新清单安装包 SHA-256 哈希无效".into()));
    }
    if raw.windows.size == 0 || raw.windows.size > MAX_INSTALLER_SIZE_BYTES {
        return Err(ManifestError::InvalidFormat("更新清单安装包体积超出安全范围".into()));
    }
    if raw.windows.urls.is_empty() || raw.windows.urls.len() > 5 {
        return Err(ManifestError::InvalidFormat("更新清单缺少有效下载地址".into()));
    }
    for u in &raw.windows.urls {
        if !is_safe_download_url(u, allow_loopback) {
            return Err(ManifestError::InvalidFormat(
                "更新清单包含不受信任的下载地址".into(),
            ));
        }
    }

    // Reconstruct exact canonical payload BEFORE any trimming or display normalization.
    let canonical = CanonicalManifestPayload {
        schema: raw.schema,
        version: &raw.version,
        title: &raw.title,
        published_at: &raw.published_at,
        notes: &raw.notes,
        release_page_url: &raw.release_page_url,
        windows: CanonicalWindowsAsset {
            file_name: &raw.windows.file_name,
            size: raw.windows.size,
            sha256: &raw.windows.sha256,
            urls: &raw.windows.urls,
        },
    };
    let payload_bytes = serde_json::to_vec(&canonical)
        .map_err(|e| ManifestError::InvalidFormat(format!("序列化验签载荷失败: {e}")))?;

    let verifying_key = decode_verifying_key(public_key_b64)?;
    let sig_bytes = base64::engine::general_purpose::STANDARD
        .decode(raw.signature.trim())
        .map_err(|_| {
            ManifestError::InvalidSignature("更新清单数字签名编码无效，已拒绝使用".into())
        })?;
    let sig_arr: [u8; 64] = sig_bytes.try_into().map_err(|_| {
        ManifestError::InvalidSignature("更新清单数字签名长度异常，已拒绝使用".into())
    })?;
    let signature = Signature::from_bytes(&sig_arr);
    verifying_key
        .verify_strict(&payload_bytes, &signature)
        .map_err(|_| {
            ManifestError::InvalidSignature(
                "更新清单 Ed25519 数字签名校验失败，已拒绝使用（防篡改保护）".into(),
            )
        })?;

    let normalized_ver = if has_pre {
        format!("{maj}.{min}.{pat}-{pre_str}")
    } else {
        format!("{maj}.{min}.{pat}")
    };

    Ok(VerifiedManifest {
        version: normalized_ver,
        title: raw.title.trim().chars().take(140).collect(),
        notes: raw
            .notes
            .replace("\r\n", "\n")
            .trim()
            .chars()
            .take(2400)
            .collect(),
        published_at: raw.published_at,
        release_page_url: raw.release_page_url,
        file_name: raw.windows.file_name,
        size: raw.windows.size,
        sha256: raw.windows.sha256.to_ascii_lowercase(),
        urls: raw.windows.urls,
    })
}

/// Compute lowercase hex SHA-256 and exact byte length of a file on disk.
pub fn hash_file_sha256(path: &Path) -> std::io::Result<(String, u64)> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total = total.saturating_add(n as u64);
    }
    Ok((hex::encode(hasher.finalize()), total))
}

/// Remove leftover `.downloading` partial files and installers whose version is `<= current_version`.
pub fn cleanup_stale_installers_in_dir(dir: &Path, current_version: &str) -> Vec<String> {
    let mut removed = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return removed;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()).map(str::to_string) else {
            continue;
        };
        if name.ends_with(".downloading") {
            if std::fs::remove_file(&path).is_ok() {
                removed.push(name);
            }
            continue;
        }
        if let Some(caps) = installer_version_regex().captures(&name) {
            if let Some(ver_match) = caps.get(1) {
                let file_ver = ver_match.as_str();
                if !is_newer_version(current_version, file_ver)
                    && std::fs::remove_file(&path).is_ok()
                {
                    removed.push(name);
                }
            }
        }
    }
    removed
}

fn build_http_client(current_version: &str, timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(8))
        .user_agent(format!("FireflyStage/{current_version}"))
        .build()
        .map_err(|e| format!("初始化网络客户端失败: {e}"))
}

async fn fetch_mirror_manifest(
    current_version: &str,
    feed_url: &str,
    public_key_b64: &str,
    allow_loopback: bool,
) -> Result<VerifiedManifest, MirrorFetchError> {
    let client =
        build_http_client(current_version, Duration::from_secs(10)).map_err(MirrorFetchError::Network)?;
    let resp = client
        .get(feed_url)
        .header("Accept", "application/json")
        .header("Cache-Control", "no-cache, no-store")
        .send()
        .await
        .map_err(|e| MirrorFetchError::Network(format!("无法连接中国镜像更新源: {e}")))?;
    if !resp.status().is_success() {
        return Err(MirrorFetchError::Network(format!(
            "中国镜像更新源暂不可用（HTTP {}）",
            resp.status().as_u16()
        )));
    }
    let text = resp
        .text()
        .await
        .map_err(|e| MirrorFetchError::Network(format!("读取中国镜像更新清单失败: {e}")))?;
    match verify_signed_manifest_json(&text, public_key_b64, allow_loopback) {
        Ok(m) => Ok(m),
        Err(ManifestError::InvalidSignature(msg)) => Err(MirrorFetchError::SignatureTampered(msg)),
        Err(ManifestError::InvalidFormat(msg)) => Err(MirrorFetchError::Network(msg)),
    }
}

enum MirrorFetchError {
    SignatureTampered(String),
    Network(String),
}

/// Check GitHub Releases API as fallback (read-only metadata + browser link).
pub async fn check_github_release(current_version: &str, repo: &str) -> UpdateCheckResult {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let repo_clean = if repo.trim().is_empty() {
        DEFAULT_GITHUB_REPO
    } else {
        repo.trim()
    };
    let api_url = format!("https://api.github.com/repos/{repo_clean}/releases/latest");
    let releases_page = format!("https://github.com/{repo_clean}/releases");

    let client = match build_http_client(current_version, Duration::from_secs(8)) {
        Ok(c) => c,
        Err(msg) => {
            let mut r = UpdateCheckResult::initial(current_version, repo_clean);
            r.checked_at_ms = now_ms;
            r.stage = "error".into();
            r.status_message = msg.clone();
            r.error = Some(msg);
            return r;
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
            let msg = format!("无法连接 GitHub 检查更新: {e}");
            let mut r = UpdateCheckResult::initial(current_version, repo_clean);
            r.checked_at_ms = now_ms;
            r.stage = "error".into();
            r.status_message = msg.clone();
            r.error = Some(msg);
            return r;
        }
    };

    if resp.status().as_u16() == 404 {
        let mut r = UpdateCheckResult::initial(current_version, repo_clean);
        r.checked_at_ms = now_ms;
        r.source = "github".into();
        r.status_message = format!("当前版本 v{current_version}（仓库尚未发布正式 Release）");
        return r;
    }

    if !resp.status().is_success() {
        let msg = if resp.status().as_u16() == 403 {
            "GitHub API 访问频次受限，请稍后再试".to_string()
        } else {
            format!("GitHub API 返回状态码 {}", resp.status())
        };
        let mut r = UpdateCheckResult::initial(current_version, repo_clean);
        r.checked_at_ms = now_ms;
        r.stage = "error".into();
        r.status_message = msg.clone();
        r.error = Some(msg);
        return r;
    }

    let json: serde_json::Value = match resp.json().await {
        Ok(v) => v,
        Err(e) => {
            let msg = format!("解析 GitHub Release 信息失败: {e}");
            let mut r = UpdateCheckResult::initial(current_version, repo_clean);
            r.checked_at_ms = now_ms;
            r.stage = "error".into();
            r.status_message = msg.clone();
            r.error = Some(msg);
            return r;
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
    let release_notes = json["body"]
        .as_str()
        .map(|s| s.replace("\r\n", "\n").trim().chars().take(2400).collect());
    let html_url = json["html_url"]
        .as_str()
        .filter(|u| is_safe_release_url(u, repo_clean))
        .map(str::to_string)
        .or(Some(releases_page));
    let published_at = json["published_at"].as_str().map(|s| s.to_string());

    let asset_download_url = json["assets"].as_array().and_then(|assets| {
        let mut exe_url = None;
        let mut msi_url = None;
        for a in assets {
            let name = a["name"].as_str().unwrap_or_default().to_lowercase();
            let dl = a["browser_download_url"]
                .as_str()
                .filter(|u| is_safe_download_url(u, false));
            if name.ends_with(".exe") {
                exe_url = dl.map(str::to_string);
            } else if name.ends_with(".msi") {
                msi_url = dl.map(str::to_string);
            }
        }
        exe_url.or(msi_url)
    });

    let status_message = if has_update {
        format!("发现新版本 v{latest_clean}（当前 v{current_version} · GitHub 备用源）")
    } else {
        format!("已是最新版本 v{current_version}（GitHub 备用源）")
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
        source: "github".into(),
        verified: false,
        can_download: false,
        stage: if has_update {
            "available".into()
        } else {
            "idle".into()
        },
        installer_file_name: None,
        installer_size: 0,
        installer_sha256: None,
        downloaded_bytes: 0,
        total_bytes: 0,
        percent: 0,
        speed_bytes_per_sec: 0,
        error: None,
    }
}

#[derive(Debug, Clone)]
pub struct UpdaterConfig {
    pub current_version: String,
    pub repo: String,
    pub mirror_feed_url: Option<String>,
    pub public_key_b64: String,
    pub updates_dir: PathBuf,
    pub allow_loopback: bool,
    pub github_fallback_enabled: bool,
}

impl UpdaterConfig {
    pub fn production(current_version: impl Into<String>, data_dir: &Path) -> Self {
        Self {
            current_version: current_version.into(),
            repo: DEFAULT_GITHUB_REPO.to_string(),
            mirror_feed_url: Some(DEFAULT_MIRROR_FEED_URL.to_string()),
            public_key_b64: DEFAULT_UPDATE_PUBLIC_KEY_B64.to_string(),
            updates_dir: data_dir.join("updates"),
            allow_loopback: false,
            github_fallback_enabled: true,
        }
    }
}

struct UpdateManagerInner {
    result: UpdateCheckResult,
    download_urls: Vec<String>,
    downloaded_path: Option<PathBuf>,
    check_in_flight: bool,
    cancel_tx: Option<watch::Sender<bool>>,
}

/// Stateful, thread-safe signed update checker, streaming downloader, and TOCTOU installer guard.
pub struct UpdateManager {
    cfg: UpdaterConfig,
    inner: Mutex<UpdateManagerInner>,
}

struct CheckInFlightGuard<'a> {
    inner: &'a Mutex<UpdateManagerInner>,
}

impl Drop for CheckInFlightGuard<'_> {
    fn drop(&mut self) {
        self.inner.lock().check_in_flight = false;
    }
}

struct DownloadCancelGuard<'a> {
    inner: &'a Mutex<UpdateManagerInner>,
    part_path: PathBuf,
}

impl Drop for DownloadCancelGuard<'_> {
    fn drop(&mut self) {
        let mut st = self.inner.lock();
        if st.result.stage == "downloading" || st.result.stage == "verifying" {
            st.cancel_tx = None;
            st.result.stage = if st.result.has_update {
                "available".into()
            } else {
                "idle".into()
            };
            st.result.speed_bytes_per_sec = 0;
            st.result.status_message = "下载连接已中断，请重新点击下载".into();
            let _ = std::fs::remove_file(&self.part_path);
        }
    }
}

impl UpdateManager {
    pub fn new(cfg: UpdaterConfig) -> Self {
        let initial = UpdateCheckResult::initial(&cfg.current_version, &cfg.repo);
        Self {
            cfg,
            inner: Mutex::new(UpdateManagerInner {
                result: initial,
                download_urls: Vec::new(),
                downloaded_path: None,
                check_in_flight: false,
                cancel_tx: None,
            }),
        }
    }

    pub fn current_result(&self) -> UpdateCheckResult {
        self.inner.lock().result.clone()
    }

    pub fn updates_dir(&self) -> &Path {
        &self.cfg.updates_dir
    }

    pub fn cleanup_stale_installers(&self) -> Vec<String> {
        cleanup_stale_installers_in_dir(&self.cfg.updates_dir, &self.cfg.current_version)
    }

    /// Check China mirror first (Ed25519 verified), falling back to GitHub Releases only on
    /// network/HTTP failure (NEVER silently falling back on Ed25519 signature tampering).
    pub async fn check<F>(&self, on_change: F) -> UpdateCheckResult
    where
        F: Fn(UpdateCheckResult),
    {
        {
            let mut st = self.inner.lock();
            if st.check_in_flight
                || st.result.stage == "downloading"
                || st.result.stage == "verifying"
            {
                return st.result.clone();
            }
            st.check_in_flight = true;
        }
        let _in_flight_guard = CheckInFlightGuard { inner: &self.inner };

        let now_ms = chrono::Utc::now().timestamp_millis();
        let mut primary_err: Option<String> = None;

        if let Some(feed_url) = self
            .cfg
            .mirror_feed_url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            match fetch_mirror_manifest(
                &self.cfg.current_version,
                feed_url,
                &self.cfg.public_key_b64,
                self.cfg.allow_loopback,
            )
            .await
            {
                Ok(manifest) => {
                    let has_update = is_newer_version(&self.cfg.current_version, &manifest.version);
                    let release_url = if is_safe_release_url(&manifest.release_page_url, &self.cfg.repo)
                    {
                        manifest.release_page_url.clone()
                    } else {
                        format!("https://github.com/{}/releases", self.cfg.repo)
                    };
                    let mirror_asset_url = manifest.urls.first().cloned();

                    let res = {
                        let mut st = self.inner.lock();
                        st.check_in_flight = false;

                        // Check if this exact verified installer is already ready on disk
                        let candidate_path = self.cfg.updates_dir.join(&manifest.file_name);
                        let already_ready = has_update
                            && st.result.stage == "ready"
                            && st.downloaded_path.as_deref() == Some(candidate_path.as_path())
                            && st.result.installer_sha256.as_deref() == Some(manifest.sha256.as_str());

                        let status_message = if has_update {
                            if already_ready {
                                format!(
                                    "新版本 v{} 已下载校验就绪（中国高速镜像 · Ed25519 已验签）",
                                    manifest.version
                                )
                            } else {
                                format!(
                                    "发现新版本 v{}（当前 v{} · 中国高速镜像 · Ed25519 已验签）",
                                    manifest.version, self.cfg.current_version
                                )
                            }
                        } else {
                            format!(
                                "已是最新版本 v{}（中国高速镜像 · Ed25519 已验签）",
                                self.cfg.current_version
                            )
                        };

                        st.download_urls = if has_update {
                            manifest.urls.clone()
                        } else {
                            Vec::new()
                        };
                        if !already_ready {
                            st.downloaded_path = None;
                        }

                        st.result = UpdateCheckResult {
                            current_version: self.cfg.current_version.clone(),
                            latest_version: Some(manifest.version.clone()),
                            has_update,
                            release_name: Some(manifest.title),
                            release_notes: if manifest.notes.is_empty() {
                                None
                            } else {
                                Some(manifest.notes)
                            },
                            html_url: Some(release_url),
                            asset_download_url: mirror_asset_url,
                            published_at: if manifest.published_at.is_empty() {
                                None
                            } else {
                                Some(manifest.published_at)
                            },
                            checked_at_ms: now_ms,
                            status_message,
                            source: "china_mirror".into(),
                            verified: true,
                            can_download: has_update,
                            stage: if has_update {
                                if already_ready {
                                    "ready".into()
                                } else {
                                    "available".into()
                                }
                            } else {
                                "idle".into()
                            },
                            installer_file_name: Some(manifest.file_name),
                            installer_size: manifest.size,
                            installer_sha256: Some(manifest.sha256),
                            downloaded_bytes: if already_ready { manifest.size } else { 0 },
                            total_bytes: manifest.size,
                            percent: if already_ready { 100 } else { 0 },
                            speed_bytes_per_sec: 0,
                            error: None,
                        };
                        st.result.clone()
                    };
                    on_change(res.clone());
                    return res;
                }
                Err(MirrorFetchError::SignatureTampered(msg)) => {
                    // Hard refusal: NEVER silently fall back to unsigned GitHub metadata when mirror signature is tampered!
                    let res = {
                        let mut st = self.inner.lock();
                        st.check_in_flight = false;
                        st.result.checked_at_ms = now_ms;
                        st.result.stage = "error".into();
                        st.result.status_message = msg.clone();
                        st.result.error = Some(msg);
                        st.result.verified = false;
                        st.result.can_download = false;
                        st.result.clone()
                    };
                    on_change(res.clone());
                    return res;
                }
                Err(MirrorFetchError::Network(msg)) => {
                    tracing::warn!(
                        "China update mirror check failed ({msg}); falling back to GitHub Releases"
                    );
                    primary_err = Some(msg);
                }
            }
        }

        // Fallback to GitHub Releases API when China mirror is unreachable
        if self.cfg.github_fallback_enabled {
            let gh = check_github_release(&self.cfg.current_version, &self.cfg.repo).await;
            if gh.stage != "error" {
                let res = {
                    let mut st = self.inner.lock();
                    st.check_in_flight = false;
                    // Preserve an already-verified ready installer if GitHub version isn't newer
                    if st.result.stage == "ready"
                        && st.downloaded_path.is_some()
                        && gh.latest_version.as_deref().is_some_and(|lv| {
                            st.result
                                .latest_version
                                .as_deref()
                                .is_some_and(|rv| !is_newer_version(rv, lv))
                        })
                    {
                        st.result.checked_at_ms = now_ms;
                        st.result.error = None;
                        st.result.clone()
                    } else {
                        st.download_urls.clear();
                        st.downloaded_path = None;
                        st.result = gh;
                        st.result.clone()
                    }
                };
                on_change(res.clone());
                return res;
            }
            let combined_err = primary_err
                .map(|pe| format!("{pe}；备用源也不可达：{}", gh.status_message))
                .unwrap_or(gh.status_message);
            let res = {
                let mut st = self.inner.lock();
                st.check_in_flight = false;
                st.result.checked_at_ms = now_ms;
                st.result.stage = "error".into();
                st.result.status_message = combined_err.clone();
                st.result.error = Some(combined_err);
                st.result.clone()
            };
            on_change(res.clone());
            return res;
        }

        let msg = primary_err.unwrap_or_else(|| "无法连接更新服务器，请检查网络后重试".into());
        let res = {
            let mut st = self.inner.lock();
            st.check_in_flight = false;
            st.result.checked_at_ms = now_ms;
            st.result.stage = "error".into();
            st.result.status_message = msg.clone();
            st.result.error = Some(msg);
            st.result.clone()
        };
        on_change(res.clone());
        res
    }

    /// Stream-download an Ed25519-verified Windows installer with progress updates, multi-URL failover,
    /// cancellation support, and strict SHA-256 verification.
    pub async fn download<F>(&self, on_change: F) -> Result<UpdateCheckResult, String>
    where
        F: Fn(UpdateCheckResult) + Send + Sync,
    {
        let (file_name, expected_sha, expected_size, urls, cancel_rx) = {
            let mut st = self.inner.lock();
            if st.result.stage == "downloading" || st.result.stage == "verifying" {
                return Ok(st.result.clone());
            }
            if !st.result.has_update
                || !st.result.verified
                || st.download_urls.is_empty()
                || st.result.installer_sha256.is_none()
                || st.result.installer_file_name.is_none()
            {
                return Err("当前没有可应用内下载的已签名更新，请先检查更新".into());
            }
            let file_name = st.result.installer_file_name.clone().unwrap();
            let sha = st.result.installer_sha256.clone().unwrap();
            let size = st.result.installer_size;
            let urls = st.download_urls.clone();
            let (tx, rx) = watch::channel(false);
            st.cancel_tx = Some(tx);
            st.downloaded_path = None;
            st.result.stage = "downloading".into();
            st.result.downloaded_bytes = 0;
            st.result.total_bytes = size;
            st.result.percent = 0;
            st.result.speed_bytes_per_sec = 0;
            st.result.error = None;
            st.result.status_message = format!("正在下载 {file_name}...");
            (file_name, sha, size, urls, rx)
        };

        if let Err(e) = std::fs::create_dir_all(&self.cfg.updates_dir) {
            let msg = format!("创建更新下载目录失败: {e}");
            let res = self.fail_download(&msg, false);
            on_change(res);
            return Err(msg);
        }

        let final_path = self.cfg.updates_dir.join(&file_name);
        let part_path = self
            .cfg
            .updates_dir
            .join(format!("{file_name}.downloading"));
        let _download_guard = DownloadCancelGuard {
            inner: &self.inner,
            part_path: part_path.clone(),
        };

        // Reuse previously downloaded verified installer if exact hash & size already match on disk
        if final_path.is_file() {
            let fp_clone = final_path.clone();
            if let Ok(Ok((disk_sha, disk_size))) =
                tokio::task::spawn_blocking(move || hash_file_sha256(&fp_clone)).await
            {
                if disk_sha == expected_sha && disk_size == expected_size {
                    let res = {
                        let mut st = self.inner.lock();
                        st.cancel_tx = None;
                        st.downloaded_path = Some(final_path);
                        st.result.stage = "ready".into();
                        st.result.downloaded_bytes = disk_size;
                        st.result.total_bytes = disk_size;
                        st.result.percent = 100;
                        st.result.speed_bytes_per_sec = 0;
                        st.result.error = None;
                        st.result.status_message = "安装包已就绪（复用本地已校验文件）".into();
                        st.result.clone()
                    };
                    on_change(res.clone());
                    return Ok(res);
                }
            }
        }

        on_change(self.current_result());

        let client = match build_http_client(&self.cfg.current_version, Duration::from_secs(600)) {
            Ok(c) => c,
            Err(msg) => {
                let res = self.fail_download(&msg, false);
                on_change(res);
                return Err(msg);
            }
        };

        let mut last_err: Option<String> = None;
        let mut cancelled = false;

        for candidate in &urls {
            if !is_safe_download_url(candidate, self.cfg.allow_loopback) {
                continue;
            }
            match self
                .stream_one_url(
                    &client,
                    candidate,
                    &part_path,
                    expected_size,
                    cancel_rx.clone(),
                    &on_change,
                )
                .await
            {
                Ok(()) => {
                    last_err = None;
                    break;
                }
                Err(DownloadAttemptError::Cancelled) => {
                    cancelled = true;
                    let _ = std::fs::remove_file(&part_path);
                    break;
                }
                Err(DownloadAttemptError::Failed(msg)) => {
                    tracing::warn!("Update download candidate failed ({candidate}): {msg}");
                    let _ = std::fs::remove_file(&part_path);
                    last_err = Some(msg);
                }
            }
        }

        if cancelled {
            let res = self.fail_download("已取消下载更新", true);
            on_change(res.clone());
            return Ok(res);
        }

        if let Some(msg) = last_err {
            let res = self.fail_download(&msg, false);
            on_change(res);
            return Err(msg);
        }

        // SHA-256 verification stage
        {
            let mut st = self.inner.lock();
            st.result.stage = "verifying".into();
            st.result.speed_bytes_per_sec = 0;
            st.result.status_message = "正在校验安装包 SHA-256 完整性...".into();
        }
        on_change(self.current_result());

        let pp_clone = part_path.clone();
        let hash_res = tokio::task::spawn_blocking(move || hash_file_sha256(&pp_clone))
            .await
            .map_err(|e| format!("校验任务异常: {e}"))
            .and_then(|r| r.map_err(|e| format!("读取已下载文件失败: {e}")));

        let (actual_sha, actual_size) = match hash_res {
            Ok(v) => v,
            Err(msg) => {
                let _ = std::fs::remove_file(&part_path);
                let res = self.fail_download(&msg, false);
                on_change(res);
                return Err(msg);
            }
        };

        if actual_sha != expected_sha || actual_size != expected_size {
            let _ = std::fs::remove_file(&part_path);
            let msg = "安装包完整性校验失败（SHA-256 不匹配），已自动删除".to_string();
            let res = self.fail_download(&msg, false);
            on_change(res);
            return Err(msg);
        }

        // Remove older cached installers in updates_dir before promoting the verified file
        if let Ok(entries) = std::fs::read_dir(&self.cfg.updates_dir) {
            let part_name = format!("{file_name}.downloading");
            for entry in entries.flatten() {
                let p = entry.path();
                if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                    if name != file_name && name != part_name {
                        let _ = std::fs::remove_file(&p);
                    }
                }
            }
        }

        // Promote `.downloading` -> final `.exe` (retry briefly for Windows AV/indexer transient locks)
        let mut rename_err = None;
        for attempt in 0..5u64 {
            if final_path.exists() {
                let _ = std::fs::remove_file(&final_path);
            }
            match std::fs::rename(&part_path, &final_path) {
                Ok(()) => {
                    rename_err = None;
                    break;
                }
                Err(e) => {
                    rename_err = Some(e);
                    tokio::time::sleep(Duration::from_millis(80 * (attempt + 1))).await;
                }
            }
        }
        if let Some(e) = rename_err {
            let _ = std::fs::remove_file(&part_path);
            let msg = format!("写入最终安装包失败: {e}");
            let res = self.fail_download(&msg, false);
            on_change(res);
            return Err(msg);
        }

        let res = {
            let mut st = self.inner.lock();
            st.cancel_tx = None;
            st.downloaded_path = Some(final_path);
            st.result.stage = "ready".into();
            st.result.downloaded_bytes = actual_size;
            st.result.total_bytes = actual_size;
            st.result.percent = 100;
            st.result.speed_bytes_per_sec = 0;
            st.result.error = None;
            st.result.status_message = format!(
                "v{} 已下载并完成 SHA-256 校验，可随时点击安装",
                st.result.latest_version.as_deref().unwrap_or("")
            );
            st.result.clone()
        };
        on_change(res.clone());
        Ok(res)
    }

    async fn stream_one_url<F>(
        &self,
        client: &reqwest::Client,
        target_url: &str,
        part_path: &Path,
        fallback_size: u64,
        mut cancel_rx: watch::Receiver<bool>,
        on_change: &F,
    ) -> Result<(), DownloadAttemptError>
    where
        F: Fn(UpdateCheckResult),
    {
        if *cancel_rx.borrow() {
            return Err(DownloadAttemptError::Cancelled);
        }
        let send_fut = client
            .get(target_url)
            .header("Cache-Control", "no-cache, no-store")
            .send();
        let mut resp = tokio::select! {
            _ = cancel_rx.changed() => {
                if *cancel_rx.borrow() {
                    return Err(DownloadAttemptError::Cancelled);
                }
                return Err(DownloadAttemptError::Failed("下载状态中断".into()));
            }
            r = send_fut => {
                r.map_err(|e| DownloadAttemptError::Failed(format!("请求下载失败: {e}")))?
            }
        };

        if !resp.status().is_success() {
            return Err(DownloadAttemptError::Failed(format!(
                "下载失败（HTTP {}）",
                resp.status().as_u16()
            )));
        }

        let total = resp
            .content_length()
            .filter(|&n| n > 0)
            .unwrap_or(fallback_size);
        if total > MAX_INSTALLER_SIZE_BYTES {
            return Err(DownloadAttemptError::Failed("安装包体积超出安全限制".into()));
        }
        {
            let mut st = self.inner.lock();
            st.result.total_bytes = total;
        }

        let mut file = tokio::fs::File::create(part_path)
            .await
            .map_err(|e| DownloadAttemptError::Failed(format!("创建临时下载文件失败: {e}")))?;

        let mut received: u64 = 0;
        let mut last_emit = Instant::now();
        let mut last_sample_time = Instant::now();
        let mut last_sample_bytes: u64 = 0;

        loop {
            let chunk_res = tokio::select! {
                _ = cancel_rx.changed() => {
                    if *cancel_rx.borrow() {
                        drop(file);
                        return Err(DownloadAttemptError::Cancelled);
                    }
                    continue;
                }
                c = resp.chunk() => c,
            };

            let chunk = match chunk_res {
                Ok(Some(b)) => b,
                Ok(None) => break,
                Err(e) => {
                    drop(file);
                    return Err(DownloadAttemptError::Failed(format!("下载传输中断: {e}")));
                }
            };

            received = received.saturating_add(chunk.len() as u64);
            if received > MAX_INSTALLER_SIZE_BYTES {
                drop(file);
                return Err(DownloadAttemptError::Failed("安装包体积超出安全限制".into()));
            }

            file.write_all(&chunk)
                .await
                .map_err(|e| DownloadAttemptError::Failed(format!("写入下载文件失败: {e}")))?;

            if last_emit.elapsed() >= Duration::from_millis(180) {
                let dt = last_sample_time.elapsed().as_secs_f64().max(0.1);
                let speed = ((received.saturating_sub(last_sample_bytes)) as f64 / dt) as u64;
                last_sample_time = Instant::now();
                last_sample_bytes = received;
                last_emit = Instant::now();

                let pct = if total > 0 {
                    ((received.saturating_mul(100) / total).min(99)) as u8
                } else {
                    0
                };
                let snap = {
                    let mut st = self.inner.lock();
                    st.result.downloaded_bytes = received;
                    st.result.total_bytes = total;
                    st.result.percent = pct;
                    st.result.speed_bytes_per_sec = speed;
                    st.result.clone()
                };
                on_change(snap);
            }
        }

        file.flush()
            .await
            .map_err(|e| DownloadAttemptError::Failed(format!("刷盘失败: {e}")))?;
        drop(file);
        Ok(())
    }

    fn fail_download(&self, message: &str, cancelled: bool) -> UpdateCheckResult {
        let mut st = self.inner.lock();
        st.cancel_tx = None;
        st.downloaded_path = None;
        st.result.speed_bytes_per_sec = 0;
        if cancelled {
            st.result.stage = "available".into();
            st.result.downloaded_bytes = 0;
            st.result.percent = 0;
            st.result.error = None;
            st.result.status_message = message.to_string();
        } else {
            st.result.stage = "error".into();
            st.result.error = Some(message.to_string());
            st.result.status_message = message.to_string();
        }
        st.result.clone()
    }

    pub fn cancel_download(&self) -> bool {
        let st = self.inner.lock();
        if let Some(tx) = &st.cancel_tx {
            let _ = tx.send(true);
            true
        } else {
            false
        }
    }

    /// TOCTOU protection: re-verify the downloaded installer on disk (exact SHA-256 + byte size)
    /// right before launching the OS installer process.
    pub fn prepare_verified_installer_path<F>(&self, on_change: F) -> Result<PathBuf, String>
    where
        F: Fn(UpdateCheckResult),
    {
        let (path, expected_sha, expected_size) = {
            let st = self.inner.lock();
            if st.result.stage != "ready" {
                return Err("更新安装包尚未就绪，请先下载完成".into());
            }
            let Some(p) = st.downloaded_path.clone() else {
                return Err("更新安装包路径缺失，请重新下载".into());
            };
            let Some(sha) = st.result.installer_sha256.clone() else {
                return Err("更新安装包校验摘要缺失，请重新下载".into());
            };
            (p, sha, st.result.installer_size)
        };

        let (disk_sha, disk_size) = match hash_file_sha256(&path) {
            Ok(v) => v,
            Err(_) => {
                let res = {
                    let mut st = self.inner.lock();
                    st.downloaded_path = None;
                    st.result.stage = "available".into();
                    st.result.downloaded_bytes = 0;
                    st.result.percent = 0;
                    st.result.error = Some("安装包文件已丢失，请重新下载".into());
                    st.result.status_message = "安装包文件已丢失，请重新下载".into();
                    st.result.clone()
                };
                on_change(res);
                return Err("安装包文件已丢失，请重新下载".into());
            }
        };

        if disk_sha != expected_sha || disk_size != expected_size {
            let _ = std::fs::remove_file(&path);
            let res = {
                let mut st = self.inner.lock();
                st.downloaded_path = None;
                st.result.stage = "available".into();
                st.result.downloaded_bytes = 0;
                st.result.percent = 0;
                st.result.error = Some("安装包文件校验失效，请重新下载".into());
                st.result.status_message = "安装包文件校验失效，请重新下载".into();
                st.result.clone()
            };
            on_change(res);
            return Err("安装包校验失效（磁盘文件已变更），请重新下载".into());
        }

        Ok(path)
    }
}

enum DownloadAttemptError {
    Cancelled,
    Failed(String),
}

pub type SharedUpdateManager = Arc<UpdateManager>;

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn make_test_keypair() -> (SigningKey, String) {
        let secret = [42u8; 32];
        let signing = SigningKey::from_bytes(&secret);
        let pub_b64 = base64::engine::general_purpose::STANDARD
            .encode(signing.verifying_key().as_bytes());
        (signing, pub_b64)
    }

    fn build_signed_manifest_json(
        signing: &SigningKey,
        version: &str,
        file_name: &str,
        installer_bytes: &[u8],
        urls: Vec<String>,
    ) -> String {
        let sha256 = hex::encode(Sha256::digest(installer_bytes));
        let title = format!("萤幕 FireflyStage v{version}");
        let published_at = "2026-12-07T04:00:00.000Z";
        let notes = "## 更新说明\n- 支持国内高速镜像";
        let release_page_url = format!("https://github.com/{DEFAULT_GITHUB_REPO}/releases/tag/v{version}");

        let payload = CanonicalManifestPayload {
            schema: 1,
            version,
            title: &title,
            published_at,
            notes,
            release_page_url: &release_page_url,
            windows: CanonicalWindowsAsset {
                file_name,
                size: installer_bytes.len() as u64,
                sha256: &sha256,
                urls: &urls,
            },
        };
        let payload_bytes = serde_json::to_vec(&payload).unwrap();
        let sig = signing.sign(&payload_bytes);
        let sig_b64 = base64::engine::general_purpose::STANDARD.encode(sig.to_bytes());

        serde_json::json!({
            "schema": 1,
            "version": version,
            "title": title,
            "publishedAt": published_at,
            "notes": notes,
            "releasePageUrl": release_page_url,
            "windows": {
                "fileName": file_name,
                "size": installer_bytes.len(),
                "sha256": sha256,
                "urls": urls,
            },
            "signature": sig_b64,
        })
        .to_string()
    }

    #[test]
    fn compares_semver_versions_correctly() {
        assert!(is_newer_version("0.1.0", "v0.1.1"));
        assert!(is_newer_version("0.1.0", "v0.2.0"));
        assert!(is_newer_version("0.1.0-beta.1", "v0.1.0"));
        assert!(is_newer_version("0.4.0", "0.4.1"));
        assert!(!is_newer_version("0.1.0", "v0.1.0"));
        assert!(!is_newer_version("0.2.0", "v0.1.9"));
        assert!(!is_newer_version("0.1.0", "v0.1.0-rc.1"));
    }

    #[test]
    fn validates_embedded_production_public_key() {
        assert!(decode_verifying_key(DEFAULT_UPDATE_PUBLIC_KEY_B64).is_ok());
    }

    #[test]
    fn verifies_signed_manifest_and_rejects_tampering_or_untrusted_urls() {
        let (signing, pub_b64) = make_test_keypair();
        let body = b"fake-nsis-installer-payload-bytes";
        let good_json = build_signed_manifest_json(
            &signing,
            "0.5.0",
            "FireflyStage_0.5.0_x64-setup.exe",
            body,
            vec![
                "https://firefly.uliuli.cn/updates/FireflyStage_0.5.0_x64-setup.exe".into(),
                "https://github.com/Morphling0717/FireflyStage/releases/download/v0.5.0/FireflyStage_0.5.0_x64-setup.exe".into(),
            ],
        );

        let verified = verify_signed_manifest_json(&good_json, &pub_b64, false).unwrap();
        assert_eq!(verified.version, "0.5.0");
        assert_eq!(verified.size, body.len() as u64);

        // Tamper version after signing -> MUST return InvalidSignature
        let tampered = good_json.replace("0.5.0", "0.9.9");
        let err = verify_signed_manifest_json(&tampered, &pub_b64, false).unwrap_err();
        assert!(matches!(err, ManifestError::InvalidSignature(_)));

        // Untrusted host signed even by attacker -> MUST reject
        let bad_url_json = build_signed_manifest_json(
            &signing,
            "0.5.0",
            "FireflyStage_0.5.0_x64-setup.exe",
            body,
            vec!["https://evil.example.com/FireflyStage_0.5.0_x64-setup.exe".into()],
        );
        let err2 = verify_signed_manifest_json(&bad_url_json, &pub_b64, false).unwrap_err();
        assert!(matches!(err2, ManifestError::InvalidFormat(_)));

        // Path traversal filename -> MUST reject
        assert!(!is_safe_installer_filename("../FireflyStage_0.5.0_x64-setup.exe"));
        assert!(!is_safe_installer_filename("malware.exe"));
        assert!(is_safe_installer_filename("FireflyStage_0.5.0_x64-setup.exe"));
    }

    async fn spawn_mock_server(
        routes: Vec<(String, u16, Vec<u8>)>,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let routes = Arc::new(routes);
        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let routes = Arc::clone(&routes);
                tokio::spawn(async move {
                    let mut req_buf = [0u8; 4096];
                    let Ok(n) = socket.read(&mut req_buf).await else {
                        return;
                    };
                    let req_str = String::from_utf8_lossy(&req_buf[..n]);
                    let path = req_str
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let (status, body) = routes
                        .iter()
                        .find(|(p, _, _)| p == path)
                        .map(|(_, s, b)| (*s, b.as_slice()))
                        .unwrap_or((404, b"not found".as_slice()));
                    let header = format!(
                        "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(header.as_bytes()).await;
                    let _ = socket.write_all(body).await;
                });
            }
        });
        (format!("http://127.0.0.1:{}", addr.port()), handle)
    }

    #[tokio::test]
    async fn end_to_end_mirror_check_failover_download_sha256_and_toctou_guard() {
        let (signing, pub_b64) = make_test_keypair();
        let installer_payload = vec![0x5Au8; 128 * 1024];
        let tmp_dir =
            std::env::temp_dir().join(format!("firefly_updater_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp_dir).unwrap();

        // First URL returns 503 to verify automatic failover to second URL!
        let (base_url, srv) = spawn_mock_server(vec![
            ("/fail.exe".into(), 503, b"busy".to_vec()),
            (
                "/FireflyStage_0.5.0_x64-setup.exe".into(),
                200,
                installer_payload.clone(),
            ),
        ])
        .await;

        let manifest_json = build_signed_manifest_json(
            &signing,
            "0.5.0",
            "FireflyStage_0.5.0_x64-setup.exe",
            &installer_payload,
            vec![
                format!("{base_url}/fail.exe"),
                format!("{base_url}/FireflyStage_0.5.0_x64-setup.exe"),
            ],
        );

        let (feed_base, feed_srv) =
            spawn_mock_server(vec![("/latest.json".into(), 200, manifest_json.into_bytes())]).await;

        let mgr = UpdateManager::new(UpdaterConfig {
            current_version: "0.4.0".into(),
            repo: DEFAULT_GITHUB_REPO.into(),
            mirror_feed_url: Some(format!("{feed_base}/latest.json")),
            public_key_b64: pub_b64,
            updates_dir: tmp_dir.clone(),
            allow_loopback: true,
            github_fallback_enabled: false,
        });

        let checked = mgr.check(|_| {}).await;
        assert!(checked.has_update);
        assert!(checked.verified);
        assert!(checked.can_download);
        assert_eq!(checked.source, "china_mirror");
        assert_eq!(checked.stage, "available");

        let downloaded = mgr.download(|_| {}).await.unwrap();
        assert_eq!(downloaded.stage, "ready");
        assert_eq!(downloaded.percent, 100);
        assert_eq!(downloaded.downloaded_bytes, installer_payload.len() as u64);

        // TOCTOU happy path
        let verified_path = mgr.prepare_verified_installer_path(|_| {}).unwrap();
        assert!(verified_path.is_file());

        // Tamper file on disk -> TOCTOU MUST catch and delete it!
        std::fs::write(&verified_path, b"corrupted").unwrap();
        assert!(mgr.prepare_verified_installer_path(|_| {}).is_err());
        assert!(!verified_path.exists());
        assert_eq!(mgr.current_result().stage, "available");

        // Stale installer cleanup
        let old_exe = tmp_dir.join("FireflyStage_0.3.0_x64-setup.exe");
        let part = tmp_dir.join("FireflyStage_0.5.0_x64-setup.exe.downloading");
        let newer = tmp_dir.join("FireflyStage_0.6.0_x64-setup.exe");
        std::fs::write(&old_exe, b"old").unwrap();
        std::fs::write(&part, b"part").unwrap();
        std::fs::write(&newer, b"new").unwrap();
        let removed = mgr.cleanup_stale_installers();
        assert_eq!(removed.len(), 2);
        assert!(!old_exe.exists());
        assert!(!part.exists());
        assert!(newer.exists());

        srv.abort();
        feed_srv.abort();
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[tokio::test]
    async fn tampered_mirror_signature_hard_refuses_without_github_fallback() {
        let (signing, pub_b64) = make_test_keypair();
        let payload = b"abc";
        let mut bad_json = build_signed_manifest_json(
            &signing,
            "0.5.0",
            "FireflyStage_0.5.0_x64-setup.exe",
            payload,
            vec!["https://firefly.uliuli.cn/updates/FireflyStage_0.5.0_x64-setup.exe".into()],
        );
        bad_json = bad_json.replace("0.5.0", "0.9.9");
        let (feed_base, feed_srv) =
            spawn_mock_server(vec![("/latest.json".into(), 200, bad_json.into_bytes())]).await;

        let mgr = UpdateManager::new(UpdaterConfig {
            current_version: "0.4.0".into(),
            repo: DEFAULT_GITHUB_REPO.into(),
            mirror_feed_url: Some(format!("{feed_base}/latest.json")),
            public_key_b64: pub_b64,
            updates_dir: std::env::temp_dir(),
            allow_loopback: true,
            github_fallback_enabled: true, // Even when fallback enabled, signature tamper MUST refuse!
        });

        let res = mgr.check(|_| {}).await;
        assert_eq!(res.stage, "error");
        assert!(!res.verified);
        assert!(res.status_message.contains("数字签名"));
        feed_srv.abort();
    }

    #[test]
    fn verifies_manifest_generated_by_node_script_cross_language() {
        // Skip cleanly if `node` is unavailable in minimal Rust-only CI containers
        if std::process::Command::new("node")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let script = manifest_dir
            .parent()
            .and_then(|p| p.parent())
            .map(|root| root.join("scripts").join("generate-update-manifest.mjs"))
            .unwrap();
        if !script.is_file() {
            return;
        }

        let tmp = std::env::temp_dir().join(format!(
            "firefly_cross_lang_manifest_{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let fake_setup = tmp.join("FireflyStage_0.9.1_x64-setup.exe");
        let notes_file = tmp.join("notes.md");
        let priv_key_file = tmp.join("priv.pem");
        let out_manifest = tmp.join("latest.json");
        std::fs::write(&fake_setup, b"cross-language-test-installer-binary-payload").unwrap();
        std::fs::write(
            &notes_file,
            "## 萤幕 FireflyStage v0.9.1\n- 中文测试 \"引号\" & 符号\n- 第二行",
        )
        .unwrap();

        // Generate an ephemeral Ed25519 keypair in Node, export PKCS#8 PEM + raw 32-byte pubkey base64
        let gen_out = std::process::Command::new("node")
            .args([
                "-e",
                "const c=require('node:crypto'),f=require('node:fs');const {publicKey,privateKey}=c.generateKeyPairSync('ed25519');f.writeFileSync(process.argv[1],privateKey.export({type:'pkcs8',format:'pem'}));const d=publicKey.export({type:'spki',format:'der'});process.stdout.write(d.subarray(d.length-32).toString('base64'));",
                priv_key_file.to_str().unwrap(),
            ])
            .output()
            .expect("node keygen failed");
        assert!(gen_out.status.success());
        let pub_b64 = String::from_utf8(gen_out.stdout).unwrap();

        let sign_out = std::process::Command::new("node")
            .args([
                script.to_str().unwrap(),
                "--version",
                "0.9.1",
                "--setup",
                fake_setup.to_str().unwrap(),
                "--notes-file",
                notes_file.to_str().unwrap(),
                "--out",
                out_manifest.to_str().unwrap(),
                "--key-file",
                priv_key_file.to_str().unwrap(),
            ])
            .output()
            .expect("node sign script failed");
        assert!(
            sign_out.status.success(),
            "script stderr: {}",
            String::from_utf8_lossy(&sign_out.stderr)
        );

        let raw_json = std::fs::read_to_string(&out_manifest).unwrap();
        let verified = verify_signed_manifest_json(&raw_json, &pub_b64, false)
            .expect("Rust must verify Node-signed manifest with Chinese text & quotes");
        assert_eq!(verified.version, "0.9.1");
        assert_eq!(verified.file_name, "FireflyStage_0.9.1_x64-setup.exe");
        assert!(verified.notes.contains("中文测试 \"引号\""));
        assert!(verified.urls[0].starts_with("https://firefly.uliuli.cn/updates/"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
