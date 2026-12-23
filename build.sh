#!/bin/sh
# Builds everything the SuperCI binary carries inside it, then the binary: the Cloudflare control plane and runner
# agent (WebAssembly), the AWS control plane (a Lambda package for arm64, with mkfs.erofs for its converter), the
# Modal control plane's program (Linux x86_64), the cache program for machines (Linux x86_64 and arm64), a
# job VM's first programs (Linux x86_64 and arm64), and the CLI.
# Needs: Rust, worker-build (cargo install worker-build), zig with cargo-zigbuild, zip.
set -e
cd "$(dirname "$0")"
(cd crates/plane-cloudflare && worker-build --release)
(cd crates/runners-cloudflare && worker-build --release)
cargo zigbuild --release --target aarch64-unknown-linux-musl -p superci-plane-aws
mkdir -p crates/plane-aws/build
rm -f crates/plane-aws/build/bootstrap.zip
# With mkfs.erofs beside it, for the layer store's converter (the same package as a second function).
scripts/mkfs-erofs/build.sh target/mkfs-erofs/out
zip -q -j crates/plane-aws/build/bootstrap.zip target/aarch64-unknown-linux-musl/release/bootstrap target/mkfs-erofs/out/mkfs.erofs target/mkfs-erofs/out/mkfs.erofs.LICENSES
cargo zigbuild --release --target x86_64-unknown-linux-musl -p superci-plane-modal
mkdir -p crates/plane-modal/build
cp target/x86_64-unknown-linux-musl/release/superci-plane crates/plane-modal/build/superci-plane
# The cache program for AWS machines (Linux, both architectures, and Windows), put in each region's cache bucket.
cargo zigbuild --release --target x86_64-unknown-linux-musl -p superci-cache
cargo zigbuild --release --target aarch64-unknown-linux-musl -p superci-cache
cargo zigbuild --release --target x86_64-pc-windows-gnu -p superci-cache
# The program for jobs with an image of their own (the same machines, and job VMs below), with mkfs.erofs in it.
for arch in x86_64 aarch64; do scripts/mkfs-erofs/build.sh target/mkfs-erofs/$arch $arch; done
export SUPERCI_NEEDS_EROFS=1
cargo zigbuild --release --target x86_64-unknown-linux-musl -p superci-job
cargo zigbuild --release --target aarch64-unknown-linux-musl -p superci-job
cargo zigbuild --release --target x86_64-pc-windows-gnu -p superci-job
cargo zigbuild --release --target x86_64-unknown-linux-musl -p superci-layers
cargo zigbuild --release --target aarch64-unknown-linux-musl -p superci-layers
# The image reader (Linux x86_64), published beside an image for Cloudflare's containers.
cargo zigbuild --release --target x86_64-unknown-linux-musl -p image-reader
# What a job's VM on your own computer starts with (Linux, both architectures): superci-init, mke2fs for its disks, and
# superci-cache for its cache, and superci-job for a job with an image of its own.
for arch in x86_64 aarch64; do
  cargo zigbuild --release --target $arch-unknown-linux-musl -p superci-init
  scripts/mke2fs/build.sh $arch target/vm/$arch
  cp target/$arch-unknown-linux-musl/release/superci-init target/vm/$arch/superci-init
  cp target/$arch-unknown-linux-musl/release/superci-cache target/vm/$arch/superci-cache
  cp target/$arch-unknown-linux-musl/release/superci-job target/vm/$arch/superci-job
done
# (All of it now as new as its sources: cargo leaves a program that was already up to date as old as it was, and the
# program crates refuse to carry one older than its sources into a release build.)
touch crates/plane-aws/build/bootstrap.zip crates/plane-cloudflare/build/index.js crates/plane-cloudflare/build/index_bg.wasm \
  crates/plane-modal/build/superci-plane crates/runners-cloudflare/build/index.js crates/runners-cloudflare/build/index_bg.wasm \
  target/x86_64-unknown-linux-musl/release/superci-cache target/aarch64-unknown-linux-musl/release/superci-cache \
  target/x86_64-unknown-linux-musl/release/superci-layers target/aarch64-unknown-linux-musl/release/superci-layers \
  target/x86_64-pc-windows-gnu/release/superci-cache.exe \
  target/x86_64-unknown-linux-musl/release/superci-job target/aarch64-unknown-linux-musl/release/superci-job \
  target/x86_64-pc-windows-gnu/release/superci-job.exe
# (SUPERCI_PROGRAMS_ONLY=1: what the program carries alone, for a release that builds the program for each system on
# its own machine.)
[ "${SUPERCI_PROGRAMS_ONLY:-}" = 1 ] && exit 0
cargo build --release -p superci
ls -l target/release/superci
