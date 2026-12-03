//! Whose renders may share the process-wide caches of request fonts and decoded images.

use std::cell::Cell;

/// The scope of renders outside [`with_cache_scope`]: the command line, the SDK, WebAssembly and
/// other single-caller embedders, which share every cached entry with themselves.
const DEFAULT_SCOPE: [u8; 8] = [0; 8];

thread_local! {
    static SCOPE: Cell<[u8; 8]> = const { Cell::new(DEFAULT_SCOPE) };
}

/// Runs `render` with the process-wide caches (request fonts, decoded images) scoped to `scope`.
///
/// This is the boundary that keeps cached data from one caller from being observable by another:
/// an entry cached inside one scope is never found from another, so neither its contents nor
/// whether it was cached (and so how fast a render runs) depend on what other callers rendered.
/// A process that renders for several callers, such as a server worker, passes a value that
/// identifies the caller, for example the first 8 bytes of a digest of its credential. Renders
/// outside this call share one fixed scope.
pub fn with_cache_scope<R>(scope: [u8; 8], render: impl FnOnce() -> R) -> R {
    struct Restore([u8; 8]);

    impl Drop for Restore {
        fn drop(&mut self) {
            SCOPE.with(|current| current.set(self.0));
        }
    }

    let _restore = Restore(SCOPE.with(|current| current.replace(scope)));

    render()
}

/// The scope of the render running on this thread.
pub(crate) fn current() -> [u8; 8] {
    SCOPE.with(Cell::get)
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_SCOPE, current, with_cache_scope};

    #[test]
    fn a_scope_applies_inside_the_call_only() {
        assert_eq!(current(), DEFAULT_SCOPE);
        with_cache_scope(*b"tenant-a", || {
            assert_eq!(current(), *b"tenant-a");
            with_cache_scope(*b"tenant-b", || assert_eq!(current(), *b"tenant-b"));
            assert_eq!(current(), *b"tenant-a");
        });
        assert_eq!(current(), DEFAULT_SCOPE);
    }
}
