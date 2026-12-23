//! A generic MCP proxy: one MCP endpoint in front of many local and remote
//! MCP servers, with a gate that decides which tools a client may see.

mod atomic;
pub mod catalog;
pub mod gate;
pub mod host;
mod kind;
mod local;
pub mod preview;
pub mod proxy;
mod remote;
pub mod settings;
mod upstream;
