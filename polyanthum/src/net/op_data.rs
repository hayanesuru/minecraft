#[derive(Clone, Copy)]
pub struct OpData {
    n: u64,
    w: bool,
}

impl OpData {
    pub const NONE: Self = OpData {
        n: u64::MAX,
        w: false,
    };

    pub const fn new(n: u64) -> Self {
        Self { n, w: true }
    }

    pub const fn cancel(&mut self) {
        self.n = u64::MAX;
    }

    pub const fn running(&self) -> bool {
        self.w
    }

    #[inline]
    #[must_use]
    pub const fn get(self) -> Option<u64> {
        match self.n {
            u64::MAX => None,
            x => Some(x),
        }
    }

    #[inline]
    #[must_use]
    pub const fn is_none(self) -> bool {
        self.n == u64::MAX
    }

    #[inline]
    #[must_use]
    pub const fn is_some(self) -> bool {
        self.n != u64::MAX
    }
}
