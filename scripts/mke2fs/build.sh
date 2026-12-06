#!/bin/sh
# Builds mke2fs (e2fsprogs 1.47.3) as one static program for Linux, for a job's VM on your own computer: superci-init
# formats the job's own disk with it, and the builder VM the disk an image is unpacked onto. From sources pinned by
# their SHA-256, with zig's C compiler. Writes `mke2fs` and its licenses to the folder given.
#   scripts/mke2fs/build.sh x86_64|aarch64 OUT
set -eu
arch=$1
here=$(cd "$(dirname "$0")" && pwd)
out=$(mkdir -p "$2" && cd "$2" && pwd)
work="$here/../../target/mke2fs"
mkdir -p "$work"
cd "$work"
fetch() { # url sha256 file
  if [ ! -f "$3" ] || [ "$(shasum -a 256 "$3" | cut -d' ' -f1)" != "$2" ]; then curl -q -fsSL -o "$3.part" "$1" && mv "$3.part" "$3"; fi
  [ "$(shasum -a 256 "$3" | cut -d' ' -f1)" = "$2" ] || { echo "$3 is not the one pinned" >&2; exit 1; }
}
fetch https://www.kernel.org/pub/linux/kernel/people/tytso/e2fsprogs/v1.47.3/e2fsprogs-1.47.3.tar.gz 7d4612f4e4f7ca6c2f669679028bcb02763e3b6280c9c19b2cf168eaf65e88af e2fsprogs.tar.gz
rm -rf e2fsprogs-1.47.3 "build-$arch"
tar -xzf e2fsprogs.tar.gz
mkdir "build-$arch"
cd "build-$arch"
../e2fsprogs-1.47.3/configure --host="$arch-linux-musl" CC="zig cc -target $arch-linux-musl" AR="zig ar" RANLIB="zig ranlib" CFLAGS="-O2" LDFLAGS="-static -s" \
  --disable-nls --disable-fuse2fs --disable-defrag --disable-imager --disable-resizer --disable-debugfs --disable-e2initrd-helper \
  --disable-uuidd --disable-tdb --disable-backtrace --without-libarchive --enable-libuuid --enable-libblkid >configure.log
make -j8 libs >make.log
make -j8 -C misc mke2fs >>make.log
cp misc/mke2fs "$out/mke2fs"
# e2fsprogs: mke2fs and libext2fs GPL-2.0 (the libraries it is built with: libuuid BSD-3-Clause, libblkid LGPL-2.0+);
# shipped as a program of its own beside SuperCI's, its source at the address below.
{ echo "mke2fs: e2fsprogs 1.47.3 (https://www.kernel.org/pub/linux/kernel/people/tytso/e2fsprogs/v1.47.3/), built unchanged."; echo
  cat ../e2fsprogs-1.47.3/NOTICE; } > "$out/mke2fs.LICENSES"
