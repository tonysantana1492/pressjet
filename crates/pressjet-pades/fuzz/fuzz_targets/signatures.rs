//! Reading and validating arbitrary PDFs must never panic, whatever their signatures claim.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pressjet_pades::{TrustStore, ValidationPolicy, validate};

fuzz_target!(|data: &[u8]| {
    let _ = pressjet_pades::pdf::inspect::signatures(data);
    let _ = validate(data, &ValidationPolicy::new(TrustStore::default()), None);
});
