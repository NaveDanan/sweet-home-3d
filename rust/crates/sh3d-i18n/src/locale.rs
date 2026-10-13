//! Java-locale services used by Sweet Home 3D outside resource lookup.

use std::cmp::Ordering;

use icu_collator::{
    Collator, CollatorBorrowed,
    options::{CollatorOptions, Strength},
};
use icu_locale_core::Locale;

use crate::jdk::{JdkLocaleOracle, fast_ascii_path};
use crate::{I18nError, LocaleId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateStyle {
    Short,
    Medium,
    Long,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalDateTime {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    /// Sunday is 0, matching the order of Java `DateFormatSymbols` weekdays.
    pub weekday: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl LocalDateTime {
    #[must_use]
    pub const fn date(year: i32, month: u8, day: u8, weekday: u8) -> Self {
        Self {
            year,
            month,
            day,
            weekday,
            hour: 0,
            minute: 0,
            second: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocaleFormats {
    locale: LocaleId,
}

impl LocaleFormats {
    #[must_use]
    pub fn new(locale: LocaleId) -> Self {
        Self { locale }
    }

    #[must_use]
    pub fn locale(&self) -> &LocaleId {
        &self.locale
    }

    #[must_use]
    pub fn format_number(&self, value: f64) -> String {
        self.format_decimal(value, 0, 3, true)
    }

    #[must_use]
    pub fn format_integer(&self, value: i64) -> String {
        group_integer(&value.to_string(), self.symbols().grouping)
    }

    #[must_use]
    pub fn format_percent(&self, value: f64) -> String {
        let number = format_fixed(value * 100.0, 0, 0, false, self.symbols());
        if self.locale.language == "fr" {
            format!("{number} %")
        } else {
            format!("{number}%")
        }
    }

    #[must_use]
    pub fn format_decimal(
        &self,
        value: f64,
        minimum_fraction_digits: usize,
        maximum_fraction_digits: usize,
        grouping: bool,
    ) -> String {
        format_fixed(
            value,
            minimum_fraction_digits,
            maximum_fraction_digits,
            grouping,
            self.symbols(),
        )
    }

    #[must_use]
    pub fn format_date(&self, value: LocalDateTime, style: DateStyle) -> String {
        let language = self.locale.language.as_str();
        match style {
            DateStyle::Short => match language {
                "bg" | "de" | "ru" => {
                    format!(
                        "{:02}.{:02}.{:02}",
                        value.day,
                        value.month,
                        year2(value.year)
                    )
                }
                "cs" => format!("{}.{}.{}", value.day, value.month, year2(value.year)),
                "el" => format!("{}/{}/{}", value.day, value.month, value.year),
                "en" => format!("{}/{}/{}", value.month, value.day, year2(value.year)),
                "es" if self.locale.country.as_deref() == Some("US") => {
                    format!("{}/{}/{}", value.month, value.day, year2(value.year))
                }
                "es" => format!("{}/{}/{}", value.day, value.month, year2(value.year)),
                "fr" | "it" => {
                    format!(
                        "{:02}/{:02}/{:02}",
                        value.day,
                        value.month,
                        year2(value.year)
                    )
                }
                "ja" => format!(
                    "{:02}/{:02}/{:02}",
                    year2(value.year),
                    value.month,
                    value.day
                ),
                "hu" => format!("{}.{:02}.{:02}.", value.year, value.month, value.day),
                "nl" => format!("{}-{}-{}", value.day, value.month, year2(value.year)),
                "pl" => format!(
                    "{:02}-{:02}-{:02}",
                    year2(value.year),
                    value.month,
                    value.day
                ),
                "pt" if self.locale.country.as_deref() == Some("BR") => {
                    format!(
                        "{:02}/{:02}/{:02}",
                        value.day,
                        value.month,
                        year2(value.year)
                    )
                }
                "pt" => format!("{:02}-{:02}-{}", value.day, value.month, value.year),
                "sv" => format!("{}-{:02}-{:02}", value.year, value.month, value.day),
                "vi" => format!("{:02}/{:02}/{}", value.day, value.month, value.year),
                "zh" if self.locale.country.as_deref() == Some("TW") => {
                    format!("{}/{}/{}", value.year, value.month, value.day)
                }
                "zh" => format!("{:02}-{}-{}", year2(value.year), value.month, value.day),
                _ => format!("{}/{}/{}", value.month, value.day, year2(value.year)),
            },
            DateStyle::Medium => match language {
                "bg" | "de" | "ru" => {
                    format!("{:02}.{:02}.{}", value.day, value.month, value.year)
                }
                "cs" => format!("{}.{}.{}", value.day, value.month, value.year),
                "el" => format!(
                    "{} {} {}",
                    value.day,
                    short_month(language, value.month),
                    value.year
                ),
                "en" => format!(
                    "{} {}, {}",
                    short_month(language, value.month),
                    value.day,
                    value.year
                ),
                "es" if self.locale.country.as_deref() == Some("US") => format!(
                    "{} {}, {}",
                    short_month(language, value.month),
                    value.day,
                    value.year
                ),
                "es" => format!(
                    "{} {} {}",
                    value.day,
                    short_month(language, value.month),
                    value.year
                ),
                "fr" => format!(
                    "{} {} {}",
                    value.day,
                    short_month(language, value.month),
                    value.year
                ),
                "it" | "nl" => format!(
                    "{}-{}-{}",
                    value.day,
                    short_month(language, value.month),
                    value.year
                ),
                "ja" => format!("{}/{:02}/{:02}", value.year, value.month, value.day),
                "hu" => format!("{}.{:02}.{:02}.", value.year, value.month, value.day),
                "pl" => format!("{}-{:02}-{:02}", value.year, value.month, value.day),
                "pt" if self.locale.country.as_deref() == Some("BR") => {
                    format!("{:02}/{:02}/{}", value.day, value.month, value.year)
                }
                "pt" => format!(
                    "{}/{}/{}",
                    value.day,
                    short_month(language, value.month),
                    value.year
                ),
                "sv" => format!(
                    "{}-{}-{}",
                    value.year,
                    short_month(language, value.month),
                    value.day
                ),
                "vi" => format!("{:02}-{:02}-{}", value.day, value.month, value.year),
                "zh" if self.locale.country.as_deref() == Some("TW") => {
                    format!("{}/{}/{}", value.year, value.month, value.day)
                }
                "zh" => format!("{}-{}-{}", value.year, value.month, value.day),
                _ => format!("{}/{}/{}", value.month, value.day, value.year),
            },
            DateStyle::Long => self.format_long_date(value),
        }
    }

    #[must_use]
    pub fn format_datetime_short_medium(&self, value: LocalDateTime) -> String {
        let date = self.format_date(value, DateStyle::Short);
        let language = self.locale.language.as_str();
        let time = match language {
            "el" => format!(
                "{}:{:02}:{:02} {}",
                hour12(value.hour),
                value.minute,
                value.second,
                if value.hour < 12 { "πμ" } else { "μμ" }
            ),
            "en" => format!(
                "{}:{:02}:{:02} {}",
                hour12(value.hour),
                value.minute,
                value.second,
                if value.hour < 12 { "AM" } else { "PM" }
            ),
            "es" => format!(
                "{}:{:02}:{:02} {}",
                hour12(value.hour),
                value.minute,
                value.second,
                if value.hour < 12 { "a.m." } else { "p.m." }
            ),
            "it" => format!("{:02}.{:02}.{:02}", value.hour, value.minute, value.second),
            "zh" if self.locale.country.as_deref() == Some("TW") => format!(
                "{} {:02}:{:02}:{:02}",
                if value.hour < 12 { "上午" } else { "下午" },
                hour12(value.hour),
                value.minute,
                value.second
            ),
            _ => format!("{:02}:{:02}:{:02}", value.hour, value.minute, value.second),
        };
        if language == "vi" {
            format!("{time} {date}")
        } else {
            format!("{date} {time}")
        }
    }

    #[must_use]
    pub fn format_java_datetime(&self, value: LocalDateTime, zone: &str) -> String {
        let month = if self.locale.language == "ja" {
            value.month.to_string()
        } else {
            short_month_for_datetime(&self.locale.language, value.month).to_owned()
        };
        format!(
            "{} {} {:02} {:02}:{:02}:{:02} {} {}",
            short_weekday(&self.locale.language, value.weekday),
            month,
            value.day,
            value.hour,
            value.minute,
            value.second,
            zone,
            value.year
        )
    }

    fn format_long_date(&self, value: LocalDateTime) -> String {
        let language = self.locale.language.as_str();
        let month = long_month(language, value.month);
        match language {
            "bg" | "fr" | "it" | "nl" | "pl" => {
                format!("{} {month} {}", value.day, value.year)
            }
            "cs" | "de" => format!("{}. {month} {}", value.day, value.year),
            "el" => format!("{} {month} {}", value.day, value.year),
            "en" => format!("{month} {}, {}", value.day, value.year),
            "es" => format!("{} de {month} de {}", value.day, value.year),
            "ja" => format!("{}/{:02}/{:02}", value.year, value.month, value.day),
            "hu" => format!("{}. {month} {}.", value.year, value.day),
            "pt" | "pt_BR" => format!("{} de {month} de {}", value.day, value.year),
            "ru" => format!("{} {month} {} г.", value.day, value.year),
            "sv" => format!("den {} {month} {}", value.day, value.year),
            "vi" => format!(
                "Ngày {} tháng {} năm {}",
                value.day, value.month, value.year
            ),
            "zh" => format!("{}年{}月{}日", value.year, value.month, value.day),
            _ => format!("{month} {}, {}", value.day, value.year),
        }
    }

    fn symbols(&self) -> NumberSymbols {
        let comma_decimal = matches!(
            self.locale.language.as_str(),
            "bg" | "cs"
                | "de"
                | "el"
                | "fr"
                | "it"
                | "hu"
                | "nl"
                | "pl"
                | "pt"
                | "ru"
                | "sv"
                | "vi"
        ) && !(self.locale.language == "es"
            && self.locale.country.as_deref() == Some("US"));
        if comma_decimal {
            NumberSymbols {
                decimal: ',',
                grouping: if matches!(
                    self.locale.language.as_str(),
                    "bg" | "cs" | "fr" | "hu" | "pl" | "ru" | "sv"
                ) {
                    '\u{a0}'
                } else {
                    '.'
                },
            }
        } else {
            NumberSymbols {
                decimal: '.',
                grouping: ',',
            }
        }
    }
}

/// Locale-sensitive alphabetical ordering for Java's text completions.
pub struct TertiaryCollator(CollatorBorrowed<'static>);

impl TertiaryCollator {
    pub fn new(locale: &LocaleId) -> Result<Self, I18nError> {
        let locale = locale
            .code()
            .replace('_', "-")
            .parse::<Locale>()
            .map_err(|error| I18nError::InvalidLocale(error.to_string()))?;
        let mut options = CollatorOptions::default();
        options.strength = Some(Strength::Tertiary);
        Collator::try_new(locale.into(), options)
            .map(Self)
            .map_err(|error| I18nError::Collation(error.to_string()))
    }

    pub fn compare(&self, left: &str, right: &str) -> Ordering {
        self.0.compare(left, right)
    }
}

pub struct PrimaryCollator {
    inner: CollatorBorrowed<'static>,
    locale: LocaleId,
    language: String,
    jdk_oracle: Option<JdkLocaleOracle>,
}

impl std::fmt::Debug for PrimaryCollator {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("PrimaryCollator")
    }
}

impl PrimaryCollator {
    pub fn new(locale: &LocaleId) -> Result<Self, I18nError> {
        let locale_id = locale.clone();
        let locale = locale
            .code()
            .replace('_', "-")
            .parse::<Locale>()
            .map_err(|error| I18nError::InvalidLocale(error.to_string()))?;
        let mut options = CollatorOptions::default();
        options.strength = Some(Strength::Primary);
        let language = locale.id.language.to_string();
        let inner = Collator::try_new(locale.into(), options)
            .map_err(|error| I18nError::Collation(error.to_string()))?;
        Ok(Self {
            inner,
            locale: locale_id,
            language,
            jdk_oracle: None,
        })
    }

    pub fn new_with_jdk(locale: &LocaleId, jdk_oracle: JdkLocaleOracle) -> Result<Self, I18nError> {
        let mut collator = Self::new(locale)?;
        collator.jdk_oracle = Some(jdk_oracle);
        Ok(collator)
    }

    #[must_use]
    pub fn compare(&self, left: &str, right: &str) -> Ordering {
        if self.jdk_oracle.is_some() {
            return self
                .try_compare(left, right)
                .expect("configured bundled JDK collation service failed");
        }
        self.compare_icu(left, right)
    }

    pub fn try_compare(&self, left: &str, right: &str) -> Result<Ordering, I18nError> {
        let Some(oracle) = &self.jdk_oracle else {
            return Ok(self.compare_icu(left, right));
        };
        if left == right {
            return Ok(Ordering::Equal);
        }
        if fast_ascii_path(&self.locale, left, right) {
            Ok(self.compare_icu(left, right))
        } else {
            oracle.compare(&self.locale, left, right)
        }
    }

    fn compare_icu(&self, left: &str, right: &str) -> Ordering {
        let ordering = self.inner.compare(left, right);
        if ordering != Ordering::Equal || left == right {
            return ordering;
        }
        if self.language != "el"
            && self.language != "ja"
            && self.language != "zh"
            && (Self::contains_greek_diacritic(left) || Self::contains_greek_diacritic(right))
        {
            return left.cmp(right);
        }
        if self.language != "bg"
            && self.language != "ru"
            && (left.contains(['ё', 'Ё']) || right.contains(['ё', 'Ё']))
        {
            return left.cmp(right);
        }
        if matches!(self.language.as_str(), "cs" | "hu" | "pl")
            && (left.contains('ß') || right.contains('ß'))
        {
            return left.cmp(right);
        }
        Ordering::Equal
    }

    fn contains_greek_diacritic(value: &str) -> bool {
        value.chars().any(|character| {
            matches!(
                character,
                'Ά' | 'Έ'
                    | 'Ή'
                    | 'Ί'
                    | 'Ό'
                    | 'Ύ'
                    | 'Ώ'
                    | 'ΐ'
                    | 'ά'
                    | 'έ'
                    | 'ή'
                    | 'ί'
                    | 'ΰ'
                    | 'ύ'
                    | 'ό'
                    | 'ώ'
            )
        })
    }

    #[must_use]
    pub fn equals(&self, left: &str, right: &str) -> bool {
        self.compare(left, right) == Ordering::Equal
    }

    #[must_use]
    pub fn contains(&self, text: &str, criterion: &str) -> bool {
        if criterion.is_empty() {
            return true;
        }
        let boundaries = text
            .char_indices()
            .map(|(index, _)| index)
            .chain(std::iter::once(text.len()))
            .collect::<Vec<_>>();
        for start in 0..boundaries.len().saturating_sub(1) {
            for end in start + 1..boundaries.len() {
                if self.equals(&text[boundaries[start]..boundaries[end]], criterion) {
                    return true;
                }
            }
        }
        false
    }

    #[must_use]
    pub fn matches_all(&self, text: &str, filter: &str) -> bool {
        java_filter_criteria(filter)
            .into_iter()
            .all(|criterion| self.contains(text, criterion))
    }
}

#[derive(Clone, Copy)]
struct NumberSymbols {
    decimal: char,
    grouping: char,
}

fn format_fixed(
    value: f64,
    minimum_fraction_digits: usize,
    maximum_fraction_digits: usize,
    grouping: bool,
    symbols: NumberSymbols,
) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-∞".to_owned()
        } else {
            "∞".to_owned()
        };
    }
    let maximum = maximum_fraction_digits.min(20);
    let mut rendered = format!("{value:.maximum$}");
    if let Some(decimal) = rendered.find('.') {
        while rendered.len() > decimal + 1 + minimum_fraction_digits && rendered.ends_with('0') {
            rendered.pop();
        }
        if rendered.ends_with('.') {
            rendered.pop();
        }
    }
    let (sign, unsigned) = rendered
        .strip_prefix('-')
        .map_or(("", rendered.as_str()), |value| ("-", value));
    let (integer, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let integer = if grouping {
        group_integer(integer, symbols.grouping)
    } else {
        integer.to_owned()
    };
    if fraction.is_empty() {
        format!("{sign}{integer}")
    } else {
        format!("{sign}{integer}{}{fraction}", symbols.decimal)
    }
}

fn group_integer(value: &str, separator: char) -> String {
    let (sign, digits) = value
        .strip_prefix('-')
        .map_or(("", value), |digits| ("-", digits));
    let mut output = String::with_capacity(value.len() + value.len() / 3);
    output.push_str(sign);
    let first = digits.len() % 3;
    if first > 0 {
        output.push_str(&digits[..first]);
    }
    for chunk in digits.as_bytes()[first..].chunks(3) {
        if output.len() > sign.len() {
            output.push(separator);
        }
        output.push_str(std::str::from_utf8(chunk).unwrap_or_default());
    }
    output
}

fn year2(year: i32) -> i32 {
    year.rem_euclid(100)
}

fn hour12(hour: u8) -> u8 {
    match hour % 12 {
        0 => 12,
        value => value,
    }
}

pub(crate) fn java_filter_criteria(value: &str) -> Vec<&str> {
    value
        .split(|character| {
            matches!(
                character,
                ' ' | '\t' | '\n' | '\u{000b}' | '\u{000c}' | '\r'
            ) || character.is_ascii_punctuation()
        })
        .filter(|criterion| !criterion.is_empty())
        .collect()
}

fn month<'a>(values: &'a [&'a str; 12], number: u8) -> &'a str {
    values
        .get(usize::from(number.saturating_sub(1)))
        .copied()
        .unwrap_or("")
}

fn short_month(language: &str, number: u8) -> &'static str {
    match language {
        "de" => month(
            &[
                "Jan", "Feb", "Mär", "Apr", "Mai", "Jun", "Jul", "Aug", "Sep", "Okt", "Nov", "Dez",
            ],
            number,
        ),
        "el" => month(
            &[
                "Ιαν", "Φεβ", "Μαρ", "Απρ", "Μαϊ", "Ιουν", "Ιουλ", "Αυγ", "Σεπ", "Οκτ", "Νοε",
                "Δεκ",
            ],
            number,
        ),
        "en" => month(
            &[
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ],
            number,
        ),
        "es" => month(
            &[
                "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
            ],
            number,
        ),
        "fr" => month(
            &[
                "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.",
                "nov.", "déc.",
            ],
            number,
        ),
        "it" => month(
            &[
                "gen", "feb", "mar", "apr", "mag", "giu", "lug", "ago", "set", "ott", "nov", "dic",
            ],
            number,
        ),
        "nl" => month(
            &[
                "jan", "feb", "mrt", "apr", "mei", "jun", "jul", "aug", "sep", "okt", "nov", "dec",
            ],
            number,
        ),
        "pt" => month(
            &[
                "jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez",
            ],
            number,
        ),
        "sv" => month(
            &[
                "jan", "feb", "mar", "apr", "maj", "jun", "jul", "aug", "sep", "okt", "nov", "dec",
            ],
            number,
        ),
        _ => "",
    }
}

fn long_month(language: &str, number: u8) -> &'static str {
    match language {
        "bg" => month(
            &[
                "Януари",
                "Февруари",
                "Март",
                "Април",
                "Май",
                "Юни",
                "Юли",
                "Август",
                "Септември",
                "Октомври",
                "Ноември",
                "Декември",
            ],
            number,
        ),
        "cs" => month(
            &[
                "ledna",
                "února",
                "března",
                "dubna",
                "května",
                "června",
                "července",
                "srpna",
                "září",
                "října",
                "listopadu",
                "prosince",
            ],
            number,
        ),
        "de" => month(
            &[
                "Januar",
                "Februar",
                "März",
                "April",
                "Mai",
                "Juni",
                "Juli",
                "August",
                "September",
                "Oktober",
                "November",
                "Dezember",
            ],
            number,
        ),
        "el" => month(
            &[
                "Ιανουαρίου",
                "Φεβρουαρίου",
                "Μαρτίου",
                "Απριλίου",
                "Μαΐου",
                "Ιουνίου",
                "Ιουλίου",
                "Αυγούστου",
                "Σεπτεμβρίου",
                "Οκτωβρίου",
                "Νοεμβρίου",
                "Δεκεμβρίου",
            ],
            number,
        ),
        "en" => month(
            &[
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ],
            number,
        ),
        "es" => month(
            &[
                "enero",
                "febrero",
                "marzo",
                "abril",
                "mayo",
                "junio",
                "julio",
                "agosto",
                "septiembre",
                "octubre",
                "noviembre",
                "diciembre",
            ],
            number,
        ),
        "fr" => month(
            &[
                "janvier",
                "février",
                "mars",
                "avril",
                "mai",
                "juin",
                "juillet",
                "août",
                "septembre",
                "octobre",
                "novembre",
                "décembre",
            ],
            number,
        ),
        "it" => month(
            &[
                "gennaio",
                "febbraio",
                "marzo",
                "aprile",
                "maggio",
                "giugno",
                "luglio",
                "agosto",
                "settembre",
                "ottobre",
                "novembre",
                "dicembre",
            ],
            number,
        ),
        "hu" => month(
            &[
                "január",
                "február",
                "március",
                "április",
                "május",
                "június",
                "július",
                "augusztus",
                "szeptember",
                "október",
                "november",
                "december",
            ],
            number,
        ),
        "nl" => month(
            &[
                "januari",
                "februari",
                "maart",
                "april",
                "mei",
                "juni",
                "juli",
                "augustus",
                "september",
                "oktober",
                "november",
                "december",
            ],
            number,
        ),
        "pl" => month(
            &[
                "stycznia",
                "lutego",
                "marca",
                "kwietnia",
                "maja",
                "czerwca",
                "lipca",
                "sierpnia",
                "września",
                "października",
                "listopada",
                "grudnia",
            ],
            number,
        ),
        "pt" => month(
            &[
                "Janeiro",
                "Fevereiro",
                "Março",
                "Abril",
                "Maio",
                "Junho",
                "Julho",
                "Agosto",
                "Setembro",
                "Outubro",
                "Novembro",
                "Dezembro",
            ],
            number,
        ),
        "ru" => month(
            &[
                "января",
                "февраля",
                "марта",
                "апреля",
                "мая",
                "июня",
                "июля",
                "августа",
                "сентября",
                "октября",
                "ноября",
                "декабря",
            ],
            number,
        ),
        "sv" => month(
            &[
                "januari",
                "februari",
                "mars",
                "april",
                "maj",
                "juni",
                "juli",
                "augusti",
                "september",
                "oktober",
                "november",
                "december",
            ],
            number,
        ),
        _ => "",
    }
}

fn short_weekday(language: &str, weekday: u8) -> &'static str {
    let values = match language {
        "bg" => &["Нд", "Пн", "Вт", "Ср", "Чт", "Пт", "Сб"],
        "cs" => &["Ne", "Po", "Út", "St", "Čt", "Pá", "So"],
        "de" => &["So", "Mo", "Di", "Mi", "Do", "Fr", "Sa"],
        "el" => &["Κυρ", "Δευ", "Τρι", "Τετ", "Πεμ", "Παρ", "Σαβ"],
        "en" => &["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
        "es" => &["dom", "lun", "mar", "mié", "jue", "vie", "sáb"],
        "fr" => &["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."],
        "it" => &["dom", "lun", "mar", "mer", "gio", "ven", "sab"],
        "ja" => &["日", "月", "火", "水", "木", "金", "土"],
        "hu" => &["V", "H", "K", "Sze", "Cs", "P", "Szo"],
        "nl" => &["zo", "ma", "di", "wo", "do", "vr", "za"],
        "pl" => &["N", "Pn", "Wt", "Śr", "Cz", "Pt", "So"],
        "pt" => &["Dom", "Seg", "Ter", "Qua", "Qui", "Sex", "Sáb"],
        "ru" => &["Вс", "Пн", "Вт", "Ср", "Чт", "Пт", "Сб"],
        "sv" => &["sö", "må", "ti", "on", "to", "fr", "lö"],
        "vi" => &["CN", "Th 2", "Th 3", "Th 4", "Th 5", "Th 6", "Th 7"],
        "zh" => &[
            "星期日",
            "星期一",
            "星期二",
            "星期三",
            "星期四",
            "星期五",
            "星期六",
        ],
        _ => &["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
    };
    values.get(usize::from(weekday)).copied().unwrap_or("")
}

fn short_month_for_datetime(language: &str, number: u8) -> &'static str {
    match language {
        "bg" => month(
            &[
                "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI", "XII",
            ],
            number,
        ),
        "cs" => month(
            &[
                "Led", "Úno", "Bře", "Dub", "Kvě", "Čer", "Čvc", "Srp", "Zář", "Říj", "Lis", "Pro",
            ],
            number,
        ),
        "hu" => month(
            &[
                "jan.", "febr.", "márc.", "ápr.", "máj.", "jún.", "júl.", "aug.", "szept.", "okt.",
                "nov.", "dec.",
            ],
            number,
        ),
        "pl" => month(
            &[
                "sty", "lut", "mar", "kwi", "maj", "cze", "lip", "sie", "wrz", "paź", "lis", "gru",
            ],
            number,
        ),
        "ru" => month(
            &[
                "янв", "фев", "мар", "апр", "май", "июн", "июл", "авг", "сен", "окт", "ноя", "дек",
            ],
            number,
        ),
        "vi" => month(
            &[
                "thg 1", "thg 2", "thg 3", "thg 4", "thg 5", "thg 6", "thg 7", "thg 8", "thg 9",
                "thg 10", "thg 11", "thg 12",
            ],
            number,
        ),
        "zh" => month(
            &[
                "一月",
                "二月",
                "三月",
                "四月",
                "五月",
                "六月",
                "七月",
                "八月",
                "九月",
                "十月",
                "十一月",
                "十二月",
            ],
            number,
        ),
        _ => short_month(language, number),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_and_date_profiles_match_java_samples() {
        let sample = LocalDateTime {
            year: 2024,
            month: 2,
            day: 29,
            weekday: 4,
            hour: 13,
            minute: 5,
            second: 7,
        };
        let french = LocaleFormats::new(LocaleId::parse("fr_US").unwrap());
        assert_eq!(french.format_number(1_234_567.89), "1\u{a0}234\u{a0}567,89");
        assert_eq!(french.format_percent(0.125), "12 %");
        assert_eq!(
            french.format_date(sample, DateStyle::Long),
            "29 février 2024"
        );
        assert_eq!(
            french.format_java_datetime(sample, "UTC"),
            "jeu. févr. 29 13:05:07 UTC 2024"
        );

        let chinese = LocaleFormats::new(LocaleId::parse("zh_TW").unwrap());
        assert_eq!(
            chinese.format_datetime_short_medium(sample),
            "2024/2/29 下午 01:05:07"
        );
    }

    #[test]
    fn primary_collation_supports_java_style_filtering() {
        let collator = PrimaryCollator::new(&LocaleId::parse("fr").unwrap()).unwrap();
        assert!(collator.equals("resume", "résumé"));
        assert!(collator.contains("Table Résumé", "resume"));
        assert!(collator.matches_all("Table Résumé", "table resume"));
        assert!(collator.matches_all("Table Résumé Wood", "table-resume|wood"));
        assert!(!collator.matches_all("Table Résumé", "chair resume"));
    }
}
