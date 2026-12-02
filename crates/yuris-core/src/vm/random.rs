pub(super) struct Mt19937 {
    words: [u32; 624],
    next: usize,
}

impl Mt19937 {
    pub(super) fn new(seed: u32) -> Self {
        let mut words = [0u32; 624];
        words[0] = seed;
        for i in 1..624 {
            words[i] = (words[i - 1] ^ (words[i - 1] >> 30))
                .wrapping_mul(1_812_433_253)
                .wrapping_add(i as u32);
        }
        Self { words, next: 624 }
    }

    pub(super) fn next(&mut self) -> u32 {
        if self.next == 624 {
            for i in 0..624 {
                let joined =
                    (self.words[i] & 0x8000_0000) | (self.words[(i + 1) % 624] & 0x7fff_ffff);
                self.words[i] = self.words[(i + 397) % 624]
                    ^ (joined >> 1)
                    ^ if joined & 1 == 0 { 0 } else { 0x9908_b0df };
            }
            self.next = 0;
        }
        let mut value = self.words[self.next];
        self.next += 1;
        value ^= value >> 11;
        value ^= (value << 7) & 0x9d2c_5680;
        value ^= (value << 15) & 0xefc6_0000;
        value ^ (value >> 18)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_is_a_seed_and_does_not_select_the_default_mt_sequence() {
        let mut rng = Mt19937::new(0);
        for expected in [2_357_136_044, 2_546_248_239, 3_071_714_933] {
            assert_eq!(rng.next(), expected);
        }
    }

    #[test]
    fn seed_5489_matches_tempered_words_across_two_twists() {
        // The state recurrence and tempering are read from the native MT
        // initializer and generator, including the in-place wrap at 227.
        let mut rng = Mt19937::new(5489);
        let first = [3_499_211_612, 581_869_302, 3_890_346_734, 3_586_334_585];
        for expected in first {
            assert_eq!(rng.next(), expected);
        }
        for _ in 4..624 {
            rng.next();
        }
        assert_eq!(rng.next(), 4_178_893_912);
        for _ in 625..9999 {
            rng.next();
        }
        assert_eq!(rng.next(), 4_123_659_995);
    }
}
