# Vendored patches

- `xattr-0.2.3`: pulled in by `gpui` → `gpui_http_client` → `zed-async-tar`.
  Current `libc` no longer defines `ENOATTR` on Linux, so the published crate
  fails to compile, so use `ENODATA` (its Linux alias) there. The macOS
  declarations also use `u32` in place of the deprecated libc alias.
  Remove once `gpui` on crates.io stops depending on `xattr` 0.2.
- `block-0.1.6`: transitive macOS dependency of GPUI. Match
  [BlocksRuntime's storage declaration](https://github.com/llvm/llvm-project/blob/main/compiler-rt/lib/BlocksRuntime/data.c)
  for `_NSConcreteStackBlock` and take only its address for `isa`. The
  published crate declares the foreign static as an uninhabited Rust enum.
  Spell out the existing C ABI on extern declarations.
  Resolve its development-only helper from the registry because the
  published crate does not include the helper's source directory.
- `proc-macro-error2-2.0.1`: used by GPUI's `stacksafe-macro` dependency.
  Make the `proc_macro` declaration public and doc-hidden so its existing
  macro-support re-export remains legal on newer Rust compilers.
