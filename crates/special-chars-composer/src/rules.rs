use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone)]
struct TrieNode {
    children: Vec<(char, usize)>,
    output: Option<String>,
}

/// Compact prefix tree for compose sequences.
#[derive(Debug, Clone)]
pub struct ComposeTrie {
    nodes: Vec<TrieNode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepResult<'a> {
    Match(&'a str),
    Prefix,
    Mismatch,
}

impl ComposeTrie {
    pub fn new() -> Self {
        Self {
            nodes: vec![TrieNode::default()],
        }
    }

    pub fn build_default(extra_rules_path: &str) -> Self {
        let mut trie = Self::new();
        for &(seq, out) in BUILTIN_RULES {
            trie.insert_override(seq, out);
        }

        if let Some(path) = resolve_xcompose_path(extra_rules_path)
            && let Ok(content) = fs::read_to_string(&path)
        {
            trie.load_xcompose_str(&content);
        }
        trie
    }

    pub fn insert_override(&mut self, seq: &str, out: &str) {
        if seq.is_empty() || out.is_empty() {
            return;
        }
        let mut cur = 0usize;
        for ch in seq.chars() {
            // If an intermediate node had a terminal output, clear it so the longer rule wins.
            if cur != 0 {
                self.nodes[cur].output = None;
            }
            if let Some(&(_, next)) = self.nodes[cur].children.iter().find(|&&(c, _)| c == ch) {
                cur = next;
            } else {
                let next = self.nodes.len();
                self.nodes.push(TrieNode::default());
                self.nodes[cur].children.push((ch, next));
                cur = next;
            }
        }
        // Clear any deeper children if a shorter override replaces a longer sequence.
        self.nodes[cur].children.clear();
        self.nodes[cur].output = Some(out.to_string());
    }

    /// Strict insertion used in tests to prove built-in rules have zero prefix conflicts.
    #[cfg(test)]
    fn insert_strict(&mut self, seq: &str, out: &str) -> Result<(), String> {
        let mut cur = 0usize;
        for ch in seq.chars() {
            if self.nodes[cur].output.is_some() {
                return Err(format!("prefix conflict before '{seq}'"));
            }
            if let Some(&(_, next)) = self.nodes[cur].children.iter().find(|&&(c, _)| c == ch) {
                cur = next;
            } else {
                let next = self.nodes.len();
                self.nodes.push(TrieNode::default());
                self.nodes[cur].children.push((ch, next));
                cur = next;
            }
        }
        if !self.nodes[cur].children.is_empty() {
            return Err(format!("'{seq}' is a prefix of an existing rule"));
        }
        if self.nodes[cur].output.is_some() {
            return Err(format!("duplicate rule '{seq}'"));
        }
        self.nodes[cur].output = Some(out.to_string());
        Ok(())
    }

    pub fn lookup(&self, seq: &[char]) -> StepResult<'_> {
        let mut cur = 0usize;
        for &ch in seq {
            let Some(&(_, next)) = self.nodes[cur].children.iter().find(|&&(c, _)| c == ch) else {
                return StepResult::Mismatch;
            };
            cur = next;
        }
        if let Some(ref out) = self.nodes[cur].output {
            StepResult::Match(out.as_str())
        } else {
            StepResult::Prefix
        }
    }

    #[cfg(test)]
    pub fn rule_count(&self) -> usize {
        self.nodes.iter().filter(|n| n.output.is_some()).count()
    }

    pub fn load_xcompose_str(&mut self, content: &str) {
        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((seq, out)) = parse_xcompose_line(line) {
                self.insert_override(&seq, &out);
            }
        }
    }
}

fn resolve_xcompose_path(configured: &str) -> Option<PathBuf> {
    let trimmed = configured.trim();
    if !trimmed.is_empty() {
        let p = Path::new(trimmed).to_path_buf();
        return if p.exists() { Some(p) } else { None };
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let p = PathBuf::from(profile).join(".XCompose");
        if p.exists() {
            return Some(p);
        }
    }
    None
}

fn parse_xcompose_line(line: &str) -> Option<(String, String)> {
    let (lhs, rhs) = line.split_once(':')?;
    let mut keys = Vec::new();
    let mut rest = lhs.trim();

    while let Some(start) = rest.find('<') {
        let after = &rest[start + 1..];
        let end = after.find('>')?;
        let token = after[..end].trim();
        keys.push(token);
        rest = &after[end + 1..];
    }

    if keys.first().copied() != Some("Multi_key") || keys.len() < 2 {
        return None;
    }

    let mut seq = String::new();
    for sym in &keys[1..] {
        seq.push(keysym_to_char(sym)?);
    }

    let rhs_trim = rhs.trim();
    let q_start = rhs_trim.find('"')?;
    let after_q = &rhs_trim[q_start + 1..];
    let mut out = String::new();
    let mut chars = after_q.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => {
                if let Some(esc) = chars.next() {
                    match esc {
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        '\\' => out.push('\\'),
                        '"' => out.push('"'),
                        other => out.push(other),
                    }
                }
            }
            other => out.push(other),
        }
    }

    if out.is_empty() {
        None
    } else {
        Some((seq, out))
    }
}

fn keysym_to_char(sym: &str) -> Option<char> {
    let mut chars = sym.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return Some(c);
    }
    if let Some(hex) = sym
        .strip_prefix('U')
        .filter(|h| !h.is_empty() && h.chars().all(|c| c.is_ascii_hexdigit()))
        && let Ok(code) = u32::from_str_radix(hex, 16)
    {
        return char::from_u32(code);
    }
    let ch = match sym {
        "space" => ' ',
        "exclam" => '!',
        "quotedbl" => '"',
        "numbersign" => '#',
        "dollar" => '$',
        "percent" => '%',
        "ampersand" => '&',
        "apostrophe" | "quoteright" => '\'',
        "parenleft" => '(',
        "parenright" => ')',
        "asterisk" => '*',
        "plus" => '+',
        "comma" => ',',
        "minus" => '-',
        "period" => '.',
        "slash" => '/',
        "colon" => ':',
        "semicolon" => ';',
        "less" => '<',
        "equal" => '=',
        "greater" => '>',
        "question" => '?',
        "at" => '@',
        "bracketleft" => '[',
        "backslash" => '\\',
        "bracketright" => ']',
        "asciicircum" => '^',
        "underscore" => '_',
        "grave" | "quoteleft" => '`',
        "braceleft" => '{',
        "bar" => '|',
        "braceright" => '}',
        "asciitilde" => '~',
        _ => return None,
    };
    Some(ch)
}

/// Latin / European diacritics, ligatures, punctuation, math, currency, arrows.
/// Strictly NO emojis and NO kaomoji. Zero prefix conflicts enforced by unit test.
pub const BUILTIN_RULES: &[(&str, &str)] = &[
    // Cedilla (comma)
    (",c", "ç"),
    ("c,", "ç"),
    (",C", "Ç"),
    ("C,", "Ç"),
    (",s", "ş"),
    ("s,", "ş"),
    (",S", "Ş"),
    ("S,", "Ş"),
    (",t", "ţ"),
    ("t,", "ţ"),
    (",T", "Ţ"),
    ("T,", "Ţ"),
    (",n", "ņ"),
    ("n,", "ņ"),
    (",N", "Ņ"),
    ("N,", "Ņ"),
    (",k", "ķ"),
    ("k,", "ķ"),
    (",K", "Ķ"),
    ("K,", "Ķ"),
    (",l", "ļ"),
    ("l,", "ļ"),
    (",L", "Ļ"),
    ("L,", "Ļ"),
    (",r", "ŗ"),
    ("r,", "ŗ"),
    (",R", "Ŗ"),
    ("R,", "Ŗ"),
    (",g", "ģ"),
    ("g,", "ģ"),
    (",G", "Ģ"),
    ("G,", "Ģ"),
    // Ogonek (semicolon)
    (";a", "ą"),
    ("a;", "ą"),
    (";A", "Ą"),
    ("A;", "Ą"),
    (";e", "ę"),
    ("e;", "ę"),
    (";E", "Ę"),
    ("E;", "Ę"),
    (";i", "į"),
    ("i;", "į"),
    (";I", "Į"),
    ("I;", "Į"),
    (";u", "ų"),
    ("u;", "ų"),
    (";U", "Ų"),
    ("U;", "Ų"),
    // Stroke / Slash
    ("/l", "ł"),
    ("l/", "ł"),
    ("/L", "Ł"),
    ("L/", "Ł"),
    ("/o", "ø"),
    ("o/", "ø"),
    ("/O", "Ø"),
    ("O/", "Ø"),
    ("/d", "đ"),
    ("d/", "đ"),
    ("/D", "Đ"),
    ("D/", "Đ"),
    ("/t", "ŧ"),
    ("t/", "ŧ"),
    ("/T", "Ŧ"),
    ("T/", "Ŧ"),
    ("/h", "ħ"),
    ("h/", "ħ"),
    ("/H", "Ħ"),
    ("H/", "Ħ"),
    ("/=", "≠"),
    // Caron / Hacek (c / v / <)
    ("cc", "č"),
    ("vc", "č"),
    ("<c", "č"),
    ("cC", "Č"),
    ("vC", "Č"),
    ("<C", "Č"),
    ("cs", "š"),
    ("vs", "š"),
    ("<s", "š"),
    ("cS", "Š"),
    ("vS", "Š"),
    ("<S", "Š"),
    ("cz", "ž"),
    ("vz", "ž"),
    ("<z", "ž"),
    ("cZ", "Ž"),
    ("vZ", "Ž"),
    ("<Z", "Ž"),
    ("cr", "ř"),
    ("vr", "ř"),
    ("<r", "ř"),
    ("cR", "Ř"),
    ("vR", "Ř"),
    ("<R", "Ř"),
    ("cd", "ď"),
    ("vd", "ď"),
    ("<d", "ď"),
    ("cD", "Ď"),
    ("vD", "Ď"),
    ("<D", "Ď"),
    ("ct", "ť"),
    ("vt", "ť"),
    ("<t", "ť"),
    ("cT", "Ť"),
    ("vT", "Ť"),
    ("<T", "Ť"),
    ("cn", "ň"),
    ("vn", "ň"),
    ("<n", "ň"),
    ("cN", "Ň"),
    ("vN", "Ň"),
    ("<N", "Ň"),
    ("ce", "ě"),
    ("ve", "ě"),
    ("<e", "ě"),
    ("cE", "Ě"),
    ("vE", "Ě"),
    ("<E", "Ě"),
    ("ca", "ǎ"),
    ("va", "ǎ"),
    ("<a", "ǎ"),
    ("cA", "Ǎ"),
    ("vA", "Ǎ"),
    ("<A", "Ǎ"),
    ("ci", "ǐ"),
    ("vi", "ǐ"),
    ("<i", "ǐ"),
    ("cI", "Ǐ"),
    ("vI", "Ǐ"),
    ("<I", "Ǐ"),
    ("co", "ǒ"),
    ("vo", "ǒ"),
    ("<o", "ǒ"),
    ("cO", "Ǒ"),
    ("vO", "Ǒ"),
    ("<O", "Ǒ"),
    ("cu", "ǔ"),
    ("vu", "ǔ"),
    ("<u", "ǔ"),
    ("cU", "Ǔ"),
    ("vU", "Ǔ"),
    ("<U", "Ǔ"),
    // Acute (')
    ("'a", "á"),
    ("a'", "á"),
    ("'A", "Á"),
    ("A'", "Á"),
    ("'e", "é"),
    ("e'", "é"),
    ("'E", "É"),
    ("E'", "É"),
    ("'i", "í"),
    ("i'", "í"),
    ("'I", "Í"),
    ("I'", "Í"),
    ("'o", "ó"),
    ("o'", "ó"),
    ("'O", "Ó"),
    ("O'", "Ó"),
    ("'u", "ú"),
    ("u'", "ú"),
    ("'U", "Ú"),
    ("U'", "Ú"),
    ("'y", "ý"),
    ("y'", "ý"),
    ("'Y", "Ý"),
    ("Y'", "Ý"),
    ("'c", "ć"),
    ("c'", "ć"),
    ("'C", "Ć"),
    ("C'", "Ć"),
    ("'n", "ń"),
    ("n'", "ń"),
    ("'N", "Ń"),
    ("N'", "Ń"),
    ("'s", "ś"),
    ("s'", "ś"),
    ("'S", "Ś"),
    ("S'", "Ś"),
    ("'z", "ź"),
    ("z'", "ź"),
    ("'Z", "Ź"),
    ("Z'", "Ź"),
    ("'r", "ŕ"),
    ("r'", "ŕ"),
    ("'R", "Ŕ"),
    ("R'", "Ŕ"),
    ("'l", "ĺ"),
    ("l'", "ĺ"),
    ("'L", "Ĺ"),
    ("L'", "Ĺ"),
    ("'<", "‘"),
    ("'>", "’"),
    ("''", "´"),
    // Grave (`)
    ("`a", "à"),
    ("a`", "à"),
    ("`A", "À"),
    ("A`", "À"),
    ("`e", "è"),
    ("e`", "è"),
    ("`E", "È"),
    ("E`", "È"),
    ("`i", "ì"),
    ("i`", "ì"),
    ("`I", "Ì"),
    ("I`", "Ì"),
    ("`o", "ò"),
    ("o`", "ò"),
    ("`O", "Ò"),
    ("O`", "Ò"),
    ("`u", "ù"),
    ("u`", "ù"),
    ("`U", "Ù"),
    ("U`", "Ù"),
    // Circumflex (^)
    ("^a", "â"),
    ("a^", "â"),
    ("^A", "Â"),
    ("A^", "Â"),
    ("^e", "ê"),
    ("e^", "ê"),
    ("^E", "Ê"),
    ("E^", "Ê"),
    ("^i", "î"),
    ("i^", "î"),
    ("^I", "Î"),
    ("I^", "Î"),
    ("^o", "ô"),
    ("o^", "ô"),
    ("^O", "Ô"),
    ("O^", "Ô"),
    ("^u", "û"),
    ("u^", "û"),
    ("^U", "Û"),
    ("U^", "Û"),
    ("^c", "ĉ"),
    ("^C", "Ĉ"),
    ("^g", "ĝ"),
    ("^G", "Ĝ"),
    ("^h", "ĥ"),
    ("^H", "Ĥ"),
    ("^j", "ĵ"),
    ("^J", "Ĵ"),
    ("^s", "ŝ"),
    ("^S", "Ŝ"),
    ("^w", "ŵ"),
    ("^W", "Ŵ"),
    ("^y", "ŷ"),
    ("^Y", "Ŷ"),
    ("^0", "⁰"),
    ("^1", "¹"),
    ("^2", "²"),
    ("^3", "³"),
    ("^4", "⁴"),
    ("^5", "⁵"),
    ("^6", "⁶"),
    ("^7", "⁷"),
    ("^8", "⁸"),
    ("^9", "⁹"),
    // Diaeresis / Umlaut (")
    ("\"a", "ä"),
    ("a\"", "ä"),
    ("\"A", "Ä"),
    ("A\"", "Ä"),
    ("\"e", "ë"),
    ("e\"", "ë"),
    ("\"E", "Ë"),
    ("E\"", "Ë"),
    ("\"i", "ï"),
    ("i\"", "ï"),
    ("\"I", "Ï"),
    ("I\"", "Ï"),
    ("\"o", "ö"),
    ("o\"", "ö"),
    ("\"O", "Ö"),
    ("O\"", "Ö"),
    ("\"u", "ü"),
    ("u\"", "ü"),
    ("\"U", "Ü"),
    ("U\"", "Ü"),
    ("\"y", "ÿ"),
    ("y\"", "ÿ"),
    ("\"Y", "Ÿ"),
    ("Y\"", "Ÿ"),
    ("\"<", "“"),
    ("\">", "”"),
    ("\"\"", "¨"),
    // Tilde (~)
    ("~a", "ã"),
    ("a~", "ã"),
    ("~A", "Ã"),
    ("A~", "Ã"),
    ("~n", "ñ"),
    ("n~", "ñ"),
    ("~N", "Ñ"),
    ("N~", "Ñ"),
    ("~o", "õ"),
    ("o~", "õ"),
    ("~O", "Õ"),
    ("O~", "Õ"),
    ("~i", "ĩ"),
    ("~I", "Ĩ"),
    ("~u", "ũ"),
    ("~U", "Ũ"),
    ("~~", "≈"),
    // Ring above (o / *)
    ("oa", "å"),
    ("*a", "å"),
    ("oA", "Å"),
    ("*A", "Å"),
    ("ou", "ů"),
    ("*u", "ů"),
    ("oU", "Ů"),
    ("*U", "Ů"),
    ("oo", "°"),
    // Macron (- / _)
    ("_a", "ā"),
    ("-a", "ā"),
    ("_A", "Ā"),
    ("-A", "Ā"),
    ("_e", "ē"),
    ("-e", "ē"),
    ("_E", "Ē"),
    ("-E", "Ē"),
    ("_i", "ī"),
    ("-i", "ī"),
    ("_I", "Ī"),
    ("-I", "Ī"),
    ("_o", "ō"),
    ("-o", "ō"),
    ("_O", "Ō"),
    ("-O", "Ō"),
    ("_u", "ū"),
    ("-u", "ū"),
    ("_U", "Ū"),
    ("-U", "Ū"),
    // Breve (U)
    ("Ua", "ă"),
    ("UA", "Ă"),
    ("Ug", "ğ"),
    ("UG", "Ğ"),
    ("Uu", "ŭ"),
    ("UU", "Ŭ"),
    // Double acute (=)
    ("=o", "ő"),
    ("=O", "Ő"),
    ("=u", "ű"),
    ("=U", "Ű"),
    // Dot above (.)
    (".c", "ċ"),
    (".C", "Ċ"),
    (".e", "ė"),
    (".E", "Ė"),
    (".g", "ġ"),
    (".G", "Ġ"),
    (".z", "ż"),
    (".Z", "Ż"),
    (".i", "ı"),
    (".I", "İ"),
    // Ligatures & European letters
    ("ss", "ß"),
    ("SS", "ẞ"),
    ("ae", "æ"),
    ("AE", "Æ"),
    ("oe", "œ"),
    ("OE", "Œ"),
    ("th", "þ"),
    ("TH", "Þ"),
    ("dh", "ð"),
    ("DH", "Ð"),
    ("ng", "ŋ"),
    ("NG", "Ŋ"),
    ("ij", "ĳ"),
    ("IJ", "Ĳ"),
    // Punctuation, Typography, Math, Currency, Arrows
    ("<<", "«"),
    (">>", "»"),
    ("!!", "¡"),
    ("??", "¿"),
    ("..", "…"),
    ("---", "—"),
    ("--.", "–"),
    ("+-", "±"),
    ("-+", "∓"),
    ("xx", "×"),
    (":-", "÷"),
    ("<=", "≤"),
    (">=", "≥"),
    ("88", "∞"),
    ("12", "½"),
    ("14", "¼"),
    ("34", "¾"),
    ("13", "⅓"),
    ("23", "⅔"),
    ("=e", "€"),
    ("=E", "€"),
    ("eu", "€"),
    ("=l", "£"),
    ("=L", "£"),
    ("=y", "¥"),
    ("=Y", "¥"),
    ("|c", "¢"),
    ("c|", "¢"),
    ("oc", "©"),
    ("OC", "©"),
    ("or", "®"),
    ("OR", "®"),
    ("tm", "™"),
    ("TM", "™"),
    ("so", "§"),
    ("pp", "¶"),
    ("->", "→"),
    ("<-", "←"),
    ("=>", "⇒"),
    ("<>", "↔"),
    ("|^", "↑"),
    ("|v", "↓"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_prefix_conflicts_in_builtin_rules() {
        let mut trie = ComposeTrie::new();
        for &(seq, out) in BUILTIN_RULES {
            trie.insert_strict(seq, out)
                .unwrap_or_else(|e| panic!("rule '{seq}' -> '{out}' failed: {e}"));
        }
        assert!(trie.rule_count() > 200);
    }

    #[test]
    fn user_requested_european_characters_resolve() {
        let trie = ComposeTrie::build_default("");
        let lookup_str = |s: &str| {
            let chars: Vec<char> = s.chars().collect();
            match trie.lookup(&chars) {
                StepResult::Match(out) => Some(out.to_string()),
                _ => None,
            }
        };

        assert_eq!(lookup_str(",c").as_deref(), Some("ç"));
        assert_eq!(lookup_str("c,").as_deref(), Some("ç"));
        assert_eq!(lookup_str("/l").as_deref(), Some("ł"));
        assert_eq!(lookup_str("l/").as_deref(), Some("ł"));
        assert_eq!(lookup_str("cs").as_deref(), Some("š"));
        assert_eq!(lookup_str("vs").as_deref(), Some("š"));
        assert_eq!(lookup_str("cc").as_deref(), Some("č"));
        assert_eq!(lookup_str("<c").as_deref(), Some("č"));
        assert_eq!(lookup_str("ss").as_deref(), Some("ß"));
        assert_eq!(lookup_str("ae").as_deref(), Some("æ"));
        assert_eq!(lookup_str("=e").as_deref(), Some("€"));
        assert_eq!(lookup_str("---").as_deref(), Some("—"));
        assert_eq!(lookup_str("--.").as_deref(), Some("–"));
    }

    #[test]
    fn xcompose_parser_overrides_cleanly() {
        let mut trie = ComposeTrie::build_default("");
        trie.load_xcompose_str(
            r#"
# Comment line
<Multi_key> <apostrophe> <c> : "ć"
<Multi_key> <comma> <c> : "ç"
<Multi_key> <minus> <minus> : "—"
"#,
        );
        let chars: Vec<char> = "--".chars().collect();
        assert_eq!(trie.lookup(&chars), StepResult::Match("—"));
    }
}
