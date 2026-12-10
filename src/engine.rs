//! Works with the model inside an open Power BI Desktop.
//!
//! Power BI's data engine only speaks to Microsoft's own libraries. Those come with Power BI Desktop, so
//! nothing has to be installed: a small PowerShell process loads them once, stays running, and answers
//! requests in milliseconds.
use crate::camera::{self, plain};
use anyhow::{anyhow, bail, Context, Result};
use base64::Engine as _;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Mutex;
use std::time::Duration;

const HELPER: &str = r#"
$ErrorActionPreference = 'Stop'; $ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = New-Object Text.UTF8Encoding $false
[Threading.Thread]::CurrentThread.CurrentCulture = [Globalization.CultureInfo]::InvariantCulture
$script:types = @{}; $script:conns = @{}; $script:tom = @{}
function Find-Libraries {
  $places = @()
  if ($env:ADOMD_DLL_PATH) { $places += $env:ADOMD_DLL_PATH }
  if ($env:TOM_DLL_PATH) { $places += $env:TOM_DLL_PATH }
  $places += @(Get-AppxPackage Microsoft.MicrosoftPowerBIDesktop | ForEach-Object { Join-Path $_.InstallLocation 'bin' })
  $places += (Join-Path $env:ProgramFiles 'Microsoft Power BI Desktop\bin')
  $want = @{ 'Microsoft.AnalysisServices.AdomdClient.AdomdConnection' = @('Microsoft.PowerBI.AdomdClient.dll', 'Microsoft.AnalysisServices.AdomdClient.dll'); 'Microsoft.AnalysisServices.Tabular.Server' = @('Microsoft.PowerBI.Tabular.dll', 'Microsoft.AnalysisServices.Tabular.dll') }
  foreach ($p in $places) {
    if (-not (Test-Path $p)) { continue }
    foreach ($t in @($want.Keys)) {
      if ($script:types[$t]) { continue }
      foreach ($n in $want[$t]) {
        $f = if (Test-Path (Join-Path $p $n)) { Get-Item (Join-Path $p $n) } else { Get-ChildItem $p -Recurse -Depth 3 -Filter $n -ErrorAction SilentlyContinue | Select-Object -First 1 }
        if ($f) { try { $a = [Reflection.Assembly]::LoadFrom($f.FullName); $x = $a.GetType($t); if ($x) { $script:types[$t] = $x; break } } catch { } }
      }
    }
  }
}
function Get-Port($id) {
  foreach ($i in 1..30) {
    $as = Get-CimInstance Win32_Process -Filter "Name='msmdsrv.exe' AND ParentProcessId=$id" | Select-Object -First 1
    if ($as) { $p = (Get-NetTCPConnection -OwningProcess $as.ProcessId -State Listen -ErrorAction SilentlyContinue | Select-Object -First 1).LocalPort; if ($p) { return $p } }
    Start-Sleep -Milliseconds 400
  }
  throw 'the data engine of this window did not answer'
}
function Get-Conn($id) {
  $k = "$id"
  if ($script:conns[$k] -and $script:conns[$k].State -eq 'Open') { return $script:conns[$k] }
  if (-not $script:types['Microsoft.AnalysisServices.AdomdClient.AdomdConnection']) { Find-Libraries }
  $t = $script:types['Microsoft.AnalysisServices.AdomdClient.AdomdConnection']
  if (-not $t) { throw 'no query library was found; install Power BI Desktop, or set ADOMD_DLL_PATH' }
  $c = [Activator]::CreateInstance($t, @("Data Source=localhost:$(Get-Port $id)")); $c.Open(); $script:conns[$k] = $c; return $c
}
function Get-Model($id) {
  $k = "$id"
  if ($script:tom[$k]) { try { $m = $script:tom[$k].Databases[0].Model; [void]$m.Sync(); return $m } catch { $script:tom.Remove($k) } }
  if (-not $script:types['Microsoft.AnalysisServices.Tabular.Server']) { Find-Libraries }
  $t = $script:types['Microsoft.AnalysisServices.Tabular.Server']
  if (-not $t) { throw 'no model library was found; install Power BI Desktop, or set TOM_DLL_PATH' }
  $s = [Activator]::CreateInstance($t); $s.Connect("Data Source=localhost:$(Get-Port $id)"); $script:tom[$k] = $s; return $s.Databases[0].Model
}
function Read-Rows($c, $text, $max) {
  $q = $c.CreateCommand(); $q.CommandText = $text; $q.CommandTimeout = 300
  $w = [Diagnostics.Stopwatch]::StartNew(); $r = $q.ExecuteReader()
  try {
    $names = @(for ($i = 0; $i -lt $r.FieldCount; $i++) { $r.GetName($i) }); $rows = New-Object Collections.ArrayList; $more = $false
    while ($r.Read()) {
      if ($rows.Count -ge $max) { $more = $true; break }
      $row = @(for ($i = 0; $i -lt $names.Count; $i++) { if ($r.IsDBNull($i)) { $null } else { $v = $r.GetValue($i); if ($v -is [datetime]) { $v.ToString('yyyy-MM-dd HH:mm:ss') } elseif ($v -is [string] -or $v -is [bool]) { $v } else { [Convert]::ToString($v, [Globalization.CultureInfo]::InvariantCulture) } } })
      [void]$rows.Add($row)
    }
    return @{ columns = $names; rows = $rows; more = $more; ms = $w.ElapsedMilliseconds }
  } finally { $r.Close() }
}
function Invoke-One($m) {
  switch ($m.op) {
    'query' { return Read-Rows (Get-Conn $m.pid) $m.text $m.max }
    'as' {
      [void](Get-Conn $m.pid); $t = $script:types['Microsoft.AnalysisServices.AdomdClient.AdomdConnection']
      $c = [Activator]::CreateInstance($t, @("Data Source=localhost:$(Get-Port $m.pid);Roles=`"$($m.role.Replace('"', '""'))`"")); $c.Open()
      try { return Read-Rows $c $m.text $m.max } finally { $c.Close() }
    }
    'roles' {
      $model = Get-Model $m.pid
      return @{ roles = @(foreach ($r in $model.Roles) { @{ name = $r.Name; rules = @(foreach ($x in $r.TablePermissions) { @{ table = $x.Table.Name; filter = $x.FilterExpression } }) } }) }
    }
    'timing' {
      $c = Get-Conn $m.pid; $db = (Read-Rows $c 'SELECT [CATALOG_NAME] FROM $SYSTEM.DBSCHEMA_CATALOGS' 1).rows[0][0]; $cold = @(); $warm = @()
      [void](Get-Model $m.pid); $s = $script:tom["$($m.pid)"]
      foreach ($i in 1..$m.runs) {
        [void]$s.Execute("<ClearCache xmlns='http://schemas.microsoft.com/analysisservices/2003/engine'><Object><DatabaseID>$($s.Databases[0].ID)</DatabaseID></Object></ClearCache>")
        $cold += (Read-Rows $c $m.text 100000).ms; $warm += (Read-Rows $c $m.text 100000).ms
      }
      return @{ cold = $cold; warm = $warm }
    }
    'refresh' {
      $model = Get-Model $m.pid; $w = [Diagnostics.Stopwatch]::StartNew(); $full = [Enum]::Parse($model.GetType().Assembly.GetType('Microsoft.AnalysisServices.Tabular.RefreshType'), 'Full')
      if ($m.table) { $t = $model.Tables.Find($m.table); if (-not $t) { throw "there is no table called $($m.table)" }; $t.RequestRefresh($full) } else { $model.RequestRefresh($full) }
      [void]$model.SaveChanges(); return @{ ms = $w.ElapsedMilliseconds }
    }
    'model' {
      $model = Get-Model $m.pid
      $tables = @(foreach ($t in $model.Tables) {
        @{ name = $t.Name; hidden = $t.IsHidden; description = $t.Description
          columns = @(foreach ($c in $t.Columns) { if ("$($c.Type)" -ne 'RowNumber') { @{ name = $c.Name; type = "$($c.DataType)"; hidden = $c.IsHidden; kind = "$($c.Type)"; format = $c.FormatString; description = $c.Description } } })
          measures = @(foreach ($x in $t.Measures) { @{ name = $x.Name; expression = $x.Expression; format = $x.FormatString; folder = $x.DisplayFolder; hidden = $x.IsHidden; description = $x.Description; error = $x.ErrorMessage } }) }
      })
      $rel = @(foreach ($r in $model.Relationships) { @{ from = "$($r.FromTable.Name)[$($r.FromColumn.Name)]"; to = "$($r.ToTable.Name)[$($r.ToColumn.Name)]"; active = $r.IsActive; both = ("$($r.CrossFilteringBehavior)" -eq 'BothDirections') } })
      return @{ tables = $tables; relationships = $rel }
    }
    'measures' {
      $model = Get-Model $m.pid; $asm = $model.GetType().Assembly; $undo = @()
      try {
        foreach ($c in $m.changes) {
          $old = $null; foreach ($t in $model.Tables) { $f = $t.Measures.Find($c.name); if ($f) { $old = $f; break } }
          if ($old) { $was = @{ action = 'set'; table = $old.Table.Name; name = $old.Name; expression = $old.Expression; format = $old.FormatString; folder = $old.DisplayFolder; description = $old.Description; hidden = $old.IsHidden } }
          if ($c.action -eq 'delete') { if (-not $old) { throw "there is no measure called $($c.name)" }; $undo = @($was) + $undo; [void]$old.Table.Measures.Remove($old); continue }
          if ($c.action -eq 'rename') { if (-not $old) { throw "there is no measure called $($c.name)" }; $undo = @(@{ action = 'rename'; name = $c.new_name; new_name = $c.name }) + $undo; $old.Name = $c.new_name; continue }
          if ($old) { $undo = @($was) + $undo; $x = $old } else {
            $t = if ($c.table) { $model.Tables.Find($c.table) } else { $model.Tables | Where-Object { $_.Measures.Count -gt 0 } | Select-Object -First 1 }
            if (-not $t -and -not $c.table) { $t = $model.Tables | Select-Object -First 1 }
            if (-not $t) { throw "there is no table called $($c.table)" }
            $x = [Activator]::CreateInstance($asm.GetType('Microsoft.AnalysisServices.Tabular.Measure')); $x.Name = $c.name; $t.Measures.Add($x); $undo = @(@{ action = 'delete'; name = $c.name }) + $undo
          }
          if ($null -ne $c.expression) { $x.Expression = $c.expression; if ($c.expression.Contains('data:image/')) { $x.DataCategory = 'ImageUrl' } }
          if ($null -ne $c.format) { $x.FormatString = $c.format }
          if ($null -ne $c.folder) { $x.DisplayFolder = $c.folder }
          if ($null -ne $c.description) { $x.Description = $c.description }
          if ($null -ne $c.hidden) { $x.IsHidden = [bool]$c.hidden }
        }
        [void]$model.SaveChanges()
      } catch { try { $model.UndoLocalChanges() } catch { }; throw }
      $bad = @(foreach ($c in $m.changes) { $n = if ($c.new_name) { $c.new_name } else { $c.name }; foreach ($t in $model.Tables) { $f = $t.Measures.Find($n); if ($f -and $f.ErrorMessage) { @{ name = $n; error = $f.ErrorMessage } } } })
      return @{ undo = $undo; errors = $bad }
    }
    default { throw "unknown request $($m.op)" }
  }
}
while ($null -ne ($line = [Console]::In.ReadLine())) {
  if (-not $line) { continue }
  try { $m = ConvertFrom-Json ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($line))); $out = @{ ok = (Invoke-One $m) } }
  catch { $e = $_.Exception; while ($e.InnerException) { $e = $e.InnerException }; $out = @{ error = $e.Message } }
  [Console]::Out.WriteLine('TM:' + (ConvertTo-Json $out -Depth 8 -Compress)); [Console]::Out.Flush()
}
"#;

struct Helper {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.child.kill().ok();
        self.child.wait().ok();
    }
}

static HELPER_NOW: Mutex<Option<Helper>> = Mutex::new(None);

fn start() -> Result<Helper> {
    let wide: Vec<u8> = HELPER.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    // The script is too long for a command line, so a short one reads it from the pipe first.
    let body = base64::engine::general_purpose::STANDARD.encode(wide);
    let boot = "Invoke-Expression ([Text.Encoding]::Unicode.GetString([Convert]::FromBase64String([Console]::In.ReadLine())))";
    let mut child = Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", boot]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().context("cannot start PowerShell")?;
    let mut stdin = child.stdin.take().context("PowerShell has no input")?;
    let stdout = child.stdout.take().context("PowerShell has no output")?;
    writeln!(stdin, "{body}")?;
    let (tx, lines) = channel();
    std::thread::spawn(move || {
        for l in BufReader::new(stdout).lines().map_while(|l| l.ok()) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    Ok(Helper { child, stdin, lines })
}

/// One request to the helper, which is started when needed and restarted if it died.
fn ask(m: &Value, secs: u64) -> Result<Value> {
    if !cfg!(windows) {
        bail!("Power BI Desktop runs on Windows only");
    }
    let mut slot = HELPER_NOW.lock().unwrap_or_else(|e| e.into_inner());
    if slot.as_mut().is_none_or(|h| h.child.try_wait().ok().flatten().is_some()) {
        *slot = Some(start()?);
    }
    let h = slot.as_mut().context("the helper did not start")?;
    writeln!(h.stdin, "{}", base64::engine::general_purpose::STANDARD.encode(m.to_string()))?;
    h.stdin.flush()?;
    let end = std::time::Instant::now() + Duration::from_secs(secs);
    loop {
        match h.lines.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) {
            Ok(l) => {
                let Some(j) = l.strip_prefix("TM:") else { continue };
                let v: Value = serde_json::from_str(j)?;
                return match v["error"].as_str() {
                    Some(e) => Err(anyhow!("{}", e.trim())),
                    None => Ok(v["ok"].clone()),
                };
            }
            Err(_) => {
                *slot = None;
                bail!("Power BI did not answer within {secs} seconds");
            }
        }
    }
}

/// PowerShell writes a list of one as the thing itself.
fn list(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Null => vec![],
        x => vec![x.clone()],
    }
}

#[derive(Clone, Debug)]
pub struct Window {
    pub pid: u32,
    pub file: String,
    pub unsaved: bool,
}

/// The Power BI Desktop windows that are open.
pub fn windows() -> Vec<Window> {
    camera::windows()
        .into_iter()
        .filter_map(|pid| {
            let s = camera::ask(pid, "application.state.get/v1", json!({}), 8).ok()?;
            Some(Window { pid, file: s["currentFilePath"].as_str().unwrap_or("").trim_start_matches(r"\\?\").into(), unsaved: s["hasUnsavedChanges"].as_bool().unwrap_or(false) })
        })
        .collect()
}

/// The window a request is about: the only one open, or the one whose file name contains `hint`.
pub fn window(hint: Option<&str>) -> Result<Window> {
    let mut all = windows();
    if all.is_empty() {
        bail!("no open Power BI Desktop window answered. Open the report, wait until it has loaded, and check that \"Enable external tool access to Power BI Desktop through secure local APIs\" is on under Options, Security");
    }
    if let Some(h) = hint.filter(|h| !h.trim().is_empty()) {
        let want = plain(h);
        all.retain(|w| plain(&w.file).contains(&want));
        if all.is_empty() {
            bail!("no open window has \"{h}\" in its file name");
        }
    }
    if all.len() > 1 {
        let names: Vec<&str> = all.iter().map(|w| w.file.as_str()).collect();
        bail!("several reports are open; say which with \"window\": {}", names.join("; "));
    }
    Ok(all.remove(0))
}

#[derive(Debug, Default)]
pub struct Rows {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    pub more: bool,
    pub ms: u64,
}

/// Runs a query. Only questions are let through: nothing that could change the model.
pub fn query(pid: u32, text: &str, max: usize) -> Result<Rows> {
    query_as(pid, None, text, max)
}

/// The same as a member of a security role, who sees only the rows the role lets through.
pub fn query_as(pid: u32, role: Option<&str>, text: &str, max: usize) -> Result<Rows> {
    let t = text.trim();
    let head = t.split_whitespace().next().unwrap_or("").to_uppercase();
    if !["EVALUATE", "DEFINE", "SELECT"].contains(&head.as_str()) && !t.starts_with("//") && !t.starts_with("--") && !t.starts_with("/*") {
        bail!("a query starts with EVALUATE (or DEFINE). To see one measure, use EVALUATE ROW(\"value\", [Measure])");
    }
    let v = ask(&json!({"op": if role.is_some() { "as" } else { "query" }, "role": role, "pid": pid, "text": t, "max": max}), 330)?;
    let columns: Vec<String> = list(&v["columns"]).iter().map(|c| c.as_str().unwrap_or("").to_string()).collect();
    let mut rows: Vec<Vec<Value>> = list(&v["rows"]).iter().map(list).collect();
    // A single row of several values arrives flattened.
    if columns.len() > 1 && !rows.is_empty() && rows.iter().all(|r| r.len() == 1) && rows.len() == columns.len() {
        rows = vec![rows.into_iter().map(|mut r| r.remove(0)).collect()];
    }
    Ok(Rows { columns, rows, more: v["more"].as_bool().unwrap_or(false), ms: v["ms"].as_u64().unwrap_or(0) })
}

/// (first run, repeated run) in milliseconds, each the middle of several.
pub fn timing(pid: u32, text: &str, runs: usize) -> Result<(u64, u64)> {
    let v = ask(&json!({"op": "timing", "pid": pid, "text": text, "runs": runs.clamp(1, 9)}), 600)?;
    let mid = |k: &str| {
        let mut a: Vec<u64> = list(&v[k]).iter().filter_map(Value::as_u64).collect();
        a.sort_unstable();
        a.get(a.len() / 2).copied().unwrap_or(0)
    };
    Ok((mid("cold"), mid("warm")))
}

/// A security role and its rules, as (table, condition).
pub type Role = (String, Vec<(String, String)>);

pub fn roles(pid: u32) -> Result<Vec<Role>> {
    let v = ask(&json!({"op": "roles", "pid": pid}), 120)?;
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    Ok(list(&v["roles"]).iter().map(|r| (s(&r["name"]), list(&r["rules"]).iter().map(|x| (s(&x["table"]), s(&x["filter"]))).collect())).collect())
}

pub fn refresh(pid: u32, table: Option<&str>) -> Result<u64> {
    Ok(ask(&json!({"op": "refresh", "pid": pid, "table": table}), 1800)?["ms"].as_u64().unwrap_or(0))
}

/// The model as one document: tables with their columns and measures, and relationships.
pub fn model(pid: u32) -> Result<Value> {
    let mut v = ask(&json!({"op": "model", "pid": pid}), 120)?;
    let mut tables = list(&v["tables"]);
    for t in &mut tables {
        t["columns"] = json!(list(&t["columns"]));
        t["measures"] = json!(list(&t["measures"]));
    }
    v["tables"] = json!(tables);
    v["relationships"] = json!(list(&v["relationships"]));
    Ok(v)
}

/// What would undo a change, and the measures that no longer work, each with the reason.
pub type Changed = (Vec<Value>, Vec<(String, String)>);

/// Changes measures in the open model, all of them or none. Returns what would undo it, and any
/// measures Power BI cannot calculate.
pub fn measures(pid: u32, changes: &[Value]) -> Result<Changed> {
    let v = ask(&json!({"op": "measures", "pid": pid, "changes": changes}), 180)?;
    let bad = list(&v["errors"]).iter().map(|e| (e["name"].as_str().unwrap_or("").into(), e["error"].as_str().unwrap_or("").into())).collect();
    Ok((list(&v["undo"]), bad))
}

/// Rows as a table in text, cut to what a person (or a model) can take in.
pub fn as_text(r: &Rows) -> String {
    let cell = |v: &Value| match v {
        Value::Null => String::new(),
        Value::String(s) => s.replace('\n', " ").replace('|', "\\|"),
        x => x.to_string(),
    };
    let head: Vec<String> = r.columns.iter().map(|c| c.rsplit_once('[').map(|(_, n)| n.trim_end_matches(']').to_string()).filter(|n| !n.is_empty()).unwrap_or(c.clone())).collect();
    let mut o = format!("| {} |\n|{}\n", head.join(" | "), "---|".repeat(head.len().max(1)));
    for row in &r.rows {
        o += &format!("| {} |\n", row.iter().map(cell).collect::<Vec<_>>().join(" | "));
    }
    o += &format!("{} row{}{}, {} ms", r.rows.len(), if r.rows.len() == 1 { "" } else { "s" }, if r.more { " (there are more)" } else { "" }, r.ms);
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_questions_are_let_through() {
        for bad in ["{\"delete\": {}}", "<Delete/>", "DROP TABLE x", ""] {
            assert!(query(1, bad, 10).unwrap_err().to_string().contains("EVALUATE"), "{bad}");
        }
    }

    #[test]
    fn rows_become_a_table() {
        let r = Rows { columns: vec!["Shop[City]".into(), "[Total]".into()], rows: vec![vec![json!("Pune"), json!("12")], vec![Value::Null, json!("3")]], more: true, ms: 4 };
        assert_eq!(as_text(&r), "| City | Total |\n|---|---|\n| Pune | 12 |\n|  | 3 |\n2 rows (there are more), 4 ms");
    }
}
