//! Configurable weekend weekday bitmasks.

use jiff::civil::Weekday;

use crate::error::CalendarError;

/// Seven-bit mask of non-working weekdays (`bit 0 = Monday .. bit 6 = Sunday`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WeekendMask(u8);

impl Default for WeekendMask {
    fn default() -> Self {
        Self::SATURDAY_SUNDAY
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for WeekendMask {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for WeekendMask {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let bits = u8::deserialize(deserializer)?;
        Self::from_bits(bits).map_err(serde::de::Error::custom)
    }
}

impl WeekendMask {
    /// No weekend days (all seven days are working unless closed as holidays).
    pub const NONE: Self = Self(0);
    /// Standard Saturday and Sunday weekend.
    pub const SATURDAY_SUNDAY: Self = Self((1 << 5) | (1 << 6));
    /// Friday and Saturday weekend (e.g. Israel).
    pub const FRIDAY_SATURDAY: Self = Self((1 << 4) | (1 << 5));

    /// Construct a weekend mask from an iterator of weekdays, rejecting all seven closed.
    pub fn new(days: impl IntoIterator<Item = Weekday>) -> Result<Self, CalendarError> {
        let mut bits = 0u8;
        for day in days {
            bits |= 1u8 << weekday_bit(day);
        }
        Self::from_bits(bits)
    }

    /// Construct from a 7-bit mask (`bit 0 = Monday .. bit 6 = Sunday`), rejecting `>= 0x7f`.
    pub const fn from_bits(bits: u8) -> Result<Self, CalendarError> {
        if bits >= 0x7f {
            Err(CalendarError::InvalidWeekendMask(bits))
        } else {
            Ok(Self(bits))
        }
    }

    /// Underlying 7-bit mask.
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Whether `weekday` is part of this weekend mask.
    pub const fn contains(self, weekday: Weekday) -> bool {
        (self.0 & (1 << weekday_bit(weekday))) != 0
    }

    /// Whether the zero-based weekday index (`0 = Monday .. 6 = Sunday`) is part of this mask.
    pub(crate) const fn contains_index(self, weekday_idx: u8) -> bool {
        (self.0 & (1 << weekday_idx)) != 0
    }

    /// Combine two weekend masks, rejecting the all-closed `0x7f` mask.
    pub const fn union(self, other: Self) -> Result<Self, CalendarError> {
        Self::from_bits(self.0 | other.0)
    }
}

/// Stable `0 = Monday .. 6 = Sunday` encoding for a [`Weekday`].
pub(crate) const fn weekday_bit(weekday: Weekday) -> u8 {
    match weekday {
        Weekday::Monday => 0,
        Weekday::Tuesday => 1,
        Weekday::Wednesday => 2,
        Weekday::Thursday => 3,
        Weekday::Friday => 4,
        Weekday::Saturday => 5,
        Weekday::Sunday => 6,
    }
}
