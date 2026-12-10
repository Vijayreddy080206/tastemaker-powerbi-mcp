//! What an experienced modeller would add, fix or write down.
use crate::data::some;
use crate::dax;
use crate::memory::pages;
use crate::project::{Change, Project};
use crate::tmdl::{quote, text_of, Item, MeasureEdit, TableFile};
use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;

fn eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The format a measure most likely wants, from its name and formula.
fn format_for(i: &Item) -> &'static str {
    let (n, e) = (i.name.to_lowercase(), i.expression.trim().to_uppercase());
    if n.contains('%') || n.contains("rate") || n.contains("share") || n.contains("percent") || n.contains("ratio") {
        "0.0%"
    } else if e.starts_with("COUNT") || e.starts_with("DISTINCTCOUNT") || e.starts_with("SUM") {
        "#,0"
    } else {
        "#,0.00"
    }
}

struct Advice {
    rule: &'static str,
    items: Vec<String>,
    /// (table, kind, name, setting, value) for each thing that can be put right safely.
    fixes: Vec<(usize, &'static str, String, &'static str, String)>,
}

/// Goes through the model the way a reviewer would. With `fix`, puts right what is safe to change.
pub fn best_practices(p: &Project, fix: bool) -> Result<String> {
    let m = p.model()?;
    let mut all: Vec<Advice> = vec![];
    let mut add = |rule, items: Vec<String>, fixes| {
        if !items.is_empty() {
            all.push(Advice { rule, items, fixes });
        }
    };
    let auto = |t: &TableFile| t.name.starts_with("LocalDateTable_") || t.name.starts_with("DateTableTemplate_");
    let each = |kind: &'static str| m.tables.iter().enumerate().filter(move |(_, t)| !auto(t)).flat_map(move |(k, t)| t.items.iter().filter(move |i| i.kind == kind).map(move |i| (k, t, i)));

    let sums: Vec<_> = each("column").filter(|(_, _, c)| c.prop("summarizeBy").is_some_and(|s| s != "none")).collect();
    add("These columns add themselves up when dropped on a visual. Totals should come from named measures", sums.iter().map(|(_, t, c)| format!("{}[{}]", t.name, c.name)).collect(), sums.iter().map(|(k, _, c)| (*k, "column", c.name.clone(), "summarizeBy", "none".to_string())).collect());

    let keys: Vec<_> = each("column").filter(|(_, t, c)| !c.has("isHidden") && m.relations.iter().any(|r| eq(&r.from.0, &t.name) && eq(&r.from.1, &c.name))).collect();
    add("These key columns only serve relationships. Hide them, so people use the column in the other table", keys.iter().map(|(_, t, c)| format!("{}[{}]", t.name, c.name)).collect(), keys.iter().map(|(k, _, c)| (*k, "column", c.name.clone(), "isHidden", String::new())).collect());

    let plain: Vec<_> = each("measure").filter(|(_, _, i)| i.prop("formatString").is_none_or(str::is_empty) && !i.has("isHidden") && !i.has("dataCategory") && !i.expression.contains("FORMAT(") && !i.expression.contains('"')).collect();
    add("These measures have no number format", plain.iter().map(|(_, _, i)| format!("{} (suggested: {})", i.name, format_for(i))).collect(), plain.iter().map(|(k, _, i)| (*k, "measure", i.name.clone(), "formatString", format_for(i).to_string())).collect());

    add("These measures have no description. Descriptions show up as tooltips, and AI assistants rely on them", each("measure").filter(|(_, _, i)| i.description.is_empty() && !i.has("isHidden")).map(|(_, _, i)| i.name.clone()).collect(), vec![]);
    add("These relationships filter both ways, which can give surprising totals and slow things down. One way is almost always right", m.relations.iter().filter(|r| r.both).map(|r| format!("{}[{}] to {}[{}]", r.from.0, r.from.1, r.to.0, r.to.1)).collect(), vec![]);
    add("These columns are calculated after loading. Make them in Power Query instead: they compress better and refresh faster", each("column").filter(|(_, _, c)| !c.expression.is_empty()).map(|(_, t, c)| format!("{}[{}]", t.name, c.name)).collect(), vec![]);
    let hidden = m.tables.iter().filter(|t| auto(t)).count();
    if hidden > 0 {
        add("Power BI keeps a hidden date table for every date column. Turn off Auto date/time under Options, Data load, and use one date table", vec![format!("{hidden} hidden tables")], vec![]);
    }
    let dates: Vec<String> = each("column").filter(|(_, _, c)| c.prop("dataType") == Some("dateTime")).map(|(_, t, c)| format!("{}[{}]", t.name, c.name)).collect();
    if !dates.is_empty() && !m.tables.iter().any(|t| t.props.iter().any(|p| p.0 == "dataCategory" && p.1 == "Time")) {
        add("There are dates but no date table, so comparisons over time cannot be trusted. add_date_table makes one", dates, vec![]);
    }
    let loose = each("measure").filter(|(_, _, i)| i.prop("displayFolder").is_none()).count();
    if loose > 15 {
        add("Many measures lie outside any folder", vec![format!("{loose} measures")], vec![]);
    }
    add("These names have spaces at the ends or underscores, which readers see", each("measure").chain(each("column").filter(|x| !x.2.has("isHidden"))).filter(|(_, _, i)| i.name.trim() != i.name || i.name.contains('_')).map(|(_, t, i)| format!("{}[{}]", t.name, i.name)).collect(), vec![]);

    let measures: Vec<String> = m.measures().map(|x| x.1.name.clone()).collect();
    let columns: Vec<(String, String)> = m.columns().map(|x| (x.0.name.clone(), x.1.name.clone())).collect();
    let mut remarks: BTreeMap<String, Vec<String>> = BTreeMap::new();
    // Text and drawings that this program wrote are not formulas anyone maintains.
    for (_, i) in m.measures().filter(|(_, i)| !matches!(i.prop("displayFolder"), Some("Live text" | "Drawings"))) {
        for r in dax::review(&i.expression, &measures, &columns).into_iter().filter(|r| r.kind != "unclear") {
            remarks.entry(format!("{} ({})", r.says, r.kind)).or_default().push(i.name.clone());
        }
    }
    let mut o = String::new();
    let mut fixed = 0;
    if fix {
        let mut tables = m.tables.clone();
        let mut touched = std::collections::BTreeSet::new();
        for (k, kind, name, key, value) in all.iter().flat_map(|a| &a.fixes) {
            tables[*k].set_prop(kind, name, key, Some(value))?;
            touched.insert(*k);
            fixed += 1;
        }
        let mut c = Change::new(&p.root, &format!("put right {}", some(fixed, "setting")));
        for k in touched {
            c.put(tables[k].path.clone(), tables[k].text());
        }
        c.commit()?;
        o += &if fixed > 0 { format!("Put right {}. undo_change takes it back.\n\n", some(fixed, "setting")) } else { "Nothing here can be put right automatically.\n\n".into() };
        all.retain(|a| a.fixes.is_empty());
    }
    if all.is_empty() && remarks.is_empty() {
        return Ok(o + "Nothing to improve was found in the model.");
    }
    let can = all.iter().map(|a| a.fixes.len()).sum::<usize>();
    for a in &all {
        let n = a.items.len();
        o += &format!("{}{}:\n  {}{}\n", a.rule, if a.fixes.is_empty() { "" } else { " [can be fixed]" }, a.items[..n.min(12)].join(", "), if n > 12 { format!(" and {} more", n - 12) } else { String::new() });
    }
    if !remarks.is_empty() {
        o += "In the formulas:\n";
        for (says, who) in &remarks {
            o += &format!("  {says}: {}{}\n", who[..who.len().min(8)].join(", "), if who.len() > 8 { format!(" and {} more", who.len() - 8) } else { String::new() });
        }
    }
    if can > 0 {
        o += &format!("\n{can} of these can be fixed automatically: call this again with fix = true.");
    }
    Ok(o)
}

/// "Table[Column]" looked up, or the only date column there is.
fn date_column(p: &Project, given: Option<&str>) -> Result<(String, String)> {
    let m = p.model()?;
    let all: Vec<(String, String)> = m.columns().filter(|(t, c)| c.prop("dataType") == Some("dateTime") && !t.props.iter().any(|p| p.0 == "dataCategory" && p.1 == "Time") && !t.name.contains("DateTable")).map(|(t, c)| (t.name.clone(), c.name.clone())).collect();
    if let Some(g) = given {
        let (t, c) = crate::project::field_name(g);
        return all.iter().find(|x| eq(&x.1, &c) && t.as_ref().is_none_or(|t| eq(t, &x.0))).cloned().with_context(|| format!("{g} is not a date column; the date columns are: {}", all.iter().map(|x| format!("{}[{}]", x.0, x.1)).collect::<Vec<_>>().join(", ")));
    }
    // Columns this program makes for monthly charts are not the dates themselves.
    let real: Vec<_> = all.iter().filter(|x| !x.1.ends_with("(month)")).cloned().collect();
    match real.as_slice() {
        [one] => Ok(one.clone()),
        [] => bail!("no column in this model holds dates"),
        many => bail!("several columns hold dates; say which to relate: {}", many.iter().map(|x| format!("{}[{}]", x.0, x.1)).collect::<Vec<_>>().join(", ")),
    }
}

fn with_line(text: &str, line: &str) -> String {
    format!("{}\n{line}\n", text.trim_end())
}

/// Adds a calendar that covers the data, marked as the date table and related to a date column.
pub fn add_date_table(p: &Project, column: Option<&str>, fiscal_start: u32) -> Result<String> {
    let m = p.model()?;
    if let Some(t) = m.tables.iter().find(|t| t.props.iter().any(|p| p.0 == "dataCategory" && p.1 == "Time")) {
        bail!("{} already is the date table of this model", t.name);
    }
    if m.tables.iter().any(|t| eq(&t.name, "Date")) {
        bail!("there already is a table called Date");
    }
    let (t, c) = date_column(p, column)?;
    let full = format!("'{}'[{}]", t.replace('\'', "''"), c.replace(']', "]]"));
    let shift = if (2..=12).contains(&fiscal_start) { 13 - fiscal_start } else { 0 };
    let mut made: Vec<(&str, String, &str, Option<&str>, bool)> = vec![
        ("Year", "YEAR([Date])".into(), "int64", None, false),
        ("Quarter", "\"Q\" & QUARTER([Date])".into(), "string", None, false),
        ("Month number", "MONTH([Date])".into(), "int64", None, true),
        ("Month", "FORMAT([Date], \"mmm\")".into(), "string", Some("Month number"), false),
        ("Year month number", "YEAR([Date]) * 100 + MONTH([Date])".into(), "int64", None, true),
        ("Year month", "FORMAT([Date], \"mmm yyyy\")".into(), "string", Some("Year month number"), false),
        ("Month start", "DATE(YEAR([Date]), MONTH([Date]), 1)".into(), "dateTime", None, false),
        ("Weekday number", "WEEKDAY([Date], 2)".into(), "int64", None, true),
        ("Weekday", "FORMAT([Date], \"ddd\")".into(), "string", Some("Weekday number"), false),
    ];
    if shift > 0 {
        made.push(("Fiscal year", format!("YEAR(EDATE([Date], {shift}))"), "int64", None, false));
        made.push(("Fiscal quarter", format!("\"FQ\" & QUARTER(EDATE([Date], {shift}))"), "string", None, false));
    }
    let mut o = String::from("table Date\n\tdataCategory: Time\n\n\tcolumn Date\n\t\tdataType: dateTime\n\t\tisKey\n\t\tformatString: yyyy-mm-dd\n\t\tsummarizeBy: none\n\t\tisNameInferred\n\t\tsourceColumn: [Date]\n");
    for (n, _, kind, sort, hidden) in &made {
        o += &format!(
            "\n\tcolumn {}\n\t\tdataType: {kind}\n{}{}\t\tsummarizeBy: none\n\t\tisNameInferred\n\t\tsourceColumn: [{n}]\n{}",
            quote(n),
            if *hidden { "\t\tisHidden\n" } else { "" },
            match *kind {
                "int64" => "\t\tformatString: 0\n",
                "dateTime" => "\t\tformatString: mmm yyyy\n",
                _ => "",
            },
            sort.map(|s| format!("\t\tsortByColumn: {}\n", quote(s))).unwrap_or_default()
        );
    }
    o += "\n\thierarchy Calendar\n";
    for l in ["Year", "Quarter", "Month", "Date"] {
        o += &format!("\n\t\tlevel {l}\n\t\t\tcolumn: {l}\n");
    }
    let columns: Vec<String> = made.iter().map(|x| format!("\t\t\t\t    \"{}\", {}", x.0, x.1)).collect();
    o += &format!("\n\tpartition Date = calculated\n\t\tmode: import\n\t\tsource = ```\n\t\t\t\tADDCOLUMNS(\n\t\t\t\t    CALENDAR(DATE(YEAR(MIN({full})), 1, 1), DATE(YEAR(MAX({full})), 12, 31)),\n{}\n\t\t\t\t)\n\t\t\t\t```\n", columns.join(",\n"));
    let def = m.dir.join("definition");
    let mut ch = Change::new(&p.root, "added a date table");
    ch.put(def.join("tables").join("Date.tmdl"), o);
    let rel = def.join("relationships.tmdl");
    let old = if rel.exists() { text_of(&rel)? } else { String::new() };
    let line = format!("relationship {}\n\tfromColumn: {}.{}\n\ttoColumn: Date.Date\n", new_id(&format!("{t}{c}")), quote(&t), quote(&c));
    ch.put(rel, if old.trim().is_empty() { line } else { format!("{}\n\n{line}", old.trim_end()) });
    let model = def.join("model.tmdl");
    ch.put(model.clone(), with_line(&text_of(&model)?, "ref table Date"));
    ch.commit()?;
    Ok(format!(
        "Added the table Date, related to {t}[{c}] and marked as the date table, with years, quarters, months, weekdays{} and a Calendar hierarchy. Use Date columns on charts from now on: Month start for lines over time, Year month for tables. If {t}[{c}] holds times as well as dates, remove the time in Power Query first, or rows will not match.",
        if shift > 0 { ", fiscal years" } else { "" }
    ))
}

/// An identifier that looks like the ones Power BI makes.
fn new_id(seed: &str) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    let (a, b) = (crate::style::hash(&format!("{seed}{now}")), crate::style::hash(&format!("{now}{seed}b")));
    format!("{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}", a >> 32, (a >> 16) & 0xffff, a & 0xfff, b >> 52, b & 0xffff_ffff_ffff)
}

/// Adds the usual comparisons over time for a measure.
pub fn add_time_measures(p: &Project, measure: &str, year_end: Option<&str>) -> Result<String> {
    let m = p.model()?;
    let dates = m.tables.iter().find(|t| t.props.iter().any(|p| p.0 == "dataCategory" && p.1 == "Time")).context("these comparisons need a date table; add one with add_date_table")?;
    let key = dates.of("column").find(|c| c.has("isKey")).or_else(|| dates.of("column").find(|c| c.prop("dataType") == Some("dateTime"))).context("the date table has no date column")?;
    let d = format!("'{}'[{}]", dates.name.replace('\'', "''"), key.name);
    let (_, name) = crate::project::field_name(measure);
    let (t, base) = m.measures().find(|(_, i)| eq(&i.name, &name)).with_context(|| format!("there is no measure called {name}"))?;
    let (n, f) = (&base.name, base.prop("formatString").unwrap_or("#,0").to_string());
    let x = format!("[{}]", n.replace(']', "]]"));
    let end = year_end.filter(|e| !e.trim().is_empty()).map(|e| format!(", \"{}\"", e.trim())).unwrap_or_default();
    let list: Vec<(String, String, String, String)> = vec![
        (format!("{n} last year"), format!("CALCULATE({x}, SAMEPERIODLASTYEAR({d}))"), f.clone(), format!("{n} in the same period a year earlier.")),
        (format!("{n} change on last year"), format!("VAR prior_value = [{n} last year]\nRETURN\n    IF(NOT ISBLANK(prior_value) && NOT ISBLANK({x}), {x} - prior_value)"), f.clone(), format!("How much {n} grew or fell compared with a year earlier.")),
        (format!("{n} % change on last year"), format!("DIVIDE([{n} change on last year], [{n} last year])"), "+0.0%;-0.0%;0.0%".into(), format!("Growth of {n} compared with a year earlier, in percent.")),
        (format!("{n} year to date"), format!("TOTALYTD({x}, {d}{end})"), f.clone(), format!("{n} from the start of the year.")),
        (format!("{n} last month"), format!("CALCULATE({x}, DATEADD({d}, -1, MONTH))"), f.clone(), format!("{n} one month earlier.")),
        (format!("{n} % change on last month"), format!("DIVIDE({x} - [{n} last month], [{n} last month])"), "+0.0%;-0.0%;0.0%".into(), format!("Growth of {n} compared with the month before, in percent.")),
        (format!("{n} over 12 months"), format!("CALCULATE({x}, DATESINPERIOD({d}, MAX({d}), -12, MONTH))"), f, format!("{n} over the last twelve months, which evens out the seasons.")),
    ];
    let edits: Vec<MeasureEdit> = list.into_iter().map(|(name, e, format, says)| MeasureEdit { name, expression: Some(e), format: Some(format), folder: Some(format!("Over time\\{n}")), description: Some(says), hidden: None }).collect();
    let table = t.name.clone();
    p.edit_measures(Some(&table), &edits, &[])?;
    Ok(format!("Added {} to {table}, in the folder \"Over time\\{n}\":\n- {}", some(edits.len(), "measure"), edits.iter().map(|e| e.name.clone()).collect::<Vec<_>>().join("\n- ")))
}

pub fn add_relationship(p: &Project, from: &str, to: &str, active: bool) -> Result<String> {
    let m = p.model()?;
    let find = |s: &str| -> Result<(String, String)> {
        let (t, c) = crate::project::field_name(s);
        let t = t.with_context(|| format!("\"{s}\" should read Table[Column]"))?;
        let x = &m.tables[m.table(&t)?];
        let c = x.of("column").find(|i| eq(&i.name, &c)).with_context(|| format!("{t} has no column {c}"))?;
        Ok((x.name.clone(), c.name.clone()))
    };
    let (a, b) = (find(from)?, find(to)?);
    if a.0 == b.0 {
        bail!("both columns are in {}", a.0);
    }
    if m.relations.iter().any(|r| (r.from == a && r.to == b) || (r.from == b && r.to == a)) {
        bail!("{from} and {to} are related already");
    }
    let rival = active && m.relations.iter().any(|r| r.active && ((eq(&r.from.0, &a.0) && eq(&r.to.0, &b.0)) || (eq(&r.from.0, &b.0) && eq(&r.to.0, &a.0))));
    let active = active && !rival;
    let file = m.dir.join("definition").join("relationships.tmdl");
    let old = if file.exists() { text_of(&file)? } else { String::new() };
    let line = format!("relationship {}\n{}\tfromColumn: {}.{}\n\ttoColumn: {}.{}\n", new_id(&format!("{from}{to}")), if active { "" } else { "\tisActive: false\n" }, quote(&a.0), quote(&a.1), quote(&b.0), quote(&b.1));
    let mut c = Change::new(&p.root, &format!("related {from} to {to}"));
    c.put(file, if old.trim().is_empty() { line } else { format!("{}\n\n{line}", old.trim_end()) });
    c.commit()?;
    Ok(format!("Related {}[{}] (many) to {}[{}] (one). The values of {}[{}] must be unique.{}", a.0, a.1, b.0, b.1, b.0, b.1, if rival { " The tables already have an active relationship, so this one is inactive: use it with USERELATIONSHIP." } else { "" }))
}

/// A path to drill down, such as Category, Subcategory, Product.
pub fn add_hierarchy(p: &Project, name: &str, levels: &[String]) -> Result<String> {
    let mut m = p.model()?.clone();
    let name = name.trim();
    if name.is_empty() || levels.len() < 2 {
        bail!("a hierarchy needs a name and at least two levels, the widest first");
    }
    let (first, _) = crate::project::field_name(&levels[0]);
    let table = first.context("write each level as Table[Column]")?;
    let k = m.table(&table)?;
    let t = &mut m.tables[k];
    if t.items.iter().any(|i| ["hierarchy", "column", "measure"].contains(&i.kind.as_str()) && eq(&i.name, name)) {
        bail!("{} already has something called {name}", t.name);
    }
    let mut o = format!("\thierarchy {}\n", quote(name));
    let mut said = vec![];
    for l in levels {
        let (own, c) = crate::project::field_name(l);
        if own.is_some_and(|x| !eq(&x, &t.name)) {
            bail!("all levels have to come from {}", t.name);
        }
        let c = t.of("column").find(|i| eq(&i.name, &c)).with_context(|| format!("{} has no column {c}", t.name))?.name.clone();
        o += &format!("\n\t\tlevel {0}\n\t\t\tcolumn: {0}\n", quote(&c));
        said.push(c);
    }
    t.add(&o)?;
    let mut c = Change::new(&p.root, &format!("added the hierarchy {name}"));
    c.put(t.path.clone(), t.text());
    c.commit()?;
    Ok(format!("Added the hierarchy {name} to {}: {}. On a chart, readers can drill from one level to the next.", t.name, said.join(", then ")))
}

/// A measure that draws a small chart in a table cell: a bar, a bar against a target, or a line over time.
pub fn add_cell_chart(p: &Project, kind: &str, measure: &str, by: Option<&str>, target: Option<&str>, over: Option<&str>) -> Result<String> {
    let m = p.model()?;
    let find = |n: &str| -> Result<(String, String)> {
        let (_, f) = crate::project::field_name(n);
        m.measures().find(|(_, i)| eq(&i.name, &f)).map(|(t, i)| (t.name.clone(), i.name.clone())).with_context(|| format!("there is no measure called {f}"))
    };
    let column = |n: &str| -> Result<(&TableFile, &Item)> {
        let (t, f) = crate::project::field_name(n);
        m.columns().find(|(x, i)| eq(&i.name, &f) && t.as_ref().is_none_or(|t| eq(t, &x.name))).with_context(|| format!("there is no column {n}"))
    };
    let full = |t: &TableFile, c: &str| format!("{}{}", crate::live::tq(&t.name), crate::live::cq(c));
    let (home, value) = find(measure)?;
    let d = crate::compose::page::look_of(p, None)?;
    let rows = |need: &str| -> Result<(String, String)> {
        let (t, c) = column(by.with_context(|| format!("a {need} needs \"by\", the column that makes the rows of the table"))?)?;
        let one = full(t, &c.name);
        // A column sorted by another brings that one along.
        Ok((one.clone(), c.prop("sortByColumn").map_or(one.clone(), |s| format!("{one}, {}", full(t, s.trim_matches('\''))))))
    };
    let (name, dax, says) = match kind {
        "bar" => {
            let (one, all) = rows("bar")?;
            (format!("{value} bar"), crate::svg::model_bar(&value, None, &one, &all, &d.base), format!("{value} as a bar, against the largest row in view."))
        }
        "bullet" => {
            let (one, all) = rows("bullet")?;
            let goal = find(target.context("a bullet needs \"target\", the measure to compare with")?)?.1;
            (format!("{value} against {goal}"), crate::svg::model_bar(&value, Some(&goal), &one, &all, &d.base), format!("{value} as a bar, with a mark where {goal} is."))
        }
        "line" => {
            let (t, c) = column(over.context("a line needs \"over\", a date column, best one with months")?)?;
            // A point for every day would be a scribble.
            let c = t.of("column").find(|x| eq(&x.name, "Month start")).filter(|_| c.prop("dataType") == Some("dateTime")).unwrap_or(c);
            if !matches!(c.prop("dataType"), Some("dateTime" | "int64")) {
                bail!("{} is text. A line needs dates or numbers, such as Date[Month start]", c.name);
            }
            (format!("{value} trend"), crate::svg::model_line(&value, &full(t, &c.name), &d.base), format!("{value} over time as a small line, from its lowest to its highest point."))
        }
        other => bail!("\"{other}\" is not a small chart; use bar, bullet or line"),
    };
    p.edit_measures(Some(&home), &[MeasureEdit { name: name.clone(), expression: Some(dax), format: None, folder: Some("Drawings".into()), description: Some(says), hidden: None }], &[])?;
    Ok(format!("Added the measure \"{name}\". Put it into a table beside {value}, with add_visual or change_visuals."))
}

/// A security role that limits which rows its members see.
pub fn add_role(p: &Project, name: &str, rules: &[(String, String)]) -> Result<String> {
    let m = p.model()?;
    if name.trim().is_empty() || rules.is_empty() || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) {
        bail!("a role needs a plain name and at least one rule");
    }
    let mut o = format!("role {}\n\tmodelPermission: read\n", quote(name));
    for (t, e) in rules {
        let table = &m.tables[m.table(t)?];
        for r in dax::references(e, &m.names()) {
            if let Some(f) = r.field {
                if !table.of("column").any(|c| eq(&c.name, &f)) && r.table.as_ref().is_none_or(|x| eq(x, &table.name)) {
                    bail!("{} has no column {f}", table.name);
                }
            }
        }
        o += &format!("\n\ttablePermission {} = {}\n", quote(&table.name), e.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    let def = m.dir.join("definition");
    let file = def.join("roles").join(format!("{name}.tmdl"));
    let new = !file.exists();
    let mut c = Change::new(&p.root, &format!("set the role {name}"));
    c.put(file, o);
    let model = def.join("model.tmdl");
    let line = format!("ref role {}", quote(name));
    let text = text_of(&model)?;
    if !text.lines().any(|l| l.trim() == line) {
        c.put(model, with_line(&text, &line));
    }
    c.commit()?;
    Ok(format!("{} the role {name}. In Power BI Desktop, check it under Modeling, View as. Add its members in the Power BI service after publishing.", if new { "Added" } else { "Replaced" }))
}

/// Writes descriptions for measures, columns and tables.
pub fn describe(p: &Project, items: &[(String, String)]) -> Result<String> {
    let mut m = p.model()?.clone();
    let mut touched = std::collections::BTreeSet::new();
    for (what, says) in items {
        let (t, f) = crate::project::field_name(what);
        let at = (0..m.tables.len()).find_map(|k| {
            let x = &m.tables[k];
            let fits = t.as_ref().is_none_or(|t| eq(t, &x.name));
            ["measure", "column"].into_iter().find(|kind| fits && x.of(kind).any(|i| eq(&i.name, &f))).map(|kind| (k, kind))
        });
        let (k, kind) = at.with_context(|| format!("there is no measure or column \"{what}\""))?;
        m.tables[k].describe(kind, &f, says)?;
        touched.insert(k);
    }
    let mut c = Change::new(&p.root, &format!("described {} fields", items.len()));
    for k in touched {
        c.put(m.tables[k].path.clone(), m.tables[k].text());
    }
    c.commit()?;
    Ok(format!("Wrote {}.", some(items.len(), "description")))
}

/// Lays out the formulas of every measure, or of the ones named.
pub fn format_measures(p: &Project, only: &[String]) -> Result<String> {
    let mut m = p.model()?.clone();
    let mut c = Change::new(&p.root, "laid out formulas");
    let mut n = 0;
    for t in &mut m.tables {
        let todo: Vec<(String, String)> = t.of("measure").filter(|i| only.is_empty() || only.iter().any(|o| eq(o, &i.name))).filter(|i| !i.expression.contains("data:image")).map(|i| (i.name.clone(), dax::format(&i.expression))).filter(|(n, e)| t.of("measure").any(|i| i.name == *n && i.expression != *e)).collect();
        for (name, e) in &todo {
            t.set_measure(&MeasureEdit { name: name.clone(), expression: Some(e.clone()), ..Default::default() })?;
            n += 1;
        }
        if !todo.is_empty() {
            c.put(t.path.clone(), t.text());
        }
    }
    c.commit()?;
    Ok(if n == 0 { "Every formula was laid out well already.".into() } else { format!("Laid out {}. The results are exactly what they were.", some(n, "formula")) })
}

/// The project written down for the people who use it.
pub fn document(p: &Project) -> Result<String> {
    let mut o = format!("# {}\n", p.name);
    if let Some(m) = &p.model {
        let shown = |t: &&TableFile| !t.name.contains("DateTable");
        o += "\n## Measures\n\n| Measure | What it is | Formula |\n|---|---|---|\n";
        for (t, i) in m.measures().filter(|(_, i)| !i.has("isHidden")) {
            let e = i.expression.split_whitespace().collect::<Vec<_>>().join(" ");
            let e = if e.len() > 180 { format!("{}...", e.chars().take(180).collect::<String>()) } else { e };
            let _ = t;
            o += &format!("| {} | {} | `{}` |\n", i.name, i.description.replace('\n', " "), e.replace('|', "\\|"));
        }
        for t in m.tables.iter().filter(shown) {
            o += &format!("\n## Table: {}\n\n| Column | Type | Notes |\n|---|---|---|\n", t.name);
            for c in t.of("column") {
                let mut n = vec![];
                if !c.description.is_empty() {
                    n.push(c.description.replace('\n', " "));
                }
                if !c.expression.is_empty() {
                    n.push(format!("Calculated: `{}`", c.expression.split_whitespace().collect::<Vec<_>>().join(" ").replace('|', "\\|")));
                }
                if c.has("isHidden") {
                    n.push("Hidden".into());
                }
                o += &format!("| {} | {} | {} |\n", c.name, c.prop("dataType").unwrap_or(""), n.join(". "));
            }
        }
        if !m.relations.is_empty() {
            o += "\n## Relationships\n\n";
            for r in &m.relations {
                o += &format!("- {}[{}] to {}[{}]{}\n", r.from.0, r.from.1, r.to.0, r.to.1, if r.active { "" } else { " (inactive)" });
            }
        }
    }
    let uses = p.uses();
    for g in pages(&p.report) {
        o += &format!("\n## Page: {}\n\n", g.name);
        for i in g.items.iter().filter(|i| crate::memory::is_data(&i.kind)) {
            let f: Vec<String> = uses.iter().filter(|u| u.visual == i.id && u.page == g.name).map(|u| u.field.clone()).collect();
            o += &format!("- {}{}: {}\n", i.kind, i.title.as_ref().filter(|t| !t.is_empty()).map(|t| format!(" \"{t}\"")).unwrap_or_default(), f.join(", "));
        }
    }
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{tests::sample, undo};

    #[test]
    fn advice_is_given_and_taken() {
        let root = sample("advice");
        let open = || Project::open(&root).unwrap();
        let a = best_practices(&open(), false).unwrap();
        assert!(a.contains("Sales[Amount]") && a.contains("Sales[CustomerKey]") && a.contains("Share (suggested: 0.0%)") && a.contains("can be fixed") && a.contains("DIVIDE"), "{a}");
        let b = best_practices(&open(), true).unwrap();
        assert!(b.starts_with("Put right 3 settings") && !b.contains("[can be fixed]"), "{b}");
        let p = open();
        let m = p.model().unwrap();
        assert!(m.columns().any(|(_, c)| c.name == "CustomerKey" && c.has("isHidden")));
        assert!(m.measures().any(|(_, i)| i.name == "Share" && i.prop("formatString") == Some("0.0%") && i.prop("displayFolder") == Some("Ratios")));
        undo(&root, false).unwrap();
        assert!(best_practices(&open(), false).unwrap().contains("Sales[CustomerKey]"));
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn dates_roles_and_relations() {
        let root = sample("dates");
        let open = || Project::open(&root).unwrap();
        assert!(add_date_table(&open(), None, 1).unwrap_err().to_string().contains("no column"));
        let f = root.join("Shop.SemanticModel/definition/tables/Sales.tmdl");
        let s = std::fs::read_to_string(&f).unwrap().replace("\tcolumn CustomerKey", "\tcolumn 'Sold On'\n\t\tdataType: dateTime\n\t\tsourceColumn: Sold On\n\n\tcolumn CustomerKey");
        std::fs::write(&f, s).unwrap();
        assert!(add_time_measures(&open(), "Total Sales", None).unwrap_err().to_string().contains("add_date_table"));
        add_date_table(&open(), None, 4).unwrap();
        let p = open();
        let m = p.model().unwrap();
        let d = &m.tables[m.table("Date").unwrap()];
        assert!(d.of("column").count() == 12 && m.relations.len() == 2 && m.relations[1].to == ("Date".into(), "Date".into()));
        assert_eq!(p.broken(), Vec::<String>::new());
        add_time_measures(&open(), "[total sales]", Some("3/31")).unwrap();
        assert_eq!(open().broken(), Vec::<String>::new());
        assert!(open().model().unwrap().measures().any(|(_, i)| i.name == "Total Sales year to date" && i.expression.contains("\"3/31\"")));
        assert!(add_relationship(&open(), "Sales[CustomerKey]", "Customer[Key]", true).unwrap_err().to_string().contains("already"));
        assert!(add_relationship(&open(), "Sales[Amount]", "Customer[Key]", true).unwrap().contains("inactive"));
        assert!(add_hierarchy(&open(), "Place", &["Customer[Region]".into(), "Sales[Amount]".into()]).is_err());
        add_hierarchy(&open(), "Place", &["Customer[Region]".into(), "Customer[Phone]".into()]).unwrap();
        let p = open();
        let c = &p.model().unwrap().tables[p.model().unwrap().table("Customer").unwrap()];
        assert!(c.of("hierarchy").any(|h| h.name == "Place") && c.of("column").count() == 3);
        add_cell_chart(&open(), "bar", "Total Sales", Some("Customer[Region]"), None, None).unwrap();
        add_cell_chart(&open(), "bullet", "Total Sales", Some("Customer[Region]"), Some("Share"), None).unwrap();
        add_cell_chart(&open(), "line", "Total Sales", None, None, Some("Date[Date]")).unwrap();
        assert!(add_cell_chart(&open(), "line", "Total Sales", None, None, Some("Customer[Region]")).unwrap_err().to_string().contains("is text"));
        assert!(open().model().unwrap().measures().filter(|(_, i)| i.prop("dataCategory") == Some("ImageUrl")).count() == 3);
        assert_eq!(open().broken(), Vec::<String>::new());
        assert!(add_role(&open(), "North", &[("Customer".into(), "[Regio] = \"North\"".into())]).is_err());
        add_role(&open(), "North", &[("Customer".into(), "[Region] = \"North\"".into())]).unwrap();
        assert!(std::fs::read_to_string(root.join("Shop.SemanticModel/definition/model.tmdl")).unwrap().contains("ref role North"));
        describe(&open(), &[("Sales[Amount]".into(), "Net of tax".into()), ("Share".into(), "Part of the whole".into())]).unwrap();
        let doc = document(&open()).unwrap();
        assert!(doc.contains("| Share | Part of the whole |") && doc.contains("Net of tax") && doc.contains("## Page: Overview"), "{doc}");
        format_measures(&open(), &[]).unwrap();
        assert!(format_measures(&open(), &[]).unwrap().contains("already"));
        assert_eq!(open().broken(), Vec::<String>::new());
        std::fs::remove_dir_all(root).ok();
    }
}
