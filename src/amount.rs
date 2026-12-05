use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, de};

const SCALE: i64 = 10_000;
const MAX_DECIMALS: usize = 4;

/// A non-negative monetary amount stored as an integer count of 1/10_000 units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Amount(i64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseAmountError {
    Empty,
    InvalidDigits,
    TooManyDecimals,
    Overflow,
}

impl fmt::Display for ParseAmountError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            Self::Empty => "amount is empty",
            Self::InvalidDigits => "amount contains invalid characters",
            Self::TooManyDecimals => "amount has more than 4 decimal places",
            Self::Overflow => "amount is too large",
        };
        f.write_str(msg)
    }
}

impl std::error::Error for ParseAmountError {}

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
        let all_digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
        if !all_digits(whole) || !all_digits(fraction) || (whole.is_empty() && fraction.is_empty())
        {
            return Err(ParseAmountError::InvalidDigits);
        }

        let whole: i64 = if whole.is_empty() {
            0
        } else {
            whole.parse().map_err(|_| ParseAmountError::Overflow)?
        };
        let fraction: i64 = if fraction.is_empty() {
            0
        } else {
            let padded = format!("{fraction:0<width$}", width = MAX_DECIMALS);
            padded
                .parse()
                .map_err(|_| ParseAmountError::InvalidDigits)?
        };

        whole
            .checked_mul(SCALE)
            .and_then(|w| w.checked_add(fraction))
            .map(Amount)
            .ok_or(ParseAmountError::Overflow)
    }
}

impl<'de> Deserialize<'de> for Amount {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        raw.parse().map_err(de::Error::custom)
    }
}

impl fmt::Display for Amount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{:04}", self.0 / SCALE, self.0 % SCALE)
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
    fn checked_arithmetic() {
        assert_eq!(Amount(5).checked_add(Amount(7)), Some(Amount(12)));
        assert_eq!(Amount(7).checked_sub(Amount(5)), Some(Amount(2)));
        assert_eq!(Amount(i64::MAX).checked_add(Amount(1)), None);
    }
}
