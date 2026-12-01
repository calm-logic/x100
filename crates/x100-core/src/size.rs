//! A task's size: an estimate from 1 to 5 of how much work it is, how uncertain, how much
//! back-and-forth it will need and how much it depends on others. Set when a task is raised or
//! delegated, changeable by its delegator or the builder, and kept beside what actually happened
//! (turns, send-backs, time to Done) so routing and staffing can learn from it later.
//!
//! The five meanings live here and nowhere else: the tool descriptions, the agents' guidance and
//! every refusal quote them, so the scale reads the same everywhere.

use std::fmt;

use serde::{Deserialize, Serialize};

/// The smallest and the largest size.
pub const SIZE_MIN: u8 = 1;
pub const SIZE_MAX: u8 = 5;

/// One size from 1 to 5. A value outside the scale cannot be made, read or stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "i64", into = "u8")]
pub struct Size(u8);

impl Size {
    pub fn new(n: u8) -> Result<Size, OutOfScale> {
        if (SIZE_MIN..=SIZE_MAX).contains(&n) {
            Ok(Size(n))
        } else {
            Err(OutOfScale(i64::from(n)))
        }
    }

    pub fn get(self) -> u8 {
        self.0
    }

    /// The name of this size on the scale: "Very simple", "Simple", "Medium", "Complex" or "Very
    /// complex".
    pub fn name(self) -> &'static str {
        MEANINGS[usize::from(self.0 - SIZE_MIN)].1
    }

    /// What this size means, in one line.
    pub fn meaning(self) -> &'static str {
        MEANINGS[usize::from(self.0 - SIZE_MIN)].2
    }

    /// The badge a list shows: "S3".
    pub fn badge(self) -> String {
        format!("S{}", self.0)
    }

    /// The size in words for a sentence: "3 (Medium)".
    pub fn words(self) -> String {
        format!("{} ({})", self.0, self.name())
    }
}

impl fmt::Display for Size {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl From<Size> for u8 {
    fn from(s: Size) -> u8 {
        s.0
    }
}

impl TryFrom<u8> for Size {
    type Error = OutOfScale;

    fn try_from(n: u8) -> Result<Size, OutOfScale> {
        Size::new(n)
    }
}

impl TryFrom<i64> for Size {
    type Error = OutOfScale;

    fn try_from(n: i64) -> Result<Size, OutOfScale> {
        u8::try_from(n)
            .map_err(|_| OutOfScale(n))
            .and_then(Size::new)
    }
}

/// A number that is not a size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{}", out_of_scale_words(*.0))]
pub struct OutOfScale(pub i64);

fn out_of_scale_words(n: i64) -> String {
    format!(
        "{n} is not a size: a size is a whole number from {SIZE_MIN} to {SIZE_MAX}. The scale:\n{}",
        scale()
    )
}

/// The scale is written once, here, as the rows of a table that both the array of meanings and
/// the text agents read are made from, so the two cannot differ.
macro_rules! scale {
    ($what:literal; $(($n:literal, $name:literal, $meaning:literal)),+ $(,)?) => {
        /// The five sizes: the number, its name and what it means, in one line each. The wording
        /// is the owner's (PRD-115).
        pub const MEANINGS: [(u8, &str, &str); 5] = [$(($n, $name, $meaning)),+];

        /// What a size weighs.
        pub const WHAT_SIZE_IS: &str = $what;

        /// What a size is and the scale, as every tool that takes one and the agents'
        /// instructions say it, on one line since a model reads it as a sentence.
        pub const GUIDANCE: &str = concat!(
            "A `size` from 1 to 5. ",
            $what,
            " The scale:",
            $(concat!(" ", $n, " ", $name, ": ", $meaning)),+
        );

        /// The scale alone, one line per size.
        pub const SCALE: &str = concat!($(concat!($n, " ", $name, ": ", $meaning, "\n")),+);
    };
}

scale! {
    "Size estimates the amount of work, how uncertain it is (unknowns, design choices, likely \
     rework), the back-and-forth expected (reviews, send-backs, questions to the builder) and \
     its dependencies on other tasks or agents.";
    (1, "Very simple", "a contained change with one obvious way to do it."),
    (2, "Simple", "small and well understood, touching a few places, with little review."),
    (3, "Medium", "real work across a few areas, some design choices, a review round likely."),
    (4, "Complex", "large or uncertain, several areas or agents, rework or questions likely."),
    (5, "Very complex", "large, uncertain and dependent. Split it into stories before starting."),
}

/// The scale as a refusal quotes it: one line per size, without the last newline.
pub fn scale() -> &'static str {
    SCALE.trim_end()
}

/// What a size is and the scale, for the tool descriptions and the agents' instructions.
pub fn guidance() -> &'static str {
    GUIDANCE
}

/// A size that was set or changed, as the task's timeline keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizeChange {
    pub seq: crate::event::Seq,
    pub at: crate::time::Timestamp,
    pub by: crate::party::Actor,
    /// The size before, `None` when it had none.
    pub from: Option<Size>,
    pub to: Size,
    pub why: String,
}

impl SizeChange {
    /// What happened, for the timeline, without the one who did it, which the entry names: "set
    /// the size to 3 (Medium): why" or "changed the size from 2 (Simple) to 4 (Complex): why".
    pub fn words(&self) -> String {
        let what = match self.from {
            Some(from) if from == self.to => format!("kept the size at {}", self.to.words()),
            Some(from) => format!(
                "changed the size from {} to {}",
                from.words(),
                self.to.words()
            ),
            None => format!("set the size to {}", self.to.words()),
        };
        if self.why.trim().is_empty() {
            what
        } else {
            format!("{what}: {}", self.why.trim())
        }
    }
}
