//! The two languages Perron speaks. Each text stands in the code in both, side by side.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// Russian on a Russian system, English on any other.
    #[default]
    System,
    En,
    Ru,
}

static IS_RUSSIAN: AtomicBool = AtomicBool::new(false);

pub fn apply(language: Language) {
    let is_russian = match language {
        Language::System => sys_locale::get_locale().is_some_and(|name| name.to_lowercase().starts_with("ru")),
        Language::En => false,
        Language::Ru => true,
    };
    IS_RUSSIAN.store(is_russian, Ordering::Relaxed);
}

pub fn is_russian() -> bool {
    IS_RUSSIAN.load(Ordering::Relaxed)
}

/// The text in the current language.
pub fn tr(en: &'static str, ru: &'static str) -> &'static str {
    if is_russian() { ru } else { en }
}

/// [`tr`] for texts with values in them: `t!("Opened {name}", "Открыт {name}")`.
#[macro_export]
macro_rules! t {
    ($en:literal, $ru:literal) => {
        if $crate::lang::is_russian() { format!($ru) } else { format!($en) }
    };
}
