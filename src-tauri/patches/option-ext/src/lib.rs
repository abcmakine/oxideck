// SPDX-License-Identifier: GPL-3.0-or-later
//! OxiDeck's own replacement crate, API compatible with `option-ext` 0.2.
//!
//! The chain Tauri -> dirs -> dirs-sys pulled the MPL-2.0 `option-ext` from
//! crates.io into the build. So that the shipped OxiDeck binary holds no
//! third-party copyleft code, `[patch.crates-io]` in `src-tauri/Cargo.toml`
//! puts this crate in its place.
//!
//! Clean room: the original crate's source was not looked at. Only the
//! method the one user in the tree (dirs-sys 0.5, MIT/Apache-2.0) calls,
//! `contains` on `Option<T>`, was written, from the call site. If a new
//! user needs another method the build fails; it is then added here.
#![no_std]
#![forbid(unsafe_code)]

/// Extra methods for `Option`.
pub trait OptionExt<T> {
    /// `true` when there is a value and it equals `x`.
    fn contains<U>(&self, x: &U) -> bool
    where
        U: PartialEq<T>;
}

impl<T> OptionExt<T> for Option<T> {
    fn contains<U>(&self, x: &U) -> bool
    where
        U: PartialEq<T>,
    {
        match self {
            Some(v) => x == v,
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::OptionExt;

    #[test]
    fn contains() {
        assert!(Some(3).contains(&3));
        assert!(!Some(3).contains(&4));
        assert!(!None::<i32>.contains(&3));
        // The form in dirs-sys: a &str looked up in an Option<&str>.
        let key = "DESKTOP";
        assert!(Some("DESKTOP").contains(&key));
    }
}
