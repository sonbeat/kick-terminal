pub mod ssh;
pub mod vault;

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static LANG: AtomicUsize = AtomicUsize::new(0);

pub fn tr(vi: &'static str, en: &'static str) -> &'static str {
    if is_en() { en } else { vi }
}

pub fn is_en() -> bool {
    LANG.load(Relaxed) == 1
}

pub fn lang() -> usize {
    LANG.load(Relaxed)
}

pub fn set_lang(i: usize) {
    LANG.store(i.min(1), Relaxed);
}
