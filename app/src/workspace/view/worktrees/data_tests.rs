use super::*;

const LIST: &str = "worktree /repo\nHEAD aaa\nbranch refs/heads/develop\n\n\
worktree /repo/.claude/worktrees/fix-login\nHEAD bbb\nbranch refs/heads/fix-login\n\n\
worktree /elsewhere/spike\nHEAD ccc\ndetached\nlocked reason\n\n\
worktree /gone\nHEAD ddd\nbranch refs/heads/old\nprunable gitdir file points to non-existent location\n";

#[test]
fn parses_worktree_list() {
    let entries = parse_worktree_list(LIST);
    assert_eq!(entries.len(), 4);
    assert!(entries[0].is_main);
    assert_eq!(entries[0].branch.as_deref(), Some("develop"));
    assert!(!entries[1].is_main);
    assert!(entries[1].is_agent_worktree());
    assert_eq!(entries[1].name(), "fix-login");
    assert_eq!(entries[2].branch, None);
    assert!(entries[2].locked);
    assert!(entries[3].prunable);
    assert!(!entries[0].is_agent_worktree());
}

#[test]
fn branch_origin_reads_the_oldest_reflog_entry() {
    let reflog = "c2\u{1f}commit: more\nc1\u{1f}branch: Created from develop\n";
    assert_eq!(
        parse_branch_origin(reflog),
        Some(BranchOrigin {
            start: "c1".into(),
            from: Some("develop".into())
        })
    );
    let from_head = "c1\u{1f}branch: Created from HEAD\n";
    assert_eq!(parse_branch_origin(from_head).unwrap().from, None);
    assert_eq!(parse_branch_origin(""), None);
}

fn branches(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

#[test]
fn explicit_origin_wins_and_remote_names_map_to_local_branches() {
    let known = branches(&["develop", "main", "feat"]);
    let origin = BranchOrigin {
        start: "c1".into(),
        from: Some("origin/develop".into()),
    };
    let base = choose_base("feat", Some(&origin), &branches(&["main"]), &known, |_| {
        true
    });
    assert_eq!(base.as_deref(), Some("develop"));
}

#[test]
fn created_from_head_picks_the_first_candidate_containing_the_start() {
    let known = branches(&["develop", "main", "feat"]);
    let origin = BranchOrigin {
        start: "c1".into(),
        from: None,
    };
    let candidates = branches(&["feat", "main", "develop"]);
    let base = choose_base("feat", Some(&origin), &candidates, &known, |c| {
        c == "develop"
    });
    assert_eq!(base.as_deref(), Some("develop"));
    let none = choose_base("feat", Some(&origin), &candidates, &known, |_| false);
    assert_eq!(none, None);
}

#[test]
fn without_a_reflog_the_first_other_candidate_is_used() {
    let known = branches(&["develop", "feat"]);
    let base = choose_base(
        "feat",
        None,
        &branches(&["feat", "develop"]),
        &known,
        |_| false,
    );
    assert_eq!(base.as_deref(), Some("develop"));
}

#[test]
fn parses_sessions_and_statuses() {
    let json = r#"{"pid": 42, "sessionId": "s", "cwd": "/repo/.claude/worktrees/x",
        "name": "agent-1", "status": "busy", "updatedAt": 1}"#;
    let session = parse_session(json).unwrap();
    assert_eq!(session.pid, 42);
    assert_eq!(session.status, AgentStatus::Working);
    assert_eq!(session.name, "agent-1");
    assert_eq!(AgentStatus::parse("idle"), AgentStatus::Idle);
    assert_eq!(
        AgentStatus::parse("waiting_for_permission"),
        AgentStatus::Waiting
    );
    assert_eq!(
        AgentStatus::parse("compacting"),
        AgentStatus::Other("compacting".into())
    );
    assert_eq!(parse_session("not json"), None);
}

fn session(pid: u32, cwd: &str, status: AgentStatus) -> AgentSession {
    AgentSession {
        pid,
        name: String::new(),
        cwd: cwd.into(),
        status,
        session_id: None,
        is_subagent: false,
    }
}

#[test]
fn agents_go_to_the_most_specific_worktree() {
    let worktrees = vec![
        PathBuf::from("/repo"),
        PathBuf::from("/repo/.claude/worktrees/x"),
    ];
    let assigned = assign_agents(
        &worktrees,
        vec![
            session(1, "/repo/.claude/worktrees/x/src", AgentStatus::Idle),
            session(2, "/repo", AgentStatus::Working),
            session(3, "/repo/.claude/worktrees/x", AgentStatus::Waiting),
            session(4, "/other", AgentStatus::Working),
            // A sibling folder sharing the prefix is not inside the worktree.
            session(5, "/repo-copy", AgentStatus::Working),
        ],
    );
    assert_eq!(assigned[0].iter().map(|s| s.pid).collect::<Vec<_>>(), [2]);
    assert_eq!(
        assigned[1].iter().map(|s| s.pid).collect::<Vec<_>>(),
        [3, 1]
    );
    assert_eq!(summary_status(&assigned[1]), Some(&AgentStatus::Waiting));
    assert_eq!(summary_status(&[]), None);
}

#[test]
fn parses_ahead_behind() {
    assert_eq!(parse_ahead_behind("3\t5\n"), (5, 3));
    assert_eq!(parse_ahead_behind(""), (0, 0));
}

fn parent_session() -> AgentSession {
    AgentSession {
        pid: 42,
        name: "main".into(),
        cwd: "/repo".into(),
        status: AgentStatus::Idle,
        session_id: Some("0f1e2d3c".into()),
        is_subagent: false,
    }
}

#[test]
fn parses_the_session_id() {
    let json = r#"{"pid":7,"sessionId":"abc","cwd":"/repo","status":"busy"}"#;
    let session = parse_session(json).expect("valid session file");
    assert_eq!(session.session_id.as_deref(), Some("abc"));
    assert!(!session.is_subagent);
}

#[test]
fn a_subagent_spawned_in_a_worktree_works_there() {
    // Real metadata shape from a subagent started with worktree isolation.
    let meta = r#"{"agentType":"general-purpose","isBuiltIn":true,
        "worktreePath":"/repo/.claude/worktrees/agent-ad1","spawnedWithWorktree":true,
        "description":"Finding detail panel redesign","spawnDepth":1}"#;
    let subagent = parse_subagent(meta, "", &parent_session()).expect("running subagent");
    assert_eq!(
        subagent.cwd,
        PathBuf::from("/repo/.claude/worktrees/agent-ad1")
    );
    assert_eq!(subagent.name, "Finding detail panel redesign");
    assert_eq!(subagent.status, AgentStatus::Working);
    assert_eq!(subagent.pid, 42);
    assert!(subagent.is_subagent);
}

#[test]
fn a_finished_subagent_is_not_running() {
    let meta = r#"{"agentType":"general-purpose","worktreePath":"/repo/wt","finished":true}"#;
    assert_eq!(parse_subagent(meta, "", &parent_session()), None);
    assert_eq!(parse_subagent("not json", "", &parent_session()), None);
}

#[test]
fn a_subagent_without_a_worktree_uses_its_transcripts_last_directory() {
    let meta = r#"{"agentType":"implementer","spawnDepth":1}"#;
    // The tail starts mid-line, and the last entries carry no `cwd`.
    let tail = concat!(
        "ated\":true,\"cwd\":\"/repo\"}\n",
        "{\"type\":\"user\",\"cwd\":\"/repo\"}\n",
        "{\"type\":\"assistant\",\"cwd\":\"/repo/.worktrees/task-2\"}\n",
        "{\"type\":\"summary\"}\n",
    );
    let subagent = parse_subagent(meta, tail, &parent_session()).expect("running subagent");
    assert_eq!(subagent.cwd, PathBuf::from("/repo/.worktrees/task-2"));
    assert_eq!(subagent.name, "implementer");

    // Nothing to go on: the parent's directory.
    let subagent = parse_subagent("{}", "", &parent_session()).expect("running subagent");
    assert_eq!(subagent.cwd, PathBuf::from("/repo"));
    assert_eq!(subagent.name, "subagent");
}

#[test]
fn project_folder_names_replace_punctuation() {
    assert_eq!(
        project_dir_name(Path::new("/Users/me/dev/my_app/.claude/worktrees/x")),
        "-Users-me-dev-my-app--claude-worktrees-x"
    );
}

/// The issue's scenario: one session in the main worktree runs three subagents, each in its own
/// worktree. Each worktree shows its subagent; the main one shows only the session.
#[test]
fn subagents_count_on_their_own_worktrees() {
    let projects = tempfile::tempdir().expect("temp dir");
    let parent = parent_session();
    let dir = projects
        .path()
        .join(project_dir_name(&parent.cwd))
        .join("0f1e2d3c")
        .join("subagents");
    std::fs::create_dir_all(&dir).expect("create subagents dir");
    let write = |id: &str, meta: &str| {
        std::fs::write(dir.join(format!("agent-{id}.meta.json")), meta).expect("write meta");
        std::fs::write(
            dir.join(format!("agent-{id}.jsonl")),
            "{\"type\":\"user\",\"cwd\":\"/repo\"}\n",
        )
        .expect("write transcript");
    };
    for task in 1..=3 {
        write(
            &format!("a{task}"),
            &format!(
                r#"{{"description":"Task {task}","worktreePath":"/repo/.claude/worktrees/t{task}"}}"#
            ),
        );
    }
    // Done already: not counted.
    write(
        "a4",
        r#"{"description":"Task 4","worktreePath":"/repo/.claude/worktrees/t1","finished":true}"#,
    );
    // Metadata without a transcript is skipped.
    std::fs::write(
        dir.join("agent-a5.meta.json"),
        r#"{"description":"Orphan"}"#,
    )
    .expect("write meta");

    let subagents = load_subagents_from(projects.path(), &parent);
    assert_eq!(
        subagents
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        ["Task 1", "Task 2", "Task 3"]
    );

    let worktrees = vec![
        PathBuf::from("/repo"),
        PathBuf::from("/repo/.claude/worktrees/t1"),
        PathBuf::from("/repo/.claude/worktrees/t2"),
        PathBuf::from("/repo/.claude/worktrees/t3"),
    ];
    let sessions = std::iter::once(parent).chain(subagents).collect();
    let assigned = assign_agents(&worktrees, sessions);
    assert_eq!(assigned[0].len(), 1, "main keeps only the parent session");
    assert!(!assigned[0][0].is_subagent);
    for agents in &assigned[1..] {
        assert_eq!(agents.len(), 1);
        assert!(agents[0].is_subagent);
        assert_eq!(summary_status(agents), Some(&AgentStatus::Working));
    }
}

/// A session whose project folder is named after a directory it has since left.
#[test]
fn subagents_are_found_when_the_session_moved() {
    let projects = tempfile::tempdir().expect("temp dir");
    let mut parent = parent_session();
    let dir = projects
        .path()
        .join("-somewhere-else")
        .join("0f1e2d3c")
        .join("subagents");
    std::fs::create_dir_all(&dir).expect("create subagents dir");
    std::fs::write(dir.join("agent-a1.meta.json"), r#"{"description":"Task"}"#)
        .expect("write meta");
    std::fs::write(dir.join("agent-a1.jsonl"), "").expect("write transcript");
    assert_eq!(load_subagents_from(projects.path(), &parent).len(), 1);

    parent.session_id = None;
    assert!(load_subagents_from(projects.path(), &parent).is_empty());
}
