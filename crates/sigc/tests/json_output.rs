//! Integration tests for the global `--json` flag (`compile`, `run`, `explain`, `diff`, `cache stats`, `fetch`, #80).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn scratch_dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("sigc-json-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn sigc(dir: &Path) -> Command {
    let home = dir.join("home");
    let cache = dir.join("cache");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&cache).unwrap();
    let cfg = dir.join("sigc.toml");
    std::fs::write(
        &cfg,
        format!(
            "[cache]\ndirectory = \"{}\"\n",
            cache.to_string_lossy().replace('\\', "/")
        ),
    )
    .unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sigc"));
    cmd.current_dir(repo_root())
        .arg("--config")
        .arg(&cfg)
        .env("HOME", &home)
        .env("XDG_CACHE_HOME", home.join("cache"));
    cmd
}

fn quickstart_lf(dir: &Path) -> PathBuf {
    let src = std::fs::read_to_string(repo_root().join("examples/quickstart.sig"))
        .expect("read quickstart.sig")
        .replace("\r\n", "\n");
    let path = dir.join("quickstart.sig");
    std::fs::write(&path, src).expect("write LF quickstart.sig");
    path
}

fn parse_stdout_json(out: &Output) -> Value {
    let stdout = String::from_utf8(out.stdout.clone()).expect("stdout must be valid UTF-8");
    assert!(
        !stdout.contains('\x1b'),
        "stdout must never contain ANSI escapes in --json mode: {stdout:?}"
    );
    serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!(
            "stdout must be a single valid JSON document ({e})\nstdout:\n{stdout}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

#[test]
fn compile_json_succeeds_with_check_output_schema() {
    let dir = scratch_dir("compile-ok");
    let sig = quickstart_lf(&dir);
    let out = sigc(&dir)
        .arg("--json")
        .arg("compile")
        .arg(&sig)
        .output()
        .expect("run sigc");
    assert!(
        out.status.success(),
        "stdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let doc = parse_stdout_json(&out);
    assert_eq!(doc["schema"], "sigc.compile/1");
    assert_eq!(doc["ok"], true);
    assert!(doc["nodes"].as_u64().unwrap() > 0);
    assert!(doc["outputs"].as_u64().unwrap() > 0);
    assert_eq!(doc["diagnostics"], serde_json::json!([]));
    assert!(doc["parameters"].is_array());
    assert!(doc["data_sources"].is_array());
    assert!(doc["rendered"].is_null());
}

#[test]
fn compile_json_error_emits_envelope_and_diagnostics() {
    let dir = scratch_dir("compile-err");
    let bad = dir.join("bad.sig");
    std::fs::write(
        &bad,
        "data:\n  prices: load parquet from \"x.parquet\"\nsignal s:\n  emit lag(prices, -1)\n",
    )
    .unwrap();
    let out = sigc(&dir)
        .arg("--json")
        .arg("compile")
        .arg(&bad)
        .output()
        .expect("run sigc");
    assert!(!out.status.success(), "expected non-zero exit");
    let doc = parse_stdout_json(&out);
    assert_eq!(doc["schema"], "sigc.compile/1");
    assert_eq!(doc["ok"], false);
    assert!(doc["error"].as_str().is_some_and(|s| !s.is_empty()));
    let diags = doc["diagnostics"].as_array().expect("diagnostics array");
    assert!(!diags.is_empty(), "expected structured diagnostics: {doc}");
    assert_eq!(diags[0]["severity"], "error");
    assert!(doc["rendered"].as_str().is_some());
}

#[test]
fn compile_json_missing_file_emits_error_envelope() {
    let dir = scratch_dir("compile-missing");
    let out = sigc(&dir)
        .args(["--json", "compile", "does-not-exist.sig"])
        .output()
        .expect("run sigc");
    assert!(!out.status.success(), "expected non-zero exit");
    let doc = parse_stdout_json(&out);
    assert_eq!(doc["schema"], "sigc.compile/1");
    assert_eq!(doc["ok"], false);
    assert!(doc["error"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(doc["diagnostics"].is_array());
}

#[test]
fn run_json_matches_mcp_backtest_output_fields_and_provenance() {
    let dir = scratch_dir("run-ok");
    let sig = quickstart_lf(&dir);
    let out = sigc(&dir)
        .arg("--json")
        .arg("run")
        .arg(&sig)
        .output()
        .expect("run sigc");
    assert!(
        out.status.success(),
        "stdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let doc = parse_stdout_json(&out);
    assert_eq!(doc["schema"], "sigc.run/1");
    assert_eq!(doc["ok"], true);
    assert_eq!(doc["dataset"]["kind"], "declared");
    assert!(doc["periods"].as_u64().unwrap() > 0);
    for key in [
        "total_return",
        "annualized_return",
        "sharpe_ratio",
        "max_drawdown",
        "turnover",
        "sortino_ratio",
        "calmar_ratio",
        "win_rate",
    ] {
        assert!(doc["metrics"].get(key).is_some(), "missing metrics.{key}");
    }
    for key in [
        "trials",
        "trial_sharpe_variance",
        "probabilistic_sharpe_ratio",
        "deflated_sharpe_ratio",
        "haircut_sharpe",
        "haircut_pct",
        "permutation_pvalue",
        "min_track_record_length",
    ] {
        assert!(doc["rigor"].get(key).is_some(), "missing rigor.{key}");
    }
    for key in [
        "periods_per_year",
        "sigc_version",
        "ir_format_version",
        "strategy_hash",
        "params",
        "dataset",
        "data",
        "start_date",
        "end_date",
    ] {
        assert!(
            doc["provenance"].get(key).is_some(),
            "missing provenance.{key}"
        );
    }
    assert_eq!(doc["provenance"]["data"]["method"], "file");
    assert_eq!(doc["weights"], serde_json::json!([]));
    assert!(doc["weights_total_rows"].as_u64().unwrap() > 0);
    assert_eq!(doc["weights_truncated"], true);
    assert!(doc["provenance_hash"]
        .as_str()
        .is_some_and(|s| !s.is_empty()));
    assert!(doc["note"].as_str().is_some_and(|s| !s.is_empty()));
}

#[test]
fn run_json_synthetic_and_output_files_stay_clean() {
    let dir = scratch_dir("run-synth");
    let sig = quickstart_lf(&dir);
    let report_path = dir.join("report.json");
    let out = sigc(&dir)
        .arg("--json")
        .arg("run")
        .arg(&sig)
        .args(["--synthetic", "-o"])
        .arg(&report_path)
        .output()
        .expect("run sigc");
    assert!(
        out.status.success(),
        "stdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let doc = parse_stdout_json(&out);
    assert_eq!(doc["schema"], "sigc.run/1");
    assert_eq!(doc["ok"], true);
    assert_eq!(doc["dataset"]["kind"], "synthetic");
    assert_eq!(doc["provenance"]["dataset"], "synthetic");
    assert_eq!(doc["provenance"]["data"]["method"], "content");
    assert!(
        report_path.exists(),
        "expected -o report.json to be written"
    );
}

#[test]
fn run_json_bad_output_extension_emits_error_envelope() {
    let dir = scratch_dir("run-bad-ext");
    let out = sigc(&dir)
        .args(["--json", "run", "examples/quickstart.sig", "-o", "out.txt"])
        .output()
        .expect("run sigc");
    assert!(!out.status.success(), "expected non-zero exit");
    let doc = parse_stdout_json(&out);
    assert_eq!(doc["schema"], "sigc.run/1");
    assert_eq!(doc["ok"], false);
    assert!(doc["error"].as_str().is_some_and(|s| s.contains("txt")));
    assert!(doc["diagnostics"].is_array());
}

#[test]
fn explain_json_emits_ir_nodes_and_peek() {
    let dir = scratch_dir("explain-ok");
    let sig = quickstart_lf(&dir);
    let out = sigc(&dir)
        .arg("--json")
        .arg("explain")
        .arg(&sig)
        .output()
        .expect("run sigc");
    assert!(
        out.status.success(),
        "stdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let doc = parse_stdout_json(&out);
    assert_eq!(doc["schema"], "sigc.explain/1");
    assert_eq!(doc["ok"], true);
    let nodes = doc["nodes"].as_array().expect("nodes array");
    assert!(!nodes.is_empty());
    assert_eq!(doc["nodes_count"].as_u64().unwrap() as usize, nodes.len());
    assert!(doc["outputs"].as_array().is_some_and(|a| !a.is_empty()));
    let n0 = &nodes[0];
    assert!(n0["id"].is_u64());
    assert!(n0["operator"].is_string());
    assert!(n0["inputs"].is_array());
    assert!(n0["dtype"].is_string());
    assert!(n0["peek"].is_i64());
}

#[test]
fn explain_json_error_emits_envelope_and_diagnostics() {
    let dir = scratch_dir("explain-err");
    let bad = dir.join("bad.sig");
    std::fs::write(
        &bad,
        "data:\n  prices: load parquet from \"x.parquet\"\nsignal s:\n  emit lag(prices, -1)\n",
    )
    .unwrap();
    let out = sigc(&dir)
        .arg("--json")
        .arg("explain")
        .arg(&bad)
        .output()
        .expect("run sigc");
    assert!(!out.status.success(), "expected non-zero exit");
    let doc = parse_stdout_json(&out);
    assert_eq!(doc["schema"], "sigc.explain/1");
    assert_eq!(doc["ok"], false);
    assert!(doc["diagnostics"].as_array().is_some_and(|d| !d.is_empty()));
}

#[test]
fn diff_json_reports_and_invalid_json_error() {
    let dir = scratch_dir("diff-json");
    let a = dir.join("a.json");
    let b = dir.join("b.json");
    std::fs::write(
        &a,
        r#"{"metrics":{"total_return":0.10,"annualized_return":0.12,"sharpe_ratio":1.0,"max_drawdown":0.08,"turnover":0.5}}"#,
    )
    .unwrap();
    std::fs::write(
        &b,
        r#"{"metrics":{"total_return":0.15,"annualized_return":0.18,"sharpe_ratio":1.4,"max_drawdown":0.06,"turnover":0.4}}"#,
    )
    .unwrap();
    let out = sigc(&dir)
        .arg("--json")
        .arg("diff")
        .arg(&a)
        .arg(&b)
        .output()
        .expect("run sigc");
    assert!(
        out.status.success(),
        "stdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let doc = parse_stdout_json(&out);
    assert_eq!(doc["schema"], "sigc.diff/1");
    assert_eq!(doc["ok"], true);
    assert_eq!(doc["mode"], "json_reports");
    let sr = &doc["metrics"]["sharpe_ratio"];
    assert!((sr["a"].as_f64().unwrap() - 1.0).abs() < 1e-9);
    assert!((sr["b"].as_f64().unwrap() - 1.4).abs() < 1e-9);
    assert!((sr["delta"].as_f64().unwrap() - 0.4).abs() < 1e-9);

    let broken = dir.join("broken.json");
    std::fs::write(&broken, "{not json").unwrap();
    let bad_out = sigc(&dir)
        .arg("--json")
        .arg("diff")
        .arg(&a)
        .arg(&broken)
        .output()
        .expect("run sigc");
    assert!(!bad_out.status.success());
    let bad_doc = parse_stdout_json(&bad_out);
    assert_eq!(bad_doc["schema"], "sigc.diff/1");
    assert_eq!(bad_doc["ok"], false);
    assert!(bad_doc["error"]
        .as_str()
        .is_some_and(|s| s.contains("Invalid JSON")));
}

#[test]
fn diff_json_strategies_mode() {
    let dir = scratch_dir("diff-sig");
    let sig = quickstart_lf(&dir);
    let out = sigc(&dir)
        .arg("--json")
        .arg("diff")
        .arg(&sig)
        .arg(&sig)
        .output()
        .expect("run sigc");
    assert!(
        out.status.success(),
        "stdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let doc = parse_stdout_json(&out);
    assert_eq!(doc["schema"], "sigc.diff/1");
    assert_eq!(doc["ok"], true);
    assert_eq!(doc["mode"], "strategies");
    assert!((doc["metrics"]["total_return"]["delta"].as_f64().unwrap()).abs() < 1e-9);
}

#[test]
fn cache_stats_json_reports_location_and_entries() {
    let dir = scratch_dir("cache-stats");
    let out = sigc(&dir)
        .args(["--json", "cache", "stats"])
        .output()
        .expect("run sigc");
    assert!(
        out.status.success(),
        "stdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let doc = parse_stdout_json(&out);
    assert_eq!(doc["schema"], "sigc.cache.stats/1");
    assert_eq!(doc["ok"], true);
    assert!(doc["location"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(doc["entries"].is_u64());
}

#[test]
fn fetch_json_empty_symbols_emits_error_envelope() {
    let dir = scratch_dir("fetch-empty");
    let out = sigc(&dir)
        .args(["--json", "fetch", "--symbols", " , "])
        .output()
        .expect("run sigc");
    assert!(!out.status.success(), "expected non-zero exit");
    let doc = parse_stdout_json(&out);
    assert_eq!(doc["schema"], "sigc.fetch/1");
    assert_eq!(doc["ok"], false);
    assert!(doc["error"]
        .as_str()
        .is_some_and(|s| s.contains("no symbols")));
    assert!(doc["diagnostics"].is_array());
}
