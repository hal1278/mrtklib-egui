//! NMEA-0183 GGA/RMC/ZDA reader for plotting.
use crate::reader::{Dataset, Epoch};
use mrtklib_egui_plotkit::leap::leap_at_utc;
use mrtklib_egui_plotkit::{SolutionPoint, llh_to_ecef};
use std::io::BufRead;
use std::time::{SystemTime, UNIX_EPOCH};

const NS_PER_SEC: i64 = 1_000_000_000;
const DAY_NS: i64 = 86_400 * NS_PER_SEC;
const HALF_DAY_NS: i64 = DAY_NS / 2;
/// Tolerance for sub-second rounding differences between RMC/ZDA and GGA clocks (50 ms).
const CLOCK_TOL_NS: i64 = 50_000_000;
/// Largest delay of a sentence behind a later one that is still read as a delay
/// across midnight rather than as a day apart (5 min): a late pre-midnight GGA after
/// midnight, or a delayed first RMC/ZDA after leading GGAs.
const MIDNIGHT_DELAY_NS: i64 = 300 * NS_PER_SEC;
/// Days between 1970-01-01 (UNIX epoch) and 1980-01-06 (GPS epoch).
const UNIX_TO_GPS_EPOCH_SECS: i128 = 3657 * 86_400;

struct Reference {
    line: usize,
    tod: i64,
    days: i64,
}

impl Reference {
    fn utc_ns(&self) -> i128 {
        i128::from(self.days) * i128::from(DAY_NS) + i128::from(self.tod)
    }
}

struct GgaRecord {
    line: usize,
    tod: i64,
    talker_gn: bool,
    position: [f64; 3],
    quality: u8,
    satellites: u16,
    age: f64,
}

enum ParsedSentence {
    Gga(GgaRecord),
    Ref(Reference),
    Ignored,
    Malformed,
}

pub(crate) fn trim_ascii(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let end = bytes[start..]
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(start, |i| start + i + 1);
    &bytes[start..end]
}

pub(crate) fn is_gp_or_gn(bytes: &[u8]) -> bool {
    bytes.starts_with(b"$GP") || bytes.starts_with(b"$GN")
}

fn is_supported_sentence_id(bytes: &[u8]) -> bool {
    bytes.len() >= 6
        && is_gp_or_gn(bytes)
        && matches!(&bytes[3..6], b"GGA" | b"RMC" | b"ZDA")
        && matches!(bytes.get(6), None | Some(b',') | Some(b'*'))
}

/// A GGA/RMC/ZDA sentence that passes validation, with or without a fix or date.
pub(crate) fn is_valid_supported_sentence(bytes: &[u8]) -> bool {
    is_supported_sentence_id(bytes)
        && !matches!(parse_sentence(bytes, 0), ParsedSentence::Malformed)
}

fn number(s: &str) -> Option<f64> {
    s.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn clock_ns(s: &str) -> Option<i64> {
    let (whole, frac) = match s.split_once('.') {
        Some((w, f)) => {
            if f.is_empty() || f.len() > 9 || !f.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (w, f)
        }
        None => (s, ""),
    };
    if whole.len() != 6 || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let h: i64 = whole[0..2].parse().ok()?;
    let m: i64 = whole[2..4].parse().ok()?;
    let sec: i64 = whole[4..6].parse().ok()?;
    if h >= 24 || m >= 60 || sec >= 60 {
        return None;
    }
    let frac_ns = if frac.is_empty() {
        0
    } else {
        let digits: i64 = frac.parse().ok()?;
        digits * 10_i64.pow((9 - frac.len()) as u32)
    };
    Some((h * 3600 + m * 60 + sec) * NS_PER_SEC + frac_ns)
}

fn parse_lat_lon(lat_str: &str, ns: &str, lon_str: &str, ew: &str) -> Option<(f64, f64)> {
    let lat_neg = match ns {
        "N" => false,
        "S" => true,
        _ => return None,
    };
    let lon_neg = match ew {
        "E" => false,
        "W" => true,
        _ => return None,
    };
    let lat = ddmm_to_deg(lat_str, 2, lat_neg)?;
    let lon = ddmm_to_deg(lon_str, 3, lon_neg)?;
    if lat.abs() > 90.0 || lon.abs() > 180.0 {
        return None;
    }
    Some((lat, lon))
}

fn reference_days(kind: &str, f: &[&str]) -> Option<i64> {
    let (d, m, y) = if kind == "RMC" {
        if !matches!(f.get(2).copied(), Some("A" | "V")) {
            return None;
        }
        let field = *f.get(9)?;
        if !f[3..7].iter().all(|s| s.is_empty()) {
            parse_lat_lon(f[3], f[4], f[5], f[6])?;
        }
        if field.len() != 6 || !field.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let d: u32 = field[0..2].parse().ok()?;
        let m: u32 = field[2..4].parse().ok()?;
        let y2: i32 = field[4..6].parse().ok()?;
        let y = y2 + if y2 >= 80 { 1900 } else { 2000 };
        (d, m, y)
    } else {
        if f.len() < 5 {
            return None;
        }
        if !(1..=2).contains(&f[2].len())
            || !(1..=2).contains(&f[3].len())
            || f[4].len() != 4
            || !f[2].bytes().all(|b| b.is_ascii_digit())
            || !f[3].bytes().all(|b| b.is_ascii_digit())
            || !f[4].bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let d: u32 = f[2].parse().ok()?;
        let m: u32 = f[3].parse().ok()?;
        let y: i32 = f[4].parse().ok()?;
        (d, m, y)
    };
    crate::time::date_days(y, m, d)
}

fn ddmm_to_deg(s: &str, deg_digits: usize, neg: bool) -> Option<f64> {
    let whole = match s.split_once('.') {
        Some((w, f)) => {
            if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            w
        }
        None => s,
    };
    if whole.len() != deg_digits + 2 || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let deg: f64 = whole[..deg_digits].parse().ok()?;
    let min: f64 = s[deg_digits..].parse().ok()?;
    if !min.is_finite() || !(0.0..60.0).contains(&min) {
        return None;
    }
    let val = deg + min / 60.0;
    Some(if neg { -val } else { val })
}

/// Map NMEA GGA quality indicator (0..=8) to RTKLIB/MRTKLIB solution quality Q.
fn map_gga_quality(gga_q: u8) -> u8 {
    match gga_q {
        1 => 5, // SINGLE
        2 => 4, // DGPS
        3 => 6, // PPP (MRTKLIB outnmea_gga)
        4 => 1, // FIX
        5 => 2, // FLOAT
        6 => 7, // DR
        _ => 0, // NONE / unknown
    }
}

fn parse_sentence(trimmed: &[u8], line: usize) -> ParsedSentence {
    if !is_gp_or_gn(trimmed) {
        return ParsedSentence::Ignored;
    }
    // Printable ASCII only: control bytes such as NUL leave the XOR checksum unchanged.
    if !trimmed.iter().all(|b| (0x20..=0x7e).contains(b)) {
        return ParsedSentence::Malformed;
    }
    let text = std::str::from_utf8(trimmed).unwrap();
    if trimmed.len() < 10 || trimmed[trimmed.len() - 3] != b'*' {
        return ParsedSentence::Malformed;
    }
    let hex = &text[trimmed.len() - 2..];
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return ParsedSentence::Malformed;
    }
    let Ok(checksum) = u8::from_str_radix(hex, 16) else {
        return ParsedSentence::Malformed;
    };
    let body = &text[1..trimmed.len() - 3];
    // One sentence per line: no further start or checksum delimiter in the body.
    if body.contains(['*', '$']) {
        return ParsedSentence::Malformed;
    }
    let actual = body.bytes().fold(0u8, |acc, b| acc ^ b);
    if checksum != actual {
        return ParsedSentence::Malformed;
    }
    if !is_supported_sentence_id(trimmed) {
        return ParsedSentence::Ignored;
    }
    let f: Vec<&str> = body.split(',').collect();
    let kind = &f[0][2..];
    let talker_gn = f[0].starts_with("GN");
    // Recognize standard / MRTKLIB no-fix placeholder sentences after checksum validation.
    if f.get(1).copied().unwrap_or("").is_empty() {
        let no_fix = match kind {
            "GGA" => {
                f.len() >= 15 && f[2..6].iter().all(|s| s.is_empty()) && matches!(f[6], "" | "0")
            }
            "RMC" => {
                f.len() >= 10 && matches!(f[2], "" | "V") && f[3..10].iter().all(|s| s.is_empty())
            }
            "ZDA" => f.len() >= 5 && f[2..5].iter().all(|s| s.is_empty()),
            _ => false,
        };
        return if no_fix {
            ParsedSentence::Ignored
        } else {
            ParsedSentence::Malformed
        };
    }
    let Some(tod) = f.get(1).and_then(|s| clock_ns(s)) else {
        return ParsedSentence::Malformed;
    };
    if kind != "GGA" {
        if kind == "RMC" && f.len() >= 10 && f[2] == "V" && f[9].is_empty() {
            let coords_ok = f[3..7].iter().all(|s| s.is_empty())
                || parse_lat_lon(f[3], f[4], f[5], f[6]).is_some();
            return if coords_ok {
                ParsedSentence::Ignored
            } else {
                ParsedSentence::Malformed
            };
        }
        return match reference_days(kind, &f) {
            Some(days) => ParsedSentence::Ref(Reference { line, tod, days }),
            None => ParsedSentence::Malformed,
        };
    }
    if f.len() < 15 {
        return ParsedSentence::Malformed;
    }
    let Ok(gga_q) = f[6].parse::<u8>() else {
        return ParsedSentence::Malformed;
    };
    if gga_q > 8 {
        return ParsedSentence::Malformed;
    }
    // A no-fix record (quality 0) may leave the position and altitude unavailable;
    // populated fields are validated either way, and quality 0 is ignored below.
    let no_fix = gga_q == 0;
    let lat_lon = if no_fix && f[2..6].iter().all(|s| s.is_empty()) {
        None
    } else {
        let Some(ll) = parse_lat_lon(f[2], f[3], f[4], f[5]) else {
            return ParsedSentence::Malformed;
        };
        Some(ll)
    };
    let satellites = if f[7].is_empty() {
        0
    } else {
        let Ok(ns) = f[7].parse::<u16>() else {
            return ParsedSentence::Malformed;
        };
        ns
    };
    let altitude = if no_fix && f[9].is_empty() && f[10].is_empty() {
        0.0
    } else {
        let Some(a) = number(f[9]) else {
            return ParsedSentence::Malformed;
        };
        if f[10] != "M" {
            return ParsedSentence::Malformed;
        }
        a
    };
    let geoid = if f[11].is_empty() {
        if !f[12].is_empty() && f[12] != "M" {
            return ParsedSentence::Malformed;
        }
        0.0
    } else {
        if f[12] != "M" {
            return ParsedSentence::Malformed;
        }
        let Some(g) = number(f[11]) else {
            return ParsedSentence::Malformed;
        };
        g
    };
    let age = if f[13].is_empty() {
        0.0
    } else {
        let Some(a) = number(f[13]) else {
            return ParsedSentence::Malformed;
        };
        a
    };
    let height = altitude + geoid;
    if !height.is_finite() {
        return ParsedSentence::Malformed;
    }
    // Quality 0 is no fix, even when a receiver fills in last-known coordinates.
    let Some((lat, lon)) = lat_lon.filter(|_| !no_fix) else {
        return ParsedSentence::Ignored;
    };
    ParsedSentence::Gga(GgaRecord {
        line,
        tod,
        talker_gn,
        position: llh_to_ecef([lat, lon, height]),
        quality: map_gga_quality(gga_q),
        satellites,
        age,
    })
}

fn now_utc_gps_epoch_ns() -> Result<i128, String> {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "System clock is before 1970-01-01 UTC; cannot infer NMEA date".to_owned())?;
    let unix_ns =
        i128::from(dur.as_secs()) * i128::from(NS_PER_SEC) + i128::from(dur.subsec_nanos());
    Ok(unix_ns - UNIX_TO_GPS_EPOCH_SECS * i128::from(NS_PER_SEC))
}

fn clocks_match(a: i64, b: i64) -> bool {
    let diff = (a - b).abs();
    diff <= CLOCK_TOL_NS || DAY_NS - diff <= CLOCK_TOL_NS
}

/// Resolve a GGA time-of-day against a single explicit RMC/ZDA reference,
/// choosing the nearest occurrence within ±12 hours.
/// When `prefer_before` is true, an exact 12-hour tie resolves before `r`.
/// Returns `(resolved_utc_ns, abs_delta_ns)`.
fn resolve_against_ref(tod: i64, r: &Reference, prefer_before: bool) -> (i128, i128) {
    let mut delta = tod - r.tod;
    let carry = if delta > HALF_DAY_NS || (prefer_before && delta == HALF_DAY_NS) {
        delta -= DAY_NS;
        -1
    } else if delta < -HALF_DAY_NS || (!prefer_before && delta == -HALF_DAY_NS) {
        delta += DAY_NS;
        1
    } else {
        0
    };
    let utc = i128::from(r.days + carry) * i128::from(DAY_NS) + i128::from(tod);
    (utc, i128::from(delta.abs()))
}

/// Place `tod` on a day relative to the latest timestamp so far, `anchor_utc_ns`.
/// A clock ahead of the anchor's stays on its day, however long the gap; a clock
/// more than 12 hours behind has rolled over midnight; a clock up to 12 hours behind
/// is a late fix on the same day. The exception is a clock just before midnight
/// while the anchor is just after it (within `MIDNIGHT_DELAY_NS`): a late fix from
/// the previous day.
fn advance_from(anchor_utc_ns: i128, tod: i64) -> i128 {
    let day_ns = i128::from(DAY_NS);
    let current_day = anchor_utc_ns.div_euclid(day_ns);
    let current_tod = anchor_utc_ns.rem_euclid(day_ns) as i64;
    let delta = tod - current_tod;
    let day = if delta <= -HALF_DAY_NS {
        current_day + 1
    } else if delta >= DAY_NS - MIDNIGHT_DELAY_NS {
        current_day - 1
    } else {
        current_day
    };
    day * day_ns + i128::from(tod)
}

/// Track midnight rollovers using the highest relative timestamp seen so far.
fn compute_rolls(records: &[GgaRecord]) -> Vec<i64> {
    let mut rolls = Vec::with_capacity(records.len());
    let Some(first) = records.first() else {
        return rolls;
    };
    rolls.push(0);
    let mut max_rel_ns = i128::from(first.tod);
    let day_ns = i128::from(DAY_NS);
    for rec in &records[1..] {
        let rel_ns = advance_from(max_rel_ns, rec.tod);
        if rel_ns > max_rel_ns {
            max_rel_ns = rel_ns;
        }
        rolls.push(rel_ns.div_euclid(day_ns) as i64);
    }
    rolls
}

pub(crate) fn parse_bytes(reader: impl BufRead) -> Result<Dataset, String> {
    parse_bytes_with_now(reader, now_utc_gps_epoch_ns)
}

fn parse_bytes_with_now(
    mut reader: impl BufRead,
    now_fn: impl FnOnce() -> Result<i128, String>,
) -> Result<Dataset, String> {
    let mut records: Vec<GgaRecord> = Vec::new();
    let mut refs: Vec<Reference> = Vec::new();
    let mut rejected = 0;

    let mut line_idx = 0usize;
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        let n = reader
            .read_until(b'\n', &mut bytes)
            .map_err(|e| format!("cannot read NMEA text: {e}"))?;
        if n == 0 {
            break;
        }
        let current_line = line_idx;
        line_idx += 1;

        match parse_sentence(trim_ascii(&bytes), current_line) {
            ParsedSentence::Gga(rec) => records.push(rec),
            ParsedSentence::Ref(r) => refs.push(r),
            ParsedSentence::Ignored => {}
            ParsedSentence::Malformed => rejected += 1,
        }
    }

    let mut warnings = Vec::new();
    if records.is_empty() {
        return Err(format!(
            "No usable NMEA GGA fixes found ({rejected} malformed sentence(s))"
        ));
    }

    let utc_ns: Vec<i128> = if refs.is_empty() {
        let rolls = compute_rolls(&records);
        let now_utc_ns = now_fn()?;
        let max_rel_ns = records
            .iter()
            .zip(&rolls)
            .map(|(r, &roll)| i128::from(roll) * i128::from(DAY_NS) + i128::from(r.tod))
            .max()
            .unwrap();
        warnings.push(
            "NMEA file has no RMC/ZDA date; inferred the most recent UTC date not after the system clock"
                .into(),
        );
        let origin_days = (now_utc_ns - max_rel_ns).div_euclid(i128::from(DAY_NS));
        records
            .iter()
            .zip(&rolls)
            .map(|(r, &roll)| {
                (origin_days + i128::from(roll)) * i128::from(DAY_NS) + i128::from(r.tod)
            })
            .collect()
    } else {
        let mut resolved = vec![0i128; records.len()];
        // Leading GGAs before the first explicit reference: track rollovers and anchor
        // the last leading GGA to refs[0].
        let first_after_ref0 = records.partition_point(|r| r.line < refs[0].line);
        if first_after_ref0 > 0 {
            let leading = &records[..first_after_ref0];
            let rolls = compute_rolls(leading);
            let day_ns = i128::from(DAY_NS);
            let anchor_idx = leading
                .iter()
                .zip(&rolls)
                .enumerate()
                .max_by_key(|&(_, (rec, &roll))| i128::from(roll) * day_ns + i128::from(rec.tod))
                .map_or(0, |(i, _)| i);
            // The latest leading fix lies at most MIDNIGHT_DELAY_NS after refs[0]
            // (a delayed reference, possibly across midnight); otherwise it lies before
            // refs[0], on the same or the previous day.
            let delta = leading[anchor_idx].tod - refs[0].tod;
            let carry = if delta > MIDNIGHT_DELAY_NS {
                -1
            } else if delta <= MIDNIGHT_DELAY_NS - DAY_NS {
                1
            } else {
                0
            };
            let anchor_day = i128::from(refs[0].days + carry);
            let origin_days = anchor_day - i128::from(rolls[anchor_idx]);
            for (i, (rec, &roll)) in leading.iter().zip(&rolls).enumerate() {
                resolved[i] = (origin_days + i128::from(roll)) * day_ns + i128::from(rec.tod);
            }
        }
        // Each span following refs[k] (up to refs[k+1] or EOF) tracks rollovers forward
        // from refs[k]. When surrounding references uniquely bracket a fix's day, use
        // that date; for GGA-before-RMC pairs across a day gap, snap the trailing fix
        // to refs[k+1] once refs[k] has already been matched.
        let mut max_utc_ns = resolved[..first_after_ref0]
            .iter()
            .copied()
            .max()
            .unwrap_or(i128::MIN);
        let day_ns = i128::from(DAY_NS);
        let tol_ns = i128::from(CLOCK_TOL_NS);
        for (k, prev) in refs.iter().enumerate() {
            let start = records.partition_point(|r| r.line < prev.line);
            let next = refs.get(k + 1);
            let end = next.map_or(records.len(), |n| {
                records.partition_point(|r| r.line < n.line)
            });
            let mut prev_matched = start > 0 && clocks_match(records[start - 1].tod, prev.tod);
            let next_matched_after =
                next.is_some_and(|n| end < records.len() && clocks_match(records[end].tod, n.tod));
            let trailing_next_start = next.map_or(end, |n| {
                let mut i = end;
                while i > start && clocks_match(records[i - 1].tod, n.tod) {
                    i -= 1;
                }
                i
            });
            max_utc_ns = max_utc_ns.max(prev.utc_ns());
            let range = next
                .filter(|n| n.utc_ns() >= prev.utc_ns() && n.utc_ns() >= max_utc_ns)
                .map(|n| (prev.utc_ns() - tol_ns, n.utc_ns() + tol_ns));
            for (offset, rec) in records[start..end].iter().enumerate() {
                let tod_ns = i128::from(rec.tod);
                let unique_in_range = range.and_then(|(lo, hi)| {
                    let min_day = (lo - tod_ns + day_ns - 1).div_euclid(day_ns);
                    let max_day = (hi - tod_ns).div_euclid(day_ns);
                    (min_day == max_day).then_some(min_day * day_ns + tod_ns)
                });
                let chosen = if let Some(u) = unique_in_range {
                    u
                } else {
                    let from_max = advance_from(max_utc_ns, rec.tod);
                    let in_trailing_next = start + offset >= trailing_next_start;
                    if let Some(n) = next
                        && (offset + 1 == end - start || in_trailing_next)
                        && !(next_matched_after && clocks_match(rec.tod, n.tod))
                    {
                        let (u_next, d_next) = resolve_against_ref(rec.tod, n, true);
                        let d_max = (from_max - max_utc_ns).abs();
                        if d_next < d_max
                            || (prev_matched
                                && (d_next == d_max || (d_next <= tol_ns && d_max <= tol_ns)))
                        {
                            u_next
                        } else {
                            from_max
                        }
                    } else {
                        from_max
                    }
                };
                if clocks_match(rec.tod, prev.tod) && (chosen - prev.utc_ns()).abs() <= tol_ns {
                    prev_matched = true;
                }
                if chosen > max_utc_ns {
                    max_utc_ns = chosen;
                }
                resolved[start + offset] = chosen;
            }
        }
        resolved
    };

    let mut maximum_ns = i128::MIN;
    let mut reversals = 0usize;
    let mut kept: Vec<(i128, bool, usize, &GgaRecord)> = Vec::with_capacity(records.len());
    for (idx, (rec, &t_ns)) in records.iter().zip(&utc_ns).enumerate() {
        if t_ns < maximum_ns {
            reversals += 1;
        } else {
            maximum_ns = t_ns;
            kept.push((t_ns, rec.talker_gn, idx, rec));
        }
    }
    if reversals > 0 {
        warnings.push(format!(
            "Skipped {reversals} out-of-order NMEA GGA epoch(s)"
        ));
    }

    // At identical UTC timestamps, prefer GN over GP, and later input for the same talker.
    kept.sort_by_key(|&(t_ns, talker_gn, idx, _)| (t_ns, talker_gn, idx));
    let mut deduped: Vec<(i128, &GgaRecord)> = Vec::with_capacity(kept.len());
    let mut duplicates_removed = 0usize;
    let mut conflicts = 0usize;
    for (t_ns, _, _, rec) in kept {
        if let Some(last) = deduped.last_mut()
            && last.0 == t_ns
        {
            duplicates_removed += 1;
            if last.1.position != rec.position || last.1.quality != rec.quality {
                conflicts += 1;
            }
            last.1 = rec;
        } else {
            deduped.push((t_ns, rec));
        }
    }
    if conflicts > 0 {
        warnings.push(format!(
            "{conflicts} duplicate NMEA epoch(s) had differing position or quality"
        ));
    }
    warnings.push("Times converted from UTC to GPST with the built-in leap-second table".into());

    let ns_per_sec = i128::from(NS_PER_SEC);
    let points = deduped
        .into_iter()
        .map(|(t_utc_ns, rec)| {
            let whole_utc_s = t_utc_ns.div_euclid(ns_per_sec);
            let frac_ns = t_utc_ns.rem_euclid(ns_per_sec);
            let leap = i128::from(leap_at_utc(whole_utc_s as f64));
            let gpst_ns = t_utc_ns + leap * ns_per_sec;
            let gpst_s = (whole_utc_s + leap) as f64 + frac_ns as f64 * 1e-9;
            Epoch {
                time_ns: gpst_ns,
                point: SolutionPoint {
                    time: gpst_s,
                    position: rec.position,
                    quality: rec.quality,
                    satellites: rec.satellites,
                    age: rec.age,
                    ratio: 0.0,
                },
            }
        })
        .collect();

    Ok(Dataset {
        points,
        base: None,
        relative: false,
        time_system: "GPST".into(),
        malformed: rejected,
        duplicates_removed,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sentence(body: &str) -> String {
        let sum = body.bytes().fold(0u8, |acc, b| acc ^ b);
        format!("${body}*{sum:02X}\n")
    }

    fn gga(clock: &str, talker: &str, quality: u8) -> String {
        sentence(&format!(
            "{talker}GGA,{clock},3400.000,N,13900.000,E,{quality},12,0.8,10,M,30,M,1.5,19"
        ))
    }

    fn is_malformed_nmea_candidate(bytes: &[u8]) -> bool {
        matches!(parse_sentence(bytes, 0), ParsedSentence::Malformed)
    }

    fn parse_raw(bytes: &[u8], now_utc_ns: i128) -> Result<Dataset, String> {
        parse_bytes_with_now(bytes, || Ok(now_utc_ns))
    }

    fn parse_text(text: &str, now_utc_ns: i128) -> Result<Dataset, String> {
        parse_raw(text.as_bytes(), now_utc_ns)
    }

    fn utc_ns(year: i32, month: u32, day: u32, h: i64, m: i64, s: i64) -> i128 {
        let days = crate::time::date_days(year, month, day).unwrap();
        i128::from(days) * i128::from(DAY_NS) + i128::from((h * 3600 + m * 60 + s) * NS_PER_SEC)
    }

    #[test]
    fn rmc_zda_rollover_subsecond_and_quality_mapping() {
        let text = format!(
            "{}{}{}{}{}",
            gga("235959.000", "GP", 4),
            sentence("GNRMC,000000.00,A,,,,,,,300826,,"),
            gga("000000.200", "GN", 5),
            gga("000000.400", "GP", 1),
            gga("000000.600", "GN", 3),
        );
        let d = parse_text(&text, 0).unwrap();
        assert_eq!(d.points.len(), 4);
        assert_eq!(d.malformed, 0);
        // 2026: GPST - UTC = 18 s
        let leap_ns = 18 * i128::from(NS_PER_SEC);
        assert_eq!(
            d.points[0].time_ns,
            utc_ns(2026, 8, 29, 23, 59, 59) + leap_ns
        );
        assert_eq!(
            d.points[1].time_ns,
            utc_ns(2026, 8, 30, 0, 0, 0) + 200_000_000 + leap_ns
        );
        assert_eq!(
            d.points[2].time_ns,
            utc_ns(2026, 8, 30, 0, 0, 0) + 400_000_000 + leap_ns
        );
        // RTKLIB/MRTKLIB quality mapping: 4->1(FIX), 5->2(FLOAT), 1->5(SINGLE), 3->6(PPP)
        assert_eq!(
            d.points.iter().map(|p| p.quality).collect::<Vec<_>>(),
            [1, 2, 5, 6]
        );
        let llh = mrtklib_egui_plotkit::ecef_to_llh(d.points[0].position);
        assert!((llh[0] - 34.0).abs() < 1e-8);
        assert!((llh[1] - 139.0).abs() < 1e-8);
        assert!((llh[2] - 40.0).abs() < 1e-6);
        assert_eq!(d.points[0].satellites, 12);
        assert_eq!(d.points[0].age, 1.5);
    }

    #[test]
    fn overnight_gap_post_ref_rollover_day_gap_and_late_fix() {
        let leap_ns = 18 * i128::from(NS_PER_SEC);
        // Overnight gap >5 min resolved by explicit RMC dates
        let overnight = format!(
            "{}{}{}{}",
            sentence("GPRMC,235000.00,A,,,,,,,290826,,"),
            gga("235000.00", "GP", 4),
            gga("001000.00", "GP", 4),
            sentence("GPRMC,001000.00,A,,,,,,,300826,,"),
        );
        let d = parse_text(&overnight, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(
            d.points[0].time_ns,
            utc_ns(2026, 8, 29, 23, 50, 0) + leap_ns
        );
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 30, 0, 10, 0) + leap_ns);

        // Multiple refs early in the day, then GGA-only across midnight with a 10-min gap
        let post_ref = format!(
            "{}{}{}{}{}",
            sentence("GPZDA,120000,29,08,2026,,"),
            gga("120000", "GP", 4),
            sentence("GPZDA,120100,29,08,2026,,"),
            gga("235500", "GP", 4),
            gga("000500", "GP", 4),
        );
        let d = parse_text(&post_ref, 0).unwrap();
        assert_eq!(d.points.len(), 3);
        assert_eq!(d.points[2].time_ns, utc_ns(2026, 8, 30, 0, 5, 0) + leap_ns);

        // 24-hour recording gap with identical clock times on consecutive days
        let day_gap = format!(
            "{}{}{}{}",
            sentence("GPZDA,120000,29,08,2026,,"),
            gga("120000", "GP", 4),
            sentence("GPZDA,120000,30,08,2026,,"),
            gga("120000", "GP", 4),
        );
        let d = parse_text(&day_gap, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(d.points[0].time_ns, utc_ns(2026, 8, 29, 12, 0, 0) + leap_ns);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 30, 12, 0, 0) + leap_ns);

        // Same-day gap >12 h resolved by matching next ZDA on the same day
        let same_day_gap = format!(
            "{}{}{}{}",
            sentence("GPZDA,060000,29,08,2026,,"),
            gga("060000", "GP", 4),
            gga("200000", "GP", 4),
            sentence("GPZDA,200000,29,08,2026,,"),
        );
        let d = parse_text(&same_day_gap, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 29, 20, 0, 0) + leap_ns);

        // Same-day out-of-order RMC/GGA pair >5 min behind is skipped without failing
        let same_day_rev = format!(
            "{}{}{}{}",
            sentence("GPRMC,121000.00,A,,,,,,,290826,,"),
            gga("121000", "GP", 4),
            sentence("GPRMC,120000.00,A,,,,,,,290826,,"),
            gga("120000", "GP", 4),
        );
        let d = parse_text(&same_day_rev, 0).unwrap();
        assert_eq!(d.points.len(), 1);
        assert_eq!(
            d.points[0].time_ns,
            utc_ns(2026, 8, 29, 12, 10, 0) + leap_ns
        );

        // 24-hour recording gap when GGA precedes its matching RMC
        let gga_first_day_gap = format!(
            "{}{}{}{}",
            gga("120000", "GP", 4),
            sentence("GPRMC,120000.00,A,,,,,,,290826,,"),
            gga("120000", "GP", 4),
            sentence("GPRMC,120000.00,A,,,,,,,300826,,"),
        );
        let d = parse_text(&gga_first_day_gap, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(d.points[0].time_ns, utc_ns(2026, 8, 29, 12, 0, 0) + leap_ns);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 30, 12, 0, 0) + leap_ns);

        // Candidate within [prev, next] wins over an out-of-range closer candidate
        let bounded = format!(
            "{}{}{}{}",
            sentence("GPZDA,235000,29,08,2026,,"),
            gga("000100", "GP", 4),
            sentence("GPZDA,235900,30,08,2026,,"),
            gga("235900", "GP", 4),
        );
        let d = parse_text(&bounded, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(d.points[0].time_ns, utc_ns(2026, 8, 30, 0, 1, 0) + leap_ns);
        assert_eq!(
            d.points[1].time_ns,
            utc_ns(2026, 8, 30, 23, 59, 0) + leap_ns
        );

        // Isolated late dated fix >12h earlier on previous date is skipped without failing
        let isolated_late = format!(
            "{}{}{}{}{}{}",
            sentence("GPZDA,120000,30,08,2026,,"),
            gga("120000", "GP", 4),
            sentence("GPZDA,235500,29,08,2026,,"),
            gga("235500", "GP", 4),
            sentence("GPZDA,120001,30,08,2026,,"),
            gga("120001", "GP", 4),
        );
        let d = parse_text(&isolated_late, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(d.points[0].time_ns, utc_ns(2026, 8, 30, 12, 0, 0) + leap_ns);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 30, 12, 0, 1) + leap_ns);

        // Continuous 24h+ GGA-only stream after initial ZDA keeps rolled-over day when clock repeats
        let full_day = format!(
            "{}{}{}{}{}{}",
            sentence("GPZDA,120000,29,08,2026,,"),
            gga("120000", "GP", 4),
            gga("200000", "GP", 4),
            gga("040000", "GP", 4),
            gga("120000", "GP", 4),
            gga("120100", "GP", 4),
        );
        let d = parse_text(&full_day, 0).unwrap();
        assert_eq!(d.points.len(), 5);
        assert_eq!(d.points[3].time_ns, utc_ns(2026, 8, 30, 12, 0, 0) + leap_ns);
        assert_eq!(d.points[4].time_ns, utc_ns(2026, 8, 30, 12, 1, 0) + leap_ns);

        // Sparse next ZDA on the following day must not pull earlier GGAs forward by a day
        // even when the last day-1 GGA shares the next ZDA's clock.
        let sparse_future = format!(
            "{}{}{}{}{}",
            sentence("GPZDA,120000,29,08,2026,,"),
            gga("120001", "GP", 4),
            gga("120002", "GP", 4),
            sentence("GPZDA,120002,30,08,2026,,"),
            gga("120002", "GP", 4),
        );
        let d = parse_text(&sparse_future, 0).unwrap();
        assert_eq!(d.points.len(), 3);
        assert_eq!(d.points[0].time_ns, utc_ns(2026, 8, 29, 12, 0, 1) + leap_ns);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 29, 12, 0, 2) + leap_ns);
        assert_eq!(d.points[2].time_ns, utc_ns(2026, 8, 30, 12, 0, 2) + leap_ns);

        // Exact 12-hour same-day gap stays on the same day
        let twelve_hour = format!(
            "{}{}{}",
            sentence("GPZDA,060000,29,08,2026,,"),
            gga("060000", "GP", 4),
            gga("180000", "GP", 4),
        );
        let d = parse_text(&twelve_hour, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 29, 18, 0, 0) + leap_ns);

        // Uniquely bounded fix between Aug 29 06:00 and Aug 30 08:00 resolves to Aug 29 19:00
        let unique_bounded = format!(
            "{}{}{}{}{}",
            sentence("GPZDA,060000,29,08,2026,,"),
            gga("060000", "GP", 4),
            gga("190000", "GP", 4),
            sentence("GPZDA,080000,30,08,2026,,"),
            gga("080000", "GP", 4),
        );
        let d = parse_text(&unique_bounded, 0).unwrap();
        assert_eq!(d.points.len(), 3);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 29, 19, 0, 0) + leap_ns);

        // Rounded RMC clock (120000.10) vs matching GGA (120000.096) does not shift day
        let rounded_rmc = format!(
            "{}{}{}{}",
            sentence("GPRMC,120000.10,A,,,,,,,290826,,"),
            gga("120000.096", "GP", 4),
            sentence("GPRMC,120000.10,A,,,,,,,300826,,"),
            gga("120000.096", "GP", 4),
        );
        let d = parse_text(&rounded_rmc, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(
            d.points[0].time_ns,
            utc_ns(2026, 8, 29, 12, 0, 0) + 96_000_000 + leap_ns
        );
        assert_eq!(
            d.points[1].time_ns,
            utc_ns(2026, 8, 30, 12, 0, 0) + 96_000_000 + leap_ns
        );

        // Leading GGA 12 hours before first ZDA resolves to the same day before ZDA
        let leading_twelve = format!(
            "{}{}{}",
            gga("060000", "GP", 4),
            sentence("GPZDA,180000,29,08,2026,,"),
            gga("180000", "GP", 4),
        );
        let d = parse_text(&leading_twelve, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(d.points[0].time_ns, utc_ns(2026, 8, 29, 6, 0, 0) + leap_ns);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 29, 18, 0, 0) + leap_ns);

        // GGA-before-RMC with rounded RMC clock across 24h gap preserves both days
        let gga_first_rounded = format!(
            "{}{}{}{}",
            gga("120000.096", "GP", 4),
            sentence("GPRMC,120000.10,A,,,,,,,290826,,"),
            gga("120000.096", "GP", 4),
            sentence("GPRMC,120000.10,A,,,,,,,300826,,"),
        );
        let d = parse_text(&gga_first_rounded, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(
            d.points[0].time_ns,
            utc_ns(2026, 8, 29, 12, 0, 0) + 96_000_000 + leap_ns
        );
        assert_eq!(
            d.points[1].time_ns,
            utc_ns(2026, 8, 30, 12, 0, 0) + 96_000_000 + leap_ns
        );

        // Leading sequence with trailing stale pre-midnight fix anchors on latest chronological fix
        let leading_stale = format!(
            "{}{}{}{}{}",
            gga("235800", "GP", 4),
            gga("000200", "GP", 4),
            gga("235900", "GP", 4),
            sentence("GPZDA,120000,30,08,2026,,"),
            gga("120000", "GP", 4),
        );
        let d = parse_text(&leading_stale, 0).unwrap();
        assert_eq!(d.points.len(), 3);
        assert_eq!(
            d.points[0].time_ns,
            utc_ns(2026, 8, 29, 23, 58, 0) + leap_ns
        );
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 30, 0, 2, 0) + leap_ns);
        assert_eq!(d.points[2].time_ns, utc_ns(2026, 8, 30, 12, 0, 0) + leap_ns);

        // Leading GGA >12h before first ZDA stays on the same day before ZDA
        let leading_early = format!(
            "{}{}{}",
            gga("060000", "GP", 4),
            sentence("GPZDA,190000,30,08,2026,,"),
            gga("190000", "GP", 4),
        );
        let d = parse_text(&leading_early, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(d.points[0].time_ns, utc_ns(2026, 8, 30, 6, 0, 0) + leap_ns);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 30, 19, 0, 0) + leap_ns);

        // Mixed ZDA-then-GGA on day 1 and GGA-then-RMC on day 2 at same clock keeps both
        let mixed_order_gap = format!(
            "{}{}{}{}",
            sentence("GPZDA,120000,29,08,2026,,"),
            gga("120000", "GP", 4),
            gga("120000", "GP", 4),
            sentence("GPRMC,120000,A,,,,,,,300826,,"),
        );
        let d = parse_text(&mixed_order_gap, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(d.points[0].time_ns, utc_ns(2026, 8, 29, 12, 0, 0) + leap_ns);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 30, 12, 0, 0) + leap_ns);

        // Trailing GP/GN pair before day-2 RMC is dated together without overwriting day 1
        let pair_before_day2 = format!(
            "{}{}{}{}{}",
            sentence("GPZDA,120000,29,08,2026,,"),
            gga("120000", "GP", 4),
            gga("120000", "GP", 1),
            gga("120000", "GN", 5),
            sentence("GPRMC,120000,A,,,,,,,300826,,"),
        );
        let d = parse_text(&pair_before_day2, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(d.points[0].quality, 1); // Day 1 FIX preserved
        assert_eq!(d.points[1].quality, 2); // Day 2 GN FLOAT wins over GP SINGLE

        // Slightly delayed first ZDA (2s behind leading GGA) keeps leading GGA on same day
        let delayed_first_zda = format!(
            "{}{}{}{}",
            gga("120002", "GP", 4),
            sentence("GPZDA,120000,30,08,2026,,"),
            gga("120003", "GP", 4),
            sentence("GPRMC,120003,A,,,,,,,300826,,"),
        );
        let d = parse_text(&delayed_first_zda, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(d.points[0].time_ns, utc_ns(2026, 8, 30, 12, 0, 2) + leap_ns);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 30, 12, 0, 3) + leap_ns);

        // Late pre-midnight fix must not advance rollover twice
        let late = format!(
            "{}{}{}{}{}",
            sentence("GPZDA,235959,29,08,2026,,"),
            gga("235959", "GP", 4),
            gga("000001", "GP", 4),
            gga("235958", "GP", 4),
            gga("000002", "GP", 4),
        );
        let d = parse_text(&late, 0).unwrap();
        assert_eq!(d.points.len(), 3);
        assert_eq!(
            d.points[0].time_ns,
            utc_ns(2026, 8, 29, 23, 59, 59) + leap_ns
        );
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 30, 0, 0, 1) + leap_ns);
        assert_eq!(d.points[2].time_ns, utc_ns(2026, 8, 30, 0, 0, 2) + leap_ns);
    }

    #[test]
    fn leading_fix_before_delayed_pre_midnight_reference_takes_next_day() {
        let leap_ns = 18 * i128::from(NS_PER_SEC);
        let text = format!(
            "{}{}{}{}",
            gga("000000.010", "GP", 4),
            sentence("GPZDA,235959.990,29,08,2026,,"),
            gga("000001", "GP", 4),
            sentence("GPRMC,000001,A,,,,,,,300826,,"),
        );
        let d = parse_text(&text, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(
            d.points[0].time_ns,
            utc_ns(2026, 8, 30, 0, 0, 0) + 10_000_000 + leap_ns
        );
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 30, 0, 0, 1) + leap_ns);

        // Beyond the delay window, the leading fix lies before the reference on its day.
        let text = format!(
            "{}{}",
            gga("001000", "GP", 4),
            sentence("GPZDA,235959,29,08,2026,,"),
        );
        let d = parse_text(&text, 0).unwrap();
        assert_eq!(d.points[0].time_ns, utc_ns(2026, 8, 29, 0, 10, 0) + leap_ns);
    }

    #[test]
    fn forward_same_day_gap_over_twelve_hours_is_kept() {
        let leap_ns = 18 * i128::from(NS_PER_SEC);
        // GGA-only, date inferred from the clock
        let now = utc_ns(2026, 12, 1, 23, 0, 0);
        let text = format!("{}{}", gga("060000", "GP", 4), gga("200000", "GP", 4));
        let d = parse_text(&text, now).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(d.points[0].time_ns, utc_ns(2026, 12, 1, 6, 0, 0) + leap_ns);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 12, 1, 20, 0, 0) + leap_ns);
        assert!(!d.warnings.iter().any(|w| w.contains("out-of-order")));

        // Initial ZDA with no later date reference
        let text = format!(
            "{}{}{}",
            sentence("GPZDA,060000,29,08,2026,,"),
            gga("060000", "GP", 4),
            gga("200000", "GP", 4),
        );
        let d = parse_text(&text, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 29, 20, 0, 0) + leap_ns);

        // A pre-midnight fix late within the delay window is still skipped.
        let text = format!(
            "{}{}{}{}",
            sentence("GPZDA,000100,30,08,2026,,"),
            gga("000100", "GP", 4),
            gga("235900", "GP", 4),
            gga("000200", "GP", 4),
        );
        let d = parse_text(&text, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 30, 0, 2, 0) + leap_ns);
    }

    #[test]
    fn evening_fix_matched_by_next_reference_takes_its_date() {
        let leap_ns = 18 * i128::from(NS_PER_SEC);
        let text = format!(
            "{}{}{}{}",
            sentence("GPZDA,000100,30,08,2026,,"),
            gga("000100", "GP", 4),
            gga("235900", "GP", 4),
            sentence("GPZDA,235900,30,08,2026,,"),
        );
        let d = parse_text(&text, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(
            d.points[1].time_ns,
            utc_ns(2026, 8, 30, 23, 59, 0) + leap_ns
        );
    }

    #[test]
    fn evening_fix_bracketed_by_dates_is_kept() {
        let leap_ns = 18 * i128::from(NS_PER_SEC);
        let text = format!(
            "{}{}{}{}",
            sentence("GPZDA,000000,02,07,2026,,"),
            gga("000000", "GP", 4),
            gga("235800", "GP", 4),
            sentence("GPZDA,235900,02,07,2026,,"),
        );
        let d = parse_text(&text, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 7, 2, 23, 58, 0) + leap_ns);
    }

    #[test]
    fn extra_sentence_delimiters_are_malformed() {
        for body in [
            "GPGGA,120000,3400.000,N,13900.000,E,4,12,0.8,10,M,30,M,1.5,1*9",
            "GPGGA,120000,3400.000,N,13900.000,E,4,12,0.8,10,M,30,M,1.5,1$9",
        ] {
            assert!(is_malformed_nmea_candidate(trim_ascii(
                sentence(body).as_bytes()
            )));
        }
    }

    #[test]
    fn evening_fix_before_next_date_rollover_is_kept() {
        let leap_ns = 18 * i128::from(NS_PER_SEC);
        let text = format!(
            "{}{}{}{}{}",
            sentence("GPZDA,000400,02,07,2026,,"),
            gga("000400", "GP", 4),
            gga("235900", "GP", 4),
            gga("000300", "GP", 4),
            sentence("GPZDA,000400,03,07,2026,,"),
        );
        let d = parse_text(&text, 0).unwrap();
        assert_eq!(d.points.len(), 3);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 7, 2, 23, 59, 0) + leap_ns);
        assert_eq!(d.points[2].time_ns, utc_ns(2026, 7, 3, 0, 3, 0) + leap_ns);
    }

    #[test]
    fn same_day_fix_after_late_reference_is_not_backdated() {
        let leap_ns = 18 * i128::from(NS_PER_SEC);
        let text = format!(
            "{}{}{}{}{}{}",
            sentence("GPZDA,080000,02,07,2026,,"),
            gga("080000", "GP", 4),
            gga("080200", "GP", 4),
            gga("080701", "GP", 4),
            sentence("GPZDA,080100,02,07,2026,,"),
            gga("080702", "GP", 4),
        );
        let d = parse_text(&text, 0).unwrap();
        assert_eq!(d.points.len(), 4);
        assert_eq!(d.points[2].time_ns, utc_ns(2026, 7, 2, 8, 7, 1) + leap_ns);
        assert_eq!(d.points[3].time_ns, utc_ns(2026, 7, 2, 8, 7, 2) + leap_ns);
    }

    #[test]
    fn no_fix_gga_without_altitude_is_ignored() {
        let no_alt = sentence("GPGGA,120000,3400.000,N,13900.000,E,0,00,,,,,,,");
        let line = trim_ascii(no_alt.as_bytes());
        assert!(!is_malformed_nmea_candidate(line));
        assert!(is_valid_supported_sentence(line));
        assert!(matches!(parse_sentence(line, 0), ParsedSentence::Ignored));
        // A populated altitude is still validated.
        let bad_unit = sentence("GPGGA,120000,3400.000,N,13900.000,E,0,00,,10,F,,,,");
        assert!(is_malformed_nmea_candidate(trim_ascii(bad_unit.as_bytes())));
    }

    #[test]
    fn rollover_tracking_continues_from_leading_fixes() {
        let leap_ns = 18 * i128::from(NS_PER_SEC);
        let text = format!(
            "{}{}{}{}",
            gga("000001", "GP", 4),
            sentence("GPZDA,235959,29,08,2026,,"),
            gga("130000", "GP", 4),
            gga("130001", "GP", 4),
        );
        let d = parse_text(&text, 0).unwrap();
        assert_eq!(d.points.len(), 3);
        assert_eq!(d.points[0].time_ns, utc_ns(2026, 8, 30, 0, 0, 1) + leap_ns);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 30, 13, 0, 0) + leap_ns);
        assert_eq!(d.points[2].time_ns, utc_ns(2026, 8, 30, 13, 0, 1) + leap_ns);
    }

    #[test]
    fn evening_fix_with_next_reference_clock_is_kept() {
        let leap_ns = 18 * i128::from(NS_PER_SEC);
        let text = format!(
            "{}{}{}{}{}",
            sentence("GPZDA,000000,02,07,2026,,"),
            gga("000000", "GP", 4),
            gga("235900", "GP", 4),
            gga("000100", "GP", 4),
            sentence("GPZDA,235900,02,07,2026,,"),
        );
        let d = parse_text(&text, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 7, 2, 23, 59, 0) + leap_ns);
        assert!(
            d.warnings
                .iter()
                .any(|w| w.contains("Skipped 1 out-of-order"))
        );
    }

    #[test]
    fn no_fix_gga_with_invalid_hemisphere_is_malformed() {
        for body in [
            "GPGGA,120000,,X,,,0,00,,,,,,,",
            "GPGGA,120000,,,,Y,0,00,,,,,,,",
        ] {
            assert!(is_malformed_nmea_candidate(trim_ascii(
                sentence(body).as_bytes()
            )));
        }
        let ok = sentence("GPGGA,120000,,,,,0,00,,,,,,,");
        assert!(!is_malformed_nmea_candidate(trim_ascii(ok.as_bytes())));
    }

    #[test]
    fn high_rate_fix_before_delayed_reference_is_kept() {
        let leap_ns = 18 * i128::from(NS_PER_SEC);
        let text = format!(
            "{}{}{}{}",
            sentence("GPRMC,120000.00,A,,,,,,,290826,,"),
            gga("120000.00", "GP", 4),
            gga("120000.20", "GP", 4),
            sentence("GPZDA,120000.00,29,08,2026,,"),
        );
        let d = parse_text(&text, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        assert_eq!(
            d.points[1].time_ns,
            utc_ns(2026, 8, 29, 12, 0, 0) + 200_000_000 + leap_ns
        );
        assert!(!d.warnings.iter().any(|w| w.contains("out-of-order")));
    }

    #[test]
    fn distinct_clock_before_next_reference_takes_its_date() {
        let leap_ns = 18 * i128::from(NS_PER_SEC);
        let text = format!(
            "{}{}{}{}{}",
            sentence("GPZDA,120000,29,08,2026,,"),
            gga("200000", "GP", 4),
            gga("120100", "GP", 4),
            sentence("GPZDA,120200,30,08,2026,,"),
            gga("120200", "GP", 4),
        );
        let d = parse_text(&text, 0).unwrap();
        assert_eq!(d.points.len(), 3);
        assert_eq!(d.points[0].time_ns, utc_ns(2026, 8, 29, 20, 0, 0) + leap_ns);
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 8, 30, 12, 1, 0) + leap_ns);
        assert_eq!(d.points[2].time_ns, utc_ns(2026, 8, 30, 12, 2, 0) + leap_ns);
    }

    #[test]
    fn quality_zero_gga_with_coordinates_is_ignored() {
        let text = format!(
            "{}{}{}",
            gga("120000", "GP", 4),
            gga("120000", "GN", 0),
            gga("120001", "GP", 0),
        );
        let d = parse_text(&text, 0).unwrap();
        assert_eq!(d.points.len(), 1);
        assert_eq!(d.points[0].quality, 1); // GP FIX not overwritten by GN no-fix
        assert_eq!(d.malformed, 0);
        assert_eq!(d.duplicates_removed, 0);
        // A quality-0 sentence with invalid fields is still malformed.
        let bad = sentence("GPGGA,120002,9999.000,N,13900.000,E,0,12,0.8,10,M,30,M,1,19");
        assert!(is_malformed_nmea_candidate(trim_ascii(bad.as_bytes())));
    }

    #[test]
    fn void_rmc_with_invalid_populated_coordinates_is_malformed() {
        let bad = sentence("GPRMC,120000.00,V,9999.000,N,13900.000,E,,,,,");
        assert!(is_malformed_nmea_candidate(trim_ascii(bad.as_bytes())));
        let ok = sentence("GPRMC,120000.00,V,3400.000,N,13900.000,E,,,,,");
        assert!(!is_malformed_nmea_candidate(trim_ascii(ok.as_bytes())));
        let empty = sentence("GPRMC,120000.00,V,,,,,,,,,");
        assert!(!is_malformed_nmea_candidate(trim_ascii(empty.as_bytes())));
        let text = format!("{}{}", gga("120000", "GP", 4), bad);
        let d = parse_text(&text, 0).unwrap();
        assert_eq!(d.malformed, 1);
    }

    #[test]
    fn embedded_control_byte_is_malformed() {
        // NUL in the station ID leaves the XOR checksum unchanged.
        let bad = sentence("GPGGA,120001,3400.000,N,13900.000,E,4,12,0.8,10,M,30,M,1.5,1\u{0}9");
        let text = format!("{}{}", gga("120000", "GP", 4), bad);
        let d = parse_text(&text, 0).unwrap();
        assert_eq!(d.points.len(), 1);
        assert_eq!(d.malformed, 1);
        assert!(is_malformed_nmea_candidate(trim_ascii(bad.as_bytes())));
    }

    #[test]
    fn missing_date_infers_most_recent_utc_before_pc_clock() {
        let now = utc_ns(2026, 12, 1, 7, 30, 0);
        let leap_ns = 18 * i128::from(NS_PER_SEC);

        // Before clock on same day -> 2026-12-01
        let d = parse_text(&gga("060000.000", "GN", 4), now).unwrap();
        assert_eq!(d.points[0].time_ns, utc_ns(2026, 12, 1, 6, 0, 0) + leap_ns);
        assert!(d.warnings.iter().any(|w| w.contains("inferred")));

        // After clock on same day -> previous day 2026-11-30
        let d = parse_text(&gga("080000.000", "GN", 4), now).unwrap();
        assert_eq!(d.points[0].time_ns, utc_ns(2026, 11, 30, 8, 0, 0) + leap_ns);

        // Midnight rollover with 10-min gap ending before clock -> 2026-11-30 23:55 .. 2026-12-01 00:05
        let text = format!("{}{}", gga("235500", "GP", 4), gga("000500", "GP", 4));
        let d = parse_text(&text, now).unwrap();
        assert_eq!(
            d.points[0].time_ns,
            utc_ns(2026, 11, 30, 23, 55, 0) + leap_ns
        );
        assert_eq!(d.points[1].time_ns, utc_ns(2026, 12, 1, 0, 5, 0) + leap_ns);
    }

    #[test]
    fn deduplication_reversals_rejection_invalid_utf8_and_date_mismatch() {
        let mut raw = Vec::new();
        raw.extend_from_slice(sentence("GPZDA,120000,29,08,2026,,").as_bytes());
        // Two-digit ZDA year is rejected as malformed
        raw.extend_from_slice(sentence("GPZDA,120000,29,08,26,,").as_bytes());
        // Invalid RMC status is rejected as malformed
        raw.extend_from_slice(sentence("GPRMC,120000.00,X,,,,,,,290826,,").as_bytes());
        // Impossible RMC latitude is rejected as malformed
        raw.extend_from_slice(
            sentence("GPRMC,120000.00,A,9999.000,N,13900.000,E,,,290826,,").as_bytes(),
        );
        // Standard / MRTKLIB no-fix placeholder sentences are ignored without inflating malformed
        raw.extend_from_slice(sentence("GPGGA,,,,,,,,,,,,,,").as_bytes());
        raw.extend_from_slice(sentence("GPRMC,,V,,,,,,,,,,N").as_bytes());
        raw.extend_from_slice(sentence("GPGGA,120000,,,,,0,00,,,,,,,").as_bytes());
        // Unsupported $GP sentence with bad checksum counts as malformed
        raw.extend_from_slice(b"$GPGSV,1,1,00*FF\n");
        // Truncated supported sentence is counted as malformed
        raw.extend_from_slice(b"$GPGGA\n");
        // Non-meter height unit is rejected as malformed
        raw.extend_from_slice(
            sentence("GPGGA,120000,3400.000,N,13900.000,E,4,12,0.8,10,F,30,M,1,19").as_bytes(),
        );
        raw.extend_from_slice(gga("120000.000", "GN", 5).as_bytes());
        raw.extend_from_slice(gga("120000.00", "GP", 4).as_bytes());
        raw.extend_from_slice(gga("115959", "GP", 4).as_bytes());
        // Invalid UTF-8 byte in a $GP line counts as malformed without aborting
        raw.extend_from_slice(b"$GPGGA,120000,\xFF*00\n");
        // Missing ddmm width (35.0 instead of 3500.0) counts as malformed
        raw.extend_from_slice(
            sentence("GPGGA,120000,35.0,N,13900.000,E,4,12,0.8,10,M,30,M,1,19").as_bytes(),
        );
        raw.extend_from_slice(gga("120001", "GP", 2).as_bytes());
        raw.extend_from_slice(b"$GPGGA,120002,3400.000,N,13900.000,E,4,12,0.8,10,M,30,M,1,19*FF\n");

        let d = parse_raw(&raw, 0).unwrap();
        assert_eq!(d.points.len(), 2);
        // GN(5->FLOAT=2) beats GP(4->FIX=1); 115959 skipped as reversal; 120001 has 2->DGPS=4
        assert_eq!(
            d.points.iter().map(|p| p.quality).collect::<Vec<_>>(),
            [2, 4]
        );
        assert_eq!(d.duplicates_removed, 1);
        assert_eq!(d.malformed, 9);

        // Valid ZDA/RMC with no usable GGA fixes returns an error
        let no_gga = format!(
            "{}$GPGGA,120000,3400.000,N,13900.000,E,4,12,0.8,10,M,30,M,1,19*FF\n",
            sentence("GPZDA,120000,29,08,2026,,"),
        );
        assert!(parse_text(&no_gga, 0).is_err());
    }
}
