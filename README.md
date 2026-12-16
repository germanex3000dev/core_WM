# core_WM

A small, minimalistic yet modern and featurefull X11 window manager, written in Rust.

**Big design changes:** I decided to try and make core_WM wayland based. BUT, I will not make it fully from scratch, I have a life. I`m probably going to use dwl or river as a base and continue from there.

> **Status: very early.** core_WM is at version `0.1.5`. It tiles windows, tracks focus,
> and answers four hardcoded keybindings — but there is no configuration, no
> decoration, and no floating yet. Expect things to break and the API to change.

> Want to know how it actually works? See [`docs/documentation.md`](docs/documentation.md).

> Small note from me: This project has no code written by AI, I typed everything by hand, but
> I used AI to explain stuff to me, since I'm very new to Rust

### Major design decision from me

I ditched the master-stack and that cracked dwindle-like layout. it was just a pain and 
I didn't really like it. I want this whole project to be simple and the way I want.

## Goals

- **Small.** A tight, readable codebase you can actually hold in your head.
- **Minimalistic.** No bloat, no kitchen-sink feature set for its own sake.
- **Modern.** Written from scratch in Rust, using [x11rb](https://github.com/psychon/x11rb) for a safe, pure-Rust X11 client.
- **Featurefull.** The long-term goal is a genuinely usable WM — see [Roadmap](#roadmap).

- Why X11, you might be asking and the answer is simple: It's easier and I'm lazy

## Current Features

- Connects to the running X11 display via `DISPLAY`.
- Selects `SubstructureRedirect` / `SubstructureNotify` on the root window.
- Tracks every client window in a `ManagedWindow` struct (id, geometry, floating flag).
- Reacts to `MapRequest` by registering the window, tiling it, and mapping it.
- Reacts to `ConfigureRequest` by forwarding the requested geometry to the X server and
  keeping the struct in sync.
- Reacts to `DestroyNotify` by dropping the window and re-running the layout.
- Arranges managed windows into equal-width vertical columns, in the order they were
  opened, so the layout stays the same between runs.
- Moves keyboard focus with `SetInputFocus`, raising the focused window on top.
- Binds `ALT+J` / `ALT+K` to cycle focus forward and backward, wrapping at both ends.
- Focuses the first window on startup, and re-points focus when the focused window closes.
- Closes the focused window on `ALT+Q`, using the ICCCM `WM_DELETE_WINDOW` handshake.
- Spawns a terminal on `ALT+T` (`$TERMINAL`, then `uxterm` / `xterm` / `x-terminal-emulator`).
- **Floating windows.** `ALT+SPACE` pops the focused window out of the tiling into a centred
  floating window (and puts it back). Floating windows are skipped by the layout engine, so
  the remaining tiled columns fill the screen behind them.
- **Mouse move/resize.** `ALT+LEFT` drags a window to move it, `ALT+RIGHT` drags to resize it.
  Dragging a tiled window floats it automatically and reflows the rest. Floating windows get
  a 60% × 60% centred size when first floated.
- **Click to focus.** Plain clicks focus and raise the window under the pointer, then replay
  the click to the application so it still receives it.
- **Application launcher on `ALT+D`.** Spawns `dmenu_run` by default (override with the
  `COREWM_MENU` environment variable, e.g. `COREWM_MENU="rofi -show run"`).
- **Clean quit on `ALT+C`.** Exits the event loop cleanly instead of `pkill`ing itself.

## Keybindings

Every binding is `ALT` (`ModMask::M1`) plus a key, and they're hardcoded in the source
for now — see [Known Limitations](#known-limitations).

> You can change it to `SUPER` if you want, see [`docs/documentation.md`](docs/documentation.md)
> for more details.

| Key         | Action                                      |
| ----------- | ------------------------------------------- |
| `ALT+J`     | Cycle focus forward                         |
| `ALT+K`     | Cycle focus backward                        |
| `ALT+T`     | Spawn a terminal                            |
| `ALT+D`     | Open the app launcher (`dmenu_run`)         |
| `ALT+SPACE` | Toggle floating for the focused window      |
| `ALT+Q`     | Close the focused window                    |
| `ALT+C`     | Quit core_WM (cleanly)                      |

Mouse:

| Input          | Action                                                      |
| -------------- | ----------------------------------------------------------- |
| Left click     | Focus + raise the window under the pointer (click is replayed) |
| `ALT+LEFT` drag | Move window; a tiled window floats automatically           |
| `ALT+RIGHT` drag| Resize window (min 50×50); a tiled window floats automatically |

Focus wraps in both directions, so `ALT+J` past the last window lands back on the first.
Floating windows stay in the focus cycle and keep their own geometry until you toggle them
back into the tiling.

## Current Progress

> This is the section I'll keep rewriting as things land — the running log of small steps.
> For the bigger picture, see [Goals](#goals) and [Roadmap](#roadmap).

> Yeah, I started adding dates, it was getting out of hand

### Latest(major) usability pass: floating windows, mouse control, click to focus, app launcher

The tiling is still the same vertical-column split, but windows can now escape it:

- **Floating toggle (`ALT+SPACE`).** `ManagedWindow::floating` is finally read: the layout
  engine filters floating windows out, so tiled windows reflow to fill the gap, and floating
  windows are placed at 60% × 60% of the screen, centred and raised.
- **Mouse move/resize.** Passive grabs on the root for `ALT+Button1` (move) and
  `ALT+Button3` (resize) feed `MotionNotify` deltas into the window's geometry until release.
  Dragging a tiled window auto-floats it first, then reflows the rest.
- **Click to focus.** A synchronous grab on plain button presses focuses/raises the clicked
  window and uses `Allow::REPLAY_POINTER` so the click still reaches the application.
- **App launcher (`ALT+D`).** Properly spawns `dmenu_run` (use `COREWM_MENU` to point it at
  anything else, e.g. `rofi -show run`). Previously the line created a `Command` and dropped
  it without ever spawning.
- **Terminal fallback.** `ALT+T` tries `$TERMINAL`, then `uxterm`, `xterm`,
  `x-terminal-emulator`, and reports failures instead of dying silently.
- **Clean quit (`ALT+C`).** Breaks out of the event loop and returns, instead of shelling out
  to `pkill core_wm`.
- Shared `spawn_line()` helper reaps children on a background thread so nothing zombies out.

### Latest(major) 16.10.2026, 14:12: closing windows with ALT+Q

Closing a window properly in X11 means *asking* the client to close, not killing it
outright. `close_window()` does the polite version:

- **Cached atoms.** `WM_PROTOCOLS` and `DELETE_WINDOW` are interned once at startup and
  held for the life of the process, rather than re-interned on every keypress.
- **Client message.** The request goes out as a `ClientMessageEvent` carrying the
  `WM_DELETE_WINDOW` message — the handshake clients are expected to understand.
- **Focused window only.** `ALT+Q` targets whatever `focused_index` points at, and does
  nothing when there are no windows open.

### Latest(small) 16.10.2026, 14:12: spawning a terminal with ALT+T

`launch_terminal()` shells out to `xterm` and reaps the child on a background thread, so
long-running sessions don't pile up as zombie processes.

### Latest(major) 05.10.2026, 18:30: focus cycling with ALT+J / ALT+K

core_WM can now move focus between windows, which makes it more than just something that
tiles windows on its own.

- **Passive grabs.** `ALT+J` and `ALT+K` are registered on the root window with
  `grab_key` — that's what routes those combos to the WM instead of the focused client.
- **Keysym lookup.** `keycode_for_keysym()` walks the keyboard mapping at startup to turn
  `j` and `k` into keycodes, so the bindings follow the user's layout rather than assuming
  raw scancodes.
- **Raise, then focus.** Cycling restacks the target with `StackMode::ABOVE` *and* calls
  `set_input_focus`. Stacking alone does nothing here — focus is a separate per-window
  property in X11, not a consequence of being on top.
- **Focus follows the window.** `focused_index` is tracked across the event loop, advanced
  with `rem_euclid` so wrapping works in both directions, and corrected on `DestroyNotify`
  so focus is never left pointing at a window that's gone.

### Latest(small): deterministic window arrangement

The `windows` `HashMap` has no iteration order, so column positions could shuffle between
runs. Window ids are now recorded in a `Vec<u32>` alongside it and kept in sync by the
event loop:

- `MapRequest` pushes the new id onto the end.
- `DestroyNotify` removes it again.
- `arrange_windows()` iterates that vector instead of the map, so columns come out in the
  order the windows were opened.

### Latest(major): first working tiling layout

core_WM now tiles windows instead of letting them pile up wherever the application happens
to ask for. So far this means:

- **Window bookkeeping.** Every client is stored as a `ManagedWindow` — its X11 id,
  position, size, and a `floating` flag. The struct is updated on `ConfigureRequest` so it
  keeps up with what clients ask for.
- **`arrange_windows()`.** Splits the screen into equal-width columns and hands each
  managed window one column, full height. It's about fifteen lines of arithmetic.
- **Automatic re-layout.** Called on `MapRequest` and `DestroyNotify`, so opening or
  closing a window re-tiles everything and the remaining windows always fill the screen.

### Known Limitations

Deliberately minimal for a first cut, but worth knowing:

- ~~**Column order isn't stable.** Windows are iterated out of a `HashMap`, so the
  left-to-right order can shuffle between runs. Needs an ordered container.~~ **Fixed** by
  the `Latest(small)` entry above.
- ~~**Closing the last window panics.** `arrange_windows()` divides by the window count
  without guarding the empty case.~~ **Fixed** — `arrange_windows()` now returns early when
  the window list is empty.
- **No gaps or borders.** Windows sit flush against each other.
- ~~**Floating isn't wired up.**~~ **Fixed** — `ALT+SPACE` toggles floating, floating windows
  are skipped by the layout, and `ALT+LEFT` / `ALT+RIGHT` drag move/resize.
- **No snap or minimise.** Floating windows can be moved and resized freely, but there's no
  edge snapping and no minimise/iconify handling.
- **User-driven changes don't stick.** A tiled window that resizes or moves itself keeps that
  geometry until the next map/destroy triggers a re-layout. (Floating windows are fine.)
- ~~**Clicking a window doesn't move focus.**~~ **Fixed** — plain clicks focus and raise the
  window under the pointer via a synchronous grab that replays the click to the client.
  - Moving the mouse without clicking still doesn't move focus; the old hover side effect
    from `POINTER_ROOT` revert remains.
- **`ALT+Q` only works if the client cooperates.** It sends `WM_DELETE_WINDOW`, so a
  client that ignores the protocol just stays open. Nothing is force-killed.
- **Keybindings are hardcoded.** Seven keybindings plus mouse drags, compiled straight into
  the binary — see [Keybindings](#keybindings). No config file yet. (But I mean, dwm is
  source-edited, too)


## Requirements

- A running X11 server (the project targets X11, not Wayland)
- Rust (edition 2024) — or Nix, if you'd rather not install a toolchain

The runtime dependencies are `x11rb` and `xkeysym`. `x11rb` speaks the X11 protocol
directly over a socket — no Xlib, no C bindings — and `xkeysym` is used to translate
keycodes into keysyms when resolving keybindings.

External programs (optional, looked up on `PATH` at the moment you press the key):

- a terminal for `ALT+T` — `$TERMINAL`, else `uxterm`, `xterm` or `x-terminal-emulator`
- `dmenu_run` for `ALT+D` — install `dmenu` (or set `COREWM_MENU` to another launcher such as
  `rofi -show run`)

## Building

With Cargo:

```sh
cargo build --release
```

The binary lands in `target/release/core_wm`.

With Nix (the flake provides a dev shell with `rustc`, `cargo`, `rustfmt`,
`clippy`, `rust-analyzer`, plus `xorgserver`, `xterm`, `xprop` and `xwininfo`
for testing):

```sh
nix develop
```
```sh
cargo build
```

## Running

core_WM takes no arguments. It replaces your current window manager, so be aware
that it is *not* usable as a daily driver yet — you cannot move or resize windows.
The current bindings are listed in [Keybindings](#keybindings).

```sh
core_wm
```

Since it grabs the root window, launching it will log you out of most desktops.
To try it safely inside a nested X server:

```sh
Xephyr -screen 1280x800 &
DISPLAY=:1 core_wm &
DISPLAY=:1 xterm
```

Any window that misbehaves is still reachable through the raw X tools, for
example `xprop -root _NET_SUPPORTING_WM_CHECK` or `xwininfo -root -tree`.

## Running it the **real** way

If you don't want that stupid `Xephyr` setup, you can also run it somewhat like any X11 WM.
I recommend you make a seperate `corewm-session` file or whatever you want to name it. 
But before you do that:

- Compile the code with either `nix develop` or with `cargo build --release`. The binary lands in `target/release/corewm`
- Then, you can put `exec /path/to/corewm` into your `corewm-session file` (Don't forget the `#!bin/sh`)
    - **Remember:** `ALT+T` launches a terminal (`$TERMINAL`, then `uxterm`/`xterm`), and
      `ALT+D` runs `dmenu_run`, so if your daily driver is kitty or anything else, either
      set `TERMINAL`/`COREWM_MENU` or spawn it in the session file before you call `exec`.
- For screen settings:
    - You can declare display settings in your `corewm-session` with `xrandr`
        - **Example:** `xrandr --output eDP-1`
    - If you want to modify your scale(*4K Laptops*):
        - `xrandr --output eDP-1 --scale 0.5x0.5`

- Save the file, and launch from a TTY with `startx ~/corewm-session -- :1`

**!IMPORTANT!**
Don't replace your `.xinitrc` if you're using another X11 WM. Even if you don't, I don't 
recommend launching core_WM via `.xinitrc`, since it's not at a stable release. I wouldn't
even say, we're at an unstable release.

## Architecture

These are sketches I made in draw.io. They describe where core_WM is *heading* — most of
the boxes below don't exist in the code yet. Editable source for all of them lives in
[core_wm.drawio](docs/diagrams/core_wm.drawio).

### System architecture

The layered view: the X11 server, the connection loop that feeds it events, the WM core
that owns state, and the layout and input systems sitting on top.

![System architecture](docs/system_architecture.drawio.svg)

### Core system

The same picture with the outside world included — the Xorg server, the panels and shell
that will talk to core_WM, and the applications it ends up managing.

![Core system](docs/core_system.drawio.svg)

### Core engine

A closer look inside the WM core: the window tree/stack in the middle, and the protocol
events it has to answer (`MapRequest`, `ConfigureRequest`, `KeyPress`).

![Core engine](docs/engine.drawio.svg)

### New window event flow

What happens when you launch an application — the seven steps from `MapRequest` through to
the window appearing on screen.

![New window event flow](docs/new_window_event_flow.drawio.svg)

### Infinite layout

The direction I want to grow the tiling engine into: an unbounded canvas that pans by
`ΔX`/`ΔY` offsets and only re-configures the windows currently visible in the viewport.

![Infinite layout](docs/infinite_layout.drawio.svg)

## Roadmap

Completely not in order — this is a wish list, not a commitment:

- [ ] A configuration file and a sane set of defaults
- [ ] Keybindings and mouse bindings — four `ALT` bindings are in, see [Keybindings](#keybindings)
- [ ] Focus handling and focus stealing rules — focus is tracked and cycled, click-to-focus is not
- [ ] Window decorations
- [ ] Tiling and floating layouts — vertical tiling is in, see [Current Progress](#current-progress)
- [ ] Tabs, workspaces / tags, and multi-monitor support
- [ ] IPC (EWMH / ICCCM) so compositors and pagers work correctly

## Contributing

This is a personal project and contributions are not being solicited right now.
Patches, ideas and bug reports are still welcome once the codebase stabilises
a little — see the [issue tracker](https://github.com/germanex3000dev/core_WM/issues).

## License

Released under the [MIT License](LICENSE). Copyright (c) 2026 Germanex3000.

[x11rb]: https://github.com/baskerville/x11rb
