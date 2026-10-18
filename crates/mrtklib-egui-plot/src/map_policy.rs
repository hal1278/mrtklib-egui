//! HTTP policy decisions; file storage and request scheduling are independent.
use super::disk::Metadata;
use http::{Request, Response};
use http_cache_semantics::{BeforeRequest, CacheOptions, CachePolicy};
use std::time::{Duration, SystemTime};

// RFC 9111 section 1.2.2's overflow sentinel. Bounding deltas before handing
// them to the dependency also leaves room for response delay and resident age.
const MAX_DELTA: u64 = 1 << 31;
fn delta(value: &str) -> Option<u64> {
    if value.is_empty() || !value.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(value.parse::<u64>().unwrap_or(MAX_DELTA).min(MAX_DELTA))
}
fn trim_ows(value: &str) -> &str {
    value.trim_matches([' ', '\t'])
}
fn numeric_directive(name: &str) -> bool {
    matches!(
        name,
        "max-age"
            | "s-maxage"
            | "min-fresh"
            | "max-stale"
            | "stale-while-revalidate"
            | "stale-if-error"
    )
}
fn freshness_directive(name: &str) -> bool {
    matches!(name, "max-age" | "s-maxage" | "stale-while-revalidate")
}
fn directive_delta(value: &str) -> Option<u64> {
    let value = trim_ows(value);
    delta(
        value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .unwrap_or(value),
    )
}
fn directives(value: &str) -> Vec<&str> {
    let (mut quoted, mut escaped, mut start) = (false, false, 0);
    let mut parts = Vec::new();
    for (i, c) in value.char_indices() {
        if escaped {
            escaped = false;
        } else if quoted && c == '\\' {
            escaped = true;
        } else if c == '"' {
            quoted = !quoted;
        } else if c == ',' && !quoted {
            parts.push(&value[start..i]);
            start = i + 1;
        }
    }
    parts.push(&value[start..]);
    parts
}
fn normalized(headers: &[(String, String)]) -> Vec<(String, String)> {
    let mut invalid_freshness = false;
    let mut seen_freshness = std::collections::HashSet::new();
    let mut headers = headers
        .iter()
        .filter_map(|(name, value)| {
            let value = if name.eq_ignore_ascii_case("age") {
                // HTTP field OWS is allowed; signs, quotes, decimals and
                // whitespace within a number are not delta-seconds syntax.
                delta(trim_ows(value))?.to_string()
            } else if name.eq_ignore_ascii_case("cache-control") {
                directives(value)
                    .into_iter()
                    .filter_map(|part| {
                        let (name, value) = part
                            .trim()
                            .split_once('=')
                            .map_or((part.trim(), None), |(k, v)| (k.trim(), Some(v)));
                        let name = name.to_ascii_lowercase();
                        if numeric_directive(&name) {
                            let parsed = value.and_then(directive_delta);
                            if freshness_directive(&name) {
                                if !seen_freshness.insert(name.clone()) {
                                    invalid_freshness = true;
                                    return None;
                                }
                                invalid_freshness |= parsed.is_none();
                            }
                            return parsed.map(|v| format!("{name}={v}"));
                        }
                        Some(match value {
                            Some(value) => format!("{name}={value}"),
                            None => name,
                        })
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            } else {
                value.clone()
            };
            Some((name.clone(), value))
        })
        .collect::<Vec<_>>();
    if invalid_freshness {
        // Dropping invalid freshness alone would activate the local fallback.
        // Keep the library responsible for rejecting reuse, including SWR.
        headers.push(("cache-control".into(), "no-cache".into()));
    }
    headers
}

/// The dependency splits quoted comma lists as directives. Project only its
/// supported directives, without ignored field-list arguments, so an extension
/// value cannot smuggle an unsanitized numeric directive into its parser.
fn policy_cache_control(value: &str) -> String {
    directives(value)
        .into_iter()
        .filter_map(|part| {
            let (name, value) = part
                .trim()
                .split_once('=')
                .map_or((part.trim(), None), |(name, value)| (name, Some(value)));
            if numeric_directive(name) {
                return value.and_then(delta).map(|v| format!("{name}={v}"));
            }
            matches!(
                name,
                "no-cache"
                    | "no-store"
                    | "must-revalidate"
                    | "proxy-revalidate"
                    | "public"
                    | "private"
                    | "immutable"
                    | "no-transform"
            )
            .then(|| name.to_owned())
        })
        .collect::<Vec<_>>()
        .join(", ")
}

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
        .flat_map(|(_, v)| directives(v))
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
            directives(v).into_iter().any(|v| {
                v.trim()
                    .split('=')
                    .next()
                    .is_some_and(|k| k.eq_ignore_ascii_case(name))
            })
        })
}
fn response(headers: &[(String, String)], days: u32) -> Response<()> {
    let mut response = Response::new(());
    let headers = normalized(headers);
    for (k, v) in &headers {
        let v = if k.eq_ignore_ascii_case("cache-control") {
            policy_cache_control(v)
        } else {
            v.clone()
        };
        if let (Ok(k), Ok(v)) = (
            http::header::HeaderName::from_bytes(k.as_bytes()),
            http::HeaderValue::from_str(&v),
        ) {
            response.headers_mut().append(k, v);
        }
    }
    let has_max_age = has_directive(&headers, "max-age");
    if !has_max_age && !response.headers().contains_key("expires") {
        response.headers_mut().append(
            "cache-control",
            format!("max-age={}", (u64::from(days) * 86400).min(MAX_DELTA))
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
    let headers = normalized(
        &response
            .headers()
            .iter()
            .filter_map(|(k, v)| v.to_str().ok().map(|v| (k.to_string(), v.to_owned())))
            .collect::<Vec<_>>(),
    );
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
    let safe = normalized(
        &response
            .headers()
            .iter()
            .filter_map(|(k, v)| v.to_str().ok().map(|v| (k.to_string(), v.to_owned())))
            .collect::<Vec<_>>(),
    );
    // Do not introduce the fallback directive into a 304's stored headers.
    for name in ["age", "cache-control"] {
        if response.headers().contains_key(name) {
            response.headers_mut().remove(name);
            for (_, value) in safe
                .iter()
                .filter(|(key, _)| key.eq_ignore_ascii_case(name))
            {
                response.headers_mut().append(
                    http::header::HeaderName::from_static(name),
                    value.parse().map_err(|_| "invalid tile headers")?,
                );
            }
        }
    }
    // A validating response without Age starts at zero; do not inherit the old
    // CDN Age merely because the dependency replaces only supplied headers.
    if !response.headers().contains_key("age") {
        response
            .headers_mut()
            .insert("age", http::HeaderValue::from_static("0"));
    }
    let mut policy_response = response.clone();
    policy_response.headers_mut().remove("cache-control");
    for value in response.headers().get_all("cache-control") {
        let projected = policy_cache_control(value.to_str().map_err(|_| "invalid tile headers")?);
        policy_response.headers_mut().append(
            "cache-control",
            projected.parse().map_err(|_| "invalid tile headers")?,
        );
    }
    let http_cache_semantics::AfterResponse::NotModified(_, mut merged) =
        old.policy.after_response(request, &policy_response, now)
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
    // Cache-Control/Date/Age before reconstructing the policy, so newly supplied
    // headers are not shadowed by synthetic fallback or generated cache headers.
    for name in ["cache-control", "date", "age"] {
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
        now.checked_add(self.response_delay.min(Duration::from_secs(MAX_DELTA)))
            .unwrap_or(now)
    }
    pub fn before_request(&self, request: &Request<()>, now: SystemTime) -> BeforeRequest {
        self.policy.before_request(request, self.policy_time(now))
    }
    pub fn refresh_fallback(&mut self, request: &Request<()>, days: u32) {
        // Rebuild even old serialized policies before any evaluation: their
        // original server headers may predate the input-saturation adapter.
        self.headers = normalized(&self.headers);
        self.policy = CachePolicy::new_options(
            request,
            &response(&self.headers, days),
            self.validated,
            options(),
        );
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
        if let Some(value) = directive(&self.headers, "max-age") {
            return Duration::from_secs(delta(&value).unwrap_or(0));
        }
        // Scheduling is independent of reuse prohibitions (notably no-cache).
        let headers = self
            .headers
            .iter()
            .filter(|(name, _)| {
                name.eq_ignore_ascii_case("date") || name.eq_ignore_ascii_case("expires")
            })
            .cloned()
            .collect::<Vec<_>>();
        let response = response(&headers, days);
        CachePolicy::new_options(request, &response, self.validated, options())
            .time_to_live(self.validated)
    }
    pub fn may_validate(&self, request: &Request<()>, now: SystemTime, days: u32) -> bool {
        now.duration_since(self.validated).unwrap_or_default()
            >= self.validation_interval(request, days)
    }
    pub fn validation_interval(&self, request: &Request<()>, days: u32) -> Duration {
        self.lifetime(request, days).max(super::REQUEST_INTERVAL)
    }
    pub fn wake_after(&self, request: &Request<()>, now: SystemTime, days: u32) -> Duration {
        if self.fresh(request, now) {
            self.policy
                .time_to_live(self.policy_time(now))
                .max(Duration::from_millis(1))
        } else {
            self.validation_interval(request, days)
                .saturating_sub(now.duration_since(self.validated).unwrap_or_default())
                .max(super::REQUEST_INTERVAL)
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
    fn untrusted_deltas_saturate_and_directive_names_are_case_insensitive() {
        let (request, metadata, now) = sample(
            &[
                ("cache-control", "Max-Age=60"),
                ("age", "18446744073709551615"),
            ],
            7,
        );
        for delay in [0, 1, 60, MAX_DELTA] {
            let later = now + Duration::from_secs(delay);
            assert!(!metadata.fresh(&request, later));
            assert!(!metadata.usable(&request, later, 7));
            metadata.wake_after(&request, later, 7);
        }
        assert_eq!(
            metadata.headers.iter().find(|(k, _)| k == "age").unwrap().1,
            MAX_DELTA.to_string()
        );
        for (control, storable, fresh) in [
            ("No-Store, Max-Age=60", false, false),
            ("No-Cache, Max-Age=60", true, false),
            ("Max-Age=60", true, true),
        ] {
            let (request, metadata, now) = sample(&[("cache-control", control)], 7);
            assert_eq!(metadata.policy.is_storable(), storable);
            assert_eq!(metadata.fresh(&request, now), fresh);
            assert_eq!(metadata.usable(&request, now, 7), fresh);
            assert_eq!(
                metadata.validation_interval(&request, 7),
                Duration::from_secs(60)
            );
            assert!(!metadata.may_validate(&request, now + Duration::from_secs(59), 7));
            assert!(metadata.may_validate(&request, now + Duration::from_secs(60), 7));
        }
        let headers = normalized(&[(
            "cache-control".into(),
            "No-Cache=\"X-Mixed, Y-Case\", Ext=KeepCase, Max-Age=999999999999999999999999999"
                .into(),
        )]);
        assert_eq!(
            headers[0].1,
            "no-cache=\"X-Mixed, Y-Case\", ext=KeepCase, max-age=2147483648"
        );
    }
    #[test]
    fn all_numeric_headers_are_total_on_fetch_304_and_legacy_sidecar_paths() {
        fn paths(headers: &[(&str, &str)]) -> (Request<()>, [Metadata; 3], SystemTime) {
            let (request, fetched, now) = sample(headers, 7);
            let (_, old, _) = sample(&[("cache-control", "max-age=60"), ("etag", "\"tile\"")], 7);
            let mut response = Response::builder()
                .status(304)
                .header("etag", "\"tile\"")
                .body(())
                .unwrap();
            for (name, value) in headers {
                response.headers_mut().append(
                    http::header::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                    value.parse().unwrap(),
                );
            }
            let validated =
                revalidated(&old, &request, &response, now, 7, Duration::from_secs(2)).unwrap();
            // Deserialize a pre-adapter sidecar, including its unsafe policy.
            *response.status_mut() = http::StatusCode::OK;
            let mut legacy = fetched.clone();
            legacy.policy = CachePolicy::new_options(&request, &response, now, options());
            legacy.headers = response
                .headers()
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_str().unwrap().to_owned()))
                .collect();
            let mut loaded: Metadata =
                serde_json::from_slice(&serde_json::to_vec(&legacy).unwrap()).unwrap();
            loaded.refresh_fallback(&request, 7);
            (request, [fetched, validated, loaded], now)
        }
        fn assert_library_inputs(metadata: &Metadata) {
            // Inspect the actual serialized dependency policy, not only our
            // sidecar's header list, to catch permissive-parser bypasses.
            let serialized = serde_json::to_value(&metadata.policy).unwrap();
            let res = serialized.get("res").unwrap();
            fn values(value: &serde_json::Value) -> Vec<&str> {
                if let Some(value) = value.as_str() {
                    vec![value]
                } else {
                    value
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|v| v.as_str().unwrap())
                        .collect()
                }
            }
            for value in res.get("age").into_iter().flat_map(values) {
                assert!(value.bytes().all(|c| c.is_ascii_digit()) && !value.is_empty());
                assert!(value.parse::<u64>().unwrap() <= MAX_DELTA);
            }
            for control in res.get("cache-control").into_iter().flat_map(values) {
                for part in control.split(',') {
                    let (name, value) = part.trim().split_once('=').unwrap_or((part.trim(), ""));
                    if numeric_directive(name) {
                        assert!(
                            value.bytes().all(|c| c.is_ascii_digit()) && !value.is_empty(),
                            "{part}"
                        );
                        assert!(value.parse::<u64>().unwrap() <= MAX_DELTA);
                    }
                }
            }
        }
        let invalid = [
            "+18446744073709551615",
            "+",
            "+60",
            "-",
            "-1",
            "-0",
            "1.5",
            "1 2",
            "1\t2",
            "",
            " \t",
            "\" 60 \"",
            "\"60\"\"",
            "60x",
        ];
        for value in invalid.into_iter().chain(["\"60\""]) {
            let (request, paths, now) = paths(&[("cache-control", "max-age=60"), ("age", value)]);
            for metadata in paths {
                assert_library_inputs(&metadata);
                assert!(
                    metadata.fresh(&request, now + Duration::from_secs(2)),
                    "invalid Age {value:?} must act as absent"
                );
                assert!(
                    metadata
                        .headers
                        .iter()
                        .filter(|(k, _)| k == "age")
                        .all(|(_, v)| v == "0")
                );
                metadata.wake_after(&request, now + Duration::from_secs(2), 7);
            }
        }
        for value in [
            "0",
            "0060",
            " \t60\t ",
            "18446744073709551615",
            "999999999999999999999999999999999",
        ] {
            let expected = delta(trim_ows(value)).unwrap();
            let (request, paths, now) = paths(&[("cache-control", "max-age=60"), ("age", value)]);
            for metadata in paths {
                assert_library_inputs(&metadata);
                assert_eq!(
                    metadata.headers.iter().find(|(k, _)| k == "age").unwrap().1,
                    expected.to_string()
                );
                assert_eq!(
                    metadata.fresh(&request, now + Duration::from_secs(2)),
                    expected < 58
                );
                metadata.usable(&request, now + Duration::from_secs(2), 7);
            }
        }
        for name in [
            "max-age",
            "s-maxage",
            "stale-while-revalidate",
            "min-fresh",
            "max-stale",
            "stale-if-error",
        ] {
            for value in invalid {
                let control = if name == "max-age" {
                    format!("{name}={value}, stale-while-revalidate=300")
                } else {
                    format!("max-age=60, {name}={value}")
                };
                let (request, paths, now) = paths(&[("cache-control", &control)]);
                for metadata in paths {
                    assert_library_inputs(&metadata);
                    assert!(
                        !has_directive(&metadata.headers, name),
                        "invalid {name}={value:?} must be removed"
                    );
                    if freshness_directive(name) {
                        assert!(!metadata.fresh(&request, now));
                        assert!(!metadata.usable(&request, now + Duration::from_secs(2), 7));
                    }
                    metadata.wake_after(&request, now + Duration::from_secs(2), 7);
                }
            }
            for value in [
                " \t60\t ",
                "\"60\"",
                "18446744073709551615",
                "999999999999999999999999999999999",
            ] {
                let control = format!("{name}={value}");
                let (_, paths, _) = paths(&[("cache-control", &control)]);
                for metadata in paths {
                    assert_library_inputs(&metadata);
                    assert_eq!(
                        directive(&metadata.headers, name).unwrap(),
                        directive_delta(value).unwrap().to_string()
                    );
                }
            }
            let (request, paths, now) = paths(&[("cache-control", name)]);
            for metadata in paths {
                assert_library_inputs(&metadata);
                assert!(!has_directive(&metadata.headers, name));
                if freshness_directive(name) {
                    assert!(!metadata.fresh(&request, now));
                }
            }
        }
        // Commas in unknown extension values must not introduce phantom numeric
        // directives into the dependency's simpler comma-splitting parser.
        let (request, paths, now) = paths(&[(
            "cache-control",
            "max-age=60, Ext=\"Mixed, min-fresh=+18446744073709551615, Other\"",
        )]);
        for metadata in paths {
            assert_library_inputs(&metadata);
            assert!(metadata.fresh(&request, now));
            assert!(
                directive(&metadata.headers, "ext")
                    .unwrap()
                    .contains("Mixed")
            );
        }
    }
    #[test]
    fn old_sidecars_and_304_headers_are_sanitized_before_policy_evaluation() {
        let (request, mut old, now) =
            sample(&[("cache-control", "max-age=0"), ("etag", "\"tile\"")], 7);
        let unsafe_response = Response::builder()
            .header("age", u64::MAX.to_string())
            .header("cache-control", "Max-Age=60")
            .header("etag", "\"tile\"")
            .body(())
            .unwrap();
        // Model a sidecar written before input normalization was introduced.
        old.policy = CachePolicy::new_options(&request, &unsafe_response, now, options());
        old.headers = unsafe_response
            .headers()
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_str().unwrap().to_owned()))
            .collect();
        let mut loaded: Metadata =
            serde_json::from_slice(&serde_json::to_vec(&old).unwrap()).unwrap();
        loaded.refresh_fallback(&request, 7);
        assert!(!loaded.fresh(&request, now + Duration::from_secs(2)));
        let response = Response::builder()
            .status(304)
            .header("etag", "\"tile\"")
            .header("age", u64::MAX.to_string())
            .header("cache-control", "No-Cache, Max-Age=60")
            .body(())
            .unwrap();
        let updated = revalidated(
            &loaded,
            &request,
            &response,
            now + Duration::from_secs(3),
            7,
            Duration::from_secs(2),
        )
        .unwrap();
        assert!(!updated.fresh(&request, now + Duration::from_secs(5)));
        assert!(!updated.usable(&request, now + Duration::from_secs(5), 7));
        assert_eq!(
            updated.validation_interval(&request, 7),
            Duration::from_secs(60)
        );
    }
    #[test]
    fn validation_interval_uses_lifetime_independently_of_reuse() {
        for (headers, days, interval) in [
            (
                vec![("cache-control", "no-cache, max-age=60")],
                7,
                Duration::from_secs(60),
            ),
            (
                vec![("cache-control", "max-age=0")],
                7,
                super::super::REQUEST_INTERVAL,
            ),
            (
                vec![("cache-control", "no-cache")],
                7,
                Duration::from_secs(604800),
            ),
            (
                vec![
                    ("cache-control", "no-cache"),
                    ("date", "Wed, 01 Jan 2020 00:00:00 GMT"),
                    ("expires", "Wed, 01 Jan 2020 00:01:00 GMT"),
                ],
                7,
                Duration::from_secs(60),
            ),
        ] {
            let (request, metadata, now) = sample(&headers, days);
            assert!(!metadata.fresh(&request, now));
            assert_eq!(metadata.validation_interval(&request, days), interval);
        }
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
