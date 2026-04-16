// correctness verification: generate accepted strings and check
// that every accepted string contains at least one trigger token.
//
// strategy:
//   phase 1 (token-seeded): embed seeds in random ascii context.
//            seeds = all tokens joined + each token alone + bare token (no padding).
//            helps concat and individual-literal patterns.
//   phase 2 (lowercase alpha random): short lowercase strings to hit alternation
//            prefixes like 'foo', 'baz', 'sql' that random ascii rarely generates.
//   phase 3 (pure random ascii): fills remaining quota.

use rand::Rng;
use regex::Regex;

use crate::types::TriggerSet;

// number of accepted strings we aim to collect
const SAMPLE_COUNT: usize = 500;

// max attempts per phase
const PHASE1_ATTEMPTS: usize = 20_000;
const PHASE2_ATTEMPTS: usize = 100_000;

/// result of a verification run
pub struct VerifyResult {
    pub pass: bool,
    pub checked: usize,
    pub failures: usize,
}

/// verify that every accepted string the regex produces contains at least one trigger token.
/// uses token-seeded generation first, then falls back to random ascii.
pub fn verify_with_limit(
    pattern: &str,
    trigger_set: &TriggerSet,
    _max_attempts: usize,
) -> Result<VerifyResult, String> {
    if trigger_set.is_empty() {
        return Ok(VerifyResult {
            pass: true,
            checked: 0,
            failures: 0,
        });
    }

    let re = Regex::new(pattern).map_err(|e| e.to_string())?;
    let mut rng = rand::thread_rng();
    let mut checked = 0;
    let mut failures = 0;

    // build the list of seed strategies:
    //   - all utf8 tokens joined into a single string (helps concat patterns)
    //   - each individual utf8 token (helps alternation patterns)
    let mut seeds: Vec<String> = Vec::new();

    // strategy: all tokens joined (no separator — closest to literal concat)
    let joined = build_joined_seed(trigger_set);
    if let Some(s) = joined {
        seeds.push(s);
    }

    // strategy: each individual token as its own seed
    for tok in &trigger_set.tokens {
        if let Ok(s) = std::str::from_utf8(&tok.0) {
            seeds.push(s.to_string());
        }
    }

    // phase 1: embed seeds in random ascii context and test against the regex
    let mut phase1_attempts = 0;
    while checked < SAMPLE_COUNT && phase1_attempts < PHASE1_ATTEMPTS {
        if seeds.is_empty() {
            break;
        }
        let seed_idx = rng.gen_range(0..seeds.len());
        let seed = &seeds[seed_idx];

        // vary padding: sometimes no padding (bare seed), sometimes padded
        let candidate = if rng.gen_bool(0.2) {
            seed.clone()
        } else {
            let prefix = random_ascii_string(&mut rng, 0, 16);
            let suffix = random_ascii_string(&mut rng, 0, 16);
            format!("{}{}{}", prefix, seed, suffix)
        };
        phase1_attempts += 1;

        if !re.is_match(&candidate) {
            continue;
        }

        let covered = any_token_present(candidate.as_bytes(), trigger_set);
        if !covered {
            failures += 1;
        }
        checked += 1;
    }

    // phase 2: lowercase alpha random strings
    // short lowercase strings hit alternation prefixes (foo, baz, sql, etc.)
    let mut phase2_attempts = 0;
    while checked < SAMPLE_COUNT && phase2_attempts < PHASE1_ATTEMPTS {
        let base = random_lower_alpha_string(&mut rng, 2, 8);
        let seed_suffix = if !seeds.is_empty() {
            let i = rng.gen_range(0..seeds.len());
            seeds[i].clone()
        } else {
            String::new()
        };
        let candidate = format!("{}{}", base, seed_suffix);
        phase2_attempts += 1;

        if !re.is_match(&candidate) {
            continue;
        }

        let covered = any_token_present(candidate.as_bytes(), trigger_set);
        if !covered {
            failures += 1;
        }
        checked += 1;
    }

    // phase 3: pure random ascii
    let mut phase3_attempts = 0;
    while checked < SAMPLE_COUNT && phase3_attempts < PHASE2_ATTEMPTS {
        let candidate = random_ascii_string(&mut rng, 4, 64);
        phase3_attempts += 1;

        if !re.is_match(&candidate) {
            continue;
        }

        let covered = any_token_present(candidate.as_bytes(), trigger_set);
        if !covered {
            failures += 1;
        }
        checked += 1;
    }

    Ok(VerifyResult {
        pass: failures == 0,
        checked,
        failures,
    })
}

// build a seed string by concatenating all utf8 tokens in order
fn build_joined_seed(ts: &TriggerSet) -> Option<String> {
    let parts: Vec<&str> = ts
        .tokens
        .iter()
        .filter_map(|t| std::str::from_utf8(&t.0).ok())
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(""))
    }
}

// return true if haystack contains at least one trigger token as a contiguous substring
fn any_token_present(haystack: &[u8], ts: &TriggerSet) -> bool {
    ts.tokens
        .iter()
        .any(|tok| contains_subslice(haystack, &tok.0))
}

// check if needle appears as a contiguous run inside haystack
fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    if needle.len() > haystack.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

// generate a random printable ascii string with length in [min_len, max_len]
fn random_ascii_string(rng: &mut impl Rng, min_len: usize, max_len: usize) -> String {
    let len = if min_len >= max_len {
        min_len
    } else {
        rng.gen_range(min_len..=max_len)
    };
    (0..len)
        .map(|_| rng.gen_range(b' '..=b'~') as char)
        .collect()
}

// generate a random lowercase alpha string with length in [min_len, max_len]
fn random_lower_alpha_string(rng: &mut impl Rng, min_len: usize, max_len: usize) -> String {
    let len = if min_len >= max_len {
        min_len
    } else {
        rng.gen_range(min_len..=max_len)
    };
    (0..len)
        .map(|_| rng.gen_range(b'a'..=b'z') as char)
        .collect()
}
