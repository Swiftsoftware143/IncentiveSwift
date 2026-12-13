//! Database connection and query helpers.
#![allow(dead_code)]

pub mod accounts;
pub mod campaigns;
pub mod contacts;
pub mod delivery_log;
pub mod domains;
pub mod engine;
pub mod entries;
pub mod loyalty;
pub mod plans;
pub mod questions_answers;
pub mod raffles;
pub mod viral;

pub mod migrations;

pub mod scope;
pub use scope::{service_scope, spawn_service};
