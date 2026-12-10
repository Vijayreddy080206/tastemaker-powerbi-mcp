//! The skills that work on an open Power BI window or on project files.
use crate::app::Reply;
use crate::camera::{self, photograph};
use crate::critic::judge;
use crate::data::some;
use crate::dax;
use crate::engine::{self, as_text, query, window};
use crate::memory::pages;
use crate::project::{self, Project};
use crate::tmdl::MeasureEdit;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// What would undo each change made to an open model, the latest last.
static LIVE_UNDO: Mutex<Vec<(u32, String, Vec<Value>)>> = Mutex::new(vec![]);

pub fn strings(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        Value::String(s) if !s.trim().is_empty() => vec![s.clone()],
        _ => vec![],
    }
}

/// A text that says something.
pub fn word(v: &Value) -> Option<String> {
    v.as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Assistants send numbers as text often enough to allow for it.
pub fn number(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

pub fn truth(v: &Value) -> Option<bool> {
    v.as_bool().or_else(|| v.as_str().map(|s| s.eq_ignore_ascii_case("true")))
}

fn text(s: impl Into<String>) -> Result<Reply> {
    Ok(Reply { text: s.into(), images: vec![] })
}

// ---- an open window -----------------------------------------------------------------------------

pub fn windows() -> Result<Reply> {
    let all = engine::windows();
    if all.is_empty() {
        return text("No open Power BI Desktop window answered. Open a report with desktop_open, or check that \"Enable external tool access to Power BI Desktop through secure local APIs\" is on under Options, Security.");
    }
    text(all.iter().map(|w| format!("- {}{}", if w.file.is_empty() { "a new, unsaved report" } else { &w.file }, if w.unsaved { " (has unsaved changes)" } else { "" })).collect::<Vec<_>>().join("\n"))
}

pub fn open(file: &Path) -> Result<Reply> {
    let file = std::path::absolute(file)?;
    if !file.exists() || !file.extension().is_some_and(|e| e == "pbip" || e == "pbix") {
        bail!("{} is not a .pbip or .pbix file", file.display());
    }
    let want = camera::plain(&file.to_string_lossy());
    if engine::windows().iter().any(|w| camera::plain(&w.file) == want) {
        return text("That report is open already.");
    }
    camera::start(&file, false)?;
    let end = std::time::Instant::now() + std::time::Duration::from_secs(150);
    while std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        if engine::windows().iter().any(|w| camera::plain(&w.file) == want) {
            return text(format!("Opened {}. If it asks for a refresh, call desktop_refresh.", file.display()));
        }
    }
    bail!("Power BI Desktop did not report the file as open within 150 seconds. It may still be loading, or waiting at a message")
}

pub fn live_model(hint: Option<&str>) -> Result<Reply> {
    let w = window(hint)?;
    let m = engine::model(w.pid)?;
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    let mut o = format!("{}\n\nTABLES\n", w.file);
    let mut measures = vec![];
    for t in m["tables"].as_array().into_iter().flatten().filter(|t| !s(&t["name"]).contains("DateTable")) {
        let cols: Vec<String> = t["columns"].as_array().into_iter().flatten().map(|c| format!("{} ({}{})", s(&c["name"]), s(&c["type"]).to_lowercase(), if c["hidden"] == true { ", hidden" } else { "" })).collect();
        o += &format!("- {}: {}\n", s(&t["name"]), cols.join(", "));
        for x in t["measures"].as_array().into_iter().flatten() {
            let e = s(&x["expression"]).split_whitespace().collect::<Vec<_>>().join(" ");
            let bad = s(&x["error"]);
            measures.push(format!("- {}[{}] = {}{}", s(&t["name"]), s(&x["name"]), e.chars().take(120).collect::<String>(), if bad.is_empty() { String::new() } else { format!("\n  BROKEN: {}", bad.chars().take(160).collect::<String>()) }));
        }
    }
    o += &format!("\nMEASURES ({})\n{}\n\nRELATIONSHIPS\n", measures.len(), measures.join("\n"));
    let rel: Vec<String> = m["relationships"].as_array().into_iter().flatten().map(|r| format!("- {} to {}{}{}", s(&r["from"]), s(&r["to"]), if r["active"] == true { "" } else { ", inactive" }, if r["both"] == true { ", filters both ways" } else { "" })).collect();
    o += &if rel.is_empty() { "- none".into() } else { rel.join("\n") };
    text(o)
}

pub fn live_query(hint: Option<&str>, q: &str, max: usize) -> Result<Reply> {
    text(as_text(&query(window(hint)?.pid, q, max.clamp(1, 1000))?))
}

/// Reads measure edits as an assistant writes them.
fn edits(v: &Value) -> Result<Vec<MeasureEdit>> {
    let list = v.as_array().context("\"measures\" should be a list")?;
    list.iter()
        .map(|m| {
            let s = |k: &str| m[k].as_str().map(String::from);
            let name = s("name").filter(|n| !n.trim().is_empty()).context("each measure needs a name")?;
            Ok(MeasureEdit { name, expression: s("expression").map(|e| e.trim().trim_start_matches('=').trim().to_string()), format: s("format"), folder: s("folder"), description: s("description"), hidden: truth(&m["hidden"]) })
        })
        .collect()
}

pub fn live_measures(hint: Option<&str>, table: Option<&str>, set: &Value, delete: &[String]) -> Result<Reply> {
    let w = window(hint)?;
    let set = if set.is_null() { vec![] } else { edits(set)? };
    let mut changes: Vec<Value> = delete.iter().map(|n| json!({"action": "delete", "name": project::field_name(n).1})).collect();
    changes.extend(set.iter().map(|m| json!({"action": "set", "table": table, "name": m.name, "expression": m.expression, "format": m.format, "folder": m.folder, "description": m.description, "hidden": m.hidden})));
    if changes.is_empty() {
        bail!("give \"measures\" to add or change, or names to \"delete\"");
    }
    let (undo, bad) = engine::measures(w.pid, &changes)?;
    if !bad.is_empty() {
        // A measure that cannot be calculated helps nobody: take the whole change back and say why.
        engine::measures(w.pid, &undo)?;
        bail!("nothing was changed, because Power BI cannot calculate: {}", bad.iter().map(|(n, e)| format!("{n}: {}", e.chars().take(220).collect::<String>())).collect::<Vec<_>>().join("; "));
    }
    let label = some(changes.len(), "measure");
    LIVE_UNDO.lock().unwrap_or_else(|e| e.into_inner()).push((w.pid, label.clone(), undo));
    let values: Vec<String> = set.iter().filter_map(|m| query(w.pid, &format!("EVALUATE ROW(\"v\", [{}])", m.name.replace(']', "]]")), 1).ok().and_then(|r| r.rows.first().and_then(|r| r.first()).map(|v| format!("- {} is now {}", m.name, v.as_str().unwrap_or("blank"))))).collect();
    text(format!("Changed {label} in the open report.\n{}\nSave in Power BI Desktop to keep it, or call undo_change.", values.join("\n")))
}

pub fn live_refresh(hint: Option<&str>, table: Option<&str>) -> Result<Reply> {
    let w = window(hint)?;
    let ms = engine::refresh(w.pid, table)?;
    camera::ask(w.pid, "file.reload/v1", json!({"reloadModelDefinition": false}), 60).ok();
    text(format!("Refreshed {} in {:.1} seconds. Save in Power BI Desktop to keep the data.", table.unwrap_or("all tables"), ms as f64 / 1000.0))
}

pub fn live_reload(hint: Option<&str>) -> Result<Reply> {
    let w = window(hint)?;
    if w.unsaved {
        bail!("this window has unsaved changes, and Power BI does not reload then. Ask the person to save them, or to close the window without saving; desktop_open opens the new files");
    }
    let go = || camera::ask(w.pid, "file.reload/v1", json!({"reloadModelDefinition": true}), 60);
    let mut done = go();
    // Power BI raises the level of a model when it opens it, and takes files back only at that level.
    let level = done.as_ref().err().and_then(|e| format!("{e:#}").split("Current CompatibilityLevel: '").nth(1)?.split('\'').next()?.parse::<u32>().ok());
    if let Some(n) = level {
        let f = Project::open(Path::new(&w.file))?.model()?.dir.join("definition").join("database.tmdl");
        let old = crate::tmdl::text_of(&f)?;
        let new: Vec<String> = old.lines().map(|l| if l.trim_start().starts_with("compatibilityLevel:") { format!("\tcompatibilityLevel: {n}") } else { l.to_string() }).collect();
        std::fs::write(&f, new.join("\n") + "\n").with_context(|| format!("cannot write {}", f.display()))?;
        done = go();
    }
    done.context("the report was not reloaded. Power BI may be asking a question in its window")?;
    text("Reloaded the report from its files.")
}

pub fn live_speed(hint: Option<&str>, what: &str, runs: usize) -> Result<Reply> {
    let w = window(hint)?;
    let head = what.trim().to_uppercase();
    let q = if head.starts_with("EVALUATE") || head.starts_with("DEFINE") { what.to_string() } else { format!("EVALUATE ROW(\"v\", {})", if what.contains(['[', '(']) { what.trim().to_string() } else { format!("[{}]", what.trim()) }) };
    let (cold, warm) = engine::timing(w.pid, &q, runs)?;
    let verdict = match cold {
        0..=120 => "Fast: nobody will notice it.",
        121..=500 => "Fine for one visual. A page full of these would feel slow.",
        501..=2000 => "Slow enough to notice. review_dax may show why.",
        _ => "Too slow for a report people click around in. Start with review_dax and desktop_sizes.",
    };
    text(format!("First time: {cold} ms. Repeated: {warm} ms. {verdict}"))
}

pub fn live_sizes(hint: Option<&str>) -> Result<Reply> {
    let w = window(hint)?;
    let cell = |r: &[Value], i: usize| r.get(i).and_then(Value::as_str).unwrap_or("").to_string();
    let size = |s: String| s.parse::<f64>().unwrap_or(0.0);
    let mut cols: BTreeMap<(String, String), f64> = BTreeMap::new();
    let clean = |c: String| c.rsplit_once(" (").map(|x| x.0.to_string()).unwrap_or(c);
    for r in query(w.pid, "SELECT [DIMENSION_NAME], [COLUMN_ID], [DICTIONARY_SIZE] FROM $SYSTEM.DISCOVER_STORAGE_TABLE_COLUMNS WHERE [COLUMN_TYPE] = 'BASIC_DATA'", 5000)?.rows {
        *cols.entry((cell(&r, 0), clean(cell(&r, 1)))).or_default() += size(cell(&r, 2));
    }
    let mut rows: BTreeMap<String, f64> = BTreeMap::new();
    for r in query(w.pid, "SELECT [DIMENSION_NAME], [TABLE_ID], [COLUMN_ID], [USED_SIZE], [RECORDS_COUNT] FROM $SYSTEM.DISCOVER_STORAGE_TABLE_COLUMN_SEGMENTS", 20000)?.rows {
        let (t, c) = (cell(&r, 0), clean(cell(&r, 2)));
        if let Some(x) = cols.get_mut(&(t.clone(), c)) {
            *x += size(cell(&r, 3));
            let n = size(cell(&r, 4));
            rows.entry(t).and_modify(|v| *v = v.max(n)).or_insert(n);
        }
    }
    let total: f64 = cols.values().sum();
    let mut all: Vec<_> = cols.into_iter().collect();
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    let kb = |b: f64| if b > 1_048_576.0 { format!("{:.1} MB", b / 1_048_576.0) } else { format!("{:.0} KB", b / 1024.0) };
    let mut o = format!("The data takes {} in memory. The largest columns:\n", kb(total));
    for ((t, c), b) in all.iter().take(15) {
        o += &format!("- {t}[{c}]: {} ({:.0}%)\n", kb(*b), 100.0 * b / total.max(1.0));
    }
    o += "Rows: ";
    o += &rows.iter().map(|(t, n)| format!("{t} {n:.0}")).collect::<Vec<_>>().join(", ");
    text(o + "\nColumns with many different values (identifiers, times, long texts) cost the most. Remove the ones no visual needs; find_unused lists them.")
}

pub fn live_photo(hint: Option<&str>, folder: Option<&Path>) -> Result<Reply> {
    let w = window(hint)?;
    if !w.file.to_lowercase().ends_with(".pbip") {
        bail!("only reports saved as a project (.pbip) can be photographed while open");
    }
    let p = Project::open(Path::new(&w.file))?;
    let out = folder.map(Path::to_path_buf).unwrap_or_else(|| std::env::temp_dir().join("tastemaker-photos"));
    std::fs::create_dir_all(&out)?;
    let mut r = Reply::default();
    let mut covered = false;
    for g in pages(&p.report).iter().take(6) {
        let (id, name) = (g.folder.split('/').nth(2).unwrap_or(""), g.name.as_str());
        let file = out.join(format!("{}.png", name.replace(|c: char| !c.is_alphanumeric() && c != ' ', "_")));
        camera::snap_settled(w.pid, id, (0.0, g.w, g.h), 1.2, &file)?;
        covered |= crate::critic::covered(&file, g).unwrap_or(false);
        r.text += &format!("Photographed \"{name}\" as it looks now: {}\n", file.display());
        r.images.push(file);
    }
    if covered {
        r.text += "A message from Power BI lies over the top of the pages. It is not part of the report. If it asks for a refresh that was done already, the person can close it.\n";
    }
    Ok(r)
}

/// Checks measures against answers somebody knows to be right.
pub fn test_measures(hint: Option<&str>, tests: &Value) -> Result<Reply> {
    let w = window(hint)?;
    let list = tests.as_array().filter(|a| !a.is_empty()).context("\"tests\" should be a list of {measure, expected, where}")?;
    let (mut o, mut failed) = (String::new(), 0);
    for t in list {
        let m = t["measure"].as_str().context("each test needs a measure")?;
        let e = if m.contains(['[', '(']) { m.to_string() } else { format!("[{m}]") };
        let filters: Vec<String> = strings(&t["where"])
            .iter()
            .map(|f| {
                f.split_once('=')
                    .map(|(c, v)| {
                        let v = v.trim().trim_matches('"');
                        format!("{} = {}", c.trim(), if v.parse::<f64>().is_ok() { v.to_string() } else { format!("\"{v}\"") })
                    })
                    .unwrap_or(f.clone())
            })
            .collect();
        let q = if filters.is_empty() { format!("EVALUATE ROW(\"v\", {e})") } else { format!("EVALUATE ROW(\"v\", CALCULATE({e}, {}))", filters.join(", ")) };
        let want = t["expected"].as_str().map(String::from).unwrap_or_else(|| t["expected"].to_string());
        let got = query(w.pid, &q, 1).map(|r| r.rows.first().and_then(|r| r.first()).and_then(|v| v.as_str().map(String::from)).unwrap_or_default());
        let label = format!("{m}{}", if filters.is_empty() { String::new() } else { format!(" where {}", filters.join(" and ")) });
        match got {
            Ok(g) if crate::app::near(&want, &g) => o += &format!("pass  {label} = {g}\n"),
            Ok(g) => {
                failed += 1;
                o += &format!("FAIL  {label}: expected {want}, got {}\n", if g.is_empty() { "nothing" } else { &g });
            }
            Err(x) => {
                failed += 1;
                o += &format!("FAIL  {label}: {x}\n");
            }
        }
    }
    text(format!("{} of {} tests passed.\n{o}", list.len() - failed, list.len()))
}

/// (the words, the number behind them) for a count or a measure, as Power BI sends it.
fn figure(v: Option<&Value>) -> (String, f64) {
    let n = v.and_then(number).unwrap_or(0.0);
    (crate::live::thousands(n, if n.fract() == 0.0 || n.abs() >= 1000.0 { 0 } else { 2 }), n)
}

fn table_of(field: &Value) -> Option<(String, String)> {
    let (t, c) = project::field_name(field.as_str()?);
    Some((t?, c))
}

/// What the members of each security role can see, next to what there is.
pub fn test_roles(hint: Option<&str>, measure: Option<&str>) -> Result<Reply> {
    let w = window(hint)?;
    let roles = engine::roles(w.pid)?;
    if roles.is_empty() {
        return text("This model has no security roles: everybody who can open the report sees every row. add_role makes one.");
    }
    let m = engine::model(w.pid)?;
    let tables: Vec<String> = m["tables"].as_array().into_iter().flatten().filter(|t| t["hidden"] != true && t["columns"].as_array().is_some_and(|c| !c.is_empty())).filter_map(|t| t["name"].as_str().map(String::from)).filter(|t| !t.contains("DateTable")).take(30).collect();
    let mut parts: Vec<String> = tables.iter().enumerate().map(|(i, t)| format!("\"t{i}\", COUNTROWS({})", crate::live::tq(t))).collect();
    let name = measure.map(|m| project::field_name(m).1);
    parts.extend(name.iter().map(|m| format!("\"m\", {}", crate::live::cq(m))));
    let q = format!("EVALUATE ROW({})", parts.join(", "));
    let all = query(w.pid, &q, 1)?.rows.into_iter().next().context("Power BI returned nothing")?;
    let mut o = String::new();
    for (role, rules) in &roles {
        o += &format!("{role}: {}\n", if rules.is_empty() { "no rules".into() } else { rules.iter().map(|(t, f)| format!("{t} where {}", f.split_whitespace().collect::<Vec<_>>().join(" "))).collect::<Vec<_>>().join("; ") });
        let seen = match engine::query_as(w.pid, Some(role), &q, 1) {
            Ok(r) => r.rows.into_iter().next().unwrap_or_default(),
            Err(e) => {
                o += &format!("  DOES NOT WORK: {e}\n");
                continue;
            }
        };
        let mut less = vec![];
        let mut nothing = false;
        for (i, t) in tables.iter().enumerate() {
            let (a, b) = (figure(seen.get(i)), figure(all.get(i)));
            if a.1 < b.1 {
                less.push(format!("{} of {} rows of {t}", a.0, b.0));
                nothing |= a.1 == 0.0;
            }
        }
        o += &if less.is_empty() { "  WARNING: its members see every row of every table.\n".to_string() } else { format!("  sees {}\n", less.join(", ")) };
        if nothing {
            o += "  WARNING: one of these is empty for its members. Check the condition and the spelling of its values.\n";
        }
        if rules.iter().any(|r| r.1.to_uppercase().contains("USERPRINCIPALNAME") || r.1.to_uppercase().contains("USERNAME")) {
            o += "  It depends on who is signed in. Here that is you; check others under Modeling, View as.\n";
        }
        if let Some(n) = &name {
            o += &format!("  {n}: {} of {}\n", figure(seen.last()).0, figure(all.last()).0);
        }
    }
    text(o)
}

/// Rows whose key finds nothing in the related table. They end up under "(Blank)", or vanish from totals.
pub fn check_keys(hint: Option<&str>) -> Result<Reply> {
    let w = window(hint)?;
    let m = engine::model(w.pid)?;
    let all: Vec<&Value> = m["relationships"].as_array().into_iter().flatten().filter(|r| !r["to"].as_str().unwrap_or("").contains("DateTable")).collect();
    if all.is_empty() {
        return text("The tables of this model are not related to each other, so there are no keys to check.");
    }
    let (mut o, mut wrong) = (String::new(), 0);
    for r in &all {
        let (Some((ft, fc)), Some((tt, tc))) = (table_of(&r["from"]), table_of(&r["to"])) else { continue };
        let (f, k) = (crate::live::tq(&ft), format!("{}{}", crate::live::tq(&ft), crate::live::cq(&fc)));
        let d = format!("{}{}", crate::live::tq(&tt), crate::live::cq(&tc));
        let q = format!("EVALUATE VAR lost_keys = FILTER(EXCEPT(DISTINCT({k}), DISTINCT({d})), NOT ISBLANK({k})) RETURN ROW(\"rows\", COUNTROWS({f}), \"lost\", COUNTROWS(lost_keys), \"lost_rows\", CALCULATE(COUNTROWS({f}), TREATAS(lost_keys, {k})), \"empty\", COUNTROWS(FILTER({f}, ISBLANK({k}))), \"some\", CONCATENATEX(TOPN(5, lost_keys, {k}, ASC), {k}, \", \"))");
        let label = format!("{ft}[{fc}] to {tt}[{tc}]");
        let row = match query(w.pid, &q, 1) {
            Ok(r) => r.rows.into_iter().next().unwrap_or_default(),
            Err(e) => {
                o += &format!("- {label}: could not be checked ({e})\n");
                continue;
            }
        };
        let n = |i: usize| figure(row.get(i));
        // Keys that match nothing only count as lost rows if there are such keys.
        let (rows, lost, lost_rows, empty) = (n(0), n(1), if n(1).1 > 0.0 { n(2) } else { ("0".into(), 0.0) }, n(3));
        if lost.1 + empty.1 == 0.0 {
            o += &format!("- {label}: every key has its match\n");
            continue;
        }
        wrong += 1;
        let part = |x: f64| format!("{:.1}%", 100.0 * x / rows.1.max(1.0));
        let mut says = vec![];
        if lost.1 > 0.0 {
            says.push(format!("{} key{} no match in {tt} ({}{}), in {} rows ({})", lost.0, if lost.1 == 1.0 { " has" } else { "s have" }, row.get(4).and_then(Value::as_str).unwrap_or(""), if lost.1 > 5.0 { ", ..." } else { "" }, lost_rows.0, part(lost_rows.1)));
        }
        if empty.1 > 0.0 {
            says.push(format!("{} rows have no key at all ({})", empty.0, part(empty.1)));
        }
        o += &format!("- {label}: {}\n", says.join("; "));
    }
    text(if wrong == 0 { format!("All keys match.\n{o}") } else { format!("{o}\nCharts by a column of the related table show these rows as (Blank). Add the missing rows to that table, or replace the key with one that means \"unknown\".") })
}

// ---- project files ------------------------------------------------------------------------------

pub fn check_project(p: &Project) -> Result<Reply> {
    let mut o: Vec<String> = p.broken();
    o.extend(p.languages());
    if let Some(m) = &p.model {
        let measures: Vec<String> = m.measures().map(|x| x.1.name.clone()).collect();
        let columns: Vec<(String, String)> = m.columns().map(|x| (x.0.name.clone(), x.1.name.clone())).collect();
        for (_, i) in m.measures() {
            o.extend(dax::review(&i.expression, &measures, &columns).into_iter().filter(|r| r.kind == "wrong" && !r.says.contains("nothing called")).map(|r| format!("{}: {}", i.name, r.says)));
        }
    }
    for g in pages(&p.report) {
        o.extend(judge(&g).tells.into_iter().filter(|t| ["overlapping visuals", "off the page"].contains(&t.sign)).map(|t| format!("page \"{}\": {} ({})", g.name, t.sign, t.seen)));
    }
    text(if o.is_empty() { "Nothing is broken: every visual and formula refers to something that exists, and nothing overlaps or leaves its page.".into() } else { format!("{} problem{}:\n- {}", o.len(), if o.len() == 1 { "" } else { "s" }, o.join("\n- ")) })
}

pub fn edit_measures(p: &Project, table: Option<&str>, set: &Value, delete: &[String]) -> Result<Reply> {
    let set = if set.is_null() { vec![] } else { edits(set)? };
    if set.is_empty() && delete.is_empty() {
        bail!("give \"measures\" to add or change, or names to \"delete\"");
    }
    text(p.edit_measures(table, &set, delete)?)
}

pub fn unused(p: &Project) -> Result<Reply> {
    let (m, c) = p.unused()?;
    if m.is_empty() && c.is_empty() {
        return text("Everything in the model is used.");
    }
    let show = |v: &[String]| if v.is_empty() { "none".into() } else { v.join(", ") };
    text(format!("Measures no visual needs, directly or through another measure ({}): {}\n\nColumns nothing uses ({}): {}\n\nCheck with the owner before removing anything: other reports may use this model.", m.len(), show(&m), c.len(), show(&c)))
}

pub fn review_dax(p: Option<&Project>, expression: Option<&str>) -> Result<Reply> {
    let m = p.and_then(|p| p.model.as_ref());
    let measures: Vec<String> = m.iter().flat_map(|m| m.measures()).map(|x| x.1.name.clone()).collect();
    let columns: Vec<(String, String)> = m.iter().flat_map(|m| m.columns()).map(|x| (x.0.name.clone(), x.1.name.clone())).collect();
    if let Some(e) = expression.filter(|e| !e.trim().is_empty()) {
        let r = dax::review(e, &measures, &columns);
        return text(format!("{}\n\nLaid out:\n{}", if r.is_empty() { "Nothing to criticise.".into() } else { r.iter().map(|r| format!("- ({}) {}", r.kind, r.says)).collect::<Vec<_>>().join("\n") }, dax::format(e)));
    }
    let m = m.context("give an expression, or a project whose measures should be reviewed")?;
    let mut o = String::new();
    let mut n = 0;
    for (_, i) in m.measures().filter(|(_, i)| !i.expression.contains("data:image")) {
        let r = dax::review(&i.expression, &measures, &columns);
        n += usize::from(!r.is_empty());
        if !r.is_empty() && n <= 40 {
            o += &format!("{}\n{}\n", i.name, r.iter().map(|r| format!("  - ({}) {}", r.kind, r.says)).collect::<Vec<_>>().join("\n"));
        }
    }
    text(if n == 0 { "Nothing to criticise in any measure.".into() } else { format!("{n} of {} measures deserve a look:\n{o}", m.measures().count()) })
}

pub fn document(p: &Project, file: Option<&Path>) -> Result<Reply> {
    let f = file.map(Path::to_path_buf).unwrap_or_else(|| p.root.join(format!("{} documentation.md", p.name)));
    std::fs::write(&f, crate::advise::document(p)?).with_context(|| format!("cannot write {}", f.display()))?;
    let none = p.model.iter().flat_map(|m| m.measures()).filter(|(_, i)| i.description.is_empty() && !i.has("isHidden")).count();
    text(format!("Wrote {}.{}", f.display(), if none > 0 { format!(" {} {} no description yet; write_descriptions adds them.", some(none, "measure"), if none == 1 { "has" } else { "have" }) } else { String::new() }))
}

pub fn undo(project: Option<&Path>, anyway: bool) -> Result<Reply> {
    if let Some(p) = project {
        return text(format!("Took back: {}. If the report is open, call desktop_reload.", project::undo(&Project::open(p)?.root, anyway)?));
    }
    let last = LIVE_UNDO.lock().unwrap_or_else(|e| e.into_inner()).pop();
    let (pid, label, changes) = last.context("nothing was changed in an open report. To undo a change to files, give the project")?;
    engine::measures(pid, &changes)?;
    text(format!("Took back the change to {label} in the open report."))
}

/// A picture of every page in one PDF, for people without Power BI.
pub fn pdf(pbip: &Path, file: Option<&Path>) -> Result<Reply> {
    let pbip = std::path::absolute(pbip)?;
    let dir = std::env::temp_dir().join(format!("tm_pdf_{}", std::process::id()));
    let shot = photograph(&pbip, &dir, &[], 2.0);
    let done = shot.and_then(|s| {
        let out = file.map(Path::to_path_buf).unwrap_or_else(|| pbip.with_extension("pdf"));
        let files: Vec<PathBuf> = s.photos.iter().map(|p| p.1.clone()).collect();
        std::fs::write(&out, make_pdf(&files)?).with_context(|| format!("cannot write {}", out.display()))?;
        text(format!("Wrote {} ({}). It shows the report as it is now; filters do not work in a PDF.", out.display(), some(files.len(), "page")))
    });
    std::fs::remove_dir_all(dir).ok();
    done
}

fn make_pdf(pictures: &[PathBuf]) -> Result<Vec<u8>> {
    let mut objects: Vec<Vec<u8>> = vec![b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(), vec![]];
    let mut kids = vec![];
    for f in pictures {
        let img = image::open(f)?.to_rgb8();
        let mut jpg = vec![];
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 92).encode_image(&img)?;
        // 13.33 inches wide, the size of a slide.
        let (w, h) = (960.0, 960.0 * img.height() as f64 / img.width() as f64);
        let n = objects.len() + 1;
        kids.push(format!("{n} 0 R"));
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h:.1}] /Contents {} 0 R /Resources << /XObject << /P {} 0 R >> >> >>", n + 1, n + 2).into_bytes());
        let draw = format!("q {w} 0 0 {h:.1} 0 0 cm /P Do Q");
        objects.push(format!("<< /Length {} >>\nstream\n{draw}\nendstream", draw.len()).into_bytes());
        let mut o = format!("<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n", img.width(), img.height(), jpg.len()).into_bytes();
        o.extend(jpg);
        o.extend(b"\nendstream");
        objects.push(o);
    }
    if kids.is_empty() {
        bail!("there are no pages to put into a PDF");
    }
    objects[1] = format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), kids.len()).into_bytes();
    let mut out = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut at = vec![];
    for (i, o) in objects.iter().enumerate() {
        at.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).bytes());
        out.extend(o);
        out.extend(b"\nendobj\n");
    }
    let start = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    at.iter().for_each(|a| out.extend(format!("{a:010} 00000 n \n").bytes()));
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1).bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pdf_is_put_together() {
        let f = std::env::temp_dir().join(format!("tm_p_{}.png", std::process::id()));
        image::RgbImage::from_pixel(160, 90, image::Rgb([20, 60, 90])).save(&f).unwrap();
        let b = make_pdf(&[f.clone(), f.clone()]).unwrap();
        std::fs::remove_file(f).ok();
        let s = String::from_utf8_lossy(&b);
        assert!(s.starts_with("%PDF-1.4") && s.contains("/Count 2") && s.trim_end().ends_with("%%EOF"));
        let at: usize = s.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
        assert!(b[at..].starts_with(b"xref"));
        assert!(make_pdf(&[]).is_err());
    }

    #[test]
    fn assistants_may_write_numbers_as_text() {
        assert_eq!((number(&json!("3.5")), number(&json!(2)), truth(&json!("True")), truth(&json!(false))), (Some(3.5), Some(2.0), Some(true), Some(false)));
        let e = edits(&json!([{"name": "A", "expression": "= SUM(x[y])", "hidden": "false"}])).unwrap();
        assert_eq!((e[0].expression.as_deref(), e[0].hidden), (Some("SUM(x[y])"), Some(false)));
        assert!(edits(&json!([{"expression": "1"}])).is_err());
    }
}
