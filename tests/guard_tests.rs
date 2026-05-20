use rate_limit_guard::{
    format_remaining, BucketState, RateLimitGuard, RateLimitTrackerState,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::thread;

#[test]
fn test_format_remaining() {
    assert_eq!(format_remaining(45.0), "45s");
    assert_eq!(format_remaining(120.0), "2m");
    assert_eq!(format_remaining(125.0), "2m 5s");
    assert_eq!(format_remaining(3600.0), "1h");
    assert_eq!(format_remaining(3665.0), "1h 1m");
}

#[test]
fn test_rate_limit_state_storage() {
    let dir = std::env::temp_dir();
    let mut path = dir.clone();
    path.push("test_rate_limit_guard.json");

    let guard = RateLimitGuard::new(Some(path.clone()));
    guard.clear();

    assert_eq!(guard.get_remaining_cooldown(), None);

    // Record limit
    guard.record_limit(None, None, Some(10.0));
    let remaining = guard.get_remaining_cooldown();
    assert!(remaining.is_some());
    assert!(remaining.unwrap() > 0.0);
    assert!(remaining.unwrap() <= 10.0);

    // Clear limit
    guard.clear();
    assert_eq!(guard.get_remaining_cooldown(), None);

    // Clean up
    if path.exists() {
        let _ = std::fs::remove_file(&path);
    }
}

#[test]
fn test_genuine_limit_detection() {
    let guard = RateLimitGuard::new(None);
    let mut headers = HashMap::new();

    // 1. Transient jitter (low reset time)
    headers.insert("x-ratelimit-remaining-requests".to_string(), "0".to_string());
    headers.insert("x-ratelimit-reset-requests".to_string(), "15.0".to_string()); // < 60s
    assert!(!guard.is_genuine_limit(Some(&headers), None));

    // 2. Genuine limit (high reset time)
    headers.insert("x-ratelimit-reset-requests".to_string(), "65.0".to_string()); // >= 60s
    assert!(guard.is_genuine_limit(Some(&headers), None));

    // 3. Genuine limit from last known state
    let mut headers_ok = HashMap::new();
    headers_ok.insert("x-ratelimit-remaining-requests".to_string(), "10".to_string());
    headers_ok.insert("x-ratelimit-reset-requests".to_string(), "0.0".to_string());

    let state = RateLimitTrackerState {
        requests_min: Some(BucketState {
            limit: Some(100),
            remaining: Some(0),
            reset_seconds: Some(90.0),
            remaining_seconds_now: Some(90.0),
        }),
        requests_hour: None,
        tokens_min: None,
        tokens_hour: None,
    };
    assert!(guard.is_genuine_limit(Some(&headers_ok), Some(&state)));
}

#[test]
fn test_concurrency_resilience() {
    let dir = std::env::temp_dir();
    let mut path = dir.clone();
    path.push("test_rate_limit_concurrency.json");

    let guard = Arc::new(RateLimitGuard::new(Some(path.clone())));
    guard.clear();

    let mut handles = vec![];
    for _ in 0..10 {
        let g = Arc::clone(&guard);
        handles.push(thread::spawn(move || {
            for _ in 0..50 {
                g.record_limit(None, None, Some(60.0));
                let _ = g.get_remaining_cooldown();
            }
        }));
    }

    for h in handles {
        h.join().unwrap();
    }

    let cooldown = guard.get_remaining_cooldown();
    assert!(cooldown.is_some());
    assert!(cooldown.unwrap() > 0.0);

    guard.clear();
    if path.exists() {
        let _ = std::fs::remove_file(&path);
    }
}

#[test]
fn test_corruption_resilience() {
    let dir = std::env::temp_dir();
    let mut path = dir.clone();
    path.push("test_rate_limit_corrupt.json");

    let guard = RateLimitGuard::new(Some(path.clone()));
    guard.clear();

    // Write a corrupted/invalid JSON structure to file
    std::fs::write(&path, "{ invalid json: true }").unwrap();

    // Should return None safely and clean/ignore it, instead of crashing
    assert_eq!(guard.get_remaining_cooldown(), None);

    // Recording a limit should work fine even if it was corrupted
    guard.record_limit(None, None, Some(30.0));
    assert!(guard.get_remaining_cooldown().is_some());

    guard.clear();
    if path.exists() {
        let _ = std::fs::remove_file(&path);
    }
}
