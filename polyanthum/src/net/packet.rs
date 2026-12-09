use crate::cfb8::Key;
use haya_protocol::types::Id;
use mser::{Error, Read, Reader, V21, Write, write_unchecked};

pub struct PacketReader {
    key: Option<Key>,
    zlib: Option<Decompressor>,
    iv: [u8; 16],
    buf: Vec<u8>,
    pos: usize,
    scratch: Vec<u8>,
}

impl PacketReader {
    pub fn new(buf: Vec<u8>) -> Self {
        Self {
            key: None,
            zlib: None,
            iv: [0; 16],
            buf,
            pos: 0,
            scratch: Vec::new(),
        }
    }

    pub fn enable_encryption(&mut self, key: [u8; 16]) {
        self.key = Some(Key::new(key));
        self.iv = key;
    }

    pub fn enable_compress(&mut self) {
        self.zlib = Some(Decompressor::new());
    }

    pub fn read(&mut self, s: &mut [u8], mut h: impl super::H) -> Result<(), Error> {
        if let Some(dec) = &self.key {
            dec.decode(&mut self.iv, s);
        }

        if !self.buf.is_empty() {
            self.buf.extend_from_slice(s);
        }
        let slice = if self.buf.is_empty() {
            &*s
        } else {
            &self.buf[self.pos..]
        };
        let total = slice.len();

        let mut r = Reader::new(slice);
        let take = loop {
            let before = r.len();
            let consumed = total - before;

            let len = match read_v21_nonzero(&mut r) {
                Ok(0) => return Err(Error),
                Ok(x) => x as usize,
                Err(_) => break consumed,
            };
            if !h.can_read() {
                break consumed;
            }
            let Ok(mut f) = r.read_slice(len) else {
                break consumed;
            };

            if let Some(zlib) = self.zlib.as_mut() {
                let mut fr = Reader::new(f);
                let uncompressed = V21::read(&mut fr)?.0 as usize;
                let body = unsafe { fr.peek_slice_unchecked(fr.len()) };
                if uncompressed == 0 {
                    f = body;
                } else {
                    if uncompressed > 1 << 23 {
                        return Err(Error);
                    }
                    if uncompressed > self.scratch.len() {
                        self.scratch.resize(uncompressed, 0);
                    }
                    if zlib.decompress(body, &mut self.scratch[0..uncompressed]) != uncompressed {
                        return Err(Error);
                    }
                    f = &self.scratch;
                }
            }
            h.handle(f)?;
        };

        if !self.buf.is_empty() {
            self.pos += take;
            if self.buf.len() == self.pos {
                self.buf.clear();
                self.pos = 0;
            } else if self.pos >= 262144 && self.pos * 2 >= self.buf.len() {
                self.buf.drain(..self.pos);
                self.pos = 0;
            }
        } else {
            self.buf.extend(&s[take..]);
        }
        Ok(())
    }
}

pub struct PacketWriter {
    key: Option<Key>,
    zlib: Option<Compressor>,
    threshold: usize,
    iv: [u8; 16],
    /// Bytes handed out by `flush`; never modified while a send is pending.
    buf: Vec<u8>,
    pos: usize,
    /// Bytes written since the last `flush`.
    next: Vec<u8>,
    compress: Vec<u8>,
}

impl PacketWriter {
    pub fn new(buf: Vec<u8>) -> Self {
        Self {
            key: None,
            zlib: None,
            threshold: 0,
            iv: [0u8; 16],
            buf,
            pos: 0,
            next: Vec::new(),
            compress: Vec::new(),
        }
    }

    pub fn enable_encryption(&mut self, key: [u8; 16]) {
        self.key = Some(Key::new(key));
        self.iv = key;
    }

    pub fn enable_compress(&mut self, level: i32, threshold: i32) {
        self.zlib = Some(Compressor::new(if level < 0 { 4 } else { level.min(9) }));
        self.threshold = if threshold < 0 {
            usize::MAX
        } else {
            threshold as usize
        };
    }

    pub fn write<T: Id + Write + ?Sized>(&mut self, data: &T) {
        let id = T::ID;
        let id_l = id.len_s();
        let data_l = data.len_s();
        let len = id_l + data_l;
        let do_c = self.zlib.is_some() && len >= self.threshold;
        let zero = self.zlib.is_some();
        let ff = len + zero as usize;
        let f = V21(ff as u32);
        let f_len = f.len_s();
        let start = self.next.len();
        self.next.reserve(if do_c { len } else { f_len + ff });
        if !do_c {
            unsafe {
                write_unchecked(self.next.as_mut_ptr().add(self.next.len()), &f);
                self.next.set_len(self.next.len() + f_len);
                if zero {
                    self.next.push(0);
                }
            }
        }
        let s = &mut self.next;
        unsafe {
            write_unchecked(s.as_mut_ptr().add(s.len()), &id);
            write_unchecked(s.as_mut_ptr().add(s.len() + id_l), data);
            s.set_len(s.len() + len);
        }
        if do_c {
            self.compress(len);
        }
        if let Some(enc) = &self.key {
            enc.encode(&mut self.iv, &mut self.next[start..]);
        }
    }

    fn compress(&mut self, len: usize) {
        let start = self.next.len() - len;
        if let Some(z) = self.zlib.as_mut() {
            self.compress.clear();
            z.compress(&self.next[start..], &mut self.compress);
            self.next.truncate(start);
            let dl = V21(len as u32);
            let dl_len = dl.len_s();
            let payload = dl_len + self.compress.len();
            let f = V21(payload as u32);
            let f_len = f.len_s();
            self.next.reserve(f_len + payload);
            unsafe {
                write_unchecked(self.next.as_mut_ptr().add(self.next.len()), &f);
                self.next.set_len(self.next.len() + f_len);
                write_unchecked(self.next.as_mut_ptr().add(self.next.len()), &dl);
                self.next.set_len(self.next.len() + dl_len);
            }
            self.next.extend(&self.compress);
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
        &self.buf[self.pos..]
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

struct Compressor {
    n: miniz_oxide::deflate::core::CompressorOxide,
}

impl Compressor {
    #[inline]
    fn new(level: i32) -> Self {
        let flags = miniz_oxide::deflate::core::create_comp_flags_from_zip_params(
            level,
            miniz_oxide::DataFormat::Zlib.to_window_bits(),
            miniz_oxide::deflate::core::CompressionStrategy::Default as i32,
        );
        Self {
            n: miniz_oxide::deflate::core::CompressorOxide::new(flags),
        }
    }

    fn compress(&mut self, input: &[u8], out: &mut Vec<u8>) -> bool {
        use miniz_oxide::deflate::core::{TDEFLFlush, TDEFLStatus, compress};

        if input.is_empty() {
            return false;
        }
        let start = out.len();
        out.resize(start + (input.len() / 2).max(4096), 0);
        let mut pos = start;
        let mut input = input;
        self.n.reset();

        loop {
            let (status, bytes_in, bytes_out) =
                compress(&mut self.n, input, &mut out[pos..], TDEFLFlush::Finish);
            input = &input[bytes_in..];
            pos += bytes_out;
            match status {
                TDEFLStatus::Done if input.is_empty() => {
                    out.truncate(pos);
                    return true;
                }
                TDEFLStatus::Okay => {
                    out.resize(out.len() * 2, 0);
                }
                _ => {
                    out.truncate(start);
                    return false;
                }
            }
        }
    }
}

struct Decompressor {
    n: miniz_oxide::inflate::core::DecompressorOxide,
}

impl Decompressor {
    #[inline]
    fn new() -> Self {
        Self {
            n: miniz_oxide::inflate::core::DecompressorOxide::new(),
        }
    }

    fn decompress(&mut self, input: &[u8], out: &mut [u8]) -> usize {
        use miniz_oxide::inflate::core::{decompress, inflate_flags};

        if input.is_empty() || out.is_empty() {
            return 0;
        }
        self.n.init();
        let (status, in_consumed, out_consumed) = decompress(
            &mut self.n,
            input,
            out,
            0,
            inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER
                | inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
        );
        match status {
            miniz_oxide::inflate::TINFLStatus::Done if in_consumed == input.len() => out_consumed,
            _ => 0,
        }
    }
}
