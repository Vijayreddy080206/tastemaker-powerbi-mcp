//! Pages for models that exist already: the same quiet look as a report built from a file, on any tables
//! and measures.
use super::pro::{gaps, masthead, surface, Rooms};
use super::*;
use crate::edit::{bind, kind_of, NewVisual};
use crate::memory::pages;
use crate::project::{Change, Project};
use anyhow::Context;

/// What a new page should hold.
#[derive(Default)]
pub struct Wish {
    pub name: String,
    pub subtitle: String,
    pub figures: Vec<String>,
    pub charts: Vec<NewVisual>,
    pub filters: Vec<String>,
}

/// A design that fits in with a report as it is: its colour, its typefaces, its paper.
pub fn look_of(p: &Project, accent: Option<&str>) -> Result<Direction> {
    let first = pages(&p.report).into_iter().next().context("the report has no page")?;
    let file = |name: &str| p.report.files.iter().find(|f| f.0 == name).map(|f| &f.1);
    let named = file("definition/report.json").and_then(|r| r.pointer("/themeCollection/customTheme/name")).and_then(Value::as_str).unwrap_or("");
    let theme = p.report.files.iter().find(|f| !named.is_empty() && f.0.contains("RegisteredResources") && f.0.ends_with(named)).map(|f| &f.1);
    let words = p.model.iter().flat_map(|m| m.columns().map(|c| c.1.name.clone()).collect::<Vec<_>>()).chain([p.name.clone()]).collect::<Vec<_>>().join(" ");
    let about = crate::style::domain_of(&words);
    let white = first.bg.eq_ignore_ascii_case("#FFFFFF");
    let mut d = (0..4000).map(|i| crate::style::make("executive", about, crate::style::hash(&p.name) % 4096 + i)).find(|d| d.cards() != white).context("no design was found")?;
    d.field.bg = first.bg.clone();
    (d.width, d.height) = (first.w, first.h);
    let face = |class: &str| {
        let f = theme?.pointer(&format!("/textClasses/{class}/fontFace"))?.as_str()?.split(',').next()?.trim().trim_matches(['\'', '"']).to_string();
        let f = if f.starts_with("wf_standard") { "DIN".to_string() } else { f };
        crate::face::known(&f).then_some(f)
    };
    d.display = face("title").unwrap_or(d.display);
    d.text = face("label").unwrap_or(d.text);
    d.figures = face("callout").unwrap_or(d.figures);
    let own = theme.and_then(|t| t["tableAccent"].as_str().or(t.pointer("/dataColors/0").and_then(Value::as_str)));
    let color = accent.or(own).map(String::from).unwrap_or(d.base.accent.clone());
    d = d.branded(&color)?;
    if contrast("#FFFFFF", &first.bg) > 3.0 {
        // A dark page: white panels, light words.
        (d.field.ink, d.field.soft, d.field.line) = ("#FFFFFF".into(), mix(&first.bg, "#FFFFFF", 0.8), mix(&first.bg, "#FFFFFF", 0.25));
    }
    Ok(d)
}

fn off() -> Value {
    one(json!({"show": yes(false)}))
}

/// The settings that make a chart look like the rest. `many` says whether it shows several series, `time`
/// whether it is grouped by dates.
#[allow(clippy::too_many_arguments)]
pub fn dress(d: &Direction, kind: &str, many: bool, main: bool, query: &Value, w: f64, size: f64, time: bool) -> Value {
    let k = &d.base;
    let font = |color: &str| json!({"fontFamily": typeface(&d.text), "fontSize": num(size), "labelColor": paint(color)});
    let with = |mut base: Value, more: &[(&str, Value)]| {
        more.iter().for_each(|(key, v)| base[*key] = v.clone());
        base
    };
    // Auto units turn 157,000 into 0.16M. The figure itself is clearer.
    let exact = ("labelDisplayUnits", num(1.0));
    let mut names = with(font(&k.ink), &[("show", yes(true)), ("showAxisTitle", yes(false)), ("gridlineShow", yes(false)), ("innerPadding", num(32.0)), ("maxMarginFactor", num(42.0))]);
    if !time && kind != "scatter" {
        names["axisType"] = text("Categorical");
    }
    let scale = with(font(&k.soft), &[exact, ("show", yes(true)), ("showAxisTitle", yes(false)), ("gridlineShow", yes(true)), ("gridlineColor", paint(&k.line))]);
    let legend = one(with(font(&k.soft), &[("show", yes(many)), ("showTitle", yes(false)), ("position", text("Top"))]));
    let labels = one(json!({"show": yes(true), "fontFamily": typeface(&d.text), "fontSize": num(size), "color": paint(&k.ink), "labelDisplayUnits": num(1.0)}));
    let hidden = one(json!({"show": yes(false), "gridlineShow": yes(false), "showAxisTitle": yes(false), "start": num(0.0)}));
    let mut o = match kind {
        "bar" | "column" | "waterfall" | "funnel" | "combo" => json!({"categoryAxis": one(names), "valueAxis": hidden, "labels": labels, "legend": legend}),
        "stacked_bar" | "stacked_column" => json!({"categoryAxis": one(names), "valueAxis": if many { one(scale) } else { hidden }, "labels": if many { off() } else { labels }, "legend": legend}),
        "bar_100" => json!({"categoryAxis": one(names), "valueAxis": hidden, "labels": one(json!({"show": yes(true), "fontFamily": typeface(&d.text), "fontSize": num(size), "labelPrecision": num(0.0)})), "legend": legend}),
        "line" | "area" => json!({"categoryAxis": one(names), "valueAxis": one(scale), "labels": off(), "legend": legend, "lineStyles": one(json!({"strokeWidth": num(3.0), "showMarker": yes(false)}))}),
        "scatter" => {
            // Here the axes are the message, so they are named.
            let title = [("showAxisTitle", yes(true)), ("titleFontFamily", typeface(&d.text)), ("titleFontSize", num(size)), ("titleColor", paint(&k.ink)), ("titleBold", yes(false))];
            let names = with(with(names, &[("gridlineShow", yes(true)), ("gridlineColor", paint(&k.line))]), &title);
            json!({"categoryAxis": one(names), "valueAxis": one(with(scale, &title)), "legend": legend})
        }
        "treemap" | "donut" => json!({"legend": off(), "labels": one(json!({"show": yes(true), "fontFamily": typeface(&d.text), "fontSize": num(size)}))}),
        "table" | "matrix" => {
            let mut o = grid(d, k, size);
            let line = json!({"fontFamily": typeface(&d.text), "fontSize": num(size), "fontColor": paint(&k.ink), "backColor": paint(&k.bg), "bold": yes(true)});
            if kind == "matrix" {
                o["rowTotal"] = one(line.clone());
                o["columnTotal"] = one(line);
                return o;
            }
            // Names get more room than numbers, and together they fill the space.
            let refs: Vec<(String, bool)> = query["queryState"]["Values"]["projections"].as_array().into_iter().flatten().map(|p| (p["queryRef"].as_str().unwrap_or("").to_string(), p.pointer("/field/Column").is_some())).collect();
            let part = |name: bool| if name { 1.5 } else { 1.0 };
            let each = (w - 20.0) / refs.iter().map(|r| part(r.1)).sum::<f64>().max(1.0);
            o["columnWidth"] = refs.iter().map(|(q, name)| json!({"properties": {"value": num((each * part(*name)).floor())}, "selector": {"metadata": q}})).collect();
            o["columnFormatting"] = refs.iter().filter(|r| !r.1).map(|(q, _)| json!({"properties": {"alignment": text("Right"), "styleHeader": yes(true), "fontColor": paint(&k.ink), "backColor": paint(&k.bg)}, "selector": {"metadata": q}})).collect();
            o["grid"][0]["properties"]["imageHeight"] = num(if query.to_string().contains(" trend\"") { 24.0 } else { 16.0 });
            o["grid"][0]["properties"]["imageWidth"] = num(130.0);
            o["total"] = one(with(line, &[("totals", yes(true))]));
            o
        }
        "slicer" => json!({
            "data": one(json!({"mode": text("Dropdown")})),
            "header": one(json!({"show": yes(true), "fontColor": paint(&d.field.soft), "textSize": num(9.0), "fontFamily": typeface(&d.text)})),
            "items": one(json!({"fontColor": paint(&k.ink), "background": paint(&k.bg), "textSize": num(10.0), "fontFamily": typeface(&d.text)})),
        }),
        "card" => {
            let n = query["queryState"]["Data"]["projections"].as_array().map_or(1, Vec::len).max(1) as f64;
            let each = |p: Value| json!([{"properties": p, "selector": {"id": "default"}}]);
            json!({
                "layout": one(json!({"style": text("Cards"), "columnCount": num(n), "maxTiles": num(n), "cellPadding": num(0.0)})),
                "value": each(json!({"show": yes(true), "fontFamily": typeface(&d.figures), "fontSize": num(22.0), "fontColor": paint(&k.ink), "horizontalAlignment": text("left"), "labelDisplayUnits": num(1.0)})),
                "label": each(json!({"show": yes(true), "position": text("aboveValue"), "fontFamily": typeface(&d.text), "fontSize": num(10.0), "fontColor": paint(&k.soft), "horizontalAlignment": text("left")})),
                "fillCustom": each(json!({"show": yes(false)})),
                "outline": each(json!({"show": yes(false)})),
                "padding": each(json!({"paddingIndividual": yes(true), "leftMargin": num(0.0), "rightMargin": num(8.0), "topMargin": num(0.0), "bottomMargin": num(0.0)})),
            })
        }
        _ => json!({}),
    };
    let values: Vec<&str> = query["queryState"]["Y"]["projections"].as_array().into_iter().flatten().filter_map(|p| p["queryRef"].as_str()).collect();
    if ["line", "area"].contains(&kind) && query["queryState"].get("Series").is_none() {
        // A line takes its colour from the measure it shows.
        o["dataPoint"] = values.iter().enumerate().map(|(i, m)| json!({"properties": {"fill": paint(&d.data[i % d.data.len()])}, "selector": {"metadata": m}})).collect();
    } else if many && query["queryState"].get("Series").is_none() && ["bar", "column", "stacked_bar", "stacked_column", "bar_100", "combo"].contains(&kind) {
        o["dataPoint"] = values.iter().enumerate().map(|(i, m)| json!({"properties": {"fill": paint(&d.data[i % d.data.len()])}, "selector": {"metadata": m}})).collect();
    } else if kind == "scatter" {
        o["dataPoint"] = json!([{"properties": {"fill": paint(&k.accent)}}, {"properties": {"fill": paint(&k.accent)}, "selector": pbir::each()}]);
        o["fillPoint"] = one(json!({"show": yes(true)}));
    } else if !many && ["bar", "column", "stacked_bar", "stacked_column", "funnel"].contains(&kind) {
        o["dataPoint"] = one(json!({"fill": paint(&if main { k.accent.clone() } else { pale(&k.bg, &k.accent, 0.6) })}));
    }
    o
}

/// The title of a chart as part of the chart, so that it can be reworded in Power BI.
pub fn titled(d: &Direction, title: &str, note: &str) -> Value {
    let k = &d.base;
    let mut frame = json!({});
    if !title.is_empty() {
        frame["title"] = one(json!({"show": yes(true), "text": text(title), "fontFamily": typeface(&d.display), "fontSize": num(12.0), "fontColor": paint(&k.ink), "bold": yes(!d.display.contains("Semibold")), "titleWrap": yes(true)}));
    }
    if !note.is_empty() {
        frame["subTitle"] = one(json!({"show": yes(true), "text": text(note), "fontFamily": typeface(&d.text), "fontSize": num(9.5), "fontColor": paint(&k.soft), "titleWrap": yes(true)}));
    }
    frame
}

/// "Total Sales by region", from the fields.
pub fn plain_title(v: &NewVisual) -> String {
    let short = |s: &String| crate::project::field_name(s).1;
    let what = v.values.iter().map(short).collect::<Vec<_>>().join(" and ");
    match &v.category {
        Some(c) if !what.is_empty() => format!("{what} by {}", crate::data::plain(&short(c))),
        Some(c) => short(c),
        None => what,
    }
}

fn chart(q: &mut Painter, p: &Project, id: &str, r: R, v: &NewVisual, main: bool) -> Result<()> {
    let d = q.d;
    let c = kind_of(&v.kind)?;
    let mut a = surface(q, id, r, true);
    let query = bind(p, &c, v)?;
    let many = v.series.is_some() || v.values.len() > 1;
    let title = v.title.clone().unwrap_or_else(|| plain_title(v));
    let note = v.note.clone().unwrap_or_default();
    let size = match (main, c.0) {
        (true, _) => 10.5,
        (_, "table") => 9.5,
        _ => 10.0,
    };
    let objects = dress(d, c.0, many, main, &query, a.w, size, p.by_date(v));
    if c.0 == "table" {
        // End on a whole row, as tables in reports built from a file do.
        let high = |family: &str, pt: f64, more: f64| {
            let f = face(family, false);
            pt * 4.0 / 3.0 * (f.up + f.down) + more
        };
        let row = row_height(&d.text, size);
        let head = high(&d.display, 12.0, 6.0) + if note.is_empty() { 0.0 } else { high(&d.text, 9.5, 5.0) } + 9.5 + row;
        let fits = ((a.h - head - row) / row).floor().max(1.0);
        a.h = (head + (fits + 1.0) * row + 1.0).min(a.h);
    }
    let alt = if v.title.is_some() { format!("{title}. {}", plain_title(v)) } else { title.clone() };
    q.place(id, a, c.1, Some(query), objects, titled(d, &title, &note), vec![], Some(text(&alt)));
    Ok(())
}

/// Where the charts go: the first is the largest.
fn places(mut a: R, n: usize, g: f64, under: f64) -> Vec<R> {
    match n {
        0 => vec![],
        1 => vec![a],
        2 | 3 => {
            let side = a.right(a.w * 0.41);
            a.right(g);
            let mut out = vec![a];
            out.extend(side.rows(n - 1, under));
            out
        }
        _ => {
            let low = a.bottom(a.h * 0.46);
            a.bottom(under);
            let side = a.right(a.w * 0.4);
            a.right(g);
            let mut out = vec![a, side];
            out.extend(low.cols(n - 2, g));
            out
        }
    }
}

/// Adds a finished page to a report: figures in a line, the main chart large, the others beside and below.
pub fn add(p: &Project, w: &Wish, accent: Option<&str>) -> Result<String> {
    let folder = p.report_dir.clone().context("this project has no report")?;
    let name = w.name.trim();
    let find = |f: &str| p.report.files.iter().find(|x| x.0 == f).map(|x| x.1.clone());
    let mut order = find("definition/pages/pages.json").context("pages.json is missing")?;
    let now: Rooms = order["pageOrder"].as_array().into_iter().flatten().filter_map(Value::as_str).filter_map(|i| Some((i.to_string(), find(&format!("definition/pages/{i}/page.json"))?["displayName"].as_str()?.to_string()))).collect();
    if name.is_empty() || now.iter().any(|x| x.1.eq_ignore_ascii_case(name)) {
        bail!("a page needs a name that is not taken");
    }
    if w.charts.len() > 5 || w.figures.len() > 6 {
        bail!("a page reads best with up to five figures and five charts. Put the rest on another page");
    }
    let like = p.report.files.iter().find(|f| f.0.ends_with("/page.json")).map(|f| f.1.clone()).context("the report has no page to follow")?;
    let d = look_of(p, accent)?;
    let id = format!("page_{:08x}", crate::style::hash(&format!("{name}{}", p.report.files.len())) as u32);

    // Reports made here have tabs. The new page gets its own on every page, and all of them on itself.
    let tab = |page: &str, n: usize| find(&format!("definition/pages/{page}/visuals/tab-{n}/visual.json"));
    let tabbed: Rooms = now.iter().filter(|x| tab(&x.0, 1).is_some()).cloned().collect();
    let mut rooms = tabbed.clone();
    if !tabbed.is_empty() {
        rooms.push((id.clone(), name.to_string()));
    }

    let t = Table { name: String::new(), path: Default::default(), sheet: None, delimiter: ',', utf8: true, rows: 0, cols: vec![], one: String::new(), many: String::new(), repeats: 0, names: HashMap::new() };
    let words = Words::new(&t);
    let typed = |s: &str| Live::Plain(s.trim().replace('{', "(").replace('}', ")"));
    let foot =
        tabbed.first().and_then(|x| find(&format!("definition/pages/{}/visuals/footnote/visual.json", x.0))).and_then(|v| v.pointer("/visual/objects/text")?.as_array()?.iter().find_map(|e| Some(e.pointer("/properties/text/expr/Literal/Value")?.as_str()?.trim_matches('\'').replace("''", "'")))).unwrap_or_default();
    let s = Story { kicker: typed(name), headline: typed(&w.subtitle), footnote: typed(&foot), ..Default::default() };
    let mut q = Painter { page: id.clone(), from: -1.0, frame: None, head: 0.0, says: None, named: vec![], words: &words, t: &t, s: &s, d: &d, visuals: vec![], measures: vec![] };
    let filters = &w.filters[..w.filters.len().min(4)];
    let (mut a, mut bar) = masthead(&mut q, &rooms, rooms.len().saturating_sub(1), filters.len())?;
    let slicer = kind_of("slicer")?;
    for (i, f) in filters.iter().enumerate().rev() {
        let r = bar.right(154.0);
        bar.right(18.0);
        let query = bind(p, &slicer, &NewVisual { kind: "slicer".into(), category: Some(f.clone()), ..Default::default() })?;
        let field = crate::project::field_name(f).1;
        let objects = dress(&d, "slicer", false, false, &query, r.w, 10.0, false);
        q.place(&format!("filter-{}", i + 1), r, "slicer", Some(query), objects, json!({}), vec![], Some(text(&format!("Filter by {field}"))));
        if let Some((_, v)) = q.visuals.last_mut() {
            v["visual"]["syncGroup"] = json!({"groupName": field, "fieldChanges": true, "filterChanges": true});
        }
    }
    let g = gaps(&d).between;
    // A name of its own for every chart, on whichever page it is.
    let slug: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).take(24).collect();
    if !w.figures.is_empty() {
        let r = a.top(if d.cards() { 100.0 } else { 70.0 });
        let r = surface(&mut q, "figures", r, false);
        let card = kind_of("card")?;
        let query = bind(p, &card, &NewVisual { kind: "card".into(), values: w.figures.clone(), ..Default::default() })?;
        let names: Vec<String> = w.figures.iter().map(|f| crate::project::field_name(f).1).collect();
        let objects = dress(&d, "card", false, false, &query, r.w, 10.0, false);
        q.place(&format!("{slug}-figures"), r, card.1, Some(query), objects, json!({}), vec![], Some(text(&format!("Key figures: {}", names.join(", ")))));
        a.top(g.min(24.0));
    }
    let n = w.charts.len();
    for (i, (v, r)) in w.charts.iter().zip(places(a, n, g, g.min(24.0))).enumerate() {
        chart(&mut q, p, &format!("{slug}-chart-{}", i + 1), r, v, i == 0)?;
    }

    let mut c = Change::new(&p.root, &format!("added the page {name}"));
    let pretty = |v: &Value| serde_json::to_string_pretty(v).unwrap_or_default();
    let fill = one(json!({"color": paint(&d.field.bg), "transparency": num(0.0)}));
    let page = json!({"$schema": like["$schema"], "name": id, "displayName": name, "displayOption": like["displayOption"], "height": d.height, "width": d.width, "objects": {"background": fill, "outspace": fill}});
    c.put(folder.join(format!("definition/pages/{id}/page.json")), pretty(&page));
    for (f, v) in &q.visuals {
        c.put(folder.join(f), pretty(v));
    }
    for (other, _) in &tabbed {
        // A tab that leads somewhere is the pattern for the new one.
        let Some(last) = (1..=12).rev().find(|n| tab(other, *n).is_some()) else { continue };
        let Some(mut v) = (1..=last).rev().filter_map(|n| tab(other, n)).find(|v| v.pointer("/visual/visualContainerObjects/visualLink").is_some()) else { continue };
        let end = tab(other, last).map_or(0.0, |v| v["position"]["x"].as_f64().unwrap_or(0.0) + v["position"]["width"].as_f64().unwrap_or(0.0));
        v["name"] = json!(format!("tab-{}", last + 1));
        v["position"]["x"] = json!((end + 20.0).round());
        v["position"]["width"] = json!((run(name, &d.text, 10.5, true) + 10.0).ceil());
        for e in v.pointer_mut("/visual/objects/text").and_then(Value::as_array_mut).into_iter().flatten().filter(|e| e["properties"].get("text").is_some()) {
            e["properties"]["text"] = text(name);
        }
        let link = &mut v["visual"]["visualContainerObjects"]["visualLink"][0]["properties"];
        link["navigationSection"] = text(&id);
        link["tooltip"] = text(&format!("Go to {name}"));
        c.put(folder.join(format!("definition/pages/{other}/visuals/tab-{}/visual.json", last + 1)), pretty(&v));
    }
    order["pageOrder"].as_array_mut().context("pages.json has no order")?.push(json!(id));
    c.put(folder.join("definition/pages/pages.json"), pretty(&order));
    // Power BI's standard colours are loud. A report with nothing in it yet gets calmer ones; one that is in
    // use keeps its own until somebody asks.
    let report = find("definition/report.json").context("report.json is missing")?;
    let standard = report.pointer("/themeCollection/customTheme").is_none();
    let empty = !pages(&p.report).iter().any(|g| g.items.iter().any(|i| crate::memory::is_data(&i.kind)));
    if standard && empty {
        crate::edit::set_theme(&mut c, p, report, &d);
    }
    c.commit()?;
    let tabs = if tabbed.is_empty() { "" } else { ", and a tab for it on every page" };
    Ok(if w.figures.is_empty() && n == 0 {
        format!("Added the page \"{name}\" at the end, with its title and nothing else yet{tabs}. add_visual fills it.")
    } else {
        let loud = if standard && !empty { " The report still uses Power BI's standard colours, which show wherever a chart has several series; restyle_report brings everything in line." } else { "" };
        format!("Added the page \"{name}\" at the end, with {} and {}{tabs}. Photograph it and look at it.{loud}{}", crate::data::some(w.figures.len(), "figure"), crate::data::some(n, "chart"), w.charts.iter().filter_map(|v| p.mixed(v)).collect::<String>())
    })
}
