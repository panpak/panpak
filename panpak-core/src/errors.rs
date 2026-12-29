// SPDX-License-Identifier: MIT OR Apache-2.0
//! Stable error codes (`PANPAK-Exxxx`), documented in docs/ERRORS.md.
//!
//! Groups: E0 format and index, E1 signature and trust, E2 store and
//! materialization, E3 sandbox and permissions, E4 updates and network,
//! E5 CLI usage and options, E6 builds from source. `Exxx0` of each group is the generic code used
//! when an error carries no specific one.
use std::fmt;

macro_rules! codes {
    ($($name:ident = $s:literal,)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum ErrorCode { $($name,)* }
        impl ErrorCode {
            /// Every code, in documentation order.
            pub const ALL: &'static [ErrorCode] = &[$(ErrorCode::$name,)*];
            pub const fn as_str(self) -> &'static str {
                match self { $(ErrorCode::$name => $s,)* }
            }
        }
    };
}

codes! {
    E0000 = "PANPAK-E0000",
    E0001 = "PANPAK-E0001",
    E0002 = "PANPAK-E0002",
    E0003 = "PANPAK-E0003",
    E0004 = "PANPAK-E0004",
    E0005 = "PANPAK-E0005",
    E0006 = "PANPAK-E0006",
    E0007 = "PANPAK-E0007",
    E0008 = "PANPAK-E0008",
    E0009 = "PANPAK-E0009",
    E0010 = "PANPAK-E0010",
    E0011 = "PANPAK-E0011",
    E0012 = "PANPAK-E0012",
    E0013 = "PANPAK-E0013",
    E1000 = "PANPAK-E1000",
    E1001 = "PANPAK-E1001",
    E1002 = "PANPAK-E1002",
    E1003 = "PANPAK-E1003",
    E1004 = "PANPAK-E1004",
    E1005 = "PANPAK-E1005",
    E1006 = "PANPAK-E1006",
    E2000 = "PANPAK-E2000",
    E2001 = "PANPAK-E2001",
    E2002 = "PANPAK-E2002",
    E2003 = "PANPAK-E2003",
    E2004 = "PANPAK-E2004",
    E2005 = "PANPAK-E2005",
    E2006 = "PANPAK-E2006",
    E2007 = "PANPAK-E2007",
    E2008 = "PANPAK-E2008",
    E2009 = "PANPAK-E2009",
    E2010 = "PANPAK-E2010",
    E2011 = "PANPAK-E2011",
    E2012 = "PANPAK-E2012",
    E2013 = "PANPAK-E2013",
    E3000 = "PANPAK-E3000",
    E3001 = "PANPAK-E3001",
    E3002 = "PANPAK-E3002",
    E3003 = "PANPAK-E3003",
    E3004 = "PANPAK-E3004",
    E4000 = "PANPAK-E4000",
    E4001 = "PANPAK-E4001",
    E4002 = "PANPAK-E4002",
    E4003 = "PANPAK-E4003",
    E4004 = "PANPAK-E4004",
    E4005 = "PANPAK-E4005",
    E4006 = "PANPAK-E4006",
    E5000 = "PANPAK-E5000",
    E5001 = "PANPAK-E5001",
    E5002 = "PANPAK-E5002",
    E5003 = "PANPAK-E5003",
    E5004 = "PANPAK-E5004",
    E5010 = "PANPAK-E5010",
    E5011 = "PANPAK-E5011",
    E5012 = "PANPAK-E5012",
    E6000 = "PANPAK-E6000",
    E6005 = "PANPAK-E6005",
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// An error with a stable code; travels inside `anyhow::Error`.
/// Its `Display` is the message only: the code is added when printing.
#[derive(Debug)]
pub struct PanpakError {
    pub code: ErrorCode,
    msg: String,
    /// The trouble is in what this computer keeps, not in a package that came (`of_this_computer`).
    here: bool,
    /// The message is one of `messages`, in the language of the person (`told`).
    told: bool,
}

impl fmt::Display for PanpakError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.msg)
    }
}

impl std::error::Error for PanpakError {}

pub fn coded(code: ErrorCode, msg: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(PanpakError {
        code,
        msg: msg.into(),
        here: false,
        told: false,
    })
}

/// An error whose message is a sentence for the person, already in their language: a front end shows it as it is.
pub fn told(code: ErrorCode, msg: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(PanpakError {
        code,
        msg: msg.into(),
        here: false,
        told: true,
    })
}

fn typed(e: &anyhow::Error) -> Option<&PanpakError> {
    e.chain().find_map(|c| c.downcast_ref::<PanpakError>())
}

/// The sentence of an error made with [`told`].
pub fn for_person(e: &anyhow::Error) -> Option<&str> {
    typed(e).filter(|p| p.told).map(|p| p.msg.as_str())
}

/// The record of the author's key that this computer keeps is damaged or missing: no package can be checked against it.
pub fn key_record_lost(e: &anyhow::Error) -> bool {
    typed(e).is_some_and(|p| p.here && p.code == ErrorCode::E1004)
}

/// The same error, marked as a trouble of what this computer keeps (the record of a key, the files of the installed version): it has the code of a package that is
/// refused, but no package was refused. One without a code, or that asks for a newer panpak, stays as it is.
pub fn of_this_computer(e: anyhow::Error) -> anyhow::Error {
    match typed(&e).map(|p| p.code) {
        Some(code) if crate::needs_newer(&e).is_none() => anyhow::Error::new(PanpakError {
            code,
            msg: crate::err_text(&e),
            here: true,
            told: false,
        }),
        _ => e,
    }
}

/// Why the package of an update was refused, in one of two words: `trust` (it is not of the author of the app) or `version` (it does not continue the installed one).
/// `None` for every other error, and for a trouble of this computer.
pub fn refusal(e: &anyhow::Error) -> Option<&'static str> {
    let p = typed(e)?;
    refusal_of(p.code.as_str()).filter(|_| !p.here)
}

/// [`refusal`] for the text of a code.
pub fn refusal_of(code: &str) -> Option<&'static str> {
    match code {
        "PANPAK-E1001" | "PANPAK-E1004" | "PANPAK-E1005" => Some("trust"),
        "PANPAK-E4004" | "PANPAK-E4006" => Some("version"),
        _ => None,
    }
}

#[cfg(test)]
#[test]
fn a_trouble_of_this_computer_is_no_refusal() {
    let e = || coded(ErrorCode::E1004, "the record is damaged");
    assert_eq!(refusal(&e()), Some("trust"));
    let here = of_this_computer(e().context("update"));
    assert_eq!(refusal(&here), None);
    assert!(key_record_lost(&here) && !key_record_lost(&e()));
    assert_eq!(for_person(&here), None);
    assert_eq!(
        for_person(&told(ErrorCode::E2002, "x").context("y")),
        Some("x")
    );
    assert_eq!(code_of(&here, ErrorCode::E2000), ErrorCode::E1004);
    assert_eq!(crate::err_text(&here), "update: the record is damaged");
    assert_eq!(refusal(&coded(ErrorCode::E1006, "x")), None);
}

/// `bail!` with a code: `bail_code!(ErrorCode::E1001, "...", args)`.
#[macro_export]
macro_rules! bail_code {
    ($code:expr, $($arg:tt)+) => {
        return Err($crate::coded($code, format!($($arg)+)))
    };
}

/// `ensure!` with a code.
#[macro_export]
macro_rules! ensure_code {
    ($cond:expr, $code:expr, $($arg:tt)+) => {
        if !$cond {
            return Err($crate::coded($code, format!($($arg)+)));
        }
    };
}

/// The code of the first typed error in the chain, else `generic`.
pub fn code_of(e: &anyhow::Error, generic: ErrorCode) -> ErrorCode {
    typed(e).map_or(generic, |p| p.code)
}

/// "PANPAK-Exxxx: message chain", as printed by every binary.
pub fn render(e: &anyhow::Error, generic: ErrorCode) -> String {
    format!("{}: {}", code_of(e, generic), crate::err_text(e))
}
