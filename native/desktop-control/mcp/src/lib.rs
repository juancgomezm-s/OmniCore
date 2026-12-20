//! Windows automation core, shared by the CLI and MCP adapters.

mod batch;
pub mod branding;
pub mod compatibility;
pub mod errors;
mod input_lock;
mod media;
mod menu;
mod observation;
mod ocr;
pub mod session;
mod shared_adapter;
mod task_switcher;
pub mod desktop {
    pub use crate::shared_adapter::Desktop;
}
pub mod indicator;

pub mod integration;
pub mod protocol;
