use httpmock::prelude::*;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct Setup {
    home: PathBuf,
    config: PathBuf,
    server: MockServer,
}

impl Setup {
    fn new() -> Self {
        let home = std::env::temp_dir().join(format!(
            "kite-style-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&home).unwrap();
        let setup = Self {
            config: home.join("config.json"),
            home,
            server: MockServer::start(),
        };
        setup.save_session();
        setup.publish_release("/releases", env!("CARGO_PKG_VERSION"));
        setup
    }

    /// Serves GitHub's `/releases/latest` redirect to `version` under `base`.
    fn publish_release(&self, base: &str, version: &str) -> httpmock::Mock<'_> {
        self.server.mock(|when, then| {
            when.method(GET).path(format!("{base}/latest"));
            then.status(302).header(
                "location",
                format!("https://github.com/zerodha/kite-cli/releases/tag/v{version}"),
            );
        })
    }

    /// Runs with the release lookup pointed at `base` on the mock server.
    fn run_with_releases(&self, base: &str, args: &[&str], json: bool) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kite"));
        self.configure_command(&mut command)
            .env("KITE_RELEASES_URL", self.server.url(base))
            .arg("--config")
            .arg(&self.config);
        if json {
            command.arg("--json");
        }
        command.args(args).output().unwrap()
    }

    fn save_session(&self) {
        fs::write(
            &self.config,
            serde_json::to_vec(&json!({
                "api_root": self.server.base_url(), "ticker_url": "ws://fixture.invalid",
                "api_key": "test-key", "access_token": "test-token", "user_id": "AB1234",
                "app_uuid": "00000000-0000-4000-8000-000000000000"
            }))
            .unwrap(),
        )
        .unwrap();
    }

    fn run(&self, binary: &Path, args: &[&str], json: bool) -> Output {
        let mut command = Command::new(binary);
        self.configure_command(&mut command)
            .arg("--config")
            .arg(&self.config);
        if json {
            command.arg("--json");
        }
        command.args(args).output().unwrap()
    }

    fn configure_command<'a>(&self, command: &'a mut Command) -> &'a mut Command {
        isolated_env(command)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.home)
            .env("XDG_CACHE_HOME", &self.home)
            .env("XDG_DATA_HOME", &self.home)
            .env("XDG_STATE_HOME", &self.home)
            .env("APPDATA", &self.home)
            .env("LOCALAPPDATA", &self.home)
            .env("USERPROFILE", &self.home)
            .env("CARGO_HOME", &self.home)
            .env("RUSTUP_HOME", &self.home)
            .env("MISE_DATA_DIR", &self.home)
            .env("TEMP", &self.home)
            .env("TMP", &self.home)
            .env("NO_COLOR", "")
            .env("KITE_RELEASES_URL", self.server.url("/releases"))
    }

    fn cache_path(&self) -> PathBuf {
        self.home.join("kite").join("instruments.json")
    }

    fn normalized(&self, bytes: &[u8]) -> String {
        let cache = self.cache_path();
        let encoded_cache = serde_json::to_string(&cache).unwrap();
        let encoded_home = serde_json::to_string(&self.home).unwrap();
        String::from_utf8(bytes.to_vec())
            .unwrap()
            .replace(&self.server.base_url(), "http://fixture.invalid")
            .replace(
                encoded_cache.trim_matches('"'),
                "/home/user/kite/instruments.json",
            )
            .replace(cache.to_str().unwrap(), "/home/user/kite/instruments.json")
            .replace(encoded_home.trim_matches('"'), "/home/user")
            .replace(self.home.to_str().unwrap(), "/home/user")
            .replace("/home/user\\\\", "/home/user/")
            .replace("/home/user\\", "/home/user/")
    }
}

fn isolated_env(command: &mut Command) -> &mut Command {
    command.env_clear();
    #[cfg(windows)]
    for name in ["SYSTEMROOT"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
}

impl Drop for Setup {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.home).unwrap();
    }
}

fn fixture(name: &str) -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("mock_responses")
            .join(name),
    )
    .unwrap()
}

fn golden(name: &str, stream: &str) -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("cli-output")
            .join(format!("{name}.{stream}")),
    )
    .unwrap()
    .replace("0.1.0", env!("CARGO_PKG_VERSION"))
}

const PLACE: &[&str] = &[
    "orders",
    "place",
    "--exchange",
    "NSE",
    "--tradingsymbol",
    "INFY",
    "--transaction-type",
    "BUY",
    "--order-type",
    "LIMIT",
    "--quantity",
    "1",
    "--product",
    "CNC",
    "--price",
    "1500",
    "--validity",
    "DAY",
];

#[test]
fn human_fixture_goldens_and_json_bytes() {
    let cases: &[(&str, &[&str], &str, &str)] = &[
        (
            "holdings",
            &["portfolio", "holdings"],
            "/portfolio/holdings",
            "holdings.json",
        ),
        (
            "positions",
            &["portfolio", "positions"],
            "/portfolio/positions",
            "positions.json",
        ),
        ("orders", &["orders", "list"], "/orders", "orders.json"),
        (
            "ltp",
            &["market", "ltp", "NSE:INFY", "NSE:MISSING"],
            "/quote/ltp",
            "ltp.json",
        ),
        (
            "quote",
            &["market", "quote", "NSE:INFY"],
            "/quote",
            "quote.json",
        ),
        (
            "profile",
            &["user", "profile"],
            "/user/profile",
            "profile.json",
        ),
        (
            "margins",
            &["user", "margins"],
            "/user/margins",
            "margins.json",
        ),
        (
            "gtt",
            &["gtt", "list"],
            "/gtt/triggers",
            "gtt_get_orders.json",
        ),
    ];
    for &(name, args, endpoint, file) in cases {
        let setup = Setup::new();
        let body = fixture(file);
        let mock = setup.server.mock(|when, then| {
            when.method(GET)
                .path(endpoint)
                .header("Authorization", "token test-key:test-token");
            then.status(200).body(&body);
        });
        let human = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), args, false);
        assert_eq!(human.status.code(), Some(0), "{name}");
        assert_golden(&setup, name, &human);
        let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), args, true);
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            wire.stdout,
            format!(
                "{}\n",
                serde_json::to_string_pretty(&value["data"]).unwrap()
            )
            .as_bytes(),
            "{name}"
        );
        assert_eq!(wire.stderr, b"", "{name}");
        assert_json_golden(&setup, &format!("json-{name}"), &wire);
        mock.assert_calls(2);
    }
}

#[test]
fn the_mtf_filter_lists_mtf_quantity_and_average_and_keeps_full_json_records() {
    let args = ["portfolio", "holdings", "--mtf"];
    let setup = Setup::new();
    let body = fixture("holdings.json");
    setup.server.mock(|when, then| {
        when.method(GET).path("/portfolio/holdings");
        then.status(200).body(&body);
    });
    let human = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
    assert_eq!(human.status.code(), Some(0));
    assert_golden(&setup, "holdings-mtf", &human);
    let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
    let records: Value = serde_json::from_slice(&wire.stdout).unwrap();
    let all: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(records, json!([all["data"][0]]));

    let setup = Setup::new();
    let mut none = all;
    none["data"].as_array_mut().unwrap().remove(0);
    setup.server.mock(|when, then| {
        when.method(GET).path("/portfolio/holdings");
        then.status(200).json_body(none);
    });
    let empty = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
    assert_eq!(empty.status.code(), Some(0));
    assert_eq!(empty.stdout, b"");
    assert_eq!(empty.stderr, b"No MTF holdings.\n");
}

fn assert_golden(setup: &Setup, name: &str, output: &Output) {
    for (stream, bytes) in [("stdout", &output.stdout), ("stderr", &output.stderr)] {
        let actual = setup.normalized(bytes);
        assert_eq!(actual, golden(name, stream), "{name} {stream}");
        assert!(!actual.contains('\u{1b}'), "{name} {stream}");
    }
}

fn assert_json_golden(setup: &Setup, name: &str, output: &Output) {
    assert_golden(setup, name, output);
    let expected = golden(name, "exit").trim().parse::<i32>().unwrap();
    assert_eq!(output.status.code(), Some(expected), "{name} exit");
}

#[test]
fn write_empty_and_error_streams_have_literal_outputs_and_exit_codes() {
    let setup = Setup::new();
    let dry = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), PLACE, false);
    assert_eq!(dry.status.code(), Some(0));
    assert_golden(&setup, "dry-run", &dry);
    let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), PLACE, true);
    assert_json_golden(&setup, "json-place-dry-run", &wire);
    let mock = setup.server.mock(|when, then| {
        when.method(POST).path("/orders/regular");
        then.status(200).body(fixture("order_response.json"));
    });
    let mut args = PLACE.to_vec();
    args.push("--confirm");
    let live = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
    assert_eq!(live.status.code(), Some(0));
    assert_golden(&setup, "submitted", &live);
    let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
    assert_eq!(wire.stdout, b"{\n  \"order_id\": \"151220000000000\"\n}\n");
    assert_json_golden(&setup, "json-place-submitted", &wire);
    mock.assert_calls(2);

    let setup = Setup::new();
    setup.server.mock(|when, then| {
        when.method(GET).path("/orders");
        then.status(200).body(fixture("orders.json"));
    });
    let empty = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["orders", "list", "--status", "OPEN"],
        false,
    );
    assert_eq!(empty.status.code(), Some(0));
    assert_golden(&setup, "empty", &empty);
    assert_eq!(empty.stdout, b"");

    let setup = Setup::new();
    setup.server.mock(|when, then| {
        when.method(GET).path("/portfolio/holdings");
        then.status(403).json_body(
            json!({"status":"error","error_type":"TokenException","message":"Invalid session"}),
        );
    });
    let args = ["portfolio", "holdings"];
    let expired = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
    assert_eq!(expired.status.code(), Some(1));
    assert_eq!(expired.stdout, b"");
    assert_golden(&setup, "expired", &expired);
    let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
    assert_eq!(wire.stdout, b"{\n  \"error\": {\n    \"message\": \"session expired; run `kite auth login`\",\n    \"type\": \"Error\"\n  },\n  \"ok\": false\n}\n");
    assert_json_golden(&setup, "json-expired", &wire);
}

#[test]
fn a_holding_without_a_close_has_the_day_change_of_its_total() {
    let setup = Setup::new();
    let mut body: Value = serde_json::from_str(&fixture("holdings.json")).unwrap();
    body["data"].as_array_mut().unwrap().truncate(1);
    let row = &mut body["data"][0];
    row["last_price"] = json!(101.0);
    row["close_price"] = json!(0);
    row["day_change"] = json!(1.0);
    row["day_change_percentage"] = json!(0);
    setup.server.mock(|when, then| {
        when.method(GET).path("/portfolio/holdings");
        then.status(200).json_body(body);
    });
    let args = ["portfolio", "holdings"];
    let output = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
    let text = String::from_utf8(output.stdout).unwrap();
    let day_changes: Vec<_> = text
        .lines()
        .filter(|line| line.starts_with("NSE:") || line.starts_with("Total"))
        .map(|line| line.split_whitespace().last().unwrap())
        .collect();
    assert_eq!(day_changes, ["+1.00%", "+1.00%"], "{text}");
}

#[test]
fn autoslice_orders_list_each_slice_and_flag_failed_ones() {
    let failed = fixture("autoslice_response.json");
    let mut placed: Value = serde_json::from_str(&failed).unwrap();
    placed["data"]["children"].as_array_mut().unwrap().remove(2);
    let args = [PLACE, &["--autoslice", "--confirm"]].concat();
    for (name, body) in [
        ("autoslice-failed", failed),
        ("autoslice-placed", placed.to_string()),
    ] {
        let setup = Setup::new();
        let mock = setup.server.mock(|when, then| {
            when.method(POST)
                .path("/orders/regular")
                .form_urlencoded_tuple("autoslice", "true");
            then.status(200).body(&body);
        });
        let human = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
        // A failed slice does not change the exit code.
        assert_eq!(human.status.code(), Some(0), "{name}");
        assert_golden(&setup, name, &human);
        let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
        assert_eq!(wire.status.code(), Some(0), "{name}");
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            wire.stdout,
            format!(
                "{}\n",
                serde_json::to_string_pretty(&value["data"]).unwrap()
            )
            .as_bytes(),
            "{name}"
        );
        assert_eq!(wire.stderr, b"", "{name}");
        mock.assert_calls(2);
    }
}

#[test]
fn autoslice_failure_count_includes_the_first_placed_order() {
    let setup = Setup::new();
    let mut body: Value = serde_json::from_str(&fixture("autoslice_response.json")).unwrap();
    let rejected = body["data"]["children"][2].clone();
    body["data"]["children"] = json!([rejected]);
    let mock = setup.server.mock(|when, then| {
        when.method(POST)
            .path("/orders/regular")
            .form_urlencoded_tuple("autoslice", "true");
        then.status(200).json_body(body);
    });
    let args = [PLACE, &["--autoslice", "--confirm"]].concat();
    let out = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("1 of 2 slices failed"), "{text}");
    assert!(text.contains("  Order ID  1914227164488687616\n"), "{text}");
    assert!(text.contains("  Slice 2   failed:"), "{text}");
    mock.assert_calls(1);
}

#[test]
fn logout_is_immediate_and_preserves_live_json_on_both_outcomes() {
    for (name, status, body) in [
        ("logout", 200, json!({"status":"success","data":true})),
        (
            "logout-failed",
            403,
            json!({"status":"error","error_type":"InputException","message":"revoke failed"}),
        ),
    ] {
        let setup = Setup::new();
        let mock = setup.server.mock(|when, then| {
            when.method(DELETE).path("/session/token");
            then.status(status).json_body(body);
        });
        let human = setup.run(
            Path::new(env!("CARGO_BIN_EXE_kite")),
            &["auth", "logout"],
            false,
        );
        assert_eq!(human.status.code(), Some(0));
        assert_golden(&setup, name, &human);
        let config: Value = serde_json::from_slice(&fs::read(&setup.config).unwrap()).unwrap();
        assert_eq!(config["access_token"], Value::Null);
        assert_eq!(config["user_id"], "AB1234");
        setup.save_session();
        let wire = setup.run(
            Path::new(env!("CARGO_BIN_EXE_kite")),
            &["auth", "logout"],
            true,
        );
        assert_eq!(wire.status.code(), Some(0));
        setup.save_session();
        assert_json_golden(&setup, &format!("json-{name}"), &wire);
        mock.assert_calls(2);
        setup.save_session();
        let confirmed = setup.run(
            Path::new(env!("CARGO_BIN_EXE_kite")),
            &["auth", "logout", "--confirm"],
            false,
        );
        assert_eq!(confirmed.status.code(), human.status.code());
        assert_eq!(confirmed.stdout, human.stdout);
        assert_eq!(confirmed.stderr, human.stderr);
        let cleared: Value = serde_json::from_slice(&fs::read(&setup.config).unwrap()).unwrap();
        assert_eq!(cleared["access_token"], Value::Null);
        mock.assert_calls(3);
        setup.save_session();
        let saved = fs::read(&setup.config).unwrap();
        let rejected = setup.run(
            Path::new(env!("CARGO_BIN_EXE_kite")),
            &["auth", "logout", "--dry-run"],
            false,
        );
        assert_eq!(rejected.status.code(), Some(2));
        assert_eq!(rejected.stdout, b"");
        assert_eq!(fs::read(&setup.config).unwrap(), saved);
        mock.assert_calls(3);
    }
}

#[test]
fn a_logout_that_cannot_revoke_is_retried_by_the_next_one() {
    let setup = Setup::new();
    let binary = Path::new(env!("CARGO_BIN_EXE_kite"));
    let config = || -> Value { serde_json::from_slice(&fs::read(&setup.config).unwrap()).unwrap() };
    let logout = || {
        let output = setup.run(binary, &["auth", "logout"], true);
        assert_eq!(output.status.code(), Some(0));
        let body: Value = serde_json::from_slice(&output.stdout).unwrap();
        (body, String::from_utf8(output.stderr).unwrap())
    };

    let mut down = setup.server.mock(|when, then| {
        when.method(DELETE).path("/session/token");
        then.status(503).json_body(
            json!({"status":"error","error_type":"NetworkException","message":"unavailable"}),
        );
    });
    let (body, stderr) = logout();
    assert_eq!(
        (body["revoked"].clone(), body["revoke_pending"].clone()),
        (json!(false), json!(1))
    );
    assert!(
        stderr.contains("could not revoke 1 session on Kite"),
        "{stderr}"
    );
    assert_eq!(config()["access_token"], Value::Null);
    assert_eq!(config()["revoke_pending"], json!(["test-token"]));
    down.assert_calls(1);
    down.delete();

    let up = setup.server.mock(|when, then| {
        when.method(DELETE)
            .path("/session/token")
            .query_param("access_token", "test-token");
        then.status(200)
            .json_body(json!({"status":"success","data":true}));
    });
    let (body, stderr) = logout();
    assert_eq!(
        (
            body["revoked"].clone(),
            body["earlier_revoked"].clone(),
            body["revoke_pending"].clone()
        ),
        (json!(false), json!(1), json!(0))
    );
    assert_eq!(stderr, "");
    assert_eq!(config().get("revoke_pending"), None);
    up.assert_calls(1);

    let human = setup.run(binary, &["auth", "logout"], false);
    assert_eq!(
        String::from_utf8(human.stdout).unwrap(),
        "✓ Logged out\n  No saved session; nothing to revoke.\n"
    );
    up.assert_calls(1);
}

#[test]
fn a_pending_token_kite_already_ended_is_dropped() {
    let setup = Setup::new();
    let mut saved: Value = {
        setup.save_session();
        serde_json::from_slice(&fs::read(&setup.config).unwrap()).unwrap()
    };
    saved["access_token"] = Value::Null;
    saved["revoke_pending"] = json!(["expired-token"]);
    fs::write(&setup.config, serde_json::to_vec(&saved).unwrap()).unwrap();
    let mock = setup.server.mock(|when, then| {
        when.method(DELETE).path("/session/token");
        then.status(403).json_body(
            json!({"status":"error","error_type":"TokenException","message":"Invalid session"}),
        );
    });
    let output = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["auth", "logout"],
        false,
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "✓ Logged out\n  No saved session.\n  Revoked 1 session on Kite from an earlier logout\n"
    );
    assert_eq!(output.stderr, b"");
    let config: Value = serde_json::from_slice(&fs::read(&setup.config).unwrap()).unwrap();
    assert_eq!(config.get("revoke_pending"), None);
    mock.assert_calls(1);
}

#[test]
fn doctor_and_paths_are_human_and_json_stays_unchanged() {
    let setup = Setup::new();
    let args = ["doctor", "--no-live"];
    let human = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
    assert_eq!(human.status.code(), Some(0));
    assert_golden(&setup, "doctor", &human);
    for (name, args) in [
        ("json-doctor-no-live", &args[..]),
        ("json-config-path", &["config", "path"]),
        ("json-config-show", &["config", "show"]),
    ] {
        let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), args, true);
        assert_json_golden(&setup, name, &wire);
    }
    let path = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["config", "path"],
        false,
    );
    assert_eq!(
        path.stdout,
        format!("{}\n", setup.config.display()).as_bytes()
    );
    assert_eq!(path.stderr, b"");
}

#[test]
fn doctor_names_the_variable_that_sets_the_api_key() {
    let setup = Setup::new();
    let run = |json: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kite"));
        setup.configure_command(&mut command);
        command
            .env("KITE_API_KEY", "another-app")
            .args(["--config", setup.config.to_str().unwrap()])
            .args(json)
            .args(["doctor", "--no-live"])
            .output()
            .unwrap()
    };
    let human = String::from_utf8(run(&[]).stdout).unwrap();
    assert!(
        human.contains("✓ API key    from KITE_API_KEY\n"),
        "{human}"
    );
    let wire: Value = serde_json::from_slice(&run(&["--json"]).stdout).unwrap();
    assert_eq!(wire["auth"]["api_key_source"], "KITE_API_KEY");
}

#[test]
fn doctor_reports_newer_releases_without_failing() {
    let setup = Setup::new();
    setup.server.mock(|when, then| {
        when.method(GET).path("/user/margins");
        then.status(200).body(fixture("margins.json"));
    });
    let newer = setup.publish_release("/newer", "99.0.0");
    let installed = env!("CARGO_PKG_VERSION");
    for (base, expected) in [
        (
            "/newer",
            json!({"checked": true, "installed": installed, "latest": "99.0.0", "update_available": true}),
        ),
        (
            "/releases",
            json!({"checked": true, "installed": installed, "latest": installed, "update_available": false}),
        ),
        (
            "/missing",
            json!({
                "checked": false, "installed": installed,
                "reason": "GitHub releases answered HTTP 404 instead of a redirect"
            }),
        ),
    ] {
        let output = setup.run_with_releases(base, &["doctor"], true);
        assert_eq!(output.status.code(), Some(0), "{base}");
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["ok"], true, "{base}");
        assert_eq!(value["update"], expected, "{base}");
    }
    let human = setup.run_with_releases("/newer", &["doctor"], false);
    assert_eq!(human.status.code(), Some(0));
    let text = String::from_utf8(human.stdout).unwrap();
    assert!(text.contains("– Release    99.0.0 available\n"), "{text}");
    assert!(
        text.ends_with(&format!(
            "All checks passed.\nkite 99.0.0 is available (installed {installed}). Run `kite upgrade`.\n"
        )),
        "{text}"
    );
    let skipped = setup.run_with_releases("/newer", &["doctor", "--no-live"], true);
    let value: Value = serde_json::from_slice(&skipped.stdout).unwrap();
    assert_eq!(
        value["update"],
        json!({"checked": false, "installed": installed, "reason": "skipped"})
    );
    newer.assert_calls(2);
}

#[test]
fn upgrade_check_reports_without_installing() {
    let setup = Setup::new();
    setup.publish_release("/newer", "99.0.0");
    let older = setup.publish_release("/older", "0.0.1");
    let installed = env!("CARGO_PKG_VERSION");

    let wire = setup.run_with_releases("/newer", &["upgrade", "--check"], true);
    assert_eq!(wire.status.code(), Some(0));
    assert_eq!(
        serde_json::from_slice::<Value>(&wire.stdout).unwrap(),
        json!({"installed": installed, "latest": "99.0.0", "update_available": true})
    );
    assert_eq!(wire.stderr, b"");
    let human = setup.run_with_releases("/newer", &["upgrade", "--check"], false);
    assert_eq!(human.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(human.stdout).unwrap(),
        format!("kite 99.0.0 is available (installed {installed}). Run `kite upgrade`.\n")
    );

    for args in [&["upgrade", "--check"][..], &["upgrade"][..]] {
        let current = setup.run_with_releases("/releases", args, false);
        assert_eq!(current.status.code(), Some(0), "{args:?}");
        assert_eq!(
            String::from_utf8(current.stdout).unwrap(),
            format!("kite {installed} is up to date.\n")
        );
        let ahead = setup.run_with_releases("/older", args, false);
        assert_eq!(ahead.status.code(), Some(0), "{args:?}");
        assert_eq!(
            String::from_utf8(ahead.stdout).unwrap(),
            format!("kite {installed} is up to date (latest release 0.0.1).\n")
        );
    }
    older.assert_calls(2);

    let failed = setup.run_with_releases("/missing", &["upgrade", "--check"], true);
    assert_eq!(failed.status.code(), Some(1));
    let value: Value = serde_json::from_slice(&failed.stdout).unwrap();
    assert_eq!(
        value["error"]["message"],
        "GitHub releases answered HTTP 404 instead of a redirect"
    );

    for (args, message) in [
        (
            &["upgrade", "--version", "0.2.x"][..],
            "invalid version \"0.2.x\"; expected MAJOR.MINOR.PATCH",
        ),
        (
            &["upgrade", "--check", "--version", "0.2.1"][..],
            "cannot be used with",
        ),
    ] {
        let rejected = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), args, false);
        assert_eq!(rejected.status.code(), Some(2), "{args:?}");
        let stderr = String::from_utf8(rejected.stderr).unwrap();
        assert!(stderr.contains(message), "{stderr}");
    }
}

#[test]
fn doctor_reports_failed_checks_without_changing_output_format() {
    let setup = Setup::new();
    let mock = setup.server.mock(|when, then| {
        when.method(GET).path("/user/margins");
        then.status(500).json_body(json!({
            "status": "error", "message": "fixture unavailable", "error_type": "GeneralException"
        }));
    });
    for json_mode in [false, true] {
        let output = setup.run(
            Path::new(env!("CARGO_BIN_EXE_kite")),
            &["doctor"],
            json_mode,
        );
        assert_eq!(output.status.code(), Some(1));
        if json_mode {
            let value: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(value["ok"], false);
            assert_eq!(value["api"]["ok"], false);
            assert!(value.get("error").is_none());
            assert_eq!(
                output.stdout,
                format!("{}\n", serde_json::to_string_pretty(&value).unwrap()).as_bytes()
            );
            assert_eq!(output.stderr, b"");
        }
    }
    mock.assert_calls(2);
    fs::write(
        &setup.config,
        json!({
            "api_root": setup.server.base_url(), "api_key": "test-key"
        })
        .to_string(),
    )
    .unwrap();
    let output = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["doctor", "--no-live"],
        true,
    );
    assert_eq!(output.status.code(), Some(1));
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["setup"], json!(["run `kite auth login`"]));
}

#[test]
fn doctor_names_missing_configuration_before_suggesting_login() {
    let setup = Setup::new();
    for (config, expected) in [
        (
            json!({}),
            json!([
                "no API root configured; set KITE_API_ROOT or \"api_root\" in config.json",
                "no API key configured; set KITE_API_KEY or \"api_key\" in config.json"
            ]),
        ),
        (
            json!({"api_root": setup.server.base_url()}),
            json!(["no API key configured; set KITE_API_KEY or \"api_key\" in config.json"]),
        ),
        (
            json!({"api_key": "test-key"}),
            json!(["no API root configured; set KITE_API_ROOT or \"api_root\" in config.json"]),
        ),
    ] {
        fs::write(&setup.config, config.to_string()).unwrap();
        let output = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &["doctor"], true);
        assert_eq!(output.status.code(), Some(1));
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["ok"], false);
        assert_eq!(value["setup"], expected);
        assert_eq!(value["api"]["reason"], "not configured");
    }
}

#[test]
fn help_uses_platform_neutral_config_path() {
    let setup = Setup::new();
    for args in [&["--help"][..], &["config", "--help"][..]] {
        let output = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), args, false);
        assert_eq!(output.status.code(), Some(0));
        let help = String::from_utf8(output.stdout).unwrap();
        assert!(help.contains("kite config path"));
        assert!(!help.contains("~/.config/kite/config.json"));
    }
}

#[test]
fn an_unrepresentable_stream_timeout_reports_an_error() {
    let setup = Setup::new();
    let output = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &[
            "stream",
            "ticks",
            "--token",
            "123",
            "--timeout-seconds",
            &u64::MAX.to_string(),
        ],
        true,
    );
    assert_eq!(output.status.code(), Some(1));
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["error"]["message"], "--timeout-seconds is too large");
}

#[test]
fn unreachable_ticker_fails_instead_of_reporting_zero_ticks() {
    let setup = Setup::new();
    let address = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    fs::write(
        &setup.config,
        json!({
            "api_root": setup.server.base_url(), "api_key": "test-key",
            "access_token": "test-token", "ticker_url": format!("ws://{address}")
        })
        .to_string(),
    )
    .unwrap();
    for json_mode in [false, true] {
        let output = setup.run(
            Path::new(env!("CARGO_BIN_EXE_kite")),
            &[
                "stream",
                "ticks",
                "--token",
                "123",
                "--timeout-seconds",
                "1",
            ],
            json_mode,
        );
        assert_eq!(output.status.code(), Some(1));
        let message = if json_mode {
            let value: Value = serde_json::from_slice(&output.stdout).unwrap();
            value["error"]["message"].as_str().unwrap().to_string()
        } else {
            String::from_utf8(output.stderr).unwrap()
        };
        assert!(message.contains("ticker never connected:"), "{message}");
        assert!(!message.contains("0 ticks in"));
    }
}

const OTHER_CASES: &[(&[&str], &str, &str, &str)] = &[
    (
        &["market", "ohlc", "NSE:INFY"],
        "GET",
        "/quote/ohlc",
        "ohlc.json",
    ),
    (
        &["quotes", "ltp", "NSE:INFY"],
        "GET",
        "/quote/ltp",
        "ltp.json",
    ),
    (
        &["orders", "get", "123"],
        "GET",
        "/orders/123",
        "order_info.json",
    ),
    (&["orders", "trades"], "GET", "/trades", "trades.json"),
    (
        &["orders", "trades", "--order-id", "123"],
        "GET",
        "/orders/123/trades",
        "order_trades.json",
    ),
    (
        &["portfolio", "auctions"],
        "GET",
        "/portfolio/holdings/auctions",
        "auctions_list.json",
    ),
    (
        &["gtt", "get", "123"],
        "GET",
        "/gtt/triggers/123",
        "gtt_get_order.json",
    ),
    (&["mf", "orders"], "GET", "/mf/orders", "mf_orders.json"),
    (
        &["mf", "order", "123"],
        "GET",
        "/mf/orders/123",
        "mf_orders_info.json",
    ),
    (&["mf", "sips"], "GET", "/mf/sips", "mf_sips.json"),
    (
        &["mf", "holdings"],
        "GET",
        "/mf/holdings",
        "mf_holdings.json",
    ),
    (
        &["user", "margins", "--segment", "equity"],
        "GET",
        "/user/margins/equity",
        "margins_equity.json",
    ),
    (
        &["margins", "orders", "--input-json", "[]"],
        "POST",
        "/margins/orders",
        "order_margins.json",
    ),
    (
        &["margins", "basket", "--input-json", "[]"],
        "POST",
        "/margins/basket",
        "basket_margins.json",
    ),
    (
        &["margins", "charges", "--input-json", "[]"],
        "POST",
        "/charges/orders",
        "virtual_contract_note.json",
    ),
    (
        &[
            "historical",
            "candles",
            "--instrument-token",
            "123",
            "--interval",
            "minute",
            "--from",
            "2021-01-01",
            "--to",
            "2021-01-02",
        ],
        "GET",
        "/instruments/historical/123/minute",
        "historical_minute.json",
    ),
];

#[test]
fn other_command_families_preserve_fixture_json_bytes() {
    for &(args, method, endpoint, file) in OTHER_CASES {
        let setup = Setup::new();
        let mut envelope: Value = serde_json::from_str(&fixture(file)).unwrap();
        envelope["status"] = json!("success");
        let body = envelope.to_string();
        setup.server.mock(|when, then| {
            when.method(method).path(endpoint);
            then.status(200).body(&body);
        });
        let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), args, true);
        assert_eq!(
            wire.status.code(),
            Some(0),
            "{args:?}: {}",
            String::from_utf8_lossy(&wire.stderr)
        );
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            wire.stdout,
            format!(
                "{}\n",
                serde_json::to_string_pretty(&value["data"]).unwrap()
            )
            .as_bytes(),
            "{args:?}"
        );
        assert_json_golden(
            &setup,
            &format!("json-{}", file.trim_end_matches(".json")),
            &wire,
        );
        let human = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), args, false);
        assert_eq!(human.status.code(), Some(0), "{args:?}");
        assert!(!human.stdout.starts_with(b"{"), "{args:?}");
        assert!(!human.stdout.contains(&0x1b), "{args:?}");
        let text = String::from_utf8(human.stdout).unwrap();
        let expected: &[&str] = match file {
            "trades.json" => &["AVG", "420.65"],
            "order_trades.json" => &["AVG", "4,852.00"],
            "mf_holdings.json" => &[
                "382.488",
                "1.334",
                "257.057",
                "1,874.10",
                "84.860",
                "2,081.498",
                "276.67",
            ],
            "mf_orders.json" => &["AMOUNT", "1,000.00", "Insufficient balance"],
            "mf_orders_info.json" => &["5,000.00", "10.432"],
            "mf_sips.json" => &["INSTALMENT AMOUNT", "500.00"],
            "auctions_list.json" => &["AUCTION NUMBER", "131.95", "142.50"],
            "order_margins.json" => &[
                "charges.transaction_tax",
                "1.50",
                "charges.gst.total",
                "0.01",
                "pnl.realised",
                "pnl.unrealised",
            ],
            "basket_margins.json" => &[
                "initial.total",
                "96504.98",
                "final.total",
                "34786.73",
                "orders[0].charges.total",
                "26.85",
                "charges.brokerage",
                "40",
            ],
            "virtual_contract_note.json" => &[
                "charges.transaction_tax",
                "0.56",
                "charges.gst.total",
                "0.00",
                "charges.total",
                "0.58",
            ],
            "historical_minute.json" => {
                &["TIME", "OPEN", "HIGH", "LOW", "CLOSE", "VOLUME", "1,704.50"]
            }
            _ => &[],
        };
        for field in expected {
            let present = if matches!(file, "mf_holdings.json" | "mf_orders_info.json") {
                text.split_whitespace().any(|cell| cell == *field)
            } else {
                text.contains(field)
            };
            assert!(present, "{args:?} missing {field}: {text}");
        }
    }
}

#[test]
fn currency_candles_keep_four_decimals() {
    let setup = Setup::new();
    // The low byte of a token is its segment: 3 is CDS, 6 is BCD and 1 is NSE.
    for (token, prices) in [
        ("259", ["83.1225", "83.1275", "83.1200", "83.1250"]),
        ("262", ["83.1225", "83.1275", "83.1200", "83.1250"]),
        ("408065", ["83.12", "83.13", "83.12", "83.13"]),
    ] {
        setup.server.mock(|when, then| {
            when.method(GET)
                .path(format!("/instruments/historical/{token}/minute"));
            then.status(200)
                .json_body(json!({"status": "success", "data": {"candles": [
                    ["2026-12-24T09:15:00+0530", 83.1225, 83.1275, 83.12, 83.125, 1000]
                ]}}));
        });
        let output = setup.run(
            Path::new(env!("CARGO_BIN_EXE_kite")),
            &[
                "historical",
                "candles",
                "--instrument-token",
                token,
                "--interval",
                "minute",
                "--from",
                "2026-12-24",
                "--to",
                "2026-12-24",
            ],
            false,
        );
        assert!(output.status.success(), "{output:?}");
        let text = String::from_utf8(output.stdout).unwrap();
        let row: Vec<_> = text.lines().nth(1).unwrap().split_whitespace().collect();
        assert_eq!(row[1..5], prices, "{token}: {text}");
    }
}

const WRITE_CASES: &[(&[&str], &str, &str, &str)] = &[
    (
        &[
            "orders",
            "modify",
            "--order-id",
            "123",
            "--quantity",
            "2",
            "--confirm",
        ],
        "PUT",
        "/orders/regular/123",
        "order_modify.json",
    ),
    (
        &["orders", "cancel", "--order-id", "123", "--confirm"],
        "DELETE",
        "/orders/regular/123",
        "order_cancel.json",
    ),
    (
        &[
            "gtt",
            "place",
            "--condition-json",
            "{\"trigger_values\":[100]}",
            "--orders-json",
            "[{}]",
            "--confirm",
        ],
        "POST",
        "/gtt/triggers",
        "gtt_place_order.json",
    ),
    (
        &[
            "gtt",
            "modify",
            "--trigger-id",
            "123",
            "--type",
            "single",
            "--condition-json",
            "{\"trigger_values\":[100]}",
            "--orders-json",
            "[{}]",
            "--confirm",
        ],
        "PUT",
        "/gtt/triggers/123",
        "gtt_modify_order.json",
    ),
    (
        &["gtt", "delete", "--trigger-id", "123", "--confirm"],
        "DELETE",
        "/gtt/triggers/123",
        "gtt_delete_order.json",
    ),
    (
        &[
            "portfolio",
            "convert",
            "--exchange",
            "NSE",
            "--tradingsymbol",
            "INFY",
            "--transaction-type",
            "BUY",
            "--position-type",
            "day",
            "--quantity",
            "1",
            "--old-product",
            "MIS",
            "--new-product",
            "CNC",
            "--confirm",
        ],
        "PUT",
        "/portfolio/positions",
        "convert_position.json",
    ),
];

#[test]
fn remaining_write_fixtures_and_raw_requests_keep_json_bytes() {
    for &(args, method, endpoint, file) in WRITE_CASES {
        let setup = Setup::new();
        let body = fixture(file);
        setup.server.mock(|when, then| {
            when.method(method).path(endpoint);
            then.status(200).body(&body);
        });
        let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), args, true);
        assert_eq!(wire.status.code(), Some(0), "{args:?}");
        assert_json_golden(
            &setup,
            &format!("json-{}-live", file.trim_end_matches(".json")),
            &wire,
        );
        let dry = setup.run(
            Path::new(env!("CARGO_BIN_EXE_kite")),
            &args[..args.len() - 1],
            true,
        );
        assert_json_golden(
            &setup,
            &format!("json-{}-dry", file.trim_end_matches(".json")),
            &dry,
        );
    }
    let setup = Setup::new();
    setup.server.mock(|when, then| {
        when.path("/raw");
        then.status(200)
            .header("content-type", "text/plain")
            .body("hello");
    });
    for args in [
        vec!["request", "get", "/raw"],
        vec![
            "request",
            "post",
            "/raw",
            "--form",
            "safe=value",
            "--confirm",
        ],
        vec!["request", "put", "/raw", "--body-json", "{}", "--confirm"],
        vec!["request", "delete", "/raw", "--confirm"],
    ] {
        let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
        assert_eq!(wire.status.code(), Some(0));
        assert_json_golden(&setup, &format!("json-raw-{}", args[1]), &wire);
    }
}

#[test]
fn cached_instrument_commands_keep_json_bytes_and_use_human_tables() {
    let setup = Setup::new();
    let cache_path = setup.cache_path();
    let directory = cache_path.parent().unwrap();
    fs::create_dir_all(directory).unwrap();
    let cache = directory.join("instruments.json");
    let records = json!([{"instrument_token":408_065,"tradingsymbol":"INFY","name":"Infosys","exchange":"NSE","expiry":null,"strike":null,"tick_size":0.05,"lot_size":1,"instrument_type":"EQ","segment":"NSE","freeze_quantity":null}]);
    fs::write(&cache, records.to_string()).unwrap();
    for args in [
        vec!["market", "search", "INFY"],
        vec!["market", "resolve", "NSE:INFY"],
        vec!["market", "instruments", "--limit", "1"],
        vec!["market", "cache", "path"],
    ] {
        let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
        assert_eq!(wire.status.code(), Some(0), "{args:?}");
        let name = if args[1] == "cache" {
            format!("json-market-cache-{}", args[2])
        } else {
            format!("json-market-{}", args[1])
        };
        assert_json_golden(&setup, &name, &wire);
        let human = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
        assert_eq!(human.status.code(), Some(0));
        assert!(!human.stdout.starts_with(b"{"));
        if args == ["market", "cache", "path"] {
            assert_eq!(human.stdout, format!("{}\n", cache.display()).as_bytes());
            assert_eq!(human.stderr, b"");
        }
    }
    let out = setup.home.join("export.json");
    let args = ["market", "instruments", "--out", out.to_str().unwrap()];
    let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
    fs::read(out).unwrap();
    assert_json_golden(&setup, "json-market-export", &wire);
    fs::OpenOptions::new()
        .write(true)
        .open(&cache)
        .unwrap()
        .set_times(
            fs::FileTimes::new().set_modified(
                std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000),
            ),
        )
        .unwrap();
    let args = ["market", "cache", "info"];
    let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
    assert_json_golden(&setup, "json-market-cache-info", &wire);
    let human = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
    assert_eq!(human.status.code(), Some(0));
    assert!(!human.stdout.starts_with(b"{"));
    let args = ["market", "cache", "clear"];
    let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
    assert_json_golden(&setup, "json-market-cache-clear", &wire);
}

#[test]
fn missing_holding_fields_stay_unknown_and_do_not_change_the_calculation() {
    for pointer in [
        "/average_price",
        "/last_price",
        "/close_price",
        "/quantity",
        "/t1_quantity",
        "/collateral_quantity",
        "/mtf/quantity",
    ] {
        let setup = Setup::new();
        let mut body: Value = serde_json::from_str(&fixture("holdings.json")).unwrap();
        let (parent, key) = pointer.rsplit_once('/').unwrap();
        body["data"][0]
            .pointer_mut(parent)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(key);
        setup.server.mock(|when, then| {
            when.method(GET).path("/portfolio/holdings");
            then.status(200).json_body(body);
        });
        let human = setup.run(
            Path::new(env!("CARGO_BIN_EXE_kite")),
            &["portfolio", "holdings"],
            false,
        );
        assert_eq!(human.status.code(), Some(0), "{pointer}");
        let text = String::from_utf8(human.stdout).unwrap();
        let first = text
            .lines()
            .nth(1)
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>();
        assert_eq!(first[0], "NSE:AARON");
        assert_eq!(first[1], "–", "{pointer}");
        assert_eq!(&first[4..7], &["–", "–", "–"], "{pointer}");
        assert!(
            text.contains("Invested ₹12,828.50 · Current ₹12,199.20 · Day's P&L -₹63.20"),
            "{pointer}: {text}"
        );
        assert_eq!(
            human.stderr,
            b"warning: excluded 1 incomplete, discrepant or unpriced holdings from totals\n"
        );
        let wire = setup.run(
            Path::new(env!("CARGO_BIN_EXE_kite")),
            &["portfolio", "holdings"],
            true,
        );
        assert_json_golden(
            &setup,
            &format!("json-holdings-missing{}", pointer.replace('/', "-")),
            &wire,
        );
    }
}

#[test]
fn raw_json_dry_runs_keep_types_structure_and_redaction() {
    let setup = Setup::new();
    let args = [
        "request",
        "post",
        "/raw",
        "--body-json",
        r#"{"a":[1,2],"b":"1, 2","c":null,"d":true,"nested":{"access_token":"sentinel-secret","items":[{"n":3}]}}"#,
    ];
    let human = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
    assert_eq!(human.status.code(), Some(0));
    let text = String::from_utf8(human.stdout).unwrap();
    assert_eq!(
        text,
        "DRY RUN  nothing was sent to Kite\n\nPOST /raw\nbody  {\"a\":[1,2],\"b\":\"1, 2\",\"c\":null,\"d\":true,\"nested\":{\"access_token\":\"<redacted>\",\"items\":[{\"n\":3}]}}\n"
    );
    assert!(!text.contains("sentinel-secret"));
    let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
    assert_json_golden(&setup, "json-raw-json-dry-run", &wire);
}

#[test]
fn a_cover_order_leg_is_changed_and_cancelled_under_its_parent() {
    let setup = Setup::new();
    let binary = Path::new(env!("CARGO_BIN_EXE_kite"));
    let answer = json!({"status": "success", "data": {"order_id": "child"}});
    let modify = setup.server.mock(|when, then| {
        when.method("PUT")
            .path("/orders/co/child")
            .form_urlencoded_tuple("trigger_price", "95")
            .form_urlencoded_tuple("parent_order_id", "parent");
        then.status(200).json_body(answer.clone());
    });
    let cancel = setup.server.mock(|when, then| {
        when.method("DELETE")
            .path("/orders/co/child")
            .query_param("parent_order_id", "parent");
        then.status(200).json_body(answer);
    });
    let leg = ["--variety", "co", "--order-id", "child"];
    let parent = ["--parent-order-id", "parent"];
    let commands: [(&[&str], _); 2] = [
        (&["orders", "modify", "--trigger-price", "95"], &modify),
        (&["orders", "cancel"], &cancel),
    ];
    for (command, sent) in commands {
        let args = [command, &leg, &parent].concat();
        let dry_run = setup.run(binary, &args, true);
        assert!(dry_run.status.success(), "{dry_run:?}");
        let text = String::from_utf8(dry_run.stdout).unwrap();
        assert!(text.contains("parent_order_id"), "{text}");
        assert_eq!(sent.calls(), 0);

        let confirmed = setup.run(binary, &[&args[..], &["--confirm"]].concat(), true);
        assert!(confirmed.status.success(), "{confirmed:?}");
        assert_eq!(sent.calls(), 1);
    }
    let only_parent = [&["orders", "modify"][..], &leg, &parent].concat();
    let refused = setup.run(binary, &only_parent, false);
    assert!(String::from_utf8_lossy(&refused.stderr).contains("nothing to modify"));
}

#[test]
fn a_form_dry_run_shows_every_value_a_confirm_sends() {
    let setup = Setup::new();
    let sent = setup.server.mock(|when, then| {
        when.method(POST)
            .path("/portfolio/holdings/authorise")
            .body("isin=INE002A01018&quantity=5&isin=INE009A01021&quantity=7");
        then.status(200)
            .json_body(json!({"status":"success","data":{}}));
    });
    let mut args = vec!["request", "post", "/portfolio/holdings/authorise"];
    for field in [
        "isin=INE002A01018",
        "quantity=5",
        "isin=INE009A01021",
        "quantity=7",
    ] {
        args.extend(["--form", field]);
    }
    let kite = Path::new(env!("CARGO_BIN_EXE_kite"));
    let human = setup.run(kite, &args, false);
    assert_eq!(
        String::from_utf8(human.stdout).unwrap(),
        "DRY RUN  nothing was sent to Kite\n\nPOST /portfolio/holdings/authorise\nisin      INE002A01018\nquantity  5\nisin      INE009A01021\nquantity  7\n"
    );
    let wire: Value = serde_json::from_slice(&setup.run(kite, &args, true).stdout).unwrap();
    assert_eq!(
        wire["body"],
        json!({"form": [
            ["isin", "INE002A01018"],
            ["quantity", "5"],
            ["isin", "INE009A01021"],
            ["quantity", "7"],
        ]})
    );
    sent.assert_calls(0);

    args.push("--confirm");
    let confirmed = setup.run(kite, &args, false);
    assert_eq!(confirmed.status.code(), Some(0));
    sent.assert_calls(1);
}

#[test]
fn raw_error_envelopes_fail_without_claiming_success() {
    let setup = Setup::new();
    setup.server.mock(|when, then| {
        when.method(POST).path("/raw");
        then.status(200).json_body(json!({"status":"error","error_type":"InputException","message":"business request rejected"}));
    });
    let args = ["request", "post", "/raw", "--body-json", "{}", "--confirm"];
    let human = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
    assert_eq!(human.status.code(), Some(1));
    assert!(
        !String::from_utf8(human.stdout)
            .unwrap()
            .contains("Request submitted")
    );
    assert_eq!(
        human.stderr,
        b"error: business request rejected (InputException, HTTP 200)\n"
    );
    let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
    assert_json_golden(&setup, "json-raw-error", &wire);
}

#[test]
fn external_field_names_cannot_inject_terminal_controls() {
    let setup = Setup::new();
    setup.server.mock(|when, then| {
        when.method(GET).path("/raw");
        then.status(200).json_body(json!({"outer\u{1b}[31m":{"inner\u{9b}31m":"value\u{1b}[0m"}, "rows":[{"key\u{1b}[32m":1}]}));
    });
    let args = ["request", "get", "/raw"];
    let human = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
    assert_eq!(human.status.code(), Some(0));
    let text = String::from_utf8(human.stdout).unwrap();
    assert!(!text.chars().any(|ch| ch.is_control() && ch != '\n'));
    assert!(text.contains("outer [31m.inner 31m"), "{text}");
    assert!(text.contains("rows[0].key [32m"), "{text}");
    let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
    assert_json_golden(&setup, "json-raw-field-names", &wire);

    let dry = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["request", "post", "/raw", "--form", "key\u{1b}[31m=value"],
        false,
    );
    assert!(!dry.stdout.contains(&0x1b));
    assert!(String::from_utf8(dry.stdout).unwrap().contains("key [31m"));
}

#[test]
fn empty_position_groups_only_write_empty_sentences() {
    let setup = Setup::new();
    let mock = setup.server.mock(|when, then| {
        when.method(GET).path("/portfolio/positions");
        then.status(200)
            .json_body(json!({"status":"success","data":{"net":[],"day":[]}}));
    });
    let args = ["portfolio", "positions"];
    let human = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
    assert_eq!(human.status.code(), Some(0));
    assert_eq!(human.stdout, b"");
    assert_eq!(human.stderr, b"No net positions.\nNo day positions.\n");
    let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
    assert_json_golden(&setup, "json-empty-positions", &wire);
    mock.assert_calls(2);
}

#[test]
fn grouped_positions_total_each_group_and_leave_json_alone() {
    let setup = Setup::new();
    let fixture = |name: &str| {
        fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/positions-grouped")
                .join(name),
        )
        .unwrap()
    };
    let body = fixture("positions.json");
    setup.server.mock(|when, then| {
        when.method(GET).path("/portfolio/positions");
        then.status(200).body(&body);
    });
    let kite = Path::new(env!("CARGO_BIN_EXE_kite"));

    // JSON needs no instrument list, so this runs before there is one.
    let plain = setup.run(kite, &["portfolio", "positions"], true);
    let args = ["portfolio", "positions", "--group-by", "underlying"];
    let grouped = setup.run(kite, &args, true);
    assert_eq!(grouped.status.code(), Some(0));
    assert_eq!(grouped.stdout, plain.stdout);
    assert_eq!(grouped.stderr, b"");

    let cache = setup.cache_path();
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    fs::write(&cache, fixture("instruments.json")).unwrap();
    let grouped = setup.run(
        kite,
        &[
            "portfolio",
            "positions",
            "--group-by",
            "underlying",
            "--include-groups",
        ],
        true,
    );
    assert!(grouped.status.success(), "{grouped:?}");
    let mut data: Value = serde_json::from_slice(&grouped.stdout).unwrap();
    let groups = data.as_object_mut().unwrap().remove("groups").unwrap();
    assert_eq!(
        data,
        serde_json::from_slice::<Value>(&plain.stdout).unwrap()
    );
    assert_eq!(groups["net"][2]["label"], "NIFTY 50");
    assert_eq!(groups["net"][2]["pnl"], 9675.0);
    assert_eq!(groups["net"][2]["day_pnl"], 2400.0);
    assert_eq!(groups["net"][2]["indices"].as_array().unwrap().len(), 3);
    for by in ["underlying", "underlying-expiry"] {
        let human = setup.run(kite, &["portfolio", "positions", "--group-by", by], false);
        assert_eq!(human.status.code(), Some(0), "{by}");
        assert_golden(&setup, &format!("positions-by-{by}"), &human);
    }
}

#[test]
fn a_positions_total_that_misses_a_value_is_a_dash() {
    let row = |symbol: &str, pnl: Value, m2m: Value| {
        json!({
            "tradingsymbol": symbol, "exchange": "NSE", "product": "MIS", "instrument_token": 1,
            "quantity": 10, "average_price": 100, "last_price": 101, "pnl": pnl, "m2m": m2m,
        })
    };
    for (pnl, m2m, totals) in [
        (json!(2000), json!(500), ["+3,000.00", "+1,500.00"]),
        (json!(null), json!(500), ["–", "+1,500.00"]),
        (json!(2000), json!(null), ["+3,000.00", "–"]),
        (json!(0), json!(0), ["+1,000.00", "+1,000.00"]),
    ] {
        let setup = Setup::new();
        let body = json!({"status": "success", "data": {
            "net": [row("AAA", json!(1000), json!(1000)), row("BBB", pnl, m2m)],
            "day": [],
        }});
        setup.server.mock(|when, then| {
            when.method(GET).path("/portfolio/positions");
            then.status(200).json_body(body.clone());
        });
        let cache = setup.cache_path();
        fs::create_dir_all(cache.parent().unwrap()).unwrap();
        fs::write(
            &cache,
            json!([{
                "instrument_token": 1, "tradingsymbol": "AAA", "name": "AAA", "exchange": "NSE",
                "tick_size": 0.05, "lot_size": 1, "instrument_type": "EQ", "segment": "NSE",
            }])
            .to_string(),
        )
        .unwrap();
        let result = setup.run(
            Path::new(env!("CARGO_BIN_EXE_kite")),
            &["portfolio", "positions", "--group-by", "underlying"],
            false,
        );
        let text = String::from_utf8(result.stdout).unwrap();
        for row in ["Equity (2)", "Total"] {
            let line = text.lines().find(|line| line.trim_start().starts_with(row));
            let line = line.unwrap_or_else(|| panic!("no {row}: {text}"));
            let figures: Vec<_> = line.split_whitespace().rev().take(2).collect();
            assert_eq!(figures, [totals[1], totals[0]], "{row}: {text}");
        }
    }
}

#[test]
fn conversion_outputs_show_both_products_without_order_defaults() {
    let setup = Setup::new();
    setup.server.mock(|when, then| {
        when.method(PUT).path("/portfolio/positions");
        then.status(200).body(fixture("convert_position.json"));
    });
    let args = WRITE_CASES.last().unwrap().0;
    for args in [args, &args[..args.len() - 1]] {
        let human = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), args, false);
        assert_eq!(human.status.code(), Some(0));
        let text = String::from_utf8(human.stdout).unwrap();
        for field in [
            "old_product",
            "MIS",
            "new_product",
            "CNC",
            "position_type",
            "day",
            "INFY",
        ] {
            assert!(text.contains(field), "{text}");
        }
        assert!(!text.contains("DAY"));
        assert!(!text.contains("order_type"));
        assert!(!text.contains("validity"));
    }
}

#[test]
fn remaining_read_options_and_raw_dry_runs_match_the_baseline() {
    let setup = Setup::new();
    for &(endpoint, file) in &[
        ("/orders", "orders.json"),
        ("/quote", "quote.json"),
        ("/quote/ohlc", "ohlc.json"),
        ("/user/margins", "margins.json"),
        ("/margins/orders", "order_margins.json"),
        ("/margins/basket", "basket_margins.json"),
    ] {
        setup.server.mock(|when, then| {
            when.path(endpoint);
            then.status(200).body(fixture(file));
        });
    }
    setup.server.mock(|when, then| {
        when.path("/user/margins/commodity");
        let margins: Value = serde_json::from_str(&fixture("margins.json")).unwrap();
        then.status(200)
            .json_body(json!({"status":"success", "data":margins["data"]["commodity"]}));
    });
    for (index, args) in [
        vec!["orders", "list", "--status", "OPEN"],
        vec!["orders", "list", "--tradingsymbol", "IOC"],
        vec![
            "orders",
            "list",
            "--status",
            "COMPLETE",
            "--tradingsymbol",
            "IOC",
        ],
        vec!["quotes", "full", "NSE:INFY"],
        vec!["quotes", "ohlc", "NSE:INFY"],
        vec!["user", "margins", "--segment", "commodity"],
        vec!["margins", "orders", "--input-json", "[]", "--compact"],
        vec!["margins", "basket", "--input-json", "[]", "--compact"],
        vec![
            "margins",
            "basket",
            "--input-json",
            "[]",
            "--consider-positions",
        ],
        vec!["doctor"],
        vec!["config", "show", "--reveal"],
        vec![
            "request",
            "post",
            "/raw",
            "--form",
            "safe=value",
            "--dry-run",
        ],
        vec![
            "request",
            "put",
            "/raw",
            "--body-json",
            "[1,true,null]",
            "--dry-run",
        ],
        vec![
            "request",
            "delete",
            "/raw",
            "--query",
            "safe=value",
            "--dry-run",
        ],
    ]
    .into_iter()
    .enumerate()
    {
        let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
        assert_eq!(wire.status.code(), Some(0), "{args:?}");
        assert_json_golden(&setup, &format!("json-read-options-{index:02}"), &wire);
    }
}

const ALERT_UUID: &str = "550e8400-e29b-41d4-a716-446655440000";
const ALERT_CREATE: &[&str] = &[
    "alerts",
    "create",
    "--name",
    "NIFTY 50",
    "--lhs",
    "NSE:NIFTY 50",
    "--operator",
    ">=",
    "--value",
    "27000",
];

fn cache_alert_instruments(setup: &Setup) {
    let cache_path = setup.cache_path();
    let directory = cache_path.parent().unwrap();
    fs::create_dir_all(directory).unwrap();
    let records: Vec<_> = [
        (256_265, "NIFTY 50", "INDICES"),
        (408_065, "INFY", "NSE"),
        (3_693_569, "GOLDBEES", "NSE"),
    ]
    .into_iter()
    .map(|(token, symbol, segment)| {
        json!({
            "instrument_token":token,"tradingsymbol":symbol,"name":symbol,"exchange":"NSE",
            "tick_size":0.05,"lot_size":1,"instrument_type":"EQ","segment":segment
        })
    })
    .collect();
    fs::write(
        directory.join("instruments.json"),
        serde_json::to_vec(&records).unwrap(),
    )
    .unwrap();
}

#[test]
fn alerts_fixture_reads_preserve_json_and_render_tables() {
    for (name, args, endpoint, file) in [
        (
            "alerts-list",
            vec!["alerts", "list"],
            "/alerts".to_string(),
            "alerts_get.json",
        ),
        (
            "alerts-get",
            vec!["alerts", "get", ALERT_UUID],
            format!("/alerts/{ALERT_UUID}"),
            "alerts_get_one.json",
        ),
        (
            "alerts-history",
            vec!["alerts", "history", ALERT_UUID],
            format!("/alerts/{ALERT_UUID}/history"),
            "alerts_history.json",
        ),
    ] {
        let setup = Setup::new();
        let body = fixture(file);
        let mock = setup.server.mock(|when, then| {
            when.method(GET).path(endpoint);
            then.status(200).body(&body);
        });
        let human = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
        assert_eq!(
            human.status.code(),
            Some(0),
            "{}",
            setup.normalized(&human.stderr)
        );
        assert_golden(&setup, name, &human);
        let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
        let expected: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            wire.stdout,
            format!(
                "{}\n",
                serde_json::to_string_pretty(&expected["data"]).unwrap()
            )
            .as_bytes()
        );
        assert_json_golden(&setup, &format!("json-{name}"), &wire);
        mock.assert_calls(2);
    }
}

#[test]
fn alerts_status_filter_is_sent_to_the_server() {
    let setup = Setup::new();
    let mock = setup.server.mock(|when, then| {
        when.method(GET)
            .path("/alerts")
            .query_param("status", "enabled")
            .query_param_count(".*", ".*", 1);
        then.status(200).body(fixture("alerts_get.json"));
    });
    let output = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["alerts", "list", "--status", "enabled"],
        true,
    );
    assert_eq!(output.status.code(), Some(0));
    mock.assert_calls(1);
}

#[test]
fn alerts_writes_show_exact_dry_runs_and_send_exact_forms_only_when_confirmed() {
    for (name, args, method, endpoint, form, response) in [
        (
            "alerts-create",
            ALERT_CREATE.to_vec(),
            POST,
            "/alerts".to_string(),
            json!({"name":"NIFTY 50","type":"simple","lhs_exchange":"INDICES","lhs_tradingsymbol":"NIFTY 50","lhs_attribute":"LastTradedPrice","operator":">=","rhs_type":"constant","rhs_constant":"27000"}),
            "alerts_create.json",
        ),
        (
            "alerts-modify",
            vec!["alerts", "modify", ALERT_UUID, "--value", "28000"],
            PUT,
            format!("/alerts/{ALERT_UUID}"),
            json!({"name":"NIFTY 50","type":"simple","lhs_exchange":"INDICES","lhs_tradingsymbol":"NIFTY 50","lhs_attribute":"LastTradedPrice","operator":">=","rhs_type":"constant","rhs_constant":"28000","status":"enabled"}),
            "alerts_modify.json",
        ),
        (
            "alerts-delete",
            vec!["alerts", "delete", ALERT_UUID, "second-uuid"],
            DELETE,
            "/alerts".to_string(),
            json!({}),
            "alerts_delete.json",
        ),
        (
            "alerts-enable",
            vec!["alerts", "enable", ALERT_UUID],
            PUT,
            format!("/alerts/{ALERT_UUID}"),
            json!({"status":"enabled","type":"simple"}),
            "alerts_modify.json",
        ),
        (
            "alerts-disable",
            vec!["alerts", "disable", ALERT_UUID],
            PUT,
            format!("/alerts/{ALERT_UUID}"),
            json!({"status":"disabled","type":"simple"}),
            "alerts_modify.json",
        ),
    ] {
        let setup = Setup::new();
        cache_alert_instruments(&setup);
        setup.server.mock(|when, then| {
            when.method(GET).path(format!("/alerts/{ALERT_UUID}"));
            then.status(200).body(fixture("alerts_get_one.json"));
        });
        let write = setup.server.mock(|mut when, then| {
            when = when.method(method).path(&endpoint);
            if name == "alerts-delete" {
                when.query_param("uuid", ALERT_UUID)
                    .query_param("uuid", "second-uuid")
                    .query_param_count(".*", ".*", 2)
                    .body("");
            } else {
                let fields = form.as_object().unwrap();
                when = when.form_urlencoded_tuple_count(".*", ".*", fields.len());
                for (key, value) in fields {
                    when = when.form_urlencoded_tuple(key, value.as_str().unwrap());
                }
            }
            then.status(200).body(fixture(response));
        });
        for json in [false, true] {
            let dry = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, json);
            assert_eq!(
                dry.status.code(),
                Some(0),
                "{name}: {}",
                setup.normalized(&dry.stderr)
            );
            if json {
                let value: Value = serde_json::from_slice(&dry.stdout).unwrap();
                assert_eq!(
                    value["body"]
                        .get("form")
                        .cloned()
                        .unwrap_or_else(|| json!({})),
                    form
                );
                assert_eq!(value["dry_run"], true);
                assert_eq!(value["path"], endpoint);
                assert_json_golden(&setup, &format!("json-{name}-dry-run"), &dry);
            } else {
                assert_golden(&setup, &format!("{name}-dry-run"), &dry);
            }
            write.assert_calls(0);
        }
        let confirmed = [args, vec!["--confirm"]].concat();
        let result = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &confirmed, false);
        assert_eq!(
            result.status.code(),
            Some(0),
            "{name}: {}",
            setup.normalized(&result.stderr)
        );
        assert_golden(&setup, &format!("{name}-submitted"), &result);
        write.assert_calls(1);
    }
}

#[test]
fn enabling_an_ato_alert_shows_the_orders_it_arms() {
    let all: Value = serde_json::from_str(&fixture("alerts_get.json")).unwrap();
    let mut ato = all["data"][1].clone();
    let items = ato["basket"]["items"].as_array_mut().unwrap();
    let mut second = items[0].clone();
    second["tradingsymbol"] = json!("SILVERBEES");
    second["params"]["transaction_type"] = json!("SELL");
    items.push(second);
    let ato = &ato;
    let path = format!("/alerts/{ALERT_UUID}");
    let exe = Path::new(env!("CARGO_BIN_EXE_kite"));
    let orders = [
        "NSE:GOLDBEES BUY 10000 CNC LIMIT 72.22 DAY",
        "NSE:SILVERBEES SELL 10000 CNC LIMIT 72.22 DAY",
    ];
    let mut no_basket = ato.clone();
    no_basket.as_object_mut().unwrap().remove("basket");
    let mut no_quantity = ato.clone();
    no_quantity["basket"]["items"][0]["params"]
        .as_object_mut()
        .unwrap()
        .remove("quantity");
    for (alert, complete) in [(ato, true), (&no_basket, false), (&no_quantity, false)] {
        let setup = Setup::new();
        cache_alert_instruments(&setup);
        mock_alert_quote(&setup, 75.0);
        setup.server.mock(|when, then| {
            when.method(GET).path(&path);
            then.status(200)
                .json_body(json!({"status": "success", "data": alert}));
        });
        let write = setup.server.mock(|when, then| {
            when.method(PUT).path(&path);
            then.status(200).body(fixture("alerts_modify.json"));
        });
        let run = |args: &[&str], json| setup.run(exe, &[&["alerts"], args].concat(), json);

        let dry = run(&["enable", ALERT_UUID], false);
        let text = String::from_utf8_lossy(&dry.stdout).into_owned();
        assert_eq!(dry.status.success(), complete, "{text}");
        for order in orders {
            assert_eq!(text.contains(order), complete, "{text}");
        }
        assert_eq!(text.contains("Last price <= 71.8"), complete, "{text}");
        let dry = run(&["enable", ALERT_UUID], true);
        assert_eq!(dry.status.success(), complete);
        if complete {
            let value: Value = serde_json::from_slice(&dry.stdout).unwrap();
            let condition = "NSE:GOLDBEES Last price <= 71.8";
            assert_eq!(
                value["arms"],
                json!({"condition": condition, "orders": orders})
            );
        }
        write.assert_calls(0);

        let confirmed = run(&["enable", ALERT_UUID, "--confirm"], false);
        assert_eq!(confirmed.status.success(), complete);
        write.assert_calls(usize::from(complete));
        // Disabling arms nothing, so it needs no basket.
        assert!(
            run(&["disable", ALERT_UUID, "--confirm"], false)
                .status
                .success()
        );
    }
}

const INFY_ORDER: &str = r#"{"exchange":"NSE","tradingsymbol":"INFY","transaction_type":"BUY","quantity":2,"product":"CNC","order_type":"LIMIT","price":1395.05}"#;

const ATO_CREATE: [&str; 12] = [
    "alerts",
    "create",
    "--name",
    "Buy the dip",
    "--lhs",
    "NSE:INFY",
    "--operator",
    "<=",
    "--value",
    "1400",
    "--order",
    INFY_ORDER,
];

/// Kite's quote for INFY, NIFTY 50 and GOLDBEES at `price`.
fn mock_alert_quote(setup: &Setup, price: f64) -> httpmock::Mock<'_> {
    let quotes: Value = serde_json::from_str(&fixture("quote.json")).unwrap();
    let mut quote = quotes["data"]["NSE:INFY"].clone();
    assert!(quote.is_object());
    quote["last_price"] = json!(price);
    let data = json!({"NSE:INFY": quote, "NSE:NIFTY 50": quote, "NSE:GOLDBEES": quote});
    setup.server.mock(|when, then| {
        when.method(GET).path("/quote");
        then.status(200)
            .json_body(json!({"status": "success", "data": data}));
    })
}

/// The stored alert, as a dry run and a confirmed write read it.
fn mock_stored_alert(setup: &Setup, alert: &Value) {
    setup.server.mock(|when, then| {
        when.method(GET).path(format!("/alerts/{ALERT_UUID}"));
        then.status(200)
            .json_body(json!({"status": "success", "data": alert}));
    });
}

fn stored_ato() -> Value {
    let all: Value = serde_json::from_str(&fixture("alerts_get.json")).unwrap();
    all["data"][1].clone()
}

fn dry_run(setup: &Setup, args: &[&str]) -> Value {
    let dry = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), args, true);
    assert!(dry.status.success(), "{}", setup.normalized(&dry.stderr));
    serde_json::from_slice(&dry.stdout).unwrap()
}

fn form_basket(value: &Value) -> Value {
    serde_json::from_str(value["body"]["form"]["basket"].as_str().unwrap()).unwrap()
}

#[test]
fn an_alert_takes_an_index_by_the_name_kite_lists_it_under() {
    let setup = Setup::new();
    cache_alert_instruments(&setup);
    let named = |index: &'static str| {
        let mut args = ALERT_CREATE.to_vec();
        args[5] = index;
        dry_run(&setup, &args)["body"]["form"].clone()
    };
    let form = named("INDICES:NIFTY 50");
    assert_eq!(form["lhs_exchange"], "INDICES");
    assert_eq!(form["lhs_tradingsymbol"], "NIFTY 50");
    assert_eq!(form, named("NSE:NIFTY 50"));

    // Only an index has that name.
    let mut args = ALERT_CREATE.to_vec();
    args[5] = "INDICES:INFY";
    let stock = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
    assert!(!stock.status.success());
}

#[test]
fn an_alert_with_orders_shows_them_and_is_sent_only_when_it_would_wait() {
    let exe = Path::new(env!("CARGO_BIN_EXE_kite"));
    let order = "NSE:INFY BUY 2 CNC LIMIT 1395.05 DAY";
    // The condition is INFY <= 1400.
    for (price, waits) in [(1500.0, true), (1390.0, false)] {
        let setup = Setup::new();
        cache_alert_instruments(&setup);
        let quote = mock_alert_quote(&setup, price);
        let value = dry_run(&setup, &ATO_CREATE);
        assert_eq!(
            value["arms"],
            json!({"condition": "NSE:INFY Last price <= 1400", "orders": [order]})
        );
        let form = value["body"]["form"].clone();
        assert_eq!(form["type"], "ato");
        assert_eq!(form["status"], "enabled");
        let basket = form_basket(&value);
        assert_eq!(basket["type"], "alert");
        assert_eq!(basket["items"].as_array().unwrap().len(), 1);
        assert_eq!(basket["items"][0]["tradingsymbol"], "INFY");
        assert_eq!(basket["items"][0]["params"]["price"], 1395.05);
        assert_eq!(basket["items"][0]["params"]["quantity"], 2);
        let human = setup.run(exe, &ATO_CREATE, false);
        assert_golden(&setup, "alerts-create-ato-dry-run", &human);
        quote.assert_calls(0);

        let write = setup.server.mock(|mut when, then| {
            when = when.method(POST).path("/alerts");
            for (key, value) in form.as_object().unwrap() {
                when = when.form_urlencoded_tuple(key, value.as_str().unwrap());
            }
            then.status(200).body(fixture("alerts_create.json"));
        });
        let sent = setup.run(exe, &[&ATO_CREATE[..], &["--confirm"]].concat(), false);
        let error = setup.normalized(&sent.stderr);
        assert_eq!(sent.status.success(), waits, "{error}");
        assert_eq!(error.contains("already true"), !waits, "{error}");
        quote.assert_calls(1);
        write.assert_calls(usize::from(waits));
    }
}

#[test]
fn a_saved_alert_with_orders_is_enabled_only_when_it_would_wait() {
    let exe = Path::new(env!("CARGO_BIN_EXE_kite"));
    let args = ["alerts", "enable", ALERT_UUID];
    // The condition is NIFTY 50 <= 27000.
    for (price, waits) in [(27_500.0, true), (27_000.0, false)] {
        let setup = Setup::new();
        cache_alert_instruments(&setup);
        let mut alert = stored_ato();
        alert["status"] = json!("disabled");
        alert["lhs_exchange"] = json!("INDICES");
        alert["lhs_tradingsymbol"] = json!("NIFTY 50");
        alert["rhs_constant"] = json!(27_000);
        assert_eq!(alert["operator"], "<=");
        mock_stored_alert(&setup, &alert);
        let quote = mock_alert_quote(&setup, price);
        let write = setup.server.mock(|when, then| {
            when.method(PUT)
                .path(format!("/alerts/{ALERT_UUID}"))
                .form_urlencoded_tuple("status", "enabled");
            then.status(200).body(fixture("alerts_modify.json"));
        });
        assert!(dry_run(&setup, &args)["arms"]["orders"][0].is_string());
        quote.assert_calls(0);

        let sent = setup.run(exe, &[&args[..], &["--confirm"]].concat(), false);
        let error = setup.normalized(&sent.stderr);
        assert_eq!(sent.status.success(), waits, "{error}");
        assert_eq!(error.contains("already true"), !waits, "{error}");
        quote.assert_calls(1);
        write.assert_calls(usize::from(waits));

        let disable = ["alerts", "disable", ALERT_UUID, "--confirm"];
        setup.run(exe, &disable, false);
        quote.assert_calls(1);
    }
}

/// The condition is INFY against the high of GOLDBEES.
#[test]
fn a_saved_alert_that_compares_two_instruments_can_be_enabled() {
    let exe = Path::new(env!("CARGO_BIN_EXE_kite"));
    for (price, waits) in [(90.0, true), (105.0, false)] {
        let setup = Setup::new();
        cache_alert_instruments(&setup);
        let mut alert = stored_ato();
        for (field, value) in [
            ("status", "disabled"),
            ("lhs_tradingsymbol", "INFY"),
            ("operator", ">="),
            ("rhs_type", "instrument"),
            ("rhs_exchange", "NSE"),
            ("rhs_tradingsymbol", "GOLDBEES"),
            ("rhs_attribute", "HighPrice"),
        ] {
            alert[field] = json!(value);
        }
        mock_stored_alert(&setup, &alert);
        let quotes: Value = serde_json::from_str(&fixture("quote.json")).unwrap();
        let mut infy = quotes["data"]["NSE:INFY"].clone();
        let mut gold = infy.clone();
        infy["last_price"] = json!(price);
        gold["ohlc"]["high"] = json!(105.0);
        let quote = setup.server.mock(|when, then| {
            when.method(GET)
                .path("/quote")
                .query_param("i", "NSE:INFY")
                .query_param("i", "NSE:GOLDBEES");
            then.status(200).json_body(
                json!({"status": "success", "data": {"NSE:INFY": infy, "NSE:GOLDBEES": gold}}),
            );
        });
        let write = setup.server.mock(|when, then| {
            when.method(PUT).path(format!("/alerts/{ALERT_UUID}"));
            then.status(200).body(fixture("alerts_modify.json"));
        });
        let args = ["alerts", "enable", ALERT_UUID];
        assert!(dry_run(&setup, &args)["arms"]["orders"][0].is_string());
        let sent = setup.run(exe, &[&args[..], &["--confirm"]].concat(), false);
        let error = setup.normalized(&sent.stderr);
        assert_eq!(sent.status.success(), waits, "{error}");
        assert_eq!(error.contains("already true"), !waits, "{error}");
        quote.assert_calls(1);
        write.assert_calls(usize::from(waits));
    }
}

#[test]
fn an_alert_with_orders_is_not_sent_when_its_condition_cannot_be_checked() {
    let quote: Value = serde_json::from_str(&fixture("quote.json")).unwrap();
    let mut index = quote["data"]["NSE:INFY"].clone();
    index["ohlc"]["open"] = json!(0);
    index["ohlc"]["close"] = json!(0);
    let quantities = ["volume", "oi", "average_price", "last_quantity"];
    let mut without = index.clone();
    for field in quantities {
        without.as_object_mut().unwrap().remove(field);
        index[field] = json!(0);
    }
    for index in [without, index] {
        assert_index_alerts_are_refused(&index);
    }
}

/// A share that has not traded today has an average price of 0.
#[test]
fn an_alert_on_an_average_price_is_not_sent_before_the_first_trade() {
    let setup = Setup::new();
    cache_alert_instruments(&setup);
    let mut quote: Value = serde_json::from_str(&fixture("quote.json")).unwrap();
    quote["data"]["NSE:INFY"]["average_price"] = json!(0);
    let quote = setup.server.mock(|when, then| {
        when.method(GET).path("/quote");
        then.status(200).json_body(quote);
    });
    let write = setup.server.mock(|when, then| {
        when.method(POST).path("/alerts");
        then.status(200).body(fixture("alerts_create.json"));
    });
    for operator in ["<=", ">="] {
        let mut args = ATO_CREATE.to_vec();
        let at = args.iter().position(|arg| *arg == "--operator").unwrap();
        args[at + 1] = operator;
        args.extend(["--attribute", "AverageTradePrice", "--confirm"]);
        let sent = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
        let error = setup.normalized(&sent.stderr);
        assert!(error.contains("cannot be checked"), "{operator}: {error}");
    }
    quote.assert_calls(2);
    write.assert_calls(0);
}

/// The condition is NIFTY 50 <= 1400 for each attribute, then >= 1400.
fn assert_index_alerts_are_refused(index: &Value) {
    let setup = Setup::new();
    cache_alert_instruments(&setup);
    let quote = setup.server.mock(|when, then| {
        when.method(GET).path("/quote");
        then.status(200)
            .json_body(json!({"status": "success", "data": {"NSE:NIFTY 50": index}}));
    });
    let write = setup.server.mock(|when, then| {
        when.method(POST).path("/alerts");
        then.status(200).body(fixture("alerts_create.json"));
    });
    let attributes = [
        "VolumeTraded",
        "OpenInterest",
        "AverageTradePrice",
        "DayChange",
        "DayChangePercent",
        "IntraDayChange",
        "IntraDayChangePercent",
        "LastTradedQuantity",
    ];
    for attribute in attributes {
        for operator in ["<=", ">="] {
            let mut args = ATO_CREATE.to_vec();
            args[5] = "NSE:NIFTY 50";
            let at = args.iter().position(|arg| *arg == "--operator").unwrap();
            args[at + 1] = operator;
            args.extend(["--attribute", attribute, "--confirm"]);
            let sent = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
            let error = setup.normalized(&sent.stderr);
            assert!(!sent.status.success(), "{attribute} {operator}");
            assert!(
                error.contains("cannot be checked"),
                "{attribute} {operator}: {error}"
            );
        }
    }
    quote.assert_calls(attributes.len() * 2);
    write.assert_calls(0);
}

#[test]
fn a_dry_run_shows_the_price_and_quantity_that_are_sent() {
    let setup = Setup::new();
    cache_alert_instruments(&setup);
    // The instrument list has 0 where there is no freeze quantity.
    let path = setup.cache_path().with_file_name("instruments.json");
    let mut instruments: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for instrument in instruments.as_array_mut().unwrap() {
        instrument["freeze_quantity"] = json!(0);
    }
    fs::write(&path, instruments.to_string()).unwrap();
    let order = INFY_ORDER.replace("1395.05", "1395.0500004");
    let mut args = ATO_CREATE;
    args[11] = &order;
    let value = dry_run(&setup, &args);
    assert_eq!(
        value["arms"]["orders"],
        json!(["NSE:INFY BUY 2 CNC LIMIT 1395.0500004 DAY"])
    );
    let sent = &form_basket(&value)["items"][0]["params"];
    assert_eq!(sent["price"], 1_395.050_000_4);
}

#[test]
fn an_ato_alert_keeps_its_orders_unless_new_ones_replace_them() {
    let gold = "NSE:GOLDBEES BUY 10000 CNC LIMIT 72.22 DAY";
    let infy = "NSE:INFY BUY 2 CNC LIMIT 1395.05 DAY";
    for (status, key) in [("enabled", "arms"), ("disabled", "saves")] {
        let setup = Setup::new();
        cache_alert_instruments(&setup);
        let mut alert = stored_ato();
        alert["status"] = json!(status);
        mock_stored_alert(&setup, &alert);

        let value = dry_run(&setup, &["alerts", "modify", ALERT_UUID, "--value", "70"]);
        let form = &value["body"]["form"];
        assert_eq!(form["type"], "ato");
        assert_eq!(form["status"], status);
        assert_eq!(form["rhs_constant"], "70");
        assert_eq!(form["name"], "buy gold");
        assert!(form.get("basket").is_none(), "{form}");
        assert_eq!(
            value[key],
            json!({"condition": "NSE:GOLDBEES Last price <= 70", "orders": [gold]})
        );
        assert!(value.get("removes").is_none());

        let args = ["alerts", "modify", ALERT_UUID, "--order", INFY_ORDER];
        let value = dry_run(&setup, &args);
        let operations = form_basket(&value)["items"].clone();
        let operations = operations.as_array().unwrap();
        assert_eq!(operations.len(), 2);
        assert_eq!(operations[0]["tradingsymbol"], "INFY");
        assert_eq!(operations[1]["id"], 275_218_517);
        assert_eq!(value[key]["orders"], json!([infy]));
        assert_eq!(value["removes"], json!([gold]));
        let human = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
        let text = String::from_utf8_lossy(&human.stdout).into_owned();
        assert!(text.contains(gold) && text.contains(infy), "{text}");
    }
}

#[test]
fn a_saved_order_without_its_details_is_named_when_it_is_replaced() {
    let setup = Setup::new();
    cache_alert_instruments(&setup);
    let mut alert = stored_ato();
    alert["basket"]["items"][0]["params"] = json!({"transaction_type": "BUY"});
    mock_stored_alert(&setup, &alert);
    let args = ["alerts", "modify", ALERT_UUID, "--order", INFY_ORDER];
    assert_eq!(
        dry_run(&setup, &args)["removes"],
        json!(["NSE:GOLDBEES (Kite sent no full details)"])
    );
}

#[test]
fn orders_turn_a_simple_alert_into_an_ato() {
    let setup = Setup::new();
    cache_alert_instruments(&setup);
    let stored: Value = serde_json::from_str(&fixture("alerts_get_one.json")).unwrap();
    mock_stored_alert(&setup, &stored["data"]);
    // The stored condition is NIFTY 50 >= 27000.
    let quote = mock_alert_quote(&setup, 27_500.0);
    let args = ["alerts", "modify", ALERT_UUID, "--order", INFY_ORDER];
    let value = dry_run(&setup, &args);
    assert_eq!(value["body"]["form"]["type"], "ato");
    assert_eq!(form_basket(&value)["name"], "alerts-basket");
    assert!(value["arms"]["orders"][0].is_string());
    let sent = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &[&args[..], &["--confirm"]].concat(),
        false,
    );
    let error = setup.normalized(&sent.stderr);
    assert!(error.contains("already true"), "{error}");
    quote.assert_calls(1);
}

#[test]
fn alert_orders_that_kite_would_refuse_or_change_are_not_sent() {
    let order = |field: &str, value: Value| {
        let mut order: Value = serde_json::from_str(INFY_ORDER).unwrap();
        order[field] = value;
        order.to_string()
    };
    let setup = Setup::new();
    cache_alert_instruments(&setup);
    let writes = setup.server.mock(|when, then| {
        when.method(POST);
        then.status(200).body(fixture("alerts_create.json"));
    });
    let quote = mock_alert_quote(&setup, 1500.0);
    let refused = |args: &[&str]| {
        let args = [args, &["--confirm"]].concat();
        let output = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
        assert!(!output.status.success(), "{args:?}");
        setup.normalized(&output.stderr)
    };
    for (order, reason) in [
        (order("variety", json!("co")), "unknown field `variety`"),
        (order("tradingsymbol", json!("NIFTY 50")), "not tradable"),
        (order("tradingsymbol", json!("NOPE")), "not found"),
        (order("transaction_type", json!("HOLD")), "BUY or SELL"),
        (order("quantity", json!(0)), "above zero"),
        (order("quantity", json!(1.5)), "invalid type"),
        (order("product", json!("NRML")), "cannot use product NRML"),
        (order("order_type", json!("SL-M")), "order type SL-M"),
        (order("order_type", json!("MARKET")), "takes no price"),
        (order("price", json!(1395.03)), "tick size"),
        (order("trigger_price", json!(1395)), "only an SL order"),
        (order("validity_ttl", json!(5)), "needs validity TTL"),
        (order("validity", json!("TTL")), "TTL must be 1 to 180"),
        ("[]".to_string(), "order 2"),
        (
            INFY_ORDER.replace("\"BUY\"", "\"BUY\",\"transaction_type\":\"SELL\""),
            "duplicate field `transaction_type`",
        ),
    ] {
        let error = refused(&[&ATO_CREATE[..], &["--order", &order]].concat());
        assert!(
            error.contains(reason) && error.contains("order 2"),
            "{reason}: {error}"
        );
    }
    let many = [&ATO_CREATE[..], &["--order", INFY_ORDER].repeat(20)].concat();
    assert!(refused(&many).contains("at most 20 orders"));

    let empty = setup.cache_path().with_file_name("orders.json");
    fs::write(&empty, "[]").unwrap();
    let from_file = [
        &ATO_CREATE[..10],
        &["--orders-file", empty.to_str().unwrap()],
    ]
    .concat();
    assert!(refused(&from_file).contains("at least one order"));

    let mut negative = ATO_CREATE;
    negative[9] = "0";
    assert!(refused(&negative).contains("must be positive"));
    writes.assert_calls(0);
    quote.assert_calls(0);
}

#[test]
fn an_ato_alert_without_its_saved_orders_is_not_modified() {
    let mut no_basket = stored_ato();
    no_basket.as_object_mut().unwrap().remove("basket");
    let mut empty_basket = stored_ato();
    empty_basket["basket"]["items"] = json!([]);
    let mut no_id = stored_ato();
    no_id["basket"]["items"][0]
        .as_object_mut()
        .unwrap()
        .remove("id");
    let mut instrument = stored_ato();
    instrument["rhs_type"] = json!("instrument");
    instrument["rhs_exchange"] = json!("NSE");
    instrument["rhs_tradingsymbol"] = json!("INFY");
    instrument["rhs_attribute"] = json!("LastTradedPrice");
    let mut commodity = stored_ato();
    commodity["lhs_exchange"] = json!("MCX");
    for (alert, reason) in [
        (no_basket, "did not send this alert's orders"),
        (empty_basket, "did not send this alert's orders"),
        (no_id, "without its ID"),
        (instrument, "pass --value"),
        (commodity, "MCX conditions cannot place orders"),
    ] {
        let setup = Setup::new();
        cache_alert_instruments(&setup);
        mock_stored_alert(&setup, &alert);
        for change in [["--name", "New"], ["--order", INFY_ORDER]] {
            let args = [&["alerts", "modify", ALERT_UUID][..], &change].concat();
            let output = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
            assert!(!output.status.success(), "{reason}");
            let error = setup.normalized(&output.stderr);
            assert!(error.contains(reason), "{reason}: {error}");
        }
    }
}

#[test]
fn alerts_instrument_conditions_resolve_both_sides_and_attributes() {
    let setup = Setup::new();
    cache_alert_instruments(&setup);
    let args = [
        "alerts",
        "create",
        "--name",
        "Compare",
        "--lhs",
        "nse:infy",
        "--attribute",
        "HighPrice",
        "--operator",
        ">",
        "--rhs",
        "NSE:NIFTY 50",
        "--rhs-attribute",
        "LowPrice",
    ];
    let expected = json!({"name":"Compare","type":"simple","lhs_exchange":"NSE","lhs_tradingsymbol":"INFY","lhs_attribute":"HighPrice","operator":">","rhs_type":"instrument","rhs_exchange":"INDICES","rhs_tradingsymbol":"NIFTY 50","rhs_attribute":"LowPrice"});
    let mock = setup.server.mock(|mut when, then| {
        when = when
            .method(POST)
            .path("/alerts")
            .form_urlencoded_tuple_count(".*", ".*", 10);
        for (key, value) in expected.as_object().unwrap() {
            when = when.form_urlencoded_tuple(key, value.as_str().unwrap());
        }
        then.status(200).body(fixture("alerts_create.json"));
    });
    let dry = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
    assert_eq!(
        dry.status.code(),
        Some(0),
        "{}",
        setup.normalized(&dry.stderr)
    );
    let value: Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(value["body"]["form"], expected);
    mock.assert_calls(0);
    let mut confirmed = args.to_vec();
    confirmed.push("--confirm");
    let result = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &confirmed, false);
    assert_eq!(
        result.status.code(),
        Some(0),
        "{}",
        setup.normalized(&result.stderr)
    );
    mock.assert_calls(1);
}

#[test]
fn alerts_modify_preserves_disabled_instrument_conditions_and_allows_rhs_changes() {
    let setup = Setup::new();
    cache_alert_instruments(&setup);
    let mut body: Value = serde_json::from_str(&fixture("alerts_get_one.json")).unwrap();
    body["data"]["status"] = json!("disabled");
    body["data"]["rhs_type"] = json!("instrument");
    body["data"]["rhs_exchange"] = json!("NSE");
    body["data"]["rhs_tradingsymbol"] = json!("INFY");
    body["data"]["rhs_attribute"] = json!("HighPrice");
    setup.server.mock(|when, then| {
        when.method(GET).path(format!("/alerts/{ALERT_UUID}"));
        then.status(200).json_body(body);
    });
    for (flags, expected) in [
        (
            vec!["--name", "Renamed"],
            json!({"name":"Renamed","type":"simple","status":"disabled","lhs_exchange":"INDICES","lhs_tradingsymbol":"NIFTY 50","lhs_attribute":"LastTradedPrice","operator":">=","rhs_type":"instrument","rhs_exchange":"NSE","rhs_tradingsymbol":"INFY","rhs_attribute":"HighPrice"}),
        ),
        (
            vec![
                "--lhs",
                "NSE:INFY",
                "--attribute",
                "LowPrice",
                "--operator",
                "<=",
                "--rhs-attribute",
                "ClosePrice",
            ],
            json!({"name":"NIFTY 50","type":"simple","status":"disabled","lhs_exchange":"NSE","lhs_tradingsymbol":"INFY","lhs_attribute":"LowPrice","operator":"<=","rhs_type":"instrument","rhs_exchange":"NSE","rhs_tradingsymbol":"INFY","rhs_attribute":"ClosePrice"}),
        ),
        (
            vec!["--rhs", "NSE:NIFTY 50"],
            json!({"name":"NIFTY 50","type":"simple","status":"disabled","lhs_exchange":"INDICES","lhs_tradingsymbol":"NIFTY 50","lhs_attribute":"LastTradedPrice","operator":">=","rhs_type":"instrument","rhs_exchange":"INDICES","rhs_tradingsymbol":"NIFTY 50","rhs_attribute":"HighPrice"}),
        ),
        (
            vec!["--lhs", "NSE:INFY", "--rhs", "NSE:NIFTY 50"],
            json!({"name":"NIFTY 50","type":"simple","status":"disabled","lhs_exchange":"NSE","lhs_tradingsymbol":"INFY","lhs_attribute":"LastTradedPrice","operator":">=","rhs_type":"instrument","rhs_exchange":"INDICES","rhs_tradingsymbol":"NIFTY 50","rhs_attribute":"HighPrice"}),
        ),
        (
            vec!["--value", "-1.5"],
            json!({"name":"NIFTY 50","type":"simple","status":"disabled","lhs_exchange":"INDICES","lhs_tradingsymbol":"NIFTY 50","lhs_attribute":"LastTradedPrice","operator":">=","rhs_type":"constant","rhs_constant":"-1.5"}),
        ),
    ] {
        let mut args = vec!["alerts", "modify", ALERT_UUID];
        args.extend(flags);
        let dry = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
        assert_eq!(
            dry.status.code(),
            Some(0),
            "{}",
            setup.normalized(&dry.stderr)
        );
        let value: Value = serde_json::from_slice(&dry.stdout).unwrap();
        assert_eq!(value["body"]["form"], expected);
    }
}

#[test]
fn alerts_modify_switching_a_constant_alert_to_an_instrument_defaults_the_rhs_attribute() {
    let setup = Setup::new();
    cache_alert_instruments(&setup);
    // Kite returns empty strings for the instrument fields of a constant alert.
    setup.server.mock(|when, then| {
        when.method(GET).path(format!("/alerts/{ALERT_UUID}"));
        then.status(200).body(fixture("alerts_get_one.json"));
    });
    let expected = json!({"name":"NIFTY 50","type":"simple","status":"enabled","lhs_exchange":"INDICES","lhs_tradingsymbol":"NIFTY 50","lhs_attribute":"LastTradedPrice","operator":">=","rhs_type":"instrument","rhs_exchange":"NSE","rhs_tradingsymbol":"INFY","rhs_attribute":"LastTradedPrice"});
    let mock = setup.server.mock(|mut when, then| {
        when = when
            .method(PUT)
            .path(format!("/alerts/{ALERT_UUID}"))
            .form_urlencoded_tuple_count(".*", ".*", 11);
        for (key, value) in expected.as_object().unwrap() {
            when = when.form_urlencoded_tuple(key, value.as_str().unwrap());
        }
        then.status(200).body(fixture("alerts_modify.json"));
    });
    let args = ["alerts", "modify", ALERT_UUID, "--rhs", "NSE:INFY"];
    let dry = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
    assert_eq!(
        dry.status.code(),
        Some(0),
        "{}",
        setup.normalized(&dry.stderr)
    );
    let value: Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(value["body"]["form"], expected);
    mock.assert_calls(0);
    let confirmed = [&args[..], &["--confirm"]].concat();
    let result = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &confirmed, false);
    assert_eq!(
        result.status.code(),
        Some(0),
        "{}",
        setup.normalized(&result.stderr)
    );
    mock.assert_calls(1);
}

#[test]
fn alerts_modify_treats_an_empty_stored_rhs_attribute_as_missing() {
    let setup = Setup::new();
    cache_alert_instruments(&setup);
    let mut body: Value = serde_json::from_str(&fixture("alerts_get_one.json")).unwrap();
    body["data"]["rhs_type"] = json!("instrument");
    body["data"]["rhs_exchange"] = json!("NSE");
    body["data"]["rhs_tradingsymbol"] = json!("INFY");
    setup.server.mock(|when, then| {
        when.method(GET).path(format!("/alerts/{ALERT_UUID}"));
        then.status(200).json_body(body);
    });
    let rejected = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["alerts", "modify", ALERT_UUID, "--name", "Renamed"],
        true,
    );
    assert_eq!(rejected.status.code(), Some(1));
    let value: Value = serde_json::from_slice(&rejected.stdout).unwrap();
    assert_eq!(
        value["error"]["message"],
        "stored alert has no right-hand attribute"
    );
    let dry = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["alerts", "modify", ALERT_UUID, "--rhs", "NSE:INFY"],
        true,
    );
    assert_eq!(
        dry.status.code(),
        Some(0),
        "{}",
        setup.normalized(&dry.stderr)
    );
    let value: Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(value["body"]["form"]["rhs_attribute"], "LastTradedPrice");
}

#[test]
fn alerts_status_changes_preserve_ato_type() {
    let setup = Setup::new();
    cache_alert_instruments(&setup);
    mock_alert_quote(&setup, 75.0);
    let body: Value = serde_json::from_str(&fixture("alerts_get.json")).unwrap();
    setup.server.mock(|when, then| {
        when.method(GET).path(format!("/alerts/{ALERT_UUID}"));
        then.status(200)
            .json_body(json!({"status":"success","data":body["data"][1]}));
    });
    for (command, status) in [("enable", "enabled"), ("disable", "disabled")] {
        let mock = setup.server.mock(|when, then| {
            when.method(PUT)
                .path(format!("/alerts/{ALERT_UUID}"))
                .form_urlencoded_tuple("type", "ato")
                .form_urlencoded_tuple("status", status)
                .form_urlencoded_tuple_count(".*", ".*", 2);
            then.status(200).body(fixture("alerts_modify.json"));
        });
        let dry = setup.run(
            Path::new(env!("CARGO_BIN_EXE_kite")),
            &["alerts", command, ALERT_UUID],
            true,
        );
        assert_eq!(dry.status.code(), Some(0));
        let value: Value = serde_json::from_slice(&dry.stdout).unwrap();
        assert_eq!(value["body"]["form"], json!({"type":"ato","status":status}));
        mock.assert_calls(0);
        let live = setup.run(
            Path::new(env!("CARGO_BIN_EXE_kite")),
            &["alerts", command, ALERT_UUID, "--confirm"],
            false,
        );
        assert_eq!(live.status.code(), Some(0));
        mock.assert_calls(1);
    }
}

#[test]
fn alerts_invalid_arguments_exit_two_without_requests() {
    let setup = Setup::new();
    let writes = setup.server.mock(|when, then| {
        when.path("/alerts");
        then.status(500);
    });
    for (args, message) in [
        (
            vec![
                "alerts",
                "create",
                "--name",
                "Test",
                "--lhs",
                "NSE:INFY",
                "--operator",
                "!=",
                "--value",
                "1",
            ],
            "invalid value '!='",
        ),
        (
            vec![
                "alerts",
                "create",
                "--name",
                "Test",
                "--lhs",
                "NSE:INFY",
                "--operator",
                ">=",
            ],
            "--value <VALUE>|--rhs <EXCHANGE:SYMBOL>",
        ),
        (
            vec![
                "alerts",
                "create",
                "--name",
                "Test",
                "--lhs",
                "NSE:INFY",
                "--operator",
                ">=",
                "--value",
                "NaN",
            ],
            "alert value must be a finite number",
        ),
        (
            vec![
                "alerts",
                "create",
                "--name",
                "Test",
                "--lhs",
                "NSE:INFY",
                "--operator",
                ">=",
                "--value",
                "1",
                "--rhs",
                "NSE:INFY",
            ],
            "cannot be used with",
        ),
        (vec!["alerts", "delete"], "required arguments"),
        (
            vec!["alerts", "list", "--status", "unknown"],
            "invalid value 'unknown'",
        ),
    ] {
        let invalid = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
        assert_eq!(invalid.status.code(), Some(2), "{args:?}");
        assert_eq!(invalid.stdout, b"");
        assert!(
            setup.normalized(&invalid.stderr).contains(message),
            "{}",
            setup.normalized(&invalid.stderr)
        );
    }
    writes.assert_calls(0);
}

#[test]
fn alerts_empty_results_and_session_errors_use_existing_diagnostics() {
    let setup = Setup::new();
    let mut empty = setup.server.mock(|when, then| {
        when.method(GET).path("/alerts");
        then.status(200)
            .json_body(json!({"status":"success","data":[]}));
    });
    let result = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["alerts", "list"],
        false,
    );
    assert_eq!(result.status.code(), Some(0));
    assert_eq!(result.stdout, b"");
    assert_eq!(result.stderr, b"No alerts.\n");
    empty.delete();
    setup.server.mock(|when, then| {
        when.method(GET).path("/alerts");
        then.status(403).json_body(
            json!({"status":"error","message":"Invalid session","error_type":"TokenException"}),
        );
    });
    let result = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["alerts", "list"],
        false,
    );
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(result.stdout, b"");
    assert_eq!(
        result.stderr,
        b"error: Invalid session (TokenException, HTTP 403)\nhint: run `kite auth login` to sign in again\n"
    );
}

#[test]
fn alerts_explicit_dry_run_overrides_confirmation() {
    let setup = Setup::new();
    cache_alert_instruments(&setup);
    let write = setup.server.mock(|when, then| {
        when.method(POST).path("/alerts");
        then.status(500);
    });
    let args = [ALERT_CREATE, &["--confirm", "--dry-run"]].concat();
    let dry = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
    assert_eq!(dry.status.code(), Some(0));
    assert_golden(&setup, "alerts-create-dry-run", &dry);
    write.assert_calls(0);
}

#[test]
fn rejected_raw_writes_exit_one_in_human_and_json_modes() {
    let setup = Setup::new();
    let mock = setup.server.mock(|when, then| {
        when.path("/orders/regular");
        then.status(200).json_body(json!({
            "status":"error", "error_type":"OrderException", "message":"Insufficient funds"
        }));
    });
    for method in ["post", "put", "delete"] {
        for json_mode in [false, true] {
            let result = setup.run(
                Path::new(env!("CARGO_BIN_EXE_kite")),
                &["request", method, "/orders/regular", "--confirm"],
                json_mode,
            );
            assert_eq!(result.status.code(), Some(1));
            if json_mode {
                let body: Value = serde_json::from_slice(&result.stdout).unwrap();
                assert_eq!(body["ok"], false);
                assert!(
                    body["error"]["message"]
                        .as_str()
                        .unwrap()
                        .contains("Insufficient funds")
                );
            } else {
                assert!(
                    String::from_utf8(result.stderr)
                        .unwrap()
                        .contains("Insufficient funds")
                );
            }
        }
    }
    mock.assert_calls(6);
}

#[test]
fn env_only_profile_reads_do_not_create_config() {
    let setup = Setup::new();
    fs::remove_file(&setup.config).unwrap();
    let mock = setup.server.mock(|when, then| {
        when.method(GET).path("/user/profile");
        then.status(200).body(fixture("profile.json"));
    });
    let mut command = Command::new(env!("CARGO_BIN_EXE_kite"));
    setup.configure_command(&mut command);
    let result = command
        .env("HOME", &setup.home)
        .env("XDG_CONFIG_HOME", &setup.home)
        .env("XDG_CACHE_HOME", &setup.home)
        .env("KITE_API_ROOT", setup.server.base_url())
        .env("KITE_API_KEY", "test-key")
        .env("KITE_ACCESS_TOKEN", "test-token")
        .args([
            "--config",
            setup.config.to_str().unwrap(),
            "--json",
            "user",
            "profile",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    assert!(!setup.config.exists());
    mock.assert_calls(1);
}

#[test]
fn gtt_modify_preserves_stored_type_in_dry_runs_and_live_writes() {
    for trigger_type in ["two-leg", "trailing-two-leg"] {
        let setup = Setup::new();
        let read = setup.server.mock(|when, then| {
            when.method(GET).path("/gtt/triggers/123");
            then.status(200)
                .json_body(json!({"status":"success","data":{"type":trigger_type}}));
        });
        let write = setup.server.mock(|when, then| {
            when.method(PUT)
                .path("/gtt/triggers/123")
                .form_urlencoded_tuple("type", trigger_type);
            then.status(200).body(fixture("gtt_modify_order.json"));
        });
        let condition = if trigger_type.starts_with("trailing-") {
            "{\"trigger_values\":[100,120],\"trailing_points\":[5]}"
        } else {
            "{\"trigger_values\":[100,120]}"
        };
        let args = [
            "gtt",
            "modify",
            "--trigger-id",
            "123",
            "--condition-json",
            condition,
            "--orders-json",
            "[{},{}]",
        ];
        let dry = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
        assert_eq!(
            dry.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&dry.stdout)
        );
        let body: Value = serde_json::from_slice(&dry.stdout).unwrap();
        assert_eq!(body["body"]["form"]["type"], trigger_type);
        write.assert_calls(0);
        let mut confirmed = args.to_vec();
        confirmed.push("--confirm");
        let live = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &confirmed, true);
        assert_eq!(
            live.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&live.stdout)
        );
        read.assert_calls(2);
        write.assert_calls(1);
    }
}

#[test]
fn gtt_place_refuses_a_missing_leg_even_with_confirm() {
    let setup = Setup::new();
    let write = setup.server.mock(|when, then| {
        when.method(POST).path("/gtt/triggers");
        then.status(200).body(fixture("gtt_place_order.json"));
    });
    for confirm in [&[][..], &["--confirm"]] {
        let mut args = vec![
            "gtt",
            "place",
            "--type",
            "two-leg",
            "--condition-json",
            "{\"trigger_values\":[100,120]}",
            "--orders-json",
            "[{}]",
        ];
        args.extend(confirm);
        let result = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
        assert_eq!(result.status.code(), Some(1));
        let body: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(
            body["error"]["message"],
            "a two-leg GTT needs 2 in condition.trigger_values and 2 in orders, got 2 and 1"
        );
    }
    write.assert_calls(0);
}

#[test]
fn json_output_to_a_closed_pipe_exits_successfully() {
    let setup = Setup::new();
    setup.server.mock(|when, then| {
        when.method(GET).path("/user/profile");
        then.status(200)
            .json_body(json!({"status":"success", "data":{"padding":"x".repeat(1_000_000)}}));
    });
    let mut command = Command::new(env!("CARGO_BIN_EXE_kite"));
    setup.configure_command(&mut command);
    let mut child = command
        .env("HOME", &setup.home)
        .args([
            "--config",
            setup.config.to_str().unwrap(),
            "--json",
            "user",
            "profile",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let result = child.wait_with_output().unwrap();
    assert_eq!(result.status.code(), Some(0));
    assert_eq!(result.stderr, b"");
}

#[test]
fn a_dropped_write_reports_unknown_outcome_without_retrying() {
    use std::io::Read;
    for json_mode in [false, true] {
        let setup = Setup::new();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        stream
                            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                            .unwrap();
                        let mut bytes = [0; 8192];
                        let count = stream.read(&mut bytes).unwrap();
                        return Ok(String::from_utf8_lossy(&bytes[..count]).into_owned());
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        if std::time::Instant::now() >= deadline {
                            return Err("timed out waiting for the CLI request".to_owned());
                        }
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(error) => return Err(format!("accepting the CLI request: {error}")),
                }
            }
        });
        let mut config: Value = serde_json::from_slice(&fs::read(&setup.config).unwrap()).unwrap();
        config["api_root"] = json!(format!("http://{address}"));
        fs::write(&setup.config, config.to_string()).unwrap();
        let result = setup.run(
            Path::new(env!("CARGO_BIN_EXE_kite")),
            &["request", "post", "/orders/regular", "--confirm"],
            json_mode,
        );
        assert_eq!(
            result.status.code(),
            Some(1),
            "stdout: {}\nstderr: {}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        let text = if json_mode {
            String::from_utf8_lossy(&result.stdout).into_owned()
        } else {
            String::from_utf8_lossy(&result.stderr).into_owned()
        };
        assert!(text.contains("write outcome is unknown"), "{text}");
        assert!(text.contains("before retrying"), "{text}");
        if json_mode {
            let output: Value = serde_json::from_slice(&result.stdout).unwrap();
            assert_eq!(output["error"]["outcome"], "unknown", "{text}");
        }
        let request = server.join().unwrap().unwrap_or_else(|error| {
            panic!(
                "{error}; CLI stdout: {}; stderr: {}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            )
        });
        assert!(request.starts_with("POST /orders/regular "), "{request}");
    }
}

#[test]
fn authorise_prints_the_cdsl_link_only_for_accounts_that_need_it() {
    const URL: &str =
        "https://kite.zerodha.com/connect/portfolio/authorise/holdings/test-key/request-42";
    let kite = Path::new(env!("CARGO_BIN_EXE_kite"));
    let args = ["portfolio", "authorise"];
    for (poa, sent) in [("consent", 2), ("physical", 0)] {
        let setup = Setup::new();
        let mut profile: Value = serde_json::from_str(&fixture("full_profile.json")).unwrap();
        profile["data"]["meta"]["poa"] = json!(poa);
        setup.server.mock(|when, then| {
            when.method(GET).path("/user/profile/full");
            then.status(200).json_body(profile);
        });
        let authorise = setup.server.mock(|when, then| {
            when.method(POST)
                .path("/portfolio/holdings/authorise")
                .form_urlencoded_tuple("overnight", "true")
                .form_urlencoded_tuple("transfer_type", "");
            then.status(200)
                .json_body(json!({"status": "success", "data": {"request_id": "request-42"}}));
        });
        let human = setup.run(kite, &args, false);
        let machine = setup.run(kite, &args, true);
        let stdout = String::from_utf8(human.stdout).unwrap();
        let stderr = String::from_utf8(human.stderr).unwrap();
        let machine: Value = serde_json::from_slice(&machine.stdout).unwrap();
        if poa == "consent" {
            assert_eq!(human.status.code(), Some(0), "{stderr}");
            assert_eq!(stdout, format!("{URL}\n"));
            assert_eq!(
                stderr,
                "hint: open this link in a browser and enter your CDSL TPIN and OTP there\n"
            );
            assert_eq!(machine, json!({ "url": URL }));
        } else {
            assert_eq!(human.status.code(), Some(1));
            assert_eq!(stdout, "");
            assert_eq!(
                stderr,
                "error: CDSL authorisation is not required for this account\n"
            );
            assert_eq!(machine["ok"], false);
        }
        authorise.assert_calls(sent);
    }
}

#[test]
fn an_unauthorised_sell_says_how_to_authorise_and_json_keeps_kites_message() {
    const MESSAGE: &str = "10 shares need to be authorised at CDSL (your demat depository) to \
        sell. Authorise shares and place a fresh sell order. \
        [Learn more](https://zrd.sh/cdsl-tpin)";
    let setup = Setup::new();
    let mock = setup.server.mock(|when, then| {
        when.method(POST).path("/orders/amo");
        then.status(428).json_body(
            json!({"status": "error", "error_type": "InputException", "message": MESSAGE}),
        );
    });
    let args = "orders place --variety amo --exchange NSE --tradingsymbol INFY \
        --transaction-type SELL --order-type LIMIT --quantity 10 --product CNC --price 1500 \
        --confirm"
        .split_whitespace()
        .collect::<Vec<_>>();
    let result = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(result.stdout, b"");
    assert_eq!(
        String::from_utf8(result.stderr).unwrap(),
        "error: 10 shares need to be authorised at CDSL (your demat depository) to sell. \
         Authorise shares and place a fresh sell order. Learn more: https://zrd.sh/cdsl-tpin \
         (InputException, HTTP 428)\n\
         hint: run `kite portfolio authorise` to authorise them, then place the order again\n"
    );
    let result = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(
        serde_json::from_slice::<Value>(&result.stdout).unwrap(),
        json!({
            "ok": false,
            "error": {
                "message": format!("kite API error InputException (HTTP 428): {MESSAGE}"),
                "type": "InputException",
            },
        })
    );
    mock.assert_calls(2);
}

#[test]
fn a_failed_write_is_unknown_unless_kite_answered_below_500() {
    const UNKNOWN: &str = "the write outcome is unknown; check the account state with \
        `kite orders list`, `kite gtt list`, `kite alerts list`, `kite watchlist list`, or \
        `kite portfolio positions` before retrying";
    let kite = |kind: &str, message: &str| {
        json!({"status": "error", "error_type": kind, "message": message}).to_string()
    };
    // Kite's answer, then the human error line and the JSON `error` it should print.
    let cases = [
        (
            400,
            "application/json",
            kite("InputException", "Invalid `quantity`."),
            "Invalid `quantity`. (InputException, HTTP 400)".to_owned(),
            json!({
                "message": "kite API error InputException (HTTP 400): Invalid `quantity`.",
                "type": "InputException",
            }),
        ),
        (
            429,
            "application/json",
            kite("NetworkException", "Too many requests"),
            "Too many requests (NetworkException, HTTP 429)".to_owned(),
            json!({
                "message": "kite API error NetworkException (HTTP 429): Too many requests",
                "type": "NetworkException",
            }),
        ),
        (
            503,
            "application/json",
            kite("NetworkException", "Couldn't reach the OMS."),
            format!("{UNKNOWN}: Couldn't reach the OMS. (NetworkException, HTTP 503)"),
            json!({
                "message": format!(
                    "{UNKNOWN}: kite API error NetworkException (HTTP 503): Couldn't reach the OMS."
                ),
                "outcome": "unknown",
                "type": "NetworkException",
            }),
        ),
        (
            502,
            "text/html",
            "<html>502 Bad Gateway</html>".to_owned(),
            format!("{UNKNOWN}: HTTP 502 from /orders/regular (not a Kite JSON error response)"),
            json!({
                "message": format!(
                    "{UNKNOWN}: HTTP 502 from /orders/regular (not a Kite JSON error response)"
                ),
                "outcome": "unknown",
                "type": "Error",
            }),
        ),
        (
            200,
            "text/html",
            "<html>ok</html>".to_owned(),
            format!("{UNKNOWN}: could not decode the response from /orders/regular"),
            json!({
                "message": format!("{UNKNOWN}: could not decode the response from /orders/regular"),
                "outcome": "unknown",
                "type": "Error",
            }),
        ),
    ];
    let setup = Setup::new();
    let args = [PLACE, &["--confirm"]].concat();
    for (status, content_type, body, human, error) in cases {
        let mut mock = setup.server.mock(|when, then| {
            when.method(POST).path("/orders/regular");
            then.status(status)
                .header("content-type", content_type)
                .body(&body);
        });
        let result = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
        assert_eq!(result.status.code(), Some(1), "{body}");
        assert_eq!(result.stdout, b"", "{body}");
        assert_eq!(
            String::from_utf8_lossy(&result.stderr),
            format!("error: {human}\n"),
            "{body}"
        );
        let wire = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, true);
        assert_eq!(wire.status.code(), Some(1), "{body}");
        let output: Value = serde_json::from_slice(&wire.stdout).unwrap();
        assert_eq!(output, json!({"ok": false, "error": error}), "{body}");
        mock.assert_calls(2);
        mock.delete();
    }
}

#[test]
fn alerts_modify_without_changes_is_a_usage_error() {
    let setup = Setup::new();
    let result = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["alerts", "modify", ALERT_UUID],
        false,
    );
    assert_eq!(result.status.code(), Some(2));
    assert!(
        String::from_utf8(result.stderr)
            .unwrap()
            .contains("required arguments")
    );
}

#[test]
fn zero_limit_returns_all_instrument_matches() {
    let setup = Setup::new();
    cache_alert_instruments(&setup);
    for command in ["search", "resolve"] {
        let result = setup.run(
            Path::new(env!("CARGO_BIN_EXE_kite")),
            &["market", command, "INFY", "--limit", "0"],
            true,
        );
        assert_eq!(result.status.code(), Some(0));
        let body: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_ne!(body["matches"].as_array().unwrap().len(), 0);
    }
}

#[test]
fn open_order_filter_includes_working_statuses() {
    let setup = Setup::new();
    let statuses = [
        "OPEN",
        "TRIGGER PENDING",
        "MODIFY PENDING",
        "CANCEL PENDING",
        "AMO REQ RECEIVED",
        "COMPLETE",
        "CANCELLED",
    ];
    setup.server.mock(|when, then| {
        when.method(GET).path("/orders");
        then.status(200).json_body(
            json!({"status":"success","data":statuses.map(|status| json!({"status":status}))}),
        );
    });
    let result = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["orders", "list", "--status", "open"],
        true,
    );
    assert_eq!(result.status.code(), Some(0));
    let body: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(body.as_array().unwrap().len(), 5);
    assert!(
        body.as_array()
            .unwrap()
            .iter()
            .all(|row| row["status"] != "COMPLETE" && row["status"] != "CANCELLED")
    );
}

#[test]
fn orders_that_execute_at_market_show_no_limit_price() {
    let setup = Setup::new();
    let order = |id: &str, order_type: &str, price: f64, filled: i64, average: f64| {
        json!({
            "order_id": id, "order_timestamp": "2026-12-24 10:00:00", "status": "OPEN",
            "exchange": "NSE", "tradingsymbol": "INFY", "transaction_type": "SELL",
            "product": "CNC", "order_type": order_type, "quantity": 2, "price": price,
            "trigger_price": 1450.0, "filled_quantity": filled, "average_price": average,
        })
    };
    setup.server.mock(|when, then| {
        when.method(GET).path("/orders");
        then.status(200)
            .json_body(json!({"status": "success", "data": [
                order("1", "MARKET", 0.0, 0, 0.0),
                order("2", "SL-M", 0.0, 0, 0.0),
                order("3", "SL-M", 0.0, 1, 1449.5),
                order("4", "SL", 1440.0, 0, 0.0),
            ]}));
    });
    let output = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["orders", "list"],
        false,
    );
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    let prices: Vec<_> = text
        .lines()
        .skip(1)
        .map(|line| line.split_whitespace().nth(7).unwrap())
        .collect();
    assert_eq!(prices, ["MKT", "MKT", "1,449.50", "1,440.00"], "{text}");
}

#[test]
fn mixed_case_order_flags_send_canonical_values() {
    let setup = Setup::new();
    let result = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &[
            "orders",
            "place",
            "--variety",
            "REGULAR",
            "--exchange",
            "nse",
            "--tradingsymbol",
            "INFY",
            "--product",
            "cnc",
            "--transaction-type",
            "buy",
            "--order-type",
            "limit",
            "--quantity",
            "1",
            "--price",
            "1500",
        ],
        true,
    );
    assert_eq!(result.status.code(), Some(0));
    let body: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(body["path"], "/orders/regular");
    assert_eq!(body["body"]["form"]["exchange"], "NSE");
    assert_eq!(body["body"]["form"]["product"], "CNC");
    assert_eq!(body["body"]["form"]["transaction_type"], "BUY");
    assert_eq!(body["body"]["form"]["order_type"], "LIMIT");
}

#[test]
fn order_summary_preserves_price_trigger_and_omitted_validity() {
    let setup = Setup::new();
    let result = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &[
            "orders",
            "place",
            "--exchange",
            "NSE",
            "--tradingsymbol",
            "INFY",
            "--product",
            "CNC",
            "--transaction-type",
            "BUY",
            "--order-type",
            "SL",
            "--quantity",
            "1",
            "--price",
            "1500.123456789",
            "--trigger-price",
            "1490.987654321",
        ],
        false,
    );
    assert_eq!(result.status.code(), Some(0));
    let text = String::from_utf8(result.stdout).unwrap();
    assert!(
        text.contains("SL @ 1500.123456789 trigger 1490.987654321  CNC"),
        "{text}"
    );
    assert!(!text.contains("DAY"));
}

#[test]
fn mutual_fund_human_pnl_is_computed_and_json_stays_raw() {
    let setup = Setup::new();
    setup.server.mock(|when, then| {
        when.method(GET).path("/mf/holdings");
        then.status(200).json_body(json!({"status":"success","data":[{"fund":"Example","folio":"test","quantity":10,"average_price":80,"last_price":100,"pnl":0}]}));
    });
    let human = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["mf", "holdings"],
        false,
    );
    assert_eq!(human.status.code(), Some(0));
    assert!(String::from_utf8(human.stdout).unwrap().contains("200.00"));
    let raw = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["mf", "holdings"],
        true,
    );
    assert_eq!(raw.status.code(), Some(0));
    let body: Value = serde_json::from_slice(&raw.stdout).unwrap();
    assert_eq!(body[0]["pnl"], 0);
}

#[test]
fn clearing_an_absent_cache_reports_no_deletion() {
    let setup = Setup::new();
    let result = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["market", "cache", "clear"],
        true,
    );
    assert_eq!(result.status.code(), Some(0));
    let value: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(value["cleared"], false);
    assert!(value["path"].as_str().is_some());
}

#[test]
fn resolving_a_symbol_on_a_conflicting_exchange_returns_no_matches() {
    let setup = Setup::new();
    cache_alert_instruments(&setup);
    let result = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["market", "resolve", "NSE:INFY", "--exchange", "BSE"],
        true,
    );
    assert_eq!(result.status.code(), Some(1));
    let value: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(value["matches"], json!([]));
}

#[test]
fn resolve_finds_one_contract_and_the_table_shows_its_freeze_quantity() {
    let setup = Setup::new();
    let directory = setup.cache_path().parent().unwrap().to_path_buf();
    fs::create_dir_all(&directory).unwrap();
    let contract = |token: u32, name: &str, freeze: u32| {
        json!({
            "instrument_token": token, "tradingsymbol": format!("{name}99DECFUT"), "name": name,
            "exchange": "NFO", "expiry": "2099-12-29", "strike": 0, "tick_size": 0.1,
            "lot_size": 65, "instrument_type": "FUT", "segment": "NFO-FUT",
            "freeze_quantity": freeze
        })
    };
    let records = json!([contract(1, "NIFTY", 1801), contract(2, "BANKNIFTY", 0)]);
    fs::write(directory.join("instruments.json"), records.to_string()).unwrap();
    let resolve = |symbol: &str, exact: bool| {
        let mut args = vec!["market", "resolve", symbol];
        args.extend(exact.then_some("--exact"));
        let result = setup.run(Path::new(env!("CARGO_BIN_EXE_kite")), &args, false);
        (
            result.status.code(),
            String::from_utf8(result.stdout).unwrap(),
            String::from_utf8(result.stderr).unwrap(),
        )
    };
    let nifty =
        "NFO   NIFTY99DECFUT  NIFTY      1  FUT   NFO-FUT  2099-12-29    0.00  0.10   65   1,801";
    for exact in [false, true] {
        let (code, table, _) = resolve("NFO:NIFTY99DECFUT", exact);
        assert_eq!(code, Some(0));
        assert_eq!(table.lines().skip(1).collect::<Vec<_>>(), [nifty]);
        let hint =
            "No results.\nhint: give the whole symbol, or find it with `kite market search`\n";
        assert_eq!(
            resolve("NFO:NIFTY99DEC", exact),
            (Some(1), String::new(), hint.to_string())
        );
    }
    let (_, table, _) = resolve("BANKNIFTY99DECFUT", false);
    assert!(table.trim_end().ends_with("65       –"), "{table}");
}

#[test]
fn resolving_no_instrument_fails_with_an_empty_match_list() {
    let setup = Setup::new();
    cache_alert_instruments(&setup);
    let result = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["market", "resolve", "NSE:ABSENT"],
        true,
    );
    assert_eq!(result.status.code(), Some(1));
    let value: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(value["matches"], json!([]));
}

#[test]
fn invalid_order_and_market_arguments_fail_before_a_request() {
    let setup = Setup::new();
    let binary = Path::new(env!("CARGO_BIN_EXE_kite"));
    for extra in [
        vec!["--price", "NaN"],
        vec!["--trigger-price", "inf"],
        vec!["--iceberg-legs", "1"],
        vec!["--iceberg-legs", "51"],
        vec!["--tag", "has space"],
        vec!["--quantity", "0"],
    ] {
        let mut args = PLACE.to_vec();
        // A repeated flag also exits 2, whatever its value.
        if let Some(index) = args.iter().position(|value| *value == extra[0]) {
            args.drain(index..index + 2);
        }
        args.extend(extra);
        let result = setup.run(binary, &args, true);
        assert_eq!(result.status.code(), Some(2), "{args:?}");
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains("invalid value"), "{args:?}: {stderr}");
    }
}

#[test]
fn closing_auction_market_orders_omit_protection_and_other_market_orders_require_it() {
    let setup = Setup::new();
    let binary = Path::new(env!("CARGO_BIN_EXE_kite"));
    let writes = setup.server.mock(|when, then| {
        when.path_prefix("/orders");
        then.status(500);
    });
    for (exchange, kind, extra, allowed) in [
        ("NSE", "MARKET", &[][..], true),
        ("BSE", "MARKET", &[][..], true),
        ("NFO", "MARKET", &[][..], false),
        ("NSE", "SL-M", &["--trigger-price", "1500"][..], false),
        ("NSE", "MARKET", &["--variety", "amo"][..], false),
    ] {
        let mut args = vec![
            "orders",
            "place",
            "--exchange",
            exchange,
            "--tradingsymbol",
            "INFY",
            "--transaction-type",
            "BUY",
            "--order-type",
            kind,
            "--quantity",
            "1",
            "--product",
            "CNC",
            "--market-protection",
            "0",
        ];
        args.extend(extra);
        if allowed {
            let result = setup.run(binary, &args, true);
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let output: Value = serde_json::from_slice(&result.stdout).unwrap();
            let form = output["body"]["form"].as_object().unwrap();
            assert_eq!(form["order_type"], "MARKET");
            assert!(!form.contains_key("market_protection"), "{form:?}");
        } else {
            for confirm in [false, true] {
                let mut args = args.clone();
                if confirm {
                    args.push("--confirm");
                }
                let result = setup.run(binary, &args, false);
                let stderr = String::from_utf8_lossy(&result.stderr);
                assert!(!result.status.success());
                assert!(stderr.contains("closing auction"), "{stderr}");
            }
        }
    }
    writes.assert_calls(0);
}

#[test]
fn order_dry_runs_refuse_flags_that_contradict_each_other() {
    assert_refused(vec![
        (
            vec!["--price", "0"],
            "error: --price must be greater than 0 for LIMIT and SL orders\n",
        ),
        (
            vec![
                "--order-type",
                "SL-M",
                "--trigger-price",
                "0",
                "--market-protection",
                "-1",
            ],
            "error: --trigger-price must be greater than 0 for SL and SL-M orders\n",
        ),
        (
            vec![
                "--exchange",
                "NFO",
                "--tradingsymbol",
                "NIFTY26NOVFUT",
                "--product",
                "NRML",
                "--quantity",
                "300",
                "--disclosed-quantity",
                "75",
            ],
            "error: --disclosed-quantity is not supported on NFO or BFO\n",
        ),
        (
            vec!["--disclosed-quantity", "2"],
            "error: --disclosed-quantity cannot be more than the order quantity\n",
        ),
        (
            vec!["--trigger-price", "1400"],
            "error: --trigger-price applies only to SL, SL-M and cover orders\n",
        ),
        (
            vec!["--market-protection", "10"],
            "error: market protection applies only to MARKET and SL-M orders\n",
        ),
        (
            vec!["--order-type", "MARKET", "--market-protection", "-1"],
            "error: --price applies only to LIMIT and SL orders\n",
        ),
        (
            vec!["--validity-ttl", "5"],
            "error: --validity-ttl requires --validity TTL\n",
        ),
        (
            vec!["--iceberg-legs", "3"],
            "error: --iceberg-legs and --iceberg-quantity require --variety iceberg\n",
        ),
    ]);
}

#[test]
fn orders_that_kite_does_not_offer_are_refused() {
    assert_refused(vec![
        (
            vec!["--quantity", "100", "--disclosed-quantity", "9"],
            "error: --disclosed-quantity must be at least 10% of the order quantity on NSE and BSE\n",
        ),
        (
            vec![
                "--exchange",
                "BFO",
                "--product",
                "NRML",
                "--validity",
                "TTL",
                "--validity-ttl",
                "5",
            ],
            "error: --validity TTL is not supported on BFO\n",
        ),
        (
            vec![
                "--variety",
                "iceberg",
                "--iceberg-legs",
                "2",
                "--iceberg-quantity",
                "500",
                "--quantity",
                "1000",
                "--order-type",
                "MARKET",
                "--market-protection",
                "-1",
            ],
            "error: iceberg orders support LIMIT or SL orders\n",
        ),
        (
            vec![
                "--variety",
                "iceberg",
                "--iceberg-legs",
                "2",
                "--iceberg-quantity",
                "50",
                "--quantity",
                "100",
                "--price",
                "500",
            ],
            "error: Equity Iceberg orders require minimum 1,00,000 value, set order qty. to atleast 200 (current value: 50000.00)\n",
        ),
        (
            vec![
                "--variety",
                "iceberg",
                "--iceberg-legs",
                "3",
                "--iceberg-quantity",
                "1",
                "--quantity",
                "2",
                "--price",
                "120000",
            ],
            "error: --iceberg-legs cannot be more than the order quantity\n",
        ),
        (
            vec![
                "--exchange",
                "MCX",
                "--product",
                "NRML",
                "--variety",
                "iceberg",
                "--iceberg-legs",
                "2",
                "--iceberg-quantity",
                "5",
                "--quantity",
                "10",
            ],
            "error: iceberg orders are not available on MCX\n",
        ),
    ]);
}

/// Neither a dry run nor `--confirm` may prepare the default order with these flags.
fn assert_refused(cases: Vec<(Vec<&str>, &str)>) {
    let setup = Setup::new();
    let binary = Path::new(env!("CARGO_BIN_EXE_kite"));
    let writes = setup.server.mock(|when, then| {
        when.path_prefix("/orders");
        then.status(500);
    });
    for (extra, message) in cases {
        for confirm in [false, true] {
            let mut args = PLACE.to_vec();
            for flag in extra.iter().filter(|value| value.starts_with("--")) {
                if let Some(index) = args.iter().position(|value| value == flag) {
                    args.drain(index..index + 2);
                }
            }
            args.extend(&extra);
            if confirm {
                args.push("--confirm");
            }
            let result = setup.run(binary, &args, false);
            assert_eq!(result.status.code(), Some(1), "{args:?}");
            assert_eq!(result.stdout, b"", "{args:?}");
            assert_eq!(
                String::from_utf8(result.stderr).unwrap(),
                message,
                "{args:?}"
            );
        }
    }
    writes.assert_calls(0);
}

#[test]
fn an_iceberg_order_without_a_leg_quantity_splits_like_kite_web() {
    let setup = Setup::new();
    let binary = Path::new(env!("CARGO_BIN_EXE_kite"));
    let cache = setup.cache_path();
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    let records =
        [("NSE", "INFY", 1), ("NFO", "NIFTY26NOVFUT", 75)].map(|(exchange, symbol, lot)| {
            json!({
                "instrument_token":1,"tradingsymbol":symbol,"name":symbol,"exchange":exchange,
                "tick_size":0.05,"lot_size":lot,"instrument_type":"EQ","segment":exchange
            })
        });
    fs::write(&cache, serde_json::to_vec(&records).unwrap()).unwrap();
    let writes = setup.server.mock(|when, then| {
        when.path_prefix("/orders");
        then.status(500);
    });
    let iceberg = |exchange: &str, symbol: &str, quantity: &str, legs: &str| {
        let mut args: Vec<&str> = PLACE.to_vec();
        for (flag, value) in [
            ("--exchange", exchange),
            ("--tradingsymbol", symbol),
            ("--quantity", quantity),
        ] {
            let index = args.iter().position(|arg| *arg == flag).unwrap();
            args[index + 1] = value;
        }
        args.extend(["--variety", "iceberg", "--iceberg-legs", legs]);
        setup.run(binary, &args, true)
    };
    for (exchange, symbol, quantity, legs, per_leg) in [
        ("NSE", "INFY", "101", "4", "26"),
        ("NFO", "NIFTY26NOVFUT", "750", "4", "225"),
    ] {
        let result = iceberg(exchange, symbol, quantity, legs);
        assert_eq!(result.status.code(), Some(0), "{symbol}");
        let body: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(
            body["body"]["form"]["iceberg_quantity"], per_leg,
            "{symbol}: {body}"
        );
    }
    let missing = iceberg("NSE", "NOSUCH", "100", "4");
    assert_eq!(missing.status.code(), Some(1));
    assert!(
        String::from_utf8(missing.stdout)
            .unwrap()
            .contains("instrument not found: NSE:NOSUCH; pass --iceberg-quantity")
    );
    writes.assert_calls(0);
}

#[test]
fn portfolio_summary_uses_equity_and_working_orders() {
    let setup = Setup::new();
    let mut h =
        serde_json::from_str::<Value>(&fixture("holdings.json")).unwrap()["data"][0].clone();
    h["mtf"] = Value::Null;
    h["last_price"] = json!(170);
    h["close_price"] = json!(175);
    h["t1_quantity"] = json!(1);
    for (path, data) in [
        ("/portfolio/holdings", json!([h, {}])),
        (
            "/portfolio/positions",
            json!({"net":[{"quantity":0},{"quantity":-5}],"day":[{"quantity":5}]}),
        ),
        (
            "/orders",
            json!([{"status":"TRIGGER PENDING"},{"status":"COMPLETE"},{"status":"CANCEL PENDING"}]),
        ),
        (
            "/user/margins",
            json!({"equity":{"net":22,"available":{"live_balance":10}}}),
        ),
    ] {
        setup.server.mock(|when, then| {
            when.method(GET).path(path);
            then.status(200)
                .json_body(json!({"status":"success","data":data}));
        });
    }
    let kite = Path::new(env!("CARGO_BIN_EXE_kite"));
    let args = ["portfolio", "summary"];
    let out = setup.run(kite, &args, true);
    assert!(out.status.success(), "{out:?}");
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["open_positions"], 1);
    assert_eq!(v["pending_orders"], 2);
    assert_eq!(v["available_equity_margin"], 10.0);
    assert_eq!(v["holdings"]["unrealised_pnl"], 18.0);
    assert_eq!(v["holdings"]["losers"][0]["day_pnl"], -10.0);
    assert_eq!(v["holdings"]["excluded"], 1);
    let human = setup.run(kite, &args, false);
    assert!(String::from_utf8_lossy(&human.stdout).contains("AARON"));
}

#[test]
fn option_chain_selects_atm_and_checks_expiry() {
    let setup = Setup::new();
    let kite = Path::new(env!("CARGO_BIN_EXE_kite"));
    let cache = setup.cache_path();
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    let leg = |token, kind: &str, strike| json!({"instrument_token":token,"tradingsymbol":format!("NIFTY{strike}{kind}"),"name":"NIFTY","exchange":"NFO","segment":"NFO-OPT","instrument_type":kind,"strike":strike,"expiry_date":"2099-01-01","lot_size":50,"tick_size":0.05});
    fs::write(
        cache,
        json!([leg(1, "CE", 100), leg(2, "PE", 100), leg(3, "CE", 110)]).to_string(),
    )
    .unwrap();
    let quotes = setup.server.mock(|when,then|{
        when.method(GET).path("/quote").query_param("i","NSE:NIFTY 50").query_param("i","NFO:NIFTY100CE").query_param("i","NFO:NIFTY100PE");
        then.status(200).json_body(json!({"status":"success","data":{"NSE:NIFTY 50":{"last_price":102},"NFO:NIFTY100CE":{"oi":20,"last_price":5,"volume":123,"depth":{"buy":[{"price":4}],"sell":[{"price":6}]}},"NFO:NIFTY100PE":{"oi":30,"last_price":3}}}));
    });
    let bad = setup.run(
        kite,
        &["options", "chain", "NIFTY", "--expiry", "2099-02-01"],
        true,
    );
    assert!(!bad.status.success());
    quotes.assert_calls(0);
    let out = setup.run(kite, &["options", "chain", "nifty", "--strikes", "0"], true);
    assert!(out.status.success(), "{out:?}");
    quotes.assert_calls(1);
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["rows"].as_array().unwrap().len(), 1);
    assert_eq!(v["window_pcr"], 1.5);
    assert_eq!(v["rows"][0]["atm"], true);
    assert_eq!(v["rows"][0]["call"]["spread"], 2.0);
    assert!(v["rows"][0]["call"]["oi_change"].is_null());
    let wider = setup.run(kite, &["options", "chain", "NIFTY"], true);
    let v: Value = serde_json::from_slice(&wider.stdout).unwrap();
    assert!(v["window_pcr"].is_null());
    assert!(v["rows"][1]["put"].is_null());
    let human = setup.run(kite, &["options", "chain", "NIFTY"], false);
    assert!(
        String::from_utf8_lossy(&human.stdout).contains("* 100"),
        "{human:?}"
    );
}

#[test]
fn a_strike_with_one_contract_still_counts_in_the_pcr() {
    let setup = Setup::new();
    let kite = Path::new(env!("CARGO_BIN_EXE_kite"));
    let cache = setup.cache_path();
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    let leg = |token, kind: &str, strike| {
        json!({
            "instrument_token": token, "tradingsymbol": format!("NIFTY{strike}{kind}"),
            "name": "NIFTY", "exchange": "NFO", "segment": "NFO-OPT",
            "instrument_type": kind, "strike": strike, "expiry_date": "2099-01-01",
            "lot_size": 50, "tick_size": 0.05
        })
    };
    let calls_only = json!([leg(1, "CE", 100), leg(3, "CE", 110)]).to_string();
    fs::write(
        &cache,
        json!([leg(1, "CE", 100), leg(2, "PE", 100), leg(3, "CE", 110)]).to_string(),
    )
    .unwrap();
    setup.server.mock(|when, then| {
        when.method(GET).path("/quote");
        then.status(200)
            .json_body(json!({"status": "success", "data": {
                "NSE:NIFTY 50": {"last_price": 102},
                "NFO:NIFTY100CE": {"oi": 20, "last_price": 5},
                "NFO:NIFTY100PE": {"oi": 30, "last_price": 3},
                "NFO:NIFTY110CE": {"oi": 40, "last_price": 1}
            }}));
    });
    let pcr = || {
        let out = setup.run(kite, &["options", "chain", "NIFTY"], true);
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["window_pcr"].clone()
    };
    assert_eq!(pcr(), 0.5);
    fs::write(&cache, calls_only).unwrap();
    assert!(pcr().is_null(), "no puts are listed");
}

#[test]
fn an_older_instrument_list_stands_in_when_the_download_fails() {
    let setup = Setup::new();
    let cache = setup.cache_path();
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    fs::write(
        &cache,
        json!([{
            "instrument_token": 408_065, "tradingsymbol": "INFY", "name": "INFOSYS",
            "exchange": "NSE", "segment": "NSE", "instrument_type": "EQ",
            "lot_size": 1, "tick_size": 0.05
        }])
        .to_string(),
    )
    .unwrap();
    let saved_days_ago = |days: u64| {
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86_400);
        fs::File::options()
            .write(true)
            .open(&cache)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(then))
            .unwrap();
    };
    let run = |args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kite"));
        setup
            .configure_command(&mut command)
            // Nothing listens here, so the download fails at once.
            .env("HTTPS_PROXY", "http://127.0.0.1:9")
            .arg("--config")
            .arg(&setup.config)
            .arg("--json")
            .args(args)
            .output()
            .unwrap()
    };

    saved_days_ago(2);
    let out = run(&["market", "resolve", "NSE:INFY"]);
    assert!(out.status.success(), "{out:?}");
    let value: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(value["matches"][0]["instrument_token"], 408_065);
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.starts_with("warning: today's instrument list did not load (")
            && stderr.contains("using the one saved on "),
        "{stderr}"
    );
    assert!(!run(&["market", "cache", "refresh"]).status.success());
    // A leg quantity needs today's lot size.
    let iceberg = run(&[
        "orders",
        "place",
        "--variety",
        "iceberg",
        "--exchange",
        "NSE",
        "--tradingsymbol",
        "INFY",
        "--transaction-type",
        "BUY",
        "--order-type",
        "LIMIT",
        "--price",
        "1500",
        "--quantity",
        "1000",
        "--product",
        "CNC",
        "--iceberg-legs",
        "2",
    ]);
    assert!(!iceberg.status.success());

    saved_days_ago(8);
    assert!(!run(&["market", "resolve", "NSE:INFY"]).status.success());
}

#[test]
fn sensex50_uses_bse_spot_and_decimal_quotes() {
    let setup = Setup::new();
    let cache = setup.cache_path();
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    let leg = |token, kind: &str| {
        json!({
            "instrument_token": token, "tradingsymbol": format!("SENSEX50100{kind}"),
            "name": "SENSEX50", "exchange": "BFO", "segment": "BFO-OPT",
            "instrument_type": kind, "strike": 100, "expiry_date": "2099-01-01",
            "lot_size": 50, "tick_size": 0.05
        })
    };
    fs::write(cache, json!([leg(1, "CE"), leg(2, "PE")]).to_string()).unwrap();
    let quotes = setup.server.mock(|when, then| {
        when.method(GET)
            .path("/quote")
            .query_param("i", "BSE:SNSX50")
            .query_param("i", "BFO:SENSEX50100CE")
            .query_param("i", "BFO:SENSEX50100PE");
        then.status(200)
            .json_body(json!({"status": "success", "data": {
                "BSE:SNSX50": {"last_price": 100},
                "BFO:SENSEX50100CE": {"oi": 1200.0, "last_price": 5},
                "BFO:SENSEX50100PE": {"oi": 1500.0, "last_price": 3}
            }}));
    });
    // The contracts' name, and the index's own symbol.
    for (calls, underlying) in [(1, "SENSEX50"), (2, "snsx50")] {
        let out = setup.run(
            Path::new(env!("CARGO_BIN_EXE_kite")),
            &["options", "chain", underlying],
            true,
        );
        assert!(out.status.success(), "{out:?}");
        quotes.assert_calls(calls);
        let data: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(data["rows"][0]["call"]["oi"], 1200.0);
        assert_eq!(data["rows"][0]["put"]["oi"], 1500.0);
        assert_eq!(data["window_pcr"], 1.25);
    }
}

/// One quote request takes 500 instruments, so a longer chain starts from its
/// middle. When spot is elsewhere, a second request a second later finds it.
#[test]
fn a_chain_too_long_for_one_request_still_shows_the_strikes_near_spot() {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    let setup = Setup::new();
    let cache = setup.cache_path();
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    let master: Vec<_> = (1..=300)
        .flat_map(|strike| {
            ["CE", "PE"].map(|kind| {
                json!({
                    "instrument_token": strike * 2 + i32::from(kind == "PE"),
                    "tradingsymbol": format!("NIFTY{strike}{kind}"), "name": "NIFTY",
                    "exchange": "NFO", "segment": "NFO-OPT", "instrument_type": kind,
                    "strike": strike, "expiry_date": "2099-01-01", "lot_size": 50,
                    "tick_size": 0.05
                })
            })
        })
        .collect();
    fs::write(cache, json!(master).to_string()).unwrap();
    let spot = Arc::new(Mutex::new(150));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let (price, log) = (spot.clone(), requests.clone());
    setup.server.mock(|when, then| {
        when.method(GET).path("/quote");
        then.respond_with(move |request| {
            let keys: Vec<String> = request
                .query_params()
                .iter()
                .map(|(_, key)| key.clone())
                .collect();
            log.lock().unwrap().push((Instant::now(), keys.len()));
            let mut data: serde_json::Map<_, _> = keys
                .into_iter()
                .map(|key| (key, json!({"last_price": 5, "oi": 1})))
                .collect();
            data["NSE:NIFTY 50"]["last_price"] = json!(*price.lock().unwrap());
            HttpMockResponse::builder()
                .status(200)
                .body(json!({"status": "success", "data": data}).to_string())
                .build()
        });
    });
    let chain = |strikes: &str| -> Vec<i64> {
        let out = setup.run(
            Path::new(env!("CARGO_BIN_EXE_kite")),
            &["options", "chain", "NIFTY", "--strikes", strikes],
            true,
        );
        assert!(out.status.success(), "{out:?}");
        let data: Value = serde_json::from_slice(&out.stdout).unwrap();
        let rows = data["rows"].as_array().unwrap();
        assert!(rows.iter().all(|row| row["call"]["last_price"] == 5.0));
        rows.iter()
            .map(|row| {
                let strike = row["strike"].as_f64().unwrap();
                format!("{strike}").parse().unwrap()
            })
            .collect()
    };

    assert_eq!(chain("2"), [148, 149, 150, 151, 152]);
    assert_eq!(requests.lock().unwrap().len(), 1);

    *spot.lock().unwrap() = 3;
    assert_eq!(chain("2"), [1, 2, 3, 4, 5]);
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    assert!(requests.iter().all(|(_, count)| *count <= 500));
    assert!(requests[2].0 - requests[1].0 >= Duration::from_secs(1));
}

#[test]
fn a_group_total_is_null_when_a_position_lacks_the_value() {
    let setup = Setup::new();
    let cache = setup.cache_path();
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    let listed = json!({
        "instrument_token": 1, "tradingsymbol": "INFY", "name": "INFOSYS", "exchange": "NSE",
        "segment": "NSE", "instrument_type": "EQ", "lot_size": 1, "tick_size": 0.05
    });
    fs::write(&cache, json!([listed]).to_string()).unwrap();
    // Neither row is in the instrument list, so both are in `Others`.
    let row = |fields: Value| {
        let mut row = json!({"instrument_token": 2, "quantity": 1, "average_price": 12});
        row.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        row
    };
    setup.server.mock(|when, then| {
        when.method(GET).path("/portfolio/positions");
        then.status(200)
            .json_body(json!({"status": "success", "data": {
                "net": [row(json!({"pnl": 53, "m2m": 4})), row(json!({"pnl": -3}))],
                // An open position without an average price has no P&L to total.
                "day": [row(json!({"pnl": 10, "m2m": 6})), row(json!({"average_price": 0}))],
            }}));
    });
    let out = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &[
            "portfolio",
            "positions",
            "--group-by",
            "underlying",
            "--include-groups",
        ],
        true,
    );
    assert!(out.status.success(), "{out:?}");
    let data: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        data["groups"],
        json!({
            "net": [{"label": "Others", "indices": [0, 1], "pnl": 50.0, "day_pnl": null}],
            "day": [{"label": "Others", "indices": [0, 1], "pnl": 10.0, "day_pnl": 6.0}],
        })
    );
}

/// Runs `options chain --watch --json` against a server whose first snapshot
/// succeeds, and returns the lines it printed before failing.
fn failed_watch(
    setup: &Setup,
    limited: bool,
    after_snapshot: impl Fn() + Send + Sync + 'static,
) -> Vec<Value> {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let cache = setup.cache_path();
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    let leg = json!({
        "instrument_token": 1, "tradingsymbol": "NIFTY100CE", "name": "NIFTY",
        "exchange": "NFO", "segment": "NFO-OPT", "instrument_type": "CE", "strike": 100,
        "expiry_date": "2099-01-01", "lot_size": 50, "tick_size": 0.05
    });
    fs::write(cache, json!([leg]).to_string()).unwrap();
    let respond = |status: u16, body: Value| {
        HttpMockResponse::builder()
            .status(status)
            .body(body.to_string())
            .build()
    };
    let calls = AtomicUsize::new(0);
    setup.server.mock(|when, then| {
        when.method(GET).path("/quote");
        then.respond_with(move |_| {
            if limited && calls.fetch_add(1, Ordering::SeqCst) > 0 {
                return respond(
                    429,
                    json!({"status": "error", "message": "Too many requests",
                        "error_type": "NetworkException"}),
                );
            }
            after_snapshot();
            respond(
                200,
                json!({"status": "success", "data": {
                    "NSE:NIFTY 50": {"last_price": 100},
                    "NFO:NIFTY100CE": {"oi": 1, "last_price": 5}
                }}),
            )
        });
    });
    let out = setup.run(
        Path::new(env!("CARGO_BIN_EXE_kite")),
        &["options", "chain", "NIFTY", "--watch"],
        true,
    );
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn a_failed_watch_ends_with_the_error_on_its_own_line() {
    let setup = Setup::new();
    let lines = failed_watch(&setup, true, || {});
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["spot"], 100.0);
    assert_eq!(lines[1]["ok"], false);
    let message = lines[1]["error"]["message"].as_str().unwrap();
    assert!(message.contains("Too many requests"), "{message}");
}

// Each failed watch waits out the real five seconds between snapshots, so the two run side by side.
#[test]
fn a_local_error_ends_a_watch_the_same_way() {
    let setup = Setup::new();
    let config = setup.config.clone();
    let lines = failed_watch(&setup, false, move || fs::write(&config, b"\xff").unwrap());
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["spot"], 100.0);
    assert_eq!(lines[1]["ok"], false);
}

#[test]
fn completions_need_no_session_or_config() {
    for shell in ["bash", "zsh", "fish", "powershell", "elvish"] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kite"));
        let out = isolated_env(&mut command)
            .env("KITE_ACCESS_TOKEN", "canary_secret")
            .args(["--config", "missing-file", "completions", shell])
            .output()
            .unwrap();
        assert!(out.status.success(), "{shell}");
        let script = String::from_utf8(out.stdout).unwrap();
        assert!(
            script.contains("summary") && script.contains("options"),
            "{shell}"
        );
        assert!(!script.contains("canary_secret"));
    }
}

fn mount_watchlists(setup: &Setup) {
    mount_watchlist(
        setup,
        &json!([
            {"id": "GROUP:default", "name": "Default", "weight": 1, "items": [
                {"id": "ITEM:a", "weight": 1.0001, "tradingsymbol": "INFY",
                 "segment": "NSE", "exchange": "NSE", "instrument_token": 408_065},
                {"id": "ITEM:b", "weight": 1.0002, "tradingsymbol": "NIFTY24JANFUT",
                 "segment": "NFO-FUT", "exchange": "NFO", "instrument_token": 9999}
            ]},
            {"id": "GROUP:b", "name": "Indices", "weight": 2, "items": [
                {"id": "ITEM:c", "weight": 2.0001, "tradingsymbol": "NIFTY 50",
                 "segment": "INDICES", "exchange": "NSE", "instrument_token": 256_265}
            ]}
        ]),
    );
}

fn mount_watchlist(setup: &Setup, groups: &Value) {
    let catalog = json!([
        {"name": "Favorites", "items": [
            {"id": "W1", "name": "Core", "is_static": false},
            {"id": "W2", "name": "Nifty 50", "is_static": true}
        ]},
        {"name": "Others", "items": [{"id": "W3", "name": "Long term", "is_static": false}]}
    ]);
    let detail = json!({
        "id": "W1", "name": "Core", "is_static": false, "groups": groups
    });
    for (path, data) in [
        ("/api/marketwatch", catalog),
        ("/api/marketwatch/W1/items", detail),
    ] {
        setup.server.mock(|when, then| {
            when.method(GET)
                .path(path)
                .header("X-Kite-Version", "3.2.0");
            then.status(200)
                .json_body(json!({"status": "success", "data": data}));
        });
    }
    let master = setup.cache_path();
    fs::create_dir_all(master.parent().unwrap()).unwrap();
    let row = |token: u32, symbol: &str| {
        json!({
            "instrument_token": token, "tradingsymbol": symbol, "name": symbol,
            "exchange": "NSE", "tick_size": 0.05, "lot_size": 1,
            "instrument_type": "EQ", "segment": "NSE"
        })
    };
    fs::write(
        master,
        json!([row(408_065, "INFY"), row(779_521, "SBIN")]).to_string(),
    )
    .unwrap();
}

#[test]
fn watchlists_are_listed_and_shown_with_their_groups() {
    let setup = Setup::new();
    mount_watchlists(&setup);
    let kite = Path::new(env!("CARGO_BIN_EXE_kite"));
    for (name, args) in [
        ("watchlist-list", ["watchlist", "list"].as_slice()),
        ("watchlist-show", &["watchlist", "show", "core"]),
    ] {
        assert_golden(&setup, name, &setup.run(kite, args, false));
        assert_json_golden(
            &setup,
            &format!("json-{name}"),
            &setup.run(kite, args, true),
        );
    }
}

#[test]
fn watchlist_writes_are_dry_runs_until_confirmed() {
    let kite = Path::new(env!("CARGO_BIN_EXE_kite"));
    for (args, method, path, body, done) in [
        (
            ["create", "Swing"].as_slice(),
            "POST",
            "/api/marketwatch",
            "name=Swing&weight=2",
            "Watchlist Swing created",
        ),
        (
            &["rename", "core", "CORE"],
            "PUT",
            "/api/marketwatch/W1",
            "name=CORE",
            "Watchlist Core renamed to CORE",
        ),
        (
            &["delete", "Long term"],
            "DELETE",
            "/api/marketwatch/W3",
            "",
            "Watchlist Long term deleted",
        ),
        (
            &["add", "Core", "nse:sbin"],
            "POST",
            "/api/marketwatch/W1/items",
            "exchange=NSE&tradingsymbol=SBIN&weight=1.0003&group=GROUP%3Adefault",
            "NSE:SBIN added to Core",
        ),
        // Expired, so the instrument master no longer has it.
        (
            &["remove", "Core", "NFO:NIFTY24JANFUT"],
            "DELETE",
            "/api/marketwatch/W1/items/ITEM:b",
            "",
            "NFO:NIFTY24JANFUT removed from Core",
        ),
    ] {
        let setup = Setup::new();
        mount_watchlists(&setup);
        let write = setup.server.mock(|when, then| {
            let when = when
                .method(method)
                .path(path)
                .header("X-Kite-Version", "3.2.0");
            if !body.is_empty() {
                when.body(body);
            }
            then.status(200)
                .json_body(json!({"status": "success", "data": {}}));
        });
        let mut args = [&["watchlist"], args].concat();
        let dry = setup.run(kite, &args, true);
        let request: Value = serde_json::from_slice(&dry.stdout).unwrap();
        assert_eq!(request["dry_run"], true, "{args:?}");
        assert_eq!(request["method"], method);
        assert_eq!(request["path"], path);
        write.assert_calls(0);

        args.push("--confirm");
        let sent = setup.run(kite, &args, false);
        assert_eq!(setup.normalized(&sent.stdout), format!("✓ {done}\n"));
        write.assert_calls(1);
    }
}

#[test]
fn a_watchlist_add_goes_to_the_first_group_even_when_it_is_empty() {
    let kite = Path::new(env!("CARGO_BIN_EXE_kite"));
    let setup = Setup::new();
    let item = json!({"id": "ITEM:c", "weight": 2.0001, "tradingsymbol": "NIFTY 50",
                      "segment": "INDICES", "exchange": "NSE", "instrument_token": 256_265});
    mount_watchlist(
        &setup,
        &json!([
            {"id": "GROUP:default", "name": "Default", "weight": 1, "items": []},
            {"id": "GROUP:b", "name": "Indices", "weight": 2, "items": [item]}
        ]),
    );
    let dry = setup.run(kite, &["watchlist", "add", "Core", "NSE:SBIN"], true);
    let request: Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(request["body"]["form"]["group"], "GROUP:default");
}

/// Kite can list an index as `INDICES:NIFTY 50` and leave out a row's exchange.
#[test]
fn a_watchlist_row_is_found_by_every_name_that_add_refuses() {
    let kite = Path::new(env!("CARGO_BIN_EXE_kite"));
    let setup = Setup::new();
    let index = |id: &str, exchange: &str, symbol: &str, token: u32| {
        json!({"id": id, "weight": 1.0001, "tradingsymbol": symbol,
               "segment": "INDICES", "exchange": exchange, "instrument_token": token})
    };
    mount_watchlist(
        &setup,
        &json!([{"id": "GROUP:default", "name": "Default", "weight": 1, "items": [
            index("ITEM:a", "NSE", "NIFTY 50", 256_265),
            index("ITEM:b", "INDICES", "NIFTY BANK", 260_105),
            {"id": "ITEM:c", "weight": 1.0003, "tradingsymbol": "SBIN", "instrument_token": 779_521}
        ]}]),
    );
    let row = |token: u32, symbol: &str, segment: &str| {
        json!({
            "instrument_token": token, "tradingsymbol": symbol, "name": symbol,
            "exchange": "NSE", "tick_size": 0.05, "lot_size": 1,
            "instrument_type": "EQ", "segment": segment
        })
    };
    let master = json!([
        row(256_265, "NIFTY 50", "INDICES"),
        row(260_105, "NIFTY BANK", "INDICES"),
        row(779_521, "SBIN", "NSE"),
        row(408_065, "INFY", "NSE"),
    ]);
    fs::write(setup.cache_path(), master.to_string()).unwrap();
    for (name, item) in [
        ("NSE:NIFTY 50", "ITEM:a"),
        ("INDICES:NIFTY 50", "ITEM:a"),
        ("NSE:NIFTY BANK", "ITEM:b"),
        ("INDICES:NIFTY BANK", "ITEM:b"),
        ("nse:sbin", "ITEM:c"),
    ] {
        let add = setup.run(kite, &["watchlist", "add", "Core", name], false);
        let error = setup.normalized(&add.stderr);
        assert!(error.contains("already on Core"), "{name}: {error}");

        let request = dry_run(&setup, &["watchlist", "remove", "Core", name]);
        let path = format!("/api/marketwatch/W1/items/{item}");
        assert_eq!(request["path"], path, "{name}");
    }
    let other = setup.run(kite, &["watchlist", "remove", "Core", "NSE:INFY"], false);
    let error = setup.normalized(&other.stderr);
    assert!(error.contains("not on Core"), "{error}");
}

/// Kite answers under the upper-case name, whatever case the request has.
#[test]
fn a_quote_is_shown_for_a_symbol_in_any_case() {
    let kite = Path::new(env!("CARGO_BIN_EXE_kite"));
    for (kind, path, file) in [
        ("ltp", "/quote/ltp", "ltp.json"),
        ("ohlc", "/quote/ohlc", "ohlc.json"),
        ("quote", "/quote", "quote.json"),
    ] {
        let setup = Setup::new();
        setup.server.mock(|when, then| {
            when.method(GET).path(path);
            then.status(200).body(fixture(file));
        });
        let upper = setup.run(kite, &["market", kind, "NSE:INFY"], false);
        let lower = setup.run(kite, &["market", kind, "nse:Infy"], false);
        assert!(!upper.stdout.is_empty(), "{kind}");
        assert_eq!(setup.normalized(&lower.stderr), "", "{kind}");
        assert_eq!(
            setup.normalized(&lower.stdout),
            setup.normalized(&upper.stdout),
            "{kind}"
        );
    }
}

#[test]
fn a_contract_can_join_the_watchlist_that_holds_the_expired_one_with_its_token() {
    let kite = Path::new(env!("CARGO_BIN_EXE_kite"));
    let setup = Setup::new();
    mount_watchlists(&setup);
    let contract = json!({
        "instrument_token": 9999, "tradingsymbol": "NIFTY27JANFUT", "name": "NIFTY",
        "exchange": "NFO", "segment": "NFO-FUT", "instrument_type": "FUT",
        "expiry_date": "2027-01-28", "lot_size": 65, "tick_size": 0.05
    });
    fs::write(setup.cache_path(), json!([contract]).to_string()).unwrap();
    let args = ["watchlist", "add", "Core", "NFO:NIFTY27JANFUT"];
    let dry = setup.run(kite, &args, true);
    let request: Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(request["body"]["form"]["tradingsymbol"], "NIFTY27JANFUT");
}

#[test]
fn watchlist_writes_that_would_go_wrong_are_refused() {
    let setup = Setup::new();
    mount_watchlists(&setup);
    let kite = Path::new(env!("CARGO_BIN_EXE_kite"));
    for (args, reason) in [
        (["delete", "Nifty 50"].as_slice(), "Kite-curated"),
        (&["add", "W2", "NSE:SBIN"], "Kite-curated"),
        (&["create", "core"], "already named core"),
        (&["create", "  "], "needs a name"),
        (&["rename", "Core", "long term"], "already named long term"),
        (&["rename", "Core", "Core"], "already named Core"),
        (&["add", "Core", "NSE:INFY"], "already on Core"),
        (&["add", "Core", "NSE:NOPE"], "instrument not found"),
        (&["remove", "Core", "NSE:SBIN"], "not on Core"),
        (&["remove", "Core", "SBIN"], "expected EXCHANGE:SYMBOL"),
        (&["show", "Nope"], "no watchlist is named Nope"),
    ] {
        let mut full = [&["watchlist"], args].concat();
        if args[0] != "show" {
            full.push("--confirm");
        }
        let output = setup.run(kite, &full, false);
        let error = setup.normalized(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{args:?}: {error}");
        assert!(error.contains(reason), "{args:?}: {error}");
    }
}
