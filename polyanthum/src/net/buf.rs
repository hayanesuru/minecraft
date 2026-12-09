use io_uring::types::BufRingEntry;
use memmap2::MmapMut;

pub struct Buf {
    m: usize,
    area: MmapMut,
    ring: MmapMut,
    tail: u16,
    n: u16,
    dirty: bool,
}

impl Buf {
    pub fn new(n: usize) -> std::io::Result<Self> {
        assert!(n.is_power_of_two());
        let m = 4096;
        let area = memmap2::MmapOptions::new()
            .populate()
            .len(n * m)
            .map_anon()?;
        let mut ring = memmap2::MmapOptions::new()
            .populate()
            .len(n * size_of::<BufRingEntry>())
            .map_anon()?;
        ring.fill(0);
        let mut buf = Self {
            area,
            ring,
            tail: 0,
            n: n as u16,
            m,
            dirty: false,
        };
        unsafe {
            for i in 0..buf.len() {
                buf.add(i);
            }
        }
        Ok(buf)
    }

    pub fn len(&self) -> u16 {
        self.n
    }

    pub fn group(&self) -> u16 {
        0
    }

    pub fn ring(&self) -> *const u8 {
        self.ring.as_ptr()
    }

    pub unsafe fn get(&mut self, i: usize, len: usize) -> &mut [u8] {
        unsafe { self.area.get_unchecked_mut(i * self.m..i * self.m + len) }
    }

    pub unsafe fn add(&mut self, buf_id: u16) {
        unsafe {
            let ring = self.ring.as_mut_ptr() as *mut BufRingEntry;
            let slot = &mut *ring.add(((self.n - 1) & self.tail) as usize);
            slot.set_addr(self.area.as_mut_ptr().add(buf_id as usize * self.m) as u64);
            slot.set_len(self.m as u32);
            slot.set_bid(buf_id);
            self.tail = self.tail.wrapping_add(1);
            self.advance();
            self.dirty = true;
        }
    }

    unsafe fn advance(&mut self) {
        unsafe {
            core::sync::atomic::AtomicU16::from_ptr(
                BufRingEntry::tail(self.ring.as_mut_ptr().cast::<BufRingEntry>()).cast_mut(),
            )
            .store(self.tail, core::sync::atomic::Ordering::Release);
        }
    }

    pub fn unset_dirty(&mut self) -> bool {
        if self.dirty {
            self.dirty = false;
            true
        } else {
            false
        }
    }
}
