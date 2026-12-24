//! The Discord protocol layer of RustCord: typed models, a rate-limit aware REST
//! client and a resumable gateway connection.

pub mod commerce;
pub mod fingerprint;
pub mod gateway;
pub mod guard;
pub mod http;
pub mod model;
pub mod ratelimit;
pub mod reqlog;
pub mod settings_proto;
pub mod shape;
pub mod spotify;

pub use http::Http;
pub use model::*;
