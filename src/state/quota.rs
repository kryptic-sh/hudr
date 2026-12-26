//! Rate limits: the `quota` map and the `rate_limits` windows as
//! [`QuotaStatus`] entries.

use std::collections::BTreeMap;

use super::{
    HudInput,
    QuotaStatus,
    RawQuotaEntry,
    RawRateLimits,
};
use crate::format::{
    clamp_percent,
    sanitize_text,
};

/// Short labels for Antigravity's `quota` buckets, in display order: `gemini-*`
/// limit Gemini models, `3p-*` third-party (Claude, GPT) ones.
const QUOTA_BUCKET_LABELS: [(&str, &str); 4] = [
    ("gemini-5h", "gem 5h"),
    ("gemini-weekly", "gem 7d"),
    ("3p-5h", "3p 5h"),
    ("3p-weekly", "3p 7d"),
];

pub(super) fn extract_quotas(raw: &HudInput, now_unix: Option<u64>) -> Vec<QuotaStatus> {
    if let Some(ref map) = raw.quota {
        let out = quota_map_buckets(map);
        if !out.is_empty() {
            return out;
        }
    }

    let Some(limits) = raw.rate_limits.as_ref() else {
        return Vec::new();
    };
    rate_limit_windows(limits, now_unix)
}

fn quota_map_buckets(map: &BTreeMap<String, RawQuotaEntry>) -> Vec<QuotaStatus> {
    let mut out: Vec<(usize, QuotaStatus)> = map
        .iter()
        .filter(|(_, entry)| !entry.disabled.unwrap_or(false))
        .filter_map(|(bucket, entry)| {
            let frac = entry.remaining_fraction.filter(|f| f.is_finite())?;
            let known = QUOTA_BUCKET_LABELS
                .iter()
                .position(|(name, _)| name == bucket);
            let status = QuotaStatus {
                bucket: sanitize_text(bucket).into_owned(),
                label: known.map(|i| QUOTA_BUCKET_LABELS[i].1),
                remaining_fraction: frac.clamp(0.0, 1.0),
                // Antigravity sends 0 (with a 1970 `reset_time`) for a
                // window that has not started, so there is no reset to show.
                reset_in_seconds: entry.reset_in_seconds.filter(|&secs| secs > 0),
            };
            Some((known.unwrap_or(QUOTA_BUCKET_LABELS.len()), status))
        })
        .collect();
    // Known buckets in table order; the rest keep the map's name order.
    out.sort_by_key(|(rank, _)| *rank);
    out.into_iter().map(|(_, status)| status).collect()
}

fn rate_limit_windows(limits: &RawRateLimits, now_unix: Option<u64>) -> Vec<QuotaStatus> {
    let candidates = [
        ("five_hour", "5h", limits.five_hour.as_ref()),
        ("seven_day", "7d", limits.seven_day.as_ref()),
        ("primary", "primary", limits.primary.as_ref()),
        ("secondary", "secondary", limits.secondary.as_ref()),
    ];
    let mut out = Vec::new();
    for (name, label, bucket) in candidates {
        let Some(b) = bucket else {
            continue;
        };
        let remaining_frac = b
            .remaining_fraction
            .filter(|f| f.is_finite())
            .map(|f| f.clamp(0.0, 1.0))
            .or_else(|| {
                b.used_percentage
                    .or(b.used_percent)
                    .filter(|p| p.is_finite())
                    .map(|p| (1.0 - clamp_percent(p) / 100.0).clamp(0.0, 1.0))
            });
        let Some(frac) = remaining_frac else {
            continue;
        };
        let reset_in_seconds = b.reset_in_seconds.or_else(|| {
            let resets_at = b
                .resets_at
                .as_ref()
                .and_then(serde_json::Value::as_f64)
                .filter(|t| t.is_finite() && *t >= 0.0)?;
            Some((resets_at as u64).saturating_sub(now_unix?))
        });
        out.push(QuotaStatus {
            bucket: name.to_string(),
            label: Some(label),
            remaining_fraction: frac,
            reset_in_seconds,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::state::{
        IngestOptions,
        ingest_bytes_at,
    };

    #[test]
    fn ingests_every_claude_rate_limit_window_with_reset_times() {
        let now = 1_797_000_000;
        let json = br#"{
            "session_id": "s-1",
            "rate_limits": {
                "five_hour": { "used_percentage": 15.0, "resets_at": 1797007980 },
                "seven_day": { "used_percentage": 3, "resets_at": 1797345600.5 }
            }
        }"#;

        let (state, _) =
            ingest_bytes_at(json, &IngestOptions::default(), Some(now), |_| None).unwrap();
        let labels: Vec<_> = state.quotas.iter().map(|q| q.label).collect();
        assert_eq!(labels, [Some("5h"), Some("7d")]);
        assert!((state.quotas[0].remaining_fraction - 0.85).abs() < 1e-9);
        assert!((state.quotas[1].remaining_fraction - 0.97).abs() < 1e-9);
        assert_eq!(state.quotas[0].reset_in_seconds, Some(7_980));
        assert_eq!(state.quotas[1].reset_in_seconds, Some(345_600));

        // Without a clock the absolute reset time cannot be converted.
        let (no_clock, _) =
            ingest_bytes_at(json, &IngestOptions::default(), None, |_| None).unwrap();
        assert_eq!(no_clock.quotas[0].reset_in_seconds, None);
    }

    #[test]
    fn rate_limit_reset_prefers_relative_and_floors_past_times_at_zero() {
        let json = br#"{
            "session_id": "s-1",
            "rate_limits": {
                "five_hour": { "used_percentage": 1, "reset_in_seconds": 60, "resets_at": 5000 },
                "seven_day": { "used_percentage": 1, "resets_at": 10 }
            }
        }"#;
        let (state, _) =
            ingest_bytes_at(json, &IngestOptions::default(), Some(1_000), |_| None).unwrap();
        assert_eq!(state.quotas[0].reset_in_seconds, Some(60));
        assert_eq!(state.quotas[1].reset_in_seconds, Some(0));
    }

    #[test]
    fn non_numeric_resets_at_drops_only_the_reset_time() {
        let json = br#"{
            "session_id": "s-1",
            "rate_limits": {
                "five_hour": { "used_percentage": 15, "resets_at": "2026-12-06T12:00:00Z" }
            }
        }"#;
        let (state, _) =
            ingest_bytes_at(json, &IngestOptions::default(), Some(1_000), |_| None).unwrap();
        assert_eq!(state.quotas.len(), 1);
        assert!((state.quotas[0].remaining_fraction - 0.85).abs() < 1e-9);
        assert_eq!(state.quotas[0].reset_in_seconds, None);
    }
}
