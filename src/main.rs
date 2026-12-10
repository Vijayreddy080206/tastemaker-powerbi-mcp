//! Tastemaker: a design brain for Power BI.
mod advise;
mod app;
mod camera;
mod choose;
mod color;
mod compose;
mod critic;
mod data;
mod dax;
mod edit;
mod engine;
mod face;
mod insight;
mod install;
mod learn;
mod live;
mod mcp;
mod memory;
mod pbir;
mod project;
mod stats;
mod story;
mod style;
mod svg;
mod tmdl;
mod tools;

use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};

const HELP: &str = "tastemaker: a Power BI expert with taste

Set up
  tastemaker install [--client antigravity]       add it to an AI assistant
        (antigravity, claude, cursor, vscode, gemini)
  tastemaker uninstall [--client antigravity]
  tastemaker doctor                               check that everything it needs is there

Design a report from a CSV or Excel file
  tastemaker study <data>                         what is worth saying
  tastemaker propose <data> [--story s.json]      a few designs, unlike your earlier reports
        [--count 3] [--style executive] [--bold] [--accent #0B5CAB] [--out designs.png]
  tastemaker build <data> <folder> --design <id>  write the Power BI project
        [--name Report] [--story s.json] [--accent #0B5CAB]
  tastemaker photo <project.pbip> [--out folder]  photograph it and check its numbers
  tastemaker critique <project.pbip>              how generated does a report look, and why
  tastemaker remember <path>...                   stay away from the look of these reports
  tastemaker taste <picture> [--dislike]          lean towards (or away from) this design

Everything else
  tastemaker call <tool> [arguments.json]         run any of the assistant's tools by hand
  tastemaker mcp                                  serve the tools to an AI assistant";

type Options = Vec<(String, String)>;

/// Splits the arguments into plain ones and --options.
fn parse(args: Vec<String>) -> Result<(Vec<String>, Options)> {
    let (mut plain, mut options) = (vec![], vec![]);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.strip_prefix("--") {
            Some(k @ ("dislike" | "bold")) => options.push((k.into(), String::new())),
            Some(k) if ["story", "count", "style", "out", "design", "name", "tweaks", "scale", "notes", "sheet", "accent", "client"].contains(&k) => {
                options.push((k.into(), it.next().with_context(|| format!("--{k} needs a value"))?));
            }
            Some(k) => bail!("unknown option --{k}\n\n{HELP}"),
            None => plain.push(a),
        }
    }
    Ok((plain, options))
}

fn json(path: Option<&str>) -> Result<Option<Value>> {
    path.map(|p| {
        let s = std::fs::read_to_string(p).with_context(|| format!("cannot read {p}"))?;
        serde_json::from_str(s.trim_start_matches('\u{feff}')).with_context(|| format!("{p} is not valid JSON"))
    })
    .transpose()
}

fn run() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || ["help", "--help", "-h"].contains(&args[0].as_str()) {
        println!("{HELP}");
        return Ok(());
    }
    let what = args.remove(0);
    let (plain, options) = parse(args)?;
    let opt = |k: &str| options.iter().find(|o| o.0 == k).map(|o| o.1.as_str());
    let at = |i: usize, name: &str| plain.get(i).map(Path::new).with_context(|| format!("{what} needs {name}\n\n{HELP}"));
    let reply = match what.as_str() {
        "study" => app::study_data(at(0, "a data file")?, opt("sheet"))?,
        "propose" => app::propose(at(0, "a data file")?, opt("sheet"), json(opt("story"))?.as_ref(), opt("style"), opt("bold").is_some(), opt("accent"), opt("count").unwrap_or("3").parse().context("--count should be a number")?, Path::new(opt("out").unwrap_or("designs.png")))?,
        "build" => app::make_report(at(0, "a data file")?, opt("sheet"), at(1, "a folder")?, opt("name").unwrap_or("Report"), opt("design").context("build needs --design, an id from propose")?, json(opt("tweaks"))?.as_ref(), opt("accent"), json(opt("story"))?.as_ref())?,
        "photo" => app::photo(at(0, "a project")?, opt("out").map(Path::new), opt("scale").unwrap_or("1.2").parse().context("--scale should be a number")?)?,
        "critique" => app::critique(at(0, "a project")?)?,
        "remember" => {
            at(0, "a path")?;
            app::remember(&plain.iter().map(PathBuf::from).collect::<Vec<_>>())?
        }
        "taste" => app::taste(at(0, "a picture")?, opt("dislike").is_none(), opt("notes").unwrap_or(""))?,
        "call" => {
            let arguments = match plain.get(1) {
                Some(a) if a.trim_start().starts_with('{') => serde_json::from_str(a).context("the arguments are not valid JSON")?,
                file => json(file.map(|f| f.as_str()))?.unwrap_or(Value::Null),
            };
            mcp::run(&at(0, "the name of a tool")?.to_string_lossy(), &arguments)?
        }
        "install" => install::install(opt("client"))?,
        "uninstall" => install::uninstall(opt("client"))?,
        "doctor" => install::doctor()?,
        "mcp" => return mcp::serve(),
        other => bail!("unknown command \"{other}\"\n\n{HELP}"),
    };
    println!("{}", reply.text.trim_end());
    for i in reply.images.iter().filter(|_| what == "propose") {
        println!("\nPicture: {}", i.display());
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}
