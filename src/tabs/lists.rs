//! The Lists tab: load a list into the tab that it is for. Also the form that saves
//! what is there as a list, which every tab can open.

use std::path::PathBuf;

// ratatui: keys, a position on the screen, and the selection of a list.
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent},
    layout::Position,
    widgets::ListState,
};

use crate::{
    app::Shared,
    lists::{Kind, List},
    nav::{Focus, SearchBox, clamp_selection, item_at, list_key, move_selection},
    store::{lists::Library, session::LoadedLists},
};

/// What the tabs hold right now, as lists without a name.
pub struct Current {
    pub fred: List,
    pub stocks: List,
    pub etfs: List,
    pub firms: List,
}

impl Current {
    /// What the tab for this kind holds.
    pub fn of(&self, kind: Kind) -> &List {
        match kind {
            Kind::Fred => &self.fred,
            Kind::Stocks => &self.stocks,
            Kind::Etfs => &self.etfs,
            Kind::Firms => &self.firms,
        }
    }
}

/// What the user wants done to a tab.
/// This tab cannot reach the others, so it returns this for `App` to carry out.
pub enum Wanted {
    /// Show a list instead of what is there.
    Load(List),
    /// Add a list to what is there.
    Add(List),
    /// Remove all that is there.
    Clear(Kind),
}

/// What the user must confirm first. `unsaved` says how much would be lost,
/// such as "3 series".
enum Question {
    Replace { list: List, unsaved: String },
    Clear { kind: Kind, unsaved: String },
    Delete { name: String, premade: bool },
}

/// What the user has typed so far in the form that saves a list.
pub struct SaveForm {
    /// What will be saved.
    pub list: List,
    pub name: SearchBox,
    pub description: SearchBox,
    pub on_description: bool,
    /// Whether the list is made of holdings, and not of what a tab shows. Then
    /// saving it does not make it the list of that tab.
    pub from_holdings: bool,
}

/// What saving under a name would do.
pub enum Outcome {
    /// It will work, and this says how.
    Fine(String),
    /// It replaces a list other than the loaded one.
    Warning(String),
    /// It cannot be saved, and this says why.
    Impossible(String),
}

/// The state of the tab, and of the form and questions that other tabs open.
pub struct Lists {
    pub focus: Focus,
    pub library: Library,
    pub list_state: ListState,
    /// Selection in the contents of the selected list.
    pub item_state: ListState,
    pub loaded: LoadedLists,
    pub form: Option<SaveForm>,
    question: Option<Question>,
}

impl Lists {
    /// Opens the lists and selects the first. `path` is the file with the
    /// user's own.
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            focus: Focus::List,
            library: Library::open(path),
            list_state: ListState::default().with_selected(Some(0)),
            item_state: ListState::default(),
            loaded: LoadedLists::default(),
            form: None,
            question: None,
        }
    }

    /// The list that the selection is on.
    pub fn selected(&self) -> Option<&List> {
        let index = self.list_state.selected()?;
        self.library.all().get(index).copied()
    }

    /// The list that was last loaded or saved.
    pub fn loaded(&self, kind: Kind) -> Option<&List> {
        self.library.find(self.loaded.get(kind)?)
    }

    /// Whether this is the list that its tab shows.
    pub fn is_loaded(&self, list: &List) -> bool {
        self.loaded(list.kind())
            .is_some_and(|l| l.is_called(&list.name))
    }

    /// Identifies the selected row, so its text can scroll.
    pub fn selected_id(&self) -> Option<String> {
        let name = &self.selected()?.name;
        Some(match self.focus {
            Focus::Table => format!("{name} {:?}", self.item_state.selected()),
            _ => name.clone(),
        })
    }

    /// Whether the next key answers a question.
    pub fn is_asking(&self) -> bool {
        self.question.is_some()
    }

    /// The question as text for the status line.
    pub fn question(&self) -> Option<String> {
        Some(match self.question.as_ref()? {
            Question::Replace { list, unsaved } => format!(
                "Replace the unsaved {unsaved} in {}? y = yes, a = add to them, other = no",
                list.kind().label()
            ),
            Question::Clear { kind, unsaved } => {
                let place = match kind {
                    Kind::Etfs => "ETFs and Stocks", // which share them
                    kind => kind.label(),
                };
                format!("Clear the unsaved {unsaved} from {place}? y = yes, other = no")
            }
            Question::Delete {
                name,
                premade: true,
            } => format!("Bring back the original \"{name}\" list? y = yes, other = no"),
            Question::Delete { name, .. } => {
                format!("Delete your list \"{name}\"? y = yes, other = no")
            }
        })
    }

    /// Handles the key that answers a question. `take` moves the question out
    /// and leaves `None`, so any key ends it.
    pub fn on_answer(&mut self, code: KeyCode, shared: &mut Shared) -> Option<Wanted> {
        shared.status = "Nothing changed".into();
        match (self.question.take()?, code) {
            (Question::Replace { list, .. }, KeyCode::Char('y')) => Some(Wanted::Load(list)),
            (Question::Replace { list, .. }, KeyCode::Char('a')) => Some(Wanted::Add(list)),
            (Question::Clear { kind, .. }, KeyCode::Char('y')) => Some(Wanted::Clear(kind)),
            (Question::Delete { name, premade }, KeyCode::Char('y')) => {
                shared.status = match self.library.delete(&name) {
                    Ok(()) if premade => format!("\"{name}\" is as it came with the app"),
                    Ok(()) => format!("Deleted the list \"{name}\""),
                    Err(error) => format!("Could not delete it: {error:#}"),
                };
                clamp_selection(&mut self.list_state, self.library.all().len());
                self.item_state = ListState::default();
                None
            }
            _ => None,
        }
    }

    /// Handles a key in this tab. Returns what is to be done to another tab, if
    /// anything.
    pub fn on_key(
        &mut self,
        code: KeyCode,
        current: &Current,
        shared: &mut Shared,
    ) -> Option<Wanted> {
        match code {
            KeyCode::Tab | KeyCode::BackTab => self.switch_focus(),
            KeyCode::Right | KeyCode::Char('l') if self.focus == Focus::List => self.switch_focus(),
            KeyCode::Left | KeyCode::Char('h') | KeyCode::Esc if self.focus == Focus::Table => {
                self.switch_focus();
            }
            KeyCode::Enter => return self.load(current),
            KeyCode::Char('a') => {
                return Some(Wanted::Add(self.selected()?.clone()));
            }
            KeyCode::Char('d') => self.ask_to_delete(shared),
            code if self.focus == Focus::Table => {
                let count = self.selected()?.items().len();
                let page = usize::from(shared.hits.table.height);
                list_key(&mut self.item_state, count, page, code);
            }
            code => {
                let count = self.library.all().len();
                let page = usize::from(shared.hits.list.height);
                let before = self.list_state.selected();
                list_key(&mut self.list_state, count, page, code);
                self.show_from_top(before);
            }
        }
        None
    }

    /// Goes between the lists and the contents of the selected one.
    fn switch_focus(&mut self) {
        if self.focus == Focus::Table {
            self.focus = Focus::List;
            return;
        }
        self.focus = Focus::Table;
        if self.item_state.selected().is_none() {
            self.item_state.select(Some(0));
        }
    }

    /// Goes back to the top of the contents if another list was selected.
    fn show_from_top(&mut self, before: Option<usize>) {
        if self.list_state.selected() != before {
            self.item_state = ListState::default();
        }
    }

    /// Asks first if that would lose something that is in no list.
    /// This is for the selected list. `None` means that nothing is to be done
    /// yet.
    fn load(&mut self, current: &Current) -> Option<Wanted> {
        let list = self.selected()?.clone();
        let Some(unsaved) = self.unsaved(current.of(list.kind())) else {
            return Some(Wanted::Load(list));
        };
        self.question = Some(Question::Replace { list, unsaved });
        None
    }

    /// Asks first if that would lose something that is in no list.
    /// `there` is what the tab holds.
    pub fn clear(&mut self, there: &List) -> Option<Wanted> {
        let kind = there.kind();
        let Some(unsaved) = self.unsaved(there) else {
            return Some(Wanted::Clear(kind));
        };
        self.question = Some(Question::Clear { kind, unsaved });
        None
    }

    /// How much a tab holds, if that is in no list.
    fn unsaved(&self, there: &List) -> Option<String> {
        let count = there.items().len();
        let is_saved = self.library.all().iter().any(|l| l.has_same_items(there));
        (count > 0 && !is_saved).then(|| there.kind().count(count))
    }

    /// Asks before deleting the selected list, if it is the user's own.
    fn ask_to_delete(&mut self, shared: &mut Shared) {
        let Some(name) = self.selected().map(|l| l.name.clone()) else {
            return;
        };
        if self.library.is_own(&name) {
            let premade = self.library.is_premade(&name);
            self.question = Some(Question::Delete { name, premade });
        } else {
            shared.status = "Lists that come with the app cannot be deleted".into();
        }
    }

    /// Clicking a list selects it, and clicking it again loads it.
    pub fn on_click(
        &mut self,
        pos: Position,
        current: &Current,
        shared: &mut Shared,
    ) -> Option<Wanted> {
        if shared.hits.table.contains(pos) {
            self.focus = Focus::Table;
            let count = self.selected()?.items().len();
            if let Some(item) = item_at(shared.hits.table, pos, &self.item_state, count, 1) {
                self.item_state.select(Some(item));
            }
        } else if shared.hits.list.contains(pos) {
            self.focus = Focus::List;
            let count = self.library.all().len();
            let clicked = item_at(shared.hits.list, pos, &self.list_state, count, 1)?;
            if self.list_state.selected() == Some(clicked) {
                return self.load(current);
            }
            self.list_state.select(Some(clicked));
            self.item_state = ListState::default();
        }
        None
    }

    /// Scrolls the panel under the mouse.
    pub fn on_wheel(&mut self, pos: Position, delta: isize, shared: &Shared) {
        if shared.hits.table.contains(pos) {
            let count = self.selected().map_or(0, |l| l.items().len());
            move_selection(&mut self.item_state, count, delta);
        } else if shared.hits.list.contains(pos) {
            let before = self.list_state.selected();
            move_selection(&mut self.list_state, self.library.all().len(), delta);
            self.show_from_top(before);
        }
    }

    /// Opens the form, filled in to overwrite the loaded list. A list that has a
    /// name already, as one made of holdings does, keeps that.
    pub fn open_form(&mut self, list: List, shared: &mut Shared) {
        let kind = list.kind();
        if list.items().is_empty() {
            shared.status = format!("There is nothing in {} to save yet", kind.label());
            return;
        }
        let text = |text: Option<&String>| SearchBox {
            query: text.cloned().unwrap_or_default(),
        };
        let from_holdings = !list.name.is_empty();
        let loaded = if from_holdings {
            Some(&list)
        } else {
            self.loaded(kind)
        };
        self.form = Some(SaveForm {
            name: text(loaded.map(|l| &l.name)),
            description: text(loaded.map(|l| &l.description)),
            on_description: false,
            from_holdings,
            list,
        });
    }

    /// Tells what Enter would do in the form as it is now.
    pub fn outcome(&self, form: &SaveForm) -> Outcome {
        let name = form.name.query.trim();
        let kind = form.list.kind();
        let count = kind.count(form.list.items().len());
        if name.is_empty() {
            return Outcome::Impossible("Type a name for the list".into());
        }
        let Some(old) = self.library.find(name) else {
            return Outcome::Fine(format!("Saves a new list of {count}"));
        };
        let old_count = old.kind().count(old.items().len());
        if old.kind() != kind {
            Outcome::Impossible(format!(
                "\"{}\" is a list for {}; use another name",
                old.name,
                old.kind().label()
            ))
        } else if self.is_loaded(old) {
            Outcome::Fine(format!("Overwrites this list: {old_count} -> {count}"))
        } else {
            Outcome::Warning(format!("Replaces ANOTHER list, which has {old_count}"))
        }
    }

    /// Returns the kind of a list that was saved.
    /// Handles a key while the form is open.
    pub fn on_form_key(&mut self, key: KeyEvent, shared: &mut Shared) -> Option<Kind> {
        let form = self.form.as_mut()?;
        match key.code {
            KeyCode::Esc => {
                self.form = None;
                shared.status = "Nothing saved".into();
            }
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Up | KeyCode::Down => {
                form.on_description = !form.on_description;
            }
            KeyCode::Enter => return self.save(shared),
            _ if form.on_description => {
                form.description.on_key(key);
            }
            _ => {
                form.name.on_key(key);
            }
        }
        None
    }

    /// Saves the list. If that fails, the form stays open so that nothing typed
    /// is lost.
    fn save(&mut self, shared: &mut Shared) -> Option<Kind> {
        let form = self.form.take()?;
        if matches!(self.outcome(&form), Outcome::Impossible(_)) {
            self.form = Some(form); // which says why
            return None;
        }
        let name = form.name.query.trim().to_string();
        let mut list = form.list.clone();
        list.name = name.clone();
        list.description = form.description.query.trim().into();
        let kind = list.kind();
        let count = kind.count(list.items().len());
        if let Err(error) = self.library.save(list) {
            shared.status = format!("Could not save the list: {error:#}");
            self.form = Some(form);
            return None;
        }
        shared.status = format!("Saved \"{name}\" with {count}");
        let position = self.library.all().iter().position(|l| l.is_called(&name));
        self.list_state.select(position);
        self.item_state = ListState::default();
        if form.from_holdings {
            shared.status += ". It is in the Lists tab (F1)";
            return None;
        }
        self.loaded.set(kind, Some(name));
        Some(kind)
    }
}
