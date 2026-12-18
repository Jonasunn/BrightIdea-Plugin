//! BrightIdea speaks ReelNotes' language: Icelandic or English, whichever ReelNotes uses (read
//! from ReelNotes every frame, so a change in ReelNotes' Help menu shows at once).
//!
//! `t("íslenska", "English")` picks a text, `tf!("… {x} …", "… {x} …")` the same with formatting
//! (like ReelNotes' own i18n.rs).

use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

/// Set from ReelNotes' language (tab.rs, every call from ReelNotes).
pub fn set_english(on: bool) {
    ENGLISH.store(on, Ordering::Relaxed);
}

pub fn en() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

/// The text in the current language.
pub fn t(is: &'static str, en_text: &'static str) -> &'static str {
    if en() {
        en_text
    } else {
        is
    }
}

/// A weekday's short name (the schedule keeps them in Icelandic: Mán, Þri …).
pub fn day(is: &'static str) -> &'static str {
    if !en() {
        return is;
    }
    match is {
        "Mán" => "Mon",
        "Þri" => "Tue",
        "Mið" => "Wed",
        "Fim" => "Thu",
        "Fös" => "Fri",
        "Lau" => "Sat",
        other => other,
    }
}

/// Formatted text in the current language: `tf!("{n} skjáir", "{n} screens")`.
#[macro_export]
macro_rules! tf {
    ($is:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::en() {
            format!($en $(, $arg)*)
        } else {
            format!($is $(, $arg)*)
        }
    };
}
