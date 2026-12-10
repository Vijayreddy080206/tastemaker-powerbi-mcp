//! Photographs a project in Power BI Desktop and reads its numbers back.
//!
//! It works on a throwaway copy in its own minimized window, loads the data, takes the pictures and
//! closes the window again. The project itself, and any window a person has open, are never touched.
use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Spare room above the copied page. Power BI lays its message bars over the top of the canvas, and
/// this is what they cover.
const BAND: f64 = 170.0;
const PIPE: &str = "pbi-desktop-bridge-";

#[derive(Debug, Default)]
pub struct Shot {
    /// Page name and picture.
    pub photos: Vec<(String, PathBuf)>,
    /// What each measure asked for came to, as Power BI calculates it.
    pub values: BTreeMap<String, String>,
    pub problems: Vec<String>,
}

// ---- the bridge: JSON messages over a named pipe ------------------------------------------------

fn exchange(pid: u32, method: &str, params: &Value) -> Result<Value> {
    let mut pipe = std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\{PIPE}{pid}"))?;
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string();
    pipe.write_all(format!("Content-Length: {}\r\n\r\n{body}", body.len()).as_bytes())?;
    pipe.flush()?;
    loop {
        let mut head = vec![];
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            pipe.read_exact(&mut byte)?;
            head.push(byte[0]);
            if head.len() > 8192 {
                bail!("Power BI sent something that is not a message");
            }
        }
        let head = String::from_utf8_lossy(&head).to_lowercase();
        let n: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse().ok()).context("Power BI sent a message without a length")?;
        let mut body = vec![0u8; n.min(512 << 20)];
        pipe.read_exact(&mut body)?;
        let v: Value = serde_json::from_slice(&body)?;
        if v.get("id").is_some() {
            return Ok(v);
        }
    }
}

/// One request, given up on after `secs`. Waits while Power BI says it is busy loading.
pub fn ask(pid: u32, method: &str, args: Value, secs: u64) -> Result<Value> {
    let end = Instant::now() + Duration::from_secs(secs);
    let mut wrapped = true;
    let mut slow = 0;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            bail!("Power BI did not answer {method} within {secs} seconds");
        }
        let params = if wrapped { json!({"client": "tastemaker", "args": args}) } else { args.clone() };
        let (tx, rx) = mpsc::channel();
        let m = method.to_string();
        // A pipe read cannot be interrupted, so it waits on a thread of its own.
        std::thread::spawn(move || tx.send(exchange(pid, &m, &params)).ok());
        let reply = rx.recv_timeout(left).map_err(|_| anyhow!("Power BI did not answer {method} within {secs} seconds"))??;
        let Some(e) = reply.get("error").filter(|e| !e.is_null()) else { return Ok(reply["result"].clone()) };
        match e["code"].as_i64() {
            Some(-32502) | Some(-32511) => std::thread::sleep(Duration::from_secs(1)),
            Some(-32602) if wrapped => wrapped = false, // an earlier build, which takes the arguments bare
            Some(-32504) if slow < 2 => slow += 1,      // the first drawing of a page can be slow
            _ if slow < 6 && e["message"].as_str().is_some_and(|m| m.contains("not available")) => {
                slow += 1; // the page has not been drawn yet
                std::thread::sleep(Duration::from_secs(3));
            }
            _ => bail!("Power BI refused {method}: {}", e["message"].as_str().unwrap_or("no reason given")),
        }
    }
}

pub fn windows() -> Vec<u32> {
    let Ok(d) = std::fs::read_dir(r"\\.\pipe\") else { return vec![] };
    d.flatten().filter_map(|e| e.file_name().to_string_lossy().strip_prefix(PIPE).and_then(|p| p.parse().ok())).collect()
}

pub fn plain(p: &str) -> String {
    p.trim_start_matches(r"\\?\").replace('/', "\\").to_lowercase()
}

// ---- PowerShell, for what the bridge cannot do --------------------------------------------------

fn shell(script: &str, secs: u64) -> Result<String> {
    let wide: Vec<u8> = script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let code = base64::engine::general_purpose::STANDARD.encode(wide);
    let mut child = Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &code]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().context("cannot start PowerShell")?;
    let mut out = child.stdout.take().context("PowerShell has no output")?;
    let reader = std::thread::spawn(move || {
        let mut s = vec![];
        out.read_to_end(&mut s).ok();
        String::from_utf8_lossy(&s).to_string()
    });
    let end = Instant::now() + Duration::from_secs(secs);
    while child.try_wait()?.is_none() {
        if Instant::now() > end {
            child.kill().ok();
            bail!("loading the data took more than {secs} seconds");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(reader.join().unwrap_or_default())
}

/// Loads the data and evaluates measures, through the query library that comes with Power BI.
const LOAD: &str = r#"
$ErrorActionPreference = 'Stop'; $ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$out = @{ errors = @(); values = @() }
try {
  $as = $null
  foreach ($i in 1..30) {
    $as = Get-CimInstance Win32_Process -Filter "Name='msmdsrv.exe' AND ParentProcessId=__PID__" | Select-Object -First 1
    if ($as) { $port = (Get-NetTCPConnection -OwningProcess $as.ProcessId -State Listen -ErrorAction SilentlyContinue | Select-Object -First 1).LocalPort }
    if ($port) { break }
    Start-Sleep -Milliseconds 500
  }
  if (-not $port) { throw 'the data engine did not start' }
  $places = @()
  if ($env:ADOMD_DLL_PATH) { $places += $env:ADOMD_DLL_PATH }
  $places += @(Get-AppxPackage Microsoft.MicrosoftPowerBIDesktop | ForEach-Object { Join-Path $_.InstallLocation 'bin' })
  $places += (Join-Path $env:ProgramFiles 'Microsoft Power BI Desktop\bin')
  $type = $null
  foreach ($p in $places) {
    $files = if (Test-Path $p -PathType Leaf) { @(Get-Item $p) } elseif (Test-Path $p) { @('Microsoft.PowerBI.AdomdClient.dll', 'Microsoft.AnalysisServices.AdomdClient.dll' | ForEach-Object { if (Test-Path (Join-Path $p $_)) { Get-Item (Join-Path $p $_) } }) + @(if ($p -eq $env:ADOMD_DLL_PATH) { Get-ChildItem $p -Recurse -Filter 'Microsoft.AnalysisServices.AdomdClient.dll' }) } else { @() }
    foreach ($f in $files) { try { $a = [Reflection.Assembly]::LoadFrom($f.FullName); $type = $a.GetType('Microsoft.AnalysisServices.AdomdClient.AdomdConnection'); if ($type) { break } } catch { } }
    if ($type) { break }
  }
  if (-not $type) { throw 'no query library was found; set ADOMD_DLL_PATH to the folder of Microsoft.AnalysisServices.AdomdClient.dll' }
  $c = [Activator]::CreateInstance($type, @("Data Source=localhost:$port"))
  $c.Open()
  $q = $c.CreateCommand(); $q.CommandTimeout = 600
  $q.CommandText = 'SELECT [CATALOG_NAME] FROM $SYSTEM.DBSCHEMA_CATALOGS'
  $r = $q.ExecuteReader(); [void]$r.Read(); $db = $r.GetString(0); $r.Close()
  $q.CommandText = '{"refresh":{"type":"full","objects":[{"database":"' + $db + '"}]}}'
  [void]$q.ExecuteNonQuery()
  $bad = @{}; $have = @{}
  $q.CommandText = 'SELECT [Name], [ErrorMessage] FROM $SYSTEM.TMSCHEMA_MEASURES'
  $r = $q.ExecuteReader()
  while ($r.Read()) { $have[$r.GetString(0)] = 1; if (-not $r.IsDBNull(1) -and $r.GetValue(1)) { $bad[$r.GetString(0)] = 1; $why = [string]$r.GetValue(1); if ($why.Length -gt 160) { $why = $why.Substring(0, 160) + '...' }; $out.errors += ('the measure "' + $r.GetString(0) + '" does not work: ' + $why) } }
  $r.Close()
  $ask = ConvertFrom-Json ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('__ASK__')))
  $ask = @($ask | Where-Object { $have[$_] -and -not $bad[$_] })
  for ($i = 0; $i -lt $ask.Count; $i += 40) {
    $part = @($ask[$i..([Math]::Min($i + 39, $ask.Count - 1))])
    $n = 0
    $q.CommandText = 'EVALUATE ROW(' + (($part | ForEach-Object { '"c' + ($n++) + '", [' + $_.Replace(']', ']]') + ']' }) -join ', ') + ')'
    $r = $q.ExecuteReader(); [void]$r.Read()
    for ($j = 0; $j -lt $part.Count; $j++) { $v = if ($r.IsDBNull($j)) { '' } else { [Convert]::ToString($r.GetValue($j), [Globalization.CultureInfo]::InvariantCulture) }; $out.values += @{ name = $part[$j]; value = $v } }
    $r.Close()
  }
  $c.Close()
} catch { $e = $_.Exception; while ($e.InnerException) { $e = $e.InnerException }; $out.errors += $e.Message }
'TM:' + (ConvertTo-Json $out -Depth 4 -Compress)
"#;

// ---- the throwaway copy -------------------------------------------------------------------------

fn copy(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from).with_context(|| format!("cannot read {}", from.display()))? {
        let e = e?;
        let name = e.file_name();
        if name == ".pbi" {
            continue; // the data cache and personal settings
        }
        if e.file_type()?.is_dir() {
            copy(&e.path(), &to.join(name))?;
        } else {
            std::fs::copy(e.path(), to.join(name))?;
        }
    }
    Ok(())
}

fn json_file(p: &Path) -> Result<Value> {
    let b = std::fs::read(p).with_context(|| format!("cannot read {}", p.display()))?;
    serde_json::from_slice(b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b)).with_context(|| format!("{} is not valid JSON", p.display()))
}

/// The copy and the window showing it, both gone when this is dropped.
struct Copy {
    dir: PathBuf,
    pid: Option<u32>,
}

impl Drop for Copy {
    fn drop(&mut self) {
        if let Some(pid) = self.pid {
            Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).stdout(Stdio::null()).stderr(Stdio::null()).status().ok();
            std::thread::sleep(Duration::from_millis(800));
        }
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

/// (id, name, width, height) of each visible page, in order.
type Pages = Vec<(String, String, f64, f64)>;

fn make_copy(pbip: &Path) -> Result<(Copy, Pages)> {
    let report = crate::pbir::report_dir(pbip)?;
    let link = json_file(&report.join("definition.pbir"))?;
    let model = link.pointer("/datasetReference/byPath/path").and_then(Value::as_str).context("this report uses a data model on a server, which cannot be copied")?;
    let model = report.join(model);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis() % 100_000_000;
    let c = Copy { dir: std::env::temp_dir().join(format!("tm{stamp}")), pid: None };
    copy(&report, &c.dir.join("R.Report"))?;
    copy(&model, &c.dir.join("M.SemanticModel"))?;
    let mut link = link.clone();
    link["datasetReference"]["byPath"]["path"] = json!("../M.SemanticModel");
    std::fs::write(c.dir.join("R.Report").join("definition.pbir"), link.to_string())?;
    std::fs::write(c.dir.join("P.pbip"), json!({"$schema": "https://developer.microsoft.com/json-schemas/fabric/pbip/pbipProperties/1.0.0/schema.json", "version": "1.0", "artifacts": [{"report": {"path": "R.Report"}}], "settings": {"enableAutoRecovery": false}}).to_string())?;

    let root = c.dir.join("R.Report").join("definition").join("pages");
    let order = json_file(&root.join("pages.json")).context("this report is not in the PBIR format; save it once as a project in a current Power BI Desktop")?;
    let mut pages = vec![];
    for id in order["pageOrder"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let f = root.join(id).join("page.json");
        let mut p = json_file(&f)?;
        if p["visibility"].as_str().is_some_and(|v| v != "AlwaysVisible") {
            continue;
        }
        let (w, h) = (p["width"].as_f64().unwrap_or(1280.0), p["height"].as_f64().unwrap_or(720.0));
        pages.push((id.to_string(), p["displayName"].as_str().unwrap_or(id).to_string(), w, h));
        p["height"] = json!(h + BAND);
        std::fs::write(&f, p.to_string())?;
        for v in std::fs::read_dir(root.join(id).join("visuals")).into_iter().flatten().flatten() {
            let f = v.path().join("visual.json");
            let mut v = json_file(&f)?;
            if v.get("parentGroupName").is_none() {
                v["position"]["y"] = json!(v["position"]["y"].as_f64().unwrap_or(0.0) + BAND);
                std::fs::write(&f, v.to_string())?;
            }
        }
    }
    if pages.is_empty() {
        bail!("this report has no visible pages");
    }
    Ok((c, pages))
}

/// Starts a report in Power BI Desktop, whichever way that was installed.
pub fn start(file: &Path, minimized: bool) -> Result<()> {
    shell(&format!("Start-Process -FilePath '{}' -WindowStyle {}", file.display().to_string().replace('\'', "''"), if minimized { "Minimized" } else { "Normal" }), 60).map(|_| ())
}

/// Photographs a page once it has stopped changing, so nothing is caught half drawn.
pub fn snap_settled(pid: u32, page: &str, area: (f64, f64, f64), scale: f64, file: &Path) -> Result<bool> {
    let mut exact = snap(pid, page, area, scale, file)?;
    let mut last = image::open(file)?.to_rgb8();
    for _ in 0..8 {
        std::thread::sleep(Duration::from_millis(1100));
        exact = snap(pid, page, area, scale, file)?;
        let now = image::open(file)?.to_rgb8();
        let moved = if now.dimensions() == last.dimensions() { now.as_raw().iter().zip(last.as_raw()).filter(|(a, b)| a.abs_diff(**b) > 24).count() } else { usize::MAX };
        if moved < 200 {
            break;
        }
        last = now;
    }
    Ok(exact)
}

/// Photographs one page of an open window. `area` is (top, width, height) in the page's own measure.
/// Returns false if only the whole window could be had.
pub fn snap(pid: u32, page: &str, area: (f64, f64, f64), scale: f64, file: &Path) -> Result<bool> {
    // The last line shows the page tabs.
    let args = json!({"pageId": page, "scale": scale, "region": {"x": 0.0, "y": area.0, "width": area.1, "height": area.2 - 4.0}});
    let (r, exact) = match ask(pid, "report.snapshot.capture/v2", args, 120) {
        Ok(r) => (r, true),
        // Some reports and older builds only give the whole window, with its margins.
        Err(_) => (ask(pid, "report.snapshot.capture/v1", json!({"pageId": page, "scale": scale}), 120).context("Power BI Desktop will not photograph this report. That happens with some reports whoever asks; open it yourself to look at it")?, false),
    };
    let data = r["payload"].as_str().context("Power BI returned no picture")?;
    let png = base64::engine::general_purpose::STANDARD.decode(data.rsplit(',').next().unwrap_or(data))?;
    std::fs::write(file, png).with_context(|| format!("cannot write {}", file.display()))?;
    Ok(exact)
}

/// Photographs every page of a project (six at most) into `out`, and evaluates the measures in `want`.
pub fn photograph(pbip: &Path, out: &Path, want: &[String], scale: f64) -> Result<Shot> {
    if !cfg!(windows) {
        bail!("Power BI Desktop runs on Windows only, so the report cannot be photographed here");
    }
    let (mut c, pages) = make_copy(pbip)?;
    let file = c.dir.join("P.pbip");
    start(&file, true)?;

    let wanted = plain(&file.to_string_lossy());
    let end = Instant::now() + Duration::from_secs(150);
    let pid = loop {
        let found = windows().into_iter().find(|&p| ask(p, "application.state.get/v1", json!({}), 8).is_ok_and(|s| plain(s["currentFilePath"].as_str().unwrap_or("")) == wanted));
        if let Some(p) = found {
            break p;
        }
        if Instant::now() > end {
            bail!("Power BI Desktop did not open the report within 150 seconds. Is it installed, is it waiting at a message, and is \"Enable external tool access to Power BI Desktop through secure local APIs\" on under Options, Security?");
        }
        std::thread::sleep(Duration::from_millis(1500));
    };
    c.pid = Some(pid);

    let list = base64::engine::general_purpose::STANDARD.encode(serde_json::to_string(want)?);
    let said = shell(&LOAD.replace("__PID__", &pid.to_string()).replace("__ASK__", &list), 600)?;
    let said: Value = said.lines().find_map(|l| l.trim().strip_prefix("TM:")).and_then(|j| serde_json::from_str(j).ok()).context("the data could not be loaded")?;
    let mut shot = Shot { problems: said["errors"].as_array().into_iter().flatten().filter_map(|e| e.as_str().map(String::from)).collect(), ..Default::default() };
    for v in said["values"].as_array().into_iter().flatten() {
        shot.values.insert(v["name"].as_str().unwrap_or("").into(), v["value"].as_str().unwrap_or("").into());
    }

    // The page was drawn before the data arrived. Reloading the report, not the model, draws it again.
    ask(pid, "file.reload/v1", json!({"reloadModelDefinition": false}), 90)?;
    std::thread::sleep(Duration::from_secs(4));
    std::fs::create_dir_all(out)?;
    let stem = pbip.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    for (i, (id, name, w, h)) in pages.iter().take(6).enumerate() {
        let f = out.join(if pages.len() > 1 { format!("{stem} {}.png", i + 1) } else { format!("{stem}.png") });
        if !snap_settled(pid, id, (BAND, *w, *h), scale, &f)? {
            shot.problems.push(format!("\"{name}\" could only be photographed with the window around it"));
        }
        shot.photos.push((name.clone(), f));
    }
    Ok(shot)
}
