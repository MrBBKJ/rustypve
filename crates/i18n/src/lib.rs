//! Język komunikatów: polski (domyślny) albo angielski, jeden na cały program.

use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn set_english(on: bool) {
    ENGLISH.store(on, Ordering::Relaxed);
}

pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

/// `tr!("Po polsku {x}", "In English {x}")`, argumenty jak w `format!`. Zwraca `String`.
#[macro_export]
macro_rules! tr {
    ($pl:literal, $en:literal $(, $($arg:tt)*)?) => {
        if $crate::english() {
            format!($en $(, $($arg)*)?)
        } else {
            format!($pl $(, $($arg)*)?)
        }
    };
}

/// Jak [`tr!`] bez argumentów, dla miejsc wymagających `&'static str`.
pub fn pick(pl: &'static str, en: &'static str) -> &'static str {
    if english() { en } else { pl }
}
