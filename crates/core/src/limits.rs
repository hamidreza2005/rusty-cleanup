//! How much one approval may delete, so that a disk, or a big part of one,
//! can't go by accident.

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// From these on, the user has to type the size.
    pub big_bytes: u64,
    pub big_files: u64,
    /// A tenth of what is on the drive is big too, if it is at least this.
    pub share_floor: u64,
    /// More than half of the drive is refused, if it is at least this.
    pub refuse_floor: u64,
    /// How much more than was confirmed may turn out to be there.
    pub growth: u64,
}

pub const LIMITS: Limits = Limits {
    big_bytes: 50 << 30,
    big_files: 100_000,
    share_floor: 5 << 30,
    refuse_floor: 20 << 30,
    growth: 1 << 30,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Normal,
    /// Needs [`word`] typed.
    Big,
    /// Not in one go.
    TooBig,
}

impl Limits {
    /// `used` is what is on the drive now. A single file is something the user
    /// sees by name, so it is never too big.
    pub fn level(&self, bytes: u64, files: u64, single_file: bool, used: u64) -> Level {
        if !single_file && bytes >= self.refuse_floor && bytes > used / 2 {
            Level::TooBig
        } else if bytes >= self.big_bytes || files >= self.big_files || (bytes >= self.share_floor && bytes >= used / 10)
        {
            Level::Big
        } else {
            Level::Normal
        }
    }
}

/// What to type to confirm deleting `bytes`: the size in whole GB.
pub fn word(bytes: u64) -> String {
    (bytes.saturating_add(1 << 29) >> 30).max(1).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    #[test]
    fn just_below_and_just_above_each_limit() {
        let level = |bytes, files, used| LIMITS.level(bytes, files, false, used);
        // 50 GB, on a drive where that is under a tenth.
        assert_eq!(level(50 * GB - 1, 1, 1000 * GB), Level::Normal);
        assert_eq!(level(50 * GB, 1, 1000 * GB), Level::Big);
        // 100,000 files, however small.
        assert_eq!(level(1, 99_999, 1000 * GB), Level::Normal);
        assert_eq!(level(1, 100_000, 1000 * GB), Level::Big);
        // A tenth of the drive, but not under 5 GB.
        assert_eq!(level(10 * GB - 1, 1, 100 * GB), Level::Normal);
        assert_eq!(level(10 * GB, 1, 100 * GB), Level::Big);
        assert_eq!(level(5 * GB - 1, 1, 10 * GB), Level::Normal);
        assert_eq!(level(5 * GB, 1, 10 * GB), Level::Big);
        // More than half of the drive, but not under 20 GB.
        assert_eq!(level(50 * GB, 1, 100 * GB), Level::Big);
        assert_eq!(level(50 * GB + 1, 1, 100 * GB), Level::TooBig);
        assert_eq!(level(20 * GB - 1, 1, 30 * GB), Level::Big);
        assert_eq!(level(20 * GB, 1, 30 * GB), Level::TooBig);
    }

    #[test]
    fn one_single_file_is_never_too_big() {
        assert_eq!(LIMITS.level(400 * GB, 1, true, 500 * GB), Level::Big);
        assert_eq!(LIMITS.level(400 * GB, 1, false, 500 * GB), Level::TooBig);
    }

    #[test]
    fn the_word_is_the_size_in_whole_gigabytes() {
        assert_eq!(word(0), "1");
        assert_eq!(word(112 * GB + GB / 3), "112");
        assert_eq!(word(112 * GB + GB * 2 / 3), "113");
        assert_eq!(word(u64::MAX), (u64::MAX / GB).to_string());
    }
}
