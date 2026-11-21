//! Cell restore and update: identity-preserving edits.
//!
//! `restore::cell` puts one deleted-array entry back and discloses the identity
//! the target could store; `restore::update` changes type, metadata, outputs
//! and the marimo name, with one batch-wide fixup and its shift-adjusted
//! disclosures.

mod cell;
mod update;
