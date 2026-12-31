//! WF-09 isolated worker-pool tests with stub workers. No display or real
//! Visual Pinball host is required.
#[path = "../src/runtime_common.rs"]
mod runtime_common;
#[path = "../src/runtime_pool.rs"]
mod runtime_pool;

use runtime_pool::{CancelToken, Job, NvramFixture, PoolErrorStage, PoolRequest, validate_request};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn write_stub(dir: &Path, name: &str, body: &str) -> anyhow::Result<PathBuf> {
    let path = dir.join(name);
    std::fs::write(&path, format!("@echo off\r\n{body}\r\n"))?;
    Ok(path)
}

fn job(id: &str, table: &Path, exe: &Path) -> Job {
    Job {
        id: id.into(),
        table: table.display().to_string(),
        exe: exe.display().to_string(),
        args: Vec::new(),
        timeout_ms: Some(5_000),
        env: Default::default(),
        rom: None,
        nvram_fixture: None,
    }
}

fn request(jobs: Vec<Job>) -> PoolRequest {
    PoolRequest {
        schema_version: 1,
        id: Some("pool-test".into()),
        out_root: None,
        timeout_ms: Some(5_000),
        pinmame_dir: None,
        nvram_fixture: None,
        jobs,
    }
}

#[test]
fn pool_isolates_paths_restores_nvram_and_combines_artifacts() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let out_root = dir.path().join("out");
    let tables = dir.path().join("tables");
    std::fs::create_dir_all(&tables)?;
    let table = tables.join("Stub.vpx");
    let source_bytes = b"source-table-bytes";
    std::fs::write(&table, source_bytes)?;
    std::fs::write(tables.join("Stub.vbs"), b"' table script\r\n")?;
    let snapshot = dir.path().join("start.nv");
    let snapshot_bytes = b"deterministic-nvram-fixture";
    std::fs::write(&snapshot, snapshot_bytes)?;
    let stub = write_stub(
        dir.path(),
        "success.cmd",
        concat!(
            "echo args=%*\r\n",
            "echo custom=%CUSTOM_JOB_ENV%\r\n",
            "echo log=%VPX_MCP_LOG%\r\n",
            "echo nvram=%VPX_NVRAM_DIR%\r\n",
            "echo marker>>\"%VPX_MCP_LOG%\"\r\n",
            "if not exist \"%VPX_MCP_WORK_DIR%\\captures\" mkdir \"%VPX_MCP_WORK_DIR%\\captures\"\r\n",
            "echo png-data>\"%VPX_MCP_WORK_DIR%\\captures\\shot.png\"\r\n",
            "echo {\"findings\":[\"pass\"],\"traces\":[{\"kind\":\"ball\",\"t_ms\":5}],\"captures\":[\"shot.png\"]}>\"%VPX_MCP_WORK_DIR%\\result.json\"\r\n",
            "exit /b 0"
        ),
    )?;

    let mut first = job("alpha", &table, &stub);
    first.args = vec!["--worker".into(), "alpha".into()];
    first.env.insert("CUSTOM_JOB_ENV".into(), "value-a".into());
    first.rom = Some("acdr_087h".into());
    first.nvram_fixture = Some(NvramFixture {
        snapshot: snapshot.display().to_string(),
        mode: Some("restore".into()),
        rom: None,
        filename: Some("acdr_087h.nv".into()),
    });
    let mut second = job("beta", &table, &stub);
    second.env.insert("CUSTOM_JOB_ENV".into(), "value-b".into());
    let pool = request(vec![first, second]);
    validate_request(&pool)?;

    let report = runtime_pool::run(&pool, &out_root, 2)?;
    assert_eq!(report.jobs_requested, 2);
    assert_eq!(report.jobs_completed, 2, "{report:?}");
    assert_eq!(report.jobs_failed, 0);
    assert!(!report.cancelled);
    assert!(
        report
            .shared_constraints
            .iter()
            .any(|line| line.contains("GPU") && line.contains("audio")),
        "{}",
        report.shared_constraints.join("; ")
    );
    let expected_sha = sha256(source_bytes);
    let expected_fixture_sha = sha256(snapshot_bytes);
    let mut logs = std::collections::BTreeSet::new();
    let mut work_dirs = std::collections::BTreeSet::new();
    for job_report in &report.jobs {
        assert_eq!(job_report.status, "completed", "{job_report:?}");
        assert_eq!(job_report.exit_code, Some(0));
        assert!(job_report.cleanup.process_exited);
        assert!(!job_report.cleanup.killed);
        let work_dir = PathBuf::from(job_report.work_dir.as_deref().unwrap());
        assert!(work_dirs.insert(work_dir.clone()));
        assert!(work_dir.starts_with(dunce::canonicalize(&out_root)?));
        assert_eq!(
            job_report.table_sha256.as_deref(),
            Some(expected_sha.as_str())
        );
        let table_copy = PathBuf::from(job_report.table_copy.as_deref().unwrap());
        assert!(table_copy.starts_with(&work_dir));
        assert_eq!(std::fs::read(&table_copy)?, source_bytes);
        assert!(table_copy.with_extension("vbs").is_file());
        let prefs = PathBuf::from(job_report.prefs_dir.as_deref().unwrap());
        let ini = PathBuf::from(job_report.ini.as_deref().unwrap());
        assert!(prefs.is_dir() && prefs.starts_with(&work_dir));
        assert!(ini.is_file() && ini.starts_with(&work_dir));
        let log = PathBuf::from(job_report.log.as_deref().unwrap());
        assert!(logs.insert(log.clone()), "logs must be unique");
        assert!(log.starts_with(&work_dir));
        let pinmame = PathBuf::from(job_report.pinmame_dir.as_deref().unwrap());
        let nvram = PathBuf::from(job_report.nvram_dir.as_deref().unwrap());
        assert!(pinmame.starts_with(&work_dir));
        assert!(nvram.starts_with(&pinmame));
        assert_eq!(job_report.command_line.contains("-Play"), true);
        assert!(job_report.command_line.contains("-PrefPath"));
        assert!(job_report.command_line.contains("-Ini"));
        let stdout = job_report.stdout_tail.join("\n");
        assert!(stdout.contains(&log.display().to_string()), "{stdout}");
        assert!(stdout.contains(&nvram.display().to_string()), "{stdout}");
        assert!(stdout.contains("-PrefPath"), "{stdout}");
        assert!(stdout.contains("-Ini"), "{stdout}");
        assert!(
            job_report
                .log_tail
                .iter()
                .any(|line| line.contains("marker"))
        );
        assert_eq!(job_report.findings, vec![serde_json::json!("pass")]);
        assert_eq!(job_report.traces[0]["kind"], "ball");
        assert_eq!(job_report.captures[0], serde_json::json!("shot.png"));
    }
    let alpha = report.jobs.iter().find(|job| job.id == "alpha").unwrap();
    let fixture = alpha.nvram_fixture.as_ref().expect("fixture report");
    assert_eq!(fixture.state, "applied");
    assert_eq!(fixture.mode, "restore");
    assert_eq!(
        fixture.sha256.as_deref(),
        Some(expected_fixture_sha.as_str())
    );
    assert_eq!(fixture.bytes, Some(snapshot_bytes.len() as u64));
    let target = PathBuf::from(fixture.target.as_deref().unwrap());
    assert_eq!(std::fs::read(&target)?, snapshot_bytes);
    assert_eq!(
        std::fs::read(&table)?,
        source_bytes,
        "source table unchanged"
    );
    assert!(
        alpha
            .stdout_tail
            .iter()
            .any(|line| line.contains("custom=value-a"))
    );
    let beta = report.jobs.iter().find(|job| job.id == "beta").unwrap();
    assert!(
        beta.stdout_tail
            .iter()
            .any(|line| line.contains("custom=value-b"))
    );
    Ok(())
}

#[test]
fn pool_runs_jobs_in_parallel_with_bounded_concurrency() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let out_root = dir.path().join("out");
    let tables = dir.path().join("tables");
    std::fs::create_dir_all(&tables)?;
    let table = tables.join("Stub.vpx");
    std::fs::write(&table, b"table")?;
    // Each worker announces itself and waits for a shared release file. Both
    // started files can only appear together when concurrency > 1.
    let stub = write_stub(
        dir.path(),
        "barrier.cmd",
        concat!(
            "echo started>\"%VPX_MCP_OUT_ROOT%\\started-%VPX_MCP_JOB_ID%\"\r\n",
            ":wait\r\n",
            "if exist \"%VPX_MCP_OUT_ROOT%\\release\" goto done\r\n",
            "ping -n 1 127.0.0.1 >nul\r\n",
            "goto wait\r\n",
            ":done\r\n",
            "exit /b 0"
        ),
    )?;
    let pool = request(vec![job("one", &table, &stub), job("two", &table, &stub)]);
    let cancel = CancelToken::new();
    let out_clone = out_root.clone();
    let pool_clone = pool.clone();
    let handle = std::thread::spawn(move || {
        runtime_pool::run_with_cancel(&pool_clone, &out_clone, 2, &cancel)
    });
    let started_one = out_root.join("started-one");
    let started_two = out_root.join("started-two");
    let wait_until = Instant::now() + Duration::from_secs(10);
    while Instant::now() < wait_until && !(started_one.is_file() && started_two.is_file()) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        started_one.is_file() && started_two.is_file(),
        "both workers must run concurrently before release"
    );
    std::fs::write(out_root.join("release"), b"go")?;
    let report = handle.join().expect("pool thread")?;
    assert_eq!(report.jobs_completed, 2, "{report:?}");
    assert_eq!(report.max_jobs, 2);
    Ok(())
}

#[test]
fn pool_reports_partial_failures_and_collects_stderr_tails() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let out_root = dir.path().join("out");
    let tables = dir.path().join("tables");
    std::fs::create_dir_all(&tables)?;
    let table = tables.join("Stub.vpx");
    std::fs::write(&table, b"table")?;
    let ok_stub = write_stub(
        dir.path(),
        "ok.cmd",
        "echo {\"findings\":[\"ok\"]}>\"%VPX_MCP_WORK_DIR%\\result.json\"\r\nexit /b 0",
    )?;
    let fail_stub = write_stub(
        dir.path(),
        "fail.cmd",
        "echo worker failed 1>&2\r\nexit /b 7",
    )?;
    let slow_stub = write_stub(
        dir.path(),
        "slow.cmd",
        "ping -n 30 127.0.0.1 >nul\r\nexit /b 0",
    )?;
    let mut slow = job("slow", &table, &slow_stub);
    slow.timeout_ms = Some(300);
    let pool = request(vec![
        job("good", &table, &ok_stub),
        job("bad", &table, &fail_stub),
        slow,
    ]);
    let report = runtime_pool::run(&pool, &out_root, 3)?;
    assert_eq!(report.jobs_completed, 1, "{report:?}");
    assert_eq!(report.jobs_failed, 2);
    let good = report.jobs.iter().find(|job| job.id == "good").unwrap();
    assert_eq!(good.status, "completed");
    assert_eq!(good.exit_code, Some(0));
    assert_eq!(good.findings, vec![serde_json::json!("ok")]);
    let bad = report.jobs.iter().find(|job| job.id == "bad").unwrap();
    assert_eq!(bad.status, "failed");
    assert_eq!(bad.exit_code, Some(7));
    assert!(
        bad.stderr_tail
            .iter()
            .any(|line| line.contains("worker failed")),
        "{:?}",
        bad.stderr_tail
    );
    let slow = report.jobs.iter().find(|job| job.id == "slow").unwrap();
    assert_eq!(slow.status, "timeout");
    assert_eq!(slow.exit_code, None);
    assert!(slow.cleanup.process_exited);
    assert!(slow.cleanup.killed, "{slow:?}");
    Ok(())
}

#[test]
fn pool_cancellation_stops_running_workers_and_cleans_up() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let out_root = dir.path().join("out");
    let tables = dir.path().join("tables");
    std::fs::create_dir_all(&tables)?;
    let table = tables.join("Stub.vpx");
    std::fs::write(&table, b"table")?;
    let stub = write_stub(
        dir.path(),
        "long.cmd",
        concat!(
            "echo started>\"%VPX_MCP_OUT_ROOT%\\started-%VPX_MCP_JOB_ID%\"\r\n",
            ":loop\r\n",
            "ping -n 1 127.0.0.1 >nul\r\n",
            "goto loop"
        ),
    )?;
    let pool = request(vec![job("run", &table, &stub)]);
    let cancel = CancelToken::new();
    let out_clone = out_root.clone();
    let pool_clone = pool.clone();
    let cancel_clone = cancel.clone();
    let handle = std::thread::spawn(move || {
        runtime_pool::run_with_cancel(&pool_clone, &out_clone, 1, &cancel_clone)
    });
    let started = out_root.join("started-run");
    let wait_until = Instant::now() + Duration::from_secs(10);
    while Instant::now() < wait_until && !started.is_file() {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(started.is_file(), "worker did not start");
    cancel.cancel();
    let report = handle.join().expect("pool thread")?;
    assert!(report.cancelled);
    assert_eq!(report.jobs_failed, 1, "{report:?}");
    let job_report = &report.jobs[0];
    assert_eq!(job_report.status, "cancelled", "{job_report:?}");
    assert!(job_report.cleanup.process_exited);
    assert!(job_report.cleanup.killed, "{job_report:?}");
    assert!(
        job_report
            .notes
            .iter()
            .any(|note| note.contains("cancelled")),
        "{:?}",
        job_report.notes
    );

    // Cancelled before any job starts: queued jobs are reported cancelled
    // without launching the stub.
    let out_cancelled = dir.path().join("out-cancelled");
    let cancel = CancelToken::new();
    cancel.cancel();
    let report = runtime_pool::run_with_cancel(&pool, &out_cancelled, 1, &cancel)?;
    assert_eq!(report.jobs[0].status, "cancelled");
    assert_eq!(report.jobs[0].exit_code, None);
    assert!(!out_cancelled.join("started-run").exists());
    Ok(())
}

#[test]
fn pool_cli_parser_validates_bounds_and_writes_fresh_report() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let out_root = dir.path().join("out");
    let tables = dir.path().join("tables");
    std::fs::create_dir_all(&tables)?;
    let table = tables.join("Stub.vpx");
    std::fs::write(&table, b"table")?;
    let stub = write_stub(dir.path(), "cli.cmd", "exit /b 0")?;
    let request_path = dir.path().join("pool.json");
    let pool = request(vec![job("cli-job", &table, &stub)]);
    std::fs::write(&request_path, serde_json::to_vec_pretty(&pool)?)?;

    let bad_jobs = runtime_pool::parse(vec![
        "--request".into(),
        request_path.clone().into_os_string(),
        "--jobs".into(),
        "0".into(),
    ]);
    assert!(bad_jobs.is_err());
    let too_many = runtime_pool::parse(vec![
        "--request".into(),
        request_path.clone().into_os_string(),
        "--jobs".into(),
        "17".into(),
    ]);
    assert!(too_many.is_err());
    let help = runtime_pool::parse(vec!["--help".into()]);
    assert!(help.is_err()); // --help is handled by cli before parse
    assert!(runtime_pool::help_text().contains("--jobs"));
    assert!(runtime_pool::help_text().contains("GPU"));
    assert!(runtime_pool::help_text().contains("audio"));

    let report_path = dir.path().join("report.json");
    let code = runtime_pool::cli(vec![
        "--request".into(),
        request_path.into_os_string(),
        "--jobs".into(),
        "1".into(),
        "--out-root".into(),
        out_root.into_os_string(),
        "--json".into(),
        report_path.clone().into_os_string(),
    ]);
    assert_eq!(code, 0);
    let written: serde_json::Value = serde_json::from_slice(&std::fs::read(&report_path)?)?;
    assert_eq!(written["schema_version"], 1);
    assert_eq!(written["jobs_completed"], 1, "{written}");
    assert_eq!(written["jobs"][0]["status"], "completed");
    assert!(
        written["shared_constraints"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
    );
    // --json refuses to clobber an existing report.
    let code = runtime_pool::cli(vec![
        "--request".into(),
        dir.path().join("pool.json").into_os_string(),
        "--out-root".into(),
        dir.path().join("out2").into_os_string(),
        "--json".into(),
        report_path.into_os_string(),
    ]);
    assert_eq!(code, 4);
    Ok(())
}

/// Reviewer regression: an explicit NVRAM fixture that cannot be prepared
/// fails the job closed instead of launching a non-deterministic run.
#[test]
fn pool_fails_closed_when_explicit_nvram_fixture_is_missing() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let out_root = dir.path().join("out");
    let table = dir.path().join("Stub.vpx");
    std::fs::write(&table, b"table")?;
    let stub = write_stub(
        dir.path(),
        "marker.cmd",
        "echo launched>\"%VPX_MCP_WORK_DIR%\\launched.txt\"\r\nexit /b 0",
    )?;
    let mut job = job("missing-fixture", &table, &stub);
    job.nvram_fixture = Some(NvramFixture {
        snapshot: dir.path().join("does-not-exist.nv").display().to_string(),
        mode: Some("restore".into()),
        rom: Some("tfmt_100h".into()),
        filename: Some("tfmt_100h.nv".into()),
    });
    let pool = runtime_pool::run(&request(vec![job]), &out_root, 1)?;
    assert_eq!(pool.jobs_failed, 1, "{pool:?}");
    let report = &pool.jobs[0];
    assert_eq!(report.status, "invalid", "{report:?}");
    assert_eq!(report.exit_code, None);
    assert!(
        report
            .notes
            .iter()
            .any(|note| note.contains("refusing to launch a non-deterministic run")),
        "{:?}",
        report.notes
    );
    let work_dir = report
        .work_dir
        .as_deref()
        .expect("job work directory allocated before fixture preparation");
    assert!(
        !Path::new(work_dir).join("launched.txt").exists(),
        "stub must not launch when fixture preparation fails"
    );
    Ok(())
}

/// Reviewer regression OI-23: raw ids and plain names are used for directories
/// and fixture filenames, so leading/trailing whitespace and Windows trailing
/// dots must be rejected instead of merely trimmed for validation.
#[test]
fn pool_validation_rejects_untrimmed_and_windows_colliding_ids_and_names() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = dir.path().join("Stub.vpx");
    std::fs::write(&table, b"table")?;
    let stub = write_stub(dir.path(), "noop.cmd", "exit /b 0")?;
    let base = || request(vec![job("ok", &table, &stub)]);

    for bad_id in [
        "a ", "a.", " a", ".", "..", "a..b", "", "a/b", "a\\b", "CON", "con", "PRN", "AUX", "NUL",
        "COM1", "com9", "LPT1", "lpt9", "NUL.txt",
    ] {
        let mut pool = base();
        pool.jobs[0].id = bad_id.into();
        assert!(
            validate_request(&pool).is_err(),
            "job id {bad_id:?} must be rejected"
        );
    }
    for bad_id in ["a ", "a.", " a", "CON", "nul"] {
        let mut pool = base();
        pool.id = Some(bad_id.into());
        assert!(
            validate_request(&pool).is_err(),
            "pool id {bad_id:?} must be rejected"
        );
    }
    for bad_name in [
        "a ", "a.", " a", "CON", "con", "PRN", "AUX", "NUL", "COM1", "lpt9", "NUL.nv", "nul.nv",
    ] {
        let mut job_rom = base();
        job_rom.jobs[0].rom = Some(bad_name.into());
        assert!(
            validate_request(&job_rom).is_err(),
            "job rom {bad_name:?} must be rejected"
        );

        let mut fixture_rom = base();
        fixture_rom.jobs[0].nvram_fixture = Some(NvramFixture {
            snapshot: "snap.nv".into(),
            mode: Some("restore".into()),
            rom: Some(bad_name.into()),
            filename: None,
        });
        assert!(
            validate_request(&fixture_rom).is_err(),
            "fixture rom {bad_name:?} must be rejected"
        );

        let mut fixture_filename = base();
        fixture_filename.jobs[0].nvram_fixture = Some(NvramFixture {
            snapshot: "snap.nv".into(),
            mode: Some("restore".into()),
            rom: None,
            filename: Some(bad_name.into()),
        });
        assert!(
            validate_request(&fixture_filename).is_err(),
            "fixture filename {bad_name:?} must be rejected"
        );
    }
    let mut valid = base();
    valid.jobs[0].rom = Some("acdr_087h.nv".into());
    valid.jobs[0].nvram_fixture = Some(NvramFixture {
        snapshot: "snap.nv".into(),
        mode: Some("seed".into()),
        rom: Some("acdr_087h".into()),
        filename: Some("acdr_087h.nv".into()),
    });
    validate_request(&valid)?;

    let max_target = format!("{}.nv", "a".repeat(125));
    assert_eq!(max_target.len(), 128);
    let mut max_valid = base();
    max_valid.jobs[0].nvram_fixture = Some(NvramFixture {
        snapshot: "snap.nv".into(),
        mode: Some("restore".into()),
        rom: None,
        filename: Some(max_target),
    });
    validate_request(&max_valid)?;
    for too_long in ["a".repeat(126), format!("{}.nv", "a".repeat(126))] {
        let mut invalid = base();
        invalid.jobs[0].nvram_fixture = Some(NvramFixture {
            snapshot: "snap.nv".into(),
            mode: Some("restore".into()),
            rom: None,
            filename: Some(too_long),
        });
        assert!(
            validate_request(&invalid).is_err(),
            "a fixture filename whose .nv target exceeds 128 characters must be rejected"
        );
    }

    let duplicate = request(vec![job("dup", &table, &stub), job("dup", &table, &stub)]);
    assert!(validate_request(&duplicate).is_err());
    let case_collision = request(vec![job("Dup", &table, &stub), job("dup", &table, &stub)]);
    assert!(validate_request(&case_collision).is_err());
    Ok(())
}

#[test]
fn pool_validation_rejects_malformed_requests() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let table = dir.path().join("Stub.vpx");
    std::fs::write(&table, b"table")?;
    let stub = write_stub(dir.path(), "noop.cmd", "exit /b 0")?;

    let mut bad_schema = request(vec![job("ok", &table, &stub)]);
    bad_schema.schema_version = 2;
    assert!(validate_request(&bad_schema).is_err());
    assert!(validate_request(&request(vec![])).is_err());

    let mut bad_timeout = request(vec![job("ok", &table, &stub)]);
    bad_timeout.timeout_ms = Some(0);
    assert!(validate_request(&bad_timeout).is_err());
    let mut bad_job_timeout = request(vec![job("ok", &table, &stub)]);
    bad_job_timeout.jobs[0].timeout_ms = Some(3_600_001);
    assert!(validate_request(&bad_job_timeout).is_err());

    let mut bad_table = request(vec![job("ok", &table, &stub)]);
    bad_table.jobs[0].table = "../escape.vpx".into();
    assert!(validate_request(&bad_table).is_err());

    let mut bad_fixture_mode = request(vec![job("ok", &table, &stub)]);
    bad_fixture_mode.nvram_fixture = Some(NvramFixture {
        snapshot: "snap.nv".into(),
        mode: Some("replace".into()),
        rom: None,
        filename: None,
    });
    assert!(validate_request(&bad_fixture_mode).is_err());

    let mut traversal_snapshot = request(vec![job("ok", &table, &stub)]);
    traversal_snapshot.jobs[0].nvram_fixture = Some(NvramFixture {
        snapshot: "../snap.nv".into(),
        mode: None,
        rom: None,
        filename: None,
    });
    assert!(validate_request(&traversal_snapshot).is_err());

    let mut too_many_args = request(vec![job("ok", &table, &stub)]);
    too_many_args.jobs[0].args = vec!["x".into(); 65];
    assert!(validate_request(&too_many_args).is_err());
    let mut nul_arg = request(vec![job("ok", &table, &stub)]);
    nul_arg.jobs[0].args = vec!["bad\0arg".into()];
    assert!(validate_request(&nul_arg).is_err());

    let mut bad_env = request(vec![job("ok", &table, &stub)]);
    bad_env.jobs[0].env.insert("bad key".into(), "value".into());
    assert!(validate_request(&bad_env).is_err());
    let mut too_many_env = request(vec![job("ok", &table, &stub)]);
    for index in 0..33 {
        too_many_env.jobs[0]
            .env
            .insert(format!("VAR_{index}"), "value".into());
    }
    assert!(validate_request(&too_many_env).is_err());

    let mut too_many_jobs = request(Vec::new());
    for index in 0..65 {
        too_many_jobs
            .jobs
            .push(job(&format!("job-{index}"), &table, &stub));
    }
    assert!(validate_request(&too_many_jobs).is_err());
    Ok(())
}

/// Reviewer regression OI-41/OI-22: fixture seed skips an existing target,
/// seeds an absent target, and restore overwrites an existing target, while
/// the shared PinMAME folder is copied per job and never modified.
#[test]
fn pool_nvram_fixture_seed_skips_existing_and_restore_overwrites() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let out_root = dir.path().join("out");
    let table = dir.path().join("Stub.vpx");
    std::fs::write(&table, b"table")?;
    let stub = write_stub(dir.path(), "fixture.cmd", "exit /b 0")?;
    let snapshot = dir.path().join("start.nv");
    let snapshot_bytes = b"new-fixture-bytes";
    std::fs::write(&snapshot, snapshot_bytes)?;
    let shared_pinmame = dir.path().join("SharedPinMAME");
    std::fs::create_dir_all(shared_pinmame.join("nvram"))?;
    let shared_nvram = shared_pinmame.join("nvram").join("tfmt_100h.nv");
    std::fs::write(&shared_nvram, b"shared-existing-bytes")?;

    let mut seed_existing = job("seed-existing", &table, &stub);
    seed_existing.nvram_fixture = Some(NvramFixture {
        snapshot: snapshot.display().to_string(),
        mode: Some("seed".into()),
        rom: None,
        filename: Some("tfmt_100h.nv".into()),
    });
    let mut seed_absent = job("seed-absent", &table, &stub);
    seed_absent.nvram_fixture = Some(NvramFixture {
        snapshot: snapshot.display().to_string(),
        mode: Some("seed".into()),
        rom: None,
        filename: Some("absent_rom.nv".into()),
    });
    let mut restore = job("restore", &table, &stub);
    restore.nvram_fixture = Some(NvramFixture {
        snapshot: snapshot.display().to_string(),
        mode: Some("restore".into()),
        rom: None,
        filename: Some("tfmt_100h.nv".into()),
    });
    let mut pool = request(vec![seed_existing, seed_absent, restore]);
    pool.pinmame_dir = Some(shared_pinmame.display().to_string());
    validate_request(&pool)?;

    let report = runtime_pool::run(&pool, &out_root, 3)?;
    assert_eq!(report.jobs_completed, 3, "{report:?}");
    assert_eq!(report.jobs_failed, 0);
    let find = |id: &str| report.jobs.iter().find(|item| item.id == id).unwrap();

    let seed_existing_report = find("seed-existing");
    let fixture = seed_existing_report.nvram_fixture.as_ref().unwrap();
    assert_eq!(fixture.state, "skipped", "{fixture:?}");
    let target = PathBuf::from(fixture.target.as_deref().unwrap());
    assert_eq!(std::fs::read(&target)?, b"shared-existing-bytes");
    assert!(target.starts_with(seed_existing_report.pinmame_dir.as_deref().unwrap()));

    let seed_absent_report = find("seed-absent");
    let fixture = seed_absent_report.nvram_fixture.as_ref().unwrap();
    assert_eq!(fixture.state, "applied", "{fixture:?}");
    let target = PathBuf::from(fixture.target.as_deref().unwrap());
    assert_eq!(std::fs::read(&target)?, snapshot_bytes);

    let restore_report = find("restore");
    let fixture = restore_report.nvram_fixture.as_ref().unwrap();
    assert_eq!(fixture.state, "applied", "{fixture:?}");
    let target = PathBuf::from(fixture.target.as_deref().unwrap());
    assert_eq!(std::fs::read(&target)?, snapshot_bytes);
    assert_ne!(
        restore_report.pinmame_dir, seed_existing_report.pinmame_dir,
        "each job must receive its own private PinMAME folder"
    );
    assert_eq!(
        std::fs::read(&shared_nvram)?,
        b"shared-existing-bytes",
        "shared PinMAME source must not be modified"
    );
    Ok(())
}

struct CwdGuard {
    previous: PathBuf,
}

impl CwdGuard {
    fn change_to(path: &Path) -> anyhow::Result<Self> {
        let previous = std::env::current_dir()?;
        std::env::set_current_dir(path)?;
        Ok(Self { previous })
    }
}

impl Drop for CwdGuard {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.previous);
    }
}

/// Reviewer regression OI-23: relative snapshots resolve only under the pool
/// out-root; a stale file in the process working directory is never used and
/// cannot change which base is selected.
#[test]
fn pool_relative_snapshot_resolves_only_against_out_root() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let cwd = dir.path().join("cwd");
    std::fs::create_dir_all(&cwd)?;
    let out_root = dir.path().join("out");
    std::fs::create_dir_all(&out_root)?;
    let table = dir.path().join("Stub.vpx");
    std::fs::write(&table, b"table")?;
    let stub = write_stub(dir.path(), "snapshot.cmd", "exit /b 0")?;
    std::fs::write(cwd.join("stale.nv"), b"cwd-stale-bytes")?;
    let _guard = CwdGuard::change_to(&cwd)?;

    let mut cwd_only = job("cwd-only", &table, &stub);
    cwd_only.nvram_fixture = Some(NvramFixture {
        snapshot: "stale.nv".into(),
        mode: Some("restore".into()),
        rom: None,
        filename: Some("rom.nv".into()),
    });
    let report = runtime_pool::run(&request(vec![cwd_only]), &out_root, 1)?;
    assert_eq!(report.jobs_failed, 1, "{report:?}");
    assert_eq!(report.jobs[0].status, "invalid");
    assert!(
        report.jobs[0]
            .notes
            .iter()
            .any(|note| note.contains("refusing to launch a non-deterministic run")),
        "{:?}",
        report.jobs[0].notes
    );

    let out_fixture_bytes = b"out-root-fixture-bytes";
    std::fs::write(out_root.join("stale.nv"), out_fixture_bytes)?;
    std::fs::write(cwd.join("stale.nv"), b"cwd-other-bytes")?;
    let mut from_root = job("from-root", &table, &stub);
    from_root.nvram_fixture = Some(NvramFixture {
        snapshot: "stale.nv".into(),
        mode: Some("restore".into()),
        rom: None,
        filename: Some("rom.nv".into()),
    });
    let report = runtime_pool::run(&request(vec![from_root]), &out_root, 1)?;
    assert_eq!(report.jobs_completed, 1, "{report:?}");
    let fixture = report.jobs[0].nvram_fixture.as_ref().unwrap();
    assert_eq!(fixture.state, "applied");
    let expected_snapshot = dunce::canonicalize(&out_root)?.join("stale.nv");
    assert_eq!(PathBuf::from(&fixture.snapshot), expected_snapshot);
    let target = PathBuf::from(fixture.target.as_deref().unwrap());
    assert_eq!(std::fs::read(&target)?, out_fixture_bytes);
    Ok(())
}

#[test]
fn pool_expands_all_placeholders_in_job_args() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let out_root = dir.path().join("out");
    let table = dir.path().join("Stub.vpx");
    std::fs::write(&table, b"table")?;
    let stub = write_stub(
        dir.path(),
        "args.cmd",
        concat!(
            "echo arg1=%1\r\n",
            "echo arg2=%2\r\n",
            "echo arg3=%3\r\n",
            "echo arg4=%4\r\n",
            "echo arg5=%5\r\n",
            "echo arg6=%6\r\n",
            "echo arg7=%7\r\n",
            "echo arg8=%8\r\n",
            "echo arg9=%9\r\n",
            "exit /b 0"
        ),
    )?;
    let mut placeholders = job("placeholders", &table, &stub);
    placeholders.args = vec![
        "{job_id}".into(),
        "{work_dir}".into(),
        "{table}".into(),
        "{prefs}".into(),
        "{ini}".into(),
        "{log}".into(),
        "{pinmame_dir}".into(),
        "{nvram_dir}".into(),
        "{out_root}".into(),
    ];
    let report = runtime_pool::run(&request(vec![placeholders]), &out_root, 1)?;
    assert_eq!(report.jobs_completed, 1, "{report:?}");
    let job_report = &report.jobs[0];
    assert_eq!(job_report.status, "completed", "{job_report:?}");
    let expected = [
        ("job_id", "placeholders".to_string()),
        ("work_dir", job_report.work_dir.clone().unwrap()),
        ("table", job_report.table_copy.clone().unwrap()),
        ("prefs", job_report.prefs_dir.clone().unwrap()),
        ("ini", job_report.ini.clone().unwrap()),
        ("log", job_report.log.clone().unwrap()),
        ("pinmame_dir", job_report.pinmame_dir.clone().unwrap()),
        ("nvram_dir", job_report.nvram_dir.clone().unwrap()),
        ("out_root", report.out_root.clone()),
    ];
    let stdout = job_report.stdout_tail.join("\n");
    assert!(
        !job_report.command_line.contains('{'),
        "{}",
        job_report.command_line
    );
    assert!(!stdout.contains('{'), "{stdout}");
    for (label, value) in &expected {
        assert!(
            job_report.command_line.contains(value.as_str()),
            "command line missing {label}={value}: {}",
            job_report.command_line
        );
        assert!(
            stdout.contains(value.as_str()),
            "stdout missing {label}={value}: {stdout}"
        );
    }
    for placeholder in [
        "{job_id}",
        "{work_dir}",
        "{table}",
        "{prefs}",
        "{ini}",
        "{log}",
        "{pinmame_dir}",
        "{nvram_dir}",
        "{out_root}",
    ] {
        assert!(
            !job_report.command_line.contains(placeholder),
            "unexpanded {placeholder} in {}",
            job_report.command_line
        );
    }
    Ok(())
}

/// Reviewer regression OI-22: the private ini must wire `[Standalone]
/// PinMAMEPath` to the job's private PinMAME folder (which contains the
/// isolated nvram folder), and stub workers see those folders through the
/// documented helper environment variables.
#[test]
fn pool_private_ini_wires_pinmame_path_and_stub_sees_isolated_folders() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let out_root = dir.path().join("out");
    let table = dir.path().join("Stub.vpx");
    std::fs::write(&table, b"table")?;
    let shared_pinmame = dir.path().join("SharedPinMAME");
    std::fs::create_dir_all(shared_pinmame.join("nvram"))?;
    std::fs::write(shared_pinmame.join("nvram").join("rom.nv"), b"shared")?;
    let stub = write_stub(
        dir.path(),
        "pinmame.cmd",
        concat!(
            "echo pinmame=%VPX_PINMAME_DIR%\r\n",
            "echo nvram=%VPX_NVRAM_DIR%\r\n",
            "echo workdir=%VPX_MCP_WORK_DIR%\r\n",
            "if not exist \"%VPX_PINMAME_DIR%\\nvram\" exit /b 9\r\n",
            "if not exist \"%VPX_NVRAM_DIR%\" exit /b 9\r\n",
            "exit /b 0"
        ),
    )?;
    let mut pool = request(vec![job("wired", &table, &stub)]);
    pool.pinmame_dir = Some(shared_pinmame.display().to_string());
    validate_request(&pool)?;

    let report = runtime_pool::run(&pool, &out_root, 1)?;
    assert_eq!(report.jobs_completed, 1, "{report:?}");
    let job_report = &report.jobs[0];
    assert_eq!(job_report.status, "completed", "{job_report:?}");
    let work_dir = job_report.work_dir.clone().unwrap();
    let pinmame = job_report.pinmame_dir.clone().unwrap();
    let nvram = job_report.nvram_dir.clone().unwrap();
    assert_ne!(Path::new(&pinmame), shared_pinmame.as_path());
    assert!(Path::new(&pinmame).starts_with(&work_dir));
    assert!(Path::new(&nvram).starts_with(&pinmame));
    let ini = PathBuf::from(job_report.ini.as_deref().unwrap());
    let ini_text = std::fs::read_to_string(&ini)?;
    assert!(ini_text.contains("[Player]"), "{ini_text}");
    assert!(ini_text.contains("[Standalone]"), "{ini_text}");
    assert!(
        ini_text.contains(&format!("PinMAMEPath = {pinmame}")),
        "private ini must wire PinMAMEPath to the private folder: {ini_text}"
    );
    let stdout = job_report.stdout_tail.join("\n");
    assert!(stdout.contains(&format!("pinmame={pinmame}")), "{stdout}");
    assert!(stdout.contains(&format!("nvram={nvram}")), "{stdout}");
    assert!(stdout.contains(&format!("workdir={work_dir}")), "{stdout}");
    assert!(
        job_report
            .notes
            .iter()
            .any(|note| note.contains("[Standalone] PinMAMEPath")),
        "{:?}",
        job_report.notes
    );
    Ok(())
}

#[test]
fn pool_help_documents_schema_placeholders_and_launch_contract() {
    let help = runtime_pool::help_text();
    for needle in [
        "--jobs",
        "GPU",
        "audio",
        "Pool request schema",
        "schema_version",
        "pinmame_dir",
        "nvram_fixture",
        "jobs",
        "exe",
        "{job_id}",
        "{pinmame_dir}",
        "{nvram_dir}",
        "[Standalone] PinMAMEPath",
        "-Play",
        "-PrefPath",
        "-Ini",
        "player-session",
        "raw",
        "out-root",
    ] {
        assert!(
            help.contains(needle),
            "help_text missing {needle:?}:\n{help}"
        );
    }
}

/// Reviewer regression OI-24: validation failures stay exit code 2, while
/// execution/output setup failures (for example cannot create out-root) are
/// classified separately as exit code 4.
#[test]
fn pool_cli_classifies_validation_and_execution_errors() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let out_root = dir.path().join("out");
    let table = dir.path().join("Stub.vpx");
    std::fs::write(&table, b"table")?;
    let stub = write_stub(dir.path(), "errors.cmd", "exit /b 0")?;

    let mut bad_request = request(vec![job("ok", &table, &stub)]);
    bad_request.schema_version = 2;
    let error = runtime_pool::run(&bad_request, &out_root, 1).unwrap_err();
    assert_eq!(error.stage(), PoolErrorStage::InvalidInput);
    assert_eq!(error.exit_code(), 2);
    assert_eq!(error.label(), "VPX_RUNTIME_POOL_INVALID_INPUT");

    let valid_request = request(vec![job("ok", &table, &stub)]);
    let error = runtime_pool::run(&valid_request, &out_root, 0).unwrap_err();
    assert_eq!(error.stage(), PoolErrorStage::InvalidInput);
    assert_eq!(error.exit_code(), 2);

    let blocker = dir.path().join("blocker-file");
    std::fs::write(&blocker, b"not a directory")?;
    let blocked_root = blocker.join("out");
    let error = runtime_pool::run(&valid_request, &blocked_root, 1).unwrap_err();
    assert_eq!(error.stage(), PoolErrorStage::Execution);
    assert_eq!(error.exit_code(), 4);
    assert_eq!(error.label(), "VPX_RUNTIME_POOL_OUTPUT_ERROR");
    assert!(
        format!("{error:#}").contains("Cannot create pool output root"),
        "{error:#}"
    );

    let request_path = dir.path().join("pool.json");
    std::fs::write(&request_path, serde_json::to_vec_pretty(&valid_request)?)?;
    let code = runtime_pool::cli(vec![
        "--request".into(),
        request_path.clone().into_os_string(),
        "--out-root".into(),
        blocked_root.into_os_string(),
    ]);
    assert_eq!(code, 4);

    let bad_path = dir.path().join("bad.json");
    std::fs::write(&bad_path, serde_json::to_vec_pretty(&bad_request)?)?;
    let code = runtime_pool::cli(vec![
        "--request".into(),
        bad_path.into_os_string(),
        "--out-root".into(),
        out_root.into_os_string(),
    ]);
    assert_eq!(code, 2);
    Ok(())
}

/// Reviewer regression OI-39: report assembly derives cancelled from actual
/// job statuses, never from a live token that may have fired after all jobs
/// completed.
#[test]
fn pool_report_cancelled_uses_job_statuses_not_a_late_cancel_token() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let out_root = dir.path().join("out");
    let table = dir.path().join("Stub.vpx");
    std::fs::write(&table, b"table")?;
    let stub = write_stub(dir.path(), "quick.cmd", "exit /b 0")?;
    let pool = request(vec![job("done", &table, &stub)]);

    let cancel = CancelToken::new();
    let report = runtime_pool::run_with_cancel(&pool, &out_root, 1, &cancel)?;
    assert_eq!(report.jobs_completed, 1, "{report:?}");
    assert!(!report.cancelled);
    assert!(!runtime_pool::derive_cancelled(&report.jobs));

    // Assemble a report from those completed jobs while the live token is
    // cancelled, simulating a timer firing after all jobs completed. A report
    // that copied the token would incorrectly flip cancelled to true.
    cancel.cancel();
    let assembled = runtime_pool::assemble_pool_report(
        &pool,
        &out_root,
        1,
        report.duration_ms,
        report.jobs,
        &cancel,
    );
    assert_eq!(assembled.jobs_completed, 1, "{assembled:?}");
    assert!(!assembled.cancelled, "{assembled:?}");

    // A genuinely cancelled job still marks the report cancelled even when
    // the token passed at assembly is not set.
    let cancelled_root = dir.path().join("out-cancelled");
    let cancelled_token = CancelToken::new();
    cancelled_token.cancel();
    let cancelled_report =
        runtime_pool::run_with_cancel(&pool, &cancelled_root, 1, &cancelled_token)?;
    assert_eq!(cancelled_report.jobs[0].status, "cancelled");
    assert!(cancelled_report.cancelled);
    assert!(runtime_pool::derive_cancelled(&cancelled_report.jobs));
    let live_token = CancelToken::new();
    let reassembled = runtime_pool::assemble_pool_report(
        &pool,
        &cancelled_root,
        1,
        cancelled_report.duration_ms,
        cancelled_report.jobs,
        &live_token,
    );
    assert!(reassembled.cancelled, "{reassembled:?}");
    Ok(())
}

/// Reviewer regression: an explicit request.pinmame_dir must fail closed when
/// it cannot be copied; jobs must not launch with an empty private folder.
#[test]
fn pool_fails_closed_when_explicit_pinmame_dir_cannot_be_copied() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let tables = dir.path().join("tables");
    std::fs::create_dir_all(&tables)?;
    let table = tables.join("Stub.vpx");
    std::fs::write(&table, b"table")?;
    let stub = write_stub(
        dir.path(),
        "launch-marker.cmd",
        concat!(
            "echo launched>\"%VPX_MCP_WORK_DIR%\\launched.txt\"\r\n",
            "exit /b 0"
        ),
    )?;
    let file_source = dir.path().join("pinmame-file");
    std::fs::write(&file_source, b"not a directory")?;
    let missing_source = dir.path().join("missing-pinmame");

    for (index, source) in [missing_source, file_source].into_iter().enumerate() {
        let out_root = dir.path().join(format!("out-{index}"));
        let mut pool = request(vec![job("pinmame-fail", &table, &stub)]);
        pool.pinmame_dir = Some(source.display().to_string());
        validate_request(&pool)?;
        let report = runtime_pool::run(&pool, &out_root, 1)?;
        assert_eq!(report.jobs_failed, 1, "{report:?}");
        let job_report = &report.jobs[0];
        assert_eq!(job_report.status, "invalid", "{job_report:?}");
        assert_eq!(job_report.exit_code, None);
        assert!(
            job_report
                .notes
                .iter()
                .any(|note| note.contains("pinmame_dir") && note.contains("refusing")),
            "{:?}",
            job_report.notes
        );
        let work_dir = PathBuf::from(job_report.work_dir.as_deref().unwrap());
        assert!(
            !work_dir.join("launched.txt").exists(),
            "stub must not launch when the supplied pinmame_dir cannot be copied"
        );
    }
    Ok(())
}

#[test]
fn pool_fails_closed_when_derived_fixture_target_exceeds_limit_after_nv_suffix()
-> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let out_root = dir.path().join("out");
    let table = dir.path().join("Stub.vpx");
    std::fs::write(&table, b"table")?;
    let stub = write_stub(
        dir.path(),
        "fixture-length.cmd",
        concat!(
            "echo launched>\"%VPX_MCP_WORK_DIR%\\launched.txt\"\r\n",
            "exit /b 0"
        ),
    )?;
    let long_snapshot = dir.path().join("a".repeat(126));
    std::fs::write(&long_snapshot, b"snapshot-bytes")?;
    let mut job = job("long-target", &table, &stub);
    job.nvram_fixture = Some(NvramFixture {
        snapshot: long_snapshot.display().to_string(),
        mode: Some("restore".into()),
        rom: None,
        filename: None,
    });
    let pool = request(vec![job]);
    validate_request(&pool)?;
    let report = runtime_pool::run(&pool, &out_root, 1)?;
    assert_eq!(report.jobs_failed, 1, "{report:?}");
    let job_report = &report.jobs[0];
    assert_eq!(job_report.status, "invalid", "{job_report:?}");
    assert!(
        job_report
            .notes
            .iter()
            .any(|note| note.contains("final .nv target is 1-128 characters")),
        "{:?}",
        job_report.notes
    );
    let work_dir = PathBuf::from(job_report.work_dir.as_deref().unwrap());
    assert!(!work_dir.join("launched.txt").exists());
    Ok(())
}
