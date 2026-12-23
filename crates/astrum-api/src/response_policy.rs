use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, header};
use axum::middleware::Next;
use axum::response::Response;

const DEFAULT_POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

const NOSNIFF: &str = "nosniff";

pub(crate) async fn apply(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    complete(response.headers_mut());
    response
}

fn complete(headers: &mut HeaderMap) {
    headers
        .entry(header::X_CONTENT_TYPE_OPTIONS)
        .or_insert(HeaderValue::from_static(NOSNIFF));
    headers
        .entry(header::CONTENT_SECURITY_POLICY)
        .or_insert(HeaderValue::from_static(DEFAULT_POLICY));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_response_gets_both_defaults() {
        let mut headers = HeaderMap::new();
        complete(&mut headers);
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], NOSNIFF);
        assert_eq!(headers[header::CONTENT_SECURITY_POLICY], DEFAULT_POLICY);
    }

    #[test]
    fn values_already_set_are_kept() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("sandbox"),
        );
        complete(&mut headers);
        assert_eq!(
            headers
                .get_all(header::CONTENT_SECURITY_POLICY)
                .iter()
                .collect::<Vec<_>>(),
            ["sandbox"]
        );
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], NOSNIFF);

        let mut headers = HeaderMap::new();
        headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("other"),
        );
        complete(&mut headers);
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "other");
        assert_eq!(headers[header::CONTENT_SECURITY_POLICY], DEFAULT_POLICY);
    }
}
