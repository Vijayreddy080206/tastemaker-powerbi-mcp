//! The MCP server: one JSON message per line on standard input and output.
//!
//! The descriptions of the tools keep to what every assistant accepts. Gemini, for one, refuses a whole
//! server if a single object has no listed properties, so there are no open-ended objects here.
use crate::app::{self, Reply};
use crate::compose::page;
use crate::project::Project;
use crate::tools::{self, number, strings, truth};
use crate::{advise, edit};
use anyhow::{Context, Result};
use base64::Engine;
use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

const GUIDE: &str = "Tastemaker is a Power BI expert with taste. It designs professional reports from data files, and works on existing projects and open reports.

A NEW REPORT from a CSV or Excel file:
1. study_data. Read the findings, the non-findings and the problems in the data.
2. Write the story yourself; the automatic one is correct but plain.
3. propose_designs with your story. Show the picture and let the person choose, unless they asked you to decide.
4. build_report with the chosen id.
5. photograph_report, and look hard at the pictures. Fix and build again until you would sign it.
The first time, ask where their earlier reports are and call remember_reports, so new ones look different. If they have a brand colour, pass it as accent.
Designs are professional by default: neutral, with one muted colour. Pass bold = true only if someone asks for a striking single page, for a talk or a post.

AN EXISTING REPORT: use the project (.pbip) it is saved in. project_overview first. To make it look professional without rebuilding it, use restyle_report. To add a page on its model, use add_page with figures and charts: it does the layout. Every change to files can be taken back with undo_change. If the report is open, call desktop_reload after changing files.

AN OPEN REPORT: desktop_windows, then the other desktop tools. They change the open report at once; the person saves it.

WRITING THE STORY, in the tone of a good analyst writing to a manager:
- kicker is the plain title of the report: \"Customer retention\".
- headline is the one thing to know, in one calm, specific sentence. No hype, no question.
- Every number is a placeholder, never typed: {count}, {count where Gender=Female}, {sum:Amount}, {avg:Amount where Region=North}, {median:Amount}, {rate:Churned=Yes where Plan=Basic}, {share where Region=North}, {rate:Placed=Yes where Score>=8}. With a date column: {sum:Amount where Order Date=last 12 months}, {change sum:Amount over Order Date 12 months} gives \"up 8%\". Formats go after a bar: |% |%1 |$ |$2 |# |1 |2 |k.
- A sentence that makes a claim carries its condition in when, and what to say otherwise in else. If filters or new data make it false, the other sentence appears.
- Chart titles say what the chart shows: \"Clothing is the largest category\". The note under it says what is measured: \"Revenue, by category\".
- Figures (briefs) need a name (text), the number (figure) and something to judge it by (note).
- Never build a sentence on anything listed as not a finding, except to say that it makes no difference. Say what the data shows, not why.

PAGES: a report is one page unless the readers need more. Never add pages out of habit. If they do, put them into pages, each named after its subject (\"Prices\", \"Discounts\") with its own headline and one to five charts. extras adds ready-made pages (analysis, detail, about) only when the person asks for them.

CHARTS: choose by the question, and never draw everything as bars.
- Who is ahead? bars (up to what fits; the tool cuts the list)
- What is it made of? treemap, or donut with up to 5 parts
- Do two numbers go together? scatter, metrics [x, y], by the thing each dot stands for
- How is a number spread? histogram, by a number column
- Who is above or below average? deviation
- How close are the groups? strip
- How did it change? line, area, or columns by a date; combo for two measures, metrics [columns, line]
- Two groupings at once? matrix (split), stack (split), multiples (split)
- Exact figures? table
If several bar charts arrive, the tool redraws some of them in a better form; varied = false stops that. highlight is the one group that matters: its name, \"max\", or a side such as \">=8\". Do not headline a group with fewer than 5 rows. Numbers with many values can be grouped by the range columns study_data lists.";

fn s(about: &str) -> Value {
    json!({"type": "string", "description": about})
}
fn n(about: &str) -> Value {
    json!({"type": "number", "description": about})
}
fn b(about: &str) -> Value {
    json!({"type": "boolean", "description": about})
}
fn list(of: Value, about: &str) -> Value {
    json!({"type": "array", "items": of, "description": about})
}
fn object(props: Value, need: &[&str], about: &str) -> Value {
    json!({"type": "object", "properties": props, "required": need, "description": about})
}

fn story() -> Value {
    let sentence = |about: &str| {
        object(
            json!({"text": s("Placeholders: {metric where Column=Value and Column>=5|format}. Formats: # whole number, 1 or 2 decimals, $ and $2 money, % and %1 for rate and share, k thousands, ten (four in ten). No arithmetic inside"), "when": list(s("Two sides and one of < <= > >= = <>, as in {rate:Churned=Yes where Plan=Basic} > 0.2. Each side is one placeholder or one number; no arithmetic"), "What must be true for the sentence to hold"), "else": s("The sentence to show otherwise")}),
            &["text"],
            about,
        )
    };
    let chart = object(
        json!({"kind": {"type": "string", "enum": ["bars", "columns", "line", "area", "stack", "matrix", "multiples", "table", "treemap", "donut", "scatter", "histogram", "deviation", "strip", "combo", "dots"], "description": "Chosen by the question: see the instructions. Not bars every time"}, "by": s("The column that makes the groups; for a histogram the number, for a scatter what each dot is"), "value": s("The metric: count, sum:Column, avg:Column, median:Column, rate:Column=Value"), "metrics": list(s("A metric"), "Several metrics: side by side in bars, or the columns of a table"), "split": s("A second column, for stack, matrix, multiples or lines"), "highlight": s("The group to colour"), "top": {"type": "integer", "description": "Only the largest so many groups"}}),
        &["kind", "by"],
        "The chart",
    );
    let panel = |about: &str| object(json!({"title": s("What the chart shows, as a statement"), "note": s("What is measured, as in: Revenue, by category"), "chart": chart}), &["title", "chart"], about);
    object(
        json!({
            "kicker": s("Title of the report"),
            "headline": sentence("The one thing to know"),
            "standfirst": sentence("Bold pages only: one or two sentences that back the headline up"),
            "briefs": list(object(json!({"text": s("Name of the figure"), "figure": s("The number, as a placeholder"), "note": s("Something to judge it by"), "trend": s("A metric to draw as a small line over time; needs a date column")}), &["text", "figure"], "A figure"), "Up to five key figures"),
            "lead": panel("The main chart"),
            "support": list(panel("A chart"), "Up to three more charts"),
            "table": panel("The ranked table, also used for the Detail page. Its chart has kind table"),
            "page": s("Name of the first page on its tab, if there are several"),
            "pages": list(object(json!({"name": s("Name on the tab: its subject, in a word or two"), "headline": sentence("The one thing this page says"), "briefs": list(object(json!({"text": s("Name of the figure"), "figure": s("The number, as a placeholder"), "note": s("Something to judge it by")}), &["text", "figure"], "A figure"), "Up to five key figures, if it needs any"), "charts": list(panel("A chart"), "One to five, the most important first")}), &["name", "charts"], "A page"), "Further pages, only if the readers need them"),
            "extras": list(json!({"type": "string", "enum": ["analysis", "detail", "about"], "description": "A ready-made page"}), "Ready-made pages, only if asked for"),
            "varied": b("False keeps every chart as asked for, even if all are bars"),
            "filters": list(s("A column"), "Up to four columns to filter by"),
            "footnote": s("Source, and anything readers must know about the data"),
            "rows": list(s("A word"), "What one row is and what many are, such as student, students"),
            "names": list(object(json!({"metric": s("Such as rate:Subscription Status=Yes"), "name": s("Such as Subscribers")}), &["metric", "name"], "A name"), "Names readers would use for the metrics"),
            "hero": object(json!({"figure": s("The number"), "text": s("The words beside it")}), &["figure", "text"], "Bold posters only: the single number to show very large"),
            "versus": list(s("Column, first group, second group"), "Bold duels only: two groups to set against each other, as three texts")
        }),
        &[],
        "The parts of the story you are changing. study_data returns a complete example",
    )
}

fn tools() -> Vec<Value> {
    let data = || s("Full path of the CSV or Excel file");
    let sheet = || s("Excel only: the sheet to read. Default: the fullest one");
    let project = || s("Full path of the .pbip file");
    let window = || s("Part of the file name, if several reports are open");
    let on_page = || s("Title of the page. Not needed if there is only one");
    let accent = || s("A brand colour such as #0B5CAB, to use instead of the suggested one");
    let measures = || {
        list(
            object(json!({"name": s("Name of the measure"), "expression": s("The DAX formula. Not needed when only changing other settings"), "format": s("Such as #,0 or 0.0%"), "folder": s("Display folder"), "description": s("What it means, for readers"), "hidden": b("Hide it from readers")}), &["name"], "A measure"),
            "Measures to add or change",
        )
    };
    let delete = || list(s("Name of a measure"), "Measures to delete");
    let fix = || b("Put right what is safe to change. Default false: only report");
    let mut out = vec![];
    // (name, what it does, parameters, required, only reads)
    let mut t = |name: &str, about: &str, props: Value, need: &[&str], reads: bool| out.push(json!({"name": name, "description": about, "inputSchema": {"type": "object", "properties": props, "required": need}, "annotations": {"readOnlyHint": reads, "destructiveHint": false, "openWorldHint": false}}));

    t("study_data", "Start here for a new report. Reads a data file and says what is worth saying: findings ranked by importance and tested against chance, differences that are only noise, problems in the data, and a plain story to improve.", json!({"data": data(), "sheet": sheet()}), &["data"], true);
    t("check_data", "Audits the quality of a data file before anyone relies on it: empty and impossible values, duplicate rows, labels that mean the same thing, columns that repeat each other, text among numbers, extreme values.", json!({"data": data(), "sheet": sheet()}), &["data"], true);
    t(
        "propose_designs",
        "Offers a few complete report designs for a story, with a picture of the layouts in their real colours and an id for each. They suit the subject, differ from each other, and stay away from every remembered report.",
        json!({"data": data(), "sheet": sheet(), "story": story(), "count": n("How many, 1 to 6. Default 3"), "style": {"type": "string", "enum": crate::style::ALL, "description": "Only this layout. Professional: executive, analyst, briefing, scorecard, mosaic, columns, sidebar. Bold: the others"}, "bold": b("Striking single pages instead of professional reports"), "accent": accent()}),
        &["data"],
        true,
    );
    t(
        "build_report",
        "Writes a complete Power BI project from a data file: the data model, measures, live text and one designed page, or as many as the story asks for. Building again under the same name replaces that report.",
        json!({"data": data(), "sheet": sheet(), "folder": s("Folder to write into. Keep the path short, such as C:\\Reports"), "name": s("Name of the report"), "design": s("The id of a proposed design, such as executive-1f3a"), "story": story(), "accent": accent()}),
        &["data", "folder", "name", "design"],
        false,
    );
    t(
        "photograph_report",
        "Opens a throwaway copy of a project in Power BI Desktop, loads the data, photographs every page and, for reports built here, checks each number against the data file. Takes half a minute. Never touches the project or any open window.",
        json!({"project": project(), "folder": s("Where to save the pictures. Default: .tastemaker/previews beside the project"), "scale": n("1 to 3. Default 1.2")}),
        &["project"],
        false,
    );
    t("export_pdf", "Makes a PDF with a picture of every page, for people without Power BI. Takes half a minute.", json!({"project": project(), "file": s("Path of the PDF. Default: beside the project")}), &["project"], false);
    t("critique_report", "Examines how any report looks, whoever made it: the habits that make it look generated, what is hard to read, and how much it resembles earlier reports. Scores it from 0 (none found) to 100, with a fix for each point.", json!({"project": project()}), &["project"], true);
    t(
        "restyle_report",
        "Gives an existing report a professional look without rebuilding it: new colours, typefaces, title styles and surfaces; the same pages, fields and numbers. Pie and donut charts become bars unless told otherwise. Can be undone.",
        json!({"project": project(), "accent": accent(), "style": s("The id of a design to follow. Default: one that suits the subject"), "simplify": b("Turn pie and donut charts into bars. Default true")}),
        &["project"],
        false,
    );
    t(
        "make_theme",
        "Writes a Power BI theme file (JSON) in a calm, professional palette built around one colour, or around a logo or brand picture.",
        json!({"file": s("Path of the theme file to write, ending in .json"), "accent": s("The main colour, such as #0B5CAB"), "picture": s("Path of a logo or brand picture to take the colour from")}),
        &["file"],
        false,
    );
    t("remember_reports", "Remembers what existing reports look like, so new designs stay away from them. Reads their colours, typefaces and layout, not their data.", json!({"paths": list(s("A path"), ".pbip files, .Report folders, or folders that contain them")}), &["paths"], false);
    t(
        "learn_taste",
        "Learns from a picture of a design the person likes or dislikes. Later proposals lean towards the likes and away from the dislikes.",
        json!({"picture": s("Full path of a PNG or JPEG"), "liked": b("False for something to avoid. Default true"), "notes": s("What they said about it")}),
        &["picture"],
        false,
    );

    t("desktop_windows", "Lists the reports open in Power BI Desktop, and whether they have unsaved changes.", json!({"window": window()}), &[], true);
    t("desktop_open", "Opens a .pbip or .pbix file in Power BI Desktop and waits until it is ready.", json!({"file": s("Full path of the file")}), &["file"], false);
    t("desktop_model", "Shows the model of an open report: tables, columns, measures with their formulas, and relationships. Points out broken measures.", json!({"window": window()}), &[], true);
    t("desktop_query", "Runs a DAX query on an open report and returns the rows. It can only read.", json!({"query": s("A DAX query, starting with EVALUATE or DEFINE"), "rows": n("The most rows to return, up to 1000. Default 100"), "window": window()}), &["query"], true);
    t(
        "desktop_measures",
        "Adds, changes or deletes measures in an open report, at once. If Power BI cannot calculate one of them, nothing is changed and the reason is given. Returns the new values. Can be undone.",
        json!({"measures": measures(), "delete": delete(), "table": s("Table for new measures"), "window": window()}),
        &[],
        false,
    );
    t("desktop_refresh", "Loads fresh data into an open report.", json!({"table": s("Only this table. Default: all"), "window": window()}), &[], false);
    t("desktop_reload", "Makes an open report read its files again, after a change to them. Not possible while there are unsaved changes.", json!({"window": window()}), &[], false);
    t("desktop_photo", "Photographs the pages of an open project exactly as they look now.", json!({"folder": s("Where to save the pictures"), "window": window()}), &[], true);
    t("desktop_speed", "Times a measure or query in an open report, with an empty and a full cache, and says whether it is fast enough.", json!({"what": s("Name of a measure, or a DAX query"), "runs": n("How many times, 1 to 9. Default 3"), "window": window()}), &["what"], true);
    t("desktop_sizes", "Shows which columns take up the memory of an open report, the largest first.", json!({"window": window()}), &[], true);
    t(
        "test_measures",
        "Checks measures in an open report against answers known to be right, with or without filters.",
        json!({"tests": list(object(json!({"measure": s("Name of a measure, or a DAX expression"), "expected": s("The right answer"), "where": list(s("Table[Column]=Value"), "Filters")}), &["measure", "expected"], "A test"), "The tests"), "window": window()}),
        &["tests"],
        true,
    );

    t("test_roles", "Shows what the members of each security role in an open report can see, next to what there is, and warns of roles that hide nothing or everything.", json!({"measure": s("A measure to compare as well"), "window": window()}), &[], true);
    t("check_keys", "Finds rows in an open report whose key has no match in the related table. They are why charts show (Blank) and totals do not add up.", json!({"window": window()}), &[], true);

    t("project_overview", "Start here for an existing project. Lists its tables, columns, measures, relationships, pages and visuals, with the names other tools need.", json!({"project": project()}), &["project"], true);
    t("project_check", "Finds what is broken in a project: visuals and formulas that refer to missing fields, measures that can give wrong answers, overlapping visuals, paths too long for Power BI.", json!({"project": project()}), &["project"], true);
    t("project_compare", "Lists what differs between two versions of a project: measures, columns, relationships, visuals.", json!({"project": project(), "older": s("Full path of the other version")}), &["project", "older"], true);
    t("best_practices", "Reviews a model as an experienced modeller would: formats, descriptions, hidden keys, relationships, date table, risky or slow formulas. Can fix the safe ones.", json!({"project": project(), "fix": fix()}), &["project"], false);
    t("edit_measures", "Adds, changes or deletes measures in the files of a project, and reviews the new formulas. Refuses to delete what is still in use.", json!({"project": project(), "measures": measures(), "delete": delete(), "table": s("Table for new measures")}), &["project"], false);
    t("rename_field", "Renames a table, column or measure everywhere at once: in the model, every formula, every relationship and every visual. Nothing breaks.", json!({"project": project(), "what": s("Sales, Sales[Amount] or Total Sales"), "new_name": s("The new name")}), &["project", "what", "new_name"], false);
    t("trace_field", "Shows everything that depends on a column or measure, directly or through others, and which visuals a change would affect.", json!({"project": project(), "field": s("Sales[Amount] or Total Sales")}), &["project", "field"], true);
    t("find_unused", "Lists measures and columns that nothing in the project uses.", json!({"project": project()}), &["project"], true);
    t("review_dax", "Reviews a DAX formula, or every measure of a project, for mistakes, slow patterns and unclear writing, and lays the formula out properly.", json!({"expression": s("A formula to review"), "project": s("A project, to check names against, or to review all its measures")}), &[], true);
    t("format_dax", "Lays out the formulas of a project so that people can read them. They calculate exactly the same.", json!({"project": project(), "measures": list(s("Name of a measure"), "Only these. Default: all")}), &["project"], false);
    t(
        "add_date_table",
        "Adds a proper calendar to a model: related to a date column, marked as the date table, with months and weekdays in order.",
        json!({"project": project(), "column": s("The date column to relate, such as Sales[Order Date]. Not needed if there is only one"), "fiscal_year_starts": n("Month the fiscal year starts in, 1 to 12")}),
        &["project"],
        false,
    );
    t(
        "add_time_measures",
        "Adds the usual comparisons over time for a measure: last year, change, year to date, last month, over 12 months. Needs a date table.",
        json!({"project": project(), "measure": s("Name of the measure"), "fiscal_year_ends": s("Last day of the fiscal year, such as 3/31")}),
        &["project", "measure"],
        false,
    );
    t("add_hierarchy", "Adds a path to drill down, such as Category, Subcategory, Product.", json!({"project": project(), "name": s("Name of the hierarchy"), "levels": list(s("Product[Category]"), "Two or more columns of one table, the widest first")}), &["project", "name", "levels"], false);
    t(
        "add_cell_chart",
        "Adds a measure that draws a small chart inside the rows of a table: a bar, a bar against a target (bullet), or a line over time.",
        json!({"project": project(), "kind": {"type": "string", "enum": ["bar", "bullet", "line"], "description": "Kind of small chart"}, "measure": s("The measure to draw"), "by": s("For bar and bullet: the column that makes the rows of the table, such as Product[Product]"), "target": s("For bullet: the measure to compare with"), "over": s("For line: a date column, best Date[Month start]")}),
        &["project", "kind", "measure"],
        false,
    );
    t("add_relationship", "Relates two tables.", json!({"project": project(), "from": s("The column with repeated values: Sales[CustomerKey]"), "to": s("The column with unique values: Customer[Key]"), "active": b("Default true")}), &["project", "from", "to"], false);
    t(
        "add_role",
        "Adds a security role that limits which rows its members see.",
        json!({"project": project(), "name": s("Name of the role"), "rules": list(object(json!({"table": s("A table"), "filter": s("A DAX condition such as [Region] = \"North\"")}), &["table", "filter"], "A rule"), "Which rows to show")}),
        &["project", "name", "rules"],
        false,
    );
    t(
        "write_descriptions",
        "Writes descriptions for measures and columns. Readers see them as tooltips, and AI assistants depend on them.",
        json!({"project": project(), "items": list(object(json!({"field": s("Sales[Amount] or Total Sales"), "description": s("What it means, in one or two sentences")}), &["field", "description"], "A description"), "The descriptions")}),
        &["project", "items"],
        false,
    );
    t("document_project", "Writes a document that explains a project: every measure, table, relationship and page.", json!({"project": project(), "file": s("Path of the Markdown file. Default: beside the project")}), &["project"], false);

    let kind = || json!({"type": "string", "enum": edit::CHARTS.map(|c| c.0), "description": "Kind of visual"});
    t(
        "add_page",
        "Designs a new page on the model of an existing project, in the style of the report: key figures in a line, a main chart, and others beside and below it, laid out for you. With only a name, the page stays empty.",
        json!({"project": project(), "name": s("Title of the page"), "subtitle": s("One calm sentence that says what the page shows"), "figures": list(s("A measure"), "Up to five key figures"), "charts": list(object(json!({"kind": kind(), "category": s("Column for the groups: Customer[Region]"), "values": list(s("A measure, or a number column to add up"), "What to show"), "series": s("A second grouping"), "title": s("What the chart shows, as a statement"), "note": s("What is measured, as in: Revenue, by region")}), &["kind"], "A chart or table"), "Up to five, the most important first"), "filters": list(s("A column"), "Up to four columns to filter by"), "accent": accent()}),
        &["project", "name"],
        false,
    );
    t(
        "add_visual",
        "Adds a chart, table, card or slicer to a page in the style of the report, in the largest free space unless told where.",
        json!({"project": project(), "page": on_page(), "kind": kind(), "category": s("Column for the groups: Customer[Region]"), "values": list(s("A measure, or a number column to add up"), "What to show"), "series": s("A second grouping"), "title": s("Title"), "note": s("A line under the title: what is measured"), "x": n("Left edge"), "y": n("Top edge"), "width": n("Width"), "height": n("Height")}),
        &["project", "kind"],
        false,
    );
    t(
        "change_visuals",
        "Changes visuals: position, size, title, kind, or the fields they show. Can delete them, too.",
        json!({"project": project(), "changes": list(object(json!({"visual": s("Its name, from project_overview"), "page": s("Title of its page, if the name occurs on several"), "x": n("Left edge"), "y": n("Top edge"), "width": n("Width"), "height": n("Height"), "title": s("New title; empty hides it"), "type": s("New kind, such as bar"), "category": s("New column for the groups"), "values": list(s("A measure or number column"), "New values, in place of the old ones"), "series": s("New second grouping; empty removes it"), "units": s("Units of the labels: none, thousands, millions or auto"), "decimals": n("Decimals of the labels, with units"), "slicer": s("For a slicer: dropdown, list, or single"), "delete": b("Delete it")}), &["visual"], "A change"), "The changes")}),
        &["project", "changes"],
        false,
    );
    t("tidy_layout", "Lines up visuals whose edges are a few pixels off.", json!({"project": project()}), &["project"], false);
    t("phone_layout", "Makes a layout for the Power BI phone app for every page.", json!({"project": project()}), &["project"], false);
    t("check_accessibility", "Finds what would stop some people from using a report: missing descriptions for screen readers, faint text, a tab order that jumps about. Can fix descriptions and order.", json!({"project": project(), "fix": fix()}), &["project"], false);
    t(
        "undo_change",
        "Takes back the last change: to the files of a project, or, without a project, to an open report.",
        json!({"project": s("Full path of the .pbip file. Leave out to undo a change to an open report"), "anyway": b("Go back even if files were changed again since, which loses that work. Ask the person first")}),
        &[],
        false,
    );
    out
}

fn call(name: &str, a: &Value) -> Result<Reply> {
    let word = |k: &str| a.get(k).and_then(Value::as_str).map(str::trim).filter(|w| !w.is_empty());
    let need = |k: &str| word(k).with_context(|| format!("\"{k}\" is missing"));
    let path = |k: &str| need(k).map(Path::new);
    let yes = |k: &str, or: bool| truth(&a[k]).unwrap_or(or);
    let project = || Project::open(path("project")?);
    let say = |s: String| Ok(Reply { text: s, images: vec![] });
    let hint = word("window");
    match name {
        "study_data" => app::study_data(path("data")?, word("sheet")),
        "check_data" => app::check_data(path("data")?, word("sheet")),
        "propose_designs" => {
            let picture = std::env::temp_dir().join("tastemaker-designs").join("designs.png");
            app::propose(path("data")?, word("sheet"), a.get("story"), word("style"), yes("bold", false), word("accent"), number(&a["count"]).unwrap_or(3.0) as usize, &picture)
        }
        "build_report" => app::make_report(path("data")?, word("sheet"), path("folder")?, need("name")?, need("design")?, a.get("tweaks"), word("accent"), a.get("story")),
        "photograph_report" => app::photo(path("project")?, word("folder").map(Path::new), number(&a["scale"]).unwrap_or(1.2)),
        "export_pdf" => tools::pdf(path("project")?, word("file").map(Path::new)),
        "critique_report" => app::critique(path("project")?),
        "restyle_report" => app::restyle(&project()?, word("style"), word("accent"), yes("simplify", true)),
        "make_theme" => app::make_theme(path("file")?, word("accent"), word("picture").map(Path::new)),
        "remember_reports" => app::remember(&strings(&a["paths"]).iter().map(PathBuf::from).collect::<Vec<_>>()),
        "learn_taste" => app::taste(path("picture")?, yes("liked", true), word("notes").unwrap_or("")),

        "desktop_windows" => tools::windows(),
        "desktop_open" => tools::open(path("file")?),
        "desktop_model" => tools::live_model(hint),
        "desktop_query" => tools::live_query(hint, need("query")?, number(&a["rows"]).unwrap_or(100.0) as usize),
        "desktop_measures" => tools::live_measures(hint, word("table"), &a["measures"], &strings(&a["delete"])),
        "desktop_refresh" => tools::live_refresh(hint, word("table")),
        "desktop_reload" => tools::live_reload(hint),
        "desktop_photo" => tools::live_photo(hint, word("folder").map(Path::new)),
        "desktop_speed" => tools::live_speed(hint, need("what")?, number(&a["runs"]).unwrap_or(3.0) as usize),
        "desktop_sizes" => tools::live_sizes(hint),
        "test_measures" => tools::test_measures(hint, &a["tests"]),
        "test_roles" => tools::test_roles(hint, word("measure")),
        "check_keys" => tools::check_keys(hint),

        "project_overview" => say(project()?.overview()),
        "project_check" => tools::check_project(&project()?),
        "project_compare" => say(project()?.compare(&Project::open(path("older")?)?)),
        "best_practices" => say(advise::best_practices(&project()?, yes("fix", false))?),
        "edit_measures" => tools::edit_measures(&project()?, word("table"), &a["measures"], &strings(&a["delete"])),
        "rename_field" => say(project()?.rename(need("what")?, need("new_name")?)?),
        "trace_field" => say(project()?.trace(need("field")?)?),
        "find_unused" => tools::unused(&project()?),
        "review_dax" => tools::review_dax(word("project").map(|p| Project::open(Path::new(p))).transpose()?.as_ref(), word("expression")),
        "format_dax" => say(advise::format_measures(&project()?, &strings(&a["measures"]))?),
        "add_date_table" => say(advise::add_date_table(&project()?, word("column"), number(&a["fiscal_year_starts"]).unwrap_or(1.0) as u32)?),
        "add_time_measures" => say(advise::add_time_measures(&project()?, need("measure")?, word("fiscal_year_ends"))?),
        "add_relationship" => say(advise::add_relationship(&project()?, need("from")?, need("to")?, yes("active", true))?),
        "add_hierarchy" => say(advise::add_hierarchy(&project()?, need("name")?, &strings(&a["levels"]))?),
        "add_cell_chart" => say(advise::add_cell_chart(&project()?, need("kind")?, need("measure")?, word("by"), word("target"), word("over"))?),
        "add_role" => {
            let rules: Vec<(String, String)> = a["rules"].as_array().into_iter().flatten().filter_map(|r| Some((r["table"].as_str()?.to_string(), r["filter"].as_str()?.to_string()))).collect();
            say(advise::add_role(&project()?, need("name")?, &rules)?)
        }
        "write_descriptions" => {
            let items: Vec<(String, String)> = a["items"].as_array().into_iter().flatten().filter_map(|r| Some((r["field"].as_str()?.to_string(), r["description"].as_str()?.to_string()))).collect();
            say(advise::describe(&project()?, &items)?)
        }
        "document_project" => tools::document(&project()?, word("file").map(Path::new)),
        "add_page" => {
            let visual = |v: &Value| edit::NewVisual { kind: v["kind"].as_str().unwrap_or("bar").into(), category: tools::word(&v["category"]), values: strings(&v["values"]), series: tools::word(&v["series"]), title: tools::word(&v["title"]), note: tools::word(&v["note"]), at: None };
            let wish = page::Wish { name: need("name")?.into(), subtitle: word("subtitle").unwrap_or("").into(), figures: strings(&a["figures"]), charts: a["charts"].as_array().into_iter().flatten().map(visual).collect(), filters: strings(&a["filters"]) };
            say(page::add(&project()?, &wish, word("accent"))?)
        }
        "add_visual" => {
            let at = [number(&a["x"]), number(&a["y"]), number(&a["width"]), number(&a["height"])];
            let at = if let [Some(x), Some(y), Some(w), Some(h)] = at { Some([x, y, w, h]) } else { None };
            let v = edit::NewVisual { kind: need("kind")?.into(), category: word("category").map(Into::into), values: strings(&a["values"]), series: word("series").map(Into::into), title: word("title").map(Into::into), note: word("note").map(Into::into), at };
            say(edit::add_visual(&project()?, word("page"), &v)?)
        }
        "change_visuals" => say(edit::change_visuals(&project()?, a["changes"].as_array().context("\"changes\" should be a list")?)?),
        "tidy_layout" => say(edit::tidy(&project()?)?),
        "phone_layout" => say(edit::phone_layout(&project()?)?),
        "check_accessibility" => say(edit::accessibility(&project()?, yes("fix", false))?),
        "undo_change" => tools::undo(word("project").map(Path::new), truth(&a["anyway"]).unwrap_or(false)),
        other => anyhow::bail!("there is no tool called {other}"),
    }
}

/// Runs a tool by name, for the command line and for tests.
pub fn run(name: &str, arguments: &Value) -> Result<Reply> {
    let empty = Value::Object(Map::new());
    call(name, if arguments.is_object() { arguments } else { &empty })
}

fn result(r: Result<Reply>) -> Value {
    match r {
        Ok(r) => {
            let mut content = vec![json!({"type": "text", "text": r.text.trim_end()})];
            for f in &r.images {
                if let Ok(b) = std::fs::read(f) {
                    content.push(json!({"type": "image", "mimeType": "image/png", "data": base64::engine::general_purpose::STANDARD.encode(b)}));
                }
            }
            json!({"content": content})
        }
        Err(e) => json!({"isError": true, "content": [{"type": "text", "text": format!("{e:#}")}]}),
    }
}

/// The answer to one message, or None when it needs none.
pub fn answer(m: &Value) -> Option<Value> {
    let id = m.get("id").filter(|i| !i.is_null())?;
    let p = &m["params"];
    let body = match m["method"].as_str().unwrap_or("") {
        "initialize" => Ok(json!({"protocolVersion": p["protocolVersion"].as_str().unwrap_or("2025-06-18"), "capabilities": {"tools": {}}, "serverInfo": {"name": "tastemaker", "title": "Tastemaker for Power BI", "version": env!("CARGO_PKG_VERSION")}, "instructions": GUIDE})),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => {
            let (name, args) = (p["name"].as_str().unwrap_or("").to_string(), p["arguments"].clone());
            // A bug in one tool must not take the server down with it.
            let r = std::panic::catch_unwind(|| run(&name, &args)).unwrap_or_else(|_| Err(anyhow::anyhow!("{name} stopped unexpectedly. Please report this with what you asked for")));
            Ok(result(r))
        }
        other => Err(json!({"code": -32601, "message": format!("unknown method {other}")})),
    };
    Some(match body {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": e}),
    })
}

pub fn serve() -> Result<()> {
    std::panic::set_hook(Box::new(|i| eprintln!("{i}")));
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(line.trim_start_matches('\u{feff}')) {
            Ok(m) => answer(&m),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}})),
        };
        if let Some(r) = reply {
            writeln!(out, "{r}")?;
            out.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaks_the_protocol() {
        let r = answer(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}})).unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert!(answer(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
        let e = answer(&json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "study_data", "arguments": {"data": "C:/no/such.csv"}}})).unwrap();
        assert_eq!(e["result"]["isError"], true);
        assert!(answer(&json!({"jsonrpc": "2.0", "id": 4, "method": "nope"})).unwrap().get("error").is_some());
    }

    /// The rules Gemini enforces, so that one careless description never locks the whole server out.
    fn acceptable(v: &Value, at: &str) {
        let kind = v["type"].as_str().unwrap_or_else(|| panic!("{at} has no type"));
        for k in v.as_object().unwrap().keys() {
            assert!(["type", "description", "properties", "required", "items", "enum"].contains(&k.as_str()), "{at} uses {k}");
        }
        match kind {
            "object" => {
                let p = v["properties"].as_object().unwrap_or_else(|| panic!("{at} lists no properties"));
                assert!(!p.is_empty(), "{at} is an object without properties");
                for r in v["required"].as_array().into_iter().flatten() {
                    assert!(p.contains_key(r.as_str().unwrap()), "{at} requires {r}, which it does not have");
                }
                p.iter().for_each(|(k, x)| acceptable(x, &format!("{at}.{k}")));
            }
            "array" => acceptable(&v["items"], &format!("{at}[]")),
            "string" | "number" | "integer" | "boolean" => {}
            other => panic!("{at} is a {other}"),
        }
        for e in v["enum"].as_array().into_iter().flatten() {
            assert!(e.as_str().is_some_and(|e| !e.is_empty()), "{at} has an empty choice");
        }
        assert!(at.matches('.').count() == 0 || v["description"].as_str().is_some_and(|d| !d.is_empty()), "{at} is not described");
    }

    #[test]
    fn every_assistant_accepts_the_tools() {
        let all = tools();
        // Assistants choose better from a short list, and some of them still cap it.
        assert!((45..=50).contains(&all.len()), "{} tools", all.len());
        let mut names = std::collections::HashSet::new();
        for t in &all {
            let n = t["name"].as_str().unwrap();
            assert!(names.insert(n.to_string()) && n.len() <= 40 && n.chars().all(|c| c.is_ascii_lowercase() || c == '_'), "{n}");
            acceptable(&t["inputSchema"], n);
            assert!(t["description"].as_str().unwrap().len() < 420, "{n} is described at too much length");
            // Every tool listed is also answered.
            // The window that does not exist keeps this test away from any report that happens to be open.
            let e = run(n, &json!({"window": "tastemaker-no-such-window"})).err().map(|e| format!("{e:#}")).unwrap_or_default();
            assert!(!e.contains("there is no tool"), "{n}");
        }
        assert!(serde_json::to_string(&all).unwrap().len() < 60_000);
    }
}
