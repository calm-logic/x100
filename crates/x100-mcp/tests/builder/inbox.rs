use super::*;

pub(crate) fn terminal_waiting(daemon: &Daemon) -> Vec<(String, String)> {
    let out = Command::new(binary_of("x100", "x100-tui"))
        .arg("--socket")
        .arg(daemon.socket())
        .arg("waiting")
        .output()
        .expect("x100 runs");
    assert!(out.status.success(), "x100 waiting: {out:?}");
    String::from_utf8(out.stdout)
        .expect("text")
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            assert_eq!(f.len(), 5, "a row of x100 waiting: {l}");
            (f[2].to_owned(), f[4].to_owned())
        })
        .collect()
}

pub(crate) fn mcp_waiting(inbox: &str) -> Vec<(String, String)> {
    inbox
        .lines()
        .filter(|l| !l.starts_with("    ") && l.contains(" · since "))
        .map(|l| {
            let f: Vec<&str> = l.splitn(4, " · ").collect();
            assert_eq!(f.len(), 4, "a line of inbox: {l}");
            (f[1].to_owned(), f[3].to_owned())
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_terminal_and_mcp_list_the_same_waiting_items() {
    let Session {
        daemon,
        mut server,
        mcp,
    } = session(SCRIPT).await;
    let created = call(
        &mcp,
        "new_project",
        json!({ "kind":"new", "name":"Fernleaf", "message": "Build the MCP demo" }),
    )
    .await;
    let question = wait_for_since(
        &mcp,
        "inbox",
        "The project lead asks: Blue or green?",
        after(&created),
    )
    .await;
    assert!(question.contains("Blue or green?"), "{question}");
    let inbox = call(&mcp, "inbox", json!({})).await;
    let over_mcp = mcp_waiting(&inbox);
    assert!(
        over_mcp
            .iter()
            .any(|(kind, what)| kind.contains("Question") && what.contains("Blue or green?")),
        "{inbox}"
    );
    assert_eq!(terminal_waiting(&daemon), over_mcp, "{inbox}");
    mcp.cancel().await.unwrap();
    let _ = server.wait().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn inbox_lists_an_open_card_and_not_once_it_is_settled() {
    let Session {
        daemon,
        mut server,
        mcp,
    } = session(SCRIPT).await;
    let created = call(
        &mcp,
        "new_project",
        json!({ "kind":"new", "name":"Fernleaf", "message": "Build the MCP demo" }),
    )
    .await;
    wait_for_since(
        &mcp,
        "inbox",
        "The project lead asks: Blue or green?",
        after(&created),
    )
    .await;
    call(&mcp, "pause", json!({})).await;
    let paused = call(&mcp, "inbox", json!({})).await;
    let cards = |inbox: &str| -> Vec<String> {
        mcp_waiting(inbox)
            .into_iter()
            .filter(|(kind, _)| kind == "Paused")
            .map(|(_, what)| what)
            .collect()
    };
    assert_eq!(cards(&paused), ["You paused this project"], "{paused}");
    assert!(paused.contains("settle with `resume`"), "{paused}");
    assert_eq!(terminal_waiting(&daemon), mcp_waiting(&paused), "{paused}");

    let client = Client::connect(Options::new(daemon.socket(), "inbox-test"))
        .await
        .unwrap();
    let project = client.with_state(|s| *s.projects.keys().next().unwrap());
    let open = client
        .request(x100_proto::OpenNeeds { project })
        .await
        .unwrap()
        .needs;
    assert_eq!(open.len(), 1, "{open:#?}");
    let card = open[0].clone();

    call(&mcp, "resume", json!({})).await;
    let read = client
        .request(x100_proto::ReadThread {
            project,
            thread: x100_core::thread::ThreadAddress::lead(),
            after: None,
            limit: 500,
        })
        .await
        .unwrap();
    let row = read
        .slice
        .rows
        .iter()
        .find(|r| r.item_id == card.item_id)
        .expect("the card's row");
    let x100_core::thread::ItemBody::Need { need } = &row.body else {
        panic!("a need: {row:?}")
    };
    let settled = need.settled.expect("resume over MCP settles the card");
    assert_eq!(
        (settled.by, settled.how),
        (
            x100_core::party::Actor::Builder,
            x100_core::need::How::Resumed
        )
    );
    assert_eq!(row.position, card.position, "in place");
    let resumed = call(&mcp, "inbox", json!({})).await;
    assert!(
        cards(&resumed).is_empty(),
        "a settled card is not listed: {resumed}"
    );
    assert!(
        resumed.contains("The project lead asks: Blue or green?"),
        "the question still waits in the dock: {resumed}"
    );
    assert_eq!(
        terminal_waiting(&daemon),
        mcp_waiting(&resumed),
        "{resumed}"
    );
    mcp.cancel().await.unwrap();
    let _ = server.wait().await;
}
