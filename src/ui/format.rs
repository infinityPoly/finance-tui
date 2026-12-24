//! Turning numbers and field names into text.

/// `largest` picks the suffix, so that all labels on an axis share it.
/// The text of a value on an axis, such as "12.5K". `step` is the distance
/// between labels, and decides how many decimals they need.
pub fn format_tick(value: f64, step: f64, largest: f64) -> String {
    let (divisor, suffix) = match largest {
        v if v >= 1e12 => (1e12, "T"),
        v if v >= 1e9 => (1e9, "B"),
        v if v >= 1e6 => (1e6, "M"),
        v if v >= 1e4 => (1e3, "K"),
        _ => (1.0, ""),
    };
    let decimals = (-(step / divisor).log10().floor()).clamp(0.0, 4.0) as usize;
    format!("{:.decimals$}{suffix}", value / divisor)
}

/// Full value with thousands separators and up to 4 decimals.
pub fn format_value(value: f64) -> String {
    let text = format!("{:.4}", value.abs());
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let mut out = String::new();
    if value < 0.0 {
        out.push('-');
    }
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    let fraction = fraction.trim_end_matches('0');
    if !fraction.is_empty() {
        out.push('.');
        out.push_str(fraction);
    }
    out
}

/// Short form for table cells: 67536000000 is "67.54B".
pub fn format_compact(value: f64) -> String {
    let (divisor, suffix) = match value.abs() {
        v if v >= 1e12 => (1e12, "T"),
        v if v >= 1e9 => (1e9, "B"),
        v if v >= 1e6 => (1e6, "M"),
        _ => return format_value(value),
    };
    format!("{:.2}{suffix}", value / divisor)
}

/// Breaks text into lines of at most `width` characters, between words.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line) if line.chars().count() + 1 + word.chars().count() <= width => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.into()),
        }
    }
    lines
}

/// Turns an API field name into a label: "totalRevenue" and "total_revenue"
/// both become "Total revenue".
pub fn humanize(field: &str) -> String {
    let field = field.replace("costofGoods", "costOfGoods"); // the API's spelling
    let chars: Vec<char> = field.chars().collect();
    let mut words: Vec<String> = vec![String::new()];
    for (i, &c) in chars.iter().enumerate() {
        let after_lower = i > 0 && chars[i - 1].is_lowercase();
        if c == '_' || (c.is_uppercase() && after_lower) {
            words.push(String::new());
        }
        if c != '_' {
            words
                .last_mut()
                .expect("never empty")
                .push(c.to_ascii_lowercase());
        }
    }
    let label = words
        .iter()
        .map(|word| match word.as_str() {
            "eps" | "ebit" | "ebitda" => word.to_uppercase(),
            "pe" => "P/E".into(),
            "ps" => "P/S".into(),
            "pb" => "P/B".into(),
            "pct" => "%".into(),
            _ => word.clone(),
        })
        .collect::<Vec<_>>()
        .join(" ");
    let mut rest = label.chars();
    rest.next().map_or(String::new(), |first| {
        first.to_uppercase().chain(rest).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Thousands separators, signs, and suffixes on an axis.
    #[test]
    fn number_formats() {
        assert_eq!(format_value(-1234567.5), "-1,234,567.5");
        assert_eq!(format_value(0.25), "0.25");
        assert_eq!(format_tick(5000.0, 5000.0, 25000.0), "5K");
        assert_eq!(format_tick(12500.0, 500.0, 12500.0), "12.5K");
        assert_eq!(format_tick(4.5, 0.5, 5.0), "4.5");
    }

    /// A word longer than a line stays in one piece.
    #[test]
    fn wrapping_between_words() {
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("a longword b", 4), ["a", "longword", "b"]);
        assert!(wrap("", 4).is_empty());
    }

    /// Short numbers for tables, and field names as people write them.
    #[test]
    fn compact_numbers_and_labels() {
        assert_eq!(format_compact(67_536_000_000.0), "67.54B");
        assert_eq!(format_compact(-1_250_000.0), "-1.25M");
        assert_eq!(format_compact(11.57), "11.57");
        assert_eq!(humanize("totalRevenue"), "Total revenue");
        assert_eq!(humanize("reportedEPS"), "Reported EPS");
        assert_eq!(humanize("pe_ratio"), "P/E ratio");
        assert_eq!(humanize("gross_margin_pct"), "Gross margin %");
        assert_eq!(humanize("eps_growth"), "EPS growth");
        assert_eq!(
            humanize("costofGoodsAndServicesSold"),
            "Cost of goods and services sold"
        );
    }
}
