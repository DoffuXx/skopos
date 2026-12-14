// Token counts are exact. Dollars are not computed here: the only price shown is the total Claude Code itself
// wrote into the transcript.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    // The part of `cache_write` that used the 1-hour cache.
    pub write_1h: u64,
}

impl Tokens {
    // Everything the model read: new input plus both kinds of cache.
    pub fn prompt(&self) -> u64 {
        self.input + self.cache_write + self.cache_read
    }

    pub fn total(&self) -> u64 {
        self.prompt() + self.output
    }

    // Field-wise maximum: a message repeated across content blocks may carry growing counts; the largest is the final one.
    pub fn max(self, other: Self) -> Self {
        Self {
            input: self.input.max(other.input),
            output: self.output.max(other.output),
            cache_write: self.cache_write.max(other.cache_write),
            cache_read: self.cache_read.max(other.cache_read),
            write_1h: self.write_1h.max(other.write_1h),
        }
    }

    // What `self` has beyond `earlier`.
    pub fn since(self, earlier: Self) -> Self {
        Self {
            input: self.input.saturating_sub(earlier.input),
            output: self.output.saturating_sub(earlier.output),
            cache_write: self.cache_write.saturating_sub(earlier.cache_write),
            cache_read: self.cache_read.saturating_sub(earlier.cache_read),
            write_1h: self.write_1h.saturating_sub(earlier.write_1h),
        }
    }

    pub fn add(&mut self, other: Self) {
        self.input += other.input;
        self.output += other.output;
        self.cache_write += other.cache_write;
        self.cache_read += other.cache_read;
        self.write_1h += other.write_1h;
    }
}

// What a session, a turn or a subagent used.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    pub tokens: Tokens,
}

impl Usage {
    pub fn add(&mut self, tokens: Tokens) {
        self.tokens.add(tokens);
    }
}

pub fn short_count(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1}k", n as f64 / 1_000.0).replace(".0k", "k"),
        _ => format!("{:.1}M", n as f64 / 1_000_000.0).replace(".0M", "M"),
    }
}

pub fn dollars(amount: f64) -> String {
    if amount > 0.0 && amount < 0.01 {
        "<$0.01".to_string()
    } else {
        format!("${amount:.2}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_counts_merge_to_the_largest_and_the_delta_is_what_is_new() {
        let first = Tokens {
            input: 10,
            output: 1,
            cache_write: 0,
            cache_read: 5,
            ..Default::default()
        };
        let later = Tokens {
            input: 10,
            output: 40,
            cache_write: 0,
            cache_read: 5,
            ..Default::default()
        };
        let merged = first.max(later);
        assert_eq!(
            merged.since(first),
            Tokens {
                output: 39,
                ..Default::default()
            }
        );
        assert_eq!(first.since(later), Tokens::default());
    }

    #[test]
    fn counts_and_dollars_read_compactly() {
        assert_eq!(short_count(950), "950");
        assert_eq!(short_count(12_300), "12.3k");
        assert_eq!(short_count(2_000), "2k");
        assert_eq!(short_count(1_500_000), "1.5M");
        assert_eq!(dollars(0.004), "<$0.01");
        assert_eq!(dollars(0.0), "$0.00");
        assert_eq!(dollars(12.345), "$12.35");
    }
}
