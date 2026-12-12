//! `meta profiles list|add|rename|remove|adopt|leftovers` (cli-common's
//! `ProfilesCommand`), and what meta keeps for a profile.
//!
//! A profile is one account: a Facebook Page with its Instagram account,
//! a Threads profile, the apps they sign in through and the R2 bucket. Its
//! settings are `profiles.<name>` in the config ([`Account`]) and its
//! secrets the vault entries `<storage name>/<entry>` ([`store::ENTRIES`]),
//! which a rename does not move. The sign-in meta kept before it had profiles is the same entries under their
//! bare names and the account fields at the top of the config; `adopt`
//! names it without moving anything, so no keychain item changes.

use pk_cli_auth::profile::{remove_vault_leftover, vault_leftovers};
use pk_cli_auth::refresh_lock::RefreshLock;
use pk_cli_auth::vault::Vault;
use pk_cli_config::profile::command::{self, update_in, Change, DropEntry, ProfileHost, ProfilesCommand};
use pk_cli_config::profile::leftovers::{Leftover, Leftovers, LeftoversArgs};
use pk_cli_config::profile::{DefaultHelp, Profiles, StoredProfile};
use pk_cli_config::ConfigStore;
use pk_cli_core::CliError;

use super::Ctx;
use crate::config::{Account, Config};
use crate::store::{self, ENTRIES};
use crate::BIN;

pub fn run(ctx: &Ctx, cmd: &ProfilesCommand) -> Result<(), CliError> {
    let vault = store::open_vault()?;
    let host = Host {
        config: &ctx.store_cfg,
        vault: &vault,
        lock: ctx.lock()?,
    };
    command::run(cmd, &host, &ctx.common)?;
    if matches!(cmd, ProfilesCommand::Add { .. }) && host.unadopted()? {
        ctx.note(format!(
            "note: the sign-in meta kept before it had profiles is still here and no profile uses it; \
             `{BIN} profiles adopt <NAME>` names it, under a name not in use"
        ));
    }
    Ok(())
}

/// The `profiles` command's view of meta: the profiles in its config, and
/// each one's vault entries.
pub struct Host<'a> {
    pub config: &'a ConfigStore,
    pub vault: &'a Vault,
    /// The lock a token's renewal and every sign-in write take, so a removal
    /// comes after one in flight and takes what it stored.
    pub lock: RefreshLock,
}

impl Host<'_> {
    /// Whether the pre-profiles sign-in is there and no profile adopted it.
    /// Reads no keychain item.
    fn unadopted(&self) -> Result<bool, CliError> {
        Ok(self.load()?.legacy_owner().is_none() && self.legacy_credential()?.is_some())
    }
}

impl ProfileHost for Host<'_> {
    type Help = DefaultHelp;

    fn bin(&self) -> &str {
        BIN
    }

    fn load(&self) -> Result<Profiles, CliError> {
        Ok(self.config.load::<Config>()?.profiles)
    }

    fn save(&self, profiles: &Profiles) -> Result<(), CliError> {
        self.config.update(|cfg: &mut Config| {
            cfg.profiles = profiles.clone();
            Ok(())
        })
    }

    fn update(&self, change: Change<'_>) -> Result<(), CliError> {
        update_in(self.config, |cfg: &mut Config| &mut cfg.profiles, change)
    }

    /// By name, so it needs no vault key: a lost one must not keep a profile
    /// from being removed. Each step is safe to run again, and the profile stays
    /// in the config until all are done, so a run after a failure finishes.
    fn remove_data(&self, gone: &StoredProfile, drop_entry: DropEntry<'_>) -> Result<(), CliError> {
        let delete = || {
            self.vault.remove_entries(gone.storage(), &ENTRIES)?;
            if gone.legacy_credential().is_none() {
                return Ok(());
            }
            // The adopted sign-in: the account fields still at the top of the
            // config, the copy kept for a rollback, which names the account
            // too, then its bare entries.
            self.config.update(|cfg: &mut Config| {
                if cfg.profiles.holder(gone).is_ok() {
                    cfg.set_account(Account::default());
                }
                Ok(())
            })?;
            crate::config::remove_pre_profiles(self.config)?;
            for e in ENTRIES {
                self.vault.delete(e)?;
            }
            Ok(())
        };
        self.lock.forget_then(delete, drop_entry)
    }

    /// The vault's entries: meta keeps nothing else for a profile.
    fn leftovers(&self, args: &LeftoversArgs, found: &mut Leftovers) -> Result<(), CliError> {
        vault_leftovers(self.vault, args, &[], found)
    }

    fn remove_leftover(&self, left: &Leftover) -> Result<(), CliError> {
        self.lock
            .forget(|| {
                remove_vault_leftover(self.vault, left)?;
                self.vault.clear_if_empty()
            })
            .map(drop)
    }

    fn leftovers_failure(&self, e: CliError) -> CliError {
        store::remedied(e, self.vault.dir())
    }

    /// The first of meta's entries ([`ENTRIES`]: `facebook-session`, then
    /// `threads-session`, `app-secret`, `threads-app-secret`,
    /// `r2-credentials`) stored under its bare name, the way meta kept them
    /// before profiles. `Vault::contains` looks for the entry's file and
    /// reads no keychain item, so this never raises a dialog.
    fn legacy_credential(&self) -> Result<Option<String>, CliError> {
        for e in ENTRIES {
            if self.vault.contains(e)? {
                return Ok(Some(e.to_string()));
            }
        }
        Ok(None)
    }
}

/// Whether any profile, or the pre-profiles sign-in (adopted or not), still
/// keeps an entry in the vault. Looks for the entries' files and reads no
/// keychain item. An entry nobody points to is not seen
/// (`Vault::clear_if_empty` counts those too).
pub fn anything_kept(cfg: &Config, vault: &Vault) -> Result<bool, CliError> {
    let mut prefixes = vec![String::new()];
    for name in cfg.profiles.names() {
        if cfg.profiles.legacy_credential(name).is_none() {
            prefixes.push(cfg.profiles.stored(name)?.storage().entry(""));
        }
    }
    for p in &prefixes {
        for e in ENTRIES {
            if vault.contains(&format!("{p}{e}"))? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pk_cli_auth::vault::MemoryKeys;
    use pk_cli_config::profile::ProfileName;
    use pk_cli_secrets::Secret;
    use std::path::PathBuf;
    use std::sync::Arc;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("meta-profiles-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn name(s: &str) -> ProfileName {
        ProfileName::parse(s).unwrap()
    }

    fn put(vault: &Vault, entry: &str) {
        vault.put(entry, &Secret::new(format!("synthetic {entry}"))).unwrap();
    }

    #[test]
    fn legacy_is_found_by_its_bare_entries_without_reading_the_key() {
        let dir = tmp("legacy");
        let keys = Arc::new(MemoryKeys::new());
        let vault = Vault::new(keys.clone(), dir.join("vault"));
        let config = ConfigStore::new(BIN)
            .with_override(Some(dir.join("config.json")))
            .with_lock_dir(&dir);
        let host = Host {
            config: &config,
            vault: &vault,
            lock: RefreshLock::at(dir.join("token-refresh.lock")),
        };
        assert_eq!(host.legacy_credential().unwrap(), None);
        // A profile's own entries are not the pre-profiles sign-in.
        put(&vault, "work/facebook-session");
        assert_eq!(host.legacy_credential().unwrap(), None);
        put(&vault, store::THREADS);
        // A fresh vault value over the same files: what `adopt` runs with.
        let fresh_keys = Arc::new(MemoryKeys::new());
        let fresh = Vault::new(fresh_keys.clone(), dir.join("vault"));
        let host = Host {
            config: &config,
            vault: &fresh,
            lock: RefreshLock::at(dir.join("token-refresh.lock")),
        };
        assert_eq!(host.legacy_credential().unwrap().as_deref(), Some(store::THREADS));
        assert_eq!(fresh_keys.reads(), 0, "looking reads no keychain item");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Profiles `work` and the adopted `home` in a directory of the test's own,
    /// each with two entries.
    fn both(dir: &std::path::Path, keys: &Arc<MemoryKeys>) -> (ConfigStore, Vault, StoredProfile, StoredProfile) {
        let vault = Vault::new(keys.clone(), dir.join("vault"));
        let config = ConfigStore::new(BIN)
            .with_override(Some(dir.join("config.json")))
            .with_lock_dir(dir);
        let mut cfg = Config {
            page_id: Some("100000000000001".into()),
            ..Config::default()
        };
        cfg.profiles.add(name("work"));
        cfg.profiles.adopt_legacy(name("home"), store::FACEBOOK).unwrap();
        config.save(&cfg).unwrap();
        let stored = |n| cfg.profiles.stored(&name(n)).unwrap();
        let (work, home) = (stored("work"), stored("home"));
        for e in [store::FACEBOOK, store::R2] {
            put(&vault, &work.storage().entry(e));
            put(&vault, e);
        }
        (config, vault, work, home)
    }

    fn run_as(host: &Host<'_>, cmd: ProfilesCommand) -> Result<(), CliError> {
        let common = pk_cli_core::CommonArgs {
            json: true,
            quiet: true,
            ..Default::default()
        };
        command::run(&cmd, host, &common)
    }

    fn remove(host: &Host<'_>, name: &str) -> Result<(), CliError> {
        run_as(
            host,
            ProfilesCommand::Remove {
                name: name.into(),
                force: true,
            },
        )
    }

    #[test]
    fn a_rename_moves_nothing_and_a_removal_takes_the_profiles_own() {
        let dir = tmp("rename");
        let keys = Arc::new(MemoryKeys::new());
        let (config, vault, work, _) = both(&dir, &keys);
        let host = Host {
            config: &config,
            vault: &vault,
            lock: RefreshLock::at(dir.join("token-refresh.lock")),
        };
        let before = vault.names().unwrap();
        for (from, to) in [("work", "job"), ("home", "house")] {
            run_as(
                &host,
                ProfilesCommand::Rename {
                    from: from.into(),
                    to: to.into(),
                },
            )
            .unwrap();
        }
        assert_eq!(vault.names().unwrap(), before);
        let job = host.load().unwrap().stored(&name("job")).unwrap();
        assert_eq!(job.storage(), work.storage());

        // With the key lost, as with it there.
        let lost = Vault::new(MemoryKeys::new(), dir.join("vault"));
        let host = Host {
            config: &config,
            vault: &lost,
            lock: RefreshLock::at(dir.join("token-refresh.lock")),
        };
        remove(&host, "job").unwrap();
        assert_eq!(vault.names().unwrap(), vec![store::FACEBOOK, store::R2]);
        assert!(config.load::<Config>().unwrap().page_id.is_some());
        remove(&host, "house").unwrap();
        assert!(vault.names().unwrap().is_empty());
        let after: Config = config.load().unwrap();
        assert!(after.page_id.is_none() && after.profiles.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A removal of the adopted profile that fails partway (the keychain out of
    /// reach) keeps it listed and finishes when run again. The copy kept for a
    /// rollback goes with the account.
    #[test]
    fn removing_the_adopted_profile_resumes_after_a_failure() {
        let dir = tmp("remove-resume");
        let keys = Arc::new(MemoryKeys::new());
        let (config, vault, work, _) = both(&dir, &keys);
        let backup = dir.join("config.json.pre-profiles");
        crate::config::backup_pre_profiles(&config, &config.load().unwrap()).unwrap();
        let kept: Config = serde_json::from_slice(&std::fs::read(&backup).unwrap()).unwrap();
        assert_eq!(kept.page_id.as_deref(), Some("100000000000001"));
        assert!(kept.profiles.is_empty(), "0.1 wrote none");
        let host = Host {
            config: &config,
            vault: &vault,
            lock: RefreshLock::at(dir.join("token-refresh.lock")),
        };
        keys.cut_off();
        assert!(remove(&host, "home").is_err());
        assert!(host.load().unwrap().contains(&name("home")));
        keys.reconnect();
        // An entry that is gone already is no obstacle.
        vault.delete(store::FACEBOOK).unwrap();
        remove(&host, "home").unwrap();
        assert!(!backup.exists());
        assert_eq!(host.load().unwrap().names().count(), 1);
        let left = vault.names().unwrap();
        assert!(left.len() == 2 && left.iter().all(|e| e.starts_with(work.storage().as_str())));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// With the lock another process's, the entries go and the profile stays
    /// listed, so the same command finishes it.
    #[test]
    fn a_removal_without_the_lock_keeps_the_profile_listed() {
        let dir = tmp("remove-lock");
        let keys = Arc::new(MemoryKeys::new());
        let (config, vault, _, _) = both(&dir, &keys);
        let lock = RefreshLock::at(dir.join("token-refresh.lock"));
        let host = Host {
            config: &config,
            vault: &vault,
            lock: lock.clone().wait_at_most(std::time::Duration::from_millis(50)),
        };
        let e = lock.hold(|| Ok(remove(&host, "work"))).unwrap().unwrap_err();
        assert_eq!(e.exit_code(), 5);
        assert_eq!(vault.names().unwrap().len(), 2);
        assert!(host.load().unwrap().contains(&name("work")));
        remove(&host, "work").unwrap();
        assert!(!host.load().unwrap().contains(&name("work")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What no profile has is listed and removed alone, and an unadopted 0.1
    /// sign-in is no leftover.
    #[test]
    fn leftovers_are_the_entries_no_profile_has() {
        let dir = tmp("leftovers");
        let keys = Arc::new(MemoryKeys::new());
        let (config, vault, work, _) = both(&dir, &keys);
        config
            .update(|c: &mut Config| Ok(c.profiles.remove(&name("work"))))
            .unwrap();
        config
            .update(|c: &mut Config| Ok(c.profiles.remove(&name("home"))))
            .unwrap();
        let host = Host {
            config: &config,
            vault: &vault,
            lock: RefreshLock::at(dir.join("token-refresh.lock")),
        };
        let mut found = Leftovers::new(BIN, &host.load().unwrap()).unwrap();
        host.leftovers(&LeftoversArgs::default(), &mut found).unwrap();
        let left = found.list().leftovers;
        assert_eq!(left.len(), 1);
        assert_eq!((&left[0].storage_name, left[0].entries), (work.storage(), 2));
        host.remove_leftover(&left[0]).unwrap();
        assert_eq!(vault.names().unwrap(), vec![store::FACEBOOK, store::R2]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
