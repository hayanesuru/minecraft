---
files:
  - "mser/src/**/*.rs"
  - "mser_macro/src/**/*.rs"
  - "haya_collection/src/**/*.rs"
  - "haya_ident/src/**/*.rs"
  - "haya_mutf8/src/**/*.rs"
  - "haya_nbt/src/**/*.rs"
  - "haya_palette/src/**/*.rs"
  - "haya_protocol/src/**/*.rs"
  - "haya_str/src/**/*.rs"
  - "polyanthum/src/net/**/*.rs"
---

# Lengths decoded from the wire must be bounded before use

The decoders in this workspace parse bytes from untrusted peers. A server
running `polyanthum` decodes whatever a client sends. A count or length taken
from a VarInt, an NBT header or a bit-packed field is attacker-controlled. Code
that decodes one must meet all of these:

1. **Bound the length.** Read length prefixes with `read_v21_len(buf, MAX)`, or
   through `List`/`Map`/`ByteArray`/`Utf8` with a fitting `MAX`. Do not read a
   bare `V21`/`V32` and use it as a count.
2. **Do not preallocate from the raw length.** Do not write
   `Vec::with_capacity(len)` when `len` comes from the input. Use
   `haya_collection::capacity_fix::<T>(len)` (or `hcap_fix` in
   `haya_protocol`), which caps the up-front allocation and lets the `Vec`
   grow as elements actually decode. A capacity computed from data that is
   already in memory, such as `self.siblings.len()` or `l.len()` in an encoder,
   is fine.
3. **Use checked arithmetic on sizes.** A product such as `len * 4` or
   `7 * len` passed to `ensure`/`read_slice` must use `checked_mul(..)` with
   `.ok_or(Error)?`. Use `checked_add` for sums of untrusted values. Plain
   arithmetic panics in debug builds. In release builds it wraps on 32-bit
   targets, so a huge length passes the bounds check.
4. **Fail with `Err(Error)`, never panic.** Do not use `unwrap`, slice
   indexing or `unreachable!` on decoded input. An unchecked
   `get_unchecked`/`read_slice_unchecked` call is acceptable only after
   `ensure` has checked the same byte count.

A missing bound lets one small packet make the server allocate gigabytes or
abort. The release profile uses `panic = "abort"`.

## Example

Incorrect (an earlier version of `MoveEntityPos::read`):

```rust
let len = (prop.0 >> 1) as usize;
buf.ensure(7 * len)?;
let mut vec = Vec::with_capacity(len);
```

Correct (current `haya_protocol/src/clientbound/game.rs`):

```rust
let len = (prop.0 >> 1) as usize;
buf.ensure(len.checked_mul(7).ok_or(Error)?)?;
let mut vec = capacity_fix(len);
for _ in 0..len {
    vec.push(VecDeltaStep::read(buf)?);
}
```
