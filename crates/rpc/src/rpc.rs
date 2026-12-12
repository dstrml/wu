#[cfg(feature = "auth")]
pub mod auth;
#[cfg(any(test, feature = "websocket"))]
mod conn;
#[cfg(any(test, feature = "websocket"))]
mod message_stream;
mod peer;

#[cfg(any(test, feature = "websocket"))]
pub use conn::Connection;
pub use peer::*;
pub use proto;
pub use proto::{Receipt, TypedEnvelope, error::*};
mod macros;

#[cfg(feature = "gpui")]
mod proto_client;
#[cfg(feature = "gpui")]
pub use proto_client::*;

pub const PROTOCOL_VERSION: u32 = 68;
