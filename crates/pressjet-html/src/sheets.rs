//! Parsed selectors borrow their rewritten source. Keep both alive together,
//! confined to the worker thread and the credential that supplied the CSS.
use sha2::{Digest, Sha256};
use simplecss::StyleSheet;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
};

self_cell::self_cell! {
    struct Parsed {
        owner: String,
        #[covariant]
        dependent: StyleSheet,
    }
}

struct Entry {
    digest: [u8; 32],
    parsed: Rc<Parsed>,
    weight: usize,
}

thread_local! {
    static SCOPE:Cell<Option<[u8;8]>>=const { Cell::new(None) };
    static CACHE:RefCell<VecDeque<Entry>>=const { RefCell::new(VecDeque::new()) };
}

/// Enable bounded reuse of parsed author rules on this thread during a render.
pub fn with_stylesheet_cache<R>(scope: [u8; 8], render: impl FnOnce() -> R) -> R {
    struct Restore(Option<[u8; 8]>);
    impl Drop for Restore {
        fn drop(&mut self) {
            SCOPE.set(self.0);
        }
    }
    let _guard = Restore(SCOPE.replace(Some(scope)));
    render()
}

pub(crate) fn apply(text: &str, use_sheet: impl FnOnce(&StyleSheet<'_>)) {
    let Some(scope) = SCOPE.get().filter(|_| (256..=512 * 1024).contains(&text.len())) else {
        return use_sheet(&crate::css::author_stylesheet(text));
    };
    let digest: [u8; 32] = Sha256::new().chain_update(scope).chain_update(text).finalize().into();
    let parsed = CACHE.with_borrow_mut(|entries| {
        if let Some(i) = entries.iter().position(|entry| entry.digest == digest) {
            let entry = entries.remove(i).unwrap();
            let parsed = entry.parsed.clone();
            entries.push_back(entry);
            return parsed;
        }
        let parsed = Rc::new(Parsed::new(text.to_owned(), |s| crate::css::author_stylesheet(s)));
        let weight = text.len() * 3
            + parsed
                .borrow_dependent()
                .rules
                .iter()
                .map(|rule| {
                    256 + rule.declarations.capacity() * size_of::<simplecss::Declaration>()
                })
                .sum::<usize>();
        const LIMIT: usize = 2 * 1024 * 1024;
        if weight <= LIMIT {
            let mut total = weight + entries.iter().map(|entry| entry.weight).sum::<usize>();
            while total > LIMIT || entries.len() >= 16 {
                total -= entries.pop_front().unwrap().weight;
            }
            entries.push_back(Entry { digest, weight, parsed: parsed.clone() });
        }
        parsed
    });
    use_sheet(parsed.borrow_dependent())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identical_sheets_share_rules_only_in_scope() {
        let css = "p{color:red}".repeat(32);
        for (scope, count) in [(1, 1), (1, 1), (2, 2)] {
            with_stylesheet_cache([scope; 8], || {
                apply(&css, |sheet| assert_eq!(sheet.rules.len(), 32))
            });
            CACHE.with_borrow(|entries| assert_eq!(entries.len(), count));
            assert!(SCOPE.get().is_none());
        }
    }
}
