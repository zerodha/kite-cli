use httpmock::prelude::*;
use kite::cli::{ConfirmArgs, OrderPlaceArgs};
use kiteconnect::KiteConnect;
use serde_json::Value;
use std::env;
use std::fs;

fn test_client(server: &MockServer) -> KiteConnect {
    KiteConnect::builder("test_api_key".to_string())
        .access_token(
            kiteconnect::AccessToken::new("test_access_token".to_string()).expect("credentials"),
        )
        .base_url(server.base_url())
        .build()
        .expect("client")
}

fn order_args(variety: &str) -> OrderPlaceArgs {
    OrderPlaceArgs {
        variety: variety.to_string(),
        exchange: "NSE".to_string(),
        tradingsymbol: "INFY".to_string(),
        transaction_type: "BUY".to_string(),
        order_type: "MARKET".to_string(),
        quantity: 1,
        product: "CNC".to_string(),
        price: None,
        trigger_price: None,
        disclosed_quantity: None,
        validity: Some("DAY".to_string()),
        validity_ttl: None,
        iceberg_legs: None,
        iceberg_quantity: None,
        auction_number: None,
        market_protection: None,
        autoslice: false,
        tag: None,
        confirm: confirm(),
    }
}

const SWITCH_TO_AMO: &str = r#"{"status":"error","data":{"hints":["switch_to_amo"]},"error_type":"InputException","message":"convert"}"#;

fn confirm() -> ConfirmArgs {
    ConfirmArgs {
        dry_run: false,
        confirm: true,
    }
}

/// `kite orders place` is one direct POST on the token client.
#[tokio::test]
async fn cli_place_never_switches_to_amo() {
    let server = MockServer::start();
    let regular = server.mock(|when, then| {
        when.method(POST).path("/orders/regular");
        then.status(400)
            .header("content-type", "application/json")
            .body(SWITCH_TO_AMO);
    });
    let amo = server.mock(|when, then| {
        when.method(POST).path("/orders/amo");
        then.status(200)
            .header("content-type", "application/json")
            .body(r#"{"status":"success","data":{"order_id":"unexpected"}}"#);
    });

    let err = test_client(&server)
        .place_order(
            kiteconnect::Variety::Regular,
            kite::util::order_place_params(&order_args("regular")).unwrap(),
        )
        .await
        .expect_err("the CLI returns the rejection");

    assert!(err.to_string().contains("convert"), "{err}");
    regular.assert_calls(1);
    amo.assert_calls(0);
}

#[test]
fn config_show_resolves_environment_config_and_build_values() {
    let path = env::temp_dir().join(format!("kite-build-values-{}.json", std::process::id()));
    let build_root = option_env!("KITE_API_ROOT").filter(|value| !value.trim().is_empty());
    let build_key = option_env!("KITE_DEFAULT_API_KEY").filter(|value| !value.trim().is_empty());
    for (config_root, config_key, env_root, env_key, expected_root, expected_key) in [
        (None, None, None, None, build_root, build_key),
        (
            Some(" "),
            Some(" "),
            Some(" "),
            Some(" "),
            build_root,
            build_key,
        ),
        (
            Some("https://config.example.invalid"),
            Some("config-key"),
            None,
            None,
            Some("https://config.example.invalid"),
            Some("config-key"),
        ),
        (
            Some("https://config.example.invalid"),
            Some("config-key"),
            Some(" "),
            Some(" "),
            Some("https://config.example.invalid"),
            Some("config-key"),
        ),
        (
            Some("https://config.example.invalid"),
            Some("config-key"),
            Some("https://env.example.invalid"),
            Some("env-key"),
            Some("https://env.example.invalid"),
            Some("env-key"),
        ),
    ] {
        fs::write(
            &path,
            serde_json::json!({"api_root":config_root,"api_key":config_key}).to_string(),
        )
        .unwrap();
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_kite"));
        command.args([
            "--config",
            path.to_str().unwrap(),
            "--json",
            "config",
            "show",
        ]);
        for (name, _) in
            env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("KITE_"))
        {
            command.env_remove(name);
        }
        if let Some(value) = env_root {
            command.env("KITE_API_ROOT", value);
        }
        if let Some(value) = env_key {
            command.env("KITE_API_KEY", value);
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let data: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            data["effective"]["api_root"],
            serde_json::json!(expected_root)
        );
        assert_eq!(
            data["effective"]["api_key"],
            serde_json::json!(expected_key)
        );
        assert_eq!(data["effective"]["access_token"], Value::Null);
    }
    fs::remove_file(path).unwrap();
}

#[test]
fn stream_ticks_uses_the_configured_url_and_requires_login_on_auth_rejection() {
    assert_stream_rejection(
        r#"{"status":"error","error_type":"TokenException","message":"Invalid `access_token` or `api_key`."}"#,
        true,
    );
}

#[test]
fn stream_ticks_reports_unsupported_auth_without_requesting_login() {
    assert_stream_rejection(
        r#"{"status":"error","message":"Invalid auth token."}"#,
        false,
    );
}

fn assert_stream_rejection(body: &'static str, session_expired: bool) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut bytes = Vec::new();
        let mut buffer = [0; 1024];
        while !bytes.ends_with(b"\r\n\r\n") {
            let count = stream.read(&mut buffer).unwrap();
            assert_ne!(count, 0);
            bytes.extend_from_slice(&buffer[..count]);
        }
        let request = String::from_utf8(bytes).unwrap().to_ascii_lowercase();
        assert!(
            request
                .starts_with("get /socket?api_key=dummy-key&access_token=dummy-token http/1.1\r\n")
        );
        assert!(request.contains(&format!(
            "user-agent: {}",
            kite::app::http::user_agent().to_ascii_lowercase()
        )));
        assert!(request.contains("x-kite-app-uuid: 5b697354-64d2-49c4-a080-6b25475555e3\r\n"));
        let response = format!(
            "HTTP/1.1 403 Forbidden\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).unwrap();
    });
    let path = env::temp_dir().join(format!(
        "kite-stream-rejected-{}-{session_expired}.json",
        std::process::id()
    ));
    fs::write(&path, serde_json::json!({
        "api_root":"https://example.invalid", "api_key":"dummy-key", "access_token":"dummy-token",
        "ticker_url":format!("ws://{address}/socket"), "app_uuid":"5b697354-64d2-49c4-a080-6b25475555e3"
    }).to_string()).unwrap();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_kite"));
    command.env_clear();
    #[cfg(windows)]
    if let Some(system_root) = env::var_os("SYSTEMROOT") {
        command.env("SYSTEMROOT", system_root);
    }
    command.args([
        "--config",
        path.to_str().unwrap(),
        "--json",
        "stream",
        "ticks",
        "--token",
        "408065",
        "--timeout-seconds",
        "5",
    ]);
    let output = command.output().unwrap();
    assert!(!output.status.success());
    let data: Value = serde_json::from_slice(&output.stdout).unwrap();
    let message = data["error"]["message"].as_str().unwrap();
    assert_eq!(
        message.contains("run `kite auth login`"),
        session_expired,
        "unexpected stream rejection: {message}"
    );
    if !session_expired {
        assert!(
            message.contains("Check ticker authentication settings"),
            "unexpected stream rejection: {message}"
        );
    }
    let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["access_token"], "dummy-token");
    server.join().unwrap();
    fs::remove_file(path).unwrap();
}

#[test]
fn config_show_resolves_ticker_url_and_shows_app_uuid() {
    let path = env::temp_dir().join(format!("kite-ticker-values-{}.json", std::process::id()));
    let build_url = option_env!("KITE_TICKER_URL").filter(|value| !value.trim().is_empty());
    for (config_url, env_url, expected) in [
        (None, None, build_url),
        (Some(" "), Some(" "), build_url),
        (
            Some("wss://config.example.invalid"),
            None,
            Some("wss://config.example.invalid"),
        ),
        (
            Some("wss://config.example.invalid"),
            Some("wss://env.example.invalid"),
            Some("wss://env.example.invalid"),
        ),
    ] {
        fs::write(
            &path,
            serde_json::json!({"ticker_url":config_url,
            "app_uuid":"5b697354-64d2-49c4-a080-6b25475555e3"})
            .to_string(),
        )
        .unwrap();
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_kite"));
        command.args([
            "--config",
            path.to_str().unwrap(),
            "--json",
            "config",
            "show",
        ]);
        for (name, _) in
            env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("KITE_"))
        {
            command.env_remove(name);
        }
        if let Some(value) = env_url {
            command.env("KITE_TICKER_URL", value);
        }
        let output = command.output().unwrap();
        assert!(output.status.success());
        let data: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(data["effective"]["ticker_url"], serde_json::json!(expected));
        assert_eq!(
            data["effective"]["app_uuid"],
            "5b697354-64d2-49c4-a080-6b25475555e3"
        );
    }
    fs::remove_file(path).unwrap();
}

#[test]
fn missing_build_values_fail_before_interactive_login_or_network_access() {
    let path = env::temp_dir().join(format!("kite-missing-values-{}.json", std::process::id()));
    for (build_value, config, expected) in [
        (
            option_env!("KITE_API_ROOT"),
            serde_json::json!({"api_key":"test-key"}),
            "no API root configured; set KITE_API_ROOT or \"api_root\" in config.json",
        ),
        (
            option_env!("KITE_DEFAULT_API_KEY"),
            serde_json::json!({"api_root":"http://127.0.0.1:1"}),
            "no API key configured; set KITE_API_KEY or \"api_key\" in config.json",
        ),
    ] {
        if build_value.is_some_and(|value| !value.trim().is_empty()) {
            continue;
        }
        fs::write(&path, config.to_string()).unwrap();
        for args in [["auth", "login"], ["user", "profile"]] {
            let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_kite"));
            command
                .args(["--config", path.to_str().unwrap(), "--json"])
                .args(args);
            for (name, _) in
                env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("KITE_"))
            {
                command.env_remove(name);
            }
            let output = command.output().unwrap();
            assert!(!output.status.success());
            let error: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(error["error"]["message"], expected);
        }
    }
    if path.exists() {
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn mf_instrument_commands_reach_network_without_config() {
    let dir = env::temp_dir().join(format!("kite-mf-no-config-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    for args in [vec!["mf", "instruments"], vec!["mf", "search", "equity"]] {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_kite"));
        command
            .args(["--config", path.to_str().unwrap(), "--json"])
            .args(&args)
            .env("HTTPS_PROXY", "http://127.0.0.1:1")
            .env("HTTP_PROXY", "http://127.0.0.1:1")
            .env_remove("NO_PROXY")
            .env_remove("no_proxy");
        for (name, _) in
            env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("KITE_"))
        {
            command.env_remove(name);
        }
        let output = command.output().unwrap();
        assert!(!output.status.success(), "{args:?} unexpectedly succeeded");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            !text.contains("no API root configured"),
            "{args:?} required API root configuration"
        );
        assert!(
            !text.contains("no API key configured"),
            "{args:?} required API key configuration"
        );
        let error: Value = serde_json::from_slice(&output.stdout).unwrap();
        let message = error["error"]["message"].as_str().unwrap();
        assert!(message.starts_with("request failed:"), "{args:?}");
        assert!(message.to_lowercase().contains("connect"), "{args:?}");
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn logout_revokes_saved_tokens_and_counts_an_already_invalid_token_as_ended() {
    for status in [200, 403] {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.method(DELETE)
                .path("/session/token")
                .query_param("api_key", "saved-key")
                .query_param("access_token", "SENTINEL-TOKEN")
                .header("x-kite-app-uuid", "5b697354-64d2-49c4-a080-6b25475555e3")
                .header_exists("user-agent");
            if status == 200 {
                then.status(200)
                    .json_body(serde_json::json!({"status":"success","data":true}));
            } else {
                then.status(403).json_body(serde_json::json!({
                    "status":"error", "error_type":"TokenException", "message":"Already invalidated"
                }));
            }
        });
        let path = env::temp_dir().join(format!(
            "kite-logout-revoke-{}-{status}.json",
            std::process::id()
        ));
        fs::write(
            &path,
            serde_json::json!({
                "api_root":server.base_url(), "api_key":"saved-key", "user_id":"AB1234",
                "access_token":"SENTINEL-TOKEN", "refresh_token":"SENTINEL-REFRESH",
                "app_uuid":"5b697354-64d2-49c4-a080-6b25475555e3"
            })
            .to_string(),
        )
        .unwrap();
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_kite"));
        command.args([
            "--config",
            path.to_str().unwrap(),
            "--json",
            "auth",
            "logout",
            "--confirm",
        ]);
        for (name, _) in
            env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("KITE_"))
        {
            command.env_remove(name);
        }
        let output = command.output().unwrap();
        assert!(output.status.success());
        assert_eq!(
            serde_json::from_slice::<Value>(&output.stdout).unwrap(),
            serde_json::json!({
                "logged_out":true, "revoked":true, "earlier_revoked":0, "revoke_pending":0,
                "cleared_config_fields":["access_token"], "path":path,
            })
        );
        assert_eq!(
            serde_json::from_str::<Value>(&fs::read_to_string(&path).unwrap()).unwrap(),
            serde_json::json!({
                "api_root":server.base_url(), "api_key":"saved-key", "user_id":"AB1234",
                "access_token":null, "app_uuid":"5b697354-64d2-49c4-a080-6b25475555e3"
            })
        );
        mock.assert();
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn logout_clears_saved_session_and_keeps_it_pending_when_api_values_are_missing() {
    let path = env::temp_dir().join(format!("kite-logout-missing-{}.json", std::process::id()));
    for (build_value, mut config, warning) in [
        (
            option_env!("KITE_API_ROOT"),
            serde_json::json!({"api_key":null}),
            "no API root configured",
        ),
        (
            option_env!("KITE_DEFAULT_API_KEY"),
            serde_json::json!({"api_root":"http://127.0.0.1:1", "api_key":null}),
            "no API key configured",
        ),
    ] {
        if build_value.is_some_and(|value| !value.trim().is_empty()) {
            continue;
        }
        config["user_id"] = serde_json::json!("AB1234");
        config["access_token"] = serde_json::json!("SENTINEL-TOKEN");
        config["refresh_token"] = serde_json::json!("SENTINEL-REFRESH");
        config["app_uuid"] = serde_json::json!("5b697354-64d2-49c4-a080-6b25475555e3");
        fs::write(&path, config.to_string()).unwrap();
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_kite"));
        command.args([
            "--config",
            path.to_str().unwrap(),
            "--json",
            "auth",
            "logout",
            "--confirm",
        ]);
        for (name, _) in
            env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("KITE_"))
        {
            command.env_remove(name);
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&output.stdout).unwrap(),
            serde_json::json!({
                "logged_out":true, "revoked":false, "earlier_revoked":0, "revoke_pending":1,
                "cleared_config_fields":["access_token"], "path":path,
            })
        );
        assert!(String::from_utf8_lossy(&output.stderr).contains(warning));
        config["access_token"] = Value::Null;
        config.as_object_mut().unwrap().remove("refresh_token");
        config
            .as_object_mut()
            .unwrap()
            .retain(|_, value| !value.is_null());
        config["access_token"] = Value::Null;
        config["revoke_pending"] = serde_json::json!(["SENTINEL-TOKEN"]);
        assert_eq!(
            serde_json::from_str::<Value>(&fs::read_to_string(&path).unwrap()).unwrap(),
            config
        );
    }
    if path.exists() {
        fs::remove_file(path).unwrap();
    }
}
