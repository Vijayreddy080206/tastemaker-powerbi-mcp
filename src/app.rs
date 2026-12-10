//! The things a user can ask for. The command line and the MCP server both call these.
use crate::camera::photograph;
use crate::choose::{by_id, offers, sheet, too_alike};
use crate::compose::{build, Words};
use crate::critic::{faint, inspect, judge};
use crate::data::{iso, some, Role, Table};
use crate::insight::study;
use crate::learn::look;
use crate::memory::{alike, pages, print, Memory};
use crate::pbir::{read_report, report_dir, write_project};
use crate::story::Story;
use crate::style::domain;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Words for the reader, and pictures to go with them.
#[derive(Default)]
pub struct Reply {
    pub text: String,
    pub images: Vec<PathBuf>,
}

impl Reply {
    fn say(&mut self, s: impl AsRef<str>) {
        self.text += s.as_ref();
        self.text.push('\n');
    }
}

/// What is kept beside a project, so it can be checked and rebuilt later.
#[derive(Serialize, Deserialize)]
struct Recipe {
    data: PathBuf,
    sheet: Option<String>,
    design: String,
    #[serde(default)]
    tweaks: Value,
    story: Story,
    /// What every figure and sentence should come to, worked out from the file.
    expect: BTreeMap<String, String>,
}

fn recipe_path(pbip: &Path) -> PathBuf {
    pbip.with_extension("tastemaker.json")
}

pub fn study_data(data: &Path, tab: Option<&str>) -> Result<Reply> {
    let mut t = Table::load(data, tab)?;
    let s = study(&mut t);
    let mut r = Reply::default();
    r.say(format!("{}; one row is one {}. Subject: {}.", some(t.rows, "row"), t.one, domain(&t)));
    r.say("\nCOLUMNS");
    for c in &t.cols {
        let what = match c.role {
            Role::Id => "identifier".to_string(),
            Role::Text => "free text".into(),
            Role::Time => {
                let days = c.num.iter().filter(|v| !v.is_nan());
                format!("date, {} to {}", iso(days.clone().copied().fold(f64::MAX, f64::min) as i64), iso(days.copied().fold(f64::MIN, f64::max) as i64))
            }
            Role::Amount => "amount (sum: or avg:)".into(),
            Role::Score => "number (avg: only)".into(),
            Role::Flag => format!("yes/no (rate:{}={})", c.name, c.yes.clone().unwrap_or_default()),
            _ if c.of.is_some() => "ranges made here, for charts".into(),
            _ if c.made.is_some() => "counted here".into(),
            _ => "group".into(),
        };
        let shown: Vec<&str> = c.levels.iter().take(8).map(|s| s.as_str()).collect();
        let levels = if shown.is_empty() { String::new() } else { format!(": {}{}", shown.join(", "), if c.levels.len() > 8 { format!(" and {} more", c.levels.len() - 8) } else { String::new() }) };
        r.say(format!("- {}: {what}{levels}", c.name));
    }
    r.say("\nFINDINGS, most important first. Each would survive chance even after looking in this many places.");
    for f in &s.findings {
        r.say(format!("- [{:.0}] {}\n  live text to start from: {}", f.score, f.says, f.live.source()));
    }
    if s.findings.is_empty() {
        r.say("- None. The groups in this file do not differ in any way that is more than chance.");
    }
    if !s.quiet.is_empty() {
        r.say("\nNOT FINDINGS. These look like differences and are not. Never headline them.");
        s.quiet.iter().for_each(|q| r.say(format!("- {q}")));
    }
    if !s.notes.is_empty() {
        r.say("\nPROBLEMS IN THE DATA. Mention what matters in the footnote.");
        s.notes.iter().for_each(|q| r.say(format!("- {q}")));
    }
    r.say("\nA PLAIN STORY to improve. Pass only the parts you change.");
    r.say(serde_json::to_string_pretty(&Story::auto(&t, &s))?);
    Ok(r)
}

#[allow(clippy::too_many_arguments)]
pub fn propose(data: &Path, tab: Option<&str>, story: Option<&Value>, style: Option<&str>, bold: bool, accent: Option<&str>, count: usize, picture: &Path) -> Result<Reply> {
    let mut t = Table::load(data, tab)?;
    let s = study(&mut t);
    let story = Story::with(&mut t, &s, story)?;
    let mem = Memory::open()?;
    let words = Words::new(&t);
    let o = offers(&words, &story, &mem, count.clamp(1, 6), style, bold, accent, mem.reports.len() as u64)?;
    let mut r = Reply::default();
    r.say(format!("Compared with {} earlier pages. From left to right in the picture:", mem.reports.len()));
    for x in &o {
        let d = &x.direction;
        r.say(format!("\n{}  ({})\n  {}\n  {:.0} by {:.0}; {} for headlines, {} for text, {} for figures.", d.name, d.id, d.why, d.width, d.height, d.display, d.text, d.figures));
        match &x.like {
            Some((n, v)) => r.say(format!("  Closest earlier page: \"{n}\", {:.0}% alike.", v * 100.0)),
            None => r.say("  Nothing in memory to compare with."),
        }
    }
    if let Some(d) = picture.parent() {
        std::fs::create_dir_all(d)?;
    }
    sheet(&o).save(picture).with_context(|| format!("cannot write {}", picture.display()))?;
    r.images.push(picture.to_path_buf());
    Ok(r)
}

/// Lays changes over a document, object by object.
fn merge(base: &mut Value, over: &Value) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => o.iter().for_each(|(k, v)| merge(b.entry(k.clone()).or_insert(Value::Null), v)),
        (b, o) => *b = o.clone(),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn make_report(data: &Path, tab: Option<&str>, folder: &Path, name: &str, design: &str, tweaks: Option<&Value>, accent: Option<&str>, story: Option<&Value>) -> Result<Reply> {
    if name.is_empty() || name.len() > 60 || name.chars().any(|c| "<>:\"/\\|?*".contains(c)) {
        bail!("\"{name}\" cannot be used as a file name");
    }
    let mut t = Table::load(data, tab)?;
    t.path = std::path::absolute(data)?;
    let s = study(&mut t);
    let story = Story::with(&mut t, &s, story)?;
    let mut d = by_id(design, domain(&t))?;
    if let Some(a) = accent {
        d = d.branded(a)?;
    }
    if let Some(w) = tweaks.filter(|w| w.as_object().is_some_and(|o| !o.is_empty())) {
        let mut v = serde_json::to_value(&d)?;
        merge(&mut v, w);
        d = serde_json::from_value(v).context("the tweaks do not fit a design")?;
    }
    let words = Words::new(&t);
    let report = build(&words, &story, &d)?;
    let page = pages(&report).into_iter().next().context("the design has no page")?;
    let mut mem = Memory::open()?;
    let like = mem.nearest(&print(&page, name), name).map(|(p, v)| (p.name.clone(), v));
    let pbip = write_project(&std::path::absolute(folder)?, name, &t, &report)?;
    let expect = report.measures.iter().filter_map(|m| Some((m.name.clone(), m.expect.clone()?))).collect();
    let recipe = Recipe { data: t.path.clone(), sheet: t.sheet.clone(), design: design.into(), tweaks: tweaks.cloned().unwrap_or(Value::Null), story: story.clone(), expect };
    std::fs::write(recipe_path(&pbip), serde_json::to_string_pretty(&recipe)?)?;
    mem.remember(name, &report);
    mem.save()?;

    let mut r = Reply::default();
    r.say(format!("Built {}\nDesign: {}. Headline: \"{}\"", pbip.display(), d.name, words.of(&story.headline)?));
    let v = judge(&page);
    r.say(format!("Generated look: {:.0} of 100.", v.score));
    v.tells.iter().for_each(|x| r.say(format!("- {}: {}. {}", x.sign, x.seen, x.fix)));
    if let Some((n, v)) = like {
        r.say(format!("Closest earlier report: \"{n}\", {:.0}% alike{}.", v * 100.0, if v > too_alike(&d) { ", which is too close. Consider another design" } else { "" }));
    }
    r.say("Now photograph it and look at the picture before showing it to anyone.");
    Ok(r)
}

/// Whether two answers are the same, allowing for the last decimals.
pub fn near(a: &str, b: &str) -> bool {
    match (a.parse::<f64>(), b.parse::<f64>()) {
        (Ok(x), Ok(y)) => (x - y).abs() <= 1e-6 * x.abs().max(y.abs()).max(1.0),
        // Regions that group digits with a space do not agree on which one.
        _ => a.split_whitespace().eq(b.split_whitespace()),
    }
}

pub fn photo(pbip: &Path, out: Option<&Path>, scale: f64) -> Result<Reply> {
    let pbip = std::path::absolute(pbip)?;
    if pbip.extension().is_none_or(|e| e != "pbip") {
        bail!("{} is not a .pbip project", pbip.display());
    }
    let recipe: Option<Recipe> = std::fs::read(recipe_path(&pbip)).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let want: Vec<String> = recipe.iter().flat_map(|r| r.expect.keys().cloned()).collect();
    let folder = out.map(Path::to_path_buf).unwrap_or_else(|| pbip.parent().unwrap_or(Path::new(".")).join(".tastemaker").join("previews"));
    if let Some(x) = crate::project::Project::open(&pbip).map(|p| p.languages()).unwrap_or_default().first() {
        bail!("this project would not open in Power BI Desktop: {x}");
    }
    let shot = photograph(&pbip, &folder, &want, scale.clamp(1.0, 3.0))?;
    let mut r = Reply::default();
    for (name, f) in &shot.photos {
        r.say(format!("Photographed \"{name}\": {}", f.display()));
        r.images.push(f.clone());
    }
    shot.problems.iter().for_each(|p| r.say(format!("PROBLEM: {p}")));
    if let Some(rc) = &recipe {
        let wrong: Vec<String> = rc.expect.iter().filter_map(|(k, v)| shot.values.get(k).filter(|got| !near(v, got)).map(|got| format!("{k}: the file says \"{v}\", Power BI says \"{got}\""))).collect();
        let seen = rc.expect.keys().filter(|k| shot.values.contains_key(*k)).count();
        if seen > 0 && wrong.is_empty() {
            r.say(format!("Numbers: all {seen} figures and sentences in Power BI match the file."));
        }
        wrong.iter().for_each(|w| r.say(format!("WRONG NUMBER: {w}")));
        if seen < rc.expect.len() {
            let gone = rc.expect.len() - seen;
            r.say(format!("{} could not be checked, because {} measure was renamed, removed or broken after the report was built.", some(gone, "figure"), if gone == 1 { "its" } else { "their" }));
        }
    }
    let all = pages(&read_report(&report_dir(&pbip)?)?);
    for (name, f) in &shot.photos {
        if let Some(p) = all.iter().find(|p| p.name == *name) {
            inspect(f, p)?.iter().for_each(|x| r.say(format!("CHECK, page \"{name}\": {x}")));
        }
    }
    Ok(r)
}

pub fn critique(path: &Path) -> Result<Reply> {
    let mem = Memory::open()?;
    let dir = report_dir(path)?;
    let name = dir.file_name().map(|n| n.to_string_lossy().trim_end_matches(".Report").to_string()).unwrap_or_default();
    let mut r = Reply::default();
    for p in pages(&read_report(&dir)?) {
        let v = judge(&p);
        r.say(format!("\"{name}\", page \"{}\": generated look {:.0} of 100", v.page, v.score));
        v.tells.iter().for_each(|t| r.say(format!("- {} (+{:.0}): {}. {}", t.sign, t.points, t.seen, t.fix)));
        faint(&p).iter().for_each(|f| r.say(format!("- hard to read: {f}")));
        let me = print(&p, "");
        let others = mem.reports.iter().filter(|x| x.name != name && !x.name.starts_with(&format!("{name}, ")));
        if let Some((o, (v, parts))) = others.map(|x| (x, alike(&me, x))).max_by(|a, b| a.1 .0.total_cmp(&b.1 .0)) {
            let same: Vec<String> = parts.iter().filter(|x| x.1 > 0.6).map(|x| format!("{} {:.0}%", x.0, x.1 * 100.0)).collect();
            r.say(format!("- closest other report in memory: \"{}\", {:.0}% alike{}", o.name, v * 100.0, if same.is_empty() { String::new() } else { format!(" ({})", same.join(", ")) }));
        }
    }
    Ok(r)
}

pub fn check_data(data: &Path, tab: Option<&str>) -> Result<Reply> {
    let t = Table::load(data, tab)?;
    let a = t.audit();
    let mut r = Reply::default();
    r.say(format!("{} and {}.", some(t.rows, "row"), some(t.cols.len(), "column")));
    for (kind, name) in [("serious", "PUT RIGHT BEFORE USING THE DATA"), ("check", "WORTH CHECKING"), ("minor", "MINOR")] {
        let list: Vec<&String> = a.iter().filter(|x| x.0 == kind).map(|x| &x.1).collect();
        if !list.is_empty() {
            r.say(format!("\n{name}"));
            list.iter().for_each(|x| r.say(format!("- {x}")));
        }
    }
    if a.is_empty() {
        r.say("Nothing suspicious was found.");
    }
    Ok(r)
}

/// A professional look for a report that exists already.
pub fn restyle(p: &crate::project::Project, design: Option<&str>, accent: Option<&str>, simplify: bool) -> Result<Reply> {
    let words = p.model.iter().flat_map(|m| m.columns().map(|c| c.1.name.clone()).collect::<Vec<_>>()).chain([p.name.clone()]).collect::<Vec<_>>().join(" ");
    let about = crate::style::domain_of(&words);
    let mut d = match design {
        Some(id) => by_id(id, about)?,
        // Visuals made elsewhere usually sit in boxes, and white panels on grey carry those well.
        None => (0..).map(|i| crate::style::make("executive", about, crate::style::hash(&p.name) % 4096 + i)).find(|d| d.cards() && ["navy", "petrol", "steel", "teal", "forest", "graphite"].iter().any(|c| d.name.contains(c))).context("no design was found")?,
    };
    if let Some(a) = accent {
        d = d.branded(a)?;
    }
    if !d.calm() {
        bail!("an existing report can take on a professional style: executive, analyst, briefing or scorecard");
    }
    let before: Vec<f64> = pages(&p.report).iter().map(|g| judge(g).score).collect();
    let mut r = Reply::default();
    r.say(crate::edit::restyle(p, &d, simplify)?);
    let after = crate::project::Project::open(p.report_dir.as_deref().context("this project has no report")?)?;
    for (g, was) in pages(&after.report).iter().zip(before) {
        r.say(format!("Page \"{}\": generated look {was:.0} before, {:.0} now.", g.name, judge(g).score));
    }
    r.say("Photograph it and look at the result. Titles that only name their fields are left to you: change_visuals can reword them.");
    Ok(r)
}

pub fn make_theme(file: &Path, accent: Option<&str>, picture: Option<&Path>) -> Result<Reply> {
    if file.extension().is_none_or(|e| e != "json") {
        bail!("the theme file should end in .json");
    }
    let color = match (accent, picture) {
        (Some(a), _) => a.to_string(),
        (None, Some(p)) => look(p, true, "")?.accent,
        _ => bail!("give a colour, or a picture to take it from"),
    };
    let d = crate::style::make("executive", "general", 1).branded(&color)?;
    if let Some(p) = file.parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::write(file, serde_json::to_string_pretty(&crate::compose::theme(&d))?).with_context(|| format!("cannot write {}", file.display()))?;
    let mut r = Reply::default();
    r.say(format!("Wrote {}, built around {}. Data colours: {}. In Power BI Desktop: View, Themes, Browse for themes.", file.display(), d.base.accent, d.data.join(", ")));
    Ok(r)
}

pub fn remember(paths: &[PathBuf]) -> Result<Reply> {
    let mut mem = Memory::open()?;
    let mut names = vec![];
    for p in paths {
        names.extend(mem.import(p)?);
    }
    mem.save()?;
    let mut r = Reply::default();
    r.say(if names.is_empty() { "No Power BI project reports were found there. Save a .pbix as a .pbip project first.".into() } else { format!("Remembered {}: {}. New designs will stay away from these.", names.len(), names.join(", ")) });
    Ok(r)
}

pub fn taste(picture: &Path, liked: bool, notes: &str) -> Result<Reply> {
    let mut mem = Memory::open()?;
    let t = look(picture, liked, notes)?;
    let mut r = Reply::default();
    r.say(format!("{} \"{}\": {} paper, {} ink, {} accent; {:.0}% of it is filled.", if liked { "Will lean towards" } else { "Will stay away from" }, t.name, crate::color::word(&t.paper), crate::color::word(&t.ink), crate::color::word(&t.accent), t.busy * 100.0));
    mem.taste.retain(|x| x.name != t.name);
    mem.taste.push(t);
    mem.save()?;
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_agree_when_they_should() {
        assert!(near("59.76435897435897", "59.764358974359"));
        assert!(near("Not one of 1,248", "Not one of 1,248"));
        assert!(!near("0.27", "0.28") && !near("a", "b"));
    }

    #[test]
    fn tweaks_reach_one_colour_and_leave_the_rest() {
        let mut v = serde_json::json!({"base": {"bg": "#FFFFFF", "accent": "#111111"}, "flip": true});
        merge(&mut v, &serde_json::json!({"base": {"accent": "#AA0000"}}));
        assert_eq!(v, serde_json::json!({"base": {"bg": "#FFFFFF", "accent": "#AA0000"}, "flip": true}));
    }
}
