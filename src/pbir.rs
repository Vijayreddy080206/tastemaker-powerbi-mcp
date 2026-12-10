//! The file formats Power BI reads: report pages (PBIR, JSON) and the data model (TMDL, text).
use crate::data::{Kind, Role, Table};
use crate::live::dq;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const SCHEMA: &str = "https://developer.microsoft.com/json-schemas/fabric/item/report/definition";

// ---- values -------------------------------------------------------------------------------------

pub fn text(v: &str) -> Value {
    json!({"expr": {"Literal": {"Value": format!("'{}'", v.replace('\'', "''"))}}})
}

pub fn num(v: f64) -> Value {
    json!({"expr": {"Literal": {"Value": format!("{v}D")}}})
}

pub fn yes(v: bool) -> Value {
    json!({"expr": {"Literal": {"Value": v.to_string()}}})
}

pub fn paint(hex: &str) -> Value {
    json!({"solid": {"color": text(hex)}})
}

/// A typeface. The DIN that comes with Power BI goes by another name inside visuals.
pub fn font(family: &str) -> Value {
    text(if family == "DIN" { "wf_standard-font, helvetica, arial, sans-serif" } else { family })
}

/// A formatting object with a single entry, the common case.
pub fn one(properties: Value) -> Value {
    json!([{"properties": properties}])
}

pub fn column(table: &str, name: &str) -> Value {
    json!({"Column": {"Expression": {"SourceRef": {"Entity": table}}, "Property": name}})
}

pub fn measure(table: &str, name: &str) -> Value {
    json!({"Measure": {"Expression": {"SourceRef": {"Entity": table}}, "Property": name}})
}

/// One field in a visual's query.
pub fn field(f: &Value, table: &str, name: &str, active: bool) -> Value {
    let mut p = json!({"field": f, "queryRef": format!("{table}.{name}"), "nativeQueryRef": name});
    if active {
        p["active"] = json!(true);
    }
    p
}

/// Every data point of a visual, for formatting that a measure decides.
pub fn each() -> Value {
    json!({"data": [{"dataViewWildcard": {"matchingOption": 1}}]})
}

/// A value of a column as the query language writes it.
pub fn literal(t: &Table, col: usize, level: usize) -> String {
    let c = &t.cols[col];
    if c.kind == Kind::Text {
        format!("'{}'", c.levels[level].replace('\'', "''"))
    } else {
        format!("{}L", c.levels[level])
    }
}

/// "Only rows where column is this value", on one visual.
pub fn filter_only(t: &Table, id: &str, col: usize, level: usize) -> Value {
    let name = &t.cols[col].name;
    let inner = json!({"Column": {"Expression": {"SourceRef": {"Source": "t"}}, "Property": name}});
    json!({"name": format!("only_{id}"), "field": column(&t.name, name), "type": "Categorical", "howCreated": "User",
        "filter": {"Version": 2, "From": [{"Name": "t", "Entity": t.name, "Type": 0}],
            "Where": [{"Condition": {"In": {"Expressions": [inner], "Values": [[{"Literal": {"Value": literal(t, col, level)}}]]}}}]}})
}

/// "Not the rows where this is empty", on one visual.
pub fn filter_filled(table: &str, id: &str, col: &str, words: bool) -> Value {
    let c = json!({"Column": {"Expression": {"SourceRef": {"Source": "t"}}, "Property": col}});
    let mut none = vec![json!([{"Literal": {"Value": "null"}}])];
    if words {
        none.push(json!([{"Literal": {"Value": "''"}}]));
    }
    json!({"name": format!("filled_{id}"), "field": column(table, col), "type": "Categorical", "howCreated": "User",
        "filter": {"Version": 2, "From": [{"Name": "t", "Entity": table, "Type": 0}],
            "Where": [{"Condition": {"Not": {"Expression": {"In": {"Expressions": [c], "Values": none}}}}}]}})
}

/// "Only the n largest groups by this measure", on one visual.
pub fn filter_top(table: &str, id: &str, col: &str, by: &str, n: usize) -> Value {
    let c = json!({"Column": {"Expression": {"SourceRef": {"Source": "t"}}, "Property": col}});
    let mut picked = c.clone();
    picked["Name"] = json!("field");
    json!({"name": format!("top_{id}"), "field": column(table, col), "type": "TopN", "howCreated": "Auto",
        "filter": {"Version": 2,
            "From": [{"Name": "subquery", "Type": 2, "Expression": {"Subquery": {"Query": {"Version": 2,
                "From": [{"Name": "t", "Entity": table, "Type": 0}], "Select": [picked],
                "OrderBy": [{"Direction": 2, "Expression": {"Measure": {"Expression": {"SourceRef": {"Source": "t"}}, "Property": by}}}], "Top": n}}}},
                {"Name": "t", "Entity": table, "Type": 0}],
            "Where": [{"Condition": {"In": {"Expressions": [c], "Table": {"SourceRef": {"Source": "subquery"}}}}}]}})
}

// ---- report -------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Measure {
    pub name: String,
    pub dax: String,
    pub format: Option<String>,
    pub folder: &'static str,
    pub hidden: bool,
    /// Returns a picture (an SVG) rather than a number.
    pub image: bool,
    /// What it is, for the people who find it in the model.
    pub says: String,
    /// What it should come to with no filters, worked out from the file.
    pub expect: Option<String>,
}

/// A report as the files it is made of: paths below the .Report folder and their contents.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub files: Vec<(String, Value)>,
    pub measures: Vec<Measure>,
}

pub fn visual_path(page: &str, id: &str) -> String {
    format!("definition/pages/{page}/visuals/{id}/visual.json")
}

pub fn visual_schema() -> String {
    format!("{SCHEMA}/visualContainer/2.9.0/schema.json")
}

/// The files around the visuals, for pages given as (id, title). `theme` is the custom theme document.
pub fn frame(pages: &[(String, String)], (w, h): (f64, f64), bg: &str, theme: Value) -> Vec<(String, Value)> {
    let at = json!({"visual": "1.8.95", "report": "2.0.95", "page": "1.3.95"});
    let fill = |hex: &str| one(json!({"color": paint(hex), "transparency": num(0.0)}));
    let order: Vec<&String> = pages.iter().map(|p| &p.0).collect();
    let mut out = vec![
        ("definition/version.json".into(), json!({"$schema": format!("{SCHEMA}/versionMetadata/1.0.0/schema.json"), "version": "2.0.0"})),
        (
            "definition/report.json".into(),
            json!({"$schema": format!("{SCHEMA}/report/3.3.0/schema.json"),
                "themeCollection": {"customTheme": {"name": "tastemaker.json", "reportVersionAtImport": at, "type": "RegisteredResources"}},
                // The filter pane starts closed: the page is the report, not the plumbing beside it.
                "objects": {"outspacePane": one(json!({"expanded": yes(false), "visible": yes(false)}))},
                "resourcePackages": [{"name": "RegisteredResources", "type": "RegisteredResources", "items": [{"name": "tastemaker.json", "path": "tastemaker.json", "type": "CustomTheme"}]}],
                "settings": {"useStylableVisualContainerHeader": true, "exportDataMode": "AllowSummarized", "defaultDrillFilterOtherVisuals": true, "allowChangeFilterTypes": true, "useEnhancedTooltips": true}}),
        ),
        ("definition/pages/pages.json".into(), json!({"$schema": format!("{SCHEMA}/pagesMetadata/1.0.0/schema.json"), "pageOrder": order, "activePageName": order.first()})),
        ("StaticResources/RegisteredResources/tastemaker.json".into(), theme),
    ];
    for (id, title) in pages {
        out.push((
            format!("definition/pages/{id}/page.json"),
            json!({"$schema": format!("{SCHEMA}/page/2.1.0/schema.json"), "name": id, "displayName": title, "displayOption": "FitToPage", "height": h, "width": w,
                "objects": {"background": fill(bg), "outspace": fill(bg)}}),
        ));
    }
    out
}

/// Reads a report folder back into the same shape. Files that are not JSON are skipped.
pub fn read_report(dir: &Path) -> Result<Report> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, Value)>) -> Result<()> {
        for e in std::fs::read_dir(dir).with_context(|| format!("cannot read {}", dir.display()))? {
            let p = e?.path();
            if p.is_dir() {
                walk(&p, root, out)?;
            } else if p.extension().is_some_and(|x| x == "json") && !p.to_string_lossy().contains("BaseThemes") {
                let bytes = std::fs::read(&p)?;
                let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
                if let Ok(v) = serde_json::from_slice(bytes) {
                    let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                    out.push((rel, v));
                }
            }
        }
        Ok(())
    }
    let mut files = vec![];
    walk(dir, dir, &mut files)?;
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(Report { files, measures: vec![] })
}

/// The report folder of a .pbip file, or the folder itself.
pub fn report_dir(path: &Path) -> Result<PathBuf> {
    if path.is_dir() {
        return Ok(path.to_path_buf());
    }
    let v: Value = serde_json::from_slice(&std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?)?;
    let rel = v["artifacts"][0]["report"]["path"].as_str().context("this .pbip names no report")?;
    Ok(path.parent().unwrap_or(Path::new(".")).join(rel))
}

// ---- model --------------------------------------------------------------------------------------

/// The hidden column that keeps seasons or sizes in their natural order.
pub fn order_column(name: &str) -> String {
    format!("{name} (order)")
}

/// Words need a hidden column to keep their order; numbers sort themselves.
pub fn sorted_apart(c: &crate::data::Column) -> bool {
    c.role == Role::Ordinal && c.kind == Kind::Text
}

/// The first day of each row's month, for charts over time.
pub fn month_column(name: &str) -> String {
    format!("{name} (month)")
}

/// The column a chart groups by: dates are grouped by month.
pub fn axis(c: &crate::data::Column) -> String {
    if c.role == Role::Time {
        month_column(&c.name)
    } else {
        c.name.clone()
    }
}

/// The columns to write. One that was worked out here is left out if nothing in the report uses it.
fn wanted<'a>(t: &'a Table, r: &Report) -> Vec<&'a crate::data::Column> {
    let used = |name: &str| {
        let (quote, bracket) = (json!(name).to_string(), crate::live::cq(name));
        r.measures.iter().any(|m| m.dax.contains(&bracket)) || r.files.iter().any(|f| f.0.ends_with("visual.json") && f.1.to_string().contains(&quote))
    };
    t.cols.iter().filter(|c| c.made.is_none() || used(&c.name)).collect()
}

fn quoted(name: &str) -> String {
    format!("'{}'", name.replace('\'', "''"))
}

fn table_tmdl(t: &Table, cols: &[&crate::data::Column], measures: &[Measure]) -> String {
    let mut o = format!("table {}\n", quoted(&t.name));
    for m in measures {
        o += "\n";
        if !m.says.is_empty() {
            o += &format!("\t/// {}\n", m.says);
        }
        if m.dax.contains('\n') {
            o += &format!("\tmeasure {} = ```\n", quoted(&m.name));
            for l in m.dax.lines() {
                o += &format!("\t\t\t{l}\n");
            }
            o += "\t\t\t```\n";
        } else {
            o += &format!("\tmeasure {} = {}\n", quoted(&m.name), m.dax);
        }
        if let Some(f) = &m.format {
            o += &format!("\t\tformatString: {f}\n");
        }
        if m.hidden {
            o += "\t\tisHidden\n";
        }
        o += &format!("\t\tdisplayFolder: {}\n", m.folder);
        if m.image {
            o += "\t\tdataCategory: ImageUrl\n";
        }
    }
    for c in cols {
        let (kind, format) = match c.kind {
            Kind::Int => ("int64", Some("0")),
            Kind::Float => ("double", None),
            Kind::Date => ("dateTime", Some("yyyy-mm-dd")),
            Kind::Text => ("string", None),
        };
        o += &format!("\n\tcolumn {}\n\t\tdataType: {kind}\n", quoted(&c.name));
        if let Some(f) = format {
            o += &format!("\t\tformatString: {f}\n");
        }
        // Totals come from the named measures; adding up ages by accident helps nobody.
        o += &format!("\t\tsummarizeBy: none\n\t\tsourceColumn: {}\n", c.source);
        if sorted_apart(c) {
            o += &format!("\t\tsortByColumn: {}\n", quoted(&order_column(&c.name)));
            o += &format!("\n\tcolumn {0}\n\t\tdataType: int64\n\t\tisHidden\n\t\tsummarizeBy: none\n\t\tsourceColumn: {1}\n", quoted(&order_column(&c.name)), order_column(&c.name));
        }
        if c.kind == Kind::Date {
            o += &format!("\n\tcolumn {0}\n\t\tdataType: dateTime\n\t\tformatString: mmm yyyy\n\t\tsummarizeBy: none\n\t\tsourceColumn: {1}\n", quoted(&month_column(&c.name)), month_column(&c.name));
        }
    }
    o += &format!("\n\tpartition {} = m\n\t\tmode: import\n\t\tsource =\n", quoted(&t.name));
    for l in query(t, cols).lines() {
        o += &format!("\t\t\t\t{l}\n");
    }
    o
}

/// The parameter that says where the data is, so that a colleague can point the report to their own copy.
const FILE: &str = "Data file";

/// The Power Query that loads the file.
fn query(t: &Table, cols: &[&crate::data::Column]) -> String {
    let path = format!("#{}", dq(FILE));
    let mut steps = match &t.sheet {
        Some(s) => vec![format!("Source = Excel.Workbook(File.Contents({path}), null, true),"), format!("Sheet = Source{{[Item={}, Kind=\"Sheet\"]}}[Data],", dq(s)), "Head = Table.PromoteHeaders(Sheet, [PromoteAllScalars=true]),".into()],
        None => {
            let d = if t.delimiter == '\t' { "#(tab)".to_string() } else { t.delimiter.to_string() };
            vec![format!("Source = Csv.Document(File.Contents({path}), [Delimiter={}, Encoding={}, QuoteStyle=QuoteStyle.Csv]),", dq(&d), if t.utf8 { 65001 } else { 1252 }), "Head = Table.PromoteHeaders(Source, [PromoteAllScalars=true]),".into()]
        }
    };
    let kind = |k: Kind| match k {
        Kind::Int => "Int64.Type",
        Kind::Float => "type number",
        Kind::Date => "type date",
        Kind::Text => "type text",
    };
    let types: Vec<String> = cols.iter().filter(|c| c.made.is_none()).map(|c| format!("{{{}, {}}}", dq(&c.source), if c.messy { "type text" } else { kind(c.kind) })).collect();
    let culture = if t.cols.iter().any(|c| c.dmy) { "en-GB" } else { "en-US" };
    steps.push(format!("Typed = Table.TransformColumnTypes(Head, {{{}}}, \"{culture}\"),", types.join(", ")));
    let gaps: Vec<String> = cols.iter().filter(|c| c.kind != Kind::Text && c.made.is_none() && !c.messy).map(|c| format!("{{{}, null}}", dq(&c.source))).collect();
    let mut last = "Typed".to_string();
    if !gaps.is_empty() {
        steps.push(format!("Gaps = Table.ReplaceErrorValues(Typed, {{{}}}),", gaps.join(", ")));
        last = "Gaps".into();
    }
    // Signs are taken off, stray words become empty, and spaces around words go: the next file may have them.
    let tidy: Vec<String> = cols
        .iter()
        .filter(|c| c.made.is_none())
        .filter_map(|c| match (c.messy, c.kind) {
            (true, k) => Some(format!("{{{}, each try Number.FromText(Text.Remove(Text.Replace(Text.From(_, \"en-US\"), \"Rs.\", \"\"), {{\"\u{20b9}\", \"$\", \"\u{20ac}\", \"\u{a3}\", \"%\", \",\", \" \", \"R\", \"s\"}}), \"en-US\") otherwise null, {}}}", dq(&c.source), kind(k))),
            (_, Kind::Text) => Some(format!("{{{}, Text.Trim, type text}}", dq(&c.source))),
            _ => None,
        })
        .collect();
    if !tidy.is_empty() {
        steps.push(format!("Tidy = Table.TransformColumns({last}, {{{}}}),", tidy.join(", ")));
        last = "Tidy".into();
    }
    for (i, c) in cols.iter().enumerate() {
        if let Some(m) = &c.made {
            steps.push(format!("Made{i} = Table.AddColumn({last}, {}, each {m}, {}),", dq(&c.name), kind(c.kind)));
            last = format!("Made{i}");
        }
        let added = if sorted_apart(c) {
            let levels: Vec<String> = c.levels.iter().map(|l| dq(l)).collect();
            Some(format!("Table.AddColumn({last}, {}, each List.PositionOf({{{}}}, Record.Field(_, {})), Int64.Type)", dq(&order_column(&c.name)), levels.join(", "), dq(&c.source)))
        } else if c.kind == Kind::Date {
            Some(format!("Table.AddColumn({last}, {}, each Date.StartOfMonth(Record.Field(_, {})), type date)", dq(&month_column(&c.name)), dq(&c.source)))
        } else {
            None
        };
        if let Some(a) = added {
            last = format!("Step{i}");
            steps.push(format!("{last} = {a},"));
        }
    }
    if let Some(s) = steps.last_mut() {
        s.pop();
    }
    format!("let\n    {}\nin\n    {last}", steps.join("\n    "))
}

/// Writes a complete project: the data model, the report, and the .pbip that opens both.
pub fn write_project(dir: &Path, name: &str, t: &Table, r: &Report) -> Result<PathBuf> {
    let longest = r.files.iter().map(|f| f.0.len()).max().unwrap_or(0) + name.len() + 12;
    if dir.to_string_lossy().len() + longest > 250 {
        anyhow::bail!("{} is too deep: Power BI cannot open files whose path is longer than 259 characters. Choose a shorter folder, such as C:\\Reports", dir.display());
    }
    let save = |rel: String, body: String| -> Result<()> {
        let p = dir.join(&rel);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(&p, body).with_context(|| format!("cannot write {}", p.display()))
    };
    let (model, report) = (format!("{name}.SemanticModel"), format!("{name}.Report"));
    // Anything left from an earlier build, or added by Power BI since, would contradict the new files: a language
    // file of the old model is enough to keep the new one from opening.
    let before: Vec<_> = [&model, &report].iter().map(|f| dir.join(f)).filter(|f| f.exists()).collect();
    if !before.is_empty() && !dir.join(format!("{name}.tastemaker.json")).exists() {
        anyhow::bail!("there already is a report called {name} in that folder, and it was not built here. Choose another name");
    }
    for old in before.iter().flat_map(|f| ["definition", "StaticResources", ".pbi"].map(|x| f.join(x))).filter(|f| f.exists()) {
        std::fs::remove_dir_all(&old).with_context(|| format!("cannot replace {}. If the report is open in Power BI Desktop, close it first", old.display()))?;
    }
    let pretty = |v: &Value| serde_json::to_string_pretty(v).unwrap_or_default();
    save(format!("{model}/definition.pbism"), pretty(&json!({"$schema": "https://developer.microsoft.com/json-schemas/fabric/item/semanticModel/definitionProperties/1.0.0/schema.json", "version": "4.2", "settings": {}})))?;
    save(format!("{model}/definition/database.tmdl"), "database\n\tcompatibilityLevel: 1600\n".into())?;
    save(format!("{model}/definition/model.tmdl"), format!("model Model\n\tculture: en-US\n\tdefaultPowerBIDataSourceVersion: powerBI_V3\n\tsourceQueryCulture: en-US\n\nannotation __PBI_TimeIntelligenceEnabled = 0\n\nref table {}\n", quoted(&t.name)))?;
    save(format!("{model}/definition/tables/{}.tmdl", t.name), table_tmdl(t, &wanted(t, r), &r.measures))?;
    let file = t.path.to_string_lossy().replace('/', "\\");
    save(format!("{model}/definition/expressions.tmdl"), format!("expression {} = {} meta [IsParameterQuery=true, Type=\"Text\", IsParameterQueryRequired=true]\n\n\tannotation PBI_ResultType = Text\n", quoted(FILE), dq(&file)))?;
    for (path, v) in &r.files {
        save(format!("{report}/{path}"), pretty(v))?;
    }
    save(format!("{report}/definition.pbir"), pretty(&json!({"$schema": "https://developer.microsoft.com/json-schemas/fabric/item/report/definitionProperties/2.0.0/schema.json", "version": "4.0", "datasetReference": {"byPath": {"path": format!("../{model}")}}})))?;
    let pbip = dir.join(format!("{name}.pbip"));
    save(format!("{name}.pbip"), pretty(&json!({"$schema": "https://developer.microsoft.com/json-schemas/fabric/pbip/pbipProperties/1.0.0/schema.json", "version": "1.0", "artifacts": [{"report": {"path": report}}], "settings": {"enableAutoRecovery": true}})))?;
    Ok(pbip)
}
