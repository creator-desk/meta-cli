//! The signed-in accounts a run reads and writes as: the Page (and the
//! Instagram account linked to it) through the Graph API with the Page's
//! token, and the Threads profile through the Threads API, its token renewed
//! under the family's refresh lock when it is due.

use pk_cli_auth::refresh_lock::{RefreshLock, Renewing};
use pk_cli_core::transport::{HttpRequest, HttpResponse};
use pk_cli_core::{block_on, CliError, Reason};
use pk_cli_http::BlockingTransport;

use super::{Ctx, Hosts};
use crate::config::Config;
use crate::graph::{self, Api, Which};
use crate::platform::Platform;
use crate::store::{self, FacebookSession, Store, ThreadsSession};
use crate::{now, BIN, CMD};

/// A Threads token is renewed once fewer than this many seconds are left
/// (Threads renews one only after it is a day old, and lets it live 60 days).
pub const THREADS_RENEW_WITHIN: u64 = 30 * 24 * 3600;

/// A Threads token is not renewed before it is this old.
pub const THREADS_MIN_AGE: u64 = 24 * 3600;

/// What a signed-in run borrows.
pub struct Signed {
    pub transport: BlockingTransport,
    pub store: Store,
    pub lock: RefreshLock,
    pub cfg: Config,
    pub hosts: Hosts,
}

impl Signed {
    pub fn open(ctx: &Ctx) -> Result<Signed, CliError> {
        let cfg = ctx.config()?;
        let hosts = ctx.hosts(&cfg);
        Ok(Signed {
            transport: BlockingTransport::new()?,
            store: ctx.store()?,
            lock: ctx.lock()?,
            cfg,
            hosts,
        })
    }

    /// Whether a Facebook sign-in is stored, without reading the key.
    pub fn has_facebook(&self) -> Result<bool, CliError> {
        self.store.has(store::FACEBOOK)
    }

    pub fn has_threads(&self) -> Result<bool, CliError> {
        self.store.has(store::THREADS)
    }

    /// Whether `p`'s sign-in is stored (and, for Instagram, an account was
    /// linked to the Page at sign-in), without reading the key.
    pub fn signed_in(&self, p: Platform) -> Result<bool, CliError> {
        Ok(match p {
            Platform::Facebook => self.has_facebook()?,
            Platform::Instagram => self.has_facebook()? && self.cfg.ig_user_id.is_some(),
            Platform::Threads => self.has_threads()?,
        })
    }

    pub fn not_signed_in(&self) -> CliError {
        CliError::Auth("meta is not signed in".into())
            .because(Reason::NoCredential)
            .with_remedy(format!("`{CMD} auth login`"))
    }

    fn need(&self, p: Platform) -> Result<(), CliError> {
        let stored = match p {
            Platform::Threads => self.has_threads()?,
            _ => self.has_facebook()?,
        };
        if !stored {
            let only = if p == Platform::Threads { "threads" } else { "facebook" };
            return Err(CliError::Auth(format!("meta is not signed in to {}", p.title()))
                .because(Reason::NoCredential)
                .with_remedy(format!("`{CMD} auth login --only {only}`")));
        }
        Ok(())
    }

    /// The stored Facebook sign-in, for the Page and the Instagram account
    /// the profile's settings name.
    pub fn facebook(&self) -> Result<FacebookSession, CliError> {
        self.need(Platform::Facebook)?;
        let s = self.store.facebook()?.ok_or_else(|| self.not_signed_in())?;
        same_account("facebook", "Page", Some(&s.page_id), self.cfg.page_id.as_deref())?;
        same_account(
            "facebook",
            "Instagram account",
            s.ig_user_id.as_deref(),
            self.cfg.ig_user_id.as_deref(),
        )?;
        Ok(s)
    }

    /// The Graph API with the Page's token.
    pub fn graph_page_api(&self) -> Result<(Api<'_, BlockingTransport>, FacebookSession), CliError> {
        let s = self.facebook()?;
        let api = Api::new(
            &self.transport,
            self.hosts.graph.clone(),
            s.page_token.clone(),
            Which::Graph,
        );
        Ok((api, s))
    }

    /// The Graph API with the long-lived user token.
    pub fn graph_user_api(&self) -> Result<Api<'_, BlockingTransport>, CliError> {
        let s = self.facebook()?;
        Ok(Api::new(
            &self.transport,
            self.hosts.graph.clone(),
            s.user_token.clone(),
            Which::Graph,
        ))
    }

    /// The Instagram account's id, or exit 4 when none is linked.
    pub fn ig_user(&self, s: &FacebookSession) -> Result<String, CliError> {
        s.ig_user_id.clone().ok_or_else(|| {
            CliError::NotFound(format!(
                "the Page {} has no Instagram professional account linked to it",
                s.page_name
            ))
            .with_remedy(format!(
                "link one in the Page's settings (Linked accounts), then `{CMD} auth login --only facebook`"
            ))
        })
    }

    /// The Threads API with a current token: renewed first when it is due.
    pub fn threads_api(&self) -> Result<(Api<'_, BlockingTransport>, ThreadsSession), CliError> {
        self.need(Platform::Threads)?;
        let mut s = self.store.threads()?.ok_or_else(|| self.not_signed_in())?;
        same_account(
            "threads",
            "Threads profile",
            Some(&s.user_id),
            self.cfg.threads_user_id.as_deref(),
        )?;
        if due(&s, now()) {
            s = self.renew_threads()?;
        }
        if s.expires_at.is_some_and(|at| at <= now()) {
            return Err(CliError::Auth("the Threads sign-in has expired".into())
                .because(Reason::CredentialRefused)
                .with_remedy(format!("`{CMD} auth login --only threads`")));
        }
        let api = Api::new(
            &self.transport,
            self.hosts.threads.clone(),
            s.access_token.clone(),
            Which::Threads,
        );
        Ok((api, s))
    }

    /// Renew the Threads token under the lock, unless another process did.
    pub fn renew_threads(&self) -> Result<ThreadsSession, CliError> {
        // The settings as this run read them at its start.
        let ours = |latest: &ThreadsSession| Ok(self.cfg.threads_user_id.as_deref() == Some(&latest.user_id));
        self.lock.renew(
            Renewing::For(&ours),
            || {
                self.store.threads()?.ok_or_else(|| {
                    CliError::Auth("the Threads sign-in was removed".into())
                        .because(Reason::NoCredential)
                        .with_remedy(format!("`{CMD} auth login --only threads`"))
                })
            },
            |latest| due(latest, now()),
            |latest| {
                let url = format!("{}/refresh_access_token", self.hosts.threads_root);
                let req = HttpRequest::get(url)
                    .query(&[
                        ("grant_type", "th_refresh_token".to_string()),
                        ("access_token", latest.access_token.clone()),
                    ])
                    .header("Accept", "application/json")
                    .user_agent(BIN, env!("CARGO_PKG_VERSION"));
                let resp = block_on(pk_cli_core::transport::Transport::send(&self.transport, req))?;
                if !resp.is_success() {
                    return Err(not_renewed(&resp));
                }
                let answer = pk_cli_auth::oauth::TokenResponse::parse(&resp.body)?;
                let t = now();
                let mut fresh = latest.clone();
                fresh.access_token = answer.access_token.expose().to_string();
                fresh.expires_at = answer.expires_in.map(|s| t + s);
                fresh.obtained_at = t;
                self.store.set_threads(&fresh)?;
                Ok(fresh)
            },
        )
    }
}

/// Refuse a sign-in for another account than the settings name (a config
/// restored after another sign-in, for one: CHANGELOG, Rolling back to 0.1).
/// Every call with a sign-in checks first, since `auth status` shows the
/// settings' account and a post goes to the sign-in's.
fn same_account(only: &str, what: &str, signed_in: Option<&str>, named: Option<&str>) -> Result<(), CliError> {
    if signed_in == named {
        return Ok(());
    }
    Err(CliError::Auth(format!(
        "the stored sign-in is for {what} {}, and the profile's settings name {}",
        signed_in.unwrap_or("none"),
        named.unwrap_or("none")
    ))
    .because(Reason::AccountMismatch)
    .with_remedy(format!(
        "`{CMD} auth login --only {only}`, to the account this profile is for"
    )))
}

/// Why Threads did not renew a token: one it refuses needs a new sign-in,
/// which does nothing for a blocked account.
fn not_renewed(resp: &HttpResponse) -> CliError {
    let e = graph::api_error(Which::Threads, resp);
    if graph::is_blocked(&e) || !(e.is_auth() || resp.status == 400) {
        return e;
    }
    CliError::Auth(format!("Threads did not renew the sign-in: {}", e.message()))
        .because(Reason::CredentialRefused)
        .with_remedy(format!("`{CMD} auth login --only threads`"))
}

/// Whether a Threads token should be renewed now: a day old at least, and
/// within [`THREADS_RENEW_WITHIN`] of expiring.
pub fn due(s: &ThreadsSession, now: u64) -> bool {
    let old_enough = now.saturating_sub(s.obtained_at) >= THREADS_MIN_AGE;
    let near = s
        .expires_at
        .is_some_and(|at| at > now && at - now <= THREADS_RENEW_WITHIN);
    old_enough && near
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(obtained: u64, expires: Option<u64>) -> ThreadsSession {
        ThreadsSession {
            access_token: "synthetic".into(),
            expires_at: expires,
            user_id: "1".into(),
            username: None,
            scopes: vec![],
            obtained_at: obtained,
        }
    }

    /// A command still running when its profile is removed stores nothing: the
    /// renewal finds the sign-in gone. One signed in to another account
    /// meanwhile is not renewed or used.
    #[test]
    fn a_renewal_never_brings_back_a_sign_in_or_takes_anothers() {
        use pk_cli_auth::vault::{MemoryKeys, Vault};
        let dir = std::env::temp_dir().join(format!("meta-renew-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = super::super::test_ctx(&dir, "work");
        let vault = Vault::new(MemoryKeys::new(), dir.join("vault"));
        let store = Store::with_vault(vault).for_profile(Some(ctx.profile().unwrap().storage()));
        let mut old = s(1, Some(now() + 3600));
        assert!(due(&old, now()));
        old.access_token = "synthetic-old".into();
        store.set_threads(&old).unwrap();
        let cfg = Config {
            threads_user_id: Some("1".into()),
            ..Config::default()
        };
        let signed = Signed {
            transport: BlockingTransport::new().unwrap(),
            store: store.clone(),
            lock: RefreshLock::at(dir.join("token-refresh.lock")),
            cfg,
            hosts: ctx.hosts(&Config::default()),
        };
        old.user_id = "2".into();
        store.set_threads(&old).unwrap();
        let e = signed.renew_threads().unwrap_err();
        assert_eq!(e.reason(), Some(Reason::AccountMismatch));
        assert!(store.delete(store::THREADS).unwrap());
        assert_eq!(signed.renew_threads().unwrap_err().reason(), Some(Reason::NoCredential));
        assert!(store.vault().names().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_renewal_refused_by_a_block_asks_for_no_sign_in() {
        let said = |body: &str| not_renewed(&HttpResponse::new(400, body));
        let blocked = said(include_str!("../../tests/fixtures/threads/error-access-blocked.json"));
        assert!(graph::is_blocked(&blocked), "{blocked}");
        assert!(!blocked.to_string().contains("auth login"), "{blocked}");
        let expired = said(include_str!("../../tests/fixtures/graph/error-expired-token.json"));
        assert_eq!(expired.reason(), Some(Reason::CredentialRefused));
        assert!(expired.to_string().contains("auth login --only threads"), "{expired}");
        assert_eq!(not_renewed(&HttpResponse::new(503, "")).exit_code(), 5);
    }

    #[test]
    fn a_token_is_renewed_when_a_day_old_and_within_thirty_days() {
        let day = 24 * 3600;
        let now = 100 * day;
        assert!(!due(&s(now - 3600, Some(now + 10 * day)), now), "too young");
        assert!(!due(&s(now - 2 * day, Some(now + 40 * day)), now), "far from expiry");
        assert!(due(&s(now - 31 * day, Some(now + 29 * day)), now));
        assert!(!due(&s(now - 61 * day, Some(now - 1)), now), "already expired");
        assert!(!due(&s(now - 2 * day, None), now), "no lifetime known");
    }
}
