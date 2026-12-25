//! What the user can change about the valuation of companies, and the rules for
//! that. `valuation.rs` does the calculation.

use std::collections::BTreeMap;

// serde: saves the changes in the session.
use serde::{Deserialize, Serialize};

use crate::report::number;

/// The yearly return to ask for, in percent, unless the user sets another.
pub const DEFAULT_RETURN: f64 = 9.0;
/// Growth after year ten, in percent. About that of prices, or a little more.
pub const DEFAULT_LONG_GROWTH: f64 = 2.5;
/// How far the return must be above the final growth. Closer together, the
/// value goes towards infinity.
pub const LEAST_GAP: f64 = 1.0;

/// What the user has changed for one company. `None` and `false` stand for the
/// default. Rates are in percent.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Assumptions {
    pub required_return: Option<f64>,
    /// Growth in the first five years.
    pub growth: Option<f64>,
    pub long_growth: Option<f64>,
    /// Start from what the average margin of the last five years gives with
    /// today's sales, and not from the last twelve months.
    pub use_average: bool,
    /// A starting cash flow typed by the user, in the currency of the reports.
    pub amount: Option<f64>,
    /// Do not count pay in shares as a cost.
    pub ignore_share_pay: bool,
}

impl Assumptions {
    /// The return to ask for.
    pub fn required_return(&self) -> f64 {
        self.required_return.unwrap_or(DEFAULT_RETURN)
    }

    /// Growth after year ten.
    pub fn long_growth(&self) -> f64 {
        self.long_growth.unwrap_or(DEFAULT_LONG_GROWTH)
    }

    /// Whether the user changed one of the inputs.
    pub fn is_changed(&self, input: Input) -> bool {
        match input {
            Input::Return => self.required_return.is_some(),
            Input::Growth => self.growth.is_some(),
            Input::LongGrowth => self.long_growth.is_some(),
            Input::CashFlow => self.use_average,
            Input::Amount => self.amount.is_some(),
            Input::SharePay => self.ignore_share_pay,
        }
    }
}

/// One of the inputs that the user can change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Return,
    Growth,
    LongGrowth,
    /// Which cash flow to start from.
    CashFlow,
    Amount,
    SharePay,
}

impl Input {
    /// All of them, in the order of the form.
    pub const ALL: [Input; 6] = [
        Input::Return,
        Input::Growth,
        Input::LongGrowth,
        Input::CashFlow,
        Input::Amount,
        Input::SharePay,
    ];

    /// Those that make sense for several companies at once.
    pub const SHARED: [Input; 4] = [
        Input::Return,
        Input::LongGrowth,
        Input::CashFlow,
        Input::SharePay,
    ];

    /// The name on the screen.
    pub fn label(self) -> &'static str {
        match self {
            Input::Return => "Required return",
            Input::Growth => "Growth, years 1-5",
            Input::LongGrowth => "Growth after year 10",
            Input::CashFlow => "Starting cash flow",
            Input::Amount => "Your own cash flow",
            Input::SharePay => "Pay in shares",
        }
    }

    /// Whether Space changes it, and there is nothing to type.
    pub fn is_switch(self) -> bool {
        matches!(self, Input::CashFlow | Input::SharePay)
    }

    /// The lowest and the highest percentage. `None` if it is not one.
    fn limits(self) -> Option<(f64, f64)> {
        match self {
            Input::Return => Some((3.0, 30.0)),
            Input::Growth => Some((-50.0, 100.0)),
            Input::LongGrowth => Some((0.0, 5.0)),
            Input::CashFlow | Input::Amount | Input::SharePay => None,
        }
    }

    /// What can be done with it, for the bottom of the form.
    pub fn advice(self) -> String {
        match (self, self.limits()) {
            (_, Some((low, high))) => format!("Type a percentage from {low} to {high}"),
            (Input::Amount, _) => "Type an amount for one year, such as 5.2B or 300M".into(),
            _ => "Space switches".into(),
        }
    }

    /// Reads what the user typed. An `Err` says what is wrong with it.
    fn read(self, text: &str) -> Result<f64, String> {
        let text = text.trim().replace(',', "");
        let wrong = || self.advice();
        if let Some((low, high)) = self.limits() {
            let value = number(text.trim_end_matches('%').trim_end()).ok_or_else(wrong)?;
            return Some(value)
                .filter(|v| (low..=high).contains(v))
                .ok_or_else(wrong);
        }
        let (digits, factor) = match text.to_uppercase().chars().last() {
            Some('T') => (&text[..text.len() - 1], 1e12),
            Some('B') => (&text[..text.len() - 1], 1e9),
            Some('M') => (&text[..text.len() - 1], 1e6),
            Some('K') => (&text[..text.len() - 1], 1e3),
            _ => (&text[..], 1.0),
        };
        let value = number(digits.trim_end()).ok_or_else(wrong)? * factor;
        Some(value)
            .filter(|v| *v > 0.0)
            .ok_or_else(|| "The cash flow must be above zero to have a value".into())
    }
}

/// The changes for all companies. A `BTreeMap` is sorted by its keys, so the
/// file always has the same order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Valuations {
    /// The return for all companies without one of their own.
    pub required_return: Option<f64>,
    companies: BTreeMap<String, Assumptions>,
}

impl Valuations {
    /// What the user changed for one company.
    pub fn own(&self, symbol: &str) -> Assumptions {
        self.companies.get(symbol).cloned().unwrap_or_default()
    }

    /// What to use for one company: its own changes, and the return for all.
    pub fn of(&self, symbol: &str) -> Assumptions {
        let mut found = self.own(symbol);
        found.required_return = found.required_return.or(self.required_return);
        found
    }

    /// Sets an input of some companies to what the user typed.
    pub fn set(&mut self, symbols: &[String], input: Input, text: &str) -> Result<(), String> {
        let value = Some(input.read(text)?);
        self.edit(symbols, |assumptions| match input {
            Input::Return => assumptions.required_return = value,
            Input::Growth => assumptions.growth = value,
            Input::LongGrowth => assumptions.long_growth = value,
            Input::Amount => assumptions.amount = value,
            Input::CashFlow | Input::SharePay => {}
        })
    }

    /// Switches an input that has only two settings. If the companies differ,
    /// they all get the opposite of the first.
    pub fn switch(&mut self, symbols: &[String], input: Input) -> Result<(), String> {
        let Some(first) = symbols.first().map(|symbol| self.own(symbol)) else {
            return Ok(());
        };
        self.edit(symbols, |assumptions| match input {
            // An own amount comes before both methods, so give that up first.
            Input::CashFlow if symbols.len() == 1 && first.amount.is_some() => {
                assumptions.amount = None;
            }
            Input::CashFlow => assumptions.use_average = !first.use_average,
            Input::SharePay => assumptions.ignore_share_pay = !first.ignore_share_pay,
            _ => {}
        })
    }

    /// Goes back to the default.
    pub fn reset(&mut self, symbols: &[String], input: Input) -> Result<(), String> {
        self.edit(symbols, |assumptions| match input {
            Input::Return => assumptions.required_return = None,
            Input::Growth => assumptions.growth = None,
            Input::LongGrowth => assumptions.long_growth = None,
            Input::CashFlow => assumptions.use_average = false,
            Input::Amount => assumptions.amount = None,
            Input::SharePay => assumptions.ignore_share_pay = false,
        })
    }

    /// Makes the return of these companies the one for all. Returns which
    /// others keep one of their own.
    pub fn return_for_all(&mut self, symbols: &[String]) -> Result<Vec<String>, String> {
        let mut returns = symbols.iter().map(|symbol| self.of(symbol));
        let Some(value) = returns.next().map(|a| a.required_return()) else {
            return Ok(Vec::new());
        };
        if returns.any(|a| a.required_return() != value) {
            return Err("They have different returns now. Type one first".into());
        }
        let before = self.required_return;
        self.required_return = Some(value).filter(|v| *v != DEFAULT_RETURN);
        if let Err(problem) = self
            .reset(symbols, Input::Return)
            .and_then(|()| self.check())
        {
            self.required_return = before;
            return Err(problem);
        }
        let others = self.companies.iter();
        let others = others.filter(|(_, own)| own.required_return.is_some_and(|r| r != value));
        Ok(others.map(|(symbol, _)| symbol.clone()).collect())
    }

    /// Changes some companies, or nothing if the result would not work.
    fn edit(
        &mut self,
        symbols: &[String],
        change: impl Fn(&mut Assumptions),
    ) -> Result<(), String> {
        let before = self.companies.clone();
        for symbol in symbols {
            change(self.companies.entry(symbol.clone()).or_default());
        }
        self.companies.retain(|_, a| *a != Assumptions::default());
        let result = self.check();
        if result.is_err() {
            self.companies = before;
        }
        result
    }

    /// Whether every return is far enough above the long-term growth.
    fn check(&self) -> Result<(), String> {
        let fits = |a: Assumptions| a.required_return() - a.long_growth() >= LEAST_GAP - 1e-9;
        // The empty name stands for all companies without changes.
        let mut symbols = self.companies.keys().map(String::as_str).chain([""]);
        match symbols.find(|symbol| !fits(self.of(symbol))) {
            None => Ok(()),
            Some(symbol) => {
                let of = match symbol {
                    "" => String::new(),
                    symbol => format!(" of {symbol}"),
                };
                Err(format!(
                    "The return{of} must be {LEAST_GAP} point above the growth after year 10"
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Symbols as the functions want them.
    fn symbols(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    /// Text that people may type, and text that makes no sense.
    #[test]
    fn typed_values() {
        assert_eq!(Input::Return.read(" 10.5 % "), Ok(10.5));
        assert_eq!(Input::Growth.read("-5"), Ok(-5.0));
        assert_eq!(Input::Amount.read("5.2b"), Ok(5.2e9));
        assert_eq!(Input::Amount.read("300 M"), Ok(3e8));
        assert_eq!(Input::Amount.read("1,500,000"), Ok(1.5e6));
        for (input, text) in [
            (Input::Return, "2"),
            (Input::Return, "31"),
            (Input::Return, "nan"),
            (Input::LongGrowth, "6"),
            (Input::Amount, "-1B"),
            (Input::Amount, "B"),
            (Input::Amount, "5é"),
            (Input::Amount, ""),
        ] {
            assert!(input.read(text).is_err(), "{text}");
        }
    }

    /// Changes count for the companies named, and going back leaves nothing.
    #[test]
    fn changing_and_resetting() {
        let mut all = Valuations::default();
        let two = symbols(&["KO", "PEP"]);
        all.set(&two, Input::Return, "8").unwrap();
        all.switch(&two[..1], Input::SharePay).unwrap();
        assert_eq!(all.of("PEP").required_return(), 8.0);
        assert_eq!(all.of("IBM").required_return(), DEFAULT_RETURN);
        assert!(all.of("KO").ignore_share_pay && !all.of("PEP").ignore_share_pay);
        assert!(all.own("KO").is_changed(Input::SharePay));
        all.switch(&two, Input::SharePay).unwrap(); // both as opposed to KO
        assert!(!all.of("KO").ignore_share_pay && !all.of("PEP").ignore_share_pay);

        // An own amount is given up before the method changes.
        all.set(&two[..1], Input::Amount, "5B").unwrap();
        all.switch(&two[..1], Input::CashFlow).unwrap();
        assert_eq!(all.own("KO").amount, None);
        assert!(!all.own("KO").use_average);

        all.reset(&two, Input::Return).unwrap();
        assert_eq!(all, Valuations::default());
    }

    /// A return close to the growth after year ten is refused, whichever of the
    /// two changes, and then nothing changes.
    #[test]
    fn the_return_stays_above_long_term_growth() {
        let mut all = Valuations::default();
        let ko = symbols(&["KO"]);
        assert!(all.set(&ko, Input::Return, "3").is_err()); // 2.5 + 1
        assert_eq!(all, Valuations::default());
        all.set(&ko, Input::LongGrowth, "1").unwrap();
        all.set(&ko, Input::Return, "3").unwrap();
        assert!(all.reset(&ko, Input::LongGrowth).is_err());
        assert_eq!(all.of("KO").long_growth(), 1.0);
        let before = all.clone();
        assert!(all.return_for_all(&ko).is_err()); // too low for the others
        assert_eq!(all, before);
    }

    /// The return for all is only for companies without one of their own.
    #[test]
    fn a_return_for_all() {
        let mut all = Valuations::default();
        all.set(&symbols(&["KO"]), Input::Return, "7").unwrap();
        all.set(&symbols(&["IBM"]), Input::Return, "12").unwrap();
        assert!(all.return_for_all(&symbols(&["KO", "IBM"])).is_err());
        assert_eq!(all.return_for_all(&symbols(&["IBM"])).unwrap(), ["KO"]);
        assert_eq!(all.of("KO").required_return(), 7.0);
        assert_eq!(all.of("IBM").required_return(), 12.0);
        assert_eq!(all.of("PEP").required_return(), 12.0);
        assert!(!all.own("IBM").is_changed(Input::Return));
        // And back to the usual one.
        all.set(&symbols(&["IBM"]), Input::Return, "9").unwrap();
        all.return_for_all(&symbols(&["IBM"])).unwrap();
        assert_eq!(all.required_return, None);
    }
}
