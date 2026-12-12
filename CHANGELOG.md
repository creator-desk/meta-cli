# Changelog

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
- Messages that name a command include the profile
  (`meta --profile work auth login`).

### Added

- `meta profiles list|add|rename|remove|adopt` (cli-common v0.51.0).
  A profile's settings are `profiles.<name>` in the config; its secrets are
  vault entries `<name>/…` under the vault's one Keychain item, so a new
  profile adds no Keychain item.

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

Then install 0.1. Run a second time, this changes nothing: it stops when
`config.json.profiles` is there.

- `config.json.pre-profiles` is what 0.1 last left. meta writes it just
  before the adopted profile's first change moves those settings under its
  name. If there is none, the last `cp` says so, and `config.json` stays as
  it is. That is right for 0.1: its settings have not moved, or no profile
  holds its sign-in.
- What was changed for the adopted profile since then, with `config
  set|unset`, `auth set-app`, `auth login`, `auth logout` or `hosting
  set-r2|unset`, is not in the restored file. Do it again in 0.1.
- The vault entries are not moved. 0.1 uses the adopted profile's, and does
  not see an added profile's, `<name>/…`. Do not run `auth logout --forget`
  in 0.1: it empties the whole vault, every profile's entries included.

#### Getting the profiles back

After upgrading again, before any other `meta` command and instead of
`profiles adopt`:

```sh
test -e ~/.config/meta/config.json.profiles &&
  cp ~/.config/meta/config.json ~/.config/meta/config.json.pre-profiles &&
  mv ~/.config/meta/config.json.profiles ~/.config/meta/config.json
```

Run a second time, this changes nothing: `config.json.profiles` is gone. The
`cp` keeps what 0.1 left last, for another rollback. The `mv` brings back
every profile, and which one adopted the older sign-in. Check each with
`meta --profile <NAME> auth status --check`. What was changed in 0.1 is not
in that file, so do it again for the adopted profile:

- `config set|unset` and `hosting set-r2|unset`, with `--profile <NAME>`;
- `auth set-app`, `auth login` and `auth logout`: run `auth login` again,
  after `auth set-app` if the app changed;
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

- cli-common v0.51.0, from v0.46.0.
- Every config write is one locked read-modify-write, so two commands at once
  both land. A command that waits 10 s for the lock
  (`~/.config/meta/config.json.lock`) is exit 5, with nothing written. A
  profile removed or renamed while a command runs is not written to: the
  command is exit 1 and stores no sign-in or secret for it. A sign-in, app
  secret or R2 token that cannot be recorded in the config is taken back, so
  it never sits beside another account's settings.
- `profiles add` says so when the sign-in from before profiles is still there
  and no profile adopted it.

## 0.1.0

First version: posts (list, get, create, publish, reschedule, delete),
comments, accounts, and video hosting for Threads on R2.
