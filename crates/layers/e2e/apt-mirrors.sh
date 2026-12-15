#!/bin/sh
# Ubuntu's packages from the first of several mirrors that answers, for CI's own machines and test images: apt's
# mirror method goes on to the next when one fails, so one server down (archive.ubuntu.com and security.ubuntu.com
# were, for hours, twice on 2026-12-01) is a retry, not a failed build. The mirror GitHub's runners use first, then
# Ubuntu's own, then kernel.org's; each carries the release, its updates and its security fixes.
set -e
# An index file that failed to download is an error, not a warning: apt otherwise goes on without it (a mirror caught
# mid-sync left out universe on 2026-12-05) and a package it held is then "Unable to locate".
printf 'Acquire::Retries "5";\nAPT::Update::Error-Mode "any";\n' > /etc/apt/apt.conf.d/80-superci
# (Arm and other machines but x64: Ubuntu's ports, which the x64 mirrors do not carry.)
if [ "$(dpkg --print-architecture)" = amd64 ]; then
  printf '%s\tpriority:%s\n' http://azure.archive.ubuntu.com/ubuntu/ 1 http://archive.ubuntu.com/ubuntu/ 2 http://mirrors.edge.kernel.org/ubuntu/ 3 > /etc/apt/superci-mirrors.txt
else
  printf '%s\tpriority:%s\n' http://azure.ports.ubuntu.com/ubuntu-ports/ 1 http://ports.ubuntu.com/ubuntu-ports/ 2 > /etc/apt/superci-mirrors.txt
fi
ubuntu_sources() {
  . /etc/os-release
  printf 'Types: deb\nURIs: mirror+file:/etc/apt/superci-mirrors.txt\nSuites: %s %s-updates %s-backports %s-security\nComponents: main restricted universe multiverse\nSigned-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg\n' \
    "$VERSION_CODENAME" "$VERSION_CODENAME" "$VERSION_CODENAME" "$VERSION_CODENAME" > "$1"
}

# CI installs only Ubuntu packages. Give apt a dedicated source outside sources.list.d so unrelated
# repositories on a hosted runner cannot block setup. Docker images still use the normal source list.
if [ "${1:-}" = --ubuntu-only ]; then
  ubuntu_sources /etc/apt/superci-ubuntu.sources
  exit 0
fi
for f in /etc/apt/sources.list.d/*.sources; do
  [ -f "$f" ] && sed -i -E 's#^URIs: (https?://(archive|security|azure\.archive)\.ubuntu\.com/ubuntu/?|https?://(azure\.)?ports\.ubuntu\.com/ubuntu-ports/?|mirror\+file:/etc/apt/apt-mirrors\.txt)$#URIs: mirror+file:/etc/apt/superci-mirrors.txt#' "$f"
done
# A machine whose image came with no Ubuntu sources (one of GitHub's ubuntu-26.04 VMs, 20261207.23.1, had neither
# ubuntu.sources nor lines in sources.list on 2026-12-10, while others of the same image had them): the release's own,
# from the same mirrors.
if ! grep -qs 'superci-mirrors.txt' /etc/apt/sources.list.d/*.sources; then
  ubuntu_sources /etc/apt/sources.list.d/superci-ubuntu.sources
fi
