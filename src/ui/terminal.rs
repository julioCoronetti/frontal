use crossterm::cursor::Show;
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
};
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, BeginSynchronizedUpdate, EndSynchronizedUpdate,
    EnterAlternateScreen, LeaveAlternateScreen,
};
use crossterm::{execute, queue};
use ratatui::backend::CrosstermBackend;
use ratatui::{Frame, Terminal};
use std::io::{self, stdout, BufWriter, Stdout, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Once;

use crate::engine::kill_registered_subprocesses;

const STDOUT_BUF_CAPACITY: usize = 64 * 1024;
static PANIC_HOOK_SET: Once = Once::new();
static TERMINAL_RESTORED: AtomicBool = AtomicBool::new(true);

pub struct TerminalGuard {
    terminal: Terminal<CrosstermBackend<BufWriter<Stdout>>>,
}

fn draw_synchronized<W, F>(
    terminal: &mut Terminal<CrosstermBackend<W>>,
    render_fn: F,
) -> io::Result<()>
where
    W: Write,
    F: FnOnce(&mut Frame),
{
    queue!(terminal.backend_mut(), BeginSynchronizedUpdate)?;
    let hide_res = terminal.hide_cursor();
    let draw_res = match hide_res {
        Ok(()) => terminal.draw(render_fn).map(|_| ()),
        Err(err) => Err(err),
    };
    let end_res = execute!(terminal.backend_mut(), EndSynchronizedUpdate);
    draw_res.and(end_res)
}

fn restore_into<W: Write>(out: &mut W) -> io::Result<()> {
    let _ = out.flush();
    let _ = execute!(out, EndSynchronizedUpdate, Show, DisableBracketedPaste);
    let _ = execute!(out, DisableMouseCapture);
    execute!(out, LeaveAlternateScreen)?;
    out.flush()
}

impl TerminalGuard {
    pub fn enter() -> Result<Self, io::Error> {
        install_panic_hook();
        TERMINAL_RESTORED.store(false, Ordering::SeqCst);
        if let Err(err) = enable_raw_mode() {
            TERMINAL_RESTORED.store(true, Ordering::SeqCst);
            return Err(err);
        }
        let mut out = BufWriter::with_capacity(STDOUT_BUF_CAPACITY, stdout());
        if let Err(err) = execute!(
            out,
            EnterAlternateScreen,
            EnableBracketedPaste,
            EnableMouseCapture
        ) {
            restore_terminal_raw();
            return Err(err);
        }
        let backend = CrosstermBackend::new(out);
        match Terminal::new(backend) {
            Ok(terminal) => Ok(Self { terminal }),
            Err(err) => {
                restore_terminal_raw();
                Err(err)
            }
        }
    }

    pub fn draw_frame<F>(&mut self, render_fn: F) -> io::Result<()>
    where
        F: FnOnce(&mut Frame),
    {
        draw_synchronized(&mut self.terminal, render_fn)
    }

    pub fn write_raw_sequences(&mut self, chunks: &[Vec<u8>]) -> io::Result<()> {
        if chunks.is_empty() {
            return Ok(());
        }
        let backend = self.terminal.backend_mut();
        for chunk in chunks {
            Write::write_all(backend, chunk)?;
        }
        Write::flush(backend)
    }

    pub fn restore(&mut self) {
        if !TERMINAL_RESTORED.swap(true, Ordering::SeqCst) {
            let _ = restore_into(self.terminal.backend_mut());
            let _ = disable_raw_mode();
        }
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        self.restore();
    }
}

pub fn restore_terminal_raw() {
    if !TERMINAL_RESTORED.swap(true, Ordering::SeqCst) {
        let mut out = stdout();
        let _ = restore_into(&mut out);
        let _ = disable_raw_mode();
    }
}

pub fn install_panic_hook() {
    PANIC_HOOK_SET.call_once(|| {
        let prev_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |panic_info| {
            restore_terminal_raw();
            kill_registered_subprocesses();
            prev_hook(panic_info);
        }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect;
    use ratatui::widgets::Paragraph;
    use ratatui::{TerminalOptions, Viewport};
    use std::cell::RefCell;
    use std::rc::Rc;

    struct SharedWriter(Rc<RefCell<Vec<u8>>>);

    impl Write for SharedWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn find_seq(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).position(|w| w == needle)
    }

    fn render_into_bytes<F>(render_fn: F) -> io::Result<Vec<u8>>
    where
        F: FnOnce(&mut Frame),
    {
        let out = Rc::new(RefCell::new(Vec::new()));
        let buf = BufWriter::with_capacity(STDOUT_BUF_CAPACITY, SharedWriter(Rc::clone(&out)));
        let backend = CrosstermBackend::new(buf);
        let mut terminal = Terminal::with_options(
            backend,
            TerminalOptions {
                viewport: Viewport::Fixed(Rect::new(0, 0, 40, 10)),
            },
        )?;
        draw_synchronized(&mut terminal, render_fn)?;
        terminal.backend_mut().flush()?;
        let bytes = out.borrow().clone();
        Ok(bytes)
    }

    #[test]
    fn draw_synchronized_wraps_visible_cursor_frame_in_dec_2026() -> io::Result<()> {
        let bytes = render_into_bytes(|f| {
            f.render_widget(Paragraph::new("hello"), f.area());
            f.set_cursor_position((5, 0));
        })?;
        let begin = find_seq(&bytes, b"\x1b[?2026h");
        let hide = find_seq(&bytes, b"\x1b[?25l");
        let show = find_seq(&bytes, b"\x1b[?25h");
        let end = find_seq(&bytes, b"\x1b[?2026l");
        assert!(begin.is_some());
        assert!(hide.is_some());
        assert!(show.is_some());
        assert!(end.is_some());
        assert!(begin < hide);
        assert!(hide < show);
        assert!(show < end);
        Ok(())
    }

    #[test]
    fn draw_synchronized_keeps_cursor_hidden_when_modal_suppresses_position() -> io::Result<()> {
        let bytes = render_into_bytes(|f| {
            f.render_widget(Paragraph::new("modal"), f.area());
        })?;
        let begin = find_seq(&bytes, b"\x1b[?2026h");
        let hide = find_seq(&bytes, b"\x1b[?25l");
        let show = find_seq(&bytes, b"\x1b[?25h");
        let end = find_seq(&bytes, b"\x1b[?2026l");
        assert!(begin.is_some());
        assert!(hide.is_some());
        assert!(show.is_none());
        assert!(end.is_some());
        assert!(begin < hide);
        assert!(hide < end);
        Ok(())
    }

    #[test]
    fn restore_into_emits_teardown_sequences_in_order() -> io::Result<()> {
        let mut bytes = Vec::new();
        restore_into(&mut bytes)?;
        let end_sync = find_seq(&bytes, b"\x1b[?2026l");
        let show = find_seq(&bytes, b"\x1b[?25h");
        let no_paste = find_seq(&bytes, b"\x1b[?2004l");
        let leave_alt = find_seq(&bytes, b"\x1b[?1049l");
        assert!(end_sync.is_some());
        assert!(show.is_some());
        assert!(no_paste.is_some());
        assert!(leave_alt.is_some());
        assert!(end_sync < show);
        assert!(show < no_paste);
        assert!(no_paste < leave_alt);
        Ok(())
    }
}
