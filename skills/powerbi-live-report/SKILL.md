---
name: powerbi-live-report
description: Working with a report that is open in Power BI Desktop right now. Use when the user asks a question about the data in an open report, wants a measure added or changed while they watch, wants to refresh, test or speed up an open report, or wants to know why a number looks wrong.
---

# Working with an open report

Call `desktop_windows` first. If several reports are open, pass part of the file name as `window`.

## Answering questions about the data

1. `desktop_model` for the names of tables, columns and measures.
2. `desktop_query` with a DAX query. Use the measures that exist, so your answer matches the visuals. Return few rows: `TOPN`, `SUMMARIZECOLUMNS`.
3. Answer in words first, then show the numbers.

```
EVALUATE
TOPN(10, SUMMARIZECOLUMNS(Customer[Region], "Revenue", [Revenue]), [Revenue], DESC)
```

## Changing measures

`desktop_measures` changes the open report at once and returns the new values. If Power BI cannot calculate a formula, nothing is changed and you get the reason. Tell the person to save when they are happy; `undo_change` without a project takes the last change back.

Columns, relationships and pages are changed in the project files instead. Ask the person to save, use the project tools, then call `desktop_reload`.

## A number looks wrong

1. Find the measure, and every measure it uses, with `desktop_model`.
2. Query it at the level where the person knows the answer, with the same filters as the visual.
3. `check_keys` finds rows whose key matches nothing: the reason for `(Blank)` in charts and for totals that do not add up.
4. Compare with the raw rows. The other usual causes: a filter that is removed or kept by mistake, a relationship that is missing or inactive, duplicated rows.
5. Once it is right, write down the known answers with `test_measures`, so it stays right.

## A report feels slow

`desktop_speed` times a measure. `review_dax` shows slow patterns. `desktop_sizes` shows the columns that take the memory: long texts, identifiers and exact times are the usual ones.

## Rules

- `desktop_reload` needs a report without unsaved changes. Ask the person to save first.
- After adding a security role, show what its members see with `test_roles`.
- Say what you changed, in one line, every time.
