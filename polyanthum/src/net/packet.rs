use crate::cfb8::Key;
use haya_protocol::types::Id;
use mser::{Error, Read, Reader, V21, Write, write_unchecked};

pub struct PacketReader {
    key: Option<Key>,
    iv: [u8; 16],
    buf: Vec<u8>,
    pos: usize,
}

impl PacketReader {
    pub fn new(buf: Vec<u8>) -> Self {
        Self {
            key: None,
            iv: [0; 16],
            buf,
            pos: 0,
        }
    }

    pub fn enable_encryption(&mut self, key: [u8; 16]) {
        self.key = Some(Key::new(key));
        self.iv = key;
    }

    pub fn read(&mut self, s: &mut [u8], mut h: impl super::H) -> Result<(), Error> {
        if let Some(dec) = &self.key {
            dec.decode(&mut self.iv, s);
        }
        if !self.buf.is_empty() {
            self.buf.extend(&*s);
        }
        let slice = if self.buf.is_empty() {
            &*s
        } else {
            unsafe { self.buf.get_unchecked(self.pos..) }
        };

        let mut r = Reader::new(slice);
        let take = loop {
            let rest = unsafe { r.peek_slice_unchecked(r.len()) };
            let len = match read_v21_nonzero(&mut r) {
                Ok(0) => return Err(Error),
                Ok(x) => x as usize,
                Err(_) => break slice.len() - rest.len(),
            };
            if !h.can_read() {
                break slice.len() - rest.len();
            }
            let Ok(f) = r.read_slice(len) else {
                break slice.len() - rest.len();
            };
            h.handle(f)?;
        };

        if self.buf.is_empty() {
            unsafe {
                self.buf.extend(s.get_unchecked(take..));
            }
        } else {
            self.pos += take;
            if self.buf.len() == self.pos {
                self.buf.clear();
                self.pos = 0;
            }
        }
        Ok(())
    }
}

pub struct PacketWriter {
    key: Option<Key>,
    iv: [u8; 16],
    /// Bytes handed out by `flush`; never modified while a send is pending.
    buf: Vec<u8>,
    pos: usize,
    /// Bytes written since the last `flush`.
    next: Vec<u8>,
}

impl PacketWriter {
    pub fn new(buf: Vec<u8>) -> Self {
        Self {
            key: None,
            iv: [0u8; 16],
            buf,
            pos: 0,
            next: Vec::new(),
        }
    }

    pub fn enable_encryption(&mut self, key: [u8; 16]) {
        self.key = Some(Key::new(key));
        self.iv = key;
    }

    pub fn write<T: Id + Write + ?Sized>(&mut self, data: &T) {
        let i = T::ID;
        let i_len = i.len_s();
        let d_len = data.len_s();
        let f = V21(d_len as u32 + i_len as u32);
        let f_len = f.len_s();
        let start = self.next.len();
        self.next.reserve(d_len + f_len + i_len);
        unsafe {
            write_unchecked(self.next.as_mut_ptr().add(self.next.len()), &f);
            self.next.set_len(self.next.len() + f_len);
            write_unchecked(self.next.as_mut_ptr().add(self.next.len()), &i);
            self.next.set_len(self.next.len() + i_len);
            write_unchecked(self.next.as_mut_ptr().add(self.next.len()), data);
            self.next.set_len(self.next.len() + d_len);
        }
        if let Some(enc) = &self.key {
            enc.encode(&mut self.iv, unsafe {
                self.next.get_unchecked_mut(start..)
            });
        }
    }

    pub fn is_empty(&self) -> bool {
        self.pos == self.buf.len() && self.next.is_empty()
    }

    /// Returns the bytes to send next. The returned memory stays valid and
    /// unchanged until the following `flush`, so call it only when no send
    /// is pending.
    pub fn flush(&mut self) -> &[u8] {
        if self.buf.len() == self.pos {
            self.buf.clear();
            self.pos = 0;
            core::mem::swap(&mut self.buf, &mut self.next);
        }
        unsafe { self.buf.get_unchecked(self.pos..) }
    }

    pub fn on_write(&mut self, len: usize) {
        self.pos += len;
    }
}

fn read_v21_nonzero(buf: &mut Reader) -> Result<u32, Error> {
    let mut a = u8::read(buf)?;
    let mut p = (a & 0x7F) as u32;
    'd: {
        if a & 0x80 == 0 {
            break 'd;
        }
        a = u8::read(buf)?;
        p |= ((a & 0x7F) as u32) << 7;
        if a & 0x80 == 0 {
            break 'd;
        }
        a = u8::read(buf)?;
        p |= ((a & 0x7F) as u32) << 14;
        if a & 0x80 == 0 {
            break 'd;
        }
        a = u8::read(buf)?;
        if a == 0x00 {
            break 'd;
        }
        let e = u8::read(buf)?;
        if a == 0x80 && e == 0x00 {
            break 'd;
        }
        p = 0;
    };
    Ok(p)
}
