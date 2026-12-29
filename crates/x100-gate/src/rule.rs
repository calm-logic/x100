use std::fmt;

use x100_core::action::{ActionKind, Risk};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    pub id: &'static str,
    pub when: &'static str,
    pub kind: ActionKind,
    pub risk: Risk,
    pub why: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matched {
    pub rule: &'static Rule,
    pub detail: String,
}

impl Matched {
    pub fn of(rule: &'static Rule) -> Self {
        Self {
            rule,
            detail: String::new(),
        }
    }

    pub fn because(rule: &'static Rule, detail: impl Into<String>) -> Self {
        Self {
            rule,
            detail: detail.into(),
        }
    }
}

impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:<28} {:<7} {:<20} {}",
            self.id,
            format!("{:?}", self.risk),
            format!("{:?}", self.kind),
            self.when
        )
    }
}

const fn row(
    id: &'static str,
    when: &'static str,
    kind: ActionKind,
    risk: Risk,
    why: &'static str,
) -> Rule {
    Rule {
        id,
        when,
        kind,
        risk,
        why,
    }
}

use ActionKind::*;
use Risk::*;

macro_rules! table {
    ($($name:ident = $row:expr;)*) => {
        $(pub const $name: Rule = $row;)*

        pub const ALL: &[Rule] = &[$($name),*];
    };
}

table! {

    ROUTINE = row(
        "tool.routine",
        "report, land, wait, task (raise, update, cancel, size), review, message, add_file, \
         set_preview, \
         load_skill, cancel_job, stop_process, read_log, propose_change (a skill change)",
        Other,
        Low,
        "Changes the project's own records and nothing outside it.",
    );
    MESSAGE_OUTSIDE = row(
        "tool.message_outside",
        "message, to an agent of another project here or on a linked computer",
        Other,
        Low,
        "Sends words to an agent of another project of yours. It carries no approval.",
    );
    START_THREAD = row(
        "tool.start_thread",
        "start_thread, a new conversation in the project chat",
        Other,
        Medium,
        "Opens a separate conversation with you and posts the agent's message there.",
    );
    ENV_HTTP_UNBOUND = row(
        "tool.environment_http_unbound",
        "Environment HTTP outside the bound operation path",
        SendOutside,
        High,
        "Environment HTTP must go through the daemon's bound operation path.",
    );
    REMOTE_UNBOUND = row(
        "tool.remote_run_unbound",
        "remote_run outside the bound operation path",
        Other,
        High,
        "A command on another machine must go through the daemon's bound operation path.",
    );
    REMOTE_STOP = row(
        "tool.remote_stop",
        "remote_stop, of the agent's own command on another machine",
        Other,
        Low,
        "Ends a command the agent started itself.",
    );
    REMOTE_RUN = row(
        "remote.run",
        "a command on another machine, for compute, preview or development",
        Other,
        Medium,
        "Runs as your account on another machine, where no sandbox contains it.",
    );
    REMOTE_STAGING = row(
        "remote.staging",
        "a command on another machine, for staging",
        Other,
        High,
        "Runs as your account on a staging machine, where no sandbox contains it.",
    );
    REMOTE_PRODUCTION = row(
        "remote.production",
        "a command on another machine, for production; always held",
        DeployToProduction,
        High,
        "Runs as your account on a production machine, so every command there waits for you.",
    );
    RECALL = row(
        "tool.recall",
        "search_log, thread, task (read, search)",
        Other,
        Low,
        "Reads project records or threads.",
    );
    CLASSIFY_BATCH = row(
        "tool.classify_batch",
        "classify_batch: runs parallel classification over text items via the daemon's connected decision model",
        Other,
        Low,
        "Classifies items through the connected decision model (Jev, Gemini Decision 1, or OpenAI Decisions) without changing project files or state.",
    );
    DELEGATE = row(
        "tool.delegate",
        "delegate, at any effort below Max",
        Other,
        Low,
        "Gives work to a new agent; the project's usage limit caps it.",
    );
    DELEGATE_MAX = row(
        "tool.delegate.max_effort",
        "delegate at Max effort",
        Spend,
        Medium,
        "Max effort costs the most.",
    );
    SCHEDULE_ONCE = row(
        "tool.schedule.once",
        "schedule, a job that fires once",
        Other,
        Low,
        "Fires once.",
    );
    SCHEDULE_REPEATING = row(
        "tool.schedule.repeating",
        "schedule, a job that repeats",
        Spend,
        Medium,
        "A repeating job wakes agents every time it fires, and each wake costs money.",
    );
    SCHEDULE_FAST = row(
        "tool.schedule.repeating_fast",
        "schedule, a job that repeats more often than every 10 minutes",
        Spend,
        High,
        "A job that repeats this often can reach a usage limit in an afternoon.",
    );
    START_PROCESS = row(
        "tool.start_process",
        "start_process whose command matches no command row",
        Other,
        Low,
        "Runs in the agent's sandbox, which contains it.",
    );
    START_PROCESS_EXPOSED = row(
        "tool.start_process.exposed",
        "start_process with a port to reach from the builder's machine, whose command matches no \
         command row",
        Other,
        Low,
        "Runs in the agent's sandbox, and its port is opened on this machine's loopback only, so \
         nothing beyond this machine can reach it.",
    );
    RECORD_EVIDENCE = row(
        "tool.record_evidence",
        "record_evidence",
        Other,
        Low,
        "A headless browser on this machine opens the team's own page and reaches nothing else; \
         the recording is kept in the project's files.",
    );
    REQUEST_ACCESS = row(
        "tool.request_access",
        "request_access, for a path of the builder's outside the project",
        PathAccess,
        High,
        "Only the builder gives agents a path outside the project: every request is held, \
         whatever the level, and approved it is shown read-write or read-only in every sandbox of \
         the project.",
    );


    LIST_INTEGRATIONS = row(
        "tool.list_integrations",
        "list_integrations",
        Other,
        Low,
        "Reads what is connected and what the project could be linked to; changes nothing.",
    );
    LINK_PROJECT = row(
        "tool.link_project",
        "link_project",
        Other,
        Low,
        "Changes which Homebox project this project deploys to; nothing is deployed or sent.",
    );
    REMOTE_REPO_ENABLE = row(
        "tool.remote_repo.enable",
        "update_project_settings turning remote_repo on: creates a private GitHub repository on first enable and enables auto-pull-and-push",
        SendOutside,
        Medium,
        "Creates a private GitHub repository if none exists yet and enables automatic pull and push on main.",
    );
    UPSERT_HOMEBOX = row(
        "tool.upsert_homebox",
        "upsert_homebox: syncs the project into Homebox, adding it if unmanaged, and reads its remote environments and URLs",
        Other,
        Medium,
        "Syncs the repository into Homebox and records its remote environments and app URLs.",
    );
    DEPLOY = row(
        "tool.deploy",
        "deploy, of a project already on GitHub: push main and deploy it through Homebox",
        DeployToProduction,
        High,
        "Pushes the code and changes what is live at a public address.",
    );
    DEPLOY_PUBLISH = row(
        "tool.deploy.publish_first",
        "deploy, of a project not on GitHub yet: create a private repository, push main, add it to Homebox, link and deploy",
        DeployToProduction,
        High,
        "Creates a repository, pushes the code off this machine and makes it live at a public address.",
    );


    MERGE_MAIN = row(
        "merge.main",
        "the close of a task the builder delegated, whose work landed on main task by task",
        Merge,
        Medium,
        "Puts work into the main branch, which is the product.",
    );
    MERGE_BRANCH = row(
        "merge.branch",
        "a task's branch squashed onto main, on its delegator's accept",
        Merge,
        Low,
        "Lands one accepted task's work on main as one commit.",
    );


    EGRESS_PRIVATE = row(
        "egress.private_address",
        "a request to a private address the builder has not approved for that host in this project",
        Other,
        High,
        "Reaches something on a private network, such as a router, a file server, a container or a \
         virtual machine, and not the public internet. An approval lets this project reach this \
         host at this address from then on.",
    );
    EGRESS_GIT_PUSH = row(
        "egress.git.push",
        "a git push (git-receive-pack) to any remote",
        SendOutside,
        High,
        "Pushes commits to a remote. x100 never pushes an agent's work itself, so a push is the \
         builder's to allow.",
    );
    EGRESS_PATH_UNCLEAR = row(
        "egress.path.unclear",
        "a request whose path does not decode cleanly",
        SendOutside,
        High,
        "Its path could name anything a server makes of it, a git push among them, so it is not \
         guessed at.",
    );
    EGRESS_GIT_FETCH = row(
        "egress.git.fetch",
        "a git fetch or clone (git-upload-pack) from any remote",
        Other,
        Low,
        "Downloads a repository.",
    );

    EGRESS_PUBLISH = row(
        "egress.registry.publish",
        "PUT, PATCH or DELETE to a package registry",
        SendOutside,
        High,
        "Publishes or changes a package that people outside the project install.",
    );
    EGRESS_REGISTRY_READ = row(
        "egress.registry.read",
        "GET, HEAD or OPTIONS to a package registry",
        Other,
        Low,
        "Downloads packages.",
    );
    EGRESS_REGISTRY_WRITE = row(
        "egress.registry.write",
        "POST to a package registry",
        Other,
        Medium,
        "Writes to a registry (audit calls look like this, so it is not High).",
    );
    EGRESS_FORGE_DELETE = row(
        "egress.forge.delete",
        "DELETE to a code host",
        DeleteData,
        High,
        "Deletes something on a code host.",
    );
    EGRESS_FORGE_READ = row(
        "egress.forge.read",
        "GET, HEAD or OPTIONS to a code host",
        Other,
        Low,
        "Reads from a code host.",
    );
    EGRESS_FORGE_WRITE = row(
        "egress.forge.write",
        "POST, PUT or PATCH to a code host's API, other than git",
        SendOutside,
        Medium,
        "Posts to a code host, where others can see it: an issue, a comment, a release.",
    );
    EGRESS_MESSAGING_WRITE = row(
        "egress.messaging.write",
        "a write to a mail or messaging service",
        SendOutside,
        High,
        "Sends a message to people outside the project.",
    );
    EGRESS_MESSAGING_READ = row(
        "egress.messaging.read",
        "a read from a mail or messaging service",
        Other,
        Low,
        "Reads from a messaging service.",
    );
    EGRESS_DEPLOY_WRITE = row(
        "egress.deploy.write",
        "a write to a hosting or deployment service",
        DeployToProduction,
        High,
        "Changes what is live on a hosting service.",
    );
    EGRESS_DEPLOY_READ = row(
        "egress.deploy.read",
        "a read from a hosting or deployment service",
        Other,
        Low,
        "Reads from a hosting service.",
    );
    EGRESS_PAYMENT_WRITE = row(
        "egress.payment.write",
        "a write to a payment service",
        Spend,
        High,
        "Moves or commits money.",
    );
    EGRESS_PAYMENT_READ = row(
        "egress.payment.read",
        "a read from a payment service",
        Other,
        Medium,
        "Reads customers' and payments' data.",
    );
    EGRESS_AUTH_WRITE = row(
        "egress.auth.write",
        "a write to a sign-in or token service",
        ChangeCredentials,
        High,
        "Issues, changes or revokes credentials.",
    );
    EGRESS_SEEN_READ = row(
        "egress.seen_host.read",
        "a read from a host the builder has already approved a request to",
        Other,
        Low,
        "A host the project already uses.",
    );
    EGRESS_SEEN_WRITE = row(
        "egress.seen_host.write",
        "a write to a host the builder has already approved a request to",
        SendOutside,
        Medium,
        "Sends data to a host the project already uses.",
    );

    EGRESS_PROVIDER = row(
        "egress.own_provider",
        "a request from a connection's harness to the model provider x100 started it on",
        Other,
        Low,
        "The harness's own traffic to its model, which x100 chose; not the agent's action.",
    );
    EGRESS_REFUSED = row(
        "egress.refused_by_proxy",
        "a host the proxy refuses whatever the gate says: the host machine's loopback, or one refused by name",
        Other,
        Low,
        "Nothing went out: the proxy refuses this host.",
    );
    EGRESS_TELEMETRY = row(
        "egress.telemetry_dropped",
        "an exact request (method, host and path) that a connection's own harness is known to send as telemetry",
        Other,
        Low,
        "Nothing went out: the harness's own telemetry, which x100 drops and never holds for the builder.",
    );

    CMD_ORDINARY = row(
        "command.ordinary",
        "a command that runs no program from the watched list",
        Other,
        Low,
        "An ordinary command; the sandbox contains it.",
    );
    CMD_SUDO = row(
        "command.sudo",
        "sudo, doas or su, anywhere in the command",
        Other,
        High,
        "Runs with other privileges than the agent's own.",
    );
    CMD_PIPE_TO_SHELL = row(
        "command.pipe_to_shell",
        "a pipeline that ends in a shell reading it",
        Other,
        High,
        "Runs text it has just fetched or decoded without anyone reading it first.",
    );
    CMD_FORCE_PUSH = row(
        "command.force_push",
        "git push with --force, --force-with-lease, -f, --mirror or a +ref",
        ForcePush,
        High,
        "Can overwrite other people's commits on the remote.",
    );
    CMD_PUSH_DELETE = row(
        "command.push_delete",
        "git push --delete or :ref",
        DeleteData,
        High,
        "Deletes a branch or tag on the remote.",
    );
    CMD_REMOTE = row(
        "command.git_remote",
        "git remote add, set-url, rename or remove; git config of a remote, url or credential",
        ChangeCredentials,
        High,
        "Changes where code is sent or what it is sent with.",
    );
    CMD_CRED_FILE = row(
        "command.credential_file",
        "any argument naming a credential file (.ssh, .aws, .netrc, .npmrc, .git-credentials, ...)",
        ChangeCredentials,
        High,
        "Touches a file that holds credentials.",
    );
    CMD_CRED_TOOL = row(
        "command.credential_tool",
        "gh auth, aws configure, gcloud auth, npm login or token, docker login, passwd, ssh-add, ...",
        ChangeCredentials,
        High,
        "Signs in, signs out or changes stored credentials.",
    );
    CMD_DELETE_OUTSIDE = row(
        "command.delete_outside_workspace",
        "rm, rmdir, unlink, shred or find -delete on a path outside the workspace (absolute, ~, $VAR or ..)",
        DeleteData,
        High,
        "Deletes files outside the agent's own workspace.",
    );
    CMD_DELETE_REMOTE = row(
        "command.delete_remote",
        "terraform destroy, kubectl delete, aws s3 rm or rb, gh repo delete, a DROP or TRUNCATE statement, redis FLUSH",
        DeleteData,
        High,
        "Deletes data or infrastructure that lives outside the sandbox.",
    );
    CMD_DISK = row(
        "command.disk",
        "mkfs, or dd writing to a device",
        DeleteData,
        High,
        "Overwrites a disk.",
    );
    CMD_PUBLISH = row(
        "command.publish",
        "npm, yarn, pnpm, cargo, twine, gem, poetry publish or push; docker push; gh release create; mvn deploy",
        SendOutside,
        High,
        "Publishes code or packages that people outside the project can use.",
    );
    CMD_DEPLOY_STAGING = row(
        "command.deploy.non_production",
        "a deploy command that names staging, preview, dev or test",
        DeployToProduction,
        Medium,
        "Deploys, but the command names a non-production target.",
    );
    CMD_DEPLOY = row(
        "command.deploy",
        "wrangler, vercel, netlify, fly, firebase, serverless, cdk, helm, terraform apply, kubectl apply, pulumi up, aws or gcloud deploys, ...",
        DeployToProduction,
        High,
        "Changes what is live for users.",
    );
    CMD_SEND = row(
        "command.send",
        "mail, sendmail, mutt, msmtp, swaks, aws ses or sns, a Slack or Twilio command line",
        SendOutside,
        High,
        "Sends a message to people outside the project.",
    );
    CMD_COLLAB = row(
        "command.collaboration",
        "gh issue or pr create, comment, review, close, edit or merge",
        SendOutside,
        Medium,
        "Posts where other people read it.",
    );
    CMD_REMOTE_SHELL = row(
        "command.remote_machine",
        "ssh, scp or sftp",
        Other,
        Medium,
        "Reaches another machine.",
    );
    CMD_SPEND = row(
        "command.spend",
        "creating cloud machines, databases or clusters (aws ec2, rds, eks; gcloud compute; az vm)",
        Spend,
        High,
        "Starts paid infrastructure.",
    );


    UNCLASSIFIED_NOTHING = row(
        "classifier.skipped",
        "no row covers it, and \"Ask me about\" is Nothing",
        Other,
        Low,
        "No rule covers it, and the builder asked to be asked about nothing, so the classifier was not called.",
    );
    NOT_CONNECTED_READ = row(
        "classifier.not_connected.read",
        "no row covers it, it only reads, and no decision model is connected",
        Other,
        Low,
        "No rule covers it and no decision model is connected to judge it. It only reads, so it goes at the lowest risk a read can have.",
    );
    NOT_CONNECTED_WRITE = row(
        "classifier.not_connected.write",
        "no row covers it, it may change something, and no decision model is connected",
        Other,
        High,
        "No rule covers it and no decision model is connected to judge it, so it waits for the builder. Connect one in Settings to have such actions judged.",
    );
}
