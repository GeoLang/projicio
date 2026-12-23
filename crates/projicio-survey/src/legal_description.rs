use std::f64::consts::{FRAC_PI_2, PI};

mod items;

use items::{Item, ItemKind, Items};

use crate::angle::degrees_minutes_seconds_text;
use crate::{
    Course, CurveElements, Direction, Error, LengthUnit, Point, Traverse, Turn, WrittenCourse,
    WrittenValue,
};

#[derive(Debug, Clone, PartialEq)]
pub enum ClauseReading {
    Introduction,
    // the way from the point of commencement to the point of beginning
    TieCourse,
    ListHeading,
    Course(WrittenCourse),
    Unread { reason: String },
    Remark,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DescriptionClause {
    pub text: String,
    pub reading: ClauseReading,
}

struct Segment<'a> {
    text: &'a str,
    // where the words after "thence" or the list number start
    body: usize,
    announced_courses: Option<AnnouncedCourses>,
}

struct AnnouncedCourses {
    count: Option<usize>,
    found: usize,
}

const COUNT_WORDS: [&str; 12] = [
    "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
    "twelve",
];

pub fn read_legal_description(
    text: &str,
    unit: LengthUnit,
) -> Result<Vec<DescriptionClause>, Error> {
    let starts = clause_starts(text);
    let Some(first) = starts.first() else {
        return Err(Error::NoThence);
    };
    let introduction = &text[..first.start];
    let segments = segments(text, &starts);
    let mut clauses = Vec::new();
    if !introduction.trim().is_empty() {
        clauses.push(DescriptionClause {
            text: introduction.to_string(),
            reading: ClauseReading::Introduction,
        });
    }

    let tie_count = tie_clause_count(introduction, &segments);
    let mut curve_ahead = CurveAhead::default();
    for (index, segment) in segments.iter().enumerate() {
        let (clause, remark) = split_remark(segment.text);
        let items = Items::read(clause, segment.body);
        let announced_curve = curve_ahead.for_clause(&items);
        let reading = match &segment.announced_courses {
            Some(AnnouncedCourses {
                count: Some(count),
                found,
            }) if count != found => Err(format!(
                "{count} courses are announced and {found} are numbered"
            )),
            Some(AnnouncedCourses { found: 0, .. }) => {
                Err("courses are announced and none is numbered".to_string())
            }
            Some(_) => Ok(ClauseReading::ListHeading),
            None => read_course(&items, &announced_curve, unit).map(ClauseReading::Course),
        }
        .unwrap_or_else(|reason| ClauseReading::Unread { reason });
        curve_ahead = announced_curve.after(&items);
        clauses.push(DescriptionClause {
            text: clause.to_string(),
            reading: if index < tie_count {
                ClauseReading::TieCourse
            } else {
                reading
            },
        });
        if !remark.is_empty() {
            let items = Items::read(remark, 0);
            clauses.push(DescriptionClause {
                text: remark.to_string(),
                reading: if items.has_direction() && items.has_length() {
                    ClauseReading::Unread {
                        reason: "it has a direction and a distance, and no \"thence\" before them"
                            .to_string(),
                    }
                } else {
                    ClauseReading::Remark
                },
            });
        }
    }
    Ok(clauses)
}

#[derive(Clone, Copy)]
struct ClauseStart {
    start: usize,
    body: usize,
}

fn clause_starts(text: &str) -> Vec<ClauseStart> {
    let items = Items::read(text, 0);
    let is_joining_word = |item: &Item| item.is_word("and") || item.is_word("then");
    items
        .all()
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            if item.is_word("thence") {
                return Some(ClauseStart {
                    start: item.start,
                    body: item.end,
                });
            }
            let follows_semicolon = item.is_punctuation(';');
            let next = items
                .all()
                .get(index + 1..)?
                .iter()
                .find(|item| !is_joining_word(item))?;
            let starts_with_direction = matches!(
                next.kind,
                ItemKind::Direction(_) | ItemKind::BadDirection(_)
            );
            (follows_semicolon && starts_with_direction).then_some(ClauseStart {
                start: item.end,
                body: next.start,
            })
        })
        .collect()
}

fn segments<'a>(text: &'a str, starts: &[ClauseStart]) -> Vec<Segment<'a>> {
    let mut segments = Vec::new();
    for (index, clause) in starts.iter().enumerate() {
        let end = starts.get(index + 1).map_or(text.len(), |next| next.start);
        let clause_text = &text[clause.start..end];
        let body = clause.body - clause.start;
        let Some((heading_end, count)) = announced_courses(clause_text) else {
            segments.push(Segment {
                text: clause_text,
                body,
                announced_courses: None,
            });
            continue;
        };
        let numbered = numbered_starts(clause_text, heading_end);
        let first = numbered
            .first()
            .map_or(clause_text.len(), |item| item.start);
        segments.push(Segment {
            text: &clause_text[..first],
            body,
            announced_courses: Some(AnnouncedCourses {
                count,
                found: numbered.len(),
            }),
        });
        for (index, item) in numbered.iter().enumerate() {
            let end = numbered
                .get(index + 1)
                .map_or(clause_text.len(), |next| next.start);
            segments.push(Segment {
                text: &clause_text[item.start..end],
                body: item.body - item.start,
                announced_courses: None,
            });
        }
    }
    segments
}

fn announced_courses(text: &str) -> Option<(usize, Option<usize>)> {
    let items = Items::read(text, 0);
    let all = items.all();
    let following = all.iter().position(|item| item.is_word("following"))?;
    let courses = following
        + all[following..]
            .iter()
            .position(|item| item.is_word("courses") || item.is_punctuation(':'))
            .filter(|&index| all[following + index].is_word("courses"))?;
    let count = all[following..courses]
        .iter()
        .find_map(|item| match &item.kind {
            ItemKind::Number(number) => Some(number.value as usize),
            ItemKind::Word(word) => COUNT_WORDS
                .iter()
                .position(|count| count == word)
                .map(|index| index + 1),
            _ => None,
        });
    Some((all[courses].end, count))
}

fn numbered_starts(text: &str, from: usize) -> Vec<ClauseStart> {
    let mut starts = Vec::new();
    let mut from = from;
    loop {
        let number = (starts.len() + 1).to_string();
        let next = text[from..].match_indices(&number).find_map(|(offset, _)| {
            let digits = from + offset;
            let end = digits + number.len();
            let mark = text[end..].starts_with(['.', ')']);
            let space = text[end..].chars().nth(1).is_some_and(char::is_whitespace);
            let start = if text[..digits].ends_with('(') {
                digits - 1
            } else {
                digits
            };
            let mut before = text[..start].trim_end();
            for word in ["and", "then"] {
                before = before.strip_suffix(word).unwrap_or(before).trim_end();
            }
            let starts_line = before.ends_with([':', ';', ',', '.']);
            (mark && space && starts_line).then_some(ClauseStart {
                start,
                body: end + 1,
            })
        });
        let Some(next) = next else {
            return starts;
        };
        from = next.body;
        starts.push(next);
    }
}

fn names_the_point_of_beginning(text: &str) -> bool {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|word| word.to_lowercase())
        .collect();
    let text = words.join(" ");
    ["point of beginning", "place of beginning", "p.o.b", "pob"]
        .iter()
        .any(|name| text.contains(name))
}

fn tie_clause_count(introduction: &str, segments: &[Segment]) -> usize {
    let starts_elsewhere = introduction.to_lowercase().contains("commenc")
        && !names_the_point_of_beginning(introduction);
    if !starts_elsewhere {
        return 0;
    }
    segments
        .iter()
        .position(|segment| names_the_point_of_beginning(segment.text))
        .map(|index| index + 1)
        .filter(|&count| count < segments.len())
        .unwrap_or(0)
}

fn split_remark(text: &str) -> (&str, &str) {
    let paragraph_end = text.match_indices('.').find_map(|(offset, _)| {
        let rest = &text[offset + 1..];
        let blank = &rest[..rest.len() - rest.trim_start().len()];
        (blank.matches('\n').count() >= 2).then_some(offset + 1)
    });
    match paragraph_end {
        Some(end) if !text[end..].trim().is_empty() => text.split_at(end),
        _ => (text, ""),
    }
}

#[derive(Default)]
struct CurveAhead {
    turn: Option<Turn>,
    radius: Option<WrittenValue>,
    is_reverse: bool,
    is_nontangent: bool,
    is_already_followed: bool,
}

impl CurveAhead {
    fn for_clause(self, items: &Items) -> Self {
        if self.is_already_followed && !items.continues_a_curve() {
            return Self {
                turn: None,
                radius: None,
                ..self
            };
        }
        self
    }

    fn after(&self, items: &Items) -> Self {
        if !(items.has_word("curve") || items.has_word("curvature")) {
            return Self::default();
        }
        let radius = items.all().iter().enumerate().find_map(|(index, item)| {
            let is_radius = items.label_after(index) == Some(Label::Radius)
                || items.label_before(index) == Some(Label::Radius);
            match &item.kind {
                ItemKind::Length { value, .. } if is_radius => Some(*value),
                _ => None,
            }
        });
        Self {
            turn: items.turn().or(self.turn),
            radius: radius.or(self.radius),
            is_reverse: items.has_word("reverse"),
            is_nontangent: items.is_nontangent(),
            is_already_followed: items.follows_a_curve(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Label {
    Radius,
    CentralAngle,
    Arc,
    Chord,
    Tangent,
}

impl Label {
    fn name(self) -> &'static str {
        match self {
            Self::Radius => "radius",
            Self::CentralAngle => "central angle",
            Self::Arc => "arc",
            Self::Chord => "chord",
            Self::Tangent => "tangent",
        }
    }
}

impl Items<'_> {
    fn is_nontangent(&self) -> bool {
        self.has_word("nontangent")
            || self.all().windows(3).any(|items| {
                let is_negated = items[0].is_word("non") || items[0].is_word("not");
                is_negated && items[1..].iter().any(|item| item.is_word("tangent"))
            })
    }

    fn follows_a_curve(&self) -> bool {
        let Ok(directions) = self.directions() else {
            return true;
        };
        directions.first().is_none_or(|&(direction, _)| {
            self.label_before(direction) == Some(Label::Chord)
                || self.curve_word().is_some_and(|curve| curve < direction)
        })
    }

    fn continues_a_curve(&self) -> bool {
        let all = self.all();
        let is_measure = |item: &Item| {
            matches!(
                item.kind,
                ItemKind::Length { .. } | ItemKind::BadLength(_) | ItemKind::Angle(_)
            )
        };
        let positions = |word: &str| -> Vec<usize> {
            (0..all.len())
                .filter(|&index| all[index].is_word(word))
                .collect()
        };
        let mut curves = positions("curve");
        if curves.is_empty() {
            curves = positions("arc");
            curves.retain(|&arc| {
                !all.get(arc + 1)
                    .is_some_and(|next| next.is_word("distance") || next.is_word("length"))
            });
        }
        let first_measure = all.iter().position(is_measure).unwrap_or(all.len());
        // "a 50 foot radius curve" has its first measure before the curve
        let named_first = curves
            .partition_point(|&curve| curve < first_measure)
            .max(1)
            .min(curves.len());
        !curves.is_empty()
            && curves[..named_first]
                .iter()
                .all(|&curve| self.is_an_earlier_curve(curve))
    }

    fn is_an_earlier_curve(&self, curve: usize) -> bool {
        let is_continuing = ["continue", "continues", "continuing"]
            .iter()
            .any(|word| self.has_word(word));
        self.all()[..curve]
            .iter()
            .rev()
            .take_while(|item| !matches!(item.kind, ItemKind::Punctuation(mark) if mark != '-'))
            .find_map(|item| match &item.kind {
                ItemKind::Word(word) => match word.as_str() {
                    "said" | "aforesaid" | "aforementioned" | "same" => Some(true),
                    // "along the curve of Mill Road" is another curve
                    "the" => Some(is_continuing),
                    "a" | "an" | "another" => Some(false),
                    _ => None,
                },
                _ => None,
            })
            .unwrap_or(false)
    }

    fn curve_word(&self) -> Option<usize> {
        self.all()
            .iter()
            .position(|item| item.is_word("curve") || item.is_word("arc"))
    }

    fn turn(&self) -> Option<Turn> {
        let mut turns = self.all().iter().enumerate().filter_map(|(index, item)| {
            let is_right_of_way = self.all()[index + 1..]
                .iter()
                .filter(|item| !item.is_punctuation('-'))
                .zip(["of", "way"])
                .all(|(item, word)| item.is_word(word));
            if item.is_word("left") {
                Some(Turn::Left)
            } else if item.is_word("right") && !is_right_of_way {
                Some(Turn::Right)
            } else {
                None
            }
        });
        let turn = turns.next()?;
        turns.all(|other| other == turn).then_some(turn)
    }

    fn is_a_width(&self, index: usize) -> bool {
        self.all()[index + 1..]
            .iter()
            .find(|next| !next.is_punctuation('-'))
            .is_some_and(|next| next.is_word("wide"))
    }

    fn label_after(&self, index: usize) -> Option<Label> {
        let next = self
            .all()
            .get(index + 1..)?
            .iter()
            .find(|item| !item.is_word("in"))?;
        next.is_word("radius").then_some(Label::Radius)
    }

    fn label_before(&self, index: usize) -> Option<Label> {
        let all = self.all();
        let mut is_plain_distance = false;
        for (before, item) in all[..index].iter().enumerate().rev() {
            let next_is = |words: &[&str]| words.iter().any(|word| all[before + 1].is_word(word));
            let word = match &item.kind {
                ItemKind::Word(word) => word.as_str(),
                // "a chord that bears N 45° E, a distance of 70.71 feet"
                ItemKind::Direction(_) => {
                    return self
                        .label_before(before)
                        .or(is_plain_distance.then_some(Label::Arc));
                }
                ItemKind::Length { .. } | ItemKind::BadLength(_) | ItemKind::Angle(_) => break,
                _ => continue,
            };
            return Some(match word {
                "radius" => Label::Radius,
                "delta" => Label::CentralAngle,
                "central" if next_is(&["angle"]) => Label::CentralAngle,
                "arc" => Label::Arc,
                "chord" => Label::Chord,
                "tangent" if next_is(&["length", "distance"]) => Label::Tangent,
                "length" | "distance" => {
                    is_plain_distance = true;
                    continue;
                }
                _ => continue,
            });
        }
        is_plain_distance.then_some(Label::Arc)
    }
}

fn read_course(
    items: &Items,
    curve_ahead: &CurveAhead,
    unit: LengthUnit,
) -> Result<WrittenCourse, String> {
    let directions = items.directions()?;
    let written = match (&directions[..], items.curve_word()) {
        ([], None) => return Err("it has no direction".to_string()),
        ([], Some(_)) => read_curve(items, None, curve_ahead, unit)?,
        (&[(index, direction)], _) if items.label_before(index) == Some(Label::Chord) => {
            read_curve(items, Some(direction), curve_ahead, unit)?
        }
        (&[(index, _)], Some(curve_word)) if curve_word < index => {
            return Err("it is a curve, and its direction is not a chord's".to_string());
        }
        (&[(index, direction)], _) => WrittenCourse::Line {
            direction,
            distance: read_line_distance(items, index, unit)?,
        },
        _ => return Err(format!("it has {} directions", directions.len())),
    };
    written.course().map_err(|error| error.to_string())?;
    Ok(written)
}

impl Items<'_> {
    fn directions(&self) -> Result<Vec<(usize, Direction)>, String> {
        let mut directions = Vec::new();
        for (index, item) in self.all().iter().enumerate() {
            let is_due = index > 0 && self.all()[index - 1].is_word("due");
            match &item.kind {
                ItemKind::Direction(direction) => directions.push((index, *direction)),
                ItemKind::BadDirection(reason) => return Err(reason.clone()),
                ItemKind::Word(word) if is_due => {
                    let direction = cardinal(word)
                        .ok_or_else(|| format!("\"due {word}\" is not a direction"))?;
                    directions.push((index, direction));
                }
                _ => {}
            }
        }
        if directions.is_empty()
            && let Some(direction) = self.cardinal_at_the_start()
        {
            directions.push(direction);
        }
        Ok(directions)
    }

    fn cardinal_at_the_start(&self) -> Option<(usize, Direction)> {
        let is_word = |item: &Item| !matches!(item.kind, ItemKind::Punctuation(_));
        let index = self.all().iter().position(is_word)?;
        let ItemKind::Word(word) = &self.all()[index].kind else {
            return None;
        };
        let next = &self.all().get(index + 1)?.kind;
        // "north east", and "north 1/2 of the lot"
        let is_part_of_a_name = match next {
            ItemKind::Word(next) => cardinal(next).is_some() || next == "half" || next == "line",
            ItemKind::Fraction | ItemKind::Number(_) | ItemKind::BadLength(_) => true,
            _ => false,
        };
        (!is_part_of_a_name).then_some((index, cardinal(word)?))
    }
}

fn cardinal(word: &str) -> Option<Direction> {
    let azimuth_radians = match word {
        "north" => 0.0,
        "east" => FRAC_PI_2,
        "south" => PI,
        "west" => 1.5 * PI,
        _ => return None,
    };
    Some(Direction::from_azimuth_radians(azimuth_radians))
}

fn length_in(item: &Item, unit: LengthUnit) -> Result<WrittenValue, String> {
    match &item.kind {
        ItemKind::Length {
            value,
            unit: written_unit,
        } => {
            if !written_unit.is(unit) {
                return Err(format!(
                    "{:?} is not in the unit of the deed",
                    item.text.trim()
                ));
            }
            Ok(*value)
        }
        ItemKind::BadLength(reason) => Err(reason.clone()),
        _ => Err("a length belongs here".to_string()),
    }
}

fn read_line_distance(
    items: &Items,
    direction: usize,
    unit: LengthUnit,
) -> Result<WrittenValue, String> {
    let all = items.all();
    let is_length =
        |item: &Item| matches!(item.kind, ItemKind::Length { .. } | ItemKind::BadLength(_));
    let belongs_to_a_curve = |index: usize| {
        !matches!(items.label_before(index), None | Some(Label::Radius))
            && all[direction..index].iter().any(|item| {
                ["arc", "chord", "central", "delta"]
                    .iter()
                    .any(|word| item.is_word(word))
            })
    };
    if (direction..all.len()).any(|index| {
        let is_measured = is_length(&all[index]) || matches!(all[index].kind, ItemKind::Angle(_));
        is_measured && belongs_to_a_curve(index)
    }) {
        return Err("it has a line and a curve".to_string());
    }

    let follows_distance = |index: usize| {
        all[..index]
            .iter()
            .rev()
            .find(|item| {
                !["of", "about", "approximately"]
                    .iter()
                    .any(|word| item.is_word(word))
            })
            .is_some_and(|item| item.is_word("distance"))
    };
    let follows_direction = |index: usize| {
        index > direction
            && all[direction + 1..index]
                .iter()
                .all(|item| matches!(item.kind, ItemKind::Punctuation(_)) || item.is_word("for"))
    };
    // "100 feet to a pipe, then 50 feet to a stone"
    let follows_separator = |index: usize| {
        let is_separator = |item: &Item| item.is_punctuation(',') || item.is_word("then");
        is_separator(&all[index - 1])
            && !items.is_a_width(index)
            && items.label_before(index) != Some(Label::Radius)
    };
    let candidates: Vec<usize> = (direction + 1..all.len())
        .filter(|&index| is_length(&all[index]))
        .filter(|&index| {
            follows_distance(index) || follows_direction(index) || follows_separator(index)
        })
        .collect();
    match candidates[..] {
        [] => Err("it has no distance".to_string()),
        [index] => length_in(&all[index], unit),
        _ => Err(format!("it has {} distances", candidates.len())),
    }
}

fn read_curve(
    items: &Items,
    chord_direction: Option<Direction>,
    curve_ahead: &CurveAhead,
    unit: LengthUnit,
) -> Result<WrittenCourse, String> {
    let mut elements = CurveElements::default();
    for (index, item) in items.all().iter().enumerate() {
        let label = items.label_after(index).or(items.label_before(index));
        let value = match &item.kind {
            ItemKind::Angle(angle) => {
                if label != Some(Label::CentralAngle) {
                    return Err(format!("{:?} is not a central angle", item.text.trim()));
                }
                angle.clone()?
            }
            ItemKind::Length { .. } | ItemKind::BadLength(_) => {
                if items.is_a_width(index) {
                    continue;
                }
                length_in(item, unit)?
            }
            _ => continue,
        };
        let is_angle = matches!(item.kind, ItemKind::Angle(_));
        let element = match label {
            Some(Label::Radius) => &mut elements.radius,
            Some(Label::CentralAngle) if is_angle => &mut elements.central_angle_radians,
            Some(Label::Arc) => &mut elements.arc_length,
            Some(Label::Chord) => &mut elements.chord_length,
            Some(Label::Tangent) => &mut elements.tangent_length,
            _ => {
                return Err(format!(
                    "{:?} is not named as a part of the curve",
                    item.text.trim()
                ));
            }
        };
        if element.replace(value).is_some() {
            let name = label.map_or("part", Label::name);
            return Err(format!("the curve has a second {name}"));
        }
    }
    let own_turn = items.turn();
    if own_turn.is_none() && (curve_ahead.is_reverse || items.has_word("reverse")) {
        return Err("a reverse curve needs a turn to the left or to the right".to_string());
    }
    let turn = own_turn
        .or(curve_ahead.turn)
        .ok_or("the curve turns neither to the left nor to the right")?;
    elements.radius = elements.radius.or(curve_ahead.radius);
    match chord_direction {
        Some(chord_direction) => Ok(WrittenCourse::Curve {
            elements,
            turn,
            chord_direction,
        }),
        None if curve_ahead.is_nontangent || items.is_nontangent() => {
            Err("a curve that is not tangent needs the direction of its chord".to_string())
        }
        None => Ok(WrittenCourse::TangentCurve { elements, turn }),
    }
}

fn unit_names(unit: LengthUnit) -> (&'static str, String) {
    match unit {
        LengthUnit::Metre => ("meters", "meters".to_string()),
        LengthUnit::InternationalFoot => ("feet", "international feet".to_string()),
        LengthUnit::UsSurveyFoot => ("feet", "US survey feet".to_string()),
        LengthUnit::UsSurveyChain => ("chains", "chains of 66 US survey feet".to_string()),
        LengthUnit::UsSurveyRod => ("rods", "rods of 16.5 US survey feet".to_string()),
        LengthUnit::Vara { metres } => ("varas", format!("varas, each {metres} metre long")),
    }
}

fn direction_words(direction: Direction) -> String {
    let quadrant = direction.quadrant();
    let north_south = if quadrant.north_south == 'N' {
        "North"
    } else {
        "South"
    };
    let east_west = if quadrant.east_west == 'E' {
        "East"
    } else {
        "West"
    };
    let bearing = degrees_minutes_seconds_text(quadrant.bearing_radians, 2, 0);
    format!("{north_south} {bearing} {east_west}")
}

fn with_thousands(number: f64) -> String {
    let digits = format!("{number:.0}");
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn course_words(course: &Course, unit_name: &str) -> String {
    let turn_words = |turn: Turn| match turn {
        Turn::Left => "left",
        Turn::Right => "right",
    };
    match course {
        Course::Line {
            direction,
            distance,
        } => format!(
            "THENCE {}, a distance of {distance:.2} {unit_name}",
            direction_words(*direction)
        ),
        Course::TangentCurve { curve, turn } | Course::Curve { curve, turn, .. } => {
            let (kind, chord) = match course {
                Course::Curve {
                    chord_direction, ..
                } => (
                    "curve",
                    format!(
                        ", the chord of which bears {}, a distance of {:.2} {unit_name}",
                        direction_words(*chord_direction),
                        curve.chord_length()
                    ),
                ),
                _ => ("tangent curve", String::new()),
            };
            format!(
                "THENCE along a {kind} to the {}, having a radius of {:.2} {unit_name} and a central angle of {}, an arc distance of {:.2} {unit_name}{chord}",
                turn_words(*turn),
                curve.radius(),
                degrees_minutes_seconds_text(curve.central_angle_radians(), 2, 0),
                curve.arc_length(),
            )
        }
    }
}

pub fn write_legal_description(courses: &[Course], unit: LengthUnit) -> Result<String, Error> {
    let rounded = courses
        .iter()
        .map(|course| WrittenCourse::rounded_to_seconds_and_hundredths(course)?.course())
        .collect::<Result<Vec<_>, _>>()?;
    let start = Point {
        easting: 0.0,
        northing: 0.0,
    };
    let traverse = Traverse::new(start, rounded, start)?;
    let (unit_name, unit_definition) = unit_names(unit);
    let clauses: Vec<String> = traverse
        .courses()
        .iter()
        .map(|course| course_words(course, unit_name))
        .collect();
    let ending = match traverse.area() {
        _ if !traverse.closes() => ".".to_string(),
        Ok(area) => format!(
            " to the POINT OF BEGINNING, containing {:.2} acres.",
            unit.acres(area)
        ),
        Err(_) => " to the POINT OF BEGINNING.".to_string(),
    };
    let closure = match traverse.closure_ratio() {
        None => "These courses close.".to_string(),
        Some(ratio) if traverse.closes() => format!(
            "These courses close within one part in {}.",
            with_thousands(ratio)
        ),
        Some(ratio) => format!(
            "These courses do not close. Their gap is {:.2} {unit_name}, one part in {} of their length.",
            traverse.misclosure().length(),
            with_thousands(ratio)
        ),
    };
    Ok(format!(
        "BEGINNING at the POINT OF BEGINNING;\n\n{}{ending}\n\n{closure} Distances are in {unit_definition}.\n",
        clauses.join(";\n\n")
    ))
}
