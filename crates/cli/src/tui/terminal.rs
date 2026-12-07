//! RAII terminal guard, panic restoration hook, and Unix signal safety (`§13.10`).

use std::io::{self, Stdout, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Once;

use crossterm::event::{
    DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
    EnableFocusChange, EnableMouseCapture,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;

static GUARD_ACTIVE: AtomicBool = AtomicBool::new(false);
static MOUSE_ACTIVE: AtomicBool = AtomicBool::new(false);
static PANIC_HOOK_INSTALLED: Once = Once::new();

/// RAII guard enabling raw mode, alternate screen, bracketed paste, focus events,
/// and optional mouse capture; [`Drop`] restores the terminal unconditionally.
pub struct TerminalGuard {
    terminal: Terminal<CrosstermBackend<Stdout>>,
    mouse_enabled: bool,
    restored: bool,
}

impl TerminalGuard {
    /// Enters alternate-screen raw mode and installs the panic restoration hook.
    pub fn enter(mouse: bool, log_path: PathBuf) -> io::Result<Self> {
        install_panic_hook(log_path);

        enable_raw_mode()?;
        let mut stdout = io::stdout();
        execute!(
            stdout,
            EnterAlternateScreen,
            EnableBracketedPaste,
            EnableFocusChange
        )?;
        if mouse {
            execute!(stdout, EnableMouseCapture)?;
        }
        GUARD_ACTIVE.store(true, Ordering::SeqCst);
        MOUSE_ACTIVE.store(mouse, Ordering::SeqCst);

        let backend = CrosstermBackend::new(io::stdout());
        let mut terminal = Terminal::new(backend)?;
        terminal.hide_cursor()?;
        terminal.clear()?;

        Ok(Self {
            terminal,
            mouse_enabled: mouse,
            restored: false,
        })
    }

    /// Mutable access to the underlying `ratatui::Terminal`.
    pub fn terminal_mut(&mut self) -> &mut Terminal<CrosstermBackend<Stdout>> {
        &mut self.terminal
    }

    /// Suspends raw mode and alternate screen (for example on `Ctrl+Z`) and can be resumed via [`Self::resume`].
    pub fn suspend(&mut self) -> io::Result<()> {
        restore_terminal_io(&mut self.terminal.backend_mut(), self.mouse_enabled)?;
        let _ = self.terminal.show_cursor();
        GUARD_ACTIVE.store(false, Ordering::SeqCst);
        Ok(())
    }

    /// Re-enters raw mode and alternate screen after suspend.
    pub fn resume(&mut self) -> io::Result<()> {
        enable_raw_mode()?;
        execute!(
            self.terminal.backend_mut(),
            EnterAlternateScreen,
            EnableBracketedPaste,
            EnableFocusChange
        )?;
        if self.mouse_enabled {
            execute!(self.terminal.backend_mut(), EnableMouseCapture)?;
        }
        GUARD_ACTIVE.store(true, Ordering::SeqCst);
        self.terminal.hide_cursor()?;
        self.terminal.clear()?;
        Ok(())
    }

    /// Restores the terminal explicitly before returning normally.
    pub fn restore(mut self) -> io::Result<()> {
        self.restore_inner()
    }

    fn restore_inner(&mut self) -> io::Result<()> {
        if self.restored {
            return Ok(());
        }
        self.restored = true;
        GUARD_ACTIVE.store(false, Ordering::SeqCst);
        MOUSE_ACTIVE.store(false, Ordering::SeqCst);
        let res = restore_terminal_io(&mut self.terminal.backend_mut(), self.mouse_enabled);
        let _ = self.terminal.show_cursor();
        res
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = self.restore_inner();
    }
}

/// Restores terminal modes cleanly using a global state check (safe to call from panic hooks).
pub fn restore_terminal_best_effort() {
    if !GUARD_ACTIVE.swap(false, Ordering::SeqCst) {
        return;
    }
    let mouse = MOUSE_ACTIVE.swap(false, Ordering::SeqCst);
    let mut stdout = io::stdout();
    let _ = restore_terminal_io(&mut stdout, mouse);
}

fn restore_terminal_io<W: Write>(w: &mut W, mouse: bool) -> io::Result<()> {
    let _ = disable_raw_mode();
    if mouse {
        let _ = execute!(w, DisableMouseCapture);
    }
    let _ = execute!(
        w,
        DisableFocusChange,
        DisableBracketedPaste,
        LeaveAlternateScreen
    );
    w.flush()
}

/// Installs a panic hook that restores the terminal before printing the panic and log path (`§13.10`).
pub fn install_panic_hook(log_path: PathBuf) {
    PANIC_HOOK_INSTALLED.call_once(move || {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal_best_effort();
            prev(info);
            eprintln!(
                "\nbark TUI panicked. Terminal state has been restored.\nCheck daemon logs at: {}",
                log_path.display()
            );
        }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panic_hook_restores_terminal_state_on_forced_panic() {
        let tmp = tempfile::tempdir().unwrap();
        let log_path = tmp.path().join("daemon.log");
        install_panic_hook(log_path);

        // Simulate an active guard without touching the test runner's real TTY,
        // force a panic inside catch_unwind, and confirm GUARD_ACTIVE is cleared.
        GUARD_ACTIVE.store(true, Ordering::SeqCst);
        let res = std::panic::catch_unwind(|| {
            panic!("forced test panic for terminal restoration");
        });
        assert!(res.is_err());
        assert!(!GUARD_ACTIVE.load(Ordering::SeqCst));
    }
}
