//! Local setup evidence only. Never refresh a sign-in or contact a provider.
use super::Ctx;
use pk_cli_core::{output, CliError};
use serde::Serialize;

pub fn run(ctx: &Ctx) -> Result<(), CliError> {
    let cfg = ctx.config()?;
    let store = ctx.store()?;
    let fb = store.facebook()?;
    let th = store.threads()?;
    let mut steps = vec![
        Step::new(
            "facebook_app",
            Some(cfg.app_id.is_some() && store.has(crate::store::APP_SECRET)?),
            "Configure the Facebook app and secret",
        ),
        Step::new(
            "page",
            Some(
                fb.as_ref()
                    .is_some_and(|s| Some(&s.page_id) == cfg.page_id.as_ref() && s.ig_user_id == cfg.ig_user_id),
            ),
            format!("Run {} auth login --only facebook and select the Page", crate::CMD),
        ),
        Step::new(
            "instagram",
            fb.as_ref()
                .map(|s| s.ig_user_id.is_some() && s.ig_user_id == cfg.ig_user_id),
            "Link a professional Instagram account to the Page and sign in again",
        ),
    ];
    for scope in crate::app::FACEBOOK_SCOPES {
        steps.push(Step::new(
            scope.name,
            fb.as_ref().map(|s| s.scopes.iter().any(|v| v == scope.name)),
            format!(
                "Enable this permission and repeat {} auth login --only facebook",
                crate::CMD
            ),
        ));
    }
    steps.extend([
        Step::new(
            "threads_app",
            Some(cfg.threads_app_id.is_some() && store.has(crate::store::THREADS_APP_SECRET)?),
            "Configure the Threads app and secret",
        ),
        Step::new(
            "threads_tester",
            None,
            "Check and accept the Threads tester invitation if required",
        ),
        Step::new(
            "threads",
            Some(th.as_ref().is_some_and(|s| {
                Some(&s.user_id) == cfg.threads_user_id.as_ref() && s.expires_at.is_none_or(|at| at > crate::now())
            })),
            format!("Run {} auth login --only threads", crate::CMD),
        ),
        Step::new(
            "hosting",
            Some(cfg.r2.is_some() && store.has(crate::store::R2)?),
            "Configure R2 or supply a hosted video URL",
        ),
    ]);
    for scope in crate::app::THREADS_SCOPES {
        let grant = th
            .as_ref()
            .filter(|s| !s.scopes.is_empty())
            .map(|s| s.scopes.iter().any(|v| v == scope.name));
        let mut step = Step::new(
            scope.name,
            grant,
            if grant.is_none() {
                "Check this permission in the Threads app dashboard".to_string()
            } else {
                format!(
                    "Enable this permission and repeat {} auth login --only threads",
                    crate::CMD
                )
            },
        );
        step.optional = grant.is_none();
        steps.push(step);
    }
    emit(ctx, Report { steps })
}

#[derive(Serialize)]
struct Step {
    id: &'static str,
    done: Option<bool>,
    action: String,
    optional: bool,
}

impl Step {
    fn new(id: &'static str, done: Option<bool>, action: impl Into<String>) -> Self {
        Self {
            id,
            done,
            action: action.into(),
            optional: matches!(id, "threads_tester" | "hosting"),
        }
    }
}

struct Report {
    steps: Vec<Step>,
}

impl Report {
    fn next(&self) -> Option<&Step> {
        self.steps.iter().find(|s| !s.optional && s.done != Some(true))
    }
    fn document(&self) -> serde_json::Value {
        let next = self.next();
        serde_json::json!({"platform":"meta","steps":self.steps,"next":next.map(|s|&s.action),"next_id":next.map(|s|s.id)})
    }
}

fn emit(ctx: &Ctx, report: Report) -> Result<(), CliError> {
    output::emit(ctx.json(), "setup-check", report.document(), |_| {
        for step in &report.steps {
            let state = match step.done {
                Some(true) => "done",
                Some(false) => "missing",
                None => "unknown",
            };
            let note = if step.optional { " (optional)" } else { "" };
            println!("{state}  {}{note}", step.id);
            if step.optional && step.done != Some(true) {
                println!("  {}", step.action);
            }
        }
        if let Some(next) = report.next() {
            println!("Next ({}): {}", next.id, next.action);
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn next_skips_optional_steps() {
        let mut manual = Step::new("manual", None, "check invitation");
        manual.optional = true;
        let mut report = Report {
            steps: vec![manual, Step::new("login", Some(false), "sign in")],
        };
        assert_eq!(report.document()["next_id"], "login");
        report.steps[1].done = Some(true);
        assert!(report.document()["next"].is_null());
    }
}
