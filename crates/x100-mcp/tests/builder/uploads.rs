use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use x100_core::id::{MessageId, ProjectId};

use super::*;

const QUESTIONS: &str = include_str!("../../../x100-orch/tests/scripts-single/questions.toml");

#[derive(Clone)]
enum OnSend {
    AnswerFirst(MessageId),
    LoseTheReply,
}

struct Between {
    daemon: PathBuf,
    other: Client,
    project: ProjectId,
    next: Mutex<Option<OnSend>>,
}

impl Between {
    fn listen(self: &Arc<Self>, at: &Path) {
        let listener = UnixListener::bind(at).expect("the proxy listens");
        let this = Arc::clone(self);
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                tokio::spawn(Arc::clone(&this).carry(client));
            }
        });
    }

    async fn carry(self: Arc<Self>, client: UnixStream) {
        let daemon = UnixStream::connect(&self.daemon).await.unwrap();
        let (from_client, mut to_client) = client.into_split();
        let (mut from_daemon, mut to_daemon) = daemon.into_split();
        let (mute, muted) = tokio::sync::oneshot::channel::<()>();
        let back = tokio::spawn(async move {
            tokio::select! {
                _ = tokio::io::copy(&mut from_daemon, &mut to_client) => {}
                _ = muted => std::future::pending().await,
            }
        });
        let mut lines = BufReader::new(from_client).lines();
        while let Ok(Some(mut line)) = lines.next_line().await {
            let on_send = line
                .contains("\"chat.send\"")
                .then(|| self.next.lock().unwrap().take())
                .flatten();
            line.push('\n');
            match on_send {
                None => to_daemon.write_all(line.as_bytes()).await.unwrap(),
                Some(OnSend::AnswerFirst(question)) => {
                    self.other
                        .send_chat(self.project, "Already decided", vec![], Some(question))
                        .await
                        .expect("the other client answers first");
                    to_daemon.write_all(line.as_bytes()).await.unwrap();
                }
                Some(OnSend::LoseTheReply) => {
                    mute.send(()).unwrap();
                    to_daemon.write_all(line.as_bytes()).await.unwrap();
                    self.other
                        .wait_for(WAIT, |s| {
                            builder_said(s.projects.get(&self.project)?, "Read this").then_some(())
                        })
                        .await
                        .expect("the daemon took the message");
                    break;
                }
            }
        }
        back.abort();
    }
}

fn builder_said(p: &x100_core::fold::ProjectState, body: &str) -> bool {
    p.messages().any(|m| m.message.body == body)
}

fn file_names(p: &x100_core::fold::ProjectState) -> Vec<String> {
    p.files().map(|f| f.file.name.clone()).collect()
}

struct Asked {
    between: Arc<Between>,
    server: tokio::process::Child,
    mcp: Mcp,
    questions: Vec<MessageId>,
    notes: PathBuf,
    _folder: tempfile::TempDir,
    _daemon: Daemon,
}

impl Asked {
    async fn new() -> Asked {
        let Session {
            daemon,
            mut server,
            mcp,
        } = session(QUESTIONS).await;
        let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let dir = folder.path().canonicalize().unwrap().join("project");
        std::fs::create_dir_all(dir.join("specs")).unwrap();
        std::fs::write(dir.join("specs/request.md"), commit::REQUEST).unwrap();
        let created = call(
            &mcp,
            "new_project",
            json!({ "kind":"local", "path": dir, "message": "Ask me three things" }),
        )
        .await;
        mcp.cancel().await.unwrap();
        let _ = server.wait().await;
        let project: ProjectId = id_in(&created, "Created project", "prj_").parse().unwrap();

        let mut options = Options::new(daemon.socket(), "other");
        options.startup_timeout = WAIT;
        let other = Client::connect(options).await.unwrap();
        let questions = other
            .wait_for(WAIT, |s| {
                let cards = x100_client::questions::cards(s.projects.get(&project)?);
                (cards.len() == 3).then(|| cards.iter().map(|c| c.id).collect::<Vec<_>>())
            })
            .await
            .expect("three questions");
        let between = Arc::new(Between {
            daemon: daemon.socket(),
            other,
            project,
            next: Mutex::new(None),
        });
        let proxy = daemon.dir.path().join("between.sock");
        between.listen(&proxy);
        let (server, mcp) = serve(&proxy).await;
        let notes = folder.path().join("notes.txt");
        std::fs::write(&notes, "Same words.\n").unwrap();
        Asked {
            between,
            server,
            mcp,
            questions,
            notes,
            _folder: folder,
            _daemon: daemon,
        }
    }

    fn on_send(&self, what: OnSend) {
        *self.between.next.lock().unwrap() = Some(what);
    }

    fn state(&self) -> x100_core::fold::ProjectState {
        self.between.other.project(self.between.project).unwrap()
    }

    async fn files_settle(&self, names: &[&str]) {
        let settled = self
            .between
            .other
            .wait_for(WAIT, |s| {
                (file_names(s.projects.get(&self.between.project)?) == names).then_some(())
            })
            .await;
        assert!(settled.is_ok(), "{:?}", file_names(&self.state()));
    }

    async fn refused(&self, args: Value) -> String {
        let (text, is_error) = try_call(&self.mcp, "send", args).await;
        assert!(is_error, "{text}");
        text
    }

    async fn files_ever_added(&self) -> usize {
        self.between
            .other
            .read_recent_events(self.between.project, 10_000)
            .await
            .unwrap()
            .0
            .iter()
            .filter(|e| matches!(e.event, x100_core::event::ProjectEvent::FileAdded(_)))
            .count()
    }

    async fn end(mut self) {
        self.mcp.cancel().await.unwrap();
        let _ = self.server.wait().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_to_a_closed_question_uploads_nothing() {
    let asked = Asked::new().await;
    let question = asked.questions[0];
    call(
        &asked.mcp,
        "send",
        json!({ "choice": 2, "in_reply_to": question }),
    )
    .await;
    for answer in [json!({ "message": "Tomorrow" }), json!({ "choice": 1 })] {
        let mut args = answer;
        args["in_reply_to"] = json!(question);
        args["attach"] = json!([asked.notes]);
        let said = asked.refused(args).await;
        assert!(said.contains("already been answered"), "{said}");
        assert!(said.contains("nothing was sent"), "{said}");
    }
    let unread = asked.notes.with_file_name("missing.txt");
    let said = asked
        .refused(
            json!({ "message": "Two files", "new_thread": true, "attach": [asked.notes, unread] }),
        )
        .await;
    assert!(said.contains("missing.txt"), "{said}");
    assert_eq!(asked.files_ever_added().await, 0);
    asked.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_that_loses_the_race_takes_back_only_its_own_uploads() {
    let asked = Asked::new().await;
    let client = &asked.between.other;
    let project = asked.between.project;
    let kept = client
        .upload_file(project, "kept.txt", "text/plain", b"Same words.\n".to_vec())
        .await
        .unwrap();
    asked.on_send(OnSend::AnswerFirst(asked.questions[0]));
    let said = asked
        .refused(json!({
            "message": "Tomorrow",
            "in_reply_to": asked.questions[0],
            "attach": [asked.notes],
        }))
        .await;
    assert!(said.starts_with("Not sent: "), "{said}");
    assert!(said.contains("already been answered"), "{said}");
    assert_eq!(asked.files_ever_added().await, 2, "the send had uploaded");
    asked.files_settle(&["kept.txt"]).await;
    let (_, bytes) = client.read_file(project, kept.id).await.unwrap();
    assert_eq!(bytes, "Same words.\n".as_bytes());
    let p = asked.state();
    assert!(builder_said(&p, "Already decided"));
    assert!(p.messages().all(|m| !m.message.body.contains("Tomorrow")));
    asked.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_whose_reply_is_lost_keeps_its_files_and_says_the_outcome_is_unknown() {
    let asked = Asked::new().await;
    asked.on_send(OnSend::LoseTheReply);
    let said = asked
        .refused(json!({ "message": "Read this", "new_thread": true, "attach": [asked.notes] }))
        .await;
    assert!(said.contains("may have been sent"), "{said}");
    assert!(!said.contains("Not sent"), "{said}");
    let p = asked.state();
    let sent = p
        .messages()
        .find(|m| m.message.body == "Read this")
        .unwrap();
    let file = sent.message.attachments[0];
    assert!(said.contains(&file.to_string()), "{said}");
    assert_eq!(file_names(&p), ["notes.txt"]);
    let (_, bytes) = asked
        .between
        .other
        .read_file(asked.between.project, file)
        .await
        .unwrap();
    assert_eq!(bytes, "Same words.\n".as_bytes());
    asked.end().await;
}
