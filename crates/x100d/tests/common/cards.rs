use std::time::{Duration, Instant};

use x100_client::Client;
use x100_core::id::ProjectId;
use x100_core::need::Need;
use x100_core::thread::{ItemBody, ThreadAddress, ThreadItem};
use x100_proto::ReadThread;

pub async fn lead_rows(client: &Client, project: ProjectId) -> Vec<ThreadItem> {
    let mut rows = Vec::new();
    let mut after = None;
    loop {
        let page = client
            .request(ReadThread {
                project,
                thread: ThreadAddress::lead(),
                after,
                limit: 500,
            })
            .await
            .expect("the lead thread is read");
        rows.extend(page.slice.rows);
        if !page.slice.more {
            return rows;
        }
        after = page.slice.cursor;
    }
}

pub fn need(row: &ThreadItem) -> Option<&Need> {
    match &row.body {
        ItemBody::Need { need } => Some(need),
        _ => None,
    }
}

pub async fn cards(client: &Client, project: ProjectId) -> Vec<ThreadItem> {
    let mut rows = lead_rows(client, project).await;
    rows.retain(|r| need(r).is_some());
    rows
}

pub async fn until_card(
    client: &Client,
    project: ProjectId,
    what: &str,
    f: impl Fn(&Need) -> bool,
) -> ThreadItem {
    let deadline = Instant::now() + super::WAIT;
    loop {
        let rows = cards(client, project).await;
        if let Some(row) = rows.iter().find(|r| need(r).is_some_and(&f)) {
            return row.clone();
        }
        assert!(
            Instant::now() < deadline,
            "timed out until {what}: {:#?}",
            rows.iter().filter_map(need).collect::<Vec<_>>()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

pub async fn until_settled(client: &Client, project: ProjectId, card: &ThreadItem) -> ThreadItem {
    let deadline = Instant::now() + super::WAIT;
    loop {
        let rows = cards(client, project).await;
        let found: Vec<_> = rows.iter().filter(|r| r.item_id == card.item_id).collect();
        assert_eq!(found.len(), 1, "one row for {}: {rows:#?}", card.item_id);
        let row = found[0];
        if need(row).is_some_and(|n| !n.is_open()) {
            assert_eq!(row.position, card.position, "settled in place");
            assert!(!row.streaming, "a settled card is final");
            return row.clone();
        }
        assert!(
            Instant::now() < deadline,
            "timed out until {} is settled: {row:#?}",
            card.item_id
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
