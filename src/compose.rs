//! Turns a story and a direction into a page.
//!
//! Space is cut from the page like paper: a piece handed to one element cannot be handed to another,
//! so things line up and never collide. Type is sized from the words it has to hold.
use crate::color::{contrast, mix, pale, reach};
use crate::data::{cap, one_to_one, Role, Table};
use crate::face::face;
use crate::insight::who;
use crate::live::{cq, filter, tq, Live, Metric, Test};
use crate::pbir::{self, font as typeface, num, one, paint, text, yes, Measure, Report};
use crate::story::{only, Brief, Chart, Panel, Story};
use crate::style::{Direction, Skin};
use crate::svg;
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;

pub mod page;
mod pro;

pub const PAGE: &str = "page1";

/// Sentences as the reader will see them, each worked out once.
pub struct Words<'a> {
    pub t: &'a Table,
    seen: RefCell<HashMap<String, String>>,
}

impl<'a> Words<'a> {
    pub fn new(t: &'a Table) -> Self {
        Words { t, seen: RefCell::default() }
    }
    pub fn of(&self, l: &Live) -> Result<String> {
        let key = serde_json::to_string(l)?;
        if let Some(s) = self.seen.borrow().get(&key) {
            return Ok(s.clone());
        }
        let s = l.eval(self.t)?;
        self.seen.borrow_mut().insert(key, s.clone());
        Ok(s)
    }
}

// ---- space --------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub struct R {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl R {
    fn new(x: f64, y: f64, w: f64, h: f64) -> R {
        R { x, y, w, h }
    }
    fn inset(self, dx: f64, dy: f64) -> R {
        R::new(self.x + dx, self.y + dy, self.w - 2.0 * dx, self.h - 2.0 * dy)
    }
    fn top(&mut self, h: f64) -> R {
        let h = h.min(self.h);
        let r = R::new(self.x, self.y, self.w, h);
        self.y += h;
        self.h -= h;
        r
    }
    fn bottom(&mut self, h: f64) -> R {
        let h = h.min(self.h);
        self.h -= h;
        R::new(self.x, self.y + self.h, self.w, h)
    }
    fn left(&mut self, w: f64) -> R {
        let w = w.min(self.w);
        let r = R::new(self.x, self.y, w, self.h);
        self.x += w;
        self.w -= w;
        r
    }
    fn right(&mut self, w: f64) -> R {
        let w = w.min(self.w);
        self.w -= w;
        R::new(self.x + self.w, self.y, w, self.h)
    }
    /// A piece from either side.
    fn side(&mut self, w: f64, right: bool) -> R {
        if right {
            self.right(w)
        } else {
            self.left(w)
        }
    }
    fn cols(self, n: usize, gap: f64) -> Vec<R> {
        let w = (self.w - gap * (n as f64 - 1.0)) / n as f64;
        (0..n).map(|i| R::new(self.x + i as f64 * (w + gap), self.y, w, self.h)).collect()
    }
    fn rows(self, n: usize, gap: f64) -> Vec<R> {
        let h = (self.h - gap * (n as f64 - 1.0)) / n as f64;
        (0..n).map(|i| R::new(self.x, self.y + i as f64 * (h + gap), self.w, h)).collect()
    }
}

// ---- type ---------------------------------------------------------------------------------------

fn lines(s: &str, family: &str, pt: f64, w: f64, bold: bool) -> usize {
    face(family, bold).lines(s, pt * 4.0 / 3.0, w)
}

/// Width of a line of type in pixels, for a size in points.
fn run(s: &str, family: &str, pt: f64, bold: bool) -> f64 {
    face(family, bold).run(s) * pt * 4.0 / 3.0
}

/// Groups with fewer rows than this are not ranked by an average.
const FEW: usize = 5;

/// Whether a ranking has to leave out tiny groups. One that the writer points at is never left out.
fn thin(t: &Table, by: usize, m: &Metric, c: &Chart) -> bool {
    let col = &t.cols[by];
    let small = |l: usize| col.counts.get(l).is_some_and(|n| *n < FEW);
    let named = c.highlight.as_deref().and_then(|h| t.level(by, h).ok()).is_some_and(small);
    t.rows >= 200 && !named && matches!(m, Metric::Avg(_) | Metric::Median(_) | Metric::Rate(..)) && (0..col.levels.len()).any(small)
}

/// How many different months a date column has.
fn months(c: &crate::data::Column) -> usize {
    c.num.iter().filter(|v| !v.is_nan()).map(|v| crate::live::month_of(*v as i64)).collect::<std::collections::HashSet<_>>().len()
}

fn tall(n: usize, pt: f64) -> f64 {
    (n as f64 * pt * 4.0 / 3.0 * 1.2 + 6.0).ceil()
}

#[derive(Clone, Debug)]
struct Type {
    family: String,
    /// Largest size allowed, in points.
    size: f64,
    color: String,
    bold: bool,
    align: &'static str,
}

impl Type {
    fn new(family: &str, size: f64, color: &str) -> Type {
        Type { family: family.into(), size, color: color.into(), bold: false, align: "left" }
    }
    fn bold(mut self) -> Type {
        self.bold = true;
        self
    }
    fn right(mut self) -> Type {
        self.align = "right";
        self
    }
    /// Bold, unless the face already carries its own weight.
    fn heavy(mut self, family: &str) -> Type {
        self.bold = !family.contains("Semibold");
        self
    }
    fn sized(mut self, size: f64) -> Type {
        self.size = size;
        self
    }
}

// ---- painter ------------------------------------------------------------------------------------

/// How a table will stand on the page: the figures that fit, the width of each column, the height of
/// its header, its rows and its totals, and how many rows there are.
struct Plan {
    metrics: Vec<Metric>,
    first: f64,
    each: Vec<f64>,
    bar: f64,
    head: f64,
    row: f64,
    foot: f64,
    rows: usize,
}

/// The height of a table row in Power BI, which depends on the typeface. Taken from photographs.
fn row_height(family: &str, pt: f64) -> f64 {
    match (family, pt > 10.0) {
        ("Calibri", false) => 22.0,
        ("Arial", false) => 21.0,
        ("Arial", true) => 24.0,
        (_, false) => 24.0,
        _ => 25.0,
    }
}

struct Painter<'a> {
    /// The page being drawn, and where its content begins.
    page: String,
    from: f64,
    /// Title and note for the next chart, which carries them itself, and the height they take.
    frame: Option<Value>,
    head: f64,
    /// The sentence under the title, where a page has its own.
    says: Option<Live>,
    /// Every metric used so far, in the order of use.
    named: Vec<Metric>,
    words: &'a Words<'a>,
    t: &'a Table,
    s: &'a Story,
    d: &'a Direction,
    visuals: Vec<(String, Value)>,
    measures: Vec<Measure>,
}

impl<'a> Painter<'a> {
    fn measure(&mut self, m: Measure) -> Result<()> {
        match self.measures.iter().find(|o| o.name.eq_ignore_ascii_case(&m.name)) {
            Some(o) if o.dax == m.dax => Ok(()),
            Some(_) => bail!("two different measures would be called \"{}\"; give one another name in \"names\"", m.name),
            None => {
                self.measures.push(m);
                Ok(())
            }
        }
    }

    /// Makes sure a metric has its measure, and returns the measure's name.
    fn metric(&mut self, m: &Metric) -> Result<String> {
        let name = m.name(self.t);
        self.named.push(m.clone());
        self.measure(Measure { name: name.clone(), dax: m.dax(self.t), format: Some(m.format(self.t)), folder: "Figures", hidden: false, image: false, says: m.defined(self.t), expect: Some(m.eval(self.t, &[]).to_string()) })?;
        Ok(name)
    }

    /// Text as a property of a visual: typed, or calculated by a measure.
    fn phrase(&mut self, id: &str, l: &Live) -> Result<Value> {
        if !l.moves() {
            return Ok(text(l.source()));
        }
        for m in l.metrics(self.t)?.into_iter().chain([Metric::Count]) {
            self.metric(&m)?;
        }
        let name = format!("{} text", cap(&id.replace('-', " ")));
        self.measure(Measure { name: name.clone(), dax: l.dax(self.t)?, format: None, folder: "Live text", hidden: true, image: false, says: "A sentence on the page. Its numbers follow the filters.".into(), expect: Some(self.words.of(l)?) })?;
        Ok(json!({"expr": pbir::measure(&self.t.name, &name)}))
    }

    #[allow(clippy::too_many_arguments)]
    fn place(&mut self, id: &str, r: R, kind: &str, query: Option<Value>, objects: Value, mut frame: Value, filters: Vec<Value>, alt: Option<Value>) {
        let z = (self.visuals.len() + 1) * 100;
        let r1 = |v: f64| (v * 10.0).round() / 10.0;
        let (x, y) = (r.x.max(0.0), r.y.max(0.0));
        let (w, h) = (r.w.min(self.d.width - x), r.h.min(self.d.height - y));
        let off = || one(json!({"show": yes(false)}));
        if let Some(Value::Object(f)) = self.frame.take_if(|_| query.is_some()) {
            f.into_iter().for_each(|(k, v)| frame[k] = v);
        }
        for key in ["title", "background", "border", "dropShadow"] {
            if frame.get(key).is_none() {
                frame[key] = off();
            }
        }
        frame["visualHeader"] = one(json!({"show": yes(query.is_some() && kind != "slicer")}));
        frame["padding"] = one(json!({"top": num(0.0), "bottom": num(0.0), "left": num(0.0), "right": num(0.0)}));
        let mut general = json!({"keepLayerOrder": yes(true)});
        if let Some(a) = alt {
            general["altText"] = a;
        }
        frame["general"] = one(general);
        let mut visual = json!({"visualType": kind});
        if let Some(q) = query {
            visual["query"] = q;
        }
        visual["objects"] = objects;
        visual["visualContainerObjects"] = frame;
        visual["drillFilterOtherVisuals"] = json!(true);
        let mut doc = json!({"$schema": pbir::visual_schema(), "name": id, "position": {"x": r1(x), "y": r1(y), "z": z, "width": r1(w), "height": r1(h), "tabOrder": z}, "visual": visual});
        if !filters.is_empty() {
            doc["filterConfig"] = json!({"filters": filters});
        }
        self.visuals.push((pbir::visual_path(&self.page, id), doc));
    }

    /// Goes on to another page.
    fn turn(&mut self, page: &str) {
        self.page = page.into();
    }

    /// Makes the last thing drawn open a page when clicked.
    fn link_last(&mut self, page: &str, name: &str) {
        if let Some((_, v)) = self.visuals.last_mut() {
            v["visual"]["visualContainerObjects"]["visualLink"] = one(json!({"show": yes(true), "type": text("PageNavigation"), "navigationSection": text(page), "tooltip": text(&format!("Go to {name}"))}));
        }
    }

    /// A block of flat colour: a field, or a rule when it is thin.
    fn fill(&mut self, id: &str, r: R, color: &str) {
        let objects = json!({
            "fill": [{"properties": {"fillColor": paint(color), "transparency": num(0.0)}, "selector": {"id": "default"}}],
            "outline": one(json!({"show": yes(false)})),
            "shape": one(json!({"tileShape": text("rectangle")})),
        });
        self.place(id, r, "shape", None, objects, json!({}), vec![], None);
    }

    /// Words in a box, at exactly the size given.
    fn say(&mut self, id: &str, r: R, l: &Live, y: &Type) -> Result<()> {
        if l.is_empty() {
            return Ok(());
        }
        let words = self.phrase(id, l)?;
        let mut r = r;
        if y.align == "left" {
            let room = face(&y.family, y.bold).balance(&self.words.of(l)?, y.size * 4.0 / 3.0, r.w);
            // Live text can grow when the data changes, so only headlines and titles are drawn in.
            if id != "standfirst" && !id.starts_with("fact") {
                r.w = room;
            }
        }
        // A shape's own text has no line limit and draws no scroll bar, unlike a title or a text box.
        let flat = json!({"left": num(0.0), "right": num(0.0), "top": num(0.0), "bottom": num(0.0)});
        let objects = json!({
            "fill": one(json!({"show": yes(false)})),
            "outline": one(json!({"show": yes(false)})),
            "shape": one(json!({"tileShape": text("rectangle")})),
            "text": [
                {"properties": {"show": yes(true)}},
                {"properties": {"text": words, "fontFamily": typeface(&y.family), "fontSize": num(y.size), "fontColor": paint(&y.color), "bold": yes(y.bold), "horizontalAlignment": text(y.align), "verticalAlignment": text("top"), "leftMargin": num(0.0), "rightMargin": num(0.0), "topMargin": num(0.0), "bottomMargin": num(0.0)}, "selector": {"id": "default"}},
            ],
            "padding": one(flat),
        });
        self.place(id, r, "shape", None, objects, json!({}), vec![], None);
        Ok(())
    }

    /// The largest size, down to `least`, at which the words fit in `max` lines.
    fn fit(&self, l: &Live, y: &Type, w: f64, max: usize, least: f64) -> Result<(Type, f64)> {
        let s = self.words.of(l)?;
        let mut size = y.size;
        while size > least && lines(&s, &y.family, size, w, y.bold) > max {
            size -= 0.5;
        }
        let h = tall(lines(&s, &y.family, size, w, y.bold), size);
        Ok((y.clone().sized(size), h))
    }

    /// Words at the top of an area, which shrinks by what they take.
    #[allow(clippy::too_many_arguments)]
    fn flow(&mut self, id: &str, a: &mut R, l: &Live, y: &Type, max: usize, least: f64, after: f64) -> Result<()> {
        if l.is_empty() {
            return Ok(());
        }
        let (y, h) = self.fit(l, y, a.w, max, least)?;
        let r = a.top(h);
        self.say(id, r, l, &y)?;
        a.top(after);
        Ok(())
    }

    /// A number as large as its space allows, its digits standing on the bottom edge.
    fn giant(&mut self, id: &str, a: R, l: &Live, y: &Type) -> Result<()> {
        let s = self.words.of(l)?;
        let f = face(&y.family, y.bold);
        let base = a.y + a.h;
        let px = (a.w * 0.97 / f.run(&s).max(0.01)).min(a.h / f.digit).min(base / (f.up + 0.06)).min((self.d.height - base) / (f.down + 0.06)).floor();
        let r = R::new(a.x - px * 0.035, base - (f.up + 0.02) * px, a.w + px * 0.07, (f.up + f.down + 0.08) * px);
        self.say(id, r, l, &y.clone().sized((px * 0.75).floor()))
    }

    fn slicers(&mut self, mast: &mut R, k: &Skin, each: f64, max: usize) -> Result<()> {
        let names: Vec<String> = self.s.filters.iter().take(max).cloned().collect();
        for (i, f) in names.iter().enumerate().rev() {
            let r = mast.right(each);
            mast.right(18.0);
            self.slicer(&format!("filter-{}", i + 1), r, f, k)?;
        }
        Ok(())
    }

    fn slicer(&mut self, id: &str, r: R, f: &str, k: &Skin) -> Result<()> {
        let c = &self.t.cols[self.t.find(f)?];
        let (name, label) = (c.name.clone(), c.label());
        let field = pbir::field(&pbir::column(&self.t.name, &name), &self.t.name, &name, true);
        let objects = json!({
            "data": one(json!({"mode": text("Dropdown")})),
            "header": one(json!({"show": yes(true), "text": text(&label), "fontColor": paint(&k.soft), "textSize": num(9.0), "fontFamily": typeface(&self.d.text)})),
            "items": one(json!({"fontColor": paint(&k.ink), "background": paint(&k.bg), "textSize": num(10.0), "fontFamily": typeface(&self.d.text)})),
        });
        self.place(id, r, "slicer", Some(json!({"queryState": {"Values": {"projections": [field]}}})), objects, json!({}), vec![], Some(text(&format!("Filter by {name}"))));
        if let Some((_, v)) = self.visuals.last_mut() {
            // A choice made on one page holds on the others.
            v["visual"]["syncGroup"] = json!({"groupName": name, "fieldChanges": true, "filterChanges": true});
        }
        Ok(())
    }

    fn picture(&mut self, id: &str, r: R, dax: String, alt: &Live) -> Result<()> {
        let name = format!("{} drawing", cap(&id.replace('-', " ")));
        self.measure(Measure { name: name.clone(), dax, format: None, folder: "Drawings", hidden: true, image: true, says: "Draws a picture on the page.".into(), expect: None })?;
        let alt = self.phrase(&format!("{id}-alt"), alt)?;
        let source = json!({"expr": pbir::measure(&self.t.name, &name)});
        self.place(id, r, "image", None, json!({"image": one(json!({"sourceType": text("imageData"), "sourceField": source, "transparency": num(0.0)}))}), json!({}), vec![], Some(alt));
        Ok(())
    }

    /// A chart without its title. `size` is the size of its labels.
    fn chart(&mut self, id: &str, r: R, c: &Chart, k: &Skin, label_pt: f64, alt: &Live) -> Result<()> {
        let (t, d, size) = (self.t, self.d, label_pt);
        let mut by = t.find(&c.by)?;
        let spread;
        let c = if c.kind == "histogram" {
            by = t.ranges(by).unwrap_or(by);
            spread = Chart { kind: "columns".into(), by: t.cols[by].name.clone(), value: "count".into(), ..Default::default() };
            &spread
        } else {
            c
        };
        let m = Metric::parse(t, &c.value)?;
        let me = self.metric(&m)?;
        self.metric(&Metric::Count)?;
        let whole = (r.w.floor() as i64, r.h.floor() as i64);
        match c.kind.as_str() {
            "dots" => {
                let mut order: Vec<usize> = (0..t.cols[by].levels.len()).collect();
                if let Some((c, a, b)) = self.s.versus.as_ref().filter(|v| t.find(&v.0).is_ok_and(|i| i == by)) {
                    let i = t.find(c)?;
                    order = vec![t.level(i, a)?, t.level(i, b)?];
                }
                return self.picture(id, r, svg::dots(t, by, &order, &m, whole, k, &d.figures, &d.text), alt);
            }
            "strip" => return self.picture(id, r, svg::strip(t, by, &m, whole, k, &d.text), alt),
            "table" => return self.table(id, r, c, by, k, size, alt),
            _ => {}
        }
        let col = &t.cols[by];
        let tab = t.name.as_str();
        let axis = pbir::axis(col);
        let natural = col.ordered() || col.role == Role::Time;
        let mut filters = vec![];
        if let Some(o) = &c.only {
            let (a, b) = only(t, o)?;
            filters.push(pbir::filter_only(t, id, a, b));
        }
        // Along an axis with an order of its own, leaving groups out would leave holes.
        if let Some(n) = c.top.filter(|n| !natural && *n < col.levels.len()) {
            let mut by_what = me.clone();
            if thin(t, by, &m, c) {
                // An average of one or two rows is not a ranking.
                by_what = format!("{me} ranked");
                self.measure(Measure { name: by_what.clone(), dax: format!("IF({} >= {FEW}, {})", cq(&Metric::Count.name(t)), cq(&me)), format: None, folder: "Drawings", hidden: true, image: false, says: "Ranks groups that are large enough to compare.".into(), expect: None })?;
            }
            filters.push(pbir::filter_top(tab, id, &axis, &by_what, n));
        }
        if col.missing > 0 && col.role != Role::Time && c.kind != "scatter" {
            filters.push(pbir::filter_filled(tab, id, &axis, col.kind == crate::data::Kind::Text));
        }
        let cat = pbir::field(&pbir::column(tab, &axis), tab, &axis, true);
        let val = pbir::field(&pbir::measure(tab, &me), tab, &me, false);
        let split = c.split.as_ref().map(|s| t.find(s)).transpose()?;
        let font = |color: &str| json!({"fontFamily": typeface(&d.text), "fontSize": num(size), "labelColor": paint(color)});
        let sort = if natural { json!({"field": pbir::column(tab, &axis), "direction": "Ascending"}) } else { json!({"field": pbir::measure(tab, &me), "direction": "Descending"}) };
        let mut axis_x = font(&k.ink);
        axis_x["show"] = yes(true);
        axis_x["showAxisTitle"] = yes(false);
        axis_x["gridlineShow"] = yes(false);
        axis_x["innerPadding"] = num(32.0);
        axis_x["maxMarginFactor"] = num(42.0);
        if col.role != Role::Time {
            axis_x["axisType"] = text("Categorical");
        }
        let big = matches!(m, Metric::Sum(_)) && m.eval(t, &[]) / col.levels.len().max(1) as f64 > 5000.0;
        // One decimal where a whole percentage would read as none or all.
        let sharp = matches!(m, Metric::Rate(..))
            && col.levels.len() <= 60
            && (0..col.levels.len()).any(|l| {
                let v = m.eval(t, &[(by, Test::Is(l))]);
                (v > 0.0 && v < 0.005) || (0.995..1.0).contains(&v)
            });
        let labels =
            json!({"show": yes(true), "fontFamily": typeface(&d.text), "fontSize": num(size), "color": paint(&k.ink), "labelDisplayUnits": num(if big { 1000.0 } else { 1.0 }), "labelPrecision": num(if m.percent(t) { 1.0 } else if matches!(m, Metric::Avg(_)) && !m.coarse(t) { 2.0 } else if sharp { 1.0 } else { 0.0 })});
        let hidden_axis = json!({"show": yes(false), "gridlineShow": yes(false), "showAxisTitle": yes(false), "start": num(0.0)});
        let none = || one(json!({"show": yes(false)}));
        // On hover, readers see how many rows stand behind a value.
        let rows_name = Metric::Count.name(t);
        let hover = (m != Metric::Count).then(|| json!({"projections": [pbir::field(&pbir::measure(tab, &rows_name), tab, &rows_name, false)]}));
        let state = |extra: Value| {
            let mut q = json!({"Category": {"projections": [cat.clone()]}, "Y": {"projections": [val.clone()]}});
            if let Some(h) = &hover {
                q["Tooltips"] = h.clone();
            }
            if let (Value::Object(q), Value::Object(e)) = (&mut q, extra) {
                q.extend(e);
            }
            json!({"queryState": q, "sortDefinition": {"sort": [sort.clone()], "isDefaultSort": false}})
        };
        let (kind, query, objects) = match c.kind.as_str() {
            "treemap" | "donut" => {
                let mut q = json!({"queryState": {if c.kind == "donut" { "Category" } else { "Group" }: {"projections": [cat.clone()]}, if c.kind == "donut" { "Y" } else { "Values" }: {"projections": [val.clone()]}}});
                q["sortDefinition"] = json!({"sort": [{"field": pbir::measure(tab, &me), "direction": "Descending"}], "isDefaultSort": false});
                if let Some(h) = &hover {
                    q["queryState"]["Tooltips"] = h.clone();
                }
                // The largest part is the strongest; the others step back, and stay dark enough for white words.
                let mut order: Vec<usize> = (0..col.levels.len()).collect();
                let size: Vec<f64> = order.iter().map(|l| m.eval(t, &[(by, Test::Is(*l))])).collect();
                order.sort_by(|a, b| size[*b].total_cmp(&size[*a]));
                let shade = |i: usize| if i == 0 { k.accent.clone() } else { reach(&pale(&k.bg, &k.accent, [0.85, 0.72, 0.62, 0.56][(i - 1).min(3)]), "#FFFFFF", if c.kind == "donut" { 1.5 } else { 3.2 }) };
                let points: Vec<Value> = order.iter().enumerate().map(|(i, l)| json!({"properties": {"fill": paint(&shade(i))}, "selector": {"data": [{"scopeId": {"Comparison": {"ComparisonKind": 0, "Left": pbir::column(tab, &col.name), "Right": {"Literal": {"Value": pbir::literal(t, by, *l)}}}}}]}})).collect();
                if c.kind == "donut" {
                    let l = json!({"show": yes(true), "fontFamily": typeface(&d.text), "fontSize": num(label_pt), "color": paint(&k.ink), "labelStyle": text("Category, percent of total"), "percentageLabelPrecision": num(0.0), "position": text("outside")});
                    ("donutChart", q, json!({"labels": one(l), "legend": none(), "slices": one(json!({"innerRadiusRatio": num(64.0)})), "dataPoint": points}))
                } else {
                    let l = json!({"show": yes(true), "fontFamily": typeface(&d.text), "fontSize": num(label_pt), "color": paint("#FFFFFF"), "labelDisplayUnits": num(if big { 1000.0 } else { 1.0 }), "labelPrecision": num(0.0)});
                    ("treemap", q, json!({"labels": one(l.clone()), "categoryLabels": one(l), "legend": none(), "dataPoint": points}))
                }
            }
            "scatter" => {
                let mut roles = json!({"Category": {"projections": [cat.clone()]}});
                let mut axes = vec![];
                for (role, x) in ["X", "Y", "Size"].iter().zip(&c.metrics) {
                    let x = Metric::parse(t, x)?;
                    let n = self.metric(&x)?;
                    roles[*role] = json!({"projections": [pbir::field(&pbir::measure(tab, &n), tab, &n, false)]});
                    // Prices from 39 to 77,990 need steps that multiply, or every dot sits in one corner.
                    let long = if let Metric::Avg(i) | Metric::Sum(i) | Metric::Median(i) = x {
                        let mut v: Vec<f64> = t.cols[i].num.iter().copied().filter(|v| !v.is_nan()).collect();
                        v.sort_by(f64::total_cmp);
                        v.first().is_some_and(|f| *f > 0.0) && v[v.len() - 1] > 40.0 * v[v.len() / 2]
                    } else {
                        false
                    };
                    let mut a = font(&k.soft);
                    for (key, v) in [("show", yes(true)), ("showAxisTitle", yes(true)), ("titleFontFamily", typeface(&d.text)), ("titleFontSize", num(label_pt)), ("titleColor", paint(&k.ink)), ("titleBold", yes(false)), ("gridlineShow", yes(true)), ("gridlineColor", paint(&k.line)), ("labelDisplayUnits", num(1.0))] {
                        a[key] = v;
                    }
                    if long {
                        a["axisScale"] = text("log");
                        a["logAxisScale"] = yes(true);
                    }
                    axes.push(a);
                }
                if let Some(h) = &hover {
                    roles["Tooltips"] = h.clone();
                }
                let few = (if col.levels.is_empty() { col.distinct } else { col.levels.len() }) <= 30;
                let fill = json!([{"properties": {"fill": paint(&k.accent)}}, {"properties": {"fill": paint(&k.accent)}, "selector": pbir::each()}]);
                let names = json!({"show": yes(few), "fontFamily": typeface(&d.text), "fontSize": num(8.5), "color": paint(&k.soft)});
                (
                    "scatterChart",
                    json!({"queryState": roles}),
                    json!({"categoryAxis": one(axes[0].clone()), "valueAxis": one(axes[1].clone()), "legend": none(), "dataPoint": fill, "fillPoint": one(json!({"show": yes(true)})), "categoryLabels": one(names), "bubbles": one(json!({"bubbleSize": num(if c.metrics.len() > 2 { 0.0 } else { -20.0 })}))}),
                )
            }
            "deviation" => {
                // Each group against the average of all: above to one side, below to the other.
                let col_dax = format!("{}{}", tq(&t.name), cq(&axis));
                let name = format!("{me} against average");
                let sign = if matches!(m, Metric::Rate(..)) {
                    "+0%;-0%;0%".to_string()
                } else if m.percent(t) {
                    "+0.0\\%;-0.0\\%;0\\%".into()
                } else {
                    "+#,0.##;-#,0.##;0".into()
                };
                self.measure(Measure {
                    name: name.clone(),
                    dax: format!("VAR own_value = {0} RETURN IF(NOT ISBLANK(own_value), own_value - CALCULATE({0}, ALLSELECTED({col_dax}{1})))", cq(&me), if pbir::sorted_apart(col) { format!(", {}{}", tq(&t.name), cq(&pbir::order_column(&col.name))) } else { String::new() }),
                    format: Some(sign),
                    folder: "Figures",
                    hidden: false,
                    image: false,
                    says: format!("{me}, less the average of all groups in view."),
                    expect: None,
                })?;
                let paint_name = format!("{} colour", cap(&id.replace('-', " ")));
                self.measure(Measure { name: paint_name.clone(), dax: format!("IF({} >= 0, \"{}\", \"{}\")", cq(&name), k.accent, k.quiet), format: None, folder: "Drawings", hidden: true, image: false, says: "Chooses the colour of each bar.".into(), expect: None })?;
                let mut q = state(json!({"Y": {"projections": [pbir::field(&pbir::measure(tab, &name), tab, &name, false)]}, "Tooltips": {"projections": [val.clone(), pbir::field(&pbir::measure(tab, &rows_name), tab, &rows_name, false)]}}));
                if !natural {
                    q["sortDefinition"]["sort"][0]["field"] = pbir::measure(tab, &name);
                }
                let mut axis0 = hidden_axis.clone();
                axis0.as_object_mut().map(|a| a.remove("start"));
                let mut l = labels.clone();
                l["labelPrecision"] = num(if matches!(m, Metric::Rate(..)) { 0.0 } else { 1.0 });
                (if natural { "clusteredColumnChart" } else { "clusteredBarChart" }, q, json!({"categoryAxis": one(axis_x), "valueAxis": one(axis0), "labels": one(l), "legend": none(), "dataPoint": [{"properties": {"fill": {"solid": {"color": {"expr": pbir::measure(tab, &paint_name)}}}}, "selector": pbir::each()}]}))
            }
            "combo" => {
                let names = c.metrics.iter().take(2).map(|x| self.metric(&Metric::parse(t, x)?)).collect::<Result<Vec<_>>>()?;
                let f = |n: &String| json!({"projections": [pbir::field(&pbir::measure(tab, n), tab, n, false)]});
                let q = json!({"queryState": {"Category": {"projections": [cat.clone()]}, "Y": f(&names[0]), "Y2": f(&names[1])}, "sortDefinition": {"sort": [sort.clone()], "isDefaultSort": false}});
                let mut legend = font(&k.soft);
                for (key, v) in [("show", yes(true)), ("showTitle", yes(false)), ("position", text("Top"))] {
                    legend[key] = v;
                }
                let points = json!([{"properties": {"fill": paint(&k.quiet)}, "selector": {"metadata": format!("{tab}.{}", names[0])}}, {"properties": {"fill": paint(&k.accent)}, "selector": {"metadata": format!("{tab}.{}", names[1])}}]);
                (
                    "lineClusteredColumnComboChart",
                    q,
                    json!({"categoryAxis": one(axis_x), "valueAxis": one(json!({"show": yes(false), "secShow": yes(false), "gridlineShow": yes(false), "showAxisTitle": yes(false), "start": num(0.0)})), "labels": none(), "legend": one(legend), "dataPoint": points, "lineStyles": one(json!({"strokeWidth": num(3.0), "showMarker": yes(true)}))}),
                )
            }
            "bars" | "columns" | "multiples" => {
                if c.metrics.len() > 1 && c.kind != "multiples" {
                    // Several measures side by side, told apart by shade.
                    let (mut vals, mut points) = (vec![], vec![]);
                    for (i, x) in c.metrics.iter().take(3).enumerate() {
                        let n = self.metric(&Metric::parse(t, x)?)?;
                        points.push(json!({"properties": {"fill": paint(&if i == 0 { k.accent.clone() } else { pale(&k.bg, &k.accent, [0.0, 0.5, 0.28][i]) })}, "selector": {"metadata": format!("{tab}.{n}")}}));
                        vals.push(pbir::field(&pbir::measure(tab, &n), tab, &n, false));
                    }
                    let mut legend = font(&k.soft);
                    legend["show"] = yes(true);
                    legend["showTitle"] = yes(false);
                    legend["position"] = text("Top");
                    let alt = self.phrase(&format!("{id}-alt"), alt)?;
                    axis_x["innerPadding"] = num(14.0);
                    let q = json!({"queryState": {"Category": {"projections": [cat]}, "Y": {"projections": vals}}, "sortDefinition": {"sort": [sort], "isDefaultSort": false}});
                    let o = json!({"categoryAxis": one(axis_x), "valueAxis": one(hidden_axis), "labels": one(labels), "legend": one(legend), "dataPoint": points});
                    self.place(id, r, if c.kind == "bars" { "clusteredBarChart" } else { "clusteredColumnChart" }, Some(q), o, json!({}), filters, Some(alt));
                    return Ok(());
                }
                let color = self.highlight(id, c, by, &me, k)?;
                if c.kind == "columns" && c.value == "count" && col.of.is_some() {
                    // Ranges of one number touch each other.
                    axis_x["innerPadding"] = num(6.0);
                }
                let mut extra = json!({});
                let mut o = json!({"categoryAxis": one(axis_x), "valueAxis": one(hidden_axis), "labels": one(labels), "legend": none(), "dataPoint": [{"properties": {"fill": color}, "selector": pbir::each()}]});
                if let (Some(s), "multiples") = (split, c.kind.as_str()) {
                    let n = t.cols[s].levels.len() as f64;
                    let across = (r.w / r.h.max(1.0) * n / 1.4).sqrt().round().clamp(1.0, n.min(6.0));
                    extra = json!({"Rows": {"projections": [pbir::field(&pbir::column(tab, &t.cols[s].name), tab, &t.cols[s].name, true)]}});
                    o["smallMultiplesLayout"] = one(json!({"rowCount": num((n / across).ceil()), "columnCount": num(across), "gridLineShow": yes(false)}));
                    o["subheader"] = one(json!({"fontFamily": typeface(&d.text), "fontSize": num(size + 1.0), "fontColor": paint(&k.ink), "bold": yes(true)}));
                }
                (if c.kind == "bars" { "clusteredBarChart" } else { "clusteredColumnChart" }, state(extra), o)
            }
            "stack" => {
                let s = split.unwrap_or(by);
                let sc = &t.cols[s];
                // Power BI always writes white inside these bars, so the quiet part must be dark enough to carry it.
                let rest = (25..80).map(|i| mix(&k.bg, &k.ink, i as f64 / 100.0)).find(|c| contrast("#FFFFFF", c) >= 3.2).unwrap_or_else(|| k.quiet.clone());
                let shades: Vec<String> = match sc.yes.as_ref() {
                    Some(y) => sc.levels.iter().map(|l| if l == y { reach(&k.accent, "#FFFFFF", 3.0) } else { rest.clone() }).collect(),
                    None => (0..sc.levels.len()).map(|i| d.data[i % d.data.len()].clone()).collect(),
                };
                let part = |l: usize| json!({"data": [{"scopeId": {"Comparison": {"ComparisonKind": 0, "Left": pbir::column(tab, &sc.name), "Right": {"Literal": {"Value": pbir::literal(t, s, l)}}}}}]});
                let points: Vec<Value> = (0..sc.levels.len()).map(|l| json!({"properties": {"fill": paint(&shades[l])}, "selector": part(l)})).collect();
                let mut legend = font(&k.soft);
                legend["show"] = yes(sc.yes.is_none());
                legend["showTitle"] = yes(false);
                legend["position"] = text("Top");
                let extra = json!({"Series": {"projections": [pbir::field(&pbir::column(tab, &sc.name), tab, &sc.name, false)]}});
                ("hundredPercentStackedBarChart", state(extra), json!({"categoryAxis": one(axis_x), "valueAxis": one(hidden_axis), "labels": one(json!({"show": yes(true), "fontFamily": typeface(&d.text), "fontSize": num(size), "labelPrecision": num(0.0)})), "legend": one(legend), "dataPoint": points}))
            }
            "line" | "area" => {
                let mut left = font(&k.soft);
                for (key, v) in [("show", yes(true)), ("showAxisTitle", yes(false)), ("gridlineShow", yes(true)), ("gridlineColor", paint(&k.line)), ("start", num(0.0))] {
                    left[key] = v;
                }
                let extra = split.map(|s| json!({"Series": {"projections": [pbir::field(&pbir::column(tab, &t.cols[s].name), tab, &t.cols[s].name, false)]}})).unwrap_or(json!({}));
                let mut o = json!({"categoryAxis": one(axis_x), "valueAxis": one(left), "labels": none(), "lineStyles": one(json!({"strokeWidth": num(3.0), "showMarker": yes(false)}))});
                if split.is_none() {
                    o["legend"] = none();
                    o["dataPoint"] = one(json!({"fill": paint(&k.accent)}));
                }
                (if c.kind == "area" { "areaChart" } else { "lineChart" }, state(extra), o)
            }
            "matrix" => {
                let s = &t.cols[split.unwrap_or(by)];
                let heat = json!({"solid": {"color": {"expr": {"FillRule": {"Input": pbir::measure(tab, &me), "FillRule": {"linearGradient2": {"min": {"color": {"Literal": {"Value": format!("'{}'", k.bg)}}}, "max": {"color": {"Literal": {"Value": format!("'{}'", mix(&k.bg, &k.accent, 0.72))}}}, "nullColoringStrategy": {"strategy": {"Literal": {"Value": "'asZero'"}}}}}}}}}});
                // All columns in view: a heat table you have to scroll shows no pattern.
                let n = s.levels.len() as f64;
                let first = (face(&d.text, false).run(&col.label()) * size * 4.0 / 3.0 + 14.0).clamp(46.0, r.w * 0.3);
                let each = ((r.w - first - 8.0) / n).min(110.0);
                let fits = (each / 3.0 * 0.75).min(size).max(7.0);
                let mut o = self.grid(k, fits);
                o["columnWidth"] = json!([{"properties": {"value": num(first.floor())}, "selector": {"metadata": format!("{tab}.{axis}")}}, {"properties": {"value": num(each.floor())}, "selector": {"metadata": format!("{tab}.{me}")}}]);
                if let Some(v) = o["values"].as_array_mut() {
                    v.push(json!({"properties": {"backColor": heat}, "selector": {"data": [{"dataViewWildcard": {"matchingOption": 1}}], "metadata": format!("{tab}.{me}")}}));
                }
                o["subTotals"] = one(json!({"rowSubtotals": yes(false), "columnSubtotals": yes(false)}));
                let mut cat = cat;
                cat["displayName"] = json!(col.label());
                let q = json!({"queryState": {"Rows": {"projections": [cat]}, "Columns": {"projections": [pbir::field(&pbir::column(tab, &s.name), tab, &s.name, true)]}, "Values": {"projections": [val]}}});
                ("pivotTable", q, o)
            }
            other => bail!("a {other} cannot be drawn here"),
        };
        let alt = self.phrase(&format!("{id}-alt"), alt)?;
        self.place(id, r, kind, Some(query), objects, json!({}), filters, Some(alt));
        Ok(())
    }

    /// The colour of each bar: the accent for the one that matters, quiet for the rest.
    fn highlight(&mut self, id: &str, c: &Chart, by: usize, me: &str, k: &Skin) -> Result<Value> {
        let t = self.t;
        let Some(h) = c.highlight.as_deref() else { return Ok(paint(&if self.d.calm() { pale(&k.bg, &k.accent, 0.6) } else { k.quiet.clone() })) };
        let col = format!("{}{}", tq(&t.name), cq(&pbir::axis(&t.cols[by])));
        let test = match h {
            "max" | "min" => {
                let mut all = col.clone();
                if pbir::sorted_apart(&t.cols[by]) {
                    all += &format!(", {}{}", tq(&t.name), cq(&pbir::order_column(&t.cols[by].name)));
                }
                format!("{0} = {1}(ALLSELECTED({all}), {0})", cq(me), if h == "max" { "MAXX" } else { "MINX" })
            }
            side if side.starts_with(['<', '>']) => match &t.cols[by].of {
                // A range lies on one side of a limit if all of its numbers do.
                Some((c, _)) => format!("{}({}{}) {side}", if side.starts_with('>') { "MIN" } else { "MAX" }, tq(&t.name), cq(&t.cols[*c].name)),
                None => format!("SELECTEDVALUE({col}) {side}"),
            },
            level => filter(t, by, t.level(by, level)?).replacen(&col, &format!("SELECTEDVALUE({col})"), 1),
        };
        let name = format!("{} colour", cap(&id.replace('-', " ")));
        self.measure(Measure { name: name.clone(), dax: format!("IF({test}, \"{}\", \"{}\")", k.accent, k.quiet), format: None, folder: "Drawings", hidden: true, image: false, says: "Chooses the colour of each bar.".into(), expect: None })?;
        Ok(json!({"solid": {"color": {"expr": pbir::measure(&t.name, &name)}}}))
    }

    fn grid(&self, k: &Skin, size: f64) -> Value {
        grid(self.d, k, size)
    }

    /// Explicit widths, so that a table fills its space instead of huddling in a corner of it.
    fn plan(&self, c: &Chart, w: f64, size: f64) -> Result<Plan> {
        let t = self.t;
        let col = &t.cols[t.find(&c.by)?];
        let main = Metric::parse(t, &c.value)?;
        let names = if c.metrics.is_empty() { vec!["count".to_string(), c.value.clone()] } else { c.metrics.clone() };
        let mut metrics = names.iter().map(|m| Metric::parse(t, m)).collect::<Result<Vec<_>>>()?;
        let px = |s: &str, bold: bool| run(s, &self.d.text, size, bold);
        let word = |s: &str| s.split(' ').map(|w| px(w, false)).fold(0.0, f64::max);
        // Power BI draws pictures in a table up to 150 pixels wide.
        let long = col.levels.iter().take(400).map(|l| px(l, false)).fold(0.0, f64::max) + 18.0;
        // Names come first: a bar can be short, a name cannot be cut.
        let bar = (w * 0.3).min(w - 14.0 - long - 96.0 * metrics.len() as f64).clamp(58.0, 168.0).round();
        let room = w - bar - 14.0;
        let time = col.role == Role::Time;
        let label = if time { "Month".to_string() } else { col.label() };
        let names = col.levels.iter().take(400).map(|l| px(l, false)).fold(word(&label).max(px(&label, false).min(room * 0.2)).max(if time { px("May 2024", false) } else { 0.0 }), f64::max) + 16.0;
        let mut first = names.clamp(64.0, (room * 0.62).max(64.0));
        // A column cannot do without its figures and the longest word of its name.
        let need = |m: &Metric| (px(&m.shown(t), c.totals).max(word(&m.name(t))) + 16.0).max(54.0);
        while metrics.len() > 1 && first + metrics.iter().map(need).sum::<f64>() > room {
            let Some(i) = metrics.iter().rposition(|m| *m != main) else { break };
            metrics.remove(i);
        }
        let needs: Vec<f64> = metrics.iter().map(need).collect();
        let n = needs.len() as f64;
        let even = (room - first) / n;
        let spare = ((room - first - needs.iter().sum::<f64>()) / n).max(0.0);
        let each: Vec<f64> = needs.iter().map(|x| if needs.iter().all(|x| *x <= even) { even.min(190.0) } else { x + spare }.floor()).collect();
        first = (room - each.iter().sum::<f64>()).max(60.0);
        let row = row_height(&self.d.text, size);
        let high = metrics.iter().zip(&each).map(|(m, w)| lines(&m.name(t), &self.d.text, size, w - 12.0, false)).chain([lines(&label, &self.d.text, size, first - 12.0, false)]).max().unwrap_or(1);
        let rows = if time { months(col) } else { col.levels.len() + usize::from(col.missing > 0) };
        Ok(Plan { metrics, first, each, bar, head: 16.5 + high as f64 * (row - 7.0), row, foot: if c.totals { row - 1.0 } else { 0.0 }, rows })
    }

    #[allow(clippy::too_many_arguments)]
    fn table(&mut self, id: &str, r: R, c: &Chart, by: usize, k: &Skin, size: f64, alt: &Live) -> Result<()> {
        let t = self.t;
        let tab = t.name.as_str();
        let name = &pbir::axis(&t.cols[by]);
        let time = t.cols[by].role == Role::Time;
        let label = if time { "Month".to_string() } else { t.cols[by].label() };
        let main = Metric::parse(t, &c.value)?;
        let rank = self.metric(&main)?;
        let Plan { metrics, first, each, bar: wide, head, row, foot, rows } = self.plan(c, r.w, size)?;
        let mut r = r;
        let above = std::mem::take(&mut self.head);
        let head = head + above;
        if self.d.calm() {
            // End on a whole row: half a line of figures looks like a mistake.
            let fits = (((r.h - head - foot) / row).floor().max(1.0) as usize).min(rows);
            r.h = (head + foot + fits as f64 * row + if fits == rows { 8.0 } else { 1.0 }).min(r.h);
        }
        let bar = format!("{} by {} bar{}", cap(&main.name(t)), label.to_lowercase(), if wide < 168.0 { " (small)" } else { "" });
        self.measure(Measure { name: bar.clone(), dax: svg::cell_bar(t, by, &main, (wide as i64 - 18, 14), k), format: None, folder: "Drawings", hidden: true, image: true, says: "Draws a picture on the page.".into(), expect: None })?;
        let mut first_field = pbir::field(&pbir::column(tab, name), tab, name, false);
        first_field["displayName"] = json!(label);
        let mut fields = vec![first_field];
        let mut widths = vec![(format!("{tab}.{name}"), first)];
        for (m, w) in metrics.iter().zip(each) {
            let n = self.metric(m)?;
            widths.push((format!("{tab}.{n}"), w));
            fields.push(pbir::field(&pbir::measure(tab, &n), tab, &n, false));
            if n == rank {
                widths.push((format!("{tab}.{bar}"), wide));
                let mut f = pbir::field(&pbir::measure(tab, &bar), tab, &bar, false);
                f["displayName"] = json!(" ");
                fields.push(f);
            }
        }
        let mut o = self.grid(k, size);
        o["grid"][0]["properties"]["imageWidth"] = num(wide - 18.0);
        o["total"] = one(json!({"totals": yes(c.totals), "fontFamily": typeface(&self.d.text), "fontSize": num(size), "fontColor": paint(&k.ink), "backColor": paint(&k.bg), "bold": yes(true)}));
        o["columnWidth"] = widths.iter().map(|(q, w)| json!({"properties": {"value": num(w.round())}, "selector": {"metadata": q}})).collect();
        // Headers stand over their figures.
        o["columnFormatting"] = widths.iter().skip(1).map(|(q, _)| json!({"properties": {"alignment": text("Right"), "styleHeader": yes(true), "fontColor": paint(&k.ink), "backColor": paint(&k.bg)}, "selector": {"metadata": q}})).collect();
        let order = if time { pbir::column(tab, name) } else { pbir::measure(tab, &rank) };
        let q = json!({"queryState": {"Values": {"projections": fields}}, "sortDefinition": {"sort": [{"field": order, "direction": "Descending"}], "isDefaultSort": false}});
        let alt = self.phrase(&format!("{id}-alt"), alt)?;
        self.place(id, r, "tableEx", Some(q), o, json!({}), vec![], Some(alt));
        Ok(())
    }

    // ---- pieces the layouts share ---------------------------------------------------------------

    /// Title, chart and note in one column of space.
    #[allow(clippy::too_many_arguments)]
    fn panel(&mut self, id: &str, mut a: R, p: &Panel, k: &Skin, title: &Type, head: Option<f64>, size: f64) -> Result<()> {
        if !p.title.is_empty() {
            let (y, h) = self.fit(&p.title, title, a.w, 2, title.size - 3.0)?;
            let r = a.top(head.unwrap_or(h).max(h));
            self.say(&format!("{id}-title"), r, &p.title, &y)?;
            a.top(6.0);
        }
        let mut note = p.note.clone();
        if let (true, "stack", Some(c)) = (note.is_empty(), p.chart.kind.as_str(), p.chart.split.as_ref()) {
            let c = &self.t.cols[self.t.find(c)?];
            if c.yes.is_some() {
                note = format!("Coloured part: {}", crate::data::plain(&c.name)).into();
            }
        }
        if !note.is_empty() {
            let (y, h) = self.fit(&note, &Type::new(&self.d.text, 10.0, &k.soft), a.w, 2, 9.0)?;
            let r = a.bottom(h);
            self.say(&format!("{id}-note"), r, &note, &y)?;
            a.bottom(4.0);
        }
        self.chart(id, a, &p.chart, k, size, &p.title)
    }

    /// Panels side by side, their charts starting on the same line.
    #[allow(clippy::too_many_arguments)]
    fn shelf(&mut self, a: R, panels: &[Panel], from: usize, k: &Skin, title: &Type, gap: f64, ruled: bool, size: f64) -> Result<()> {
        let cols = a.cols(panels.len().max(1), gap);
        let mut head: f64 = 0.0;
        for (p, c) in panels.iter().zip(&cols) {
            head = head.max(self.fit(&p.title, title, c.w, 2, title.size - 3.0)?.1);
        }
        for (i, (p, c)) in panels.iter().zip(&cols).enumerate() {
            if ruled && i > 0 {
                self.fill(&format!("rule-shelf-{i}"), R::new(c.x - gap / 2.0, a.y, 1.0, a.h), &k.line);
            }
            self.panel(&format!("support-{}", from + i), *c, p, k, title, Some(head), size)?;
        }
        Ok(())
    }

    /// Short facts down a column, a hairline between each.
    fn facts(&mut self, a: R, briefs: &[Brief], k: &Skin, big: f64, small: f64) -> Result<()> {
        for (i, (b, slot)) in briefs.iter().zip(a.rows(briefs.len().max(1), 0.0)).enumerate() {
            let mut slot = slot;
            if i > 0 {
                let r = slot.top(1.0);
                self.fill(&format!("rule-fact-{i}"), r, &k.line);
                slot.top(10.0);
            }
            let y = Type::new(&self.d.figures, big, &k.ink).bold();
            self.flow(&format!("fact-{}-figure", i + 1), &mut slot, &b.figure, &y, 1, 12.0, 0.0)?;
            let y = Type::new(&self.d.text, small, &k.soft);
            self.flow(&format!("fact-{}", i + 1), &mut slot, &b.text, &y, 4, 9.0, 0.0)?;
        }
        Ok(())
    }

    /// Facts as lines of a statement: words on the left, figure on the right.
    fn statement(&mut self, a: R, briefs: &[Brief], k: &Skin, size: f64) -> Result<()> {
        for (i, (b, slot)) in briefs.iter().zip(a.rows(briefs.len().max(1), 0.0)).enumerate() {
            let mut slot = slot;
            let r = slot.top(1.0);
            self.fill(&format!("rule-fact-{}", i + 1), r, &k.line);
            let y = Type::new(&self.d.figures, size * 1.5, &k.ink).bold();
            let w = run(&self.words.of(&b.figure)?, &y.family, y.size, true) + 16.0;
            let mut right = slot.right(w.min(slot.w * 0.5));
            right.top(((right.h - tall(1, y.size)) / 2.0).max(0.0));
            self.say(&format!("fact-{}-figure", i + 1), right, &b.figure, &y.right())?;
            let (y, h) = self.fit(&b.text, &Type::new(&self.d.text, size, &k.soft), slot.w, 2, 9.0)?;
            slot.top(((slot.h - h) / 2.0).max(0.0));
            self.say(&format!("fact-{}", i + 1), slot, &b.text, &y)?;
        }
        Ok(())
    }

    /// The source line along the bottom of an area.
    fn foot(&mut self, a: &mut R, k: &Skin) -> Result<()> {
        let s = self.s;
        let (y, h) = self.fit(&s.footnote, &Type::new(&self.d.text, 9.0, &k.soft), a.w, 2, 8.5)?;
        let r = a.bottom(h);
        self.say("footnote", r, &s.footnote, &y)
    }
}

/// Tables without boxes: hairlines between rows and nothing else.
fn grid(d: &Direction, k: &Skin, size: f64) -> Value {
    let font = json!({"fontFamily": typeface(&d.text), "fontSize": num(size)});
    let with = |extra: Value| {
        let mut f = font.clone();
        if let (Value::Object(f), Value::Object(e)) = (&mut f, extra) {
            f.extend(e);
        }
        one(f)
    };
    json!({
        "stylePreset": one(json!({"name": text("None")})),
        "grid": one(json!({"gridVertical": yes(false), "gridHorizontal": yes(true), "gridHorizontalColor": paint(&k.line), "gridHorizontalWeight": num(1.0), "rowPadding": num(3.0), "outlineColor": paint(&k.ink), "outlineWeight": num(1.0), "imageHeight": num(14.0), "imageWidth": num(150.0)})),
        "columnHeaders": with(json!({"fontColor": paint(&k.soft), "backColor": paint(&k.bg), "outline": text("BottomOnly"), "autoSizeColumnWidth": yes(false), "wordWrap": yes(true)})),
        "rowHeaders": with(json!({"fontColor": paint(&k.ink), "backColor": paint(&k.bg), "outline": text("None"), "outlineStyle": num(0.0)})),
        "values": with(json!({"fontColorPrimary": paint(&k.ink), "fontColorSecondary": paint(&k.ink), "backColorPrimary": paint(&k.bg), "backColorSecondary": paint(&k.bg), "outline": text("None")})),
    })
}

// ---- layouts ------------------------------------------------------------------------------------

fn broadsheet(p: &mut Painter) -> Result<()> {
    let (s, d) = (p.s, p.d);
    let k = &d.base;
    let mut a = R::new(0.0, 0.0, d.width, d.height).inset(54.0, 32.0);
    let r = a.top(d.heavy);
    p.fill("rule-top", r, &k.ink);
    a.top(8.0);
    let mut mast = a.top(46.0);
    p.slicers(&mut mast, k, 168.0, 3)?;
    mast.top(12.0);
    p.say("kicker", mast, &s.kicker, &Type::new(&d.text, 12.0, &k.ink).bold())?;
    a.top(4.0);
    let r = a.top(1.0);
    p.fill("rule-mast", r, &k.ink);
    a.top(22.0);

    p.foot(&mut a, k)?;
    a.bottom(8.0);
    let r = a.bottom(1.0);
    p.fill("rule-foot", r, &k.line);
    a.bottom(14.0);

    let low = a.bottom(d.height * 0.265);
    a.bottom(16.0);
    let r = a.bottom(2.0);
    p.fill("rule-low", r, &k.ink);
    a.bottom(20.0);
    p.shelf(low, &s.support[..s.support.len().min(3)], 1, k, &Type::new(&d.display, 14.5, &k.ink).bold(), 48.0, true, 10.5)?;

    if !s.briefs.is_empty() {
        let side = a.side(a.w * (0.2 + 0.05 * d.ratio), !d.flip);
        a.side(26.0, !d.flip);
        let r = a.side(1.0, !d.flip);
        p.fill("rule-side", r, &k.line);
        a.side(30.0, !d.flip);
        p.facts(side, &s.briefs[..s.briefs.len().min(4)], k, 27.0, 12.0)?;
    }
    p.flow("headline", &mut a, &s.headline, &Type::new(&d.display, 44.0, &k.ink), 2, 26.0, 8.0)?;
    p.flow("standfirst", &mut a, &s.standfirst, &Type::new(&d.text, 15.0, &k.soft), 3, 12.0, 20.0)?;
    let mut lead = s.lead.clone();
    if lead.title.source() == s.headline.source() {
        lead.title = Live::default();
    }
    p.panel("lead", a, &lead, k, &Type::new(&d.text, 12.0, &k.ink).bold(), None, 12.5)
}

fn poster(p: &mut Painter) -> Result<()> {
    let (s, d) = (p.s, p.d);
    let (k, f) = (&d.base, &d.field);
    let mut rest = R::new(0.0, 0.0, d.width, d.height);
    let wide = d.width > d.height * 1.15;
    let field = if wide { rest.side(d.width * (0.5 + 0.08 * d.ratio), d.flip) } else { rest.top(d.height * (0.46 + 0.06 * d.ratio)) };
    p.fill("field", field, &f.bg);
    let mut a = field.inset(d.width * 0.042, d.width * 0.034);
    let top = a.top(30.0);
    let words = Type::new(&d.text, 25.0, &f.ink);
    let big = Type::new(&d.figures, 400.0, &f.ink).bold();
    a.top(14.0);
    let face = face(&big.family, true);
    let wide_at_full = face.run(&p.words.of(&s.hero.figure)?) * a.h / face.digit;
    if wide_at_full < a.w * 0.56 {
        // A short number can take the whole height, with the words beside it.
        let figure = a.left(wide_at_full * 1.04);
        a.left(a.w * 0.05);
        let (y, h) = p.fit(&s.hero.text, &words.clone().sized(30.0), a.w, 6, 15.0)?;
        p.giant("hero-figure", figure, &s.hero.figure, &big)?;
        let low = a.bottom(h);
        p.say("hero", low, &s.hero.text, &y)?;
    } else {
        let (y, h) = p.fit(&s.hero.text, &words, a.w, 3, 15.0)?;
        let low = a.bottom(h);
        a.bottom(22.0);
        p.giant("hero-figure", a, &s.hero.figure, &big)?;
        p.say("hero", low, &s.hero.text, &y)?;
    }
    p.say("kicker", top, &s.kicker, &Type::new(&d.text, 12.0, &f.ink))?;

    let mut b = rest.inset(d.width * 0.036, d.width * 0.034);
    p.foot(&mut b, k)?;
    b.bottom(12.0);
    let n = s.briefs.len().min(3);
    if n > 0 {
        let r = b.bottom(n as f64 * 50.0);
        p.statement(r, &s.briefs[..n], k, 11.5)?;
        b.bottom(20.0);
    }
    p.flow("headline", &mut b, &s.headline, &Type::new(&d.display, 25.0, &k.ink), 3, 16.0, 6.0)?;
    p.flow("standfirst", &mut b, &s.standfirst, &Type::new(&d.text, 12.5, &k.soft), 4, 10.5, 18.0)?;
    let mut lead = s.lead.clone();
    lead.title = Live::default();
    p.panel("lead", b, &lead, k, &words, None, 11.5)
}

fn ledger(p: &mut Painter) -> Result<()> {
    let (s, d) = (p.s, p.d);
    let k = &d.base;
    let mut a = R::new(0.0, 0.0, d.width, d.height).inset(40.0, 28.0);
    let mut head = a.top(58.0);
    p.slicers(&mut head, k, 160.0, 3)?;
    head.right(20.0);
    let (y, _) = p.fit(&s.headline, &Type::new(&d.display, 20.0, &k.ink).bold(), head.w, 2, 13.0)?;
    p.say("headline", head, &s.headline, &y)?;
    a.top(8.0);
    let r = a.top(d.heavy.min(3.0));
    p.fill("rule-top", r, &k.ink);
    p.foot(&mut a, k)?;
    a.bottom(10.0);

    a.top(16.0);
    let mut side = a.side(a.w * (0.2 + 0.03 * d.ratio), d.flip);
    a.side(34.0, d.flip);
    p.flow("standfirst", &mut side, &s.standfirst, &Type::new(&d.text, 11.5, &k.ink), 7, 10.0, 14.0)?;
    let n = s.briefs.len().min(6);
    if n > 0 {
        let r = side.top(n as f64 * 54.0);
        p.statement(r, &s.briefs[..n], k, 10.5)?;
        side.top(18.0);
    }
    let mut extra: Vec<Panel> = s.support.iter().take(3).cloned().collect();
    let title = Type::new(&d.text, 11.5, &k.ink).bold();
    let mut lead = s.lead.clone();
    if lead.chart.kind == "dots" {
        // At this size a hundred dots is texture; a pair of bars says the same thing.
        lead.chart.kind = "bars".into();
        lead.chart.highlight.get_or_insert("max".into());
    }
    extra.insert(0, lead);
    if side.h > 130.0 {
        let last = extra.pop().expect("the lead was just added");
        p.panel("support-side", side, &last, k, &title, None, 9.5)?;
    }
    match &s.table {
        Some(table) => {
            let low = a.bottom(d.height * 0.245);
            a.bottom(30.0);
            p.panel("table", a, table, k, &title, None, 10.0)?;
            p.shelf(low, &extra[..extra.len().min(3)], 1, k, &title, 34.0, false, 9.5)
        }
        None => p.shelf(a, &extra[..extra.len().min(3)], 1, k, &title, 34.0, false, 10.0),
    }
}

fn duel(p: &mut Painter) -> Result<()> {
    let (t, s, d) = (p.t, p.s, p.d);
    let Some((col, a, b)) = &s.versus else { bail!("a duel needs \"versus\": [column, first group, second group]") };
    let by = t.find(col)?;
    let pair = (t.level(by, a)?, t.level(by, b)?);
    let (r, l) = (&d.base, &d.field);
    let spine = 92.0;
    let mid = d.width / 2.0;
    let edge = 48.0;
    p.fill("field", R::new(0.0, 0.0, mid - spine, d.height), &l.bg);

    let top = d.height * 0.235;
    let mut left = R::new(edge, 34.0, mid - spine - 2.0 * edge, top - 34.0);
    let mut right = R::new(mid + spine, 34.0, mid - spine - edge, top - 34.0);
    p.flow("kicker", &mut left, &s.kicker, &Type::new(&d.text, 11.5, &l.soft), 1, 10.0, 10.0)?;
    p.flow("headline", &mut left, &s.headline, &Type::new(&d.display, 31.0, &l.ink), 3, 18.0, 0.0)?;
    let mut bar = right.top(48.0);
    p.slicers(&mut bar, r, 150.0, 2)?;
    right.top(12.0);
    p.flow("standfirst", &mut right, &s.standfirst, &Type::new(&d.text, 14.5, &r.ink), 5, 11.0, 0.0)?;

    let names = d.height * 0.075;
    let (na, nb) = (cap(&who(&t.cols[by], a)), cap(&who(&t.cols[by], b)));
    let y = Type::new(&d.display, 27.0, &l.ink).bold();
    p.say("group-first", R::new(edge, top + 8.0, mid - spine - edge - 12.0, names), &na.as_str().into(), &y.clone().right())?;
    p.say("group-second", R::new(mid + spine, top + 8.0, mid - spine - edge, names), &nb.as_str().into(), &Type { color: r.ink.clone(), ..y })?;

    let mut metrics = vec![];
    for m in &s.lead.chart.metrics {
        metrics.push(Metric::parse(t, m)?);
    }
    if metrics.is_empty() {
        metrics.push(Metric::Count);
        metrics.extend((0..t.cols.len()).filter(|&i| t.cols[i].role == Role::Amount).take(1).map(Metric::Avg));
        let m = Metric::parse(t, &s.lead.chart.value)?;
        if !metrics.contains(&m) {
            metrics.push(m);
        }
        for i in (0..t.cols.len()).filter(|&i| t.cols[i].role == Role::Flag) {
            let m = Metric::parse(t, &format!("rate:{}", t.cols[i].name))?;
            let twin = metrics.iter().any(|o| matches!(o, Metric::Rate(c, _) if one_to_one(&t.cols[*c], &t.cols[i])));
            if metrics.len() < 5 && !twin {
                metrics.push(m);
            }
        }
        if metrics.len() < 5 {
            metrics.extend((0..t.cols.len()).filter(|&i| t.cols[i].role == Role::Score).take(1).map(Metric::Avg));
        }
    }
    for m in &metrics {
        p.metric(m)?;
    }
    let y0 = top + 8.0 + names;
    let tall = d.height * 0.385;
    let dax = svg::duel(t, by, pair, &metrics, (d.width as i64, tall as i64), spine as i64, l, r, &d.figures, &d.text);
    p.picture("duel", R::new(0.0, y0, d.width, tall), dax, &s.headline)?;

    // The same chart twice, once for each side.
    let y1 = y0 + tall + 18.0;
    let low = d.height - y1 - 62.0;
    let pick = s.support.iter().find(|x| t.find(&x.chart.by).is_ok_and(|c| c != by) && ["bars", "columns"].contains(&x.chart.kind.as_str()));
    if let Some(x) = pick {
        for (id, level, name, k, x0) in [("first", a, &na, l, edge), ("second", b, &nb, r, mid + spine)] {
            let mut c = x.clone();
            c.chart.only = Some(format!("{col}={level}"));
            c.note = Live::default();
            c.title = format!("{name}: {} by {}", Metric::parse(t, &c.chart.value)?.name(t).to_lowercase(), crate::data::plain(&c.chart.by)).into();
            p.panel(&format!("side-{id}"), R::new(x0, y1, mid - spine - 2.0 * edge + if id == "second" { edge } else { 0.0 }, low), &c, k, &Type::new(&d.text, 12.0, &k.ink).bold(), None, 10.5)?;
        }
    }
    p.foot(&mut R::new(mid + spine, d.height - 60.0, mid - spine - edge, 44.0), r)
}

fn atlas(p: &mut Painter) -> Result<()> {
    let (t, s, d) = (p.t, p.s, p.d);
    let k = &d.base;
    let mut a = R::new(0.0, 0.0, d.width, d.height).inset(48.0, 42.0);
    let mut guide = a.side(a.w * (0.2 + 0.05 * d.ratio), d.flip);
    a.side(52.0, d.flip);
    p.flow("kicker", &mut guide, &s.kicker, &Type::new(&d.text, 11.0, &k.soft), 1, 9.0, 12.0)?;
    p.flow("headline", &mut guide, &s.headline, &Type::new(&d.display, 25.0, &k.ink).bold(), 6, 15.0, 10.0)?;
    p.flow("standfirst", &mut guide, &s.standfirst, &Type::new(&d.text, 12.0, &k.soft), 8, 10.0, 22.0)?;
    let (y, h) = p.fit(&s.footnote, &Type::new(&d.text, 9.0, &k.soft), guide.w, 5, 8.5)?;
    let r = guide.bottom(h);
    p.say("footnote", r, &s.footnote, &y)?;
    guide.bottom(14.0);
    for (i, f) in s.filters.iter().take(3).enumerate().rev() {
        let r = guide.bottom(52.0);
        p.slicer(&format!("filter-{}", i + 1), r, f, k)?;
        guide.bottom(8.0);
    }
    guide.bottom(16.0);
    let n = s.briefs.len().min((guide.h / 84.0) as usize).min(4);
    if n > 0 {
        let r = guide.top(n as f64 * 92.0);
        p.facts(r, &s.briefs[..n], k, 21.0, 11.0)?;
    }

    let title = Type::new(&d.text, 13.0, &k.ink).bold();
    // A wide grouping makes a landscape of its own along the bottom.
    let wide = t.cols.iter().find(|c| c.groups() && (14..=60).contains(&c.levels.len()) && c.name != s.lead.chart.by);
    if let Some(c) = wide {
        let value = (0..t.cols.len()).find(|&i| t.cols[i].role == Role::Amount).map(|i| Metric::Avg(i).key(t)).unwrap_or("count".into());
        let name = Metric::parse(t, &value)?.name(t);
        let x = Panel { title: format!("{name}: each dot is one {}", crate::data::plain(&c.name)).into(), note: Live::default(), chart: Chart { kind: "strip".into(), by: c.name.clone(), value, ..Default::default() } };
        let r = a.bottom(d.height * 0.2);
        p.panel("strip", r, &x, k, &title, None, 10.5)?;
        a.bottom(26.0);
    }
    let low = a.bottom(a.h * 0.46);
    a.bottom(28.0);
    let mut lead = s.lead.clone();
    if lead.title.source() == s.headline.source() {
        lead.title = Live::default();
    }
    p.panel("lead", a, &lead, k, &title, None, 12.0)?;
    p.shelf(low, &s.support[..s.support.len().min(3)], 1, k, &title, 46.0, false, 10.5)
}

fn memo(p: &mut Painter) -> Result<()> {
    let (s, d) = (p.s, p.d);
    let k = &d.base;
    let mut a = R::new(0.0, 0.0, d.width, d.height).inset(70.0, 58.0);
    let mut head = a.top(52.0);
    p.slicers(&mut head, k, 150.0, 2)?;
    head.top(10.0);
    p.say("kicker", head, &s.kicker, &Type::new(&d.text, 12.0, &k.soft))?;
    a.top(10.0);
    p.flow("headline", &mut a, &s.headline, &Type::new(&d.display, 34.0, &k.ink), 3, 22.0, 12.0)?;
    p.foot(&mut a, k)?;
    a.bottom(14.0);

    // Facts sit in the margin, beside the figures they belong to.
    let mut margin = a.side(a.w * 0.2, d.flip);
    a.side(40.0, d.flip);
    p.flow("standfirst", &mut a, &s.standfirst, &Type::new(&d.text, 14.0, &k.ink), 5, 11.5, 22.0)?;
    margin.top(4.0);
    let n = s.briefs.len().min(5);
    if n > 0 {
        let r = margin.top((n as f64 * 118.0).min(margin.h));
        p.facts(r, &s.briefs[..n], k, 20.0, 11.0)?;
    }
    let title = Type::new(&d.display, 13.0, &k.ink).bold();
    let number = |i: usize, x: &Panel| -> Panel {
        let mut x = x.clone();
        x.title = match x.title.clone() {
            Live::Plain(s) => Live::Plain(format!("Figure {i}. {s}")),
            Live::Guarded { text, when, otherwise } => Live::Guarded { text: format!("Figure {i}. {text}"), when, otherwise: otherwise.map(|o| format!("Figure {i}. {o}")) },
        };
        x
    };
    let mut rest: Vec<Panel> = s.support.iter().take(3).enumerate().map(|(i, x)| number(i + 2, x)).collect();
    let r = a.top(a.h * 0.36);
    p.panel("lead", r, &number(1, &s.lead), k, &title, None, 11.5)?;
    a.top(30.0);
    if rest.len() == 3 {
        let last = rest.pop().expect("there are three");
        let r = a.bottom(a.h * 0.46);
        p.panel("support-3", r, &last, k, &title, None, 11.0)?;
        a.bottom(30.0);
    }
    p.shelf(a, &rest, 1, k, &title, 36.0, false, 10.5)
}

// ---- the whole report ---------------------------------------------------------------------------

/// The theme makes anything a person adds later match the page.
pub fn theme(d: &Direction) -> Value {
    let k = &d.base;
    let solid = |h: &str| json!({"solid": {"color": h}});
    let class = |family: &str, size: f64, color: &str| json!({"fontFace": family, "fontSize": size, "color": color});
    json!({
        "name": d.name, "dataColors": d.data, "background": k.bg, "foreground": k.ink, "tableAccent": k.accent,
        "foregroundNeutralSecondary": k.soft, "backgroundLight": k.bg, "backgroundNeutral": k.line, "maximum": k.accent, "minimum": k.bg,
        "textClasses": {"callout": class(&d.figures, 28.0, &k.ink), "title": class(&d.display, 14.0, &k.ink), "header": class(&d.text, 12.0, &k.ink), "label": class(&d.text, 10.0, &k.ink)},
        "visualStyles": {"*": {"*": {
            "background": [{"show": false}], "border": [{"show": false}], "dropShadow": [{"show": false}],
            "title": [{"show": true, "fontFamily": d.display, "fontSize": 14, "fontColor": solid(&k.ink), "titleWrap": true}],
            "outspacePane": [{"backgroundColor": solid(&k.bg), "foregroundColor": solid(&k.ink), "fontFamily": d.text}],
        }}},
    })
}

/// How well a layout suits this table and this story, 0 to 1. Zero means it cannot be drawn.
pub fn suits(kind: &str, t: &Table, s: &Story) -> f64 {
    let levels = t.find(&s.lead.chart.by).map(|i| t.cols[i].levels.len()).unwrap_or(0);
    let timed = t.cols.iter().any(|c| c.role == Role::Time);
    match kind {
        "executive" => 0.8,
        "mosaic" | "columns" if s.support.len() < 2 => 0.0,
        "mosaic" => 0.86,
        "columns" => 0.82,
        "sidebar" => 0.84,
        "analyst" => 0.6 + 0.08 * s.filters.len().min(4) as f64,
        "briefing" => {
            if timed {
                0.75
            } else {
                0.85
            }
        }
        "scorecard" => {
            if s.table.is_some() {
                0.8
            } else {
                0.0
            }
        }
        "duel" if s.versus.is_none() => 0.0,
        "duel" => {
            if levels == 2 {
                1.0
            } else {
                0.35
            }
        }
        "poster" => {
            if s.hero.figure.source().contains("where") {
                0.9
            } else {
                0.35
            }
        }
        "ledger" => {
            if s.table.is_some() {
                0.85
            } else {
                0.3
            }
        }
        "broadsheet" => 0.55 + 0.12 * s.support.len().min(3) as f64,
        "atlas" => {
            if t.cols.iter().any(|c| c.role == Role::Time) || levels > 4 {
                0.85
            } else {
                0.5
            }
        }
        _ => 0.65,
    }
}

pub fn build(words: &Words, s: &Story, d: &Direction) -> Result<Report> {
    let t = words.t;
    let mut p = Painter { page: PAGE.into(), from: -1.0, frame: None, head: 0.0, says: None, named: vec![], words, t, s, d, visuals: vec![], measures: vec![] };
    let mut rooms = vec![];
    match d.archetype.as_str() {
        "broadsheet" => broadsheet(&mut p)?,
        "poster" => poster(&mut p)?,
        "ledger" => ledger(&mut p)?,
        "duel" => duel(&mut p)?,
        "atlas" => atlas(&mut p)?,
        "memo" => memo(&mut p)?,
        _ if d.calm() => rooms = pro::paint(&mut p)?,
        other => bail!("there is no layout called \"{other}\"; use one of: {}", crate::style::ALL.join(", ")),
    }
    if rooms.is_empty() {
        let title = words.of(&s.kicker)?;
        rooms.push((PAGE.into(), if title.is_empty() { t.name.clone() } else { title }));
    }
    let mut files = pbir::frame(&rooms, (d.width, d.height), if d.calm() { &d.field.bg } else { &d.base.bg }, theme(d));
    files.extend(p.visuals);
    let mut measures = p.measures;
    let rank = |m: &Measure| ["Figures", "Live text", "Drawings"].iter().position(|f| *f == m.folder);
    measures.sort_by_key(rank);
    Ok(Report { files, measures })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::insight::study;
    use crate::style::{make, ALL};

    /// Nothing may leave the page, vanish, or cover something a reader needs, in any style.
    #[test]
    fn every_layout_keeps_its_elements_apart() {
        let mut t = crate::live::tests::shop();
        let st = study(&mut t);
        let s = Story::with(&mut t, &st, None).unwrap();
        let w = Words::new(&t);
        for kind in ALL {
            for seed in 0..60 {
                let d = make(kind, "retail", seed);
                let r = build(&w, &s, &d).unwrap();
                let mut boxes: Vec<(String, R)> = vec![];
                for (path, v) in r.files.iter().filter(|f| f.0.ends_with("visual.json")) {
                    let g = |k: &str| v["position"][k].as_f64().unwrap();
                    let b = R::new(g("x"), g("y"), g("width"), g("height"));
                    let id = v["name"].as_str().unwrap().to_string();
                    assert!(b.x + b.w <= d.width + 0.6 && b.y + b.h <= d.height + 0.6, "{} {path} leaves the page", d.id);
                    assert!(b.w >= 1.0 && b.h >= 1.0, "{} {id} has no size: {b:?}", d.id);
                    let kind = v["visual"]["visualType"].as_str().unwrap();
                    let words = v["visual"]["objects"].get("text").is_some();
                    if !["shape", "slicer"].contains(&kind) {
                        assert!(b.w >= 120.0 && b.h >= 60.0, "{} {id} is too small to read: {b:?}", d.id);
                    }
                    // The giant figure's box is mostly air; fields are meant to lie under things.
                    if (kind != "shape" || words) && id != "hero-figure" {
                        boxes.push((path.split('/').nth(2).unwrap_or("").to_string() + "/" + &id, b));
                    }
                }
                for (i, (n, a)) in boxes.iter().enumerate() {
                    for (m, b) in &boxes[i + 1..] {
                        let dx = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
                        let dy = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
                        let apart = n.split('/').next() != m.split('/').next();
                        assert!(apart || dx < 2.0 || dy < 2.0, "{}: {n} {a:?} and {m} {b:?} overlap", d.id);
                    }
                }
                let names: std::collections::HashSet<_> = r.measures.iter().map(|m| m.name.to_lowercase()).collect();
                assert_eq!(names.len(), r.measures.len(), "{} repeats a measure name", d.id);
            }
        }
    }
}
