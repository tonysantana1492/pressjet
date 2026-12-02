//! File-based redaction commands. Artifacts are published exclusively and have private permissions.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

use pressjet_engine::{
    Limits, RedactionOptions, RedactionPlan, RedactionPlanKey, apply_redaction_with,
    plan_redaction_with, preview_redaction_with, redact_flattened,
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
            let pdf = read(input.as_ref(), MAX_PDF)?;
            let regions = read_json(rectangles.as_ref())?;
            publish(output.as_ref(), &redact_flattened(&pdf, &regions, limits)?)
        }
        _ => Err(usage()),
    }
}

fn usage() -> String {
    "Use pressjet redact plan, preview, apply or batch. See pressjet --help for arguments.".into()
}

/// Plans are issued by one command and checked by later ones, so every command that issues or
/// reads a plan takes the same key from a file.
fn plan_options(key_file: Option<&str>) -> Result<RedactionOptions, String> {
    let path = key_file.ok_or(
        "Pass --plan-key-file <file> to plan, preview, apply and batch: a plan is accepted only \
         with the key that issued it. Make a key once with: head -c 32 /dev/urandom > plan.key",
    )?;
    let secret = read(path.as_ref(), MAX_KEY)?;
    let key = RedactionPlanKey::new(&secret)
        .map_err(|_| format!("{path}: a plan key file holds 32 to 1024 bytes"))?;
    Ok(RedactionOptions::default().with_plan_key(key))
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
    let (input, plan, output) = (
        within(directory, &job.input, Some("invalid_input"))?,
        within(directory, &job.plan, Some("invalid_plan"))?,
        within(directory, &job.output, None)?,
    );
    let pdf = read(&input, MAX_PDF).map_err(|_| "invalid_input")?;
    let plan: RedactionPlan = read_json(&plan).map_err(|_| "invalid_plan")?;
    let bytes =
        apply_redaction_with(&pdf, &plan, limits, options).map_err(|_| "redaction_refused")?;
    publish(&output, &bytes).map_err(|_| "output_error")
}

/// Resolves a manifest path inside the manifest's (canonical) folder: relative, without `..`, and
/// not reaching outside the folder through a symbolic link. An existing file, whose absence is
/// reported as `missing`, is resolved itself; an output is resolved through its folder, and
/// publishing never replaces an existing entry.
fn within(
    directory: &Path,
    path: &Path,
    missing: Option<&'static str>,
) -> Result<PathBuf, &'static str> {
    let mut parts = path.components().filter(|part| *part != Component::CurDir).peekable();
    if parts.peek().is_none() || !parts.all(|part| matches!(part, Component::Normal(_))) {
        return Err("invalid_path");
    }
    let joined = directory.join(path);
    let resolved = if let Some(missing) = missing {
        std::fs::canonicalize(&joined).map_err(|_| missing)?
    } else {
        let name = joined.file_name().ok_or("invalid_path")?;
        let folder = joined.parent().ok_or("invalid_path")?;
        std::fs::canonicalize(folder).map_err(|_| "output_error")?.join(name)
    };
    if resolved.starts_with(directory) { Ok(resolved) } else { Err("invalid_path") }
}
