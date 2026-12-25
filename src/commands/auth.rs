use crate::app::logout::end_session;
use crate::app::output::Output;
use crate::app::render::{self, Doc, Term};
use crate::app::runtime::{Runtime, SESSION_FIELDS};
use crate::app_api::trusted::{Session, TrustedAuth, TwofaChallenge, twofa_hint, twofa_label};
use crate::cli::AuthCommands;
use anyhow::{Context, Result, bail};
use serde_json::json;
use std::io::{self, IsTerminal, Write};
use std::path::Path;

pub async fn handle(rt: &Runtime, command: AuthCommands) -> Result<Output> {
    match command {
        AuthCommands::Login { user_id } => {
            let creds = rt.resolve_credentials()?;
            creds.api_root()?;
            creds.api_key()?;
            if rt.json || !io::stdin().is_terminal() {
                bail!(
                    "interactive `auth login` cannot run under --json or without a TTY; run it in an interactive terminal"
                );
            }
            interactive_login(rt, user_id).await?;
            Ok(Output::None)
        }
        AuthCommands::Logout { .. } => logout(rt).await,
    }
}

async fn logout(rt: &Runtime) -> Result<Output> {
    let end = end_session(rt).await?;
    let warning = end.warning();
    if rt.json
        && let Some(warning) = &warning
    {
        eprintln!("warning: {warning}");
    }
    let details = end.details();
    Ok(Output::view(
        json!({
            "logged_out": true,
            "revoked": end.revoked,
            "earlier_revoked": end.earlier_revoked,
            "revoke_pending": end.pending,
            "cleared_config_fields": SESSION_FIELDS,
            "path": end.path,
        }),
        move |_, doc| {
            if let Some(warning) = warning.as_deref() {
                doc.warn(warning);
            }
            doc.success("Logged out");
            for detail in &details {
                doc.line(vec![format!("  {detail}").into()]);
            }
        },
    ))
}

async fn interactive_login(rt: &Runtime, user_id_arg: Option<String>) -> Result<()> {
    let creds = rt.resolve_credentials()?;
    let api_key = creds.api_key()?;
    let auth = TrustedAuth::new(creds.api_root()?, api_key, &rt.app_uuid()?)?;
    eprintln!("Log in to Kite");

    let user_id = match user_id_arg {
        Some(value) if !value.trim().is_empty() => value.trim().to_string(),
        _ => {
            let saved = creds.user_id.as_deref().unwrap_or_default();
            let label = if saved.is_empty() {
                "User ID: ".to_string()
            } else {
                format!("User ID [{saved}]: ")
            };
            let entered = prompt(&label)?;
            if entered.is_empty() {
                saved.to_string()
            } else {
                entered
            }
        }
    }
    .to_uppercase();
    if user_id.is_empty() {
        bail!("user id cannot be empty");
    }
    let password = prompt_masked("Password: ")?;
    let challenge = {
        let _status = render::Status::start("Signing in…", rt.json);
        auth.login(&user_id, &password).await?
    };
    let (twofa_type, code) = prompt_twofa(&auth, &challenge, &mut io::stderr(), |message| {
        prompt(message)
    })
    .await?;
    let session = {
        let _status = render::Status::start("Verifying…", rt.json);
        auth.twofa(&challenge, twofa_type, &code).await?
    };
    let path = rt.save_session(&session)?;
    logged_in(&session, &path).write(
        &mut io::stdout().lock(),
        Term::stdout(),
        &mut io::stderr().lock(),
        Term::stderr(),
    )?;
    Ok(())
}

fn logged_in(session: &Session, path: &Path) -> Doc {
    let display_name = session.user_name.as_deref().unwrap_or(&session.user_id);
    let mut doc = Doc::default();
    doc.success(&format!(
        "Logged in as {display_name} ({})",
        session.user_id
    ));
    doc.line(vec![
        format!("  Session saved to {}", path.display()).into(),
    ]);
    if Runtime::token_comes_from_env() {
        doc.warn(
            "KITE_ACCESS_TOKEN is set, so kite still uses that token; unset it to use this session",
        );
    }
    doc
}

/// Asks for the method, when there is a choice, and its code. Returns both.
async fn prompt_twofa<'a>(
    auth: &TrustedAuth,
    challenge: &'a TwofaChallenge,
    out: &mut impl Write,
    mut prompt: impl FnMut(&str) -> Result<String>,
) -> Result<(&'a str, String)> {
    let types = &challenge.twofa_types;
    let mut twofa_type = challenge.twofa_type.as_str();
    if types.len() > 1 {
        writeln!(out, "Type a method to verify with:")?;
        let width = types.iter().map(String::len).max().unwrap_or_default();
        for id in types {
            writeln!(out, "  {id:<width$}  {}", twofa_label(id))?;
        }
        let selected = prompt(&format!("Method [{twofa_type}]: "))?;
        if !selected.is_empty() {
            twofa_type = types
                .iter()
                .find(|id| id.eq_ignore_ascii_case(&selected))
                .with_context(|| format!("unknown method; type one of: {}", types.join(", ")))?;
        }
    }
    if twofa_type.eq_ignore_ascii_case("sms") {
        auth.send_otp(challenge).await?;
        writeln!(out, "Sent an OTP by SMS and email.")?;
    }
    if let Some(hint) = twofa_hint(twofa_type) {
        writeln!(out, "{hint}")?;
    }
    let code = prompt(&format!("{}: ", twofa_label(twofa_type)))?;
    if code.is_empty() {
        bail!("verification code cannot be empty");
    }
    Ok((twofa_type, code))
}

fn prompt(message: &str) -> Result<String> {
    render::prompt(message)?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    Ok(input.trim().to_string())
}

fn prompt_masked(message: &str) -> Result<String> {
    loop {
        let value = read_masked(message)?;
        let trimmed = value.trim().to_string();
        if !trimmed.is_empty() {
            return Ok(trimmed);
        }
        eprintln!("That cannot be empty. Please try again.");
    }
}

fn read_masked(message: &str) -> Result<String> {
    use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
    use crossterm::terminal::{disable_raw_mode, enable_raw_mode};

    render::prompt(message)?;
    enable_raw_mode().context("failed to enable raw mode for masked input")?;

    let mut input = String::new();
    let mut cancelled = false;
    let mut read_err: Option<io::Error> = None;

    loop {
        match event::read() {
            Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => {
                match (key.code, key.modifiers) {
                    (KeyCode::Char('c'), KeyModifiers::CONTROL) => {
                        cancelled = true;
                        break;
                    }
                    (KeyCode::Char('d'), KeyModifiers::CONTROL) if input.is_empty() => {
                        cancelled = true;
                        break;
                    }
                    (KeyCode::Enter, _) => break,
                    (KeyCode::Backspace, _) if input.pop().is_some() => {
                        eprint!("\u{8} \u{8}");
                        let _ = io::stderr().flush();
                    }
                    (KeyCode::Char(c), modifiers)
                        if !modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                    {
                        input.push(c);
                        eprint!("*");
                        let _ = io::stderr().flush();
                    }
                    _ => {}
                }
            }
            Ok(_) => {}
            Err(err) => {
                read_err = Some(err);
                break;
            }
        }
    }

    let _ = disable_raw_mode();
    eprintln!();

    if let Some(err) = read_err {
        return Err(anyhow::Error::from(err).context("failed to read masked input"));
    }
    if cancelled {
        eprintln!("Login cancelled.");
        std::process::exit(130);
    }
    Ok(input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::runtime::ConfigFile;
    use crate::cli::Cli;
    use clap::Parser;

    #[tokio::test]
    async fn a_login_that_an_env_token_overrides_says_so() {
        let _env = crate::app::runtime::TestEnv::clear().await;
        let session = Session {
            user_id: "AB1234".into(),
            access_token: "new".into(),
            user_name: None,
        };
        let warning = || {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            logged_in(&session, Path::new("config.json"))
                .write(&mut out, Term::default(), &mut err, Term::default())
                .unwrap();
            String::from_utf8(err).unwrap()
        };
        assert_eq!(warning(), "");

        unsafe { std::env::set_var("KITE_ACCESS_TOKEN", "older") };
        assert_eq!(
            warning(),
            "warning: KITE_ACCESS_TOKEN is set, so kite still uses that token; unset it to use this session\n"
        );
    }

    /// Answers the method and code prompts, then submits the result. Returns
    /// everything shown and the number of OTPs requested.
    async fn sign_in(types: &[&str], method: &str, sent_type: &str) -> (String, usize) {
        let server = httpmock::MockServer::start_async().await;
        let otp = server
            .mock_async(|when, then| {
                when.method(httpmock::Method::POST)
                    .path("/trusted/test-key/user/AB1234/twofa/generate_otp")
                    .form_urlencoded_tuple("twofa_type", "sms");
                then.status(200)
                    .json_body(json!({"status": "success", "data": {}}));
            })
            .await;
        let twofa = server
            .mock_async(|when, then| {
                when.method(httpmock::Method::POST)
                    .path("/trusted/test-key/user/AB1234/twofa")
                    .form_urlencoded_tuple("twofa_type", sent_type)
                    .form_urlencoded_tuple("twofa_value", "123456");
                then.status(200)
                    .json_body(json!({"status": "success", "data": {"access_token": "token"}}));
            })
            .await;
        let auth = TrustedAuth::new(
            &server.base_url(),
            "test-key",
            "5b697354-64d2-49c4-a080-6b25475555e3",
        )
        .unwrap();
        let challenge = TwofaChallenge {
            user_id: "AB1234".into(),
            request_id: "req-1".into(),
            twofa_type: types[0].into(),
            twofa_types: types.iter().map(ToString::to_string).collect(),
            user_name: None,
        };
        let mut notes = Vec::new();
        let mut prompts = Vec::new();
        let (twofa_type, code) = prompt_twofa(&auth, &challenge, &mut notes, |message| {
            prompts.push(message.to_string());
            Ok(if message.starts_with("Method") {
                method.to_string()
            } else {
                "123456".to_string()
            })
        })
        .await
        .unwrap();
        auth.twofa(&challenge, twofa_type, &code).await.unwrap();
        twofa.assert_async().await;
        let shown = String::from_utf8(notes).unwrap() + &prompts.join("\n");
        (shown, otp.calls_async().await)
    }

    #[tokio::test]
    async fn app_code_is_the_default_and_never_requests_an_otp() {
        for method in ["", "app_code", "APP_CODE"] {
            let (shown, otps) = sign_in(&["app_code", "sms"], method, "app_code").await;
            assert_eq!(
                shown,
                "Type a method to verify with:\n  \
                 app_code  Mobile App Code\n  \
                 sms       SMS / email OTP\n\
                 Open the Kite mobile app to get this code.\n\
                 Method [app_code]: \n\
                 Mobile App Code: "
            );
            assert_eq!(otps, 0);
        }
    }

    #[tokio::test]
    async fn sms_requests_one_otp_whether_chosen_or_the_only_method() {
        let (shown, otps) = sign_in(&["app_code", "sms"], "sms", "sms").await;
        assert_eq!(
            shown,
            "Type a method to verify with:\n  \
             app_code  Mobile App Code\n  \
             sms       SMS / email OTP\n\
             Sent an OTP by SMS and email.\n\
             Method [app_code]: \n\
             SMS / email OTP: "
        );
        assert_eq!(otps, 1);

        let (shown, otps) = sign_in(&["sms"], "", "sms").await;
        assert_eq!(shown, "Sent an OTP by SMS and email.\nSMS / email OTP: ");
        assert_eq!(otps, 1);
    }

    #[tokio::test]
    async fn an_unknown_method_is_shown_and_sent_by_its_id() {
        let (shown, otps) = sign_in(&["app_code", "new_method"], "new_method", "new_method").await;
        assert_eq!(
            shown,
            "Type a method to verify with:\n  \
             app_code    Mobile App Code\n  \
             new_method  new_method\n\
             Method [app_code]: \n\
             new_method: "
        );
        assert_eq!(otps, 0);
    }

    #[tokio::test]
    async fn logout_without_a_saved_token_reports_no_revocation() {
        let _env = crate::app::runtime::TestEnv::clear().await;
        let dir = std::env::temp_dir().join(format!("kite-logout-empty-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        let cli = Cli::parse_from([
            "kite",
            "--config",
            path.to_str().unwrap(),
            "auth",
            "logout",
            "--confirm",
        ]);
        let rt = Runtime::from_cli(&cli);
        rt.save_config(&ConfigFile {
            api_key: Some("saved-key".into()),
            ..Default::default()
        })
        .unwrap();
        let Output::View(output, _) = logout(&rt).await.unwrap() else {
            panic!("expected JSON logout output");
        };
        assert_eq!(output["revoked"], false);
        assert_eq!(output["logged_out"], true);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
