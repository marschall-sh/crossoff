mod app;
mod config;
mod model;
mod mouse;
mod store;
mod theme;
mod ui;

use std::io::stdout;
use std::time::Duration;

use anyhow::Result;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEventKind, KeyModifiers,
};
use ratatui::crossterm::event::{DisableMouseCapture, EnableMouseCapture};
use ratatui::crossterm::execute;
use ratatui::DefaultTerminal;

use app::App;

const VERSION_LABEL: &str = concat!(env!("CARGO_PKG_NAME"), " v", env!("CARGO_PKG_VERSION"));

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|s| s == "--version" || s == "-V") {
        anyhow::ensure!(args.len() == 1, "usage: crossoff --version");
        println!("{VERSION_LABEL}");
        return Ok(());
    }
    if args.first().is_some_and(|s| s == "--init-journal") {
        anyhow::ensure!(
            args.len() == 2,
            "usage: crossoff --init-journal NEW_DIRECTORY"
        );
        return store::init_journal(&config::load()?, std::path::Path::new(&args[1]));
    }
    if !args.is_empty() {
        return store::shared_command(args);
    }
    let mut terminal = ratatui::init();
    let result = run(&mut terminal);
    ratatui::restore();
    result
}

struct Capture(bool);
impl Drop for Capture {
    fn drop(&mut self) {
        if self.0 {
            let _ = execute!(stdout(), DisableMouseCapture);
        }
        let _ = execute!(stdout(), DisableBracketedPaste);
    }
}

fn run(terminal: &mut DefaultTerminal) -> Result<()> {
    let mut app = App::new()?;
    let _capture = Capture(app.mouse_enabled);
    execute!(stdout(), EnableBracketedPaste)?;
    if app.mouse_enabled {
        execute!(stdout(), EnableMouseCapture)?;
    }
    let mut redraw = true;
    let mut last_draw = std::time::Instant::now();

    loop {
        if redraw || last_draw.elapsed() >= Duration::from_millis(250) {
            app.tick();
            terminal.draw(|f| ui::draw(f, &app))?;
            last_draw = std::time::Instant::now();
        }
        redraw = true;

        if event::poll(Duration::from_millis(250))? {
            match event::read()? {
                Event::Key(key) => {
                    if key.kind != KeyEventKind::Press {
                        continue;
                    }
                    if key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL)
                    {
                        break;
                    }
                    app.handle_key(key);
                }
                Event::Mouse(event) if app.mouse_enabled => redraw = app.handle_mouse(event),
                Event::Resize(..) => app.mouse.cancel(),
                Event::Paste(text) => {
                    app.mouse.cancel();
                    app.handle_paste(&text);
                }
                _ => {}
            }
        }

        if app.should_quit {
            break;
        }
    }

    app.save()?;
    Ok(())
}
