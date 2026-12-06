use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use firefly_core::FireflyEngine;
use futures_util::StreamExt;
use parking_lot::Mutex;
use serde::Deserialize;
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use url::{Host, Url};

fn shared_proxy_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        // IMPORTANT: Do NOT set a total `.timeout()` here!
        // HTML5 `<video>` streams a 5-60 min MP4 continuously over a single HTTP 206 response;
        // a total request timeout (e.g. 60s) kills playback mid-video!
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .tcp_keepalive(Duration::from_secs(30))
            .build()
            .expect("build shared proxy client")
    })
}

/// Anti-hotlink Range-supporting streaming media proxy for Bilibili / NetEase / QQ streams.
/// Injects required `Referer`, `User-Agent`, and `Cookie` headers transparently so OBS `<video>`
/// and desktop preview never hit HTTP 403 or CORS errors!
pub async fn proxy_media_handler(
    State(engine): State<Arc<FireflyEngine>>,
    Path(token): Path<String>,
    req_headers: HeaderMap,
) -> Response {
    let Some(candidates) = engine.proxy_store.get_candidates(&token) else {
        return (StatusCode::NOT_FOUND, "Media proxy token expired or not found").into_response();
    };
    let Some(primary) = candidates.first() else {
        return (StatusCode::NOT_FOUND, "Media proxy candidate list is empty").into_response();
    };

    // Support local `file://` passthrough if ever requested via HTTP
    if let Some(local_path) = primary.url.strip_prefix("file://") {
        match tokio::fs::read(local_path).await {
            Ok(bytes) => {
                return Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "audio/mpeg")
                    .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                    .body(Body::from(bytes))
                    .unwrap();
            }
            Err(_) => return (StatusCode::NOT_FOUND, "Local file not found").into_response(),
        }
    }

    let client = shared_proxy_client();
    let range_hdr = req_headers
        .get(header::RANGE)
        .and_then(|r| r.to_str().ok())
        .map(|s| s.to_string());

    let mut chosen_resp: Option<(reqwest::Response, Option<String>)> = None;
    let mut range_not_satisfiable_resp: Option<reqwest::Response> = None;
    let mut last_err_msg = String::new();

    for candidate in &candidates {
        let mut upstream_req = client.get(&candidate.url);
        for (k, v) in &candidate.headers {
            if range_hdr.is_some() && k.eq_ignore_ascii_case("range") {
                continue;
            }
            upstream_req = upstream_req.header(k, v);
        }
        if let Some(r) = &range_hdr {
            upstream_req = upstream_req.header(header::RANGE, r.as_str());
        }

        match upstream_req.send().await {
            Ok(resp) => {
                let code = resp.status().as_u16();
                if resp.status().is_success() || code == 206 || code == 304 {
                    chosen_resp = Some((resp, candidate.mime_type.clone()));
                    break;
                }
                if code == 416 {
                    range_not_satisfiable_resp = Some(resp);
                    break;
                }
                tracing::warn!(
                    status = code,
                    url = %candidate.url,
                    "Upstream media mirror returned non-2xx, trying fallback mirror if available"
                );
                last_err_msg = format!("Upstream HTTP {code}");
            }
            Err(err) => {
                tracing::warn!(%err, url = %candidate.url, "Upstream media proxy mirror failed, trying next");
                last_err_msg = err.to_string();
            }
        }
    }

    if chosen_resp.is_none() {
        if let Some(r416) = range_not_satisfiable_resp {
            let mut builder = Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CACHE_CONTROL, "no-store");
            if let Some(cr) = r416.headers().get(header::CONTENT_RANGE) {
                builder = builder.header(header::CONTENT_RANGE, cr.clone());
            }
            return builder.body(Body::empty()).unwrap();
        }
    }

    let Some((upstream_resp, fallback_mime)) = chosen_resp else {
        return (
            StatusCode::BAD_GATEWAY,
            format!("Upstream error: {last_err_msg}"),
        )
            .into_response();
    };

    let status = StatusCode::from_u16(upstream_resp.status().as_u16())
        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);

    let mut builder = Response::builder()
        .status(status)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "no-store");

    for h in [
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
    ] {
        if let Some(val) = upstream_resp.headers().get(&h) {
            builder = builder.header(h, val.clone());
        }
    }

    if upstream_resp.headers().get(header::CONTENT_TYPE).is_none() {
        if let Some(mime) = &fallback_mime {
            if let Ok(hv) = HeaderValue::from_str(mime) {
                builder = builder.header(header::CONTENT_TYPE, hv);
            }
        }
    }

    let stream = upstream_resp.bytes_stream();
    builder.body(Body::from_stream(stream)).unwrap()
}

// =========================================================================
// SSRF-Protected CORS Image Proxy (`/proxy/image?url=...`)
// Unlocks Canvas cover dominant-color extraction without CORS taint!
// =========================================================================

const MAX_IMAGE_PROXY_BYTES: usize = 10 * 1024 * 1024; // 10 MiB hard cap per image
const IMAGE_CACHE_MAX_SLOTS: usize = 32;
const IMAGE_CACHE_MAX_TOTAL_BYTES: usize = 64 * 1024 * 1024; // 64 MiB aggregate cache cap
const MAX_IMAGE_REDIRECTS: usize = 3;

#[derive(Debug, Deserialize)]
pub struct ImageProxyQuery {
    pub url: String,
}

struct ImageCache {
    map: HashMap<String, (Bytes, String)>,
    order: VecDeque<String>,
    total_bytes: usize,
}

impl ImageCache {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            total_bytes: 0,
        }
    }

    fn get(&self, key: &str) -> Option<(Bytes, String)> {
        self.map.get(key).cloned()
    }

    fn insert(&mut self, key: String, val: (Bytes, String)) {
        let new_len = val.0.len();
        if let Some((old_bytes, _)) = self.map.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old_bytes.len());
            self.order.retain(|k| k != &key);
        }
        self.order.push_back(key.clone());
        self.total_bytes = self.total_bytes.saturating_add(new_len);
        self.map.insert(key, val);
        while self.order.len() > IMAGE_CACHE_MAX_SLOTS
            || (self.total_bytes > IMAGE_CACHE_MAX_TOTAL_BYTES && self.order.len() > 1)
        {
            if let Some(oldest) = self.order.pop_front() {
                if let Some((evicted, _)) = self.map.remove(&oldest) {
                    self.total_bytes = self.total_bytes.saturating_sub(evicted.len());
                }
            }
        }
    }
}

fn shared_image_cache() -> &'static Mutex<ImageCache> {
    static CACHE: OnceLock<Mutex<ImageCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(ImageCache::new()))
}

fn shared_image_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(15))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
            .build()
            .expect("build shared SSRF-safe image proxy client")
    })
}

/// Returns true if an IP address is loopback, private, link-local, CGNAT, multicast, unspecified,
/// reserved, or an IPv4-mapped IPv6 address wrapping any of the above.
pub fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _d] = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || a == 0
                || (a == 100 && (b & 0b1100_0000) == 64) // 100.64.0.0/10 CGNAT
                || (a == 192 && b == 0 && (c == 0 || c == 2))
                || (a == 198 && (b == 18 || b == 19))
                || (a == 198 && b == 51 && c == 100)
                || (a == 203 && b == 0 && c == 113)
                || a >= 240
        }
        IpAddr::V6(v6) => {
            if let Some(mapped_v4) = v6.to_ipv4_mapped() {
                return is_forbidden_ip(IpAddr::V4(mapped_v4));
            }
            let segs = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (segs[0] & 0xfe00) == 0xfc00 // fc00::/7 Unique Local
                || (segs[0] & 0xffc0) == 0xfe80 // fe80::/10 Link-Local
        }
    }
}

/// Pure syntactic + literal-IP SSRF validation for `/proxy/image?url=...`.
pub fn validate_image_proxy_url(raw: &str) -> std::result::Result<Url, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return Err("Invalid image URL length");
    }
    let parsed = Url::parse(trimmed).map_err(|_| "Malformed image URL")?;
    match parsed.scheme() {
        "http" | "https" => {}
        _ => return Err("Only http/https schemes are allowed"),
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Embedded URL credentials are forbidden");
    }
    let Some(host) = parsed.host() else {
        return Err("Missing host");
    };
    match host {
        Host::Ipv4(v4) => {
            if is_forbidden_ip(IpAddr::V4(v4)) {
                return Err("Target IPv4 address is forbidden");
            }
        }
        Host::Ipv6(v6) => {
            if is_forbidden_ip(IpAddr::V6(v6)) {
                return Err("Target IPv6 address is forbidden");
            }
        }
        Host::Domain(dom) => {
            let lower = dom.trim_end_matches('.').to_ascii_lowercase();
            if lower.is_empty()
                || lower == "localhost"
                || lower.ends_with(".localhost")
                || lower.ends_with(".local")
                || lower.ends_with(".internal")
            {
                return Err("Local/internal hostnames are forbidden");
            }
        }
    }
    Ok(parsed)
}

async fn check_dns_ssrf(url: &Url) -> std::result::Result<(), &'static str> {
    let host = url.host_str().ok_or("Missing host")?;
    let port = url.port_or_known_default().unwrap_or(80);
    let addrs = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| "DNS lookup failed")?;
    let mut saw_any = false;
    for sa in addrs {
        saw_any = true;
        if is_forbidden_ip(sa.ip()) {
            return Err("Resolved IP address is private/loopback/link-local");
        }
    }
    if !saw_any {
        return Err("DNS returned no addresses");
    }
    Ok(())
}

fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        Some("image/png")
    } else if bytes.len() >= 3 && &bytes[..3] == b"\xFF\xD8\xFF" {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        Some("image/gif")
    } else {
        None
    }
}

/// SSRF-protected CORS image proxy with 10 MiB hard cap, redirect re-validation, and 32-slot FIFO cache.
pub async fn proxy_image_handler(Query(q): Query<ImageProxyQuery>) -> Response {
    let initial_url = match validate_image_proxy_url(&q.url) {
        Ok(u) => u,
        Err(reason) => return (StatusCode::BAD_REQUEST, reason).into_response(),
    };
    let cache_key = initial_url.as_str().to_string();

    if let Some((cached_bytes, cached_mime)) = shared_image_cache().lock().get(&cache_key) {
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, cached_mime)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
            .header(header::CONTENT_SECURITY_POLICY, "sandbox")
            .header(header::CACHE_CONTROL, "public, max-age=3600")
            .body(Body::from(cached_bytes))
            .unwrap();
    }

    let client = shared_image_client();
    let mut current_url = initial_url;
    let mut final_resp = None;

    for _hop in 0..=MAX_IMAGE_REDIRECTS {
        if let Err(reason) = check_dns_ssrf(&current_url).await {
            return (StatusCode::FORBIDDEN, reason).into_response();
        }
        let mut req = client.get(current_url.as_str());
        if let Some(host) = current_url.host_str() {
            if host.contains("hdslb.com") || host.contains("bilibili.com") {
                req = req.header(header::REFERER, "https://www.bilibili.com/");
            } else if host.contains("gtimg.cn") || host.contains("qq.com") {
                req = req.header(header::REFERER, "https://y.qq.com/");
            }
        }
        let resp = match req.send().await {
            Ok(r) => r,
            Err(err) => {
                return (
                    StatusCode::BAD_GATEWAY,
                    format!("Image upstream error: {err}"),
                )
                    .into_response();
            }
        };

        if resp.status().is_redirection() {
            let Some(loc) = resp
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
            else {
                return (StatusCode::BAD_GATEWAY, "Empty redirect location").into_response();
            };
            let next_url = match current_url.join(loc) {
                Ok(u) => u,
                Err(_) => return (StatusCode::BAD_REQUEST, "Malformed redirect URL").into_response(),
            };
            if let Err(reason) = validate_image_proxy_url(next_url.as_str()) {
                return (StatusCode::FORBIDDEN, reason).into_response();
            }
            current_url = next_url;
            continue;
        }

        final_resp = Some(resp);
        break;
    }

    let Some(resp) = final_resp else {
        return (StatusCode::BAD_GATEWAY, "Too many redirects").into_response();
    };
    if !resp.status().is_success() {
        return (
            StatusCode::BAD_GATEWAY,
            format!("Image upstream HTTP {}", resp.status().as_u16()),
        )
            .into_response();
    }

    if let Some(cl) = resp.content_length() {
        if cl as usize > MAX_IMAGE_PROXY_BYTES {
            return (StatusCode::PAYLOAD_TOO_LARGE, "Image exceeds 10 MiB limit").into_response();
        }
    }

    let declared_mime = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or("").trim().to_ascii_lowercase())
        .unwrap_or_default();

    let mut body = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let Ok(c) = chunk else {
            return (StatusCode::BAD_GATEWAY, "Image stream interrupted").into_response();
        };
        if body.len() + c.len() > MAX_IMAGE_PROXY_BYTES {
            return (StatusCode::PAYLOAD_TOO_LARGE, "Image exceeds 10 MiB limit").into_response();
        }
        body.extend_from_slice(&c);
    }

    // Security: strictly require sniffed raster image magic bytes (PNG/JPEG/WebP/GIF)
    // and reject SVG/HTML/arbitrary payloads that could execute scripts on the local origin.
    if declared_mime.contains("svg") {
        return (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "SVG images are not allowed through the image proxy",
        )
            .into_response();
    }
    let Some(sniffed) = sniff_image_mime(&body) else {
        return (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Upstream resource is not a supported raster image (PNG/JPEG/WebP/GIF)",
        )
            .into_response();
    };
    let final_mime = sniffed.to_string();

    let bytes = Bytes::from(body);
    shared_image_cache()
        .lock()
        .insert(cache_key, (bytes.clone(), final_mime.clone()));

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, final_mime)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CONTENT_SECURITY_POLICY, "sandbox")
        .header(header::CACHE_CONTROL, "public, max-age=3600")
        .body(Body::from(bytes))
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_proxy_ssrf_guard_blocks_private_loopback_metadata_and_non_http() {
        let blocked = [
            "http://127.0.0.1/secret.png",
            "http://127.0.0.1:29580/api/snapshot",
            "http://10.0.0.1/internal.jpg",
            "http://172.16.0.5/lan.png",
            "http://192.168.1.1/router.png",
            "http://169.254.169.254/latest/meta-data/",
            "http://100.64.0.1/cgnat.png",
            "http://0.0.0.0/zero.png",
            "http://[::1]/loopback.png",
            "http://[::ffff:127.0.0.1]/mapped.png",
            "http://[fe80::1]/linklocal.png",
            "http://[fc00::1]/ula.png",
            "http://localhost/local.png",
            "http://sub.localhost/local.png",
            "http://printer.local/icon.png",
            "file:///C:/Windows/win.ini",
            "ftp://example.com/pic.png",
            "https://user:pass@example.com/pic.png",
        ];
        for url in blocked {
            assert!(
                validate_image_proxy_url(url).is_err(),
                "SSRF guard MUST reject: {url}"
            );
        }

        let allowed = [
            "https://p1.music.126.net/abc/123.jpg",
            "https://y.gtimg.cn/music/photo_new/T002R500x500M000001.jpg",
            "https://i0.hdslb.com/bfs/archive/sample.jpg",
        ];
        for url in allowed {
            assert!(
                validate_image_proxy_url(url).is_ok(),
                "SSRF guard should allow valid public CDN URL: {url}"
            );
        }
    }
}
