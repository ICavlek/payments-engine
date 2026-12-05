use std::fmt;
use std::str::FromStr;

use serde::Deserialize;
use thiserror::Error;

const SCALE: i64 = 10_000;
const MAX_DECIMALS: usize = 4;

/// A monetary amount stored as an integer count of 1/10_000 units.
///
/// Parsing only accepts non-negative input, but arithmetic may produce a
/// negative value, for example an available balance after a dispute on a
/// partly withdrawn deposit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Deserialize)]
#[serde(try_from = "String")]
pub struct Amount(i64);

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ParseAmountError {
    #[error("amount is empty")]
    Empty,
    #[error("amount contains invalid characters")]
    InvalidDigits,
    #[error("amount has more than 4 decimal places")]
    TooManyDecimals,
    #[error("amount is too large")]
    Overflow,
}

impl Amount {
    pub const ZERO: Amount = Amount(0);

    pub fn checked_add(self, other: Amount) -> Option<Amount> {
        self.0.checked_add(other.0).map(Amount)
    }

    pub fn checked_sub(self, other: Amount) -> Option<Amount> {
        self.0.checked_sub(other.0).map(Amount)
    }
}

impl FromStr for Amount {
    type Err = ParseAmountError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim();
        if s.is_empty() {
            return Err(ParseAmountError::Empty);
        }

        let (whole, fraction) = s.split_once('.').unwrap_or((s, ""));
        if fraction.len() > MAX_DECIMALS {
            return Err(ParseAmountError::TooManyDecimals);
        }

        let units = format!("{whole}{fraction:0<width$}", width = MAX_DECIMALS);
        let has_digits = !(whole.is_empty() && fraction.is_empty());
        if !has_digits || !units.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ParseAmountError::InvalidDigits);
        }

        units
            .parse()
            .map(Amount)
            .map_err(|_| ParseAmountError::Overflow)
    }
}

impl TryFrom<String> for Amount {
    type Error = ParseAmountError;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        raw.parse()
    }
}

impl fmt::Display for Amount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let units = self.0.unsigned_abs();
        let scale = SCALE.unsigned_abs();
        write!(f, "{sign}{}.{:04}", units / scale, units % scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Result<Amount, ParseAmountError> {
        s.parse()
    }

    #[test]
    fn parses_whole_and_fractional_values() {
        assert_eq!(parse("1"), Ok(Amount(10_000)));
        assert_eq!(parse("1.5"), Ok(Amount(15_000)));
        assert_eq!(parse("0.0001"), Ok(Amount(1)));
        assert_eq!(parse("2.3456"), Ok(Amount(23_456)));
        assert_eq!(parse(".5"), Ok(Amount(5_000)));
        assert_eq!(parse("3."), Ok(Amount(30_000)));
    }

    #[test]
    fn trims_whitespace() {
        assert_eq!(parse("  1.5 "), Ok(Amount(15_000)));
    }

    #[test]
    fn rejects_invalid_input() {
        assert_eq!(parse(""), Err(ParseAmountError::Empty));
        assert_eq!(parse("   "), Err(ParseAmountError::Empty));
        assert_eq!(parse("."), Err(ParseAmountError::InvalidDigits));
        assert_eq!(parse("abc"), Err(ParseAmountError::InvalidDigits));
        assert_eq!(parse("-1.0"), Err(ParseAmountError::InvalidDigits));
        assert_eq!(parse("1.2.3"), Err(ParseAmountError::InvalidDigits));
    }

    #[test]
    fn rejects_more_than_four_decimals() {
        assert_eq!(parse("1.12345"), Err(ParseAmountError::TooManyDecimals));
    }

    #[test]
    fn rejects_overflow() {
        assert_eq!(
            parse("99999999999999999999"),
            Err(ParseAmountError::Overflow)
        );
        assert_eq!(parse("922337203685478"), Err(ParseAmountError::Overflow));
    }

    #[test]
    fn displays_with_four_decimals() {
        assert_eq!(Amount(15_000).to_string(), "1.5000");
        assert_eq!(Amount(1).to_string(), "0.0001");
        assert_eq!(Amount::ZERO.to_string(), "0.0000");
    }

    #[test]
    fn displays_negative_amounts_with_sign() {
        assert_eq!(Amount(-80_000).to_string(), "-8.0000");
        assert_eq!(Amount(-5_000).to_string(), "-0.5000");
        assert_eq!(Amount(-1).to_string(), "-0.0001");
    }

    #[test]
    fn checked_arithmetic() {
        assert_eq!(Amount(5).checked_add(Amount(7)), Some(Amount(12)));
        assert_eq!(Amount(7).checked_sub(Amount(5)), Some(Amount(2)));
        assert_eq!(Amount(i64::MAX).checked_add(Amount(1)), None);
    }
}
