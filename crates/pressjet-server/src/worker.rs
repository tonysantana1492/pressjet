//! Worker mode: reads job frames from standard input and writes result frames to standard output,
//! one job at a time, until the parent closes the stream.

use std::collections::{BTreeMap, HashMap};
use std::io::{self, BufReader, BufWriter};
use std::sync::Arc;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use pressjet_engine::{
    Error, ErrorKind, ImageAssets, Limits, Operation, Signer, generate_with_images, run as render,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::protocol::{read_job, write_result};

/// Caps the memory one worker may allocate, so a hostile document ends its own process only.
#[allow(unsafe_code)]
fn limit_memory(megabytes: usize) -> io::Result<()> {
    let bytes = (megabytes as libc::rlim_t).saturating_mul(1024 * 1024);
    let limit = libc::rlimit { rlim_cur: bytes, rlim_max: bytes };

    // SAFETY: `setrlimit` only reads the struct it is given; a failure leaves the process as it was.
    if unsafe { libc::setrlimit(libc::RLIMIT_DATA, &limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Prevent core dumps and protect server and worker memory/environments from same-UID inspection.
#[allow(unsafe_code)]
pub fn protect_process() -> io::Result<()> {
    let no_core_dumps = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: the limit points to a live struct and prctl uses only scalar arguments.
    if unsafe { libc::setrlimit(libc::RLIMIT_CORE, &no_core_dumps) } != 0
        || cfg!(target_os = "linux") && disable_dumping() != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn disable_dumping() -> libc::c_int {
    // SAFETY: PR_SET_DUMPABLE with a zero scalar argument does not access user memory.
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) }
}

#[cfg(not(target_os = "linux"))]
fn disable_dumping() -> libc::c_int {
    0
}

/// Job workers use inherited pipes and need no sockets. Block socket creation (including
/// io_uring, which has its own socket operations) before reading any job.
#[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
#[allow(unsafe_code)]
fn restrict_network() -> io::Result<()> {
    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xc000_003e;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xc000_00b7;

    let statement = |code, k| libc::sock_filter { code, jt: 0, jf: 0, k };
    let equal = |k, jt, jf| libc::sock_filter {
        code: (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16,
        jt,
        jf,
        k,
    };
    let load_word = (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16;
    let ret = (libc::BPF_RET | libc::BPF_K) as u16;
    let mut filter = [
        statement(load_word, 4), // seccomp_data.arch
        equal(ARCH, 1, 0),
        statement(ret, libc::SECCOMP_RET_KILL_PROCESS),
        statement(load_word, 0), // seccomp_data.nr
        #[cfg(target_arch = "x86_64")]
        libc::sock_filter {
            code: (libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K) as u16,
            jt: 4,
            jf: 0,
            k: 0x4000_0000, // x32 syscall bit
        },
        equal(libc::SYS_socket as u32, 3, 0),
        equal(libc::SYS_socketpair as u32, 2, 0),
        equal(libc::SYS_io_uring_setup as u32, 1, 0),
        statement(ret, libc::SECCOMP_RET_ALLOW),
        statement(ret, libc::SECCOMP_RET_ERRNO | libc::EPERM as u32),
    ];
    let program = libc::sock_fprog { len: filter.len() as u16, filter: filter.as_mut_ptr() };

    // SAFETY: prctl copies the fixed filter from a valid stack allocation during the call.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0
        || unsafe { libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &program) } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64"))))]
fn restrict_network() -> io::Result<()> {
    // The published server targets Linux x86_64 and aarch64. On other systems use deployment
    // network isolation (native render workers on those systems have no seccomp filter).
    Ok(())
}

/// Runs one job. HTML is compiled into a native document first, and a check of HTML reports
/// what the compiler noticed with the layout report.
pub fn run_job(
    operation: Operation,
    body: &[u8],
    limits: &Limits,
    signer: Option<&Signer>,
    images: BTreeMap<String, Vec<u8>>,
) -> Result<Vec<u8>, Error> {
    if !matches!(operation, Operation::Html | Operation::Check) {
        return render(operation, body, limits, signer);
    }

    let request: Value = match serde_json::from_slice(body) {
        Ok(request) => request,
        Err(_) => return render(operation, body, limits, signer),
    };
    if request.get("html").is_none() {
        return render(operation, body, limits, signer);
    }
    let fields = request
        .as_object()
        .ok_or_else(|| refusal(ErrorKind::Request, "The request body must be an object"))?;

    if fields.get("version").and_then(Value::as_f64) != Some(1.0) {
        return Err(refusal(
            ErrorKind::Request,
            "Unsupported protocol version: send \"version\": 1",
        ));
    }

    let mut references = HashMap::with_capacity(images.len());
    let mut assets = ImageAssets::with_capacity(images.len());
    for (name, bytes) in images {
        // The layout needs to commit to the image content, including when it is signed.
        let reference =
            format!("pressjet-image:{}", URL_SAFE_NO_PAD.encode(Sha256::digest(&bytes)));
        references.insert(name, reference.clone());
        assets.entry(reference).or_insert_with(|| Arc::new(bytes));
    }
    let compiled =
        pressjet_html::compile_with_images(fields, &pressjet_engine::font_families(), &references);

    match (operation, compiled) {
        (Operation::Check, compiled) => {
            let (body, found) = match compiled {
                Ok(compiled) => (Some(compiled.body), compiled.diagnostics.to_json()),
                Err(diagnostics) => (None, diagnostics.to_json()),
            };
            let mut report: Value = match &body {
                Some(body) => serde_json::from_slice(&render(
                    Operation::Check,
                    body.to_string().as_bytes(),
                    limits,
                    None,
                )?)
                .map_err(|_| refusal(ErrorKind::Document, "The report could not be written"))?,
                None => {
                    serde_json::json!({ "ok": false, "pageCount": 0, "pages": [], "diagnostics": [] })
                }
            };

            if found.iter().any(|entry| entry["severity"] == "error") {
                report["ok"] = Value::Bool(false);
            }

            if let Some(diagnostics) = report["diagnostics"].as_array_mut() {
                diagnostics.splice(0..0, found);
            }

            Ok(report.to_string().into_bytes())
        }
        (_, Ok(compiled)) => generate_with_images(
            compiled.body.get("layout"),
            compiled.body.get("fonts"),
            limits,
            Some(&assets),
        )
        .map_err(Error::from_reason),
        (_, Err(diagnostics)) => {
            // The reason names only diagnostic codes: messages can name the caller's resources.
            let mut codes: Vec<&str> = diagnostics.list.iter().map(|entry| entry.code).collect();

            codes.sort_unstable();
            codes.dedup();

            let kind = if codes.contains(&"invalid_request") {
                ErrorKind::Request
            } else {
                ErrorKind::Document
            };

            Err(refusal(
                kind,
                &format!(
                    "The HTML cannot be rendered ({}); POST it to /v1/check for the details",
                    codes.join(", ")
                ),
            ))
        }
    }
}

fn refusal(kind: ErrorKind, message: &str) -> Error {
    Error { kind, message: message.to_owned() }
}

pub fn run(heap_mb: Option<usize>) -> io::Result<()> {
    restrict_network()?;
    if let Some(megabytes) = heap_mb {
        limit_memory(megabytes)?;
    }

    let mut input = BufReader::with_capacity(1 << 16, io::stdin().lock());
    let mut output = BufWriter::with_capacity(1 << 16, io::stdout().lock());

    while let Some(job) = read_job(&mut input)? {
        let limit = job.limits.maximum_response_bytes;

        let result =
            run_job(job.operation, &job.body, &job.limits, job.signer.as_ref(), job.images)
                .and_then(|bytes| {
                    if bytes.len() > limit {
                        Err(Error {
                            kind: ErrorKind::Limit,
                            message: "Output byte budget exceeded".to_string(),
                        })
                    } else {
                        Ok(bytes)
                    }
                });

        write_result(&mut output, &result)?;
    }

    Ok(())
}

#[cfg(all(test, target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
mod tests {
    use super::*;

    #[test]
    fn a_worker_cannot_open_a_socket() {
        std::thread::spawn(|| {
            restrict_network().unwrap();
            let failure = std::net::TcpListener::bind("127.0.0.1:0").unwrap_err();
            assert_eq!(failure.kind(), io::ErrorKind::PermissionDenied);
        })
        .join()
        .unwrap();
    }
}
