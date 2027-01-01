mod common;
mod phone;

use std::time::Duration;

use common::*;
use phone::*;
use serde_json::json;
use x100_client::{Client, ClientError};
use x100_core::action::{AskMeAbout, Decision};
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, MessageId, ProjectId};
use x100_core::message::Route;
use x100_core::outside::Outside;
use x100_core::project::SettingChange;
use x100_core::thread::ItemBody;
use x100_proto::*;

const SCRIPT: &str = r#"
[harness]
name = "fake-neighbours"

[[model]]
model = "fake-one"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "Which port does the API use?" }
steps = [
  { call = { message = { to = { agent = "{{input:From}}" }, body = "It uses 8080.", attachments = [], in_reply_to = "{{input:Message}}" } } },
  { text = "Answered the other project." },
]

[[turn]]
when = { input_contains = "It uses 8080." }
steps = [{ text = "The API is on 8080." }]

[[turn]]
when = { input_contains = "ASK" }
repeat = true
steps = [
  { call = { other_agents = {} } },
  { call = { message = { to = { agent = "{{input:Other}}" }, body = "Which port does the API use?", attachments = [] } } },
  { text = "Asked." },
]

[[turn]]
repeat = true
steps = [{ text = "heard: {{input}}" }]
"#;

const LOOK_EVERY: Duration = Duration::from_millis(200);

struct Computer {
    env: Env,
    client: Client,
    stop: x100d::Stop,
    task: tokio::task::JoinHandle<x100d::Ended>,
}

impl Computer {
    async fn start() -> Computer {
        let env = Env::new();
        std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
        let mut config = env.config();
        config.computer_look_every = LOOK_EVERY;
        let daemon = x100d::Daemon::start(config)
            .await
            .expect("the daemon starts");
        let stop = daemon.stop_handle();
        let task = tokio::spawn(daemon.run());
        let client = env.client().await;
        any_host::on_any_host(&client).await;
        let computer = Computer {
            env,
            client,
            stop,
            task,
        };
        computer.gateway(true, Some(0)).await;
        computer
    }

    async fn stopped(self) {
        self.stop.now();
        self.task.await.unwrap();
    }

    async fn gateway(&self, enabled: bool, port: Option<u16>) -> GatewayState {
        self.client
            .request(SetGateway {
                enabled,
                address: Some("127.0.0.1".into()),
                port,
                advertise: None,
            })
            .await
            .expect("the gateway is set")
    }

    async fn code(&self) -> PairingOffer {
        self.client.request(InviteComputer {}).await.unwrap()
    }

    async fn link(&self, code: &Secret) -> Result<ComputerInfo, RpcError> {
        let code = Secret::new(code.expose());
        match self.client.request(LinkComputer { code }).await {
            Ok(info) => Ok(info),
            Err(ClientError::Rpc(e)) => Err(e),
            Err(e) => panic!("not a protocol error: {e}"),
        }
    }

    async fn computers(&self) -> Vec<ComputerInfo> {
        let listed = self.client.request(ListComputers {}).await.unwrap();
        listed.computers
    }

    async fn phones(&self) -> Vec<DeviceInfo> {
        self.client.request(ListDevices {}).await.unwrap().devices
    }

    async fn pair(&self, phone: &Phone) -> PairingOffer {
        let offer = self.client.request(PairGateway {}).await.unwrap();
        let mut link = Link::open(&offer).await;
        let redeemed = link.redeem(offer.secret.expose(), phone).await;
        assert_eq!(redeemed, Ok(json!({})));
        offer
    }

    async fn until_linked(&self, reachable: bool) -> ComputerInfo {
        eventually("the linked computer is as expected", async || {
            let [computer] = self.computers().await.try_into().ok()?;
            let computer: ComputerInfo = computer;
            (computer.reachable == reachable).then_some(computer)
        })
        .await
    }

    async fn until_phones(&self, count: usize) -> Vec<DeviceInfo> {
        eventually("the phones are as many as expected", async || {
            let phones = self.phones().await;
            (phones.len() == count).then_some(phones)
        })
        .await
    }

    async fn lead(&self, project: ProjectId) -> AgentId {
        until(&self.client, project, "the project has a lead", |p| {
            p.project().map(|p| p.lead)
        })
        .await
    }

    async fn say(&self, project: ProjectId, body: String) {
        self.client
            .request(SendChat {
                target: None,
                project,
                body,
                attachments: vec![],
                in_reply_to: None,
                pick: None,
            })
            .await
            .unwrap();
    }

    async fn follow<T>(
        &self,
        project: ProjectId,
        what: &str,
        f: impl Fn(&ProjectState) -> Option<T>,
    ) -> T {
        self.client
            .wait_for(WAIT, |s| s.projects.get(&project).and_then(&f))
            .await
            .unwrap_or_else(|e| panic!("never: {what}: {e}"))
    }

    async fn until_said(&self, project: ProjectId, words: &str) {
        self.until_said_times(project, words, 1).await;
    }

    async fn until_said_times(&self, project: ProjectId, words: &str, times: usize) {
        self.follow(project, words, |p| {
            let said = p.messages().filter(|m| m.message.body == words).count();
            (said >= times).then_some(())
        })
        .await;
    }
}

async fn eventually<T>(what: &str, look: impl AsyncFn() -> Option<T>) -> T {
    tokio::time::timeout(WAIT, async {
        loop {
            if let Some(found) = look().await {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("never: {what}"))
}

async fn linked() -> (Computer, Computer) {
    let (pc, mac) = (Computer::start().await, Computer::start().await);
    pc.link(&mac.code().await.uri).await.expect("they link");
    pc.until_linked(true).await;
    mac.until_linked(true).await;
    (pc, mac)
}

fn outside_messages(p: &ProjectState) -> Vec<(Route, String, Outside)> {
    p.messages()
        .filter_map(|m| {
            let outside = m.message.outside.clone()?;
            Some((m.message.route, m.message.body.clone(), outside))
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agents_of_two_projects_on_one_computer_write_to_each_other() {
    let pc = Computer::start().await;
    let site = create_project(&pc.client, &pc.env, "site").await;
    let api = create_project(&pc.client, &pc.env, "api").await;
    asks_and_is_answered((&pc, site), (&pc, api), None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agents_on_two_linked_computers_write_to_each_other() {
    let (pc, mac) = linked().await;
    let site = create_project(&pc.client, &pc.env, "site").await;
    let api = create_project(&mac.client, &mac.env, "api").await;
    let name = pc.computers().await[0].name.clone();
    asks_and_is_answered((&pc, site), (&mac, api), Some(name)).await;
}

async fn asks_and_is_answered(
    (asker, site): (&Computer, ProjectId),
    (answerer, api): (&Computer, ProjectId),
    computer: Option<String>,
) {
    let (from, to) = (asker.lead(site).await, answerer.lead(api).await);
    asker.say(site, format!("ASK\nOther: {to}")).await;
    asker.until_said(site, "The API is on 8080.").await;
    let sides = [
        (
            asker,
            site,
            "api",
            [
                Route::ToOutside { from, to },
                Route::FromOutside { from: to, to: from },
            ],
        ),
        (
            answerer,
            api,
            "site",
            [
                Route::FromOutside { from, to },
                Route::ToOutside { from: to, to: from },
            ],
        ),
    ];
    for (side, project, other, routes) in sides {
        let seen = side
            .follow(project, "both messages", |p| {
                let seen = outside_messages(p);
                (seen.len() == 2).then_some(seen)
            })
            .await;
        for ((route, body, outside), (expected, words)) in seen.iter().zip(
            routes
                .into_iter()
                .zip(["Which port does the API use?", "It uses 8080."]),
        ) {
            assert_eq!((route, body.as_str()), (&expected, words));
            assert_eq!(outside.project_name, other);
            assert_eq!(outside.computer, computer);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_phone_paired_with_one_computer_reads_the_other_and_is_revoked_on_both() {
    let (pc, mac) = linked().await;
    let phone = Phone::new();
    let offer = pc.pair(&phone).await;
    assert_eq!(mac.until_phones(1).await[0].name, "Pixel");

    let mut on_pc = Link::signed_in(&offer, &phone).await;
    let listed = on_pc.call("computers.list", json!({})).await.unwrap();
    let other = PairingOffer {
        gateway: listed["computers"][0]["gateway"].as_str().unwrap().into(),
        fingerprint: listed["computers"][0]["fingerprint"]
            .as_str()
            .unwrap()
            .into(),
        ..offer
    };
    let mut on_mac = Link::signed_in(&other, &phone).await;
    let projects = on_mac.call("projects.list", json!({})).await.unwrap();
    assert_eq!(projects, json!({"projects": []}));
    for (method, params) in [
        ("computers.read", json!({"gateway": other.gateway})),
        ("computers.leave", json!({})),
        ("computers.invite", json!({})),
        ("computers.link", json!({"code": "x"})),
    ] {
        assert_eq!(
            on_mac.call(method, params).await,
            code(ErrorCode::Rejected),
            "{method}"
        );
    }

    let device = mac.phones().await[0].device;
    let revoked = mac.client.request(RevokeDevice { device }).await.unwrap();
    assert_eq!(revoked, RevokedDevice::default());
    assert_eq!(pc.phones().await, []);
    on_mac.closed().await;
    on_pc.closed().await;
    assert_eq!(
        Link::open(&other).await.sign_in(&phone).await,
        code(ErrorCode::NotFound)
    );

    pc.pair(&phone).await;
    mac.until_phones(1).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shared_phone_leaves_with_its_computer_unless_it_was_paired_here_too() {
    let (pc, mac) = linked().await;
    let (shared, both) = (Phone::new(), Phone::new());
    pc.pair(&shared).await;
    pc.pair(&both).await;
    let before = mac.until_phones(2).await;
    let offer = mac.pair(&both).await;
    assert_eq!(mac.phones().await.len(), before.len());
    let mut kept = Link::signed_in(&offer, &both).await;

    let computer = pc.computers().await[0].computer;
    pc.client
        .request(UnlinkComputer { computer })
        .await
        .unwrap();
    assert_eq!(pc.computers().await, []);
    eventually("the other computer forgot the link", async || {
        mac.computers().await.is_empty().then_some(())
    })
    .await;
    assert_eq!(mac.phones().await.len(), 1);
    assert_eq!(pc.phones().await.len(), 2);
    kept.call("projects.list", json!({})).await.unwrap();
    assert_eq!(
        Link::open(&offer).await.sign_in(&shared).await,
        code(ErrorCode::NotFound)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computer_that_was_off_is_found_again_at_its_new_address() {
    let (pc, mac) = linked().await;
    let old = pc.computers().await[0].gateway.clone();
    mac.gateway(false, None).await;
    let away = pc.until_linked(false).await;
    assert!(away.problem.is_some());
    mac.gateway(true, Some(0)).await;
    let back = pc.until_linked(true).await;
    assert_ne!(back.gateway, old);
    mac.until_linked(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unlinking_a_computer_missed_reaches_it_when_it_is_back() {
    let (pc, mac) = linked().await;
    mac.gateway(false, None).await;
    let computer = pc.until_linked(false).await.computer;
    pc.client
        .request(UnlinkComputer { computer })
        .await
        .unwrap();
    assert_eq!(mac.computers().await.len(), 1);
    mac.gateway(true, Some(0)).await;
    eventually("the link ends there too", async || {
        mac.computers().await.is_empty().then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_to_a_computer_that_is_off_is_refused_to_its_sender() {
    let (pc, mac) = linked().await;
    let site = create_project(&pc.client, &pc.env, "site").await;
    let api = create_project(&mac.client, &mac.env, "api").await;
    let to = mac.lead(api).await;
    tokio::time::sleep(LOOK_EVERY * 3).await;
    mac.stopped().await;
    pc.until_linked(false).await;
    pc.say(site, format!("ASK\nOther: {to}")).await;
    pc.until_said(site, "Asked.").await;
    let threads = pc
        .client
        .request(ListThreads {
            project: site,
            agent: Some(pc.lead(site).await),
            task: None,
        })
        .await
        .unwrap();
    let thread = threads.threads[0].key.clone().into();
    let read = ReadThread {
        project: site,
        thread,
        after: None,
        limit: 500,
    };
    let rows = pc.client.request(read).await.unwrap().slice.rows;
    let refused = rows
        .iter()
        .find_map(|row| match &row.body {
            ItemBody::ToolResult {
                output,
                is_error: true,
                ..
            } => Some(output),
            _ => None,
        })
        .expect("the message was refused");
    assert!(refused.contains("cannot be reached now"), "{refused}");
    let sent = until(&pc.client, site, "the project", |p| {
        Some(outside_messages(p))
    })
    .await;
    assert_eq!(sent, []);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_code_links_once_and_only_another_computer() {
    let (pc, mac) = (Computer::start().await, Computer::start().await);
    let code = mac.code().await;
    let why = mac.link(&code.uri).await.unwrap_err();
    assert_eq!(why.code, ErrorCode::Rejected);
    assert!(
        why.message.contains("this computer's own"),
        "{}",
        why.message
    );
    let why = pc.link(&Secret::new("x100://pair?a=b")).await.unwrap_err();
    assert_eq!(why.code, ErrorCode::InvalidRequest);
    pc.link(&code.uri).await.expect("the code still links");
    let why = pc.link(&code.uri).await.unwrap_err();
    assert!(
        why.message.contains("used or has expired"),
        "{}",
        why.message
    );
    let first = pc.computers().await[0].computer;
    let again = pc.link(&mac.code().await.uri).await.unwrap();
    assert_ne!(again.computer, first);
    assert_eq!(pc.computers().await.len(), 1);
    assert_eq!(mac.computers().await.len(), 1);
    mac.gateway(false, None).await;
    let refused = mac.client.request(InviteComputer {}).await.unwrap_err();
    assert!(matches!(refused, ClientError::Rpc(e) if e.code == ErrorCode::WrongState));
    assert!(!mac.computers().await[0].reachable);
}

async fn joined(pc: &Computer, mac: &Computer) -> Link {
    let (stranger, offer, behind) = (Phone::new(), pc.code().await, mac.code().await);
    let mut link = Link::open(&offer).await;
    let join = json!({
        "secret": offer.secret.expose(),
        "name": "Laptop",
        "key": stranger.public(),
        "gateway": behind.gateway,
        "fingerprint": behind.fingerprint,
    });
    link.call("computers.join", join).await.unwrap();
    Link::signed_in(&offer, &stranger).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_from_outside_answers_only_what_its_two_agents_wrote() {
    let (pc, mac) = linked().await;
    let site = create_project(&pc.client, &pc.env, "site").await;
    let to = pc.lead(site).await;
    pc.say(site, "Only for the lead.".into()).await;
    let private = pc
        .follow(site, "the builder's message", |p| {
            p.messages()
                .find(|m| m.message.body == "Only for the lead.")
                .map(|m| m.message.id)
        })
        .await;

    let mut link = joined(&pc, &mac).await;
    let from = mac
        .lead(create_project(&mac.client, &mac.env, "api").await)
        .await;
    let mut last = private;
    for (id, body, answers) in [(1, "First.", None), (2, "Second.", Some(()))] {
        let id = MessageId::from_u128(id);
        let message = json!({
            "id": id,
            "from": from,
            "sender": {"project": site, "project_name": "api", "agent_name": "Lead"},
            "to": to,
            "body": body,
            "in_reply_to": last,
        });
        link.call("computers.deliver", message).await.unwrap();
        let held = pc
            .follow(site, body, |p| {
                p.messages()
                    .find(|m| m.message.id == id)
                    .map(|m| m.message.in_reply_to)
            })
            .await;
        assert_eq!(held, answers.map(|()| last), "{body}");
        last = id;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revoking_a_phone_names_the_computer_that_could_not_be_told() {
    let (pc, mac) = linked().await;
    let phone = Phone::new();
    pc.pair(&phone).await;
    let device = mac.until_phones(1).await[0].device;
    mac.gateway(false, None).await;
    let name = pc.until_linked(false).await.name;
    let revoked = pc.client.request(RevokeDevice { device }).await.unwrap();
    assert_eq!(revoked.still_accepted_on, [name]);
    assert_eq!(pc.phones().await, []);
    assert_eq!(mac.phones().await.len(), 1);
    mac.gateway(true, Some(0)).await;
    mac.until_phones(0).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_phone_paired_with_both_before_they_were_linked_is_revoked_on_both() {
    let (pc, mac) = (Computer::start().await, Computer::start().await);
    let phone = Phone::new();
    let offers = [pc.pair(&phone).await, mac.pair(&phone).await];
    assert_ne!(pc.phones().await[0].device, mac.phones().await[0].device);
    pc.link(&mac.code().await.uri).await.expect("they link");
    pc.until_linked(true).await;
    mac.until_linked(true).await;

    let device = pc.phones().await[0].device;
    let revoked = pc.client.request(RevokeDevice { device }).await.unwrap();
    assert_eq!(revoked, RevokedDevice::default());
    tokio::time::sleep(LOOK_EVERY * 5).await;
    for (computer, offer) in [&pc, &mac].into_iter().zip(&offers) {
        assert_eq!(computer.phones().await, []);
        assert_eq!(
            Link::open(offer).await.sign_in(&phone).await,
            code(ErrorCode::NotFound)
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_revoked_phone_does_not_come_back_from_a_computer_two_links_away() {
    let [near, middle, far] = [
        Computer::start().await,
        Computer::start().await,
        Computer::start().await,
    ];
    let phone = Phone::new();
    near.pair(&phone).await;
    far.pair(&phone).await;
    for other in [&near, &far] {
        let code = other.code().await;
        middle.link(&code.uri).await.expect("they link");
        other.until_linked(true).await;
    }
    middle.until_phones(1).await;
    far.gateway(false, None).await;
    eventually("the far computer is out of reach", async || {
        let linked = middle.computers().await;
        (linked.iter().filter(|c| c.reachable).count() == 1).then_some(())
    })
    .await;

    let device = near.phones().await[0].device;
    let revoked = near.client.request(RevokeDevice { device }).await.unwrap();
    assert_eq!(revoked, RevokedDevice::default());
    assert_eq!(middle.phones().await, []);
    assert_eq!(far.phones().await.len(), 1);
    far.gateway(true, Some(0)).await;
    far.until_phones(0).await;
    tokio::time::sleep(LOOK_EVERY * 5).await;
    for computer in [&near, &middle, &far] {
        assert_eq!(computer.phones().await, []);
    }

    far.pair(&phone).await;
    middle.until_phones(1).await;
    assert_eq!(near.phones().await, []);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computer_takes_only_so_much_however_much_another_sends() {
    let (pc, mac) = linked().await;
    let site = create_project(&pc.client, &pc.env, "site").await;
    let to = pc.lead(site).await;
    pc.client
        .request(PauseProject { project: site })
        .await
        .unwrap();
    let mut link = joined(&pc, &mac).await;
    let message = |id: u128, writer: u128, body: &str| {
        json!({
            "id": MessageId::from_u128(id),
            "from": AgentId::from_u128(writer),
            "sender": {"project": site, "project_name": "api", "agent_name": "Lead"},
            "to": to,
            "body": body,
        })
    };
    for body in [" ".to_owned(), "x".repeat(20_001)] {
        let refused = link.call("computers.deliver", message(1, 1, &body)).await;
        assert_eq!(refused, code(ErrorCode::Rejected));
    }
    for id in 0..240 {
        let (writer, id) = (1 + id / 60, 1 + id);
        let taken = link
            .call("computers.deliver", message(id, writer, "Hi."))
            .await;
        assert_eq!(taken, Ok(json!({})), "{id}");
        if id == 60 {
            let refused = link.call("computers.deliver", message(900, 1, "Hi.")).await;
            assert_eq!(refused, code(ErrorCode::Rejected));
        }
    }
    let refused = link.call("computers.deliver", message(901, 9, "Hi.")).await;
    assert_eq!(refused, code(ErrorCode::Rejected));
    let again = link.call("computers.deliver", message(60, 1, "Hi.")).await;
    assert_eq!(again, Ok(json!({})));
    let held = until(&pc.client, site, "the project", |p| {
        Some(outside_messages(p).len())
    })
    .await;
    assert_eq!(held, 240);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_to_another_project_waits_for_a_builder_who_decides_everything() {
    let (pc, mac) = linked().await;
    let site = create_project(&pc.client, &pc.env, "site").await;
    let api = create_project(&mac.client, &mac.env, "api").await;
    let to = mac.lead(api).await;
    pc.client
        .change_setting(site, SettingChange::AskMeAbout(AskMeAbout::EveryDecision))
        .await
        .unwrap();
    let computer = pc.computers().await[0].name.clone();

    for (round, decision) in [(1, Decision::Denied), (2, Decision::Approved)] {
        pc.say(site, format!("ASK\nOther: {to}")).await;
        let (action, shown) = pc
            .follow(site, "the message is held", |p| {
                let held = p.held_actions().next()?;
                Some((held.action.id, x100_gate::Shown::of(p, held)?))
            })
            .await;
        let goes_to = format!("of api on {computer}.");
        assert!(shown.why.contains(&goes_to), "{}", shown.why);
        assert!(
            shown.what.ends_with("\nWhich port does the API use?"),
            "{}",
            shown.what
        );
        pc.until_said_times(site, "Asked.", round).await;
        let arrived = until(&mac.client, api, "the project", |p| {
            Some(outside_messages(p))
        })
        .await;
        assert_eq!(arrived, []);
        pc.client
            .request(DecideAction {
                project: site,
                action,
                decision,
            })
            .await
            .unwrap();
    }
    mac.follow(api, "the approved message", |p| {
        (!outside_messages(p).is_empty()).then_some(())
    })
    .await;
    pc.until_said(site, "The API is on 8080.").await;
    let sent = until(&pc.client, site, "the project", |p| {
        Some(outside_messages(p).len())
    })
    .await;
    assert_eq!(sent, 2);
}
