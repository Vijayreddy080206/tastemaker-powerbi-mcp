//! Works on a Power BI project as a whole: the model, the report, and everything that ties them together.
//!
//! Every change is prepared in full before anything is written, and the files it replaces are kept, so it
//! either happens completely or not at all, and can be undone.
use crate::data::some;
use crate::dax::{self, references, Reference, Rename};
use crate::memory::{is_data, pages};
use crate::pbir::{read_report, Report};
use crate::tmdl::{quote, MeasureEdit, Model, TableFile};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

pub struct Project {
    pub root: PathBuf,
    pub name: String,
    pub report_dir: Option<PathBuf>,
    pub report: Report,
    pub model: Option<Model>,
}

/// One place in the report that uses a field.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Use {
    pub table: String,
    pub field: String,
    pub page: String,
    pub visual: String,
}

// ---- changes that can be undone -----------------------------------------------------------------

pub struct Change {
    root: PathBuf,
    label: String,
    files: BTreeMap<PathBuf, Option<String>>,
}

impl Change {
    pub fn new(root: &Path, label: &str) -> Change {
        Change { root: root.to_path_buf(), label: label.into(), files: BTreeMap::new() }
    }
    pub fn put(&mut self, file: PathBuf, text: String) {
        self.files.insert(file, Some(text));
    }
    pub fn remove(&mut self, file: PathBuf) {
        self.files.insert(file, None);
    }
    pub fn len(&self) -> usize {
        self.files.len()
    }
    fn shelf(root: &Path) -> PathBuf {
        root.join(".tastemaker").join("undo")
    }

    pub fn commit(self) -> Result<usize> {
        if self.files.is_empty() {
            return Ok(0);
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis();
        let keep = Change::shelf(&self.root).join(format!("{now:015}"));
        std::fs::create_dir_all(&keep)?;
        let mut list = vec![];
        for (i, f) in self.files.keys().enumerate() {
            let had = f.exists();
            if had {
                std::fs::copy(f, keep.join(i.to_string())).with_context(|| format!("cannot keep a copy of {}", f.display()))?;
            }
            let wrote = self.files[f].as_ref().map(|t| format!("{:x}", crate::style::hash(t)));
            list.push(json!({"file": f, "had": had, "wrote": wrote}));
        }
        std::fs::write(keep.join("change.json"), json!({"label": self.label, "files": list}).to_string())?;
        for (f, text) in &self.files {
            let done = match text {
                Some(t) => f.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(f, t)),
                None => std::fs::remove_file(f),
            };
            if let Err(e) = done {
                undo(&self.root, true).ok(); // put back what was already written
                bail!("cannot write {}: {e}. Nothing was changed", f.display());
            }
        }
        // The last twenty changes are enough to go back to.
        let mut all: Vec<PathBuf> = std::fs::read_dir(Change::shelf(&self.root))?.flatten().map(|e| e.path()).collect();
        all.sort();
        for old in all.iter().take(all.len().saturating_sub(20)) {
            std::fs::remove_dir_all(old).ok();
        }
        Ok(self.files.len())
    }
}

/// Takes back the last change. Returns what it was. Files that were changed again since, by Power BI
/// Desktop or by a person, are only overwritten when `anyway` is set.
pub fn undo(root: &Path, anyway: bool) -> Result<String> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(Change::shelf(root)).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    all.sort();
    let last = all.pop().context("there is nothing to undo in this project")?;
    let v: Value = serde_json::from_slice(&std::fs::read(last.join("change.json"))?)?;
    let later: Vec<String> = v["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            let (file, wrote) = (PathBuf::from(f["file"].as_str()?), f["wrote"].as_str());
            let now = std::fs::read_to_string(&file).ok().map(|t| format!("{:x}", crate::style::hash(&t)));
            (now.as_deref() != wrote).then(|| file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())
        })
        .collect();
    if !later.is_empty() && !anyway {
        bail!("{} changed again after \"{}\", for example by saving in Power BI Desktop: {}. Going back would lose that work. To go back all the same, set anyway to true", some(later.len(), "file"), v["label"].as_str().unwrap_or("the last change"), later[..later.len().min(5)].join(", "));
    }
    for (i, f) in v["files"].as_array().into_iter().flatten().enumerate() {
        let file = PathBuf::from(f["file"].as_str().unwrap_or_default());
        if f["had"].as_bool() == Some(true) {
            std::fs::copy(last.join(i.to_string()), &file).with_context(|| format!("cannot restore {}", file.display()))?;
        } else if file.exists() {
            std::fs::remove_file(&file)?;
        }
    }
    std::fs::remove_dir_all(&last)?;
    Ok(v["label"].as_str().unwrap_or("the last change").to_string())
}

// ---- reading ------------------------------------------------------------------------------------

fn json_of(p: &Path) -> Result<Value> {
    serde_json::from_str(&crate::tmdl::text_of(p)?).with_context(|| format!("{} is not valid JSON", p.display()))
}

impl Project {
    /// Opens a .pbip, its folder, or a .Report or .SemanticModel folder.
    pub fn open(path: &Path) -> Result<Project> {
        let path = std::path::absolute(path)?;
        let named = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let (mut report_dir, mut model_dir) = (None, None);
        let mut pbip = None;
        if path.is_file() {
            pbip = Some(path.clone());
        } else if named(&path).ends_with(".Report") {
            report_dir = Some(path.clone());
        } else if named(&path).ends_with(".SemanticModel") {
            model_dir = Some(path.clone());
        } else {
            let found: Vec<PathBuf> = std::fs::read_dir(&path).with_context(|| format!("cannot read {}", path.display()))?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "pbip")).collect();
            match found.as_slice() {
                [one] => pbip = Some(one.clone()),
                [] => bail!("there is no .pbip project in {}. In Power BI Desktop, use Save as and choose Power BI project", path.display()),
                many => bail!("there are several projects here; give the path of one: {}", many.iter().map(|p| named(p)).collect::<Vec<_>>().join(", ")),
            }
        }
        if let Some(p) = &pbip {
            if p.extension().is_none_or(|e| e != "pbip") {
                bail!("{} is not a .pbip project. In Power BI Desktop, use Save as and choose Power BI project", p.display());
            }
            report_dir = Some(crate::pbir::report_dir(p)?);
        }
        if let Some(r) = &report_dir {
            let link = json_of(&r.join("definition.pbir"))?;
            model_dir = link.pointer("/datasetReference/byPath/path").and_then(Value::as_str).map(|m| r.join(m));
        }
        let whole = report_dir.clone().or(model_dir.clone()).context("this is not a Power BI project")?;
        let root = whole.parent().unwrap_or(Path::new(".")).to_path_buf();
        Ok(Project { name: named(&whole).rsplit_once('.').map(|x| x.0.to_string()).unwrap_or_default(), report: report_dir.as_ref().map(|d| read_report(d)).transpose()?.unwrap_or_default(), model: model_dir.filter(|d| d.exists()).map(|d| Model::read(&d)).transpose()?, report_dir, root })
    }

    pub fn model(&self) -> Result<&Model> {
        self.model.as_ref().context("this project has no model of its own; it uses one on a server")
    }

    /// Every field used anywhere in the report.
    pub fn uses(&self) -> Vec<Use> {
        let titles: HashMap<String, String> = self.report.files.iter().filter(|f| f.0.ends_with("/page.json")).map(|(p, v)| (p.split('/').nth(2).unwrap_or("").to_string(), v["displayName"].as_str().unwrap_or("").to_string())).collect();
        let mut out = BTreeSet::new();
        for (path, v) in self.report.files.iter().filter(|f| f.0.starts_with("definition/")) {
            let part: Vec<&str> = path.split('/').collect();
            let page = part.get(2).and_then(|p| titles.get(*p)).cloned().unwrap_or_default();
            let visual = if path.ends_with("visual.json") { part.get(4).unwrap_or(&"").to_string() } else { String::new() };
            fields(v, &HashMap::new(), &mut |t, f| {
                out.insert(Use { table: t.into(), field: f.into(), page: page.clone(), visual: visual.clone() });
            });
        }
        out.into_iter().collect()
    }
}

/// Finds field references in report JSON. Filters name their tables once and use a short alias after that.
fn fields(v: &Value, alias: &HashMap<String, String>, f: &mut impl FnMut(&str, &str)) {
    match v {
        Value::Array(a) => a.iter().for_each(|x| fields(x, alias, f)),
        Value::Object(o) => {
            let mut own = alias.clone();
            for x in o.get("From").and_then(Value::as_array).into_iter().flatten() {
                if let (Some(n), Some(e)) = (x["Name"].as_str(), x["Entity"].as_str()) {
                    own.insert(n.into(), e.into());
                }
            }
            if let (Some(p), Some(s)) = (o.get("Property").and_then(Value::as_str), v.pointer("/Expression/SourceRef")) {
                let t = s["Entity"].as_str().or_else(|| s["Source"].as_str().and_then(|a| own.get(a)).map(|s| s.as_str()));
                if let Some(t) = t {
                    f(t, p);
                }
            }
            o.values().for_each(|x| fields(x, &own, f));
        }
        _ => {}
    }
}

/// Renames a table (`field` None) or a field in report JSON. Returns whether anything changed.
fn rename_json(v: &mut Value, alias: &HashMap<String, String>, table: &str, field: Option<(&str, &str)>, new_table: &str) -> bool {
    let mut hit = false;
    match v {
        Value::Array(a) => a.iter_mut().for_each(|x| hit |= rename_json(x, alias, table, field, new_table)),
        Value::Object(o) => {
            let mut own = alias.clone();
            for x in o.get("From").and_then(Value::as_array).into_iter().flatten() {
                if let (Some(n), Some(e)) = (x["Name"].as_str(), x["Entity"].as_str()) {
                    own.insert(n.into(), e.into());
                }
            }
            if let Some((old, new)) = field {
                let owner = o.get("Expression").and_then(|e| e.get("SourceRef")).and_then(|s| s["Entity"].as_str().map(String::from).or_else(|| s["Source"].as_str().and_then(|a| own.get(a)).cloned()));
                if o.get("Property").and_then(Value::as_str) == Some(old) && owner.as_deref() == Some(table) {
                    o["Property"] = json!(new);
                    hit = true;
                }
            }
            for (k, x) in o.iter_mut() {
                if let (Value::String(s), true) = (&*x, ["queryRef", "nativeQueryRef", "metadata"].contains(&k.as_str())) {
                    let (was, now) = match field {
                        Some((old, new)) => (format!("{table}.{old}"), format!("{table}.{new}")),
                        None => (format!("{table}."), format!("{new_table}.")),
                    };
                    // "Sales.Amount" or "Sum(Sales.Amount)", and never "Pre Sales.Amount" or "Sales.Amount Net".
                    let at = s.find(&was).filter(|&i| i == 0 || s[..i].ends_with('('));
                    let whole = at.is_some_and(|i| field.is_none() || [None, Some(')')].contains(&s[i + was.len()..].chars().next()));
                    if whole {
                        *x = json!(s.replacen(&was, &now, 1));
                        hit = true;
                    } else if k == "nativeQueryRef" && field.is_some_and(|f| f.0 == s) {
                        *x = json!(field.map(|f| f.1));
                    }
                } else if k == "Entity" && field.is_none() && x.as_str() == Some(table) {
                    *x = json!(new_table);
                    hit = true;
                } else {
                    hit |= rename_json(x, &own, table, field, new_table);
                }
            }
        }
        _ => {}
    }
    hit
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

fn eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// "Sales[Amount]", "Sales.Amount" or just "Amount" as (table, field).
pub fn field_name(s: &str) -> (Option<String>, String) {
    let s = s.trim();
    if let Some((t, f)) = s.strip_suffix(']').and_then(|s| s.split_once('[')) {
        let t = t.trim().trim_matches('\'').to_string();
        return ((!t.is_empty()).then_some(t), f.to_string());
    }
    (None, s.trim_matches('\'').to_string())
}

impl Project {
    /// The table, kind ("measure" or "column") and exact name of a field.
    fn find(&self, s: &str) -> Result<(String, &'static str, String)> {
        let m = self.model()?;
        let (t, f) = field_name(s);
        let fits = |n: &str| t.as_ref().is_none_or(|t| eq(t, n));
        if let Some((t, i)) = m.measures().find(|(t, i)| eq(&i.name, &f) && fits(&t.name)) {
            return Ok((t.name.clone(), "measure", i.name.clone()));
        }
        let cols: Vec<_> = m.columns().filter(|(t, i)| eq(&i.name, &f) && fits(&t.name)).collect();
        match cols.as_slice() {
            [(t, i)] => Ok((t.name.clone(), "column", i.name.clone())),
            [] => bail!("there is no measure or column \"{s}\" in this model"),
            many => bail!("several tables have a column \"{f}\"; say which: {}", many.iter().map(|(t, _)| format!("{}[{f}]", t.name)).collect::<Vec<_>>().join(", ")),
        }
    }

    pub fn overview(&self) -> String {
        let mut o = format!("Project \"{}\" in {}\n", self.name, self.root.display());
        if let Some(m) = &self.model {
            o += "\nTABLES\n";
            for t in &m.tables {
                let cols: Vec<String> = t.of("column").map(|c| format!("{}{}", c.name, if c.has("isHidden") { " (hidden)" } else { "" })).collect();
                let more = cols.len().saturating_sub(30);
                o += &format!("- {}{}: {}{}\n", t.name, if t.hidden() { " (hidden)" } else { "" }, cols.iter().take(30).cloned().collect::<Vec<_>>().join(", "), if more > 0 { format!(" and {more} more") } else { String::new() });
            }
            let ms: Vec<_> = m.measures().collect();
            o += &format!("\nMEASURES ({})\n", ms.len());
            for (t, i) in ms.iter().take(80) {
                let e: String = i.expression.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(90).collect();
                o += &format!("- {}[{}]{} = {e}{}\n", t.name, i.name, i.prop("formatString").map(|f| format!(" ({f})")).unwrap_or_default(), if i.expression.len() > 90 { "..." } else { "" });
            }
            if ms.len() > 80 {
                o += &format!("  and {} more\n", ms.len() - 80);
            }
            o += "\nRELATIONSHIPS\n";
            for r in &m.relations {
                o += &format!("- {}[{}] to {}[{}]{}{}\n", r.from.0, r.from.1, r.to.0, r.to.1, if r.both { ", filters both ways" } else { "" }, if r.active { "" } else { ", inactive" });
            }
            if m.relations.is_empty() {
                o += "- none\n";
            }
        }
        let uses = self.uses();
        for p in pages(&self.report) {
            o += &format!("\nPAGE \"{}\" ({:.0} by {:.0})\n", p.name, p.w, p.h);
            for i in p.items.iter().filter(|i| is_data(&i.kind) || i.kind.contains("licer")) {
                let f: Vec<String> = uses.iter().filter(|u| u.visual == i.id && u.page == p.name).map(|u| format!("{}[{}]", u.table, u.field)).collect();
                o += &format!("- {} \"{}\" at {:.0},{:.0} size {:.0}x{:.0}: {}\n", i.kind, i.id, i.x, i.y, i.w, i.h, f.join(", "));
            }
        }
        o
    }

    /// Changes measures in the model files.
    pub fn edit_measures(&self, table: Option<&str>, edits: &[MeasureEdit], delete: &[String]) -> Result<String> {
        let mut m = self.model()?.clone();
        let names = m.names();
        let mut touched = BTreeSet::new();
        let mut said = vec![];
        for d in delete {
            let (t, kind, n) = self.find(d)?;
            if kind != "measure" {
                bail!("{n} is a column, not a measure");
            }
            let i = m.table(&t)?;
            m.tables[i].remove("measure", &n)?;
            touched.insert(i);
            let left: Vec<String> = m.measures().filter(|(_, x)| references(&x.expression, &names).iter().any(|r| r.table.is_none() && r.field.as_deref().is_some_and(|f| eq(f, &n)))).map(|(_, x)| x.name.clone()).collect();
            let seen: BTreeSet<String> = self.uses().into_iter().filter(|u| eq(&u.field, &n) && eq(&u.table, &t)).map(|u| u.page).collect();
            if !left.is_empty() || !seen.is_empty() {
                bail!("{n} is still in use, so it was not deleted. Measures: {}. Pages: {}", left.join(", "), seen.into_iter().collect::<Vec<_>>().join(", "));
            }
            said.push(format!("deleted {n}"));
        }
        for e in edits {
            let at = m.tables.iter().position(|t| t.of("measure").any(|x| eq(&x.name, &e.name)));
            let i = match (at, table) {
                (Some(i), _) => i,
                (None, Some(t)) => m.table(t)?,
                (None, None) => (0..m.tables.len()).max_by_key(|&i| m.tables[i].of("measure").count()).context("the model has no tables")?,
            };
            if m.tables[i].of("column").any(|c| eq(&c.name, &e.name)) {
                bail!("{} already has a column \"{}\", and Power BI does not allow a measure by the same name", m.tables[i].name, e.name);
            }
            m.tables[i].set_measure(e)?;
            touched.insert(i);
            said.push(format!("{} {}[{}]", if at.is_some() { "changed" } else { "added" }, m.tables[i].name, e.name));
        }
        let measures: Vec<String> = m.measures().map(|x| x.1.name.clone()).collect();
        let columns: Vec<(String, String)> = m.columns().map(|x| (x.0.name.clone(), x.1.name.clone())).collect();
        let mut remarks = String::new();
        for e in edits {
            for r in e.expression.iter().flat_map(|x| dax::review(x, &measures, &columns)) {
                remarks += &format!("\n- {}: {}", e.name, r.says);
            }
        }
        let mut c = Change::new(&self.root, &said.join("; "));
        for i in touched {
            c.put(m.tables[i].path.clone(), m.tables[i].text());
        }
        c.commit()?;
        Ok(format!("{}.{}", crate::data::cap(&said.join("; ")), if remarks.is_empty() { String::new() } else { format!("\nWorth a look:{remarks}") }))
    }

    /// Renames a table, column or measure in the model, in every formula and in every visual.
    pub fn rename(&self, what: &str, new: &str) -> Result<String> {
        let new = new.trim();
        if new.is_empty() || new.len() > 100 {
            bail!("the new name is empty or too long");
        }
        let m = self.model()?;
        let is_table = m.tables.iter().any(|t| eq(&t.name, what.trim().trim_matches('\'')));
        let mut c = Change::new(&self.root, &format!("renamed {what} to {new}"));
        let (mut formulas, mut visuals) = (0, 0);
        let mut spoken = vec![];
        let none = HashMap::new();
        let mut texts: BTreeMap<PathBuf, String> = BTreeMap::new();
        if is_table && !what.contains('[') {
            let old = m.tables[m.table(what.trim().trim_matches('\''))?].name.clone();
            if m.tables.iter().any(|t| eq(&t.name, new) && !eq(&t.name, &old)) {
                bail!("there already is a table called {new}");
            }
            for t in &m.tables {
                let mut x = t.clone();
                formulas += self.refit(&mut x, &|_| Rename::Table { old: &old, new })?;
                if eq(&t.name, &old) {
                    let at = x.lines.iter().position(|l| l.starts_with("table ")).unwrap_or(0);
                    x.lines[at] = format!("table {}", quote(new));
                }
                if x.text() != t.text() {
                    texts.insert(t.path.clone(), x.text());
                }
            }
            for (f, from, to) in [("relationships.tmdl", format!(" {}.", quote(&old)), format!(" {}.", quote(new))), ("model.tmdl", format!("ref table {}\n", quote(&old)), format!("ref table {}\n", quote(new)))] {
                let p = m.dir.join("definition").join(f);
                if let Ok(s) = crate::tmdl::text_of(&p) {
                    let s = if s.ends_with('\n') { s } else { s + "\n" };
                    if s.contains(&from) {
                        texts.insert(p, s.replace(&from, &to));
                    }
                }
            }
            visuals += self.refit_report(&mut texts, |v| rename_json(v, &none, &old, None, new));
        } else {
            let (table, kind, old) = self.find(what)?;
            if m.tables.iter().any(|t| (kind == "measure" || eq(&t.name, &table)) && t.items.iter().any(|i| ["measure", "column"].contains(&i.kind.as_str()) && eq(&i.name, new) && !eq(&i.name, &old) && (kind == "measure" && i.kind == "measure" || eq(&t.name, &table)))) {
                bail!("there already is something called {new}");
            }
            let alone = !m.measures().any(|(_, x)| eq(&x.name, &old));
            for t in &m.tables {
                let mut x = t.clone();
                formulas += self.refit(&mut x, &|_| if kind == "measure" { Rename::Measure { old: &old, new } } else { Rename::Column { table: &table, old: &old, new, home: alone && eq(&t.name, &table) } })?;
                if eq(&t.name, &table) {
                    let item = t.of(kind).find(|i| eq(&i.name, &old)).context("the field has gone")?;
                    let shift = x.lines.len() as i64 - t.lines.len() as i64;
                    debug_assert_eq!(shift, 0);
                    let head = (item.from..item.to).find(|&i| !t.lines[i].trim_start().starts_with("///")).unwrap_or(item.from);
                    x.lines[head] = x.lines[head].replacen(&format!("{kind} {}", quote(&item.name)), &format!("{kind} {}", quote(new)), 1).replacen(&format!("{kind} '{}'", item.name), &format!("{kind} {}", quote(new)), 1);
                    for l in x.lines.iter_mut() {
                        for key in ["sortByColumn: ", "column: "] {
                            if l.trim() == format!("{key}{}", quote(&old)) || l.trim() == format!("{key}'{old}'") {
                                *l = format!("{}{key}{}", &l[..l.len() - l.trim_start().len()], quote(new));
                            }
                        }
                    }
                }
                if x.text() != t.text() {
                    texts.insert(t.path.clone(), x.text());
                }
            }
            if kind == "column" {
                let p = m.dir.join("definition").join("relationships.tmdl");
                if let Ok(s) = crate::tmdl::text_of(&p) {
                    let (from, to) = (format!(": {}.{}", quote(&table), quote(&old)), format!(": {}.{}", quote(&table), quote(new)));
                    let s2: String = s.lines().map(|l| if l.ends_with(&from) { l.replace(&from, &to) } else { l.to_string() } + "\n").collect();
                    if s2 != s {
                        texts.insert(p, s2);
                    }
                }
            }
            visuals += self.refit_report(&mut texts, |v| rename_json(v, &none, &table, Some((&old, new)), &table));
            spoken = self.mentions(&old);
            // What the figures should come to is kept by name.
            for f in std::fs::read_dir(&self.root).into_iter().flatten().flatten().map(|e| e.path()).filter(|f| kind == "measure" && f.to_string_lossy().ends_with(".tastemaker.json")) {
                if let Ok(mut v) = json_of(&f) {
                    if let Some(x) = v["expect"].as_object_mut().and_then(|e| e.remove(&old).map(|x| e.insert(new.into(), x))) {
                        debug_assert!(x.is_none());
                        texts.insert(f, pretty(&v));
                    }
                }
            }
        }
        for (p, t) in texts {
            c.put(p, t);
        }
        let n = c.commit()?;
        Ok(format!(
            "Renamed {what} to {new}: {formulas} formula{} and {visuals} report file{} follow the new name ({} changed).{}",
            if formulas == 1 { "" } else { "s" },
            if visuals == 1 { "" } else { "s" },
            some(n, "file"),
            if spoken.is_empty() { String::new() } else { format!("\nThese words on the pages still say the old name; change_visuals can reword titles:\n- {}", spoken.join("\n- ")) }
        ))
    }

    /// Titles and other typed words that contain a name, with the page and the visual they are on.
    fn mentions(&self, name: &str) -> Vec<String> {
        fn look(v: &Value, name: &str, out: &mut Vec<String>) {
            match v {
                Value::String(s) => {
                    let typed = s.strip_prefix('\'').and_then(|s| s.strip_suffix('\''));
                    if let Some(t) = typed.filter(|t| t.len() < 300 && t.to_lowercase().contains(name)) {
                        out.push(t.replace("\'\'", "'"));
                    }
                }
                Value::Array(a) => a.iter().for_each(|x| look(x, name, out)),
                Value::Object(o) => o.iter().filter(|(k, _)| *k != "altText" && *k != "filterConfig").for_each(|(k, x)| match (k.as_str(), x) {
                    ("value", Value::String(s)) if s.to_lowercase().contains(name) => out.push(s.clone()),
                    _ => look(x, name, out),
                }),
                _ => {}
            }
        }
        let mut all = vec![];
        for (f, v) in self.report.files.iter().filter(|f| f.0.ends_with("visual.json")) {
            let page = f.split("/visuals/").next().and_then(|d| self.report.files.iter().find(|x| x.0 == format!("{d}/page.json"))).and_then(|x| x.1["displayName"].as_str()).unwrap_or("");
            let mut found = vec![];
            for part in ["objects", "visualContainerObjects"] {
                look(&v["visual"][part], &name.to_lowercase(), &mut found);
            }
            found.dedup();
            all.extend(found.into_iter().map(|t| format!("\"{t}\" ({page}, {})", v["name"].as_str().unwrap_or(""))));
        }
        let n = all.len();
        all.truncate(8);
        if n > 8 {
            all.push(format!("and {} more", n - 8));
        }
        all
    }

    /// Applies a rename to every formula in a table file, line by line.
    fn refit<'a>(&self, t: &mut TableFile, how: &dyn Fn(&str) -> Rename<'a>) -> Result<usize> {
        let mut n = 0;
        for i in t.items.clone() {
            let calculated = i.kind == "measure" || i.kind == "calculationGroup" || (i.kind == "column" && !i.expression.is_empty()) || (i.kind == "partition" && t.lines[i.from..i.to].iter().any(|l| l.contains("= calculated")));
            if !calculated {
                continue;
            }
            let head = (i.from..i.to).find(|&k| !t.lines[k].trim_start().starts_with("///")).unwrap_or(i.from);
            let whole = t.lines[head..i.to].join("\n");
            // The name on the first line is not part of the formula.
            let at = whole.find('=').map(|k| k + 1).unwrap_or(whole.len());
            let after = format!("{}{}", &whole[..at], dax::rename(&whole[at..], &how(&i.kind)));
            if after != whole {
                n += 1;
                for (k, l) in after.split('\n').enumerate() {
                    t.lines[head + k] = l.to_string();
                }
            }
        }
        Ok(n)
    }

    fn refit_report(&self, texts: &mut BTreeMap<PathBuf, String>, mut f: impl FnMut(&mut Value) -> bool) -> usize {
        let Some(dir) = &self.report_dir else { return 0 };
        let mut n = 0;
        for (p, v) in &self.report.files {
            let mut v = v.clone();
            if p.starts_with("definition/") && f(&mut v) {
                texts.insert(dir.join(p), pretty(&v));
                n += 1;
            }
        }
        n
    }

    /// Measures and columns that nothing uses.
    pub fn unused(&self) -> Result<(Vec<String>, Vec<String>)> {
        let m = self.model()?;
        let names = m.names();
        let mut seen: BTreeSet<(String, String)> = self.uses().into_iter().map(|u| (u.table.to_lowercase(), u.field.to_lowercase())).collect();
        for r in &m.relations {
            seen.insert((r.from.0.to_lowercase(), r.from.1.to_lowercase()));
            seen.insert((r.to.0.to_lowercase(), r.to.1.to_lowercase()));
        }
        let homes: HashMap<String, String> = m.measures().map(|(t, i)| (i.name.to_lowercase(), t.name.to_lowercase())).collect();
        let mark = |e: &str, own: &str, seen: &mut BTreeSet<(String, String)>| {
            for r in references(e, &names) {
                if let Reference { table, field: Some(f) } = r {
                    let f = f.to_lowercase();
                    let t = table.map(|t| t.to_lowercase()).or_else(|| homes.get(&f).cloned()).unwrap_or_else(|| own.to_lowercase());
                    seen.insert((t, f));
                }
            }
        };
        for t in &m.tables {
            for i in &t.items {
                if let Some(s) = i.prop("sortByColumn") {
                    seen.insert((t.name.to_lowercase(), crate::tmdl::name_in(s).0.to_lowercase()));
                }
                if i.kind == "hierarchy" {
                    for l in t.lines[i.from..i.to].iter().filter_map(|l| l.trim().strip_prefix("column: ")) {
                        seen.insert((t.name.to_lowercase(), crate::tmdl::name_in(l).0.to_lowercase()));
                    }
                }
                if i.kind != "measure" && !i.expression.is_empty() {
                    mark(&i.expression, &t.name, &mut seen);
                }
            }
        }
        // A measure only counts as used if something that is used needs it.
        loop {
            let before = seen.len();
            for (t, i) in m.measures() {
                if seen.contains(&(t.name.to_lowercase(), i.name.to_lowercase())) {
                    mark(&i.expression, &t.name, &mut seen);
                }
            }
            if seen.len() == before {
                break;
            }
        }
        let idle = |t: &TableFile, n: &str| !seen.contains(&(t.name.to_lowercase(), n.to_lowercase()));
        Ok((m.measures().filter(|(t, i)| idle(t, &i.name)).map(|(_, i)| i.name.clone()).collect(), m.columns().filter(|(t, i)| idle(t, &i.name)).map(|(t, i)| format!("{}[{}]", t.name, i.name)).collect()))
    }

    /// Everything that depends on a field, directly or through other measures.
    pub fn trace(&self, what: &str) -> Result<String> {
        let m = self.model()?;
        let names = m.names();
        let (table, kind, name) = self.find(what)?;
        let mut reached: Vec<(String, String)> = vec![(table.clone(), name.clone())];
        let mut via = vec![];
        let mut k = 0;
        while k < reached.len() {
            let (t0, n0) = reached[k].clone();
            let measure = m.measures().any(|(t, i)| eq(&i.name, &n0) && eq(&t.name, &t0));
            for t in &m.tables {
                for i in t.items.iter().filter(|i| i.kind == "measure" || (i.kind == "column" && !i.expression.is_empty())) {
                    let hit = references(&i.expression, &names).iter().any(|r| r.field.as_deref().is_some_and(|f| eq(f, &n0)) && r.table.as_ref().map_or(measure || eq(&t.name, &t0), |x| eq(x, &t0)));
                    if hit && !reached.iter().any(|r| eq(&r.0, &t.name) && eq(&r.1, &i.name)) {
                        via.push(format!("{} {}[{}]{}", i.kind, t.name, i.name, if k > 0 { format!(", through {n0}") } else { String::new() }));
                        reached.push((t.name.clone(), i.name.clone()));
                    }
                }
            }
            k += 1;
        }
        let mut seen: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for u in self.uses().into_iter().filter(|u| reached.iter().any(|r| eq(&r.0, &u.table) && eq(&r.1, &u.field))) {
            seen.entry(u.page).or_default().insert(if u.visual.is_empty() { "page filter".into() } else { u.visual });
        }
        let rel: Vec<String> = m.relations.iter().filter(|r| (eq(&r.from.0, &table) && eq(&r.from.1, &name)) || (eq(&r.to.0, &table) && eq(&r.to.1, &name))).map(|r| format!("{}[{}] to {}[{}]", r.from.0, r.from.1, r.to.0, r.to.1)).collect();
        let mut o = format!("The {kind} {table}[{name}]\n");
        o += &if via.is_empty() { "No other formula uses it.\n".into() } else { format!("Formulas that depend on it:\n- {}\n", via.join("\n- ")) };
        o += &if rel.is_empty() { String::new() } else { format!("Relationships:\n- {}\n", rel.join("\n- ")) };
        o += &if seen.is_empty() { "No visual shows it or anything that depends on it.".into() } else { format!("Visuals that would be affected:\n{}", seen.iter().map(|(p, v)| format!("- page \"{p}\": {}", v.iter().cloned().collect::<Vec<_>>().join(", "))).collect::<Vec<_>>().join("\n")) };
        Ok(o)
    }

    /// Things that are broken: references to what does not exist, and paths Power BI cannot open.
    /// Languages the model names and files it has, which have to agree or Power BI does not open it.
    pub fn languages(&self) -> Vec<String> {
        let Some(m) = &self.model else { return vec![] };
        let def = m.dir.join("definition");
        let text = crate::tmdl::text_of(&def.join("model.tmdl")).unwrap_or_default();
        let named: Vec<String> = text.lines().filter_map(|l| l.trim().strip_prefix("ref cultureInfo ").map(|c| c.trim_matches('\'').to_string())).collect();
        let files: Vec<String> = std::fs::read_dir(def.join("cultures")).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".tmdl").map(String::from)).collect();
        let mut out: Vec<String> = named.iter().filter(|n| !files.iter().any(|f| eq(f, n))).map(|n| format!("the model uses the language {n}, but cultures/{n}.tmdl is missing")).collect();
        out.extend(files.iter().filter(|f| !named.iter().any(|n| eq(f, n))).map(|f| format!("cultures/{f}.tmdl is left over from another model. Power BI may refuse to open the project; delete the file")));
        out
    }

    pub fn broken(&self) -> Vec<String> {
        let mut out = vec![];
        if let Some(m) = &self.model {
            let names = m.names();
            let has = |t: &str, f: &str| m.tables.iter().any(|x| eq(&x.name, t) && x.items.iter().any(|i| ["measure", "column", "hierarchy"].contains(&i.kind.as_str()) && eq(&i.name, f)));
            for u in self.uses() {
                if !has(&u.table, &u.field) {
                    out.push(format!("page \"{}\"{} uses {}[{}], which does not exist", u.page, if u.visual.is_empty() { String::new() } else { format!(", visual \"{}\",", u.visual) }, u.table, u.field));
                }
            }
            for t in &m.tables {
                for i in t.items.iter().filter(|i| i.kind == "measure" || (i.kind == "column" && !i.expression.is_empty())) {
                    let made: BTreeSet<String> = dax::tokens(&i.expression).iter().filter(|x| x.kind == dax::Kind::Text).map(|x| x.text.trim_matches('"').to_lowercase()).collect();
                    for r in references(&i.expression, &names) {
                        let bad = match (&r.table, &r.field) {
                            (Some(t), Some(f)) => !has(t, f),
                            (Some(t), None) => !names.iter().any(|n| eq(n, t)),
                            (None, Some(f)) => !made.contains(&f.to_lowercase()) && !m.tables.iter().any(|x| x.items.iter().any(|i| eq(&i.name, f))) && !["value", "date"].contains(&f.to_lowercase().as_str()),
                            _ => false,
                        };
                        if bad {
                            out.push(format!("{} {}[{}] refers to {}{}, which does not exist", i.kind, t.name, i.name, r.table.clone().unwrap_or_default(), r.field.map(|f| format!("[{f}]")).unwrap_or_default()));
                        }
                    }
                }
            }
            let mut count: BTreeMap<String, usize> = BTreeMap::new();
            m.measures().for_each(|(_, i)| *count.entry(i.name.to_lowercase()).or_default() += 1);
            out.extend(count.into_iter().filter(|c| c.1 > 1).map(|(n, c)| format!("{c} measures are called \"{n}\"")));
            for r in &m.relations {
                for (t, c) in [&r.from, &r.to] {
                    if !has(t, c) {
                        out.push(format!("a relationship uses {t}[{c}], which does not exist"));
                    }
                }
            }
        }
        if let Some(d) = &self.report_dir {
            let long = self.report.files.iter().map(|f| d.join(&f.0)).filter(|p| p.to_string_lossy().len() >= 260).count();
            if long > 0 {
                out.push(format!("{} with a path of 260 characters or more, which Power BI cannot open. Move the project to a shorter folder", some(long, "file")));
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// What differs from another version of the project.
    pub fn compare(&self, old: &Project) -> String {
        let mut o = vec![];
        let items = |p: &Project| -> BTreeMap<String, String> {
            let mut b = BTreeMap::new();
            for t in p.model.iter().flat_map(|m| &m.tables) {
                for i in t.items.iter().filter(|i| ["measure", "column", "partition", "hierarchy"].contains(&i.kind.as_str())) {
                    let props: Vec<String> = i.props.iter().filter(|p| !["lineageTag", "changedProperty"].contains(&p.0.as_str()) && !p.0.starts_with("annotation")).map(|p| format!("{}: {}", p.0, p.1)).collect();
                    b.insert(format!("{} {}[{}]", i.kind, t.name, i.name), format!("{}\n{}", i.expression.split_whitespace().collect::<Vec<_>>().join(" "), props.join("; ")));
                }
            }
            for r in p.model.iter().flat_map(|m| &m.relations) {
                b.insert(format!("relationship {}[{}] to {}[{}]", r.from.0, r.from.1, r.to.0, r.to.1), format!("active {}, both ways {}", r.active, r.both));
            }
            for g in pages(&p.report) {
                for i in &g.items {
                    let f: Vec<String> = p.uses().iter().filter(|u| u.visual == i.id).map(|u| u.field.clone()).collect();
                    b.insert(format!("{} \"{}\" on page \"{}\"", i.kind, i.id, g.name), format!("at {:.0},{:.0} size {:.0}x{:.0}\n{}\n{}", i.x, i.y, i.w, i.h, f.join(", "), i.title.clone().unwrap_or_default()));
                }
            }
            b
        };
        let (a, b) = (items(old), items(self));
        for (k, v) in &b {
            match a.get(k) {
                None => o.push(format!("+ {k}")),
                Some(w) if w != v => {
                    let (x, y): (Vec<&str>, Vec<&str>) = (w.lines().collect(), v.lines().collect());
                    let part = (0..x.len().max(y.len())).find(|&i| x.get(i) != y.get(i)).unwrap_or(0);
                    let cut = |s: Option<&&str>| s.map(|s| s.chars().take(110).collect::<String>()).unwrap_or_default();
                    o.push(format!("~ {k}\n    was: {}\n    now: {}", cut(x.get(part)), cut(y.get(part))));
                }
                _ => {}
            }
        }
        o.extend(a.keys().filter(|k| !b.contains_key(*k)).map(|k| format!("- {k}")));
        if o.is_empty() {
            "Nothing differs in the model or the report.".into()
        } else {
            let n = o.len();
            format!("{n} difference{} (+ added, ~ changed, - removed)\n{}{}", if n == 1 { "" } else { "s" }, o[..n.min(120)].join("\n"), if n > 120 { "\n..." } else { "" })
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::tmdl::tests::SALES;

    /// A small project on disk: two related tables, three measures, one page.
    pub fn sample(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("tm_proj_{tag}_{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let put = |p: &str, s: &str| {
            let f = root.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, s).unwrap();
        };
        put("Shop.pbip", r#"{"artifacts":[{"report":{"path":"Shop.Report"}}]}"#);
        put("Shop.Report/definition.pbir", r#"{"datasetReference":{"byPath":{"path":"../Shop.SemanticModel"}}}"#);
        put("Shop.Report/definition/report.json", r#"{"themeCollection":{}}"#);
        put("Shop.Report/definition/pages/pages.json", r#"{"pageOrder":["p1"],"activePageName":"p1"}"#);
        put("Shop.Report/definition/pages/p1/page.json", r#"{"name":"p1","displayName":"Overview","width":1280,"height":720}"#);
        let col = |t: &str, c: &str| json!({"Column": {"Expression": {"SourceRef": {"Entity": t}}, "Property": c}});
        let v = json!({"name": "v1", "position": {"x": 10, "y": 10, "width": 300, "height": 200}, "visual": {"visualType": "barChart", "query": {"queryState": {
            "Category": {"projections": [{"field": col("Customer", "Region"), "queryRef": "Customer.Region", "nativeQueryRef": "Region"}]},
            "Y": {"projections": [{"field": {"Measure": {"Expression": {"SourceRef": {"Entity": "Sales"}}, "Property": "Total Sales"}}, "queryRef": "Sales.Total Sales", "nativeQueryRef": "Total Sales"}]}}}},
            "filterConfig": {"filters": [{"field": col("Sales", "Amount"), "filter": {"From": [{"Name": "s", "Entity": "Sales", "Type": 0}], "Where": [{"Condition": {"Comparison": {"Left": {"Column": {"Expression": {"SourceRef": {"Source": "s"}}, "Property": "Amount"}}}}}]}}]}});
        put("Shop.Report/definition/pages/p1/visuals/v1/visual.json", &v.to_string());
        put("Shop.SemanticModel/definition/model.tmdl", "model Model\n\tculture: en-US\n\nref table Sales\nref table Customer\n");
        put("Shop.SemanticModel/definition/tables/Sales.tmdl", SALES);
        put("Shop.SemanticModel/definition/tables/Customer.tmdl", "table Customer\n\n\tcolumn Key\n\t\tdataType: int64\n\t\tsourceColumn: Key\n\n\tcolumn Region\n\t\tdataType: string\n\t\tsourceColumn: Region\n\n\tcolumn Phone\n\t\tdataType: string\n\t\tsourceColumn: Phone\n");
        put("Shop.SemanticModel/definition/relationships.tmdl", "relationship r1\n\tfromColumn: Sales.CustomerKey\n\ttoColumn: Customer.Key\n");
        root
    }

    #[test]
    fn a_rename_is_followed_everywhere_and_undone() {
        let root = sample("rename");
        let before = std::fs::read_to_string(root.join("Shop.SemanticModel/definition/tables/Sales.tmdl")).unwrap();
        let open = || Project::open(&root.join("Shop.pbip")).unwrap();
        assert_eq!(open().broken(), Vec::<String>::new());
        open().rename("Total Sales", "Revenue").unwrap();
        open().rename("Customer[Region]", "Sales Area").unwrap();
        open().rename("Sales[Amount]", "Net Amount").unwrap();
        open().rename("Sales", "Orders").unwrap();
        open().rename("Customer[Key]", "Customer Key").unwrap();
        let p = open();
        assert_eq!(p.broken(), Vec::<String>::new());
        let u = p.uses();
        for (t, f) in [("Orders", "Revenue"), ("Customer", "Sales Area"), ("Orders", "Net Amount")] {
            assert!(u.iter().any(|u| u.table == t && u.field == f), "{t} {f}: {u:?}");
        }
        let m = p.model().unwrap();
        let share = m.measures().find(|x| x.1.name == "Share").unwrap().1.expression.clone();
        assert_eq!(share, "VAR x = [Revenue]\nRETURN\n    x / CALCULATE([Revenue], ALL('Orders'))");
        assert_eq!(m.relations[0].to, ("Customer".into(), "Customer Key".into()));
        let v = std::fs::read_to_string(root.join("Shop.Report/definition/pages/p1/visuals/v1/visual.json")).unwrap();
        assert!(v.contains("Orders.Revenue") && !v.contains("Total Sales"), "{v}");
        (0..5).for_each(|_| drop(undo(&root, false).unwrap()));
        assert_eq!(std::fs::read_to_string(root.join("Shop.SemanticModel/definition/tables/Sales.tmdl")).unwrap(), before);
        assert!(undo(&root, false).is_err());

        // Work done after a change is not thrown away without being told to.
        let p = open();
        p.rename("Total Sales", "Turnover").unwrap();
        let f = p.model.as_ref().unwrap().tables.iter().find(|t| eq(&t.name, "Sales")).unwrap().path.clone();
        std::fs::write(&f, std::fs::read_to_string(&f).unwrap() + "\n").unwrap();
        let e = undo(&root, false).unwrap_err().to_string();
        assert!(e.contains("changed again") && e.contains("Sales.tmdl"), "{e}");
        undo(&root, true).unwrap();
        assert!(open().rename("Share", "Total Sales").is_err());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn use_and_disuse_are_told_apart() {
        let root = sample("uses");
        let p = Project::open(&root).unwrap();
        let (m, c) = p.unused().unwrap();
        assert_eq!((m, c), (vec!["Share".to_string()], vec!["Customer[Phone]".to_string(), "Sales[Customer's Region]".into()]));
        let t = p.trace("Sales[Amount]").unwrap();
        assert!(t.contains("measure Sales[Total Sales]") && t.contains("Sales[Share], through Total Sales") && t.contains("Overview"), "{t}");
        assert!(p.edit_measures(None, &[], &["Total Sales".into()]).unwrap_err().to_string().contains("still in use"));
        p.edit_measures(None, &[MeasureEdit { name: "Average".into(), expression: Some("[Total Sales] / COUNTROWS(Sales)".into()), ..Default::default() }], &["Share".into()]).unwrap();
        let q = Project::open(&root).unwrap();
        let d = q.compare(&p);
        assert!(d.contains("+ measure Sales[Average]") && d.contains("- measure Sales[Share]"), "{d}");
        std::fs::write(root.join("Shop.SemanticModel/definition/tables/Customer.tmdl"), "table Customer\n\n\tcolumn Key\n\t\tdataType: int64\n").unwrap();
        assert!(Project::open(&root).unwrap().broken().iter().any(|b| b.contains("Customer[Region]")));
        std::fs::remove_dir_all(root).ok();
    }
}
