//! Changes the pages of an existing report, whoever made it.
use crate::color::{lab, pale};
use crate::compose::page::{dress, look_of, plain_title, titled};
use crate::data::some;
use crate::memory::{is_data, is_number, pages, Item, Page};
use crate::pbir::{self, num, one, paint, text, yes};
use crate::project::{field_name, Change, Project};
use crate::style::Direction;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

fn eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

/// (folder of the page, its document) for a page given by title or folder name.
fn page_of<'a>(p: &'a Project, name: Option<&str>) -> Result<(String, &'a Value)> {
    let all: Vec<(String, &Value)> = p.report.files.iter().filter(|f| f.0.ends_with("/page.json")).map(|(f, v)| (f.trim_end_matches("page.json").to_string(), v)).collect();
    let titles = || all.iter().filter_map(|x| x.1["displayName"].as_str()).collect::<Vec<_>>().join(", ");
    match name.filter(|n| !n.trim().is_empty()) {
        None if all.len() == 1 => Ok(all[0].clone()),
        None => bail!("say which page: {}", titles()),
        Some(n) => all.iter().find(|x| x.1["displayName"].as_str().is_some_and(|t| eq(t, n)) || x.1["name"].as_str() == Some(n)).cloned().with_context(|| format!("there is no page \"{n}\"; the pages are: {}", titles())),
    }
}

fn dir(p: &Project) -> Result<&std::path::PathBuf> {
    p.report_dir.as_ref().context("this project has no report")
}

#[derive(Default)]
pub struct NewVisual {
    pub kind: String,
    pub category: Option<String>,
    pub values: Vec<String>,
    pub series: Option<String>,
    pub title: Option<String>,
    /// A line under the title: what is measured.
    pub note: Option<String>,
    /// x, y, width, height
    pub at: Option<[f64; 4]>,
}

/// Plain chart names and what Power BI calls them: (name, type, role of the groups, role of the values, role of the second grouping).
pub const CHARTS: [(&str, &str, &str, &str, &str); 17] = [
    ("combo", "lineClusteredColumnComboChart", "Category", "Y", "Series"),
    ("bar", "clusteredBarChart", "Category", "Y", "Series"),
    ("column", "clusteredColumnChart", "Category", "Y", "Series"),
    ("stacked_bar", "barChart", "Category", "Y", "Series"),
    ("stacked_column", "columnChart", "Category", "Y", "Series"),
    ("bar_100", "hundredPercentStackedBarChart", "Category", "Y", "Series"),
    ("line", "lineChart", "Category", "Y", "Series"),
    ("area", "areaChart", "Category", "Y", "Series"),
    ("waterfall", "waterfallChart", "Category", "Y", "Breakdown"),
    ("funnel", "funnel", "Category", "Y", "Series"),
    ("treemap", "treemap", "Group", "Values", "Details"),
    ("donut", "donutChart", "Category", "Y", "Series"),
    ("scatter", "scatterChart", "Category", "Y", "Series"),
    ("table", "tableEx", "Values", "Values", "Values"),
    ("matrix", "pivotTable", "Rows", "Values", "Columns"),
    ("card", "cardVisual", "Data", "Data", "Data"),
    ("slicer", "slicer", "Values", "Values", "Values"),
];

/// The largest empty space on a page, in steps of a sixteenth of its width and a ninth of its height.
fn room(p: &Page) -> Option<[f64; 4]> {
    let (cw, ch) = (p.w / 32.0, p.h / 18.0);
    let free = |x: usize, y: usize| !p.items.iter().any(|i| i.x < (x as f64 + 1.0) * cw - 1.0 && i.x + i.w > x as f64 * cw + 1.0 && i.y < (y as f64 + 1.0) * ch - 1.0 && i.y + i.h > y as f64 * ch + 1.0);
    let mut best: Option<(usize, [usize; 4])> = None;
    for x in 0..32 {
        for y in 0..18 {
            let mut wide = 32 - x;
            for h in 1..=18 - y {
                wide = (0..wide).take_while(|&k| free(x + k, y + h - 1)).count();
                if wide as f64 * cw < 200.0 {
                    break;
                }
                if h as f64 * ch >= 130.0 && best.is_none_or(|b| wide * h > b.0) {
                    best = Some((wide * h, [x, y, wide, h]));
                }
            }
        }
    }
    best.map(|(_, [x, y, w, h])| [x as f64 * cw + 12.0, y as f64 * ch + 10.0, w as f64 * cw - 24.0, h as f64 * ch - 20.0])
}

impl Project {
    /// A field as a visual asks for it. A number column is added up, as Power BI itself would do.
    fn projection(&self, name: &str, value: bool) -> Result<(Value, Value)> {
        let m = self.model()?;
        let (t, f) = field_name(name);
        let fits = |n: &str| t.as_ref().is_none_or(|t| eq(t, n));
        if let Some((t, i)) = m.measures().find(|(t, i)| eq(&i.name, &f) && fits(&t.name)) {
            let e = pbir::measure(&t.name, &i.name);
            return Ok((pbir::field(&e, &t.name, &i.name, false), e));
        }
        let (t, i) = m.columns().find(|(t, i)| eq(&i.name, &f) && fits(&t.name)).with_context(|| format!("there is no measure or column \"{name}\""))?;
        let e = pbir::column(&t.name, &i.name);
        if value && matches!(i.prop("dataType"), Some("int64" | "double" | "decimal")) {
            let sum = json!({"Aggregation": {"Expression": e, "Function": 0}});
            return Ok((json!({"field": sum, "queryRef": format!("Sum({}.{})", t.name, i.name), "nativeQueryRef": format!("Sum of {}", i.name)}), sum));
        }
        Ok((pbir::field(&e, &t.name, &i.name, !value), e))
    }
}

/// A kind of chart: see CHARTS.
pub type Kind = (&'static str, &'static str, &'static str, &'static str, &'static str);

/// A kind of chart by its plain name or by Power BI's.
pub fn kind_of(name: &str) -> Result<Kind> {
    CHARTS.iter().find(|c| eq(c.0, name) || eq(c.1, name)).copied().with_context(|| format!("\"{name}\" is not a chart; use one of: {}", CHARTS.map(|c| c.0).join(", ")))
}

impl Project {
    /// Whether a chart is grouped by dates, which are drawn as time. Everything else gets a label for each group.
    pub fn by_date(&self, v: &NewVisual) -> bool {
        let Some((t, f)) = v.category.as_ref().map(|c| field_name(c)) else { return false };
        self.model.iter().flat_map(|m| m.columns()).any(|(x, i)| eq(&i.name, &f) && t.as_ref().is_none_or(|t| eq(t, &x.name)) && i.prop("dataType") == Some("dateTime"))
    }

    /// A share and a count on one scale: the share becomes invisible.
    pub fn mixed(&self, v: &NewVisual) -> Option<String> {
        let share = |n: &String| {
            let f = field_name(n).1;
            self.model.iter().flat_map(|m| m.measures()).find(|(_, i)| eq(&i.name, &f)).map(|(_, i)| i.prop("formatString").is_some_and(|f| f.contains('%')))
        };
        let kinds: Vec<bool> = v.values.iter().filter_map(share).collect();
        let one_scale = !["table", "matrix", "card", "scatter", "slicer"].contains(&v.kind.as_str());
        (one_scale && kinds.contains(&true) && kinds.contains(&false)).then(|| format!(" \"{}\" puts percentages and other numbers on one scale, where the percentages cannot be seen. Use two charts or a table.", v.title.clone().unwrap_or_else(|| plain_title(v))))
    }
}

/// The query of a visual: its fields in their places, and a sensible order.
pub fn bind(p: &Project, &(name, _, group, value, second): &Kind, v: &NewVisual) -> Result<Value> {
    if v.category.is_none() && v.values.is_empty() {
        bail!("say what to show: a category, values, or both");
    }
    let mut roles: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    let (mut by_value, mut by_group) = (None, None);
    if let Some(c) = &v.category {
        let (field, e) = p.projection(c, false)?;
        // Months, dates and numbers have an order of their own.
        let (t, f) = field_name(c);
        let own = p.model()?.columns().any(|(x, i)| eq(&i.name, &f) && t.as_ref().is_none_or(|t| eq(t, &x.name)) && (i.prop("sortByColumn").is_some() || matches!(i.prop("dataType"), Some("dateTime" | "int64"))));
        if own || ["line", "area"].contains(&name) {
            by_group = Some(e);
        }
        // A table shows only its active fields if any is marked so, and a table has nothing to drill into.
        let mut field = field;
        if group == value {
            field.as_object_mut().map(|f| f.remove("active"));
        }
        roles.entry(group).or_default().push(field);
    }
    for (i, x) in v.values.iter().enumerate() {
        let (field, e) = p.projection(x, true)?;
        by_value.get_or_insert(e);
        let role = match (name, i) {
            ("scatter", 0) => "X",
            ("scatter", 2) => "Size",
            ("combo", 1..) => "Y2",
            _ => value,
        };
        roles.entry(role).or_default().push(field);
    }
    if let Some(s) = &v.series {
        roles.entry(second).or_default().push(p.projection(s, false)?.0);
    }
    let state: serde_json::Map<String, Value> = roles.into_iter().map(|(r, f)| (r.to_string(), json!({"projections": f}))).collect();
    let mut query = json!({"queryState": state});
    let sorted = !["card", "slicer", "scatter", "treemap", "donut"].contains(&name) && v.category.is_some();
    let order = match (by_group, by_value) {
        (Some(g), _) if name != "table" && name != "funnel" => Some((g, "Ascending")),
        (_, Some(v)) => Some((v, "Descending")),
        _ => None,
    };
    if let (Some((e, way)), true) = (order, sorted) {
        query["sortDefinition"] = json!({"sort": [{"field": e, "direction": way}], "isDefaultSort": false});
    }
    Ok(query)
}

pub fn add_visual(p: &Project, page: Option<&str>, v: &NewVisual) -> Result<String> {
    let d = dir(p)?;
    let (folder, doc) = page_of(p, page)?;
    let c = kind_of(&v.kind)?;
    let query = bind(p, &c, v)?;
    let g = pages(&p.report).into_iter().find(|g| doc["displayName"].as_str() == Some(&g.name)).context("the page cannot be read")?;
    let [x, y, w, h] = match v.at {
        Some(a) if a[0] >= 0.0 && a[1] >= 0.0 && a[2] >= 20.0 && a[3] >= 20.0 && a[0] + a[2] <= g.w + 1.0 && a[1] + a[3] <= g.h + 1.0 => a,
        Some(_) => bail!("that place is outside the page, which is {:.0} by {:.0}", g.w, g.h),
        None => room(&g).context("the page is full. Give a position, make room, or add a page")?,
    };
    let look = look_of(p, None)?;
    let many = v.series.is_some() || v.values.len() > 1;
    let id = format!("{}_{:08x}", c.0, crate::style::hash(&format!("{:?}{:?}{}", v.category, v.values, p.report.files.len())) as u32);
    let z = g.items.len() * 100 + 10_000;
    let title = v.title.clone().unwrap_or_else(|| if ["slicer", "card"].contains(&c.0) { String::new() } else { plain_title(v) });
    let mut frame = titled(&look, &title, v.note.as_deref().unwrap_or(""));
    frame["general"] = one(json!({"altText": text(&if title.is_empty() { plain_title(v) } else { title.clone() })}));
    let panel = look.cards() && c.0 != "slicer";
    if panel {
        frame["background"] = one(json!({"show": yes(true), "color": paint(&look.base.bg), "transparency": num(0.0)}));
        frame["padding"] = one(json!({"top": num(14.0), "bottom": num(12.0), "left": num(16.0), "right": num(16.0)}));
    }
    let objects = dress(&look, c.0, many, false, &query, if panel { w - 32.0 } else { w }, 10.0, p.by_date(v));
    let visual = json!({"visualType": c.1, "query": query, "objects": objects, "visualContainerObjects": frame, "drillFilterOtherVisuals": true});
    let doc = json!({"$schema": pbir::visual_schema(), "name": id, "position": {"x": x.round(), "y": y.round(), "z": z, "width": w.round(), "height": h.round(), "tabOrder": z}, "visual": visual});
    let mut ch = Change::new(&p.root, &format!("added a {}", c.0.replace('_', " ")));
    ch.put(d.join(format!("{folder}visuals/{id}/visual.json")), pretty(&doc));
    ch.commit()?;
    Ok(format!("Added \"{id}\" to the page \"{}\" at {:.0},{:.0}, {:.0} by {:.0}.{}", g.name, x, y, w, h, p.mixed(v).unwrap_or_default()))
}

/// What a visual shows now, as it would be asked for.
fn asked(v: &Value, &(name, _, group, value, second): &Kind) -> NewVisual {
    let state = &v["visual"]["query"]["queryState"];
    let named = |p: &Value| -> Option<(String, bool)> {
        let f = ["Measure", "Column"].iter().find_map(|k| p.pointer(&format!("/field/{k}")).or_else(|| p.pointer(&format!("/field/Aggregation/Expression/{k}"))))?;
        Some((format!("{}[{}]", f.pointer("/Expression/SourceRef/Entity")?.as_str()?, f["Property"].as_str()?), p.pointer("/field/Column").is_some()))
    };
    let of = |role: &str| -> Vec<(String, bool)> { state[role]["projections"].as_array().into_iter().flatten().filter_map(named).collect() };
    let mut x = NewVisual { kind: name.into(), ..Default::default() };
    if group == value {
        let all = of(value);
        x.category = all.iter().find(|f| f.1).map(|f| f.0.clone());
        x.values = all.into_iter().filter(|f| Some(&f.0) != x.category.as_ref()).map(|f| f.0).collect();
    } else {
        x.category = of(group).into_iter().next().map(|f| f.0);
        x.values = if name == "scatter" { ["X", "Y", "Size"].iter().flat_map(|r| of(r)).map(|f| f.0).collect() } else { of(value).into_iter().map(|f| f.0).collect() };
        x.series = of(second).into_iter().next().map(|f| f.0);
    }
    x
}

/// Moves, resizes, retitles, retypes or deletes visuals, or gives them other fields. `changes` are objects with "visual" and what to change.
pub fn change_visuals(p: &Project, changes: &[Value]) -> Result<String> {
    let d = dir(p)?;
    let mut c = Change::new(&p.root, "changed visuals");
    let mut said = vec![];
    for x in changes {
        let id = x["visual"].as_str().context("each change needs \"visual\", the name shown by project_overview")?;
        let on = x["page"].as_str().filter(|n| !n.trim().is_empty()).map(|n| page_of(p, Some(n))).transpose()?.map(|g| g.0);
        let found: Vec<&(String, Value)> = p.report.files.iter().filter(|f| f.0.ends_with(&format!("/visuals/{id}/visual.json")) && on.as_ref().is_none_or(|g| f.0.starts_with(g))).collect();
        let (f, v) = match found.as_slice() {
            [one] => (&one.0, &one.1),
            [] => bail!("there is no visual \"{id}\"{}", if on.is_some() { " on that page" } else { "" }),
            many => bail!("{} pages have a visual called \"{id}\". Say which with \"page\"", many.len()),
        };
        if x["delete"].as_bool() == Some(true) {
            c.remove(d.join(f));
            said.push(format!("deleted {id}"));
            continue;
        }
        let mut v = v.clone();
        for k in ["x", "y", "width", "height"] {
            if let Some(n) = x[k].as_f64() {
                v["position"][k] = json!(n);
            }
        }
        let size = (v["position"]["width"].as_f64().unwrap_or(600.0), v["position"]["height"].as_f64().unwrap_or(300.0));
        if let Some(t) = x["title"].as_str() {
            let mut props = v.pointer("/visual/visualContainerObjects/title/0/properties").cloned().unwrap_or(json!({}));
            props["show"] = yes(!t.is_empty());
            props["text"] = text(t);
            v["visual"]["visualContainerObjects"]["title"] = one(props);
        }
        if let Some(k) = x["type"].as_str() {
            let now = v["visual"]["visualType"].as_str().unwrap_or("").to_string();
            let from = CHARTS.iter().find(|c| c.1 == now);
            let to = CHARTS.iter().find(|c| eq(c.0, k)).with_context(|| format!("\"{k}\" is not a chart"))?;
            if from.is_none_or(|f| (f.2, f.3) != (to.2, to.3)) {
                bail!("a {now} cannot simply become a {k}, because it holds its fields differently. Add a new visual and delete this one");
            }
            v["visual"]["visualType"] = json!(to.1);
        }
        if let Some(u) = x["units"].as_str() {
            let n = match u {
                "none" => 1.0,
                "thousands" => 1e3,
                "millions" => 1e6,
                "auto" => 0.0,
                _ => bail!("units are none, thousands, millions or auto"),
            };
            let mut l = v.pointer("/visual/objects/labels/0/properties").cloned().unwrap_or(json!({"show": yes(true)}));
            l["labelDisplayUnits"] = num(n);
            if let Some(places) = x["decimals"].as_f64() {
                l["labelPrecision"] = num(places);
            }
            v["visual"]["objects"]["labels"] = one(l);
        }
        if let Some(m) = x["slicer"].as_str() {
            let (mode, single) = match m {
                "dropdown" => ("Dropdown", false),
                "list" => ("Basic", false),
                "single" => ("Dropdown", true),
                _ => bail!("a slicer is a dropdown, a list, or single for one choice at a time"),
            };
            v["visual"]["objects"]["data"] = one(json!({"mode": text(mode)}));
            v["visual"]["objects"]["selection"] = one(json!({"strictSingleSelect": yes(single)}));
        }
        let mut what = format!("changed {id}");
        if ["category", "values", "series"].iter().any(|k| !x[*k].is_null()) {
            let kind = kind_of(v["visual"]["visualType"].as_str().unwrap_or("")).with_context(|| format!("the fields of {id} cannot be changed here"))?;
            let mut now = asked(&v, &kind);
            // An empty text takes a field away; a missing one leaves it.
            let word = |k: &str, old: Option<String>| x[k].as_str().map_or(old, |s| Some(s.trim().to_string()).filter(|s| !s.is_empty()));
            now.category = word("category", now.category);
            now.series = word("series", now.series);
            let values = crate::tools::strings(&x["values"]);
            if !values.is_empty() {
                now.values = values;
            }
            let query = bind(p, &kind, &now)?;
            if let Some(o) = v["visual"]["objects"].as_object_mut().filter(|_| kind.0 == "table") {
                let new = dress(&look_of(p, None)?, "table", true, false, &query, size.0, 10.0, false);
                for k in ["columnWidth", "columnFormatting"] {
                    o.insert(k.into(), new[k].clone());
                }
                let mut g = o.get("grid").and_then(|g| g.pointer("/0/properties")).cloned().unwrap_or(json!({}));
                for k in ["imageHeight", "imageWidth"] {
                    g[k] = new["grid"][0]["properties"][k].clone();
                }
                o.insert("grid".into(), one(g));
            }
            v["visual"]["query"] = query;
            what = format!("changed {id}, which now shows {}{}", plain_title(&now), if x["title"].is_null() { ", so check its title" } else { "" });
        }
        c.put(d.join(f), pretty(&v));
        said.push(what);
    }
    c.commit()?;
    Ok(format!("{}.", crate::data::cap(&said.join("; "))))
}

/// An element while it is being lined up: its edges left, top, right and bottom.
struct Block {
    file: String,
    e: [f64; 4],
    /// A chart, a table, a number or a filter, as opposed to words, lines and backgrounds.
    content: bool,
}

/// The value most of them share, if at least three do.
fn usual(v: impl Iterator<Item = f64>) -> Option<f64> {
    let mut n: HashMap<i64, usize> = HashMap::new();
    v.for_each(|x| *n.entry(x.round() as i64).or_default() += 1);
    n.into_iter().filter(|x| x.1 >= 3).max_by_key(|x| (x.1, -x.0)).map(|x| x.0 as f64)
}

/// Puts edges that almost line up onto one line, brings back what sticks out into the margin, and evens
/// out a gap that is not like the others. `page` is the width and height.
fn line_up(all: &mut [Block], page: (f64, f64)) {
    for (lo, hi, size) in [(0, 2, page.0), (1, 3, page.1)] {
        // Backgrounds and banners that span the page follow the page, not its content.
        let mut on: Vec<&mut Block> = all.iter_mut().filter(|b| b.e[hi] - b.e[lo] > 8.0 && b.e[hi] - b.e[lo] < size * 0.96).collect();

        // Edges within a few pixels of each other were meant to be the same.
        let mut edges: Vec<f64> = on.iter().flat_map(|b| [b.e[lo], b.e[hi]]).collect();
        edges.sort_by(f64::total_cmp);
        let mut lines: Vec<Vec<f64>> = vec![];
        for e in edges {
            match lines.last_mut() {
                Some(l) if e - l[0] <= 6.0 => l.push(e),
                _ => lines.push(vec![e]),
            }
        }
        let snap = |e: f64| lines.iter().find(|l| e >= l[0] && e <= l[l.len() - 1]).map(|l| l[l.len() / 2].round()).unwrap_or(e);
        for b in on.iter_mut() {
            let (a, z) = (snap(b.e[lo]), snap(b.e[hi]));
            if z - a > 4.0 {
                (b.e[lo], b.e[hi]) = (a, z);
            }
        }

        // The margins are where most of the content begins and ends.
        let first = usual(on.iter().filter(|b| b.content).map(|b| b.e[lo]).filter(|x| *x < size * 0.2));
        let last = usual(on.iter().filter(|b| b.content).map(|b| b.e[hi]).filter(|x| *x > size * 0.8));
        for b in on.iter_mut().filter(|b| b.content) {
            if let Some(m) = first.filter(|m| b.e[lo] < *m && m - b.e[lo] <= 20.0) {
                b.e[lo] = m;
            }
            if let Some(m) = last.filter(|m| b.e[hi] > *m && b.e[hi] - m <= 20.0) {
                b.e[hi] = m;
            }
        }
    }

    // In a row, one gap that differs a little from all the others was a slip of the hand.
    let left = |all: &[Block], i: usize| -> Option<f64> {
        let me = &all[i].e;
        let beside = |o: &[f64; 4]| o[3].min(me[3]) - o[1].max(me[1]) > 0.5 * (o[3] - o[1]).min(me[3] - me[1]) && o[2] <= me[0] + 1.0;
        all.iter().enumerate().filter(|(j, b)| *j != i && b.content && beside(&b.e)).map(|(_, b)| b.e[2]).max_by(f64::total_cmp)
    };
    let content: Vec<usize> = (0..all.len()).filter(|&i| all[i].content).collect();
    let gaps: Vec<f64> = content.iter().filter_map(|&i| left(all, i).map(|x| all[i].e[0] - x)).collect();
    let Some(gap) = usual(gaps.iter().copied()) else { return };
    for &i in &content {
        let Some(x) = left(all, i) else { continue };
        let alone = !content.iter().any(|&j| j != i && (all[j].e[0] - all[i].e[0]).abs() < 1.0);
        let mine = all[i].e[0] - x;
        let once = gaps.iter().filter(|g| (*g - mine).abs() < 1.0).count() < 2;
        if alone && once && (3.0..=16.0).contains(&(mine - gap).abs()) {
            all[i].e[0] = x + gap;
        }
    }
}

/// Lines up the elements of every page.
pub fn tidy(p: &Project) -> Result<String> {
    let d = dir(p)?;
    let mut c = Change::new(&p.root, "tidied the layout");
    let mut moved = 0;
    for (folder, page) in p.report.files.iter().filter(|f| f.0.ends_with("/page.json")).map(|f| (f.0.trim_end_matches("page.json").to_string(), &f.1)) {
        // What is inside a group is placed within the group, and stays there.
        let files: Vec<&(String, Value)> = p.report.files.iter().filter(|f| f.0.starts_with(&folder) && f.0.ends_with("visual.json") && f.1.get("parentGroupName").is_none() && f.1.get("visualGroup").is_none()).collect();
        let mut all: Vec<Block> = files
            .iter()
            .map(|(f, v)| {
                let g = |k: &str| v["position"][k].as_f64().unwrap_or(0.0);
                let kind = v["visual"]["visualType"].as_str().unwrap_or("");
                Block { file: f.clone(), e: [g("x"), g("y"), g("x") + g("width"), g("y") + g("height")], content: is_data(kind) || is_number(kind) || kind == "slicer" }
            })
            .collect();
        line_up(&mut all, (page["width"].as_f64().unwrap_or(1280.0), page["height"].as_f64().unwrap_or(720.0)));
        for (b, (_, was)) in all.iter().zip(files) {
            let now = [("x", b.e[0]), ("y", b.e[1]), ("width", b.e[2] - b.e[0]), ("height", b.e[3] - b.e[1])];
            if now.iter().any(|(k, v)| (v - was["position"][*k].as_f64().unwrap_or(0.0)).abs() > 0.4) {
                let mut x = was.clone();
                now.iter().for_each(|(k, v)| x["position"][*k] = json!((v * 10.0).round() / 10.0));
                moved += 1;
                c.put(d.join(&b.file), pretty(&x));
            }
        }
    }
    c.commit()?;
    Ok(if moved == 0 { "Everything lines up already.".into() } else { format!("Lined up {}.", some(moved, "element")) })
}

/// Reading order: rows from the top, each from the left.
fn in_order(p: &Page) -> Vec<&Item> {
    let mut v: Vec<&Item> = p.items.iter().collect();
    v.sort_by(|a, b| ((a.y / 24.0).floor(), a.x).partial_cmp(&((b.y / 24.0).floor(), b.x)).unwrap_or(std::cmp::Ordering::Equal));
    v
}

/// Stacks each page for the phone app: numbers in pairs, then charts, then tables.
pub fn phone_layout(p: &Project) -> Result<String> {
    const WIDE: f64 = 323.0;
    let d = dir(p)?;
    let mut c = Change::new(&p.root, "made phone layouts");
    let mut n = 0;
    for g in &pages(&p.report) {
        // Several figures in one visual need the whole width.
        let figures = |i: &Item| p.report.files.iter().find(|f| f.0 == format!("{}visuals/{}/visual.json", g.folder, i.id)).and_then(|f| f.1.pointer("/visual/query/queryState/Data/projections")?.as_array()).map_or(1, Vec::len);
        let (mut y, mut z) = (8.0, 1000);
        let mut half: Option<f64> = None;
        let words = |i: &&Item| i.kind == "textbox" || (i.kind == "shape" && i.fill.is_none());
        let show: Vec<&Item> = in_order(g).into_iter().filter(|i| is_data(&i.kind) || i.kind == "slicer" || (i.kind == "image" && i.w > 120.0) || (words(i) && i.h < 160.0 && !i.id.starts_with("tab-") && !i.id.starts_with("about-"))).collect();
        for i in show {
            let (w, h) = match i.kind.as_str() {
                k if is_number(k) && figures(i) > 1 => (WIDE, 84.0),
                k if is_number(k) => ((WIDE - 8.0) / 2.0, 84.0),
                "slicer" => (WIDE, 56.0),
                "tableEx" | "pivotTable" => (WIDE, 280.0),
                "textbox" | "shape" => (WIDE, (i.h * (i.w / WIDE).max(1.0)).clamp(18.0, 110.0)),
                "image" => (WIDE, (i.h * WIDE / i.w).clamp(60.0, 240.0)),
                _ => (WIDE, 210.0),
            };
            let x = match half.take() {
                Some(row) if w < WIDE => {
                    y = row;
                    WIDE - w
                }
                other => {
                    if other.is_some() {
                        y += 92.0;
                    }
                    if w < WIDE {
                        half = Some(y);
                    }
                    0.0
                }
            };
            let pos = json!({"x": x, "y": y, "z": z, "width": w, "height": h, "tabOrder": z});
            c.put(d.join(format!("{}visuals/{}/mobile.json", g.folder, i.id)), pretty(&json!({"$schema": "https://developer.microsoft.com/json-schemas/fabric/item/report/definition/visualContainerMobileState/2.3.0/schema.json", "position": pos})));
            if half.is_none() {
                y += h + if words(&i) { 0.0 } else { 8.0 };
            }
            z += 10;
            n += 1;
        }
    }
    c.commit()?;
    Ok(format!("Placed {} on the phone layouts. See them in Power BI Desktop under View, Mobile layout.", some(n, "element")))
}

/// What would stop some people from using the report. With `fix`, adds missing descriptions and puts the tab key in reading order.
pub fn accessibility(p: &Project, fix: bool) -> Result<String> {
    let d = dir(p)?;
    let uses = p.uses();
    let mut c = Change::new(&p.root, "made the report more accessible");
    let mut o = vec![];
    let (mut silent, mut jumbled) = (0, 0);
    for g in pages(&p.report) {
        o.extend(crate::critic::faint(&g).into_iter().map(|f| format!("page \"{}\": {f}", g.name)));
        for (k, i) in in_order(&g).into_iter().enumerate() {
            let Some((f, v)) = p.report.files.iter().find(|f| f.0 == format!("{}visuals/{}/visual.json", g.folder, i.id)) else { continue };
            let mut v2 = v.clone();
            let has = v.pointer("/visual/visualContainerObjects/general/0/properties/altText").is_some();
            if !has && (is_data(&i.kind) || i.kind == "image") {
                silent += 1;
                let what: Vec<String> = uses.iter().filter(|u| u.visual == i.id && u.page == g.name).map(|u| u.field.clone()).collect();
                let name = CHARTS.iter().find(|c| c.1 == i.kind).map(|c| c.0.replace('_', " ")).unwrap_or(i.kind.clone());
                let mut props = v.pointer("/visual/visualContainerObjects/general/0/properties").cloned().unwrap_or(json!({}));
                props["altText"] = text(&format!("{}{}: {}", crate::data::cap(&name), i.title.as_ref().filter(|t| !t.is_empty()).map(|t| format!(", {t}")).unwrap_or_default(), what.join(", ")));
                v2["visual"]["visualContainerObjects"]["general"] = one(props);
            }
            let want = (k as i64 + 1) * 100;
            if v["position"]["tabOrder"].as_i64() != Some(want) {
                jumbled += 1;
                v2["position"]["tabOrder"] = json!(want);
            }
            if fix && v2 != *v {
                c.put(d.join(f), pretty(&v2));
            }
        }
    }
    if silent > 0 {
        o.push(format!("{} {} no description for screen readers{}", some(silent, "chart"), if silent == 1 { "has" } else { "have" }, if fix { "; one was added to each" } else { "" }));
    }
    if fix {
        c.commit()?;
        if jumbled > 0 {
            o.push("the tab key now follows the reading order".into());
        }
    }
    Ok(if o.is_empty() { "No barriers were found.".into() } else { format!("- {}{}", o.join("\n- "), if fix || silent == 0 { "" } else { "\nCall this again with fix = true to add the descriptions and set the tab order." }) })
}

// ---- restyling ----------------------------------------------------------------------------------

struct Brush<'a> {
    d: &'a Direction,
    /// The strong colours of this visual, in order. Empty when it shows a single series, which takes the accent.
    strong: Vec<String>,
}

impl Brush<'_> {
    fn data(&self, hex: &str) -> String {
        let k = &self.d.base;
        let c = lab(hex);
        if c.chroma() < 0.035 {
            return if c.l > 0.9 { k.bg.clone() } else { pale(&k.bg, &k.accent, 0.5) };
        }
        match self.strong.iter().position(|s| s == hex) {
            Some(0) | None => k.accent.clone(),
            Some(i) => self.d.data[i.min(self.d.data.len() - 1)].clone(),
        }
    }

    /// The new colour for an old one, from the part of the visual it paints.
    fn repaint(&self, object: &str, key: &str, hex: &str) -> String {
        let k = &self.d.base;
        let low = key.to_lowercase();
        if low.contains("font") || low == "labelcolor" || low == "titlecolor" || (low == "color" && ["labels", "categoryLabels", "title"].contains(&object)) {
            let minor = ["categoryAxis", "valueAxis", "legend", "subTitle", "header", "categoryLabels"].contains(&object);
            return if minor { k.soft.clone() } else { k.ink.clone() };
        }
        if low.contains("grid") || low.contains("outline") || object == "border" || low.contains("line") && object != "lineStyles" {
            return k.line.clone();
        }
        if low.contains("back") || object == "background" {
            return k.bg.clone();
        }
        self.data(hex)
    }

    fn walk(&self, v: &mut Value, object: &str, key: &str) {
        match v {
            Value::Array(a) => a.iter_mut().for_each(|x| self.walk(x, object, key)),
            Value::Object(o) => {
                for (k, x) in o.iter_mut() {
                    if k == "Value" {
                        let Some(s) = x.as_str().map(String::from) else { continue };
                        let bare = s.trim_matches('\'');
                        if bare.len() == 7 && bare.starts_with('#') {
                            *x = json!(format!("'{}'", self.repaint(object, key, &bare.to_uppercase())));
                        } else if key == "fontFamily" {
                            *x = json!(format!("'{}'", if object == "title" { &self.d.display } else { &self.d.text }));
                        }
                    } else {
                        let inner = ["solid", "color", "expr", "Literal", "properties", "selector"].contains(&k.as_str()) && !(k == "color" && key.is_empty());
                        let key = if inner { key.to_string() } else { k.clone() };
                        self.walk(x, object, &key);
                    }
                }
            }
            _ => {}
        }
    }
}

/// The strong colours in a piece of formatting, each once, in order.
fn colors(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => {
            let s = s.trim_matches('\'').to_uppercase();
            if s.len() == 7 && s.starts_with('#') && lab(&s).chroma() >= 0.035 && !out.contains(&s) {
                out.push(s);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| colors(x, out)),
        Value::Object(o) => o.values().for_each(|x| colors(x, out)),
        _ => {}
    }
}

/// Makes a design the theme of the report, in place of the one it had. `r` is its report.json.
pub fn set_theme(c: &mut Change, p: &Project, mut r: Value, d: &Direction) {
    let Some(folder) = &p.report_dir else { return };
    let at = r.pointer("/themeCollection/baseTheme/reportVersionAtImport").cloned().unwrap_or(json!({"visual": "1.8.95", "report": "2.0.95", "page": "1.3.95"}));
    r["themeCollection"]["customTheme"] = json!({"name": "tastemaker.json", "reportVersionAtImport": at, "type": "RegisteredResources"});
    let entry = json!({"name": "tastemaker.json", "path": "tastemaker.json", "type": "CustomTheme"});
    if !r["resourcePackages"].is_array() {
        r["resourcePackages"] = json!([]);
    }
    if let Some(a) = r["resourcePackages"].as_array_mut() {
        for old in a.iter().flat_map(|x| x["items"].as_array().cloned().unwrap_or_default()).filter(|y| y["type"] == "CustomTheme") {
            let f = folder.join("StaticResources/RegisteredResources").join(old["path"].as_str().unwrap_or(""));
            if f.is_file() && old["path"] != "tastemaker.json" {
                c.remove(f);
            }
        }
        match a.iter_mut().find(|x| x["name"] == "RegisteredResources") {
            Some(x) => {
                if let Some(i) = x["items"].as_array_mut() {
                    i.retain(|y| y["type"] != "CustomTheme");
                    i.push(entry);
                }
            }
            None => a.push(json!({"name": "RegisteredResources", "type": "RegisteredResources", "items": [entry]})),
        }
    }
    c.put(folder.join("definition/report.json"), pretty(&r));
    c.put(folder.join("StaticResources/RegisteredResources/tastemaker.json"), pretty(&crate::compose::theme(d)));
}

/// Gives a finished report a professional look without rebuilding it: same pages, same visuals, same
/// numbers; new colours, typefaces, titles and surfaces.
pub fn restyle(p: &Project, d: &Direction, simplify: bool) -> Result<String> {
    let folder = dir(p)?;
    let all = pages(&p.report);
    let (k, page_bg) = (&d.base, d.field.bg.clone());
    let mut c = Change::new(&p.root, &format!("restyled the report as {}", d.name));
    let mut changed_type = 0;
    let off = || one(json!({"show": yes(false)}));
    for (f, v) in &p.report.files {
        if f.ends_with("/page.json") {
            let mut v = v.clone();
            let fill = one(json!({"color": paint(&page_bg), "transparency": num(0.0)}));
            v["objects"]["background"] = fill.clone();
            v["objects"]["outspace"] = fill;
            c.put(folder.join(f), pretty(&v));
        }
        if !f.ends_with("visual.json") || v.get("visual").is_none() {
            continue;
        }
        let mut v = v.clone();
        let kind = v["visual"]["visualType"].as_str().unwrap_or("").to_string();
        let size = (v["position"]["width"].as_f64().unwrap_or(0.0), v["position"]["height"].as_f64().unwrap_or(0.0));
        let state = v.pointer("/visual/query/queryState").cloned().unwrap_or(Value::Null);
        let many = ["Series", "Y2", "Details", "Breakdown"].iter().any(|r| state.get(*r).is_some()) || ["Y", "Values"].iter().any(|r| state[*r]["projections"].as_array().is_some_and(|a| a.len() > 1));
        let mut strong = vec![];
        if many {
            colors(v.pointer("/visual/objects/dataPoint").unwrap_or(&Value::Null), &mut strong);
        }
        let b = Brush { d, strong };
        if let Some(o) = v["visual"]["objects"].as_object_mut() {
            for (name, x) in o.iter_mut() {
                b.walk(x, name, "");
            }
        }
        match kind.as_str() {
            // Banners and sidebars dissolve into the page; thin bars of colour become hairlines.
            "shape" | "basicShape" => {
                // A stripe along the top edge was part of the banner.
                let stripe = v["position"]["y"].as_f64().unwrap_or(0.0) < 12.0 && size.0 > 900.0;
                let thin = size.0.min(size.1) <= 8.0 && !stripe;
                if let Some(e) = v.pointer_mut("/visual/objects/fill").and_then(Value::as_array_mut) {
                    for x in e.iter_mut().filter(|x| x["properties"].get("fillColor").is_some()) {
                        x["properties"]["fillColor"] = paint(if thin { &k.line } else { &page_bg });
                    }
                }
                v["visual"]["objects"]["outline"] = off();
            }
            "textbox" => {
                let runs = v.pointer_mut("/visual/objects/general/0/properties/paragraphs").and_then(Value::as_array_mut);
                for r in runs.into_iter().flatten().filter_map(|x| x["textRuns"].as_array_mut()).flatten() {
                    let pt: f64 = r["textStyle"]["fontSize"].as_str().and_then(|s| s.trim_end_matches("pt").parse().ok()).unwrap_or(10.0);
                    r["textStyle"]["color"] = json!(if pt >= 12.0 { &d.field.ink } else { &d.field.soft });
                    r["textStyle"]["fontFamily"] = json!(if pt >= 14.0 { &d.display } else { &d.text });
                }
                for key in ["background", "border", "dropShadow"] {
                    v["visual"]["visualContainerObjects"][key] = off();
                }
            }
            k2 => {
                let frame = &mut v["visual"]["visualContainerObjects"];
                if !frame.is_object() {
                    *frame = json!({});
                }
                if let Some(o) = frame.as_object_mut() {
                    for (name, x) in o.iter_mut() {
                        b.walk(x, name, "");
                    }
                }
                let slicer = k2.to_lowercase().contains("slicer");
                frame["background"] = if slicer { off() } else { one(json!({"show": yes(true), "color": paint(&k.bg), "transparency": num(0.0)})) };
                frame["border"] = off();
                frame["dropShadow"] = off();
                if !slicer {
                    let mut t = frame.pointer("/title/0/properties").cloned().unwrap_or(json!({}));
                    for (key, x) in [("fontFamily", pbir::font(&d.display)), ("fontSize", num(if is_number(k2) { 10.0 } else { 12.0 })), ("fontColor", paint(if is_number(k2) { &k.soft } else { &k.ink })), ("bold", yes(!is_number(k2) && !d.display.contains("Semibold")))] {
                        t[key] = x;
                    }
                    frame["title"] = one(t);
                }
                if k2 == "tableEx" && v.pointer("/visual/objects/columnWidth").is_none() {
                    // Let the table fill its panel: names get more room than numbers.
                    let refs: Vec<(String, bool)> = state["Values"]["projections"].as_array().into_iter().flatten().map(|p| (p["queryRef"].as_str().unwrap_or("").to_string(), p.pointer("/field/Column").is_some())).collect();
                    let parts: f64 = refs.iter().map(|r| if r.1 { 1.5 } else { 1.0 }).sum();
                    let one_part = (size.0 - 30.0) / parts.max(1.0);
                    v["visual"]["objects"]["columnWidth"] = refs.iter().map(|(q, name)| json!({"properties": {"value": num((one_part * if *name { 1.5 } else { 1.0 }).floor())}, "selector": {"metadata": q}})).collect();
                    let mut h = v.pointer("/visual/objects/columnHeaders/0/properties").cloned().unwrap_or(json!({}));
                    h["autoSizeColumnWidth"] = yes(false);
                    v["visual"]["objects"]["columnHeaders"] = one(h);
                }
                if simplify && ["donutChart", "pieChart"].contains(&k2) {
                    // The same fields in the same places, drawn so that they can be compared.
                    v["visual"]["visualType"] = json!("clusteredBarChart");
                    v["visual"]["objects"] = json!({"legend": off(), "valueAxis": one(json!({"show": yes(false), "gridlineShow": yes(false)})), "categoryAxis": one(json!({"showAxisTitle": yes(false), "labelColor": paint(&k.ink), "fontFamily": pbir::font(&d.text)})), "labels": one(json!({"show": yes(true), "color": paint(&k.ink), "fontFamily": pbir::font(&d.text), "labelDisplayUnits": num(1.0)})), "dataPoint": one(json!({"fill": paint(&k.accent)}))});
                    changed_type += 1;
                }
            }
        }
        c.put(folder.join(f), pretty(&v));
    }
    let mut r = p.report.files.iter().find(|f| f.0 == "definition/report.json").map(|f| f.1.clone()).context("report.json is missing")?;
    r["objects"]["outspacePane"] = one(json!({"expanded": yes(false), "visible": yes(false)}));
    set_theme(&mut c, p, r, d);
    let n = c.len();
    c.commit()?;
    Ok(format!(
        "Restyled {} page{} as \"{}\" ({n} files).{} Every field, filter and number is as it was. undo_change takes it back.",
        all.len(),
        if all.len() == 1 { "" } else { "s" },
        d.name,
        if changed_type > 0 { format!(" {changed_type} pie or donut chart{} became bars.", if changed_type == 1 { "" } else { "s" }) } else { String::new() }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose::page::{add, Wish};
    use crate::project::{tests::sample, undo};

    #[test]
    fn a_page_is_designed_on_any_model() {
        let root = sample("design");
        let open = || Project::open(&root).unwrap();
        let chart = |kind: &str, by: &str| NewVisual { kind: kind.into(), category: Some(by.into()), values: vec!["Total Sales".into()], ..Default::default() };
        for n in 0..=5 {
            let charts = ["bar", "column", "table", "line", "matrix"].iter().take(n).map(|k| chart(k, "Customer[Region]")).collect();
            add(&open(), &Wish { name: format!("Page {n}"), subtitle: "Sales by region".into(), figures: vec!["Total Sales".into(), "Share".into()], charts, filters: vec!["Customer[Region]".into()] }, Some("#0B5CAB")).unwrap();
        }
        let p = open();
        assert_eq!(p.broken(), Vec::<String>::new());
        for g in pages(&p.report).iter().skip(1) {
            let show: Vec<&Item> = g.items.iter().filter(|i| is_data(&i.kind) || i.kind == "slicer").collect();
            assert!(show.iter().all(|i| i.x >= 0.0 && i.x + i.w <= g.w + 1.0 && i.y + i.h <= g.h + 1.0 && i.h >= 40.0), "{}", g.name);
            assert!(g.items.iter().all(|i| p.report.files.iter().filter(|f| f.0.ends_with(&format!("/visuals/{}/visual.json", i.id)) && is_data(&i.kind)).count() <= 1), "a name is used twice");
            for (k, a) in show.iter().enumerate() {
                assert!(show[k + 1..].iter().all(|b| a.x + a.w <= b.x + 1.0 || b.x + b.w <= a.x + 1.0 || a.y + a.h <= b.y + 1.0 || b.y + b.h <= a.y + 1.0), "{}: {} is covered", g.name, a.id);
            }
        }
        let wrong = add(&open(), &Wish { name: "X".into(), figures: vec!["No such measure".into()], ..Default::default() }, None);
        assert!(wrong.unwrap_err().to_string().contains("No such measure"));
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn pages_and_visuals_come_and_go() {
        let root = sample("edit");
        let open = || Project::open(&root).unwrap();
        let page = |w: Wish| add(&open(), &w, None);
        page(Wish { name: "Detail".into(), ..Default::default() }).unwrap();
        assert!(page(Wish { name: "detail".into(), ..Default::default() }).is_err());
        let v = NewVisual { kind: "column".into(), category: Some("Customer[Region]".into()), values: vec!["Total Sales".into(), "Sales[Amount]".into()], ..Default::default() };
        add_visual(&open(), Some("Detail"), &v).unwrap();
        add_visual(&open(), Some("Overview"), &v).unwrap();
        assert!(add_visual(&open(), None, &v).unwrap_err().to_string().contains("which page"));
        let p = open();
        assert_eq!(p.broken(), Vec::<String>::new());
        let g = &pages(&p.report)[0];
        let (a, b) = (&g.items[0], &g.items[1]);
        assert!(a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y, "the new visual covers the old one");
        change_visuals(&p, &[json!({"visual": "v1", "x": 14, "title": "Sales by area", "type": "stacked_column"})]).unwrap();
        let said = change_visuals(&open(), &[json!({"visual": "v1", "values": ["Share"], "category": "Customer[Phone]"})]).unwrap();
        assert!(said.contains("Share by phone") && open().uses().iter().any(|u| u.field == "Phone"), "{said}");
        undo(&root, false).unwrap();
        assert!(change_visuals(&open(), &[json!({"visual": "v1", "type": "table"})]).is_err());
        assert!(tidy(&open()).is_ok() && phone_layout(&open()).unwrap().contains("Placed"));
        assert!(accessibility(&open(), false).unwrap().contains("1 chart has no description"));
        accessibility(&open(), true).unwrap();
        assert_eq!(accessibility(&open(), false).unwrap(), "No barriers were found.");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_panel_that_slipped_is_put_back() {
        // A page as people make them: a banner, filters in it, five numbers, three charts, and a last row in
        // which the table was nudged twelve pixels into the margin.
        let boxes: [(f64, f64, f64, f64, bool); 14] = [
            (0.0, 0.0, 1280.0, 64.0, false),
            (618.0, 8.0, 206.0, 48.0, true),
            (838.0, 8.0, 206.0, 48.0, true),
            (1058.0, 8.0, 206.0, 48.0, true),
            (16.0, 76.0, 240.0, 96.0, true),
            (268.0, 76.0, 240.0, 96.0, true),
            (520.0, 76.0, 240.0, 96.0, true),
            (772.0, 76.0, 240.0, 96.0, true),
            (1024.0, 76.0, 240.0, 96.0, true),
            (16.0, 184.0, 416.0, 252.0, true),
            (444.0, 184.0, 472.0, 252.0, true),
            (928.0, 184.0, 336.0, 252.0, true),
            (16.0, 448.0, 516.0, 258.0, true),
            (556.0, 447.0, 720.0, 258.0, true),
        ];
        let make = || -> Vec<Block> { boxes.iter().map(|b| Block { file: String::new(), e: [b.0, b.1, b.0 + b.2, b.1 + b.3], content: b.4 }).collect() };
        let mut all = make();
        line_up(&mut all, (1280.0, 720.0));
        assert_eq!(all[13].e, [544.0, 448.0, 1264.0, 706.0], "in line with the column above and the row it is in");
        for (b, was) in all.iter().zip(make()).take(13) {
            assert_eq!(b.e, was.e, "what was right stays where it is");
        }
        let once: Vec<[f64; 4]> = all.iter().map(|b| b.e).collect();
        line_up(&mut all, (1280.0, 720.0));
        assert_eq!(once, all.iter().map(|b| b.e).collect::<Vec<_>>(), "doing it twice changes nothing more");
    }

    #[test]
    fn a_new_look_changes_no_meaning() {
        let root = sample("restyle");
        std::fs::write(root.join("Shop.Report/definition/report.json"), "{}").unwrap();
        let before = Project::open(&root).unwrap();
        restyle(&before, &crate::style::make("executive", "retail", 4), true).unwrap();
        let after = Project::open(&root).unwrap();
        assert_eq!(before.uses(), after.uses());
        assert!(crate::critic::judge(&pages(&after.report)[0]).score <= 15.0);
        undo(&root, false).unwrap();
        assert_eq!(Project::open(&root).unwrap().report.files, before.report.files);
        std::fs::remove_dir_all(root).ok();
    }
}
