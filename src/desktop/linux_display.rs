use std::{env, error::Error, os::unix::process::CommandExt, process::Command};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry,
};

struct DisplayProbe;
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for DisplayProbe {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

// GPUI 0.2 binds these globals during startup. Older WSLg compositors offer
// xdg_wm_base v1 and a usable XWayland display in the same session.
pub(super) fn select_backend() -> Result<(), Box<dyn Error>> {
    if env::var_os("WAYLAND_DISPLAY").is_none_or(|v| v.is_empty())
        || env::var_os("WAYLAND_SOCKET").is_some()
    {
        return Ok(());
    }
    let available = Connection::connect_to_env()
        .ok()
        .and_then(|conn| registry_queue_init::<DisplayProbe>(&conn).ok())
        .is_some_and(|(globals, _)| {
            globals.contents().with_list(|list| {
                [
                    ("xdg_wm_base", 2),
                    ("wl_compositor", 3),
                    ("wl_seat", 1),
                    ("wl_shm", 1),
                ]
                .into_iter()
                .all(|(name, min)| list.iter().any(|g| g.interface == name && g.version >= min))
            })
        });
    if available {
        return Ok(());
    }
    if env::var_os("DISPLAY").is_none_or(|v| v.is_empty()) {
        return Err("当前 Wayland 显示服务缺少 GPUI 所需的协议，且没有可用的 X11 显示地址".into());
    }
    Err(Command::new(env::current_exe()?)
        .args(env::args_os().skip(1))
        .env_remove("WAYLAND_DISPLAY")
        .exec()
        .into())
}
