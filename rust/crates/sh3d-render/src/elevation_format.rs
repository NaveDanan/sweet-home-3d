//! Unit-aware formatting for survey and terrain elevations.

use crate::LengthUnitSystem;

/// Formats an elevation stored in centimetres for a plan or drawing label.
pub fn format_elevation(
    absolute_or_relative_cm: f64,
    unit: LengthUnitSystem,
    signed: bool,
) -> String {
    let (value, suffix) = match unit {
        LengthUnitSystem::Metric => (absolute_or_relative_cm / 100.0, ""),
        LengthUnitSystem::Imperial => (absolute_or_relative_cm / 30.48, "'"),
    };
    if signed {
        if value.abs() < 0.005 {
            format!("±0.00{suffix}")
        } else if value > 0.0 {
            format!("+{value:.2}{suffix}")
        } else {
            format!("{value:.2}{suffix}")
        }
    } else {
        format!("{value:.2}{suffix}")
    }
}

pub fn elevation_unit_suffix(unit: LengthUnitSystem) -> &'static str {
    match unit {
        LengthUnitSystem::Metric => "m",
        LengthUnitSystem::Imperial => "ft",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_metric_and_survey_feet_elevations() {
        assert_eq!(
            format_elevation(10_300.0, LengthUnitSystem::Metric, false),
            "103.00"
        );
        assert_eq!(
            format_elevation(10_300.0, LengthUnitSystem::Imperial, false),
            "337.93'"
        );
        assert_eq!(
            format_elevation(23.0, LengthUnitSystem::Metric, true),
            "+0.23"
        );
        assert_eq!(
            format_elevation(-300.0, LengthUnitSystem::Metric, true),
            "-3.00"
        );
        assert_eq!(
            format_elevation(-0.1, LengthUnitSystem::Metric, true),
            "±0.00"
        );
        assert_eq!(elevation_unit_suffix(LengthUnitSystem::Metric), "m");
        assert_eq!(elevation_unit_suffix(LengthUnitSystem::Imperial), "ft");
    }
}
