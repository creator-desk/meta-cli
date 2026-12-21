# Changelog

## Unreleased

- `comments reply` on Threads waits, up to a minute, until Threads has the reply ready before it
  publishes it. Published at once, Threads could answer "The media with id … cannot be found", and
  the reply was not sent.
- `auth key --help` and the README's `key_not_read` row say what to run and what to answer, without "at the screen".
- Release: every shipped binary (each target's, the x86_64 macOS slice included) and what each
  tarball holds are searched for the tests' variable names before anything is published; a match
  stops the release.
- The repository is now `creator-desk/meta-cli`: `self-update` reads its releases there, and
  `Cargo.toml` and the pages in `docs/` link there.
- The tests' key store, a file, and their test hosts and poll times
  (`META_KEYCHAIN_SERVICE`, `META_TEST_ROOT`, `META_TEST_POLL_MS`) are in a build
  with the cargo feature `test-keys` alone. A release build has none of them, so
  no variable can move its vault or its hosts. `make smoke` checks a plain build
  for them.

## 0.2.0

### Changed: `--profile <NAME>` is required

- Every command that touches an account or its credentials now needs
  `--profile <NAME>`: `auth login|status|logout|set-app|key`, `accounts
  list`, `posts list|get|create|publish|reschedule|delete`, `comments
  list|unanswered|reply`, `api`, `hosting set-r2|status|unset`, and `config
  set|unset` of `app_id`, `threads_app_id`, `config_id` and `page`. There is
  no default profile, no environment variable and no config value that picks
  one, and a lone profile is never picked. Without the flag the command exits
  2 listing the profiles, before any vault or network work. Callers (scripts,
  schedulers, skills) must pass it.
- Needing no profile: `--help`, `--version`, `info`, `profiles …`,
  `completions`, `self-update`, `config path`. `registration` and `config
  show` take one optionally; `config set|unset` of `graph_version`,
  `redirect_page` and `port` (this machine's) too.
- `--platform` and the `page` setting still pick the Page or account within
  a profile.
- `info` no longer reports `app_configured`, `threads_app_configured` or
  `hosting_configured`: they are a profile's (`auth status`, `registration
  --profile <NAME>`, `hosting status`).
- `registration` reports `app_configured` and `threads_app_configured` only
  with `--profile <NAME>`, with `profile` beside them. Without it the keys are
  absent, which does not mean "not configured".
- `auth logout --forget` removes the profile's sign-ins, app secrets and R2
  token, and the vault's key only once no entry at all is left in the vault,
  one that no profile points to included (`key_removed` in its JSON).
- `error.reason` of a keychain dialog that was denied or could not be shown is
  `key_not_read`. `credential_unreadable` means a damaged entry alone.
  `auth status --check`, `hosting status --check`, `posts list`, `accounts
  list` and `comments unanswered` then fail with it, or with
  `keychain_unreachable` (exit 5). They called each sign-in not valid, or
  listed each platform as failed, exit 0.
- Messages that name a command include the profile
  (`meta --profile work auth login`).
- A stored sign-in for another account than the profile's settings name is not
  used: the command is exit 3, `reason: account_mismatch`, or names the
  platform it left out of a list, and `auth status --check` finds it
  too. 0.1 showed the one and posted to the other.

### Added

- `meta profiles list|add|rename|remove|adopt|leftovers` (cli-common v0.56.0).
  A profile's settings are `profiles.<name>` in the config; its secrets are
  vault entries `<storage name>/…` under the vault's one Keychain item, so a new
  profile adds no Keychain item. The storage name is drawn when the profile is
  added and never changes: a rename is one config write, also while a command
  runs, and a new profile never finds what an earlier one of its name left.
  `profiles leftovers` lists that, and `--remove <STORAGE_NAME>` deletes it.
- `auth login`, `auth set-app --stdin` and `hosting set-r2 --stdin` check that
  the result can be stored before they open the browser or read the secret.
- A development build of 0.2 from before this one keeps its profiles where they
  are, and refuses the config once this one added or renamed a profile.

### Upgrading from 0.1

The sign-in 0.1 kept stays where it is. After installing, name it once:

```sh
meta profiles adopt <NAME>
meta --profile <NAME> auth status --check
```

Nothing is moved or renamed, so the Keychain asks for nothing new. The
adopted profile reads the old top-level settings until its first change moves
them under its name.

### Rolling back to 0.1

meta 0.1 reads the account settings (app ids, Page, Instagram and Threads
ids, R2 bucket) at the top of `~/.config/meta/config.json`. It knows no
`profiles` section and drops it the first time it writes the file, and every
profile's settings are in that section. So before running 0.1, save the file,
then put 0.1's own back:

```sh
test ! -e ~/.config/meta/config.json.profiles &&
  cp ~/.config/meta/config.json ~/.config/meta/config.json.profiles &&
  cp ~/.config/meta/config.json.pre-profiles ~/.config/meta/config.json
```

Run a second time, this changes nothing: it stops when `config.json.profiles`
is there. Then install 0.1, and run these two before anything else:

```text
meta accounts list
meta auth status --json
```

0.1 and the adopted profile share one stored sign-in, and the restored file
may name the account of an earlier one. `accounts list` shows the accounts the
sign-in is for, which is where a post goes. `auth status` shows the ones the
file names, also with `--check`: 0.1 does not compare them. If the ids differ,
one is missing, or they are not the accounts you want, run `meta auth login`
before you post.

- `config.json.pre-profiles` is what 0.1 last left. meta writes it just
  before the adopted profile's first change moves those settings under its
  name. If there is none, the last `cp` says so, and `config.json` stays as
  it is. If the adopted profile has changed nothing yet, 0.1's settings are
  still in it, and 0.1 works.
- There is also no copy after `auth logout --forget` or `profiles remove` of
  the adopted profile, even if you set it up again since, nor when no 0.1 was
  here before. 0.1 then finds no account settings: run `auth set-app`, `auth
  login` and `hosting set-r2` in 0.1.
- What was changed for the adopted profile or this machine since the copy, with `config
  set|unset`, `auth set-app`, `auth login`, `auth logout` or `hosting
  set-r2|unset`, is not in the restored file. Do it again in 0.1, `auth
  set-app` before `auth login`.
- The vault entries are not moved. 0.1 uses the adopted profile's, and does
  not see an added profile's, `<storage name>/…`. Do not run `auth logout --forget`
  in 0.1: it empties the whole vault, every profile's entries included.

#### Getting the profiles back

After upgrading again, before any other `meta` command and instead of
`profiles adopt`:

```sh
test -e ~/.config/meta/config.json.profiles &&
  { grep -q '"profiles" *:' ~/.config/meta/config.json ||
    cp ~/.config/meta/config.json ~/.config/meta/config.json.pre-profiles; } &&
  mv ~/.config/meta/config.json.profiles ~/.config/meta/config.json
```

Run a second time, this changes nothing: `config.json.profiles` is gone. The
`cp` keeps what 0.1 left last, for another rollback; it is skipped when 0.1
wrote nothing and the file is still this version's, with its `profiles`. The
`mv` brings back every profile, and which one adopted the older sign-in. Then,
before anything else, for each profile:

```text
meta --profile <NAME> auth status --check
```

If someone signed in to another account in 0.1, the restored file still names
the one before. The check compares the two, and is exit 3 with `reason:
account_mismatch` when they differ. No other command uses that sign-in
either, so nothing is posted to the wrong account. `meta --profile <NAME> auth
login` then signs in to the right one. What else was changed in
0.1 is not in the file either, so do it again for the adopted profile:

- `config set|unset`, `auth set-app` (before `auth login`) and `hosting
  set-r2|unset`, with `--profile <NAME>`;
- `auth logout`: run `auth login` again if you want the sign-in back;
- `auth logout --forget`: every profile needs `auth set-app`, `auth login`
  and `hosting set-r2` again.

If no profile had adopted 0.1's sign-in, `meta profiles adopt <NAME>` still
names one made in 0.1, but its settings are only in `config.json.pre-profiles`:
set them with `auth set-app`, `auth login` and `hosting set-r2`.

Both copies name your accounts. meta never deletes `config.json.profiles`:
delete it if you stay on 0.1. `config.json.pre-profiles` goes with `auth
logout --forget` or `profiles remove` of the adopted profile; with none,
delete it yourself.

### Other

- cli-common v0.56.0, from v0.46.0.
- Every config write is one locked read-modify-write, so two commands at once
  both land. A command that waits 10 s for the lock
  (`~/.config/meta/config.json.lock`) is exit 5, with the config unchanged. A
  profile removed while a command runs is not written to, also when one of its
  name is added again: the command is exit 1 and stores no sign-in or secret
  for it. A rename meanwhile is followed. A sign-in, app
  secret or R2 token that cannot be recorded in the config is taken back, so
  it never sits beside another account's settings.
- `profiles add` says so when the sign-in from before profiles is still there
  and no profile adopted it.

## 0.1.0

First version: posts (list, get, create, publish, reschedule, delete),
comments, accounts, and video hosting for Threads on R2.
