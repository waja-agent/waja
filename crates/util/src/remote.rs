//! One folder of a repository elsewhere, read without a checkout. First only the names of its files come, and then
//! the files that are asked for, as the bytes that git holds. So no hook, filter, link or submodule of it has a
//! turn. None of the settings of the user is read either: one of them could lead to another place, or give a
//! password away.
use crate::{Error, Result, fs::create_private_dir, git};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

/// How much may come of one repository, and how long the list of its names may be.
const LARGEST: u64 = 20 * 1024 * 1024;
/// How much is read of what git says went wrong.
const WHY: u64 = 16 * 1024;
/// How often the size of what has come is looked at.
const LOOK: Duration = Duration::from_millis(50);
/// What of the environment a way to the net may need. The home is not among it: it may hold passwords.
const PASSED: [&str; 14] = [
    "PATH",
    "TMPDIR",
    "DEVELOPER_DIR",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "GIT_SSL_CAINFO",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Plain,
    /// It may be run.
    Runs,
    Link,
    /// Another repository.
    Module,
}

/// A file in a folder of a commit. What it holds is not here yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// From that folder on.
    pub path: String,
    pub mode: Mode,
    pub id: String,
}

/// A repository of Waja that holds what has come of the one elsewhere.
pub struct Remote {
    store: PathBuf,
    url: String,
    protocol: String,
    env: Vec<(String, String)>,
}

impl Remote {
    /// `store` is a folder that is not there yet. Only `protocol` leads to `url`. Of `env` git gets what it needs.
    pub async fn open(store: &Path, url: &str, protocol: &str, env: &[(String, String)]) -> Result<Remote> {
        create_private_dir(store)?;
        let env = env.iter().filter(|(name, _)| PASSED.contains(&name.as_str()));
        let remote = Remote {
            store: store.canonicalize()?,
            url: url.to_owned(),
            protocol: protocol.to_owned(),
            env: env.cloned().collect(),
        };
        remote
            .run(&["init", "--quiet", "--bare", "--template=", "."], None)
            .await?;
        Ok(remote)
    }

    /// The branches and then the tags, each with its commit.
    pub async fn names(&self) -> Result<Vec<(String, String)>> {
        let told = text(self.run(&["ls-remote", "--heads", "--tags", &self.url], None).await?)?;
        let mut names: Vec<(String, String)> = Vec::new();
        for (id, name) in told.lines().filter_map(|line| line.split_once('\t')) {
            let Some(name) = ["refs/heads/", "refs/tags/"]
                .iter()
                .find_map(|kind| name.strip_prefix(kind))
            else {
                continue;
            };
            if !is_id(id) {
                return Err(unknown());
            }
            match name.strip_suffix("^{}") {
                // the line above has the tag itself, and this one the commit that it is on
                Some(_) => {
                    if let Some((_, commit)) = names.last_mut() {
                        *commit = id.to_owned();
                    }
                }
                None => names.push((name.to_owned(), id.to_owned())),
            }
        }
        Ok(names)
    }

    /// The commit of whoever names none.
    pub async fn head(&self) -> Result<String> {
        self.fetch(["HEAD"]).await?;
        let id = text(
            self.run(&["rev-parse", "--verify", "FETCH_HEAD^{commit}"], None)
                .await?,
        )?;
        Ok(id.trim().to_owned())
    }

    /// The files in a folder of a commit; an empty name is the whole of it.
    pub async fn tree(&self, commit: &str, folder: &str) -> Result<Vec<Entry>> {
        if !is_id(commit) {
            return Err(unknown());
        }
        let whole = format!("{commit}^{{tree}}");
        if self.run(&["cat-file", "-e", &whole], None).await.is_err() {
            self.fetch([commit]).await?;
        }
        let place = format!("{commit}:{folder}");
        let kind = self.run(&["cat-file", "-t", &place], None).await;
        if kind.is_ok_and(|kind| kind == b"tree\n") {
            let told = text(self.run(&["ls-tree", "-r", "-z", &place], None).await?)?;
            told.split_terminator('\0').map(entry).collect()
        } else {
            Err(Error::Runtime(format!("The repository has no folder {folder}")))
        }
    }

    /// What these files hold, in their order; `None` when that is more than `limit` bytes.
    pub async fn read(&self, entries: &[Entry], limit: u64) -> Result<Option<Vec<Vec<u8>>>> {
        if entries.is_empty() {
            return Ok(Some(vec![]));
        }
        let ids: Vec<&str> = entries.iter().map(|entry| entry.id.as_str()).collect();
        self.fetch(ids.iter().copied().collect::<BTreeSet<_>>()).await?;
        let lines = ids.join("\n") + "\n";
        // what is small when it comes can be large
        let told = text(self.run(&["cat-file", "--batch-check"], Some(&lines)).await?)?;
        let size = |line: &str| line.split_once(" blob ")?.1.parse::<u64>().ok();
        let sizes: Option<Vec<u64>> = told.lines().map(size).collect();
        let sizes = sizes.filter(|sizes| sizes.len() == entries.len()).ok_or_else(unknown)?;
        let whole = sizes.iter().try_fold(0_u64, |all, size| all.checked_add(*size));
        if whole.is_none_or(|whole| whole > limit) {
            return Ok(None);
        }
        let all = self.run(&["cat-file", "--batch"], Some(&lines)).await?;
        let mut rest = all.as_slice();
        let mut files = Vec::with_capacity(entries.len());
        for size in sizes {
            // `<id> blob <size>`, then the content and the end of a line
            let begins = rest.iter().position(|byte| *byte == b'\n').ok_or_else(unknown)? + 1;
            let ends = begins + usize::try_from(size).map_err(|_| unknown())?;
            files.push(rest.get(begins..ends).ok_or_else(unknown)?.to_vec());
            rest = rest.get(ends + 1..).ok_or_else(unknown)?;
        }
        Ok(Some(files))
    }

    async fn fetch<'a>(&'a self, what: impl IntoIterator<Item = &'a str>) -> Result<()> {
        let mut args = vec![
            "fetch",
            "--quiet",
            "--depth=1",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-auto-gc",
            "--filter=blob:none",
            &self.url,
        ];
        args.extend(what);
        self.run(&args, None).await.map(drop)
    }

    /// Runs git in the store, and stops it when the store, or what it tells, grows too large.
    async fn run(&self, args: &[&str], input: Option<&str>) -> Result<Vec<u8>> {
        let mut command = git::command(&self.store, self.env.iter().map(|(name, value)| (name, value)));
        command
            .env("HOME", &self.store)
            .env("GIT_DIR", &self.store)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("LC_ALL", "C")
            .args(["-c", "credential.helper="])
            .args(["-c", "protocol.allow=never"])
            .args(["-c", &format!("protocol.{}.allow=always", self.protocol)])
            .args(args)
            .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(git::not_started)?;
        let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let writes = async {
            if let (Some(mut stdin), Some(input)) = (stdin, input) {
                // one that does not take it all says why
                let _ = stdin.write_all(input.as_bytes()).await;
            }
        };
        let ends = async {
            let (_, told, why) = tokio::join!(writes, up_to(stdout, LARGEST), up_to(stderr, WHY));
            let (told, why) = (told?, why?);
            // one that still tells more finds nobody who listens, and ends
            Ok::<_, Error>((child.wait().await?, told, why))
        };
        let grows = async {
            while size(&self.store) <= LARGEST {
                tokio::time::sleep(LOOK).await;
            }
        };
        let done = async {
            tokio::select! {
                done = ends => done,
                () = grows => Err(large()),
            }
        };
        let (status, told, why) = git::in_time(done, "The repository did not answer in time").await??;
        if told.len() as u64 > LARGEST || size(&self.store) > LARGEST {
            return Err(large());
        }
        if status.success() {
            return Ok(told);
        }
        let why = String::from_utf8_lossy(&why);
        Err(if git::stands_in(&why) {
            git::missing()
        } else {
            Error::Runtime(told_why(&why))
        })
    }
}

/// What comes, and one byte more than `limit` when there is more.
async fn up_to(from: Option<impl AsyncRead + Unpin>, limit: u64) -> Result<Vec<u8>> {
    let mut all = Vec::new();
    if let Some(from) = from {
        from.take(limit + 1).read_to_end(&mut all).await?;
    }
    Ok(all)
}

/// What went wrong, without the words that are for somebody at a terminal.
fn told_why(why: &str) -> String {
    // a server that is not told who asks says the same of what is not there and of what is not for everybody
    if why.contains("could not read Username") || why.contains("Repository not found") {
        return "There is no repository at this link that everybody can read".into();
    }
    let said = why.lines().filter_map(|line| line.strip_prefix("fatal: ")).next_back();
    format!("The repository could not be read: {}", said.unwrap_or(why).trim())
}

fn large() -> Error {
    let most = LARGEST / (1024 * 1024);
    Error::Runtime(format!(
        "The repository holds more than the {most} MB that Waja takes of one"
    ))
}

fn unknown() -> Error {
    Error::Runtime("The repository does not hold what it named".into())
}

fn text(bytes: Vec<u8>) -> Result<String> {
    String::from_utf8(bytes).map_err(|_| Error::Runtime("The repository has a name that is no text".into()))
}

fn is_id(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// A line of `ls-tree`: `<mode> <type> <id>`, a tab and the path.
fn entry(line: &str) -> Result<Entry> {
    let (what, path) = line.split_once('\t').ok_or_else(unknown)?;
    let mut what = what.split(' ');
    let mode = match what.next() {
        Some("100755") => Mode::Runs,
        Some("120000") => Mode::Link,
        Some("160000") => Mode::Module,
        Some(mode) if mode.starts_with("100") => Mode::Plain,
        _ => return Err(unknown()),
    };
    Ok(Entry {
        path: path.to_owned(),
        mode,
        id: what.nth(1).ok_or_else(unknown)?.to_owned(),
    })
}

/// How much is in a folder. What goes while it is looked at does not count.
fn size(folder: &Path) -> u64 {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => size(&entry.path()),
            _ => entry.metadata().map_or(0, |found| found.len()),
        })
        .sum()
}
