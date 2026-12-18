//! The language of the app. Every text a person reads is written in both, side by side: `tr!` for a fixed one,
//! `t!` for one with values. The log is in English.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static PT: AtomicBool = AtomicBool::new(false);

/// "en", "pt", or "auto": the one of Windows, where English stands for any other.
pub fn set(choice: &str) {
    let windows = || unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3ff == 0x16; // LANG_PORTUGUESE
    PT.store(choice == "pt" || (choice != "en" && windows()), Relaxed);
}

pub fn pt() -> bool {
    PT.load(Relaxed)
}

macro_rules! tr {
    ($en:literal, $pt:literal) => { if $crate::lang::pt() { $pt } else { $en } };
}

macro_rules! t {
    ($en:literal, $pt:literal $(, $v:expr)* $(,)?) => { if $crate::lang::pt() { format!($pt $(, $v)*) } else { format!($en $(, $v)*) } };
}
