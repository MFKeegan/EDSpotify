//! Makes the music cut in and out, like a radio losing its signal.

/// What is left of the music during a cut. Not quite nothing, so that moving
/// Spotify's slider in the mixer can still be noticed.
const CUT: f32 = 0.1;

/// How bad the signal is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Signal {
    Clear,
    /// A short cut every now and then.
    Weak,
    /// Barely holding on.
    Bad,
}

impl Signal {
    /// Shortest and longest time in seconds that the music is heard, then cut.
    fn times(self) -> [(f64, f64); 2] {
        match self {
            Signal::Clear => [(0.0, 0.0); 2],
            Signal::Weak => [(0.8, 2.5), (0.1, 0.25)],
            Signal::Bad => [(0.1, 0.6), (0.1, 0.45)],
        }
    }
}

pub struct Interference {
    signal: Signal,
    cut: bool,
    next_change: f64,
    random: u32,
}

impl Interference {
    pub fn new() -> Interference {
        Interference {
            signal: Signal::Clear,
            cut: false,
            next_change: 0.0,
            random: 0x2545_F491,
        }
    }

    /// What to multiply the music's volume by at time `t`.
    pub fn step(&mut self, signal: Signal, t: f64) -> f32 {
        if signal != self.signal {
            self.signal = signal;
            // Trouble starts with a cut, and ends with the music back.
            self.cut = signal == Signal::Clear;
            self.next_change = t;
        }
        if signal == Signal::Clear {
            return 1.0;
        }
        if t >= self.next_change {
            self.cut = !self.cut;
            let (shortest, longest) = signal.times()[self.cut as usize];
            self.next_change = t + shortest + (longest - shortest) * self.random();
        }
        if self.cut {
            CUT
        } else {
            1.0
        }
    }

    /// 0 to 1.
    fn random(&mut self) -> f64 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 17;
        self.random ^= self.random << 5;
        self.random as f64 / u32::MAX as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many cuts there are in a minute, and the share of it they take up.
    fn minute(signal: Signal) -> (usize, f64) {
        let mut i = Interference::new();
        let gains: Vec<f32> = (0..1200)
            .map(|n| i.step(signal, 1000.0 + n as f64 * 0.05))
            .collect();
        let cuts = gains.windows(2).filter(|w| w[1] < w[0]).count();
        let share = gains.iter().filter(|&&g| g < 1.0).count() as f64 / 1200.0;
        println!("{signal:?}: {cuts} cuts, {share:.2} of the time");
        (cuts, share)
    }

    #[test]
    fn a_bad_signal_cuts_more_than_a_weak_one() {
        assert_eq!(minute(Signal::Clear), (0, 0.0));
        let (cuts, share) = minute(Signal::Weak);
        assert!((20..45).contains(&cuts) && share < 0.2);
        let (cuts, share) = minute(Signal::Bad);
        assert!((70..140).contains(&cuts) && (0.3..0.6).contains(&share));
    }

    #[test]
    fn starts_with_a_cut_and_comes_straight_back() {
        let mut i = Interference::new();
        assert_eq!(i.step(Signal::Clear, 9.9), 1.0);
        assert_eq!(i.step(Signal::Bad, 10.0), CUT);
        assert_eq!(i.step(Signal::Clear, 10.05), 1.0);
        assert_eq!(i.step(Signal::Bad, 10.1), CUT);
    }
}
