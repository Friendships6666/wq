#[cfg(not(target_os = "linux"))]
compile_error!("wq only supports Linux");

mod buffer;
mod clipboard;
mod config;
mod editor;
mod kitty;
mod ui;

use config::Config;
use crossterm::event::{self, Event};
use editor::Editor;
use kitty::WallpaperManager;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::env;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

fn print_help() {
    println!(
        "wq {} - Pure TUI plain-text editor for Ghostty & Kitty protocols (Linux)\n\n\
         USAGE:\n  wq [OPTIONS] [FILE]\n\n\
         OPTIONS:\n  -c, --config <PATH>   Use a custom config file (default: ~/.wq/config.toml)\n  -h, --help            Print help\n  -V, --version         Print version\n\n\
         KEYBINDINGS:\n  Ctrl+C / Ctrl+Shift+C  Copy\n  Ctrl+V / Ctrl+Shift+V  Paste\n  Ctrl+X / Ctrl+Shift+X  Cut\n  Ctrl+S / Ctrl+Shift+S  Save / Save As\n  Ctrl+Z / Ctrl+Y        Undo / Redo (Ctrl+Shift+Z also Redo)\n  Ctrl+A                 Select All\n  Ctrl+F                 Find\n  Ctrl+G                 Go to Line\n  Ctrl+D                 Close",
        env!("CARGO_PKG_VERSION")
    );
}

fn parse_args() -> Result<(Option<PathBuf>, Option<PathBuf>), i32> {
    let mut args = env::args().skip(1);
    let mut file_path: Option<PathBuf> = None;
    let mut config_path: Option<PathBuf> = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return Err(0);
            }
            "-V" | "--version" => {
                println!("wq {}", env!("CARGO_PKG_VERSION"));
                return Err(0);
            }
            "-c" | "--config" => {
                let Some(p) = args.next() else {
                    eprintln!("wq: missing path after {}", arg);
                    return Err(1);
                };
                config_path = Some(PathBuf::from(p));
            }
            other => {
                if file_path.is_none() {
                    file_path = Some(PathBuf::from(other));
                } else {
                    eprintln!("wq: unexpected argument '{}'", other);
                    return Err(1);
                }
            }
        }
    }

    Ok((file_path, config_path))
}

fn main() {
    let (file_path, config_path) = match parse_args() {
        Ok(parsed) => parsed,
        Err(code) => std::process::exit(code),
    };

    let config = Config::load(config_path.as_deref());
    let mut wallpaper = WallpaperManager::load_from_config(&config);
    let has_wallpaper = wallpaper.has_wallpaper();

    // Ensure terminal state is always restored even on panic
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = kitty::leave_terminal();
        default_hook(info);
    }));

    if let Err(err) = kitty::enter_terminal(config.editor.cursor_style) {
        eprintln!("wq: failed to initialize terminal: {}", err);
        std::process::exit(1);
    }

    let res = run_app(config, file_path, &mut wallpaper, has_wallpaper);
    let _ = kitty::leave_terminal();

    if let Err(err) = res {
        eprintln!("wq: {}", err);
        std::process::exit(1);
    }
}

fn run_app(
    config: Config,
    file_path: Option<PathBuf>,
    wallpaper: &mut WallpaperManager,
    has_wallpaper: bool,
) -> io::Result<()> {
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;

    let mut editor = Editor::new(config, file_path, has_wallpaper);
    wallpaper.render_if_needed(&editor.config, true);

    while !editor.should_quit {
        terminal.draw(|frame| ui::render(frame, &mut editor))?;

        if event::poll(Duration::from_millis(100))? {
            let ev = event::read()?;
            let is_resize = matches!(ev, Event::Resize(_, _));
            editor.handle_event(ev);

            // Drain any queued events before redrawing for snappy typing & scrolling
            while event::poll(Duration::from_millis(0))? {
                let next_ev = event::read()?;
                editor.handle_event(next_ev);
                if editor.should_quit {
                    break;
                }
            }

            if is_resize {
                wallpaper.render_if_needed(&editor.config, true);
            }
        }
    }

    Ok(())
}
