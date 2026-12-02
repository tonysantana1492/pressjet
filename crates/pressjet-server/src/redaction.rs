//! File-based redaction commands. Artifacts are published exclusively and have private permissions.

use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

use pressjet_engine::{
    Limits, RedactionOptions, RedactionPlan, RedactionPlanKey, apply_redaction_with,
    plan_redaction_with, preview_redaction_with, redact_flattened_with,
};
use serde::{Deserialize, Serialize};

const MAX_PDF: u64 = 32 * 1024 * 1024;
const MAX_JSON: u64 = 128 * 1024;
const MAX_KEY: u64 = 1024;
const KEY_FLAG: &str = "--plan-key-file";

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
            let options = plan_options(key_file)?;
            let pdf = read(input.as_ref(), MAX_PDF)?;
            let request = read_json(selectors.as_ref())?;
            let plan = plan_redaction_with(&pdf, &request, limits, &options)
                .map_err(|error| error.to_string())?;
            let json = serde_json::to_vec_pretty(&plan).map_err(|error| error.to_string())?;
            publish(output.as_ref(), &json)
        }
        [action @ ("apply" | "preview"), input, plan, output] => {
            let options = plan_options(key_file)?;
            let pdf = read(input.as_ref(), MAX_PDF)?;
            let plan: RedactionPlan = read_json(plan.as_ref())?;
            let render =
                if *action == "apply" { apply_redaction_with } else { preview_redaction_with };
            let bytes = render(&pdf, &plan, limits, &options).map_err(|error| error.to_string())?;
            publish(output.as_ref(), &bytes)
        }
        ["batch", manifest] => batch(manifest.as_ref(), limits, &plan_options(key_file)?),
        [input, rectangles, output] => {
            let options = RedactionOptions::default().with_maximum_millis(timeout()?);
            let pdf = read(input.as_ref(), MAX_PDF)?;
            let regions = read_json(rectangles.as_ref())?;
            publish(output.as_ref(), &redact_flattened_with(&pdf, &regions, limits, &options)?)
        }
        _ => Err(usage()),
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
/// made on first use.
fn plan_options(key_file: Option<&str>) -> Result<RedactionOptions, String> {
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
    let key = RedactionPlanKey::new(&secret).map_err(|error| format!("plan key: {error}"))?;
    Ok(RedactionOptions::default().with_plan_key(key).with_maximum_millis(timeout()?))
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

fn batch(manifest_path: &Path, limits: &Limits, options: &RedactionOptions) -> Result<(), String> {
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
            error: apply_job(job, &directory, limits, options).err(),
        })
        .collect();
    let summary = serde_json::json!({ "version": 1, "jobs": results });
    writeln!(std::io::stdout().lock(), "{summary}").map_err(|error| error.to_string())?;
    if results.iter().any(|result| result.error.is_some()) {
        return Err("One or more redaction jobs failed".into());
    }
    Ok(())
}

fn apply_job(
    job: &Job,
    directory: &Path,
    limits: &Limits,
    options: &RedactionOptions,
) -> Result<(), &'static str> {
    let (input, plan, (output, _)) = (
        within(directory, &job.input, Some("invalid_input"))?,
        within(directory, &job.plan, Some("invalid_plan"))?,
        within(directory, &job.output, None)?,
    );
    let pdf = read_confined(directory, input, MAX_PDF, "invalid_input")?;
    let plan: RedactionPlan =
        serde_json::from_slice(&read_confined(directory, plan, MAX_JSON, "invalid_plan")?)
            .map_err(|_| "invalid_plan")?;
    let bytes =
        apply_redaction_with(&pdf, &plan, limits, options).map_err(|_| "redaction_refused")?;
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
