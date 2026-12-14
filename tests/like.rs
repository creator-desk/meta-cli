//! `comments like`: a comment on one of the Page's posts liked as the Page,
//! or the like taken back, with the comment read before and after.

mod support;

use serde_json::Value;
use support::{Env, Liking, PAGE};

const FAN: &str = "200000000000001_400000000000001";
const UNNAMED: &str = "200000000000001_400000000000003";
const OURS: &str = "200000000000001_400000000000002";

fn post() -> String {
    format!("{PAGE}_200000000000001")
}

fn signed_in() -> Env {
    let env = Env::signed_in();
    env.server.set(|s| s.requests.clear());
    env
}

fn like(env: &Env, comment: &str, flags: &[&str]) -> (i32, Value) {
    let post = post();
    let mut args = vec!["comments", "like", post.as_str(), comment, "-p", "facebook"];
    args.extend(flags);
    env.json(&args)
}

/// The like and unlike requests sent.
fn sent(env: &Env) -> usize {
    env.server.sent("POST", "/likes").len() + env.server.sent("DELETE", "/likes").len()
}

#[test]
fn a_comment_is_liked_read_back_and_taken_back() {
    let env = signed_in();
    let (code, v) = like(&env, FAN, &["--force"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["schema"], "comment-like/v1");
    assert_eq!(
        (&v["action"], &v["was_liked"], &v["liked"], &v["sent"], &v["confirmed"]),
        (&"like".into(), &false.into(), &true.into(), &true.into(), &true.into()),
        "{v}"
    );
    assert_eq!(
        (&v["author"], &v["text"]),
        (&"Example Fan".into(), &"Is this on the Pixoo?".into())
    );
    assert_eq!((&v["post_id"], &v["comment_id"]), (&post().into(), &FAN.into()));
    assert!(v.get("warning").is_none(), "{v}");
    let likes = env.server.sent("POST", "/likes");
    assert_eq!(likes.len(), 1);
    assert_eq!(likes[0].path, format!("/graph/v27.0/{FAN}/likes"));
    assert_eq!(env.server.state(|s| s.liked.clone()), vec![FAN.to_string()]);

    // Liked already: nothing is sent.
    let (code, v) = like(&env, FAN, &["--force"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        (&v["sent"], &v["confirmed"], &v["liked"]),
        (&false.into(), &true.into(), &true.into())
    );
    assert_eq!(sent(&env), 1);

    let (code, v) = like(&env, FAN, &["--undo", "--force"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        (&v["action"], &v["was_liked"], &v["liked"], &v["confirmed"]),
        (&"unlike".into(), &true.into(), &false.into(), &true.into()),
        "{v}"
    );
    assert_eq!(env.server.sent("DELETE", "/likes").len(), 1);
    assert!(env.server.state(|s| s.liked.is_empty()));

    let (code, v) = like(&env, FAN, &["--undo", "--force"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["sent"], false, "{v}");
    assert_eq!(sent(&env), 2);
}

#[test]
fn the_post_can_be_given_with_its_flag() {
    let env = signed_in();
    let post = post();
    let (code, v) = env.json(&["comments", "like", UNNAMED, "--post", &post, "-p", "fb", "--force"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        (&v["author"], &v["confirmed"]),
        (&"someone".into(), &true.into()),
        "{v}"
    );
    for args in [
        &["comments", "like", UNNAMED, "-p", "fb", "--force"][..],
        &[
            "comments",
            "like",
            "200000000000002",
            UNNAMED,
            "--post",
            &post,
            "-p",
            "fb",
            "--force",
        ],
        &["comments", "like", &post, "x/y", "-p", "fb", "--force"],
    ] {
        let (code, v) = env.json(args);
        assert_eq!(code, 2, "{args:?}: {v}");
    }
    assert_eq!(sent(&env), 1);
}

#[test]
fn nothing_is_sent_without_a_yes() {
    let env = signed_in();
    let (code, v) = like(&env, FAN, &[]);
    assert_eq!(code, 6, "{v}");
    assert!(env.server.requests().is_empty(), "refused before anything is read");
    let (code, v) = like(&env, FAN, &["--dry-run"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        (&v["dry_run"], &v["sent"], &v["confirmed"]),
        (&true.into(), &false.into(), &Value::Null)
    );
    assert!(v["would"].as_str().unwrap().contains("Is this on the Pixoo?"), "{v}");
    assert_eq!(sent(&env), 0);
}

#[test]
fn instagram_and_threads_cannot_like_a_comment() {
    let env = signed_in();
    for p in ["instagram", "threads"] {
        let (code, v) = env.json(&[
            "comments",
            "like",
            "17900000000000001",
            "17800000000000002",
            "-p",
            p,
            "--force",
        ]);
        assert_eq!(code, 2, "{v}");
        assert!(
            v["error"]["message"]
                .as_str()
                .unwrap()
                .contains("cannot like a comment"),
            "{v}"
        );
    }
    assert!(env.server.requests().is_empty());
}

#[test]
fn only_a_comment_by_someone_else_on_our_post_is_liked() {
    let env = signed_in();
    // Another Page's post, and another Page's video.
    env.server.set(|s| s.video_from = Some("100000000000002".into()));
    for post in ["100000000000002_200000000000001", "300000000000002"] {
        let (code, v) = env.json(&["comments", "like", post, FAN, "-p", "fb", "--force"]);
        assert_eq!(code, 2, "{v}");
        assert!(v["error"]["message"].as_str().unwrap().contains("not a post of"), "{v}");
    }
    // Not on this post.
    let (code, v) = like(&env, "200000000000001_400000000000009", &["--force"]);
    assert_eq!(code, 4, "{v}");
    // The Page's own reply.
    let (code, v) = like(&env, OURS, &["--force"]);
    assert_eq!(code, 2, "{v}");
    assert!(
        v["error"]["message"].as_str().unwrap().contains("the Page's own"),
        "{v}"
    );
    // A hidden comment.
    env.server.set(|s| s.hidden = vec![FAN.to_string()]);
    let (code, v) = like(&env, FAN, &["--force"]);
    assert_eq!(code, 2, "{v}");
    assert!(v["error"]["message"].as_str().unwrap().contains("hidden"), "{v}");
    assert_eq!(sent(&env), 0);
}

/// A signed-in account; with `undo`, the Page likes FAN already.
fn liking(undo: bool) -> Env {
    let env = signed_in();
    if undo {
        env.server.set(|s| s.liked = vec![FAN.to_string()]);
    }
    env
}

fn flags(undo: bool) -> &'static [&'static str] {
    if undo {
        &["--undo", "--force"]
    } else {
        &["--force"]
    }
}

#[test]
fn a_change_that_does_not_show_is_an_error() {
    for undo in [false, true] {
        let still = if undo { "still liked" } else { "still not liked" };
        for (how, reason) in [
            (Liking::SaysNo, "refused"),
            (Liking::Ignored, "unchanged"),
            (Liking::Unsupported, "unchanged"),
        ] {
            let env = liking(undo);
            env.server.set(|s| s.liking = how);
            let (code, v) = like(&env, FAN, flags(undo));
            assert_eq!(code, 5, "{v}");
            assert_eq!(v["error"]["reason"], reason, "{v}");
            assert!(v["error"]["message"].as_str().unwrap().contains(still), "{v}");
            assert_eq!(sent(&env), 1);
        }
    }
}

#[test]
fn a_missing_permission_is_a_sign_in_problem() {
    let env = signed_in();
    env.server.set(|s| s.liking = Liking::Forbidden);
    let (code, v) = like(&env, FAN, &["--force"]);
    assert_eq!(code, 3, "{v}");
    assert!(v["error"]["remedy"].as_str().unwrap().contains("auth login"), "{v}");
}

#[test]
fn the_read_after_decides() {
    for undo in [false, true] {
        // The answer is lost, and the comment shows the change.
        let env = liking(undo);
        env.server.set(|s| s.liking = Liking::LostAnswer);
        let (code, v) = like(&env, FAN, flags(undo));
        assert_eq!(code, 0, "{v}");
        assert_eq!((&v["liked"], &v["confirmed"]), (&(!undo).into(), &true.into()), "{v}");
        assert!(v["warning"].as_str().unwrap().contains("shows the change"), "{v}");

        // A change that takes two more reads to show, and one that takes three.
        for (lag, code_wanted) in [(2, 0), (3, 5)] {
            let env = liking(undo);
            env.server.set(|s| s.like_lag = lag);
            let (code, v) = like(&env, FAN, flags(undo));
            assert_eq!(code, code_wanted, "undo {undo}, lag {lag}: {v}");
            if code == 5 {
                assert_eq!(v["error"]["reason"], "unchanged", "{v}");
            }
        }
    }
}

#[test]
fn a_read_after_that_fails_is_reported() {
    // Sent, and the read after fails: a warning, with the state unknown.
    let env = signed_in();
    env.server.set(|s| s.like_read_after = Some(500));
    let (code, v) = like(&env, FAN, &["--force"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        (&v["sent"], &v["liked"], &v["confirmed"]),
        (&true.into(), &Value::Null, &Value::Null),
        "{v}"
    );
    assert!(
        v["warning"]
            .as_str()
            .unwrap()
            .contains("reading the comment back failed"),
        "{v}"
    );

    // An error, and the read after fails too.
    let env = signed_in();
    env.server.set(|s| {
        s.liking = Liking::Unsupported;
        s.like_read_after = Some(500);
    });
    let (code, v) = like(&env, FAN, &["--force"]);
    assert_eq!(code, 5, "{v}");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("may or may not be liked"),
        "{v}"
    );

    // The comment is gone by the read after.
    let env = signed_in();
    env.server.set(|s| s.like_read_after = Some(404));
    let (code, v) = like(&env, FAN, &["--force"]);
    assert_eq!(code, 4, "{v}");
    assert!(
        v["error"]["message"].as_str().unwrap().contains("gone from Facebook"),
        "{v}"
    );
}

#[test]
fn a_read_without_user_likes_is_an_error() {
    let env = signed_in();
    env.server.set(|s| s.user_likes_absent = true);
    let (code, v) = like(&env, FAN, &["--force"]);
    assert_eq!(code, 5, "{v}");
    assert!(v["error"]["message"].as_str().unwrap().contains("does not say"), "{v}");
    assert_eq!(sent(&env), 0);
}
