//! Adds the program to an AI assistant, and checks that everything it needs is there.
//!
//! For Antigravity it installs itself as a plugin: the program, its settings and its skills in one folder
//! that can be switched off or removed as a whole. For other assistants it adds one entry to their settings
//! and keeps a copy of the file as it was.
use crate::app::Reply;
use crate::data::some;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const PLUGIN: &str = include_str!("../plugin.json");
const LOGO: &str = include_str!("../assets/logo.svg");
const SKILLS: [(&str, &str); 3] = [("powerbi-report-design", include_str!("../skills/powerbi-report-design/SKILL.md")), ("powerbi-model-care", include_str!("../skills/powerbi-model-care/SKILL.md")), ("powerbi-live-report", include_str!("../skills/powerbi-live-report/SKILL.md"))];

const CLIENTS: [&str; 5] = ["antigravity", "claude", "cursor", "vscode", "gemini"];

fn home() -> Result<PathBuf> {
    std::env::var_os("TASTEMAKER_USER").or_else(|| std::env::var_os("USERPROFILE")).or_else(|| std::env::var_os("HOME")).map(PathBuf::from).context("there is no home folder")
}

fn slashes(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn write(p: &Path, text: &str) -> Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(p, text).with_context(|| format!("cannot write {}", p.display()))
}

/// Copies this program to where it will stay.
fn settle(to: &Path) -> Result<()> {
    let me = std::env::current_exe()?;
    if me.canonicalize().ok() == to.canonicalize().ok() && to.exists() {
        return Ok(());
    }
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::copy(&me, to).map(|_| ()).with_context(|| format!("cannot copy the program to {}. If an assistant is using it, close the assistant and try again", to.display()))
}

fn plugin_dir() -> Result<PathBuf> {
    Ok(home()?.join(".gemini").join("config").join("plugins").join("tastemaker"))
}

/// The settings file of an assistant, and the name of the list of servers in it.
fn settings(client: &str) -> Result<(PathBuf, &'static str)> {
    let h = home()?;
    let roaming = if std::env::var_os("TASTEMAKER_USER").is_some() { h.join("AppData").join("Roaming") } else { std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| h.join("AppData").join("Roaming")) };
    Ok(match client {
        "claude" => (roaming.join("Claude").join("claude_desktop_config.json"), "mcpServers"),
        "cursor" => (h.join(".cursor").join("mcp.json"), "mcpServers"),
        "vscode" => (roaming.join("Code").join("User").join("mcp.json"), "servers"),
        "gemini" => (h.join(".gemini").join("settings.json"), "mcpServers"),
        _ => bail!("\"{client}\" is not an assistant I know; use one of: {}", CLIENTS.join(", ")),
    })
}

fn server(program: &Path, long: bool) -> Value {
    let mut v = json!({"command": slashes(program), "args": ["mcp"]});
    if long {
        // Opening Power BI and loading data takes longer than the usual limit.
        v["timeoutSeconds"] = json!(600);
    }
    v
}

fn read_settings(f: &Path) -> Result<Value> {
    match std::fs::read_to_string(f) {
        Ok(s) if !s.trim().is_empty() => serde_json::from_str(s.trim_start_matches('\u{feff}')).with_context(|| format!("{} is not plain JSON, so it was left alone. Add the server there by hand; the README shows how", f.display())),
        _ => Ok(json!({})),
    }
}

/// Changes one settings file, keeping the old one beside it.
fn change(f: &Path, edit: impl FnOnce(&mut Value)) -> Result<()> {
    let mut v = read_settings(f)?;
    if f.exists() {
        std::fs::copy(f, f.with_extension("json.before-tastemaker"))?;
    }
    edit(&mut v);
    write(f, &serde_json::to_string_pretty(&v)?)
}

pub fn install(client: Option<&str>) -> Result<Reply> {
    let client = client.unwrap_or("antigravity").to_lowercase();
    let mut r = Reply::default();
    if client == "antigravity" {
        let dir = plugin_dir()?;
        let program = dir.join("bin").join("tastemaker.exe");
        settle(&program)?;
        write(&dir.join("plugin.json"), PLUGIN)?;
        write(&dir.join("assets").join("logo.svg"), LOGO)?;
        write(&dir.join("mcp_config.json"), &serde_json::to_string_pretty(&json!({"mcpServers": {"tastemaker": server(&program, true)}}))?)?;
        for (name, text) in SKILLS {
            write(&dir.join("skills").join(name).join("SKILL.md"), text)?;
        }
        r.text = format!("Installed the Tastemaker plugin for Antigravity in {}.\nRestart Antigravity, or refresh its MCP servers. Then ask: \"Design a professional dashboard from C:\\Data\\sales.xlsx\".", dir.display());
    } else {
        let (file, list) = settings(&client)?;
        let program = home()?.join(".tastemaker").join("bin").join("tastemaker.exe");
        settle(&program)?;
        change(&file, |v| {
            if !v[list].is_object() {
                v[list] = json!({});
            }
            v[list]["tastemaker"] = server(&program, false);
        })?;
        r.text = format!("Added Tastemaker to {}. Restart the assistant to see it.", file.display());
    }
    Ok(r)
}

pub fn uninstall(client: Option<&str>) -> Result<Reply> {
    let client = client.unwrap_or("antigravity").to_lowercase();
    let mut r = Reply::default();
    if client == "antigravity" {
        let dir = plugin_dir()?;
        if !dir.exists() {
            bail!("Tastemaker is not installed in Antigravity");
        }
        std::fs::remove_dir_all(&dir).with_context(|| format!("cannot remove {}. Close Antigravity and try again", dir.display()))?;
        r.text = "Removed the Tastemaker plugin from Antigravity.".into();
    } else {
        let (file, list) = settings(&client)?;
        if read_settings(&file)?[list].get("tastemaker").is_none() {
            bail!("Tastemaker is not in {}", file.display());
        }
        change(&file, |v| {
            if let Some(o) = v[list].as_object_mut() {
                o.remove("tastemaker");
            }
        })?;
        r.text = format!("Removed Tastemaker from {}.", file.display());
    }
    r.text += " What it remembers of your reports stays in the .tastemaker folder of your user folder; delete that too if you like.";
    Ok(r)
}

pub fn doctor() -> Result<Reply> {
    let mut o = format!("Tastemaker {}\n", env!("CARGO_PKG_VERSION"));
    let mut line = |good: bool, says: String| o += &format!("{} {says}\n", if good { "ok     " } else { "MISSING" });
    let found = std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$a = Get-AppxPackage Microsoft.MicrosoftPowerBIDesktop; if ($a) { $a.Version } elseif (Test-Path \"$env:ProgramFiles\\Microsoft Power BI Desktop\\bin\\PBIDesktop.exe\") { (Get-Item \"$env:ProgramFiles\\Microsoft Power BI Desktop\\bin\\PBIDesktop.exe\").VersionInfo.FileVersion }",
        ])
        .output()
        .map(|x| String::from_utf8_lossy(&x.stdout).trim().to_string())
        .unwrap_or_default();
    line(!found.is_empty(), if found.is_empty() { "Power BI Desktop. Install it from the Microsoft Store. Designing and editing projects work without it; photographs and open reports do not".into() } else { format!("Power BI Desktop {found}") });
    let open = crate::engine::windows();
    match open.first() {
        Some(w) => {
            let ms = crate::engine::query(w.pid, "EVALUATE ROW(\"v\", 1)", 1);
            line(
                ms.is_ok(),
                match ms {
                    Ok(_) => format!("connection to the open report {}", w.file),
                    Err(e) => format!("connection to the open report: {e}"),
                },
            );
        }
        None => o += "-       No report is open, so the live connection was not tried. Open one and run this again.\n",
    }
    let mut line = |good: bool, says: String| o += &format!("{} {says}\n", if good { "ok     " } else { "MISSING" });
    let dir = plugin_dir()?;
    if home()?.join(".gemini").exists() {
        line(dir.join("plugin.json").exists(), if dir.join("plugin.json").exists() { "Antigravity plugin".into() } else { "Antigravity plugin. Run: tastemaker install".into() });
        // Two servers for the same job confuse an assistant.
        let file = home()?.join(".gemini").join("config").join("mcp_config.json");
        let servers = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok()).unwrap_or(Value::Null);
        let others: Vec<&String> = servers["mcpServers"].as_object().into_iter().flatten().filter(|(n, v)| *n != "tastemaker" && v["disabled"] != true && ["powerbi", "pbi"].iter().any(|w| n.to_lowercase().replace(['-', '_', ' '], "").contains(w))).map(|x| x.0).collect();
        if !others.is_empty() {
            o += &format!("-       Antigravity has another Power BI server switched on ({}). If it picks the wrong one, switch that off.\n", others.iter().map(|n| n.as_str()).collect::<Vec<_>>().join(", "));
        }
    }
    let m = crate::memory::Memory::open()?;
    o += &format!("ok      memory: {}, {} of taste", some(m.reports.len(), "page"), some(m.taste.len(), "picture"));
    Ok(Reply { text: o, images: vec![] })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_names_the_same_version() {
        let v = env!("CARGO_PKG_VERSION");
        assert!(PLUGIN.contains(&format!("\"version\": \"{v}\"")) && include_str!("../scripts/start.cmd").contains(&format!("VERSION={v}")));
    }

    #[test]
    fn it_moves_in_and_out_without_a_trace() {
        let h = std::env::temp_dir().join(format!("tm_home_{}", std::process::id()));
        std::fs::remove_dir_all(&h).ok();
        std::fs::create_dir_all(h.join(".cursor")).unwrap();
        let file = h.join(".cursor").join("mcp.json");
        std::fs::write(&file, r#"{"mcpServers": {"other": {"command": "x", "env": {"KEY": "secret"}}}, "more": 1}"#).unwrap();
        std::env::set_var("TASTEMAKER_USER", &h);
        install(None).unwrap();
        let p = plugin_dir().unwrap();
        let c: Value = serde_json::from_str(&std::fs::read_to_string(p.join("mcp_config.json")).unwrap()).unwrap();
        assert!(Path::new(c["mcpServers"]["tastemaker"]["command"].as_str().unwrap()).exists());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(p.join("plugin.json")).unwrap()).unwrap();
        assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
        for (name, text) in SKILLS {
            assert!(text.starts_with("---\n") && text.contains(&format!("name: {name}\n")) && text.contains("\ndescription: "), "{name}");
            assert!(p.join("skills").join(name).join("SKILL.md").exists());
        }
        install(Some("cursor")).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert!(v["mcpServers"]["tastemaker"].is_object() && v["mcpServers"]["other"]["env"]["KEY"] == "secret" && v["more"] == 1);
        uninstall(Some("cursor")).unwrap();
        uninstall(None).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert!(v["mcpServers"].get("tastemaker").is_none() && v["mcpServers"]["other"].is_object() && !p.exists());
        assert!(install(Some("notepad")).is_err());
        std::fs::write(&file, "{ // a comment\n}").unwrap();
        assert!(install(Some("cursor")).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ // a comment\n}");
        std::env::remove_var("TASTEMAKER_USER");
        std::fs::remove_dir_all(h).ok();
    }
}
