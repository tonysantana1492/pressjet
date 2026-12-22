//! The frames exchanged between the HTTP process and a worker process over its standard streams.
//!
//! A job frame carries the operation, the limits, the key scope its verification codes are signed
//! for (if any), the cache scope that keeps the worker's cached fonts and images of one API key
//! apart from those of another, the request body, the signing identity for the jobs that sign (`/v1/sign`, the
//! pilot's seal and envelope signing), and the raw key-ring JSON for envelope signing jobs only.
//! A result frame carries a status byte and the output or the failure reason; the status says
//! which kind of failure it was.
//! Every integer is little endian; every byte string is prefixed with its length as `u32`.

use std::collections::BTreeMap;
use std::io::{self, IoSlice, Read, Write};
use std::ops::Deref;

use pressjet_engine::{Error, ErrorKind, Identity, Limits, Operation, Signer};
use zeroize::{Zeroize, Zeroizing};

pub const STATUS_DONE: u8 = 0;
pub const STATUS_REQUEST: u8 = 1;
pub const STATUS_DOCUMENT: u8 = 2;
pub const STATUS_LIMIT: u8 = 3;
/// A complete native HTML PDF whose page inspection found layout errors.
pub const STATUS_LAYOUT_ERROR: u8 = 4;

const MCP_FLAG: u8 = 0x80;
/// A page-count job: its body is a rendered PDF, and the result is the PDF's page count as a
/// little-endian `u32`, so the HTTP process never parses a PDF itself.
const PAGE_COUNT_FLAG: u8 = 0x40;
/// A batch merge job: its body is a list of bookmark titles and PDFs (see [`encode_merge_body`]),
/// and the result is the PDFs merged in order with one bookmark for each, so the HTTP process
/// never parses a PDF itself.
const MERGE_FLAG: u8 = 0x20;
/// The code of a `/v1/generate` job whose request is in a file: its body is [`Spooled`] (see
/// [`encode_spooled_job`]). A code of its own, not a flag: operation codes use the low five bits.
const SPOOLED_GENERATE: u8 = 0x1F;
/// Trailer flags: the first byte after the attachments. A job without a key ring keeps the
/// original trailer byte for byte: `0`, or `1` and the signer.
const TRAILER_SIGNER: u8 = 1;
const TRAILER_KEYS: u8 = 2;
/// The largest key ring a job may carry. The server refuses a larger ring when it starts.
pub const MAX_KEY_RING_BYTES: usize = 64 * 1024;

pub struct Job {
    pub mcp: bool,
    /// The body is a PDF whose pages are counted; see [`encode_page_count_header`].
    pub page_count: bool,
    /// The body lists the PDFs to merge, each with its bookmark title; see [`decode_merge_body`].
    pub batch_merge: bool,
    pub operation: Operation,
    pub limits: Limits,
    /// The key scope the job's verification codes are signed for; `None` leaves them unsigned.
    pub verification: Option<[u8; 8]>,
    /// The scope of the worker's caches for this job: the first 8 bytes of the caller's scope
    /// digest (the key's credential digest for requests, the digest of the key id for durable and
    /// signing jobs), sent for every caller whether or not it may sign verification codes.
    pub cache_scope: [u8; 8],
    /// The body as sent, empty when it was parsed as it was read (see `request`).
    pub body: Vec<u8>,
    /// For a large `/v1/generate` body: the request parsed from the frame as it arrived, or
    /// `None` when it is not JSON. The body is then not kept.
    pub request: Option<Option<serde_json::Value>>,
    /// For a spooled `/v1/generate` request: the file that holds it (see [`encode_spooled_job`]).
    pub spool: Option<Spooled>,
    pub images: BTreeMap<String, Vec<u8>>,
    pub signer: Option<FrameSigner>,
    /// The envelope key ring as raw JSON, sent with `Operation::Signing` jobs only. Its secrets
    /// are wiped when the job is dropped.
    pub keys: Option<Zeroizing<Vec<u8>>>,
}

/// The file a spooled request is in, and whether its top-level `store` and `metadata` are the
/// server's to drop before rendering.
pub struct Spooled {
    pub path: std::path::PathBuf,
    pub strip_storage: bool,
}

/// The signing identity read from a job frame. Its private key is wiped when the job is dropped.
pub struct FrameSigner(Signer);

impl Deref for FrameSigner {
    type Target = Signer;

    fn deref(&self) -> &Signer {
        &self.0
    }
}

impl Drop for FrameSigner {
    fn drop(&mut self) {
        self.0.identity.key.zeroize();
    }
}

fn put_bytes(target: &mut Vec<u8>, bytes: &[u8]) {
    target.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    target.extend_from_slice(bytes);
}

/// Everything of a job frame except the body, which the caller writes right after it.
pub fn encode_job_header(
    operation: Operation,
    limits: &Limits,
    verification: Option<[u8; 8]>,
    cache_scope: [u8; 8],
    body_length: usize,
    mcp: bool,
) -> Vec<u8> {
    let flags = if mcp { MCP_FLAG } else { 0 };

    encode_header(operation as u8 | flags, limits, verification, cache_scope, body_length)
}

/// The header and body of a `/v1/generate` job whose request was spooled: the body names the
/// file the worker maps (see `spool`), after one byte that says whether to drop the request's
/// top-level `store` and `metadata`.
pub fn encode_spooled_job(
    limits: &Limits,
    verification: Option<[u8; 8]>,
    cache_scope: [u8; 8],
    path: &std::path::Path,
    strip_storage: bool,
) -> (Vec<u8>, Vec<u8>) {
    let path = path.as_os_str().as_encoded_bytes();
    let mut body = Vec::with_capacity(1 + path.len());

    body.push(u8::from(strip_storage));
    body.extend_from_slice(path);

    (encode_header(SPOOLED_GENERATE, limits, verification, cache_scope, body.len()), body)
}

/// The header of a job that counts the pages of the PDF in its body, within `limits`.
pub fn encode_page_count_header(limits: &Limits, body_length: usize) -> Vec<u8> {
    let code = Operation::Generate as u8 | PAGE_COUNT_FLAG;

    encode_header(code, limits, None, [0; 8], body_length)
}

/// The header of a job that merges the PDFs listed in its body within `limits`.
pub fn encode_merge_header(limits: &Limits, body_length: usize) -> Vec<u8> {
    let code = Operation::Merge as u8 | MERGE_FLAG;

    encode_header(code, limits, None, [0; 8], body_length)
}

/// The body of a batch merge job: the number of PDFs, then for each one its title and its bytes,
/// each prefixed with its length as `u32`.
pub fn encode_merge_body(parts: &[(String, Vec<u8>)]) -> Vec<u8> {
    let length = 4 + parts.iter().map(|(title, pdf)| 8 + title.len() + pdf.len()).sum::<usize>();
    let mut body = Vec::with_capacity(length);

    body.extend_from_slice(&(parts.len() as u32).to_le_bytes());

    for (title, pdf) in parts {
        put_bytes(&mut body, title.as_bytes());
        put_bytes(&mut body, pdf);
    }

    body
}

/// The titles and PDFs of a batch merge body; `None` when the body is not one.
pub fn decode_merge_body(body: &[u8]) -> Option<Vec<(String, &[u8])>> {
    fn take<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
        let (length, tail) = rest.split_first_chunk::<4>()?;
        let length = u32::from_le_bytes(*length) as usize;
        let (bytes, tail) = tail.split_at_checked(length)?;

        *rest = tail;

        Some(bytes)
    }

    let (count, mut rest) = body.split_first_chunk::<4>()?;
    let count = u32::from_le_bytes(*count) as usize;
    let mut parts = Vec::with_capacity(count.min(1 << 16));

    for _ in 0..count {
        let title = String::from_utf8(take(&mut rest)?.to_vec()).ok()?;

        parts.push((title, take(&mut rest)?));
    }

    rest.is_empty().then_some(parts)
}

fn encode_header(
    code: u8,
    limits: &Limits,
    verification: Option<[u8; 8]>,
    cache_scope: [u8; 8],
    body_length: usize,
) -> Vec<u8> {
    let mut frame = Vec::with_capacity(64);

    frame.push(code);
    frame.extend_from_slice(&(limits.maximum_pages as u64).to_le_bytes());
    frame.extend_from_slice(&limits.maximum_pixels.to_le_bytes());
    frame.extend_from_slice(&(limits.maximum_nodes as u64).to_le_bytes());
    frame.extend_from_slice(&(limits.maximum_response_bytes as u64).to_le_bytes());
    frame.push(u8::from(verification.is_some()));
    frame.extend_from_slice(&verification.unwrap_or_default());
    frame.extend_from_slice(&cache_scope);
    frame.extend_from_slice(&(body_length as u32).to_le_bytes());

    frame
}

/// The part of a job frame that follows the body: a flags byte, the signer when flagged, then
/// the key ring when flagged. It carries secrets for the jobs that sign, so it is sized up front
/// (no reallocation leaves a copy behind) and wiped when dropped.
pub fn encode_job_trailer(signer: Option<&Signer>, keys: Option<&[u8]>) -> Zeroizing<Vec<u8>> {
    let flags = if signer.is_some() { TRAILER_SIGNER } else { 0 }
        | if keys.is_some() { TRAILER_KEYS } else { 0 };
    let signer_length = signer.map_or(0, |Signer { identity, location, contact }| {
        4 + identity.key.len()
            + 4
            + 4
            + identity.certificates.iter().map(|certificate| 4 + certificate.len()).sum::<usize>()
            + 4
            + location.len()
            + 4
            + contact.len()
    });
    let length = 1 + signer_length + keys.map_or(0, |keys| 4 + keys.len());
    let mut frame = Zeroizing::new(Vec::with_capacity(length));

    frame.push(flags);

    if let Some(Signer { identity, location, contact }) = signer {
        put_bytes(&mut frame, &identity.key);
        frame.extend_from_slice(&(identity.signer as u32).to_le_bytes());
        frame.extend_from_slice(&(identity.certificates.len() as u32).to_le_bytes());

        for certificate in &identity.certificates {
            put_bytes(&mut frame, certificate);
        }

        put_bytes(&mut frame, location.as_bytes());
        put_bytes(&mut frame, contact.as_bytes());
    }

    if let Some(keys) = keys {
        put_bytes(&mut frame, keys);
    }

    debug_assert_eq!(frame.len(), length);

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

/// Reads exactly `length` bytes into a vector sized for them, without filling it with zeros
/// first. A stream that ends sooner is an error, never a shorter value.
fn read_length(source: &mut impl Read, length: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(length);

    Read::take(&mut *source, length as u64).read_to_end(&mut bytes)?;

    if bytes.len() != length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }

    Ok(bytes)
}

fn read_bytes(source: &mut impl Read) -> io::Result<Vec<u8>> {
    let length = read_u32(source)? as usize;

    read_length(source, length)
}

/// Reads the signer's private key into a buffer of its exact size, filled in place, so the vector
/// the job wipes is the only copy of the key in the heap.
fn read_key(source: &mut impl Read) -> io::Result<Vec<u8>> {
    let length = read_u32(source)? as usize;
    let mut key = vec![0u8; length];

    source.read_exact(&mut key)?;

    Ok(key)
}

fn read_text(source: &mut impl Read) -> io::Result<String> {
    String::from_utf8(read_bytes(source)?).map_err(|_| io::ErrorKind::InvalidData.into())
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(crate) fn trim_job(length: usize, streamed_or_spooled: bool) -> bool {
    let threshold = if cfg!(target_feature = "crt-static") { 8 * 1024 } else { 128 * 1024 };
    length >= threshold || streamed_or_spooled
}

/// Reads one job frame. `Ok(None)` means the stream closed between jobs.
pub fn read_job(source: &mut impl Read) -> io::Result<Option<Job>> {
    let mut code = [0u8; 1];

    if source.read(&mut code)? == 0 {
        return Ok(None);
    }

    let spooled = code[0] == SPOOLED_GENERATE;
    if spooled {
        code[0] = Operation::Generate as u8;
    }
    let mcp = code[0] & MCP_FLAG != 0;
    let page_count = code[0] & PAGE_COUNT_FLAG != 0;
    let batch_merge = code[0] & MERGE_FLAG != 0;
    if [mcp, page_count, batch_merge].into_iter().filter(|flag| *flag).count() > 1
        || (batch_merge && code[0] & !(MERGE_FLAG) != Operation::Merge as u8)
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let operation = Operation::from_code(code[0] & !(MCP_FLAG | PAGE_COUNT_FLAG | MERGE_FLAG))
        .ok_or(io::ErrorKind::InvalidData)?;

    let limits = Limits {
        maximum_pages: read_u64(source)? as usize,
        maximum_pixels: read_u64(source)?,
        maximum_nodes: read_u64(source)? as usize,
        maximum_response_bytes: read_u64(source)? as usize,
    };
    let signed = match read_u8(source)? {
        0 => false,
        1 => true,
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    let mut scope = [0u8; 8];

    source.read_exact(&mut scope)?;

    let verification = signed.then_some(scope);
    let mut cache_scope = [0u8; 8];

    source.read_exact(&mut cache_scope)?;

    let length = read_u32(source)? as usize;
    // Drop the prior working set before allocating the next body. Only small, direct
    // native documents can use it. A spooled frame holds a path, not the document.
    if crate::REUSE_ENABLED.get() == Some(&true) {
        let eligible = code[0] == Operation::Generate as u8 && !spooled && length < 8 * 1024;
        krilla::reuse::prepare(eligible.then_some(cache_scope));
    }
    // A low mapping threshold limits peak memory for medium requests but costs
    // small invoices too much CPU. The worker resets it after writing the reply.
    #[cfg(all(target_os = "linux", target_env = "gnu", target_feature = "crt-static"))]
    if trim_job(length, spooled) {
        // SAFETY: glibc serializes allocator configuration changes.
        #[allow(unsafe_code)]
        unsafe {
            libc::mallopt(libc::M_TOP_PAD, 0);
            libc::mallopt(libc::M_MMAP_THRESHOLD, 8 * 1024);
        }
    }
    // Keep the 64 KiB mapping threshold for large and spooled jobs.
    if length >= PARSE_AS_READ_BYTES {
        crate::return_large_blocks_when_freed();
    }
    // A large native document is parsed as it arrives: its text is never held next to its tree.
    let (body, request, spool) = if spooled {
        let body = read_length(source, length)?;
        let (&strip, path) = body.split_first().ok_or(io::ErrorKind::InvalidData)?;
        let path = std::str::from_utf8(path).map_err(|_| io::ErrorKind::InvalidData)?;
        if strip > 1 || path.is_empty() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let spool = Spooled { path: path.into(), strip_storage: strip == 1 };
        // A spooled request is a large one (see the switch below).
        crate::return_large_blocks_when_freed();
        (Vec::new(), None, Some(spool))
    } else if operation == Operation::Generate
        && !(mcp || page_count || batch_merge)
        && length >= PARSE_AS_READ_BYTES
    {
        (Vec::new(), Some(read_json(source, length)?), None)
    } else {
        (read_length(source, length)?, None, None)
    };
    let count = read_u32(source)? as usize;
    if count > crate::html::MAX_ATTACHMENTS
        || (count > 0 && !mcp && !matches!(operation, Operation::Html | Operation::Check))
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut images = BTreeMap::new();
    for _ in 0..count {
        let name = read_text(source)?;
        if images.insert(name, read_bytes(source)?).is_some() {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }

    let flags = read_u8(source)?;
    if flags & !(TRAILER_SIGNER | TRAILER_KEYS) != 0
        || (flags & TRAILER_KEYS != 0 && operation != Operation::Signing)
    {
        return Err(io::ErrorKind::InvalidData.into());
    }

    let signer = if flags & TRAILER_SIGNER != 0 {
        // Owned by the wrapper at once, so a frame cut short still wipes the key.
        let mut signer = FrameSigner(Signer {
            identity: Identity { key: read_key(source)?, certificates: Vec::new(), signer: 0 },
            location: String::new(),
            contact: String::new(),
        });
        let identity = &mut signer.0.identity;

        identity.signer = read_u32(source)? as usize;

        let count = read_u32(source)? as usize;

        identity.certificates = Vec::with_capacity(count);

        for _ in 0..count {
            identity.certificates.push(read_bytes(source)?);
        }

        signer.0.location = read_text(source)?;
        signer.0.contact = read_text(source)?;

        Some(signer)
    } else {
        None
    };

    let keys = if flags & TRAILER_KEYS != 0 {
        let length = read_u32(source)? as usize;
        if length > MAX_KEY_RING_BYTES {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // Sized before reading, so the secrets are read into the buffer that is wiped.
        let mut keys = Zeroizing::new(vec![0u8; length]);
        source.read_exact(&mut keys)?;
        Some(keys)
    } else {
        None
    };

    Ok(Some(Job {
        mcp,
        page_count,
        batch_merge,
        operation,
        limits,
        verification,
        cache_scope,
        body,
        request,
        spool,
        images,
        signer,
        keys,
    }))
}

/// Bodies of at least this many bytes are parsed while they are read (see [`Job::request`]).
const PARSE_AS_READ_BYTES: usize = 1 << 20;

/// Parses `length` bytes of JSON from the frame. Whatever the parser leaves unread, after an
/// error or before trailing bytes, is read and dropped, so the next field is found where it is.
fn read_json(source: &mut impl Read, length: usize) -> io::Result<Option<serde_json::Value>> {
    let mut body = Read::take(&mut *source, length as u64);
    let parsed = serde_json::from_reader(&mut body);

    if body.limit() > 0 {
        io::copy(&mut body, &mut io::sink())?;
    }
    if body.limit() > 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }

    match parsed {
        Ok(value) => Ok(Some(value)),
        // A stream cut short is a broken frame, not a document that is not JSON.
        Err(error) if error.is_io() => Err(io::ErrorKind::UnexpectedEof.into()),
        Err(_) => Ok(None),
    }
}

/// Writes one result frame as [`write_result`] does, for a PDF that is written straight to
/// `target`: its length is known first, and a spliced PDF's JPEGs leave a chunk at a time.
pub fn write_output(
    target: &mut impl Write,
    result: Result<pressjet_engine::Output, Error>,
    layout_error: bool,
) -> io::Result<()> {
    let status = if layout_error { STATUS_LAYOUT_ERROR } else { STATUS_DONE };
    match result {
        Ok(pressjet_engine::Output::Spliced(splice)) => {
            let output = pressjet_engine::Output::Spliced(splice);
            let length = u32::try_from(output.len()).map_err(|_| io::ErrorKind::InvalidData)?;
            let [a, b, c, d] = length.to_le_bytes();
            let mut buffered = io::BufWriter::with_capacity(1 << 16, &mut *target);

            buffered.write_all(&[status, a, b, c, d])?;
            output.write_to(&mut buffered)?;
            buffered.flush()?;
            drop(buffered);
            target.flush()
        }
        Ok(output) => write_frame(target, &output.into_bytes().map_err(Error::from_reason), status),
        Err(error) => write_result(target, &Err(error)),
    }
}

/// Writes one result frame: the status byte and the payload length, then the payload.
pub fn write_result(target: &mut impl Write, result: &Result<Vec<u8>, Error>) -> io::Result<()> {
    write_frame(target, result, STATUS_DONE)
}

fn write_frame(
    target: &mut impl Write,
    result: &Result<Vec<u8>, Error>,
    success: u8,
) -> io::Result<()> {
    let (status, payload) = match result {
        Ok(bytes) => (success, bytes.as_slice()),
        Err(error) => {
            let status = match error.kind {
                ErrorKind::Request => STATUS_REQUEST,
                ErrorKind::Document => STATUS_DOCUMENT,
                ErrorKind::Limit => STATUS_LIMIT,
            };
            (status, error.message.as_bytes())
        }
    };

    let [a, b, c, d] = (payload.len() as u32).to_le_bytes();
    let header = [status, a, b, c, d];

    write_parts(target, &mut [IoSlice::new(&header), IoSlice::new(payload)])?;
    target.flush()
}

/// Writes every part in order with as few `write_vectored` calls as the target accepts, so the
/// header and the payload leave in one write without being copied together first.
fn write_parts(target: &mut impl Write, mut parts: &mut [IoSlice<'_>]) -> io::Result<()> {
    IoSlice::advance_slices(&mut parts, 0);

    while !parts.is_empty() {
        match target.write_vectored(parts) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(written) => IoSlice::advance_slices(&mut parts, written),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(verification: Option<[u8; 8]>, cache_scope: [u8; 8]) -> Job {
        let limits = Limits::default();
        let mut frame =
            encode_job_header(Operation::Generate, &limits, verification, cache_scope, 2, false);

        frame.extend_from_slice(b"{}");
        frame.extend_from_slice(&0u32.to_le_bytes());
        frame.extend_from_slice(&encode_job_trailer(None, None));

        read_job(&mut frame.as_slice()).expect("a frame").expect("a job")
    }

    #[test]
    fn a_page_count_frame_is_flagged_and_not_an_mcp_job() {
        let mut frame = encode_page_count_header(&Limits::default(), 4);
        frame.extend_from_slice(b"%PDF");
        frame.extend_from_slice(&0u32.to_le_bytes());
        frame.extend_from_slice(&encode_job_trailer(None, None));
        let job = read_job(&mut frame.as_slice()).expect("a frame").expect("a job");
        assert!(job.page_count && !job.mcp);
        assert_eq!((job.operation, job.body.as_slice()), (Operation::Generate, &b"%PDF"[..]));

        assert!(!round_trip(None, [0; 8]).page_count);
        frame[0] |= MCP_FLAG;
        assert!(read_job(&mut frame.as_slice()).is_err(), "never both");
    }

    #[test]
    fn a_batch_merge_frame_carries_titles_and_pdfs_and_is_no_other_kind_of_job() {
        let parts = vec![("Record 1".to_owned(), b"%PDF-a".to_vec()), ("é".to_owned(), Vec::new())];
        let body = encode_merge_body(&parts);
        let mut frame = encode_merge_header(&Limits::default(), body.len());
        frame.extend_from_slice(&body);
        frame.extend_from_slice(&0u32.to_le_bytes());
        frame.extend_from_slice(&encode_job_trailer(None, None));
        let job = read_job(&mut frame.as_slice()).expect("a frame").expect("a job");
        assert!(job.batch_merge && !job.page_count && !job.mcp);
        assert_eq!(job.operation, Operation::Merge);
        let decoded = decode_merge_body(&job.body).expect("a merge body");
        assert_eq!(
            decoded.iter().map(|(title, pdf)| (title.as_str(), *pdf)).collect::<Vec<_>>(),
            [("Record 1", &b"%PDF-a"[..]), ("é", &b""[..])]
        );

        assert!(decode_merge_body(&body[..body.len() - 1]).is_none(), "a cut body");
        assert!(decode_merge_body(&[body.as_slice(), b"x"].concat()).is_none(), "trailing bytes");
        frame[0] |= PAGE_COUNT_FLAG;
        assert!(read_job(&mut frame.as_slice()).is_err(), "never two kinds");
        frame[0] = Operation::Generate as u8 | MERGE_FLAG;
        assert!(read_job(&mut frame.as_slice()).is_err(), "only merging");
    }

    #[test]
    fn a_job_frame_carries_its_verification_scope() {
        assert_eq!(round_trip(Some(*b"tenant-a"), *b"tenant-a").verification, Some(*b"tenant-a"));
        assert_eq!(round_trip(None, *b"tenant-a").verification, None);
        assert_eq!(round_trip(None, *b"tenant-a").body, b"{}");
    }

    #[test]
    fn a_job_frame_carries_its_cache_scope_apart_from_the_verification_scope() {
        let signing = round_trip(Some(*b"verifier"), *b"cache-aa");
        assert_eq!((signing.verification, signing.cache_scope), (Some(*b"verifier"), *b"cache-aa"));

        let unsigned = round_trip(None, *b"cache-bb");
        assert_eq!((unsigned.verification, unsigned.cache_scope), (None, *b"cache-bb"));
        assert_eq!(unsigned.body, b"{}");
    }

    fn frame(operation: Operation, keys: Option<&[u8]>) -> Vec<u8> {
        let mut frame = encode_job_header(operation, &Limits::default(), None, [0; 8], 2, false);
        frame.extend_from_slice(b"{}");
        frame.extend_from_slice(&0u32.to_le_bytes());
        frame.extend_from_slice(&encode_job_trailer(None, keys));
        frame
    }

    #[test]
    fn a_key_ring_travels_with_signing_jobs_only() {
        // A job without a key ring keeps the original one-byte trailer.
        assert_eq!(*encode_job_trailer(None, None), [0]);

        let ring = br#"{"current":"a","keys":{}}"#;
        let job = read_job(&mut frame(Operation::Signing, Some(ring)).as_slice()).unwrap().unwrap();
        assert_eq!(job.keys.as_deref().map(Vec::as_slice), Some(&ring[..]));
        assert!(job.signer.is_none());

        let job = read_job(&mut frame(Operation::Generate, None).as_slice()).unwrap().unwrap();
        assert!(job.keys.is_none());

        assert!(read_job(&mut frame(Operation::Generate, Some(ring)).as_slice()).is_err());

        let largest = vec![b' '; MAX_KEY_RING_BYTES];
        let job = read_job(&mut frame(Operation::Signing, Some(&largest)).as_slice()).unwrap();
        assert_eq!(job.unwrap().keys.map(|keys| keys.len()), Some(MAX_KEY_RING_BYTES));
        let larger = vec![b' '; MAX_KEY_RING_BYTES + 1];
        assert!(read_job(&mut frame(Operation::Signing, Some(&larger)).as_slice()).is_err());
    }
}
