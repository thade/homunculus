//! The terminal menu. `menu` is pure over a [`Terminal`] so the key logic is
//! tested with scripted keys; `tty` is the one adapter that touches a real
//! terminal. See docs/design.md § Menu.

pub mod menu;
pub mod tty;

pub use menu::{
    Key, Outcome, Remedy, Style, Terminal, Thinking, badge, body, explain, menu, note, pasteable,
    prompt, prose, remedy, render, say,
};
pub use tty::{Tty, nudge};
