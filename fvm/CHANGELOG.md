# Changelog

Changes to the reference FVM implementation.

## [Unreleased]

## 2.13.2 (2026-12-08)

- Raise the minimum Wasmtime version to 48.0.11 for upstream security fixes. The conformance runner now requires `serde_json` 1.0.157 or later.

## 2.13.1 (2026-11-25)

- Raise the minimum `wasmtime` to 48.0.10 so dependents resolve past the 48.0.9 and 48.0.10 advisories. The FVM's engine configuration doesn't reach the affected code. [#2387](https://github.com/filecoin-project/ref-fvm/pull/2387)

## 2.13.0 (2026-11-05)

- Update `wasmtime` to 48.0.8 (LTS) and the Rust toolchain to 1.99.1. The FVM pins the accepted Wasm features and engine settings and tests trap-to-exit-code mapping. [#2370](https://github.com/filecoin-project/ref-fvm/pull/2370)
- Embedders using Wasmtime types with `fvm::machine::Engine` must use Wasmtime 48. [#2370](https://github.com/filecoin-project/ref-fvm/pull/2370)
- Remove unused dependencies, including the implicit `arbitrary` feature. The `arb` feature remains available. [#2357](https://github.com/filecoin-project/ref-fvm/pull/2357)

## 2.12.2 (2026-07-21)

- feat: add `StateTree::for_each_cacheless` for cacheless state tree iteration [#2308](https://github.com/filecoin-project/ref-fvm/pull/2308)

## 2.12.1 (2026-04-20)

- Backport `multihash-codetable` bump to remove `core2` and update `wasmtime` to 36.0.7 [#2286](https://github.com/filecoin-project/ref-fvm/pull/2286)

## 2.12.0 (2026-04-16)

- chore: update proofs dependency and rust toolchain [#2272](https://github.com/filecoin-project/ref-fvm/pull/2272)

## 2.11.3 (2025-11-15)

- Update `wasmtime` to 36

## 2.11.2 (2025-08-27)

- chore(deps): bump filecoin-proofs-api from 18.1.0 to 19.0.0 [#2208](https://github.com/filecoin-project/ref-fvm/pull/2208)

## 2.11.1 (2025-04-15)

- Upgrade to fvm_shared@v2.11.1 to fix: accept malleable secp256k1 signatures (per EVM, etc.) [#2158](https://github.com/filecoin-project/ref-fvm/pull/2158)

## 2.11.0 (2025-04-10)

- Update wasmtime to v31.0.0 [#2143](https://github.com/filecoin-project/ref-fvm/pull/2143)
- Swap libsecp256k1 for k256 [#2138](https://github.com/filecoin-project/ref-fvm/pull/2138)
- Update other dependencies [#2148](https://github.com/filecoin-project/ref-fvm/pull/2148)
- Update to Rust 1.86.0 [#2126](https://github.com/filecoin-project/ref-fvm/pull/2126)

## 2.10.0 (2024-11-21)

- Update `cid` to v0.11 and `multihash` to v0.19.
- Update to `fvm_ipld_blockstore` 0.3.0 and `fvm_ipld_encoding` 0.5.0.

You will have to update your multihash and cid crates to be compatible, see the [multihash release notes](https://github.com/multiformats/rust-multihash/blob/master/CHANGELOG.md#-2023-06-06) for details on the breaking changes.

## 2.9.1 (2024-10-21)

- Update to wasmtime 25.

## 2.9.0 (2024-09-12)

- Update to wasmtime 24.
- Switch from mach ports to unix signal handlers on macos.
- Update misc dependencies.

## 2.8.0 (2024-06-12)

- Update `filecoin-proofs-api` to v18 

## 2.7.0 (2023-09-06)

- Upgrade wasmtime to v12. Unlike prior wasmtime upgrades, this shouldn't be a breaking change as it now mangles its symbols.
- BREAKING: Upgrade the proofs API to v16.
- BREAKING (linking): upgrade blstrs to v0.7 and
- BREAKING: update the minimum rust version to 1.70.0

## 2.6.0 (2023-08-18)

Breaking Changes:
- Perform randomness hashing in the kernel
  - The FVM no longer supplies a DST and entropy to the client extern when requesting randomness
  - It expects the client to return the "digest", from which the kernel then draws the randomness
  - Clients integrating this change should:
    - no longer expect the DST and entropy parameters for the `get_chain_randomness` and `get_beacon_randomness` externs
    - omit the last step they currently perform when drawing randomness; that is, return the hashed digest after looking up the randomness source

## 2.5.0 (2023-06-28)

Breaking Changes:

- Update all IPLD crates, including cid & multihash.
- Update wasmtime to v10.

## 2.4.0 [2023-05-03]

- Update proofs to v14.
- Update wasmtime to 8.0.1
- Misc clippy fixes.

## 2.3.0 [2023-03-09]

Update proofs. Unfortunately, this is a breaking change in a minor release, but we can't cut a v3...

## 2.2.0 [2023-01-13]

- Update wasmtime to 2.0.2
- Some tracing.

## 2.1.0 [2022-10-13]

Update wasmtime to 1.0.0

## 2.0.0 [2022-10-12]

Update to wasmtime 0.40.1.

## 2.0.0-alpha.3 [2022-09-12]

Add support for nv17.

## 2.0.0-alpha.2 [2022-08-31]

- Syscalls:
    - Added `recover_secp_public_key` syscall
    - Added debug artifacts syscall (for testing).
    - Added sha256, keccak256, ripemd160, and blake2b512 to the `hash` syscall.
- Replaced `TokenAmount` with an actual type (was a type alias).
- Added gas charges to the execution trace.

## 2.0.0-alpha.1

Bump major version for breaking changes.

## 1.1.0 [2022-06-27]

- debug execution: implement actor redirects in engine

## 1.0.0 [2022-06-23]

- Fixup WASM sections after instrumenting for gas and stack accounting. Without this,
  instrumentation would produce incorrect wasm modules in some cases.
- Fix exec tracing when stack depth is exceeded.
- Fix logging syscall to skip logging when debugging is _not_ enabled (the check was flipped).
- Audit and cleanup TODOs.
- Remove unused imports, etc.
- Refactor the blockstore "flush" to behave more like lotus.
- Upgrade wasmtime to 0.37.
- Fix the read syscall to correctly compute the returned "offset". Previously, it would never return
  a negative value, even if the passed-in buffer was over-sized.
- Make `DefaultExecutor#flush` a method on the `Executor` trait.
- Catch additional inner panics at the kernel layer, lowering them to syscall errors.
- General refinement of error handling by returning more fitting error numbers.
- General upstream dependency upgrade, including Wasmtime to 0.36.0.
- Reinstate the MAX_CID_LEN of 100 bytes.

## 0.8.0 [2022-05-16]

This release includes several major features:

- Final nv16 gas numbers (including charges for memcopies, extern calls, syscalls, etc.).
- Significantly improved wasm gas accounting, and stack accounting, through wasm instrumentation.
- A `ThreadedExecutor` for executing messages on a new thread. This is necessary because we need at
  least 64MiB of stack.
- Panics are now caught at every sub-call and turned into fatal errors.
- When a fatal error is encountered, we now allow the network to continue by:
  - Consuming all message gas.
  - Failing the entire _message_, but not the block.
- A large syscall refactor. These syscall interfaces should be the _final_ interfaces for M1.

**Breaking TL;DR:**

- This release DROPS SUPPORT for nv14.
- This release REQUIRES builtin-actors v7.4.x. v7.3.x _will not work_ due to breaking syscall changes.
- Users _must_ wrap the `DefaultExecutor` in a `ThreadedExecutor` unless they can otherwise
  guarantee at least 64MiB of stack.
- The execution trace format has changed.

Additionally, this release includes:

- Strongly typed a `Gas` type to help statically catch and prevent bugs in gas math.
- Refactored syscalls as described in the `fvm_sdk` v0.7.0 changelog.
- An audited and cleaned up wasmtime config.
- A smaller recursive call limit (now 1024 recursive sub-calls and 2k wasm stack elements).
- Drops support for NV14.
- Requires builtin-actors v7.4.x

## 0.7.2 [2022-05-09]
 
- Add `testing` feature to change module visibility; concretely changed
  visibility of `account_actor`, `init_actor` and `system_actor` to `pub`
  to use them in the integration test framework.
- Propagate gas outputs in ApplyRet.
- Migrate CBOR serde to [cbor4ii](https://github.com/quininer/cbor4ii).
- Instrument Wasm bytecode with [filecoin-project/fvm-wasm-instrument](https://github.com/filecoin-project/fvm-wasm-instrument), 
  a fork of [paritytech/wasm-instrument](https://github.com/paritytech/wasm-instrument)
  for more accurate stack accounting and execution units metering.
- Abort when aborting fails.
- Fix syscall binding docs. 
- Fix bugs in Wasm execution units gas accounting.
- Fix system actor state serialization.
- Remove unused dependencies from build graph.
- Optimize memory resolution so it only happens once.

## 0.7.1 [2022-04-18]

This release adds support for execution traces in the FVM which can be enabled using the new `enable_tracing` option in the `MachineContext`.
The change is backwards compatible.

## 0.7.0 [2022-04-15]

This release contains exactly one (breaking) change.

BREAKING: Updates the FVM to the latest syscall struct alignment
(https://github.com/filecoin-project/fvm-specs/issues/63).

## 0.6.0 [2022-04-13]

- WIP NV16 support.
- Implement [FIP0032][]: NV16 will now charge gas for more operations, including execution gas.
- BREAKING: Updates to fvm_shared 0.5.1
    - This refactors the exit code into a struct with constant values instead of an enum.
- BREAKING: Refactor the `Machine` constructor to take a `MachineContext` struct, reducing the
  number of parameters.
- BREAKING: Rename (internal) consume/take methods.
     - `BufferedBlockstore::consume` -> `BufferedBlockstore::into_inner`
     - `Executor::consume` -> `Executor::into_machine`
     - `Kernel::take` -> `Kernel::into_call_manager`
     - `Machine::consume` -> `Machine::into_store`
     - `Hamt::consume` -> `Hamt::into_store`
     - `StateTree::consume` -> `StateTree::into_store`
- BREAKING: remove unused (by the FVM) `verify_post_discount` from the FVM PriceList.

[FIP0032]: https://github.com/filecoin-project/FIPs/blob/master/FIPS/fip-0032.md
