use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::agents::{AgentsView, ThreadPane};
use x100_app::shell::Shell;
use x100_app::side::{Entry, SidePanel};
use x100_app::tabs::MainPanel;
use x100_client::Client;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, ProjectId};

use super::{Run, bounds, pump_until};

const BRIEF: &str = "Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.";

pub struct Open {
    pub run: Run,
    pub client: Client,
    pub project: ProjectId,
    pub window: WindowHandle<Shell>,
    pub vcx: VisualTestContext,
}

pub fn settled() -> Open {
    let mut run = Run::start();
    let client = run.client();
    let project = run.fernleaf_project(&client);
    run.rt
        .block_on(client.send_chat(project, BRIEF, vec![], None))
        .expect("the first message is sent");
    run.settle(&client, project);
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "agents-tree").is_some()
    });
    Open {
        run,
        client,
        project,
        window,
        vcx,
    }
}

impl Open {
    pub fn state(&self) -> ProjectState {
        self.client.project(self.project).expect("the project")
    }

    pub fn main(&self) -> Entity<MainPanel> {
        self.vcx.read(|cx| {
            self.window
                .read(cx)
                .unwrap()
                .project(self.project)
                .unwrap()
                .main
                .clone()
        })
    }

    pub fn side(&self) -> Entity<SidePanel> {
        self.vcx.read(|cx| {
            self.window
                .read(cx)
                .unwrap()
                .project(self.project)
                .unwrap()
                .side
                .clone()
        })
    }

    pub fn chat_pane(&self) -> Entity<ThreadPane> {
        self.vcx.read(|cx| {
            self.window
                .read(cx)
                .unwrap()
                .project(self.project)
                .unwrap()
                .chat
                .read(cx)
                .thread()
                .expect("the lead's chat")
        })
    }

    pub fn agents(&self) -> Entity<AgentsView> {
        let main = self.main();
        self.vcx.read(|cx| main.read(cx).agents().clone())
    }

    pub fn open_agent(&mut self, agent: AgentId) {
        let agents = self.agents();
        agents.update(&mut self.vcx, |a, cx| a.open_agent(agent, cx));
        pump_until(&mut self.vcx, "the agent's thread is drawn", |vcx| {
            bounds(vcx, "thread-list-agent").is_some() && bounds(vcx, "thread-input").is_some()
        });
    }

    pub fn stack(&self) -> Vec<Entry> {
        let side = self.side();
        self.vcx.read(|cx| side.read(cx).stack().to_vec())
    }
}
