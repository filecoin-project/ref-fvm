# Test vector runner and benchmarker

This directory contains tooling to run test vectors against the FVM in the form
of tests and benchmarks.

## Adding new actor bundles

To add support for new actors releases, take the bundle [tar file from lotus](https://github.com/filecoin-project/lotus/tree/master/build/actors), add it to `testing/conformance/actors/`, and register it in `testing/conformance/src/actors.rs`.
