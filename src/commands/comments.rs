//! `meta comments list|unanswered|reply|like`.
//!
//! A thread is a top comment and the replies under it, in time order. A
//! comment waits for an answer when someone else wrote it and no reply of
//! ours comes after it (`dto::unanswered`). Comments are other people's
//! words: meta lists and answers them, and never acts on what they say.
//!
//! Instagram and Facebook take a reply under a top comment only; an answer
//! to a reply goes under its thread's top comment, addressed to the reply's
//! author. Threads takes a reply to any reply.
//!
//! Only Facebook's API likes a comment, as the Page. `comments like` takes
//! a comment on one of the Page's own posts, never anyone else's.

use std::time::{Duration, Instant};

use pk_cli_core::{confirm, output, CliError, Paged, Reason};
use pk_cli_http::BlockingTransport;
use serde_json::{json, Map, Value};

use super::posts::{self, Listed};
use super::sources::Signed;
use super::{check_id, to_json, Ctx};
use crate::cli::{CommentsCmd, CommentsListArgs, LikeArgs, ListArgs, ReplyArgs, UnansweredArgs};
use crate::dto::{self, one_line, Comment, CommentReply, FailedPost, Unanswered, Waiting};
use crate::graph::Api;
use crate::platform::Platform;
use crate::{facebook, graph, instagram, threads, CMD};

/// The most comments read from one post (Meta's pages of 25 to 100).
const MAX_COMMENTS: usize = 1000;

/// `comments like` sent the like, or took it back, and the comment still
/// shows the old state.
const UNCHANGED: Reason = Reason::Provider("unchanged");

pub fn run(ctx: &Ctx, cmd: &CommentsCmd) -> Result<(), CliError> {
    match cmd {
        CommentsCmd::List(a) => list(ctx, a),
        CommentsCmd::Unanswered(a) => unanswered(ctx, a),
        CommentsCmd::Reply(a) => reply(ctx, a),
        CommentsCmd::Like(a) => like(ctx, a),
    }
}

/// A post's threads, and whether there were more than were read.
pub struct Threads {
    pub comments: Vec<Comment>,
    pub cut: bool,
}

/// Read a post's comments as threads, oldest first.
pub fn read(signed: &Signed, p: Platform, post_id: &str) -> Result<Threads, CliError> {
    let (mut comments, cut) = match p {
        Platform::Instagram => {
            let (api, s) = signed.graph_page_api()?;
            let ig = signed.ig_user(&s)?;
            let q = [("fields", instagram::COMMENT_FIELDS.to_string())];
            let (raw, more) = api.list(&format!("/{post_id}/comments"), &q, MAX_COMMENTS)?;
            let ours = (ig.as_str(), s.ig_username.as_deref());
            let c: Vec<Comment> = raw
                .iter()
                .filter_map(|c| instagram::comment(c, post_id, ours))
                .collect();
            (c, more)
        }
        Platform::Facebook => {
            let (api, s) = signed.graph_page_api()?;
            let q = [
                ("fields", facebook::COMMENT_FIELDS.to_string()),
                ("filter", "toplevel".to_string()),
            ];
            let (raw, more) = api.list(&format!("/{post_id}/comments"), &q, MAX_COMMENTS)?;
            let c: Vec<Comment> = raw
                .iter()
                .filter_map(|c| facebook::comment(c, post_id, &s.page_id))
                .collect();
            (c, more)
        }
        Platform::Threads => {
            let (api, s) = signed.threads_api()?;
            let q = [
                ("fields", threads::REPLY_FIELDS.to_string()),
                ("reverse", "false".to_string()),
            ];
            let (raw, more) = api.list(&format!("/{post_id}/conversation"), &q, MAX_COMMENTS)?;
            (threads::threads_of(post_id, &raw, s.username.as_deref()), more)
        }
    };
    comments.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    let cut = cut || comments.iter().any(|c| c.replies_cut);
    comments.iter_mut().for_each(dto::mark_answered);
    Ok(Threads { comments, cut })
}

fn list(ctx: &Ctx, a: &CommentsListArgs) -> Result<(), CliError> {
    let platform = ctx.need_platform("comments list")?;
    check_id(&a.post_id, "post")?;
    let signed = Signed::open(ctx)?;
    let t = read(&signed, platform, &a.post_id)?;
    let items = t.comments.iter().map(to_json).collect::<Result<Vec<_>, _>>()?;
    let mut page = Paged::new("comment", items);
    if t.cut {
        page.warn(
            "more-comments",
            "the platform has more comments or replies than meta read; one of the missing ones may be ours",
        );
    }
    output::emit(ctx.json(), "comment-list", to_json(&page)?, |v| {
        for c in output::rows_of(v, "items") {
            print_comment(&c, "");
            for r in c["replies"].as_array().into_iter().flatten() {
                print_comment(r, "    ");
            }
        }
        for w in output::rows_of(v, "warnings") {
            eprintln!("warning: {}", w["message"].as_str().unwrap_or(""));
        }
    });
    Ok(())
}

fn print_comment(c: &Value, indent: &str) {
    let mark = if c["yours"] == true {
        " (ours)"
    } else if c["answered"] == false {
        " (waiting)"
    } else {
        ""
    };
    println!(
        "{indent}{} {} {}{mark}: {}",
        c["created_at"].as_str().map(|t| &t[..t.len().min(16)]).unwrap_or("-"),
        c["comment_id"].as_str().unwrap_or("-"),
        one_line(c["author"].as_str().unwrap_or("-"), 30),
        one_line(c["text"].as_str().unwrap_or(""), 100),
    );
}

fn unanswered(ctx: &Ctx, a: &UnansweredArgs) -> Result<(), CliError> {
    if !(1..=100).contains(&a.posts) {
        return Err(CliError::Usage("--posts is 1 to 100".into()));
    }
    let signed = Signed::open(ctx)?;
    let platforms = posts::chosen(ctx, &signed)?;
    let args = ListArgs {
        limit: a.posts,
        no_insights: true,
        since: None,
        until: None,
    };
    let mut doc = Unanswered::default();
    let mut waiting: Vec<Waiting> = Vec::new();
    // Which platform each failed post is on: an extra beside social/v1's
    // `{post_id, error}`, since meta covers three platforms.
    let mut failed_on: Vec<&'static str> = Vec::new();
    let mut failed_platforms: Vec<Value> = Vec::new();
    for p in &platforms {
        let listed = match p {
            Platform::Instagram => posts::list_instagram(&signed, &args, &[]),
            Platform::Facebook => posts::list_facebook(&signed, &args, &[]),
            Platform::Threads => posts::list_threads(&signed, &args, &[]),
        };
        let Listed { posts, more, .. } = match listed {
            Ok(l) => l,
            Err(e) if platforms.len() == 1 || graph::is_blocked(&e) || e.key_not_given() => return Err(e),
            Err(e) => {
                failed_platforms.push(json!({"platform": p.name(), "error": e.message()}));
                continue;
            }
        };
        doc.truncated |= more;
        for post in &posts {
            // A count of none means no comment to read; an unknown count is read.
            if post.counts.comments == Some(0) {
                doc.posts_checked += 1;
                continue;
            }
            match read(&signed, *p, &post.id) {
                Ok(t) => {
                    doc.posts_checked += 1;
                    if t.cut {
                        doc.truncated = true;
                        doc.cut_posts.push(post.id.clone());
                    }
                    waiting.extend(dto::unanswered(post, &t.comments));
                }
                Err(e) if graph::is_blocked(&e) || e.key_not_given() => return Err(e),
                Err(e) => {
                    doc.failed_posts.push(FailedPost {
                        post_id: post.id.clone(),
                        error: e.message().to_string(),
                    });
                    failed_on.push(p.name());
                }
            }
        }
    }
    waiting.sort_by(|x, y| y.created_at.cmp(&x.created_at));
    doc.unanswered = waiting;
    let mut v = to_json(&doc)?;
    for (f, platform) in v["failed_posts"].as_array_mut().into_iter().flatten().zip(failed_on) {
        f["platform"] = platform.into();
    }
    if !failed_platforms.is_empty() {
        v["failed_platforms"] = failed_platforms.into();
    }
    output::emit(ctx.json(), "comment-unanswered", v, |v| {
        let items = output::rows_of(v, "unanswered");
        if items.is_empty() {
            println!("Nothing waiting on the {} newest posts.", v["posts_checked"]);
        }
        for w in &items {
            println!(
                "{} {} {} on \"{}\", {} {}: {}",
                w["platform"].as_str().unwrap_or("-"),
                w["post_id"].as_str().unwrap_or("-"),
                w["comment_id"].as_str().unwrap_or("-"),
                one_line(w["post"].as_str().unwrap_or(""), 40),
                w["created_at"].as_str().map(|t| &t[..t.len().min(10)]).unwrap_or("-"),
                one_line(w["author"].as_str().unwrap_or("-"), 30),
                one_line(w["text"].as_str().unwrap_or(""), 100),
            );
        }
        let notes = [
            (v["truncated"] == true).then(|| "older posts were not checked (--posts)".to_string()),
            (!output::rows_of(v, "cut_posts").is_empty())
                .then(|| "some posts have more comments than meta read".to_string()),
            (!output::rows_of(v, "failed_posts").is_empty()).then(|| {
                format!(
                    "{} posts' comments did not read",
                    output::rows_of(v, "failed_posts").len()
                )
            }),
            (!output::rows_of(v, "failed_platforms").is_empty())
                .then(|| "a platform did not read; --json names it".to_string()),
        ];
        for n in notes.into_iter().flatten() {
            eprintln!("warning: {n}");
        }
    });
    Ok(())
}

/// The reply's target: the post, the comment and the text.
fn reply_target(a: &ReplyArgs) -> Result<(String, String, String), CliError> {
    let (post, comment, text) = match a.args.as_slice() {
        [post, comment, text] => {
            if a.post.as_ref().is_some_and(|p| p != post) {
                return Err(CliError::Usage(format!("--post names another post than `{post}`")));
            }
            (post.clone(), comment.clone(), text.clone())
        }
        [comment, text] => {
            let post = a.post.clone().ok_or_else(|| {
                CliError::Usage("give the post: `reply <POST_ID> <COMMENT_ID> <TEXT>`, or --post".into())
            })?;
            (post, comment.clone(), text.clone())
        }
        _ => return Err(CliError::Usage("`reply <POST_ID> <COMMENT_ID> <TEXT>`".into())),
    };
    check_id(&post, "post")?;
    check_id(&comment, "comment")?;
    let text = dto::check_reply(&text)?.to_string();
    Ok((post, comment, text))
}

fn reply(ctx: &Ctx, a: &ReplyArgs) -> Result<(), CliError> {
    let platform = ctx.need_platform("comments reply")?;
    if a.like {
        return Err(CliError::Usage(format!(
            "reply does not like the comment: {}",
            match platform {
                Platform::Facebook => "`comments like` does, once the reply is sent",
                _ => "the API has no way to like a comment",
            }
        )));
    }
    let (post_id, comment_id, text) = reply_target(a)?;
    // Threads counts an emoji as its bytes; the reply's bytes never undercount.
    if platform == Platform::Threads && text.len() > posts::THREADS_TEXT {
        return Err(CliError::Usage(format!(
            "the reply is {} bytes of UTF-8; Threads takes {}",
            text.len(),
            posts::THREADS_TEXT
        )));
    }
    let mut doc = CommentReply::new(platform.name(), &post_id, &comment_id, &text, a.dry_run);
    if a.dry_run {
        return emit_reply(ctx, &doc);
    }
    let prompt = format!(
        "reply on {} to comment {comment_id} with \"{}\"",
        platform.title(),
        one_line(&text, 60)
    );
    confirm::gate(&ctx.common, a.force, &prompt)?;
    let signed = Signed::open(ctx)?;
    own_post(&signed, platform, &post_id)?;
    let t = read(&signed, platform, &post_id)?;
    let (top, target) = dto::find(&t.comments, &comment_id).ok_or_else(|| {
        CliError::NotFound(format!("post {post_id} has no comment {comment_id} meta can read")).with_remedy(format!(
            "`{CMD} comments list {post_id} --platform {}`",
            platform.name()
        ))
    })?;
    if target.yours {
        return Err(CliError::Usage(format!("comment {comment_id} is ours")));
    }
    if dto::is_hidden(target) {
        return Err(CliError::Usage(format!(
            "comment {comment_id} is hidden; it waits for no answer"
        )));
    }
    // Instagram and Facebook reply under the thread's top comment, so an
    // answer to a reply names whom it answers.
    let under_top = platform != Platform::Threads && top.comment_id != target.comment_id;
    let sent = if under_top && !text.starts_with('@') {
        format!("@{} {text}", target.author)
    } else {
        text.clone()
    };
    doc.text = sent.clone();
    if let Some(existing) = dto::same_reply(&t.comments, &comment_id, &sent) {
        doc.reply_id = Some(existing.to_string());
        doc.extra.insert("already".into(), true.into());
        return emit_reply(ctx, &doc);
    }
    let reply_id = match platform {
        Platform::Instagram => {
            let (api, _) = signed.graph_page_api()?;
            let r = api.post(&format!("/{}/replies", top.comment_id), &[("message", sent.clone())])?;
            posts::id_of(&r, "id", "Instagram's reply")?
        }
        Platform::Facebook => {
            let (api, _) = signed.graph_page_api()?;
            let r = api.post(&format!("/{}/comments", top.comment_id), &[("message", sent.clone())])?;
            posts::id_of(&r, "id", "Facebook's reply")?
        }
        Platform::Threads => {
            let (api, s) = signed.threads_api()?;
            let form = [
                ("media_type", "TEXT".to_string()),
                ("text", sent.clone()),
                ("reply_to_id", comment_id.clone()),
            ];
            let c = api.post(&format!("/{}/threads", s.user_id), &form)?;
            let container = posts::id_of(&c, "id", "Threads' reply container")?;
            wait_reply_ready(&api, &container)?;
            let r = api.post(
                &format!("/{}/threads_publish", s.user_id),
                &[("creation_id", container)],
            )?;
            posts::id_of(&r, "id", "Threads' reply")?
        }
    };
    doc.reply_id = Some(reply_id.clone());
    doc.extra.insert("already".into(), false.into());
    // Read the thread again: the reply is reported from what the platform
    // shows.
    match read(&signed, platform, &post_id) {
        Ok(after) => {
            let found = dto::find(&after.comments, &reply_id).map(|(_, r)| r.clone());
            doc.extra.insert("verified".into(), found.is_some().into());
            doc.url = found.and_then(|r| r.url);
        }
        Err(e) => {
            doc.extra.insert("verified".into(), false.into());
            posts::warn_unread(&mut doc.extra, "sent, but reading the thread back failed", &e);
        }
    }
    emit_reply(ctx, &doc)
}

/// How long a Threads reply's container may take to be ready, and the longest
/// pause between two looks at it.
const REPLY_WAIT: Duration = Duration::from_secs(60);
const REPLY_POLL: Duration = Duration::from_secs(3);

/// Threads' error subcode for a container it does not know, which it can
/// also answer for one made a moment ago.
const NOT_FOUND_YET: &str = "subcode 4279009";

/// Wait until Threads has the reply's container ready: published sooner, it
/// answers that the container cannot be found. Any error here means the
/// reply was not sent.
fn wait_reply_ready(api: &Api<'_, BlockingTransport>, container: &str) -> Result<(), CliError> {
    let deadline = Instant::now() + REPLY_WAIT;
    loop {
        match api.get(
            &format!("/{container}"),
            &[("fields", "status,error_message".to_string())],
        ) {
            Ok(v) => match v["status"].as_str().unwrap_or("") {
                "FINISHED" => return Ok(()),
                state @ ("ERROR" | "EXPIRED") => {
                    return Err(CliError::Upstream(format!(
                        "Threads could not prepare the reply, so it was not sent: {}",
                        one_line(v["error_message"].as_str().unwrap_or(state), 200)
                    )))
                }
                _ => {}
            },
            Err(e) if e.message().contains(NOT_FOUND_YET) => {}
            Err(e) => return Err(e),
        }
        if Instant::now() >= deadline {
            return Err(CliError::Upstream(format!(
                "Threads had not prepared the reply after {} seconds, so it was not sent",
                REPLY_WAIT.as_secs()
            )));
        }
        std::thread::sleep(posts::poll_interval().min(REPLY_POLL));
    }
}

/// Refuse a post that is not ours: meta answers comments on our own posts
/// only. A Page's token and a Threads token can both comment on other
/// people's posts. Instagram's API reads and answers comments only on the
/// account's own media, so it needs no check here.
fn own_post(signed: &Signed, p: Platform, post_id: &str) -> Result<(), CliError> {
    match p {
        Platform::Facebook => {
            let (api, s) = signed.graph_page_api()?;
            posts::ours(&api, &s.page_id, post_id).map(|_| ())
        }
        Platform::Threads => {
            let (api, s) = signed.threads_api()?;
            let by = |path: &str| -> Result<Option<String>, CliError> {
                let m = api.get(path, &[("fields", "username".to_string())])?;
                Ok(m["username"].as_str().map(str::to_string))
            };
            let mine = match s.username.clone() {
                Some(u) => u,
                None => by("/me")?
                    .ok_or_else(|| CliError::Upstream("Threads did not say the signed-in account's username".into()))?,
            };
            match by(&format!("/{post_id}"))? {
                Some(u) if u.eq_ignore_ascii_case(&mine) => Ok(()),
                Some(_) => Err(
                    CliError::Usage(format!("{post_id} is not a post of the signed-in Threads account")).with_remedy(
                        format!("meta replies only on our own posts; `{CMD} posts list --platform threads` lists them"),
                    ),
                ),
                None => Err(CliError::Upstream(format!(
                    "Threads did not say whose post {post_id} is"
                ))),
            }
        }
        Platform::Instagram => Ok(()),
    }
}

fn emit_reply(ctx: &Ctx, doc: &CommentReply) -> Result<(), CliError> {
    output::emit(ctx.json(), "comment-reply", to_json(doc)?, |v| {
        let text = one_line(v["text"].as_str().unwrap_or(""), 80);
        if v["dry_run"] == true {
            println!(
                "Dry run: would reply to {} on {}: \"{text}\". Nothing was sent.",
                v["comment_id"].as_str().unwrap_or("-"),
                v["platform"].as_str().unwrap_or("-")
            );
        } else if v["already"] == true {
            println!(
                "Already answered with that text ({}); nothing sent.",
                v["reply_id"].as_str().unwrap_or("-")
            );
        } else {
            println!("Replied ({}): \"{text}\"", v["reply_id"].as_str().unwrap_or("-"));
            if v["verified"] == false {
                eprintln!("warning: the reply did not show in the thread when read back");
            }
        }
    });
    Ok(())
}

/// The like's target: the post and the comment.
fn like_target(a: &LikeArgs) -> Result<(String, String), CliError> {
    let (post, comment) = match a.args.as_slice() {
        [post, comment] => {
            if a.post.as_ref().is_some_and(|p| p != post) {
                return Err(CliError::Usage(format!("--post names another post than `{post}`")));
            }
            (post.clone(), comment.clone())
        }
        [comment] => {
            let post = a
                .post
                .clone()
                .ok_or_else(|| CliError::Usage("give the post: `like <POST_ID> <COMMENT_ID>`, or --post".into()))?;
            (post, comment.clone())
        }
        _ => return Err(CliError::Usage("`like <POST_ID> <COMMENT_ID>`".into())),
    };
    check_id(&post, "post")?;
    check_id(&comment, "comment")?;
    Ok((post, comment))
}

/// Like a comment on one of the Page's posts as the Page, or take the like
/// back. The post must be the Page's and the comment in its thread, by
/// someone else and not hidden. The comment's own `user_likes` is read
/// before and after: one already so sends nothing, and the read after
/// decides the outcome, whatever Facebook answered.
fn like(ctx: &Ctx, a: &LikeArgs) -> Result<(), CliError> {
    let platform = ctx.need_platform("comments like")?;
    if platform != Platform::Facebook {
        return Err(CliError::Usage(format!(
            "{}'s API cannot like a comment; only Facebook's can",
            platform.title()
        )));
    }
    let (post_id, comment_id) = like_target(a)?;
    let want = !a.undo;
    let verb = if want { "like" } else { "unlike" };
    confirm::require_confirmable(
        a.force || a.dry_run,
        ctx.common.interactive(),
        &format!("{verb} Facebook comment {comment_id}"),
    )?;
    let signed = Signed::open(ctx)?;
    let (api, s) = signed.graph_page_api()?;
    posts::ours(&api, &s.page_id, &post_id)?;
    let t = read(&signed, platform, &post_id)?;
    let (_, c) = dto::find(&t.comments, &comment_id).ok_or_else(|| {
        let among = if t.cut { " among those meta read" } else { "" };
        CliError::NotFound(format!("post {post_id} has no comment {comment_id}{among}"))
            .with_remedy(format!("`{CMD} comments list {post_id} --platform facebook`"))
    })?;
    if c.yours {
        return Err(CliError::Usage(format!("comment {comment_id} is the Page's own")));
    }
    if dto::is_hidden(c) {
        return Err(CliError::Usage(format!("comment {comment_id} is hidden")));
    }
    let path = format!("/{comment_id}");
    let state = api.get(&path, &[("fields", facebook::LIKE_FIELDS.to_string())])?;
    let was = user_likes(&state, &comment_id)?;

    let mut v = Map::new();
    v.insert("platform".into(), platform.name().into());
    v.insert("post_id".into(), post_id.clone().into());
    v.insert("comment_id".into(), comment_id.clone().into());
    v.insert("action".into(), verb.into());
    v.insert("author".into(), c.author.clone().into());
    v.insert("text".into(), c.text.clone().into());
    v.insert("dry_run".into(), a.dry_run.into());
    v.insert("was_liked".into(), was.into());
    v.insert("liked".into(), was.into());
    v.insert("sent".into(), false.into());
    if was == want {
        v.insert("confirmed".into(), true.into());
        return emit_like(ctx, v);
    }
    let prompt = format!(
        "{verb} {}'s comment {comment_id} on Facebook: \"{}\"",
        one_line(&c.author, 30),
        one_line(&c.text, 60)
    );
    v.insert("confirmed".into(), Value::Null);
    if a.dry_run {
        v.insert("would".into(), prompt.into());
        return emit_like(ctx, v);
    }
    confirm::gate(&ctx.common, a.force, &prompt)?;

    let likes = format!("{path}/likes");
    let answer = if want {
        api.post(&likes, &[])
    } else {
        api.delete(&likes)
    };
    v.insert("sent".into(), true.into());
    let (failed, said_no) = match answer {
        Ok(r) if r["success"] == false => (
            Some(CliError::Upstream(format!("Facebook did not {verb} comment {comment_id}")).because(graph::REFUSED)),
            true,
        ),
        Ok(_) => (None, false),
        Err(e) if e.is_auth() || graph::is_blocked(&e) => return Err(e),
        Err(e) => (Some(e), false),
    };
    let still = if want {
        "not liked by the Page"
    } else {
        "liked by the Page"
    };
    // A refusal is read once. Any other answer may hide a change that has
    // yet to show, or one whose answer was lost.
    match (shows(&api, &path, &comment_id, want, !said_no), failed) {
        (Ok(true), failed) => {
            v.insert("liked".into(), want.into());
            v.insert("confirmed".into(), true.into());
            if let Some(e) = failed {
                posts::warn_unread(
                    &mut v,
                    "Facebook answered with an error, and the comment shows the change",
                    &e,
                );
            }
        }
        (Err(read), _) if graph::is_blocked(&read) || read.is_auth() => return Err(read),
        (Err(read), _) if read.exit_code() == 4 => {
            return Err(CliError::NotFound(format!(
                "comment {comment_id} is gone from Facebook"
            )))
        }
        (Ok(false), Some(e)) => {
            let why = e.reason().unwrap_or(UNCHANGED);
            return Err(
                CliError::Upstream(format!("comment {comment_id} is still {still}: {}", e.message())).because(why),
            );
        }
        (Ok(false), None) => {
            return Err(CliError::Upstream(format!(
                "Facebook answered the {verb} as done, but comment {comment_id} is still {still}"
            ))
            .because(UNCHANGED))
        }
        (Err(read), Some(e)) => {
            let why = read.reason().or_else(|| e.reason()).unwrap_or(UNCHANGED);
            return Err(CliError::Upstream(format!(
                "comment {comment_id} may or may not be {verb}d: {}; and reading it back failed: {}",
                e.message(),
                read.message()
            ))
            .because(why));
        }
        (Err(read), None) => {
            v.insert("liked".into(), Value::Null);
            posts::warn_unread(
                &mut v,
                "Facebook said it was done, but reading the comment back failed",
                &read,
            );
        }
    }
    emit_like(ctx, v)
}

/// Whether the Page likes the comment, from a read of `LIKE_FIELDS`.
fn user_likes(state: &Value, comment_id: &str) -> Result<bool, CliError> {
    state["user_likes"].as_bool().ok_or_else(|| {
        CliError::Upstream(format!(
            "Facebook's read of comment {comment_id} does not say whether the Page likes it"
        ))
    })
}

/// Whether the comment now shows `want`; `wait` reads it again for a change
/// that has yet to show.
fn shows(
    api: &graph::Api<'_, pk_cli_http::BlockingTransport>,
    path: &str,
    comment_id: &str,
    want: bool,
    wait: bool,
) -> Result<bool, CliError> {
    let reads = if wait { posts::CHANGE_READS } else { 1 };
    for n in 1..=reads {
        let state = api.get(path, &[("fields", facebook::LIKE_FIELDS.to_string())])?;
        if user_likes(&state, comment_id)? == want {
            return Ok(true);
        }
        if n < reads {
            std::thread::sleep(posts::poll_interval());
        }
    }
    Ok(false)
}

fn emit_like(ctx: &Ctx, v: Map<String, Value>) -> Result<(), CliError> {
    output::emit(ctx.json(), "comment-like", Value::Object(v), |v| {
        let id = v["comment_id"].as_str().unwrap_or("-");
        let by = one_line(v["author"].as_str().unwrap_or("-"), 30);
        let liking = v["action"] == "like";
        if let Some(w) = v["would"].as_str() {
            println!("Dry run: would {w}. Nothing was sent.");
        } else if v["sent"] == false {
            let state = if liking { "already liked" } else { "not liked" };
            println!("{by}'s comment {id} is {state} by the Page; nothing sent.");
        } else {
            let done = if liking { "Liked" } else { "Took back the like on" };
            println!("{done} {by}'s comment {id}.");
        }
        if let Some(w) = v["warning"].as_str() {
            eprintln!("warning: {w}");
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str], post: Option<&str>) -> ReplyArgs {
        ReplyArgs {
            args: list.iter().map(|s| s.to_string()).collect(),
            post: post.map(str::to_string),
            like: false,
            dry_run: true,
            force: false,
        }
    }

    #[test]
    fn both_reply_forms_name_the_same_target() {
        let three = reply_target(&args(&["17900000000000001", "17800000000000002", " Thanks! "], None)).unwrap();
        let two = reply_target(&args(&["17800000000000002", "Thanks!"], Some("17900000000000001"))).unwrap();
        assert_eq!(three, two);
        assert_eq!(
            reply_target(&args(&["17800000000000002", "hi"], None))
                .unwrap_err()
                .exit_code(),
            2
        );
        assert_eq!(
            reply_target(&args(&["1", "2", "hi"], Some("3")))
                .unwrap_err()
                .exit_code(),
            2,
            "--post disagrees"
        );
        assert_eq!(
            reply_target(&args(&["1", "x/y", "hi"], None)).unwrap_err().exit_code(),
            2
        );
    }
}
