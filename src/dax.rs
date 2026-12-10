//! Reads DAX: what a formula refers to, how to lay it out, and what is risky or slow in it.
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Space,
    Comment,
    Text,
    /// 'Table name'
    Table,
    /// [Column or measure]
    Field,
    Number,
    Word,
    Open,
    Close,
    Comma,
    Sign,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub kind: Kind,
    pub text: String,
}

/// Splits a formula without losing a character: joining the tokens gives it back.
pub fn tokens(s: &str) -> Vec<Token> {
    let c: Vec<char> = s.chars().collect();
    let mut out: Vec<Token> = vec![];
    let mut i = 0;
    while i < c.len() {
        let start = i;
        let two = |a: char, b: char| c[i] == a && c.get(i + 1) == Some(&b);
        // A quoted thing ends at its closing mark; a doubled mark is part of it.
        let quoted = |mut j: usize, end: char| {
            j += 1;
            while j < c.len() {
                if c[j] == end {
                    if c.get(j + 1) == Some(&end) {
                        j += 1;
                    } else {
                        return j + 1;
                    }
                }
                j += 1;
            }
            j
        };
        let kind = if c[i].is_whitespace() {
            while i < c.len() && c[i].is_whitespace() {
                i += 1;
            }
            Kind::Space
        } else if two('/', '/') || two('-', '-') {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
            Kind::Comment
        } else if two('/', '*') {
            i += 2;
            while i < c.len() && !(c[i] == '*' && c.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i = (i + 2).min(c.len());
            Kind::Comment
        } else if c[i] == '"' {
            i = quoted(i, '"');
            Kind::Text
        } else if c[i] == '\'' {
            i = quoted(i, '\'');
            Kind::Table
        } else if c[i] == '[' {
            i = quoted(i, ']');
            Kind::Field
        } else if c[i].is_ascii_digit() || (c[i] == '.' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.' || ((c[i] == 'e' || c[i] == 'E') && c.get(i + 1).is_some_and(|d| d.is_ascii_digit() || *d == '-'))) {
                i += 1;
            }
            Kind::Number
        } else if c[i].is_alphabetic() || c[i] == '_' || c[i] == '@' {
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || c[i] == '@' || (c[i] == '.' && c.get(i + 1).is_some_and(|d| d.is_alphabetic()))) {
                i += 1;
            }
            Kind::Word
        } else {
            i += if ["&&", "||", "<>", "<=", ">=", "=="].iter().any(|o| two(o.chars().next().unwrap_or(' '), o.chars().nth(1).unwrap_or(' '))) { 2 } else { 1 };
            match c[start] {
                '(' | '{' => Kind::Open,
                ')' | '}' => Kind::Close,
                ',' | ';' => Kind::Comma,
                _ => Kind::Sign,
            }
        };
        out.push(Token { kind, text: c[start..i].iter().collect() });
    }
    out
}

/// The name inside 'quotes' or [brackets].
pub fn bare(t: &str) -> String {
    if let Some(x) = t.strip_prefix('\'') {
        x.strip_suffix('\'').unwrap_or(x).replace("''", "'")
    } else if let Some(x) = t.strip_prefix('[') {
        x.strip_suffix(']').unwrap_or(x).replace("]]", "]")
    } else {
        t.to_string()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reference {
    /// None for a field written alone, as measures are.
    pub table: Option<String>,
    /// None for a whole table.
    pub field: Option<String>,
}

const KEYWORDS: [&str; 18] = ["VAR", "RETURN", "IN", "NOT", "TRUE", "FALSE", "ASC", "DESC", "DEFINE", "MEASURE", "EVALUATE", "ORDER", "BY", "TABLE", "COLUMN", "AND", "OR", "START"];

/// Everything a formula refers to. `tables` are the known table names, to tell them from variables.
pub fn references(s: &str, tables: &[String]) -> Vec<Reference> {
    let t: Vec<Token> = tokens(s).into_iter().filter(|t| !matches!(t.kind, Kind::Space | Kind::Comment)).collect();
    let mut out = vec![];
    let mut i = 0;
    while i < t.len() {
        let next = t.get(i + 1);
        let known = |n: &str| tables.iter().any(|x| x.eq_ignore_ascii_case(n));
        match t[i].kind {
            Kind::Table | Kind::Word if next.is_some_and(|n| n.kind == Kind::Field) && (t[i].kind == Kind::Table || known(&t[i].text)) => {
                out.push(Reference { table: Some(bare(&t[i].text)), field: Some(bare(&t[i + 1].text)) });
                i += 1;
            }
            Kind::Table => out.push(Reference { table: Some(bare(&t[i].text)), field: None }),
            Kind::Word if known(&t[i].text) && next.is_none_or(|n| n.kind != Kind::Open) && !KEYWORDS.contains(&t[i].text.to_uppercase().as_str()) => out.push(Reference { table: Some(t[i].text.clone()), field: None }),
            Kind::Field if !bare(&t[i].text).starts_with('@') => out.push(Reference { table: None, field: Some(bare(&t[i].text)) }),
            _ => {}
        }
        i += 1;
    }
    out
}

pub enum Rename<'a> {
    Table {
        old: &'a str,
        new: &'a str,
    },
    /// A column, with the table it belongs to. `home` is true for a formula that lives in that table.
    Column {
        table: &'a str,
        old: &'a str,
        new: &'a str,
        home: bool,
    },
    Measure {
        old: &'a str,
        new: &'a str,
    },
}

fn field(n: &str) -> String {
    format!("[{}]", n.replace(']', "]]"))
}

/// Renames one thing wherever a formula mentions it, and touches nothing else, not even spacing.
pub fn rename(s: &str, r: &Rename) -> String {
    let mut t = tokens(s);
    let solid: Vec<usize> = (0..t.len()).filter(|&i| !matches!(t[i].kind, Kind::Space | Kind::Comment)).collect();
    for (k, &i) in solid.iter().enumerate() {
        let before = k.checked_sub(1).map(|p| solid[p]);
        let after = solid.get(k + 1).copied();
        let same = |a: &str, b: &str| bare(a).eq_ignore_ascii_case(b);
        match r {
            Rename::Table { old, new } => {
                let called = after.is_some_and(|a| t[a].kind == Kind::Open);
                let declared = before.is_some_and(|b| t[b].text.eq_ignore_ascii_case("VAR"));
                if (t[i].kind == Kind::Table || (t[i].kind == Kind::Word && !called && !declared)) && same(&t[i].text, old) {
                    t[i].text = format!("'{}'", new.replace('\'', "''"));
                }
            }
            Rename::Column { table, old, new, home } => {
                if t[i].kind == Kind::Field && same(&t[i].text, old) {
                    let owner = before.filter(|&b| matches!(t[b].kind, Kind::Table | Kind::Word) && b + 1 == i && !KEYWORDS.contains(&t[b].text.to_uppercase().as_str()));
                    if owner.map_or(*home, |b| same(&t[b].text, table)) {
                        t[i].text = field(new);
                    }
                }
            }
            Rename::Measure { old, new } => {
                if t[i].kind == Kind::Field && same(&t[i].text, old) {
                    let owner = before.filter(|&b| t[b].kind == Kind::Table && b + 1 == i);
                    if owner.is_none() {
                        t[i].text = field(new);
                    }
                }
            }
        }
    }
    t.into_iter().map(|t| t.text).collect()
}

// ---- layout -------------------------------------------------------------------------------------

const WIDE: usize = 88;

/// Puts one space where a space belongs.
fn glue(out: &mut String, prev: Option<&Token>, t: &Token) {
    if let Some(p) = prev {
        let tight = matches!(t.kind, Kind::Comma | Kind::Close)
            || p.kind == Kind::Open
            || (t.kind == Kind::Field && matches!(p.kind, Kind::Table | Kind::Word) && !KEYWORDS.contains(&p.text.to_uppercase().as_str()))
            || (t.kind == Kind::Open && t.text == "(" && p.kind == Kind::Word && !KEYWORDS.contains(&p.text.to_uppercase().as_str()));
        if !tight && !out.ends_with([' ', '\n']) {
            out.push(' ');
        }
    }
    out.push_str(&t.text);
}

fn flat(t: &[Token]) -> String {
    let mut s = String::new();
    for (i, x) in t.iter().enumerate() {
        glue(&mut s, i.checked_sub(1).map(|p| &t[p]), x);
    }
    // A minus that belongs to a number keeps close to it.
    s.replace("(- ", "(-").replace(", - ", ", -")
}

fn word(t: &Token, w: &str) -> bool {
    t.kind == Kind::Word && t.text.eq_ignore_ascii_case(w)
}

fn pad(n: usize) -> String {
    " ".repeat(n * 4)
}

/// Cuts at depth zero, before each token that `at` picks.
fn cut<'a>(t: &'a [Token], at: &dyn Fn(&Token) -> bool) -> Vec<&'a [Token]> {
    let (mut depth, mut from, mut out) = (0, 0, vec![]);
    for (i, x) in t.iter().enumerate() {
        match x.kind {
            Kind::Open => depth += 1,
            Kind::Close => depth -= 1,
            _ if depth == 0 && i > from && at(x) => {
                out.push(&t[from..i]);
                from = i;
            }
            _ => {}
        }
    }
    out.push(&t[from..]);
    out
}

fn lay(t: &[Token], deep: usize) -> String {
    let t = if t.first().is_some_and(|x| x.kind == Kind::Comma) { &t[1..] } else { t };
    let comments = t.iter().any(|x| x.kind == Kind::Comment);
    let one = flat(t);
    let steps = cut(t, &|x| word(x, "VAR") || word(x, "RETURN"));
    if steps.len() > 1 || t.first().is_some_and(|x| word(x, "VAR")) {
        // VAR name = value, one to a line, and RETURN with its answer below it.
        return steps
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| {
                if word(&s[0], "RETURN") {
                    format!("{}\n{}{}", s[0].text.to_uppercase(), pad(deep + 1), lay(&s[1..], deep + 1))
                } else if word(&s[0], "VAR") && s.len() > 3 {
                    let body = lay(&s[3..], deep + 1);
                    let sep = if body.contains('\n') || body.len() + s[1].text.len() > WIDE - 8 - deep * 4 { format!("\n{}", pad(deep + 1)) } else { " ".into() };
                    format!("VAR {} ={sep}{body}", s[1].text)
                } else {
                    lay(s, deep)
                }
            })
            .collect::<Vec<_>>()
            .join(&format!("\n{}", pad(deep)));
    }
    if one.len() + deep * 4 <= WIDE && !comments {
        return one;
    }
    let logic = cut(t, &|x| x.text == "&&" || x.text == "||");
    if logic.len() > 1 {
        return logic.iter().enumerate().map(|(i, s)| if i == 0 { lay(s, deep) } else { format!("{} {}", s[0].text, lay(&s[1..], deep + 1)) }).collect::<Vec<_>>().join(&format!("\n{}", pad(deep + 1)));
    }
    // Break inside brackets, the outermost first.
    let mut out = String::new();
    let mut i = 0;
    while i < t.len() {
        glue(&mut out, i.checked_sub(1).map(|p| &t[p]), &t[i]);
        if t[i].kind == Kind::Comment {
            out += &format!("\n{}", pad(deep));
        }
        if t[i].kind == Kind::Open {
            let mut depth = 1;
            let mut j = i + 1;
            while j < t.len() && depth > 0 {
                depth += i32::from(t[j].kind == Kind::Open) - i32::from(t[j].kind == Kind::Close);
                j += 1;
            }
            let inner = &t[i + 1..j.saturating_sub(1).max(i + 1)];
            let short = flat(inner);
            let here = out.rsplit('\n').next().unwrap_or("").len();
            if inner.is_empty() || (here + short.len() < WIDE && !inner.iter().any(|x| x.kind == Kind::Comment || word(x, "VAR"))) {
                out += &short;
            } else {
                let args = cut(inner, &|x| x.kind == Kind::Comma);
                let lines: Vec<String> = args.iter().map(|a| format!("{}{}", pad(deep + 1), lay(a, deep + 1))).collect();
                out += &format!("\n{}\n{}", lines.join(",\n"), pad(deep));
            }
            if j <= t.len() && j > i + 1 {
                out += &t[j - 1].text;
            }
            i = j;
            continue;
        }
        i += 1;
    }
    out
}

/// Lays a formula out the way people who read a lot of DAX expect: one idea to a line.
pub fn format(s: &str) -> String {
    let t: Vec<Token> = tokens(s)
        .into_iter()
        .filter(|t| t.kind != Kind::Space)
        .map(|mut t| {
            if t.kind == Kind::Comment && t.text.starts_with("--") {
                t.text = format!("//{}", &t.text[2..]);
            }
            t.text = t.text.trim_end().to_string();
            t
        })
        .collect();
    let mut u = t.clone();
    for (i, x) in u.iter_mut().enumerate().filter(|(_, x)| x.kind == Kind::Word) {
        if t.get(i + 1).is_some_and(|n| n.text == "(") || KEYWORDS.contains(&x.text.to_uppercase().as_str()) {
            x.text = x.text.to_uppercase();
        }
    }
    lay(&u, 0).lines().map(|l| l.trim_end()).collect::<Vec<_>>().join("\n")
}

// ---- review -------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Remark {
    /// wrong (can give a wrong answer), slow, or unclear
    pub kind: &'static str,
    pub says: String,
}

/// What an experienced reader would point out. `measures` and `columns` are the known names.
pub fn review(s: &str, measures: &[String], columns: &[(String, String)]) -> Vec<Remark> {
    let t: Vec<Token> = tokens(s).into_iter().filter(|t| !matches!(t.kind, Kind::Space | Kind::Comment)).collect();
    let mut out: Vec<Remark> = vec![];
    let mut say = |kind, says: String| {
        if !out.iter().any(|r| r.says == says) {
            out.push(Remark { kind, says });
        }
    };
    let up = |i: usize| t.get(i).map(|x| x.text.to_uppercase()).unwrap_or_default();
    let is_measure = |n: &str| measures.iter().any(|m| m.eq_ignore_ascii_case(n));
    let mut ifs = 0;
    for i in 0..t.len() {
        let name = up(i);
        let call = t[i].kind == Kind::Word && up(i + 1) == "(";
        match name.as_str() {
            "/" if t.get(i + 1).is_none_or(|n| n.kind != Kind::Number) => say("wrong", "Division with / fails or shows Infinity when the bottom is zero or empty. Use DIVIDE.".into()),
            "IFERROR" | "ISERROR" if call => say("slow", format!("{name} hides real mistakes and slows the query down. Prevent the error instead, for example with DIVIDE.")),
            "EARLIER" | "EARLIEST" if call => say("unclear", "EARLIER is hard to follow. Keep the outer value in a VAR.".into()),
            "HASONEVALUE" if call => say("unclear", "HASONEVALUE with VALUES can be written as SELECTEDVALUE.".into()),
            "COUNT" | "COUNTA" if call && up(i + 4) == ")" => say("unclear", format!("{name} counts filled cells in one column. To count rows, COUNTROWS is clearer and never misses empty cells.")),
            "IF" if call => ifs += 1,
            "FILTER" if call && matches!(t.get(i + 2).map(|x| x.kind), Some(Kind::Table | Kind::Word)) && up(i + 3) == "," => {
                // FILTER over a whole table as an argument of CALCULATE.
                let outer = (0..i).rev().scan(0i32, |d, k| {
                    *d += i32::from(t[k].kind == Kind::Close) - i32::from(t[k].kind == Kind::Open);
                    Some((k, *d))
                });
                let inside = outer.into_iter().find(|(_, d)| *d == -1).map(|(k, _)| up(k.saturating_sub(1)));
                if matches!(inside.as_deref(), Some("CALCULATE" | "CALCULATETABLE")) {
                    say("slow", format!("FILTER goes through all of {} row by row. Give CALCULATE the condition on the column itself, as in {}[Column] = value.", t[i + 2].text, t[i + 2].text));
                }
            }
            "SUMX" | "AVERAGEX" | "MINX" | "MAXX" if call && up(i + 3) == "," && t.get(i + 4).is_some_and(|x| matches!(x.kind, Kind::Table | Kind::Word)) && t.get(i + 5).is_some_and(|x| x.kind == Kind::Field) && up(i + 6) == ")" => {
                say("unclear", format!("{name} over a single column is the same as {}({}{}).", name.trim_end_matches('X'), t[i + 4].text, t[i + 5].text));
            }
            "ALL" if call && i > 1 && up(i.wrapping_sub(1)) == "," => say("unclear", "Inside CALCULATE, REMOVEFILTERS says what ALL does there.".into()),
            "BLANK" if call && i > 0 && ["=", "=="].contains(&up(i - 1).as_str()) => say("wrong", "= BLANK() is also true for zero and for empty text. Use ISBLANK.".into()),
            "TODAY" | "NOW" if call => say("unclear", format!("{name} changes the answer every day, even when the data has not been refreshed. Consider the latest date in the data.")),
            _ => {}
        }
        if t[i].kind == Kind::Field {
            let n = bare(&t[i].text);
            let owner = i.checked_sub(1).map(|p| &t[p]).filter(|p| matches!(p.kind, Kind::Table) || (p.kind == Kind::Word && !KEYWORDS.contains(&p.text.to_uppercase().as_str()) && columns.iter().any(|c| c.0.eq_ignore_ascii_case(&p.text))));
            if owner.is_some() && is_measure(&n) && !columns.iter().any(|c| c.1.eq_ignore_ascii_case(&n)) {
                say("unclear", format!("{n} is a measure. Write it as [{n}], without a table."));
            }
            if owner.is_none() && !is_measure(&n) && !n.starts_with('@') {
                match columns.iter().find(|c| c.1.eq_ignore_ascii_case(&n)) {
                    Some(c) => say("unclear", format!("{n} is a column. Write it with its table, as '{}'[{n}], so nobody takes it for a measure.", c.0)),
                    None if !measures.is_empty() && !s.contains(&format!("\"{n}\"")) => say("wrong", format!("There is nothing called [{n}] in this model.")),
                    None => {}
                }
            }
        }
        if t[i].kind == Kind::Number && (1990.0..2100.0).contains(&t[i].text.parse::<f64>().unwrap_or(0.0)) && t[i].text.len() == 4 {
            say("wrong", format!("The year {} is typed in, so this will be out of date. Work it out from the data.", t[i].text));
        }
    }
    if ifs >= 3 {
        say("unclear", format!("{ifs} IFs inside each other are hard to check. SWITCH(TRUE(), ...) reads from top to bottom."));
    }
    // The same calculation written out again and again.
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for i in 0..t.len() {
        if t[i].kind == Kind::Word && up(i + 1) == "(" {
            let (mut d, mut j) = (0, i + 1);
            while j < t.len() {
                d += i32::from(t[j].kind == Kind::Open) - i32::from(t[j].kind == Kind::Close);
                j += 1;
                if d == 0 {
                    break;
                }
            }
            let f = flat(&t[i..j]);
            if f.len() > 28 {
                *seen.entry(f).or_default() += 1;
            }
        }
    }
    if let Some((f, n)) = seen.iter().filter(|x| *x.1 > 1).max_by_key(|x| x.0.len() * x.1) {
        let short: String = f.chars().take(60).collect();
        say("slow", format!("{short}{} is worked out {n} times. Keep it in a VAR.", if f.len() > 60 { "..." } else { "" }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: &str = "var s=calculate([Total Sales],filter(Sales,Sales[Region]=\"North, East\"&&Sales[Year]=2023),all('Date')) /* keep */ return if(isblank(s),0,s/[Total Sales])";

    #[test]
    fn nothing_is_lost_in_splitting() {
        for s in [LONG, "'It''s a table'[a]]b] + 1.5e-3 -- end", "\"say \"\"hi\"\"\" & 'T'[x]", ""] {
            assert_eq!(tokens(s).iter().map(|t| t.text.as_str()).collect::<String>(), s);
        }
    }

    #[test]
    fn references_are_found() {
        let t = ["Sales".to_string(), "Date".to_string()];
        let r = references(LONG, &t);
        let has = |a: Option<&str>, b: Option<&str>| r.contains(&Reference { table: a.map(Into::into), field: b.map(Into::into) });
        assert!(has(Some("Sales"), Some("Region")) && has(None, Some("Total Sales")) && has(Some("Date"), None) && has(Some("Sales"), None), "{r:?}");
        assert_eq!(references("\"[not a field]\" // [nor this]", &t), vec![]);
    }

    #[test]
    fn renaming_touches_only_its_target() {
        let s = "CALCULATE([Sales], Sales[Sales] > 0, 'Sales'[Region] = \"Sales\") // Sales";
        assert_eq!(rename(s, &Rename::Table { old: "Sales", new: "Fact Orders" }), "CALCULATE([Sales], 'Fact Orders'[Sales] > 0, 'Fact Orders'[Region] = \"Sales\") // Sales");
        assert_eq!(rename(s, &Rename::Column { table: "Sales", old: "Sales", new: "Net]t", home: false }), "CALCULATE([Sales], Sales[Net]]t] > 0, 'Sales'[Region] = \"Sales\") // Sales");
        assert_eq!(rename("[Sales] + [Other] + 'X'[Sales]", &Rename::Measure { old: "sales", new: "Revenue" }), "[Revenue] + [Other] + 'X'[Sales]");
    }

    #[test]
    fn layout_keeps_the_meaning() {
        let f = format(LONG);
        let solid = |s: &str| tokens(s).into_iter().filter(|t| t.kind != Kind::Space).map(|t| t.text.to_uppercase()).collect::<Vec<_>>();
        assert_eq!(solid(&f), solid(LONG), "{f}");
        assert!(f.starts_with("VAR s =") && f.contains("\nRETURN\n    IF(ISBLANK(s), 0, s / [Total Sales])"), "{f}");
        assert_eq!(format(&f), f, "laying out twice changes nothing:\n{f}");
        assert_eq!(format("sum( Sales[Amount] )"), "SUM(Sales[Amount])");
        assert_eq!(format("IF([a]>0,-1,(-2))"), "IF([a] > 0, -1, (-2))");
    }

    #[test]
    fn a_reviewer_sees_the_usual_mistakes() {
        let m = ["Total Sales".to_string()];
        let c = [("Sales".to_string(), "Region".to_string()), ("Sales".to_string(), "Year".to_string())];
        let r = review(LONG, &m, &c);
        let all: String = r.iter().map(|r| r.says.clone() + "\n").collect();
        for want in ["DIVIDE", "FILTER goes through all", "2023", "REMOVEFILTERS"] {
            assert!(all.contains(want), "{want} missing from:\n{all}");
        }
        assert!(review("DIVIDE([Total Sales], COUNTROWS(Sales))", &m, &c).is_empty());
        assert!(review("[Totl Sales] * 2", &m, &c)[0].says.contains("nothing called"));
    }
}
