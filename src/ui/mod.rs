//! The terminal menu. `menu` is pure over a [`Terminal`] so the key logic is
//! tested with scripted keys; `tty` is the one adapter that touches a real
//! terminal. See docs/design.md § Menu.

pub mod menu;
pub mod tty;

pub use menu::{
    Key, Outcome, Style, Terminal, body, display, explain, menu, note, pasteable, prose, render,
};
pub use tty::Tty;
