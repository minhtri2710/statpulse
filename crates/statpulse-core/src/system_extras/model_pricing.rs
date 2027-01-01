//! What the makers of the models publish as the price of their own API, at the
//! standard tier, in USD per million tokens. Read on 2027-01-01 from:
//! - <https://platform.claude.com/docs/en/about-claude/pricing>
//! - <https://developers.openai.com/api/docs/pricing>
//! - <https://ai.google.dev/gemini-api/docs/pricing>
//! - <https://docs.z.ai/guides/overview/pricing>
//!
//! A model, kind of token or date that is not listed here has no cost: unknown is
//! neither zero nor the price of a similar name. Prices that depend on something
//! the logs leave out, like audio input or how long OpenAI keeps a cache write,
//! are left out.

#[derive(Clone, Copy)]
struct Rates {
    input: f64,
    output: f64,
    cache_read: Option<f64>,
    cache_write_5m: Option<f64>,
    cache_write_1h: Option<f64>,
}

struct Price {
    model: &'static str,
    rates: Rates,
    /// Rates of the whole request once its prompt is longer than this.
    long: Option<(u64, Rates)>,
    /// When the price applies, in Unix milliseconds: from, and before.
    from_ms: u64,
    before_ms: u64,
}

const JAN_1_2027: u64 = 1_798_761_600_000;
const JAN_12_2027: u64 = 1_799_712_000_000;

const fn rates(input: f64, output: f64, cache_read: f64) -> Rates {
    Rates {
        input,
        output,
        cache_read: Some(cache_read),
        cache_write_5m: None,
        cache_write_1h: None,
    }
}

/// Anthropic bills cache writes at 1.25 times the input for 5 minutes and at
/// twice the input for 1 hour.
const fn claude_rates(input: f64, output: f64, cache_read: f64) -> Rates {
    Rates {
        cache_write_5m: Some(input * 1.25),
        cache_write_1h: Some(input * 2.0),
        ..rates(input, output, cache_read)
    }
}

const fn price(model: &'static str, rates: Rates) -> Price {
    Price {
        model,
        rates,
        long: None,
        from_ms: 0,
        before_ms: u64::MAX,
    }
}

const fn claude(model: &'static str, input: f64, output: f64, cache_read: f64) -> Price {
    price(model, claude_rates(input, output, cache_read))
}

/// Above 272,000 input tokens OpenAI charges twice the input and 1.5 times the
/// output.
const fn gpt_tiered(model: &'static str, short: Rates) -> Price {
    let long = Rates {
        input: short.input * 2.0,
        output: short.output * 1.5,
        cache_read: match short.cache_read {
            Some(rate) => Some(rate * 2.0),
            None => None,
        },
        ..short
    };
    Price {
        long: Some((272_000, long)),
        ..price(model, short)
    }
}

const fn no_cache_price(rates: Rates) -> Rates {
    Rates {
        cache_read: None,
        ..rates
    }
}

/// Cache writes of these models cost extra from 2027-01-12 on, and the logs do
/// not count them.
const fn gemini_4(model: &'static str, input: f64, output: f64, cache_read: f64) -> Price {
    Price {
        before_ms: JAN_12_2027,
        ..price(model, rates(input, output, cache_read))
    }
}

/// Half of this was charged until the end of 2026.
const fn gemini_flash_2027(model: &'static str) -> Price {
    Price {
        from_ms: JAN_1_2027,
        ..price(model, rates(1.5, 7.5, 0.15))
    }
}

const PRICES: &[Price] = &[
    claude("claude-fable-5-2", 8.0, 40.0, 0.20),
    claude("claude-mythos-5-2", 8.0, 40.0, 0.20),
    claude("claude-fable-5-1", 10.0, 50.0, 0.25),
    claude("claude-mythos-5-1", 10.0, 50.0, 0.25),
    claude("claude-fable-5", 10.0, 50.0, 1.0),
    claude("claude-mythos-5", 10.0, 50.0, 1.0),
    claude("claude-opus-5-6", 4.0, 20.0, 0.20),
    claude("claude-opus-5-5", 4.0, 20.0, 0.20),
    claude("claude-opus-5", 5.0, 25.0, 0.50),
    claude("claude-opus-4-8", 5.0, 25.0, 0.50),
    claude("claude-opus-4-7", 5.0, 25.0, 0.50),
    claude("claude-opus-4-6", 5.0, 25.0, 0.50),
    claude("claude-opus-4-5", 5.0, 25.0, 0.50),
    claude("claude-opus-4-1", 15.0, 75.0, 1.50),
    claude("claude-opus-4", 15.0, 75.0, 1.50),
    claude("claude-sonnet-5-6", 2.0, 10.0, 0.10),
    claude("claude-sonnet-5-5", 2.0, 10.0, 0.10),
    claude("claude-sonnet-5", 2.0, 10.0, 0.20),
    claude("claude-sonnet-4-6", 3.0, 15.0, 0.30),
    claude("claude-sonnet-4-5", 3.0, 15.0, 0.30),
    claude("claude-sonnet-4", 3.0, 15.0, 0.30),
    Price {
        long: Some((100_000, claude_rates(0.50, 2.50, 0.05))),
        ..claude("claude-haiku-5-5", 0.10, 0.50, 0.01)
    },
    claude("claude-haiku-4-5", 1.0, 5.0, 0.10),
    gpt_tiered("gpt-6.3-astra", rates(8.0, 40.0, 0.40)),
    gpt_tiered("gpt-6.2-sol", rates(2.0, 10.0, 0.10)),
    gpt_tiered("gpt-6.1-terra", rates(1.0, 5.0, 0.05)),
    gpt_tiered("gpt-6-luna", rates(0.10, 0.50, 0.01)),
    gpt_tiered("gpt-6.2-astra", rates(8.0, 40.0, 0.40)),
    gpt_tiered("gpt-6-astra", rates(10.0, 50.0, 1.0)),
    gpt_tiered("gpt-6.1-sol", rates(2.0, 10.0, 0.10)),
    gpt_tiered("gpt-6-sol", rates(2.0, 10.0, 0.20)),
    gpt_tiered("gpt-5.6-sol", rates(5.0, 30.0, 0.50)),
    gpt_tiered("gpt-5.6-terra", rates(2.0, 12.0, 0.20)),
    gpt_tiered("gpt-5.6-luna", rates(0.20, 1.20, 0.02)),
    gpt_tiered("gpt-5.5", rates(5.0, 30.0, 0.50)),
    gpt_tiered("gpt-5.5-pro", no_cache_price(rates(30.0, 180.0, 0.0))),
    gpt_tiered("gpt-5.4", rates(2.50, 15.0, 0.25)),
    gpt_tiered("gpt-5.4-pro", no_cache_price(rates(30.0, 180.0, 0.0))),
    price("gpt-5.4-mini", rates(0.75, 4.50, 0.075)),
    price("gpt-5.4-nano", rates(0.20, 1.25, 0.02)),
    price("gpt-5.3-codex", rates(1.75, 14.0, 0.175)),
    price("gpt-5.2", rates(1.75, 14.0, 0.175)),
    price("gpt-5.2-pro", no_cache_price(rates(21.0, 168.0, 0.0))),
    price("gpt-5.1", rates(1.25, 10.0, 0.125)),
    price("gpt-4.1", rates(2.0, 8.0, 0.50)),
    price("gpt-4.1-mini", rates(0.40, 1.60, 0.10)),
    price("gpt-4o", rates(2.50, 10.0, 1.25)),
    price("gpt-4o-mini", rates(0.15, 0.60, 0.075)),
    gemini_4("gemini-4-carbon", 4.0, 20.0, 0.20),
    gemini_4("gemini-4-neon", 3.0, 15.0, 0.15),
    gemini_4("gemini-helium", 1.50, 7.50, 0.075),
    gemini_4("gemini-4-hydrogen", 1.50, 7.50, 0.075),
    gemini_flash_2027("gemini-3.8-flash"),
    gemini_flash_2027("gemini-3.6-flash"),
    price("gemini-3.5-flash-lite", rates(0.30, 2.50, 0.03)),
    Price {
        long: Some((200_000, rates(4.0, 18.0, 0.40))),
        ..price("gemini-3.1-pro-preview", rates(2.0, 12.0, 0.20))
    },
    price("glm-5.4", rates(1.4, 4.4, 0.26)),
    price("glm-5.3", rates(1.4, 4.4, 0.26)),
    price("glm-5.3-flash", rates(0.15, 0.50, 0.03)),
    price("glm-5.3-flashx", rates(0.37, 1.25, 0.075)),
    price("glm-5.2", rates(1.4, 4.4, 0.26)),
    price("glm-5.1", rates(1.4, 4.4, 0.26)),
    price("glm-5", rates(1.0, 3.2, 0.20)),
    price("glm-4.7", rates(0.6, 2.2, 0.11)),
    price("glm-4.7-flashx", rates(0.07, 0.4, 0.01)),
    price("glm-4.7-flash", rates(0.0, 0.0, 0.0)),
    price("glm-4.6", rates(0.6, 2.2, 0.11)),
    price("glm-4.5", rates(0.6, 2.2, 0.11)),
    price("glm-4.5-x", rates(2.2, 8.9, 0.45)),
    price("glm-4.5-air", rates(0.2, 1.1, 0.03)),
    price("glm-4.5-airx", rates(1.1, 4.5, 0.22)),
    price("glm-4.5-flash", rates(0.0, 0.0, 0.0)),
];

/// The tokens of one request.
pub(super) struct Tokens {
    /// Without the tokens read from or written to the cache.
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// The part of `cache_write` kept for 1 hour, if the log tells.
    pub cache_write_1h: Option<u64>,
}

/// The published price of one request, or `None` if a part of it is unknown.
/// `ts_ms` is when it was made.
pub(super) fn cost_usd(model: &str, tokens: &Tokens, ts_ms: Option<u64>) -> Option<f64> {
    let price = find(model)?;
    if (price.from_ms, price.before_ms) != (0, u64::MAX)
        && !(price.from_ms..price.before_ms).contains(&ts_ms?)
    {
        return None;
    }
    let prompt = tokens
        .input
        .saturating_add(tokens.cache_read)
        .saturating_add(tokens.cache_write);
    let rates = match &price.long {
        Some((limit, long)) if prompt > *limit => long,
        _ => &price.rates,
    };
    let part = |count: u64, rate: Option<f64>| match count {
        0 => Some(0.0),
        _ => rate.map(|rate| count as f64 * rate),
    };
    let writes = match tokens.cache_write {
        0 => 0.0,
        all => {
            let long_lived = tokens.cache_write_1h?;
            part(all.checked_sub(long_lived)?, rates.cache_write_5m)?
                + part(long_lived, rates.cache_write_1h)?
        }
    };
    let total = part(tokens.input, Some(rates.input))?
        + part(tokens.output, Some(rates.output))?
        + part(tokens.cache_read, rates.cache_read)?
        + writes;
    Some(total / 1_000_000.0)
}

/// Matches whole names. Besides the published name this takes the maker's
/// prefix, a release date, and what an agent adds for how the model thinks:
/// none of them changes the price.
fn find(model: &str) -> Option<&'static Price> {
    let lower = model.trim().to_ascii_lowercase();
    let (maker, name) = lower.split_once('/').unwrap_or(("", lower.as_str()));
    let (family_maker, name) = if name.starts_with("claude-") {
        // Some agents write 4.6 for 4-6.
        ("anthropic", without_thinking(name).replace('.', "-"))
    } else if name.starts_with("gpt-") {
        ("openai", name.to_string())
    } else if name.starts_with("gemini-") {
        ("google", without_effort(name).to_string())
    } else if name.starts_with("glm-") {
        ("z-ai", name.to_string())
    } else {
        return None;
    };
    if !maker.is_empty() && maker != family_maker {
        return None;
    }
    let name = without_date(&name);
    PRICES.iter().find(|price| price.model == name)
}

/// Drops `-thinking` or `-thinking-32k`.
fn without_thinking(name: &str) -> &str {
    match name.rsplit_once("-thinking") {
        Some((base, "")) => base,
        Some((base, budget))
            if budget
                .strip_prefix('-')
                .and_then(|budget| budget.strip_suffix('k'))
                .is_some_and(is_number) =>
        {
            base
        }
        _ => name,
    }
}

/// Drops the thinking level Antigravity adds.
fn without_effort(name: &str) -> &str {
    ["-minimal", "-low", "-medium", "-high"]
        .iter()
        .find_map(|level| name.strip_suffix(level))
        .unwrap_or(name)
}

/// Drops `-20251101` or `-2026-03-05`.
fn without_date(name: &str) -> &str {
    let dashed = name.len().checked_sub(11).and_then(|at| {
        let (base, date) = (name.get(..at)?, name.get(at..)?);
        let parts: Vec<&str> = date.strip_prefix('-')?.split('-').collect();
        matches!(parts[..], [y, m, d] if is_date(y, m, d)).then_some(base)
    });
    let plain = || {
        let (base, date) = name.rsplit_once('-')?;
        (date.len() == 8 && is_number(date) && is_date(&date[..4], &date[4..6], &date[6..]))
            .then_some(base)
    };
    dashed.or_else(plain).unwrap_or(name)
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn is_date(year: &str, month: &str, day: &str) -> bool {
    let within = |text: &str, len: usize, range: std::ops::RangeInclusive<u32>| {
        text.len() == len && is_number(text) && text.parse().is_ok_and(|n| range.contains(&n))
    };
    within(year, 4, 2020..=2099) && within(month, 2, 1..=12) && within(day, 2, 1..=31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system_extras::developer_tools::parse_iso8601_utc_ms;

    const M: u64 = 1_000_000;

    fn tokens(input: u64, output: u64, cache_read: u64) -> Tokens {
        Tokens {
            input,
            output,
            cache_read,
            cache_write: 0,
            cache_write_1h: None,
        }
    }

    fn rates_of(model: &str) -> Option<(f64, f64)> {
        find(model).map(|price| (price.rates.input, price.rates.output))
    }

    #[test]
    fn published_names_dates_and_thinking_levels_find_their_price() {
        for (model, rates) in [
            ("claude-opus-5-6", (4.0, 20.0)),
            ("claude-opus-5", (5.0, 25.0)),
            ("claude-opus-4-5-20251101", (5.0, 25.0)),
            ("claude-opus-4-20250514", (15.0, 75.0)),
            ("anthropic/claude-opus-4.6", (5.0, 25.0)),
            ("claude-opus-4-5-thinking-32k", (5.0, 25.0)),
            ("claude-opus-4-6-thinking", (5.0, 25.0)),
            ("claude-sonnet-5-6", (2.0, 10.0)),
            ("claude-fable-5-2", (8.0, 40.0)),
            ("gpt-6.3-astra", (8.0, 40.0)),
            ("openai/gpt-5.4-2026-03-05", (2.50, 15.0)),
            ("gpt-5.4-mini", (0.75, 4.50)),
            ("gemini-4-neon-high", (3.0, 15.0)),
            ("gemini-helium-high", (1.50, 7.50)),
            ("glm-5.4", (1.4, 4.4)),
            ("glm-4.5-air", (0.2, 1.1)),
            ("glm-4.7-flash", (0.0, 0.0)),
        ] {
            assert_eq!(rates_of(model), Some(rates), "{model}");
        }
    }

    #[test]
    fn names_that_only_resemble_a_published_one_have_no_price() {
        for model in [
            "",
            "default",
            "unknown",
            "jev-latest",
            "Qwen4-35B-A3B-UD-Q4_K_M",
            "my-mini-model",
            "flash",
            "claude-opus-6",
            "claude-opus-5-2",
            "claude-opus-5-6-preview",
            "claude-opus-5-6-20251399",
            "claude-3-opus-20240229",
            "gpt-5.4-codex-mini",
            "gpt-7",
            "gemini-2.5-flash",
            "glm-5.3-air",
            // Sold by others, at their own price.
            "us.anthropic.claude-opus-4-6-v1:0",
            "claude-opus-4@20250514",
            "somehost/claude-opus-5-6",
        ] {
            assert_eq!(rates_of(model), None, "{model}");
        }
    }

    #[test]
    fn cache_writes_cost_what_their_lifetime_does() {
        let cost = |model, cache_write_1h| {
            let tokens = Tokens {
                cache_write: M,
                cache_write_1h,
                ..tokens(0, 0, 0)
            };
            cost_usd(model, &tokens, None)
        };
        assert_eq!(cost("claude-opus-5-6", Some(0)), Some(5.0));
        assert_eq!(cost("claude-opus-5-6", Some(M)), Some(8.0));
        assert_eq!(cost("claude-opus-5-6", Some(M / 2)), Some(6.5));
        // The log does not tell which lifetime, or the table has no such price.
        assert_eq!(cost("claude-opus-5-6", None), None);
        assert_eq!(cost("claude-opus-5-6", Some(M + 1)), None);
        assert_eq!(cost("gpt-6-sol", Some(0)), None);
    }

    #[test]
    fn a_long_prompt_costs_its_own_rate() {
        let cost = |model, input, cache_read| {
            let usd = cost_usd(model, &tokens(input, M, cache_read), None).unwrap();
            (usd * 1e6).round() / 1e6
        };
        assert_eq!(cost("claude-haiku-5-5", 60_000, 40_000), 0.5064);
        assert_eq!(cost("claude-haiku-5-5", 60_001, 40_000), 2.532001);
        assert_eq!(cost("gpt-6-sol", 272_000, 0), 10.544);
        assert_eq!(cost("gpt-6-sol", 300_000, 0), 16.2);
        assert_eq!(cost("claude-opus-5-6", 900_000, 0), 23.6);
    }

    #[test]
    fn a_price_applies_only_while_it_is_valid() {
        assert_eq!(
            [JAN_1_2027, JAN_12_2027].map(Some),
            ["2027-01-01T00:00:00Z", "2027-01-12T00:00:00Z"].map(parse_iso8601_utc_ms)
        );
        let known = |model, ts_ms| cost_usd(model, &tokens(1, 1, 1), ts_ms).is_some();
        assert!(!known("gemini-3.8-flash", Some(JAN_1_2027 - 1)));
        assert!(known("gemini-3.8-flash", Some(JAN_1_2027)));
        assert!(known("gemini-4-neon", Some(JAN_12_2027 - 1)));
        assert!(!known("gemini-4-neon", Some(JAN_12_2027)));
        assert!(!known("gemini-4-neon", None));
        assert!(known("claude-opus-5-6", None));
        // No published price for cached input.
        assert!(!known("gpt-5.4-pro", None));
    }
}
