//! Save data only at Bash prompts. Never source a transcript, an output file,
//! or declarations produced by the previous shell.
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
};
use waja_util::{TempDir, fs::write_atomic};

const MAX_DATA: usize = 128 * 1024;
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Image {
    pub cwd: PathBuf,
    dev: u64,
    ino: u64,
    vars: BTreeMap<String, (bool, String)>,
}

fn invalid() -> Error {
    Error::Runtime(
        "Shell checkpoint is unavailable or the saved directory changed. Use reset to start a new session.".into(),
    )
}

fn name_ok(name: &str) -> bool {
    name.len() <= 128
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        && ![
            "KEY",
            "PASS",
            "TOKEN",
            "SECRET",
            "SESSION",
            "CREDENTIAL",
            "COOKIE",
            "AUTH",
            "PRIVATE",
            "BEARER",
            "SIGNATURE",
        ]
        .iter()
        .any(|s| name.to_ascii_uppercase().contains(s))
        && ![
            "BASH", "WAJA_", "PS", "PROMPT", "HIST", "COMP", "SHELLOPT", "LD_", "DYLD_", "GIT_", "SSH_", "LC_",
            "PYTHON", "NODE_", "RUBY", "PERL", "HTTP_", "HTTPS_", "CARGO_", "RUST", "XDG_",
        ]
        .iter()
        .any(|s| name.starts_with(s))
        && !matches!(
            name,
            "PWD"
                | "OLDPWD"
                | "HOME"
                | "PATH"
                | "CDPATH"
                | "ENV"
                | "IFS"
                | "TERM"
                | "USER"
                | "SHELL"
                | "SHLVL"
                | "LANG"
                | "EDITOR"
                | "PAGER"
                | "MAIL"
                | "MAILCHECK"
                | "MACHTYPE"
                | "HOSTTYPE"
                | "OSTYPE"
                | "HOSTNAME"
                | "OPTARG"
                | "OPTERR"
                | "OPTIND"
                | "LINENO"
                | "SECONDS"
                | "RANDOM"
                | "SRANDOM"
                | "UID"
                | "EUID"
                | "PPID"
                | "COLUMNS"
                | "LINES"
                | "DIRSTACK"
                | "GROUPS"
                | "PIPESTATUS"
                | "FUNCNAME"
                | "EPOCHSECONDS"
                | "EPOCHREALTIME"
                | "GLOBIGNORE"
                | "FIGNORE"
                | "TMOUT"
                | "TIMEFORMAT"
                | "REPLY"
        )
}
fn safe(name: &str, value: &str) -> bool {
    name_ok(name) && value.len() <= 8192 && !value.contains('\0') && !tools::store::sensitive(value)
}
pub(super) fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

impl Image {
    pub fn empty(cwd: PathBuf) -> Result<Self> {
        let md = fs::metadata(&cwd)?;
        Ok(Self {
            cwd,
            dev: md.dev(),
            ino: md.ino(),
            vars: BTreeMap::new(),
        })
    }
    pub fn check(&self) -> Result<()> {
        let meta = fs::metadata(&self.cwd).map_err(|_| invalid())?;
        if !meta.is_dir()
            || self.cwd.canonicalize()? != self.cwd
            || (meta.dev(), meta.ino()) != (self.dev, self.ino)
            || self.vars.len() > 256
            || !self.vars.iter().all(|(k, (_, v))| safe(k, v))
        {
            return Err(invalid());
        }
        Ok(())
    }
}

// Installed only in the dedicated PTY host. A replacement shell gets a new
// environment from the client, plus the last portable shell variables.
#[derive(Default)]
pub(super) struct Launch {
    pub active: Cell<bool>,
    pub restore: RefCell<Option<Image>>,
}
pub(super) struct Capture {
    dir: TempDir,
    inherited: Vec<String>,
    private_values: Vec<String>,
}
impl Capture {
    pub fn install(app: &App, spawn: &mut Spawn) -> Result<Option<Self>> {
        let launch = app.state::<Launch>();
        if !launch.active.get() {
            return Ok(None);
        }
        let dir = TempDir::new("waja-shell-data")?;
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))?;
        let inherited: Vec<_> = spawn.env.iter().map(|(k, _)| k.clone()).collect();
        let private_values = spawn
            .env
            .iter()
            .filter(|(name, value)| !name_ok(name) && value.len() >= 8)
            .map(|(_, v)| v.clone())
            .collect();
        let mut init = String::new();
        if let Some(saved) = launch.restore.take() {
            saved.check()?;
            spawn.cwd = saved.cwd;
            for (name, (export, value)) in saved.vars {
                if inherited.contains(&name) {
                    continue;
                }
                let command = if export { "export" } else { "declare" };
                init.push_str(&format!("builtin {command} -- {name}={}\n", quoted(&value)));
            }
        }
        let mut ignored = String::from(
            "__*|_*|BASH*|WAJA_*|PS*|PROMPT*|HIST*|COMP*|*TOKEN*|*SECRET*|*KEY*|*PASS*|*CREDENTIAL*|*COOKIE*|*AUTH*|*SESSION*|*PRIVATE*|*SIGNATURE*|*BEARER*",
        );
        for name in &inherited {
            if !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                ignored.push('|');
                ignored.push_str(&quoted(name));
            }
        }
        let startup = dir.path().join("startup");
        let hook = include_str!("checkpoint.bash")
            .replace("@IGNORED@", &ignored)
            .replace("@FRAME@", &quoted(&dir.path().join("frame").to_string_lossy()));
        init.push_str(&hook);
        write_atomic(&startup, init.as_bytes())?;
        // Not with --rcfile: the bash of Debian and Ubuntu reads /etc/bash.bashrc ahead of that
        // file, which replaces the prompt that Waja waits for.
        spawn.argv = ["bash", "--noprofile", "--norc", "--noediting", "-i"]
            .map(String::from)
            .to_vec();
        let source = format!("builtin source {}", quoted(&startup.to_string_lossy()));
        spawn.env.push(("PROMPT_COMMAND".into(), source));
        Ok(Some(Self {
            dir,
            inherited,
            private_values,
        }))
    }
    pub fn read(&self, folder: &Path) -> Result<Option<Image>> {
        // The shell has reached its prompt. Discard its private startup
        // script and consume the frame once, including on malformed output.
        let _ = fs::remove_file(self.dir.path().join("startup"));
        let path = self.dir.path().join("frame");
        if !path.try_exists()? {
            return Ok(None);
        }
        let md = fs::symlink_metadata(&path)?;
        if !md.is_file() || md.len() > MAX_DATA as u64 {
            let _ = fs::remove_file(&path);
            return Err(invalid());
        }
        let data = fs::read(&path)?;
        fs::remove_file(&path)?;
        let data = data.strip_suffix(b"END\0").ok_or_else(invalid)?;
        let mut image = Image::empty(folder.to_path_buf())?;
        let mut parts = data.split(|&b| b == 0);
        while let Some(kind) = parts.next() {
            if kind.is_empty() {
                break;
            }
            let k = parts.next().ok_or_else(invalid)?;
            let v = parts.next().ok_or_else(invalid)?;
            let (Ok(k), Ok(v)) = (std::str::from_utf8(k), std::str::from_utf8(v)) else {
                continue;
            };
            if matches!(kind, b"x" | b"s")
                && safe(k, v)
                && !self.inherited.iter().any(|n| n == k)
                && !self.private_values.iter().any(|s| v.contains(s))
                && image.vars.len() < 256
            {
                image.vars.insert(k.into(), (kind == b"x", v.into()));
            }
        }
        Ok(Some(image))
    }
}
