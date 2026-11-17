//! Assertion helpers shared by the unit and integration test suites.
//!
//! Tests signal failure by panicking, and the crate lints deny `unwrap`,
//! `expect` and `panic!` in production code. Centralizing the test-side
//! unwrap here keeps those lints enforced everywhere else while the suites
//! keep one spelling for "this must be present": [`Must::must`],
//! [`Must::must_msg`], [`MustErr::must_err`] and [`fail`].

mod helpers;
mod server;

pub use helpers::*;
pub use server::Server;

use std::fmt::{Debug, Display};

/// Unwrap an `Option` or `Result`, panicking with a test-appropriate message.
pub trait Must<T> {
    /// The value, panicking when absent.
    #[track_caller]
    fn must(self) -> T;

    /// The value, panicking with `message` and the error when absent.
    #[track_caller]
    fn must_msg(self, message: &str) -> T;
}

impl<T, E: Debug> Must<T> for Result<T, E> {
    #[track_caller]
    fn must(self) -> T {
        match self {
            Ok(value) => value,
            Err(error) => fail(format!("unexpected error: {error:?}")),
        }
    }

    #[track_caller]
    fn must_msg(self, message: &str) -> T {
        match self {
            Ok(value) => value,
            Err(error) => fail(format!("{message}: {error:?}")),
        }
    }
}

impl<T> Must<T> for Option<T> {
    #[track_caller]
    fn must(self) -> T {
        match self {
            Some(value) => value,
            None => fail("unexpected None"),
        }
    }

    #[track_caller]
    fn must_msg(self, message: &str) -> T {
        match self {
            Some(value) => value,
            None => fail(message),
        }
    }
}

/// Unwrap the error of a `Result`, panicking with a test-appropriate message.
pub trait MustErr<E> {
    /// The error, panicking when the result is `Ok`.
    #[track_caller]
    fn must_err(self) -> E;

    /// The error, panicking with `message` and the value when the result is
    /// `Ok`.
    #[track_caller]
    fn must_err_msg(self, message: &str) -> E;
}

impl<T: Debug, E> MustErr<E> for Result<T, E> {
    #[track_caller]
    fn must_err(self) -> E {
        match self {
            Ok(value) => fail(format!("unexpected Ok: {value:?}")),
            Err(error) => error,
        }
    }

    #[track_caller]
    fn must_err_msg(self, message: &str) -> E {
        match self {
            Ok(value) => fail(format!("{message}: unexpected Ok: {value:?}")),
            Err(error) => error,
        }
    }
}

/// Fail the test with `message`.
///
/// The crate is linted with the same panic policy as the product, so the
/// failure is raised by unwinding with a payload after printing the message;
/// the test harness still reports a panic and the suite still fails.
#[track_caller]
pub fn fail(message: impl Display) -> ! {
    let message = message.to_string();
    let location = std::panic::Location::caller();
    eprintln!("test assertion failed at {location}: {message}");
    // Failure is rare and tests are the only caller, so capture the
    // backtrace unconditionally: diagnostics must not depend on
    // RUST_BACKTRACE being set in the environment.
    eprintln!("{}", std::backtrace::Backtrace::force_capture());
    std::panic::resume_unwind(Box::new(message))
}
