---
name: powerbi-report-design
description: Designing Power BI reports and dashboards that look professional and not generated. Use when the user wants a dashboard or report from a CSV or Excel file, wants an existing Power BI report to look better, asks for other colours or layouts, shares a design they like, or complains that dashboards look the same or look AI-made.
---

# Designing Power BI reports

Use the `tastemaker` tools. They do the statistics, layout, colour and checking. You do the thinking and the writing.

## A new report from a data file

1. If this is the first report for this person, ask where their earlier ones are and call `remember_reports`. If they have a brand colour, note it and pass it as `accent`.
2. `check_data`. If something is serious, tell the person before going on.
3. `study_data`. Read the findings, and the list of things that are not findings.
4. Write the story (below).
5. `propose_designs` with the story. Show the picture. Say in one line each what the designs are good for, and let the person choose.
6. `build_report`, then `photograph_report`.
7. Look at every picture as a strict designer would: anything cut off, crowded, empty, misaligned or hard to read? Any title that says nothing? Fix the story or choose another design, and build again.
8. Show the pictures. Give the path of the `.pbip` file, and mention that it asks for one refresh when first opened.

## Pages and charts

One page is usually enough. Add `pages` only for questions the reader really has, and name each after its subject. Never add analysis, detail or about pages out of habit; `extras` is for when someone asks.

Choose each chart by its question, and use at least three different kinds on a page with four charts:

| Question | Chart |
|---|---|
| Who is ahead? | `bars` |
| What is it made of? | `treemap`, `donut` (up to 5 parts) |
| Do two numbers go together? | `scatter` |
| How is a number spread? | `histogram` |
| Who is above or below average? | `deviation` |
| How close are the groups? | `strip` |
| How did it change? | `line`, `area`, `combo` |
| Two groupings at once? | `matrix`, `stack`, `multiples` |

Do not build a headline on a group with fewer than 5 rows.

## Writing the story

Write like a good analyst to a busy manager: calm, exact, no hype.

- **Title** (`kicker`): what the report is about. "Customer retention", not "Customer Retention Analytics Dashboard 2025".
- **Headline**: the one thing to know. "Returns rise sharply when delivery takes eight days or more."
- **Figures** (`briefs`): four or five. Each has a name, the number, and something to judge it by: a comparison, a part of the whole, a range.
- **Lead chart**: the evidence for the headline.
- **Support charts**: the two or three questions the reader asks next.
- **Chart titles** are statements: "Clothing is the largest category". The note under the title says what is measured: "Revenue, by category".
- **Numbers are placeholders**, never typed. Sentences that make a claim carry a condition, so they change when the data does.
- If something makes no difference, saying so is useful: "Order value is steady through the year."

Do not write about anything that `study_data` lists as not a finding, except to say that it makes no difference. Do not explain why something happens unless the data shows it.

## An existing report

1. `critique_report` to see what makes it look generated or hard to read.
2. `restyle_report`. It keeps every page, field and number, turns pies into bars, and can be undone with `undo_change`.
3. Reword titles that only name their fields, with `change_visuals`.
4. `tidy_layout` and `check_accessibility` with `fix` set to true.
5. `photograph_report`, and look.

## A new page on an existing model

`add_page` designs a whole page from the measures and columns of a project, in the style of the report: key figures, a main chart, and others around it. Read `project_overview` first for the names. Choose one question for the page, put its answer in the subtitle, and give every chart a title that says something. Then photograph it.

## Taste

Professional is the default, and it is usually right: white or light grey, one muted colour, one typeface family, space instead of boxes. Use colour to point at the one thing that matters, never to decorate. Offer `bold` designs only when someone wants a single striking page for a talk, a post or a newsletter.

When the person shows you a design they like, call `learn_taste` with the picture. When they dislike one, call it with `liked` set to false.
