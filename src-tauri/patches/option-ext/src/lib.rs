// SPDX-License-Identifier: GPL-3.0-or-later
//! `option-ext` 0.2 ile API uyumlu, OxiDeck'e ait yerine geçen crate.
//!
//! Tauri → dirs → dirs-sys zinciri crates.io'daki MPL-2.0 `option-ext`'i
//! çalışma anına getiriyordu. OxiDeck'in sevk edilen ikilisinde copyleft
//! üçüncü taraf kodu olmasın diye `src-tauri/Cargo.toml` içindeki
//! `[patch.crates-io]` bu crate'i koyar.
//!
//! Temiz oda: özgün crate'in kaynağına bakılmamıştır. Yalnızca ağaçtaki
//! tek kullanıcının (dirs-sys 0.5, MIT/Apache-2.0) çağırdığı yöntem,
//! `Option<T>` üzerinde `contains`, çağrı yerinden çıkarılarak yazılmıştır.
//! Yeni bir kullanıcı başka bir yöntem isterse derleme hata verir; o zaman
//! burada eklenir.
#![no_std]
#![forbid(unsafe_code)]

/// `Option` için ek yöntemler.
pub trait OptionExt<T> {
    /// Değer varsa ve `x`'e eşitse `true`.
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
        // dirs-sys'teki biçim: Option<&str> içinde &str aranır.
        let key = "DESKTOP";
        assert!(Some("DESKTOP").contains(&key));
    }
}
