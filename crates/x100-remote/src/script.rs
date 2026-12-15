use crate::operation::OperationId;

const COMMON: &str = include_str!("remote/common.sh");
const PROCESSES: &str = include_str!("remote/processes.sh");
const HOLD: &str = include_str!("remote/hold.sh");
const RUN: &str = include_str!("remote/run.sh");

pub(crate) const PROBE: &str = include_str!("remote/probe.sh");
pub(crate) const FIND: &str = include_str!("remote/find.sh");
pub(crate) const CLEAN: &str = include_str!("remote/clean.sh");

#[derive(Debug)]
pub(crate) struct Script {
    pub(crate) nonce: String,
    name: String,
    text: String,
}

impl Script {
    pub(crate) fn new(id: &str) -> Self {
        let nonce = nonce();
        Self {
            text: String::from("{\n"),
            name: "x100".to_owned(),
            nonce,
        }
        .set("id", id)
    }

    pub(crate) fn set(mut self, name: &str, value: &str) -> Self {
        self.text.push_str(name);
        self.text.push('=');
        self.text.push_str(&quoted(value));
        self.text.push('\n');
        self
    }

    pub(crate) fn run(mut self, operation: &OperationId) -> Self {
        self.name = format!("'x100-remote:{operation};'");
        self.set("hold", HOLD).body(&[PROCESSES, RUN].concat())
    }

    pub(crate) fn body(self, body: &str) -> Self {
        let nonce = self.nonce.clone();
        let mut script = self.set("nonce", &nonce);
        script.text.push_str(COMMON);
        script.text.push_str(body);
        script.text.push_str("}\n");
        script
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        self.text.as_bytes()
    }

    pub(crate) fn loader(&self) -> String {
        format!(
            "exec /bin/sh -c 'eval \"$(dd ibs=1 count={} 2>/dev/null)\"' {}",
            self.text.len(),
            self.name
        )
    }
}

pub(crate) fn nonce() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the system gives random bytes");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}
