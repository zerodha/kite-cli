use kiteconnect::ticker::Tick;
use std::collections::HashMap;

pub const SAMPLES: usize = 10;
pub const SAMPLE_SECONDS: u64 = 30;

/// Prices oldest first. `NaN` is a sample that was never taken: the
/// instrument was not streaming, or the ticker was down.
pub type Trail = [f64; SAMPLES];

/// The last few minutes of each streamed instrument's LTP, sampled on the
/// clock from the quotes already held, so ticks cost nothing extra.
#[derive(Debug, Default)]
pub struct PriceTrails {
    slot: Option<u64>,
    by_token: HashMap<u32, Trail>,
}

impl PriceTrails {
    pub fn get(&self, token: u32) -> Option<&Trail> {
        self.by_token.get(&token)
    }

    pub fn sample(&mut self, epoch: u64, live: bool, ticks: &HashMap<u32, Tick>) {
        let slot = epoch / SAMPLE_SECONDS;
        let Some(previous) = self.slot.replace(slot) else {
            self.push(1, live, ticks);
            return;
        };
        if slot != previous {
            // A clock stepped back counts as one step. A long gap, such as a
            // suspended laptop, leaves its missed samples blank.
            let steps = slot.saturating_sub(previous).max(1);
            self.push(
                usize::try_from(steps).unwrap_or(SAMPLES).min(SAMPLES),
                live,
                ticks,
            );
        }
    }

    fn push(&mut self, steps: usize, live: bool, ticks: &HashMap<u32, Tick>) {
        if live {
            for token in ticks.keys() {
                self.by_token.entry(*token).or_insert([f64::NAN; SAMPLES]);
            }
        }
        self.by_token.retain(|token, trail| {
            trail.copy_within(steps.., 0);
            trail[SAMPLES - steps..].fill(f64::NAN);
            if live && let Some(price) = ticks.get(token).and_then(|tick| tick.last_price) {
                trail[SAMPLES - 1] = price;
            }
            trail.iter().any(|price| !price.is_nan())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::PriceTrails;
    use kiteconnect::ticker::Tick;
    use std::collections::HashMap;

    fn quotes(price: f64) -> HashMap<u32, Tick> {
        let mut tick = Tick::default();
        tick.instrument_token = 1;
        tick.last_price = Some(price);
        HashMap::from([(1, tick)])
    }

    fn known(trails: &PriceTrails) -> Vec<Option<f64>> {
        trails.get(1).map_or_else(Vec::new, |trail| {
            trail
                .iter()
                .map(|price| (!price.is_nan()).then_some(*price))
                .collect()
        })
    }

    #[test]
    fn one_price_is_kept_per_thirty_seconds_and_only_the_last_ten() {
        let mut trails = PriceTrails::default();
        trails.sample(0, true, &quotes(100.0));
        trails.sample(29, true, &quotes(999.0));
        trails.sample(30, true, &quotes(101.0));
        assert_eq!(known(&trails)[7..], [None, Some(100.0), Some(101.0)]);

        for step in 2..12u32 {
            trails.sample(u64::from(step) * 30, true, &quotes(100.0 + f64::from(step)));
        }
        assert_eq!(known(&trails).len(), 10);
        assert_eq!(known(&trails)[0], Some(102.0));
        assert_eq!(known(&trails)[9], Some(111.0));
    }

    #[test]
    fn time_without_a_live_ticker_is_a_gap_and_not_the_stale_price() {
        let mut trails = PriceTrails::default();
        trails.sample(0, true, &quotes(100.0));
        trails.sample(30, false, &quotes(100.0));
        trails.sample(120, true, &quotes(105.0));
        assert_eq!(
            known(&trails)[5..],
            [Some(100.0), None, None, None, Some(105.0)]
        );
    }

    #[test]
    fn an_instrument_that_stopped_streaming_is_forgotten() {
        let mut trails = PriceTrails::default();
        trails.sample(0, true, &quotes(100.0));
        trails.sample(270, true, &HashMap::new());
        assert_eq!(known(&trails)[0], Some(100.0));
        trails.sample(300, true, &HashMap::new());
        assert!(trails.get(1).is_none());
    }
}
