use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use firefly_core::FireflyEngine;
use std::sync::Arc;
use std::time::Duration;

/// Anti-hotlink Range-supporting streaming media proxy for Bilibili / NetEase / QQ streams.
/// Injects required `Referer`, `User-Agent`, and `Cookie` headers transparently so OBS `<video>`
/// and desktop preview never hit HTTP 403 or CORS errors!
pub async fn proxy_media_handler(
    State(engine): State<Arc<FireflyEngine>>,
    Path(token): Path<String>,
    req_headers: HeaderMap,
) -> Response {
    let Some(media_url) = engine.proxy_store.get(&token) else {
        return (StatusCode::NOT_FOUND, "Media proxy token expired or not found").into_response();
    };

    // Support local `file://` passthrough if ever requested via HTTP
    if let Some(local_path) = media_url.url.strip_prefix("file://") {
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

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .expect("build proxy client");

    let mut upstream_req = client.get(&media_url.url);
    for (k, v) in &media_url.headers {
        upstream_req = upstream_req.header(k, v);
    }

    // Forward Range header so HTML5 <video> seeking and progressive buffering work smoothly
    if let Some(range) = req_headers.get(header::RANGE) {
        if let Ok(r) = range.to_str() {
            upstream_req = upstream_req.header(header::RANGE, r);
        }
    }

    let upstream_resp = match upstream_req.send().await {
        Ok(r) => r,
        Err(err) => {
            tracing::warn!(%err, "Upstream media proxy request failed");
            return (StatusCode::BAD_GATEWAY, format!("Upstream error: {err}")).into_response();
        }
    };

    let status = StatusCode::from_u16(upstream_resp.status().as_u16())
        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);

    let mut builder = Response::builder()
        .status(status)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCEPT_RANGES, "bytes");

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
        if let Some(mime) = &media_url.mime_type {
            if let Ok(hv) = HeaderValue::from_str(mime) {
                builder = builder.header(header::CONTENT_TYPE, hv);
            }
        }
    }

    let stream = upstream_resp.bytes_stream();
    builder.body(Body::from_stream(stream)).unwrap()
}
