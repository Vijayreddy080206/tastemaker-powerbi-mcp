---
name: powerbi-model-care
description: Looking after Power BI models and DAX in project files (.pbip). Use when the user wants to review or clean up a Power BI model, write or fix DAX measures, rename tables or fields without breaking visuals, find unused fields, add a date table, year-over-year or year-to-date measures, relationships or row-level security, compare two versions, or document a report.
---

# Looking after a Power BI model

These `tastemaker` tools work on a report saved as a project (`.pbip`). If the person has a `.pbix`, ask them to use **File, Save as, Power BI project** in Power BI Desktop.

Start with `project_overview`: it gives the exact names the other tools need. Every change can be taken back with `undo_change`. If the report is open in Power BI Desktop, ask the person to save first, and call `desktop_reload` afterwards.

## Review and clean up

1. `project_check` finds what is broken. Deal with that first.
2. `best_practices` finds what could be better. Explain the points that matter, then call it with `fix` set to true for the safe ones.
3. `write_descriptions` for measures without one. Write what a reader needs to know, not the formula in words.
4. `find_unused` before removing anything. Other reports may use the same model, so ask.
5. `format_dax` at the end.

## Writing measures

- Build on measures that exist: `[Revenue] - [Cost]`, not the two sums again.
- `DIVIDE` instead of `/`. `VAR` for anything used twice. A condition on a column instead of `FILTER` over a whole table.
- Columns with their table, measures without: `Sales[Amount]`, `[Revenue]`.
- Always give a format and a description.
- `review_dax` with the project checks a formula and its names before it is used. `edit_measures` writes it.

## Renaming

Always use `rename_field`. It follows the name through every formula, relationship, filter and visual. Call `trace_field` first if you want to show the person what depends on it.

## Time

`add_date_table` once per model, then `add_time_measures` for each measure that needs comparisons. Put columns of the Date table on charts, not the date column of the data: `Date[Month start]` for lines, `Date[Year month]` for tables.

## Drilling and small charts

`add_hierarchy` gives readers a path to drill down. `add_cell_chart` draws a bar, a bar against a target, or a trend inside the rows of a table; put the new measure beside the figure it draws.

## Handing over

`document_project` writes a document for the people who use the report. `project_compare` lists what changed since an older copy.
