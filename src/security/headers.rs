//! Security headers middleware applied globally via Tower.
//! CSP, HSTS, X-Frame-Options, X-Content-Type-Options, Referrer-Policy.

use axum::{
    body::Body,
    http::{HeaderValue, Request, StatusCode},
    middleware::Next,
    response::Response,
};

pub async fn add_security_headers(req: Request<Body>, next: Next) -> Result<Response, StatusCode> {
    let mut response = next.run(req).await;

    let headers = response.headers_mut();

    headers.insert(
        "X-Content-Type-Options",
        HeaderValue::from_static("nosniff"),
    );
    // A handler that serves a page meant to be FRAMED (the signed embed path) hands us its own
    // policy in `x-embed-csp`. Everything else keeps the platform default: deny framing, and a
    // CSP that only allows our own origin. The marker header itself is removed so it never ships.
    let embed_csp = headers.remove("x-embed-csp");
    match embed_csp {
        Some(csp) => {
            headers.remove("X-Frame-Options");
            headers.insert("Content-Security-Policy", csp);
        }
        None => {
            headers.insert("X-Frame-Options", HeaderValue::from_static("DENY"));
        }
    }
    headers.insert(
        "Referrer-Policy",
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    headers.insert("X-XSS-Protection", HeaderValue::from_static("0"));
    headers.insert(
        "Strict-Transport-Security",
        HeaderValue::from_static("max-age=63072000; includeSubDomains; preload"),
    );
    if !headers.contains_key("Content-Security-Policy") {
        headers.insert(
            "Content-Security-Policy",
            HeaderValue::from_static(
                "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; \
                 img-src 'self' data: https:; connect-src 'self'; frame-ancestors 'none'; form-action 'self'",
            ),
        );
    }

    Ok(response)
}
