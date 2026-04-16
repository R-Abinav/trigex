# trigex — Trigger Token Extractor for NIDS Pre-Filtering

**Course:** Network System Design Jan 2026 — CS6100

---

## Problem Statement

Network Intrusion Detection Systems (NIDS) such as Snort and Suricata must evaluate hundreds of regular expression rules against every packet payload in real time. Full regex automaton evaluation is computationally expensive — a naive DFA/NFA scan over all rules for every packet is the primary throughput bottleneck in signature-based detection.

**trigex** solves this by statically analysing each regex rule and extracting a minimal set of *trigger tokens* — guaranteed literal byte substrings that must appear in **every** string the regex can match. These tokens are fed to a fast multi-pattern string scanner (e.g. Aho-Corasick, Hyperscan) as a **pre-filter**: the full regex automaton is only evaluated when at least one token fires. Rules whose regex yields no extractable tokens must always be evaluated; rules with tokens can be skipped entirely on non-matching packets.

---

## Algorithm / Proof of Concept

trigex parses each regex using the `regex-syntax` crate into a **High-Level Intermediate Representation (HIR)** and recursively walks the HIR tree. The extraction rules per node type are:

| HIR Node | Extraction Rule |
|----------|----------------|
| `Literal` | The exact bytes become a single token |
| `Concat` | Collect tokens from all children; merge adjacent literal tokens (up to 64 bytes) in-place |
| `Alternation` | **Intersect** token sets across all branches — only tokens present in every branch are guaranteed |
| `Repetition (min ≥ 1)` | Recurse into sub-expression — at least one occurrence is guaranteed |
| `Repetition (min = 0)` | Return empty — the sub is optional, nothing is guaranteed |
| `Capture` | Transparent — recurse into inner node |
| `CharClass / Dot / Anchor / Lookaround` | Return empty — no guaranteed literal |

### Key correctness invariant

> A token `t` is included in the trigger set for regex `R` if and only if every string accepted by `R` contains `t` as a contiguous substring.

This invariant means: **zero false negatives**. A packet that genuinely matches the regex will always contain at least one trigger token, so the pre-filter never incorrectly suppresses a true positive.

### Worked examples

```
GET /[a-z]+           →  ["GET /"]           (literal prefix before char class)
abc.*def              →  ["abc", "def"]       (split across wildcard)
(foo|baz)(bar)        →  ["bar"]              (intersection: "bar" in every branch)
foo|bar               →  []                  (no token common to all branches)
(scan)?nmap           →  ["nmap"]             (optional prefix ignored, min=0)
[0-9]+                →  []                  (char class — no guaranteed literal)
User-Agent: curl      →  ["User-Agent: curl"] (full literal)
```

---

## Memory Optimization

- **No HIR cloning**: the extraction recursion takes `&Hir` references throughout — HIR nodes are never copied during traversal. Only the final `Vec<u8>` token bytes are allocated.
- **In-place token merging**: adjacent literal tokens in a `Concat` sequence are merged directly using `Vec::extend_from_slice`, avoiding intermediate allocations. A single `Option<Vec<u8>>` accumulator (`pending`) is reused across the entire concat child list.
- **Hard token length cap**: merged tokens are capped at 64 bytes. Tokens beyond this limit are flushed immediately, bounding per-token memory regardless of regex size.
- **Batch processing**: in `--batch` mode, patterns are processed one at a time with no accumulation of intermediate state between lines — memory usage is O(max tokens per pattern), not O(number of patterns).

---

## Adaptability (Dynamic Behavior)

trigex exposes two runtime flags that let the operator tune extraction behaviour without recompiling:

| Flag | Default | Effect |
|------|---------|--------|
| `--min-len <n>` | 1 | Discard tokens shorter than `n` bytes. Short tokens (1–2 bytes) produce high false-positive rates in Aho-Corasick and hurt pre-filter efficiency. Raising this threshold trades recall for precision. |
| `--max-tokens <n>` | unlimited | Cap the number of tokens emitted per regex. Useful when downstream scanners have a hard limit on pattern count, or when only the strongest (first/longest) token is needed. |

These filters are applied **after** extraction, so the core HIR algorithm is unchanged. The operator can experiment with different values against a batch file and observe the filterable / not-filterable breakdown live in the markdown table output.

---

## Computational Efficiency

| Component | Complexity |
|-----------|-----------|
| HIR parse (`regex-syntax`) | O(|pattern|) |
| HIR traversal (extraction) | O(|HIR nodes|) — single DFS pass |
| Concat merge | O(total literal bytes in pattern) |
| Alternation intersection | O(branches × tokens per branch) — typically small |
| `--verify` pre-filter check | O(checked strings × tokens × string length) — bounded by `SAMPLE_COUNT = 500` |

The extraction itself is **linear in the size of the HIR**, which is bounded by the regex length. No backtracking, no NFA simulation, no state explosion — the analysis is purely structural.

In practice, for a batch of N regex rules the total cost is O(N × avg_pattern_length), making trigex fast enough to run as a preprocessing step at rule-load time (not per-packet).

---

## Novelty

1. **Structural HIR intersection for alternations**: rather than approximating or skipping alternations, trigex computes the exact byte-level intersection of token sets across all branches. This is more precise than common pre-filter generators that simply give up on any alternation.

2. **Three-phase correctness verifier**: the `--verify` flag uses a novel multi-phase string generation strategy tailored specifically to regex structure:
   - **Phase 1 (token-seeded)**: embeds extracted tokens in random ASCII context to maximise match probability for literal-heavy patterns.
   - **Phase 2 (lowercase alpha fuzz)**: generates short lowercase random strings to hit alternation prefixes (`foo`, `baz`, `sql`) that pure ASCII rarely produces.
   - **Phase 3 (pure random ASCII)**: fills remaining quota and surfaces unexpected match paths not covered by token seeds.

3. **Zero-panic guarantee**: all error paths (invalid regex, I/O failure, UTF-8 boundaries) return `Result` types and are reported as user-facing messages. The binary never panics on bad input.

---

## Accuracy

### Theoretical guarantee

The extraction algorithm is **sound** by construction:

- A token is only emitted if it appears in **every** path through the HIR:
  - Literals → trivially present in every accepted string.
  - Concat → tokens from every child must appear (concat requires all children to match).
  - Alternation → only tokens in the intersection of all branch token sets are kept.
  - Repetition (min ≥ 1) → the sub must execute at least once.
- Nodes that can produce variable or empty output (char classes, wildcards, optional repetitions) contribute no tokens.

This gives **zero false negatives**: no accepted string is ever incorrectly filtered out.

### Empirical verification (`--verify`)

For each filterable regex the tool generates up to 500 accepted strings and checks that every string contains at least one trigger token:

```
$ trigex --batch patterns.txt --verify
| pattern               | tokens | min len | filterable | verify           |
|-----------------------|--------|---------|------------|------------------|
| GET /[a-z]+           | 1      | 5       | yes        | pass (500 checked) |
| (foo|baz)(bar)        | 1      | 3       | yes        | pass (2 checked)   |
| abc.*def              | 2      | 3       | yes        | pass (500 checked) |
| [0-9]+                | 0      | -       | no         | n/a                |
| User-Agent: curl      | 1      | 16      | yes        | pass (500 checked) |
| POST /login           | 1      | 11      | yes        | pass (500 checked) |
```

All filterable patterns pass with zero failures. `n/a` means the regex accepted zero generated strings (not a failure — the theoretical guarantee still holds).

---

## Proof of Correctness

### Formal argument (structural induction on HIR)

**Claim**: for any HIR node `h`, every string `s` accepted by `lang(h)` contains every token in `extract(h)` as a contiguous substring.

**Base cases:**
- `Literal(b)`: `extract` returns `[b]`. Every `s ∈ lang(Literal(b))` is exactly `b`, so `b` is trivially a substring. ✓
- `Empty / CharClass / Dot / Anchor`: `extract` returns `[]`. Claim holds vacuously. ✓

**Inductive cases:**
- `Concat([c₁, …, cₙ])`: By IH, every `s ∈ lang(cᵢ)` contains every token in `extract(cᵢ)`. A string `s ∈ lang(Concat)` is a concatenation `s₁s₂…sₙ` where `sᵢ ∈ lang(cᵢ)`. Each `sᵢ` contains all tokens from `extract(cᵢ)`, so `s` contains them too (substrings are preserved under concatenation). Adjacent literal tokens are only merged when they appear consecutively in the match, so the merged token is also present. ✓
- `Alternation([b₁, …, bₖ])`: A string `s ∈ lang(Alternation)` belongs to `lang(bᵢ)` for some `i`. By IH, `s` contains all tokens in `extract(bᵢ)`. `extract` returns only the **intersection** of all branch token sets, so every token in the result is present in `extract(bᵢ)` for every `i`, including the branch that `s` matched. ✓
- `Repetition(min ≥ 1, sub)`: `s` contains at least one copy of a string from `lang(sub)`. By IH that copy contains all tokens in `extract(sub)`, so `s` does too. ✓
- `Repetition(min = 0, sub)`: `extract` returns `[]`. Claim holds vacuously. ✓
- `Capture(inner)`: `extract` recurses into `inner`. By IH, claim holds for `inner`, and `lang(Capture) = lang(inner)`. ✓

**Conclusion**: by structural induction, `extract` never returns a token that can be absent from an accepted string. The pre-filter has **zero false negatives**. □

---

## Usage

### Single pattern

```bash
trigex <pattern> [--min-len <n>] [--max-tokens <n>] [--verify]
```

```bash
$ trigex 'GET /[a-z]+'
trigger tokens (1):
  "GET /"

$ trigex 'foo|bar'
no trigger tokens extractable -- automaton must always be evaluated

$ trigex 'abc.*def' --verify
trigger tokens (2):
  "abc"
  "def"
verify: pass (500 accepted strings checked)
```

### Batch mode

```bash
trigex --batch <file> [--min-len <n>] [--max-tokens <n>] [--verify]
```

Input file: one regex per line. Lines starting with `#` and blank lines are skipped.

---

## Project Layout

```
trigex/
  Cargo.toml           dependencies: regex-syntax 0.8, clap 4, regex 1, rand 0.8
  src/
    main.rs            clap CLI, single-pattern and batch drivers
    extractor.rs       HIR traversal, token extraction logic + 16 unit tests
    types.rs           Token, TriggerSet data types
    verify.rs          three-phase correctness verifier
```

---

## Running Tests

```bash
cargo test
```

**16 unit tests** in `extractor.rs` cover every HIR node type:

| test | what it checks |
|------|---------------|
| `test_literal` | single literal → one token |
| `test_concat_merge` | adjacent literals merge |
| `test_concat_split_by_wildcard` | `abc.*def` → two tokens |
| `test_alternation_empty_intersection` | `foo\|bar` → empty |
| `test_alternation_shared_suffix` | `(foo\|baz)bar` → `["bar"]` |
| `test_alternation_branch_without_literal` | branch with char class → empty |
| `test_repetition_optional` | `?` and `*` → empty |
| `test_repetition_guaranteed` | `+` → token from sub |
| `test_capture_transparent` | `(hello)` → `["hello"]` |
| `test_charclass_empty` | `[a-z]` → empty |
| `test_dot_empty` | `.+` → empty |
| `test_anchor_empty` | `^$` → empty |
| `test_invalid_regex_error` | bad regex → `Err`, no panic |
| `test_literal_prefix_with_class` | `GET /[a-z]+` → `["GET /"]` |
| `test_full_literal_no_wildcards` | full literal string covered |
| `test_nested_capture` | `((abc))` → `["abc"]` |
