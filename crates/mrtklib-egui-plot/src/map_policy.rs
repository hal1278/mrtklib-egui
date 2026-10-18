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
) -> Metadata {
    let headers = response
        .headers()
        .iter()
        .filter_map(|(k, v)| v.to_str().ok().map(|v| (k.to_string(), v.to_owned())))
        .collect::<Vec<_>>();
    Metadata {
        policy: CachePolicy::new_options(request, &self::response(&headers, days), now, options()),
        headers,
        fetched: now,
        validated: now,
        used: now,
    }
}
impl Metadata {
    /// Age is never reset to implement the validation cooldown.
    pub fn usable(&self, request: &Request<()>, now: SystemTime, days: u32) -> bool {
        if !self.policy.is_storable() {
            return false;
        }
        if matches!(
            self.policy.before_request(request, now),
            BeforeRequest::Fresh(_)
        ) {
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
            self.policy.before_request(request, now),
            BeforeRequest::Stale { matches: true, .. }
        ) {
            return false;
        }
        self.policy.age(now)
            < self
                .lifetime(request, days)
                .saturating_add(Duration::from_secs(window))
    }
    pub fn fresh(&self, request: &Request<()>, now: SystemTime) -> bool {
        self.policy.is_storable()
            && matches!(
                self.policy.before_request(request, now),
                BeforeRequest::Fresh(_)
            )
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
            self.policy.time_to_live(now).max(Duration::from_millis(1))
        } else {
            self.lifetime(request, days)
                .max(Duration::from_secs(1))
                .saturating_sub(now.duration_since(self.validated).unwrap_or_default())
                .max(Duration::from_millis(1))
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
        let metadata = metadata(&request, &response, now, days);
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
