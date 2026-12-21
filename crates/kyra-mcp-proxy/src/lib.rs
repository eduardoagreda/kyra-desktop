//! A generic MCP proxy: one MCP endpoint in front of many local and remote
//! MCP servers, with a gate that decides which tools a client may see.

pub mod catalog;
pub mod gate;
pub mod host;
mod local;
pub mod proxy;
pub mod settings;
