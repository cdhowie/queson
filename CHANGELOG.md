# 0.3.0

## Breaking changes

* Dropped support for Python 3.8.
* An `object_hook` that returns the same object it was passed but nested in
  another container (such as `lambda o: [o]`) is now properly detected as a
  cycle when `check_circular=True`.  This case is now rejected with a
  `ValueError` instead of falling into an infinite loop.  Hooks that handle
  cycles themselves accidentally worked before, but will now break with
  `check_circular=True`.  This matches the standard `json` module's behavior.
  As with the `json` module, you would need to supply `check_circular=False` if
  using such a hook.
* Parsing and validation no longer incorrectly accept Unicode escapes of the
  form `\u+XXX`, which are not valid JSON.

## Other changes

* `object_hook`s can now be of any callable type, not just functions.  The type
  stubs incorrectly claimed this was the case before.
* A dict changing while it is being dumped (by an object hook or by another
  thread) will no longer crash the process.  This scenario is now detected and
  raises a `RuntimeError`.
* Various type stub fixes.
  * Renamed the `Fragment` constructor's `content` argument to `bytes`, as
    that's what it's really called.  Supplying `content=...` by name was
    accepted by the type stubs but would fail at runtime, and supplying the
    correct `bytes=...` argument by name would work at runtime but would be
    rejected by type checkers.
  * `Fragment` is now properly marked final.
* Removed the pymem-based allocator and the associated `pymem-alloc` crate
  feature, reverting back to the allocator provided by the Rust standard
  library.  There were too many soundness edge cases around alignment and thread
  safety, and benchmarks concluded that it did not significantly help
  performance.
* Integer serialization no longer calls the private `_PyLong_NumBits` function,
  instead using `PyLong_AsNativeBytes` when it is available.
* Optimized cycle detection of very deep structures (in the hundreds of layers).
* Documentation updates.

# 0.2.5

* Fixed off-by-one bug with the `depth_limit` parameter in the `load` family of
  functions.  This was a regression introduced in 0.2.3.

# 0.2.4

* Add `dump` and `load` shims.

# 0.2.3

* Optimizations.

# 0.2.2

* Fixed `depth_limit` argument missing in type stubs.

# 0.2.1

* Added `depth_limit` option to all deserialization/validation functions.

# 0.2.0

## Breaking changes

* `dumps` now returns `str` for API compatibility with other JSON modules.  The
  new `dumpb` function returns `bytes`.
* Optional arguments to all functions and constructors are now keyword-only.

## Other changes

* Added `loadb` as an alias of `loads` for API symmetry with `dumps`/`dumpb`.
  Both functions will accept either `str` or `bytes`.

# 0.1.1

* Add type stubs.

# 0.1.0

* Initial release.
