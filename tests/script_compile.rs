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
    let planned_json: Value = serde_json::from_slice(&planned.stdout)?;
    assert_eq!(planned_json["plan_id"].as_str().map(str::len), Some(64));
    let plan_lint = &planned_json["script_lint"];
    assert_eq!(plan_lint["available"], true, "{planned_json}");
    let plan_findings = plan_lint["findings"]
        .as_array()
        .expect("plan lint findings");
    let plan_undeclared = plan_findings
        .iter()
        .find(|finding| finding["rule"] == "script.option-explicit-undeclared")
        .unwrap_or_else(|| panic!("plan undeclared finding missing: {planned_json}"));
    assert_eq!(plan_undeclared["line"], 3, "{plan_undeclared}");
    assert_eq!(plan_undeclared["column"], 3, "{plan_undeclared}");
    assert_eq!(plan_undeclared["severity"], "warning", "{plan_undeclared}");
    assert!(
        !plan_undeclared["message"]
            .as_str()
            .unwrap_or_default()
            .is_empty(),
        "{plan_undeclared}"
    );
    let stderr = text(&planned.stderr);
    assert!(
        stderr.contains("script.option-explicit-undeclared"),
        "{stderr}"
    );
    assert!(stderr.contains("line 3"), "{stderr}");
    assert!(stderr.contains("column 3"), "{stderr}");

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
    assert_eq!(receipt["plan_id"], planned_json["plan_id"], "{receipt}");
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
    let edited_json: Value = serde_json::from_slice(&edited.stdout)?;
    let edited_findings = edited_json["script_lint"]["findings"]
        .as_array()
        .expect("edited plan lint findings");
    let malformed = edited_findings
        .iter()
        .find(|finding| finding["rule"] == "script.malformed-statement")
        .unwrap_or_else(|| panic!("edited plan malformed finding missing: {edited_json}"));
    assert!(malformed["line"].as_u64().is_some(), "{malformed}");
    assert!(malformed["column"].as_u64().is_some(), "{malformed}");
    let stderr = text(&edited.stderr);
    assert!(stderr.contains("script.malformed-statement"), "{stderr}");
    assert!(stderr.contains("line "), "{stderr}");
    assert!(stderr.contains("column "), "{stderr}");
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

/// OI-06: VBScript numeric literals, file I/O statements and Option Base/Compare
/// must not produce false undeclared-name or malformed-statement findings.
#[test]
fn numeric_literals_file_io_and_option_statements_are_valid() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let script = concat!(
        "Option Explicit\r\n",
        "Option Base 1\r\n",
        "Option Compare Text\r\n",
        "Dim x, f\r\n",
        "x = &HFF0000\r\n",
        "x = &Hff\r\n",
        "x = &O17\r\n",
        "x = 1E3\r\n",
        "x = 1.5E+3\r\n",
        "x = 1.5E-3\r\n",
        "x = &H00FFFFFF&\r\n",
        "x = &O17&\r\n",
        "x = 123&\r\n",
        "x = 5&\r\n",
        "Sub Main()\r\n",
        "  Open f For Input As #1\r\n",
        "  Close #1\r\n",
        "End Sub\r\n",
    );
    let (code, report) = lint_json(dir.path(), "Literals.vpx", script)?;
    assert_eq!(code, 0, "{report}");
    assert_eq!(report["findings"].as_array().map(Vec::len), Some(0));
    Ok(())
}

/// Contextual file-I/O/Option clause words and VBScript string/date/shell
/// constants must work without hiding ordinary undeclared variable names.
#[test]
fn contextual_keywords_and_vb_constants_keep_option_explicit_accurate() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let valid = concat!(
        "Option Explicit\r\n",
        "Option Base 1\r\n",
        "Option Compare Text\r\n",
        "Dim f, text, pos\r\n",
        "Sub Main()\r\n",
        "  Open f For Random Access Read Write Lock Shared As #1\r\n",
        "  Line Input #1, text\r\n",
        "  Print #1, text\r\n",
        "  Seek #1, pos\r\n",
        "  Close #1\r\n",
        "  Dim c, arr, x, line\r\n",
        "  c = True\r\n",
        "  If c Then Open f For Input As #1\r\n",
        "  If c Then Print #1, text\r\n",
        "  If c Then Erase arr\r\n",
        "  If c Then Line Input #1, line\r\n",
        "  x = Exp(1)\r\n",
        "  x = StrConv(\"abc\", vbUpperCase)\r\n",
        "  x = StrConv(\"ABC\", vbLowerCase)\r\n",
        "  x = StrConv(\"abc\", vbProperCase)\r\n",
        "  x = StrConv(\"abc\", vbUnicode)\r\n",
        "  x = StrConv(\"abc\", vbFromUnicode)\r\n",
        "  x = DatePart(\"ww\", Now, vbFirstJan1, vbFirstFourDays)\r\n",
        "  x = Weekday(Now, vbFirstFullWeek)\r\n",
        "  x = vbCrLf & vbTab\r\n",
        "  x = vbNormalFocus & vbMinimizedFocus & vbMaximizedFocus\r\n",
        "  x = Shell(\"cmd\", vbNormalFocus)\r\n",
        "End Sub\r\n",
    );
    let (code, report) = lint_json(dir.path(), "ContextValid.vpx", valid)?;
    assert_eq!(code, 0, "{report}");

    let open_array = "Option Explicit\r\nSub Main()\r\n  open(1)=2\r\nEnd Sub\r\n";
    let (code, report) = lint_json(dir.path(), "OpenArray.vpx", open_array)?;
    assert_eq!(code, 3, "{report}");
    let undeclared = findings(&report, "script.option-explicit-undeclared");
    assert_eq!(undeclared.len(), 1, "{report}");
    assert!(
        undeclared[0]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("'open' is used"),
        "{undeclared:?}"
    );

    let clause_as_name = concat!(
        "Option Explicit\r\n",
        "Sub Main()\r\n",
        "  Line Input #1, line\r\n",
        "End Sub\r\n",
    );
    let (code, report) = lint_json(dir.path(), "LineVariable.vpx", clause_as_name)?;
    assert_eq!(code, 3, "{report}");
    let undeclared = findings(&report, "script.option-explicit-undeclared");
    assert_eq!(undeclared.len(), 1, "{report}");
    assert!(
        undeclared[0]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("'line' is used"),
        "{undeclared:?}"
    );

    let open_name = concat!(
        "Option Explicit\r\n",
        "Sub Main()\r\n",
        "  Open read For Input As #1\r\n",
        "  Close #1\r\n",
        "End Sub\r\n",
    );
    let (code, report) = lint_json(dir.path(), "OpenReadVariable.vpx", open_name)?;
    assert_eq!(code, 3, "{report}");
    let undeclared = findings(&report, "script.option-explicit-undeclared");
    assert_eq!(undeclared.len(), 1, "{report}");
    assert!(
        undeclared[0]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("'read' is used"),
        "{undeclared:?}"
    );

    let dotted_heads = concat!(
        "Option Explicit\r\n",
        "Sub Main()\r\n",
        "  print.Prop = 1\r\n",
        "  open.Prop = 1\r\n",
        "  write.Prop = 1\r\n",
        "End Sub\r\n",
    );
    let (code, report) = lint_json(dir.path(), "DottedHeads.vpx", dotted_heads)?;
    assert_eq!(code, 3, "{report}");
    let undeclared = findings(&report, "script.option-explicit-undeclared");
    assert_eq!(undeclared.len(), 3, "{report}");
    for expected in ["print", "open", "write"] {
        assert!(
            undeclared.iter().any(|finding| finding["message"]
                .as_str()
                .unwrap_or_default()
                .contains(&format!("'{expected}' is used"))),
            "{expected} missing from {undeclared:?}"
        );
    }

    for (name, script, expected) in [
        (
            "OpenHandle.vpx",
            "Option Explicit\r\nSub Main()\r\n  Dim f\r\n  Open f For Input As #access\r\nEnd Sub\r\n",
            "access",
        ),
        (
            "OpenLen.vpx",
            "Option Explicit\r\nSub Main()\r\n  Dim f\r\n  Open f For Input As #1 Len = shared\r\nEnd Sub\r\n",
            "shared",
        ),
    ] {
        let (code, report) = lint_json(dir.path(), name, script)?;
        assert_eq!(code, 3, "{name}: {report}");
        let undeclared = findings(&report, "script.option-explicit-undeclared");
        assert_eq!(undeclared.len(), 1, "{name}: {report}");
        assert!(
            undeclared[0]["message"]
                .as_str()
                .unwrap_or_default()
                .contains(&format!("'{expected}' is used")),
            "{name}: {undeclared:?}"
        );
    }

    let words = [
        "text", "line", "shared", "print", "open", "close", "random", "base", "compare", "read",
        "write", "input", "output", "append", "binary", "lock", "unlock", "seek", "database",
    ];
    let mut script = String::from("Option Explicit\r\nSub Main()\r\n");
    for word in words {
        script.push_str(&format!("  {word} = 1\r\n"));
    }
    script.push_str("End Sub\r\n");
    let (code, report) = lint_json(dir.path(), "ContextUndeclared.vpx", &script)?;
    assert_eq!(code, 3, "{report}");
    let undeclared = findings(&report, "script.option-explicit-undeclared");
    assert_eq!(undeclared.len(), words.len(), "{report}");
    for word in words {
        assert!(
            undeclared.iter().any(|finding| finding["message"]
                .as_str()
                .unwrap_or_default()
                .contains(&format!("'{word}' is used"))),
            "{word} missing from {undeclared:?}"
        );
    }
    Ok(())
}

/// OI-07: colon-Else inline If forms keep their inline state through Else.
#[test]
fn inline_if_else_forms_preserve_inline_state() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let script = concat!(
        "Option Explicit\r\n",
        "Sub Main()\r\n",
        "  Dim x, y\r\n",
        "  If True Then x = 1 : Else x = 2\r\n",
        "  If True Then x = 1 : Else x = 2 : End If\r\n",
        "  If True Then x = 1 : Else x = 2 : y = 3 : End If\r\n",
        "  If True Then x = 1 : Else : x = 2 : End If\r\n",
        "  If True Then y = 1 Else y = 2\r\n",
        "End Sub\r\n",
    );
    let (code, report) = lint_json(dir.path(), "InlineElse.vpx", script)?;
    assert_eq!(code, 0, "{report}");
    assert_eq!(report["findings"].as_array().map(Vec::len), Some(0));
    Ok(())
}

/// OI-25: named arguments with `:=` are not statement separators.
#[test]
fn named_arguments_are_not_split_on_colon() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let script = concat!(
        "Option Explicit\r\n",
        "Sub Main()\r\n",
        "  MsgBox Prompt:=\"x\", Buttons:=1\r\n",
        "  MsgBox(Prompt:=\"x\", Buttons:=1)\r\n",
        "  Dim obj\r\n",
        "  Set obj = CreateObject(\"Scripting.Dictionary\")\r\n",
        "  obj.Default Foo:=1\r\n",
        "  obj.End Bar:=1\r\n",
        "End Sub\r\n",
    );
    let (code, report) = lint_json(dir.path(), "NamedArgs.vpx", script)?;
    assert_eq!(code, 0, "{report}");
    assert_eq!(report["findings"].as_array().map(Vec::len), Some(0));

    for (name, script) in [
        ("BadNamedArg.vpx", "Sub Main()\r\n  x := 2\r\nEnd Sub\r\n"),
        (
            "BadSetNamedArg.vpx",
            "Sub Main()\r\n  Set x := 2\r\nEnd Sub\r\n",
        ),
        ("BadInlineNamedArg.vpx", "Sub Main(): x := 2 : End Sub\r\n"),
    ] {
        let (code, report) = lint_json(dir.path(), name, script)?;
        assert_eq!(code, 3, "{name}: {report}");
        let malformed = findings(&report, "script.malformed-statement");
        assert!(
            malformed.iter().any(|finding| finding["message"]
                .as_str()
                .unwrap_or_default()
                .contains("':='")),
            "{name}: {malformed:?} report={report}"
        );
    }
    Ok(())
}

/// OI-26: duplicate declarations span parameters, class members, visibility,
/// Dim/Const, and duplicate branch markers; property accessors coexist.
#[test]
fn duplicate_declaration_covers_parameters_members_consts_and_blocks() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let cases = [
        (
            "ParamDim.vpx",
            "Sub Main(x)\r\n  Dim x\r\nEnd Sub\r\n",
            2,
            "x",
        ),
        (
            "ClassMemberDim.vpx",
            "Class C\r\n  Private value\r\n  Dim value\r\nEnd Class\r\n",
            3,
            "value",
        ),
        (
            "ClassVisibility.vpx",
            "Class C\r\n  Public value\r\n  Private value\r\nEnd Class\r\n",
            3,
            "value",
        ),
        (
            "ModuleDimConst.vpx",
            "Dim Shared\r\nConst Shared = 1\r\n",
            2,
            "Shared",
        ),
        (
            "ParamConst.vpx",
            "Sub Main(x)\r\n  Const x = 1\r\nEnd Sub\r\n",
            2,
            "x",
        ),
        ("ConstRedim.vpx", "Const a = 1\r\nReDim a\r\n", 2, "a"),
        (
            "ParamRedim.vpx",
            "Sub Main(a)\r\n  ReDim a\r\nEnd Sub\r\n",
            2,
            "a",
        ),
        ("VisibilityRedim.vpx", "Private a\r\nReDim a\r\n", 2, "a"),
        (
            "RepeatedRedim.vpx",
            "Sub Main()\r\n  ReDim a, a\r\nEnd Sub\r\n",
            2,
            "a",
        ),
    ];
    for (name, script, expected_line, expected_name) in cases {
        let (code, report) = lint_json(dir.path(), name, script)?;
        assert_eq!(code, 3, "{name}: {report}");
        let entries = findings(&report, "script.duplicate-declaration");
        assert!(
            entries.iter().any(|finding| {
                finding["line"] == expected_line
                    && finding["message"]
                        .as_str()
                        .unwrap_or_default()
                        .contains(expected_name)
            }),
            "{name}: {entries:?} report={report}"
        );
    }

    // A dynamic array ReDim after Dim (and a later resize) is legal, not a duplicate.
    let (_, report) = lint_json(
        dir.path(),
        "Redim.vpx",
        "Sub Main()\r\n  Dim arr()\r\n  ReDim arr(2)\r\n  ReDim arr(3)\r\nEnd Sub\r\n",
    )?;
    assert!(
        findings(&report, "script.duplicate-declaration").is_empty(),
        "{report}"
    );

    let branches = concat!(
        "Sub Main()\r\n",
        "  If True Then\r\n",
        "    x = 1\r\n",
        "  Else\r\n",
        "    x = 2\r\n",
        "  Else\r\n",
        "    x = 3\r\n",
        "  End If\r\n",
        "  If True Then\r\n",
        "  Else\r\n",
        "  ElseIf True Then\r\n",
        "  End If\r\n",
        "  Select Case 1\r\n",
        "    Case 1\r\n",
        "    Case Else\r\n",
        "    Case 2\r\n",
        "  End Select\r\n",
        "End Sub\r\n",
    );
    let (code, report) = lint_json(dir.path(), "Branches.vpx", branches)?;
    assert_eq!(code, 3, "{report}");
    let nesting = findings(&report, "script.block-nesting");
    let lines: Vec<u64> = nesting
        .iter()
        .filter_map(|finding| finding["line"].as_u64())
        .collect();
    for expected in [6, 11, 16] {
        assert!(lines.contains(&expected), "{lines:?} {report}");
    }
    assert_eq!(nesting.len(), 3, "{nesting:?}");

    let valid_branches = concat!(
        "Sub Main()\r\n",
        "  If True Then\r\n",
        "  ElseIf False Then\r\n",
        "  Else\r\n",
        "  End If\r\n",
        "  Select Case 1\r\n",
        "    Case 1\r\n",
        "    Case 2\r\n",
        "    Case Else\r\n",
        "  End Select\r\n",
        "End Sub\r\n",
    );
    let (code, report) = lint_json(dir.path(), "ValidBranches.vpx", valid_branches)?;
    assert_eq!(code, 0, "{report}");
    assert_eq!(report["findings"].as_array().map(Vec::len), Some(0));

    let accessors = concat!(
        "Property Get Value()\r\nEnd Property\r\n",
        "Property Let Value(v)\r\nEnd Property\r\n",
        "Property Set Value(o)\r\nEnd Property\r\n",
    );
    let (code, report) = lint_json(dir.path(), "Accessors.vpx", accessors)?;
    assert_eq!(code, 0, "{report}");
    assert_eq!(report["findings"].as_array().map(Vec::len), Some(0));

    let duplicate_accessor = concat!(
        "Property Get Value()\r\nEnd Property\r\n",
        "Property Get Value()\r\nEnd Property\r\n",
    );
    let (_, report) = lint_json(dir.path(), "DupAccessor.vpx", duplicate_accessor)?;
    assert_eq!(
        findings(&report, "script.duplicate-procedure").len(),
        1,
        "{report}"
    );

    for (name, script) in [
        (
            "SubFunctionDup.vpx",
            "Sub Foo()\r\nEnd Sub\r\nFunction Foo()\r\nEnd Function\r\n",
        ),
        (
            "PropertySubDup.vpx",
            "Property Get Foo()\r\nEnd Property\r\nSub Foo()\r\nEnd Sub\r\n",
        ),
        (
            "SubPropertyDup.vpx",
            "Sub Foo()\r\nEnd Sub\r\nProperty Let Foo(v)\r\nEnd Property\r\n",
        ),
    ] {
        let (_, report) = lint_json(dir.path(), name, script)?;
        assert_eq!(
            findings(&report, "script.duplicate-procedure").len(),
            1,
            "{name}: {report}"
        );
    }
    Ok(())
}

/// OI-28: finding cap is explicit, large scripts complete, and a >4096-token
/// statement becomes a bounded finding rather than aborting the whole lint.
#[test]
fn compile_preflight_bounds_findings_large_scripts_and_huge_statements() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut many = String::from("Sub Main()\r\n  Dim x\r\n");
    for _ in 0..249 {
        many.push_str("  Dim x\r\n");
    }
    many.push_str("End Sub\r\n");
    let (code, report) = lint_json(dir.path(), "ManyFindings.vpx", &many)?;
    assert_eq!(code, 3, "{report}");
    assert_eq!(findings(&report, "script.duplicate-declaration").len(), 200);
    assert_eq!(report["findings_truncated"], true, "{report}");

    let mut large = String::from("Option Explicit\r\n");
    for index in 0..3000 {
        large.push_str(&format!(
            "Sub Proc{index}()\r\n  Dim value\r\n  value = {index}\r\nEnd Sub\r\n"
        ));
    }
    let (code, report) = lint_json(dir.path(), "LargeScript.vpx", &large)?;
    assert_eq!(code, 0, "{report}");

    let mut expression = String::from("x = 1");
    for _ in 0..3000 {
        expression.push_str(" + 1");
    }
    let huge = format!(
        "Option Explicit\r\nSub Main()\r\n  Dim x\r\n  {expression}\r\n  missing = 1\r\nEnd Sub\r\n"
    );
    let (code, report) = lint_json(dir.path(), "HugeStatement.vpx", &huge)?;
    assert_eq!(code, 3, "{report}");
    let malformed = findings(&report, "script.malformed-statement");
    assert!(
        malformed.iter().any(|finding| finding["message"]
            .as_str()
            .unwrap_or_default()
            .contains("4096-token")),
        "{malformed:?} report={report}"
    );
    let undeclared = findings(&report, "script.option-explicit-undeclared");
    assert!(
        undeclared.iter().any(|finding| finding["message"]
            .as_str()
            .unwrap_or_default()
            .contains("missing")),
        "{undeclared:?} report={report}"
    );
    let not_run = report["rules_not_run"].as_array().expect("rules_not_run");
    assert!(
        not_run.iter().any(|entry| entry["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("4096-token")),
        "{not_run:?} report={report}"
    );
    let rules_output = run_in(dir.path(), &["--script-lint", "--rules"]);
    assert_eq!(rules_output.status.code(), Some(0));
    let rules_report: Value = serde_json::from_slice(&rules_output.stdout)?;
    let rule_ids: Vec<&str> = rules_report["rules"]
        .as_array()
        .expect("rules")
        .iter()
        .filter_map(|rule| rule["id"].as_str())
        .collect();
    for entry in not_run {
        let rule_id = entry["rule"].as_str().unwrap_or_default();
        assert!(rule_ids.contains(&rule_id), "unknown rule id {rule_id}");
    }
    let rules_run: Vec<&str> = report["rules_run"]
        .as_array()
        .expect("rules_run")
        .iter()
        .filter_map(|rule| rule.as_str())
        .collect();
    for affected in [
        "script.malformed-statement",
        "script.option-explicit-undeclared",
        "script.const-redefinition",
        "script.duplicate-procedure",
    ] {
        assert!(
            not_run.iter().any(|entry| entry["rule"] == affected),
            "{affected} not in {not_run:?}"
        );
        assert!(
            !rules_run.contains(&affected),
            "{affected} still in {rules_run:?}"
        );
    }
    assert!(rules_run.is_empty(), "{rules_run:?}");

    // Statement-pass finding cap: repeated Const and duplicate procedures.
    let mut consts = String::new();
    for _ in 0..251 {
        consts.push_str("Const Shared = 1\r\n");
    }
    let (code, report) = lint_json(dir.path(), "ManyConsts.vpx", &consts)?;
    assert_eq!(code, 3, "{report}");
    assert_eq!(report["findings"].as_array().map(Vec::len), Some(200));
    assert_eq!(report["findings_truncated"], true, "{report}");

    let mut duplicates = String::new();
    for _ in 0..251 {
        duplicates.push_str("Sub Dup()\r\nEnd Sub\r\n");
    }
    let (code, report) = lint_json(dir.path(), "ManyProcedures.vpx", &duplicates)?;
    assert_eq!(code, 3, "{report}");
    assert_eq!(report["findings"].as_array().map(Vec::len), Some(200));
    assert_eq!(report["findings_truncated"], true, "{report}");
    Ok(())
}

/// OI-29: Option Explicit checks receiver bases, array targets, calls, New
/// classes and vb-prefixed variables, while loader suppression is scoped.
#[test]
fn option_explicit_checks_common_expression_forms_and_loader_scope() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let cases = [
        (
            "Dotted.vpx",
            "Option Explicit\r\nSub Main()\r\n  shlll.Run \"x\"\r\nEnd Sub\r\n",
            "shlll",
        ),
        (
            "Bogus.vpx",
            "Option Explicit\r\nSub Main()\r\n  bogus.Prop = 1\r\nEnd Sub\r\n",
            "bogus",
        ),
        (
            "ArrayLhs.vpx",
            "Option Explicit\r\nSub Main()\r\n  arr(1) = 2\r\nEnd Sub\r\n",
            "arr",
        ),
        (
            "Call.vpx",
            "Option Explicit\r\nSub Main()\r\n  Dim x\r\n  x = MissingFunc(1)\r\nEnd Sub\r\n",
            "MissingFunc",
        ),
        (
            "NewClass.vpx",
            "Option Explicit\r\nSub Main()\r\n  Dim x\r\n  Set x = New MissingClass\r\nEnd Sub\r\n",
            "MissingClass",
        ),
        (
            "VbPrefix.vpx",
            "Option Explicit\r\nSub Main()\r\n  vball = 1\r\nEnd Sub\r\n",
            "vball",
        ),
    ];
    for (name, script, expected) in cases {
        let (code, report) = lint_json(dir.path(), name, script)?;
        assert_eq!(code, 3, "{name}: {report}");
        let undeclared = findings(&report, "script.option-explicit-undeclared");
        assert_eq!(undeclared.len(), 1, "{name}: {report}");
        assert!(
            undeclared[0]["message"]
                .as_str()
                .unwrap_or_default()
                .contains(expected),
            "{name}: {undeclared:?}"
        );
    }

    let valid = concat!(
        "Option Explicit\r\n",
        "Dim arr(2), x\r\n",
        "Class Counter\r\n",
        "End Class\r\n",
        "Sub Main()\r\n",
        "  arr(1) = 2\r\n",
        "  x = vbCrLf & vbTab\r\n",
        "  Set x = New Counter\r\n",
        "End Sub\r\n",
    );
    let (code, report) = lint_json(dir.path(), "ValidExpressions.vpx", valid)?;
    assert_eq!(code, 0, "{report}");

    let loadvpm = concat!(
        "Option Explicit\r\n",
        "LoadVPM \"01560000\", \"core.vbs\"\r\n",
        "Sub Main()\r\n",
        "  Dim local\r\n",
        "  genuinelyMissing = 5\r\n",
        "End Sub\r\n",
    );
    let (code, report) = lint_json(dir.path(), "LoadVpm.vpx", loadvpm)?;
    assert_eq!(code, 3, "{report}");
    let undeclared = findings(&report, "script.option-explicit-undeclared");
    assert_eq!(undeclared.len(), 1, "{report}");
    assert!(
        undeclared[0]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("genuinelyMissing"),
        "{undeclared:?}"
    );

    let gettext = concat!(
        "Option Explicit\r\n",
        "Sub Main()\r\n",
        "  Dim text\r\n",
        "  text = GetTextFile(\"x.vbs\")\r\n",
        "  stillMissing = 1\r\n",
        "End Sub\r\n",
    );
    let (code, report) = lint_json(dir.path(), "GetText.vpx", gettext)?;
    assert_eq!(code, 3, "{report}");
    let undeclared = findings(&report, "script.option-explicit-undeclared");
    assert_eq!(undeclared.len(), 1, "{report}");
    assert!(
        undeclared[0]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("stillMissing"),
        "{undeclared:?}"
    );

    // ExecuteGlobal dynamic code suppresses the undeclared-name flood because
    // the loaded declarations are unknown; this is the documented behavior.
    let dynamic = concat!(
        "Option Explicit\r\n",
        "ExecuteGlobal GetTextFile(\"controller.vbs\")\r\n",
        "Sub Main()\r\n",
        "  MysteryExternal = 1\r\n",
        "End Sub\r\n",
    );
    let (code, report) = lint_json(dir.path(), "Dynamic.vpx", dynamic)?;
    assert_eq!(code, 0, "{report}");
    assert!(findings(&report, "script.option-explicit-undeclared").is_empty());
    Ok(())
}

/// OI-36: a UTF-8 BOM before Option Explicit must not disable the check.
#[test]
fn utf8_bom_before_option_explicit_is_ignored() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let script = "\u{feff}Option Explicit\r\nSub Main()\r\n  missing = 1\r\nEnd Sub\r\n";
    let (code, report) = lint_json(dir.path(), "Bom.vpx", script)?;
    assert_eq!(code, 3, "{report}");
    let undeclared = findings(&report, "script.option-explicit-undeclared");
    assert_eq!(undeclared.len(), 1, "{report}");
    assert!(
        undeclared[0]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("missing"),
        "{undeclared:?}"
    );
    Ok(())
}

/// OI-37: mid-statement invalid symbols are flagged with character columns,
/// including on lines containing earlier non-ASCII characters.
#[test]
fn invalid_symbols_and_non_ascii_columns_are_reported() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let (code, report) = lint_json(
        dir.path(),
        "Semicolon.vpx",
        "Sub Main()\r\n  x=1; y=2\r\nEnd Sub\r\n",
    )?;
    assert_eq!(code, 3, "{report}");
    let malformed = findings(&report, "script.malformed-statement");
    assert!(
        malformed.iter().any(|finding| finding["line"] == 2
            && finding["column"] == 6
            && finding["message"]
                .as_str()
                .unwrap_or_default()
                .contains("';'")),
        "{malformed:?} report={report}"
    );

    let non_ascii = "Sub Main()\r\n  x = \"é\"; y = 2\r\nEnd Sub\r\n";
    let (code, report) = lint_json(dir.path(), "NonAsciiColumn.vpx", non_ascii)?;
    assert_eq!(code, 3, "{report}");
    let malformed = findings(&report, "script.malformed-statement");
    assert!(
        malformed.iter().any(|finding| finding["line"] == 2
            && finding["column"] == 10
            && finding["message"]
                .as_str()
                .unwrap_or_default()
                .contains("';'")),
        "{malformed:?} report={report}"
    );
    Ok(())
}
