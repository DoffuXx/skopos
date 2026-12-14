// Dollar prices per million tokens, from Anthropic's published model pricing. The result is shown as an estimate
// ("~$"): batch discounts, priority tiers and 1-hour cache writes are not modeled, so it can differ from a bill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Price {
    input: f64,
    output: f64,
    cache_read: f64,
    // A 5-minute cache write is 1.25x the input price, a 1-hour one 2x; Claude Code writes mostly 1-hour.
    cache_write: f64,
    cache_write_1h: f64,
}

const fn price(input: f64, output: f64, cache_read: f64) -> Price {
    Price {
        input,
        output,
        cache_read,
        cache_write: input * 1.25,
        cache_write_1h: input * 2.0,
    }
}

// Haiku 5.5 is cheaper up to 100K prompt tokens and costs 5x as much beyond.
const LONG_PROMPT: u64 = 100_000;

// Matched on the model id's family and version, so dated ids ("claude-opus-4-5-20251101") resolve too.
// None for a model not in the table: tokens are still counted, just not priced.
pub fn price_of(model: &str, prompt_tokens: u64) -> Option<Price> {
    let m = model.to_lowercase();
    let has = |part: &str| m.contains(part);
    Some(if has("fable") || has("mythos") {
        price(10.0, 50.0, 0.25)
    } else if has("opus-5-5") {
        price(4.0, 20.0, 0.20)
    } else if has("opus-4-1") || has("opus-4-2025") || has("opus-3") {
        price(15.0, 75.0, 1.50)
    } else if has("opus") {
        price(5.0, 25.0, 0.50)
    } else if has("sonnet-5") {
        price(2.0, 10.0, 0.10)
    } else if has("sonnet") {
        price(3.0, 15.0, 0.30)
    } else if has("haiku-5") {
        if prompt_tokens > LONG_PROMPT {
            price(0.50, 2.50, 0.05)
        } else {
            price(0.10, 0.50, 0.01)
        }
    } else if has("haiku-4") {
        price(1.0, 5.0, 0.10)
    } else {
        return None;
    })
}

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

    pub fn cost(&self, model: &str) -> Option<f64> {
        let p = price_of(model, self.prompt())?;
        let per = |tokens: u64, rate: f64| tokens as f64 * rate / 1_000_000.0;
        Some(
            per(self.input, p.input)
                + per(self.output, p.output)
                + per(self.cache_read, p.cache_read)
                + per(self.cache_write - self.write_1h, p.cache_write)
                + per(self.write_1h, p.cache_write_1h),
        )
    }
}

// What a session or turn used, and what that cost when every message's model was priced.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    pub tokens: Tokens,
    pub cost: f64,
    // True once any message used a model with no known price, so the total is a lower bound.
    pub unpriced: bool,
}

impl Usage {
    pub fn add(&mut self, tokens: Tokens, model: &str) {
        self.tokens.add(tokens);
        match tokens.cost(model) {
            Some(cost) => self.cost += cost,
            None => self.unpriced |= tokens.total() > 0,
        }
    }
}

// The context window in tokens. Transcripts do not record it, so it is inferred: 1M for a "[1m]" model id or once the
// session has read more than 200K in one message, otherwise 200K.
pub fn window(model: &str, peak: u64) -> u64 {
    if model.to_lowercase().contains("1m") || peak > 200_000 {
        1_000_000
    } else {
        200_000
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
    fn dated_and_versioned_ids_resolve_to_their_family_price() {
        let p = |m: &str| price_of(m, 0).map(|p| (p.input, p.output));
        assert_eq!(p("claude-fable-5-1"), Some((10.0, 50.0)));
        assert_eq!(p("claude-opus-5-5"), Some((4.0, 20.0)));
        assert_eq!(p("claude-opus-5"), Some((5.0, 25.0)));
        assert_eq!(p("claude-opus-4-5-20251101"), Some((5.0, 25.0)));
        assert_eq!(p("claude-opus-4-1-20250805"), Some((15.0, 75.0)));
        assert_eq!(p("claude-opus-4-20250514"), Some((15.0, 75.0)));
        assert_eq!(p("claude-sonnet-5-5"), Some((2.0, 10.0)));
        assert_eq!(p("claude-sonnet-4-5-20250929"), Some((3.0, 15.0)));
        assert_eq!(p("claude-haiku-4-5"), Some((1.0, 5.0)));
        assert_eq!(p("<synthetic>"), None);
        assert_eq!(p("some-other-model"), None);
    }

    #[test]
    fn a_window_over_200k_is_inferred_from_what_the_session_read() {
        assert_eq!(window("claude-sonnet-5-5", 150_000), 200_000);
        assert_eq!(window("claude-sonnet-5-5", 400_000), 1_000_000);
        assert_eq!(window("claude-opus-5-5[1m]", 10), 1_000_000);
    }

    #[test]
    fn haiku_5_5_costs_more_past_a_100k_prompt() {
        assert_eq!(price_of("claude-haiku-5-5", 50_000).unwrap().input, 0.10);
        assert_eq!(price_of("claude-haiku-5-5", 150_000).unwrap().input, 0.50);
    }

    #[test]
    fn cost_adds_input_output_and_both_cache_kinds() {
        // Sonnet 5.5: $2 in, $10 out, $0.10 cache read, $2.50 cache write (5m) or $4 (1h) per MTok.
        let t = Tokens {
            input: 1_000_000,
            output: 500_000,
            cache_write: 400_000,
            cache_read: 2_000_000,
            ..Default::default()
        };
        let expected = 2.0 + 5.0 + 1.0 + 0.2;
        assert!((t.cost("claude-sonnet-5-5").unwrap() - expected).abs() < 1e-9);
        assert_eq!(t.cost("mystery"), None);
        // Half of the writes on the 1-hour cache: 200K at $2.50 plus 200K at $4.
        let mixed = Tokens {
            write_1h: 200_000,
            ..t
        };
        assert!((mixed.cost("claude-sonnet-5-5").unwrap() - (expected + 0.3)).abs() < 1e-9);
    }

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
    fn an_unpriced_model_is_flagged_instead_of_counted_as_free() {
        let mut usage = Usage::default();
        usage.add(
            Tokens {
                input: 100,
                ..Default::default()
            },
            "claude-sonnet-5-5",
        );
        assert!(!usage.unpriced);
        usage.add(
            Tokens {
                input: 100,
                ..Default::default()
            },
            "mystery",
        );
        assert!(usage.unpriced);
        assert_eq!(usage.tokens.input, 200);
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
