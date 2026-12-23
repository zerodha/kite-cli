use kiteconnect::ticker::Tick;
use std::collections::HashMap;

pub const SAMPLES: usize = 10;
pub const SAMPLE_SECONDS: u64 = 30;

/// Prices oldest first. `NaN` is a sample that was never taken: the
/// instrument was not streaming, its market was closed, or the ticker was down.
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

    /// Takes one sample per slot of the `ticks` whose price is `live`.
    pub fn sample(&mut self, epoch: u64, ticks: &HashMap<u32, Tick>, live: impl Fn(u32) -> bool) {
        let slot = epoch / SAMPLE_SECONDS;
        let previous = self.slot.replace(slot);
        if previous == Some(slot) {
            return;
        }
        // A clock stepped back counts as one step. A long gap, such as a
        // suspended laptop, leaves its missed samples blank.
        let steps = previous.map_or(1, |previous| slot.saturating_sub(previous).max(1));
        let steps = usize::try_from(steps).unwrap_or(SAMPLES).min(SAMPLES);
        self.by_token.retain(|_, trail| {
            trail.copy_within(steps.., 0);
            trail[SAMPLES - steps..].fill(f64::NAN);
            trail.iter().any(|price| !price.is_nan())
        });
        for (token, tick) in ticks {
            if let Some(price) = tick.last_price
                && live(*token)
            {
                self.by_token.entry(*token).or_insert([f64::NAN; SAMPLES])[SAMPLES - 1] = price;
            }
        }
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
        trails.sample(0, &quotes(100.0), |_| true);
        trails.sample(29, &quotes(999.0), |_| true);
        trails.sample(30, &quotes(101.0), |_| true);
        assert_eq!(known(&trails)[7..], [None, Some(100.0), Some(101.0)]);

        for step in 2..12u32 {
            trails.sample(
                u64::from(step) * 30,
                &quotes(100.0 + f64::from(step)),
                |_| true,
            );
        }
        assert_eq!(known(&trails).len(), 10);
        assert_eq!(known(&trails)[0], Some(102.0));
        assert_eq!(known(&trails)[9], Some(111.0));
    }

    #[test]
    fn time_without_a_live_price_is_a_gap_and_not_the_stale_price() {
        let mut trails = PriceTrails::default();
        trails.sample(0, &quotes(100.0), |_| true);
        trails.sample(30, &quotes(100.0), |token| token != 1);
        trails.sample(120, &quotes(105.0), |_| true);
        assert_eq!(
            known(&trails)[5..],
            [Some(100.0), None, None, None, Some(105.0)]
        );
    }

    #[test]
    fn an_instrument_that_stopped_streaming_is_forgotten() {
        let mut trails = PriceTrails::default();
        trails.sample(0, &quotes(100.0), |_| true);
        trails.sample(270, &HashMap::new(), |_| true);
        assert_eq!(known(&trails)[0], Some(100.0));
        trails.sample(300, &HashMap::new(), |_| true);
        assert!(trails.get(1).is_none());
    }
}
