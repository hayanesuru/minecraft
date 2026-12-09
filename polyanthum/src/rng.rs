#![allow(dead_code)]

#[derive(Debug, Clone)]
pub struct WyRand {
    seed: u64,
}

impl WyRand {
    pub const fn new(seed: u64) -> Self {
        Self { seed }
    }

    pub const fn next(&mut self) -> u64 {
        self.seed = self.seed.wrapping_add(0xa0761d6478bd642f);
        let t = (self.seed as u128).wrapping_mul((self.seed ^ 0xe7037ed1a0b428db) as u128);
        (t.wrapping_shr(64) ^ t) as u64
    }
}

#[derive(Debug, Clone)]
pub struct Tylo64 {
    a: u64,
    b: u64,
    w: u64,
    k: u64,
}

impl Tylo64 {
    pub const fn new(seed: u64, k: u64) -> Self {
        let mut rng = Self {
            a: seed,
            b: seed,
            w: seed,
            k: k | 1,
        };
        let mut i = 0;
        while i < 12 {
            rng.next_u64();
            i += 1;
        }
        rng
    }

    pub const fn from_state(a: u64, b: u64, w: u64, k: u64) -> Self {
        Self { a, b, w, k: k | 1 }
    }

    #[inline]
    pub const fn next_u64(&mut self) -> u64 {
        let b = self.b;
        self.w = self.w.wrapping_add(self.k);
        let out = self.a ^ self.w;
        self.a = b.wrapping_add(b << 3) ^ (b >> 11);
        self.b = b.rotate_left(24).wrapping_add(out);
        out
    }
}
