use std::net::{IpAddr, SocketAddr};

use anyhow::{Result, anyhow};
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::http::header::{self, HeaderValue};
use axum::http::uri::{Authority, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

pub fn validate_web_exposure(listen: SocketAddr, behind_trusted_proxy: bool) -> Result<()> {
    if !listen.ip().is_loopback() && !behind_trusted_proxy {
        return Err(anyhow!(
            "refusing non-loopback web listener {listen}; pass --behind-trusted-proxy only when an authenticated platform proxy isolates this service"
        ));
    }
    Ok(())
}

pub async fn enforce_web_request_boundary(
    State(behind_trusted_proxy): State<bool>,
    request: Request,
    next: Next,
) -> Response {
    let mut hosts = request.headers().get_all(header::HOST).iter();
    let host = hosts.next().and_then(|value| value.to_str().ok());
    if hosts.next().is_some() || !web_host_allowed(host, behind_trusted_proxy) {
        return (StatusCode::FORBIDDEN, "request host rejected").into_response();
    }

    let mut origins = request.headers().get_all(header::ORIGIN).iter();
    let origin = match origins.next().map(HeaderValue::to_str).transpose() {
        Ok(origin) if origins.next().is_none() => origin,
        _ => return (StatusCode::FORBIDDEN, "invalid origin rejected").into_response(),
    };
    let require_https_origin = request
        .headers()
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .is_some_and(|proto| proto.trim().eq_ignore_ascii_case("https"));
    if !web_origin_allowed_for_scheme(origin, host, require_https_origin) {
        return (StatusCode::FORBIDDEN, "cross-origin request rejected").into_response();
    }

    let api_request = request.uri().path().starts_with("/api/");
    let mut response = next.run(request).await;
    if api_request {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

pub fn web_host_allowed(host: Option<&str>, behind_trusted_proxy: bool) -> bool {
    let Some(host) = host else {
        return false;
    };
    let Ok(authority) = host.parse::<Authority>() else {
        return false;
    };
    if host.contains('@') {
        return false;
    }
    behind_trusted_proxy
        || authority.host().eq_ignore_ascii_case("localhost")
        || authority
            .host()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

pub fn web_origin_allowed_for_scheme(
    origin: Option<&str>,
    host: Option<&str>,
    require_https: bool,
) -> bool {
    let Some(origin) = origin else {
        return true;
    };
    let Some(host) = host else {
        return false;
    };
    let Ok(origin_uri) = origin.parse::<Uri>() else {
        return false;
    };
    let Some(scheme) = origin_uri.scheme_str() else {
        return false;
    };
    let scheme_ok = if require_https {
        scheme.eq_ignore_ascii_case("https")
    } else {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    };
    if !scheme_ok {
        return false;
    }
    if origin_uri
        .path_and_query()
        .is_some_and(|pq| pq.as_str() != "/")
    {
        return false;
    }
    let Some(origin_authority) = origin_uri.authority() else {
        return false;
    };
    let Ok(host_authority) = host.parse::<Authority>() else {
        return false;
    };
    if origin_authority.as_str().contains('@') || host_authority.as_str().contains('@') {
        return false;
    }
    let default_port = if scheme.eq_ignore_ascii_case("https") {
        443
    } else {
        80
    };
    origin_authority
        .host()
        .eq_ignore_ascii_case(host_authority.host())
        && origin_authority.port_u16().unwrap_or(default_port)
            == host_authority.port_u16().unwrap_or(default_port)
}
