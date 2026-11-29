//! Calculators and converters. Everything runs locally except the currency
//! converter, which fetches indicative rates.

mod calculator;
pub(crate) mod color;
mod currency;
mod datetime;
mod finance;
mod spreadsheet;
mod units;

use crate::{
    Arcade,
    tool_kit::{check_cancelled, json_result, option_str, single_value},
};
use arcade_contract::{ToolManifest, ToolRequest, ToolResult};
use serde_json::Value;
use std::sync::atomic::AtomicBool;

const INPUT_LIMIT: usize = 128 * 1024;

/// The converter a typed expression is for, read by that converter's own parser (BR-4): `2026-01-01` is Date & Time,
/// `#ff8800` and `rgb(…)` Colour, `kg to lb` and `72 f to c` Units, `100 usd to inr` Currency and `6*7` the
/// Calculator. `None` for anything else, which search ranks by name as usual.
pub(crate) fn typed_expression_tool(query: &str) -> Option<&'static str> {
    let query = query.trim();
    if query.is_empty() || query.len() > 200 {
        return None;
    }
    if datetime::is_date(query) {
        Some("arcade.convert.date-duration")
    } else if color::is_color_literal(query) {
        Some("arcade.convert.color")
    } else if units::is_conversion(query) {
        Some("arcade.convert.units")
    } else if currency::is_conversion(query) {
        Some("arcade.convert.currency")
    } else if calculator::is_expression(query) {
        Some("arcade.convert.calculator")
    } else {
        None
    }
}

/// A quick answer for selected text (Box's `live` card action, `box.answer`): "5 mi" → "5 mi = 8.05 km",
/// "12 USD" → "12 USD = 1,002.84 INR", "6*7" → "6*7 = 42", "2026-12-25" → "Friday, in 26 days". An error when the
/// text is none of these, so a caller shows a plain menu entry instead. Only the currency rates may need the
/// network, and they are kept for six hours.
pub fn quick_answer(text: &str, cancelled: &AtomicBool) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > 120 || text.contains('\n') {
        return Err("Not a quick answer".into());
    }
    let request = ToolRequest {
        tool_id: String::new(),
        inputs: Vec::new(),
        options: Value::Object(Default::default()),
    };
    let headline = |value: Value| {
        value["headline"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| "Not a quick answer".to_owned())
    };
    if units::is_conversion(text) {
        return headline(units::convert(&request, text)?);
    }
    if let Some(target) = units::counterpart(text) {
        return headline(units::convert(&request, &format!("{text} to {target}"))?);
    }
    if currency::is_conversion(text) {
        return headline(currency::convert(&request, text, cancelled)?);
    }
    if let Some((amount, from)) = currency::bare_amount(text) {
        let to = currency::local_target(&from);
        return headline(currency::convert(
            &request,
            &format!("{amount} {from} to {to}"),
            cancelled,
        )?);
    }
    if let Some(answer) = datetime::quick_date(text) {
        return Ok(answer);
    }
    // A sum with a clear operator: "555-1234" or "2020-2021" are not subtractions.
    if text.contains(['+', '*', '/', '^', '×', '÷']) && calculator::is_expression(text) {
        let value = calculator::evaluate(text, false)?;
        if let Some(result) = value["formatted"].as_str() {
            return Ok(format!("{text} = {result}"));
        }
    }
    Err("Not a quick answer".into())
}

pub fn execute(
    manifest: &ToolManifest,
    request: &ToolRequest,
    runtime: &Arcade,
    cancelled: &AtomicBool,
) -> Result<ToolResult, String> {
    check_cancelled(cancelled)?;
    if manifest.id == "arcade.convert.excel-csv" {
        return spreadsheet::convert(manifest, request, runtime, cancelled);
    }
    let text = single_value(request, INPUT_LIMIT)?;
    let (value, mime): (Value, _) = match manifest.id.as_str() {
        "arcade.convert.calculator" => (
            calculator::evaluate(text, option_str(request, "angle", "radians") == "degrees")?,
            "structured/calculation",
        ),
        "arcade.convert.percentage" => (finance::percentage(request)?, "structured/calculation"),
        "arcade.convert.loan" => (finance::loan(request)?, "structured/calculation"),
        "arcade.convert.units" => (units::convert(request, text)?, "structured/quantity"),
        "arcade.convert.currency" => (
            currency::convert(request, text, cancelled)?,
            "structured/currency-amount",
        ),
        "arcade.convert.time-zone" => (datetime::time_zones(request, text)?, "structured/datetime"),
        "arcade.convert.date-duration" => (
            datetime::date_calculator(request, text)?,
            "structured/datetime",
        ),
        "arcade.convert.color" => (color::convert(request, text)?, "structured/color"),
        _ => {
            return Err(format!(
                "No converter executor is registered for {}",
                manifest.id
            ));
        }
    };
    let mut result = json_result(manifest, value, mime);
    if manifest.id == "arcade.convert.currency" {
        result
            .warnings
            .push("Rates are indicative and not suitable for settlement or trading.".into());
    }
    Ok(result)
}

/// A number without trailing zeros or float noise, such as `1.5` or `1024`.
fn format_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{value:.0}")
    } else {
        format!("{value:.10}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    }
}

/// A result as people read it: 12 significant digits without float noise
/// (`333.333333333`, `30.48`), scientific notation below 1e-6 or from 1e15
/// (`1e-12`), and never `0` for a value that isn't zero. The JSON `value`
/// keeps full precision for copying.
pub(crate) fn format_significant(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    let magnitude = value.abs();
    if !(1e-6..1e15).contains(&magnitude) {
        let text = format!("{value:.11e}");
        let (mantissa, exponent) = text.split_once('e').expect("exponent");
        let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
        return format!("{mantissa}e{exponent}");
    }
    let decimals = (11 - magnitude.log10().floor() as i32).max(0) as usize;
    let text = format!("{value:.decimals$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

/// A money amount rounded to cents with thousands separators, such as `12,345.60`.
fn format_money(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    let text = if rounded.fract() == 0.0 {
        format!("{rounded:.0}")
    } else {
        format!("{rounded:.2}")
    };
    let (sign, digits) = text
        .strip_prefix('-')
        .map_or(("", text.as_str()), |rest| ("-", rest));
    let (whole, fraction) = digits
        .split_once('.')
        .map_or((digits, None), |(w, f)| (w, Some(f)));
    let mut grouped = String::with_capacity(whole.len() + whole.len() / 3);
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    match fraction {
        Some(fraction) => format!("{sign}{grouped}.{fraction}"),
        None => format!("{sign}{grouped}"),
    }
}

#[cfg(test)]
mod quick_answer_tests {
    use super::*;

    fn answer(text: &str) -> Result<String, String> {
        quick_answer(text, &AtomicBool::new(false))
    }

    #[test]
    fn quick_answers_for_quantities_sums_and_dates() {
        assert_eq!(answer("5 mi").unwrap(), "5 mi = 8.04672 km");
        assert_eq!(answer(" 5 mi to km ").unwrap(), "5 mi = 8.04672 km");
        assert!(
            answer("72 F").unwrap().ends_with(" C"),
            "{:?}",
            answer("72 F")
        );
        assert!(answer("10 kg").unwrap().ends_with(" lb"));
        assert_eq!(answer("6*7").unwrap(), "6*7 = 42");
        assert!(answer("today").unwrap().ends_with(", today"));
        assert!(answer("tomorrow").unwrap().ends_with(", tomorrow"));
    }

    #[test]
    fn plain_text_gets_no_answer() {
        for text in [
            "hello",
            "",
            "555-1234",
            "2020-2021",
            "100%",
            "see you at 5",
            &"9".repeat(200),
            "5 mi\nmore",
        ] {
            assert!(answer(text).is_err(), "{text:?} got {:?}", answer(text));
        }
    }

    #[test]
    fn bare_amounts_and_the_local_currency() {
        assert_eq!(
            currency::bare_amount("12 USD"),
            Some(("12".into(), "USD".into()))
        );
        assert_eq!(
            currency::bare_amount("usd 12"),
            Some(("12".into(), "USD".into()))
        );
        assert_eq!(
            currency::bare_amount("$1,250.50"),
            Some(("1250.50".into(), "USD".into()))
        );
        assert_eq!(
            currency::bare_amount("₹1,000"),
            Some(("1000".into(), "INR".into()))
        );
        assert_eq!(
            currency::bare_amount("9€"),
            Some(("9".into(), "EUR".into()))
        );
        assert_eq!(currency::bare_amount("12 apples"), None);
        assert_eq!(currency::bare_amount("$"), None);
    }
}
