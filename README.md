# rate-limit-guard

[![Crates.io](https://img.shields.io/crates/v/rate-limit-guard.svg)](https://crates.io/crates/rate-limit-guard)
[![docs.rs](https://docs.rs/rate-limit-guard/badge.svg)](https://docs.rs/rate-limit-guard)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

Cross-session rate limit guard for LLM providers. Persists per-bucket state to disk so multiple
processes share the same cooldown view, and exposes a small circuit-breaker API on top of
provider-reported rate-limit buckets (requests/min, requests/hour, tokens/min, tokens/hour).

Useful when running parallel agents or distributed workers against the same API key.

## Installation

```sh
cargo add rate-limit-guard
```

## Usage

```rust
use rate-limit-guard::{format_remaining, RateLimitGuard};

let guard = RateLimitGuard::new(None); // default state path under temp dir

// After a 429 / Retry-After response:
guard.record_limit(None, None, Some(30.0));

if let Some(secs) = guard.get_remaining_cooldown() {
    println!("Backing off for {}", format_remaining(secs));
}
```

`format_remaining` formats seconds as `"45s"`, `"2m 5s"`, `"1h 1m"`, etc.

## License

Licensed under the Apache License, Version 2.0. See [LICENSE](LICENSE) for details.
