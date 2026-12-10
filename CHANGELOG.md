# Changes

## 1.1.0

Reports no longer look alike.

- **Pages follow the question.** A report has one page unless its readers need more, and further pages are named after their subject. Analysis, Detail and About are only added when asked for.
- **Charts follow the question, too.** New: scatter, histogram, treemap, donut, deviation from average, area and combo. A story made only of bars is redrawn in better forms.
- Three new layouts: mosaic, columns and sidebar.
- Reads files as they are: currency signs, percent signs, thousands commas, stray cells, and paths such as `A|B|C`.
- Sentences about a group give way when a filter removes that group, instead of claiming 0.
- No scroll bars on bar charts: the list is cut to what fits, and says so. Groups with fewer than 5 rows are not ranked by an average. Empty groups are left out of charts.
- Titles belong to their charts, so they move with them and stay in focus mode. Tooltips show how many rows stand behind a value. Helper measures are hidden.
- A refresh survives bad cells. Building again removes every leftover of the old report, and `project_check` finds language files that keep Power BI from opening a project.
- Pictures go to `.tastemaker/previews` instead of the project folder.
- `change_visuals` sets label units, decimals and the kind of slicer. Conditions may contain values with "and" in them.

## 1.0.0

The first public version.

- Designs professional reports of four pages from CSV and Excel files, in four layouts, with your brand colour if you have one. Six bold styles for single pages.
- Finds gaps, thresholds, conditions that work together, trends and dominant groups, and tells them from chance.
- Live text that follows filters and withdraws claims the data no longer supports.
- Restyles existing reports without touching their content.
- Designs pages on models that exist already, with small charts in table rows.
- Writes numbers the way the computer is set, lakhs and crores included.
- 49 tools for data, design, open reports, models, DAX and pages, with undo.
- One-step setup for Antigravity (as a plugin with skills, also straight from GitHub), Claude Desktop, Cursor, VS Code and Gemini CLI.
