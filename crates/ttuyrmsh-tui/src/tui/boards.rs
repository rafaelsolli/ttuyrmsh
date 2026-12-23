//! The e-mail and the task lists in boards of their own, as the GUI has
//! them: the e-mail's folders under the chats, the task lists under the
//! agenda (under the e-mail when the agenda is no pane). Each board has its
//! own pick; e and t (in the chat list) or a click go to them, Esc back.

use super::*;
use ratatui::widgets::ListState;

#[derive(Default)]
pub(super) struct Board {
    pub(super) state: ListState,
    pub(super) area: Rect,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Which {
    Mail,
    Tasks,
}

impl App {
    fn board(&mut self, w: Which) -> &mut Board {
        match w {
            Which::Mail => &mut self.mail_board,
            Which::Tasks => &mut self.task_board,
        }
    }

    fn board_rows(&self, w: Which) -> Vec<ListRow> {
        match w {
            Which::Mail => self.mail_rows(),
            Which::Tasks => self.work_rows(),
        }
    }

    /// Whether a board has anything to show.
    pub(super) fn has_board(&self, w: Which) -> bool {
        match w {
            Which::Mail => !self.mail.folders.is_empty(),
            Which::Tasks => !self.work.lists.is_empty(),
        }
    }

    /// A board's height in `room` rows: its rows, at most `share` of it.
    pub(super) fn board_height(&self, w: Which, room: u16, share: f32) -> u16 {
        let want = self.board_rows(w).len() as u16 + 2;
        want.clamp(5, ((room as f32 * share) as u16).max(5))
    }

    pub(super) fn focus_board(&mut self, w: Which) {
        if !self.has_board(w) {
            return;
        }
        let rows = self.board_rows(w).len();
        let b = self.board(w);
        if b.state.selected().is_none_or(|s| s >= rows) {
            b.state.select(Some(0));
        }
        self.focus = match w {
            Which::Mail => Focus::MailBoard,
            Which::Tasks => Focus::TaskBoard,
        };
    }

    pub(super) fn draw_board(&mut self, f: &mut Frame, area: Rect, w: Which) {
        let focused = self.focus == if w == Which::Mail { Focus::MailBoard } else { Focus::TaskBoard };
        let title = match w {
            Which::Mail => " ✉ E-mail ",
            Which::Tasks => " ⚑ Tasks ",
        };
        let block = Block::bordered().title(title).border_style(self.border(focused));
        let inner = block.inner(area);
        f.render_widget(Clear, area);
        f.render_widget(block, area);
        let width = inner.width as usize;
        let dim = Style::new().fg(Color::DarkGray);
        let rows = self.board_rows(w);
        let items: Vec<ListItem> = rows
            .iter()
            .map(|r| match *r {
                ListRow::MailHeader(i) => self.mail_header_item(i, width),
                ListRow::Mail(i, t) => self.mail_item(i, t, width),
                ListRow::WorkHeader(i) => self.work_header_item(i, width),
                ListRow::Work(i, t) => self.work_item(i, t, width),
                _ => ListItem::new(Line::styled("    Nothing here", dim)),
            })
            .collect();
        let n = items.len();
        let list = List::new(items).highlight_style(if focused { Style::new().bg(Color::Rgb(40, 44, 52)).add_modifier(Modifier::BOLD) } else { Style::new() });
        let b = self.board(w);
        b.area = area;
        if b.state.selected().is_some_and(|s| s >= n) {
            b.state.select(n.checked_sub(1));
        }
        f.render_stateful_widget(list, inner, &mut b.state);
    }

    fn open_board_row(&mut self, w: Which) {
        let rows = self.board_rows(w);
        let Some(row) = self.board(w).state.selected().and_then(|s| rows.get(s).copied()) else { return };
        match row {
            ListRow::MailHeader(i) => self.toggle_mail_folder(i),
            ListRow::Mail(i, t) => self.open_mail(i, t),
            ListRow::WorkHeader(i) => self.toggle_work_list(i),
            ListRow::Work(i, t) => self.open_work(i, t),
            _ => {}
        }
    }

    fn move_board(&mut self, w: Which, delta: isize) {
        let n = self.board_rows(w).len();
        if n == 0 {
            return;
        }
        let b = self.board(w);
        let cur = b.state.selected().unwrap_or(0) as isize;
        b.state.select(Some((cur + delta).clamp(0, n as isize - 1) as usize));
    }

    pub(super) fn key_board(&mut self, w: Which, k: KeyEvent) {
        match k.code {
            KeyCode::Down | KeyCode::Char('j') => self.move_board(w, 1),
            KeyCode::Up | KeyCode::Char('k') => self.move_board(w, -1),
            KeyCode::PageDown => self.move_board(w, 10),
            KeyCode::PageUp => self.move_board(w, -10),
            KeyCode::Home | KeyCode::Char('g') => self.board(w).state.select(Some(0)),
            KeyCode::End | KeyCode::Char('G') => self.move_board(w, isize::MAX / 2),
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => self.open_board_row(w),
            KeyCode::Char('e') if w == Which::Tasks => self.focus_board(Which::Mail),
            KeyCode::Char('t') if w == Which::Mail => self.focus_board(Which::Tasks),
            KeyCode::Char('c') => self.focus = Focus::List,
            KeyCode::Char('r') if w == Which::Tasks => {
                self.status = "reading the lists again…".into();
                self.load_work();
            }
            KeyCode::Tab if w == Which::Mail && self.has_board(Which::Tasks) => self.focus_board(Which::Tasks),
            KeyCode::Esc | KeyCode::Tab | KeyCode::Left => self.focus = Focus::List,
            KeyCode::Char('q') => self.quit = true,
            _ => {}
        }
    }

    /// A click in a board: its row picked and opened.
    pub(super) fn click_board(&mut self, w: Which, y: u16) -> bool {
        let area = self.board(w).area;
        if area.is_empty() {
            return false;
        }
        self.focus_board(w);
        let b = self.board(w);
        let row = y.saturating_sub(area.y + 1) as usize + b.state.offset();
        if y > area.y && y + 1 < area.bottom() && row < self.board_rows(w).len() {
            self.board(w).state.select(Some(row));
            self.open_board_row(w);
        }
        true
    }

    pub(super) fn scroll_board(&mut self, w: Which, up: bool) {
        self.move_board(w, if up { -3 } else { 3 });
    }

    /// Which board is at (x, y), if one.
    pub(super) fn board_at(&self, x: u16, y: u16) -> Option<Which> {
        let inside = |r: Rect| x >= r.x && x < r.right() && y >= r.y && y < r.bottom();
        [Which::Mail, Which::Tasks].into_iter().find(|&w| inside(if w == Which::Mail { self.mail_board.area } else { self.task_board.area }))
    }
}
