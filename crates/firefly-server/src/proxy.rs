use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use firefly_core::FireflyEngine;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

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
    let mut last_err_msg = String::new();

    for candidate in &candidates {
        let mut upstream_req = client.get(&candidate.url);
        for (k, v) in &candidate.headers {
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
