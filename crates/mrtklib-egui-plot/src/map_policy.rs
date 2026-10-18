//! HTTP policy decisions; file storage and request scheduling are independent.
use super::disk::Metadata;
use http::{Request, Response};
use http_cache_semantics::{BeforeRequest, CacheOptions, CachePolicy};
use std::time::{Duration, SystemTime};

pub(super) fn request(url: &str) -> Result<Request<()>, String> {
    Request::get(url)
        .header("user-agent", super::USER_AGENT)
        .body(())
        .map_err(|_| "invalid tile URL".into())
}
fn options() -> CacheOptions {
    CacheOptions {
        shared: false,
        cache_heuristic: 0.0,
        immutable_min_time_to_live: Duration::ZERO,
        ..Default::default()
    }
}
pub(super) fn directive(headers: &[(String, String)], name: &str) -> Option<String> {
    let values: Vec<_> = headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("cache-control"))
        .flat_map(|(_, v)| v.split(','))
        .filter_map(|v| {
            let (k, value) = v.trim().split_once('=').unwrap_or((v.trim(), ""));
            k.eq_ignore_ascii_case(name)
                .then(|| value.trim().trim_matches('"').to_owned())
        })
        .collect();
    if values.len() == 1 {
        values.into_iter().next()
    } else {
        None
    }
}
fn has_directive(headers: &[(String, String)], name: &str) -> bool {
    headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("cache-control"))
        .any(|(_, v)| {
            v.split(',').any(|v| {
                v.trim()
                    .split('=')
                    .next()
                    .is_some_and(|k| k.eq_ignore_ascii_case(name))
            })
        })
}
fn response(headers: &[(String, String)], days: u32) -> Response<()> {
    let mut response = Response::new(());
    for (k, v) in headers {
        if let (Ok(k), Ok(v)) = (
            http::header::HeaderName::from_bytes(k.as_bytes()),
            http::HeaderValue::from_str(v),
        ) {
            response.headers_mut().append(k, v);
        }
    }
    let has_max_age = headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("cache-control"))
        .any(|(_, v)| {
            v.split(',').any(|v| {
                v.trim()
                    .split('=')
                    .next()
                    .is_some_and(|k| k.eq_ignore_ascii_case("max-age"))
            })
        });
    if !has_max_age && !response.headers().contains_key("expires") {
        response.headers_mut().append(
            "cache-control",
            format!("max-age={}", u64::from(days) * 86400)
                .parse()
                .unwrap(),
        );
    }
    response
}
pub(super) fn metadata<B>(
    request: &Request<()>,
    response: &Response<B>,
    now: SystemTime,
    days: u32,
    response_delay: Duration,
) -> Metadata {
    let headers = response
        .headers()
        .iter()
        .filter_map(|(k, v)| v.to_str().ok().map(|v| (k.to_string(), v.to_owned())))
        .collect::<Vec<_>>();
    Metadata {
        policy: CachePolicy::new_options(request, &self::response(&headers, days), now, options()),
        headers,
        response_delay,
        fetched: now,
        validated: now,
        used: now,
    }
}
/// Keep the dependency responsible for validator matching and replacement of
/// existing stored headers; supplement only the new fields it omits in a 304.
pub(super) fn revalidated(
    old: &Metadata,
    request: &Request<()>,
    response: &Response<()>,
    now: SystemTime,
    days: u32,
    response_delay: Duration,
) -> Result<Metadata, String> {
    let mut response = response.clone();
    // A validating response without Age starts at zero; do not inherit the old
    // CDN Age merely because the dependency replaces only supplied headers.
    if !response.headers().contains_key("age") {
        response
            .headers_mut()
            .insert("age", http::HeaderValue::from_static("0"));
    }
    let http_cache_semantics::AfterResponse::NotModified(_, mut merged) =
        old.policy.after_response(request, &response, now)
    else {
        return Err("HTTP 304 did not match the stored tile validator".into());
    };
    for name in response.headers().keys() {
        // The body is reused, so preserve the dependency's representation-field
        // exclusions and omit connection-specific fields, as required by HTTP.
        if !merged.headers.contains_key(name)
            && !matches!(
                name.as_str(),
                "content-length"
                    | "content-encoding"
                    | "transfer-encoding"
                    | "content-range"
                    | "connection"
                    | "keep-alive"
                    | "proxy-authenticate"
                    | "proxy-authorization"
                    | "te"
                    | "trailer"
                    | "upgrade"
            )
            && !response
                .headers()
                .get_all("connection")
                .iter()
                .filter_map(|v| v.to_str().ok())
                .flat_map(|v| v.split(','))
                .any(|v| v.trim().eq_ignore_ascii_case(name.as_str()))
        {
            for value in response.headers().get_all(name) {
                merged.headers.append(name.clone(), value.clone());
            }
        }
    }
    // The no-expiry heuristic is local, not a server directive. Restore the raw
    // Cache-Control/Date before reconstructing the policy, so newly supplied
    // Expires is not shadowed by a synthetic fallback max-age or generated Date.
    for name in ["cache-control", "date"] {
        merged.headers.remove(name);
        if response.headers().contains_key(name) {
            for value in response.headers().get_all(name) {
                merged
                    .headers
                    .append(http::header::HeaderName::from_static(name), value.clone());
            }
        } else {
            for (_, value) in old
                .headers
                .iter()
                .filter(|(key, _)| key.eq_ignore_ascii_case(name))
            {
                merged.headers.append(
                    http::header::HeaderName::from_static(name),
                    value.parse().map_err(|_| "invalid stored tile headers")?,
                );
            }
        }
    }
    let response = Response::from_parts(merged, ());
    let mut metadata = metadata(request, &response, now, days, response_delay);
    metadata.fetched = old.fetched;
    Ok(metadata)
}

impl Metadata {
    // The library's age model adds resident time but omits response transit.
    // Advancing its evaluation clock adds the exact measured delay, including
    // subsecond time, without resetting server Age or duplicating freshness logic.
    fn policy_time(&self, now: SystemTime) -> SystemTime {
        now + self.response_delay
    }
    pub fn before_request(&self, request: &Request<()>, now: SystemTime) -> BeforeRequest {
        self.policy.before_request(request, self.policy_time(now))
    }
    pub fn refresh_fallback(&mut self, request: &Request<()>, days: u32) {
        if !has_directive(&self.headers, "max-age")
            && !self
                .headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("expires"))
            && !matches!(
                self.before_request(request, self.validated),
                BeforeRequest::Stale { matches: false, .. }
            )
        {
            self.policy = CachePolicy::new_options(
                request,
                &response(&self.headers, days),
                self.validated,
                options(),
            );
        }
    }
    /// Age is never reset to implement the validation cooldown.
    pub fn usable(&self, request: &Request<()>, now: SystemTime, days: u32) -> bool {
        if !self.policy.is_storable() {
            return false;
        }
        if matches!(self.before_request(request, now), BeforeRequest::Fresh(_)) {
            return true;
        }
        if ["no-cache", "no-store", "must-revalidate"]
            .iter()
            .any(|name| has_directive(&self.headers, name))
        {
            return false;
        }
        let Some(window) =
            directive(&self.headers, "stale-while-revalidate").and_then(|v| v.parse::<u64>().ok())
        else {
            return false;
        };
        // Let the policy enforce matching URI and Vary, even in the SWR path.
        if !matches!(
            self.before_request(request, now),
            BeforeRequest::Stale { matches: true, .. }
        ) {
            return false;
        }
        self.policy.age(self.policy_time(now))
            < self
                .lifetime(request, days)
                .saturating_add(Duration::from_secs(window))
    }
    pub fn fresh(&self, request: &Request<()>, now: SystemTime) -> bool {
        self.policy.is_storable()
            && matches!(self.before_request(request, now), BeforeRequest::Fresh(_))
    }
    pub fn lifetime(&self, request: &Request<()>, days: u32) -> Duration {
        let mut response = response(&self.headers, days);
        response.headers_mut().remove("age");
        CachePolicy::new_options(request, &response, self.validated, options())
            .time_to_live(self.validated)
    }
    pub fn may_validate(&self, request: &Request<()>, now: SystemTime, days: u32) -> bool {
        now.duration_since(self.validated).unwrap_or_default()
            >= self.lifetime(request, days).max(Duration::from_secs(1))
    }
    pub fn wake_after(&self, request: &Request<()>, now: SystemTime, days: u32) -> Duration {
        if self.fresh(request, now) {
            self.policy
                .time_to_live(self.policy_time(now))
                .max(Duration::from_millis(1))
        } else {
            self.lifetime(request, days)
                .max(Duration::from_secs(1))
                .saturating_sub(now.duration_since(self.validated).unwrap_or_default())
                .max(Duration::from_millis(334))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(headers: &[(&str, &str)], days: u32) -> (Request<()>, Metadata, SystemTime) {
        let request = request("http://localhost/1/2/3.png").unwrap();
        let mut response = Response::new(());
        for (name, value) in headers {
            response.headers_mut().append(
                http::header::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                value.parse().unwrap(),
            );
        }
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_577_836_800);
        let metadata = metadata(&request, &response, now, days, Duration::ZERO);
        (request, metadata, now)
    }
    #[test]
    fn max_age_expires_fallback_and_server_prohibitions() {
        for (headers, days, lifetime) in [
            (vec![("cache-control", "max-age=60"), ("age", "20")], 7, 40),
            (
                vec![
                    ("date", "Wed, 01 Jan 2020 00:00:00 GMT"),
                    ("expires", "Wed, 01 Jan 2020 00:01:00 GMT"),
                ],
                7,
                60,
            ),
            (
                vec![
                    ("etag", "\"tile\""),
                    ("last-modified", "Tue, 31 Dec 2019 00:00:00 GMT"),
                ],
                7,
                604800,
            ),
            (vec![], 0, 0),
            (vec![("cache-control", "max-age=0")], 7, 0),
        ] {
            let (request, metadata, now) = sample(&headers, days);
            assert_eq!(
                metadata.policy.time_to_live(now),
                Duration::from_secs(lifetime)
            );
            assert_eq!(metadata.fresh(&request, now), lifetime > 0);
            assert!(!metadata.usable(&request, now + Duration::from_secs(lifetime + 1), days));
        }
        for directive in ["no-store", "no-cache", "must-revalidate"] {
            let control = format!("max-age=1, stale-while-revalidate=100, {directive}");
            let (request, metadata, now) = sample(&[("cache-control", &control)], 7);
            assert!(!metadata.usable(&request, now + Duration::from_secs(2), 7));
            if directive == "no-store" {
                assert!(!metadata.policy.is_storable());
            }
        }
    }
    #[test]
    fn swr_age_is_not_reset_and_max_age_validation_cooldown_is_independent() {
        let (request, metadata, now) = sample(
            &[
                (
                    "cache-control",
                    "max-age=19329, stale-while-revalidate=604800",
                ),
                ("age", "103691"),
            ],
            7,
        );
        assert!(!metadata.fresh(&request, now));
        assert!(metadata.usable(&request, now, 7));
        assert!(!metadata.may_validate(&request, now + Duration::from_secs(19328), 7));
        assert!(metadata.may_validate(&request, now + Duration::from_secs(19329), 7));
        assert!(!metadata.usable(&request, now + Duration::from_secs(604800), 7));
        let other = self::request("http://localhost/other").unwrap();
        assert!(!metadata.usable(&other, now, 7));
    }
    #[test]
    fn stale_policy_generates_both_conditional_headers() {
        let (request, metadata, now) = sample(
            &[
                ("cache-control", "max-age=1"),
                ("etag", "\"tile\""),
                ("last-modified", "Tue, 31 Dec 2019 00:00:00 GMT"),
            ],
            7,
        );
        let BeforeRequest::Stale { request, matches } = metadata
            .policy
            .before_request(&request, now + Duration::from_secs(2))
        else {
            panic!("expected validation");
        };
        assert!(matches);
        assert_eq!(request.headers["if-none-match"], "\"tile\"");
        assert_eq!(
            request.headers["if-modified-since"],
            "Tue, 31 Dec 2019 00:00:00 GMT"
        );
    }
}
