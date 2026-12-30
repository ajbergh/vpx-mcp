//! WF-09 isolated worker-pool tests with stub workers. No display or real
//! Visual Pinball host is required.
#[path = "../src/runtime_pool.rs"]
mod runtime_pool;

use runtime_pool::{CancelToken, Job, NvramFixture, PoolRequest, validate_request};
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
