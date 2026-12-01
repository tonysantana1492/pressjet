//! File-based redaction commands. Artifacts are published exclusively and have private permissions.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use pressjet_engine::{
    Limits, RedactionPlan, apply_redaction, plan_redaction, preview_redaction, redact_flattened,
};
use serde::{Deserialize, Serialize};

const MAX_PDF: u64 = 32 * 1024 * 1024;
const MAX_JSON: u64 = 128 * 1024;

pub(super) fn run(arguments: &[&str], limits: &Limits) -> Result<(), String> {
    match arguments {
        ["plan", input, selectors, output] => {
            let pdf = read(input.as_ref(), MAX_PDF)?;
            let request = read_json(selectors.as_ref())?;
            let plan = plan_redaction(&pdf, &request, limits).map_err(|error| error.to_string())?;
            let json = serde_json::to_vec_pretty(&plan).map_err(|error| error.to_string())?;
            publish(output.as_ref(), &json)
        }
        [action @ ("apply" | "preview"), input, plan, output] => {
            let pdf = read(input.as_ref(), MAX_PDF)?;
            let plan: RedactionPlan = read_json(plan.as_ref())?;
            let render = if *action == "apply" { apply_redaction } else { preview_redaction };
            let bytes = render(&pdf, &plan, limits).map_err(|error| error.to_string())?;
            publish(output.as_ref(), &bytes)
        }
        ["batch", manifest] => batch(manifest.as_ref(), limits),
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

fn batch(manifest_path: &Path, limits: &Limits) -> Result<(), String> {
    let manifest: Manifest = read_json(manifest_path)?;
    if manifest.version != 1 || !(1..=64).contains(&manifest.jobs.len()) {
        return Err("Send a version 1 batch manifest with 1 to 64 jobs".into());
    }
    let directory = manifest_path.parent().ok_or("Invalid batch manifest path")?;
    let results: Vec<_> = manifest
        .jobs
        .iter()
        .enumerate()
        .map(|(index, job)| JobOutcome {
            job: index + 1,
            error: apply_job(job, directory, limits).err(),
        })
        .collect();
    let summary = serde_json::json!({ "version": 1, "jobs": results });
    writeln!(std::io::stdout().lock(), "{summary}").map_err(|error| error.to_string())?;
    if results.iter().any(|result| result.error.is_some()) {
        return Err("One or more redaction jobs failed".into());
    }
    Ok(())
}

fn apply_job(job: &Job, directory: &Path, limits: &Limits) -> Result<(), &'static str> {
    let pdf = read(&directory.join(&job.input), MAX_PDF).map_err(|_| "invalid_input")?;
    let plan: RedactionPlan = read_json(&directory.join(&job.plan)).map_err(|_| "invalid_plan")?;
    let bytes = apply_redaction(&pdf, &plan, limits).map_err(|_| "redaction_refused")?;
    publish(&directory.join(&job.output), &bytes).map_err(|_| "output_error")
}
