//! What earlier reports looked like, so the next one can look different.
//!
//! A report is reduced to a print: its colours by the area they cover, its typefaces, the kinds of
//! visuals, and a coarse map of what sits where. Any Power BI report in PBIR format can be read,
//! whoever made it.
use crate::color::distance;
use crate::learn::Taste;
use crate::pbir::{read_report, report_dir, Report};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const ACROSS: usize = 16;
const DOWN: usize = 9;

/// One thing on a page, as the critic and the memory see it.
#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    pub kind: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// The colour behind it, if it has one.
    pub fill: Option<String>,
    pub framed: bool,
    pub round: bool,
    /// Words typed into it, and whether any of its words are calculated.
    pub words: String,
    pub title: Option<String>,
    pub live: bool,
    pub colors: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Page {
    pub name: String,
    /// Where its files are, as in "definition/pages/page1/". Visuals on different pages may share a name.
    pub folder: String,
    pub w: f64,
    pub h: f64,
    pub bg: String,
    pub items: Vec<Item>,
    pub fonts: BTreeSet<String>,
    pub theme: Vec<String>,
    /// Whether the filter pane is open beside the page.
    pub pane: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Print {
    pub name: String,
    pub width: f64,
    pub height: f64,
    pub colors: Vec<(String, f64)>,
    pub fonts: Vec<String>,
    pub visuals: BTreeMap<String, f64>,
    pub map: String,
}

pub fn is_number(kind: &str) -> bool {
    matches!(kind, "card" | "cardVisual" | "kpi" | "multiRowCard" | "cardNew")
}

pub fn is_data(kind: &str) -> bool {
    !matches!(kind, "shape" | "textbox" | "image" | "actionButton" | "slicer" | "advancedSlicerVisual" | "listSlicer" | "group" | "basicShape")
}

/// The text of a literal, without its quotes.
fn plain(v: &Value) -> Option<String> {
    let s = v.pointer("/expr/Literal/Value").and_then(Value::as_str).or_else(|| v.as_str())?;
    Some(s.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')).unwrap_or(s).replace("''", "'"))
}

fn prop<'a>(v: &'a Value, object: &str, name: &str) -> Option<&'a Value> {
    v.get(object)?.as_array()?.iter().find_map(|e| e.get("properties").unwrap_or(e).get(name))
}

fn hex(v: Option<&Value>) -> Option<String> {
    plain(v?.pointer("/solid/color")?).filter(|s| s.len() >= 7 && s.starts_with('#')).map(|s| s[..7].to_uppercase())
}

fn on(v: Option<&Value>) -> Option<bool> {
    let v = v?;
    v.as_bool().or_else(|| plain(v).map(|s| s == "true"))
}

/// Walks a document, handing every text to `f` with the key it sits under.
fn texts(v: &Value, key: &str, f: &mut impl FnMut(&str, &str)) {
    match v {
        Value::String(s) => f(key, s),
        Value::Array(a) => a.iter().for_each(|x| texts(x, key, f)),
        Value::Object(o) => o.iter().for_each(|(k, x)| texts(x, if ["expr", "Literal", "Value", "solid", "color"].contains(&k.as_str()) { key } else { k }, f)),
        _ => {}
    }
}

fn family(s: &str) -> String {
    let first = s.trim_matches('\'').split(',').next().unwrap_or(s).trim().trim_matches(['\'', '"']);
    let first = if first.starts_with("wf_standard") { "DIN" } else { first };
    ["Semibold", "Bold", "Light", "SemiLight", "Semilight"].iter().fold(first.to_string(), |s, w| s.trim_end_matches(w).trim().to_string())
}

/// The pages of a report as lists of things.
pub fn pages(r: &Report) -> Vec<Page> {
    let named = r.files.iter().find(|f| f.0 == "definition/report.json").and_then(|f| f.1.pointer("/themeCollection/customTheme/name")).and_then(Value::as_str).unwrap_or("");
    let is_theme = |f: &&(String, Value)| f.0.contains("RegisteredResources") && f.1.get("visualStyles").or(f.1.get("dataColors")).is_some();
    let theme = r.files.iter().filter(is_theme).find(|f| f.0.ends_with(named)).or_else(|| r.files.iter().find(is_theme)).map(|f| &f.1);
    let every = theme.and_then(|t| t.pointer("/visualStyles/*/*"));
    let theme_hex = |object: &str| every.and_then(|e| hex(prop(e, object, "color")));
    let theme_on = |object: &str| every.and_then(|e| on(prop(e, object, "show")));
    let shades: Vec<String> = theme.and_then(|t| t.get("dataColors")).and_then(Value::as_array).map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_uppercase)).collect()).unwrap_or_default();
    let report = r.files.iter().find(|f| f.0 == "definition/report.json").map(|f| &f.1);
    let pane = report.and_then(|r| r.get("objects")).is_none_or(|o| on(prop(o, "outspacePane", "visible")) != Some(false) && on(prop(o, "outspacePane", "expanded")) != Some(false));

    let mut out = vec![];
    for (path, doc) in r.files.iter().filter(|f| f.0.ends_with("/page.json")) {
        let folder = path.trim_end_matches("page.json");
        let page_theme = theme.and_then(|t| t.pointer("/visualStyles/page/*"));
        let bg = doc.get("objects").and_then(|o| hex(prop(o, "background", "color"))).or_else(|| page_theme.and_then(|p| hex(prop(p, "background", "color")))).unwrap_or("#FFFFFF".into());
        let mut fonts = BTreeSet::new();
        if let Some(t) = theme {
            texts(t, "", &mut |k, s| {
                if k == "fontFace" || k == "fontFamily" {
                    fonts.insert(family(s));
                }
            });
        }
        let mut items = vec![];
        for (_, v) in r.files.iter().filter(|f| f.0.starts_with(folder) && f.0.ends_with("visual.json")) {
            let at = |k: &str| v["position"][k].as_f64().unwrap_or(0.0);
            let kind = v["visual"]["visualType"].as_str().unwrap_or("group").to_string();
            if kind == "group" {
                continue;
            }
            let (o, c) = (&v["visual"]["objects"], &v["visual"]["visualContainerObjects"]);
            let shape = kind == "shape" || kind == "basicShape";
            let fill = if shape {
                (on(prop(o, "fill", "show")) != Some(false)).then(|| hex(prop(o, "fill", "fillColor"))).flatten()
            } else {
                on(prop(c, "background", "show")).or(theme_on("background")).unwrap_or(is_data(&kind)).then(|| hex(prop(c, "background", "color")).or(theme_hex("background")).unwrap_or("#FFFFFF".into()))
            };
            let border = on(prop(c, "border", "show")).or(theme_on("border")).unwrap_or(false);
            let radius = prop(c, "border", "radius").and_then(plain).or_else(|| every.and_then(|e| prop(e, "border", "radius")).map(|v| v.to_string()));
            let mut colors = BTreeSet::new();
            let mut words = vec![];
            texts(v, "", &mut |k, s| {
                let s = s.trim_matches('\'');
                if s.len() == 7 && s.starts_with('#') {
                    colors.insert(s.to_uppercase());
                } else if k == "fontFamily" {
                    fonts.insert(family(s));
                } else if k == "value" && kind == "textbox" {
                    words.push(s.to_string());
                }
            });
            let spoken = prop(o, "text", "text").filter(|_| shape);
            if let Some(s) = spoken.and_then(plain) {
                words.push(s);
            }
            let title = prop(c, "title", "text").filter(|_| on(prop(c, "title", "show")) != Some(false));
            let live = |v: Option<&Value>| v.is_some_and(|v| v.pointer("/expr/Measure").is_some());
            items.push(Item {
                id: v["name"].as_str().unwrap_or("").into(),
                x: at("x"),
                y: at("y"),
                w: at("width"),
                h: at("height"),
                framed: border || fill.as_ref().is_some_and(|f| *f != bg),
                round: radius.is_some_and(|r| !matches!(r.as_str(), "0" | "0D" | "0L" | "null")),
                fill,
                words: words.join(" "),
                live: live(spoken) || live(title),
                title: title.and_then(plain),
                colors: colors.into_iter().collect(),
                kind,
            });
        }
        if fonts.is_empty() {
            fonts.insert("Segoe UI".into());
        }
        out.push(Page { name: doc["displayName"].as_str().unwrap_or("Page").into(), folder: folder.into(), w: doc["width"].as_f64().unwrap_or(1280.0), h: doc["height"].as_f64().unwrap_or(720.0), bg, items, fonts, theme: shades.clone(), pane });
    }
    let order: Vec<&str> = r.files.iter().find(|f| f.0 == "definition/pages/pages.json").and_then(|f| f.1["pageOrder"].as_array()).into_iter().flatten().filter_map(Value::as_str).collect();
    out.sort_by_key(|p| order.iter().position(|o| p.folder.trim_end_matches('/').ends_with(&format!("/{o}"))).unwrap_or(usize::MAX));
    out
}

fn letter(i: &Item) -> char {
    match i.kind.as_str() {
        k if is_number(k) => 'n',
        "tableEx" | "pivotTable" => 'g',
        "slicer" | "advancedSlicerVisual" | "listSlicer" => 's',
        "textbox" => 't',
        "shape" | "basicShape" if i.fill.is_none() => 't',
        "shape" | "basicShape" => 'b',
        _ => 'c',
    }
}

pub fn print(p: &Page, name: &str) -> Print {
    let area = (p.w * p.h).max(1.0);
    let mut colors: BTreeMap<String, f64> = BTreeMap::new();
    let mut covered = 0.0;
    for i in &p.items {
        let part = (i.w * i.h / area).min(1.0);
        if let Some(f) = i.fill.as_ref().filter(|f| **f != p.bg) {
            *colors.entry(f.clone()).or_default() += part;
            covered += part;
        }
        for c in i.colors.iter().filter(|c| Some(*c) != i.fill.as_ref() && **c != p.bg) {
            *colors.entry(c.clone()).or_default() += 0.012;
        }
    }
    *colors.entry(p.bg.clone()).or_default() += (1.0 - covered).max(0.12);
    let total: f64 = colors.values().sum();
    let mut colors: Vec<(String, f64)> = colors.into_iter().map(|(c, w)| (c, w / total)).collect();
    colors.sort_by(|a, b| b.1.total_cmp(&a.1));
    colors.truncate(12);

    let mut visuals: BTreeMap<String, f64> = BTreeMap::new();
    for i in p.items.iter().filter(|i| is_data(&i.kind) || i.kind == "image") {
        *visuals.entry(i.kind.clone()).or_default() += 1.0;
    }
    let mut map = String::new();
    for row in 0..DOWN {
        for col in 0..ACROSS {
            let (x, y) = ((col as f64 + 0.5) * p.w / ACROSS as f64, (row as f64 + 0.5) * p.h / DOWN as f64);
            let here = p.items.iter().filter(|i| i.x <= x && x < i.x + i.w && i.y <= y && y < i.y + i.h);
            map.push(here.map(letter).max_by_key(|c| "btsngc".find(*c)).unwrap_or('.'));
        }
    }
    Print { name: name.into(), width: p.w, height: p.h, colors, fonts: p.fonts.iter().cloned().collect(), visuals, map }
}

fn near(a: &[(String, f64)], b: &[(String, f64)]) -> f64 {
    a.iter().map(|(c, w)| w * b.iter().map(|(d, v)| distance(c, d) + if *v < 0.03 { 0.04 } else { 0.0 }).fold(f64::MAX, f64::min)).sum()
}

/// How alike two pages look, 0 to 1, with the parts it is made of.
pub fn alike(a: &Print, b: &Print) -> (f64, [(&'static str, f64); 5]) {
    let palette = (-(near(&a.colors, &b.colors) + near(&b.colors, &a.colors)) / 2.0 / 0.07).exp();
    let cells: Vec<(char, char)> = a.map.chars().zip(b.map.chars()).filter(|(x, y)| *x != '.' || *y != '.').collect();
    let layout = cells.iter().filter(|(x, y)| x == y).count() as f64 / cells.len().max(1) as f64;
    let (x, y): (BTreeSet<_>, BTreeSet<_>) = (a.fonts.iter().collect(), b.fonts.iter().collect());
    let fonts = x.intersection(&y).count() as f64 / x.union(&y).count().max(1) as f64;
    let dot: f64 = a.visuals.iter().map(|(k, v)| v * b.visuals.get(k).unwrap_or(&0.0)).sum();
    let size = |p: &Print| p.visuals.values().map(|v| v * v).sum::<f64>().sqrt();
    let mix = if size(a) * size(b) > 0.0 { dot / (size(a) * size(b)) } else { 0.0 };
    let shape = if (a.width / a.height - b.width / b.height).abs() < 0.03 { 1.0 } else { 0.0 };
    let parts = [("colours", palette), ("layout", layout), ("typefaces", fonts), ("kinds of visual", mix), ("page shape", shape)];
    (0.35 * palette + 0.3 * layout + 0.15 * fonts + 0.12 * mix + 0.08 * shape, parts)
}

#[derive(Default, Serialize, Deserialize)]
pub struct Memory {
    #[serde(default)]
    pub reports: Vec<Print>,
    #[serde(default)]
    pub taste: Vec<Taste>,
    #[serde(skip)]
    file: PathBuf,
}

impl Memory {
    /// The memory of this user. TASTEMAKER_HOME moves it.
    pub fn open() -> Result<Memory> {
        let home = std::env::var_os("TASTEMAKER_HOME").map(PathBuf::from).or_else(|| std::env::var_os("USERPROFILE").or(std::env::var_os("HOME")).map(|h| PathBuf::from(h).join(".tastemaker"))).context("no home folder to keep the memory in; set TASTEMAKER_HOME")?;
        Memory::at(home.join("memory.json"))
    }

    pub fn at(file: PathBuf) -> Result<Memory> {
        let mut m = match std::fs::read(&file) {
            // A damaged memory is reported, never quietly replaced by an empty one.
            Ok(b) => serde_json::from_slice(&b).with_context(|| format!("{} is damaged; mend or delete it", file.display()))?,
            Err(_) => Memory::default(),
        };
        m.file = file;
        Ok(m)
    }

    pub fn save(&self) -> Result<()> {
        if let Some(d) = self.file.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(&self.file, serde_json::to_string_pretty(self)?).with_context(|| format!("cannot write {}", self.file.display()))
    }

    /// Adds a report, replacing an earlier version of the same one.
    pub fn remember(&mut self, name: &str, r: &Report) -> usize {
        let pages = pages(r);
        self.reports.retain(|p| p.name != name && !p.name.starts_with(&format!("{name}, ")));
        for p in &pages {
            let label = if pages.len() > 1 { format!("{name}, {}", p.name) } else { name.to_string() };
            self.reports.push(print(p, &label));
        }
        pages.len()
    }

    /// Adds every report found at a path: a .pbip, a .Report folder, or a folder that holds some.
    pub fn import(&mut self, path: &Path) -> Result<Vec<String>> {
        let mut found = vec![];
        let is_report = |p: &Path| p.to_string_lossy().ends_with(".Report") || p.join("definition").join("pages").is_dir();
        if path.is_file() || is_report(path) {
            found.push(report_dir(path)?);
        } else {
            for e in std::fs::read_dir(path).with_context(|| format!("cannot read {}", path.display()))? {
                let p = e?.path();
                if p.is_dir() && is_report(&p) {
                    found.push(p);
                }
            }
        }
        let mut names = vec![];
        for d in found {
            let name = d.file_name().map(|n| n.to_string_lossy().trim_end_matches(".Report").to_string()).unwrap_or_default();
            if self.remember(&name, &read_report(&d)?) > 0 {
                names.push(name);
            }
        }
        Ok(names)
    }

    /// The most similar page in memory, leaving out one by this name.
    pub fn nearest(&self, p: &Print, except: &str) -> Option<(&Print, f64)> {
        self.reports.iter().filter(|r| r.name != except).map(|r| (r, alike(p, r).0)).max_by(|a, b| a.1.total_cmp(&b.1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose::{build, Words};
    use crate::insight::study;
    use crate::story::Story;
    use crate::style::make;

    #[test]
    fn the_same_page_is_alike_and_another_style_is_not() {
        let mut t = crate::live::tests::shop();
        let st = study(&mut t);
        let s = Story::with(&mut t, &st, None).unwrap();
        let w = Words::new(&t);
        let look = |k: &str, seed| print(&pages(&build(&w, &s, &make(k, "retail", seed)).unwrap())[0], k);
        assert!(alike(&look("ledger", 3), &look("ledger", 3)).0 > 0.99);
        for (a, b) in [("ledger", "poster"), ("duel", "broadsheet"), ("memo", "atlas")] {
            let x = alike(&look(a, 1), &look(b, 1)).0;
            assert!(x < 0.6, "{a} and {b}: {x}");
        }
    }

    #[test]
    fn memory_survives_and_damage_is_reported() {
        let f = std::env::temp_dir().join(format!("tm_mem_{}.json", std::process::id()));
        let mut m = Memory::at(f.clone()).unwrap();
        m.reports.push(Print { name: "a".into(), width: 1.0, height: 1.0, colors: vec![], fonts: vec![], visuals: BTreeMap::new(), map: String::new() });
        m.save().unwrap();
        assert_eq!(Memory::at(f.clone()).unwrap().reports.len(), 1);
        std::fs::write(&f, "{ half a file").unwrap();
        assert!(Memory::at(f.clone()).is_err());
        std::fs::remove_file(f).ok();
    }
}
