//! `WGPU_BACKEND` as the process found it: said in the log, and on
//! Wayland a value that leaves the window GL alone set aside.
//!
//! On Wayland, with GL alone asked for, Slint's select passes and the
//! window's surface then fails, with nothing in our log to say why. So
//! there, and only there, such a value is set aside. On X11, Windows,
//! and macOS it is kept: Slint honors an explicit GL choice, and it may
//! be someone's working, deliberate setting.
//!
//! The variable is read by Slint's select, by our own instances
//! (`greycard_gpu`), by the models' WebGPU probe, by the GPU marker,
//! and by the software start; taking it off the environment is the one
//! way that reaches them all, so each goes on as if it had never been
//! set. The programs we start (Edit in's apps, the file chooser's
//! helpers) then no longer inherit it either. That is harmless: the
//! value set aside is one that fails a wgpu window on this session, and
//! any other program reading it finds what it finds with the variable
//! unset, its own default.

use greycard_gpu::wgpu;

/// The variable wgpu, and so Slint, reads for the backends to load.
const WGPU_BACKEND: &str = "WGPU_BACKEND";

/// The variable's value at the start, and whether it was set aside.
pub(crate) struct Found {
    value: Option<String>,
    set_aside: bool,
}

/// Whether, read as wgpu reads it (`Backends::from_comma_list`, which
/// drops names it does not know), `value` leaves the window GL and
/// nothing it can draw with on Linux: Slint's own `mask_backends` with
/// `default_backends_to_avoid` there (GL, Metal, and DX12) leaves none
/// but GL. `gl,foo` and `gl,dx12` so mean GL alone. A value naming
/// nothing wgpu knows (`foo`, or empty) yields no backends, not GL, and
/// is not ours to change.
fn leaves_gl_alone(value: &str) -> bool {
    let asked = wgpu::Backends::from_comma_list(value);
    let avoided = wgpu::Backends::GL | wgpu::Backends::METAL | wgpu::Backends::DX12;
    asked.contains(wgpu::Backends::GL) && (asked & !avoided).is_empty()
}

/// Whether a `value` found is set aside: on a Wayland session, where it
/// leaves the window GL alone.
fn sets_aside(value: Option<&str>, wayland: bool) -> bool {
    wayland && value.is_some_and(leaves_gl_alone)
}

/// The variable read, and on Wayland set aside where it leaves the
/// window GL alone. Wayland is told as the interface scale tells it
/// (`window_fit::scale::wayland_in`), from the environment winit reads.
/// First thing in `main`, before any thread exists, so nothing reads
/// the environment while it changes.
pub(crate) fn take() -> Found {
    let value = std::env::var_os(WGPU_BACKEND).map(|v| v.to_string_lossy().into_owned());
    let wayland = crate::window_fit::scale::wayland_in(&|name| std::env::var_os(name));
    let set_aside = sets_aside(value.as_deref(), wayland);
    if set_aside {
        // SAFETY: first in `main`, on the only thread there is.
        unsafe { std::env::remove_var(WGPU_BACKEND) };
    }
    Found { value, set_aside }
}

impl Found {
    /// The lines for the log, once it has started.
    pub(crate) fn say(&self) {
        let Some(value) = &self.value else {
            return;
        };
        tracing::info!("{WGPU_BACKEND}={value}");
        if self.set_aside {
            tracing::warn!(
                "{WGPU_BACKEND}={value} leaves the window GL alone, and on Wayland its \
                 surface then fails; set aside for this run, as if it were unset"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gl_alone_is_set_aside_on_wayland() {
        for value in [
            "gl",
            "GL",
            " gles ",
            "OpenGL",
            "gl,gles",
            "gl, ",
            "Gl , OPENGL",
            "gl,unknown",
            "gl,foo",
            "gl,dx12",
            "gl,metal",
        ] {
            assert!(sets_aside(Some(value), true), "{value:?}");
            assert!(!sets_aside(Some(value), false), "{value:?} off Wayland");
        }
    }

    #[test]
    fn anything_else_is_honored() {
        // `foo` and `unknown,other` name nothing wgpu knows: no backends
        // at all, which fails the window too, but is not GL, and is kept.
        for value in [
            "vulkan",
            "Vulkan",
            "vulkan,gl",
            "gl, VK",
            "dx12",
            "",
            " , ",
            "glx",
            "foo",
            "unknown,other",
        ] {
            assert!(!sets_aside(Some(value), true), "{value:?}");
        }
        assert!(!sets_aside(None, true), "unset");
    }
}
