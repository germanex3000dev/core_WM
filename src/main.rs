use std::collections::HashMap;
use std::process::Command;

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    Allow,
    ButtonIndex,
    ChangeWindowAttributesAux,
    ClientMessageEvent,
    ConfigWindow,
    ConfigureWindowAux,
    ConnectionExt,
    EventMask,
    GrabMode,
    InputFocus,
    KeyButMask,
    ModMask,
    StackMode,
    Time,
    Window,
};
use x11rb::rust_connection::RustConnection;

// struct that has window info
struct ManagedWindow {
    id: Window,
    x: i16,
    y: i16,
    width: u16,
    height: u16,
    floating: bool,
}

// The two things a mouse drag can do to a floating window.
#[derive(Clone, Copy)]
enum DragMode {
    Move,
    Resize,
}

// Everything a drag needs to remember from the moment the button went down.
struct DragState {
    window: Window,
    mode: DragMode,
    start_root_x: i16,
    start_root_y: i16,
    orig_x: i16,
    orig_y: i16,
    orig_width: u16,
    orig_height: u16,
}

// This function arranges the tiled windows and is the "main" tiling logic.
// Floating windows are skipped: they keep whatever geometry they were given.
fn arrange_windows(
    conn: &RustConnection,
    windows: &HashMap<u32, ManagedWindow>,
    window_order: &[u32],
    screen_width: u32,
    screen_height: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    let tiled: Vec<&ManagedWindow> = window_order
        .iter()
        .filter_map(|window_id| windows.get(window_id))
        .filter(|window| !window.floating)
        .collect();

    if tiled.is_empty() {
        return Ok(());
    }

    let window_width = (screen_width / tiled.len() as u32).max(1);

    for (index, window) in tiled.iter().enumerate() {
        let x = index as u32 * window_width;

        conn.configure_window(
            window.id,
            &ConfigureWindowAux::new()
                .x(x as i32)
                .y(0)
                .width(window_width)
                .height(screen_height),
        )?;
    }

    Ok(())
}

// Hands X11 input focus to a window. Without this, raising a window does
// nothing at all: focus is a per-window property set by SetInputFocus, and
// it is completely independent of stacking order.
// NOTE: the argument order is (revert_to, focus, time), not (focus, ...).
// POINTER_ROOT means "fall back to the pointer if this window goes away".
fn focus_window(
    conn: &RustConnection,
    window_id: Window,
) -> Result<(), Box<dyn std::error::Error>> {
    conn.set_input_focus(InputFocus::POINTER_ROOT, window_id, Time::CURRENT_TIME)?
        .check()?;

    Ok(())
}

fn keycode_for_keysym(
    conn: &RustConnection,
    target: xkeysym::Keysym,
) -> Result<Option<u8>, Box<dyn std::error::Error>> {
    let setup = conn.setup();

    let mapping = conn
        .get_keyboard_mapping(setup.min_keycode, setup.max_keycode - setup.min_keycode + 1)?
        .reply()?;

    for keycode in setup.min_keycode..=setup.max_keycode {
        for column in 0..mapping.keysyms_per_keycode {
            let symbol = xkeysym::keysym(
                keycode.into(),
                column,
                setup.min_keycode.into(),
                mapping.keysyms_per_keycode,
                mapping.keysyms.as_slice(),
            );

            if symbol == Some(target) {
                return Ok(Some(keycode));
            }
        }
    }

    Ok(None)
}

// Spawns a command line ("program arg arg") and reaps the child on a
// background thread, so long-running apps don't pile up as zombies.
fn spawn_line(line: &str) -> std::io::Result<()> {
    let mut parts = line.split_whitespace();
    let program = parts.next().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "empty command line")
    })?;

    let mut child = Command::new(program).args(parts).spawn()?;

    std::thread::spawn(move || {
        let _ = child.wait();
    });

    Ok(())
}

fn launch_terminal() {
    let mut candidates: Vec<String> = Vec::new();

    // $TERMINAL first, so people can point ALT+T at kitty/alacritty/foot.
    if let Ok(terminal) = std::env::var("TERMINAL") {
        if !terminal.trim().is_empty() {
            candidates.push(terminal);
        }
    }

    candidates.extend(
        ["uxterm", "xterm", "x-terminal-emulator"]
            .iter()
            .map(|terminal| (*terminal).to_string()),
    );

    for candidate in &candidates {
        match spawn_line(candidate) {
            Ok(()) => return,
            Err(error) => eprintln!("core_WM: could not launch {candidate}: {error}"),
        }
    }
}

// ALT+D: run a menu. dmenu_run is the default; COREWM_MENU can override it
// with any command line (rofi -show run, fuzzel, bemenu-run, ...).
fn launch_menu() {
    let launcher = std::env::var("COREWM_MENU").unwrap_or_else(|_| String::from("dmenu_run"));

    if let Err(error) = spawn_line(&launcher) {
        eprintln!("core_WM: could not launch the menu ({launcher}): {error}");
        eprintln!("core_WM: install dmenu, or set COREWM_MENU to your launcher");
    }
}

// ALT+SPACE: pop the focused window out of the tiling (or back into it).
fn toggle_float(
    conn: &RustConnection,
    windows: &mut HashMap<u32, ManagedWindow>,
    window_order: &[u32],
    focused_index: usize,
    screen_width: u32,
    screen_height: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(&window_id) = window_order.get(focused_index) else {
        return Ok(());
    };

    let Some(window) = windows.get_mut(&window_id) else {
        return Ok(());
    };

    window.floating = !window.floating;

    if window.floating {
        // Give it a sensible floating size in the middle of the screen.
        let width = ((screen_width as f64 * 0.6) as u16).max(200);
        let height = ((screen_height as f64 * 0.6) as u16).max(150);
        let x = ((screen_width.saturating_sub(width as u32)) / 2) as i16;
        let y = ((screen_height.saturating_sub(height as u32)) / 2) as i16;

        window.x = x;
        window.y = y;
        window.width = width;
        window.height = height;

        conn.configure_window(
            window_id,
            &ConfigureWindowAux::new()
                .x(i32::from(x))
                .y(i32::from(y))
                .width(u32::from(width))
                .height(u32::from(height))
                .stack_mode(StackMode::ABOVE),
        )?;

        focus_window(conn, window_id)?;
    }

    arrange_windows(conn, windows, window_order, screen_width, screen_height)?;

    Ok(())
}

// ALT+drag: pull a window out of the tiling (if it isn't floating already)
// and start moving or resizing it under the pointer.
#[allow(clippy::too_many_arguments)]
fn begin_drag(
    conn: &RustConnection,
    windows: &mut HashMap<u32, ManagedWindow>,
    window_order: &[u32],
    focused_index: &mut usize,
    screen_width: u32,
    screen_height: u32,
    window_id: Window,
    mode: DragMode,
    root_x: i16,
    root_y: i16,
) -> Result<Option<DragState>, Box<dyn std::error::Error>> {
    let Some(window) = windows.get_mut(&window_id) else {
        return Ok(None);
    };

    let was_tiled = !window.floating;
    window.floating = true;

    let drag = DragState {
        window: window_id,
        mode,
        start_root_x: root_x,
        start_root_y: root_y,
        orig_x: window.x,
        orig_y: window.y,
        orig_width: window.width,
        orig_height: window.height,
    };

    conn.configure_window(
        window_id,
        &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
    )?;

    focus_window(conn, window_id)?;

    if let Some(index) = window_order.iter().position(|&id| id == window_id) {
        *focused_index = index;
    }

    // The window just left the tiling, so the others should fill its gap.
    if was_tiled {
        arrange_windows(conn, windows, window_order, screen_width, screen_height)?;
    }

    Ok(Some(drag))
}

fn close_window(
    conn: &RustConnection,
    window: u32,
    wm_protocols: u32,
    wm_delete_window: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    let event = ClientMessageEvent::new(
        32,
        window,
        wm_protocols,
        [
            wm_delete_window,
            x11rb::CURRENT_TIME,
            0,
            0,
            0,
        ],
    );

    conn.send_event(
        false,
        window,
        EventMask::NO_EVENT,
        event,
    )?
    .check()?;

    conn.flush()?;

    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Connect to X11 i think
    let (conn, screen_num) = x11rb::connect(None)?;
    let screen = &conn.setup().roots[screen_num];
    let screen_width = u32::from(screen.width_in_pixels);
    let screen_height = u32::from(screen.height_in_pixels);

    let root = screen.root;

    println!("core_WM: connecting to X11 ... ");

    // Ask X11 to send window-managemant somethings
    let event_mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;

    conn.change_window_attributes(
        root,
        &ChangeWindowAttributesAux::new().event_mask(event_mask),
    )?
    .check()?;

    let mut windows: HashMap<u32, ManagedWindow> = HashMap::new();
    let mut window_order: Vec<u32> = Vec::new();

    let mut focused_index: usize = 0;
    let mut drag: Option<DragState> = None;

    println!("core_WM: running(hopefully. maybe.)");

    let wm_protocols = conn
        .intern_atom(false, b"WM_PROTOCOLS")?
        .reply()?
        .atom;

    let wm_delete_window = conn
        .intern_atom(false, b"WM_DELETE_WINDOW")?
        .reply()?
        .atom;

    let j_keysym = xkeysym::Keysym::from_char('j');
    let k_keysym = xkeysym::Keysym::from_char('k');
    let t_keysym = xkeysym::Keysym::from_char('t');
    let q_keysym = xkeysym::Keysym::from_char('q');
    let c_keysym = xkeysym::Keysym::from_char('c');
    let d_keysym = xkeysym::Keysym::from_char('d');
    let space_keysym = xkeysym::Keysym::space;

    let super_j = keycode_for_keysym(&conn, j_keysym)?
        .ok_or("Could not find the j key in the keyboard mapping")?;

    let super_k = keycode_for_keysym(&conn, k_keysym)?
        .ok_or("Could not find the k key in the keyboard mapping")?;

    let super_t = keycode_for_keysym(&conn, t_keysym)?
        .ok_or("Could not find the t key in the keyboard mapping")?;

    let super_q = keycode_for_keysym(&conn, q_keysym)?
        .ok_or("Could not find the q key in the keyboard mapping")?;

    let super_c = keycode_for_keysym(&conn, c_keysym)?
        .ok_or("Could not find the c key in the keyboard mapping")?;

    let super_d = keycode_for_keysym(&conn, d_keysym)?
        .ok_or("Could not find the d key in the keyboard mapping")?;

    let super_space = keycode_for_keysym(&conn, space_keysym)?
        .ok_or("Could not find the space key in the keyboard mapping")?;

    // A passive grab is what routes a combo to us at all - without one the
    // key event goes to the focused window and never reaches this loop.
    // Every keycode we want to handle needs its own grab here.
    conn.grab_key(
        false,
        root,
        ModMask::M1,
        super_j,
        GrabMode::ASYNC,
        GrabMode::ASYNC,
    )?
    .check()?;

    conn.grab_key(
        false,
        root,
        ModMask::M1,
        super_k,
        GrabMode::ASYNC,
        GrabMode::ASYNC,
    )?
    .check()?;

    conn.grab_key(
        false,
        root,
        ModMask::M1,
        super_t,
        GrabMode::ASYNC,
        GrabMode::ASYNC,
    )?
    .check()?;

    conn.grab_key(
        false,
        root,
        ModMask::M1,
        super_q,
        GrabMode::ASYNC,
        GrabMode::ASYNC,
    )?
    .check()?;

    conn.grab_key(
        false,
        root,
        ModMask::M1,
        super_c,
        GrabMode::ASYNC,
        GrabMode::ASYNC,
    )?
    .check()?;

    conn.grab_key(
        false,
        root,
        ModMask::M1,
        super_d,
        GrabMode::ASYNC,
        GrabMode::ASYNC,
    )?
    .check()?;

    conn.grab_key(
        false,
        root,
        ModMask::M1,
        super_space,
        GrabMode::ASYNC,
        GrabMode::ASYNC,
    )?
    .check()?;

    // Plain clicks: grab them on the root with a synchronous grab, focus the
    // window under the pointer, then replay the click so the app still gets it.
    conn.grab_button(
        true,
        root,
        EventMask::BUTTON_PRESS,
        GrabMode::SYNC,
        GrabMode::ASYNC,
        x11rb::NONE,
        x11rb::NONE,
        ButtonIndex::ANY,
        ModMask::default(),
    )?
    .check()?;

    // ALT+left drag moves, ALT+right drag resizes. The passive grab stays
    // active until the button is released, so motion and release come here.
    conn.grab_button(
        false,
        root,
        EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION,
        GrabMode::ASYNC,
        GrabMode::ASYNC,
        x11rb::NONE,
        x11rb::NONE,
        ButtonIndex::M1,
        ModMask::M1,
    )?
    .check()?;

    conn.grab_button(
        false,
        root,
        EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION,
        GrabMode::ASYNC,
        GrabMode::ASYNC,
        x11rb::NONE,
        x11rb::NONE,
        ButtonIndex::M3,
        ModMask::M1,
    )?
    .check()?;

    // Process X11 events for all eternity(not really)
    'event_loop: loop {
        let event = conn.wait_for_event()?;

        match event {
            Event::MapRequest(event) => {
                println!("New window {}", event.window);

                let window = event.window;

                // This "thing" retrieves position and size temporarily.
                // Although it feels kind of pointless, it works this way
                // and I'm too scared to touch it.
                let geometry = conn.get_geometry(window)?.reply()?;

                // create the struct and give it the window values on a new window
                let managed_window = ManagedWindow {
                    id: window,
                    x: geometry.x,
                    y: geometry.y,
                    width: geometry.width,
                    height: geometry.height,
                    floating: false,
                };

                windows.insert(window, managed_window);
                window_order.push(window);

                arrange_windows(&conn, &windows, &window_order, screen_width, screen_height)?;

                println!(
                    "Window {}: {}x{} at ({}, {})",
                    window, geometry.width, geometry.height, geometry.x, geometry.y
                );

                //make window visible
                conn.map_window(event.window)?;

                // Focus the very first window, so the focus cycle has a
                // starting point and SUPER+J doesn't skip window 0.
                // Later windows do not steal focus.
                if window_order.len() == 1 {
                    focus_window(&conn, window_order[0])?;
                }
            }

            Event::ConfigureRequest(event) => {
                // Forward the geometry fields requested
                // by the application. Or idk, I'm just following
                // a tutorial, too.
                let mut changes = ConfigureWindowAux::new();

                if event.value_mask.contains(ConfigWindow::X) {
                    changes = changes.x(i32::from(event.x));

                    // These if-statements update the data in the struct(managed_window)
                    if let Some(managed_window) = windows.get_mut(&event.window) {
                        managed_window.x = event.x;
                    }
                }
                if event.value_mask.contains(ConfigWindow::Y) {
                    changes = changes.y(i32::from(event.y));

                    if let Some(managed_window) = windows.get_mut(&event.window) {
                        managed_window.y = event.y;
                    }
                }
                if event.value_mask.contains(ConfigWindow::WIDTH) {
                    changes = changes.width(u32::from(event.width));

                    if let Some(managed_window) = windows.get_mut(&event.window) {
                        managed_window.width = event.width;
                    }
                }
                if event.value_mask.contains(ConfigWindow::HEIGHT) {
                    changes = changes.height(u32::from(event.height));

                    if let Some(managed_window) = windows.get_mut(&event.window) {
                        managed_window.height = event.height;
                    }
                }
                if event.value_mask.contains(ConfigWindow::BORDER_WIDTH) {
                    changes = changes.border_width(u32::from(event.border_width));
                }
                if event.value_mask.contains(ConfigWindow::SIBLING) {
                    changes = changes.sibling(event.sibling);
                }
                if event.value_mask.contains(ConfigWindow::STACK_MODE) {
                    changes = changes.stack_mode(event.stack_mode);
                }

                conn.configure_window(event.window, &changes)?;
            }

            Event::DestroyNotify(event) => {
                // If the focused window is the one going away, focus has to
                // move, otherwise it is left dangling on a dead window.
                let previously_focused = window_order.get(focused_index).copied();

                windows.remove(&event.window);
                window_order.retain(|&id| id != event.window);

                if drag.as_ref().is_some_and(|drag| drag.window == event.window) {
                    drag = None;
                }

                println!("Window closed: {}", event.window);

                arrange_windows(&conn, &windows, &window_order, screen_width, screen_height)?;

                if window_order.is_empty() {
                    focused_index = 0;
                } else if previously_focused == Some(event.window) {
                    //choose a valid replacement, if the focused window is killed
                    focused_index = focused_index.min(window_order.len() - 1);
                    focus_window(&conn, window_order[focused_index])?;
                } else if let Some(old_id) = previously_focused {
                    // Preserve current window (hopefully)
                    if let Some(new_index) = window_order.iter().position(|&id| id == old_id) {
                        focused_index = new_index;
                    } else {
                        focused_index = focused_index.min(window_order.len() - 1);
                    }
                } else {
                    focused_index = focused_index.min(window_order.len() - 1);
                }
            }

            Event::ButtonPress(event) => {
                let child = event.child;

                if event.state.contains(KeyButMask::MOD1) {
                    // ALT+left = move, ALT+right = resize.
                    let mode = match u8::from(event.detail) {
                        1 => Some(DragMode::Move),
                        3 => Some(DragMode::Resize),
                        _ => None,
                    };

                    if let Some(mode) = mode {
                        if child != x11rb::NONE {
                            drag = begin_drag(
                                &conn,
                                &mut windows,
                                &window_order,
                                &mut focused_index,
                                screen_width,
                                screen_height,
                                child,
                                mode,
                                event.root_x,
                                event.root_y,
                            )?;
                        }
                    }
                } else {
                    // Plain click: focus and raise whatever is under the pointer.
                    if child != x11rb::NONE {
                        if let Some(index) = window_order.iter().position(|&id| id == child) {
                            focused_index = index;

                            conn.configure_window(
                                child,
                                &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                            )?;

                            focus_window(&conn, child)?;
                        }
                    }

                    // The click grab is synchronous, so the press has to be
                    // replayed or the application never sees the click.
                    conn.allow_events(Allow::REPLAY_POINTER, event.time)?
                        .check()?;
                }
            }

            Event::MotionNotify(event) => {
                if let Some(drag) = drag.as_ref() {
                    let dx = i32::from(event.root_x) - i32::from(drag.start_root_x);
                    let dy = i32::from(event.root_y) - i32::from(drag.start_root_y);

                    match drag.mode {
                        DragMode::Move => {
                            let x = i32::from(drag.orig_x) + dx;
                            let y = i32::from(drag.orig_y) + dy;

                            if let Some(window) = windows.get_mut(&drag.window) {
                                window.x = x as i16;
                                window.y = y as i16;
                            }

                            conn.configure_window(
                                drag.window,
                                &ConfigureWindowAux::new().x(x).y(y),
                            )?;
                        }

                        DragMode::Resize => {
                            let width = (i32::from(drag.orig_width) + dx).max(50) as u32;
                            let height = (i32::from(drag.orig_height) + dy).max(50) as u32;

                            if let Some(window) = windows.get_mut(&drag.window) {
                                window.width = width as u16;
                                window.height = height as u16;
                            }

                            conn.configure_window(
                                drag.window,
                                &ConfigureWindowAux::new().width(width).height(height),
                            )?;
                        }
                    }
                }
            }

            Event::ButtonRelease(_) => {
                // The passive grab ends with the button, so the drag is over.
                drag = None;
            }

            Event::KeyPress(event) => {
                if event.detail == super_q {
                    if let Some(&window_id) = window_order.get(focused_index) {
                        close_window(
                            &conn,
                            window_id,
                            wm_protocols,
                            wm_delete_window,
                        )?;
                    }
                } else if event.detail == super_t {
                    launch_terminal();
                } else if event.detail == super_d {
                    launch_menu();
                } else if event.detail == super_space {
                    toggle_float(
                        &conn,
                        &mut windows,
                        &window_order,
                        focused_index,
                        screen_width,
                        screen_height,
                    )?;
                } else if event.detail == super_c {
                    println!("core_WM: exiting");
                    break 'event_loop;
                } else {
                    // ALT+J cycles forward, ALT+K cycles backward.
                    let delta = if event.detail == super_j {
                        1i32
                    } else if event.detail == super_k {
                        -1
                    } else {
                        0
                    };

                    if delta != 0 && !window_order.is_empty() {
                        // rem_euclid keeps this correct in both directions,
                        // where plain % would panic on the negative side.
                        focused_index = ((focused_index as i32 + delta)
                            .rem_euclid(window_order.len() as i32))
                            as usize;

                        let window_id = window_order[focused_index];

                        // Raise it so the focused window is on top...
                        conn.configure_window(
                            window_id,
                            &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
                        )?;

                        // ...and actually give it the focus.
                        focus_window(&conn, window_id)?;
                    }
                }
            }

            _ => {}
        }

        // Apparently, this sends queued requests to the X server.
        conn.flush()?;
    }

    Ok(())
}
