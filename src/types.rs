// core data types for trigger token extraction

/// a single literal byte sequence extracted from a regex
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Token(pub Vec<u8>);

impl Token {
    pub fn new(bytes: Vec<u8>) -> Self {
        Token(bytes)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    // display as human-readable string, escaping non-utf8 bytes
    pub fn display(&self) -> String {
        match std::str::from_utf8(&self.0) {
            Ok(s) => format!("{:?}", s),
            Err(_) => format!("{:?}", self.0),
        }
    }
}

impl std::fmt::Display for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.display())
    }
}

/// the set of trigger tokens extracted from a regex
/// all tokens are guaranteed to appear in every accepted string
#[derive(Debug, Clone)]
pub struct TriggerSet {
    pub tokens: Vec<Token>,
}

impl TriggerSet {
    pub fn new(tokens: Vec<Token>) -> Self {
        TriggerSet { tokens }
    }

    #[allow(dead_code)]
    pub fn empty() -> Self {
        TriggerSet { tokens: vec![] }
    }

    pub fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }

    // apply min-length filter, dropping tokens shorter than min_len
    pub fn filter_min_len(&mut self, min_len: usize) {
        self.tokens.retain(|t| t.len() >= min_len);
    }

    // cap the token count to max_tokens
    pub fn cap_tokens(&mut self, max_tokens: usize) {
        self.tokens.truncate(max_tokens);
    }
}
