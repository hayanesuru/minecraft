---
files:
  - "mser/src/**/*.rs"
  - "mser_macro/src/**/*.rs"
  - "haya_collection/src/**/*.rs"
  - "haya_ident/src/**/*.rs"
  - "haya_math/src/**/*.rs"
  - "haya_nbt/src/**/*.rs"
  - "haya_palette/src/**/*.rs"
  - "haya_protocol/src/**/*.rs"
---

# Hand-written `Read` and `Write` impls must agree with each other

Most wire types derive `Serialize`/`Deserialize` from `mser_macro`. Types with
bit-packed headers, flags, optional fields or discriminators implement
`mser::Read` and `mser::Write` by hand instead. In a hand-written impl, or in a
change to the derive macros, these must all hold:

1. **`write` writes exactly `len_s()` bytes.** `Write::write` is `unsafe`.
   Callers such as `PacketWriter::write` in `polyanthum/src/net/packet.rs`
   reserve `len_s()` bytes and then write through a raw pointer with
   `write_unchecked`. If `write` writes more than `len_s()`, it writes past the
   allocation. If it writes less, the caller exposes uninitialized bytes. Every
   branch, flag and optional field in `write` needs a matching term in `len_s`,
   computed from the same values.
2. **`read` decodes exactly what `write` encodes.** It must read the fields in
   the same order and use the same flag bits and discriminator offsets, so that
   `write` followed by `read` gives back the original value. Writing
   `Index(x)` as `x + 1` means reading it back as `id - 1`. A flag that means
   "value follows" must be set exactly when the value is written.
3. **Decoded values that cannot be encoded are rejected, not changed.** If
   `read` accepts a value, `write` must be able to write it back without
   overflow, such as `u32::MAX + 1`, and without colliding with another
   variant's discriminator. When an enum is built from a raw wire ID, an
   unknown ID must either fail decoding with `Err(Error)` or be kept in a
   variant that holds the raw value. It must not be mapped to a placeholder
   that `write` turns into a different ID.

Past bugs that broke these rules: inverted min/max flags in the
`command.rs` numeric argument writers, an inverted `len` test that chose the
`VecDelta` branch in `MoveEntityPos`, a packed chat signature index read back
off by one, and `Name`-derived enums whose spellings changed on the wire.

## Example

Incorrect: the flag is set when the bound is *not* written, so `read` takes the
wrong branch and the rest of the packet goes out of alignment.

```rust
if min == f32::MIN {
    flags |= NUMBER_FLAG_MIN;
}
flags.write(w);
if min != f32::MIN {
    min.write(w);
}
```

Correct: the flag and the write use the same condition, and `read` only reads
the value when that flag is set.

```rust
if min != f32::MIN {
    flags |= NUMBER_FLAG_MIN;
}
flags.write(w);
if min != f32::MIN {
    min.write(w);
}
// read: let min = if flags & NUMBER_FLAG_MIN != 0 { f32::read(buf)? } else { f32::MIN };
```

When you change one side of a pair, `read` or `write`/`len_s`, check the other
side in the same change. A write-then-read round-trip test, like the one in
`haya_protocol/src/lib.rs`, is the preferred way to show they agree.
