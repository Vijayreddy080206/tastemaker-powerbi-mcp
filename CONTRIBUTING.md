# Contributing

Bug reports, ideas and pull requests are welcome. A picture of a page that looks wrong helps more than a long
description. Please leave out confidential data.

## Before you send a change

```powershell
cargo fmt
```
```powershell
cargo clippy --release
```
```powershell
cargo test
```

If you changed how pages look, build a report and run `tastemaker photo` on it. Tests cannot see whether
something is beautiful.

## How the code is organised

| File | What it does |
|---|---|
| `data.rs` | Reads CSV and Excel files and works out what each column is for |
| `insight.rs`, `stats.rs` | Finds what is worth saying, and what is only noise |
| `live.rs` | Sentences whose numbers are calculated by Power BI |
| `story.rs` | What a report says, apart from how it looks |
| `style.rs`, `color.rs`, `face.rs` | Designs, colours and the measuring of type |
| `compose.rs`, `compose/pro.rs`, `svg.rs` | Turns a story and a design into pages |
| `compose/page.rs` | Designs pages on a model that exists already |
| `choose.rs`, `memory.rs`, `learn.rs` | Picks designs that differ from earlier reports and suit the person |
| `critic.rs` | Recognises the habits of generated reports |
| `pbir.rs`, `tmdl.rs`, `dax.rs` | The file formats of Power BI, and its formula language |
| `project.rs`, `advise.rs`, `edit.rs` | Works on existing projects |
| `camera.rs`, `engine.rs` | Talks to Power BI Desktop |
| `tools.rs`, `app.rs`, `mcp.rs` | The tools, and the server that offers them |
| `install.rs` | Sets it up in AI assistants |
| `plugin.json`, `mcp_config.json`, `skills/`, `scripts/` | What makes this folder a plugin for Antigravity |

## Rules worth keeping

- **Professional is the default.** A new design has to suit a Monday morning meeting.
- **One colour points, the rest is quiet.**
- **Nothing is claimed that was not tested.** A difference that chance could give is not a finding.
- **Nothing is left out in silence.** An axis with an order shows every value; a list that is cut says so.
- **Nothing is half done.** Changes to files go through `Change`, so they can be undone.
- **No more than fifty tools.** Assistants choose worse from a long list. Extend a tool before adding one.
- **No open-ended objects in tool descriptions.** Gemini refuses the whole server over a single one. A test
  checks this.
- **Beware of DAX names.** `before`, `top`, `move` and many others are reserved, so variables in generated
  formulas use two words: `prior_value`.

## The GNU toolchain on Windows

If you build with `x86_64-pc-windows-gnu`, some libraries need `dlltool.exe` on the PATH. `rustup component
add llvm-tools` brings `llvm-ar.exe`; a copy of it named `dlltool.exe` does the job. The usual MSVC toolchain
needs nothing extra.
