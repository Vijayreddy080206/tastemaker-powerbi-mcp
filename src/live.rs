//! Live text: sentences whose numbers are calculated by Power BI, not typed.
//!
//! `"Not one of {count where Gender=Female} women has a subscription"` becomes a DAX measure, so
//! the number follows every filter and refresh. A `when` condition says what has to be true for
//! the sentence to hold; if the data stops agreeing, the `else` sentence is shown instead.
//!
//! A placeholder is `{metric [where Column=Value [and Column>=Number]] [|format]}`.
//! Metrics: `count`, `share`, `sum:Column`, `avg:Column`, `min:`, `max:`, `median:`, `rate:Column=Value`.
//! With a date column, a filter can be `Date=last 12 months` or `Date=previous 12 months`, and
//! `{change sum:Amount over Date 12 months}` compares the two.
//! Formats: `#` whole number, `%`, `%1`, `$`, `$2`, `1`, `2`, `k` (12K, 3.4M), `ten` ("four in ten").
use crate::data::{cap, plain, Column, Kind, Table, NONE};
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// How numbers are written on this computer. Power BI labels every chart that way, and a sentence that
/// says 2,331,081 beside a table that says 23,31,081 looks like a mistake.
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    /// The locale to name in formulas, where numbers are not written the English way.
    pub name: Option<&'static str>,
    pub decimal: &'static str,
    pub group: &'static str,
    /// 12,34,567 instead of 1,234,567.
    pub lakh: bool,
}

impl Region {
    pub const ENGLISH: Region = Region { name: None, decimal: ".", group: ",", lakh: false };

    /// One of the ways of writing numbers that Power BI knows, from the signs a region uses.
    pub fn of(decimal: &str, group: &str, grouping: &str) -> Region {
        let space = group.chars().all(|c| c.is_whitespace());
        match (decimal, group) {
            (",", _) if space => Region { name: Some("fr-FR"), decimal: ",", group: "\u{a0}", lakh: false },
            (",", _) => Region { name: Some("de-DE"), decimal: ",", group: ".", lakh: false },
            (_, "\u{2019}" | "'") => Region { name: Some("de-CH"), decimal: ".", group: "\u{2019}", lakh: false },
            _ => Region { lakh: grouping.starts_with("3;2"), ..Region::ENGLISH },
        }
    }

    /// What Windows is set to. TASTEMAKER_REGION chooses another, as in en-US or de-DE.
    #[cfg(windows)]
    fn here() -> Region {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetLocaleInfoEx(name: *const u16, what: u32, out: *mut u16, room: i32) -> i32;
        }
        let name: Option<Vec<u16>> = std::env::var("TASTEMAKER_REGION").ok().map(|n| n.encode_utf16().chain([0]).collect());
        let ask = |what: u32| {
            let mut out = [0u16; 90];
            // SAFETY: the name is null or ends in a zero, and the buffer is as long as it says.
            let n = unsafe { GetLocaleInfoEx(name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()), what, out.as_mut_ptr(), out.len() as i32) };
            String::from_utf16_lossy(&out[..(n.max(1) - 1) as usize])
        };
        // The signs of the region itself, without changes a person has made: Power BI ignores those too.
        const STANDARD: u32 = 0x8000_0000;
        Region::of(&ask(0x0E | STANDARD), &ask(0x0F | STANDARD), &ask(0x10 | STANDARD))
    }
    #[cfg(not(windows))]
    fn here() -> Region {
        Region::ENGLISH
    }
}

pub fn region() -> &'static Region {
    static HERE: OnceLock<Region> = OnceLock::new();
    HERE.get_or_init(|| if cfg!(test) { Region::ENGLISH } else { Region::here() })
}

/// A number the way a reader in a region writes it.
pub fn written(v: f64, places: usize, r: &Region) -> String {
    let s = thousands(v, places);
    if *r == Region::ENGLISH {
        return s;
    }
    let (whole, part) = s.split_once('.').unwrap_or((&s, ""));
    let (sign, digits) = whole.strip_prefix('-').map_or(("", whole), |d| ("-", d));
    let digits: Vec<char> = digits.chars().filter(|c| *c != ',').collect();
    let mut out = String::from(sign);
    for (i, c) in digits.iter().enumerate() {
        let left = digits.len() - i;
        if i > 0 && if r.lakh { left == 3 || (left > 3 && !left.is_multiple_of(2)) } else { left.is_multiple_of(3) } {
            out += r.group;
        }
        out.push(*c);
    }
    if !part.is_empty() {
        out += r.decimal;
        out += part;
    }
    out
}

/// The same as a formula. `most` is the largest number it will have to write.
pub fn written_dax(x: &str, places: usize, most: f64, r: &Region) -> String {
    let tail = if places > 0 { format!(".{}", "0".repeat(places)) } else { String::new() };
    if let Some(n) = r.name {
        return format!("FORMAT({x}, \"#,0{tail}\", \"{n}\")");
    }
    if !r.lakh || most < 20_000.0 {
        return format!("FORMAT({x}, \"#,0{tail}\")");
    }
    // FORMAT knows no lakhs and crores, so the commas are put where they belong.
    let mut steps = format!("ABS(shown_n) < 100000, \"#,0{tail}\"");
    let mut pattern = String::from("#\\,##\\,##0");
    let mut limit = 1e7;
    while limit < most * 5.0 && limit < 1e13 {
        steps += &format!(", ABS(shown_n) < {limit:.0}, \"{pattern}{tail}\"");
        pattern = pattern.replacen('#', "#\\,##", 1);
        limit *= 100.0;
    }
    format!("(VAR shown_n = ROUND({x}, {places}) RETURN FORMAT(shown_n, SWITCH(TRUE(), {steps}, \"{pattern}{tail}\")))")
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Live {
    Plain(String),
    Guarded {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        when: Vec<String>,
        #[serde(default, rename = "else", skip_serializing_if = "Option::is_none")]
        otherwise: Option<String>,
    },
}

impl Default for Live {
    fn default() -> Self {
        Live::Plain(String::new())
    }
}

impl From<&str> for Live {
    fn from(s: &str) -> Self {
        Live::Plain(s.into())
    }
}

impl From<String> for Live {
    fn from(s: String) -> Self {
        Live::Plain(s)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Metric {
    Count,
    Share,
    Sum(usize),
    Avg(usize),
    Min(usize),
    Max(usize),
    Median(usize),
    Rate(usize, usize),
}

/// Which rows count: those of one group, or those on one side of a number.
#[derive(Clone, Debug, PartialEq)]
pub enum Test {
    Is(usize),
    Side(&'static str, f64),
    /// (months, months back): full months counted from the last complete one in the data.
    Recent(i64, i64),
}

pub type Filter = (usize, Test);

pub fn parse_filter(t: &Table, s: &str) -> Result<Filter> {
    for op in [">=", "<=", ">", "<", "="] {
        if let Some((c, v)) = s.split_once(op) {
            let c = t.find(c)?;
            if op == "=" && t.cols[c].role == crate::data::Role::Time {
                let w: Vec<&str> = v.split_whitespace().collect();
                let n = w.get(1).and_then(|n| n.parse::<i64>().ok()).filter(|n| (1..=120).contains(n));
                return match (w.first(), n, w.get(2)) {
                    (Some(&"last"), Some(n), Some(m)) if m.starts_with("month") => Ok((c, Test::Recent(n, 0))),
                    (Some(&"previous"), Some(n), Some(m)) if m.starts_with("month") => Ok((c, Test::Recent(n, n))),
                    _ => bail!("\"{}\" should read \"last 12 months\" or \"previous 12 months\"", v.trim()),
                };
            }
            if op == "=" {
                return Ok((c, Test::Is(t.level(c, v)?)));
            }
            let n = v.trim().parse().map_err(|_| anyhow!("\"{}\" is not a number to compare {} with", v.trim(), t.cols[c].name))?;
            if t.cols[c].num.is_empty() || t.cols[c].kind == Kind::Date {
                bail!("{} is not a number, so {op} cannot be used on it", t.cols[c].name);
            }
            return Ok((c, Test::Side(op, n)));
        }
    }
    bail!("\"{s}\" should read Column=Value or Column>=Number")
}

fn keeps(t: &Table, (c, test): &Filter, row: usize) -> bool {
    match test {
        Test::Is(l) => t.cols[*c].codes[row] == *l as u32,
        Test::Recent(n, back) => {
            let v = t.cols[*c].num[row];
            let m = if v.is_nan() { i64::MIN } else { month_of(v as i64) };
            let top = t.cols[*c].last_month - back;
            m <= top && m > top - n
        }
        Test::Side(op, n) => {
            let v = t.cols[*c].num[row];
            match *op {
                ">=" => v >= *n,
                "<=" => v <= *n,
                ">" => v > *n,
                _ => v < *n,
            }
        }
    }
}

/// Months since year zero.
pub fn month_of(day: i64) -> i64 {
    let (y, m, _) = crate::data::civil(day);
    y * 12 + m
}

/// Adds a column that counts how many of some conditions each row meets.
pub fn add_tally(t: &mut Table, name: &str, conditions: &[Filter]) {
    let met: Vec<usize> = (0..t.rows).map(|r| conditions.iter().filter(|f| keeps(t, f, r)).count()).collect();
    let test = |(c, test): &Filter| {
        let cell = format!("Record.Field(_, {})", dq(&t.cols[*c].source));
        match test {
            Test::Is(l) if t.cols[*c].kind == Kind::Text => format!("(if {cell} = {} then 1 else 0)", dq(&t.cols[*c].levels[*l])),
            Test::Is(l) => format!("(if {cell} = {} then 1 else 0)", t.cols[*c].levels[*l]),
            Test::Side(op, n) => format!("(if {cell} <> null and {cell} {op} {n} then 1 else 0)"),
            Test::Recent(..) => "0".into(),
        }
    };
    let made = conditions.iter().map(test).collect::<Vec<_>>().join(" + ");
    let present: Vec<usize> = (0..=conditions.len()).filter(|k| met.contains(k)).collect();
    t.cols.push(Column {
        name: name.into(),
        source: name.into(),
        kind: Kind::Int,
        role: crate::data::Role::Ordinal,
        num: met.iter().map(|m| *m as f64).collect(),
        codes: met.iter().map(|m| present.iter().position(|p| p == m).unwrap_or(0) as u32).collect(),
        counts: present.iter().map(|p| met.iter().filter(|m| *m == p).count()).collect(),
        levels: present.iter().map(|p| p.to_string()).collect(),
        missing: 0,
        distinct: present.len(),
        yes: None,
        dmy: false,
        odd: vec![],
        last_month: 0,
        made: Some(made),
        of: None,
        money: "",
        percent: false,
        messy: false,
    });
}

/// Adds a column that sorts a number into ranges people would choose: "under 6", "6 to 7", "9 or more".
/// A limit found in the data falls between two ranges, not inside one.
pub fn add_ranges(t: &mut Table, c: usize, limit: Option<f64>) -> Option<usize> {
    let col = &t.cols[c];
    let name = format!("{} range", col.label());
    let mut v: Vec<f64> = col.num.iter().copied().filter(|v| !v.is_nan()).collect();
    if v.len() < 200 || t.cols.iter().any(|o| o.name.eq_ignore_ascii_case(&name)) {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let at = |p: f64| v[((v.len() - 1) as f64 * p) as usize];
    let (lo, hi) = (at(0.03), at(0.97));
    let even = |x: f64| (x - x.round()).abs() < 1e-6;
    let whole = col.kind == Kind::Int;
    let steps: Vec<f64> = (-3..10).flat_map(|e| [1.0, 2.0, 2.5, 5.0].map(|m| m * 10f64.powi(e))).filter(|s| (2.9..=6.6).contains(&((hi - lo) / s)) && (!whole || even(*s))).collect();
    let step = *steps.iter().find(|s| limit.is_some_and(|x| even(x / **s))).or(steps.first())?;
    let mut cuts: Vec<f64> = (1..12).map(|i| ((lo / step).floor() + i as f64) * step).take_while(|x| *x < hi).map(|x| (x * 1e6).round() / 1e6).collect();
    // A sliver at either end belongs to its neighbour.
    let below = |x: f64| v.partition_point(|y| *y < x);
    let few = v.len() / 20;
    while cuts.len() > 2 && below(cuts[0]) < few {
        cuts.remove(0);
    }
    while cuts.len() > 2 && v.len() - below(cuts[cuts.len() - 1]) < few {
        cuts.pop();
    }
    if cuts.len() < 2 {
        return None;
    }
    let places = (0..4).find(|p| cuts.iter().all(|x| even(x * 10f64.powi(*p)))).unwrap_or(3) as usize;
    let say = |x: f64| written(x, places, region());
    let mut labels = vec![format!("under {}", say(cuts[0]))];
    labels.extend(cuts.windows(2).map(|w| format!("{} to {}", say(w[0]), say(if whole { w[1] - 1.0 } else { w[1] }))));
    labels.push(format!("{} or more", say(cuts[cuts.len() - 1])));
    let sort = |x: f64| cuts.iter().filter(|c| x >= **c).count();
    let each: Vec<Option<usize>> = col.num.iter().map(|x| (!x.is_nan()).then(|| sort(*x))).collect();
    let here: Vec<usize> = (0..labels.len()).filter(|i| each.contains(&Some(*i))).collect();
    let tests: String = cuts.iter().zip(&labels).map(|(x, l)| format!("if v < {x} then {} else ", dq(l))).collect();
    let made = format!("let v = Record.Field(_, {}) in if v = null then null else {tests}{}", dq(&col.source), dq(&labels[labels.len() - 1]));
    let new = Column {
        source: name.clone(),
        name,
        kind: Kind::Text,
        role: crate::data::Role::Ordinal,
        num: vec![],
        codes: each.iter().map(|e| e.and_then(|e| here.iter().position(|h| *h == e)).map_or(NONE, |i| i as u32)).collect(),
        counts: here.iter().map(|h| each.iter().filter(|e| **e == Some(*h)).count()).collect(),
        levels: here.iter().map(|h| labels[*h].clone()).collect(),
        missing: each.iter().filter(|e| e.is_none()).count(),
        distinct: here.len(),
        yes: None,
        dmy: false,
        odd: vec![],
        last_month: 0,
        made: Some(made),
        of: Some((c, here.iter().map(|h| if *h == 0 { f64::NEG_INFINITY } else { cuts[h - 1] }).collect())),
        money: "",
        percent: false,
        messy: false,
    };
    t.cols.push(new);
    Some(t.cols.len() - 1)
}

fn filter_dax(t: &Table, (c, test): &Filter) -> String {
    match test {
        Test::Is(l) => filter(t, *c, *l),
        Test::Recent(n, back) => {
            let (tab, day) = (tq(&t.name), cq(&t.cols[*c].name));
            let month = format!("{tab}{}", cq(&crate::pbir::month_column(&t.cols[*c].name)));
            format!("FILTER(ALL({month}), VAR whole_to = EOMONTH(MAXX(ALL({tab}), {tab}{day}) + 1, -1) RETURN {month} > EOMONTH(whole_to, {}) && {month} <= EOMONTH(whole_to, {}))", -(n + back), -back)
        }
        // Power BI counts an empty cell as zero, and an empty cell is not a low score.
        Test::Side(op, n) => {
            let col = format!("{}{}", tq(&t.name), cq(&t.cols[*c].name));
            format!("NOT ISBLANK({col}) && {col} {op} {n}")
        }
    }
}

#[derive(Clone, Debug)]
pub struct Value {
    pub metric: Metric,
    pub filters: Vec<Filter>,
    pub format: String,
    /// Compare the last so many months of a date column with the months before them.
    pub change: Option<(usize, i64)>,
}

enum Part {
    Text(String),
    Value(Value),
}

const TENS: [&str; 11] = ["almost none", "one in ten", "two in ten", "three in ten", "four in ten", "half", "six in ten", "seven in ten", "eight in ten", "nine in ten", "nearly all"];

impl Metric {
    pub fn parse(t: &Table, s: &str) -> Result<Metric> {
        let s = s.trim();
        match s.to_lowercase().as_str() {
            "count" => return Ok(Metric::Count),
            "share" => return Ok(Metric::Share),
            _ => {}
        }
        let (head, rest) = s.split_once(':').ok_or_else(|| anyhow!("\"{s}\" is not a metric; use count, share, sum:Column, avg:Column or rate:Column=Value"))?;
        match head.trim().to_lowercase().as_str() {
            what @ ("sum" | "avg" | "min" | "max" | "median") => {
                let c = t.find(rest)?;
                if t.cols[c].num.is_empty() || t.cols[c].kind == Kind::Date {
                    bail!("{} is not a number, so it cannot be added up or averaged", t.cols[c].name);
                }
                Ok(match what {
                    "sum" => Metric::Sum(c),
                    "min" => Metric::Min(c),
                    "max" => Metric::Max(c),
                    "median" => Metric::Median(c),
                    _ => Metric::Avg(c),
                })
            }
            "rate" => {
                let (c, v) = match rest.split_once('=') {
                    Some((c, v)) => (t.find(c)?, v.trim().to_string()),
                    None => {
                        let c = t.find(rest)?;
                        let n = &t.cols[c].name;
                        (c, t.cols[c].yes.clone().ok_or_else(|| anyhow!("say which value of {n} to count, as in rate:{n}=Value"))?)
                    }
                };
                Ok(Metric::Rate(c, t.level(c, &v)?))
            }
            other => bail!("\"{other}\" is not a metric; use count, share, sum, avg, min, max, median or rate"),
        }
    }

    pub fn key(&self, t: &Table) -> String {
        match self {
            Metric::Count => "count".into(),
            Metric::Share => "share".into(),
            Metric::Sum(c) => format!("sum:{}", t.cols[*c].name),
            Metric::Avg(c) => format!("avg:{}", t.cols[*c].name),
            Metric::Min(c) => format!("min:{}", t.cols[*c].name),
            Metric::Max(c) => format!("max:{}", t.cols[*c].name),
            Metric::Median(c) => format!("median:{}", t.cols[*c].name),
            Metric::Rate(c, l) => format!("rate:{}={}", t.cols[*c].name, t.cols[*c].levels[*l]),
        }
    }

    /// The name readers see in tables and tooltips. Never the name of a column: Power BI refuses that.
    pub fn name(&self, t: &Table) -> String {
        let key = self.key(t).to_lowercase();
        let given = t.names.iter().find(|(k, _)| k.to_lowercase().replace(": ", ":") == key).map(|(_, n)| n.clone());
        let name = given.unwrap_or_else(|| match self {
            Metric::Count | Metric::Share => cap(&t.many),
            Metric::Sum(c) => format!("Total {}", plain(&t.cols[*c].name)).replace("Total total", "Total"),
            Metric::Avg(c) => format!("Average {}", plain(&t.cols[*c].name)).replace("Average average", "Average"),
            Metric::Min(c) => format!("Lowest {}", plain(&t.cols[*c].name)),
            Metric::Max(c) => format!("Highest {}", plain(&t.cols[*c].name)),
            Metric::Median(c) => format!("Median {}", plain(&t.cols[*c].name)),
            Metric::Rate(c, l) => {
                let col = &t.cols[*c];
                let level = &col.levels[*l];
                let group = crate::insight::who(col, level);
                // "% Clothing" says enough, unless another column has a Clothing too.
                let known = level.chars().filter(|c| c.is_alphabetic()).count() > 2 && t.cols.iter().filter(|o| o.levels.iter().any(|x| x.eq_ignore_ascii_case(level))).count() == 1;
                if col.yes.as_deref() == Some(level) {
                    format!("% {}", plain(&col.name))
                } else if col.yes.is_some() {
                    format!("% {} is {level}", plain(&col.name))
                } else if group == "women" || group == "men" || known {
                    format!("% {group}")
                } else {
                    format!("% {} {level}", plain(&col.name))
                }
            }
        });
        if t.cols.iter().any(|c| c.name.eq_ignore_ascii_case(&name)) {
            format!("{name} (measure)")
        } else {
            name
        }
    }

    /// How a measure is worked out, in words.
    pub fn defined(&self, t: &Table) -> String {
        let col = |c: &usize| t.cols[*c].label();
        match self {
            Metric::Count | Metric::Share => format!("The number of {}.", t.many),
            Metric::Sum(c) => format!("The sum of {}.", col(c)),
            Metric::Avg(c) => format!("The average of {} per {}.", col(c), t.one),
            Metric::Min(c) => format!("The lowest {}.", col(c)),
            Metric::Max(c) => format!("The highest {}.", col(c)),
            Metric::Median(c) => format!("The middle value of {}: half of {} are below it.", col(c), t.many),
            Metric::Rate(c, l) => format!("The share of {} where {} is {}.", t.many, col(c), t.cols[*c].levels[*l]),
        }
    }

    pub fn money(&self, t: &Table) -> &'static str {
        match self {
            Metric::Sum(c) | Metric::Avg(c) | Metric::Min(c) | Metric::Max(c) | Metric::Median(c) => t.cols[*c].money,
            _ => "",
        }
    }

    /// The measure's own formula.
    pub fn dax(&self, t: &Table) -> String {
        let tab = tq(&t.name);
        match self {
            Metric::Count | Metric::Share => format!("COUNTROWS({tab})"),
            Metric::Sum(c) => format!("SUM({tab}{})", cq(&t.cols[*c].name)),
            Metric::Avg(c) => format!("AVERAGE({tab}{})", cq(&t.cols[*c].name)),
            Metric::Min(c) => format!("MIN({tab}{})", cq(&t.cols[*c].name)),
            Metric::Max(c) => format!("MAX({tab}{})", cq(&t.cols[*c].name)),
            Metric::Median(c) => format!("MEDIAN({tab}{})", cq(&t.cols[*c].name)),
            Metric::Rate(c, l) => format!("VAR everyone = COUNTROWS({tab}) RETURN IF(NOT ISBLANK(everyone), DIVIDE(CALCULATE(COUNTROWS({tab}), KEEPFILTERS({})) + 0, everyone))", filter(t, *c, *l)),
        }
    }

    /// The largest number this can come to, whatever is filtered.
    pub fn most(&self, t: &Table) -> f64 {
        match self {
            Metric::Count => t.rows as f64,
            Metric::Share | Metric::Rate(..) => 1.0,
            Metric::Sum(c) => t.cols[*c].num.iter().filter(|v| !v.is_nan()).map(|v| v.abs()).sum(),
            Metric::Avg(c) | Metric::Min(c) | Metric::Max(c) | Metric::Median(c) => t.cols[*c].num.iter().filter(|v| !v.is_nan()).fold(0.0, |a, v| a.max(v.abs())),
        }
    }

    /// The overall figure as Power BI shows it in a table.
    pub fn shown(&self, t: &Table) -> String {
        let places = match self {
            Metric::Rate(..) | Metric::Share => return "100%".into(),
            Metric::Count | Metric::Sum(_) => 0,
            _ if self.coarse(t) => 0,
            _ => 2,
        };
        format!("{}{}", self.money(t), written(self.eval(t, &[]), places, region()))
    }

    /// An average so large that its decimals are clutter.
    pub fn coarse(&self, t: &Table) -> bool {
        matches!(self, Metric::Avg(_) | Metric::Median(_)) && self.eval(t, &[]).abs() >= 1000.0
    }

    /// Whether the number is a percentage already, as in 46 for 46%.
    pub fn percent(&self, t: &Table) -> bool {
        matches!(self, Metric::Avg(c) | Metric::Min(c) | Metric::Max(c) | Metric::Median(c) if t.cols[*c].percent)
    }

    pub fn format(&self, t: &Table) -> String {
        match self {
            _ if self.percent(t) => "0.0\\%".into(),
            Metric::Avg(_) | Metric::Median(_) if self.coarse(t) => format!("{}#,0", self.money(t)),
            Metric::Min(_) | Metric::Max(_) => format!("{}#,0.##", self.money(t)),
            Metric::Median(_) => format!("{}#,0.00", self.money(t)),
            Metric::Count | Metric::Share => "#,0".into(),
            Metric::Sum(_) => format!("{}#,0", self.money(t)),
            Metric::Avg(_) => format!("{}#,0.00", self.money(t)),
            Metric::Rate(..) => "0%".into(),
        }
    }

    /// The number itself, worked out here from the file.
    pub fn eval(&self, t: &Table, filters: &[Filter]) -> f64 {
        let (mut n, mut sum, mut hit) = (0usize, 0.0, 0usize);
        if let Metric::Min(c) | Metric::Max(c) | Metric::Median(c) = self {
            let mut v: Vec<f64> = (0..t.rows).filter(|&r| filters.iter().all(|f| keeps(t, f, r))).map(|r| t.cols[*c].num[r]).filter(|v| !v.is_nan()).collect();
            v.sort_by(f64::total_cmp);
            let k = v.len();
            return match (self, k) {
                (_, 0) => 0.0,
                (Metric::Min(_), _) => v[0],
                (Metric::Max(_), _) => v[k - 1],
                _ => (v[(k - 1) / 2] + v[k / 2]) / 2.0,
            };
        }
        for r in 0..t.rows {
            if !filters.iter().all(|f| keeps(t, f, r)) {
                continue;
            }
            match self {
                Metric::Count | Metric::Share => n += 1,
                Metric::Sum(c) | Metric::Avg(c) => {
                    let v = t.cols[*c].num[r];
                    if !v.is_nan() {
                        n += 1;
                        sum += v;
                    }
                }
                Metric::Rate(c, l) => {
                    n += 1;
                    let code = t.cols[*c].codes[r];
                    hit += usize::from(code != NONE && code == *l as u32);
                }
                _ => {}
            }
        }
        let d = n.max(1) as f64;
        match self {
            Metric::Count => n as f64,
            Metric::Share => n as f64 / t.rows as f64,
            Metric::Sum(_) => sum,
            Metric::Rate(..) => hit as f64 / d,
            _ => sum / d,
        }
    }
}

pub fn currency(name: &str) -> &'static str {
    let u = name.to_uppercase();
    let has = |w: &str| u.split(|c: char| !c.is_alphanumeric()).any(|x| x == w);
    if u.contains('$') || has("USD") {
        "$"
    } else if u.contains('₹') || has("INR") || has("RS") || has("RUPEES") {
        "₹"
    } else if u.contains('€') || has("EUR") {
        "€"
    } else if u.contains('£') || has("GBP") {
        "£"
    } else {
        ""
    }
}

pub fn tq(table: &str) -> String {
    format!("'{}'", table.replace('\'', "''"))
}

pub fn cq(column: &str) -> String {
    format!("[{}]", column.replace(']', "]]"))
}

pub fn dq(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// `'Shop'[Gender] = "Female"`.
pub fn filter(t: &Table, col: usize, level: usize) -> String {
    let c = &t.cols[col];
    let v = if c.kind == Kind::Text { dq(&c.levels[level]) } else { c.levels[level].clone() };
    format!("{}{} = {v}", tq(&t.name), cq(&c.name))
}

impl Value {
    pub fn parse(t: &Table, inner: &str) -> Result<Value> {
        let (body, format) = match inner.rsplit_once('|') {
            Some((b, f)) => (b.trim(), f.trim().to_string()),
            None => (inner.trim(), String::new()),
        };
        if let Some(rest) = body.strip_prefix("change ") {
            let (m, over) = rest.split_once(" over ").ok_or_else(|| anyhow!("a change reads {{change sum:Amount over Date 12 months}}"))?;
            let mut w = over.trim().rsplitn(3, ' ');
            let (Some(_), Some(Ok(n)), Some(col)) = (w.next(), w.next().map(|n| n.parse::<i64>()), w.next()) else { bail!("\"{over}\" should read Date 12 months") };
            let c = t.find(col)?;
            if t.cols[c].role != crate::data::Role::Time {
                bail!("{} is not a date, so nothing can change over it", t.cols[c].name);
            }
            return Ok(Value { metric: Metric::parse(t, m)?, filters: vec![], format: "+%".into(), change: Some((c, n.clamp(1, 60))) });
        }
        let (m, cond) = match body.to_lowercase().find(" where ") {
            Some(i) => (&body[..i], Some(&body[i + 7..])),
            None => (body, None),
        };
        let metric = Metric::parse(t, m)?;
        let mut filters = vec![];
        let mut tests: Vec<String> = vec![];
        for piece in cond.map(|c| c.split(" and ").collect::<Vec<_>>()).unwrap_or_default() {
            // "Rating=4.5 and above and Region=North": only what starts with a column begins a new condition.
            let fresh = piece.find(['=', '<', '>']).is_some_and(|i| t.find(&piece[..i]).is_ok());
            match tests.last_mut() {
                Some(l) if !fresh && parse_filter(t, piece).is_err() && !piece.contains(['=', '<', '>']) => *l += &format!(" and {piece}"),
                _ => tests.push(piece.into()),
            }
        }
        for c in &tests {
            filters.push(parse_filter(t, c)?);
        }
        let format = if !format.is_empty() {
            format
        } else {
            match &metric {
                Metric::Count => "#",
                _ if metric.percent(t) => "pc",
                Metric::Sum(_) => "$",
                Metric::Avg(_) | Metric::Median(_) if metric.coarse(t) => "$",
                Metric::Avg(_) | Metric::Median(_) => "$2",
                Metric::Min(_) | Metric::Max(_) => "$",
                _ => "%",
            }
            .to_string()
        };
        if !["#", "%", "%1", "$", "$2", "1", "2", "k", "ten", "Ten", "pc"].contains(&format.as_str()) {
            bail!("\"{format}\" is not a format; use #, %, %1, $, $2, 1, 2, k or ten");
        }
        Ok(Value { metric, filters, format, change: None })
    }

    pub fn eval(&self, t: &Table) -> f64 {
        if let Some((c, n)) = self.change {
            let (now, then) = (self.metric.eval(t, &[(c, Test::Recent(n, 0))]), self.metric.eval(t, &[(c, Test::Recent(n, n))]));
            return if then == 0.0 { 0.0 } else { now / then - 1.0 };
        }
        self.metric.eval(t, &self.filters)
    }

    /// The number as a DAX expression.
    pub fn dax(&self, t: &Table) -> String {
        let base = cq(&self.metric.name(t));
        if let Some((c, n)) = self.change {
            let part = |back| format!("CALCULATE({base}, {})", filter_dax(t, &(c, Test::Recent(n, back))));
            return format!("(DIVIDE({}, {}, 1) - 1)", part(0), part(n));
        }
        if self.filters.is_empty() {
            return if self.metric == Metric::Share { "1".into() } else { base };
        }
        let f: Vec<String> = self.filters.iter().map(|f| filter_dax(t, f)).collect();
        let calc = format!("CALCULATE({base}, {})", f.join(", "));
        if self.metric == Metric::Share {
            format!("DIVIDE({calc}, {base})")
        } else {
            format!("({calc} + 0)")
        }
    }

    pub fn text(&self, t: &Table) -> String {
        let v = self.eval(t);
        let m = self.metric.money(t);
        let say = |v: f64, places: usize| written(v, places, region());
        match self.format.as_str() {
            "#" => say(v, 0),
            "pc" => format!("{}%", say(v, 1)),
            // Rounding may not turn a few into none, or nearly all into all.
            "%" if v > 0.0 && v < 0.005 => "under 1%".into(),
            "%" if (0.995..1.0).contains(&v) => "over 99%".into(),
            "%" => format!("{}%", say(v * 100.0, 0)),
            "%1" => format!("{}%", say(v * 100.0, 1)),
            "+%" => match say(v.abs() * 100.0, 0).as_str() {
                "0" => "no change".into(),
                n => format!("{} {n}%", if v > 0.0 { "up" } else { "down" }),
            },
            "$" => format!("{m}{}", say(v, 0)),
            "$2" => format!("{m}{}", say(v, 2)),
            "1" => say(v, 1),
            "2" => say(v, 2),
            "k" if v >= 1e6 => format!("{m}{}M", say(v / 1e6, 1)),
            "k" if v >= 1e3 => format!("{m}{}K", say(v / 1e3, 0)),
            "k" => format!("{m}{}", say(v, 0)),
            f => {
                let w = if v == 0.0 {
                    "none"
                } else if v >= 1.0 {
                    "all"
                } else {
                    TENS[(v * 10.0).round() as usize]
                };
                if f == "Ten" {
                    cap(w)
                } else {
                    w.into()
                }
            }
        }
    }

    fn text_dax(&self, t: &Table) -> String {
        let x = self.dax(t);
        let m = self.metric.money(t);
        let pre = if m.is_empty() { String::new() } else { format!("{} & ", dq(m)) };
        let most = self.metric.most(t);
        let say = |x: &str, places: usize, most: f64| written_dax(x, places, most, region());
        let local = region().name.map(|n| format!(", \"{n}\"")).unwrap_or_default();
        match self.format.as_str() {
            "#" => say(&x, 0, most),
            "pc" => format!("{} & \"%\"", say(&x, 1, most)),
            "%" => format!("SWITCH(TRUE(), {x} > 0 && {x} < 0.005, \"under 1%\", {x} >= 0.995 && {x} < 1, \"over 99%\", FORMAT({x}, \"0%\"))"),
            "%1" => format!("FORMAT({x}, \"0.0%\"{local})"),
            "+%" => format!("VAR moved_by = ROUND({x} * 100, 0) RETURN IF(moved_by = 0, \"no change\", IF(moved_by > 0, \"up \", \"down \") & {} & \"%\")", say("ABS(moved_by)", 0, 0.0)),
            "$" => format!("{pre}{}", say(&x, 0, most)),
            "$2" => format!("{pre}{}", say(&x, 2, most)),
            "1" => say(&x, 1, most),
            "2" => say(&x, 2, most),
            "k" => format!("{pre}SWITCH(TRUE(), {x} >= 1000000, {} & \"M\", {x} >= 1000, {} & \"K\", {})", say(&format!("{x} / 1000000"), 1, 0.0), say(&format!("{x} / 1000"), 0, 0.0), say(&x, 0, 0.0)),
            f => {
                let w = |s: &str| dq(&if f == "Ten" { cap(s) } else { s.to_string() });
                let steps: Vec<String> = TENS.iter().enumerate().map(|(i, s)| format!("{i}, {}", w(s))).collect();
                format!("SWITCH(TRUE(), {x} = 0, {}, {x} >= 1, {}, SWITCH(ROUND({x} * 10, 0), {}))", w("none"), w("all"), steps.join(", "))
            }
        }
    }
}

pub fn thousands(v: f64, places: usize) -> String {
    let p = 10f64.powi(places as i32);
    let s = format!("{:.*}", places, (v.abs() * p + 1e-9).round() / p);
    let (int, frac) = match s.split_once('.') {
        Some((a, b)) => (a.to_string(), format!(".{b}")),
        None => (s.clone(), String::new()),
    };
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    let zero = s.chars().all(|c| c == '0' || c == '.');
    format!("{}{out}{frac}", if v < 0.0 && !zero { "-" } else { "" })
}

fn parts(t: &Table, text: &str) -> Result<Vec<Part>> {
    let mut out = vec![];
    let mut rest = text;
    while let Some(i) = rest.find('{') {
        let end = rest[i..].find('}').ok_or_else(|| anyhow!("a {{ is never closed in: {text}"))? + i;
        if i > 0 {
            out.push(Part::Text(rest[..i].into()));
        }
        let v = Value::parse(t, &rest[i + 1..end])?;
        rest = &rest[end + 1..];
        // The writer may have put the sign there already.
        if v.format == "pc" {
            rest = rest.strip_prefix('%').unwrap_or(rest);
        }
        out.push(Part::Value(v));
    }
    if !rest.is_empty() {
        out.push(Part::Text(rest.into()));
    }
    Ok(out)
}

fn sentence_dax(t: &Table, text: &str) -> Result<String> {
    let p = parts(t, text)?;
    if p.is_empty() {
        return Ok("\"\"".into());
    }
    let each = p.iter().map(|p| match p {
        Part::Text(s) => dq(s),
        Part::Value(v) if v.change.is_some() => format!("({})", v.text_dax(t)),
        Part::Value(v) => v.text_dax(t),
    });
    Ok(each.collect::<Vec<_>>().join(" & "))
}

fn sentence(t: &Table, text: &str) -> Result<String> {
    let p = parts(t, text)?;
    Ok(p.iter()
        .map(|p| match p {
            Part::Text(s) => s.clone(),
            Part::Value(v) => v.text(t),
        })
        .collect())
}

enum Side {
    Number(f64),
    Value(Value),
}

/// `{count where Gender=Female} > 0`, as (left, operator, right).
fn condition(t: &Table, s: &str) -> Result<(Side, &'static str, Side)> {
    for op in ["<=", ">=", "<>", "<", ">", "="] {
        // Look outside the braces: a filter inside them has its own "=".
        let mut depth = 0;
        for (i, c) in s.char_indices() {
            depth += i32::from(c == '{') - i32::from(c == '}');
            if depth == 0 && s[i..].starts_with(op) {
                return Ok((Side::parse(t, &s[..i])?, op, Side::parse(t, &s[i + op.len()..])?));
            }
        }
    }
    bail!("\"{s}\" should compare two things, as in {{count where Gender=Female}} > 0")
}

impl Side {
    fn parse(t: &Table, s: &str) -> Result<Side> {
        let s = s.trim();
        if let Some(inner) = s.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            return Ok(Side::Value(Value::parse(t, inner)?));
        }
        s.parse().map(Side::Number).map_err(|_| anyhow!("\"{s}\" is neither a number nor a {{placeholder}}"))
    }
    fn eval(&self, t: &Table) -> f64 {
        match self {
            Side::Number(n) => *n,
            Side::Value(v) => v.eval(t),
        }
    }
    fn dax(&self, t: &Table) -> String {
        match self {
            Side::Number(n) => n.to_string(),
            Side::Value(v) => v.dax(t),
        }
    }
}

impl Live {
    fn fields(&self) -> (&str, &[String], Option<&str>) {
        match self {
            Live::Plain(s) => (s, &[], None),
            Live::Guarded { text, when, otherwise } => (text, when, otherwise.as_deref()),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.fields().0.trim().is_empty()
    }

    pub fn source(&self) -> &str {
        self.fields().0
    }

    /// True when the sentence is calculated rather than typed.
    pub fn moves(&self) -> bool {
        let (text, when, _) = self.fields();
        text.contains('{') || !when.is_empty()
    }

    /// What the reader sees, worked out here from the file. Errors name the mistake.
    pub fn eval(&self, t: &Table) -> Result<String> {
        let (text, when, other) = self.fields();
        let fallback = sentence(t, other.unwrap_or(""))?; // a broken fallback should be found now, not on the day it is needed
        for w in when {
            let (a, op, b) = condition(t, w)?;
            let (a, b) = (a.eval(t), b.eval(t));
            let holds = match op {
                "<=" => a <= b,
                ">=" => a >= b,
                "<>" => a != b,
                "<" => a < b,
                ">" => a > b,
                _ => a == b,
            };
            if !holds {
                return Ok(fallback);
            }
        }
        sentence(t, text)
    }

    /// The whole sentence as one DAX expression.
    pub fn dax(&self, t: &Table) -> Result<String> {
        let (text, when, other) = self.fields();
        let main = sentence_dax(t, text)?;
        if !self.moves() {
            return Ok(main);
        }
        let here = self.present(t)?;
        let body = if when.is_empty() && here.is_empty() {
            main
        } else {
            let mut c = here;
            for w in when {
                let (a, op, b) = condition(t, w)?;
                c.push(format!("{} {op} {}", a.dax(t), b.dax(t)));
            }
            format!("IF({}, {main}, {})", c.join(" && "), sentence_dax(t, other.unwrap_or(""))?)
        };
        Ok(format!("IF(ISBLANK({}), \"\", {body})", cq(&Metric::Count.name(t))))
    }

    /// What to say when the groups the sentence is about are filtered out, unless the writer said so.
    pub fn or(&self, other: &str) -> Live {
        match self {
            Live::Plain(text) if text.contains(" where ") => Live::Guarded { text: text.clone(), when: vec![], otherwise: Some(other.into()) },
            Live::Guarded { text, when, otherwise: None } => Live::Guarded { text: text.clone(), when: when.clone(), otherwise: Some(other.into()) },
            x => x.clone(),
        }
    }

    /// Conditions that the groups named in the sentence are among the rows in view. Without them a filter
    /// turns "Laptops average 37,000" into "Laptops average 0".
    fn present(&self, t: &Table) -> Result<Vec<String>> {
        let (text, when, _) = self.fields();
        let mut values: Vec<Value> = parts(t, text)?.into_iter().filter_map(|p| if let Part::Value(v) = p { Some(v) } else { None }).collect();
        for w in when {
            let (a, _, b) = condition(t, w)?;
            values.extend([a, b].into_iter().filter_map(|s| if let Side::Value(v) = s { Some(v) } else { None }));
        }
        let mut out: Vec<String> = vec![];
        for v in values {
            let f: Vec<&Filter> = v.filters.iter().filter(|f| !matches!(f.1, Test::Recent(..))).collect();
            if f.is_empty() || Metric::Count.eval(t, &v.filters) == 0.0 {
                continue;
            }
            let keep: Vec<String> = f.iter().map(|f| format!("KEEPFILTERS({})", filter_dax(t, f))).collect();
            let c = format!("NOT ISEMPTY(CALCULATETABLE({}, {}))", tq(&t.name), keep.join(", "));
            if !out.contains(&c) {
                out.push(c);
            }
        }
        Ok(out)
    }

    /// Every metric the sentence needs a measure for.
    pub fn metrics(&self, t: &Table) -> Result<Vec<Metric>> {
        let (text, when, other) = self.fields();
        let mut out = vec![];
        for s in std::iter::once(text).chain(other) {
            for p in parts(t, s)? {
                if let Part::Value(v) = p {
                    out.push(v.metric);
                }
            }
        }
        for w in when {
            let (a, _, b) = condition(t, w)?;
            for s in [a, b] {
                if let Side::Value(v) = s {
                    out.push(v.metric);
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// 400 orders: a quarter from women, none of whom subscribes; four in ten men do.
    pub fn shop() -> Table {
        static N: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!("tm_{}_{}.csv", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let mut f = std::fs::File::create(&p).unwrap();
        writeln!(f, "Order ID,Gender,Subscribed,Season,Item,State,Spend (USD),Rating").unwrap();
        let seasons = ["Spring", "Summer", "Fall", "Winter"];
        for i in 0..400 {
            let men = i % 4 != 0;
            let sub = men && i % 5 < 2;
            let (g, s) = (if men { "Male" } else { "Female" }, if sub { "Yes" } else { "No" });
            let (spend, rating) = (20 + (i * 37) % 80, 2.5 + ((i * 13) % 25) as f64 / 10.0);
            writeln!(f, "{i},{g},{s},{},Item {},State {},{spend},{rating}", seasons[(i / 7) % 4], i % 23, i % 31).unwrap();
        }
        drop(f);
        let t = Table::load(&p, None).unwrap();
        std::fs::remove_file(p).ok();
        t
    }

    #[test]
    fn a_sentence_is_worked_out_and_compiled() {
        let t = shop();
        assert!(Live::from("{Ten} no").eval(&t).is_err());
        let l = Live::from("{count where Gender=Female} women, {rate:Subscribed where Gender=Male|%} of men");
        assert_eq!(l.eval(&t).unwrap(), "100 women, 40% of men");
        let d = l.dax(&t).unwrap();
        assert!(d.starts_with("IF(ISBLANK([Orders])") && d.contains("CALCULATE([Orders], '"), "{d}");
        assert_eq!(Live::from("{rate:Subscribed where Gender=Male|Ten} men").eval(&t).unwrap(), "Four in ten men");
    }

    #[test]
    fn a_claim_gives_way_when_it_is_false() {
        let t = shop();
        let claim = |who: &str| Live::Guarded { text: "None.".into(), when: vec![format!("{{rate:Subscribed where Gender={who}}} = 0")], otherwise: Some("{rate:Subscribed|%} overall".into()) };
        assert_eq!(claim("Female").eval(&t).unwrap(), "None.");
        assert_eq!(claim("Male").eval(&t).unwrap(), "30% overall");
    }

    #[test]
    fn a_sentence_gives_way_when_its_group_is_filtered_out() {
        let t = shop();
        let l = Live::from("Women spend {avg:Spend (USD) where Gender=Female}").or("Spend by gender");
        let d = l.dax(&t).unwrap();
        assert!(d.contains("NOT ISEMPTY(CALCULATETABLE(") && d.contains("KEEPFILTERS(") && d.ends_with("\"Spend by gender\"))"), "{d}");
        assert!(l.eval(&t).unwrap().starts_with("Women spend $"));
        assert!(!Live::from("{count} orders").dax(&t).unwrap().contains("ISEMPTY"));
    }

    #[test]
    fn numbers_can_be_split_at_a_point() {
        let t = shop();
        let l = Live::from("{count where Spend (USD)>=60} and {count where Spend (USD)<60}");
        let n: usize = l.eval(&t).unwrap().split(" and ").map(|x| x.parse::<usize>().unwrap()).sum();
        assert_eq!(n, 400);
        assert!(l.dax(&t).unwrap().contains("[Spend (USD)] >= 60"));
        assert!(Live::from("{count where Gender>=3}").eval(&t).unwrap_err().to_string().contains("not a number"));
    }

    #[test]
    fn periods_are_compared_by_whole_months() {
        let f = std::env::temp_dir().join(format!("tm_months_{}.csv", std::process::id()));
        // Ten a month in 2023, fifteen a month in 2024, and a few days of January 2025 that must not count.
        let mut rows = String::new();
        for (y, n) in [(2023, 10), (2024, 15)] {
            for m in 1..=12 {
                (0..n).for_each(|d| rows += &format!("{y}-{m:02}-{:02},2\n", d % 28 + 1));
            }
        }
        rows += "2025-01-03,2\n";
        std::fs::write(&f, format!("Sold On,Amount\n{rows}")).unwrap();
        let t = Table::load(&f, None).unwrap();
        std::fs::remove_file(f).ok();
        let l = Live::from("{sum:Amount where Sold On=last 12 months|#}, {change sum:Amount over Sold On 12 months}, {median:Amount|#}");
        assert_eq!(l.eval(&t).unwrap(), "360, up 50%, 2");
        assert!(l.dax(&t).unwrap().contains("EOMONTH"));
    }

    #[test]
    fn mistakes_are_explained() {
        let t = shop();
        let e = Live::from("{count where Sex=Female}").eval(&t).unwrap_err().to_string();
        assert!(e.contains("no column") && e.contains("Gender"), "{e}");
        let e = Live::from("{count where Gender=Woman}").eval(&t).unwrap_err().to_string();
        assert!(e.contains("Male") && e.contains("Female"), "{e}");
    }

    #[test]
    fn a_measure_never_takes_a_column_name() {
        let mut t = shop();
        t.names.insert("rate:Subscribed=Yes".into(), "Subscribed".into());
        assert_eq!(Metric::parse(&t, "rate:Subscribed").unwrap().name(&t), "Subscribed (measure)");
    }

    #[test]
    fn rounding_never_claims_none_or_all() {
        let f = std::env::temp_dir().join(format!("tm_round_{}.csv", std::process::id()));
        std::fs::write(&f, format!("Won,Team\n{}", (0..1000).map(|i| format!("{},{}\n", if i < 2 || (i >= 500 && i != 999) { "Yes" } else { "No" }, if i < 500 { "A" } else { "B" })).collect::<String>())).unwrap();
        let t = Table::load(&f, None).unwrap();
        std::fs::remove_file(f).ok();
        assert_eq!(Live::from("{rate:Won where Team=A}, {rate:Won where Team=B}").eval(&t).unwrap(), "under 1%, over 99%");
    }

    #[test]
    fn numbers_are_written_as_people_here_write_them() {
        let india = Region::of(".", ",", "3;2;0");
        for (v, places, want) in [(18759917.0, 0, "1,87,59,917"), (233081.0, 0, "2,33,081"), (-105000.5, 1, "-1,05,000.5"), (5200.0, 0, "5,200"), (917.0, 0, "917"), (1234567890.0, 0, "1,23,45,67,890")] {
            assert_eq!(written(v, places, &india), want);
        }
        let d = written_dax("[Revenue]", 0, 18759917.0, &india);
        assert!(d.contains(r##"ABS(shown_n) < 10000000, "#\,##\,##0""##) && d.contains(r##""#\,##\,##\,##0""##), "{d}");
        assert_eq!(written_dax("[Orders]", 0, 5200.0, &india), "FORMAT([Orders], \"#,0\")");
        let german = Region::of(",", ".", "3;0");
        assert_eq!(written(1234567.5, 1, &german), "1.234.567,5");
        assert_eq!(written_dax("[x]", 1, 1e9, &german), "FORMAT([x], \"#,0.0\", \"de-DE\")");
        assert_eq!(Region::of(",", "\u{202f}", "3;0").name, Some("fr-FR"));
        assert_eq!(Region::of(".", ",", "3;0"), Region::ENGLISH);
    }

    #[test]
    fn a_number_is_sorted_into_ranges_people_would_choose() {
        let f = std::env::temp_dir().join(format!("tm_ranges_{}.csv", std::process::id()));
        let rows: String = (0..2000).map(|i| format!("{},{:.2},{}\n", 18 + i % 53, 4.5 + (i * 7 % 600) as f64 / 100.0, if i % 50 == 0 { String::new() } else { (i * 13 % 901).to_string() })).collect();
        std::fs::write(&f, format!("Age,CGPA,Points\n{rows}")).unwrap();
        let mut t = Table::load(&f, None).unwrap();
        std::fs::remove_file(f).ok();
        let age = add_ranges(&mut t, 0, None).unwrap();
        assert_eq!(t.cols[age].levels, ["under 30", "30 to 39", "40 to 49", "50 to 59", "60 or more"]);
        let cgpa = add_ranges(&mut t, 1, Some(8.0)).unwrap();
        assert!(t.cols[cgpa].levels.contains(&"8 to 9".to_string()), "{:?}", t.cols[cgpa].levels);
        let points = add_ranges(&mut t, 2, None).unwrap();
        for c in [age, cgpa, points] {
            let x = &t.cols[c];
            assert_eq!(x.counts.iter().sum::<usize>() + x.missing, 2000, "{}", x.name);
            let (src, from) = x.of.clone().unwrap();
            for r in 0..2000 {
                let (v, code) = (t.cols[src].num[r], x.codes[r]);
                assert_eq!(v.is_nan(), code == NONE);
                if code != NONE {
                    assert!(v >= from[code as usize] && from.get(code as usize + 1).is_none_or(|n| v < *n), "{} {v}", x.name);
                }
            }
        }
        assert_eq!(t.cols[points].missing, 40);
        assert_eq!(add_ranges(&mut t, 0, None), None, "never twice");
    }

    #[test]
    fn numbers_read_well() {
        assert_eq!(thousands(233081.0, 0), "233,081");
        assert_eq!(thousands(59.764, 2), "59.76");
        assert_eq!(thousands(-1234.5, 1), "-1,234.5");
        assert_eq!(thousands(0.0, 0), "0");
    }
}
