use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use x100_remote::{Address, Ssh};

const IMAGE: &str = "x100-remote-sshd:3";
const DOCKERFILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/sshd/Dockerfile");
const FOLDER: &str = "X100_TEST_FOLDER";
const NAME_OF_A_SOCKET: usize = "01234567-".len() + 40;

pub struct Server {
    container: Option<String>,
    folder: PathBuf,
    pub ssh: Ssh,
    _owned: Option<tempfile::TempDir>,
}

impl Server {
    pub fn start() -> Server {
        build_image();
        let owned = tempfile::tempdir().unwrap();
        let folder = owned.path().to_owned();
        let container = docker(&[
            "run",
            "-d",
            "--rm",
            "--init",
            "-p",
            "127.0.0.1::22",
            "--tmpfs",
            "/home/builder/small:size=64k,mode=1777",
            IMAGE,
        ]);
        let server = Server {
            container: Some(container),
            ssh: open(&folder),
            folder,
            _owned: Some(owned),
        };
        server.accept_a_throwaway_key();
        server.write_config();
        server.wait_until_it_listens();
        server
    }

    pub fn another_client(&self) -> Ssh {
        open(&self.folder)
    }

    pub fn of_another_process() -> Server {
        let folder = PathBuf::from(std::env::var_os(FOLDER).expect("the folder of the test"));
        Server {
            container: None,
            ssh: open(&folder),
            folder,
            _owned: None,
        }
    }

    pub fn client_process(&self, operation: &str, command: &str) -> Child {
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "client_that_is_killed", "--ignored"])
            .env(FOLDER, &self.folder)
            .env("X100_TEST_OPERATION", operation)
            .env("X100_TEST_COMMAND", command)
            .spawn()
            .unwrap()
    }

    pub fn address(&self, alias: &str) -> Address {
        Address {
            host: alias.parse().unwrap(),
            user: None,
            port: None,
        }
    }

    pub fn own_fingerprints(&self) -> String {
        self.inside("for k in /etc/ssh/ssh_host_*.pub; do ssh-keygen -lf $k; done")
    }

    pub fn change_host_keys(&self) {
        self.inside(
            "for k in /etc/ssh/ssh_host_*_key; do t=${k#*ssh_host_}; \
             echo y | ssh-keygen -q -t ${t%_key} -N '' -f $k >/dev/null; done; \
             kill -HUP $(cat /run/sshd.pid)",
        );
        self.wait_until_it_listens();
    }

    pub fn log_lines(&self, words: &str) -> usize {
        let logs = Command::new("docker")
            .args(["logs", self.id()])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&logs.stderr).into_owned();
        text.lines().filter(|line| line.contains(words)).count()
    }

    pub fn processes(&self) -> Vec<String> {
        let shown = self.inside("ps -u builder -o args= || true");
        let mut all: Vec<String> = shown
            .lines()
            .filter(|line| !line.starts_with("sshd"))
            .map(str::to_owned)
            .collect();
        all.sort();
        all
    }

    pub async fn until_only(&self, expected: &[String]) {
        for _ in 0..30 {
            if self.processes() == expected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("these are left: {:?}", self.processes());
    }

    pub async fn until_it_runs(&self, words: &str) {
        for _ in 0..100 {
            if self.processes().iter().any(|line| line == words) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("`{words}` never ran: {:?}", self.processes());
    }

    pub fn sockets(&self) -> usize {
        fs::read_dir(self.ssh.sockets())
            .unwrap()
            .filter(|entry| entry.as_ref().unwrap().file_name().len() == NAME_OF_A_SOCKET)
            .count()
    }

    pub fn known_hosts(&self) -> String {
        fs::read_to_string(self.ssh.sockets().join("known_hosts")).unwrap()
    }

    pub fn ran_a_local_command(&self) -> bool {
        self.folder.join("local").exists()
    }

    fn id(&self) -> &str {
        self.container.as_deref().expect("the container's own test")
    }

    fn port(&self) -> String {
        let published = docker(&["port", self.id(), "22/tcp"]);
        published.rsplit(':').next().unwrap().to_owned()
    }

    pub fn inside(&self, script: &str) -> String {
        docker(&["exec", self.id(), "/bin/sh", "-c", script])
    }

    fn accept_a_throwaway_key(&self) {
        let key = self.folder.join("key");
        let made = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "x100-test", "-f"])
            .arg(&key)
            .status();
        assert!(made.unwrap().success());
        let public = fs::read_to_string(key.with_extension("pub")).unwrap();
        self.inside(&format!(
            "cd /home/builder/.ssh && echo '{}' >authorized_keys && chown builder authorized_keys",
            public.trim()
        ));
    }

    fn write_config(&self) {
        let careless = [
            "ForwardAgent yes",
            "ForwardX11 yes",
            "RequestTTY force",
            "RemoteCommand false",
            "StrictHostKeyChecking no",
            "UserKnownHostsFile /dev/null",
            "LogLevel QUIET",
            "UpdateHostKeys yes",
            "NoHostAuthenticationForLocalhost yes",
            "LocalForward 127.0.0.1:1 127.0.0.1:1",
            "PermitLocalCommand yes",
            "SendEnv CARGO_*",
            "SetEnv LEAK=yes",
            "GSSAPIDelegateCredentials yes",
            "SessionType none",
            "StdinNull yes",
            "ForkAfterAuthentication yes",
            &format!("LocalCommand touch {}/local", self.folder.display()),
        ]
        .join("\n");
        let config = format!(
            "Host jumped\nProxyJump elsewhere.invalid\n\
             Host careless\n{careless}\n\
             Host box careless\nIdentityFile \"{}\"\n\
             Host *\nHostName 127.0.0.1\nPort {}\nUser builder\n\
             IdentityAgent none\nIdentitiesOnly yes\nIdentityFile /dev/null\n",
            self.folder.join("key").display(),
            self.port(),
        );
        fs::write(self.folder.join("config"), config).unwrap();
    }

    fn wait_until_it_listens(&self) {
        let port = self.port();
        for _ in 0..100 {
            let scanned = Command::new("ssh-keyscan")
                .args(["-T", "2", "-t", "ed25519", "-p", &port, "127.0.0.1"])
                .output()
                .unwrap();
            if !scanned.stdout.is_empty() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("sshd does not listen on port {port}");
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(container) = &self.container {
            docker(&["rm", "-f", container]);
            let _ = fs::remove_dir_all(self.ssh.sockets());
        }
    }
}

fn open(folder: &Path) -> Ssh {
    Ssh::open(&folder.join("data 100%"))
        .unwrap()
        .with_config(folder.join("config"))
}

fn build_image() {
    let claim = File::create(std::env::temp_dir().join("x100-remote-test-image.lock")).unwrap();
    claim.lock().unwrap();
    let built = Command::new("docker")
        .args(["build", "-q", "-t", IMAGE, "-"])
        .stdin(File::open(DOCKERFILE).unwrap())
        .stdout(Stdio::null())
        .status();
    assert!(built.unwrap().success(), "the sshd image builds");
}

fn docker(arguments: &[&str]) -> String {
    let output = Command::new("docker").args(arguments).output().unwrap();
    assert!(
        output.status.success(),
        "docker {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}
