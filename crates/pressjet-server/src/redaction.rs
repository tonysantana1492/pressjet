//! File-based redaction commands. Artifacts are published exclusively and have private permissions.
//!
//! Each command reads and checks its files, then interprets and renders the PDF in a child
//! process that limits its own memory and processor time; the parent kills it at the time
//! budget. Only the parent writes files, and only after the child has succeeded.

use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use pressjet_engine::{
    Limits, RedactionOptions, RedactionPlan, RedactionPlanKey, apply_redaction_with,
    plan_redaction_with, preview_redaction_with, redact_flattened_with,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::worker::{Limit, limit};

const MAX_PDF: u64 = 32 * 1024 * 1024;
const MAX_JSON: u64 = 128 * 1024;
/// Bytes a redaction plan, as sent to the child, may take.
const MAX_PLAN: u64 = 8 * 1024 * 1024;
const MAX_KEY: u64 = 1024;
const KEY_FLAG: &str = "--plan-key-file";
/// The hidden command that runs one redaction in a child process.
pub(super) const CHILD: &str = "__redact-child";
/// The child's exit code for a redaction the engine refused; its message is on standard error.
const REFUSED: i32 = 3;
/// Time past the budget the child is given to refuse on its own before it is killed.
const GRACE: Duration = Duration::from_millis(250);
/// The code and message of a redaction stopped by its memory, processor or time limit.
const RESOURCES: &str = "redaction_resources_exceeded";
/// The code of a redacted PDF larger than the response limit.
const TOO_LARGE: &str = "redaction_output_too_large";

pub(super) fn run(arguments: &[&str], limits: &Limits) -> Result<(), String> {
    let mut key_file = None;
    let mut rest = Vec::with_capacity(arguments.len());
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        if *word == KEY_FLAG {
            let path = words.next().ok_or("--plan-key-file needs a file")?;
            if key_file.replace(*path).is_some() {
                return Err("Pass --plan-key-file once".into());
            }
        } else {
            rest.push(*word);
        }
    }
    match rest.as_slice() {
        ["plan", input, selectors, output] => {
            let key = plan_key(key_file)?;
            let pdf = read(input.as_ref(), MAX_PDF)?;
            let request: Value = read_json(selectors.as_ref())?;
            let request = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
            let plan = isolated(Operation::Plan, &pdf, &request, &key, limits)?;
            publish(output.as_ref(), &plan)
        }
        [action @ ("apply" | "preview"), input, plan, output] => {
            let key = plan_key(key_file)?;
            let pdf = read(input.as_ref(), MAX_PDF)?;
            let plan: RedactionPlan = read_json(plan.as_ref())?;
            let plan = serde_json::to_vec(&plan).map_err(|error| error.to_string())?;
            let operation = if *action == "apply" { Operation::Apply } else { Operation::Preview };
            publish(output.as_ref(), &isolated(operation, &pdf, &plan, &key, limits)?)
        }
        ["batch", manifest] => batch(manifest.as_ref(), limits, &plan_key(key_file)?),
        [input, rectangles, output] => {
            let pdf = read(input.as_ref(), MAX_PDF)?;
            let regions: Value = read_json(rectangles.as_ref())?;
            let regions = serde_json::to_vec(&regions).map_err(|error| error.to_string())?;
            publish(output.as_ref(), &isolated(Operation::Flatten, &pdf, &regions, &[], limits)?)
        }
        _ => Err(usage()),
    }
}

/// What a child process does with its PDF.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Operation {
    Plan,
    Preview,
    Apply,
    Flatten,
}

/// The limits a child runs under, sent ahead of its inputs.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Header {
    operation: Operation,
    maximum_millis: u64,
    memory_megabytes: usize,
    processor_seconds: u64,
}

/// Why a child produced no output.
enum Failure {
    /// The engine refused the redaction, with its message.
    Refused(String),
    /// The child passed its memory, processor or time limit, or ended abnormally.
    Resources(String),
    /// The redacted PDF is larger than the response limit.
    TooLarge(String),
}

impl From<Failure> for String {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Refused(message)
            | Failure::Resources(message)
            | Failure::TooLarge(message) => message,
        }
    }
}

/// The time budget, and the memory and processor time a child may use.
fn budget(operation: Operation) -> Result<Header, String> {
    let maximum_millis = timeout()?;
    let memory_megabytes = crate::config::integer("PRESSJET_REDACTION_HEAP_MB", 1024, 16, 65_536)?;
    let processor_millis =
        crate::config::integer("PRESSJET_REDACTION_CPU_MS", maximum_millis as usize, 100, 600_000)?;
    Ok(Header {
        operation,
        maximum_millis,
        memory_megabytes,
        processor_seconds: (processor_millis as u64).div_ceil(1000),
    })
}

fn frame(buffer: &mut Vec<u8>, bytes: &[u8]) {
    buffer.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
    buffer.extend_from_slice(bytes);
}

fn read_frame(input: &mut impl Read, limit: u64) -> Result<Vec<u8>, String> {
    let mut length = [0; 8];
    input.read_exact(&mut length).map_err(|error| error.to_string())?;
    let length = u64::from_le_bytes(length);
    if length > limit {
        return Err("A redaction input exceeds its byte limit".into());
    }
    let mut bytes = vec![0; length as usize];
    input.read_exact(&mut bytes).map_err(|error| error.to_string())?;
    Ok(bytes)
}

/// Runs one redaction in a child process of this program and returns what it wrote. The child
/// is killed once the time budget, and a short grace, has passed; a child that ends on a signal
/// or with an unexpected status, as an exhausted memory or processor limit makes it, is reported
/// as `redaction_resources_exceeded`.
fn isolated(
    operation: Operation,
    pdf: &[u8],
    input: &[u8],
    key: &[u8],
    limits: &Limits,
) -> Result<Vec<u8>, Failure> {
    let header = budget(operation).map_err(Failure::Refused)?;
    let resources = || {
        Failure::Resources(format!(
            "Redaction resources exceeded ({RESOURCES}): the redaction needed more memory or \
             processor time than PRESSJET_REDACTION_HEAP_MB and PRESSJET_REDACTION_CPU_MS allow"
        ))
    };
    let mut request = Vec::with_capacity(pdf.len() + input.len() + 256);
    frame(&mut request, &serde_json::to_vec(&header).map_err(|e| Failure::Refused(e.to_string()))?);
    frame(&mut request, pdf);
    frame(&mut request, input);
    frame(&mut request, key);
    let program = std::env::current_exe().map_err(|error| Failure::Refused(error.to_string()))?;
    let mut child = Command::new(program)
        .arg(CHILD)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| Failure::Refused(format!("Unable to start the redaction: {error}")))?;
    let (Some(mut stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Failure::Refused("Unable to start the redaction".into()));
    };
    let writer = std::thread::spawn(move || {
        // A child that stops reading has ended; its status says why.
        let _ = stdin.write_all(&request);
    });
    let output_limit = limits.maximum_response_bytes as u64;
    let reader = std::thread::spawn(move || {
        let mut output = Vec::new();
        let _ = stdout.take(output_limit + 1).read_to_end(&mut output);
        output
    });
    let errors = std::thread::spawn(move || {
        let mut message = Vec::new();
        let _ = stderr.take(64 * 1024).read_to_end(&mut message);
        message
    });
    let deadline = Instant::now() + Duration::from_millis(header.maximum_millis) + GRACE;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Failure::Refused(error.to_string()));
            }
        }
    };
    let _ = writer.join();
    let output = reader.join().unwrap_or_default();
    let message = errors.join().unwrap_or_default();
    // Output past the limit is not read, so the child cannot finish writing it.
    if output.len() as u64 > output_limit {
        return Err(Failure::TooLarge(format!(
            "The redacted PDF exceeds the {output_limit}-byte response limit ({TOO_LARGE}); \
             redact fewer pages at a time"
        )));
    }
    match status {
        None => Err(Failure::Resources(format!(
            "Redaction time budget exceeded ({RESOURCES}): the redaction was stopped"
        ))),
        Some(status) if status.success() && output.len() as u64 <= output_limit => Ok(output),
        Some(status) if status.signal().is_none() && status.code() == Some(REFUSED) => {
            Err(Failure::Refused(String::from_utf8_lossy(&message).trim().to_owned()))
        }
        Some(_) => Err(resources()),
    }
}

fn parse<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, String> {
    serde_json::from_slice(bytes).map_err(|error| error.to_string())
}

/// The child process: limits itself, reads one redaction from standard input, and writes the
/// result to standard output. Returns the process exit code.
pub(super) fn child(limits: Result<Limits, String>) -> i32 {
    let result = (|| {
        let mut input = std::io::stdin().lock();
        let header: Header = serde_json::from_slice(&read_frame(&mut input, MAX_JSON)?)
            .map_err(|error| error.to_string())?;
        limit(Limit::Memory(header.memory_megabytes)).map_err(|error| error.to_string())?;
        limit(Limit::Processor(header.processor_seconds)).map_err(|error| error.to_string())?;
        let pdf = read_frame(&mut input, MAX_PDF)?;
        let request = read_frame(&mut input, MAX_PLAN)?;
        let key = read_frame(&mut input, MAX_KEY)?;
        let limits = limits?;
        let mut options = RedactionOptions::default().with_maximum_millis(header.maximum_millis);
        if !key.is_empty() {
            let key = RedactionPlanKey::new(&key).map_err(|error| error.to_string())?;
            options = options.with_plan_key(key);
        }
        match header.operation {
            Operation::Plan => {
                let request: Value = parse(&request)?;
                let plan = plan_redaction_with(&pdf, &request, &limits, &options)
                    .map_err(|error| error.to_string())?;
                serde_json::to_vec_pretty(&plan).map_err(|error| error.to_string())
            }
            Operation::Preview | Operation::Apply => {
                let plan: RedactionPlan = parse(&request)?;
                let render = if matches!(header.operation, Operation::Apply) {
                    apply_redaction_with
                } else {
                    preview_redaction_with
                };
                render(&pdf, &plan, &limits, &options).map_err(|error| error.to_string())
            }
            Operation::Flatten => {
                let regions: Value = parse(&request)?;
                redact_flattened_with(&pdf, &regions, &limits, &options)
            }
        }
    })();
    match result {
        Ok(bytes) => {
            let mut output = std::io::stdout().lock();
            match output.write_all(&bytes).and_then(|()| output.flush()) {
                Ok(()) => 0,
                Err(_) => REFUSED,
            }
        }
        Err(message) => {
            eprintln!("{message}");
            REFUSED
        }
    }
}

fn usage() -> String {
    "Use pressjet redact plan, preview, apply or batch. See pressjet --help for arguments.".into()
}

fn timeout() -> Result<u64, String> {
    crate::config::integer("PRESSJET_REDACTION_TIMEOUT_MS", 30_000, 100, 600_000)
        .map(|milliseconds| milliseconds as u64)
}

/// Plans are issued by one command and checked by later ones, so every command that issues or
/// reads a plan uses the same key: the file named by `--plan-key-file`, or else this user's key,
/// made on first use. Returns the key's bytes, checked.
fn plan_key(key_file: Option<&str>) -> Result<Vec<u8>, String> {
    let secret = match key_file {
        Some(path) => {
            let path = Path::new(path);
            let (mut file, metadata) = open_key(path)?;
            if metadata.mode() & 0o077 != 0 {
                eprintln!(
                    "pressjet: warning: other users can access the plan key {}; run chmod 600 on it",
                    path.display()
                );
            }
            read_key(&mut file, path)?
        }
        None => user_key()?,
    };
    RedactionPlanKey::new(&secret).map_err(|error| format!("plan key: {error}"))?;
    Ok(secret)
}

fn open_key(path: &Path) -> Result<(File, std::fs::Metadata), String> {
    let file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let metadata = file.metadata().map_err(|error| format!("{}: {error}", path.display()))?;
    Ok((file, metadata))
}

fn read_key(file: &mut File, path: &Path) -> Result<Vec<u8>, String> {
    let mut secret = Vec::new();
    file.take(MAX_KEY + 1)
        .read_to_end(&mut secret)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if !(32..=MAX_KEY as usize).contains(&secret.len()) {
        return Err(format!("{}: a plan key file holds 32 to 1024 bytes", path.display()));
    }
    Ok(secret)
}

/// `$XDG_CONFIG_HOME/pressjet/redaction-plan.key`, or `~/.config/pressjet/redaction-plan.key`.
fn user_key_path() -> Option<PathBuf> {
    let configured = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|home| home.is_absolute())
                .map(|home| home.join(".config"))
        })?;
    Some(configured.join("pressjet").join("redaction-plan.key"))
}

/// Reads this user's plan key, making it on first use. The key is refused if it is a symbolic
/// link, if another user owns it or its folder, if other users can access it, or if other users
/// can change its folder.
fn user_key() -> Result<Vec<u8>, String> {
    let path = user_key_path().ok_or(
        "HOME is not set: pass --plan-key-file <file> to plan, preview, apply and batch. A plan \
         is accepted only with the key that issued it; make one with: \
         head -c 32 /dev/urandom > plan.key",
    )?;
    let folder = path.parent().ok_or("the plan key needs a folder")?;
    let failed = |path: &Path, error: std::io::Error| format!("{}: {error}", path.display());
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)
        .map_err(|error| failed(folder, error))?;
    let made = match OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path) {
        Ok(mut file) => {
            let mut secret = [0u8; 32];
            let written = getrandom::fill(&mut secret)
                .map_err(|error| error.to_string())
                .and_then(|()| file.write_all(&secret).map_err(|error| error.to_string()))
                .and_then(|()| file.sync_all().map_err(|error| error.to_string()));
            if let Err(error) = written {
                drop(file);
                let _ = std::fs::remove_file(&path);
                return Err(format!("{}: {error}", path.display()));
            }
            eprintln!("pressjet: made a redaction plan key at {}", path.display());
            true
        }
        // An existing key, possibly in a folder this process cannot write.
        Err(_) if std::fs::symlink_metadata(&path).is_ok() => false,
        Err(error) => return Err(failed(&path, error)),
    };
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
        .map_err(|error| failed(&path, error))?;
    let key = file.metadata().map_err(|error| failed(&path, error))?;
    let place = std::fs::metadata(folder).map_err(|error| failed(folder, error))?;
    // The owner of the files this process makes, or, where it cannot make one, the folder's.
    let owner = match current_owner(folder) {
        Ok(owner) => owner,
        Err(_) if !made => place.uid(),
        Err(error) => return Err(error),
    };
    if key.uid() != owner || place.uid() != owner {
        return Err(format!(
            "{} belongs to another user; pass --plan-key-file with a key of your own",
            if key.uid() == owner { folder } else { path.as_path() }.display()
        ));
    }
    if key.mode() & 0o077 != 0 {
        return Err(format!(
            "{} can be accessed by other users; run chmod 600 on it, or pass --plan-key-file",
            path.display()
        ));
    }
    if place.mode() & 0o022 != 0 {
        return Err(format!(
            "{} can be changed by other users; run chmod 700 on it, or pass --plan-key-file",
            folder.display()
        ));
    }
    remove_stale_probes(folder, owner);
    read_key(&mut file, &path)
}

const PROBE: &str = ".owner-";

/// The owner this process gives the files it makes in `folder`: read from a file made there and
/// removed at once.
fn current_owner(folder: &Path) -> Result<u32, String> {
    let probe = folder.join(format!("{PROBE}{}", std::process::id()));
    let made = || OpenOptions::new().write(true).create_new(true).mode(0o600).open(&probe);
    let file = made()
        .or_else(|error| {
            // A probe left by an earlier process with the same ID.
            if error.kind() != ErrorKind::AlreadyExists {
                return Err(error);
            }
            std::fs::remove_file(&probe)?;
            made()
        })
        .map_err(|error| format!("{}: {error}", folder.display()))?;
    let owner = file.metadata().map(|metadata| metadata.uid());
    drop(file);
    let _ = std::fs::remove_file(&probe);
    owner.map_err(|error| format!("{}: {error}", folder.display()))
}

/// Removes owner probes that interrupted runs left in the key's folder: regular files of the
/// key's owner, named like a probe, untouched for a minute.
fn remove_stale_probes(folder: &Path, owner: u32) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(suffix) = name.to_str().and_then(|name| name.strip_prefix(PROBE)) else {
            continue;
        };
        if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let Ok(metadata) = std::fs::symlink_metadata(entry.path()) else { continue };
        let stale = metadata
            .modified()
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age.as_secs() >= 60);
        if metadata.is_file() && metadata.uid() == owner && stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn read(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if bytes.len() as u64 > limit {
        return Err(format!("{} exceeds its byte limit", path.display()));
    }
    Ok(bytes)
}

pub(super) fn read_pdf(path: &Path) -> Result<Vec<u8>, String> {
    read(path, MAX_PDF)
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    serde_json::from_slice(&read(path, MAX_JSON)?).map_err(|error| {
        format!(
            "{}: invalid JSON at line {}, column {}",
            path.display(),
            error.line(),
            error.column()
        )
    })
}

pub(super) fn publish(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let folder = target.parent().ok_or("An output file is required")?;
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|error| error.to_string())?;
    let suffix = nonce.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    let temporary = folder.join(format!(".pressjet-redaction-{suffix}.tmp"));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)
        .map_err(|error| format!("{}: {error}", target.display()))?;
    let result = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let published = result.and_then(|()| std::fs::hard_link(&temporary, target));
    let _ = std::fs::remove_file(&temporary);
    published.map_err(|error| format!("{}: {error}", target.display()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u8,
    jobs: Vec<Job>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    input: PathBuf,
    plan: PathBuf,
    output: PathBuf,
}

#[derive(Serialize)]
struct JobOutcome {
    job: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'static str>,
}

fn batch(manifest_path: &Path, limits: &Limits, key: &[u8]) -> Result<(), String> {
    let manifest: Manifest = read_json(manifest_path)?;
    if manifest.version != 1 || !(1..=64).contains(&manifest.jobs.len()) {
        return Err("Send a version 1 batch manifest with 1 to 64 jobs".into());
    }
    let directory = manifest_path.parent().ok_or("Invalid batch manifest path")?;
    let directory = if directory.as_os_str().is_empty() { Path::new(".") } else { directory };
    let directory = std::fs::canonicalize(directory)
        .map_err(|error| format!("{}: {error}", directory.display()))?;
    let results: Vec<_> = manifest
        .jobs
        .iter()
        .enumerate()
        .map(|(index, job)| JobOutcome {
            job: index + 1,
            error: apply_job(job, &directory, limits, key).err(),
        })
        .collect();
    let summary = serde_json::json!({ "version": 1, "jobs": results });
    writeln!(std::io::stdout().lock(), "{summary}").map_err(|error| error.to_string())?;
    if results.iter().any(|result| result.error.is_some()) {
        return Err("One or more redaction jobs failed".into());
    }
    Ok(())
}

fn apply_job(job: &Job, directory: &Path, limits: &Limits, key: &[u8]) -> Result<(), &'static str> {
    let (input, plan, (output, _)) = (
        within(directory, &job.input, Some("invalid_input"))?,
        within(directory, &job.plan, Some("invalid_plan"))?,
        within(directory, &job.output, None)?,
    );
    let pdf = read_confined(directory, input, MAX_PDF, "invalid_input")?;
    let plan: RedactionPlan =
        serde_json::from_slice(&read_confined(directory, plan, MAX_JSON, "invalid_plan")?)
            .map_err(|_| "invalid_plan")?;
    let plan = serde_json::to_vec(&plan).map_err(|_| "invalid_plan")?;
    let bytes =
        isolated(Operation::Apply, &pdf, &plan, key, limits).map_err(|failure| match failure {
            Failure::Refused(_) => "redaction_refused",
            Failure::Resources(_) => RESOURCES,
            Failure::TooLarge(_) => TOO_LARGE,
        })?;
    publish(&output, &bytes).map_err(|_| "output_error")
}

/// A resolved manifest path, with the device and inode of the existing file it named.
type Confined = (PathBuf, Option<(u64, u64)>);

/// Resolves a manifest path inside the manifest's (canonical) folder: relative, without `..`, and
/// not reaching outside the folder through a symbolic link. An existing file, whose absence is
/// reported as `missing`, is resolved itself, with the device and inode it resolved to; an
/// output is resolved through its folder, and publishing never replaces an existing entry.
fn within(
    directory: &Path,
    path: &Path,
    missing: Option<&'static str>,
) -> Result<Confined, &'static str> {
    let mut parts = path.components().filter(|part| *part != Component::CurDir).peekable();
    if parts.peek().is_none() || !parts.all(|part| matches!(part, Component::Normal(_))) {
        return Err("invalid_path");
    }
    let joined = directory.join(path);
    let (resolved, identity) = if let Some(missing) = missing {
        let resolved = std::fs::canonicalize(&joined).map_err(|_| missing)?;
        let metadata = std::fs::symlink_metadata(&resolved).map_err(|_| missing)?;
        (resolved, Some((metadata.dev(), metadata.ino())))
    } else {
        let name = joined.file_name().ok_or("invalid_path")?;
        let folder = joined.parent().ok_or("invalid_path")?;
        (std::fs::canonicalize(folder).map_err(|_| "output_error")?.join(name), None)
    };
    if resolved.starts_with(directory) { Ok((resolved, identity)) } else { Err("invalid_path") }
}

/// Reads a resolved manifest file without following a link, and only if it is still the file
/// that was resolved: same device and inode.
fn read_confined(
    directory: &Path,
    (path, identity): Confined,
    limit: u64,
    unreadable: &'static str,
) -> Result<Vec<u8>, &'static str> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| "invalid_path")?;
    let opened = file.metadata().map_err(|_| unreadable)?;
    if Some((opened.dev(), opened.ino())) != identity || !opened.is_file() {
        return Err("invalid_path");
    }
    // Where the system names open files, the file opened must still be inside the folder.
    let named = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()));
    if named.is_ok_and(|named| !named.starts_with(directory)) {
        return Err("invalid_path");
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).map_err(|_| unreadable)?;
    if bytes.len() as u64 > limit {
        return Err(unreadable);
    }
    Ok(bytes)
}
