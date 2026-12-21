//! Filters for lists: one string in GitHub's search syntax (`repo:acme/app status:failed created:>=2026-11-29`), the
//! same in the CLI (`--filter`), the control plane's API (`filter=`) and the dashboard.
//!
//! The grammar knows nothing of jobs or runs. A list hands it its schema: the fields of its records as `--json` gives
//! them, each with its kind. A key is its field's name without the unit it is written in (`created_at` is `created`,
//! `cost_usd` is `cost`, `duration_ms` is `duration`): no key exists that is not a field, and every field of a kind
//! here is a key.
//!
//! - `key:value`, separated by spaces; a value with spaces in double quotes (`workflow:"Build and Tests"`).
//! - Different keys: all hold. One key with commas: any of its values (`status:failed,cancelled`). `-key:value`: not.
//! - Times, numbers, money and durations: `>`, `>=`, `<`, `<=`, and ranges `a..b`, `a..*`, `*..b`. A time is a day
//!   (`2026-11-29`, UTC), a moment (`2026-11-29T14:00:00Z`, or with its offset), or how long ago (`-7d`, `-24h`,
//!   `-30m`, `-2w`); a day alone stands for the whole day (`created:2026-11-29`, `created:>2026-11-29` is from the
//!   next). A duration is `90s`, `10m`, `1h30m`, `2d`; money is dollars (`0.50`, `$0.50`).
//!
//! What may come later is refused now, so that adding it breaks nothing: `*` in a value, `OR`, `AND`, `NOT`,
//! parentheses, and words that are no `key:value`.
use serde_json::Value;

/// What a field holds, and so what a filter may say of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// Words people wrote (a repository, a workflow's name): matched whole, any case.
    Text,
    /// One of these words (a status): any case, and only these.
    Word(&'static [&'static str]),
    /// A number that names something (a job's id): matched whole.
    Id,
    /// A count or size: compared.
    Number,
    /// Dollars: compared.
    Money,
    /// A moment, written in the record as ISO 8601 (`2026-11-29T14:00:00Z`): compared.
    Time,
    /// Milliseconds: compared, said as `10m`.
    Duration,
    /// Yes or no: `true` or `false`.
    Bool,
}

/// One field of a list's records, by its name in `--json`, with what it holds and a few words on it for `--help`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Field { pub json: &'static str, pub kind: Kind, pub about: &'static str }

impl Field {
    /// Its key: its name without its unit.
    pub fn key(&self) -> &'static str {
        ["_at", "_usd", "_ms"].iter().find_map(|u| self.json.strip_suffix(u)).unwrap_or(self.json)
    }
}

/// A filter read against a schema, ready to hold rows to it. An empty one holds every row.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filter { terms: Vec<Term> }

#[derive(Debug, Clone, PartialEq)]
struct Term { json: &'static str, kind: Kind, not: bool, test: Test }

#[derive(Debug, Clone, PartialEq)]
enum Test {
    /// Any of these (lowercase; for a bool, `true` or `false`).
    Any(Vec<String>),
    /// From (inclusive) to (exclusive), either open.
    Range(Option<f64>, Option<f64>),
}

/// The keys a schema has, as an error says them.
fn keys(fields: &[Field]) -> String { fields.iter().map(Field::key).collect::<Vec<_>>().join(", ") }

/// The pieces of a filter: words outside double quotes split by spaces, a quoted part kept whole (quotes dropped);
/// with each, whether it opens or closes with a parenthesis outside quotes (one inside them is the value's own).
fn pieces(q: &str) -> Result<Vec<(String, bool)>, String> {
    let (mut out, mut now, mut quoted, mut any, mut first_bare) = (vec![], String::new(), false, false, false);
    let mut last_bare = false;
    for c in q.chars() {
        match c {
            '"' => { quoted = !quoted; any = true }
            c if c.is_whitespace() && !quoted => { if any { out.push((std::mem::take(&mut now), first_bare || last_bare)) } (any, first_bare, last_bare) = (false, false, false) }
            c => {
                if now.is_empty() { first_bare = c == '(' && !quoted }
                last_bare = c == ')' && !quoted;
                now.push(c);
                any = true
            }
        }
    }
    if quoted { return Err("a value's double quotes are not closed".into()) }
    if any { out.push((now, first_bare || last_bare)) }
    Ok(out)
}

/// Reads a filter against a list's fields, as of `now_ms` (for times said as how long ago). An error says what is
/// wrong and what is taken.
pub fn parse(q: &str, fields: &[Field], now_ms: u64) -> Result<Filter, String> {
    let mut terms = vec![];
    for (piece, bracketed) in pieces(q)? {
        if ["OR", "AND", "NOT"].contains(&piece.as_str()) || bracketed {
            return Err(format!("`{piece}`: a filter's terms all hold together; OR, AND, NOT and parentheses are not taken"))
        }
        let (not, rest) = match piece.strip_prefix('-') { Some(r) => (true, r), None => (false, piece.as_str()) };
        let Some((key, value)) = rest.split_once(':') else { return Err(format!("`{piece}`: say key:value (the keys: {})", keys(fields))) };
        let Some(field) = fields.iter().find(|f| f.key() == key.to_lowercase()) else { return Err(format!("no key `{key}` here (the keys: {})", keys(fields))) };
        if value.is_empty() { return Err(format!("`{piece}`: say what {key} is")) }
        // (`*` is no wildcard yet: in a compared value only as a range's open end, `a..*`.)
        let compared = !matches!(field.kind, Kind::Text | Kind::Id | Kind::Word(_) | Kind::Bool);
        if value.contains('*') && !compared { return Err(format!("`{piece}`: `*` is taken only at a range's open end (`a..*`)")) }
        let test = match field.kind {
            Kind::Id => {
                let said: Vec<String> = value.split(',').map(|v| v.trim().to_string()).collect();
                if said.iter().any(|v| v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit())) { return Err(format!("`{piece}`: {key} is an id, as the list gives them")) }
                Test::Any(said)
            }
            Kind::Text => Test::Any(value.split(',').map(|v| v.trim().to_lowercase()).collect()),
            Kind::Word(words) => {
                let said: Vec<String> = value.split(',').map(|v| v.trim().to_lowercase()).collect();
                if let Some(bad) = said.iter().find(|v| !words.contains(&v.as_str())) { return Err(format!("no {key} `{bad}` (it is one of: {})", words.join(", "))) }
                Test::Any(said)
            }
            Kind::Bool => match value.to_lowercase().as_str() {
                v @ ("true" | "false") => Test::Any(vec![v.to_string()]),
                _ => return Err(format!("`{piece}`: {key} is true or false")),
            },
            kind => range(value, kind, now_ms).map_err(|e| format!("`{piece}`: {e}"))?,
        };
        terms.push(Term { json: field.json, kind: field.kind, not, test });
    }
    Ok(Filter { terms })
}

/// A compared value, as a range: `>`, `>=`, `<`, `<=`, `a..b`, or one value (for a day, the day; else that value).
fn range(value: &str, kind: Kind, now_ms: u64) -> Result<Test, String> {
    // (A value as the span it stands for: a day its whole day; anything else itself, as wide as nothing.)
    let span = |v: &str| -> Result<(f64, f64), String> { let (from, to) = one(v, kind, now_ms)?; Ok((from, to.unwrap_or(from))) };
    let ops: [(&str, fn((f64, f64)) -> Test); 4] = [(">=", |(f, _)| Test::Range(Some(f), None)), ("<=", |(_, t)| Test::Range(None, Some(t))),
        (">", |(_, t)| Test::Range(Some(t), None)), ("<", |(f, _)| Test::Range(None, Some(f)))];
    if let Some((op, made, v)) = ops.into_iter().find_map(|(op, made)| value.strip_prefix(op).map(|v| (op, made, v))) {
        let (from, to) = span(v)?;
        // (Strictly after a value that is a point: just past it. Up to and with one: just past it too.)
        let past = |x: f64| if from == to { next_up(x) } else { x };
        return Ok(match made((from, to)) { Test::Range(Some(f), None) if op == ">" => Test::Range(Some(past(f)), None), Test::Range(None, Some(t)) if op == "<=" => Test::Range(None, Some(past(t))), t => t })
    }
    if let Some((a, b)) = value.split_once("..") {
        let from = if a == "*" { None } else { Some(span(a)?.0) };
        let to = if b == "*" { None } else { let (f, t) = span(b)?; Some(if f == t { next_up(t) } else { t }) };
        if from.is_none() && to.is_none() { return Err("a range open at both ends is no range".into()) }
        return Ok(Test::Range(from, to))
    }
    let (from, to) = span(value)?;
    Ok(Test::Range(Some(from), Some(if from == to { next_up(to) } else { to })))
}

/// The next number up: a point as a range of its own.
fn next_up(x: f64) -> f64 { if x == x.floor() && x.abs() < 1e15 { x + if x.abs() >= 1e9 { 1.0 } else { 1e-9 } } else { x + x.abs() * 1e-12 } }

/// One compared value: where it starts, and where it ends when it stands for a span (a day).
fn one(v: &str, kind: Kind, now_ms: u64) -> Result<(f64, Option<f64>), String> {
    match kind {
        Kind::Time => time(v, now_ms),
        Kind::Duration => duration(v).map(|ms| (ms as f64, None)).ok_or_else(|| format!("`{v}` is no duration (as 90s, 10m, 1h30m, 2d)")),
        Kind::Money => v.strip_prefix('$').unwrap_or(v).parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| (n, None)).ok_or_else(|| format!("`{v}` is no amount (as 0.50)")),
        _ => v.parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| (n, None)).ok_or_else(|| format!("`{v}` is no number")),
    }
}

/// A duration's milliseconds: `90s`, `10m`, `1h30m`, `2d`, `1w`.
fn duration(v: &str) -> Option<u64> {
    let (mut total, mut n, mut any) = (0u64, String::new(), false);
    for c in v.chars() {
        if c.is_ascii_digit() { n.push(c); continue }
        let unit = match c { 's' => 1_000, 'm' => 60_000, 'h' => 3_600_000, 'd' => 86_400_000, 'w' => 7 * 86_400_000, _ => return None };
        total = total.checked_add(n.parse::<u64>().ok()?.checked_mul(unit)?)?;
        (n, any) = (String::new(), true);
    }
    (any && n.is_empty()).then_some(total)
}

/// A time in milliseconds: a day (and where it ends), a moment, or how long ago (`-7d`).
fn time(v: &str, now_ms: u64) -> Result<(f64, Option<f64>), String> {
    let bad = || format!("`{v}` is no time (as 2026-11-29, 2026-11-29T14:00:00Z or -7d)");
    if let Some(ago) = v.strip_prefix('-') { return duration(ago).map(|ms| (now_ms.saturating_sub(ms) as f64, None)).ok_or_else(bad) }
    let (date, clock) = v.split_once('T').map_or((v, None), |(d, c)| (d, Some(c)));
    let day = crate::plane::day_of(date).ok_or_else(bad)?;
    let start = day as f64 * 86_400_000.0;
    let Some(clock) = clock else { return Ok((start, Some(start + 86_400_000.0))) };
    // `HH:MM[:SS]` then `Z` or `+HH:MM` / `-HH:MM`.
    let (hms, offset) = if let Some(c) = clock.strip_suffix('Z') { (c, 0i64) } else {
        let at = clock.rfind(['+', '-']).ok_or_else(bad)?;
        let (h, m) = clock[at + 1..].split_once(':').ok_or_else(bad)?;
        let sign = if &clock[at..=at] == "-" { -1 } else { 1 };
        let n = |s: &str, most: i64| s.parse::<i64>().ok().filter(|n| (0..=most).contains(n) && s.len() == 2);
        (&clock[..at], sign * (n(h, 23).ok_or_else(bad)? * 60 + n(m, 59).ok_or_else(bad)?) * 60_000)
    };
    let parts: Vec<&str> = hms.split(':').collect();
    let n = |s: &str, most: i64| s.parse::<i64>().ok().filter(|n| (0..=most).contains(n) && s.len() == 2);
    let (h, m, s) = match parts[..] { [h, m] => (n(h, 23), n(m, 59), Some(0)), [h, m, s] => (n(h, 23), n(m, 59), n(s, 59)), _ => (None, None, None) };
    let (Some(h), Some(m), Some(s)) = (h, m, s) else { return Err(bad()) };
    Ok((start + ((h * 3600 + m * 60 + s) * 1000 - offset) as f64, None))
}

impl Filter {
    /// Whether it says nothing (every row holds).
    pub fn is_empty(&self) -> bool { self.terms.is_empty() }

    /// Whether a row (a record as `--json` gives it) holds to every term. A field the row does not have holds to no
    /// term of it, and so to every `-` term.
    pub fn matches(&self, row: &Value) -> bool {
        self.terms.iter().all(|t| {
            let v = &row[t.json];
            let holds = match (&t.test, t.kind) {
                (Test::Any(any), Kind::Bool) => v.as_bool().is_some_and(|b| any.iter().any(|a| a == &b.to_string())),
                (Test::Any(any), _) => match v { Value::String(s) => any.contains(&s.to_lowercase()), Value::Number(n) => any.contains(&n.to_string()), _ => false },
                (Test::Range(from, to), kind) => {
                    let x = if kind == Kind::Time { v.as_str().and_then(|s| time(s, 0).ok()).map(|(at, _)| at) } else { v.as_f64() };
                    x.is_some_and(|x| from.is_none_or(|f| x >= f) && to.is_none_or(|t| x < t))
                }
            };
            holds != t.not
        })
    }

    /// The times a field's rows must fall in, in milliseconds (from, to: inclusive, exclusive), from its terms that
    /// are no `-` term: for reading only that part of an index. None where nothing bounds it.
    pub fn between(&self, json: &str) -> (Option<u64>, Option<u64>) {
        self.terms.iter().filter(|t| t.json == json && !t.not).fold((None, None), |(from, to), t| match t.test {
            Test::Range(f, u) => (max(from, f.map(|f| f.ceil() as u64)), min(to, u.map(|u| u.ceil() as u64))),
            Test::Any(_) => (from, to),
        })
    }
}

fn max(a: Option<u64>, b: Option<u64>) -> Option<u64> { match (a, b) { (Some(a), Some(b)) => Some(a.max(b)), (a, b) => a.or(b) } }
fn min(a: Option<u64>, b: Option<u64>) -> Option<u64> { match (a, b) { (Some(a), Some(b)) => Some(a.min(b)), (a, b) => a.or(b) } }

/// A list's keys as its `--help` says them: each with what it takes.
pub fn help(fields: &[Field]) -> String {
    fields.iter().map(|f| {
        let takes = match f.kind {
            Kind::Text => "words".to_string(), Kind::Id => "an id".into(), Kind::Word(w) => w.join("|"), Kind::Number => "a number, >, <, a..b".into(),
            Kind::Money => "dollars, >, <, a..b".into(), Kind::Time => "2026-11-29, -7d, >=, a..b".into(), Kind::Duration => "10m, >, <, a..b".into(), Kind::Bool => "true|false".into(),
        };
        format!("  {:<12} {} ({takes})", f.key(), f.about)
    }).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const STATUS: &[&str] = &["passed", "failed", "running"];
    const FIELDS: &[Field] = &[
        Field { json: "id", kind: Kind::Id, about: "its id" },
        Field { json: "repo", kind: Kind::Text, about: "its repository" },
        Field { json: "workflow", kind: Kind::Text, about: "its workflow" },
        Field { json: "status", kind: Kind::Word(STATUS), about: "how it stands" },
        Field { json: "cpu", kind: Kind::Number, about: "its CPUs" },
        Field { json: "cost_usd", kind: Kind::Money, about: "what it cost" },
        Field { json: "created_at", kind: Kind::Time, about: "when it was queued" },
        Field { json: "duration_ms", kind: Kind::Duration, about: "how long it ran" },
        Field { json: "spot", kind: Kind::Bool, about: "on a spot machine" },
    ];
    /// 30 November 2026, noon UTC.
    const NOW: u64 = 1_796_040_000_000;

    fn row() -> Value { json!({ "id": 140538717840u64, "repo": "acme/App", "workflow": "Build and Tests", "status": "failed", "cpu": 64, "cost_usd": 0.065, "created_at": "2026-11-29T14:00:00Z", "duration_ms": 245_000, "spot": true }) }
    fn holds(q: &str) -> bool { parse(q, FIELDS, NOW).unwrap().matches(&row()) }
    fn refused(q: &str) -> String { parse(q, FIELDS, NOW).unwrap_err() }

    #[test]
    fn each_kind_holds_its_rows_to_what_is_said() {
        assert!(holds("") && parse("  ", FIELDS, NOW).unwrap().is_empty());
        assert!(holds("repo:ACME/app status:failed,running") && !holds("repo:acme/web") && holds("-repo:acme/web") && !holds("-status:failed"));
        assert!(holds(r#"workflow:"build and tests""#) && holds("id:140538717840") && holds("id:1,140538717840") && !holds("id:1"));
        assert!(holds("cpu:>=64") && !holds("cpu:>64") && holds("cpu:<=64") && !holds("cpu:<64") && holds("cpu:64") && holds("cpu:32..64") && !holds("cpu:32..63") && holds("cpu:64..*") && holds("cpu:*..128"));
        assert!(holds("cost:>0.05") && holds("cost:$0.01..$0.07") && !holds("cost:<0.06"));
        assert!(holds("duration:>4m") && holds("duration:4m5s") && !holds("duration:>=5m") && holds("duration:1m..1h"));
        // (Each unit its own length: a week is seven days.)
        assert_eq!((duration("1w"), duration("2w1d"), duration("1h30m15s")), (Some(604_800_000), Some(1_296_000_000), Some(5_415_000)));
        // A moment to the second, and an offset with its minutes.
        let day = 1_795_910_400_000.0; // 2026-11-29
        assert_eq!(time("2026-11-29T14:05:07Z", 0), Ok((day + 50_707_000.0, None)));
        assert_eq!(time("2026-11-29T19:35:07+05:30", 0), Ok((day + 50_707_000.0, None)));
        assert_eq!(time("2026-11-29T08:35:07-05:30", 0), Ok((day + 50_707_000.0, None)));
        assert!(!parse("repo:a", FIELDS, NOW).unwrap().is_empty());
        assert!(holds("spot:true") && !holds("spot:false") && holds("-spot:false"));
        // A day is its whole day; after it, from the next; a moment is itself; how long ago, from now.
        assert!(holds("created:2026-11-29") && !holds("created:2026-11-28") && holds("created:>=2026-11-29") && !holds("created:>2026-11-29") && holds("created:<=2026-11-29") && !holds("created:<2026-11-29"));
        assert!(holds("created:2026-11-28..2026-11-29") && !holds("created:2026-11-27..2026-11-28") && holds("created:>-1d") && !holds("created:>-12h") && holds("created:2026-11-29T14:00:00Z"));
        assert!(holds("created:>2026-11-29T13:59Z") && !holds("created:>2026-11-29T14:00:00Z") && holds("created:<=2026-11-29T14:00:00Z") && holds("created:2026-11-29T15:00:00+01:00") && holds("created:2026-11-29T13:00:00-01:00"));
        // A field the row has not: no term of it holds, so every `-` one does.
        assert!(!parse("cpu:64", FIELDS, NOW).unwrap().matches(&json!({})) && parse("-cpu:64 -spot:true -repo:a", FIELDS, NOW).unwrap().matches(&json!({ "cpu": "many", "repo": null })));
        // The times a field's rows fall in, for reading only that part of an index.
        let f = parse("created:>=2026-11-29 created:>=2026-11-28 created:<2026-11-30 created:<2026-12-01 -created:2026-11-29T14:00:00Z repo:a", FIELDS, NOW).unwrap();
        assert_eq!(f.between("created_at"), (Some(1_795_910_400_000), Some(1_795_996_800_000)));
        assert_eq!((f.between("cpu"), parse("repo:a", FIELDS, NOW).unwrap().between("created_at")), ((None, None), (None, None)));
        // (A field said by its words bounds no time: as nothing.)
        assert_eq!(parse("repo:a repo:b", FIELDS, NOW).unwrap().between("repo"), (None, None));
    }

    /// Parentheses inside a quoted value are the value's own (a computer's name, `MacBook Pro (8)`); outside quotes, a
    /// filter takes none.
    #[test]
    fn a_quoted_value_may_hold_parentheses() {
        let f = parse(r#"repo:"MacBook Pro (8)" workflow:"(nightly)""#, FIELDS, NOW).unwrap();
        assert!(f.matches(&json!({ "repo": "MacBook Pro (8)", "workflow": "(nightly)" })) && !f.matches(&json!({ "repo": "MacBook Pro", "workflow": "(nightly)" })));
        assert!(parse(r#"repo:"(a" repo:"b)" repo:x"(y)""#, FIELDS, NOW).is_ok());
        for bare in [r#"(repo:"a""#, r#"repo:"a")"#, "(repo:a", "repo:a)", r#"repo:"a b")"#, "(repo:a repo:b", "repo:a) repo:b"] {
            assert!(parse(bare, FIELDS, NOW).unwrap_err().contains("parentheses are not taken"), "{bare}");
        }
        // (A piece that opens with a quoted parenthesis: the value's own, not a bracket.)
        assert!(parse(r#""(a b)" repo:x"#, FIELDS, NOW).unwrap_err().contains("say key:value"));
    }

    #[test]
    fn what_is_not_taken_is_said_with_what_is() {
        for (q, said) in [("repo", "say key:value"), ("branch:main", "no key `branch` here (the keys: id, repo, workflow, status, cpu, cost, created, duration, spot)"),
            ("status:gone", "no status `gone` (it is one of: passed, failed, running)"), ("repo:acme/*", "`*` is taken only"), ("repo:a OR repo:b", "OR, AND, NOT and parentheses"),
            ("(repo:a)", "parentheses"), ("repo:", "say what repo is"), (r#"workflow:"build"#, "not closed"), ("spot:yes", "true or false"), ("cpu:many", "no number"),
            ("cost:free", "no amount"), ("duration:10x", "no duration"), ("duration:m", "no duration"), ("duration:10", "no duration"), ("created:yesterday", "no time"), ("created:2026-02-30", "no time"),
            ("created:2026-11-29T25:00Z", "no time"), ("created:2026-11-29T14:00", "no time"), ("created:2026-11-29T14:00+1:00", "no time"), ("created:2026-11-29T14:00:00+01", "no time"),
            ("created:2026-11-29T14", "no time"), ("created:-soon", "no time"), ("cpu:*..*", "open at both ends"), ("cpu:>x", "no number"), ("cpu:1..x", "no number"), ("cpu:x..2", "no number"), ("id:latest", "id is an id"), ("id:1,", "id is an id"), ("repo:a)", "parentheses"), ("duration:10m5", "no duration"),
            ("created:1969-12-31", "no time"), ("created:2026-11-29T14:00:00+25:00", "no time"), ("created:2026-11-29T4:00Z", "no time"),
            ("created:-", "no time"), ("created:2026-11-29T14:00+01:60", "no time"), ("created:2026-11-29T14Z", "no time"), ("created:2026-11-29T14:00:00:00Z", "no time"), ("duration:18446744073709551s1s", "no duration")] {
            assert!(refused(q).contains(said), "{q}: {}", refused(q));
        }
        assert!(duration("99999999999999999999d").is_none() && duration("9999999999999w").is_none());
        assert!(help(FIELDS).contains("  status       how it stands (passed|failed|running)") && help(FIELDS).contains("  created      when it was queued (2026-11-29, -7d, >=, a..b)")
            && ["(words)", "(an id)", "(a number, >, <, a..b)", "(dollars, >, <, a..b)", "(10m, >, <, a..b)", "(true|false)"].iter().all(|t| help(FIELDS).contains(t)));
        // (Just past a whole number is a billionth past it, a second past for a time; past a fraction or a number past
        // what a whole one keeps, a trillionth of it.)
        assert_eq!((next_up(5.0), next_up(2e9), next_up(1e15), next_up(5.5)), (5.0 + 1e-9, 2e9 + 1.0, 1e15 + 1e15 * 1e-12, 5.5 + 5.5 * 1e-12));
        // (In a compared value, `*` that is no range's open end is no number.)
        assert!(refused("cpu:5*").contains("no number"));
    }
}
