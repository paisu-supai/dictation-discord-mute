pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub mod auth;
pub mod config;
pub mod discord_rpc;
pub mod i18n;
pub mod keybind;
pub mod logging;
pub mod pipe;
pub mod settings_model;
pub mod soniox;
pub mod state;
pub mod wincred;

#[cfg(test)]
#[path = "../tests/support/pipe.rs"]
mod pipe_tests;
pub mod wasapi;
