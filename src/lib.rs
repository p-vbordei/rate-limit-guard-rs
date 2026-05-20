use std::collections::HashMap;
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RateLimitState {
    pub reset_at: f64,
    pub recorded_at: f64,
    pub reset_seconds: f64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BucketState {
    pub limit: Option<i64>,
    pub remaining: Option<i64>,
    pub reset_seconds: Option<f64>,
    pub remaining_seconds_now: Option<f64>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RateLimitTrackerState {
    pub requests_min: Option<BucketState>,
    pub requests_hour: Option<BucketState>,
    pub tokens_min: Option<BucketState>,
    pub tokens_hour: Option<BucketState>,
}

pub struct RateLimitGuard {
    pub state_file_path: PathBuf,
}

fn get_now_secs() -> f64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

impl RateLimitGuard {
    pub const MIN_RESET_FOR_BREAKER_SECONDS: f64 = 60.0;

    pub fn new(state_file_path: Option<PathBuf>) -> Self {
        let path = state_file_path.unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
            let mut p = PathBuf::from(home);
            p.push(".rate_limits");
            p.push("default.json");
            p
        });
        Self { state_file_path: path }
    }

    pub fn get_remaining_cooldown(&self) -> Option<f64> {
        if !self.state_file_path.exists() {
            return None;
        }
        let raw = std::fs::read_to_string(&self.state_file_path).ok()?;
        let state: RateLimitState = serde_json::from_str(&raw).ok()?;
        let now = get_now_secs();
        let remaining = state.reset_at - now;
        if remaining > 0.0 {
            return Some(remaining);
        }
        let _ = std::fs::remove_file(&self.state_file_path);
        None
    }

    pub fn record_limit(
        &self,
        headers: Option<&HashMap<String, String>>,
        error_context: Option<&serde_json::Value>,
        default_cooldown_seconds: Option<f64>,
    ) {
        let now = get_now_secs();
        let mut reset_at = None;

        if let Some(header_sec) = self.parse_reset_seconds(headers) {
            reset_at = Some(now + header_sec);
        }

        if reset_at.is_none() {
            if let Some(ctx) = error_context {
                if let Some(ctx_reset) = ctx.get("reset_at").and_then(|v| v.as_f64()) {
                    if ctx_reset > now {
                        reset_at = Some(ctx_reset);
                    }
                }
            }
        }

        let reset_at_val = reset_at.unwrap_or_else(|| {
            now + default_cooldown_seconds.unwrap_or(300.0)
        });

        let state = RateLimitState {
            reset_at: reset_at_val,
            recorded_at: now,
            reset_seconds: reset_at_val - now,
        };

        if let Some(parent) = self.state_file_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }

        let random_suffix: String = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
            .to_string();
        let tmp_path = self.state_file_path.with_extension(format!("tmp{}", random_suffix));

        if let Ok(serialized) = serde_json::to_string(&state) {
            if std::fs::write(&tmp_path, serialized).is_ok() {
                let _ = std::fs::rename(&tmp_path, &self.state_file_path);
            }
        }
    }

    pub fn clear(&self) {
        if self.state_file_path.exists() {
            let _ = std::fs::remove_file(&self.state_file_path);
        }
    }

    pub fn is_genuine_limit(
        &self,
        headers: Option<&HashMap<String, String>>,
        last_known_state: Option<&RateLimitTrackerState>,
    ) -> bool {
        let buckets = self.parse_buckets_from_headers(headers);
        if self.has_exhausted_bucket(&buckets) {
            return true;
        }
        if let Some(state) = last_known_state {
            if self.has_exhausted_bucket_in_state(state) {
                return true;
            }
        }
        false
    }

    fn parse_reset_seconds(&self, headers: Option<&HashMap<String, String>>) -> Option<f64> {
        let hdrs = headers?;
        let keys = [
            "x-ratelimit-reset-requests-1h",
            "x-ratelimit-reset-requests",
            "retry-after",
        ];
        for key in &keys {
            for (k, v) in hdrs {
                if k.to_ascii_lowercase() == *key {
                    if let Ok(parsed) = v.parse::<f64>() {
                        if parsed > 0.0 {
                            return Some(parsed);
                        }
                    }
                }
            }
        }
        None
    }

    fn parse_buckets_from_headers(
        &self,
        headers: Option<&HashMap<String, String>>,
    ) -> HashMap<String, (Option<i64>, Option<f64>)> {
        let mut result = HashMap::new();
        let hdrs = match headers {
            None => return result,
            Some(h) => h,
        };

        let tags = ["requests", "requests-1h", "tokens", "tokens-1h"];
        for tag in &tags {
            let rem_key = format!("x-ratelimit-remaining-{}", tag);
            let res_key = format!("x-ratelimit-reset-{}", tag);

            let mut remaining = None;
            let mut reset = None;

            for (k, v) in hdrs {
                let k_lower = k.to_ascii_lowercase();
                if k_lower == rem_key {
                    remaining = v.parse::<i64>().ok();
                } else if k_lower == res_key {
                    reset = v.parse::<f64>().ok();
                }
            }

            if remaining.is_some() || reset.is_some() {
                result.insert(tag.to_string(), (remaining, reset));
            }
        }
        result
    }

    fn has_exhausted_bucket(&self, buckets: &HashMap<String, (Option<i64>, Option<f64>)>) -> bool {
        for (remaining, reset) in buckets.values() {
            if let Some(rem) = remaining {
                if *rem > 0 {
                    continue;
                }
            }
            if let Some(res) = reset {
                if *res >= Self::MIN_RESET_FOR_BREAKER_SECONDS {
                    return true;
                }
            }
        }
        false
    }

    fn has_exhausted_bucket_in_state(&self, state: &RateLimitTrackerState) -> bool {
        let buckets = [
            &state.requests_min,
            &state.requests_hour,
            &state.tokens_min,
            &state.tokens_hour,
        ];
        for bucket in buckets.iter().copied().flatten() {
            let limit = bucket.limit.unwrap_or(0);
            let remaining = bucket.remaining.unwrap_or(0);
            let reset = bucket.remaining_seconds_now
                .or(bucket.reset_seconds)
                .unwrap_or(0.0);

            if limit <= 0 {
                continue;
            }
            if remaining > 0 {
                continue;
            }
            if reset >= Self::MIN_RESET_FOR_BREAKER_SECONDS {
                return true;
            }
        }
        false
    }
}

pub fn format_remaining(seconds: f64) -> String {
    let s = seconds.max(0.0).floor() as u64;
    if s < 60 {
        format!("{}s", s)
    } else if s < 3600 {
        let m = s / 60;
        let sec = s % 60;
        if sec > 0 {
            format!("{}m {}s", m, sec)
        } else {
            format!("{}m", m)
        }
    } else {
        let h = s / 3600;
        let remainder = s % 3600;
        let m = remainder / 60;
        if m > 0 {
            format!("{}h {}m", h, m)
        } else {
            format!("{}h", h)
        }
    }
}
