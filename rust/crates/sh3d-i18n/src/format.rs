//! Deterministic subsets of the two formatting systems used by r9047.

use std::borrow::Cow;

use thiserror::Error;

use crate::{LocalDateTime, LocaleFormats, LocaleId};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FormatArg<'a> {
    String(&'a str),
    Integer(i64),
    Float(f64),
    Boolean(bool),
    DateTime(LocalDateTime, &'a str),
}

impl<'a> From<&'a str> for FormatArg<'a> {
    fn from(value: &'a str) -> Self {
        Self::String(value)
    }
}

impl From<i64> for FormatArg<'_> {
    fn from(value: i64) -> Self {
        Self::Integer(value)
    }
}

impl From<f64> for FormatArg<'_> {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl From<bool> for FormatArg<'_> {
    fn from(value: bool) -> Self {
        Self::Boolean(value)
    }
}

impl FormatArg<'_> {
    fn display(self) -> Cow<'static, str> {
        match self {
            Self::String(value) => Cow::Owned(value.to_owned()),
            Self::Integer(value) => Cow::Owned(value.to_string()),
            Self::Float(value) => Cow::Owned(value.to_string()),
            Self::Boolean(value) => Cow::Borrowed(if value { "true" } else { "false" }),
            Self::DateTime(value, zone) => Cow::Owned(format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {zone}",
                value.year, value.month, value.day, value.hour, value.minute, value.second
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatLimits {
    pub max_output_chars: usize,
    pub max_arguments: usize,
}

impl Default for FormatLimits {
    fn default() -> Self {
        Self {
            max_output_chars: 1024 * 1024,
            max_arguments: 128,
        }
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum FormatError {
    #[error("format argument limit exceeded")]
    ArgumentLimit,
    #[error("formatted output limit exceeded")]
    OutputLimit,
    #[error("unterminated format conversion at character {0}")]
    Unterminated(usize),
    #[error("unsupported format conversion %{conversion} at character {offset}")]
    UnsupportedConversion { offset: usize, conversion: char },
    #[error("format argument {index} is missing")]
    MissingArgument { index: usize },
    #[error("format argument {index} has the wrong type for %{conversion}")]
    ArgumentType { index: usize, conversion: char },
    #[error("invalid format syntax at character {0}")]
    InvalidSyntax(usize),
    #[error("unterminated MessageFormat argument at character {0}")]
    UnterminatedMessageArgument(usize),
    #[error("unsupported MessageFormat type or style: {0}")]
    UnsupportedMessageType(String),
}

/// Formats the Java String.format subset used by Sweet Home 3D resource
/// bundles: positional/sequential strings and integers, booleans, fixed-point
/// values, width/precision, sign/zero/left flags, percent, and newline.
pub fn format_printf(
    pattern: &str,
    arguments: &[FormatArg<'_>],
    limits: FormatLimits,
) -> Result<String, FormatError> {
    format_printf_locale(
        pattern,
        arguments,
        limits,
        &LocaleFormats::new(LocaleId {
            language: "en".to_owned(),
            country: Some("US".to_owned()),
        }),
    )
}

/// Formats with the effective Java locale selected by `UserPreferences`.
pub fn format_printf_locale(
    pattern: &str,
    arguments: &[FormatArg<'_>],
    limits: FormatLimits,
    formats: &LocaleFormats,
) -> Result<String, FormatError> {
    if arguments.len() > limits.max_arguments {
        return Err(FormatError::ArgumentLimit);
    }
    let characters = pattern.chars().collect::<Vec<_>>();
    let mut output = String::new();
    let mut output_chars = 0_usize;
    let mut cursor = 0_usize;
    let mut next_argument = 0_usize;
    let mut previous_argument = None;
    while cursor < characters.len() {
        if characters[cursor] != '%' {
            push_checked(&mut output, &mut output_chars, characters[cursor], limits)?;
            cursor += 1;
            continue;
        }
        let start = cursor;
        cursor += 1;
        let Some(&next) = characters.get(cursor) else {
            return Err(FormatError::Unterminated(start));
        };
        if next == '%' || next == 'n' {
            push_checked(
                &mut output,
                &mut output_chars,
                if next == '%' { '%' } else { '\n' },
                limits,
            )?;
            cursor += 1;
            continue;
        }

        let digit_start = cursor;
        while characters.get(cursor).is_some_and(char::is_ascii_digit) {
            cursor += 1;
        }
        let explicit_argument = if cursor > digit_start && characters.get(cursor) == Some(&'$') {
            let index = parse_usize(&characters[digit_start..cursor], start)?;
            cursor += 1;
            Some(
                index
                    .checked_sub(1)
                    .ok_or(FormatError::InvalidSyntax(start))?,
            )
        } else {
            cursor = digit_start;
            None
        };

        let mut left = false;
        let mut zero = false;
        let mut plus = false;
        let mut leading_space = false;
        let mut reuse = false;
        let mut grouping = false;
        let mut parentheses = false;
        while let Some(flag) = characters.get(cursor) {
            match flag {
                '-' => left = true,
                '0' => zero = true,
                '+' => plus = true,
                ' ' => leading_space = true,
                '<' => reuse = true,
                ',' => grouping = true,
                '(' => parentheses = true,
                _ => break,
            }
            cursor += 1;
        }
        let width_start = cursor;
        while characters.get(cursor).is_some_and(char::is_ascii_digit) {
            cursor += 1;
        }
        let width = if cursor > width_start {
            Some(parse_usize(&characters[width_start..cursor], start)?)
        } else {
            None
        };
        let precision = if characters.get(cursor) == Some(&'.') {
            cursor += 1;
            let precision_start = cursor;
            while characters.get(cursor).is_some_and(char::is_ascii_digit) {
                cursor += 1;
            }
            if precision_start == cursor {
                return Err(FormatError::InvalidSyntax(start));
            }
            Some(parse_usize(&characters[precision_start..cursor], start)?)
        } else {
            None
        };
        let conversion = *characters
            .get(cursor)
            .ok_or(FormatError::Unterminated(start))?;
        cursor += 1;
        let date_suffix = if matches!(conversion, 't' | 'T') {
            let suffix = *characters
                .get(cursor)
                .ok_or(FormatError::Unterminated(start))?;
            cursor += 1;
            Some(suffix)
        } else {
            None
        };
        if !matches!(conversion, 's' | 'S' | 'd' | 'f' | 'b' | 'B' | 't' | 'T') {
            return Err(FormatError::UnsupportedConversion {
                offset: start,
                conversion,
            });
        }
        let argument_index = if reuse {
            previous_argument.ok_or(FormatError::InvalidSyntax(start))?
        } else if let Some(index) = explicit_argument {
            index
        } else {
            let index = next_argument;
            next_argument += 1;
            index
        };
        previous_argument = Some(argument_index);
        let argument =
            arguments
                .get(argument_index)
                .copied()
                .ok_or(FormatError::MissingArgument {
                    index: argument_index + 1,
                })?;
        let mut rendered = render_argument(
            argument,
            argument_index,
            conversion,
            date_suffix,
            precision,
            grouping,
            formats,
        )?;
        let negative = rendered.starts_with('-');
        if parentheses
            && matches!(conversion, 'd' | 'f')
            && let Some(unsigned) = rendered.strip_prefix('-')
        {
            rendered = format!("({unsigned})");
        }
        if (plus || leading_space) && matches!(conversion, 'd' | 'f') && !negative {
            rendered.insert(0, if plus { '+' } else { ' ' });
        }
        if matches!(conversion, 'S' | 'B' | 'T') {
            rendered = rendered.to_uppercase();
        }
        apply_width(&mut rendered, width, left, zero && !left);
        push_str_checked(&mut output, &mut output_chars, &rendered, limits)?;
    }
    Ok(output)
}

fn render_argument(
    argument: FormatArg<'_>,
    argument_index: usize,
    conversion: char,
    date_suffix: Option<char>,
    precision: Option<usize>,
    grouping: bool,
    formats: &LocaleFormats,
) -> Result<String, FormatError> {
    match conversion {
        's' | 'S' => {
            let value = argument.display();
            Ok(precision.map_or_else(
                || value.clone().into_owned(),
                |limit| value.chars().take(limit).collect(),
            ))
        }
        'd' => match argument {
            FormatArg::Integer(value) => Ok(if grouping {
                formats.format_integer(value)
            } else {
                value.to_string()
            }),
            _ => Err(FormatError::ArgumentType {
                index: argument_index + 1,
                conversion,
            }),
        },
        'f' => {
            let value = match argument {
                FormatArg::Float(value) => value,
                FormatArg::Integer(value) => value as f64,
                _ => {
                    return Err(FormatError::ArgumentType {
                        index: argument_index + 1,
                        conversion,
                    });
                }
            };
            let precision = precision.unwrap_or(6);
            Ok(formats.format_decimal(value, precision, precision, grouping))
        }
        'b' | 'B' => Ok(match argument {
            FormatArg::Boolean(value) => value.to_string(),
            _ => "true".to_owned(),
        }),
        't' | 'T' => match argument {
            FormatArg::DateTime(value, zone) => {
                render_datetime(value, zone, date_suffix.unwrap_or('c'), formats)
            }
            _ => Err(FormatError::ArgumentType {
                index: argument_index + 1,
                conversion,
            }),
        },
        _ => unreachable!(),
    }
}

fn render_datetime(
    value: LocalDateTime,
    zone: &str,
    suffix: char,
    formats: &LocaleFormats,
) -> Result<String, FormatError> {
    Ok(match suffix {
        'c' => formats.format_java_datetime(value, zone),
        'F' => format!("{:04}-{:02}-{:02}", value.year, value.month, value.day),
        'Y' => format!("{:04}", value.year),
        'y' => format!("{:02}", value.year.rem_euclid(100)),
        'm' => format!("{:02}", value.month),
        'd' => format!("{:02}", value.day),
        'e' => value.day.to_string(),
        'H' => format!("{:02}", value.hour),
        'M' => format!("{:02}", value.minute),
        'S' => format!("{:02}", value.second),
        'R' => format!("{:02}:{:02}", value.hour, value.minute),
        'T' => format!("{:02}:{:02}:{:02}", value.hour, value.minute, value.second),
        'Z' => zone.to_owned(),
        _ => {
            return Err(FormatError::UnsupportedMessageType(format!(
                "date conversion %{suffix}"
            )));
        }
    })
}

fn apply_width(value: &mut String, width: Option<usize>, left: bool, zero: bool) {
    let Some(width) = width else { return };
    let length = value.chars().count();
    if length >= width {
        return;
    }
    let padding = width - length;
    if left {
        value.extend(std::iter::repeat_n(' ', padding));
    } else if zero {
        let sign = value
            .chars()
            .next()
            .filter(|character| matches!(character, '+' | '-' | ' '));
        if let Some(sign) = sign {
            value.remove(0);
            *value = format!("{sign}{}{}", "0".repeat(padding), value);
        } else {
            *value = format!("{}{}", "0".repeat(padding), value);
        }
    } else {
        *value = format!("{}{}", " ".repeat(padding), value);
    }
}

/// Formats the r9047 MessageFormat subset used by LengthUnit bundles.
/// Apostrophe quoting and doubled apostrophes follow Java pattern rules.
pub fn format_message(
    pattern: &str,
    arguments: &[FormatArg<'_>],
    limits: FormatLimits,
) -> Result<String, FormatError> {
    format_message_locale(
        pattern,
        arguments,
        limits,
        &LocaleFormats::new(LocaleId {
            language: "en".to_owned(),
            country: Some("US".to_owned()),
        }),
    )
}

pub fn format_message_locale(
    pattern: &str,
    arguments: &[FormatArg<'_>],
    limits: FormatLimits,
    formats: &LocaleFormats,
) -> Result<String, FormatError> {
    if arguments.len() > limits.max_arguments {
        return Err(FormatError::ArgumentLimit);
    }
    let characters = pattern.chars().collect::<Vec<_>>();
    let mut output = String::new();
    let mut output_chars = 0_usize;
    let mut cursor = 0_usize;
    let mut quoted = false;
    while cursor < characters.len() {
        if characters[cursor] == '\'' {
            if characters.get(cursor + 1) == Some(&'\'') {
                push_checked(&mut output, &mut output_chars, '\'', limits)?;
                cursor += 2;
            } else {
                quoted = !quoted;
                cursor += 1;
            }
            continue;
        }
        if characters[cursor] != '{' || quoted {
            push_checked(&mut output, &mut output_chars, characters[cursor], limits)?;
            cursor += 1;
            continue;
        }
        let start = cursor;
        let Some(relative_end) = characters[cursor + 1..]
            .iter()
            .position(|character| *character == '}')
        else {
            return Err(FormatError::UnterminatedMessageArgument(start));
        };
        let end = cursor + 1 + relative_end;
        let specification = characters[cursor + 1..end].iter().collect::<String>();
        let fields = specification.split(',').map(str::trim).collect::<Vec<_>>();
        let index = fields
            .first()
            .ok_or(FormatError::InvalidSyntax(start))?
            .parse::<usize>()
            .map_err(|_| FormatError::InvalidSyntax(start))?;
        let argument = arguments
            .get(index)
            .copied()
            .ok_or(FormatError::MissingArgument { index: index + 1 })?;
        let rendered = match fields.as_slice() {
            [_] => argument.display().into_owned(),
            [_, "number"] => render_number(argument, index, false, formats)?,
            [_, "number", "integer"] => render_number(argument, index, true, formats)?,
            _ => return Err(FormatError::UnsupportedMessageType(specification)),
        };
        push_str_checked(&mut output, &mut output_chars, &rendered, limits)?;
        cursor = end + 1;
    }
    Ok(output)
}

fn render_number(
    argument: FormatArg<'_>,
    index: usize,
    integer: bool,
    formats: &LocaleFormats,
) -> Result<String, FormatError> {
    match argument {
        FormatArg::Integer(value) => Ok(formats.format_integer(value)),
        FormatArg::Float(value) if integer => Ok(formats.format_decimal(value, 0, 0, true)),
        FormatArg::Float(value) => Ok(formats.format_number(value)),
        _ => Err(FormatError::ArgumentType {
            index: index + 1,
            conversion: 'd',
        }),
    }
}

fn parse_usize(characters: &[char], offset: usize) -> Result<usize, FormatError> {
    characters
        .iter()
        .collect::<String>()
        .parse()
        .map_err(|_| FormatError::InvalidSyntax(offset))
}

fn push_checked(
    output: &mut String,
    output_chars: &mut usize,
    character: char,
    limits: FormatLimits,
) -> Result<(), FormatError> {
    if *output_chars >= limits.max_output_chars {
        return Err(FormatError::OutputLimit);
    }
    output.push(character);
    *output_chars += 1;
    Ok(())
}

fn push_str_checked(
    output: &mut String,
    output_chars: &mut usize,
    value: &str,
    limits: FormatLimits,
) -> Result<(), FormatError> {
    let added = value.chars().count();
    if output_chars.saturating_add(added) > limits.max_output_chars {
        return Err(FormatError::OutputLimit);
    }
    output.push_str(value);
    *output_chars += added;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluralCategory {
    One,
    Few,
    Many,
    Other,
}

/// Deterministic plural category for locales shipped in r9047. This is an
/// additive controller/UI aid; Java ResourceBundle doesn't select plurals.
#[must_use]
pub fn plural_category(locale: &str, value: i64) -> PluralCategory {
    let language = locale
        .split(['-', '_'])
        .next()
        .unwrap_or(locale)
        .to_ascii_lowercase();
    let absolute = value.unsigned_abs();
    let mod10 = absolute % 10;
    let mod100 = absolute % 100;
    match language.as_str() {
        "ja" | "vi" | "zh" => PluralCategory::Other,
        "cs" => match absolute {
            1 => PluralCategory::One,
            2..=4 => PluralCategory::Few,
            _ => PluralCategory::Other,
        },
        "pl" => {
            if absolute == 1 {
                PluralCategory::One
            } else if (2..=4).contains(&mod10) && !(12..=14).contains(&mod100) {
                PluralCategory::Few
            } else {
                PluralCategory::Many
            }
        }
        "ru" => {
            if mod10 == 1 && mod100 != 11 {
                PluralCategory::One
            } else if (2..=4).contains(&mod10) && !(12..=14).contains(&mod100) {
                PluralCategory::Few
            } else {
                PluralCategory::Many
            }
        }
        "fr" => {
            if matches!(absolute, 0 | 1) {
                PluralCategory::One
            } else {
                PluralCategory::Other
            }
        }
        "pt" if locale.replace('-', "_").eq_ignore_ascii_case("pt_BR") => {
            if matches!(absolute, 0 | 1) {
                PluralCategory::One
            } else {
                PluralCategory::Other
            }
        }
        _ if absolute == 1 => PluralCategory::One,
        _ => PluralCategory::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printf_supports_java_bundle_patterns() {
        let limits = FormatLimits::default();
        assert_eq!(
            format_printf(
                "%1$s %2$02d %2$ d %% %n%3$.2f",
                &[
                    FormatArg::String("room"),
                    FormatArg::Integer(7),
                    FormatArg::Float(2.5),
                ],
                limits,
            )
            .unwrap(),
            "room 07  7 % \n2.50"
        );
    }

    #[test]
    fn message_format_supports_length_unit_patterns() {
        assert_eq!(
            format_message(
                "{0,number,integer}''{1,number}\"",
                &[FormatArg::Integer(6), FormatArg::Float(3.5)],
                FormatLimits::default(),
            )
            .unwrap(),
            "6'3.5\""
        );
    }

    #[test]
    fn plural_categories_cover_complex_bundled_languages() {
        assert_eq!(plural_category("ru", 21), PluralCategory::One);
        assert_eq!(plural_category("ru", 12), PluralCategory::Many);
        assert_eq!(plural_category("pl", 24), PluralCategory::Few);
        assert_eq!(plural_category("cs", 3), PluralCategory::Few);
        assert_eq!(plural_category("zh_CN", 1), PluralCategory::Other);
        assert_eq!(plural_category("pt_BR", 0), PluralCategory::One);
    }

    #[test]
    fn formatting_limits_and_types_are_enforced() {
        assert_eq!(
            format_printf("%d", &[FormatArg::String("7")], FormatLimits::default()),
            Err(FormatError::ArgumentType {
                index: 1,
                conversion: 'd'
            })
        );
        assert_eq!(
            format_printf(
                "abcd",
                &[],
                FormatLimits {
                    max_output_chars: 3,
                    max_arguments: 1,
                }
            ),
            Err(FormatError::OutputLimit)
        );
    }
}
