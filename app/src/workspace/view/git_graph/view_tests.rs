//! Unit tests for the pure repo-selection decision in [`super`] (the view
//! layer). These cover [`pick_selected_repo`], which decides which discovered
//! repo a tab lands on — the logic that keeps a per-tab repo choice across tab
//! switches.

use super::*;

/// Three sibling repos under a common parent; the anchor lives inside the
/// first one. `pick_selected_repo` matches a repo by `anchor.starts_with(r)`,
/// so the paths share a prefix on purpose.
fn repos() -> Vec<PathBuf> {
    vec![
        PathBuf::from("/work/repo1"),
        PathBuf::from("/work/repo2"),
        PathBuf::from("/work/repo3"),
    ]
}

#[test]
fn follow_anchor_without_saved_selects_repo_containing_anchor() {
    // Fresh tab, no prior manual pick: follow the anchor to the repo it's in.
    let repos = repos();
    let selected = pick_selected_repo(&repos, Path::new("/work/repo1/src"), true, None, None);
    assert_eq!(selected, Some(0));
}

#[test]
fn follow_anchor_restores_saved_selection_over_anchor_repo() {
    // The reported bug: the anchor lives in repo1, but the user had manually
    // picked repo3 for this tab. Following the anchor must NOT snap back to
    // repo1 — the saved choice wins.
    let repos = repos();
    let saved = PathBuf::from("/work/repo3");
    let selected = pick_selected_repo(
        &repos,
        Path::new("/work/repo1/src"),
        true,
        None,
        Some(&saved),
    );
    assert_eq!(selected, Some(2));
}

#[test]
fn follow_anchor_falls_back_to_anchor_when_saved_repo_gone() {
    // The saved repo no longer exists in the discovered list (e.g. deleted):
    // fall through to following the anchor.
    let repos = repos();
    let saved = PathBuf::from("/work/removed");
    let selected = pick_selected_repo(
        &repos,
        Path::new("/work/repo2/deep/dir"),
        true,
        None,
        Some(&saved),
    );
    assert_eq!(selected, Some(1));
}

#[test]
fn follow_anchor_keeps_previous_when_anchor_outside_all_repos() {
    // Anchor isn't inside any discovered repo and nothing is saved: keep the
    // previously selected repo rather than jumping to the first.
    let repos = repos();
    let previous = PathBuf::from("/work/repo3");
    let selected = pick_selected_repo(&repos, Path::new("/elsewhere"), true, Some(&previous), None);
    assert_eq!(selected, Some(2));
}

#[test]
fn follow_anchor_falls_back_to_first_when_nothing_matches() {
    let repos = repos();
    let selected = pick_selected_repo(&repos, Path::new("/elsewhere"), true, None, None);
    assert_eq!(selected, Some(0));
}

#[test]
fn no_follow_keeps_previous_and_ignores_saved_and_anchor() {
    // Refresh / scan-depth change: keep the current repo. The saved selection
    // and the anchor's own repo are both irrelevant here.
    let repos = repos();
    let previous = PathBuf::from("/work/repo2");
    let saved = PathBuf::from("/work/repo3");
    let selected = pick_selected_repo(
        &repos,
        Path::new("/work/repo1/src"),
        false,
        Some(&previous),
        Some(&saved),
    );
    assert_eq!(selected, Some(1));
}

#[test]
fn no_follow_falls_back_to_first_when_previous_gone() {
    let repos = repos();
    let previous = PathBuf::from("/work/removed");
    let selected = pick_selected_repo(
        &repos,
        Path::new("/work/repo1"),
        false,
        Some(&previous),
        None,
    );
    assert_eq!(selected, Some(0));
}

#[test]
fn empty_repo_list_selects_nothing() {
    let repos: Vec<PathBuf> = Vec::new();
    assert_eq!(
        pick_selected_repo(&repos, Path::new("/work/repo1"), true, None, None),
        None
    );
    assert_eq!(
        pick_selected_repo(&repos, Path::new("/work/repo1"), false, None, None),
        None
    );
}

/// Builds a local-branch [`BranchRef`] from a display name (its full ref is
/// `refs/heads/<name>`); enough for the summary tests, which only read
/// `display_name` / `ref_name`.
fn local_branch(name: &str) -> BranchRef {
    BranchRef {
        display_name: name.to_string(),
        ref_name: format!("refs/heads/{name}"),
        kind: RefKind::LocalBranch,
    }
}

#[test]
fn summary_empty_selection_is_show_all() {
    let branches = vec![local_branch("main"), local_branch("dev")];
    assert_eq!(branch_summary_text(&branches, &HashSet::new()), "Show All");
}

#[test]
fn summary_single_selection_is_the_branch_name() {
    let branches = vec![local_branch("main"), local_branch("dev")];
    let selected = HashSet::from(["refs/heads/dev".to_string()]);
    assert_eq!(branch_summary_text(&branches, &selected), "dev");
}

#[test]
fn summary_multi_selection_joins_in_list_order() {
    // The selection set is unordered; the summary must follow `branches` order
    // (not insertion order) so the button text is stable.
    let branches = vec![
        local_branch("main"),
        local_branch("dev"),
        local_branch("feature"),
    ];
    let selected = HashSet::from([
        "refs/heads/feature".to_string(),
        "refs/heads/main".to_string(),
    ]);
    assert_eq!(branch_summary_text(&branches, &selected), "main, feature");
}

/// The commit details' new elements in the parents they're laid out in; a layout panic fails.
#[test]
fn detail_elements_lay_out() {
    super::super::test_support::lay_out(|appearance| {
        let commit = CommitNode {
            hash: "0123456789abcdef".into(),
            short_hash: "01234567".into(),
            parents: vec!["aaaaaaaaaaaa".into(), "bbbbbbbbbbbb".into()],
            author_name: "Ada Lovelace".into(),
            author_email: "ada@example.com".into(),
            author_time: 0,
            subject: "Merge".into(),
            body_preview: String::new(),
            refs: Vec::new(),
        };
        let states: Vec<MouseStateHandle> = (0..DETAIL_HASH_CHIPS)
            .map(|_| MouseStateHandle::default())
            .collect();
        Flex::column()
            .with_child(with_avatar(
                &commit.author_name,
                &commit.author_email,
                22.,
                true,
                Empty::new().finish(),
                appearance,
            ))
            .with_child(render_hash_chips(&commit, &states, appearance))
            .with_child(render_change_bar(3, 1, appearance))
            .with_child(render_status_badge(FileStatus::Renamed, appearance))
            .finish()
    });
}

/// Two fetches in one repository race for the ref locks. That isn't an
/// unreachable remote, so the banner must not say so.
#[test]
fn fetch_error_message_names_a_concurrent_fetch() {
    // Real stderr from two overlapping `git fetch --prune` runs.
    let raw = "Git command failed: error: cannot lock ref 'refs/remotes/origin/b1': is at \
               a770e12 but expected e99830a\nerror: cannot lock ref 'refs/remotes/origin/b10': \
               is at a770e12 but expected e99830a\n, ";
    let message = fetch_error_message(raw);
    assert!(
        message.starts_with("Another git fetch was running"),
        "{message}"
    );
}

#[test]
fn fetch_error_message_reports_an_unreachable_remote() {
    for raw in [
        "git fetch timed out after 10s",
        "Git command failed: fatal: unable to access 'https://example.com/r.git/': Could not \
         resolve host: example.com\n, ",
        "Git command failed: ssh: connect to host example.com port 22: Connection refused\n\
         fatal: Could not read from remote repository.\n, ",
    ] {
        assert_eq!(
            fetch_error_message(raw),
            "Couldn't reach remote — showing local graph.",
            "{raw}"
        );
    }
}

#[test]
fn fetch_error_message_shows_other_git_errors() {
    let raw = "Git command failed: remote: Repository not found.\nfatal: repository \
               'https://example.com/r.git/' not found\n, ";
    assert_eq!(
        fetch_error_message(raw),
        "Fetch failed: remote: Repository not found. — showing local graph."
    );
}

/// The Pull / Push / Stash / Pop buttons stay while a reload runs over a graph
/// already on screen, instead of disappearing until it lands.
#[test]
fn header_ops_stay_visible_while_reloading_a_shown_graph() {
    assert!(header_ops_visible(&LoadState::Loaded, true));
    assert!(header_ops_visible(&LoadState::Loading, true));
    assert!(!header_ops_visible(&LoadState::Loading, false));
    assert!(!header_ops_visible(&LoadState::NoRepo, false));
    assert!(!header_ops_visible(&LoadState::Error("boom".into()), false));
}

#[test]
fn relative_time_covers_every_range() {
    assert_eq!(relative_time(5), "just now");
    assert_eq!(relative_time(60), "1 minute ago");
    assert_eq!(relative_time(7_200), "2 hours ago");
    assert_eq!(relative_time(3 * 86_400), "3 days ago");
    assert_eq!(relative_time(65 * 86_400), "2 months ago");
    assert_eq!(relative_time(800 * 86_400), "2 years ago");
}

#[test]
fn nested_file_tree_rows_lay_out() {
    super::super::test_support::lay_out(|appearance| {
        Flex::column()
            .with_child(render_file_tree_row(
                Some(true),
                Icon::Folder,
                None,
                "src",
                0,
                None,
                1,
                1,
                MouseStateHandle::default(),
                GitGraphAction::ToggleDir("src".into()),
                appearance,
            ))
            .with_child(render_file_tree_row(
                None,
                Icon::File,
                Some(FileStatus::Added),
                "deep.rs",
                3,
                Some((5, 0)),
                1,
                1,
                MouseStateHandle::default(),
                GitGraphAction::OpenFileDiff(0),
                appearance,
            ))
            .finish()
    });
}

#[test]
fn sync_ops_follow_the_upstream() {
    use super::super::data::Upstream;

    let tracking = |ahead, behind| HeadStatus {
        branch: Some("feat".into()),
        upstream: Some(Upstream {
            remote: "origin".into(),
            branch: "feat".into(),
            ahead,
            behind,
        }),
    };

    let (pull, push) = sync_ops(&tracking(0, 3));
    assert_eq!(
        pull,
        Some(GitWriteOp::Pull {
            remote: "origin".into(),
            branch: "feat".into(),
        })
    );
    assert_eq!(push, None, "nothing to push when not ahead");

    let (_, push) = sync_ops(&tracking(2, 0));
    assert_eq!(
        push,
        Some(GitWriteOp::PushBranch {
            remote: "origin".into(),
            branch: "feat".into(),
            force: false,
            set_upstream: false,
        })
    );

    let untracked = HeadStatus {
        branch: Some("new".into()),
        upstream: None,
    };
    let (pull, push) = sync_ops(&untracked);
    assert_eq!(pull, None);
    assert_eq!(
        push,
        Some(GitWriteOp::PushBranch {
            remote: DEFAULT_PUSH_REMOTE.into(),
            branch: "new".into(),
            force: false,
            set_upstream: true,
        })
    );

    assert_eq!(sync_ops(&HeadStatus::default()), (None, None));
}

#[test]
fn sync_tooltips_describe_the_upstream() {
    use super::super::data::Upstream;

    let tracking = |ahead, behind| HeadStatus {
        branch: Some("feat".into()),
        upstream: Some(Upstream {
            remote: "origin".into(),
            branch: "feat".into(),
            ahead,
            behind,
        }),
    };
    assert_eq!(
        sync_tooltips(&tracking(0, 0)),
        (
            "Pull from origin/feat".to_string(),
            "Push (up to date with origin/feat)".to_string()
        )
    );
    assert_eq!(
        sync_tooltips(&tracking(2, 3)),
        (
            "Pull from origin/feat (3 behind)".to_string(),
            "Push to origin/feat (2 ahead)".to_string()
        )
    );
    let (pull, push) = sync_tooltips(&HeadStatus {
        branch: Some("new".into()),
        upstream: None,
    });
    assert_eq!(pull, "Pull (no upstream branch)");
    assert_eq!(push, format!("Push to {DEFAULT_PUSH_REMOTE} and track it"));
    assert_eq!(
        sync_tooltips(&HeadStatus::default()).0,
        "Pull (detached HEAD)"
    );
}

/// A narrow panel: the right-hand buttons must stay inside it, with the left
/// controls shrinking into the space that's left (they used to keep their full
/// width and push the buttons over the neighbouring pane).
#[test]
fn header_row_keeps_right_controls_inside_a_narrow_panel() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use warpui::platform::WindowStyle;
    use warpui::{
        App, AppContext, Entity, Presenter, TypedActionView, View, ViewContext, WindowInvalidation,
    };

    const PANEL_WIDTH: f32 = 300.;
    const RIGHT_WIDTH: f32 = 150.;

    struct Host;
    impl Entity for Host {
        type Event = ();
    }
    impl View for Host {
        fn ui_name() -> &'static str {
            "GitGraphHeaderTestHost"
        }
        fn render(&self, _: &AppContext) -> Box<dyn Element> {
            let fixed = |id: &str, width: f32| {
                SavePosition::new(
                    ConstrainedBox::new(Empty::new().finish())
                        .with_width(width)
                        .with_height(20.)
                        .finish(),
                    id,
                )
                .finish()
            };
            // Saved positions are recorded inside a `Stack`.
            Stack::new()
                .with_child(
                    Align::new(
                        ConstrainedBox::new(header_row(
                            fixed("left", 400.),
                            fixed("right", RIGHT_WIDTH),
                        ))
                        .with_width(PANEL_WIDTH)
                        .finish(),
                    )
                    .top_left()
                    .finish(),
                )
                .finish()
        }
    }
    impl TypedActionView for Host {
        type Action = ();
        fn handle_action(&mut self, _: &(), _: &mut ViewContext<Self>) {}
    }

    App::test((), |mut app| async move {
        let (window_id, _host) = app.add_window(WindowStyle::NotStealFocus, |_| Host);
        let root_view_id = app.root_view_id(window_id).expect("window has a root view");
        let presenter = Rc::new(RefCell::new(Presenter::new(window_id)));
        app.update({
            let presenter = presenter.clone();
            move |ctx| {
                let invalidation = WindowInvalidation {
                    updated: [root_view_id].into_iter().collect(),
                    ..Default::default()
                };
                presenter.borrow_mut().invalidate(invalidation, ctx);
                presenter
                    .borrow_mut()
                    .build_scene(vec2f(800., 200.), 1., None, ctx);
            }
        });
        let position = |id: &str| {
            app.read(|ctx| ctx.element_position_by_id_at_last_frame(window_id, id))
                .unwrap_or_else(|| panic!("{id} group was laid out"))
        };
        let (left, right) = (position("left"), position("right"));

        assert_eq!(right.width(), RIGHT_WIDTH, "the buttons keep their size");
        assert!(
            right.max_x() <= PANEL_WIDTH + 0.5,
            "buttons end at {} past the {PANEL_WIDTH}px panel",
            right.max_x()
        );
        assert!(
            left.max_x() <= right.min_x() + 0.5,
            "left controls ({left:?}) overlap the buttons ({right:?})"
        );
    });
}
