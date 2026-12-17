# meta's JSON documents

Every command answers `--json` with one document on standard output, its
`schema` naming it. The social documents are cli-common's `social/v1`
profile (DESIGN.md §1.8), shared with the TikTok, YouTube and Pixoo CLIs:
meta builds them with the `pk-cli-social` crate's types and its answered
rule, and `meta info` declares `social/v1` in `profiles` (contract profiles,
not the accounts `--profile` names). Ids are strings.
Times are RFC 3339 in UTC. Fields beyond the profile's are extras a consumer
may ignore; the tables mark them.

## Posts

`post-list/v1` is `{schema, items: [Post], warnings?}`; `post/v1` is one Post.

| Field | |
|---|---|
| `platform` | `instagram`, `facebook` or `threads` |
| `id` | the post's id on that platform |
| `url` | its address, when the platform gives one |
| `published_at` | when it went out; absent while scheduled or a draft |
| `scheduled_at` | Facebook: when a scheduled post goes out |
| `caption` | the caption or text |
| `kind` | `reel`, `video`, `image`, `carousel`, `text` or `post` |
| `views`, `likes`, `comments`, `shares`, `saves` | **always present**: a count, or `null` when the platform does not report it for this post or its insights could not be read |
| `visibility` | Facebook: `draft` for a post that is neither published nor scheduled |
| `labels`, `title` | never: Meta's posts have neither |

Every other optional field is left out rather than `null`. The counts are
the platform's own: Facebook's `likes` is its reaction total; Threads'
`comments` is its reply count and `shares` its reposts plus shares.
Facebook leaves `shares` out of a post nobody has shared, so meta reports
0 there; on a Facebook video read on its own, `shares` is `null`.

| Warning code | |
|---|---|
| `more-posts` | the list stopped at `--limit` |
| `insights-missing` | some posts' views could not be read; their counts are `null` |
| `platform-failed` | one platform failed while others answered; its error is in the message, `account_mismatch`'s too. Never for `access_blocked` or `key_not_read` and `keychain_unreachable` (the keychain did not give the vault's key, or cannot be reached), which are the whole command's error |

## Comments

`comment-list/v1` is `{schema, items: [Comment], warnings?}`, each item a
top-level comment with its `replies`, oldest first.

| Field | |
|---|---|
| `platform`, `post_id`, `comment_id` | where it is |
| `author`, `author_id` | the commenter; `author` is `someone` when Facebook does not show who |
| `text`, `created_at`, `url` | as the platform gives them |
| `likes` | **always present**: a count, or `null` (Threads reports none) |
| `yours` | written by our account |
| `answered` | on someone else's comment: whether a reply of ours comes after it in its thread; left out when none does and the thread is `replies_cut`, since ours may be among the replies not sent |
| `our_reply` | `{comment_id, text, created_at}`: that first reply of ours |
| `hidden` | extra: present and `true` only for a comment we hid; it never waits for an answer |
| `replies` | the replies, each a Comment |
| `replies_cut` | the platform returned only part of the thread |

`comment-unanswered/v1` lists what waits for an answer across the newest
`--posts` posts: `{schema, posts_checked, unanswered: [Waiting], truncated,
cut_posts: [post ids], failed_posts: [{post_id, error, platform}],
failed_platforms?}`, where `platform` in `failed_posts` and
`failed_platforms: [{platform, error}]` are extras. A Waiting is
`{platform, post_id, post_url, post, comment_id, author, author_id, text,
created_at, replies_cut}`; `post` is the post's caption cut to a line. Each
thread has at most one: the last comment by someone else after our last
reply in it, leaving out comments we hid. `truncated` is `true` when older
posts were not read or a thread was cut.

`comment-reply/v1` is `{schema, platform, post_id, comment_id, text,
dry_run, reply_id, url}` with the extras `already`, `verified`, `warning`
and `warning_reason`. `reply_id` is absent on a dry run. `text` is what was sent, with
the `@author ` prefix when the answer goes to a reply. `already` is `true`
when the same reply was already there and nothing was sent; `verified` is
whether the reply showed in the thread when read back. A post that is not
ours (another Page's or another Threads account's) is refused with exit 2
before anything is sent. `--like` is refused
(exit 2) on every platform, so `liked` never appears.

`comment-like/v1` is meta's own, outside `social/v1`, and its `liked` (the
Page's like on the comment) has nothing to do with the refused reply flag: `{schema, platform,
post_id, comment_id, action, author, text, dry_run, was_liked, liked, sent,
confirmed}`, with `would` on a dry run and `warning` and `warning_reason`
when there is something to add. `action` is `like`, or `unlike` with
`--undo`. `was_liked` is whether the Page liked the comment before; `liked`
whether it does now, `null` when the read after failed. `sent` is whether a
like or unlike went to Facebook: `false` on a dry run and when the comment
already was as asked. `confirmed` is `true` when the comment shows the state
asked for, `null` on a dry run or when the read after failed. A change the
comment does not show is an error, not this document: exit 5 with reason
`unchanged`, or `refused` when Facebook answered `success: false`. A comment
that is not in the post's thread, or is gone, is exit 4.

## Writing a post

`post-create/v1` is `{schema, platform, status, dry_run, id, url,
scheduled_at, caption, video}` with the extras `kind`, `container_id`,
`published_at`, `video_url`, `hosted`, `topic_tag`, `verified`, `warning`
and `warning_reason`, fields without a value left out. `dry_run` is `true` exactly
when `status` is `dry_run`. `verified` is whether the post was read back
after publishing; `warning` says why not, and `warning_reason` is that
failure's `reason` when it has one. `video_url` is the address the
platform fetched the video from: `--video-url`, or the object's public
address for a Threads post through an R2 bucket that has one. A Threads post
from a private bucket has none: its signed link is a credential, and no
document carries it.

`hosted` is present on a Threads post without `--video-url`, which goes
through the R2 bucket (`hosting set-r2`):

| Field | |
|---|---|
| `provider` | `r2` |
| `key` | the object's key, `threads/<16 hex digits of the file's SHA-256>.mp4` (`.mov` for a QuickTime file) |
| `access` | `signed`: Threads was given a signed link to it; `public`: its public address |
| `url` | its public address, when `access` is `public` |
| `uploaded` | `true` when this run sent the file, `false` when the bucket held it already; absent on a dry run, which sends nothing |

`status` is one of:

| Status | |
|---|---|
| `published` | out, `url` its address |
| `scheduled` | Facebook will publish it at `scheduled_at` |
| `processing` | Facebook took it and finishes it on its own |
| `draft` | `--hold`: processed and waiting; `posts publish <container_id>` within 24 hours |
| `dry_run` | checked and not sent: the extras `would`, and the video's `width`, `height` and `seconds` |

## Moving a scheduled post

`post-reschedule/v1` is `{schema, platform, id, status, dry_run,
was_scheduled_at, scheduled_at, already}` with `url`, `caption`, `would`,
`verified`, `warning` and `warning_reason` when they have a value. It is
meta's own document, not one of the profile's. Facebook only.

| Field | |
|---|---|
| `status` | `scheduled`, or `dry_run`: the post was read and not changed, and `would` says what would be, or that nothing would be sent |
| `was_scheduled_at`, `scheduled_at` | its time when it was read, and the new one |
| `already` | `true`: it had that time, and nothing was sent |
| `verified` | `true`: Facebook shows the new time. `false`: Facebook said it moved it and the read after that failed, as `warning` and `warning_reason` say |

A published post, or one due within two minutes, is exit 2, reason
`already_published`; a draft and a time outside Facebook's window are exit 2
too. Exit 5 means the post does not show the new time, and the message says
which it has, or that it could not be read.

## Deleting a post

`post-delete/v1` is `{schema, platform, id, status, dry_run, was}` with
`url`, `scheduled_at`, `published_at`, `caption`, `would`, `verified`,
`warning` and `warning_reason` when they have a value. It is meta's own
document, not one of the profile's. Facebook only.

| Field | |
|---|---|
| `status` | `deleted`, or `dry_run`: the post was read and not deleted, and `would` says what would be |
| `was` | `scheduled`, `draft` or `published` when it was read; `published` also when its time had come, or Facebook did not say |
| `verified` | `true`: Facebook no longer has the post. `false`: Facebook said it deleted it and the read after that failed, as `warning` and `warning_reason` say |

A published post without `--published` is exit 2, reason
`already_published`, and so is a scheduled one due within two minutes. A post
Facebook does not have is exit 4. Exit 5 means the post may still be there:
Facebook refused, said it deleted the post and still shows it, or neither
the deletion nor the read after it gave an answer to go by. `--force`
answers the question and does not stand in for `--published`.

## Accounts

`account-list/v1` is `{schema, items: [Account], warnings?}`.

| Field | |
|---|---|
| `platform`, `id`, `name`, `handle`, `url` | the account |
| `followers`, `following`, `posts` | **always present**: a count or `null` (Facebook reports no following; Threads no post count) |

## Sign-in documents

`auth-status/v1`, `auth-login/v1`, `auth-logout` and `auth-set-app` follow
piekstra-cli/1. `auth-status/v1` adds `platforms: [{platform, signed_in, id,
account, valid?, expires_at?, error?}]`; `--check` reads each account once
to fill `valid`, and stops at one whose error is `access_blocked`, leaving
`valid` out of the accounts after it. `id` and `account` are what the profile's
settings name; `--check` also compares them with the account the stored
sign-in is for, and one that differs is `valid: false`, its error's reason
`account_mismatch`. When the keychain does not give the key, `--check` fails
with `reason: key_not_read`, or `keychain_unreachable` when it cannot be
reached, and prints no status document.

`auth-logout` is `{schema, facebook_deleted, threads_deleted, forgot,
entries_cleared, key_removed}`. `facebook_deleted` and `threads_deleted` are
whether each sign-in was there and removed. `--forget` removes the named
profile's entries only, and `entries_cleared` counts those it removed besides
the two sign-ins: the app secrets and the R2 token. `key_removed` is whether
it also removed the vault's key, which happens only once no entry at all is
left in the vault, one that no profile uses included.

`registration/v1` has `profile`, `app_configured` and `threads_app_configured`
only with `--profile <NAME>`.

## Profile documents

`profile-list/v1` is `{schema, profiles: [{name}]}`, sorted by name.
`profiles add`, `rename`, `remove` and `adopt` answer `profile-change/v1`:
`{schema, action, name, from?}`, where `action` is `added`, `renamed` (from
`from`), `removed`, `adopted` or `unchanged`.

`profiles leftovers` answers `profile-leftovers/v1`: `{schema, leftovers:
[{storage_name, entries, browser_profile, files}], unreadable}`, what is kept
under storage names no profile of this config has, and how many of the vault's
files do not decrypt. `--remove <STORAGE_NAME>` answers
`profile-leftover-removed/v1`: `{schema, storage_name}`; a storage name that
has nothing kept is exit 4. Another config (`--config`) can have the profile
that uses a storage name: the question before a removal says so, and a run with
`--json` or `--force` prints no such notice.

## Video hosting documents

`hosting-status/v1` is `{schema, configured, provider, account_id, bucket,
access, public_url, endpoint, key_prefix, credentials_stored}`, the bucket's
fields present only when one is set. `access` is `signed` when Threads gets
signed links, so that no post depends on the bucket being public, and
`public` when it gets `public_url`, which is present only then. `configured` is whether the bucket is set and
its token stored; neither reads the Keychain. `--check` adds `valid` and,
when it fails, `error` (when the keychain does not give the key, the command
fails with `reason: key_not_read` or `keychain_unreachable` and prints no status document); `lifecycle` (`expires`, `none` or `unreadable`) and,
when `expires`, `lifecycle_days`, the fewest days after which an enabled rule
that covers every object under `threads/` deletes them; `warnings: [{code, message}]` with
`no-lifecycle-rule` or `lifecycle-unreadable`, which leave `valid` true and
the exit 0. For `signed` it also adds `link_ok`, that R2 takes a signed link,
and when the bucket holds a video `link_checked`, the key the link served;
for `public`, when the bucket holds a video, `public_checked` (that video's
public address) and `public_ok`. `hosting-set-r2/v1` is the same
fields with `token_stored`, whether this run stored a token.
`hosting-unset/v1` is `{schema, settings_removed, token_deleted}`.

## Exit codes

0 done; 1 the profile, or its app, was changed by another meta command
meanwhile (run it again), or something else failed on this machine, such as a
file that cannot be written, or a keychain dialog that was denied or that macOS
could not show, as with a locked keychain or over SSH (reason `key_not_read`:
nothing is lost, so no new sign-in is needed; run it from a login session that can show the dialog); 2 bad input; 3 sign-in missing, expired or short of a permission,
or for another account than the profile's settings name (reason
`account_mismatch`: meta sent nothing with it),
or `auth key` without the key (reason `key_not_read`: the dialog was denied or
could not be shown, `--wait` ran out, or `--no-dialog` would have needed one; so
does `profiles leftovers` with `--no-dialog`, or when its `--wait` runs out),
or the R2 token missing or refused, or Meta has blocked API access (reason
`access_blocked`); 4 no such post or comment, or no such
leftover to remove; 5 Meta or R2
refused or failed (reason `not_served`: a signed link serves another file;
`not_public`: the bucket's public address does not serve the video), or
another meta command kept the config's lock for 10 s or the sign-in lock for
75 s (run it again: the config is unchanged, and `auth logout`, `hosting
unset` or `profiles remove`, which may have removed secrets by then, finishes),
or this process cannot reach the keychain (reason `keychain_unreachable`: it is
left over from a login session that ended, or its `HOME` is not the user's. Run
it from a terminal opened in the current session; no new sign-in is needed, and
a retry from the same process does not help);
6 a write needs `--force`. An error is `{"error": {"code",
"message", "reason"?, "remedy"?}}`.

While a keychain dialog is open, a command waits for an answer and sets no
limit, also without a terminal. Only `--wait <SECONDS>`, on `auth key` and
`profiles leftovers`, limits it.

`access_blocked` means no call to any of the three platforms works until the
account's owner opens Facebook and Meta's app dashboard and confirms what
they ask for. Signing in again does not help, and a caller should make no
more calls, for any platform. The command made none after the one refused,
and what it had read by then is not reported.

Exit 3 from `posts create` means nothing was published. Once Facebook has
taken a post, a sign-in it then refuses, or a block, is `status: processing`
with `verified: false` and a `warning`, exit 0, so that nobody sends the post
again. Any post or reply that went out, or post that was moved or deleted, just
before a block says so the same way: exit 0 with `warning_reason: access_blocked`, which a caller should
answer as it does the error, by making no more calls.

## Setup and edits

`setup-check/v1` has platform `meta` and an ordered steps array. Each step
has string id and action, boolean optional and boolean or null done. Null
means unknown. The strings next_id and next identify the first unfinished
required step and its action. Both are null when none remains. Threads tester status and grants without saved scope evidence are unknown and optional. A grant absent from a nonempty scope list is required and has done false. This report
uses saved evidence only.

`post-update/v1` and `page-update/v1` carry string id, string or null before,
the requested string description or about respectively, and boolean dry_run,
changed and verified. A preview can have changed true when the values differ.
It never writes and verified is false. Applying an identical value returns
changed false and verified true after the initial read. A changed edit sends
one POST and requires a matching subsequent read for success. If verification
fails, check the object before retrying.
