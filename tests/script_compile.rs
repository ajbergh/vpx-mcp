//! WF-03 coverage for the bounded, non-executing VBScript compile preflight.
//! Every fixture is a generated table; no player or script is executed.
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_vpx-mcp")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn table(dir: &Path, name: &str, script: &str) -> anyhow::Result<PathBuf> {
    let path = dir.join(name);
    vpin::vpx::new_minimal_vpx(&path)?;
    let mut vpx = vpin::vpx::read(&path)?;
    vpx.set_script(script.to_string());
    vpin::vpx::write(&path, &vpx)?;
    Ok(path)
}

fn run_in(cwd: &Path, args: &[&str]) -> Output {
    Command::new(binary())
        .args(args)
        .current_dir(cwd)
        .env_remove("VPX_SCRIPT_ROOTS")
        .output()
        .expect("run vpx-mcp")
}

fn lint_json(dir: &Path, name: &str, script: &str) -> anyhow::Result<(i32, Value)> {
    let path = table(dir, name, script)?;
    let output = run_in(dir, &["--script-lint", path.to_str().unwrap()]);
    let report: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "stdout is not JSON: {error}\nstdout={}\nstderr={}",
            text(&output.stdout),
            text(&output.stderr)
        )
    });
    Ok((output.status.code().unwrap_or(-1), report))
}

fn findings<'a>(report: &'a Value, rule: &str) -> Vec<&'a Value> {
    report["findings"]
        .as_array()
        .expect("findings array")
        .iter()
        .filter(|finding| finding["rule"] == rule)
        .collect()
}

fn worker_json(root: &Path, path: &str, operation: &str) -> Value {
    let mut child = Command::new(binary())
        .arg("--native-worker")
        .env("VPX_TABLES_ROOT", root)
        .env_remove("VPX_SCRIPT_ROOTS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start native worker");
    let request =
        serde_json::to_vec(&json!({"path": path, "op": {"operation": operation}})).expect("JSON");
    child
        .stdin
        .take()
        .expect("worker stdin")
        .write_all(&request)
        .expect("write worker request");
    let output = child.wait_with_output().expect("wait for worker");
    assert!(
        output.status.success(),
        "worker failed: {}",
        text(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "worker stdout is not JSON: {error}\n{}",
            text(&output.stdout)
        )
    })
}

#[test]
fn valid_scripts_and_declared_scopes_pass_the_compile_preflight() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let valid = "Option Explicit\r\n\
Dim total, item\r\n\
Const Bonus = 1\r\n\
Class Counter\r\n\
  Private value\r\n\
  Public Sub Increment(delta)\r\n\
    value = value + delta\r\n\
    total = total + value + Bonus\r\n\
  End Sub\r\n\
End Class\r\n\
Sub Main()\r\n\
  Dim local, counter\r\n\
  local = 1\r\n\
  Set counter = New Counter\r\n\
  If local > 0 Then\r\n\
    total = total + local\r\n\
  End If\r\n\
  For Each item In Nothing\r\n\
    local = local + 1\r\n\
  Next\r\n\
  counter.Increment 1\r\n\
End Sub\r\n";
    let (code, report) = lint_json(dir.path(), "Valid.vpx", valid)?;
    assert_eq!(code, 0, "{report}");
    assert_eq!(report["findings"].as_array().map(Vec::len), Some(0));

    // Without Option Explicit, undeclared names are not reported.
    let implicit = "Sub Main()\r\n  missing = 1\r\nEnd Sub\r\n";
    let (code, report) = lint_json(dir.path(), "Implicit.vpx", implicit)?;
    assert_eq!(code, 0, "{report}");
    assert_eq!(report["findings"].as_array().map(Vec::len), Some(0));
    Ok(())
}

#[test]
fn duplicate_local_dim_is_reported_with_line_and_column_everywhere() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let script = "Sub Main()\r\n  Dim count\r\n  Dim count\r\nEnd Sub\r\n";
    let (code, report) = lint_json(dir.path(), "Duplicate.vpx", script)?;
    assert_eq!(code, 3, "{report}");
    let duplicate = findings(&report, "script.duplicate-declaration");
    assert_eq!(duplicate.len(), 1, "{report}");
    assert_eq!(duplicate[0]["line"], 3, "{duplicate:?}");
    assert_eq!(duplicate[0]["column"], 7, "{duplicate:?}");

    let verify = worker_json(dir.path(), "Duplicate.vpx", "structured_verify");
    assert_eq!(verify["script_lint"]["available"], true, "{verify}");
    let summary = verify["script_lint"]["findings"]
        .as_array()
        .expect("summary findings");
    let finding = summary
        .iter()
        .find(|finding| finding["rule"] == "script.duplicate-declaration")
        .unwrap_or_else(|| panic!("duplicate finding missing: {verify}"));
    assert_eq!(finding["line"], 3, "{finding}");
    assert_eq!(finding["column"], 7, "{finding}");
    Ok(())
}

#[test]
fn missing_block_terminators_are_reported_for_each_block_kind() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let cases = [
        ("MissingSub.vpx", "Sub Main()\r\n", "End Sub"),
        ("MissingFunction.vpx", "Function F()\r\n", "End Function"),
        (
            "MissingIf.vpx",
            "Sub Main()\r\n  If True Then\r\nEnd Sub\r\n",
            "End If",
        ),
        (
            "MissingSelect.vpx",
            "Sub Main()\r\n  Select Case 1\r\nEnd Sub\r\n",
            "End Select",
        ),
        (
            "MissingWith.vpx",
            "Sub Main()\r\n  With 0\r\nEnd Sub\r\n",
            "End With",
        ),
    ];
    for (name, script, expected) in cases {
        let (code, report) = lint_json(dir.path(), name, script)?;
        assert_eq!(code, 3, "{name}: {report}");
        let missing = findings(&report, "script.missing-end");
        assert!(!missing.is_empty(), "{name}: {report}");
        let finding = missing
            .iter()
            .find(|finding| {
                finding["message"]
                    .as_str()
                    .unwrap_or_default()
                    .contains(expected)
            })
            .unwrap_or_else(|| panic!("{expected} missing from {report}"));
        assert!(finding["line"].as_u64().is_some(), "{finding}");
        assert!(finding["column"].as_u64().is_some(), "{finding}");
    }
    Ok(())
}

#[test]
fn malformed_statements_and_block_nesting_are_reported_with_columns() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let malformed_cases = [
        ("NoThen.vpx", "If True\r\n", "Then"),
        ("UnclosedParen.vpx", "Sub Main(\r\nEnd Sub\r\n", "')'"),
        (
            "DanglingAssign.vpx",
            "Sub Main()\r\n  total =\r\nEnd Sub\r\n",
            "assignment",
        ),
        (
            "UnterminatedString.vpx",
            "Sub Main()\r\n  x = \"unterminated\r\nEnd Sub\r\n",
            "unterminated string",
        ),
    ];
    for (name, script, needle) in malformed_cases {
        let (code, report) = lint_json(dir.path(), name, script)?;
        assert_eq!(code, 3, "{name}: {report}");
        let entries = findings(&report, "script.malformed-statement");
        assert!(
            entries.iter().any(|finding| finding["message"]
                .as_str()
                .unwrap_or_default()
                .contains(needle)),
            "{name}: {report}"
        );
        assert!(
            entries
                .iter()
                .all(|finding| finding["column"].as_u64().is_some()),
            "{name}: {report}"
        );
    }

    let nesting_cases = [
        ("StrayEndIf.vpx", "Sub Main()\r\n  End If\r\nEnd Sub\r\n"),
        ("StrayElse.vpx", "Sub Main()\r\n  Else\r\nEnd Sub\r\n"),
        ("StrayCase.vpx", "Sub Main()\r\n  Case 1\r\nEnd Sub\r\n"),
    ];
    for (name, script) in nesting_cases {
        let (code, report) = lint_json(dir.path(), name, script)?;
        assert_eq!(code, 3, "{name}: {report}");
        let entries = findings(&report, "script.block-nesting");
        assert!(!entries.is_empty(), "{name}: {report}");
        assert_eq!(entries[0]["line"], 2, "{entries:?}");
        assert_eq!(entries[0]["column"], 3, "{entries:?}");
    }
    Ok(())
}

#[test]
fn option_explicit_undeclared_names_respect_case_and_class_scopes() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let script = "Option Explicit\r\n\
Dim Total\r\n\
Class Counter\r\n\
  Private value\r\n\
  Public Sub Increment(delta)\r\n\
    VALUE = VALUE + delta\r\n\
    Total = Total + missingLocal\r\n\
    CounterHelper = 1\r\n\
  End Sub\r\n\
  Private Sub CounterHelper()\r\n\
  End Sub\r\n\
End Class\r\n\
Sub Main()\r\n\
  Dim local\r\n\
  local = 1\r\n\
  total = total + local\r\n\
  If flag Then\r\n\
    local = 2\r\n\
  End If\r\n\
End Sub\r\n";
    let (code, report) = lint_json(dir.path(), "Undeclared.vpx", script)?;
    assert_eq!(code, 3, "{report}");
    let undeclared = findings(&report, "script.option-explicit-undeclared");
    assert_eq!(undeclared.len(), 2, "{report}");
    let names: Vec<&str> = undeclared
        .iter()
        .map(|finding| finding["message"].as_str().unwrap_or_default())
        .collect();
    assert!(
        names.iter().any(|message| message.contains("missingLocal")),
        "{undeclared:?}"
    );
    assert!(
        names.iter().any(|message| message.contains("flag")),
        "{undeclared:?}"
    );
    assert!(undeclared.iter().all(|finding| {
        finding["line"].as_u64().is_some() && finding["column"].as_u64().is_some()
    }));

    // Class members are not visible from another class.
    let classes = concat!(
        "Option Explicit\r\n",
        "Class First\r\n",
        "  Private sharedName\r\n",
        "End Class\r\n",
        "Class Second\r\n",
        "  Sub UseIt()\r\n",
        "    sharedName = 1\r\n",
        "  End Sub\r\n",
        "End Class\r\n",
    );
    let (_, report) = lint_json(dir.path(), "Classes.vpx", classes)?;
    let undeclared = findings(&report, "script.option-explicit-undeclared");
    assert_eq!(undeclared.len(), 1, "{report}");
    assert_eq!(undeclared[0]["line"], 7, "{undeclared:?}");
    assert_eq!(undeclared[0]["column"], 5, "{undeclared:?}");
    Ok(())
}

#[test]
fn compile_preflight_is_static_and_does_not_execute_script_side_effects() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let marker = dir.path().join("compile_preflight_executed.txt");
    let marker_text = marker.to_string_lossy().replace('\\', "/");
    let script = format!(
        concat!(
            "Option Explicit\r\n",
            "Sub Main()\r\n",
            "  Dim shell\r\n",
            "  Set shell = CreateObject(\"WScript.Shell\")\r\n",
            "  shell.Run \"cmd /c echo x > {}\"\r\n",
            "  Execute \"Sub Injected(): End Sub\"\r\n",
            "End Sub\r\n",
        ),
        marker_text
    );
    let path = table(dir.path(), "StaticOnly.vpx", &script)?;
    let output = run_in(dir.path(), &["--script-lint", path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(
        !marker.exists(),
        "compile preflight must not execute the script: {}",
        marker.display()
    );
    Ok(())
}

#[test]
fn script_replace_and_edit_surface_compile_findings_with_columns() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let tables = workspace.path().join("tables");
    let assets = workspace.path().join("assets");
    let output = workspace.path().join("output");
    let work = workspace.path().join("work");
    for directory in [&tables, &assets, &output, &work] {
        std::fs::create_dir_all(directory)?;
    }
    let clean = "Option Explicit\r\nSub Main()\r\nEnd Sub\r\n";
    table(&tables, "Replace.vpx", clean)?;
    table(&tables, "Edit.vpx", clean)?;
    std::fs::write(
        assets.join("undeclared.vbs"),
        "Option Explicit\r\nSub Main()\r\n  missing = 1\r\nEnd Sub\r\n",
    )?;
    let plan_path = work.join("replace.plan.json");
    let env = [
        ("VPX_TABLES_ROOT", tables.to_str().unwrap()),
        ("VPX_ASSETS_ROOT", assets.to_str().unwrap()),
        ("VPX_OUTPUT_ROOT", output.to_str().unwrap()),
        ("VPX_ENABLE_MCP_WRITES", "1"),
        ("VPX_ENABLE_SOURCE_WRITES", "1"),
    ];

    let planned = Command::new(binary())
        .args([
            "--script-replace",
            "plan",
            "--table",
            "Replace.vpx",
            "--vbs",
            "undeclared.vbs",
            "--json",
            plan_path.to_str().unwrap(),
        ])
        .current_dir(&work)
        .env_remove("VPX_SCRIPT_ROOTS")
        .envs(env)
        .output()?;
    assert_eq!(planned.status.code(), Some(0), "{}", text(&planned.stderr));
    let stderr = text(&planned.stderr);
    assert!(
        stderr.contains("script.option-explicit-undeclared"),
        "{stderr}"
    );

    let applied = Command::new(binary())
        .args([
            "--script-replace",
            "apply",
            "--table",
            "Replace.vpx",
            "--plan",
            plan_path.to_str().unwrap(),
            "--approve",
        ])
        .current_dir(&work)
        .env_remove("VPX_SCRIPT_ROOTS")
        .envs(env)
        .output()?;
    assert_eq!(applied.status.code(), Some(0), "{}", text(&applied.stderr));
    let receipt: Value = serde_json::from_slice(&applied.stdout)?;
    let summary = receipt["script_lint"]["findings"]
        .as_array()
        .expect("replace lint findings");
    let undeclared = summary
        .iter()
        .find(|finding| finding["rule"] == "script.option-explicit-undeclared")
        .unwrap_or_else(|| panic!("undeclared finding missing: {receipt}"));
    assert_eq!(undeclared["line"], 3, "{undeclared}");
    assert_eq!(undeclared["column"], 3, "{undeclared}");

    let edited = Command::new(binary())
        .args([
            "--script-edit",
            "plan",
            "--table",
            "Edit.vpx",
            "--old-text",
            "Sub Main()",
            "--new-text",
            "Sub Main()\r\n  If True",
        ])
        .current_dir(&work)
        .env_remove("VPX_SCRIPT_ROOTS")
        .envs(env)
        .output()?;
    assert_eq!(edited.status.code(), Some(0), "{}", text(&edited.stderr));
    let stderr = text(&edited.stderr);
    assert!(stderr.contains("script.malformed-statement"), "{stderr}");
    Ok(())
}

/// Reviewer regression: single-line colon-separated blocks (including
/// If/Else ... End If on one line) are legal VBScript and must not be reported
/// as block-nesting or missing-end findings.
#[test]
fn inline_colon_separated_blocks_are_not_false_positives() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let script = concat!(
        "Sub Main()\r\n",
        "  Dim x, y\r\n",
        "  If True Then x = 1 : y = 2 : End If\r\n",
        "End Sub\r\n",
        "Public Sub AddBall(aBall) : Dim q : If True Then q = 1 : End If : End Sub\r\n",
        "Public Property Let StartPoint(aInput) : If IsObject(aInput) Then q = 1 Else q = 2 : End If : End Property\r\n",
    );
    let (code, report) = lint_json(dir.path(), "InlineBlocks.vpx", script)?;
    let nesting = findings(&report, "script.block-nesting");
    let missing = findings(&report, "script.missing-end");
    assert!(
        nesting.is_empty() && missing.is_empty(),
        "code={code} report={report}"
    );
    Ok(())
}

/// Reviewer regression: omitted middle/trailing arguments are legal VBScript.
#[test]
fn omitted_comma_separated_arguments_are_not_malformed() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let script = concat!(
        "Sub Main()\r\n",
        "  Err.Raise 8732 ,, \"None dictionary object\"\r\n",
        "  LightSeq.Play SeqBlinking, , 5, 150\r\n",
        "End Sub\r\n",
    );
    let (code, report) = lint_json(dir.path(), "OmittedArgs.vpx", script)?;
    let malformed = findings(&report, "script.malformed-statement");
    assert!(
        malformed.is_empty(),
        "code={code} malformed={malformed:?} report={report}"
    );
    Ok(())
}

/// Reviewer regression: tables that load external runtime scripts via
/// ExecuteGlobal/GetTextFile cannot be checked for undeclared names without
/// those declarations; suppress the flood while keeping true undeclared names
/// reported when no external loader is present.
#[test]
fn external_script_loader_suppresses_undeclared_global_flood() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let external = concat!(
        "Option Explicit\r\n",
        "ExecuteGlobal GetTextFile(\"controller.vbs\")\r\n",
        "Sub Main()\r\n",
        "  ActiveBall.VelX = 0\r\n",
        "  DOFContactors.Knock 1, 1, 1\r\n",
        "  Dim localOnly\r\n",
        "  localOnly = LeftFlipperKey\r\n",
        "End Sub\r\n",
    );
    let (code, report) = lint_json(dir.path(), "ExternalLoader.vpx", external)?;
    let undeclared = findings(&report, "script.option-explicit-undeclared");
    assert!(
        undeclared.is_empty(),
        "code={code} undeclared={undeclared:?} report={report}"
    );

    let plain = concat!(
        "Option Explicit\r\n",
        "Sub Main()\r\n",
        "  Dim known\r\n",
        "  known = 1\r\n",
        "  genuinelyMissing = 5\r\n",
        "End Sub\r\n",
    );
    let (code, report) = lint_json(dir.path(), "Plain.vpx", plain)?;
    let undeclared = findings(&report, "script.option-explicit-undeclared");
    assert_eq!(code, 3, "{report}");
    assert!(
        undeclared.iter().any(|finding| finding["message"]
            .as_str()
            .is_some_and(|message| message.contains("genuinelyMissing"))),
        "undeclared={undeclared:?} report={report}"
    );

    // A comment or string mentioning a loader must not suppress genuine findings.
    let comment_only = concat!(
        "Option Explicit\r\n",
        "' ExecuteGlobal GetTextFile(\"controller.vbs\") LoadVPM\r\n",
        "Sub Main()\r\n",
        "  Dim note\r\n",
        "  note = \"ExecuteGlobal GetTextFile LoadVPM\"\r\n",
        "  stillMissing = 1\r\n",
        "End Sub\r\n",
    );
    let (code, report) = lint_json(dir.path(), "CommentLoader.vpx", comment_only)?;
    let undeclared = findings(&report, "script.option-explicit-undeclared");
    assert_eq!(code, 3, "{report}");
    assert!(
        undeclared.iter().any(|finding| finding["message"]
            .as_str()
            .is_some_and(|message| message.contains("stillMissing"))),
        "undeclared={undeclared:?} report={report}"
    );
    Ok(())
}
