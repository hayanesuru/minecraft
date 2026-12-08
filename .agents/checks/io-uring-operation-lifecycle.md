---
files:
  - "polyanthum/src/net.rs"
  - "polyanthum/src/net/**/*.rs"
---

# io_uring operations must keep their memory valid and stop at close

`polyanthum` handles connections with io_uring. Each submitted operation
(`Send`, `RecvMulti`, `AsyncCancel`, `Close`, and the `ext` slab entries for
work that runs off the ring, such as `HasJoined`) is still in progress until
its completion arrives. Changes to the connection handlers must keep all of
these:

1. **Memory handed to an in-flight operation is not moved, changed or
   freed.** A `Send` points directly into `PacketWriter`'s buffer. While
   `conn.send_op` is set, nothing may reallocate or overwrite that buffer. New
   packets go to `next`, and `flush()` is called only when
   `conn.send_op.is_none()`. The same goes for buffer-ring entries:
   return them with `nw.buf.add`/`advance` only after their bytes are used.
2. **Each submission records its operation, and each completion clears it.**
   When you submit, set `conn.send_op`/`conn.recv_op` to the user data used.
   When a completion arrives, clear it (for multishot recv, only when
   `!cqueue::more(flags)`). A `send_op`/`recv_op` that is never cleared
   keeps `want_close` false, so the socket is never closed. Separately,
   remove every `ext` slab entry when its completion is handled, and also
   when the work is never submitted (for example, if sending to the HTTP
   thread fails). `want_close` does not look at `ext`, so a forgotten entry
   does not block closing; it leaks slab storage for the life of the worker.
3. **No new I/O after closing begins.** Once `conn.state` is
   `NetworkState::Close`, `on_close` has already cancelled outstanding
   operations. Do not submit a replacement `Send` or `RecvMulti` (guard on
   `!closing` as well as `conn.so`). Close the socket only through `on_close`
   once no recv or send is outstanding. Do not close the socket while an
   operation still uses its descriptor.
4. **Errors end in a defined state.** A negative result either moves the
   connection to `Close` or re-arms the operation on a later tick. It must not
   retry in a tight loop, and it must not leave the operation marked as
   running.

If one of these breaks, the result is use-after-free or corrupted packets on
the wire, or sockets and connection entries that a stalled peer can keep alive
forever.

## Example

Incorrect: a successful send that finishes after closing begins re-submits
under a new ID that `on_close` never cancels.

```rust
} else if let Some(so) = conn.so.as_ref() {
    conn.send.on_write(result as usize);
    if !conn.send.is_empty() {
        let buf = conn.send.flush();
        let n = ext(ExtOp::Send, &mut nw.ext, user_data);
        // submit Send ...
        conn.send_op = OpData::new(n);
    }
}
```

Correct (current `handle_send`):

```rust
let closing = NetworkState::Close == conn.state;
// ...
} else if !closing && let Some(so) = conn.so.as_ref() {
    // same as above
}
if let NetworkState::Close = conn.state {
    on_close(closing, conn, &mut nw.ext, &mut nw.backlog, sq, user_data);
}
```
