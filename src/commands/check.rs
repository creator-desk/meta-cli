//! Local setup evidence only. Never refresh a sign-in or contact a provider.
use super::Ctx;
use pk_cli_core::{output, CliError};
use serde_json::{json, Value};

pub fn run(ctx: &Ctx) -> Result<(), CliError> {
    let cfg = ctx.config()?;
    let store = ctx.store()?;
    let fb = store.facebook()?;
    let th = store.threads()?;
    let mut steps = vec![
        (
            "facebook_app",
            Some(cfg.app_id.is_some() && store.has(crate::store::APP_SECRET)?),
            "Configure the Facebook app and secret",
        ),
        (
            "page",
            Some(fb.as_ref().is_some_and(|s| Some(&s.page_id) == cfg.page_id.as_ref())),
            "Run auth login --only facebook and select the Page",
        ),
        (
            "instagram",
            fb.as_ref()
                .map(|s| s.ig_user_id.is_some() && s.ig_user_id == cfg.ig_user_id),
            "Link a professional Instagram account to the Page and sign in again",
        ),
    ];
    for scope in crate::app::FACEBOOK_SCOPES {
        steps.push((
            scope.name,
            fb.as_ref().map(|s| s.scopes.iter().any(|v| v == scope.name)),
            "Enable this permission and repeat auth login --only facebook",
        ));
    }
    steps.extend([
        (
            "threads_app",
            Some(cfg.threads_app_id.is_some() && store.has(crate::store::THREADS_APP_SECRET)?),
            "Configure the Threads app and secret",
        ),
        (
            "threads_tester",
            th.as_ref().map(|_| true),
            "Check and accept the Threads tester invitation if required",
        ),
        ("threads", Some(th.is_some()), "Run auth login --only threads"),
        (
            "hosting",
            Some(cfg.r2.is_some() && store.has(crate::store::R2)?),
            "Configure R2 or supply a hosted video URL",
        ),
    ]);
    for scope in crate::app::THREADS_SCOPES {
        steps.push((
            scope.name,
            th.as_ref().map(|s| s.scopes.iter().any(|v| v == scope.name)),
            "Enable this permission and repeat auth login --only threads",
        ));
    }
    let doc = document(&steps);
    output::emit(ctx.json(), "setup-check", doc, |v| {
        for step in v["steps"].as_array().into_iter().flatten() {
            let state = match step["done"].as_bool() {
                Some(true) => "done",
                Some(false) => "missing",
                None => "unknown",
            };
            println!("{state}  {}", step["id"].as_str().unwrap_or_default());
        }
        if let Some(next) = v["next"].as_str() {
            println!("Next: {next}");
        }
    });
    Ok(())
}

fn document(steps: &[(&str, Option<bool>, &str)]) -> Value {
    let steps: Vec<_> = steps
        .iter()
        .map(|(id, done, action)| json!({"id":id,"done":done,"action":action}))
        .collect();
    let next = steps
        .iter()
        .find(|step| step["done"] != true)
        .map(|step| &step["action"]);
    json!({"schema":"setup-check/v1","platform":"meta","steps":steps,"next":next})
}

#[test]
fn first_unverified_step_is_next() {
    let doc = document(&[
        ("app", Some(true), "configure"),
        ("tester", None, "check invitation"),
        ("login", Some(false), "sign in"),
    ]);
    assert_eq!(doc["next"], "check invitation");
    assert!(doc["steps"][1]["done"].is_null());
    assert!(document(&[("app", Some(true), "configure")])["next"].is_null());
}
