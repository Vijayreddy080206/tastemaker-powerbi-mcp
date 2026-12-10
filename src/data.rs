//! Reads a CSV or Excel file and works out what each column is for.
use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Code of a missing value in a grouping column.
pub const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Int,
    Float,
    Date,
    Text,
}

/// What a column can do in a report.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Names a row. Never charted.
    Id,
    Time,
    /// A number that makes sense added up (revenue, units).
    Amount,
    /// A number that only makes sense averaged (age, rating, price).
    Score,
    /// Yes or no.
    Flag,
    Dim,
    /// Groups with a natural order (seasons, sizes).
    Ordinal,
    Geo,
    /// Free text. Never charted.
    Text,
}

#[derive(Clone, Debug)]
pub struct Column {
    pub name: String,
    /// The header exactly as it stands in the file.
    pub source: String,
    pub kind: Kind,
    pub role: Role,
    /// Numbers, or days since 1970 for a date. NaN when missing; empty for text.
    pub num: Vec<f64>,
    /// Index into `levels`, or NONE. Empty when the column cannot group rows.
    pub codes: Vec<u32>,
    pub levels: Vec<String>,
    pub counts: Vec<usize>,
    pub missing: usize,
    pub distinct: usize,
    /// For a flag: the level that means yes.
    pub yes: Option<String>,
    /// Dates written day first.
    pub dmy: bool,
    /// Values that are not numbers in a column that mostly is.
    pub odd: Vec<String>,
    /// For dates: the last complete month in the data, as months since year zero.
    pub last_month: i64,
    /// For a column worked out from others: the Power Query expression that makes it.
    pub made: Option<String>,
    /// For a number sorted into ranges: the column of that number, and where each range begins.
    pub of: Option<(usize, Vec<f64>)>,
    /// The currency sign in front of its values or in its name.
    pub money: &'static str,
    /// Whether 46 means 46%.
    pub percent: bool,
    /// Numbers written with signs or among other things: Power Query has to clean them.
    pub messy: bool,
}

impl Column {
    /// The name as a reader would write it: "Internship_Experience" is "Internship experience".
    pub fn label(&self) -> String {
        if let Some(n) = self.name.strip_suffix(" (main)") {
            return cap(&plain(n));
        }
        if self.name.contains('_') {
            cap(&plain(&self.name))
        } else {
            self.name.clone()
        }
    }
    /// Whether it comes from the file, whole or in part, rather than being worked out.
    pub fn real(&self) -> bool {
        self.made.is_none() || self.name.ends_with(" (main)")
    }
    pub fn groups(&self) -> bool {
        self.levels.len() >= 2 && !matches!(self.role, Role::Id | Role::Text | Role::Time)
    }
    pub fn numeric(&self) -> bool {
        matches!(self.role, Role::Amount | Role::Score)
    }
    pub fn ordered(&self) -> bool {
        self.role == Role::Ordinal || (self.kind == Kind::Int && !self.levels.is_empty())
    }
}

#[derive(Clone, Debug)]
pub struct Table {
    pub name: String,
    pub path: PathBuf,
    pub sheet: Option<String>,
    pub delimiter: char,
    pub utf8: bool,
    pub rows: usize,
    pub cols: Vec<Column>,
    /// What one row is ("customer") and what many are ("customers").
    pub one: String,
    pub many: String,
    /// Rows that repeat an earlier row exactly.
    pub repeats: usize,
    /// Friendlier names for metrics, given by whoever writes the story.
    pub names: HashMap<String, String>,
}

/// Groups that have an order people expect.
const ORDERS: &[&[&str]] = &[
    &["spring", "summer", "fall", "autumn", "winter"],
    &["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"],
    &["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "sept", "oct", "nov", "dec"],
    &["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"],
    &["mon", "tue", "wed", "thu", "fri", "sat", "sun"],
    &["xxs", "xs", "s", "m", "l", "xl", "xxl", "xxxl"],
    &["extra small", "small", "medium", "large", "extra large"],
    &["very low", "low", "medium", "moderate", "high", "very high", "critical"],
    &["very poor", "poor", "fair", "average", "good", "very good", "excellent"],
    &["never", "rarely", "sometimes", "often", "always"],
    &["strongly disagree", "disagree", "neutral", "agree", "strongly agree"],
    &["daily", "weekly", "bi-weekly", "biweekly", "fortnightly", "monthly", "quarterly", "every 3 months", "half-yearly", "annually", "yearly"],
    &["q1", "q2", "q3", "q4"],
    &["bronze", "silver", "gold", "platinum", "diamond"],
    &["intern", "junior", "mid", "senior", "lead", "principal"],
];

/// Pairs of labels that mean the same thing and probably should have been one group.
const SAME: &[(&str, &str)] = &[("fortnightly", "bi-weekly"), ("fortnightly", "biweekly"), ("quarterly", "every 3 months"), ("annually", "yearly"), ("fall", "autumn"), ("usa", "united states"), ("uk", "united kingdom"), ("m", "male"), ("f", "female")];

const YES: &[&str] = &["yes", "y", "true", "1", "active", "churned", "placed", "approved", "accepted", "admitted", "paid", "passed", "won", "default", "delivered", "survived"];
const NO: &[&str] = &["no", "n", "false", "0", "inactive", "retained", "not placed", "rejected", "unpaid", "failed", "lost", "no default", "not delivered", "died"];

impl Table {
    pub fn load(path: &Path, sheet: Option<&str>) -> Result<Table> {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        let (mut head, rows, sheet, delimiter, utf8) = match ext.as_str() {
            "csv" | "tsv" | "txt" => read_csv(path)?,
            "xlsx" | "xls" | "xlsm" | "xlsb" | "ods" => read_sheet(path, sheet)?,
            _ => bail!("{} is not a CSV or Excel file", path.display()),
        };
        if rows.is_empty() {
            bail!("{} has a header but no rows", path.display());
        }
        for (i, h) in head.iter_mut().enumerate() {
            if h.trim().is_empty() {
                *h = format!("Column{}", i + 1);
            }
        }
        let n = rows.len();
        let mut seen = std::collections::HashSet::new();
        let repeats = rows.iter().filter(|r| !seen.insert(crate::style::hash(&r.join("\u{1f}")))).count();
        drop(seen);
        let mut cells: Vec<Vec<String>> = vec![Vec::with_capacity(n); head.len()];
        for row in rows {
            let mut it = row.into_iter();
            for c in cells.iter_mut() {
                c.push(it.next().map(|s| s.trim().to_string()).unwrap_or_default());
            }
        }
        let mut cols: Vec<Column> = vec![];
        let mut more: Vec<Column> = vec![];
        for (h, c) in head.into_iter().zip(cells) {
            // "Electronics|Cables|USB" is a path. Its first part is the group people mean.
            if c.iter().filter(|s| s.contains('|')).count() * 10 > c.len() * 8 {
                let mut x = infer(format!("{} (main)", h.trim()), c.iter().map(|s| s.split('|').next().unwrap_or("").trim().to_string()).collect());
                if (2..=60).contains(&x.levels.len()) {
                    x.made = Some(format!("let v = Record.Field(_, {}) in if v = null then null else Text.Trim(Text.BeforeDelimiter(v, \"|\"))", crate::live::dq(&h)));
                    more.push(x);
                }
            }
            cols.push(infer(h, c));
        }
        cols.extend(more);
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Data");
        let (one, many) = noun(&cols);
        Ok(Table { name: title_case(stem), path: path.to_path_buf(), sheet, delimiter, utf8, rows: n, cols, one, many, repeats, names: HashMap::new() })
    }

    pub fn find(&self, name: &str) -> Result<usize> {
        let want = name.trim().to_lowercase();
        self.cols.iter().position(|c| c.name.to_lowercase() == want).ok_or_else(|| {
            let all: Vec<_> = self.cols.iter().map(|c| c.name.as_str()).collect();
            anyhow!("there is no column \"{}\"; the columns are: {}", name.trim(), all.join(", "))
        })
    }

    /// The column of ranges made from a number.
    pub fn ranges(&self, col: usize) -> Option<usize> {
        self.cols.iter().position(|c| c.of.as_ref().is_some_and(|o| o.0 == col))
    }

    pub fn level(&self, col: usize, value: &str) -> Result<usize> {
        let c = &self.cols[col];
        let want = value.trim().to_lowercase();
        c.levels.iter().position(|l| l.to_lowercase() == want).ok_or_else(|| {
            let some: Vec<_> = c.levels.iter().take(12).map(|s| s.as_str()).collect();
            anyhow!("\"{}\" is not a value of {}; its values include: {}", value.trim(), c.name, some.join(", "))
        })
    }

    /// Things about the data a careful analyst would mention.
    pub fn notes(&self) -> Vec<String> {
        let mut out = vec![];
        let g: Vec<&Column> = self.cols.iter().filter(|c| c.groups()).collect();
        for (i, a) in g.iter().enumerate() {
            for b in g.iter().skip(i + 1) {
                if a.levels.len() == b.levels.len() && one_to_one(a, b) {
                    out.push(format!("\"{}\" and \"{}\" hold the same information in every row. Show only one.", a.name, b.name));
                }
            }
        }
        for a in &g {
            for (x, y) in SAME {
                let has = |v: &str| a.levels.iter().find(|l| l.to_lowercase() == v);
                if let (Some(p), Some(q)) = (has(x), has(y)) {
                    out.push(format!("In \"{}\", \"{}\" and \"{}\" mean the same thing but are counted apart.", a.name, p, q));
                }
            }
        }
        for c in self.cols.iter().filter(|c| c.numeric()) {
            // A few negative ages among thousands of positive ones are typing errors or codes for "unknown".
            let below = c.num.iter().filter(|v| **v < 0.0).count();
            if below > 0 && below * 20 < self.rows {
                out.push(format!("\"{}\" is negative in {below} row{}, which looks like a mistake.", c.name, if below == 1 { "" } else { "s" }));
            }
            let low = c.name.to_lowercase();
            let over = c.num.iter().filter(|v| **v > 100.0).count();
            if (low.contains("percent") || low.contains('%')) && over > 0 && over * 5 < self.rows {
                out.push(format!("\"{}\" is above 100 in {over} row{}.", c.name, if over == 1 { "" } else { "s" }));
            }
        }
        for c in &self.cols {
            if c.missing * 20 > self.rows {
                out.push(format!("\"{}\" is empty in {:.0}% of rows.", c.name, 100.0 * c.missing as f64 / self.rows as f64));
            }
        }
        out
    }
}

impl Table {
    /// Everything about the data that could mislead someone who trusts it: (how serious, what).
    pub fn audit(&self) -> Vec<(&'static str, String)> {
        let mut out: Vec<(&'static str, String)> = vec![];
        if self.repeats > 0 {
            out.push(("serious", format!("{} {} an earlier row exactly. Totals count {} twice.", some(self.repeats, "row"), if self.repeats == 1 { "repeats" } else { "repeat" }, if self.repeats == 1 { "it" } else { "them" })));
        }
        for c in &self.cols {
            if !c.odd.is_empty() {
                out.push(("serious", format!("\"{}\" holds numbers, but also: {}. {}", c.name, c.odd.join(", "), if c.messy { "Reports built here count those as empty." } else { "Until that is cleaned, it cannot be added up." })));
            }
            if c.role == Role::Id && c.distinct + c.missing < self.rows {
                let again = self.rows - c.distinct - c.missing;
                out.push(("serious", format!("\"{}\" names each row, but {} an identifier used before. If each should be counted once, remove the copies first.", c.name, some(again, "row") + if again == 1 { " repeats" } else { " repeat" })));
            }
            if c.distinct <= 1 && self.rows > 1 {
                out.push(("minor", format!("\"{}\" has the same value in every row, so it tells nothing.", c.name)));
            }
            // "north", "North " and "NORTH" were meant to be one.
            let mut like: HashMap<String, Vec<&String>> = HashMap::new();
            for l in c.levels.iter().filter(|_| c.kind == Kind::Text) {
                like.entry(l.to_lowercase().chars().filter(|x| x.is_alphanumeric()).collect()).or_default().push(l);
            }
            let mut twins: Vec<String> = like.into_iter().filter(|(k, v)| !k.is_empty() && v.len() > 1).map(|(_, v)| v.iter().map(|s| format!("{s:?}")).collect::<Vec<_>>().join(" and ")).collect();
            twins.sort();
            if !twins.is_empty() {
                out.push(("serious", format!("In \"{}\", these are probably the same group: {}.", c.name, twins[..twins.len().min(5)].join("; "))));
            }
            if c.numeric() && c.levels.is_empty() {
                let mut v: Vec<f64> = c.num.iter().copied().filter(|v| !v.is_nan()).collect();
                v.sort_by(f64::total_cmp);
                if v.len() >= 50 {
                    let (q1, q3) = (v[v.len() / 4], v[v.len() * 3 / 4]);
                    let wide = 6.0 * (q3 - q1);
                    let far: Vec<f64> = v.iter().copied().filter(|x| wide > 0.0 && (*x > q3 + wide || *x < q1 - wide)).collect();
                    if !far.is_empty() && far.len() * 50 < v.len() {
                        out.push(("check", format!("{} value{} in \"{}\" {} far outside the usual range, such as {}. Right or typed wrong?", far.len(), if far.len() == 1 { "" } else { "s" }, c.name, if far.len() == 1 { "is" } else { "are" }, far.last().copied().unwrap_or_default())));
                    }
                }
            }
        }
        out.extend(self.notes().into_iter().map(|n| (if n.contains("negative") || n.contains("above 100") || n.contains("mean the same") { "serious" } else { "check" }, n)));
        out.sort_by_key(|x| ["serious", "check", "minor"].iter().position(|s| *s == x.0));
        out
    }
}

/// Whether two groupings split the rows in exactly the same way.
pub fn one_to_one(a: &Column, b: &Column) -> bool {
    let mut map: HashMap<u32, u32> = HashMap::new();
    for (&x, &y) in a.codes.iter().zip(&b.codes) {
        if x == NONE || y == NONE {
            if x != y {
                return false;
            }
            continue;
        }
        if *map.entry(x).or_insert(y) != y {
            return false;
        }
    }
    let mut seen: Vec<u32> = map.values().copied().collect();
    seen.sort_unstable();
    seen.dedup();
    seen.len() == map.len()
}

type Raw = (Vec<String>, Vec<Vec<String>>, Option<String>, char, bool);

fn read_csv(path: &Path) -> Result<Raw> {
    let bytes = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    let (text, utf8) = match std::str::from_utf8(bytes) {
        Ok(t) => (t.to_string(), true),
        Err(_) => (bytes.iter().map(|&b| b as char).collect(), false),
    };
    let first = text.lines().next().unwrap_or("");
    let delimiter = [',', ';', '\t', '|'].into_iter().max_by_key(|d| first.matches(*d).count()).unwrap_or(',');
    let mut r = csv::ReaderBuilder::new().delimiter(delimiter as u8).flexible(true).from_reader(text.as_bytes());
    let head = r.headers()?.iter().map(|s| s.to_string()).collect();
    let mut rows = vec![];
    for rec in r.records() {
        let rec = rec?;
        if rec.iter().any(|s| !s.trim().is_empty()) {
            rows.push(rec.iter().map(|s| s.to_string()).collect());
        }
    }
    Ok((head, rows, None, delimiter, utf8))
}

fn read_sheet(path: &Path, want: Option<&str>) -> Result<Raw> {
    use calamine::{open_workbook_auto, Data, Reader};
    let mut book = open_workbook_auto(path).with_context(|| format!("cannot open {}", path.display()))?;
    let names = book.sheet_names().to_vec();
    let name = match want {
        Some(w) => names.iter().find(|n| n.eq_ignore_ascii_case(w)).cloned().ok_or_else(|| anyhow!("no sheet \"{w}\"; the sheets are: {}", names.join(", ")))?,
        None => {
            let mut best = (0, String::new());
            for n in &names {
                if let Ok(r) = book.worksheet_range(n) {
                    let used = r.used_cells().count();
                    if used > best.0 {
                        best = (used, n.clone());
                    }
                }
            }
            best.1
        }
    };
    let range = book.worksheet_range(&name)?;
    let cell = |d: &Data| match d {
        Data::Empty | Data::Error(_) => String::new(),
        Data::String(s) => s.clone(),
        Data::Float(f) => f.to_string(),
        Data::Int(i) => i.to_string(),
        Data::Bool(b) => b.to_string(),
        Data::DateTime(t) => iso(t.as_f64().floor() as i64 - 25569),
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
    };
    let mut it = range.rows();
    let head = it.next().ok_or_else(|| anyhow!("sheet {name} is empty"))?.iter().map(cell).collect();
    let rows = it.map(|r| r.iter().map(cell).collect::<Vec<_>>()).filter(|r| r.iter().any(|s| !s.is_empty())).collect();
    Ok((head, rows, Some(name), ',', true))
}

/// A number as people type it: "\u{20b9}1,099", "64%", "Rs. 300".
fn amount(s: &str) -> Option<f64> {
    let s = s.trim().trim_start_matches("Rs.").trim_start_matches("Rs").trim_start_matches(['\u{20b9}', '$', '\u{20ac}', '\u{a3}']).trim_end_matches(['%', '\u{20ac}']).trim();
    number(s)
}

fn infer(source: String, cells: Vec<String>) -> Column {
    let empty = |s: &str| matches!(s.to_ascii_lowercase().as_str(), "" | "na" | "n/a" | "null" | "nan" | "-");
    let full: Vec<&String> = cells.iter().filter(|s| !empty(s)).collect();
    let good = full.iter().filter(|s| amount(s).is_some()).count();
    let signs = full.iter().any(|s| number(s).is_none());
    // A column is a number if all but a stray cell or two are.
    if good > 0 && signs && (full.len() - good) * 40 <= full.len() {
        let mut odd: Vec<String> = full.iter().filter(|s| amount(s).is_none()).map(|s| s.to_string()).collect();
        odd.sort();
        odd.dedup();
        odd.truncate(5);
        let money = ["\u{20b9}", "$", "\u{20ac}", "\u{a3}"].into_iter().find(|m| full[0].contains(m)).unwrap_or(if full[0].starts_with("Rs") { "\u{20b9}" } else { "" });
        let percent = full.iter().filter(|s| s.ends_with('%')).count() * 2 > full.len();
        let mut c = read(source, cells.iter().map(|s| amount(s).map(|v| v.to_string()).unwrap_or_default()).collect());
        (c.odd, c.percent, c.messy) = (odd, percent, true);
        if !money.is_empty() {
            c.money = money;
        }
        return c;
    }
    read(source, cells)
}

fn read(source: String, cells: Vec<String>) -> Column {
    let name = source.trim().to_string();
    let low = name.to_lowercase();
    let n = cells.len();
    let gone = |s: &str| matches!(s.to_ascii_lowercase().as_str(), "" | "na" | "n/a" | "null" | "nan" | "-");
    let present: Vec<&String> = cells.iter().filter(|s| !gone(s)).collect();
    let missing = n - present.len();
    let mut col = Column { name, source, kind: Kind::Text, role: Role::Text, num: vec![], codes: vec![], levels: vec![], counts: vec![], missing, distinct: 0, yes: None, dmy: false, odd: vec![], last_month: 0, made: None, of: None, money: "", percent: false, messy: false };
    if present.is_empty() {
        return col;
    }
    let mut freq: HashMap<&str, usize> = HashMap::new();
    for s in &present {
        *freq.entry(s.as_str()).or_default() += 1;
    }
    col.distinct = freq.len();

    // Numbers, then dates, then text.
    if present.iter().all(|s| number(s).is_some()) {
        col.num = cells.iter().map(|s| if gone(s) { f64::NAN } else { number(s).unwrap_or(f64::NAN) }).collect();
        col.money = crate::live::currency(&col.name);
        let (lo, hi) = col.num.iter().filter(|v| !v.is_nan()).fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
        col.percent = ["percent", "pct", "%"].iter().any(|w| low.contains(w)) && lo >= -100.0 && hi <= 100.0 && hi > 1.0;
        let whole = col.num.iter().filter(|v| !v.is_nan()).all(|v| v.fract() == 0.0) && !present.iter().any(|s| s.contains('.'));
        col.kind = if whole { Kind::Int } else { Kind::Float };
    } else if let Some(dmy) = day_first(&present) {
        if present.iter().all(|s| date(s, dmy).is_some()) {
            col.num = cells.iter().map(|s| date(s, dmy).map(|d| d as f64).unwrap_or(f64::NAN)).collect();
            col.kind = Kind::Date;
            col.role = Role::Time;
            let last = col.num.iter().copied().filter(|v| !v.is_nan()).fold(f64::MIN, f64::max) as i64;
            let whole = civil(last + 1).2 == 1;
            col.last_month = crate::live::month_of(last) - i64::from(!whole);
            col.dmy = dmy;
            return col;
        }
    }

    if col.kind == Kind::Text {
        let good = present.iter().filter(|s| number(s).is_some()).count();
        if good * 5 >= present.len() * 4 {
            let mut odd: Vec<String> = freq.keys().filter(|s| number(s).is_none()).take(5).map(|s| s.to_string()).collect();
            odd.sort();
            col.odd = odd;
        }
    }
    let words = ["id", "code", "number", "no", "no.", "uuid", "key"];
    let id_name = words.iter().any(|w| low == *w || low.ends_with(&format!(" {w}")) || low.ends_with(&format!("_{w}"))) || low.ends_with("id");
    if (id_name && col.distinct * 2 > n) || (col.kind != Kind::Float && n > 50 && col.distinct == n) {
        col.role = Role::Id;
        return col;
    }

    let mut levels: Vec<String> = vec![];
    let numeric = col.kind != Kind::Text;
    if (!numeric && col.distinct <= 400) || (col.kind == Kind::Int && col.distinct <= 12) {
        levels = freq.keys().map(|s| s.to_string()).collect();
        levels.sort_by(|a, b| freq[b.as_str()].cmp(&freq[a.as_str()]).then(a.cmp(b)));
    }
    let lower: Vec<String> = levels.iter().map(|l| l.to_lowercase()).collect();
    let yes = lower.iter().position(|l| YES.contains(&l.as_str()));
    let no = lower.iter().any(|l| NO.contains(&l.as_str()));

    col.role = if levels.len() == 2 && yes.is_some() && no {
        col.yes = yes.map(|i| levels[i].clone());
        Role::Flag
    } else if numeric {
        let adds = ["amount", "revenue", "sales", "spend", "spent", "cost", "profit", "total", "qty", "quantity", "units", "volume", "fee", "payment", "budget", "expense"];
        if adds.iter().any(|w| low.contains(w)) && !low.contains("average") && !low.contains("avg") {
            Role::Amount
        } else {
            Role::Score
        }
    } else if let Some(order) = ORDERS.iter().find(|o| levels.len() >= 3 && lower.iter().all(|l| o.contains(&l.as_str()))) {
        levels.sort_by_key(|l| order.iter().position(|o| *o == l.to_lowercase()));
        Role::Ordinal
    } else if levels.is_empty() || (col.distinct > 60 && col.distinct * 2 > n) {
        levels.clear();
        Role::Text
    } else if levels.len() > 2 && ["state", "country", "city", "location", "region", "province", "county", "district"].iter().any(|w| low.contains(w)) {
        Role::Geo
    } else {
        Role::Dim
    };
    if numeric && !levels.is_empty() {
        levels.sort_by(|a, b| number(a).partial_cmp(&number(b)).unwrap_or(std::cmp::Ordering::Equal));
    }
    if !levels.is_empty() {
        let at: HashMap<&str, u32> = levels.iter().enumerate().map(|(i, l)| (l.as_str(), i as u32)).collect();
        col.codes = cells.iter().map(|s| at.get(s.as_str()).copied().unwrap_or(NONE)).collect();
        col.counts = levels.iter().map(|l| freq[l.as_str()]).collect();
    }
    col.levels = levels;
    col
}

pub fn number(s: &str) -> Option<f64> {
    let t = if s.contains(',') { s.replace(',', "") } else { s.to_string() };
    if !t.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '.' || c == '+') {
        return None;
    }
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn date_parts(s: &str) -> Option<[i64; 3]> {
    let d = s.split([' ', 'T']).next()?;
    let p: Vec<&str> = d.split(['-', '/', '.']).collect();
    if p.len() != 3 {
        return None;
    }
    Some([p[0].parse().ok()?, p[1].parse().ok()?, p[2].parse().ok()?])
}

/// Whether dates are written day first. None when they are not dates at all.
fn day_first(cells: &[&String]) -> Option<bool> {
    let mut guess = None;
    for s in cells {
        let p = date_parts(s)?;
        if p[0] > 31 {
            return Some(false);
        }
        if p[0] > 12 {
            guess = Some(true);
        } else if p[1] > 12 {
            guess = Some(false);
        }
    }
    Some(guess.unwrap_or_else(|| cells.first().is_some_and(|s| !s.contains('/'))))
}

fn date(s: &str, dmy: bool) -> Option<i64> {
    let p = date_parts(s)?;
    let (y, m, d) = if p[0] > 31 {
        (p[0], p[1], p[2])
    } else if dmy {
        (p[2], p[1], p[0])
    } else {
        (p[2], p[0], p[1])
    };
    let y = if y < 100 { y + 2000 } else { y };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let (yy, mm) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + (153 * mm + 2) / 5 + d - 1;
    Some(era * 146097 + doe - 719468)
}

/// (year, month, day) of a day number.
pub fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, doy - (153 * mp + 2) / 5 + 1)
}

pub fn iso(days: i64) -> String {
    let (y, m, d) = civil(days);
    format!("{y:04}-{m:02}-{d:02}")
}

fn noun(cols: &[Column]) -> (String, String) {
    let skip = ["id", "code", "number", "no", "no.", "key", "uuid"];
    let word = cols.iter().filter(|c| c.role == Role::Id).max_by_key(|c| c.distinct).map(|c| c.name.to_lowercase().replace('_', " ")).map(|s| s.split(' ').filter(|w| !skip.contains(w)).collect::<Vec<_>>().join(" ")).map(|s| s.trim_end_matches("id").trim().to_string()).filter(|s| s.len() > 2).unwrap_or_else(|| {
        let all = cols.iter().map(|c| c.name.to_lowercase()).collect::<Vec<_>>().join(" ");
        let hints = [("student", ["cgpa", "student", "admission", "exam"]), ("employee", ["attrition", "employee", "job role", "salary"]), ("patient", ["patient", "diagnos", "blood", "bmi"]), ("order", ["order", "shipping", "invoice", "quantity"])];
        hints.iter().find(|(_, w)| w.iter().any(|x| all.contains(x))).map_or("record", |h| h.0).to_string()
    });
    let many = plural(&word);
    (word, many)
}

pub fn plural(w: &str) -> String {
    if w.ends_with('y') && !w.ends_with("ay") && !w.ends_with("ey") && !w.ends_with("oy") {
        format!("{}ies", &w[..w.len() - 1])
    } else if w.ends_with('s') || w.ends_with('x') || w.ends_with("ch") || w.ends_with("sh") {
        format!("{w}es")
    } else {
        format!("{w}s")
    }
}

/// "1 measure", "3 measures".
pub fn some(n: usize, one: &str) -> String {
    format!("{n} {}", if n == 1 { one.to_string() } else { plural(one) })
}

/// "1 January 2024".
pub fn long_date(days: i64) -> String {
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let (y, m, d) = civil(days);
    format!("{d} {} {y}", MONTHS[(m - 1) as usize])
}

pub fn title_case(s: &str) -> String {
    cap(&s.replace(['_', '-'], " ").split_whitespace().collect::<Vec<_>>().join(" "))
}

pub fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// "Purchase Amount (USD)" -> "purchase amount".
pub fn plain(name: &str) -> String {
    let cut = name.split(['(', '[']).next().unwrap_or(name);
    let acronym = |w: &str| w.len() > 1 && w.chars().all(|c| c.is_uppercase() || c.is_numeric());
    cut.replace('_', " ").split_whitespace().map(|w| if acronym(w) { w.to_string() } else { w.to_lowercase() }).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_survive_the_round_trip() {
        for s in ["1970-01-01", "2024-02-29", "1999-12-31", "2026-12-10"] {
            assert_eq!(iso(date(s, false).unwrap()), s);
        }
        assert_eq!(iso(date("25/12/2023", true).unwrap()), "2023-12-25");
        assert_eq!(iso(date("12/25/2023", false).unwrap()), "2023-12-25");
    }

    #[test]
    fn an_audit_finds_what_is_wrong() {
        let f = std::env::temp_dir().join(format!("tm_audit_{}.csv", std::process::id()));
        let mut s = String::from("Region,Price,Amount,Unit\n");
        for i in 0..200 {
            s += &format!("{},{},{},kg\n", ["North", "north", "South"][i % 3], if i == 7 { "n.a.?".into() } else { format!("{}", 10 + i % 13) }, if i == 50 { 99999 } else { 100 + i });
        }
        s += "South,20,299,kg\nSouth,20,299,kg\n";
        std::fs::write(&f, s).unwrap();
        let a: String = Table::load(&f, None).unwrap().audit().into_iter().map(|x| x.1 + "\n").collect();
        std::fs::remove_file(f).ok();
        for want in ["1 row repeats", "n.a.?", "\"North\" and \"north\"", "99999", "same value in every row"] {
            assert!(a.contains(want), "{want} is missing from:\n{a}");
        }
    }

    #[test]
    fn numbers_are_read_as_people_type_them() {
        let col = |n: &str, v: &[&str]| infer(n.into(), v.iter().cycle().take(120).map(|s| s.to_string()).collect());
        let p = col("price", &["\u{20b9}1,099", "\u{20b9}399.50"]);
        assert!(p.num[0] == 1099.0 && p.num[1] == 399.5 && p.money == "\u{20b9}" && p.messy);
        let d = col("discount_percentage", &["64%", "5%"]);
        assert!(d.num[0] == 64.0 && d.percent && d.role == Role::Score);
        let mut r: Vec<String> = (0..200).map(|i| format!("{:.1}", 3.0 + (i % 20) as f64 / 10.0)).collect();
        r[7] = "|".into();
        let r = infer("rating".into(), r);
        assert!(r.num[7].is_nan() && r.odd == ["|"] && r.role == Role::Score);
        assert_eq!(col("Day", &["2024-01-05", "2024-02-06"]).role, Role::Time);
    }

    #[test]
    fn roles_are_worked_out() {
        let col = |n: &str, v: &[&str]| infer(n.into(), v.iter().cycle().take(120).map(|s| s.to_string()).collect());
        assert_eq!(col("Season", &["Fall", "Spring", "Winter", "Summer"]).levels, ["Spring", "Summer", "Fall", "Winter"]);
        assert_eq!(col("Subscribed", &["Yes", "No"]).role, Role::Flag);
        assert_eq!(col("Gender", &["Male", "Female"]).role, Role::Dim);
        assert_eq!(col("Sales Amount", &["10.5", "1,200", "3"]).role, Role::Amount);
        assert_eq!(col("Rating", &["3.1", "4.5"]).role, Role::Score);
        assert_eq!(col("Home State", &["Ohio", "Utah", "Iowa"]).role, Role::Geo);
        assert_eq!(infer("Customer ID".into(), (0..200).map(|i| i.to_string()).collect()).role, Role::Id);
    }
}
