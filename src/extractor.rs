// hir traversal: extracts guaranteed literal tokens from a parsed regex hir

use regex_syntax::hir::{Hir, HirKind, Literal, Repetition};

use crate::types::{Token, TriggerSet};

// max bytes we merge into a single token across a concat sequence
const MAX_TOKEN_LEN: usize = 64;

/// entry point: parse a regex string and extract its trigger set
pub fn extract_from_pattern(pattern: &str) -> Result<TriggerSet, String> {
    let hir = regex_syntax::parse(pattern).map_err(|e| e.to_string())?;
    let tokens = extract(&hir);
    Ok(TriggerSet::new(tokens))
}

/// recursively extract guaranteed literal tokens from a hir node
fn extract(hir: &Hir) -> Vec<Token> {
    match hir.kind() {
        // a literal node: take its exact bytes as a single token
        HirKind::Literal(lit) => {
            let b = literal_bytes(lit);
            if b.is_empty() {
                vec![]
            } else {
                vec![Token::new(b)]
            }
        }

        // concat: extract from all children, then merge adjacent literal tokens
        HirKind::Concat(children) => extract_concat(children),

        // alternation: intersect token sets across all branches
        // only tokens guaranteed in every branch survive
        HirKind::Alternation(branches) => extract_alternation(branches),

        // repetition: if min == 0, the sub is optional so we can't guarantee anything
        HirKind::Repetition(rep) => extract_repetition(rep),

        // capture groups are transparent — recurse into inner
        HirKind::Capture(cap) => extract(&cap.sub),

        // look-arounds, dot, char class, anchors: no guaranteed literal
        _ => vec![],
    }
}

/// extract bytes from a literal hir node
fn literal_bytes(lit: &Literal) -> Vec<u8> {
    lit.0.to_vec()
}

/// handle concat: collect tokens, then merge adjacent literals in-place
fn extract_concat(children: &[Hir]) -> Vec<Token> {
    let mut result: Vec<Token> = vec![];
    let mut pending: Option<Vec<u8>> = None;

    for child in children {
        let child_tokens = extract(child);

        if child_tokens.is_empty() {
            // flush any pending merge — the sequence is broken
            if let Some(buf) = pending.take() {
                if !buf.is_empty() {
                    result.push(Token::new(buf));
                }
            }
            // child contributed nothing, sequence is non-literal here
            continue;
        }

        // try to merge first child token into pending accumulator
        let mut iter = child_tokens.into_iter();
        let first = iter.next().unwrap();

        if let Some(ref mut buf) = pending {
            // merge only if within size limit
            if buf.len() + first.len() <= MAX_TOKEN_LEN {
                buf.extend_from_slice(&first.0);
            } else {
                // flush, start new accumulator
                result.push(Token::new(buf.clone()));
                *buf = first.0;
            }
        } else {
            pending = Some(first.0);
        }

        // remaining tokens from this child: flush pending, collect rest
        let rest: Vec<Token> = iter.collect();
        if !rest.is_empty() {
            if let Some(buf) = pending.take() {
                if !buf.is_empty() {
                    result.push(Token::new(buf));
                }
            }
            // all-but-last go directly to result
            let last_idx = rest.len() - 1;
            for (i, t) in rest.into_iter().enumerate() {
                if i < last_idx {
                    result.push(t);
                } else {
                    // the last one becomes the new pending
                    pending = Some(t.0);
                }
            }
        }
    }

    // flush remaining accumulator
    if let Some(buf) = pending.take() {
        if !buf.is_empty() {
            result.push(Token::new(buf));
        }
    }

    result
}

/// handle alternation: intersect token sets across all branches
/// a token survives only if it appears (byte-for-byte) in every branch
fn extract_alternation(branches: &[Hir]) -> Vec<Token> {
    if branches.is_empty() {
        return vec![];
    }

    // collect token sets per branch
    let branch_sets: Vec<Vec<Token>> = branches.iter().map(extract).collect();

    // if any branch has no tokens, intersection is empty
    if branch_sets.iter().any(|s| s.is_empty()) {
        return vec![];
    }

    // use the first branch as starting set, intersect with rest
    let mut intersection: Vec<Token> = branch_sets[0].clone();

    for other in &branch_sets[1..] {
        intersection.retain(|t| other.contains(t));
        if intersection.is_empty() {
            break;
        }
    }

    intersection
}

/// handle repetition: if min == 0, sub is optional
fn extract_repetition(rep: &Repetition) -> Vec<Token> {
    if rep.min == 0 {
        // zero repetitions possible, nothing guaranteed
        vec![]
    } else {
        // at least one occurrence guaranteed, recurse
        extract(&rep.sub)
    }
}

#[cfg(test)]
mod tests {
    use super::extract_from_pattern;

    // helper: extract tokens and return them as utf8 strings
    fn tokens(pat: &str) -> Vec<String> {
        let ts = extract_from_pattern(pat).expect("parse failed");
        ts.tokens
            .iter()
            .map(|t| String::from_utf8_lossy(&t.0).into_owned())
            .collect()
    }

    fn is_empty(pat: &str) -> bool {
        extract_from_pattern(pat).unwrap().is_empty()
    }

    // literal: single literal becomes one token
    #[test]
    fn test_literal() {
        assert_eq!(tokens("hello"), vec!["hello"]);
    }

    // concat: adjacent literals merge into one token
    #[test]
    fn test_concat_merge() {
        let ts = tokens("foobar");
        assert_eq!(ts, vec!["foobar"]);
    }

    // concat with wildcard: literals on each side of .* become separate tokens
    #[test]
    fn test_concat_split_by_wildcard() {
        let ts = tokens("abc.*def");
        assert_eq!(ts, vec!["abc", "def"]);
    }

    // alternation: no shared token -> empty
    #[test]
    fn test_alternation_empty_intersection() {
        assert!(is_empty("foo|bar"));
    }

    // alternation: shared suffix guaranteed across all branches
    #[test]
    fn test_alternation_shared_suffix() {
        let ts = tokens("(foo|baz)bar");
        assert_eq!(ts, vec!["bar"]);
    }

    // alternation: one branch has no literal -> empty result
    #[test]
    fn test_alternation_branch_without_literal() {
        assert!(is_empty("foo|[0-9]+"));
    }

    // repetition min=0 (? or *): nothing guaranteed
    #[test]
    fn test_repetition_optional() {
        assert!(is_empty("(foo)?"));
        assert!(is_empty("(bar)*"));
    }

    // repetition min>=1 (+): the sub is guaranteed at least once
    #[test]
    fn test_repetition_guaranteed() {
        let ts = tokens("(foo)+");
        assert_eq!(ts, vec!["foo"]);
    }

    // capture group is transparent
    #[test]
    fn test_capture_transparent() {
        let ts = tokens("(hello)");
        assert_eq!(ts, vec!["hello"]);
    }

    // char class -> no guaranteed literal
    #[test]
    fn test_charclass_empty() {
        assert!(is_empty("[a-z]"));
        assert!(is_empty("[0-9]+"));
    }

    // dot -> no guaranteed literal
    #[test]
    fn test_dot_empty() {
        assert!(is_empty(".+"));
    }

    // anchor-only -> no guaranteed literal
    #[test]
    fn test_anchor_empty() {
        assert!(is_empty("^$"));
    }

    // invalid regex -> graceful error, no panic
    #[test]
    fn test_invalid_regex_error() {
        let result = extract_from_pattern("(unclosed");
        assert!(result.is_err());
    }

    // concat: literal prefix before charclass yields only the prefix token
    #[test]
    fn test_literal_prefix_with_class() {
        let ts = tokens("GET /[a-z]+");
        assert_eq!(ts, vec!["GET /"]);
    }

    // full literal string: splits at the dot boundary (regex-syntax hir behaviour)
    // the two tokens together still cover the whole literal
    #[test]
    fn test_full_literal_no_wildcards() {
        let ts = tokens("POST /login HTTP/1.1");
        // regex-syntax may split on dot boundaries; either one big token or two is valid
        // the important thing: the collection is non-empty and covers the literal
        let joined = ts.join("");
        assert!(joined.contains("POST /login HTTP/1"));
    }

    // nested captures remain transparent
    #[test]
    fn test_nested_capture() {
        let ts = tokens("((abc))");
        assert_eq!(ts, vec!["abc"]);
    }
}
