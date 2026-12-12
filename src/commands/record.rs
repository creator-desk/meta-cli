//! A secret stored in the vault and what the config records about it, kept
//! together: when the second step fails, the first is put back.

use pk_cli_auth::refresh_lock::RefreshLock;
use pk_cli_auth::vault::Held;
use pk_cli_core::CliError;
use pk_cli_secrets::Secret;

use super::Ctx;
use crate::config::Config;
use crate::store::Store;

/// Store a secret in `name` with `put`, then `record` it in the config.
///
/// `put` runs under the refresh lock, once the profile is checked to be
/// still there; `signin` gives it a sign-in's longer wait and errors.
/// `record` runs in [`Ctx::update_config`]. When that fails (the config's
/// lock stays held, the profile is gone, `record` refuses), the entry is put
/// back as it was, so a new secret is never left beside the old record, but
/// only while it still holds what this run wrote.
pub fn store_and_record<R>(
    ctx: &Ctx,
    store: &Store,
    lock: &RefreshLock,
    name: &str,
    signin: bool,
    put: impl FnOnce() -> Result<(), CliError>,
    record: impl FnOnce(&mut Config) -> Result<R, CliError>,
) -> Result<R, CliError> {
    let write = || {
        ctx.check_profile()?;
        // One that is lost has nothing to put back. A key that was not given is
        // an error: the entry may be fine.
        let before = match store.held(name)? {
            Held::Is(old) => Some(old),
            Held::Nothing | Held::Lost(_) => None,
        };
        put()?;
        Ok((before, store.secret(name)?))
    };
    let (before, written) = if signin {
        lock.store_signin(write)?
    } else {
        lock.hold(write)?
    };
    ctx.update_config(record).inspect_err(|_| {
        match lock.hold(|| put_back(ctx, store, name, before.as_ref(), written.as_ref())) {
            Ok(true) => {
                ctx.note("warning: what was just stored in the vault is taken back, as it could not be recorded")
            }
            Ok(false) => {}
            Err(undo) => ctx.note(format!(
                "warning: what was just stored in the vault is not recorded in the config, and was not taken back: {}",
                undo.message()
            )),
        }
    })
}

/// Put the entry back as it was before this run; `false` when it no longer
/// holds what this run wrote. An entry of a profile that is gone is removed
/// rather than restored.
fn put_back(
    ctx: &Ctx,
    store: &Store,
    name: &str,
    before: Option<&Secret>,
    written: Option<&Secret>,
) -> Result<bool, CliError> {
    if store.secret(name)?.as_ref().map(Secret::expose) != written.map(Secret::expose) {
        return Ok(false);
    }
    let owned = match ctx.config_file() {
        Ok(file) => ctx.name_now(&file).is_ok(),
        Err(_) => true,
    };
    match before {
        Some(old) if owned => store.set_secret(name, old)?,
        _ => {
            store.delete(name)?;
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::test_ctx;
    use crate::store::THREADS;
    use pk_cli_auth::vault::{MemoryKeys, Vault};

    fn secret(s: &str) -> Secret {
        Secret::new(s.to_string())
    }

    fn held(store: &Store) -> Option<String> {
        store.secret(THREADS).unwrap().map(|s| s.expose().to_string())
    }

    /// `record` fails after running `meanwhile`; what the entry holds then.
    fn after_failure(dir: &str, old: Option<&str>, meanwhile: impl Fn(&Ctx, &Store)) -> Option<String> {
        let dir = std::env::temp_dir().join(format!("meta-record-{dir}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = test_ctx(&dir, "work");
        let vault = Vault::new(MemoryKeys::new(), dir.join("vault"));
        let store = Store::with_vault(vault).for_profile(Some(ctx.profile().unwrap().storage()));
        if let Some(old) = old {
            store.set_secret(THREADS, &secret(old)).unwrap();
        }
        let lock = RefreshLock::at(dir.join("token-refresh.lock"));
        let e = store_and_record(
            &ctx,
            &store,
            &lock,
            THREADS,
            true,
            || store.set_secret(THREADS, &secret("new")),
            |_| -> Result<(), CliError> {
                meanwhile(&ctx, &store);
                Err(CliError::Other("not recorded".into()))
            },
        )
        .unwrap_err();
        assert!(e.message().contains("not recorded"), "{e}");
        let now = held(&store);
        let _ = std::fs::remove_dir_all(&dir);
        now
    }

    #[test]
    fn a_secret_that_is_not_recorded_is_taken_back() {
        assert_eq!(after_failure("old", Some("old"), |_, _| ()).as_deref(), Some("old"));
        assert_eq!(after_failure("none", None, |_, _| ()), None);
    }

    #[test]
    fn one_another_command_stored_since_is_left() {
        let other = |_: &Ctx, s: &Store| s.set_secret(THREADS, &secret("theirs")).unwrap();
        assert_eq!(after_failure("theirs", Some("old"), other).as_deref(), Some("theirs"));
    }

    /// A key that is not given stops it before anything is written: the entry
    /// it would replace may be fine. One that does not read is replaced.
    #[test]
    fn a_key_that_is_not_given_writes_nothing_and_a_lost_entry_is_replaced() {
        use pk_cli_auth::vault::Refusal;
        let dir = std::env::temp_dir().join(format!("meta-record-held-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = test_ctx(&dir, "work");
        let keys = std::sync::Arc::new(MemoryKeys::new());
        let afresh = || {
            let vault = Vault::new(keys.clone(), dir.join("vault"));
            Store::with_vault(vault).for_profile(Some(ctx.profile().unwrap().storage()))
        };
        afresh().set_secret(THREADS, &secret("old")).unwrap();
        let lock = RefreshLock::at(dir.join("token-refresh.lock"));
        for how in Refusal::ALL {
            keys.refuse(how);
            let store = afresh();
            assert!(store.before_signin().unwrap_err().key_not_given(), "{how:?}");
            let put = || panic!("written");
            let e = store_and_record(&ctx, &store, &lock, THREADS, false, put, |_| Ok(())).unwrap_err();
            assert!(e.key_not_given(), "{how:?}: {e}");
        }
        keys.reconnect();
        let store = afresh();
        assert_eq!(held(&store).as_deref(), Some("old"));
        for f in std::fs::read_dir(dir.join("vault")).unwrap().flatten() {
            if f.path().extension().is_some_and(|x| x == "pkv") {
                std::fs::write(f.path(), b"PKV1 damaged").unwrap();
            }
        }
        let put = || store.set_secret(THREADS, &secret("new"));
        store_and_record(&ctx, &store, &lock, THREADS, true, put, |_| Ok(())).unwrap();
        assert_eq!(held(&store).as_deref(), Some("new"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_of_a_profile_removed_meanwhile_is_not_restored() {
        // Written as another process would have, between the two locks.
        let gone = |c: &Ctx, _: &Store| c.store_cfg.save(&Config::default()).unwrap();
        assert_eq!(after_failure("gone", Some("old"), gone), None);
    }
}
