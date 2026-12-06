#!/bin/sh
# Builds the Linux kernel a job's VM boots on a Mac (Apple's Virtualization framework, which does not start Cloud
# Hypervisor's arm64 kernel): Linux 6.18 with `config-arm64`, every driver and feature built in (no modules): virtio,
# ext4, overlayfs, and what Docker needs (bridge, veth, netfilter, cgroups, seccomp). The config is Apple's, from
# github.com/apple/containerization (kernel/config-arm64 at 2f947e76, Apache License 2.0); the kernel is GPL-2.0, its source at
# the address below.
#   scripts/kernel/build.sh OUT   # on Linux (arm64, or with aarch64-linux-gnu- tools) or a Mac with Docker: OUT/vmlinux
# Needs: make, gcc, flex, bison, bc, libelf, libssl, xz.
set -eu
VERSION=6.18.5
SHA256=189d1f409cef8d0d234210e04595172df392f8cb297e14b447ed95720e2fd940
out=$(mkdir -p "$1" && cd "$1" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
# On a Mac: the same, in a Linux container (Docker).
if [ "$(uname -s)" = Darwin ]; then
  exec docker run --rm -v "$here":/kernel:ro -v "$out":/out ubuntu:24.04 sh -c 'apt-get update -qq >/dev/null && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq build-essential flex bison bc libelf-dev libssl-dev curl xz-utils >/dev/null && /kernel/build.sh /out'
fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl -q -fsSL -o "$work/linux.tar.xz" "https://cdn.kernel.org/pub/linux/kernel/v6.x/linux-$VERSION.tar.xz"
[ -z "$SHA256" ] || echo "$SHA256  $work/linux.tar.xz" | sha256sum -c - >/dev/null
tar -xf "$work/linux.tar.xz" -C "$work"
cd "$work/linux-$VERSION"
cp "$here/config-arm64" .config
cross=""; [ "$(uname -m)" = aarch64 ] || cross=aarch64-linux-gnu-
make ARCH=arm64 CROSS_COMPILE=$cross olddefconfig >/dev/null
make ARCH=arm64 CROSS_COMPILE=$cross -j"$(nproc)" Image >/dev/null
cp arch/arm64/boot/Image "$out/vmlinux"
cp .config "$out/vmlinux.config"
echo "Linux $VERSION: $out/vmlinux ($(wc -c < "$out/vmlinux") bytes)"
