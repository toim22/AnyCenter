//! Library search. Besides an app's own name and text, it matches the app's hidden
//! [`AppDef::keywords`]: the products people already know (searching "Corel" finds AnyVector,
//! "Snagit" finds AnyCapture), generic words in several languages, and small typos.

use crate::apps::AppDef;

/// Lowercase, accents folded, anything that isn't a letter or digit turned into one space.
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = true;
    for c in s.chars().flat_map(char::to_lowercase) {
        let c = fold(c);
        if c.is_alphanumeric() {
            out.push(c);
            space = false;
        } else if !space {
            out.push(' ');
            space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn fold(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' | 'ě' => 'e',
        'í' | 'ì' | 'î' | 'ï' | 'ı' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
        'ú' | 'ù' | 'û' | 'ü' | 'ů' => 'u',
        'ç' | 'č' | 'ć' => 'c',
        'ñ' | 'ň' | 'ń' => 'n',
        'š' | 'ś' | 'ş' => 's',
        'ž' | 'ź' | 'ż' => 'z',
        'ř' => 'r',
        'ý' | 'ÿ' => 'y',
        'ğ' => 'g',
        'ł' => 'l',
        'ď' => 'd',
        'ť' => 't',
        c => c,
    }
}

fn compact(s: &str) -> String {
    s.chars().filter(|c| *c != ' ').collect()
}

/// Levenshtein distance, stopping early once it can't be within `max`.
fn distance_within(a: &str, b: &str, max: usize) -> bool {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > max {
        return false;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        let mut row_min = cur[0];
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
            row_min = row_min.min(cur[j]);
        }
        if row_min > max {
            return false;
        }
        prev = cur;
    }
    prev[b.len()] <= max
}

/// A word is a near miss of `tok`: the whole word, or its start, is one typo away
/// (two for long words). Only for tokens of four letters or more.
fn near(tok: &str, word: &str) -> bool {
    let n = tok.chars().count();
    if n < 4 || word.chars().count() < 3 {
        return false;
    }
    let max = if n >= 8 { 2 } else { 1 };
    if distance_within(tok, word, max) {
        return true;
    }
    // The start of a longer word ("ilustr" for "illustrator").
    let chars: Vec<char> = word.chars().collect();
    (n.saturating_sub(1)..=n + 1)
        .filter(|&k| k >= 3 && k < chars.len())
        .any(|k| distance_within(tok, &chars[..k].iter().collect::<String>(), max))
}

struct Haystack {
    /// Every text of the app, normalized.
    all: Vec<String>,
    /// Names and keywords only: these take typo matches.
    names: Vec<String>,
}

fn haystack(app: &AppDef) -> Haystack {
    let mut names: Vec<String> = Vec::new();
    names.push(normalize(&app.name));
    names.push(normalize(&app.slug));
    names.extend(app.former_names.iter().map(|s| normalize(s)));
    names.extend(app.keywords.iter().map(|s| normalize(s)));
    let mut all = names.clone();
    all.push(normalize(&app.tagline));
    all.push(normalize(&app.category));
    all.push(normalize(&app.summary));
    for f in &app.features {
        all.push(normalize(&f.title));
        all.push(normalize(&f.body));
    }
    Haystack { all, names }
}

fn token_matches(tok: &str, h: &Haystack) -> bool {
    let long = tok.chars().count() >= 3;
    h.all.iter().any(|f| {
        f.split(' ').any(|w| w.starts_with(tok)) || (long && (f.contains(tok) || compact(f).contains(tok)))
    }) || h.names.iter().any(|f| f.split(' ').any(|w| near(tok, w)) || near(tok, &compact(f)))
}

/// Whether `query` finds `app`. An empty query finds everything.
pub fn matches(app: &AppDef, query: &str) -> bool {
    let q = normalize(query);
    if q.is_empty() {
        return true;
    }
    let h = haystack(app);
    // The query as one word against names and keywords: "corel draw" finds "CorelDRAW",
    // "snippingtool" finds "Snipping Tool".
    let qc = compact(&q);
    if qc.chars().count() >= 3 && h.names.iter().any(|f| compact(f).contains(&qc)) {
        return true;
    }
    q.split(' ').all(|tok| token_matches(tok, &h))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtin_catalog;

    fn found(q: &str) -> Vec<String> {
        builtin_catalog().into_iter().filter(|a| matches(a, q)).map(|a| a.slug).collect()
    }

    #[test]
    fn competitors_find_the_suite_app() {
        for (q, slug) in [
            ("Corel", "anyvector"),
            ("coreldraw", "anyvector"),
            ("Corel Draw", "anyvector"),
            ("illustrator", "anyvector"),
            ("ilustrator", "anyvector"),
            ("Inkscape", "anyvector"),
            ("affinity designer", "anyvector"),
            ("cdr", "anyvector"),
            ("Snagit", "anycapture"),
            ("snipping tool", "anycapture"),
            ("ShareX", "anycapture"),
            ("greenshot", "anycapture"),
            ("lightshot", "anycapture"),
            ("print screen", "anycapture"),
            ("captura de tela", "anycapture"),
            ("NexusFont", "anyfont"),
            ("fontbase", "anyfont"),
            ("suitcase", "anyfont"),
            ("fontes", "anyfont"),
            ("tipografía", "anyfont"),
        ] {
            let f = found(q);
            assert!(f.iter().any(|s| s == slug), "{q:?} should find {slug}, found {f:?}");
        }
    }

    #[test]
    fn unrelated_queries_find_nothing() {
        for q in ["spreadsheet", "zzzz", "excel"] {
            assert!(found(q).is_empty(), "{q:?} found {:?}", found(q));
        }
    }

    #[test]
    fn competitors_stay_specific() {
        assert_eq!(found("snagit"), vec!["anycapture"]);
        assert_eq!(found("coreldraw"), vec!["anyvector"]);
        assert_eq!(found("nexusfont"), vec!["anyfont"]);
    }

    #[test]
    fn normalizes() {
        assert_eq!(normalize("  Snip & Sketch!"), "snip sketch");
        assert_eq!(normalize("Tipografía"), "tipografia");
    }
}
