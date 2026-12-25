//! The form for the inputs of a DCF valuation, which the Fundamentals tab
//! opens.

// ratatui: a `KeyEvent` is a key with its modifiers, such as Ctrl.
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::{assumptions::Input, nav::SearchBox, reports::Reports};

/// The open form.
pub struct InputForm {
    /// The companies that it changes. Several when comparing.
    pub symbols: Vec<String>,
    /// The inputs that it lists.
    pub inputs: &'static [Input],
    /// Index of the selected one.
    pub selected: usize,
    /// The new value being typed, which counts only once it is accepted.
    pub text: SearchBox,
    /// What came of the last key: `Err` if something is wrong.
    pub message: Option<Result<String, String>>,
    /// Whether it was opened for a single input, so that Enter closes it.
    is_quick: bool,
}

impl InputForm {
    /// Opens the form at one of the inputs, or for all of them.
    pub fn new(symbols: Vec<String>, comparing: bool, input: Option<Input>) -> Self {
        let inputs: &'static [Input] = if comparing {
            &Input::SHARED
        } else {
            &Input::ALL
        };
        let selected = input.and_then(|input| inputs.iter().position(|i| *i == input));
        Self {
            symbols,
            inputs,
            selected: selected.unwrap_or(0),
            text: SearchBox::default(),
            message: None,
            is_quick: input.is_some(),
        }
    }

    /// The selected input.
    pub fn input(&self) -> Input {
        self.inputs[self.selected]
    }

    /// Handles a key, and values the companies again if it changed something.
    /// Returns whether the form stays open.
    pub fn on_key(&mut self, key: KeyEvent, reports: &mut Reports) -> bool {
        let input = self.input();
        let is_empty = self.text.query.is_empty();
        let valuations = &mut reports.valuations;
        let last = self.inputs.len() - 1;
        let result = match key.code {
            KeyCode::Esc => return false,
            KeyCode::Enter if is_empty => return false,
            KeyCode::Enter => {
                let accepted = self.accept(reports);
                if accepted.is_ok() && self.is_quick {
                    return false;
                }
                accepted
            }
            // Moving on accepts what was typed, unless there is a problem.
            KeyCode::Up | KeyCode::BackTab => self.accept(reports).map(|()| {
                self.selected = self.selected.checked_sub(1).unwrap_or(last);
            }),
            KeyCode::Down | KeyCode::Tab => self.accept(reports).map(|()| {
                self.selected = (self.selected + 1) % self.inputs.len();
            }),
            KeyCode::Char('A') => {
                self.message = Some(self.set_return_for_all(reports));
                return true;
            }
            KeyCode::Backspace if is_empty => valuations.reset(&self.symbols, input),
            KeyCode::Char(' ') if input.is_switch() => valuations.switch(&self.symbols, input),
            KeyCode::Char(' ') if is_empty => Ok(()),
            _ if input.is_switch() => Ok(()),
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.text.query.clear();
                Ok(())
            }
            _ => {
                self.text.on_key(key);
                Ok(())
            }
        };
        self.message = result.err().map(Err);
        reports.revalue();
        true
    }

    /// Takes over what was typed, if there is anything.
    fn accept(&mut self, reports: &mut Reports) -> Result<(), String> {
        if !self.text.query.is_empty() {
            let (symbols, input) = (&self.symbols, self.input());
            reports.valuations.set(symbols, input, &self.text.query)?;
            self.text.query.clear();
            reports.revalue();
        }
        Ok(())
    }

    /// Makes the return shown the one for all companies.
    fn set_return_for_all(&mut self, reports: &mut Reports) -> Result<String, String> {
        self.accept(reports)?;
        let others = reports.valuations.return_for_all(&self.symbols)?;
        reports.revalue();
        let value = reports.valuations.of("").required_return();
        Ok(if others.is_empty() {
            format!("{value}% is now the return for all stocks")
        } else {
            format!(
                "{value}% is now for all stocks, but {} keep their own",
                others.join(", ")
            )
        })
    }
}
