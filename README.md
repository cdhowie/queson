# queson

[![CI](https://github.com/cdhowie/queson/actions/workflows/CI.yml/badge.svg)](https://github.com/cdhowie/queson/actions/workflows/CI.yml)
[![PyPI - Version](https://img.shields.io/pypi/v/queson)](https://pypi.org/project/queson/)

An experimental JSON encoder/decoder Python module written in Rust.

Goals:

* [x] Faster than Python's built-in `json` module, with at least comparable RAM
  usage.
* [x] Only Rust code.
* [x] Transparent support for arbitrary-precision integers, without encoding
  them as strings.
* [x] During encoding and decoding, support for a custom "object hook" callable.
    * When encoding, the object hook is called on any value that is unsupported
      by the encoder.  If the hook returns a value that is supported, encoding
      proceeds with that value instead.
    * When decoding, the object hook is called with each produced `dict` value.
      The value returned by the callable takes the place of the `dict` in the
      decoded object graph.
* [x] During encoding, support for "fragment" values, which represent
  already-JSON-encoded strings that should be dumped verbatim in the output.

# Benchmark

The following results were collected using the `benchmarks` directory in this
repository.  The documents tested are real-world messages collected from the
[Archipelago](https://github.com/ArchipelagoMW/Archipelago) client.

Benchmark environment:

* Debian Forky (Linux kernel 7.3.6)
* AMD Ryzen 9 3900X with 32GB RAM
* Python 3.11.11
    * orjson 3.13.0

| Benchmark                  | json    | queson                | orjson                 |
|----------------------------|--------:|----------------------:|-----------------------:|
| jsonmsg-1.json dump        | 209 us  | 37.7 us: 5.54x faster | 10.6 us: 19.74x faster |
| jsonmsg-1.json load        | 177 us  | 76.2 us: 2.33x faster | 52.0 us: 3.41x faster  |
| jsonmsg-23.json dump       | 2.65 ms | 521 us: 5.08x faster  | 167 us: 15.87x faster  |
| jsonmsg-23.json load       | 2.29 ms | 1.49 ms: 1.53x faster | 775 us: 2.95x faster   |
| jsonmsg-5.json dump        | 1.23 ms | 508 us: 2.43x faster  | 130 us: 9.46x faster   |
| jsonmsg-5.json load        | 870 us  | 848 us: 1.03x faster  | 462 us: 1.88x faster   |
| jsonmsg-7.json dump        | 855 us  | 181 us: 4.74x faster  | 50.6 us: 16.92x faster |
| jsonmsg-7.json load        | 666 us  | 520 us: 1.28x faster  | 283 us: 2.35x faster   |
| oops-all-ints.json dump    | 196 us  | 37.1 us: 5.28x faster | 10.6 us: 18.53x faster |
| oops-all-ints.json load    | 175 us  | 59.9 us: 2.92x faster | 38.8 us: 4.51x faster  |
| oops-all-strings.json dump | 1.16 ms | 317 us: 3.66x faster  | 85.7 us: 13.56x faster |
| oops-all-strings.json load | 790 us  | 737 us: 1.07x faster  | 415 us: 1.90x faster   |
| oops-all-uints.json dump   | 200 us  | 36.1 us: 5.54x faster | 9.92 us: 20.15x faster |
| oops-all-uints.json load   | 167 us  | 66.2 us: 2.53x faster | 44.5 us: 3.76x faster  |
| Geometric mean             | (ref)   | 2.73x faster          | 6.70x faster           |

Measured by peak RSS over these same benchmarks, `queson` uses 4% more memory
than `json`, and `orjson` 7% more.

# Differences from Python's `json` module

This list may not be exhaustive.

* There is currently no proper streaming support (`load` and `dump` are shims
  that buffer the entire input and output in memory).  This may be changed in
  the future.
* Non-finite float values (`NaN`, `Infinity`, `-Infinity`) are rejected during
  encoding and decoding as they are not valid JSON.
* Dumping does not support `float` `dict` keys.  The JSON specification does not
  guarantee a particular method of formatting float values, nor does it
  guarantee any specific level of precision.  The lack of a canonical float
  representation means `float` keys are of dubious value.
* Loading does not support `bytearray` objects.  This is because they are
  mutable, and object hook support would allow Python code to mutate the
  contents while the decoder is running.  As this can invalidate the data
  pointer, it would be necessary to re-obtain the data pointer after every
  object hook invocation for soundness.

# Compliance

Passes the following test suites:

* https://github.com/nst/JSONTestSuite

# Fuzzing

The library has been fuzzed for multiple days, which turned up one behavioral
bug early in development (fixed in commit
f434e028af7dd8627944a84c8c17fc266c9af17b).  The fuzzing corpus currently
consists of over 28,000 cases.
