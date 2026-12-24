//! Moving around: focus, the search box, list selection and hit testing.

// ratatui: `KeyEvent` is a key press, `Rect` an area of the screen, and
// `ListState` which row of a list is selected and how far it is scrolled.
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::{Position, Rect},
    widgets::ListState,
};

/// The panel that gets the keys. It has a coloured border.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// The box to type a search in.
    Search,
    /// What a search has found.
    Results,
    /// The tab's own list: plotted series, symbols, or symbols with reports.
    List,
    /// The report table.
    Table,
}

/// The panel `delta` places further on, wrapping round.
pub fn cycle(order: &[Focus], current: Focus, delta: isize) -> Focus {
    let index = order.iter().position(|f| *f == current).unwrap_or(0) as isize;
    order[(index + delta).rem_euclid(order.len() as isize) as usize]
}

/// A line of text that the user can edit. The form for saving lists uses it
/// too.
#[derive(Default)]
pub struct SearchBox {
    pub query: String,
}

/// What a key did in the search box, so that the tab can react.
pub enum SearchKey {
    /// Enter: start the search.
    Submit,
    /// Leave for the panel after it.
    Next,
    /// Leave for the panel before it.
    Previous,
    /// Stay in the box.
    Edited,
}

impl SearchBox {
    /// Handles a key while the user is typing. Ctrl+U clears the text.
    pub fn on_key(&mut self, key: KeyEvent) -> SearchKey {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            if key.code == KeyCode::Char('u') {
                self.query.clear();
            }
            return SearchKey::Edited;
        }
        match key.code {
            KeyCode::Enter => return SearchKey::Submit,
            KeyCode::Esc | KeyCode::Tab | KeyCode::Down => return SearchKey::Next,
            KeyCode::BackTab => return SearchKey::Previous,
            KeyCode::Backspace => {
                self.query.pop();
            }
            KeyCode::Char(c) => self.query.push(c),
            _ => {}
        }
        SearchKey::Edited
    }
}

/// Moves the selection by `delta` rows, but not past either end. Selects the
/// first row if there was none.
pub fn move_selection(state: &mut ListState, len: usize, delta: isize) {
    if len > 0 {
        let next = state
            .selected()
            .map_or(0, |current| current.saturating_add_signed(delta));
        state.select(Some(next.min(len - 1)));
    }
}

/// Moves the selection if `code` is a key for that. `page` is the number of
/// items in view. Returns whether it used the key.
pub fn list_key(state: &mut ListState, len: usize, page: usize, code: KeyCode) -> bool {
    let page = page.saturating_sub(1).max(1) as isize; // one item stays in view
    let delta = match code {
        KeyCode::Up | KeyCode::Char('k') => -1,
        KeyCode::Down | KeyCode::Char('j') => 1,
        KeyCode::PageUp => -page,
        KeyCode::PageDown => page,
        KeyCode::Home => -(len as isize),
        KeyCode::End => len as isize,
        _ => return false,
    };
    move_selection(state, len, delta);
    true
}

/// Keeps the selection valid after the list has shrunk to `len`.
pub fn clamp_selection(state: &mut ListState, len: usize) {
    state.select(
        state
            .selected()
            .zip(len.checked_sub(1))
            .map(|(selected, last)| selected.min(last)),
    );
}

/// The list item under the mouse.
pub fn item_at(
    area: Rect,
    pos: Position,
    state: &ListState,
    len: usize,
    item_height: u16,
) -> Option<usize> {
    if !area.contains(pos) {
        return None;
    }
    let row = (pos.y - area.y) / item_height;
    let index = state.offset() + usize::from(row);
    // A list only draws items that fit whole.
    (row < area.height / item_height && index < len).then_some(index)
}
