# Draft: upstream issue for COMBINE-lab/rapidgzip-rust

Not posted. To be posted by hand at
https://github.com/COMBINE-lab/rapidgzip-rust/issues/new

---

**Title:** Highly compressible stretches (long zero runs) make the whole file decode sequentially

## Summary

When a speculative chunk decodes past the per-task output limit
(`max(decoded_chunk_size, 20 × compressed_chunk_size)`, 20 MiB at the
defaults), `rapidgzip-core` 0.3.2 gives up parallelism for the rest of the
member. Inputs with long runs of zeros hit this immediately: medical images
(NIfTI `.nii.gz`) have zero background at the edges of the volume, which
deflate packs several hundred to one. The output is always correct; this is a
performance issue only.

On the 100 µm MNI ICBM 2009b symmetric template (3.08 GB gzip → 17.35 GB)
decoding takes 8.8 s at any thread count (one core's speed). With the patch
below it takes 2.2 s on 10 cores, byte-identical output.

The original rapidgzip met the same problem in
[mxmlnkn/rapidgzip#2](https://github.com/mxmlnkn/rapidgzip/issues/2)
("Reduce memory footprint for highly compressed data") and handled it by
letting a worker stop at a ratio limit and the orchestrator continue
sequentially from there, then resume parallel decoding. The port does not
appear to carry that behaviour over.

## Environment

- `rapidgzip-core` 0.3.2 from crates.io (same as `main` at 716e8f8)
- macOS, arm64, 10 cores; Rust 1.100

## Reproducer

Self-contained; no download. 512 MiB of zeros, 1 GiB of low-entropy bytes
(about 2× compressible), 512 MiB of zeros, through `gzip -6` (≈ 612 MB):

```python
# 512 MiB of zeros, 1 GiB of low-entropy bytes (~2x compressible), 512 MiB of zeros.
import os, sys
out = sys.stdout.buffer
MiB = 1 << 20
zero = bytes(64 * MiB)
table = bytes(i & 0x0F for i in range(256))
for _ in range(8): out.write(zero)
for _ in range(16): out.write(os.urandom(64 * MiB).translate(table))
for _ in range(8): out.write(zero)
```

```bash
python3 mk.py | gzip -6 > edges.gz
# control: the same data without the zero edges
sed 's/for _ in range(8): out.write(zero)/pass/' mk.py > mk_mid.py
python3 mk_mid.py | gzip -6 > middle.gz
```

```toml
[dependencies]
rapidgzip-core = "=0.3.2"
```

```rust
use std::io::Read;

fn main() {
    let path = std::env::args().nth(1).expect("usage: mre <file.gz> [threads]");
    let threads: usize = std::env::args().nth(2).map_or(10, |s| s.parse().unwrap());
    let decoder = rapidgzip_core::Decoder::builder()
        .decoder_threads(threads)
        .build()
        .unwrap();
    let t = std::time::Instant::now();
    let mut reader = decoder.open(&path).unwrap();
    let handle = reader.handle();
    let mut buf = vec![0u8; 4 << 20];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf).unwrap();
        if n == 0 {
            break;
        }
        total += n as u64;
    }
    let s = t.elapsed().as_secs_f64();
    println!(
        "{:.2} GB in {s:.2} s ({:.2} GB/s), path {:?}",
        total as f64 / 1e9,
        total as f64 / 1e9 / s,
        handle.stats().path
    );
}
```

Results (10 cores):

| input | threads | 0.3.2 | 0.3.2 + patch |
|---|---|---|---|
| `middle.gz` (no zero edges) | 10 | 0.38 s, `MarkerWindow` | 0.39 s, `MarkerWindow` |
| `edges.gz` | 1 | 2.13 s, `Sequential` | 2.12 s, `Sequential` |
| `edges.gz` | 10 | **2.10 s, `Sequential`** | **0.45 s, `MarkerWindow`** |

The same data is decoded in parallel without the zero edges, and sequentially
with them.

## What happens

Three places in `src/backend.rs`, found by instrumenting the 0.3.2 source:

1. **One unusable chunk ends parallelism for the member.** In
   `decode_estimated`, when the next ordered result is an error (or a gap the
   bridge cannot close), the coordinator calls `inflate_from_block` from the
   current bit to the end of the member. On the template, task 0 fails with
   `NativeError::OutputLimit` at bit 296 and the remaining 17 GB are inflated
   on one thread.
2. **Candidate search repeats the limit for every candidate.** In
   `run_estimated_task`, a candidate that fails (including on
   `OutputLimit`) is followed by `search_bit = local_start + 1`. In a zero
   region the first candidate is usually the real boundary, and the next ones
   decode just as far before hitting the limit again. Near the end of the
   template two tasks spent 10.3 s and 5.6 s this way before failing with
   `UnexpectedEof`; the same stretches inflate exactly in 0.1–0.2 s.
3. **Admission rejects the file when its first chunk exceeds the limit.** In
   `probe_marker_admission`, any error from the exact screen task returns
   `MarkerAdmission::Unprobed`, and the whole file takes the sequential path.
   That is what `edges.gz` above hits at the default settings; with a larger
   `compressed_chunk_size` the screen can pass and the run then meets 1 and 2
   (12.3 s on the template, slower than sequential).

## Proposed change

All in `src/backend.rs` (diff below; 225 lines added, 6 removed):

- New `inflate_until`: exact `Z_BLOCK` inflate from a bit, with the known
  window, through the first block boundary at or after a stop bit, with no
  output limit; it advances the window and hands output on in buffers of
  `decoded_chunk_size` (filled across blocks, so files with many small
  blocks, such as pigz's flush points, are not emitted in small pieces).
- In the marker pipeline, a chunk that failed with `OutputLimit` (or was
  found but does not meet the previous one) is decoded with `inflate_until`
  up to its task's `estimated_stop_bit`; the pipeline then continues with the
  next task in parallel (scheduling as after a normal chunk) instead of
  `inflate_from_block` to the end of the member. Any other failure (no
  boundary found, e.g. in stored blocks) still decodes the rest of the
  member in order, as before.
- In `run_estimated_task`, a candidate that fails with `OutputLimit` gives the
  task up at once (`NativeError::OutputLimit`), leaving it to the
  coordinator.
- In `probe_marker_admission`, `OutputLimit` from the exact screen task
  admits the marker path: with the change above, such chunks cost no more
  than decoding them in order, and a stretch the workers cannot handle
  falls back to sequential as it would have.

Correctness: CRC32/ISIZE accounting still covers every byte
(`inflate_until` emits through `emit_accounted`). On the template the output
matches the uncompressed file byte for byte. I also compared the output of
0.3.2 and of the patch with `gzip -dc`, at 1, 3 and 10 threads and at 1 and
4 MiB chunks, on: the reproducer files, concatenated multi-member files,
zeros + incompressible (stored blocks) + zeros, alternating 64 MiB stripes
of zeros and data (gzip, `pigz`, `pigz -i`), all zeros, a sparse mask and a
label-map-like file (~125:1 throughout). All identical; none slower than
0.3.2 beyond noise. The stripes take 0.45 s instead of 1.65 s at 10 threads.

Open points:

- `inflate_until` stops at the first boundary at or after the stop bit; the
  next task's start can be later (e.g. it skipped a non-dynamic block). Gaps
  up to `MAX_EXACT_GAP_BITS` are bridged as before; a longer gap makes that
  task unusable too, so it is also decoded exactly. Correct, but not
  parallel for that chunk.
- Giving up on the first `OutputLimit` candidate assumes it is the real
  boundary. If it were not, the cost is one chunk decoded in order.
- Peak memory: with the limit at 20×, decoding the template peaks at about
  1.6–1.9 GB RSS; at 8× about 1.1 GB but 3.2 s instead of 2.2 s. A limit on the
  decoded/compressed ratio per worker, as in mxmlnkn/rapidgzip#2, might be
  the better knob.
- The crate's own test suite passes with the patch (243 passed; the 8
  ignored ones need bgzip, gztool or indexed_gzip).

Happy to open a PR if this direction is acceptable.

<details>
<summary>Patch against 0.3.2 (<code>src/backend.rs</code>)</summary>

```diff
diff -ru a/src/backend.rs b/src/backend.rs
--- a/src/backend.rs
+++ b/src/backend.rs
@@ -3240,7 +3240,150 @@
         }
     }
 }
+
+/// Exactly decodes from `start_bit` (history `window`) through the first
+/// DEFLATE block boundary at or after `stop_bit`, emitting as it goes with
+/// no output limit, and advances `window`. Returns the bit where it stopped
+/// and whether the stream ended there (then the bit is byte-aligned).
+///
+/// A speculative chunk that could not be used (one that decoded past
+/// `maximum_output`, as long runs of zeros do) is decoded here instead,
+/// and the pipeline goes on in parallel from the next chunk, rather than
+/// the rest of the member falling back to one thread.
+#[allow(clippy::too_many_arguments)]
+fn inflate_until<R, O>(
+    source: &R,
+    config: &Config,
+    cancelled: &AtomicBool,
+    output: &mut O,
+    start_bit: u64,
+    stop_bit: u64,
+    window: &mut Window,
+    window_bits: u8,
+    accounting: &mut MemberAccounting,
+    total_output: &mut u64,
+    runtime: &RuntimeState,
+) -> Result<(u64, bool), DecodeError>
+where
+    R: ReadAt + ?Sized,
+    O: Output,
+{
+    let mut cursor = SourceCursor::new(source, config.input_page_size)?;
+    let byte_offset = start_bit / 8;
+    cursor.seek(byte_offset)?;
+    let mut inflater = RawInflater::new_with_window_bits(window_bits)?;
+    let skipped_bits = (start_bit % 8) as u8;
+    if skipped_bits != 0 {
+        let byte = cursor.read_exact::<1>(byte_offset)?[0];
+        let remaining_bits = 8 - skipped_bits;
+        inflater.prime(remaining_bits, byte >> skipped_bits, start_bit)?;
+    }
+    let allowed = 1_usize << window_bits;
+    let dictionary = &window.as_slice()[window.as_slice().len().saturating_sub(allowed)..];
+    inflater.set_dictionary_bytes(dictionary, start_bit)?;
 
+    // Output is gathered across blocks and handed on when the buffer is
+    // full or decoding stops, so short blocks do not each hold a whole
+    // `decoded_chunk_size` allocation downstream.
+    let mut decoded = Vec::<u8>::with_capacity(config.decoded_chunk_size);
+    let flush = |decoded: &mut Vec<u8>,
+                     window: &mut Window,
+                     output: &mut O,
+                     accounting: &mut MemberAccounting,
+                     total_output: &mut u64|
+     -> Result<(), DecodeError> {
+        if decoded.is_empty() {
+            return Ok(());
+        }
+        let full = std::mem::replace(decoded, Vec::with_capacity(config.decoded_chunk_size));
+        *window = window.advanced_by(&full);
+        emit_accounted(full, config, output, accounting, total_output, runtime)
+    };
+    loop {
+        if cancelled.load(Ordering::Relaxed) {
+            return Err(DecodeError::Cancelled);
+        }
+        if cursor.at_end() {
+            return Err(DecodeError::InvalidDeflate {
+                bit_offset: cursor.position().saturating_mul(8),
+                reason: DeflateErrorKind::Truncated,
+            });
+        }
+        if decoded.len() == decoded.capacity() {
+            flush(&mut decoded, window, output, accounting, total_output)?;
+        }
+        let (input_pointer, input_length) = {
+            let input = cursor.available()?;
+            (input.as_ptr(), input.len().min(u32::MAX as usize))
+        };
+        let filled = decoded.len();
+        let spare = decoded.capacity() - filled;
+        inflater.stream.next_in = input_pointer;
+        inflater.stream.avail_in = input_length as u32;
+        // SAFETY: `filled` is within the allocation; the pointer then covers
+        // the vector's spare capacity.
+        inflater.stream.next_out = unsafe { decoded.as_mut_ptr().add(filled) };
+        inflater.stream.avail_out = spare.min(u32::MAX as usize) as u32;
+        let input_before = inflater.stream.avail_in;
+        let output_before = inflater.stream.avail_out;
+        let status = {
+            let _busy = runtime.begin_pool_task();
+            // SAFETY: as in `inflate_from_block`; the output pointer covers
+            // the vector's spare capacity, whose length `avail_out` gives.
+            unsafe { z::inflate(&mut inflater.stream, z::Z_BLOCK) }
+        };
+        let consumed =
+            usize::try_from(input_before - inflater.stream.avail_in).expect("zlib uInt fits usize");
+        let produced = usize::try_from(output_before - inflater.stream.avail_out)
+            .expect("zlib uInt fits usize");
+        // SAFETY: zlib wrote exactly `produced` bytes after the `filled` ones.
+        unsafe {
+            decoded.set_len(filled + produced);
+        }
+        cursor.advance(consumed);
+        let unused_bits = u64::try_from(inflater.stream.data_type & 0x3f)
+            .expect("the low six data_type bits are non-negative");
+        let position = cursor.position().saturating_mul(8).saturating_sub(unused_bits);
+        match status {
+            z::Z_STREAM_END => {
+                flush(&mut decoded, window, output, accounting, total_output)?;
+                return Ok((position.div_ceil(8).saturating_mul(8), true));
+            }
+            z::Z_OK | z::Z_BUF_ERROR if consumed != 0 || produced != 0 => {}
+            z::Z_DATA_ERROR => {
+                return Err(DecodeError::InvalidDeflate {
+                    bit_offset: cursor.position().saturating_mul(8),
+                    reason: DeflateErrorKind::InvalidData,
+                });
+            }
+            z::Z_OK | z::Z_BUF_ERROR => {
+                return Err(DecodeError::InvalidDeflate {
+                    bit_offset: cursor.position().saturating_mul(8),
+                    reason: DeflateErrorKind::Stalled,
+                });
+            }
+            other => {
+                return Err(DecodeError::InvalidDeflate {
+                    bit_offset: cursor.position().saturating_mul(8),
+                    reason: DeflateErrorKind::BackendStatus(other),
+                });
+            }
+        }
+        // At a block boundary (bit 7); after the final block (bit 6) the
+        // stream is padded to a byte and ends.
+        if inflater.stream.data_type & 0x80 != 0 {
+            if inflater.stream.data_type & 0x40 != 0 {
+                flush(&mut decoded, window, output, accounting, total_output)?;
+                return Ok((position.div_ceil(8).saturating_mul(8), true));
+            }
+            if position >= stop_bit {
+                flush(&mut decoded, window, output, accounting, total_output)?;
+                return Ok((position, false));
+            }
+        }
+    }
+}
+
 struct EstimatedTask {
     search_start_bit: u64,
     search_end_bit: u64,
@@ -3891,6 +4034,13 @@
             &mut scratch.tables,
         ) {
             Ok(chunk) => chunk,
+            // A candidate that decodes past the limit is almost surely the
+            // real boundary in highly compressed data (long runs of zeros),
+            // and every later candidate would decode as much again. Give
+            // the chunk up: the coordinator decodes it exactly, quickly.
+            Err((crate::parallel::deflate::Error::OutputLimit, recycled)) => {
+                return Err((NativeError::OutputLimit, recycled));
+            }
             Err((_, recycled)) => {
                 marked = recycled;
                 search_bit = local_start.saturating_add(1);
@@ -3914,6 +4064,9 @@
                     chunk.end_bit = tail.end_bit;
                     chunk.reached_stream_end = tail.reached_stream_end;
                 }
+                Err(NativeError::OutputLimit) => {
+                    return Err((NativeError::OutputLimit, Vec::new()));
+                }
                 Err(_) => {
                     marked = Vec::new();
                     search_bit = local_start.saturating_add(1);
@@ -4361,8 +4514,13 @@
         return Err(DecodeError::Cancelled);
     }
 
-    let Ok(exact) = exact_result else {
-        return Ok(MarkerAdmission::Unprobed);
+    let exact = match exact_result {
+        Ok(exact) => exact,
+        // The start decodes past the limit (long runs of zeros, as at the
+        // edge of an image): it tells nothing of the rest, and a chunk like
+        // it costs the pipeline no more than decoding it in order.
+        Err(NativeError::OutputLimit) => return Ok(MarkerAdmission::MarkerWindow),
+        Err(_) => return Ok(MarkerAdmission::Unprobed),
     };
     if exact.start_bit as u64 != screen_tasks[0].search_start_bit {
         return Ok(MarkerAdmission::Unprobed);
@@ -4930,6 +5088,11 @@
             let result = native_results.receive(next_to_emit, cancelled)?;
 
             let mut gap_bridge = None;
+            // Whether an unusable chunk is decoded exactly and the pipeline
+            // goes on: yes when it was found but ran past the output limit or
+            // does not meet the previous one; otherwise (no boundary found)
+            // the rest of the member is decoded in order, as before.
+            let mut resume_after = true;
             let chunk = match result {
                 Ok(chunk) if chunk.start_bit as u64 == current_bit => Some(chunk),
                 Ok(chunk) => {
@@ -4950,9 +5113,16 @@
                     });
                     gap_bridge.as_ref().map(|_| chunk)
                 }
-                Err(_) => None,
+                Err(NativeError::OutputLimit) => None,
+                Err(_) => {
+                    resume_after = false;
+                    None
+                }
             };
             let Some(chunk) = chunk else {
+                // This chunk could not be used: decode its stretch exactly
+                // here, then go on with the next one in parallel (or, see
+                // `resume_after`, the rest of the member in order).
                 drain_native_resolutions(
                     &resolve_receiver,
                     &mut resolve_pending,
@@ -4968,19 +5138,70 @@
                     &mut total_output,
                     runtime,
                 )?;
-                footer_offset = Some(inflate_from_block(
+                if !resume_after {
+                    footer_offset = Some(inflate_from_block(
+                        source,
+                        config,
+                        cancelled,
+                        output,
+                        current_bit,
+                        &window,
+                        window_bits,
+                        &mut accounting,
+                        &mut total_output,
+                        runtime,
+                    )?);
+                    prepared_total_output = total_output;
+                    continue 'decode;
+                }
+                let stop = tasks[next_to_emit].estimated_stop_bit;
+                let (end_bit, ended) = inflate_until(
                     source,
                     config,
                     cancelled,
                     output,
                     current_bit,
-                    &window,
+                    stop,
+                    &mut window,
                     window_bits,
                     &mut accounting,
                     &mut total_output,
                     runtime,
-                )?);
+                )?;
                 prepared_total_output = total_output;
+                current_bit = end_bit;
+                if ended {
+                    footer_offset = Some(end_bit / 8);
+                    continue 'decode;
+                }
+                next_to_emit += 1;
+                let task_window = adaptive_workers.current_limit().min(pipeline_capacity);
+                let schedule_end = next_to_emit.saturating_add(task_window).min(tasks.len());
+                if next_to_schedule < schedule_end {
+                    let (lock, signal) = &*work_signal;
+                    let _guard = lock.lock().expect("estimated work mutex poisoned");
+                    while next_to_schedule < schedule_end {
+                        available_decode_tasks.fetch_add(1, Ordering::Release);
+                        task_queue.push(next_to_schedule);
+                        next_to_schedule += 1;
+                    }
+                    signal.notify_all();
+                }
+                if next_to_emit >= tasks.len() {
+                    footer_offset = Some(inflate_from_block(
+                        source,
+                        config,
+                        cancelled,
+                        output,
+                        current_bit,
+                        &window,
+                        window_bits,
+                        &mut accounting,
+                        &mut total_output,
+                        runtime,
+                    )?);
+                    prepared_total_output = total_output;
+                }
                 continue 'decode;
             };
 
```

</details>
