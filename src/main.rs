// trigex: extract minimal trigger tokens from regexes for nids pre-filters

mod extractor;
mod types;
mod verify;

use std::fs;
use std::io::{self, BufRead};

use clap::Parser;

use extractor::extract_from_pattern;
use types::TriggerSet;
use verify::verify_with_limit;

#[derive(Parser, Debug)]
#[command(
    name = "trigex",
    version = "0.1.0",
    about = "extract minimal trigger tokens from regexes for nids pre-filters"
)]
struct Cli {
    /// the regex pattern to extract tokens from
    #[arg(conflicts_with = "batch")]
    pattern: Option<String>,

    /// process a file of regexes (one per line) and print a summary table
    #[arg(long, value_name = "file")]
    batch: Option<String>,

    /// discard tokens shorter than n bytes (default: 1)
    #[arg(long, value_name = "n", default_value_t = 1)]
    min_len: usize,

    /// cap token count per regex (default: unlimited, 0 = unlimited)
    #[arg(long, value_name = "n", default_value_t = 0)]
    max_tokens: usize,

    /// verify correctness: generate 500 accepted strings and assert token coverage
    #[arg(long)]
    verify: bool,
}

fn main() {
    let cli = Cli::parse();

    if let Some(file) = &cli.batch {
        run_batch(file, cli.min_len, cli.max_tokens, cli.verify);
    } else if let Some(pattern) = &cli.pattern {
        run_single(pattern, cli.min_len, cli.max_tokens, cli.verify);
    } else {
        eprintln!("error: provide a pattern or --batch <file>");
        std::process::exit(1);
    }
}

// process a single regex pattern
fn run_single(pattern: &str, min_len: usize, max_tokens: usize, do_verify: bool) {
    match extract_from_pattern(pattern) {
        Err(e) => {
            eprintln!("parse error: {}", e);
            std::process::exit(1);
        }
        Ok(mut ts) => {
            apply_filters(&mut ts, min_len, max_tokens);

            if ts.is_empty() {
                println!("no trigger tokens extractable -- automaton must always be evaluated");
                return;
            }

            println!("trigger tokens ({}):", ts.tokens.len());
            for tok in &ts.tokens {
                println!("  {}", tok);
            }

            if do_verify {
                print_verify_result(pattern, &ts);
            }
        }
    }
}

// process a batch file of regex patterns and print a markdown table
fn run_batch(path: &str, min_len: usize, max_tokens: usize, do_verify: bool) {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("error opening {}: {}", path, e);
            std::process::exit(1);
        }
    };

    let lines: Vec<String> = io::BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();

    // table header
    if do_verify {
        println!("| pattern | tokens | min len | filterable | verify |");
        println!("|---------|--------|---------|------------|--------|");
    } else {
        println!("| pattern | tokens | min len | filterable |");
        println!("|---------|--------|---------|------------|");
    }

    for line in &lines {
        let pattern = line.as_str();
        let display_pattern = truncate(pattern, 40);

        match extract_from_pattern(pattern) {
            Err(e) => {
                if do_verify {
                    println!("| `{}` | parse error: {} | - | - | - |", display_pattern, e);
                } else {
                    println!("| `{}` | parse error: {} | - | - |", display_pattern, e);
                }
            }
            Ok(mut ts) => {
                apply_filters(&mut ts, min_len, max_tokens);

                let filterable = if ts.is_empty() { "no" } else { "yes" };
                let token_count = ts.tokens.len();
                let min_tok_len = ts
                    .tokens
                    .iter()
                    .map(|t| t.len())
                    .min()
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "-".to_string());

                let token_list = if ts.tokens.is_empty() {
                    "-".to_string()
                } else {
                    ts.tokens
                        .iter()
                        .map(|t| t.display())
                        .collect::<Vec<_>>()
                        .join(", ")
                };

                if do_verify {
                    let verify_col = if ts.is_empty() {
                        "n/a".to_string()
                    } else {
                        match verify_with_limit(pattern, &ts, 100_000) {
                            Ok(r) => {
                                if r.checked == 0 {
                                    "n/a (no matches)".to_string()
                                } else if r.pass {
                                    format!("pass ({} checked)", r.checked)
                                } else {
                                    format!("fail ({}/{} failed)", r.failures, r.checked)
                                }
                            }
                            Err(e) => format!("error: {}", e),
                        }
                    };

                    println!(
                        "| `{}` | {} `{}` | {} | {} | {} |",
                        display_pattern,
                        token_count,
                        token_list,
                        min_tok_len,
                        filterable,
                        verify_col
                    );
                } else {
                    println!(
                        "| `{}` | {} `{}` | {} | {} |",
                        display_pattern, token_count, token_list, min_tok_len, filterable
                    );
                }
            }
        }
    }
}

// apply min_len and max_tokens filters to a trigger set
fn apply_filters(ts: &mut TriggerSet, min_len: usize, max_tokens: usize) {
    if min_len > 1 {
        ts.filter_min_len(min_len);
    }
    if max_tokens > 0 {
        ts.cap_tokens(max_tokens);
    }
}

// pretty-print verification result for a single pattern
fn print_verify_result(pattern: &str, ts: &TriggerSet) {
    match verify_with_limit(pattern, ts, 100_000) {
        Err(e) => eprintln!("verify error: {}", e),
        Ok(r) => {
            if r.checked == 0 {
                println!("verify: n/a (could not generate accepted strings)");
            } else if r.pass {
                println!("verify: pass ({} accepted strings checked)", r.checked);
            } else {
                println!(
                    "verify: fail ({}/{} accepted strings not covered by any token)",
                    r.failures, r.checked
                );
            }
        }
    }
}

// truncate a string to max_len, appending "..." if truncated
fn truncate(s: &str, max_len: usize) -> String {
    if s.len() <= max_len {
        s.to_string()
    } else {
        format!("{}...", &s[..max_len])
    }
}
