//! Decimal price handling used by Java's HomeFurnitureController.
//! Keep decimal arithmetic exact at half-unit rounding boundaries.

#[derive(PartialEq)]
struct Decimal {
    negative: bool,
    digits: Vec<u8>,
    scale: i32,
}

impl Decimal {
    fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let negative = text.starts_with('-');
        let text = text.strip_prefix(['+', '-']).unwrap_or(text);
        let (mantissa, exponent) = match text.split_once(['e', 'E']) {
            Some((mantissa, exponent)) => (mantissa, exponent.parse::<i32>().ok()?),
            None => (text, 0),
        };
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let digits: Vec<_> = whole.bytes().chain(fraction.bytes()).collect();
        if digits.is_empty() || digits.len() > 4096 || !digits.iter().all(u8::is_ascii_digit) {
            return None;
        }
        let scale = (fraction.len() as i32).checked_sub(exponent)?;
        if !(-4096..=4096).contains(&scale) {
            return None;
        }
        let first = digits
            .iter()
            .position(|digit| *digit != b'0')
            .unwrap_or(digits.len() - 1);
        let digits = digits[first..].to_vec();
        Some(Self {
            negative: negative && digits != b"0",
            digits,
            scale,
        })
    }

    fn round_half_up(mut self, scale: i32) -> String {
        let shift = scale - self.scale;
        if shift >= 0 {
            self.digits.resize(self.digits.len() + shift as usize, b'0');
        } else {
            let removed = (-shift) as usize;
            let kept = self.digits.len().saturating_sub(removed);
            let round_up = removed <= self.digits.len() && self.digits[kept] >= b'5';
            self.digits.truncate(kept);
            if self.digits.is_empty() {
                self.digits.push(b'0');
            }
            if round_up {
                let mut carry = true;
                for digit in self.digits.iter_mut().rev() {
                    if *digit < b'9' {
                        *digit += 1;
                        carry = false;
                        break;
                    }
                    *digit = b'0';
                }
                if carry {
                    self.digits.insert(0, b'1');
                }
            }
        }
        let first = self
            .digits
            .iter()
            .position(|digit| *digit != b'0')
            .unwrap_or(self.digits.len() - 1);
        self.digits.drain(..first);
        let negative = self.negative && self.digits.iter().any(|digit| *digit != b'0');
        let mut result = String::from_utf8(self.digits).expect("decimal digits are ASCII");
        if scale > 0 {
            let scale = scale as usize;
            if result.len() <= scale {
                result.insert_str(0, &"0".repeat(scale + 1 - result.len()));
            }
            result.insert(result.len() - scale, '.');
        } else if scale < 0 {
            result.push_str(&format!("E+{}", -scale));
        }
        if negative {
            result.insert(0, '-');
        }
        result
    }
}

/// BigDecimal.equals compares both the coefficient and the scale.
pub(crate) fn equal_price(left: &Option<String>, right: &Option<String>) -> bool {
    left == right
        || left
            .as_deref()
            .and_then(Decimal::parse)
            .zip(right.as_deref().and_then(Decimal::parse))
            .is_some_and(|(left, right)| left == right)
}

pub(crate) fn round_price(price: &str, currency: Option<&str>) -> String {
    let scale = currency.and_then(|currency| {
        include_str!("currency_fraction_digits.txt")
            .lines()
            .filter_map(|line| line.split_once('='))
            .find_map(|(code, scale)| {
                (code == currency)
                    .then(|| scale.parse::<i32>().ok())
                    .flatten()
            })
    });
    match (Decimal::parse(price), scale) {
        (Some(price), Some(scale)) => price.round_half_up(scale),
        _ => price.to_owned(),
    }
}

/// Steps optional price/tax text using decimal arithmetic, clamped to zero and
/// `maximum`. Empty or invalid text starts at zero, as in the Java spinner.
pub fn step_optional_decimal(text: &str, step: &str, maximum: &str) -> String {
    let (Some(current), Some(step), Some(maximum)) = (
        Decimal::parse(text),
        Decimal::parse(step),
        Decimal::parse(maximum),
    ) else {
        return "0".into();
    };
    let scale = current.scale.max(step.scale).max(maximum.scale).max(0);
    let coefficient = |value: &Decimal| {
        let mut digits = value.digits.clone();
        digits.resize(digits.len() + (scale - value.scale) as usize, b'0');
        let first = digits
            .iter()
            .position(|digit| *digit != b'0')
            .unwrap_or(digits.len() - 1);
        digits.drain(..first);
        digits
    };
    let mut left = coefficient(&current);
    let mut right = coefficient(&step);
    let maximum_digits = coefficient(&maximum);
    let compare =
        |left: &[u8], right: &[u8]| left.len().cmp(&right.len()).then_with(|| left.cmp(right));
    let same_sign = current.negative == step.negative;
    let negative = if same_sign || compare(&left, &right).is_ge() {
        current.negative
    } else {
        std::mem::swap(&mut left, &mut right);
        step.negative
    };
    if negative {
        return "0".into();
    }
    let length = left.len().max(right.len());
    let mut digits = Vec::with_capacity(length + 1);
    let mut carry = 0_i16;
    for index in 0..length {
        let a = left
            .len()
            .checked_sub(index + 1)
            .map_or(0, |i| i16::from(left[i] - b'0'));
        let b = right
            .len()
            .checked_sub(index + 1)
            .map_or(0, |i| i16::from(right[i] - b'0'));
        let digit = a + if same_sign { b } else { -b } + carry;
        digits.push(digit.rem_euclid(10) as u8 + b'0');
        carry = digit.div_euclid(10);
    }
    if carry > 0 {
        digits.push(carry as u8 + b'0');
    }
    while digits.len() > 1 && digits.last() == Some(&b'0') {
        digits.pop();
    }
    digits.reverse();
    if compare(&digits, &maximum_digits).is_gt() {
        digits = maximum_digits;
    }
    let mut result = Decimal {
        negative: false,
        digits,
        scale,
    }
    .round_half_up(scale);
    if result.contains('.') {
        result = result
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn price_and_tax_steps_preserve_decimal_digits() {
        for (text, step, maximum, expected) in [
            ("1.01", "1", "1000000000", "2.01"),
            ("2.01", "-1", "1000000000", "1.01"),
            ("1.005", "1", "1000000000", "2.005"),
            (
                "0.000000000000000001",
                "1",
                "1000000000",
                "1.000000000000000001",
            ),
            ("20.1", "0.5", "100", "20.6"),
            ("20.6", "-0.5", "100", "20.1"),
            ("0.01", "-1", "1000000000", "0"),
            ("999999999.99", "1", "1000000000", "1000000000"),
            ("99.9", "0.5", "100", "100"),
            ("-0.1", "0.5", "100", "0.4"),
            ("1e-2", "1", "1e9", "1.01"),
            ("0e4", "1", "100", "1"),
            ("", "1", "100", "0"),
            ("invalid", "1", "100", "0"),
        ] {
            assert_eq!(
                step_optional_decimal(text, step, maximum),
                expected,
                "{text} + {step}"
            );
        }
    }

    #[test]
    fn currency_rounding_matches_decimal_half_up() {
        for (price, currency, expected) in [
            ("1.005", "USD", "1.01"),
            ("1.004999999999999999", "EUR", "1.00"),
            ("999999999.995", "USD", "1000000000.00"),
            ("1.5", "JPY", "2"),
            ("1.2345", "KWD", "1.235"),
            ("0.00005", "CLF", "0.0001"),
            ("5e-3", "USD", "0.01"),
            ("5e-4", "USD", "0.00"),
            ("1e3", "USD", "1000.00"),
            ("0e3", "USD", "0.00"),
            (".5", "USD", "0.50"),
            ("15", "XXX", "2E+1"),
            ("1.2345", "INVALID", "1.2345"),
        ] {
            assert_eq!(
                round_price(price, Some(currency)),
                expected,
                "{price} {currency}"
            );
        }
        assert_eq!(round_price("1.005", None), "1.005");
    }

    #[test]
    fn price_equality_preserves_java_decimal_scale() {
        let equal = |left: &str, right: &str| equal_price(&Some(left.into()), &Some(right.into()));
        assert!(equal("001.00", "+1.00"));
        assert!(!equal("1e1", "10e0"));
        assert!(equal("1.0e1", "10"));
        assert!(!equal("1.0", "1.00"));
        assert!(!equal("invalid", "invalid2"));
    }
}
