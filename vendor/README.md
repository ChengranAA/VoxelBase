# Vendored patches

- `xattr-0.2.3`: pulled in by `gpui` → `gpui_http_client` → `zed-async-tar`.
  Current `libc` no longer defines `ENOATTR` on Linux, so the published crate
  fails to compile. The only change is using `ENODATA` (its Linux alias) there.
  Remove once `gpui` on crates.io stops depending on `xattr` 0.2.
