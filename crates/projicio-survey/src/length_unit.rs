use std::str::FromStr;

use crate::Error;

const INTERNATIONAL_FOOT_METRES: f64 = 0.3048;
const US_SURVEY_FOOT_METRES: f64 = 1200.0 / 3937.0;
const SQUARE_FEET_PER_ACRE: f64 = 43_560.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LengthUnit {
    Metre,
    InternationalFoot,
    UsSurveyFoot,
    UsSurveyChain,
    UsSurveyRod,
    Vara { metres: f64 },
}

impl LengthUnit {
    pub fn metres(self) -> f64 {
        match self {
            Self::Metre => 1.0,
            Self::InternationalFoot => INTERNATIONAL_FOOT_METRES,
            Self::UsSurveyFoot => US_SURVEY_FOOT_METRES,
            Self::UsSurveyChain => 66.0 * US_SURVEY_FOOT_METRES,
            Self::UsSurveyRod => 16.5 * US_SURVEY_FOOT_METRES,
            Self::Vara { metres } => metres,
        }
    }

    pub fn is_foot(self) -> bool {
        matches!(self, Self::InternationalFoot | Self::UsSurveyFoot)
    }

    pub fn acres(self, square_units: f64) -> f64 {
        let foot_metres = match self {
            Self::UsSurveyFoot | Self::UsSurveyChain | Self::UsSurveyRod => US_SURVEY_FOOT_METRES,
            Self::Metre | Self::InternationalFoot | Self::Vara { .. } => INTERNATIONAL_FOOT_METRES,
        };
        square_units * (self.metres() / foot_metres).powi(2) / SQUARE_FEET_PER_ACRE
    }
}

impl FromStr for LengthUnit {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        let unknown = || Error::UnknownLengthUnit(text.to_string());
        Ok(match text {
            "metre" => Self::Metre,
            "foot" => Self::InternationalFoot,
            "us-survey-foot" => Self::UsSurveyFoot,
            "chain" => Self::UsSurveyChain,
            "rod" => Self::UsSurveyRod,
            _ => {
                let metres: f64 = text
                    .strip_prefix("vara=")
                    .and_then(|metres| metres.parse().ok())
                    .filter(|metres: &f64| metres.is_finite() && *metres > 0.0)
                    .ok_or_else(unknown)?;
                Self::Vara { metres }
            }
        })
    }
}
