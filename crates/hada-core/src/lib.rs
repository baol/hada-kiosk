//! Core library for `hada`: Lovelace dashboard model, Home Assistant websocket
//! client, entity state store, per-domain display/control rules and action mapping.
//!
//! This crate has no UI dependency so that everything in it can be unit tested.

pub mod actions;
pub mod area;
pub mod artwork;
pub mod chart;
pub mod clock;
pub mod color;
pub mod dashboard_cache;
pub mod domain;
pub mod favorites;
pub mod forecast_tile;
pub mod ha;
pub mod history;
pub mod icons;
pub mod lovelace;
pub mod map;
pub mod markdown;
pub mod media;
pub mod model;
pub mod normalise;
pub mod state;
pub mod state_color;
pub mod timefmt;
pub mod translations;
pub mod visibility;
pub mod wall;
pub mod wall_search;
pub mod weather;

pub use actions::{Action, EntityAction, ServiceCall};
pub use model::Dashboard;
pub use state::{EntityState, StateStore};
