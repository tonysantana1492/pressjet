//! The frames exchanged between the HTTP process and a worker process over its standard streams.
//!
//! A job frame carries the operation, the limits, the request body and, for a sign job only, the
//! signing identity. A result frame carries a status byte and the output or the failure reason;
//! the status says which kind of failure it was.
//! Every integer is little endian; every byte string is prefixed with its length as `u32`.

use std::collections::BTreeMap;
use std::io::{self, Read, Write};

use pressjet_engine::{Error, ErrorKind, Identity, Limits, Operation, Signer};

pub const STATUS_DONE: u8 = 0;
pub const STATUS_REQUEST: u8 = 1;
pub const STATUS_DOCUMENT: u8 = 2;
pub const STATUS_LIMIT: u8 = 3;
/// A refusal with a public code: the payload is the code, one `\n`, then the message.
pub const STATUS_CODED: u8 = 4;

const MCP_FLAG: u8 = 0x80;

pub struct Job {
    pub mcp: bool,
    pub operation: Operation,
    pub limits: Limits,
    pub body: Vec<u8>,
    pub images: BTreeMap<String, Vec<u8>>,
    pub signer: Option<Signer>,
}

fn put_bytes(target: &mut Vec<u8>, bytes: &[u8]) {
    target.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    target.extend_from_slice(bytes);
}

/// Everything of a job frame except the body, which the caller writes right after it.
pub fn encode_job_header(
    operation: Operation,
    limits: &Limits,
    body_length: usize,
    mcp: bool,
) -> Vec<u8> {
    let mut frame = Vec::with_capacity(64);

    frame.push(operation as u8 | if mcp { MCP_FLAG } else { 0 });
    frame.extend_from_slice(&(limits.maximum_pages as u64).to_le_bytes());
    frame.extend_from_slice(&limits.maximum_pixels.to_le_bytes());
    frame.extend_from_slice(&(limits.maximum_nodes as u64).to_le_bytes());
    frame.extend_from_slice(&(limits.maximum_response_bytes as u64).to_le_bytes());
    frame.extend_from_slice(&(body_length as u32).to_le_bytes());

    frame
}

/// The part of a job frame that follows the body.
pub fn encode_job_trailer(signer: Option<&Signer>) -> Vec<u8> {
    let mut frame = Vec::new();

    let Some(Signer { identity, location, contact }) = signer else {
        frame.push(0);

        return frame;
    };

    frame.push(1);
    put_bytes(&mut frame, &identity.key);
    frame.extend_from_slice(&(identity.signer as u32).to_le_bytes());
    frame.extend_from_slice(&(identity.certificates.len() as u32).to_le_bytes());

    for certificate in &identity.certificates {
        put_bytes(&mut frame, certificate);
    }

    put_bytes(&mut frame, location.as_bytes());
    put_bytes(&mut frame, contact.as_bytes());

    frame
}

fn read_u8(source: &mut impl Read) -> io::Result<u8> {
    let mut buffer = [0u8; 1];

    source.read_exact(&mut buffer)?;

    Ok(buffer[0])
}

fn read_u32(source: &mut impl Read) -> io::Result<u32> {
    let mut buffer = [0u8; 4];

    source.read_exact(&mut buffer)?;

    Ok(u32::from_le_bytes(buffer))
}

fn read_u64(source: &mut impl Read) -> io::Result<u64> {
    let mut buffer = [0u8; 8];

    source.read_exact(&mut buffer)?;

    Ok(u64::from_le_bytes(buffer))
}

fn read_bytes(source: &mut impl Read) -> io::Result<Vec<u8>> {
    let length = read_u32(source)? as usize;
    let mut bytes = vec![0u8; length];

    source.read_exact(&mut bytes)?;

    Ok(bytes)
}

fn read_text(source: &mut impl Read) -> io::Result<String> {
    String::from_utf8(read_bytes(source)?).map_err(|_| io::ErrorKind::InvalidData.into())
}

/// Reads one job frame. `Ok(None)` means the stream closed between jobs.
pub fn read_job(source: &mut impl Read) -> io::Result<Option<Job>> {
    let mut code = [0u8; 1];

    if source.read(&mut code)? == 0 {
        return Ok(None);
    }

    let mcp = code[0] & MCP_FLAG != 0;
    let operation = Operation::from_code(code[0] & !MCP_FLAG).ok_or(io::ErrorKind::InvalidData)?;

    let limits = Limits {
        maximum_pages: read_u64(source)? as usize,
        maximum_pixels: read_u64(source)?,
        maximum_nodes: read_u64(source)? as usize,
        maximum_response_bytes: read_u64(source)? as usize,
    };

    let body = read_bytes(source)?;
    let count = read_u32(source)? as usize;
    if count > crate::html::MAX_ATTACHMENTS || (count > 0 && !mcp && operation != Operation::Html) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut images = BTreeMap::new();
    for _ in 0..count {
        let name = read_text(source)?;
        if images.insert(name, read_bytes(source)?).is_some() {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }

    let signer = if read_u8(source)? == 1 {
        let key = read_bytes(source)?;
        let signer = read_u32(source)? as usize;
        let count = read_u32(source)? as usize;
        let mut certificates = Vec::with_capacity(count);

        for _ in 0..count {
            certificates.push(read_bytes(source)?);
        }

        Some(Signer {
            identity: Identity { key, certificates, signer },
            location: read_text(source)?,
            contact: read_text(source)?,
        })
    } else {
        None
    };

    Ok(Some(Job { mcp, operation, limits, body, images, signer }))
}

pub fn write_result(target: &mut impl Write, result: &Result<Vec<u8>, Error>) -> io::Result<()> {
    let coded;
    let (status, payload) = match result {
        Ok(bytes) => (STATUS_DONE, bytes.as_slice()),
        Err(error) => match error.code {
            Some(code) => {
                coded = format!("{code}\n{}", error.message);
                (STATUS_CODED, coded.as_bytes())
            }
            None => {
                let status = match error.kind {
                    ErrorKind::Request => STATUS_REQUEST,
                    ErrorKind::Document => STATUS_DOCUMENT,
                    ErrorKind::Limit => STATUS_LIMIT,
                };

                (status, error.message.as_bytes())
            }
        },
    };

    target.write_all(&[status])?;
    target.write_all(&(payload.len() as u32).to_le_bytes())?;
    target.write_all(payload)?;
    target.flush()
}
