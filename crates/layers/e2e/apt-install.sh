#!/bin/sh
# Packages installed from Ubuntu's mirrors (apt-mirrors.sh), asked for again when apt cannot have them: an update that
# passed can still leave out a package's index (one of GitHub's ubuntu-26.04 images, 20261207.23, found no
# erofs-utils after a clean update on 2026-12-09), so the update and the install are tried together, three times.
# What apt knows of the first package is said when one is missing, for the next look.
#   sudo sh apt-install.sh PACKAGE…
set -e
sh "$(dirname "$0")/apt-mirrors.sh" --ubuntu-only
ubuntu_apt() {
  tool=$1
  shift
  "$tool" -o Dir::Etc::sourcelist=/etc/apt/superci-ubuntu.sources -o Dir::Etc::sourceparts=- -o APT::Get::List-Cleanup=false "$@"
}
for i in 1 2 3; do
  if ubuntu_apt apt-get update -qq && ubuntu_apt apt-get install -y -qq "$@" >/dev/null; then exit 0; fi
  echo "apt could not install $* (try $i of 3); what it knows:"
  cat /etc/apt/superci-ubuntu.sources 2>/dev/null || true
  ubuntu_apt apt-cache policy "$1" || true
  # (And what verifies its lists: apt says "Cannot find gpgv" when neither sqv nor gpgv is there for it.)
  ls -l /usr/bin/sqv /usr/bin/gpgv /usr/bin/gpgv1 /usr/bin/gpgv2 2>&1 || true
  apt-config dump 2>/dev/null | grep -iE 'gpgv|sqv|Dir::Bin' || true
  dpkg -l sqv gpgv apt 2>&1 | tail -3 || true
  # (apt's own words, which -qq and the install's quiet leave out: the update again, whole, and its code.)
  apt-get --version | head -1
  ubuntu_apt apt-get update > /tmp/apt-u.txt 2>&1; echo "apt-get update: $?"; tail -15 /tmp/apt-u.txt
  ubuntu_apt apt-get install -y "$@" > /tmp/apt-i.txt 2>&1; echo "apt-get install: $?"; tail -15 /tmp/apt-i.txt
  df -h / /var /tmp 2>&1 | tail -3
  [ "$i" = 3 ] && exit 1
  sleep 15
done
