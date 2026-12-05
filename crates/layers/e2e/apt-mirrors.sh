#!/bin/sh
# Ubuntu's packages from the first of several mirrors that answers, for CI's own machines and test images: apt's
# mirror method goes on to the next when one fails, so one server down (archive.ubuntu.com and security.ubuntu.com
# were, for hours, twice on 2026-12-01) is a retry, not a failed build. The mirror GitHub's runners use first, then
# Ubuntu's own, then kernel.org's; each carries the release, its updates and its security fixes.
set -e
# An index file that failed to download is an error, not a warning: apt otherwise goes on without it (a mirror caught
# mid-sync left out universe on 2026-12-05) and a package it held is then "Unable to locate".
printf 'Acquire::Retries "5";\nAPT::Update::Error-Mode "any";\n' > /etc/apt/apt.conf.d/80-superci
printf '%s\tpriority:%s\n' http://azure.archive.ubuntu.com/ubuntu/ 1 http://archive.ubuntu.com/ubuntu/ 2 http://mirrors.edge.kernel.org/ubuntu/ 3 > /etc/apt/superci-mirrors.txt
for f in /etc/apt/sources.list.d/*.sources; do
  [ -f "$f" ] && sed -i -E 's#^URIs: (https?://(archive|security|azure\.archive)\.ubuntu\.com/ubuntu/?|mirror\+file:/etc/apt/apt-mirrors\.txt)$#URIs: mirror+file:/etc/apt/superci-mirrors.txt#' "$f"
done
