//! 脑体总线接入适配层（Connectors · RFC 24 / v1.4 B1）

pub mod native;
pub mod native_render;

pub use native::NativeHookConnector;
pub use native_render::render_outgoing_response;
