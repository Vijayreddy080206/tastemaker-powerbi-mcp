# Tastemaker

**The Power BI MCP server that finds the story in your data, designs it professionally, and checks its own numbers.**

[![Test](https://github.com/Vijayreddy080206/tastemaker-powerbi-mcp/actions/workflows/ci.yml/badge.svg)](https://github.com/Vijayreddy080206/tastemaker-powerbi-mcp/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Vijayreddy080206/tastemaker-powerbi-mcp)](https://github.com/Vijayreddy080206/tastemaker-powerbi-mcp/releases/latest)
[![Licence: MIT](https://img.shields.io/badge/licence-MIT-blue.svg)](LICENSE)

[Why](#why) · [Install](#install) · [Use](#use) · [All 49 tools](#what-it-can-do) · [Good to know](#good-to-know)

Tastemaker is an MCP server that designs professional Power BI reports, gives old dashboards a new look, and
takes care of models, measures and DAX. It is one small program written in Rust. It runs on your computer,
talks to nothing but Power BI Desktop, and needs nothing else installed.

![Pages designed by Tastemaker, photographed in Power BI Desktop](docs/layouts.png)

## Why

Ask an AI assistant for a dashboard and you get *the* dashboard: five identical cards, a dark banner, boxes
with rounded corners, the same greys, and titles like "Revenue by Category". Ask again and you get it again.

Tastemaker does it differently.

- **It looks for the story first.** It tests every grouping against every measure, ranks what it finds, and
  lists the differences that are no more than chance, so nobody puts them in a headline.
- **It designs like a person.** Neutral paper, one muted colour that points at what matters, real hierarchy,
  space instead of boxes. Your brand colour if you have one.
- **It remembers.** Show it your earlier reports, and it will not make the same one again.
- **Its sentences stay true.** Numbers in headlines are calculated by Power BI, so they follow the filters. A
  claim carries a condition: when the data stops supporting it, a different sentence appears.
- **It checks its work.** It opens a throwaway copy in Power BI Desktop, photographs every page, and compares
  every number with your file.

There is no template. A report has one page unless its readers need more, and each chart takes the form that
suits its question: a ranking, the parts of a whole, two numbers together, a spread, a trend. Files can be as
they come, with currency signs, percent signs and stray cells.

### A new page on the model you have

Give `add_page` a few measures and columns, and it designs the page in the style of your report. Small charts
in the rows of a table, with targets and trends, are one call away.

![A page designed on an existing model, and a table with targets and trends](docs/page.png)

### Old dashboards, new look

`restyle_report` changes colours, typefaces and surfaces. Pages, fields and numbers stay as they are; pies
become bars unless you object. One command takes it back.

![The same report before and after restyling](docs/restyle.png)

## Install

You need Windows and [Power BI Desktop](https://aka.ms/pbidesktopstore).

**Google Antigravity**, with its command line tool:

```powershell
agy plugin install https://github.com/Vijayreddy080206/tastemaker-powerbi-mcp
```

The plugin fetches the program from this repository's Releases page when it first starts, and checks it
against its checksum.

**Any assistant**, by hand: download [`tastemaker.exe`](https://github.com/Vijayreddy080206/tastemaker-powerbi-mcp/releases/latest/download/tastemaker.exe), open a terminal in the folder
you saved it in, and run the line for your assistant.

| Assistant | Command |
|---|---|
| Google Antigravity | `.\tastemaker.exe install` |
| Claude Desktop | `.\tastemaker.exe install --client claude` |
| Cursor | `.\tastemaker.exe install --client cursor` |
| VS Code | `.\tastemaker.exe install --client vscode` |
| Gemini CLI | `.\tastemaker.exe install --client gemini` |

Then restart the assistant. `.\tastemaker.exe doctor` checks that everything is in place, and
`.\tastemaker.exe uninstall` removes it again. Windows may warn you about a program from the internet, because
the file is not signed; you can also [build it yourself](#build-it-yourself).

## Use

Ask in your own words.

> Design a professional dashboard from C:\Data\sales.xlsx for our sales managers. Show me three options first.

> Make C:\Reports\Old dashboard.pbip look professional. Our brand colour is #0B5CAB.

> Add a page about returns to my report: the return rate by region and by product, with a trend.

> Review the model of my open report and fix what is safe to fix.

> Rename Cust_Nm to Customer everywhere, then add revenue last year and year to date.

> Why does my chart show (Blank)?

Tastemaker works with reports saved as a **Power BI project** (`.pbip`). If yours is a `.pbix`, use **File,
Save as, Power BI project** once. A new report asks for one refresh when you first open it.

## What it can do

49 tools. That is fewer than it could be, on purpose: an assistant chooses better from a short list.

| | |
|---|---|
| **Data** | `study_data` `check_data` |
| **Design** | `propose_designs` `build_report` `photograph_report` `export_pdf` `critique_report` `restyle_report` `make_theme` `remember_reports` `learn_taste` |
| **Pages** | `add_page` `add_visual` `add_cell_chart` `change_visuals` `tidy_layout` `phone_layout` `check_accessibility` |
| **Models** | `project_overview` `project_check` `project_compare` `best_practices` `edit_measures` `rename_field` `trace_field` `find_unused` `review_dax` `format_dax` `add_date_table` `add_time_measures` `add_hierarchy` `add_relationship` `add_role` `write_descriptions` `document_project` |
| **Open reports** | `desktop_windows` `desktop_open` `desktop_model` `desktop_query` `desktop_measures` `desktop_refresh` `desktop_reload` `desktop_photo` `desktop_speed` `desktop_sizes` `check_keys` `test_measures` `test_roles` |
| **Safety** | `undo_change` |

Changes to files happen completely or not at all, and the last twenty can be undone. Changes to an open
report are tried first: if Power BI cannot calculate a new measure, nothing is changed and you get the reason.

You can run any of them by hand, too, with the arguments in a JSON file:

```powershell
tastemaker call review_dax arguments.json
```

`tastemaker help` lists the commands for designing a report without an assistant. The files in `examples`
show what a written story looks like.

## Good to know

- **Your data stays on your computer** as far as Tastemaker is concerned. Your assistant does see what the
  tools return: column names, findings, query results and pictures of pages. Follow your company's rules about
  which data may go to an AI service.
- Reports built from a file use one table. For several related tables, make the model in Power BI and let
  `add_page` design the pages.
- Numbers are written the way Windows is set on the computer that builds the report: 1,234,567 or 12,34,567 or
  1.234.567.
- A finding shows that things go together, not that one causes the other.
- The "generated look" score counts known habits. It does not prove who made a page.
- Power BI Desktop refuses to photograph some reports, whoever asks.
- It does not manage the Power BI service: no publishing, workspaces or gateways.
- Keep report folders short, such as `C:\Reports`. Power BI cannot open very long paths.
- What it remembers is in `.tastemaker\memory.json` in your user folder: looks, never data.

Professional is the default. For a talk, a post or a newsletter, ask for something bold, and you get single
pages in six louder styles.

## Build it yourself

```powershell
cargo build --release
```
```powershell
cargo test
```

The tests draw several hundred pages and check that nothing overlaps, vanishes or leaves the page. They also
check every tool against the rules Gemini enforces. See [CONTRIBUTING](CONTRIBUTING.md) for how the code is
organised.

## Thanks

[powerbi-mcp](https://github.com/sulaiman013/powerbi-mcp) by sulaiman013 (MIT) showed what a Power BI MCP
server can do. Its code and notes were a great help in understanding the report format and the Desktop Bridge.

## Feedback

Something looks wrong, or is missing? [Open an issue](https://github.com/Vijayreddy080206/tastemaker-powerbi-mcp/issues). If Tastemaker saves you an afternoon, a
star helps other people find it.

## Licence

[MIT](LICENSE). Power BI is a trademark of Microsoft. This project is not connected with Microsoft.
