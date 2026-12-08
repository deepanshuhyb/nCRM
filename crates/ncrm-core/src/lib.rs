//! Core domain and database layer for ncrm.
//!
//! Everything that touches a studio's data goes through [`db::TenantTx`], a
//! transaction that is locked to one organization by Postgres row-level
//! security. See `docs/TENANCY.md`.

pub mod access;
pub mod attendance;
pub mod audit;
pub mod auth;
pub mod batches;
pub mod billing;
pub mod bot;
pub mod branches;
pub mod breaks;
pub mod credits;
pub mod crypto;
pub mod db;
pub mod demo_seed;
pub mod email;
pub mod enrollments;
pub mod error;
pub mod events;
pub mod fees;
pub mod google_auth;
pub mod import;
pub mod instagram;
pub mod integrations;
pub mod jobs;
pub mod leads;
pub mod leads_import;
pub mod messaging;
pub mod orgs;
pub mod phone;
pub mod plans;
pub mod reports;
pub mod rooms;
pub mod staff;
pub mod students;
pub mod telephony;
pub mod validate;
pub mod whatsapp;

pub use error::{Error, Result};
